# Known Limitations and Non-Goals

This document records explicit operational bounds, intentional non-goals, and verification boundaries in `VeriLedger`.

## 1. Not a Bank Core, Live Payment Rail, or Statutory ERP

- **No live payment processing or custody:** VeriLedger does not integrate card networks, live bank settlement rails, fiat clearinghouses, or custodial key management. All blockchain telemetry (`U5`) queries public **Base-Sepolia testnet** USDC `Transfer` logs (`0x036CbD53842c5426634e7929541eC2318f3dCF7e`) strictly read-only.
- **No live production customer records:** All built-in invoice, ISO 20022 `pacs.008`, Swiss QR-bill, and EHF 3.0 fixtures under `fixtures/invoices/` are synthetic zero-PII test payloads. Do not submit real taxpayer, customer, or personal financial data to public sandbox deployments.
- **Not a statutory accounting system:** VeriLedger demonstrates verifiable double-entry auditability, Merkle integrity, and schema/arithmetic validation; it does not perform FX settlement, interest accrual, tax filing, or statutory reporting.

## 2. Single-Writer Serialization & Single-Region Scope

- `PostgresStore::append_entry` acquires `SELECT head_seq, head_hash FROM ledger_state WHERE id = 1 FOR UPDATE`, and `RskafkaBroker` targets Kafka partition `0`. This serializes append throughput on a single PostgreSQL writer to guarantee gap-free sequences (`1, 2, 3, ...`) and fork-free linear Merkle chains.
- Multi-region active-active write replication, Byzantine fault tolerance, and multi-party HSM threshold signing are explicit non-goals.
- When `DATABASE_URL` / `VERILEDGER_DATABASE_URL` is unset, `InMemoryStore` and `MockKafkaBroker` store up to `10,000` entries in process RAM and reset on restart.

## 3. Event-Driven Outbox (`VERILEDGER_IDLE_POLLING=false`)

- `VERILEDGER_IDLE_POLLING` defaults to `false` so idle containers run zero periodic `500ms` outbox queries or `60s` rehydration heartbeats, allowing Neon PostgreSQL to suspend when inactive.
- **Tradeoff:** `OutboxRelay` wakes strictly on `AppState::append_entry` (`tokio::sync::Notify`) and runs `rehydrate_tail_if_empty_locked` once at startup (plus upon degraded-to-connected broker recovery). Operators running external direct SQL writers outside the `AppState` API must set `VERILEDGER_IDLE_POLLING=true` if they expect out-of-band `PENDING` outbox rows to be polled periodically.

## 4. Browser WASM Artifact & Kani CBMC Delegation to CI

- **WASM build delegation:** `crates/veriledger-wasm` compiles to `web/public/wasm/veriledger_core_bg.wasm` (`< 350 KB` gzipped) in GitHub Actions CI via `wasm-pack` and `wasm-opt -Oz`. When running the frontend locally without a built `.wasm` binary in `web/public/wasm/`, `web/src/lib/wasmVerifier.ts` transparently runs `ts-webcrypto-fallback` and reports the active verifier engine honestly in the Formal & WASM panel.
- **Kani bounded verification:** `crates/veriledger-core/src/domain/kani_proofs.rs` and `scripts/verify_kani_mutations.sh` run bounded CBMC proofs (`unwind(32)` to `unwind(160)`) in GitHub Actions CI (`cargo kani -p veriledger-core`). Bounded model checking proves invariants up to the configured vector and byte-length bounds; arbitrary-length inputs remain covered by `proptest` (`10,000` cases per invariant) and runtime checks.

## 5. `U5` Base-Sepolia Cron & 3-Tier Edge Fallback Bounds

- **`U5` finalized window:** The `*/15 * * * *` Cloudflare Worker Cron (`edge/src/usdc-cron.ts`) polls a `<= 150`-block finalized window `[latest - 162, latest - 12]` across a 4-endpoint keyless RPC ring (`base-sepolia-rpc.publicnode.com`, `sepolia.base.org`, `base-sepolia.gateway.tenderly.co`, `base-sepolia.api.onfinality.io/public`; `drpc.org` excluded) and retains `<= 50` transfers in `GlobalGateDO` SQLite. If all 4 RPCs fail or rate-limit, `/api/v1/chain/usdc-stream` serves the last persisted ring seeded with verified historical Base-Sepolia testnet transaction hashes linkable on `sepolia.basescan.org`.
- **Edge cache, daily caps & Tier-2 fallback:** `edge/` uses L1 isolate RAM (`15s` fresh, `60s` SWR) + L2 `GlobalGateDO` SQLite (`snapshot_cache`) instead of `caches.default`, enforces `300` writes/UTC-day (`DAILY_WRITE_QUOTA`) and an `11.5h/UTC-day` (`41,400,000 ms`) Neon awake-time cap before Neon reads, limits browser writes to `6/60s/IP` (`SANDBOX_WRITE_LIMITER`) and reads to `60/60s/IP` (`RL_READ_IP`), and degrades cleanly to `HTTP 200` Tier-2 fixture fallback (`X-Demo-Runtime: edge-fallback`) on `FORCE_EDGE_FALLBACK=true`, quota caps, or `402`/`403`/`404` origin responses. Tier-2 fallback responses do not persist to PostgreSQL.

## 6. Benchmark Provenance

- `docs/benchmarks/BENCHMARK_REPORT.md` reports local `criterion` microbenchmarks and local 8-worker HTTP keep-alive load tests against `InMemoryStore` + `MockKafkaBroker`.
- `docs/benchmarks/signed/` stores SHA-256-verified (`sha256sums.txt`) artifacts from an ephemeral 3-node GCP `U4` run (`c3-standard-4` Sapphire Rapids with `gve` GVNIC + `e2-standard-4` `k6` load generator; `0` lingering VMs/disks after teardown). Both Criterion/musl throughput (`797,873 ops/s` Merkle append, `85,735 ops/s` ISO 20022 `pacs.008`, `479,818 ops/s` Swiss QR-bill, `48,397 ops/s` USDC 3-way tie-out) and VPC `k6` HTTP load (`637.10 RPS`, `0%` errors across `12,816` requests) measure the static musl binary with `InMemoryStore` + `MockKafkaBroker`, not remote Neon PostgreSQL network round-trips or GPU workloads (out of scope for this service).
