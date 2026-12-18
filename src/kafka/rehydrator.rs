use std::sync::Arc;
use std::time::Duration;

use tokio::sync::{Mutex, watch};
use tracing::{info, warn};

use crate::error::LedgerError;
use crate::kafka::EventStream;
use crate::kafka::karapace::KarapaceClient;
use crate::kafka::producer::publish_outbox_row;
use crate::storage::LedgerStore;
use crate::telemetry::traceparent::TraceContext;
use crate::telemetry::{TelemetryHub, now_unix_ns};

pub const TAIL_REHYDRATE_COUNT: u64 = 50;

pub async fn rehydrate_tail_if_empty(
    store: &dyn LedgerStore,
    broker: &dyn EventStream,
    karapace: &KarapaceClient,
    topic: &str,
    telemetry: Option<&TelemetryHub>,
) -> Result<u64, LedgerError> {
    if broker.is_degraded() && !broker.try_reconnect().await {
        return Ok(0);
    }

    let earliest_offset = broker.earliest_offset(topic).await?;
    let high_watermark = broker.high_watermark(topic).await?;
    let retained_records = high_watermark.saturating_sub(earliest_offset);
    let entry_count = store.count_entries().await?;

    if retained_records > 0 || entry_count == 0 {
        return Ok(0);
    }

    let start_ns = now_unix_ns();
    let started = std::time::Instant::now();

    let rows = store
        .prepare_rehydration(TAIL_REHYDRATE_COUNT, topic)
        .await?;
    let mut rehydrated_count = 0u64;

    for row in rows {
        let offset = publish_outbox_row(broker, karapace, &row).await?;
        store.mark_outbox_published(row.entry_seq, offset).await?;
        rehydrated_count += 1;
    }

    if let Some(hub) = telemetry {
        let ctx = TraceContext::from_header_or_new(None);
        hub.record_span(
            &ctx,
            "kafka.tail_rehydrate",
            "INTERNAL",
            "OK",
            start_ns,
            i64::try_from(started.elapsed().as_nanos()).unwrap_or(i64::MAX),
            serde_json::json!({
                "topic": topic,
                "earliest_offset": earliest_offset,
                "high_watermark": high_watermark,
                "rehydrated_count": rehydrated_count,
                "audit_entries_count": entry_count
            }),
        );
    }

    info!(
        topic = topic,
        earliest_offset = earliest_offset,
        high_watermark = high_watermark,
        rehydrated_count = rehydrated_count,
        audit_entries_count = entry_count,
        "rehydrated tail entries into empty kafka topic"
    );

    Ok(rehydrated_count)
}

pub async fn rehydrate_tail_if_empty_locked(
    publish_lock: &Mutex<()>,
    store: &dyn LedgerStore,
    broker: &dyn EventStream,
    karapace: &KarapaceClient,
    topic: &str,
    telemetry: Option<&TelemetryHub>,
) -> Result<u64, LedgerError> {
    let _guard = publish_lock.lock().await;
    rehydrate_tail_if_empty(store, broker, karapace, topic, telemetry).await
}

pub fn spawn_rehydrator_heartbeat(
    publish_lock: Arc<Mutex<()>>,
    store: Arc<dyn LedgerStore>,
    broker: Arc<dyn EventStream>,
    karapace: Arc<KarapaceClient>,
    topic: String,
    telemetry: TelemetryHub,
    mut shutdown: watch::Receiver<bool>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(Duration::from_secs(60));
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        // First tick fires immediately; skip it because startup runs rehydrate explicitly
        ticker.tick().await;

        loop {
            tokio::select! {
                _ = ticker.tick() => {
                    if let Err(err) = rehydrate_tail_if_empty_locked(
                        &publish_lock,
                        &*store,
                        &*broker,
                        &karapace,
                        &topic,
                        Some(&telemetry),
                    ).await {
                        warn!(error = %err, "periodic tail re-hydrator check failed");
                    }
                }
                _ = shutdown.changed() => {
                    if *shutdown.borrow() {
                        break;
                    }
                }
            }
        }
    })
}
