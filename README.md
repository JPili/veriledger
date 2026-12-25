# VeriLedger

[![CI](https://github.com/JPili/veriledger/actions/workflows/ci.yml/badge.svg)](https://github.com/JPili/veriledger/actions/workflows/ci.yml)
[![Release](https://github.com/JPili/veriledger/actions/workflows/release.yml/badge.svg)](https://github.com/JPili/veriledger/actions/workflows/release.yml)
[![License: Apache-2.0](https://img.shields.io/badge/License-Apache_2.0-blue.svg)](LICENSE)

Tamper-evident SHA-256 hash-chained Merkle audit ledger with checked `i64` integer-cent double-entry accounting, multi-standard e-invoice and ISO 20022/USDC 3-way reconciliation (`Peppol BIS 3.0`, `EU ViDA`, `JP-PINT`, `EHF 3.0`, `ISO 20022 pacs.008`, `Swiss QR-bill`), Kani CBMC formal proofs, a standalone `veriledger-validate` CLI binary, a `< 350 KB` gzipped WebAssembly browser verifier, transactional Kafka outbox with tail re-hydration, pure-HTTP dual OpenTelemetry, and a static Next.js Explorer UI.

**Live Sandbox (zero-login):** https://veriledger-edge.basespan.workers.dev (Cloudflare Workers static edge + L1/L2 `GlobalGateDO` cache + direct HTTPS Neon Postgres snapshot reads + `*/15` Base-Sepolia USDC Cron -> Rust backend -> Neon PostgreSQL + managed serverless Apache Kafka (`ntail.io`, with outbox-buffered graceful degradation) + OTLP; automatically handles cold-start `202 warming_up` hydration and serves `HTTP 200` Tier-2 edge fallback on billing/quota pause).

![VeriLedger CLI and Merkle Audit Demo](docs/assets/veriledger-demo.gif)

## Distributed Engineering Suite

VeriLedger operates as the cryptographic audit ledger and e-invoicing compliance tier of a four-repository distributed systems suite:

| Repository | Role | Runtime & Key Interfaces | Live Console |
| :--- | :--- | :--- | :--- |
| [`JPili/actguard`](https://github.com/JPili/actguard) | Bounded-autonomy execution firewall and consolidated `suite-core` supervisor | Go 1.27 · REST/gRPC · `wazero` WASI · Temporal Replayer | [actguard-console.basespan.workers.dev](https://actguard-console.basespan.workers.dev) |
| **[`JPili/veriledger`](https://github.com/JPili/veriledger)** | SHA-256 Merkle ledger, `veriledger-validate` CLI, Kani/WASM verifier, ISO 20022 + USDC tie-out | Rust workspace (musl + `wasm-bindgen`) · `:8081` / `:50051` · USDC Cron | [veriledger-edge.basespan.workers.dev](https://veriledger-edge.basespan.workers.dev) |
| [`JPili/actguard-infra-chaos`](https://github.com/JPili/actguard-infra-chaos) | Chaos evaluation bench, `chDB` / ClickHouse OTel analytics, RLVR grader, OpenTofu | Python 3.12 FastAPI · `chDB` · Hypothesis RLVR · Kubernetes | [actguard-infra-chaos-edge.basespan.workers.dev](https://actguard-infra-chaos-edge.basespan.workers.dev) |
| [`JPili/turnbench-rtc`](https://github.com/JPili/turnbench-rtc) | WebRTC loopback, `AudioWorklet` barge-in probe, bounded queue lab, LiveKit SFU | Next.js 15 · TypeScript 5.7 · WebRTC · LiveKit · Workers | [turnbench-rtc.basespan.workers.dev](https://turnbench-rtc.basespan.workers.dev) |

## Architecture

```text
Browser / Client (Static Explorer UI: web/out + veriledger_core_bg.wasm)
   |  CSP: script-src 'self' 'unsafe-inline' 'wasm-unsafe-eval'
   |  GET /api/snapshot & /api/v1/chain/usdc-stream -> L1 RAM (15s/60s) + L2 GlobalGateDO SQLite
   |    |- Primary: direct HTTPS Neon Postgres read (pre-checked against FALLBACK_KV & 11.5h/d awake cap)
   |    |- Cron (*/15): Base-Sepolia USDC Transfer ring (<=150 finalized blks, 4 keyless RPCs) -> DO SQLite
   |    +- Fallback: 2500ms-bounded origin fetch -> 202 warming_up or Tier-2 HTTP 200 edge fallback
   v
Cloudflare Worker Edge (veriledger-edge)
   |-- GlobalGateDO: 300/UTC-day write quota + 11.5h/d Neon awake cap + 402/403/404 fail-fast
   |-- Rate limits: SANDBOX_WRITE_LIMITER (6/60s/IP mutations) vs RL_READ_IP (60/60s/IP reads)
   |-- Mutating guards: Sec-Fetch-Site / same-origin + 415 JSON-only + <=16 KB cap
   +- Optional ORIGIN_API_PREFIX (/veriledger) + X-Origin-Secret forwarding
   v
VeriLedger Static Binary (/veriledger, Rust musl, Tokio worker_threads=2, sqlx idle_timeout=30s)
   |  VERILEDGER_IDLE_POLLING=false (zero background 500ms/60s SQL polling while idle)
   |
   +-- axum REST/JSON (:8081) + tonic HTTP/2 gRPC (:50051)
   |
   +-- crates/veriledger-core (pure domain, shared by server + veriledger-validate + veriledger-wasm)
   |      |-- Checked i64 double-entry accounting (4 Kani CBMC harnesses, 3 CI mutation kills)
   |      |-- Length-framed SHA-256 Merkle chain (prev_hash || seq || canonical_json || timestamp_utc)
   |      |-- Peppol BIS 3.0 / EU ViDA / JP-PINT / EHF 3.0 / ISO 20022 pacs.008 / Swiss QR-bill validator
   |      +-- USDC ERC-20 Transfer ABI decoder (alloy-sol-types) + 3-way tie-out reconciliation
   |
   +-- OutboxRelay (strictly event-driven via Notify) + Startup Tail-50 Re-Hydrator
   |      |-- PostgreSQL 16 (ledger_state, audit_entries, audit_lines, veriledger_outbox_events)
   |      +-- ResilientKafkaBroker (rskafka + rustls) -> Kafka / Redpanda (5-byte Karapace framing)
   |
   +-- TelemetryHub (W3C traceparent, header redaction, 512-slot bounded channel, zero empty-batch SQL)
          |-- Pure-HTTP OTLP/JSON -> OTEL_EXPORTER_OTLP_ENDPOINT/v1/traces
          +-- 5,000-row otel_spans ring buffer (PostgreSQL trigger / in-memory VecDeque)
```

## Standalone CLI (`veriledger-validate`)

`veriledger-validate` runs offline atop `crates/veriledger-core` with zero Postgres, Tokio, or network calls. It validates `Peppol BIS 3.0`, `EU ViDA`, `JP-PINT`, `EHF 3.0`, `ISO 20022 pacs.008`, and `Swiss QR-bill` files or stdin streams with deterministic exit codes (`0` valid, `1` parsed and invalid, `2` CLI or malformed input error).

```bash
cargo run -p veriledger-core --bin veriledger-validate -- --format text fixtures/invoices/peppol_bis3_valid.xml
cargo run -p veriledger-core --bin veriledger-validate -- --format json fixtures/invoices/iso20022_pacs008_valid.xml
cargo run -p veriledger-core --bin veriledger-validate -- --format json fixtures/invoices/swiss_qr_bill_invalid_qrr.txt
cat fixtures/invoices/eu_vida_valid.json | cargo run -p veriledger-core --bin veriledger-validate -- --format json -
```

Static `x86_64-unknown-linux-musl` and `aarch64-unknown-linux-musl` binaries plus `veriledger_core_bg.wasm` and `sha256sums.txt` are built in [`.github/workflows/release.yml`](.github/workflows/release.yml) for tagged releases.

## Cargo Workspace & Browser WASM

The repository is structured as a three-member Cargo workspace (`Cargo.toml`):

- `crates/veriledger-core`: Pure-Rust domain, `veriledger-validate` CLI binary, and validator crate with `DomainError` decoupled from `axum` and `tonic`. Houses checked `i64` accounting, canonicalization, length-framed SHA-256 Merkle verification, Kani CBMC harnesses, e-invoice/ISO 20022/Swiss QR-bill parsers, and `alloy-primitives` / `alloy-sol-types` USDC `Transfer` reconciliation.

- `crates/veriledger-wasm`: `wasm-bindgen` bindings exporting `verify_merkle_chain_json`, `validate_invoice_json`, `reconcile_iso20022_usdc_json`, and `compute_entry_hash_wasm` (`opt-level = "z"`, thin LTO). CI builds and optimizes `veriledger_core_bg.wasm` with `wasm-pack` + `wasm-opt -Oz`, asserting `< 358,400` bytes (`< 350 KB`) gzipped, and copies it into `web/public/wasm/`.

- `.` (root `veriledger` crate): Maps `DomainError` to `LedgerError` (`axum`/`tonic`), implements PostgreSQL 16 storage, `ResilientKafkaBroker`, event-driven `OutboxRelay`, and `TelemetryHub`.

## Quickstart

### 1. Single-Command Container Stack (`docker compose up`)

Start PostgreSQL 16, Redpanda (with Schema Registry on `:18081`), and VeriLedger (REST API + static Explorer UI on `:8081`, gRPC on `:50051`):

```bash
cp .env.example .env
docker compose up --build
```

The `Dockerfile` builds a static `x86_64-unknown-linux-musl` binary onto `gcr.io/distroless/static:nonroot` at `/veriledger` (`< 25 MB` runtime image), copying `crates/` alongside root sources so workspace crates resolve cleanly for standalone and multi-service deployments.

Open `http://127.0.0.1:8081` in a browser for the zero-login Explorer UI, or query the REST API directly:

```bash
curl -s http://127.0.0.1:8081/healthz
curl -s http://127.0.0.1:8081/api/v1/verify
```

### 2. Zero-Dependency Local Sandbox

When `DATABASE_URL` (`VERILEDGER_DATABASE_URL`) and `KAFKA_BROKERS` are unset, VeriLedger starts in deterministic in-memory mode (`InMemoryStore` capped at `10,000` entries and `MockKafkaBroker` capped at `10,000` records, with `VERILEDGER_IDLE_POLLING=false` by default):

```bash
cargo run
```

To build and test the static Explorer UI (`web/`) and Cloudflare Worker (`edge/`) locally:

```bash
cd web && npm run typecheck && npm test && npm run build
cd ../edge && npm run typecheck && npm test
```

## Verification and Formal Proofs

Run formatting, strict lints, workspace unit tests, `proptest` (`10,000` randomized cases per invariant), and CLI/API/gRPC tests:

```bash
cargo fmt --check
CARGO_BUILD_JOBS=2 cargo clippy --workspace --all-targets -- -D warnings
CARGO_BUILD_JOBS=2 cargo test --workspace --all-targets
```

Formal verification and mutation testing in CI (`.github/workflows/ci.yml`):

- **Kani CBMC Harnesses & Mutation Kills (`./scripts/verify_kani_mutations.sh`):** Verifies 4 harnesses (`proof_validate_lines_conservation_and_overflow`, `proof_fold_balances_conservation`, `proof_preimage_framing_injective`, `proof_merkle_chain_tamper_detection`) and confirms 3 injected mutations (conservation drop in `accounting.rs`, hash check skip in `merkle.rs`, length-framing drop in `merkle.rs`) fail Kani.

- **WASM Build & Size Gate:** `wasm-pack build crates/veriledger-wasm --target web --release` + `wasm-opt -Oz`, asserting gzipped `.wasm` size `< 358,400` bytes.

- **Live PostgreSQL & Redpanda Integration:** `cargo test --all-targets -- --ignored` runs `live_postgres_triggers_and_redpanda_rehydrator`.

- **Criterion & Ephemeral Cloud Silicon Benchmarks:** `make bench` records local `InMemoryStore` benchmark results in [`docs/benchmarks/BENCHMARK_REPORT.md`](docs/benchmarks/BENCHMARK_REPORT.md). Signed ephemeral 3-node GCP On-Demand benchmark artifacts (`c3-standard-4` Sapphire Rapids with `gve` GVNIC + `e2-standard-4` `k6` load generator, `sha256sum -c sha256sums.txt`) live in [`docs/benchmarks/signed/`](docs/benchmarks/signed/sha256sums.txt).

Measured throughput on `c3-standard-4` (`x86_64-unknown-linux-musl`):

- **Static musl core:** `797,873 ops/s` Merkle SHA-256 append (`1.25 us/op`), `1,494,458 entries/s` (`669.14 us` / 1,000-entry chain) Merkle verification, `85,735 ops/s` ISO 20022 `pacs.008` validation, `479,818 ops/s` Swiss QR-bill (`SPC 0200`) validation, and `48,397 ops/s` USDC 3-way tie-out.

- **Criterion & VPC `k6` HTTP load (`e2-standard-4` -> `c3-standard-4`, 12 VUs, 12,816 requests):** `append_entry` `5.22 us`, `verify_chain_1000` `526.28 us`, `validate_peppol_xml` `19.25 us`, `validate_jp_pint_xml` `21.32 us`, and `637.10 RPS` HTTP load with `0%` errors (`p50 = 9.55 ms`, `p95 = 73.76 ms`).

## API and gRPC Summary

### REST & Edge Endpoints (`:8081` / `veriledger-edge`)

Read and edge-cached endpoints:

| Endpoint | Method | Purpose |
| :--- | :--- | :--- |
| `/healthz` | `GET` | Readiness probe (`200 ok` with `kafka_mode` or `202 warming_up`; exempt from `X-Origin-Secret`) |
| `/api/snapshot`, `/api/v1/snapshot` | `GET` | L1/L2 edge-cacheable state snapshot (entries, balances, traces, fixtures) |
| `/api/v1/chain/usdc-stream` | `GET` | Finalized Base-Sepolia USDC `Transfer` stream from `GlobalGateDO` (`FINALIZED` / `REORG_DETECTED`) |
| `/api/v1/verify` | `GET` | Genesis-to-head Merkle verification returning exact `corrupted_seq` on mismatch |
| `/api/v1/replay` | `GET` | Point-in-time balance fold by `?from_seq=&to_seq=` or `?from_offset=&to_offset=` |
| `/api/v1/validate/fixtures` | `GET` | Lists built-in zero-PII synthetic e-invoice and ISO 20022/Swiss QR-bill fixtures |
| `/api/v1/traces` | `GET` | Reads recent W3C spans from the `5,000`-row `otel_spans` ring buffer |

Write and validation endpoints:

| Endpoint | Method | Purpose |
| :--- | :--- | :--- |
| `/api/v1/entries` | `GET`, `POST` | Descending entry pagination (`limit`, `before_seq`) and idempotent append |
| `/api/v1/simulate-tamper` | `POST` | Flips one safe ASCII bit in stored `canonical_json` without emitting outbox events |
| `/api/v1/simulate-tamper/reset` | `POST` | Restores exact pre-tamper bytes from `tamper_backups` and re-verifies |
| `/api/v1/validate` | `POST` | Validates UBL 2.1 XML/JSON, EHF 3.0, ISO 20022 `pacs.008`, or Swiss QR-bill payloads |

### gRPC Services (`:50051`)

Both services share a single `tonic` HTTP/2 server on `GRPC_ADDR`:

- **`veriledger.v1.VeriLedgerService`** (`proto/veriledger/v1/veriledger.proto`): `RecordJournalEntry`, `VerifyIntegrity` (contract for sibling `actguard`).

- **`veriledger.v1.LedgerService`** (`proto/veriledger/v1/ledger.proto`): `AppendEntry`, `GetEntry`, `ListEntries`, `VerifyChain`, `Replay`, `ValidateInvoice`, `GetSnapshot`, `Health`.

## E-Invoice Compliance, ISO 20022 & USDC 3-Way Tie-Out

Built-in pure-Rust parsers (`quick-xml`, `serde_json`, `alloy-primitives`, `alloy-sol-types`, and fixed-point decimal math with zero `f64` usage) validate synthetic documents and perform deterministic 3-way tie-out (`Document <-> USDC ERC-20 Transfer <-> VeriLedger double-entry`):

- **Peppol BIS 3.0 & EHF 3.0 (`ehf_3_0`):** Supplier/customer `EndpointID` and EAS `schemeID`, Norwegian/Nordic `ehf_3_0` organization identifier validation (`fixtures/invoices/ehf_3_0_valid.xml`, `ehf_3_0_invalid_org.xml`), ISO 4217 precision, line math, and payable totals.

- **EU ViDA:** Peppol base rules plus seller/buyer EU VAT ID format (`^[A-Z]{2}[A-Za-z0-9]{2,12}$`), `PaymentMeansCode`, VAT category (`S`, `AE`, `K`, `E`, `Z`), and mandatory `TaxExemptionReasonCode` on non-standard categories.

- **JP-PINT:** `JPY` zero-decimal currency enforcement, Qualified Invoice Issuer registration ID (`^T[0-9]{13}$`), and `10%` / `8%` consumption tax rate checks.

- **ISO 20022 `pacs.008` & Swiss QR-bill (`SPC\n0200`):** Validates `pacs.008.001.*` credit-transfer XML payloads and Swiss QR-bill structured payloads (QR-IBAN / IBAN, QRR/SCOR references, `CHF`/`EUR` amounts) and reconciles against decoded Base-Sepolia USDC `Transfer(address,address,uint256)` logs.

## Pricing & Hosted Validation API

VeriLedger core (`veriledger`, `veriledger-validate`, and `veriledger-wasm`) is open source under Apache-2.0. Managed API access and partner integration packages are available for teams running high-volume e-invoice compliance and ledger tie-out pipelines:

| Tier | Price | Scope & Deliverables | Intake |
| :--- | :--- | :--- | :--- |
| **OSS Self-Hosted** | `$0` (Apache-2.0) | Full Rust binary, `veriledger-validate` CLI, browser WASM verifier, Docker Compose stack, Kani harnesses | [GitHub Releases](https://github.com/JPili/veriledger/releases) |
| **Pro API** | `$49-$199/mo` | Hosted multi-standard validation + ISO 20022/USDC 3-way tie-out API keys, signed webhook receipts, `99.9%` SLA | [Request Pro API Access](https://github.com/JPili/veriledger/issues/new?title=VeriLedger+Pro+API+Access&labels=commercial) |
| **Partner / Pilot** | `$750-$3k/mo` | Dedicated single-tenant PostgreSQL/Kafka deployment, custom national profile rules (`EHF`/`Peppol`/`QR-bill`), ClickHouse audit sink, engineering SLA | [Open Partner Pilot Intake](https://github.com/JPili/veriledger/issues/new?title=VeriLedger+Partner+Pilot+Intake&labels=commercial) |

Use the repository intake links above to request Pro API provisioning or schedule a Partner compliance pilot with zero third-party account prerequisites.

## Architecture Decisions & Known Limitations

- [ADR 0001: Checked `i64` Double-Entry Accounting and Length-Framed SHA-256 Merkle Chain](docs/adr/0001-checked-i64-and-sha256-merkle-chain.md)

- [ADR 0002: Transactional Outbox Relay and Neon-to-Kafka Tail Re-Hydrator](docs/adr/0002-transactional-outbox-and-tail-rehydrator.md)

- [ADR 0003: Pure-Rust `rskafka` + `rustls`, Bounded Buffers, and Karapace Schema Registry](docs/adr/0003-rskafka-bounded-buffers-and-karapace.md)

- [ADR 0004: Property-Based Invariant Testing (`proptest`) and Pure-HTTP Dual OpenTelemetry](docs/adr/0004-proptest-invariants-and-pure-http-otel.md)

- [ADR 0005: Cargo Workspace, Browser WASM, ISO 20022/USDC 3-Way Tie-Out, Kani Proofs, Idle-Poll Kill, and Base-Sepolia USDC Stream](docs/adr/0005-cargo-workspace-wasm-iso20022-kani-and-u5-cron.md)

- [Known Limitations and Non-Goals](docs/KNOWN_LIMITATIONS.md)

## License

Licensed under the [Apache License, Version 2.0](LICENSE).
