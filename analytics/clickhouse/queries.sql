-- 1. Hourly volume and double-entry parity check
SELECT
    toStartOfHour(timestamp_utc) AS hour,
    source_service,
    currency,
    uniqExact(seq) AS distinct_entries,
    count() AS posting_count,
    sum(total_debit_cents) AS sum_debit_cents,
    sum(total_credit_cents) AS sum_credit_cents,
    sum(total_debit_cents) - sum(total_credit_cents) AS imbalance_cents
FROM veriledger_audit_raw
GROUP BY hour, source_service, currency
ORDER BY hour DESC, source_service, currency;

-- 2. Materialized View hourly rollup verification
SELECT
    hour,
    source_service,
    currency,
    sum(distinct_entry_count) AS distinct_entries,
    sum(posting_count) AS total_postings,
    sum(sum_debit_cents) AS total_debit_cents,
    sum(sum_credit_cents) AS total_credit_cents,
    sum(sum_debit_cents) - sum(sum_credit_cents) AS imbalance_cents
FROM veriledger_currency_hourly
GROUP BY hour, source_service, currency
ORDER BY hour DESC, source_service, currency;

-- 3. Ingest latency percentiles (p95 / p99 in milliseconds)
SELECT
    source_service,
    count() AS postings,
    quantileExact(0.50)(dateDiff('millisecond', timestamp_utc, ingested_at)) AS p50_lag_ms,
    quantileExact(0.95)(dateDiff('millisecond', timestamp_utc, ingested_at)) AS p95_lag_ms,
    quantileExact(0.99)(dateDiff('millisecond', timestamp_utc, ingested_at)) AS p99_lag_ms
FROM veriledger_audit_raw
GROUP BY source_service
ORDER BY source_service;

-- 4. Sequence continuity verification (max - min + 1 == uniqExact(seq))
SELECT
    min(seq) AS min_seq,
    max(seq) AS max_seq,
    uniqExact(seq) AS unique_seqs,
    if(count() = 0, 1, toUInt8(max(seq) - min(seq) + 1 = uniqExact(seq))) AS sequence_contiguous
FROM veriledger_audit_raw;
