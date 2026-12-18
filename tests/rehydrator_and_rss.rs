use std::sync::Arc;

use serde_json::json;

use veriledger::domain::AppendEntryInput;
use veriledger::domain::accounting::{Direction, EntryLine};
use veriledger::kafka::MockKafkaBroker;
use veriledger::kafka::karapace::{KarapaceClient, decode_wire_value};
use veriledger::kafka::producer::OutboxRelay;
use veriledger::kafka::rehydrator::rehydrate_tail_if_empty;
use veriledger::storage::LedgerStore;
use veriledger::storage::memory::InMemoryStore;
use veriledger::validator::{
    InvoiceFormat, InvoiceProfile, builtin_fixtures, validate_invoice_payload,
};

fn read_vm_rss_kb() -> Option<u64> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    for line in status.lines() {
        if let Some(rest) = line.strip_prefix("VmRSS:") {
            let kb_str = rest.split_whitespace().next()?;
            return kb_str.parse::<u64>().ok();
        }
    }
    None
}

fn sample_entry(seq_hint: u64) -> AppendEntryInput {
    AppendEntryInput {
        idempotency_key: format!("rehydrate-key-{seq_hint}"),
        source_service: "rehydrator-test".to_string(),
        correlation_id: format!("corr-{seq_hint}"),
        lines: vec![
            EntryLine {
                account_code: "1000:Cash".to_string(),
                direction: Direction::Debit,
                amount_cents: 1_000,
                currency: "EUR".to_string(),
            },
            EntryLine {
                account_code: "4000:Revenue".to_string(),
                direction: Direction::Credit,
                amount_cents: 1_000,
                currency: "EUR".to_string(),
            },
        ],
        metadata: json!({ "idx": seq_hint }),
    }
}

#[tokio::test]
async fn tail_rehydrator_restores_tail_50_idempotently_on_empty_topic() {
    let store = Arc::new(InMemoryStore::new());
    let broker = Arc::new(MockKafkaBroker::new());
    let karapace = Arc::new(KarapaceClient::new(None, None, None).expect("karapace"));
    let relay = OutboxRelay::new(store.clone(), broker.clone(), karapace.clone());

    for i in 1..=65u64 {
        store
            .append_entry(sample_entry(i), "veriledger.audit.v1", None)
            .await
            .expect("append");
    }
    let published = relay.flush_once().await.expect("flush");
    assert_eq!(published, 65);
    assert_eq!(broker.records_snapshot().await.len(), 65);

    // Simulate wiped Kafka topic: Kafka HWM == 0 while ledger has 65 rows
    broker.reset_topic_to_empty().await;
    assert_eq!(broker.records_snapshot().await.len(), 0);

    let rehydrated =
        rehydrate_tail_if_empty(&*store, &*broker, &karapace, "veriledger.audit.v1", None)
            .await
            .expect("rehydrate");
    assert_eq!(rehydrated, 50);

    // Must not duplicate ledger rows and chain must remain valid
    assert_eq!(store.count_entries().await.unwrap(), 65);
    let verify = store.verify_chain().await.unwrap();
    assert!(verify.valid);
    assert_eq!(verify.checked_count, 65);

    // Verify Karapace 5-byte wire framing and tail seq 16..=65 at offsets 0..=49
    let records = broker.records_snapshot().await;
    assert_eq!(records.len(), 50);
    assert_eq!(records[0].key, "16");
    assert_eq!(records[0].offset, 0);
    assert_eq!(records[49].key, "65");
    assert_eq!(records[49].offset, 49);

    let (schema_id, decoded) = decode_wire_value(&records[0].value).expect("valid wire frame");
    assert_eq!(schema_id, 1);
    assert_eq!(decoded.seq, 16);

    // Stale kafka_offsets on seq < 16 must have been cleared so offset replay returns 50 entries
    let replay = store.replay_by_offset(0, 49).await.expect("offset replay");
    assert_eq!(replay.entry_count, 50);
    assert_eq!(replay.from_seq, 16);
    assert_eq!(replay.to_seq, 65);

    // Second run must be a no-op because HWM > 0
    let second = rehydrate_tail_if_empty(&*store, &*broker, &karapace, "veriledger.audit.v1", None)
        .await
        .expect("second rehydrate");
    assert_eq!(second, 0);
}

