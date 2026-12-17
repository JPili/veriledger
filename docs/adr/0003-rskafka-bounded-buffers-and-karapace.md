# ADR 0003: Pure-Rust `rskafka` + `rustls`, Bounded Buffers, and Karapace Schema Registry

- **Status:** Accepted
- **Date:** 2026-12-17

## Context

VeriLedger targets single-container sandbox deployments with strict build and memory constraints:

- Minimal Linux build hosts and static distroless runtime images (`gcr.io/distroless/static:nonroot` via static `x86_64-unknown-linux-musl`) without `cmake`, `librdkafka`, `libssl` runtime packages, or system `protoc`.
- A peak RSS ceiling of `<= 45 MB` under concurrent append, chain-verification, and invoice-validation bursts (`tests/rehydrator_and_rss.rs`), paired with Tokio `worker_threads(2)` and PostgreSQL `max_connections(5)`.

Using `rdkafka` pulls in `rdkafka-sys` (requiring `cmake`, C/C++ toolchains, and native background queues/threads), while unbounded async channels or unpaginated verification queries risk memory spikes under load.

## Decision

### 1. Pure-Rust `rskafka` + `rustls` Across the Entire Dependency Graph

- **Kafka client (`src/kafka/mod.rs`):** `RskafkaBroker` uses `rskafka` (`0.6`, features `transport-tls`, `compression-gzip`) with `rustls` (`ring` crypto provider + `webpki-roots` + `rustls-pemfile`) for both plaintext local Redpanda and `SASL_SSL` (`PLAIN`, `SCRAM-SHA-256`, `SCRAM-SHA-512`, optional `KAFKA_CA_PEM` / `KAFKA_CA_CERT_PATH`).
- **Uniform pure-Rust TLS & Protobuf build (`Cargo.toml`, `build.rs`):** `sqlx` (`tls-rustls-ring-webpki`), `reqwest` (`rustls-tls`), `tonic` (`tls-ring`, `tls-webpki-roots`), and `protoc-bin-vendored` eliminate `cmake`, `librdkafka`, `libssl`, and external `protoc` dependencies.
- **Dual-driver trait abstraction (`EventStream`, `LedgerStore`):** `MockKafkaBroker` and `InMemoryStore` provide an offline zero-dependency sandbox mode when `KAFKA_BROKERS` or `DATABASE_URL` are unset.

### 2. Bounded Buffers and Memory Caps

Every background queue, HTTP boundary, and in-memory structure has an explicit upper bound:

- **Outbox relay (`src/kafka/producer.rs`, `src/kafka/karapace.rs`):** Uses `tokio::sync::Notify` (zero-allocation single-permit coalesced wakeup) rather than an unbounded notification queue, processes `OUTBOX_POLL_BATCH = 50` rows per cycle, enforces `MAX_OUTBOX_RECORD_BYTES = 64 KB` per encoded message, and sets `rskafka` `max_message_size(128 * 1024)`.
- **Telemetry channel (`src/telemetry/mod.rs`):** Uses a bounded `mpsc::channel::<SpanRecord>(512)` (`SPAN_CHANNEL_CAPACITY = 512`) with non-blocking `try_send`, draining in batches of `32` spans (or every `2s`) so slow OTLP/DB sinks never backpressure request handlers.
- **HTTP & storage bounds (`src/rest/mod.rs`, `src/storage/`):** `axum` enforces `DefaultBodyLimit::max(512 * 1024)` (512 KiB); `PostgresStore` caps `PgPoolOptions::max_connections(5)` and streams `verify_chain` in `500`-row keyset chunks; `InMemoryStore`, `MockKafkaBroker`, and `SpanRingBuffer` cap retained rows at `10,000`, `10,000`, and `5,000` respectively.

### 3. Karapace Schema Registry 5-Byte Wire Framing

- **`KarapaceClient` (`src/kafka/karapace.rs`):** When `SCHEMA_REGISTRY_URL` is configured (with optional Basic Auth via `SCHEMA_REGISTRY_USER` / `SCHEMA_REGISTRY_PASS`), `ensure_schema_id` registers/fetches `OUTBOX_EVENT_JSON_SCHEMA` (`OutboxAuditEvent`) at `<base>/subjects/<topic>-value/versions` and caches the returned `u32` ID in an `RwLock<HashMap<String, u32>>`.
- **Wire encoding:** `encode_wire_value` validates required fields locally (`validate_outbox_payload`) and prepends the standard 5-byte Schema Registry header `[0x00, schema_id.to_be_bytes()]` before the compact JSON bytes. When `SCHEMA_REGISTRY_URL` is unset, `KarapaceClient` validates against the identical embedded JSON Schema using deterministic schema ID `1`.

## Consequences

- **Positive:** Compiles cleanly without `cmake` or C libraries, runs in minimal non-root containers, keeps process RSS within `<= 45 MB` under burst load, and emits Schema Registry-compatible Kafka payloads in both online and offline modes.
- **Tradeoff:** `RskafkaBroker` targets partition `0` for strict sequential ledger ordering and straightforward `OffsetAt::Latest` high-watermark detection, trading horizontal multi-partition Kafka throughput for deterministic single-stream ordering.
