use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

use axum::Extension;
use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, Query, State};
use axum::http::{HeaderName, HeaderValue, Method, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use tower_http::cors::{AllowOrigin, CorsLayer};
use tower_http::services::{ServeDir, ServeFile};

use crate::domain::AppendEntryInput;
use crate::error::LedgerError;
use crate::telemetry::now_unix_ns;
use crate::telemetry::traceparent::{TraceContext, redact_header_value};
use crate::validator::builtin_fixtures;
use crate::validator::usdc_reconcile::{
    BASE_SEPOLIA_USDC_CONTRACT, ReconcileUsdcRequest, reconcile_document_with_usdc,
};
use crate::{AppReadiness, AppState};

const MAX_BODY_BYTES: usize = 512 * 1024;

#[derive(Debug, Serialize)]
struct WarmingUpBody {
    status: &'static str,
    ready: bool,
    retry_after_ms: u64,
    phase: String,
}

#[derive(Debug, Serialize)]
struct HealthReadyBody {
    status: &'static str,
    ready: bool,
    head_seq: u64,
    kafka_mode: String,
    kafka_degraded: bool,
}

#[derive(Debug, Deserialize)]
pub struct ListEntriesQuery {
    pub limit: Option<usize>,
    pub before_seq: Option<u64>,
}

#[derive(Debug, Serialize)]
pub struct ListEntriesResponse {
    pub entries: Vec<crate::domain::LedgerEntry>,
    pub head_seq: u64,
}

#[derive(Debug, Deserialize)]
pub struct SimulateTamperBody {
    pub seq: Option<u64>,
}

#[derive(Debug, Deserialize)]
pub struct ReplayQuery {
    pub from_seq: Option<u64>,
    pub to_seq: Option<u64>,
    pub from_offset: Option<i64>,
    pub to_offset: Option<i64>,
}

#[derive(Debug, Deserialize)]
pub struct ValidateBody {
    pub format: String,
    #[serde(default = "default_auto_profile")]
    pub profile: String,
    pub payload: String,
    #[serde(default)]
    pub commit_to_ledger: bool,
    pub idempotency_key: Option<String>,
}

fn default_auto_profile() -> String {
    "auto".to_string()
}

#[derive(Debug, Deserialize)]
pub struct TracesQuery {
    pub limit: Option<usize>,
}

pub fn build_router(
    state: Arc<AppState>,
    allowed_origins: &[String],
    static_dir: Option<&str>,
) -> Router {
    let origins: Vec<HeaderValue> = allowed_origins
        .iter()
        .filter_map(|o| HeaderValue::from_str(o).ok())
        .collect();

    let cors = if origins.is_empty() {
        CorsLayer::new()
    } else {
        CorsLayer::new()
            .allow_origin(AllowOrigin::list(origins))
            .allow_methods([Method::GET, Method::POST, Method::OPTIONS])
            .allow_headers([
                header::CONTENT_TYPE,
                HeaderName::from_static("traceparent"),
                HeaderName::from_static("x-request-id"),
            ])
    };

    let api = Router::new()
        .route("/healthz", get(healthz))
        .route("/readyz", get(healthz))
        .route("/api/snapshot", get(get_snapshot))
        .route("/api/v1/snapshot", get(get_snapshot))
        .route("/api/v1/entries", get(list_entries).post(append_entry))
        .route("/api/v1/verify", get(verify_chain))
        .route("/api/v1/simulate-tamper", post(simulate_tamper))
        .route("/api/v1/simulate-tamper/reset", post(reset_tamper))
        .route("/api/v1/replay", get(replay))
        .route("/api/v1/validate/fixtures", get(list_fixtures))
        .route("/api/v1/validate", post(validate_invoice))
        .route("/api/v1/reconcile/usdc", post(reconcile_usdc))
        .route("/api/v1/chain/usdc-stream", get(usdc_stream))
        .route("/api/v1/traces", get(list_traces))
        .layer(DefaultBodyLimit::max(MAX_BODY_BYTES))
        .layer(cors)
        .layer(middleware::from_fn_with_state(
            Arc::clone(&state),
            origin_secret_middleware,
        ))
        .layer(middleware::from_fn_with_state(
            Arc::clone(&state),
            traceparent_middleware,
        ))
        .with_state(state);

    if let Some(dir) = static_dir {
        let dir_path = Path::new(dir);
        if dir_path.is_dir() {
            let index_path = dir_path.join("index.html");
            let serve = ServeDir::new(dir_path).fallback(ServeFile::new(index_path));
            return api.fallback_service(serve);
        }
    }

    api
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    let max_len = a.len().max(b.len());
    let mut diff = a.len() ^ b.len();
    for i in 0..max_len {
        let ba = a.get(i).copied().unwrap_or(0);
        let bb = b.get(i).copied().unwrap_or(0);
        diff |= usize::from(ba ^ bb);
    }
    diff == 0
}

async fn origin_secret_middleware(
    State(state): State<Arc<AppState>>,
    req: axum::extract::Request,
    next: Next,
) -> Response {
    let Some(expected) = state.origin_shared_secret.as_deref() else {
        return next.run(req).await;
    };

    let path = req.uri().path();
    if req.method() == Method::OPTIONS || !path.starts_with("/api/") {
        return next.run(req).await;
    }

    let supplied = req
        .headers()
        .get("x-origin-secret")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");

    if constant_time_eq(supplied.as_bytes(), expected.as_bytes()) {
        return next.run(req).await;
    }

    let trace_id = req
        .extensions()
        .get::<TraceContext>()
        .map(|ctx| ctx.trace_id.as_str())
        .unwrap_or("00000000000000000000000000000000");

    error_response(
        LedgerError::Unauthorized("missing or invalid X-Origin-Secret".to_string()),
        trace_id,
    )
}

async fn traceparent_middleware(
    State(state): State<Arc<AppState>>,
    mut req: axum::extract::Request,
    next: Next,
) -> Response {
    let header_tp = req
        .headers()
        .get("traceparent")
        .and_then(|v| v.to_str().ok());
    let trace_ctx = TraceContext::from_header_or_new(header_tp);
    let method = req.method().to_string();
    let path = req.uri().path().to_string();

    let mut redacted_headers = serde_json::Map::new();
    for (name, val) in req.headers() {
        let k = name.as_str();
        let raw_v = val.to_str().unwrap_or("");
        redacted_headers.insert(
            k.to_string(),
            serde_json::Value::String(redact_header_value(k, raw_v)),
        );
    }

    req.extensions_mut().insert(trace_ctx.clone());

    let start_ns = now_unix_ns();
    let timer = Instant::now();
    let mut resp = next.run(req).await;

    if let Ok(hv) = HeaderValue::from_str(&trace_ctx.to_traceparent()) {
        resp.headers_mut()
            .insert(HeaderName::from_static("traceparent"), hv);
    }
    resp.headers_mut()
        .entry(HeaderName::from_static("x-demo-runtime"))
        .or_insert_with(|| HeaderValue::from_static("live-origin"));

    let status_code = resp.status().as_u16();
    let span_status = if status_code >= 500 { "ERROR" } else { "OK" };
    state.telemetry.record_span(
        &trace_ctx,
        &format!("HTTP {method} {path}"),
        "SERVER",
        span_status,
        start_ns,
        i64::try_from(timer.elapsed().as_nanos()).unwrap_or(i64::MAX),
        serde_json::json!({
            "http.method": method,
            "http.route": path,
            "http.status_code": status_code,
            "http.headers": redacted_headers,
        }),
    );

    resp
}

fn error_response(err: LedgerError, trace_id: &str) -> Response {
    let status = err.http_status();
    let body = err.to_envelope(trace_id);
    (status, Json(body)).into_response()
}

fn warming_response(phase: String) -> Response {
    let body = WarmingUpBody {
        status: "warming_up",
        ready: false,
        retry_after_ms: 1500,
        phase,
    };
    let mut resp = (StatusCode::ACCEPTED, Json(body)).into_response();
    resp.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    resp
}

async fn healthz(State(state): State<Arc<AppState>>) -> Response {
    match state.readiness_state().await {
        AppReadiness::WarmingUp { phase } => warming_response(phase),
        AppReadiness::Ready => {
            let head_seq = state.store.head_state().await.map(|(s, _)| s).unwrap_or(0);
            (
                StatusCode::OK,
                Json(HealthReadyBody {
                    status: "ok",
                    ready: true,
                    head_seq,
                    kafka_mode: state.kafka_mode().to_string(),
                    kafka_degraded: state.kafka_degraded(),
                }),
            )
                .into_response()
        }
    }
}

async fn get_snapshot(
    State(state): State<Arc<AppState>>,
    Extension(trace_ctx): Extension<TraceContext>,
) -> Response {
    let child = trace_ctx.child();
    match state.readiness_state().await {
        AppReadiness::WarmingUp { phase } => warming_response(phase),
        AppReadiness::Ready => match state.snapshot().await {
            Ok(snap) => {
                let mut resp = (StatusCode::OK, Json(snap)).into_response();
                resp.headers_mut().insert(
                    header::CACHE_CONTROL,
                    HeaderValue::from_static("public, max-age=5, stale-while-revalidate=30"),
                );
                resp
            }
            Err(err) => error_response(err, &child.trace_id),
        },
    }
}

async fn list_entries(
    State(state): State<Arc<AppState>>,
    Extension(trace_ctx): Extension<TraceContext>,
    Query(query): Query<ListEntriesQuery>,
) -> Response {
    let child = trace_ctx.child();
    if let Err(LedgerError::WarmingUp { phase }) = state.ensure_ready().await {
        return warming_response(phase);
    }
    let limit = query.limit.unwrap_or(50);
    match state.store.list_entries(limit, query.before_seq).await {
        Ok((entries, head_seq)) => (
            StatusCode::OK,
            Json(ListEntriesResponse { entries, head_seq }),
        )
            .into_response(),
        Err(err) => error_response(err, &child.trace_id),
    }
}

async fn append_entry(
    State(state): State<Arc<AppState>>,
    Extension(trace_ctx): Extension<TraceContext>,
    body: Bytes,
) -> Response {
    let child = trace_ctx.child();
    let input: AppendEntryInput = match serde_json::from_slice(&body) {
        Ok(v) => v,
        Err(err) => {
            return error_response(
                LedgerError::InvalidInput(format!("invalid JSON body: {err}")),
                &child.trace_id,
            );
        }
    };

    match state.append_entry(input, &child).await {
        Ok(out) => {
            let status = if out.idempotent_replay {
                StatusCode::OK
            } else {
                StatusCode::CREATED
            };
            (status, Json(out)).into_response()
        }
        Err(LedgerError::WarmingUp { phase }) => warming_response(phase),
        Err(err) => error_response(err, &child.trace_id),
    }
}

async fn verify_chain(
    State(state): State<Arc<AppState>>,
    Extension(trace_ctx): Extension<TraceContext>,
) -> Response {
    let child = trace_ctx.child();
    match state.verify_chain(&child).await {
        Ok(res) => (StatusCode::OK, Json(res)).into_response(),
        Err(LedgerError::WarmingUp { phase }) => warming_response(phase),
        Err(err) => error_response(err, &child.trace_id),
    }
}

async fn simulate_tamper(
    State(state): State<Arc<AppState>>,
    Extension(trace_ctx): Extension<TraceContext>,
    body: Bytes,
) -> Response {
    let child = trace_ctx.child();
    let seq = if body.iter().all(|b| b.is_ascii_whitespace()) {
        None
    } else {
        match serde_json::from_slice::<SimulateTamperBody>(&body) {
            Ok(b) => b.seq,
            Err(err) => {
                return error_response(
                    LedgerError::InvalidInput(format!("invalid JSON body: {err}")),
                    &child.trace_id,
                );
            }
        }
    };

    match state.simulate_tamper(seq, &child).await {
        Ok(res) => (StatusCode::OK, Json(res)).into_response(),
        Err(LedgerError::WarmingUp { phase }) => warming_response(phase),
        Err(err) => error_response(err, &child.trace_id),
    }
}

async fn reset_tamper(
    State(state): State<Arc<AppState>>,
    Extension(trace_ctx): Extension<TraceContext>,
) -> Response {
    let child = trace_ctx.child();
    match state.reset_tamper(&child).await {
        Ok(res) => (StatusCode::OK, Json(res)).into_response(),
        Err(LedgerError::WarmingUp { phase }) => warming_response(phase),
        Err(err) => error_response(err, &child.trace_id),
    }
}

async fn replay(
    State(state): State<Arc<AppState>>,
    Extension(trace_ctx): Extension<TraceContext>,
    Query(query): Query<ReplayQuery>,
) -> Response {
    let child = trace_ctx.child();
    let res = match (
        query.from_seq,
        query.to_seq,
        query.from_offset,
        query.to_offset,
    ) {
        (Some(from), Some(to), None, None) => state.replay_by_seq(from, to).await,
        (None, None, Some(from), Some(to)) => state.replay_by_offset(from, to).await,
        (Some(from), None, None, None) => match state.store.head_state().await {
            Ok((head, _)) => state.replay_by_seq(from, head.max(from)).await,
            Err(e) => Err(e),
        },
        _ => Err(LedgerError::InvalidInput(
            "provide either from_seq & to_seq or from_offset & to_offset".to_string(),
        )),
    };

    match res {
        Ok(out) => (StatusCode::OK, Json(out)).into_response(),
        Err(LedgerError::WarmingUp { phase }) => warming_response(phase),
        Err(err) => error_response(err, &child.trace_id),
    }
}

async fn list_fixtures() -> impl IntoResponse {
    (StatusCode::OK, Json(builtin_fixtures()))
}

async fn validate_invoice(
    State(state): State<Arc<AppState>>,
    Extension(trace_ctx): Extension<TraceContext>,
    body: Bytes,
) -> Response {
    let child = trace_ctx.child();
    let req: ValidateBody = match serde_json::from_slice(&body) {
        Ok(v) => v,
        Err(err) => {
            return error_response(
                LedgerError::InvalidInput(format!("invalid JSON body: {err}")),
                &child.trace_id,
            );
        }
    };

    match state
        .validate_and_maybe_commit(
            &req.format,
            &req.profile,
            &req.payload,
            req.commit_to_ledger,
            req.idempotency_key,
            &child,
        )
        .await
    {
        Ok(resp) => (StatusCode::OK, Json(resp)).into_response(),
        Err(LedgerError::WarmingUp { phase }) => warming_response(phase),
        Err(err) => error_response(err, &child.trace_id),
    }
}

async fn list_traces(
    State(state): State<Arc<AppState>>,
    Extension(trace_ctx): Extension<TraceContext>,
    Query(query): Query<TracesQuery>,
) -> Response {
    let child = trace_ctx.child();
    let limit = query.limit.unwrap_or(100);
    match state.store.list_traces(limit).await {
        Ok(spans) => (StatusCode::OK, Json(spans)).into_response(),
        Err(err) => error_response(err, &child.trace_id),
    }
}

async fn reconcile_usdc(Extension(trace_ctx): Extension<TraceContext>, body: Bytes) -> Response {
    let child = trace_ctx.child();
    let req: ReconcileUsdcRequest = match serde_json::from_slice(&body) {
        Ok(v) => v,
        Err(err) => {
            return error_response(
                LedgerError::InvalidInput(format!("invalid JSON body: {err}")),
                &child.trace_id,
            );
        }
    };
    match reconcile_document_with_usdc(&req) {
        Ok(out) => (StatusCode::OK, Json(out)).into_response(),
        Err(err) => error_response(LedgerError::from(err), &child.trace_id),
    }
}

#[derive(Debug, Serialize)]
struct UsdcWindowBlocks {
    from: u64,
    to: u64,
}

#[derive(Debug, Serialize)]
struct UsdcTransferItem {
    tx_hash: String,
    block_number: u64,
    from: String,
    to: String,
    amount_usdc: String,
    basescan_url: String,
    status: &'static str,
}

#[derive(Debug, Serialize)]
struct UsdcStreamResponse {
    network: &'static str,
    contract: &'static str,
    window_blocks: UsdcWindowBlocks,
    rpc_used: &'static str,
    reorg_detected: bool,
    transfers: Vec<UsdcTransferItem>,
}

async fn usdc_stream() -> impl IntoResponse {
    (
        StatusCode::OK,
        Json(UsdcStreamResponse {
            network: "base-sepolia",
            contract: BASE_SEPOLIA_USDC_CONTRACT,
            window_blocks: UsdcWindowBlocks { from: 0, to: 0 },
            rpc_used: "origin-local (edge cron polls Base-Sepolia)",
            reorg_detected: false,
            transfers: Vec::new(),
        }),
    )
}
