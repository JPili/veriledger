use std::env;

#[derive(Debug, Clone)]
pub struct AppConfig {
    pub http_addr: String,
    pub grpc_addr: String,
    pub database_url: Option<String>,
    pub kafka_brokers: Option<String>,
    pub kafka_topic: String,
    pub kafka_tls: bool,
    pub kafka_sasl_mechanism: Option<String>,
    pub kafka_sasl_username: Option<String>,
    pub kafka_sasl_password: Option<String>,
    pub kafka_ca_pem: Option<String>,
    pub kafka_connect_timeout_ms: u64,
    pub kafka_reconnect_interval_secs: u64,
    pub schema_registry_url: Option<String>,
    pub schema_registry_user: Option<String>,
    pub schema_registry_pass: Option<String>,
    pub otel_endpoint: Option<String>,
    pub otel_headers: Option<String>,
    pub allowed_origins: Vec<String>,
    pub static_dir: Option<String>,
    pub service_name: String,
    pub origin_shared_secret: Option<String>,
    pub idle_polling: bool,
}

impl AppConfig {
    pub fn from_env() -> Self {
        let allowed_raw = env::var("ALLOWED_ORIGINS")
            .unwrap_or_else(|_| "http://localhost:3000,http://127.0.0.1:3000".to_string());
        let allowed_origins = allowed_raw
            .split(',')
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();

        let kafka_tls = non_empty_env("KAFKA_TLS")
            .map(|v| matches!(v.to_ascii_lowercase().as_str(), "true" | "1" | "yes"))
            .unwrap_or(false);

        let kafka_ca_pem = non_empty_env("KAFKA_CA_PEM").or_else(|| {
            non_empty_env("KAFKA_CA_CERT_PATH").and_then(|p| std::fs::read_to_string(p).ok())
        });

        let kafka_connect_timeout_ms = non_empty_env("KAFKA_CONNECT_TIMEOUT_MS")
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(5_000)
            .clamp(250, 15_000);

        let kafka_reconnect_interval_secs = non_empty_env("KAFKA_RECONNECT_INTERVAL_SECS")
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(30)
            .clamp(1, 600);

        let idle_polling = non_empty_env("VERILEDGER_IDLE_POLLING")
            .map(|v| matches!(v.to_ascii_lowercase().as_str(), "true" | "1" | "yes"))
            .unwrap_or(false);

        Self {
            http_addr: non_empty_env("HTTP_ADDR").unwrap_or_else(|| "127.0.0.1:8081".to_string()),
            grpc_addr: non_empty_env("GRPC_ADDR").unwrap_or_else(|| "127.0.0.1:50051".to_string()),
            database_url: non_empty_env("VERILEDGER_DATABASE_URL")
                .or_else(|| non_empty_env("DATABASE_URL")),
            kafka_brokers: non_empty_env("KAFKA_BROKERS"),
            kafka_topic: non_empty_env("KAFKA_TOPIC")
                .unwrap_or_else(|| "veriledger.audit.v1".to_string()),
            kafka_tls,
            kafka_sasl_mechanism: non_empty_env("KAFKA_SASL_MECHANISM"),
            kafka_sasl_username: non_empty_env("KAFKA_SASL_USERNAME"),
            kafka_sasl_password: non_empty_env("KAFKA_SASL_PASSWORD"),
            kafka_ca_pem,
            kafka_connect_timeout_ms,
            kafka_reconnect_interval_secs,
            schema_registry_url: non_empty_env("SCHEMA_REGISTRY_URL"),
            schema_registry_user: non_empty_env("SCHEMA_REGISTRY_USER"),
            schema_registry_pass: non_empty_env("SCHEMA_REGISTRY_PASS"),
            otel_endpoint: non_empty_env("OTEL_EXPORTER_OTLP_ENDPOINT"),
            otel_headers: non_empty_env("OTEL_EXPORTER_OTLP_HEADERS"),
            allowed_origins,
            static_dir: non_empty_env("STATIC_DIR"),
            service_name: non_empty_env("OTEL_SERVICE_NAME")
                .unwrap_or_else(|| "veriledger".to_string()),
            origin_shared_secret: non_empty_env("ORIGIN_SHARED_SECRET")
                .or_else(|| non_empty_env("ORIGIN_SECRET")),
            idle_polling,
        }
    }
}

fn non_empty_env(name: &str) -> Option<String> {
    env::var(name).ok().and_then(|v| {
        let trimmed = v.trim().to_string();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed)
        }
    })
}