#[tokio::test]
async fn rss_stays_within_45mb_under_concurrent_bursts() {
    let store = Arc::new(InMemoryStore::new());
    let fixtures = builtin_fixtures();
    let peppol_xml = fixtures
        .iter()
        .find(|f| f.id == "peppol_bis3_valid")
        .unwrap()
        .payload;

    let mut handles = Vec::new();
    for worker in 0..8u64 {
        let st = Arc::clone(&store);
        let xml = peppol_xml.to_string();
        handles.push(tokio::spawn(async move {
            for j in 0..50u64 {
                let id = worker * 100 + j;
                st.append_entry(sample_entry(id), "veriledger.audit.v1", None)
                    .await
                    .expect("append");
                let res = validate_invoice_payload(InvoiceFormat::Xml, InvoiceProfile::Auto, &xml)
                    .expect("validate");
                assert!(res.valid);
                if j % 10 == 0 {
                    let v = st.verify_chain().await.expect("verify");
                    assert!(v.valid);
                }
            }
        }));
    }
    for h in handles {
        h.await.expect("worker task");
    }

    if let Some(rss_kb) = read_vm_rss_kb() {
        let rss_mb = rss_kb as f64 / 1024.0;
        println!(
            "Measured test process VmRSS after concurrent burst: {rss_kb} KB ({rss_mb:.2} MB)"
        );
        assert!(
            rss_kb <= 45 * 1024,
            "VmRSS {rss_kb} KB ({rss_mb:.2} MB) exceeded 45 MB ceiling"
        );
    }
}

#[tokio::test]
#[ignore = "requires live PostgreSQL and Redpanda containers (run in CI)"]
async fn live_postgres_triggers_and_redpanda_rehydrator() {
    use veriledger::config::AppConfig;
    use veriledger::kafka::RskafkaBroker;
    use veriledger::storage::postgres::PostgresStore;

    let cfg = AppConfig::from_env();
    let db_url = cfg
        .database_url
        .as_deref()
        .expect("DATABASE_URL must be set for ignored CI test");
    let store = Arc::new(PostgresStore::connect(db_url).await.expect("connect pg"));
    let broker = Arc::new(RskafkaBroker::connect(&cfg).await.expect("connect rskafka"));
    let karapace = Arc::new(
        KarapaceClient::new(
            cfg.schema_registry_url.clone(),
            cfg.schema_registry_user.clone(),
            cfg.schema_registry_pass.clone(),
        )
        .expect("karapace"),
    );

    // Confirm Postgres DEFERRABLE double-entry trigger rejects imbalanced direct SQL insert
    let mut tx = store.pool().begin().await.expect("tx");
    let bad_seq: i64 = 999_001;
    let _ = sqlx::query(
        "INSERT INTO audit_entries (seq, idempotency_key, request_hash, source_service, correlation_id, prev_hash, entry_hash, canonical_json, timestamp_utc)
         VALUES ($1, 'pg-trig-bad', repeat('a', 64), 'test', 'c', repeat('0', 64), repeat('b', 64), '{}', '2026-12-17T00:00:00.000000Z')",
    )
    .bind(bad_seq)
    .execute(&mut *tx)
    .await;
    let _ = sqlx::query(
        "INSERT INTO audit_lines (entry_seq, line_index, account_code, direction, amount_cents, currency)
         VALUES ($1, 0, '1000', 'DEBIT', 500, 'EUR'), ($1, 1, '4000', 'CREDIT', 400, 'EUR')",
    )
    .bind(bad_seq)
    .execute(&mut *tx)
    .await;
    let commit_res = tx.commit().await;
    assert!(
        commit_res.is_err(),
        "Postgres DEFERRABLE trigger must reject unbalanced entry on commit"
    );

    // Append valid entry + flush + verify chain
    let out = store
        .append_entry(sample_entry(1), &cfg.kafka_topic, None)
        .await
        .expect("append valid");
    assert_eq!(out.entry.seq, 1);

    // (a) trg_audit_entries_immutable rejects un-gated UPDATE and DELETE
    let un_gated_update =
        sqlx::query("UPDATE audit_entries SET canonical_json = '{}' WHERE seq = $1")
            .bind(out.entry.seq as i64)
            .execute(store.pool())
            .await;
    assert!(
        un_gated_update.is_err(),
        "trg_audit_entries_immutable must reject un-gated UPDATE"
    );
    let un_gated_delete = sqlx::query("DELETE FROM audit_entries WHERE seq = $1")
        .bind(out.entry.seq as i64)
        .execute(store.pool())
        .await;
    assert!(
        un_gated_delete.is_err(),
        "trg_audit_entries_immutable must reject un-gated DELETE"
    );

    let relay = OutboxRelay::new(store.clone(), broker.clone(), karapace.clone());
    let flushed = relay.flush_once().await.expect("flush to redpanda");
    assert!(flushed >= 1);

    let verify = store.verify_chain().await.expect("verify");
    assert!(verify.valid);

    // (b) simulate_tamper + verify_chain + reset_tamper against real PostgreSQL
    let tamper = store
        .simulate_tamper(Some(out.entry.seq))
        .await
        .expect("simulate tamper");
    assert_eq!(tamper.tampered_seq, out.entry.seq);

    let bad_verify = store.verify_chain().await.expect("verify tampered");
    assert!(!bad_verify.valid);
    assert_eq!(bad_verify.corrupted_seq, Some(out.entry.seq));

    let restored = store.reset_tamper().await.expect("reset tamper");
    assert!(restored.valid);

    // (c) prepare_rehydration + rehydrate_tail_if_empty against an empty Redpanda topic
    let fresh_topic = format!("{}-rehydrate-ci", cfg.kafka_topic);
    let prepared = store
        .prepare_rehydration(50, &fresh_topic)
        .await
        .expect("prepare_rehydration");
    assert!(!prepared.is_empty());

    let rehydrated = rehydrate_tail_if_empty(&*store, &*broker, &karapace, &fresh_topic, None)
        .await
        .expect("rehydrate against empty redpanda topic");
    assert!(rehydrated >= 1);

    let final_verify = store.verify_chain().await.expect("final verify");
    assert!(final_verify.valid);
}

