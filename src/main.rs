use std::net::SocketAddr;
use std::sync::Arc;

use tokio::sync::{Mutex, RwLock, watch};
use tonic::transport::Server as TonicServer;
use tracing::{error, info, warn};
use tracing_subscriber::EnvFilter;

use veriledger::config::AppConfig;
use veriledger::grpc::LedgerGrpcService;
use veriledger::grpc::proto::ledger_service_server::LedgerServiceServer;
use veriledger::grpc::proto::veri_ledger_service_server::VeriLedgerServiceServer;
use veriledger::kafka::karapace::KarapaceClient;
use veriledger::kafka::producer::OutboxRelay;
use veriledger::kafka::rehydrator::{rehydrate_tail_if_empty_locked, spawn_rehydrator_heartbeat};
use veriledger::kafka::{EventStream, MockKafkaBroker, RskafkaBroker};
use veriledger::rest::build_router;
use veriledger::storage::LedgerStore;
use veriledger::storage::memory::InMemoryStore;
use veriledger::storage::postgres::PostgresStore;
use veriledger::telemetry::TelemetryHub;
use veriledger::{AppReadiness, AppState};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .json()
        .with_current_span(false)
        .init();

    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .max_blocking_threads(4)
        .enable_all()
        .build()?;

    runtime.block_on(async_main())
}

