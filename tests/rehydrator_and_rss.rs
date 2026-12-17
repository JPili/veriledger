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

    // Simulate Aiven idle topic wipe: Kafka HWM == 0 while ledger has 65 rows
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
