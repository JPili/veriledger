pub mod config;
pub mod domain;
pub mod error;
pub mod grpc;
pub mod kafka;
pub mod rest;
pub mod storage;
pub mod telemetry;
pub mod validator;

use std::sync::Arc;
use std::time::Instant;

use chrono::Utc;
use serde::Serialize;
use tokio::sync::RwLock;

use crate::domain::accounting::AccountBalance;
use crate::domain::{
    AppendEntryInput, AppendEntryOutput, LedgerEntry, ReplayResult, TamperResult,
    VerificationResult,
};
use crate::error::LedgerError;
use crate::kafka::EventStream;
use crate::kafka::karapace::KarapaceClient;
use crate::kafka::producer::OutboxRelay;
use crate::storage::LedgerStore;
use crate::telemetry::ring_buffer::SpanRecord;
use crate::telemetry::traceparent::TraceContext;
use crate::telemetry::{TelemetryHub, now_unix_ns};
use crate::validator::{
    InvoiceFixture, InvoiceFormat, InvoiceProfile, ValidationOutcome, builtin_fixtures,
    validate_invoice_payload,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AppReadiness {
    WarmingUp { phase: String },
    Ready,
}

#[derive(Debug, Clone, Serialize)]
pub struct SnapshotResponse {
    pub status: &'static str,
    pub ready: bool,
    pub head_seq: u64,
    pub head_hash: String,
    pub chain_valid: bool,
    pub tamper_active: bool,
    pub entries: Vec<LedgerEntry>,
    pub balances: Vec<AccountBalance>,
    pub recent_traces: Vec<SpanRecord>,
    pub fixtures: Vec<InvoiceFixture>,
    pub generated_at_utc: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct ValidateResponse {
    #[serde(flatten)]
    pub outcome: ValidationOutcome,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub committed_entry: Option<LedgerEntry>,
}

pub struct AppState {
    pub store: Arc<dyn LedgerStore>,
    pub broker: Arc<dyn EventStream>,
    pub karapace: Arc<KarapaceClient>,
    pub outbox_relay: OutboxRelay,
    pub telemetry: TelemetryHub,
    pub readiness: Arc<RwLock<AppReadiness>>,
    pub kafka_topic: String,
    pub service_name: String,
    pub origin_shared_secret: Option<String>,
}

impl AppState {
    pub fn new_in_memory(
        store: Arc<dyn LedgerStore>,
        broker: Arc<dyn EventStream>,
        karapace: Arc<KarapaceClient>,
        telemetry: TelemetryHub,
        kafka_topic: String,
    ) -> Arc<Self> {
        let outbox_relay = OutboxRelay::new(
            Arc::clone(&store),
            Arc::clone(&broker),
            Arc::clone(&karapace),
        )
        .with_reconnect_rehydration(kafka_topic.clone(), Some(telemetry.clone()));
        Arc::new(Self {
            store,
            broker,
            karapace,
            outbox_relay,
            telemetry,
            readiness: Arc::new(RwLock::new(AppReadiness::Ready)),
            kafka_topic,
            service_name: "veriledger".to_string(),
            origin_shared_secret: None,
        })
    }

    pub fn kafka_mode(&self) -> &'static str {
        self.broker.mode_name()
    }

    pub fn kafka_degraded(&self) -> bool {
        self.broker.is_degraded()
    }

    pub async fn readiness_state(&self) -> AppReadiness {
        self.readiness.read().await.clone()
    }

    pub async fn ensure_ready(&self) -> Result<(), LedgerError> {
        match self.readiness_state().await {
            AppReadiness::Ready => Ok(()),
            AppReadiness::WarmingUp { phase } => Err(LedgerError::WarmingUp { phase }),
        }
    }

    pub async fn append_entry(
        &self,
        input: AppendEntryInput,
        trace_ctx: &TraceContext,
    ) -> Result<AppendEntryOutput, LedgerError> {
        self.ensure_ready().await?;
        let start_ns = now_unix_ns();
        let timer = Instant::now();
        let tp = trace_ctx.to_traceparent();
        let result = self
            .store
            .append_entry(input, &self.kafka_topic, Some(&tp))
            .await;

        let status = if result.is_ok() { "OK" } else { "ERROR" };
        let attrs = match &result {
            Ok(out) => serde_json::json!({
                "seq": out.entry.seq,
                "idempotent_replay": out.idempotent_replay,
                "source_service": out.entry.source_service,
            }),
            Err(err) => serde_json::json!({
                "error_code": err.error_code(),
            }),
        };

        self.telemetry.record_span(
            trace_ctx,
            "ledger.append_entry",
            "INTERNAL",
            status,
            start_ns,
            i64::try_from(timer.elapsed().as_nanos()).unwrap_or(i64::MAX),
            attrs,
        );

        if let Ok(ref out) = result
            && !out.idempotent_replay
        {
            self.outbox_relay.notify_pending();
        }
        result
    }

    pub async fn verify_chain(
        &self,
        trace_ctx: &TraceContext,
    ) -> Result<VerificationResult, LedgerError> {
        self.ensure_ready().await?;
        let start_ns = now_unix_ns();
        let timer = Instant::now();
        let res = self.store.verify_chain().await;
        let status = match &res {
            Ok(v) if v.valid => "OK",
            _ => "ERROR",
        };
        let attrs = match &res {
            Ok(v) => serde_json::json!({
                "valid": v.valid,
                "checked_count": v.checked_count,
                "corrupted_seq": v.corrupted_seq,
            }),
            Err(err) => serde_json::json!({ "error_code": err.error_code() }),
        };
        self.telemetry.record_span(
            trace_ctx,
            "ledger.verify_chain",
            "INTERNAL",
            status,
            start_ns,
            i64::try_from(timer.elapsed().as_nanos()).unwrap_or(i64::MAX),
            attrs,
        );
        res
    }

    pub async fn simulate_tamper(
        &self,
        target_seq: Option<u64>,
        trace_ctx: &TraceContext,
    ) -> Result<TamperResult, LedgerError> {
        self.ensure_ready().await?;
        let start_ns = now_unix_ns();
        let timer = Instant::now();
        let res = self.store.simulate_tamper(target_seq).await;
        self.telemetry.record_span(
            trace_ctx,
            "ledger.simulate_tamper",
            "INTERNAL",
            if res.is_ok() { "OK" } else { "ERROR" },
            start_ns,
            i64::try_from(timer.elapsed().as_nanos()).unwrap_or(i64::MAX),
            serde_json::json!({ "target_seq": target_seq }),
        );
        res
    }

    pub async fn reset_tamper(
        &self,
        trace_ctx: &TraceContext,
    ) -> Result<VerificationResult, LedgerError> {
        self.ensure_ready().await?;
        let start_ns = now_unix_ns();
        let timer = Instant::now();
        let res = self.store.reset_tamper().await;
        self.telemetry.record_span(
            trace_ctx,
            "ledger.reset_tamper",
            "INTERNAL",
            if res.is_ok() { "OK" } else { "ERROR" },
            start_ns,
            i64::try_from(timer.elapsed().as_nanos()).unwrap_or(i64::MAX),
            serde_json::json!({}),
        );
        res
    }

    pub async fn validate_and_maybe_commit(
        &self,
        format: &str,
        profile: &str,
        payload: &str,
        commit_to_ledger: bool,
        idempotency_key: Option<String>,
        trace_ctx: &TraceContext,
    ) -> Result<ValidateResponse, LedgerError> {
        let fmt = InvoiceFormat::parse(format)?;
        let prof = InvoiceProfile::parse(profile)?;
        let start_ns = now_unix_ns();
        let timer = Instant::now();

        let outcome = validate_invoice_payload(fmt, prof, payload)?;

        let committed_entry = if commit_to_ledger && outcome.valid {
            let key = idempotency_key
                .filter(|k| !k.trim().is_empty())
                .unwrap_or_else(|| {
                    format!(
                        "invoice-{}-{}",
                        outcome.invoice_id,
                        Utc::now().timestamp_nanos_opt().unwrap_or(0)
                    )
                });

            let append_input = AppendEntryInput {
                idempotency_key: key,
                source_service: "peppol-validator".to_string(),
                correlation_id: outcome.invoice_id.clone(),
                lines: outcome.proposed_lines.clone(),
                metadata: serde_json::json!({
                    "invoice_id": outcome.invoice_id,
                    "profile": outcome.profile,
                    "currency": outcome.currency,
                    "total_cents": outcome.total_cents,
                    "tax_total_cents": outcome.tax_total_cents,
                }),
            };
            let out = self.append_entry(append_input, trace_ctx).await?;
            Some(out.entry)
        } else {
            None
        };

        self.telemetry.record_span(
            trace_ctx,
            "validator.validate_invoice",
            "INTERNAL",
            if outcome.valid { "OK" } else { "ERROR" },
            start_ns,
            i64::try_from(timer.elapsed().as_nanos()).unwrap_or(i64::MAX),
            serde_json::json!({
                "profile": outcome.profile,
                "valid": outcome.valid,
                "commit_to_ledger": commit_to_ledger,
            }),
        );

        Ok(ValidateResponse {
            outcome,
            committed_entry,
        })
    }

    pub async fn snapshot(&self) -> Result<SnapshotResponse, LedgerError> {
        self.ensure_ready().await?;
        let (head_seq, head_hash) = self.store.head_state().await?;
        let verify = self.store.verify_chain().await?;
        let tamper_active = self.store.is_tamper_active().await?;
        let (entries, _) = self.store.list_entries(50, None).await?;
        let balances = self.store.fold_all_balances().await?;
        let recent_traces = self.store.list_traces(100).await?;
        let fixtures = builtin_fixtures();

        Ok(SnapshotResponse {
            status: "ready",
            ready: true,
            head_seq,
            head_hash,
            chain_valid: verify.valid,
            tamper_active,
            entries,
            balances,
            recent_traces,
            fixtures,
            generated_at_utc: crate::domain::canonical::format_timestamp_utc(Utc::now()),
        })
    }

    pub async fn replay_by_seq(
        &self,
        from_seq: u64,
        to_seq: u64,
    ) -> Result<ReplayResult, LedgerError> {
        self.ensure_ready().await?;
        self.store.replay_by_seq(from_seq, to_seq).await
    }

    pub async fn replay_by_offset(
        &self,
        from_offset: i64,
        to_offset: i64,
    ) -> Result<ReplayResult, LedgerError> {
        self.ensure_ready().await?;
        self.store.replay_by_offset(from_offset, to_offset).await
    }
}
