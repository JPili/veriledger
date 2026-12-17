#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT_DIR"

export PATH="$HOME/.cargo/bin:$HOME/.local/bin:$PATH"
export CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-2}"
export CARGO_INCREMENTAL=0

REPORT_DIR="$ROOT_DIR/docs/benchmarks"
REPORT_FILE="$REPORT_DIR/BENCHMARK_REPORT.md"
mkdir -p "$REPORT_DIR"

TMP_DIR="$(mktemp -d)"
SERVER_PID=""

cleanup() {
  if [[ -n "${SERVER_PID}" ]] && kill -0 "${SERVER_PID}" 2>/dev/null; then
    kill -TERM "${SERVER_PID}" 2>/dev/null || true
    wait "${SERVER_PID}" 2>/dev/null || true
  fi
  rm -rf "$TMP_DIR"
}
trap cleanup EXIT

CRITERION_LOG="$TMP_DIR/criterion.log"
HTTP_REPORT_JSON="$TMP_DIR/http_report.json"

echo "[1/4] Running Criterion microbenchmarks (CARGO_BUILD_JOBS=$CARGO_BUILD_JOBS, CARGO_INCREMENTAL=0)..."
cargo bench --bench ledger_bench -- --noplot | tee "$CRITERION_LOG"

echo "[2/4] Building release binary for live HTTP load & RSS measurement..."
cargo build --release --locked --bin veriledger

BIN_PATH="$ROOT_DIR/target/release/veriledger"
if [[ ! -x "$BIN_PATH" ]]; then
  echo "ERROR: release binary not found at $BIN_PATH" >&2
  exit 1
fi

HTTP_PORT="${BENCH_HTTP_PORT:-18089}"
GRPC_PORT="${BENCH_GRPC_PORT:-15051}"
BASE_URL="http://127.0.0.1:${HTTP_PORT}"

echo "[3/4] Starting live veriledger server (InMemoryStore + MockKafkaBroker) on $BASE_URL..."
HTTP_ADDR="127.0.0.1:${HTTP_PORT}" \
GRPC_ADDR="127.0.0.1:${GRPC_PORT}" \
RUST_LOG="warn" \
  "$BIN_PATH" >"$TMP_DIR/server.log" 2>&1 &
SERVER_PID="$!"

ready=0
for _ in $(seq 1 60); do
  if python3 -c "import urllib.request, sys; r = urllib.request.urlopen('${BASE_URL}/healthz', timeout=1); sys.exit(0 if r.status == 200 else 1)" 2>/dev/null; then
    ready=1
    break
  fi
  sleep 0.1
done

if [[ "$ready" -ne 1 ]]; then
  echo "ERROR: veriledger failed to become ready on $BASE_URL/healthz" >&2
  cat "$TMP_DIR/server.log" >&2 || true
  exit 1
fi

read_proc_mem_kb() {
  local pid="$1"
  local field="$2"
  awk -v f="$field" '$1 == f":" { print $2 }' "/proc/${pid}/status" 2>/dev/null || echo "0"
}

IDLE_RSS_KB="$(read_proc_mem_kb "$SERVER_PID" "VmRSS")"
IDLE_HWM_KB="$(read_proc_mem_kb "$SERVER_PID" "VmHWM")"

echo "[4/4] Running HTTP load benchmark (idle VmRSS=${IDLE_RSS_KB} KB)..."
if command -v k6 >/dev/null 2>&1; then
  LOAD_TOOL="k6 ($(k6 version | head -n 1))"
  K6_SUMMARY="$TMP_DIR/k6_summary.json"
  BASE_URL="$BASE_URL" k6 run --summary-export "$K6_SUMMARY" "$ROOT_DIR/scripts/k6_load.js" | tee "$TMP_DIR/k6.log"
  PEAK_HWM_KB="$(read_proc_mem_kb "$SERVER_PID" "VmHWM")"
  POST_RSS_KB="$(read_proc_mem_kb "$SERVER_PID" "VmRSS")"
  python3 - "$K6_SUMMARY" "$HTTP_REPORT_JSON" "$LOAD_TOOL" <<'PY'
import json, sys
summary_path, out_path, tool = sys.argv[1:4]
with open(summary_path) as f:
    s = json.load(f)
