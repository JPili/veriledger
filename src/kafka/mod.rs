pub mod karapace;
pub mod producer;
pub mod rehydrator;

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::future::Future;
use std::io::BufReader;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use chrono::Utc;
use rskafka::BackoffConfig;
use rskafka::client::error::{Error as RskafkaError, ProtocolError as KafkaProtocolError};
use rskafka::client::partition::{Compression, OffsetAt, PartitionClient, UnknownTopicHandling};
use rskafka::client::{Client, ClientBuilder, Credentials, SaslConfig};
use rskafka::record::Record;
use tokio::sync::{Mutex, RwLock};
use tracing::{info, warn};

use crate::config::AppConfig;
use crate::error::LedgerError;

pub const MAX_MOCK_KAFKA_RECORDS: usize = 10_000;
const KAFKA_IO_TIMEOUT: Duration = Duration::from_secs(10);

pub type BrokerConnectFuture =
    Pin<Box<dyn Future<Output = Result<Arc<dyn EventStream>, LedgerError>> + Send>>;
pub type BrokerConnectorFn = Arc<dyn Fn() -> BrokerConnectFuture + Send + Sync>;

#[derive(Debug, Clone)]
pub struct MockKafkaRecord {
    pub offset: i64,
    pub topic: String,
    pub key: String,
    pub value: Vec<u8>,
    pub headers: BTreeMap<String, Vec<u8>>,
}

#[async_trait]
pub trait EventStream: Send + Sync {
    fn mode_name(&self) -> &'static str;

    fn is_degraded(&self) -> bool {
        false
    }

    async fn try_reconnect(&self) -> bool {
        !self.is_degraded()
    }

    async fn earliest_offset(&self, _topic: &str) -> Result<i64, LedgerError> {
        Ok(0)
    }

    async fn high_watermark(&self, topic: &str) -> Result<i64, LedgerError>;

    async fn publish_record(
        &self,
        topic: &str,
        key: String,
        value: Vec<u8>,
        headers: BTreeMap<String, Vec<u8>>,
    ) -> Result<i64, LedgerError>;
}

pub struct MockKafkaBroker {
    records: RwLock<VecDeque<MockKafkaRecord>>,
    earliest_offset: RwLock<i64>,
    next_offset: RwLock<i64>,
}

impl Default for MockKafkaBroker {
    fn default() -> Self {
        Self::new()
    }
}

impl MockKafkaBroker {
    pub fn new() -> Self {
        Self {
            records: RwLock::new(VecDeque::with_capacity(256)),
            earliest_offset: RwLock::new(0),
            next_offset: RwLock::new(0),
        }
    }

    pub async fn reset_topic_to_empty(&self) {
        let mut recs = self.records.write().await;
        let mut earliest = self.earliest_offset.write().await;
        let mut next = self.next_offset.write().await;
        recs.clear();
        *earliest = 0;
        *next = 0;
    }

    /// Simulates Kafka time-retention expiration (e.g., 1-day retention rolling past all
    /// segments) where log-end offset stays at `next_offset` while `earliest_offset` advances
    /// to equal `next_offset`, leaving zero retained records in the partition.
    pub async fn expire_retention(&self) {
        let mut recs = self.records.write().await;
        let next = *self.next_offset.read().await;
        let mut earliest = self.earliest_offset.write().await;
        recs.clear();
        *earliest = next;
    }

    pub async fn records_snapshot(&self) -> Vec<MockKafkaRecord> {
        self.records.read().await.iter().cloned().collect()
    }
}

#[async_trait]
impl EventStream for MockKafkaBroker {
    fn mode_name(&self) -> &'static str {
        "mock"
    }

    async fn earliest_offset(&self, _topic: &str) -> Result<i64, LedgerError> {
        Ok(*self.earliest_offset.read().await)
    }

    async fn high_watermark(&self, _topic: &str) -> Result<i64, LedgerError> {
        Ok(*self.next_offset.read().await)
    }

    async fn publish_record(
        &self,
        topic: &str,
        key: String,
        value: Vec<u8>,
        headers: BTreeMap<String, Vec<u8>>,
    ) -> Result<i64, LedgerError> {
        let mut recs = self.records.write().await;
        let mut next = self.next_offset.write().await;
        let offset = *next;
        *next += 1;

        if recs.len() >= MAX_MOCK_KAFKA_RECORDS {
            recs.pop_front();
        }
        recs.push_back(MockKafkaRecord {
            offset,
            topic: topic.to_string(),
            key,
            value,
            headers,
        });
        Ok(offset)
    }
}

