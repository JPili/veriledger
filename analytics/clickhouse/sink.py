#!/usr/bin/env python3
from __future__ import annotations

import sys

sys.dont_write_bytecode = True

import argparse
import hashlib
import json
import os
import urllib.error
import urllib.request
from collections import defaultdict
from dataclasses import dataclass
from typing import Any


GENESIS_PREV_HASH = "0" * 64


def compute_entry_hash(
    prev_hash: str,
    seq: int,
    canonical_json: str,
    timestamp_utc: str,
) -> str:
    """Matches src/domain/merkle.rs::compute_entry_hash byte-for-byte."""
    cj_bytes = canonical_json.encode("utf-8")
    ts_bytes = timestamp_utc.encode("utf-8")
    h = hashlib.sha256()
    h.update(prev_hash.encode("utf-8"))
    h.update(int(seq).to_bytes(8, "big", signed=False))
    h.update(len(cj_bytes).to_bytes(4, "big", signed=False))
    h.update(cj_bytes)
    h.update(len(ts_bytes).to_bytes(4, "big", signed=False))
    h.update(ts_bytes)
    return h.hexdigest()


def decode_karapace_wire_value(raw: bytes) -> tuple[int, dict[str, Any]]:
    """Strips the 5-byte 0x00 || be32(schema_id) Karapace header matching src/kafka/karapace.rs."""
    if len(raw) < 6 or raw[0] != 0x00:
        raise ValueError("invalid Karapace 5-byte wire framing")
    schema_id = int.from_bytes(raw[1:5], "big", signed=False)
    payload = json.loads(raw[5:].decode("utf-8"))
    if not isinstance(payload, dict):
        raise ValueError("Karapace payload must decode to a JSON object")
    required = (
        "seq",
        "idempotency_key",
        "source_service",
        "correlation_id",
        "prev_hash",
        "entry_hash",
        "canonical_json",
        "timestamp_utc",
        "lines",
    )
    for field in required:
        if field not in payload:
            raise ValueError(f"missing required outbox field '{field}'")
    if len(payload["prev_hash"]) != 64 or len(payload["entry_hash"]) != 64:
        raise ValueError("prev_hash and entry_hash must be 64-char hex strings")
    if not isinstance(payload["lines"], list) or len(payload["lines"]) < 2:
        raise ValueError("outbox payload requires at least 2 entry lines")
    return schema_id, payload