async fn async_main() -> Result<(), Box<dyn std::error::Error>> {
    let cfg = AppConfig::from_env();
    let http_addr: SocketAddr = cfg.http_addr.parse()?;
    let grpc_addr: SocketAddr = cfg.grpc_addr.parse()?;

    let store: Arc<dyn LedgerStore> = match &cfg.database_url {
        Some(url) => {
            info!("connecting to PostgreSQL store");
            Arc::new(PostgresStore::connect(url).await?)
        }
        None => {
            info!("DATABASE_URL unset; starting bounded InMemoryStore sandbox");
            Arc::new(InMemoryStore::new())
        }
    };

    let broker: Arc<dyn EventStream> = match &cfg.kafka_brokers {
        Some(_) => {
            info!("connecting to Kafka broker via rskafka + rustls");
            Arc::new(RskafkaBroker::connect(&cfg).await?)
        }
        None => {
            info!("KAFKA_BROKERS unset; starting bounded MockKafkaBroker");
            Arc::new(MockKafkaBroker::new())
        }
    };

    let karapace = Arc::new(KarapaceClient::new(
        cfg.schema_registry_url.clone(),
        cfg.schema_registry_user.clone(),
        cfg.schema_registry_pass.clone(),
    )?);

    let (shutdown_tx, shutdown_rx) = watch::channel(false);

    let (telemetry, telemetry_handle) = TelemetryHub::spawn(
        Arc::clone(&store),
        cfg.service_name.clone(),
        cfg.otel_endpoint.clone(),
        cfg.otel_headers.clone(),
        shutdown_rx.clone(),
    );

    let publish_lock = Arc::new(Mutex::new(()));
    let outbox_relay = OutboxRelay::with_publish_lock(
        Arc::clone(&store),
        Arc::clone(&broker),
        Arc::clone(&karapace),
        Arc::clone(&publish_lock),
    );

    let readiness = Arc::new(RwLock::new(AppReadiness::WarmingUp {
        phase: "rehydrating".to_string(),
    }));

    let state = Arc::new(AppState {
        store: Arc::clone(&store),
        broker: Arc::clone(&broker),
        karapace: Arc::clone(&karapace),
        outbox_relay: outbox_relay.clone(),
        telemetry: telemetry.clone(),
        readiness: Arc::clone(&readiness),
        kafka_topic: cfg.kafka_topic.clone(),
        kafka_mode: broker.mode_name().to_string(),
        service_name: cfg.service_name.clone(),
        origin_shared_secret: cfg.origin_shared_secret.clone(),
    });

    // Startup rehydration runs before OutboxRelay starts polling so pending rows cannot
    // bump Kafka HWM from 0 -> 1 before tail-50 rehydration completes.
    let warmup_state = Arc::clone(&state);
    let warmup_lock = Arc::clone(&publish_lock);
    let warmup_shutdown = shutdown_rx.clone();
    let (ready_tx, mut ready_rx) = watch::channel(false);
    tokio::spawn(async move {
        if let Err(err) = rehydrate_tail_if_empty_locked(
            &warmup_lock,
            &*warmup_state.store,
            &*warmup_state.broker,
            &warmup_state.karapace,
            &warmup_state.kafka_topic,
            Some(&warmup_state.telemetry),
        )
        .await
        {
            warn!(error = %err, "startup tail re-hydration encountered error; continuing");
        }
        if !*warmup_shutdown.borrow() {
            let mut guard = warmup_state.readiness.write().await;
            *guard = AppReadiness::Ready;
            info!("VeriLedger readiness switched to Ready");
        }
        let _ = ready_tx.send(true);
    });

    let mut outbox_shutdown = shutdown_rx.clone();
    let outbox_handle = tokio::spawn(async move {
        while !*ready_rx.borrow() && !*outbox_shutdown.borrow() {
            tokio::select! {
                res = ready_rx.changed() => {
                    if res.is_err() {
                        break;
                    }
                }
                res = outbox_shutdown.changed() => {
                    if res.is_err() || *outbox_shutdown.borrow() {
                        return;
                    }
                }
            }
        }
        if *outbox_shutdown.borrow() {
            return;
        }
        let inner = outbox_relay.spawn(outbox_shutdown);
        let _ = inner.await;
    });

    let heartbeat_handle = spawn_rehydrator_heartbeat(
        Arc::clone(&publish_lock),
        Arc::clone(&store),
        Arc::clone(&broker),
        Arc::clone(&karapace),
        cfg.kafka_topic.clone(),
        telemetry,
        shutdown_rx.clone(),
    );

    let router = build_router(
        Arc::clone(&state),
        &cfg.allowed_origins,
        cfg.static_dir.as_deref(),
    );

    let http_listener = tokio::net::TcpListener::bind(http_addr).await?;
    info!(%http_addr, %grpc_addr, "VeriLedger listeners bound");

    let mut http_shutdown = shutdown_rx.clone();
    let http_task = tokio::spawn(async move {
        let server = axum::serve(http_listener, router).with_graceful_shutdown(async move {
            while !*http_shutdown.borrow() {
                if http_shutdown.changed().await.is_err() {
                    break;
                }
            }
        });
        if let Err(err) = server.await {
            error!(error = %err, "HTTP server terminated with error");
        }
    });

    let ledger_grpc = LedgerGrpcService::new(Arc::clone(&state));
    let veriledger_grpc = LedgerGrpcService::new(Arc::clone(&state));
    let mut grpc_shutdown = shutdown_rx.clone();
    let grpc_task = tokio::spawn(async move {
        let server = TonicServer::builder()
            .add_service(LedgerServiceServer::new(ledger_grpc))
            .add_service(VeriLedgerServiceServer::new(veriledger_grpc))
            .serve_with_shutdown(grpc_addr, async move {
                while !*grpc_shutdown.borrow() {
                    if grpc_shutdown.changed().await.is_err() {
                        break;
                    }
                }
            });
        if let Err(err) = server.await {
            error!(error = %err, "gRPC server terminated with error");
        }
    });

    wait_for_shutdown_signal().await;
    info!("shutdown signal received; draining servers");
    let _ = shutdown_tx.send(true);

    let _ = tokio::join!(
        http_task,
        grpc_task,
        outbox_handle,
        telemetry_handle,
        heartbeat_handle
    );
    info!("VeriLedger shutdown complete");
    Ok(())
}

async fn wait_for_shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let terminate = async {
        if let Ok(mut sig) =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        {
            sig.recv().await;
        } else {
            std::future::pending::<()>().await;
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => {},
        _ = terminate => {},
    }
}