pub struct RskafkaBroker {
    client: Client,
    partitions: RwLock<HashMap<String, Arc<PartitionClient>>>,
}

impl RskafkaBroker {
    pub async fn connect(cfg: &AppConfig) -> Result<Self, LedgerError> {
        let connect_timeout =
            Duration::from_millis(cfg.kafka_connect_timeout_ms.clamp(250, 15_000));
        Self::connect_with_timeout(cfg, connect_timeout).await
    }

    pub async fn connect_with_timeout(
        cfg: &AppConfig,
        connect_timeout: Duration,
    ) -> Result<Self, LedgerError> {
        let brokers_raw = cfg
            .kafka_brokers
            .as_deref()
            .ok_or_else(|| LedgerError::Kafka("KAFKA_BROKERS not set".to_string()))?;
        let brokers: Vec<String> = brokers_raw
            .split(',')
            .map(normalize_broker_addr)
            .filter(|s| !s.is_empty())
            .collect();
        if brokers.is_empty() {
            return Err(LedgerError::Kafka("KAFKA_BROKERS is empty".to_string()));
        }

        let backoff = BackoffConfig {
            init_backoff: Duration::from_millis(100),
            max_backoff: Duration::from_secs(1),
            base: 2.0,
            deadline: Some(connect_timeout),
        };

        let mut builder = ClientBuilder::new(brokers)
            .client_id("veriledger".to_string())
            .max_message_size(128 * 1024)
            .backoff_config(backoff);

        if cfg.kafka_tls {
            let tls_cfg = build_rustls_client_config(cfg.kafka_ca_pem.as_deref())?;
            builder = builder.tls_config(tls_cfg);
        }

        if let Some(mech) = cfg.kafka_sasl_mechanism.as_deref() {
            let user = cfg.kafka_sasl_username.clone().unwrap_or_default();
            let pass = cfg.kafka_sasl_password.clone().unwrap_or_default();
            let creds = Credentials::new(user, pass);
            let sasl = match mech.trim().to_ascii_uppercase().as_str() {
                "PLAIN" => SaslConfig::Plain(creds),
                "SCRAM-SHA-256" => SaslConfig::ScramSha256(creds),
                "SCRAM-SHA-512" => SaslConfig::ScramSha512(creds),
                other => {
                    return Err(LedgerError::Kafka(format!(
                        "unsupported KAFKA_SASL_MECHANISM: {other}"
                    )));
                }
            };
            builder = builder.sasl_config(sasl);
        }

        let client = tokio::time::timeout(connect_timeout, builder.build())
            .await
            .map_err(|_| {
                LedgerError::Kafka(format!(
                    "rskafka connect timed out after {}ms",
                    connect_timeout.as_millis()
                ))
            })?
            .map_err(|e| LedgerError::Kafka(format!("rskafka connect failed: {e}")))?;

        Ok(Self {
            client,
            partitions: RwLock::new(HashMap::new()),
        })
    }

    async fn partition_client(&self, topic: &str) -> Result<Arc<PartitionClient>, LedgerError> {
        if let Some(existing) = self.partitions.read().await.get(topic) {
            return Ok(Arc::clone(existing));
        }

        // Fast path: bind directly to an existing topic without issuing a CreateTopics Admin RPC
        // (avoids unnecessary controller calls and TopicAlreadyExists error logs on managed clusters).
        let pc = match tokio::time::timeout(
            KAFKA_IO_TIMEOUT,
            self.client
                .partition_client(topic, 0, UnknownTopicHandling::Error),
        )
        .await
        {
            Ok(Ok(pc)) => pc,
            Ok(Err(RskafkaError::ServerError {
                protocol_error: KafkaProtocolError::UnknownTopicOrPartition,
                ..
            })) => {
                // Topic does not exist yet (e.g., fresh Redpanda CI container): attempt bounded
                // topic creation and retry partition discovery.
                if let Ok(ctrl) = self.client.controller_client() {
                    let _ = tokio::time::timeout(
                        KAFKA_IO_TIMEOUT,
                        ctrl.create_topic(topic, 1, 1, 5_000),
                    )
                    .await;
                }
                tokio::time::timeout(
                    KAFKA_IO_TIMEOUT,
                    self.client
                        .partition_client(topic, 0, UnknownTopicHandling::Retry),
                )
                .await
                .map_err(|_| {
                    LedgerError::Kafka("partition_client timed out after 10s".to_string())
                })?
                .map_err(|e| LedgerError::Kafka(format!("partition_client failed: {e}")))?
            }
            Ok(Err(e)) => {
                return Err(LedgerError::Kafka(format!("partition_client failed: {e}")));
            }
            Err(_) => {
                return Err(LedgerError::Kafka(
                    "partition_client timed out after 10s".to_string(),
                ));
            }
        };

        let arc = Arc::new(pc);
        self.partitions
            .write()
            .await
            .insert(topic.to_string(), Arc::clone(&arc));
        Ok(arc)
    }
}

