# VeriLedger

[![CI](https://github.com/JPili/veriledger/actions/workflows/ci.yml/badge.svg)](https://github.com/JPili/veriledger/actions/workflows/ci.yml)
[![License: Apache-2.0](https://img.shields.io/badge/License-Apache_2.0-blue.svg)](LICENSE)

Tamper-evident SHA-256 hash-chained Merkle audit ledger with checked `i64` integer-cent double-entry accounting, Peppol BIS 3.0 / EU ViDA / JP-PINT e-invoice validation, transactional Kafka outbox with tail re-hydration, pure-HTTP dual OpenTelemetry, and a static Next.js Explorer UI.

**Live Sandbox (zero-login):** https://veriledger-edge.basespan.workers.dev (Cloudflare Workers static edge + direct HTTPS Neon Postgres snapshot reads + `GlobalGateDO` quota gate -> Rust backend on Render -> Neon PostgreSQL + managed serverless Apache Kafka (`ntail.io`, with outbox-buffered graceful degradation) + Grafana Cloud OTLP; automatically handles cold-start `202 warming_up` hydration).

## Distributed Engineering Suite

VeriLedger operates as the cryptographic audit ledger and e-invoicing compliance tier of a three-repository distributed systems suite:

| Repository | Role | Runtime & Key Interfaces | Live Console (Zero-Login) |
| :--- | :--- | :--- | :--- |
| [JPili/actguard](https://github.com/JPili/actguard) | Bounded-autonomy execution firewall, policy/idempotency gateway, and consolidated PID 1 supervisor | Go 1.27 · REST/gRPC · Sole `0 */12 * * *` Kafka heartbeat cron | https://actguard-console.basespan.workers.dev |
| **[JPili/veriledger](https://github.com/JPili/veriledger)** | Tamper-evident SHA-256 Merkle audit ledger, checked `i64` double-entry core, and Peppol / EU ViDA / JP-PINT validator | Rust (static musl) · `axum` `:8081` + `tonic` HTTP/2 gRPC `:50051` | https://veriledger-edge.basespan.workers.dev |
| [JPili/actguard-infra-chaos](https://github.com/JPili/actguard-infra-chaos) | Chaos & exogenous evaluation bench, Helm v3 charts, `kind` pod-kill CI, OpenTofu (GCP/AWS), and consolidated container assembly | Python FastAPI chaos engine · Kubernetes / Helm / OpenTofu | https://actguard-infra-chaos-edge.basespan.workers.dev |

## Architecture

```
Browser / Client
   |  Static Explorer UI (web/out)
   |  GET /api/snapshot -> CF Edge Cache (15s TTL / 60s SWR)
   |    ├─ Primary: direct HTTPS Neon Postgres read (edge-cached, 0 Render wakes)
   |    └─ Fallback: 2500ms-bounded origin fetch -> 202 warming_up + waitUntil wake
   v
Cloudflare Worker Edge (veriledger-edge)
   |-- GlobalGateDO daily UTC quota + per-IP write rate limit
   |-- Mutating guards: Sec-Fetch-Site / same-origin + 415 JSON-only + <=16 KB cap
   |-- Optional ORIGIN_API_PREFIX (e.g. /veriledger) + X-Origin-Secret forwarding
   v
VeriLedger Static Binary (/veriledger, Rust musl, Tokio worker_threads=2, sqlx max_conns=4, <=45 MB RSS)
   |
   +-- axum REST/JSON + optional STATIC_DIR (:8081, optional X-Origin-Secret auth)
   |      |-- /healthz, /api/snapshot, /api/v1/entries, /api/v1/verify
   |      |-- /api/v1/simulate-tamper, /api/v1/replay, /api/v1/validate, /api/v1/traces
   |
   +-- tonic HTTP/2 gRPC (:50051)
   |      |-- veriledger.v1.VeriLedgerService (actguard integration contract)
   |      |-- veriledger.v1.LedgerService (full ledger, replay, validator, snapshot RPCs)
   |
   +-- LedgerEngine
   |      |-- Checked i64 double-entry accounting (Rust + Postgres DEFERRABLE triggers)
   |      |-- Length-framed SHA-256 Merkle chain (prev_hash || seq || canonical_json || timestamp_utc)
   |      |-- Streaming Peppol BIS 3.0 / EU ViDA / JP-PINT XML & JSON validator
   |
   +-- OutboxRelay + Retention-Aware Tail-50 Re-Hydrator
   |      |-- PostgreSQL 16 (ledger_state, audit_entries, audit_lines, veriledger_outbox_events)
   |      |-- ResilientKafkaBroker (rskafka + rustls, graceful degraded fallback + auto-reconnect) -> Kafka / Redpanda (5-byte Karapace framing)
   |
   +-- TelemetryHub (W3C traceparent, header redaction, 512-slot bounded channel)
          |-- Pure-HTTP OTLP/JSON -> OTEL_EXPORTER_OTLP_ENDPOINT/v1/traces
          |-- 5,000-row otel_spans ring buffer (PostgreSQL trigger / in-memory VecDeque)
```

## Quickstart

### 1. Single-Command Container Stack (`docker compose up`)

Start PostgreSQL 16, Redpanda (with Schema Registry on `:18081`), and VeriLedger (REST API + static Explorer UI on `:8081`, gRPC on `:50051`):

```bash
cp .env.example .env
docker compose up --build
```

The standalone `Dockerfile` compiles a static `x86_64-unknown-linux-musl` binary onto `gcr.io/distroless/static:nonroot` at `/veriledger` (`0` libc6 CVEs, `<25 MB` runtime image), allowing both standalone Kubernetes deployments and downstream consolidated images (`COPY --from=ghcr.io/jpili/veriledger:latest /veriledger /veriledger`).

Open `http://127.0.0.1:8081` in a browser for the zero-login Explorer UI, or query the REST API directly:

```bash
curl -s http://127.0.0.1:8081/healthz
curl -s http://127.0.0.1:8081/api/v1/verify
```

### 2. Zero-Dependency Local Sandbox

When `DATABASE_URL` and `KAFKA_BROKERS` are unset, VeriLedger starts in deterministic in-memory mode (`InMemoryStore` capped at `10,000` entries and `MockKafkaBroker` capped at `10,000` records):

```bash
cargo run
```

To build and test the static Explorer UI (`web/`) and Cloudflare Worker (`edge/`) locally:

```bash
cd web && npm run typecheck && npm test && npm run build
cd ../edge && npm run typecheck && npm test
```

## Verification and Reproducible Benchmarks

Run formatting, strict lints, unit tests, `proptest` (`10,000` randomized cases per invariant), API/gRPC tests, and RSS ceiling checks:

```bash
cargo fmt --check
CARGO_BUILD_JOBS=2 cargo clippy --all-targets -- -D warnings
CARGO_BUILD_JOBS=2 cargo test --all-targets
```

Integration tests requiring live PostgreSQL and Redpanda containers (`live_postgres_triggers_and_redpanda_rehydrator`) are marked `#[ignore]` locally and run in CI with:

```bash
CARGO_BUILD_JOBS=2 cargo test --all-targets -- --ignored
```

Run the reproducible `criterion` microbenchmarks (`append_entry`, `verify_chain_1000`, `validate_peppol_xml`, `validate_jp_pint_xml`) and HTTP load probe, recording measured results and host RSS in `docs/benchmarks/BENCHMARK_REPORT.md`:

```bash
make bench
```

## API and gRPC Summary

### REST Endpoints (`:8081`)

| Endpoint | Method | Purpose |
| :--- | :--- | :--- |
| `/healthz` | `GET` | Readiness probe (`200 ok` with `kafka_mode` + `kafka_degraded` or `202 warming_up` with `Cache-Control: no-store`; exempt from `X-Origin-Secret`) |
| `/api/snapshot`, `/api/v1/snapshot` | `GET` | Edge-cacheable state snapshot (entries, balances, traces, fixtures) |
| `/api/v1/entries` | `GET`, `POST` | Descending entry pagination (`limit`, `before_seq`) and idempotent append |
| `/api/v1/verify` | `GET` | Genesis-to-head Merkle verification returning exact `corrupted_seq` on mismatch |
| `/api/v1/simulate-tamper` | `POST` | Flips one safe ASCII bit in stored `canonical_json` without emitting outbox events |
| `/api/v1/simulate-tamper/reset` | `POST` | Restores exact pre-tamper bytes from `tamper_backups` and re-verifies |
| `/api/v1/replay` | `GET` | Point-in-time balance fold by `?from_seq=&to_seq=` or `?from_offset=&to_offset=` |
| `/api/v1/validate/fixtures` | `GET` | Lists built-in zero-PII synthetic e-invoice fixtures |
| `/api/v1/validate` | `POST` | Validates UBL 2.1 XML/JSON invoices with optional `commit_to_ledger` |
| `/api/v1/traces` | `GET` | Reads recent W3C spans from the `5,000`-row `otel_spans` ring buffer |

### gRPC Services (`:50051`)

Both services share a single `tonic` HTTP/2 server on `GRPC_ADDR`:

- **`veriledger.v1.VeriLedgerService`** (`proto/veriledger/v1/veriledger.proto`): `RecordJournalEntry`, `VerifyIntegrity` (contract for sibling `actguard`).
- **`veriledger.v1.LedgerService`** (`proto/veriledger/v1/ledger.proto`): `AppendEntry`, `GetEntry`, `ListEntries`, `VerifyChain`, `Replay`, `ValidateInvoice`, `GetSnapshot`, `Health`.

## E-Invoice Compliance Validator

Built-in pure-Rust parsers (`quick-xml`, `serde_json`, and fixed-point decimal math with zero `f64` usage) validate synthetic invoices across three profiles and emit balanced double-entry lines (`AccountsReceivable`, `Revenue`, and `TaxPayable` when `tax_total_cents > 0`):

- **Peppol BIS 3.0:** Supplier/customer `EndpointID` and EAS `schemeID`, ISO 4217 currency precision, line `quantity * price == LineExtensionAmount`, and `TaxExclusiveAmount + TaxAmount == TaxInclusiveAmount == PayableAmount`.
- **EU ViDA:** Peppol base rules plus seller/buyer EU VAT ID format (`^[A-Z]{2}[A-Za-z0-9]{2,12}$`), `PaymentMeansCode`, VAT category (`S`, `AE`, `K`, `E`, `Z`), and mandatory `TaxExemptionReasonCode` on non-standard categories.
- **JP-PINT:** `JPY` zero-decimal currency enforcement (rejecting fractional amounts such as `.50`), Qualified Invoice Issuer registration ID (`^T[0-9]{13}$`), and `10%` / `8%` consumption tax rate checks.

Six representative zero-PII synthetic fixtures live in `fixtures/invoices/`.

## Configuration and Architecture Decisions

All runtime configuration variables (`HTTP_ADDR`, `GRPC_ADDR`, `ORIGIN_SHARED_SECRET`, `VERILEDGER_DATABASE_URL`, `DATABASE_URL`, `KAFKA_BROKERS`, `KAFKA_TLS`, `KAFKA_SASL_*`, `KAFKA_CONNECT_TIMEOUT_MS`, `KAFKA_RECONNECT_INTERVAL_SECS`, `SCHEMA_REGISTRY_URL`, `OTEL_EXPORTER_OTLP_*`, `STATIC_DIR`, `ALLOWED_ORIGINS`, `RUST_LOG`) are documented in `.env.example`, and edge routing/secret bindings (`ORIGIN_API_URL`, `ORIGIN_API_PREFIX`, `NEON_HTTP_URL`, `ORIGIN_SHARED_SECRET`) are documented in `edge/wrangler.toml`.

Design tradeoffs and invariants are recorded in `docs/adr/`:

- [ADR 0001: Checked `i64` Double-Entry Accounting and Length-Framed SHA-256 Merkle Chain](docs/adr/0001-checked-i64-and-sha256-merkle-chain.md)
- [ADR 0002: Transactional Outbox Relay and Neon-to-Kafka Tail Re-Hydrator](docs/adr/0002-transactional-outbox-and-tail-rehydrator.md)
- [ADR 0003: Pure-Rust `rskafka` + `rustls`, Bounded Buffers, and Karapace Schema Registry](docs/adr/0003-rskafka-bounded-buffers-and-karapace.md)
- [ADR 0004: Property-Based Invariant Testing (`proptest`) and Pure-HTTP Dual OpenTelemetry](docs/adr/0004-proptest-invariants-and-pure-http-otel.md)

## Known Limitations and Non-Goals

- **Not a bank core or general-ledger ERP:** VeriLedger demonstrates verifiable double-entry auditability and e-invoice validation; it does not manage customer accounts, interest accrual, FX settlement, or statutory financial reporting.
- **No live payment processing or custody:** No external payment rails, card networks, bank transfers, or custodial key management are integrated.
- **Single-region sandbox architecture:** Sequence allocation serializes on a single-row `ledger_state` lock in PostgreSQL and publishes to Kafka partition `0`. Multi-region active-active replication, Byzantine fault tolerance, and multi-party cryptographic signing are out of scope.
- **Synthetic zero-PII fixtures only:** All built-in invoice and journal payloads are synthetic test data; do not submit real taxpayer, invoice, or personal records to public sandbox deployments.

## License

Licensed under the [Apache License, Version 2.0](LICENSE).