m = s.get("metrics", {})
reqs = m.get("http_reqs", {}).get("values", {})
dur = m.get("http_req_duration", {}).get("values", {})
failed = m.get("http_req_failed", {}).get("values", {})
report = {
    "tool": tool,
    "concurrency": 8,
    "duration_s": round(reqs.get("count", 0) / max(reqs.get("rate", 1.0), 1e-9), 3),
    "total_requests": int(reqs.get("count", 0)),
    "failed_requests": int(failed.get("passes", 0)),
    "throughput_rps": round(reqs.get("rate", 0.0), 2),
    "overall_latency_ms": {
        "min": round(dur.get("min", 0.0), 3),
        "p50": round(dur.get("med", 0.0), 3),
        "p95": round(dur.get("p(95)", 0.0), 3),
        "p99": round(dur.get("p(99)", dur.get("max", 0.0)), 3),
        "max": round(dur.get("max", 0.0), 3),
    },
    "per_endpoint": {},
}
with open(out_path, "w") as f:
    json.dump(report, f, indent=2)
PY
else
  LOAD_TOOL="Python 3.12 HTTP keep-alive concurrent load runner (k6 absent on host; equivalent 8-worker workload matching scripts/k6_load.js)"
  python3 - "$HTTP_PORT" "$HTTP_REPORT_JSON" "$LOAD_TOOL" <<'PY'
import concurrent.futures
import http.client
import json
import math
import sys
import time

port = int(sys.argv[1])
out_path = sys.argv[2]
tool = sys.argv[3]

eu_vida_invoice = json.dumps({
    "customization_id": "urn:cen.eu:en16931:2017#compliant#urn:eu:vida:drr:1.0",
    "profile_id": "urn:eu:vida:drr:billing:1.0",
    "invoice_id": "VIDA-SYNTH-2026-0101",
    "issue_date": "2026-12-15",
    "currency": "EUR",
    "supplier": {
        "endpoint_id": "9930DE123456789",
        "scheme_id": "9930",
        "vat_id": "DE123456789",
        "name": "Rhein Sandbox Compute GmbH",
    },
    "customer": {
        "endpoint_id": "9957FR98765432101",
        "scheme_id": "9957",
        "vat_id": "FR98765432101",
        "name": "Seine Audit Systems SAS",
    },
    "payment_means_code": "58",
    "tax_total": {
        "tax_amount": "0.00",
        "subtotals": [
            {
                "taxable_amount": "2400.00",
                "tax_amount": "0.00",
                "category_code": "AE",
                "percent": "0",
                "exemption_reason_code": "VATEX-EU-AE",
            }
        ],
    },
    "monetary_total": {
        "line_extension_amount": "2400.00",
        "tax_exclusive_amount": "2400.00",
        "tax_inclusive_amount": "2400.00",
        "payable_amount": "2400.00",
    },
    "lines": [
        {
            "id": "1",
            "quantity": "12",
            "unit_price": "200.00",
            "line_extension_amount": "2400.00",
            "tax_category_code": "AE",
            "tax_percent": "0",
        }
    ],
})

validate_body = json.dumps({
    "format": "json",
    "profile": "eu_vida",
    "payload": eu_vida_invoice,
    "commit_to_ledger": False,
}).encode("utf-8")

def pct(sorted_vals, q):
    if not sorted_vals:
        return 0.0
    idx = min(len(sorted_vals) - 1, max(0, int(math.ceil(q * len(sorted_vals))) - 1))
    return sorted_vals[idx]

def summarize(vals):
    s = sorted(vals)
    return {
        "count": len(s),
        "min": round(s[0], 3),
        "p50": round(pct(s, 0.50), 3),
        "p95": round(pct(s, 0.95), 3),
        "p99": round(pct(s, 0.99), 3),
        "max": round(s[-1], 3),
    }

WORKERS = 8
ITERS_PER_WORKER = 50