#[async_trait]
impl EventStream for RskafkaBroker {
    fn mode_name(&self) -> &'static str {
        "rskafka"
    }

    async fn earliest_offset(&self, topic: &str) -> Result<i64, LedgerError> {
        let pc = self.partition_client(topic).await?;
        tokio::time::timeout(KAFKA_IO_TIMEOUT, pc.get_offset(OffsetAt::Earliest))
            .await
            .map_err(|_| LedgerError::Kafka("get_offset earliest timed out after 10s".to_string()))?
            .map_err(|e| LedgerError::Kafka(format!("get_offset earliest failed: {e}")))
    }

    async fn high_watermark(&self, topic: &str) -> Result<i64, LedgerError> {
        let pc = self.partition_client(topic).await?;
        tokio::time::timeout(KAFKA_IO_TIMEOUT, pc.get_offset(OffsetAt::Latest))
            .await
            .map_err(|_| LedgerError::Kafka("get_offset latest timed out after 10s".to_string()))?
            .map_err(|e| LedgerError::Kafka(format!("get_offset latest failed: {e}")))
    }

    async fn publish_record(
        &self,
        topic: &str,
        key: String,
        value: Vec<u8>,
        headers: BTreeMap<String, Vec<u8>>,
    ) -> Result<i64, LedgerError> {
        let pc = self.partition_client(topic).await?;
        let record = Record {
            key: Some(key.into_bytes()),
            value: Some(value),
            headers,
            timestamp: Utc::now(),
        };
        let offsets = tokio::time::timeout(
            KAFKA_IO_TIMEOUT,
            pc.produce(vec![record], Compression::NoCompression),
        )
        .await
        .map_err(|_| LedgerError::Kafka("rskafka produce timed out after 10s".to_string()))?
        .map_err(|e| LedgerError::Kafka(format!("rskafka produce failed: {e}")))?;
        offsets
            .into_iter()
            .next()
            .ok_or_else(|| LedgerError::Kafka("rskafka produce returned zero offsets".to_string()))
    }
}

struct BrokerSlot {
    generation: u64,
    inner: Option<Arc<dyn EventStream>>,
    last_attempt: Option<Instant>,
    last_error: Option<String>,
}

/// Fault-tolerant Kafka stream wrapper.
///
/// If the configured Kafka cluster is unreachable at startup or drops mid-run, this wrapper
/// transitions cleanly into `"rskafka-degraded"` mode instead of crashing the service. Pending
/// outbox rows remain durably buffered in PostgreSQL until a cooldown-gated reconnect succeeds.
pub struct ResilientKafkaBroker {
    brokers_label: String,
    connector: BrokerConnectorFn,
    reconnect_interval: Duration,
    redact_secret: Option<String>,
    degraded: AtomicBool,
    slot: RwLock<BrokerSlot>,
    reconnect_lock: Mutex<()>,
}

