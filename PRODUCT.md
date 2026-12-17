# Product Specification: VeriLedger

## Architecture Stack

- **Backend:** Single static musl Rust binary (`axum` REST on `:8081`, `tonic` HTTP/2 gRPC on `:50051`, `sqlx` PostgreSQL 16 with `max_connections=4`, pure-Rust `rskafka` + `rustls` outbox relay & tail re-hydrator, pure-HTTP OTLP/JSON dual OpenTelemetry).
- **Edge Layer:** Cloudflare Worker with Static Assets serving `web/out`, direct HTTPS Neon Postgres reads on `/api/snapshot` (`15s` TTL / `60s` SWR, zero origin wakes), `<= 2500ms` bounded Render origin proxying with `202 warming_up` handshakes, `GlobalGateDO` daily UTC write quota, per-IP rate limiting, same-origin + `415` + `<= 16 KB` write guards, and optional `ORIGIN_API_PREFIX` + `X-Origin-Secret` routing.
- **Explorer UI:** Next.js static export (`output: 'export'`) in `web/` with zero external runtime font/CDN dependencies.

## Target Users

- **Backend and systems engineers / compliance architects:** Evaluating tamper-evident append-only Merkle audit ledgers, deterministic point-in-time replay, and Peppol BIS 3.0 / EU ViDA / JP-PINT e-invoice validation in under two minutes with zero login.
- **Service integration consumer:** Sibling service `actguard` connecting over native HTTP/2 gRPC (`127.0.0.1:50051`, `veriledger.v1.VeriLedgerService`) for deterministic double-entry audit persistence and integrity verification.

## Purpose & Positioning

VeriLedger provides an open-source, verifiable double-entry audit ledger and e-invoicing compliance sandbox. Evaluators can inspect cryptographic hash-chain integrity, trigger and pinpoint single-bit tampering, replay ledger state by sequence or Kafka offset, validate UBL 2.1 Peppol BIS 3.0 / EU ViDA / JP-PINT invoices, and audit live W3C Trace Context waterfalls in one browser session.

Unlike mutable database audit logs or floating-point accounting demos, VeriLedger enforces checked `i64` integer-cent double-entry conservation at both Rust domain and PostgreSQL trigger layers, links every entry with a length-framed `SHA256(prev_hash || seq || canonical_json || timestamp_utc)` chain, and persists transactional outbox events with idempotent tail re-hydration.

## Core Capabilities & Constraints

- **Core capabilities:**
  - Append-only SHA-256 hash-chained Merkle audit ledger with 1-bit tamper simulation and exact-`seq` mismatch pinpointing.
  - Checked `i64` integer-cent double-entry accounting (`sum(debits) == sum(credits)`, overflow rejection in Rust and PostgreSQL `DEFERRABLE` triggers).
  - Deterministic point-in-time replay by ledger `seq` or Kafka `offset`.
  - Zero-login UBL 2.1 Peppol BIS 3.0, EU ViDA, and JP-PINT XML/JSON structural, tax-rate, currency-precision, and integer-cent reconciliation validator with six built-in zero-PII synthetic fixtures.
  - Pure-HTTP dual OpenTelemetry (`traceparent` propagation, OTLP/HTTP export with sensitive header redaction, and `5,000`-row `otel_spans` ring buffer).
- **Hard constraints:**
  - Strictly synthetic zero-PII sandbox fixtures; no real customer, taxpayer, or personal records.
  - Bounded-memory container footprint (`Tokio worker_threads=2`, `sqlx max_connections=4`, `<= 45 MB` peak RSS) suitable for standalone Kubernetes or consolidated `512 MB` single-container deployments.
- **Explicit Non-Goals:**
  - Not a bank core or general-ledger ERP system of record.
  - No live payment processing, settlement rails, or real-money custody.
  - Single-region sandbox deployment (not multi-region active-active consensus).

## Engineering Principles

1. **Verifiability over trust:** Every ledger invariant, tamper proof, e-invoice diagnostic, and trace span is inspectable directly from deterministic inputs and outputs.
2. **Zero-friction sandbox safety:** Zero-login evaluation with synthetic zero-PII fixtures and explicit non-goals.
3. **Graceful cold-start honesty:** Direct Neon edge-cached snapshots serve initial loads in `<200ms` without waking sleeping compute; interactive actions surface `202 warming_up` progress with automatic retry and never hang silently.
4. **Operational parity across dual rails:** gRPC (`:50051`) for `actguard` and REST (`:8081`) for the Explorer UI share identical domain validation, idempotency, and W3C trace propagation.
5. **Accessibility:** WCAG 2.1 AA contrast (`>= 4.5:1` text, `>= 3:1` UI components), responsive `1440px` desktop and `390px` mobile layouts with zero horizontal overflow, and full keyboard navigation.