def run_worker(worker_id):
    conn = http.client.HTTPConnection("127.0.0.1", port, timeout=5)
    headers = {"Content-Type": "application/json"}
    ep = {
        "GET /api/snapshot": [],
        "POST /api/v1/entries": [],
        "GET /api/v1/verify": [],
        "POST /api/v1/validate": [],
    }
    failures = 0
    for it in range(ITERS_PER_WORKER):
        # 1. GET /api/snapshot
        t0 = time.perf_counter()
        conn.request("GET", "/api/snapshot")
        resp = conn.getresponse()
        resp.read()
        ep["GET /api/snapshot"].append((time.perf_counter() - t0) * 1000.0)
        if resp.status != 200:
            failures += 1

        # 2. POST /api/v1/entries
        entry_body = json.dumps({
            "idempotency_key": f"bench-http-{worker_id}-{it}",
            "source_service": "http-bench",
            "correlation_id": f"corr-{worker_id}-{it}",
            "lines": [
                {"account_code": "1000:Cash", "direction": "DEBIT", "amount_cents": 12500, "currency": "EUR"},
                {"account_code": "4000:Revenue", "direction": "CREDIT", "amount_cents": 12500, "currency": "EUR"},
            ],
            "metadata": {"worker": worker_id, "iter": it},
        }).encode("utf-8")
        t0 = time.perf_counter()
        conn.request("POST", "/api/v1/entries", body=entry_body, headers=headers)
        resp = conn.getresponse()
        resp.read()
        ep["POST /api/v1/entries"].append((time.perf_counter() - t0) * 1000.0)
        if resp.status not in (200, 201):
            failures += 1

        # 3. GET /api/v1/verify
        t0 = time.perf_counter()
        conn.request("GET", "/api/v1/verify")
        resp = conn.getresponse()
        raw = resp.read()
        ep["GET /api/v1/verify"].append((time.perf_counter() - t0) * 1000.0)
        if resp.status != 200 or not json.loads(raw).get("valid"):
            failures += 1

        # 4. POST /api/v1/validate
        t0 = time.perf_counter()
        conn.request("POST", "/api/v1/validate", body=validate_body, headers=headers)
        resp = conn.getresponse()
        raw = resp.read()
        ep["POST /api/v1/validate"].append((time.perf_counter() - t0) * 1000.0)
        if resp.status != 200 or not json.loads(raw).get("valid"):
            failures += 1

    conn.close()
    return ep, failures

t_start = time.perf_counter()
all_ep = {
    "GET /api/snapshot": [],
    "POST /api/v1/entries": [],
    "GET /api/v1/verify": [],
    "POST /api/v1/validate": [],
}
total_failures = 0

with concurrent.futures.ThreadPoolExecutor(max_workers=WORKERS) as pool:
    for ep_res, fail_cnt in pool.map(run_worker, range(WORKERS)):
        total_failures += fail_cnt
        for k, vals in ep_res.items():
            all_ep[k].extend(vals)

elapsed = time.perf_counter() - t_start
all_latencies = [v for vals in all_ep.values() for v in vals]
total_reqs = len(all_latencies)

report = {
    "tool": tool,
    "concurrency": WORKERS,
    "duration_s": round(elapsed, 3),
    "total_requests": total_reqs,
    "failed_requests": total_failures,
    "throughput_rps": round(total_reqs / elapsed, 2),
    "overall_latency_ms": summarize(all_latencies),
    "per_endpoint": {k: summarize(v) for k, v in all_ep.items()},
}

with open(out_path, "w") as f:
    json.dump(report, f, indent=2)
PY
  PEAK_HWM_KB="$(read_proc_mem_kb "$SERVER_PID" "VmHWM")"
  POST_RSS_KB="$(read_proc_mem_kb "$SERVER_PID" "VmRSS")"
fi

kill -TERM "$SERVER_PID" 2>/dev/null || true
wait "$SERVER_PID" 2>/dev/null || true
SERVER_PID=""

python3 - "$CRITERION_LOG" "$HTTP_REPORT_JSON" "$REPORT_FILE" "$IDLE_RSS_KB" "$PEAK_HWM_KB" "$POST_RSS_KB" <<'PY'
import json
import os
import platform
import re
import subprocess
import sys
from datetime import datetime, timezone

crit_path, http_path, report_path, idle_kb, peak_kb, post_kb = sys.argv[1:7]
idle_kb, peak_kb, post_kb = int(idle_kb), int(peak_kb), int(post_kb)

with open(crit_path) as f:
    crit_raw = f.read()

with open(http_path) as f:
    http_data = json.load(f)

# Parse Criterion lines:
# <name>                  time:   [low mid high]
criterion_rows = []
pattern = re.compile(r"^([A-Za-z0-9_]+)\s+time:\s+\[([^\]]+)\]", re.MULTILINE)
for m in pattern.finditer(crit_raw):
    criterion_rows.append((m.group(1), m.group(2).strip()))

def cmd_out(cmd):
    try:
        return subprocess.check_output(cmd, shell=True, text=True, stderr=subprocess.DEVNULL).strip()
    except Exception:
        return "unknown"