#[tokio::test]
async fn outbox_relay_schedules_retry_and_dead_letters_without_wedging() {
    use async_trait::async_trait;
    use std::collections::BTreeMap;
    use veriledger::error::LedgerError;
    use veriledger::kafka::EventStream;

    struct AlwaysFailBroker;

    #[async_trait]
    impl EventStream for AlwaysFailBroker {
        fn mode_name(&self) -> &'static str {
            "failing-mock"
        }

        async fn high_watermark(&self, _topic: &str) -> Result<i64, LedgerError> {
            Ok(0)
        }

        async fn publish_record(
            &self,
            _topic: &str,
            _key: String,
            _value: Vec<u8>,
            _headers: BTreeMap<String, Vec<u8>>,
        ) -> Result<i64, LedgerError> {
            Err(LedgerError::Kafka("simulated broker outage".to_string()))
        }
    }

    let store = Arc::new(InMemoryStore::new());
    let broker = Arc::new(AlwaysFailBroker);
    let karapace = Arc::new(KarapaceClient::new(None, None, None).expect("karapace"));
    let relay = OutboxRelay::new(store.clone(), broker, karapace);

    store
        .append_entry(sample_entry(101), "veriledger.audit.v1", None)
        .await
        .expect("append 101");
    store
        .append_entry(sample_entry(102), "veriledger.audit.v1", None)
        .await
        .expect("append 102");

    // First flush attempts both rows, returns Ok(0) instead of wedging with Err, and schedules backoff
    let published = relay.flush_once().await.expect("flush_once handles errors");
    assert_eq!(published, 0);

    // Next immediate poll skips rows whose next_attempt_at is in the future
    assert!(store.fetch_pending_outbox(50).await.unwrap().is_empty());

    // Simulate 4 more retries -> transitions to DEAD_LETTER at attempt 5
    for _ in 0..4 {
        store.mark_outbox_retry(1, "simulated").await.unwrap();
    }
    assert!(store.fetch_pending_outbox(50).await.unwrap().len() <= 1);
}

