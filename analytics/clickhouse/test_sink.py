from __future__ import annotations

import sys

sys.dont_write_bytecode = True

import io
import json
import unittest
from pathlib import Path
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parent))

import sink


def make_karapace_frame(schema_id: int, payload: dict) -> bytes:
    return b"\x00" + schema_id.to_bytes(4, "big") + json.dumps(payload).encode("utf-8")


class ClickHouseSinkTests(unittest.TestCase):
    def test_decode_karapace_wire_value_and_reject_invalid(self) -> None:
        canonical = json.dumps(
            {
                "currency_totals": {"EUR": {"credit_cents": 1000, "debit_cents": 1000}},
                "idempotency_key": "k-1",
                "lines": [],
                "metadata": {},
                "source_service": "actguard",
            },
            separators=(",", ":"),
        )
        ts = "2026-12-18T00:00:00.000000Z"
        entry_hash = sink.compute_entry_hash(sink.GENESIS_PREV_HASH, 1, canonical, ts)
        payload = {
            "seq": 1,
            "idempotency_key": "k-1",
            "source_service": "actguard",
            "correlation_id": "corr-1",
            "prev_hash": sink.GENESIS_PREV_HASH,
            "entry_hash": entry_hash,
            "canonical_json": canonical,
            "timestamp_utc": ts,
            "lines": [
                {
                    "account_code": "1000:Cash",
                    "direction": "DEBIT",
                    "amount_cents": 1000,
                    "currency": "EUR",
                },
                {
                    "account_code": "4000:Rev",
                    "direction": "CREDIT",
                    "amount_cents": 1000,
                    "currency": "EUR",
                },
            ],
            "traceparent": "00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01",
        }
        wire = make_karapace_frame(7, payload)
        schema_id, decoded = sink.decode_karapace_wire_value(wire)
        self.assertEqual(schema_id, 7)
        self.assertEqual(decoded["seq"], 1)

        with self.assertRaises(ValueError):
            sink.decode_karapace_wire_value(b"\x01\x00\x00\x00\x01{}")
        with self.assertRaises(ValueError):
            sink.decode_karapace_wire_value(b"\x00\x00\x00")

    def test_multi_currency_grouping_and_chain_continuity(self) -> None:
        tracker = sink.ChainStateTracker()
        ts1 = "2026-12-18T00:00:00.000000Z"
        cj1 = '{"seq":1}'
        h1 = sink.compute_entry_hash(sink.GENESIS_PREV_HASH, 1, cj1, ts1)
        p1 = {
            "seq": 1,
            "idempotency_key": "multi-1",
            "source_service": "billing",
            "correlation_id": "c-1",
            "prev_hash": sink.GENESIS_PREV_HASH,
            "entry_hash": h1,
            "canonical_json": cj1,
            "timestamp_utc": ts1,
            "lines": [
                {"account_code": "1000", "direction": "DEBIT", "amount_cents": 1200, "currency": "EUR"},
                {"account_code": "4000", "direction": "CREDIT", "amount_cents": 1000, "currency": "EUR"},
                {"account_code": "2100", "direction": "CREDIT", "amount_cents": 200, "currency": "EUR"},
                {"account_code": "1001", "direction": "DEBIT", "amount_cents": 5000, "currency": "NOK"},
                {"account_code": "4001", "direction": "CREDIT", "amount_cents": 5000, "currency": "NOK"},
            ],
        }
        rows1, alerts1 = tracker.process_payload(p1)
        self.assertEqual(alerts1, [])
        self.assertEqual(len(rows1), 2)
        self.assertEqual(rows1[0]["currency"], "EUR")
        self.assertEqual(rows1[0]["currency_rank"], 1)
        self.assertEqual(rows1[0]["total_debit_cents"], 1200)
        self.assertEqual(rows1[0]["total_credit_cents"], 1200)
        self.assertEqual(rows1[0]["line_count"], 3)
        self.assertEqual(rows1[1]["currency"], "NOK")
        self.assertEqual(rows1[1]["currency_rank"], 2)
        self.assertEqual(rows1[1]["total_debit_cents"], 5000)
        self.assertEqual(rows1[1]["line_count"], 2)

        # Sequence gap (seq=3 instead of 2) and tampered entry_hash must emit integrity alerts
        ts3 = "2026-12-18T00:00:02.000000Z"
        p3 = {
            "seq": 3,
            "idempotency_key": "gap-3",
            "source_service": "billing",
            "correlation_id": "c-3",
            "prev_hash": h1,
            "entry_hash": "f" * 64,
            "canonical_json": '{"seq":3}',
            "timestamp_utc": ts3,
            "lines": [
                {"account_code": "1000", "direction": "DEBIT", "amount_cents": 100, "currency": "USD"},
                {"account_code": "4000", "direction": "CREDIT", "amount_cents": 100, "currency": "USD"},
            ],
        }
        _rows3, alerts3 = tracker.process_payload(p3)
        alert_types = {a["alert_type"] for a in alerts3}
        self.assertIn("SEQUENCE_GAP", alert_types)
        self.assertIn("ENTRY_HASH_MISMATCH", alert_types)

    def test_clickhouse_insert_url_and_json_each_row_post(self) -> None:
        url = sink.build_insert_url("http://127.0.0.1:8123/")
        self.assertEqual(
            url,
            "http://127.0.0.1:8123/?query=INSERT+INTO+veriledger_audit_raw+FORMAT+JSONEachRow&date_time_input_format=best_effort",
        )

        captured: dict[str, object] = {}

        class FakeResponse:
            status = 200

            def __enter__(self) -> "FakeResponse":
                return self

            def __exit__(self, *_args: object) -> None:
                return None

            def read(self) -> bytes:
                return b""

        def fake_urlopen(req, timeout=10.0):
            captured["url"] = req.full_url
            captured["method"] = req.get_method()
            captured["body"] = req.data.decode("utf-8")
            captured["timeout"] = timeout
            return FakeResponse()

        rows = [{"seq": 1, "currency": "NOK"}, {"seq": 2, "currency": "EUR"}]
        with patch("urllib.request.urlopen", side_effect=fake_urlopen):
            sink.post_json_each_row("http://127.0.0.1:8123", "veriledger_audit_raw", rows)

        self.assertEqual(captured["url"], url)
        self.assertEqual(captured["method"], "POST")
        lines = str(captured["body"]).strip().splitlines()
        self.assertEqual(len(lines), 2)
        self.assertEqual(json.loads(lines[0]), {"seq": 1, "currency": "NOK"})
        self.assertEqual(json.loads(lines[1]), {"seq": 2, "currency": "EUR"})


if __name__ == "__main__":
    unittest.main()
