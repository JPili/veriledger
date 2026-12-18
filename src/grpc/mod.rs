pub mod proto {
    tonic::include_proto!("veriledger.v1");
}

use std::sync::Arc;
use std::time::Instant;

use tonic::metadata::MetadataValue;
use tonic::{Request, Response, Status};

use crate::domain::AppendEntryInput;
use crate::domain::accounting::{AccountBalance, Direction, EntryLine};
use crate::error::LedgerError;
use crate::telemetry::now_unix_ns;
use crate::telemetry::traceparent::TraceContext;
use crate::{AppReadiness, AppState};
use proto::ledger_service_server::LedgerService;
use proto::veri_ledger_service_server::VeriLedgerService;
use proto::{
    AccountBalance as ProtoAccountBalance, AppendEntryRequest, AppendEntryResponse,
    CurrencyTotals as ProtoCurrencyTotals, Direction as ProtoDirection,
    EntryLine as ProtoEntryLine, GetEntryRequest, GetEntryResponse, GetSnapshotRequest,
    GetSnapshotResponse, HealthRequest, HealthResponse, LedgerEntry as ProtoLedgerEntry,
    ListEntriesRequest, ListEntriesResponse, RecordJournalEntryRequest, RecordJournalEntryResponse,
    ReplayRequest, ReplayResponse, ValidateInvoiceRequest, ValidateInvoiceResponse,
    ValidationDiagnostic as ProtoDiagnostic, VerifyChainRequest, VerifyChainResponse,
    VerifyIntegrityRequest, VerifyIntegrityResponse,
};

pub struct LedgerGrpcService {
    state: Arc<AppState>,
}

impl LedgerGrpcService {
    pub fn new(state: Arc<AppState>) -> Self {
        Self { state }
    }
}

fn extract_trace_ctx<T>(req: &Request<T>) -> TraceContext {
    let header = req
        .metadata()
        .get("traceparent")
        .and_then(|v| v.to_str().ok());
    TraceContext::from_header_or_new(header)
}

fn attach_traceparent<T>(mut resp: Response<T>, ctx: &TraceContext) -> Response<T> {
    if let Ok(val) = MetadataValue::try_from(ctx.to_traceparent()) {
        resp.metadata_mut().insert("traceparent", val);
    }
    resp
}

fn to_proto_direction(d: Direction) -> i32 {
    match d {
        Direction::Debit => ProtoDirection::Debit as i32,
        Direction::Credit => ProtoDirection::Credit as i32,
    }
}

fn from_proto_direction(raw: i32) -> Result<Direction, Status> {
    match ProtoDirection::try_from(raw) {
        Ok(ProtoDirection::Debit) => Ok(Direction::Debit),
        Ok(ProtoDirection::Credit) => Ok(Direction::Credit),
        _ => Err(Status::invalid_argument(
            "direction must be DIRECTION_DEBIT or DIRECTION_CREDIT",
        )),
    }
}

fn to_proto_line(line: &EntryLine) -> ProtoEntryLine {
    ProtoEntryLine {
        account_code: line.account_code.clone(),
        direction: to_proto_direction(line.direction),
        amount_cents: line.amount_cents,
        currency: line.currency.clone(),
    }
}

fn to_proto_entry(entry: &crate::domain::LedgerEntry) -> ProtoLedgerEntry {
    ProtoLedgerEntry {
        seq: entry.seq,
        idempotency_key: entry.idempotency_key.clone(),
        source_service: entry.source_service.clone(),
        correlation_id: entry.correlation_id.clone(),
        prev_hash: entry.prev_hash.clone(),
        entry_hash: entry.entry_hash.clone(),
        canonical_json: entry.canonical_json.clone(),
        timestamp_utc: entry.timestamp_utc.clone(),
        lines: entry.lines.iter().map(to_proto_line).collect(),
        metadata_json: entry.metadata.to_string(),
        kafka_offset: entry.kafka_offset,
    }
}

fn to_proto_balance(b: &AccountBalance) -> ProtoAccountBalance {
    ProtoAccountBalance {
        account_code: b.account_code.clone(),
        currency: b.currency.clone(),
        debit_cents: b.debit_cents,
        credit_cents: b.credit_cents,
        net_cents: b.net_cents,
    }
}