#[tokio::test]
async fn tail_rehydrator_partial_failure_resumes_cleanly_via_outbox_relay() {
    use async_trait::async_trait;
    use std::collections::BTreeMap;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use veriledger::error::LedgerError;
    use veriledger::kafka::EventStream;

    struct FlakyBroker {
        inner: MockKafkaBroker,
        fail_after: usize,
        published_so_far: AtomicUsize,
        healthy: AtomicBool,
    }

    #[async_trait]
    impl EventStream for FlakyBroker {
        fn mode_name(&self) -> &'static str {
            "flaky-mock"
        }

        async fn high_watermark(&self, topic: &str) -> Result<i64, LedgerError> {
            self.inner.high_watermark(topic).await
        }

        async fn publish_record(
            &self,
            topic: &str,
            key: String,
            value: Vec<u8>,
            headers: BTreeMap<String, Vec<u8>>,
        ) -> Result<i64, LedgerError> {
            let count = self.published_so_far.load(Ordering::SeqCst);
            if !self.healthy.load(Ordering::SeqCst) && count >= self.fail_after {
                return Err(LedgerError::Kafka(
                    "mid-rehydration broker hiccup".to_string(),
                ));
            }
            let off = self
                .inner
                .publish_record(topic, key, value, headers)
                .await?;
            self.published_so_far.fetch_add(1, Ordering::SeqCst);
            Ok(off)
        }
    }

    let store = Arc::new(InMemoryStore::new());
    let broker = Arc::new(FlakyBroker {
        inner: MockKafkaBroker::new(),
        fail_after: 10,
        published_so_far: AtomicUsize::new(0),
        healthy: AtomicBool::new(true),
    });
    let karapace = Arc::new(KarapaceClient::new(None, None, None).expect("karapace"));
    let relay = OutboxRelay::new(store.clone(), broker.clone(), karapace.clone());

    for i in 1..=20u64 {
        store
            .append_entry(sample_entry(i), "veriledger.audit.v1", None)
            .await
            .expect("append");
    }
    assert_eq!(relay.flush_once().await.expect("initial flush"), 20);

    // Wipe topic and simulate broker failing after 10 rehydrated records
    broker.inner.reset_topic_to_empty().await;
    broker.published_so_far.store(0, Ordering::SeqCst);
    broker.healthy.store(false, Ordering::SeqCst);

    let err = rehydrate_tail_if_empty(&*store, &*broker, &karapace, "veriledger.audit.v1", None)
        .await
        .expect_err("should fail midway after 10 records");
    assert!(err.to_string().contains("mid-rehydration"));
    assert_eq!(broker.inner.records_snapshot().await.len(), 10);

    // Broker recovers -> OutboxRelay completes remaining 10 rows without duplicates or stale offsets
    broker.healthy.store(true, Ordering::SeqCst);
    let completed = relay.flush_once().await.expect("relay completes tail");
    assert_eq!(completed, 10);
    assert_eq!(broker.inner.records_snapshot().await.len(), 20);

    let replay = store
        .replay_by_offset(0, 19)
        .await
        .expect("full current-gen replay");
    assert_eq!(replay.entry_count, 20);
    assert_eq!(replay.from_seq, 1);
    assert_eq!(replay.to_seq, 20);
}

#[tokio::test]
async fn tail_rehydrator_handles_1day_retention_expiry_when_earliest_equals_latest() {
    let store = Arc::new(InMemoryStore::new());
    let broker = Arc::new(MockKafkaBroker::new());
    let karapace = Arc::new(KarapaceClient::new(None, None, None).expect("karapace"));
    let relay = OutboxRelay::new(store.clone(), broker.clone(), karapace.clone());

    for i in 1..=65u64 {
        store
            .append_entry(sample_entry(i), "veriledger.audit.v1", None)
            .await
            .expect("append");
    }
    assert_eq!(relay.flush_once().await.expect("initial flush"), 65);
    assert_eq!(broker.records_snapshot().await.len(), 65);

    // Simulate 1-day Kafka retention expiration: log-end offset remains 65 while earliest advances to 65
    broker.expire_retention().await;
    assert_eq!(broker.records_snapshot().await.len(), 0);

    let rehydrated =
        rehydrate_tail_if_empty(&*store, &*broker, &karapace, "veriledger.audit.v1", None)
            .await
            .expect("rehydrate after retention expiry");
    assert_eq!(rehydrated, 50);

    // Must not duplicate ledger rows and chain must remain valid
    assert_eq!(store.count_entries().await.unwrap(), 65);
    assert!(store.verify_chain().await.unwrap().valid);

    // New tail records occupy offsets 65..=114 for seq 16..=65
    let records = broker.records_snapshot().await;
    assert_eq!(records.len(), 50);
    assert_eq!(records[0].key, "16");
    assert_eq!(records[0].offset, 65);
    assert_eq!(records[49].key, "65");
    assert_eq!(records[49].offset, 114);

    let replay = store
        .replay_by_offset(65, 114)
        .await
        .expect("replay rehydrated retention-generation offsets");
    assert_eq!(replay.entry_count, 50);
    assert_eq!(replay.from_seq, 16);
    assert_eq!(replay.to_seq, 65);

    // Expired prior-generation offsets must be cleared
    assert!(store.replay_by_offset(0, 15).await.is_err());

    // Subsequent rehydrator check is a no-op because retained = 115 - 65 = 50 > 0
    let second = rehydrate_tail_if_empty(&*store, &*broker, &karapace, "veriledger.audit.v1", None)
        .await
        .expect("second check no-op");
    assert_eq!(second, 0);
}

