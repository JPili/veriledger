# ADR 0005: Cargo Workspace, Browser WASM, ISO 20022/USDC 3-Way Tie-Out, Kani Proofs, Idle-Poll Kill, and `U5` Cron

- **Status:** Accepted
- **Date:** 2026-12-23
- **Scope:** `Cargo.toml`, `crates/veriledger-core`, `crates/veriledger-wasm`, `src/config.rs`, `src/kafka/`, `scripts/verify_kani_mutations.sh`, `edge/`, `web/`

## Context

Expanding VeriLedger into a browser-verifiable financial audit and cross-rail compliance workbench while hosting behind a `$0/mo` edge gateway required solving five architectural constraints simultaneously:

1. **Code reuse across server and browser WASM without `axum`/`tonic`/`sqlx` bloat:** Compiling the root binary crate to `wasm32-unknown-unknown` fails on Tokio, `sqlx`, `tonic`, and `rskafka` OS dependencies and blows past browser download budgets.
2. **Continuous idle database polling:** A `500ms` outbox ticker and `60s` rehydration heartbeat prevented Neon PostgreSQL from auto-suspending when the backend container stayed warm.
3. **Formal proof of accounting conservation and framing injectivity:** Property-based tests (`proptest`) sample randomized inputs, whereas bounded CBMC proofs exhaustively check small-domain edge cases and catch subtle mutations.
4. **European/Swiss & cross-border stablecoin compliance:** E-invoicing workflows increasingly pair ISO 20022 `pacs.008`, Swiss QR-bill (`SPC\n0200`), and Nordic EHF 3.0 invoices with on-chain USDC settlement.
5. **Zero-cost testnet chain observability & edge resilience:** Live Base-Sepolia USDC telemetry needed zero Neon wakes and zero GCP cost, while `veriledger-edge` needed L1/L2 caching (`caches.default` no-op on `*.workers.dev`), `300/UTC-day` and `11.5h/d` Neon awake caps, `402`/`403`/`404` fail-fast, and `6/60s` write vs `60/60s` read partitioning.

## Decision

1. **Three-Member Cargo Workspace (`Cargo.toml`):**
   - `crates/veriledger-core` isolates pure domain logic (`accounting`, `canonical`, `merkle`, `kani_proofs`) and validators (`Peppol BIS 3.0`, `EU ViDA`, `JP-PINT`, `EHF 3.0`, `ISO 20022 pacs.008`, `Swiss QR-bill`, plus `alloy-primitives`/`alloy-sol-types` with `default-features = false` for USDC `Transfer(address,address,uint256)` 3-way tie-out) behind `DomainError`.
   - `crates/veriledger-wasm` wraps `veriledger-core` via `wasm-bindgen` (`opt-level = "z"`, thin LTO), targeting `< 350 KB` (`< 358,400` bytes) gzipped via `wasm-pack` + `wasm-opt -Oz` in CI, paired with `'wasm-unsafe-eval'` in `web/public/_headers` and `edge/src/index.ts`.
   - The root `veriledger` crate preserves REST (`axum`), gRPC (`tonic`), PostgreSQL (`sqlx`), Kafka (`rskafka`), and OTLP (`reqwest`) wiring and maps `DomainError` to `LedgerError`.

2. **Event-Driven Outbox & Startup-Only Rehydration (`VERILEDGER_IDLE_POLLING=false`):**
   - When `VERILEDGER_IDLE_POLLING` is `false` (default), `OutboxRelay::spawn` omits the `500ms` ticker arm and wakes strictly via `tokio::sync::Notify` on `AppState::append_entry` (plus shutdown), `src/main.rs` runs startup `rehydrate_tail_if_empty_locked` once without spawning the `60s` heartbeat, and `TelemetryHub` suppresses empty-batch `record_spans` calls.

3. **Kani CBMC Harnesses & CI Mutation Gate (`scripts/verify_kani_mutations.sh`):**
   - Four harnesses in `crates/veriledger-core/src/domain/kani_proofs.rs` verify debit/credit conservation, `i64` overflow rejection, length-framed preimage injectivity, and `ChainVerifier::step` tamper detection, and CI asserts 3 intentional code mutations are killed by `cargo kani`.

4. **`U5` Base-Sepolia 15-Minute Cron & Edge Hardening (`edge/`):**
   - `edge/wrangler.toml` enables `*/15 * * * *` Cron polling Base-Sepolia USDC `Transfer` logs over a `<= 150`-block finalized window `[latest - 162, latest - 12]` across a 4-endpoint keyless RPC ring (`publicnode`, `sepolia.base.org`, `tenderly`, `onfinality`), storing `<= 50` rows in `GlobalGateDO` SQLite with `REORG_DETECTED` compensation on overlap block-hash mismatch and serving `GET /api/v1/chain/usdc-stream` from L1/L2 cache.
   - `GlobalGateDO` adds L1/L2 `snapshot_cache`, `DAILY_WRITE_QUOTA = "300"`, `11.5h/UTC-day` (`41,400,000 ms`) Neon awake tracking checked pre-Neon, `SANDBOX_WRITE_LIMITER` (`6/60s`) vs `RL_READ_IP` (`60/60s`), `probeOriginUntilAwake` `402`/`403`/`404` fail-fast with structured app-`403` JSON disambiguation, and `FALLBACK_KV` Tier-2 `HTTP 200` degradation.

## Consequences

- **Positive:** Domain logic compiles cleanly to both static `musl` server binaries and `< 350 KB` gzipped browser WASM, idle server instances generate zero Neon SQL traffic, Kani catches algebraic and framing regressions in CI, and Base-Sepolia USDC telemetry runs at `$0.00` DB/compute cost.
- **Negative:** Browser WASM binary optimization and `cargo kani` verification rely on CI toolchains rather than local builds when `wasm-pack` / `cargo-kani` are absent locally, and `veriledger-edge` falls back to `ts-webcrypto-fallback` + seeded historical Base-Sepolia tx hashes when `.wasm` or live RPCs are unavailable.
