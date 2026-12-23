CREATE TABLE IF NOT EXISTS veriledger_audit_raw (
    seq UInt64,
    currency_rank UInt16,
    idempotency_key String,
    source_service LowCardinality(String),
    correlation_id String,
    prev_hash FixedString(64),
    entry_hash FixedString(64),
    currency LowCardinality(String),
    total_debit_cents Int64,
    total_credit_cents Int64,
    line_count UInt32,
    timestamp_utc DateTime64(3, 'UTC'),
    traceparent String,
    ingested_at DateTime64(3, 'UTC') DEFAULT now64(3)
)
ENGINE = MergeTree()
PARTITION BY toYYYYMM(ingested_at)
ORDER BY (source_service, seq, currency);

CREATE TABLE IF NOT EXISTS veriledger_currency_hourly (
    hour DateTime('UTC'),
    source_service LowCardinality(String),
    currency LowCardinality(String),
    posting_count UInt64,
    distinct_entry_count UInt64,
    sum_debit_cents Int64,
    sum_credit_cents Int64
)
ENGINE = SummingMergeTree((posting_count, distinct_entry_count, sum_debit_cents, sum_credit_cents))
PARTITION BY toYYYYMM(hour)
ORDER BY (hour, source_service, currency);

CREATE MATERIALIZED VIEW IF NOT EXISTS veriledger_currency_hourly_mv
TO veriledger_currency_hourly
AS
SELECT
    toStartOfHour(timestamp_utc) AS hour,
    source_service,
    currency,
    toUInt64(1) AS posting_count,
    toUInt64(currency_rank = 1) AS distinct_entry_count,
    total_debit_cents AS sum_debit_cents,
    total_credit_cents AS sum_credit_cents
FROM veriledger_audit_raw;

CREATE TABLE IF NOT EXISTS veriledger_integrity_alerts (
    seq UInt64,
    expected_seq UInt64,
    alert_type LowCardinality(String),
    expected_hash String,
    actual_hash String,
    details String,
    detected_at DateTime64(3, 'UTC') DEFAULT now64(3)
)
ENGINE = MergeTree()
PARTITION BY toYYYYMM(detected_at)
ORDER BY (detected_at, seq);
