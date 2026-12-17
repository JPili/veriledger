pub mod otlp_http;
pub mod ring_buffer;
pub mod traceparent;

use std::sync::Arc;
use std::time::Duration;

use tokio::sync::mpsc;
use tokio::sync::watch;

use crate::storage::LedgerStore;
use otlp_http::OtlpHttpExporter;
use ring_buffer::CompactSpan;
use traceparent::{TraceContext, redact_attributes};

pub const SPAN_CHANNEL_CAPACITY: usize = 512;

#[derive(Clone)]
pub struct TelemetryHub {
    sender: mpsc::Sender<CompactSpan>,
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
        let (tx, mut rx) = mpsc::channel::<CompactSpan>(SPAN_CHANNEL_CAPACITY);
        let exporter =
            otel_endpoint.and_then(|ep| OtlpHttpExporter::new(ep, otel_headers.as_deref()));
        let svc = service_name.clone();

        let handle = tokio::spawn(async move {
            let mut batch: Vec<CompactSpan> = Vec::with_capacity(32);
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
        span_name: &str,
        span_kind: &str,
        status: &str,
        start_unix_ms: i64,
        duration_us: i64,
        attributes: serde_json::Value,
    ) {
        let span = CompactSpan {
            span_seq: 0,
            trace_id: ctx.trace_id.clone(),
            span_id: ctx.span_id.clone(),
            parent_span_id: ctx.parent_span_id.clone(),
            service_name: self.service_name.clone(),
            span_name: span_name.to_string(),
            span_kind: span_kind.to_string(),
            status: status.to_string(),
            start_unix_ms,
            duration_us,
            attributes: redact_attributes(attributes),
        };
        let _ = self.sender.try_send(span);
    }
}

async fn flush_batch(
    store: &Arc<dyn LedgerStore>,
    exporter: Option<&OtlpHttpExporter>,
    service_name: &str,
    batch: &mut Vec<CompactSpan>,
) {
    let drained = std::mem::take(batch);
    if let Some(exp) = exporter {
        exp.export_batch(service_name, &drained).await;
    }
    if let Err(err) = store.record_spans(drained).await {
        tracing::warn!(error = %err, "failed to persist otel span batch");
    }
}