impl ResilientKafkaBroker {
    pub async fn connect_or_degraded(cfg: &AppConfig) -> Self {
        let brokers_label = cfg
            .kafka_brokers
            .clone()
            .unwrap_or_else(|| "<unset>".to_string());
        let reconnect_interval =
            Duration::from_secs(cfg.kafka_reconnect_interval_secs.clamp(1, 600));
        let redact_secret = cfg
            .kafka_sasl_password
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned);
        let cfg_clone = cfg.clone();
        let connector: BrokerConnectorFn = Arc::new(move || {
            let c = cfg_clone.clone();
            Box::pin(async move {
                let broker = RskafkaBroker::connect(&c).await?;
                Ok(Arc::new(broker) as Arc<dyn EventStream>)
            })
        });
        Self::connect_or_degraded_with_connector_and_redaction(
            brokers_label,
            reconnect_interval,
            connector,
            redact_secret,
        )
        .await
    }

    pub async fn connect_or_degraded_with_connector(
        brokers_label: impl Into<String>,
        reconnect_interval: Duration,
        connector: BrokerConnectorFn,
    ) -> Self {
        Self::connect_or_degraded_with_connector_and_redaction(
            brokers_label,
            reconnect_interval,
            connector,
            None,
        )
        .await
    }

    pub async fn connect_or_degraded_with_connector_and_redaction(
        brokers_label: impl Into<String>,
        reconnect_interval: Duration,
        connector: BrokerConnectorFn,
        redact_secret: Option<String>,
    ) -> Self {
        let brokers_label = brokers_label.into();
        let result = (connector)().await;
        let finished_at = Instant::now();
        match result {
            Ok(inner) => {
                info!(
                    brokers = %brokers_label,
                    "connected to Kafka broker via rskafka + rustls"
                );
                Self {
                    brokers_label,
                    connector,
                    reconnect_interval,
                    redact_secret,
                    degraded: AtomicBool::new(false),
                    slot: RwLock::new(BrokerSlot {
                        generation: 1,
                        inner: Some(inner),
                        last_attempt: Some(finished_at),
                        last_error: None,
                    }),
                    reconnect_lock: Mutex::new(()),
                }
            }
            Err(err) => {
                let err_msg = sanitize_error_message(&err.to_string(), redact_secret.as_deref());
                warn!(
                    brokers = %brokers_label,
                    error = %err_msg,
                    reconnect_interval_secs = reconnect_interval.as_secs(),
                    "Kafka broker unreachable at startup; entering degraded outbox-buffered mode"
                );
                Self {
                    brokers_label,
                    connector,
                    reconnect_interval,
                    redact_secret,
                    degraded: AtomicBool::new(true),
                    slot: RwLock::new(BrokerSlot {
                        generation: 0,
                        inner: None,
                        last_attempt: Some(finished_at),
                        last_error: Some(err_msg),
                    }),
                    reconnect_lock: Mutex::new(()),
                }
            }
        }
    }

    pub async fn last_error(&self) -> Option<String> {
        self.slot.read().await.last_error.clone()
    }

    async fn mark_degraded(&self, failed_generation: u64, err: &LedgerError) {
        let err_msg = sanitize_error_message(&err.to_string(), self.redact_secret.as_deref());
        let transitioned_to_degraded = {
            let mut guard = self.slot.write().await;
            // Ignore stale failures from an older client generation that has already been replaced
            // by a newer successful reconnect.
            if guard.generation != failed_generation {
                return;
            }
            guard.inner = None;
            guard.last_attempt = Some(Instant::now());
            guard.last_error = Some(err_msg.clone());
            // Keep `degraded` atomic synchronized strictly inside the slot write lock.
            !self.degraded.swap(true, Ordering::AcqRel)
        };
        if transitioned_to_degraded {
            warn!(
                brokers = %self.brokers_label,
                error = %err_msg,
                "Kafka broker I/O failed; transitioning to degraded outbox-buffered mode"
            );
        }
    }

    async fn active_client(&self) -> Result<(u64, Arc<dyn EventStream>), LedgerError> {
        {
            let guard = self.slot.read().await;
            if let Some(inner) = guard.inner.as_ref() {
                return Ok((guard.generation, Arc::clone(inner)));
            }
        }
        if self.try_reconnect().await {
            let guard = self.slot.read().await;
            if let Some(inner) = guard.inner.as_ref() {
                return Ok((guard.generation, Arc::clone(inner)));
            }
        }
        Err(LedgerError::Kafka(
            "kafka broker degraded (unreachable); outbox rows buffered in store".to_string(),
        ))
    }
}

