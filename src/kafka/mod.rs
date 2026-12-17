pub mod karapace;
pub mod producer;
pub mod rehydrator;

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::io::BufReader;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use chrono::Utc;
use rskafka::client::partition::{Compression, OffsetAt, PartitionClient, UnknownTopicHandling};
use rskafka::client::{Client, ClientBuilder, Credentials, SaslConfig};
use rskafka::record::Record;
use tokio::sync::RwLock;

use crate::config::AppConfig;
use crate::error::LedgerError;

pub const MAX_MOCK_KAFKA_RECORDS: usize = 10_000;
const KAFKA_IO_TIMEOUT: Duration = Duration::from_secs(10);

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
            next_offset: RwLock::new(0),
        }
    }

    pub async fn reset_topic_to_empty(&self) {
        let mut recs = self.records.write().await;
        let mut next = self.next_offset.write().await;
        recs.clear();
        *next = 0;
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
        let brokers_raw = cfg
            .kafka_brokers
            .as_deref()
            .ok_or_else(|| LedgerError::Kafka("KAFKA_BROKERS not set".to_string()))?;
        let brokers: Vec<String> = brokers_raw
            .split(',')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        if brokers.is_empty() {
            return Err(LedgerError::Kafka("KAFKA_BROKERS is empty".to_string()));
        }

        let mut builder = ClientBuilder::new(brokers)
            .client_id("veriledger".to_string())
            .max_message_size(128 * 1024);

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

        let client = tokio::time::timeout(KAFKA_IO_TIMEOUT, builder.build())
            .await
            .map_err(|_| LedgerError::Kafka("rskafka connect timed out after 10s".to_string()))?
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

        // Ensure topic exists when broker allows auto/controller creation
        if let Ok(ctrl) = self.client.controller_client() {
            let _ = ctrl.create_topic(topic, 1, 1, 5_000).await;
        }

        let pc = tokio::time::timeout(
            KAFKA_IO_TIMEOUT,
            self.client
                .partition_client(topic, 0, UnknownTopicHandling::Retry),
        )
        .await
        .map_err(|_| LedgerError::Kafka("partition_client timed out after 10s".to_string()))?
        .map_err(|e| LedgerError::Kafka(format!("partition_client failed: {e}")))?;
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

#[allow(deprecated)] // ring is selected over aws-lc-rs so builds require zero cmake on host/distroless
fn build_rustls_client_config(
    ca_pem: Option<&str>,
) -> Result<Arc<rustls::ClientConfig>, LedgerError> {
    let mut root_store = rustls::RootCertStore::empty();
    root_store.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());

    if let Some(pem) = ca_pem {
        let mut reader = BufReader::new(pem.as_bytes());
        for cert in rustls_pemfile::certs(&mut reader) {
            let der = cert.map_err(|e| LedgerError::Kafka(format!("invalid CA PEM cert: {e}")))?;
            root_store
                .add(der)
                .map_err(|e| LedgerError::Kafka(format!("failed adding CA cert: {e}")))?;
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
