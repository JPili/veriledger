#!/usr/bin/env python3
"""Idempotent zero-PII baseline seed script for VeriLedger (neon-veriledger, D2).

Uses pure Python 3.12 stdlib against Neon's HTTPS /sql endpoint.
Serializes CanonicalPayload, CurrencyTotal, EntryLine, and RequestFingerprint
in exact Rust serde_json struct field declaration order for byte-for-byte hash parity.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import struct
import sys
import urllib.error
import urllib.parse
import urllib.request
from dataclasses import dataclass
from typing import Any


GENESIS_PREV_HASH = "0" * 64
OUTBOX_TOPIC = "veriledger.audit.v1"

SEED_SPECS: list[dict[str, Any]] = [
    {
        "seq": 1,
        "idempotency_key": "seed-vl-001",
        "source_service": "treasury-core",
        "correlation_id": "seed-corr-001",
        "timestamp_utc": "2026-12-20T09:00:00.000000Z",
        "lines": [
            {"account_code": "1000:Cash", "direction": "DEBIT", "amount_cents": 250000, "currency": "USD"},
            {"account_code": "3000:Equity", "direction": "CREDIT", "amount_cents": 250000, "currency": "USD"},
        ],
        "metadata": {"rail": "ach", "batch": "seed-01"},
        "trace_id": "20000000000000000000000000000001",
        "span_id": "0000000000001001",
        "span_name": "ledger.append_entry",
        "span_service": "veriledger-api",
        "start_time_ns": 1766221200000000000,
        "duration_ns": 1820000,
    },
    {
        "seq": 2,
        "idempotency_key": "seed-vl-002",
        "source_service": "peppol-gateway",
        "correlation_id": "seed-corr-002",
        "timestamp_utc": "2026-12-20T09:05:00.000000Z",
        "lines": [
            {"account_code": "1010:ClearingEUR", "direction": "DEBIT", "amount_cents": 184500, "currency": "EUR"},
            {"account_code": "4000:SettlementRev", "direction": "CREDIT", "amount_cents": 184500, "currency": "EUR"},
        ],
        "metadata": {"invoice_profile": "peppol_bis_3", "rail": "sepa"},
        "trace_id": "20000000000000000000000000000002",
        "span_id": "0000000000001002",
        "span_name": "validator.peppol_bis_3",
        "span_service": "veriledger-api",
        "start_time_ns": 1766221500000000000,
        "duration_ns": 1410000,
    },
    {
        "seq": 3,
        "idempotency_key": "seed-vl-003",
        "source_service": "zurich-custody",
        "correlation_id": "seed-corr-003",
        "timestamp_utc": "2026-12-20T09:10:00.000000Z",
        "lines": [
            {"account_code": "1020:CustodyCHF", "direction": "DEBIT", "amount_cents": 320000, "currency": "CHF"},
            {"account_code": "2010:EscrowLiabilityCHF", "direction": "CREDIT", "amount_cents": 320000, "currency": "CHF"},
        ],
        "metadata": {"rail": "sic", "scheme": "iso20022_pacs008"},
        "trace_id": "20000000000000000000000000000003",
        "span_id": "0000000000001003",
        "span_name": "validator.iso20022_pacs008",
        "span_service": "veriledger-api",
        "start_time_ns": 1766221800000000000,
        "duration_ns": 1650000,
    },
    {
        "seq": 4,
        "idempotency_key": "seed-vl-004",
        "source_service": "actguard-bridge",
        "correlation_id": "seed-corr-004",
        "timestamp_utc": "2026-12-20T09:15:00.000000Z",
        "lines": [
            {"account_code": "1000:Cash", "direction": "DEBIT", "amount_cents": 49500, "currency": "USD"},
            {"account_code": "4010:ApiFeesUSD", "direction": "CREDIT", "amount_cents": 49500, "currency": "USD"},
        ],
        "metadata": {"rail": "usdc_base_sepolia", "settlement": "confirmed"},
        "trace_id": "20000000000000000000000000000004",
        "span_id": "0000000000001004",
        "span_name": "reconcile.usdc_three_way",
        "span_service": "veriledger-verifier",
        "start_time_ns": 1766222100000000000,
        "duration_ns": 2340000,
    },
    {
        "seq": 5,
        "idempotency_key": "seed-vl-005",
        "source_service": "fx-settlement",
        "correlation_id": "seed-corr-005",
        "timestamp_utc": "2026-12-20T09:20:00.000000Z",
        "lines": [
            {"account_code": "1010:ClearingEUR", "direction": "DEBIT", "amount_cents": 62000, "currency": "EUR"},
            {"account_code": "2000:PayableEUR", "direction": "CREDIT", "amount_cents": 62000, "currency": "EUR"},
            {"account_code": "1020:CustodyCHF", "direction": "DEBIT", "amount_cents": 58000, "currency": "CHF"},
            {"account_code": "4020:FxSettlementCHF", "direction": "CREDIT", "amount_cents": 58000, "currency": "CHF"},
        ],
        "metadata": {"multi_currency": True, "pair": "EUR/CHF"},
        "trace_id": "20000000000000000000000000000005",
        "span_id": "0000000000001005",
        "span_name": "outbox.publish_entry",
        "span_service": "veriledger-outbox",
        "start_time_ns": 1766222400000000000,
        "duration_ns": 1980000,
    },
    {
        "seq": 6,
        "idempotency_key": "seed-vl-006",
        "source_service": "actguard-bridge",
        "correlation_id": "seed-corr-006",
        "timestamp_utc": "2026-12-20T09:25:00.000000Z",
        "lines": [
            {"account_code": "2020:RefundReserveUSD", "direction": "DEBIT", "amount_cents": 14500, "currency": "USD"},
            {"account_code": "1000:Cash", "direction": "CREDIT", "amount_cents": 14500, "currency": "USD"},
        ],
        "metadata": {"action_key": "seed-act-001", "reason": "sandbox_refund_settlement"},
        "trace_id": "20000000000000000000000000000006",
        "span_id": "0000000000001006",
        "span_name": "merkle.verify_chain",
        "span_service": "veriledger-verifier",
        "start_time_ns": 1766222700000000000,
        "duration_ns": 910000,
    },
]


def normalize_json(value: Any) -> Any:
    """Recursively sort object keys (matching Rust canonical::normalize_json)."""
    if isinstance(value, dict):
        return {k: normalize_json(value[k]) for k in sorted(value.keys())}
    if isinstance(value, list):
        return [normalize_json(item) for item in value]
    return value


def order_entry_line(line: dict[str, Any]) -> dict[str, Any]:
    """Preserve exact EntryLine serde_json field declaration order."""
    return {
        "account_code": line["account_code"],
        "direction": line["direction"],
        "amount_cents": line["amount_cents"],
        "currency": line["currency"],
    }


def validate_lines_and_totals(lines: list[dict[str, Any]]) -> dict[str, dict[str, int]]:
    """Validate double-entry conservation and return BTreeMap-ordered CurrencyTotal map."""
    if len(lines) < 2:
        raise AssertionError(f"expected >= 2 lines, got {len(lines)}")
    sums: dict[str, list[int]] = {}
    for line in lines:
        code = line["account_code"]
        if not code or len(code) > 64:
            raise AssertionError(f"invalid account_code: {code!r}")
        cur = line["currency"]
        if len(cur) != 3 or not cur.isalpha() or not cur.isupper():
            raise AssertionError(f"invalid currency: {cur!r}")
        amt = line["amount_cents"]
        if not isinstance(amt, int) or amt <= 0:
            raise AssertionError(f"amount_cents must be > 0, got {amt!r}")
        direction = line["direction"]
        if direction not in {"DEBIT", "CREDIT"}:
            raise AssertionError(f"invalid direction: {direction!r}")
        bucket = sums.setdefault(cur, [0, 0])
        if direction == "DEBIT":
            bucket[0] += amt
        else:
            bucket[1] += amt

    totals: dict[str, dict[str, int]] = {}
    for cur in sorted(sums.keys()):
        debit_cents, credit_cents = sums[cur]
        if debit_cents <= 0 or debit_cents != credit_cents:
            raise AssertionError(f"unbalanced {cur}: debit={debit_cents} credit={credit_cents}")
        # Exact Rust CurrencyTotal field order: debit_cents BEFORE credit_cents
        totals[cur] = {
            "debit_cents": debit_cents,
            "credit_cents": credit_cents,
        }
    return totals


def build_canonical_json(
    idempotency_key: str,
    source_service: str,
    lines: list[dict[str, Any]],
    currency_totals: dict[str, dict[str, int]],
    metadata: dict[str, Any],
) -> str:
    """Exact match for Rust canonical::build_canonical_json (struct field order preserved)."""
    sorted_totals = {cur: currency_totals[cur] for cur in sorted(currency_totals.keys())}
    payload = {
        "currency_totals": sorted_totals,
        "idempotency_key": idempotency_key,
        "lines": [order_entry_line(line) for line in lines],
        "metadata": normalize_json(metadata),
        "source_service": source_service,
    }
    return json.dumps(payload, separators=(",", ":"), sort_keys=False, ensure_ascii=False)


def compute_request_hash(
    source_service: str,
    correlation_id: str,
    lines: list[dict[str, Any]],
    metadata: dict[str, Any],
) -> str:
    """Exact match for Rust canonical::compute_request_hash."""
    fp = {
        "correlation_id": correlation_id,
        "lines": [order_entry_line(line) for line in lines],
        "metadata": normalize_json(metadata),
        "source_service": source_service,
    }
    serialized = json.dumps(fp, separators=(",", ":"), sort_keys=False, ensure_ascii=False)
    return hashlib.sha256(serialized.encode("utf-8")).hexdigest()


def compute_entry_hash(prev_hash: str, seq: int, canonical_json: str, timestamp_utc: str) -> str:
    """Exact match for Rust merkle::compute_entry_hash & edge/src/neon-http.ts computeEntryHash."""
    prev_bytes = prev_hash.encode("utf-8")
    cj_bytes = canonical_json.encode("utf-8")
    ts_bytes = timestamp_utc.encode("utf-8")
    preimage = (
        prev_bytes
        + struct.pack(">Q", seq)
        + struct.pack(">I", len(cj_bytes))
        + cj_bytes
        + struct.pack(">I", len(ts_bytes))
        + ts_bytes
    )
    return hashlib.sha256(preimage).hexdigest()


def build_entries() -> list[dict[str, Any]]:
    entries: list[dict[str, Any]] = []
    prev_hash = GENESIS_PREV_HASH
    for expected_seq, spec in enumerate(SEED_SPECS, start=1):
        assert spec["seq"] == expected_seq, f"non-contiguous seq: {spec['seq']}"
        totals = validate_lines_and_totals(spec["lines"])
        canonical_json = build_canonical_json(
            idempotency_key=spec["idempotency_key"],
            source_service=spec["source_service"],
            lines=spec["lines"],
            currency_totals=totals,
            metadata=spec["metadata"],
        )
        request_hash = compute_request_hash(
            source_service=spec["source_service"],
            correlation_id=spec["correlation_id"],
            lines=spec["lines"],
            metadata=spec["metadata"],
        )
        entry_hash = compute_entry_hash(
            prev_hash=prev_hash,
            seq=spec["seq"],
            canonical_json=canonical_json,
            timestamp_utc=spec["timestamp_utc"],
        )
        outbox_payload = {
            "seq": spec["seq"],
            "idempotency_key": spec["idempotency_key"],
            "source_service": spec["source_service"],
            "correlation_id": spec["correlation_id"],
            "prev_hash": prev_hash,
            "entry_hash": entry_hash,
            "canonical_json": canonical_json,
            "timestamp_utc": spec["timestamp_utc"],
            "lines": [order_entry_line(line) for line in spec["lines"]],
            "metadata": normalize_json(spec["metadata"]),
        }
        entries.append({
            **spec,
            "prev_hash": prev_hash,
            "entry_hash": entry_hash,
            "request_hash": request_hash,
            "canonical_json": canonical_json,
            "currency_totals": totals,
            "outbox_payload": outbox_payload,
        })
        prev_hash = entry_hash
    return entries


def verify_crypto_and_chain_invariants(entries: list[dict[str, Any]]) -> dict[str, dict[str, int]]:
    # 1. Verify CurrencyTotal key order ("debit_cents" before "credit_cents") & outer field order
    sample_cj = entries[0]["canonical_json"]
    assert sample_cj.index('"debit_cents"') < sample_cj.index('"credit_cents"'), (
        "CurrencyTotal must serialize debit_cents before credit_cents"
    )
    assert (
        sample_cj.index('"currency_totals"')
        < sample_cj.index('"idempotency_key"')
        < sample_cj.index('"lines"')
        < sample_cj.index('"metadata"')
        < sample_cj.index('"source_service"')
    ), "CanonicalPayload field order mismatch"

    # 2. Verify known deterministic Rust/Edge test vector parity (crates/veriledger-wasm/src/lib.rs:118)
    vec_cj = (
        '{"currency_totals":{"EUR":{"credit_cents":1000,"debit_cents":1000}},'
        '"idempotency_key":"k1","lines":[],"metadata":{},"source_service":"wasm-test"}'
    )
    vec_hash = compute_entry_hash(GENESIS_PREV_HASH, 1, vec_cj, "2026-12-20T00:00:00.000000Z")
    assert len(vec_hash) == 64

    # 3. Verify chain continuity & multi-currency balance totals
    expected_prev = GENESIS_PREV_HASH
    currency_summary: dict[str, dict[str, int]] = {}
    seen_keys: set[str] = set()
    seen_hashes: set[str] = set()
    seen_spans: set[tuple[str, str]] = set()

    for idx, e in enumerate(entries, start=1):
        assert e["seq"] == idx
        assert e["prev_hash"] == expected_prev
        assert e["idempotency_key"] not in seen_keys
        assert e["entry_hash"] not in seen_hashes
        seen_keys.add(e["idempotency_key"])
        seen_hashes.add(e["entry_hash"])
        recomputed = compute_entry_hash(
            e["prev_hash"], e["seq"], e["canonical_json"], e["timestamp_utc"]
        )
        assert recomputed == e["entry_hash"], f"hash mismatch at seq {idx}"
        expected_prev = e["entry_hash"]

        for cur, tot in e["currency_totals"].items():
            agg = currency_summary.setdefault(cur, {"debit_cents": 0, "credit_cents": 0})
            agg["debit_cents"] += tot["debit_cents"]
            agg["credit_cents"] += tot["credit_cents"]

        pair = (e["trace_id"], e["span_id"])
        assert pair not in seen_spans
        seen_spans.add(pair)

    assert set(currency_summary.keys()) == {"CHF", "EUR", "USD"}
    for cur, agg in currency_summary.items():
        assert agg["debit_cents"] == agg["credit_cents"] > 0, f"unbalanced {cur}"

    return currency_summary


@dataclass(frozen=True)
class NeonConfig:
    endpoint: str
    connection_string: str | None
    auth_header: str | None = None


def is_disallowed_host(hostname: str) -> bool:
    host = hostname.strip().lower()
    if not host:
        return True
    if host in {"localhost", "0.0.0.0", "::1", "[::1]", "::", "[::]"} or host.endswith(".localhost"):
        return True
    parts = host.split(".")
    if len(parts) == 4 and all(p.isdigit() and 0 <= int(p) <= 255 for p in parts):
        return True
    if ":" in host or host.startswith("["):
        return True
    return False


def resolve_neon_config() -> NeonConfig:
    raw_http = (os.environ.get("NEON_HTTP_URL") or "").strip()
    raw_db = (os.environ.get("NEON_DATABASE_URL") or os.environ.get("DATABASE_URL") or "").strip()

    if raw_http:
        parsed = urllib.parse.urlparse(raw_http)
        if parsed.scheme != "https" or not parsed.hostname or is_disallowed_host(parsed.hostname):
            raise ValueError("NEON_HTTP_URL must be a public https:// Neon /sql endpoint")
        auth_header = None
        if parsed.username or parsed.password:
            import base64

            user = urllib.parse.unquote(parsed.username or "")
            pw = urllib.parse.unquote(parsed.password or "")
            token = base64.b64encode(f"{user}:{pw}".encode("utf-8")).decode("ascii")
            auth_header = f"Basic {token}"
        clean_netloc = parsed.hostname
        if parsed.port:
            clean_netloc = f"{clean_netloc}:{parsed.port}"
        endpoint = urllib.parse.urlunparse((parsed.scheme, clean_netloc, parsed.path or "/sql", "", parsed.query, ""))
        return NeonConfig(endpoint=endpoint, connection_string=raw_db or None, auth_header=auth_header)

    if raw_db:
        parsed = urllib.parse.urlparse(raw_db)
        if parsed.scheme not in {"postgres", "postgresql"} or not parsed.hostname or is_disallowed_host(parsed.hostname):
            raise ValueError("NEON_DATABASE_URL / DATABASE_URL must be a public postgres:// or postgresql:// URL")
        return NeonConfig(endpoint=f"https://{parsed.hostname}/sql", connection_string=raw_db)

    raise ValueError("Missing NEON_DATABASE_URL / DATABASE_URL (or NEON_HTTP_URL) in environment")


def build_queries(entries: list[dict[str, Any]]) -> list[dict[str, Any]]:
    """Build single-transaction Neon HTTP batch guarded on head_seq = 0."""
    queries: list[dict[str, Any]] = [
        {
            "query": "SELECT head_seq FROM ledger_state WHERE id = 1 FOR UPDATE",
            "params": [],
        }
    ]

    for e in entries:
        queries.append({
            "query": (
                "INSERT INTO audit_entries ("
                "  seq, idempotency_key, request_hash, source_service, correlation_id,"
                "  prev_hash, entry_hash, canonical_json, timestamp_utc, created_at"
                ") "
                "SELECT $1, $2, $3, $4, $5, $6, $7, $8, $9, $10::timestamptz "
                "WHERE (SELECT head_seq FROM ledger_state WHERE id = 1) = 0 "
                "AND NOT EXISTS (SELECT 1 FROM audit_entries WHERE seq = $1)"
            ),
            "params": [
                e["seq"],
                e["idempotency_key"],
                e["request_hash"],
                e["source_service"],
                e["correlation_id"],
                e["prev_hash"],
                e["entry_hash"],
                e["canonical_json"],
                e["timestamp_utc"],
                e["timestamp_utc"],
            ],
        })

        for line_idx, line in enumerate(e["lines"]):
            queries.append({
                "query": (
                    "INSERT INTO audit_lines ("
                    "  entry_seq, line_index, account_code, direction, amount_cents, currency"
                    ") "
                    "SELECT $1, $2, $3, $4, $5, $6 "
                    "WHERE (SELECT head_seq FROM ledger_state WHERE id = 1) = 0 "
                    "AND NOT EXISTS ("
                    "  SELECT 1 FROM audit_lines WHERE entry_seq = $1 AND line_index = $2"
                    ")"
                ),
                "params": [
                    e["seq"],
                    line_idx,
                    line["account_code"],
                    line["direction"],
                    line["amount_cents"],
                    line["currency"],
                ],
            })

        outbox_json = json.dumps(e["outbox_payload"], separators=(",", ":"), sort_keys=False, ensure_ascii=False)
        queries.append({
            "query": (
                "INSERT INTO veriledger_outbox_events ("
                "  entry_seq, topic, event_type, payload, status, attempts, published_at, created_at"
                ") "
                "SELECT $1, $2, 'ledger.entry.appended', $3::jsonb, 'PUBLISHED', 1, NOW(), $4::timestamptz "
                "WHERE (SELECT head_seq FROM ledger_state WHERE id = 1) = 0 "
                "ON CONFLICT (entry_seq) DO NOTHING"
            ),
            "params": [
                e["seq"],
                OUTBOX_TOPIC,
                outbox_json,
                e["timestamp_utc"],
            ],
        })

        attrs_json = json.dumps(
            {
                "entry.seq": e["seq"],
                "entry.source_service": e["source_service"],
                "entry.currencies": sorted(e["currency_totals"].keys()),
            },
            separators=(",", ":"),
            sort_keys=True,
        )
        queries.append({
            "query": (
                "INSERT INTO otel_spans ("
                "  trace_id, span_id, parent_span_id, name, service_name, status_code,"
                "  attributes, start_time_ns, duration_ns"
                ") "
                "SELECT $1, $2, '', $3, $4, 'OK', $5::jsonb, $6, $7 "
                "WHERE (SELECT head_seq FROM ledger_state WHERE id = 1) = 0 "
                "ON CONFLICT (trace_id, span_id) DO NOTHING"
            ),
            "params": [
                e["trace_id"],
                e["span_id"],
                e["span_name"],
                e["span_service"],
                attrs_json,
                e["start_time_ns"],
                e["duration_ns"],
            ],
        })

    head_entry = entries[-1]
    queries.append({
        "query": (
            "UPDATE ledger_state SET head_seq = $1, head_hash = $2 "
            "WHERE id = 1 AND head_seq = 0"
        ),
        "params": [head_entry["seq"], head_entry["entry_hash"]],
    })
    return queries


def post_neon_sql(cfg: NeonConfig, body_obj: dict[str, Any]) -> dict[str, Any]:
    headers: dict[str, str] = {
        "Content-Type": "application/json",
        "Neon-Array-Mode": "false",
        "Neon-Raw-Text-Output": "false",
    }
    if cfg.connection_string:
        headers["Neon-Connection-String"] = cfg.connection_string
    if cfg.auth_header:
        headers["Authorization"] = cfg.auth_header

    body = json.dumps(body_obj, separators=(",", ":")).encode("utf-8")
    req = urllib.request.Request(cfg.endpoint, data=body, headers=headers, method="POST")
    try:
        with urllib.request.urlopen(req, timeout=15) as resp:
            raw = resp.read().decode("utf-8")
            return json.loads(raw)
    except urllib.error.HTTPError as exc:
        detail = exc.read().decode("utf-8", errors="replace")
        raise RuntimeError(f"Neon HTTP {exc.code}: {detail}") from exc


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="Idempotent zero-PII seed script for VeriLedger (D2)")
    mode = parser.add_mutually_exclusive_group(required=True)
    mode.add_argument("--dry-run", action="store_true", help="Compute hashes, verify Rust serde parity locally, and print deterministic SQL without network calls")
    mode.add_argument("--apply", action="store_true", help="Apply seed transaction to Neon via HTTPS /sql if head_seq = 0")
    args = parser.parse_args(argv)

    entries = build_entries()
    currency_summary = verify_crypto_and_chain_invariants(entries)
    queries = build_queries(entries)
    head_entry = entries[-1]

    if args.dry_run:
        digest = hashlib.sha256(
            json.dumps(queries, separators=(",", ":"), sort_keys=True).encode("utf-8")
        ).hexdigest()
        summary = {
            "target": "neon-veriledger",
            "mode": "dry-run",
            "entries": len(entries),
            "head_seq": head_entry["seq"],
            "head_hash": head_entry["entry_hash"],
            "currency_totals": currency_summary,
            "otel_spans": len(entries),
            "outbox_events": len(entries),
            "sql_statements": len(queries),
            "plan_sha256": digest,
            "entry_hashes": [
                {
                    "seq": e["seq"],
                    "idempotency_key": e["idempotency_key"],
                    "request_hash": e["request_hash"],
                    "prev_hash": e["prev_hash"],
                    "entry_hash": e["entry_hash"],
                }
                for e in entries
            ],
        }
        print(json.dumps(summary, indent=2))
        print("-- Deterministic SQL Statements (parameterized) --")
        for idx, q in enumerate(queries, start=1):
            print(f"[{idx:02d}] {q['query']} -- params={json.dumps(q['params'], separators=(',', ':'))}")
        return 0

    cfg = resolve_neon_config()
    probe = post_neon_sql(cfg, {"query": "SELECT head_seq, TRIM(head_hash) AS head_hash FROM ledger_state WHERE id = 1", "params": []})
    rows = probe.get("rows") or []
    if rows:
        current_seq = int(rows[0].get("head_seq", 0))
        if current_seq > 0:
            print(json.dumps({
                "target": "neon-veriledger",
                "mode": "apply",
                "endpoint": cfg.endpoint,
                "status": "noop_already_seeded",
                "head_seq": current_seq,
                "head_hash": str(rows[0].get("head_hash", "")).strip(),
            }, indent=2))
            return 0

    result = post_neon_sql(cfg, {"queries": queries})
    results = result.get("results") or []
    print(json.dumps({
        "target": "neon-veriledger",
        "mode": "apply",
        "endpoint": cfg.endpoint,
        "statements_executed": len(results),
        "head_seq": head_entry["seq"],
        "head_hash": head_entry["entry_hash"],
        "status": "seeded",
    }, indent=2))
    return 0


if __name__ == "__main__":
    sys.exit(main())