#[tonic::async_trait]
impl LedgerService for LedgerGrpcService {
    async fn append_entry(
        &self,
        request: Request<AppendEntryRequest>,
    ) -> Result<Response<AppendEntryResponse>, Status> {
        let trace_ctx = extract_trace_ctx(&request);
        let req = request.into_inner();

        let mut lines = Vec::with_capacity(req.lines.len());
        for line in req.lines {
            lines.push(EntryLine {
                account_code: line.account_code,
                direction: from_proto_direction(line.direction)?,
                amount_cents: line.amount_cents,
                currency: line.currency,
            });
        }

        let metadata = if req.metadata_json.trim().is_empty() {
            serde_json::Value::Object(serde_json::Map::new())
        } else {
            serde_json::from_str(&req.metadata_json)
                .map_err(|e| Status::invalid_argument(format!("invalid metadata_json: {e}")))?
        };

        let input = AppendEntryInput {
            idempotency_key: req.idempotency_key,
            source_service: req.source_service,
            correlation_id: req.correlation_id,
            lines,
            metadata,
        };

        let output = self
            .state
            .append_entry(input, &trace_ctx)
            .await
            .map_err(|e| e.to_tonic_status())?;

        Ok(attach_traceparent(
            Response::new(AppendEntryResponse {
                entry: Some(to_proto_entry(&output.entry)),
                idempotent_replay: output.idempotent_replay,
            }),
            &trace_ctx,
        ))
    }

    async fn get_entry(
        &self,
        request: Request<GetEntryRequest>,
    ) -> Result<Response<GetEntryResponse>, Status> {
        let trace_ctx = extract_trace_ctx(&request);
        self.state
            .ensure_ready()
            .await
            .map_err(|e| e.to_tonic_status())?;
        let seq = request.into_inner().seq;
        let entry = self
            .state
            .store
            .get_entry(seq)
            .await
            .map_err(|e| e.to_tonic_status())?;

        Ok(attach_traceparent(
            Response::new(GetEntryResponse {
                entry: Some(to_proto_entry(&entry)),
            }),
            &trace_ctx,
        ))
    }

    async fn list_entries(
        &self,
        request: Request<ListEntriesRequest>,
    ) -> Result<Response<ListEntriesResponse>, Status> {
        let trace_ctx = extract_trace_ctx(&request);
        self.state
            .ensure_ready()
            .await
            .map_err(|e| e.to_tonic_status())?;
        let req = request.into_inner();
        let limit = if req.limit == 0 {
            50
        } else {
            req.limit as usize
        };
        let (entries, head_seq) = self
            .state
            .store
            .list_entries(limit, req.before_seq)
            .await
            .map_err(|e| e.to_tonic_status())?;

        Ok(attach_traceparent(
            Response::new(ListEntriesResponse {
                entries: entries.iter().map(to_proto_entry).collect(),
                head_seq,
            }),
            &trace_ctx,
        ))
    }

    async fn verify_chain(
        &self,
        request: Request<VerifyChainRequest>,
    ) -> Result<Response<VerifyChainResponse>, Status> {
        let trace_ctx = extract_trace_ctx(&request);
        let res = self
            .state
            .verify_chain(&trace_ctx)
            .await
            .map_err(|e| e.to_tonic_status())?;

        Ok(attach_traceparent(
            Response::new(VerifyChainResponse {
                valid: res.valid,
                checked_count: res.checked_count,
                head_seq: res.head_seq,
                head_hash: res.head_hash,
                corrupted_seq: res.corrupted_seq,
                expected_hash: res.expected_hash,
                actual_hash: res.actual_hash,
                reason: res.reason,
            }),
            &trace_ctx,
        ))
    }

