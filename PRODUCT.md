# Product

<!-- impeccable:product-schema 1 -->

## Platform

web

## Stack

Next.js static export (output: 'export') in web/ targeted for Cloudflare Workers with Static Assets (paired with the Rust axum/tonic container on Render Free)

## Users

- **Primary users:** Backend and systems engineers, distributed-systems maintainers, and fintech/compliance architects evaluating tamper-evident append-only Merkle audit ledgers, deterministic point-in-time replay, and Peppol BIS 3.0 / EU ViDA / JP-PINT e-invoice validation in under two minutes with zero login.
- **Service integration consumer:** Sibling service `actguard` connecting over native HTTP/2 gRPC (`127.0.0.1:50051`, `veriledger.v1`) for deterministic audit-entry persistence and verification.
- **Out of scope:** Strictly not a hiring portfolio, personal showcase, or freelance marketing site.

## Product Purpose

VeriLedger exists to provide an open-source, verifiable double-entry audit ledger and e-invoicing compliance sandbox that lets engineers and compliance architects inspect cryptographic hash-chain integrity, trigger and pinpoint single-bit tampering, replay ledger state by sequence or Kafka offset, validate UBL 2.1 Peppol BIS 3.0 / EU ViDA / JP-PINT invoices, and inspect live W3C Trace Context waterfalls in one browser session.

Success means an evaluator can verify double-entry zero-sum conservation, SHA-256 Merkle linkage, and tax/currency compliance diagnostics from cold start in `<2m` without creating an account, provisioning cloud credentials, or risking real PII.

## Positioning

Unlike mutable database audit logs, floating-point accounting demos, or closed SaaS compliance portals, VeriLedger enforces checked `i64` integer-cent double-entry conservation at both Rust domain and PostgreSQL trigger layers, links every entry with a deterministic `SHA256(prev_hash || seq || canonical_json || timestamp_utc)` chain + outbox/tail re-hydration, and exposes live synthetic validation and pure-HTTP dual OpenTelemetry traces in a zero-login static Explorer UI.

## Operating Context

- **Evaluation workflow:** Browser-based Explorer UI served as static assets on Cloudflare Workers (`/`), hydrating read-only state via edge-cached `/api/snapshot` and handling Render Free container cold starts cleanly via `202 Accepted { status: "warming_up" }`.
- **Backend interfaces:** Native HTTP/2 gRPC (`tonic` on `:50051` via `proto/veriledger/v1/ledger.proto`) for `actguard` and programmatic clients; REST/JSON (`axum` on `:8081`) for the Explorer UI and HTTP clients; transactional outbox to Kafka/Redpanda (`rskafka` + Karapace Schema Registry) with Neon-to-Kafka tail re-hydration.
- **Local verification:** Single-command `docker compose up` (`postgres:16` + `Redpanda`) or offline/in-memory deterministic driver for reproducible unit, property-based (`proptest`), and benchmark verification.

## Capabilities and Constraints

- **Core capabilities:**
  - Append-only SHA-256 hash-chained Merkle audit ledger with 1-bit tamper simulation and exact-`seq` mismatch pinpointing.
  - Checked `i64` integer-cent double-entry accounting (`sum(debits) == sum(credits)`, overflow rejection in Rust and PostgreSQL triggers).
  - Deterministic point-in-time replay by ledger `seq` or Kafka `offset`.
  - Zero-login UBL 2.1 Peppol BIS 3.0, EU ViDA, and JP-PINT XML/JSON structural, tax-rate, currency-precision, and integer-cent reconciliation validator with representative synthetic fixtures.
  - Pure-HTTP dual OpenTelemetry (`traceparent` propagation, OTLP/HTTP export with header redaction, and `5,000`-row Postgres `otel_spans` ring buffer for live waterfall inspection).
- **Hard constraints:**
  - Zero-PII synthetic-only sandbox fixtures; no real customer, taxpayer, or personal records.
  - Zero resume, bio, or freelance/portfolio framing anywhere in UI, copy, or documentation.
  - Bounded-memory single-container footprint (`~18 MB` idle / `<= 45 MB` peak RSS) and `$0/mo` edge + Render Free + Neon Free + Aiven Free deployment compatibility.
- **Explicit Non-Goals:**
  - Not a bank core or general-ledger ERP system of record.
  - No live payment processing, settlement rails, or real-money custody.
  - Single-region sandbox deployment (not multi-region active-active consensus).

## Evidence on Hand

- Greenfield repository (`JPili/veriledger`) initialized on `main`; built-in representative synthetic UBL 2.1 Peppol BIS 3.0, EU ViDA, and JP-PINT fixtures and `veriledger.v1` Protobuf contract will be created in the workspace.
- No external customer testimonials, production traffic metrics, or live deployment benchmarks exist prior to implementation; future benchmark numbers must come strictly from reproducible `make bench` runs recorded in `docs/benchmarks/`.

## Product Principles

1. **Verifiability over trust:** Every ledger invariant, tamper proof, e-invoice diagnostic, and trace span must be inspectable directly from deterministic inputs and outputs rather than asserted in prose.
2. **Zero-friction sandbox safety:** Zero-login evaluation with strictly synthetic, zero-PII fixtures and explicit non-goals so evaluators never confuse the sandbox with a live payment processor or bank core.
3. **Graceful cold-start honesty:** Cold-start warming (`202 warming_up`) and edge-cached `/api/snapshot` states must be surfaced explicitly without broken charts or silent stalls.
4. **Operational parity across dual rails:** gRPC (`:50051`) for `actguard` and REST (`:8081`) for the Explorer UI share identical domain validation, idempotency, and W3C trace propagation.

## Accessibility & Inclusion

- Enforce WCAG 2.1 Level AA color contrast (`>= 4.5:1` normal text, `>= 3:1` large text and UI components) across all ledger tables, diagnostic banners, tamper diff highlights, and trace waterfalls.
- Support responsive desktop (`1440px`) and mobile (`390px`) viewports without clipped tables, overlapping controls, or horizontal scroll traps, plus full keyboard navigation for all interactive sandbox flows.
