-- VeriLedger PostgreSQL Schema & Trigger Enforcement (0001_init.sql)

CREATE TABLE IF NOT EXISTS ledger_state (
    id INT PRIMARY KEY DEFAULT 1 CHECK (id = 1),
    head_seq BIGINT NOT NULL DEFAULT 0,
    head_hash CHAR(64) NOT NULL DEFAULT '0000000000000000000000000000000000000000000000000000000000000000'
);

INSERT INTO ledger_state (id, head_seq, head_hash)
VALUES (1, 0, repeat('0', 64))
ON CONFLICT (id) DO NOTHING;

CREATE TABLE IF NOT EXISTS audit_entries (
    seq BIGINT PRIMARY KEY CHECK (seq >= 1),
    idempotency_key TEXT NOT NULL UNIQUE,
    request_hash CHAR(64) NOT NULL,
    source_service TEXT NOT NULL,
    correlation_id TEXT NOT NULL,
    prev_hash CHAR(64) NOT NULL,
    entry_hash CHAR(64) NOT NULL UNIQUE,
    canonical_json TEXT NOT NULL,
    timestamp_utc TEXT NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TABLE IF NOT EXISTS audit_lines (
    id BIGSERIAL PRIMARY KEY,
    entry_seq BIGINT NOT NULL REFERENCES audit_entries(seq),
    line_index INT NOT NULL CHECK (line_index >= 0),
    account_code TEXT NOT NULL,
    direction TEXT NOT NULL CHECK (direction IN ('DEBIT', 'CREDIT')),
    amount_cents BIGINT NOT NULL CHECK (amount_cents > 0),
    currency CHAR(3) NOT NULL,
    CONSTRAINT uq_audit_line UNIQUE (entry_seq, line_index)
);

CREATE INDEX IF NOT EXISTS idx_audit_lines_entry_seq ON audit_lines(entry_seq);

CREATE TABLE IF NOT EXISTS tamper_backups (
    seq BIGINT PRIMARY KEY REFERENCES audit_entries(seq),
    canonical_json TEXT NOT NULL,
    entry_hash CHAR(64) NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TABLE IF NOT EXISTS veriledger_outbox_events (
    id BIGSERIAL PRIMARY KEY,
    entry_seq BIGINT NOT NULL UNIQUE REFERENCES audit_entries(seq),
    topic TEXT NOT NULL,
    event_type TEXT NOT NULL DEFAULT 'ledger.entry.appended',
    payload JSONB NOT NULL,
    status TEXT NOT NULL DEFAULT 'PENDING' CHECK (status IN ('PENDING', 'PUBLISHED', 'DEAD_LETTER')),
    attempts INTEGER NOT NULL DEFAULT 0 CHECK (attempts >= 0),
    next_attempt_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    kafka_offset BIGINT,
    published_at TIMESTAMPTZ,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX IF NOT EXISTS idx_veriledger_outbox_pending
    ON veriledger_outbox_events (next_attempt_at, entry_seq)
    WHERE status = 'PENDING';
CREATE INDEX IF NOT EXISTS idx_veriledger_outbox_kafka_offset
    ON veriledger_outbox_events (kafka_offset)
    WHERE kafka_offset IS NOT NULL;

CREATE TABLE IF NOT EXISTS otel_spans (
    seq_id BIGSERIAL PRIMARY KEY,
    trace_id TEXT NOT NULL,
    span_id TEXT NOT NULL,
    parent_span_id TEXT NOT NULL DEFAULT '',
    name TEXT NOT NULL,
    service_name TEXT NOT NULL,
    status_code TEXT NOT NULL DEFAULT 'OK',
    attributes JSONB NOT NULL DEFAULT '{}'::jsonb,
    start_time_ns BIGINT NOT NULL,
    duration_ns BIGINT NOT NULL CHECK (duration_ns >= 0),
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

CREATE INDEX IF NOT EXISTS idx_otel_spans_trace
    ON otel_spans (trace_id, start_time_ns);
CREATE UNIQUE INDEX IF NOT EXISTS uq_otel_spans_trace_span
    ON otel_spans (trace_id, span_id);

CREATE OR REPLACE FUNCTION enforce_otel_spans_ring_buffer()
RETURNS TRIGGER
LANGUAGE plpgsql
AS $$
DECLARE
    cutoff_seq_id BIGINT;
BEGIN
    SELECT seq_id
    INTO cutoff_seq_id
    FROM otel_spans
    ORDER BY seq_id DESC
    OFFSET 5000
    LIMIT 1;

    IF cutoff_seq_id IS NOT NULL THEN
        DELETE FROM otel_spans WHERE seq_id <= cutoff_seq_id;
    END IF;

    RETURN NULL;
END;
$$;

DROP TRIGGER IF EXISTS trg_otel_spans_ring_buffer ON otel_spans;
CREATE TRIGGER trg_otel_spans_ring_buffer
    AFTER INSERT ON otel_spans
    FOR EACH STATEMENT
    EXECUTE FUNCTION enforce_otel_spans_ring_buffer();

-- Double-entry enforcement trigger (DEFERRABLE INITIALLY DEFERRED)
CREATE OR REPLACE FUNCTION fn_enforce_double_entry()
RETURNS TRIGGER
LANGUAGE plpgsql
AS $$
DECLARE
    target_seq BIGINT;
    line_cnt INT;
    rec RECORD;
    max_i64 CONSTANT NUMERIC := 9223372036854775807;
BEGIN
    IF TG_TABLE_NAME = 'audit_entries' THEN
        target_seq := NEW.seq;
    ELSE
        target_seq := NEW.entry_seq;
    END IF;

    SELECT COUNT(*) INTO line_cnt
    FROM audit_lines
    WHERE entry_seq = target_seq;

    IF line_cnt < 2 THEN
        RAISE EXCEPTION 'double-entry violation for seq %: expected >= 2 lines, got %', target_seq, line_cnt
            USING ERRCODE = 'P0001';
    END IF;

    FOR rec IN
        SELECT
            currency,
            SUM(CASE WHEN direction = 'DEBIT' THEN amount_cents::NUMERIC ELSE 0 END) AS debit_sum,
            SUM(CASE WHEN direction = 'CREDIT' THEN amount_cents::NUMERIC ELSE 0 END) AS credit_sum
        FROM audit_lines
        WHERE entry_seq = target_seq
        GROUP BY currency
    LOOP
        IF rec.debit_sum > max_i64 OR rec.credit_sum > max_i64 THEN
            RAISE EXCEPTION 'integer overflow for seq % currency %', target_seq, rec.currency
                USING ERRCODE = 'P0001';
        END IF;
        IF rec.debit_sum <= 0 OR rec.debit_sum <> rec.credit_sum THEN
            RAISE EXCEPTION 'unbalanced entry for seq % currency %: debits=% credits=%',
                target_seq, rec.currency, rec.debit_sum, rec.credit_sum
                USING ERRCODE = 'P0001';
        END IF;
    END LOOP;

    RETURN NULL;
END;
$$;

DROP TRIGGER IF EXISTS trg_enforce_double_entry_entries ON audit_entries;
CREATE CONSTRAINT TRIGGER trg_enforce_double_entry_entries
    AFTER INSERT ON audit_entries
    DEFERRABLE INITIALLY DEFERRED
    FOR EACH ROW
    EXECUTE FUNCTION fn_enforce_double_entry();

DROP TRIGGER IF EXISTS trg_enforce_double_entry_lines ON audit_lines;
CREATE CONSTRAINT TRIGGER trg_enforce_double_entry_lines
    AFTER INSERT ON audit_lines
    DEFERRABLE INITIALLY DEFERRED
    FOR EACH ROW
    EXECUTE FUNCTION fn_enforce_double_entry();

-- Append-only immutability trigger (gated only by transaction-local sandbox tamper toggle)
CREATE OR REPLACE FUNCTION fn_audit_entries_immutable()
RETURNS TRIGGER
LANGUAGE plpgsql
AS $$
BEGIN
    IF COALESCE(current_setting('veriledger.sandbox_tamper_mode', true), '') = 'on' THEN
        IF TG_OP = 'DELETE' THEN
            RETURN OLD;
        END IF;
        RETURN NEW;
    END IF;
    RAISE EXCEPTION 'audit_entries is append-only' USING ERRCODE = 'P0001';
END;
$$;

DROP TRIGGER IF EXISTS trg_audit_entries_immutable ON audit_entries;
CREATE TRIGGER trg_audit_entries_immutable
    BEFORE UPDATE OR DELETE ON audit_entries
    FOR EACH ROW
    EXECUTE FUNCTION fn_audit_entries_immutable();

DROP TRIGGER IF EXISTS trg_audit_lines_immutable ON audit_lines;
CREATE TRIGGER trg_audit_lines_immutable
    BEFORE UPDATE OR DELETE ON audit_lines
    FOR EACH ROW
    EXECUTE FUNCTION fn_audit_entries_immutable();