    async fn replay(
        &self,
        request: Request<ReplayRequest>,
    ) -> Result<Response<ReplayResponse>, Status> {
        let trace_ctx = extract_trace_ctx(&request);
        let start_ns = now_unix_ns();
        let timer = Instant::now();
        let range = request
            .into_inner()
            .range
            .ok_or_else(|| Status::invalid_argument("seq_range or offset_range is required"))?;

        let result = match range {
            proto::replay_request::Range::SeqRange(r) => {
                self.state.replay_by_seq(r.from_seq, r.to_seq).await
            }
            proto::replay_request::Range::OffsetRange(r) => {
                self.state
                    .replay_by_offset(r.from_offset, r.to_offset)
                    .await
            }
        };

        self.state.telemetry.record_span(
            &trace_ctx,
            "grpc.replay",
            "SERVER",
            if result.is_ok() { "OK" } else { "ERROR" },
            start_ns,
            i64::try_from(timer.elapsed().as_nanos()).unwrap_or(i64::MAX),
            serde_json::json!({}),
        );

        let replay = result.map_err(|e| e.to_tonic_status())?;

        let mut totals = Vec::new();
        for (currency, debits) in &replay.total_debits_by_currency {
            let credits = replay
                .total_credits_by_currency
                .get(currency)
                .copied()
                .unwrap_or(0);
            totals.push(ProtoCurrencyTotals {
                currency: currency.clone(),
                total_debits_cents: *debits,
                total_credits_cents: credits,
            });
        }

        Ok(attach_traceparent(
            Response::new(ReplayResponse {
                entry_count: replay.entry_count,
                from_seq: replay.from_seq,
                to_seq: replay.to_seq,
                balances: replay.balances.iter().map(to_proto_balance).collect(),
                totals,
            }),
            &trace_ctx,
        ))
    }

    async fn validate_invoice(
        &self,
        request: Request<ValidateInvoiceRequest>,
    ) -> Result<Response<ValidateInvoiceResponse>, Status> {
        let trace_ctx = extract_trace_ctx(&request);
        let req = request.into_inner();
        let resp = self
            .state
            .validate_and_maybe_commit(
                &req.format,
                &req.profile,
                &req.payload,
                req.commit_to_ledger,
                Some(req.idempotency_key),
                &trace_ctx,
            )
            .await
            .map_err(|e| e.to_tonic_status())?;

        Ok(attach_traceparent(
            Response::new(ValidateInvoiceResponse {
                valid: resp.outcome.valid,
                profile: resp.outcome.profile,
                invoice_id: resp.outcome.invoice_id,
                currency: resp.outcome.currency,
                total_cents: resp.outcome.total_cents,
                tax_total_cents: resp.outcome.tax_total_cents,
                diagnostics: resp
                    .outcome
                    .diagnostics
                    .into_iter()
                    .map(|d| ProtoDiagnostic {
                        rule_id: d.rule_id,
                        severity: d.severity,
                        field_path: d.field_path,
                        message: d.message,
                    })
                    .collect(),
                proposed_lines: resp
                    .outcome
                    .proposed_lines
                    .iter()
                    .map(to_proto_line)
                    .collect(),
                committed_entry: resp.committed_entry.as_ref().map(to_proto_entry),
            }),
            &trace_ctx,
        ))
    }

    async fn get_snapshot(
        &self,
        request: Request<GetSnapshotRequest>,
    ) -> Result<Response<GetSnapshotResponse>, Status> {
        let trace_ctx = extract_trace_ctx(&request);
        let snap = self
            .state
            .snapshot()
            .await
            .map_err(|e| e.to_tonic_status())?;

        Ok(attach_traceparent(
            Response::new(GetSnapshotResponse {
                status: snap.status.to_string(),
                ready: snap.ready,
                head_seq: snap.head_seq,
                head_hash: snap.head_hash,
                chain_valid: snap.chain_valid,
                tamper_active: snap.tamper_active,
                entries: snap.entries.iter().map(to_proto_entry).collect(),
                balances: snap.balances.iter().map(to_proto_balance).collect(),
                generated_at_utc: snap.generated_at_utc,
            }),
            &trace_ctx,
        ))
    }

    async fn health(
        &self,
        request: Request<HealthRequest>,
    ) -> Result<Response<HealthResponse>, Status> {
        let trace_ctx = extract_trace_ctx(&request);
        let (head_seq, _) = self
            .state
            .store
            .head_state()
            .await
            .map_err(|e: LedgerError| e.to_tonic_status())?;

        let (status, ready) = match self.state.readiness_state().await {
            AppReadiness::Ready => ("ok".to_string(), true),
            AppReadiness::WarmingUp { .. } => ("warming_up".to_string(), false),
        };

        Ok(attach_traceparent(
            Response::new(HealthResponse {
                status,
                ready,
                head_seq,
                kafka_mode: self.state.kafka_mode().to_string(),
            }),
            &trace_ctx,
        ))
    }
}

