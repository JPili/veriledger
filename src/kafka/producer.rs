use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::{Mutex, Notify, watch};
use tracing::warn;

use crate::error::LedgerError;
use crate::kafka::EventStream;
use crate::kafka::karapace::KarapaceClient;
use crate::kafka::rehydrator::{TAIL_REHYDRATE_COUNT, rehydrate_tail_if_empty};
use crate::storage::{LedgerStore, OutboxRow};
use crate::telemetry::TelemetryHub;

pub const OUTBOX_POLL_BATCH: usize = 50;

#[derive(Clone)]
pub struct OutboxRelay {
    store: Arc<dyn LedgerStore>,
    broker: Arc<dyn EventStream>,
    karapace: Arc<KarapaceClient>,
    wakeup: Arc<Notify>,
    publish_lock: Arc<Mutex<()>>,
    rehydrate_topic: Option<String>,
    telemetry: Option<TelemetryHub>,
    idle_polling: bool,
}

impl OutboxRelay {
    pub fn new(
        store: Arc<dyn LedgerStore>,
        broker: Arc<dyn EventStream>,
        karapace: Arc<KarapaceClient>,
    ) -> Self {
        Self::with_publish_lock(store, broker, karapace, Arc::new(Mutex::new(())))
    }

    pub fn with_publish_lock(
        store: Arc<dyn LedgerStore>,
        broker: Arc<dyn EventStream>,
        karapace: Arc<KarapaceClient>,
        publish_lock: Arc<Mutex<()>>,
    ) -> Self {
        Self {
            store,
            broker,
            karapace,
            wakeup: Arc::new(Notify::new()),
            publish_lock,
            rehydrate_topic: None,
            telemetry: None,
            idle_polling: false,
        }
    }

    /// Enables immediate retention-aware tail-50 rehydration on degraded -> connected transitions
    /// (before draining newly accrued `PENDING` rows) when all pending rows fall within the tail
    /// window, preventing 1 new outage row from bumping HWM `0 -> 1` and suppressing historical
    /// tail rehydration.
    pub fn with_reconnect_rehydration(
        mut self,
        topic: String,
        telemetry: Option<TelemetryHub>,
    ) -> Self {
        self.rehydrate_topic = Some(topic);
        self.telemetry = telemetry;
        self
    }

    pub fn with_idle_polling(mut self, idle_polling: bool) -> Self {
        self.idle_polling = idle_polling;
        self
    }

    pub fn publish_lock(&self) -> Arc<Mutex<()>> {
        Arc::clone(&self.publish_lock)
    }

    pub fn notify_pending(&self) {
        self.wakeup.notify_one();
    }

    pub async fn flush_once(&self) -> Result<usize, LedgerError> {
        let _guard = self.publish_lock.lock().await;
        let was_degraded = self.broker.is_degraded();
        if was_degraded && !self.broker.try_reconnect().await {
            return Ok(0);
        }

        let mut total_published = 0usize;
        if was_degraded && let Some(topic) = self.rehydrate_topic.as_deref() {
            let pending_preview = self.store.fetch_pending_outbox(1).await?;
            let entry_count = self.store.count_entries().await?;
            let rehydrate_start_seq = entry_count
                .saturating_sub(TAIL_REHYDRATE_COUNT.saturating_sub(1))
                .max(1);
            let all_pending_within_tail = pending_preview
                .first()
                .map(|row| row.entry_seq >= rehydrate_start_seq)
                .unwrap_or(true);
            if all_pending_within_tail {
                match rehydrate_tail_if_empty(
                    &*self.store,
                    &*self.broker,
                    &self.karapace,
                    topic,
                    self.telemetry.as_ref(),
                )
                .await
                {
                    Ok(rehydrated) => {
                        total_published += rehydrated as usize;
                    }
                    Err(err) => {
                        warn!(
                            error = %err,
                            "post-reconnect tail re-hydration failed"
                        );
                        if self.broker.is_degraded() {
                            return Ok(total_published);
                        }
                    }
                }
            }
        }

        loop {
            let batch = self.store.fetch_pending_outbox(OUTBOX_POLL_BATCH).await?;
            if batch.is_empty() {
                break;
            }
            let batch_len = batch.len();
            let mut broker_degraded = false;
            for row in batch {
                match publish_outbox_row(&*self.broker, &self.karapace, &row).await {
                    Ok(offset) => {
                        self.store
                            .mark_outbox_published(row.entry_seq, offset)
                            .await?;
                        total_published += 1;
                    }
                    Err(err) => {
                        if self.broker.is_degraded() {
                            warn!(
                                entry_seq = row.entry_seq,
                                error = %err,
                                "broker entered degraded mode; preserving pending outbox rows until reconnect"
                            );
                            broker_degraded = true;
                            break;
                        }
                        warn!(
                            entry_seq = row.entry_seq,
                            error = %err,
                            "outbox publish failed; scheduling retry"
                        );
                        self.store
                            .mark_outbox_retry(row.entry_seq, &err.to_string())
                            .await?;
                    }
                }
            }
            if broker_degraded || batch_len < OUTBOX_POLL_BATCH {
                break;
            }
        }
        Ok(total_published)
    }

    pub fn spawn(self, mut shutdown: watch::Receiver<bool>) -> tokio::task::JoinHandle<()> {
        tokio::spawn(async move {
            if !self.idle_polling {
                loop {
                    tokio::select! {
                        _ = self.wakeup.notified() => {
                            if let Err(err) = self.flush_once().await {
                                warn!(error = %err, "outbox relay flush error after wakeup");
                            }
                        }
                        _ = shutdown.changed() => {
                            if *shutdown.borrow() {
                                let _ = self.flush_once().await;
                                break;
                            }
                        }
                    }
                }
                return;
            }

            let mut ticker = tokio::time::interval(Duration::from_millis(500));
            ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

            loop {
                tokio::select! {
                    _ = self.wakeup.notified() => {
                        if let Err(err) = self.flush_once().await {
                            warn!(error = %err, "outbox relay flush error after wakeup");
                        }
                    }
                    _ = ticker.tick() => {
                        if let Err(err) = self.flush_once().await {
                            warn!(error = %err, "outbox relay periodic poll error");
                        }
                    }
                    _ = shutdown.changed() => {
                        if *shutdown.borrow() {
                            let _ = self.flush_once().await;
                            break;
                        }
                    }
                }
            }
        })
    }
}

pub async fn publish_outbox_row(
    broker: &dyn EventStream,
    karapace: &KarapaceClient,
    row: &OutboxRow,
) -> Result<i64, LedgerError> {
    let wire_value = karapace.encode_wire_value(&row.topic, &row.payload).await?;
    let mut headers = BTreeMap::new();
    headers.insert(
        "idempotency_key".to_string(),
        row.payload.idempotency_key.as_bytes().to_vec(),
    );
    headers.insert(
        "entry_hash".to_string(),
        row.payload.entry_hash.as_bytes().to_vec(),
    );
    if let Some(tp) = &row.payload.traceparent {
        headers.insert("traceparent".to_string(), tp.as_bytes().to_vec());
    }

    broker
        .publish_record(&row.topic, row.entry_seq.to_string(), wire_value, headers)
        .await
}