#[async_trait]
impl EventStream for ResilientKafkaBroker {
    fn mode_name(&self) -> &'static str {
        if self.degraded.load(Ordering::Acquire) {
            "rskafka-degraded"
        } else {
            "rskafka"
        }
    }

    fn is_degraded(&self) -> bool {
        self.degraded.load(Ordering::Acquire)
    }

    async fn try_reconnect(&self) -> bool {
        if !self.degraded.load(Ordering::Acquire) {
            return true;
        }
        {
            let guard = self.slot.read().await;
            if guard.inner.is_some() {
                return true;
            }
            if let Some(last) = guard.last_attempt
                && last.elapsed() < self.reconnect_interval
            {
                return false;
            }
        }

        let _reconnecting = self.reconnect_lock.lock().await;
        {
            let guard = self.slot.read().await;
            if guard.inner.is_some() {
                return true;
            }
            if let Some(last) = guard.last_attempt
                && last.elapsed() < self.reconnect_interval
            {
                return false;
            }
        }

        let result = (self.connector)().await;
        // Measure cooldown from completion of the connect attempt so slow timeouts never cause
        // zero-cooldown back-to-back reconnect loops.
        let finished_at = Instant::now();
        match result {
            Ok(inner) => {
                {
                    let mut guard = self.slot.write().await;
                    guard.generation = guard.generation.wrapping_add(1).max(1);
                    guard.inner = Some(inner);
                    guard.last_attempt = Some(finished_at);
                    guard.last_error = None;
                    self.degraded.store(false, Ordering::Release);
                }
                info!(
                    brokers = %self.brokers_label,
                    "Kafka broker connection restored; leaving degraded mode"
                );
                true
            }
            Err(err) => {
                let err_msg =
                    sanitize_error_message(&err.to_string(), self.redact_secret.as_deref());
                {
                    let mut guard = self.slot.write().await;
                    guard.inner = None;
                    guard.last_attempt = Some(finished_at);
                    guard.last_error = Some(err_msg.clone());
                    self.degraded.store(true, Ordering::Release);
                }
                warn!(
                    brokers = %self.brokers_label,
                    error = %err_msg,
                    "Kafka broker reconnect attempt failed; remaining in degraded mode"
                );
                false
            }
        }
    }

    async fn earliest_offset(&self, topic: &str) -> Result<i64, LedgerError> {
        let (generation, inner) = self.active_client().await?;
        match inner.earliest_offset(topic).await {
            Ok(off) => Ok(off),
            Err(err) => {
                self.mark_degraded(generation, &err).await;
                Err(err)
            }
        }
    }

    async fn high_watermark(&self, topic: &str) -> Result<i64, LedgerError> {
        let (generation, inner) = self.active_client().await?;
        match inner.high_watermark(topic).await {
            Ok(off) => Ok(off),
            Err(err) => {
                self.mark_degraded(generation, &err).await;
                Err(err)
            }
        }
    }

    async fn publish_record(
        &self,
        topic: &str,
        key: String,
        value: Vec<u8>,
        headers: BTreeMap<String, Vec<u8>>,
    ) -> Result<i64, LedgerError> {
        let (generation, inner) = self.active_client().await?;
        match inner.publish_record(topic, key, value, headers).await {
            Ok(off) => Ok(off),
            Err(err) => {
                self.mark_degraded(generation, &err).await;
                Err(err)
            }
        }
    }
}

/// Connects to the configured Kafka broker with graceful degradation on startup failure, or
/// returns the bounded `MockKafkaBroker` when `KAFKA_BROKERS` is unset.
pub async fn connect_broker(cfg: &AppConfig) -> Arc<dyn EventStream> {
    match &cfg.kafka_brokers {
        Some(_) => Arc::new(ResilientKafkaBroker::connect_or_degraded(cfg).await),
        None => {
            info!("KAFKA_BROKERS unset; starting bounded MockKafkaBroker");
            Arc::new(MockKafkaBroker::new())
        }
    }
}

/// Strips optional Kafka URL schemes (`kafka://`, `ssl://`, `tls://`, `sasl_ssl://`,
/// `plaintext://`) and trailing paths so both TCP connect and `rustls` SNI receive `host:port`.
pub fn normalize_broker_addr(raw: &str) -> String {
    let mut cleaned = raw.trim();
    if let Some((scheme, rest)) = cleaned.split_once("://") {
        let lower = scheme.to_ascii_lowercase();
        if matches!(
            lower.as_str(),
            "kafka" | "ssl" | "tls" | "sasl_ssl" | "plaintext"
        ) {
            cleaned = rest;
        }
    }
    if let Some((host_port, _)) = cleaned.split_once('/') {
        cleaned = host_port;
    }
    cleaned.trim().to_string()
}

