# VeriLedger Benchmark Report

- **Generated (UTC):** `2026-12-17T01:26:47Z`
- **Git Commit:** `cd61352`
- **Toolchain:** `rustc 1.100.1 (20ddd0171 2026-11-25)` (`CARGO_INCREMENTAL=0`, release profile)
- **Host:** `Linux 7.0.0-44-generic (x86_64)` | `Intel(R) Core(TM) i5-4210U CPU @ 1.70GHz` (`4` logical CPUs, `11.57 GiB` RAM)
- **HTTP Load Runner:** Python 3.12 HTTP keep-alive concurrent load runner (k6 absent on host; equivalent 8-worker workload matching scripts/k6_load.js)

## 1. Criterion Microbenchmarks (`benches/ledger_bench.rs`)

| Benchmark | Measured Time `[low est high]` |
| :--- | :--- |
| `append_entry` | `25.702 µs 27.894 µs 30.606 µs` |
| `verify_chain_1000` | `7.1234 ms 7.5338 ms 7.9932 ms` |
| `validate_peppol_xml` | `64.740 µs 68.372 µs 72.748 µs` |
| `validate_jp_pint_xml` | `83.514 µs 90.779 µs 98.167 µs` |

## 2. Live HTTP Load & Memory Footprint (`veriledger` Release Binary)

- **Mode:** `InMemoryStore` + `MockKafkaBroker` (Tokio `worker_threads=2`)
- **Concurrency:** `8` concurrent keep-alive workers
- **Total Requests:** `1600` (`0` failed) in `3.479 s`
- **Aggregate Throughput:** `459.91 req/s`
- **Overall Latency (ms):** min `0.517` | p50 `12.281` | p95 `49.343` | p99 `76.569` | max `111.176`

### Process RSS (`/proc/<pid>/status`)

| Phase | Metric | Measured | Ceiling |
| :--- | :--- | :--- | :--- |
| Idle (post-startup) | `VmRSS` | `11424 KB` (`11.16 MB`) | `~18 MB` target |
| Concurrent load peak | `VmHWM` | `20812 KB` (`20.32 MB`) | `<= 45 MB` ceiling |
| Post-burst | `VmRSS` | `20812 KB` (`20.32 MB`) | `<= 45 MB` ceiling |

### Per-Endpoint HTTP Latency (ms)

| Endpoint | Count | Min | p50 | p95 | p99 | Max |
| :--- | ---: | ---: | ---: | ---: | ---: | ---: |
| `GET /api/snapshot` | 400 | 2.246 | 31.267 | 73.642 | 88.939 | 111.176 |
| `POST /api/v1/entries` | 400 | 0.517 | 10.631 | 24.499 | 33.552 | 46.122 |
| `GET /api/v1/verify` | 400 | 1.362 | 13.362 | 31.231 | 40.995 | 46.382 |
| `POST /api/v1/validate` | 400 | 0.525 | 5.674 | 18.699 | 25.627 | 32.021 |

## 3. Reproduction

```bash
make bench
```

When `k6` is installed on `PATH`, `scripts/bench.sh` executes `k6 run scripts/k6_load.js` directly against the live release binary; otherwise it falls back to the deterministic Python 3 HTTP keep-alive workload runner matching the same 4 endpoints (`GET /api/snapshot`, `POST /api/v1/entries`, `GET /api/v1/verify`, `POST /api/v1/validate`).
