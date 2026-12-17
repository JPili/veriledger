# ADR 0004: Property-Based Invariant Testing (`proptest`) and Pure-HTTP Dual OpenTelemetry

- **Status:** Accepted
- **Date:** 2026-12-17

## Context

Two operational risks arise when verifying financial ledger integrity and observability in lightweight sandboxes:

1. **Example-based test blind spots:** Hand-authored unit tests rarely explore combinations of near-`i64::MAX` summations, arbitrary nested JSON metadata key orderings, or bit-level mutations across multi-entry hash chains.
2. **Heavy OTel collector dependencies:** Full gRPC/protobuf OpenTelemetry SDK exporter pipelines increase binary size, build complexity, and runtime memory usage, while evaluators in zero-login local or cloud sandboxes often have no external Grafana/Tempo collector attached.

## Decision

### 1. `proptest` Invariant Suite (`>= 10,000` Cases per Property)

`tests/proptest_ledger.rs` configures `ProptestConfig::with_cases(10_000)` across four randomized invariant suites:

1. **`prop_i64_overflow_rejected`:** Generates pairs near `i64::MAX` where `a.checked_add(b)` overflows and proves both `validate_lines` and `fold_balances` reject them with `LedgerError::IntegerOverflow`.
2. **`prop_zero_sum_conservation_and_imbalance_rejection`:** Generates multi-line balanced entries across `EUR`, `USD`, `JPY`, and `GBP`, verifying `debit_cents == credit_cents > 0`, rejecting arbitrary positive `delta` perturbations with `LedgerError::UnbalancedEntry`, and rejecting zero amounts with `NON_POSITIVE_AMOUNT`.
3. **`prop_single_bit_mutation_pinpoints_exact_seq`:** Appends chains of length `1..=8` containing nested Unicode metadata, mutates one safe bit in `canonical_json`, `timestamp_utc`, or `entry_hash` at a randomized index, and asserts `verify_entries` returns `valid == false` with `corrupted_seq == Some(expected_seq)`.
4. **`prop_idempotency_and_out_of_order_replay`:** Proves retries with reordered `metadata` JSON keys produce identical `canonical_json` and `entry_hash` (`idempotent_replay == true`), conflicting payloads on an existing `idempotency_key` return `LedgerError::IdempotencyConflict`, and `replay_by_seq` reproduces exact cumulative point-in-time currency totals.

### 2. Pure-HTTP Dual OpenTelemetry with Header Redaction and 5,000-Row Ring Buffer

- **W3C `traceparent` propagation (`src/telemetry/traceparent.rs`, `src/rest/mod.rs`, `src/grpc/mod.rs`):** Extracts or generates `00-<32hex_trace_id>-<16hex_span_id>-<2hex_flags>`, propagates it via HTTP headers, `tonic` gRPC metadata, and Kafka outbox headers (`traceparent`), and links internal ledger/validator/rehydrator spans to the active `trace_id`.
- **Pre-export header redaction:** `redact_header_value` and `redact_attributes` replace case-insensitive `authorization`, `cookie`, `set-cookie`, `x-api-key`, `x-origin-secret`, `proxy-authorization`, and `x-auth-token` values with `"[REDACTED]"` before spans enter the telemetry channel.
- **Dual-sink bounded dispatch (`src/telemetry/mod.rs`, `otlp_http.rs`, `ring_buffer.rs`):** `TelemetryHub` receives spans via a `512`-slot `mpsc` channel and flushes batches of `32` spans (or every `2s`) to:
  1. **Pure-HTTP OTLP/JSON export:** `OtlpHttpExporter` posts standard `ExportTraceServiceRequest` JSON payloads to `<OTEL_EXPORTER_OTLP_ENDPOINT>/v1/traces` via `reqwest` (`rustls-tls`) with optional `OTEL_EXPORTER_OTLP_HEADERS`, logging warnings on unreachable endpoints without blocking request handlers.
  2. **PostgreSQL / in-memory `5,000`-row ring buffer (`otel_spans`):** Persists compact span records (`seq_id`, `trace_id`, `span_id`, `parent_span_id`, `name`, `service_name`, `status_code`, `attributes`, `start_time_ns`, `duration_ns`, `created_at`) matching sibling `actguard`'s schema. In PostgreSQL, statement trigger `trg_otel_spans_ring_buffer` trims rows older than `OFFSET 5000 LIMIT 1`; in sandbox mode, `SpanRingBuffer` enforces `OTEL_RING_CAPACITY = 5_000` via `VecDeque`.

## Consequences

- **Positive:** Validates core financial and cryptographic invariants across `40,000+` randomized cases per `cargo test` run, protects sensitive HTTP headers before storage or export, and provides a live W3C Trace Waterfall in `/api/v1/traces` and `/api/snapshot` with zero external collector requirement.
- **Tradeoff:** Using `try_send` on the `512`-capacity span channel means extreme sustained telemetry bursts may drop observability spans rather than stalling ledger commits; this prioritizes financial write availability over telemetry completeness.