fn sanitize_error_message(msg: &str, secret: Option<&str>) -> String {
    match secret {
        Some(s) if !s.is_empty() => msg.replace(s, "[REDACTED]"),
        _ => msg.to_string(),
    }
}

#[allow(deprecated)] // ring is selected over aws-lc-rs so builds require zero cmake on host/distroless
pub fn build_rustls_client_config(
    ca_pem: Option<&str>,
) -> Result<Arc<rustls::ClientConfig>, LedgerError> {
    let mut root_store = rustls::RootCertStore::empty();
    root_store.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());

    if let Some(pem) = ca_pem {
        let normalized = pem
            .replace("\\r\\n", "\n")
            .replace("\\n", "\n")
            .replace("\r\n", "\n");
        let trimmed = normalized.trim();
        if !trimmed.is_empty() {
            let mut reader = BufReader::new(trimmed.as_bytes());
            let mut added = 0usize;
            for cert in rustls_pemfile::certs(&mut reader) {
                let der =
                    cert.map_err(|e| LedgerError::Kafka(format!("invalid CA PEM cert: {e}")))?;
                root_store
                    .add(der)
                    .map_err(|e| LedgerError::Kafka(format!("failed adding CA cert: {e}")))?;
                added += 1;
            }
            if added == 0 {
                return Err(LedgerError::Kafka(
                    "invalid CA PEM: no PEM certificates found".to_string(),
                ));
            }
        }
    }

    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let config = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|e| LedgerError::Kafka(format!("rustls protocol versions error: {e}")))?
        .with_root_certificates(root_store)
        .with_no_client_auth();

    Ok(Arc::new(config))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    #[test]
    fn rustls_client_config_loads_public_webpki_roots_without_custom_ca_pem() {
        let cfg = build_rustls_client_config(None)
            .expect("public WebPKI TLS config must succeed when KAFKA_CA_PEM/CERT_PATH unset");
        assert!(Arc::strong_count(&cfg) == 1);
    }

    #[test]
    fn rustls_client_config_rejects_corrupt_ca_pem() {
        let err = build_rustls_client_config(Some(
            "-----BEGIN CERTIFICATE-----\nnot-valid-base64!!!\n-----END CERTIFICATE-----\n",
        ))
        .expect_err("corrupt CA PEM must fail cleanly");
        assert!(err.to_string().contains("invalid CA PEM"));
    }

    #[test]
    fn rustls_client_config_rejects_non_pem_text_instead_of_silently_ignoring() {
        let err = build_rustls_client_config(Some("not-a-certificate-at-all"))
            .expect_err("non-PEM CA input must fail instead of silently adding 0 certs");
        assert!(err.to_string().contains("no PEM certificates found"));
    }

    #[test]
    fn normalize_broker_addr_strips_schemes_and_paths() {
        assert_eq!(
            normalize_broker_addr(" sasl_ssl://cluster-demo.eu.ntail.io:9092/ "),
            "cluster-demo.eu.ntail.io:9092"
        );
        assert_eq!(
            normalize_broker_addr("ssl://broker.example.com:9093"),
            "broker.example.com:9093"
        );
        assert_eq!(normalize_broker_addr("127.0.0.1:9092"), "127.0.0.1:9092");
    }

    #[tokio::test]
    async fn resilient_broker_stale_failure_cannot_clobber_reconnected_client() {
        let entered_gen1 = Arc::new(tokio::sync::Notify::new());
        let release_stale = Arc::new(tokio::sync::Notify::new());
        struct BarrierGen1Stream {
            entered: Arc<tokio::sync::Notify>,
            release: Arc<tokio::sync::Notify>,
        }
        #[async_trait]
        impl EventStream for BarrierGen1Stream {
            fn mode_name(&self) -> &'static str {
                "rskafka"
            }
            async fn earliest_offset(&self, _topic: &str) -> Result<i64, LedgerError> {
                self.entered.notify_one();
                self.release.notified().await;
                Err(LedgerError::Kafka("stale gen1 failure".to_string()))
            }
            async fn high_watermark(&self, _topic: &str) -> Result<i64, LedgerError> {
                Err(LedgerError::Kafka("gen1 fast failure".to_string()))
            }
            async fn publish_record(
                &self,
                _topic: &str,
                _key: String,
                _value: Vec<u8>,
                _headers: BTreeMap<String, Vec<u8>>,
            ) -> Result<i64, LedgerError> {
                Ok(0)
            }
        }

        let calls = Arc::new(AtomicUsize::new(0));
        let aba_connector: BrokerConnectorFn = {
            let entered = Arc::clone(&entered_gen1);
            let release = Arc::clone(&release_stale);
            let calls = Arc::clone(&calls);
            Arc::new(move || {
                let entered = Arc::clone(&entered);
                let release = Arc::clone(&release);
                let n = calls.fetch_add(1, Ordering::SeqCst);
                Box::pin(async move {
                    if n == 0 {
                        Ok(Arc::new(BarrierGen1Stream { entered, release })
                            as Arc<dyn EventStream>)
                    } else {
                        Ok(Arc::new(MockKafkaBroker::new()) as Arc<dyn EventStream>)
                    }
                })
            })
        };

        let aba_broker = Arc::new(
            ResilientKafkaBroker::connect_or_degraded_with_connector(
                "aba.example:9092",
                Duration::from_millis(15),
                aba_connector,
            )
            .await,
        );

        let b_stale = Arc::clone(&aba_broker);
        let stale_task = tokio::spawn(async move { b_stale.earliest_offset("t").await });
        entered_gen1.notified().await;

        // Task B fails fast on gen 1 -> marks degraded
        assert!(aba_broker.high_watermark("t").await.is_err());
        assert!(aba_broker.is_degraded());

        // Cooldown elapses -> reconnect installs healthy gen 2 (MockKafkaBroker)
        tokio::time::sleep(Duration::from_millis(25)).await;
        assert!(aba_broker.try_reconnect().await);
        assert!(!aba_broker.is_degraded());
        assert_eq!(aba_broker.mode_name(), "rskafka");

        // Now release Task A's stale gen-1 failure -> MUST NOT clobber healthy gen 2!
        release_stale.notify_one();
        assert!(stale_task.await.unwrap().is_err());
        assert!(!aba_broker.is_degraded());
        assert_eq!(aba_broker.mode_name(), "rskafka");
        assert_eq!(aba_broker.high_watermark("t").await.unwrap(), 0);
    }

    #[tokio::test]
    async fn resilient_broker_cooldown_starts_after_slow_connect_and_redacts_secret() {
        let attempts = Arc::new(AtomicUsize::new(0));
        let connector: BrokerConnectorFn = {
            let attempts = Arc::clone(&attempts);
            Arc::new(move || {
                let attempts = Arc::clone(&attempts);
                Box::pin(async move {
                    attempts.fetch_add(1, Ordering::SeqCst);
                    tokio::time::sleep(Duration::from_millis(45)).await;
                    Err(LedgerError::Kafka(
                        "auth error echoing top-secret-sasl-pw".to_string(),
                    ))
                })
            })
        };

        // Reconnect interval (30ms) < connect duration (45ms)
        let broker = ResilientKafkaBroker::connect_or_degraded_with_connector_and_redaction(
            "slow.invalid:9092",
            Duration::from_millis(30),
            connector,
            Some("top-secret-sasl-pw".to_string()),
        )
        .await;
        assert_eq!(attempts.load(Ordering::SeqCst), 1);
        assert!(broker.is_degraded());
        let last_err = broker.last_error().await.unwrap();
        assert!(!last_err.contains("top-secret-sasl-pw"));
        assert!(last_err.contains("[REDACTED]"));

        // Immediately after startup failure finishes, cooldown MUST still suppress reconnect
        assert!(!broker.try_reconnect().await);
        assert_eq!(attempts.load(Ordering::SeqCst), 1);

        // After cooldown elapses, second attempt executes (takes 45ms), then cooldown MUST AGAIN
        // suppress an immediate third attempt right after the second completes.
        tokio::time::sleep(Duration::from_millis(35)).await;
        assert!(!broker.try_reconnect().await);
        assert_eq!(attempts.load(Ordering::SeqCst), 2);
        assert!(!broker.try_reconnect().await);
        assert_eq!(attempts.load(Ordering::SeqCst), 2);
    }
}