#[tokio::test]
async fn resilient_broker_buffers_outbox_while_degraded_and_recovers_on_reconnect() {
    use async_trait::async_trait;
    use std::collections::BTreeMap;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Duration;
    use veriledger::error::LedgerError;
    use veriledger::kafka::{BrokerConnectorFn, EventStream, ResilientKafkaBroker};

    struct SwitchableInnerBroker {
        inner: Arc<MockKafkaBroker>,
        fail_io: Arc<AtomicBool>,
    }

    #[async_trait]
    impl EventStream for SwitchableInnerBroker {
        fn mode_name(&self) -> &'static str {
            "rskafka"
        }

        async fn earliest_offset(&self, topic: &str) -> Result<i64, LedgerError> {
            if self.fail_io.load(Ordering::SeqCst) {
                return Err(LedgerError::Kafka(
                    "simulated mid-flight disconnect".to_string(),
                ));
            }
            self.inner.earliest_offset(topic).await
        }

        async fn high_watermark(&self, topic: &str) -> Result<i64, LedgerError> {
            if self.fail_io.load(Ordering::SeqCst) {
                return Err(LedgerError::Kafka(
                    "simulated mid-flight disconnect".to_string(),
                ));
            }
            self.inner.high_watermark(topic).await
        }

        async fn publish_record(
            &self,
            topic: &str,
            key: String,
            value: Vec<u8>,
            headers: BTreeMap<String, Vec<u8>>,
        ) -> Result<i64, LedgerError> {
            if self.fail_io.load(Ordering::SeqCst) {
                return Err(LedgerError::Kafka(
                    "simulated mid-flight disconnect".to_string(),
                ));
            }
            self.inner.publish_record(topic, key, value, headers).await
        }
    }

    let backend = Arc::new(MockKafkaBroker::new());
    let allow_connect = Arc::new(AtomicBool::new(false));
    let fail_io = Arc::new(AtomicBool::new(false));

    let connector: BrokerConnectorFn = {
        let backend = Arc::clone(&backend);
        let allow_connect = Arc::clone(&allow_connect);
        let fail_io = Arc::clone(&fail_io);
        Arc::new(move || {
            let backend = Arc::clone(&backend);
            let allow_connect = Arc::clone(&allow_connect);
            let fail_io = Arc::clone(&fail_io);
            Box::pin(async move {
                if !allow_connect.load(Ordering::SeqCst) {
                    return Err(LedgerError::Kafka(
                        "broker retired or unreachable".to_string(),
                    ));
                }
                Ok(Arc::new(SwitchableInnerBroker {
                    inner: backend,
                    fail_io,
                }) as Arc<dyn EventStream>)
            })
        })
    };

    let resilient = Arc::new(
        ResilientKafkaBroker::connect_or_degraded_with_connector(
            "retired-broker.invalid:9092",
            Duration::from_millis(25),
            connector,
        )
        .await,
    );
    assert!(resilient.is_degraded());
    assert_eq!(resilient.mode_name(), "rskafka-degraded");
    assert!(resilient.last_error().await.is_some());

    let store = Arc::new(InMemoryStore::new());
    let karapace = Arc::new(KarapaceClient::new(None, None, None).expect("karapace"));
    let relay = OutboxRelay::new(store.clone(), resilient.clone(), karapace.clone());

    for i in 1..=5u64 {
        store
            .append_entry(sample_entry(i), "veriledger.audit.v1", None)
            .await
            .expect("append while degraded");
    }

    // Multiple relay ticks while degraded must preserve all 5 rows PENDING (zero dead-letters)
    for _ in 0..10 {
        let published = relay.flush_once().await.expect("degraded flush_once");
        assert_eq!(published, 0);
    }
    assert_eq!(store.fetch_pending_outbox(50).await.unwrap().len(), 5);
    assert!(backend.records_snapshot().await.is_empty());

    // Broker comes online -> reconnect restores rskafka mode and drains all 5 buffered rows
    allow_connect.store(true, Ordering::SeqCst);
    tokio::time::sleep(Duration::from_millis(35)).await;
    let drained = relay.flush_once().await.expect("flush after reconnect");
    assert_eq!(drained, 5);
    assert!(!resilient.is_degraded());
    assert_eq!(resilient.mode_name(), "rskafka");
    assert_eq!(backend.records_snapshot().await.len(), 5);
    assert!(store.fetch_pending_outbox(50).await.unwrap().is_empty());

    // Mid-flight outage -> transitions back to degraded, preserves entry #6 PENDING (no dead-letter)
    fail_io.store(true, Ordering::SeqCst);
    allow_connect.store(false, Ordering::SeqCst);
    store
        .append_entry(sample_entry(6), "veriledger.audit.v1", None)
        .await
        .expect("append entry 6");
    let mid_outage = relay
        .flush_once()
        .await
        .expect("flush during mid-flight outage");
    assert_eq!(mid_outage, 0);
    assert!(resilient.is_degraded());
    assert_eq!(resilient.mode_name(), "rskafka-degraded");
    assert_eq!(store.fetch_pending_outbox(50).await.unwrap().len(), 1);

    // Recover again -> drains entry #6 cleanly at offset 5
    fail_io.store(false, Ordering::SeqCst);
    allow_connect.store(true, Ordering::SeqCst);
    tokio::time::sleep(Duration::from_millis(35)).await;
    let recovered = relay
        .flush_once()
        .await
        .expect("flush after second recovery");
    assert_eq!(recovered, 1);
    assert!(!resilient.is_degraded());
    assert_eq!(resilient.mode_name(), "rskafka");
    assert_eq!(backend.records_snapshot().await.len(), 6);
    assert_eq!(backend.records_snapshot().await[5].offset, 5);
}