@dataclass
class ChainStateTracker:
    expected_seq: int | None = None
    last_entry_hash: str | None = None

    def process_payload(
        self, payload: dict[str, Any]
    ) -> tuple[list[dict[str, Any]], list[dict[str, Any]]]:
        seq = int(payload["seq"])
        prev_hash = str(payload["prev_hash"])
        entry_hash = str(payload["entry_hash"])
        canonical_json = str(payload["canonical_json"])
        timestamp_utc = str(payload["timestamp_utc"])
        traceparent = str(payload.get("traceparent") or "")

        alerts: list[dict[str, Any]] = []

        if self.expected_seq is None:
            if seq == 1 and prev_hash != GENESIS_PREV_HASH:
                alerts.append(
                    {
                        "seq": seq,
                        "expected_seq": 1,
                        "alert_type": "PREV_HASH_MISMATCH",
                        "expected_hash": GENESIS_PREV_HASH,
                        "actual_hash": prev_hash,
                        "details": "genesis entry prev_hash does not match GENESIS_PREV_HASH",
                    }
                )
        else:
            if seq != self.expected_seq:
                alerts.append(
                    {
                        "seq": seq,
                        "expected_seq": self.expected_seq,
                        "alert_type": "SEQUENCE_GAP",
                        "expected_hash": self.last_entry_hash or "",
                        "actual_hash": prev_hash,
                        "details": f"expected seq {self.expected_seq}, observed seq {seq}",
                    }
                )
            elif self.last_entry_hash is not None and prev_hash != self.last_entry_hash:
                alerts.append(
                    {
                        "seq": seq,
                        "expected_seq": self.expected_seq,
                        "alert_type": "PREV_HASH_MISMATCH",
                        "expected_hash": self.last_entry_hash,
                        "actual_hash": prev_hash,
                        "details": f"prev_hash mismatch at seq {seq}",
                    }
                )

        recomputed = compute_entry_hash(prev_hash, seq, canonical_json, timestamp_utc)
        if recomputed != entry_hash:
            alerts.append(
                {
                    "seq": seq,
                    "expected_seq": self.expected_seq or seq,
                    "alert_type": "ENTRY_HASH_MISMATCH",
                    "expected_hash": recomputed,
                    "actual_hash": entry_hash,
                    "details": f"entry_hash mismatch at seq {seq}",
                }
            )

        grouped: dict[str, dict[str, int]] = defaultdict(
            lambda: {"debit": 0, "credit": 0, "count": 0}
        )
        currency_order: list[str] = []
        for line in payload["lines"]:
            cur = str(line["currency"])
            if cur not in grouped:
                currency_order.append(cur)
            amt = int(line["amount_cents"])
            direction = str(line["direction"]).upper()
            if direction == "DEBIT":
                grouped[cur]["debit"] += amt
            elif direction == "CREDIT":
                grouped[cur]["credit"] += amt
            else:
                raise ValueError(f"invalid line direction '{direction}'")
            grouped[cur]["count"] += 1

        audit_rows: list[dict[str, Any]] = []
        for idx, cur in enumerate(currency_order, start=1):
            stats = grouped[cur]
            if stats["debit"] != stats["credit"] or stats["debit"] <= 0:
                alerts.append(
                    {
                        "seq": seq,
                        "expected_seq": self.expected_seq or seq,
                        "alert_type": "UNBALANCED_CURRENCY",
                        "expected_hash": entry_hash,
                        "actual_hash": entry_hash,
                        "details": (
                            f"unbalanced {cur} totals at seq {seq}: "
                            f"debit={stats['debit']} credit={stats['credit']}"
                        ),
                    }
                )
            audit_rows.append(
                {
                    "seq": seq,
                    "currency_rank": idx,
                    "idempotency_key": str(payload["idempotency_key"]),
                    "source_service": str(payload["source_service"]),
                    "correlation_id": str(payload["correlation_id"]),
                    "prev_hash": prev_hash,
                    "entry_hash": entry_hash,
                    "currency": cur,
                    "total_debit_cents": stats["debit"],
                    "total_credit_cents": stats["credit"],
                    "line_count": stats["count"],
                    "timestamp_utc": timestamp_utc,
                    "traceparent": traceparent,
                }
            )

        self.expected_seq = seq + 1
        self.last_entry_hash = entry_hash
        return audit_rows, alerts


def build_insert_url(clickhouse_url: str, table: str = "veriledger_audit_raw") -> str:
    base = clickhouse_url.rstrip("/")
    return (
        f"{base}/?query=INSERT+INTO+{table}+FORMAT+JSONEachRow"
        "&date_time_input_format=best_effort"
    )


def post_json_each_row(
    clickhouse_url: str,
    table: str,
    rows: list[dict[str, Any]],
    timeout_sec: float = 10.0,
) -> None:
    if not rows:
        return
    url = build_insert_url(clickhouse_url, table)
    body = ("\n".join(json.dumps(r, separators=(",", ":")) for r in rows) + "\n").encode(
        "utf-8"
    )
    req = urllib.request.Request(
        url,
        data=body,
        method="POST",
        headers={"Content-Type": "application/x-ndjson"},
    )
    try:
        with urllib.request.urlopen(req, timeout=timeout_sec) as resp:
            if resp.status < 200 or resp.status >= 300:
                raise RuntimeError(f"ClickHouse HTTP {resp.status}: {resp.read().decode('utf-8', 'replace')}")
    except urllib.error.HTTPError as exc:
        detail = exc.read().decode("utf-8", "replace")
        raise RuntimeError(f"ClickHouse HTTP {exc.code}: {detail}") from exc


