# ADR 0002: Transactional Outbox Relay and Neon-to-Kafka Tail Re-Hydrator

- **Status:** Accepted
- **Date:** 2026-12-17

## Context

Publishing ledger events directly to Kafka inside or immediately after a database commit creates a dual-write hazard: a process crash, timeout, or broker outage between the PostgreSQL commit and the Kafka `produce` call leaves the database and event stream out of sync.

In addition, free-tier or ephemeral Kafka clusters (such as Aiven Free with aggressive idle timeouts/retention caps or recreated sandbox brokers) can reset a topic back to `high_watermark == 0` while the primary PostgreSQL database still holds committed `audit_entries`. Without recovery, Kafka consumers attach to an empty topic and miss recent ledger history, or naive replay risks duplicating rows in PostgreSQL.

## Decision

### 1. Transactional `veriledger_outbox_events` Table with Authoritative DB Poller

- **Atomic commit (`src/storage/postgres.rs`, `migrations/0001_init.sql`):** Every `append_entry` transaction inserts into `veriledger_outbox_events` (`entry_seq`, `topic`, `event_type = 'ledger.entry.appended'`, `payload` JSONB, `status = 'PENDING'`) atomically alongside `audit_entries`, `audit_lines`, and `ledger_state`. Tamper simulation (`simulate_tamper`) writes zero outbox events.
- **Authoritative sequential relay (`src/kafka/producer.rs`):** `OutboxRelay` queries `SELECT id, entry_seq, topic, payload FROM veriledger_outbox_events WHERE status = 'PENDING' ORDER BY entry_seq ASC LIMIT 50` (backed by partial index `idx_veriledger_outbox_pending`), encodes each payload with Karapace wire framing, publishes to Kafka, and updates `status = 'PUBLISHED'`, `kafka_offset`, and `published_at`.
- **Coalesced wakeup + fallback poll:** `AppState::append_entry` signals `tokio::sync::Notify::notify_one()` on new non-idempotent commits for low-latency dispatch, while a `500ms` periodic ticker ensures any `PENDING` row is picked up even if notifications coalesce under burst load or after a restart.

### 2. Startup and Heartbeat Tail-50 Re-Hydrator

- **Trigger condition (`src/kafka/rehydrator.rs`):** On startup (while `AppReadiness` is `WarmingUp { phase: "rehydrating" }` and HTTP `/healthz` + `/api/snapshot` return `202 Accepted` with `Cache-Control: no-store`) and on a `60s` background heartbeat, `rehydrate_tail_if_empty` compares `broker.high_watermark(topic)` against `store.count_entries()`.
- **Bounded tail replay (`TAIL_REHYDRATE_COUNT = 50`):** When `high_watermark == 0 && entry_count > 0`:
  1. `prepare_rehydration` computes `rehydrate_start_seq = max(1, head_seq - 49)`.
  2. It clears stale prior-generation Kafka offsets (`UPDATE veriledger_outbox_events SET kafka_offset = NULL WHERE entry_seq < $1`) so historical rows from an earlier wiped topic never collide on `kafka_offset` with newly re-hydrated offsets `0..49`.
  3. It reads the tail `<= 50` entries (`ORDER BY seq DESC LIMIT 50`, reversed to `seq ASC`) and republishes each record idempotently with key `seq.to_string()` and headers (`idempotency_key`, `entry_hash`, `traceparent`), updating `veriledger_outbox_events.kafka_offset` and `published_at`.
  4. It records a `kafka.tail_rehydrate` span without inserting into `audit_entries` or modifying `prev_hash`/`entry_hash`.

## Consequences

- **Positive:** Eliminates PostgreSQL/Kafka dual-write divergence, survives Kafka broker wipes cleanly without duplicating ledger rows or breaking the Merkle chain, and keeps replay by Kafka offset (`GET /api/v1/replay?from_offset=...&to_offset=...`) strictly scoped to current-generation records (`kafka_offset IS NOT NULL`).
- **Tradeoff:** Tail re-hydration caps automatic Kafka repopulation at the latest `50` entries to bound cold-start latency and free-tier broker storage; full genesis-to-head replay remains available via sequence range (`?from_seq=1&to_seq=...`).