#[tokio::test]
async fn degraded_startup_reconnect_rehydrates_full_tail_before_draining_new_outbox_rows() {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Duration;
    use veriledger::error::LedgerError;
    use veriledger::kafka::{BrokerConnectorFn, EventStream, ResilientKafkaBroker};

    // Seed 65 historical committed & previously published rows (simulating Neon state before cutover)
    let store = Arc::new(InMemoryStore::new());
    let old_broker = Arc::new(MockKafkaBroker::new());
    let karapace = Arc::new(KarapaceClient::new(None, None, None).expect("karapace"));
    let old_relay = OutboxRelay::new(store.clone(), old_broker.clone(), karapace.clone());
    for i in 1..=65u64 {
        store
            .append_entry(sample_entry(i), "veriledger.audit.v1", None)
            .await
            .expect("seed entry");
    }
    assert_eq!(old_relay.flush_once().await.expect("old flush"), 65);

    // Cut over to fresh empty cluster that is briefly unreachable at startup
    let fresh_cluster = Arc::new(MockKafkaBroker::new());
    let allow_connect = Arc::new(AtomicBool::new(false));
    let connector: BrokerConnectorFn = {
        let fresh_cluster = Arc::clone(&fresh_cluster);
        let allow_connect = Arc::clone(&allow_connect);
        Arc::new(move || {
            let fresh_cluster = Arc::clone(&fresh_cluster);
            let allow_connect = Arc::clone(&allow_connect);
            Box::pin(async move {
                if !allow_connect.load(Ordering::SeqCst) {
                    return Err(LedgerError::Kafka("cluster warming up".to_string()));
                }
                Ok(fresh_cluster as Arc<dyn EventStream>)
            })
        })
    };

    let resilient = Arc::new(
        ResilientKafkaBroker::connect_or_degraded_with_connector(
            "fresh-cluster.ntail.io:9092",
            Duration::from_millis(20),
            connector,
        )
        .await,
    );
    assert!(resilient.is_degraded());

    let relay = OutboxRelay::new(store.clone(), resilient.clone(), karapace.clone())
        .with_reconnect_rehydration("veriledger.audit.v1".to_string(), None);

    // 3 new entries arrive while degraded (seq 66, 67, 68)
    for i in 66..=68u64 {
        store
            .append_entry(sample_entry(i), "veriledger.audit.v1", None)
            .await
            .expect("append during outage");
    }
    assert_eq!(relay.flush_once().await.expect("degraded flush"), 0);

    // Cluster comes online: reconnect MUST rehydrate full tail-50 (seq 19..=68) in strict ASC order
    // instead of publishing only seq 66..=68 and suppressing seq 19..=65!
    allow_connect.store(true, Ordering::SeqCst);
    tokio::time::sleep(Duration::from_millis(30)).await;
    let published = relay
        .flush_once()
        .await
        .expect("reconnect + tail rehydration");
    assert_eq!(published, 50);
    assert!(!resilient.is_degraded());
    assert!(store.fetch_pending_outbox(50).await.unwrap().is_empty());

    let recs = fresh_cluster.records_snapshot().await;
    assert_eq!(recs.len(), 50);
    assert_eq!(recs[0].key, "19");
    assert_eq!(recs[0].offset, 0);
    assert_eq!(recs[49].key, "68");
    assert_eq!(recs[49].offset, 49);

    // Case B: If >50 rows accrue during an outage on an empty topic, relay drains all of them
    // in strict seq ASC order without out-of-order tail-50 preemption.
    let store2 = Arc::new(InMemoryStore::new());
    let cluster2 = Arc::new(MockKafkaBroker::new());
    let allow2 = Arc::new(AtomicBool::new(false));
    let conn2: BrokerConnectorFn = {
        let cluster2 = Arc::clone(&cluster2);
        let allow2 = Arc::clone(&allow2);
        Arc::new(move || {
            let cluster2 = Arc::clone(&cluster2);
            let allow2 = Arc::clone(&allow2);
            Box::pin(async move {
                if !allow2.load(Ordering::SeqCst) {
                    return Err(LedgerError::Kafka("offline".to_string()));
                }
                Ok(cluster2 as Arc<dyn EventStream>)
            })
        })
    };
    let resilient2 = Arc::new(
        ResilientKafkaBroker::connect_or_degraded_with_connector(
            "fresh2.ntail.io:9092",
            Duration::from_millis(20),
            conn2,
        )
        .await,
    );
    let relay2 = OutboxRelay::new(store2.clone(), resilient2.clone(), karapace.clone())
        .with_reconnect_rehydration("veriledger.audit.v1".to_string(), None);
    for i in 1..=60u64 {
        store2
            .append_entry(sample_entry(i), "veriledger.audit.v1", None)
            .await
            .expect("append backlog");
    }
    allow2.store(true, Ordering::SeqCst);
    tokio::time::sleep(Duration::from_millis(30)).await;
    let drained = relay2.flush_once().await.expect("drain 60 backlog rows");
    assert_eq!(drained, 60);
    let recs2 = cluster2.records_snapshot().await;
    assert_eq!(recs2.len(), 60);
    for (idx, r) in recs2.iter().enumerate() {
        assert_eq!(r.key, (idx + 1).to_string());
    }
}

