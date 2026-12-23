pub mod otlp_http;
pub mod ring_buffer;
pub mod traceparent;

use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use chrono::Utc;
use tokio::sync::mpsc;
use tokio::sync::watch;

use crate::domain::canonical::format_timestamp_utc;
use crate::storage::LedgerStore;
use otlp_http::OtlpHttpExporter;
use ring_buffer::SpanRecord;
use traceparent::{TraceContext, redact_attributes};

pub const SPAN_CHANNEL_CAPACITY: usize = 512;

pub fn now_unix_ns() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| i64::try_from(d.as_nanos()).unwrap_or(i64::MAX))
        .unwrap_or(0)
}

#[derive(Clone)]
pub struct TelemetryHub {
    sender: mpsc::Sender<SpanRecord>,
    service_name: String,
}

impl TelemetryHub {
    pub fn spawn(
        store: Arc<dyn LedgerStore>,
        service_name: String,
        otel_endpoint: Option<String>,
        otel_headers: Option<String>,
        mut shutdown: watch::Receiver<bool>,
    ) -> (Self, tokio::task::JoinHandle<()>) {
        let (tx, mut rx) = mpsc::channel::<SpanRecord>(SPAN_CHANNEL_CAPACITY);
        let exporter =
            otel_endpoint.and_then(|ep| OtlpHttpExporter::new(ep, otel_headers.as_deref()));
        let svc = service_name.clone();

        let handle = tokio::spawn(async move {
            let mut batch: Vec<SpanRecord> = Vec::with_capacity(32);
            let mut ticker = tokio::time::interval(Duration::from_secs(2));
            ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

            loop {
                tokio::select! {
                    maybe_span = rx.recv() => {
                        match maybe_span {
                            Some(span) => {
                                batch.push(span);
                                if batch.len() >= 32 {
                                    flush_batch(&store, exporter.as_ref(), &svc, &mut batch).await;
                                }
                            }
                            None => break,
                        }
                    }
                    _ = ticker.tick() => {
                        if !batch.is_empty() {
                            flush_batch(&store, exporter.as_ref(), &svc, &mut batch).await;
                        }
                    }
                    _ = shutdown.changed() => {
                        if *shutdown.borrow() {
                            while let Ok(span) = rx.try_recv() {
                                batch.push(span);
                            }
                            if !batch.is_empty() {
                                flush_batch(&store, exporter.as_ref(), &svc, &mut batch).await;
                            }
                            break;
                        }
                    }
                }
            }
        });

        (
            Self {
                sender: tx,
                service_name,
            },
            handle,
        )
    }

    pub fn noop(service_name: impl Into<String>) -> Self {
        let (tx, _rx) = mpsc::channel(16);
        Self {
            sender: tx,
            service_name: service_name.into(),
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn record_span(
        &self,
        ctx: &TraceContext,
        name: &str,
        span_kind: &str,
        status_code: &str,
        start_time_ns: i64,
        duration_ns: i64,
        attributes: serde_json::Value,
    ) {
        let mut attrs = redact_attributes(attributes);
        if let serde_json::Value::Object(ref mut map) = attrs {
            map.entry("span.kind".to_string())
                .or_insert_with(|| serde_json::Value::String(span_kind.to_string()));
        }

        let span = SpanRecord {
            seq_id: 0,
            trace_id: ctx.trace_id.clone(),
            span_id: ctx.span_id.clone(),
            parent_span_id: ctx.parent_span_id.clone().unwrap_or_default(),
            name: name.to_string(),
            service_name: self.service_name.clone(),
            status_code: status_code.to_string(),
            attributes: attrs,
            start_time_ns: start_time_ns.max(0),
            duration_ns: duration_ns.max(0),
            created_at: format_timestamp_utc(Utc::now()),
        };
        let _ = self.sender.try_send(span);
    }
}

async fn flush_batch(
    store: &Arc<dyn LedgerStore>,
    exporter: Option<&OtlpHttpExporter>,
    service_name: &str,
    batch: &mut Vec<SpanRecord>,
) {
    if batch.is_empty() {
        return;
    }
    let drained = std::mem::take(batch);
    if let Some(exp) = exporter {
        exp.export_batch(service_name, &drained).await;
    }
    if let Err(err) = store.record_spans(drained).await {
        tracing::warn!(error = %err, "failed to persist otel span batch");
    }
}