cpu_model = cmd_out("awk -F: '/model name/{print $2; exit}' /proc/cpuinfo")
cpu_cores = os.cpu_count() or 1
mem_kb = cmd_out("awk '/MemTotal/{print $2}' /proc/meminfo")
mem_gb = round(int(mem_kb) / (1024 * 1024), 2) if mem_kb.isdigit() else "unknown"
rustc_ver = cmd_out("rustc --version")
git_sha = cmd_out("git rev-parse --short HEAD")
now_utc = datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")

lines = [
    "# VeriLedger Benchmark Report",
    "",
    f"- **Generated (UTC):** `{now_utc}`",
    f"- **Git Commit:** `{git_sha}`",
    f"- **Toolchain:** `{rustc_ver}` (`CARGO_INCREMENTAL=0`, release profile)",
    f"- **Host:** `{platform.system()} {platform.release()} ({platform.machine()})` | `{cpu_model.strip()}` (`{cpu_cores}` logical CPUs, `{mem_gb} GiB` RAM)",
    f"- **HTTP Load Runner:** {http_data['tool']}",
    "",
    "## 1. Criterion Microbenchmarks (`benches/ledger_bench.rs`)",
    "",
    "| Benchmark | Measured Time `[low est high]` |",
    "| :--- | :--- |",
]

for name, interval in criterion_rows:
    lines.append(f"| `{name}` | `{interval}` |")

lines.extend([
    "",
    "## 2. Live HTTP Load & Memory Footprint (`veriledger` Release Binary)",
    "",
    f"- **Mode:** `InMemoryStore` + `MockKafkaBroker` (Tokio `worker_threads=2`)",
    f"- **Concurrency:** `{http_data['concurrency']}` concurrent keep-alive workers",
    f"- **Total Requests:** `{http_data['total_requests']}` (`{http_data['failed_requests']}` failed) in `{http_data['duration_s']} s`",
    f"- **Aggregate Throughput:** `{http_data['throughput_rps']} req/s`",
    f"- **Overall Latency (ms):** min `{http_data['overall_latency_ms']['min']}` | p50 `{http_data['overall_latency_ms']['p50']}` | p95 `{http_data['overall_latency_ms']['p95']}` | p99 `{http_data['overall_latency_ms']['p99']}` | max `{http_data['overall_latency_ms']['max']}`",
    "",
    "### Process RSS (`/proc/<pid>/status`)",
    "",
    "| Phase | Metric | Measured | Ceiling |",
    "| :--- | :--- | :--- | :--- |",
    f"| Idle (post-startup) | `VmRSS` | `{idle_kb} KB` (`{idle_kb / 1024:.2f} MB`) | `~18 MB` target |",
    f"| Concurrent load peak | `VmHWM` | `{peak_kb} KB` (`{peak_kb / 1024:.2f} MB`) | `<= 45 MB` ceiling |",
    f"| Post-burst | `VmRSS` | `{post_kb} KB` (`{post_kb / 1024:.2f} MB`) | `<= 45 MB` ceiling |",
    "",
])

if http_data.get("per_endpoint"):
    lines.extend([
        "### Per-Endpoint HTTP Latency (ms)",
        "",
        "| Endpoint | Count | Min | p50 | p95 | p99 | Max |",
        "| :--- | ---: | ---: | ---: | ---: | ---: | ---: |",
    ])
    for ep, stats in http_data["per_endpoint"].items():
        lines.append(
            f"| `{ep}` | {stats['count']} | {stats['min']} | {stats['p50']} | {stats['p95']} | {stats['p99']} | {stats['max']} |"
        )
    lines.append("")

lines.extend([
    "## 3. Reproduction",
    "",
    "```bash",
    "make bench",
    "```",
    "",
    "When `k6` is installed on `PATH`, `scripts/bench.sh` executes `k6 run scripts/k6_load.js` directly against the live release binary; otherwise it falls back to the deterministic Python 3 HTTP keep-alive workload runner matching the same 4 endpoints (`GET /api/snapshot`, `POST /api/v1/entries`, `GET /api/v1/verify`, `POST /api/v1/validate`).",
    "",
])

with open(report_path, "w") as f:
    f.write("\n".join(lines))
print(f"Wrote {report_path}")
PY

echo "Benchmark report generated at $REPORT_FILE"
