use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tokio::sync::watch;
use tonic::{Code, Request as TonicRequest};
use tower::ServiceExt;

use veriledger::grpc::LedgerGrpcService;
use veriledger::grpc::proto::ledger_service_client::LedgerServiceClient;
use veriledger::grpc::proto::ledger_service_server::LedgerService;
use veriledger::grpc::proto::veri_ledger_service_client::VeriLedgerServiceClient;
use veriledger::grpc::proto::veri_ledger_service_server::{
    VeriLedgerService, VeriLedgerServiceServer,
};
use veriledger::grpc::proto::{
    AppendEntryRequest, Direction as ProtoDirection, EntryLine as ProtoEntryLine, HealthRequest,
    RecordJournalEntryRequest, VerifyChainRequest, VerifyIntegrityRequest,
};
use veriledger::kafka::karapace::KarapaceClient;
use veriledger::kafka::{EventStream, MockKafkaBroker};
use veriledger::rest::build_router;
use veriledger::storage::LedgerStore;
use veriledger::storage::memory::InMemoryStore;
use veriledger::telemetry::TelemetryHub;
use veriledger::telemetry::otlp_http::build_otlp_payload;
use veriledger::{AppReadiness, AppState};

fn make_test_state() -> (Arc<AppState>, Arc<MockKafkaBroker>, watch::Sender<bool>) {
    let store: Arc<dyn LedgerStore> = Arc::new(InMemoryStore::new());
    let broker = Arc::new(MockKafkaBroker::new());
    let broker_trait: Arc<dyn EventStream> = broker.clone();
    let karapace = Arc::new(KarapaceClient::new(None, None, None).expect("karapace"));
    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let (telemetry, _handle) = TelemetryHub::spawn(
        Arc::clone(&store),
        "veriledger-test".to_string(),
        None,
        None,
        shutdown_rx,
    );

    let state = AppState::new_in_memory(
        store,
        broker_trait,
        karapace,
        telemetry,
        "veriledger.audit.v1".to_string(),
    );
    (state, broker, shutdown_tx)
}

async fn body_json(resp: axum::response::Response) -> Value {
    let bytes = resp
        .into_body()
        .collect()
        .await
        .expect("collect body")
        .to_bytes();
    serde_json::from_slice(&bytes).expect("json body")
}

