# ADR 0002: Transactional Outbox Relay and Neon-to-Kafka Tail Re-Hydrator

- **Status:** Accepted
- **Date:** 2026-12-17

## Context

Publishing ledger events directly to Kafka inside or immediately after a database commit creates a dual-write hazard: a process crash, timeout, or broker outage between the PostgreSQL commit and the Kafka `produce` call leaves the database and event stream out of sync.

In addition, managed serverless or short-retention Kafka clusters (for example, 1-day time-retention windows on free serverless tiers or recreated sandbox topics) can leave a partition with zero retained records while the primary PostgreSQL database still holds committed `audit_entries`. Specifically, a wiped/recreated topic resets `earliest_offset == high_watermark == 0`, whereas time-retention expiration advances `earliest_offset` up to `high_watermark` (`high_watermark - earliest_offset == 0` with `high_watermark > 0`). Without retention-aware recovery, Kafka consumers attach to an empty stream and miss recent ledger history, or naive replay risks duplicating rows in PostgreSQL.

## Decision

### 1. Transactional `veriledger_outbox_events` Table with Authoritative DB Poller

- **Atomic commit (`src/storage/postgres.rs`, `migrations/0001_init.sql`):** Every `append_entry` transaction inserts into `veriledger_outbox_events` (`entry_seq`, `topic`, `event_type = 'ledger.entry.appended'`, `payload` JSONB, `status = 'PENDING'`) atomically alongside `audit_entries`, `audit_lines`, and `ledger_state`. Tamper simulation (`simulate_tamper`) writes zero outbox events.
- **Authoritative sequential relay (`src/kafka/producer.rs`):** `OutboxRelay` queries `SELECT id, entry_seq, topic, payload FROM veriledger_outbox_events WHERE status = 'PENDING' ORDER BY entry_seq ASC LIMIT 50` (backed by partial index `idx_veriledger_outbox_pending`), encodes each payload with Karapace wire framing, publishes to Kafka, and updates `status = 'PUBLISHED'`, `kafka_offset`, and `published_at`.
- **Coalesced wakeup + fallback poll:** `AppState::append_entry` signals `tokio::sync::Notify::notify_one()` on new non-idempotent commits for low-latency dispatch, while a `500ms` periodic ticker ensures any `PENDING` row is picked up even if notifications coalesce under burst load or after a restart.

### 2. Startup and Heartbeat Tail-50 Re-Hydrator

- **Trigger condition (`src/kafka/rehydrator.rs`, `src/kafka/producer.rs`):** On startup (while `AppReadiness` is `WarmingUp { phase: "rehydrating" }` and HTTP `/healthz` + `/api/snapshot` return `202 Accepted` with `Cache-Control: no-store`), immediately upon a degraded -> connected broker recovery in `OutboxRelay` (when pending outbox rows fit within the tail-50 window), and on a `60s` background heartbeat, `rehydrate_tail_if_empty` checks `broker.earliest_offset(topic)` (`OffsetAt::Earliest`) and `broker.high_watermark(topic)` (`OffsetAt::Latest`) against `store.count_entries()`. When the broker is in degraded mode (`broker.is_degraded()`), rehydration attempts a cooldown-gated reconnect and returns cleanly without blocking readiness.
- **Bounded tail replay (`TAIL_REHYDRATE_COUNT = 50`):** When `retained_records = high_watermark.saturating_sub(earliest_offset) == 0` and `entry_count > 0` (covering both freshly wiped topics at offset `0` and 1-day retention expirations where `earliest_offset == high_watermark > 0`):
  1. `prepare_rehydration` computes `rehydrate_start_seq = max(1, head_seq - 49)`.
  2. It clears stale prior-generation Kafka offsets (`UPDATE veriledger_outbox_events SET kafka_offset = NULL`) so expired or wiped offsets never collide with newly re-hydrated offsets.
  3. It reads the tail `<= 50` entries (`ORDER BY seq DESC LIMIT 50`, reversed to `seq ASC`), resets their outbox rows to `PENDING`, and republishes each record idempotently with key `seq.to_string()` and headers (`idempotency_key`, `entry_hash`, `traceparent`), updating `veriledger_outbox_events.kafka_offset` and `published_at`.
  4. It records a `kafka.tail_rehydrate` span (including `earliest_offset` and `high_watermark`) without inserting into `audit_entries` or modifying `prev_hash`/`entry_hash`.

## Consequences

- **Positive:** Eliminates PostgreSQL/Kafka dual-write divergence, survives Kafka broker wipes cleanly without duplicating ledger rows or breaking the Merkle chain, and keeps replay by Kafka offset (`GET /api/v1/replay?from_offset=...&to_offset=...`) strictly scoped to current-generation records (`kafka_offset IS NOT NULL`).
- **Tradeoff:** Tail re-hydration caps automatic Kafka repopulation at the latest `50` entries to bound cold-start latency and free-tier broker storage; full genesis-to-head replay remains available via sequence range (`?from_seq=1&to_seq=...`).