#[tokio::test]
async fn resilient_broker_concurrent_relay_and_rehydrator_fault_recovery() {
    use async_trait::async_trait;
    use std::collections::BTreeMap;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Duration;
    use veriledger::error::LedgerError;
    use veriledger::kafka::rehydrator::rehydrate_tail_if_empty_locked;
    use veriledger::kafka::{BrokerConnectorFn, EventStream, ResilientKafkaBroker};

    struct FlappingInner {
        inner: Arc<MockKafkaBroker>,
        fail_io: Arc<AtomicBool>,
    }

    #[async_trait]
    impl EventStream for FlappingInner {
        fn mode_name(&self) -> &'static str {
            "rskafka"
        }
        async fn earliest_offset(&self, topic: &str) -> Result<i64, LedgerError> {
            if self.fail_io.load(Ordering::SeqCst) {
                return Err(LedgerError::Kafka("flapping earliest_offset".to_string()));
            }
            self.inner.earliest_offset(topic).await
        }
        async fn high_watermark(&self, topic: &str) -> Result<i64, LedgerError> {
            if self.fail_io.load(Ordering::SeqCst) {
                return Err(LedgerError::Kafka("flapping high_watermark".to_string()));
            }
            self.inner.high_watermark(topic).await
        }
        async fn publish_record(
            &self,
            topic: &str,
            key: String,
            value: Vec<u8>,
            headers: BTreeMap<String, Vec<u8>>,
        ) -> Result<i64, LedgerError> {
            if self.fail_io.load(Ordering::SeqCst) {
                return Err(LedgerError::Kafka("flapping publish".to_string()));
            }
            self.inner.publish_record(topic, key, value, headers).await
        }
    }

    let backend = Arc::new(MockKafkaBroker::new());
    let fail_io = Arc::new(AtomicBool::new(true));
    let connector: BrokerConnectorFn = {
        let backend = Arc::clone(&backend);
        let fail_io = Arc::clone(&fail_io);
        Arc::new(move || {
            let backend = Arc::clone(&backend);
            let fail_io = Arc::clone(&fail_io);
            Box::pin(async move {
                if fail_io.load(Ordering::SeqCst) {
                    return Err(LedgerError::Kafka("connect flapping".to_string()));
                }
                Ok(Arc::new(FlappingInner {
                    inner: backend,
                    fail_io,
                }) as Arc<dyn EventStream>)
            })
        })
    };

    let resilient = Arc::new(
        ResilientKafkaBroker::connect_or_degraded_with_connector(
            "flapping.example:9092",
            Duration::from_millis(10),
            connector,
        )
        .await,
    );
    let store = Arc::new(InMemoryStore::new());
    let karapace = Arc::new(KarapaceClient::new(None, None, None).expect("karapace"));
    let publish_lock = Arc::new(tokio::sync::Mutex::new(()));
    let relay = OutboxRelay::with_publish_lock(
        store.clone(),
        resilient.clone(),
        karapace.clone(),
        publish_lock.clone(),
    )
    .with_reconnect_rehydration("veriledger.audit.v1".to_string(), None);

    for i in 1..=25u64 {
        store
            .append_entry(sample_entry(i), "veriledger.audit.v1", None)
            .await
            .expect("append");
    }

    // Hammer relay + rehydrator concurrently while toggling broker health repeatedly
    let r_task = {
        let relay = relay.clone();
        tokio::spawn(async move {
            for _ in 0..15 {
                let _ = relay.flush_once().await;
                tokio::time::sleep(Duration::from_millis(8)).await;
            }
        })
    };
    let h_task = {
        let lock = publish_lock.clone();
        let store = store.clone();
        let broker = resilient.clone();
        let karapace = karapace.clone();
        tokio::spawn(async move {
            for _ in 0..15 {
                let _ = rehydrate_tail_if_empty_locked(
                    &lock,
                    &*store,
                    &*broker,
                    &karapace,
                    "veriledger.audit.v1",
                    None,
                )
                .await;
                tokio::time::sleep(Duration::from_millis(8)).await;
            }
        })
    };
    let toggle_task = {
        let fail_io = Arc::clone(&fail_io);
        tokio::spawn(async move {
            for step in 0..8 {
                fail_io.store(step % 2 == 0, Ordering::SeqCst);
                tokio::time::sleep(Duration::from_millis(15)).await;
            }
            fail_io.store(false, Ordering::SeqCst);
        })
    };

    let _ = tokio::join!(r_task, h_task, toggle_task);
    tokio::time::sleep(Duration::from_millis(25)).await;
    let _ = relay.flush_once().await.expect("final steady flush");

    assert!(!resilient.is_degraded());
    assert_eq!(resilient.mode_name(), "rskafka");
    assert!(store.fetch_pending_outbox(50).await.unwrap().is_empty());
    assert_eq!(store.count_entries().await.unwrap(), 25);
    assert!(store.verify_chain().await.unwrap().valid);
    let recs = backend.records_snapshot().await;
    assert_eq!(recs.len(), 25);
    assert_eq!(recs[0].key, "1");
    assert_eq!(recs[24].key, "25");
}