#[tokio::test]
async fn warming_up_returns_202_no_store_and_ready_returns_200_cached() {
    let (state, _broker, shutdown_tx) = make_test_state();
    {
        let mut r = state.readiness.write().await;
        *r = AppReadiness::WarmingUp {
            phase: "rehydrating".to_string(),
        };
    }

    let app = build_router(Arc::clone(&state), &[], None);

    let health_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/healthz")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(health_resp.status(), StatusCode::ACCEPTED);
    assert_eq!(
        health_resp.headers().get(header::CACHE_CONTROL).unwrap(),
        "no-store"
    );
    let hb = body_json(health_resp).await;
    assert_eq!(hb["status"], "warming_up");
    assert_eq!(hb["ready"], false);

    let snap_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/snapshot")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(snap_resp.status(), StatusCode::ACCEPTED);

    {
        let mut r = state.readiness.write().await;
        *r = AppReadiness::Ready;
    }

    let ready_snap = app
        .oneshot(
            Request::builder()
                .uri("/api/snapshot")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(ready_snap.status(), StatusCode::OK);
    assert_eq!(
        ready_snap.headers().get(header::CACHE_CONTROL).unwrap(),
        "public, max-age=5, stale-while-revalidate=30"
    );
    let sb = body_json(ready_snap).await;
    assert_eq!(sb["status"], "ready");
    assert_eq!(sb["fixtures"].as_array().unwrap().len(), 6);

    let _ = shutdown_tx.send(true);
}

#[tokio::test]
async fn rest_append_tamper_lock_reset_replay_and_redaction_flow() {
    let (state, _broker, shutdown_tx) = make_test_state();
    let app = build_router(Arc::clone(&state), &[], None);

    // Tamper on empty ledger -> 409 Conflict
    let empty_tamper = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/simulate-tamper")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(empty_tamper.status(), StatusCode::CONFLICT);

    // Unbalanced entry -> 422
    let unbalanced = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/entries")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    json!({
                        "idempotency_key": "bad-1",
                        "source_service": "test",
                        "correlation_id": "c-bad",
                        "lines": [
                            { "account_code": "1000", "direction": "DEBIT", "amount_cents": 500, "currency": "EUR" },
                            { "account_code": "4000", "direction": "CREDIT", "amount_cents": 400, "currency": "EUR" }
                        ]
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(unbalanced.status(), StatusCode::UNPROCESSABLE_ENTITY);

    // Valid append with sensitive headers + traceparent -> 201 Created
    let incoming_tp = "00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01";
    let created = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/entries")
                .header(header::CONTENT_TYPE, "application/json")
                .header("traceparent", incoming_tp)
                .header("authorization", "Bearer super-secret-token")
                .header("x-origin-secret", "origin-123")
                .header("cookie", "session=abc")
                .body(Body::from(
                    json!({
                        "idempotency_key": "ok-1",
                        "source_service": "billing",
                        "correlation_id": "corr-1",
                        "lines": [
                            { "account_code": "1000:Cash", "direction": "DEBIT", "amount_cents": 2500, "currency": "EUR" },
                            { "account_code": "4000:Revenue", "direction": "CREDIT", "amount_cents": 2500, "currency": "EUR" }
                        ],
                        "metadata": { "z": 1, "a": 2 }
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(created.status(), StatusCode::CREATED);
    let resp_tp = created
        .headers()
        .get("traceparent")
        .unwrap()
        .to_str()
        .unwrap();
    assert!(resp_tp.starts_with("00-4bf92f3577b34da6a3ce929d0e0e4736-"));

    // Flush outbox so kafka_offset=0 is recorded
    let flushed = state.outbox_relay.flush_once().await.unwrap();
    assert_eq!(flushed, 1);

    // Replay by offset=0..=0 succeeds
    let replay_ok = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/replay?from_offset=0&to_offset=0")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(replay_ok.status(), StatusCode::OK);
    let rj = body_json(replay_ok).await;
    assert_eq!(rj["entry_count"], 1);
    assert_eq!(rj["total_debits_by_currency"]["EUR"], 2500);

    // Missing offset -> 404 Not Found
    let replay_missing = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/replay?from_offset=99&to_offset=100")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(replay_missing.status(), StatusCode::NOT_FOUND);

    // Simulate tamper -> verify fails at seq 1 -> new writes return 409 Conflict
    let tampered = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/simulate-tamper")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(tampered.status(), StatusCode::OK);

    let verified_bad = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/verify")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let vb = body_json(verified_bad).await;
    assert_eq!(vb["valid"], false);
    assert_eq!(vb["corrupted_seq"], 1);

    let blocked_write = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/entries")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    json!({
                        "idempotency_key": "ok-2",
                        "source_service": "billing",
                        "correlation_id": "corr-2",
                        "lines": [
                            { "account_code": "1000:Cash", "direction": "DEBIT", "amount_cents": 100, "currency": "EUR" },
                            { "account_code": "4000:Revenue", "direction": "CREDIT", "amount_cents": 100, "currency": "EUR" }
                        ]
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(blocked_write.status(), StatusCode::CONFLICT);

    // gRPC AppendEntry also returns FAILED_PRECONDITION while tamper_active
    let grpc = LedgerGrpcService::new(Arc::clone(&state));
    let grpc_err = grpc
        .append_entry(TonicRequest::new(AppendEntryRequest {
            idempotency_key: "grpc-blocked".to_string(),
            source_service: "actguard".to_string(),
            correlation_id: "c".to_string(),
            lines: vec![
                ProtoEntryLine {
                    account_code: "1000".to_string(),
                    direction: ProtoDirection::Debit as i32,
                    amount_cents: 100,
                    currency: "EUR".to_string(),
                },
                ProtoEntryLine {
                    account_code: "4000".to_string(),
                    direction: ProtoDirection::Credit as i32,
                    amount_cents: 100,
                    currency: "EUR".to_string(),
                },
            ],
            metadata_json: "{}".to_string(),
        }))
        .await
        .unwrap_err();
    assert_eq!(grpc_err.code(), Code::FailedPrecondition);

    // Reset tamper -> chain valid again
    let reset_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/simulate-tamper/reset")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(reset_resp.status(), StatusCode::OK);
    let rj = body_json(reset_resp).await;
    assert_eq!(rj["valid"], true);

    // gRPC Health + VerifyChain succeed
    let health = grpc
        .health(TonicRequest::new(HealthRequest {}))
        .await
        .unwrap()
        .into_inner();
    assert!(health.ready);
    assert_eq!(health.head_seq, 1);

    let v_grpc = grpc
        .verify_chain(TonicRequest::new(VerifyChainRequest {}))
        .await
        .unwrap()
        .into_inner();
    assert!(v_grpc.valid);

    // Allow telemetry worker to flush and confirm sensitive headers redacted
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    let _ = shutdown_tx.send(true);
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;

    let spans = state.store.list_traces(50).await.unwrap();
    assert!(!spans.is_empty());
    let serialized = serde_json::to_string(&spans).unwrap();
    assert!(!serialized.contains("super-secret-token"));
    assert!(!serialized.contains("origin-123"));
    assert!(!serialized.contains("session=abc"));
    assert!(serialized.contains("[REDACTED]"));

    let otlp_json = build_otlp_payload("veriledger", &spans).to_string();
    assert!(!otlp_json.contains("super-secret-token"));
    assert!(spans.iter().all(|s| !s.name.is_empty()
        && s.start_time_ns > 1_000_000_000_000_000_000
        && s.duration_ns >= 0));

    // Verify W3C traceparent continuity: HTTP span and child ledger.append_entry span share trace_id + parent_span_id link
    let http_append = spans
        .iter()
        .find(|s| {
            s.name == "HTTP POST /api/v1/entries"
                && s.trace_id == "4bf92f3577b34da6a3ce929d0e0e4736"
        })
        .expect("HTTP POST /api/v1/entries span present");
    assert_eq!(http_append.parent_span_id, "00f067aa0ba902b7");

    let ledger_append = spans
        .iter()
        .find(|s| {
            s.name == "ledger.append_entry" && s.trace_id == "4bf92f3577b34da6a3ce929d0e0e4736"
        })
        .expect("child ledger.append_entry span present with matching trace_id");
    assert_eq!(ledger_append.parent_span_id, http_append.span_id);
}

#[tokio::test]
async fn actguard_veriledger_service_record_and_verify_integrity() {
    let (state, _broker, shutdown_tx) = make_test_state();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let incoming = Box::pin(futures::stream::unfold(listener, |l| async move {
        let res = l.accept().await.map(|(stream, _)| stream);
        Some((res, l))
    }));
    let mut server_shutdown = shutdown_tx.subscribe();

    let svc = LedgerGrpcService::new(Arc::clone(&state));
    let server_task = tokio::spawn(async move {
        tonic::transport::Server::builder()
            .add_service(VeriLedgerServiceServer::new(svc))
            .serve_with_incoming_shutdown(incoming, async move {
                let _ = server_shutdown.changed().await;
            })
            .await
            .unwrap();
    });

    let endpoint = format!("http://{addr}");
    let mut client = VeriLedgerServiceClient::connect(endpoint).await.unwrap();

    let rec = client
        .record_journal_entry(RecordJournalEntryRequest {
            idempotency_key: "actguard-idem-1".to_string(),
            action_id: "action-uuid-001".to_string(),
            account_debit: "1000:Clearing".to_string(),
            account_credit: "2100:RefundLiability".to_string(),
            amount_cents: 45_000,
            currency: "USD".to_string(),
            trace_id: "4bf92f3577b34da6a3ce929d0e0e4736".to_string(),
        })
        .await
        .unwrap()
        .into_inner();
    assert_eq!(rec.entry_id, "1");
    assert!(rec.committed);
    assert_eq!(rec.balance_checksum.len(), 64);

    // Direct trait verify for another action returns 0 count, while action-uuid-001 returns 1
    let verify_action = client
        .verify_integrity(VerifyIntegrityRequest {
            action_id: "action-uuid-001".to_string(),
        })
        .await
        .unwrap()
        .into_inner();
    assert!(verify_action.balanced);
    assert_eq!(verify_action.entry_count, 1);

    let verify_all = LedgerGrpcService::new(Arc::clone(&state))
        .verify_integrity(TonicRequest::new(VerifyIntegrityRequest {
            action_id: String::new(),
        }))
        .await
        .unwrap()
        .into_inner();
    assert!(verify_all.balanced);
    assert_eq!(verify_all.entry_count, 1);

    let _ = shutdown_tx.send(true);
    let _ = server_task.await;
}

#[tokio::test]
async fn origin_shared_secret_protects_api_routes_and_exempts_healthz() {
    let store: Arc<dyn LedgerStore> = Arc::new(InMemoryStore::new());
    let broker: Arc<dyn EventStream> = Arc::new(MockKafkaBroker::new());
    let karapace = Arc::new(KarapaceClient::new(None, None, None).expect("karapace"));
    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let (telemetry, _handle) = TelemetryHub::spawn(
        Arc::clone(&store),
        "veriledger-auth-test".to_string(),
        None,
        None,
        shutdown_rx,
    );

    let outbox_relay = veriledger::kafka::producer::OutboxRelay::new(
        Arc::clone(&store),
        Arc::clone(&broker),
        Arc::clone(&karapace),
    );
    let state = Arc::new(AppState {
        store: Arc::clone(&store),
        broker,
        karapace,
        outbox_relay,
        telemetry,
        readiness: Arc::new(tokio::sync::RwLock::new(AppReadiness::Ready)),
        kafka_topic: "veriledger.audit.v1".to_string(),
        service_name: "veriledger-auth-test".to_string(),
        origin_shared_secret: Some("edge-origin-secret-v1".to_string()),
    });

    let app = build_router(Arc::clone(&state), &[], None);

    // /healthz remains accessible for Render/K8s probes without secret
    let health = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/healthz")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(health.status(), StatusCode::OK);

    // Missing secret on /api/snapshot -> 401
    let missing = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/snapshot")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(missing.status(), StatusCode::UNAUTHORIZED);

    // Wrong secret -> 401
    let wrong = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/snapshot")
                .header("x-origin-secret", "wrong-secret")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(wrong.status(), StatusCode::UNAUTHORIZED);

    // Matching secret -> 200 OK
    let ok = app
        .oneshot(
            Request::builder()
                .uri("/api/snapshot")
                .header("x-origin-secret", "edge-origin-secret-v1")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(ok.status(), StatusCode::OK);

    // Confirm secret stays redacted in telemetry spans
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    let _ = shutdown_tx.send(true);
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;

    let spans = state.store.list_traces(20).await.unwrap();
    let serialized = serde_json::to_string(&spans).unwrap();
    assert!(!serialized.contains("edge-origin-secret-v1"));
    assert!(!serialized.contains("wrong-secret"));
}

struct ChildKillGuard(Option<std::process::Child>);

impl Drop for ChildKillGuard {
    fn drop(&mut self) {
        if let Some(mut child) = self.0.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

fn pick_ephemeral_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .expect("bind ephemeral port")
        .local_addr()
        .expect("local addr")
        .port()
}

#[tokio::test]
async fn unreachable_kafka_broker_degrades_gracefully_without_startup_crash() {
    let closed_kafka_port = pick_ephemeral_port();
    let http_port = pick_ephemeral_port();
    let grpc_port = pick_ephemeral_port();

    let mut cmd = std::process::Command::new(env!("CARGO_BIN_EXE_veriledger"));
    cmd.env_remove("DATABASE_URL")
        .env_remove("VERILEDGER_DATABASE_URL")
        .env_remove("ORIGIN_SHARED_SECRET")
        .env_remove("ORIGIN_SECRET")
        .env_remove("SCHEMA_REGISTRY_URL")
        .env("HTTP_ADDR", format!("127.0.0.1:{http_port}"))
        .env("GRPC_ADDR", format!("127.0.0.1:{grpc_port}"))
        .env("KAFKA_BROKERS", format!("127.0.0.1:{closed_kafka_port}"))
        .env("KAFKA_TLS", "false")
        .env("KAFKA_SASL_MECHANISM", "SCRAM-SHA-256")
        .env("KAFKA_SASL_USERNAME", "demo-user")
        .env("KAFKA_SASL_PASSWORD", "super-secret-kafka-pass")
        .env("RUST_LOG", "info")
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());

    let child = cmd.spawn().expect("spawn veriledger binary");
    let mut guard = ChildKillGuard(Some(child));

    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(2))
        .build()
        .expect("reqwest client");

    let health_url = format!("http://127.0.0.1:{http_port}/healthz");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(8);
    let mut health_json: Option<Value> = None;

    while std::time::Instant::now() < deadline {
        if let Some(status) = guard
            .0
            .as_mut()
            .expect("child")
            .try_wait()
            .expect("try_wait")
        {
            let output = guard
                .0
                .take()
                .expect("child")
                .wait_with_output()
                .expect("collect output");
            panic!(
                "veriledger crashed on unreachable KAFKA_BROKERS with status {status}; stdout={} stderr={}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
        }

        if let Ok(resp) = client.get(&health_url).send().await
            && resp.status() == reqwest::StatusCode::OK
        {
            let body: Value = resp.json().await.expect("parse healthz json");
            if body["ready"] == Value::Bool(true) {
                health_json = Some(body);
                break;
            }
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }

    let hb = health_json.expect("veriledger /healthz did not become Ready within 8s");
    assert_eq!(hb["status"], "ok");
    assert_eq!(hb["ready"], true);
    assert_eq!(hb["kafka_mode"], "rskafka-degraded");
    assert_eq!(hb["kafka_degraded"], true);

    // /api/v1/snapshot must serve 200 OK while degraded
    let snap_resp = client
        .get(format!("http://127.0.0.1:{http_port}/api/v1/snapshot"))
        .send()
        .await
        .expect("GET /api/v1/snapshot");
    assert_eq!(snap_resp.status(), reqwest::StatusCode::OK);
    let snap: Value = snap_resp.json().await.expect("parse snapshot json");
    assert_eq!(snap["status"], "ready");

    // Appending a balanced entry must persist durably even while Kafka is unreachable
    let append_resp = client
        .post(format!("http://127.0.0.1:{http_port}/api/v1/entries"))
        .json(&json!({
            "idempotency_key": "degraded-boot-entry-1",
            "source_service": "resilience-test",
            "correlation_id": "corr-degraded-1",
            "lines": [
                { "account_code": "1000:Cash", "direction": "DEBIT", "amount_cents": 1500, "currency": "EUR" },
                { "account_code": "4000:Revenue", "direction": "CREDIT", "amount_cents": 1500, "currency": "EUR" }
            ]
        }))
        .send()
        .await
        .expect("POST /api/v1/entries");
    assert_eq!(append_resp.status(), reqwest::StatusCode::CREATED);

    // gRPC Health must also come up and honestly report rskafka-degraded
    let mut grpc_client = LedgerServiceClient::connect(format!("http://127.0.0.1:{grpc_port}"))
        .await
        .expect("connect gRPC LedgerService");
    let grpc_health = grpc_client
        .health(HealthRequest {})
        .await
        .expect("gRPC Health")
        .into_inner();
    assert_eq!(grpc_health.status, "ok");
    assert!(grpc_health.ready);
    assert_eq!(grpc_health.head_seq, 1);
    assert_eq!(grpc_health.kafka_mode, "rskafka-degraded");

    // Terminate cleanly and inspect logs for structured warning + zero credential leak
    let mut child = guard.0.take().expect("child");
    let _ = child.kill();
    let output = child.wait_with_output().expect("collect child output");
    let combined_logs = format!(
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        combined_logs.contains("degraded"),
        "expected structured degraded startup warning in logs, got: {combined_logs}"
    );
    assert!(
        !combined_logs.contains("super-secret-kafka-pass"),
        "SASL password must never leak in startup logs"
    );
}

#[tokio::test]
async fn unresolvable_dns_kafka_broker_degrades_gracefully_with_public_tls() {
    let mut cfg = veriledger::config::AppConfig::from_env();
    cfg.kafka_brokers = Some("nonexistent.invalid:9092".to_string());
    cfg.kafka_tls = true;
    cfg.kafka_ca_pem = None; // Public WebPKI roots (no custom CA PEM required)
    cfg.kafka_sasl_mechanism = Some("SCRAM-SHA-256".to_string());
    cfg.kafka_sasl_username = Some("demo-user".to_string());
    cfg.kafka_sasl_password = Some("demo-pass".to_string());
    cfg.kafka_connect_timeout_ms = 500;
    cfg.kafka_reconnect_interval_secs = 60;

    let broker = veriledger::kafka::connect_broker(&cfg).await;
    assert!(broker.is_degraded());
    assert_eq!(broker.mode_name(), "rskafka-degraded");

    let store: Arc<dyn LedgerStore> = Arc::new(InMemoryStore::new());
    let karapace = Arc::new(KarapaceClient::new(None, None, None).expect("karapace"));
    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let (telemetry, _handle) = TelemetryHub::spawn(
        Arc::clone(&store),
        "veriledger-dns-degraded-test".to_string(),
        None,
        None,
        shutdown_rx,
    );
    let state = AppState::new_in_memory(
        store,
        broker,
        karapace,
        telemetry,
        "veriledger.audit.v1".to_string(),
    );

    let app = build_router(Arc::clone(&state), &[], None);
    let health_resp = app
        .oneshot(
            Request::builder()
                .uri("/healthz")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(health_resp.status(), StatusCode::OK);
    let hb = body_json(health_resp).await;
    assert_eq!(hb["status"], "ok");
    assert_eq!(hb["ready"], true);
    assert_eq!(hb["kafka_mode"], "rskafka-degraded");
    assert_eq!(hb["kafka_degraded"], true);

    let grpc = LedgerGrpcService::new(Arc::clone(&state));
    let grpc_health = grpc
        .health(TonicRequest::new(HealthRequest {}))
        .await
        .unwrap()
        .into_inner();
    assert!(grpc_health.ready);
    assert_eq!(grpc_health.kafka_mode, "rskafka-degraded");

    let _ = shutdown_tx.send(true);
}

#[tokio::test]
async fn rest_validate_ehf_3_0_explicit_and_auto_profiles() {
    let (state, _broker, shutdown_tx) = make_test_state();
    let app = build_router(Arc::clone(&state), &[], None);

    let valid_xml = include_str!("../fixtures/invoices/ehf_3_0_valid.xml");
    let invalid_xml = include_str!("../fixtures/invoices/ehf_3_0_invalid_org.xml");

    for profile in ["ehf_3_0", "auto"] {
        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/validate")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        json!({
                            "format": "xml",
                            "profile": profile,
                            "payload": valid_xml,
                            "commit_to_ledger": profile == "ehf_3_0",
                            "idempotency_key": format!("ehf-api-test-{profile}")
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let body = body_json(resp).await;
        assert_eq!(body["valid"], true);
        assert_eq!(body["profile"], "ehf_3_0");
        assert_eq!(body["currency"], "NOK");
        assert_eq!(body["total_cents"], 1_500_000);
        assert_eq!(body["tax_total_cents"], 300_000);
        if profile == "ehf_3_0" {
            assert_eq!(body["committed_entry"]["seq"], 1);
        }
    }

    let invalid_resp = app
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/validate")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(
                    json!({
                        "format": "xml",
                        "profile": "ehf_3_0",
                        "payload": invalid_xml
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(invalid_resp.status(), StatusCode::OK);
    let inv_body = body_json(invalid_resp).await;
    assert_eq!(inv_body["valid"], false);
    assert_eq!(inv_body["profile"], "ehf_3_0");
    let rule_ids: Vec<&str> = inv_body["diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|d| d["rule_id"].as_str())
        .collect();
    assert!(rule_ids.contains(&"EHF-30-ORG-01"));
    assert!(rule_ids.contains(&"EHF-30-MVA-01"));

    let _ = shutdown_tx.send(true);
}

#[tokio::test]
async fn idle_polling_defaults_false_and_outbox_wakes_strictly_on_notify() {
    let cfg = veriledger::config::AppConfig::from_env();
    assert!(!cfg.idle_polling);

    let (state, broker, shutdown_tx) = make_test_state();
    let relay = state.outbox_relay.clone().with_idle_polling(false);
    let relay_handle = relay.spawn(shutdown_tx.subscribe());

    // Idle wait > 500ms must produce 0 broker records when no entry is appended.
    tokio::time::sleep(std::time::Duration::from_millis(600)).await;
    assert_eq!(broker.records_snapshot().await.len(), 0);

    let ctx = veriledger::telemetry::traceparent::TraceContext::from_header_or_new(None);
    state
        .append_entry(
            veriledger::domain::AppendEntryInput {
                idempotency_key: "event-driven-outbox-1".to_string(),
                source_service: "idle-kill-test".to_string(),
                correlation_id: "corr-idle-1".to_string(),
                lines: vec![
                    veriledger::domain::accounting::EntryLine {
                        account_code: "1000:Cash".to_string(),
                        direction: veriledger::domain::accounting::Direction::Debit,
                        amount_cents: 1000,
                        currency: "USD".to_string(),
                    },
                    veriledger::domain::accounting::EntryLine {
                        account_code: "4000:Rev".to_string(),
                        direction: veriledger::domain::accounting::Direction::Credit,
                        amount_cents: 1000,
                        currency: "USD".to_string(),
                    },
                ],
                metadata: json!({}),
            },
            &ctx,
        )
        .await
        .unwrap();

    // Event-driven wakeup flushes immediately.
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    assert_eq!(broker.records_snapshot().await.len(), 1);

    let _ = shutdown_tx.send(true);
    let _ = relay_handle.await;
}

#[tokio::test]
async fn rest_usdc_stream_and_runtime_header_work() {
    let (state, _broker, shutdown_tx) = make_test_state();
    let app = build_router(Arc::clone(&state), &[], None);

    let stream_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/chain/usdc-stream")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(stream_resp.status(), StatusCode::OK);
    assert_eq!(
        stream_resp.headers().get("x-demo-runtime").unwrap(),
        "live-origin"
    );
    let sb = body_json(stream_resp).await;
    assert_eq!(sb["network"], "base-sepolia");
    assert_eq!(sb["contract"], "0x036CbD53842c5426634e7929541eC2318f3dCF7e");
    assert_eq!(sb["reorg_detected"], false);

    let _ = shutdown_tx.send(true);
}