def run_sink(
    brokers: list[str],
    topic: str,
    group_id: str,
    clickhouse_url: str,
    once: bool = False,
    batch_size: int = 100,
    idle_timeout_ms: int = 2000,
) -> tuple[int, int]:
    from kafka import KafkaConsumer  # lazy import so offline unit tests need no broker

    consumer_kwargs: dict[str, Any] = {
        "bootstrap_servers": brokers,
        "group_id": group_id,
        "auto_offset_reset": "earliest",
        "enable_auto_commit": False,
    }
    if once:
        consumer_kwargs["consumer_timeout_ms"] = idle_timeout_ms

    consumer = KafkaConsumer(topic, **consumer_kwargs)
    tracker = ChainStateTracker()
    audit_batch: list[dict[str, Any]] = []
    alert_batch: list[dict[str, Any]] = []
    inserted_audit = 0
    inserted_alerts = 0

    def flush() -> None:
        nonlocal inserted_audit, inserted_alerts
        if audit_batch:
            post_json_each_row(clickhouse_url, "veriledger_audit_raw", audit_batch)
            inserted_audit += len(audit_batch)
            audit_batch.clear()
        if alert_batch:
            post_json_each_row(clickhouse_url, "veriledger_integrity_alerts", alert_batch)
            inserted_alerts += len(alert_batch)
            alert_batch.clear()
        consumer.commit()

    try:
        for msg in consumer:
            _schema_id, payload = decode_karapace_wire_value(msg.value)
            rows, alerts = tracker.process_payload(payload)
            audit_batch.extend(rows)
            alert_batch.extend(alerts)
            if len(audit_batch) >= batch_size:
                flush()
        flush()
    finally:
        consumer.close()

    return inserted_audit, inserted_alerts


def parse_args(argv: list[str] | None = None) -> argparse.Namespace:
    parser = argparse.ArgumentParser(description="VeriLedger Kafka -> ClickHouse audit sink")
    parser.add_argument(
        "--brokers",
        default=os.environ.get("KAFKA_BROKERS", "127.0.0.1:9092"),
        help="Comma-separated Kafka/Redpanda bootstrap brokers",
    )
    parser.add_argument(
        "--topic",
        default=os.environ.get("KAFKA_TOPIC", "veriledger.audit.v1"),
        help="Kafka topic to consume",
    )
    parser.add_argument(
        "--group-id",
        default=os.environ.get("KAFKA_GROUP_ID", "veriledger-clickhouse-sink"),
        help="Kafka consumer group ID",
    )
    parser.add_argument(
        "--clickhouse-url",
        default=os.environ.get("CLICKHOUSE_URL", "http://127.0.0.1:8123"),
        help="ClickHouse HTTP base URL",
    )
    parser.add_argument(
        "--batch-size",
        type=int,
        default=int(os.environ.get("SINK_BATCH_SIZE", "100")),
        help="Max audit rows buffered before flushing to ClickHouse",
    )
    parser.add_argument(
        "--idle-timeout-ms",
        type=int,
        default=2000,
        help="Idle timeout in ms when --once is set",
    )
    parser.add_argument(
        "--once",
        action="store_true",
        help="Drain currently available records from earliest offset, flush, and exit",
    )
    return parser.parse_args(argv)


def main(argv: list[str] | None = None) -> int:
    args = parse_args(argv)
    brokers = [b.strip() for b in args.brokers.split(",") if b.strip()]
    audit_count, alert_count = run_sink(
        brokers=brokers,
        topic=args.topic,
        group_id=args.group_id,
        clickhouse_url=args.clickhouse_url,
        once=args.once,
        batch_size=args.batch_size,
        idle_timeout_ms=args.idle_timeout_ms,
    )
    print(
        json.dumps(
            {
                "status": "ok",
                "audit_rows_inserted": audit_count,
                "alerts_inserted": alert_count,
            }
        )
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