fn trace_ctx_with_optional_trace_id<T>(req: &Request<T>, raw_trace_id: &str) -> TraceContext {
    if req.metadata().get("traceparent").is_some() {
        return extract_trace_ctx(req);
    }
    let trimmed = raw_trace_id.trim();
    if trimmed.len() == 32
        && trimmed.bytes().all(|b| b.is_ascii_hexdigit())
        && !trimmed.bytes().all(|b| b == b'0')
    {
        return TraceContext {
            trace_id: trimmed.to_ascii_lowercase(),
            parent_span_id: None,
            span_id: crate::telemetry::traceparent::generate_span_id(),
            trace_flags: "01".to_string(),
        };
    }
    TraceContext::from_header_or_new(None)
}

#[tonic::async_trait]
impl VeriLedgerService for LedgerGrpcService {
    async fn record_journal_entry(
        &self,
        request: Request<RecordJournalEntryRequest>,
    ) -> Result<Response<RecordJournalEntryResponse>, Status> {
        let trace_ctx = trace_ctx_with_optional_trace_id(&request, &request.get_ref().trace_id);
        let req = request.into_inner();

        if req.idempotency_key.trim().is_empty() {
            return Err(Status::invalid_argument("idempotency_key is required"));
        }
        if req.account_debit.trim().is_empty() || req.account_credit.trim().is_empty() {
            return Err(Status::invalid_argument(
                "account_debit and account_credit are required",
            ));
        }
        if req.amount_cents <= 0 {
            return Err(Status::invalid_argument("amount_cents must be > 0"));
        }

        let input = AppendEntryInput {
            idempotency_key: req.idempotency_key,
            source_service: "actguard".to_string(),
            correlation_id: req.action_id.clone(),
            lines: vec![
                EntryLine {
                    account_code: req.account_debit,
                    direction: Direction::Debit,
                    amount_cents: req.amount_cents,
                    currency: req.currency.clone(),
                },
                EntryLine {
                    account_code: req.account_credit,
                    direction: Direction::Credit,
                    amount_cents: req.amount_cents,
                    currency: req.currency,
                },
            ],
            metadata: serde_json::json!({
                "action_id": req.action_id,
                "trace_id": req.trace_id,
            }),
        };

        let output = self
            .state
            .append_entry(input, &trace_ctx)
            .await
            .map_err(|e| e.to_tonic_status())?;

        Ok(attach_traceparent(
            Response::new(RecordJournalEntryResponse {
                entry_id: output.entry.seq.to_string(),
                committed: true,
                balance_checksum: output.entry.entry_hash,
            }),
            &trace_ctx,
        ))
    }

    async fn verify_integrity(
        &self,
        request: Request<VerifyIntegrityRequest>,
    ) -> Result<Response<VerifyIntegrityResponse>, Status> {
        let trace_ctx = extract_trace_ctx(&request);
        let start_ns = now_unix_ns();
        let timer = Instant::now();

        self.state
            .ensure_ready()
            .await
            .map_err(|e| e.to_tonic_status())?;

        let action_id = request.into_inner().action_id;
        let res = self
            .state
            .store
            .verify_action_integrity(Some(&action_id))
            .await;

        self.state.telemetry.record_span(
            &trace_ctx,
            "grpc.verify_integrity",
            "SERVER",
            if res.is_ok() { "OK" } else { "ERROR" },
            start_ns,
            i64::try_from(timer.elapsed().as_nanos()).unwrap_or(i64::MAX),
            serde_json::json!({ "action_id": action_id }),
        );

        let (balanced, entry_count) = res.map_err(|e| e.to_tonic_status())?;
        Ok(attach_traceparent(
            Response::new(VerifyIntegrityResponse {
                balanced,
                entry_count,
            }),
            &trace_ctx,
        ))
    }
}
