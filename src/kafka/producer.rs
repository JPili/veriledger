use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::{Mutex, Notify, watch};
use tracing::warn;

use crate::error::LedgerError;
use crate::kafka::EventStream;
use crate::kafka::karapace::KarapaceClient;
use crate::storage::{LedgerStore, OutboxRow};

pub const OUTBOX_POLL_BATCH: usize = 50;

#[derive(Clone)]
pub struct OutboxRelay {
    store: Arc<dyn LedgerStore>,
    broker: Arc<dyn EventStream>,
    karapace: Arc<KarapaceClient>,
    wakeup: Arc<Notify>,
    publish_lock: Arc<Mutex<()>>,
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
        }
    }

    pub fn publish_lock(&self) -> Arc<Mutex<()>> {
        Arc::clone(&self.publish_lock)
    }

    pub fn notify_pending(&self) {
        self.wakeup.notify_one();
    }

    pub async fn flush_once(&self) -> Result<usize, LedgerError> {
        let _guard = self.publish_lock.lock().await;
        let mut total_published = 0usize;
        loop {
            let batch = self.store.fetch_pending_outbox(OUTBOX_POLL_BATCH).await?;
            if batch.is_empty() {
                break;
            }
            let batch_len = batch.len();
            for row in batch {
                match publish_outbox_row(&*self.broker, &self.karapace, &row).await {
                    Ok(offset) => {
                        self.store
                            .mark_outbox_published(row.entry_seq, offset)
                            .await?;
                        total_published += 1;
                    }
                    Err(err) => {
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
            if batch_len < OUTBOX_POLL_BATCH {
                break;
            }
        }
        Ok(total_published)
    }

    pub fn spawn(self, mut shutdown: watch::Receiver<bool>) -> tokio::task::JoinHandle<()> {
        tokio::spawn(async move {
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
