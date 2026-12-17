use std::collections::BTreeMap;
use std::time::Duration;

use async_trait::async_trait;
use chrono::Utc;
use sqlx::postgres::PgPoolOptions;
use sqlx::{PgPool, Row};

use crate::domain::accounting::{
    AccountBalance, Direction, EntryLine, fold_balances, validate_lines,
};
use crate::domain::canonical::{build_canonical_json, compute_request_hash, format_timestamp_utc};
use crate::domain::merkle::{ChainVerifier, compute_entry_hash, flip_safe_ascii_bit};
use crate::domain::{
    AppendEntryInput, AppendEntryOutput, LedgerEntry, ReplayResult, TamperResult,
    VerificationResult,
};
use crate::error::LedgerError;
use crate::storage::{LedgerStore, OutboxEventPayload, OutboxRow};
use crate::telemetry::ring_buffer::{OTEL_RING_CAPACITY, SpanRecord};

pub struct PostgresStore {
    pool: PgPool,
}

impl PostgresStore {
    pub async fn connect(database_url: &str) -> Result<Self, LedgerError> {
        let pool = PgPoolOptions::new()
            .max_connections(4)
            .min_connections(0)
            .idle_timeout(Duration::from_secs(60))
            .acquire_timeout(Duration::from_secs(10))
            .connect(database_url)
            .await
            .map_err(|e| LedgerError::Storage(format!("postgres connect failed: {e}")))?;

        sqlx::migrate!("./migrations")
            .run(&pool)
            .await
            .map_err(|e| LedgerError::Storage(format!("postgres migration failed: {e}")))?;

        Ok(Self { pool })
    }

    pub fn pool(&self) -> &PgPool {
        &self.pool
    }

    async fn load_lines_for_seqs(
        &self,
        seqs: &[i64],
    ) -> Result<BTreeMap<i64, Vec<EntryLine>>, LedgerError> {
        if seqs.is_empty() {
            return Ok(BTreeMap::new());
        }
        let rows = sqlx::query(
            "SELECT entry_seq, account_code, direction, amount_cents, currency
             FROM audit_lines
             WHERE entry_seq = ANY($1)
             ORDER BY entry_seq ASC, line_index ASC",
        )
        .bind(seqs)
        .fetch_all(&self.pool)
        .await
        .map_err(|e| LedgerError::Storage(format!("failed loading audit_lines: {e}")))?;

        let mut grouped: BTreeMap<i64, Vec<EntryLine>> = BTreeMap::new();
        for row in rows {
            let entry_seq: i64 = row
                .try_get("entry_seq")
                .map_err(|e| LedgerError::Storage(e.to_string()))?;
            let account_code: String = row
                .try_get("account_code")
                .map_err(|e| LedgerError::Storage(e.to_string()))?;
            let direction_str: String = row
                .try_get("direction")
                .map_err(|e| LedgerError::Storage(e.to_string()))?;
            let amount_cents: i64 = row
                .try_get("amount_cents")
                .map_err(|e| LedgerError::Storage(e.to_string()))?;
            let currency: String = row
                .try_get("currency")
                .map_err(|e| LedgerError::Storage(e.to_string()))?;

            grouped.entry(entry_seq).or_default().push(EntryLine {
                account_code,
                direction: Direction::parse(&direction_str)?,
                amount_cents,
                currency,
            });
        }
        Ok(grouped)
    }

    async fn hydrate_entries(
        &self,
        rows: Vec<sqlx::postgres::PgRow>,
    ) -> Result<Vec<LedgerEntry>, LedgerError> {
        if rows.is_empty() {
            return Ok(Vec::new());
        }
        let mut seqs = Vec::with_capacity(rows.len());
        for row in &rows {
            let seq: i64 = row
                .try_get("seq")
                .map_err(|e| LedgerError::Storage(e.to_string()))?;
            seqs.push(seq);
        }
        let mut lines_map = self.load_lines_for_seqs(&seqs).await?;

        let mut entries = Vec::with_capacity(rows.len());
        for row in rows {
            let seq_i64: i64 = row
                .try_get("seq")
                .map_err(|e| LedgerError::Storage(e.to_string()))?;
            let canonical_json: String = row
                .try_get("canonical_json")
                .map_err(|e| LedgerError::Storage(e.to_string()))?;
            let metadata = extract_metadata(&canonical_json);
            let lines = lines_map.remove(&seq_i64).unwrap_or_default();

            entries.push(LedgerEntry {
                seq: seq_i64 as u64,
                idempotency_key: row
                    .try_get("idempotency_key")
                    .map_err(|e| LedgerError::Storage(e.to_string()))?,
                source_service: row
                    .try_get("source_service")
                    .map_err(|e| LedgerError::Storage(e.to_string()))?,
                correlation_id: row
                    .try_get("correlation_id")
                    .map_err(|e| LedgerError::Storage(e.to_string()))?,
                prev_hash: row
                    .try_get::<String, _>("prev_hash")
                    .map_err(|e| LedgerError::Storage(e.to_string()))?
                    .trim()
                    .to_string(),
                entry_hash: row
                    .try_get::<String, _>("entry_hash")
                    .map_err(|e| LedgerError::Storage(e.to_string()))?
                    .trim()
                    .to_string(),
                canonical_json,
                timestamp_utc: row
                    .try_get("timestamp_utc")
                    .map_err(|e| LedgerError::Storage(e.to_string()))?,
                lines,
                metadata,
                kafka_offset: row
                    .try_get("kafka_offset")
                    .map_err(|e| LedgerError::Storage(e.to_string()))?,
            });
        }
        Ok(entries)
    }
}

fn extract_metadata(canonical_json: &str) -> serde_json::Value {
    serde_json::from_str::<serde_json::Value>(canonical_json)
        .ok()
        .and_then(|v| v.get("metadata").cloned())
        .unwrap_or_else(|| serde_json::Value::Object(serde_json::Map::new()))
}

fn to_pg_i64(val: u64, field: &str) -> Result<i64, LedgerError> {
    i64::try_from(val).map_err(|_| LedgerError::InvalidInput(format!("{field} exceeds i64::MAX")))
}

#[async_trait]
impl LedgerStore for PostgresStore {
    async fn append_entry(
        &self,
        input: AppendEntryInput,
        topic: &str,
        traceparent: Option<&str>,
    ) -> Result<AppendEntryOutput, LedgerError> {
        if input.idempotency_key.trim().is_empty() {
            return Err(LedgerError::Validation {
                code: "MISSING_IDEMPOTENCY_KEY",
                message: "idempotency_key is required".to_string(),
            });
        }
        if input.source_service.trim().is_empty() {
            return Err(LedgerError::Validation {
                code: "MISSING_SOURCE_SERVICE",
                message: "source_service is required".to_string(),
            });
        }
        let currency_totals = validate_lines(&input.lines)?;
        let canonical_json = build_canonical_json(
            &input.idempotency_key,
            &input.source_service,
            &input.lines,
            &currency_totals,
            &input.metadata,
        )?;
        let request_hash = compute_request_hash(
            &input.source_service,
            &input.correlation_id,
            &input.lines,
            &input.metadata,
        )?;

        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|e| LedgerError::Storage(format!("begin tx failed: {e}")))?;

        // Serialize sequence assignment via ledger_state row lock
        let state_row =
            sqlx::query("SELECT head_seq, head_hash FROM ledger_state WHERE id = 1 FOR UPDATE")
                .fetch_one(&mut *tx)
                .await
                .map_err(|e| LedgerError::Storage(format!("lock ledger_state failed: {e}")))?;

        // Idempotency check inside locked tx
        if let Some(existing) = sqlx::query(
            "SELECT e.seq, e.idempotency_key, e.request_hash, e.source_service, e.correlation_id,
                    e.prev_hash, e.entry_hash, e.canonical_json, e.timestamp_utc, o.kafka_offset
             FROM audit_entries e
             LEFT JOIN veriledger_outbox_events o ON o.entry_seq = e.seq
             WHERE e.idempotency_key = $1",
        )
        .bind(&input.idempotency_key)
        .fetch_optional(&mut *tx)
        .await
        .map_err(|e| LedgerError::Storage(format!("idempotency lookup failed: {e}")))?
        {
            let existing_req_hash: String = existing
                .try_get::<String, _>("request_hash")
                .map_err(|e| LedgerError::Storage(e.to_string()))?;
            if existing_req_hash.trim() != request_hash {
                return Err(LedgerError::IdempotencyConflict {
                    idempotency_key: input.idempotency_key,
                });
            }
            let seq_i64: i64 = existing
                .try_get("seq")
                .map_err(|e| LedgerError::Storage(e.to_string()))?;
            tx.rollback()
                .await
                .map_err(|e| LedgerError::Storage(e.to_string()))?;
            let entry = self.get_entry(seq_i64 as u64).await?;
            return Ok(AppendEntryOutput {
                entry,
                idempotent_replay: true,
            });
        }

        let tamper_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM tamper_backups")
            .fetch_one(&mut *tx)
            .await
            .map_err(|e| LedgerError::Storage(format!("tamper check failed: {e}")))?;
        if tamper_count > 0 {
            return Err(LedgerError::TamperActive);
        }

        let head_seq: i64 = state_row
            .try_get("head_seq")
            .map_err(|e| LedgerError::Storage(e.to_string()))?;
        let head_hash: String = state_row
            .try_get::<String, _>("head_hash")
            .map_err(|e| LedgerError::Storage(e.to_string()))?
            .trim()
            .to_string();

        let seq_i64 = head_seq
            .checked_add(1)
            .ok_or_else(|| LedgerError::IntegerOverflow {
                currency: "SEQ".to_string(),
            })?;
        let seq = u64::try_from(seq_i64).map_err(|_| LedgerError::IntegerOverflow {
            currency: "SEQ".to_string(),
        })?;
        let prev_hash = head_hash;
        let timestamp_utc = format_timestamp_utc(Utc::now());
        let entry_hash = compute_entry_hash(&prev_hash, seq, &canonical_json, &timestamp_utc);

        sqlx::query(
            "INSERT INTO audit_entries
             (seq, idempotency_key, request_hash, source_service, correlation_id, prev_hash, entry_hash, canonical_json, timestamp_utc)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)",
        )
        .bind(seq_i64)
        .bind(&input.idempotency_key)
        .bind(&request_hash)
        .bind(&input.source_service)
        .bind(&input.correlation_id)
        .bind(&prev_hash)
        .bind(&entry_hash)
        .bind(&canonical_json)
        .bind(&timestamp_utc)
        .execute(&mut *tx)
        .await
        .map_err(|e| LedgerError::Storage(format!("insert audit_entries failed: {e}")))?;

        for (idx, line) in input.lines.iter().enumerate() {
            let line_idx = i32::try_from(idx)
                .map_err(|_| LedgerError::InvalidInput("too many entry lines".to_string()))?;
            sqlx::query(
                "INSERT INTO audit_lines (entry_seq, line_index, account_code, direction, amount_cents, currency)
                 VALUES ($1, $2, $3, $4, $5, $6)",
            )
            .bind(seq_i64)
            .bind(line_idx)
            .bind(&line.account_code)
            .bind(line.direction.as_str())
            .bind(line.amount_cents)
            .bind(&line.currency)
            .execute(&mut *tx)
            .await
            .map_err(|e| LedgerError::Storage(format!("insert audit_lines failed: {e}")))?;
        }

        sqlx::query("UPDATE ledger_state SET head_seq = $1, head_hash = $2 WHERE id = 1")
            .bind(seq_i64)
            .bind(&entry_hash)
            .execute(&mut *tx)
            .await
            .map_err(|e| LedgerError::Storage(format!("update ledger_state failed: {e}")))?;

        let outbox_payload = OutboxEventPayload {
            seq,
            idempotency_key: input.idempotency_key.clone(),
            source_service: input.source_service.clone(),
            correlation_id: input.correlation_id.clone(),
            prev_hash: prev_hash.clone(),
            entry_hash: entry_hash.clone(),
            canonical_json: canonical_json.clone(),
            timestamp_utc: timestamp_utc.clone(),
            lines: input.lines.clone(),
            metadata: input.metadata.clone(),
            traceparent: traceparent.map(|s| s.to_string()),
        };
        let payload_json = serde_json::to_value(&outbox_payload)
            .map_err(|e| LedgerError::Storage(format!("outbox json encode failed: {e}")))?;

        sqlx::query(
            "INSERT INTO veriledger_outbox_events (entry_seq, topic, event_type, payload, status)
             VALUES ($1, $2, 'ledger.entry.appended', $3, 'PENDING')",
        )
        .bind(seq_i64)
        .bind(topic)
        .bind(payload_json)
        .execute(&mut *tx)
        .await
        .map_err(|e| {
            LedgerError::Storage(format!("insert veriledger_outbox_events failed: {e}"))
        })?;

        tx.commit()
            .await
            .map_err(|e| LedgerError::Storage(format!("commit tx failed: {e}")))?;

        Ok(AppendEntryOutput {
            entry: LedgerEntry {
                seq,
                idempotency_key: input.idempotency_key,
                source_service: input.source_service,
                correlation_id: input.correlation_id,
                prev_hash,
                entry_hash,
                canonical_json,
                timestamp_utc,
                lines: input.lines,
                metadata: input.metadata,
                kafka_offset: None,
            },
            idempotent_replay: false,
        })
    }

    async fn get_entry(&self, seq: u64) -> Result<LedgerEntry, LedgerError> {
        let seq_i64 = to_pg_i64(seq, "seq")?;
        let rows = sqlx::query(
            "SELECT e.seq, e.idempotency_key, e.source_service, e.correlation_id,
                    e.prev_hash, e.entry_hash, e.canonical_json, e.timestamp_utc, o.kafka_offset
             FROM audit_entries e
             LEFT JOIN veriledger_outbox_events o ON o.entry_seq = e.seq
             WHERE e.seq = $1",
        )
        .bind(seq_i64)
        .fetch_all(&self.pool)
        .await
        .map_err(|e| LedgerError::Storage(format!("get_entry failed: {e}")))?;

        let mut hydrated = self.hydrate_entries(rows).await?;
        hydrated
            .pop()
            .ok_or_else(|| LedgerError::NotFound(format!("entry seq {seq} not found")))
    }

    async fn list_entries(
        &self,
        limit: usize,
        before_seq: Option<u64>,
    ) -> Result<(Vec<LedgerEntry>, u64), LedgerError> {
        let cap = limit.clamp(1, 200) as i64;
        let (head_seq, _) = self.head_state().await?;

        let rows = if let Some(before) = before_seq {
            let before_i64 = to_pg_i64(before, "before_seq")?;
            sqlx::query(
                "SELECT e.seq, e.idempotency_key, e.source_service, e.correlation_id,
                        e.prev_hash, e.entry_hash, e.canonical_json, e.timestamp_utc, o.kafka_offset
                 FROM audit_entries e
                 LEFT JOIN veriledger_outbox_events o ON o.entry_seq = e.seq
                 WHERE e.seq < $1
                 ORDER BY e.seq DESC
                 LIMIT $2",
            )
            .bind(before_i64)
            .bind(cap)
            .fetch_all(&self.pool)
            .await
        } else {
            sqlx::query(
                "SELECT e.seq, e.idempotency_key, e.source_service, e.correlation_id,
                        e.prev_hash, e.entry_hash, e.canonical_json, e.timestamp_utc, o.kafka_offset
                 FROM audit_entries e
                 LEFT JOIN veriledger_outbox_events o ON o.entry_seq = e.seq
                 ORDER BY e.seq DESC
                 LIMIT $1",
            )
            .bind(cap)
            .fetch_all(&self.pool)
            .await
        }
        .map_err(|e| LedgerError::Storage(format!("list_entries failed: {e}")))?;

        let entries = self.hydrate_entries(rows).await?;
        Ok((entries, head_seq))
    }

    /// Streams `audit_entries` in 500-row keyset-paginated chunks (`WHERE seq > $1 ORDER BY seq ASC LIMIT 500`)
    /// so verification memory stays O(1) regardless of ledger depth.
    async fn verify_chain(&self) -> Result<VerificationResult, LedgerError> {
        let mut verifier = ChainVerifier::new();
        let mut cursor_seq: i64 = 0;

        loop {
            let rows = sqlx::query(
                "SELECT seq, idempotency_key, source_service, correlation_id,
                        prev_hash, entry_hash, canonical_json, timestamp_utc
                 FROM audit_entries
                 WHERE seq > $1
                 ORDER BY seq ASC
                 LIMIT 500",
            )
            .bind(cursor_seq)
            .fetch_all(&self.pool)
            .await
            .map_err(|e| LedgerError::Storage(format!("verify_chain query failed: {e}")))?;

            if rows.is_empty() {
                break;
            }

            for row in rows {
                let seq_i64: i64 = row
                    .try_get("seq")
                    .map_err(|e| LedgerError::Storage(e.to_string()))?;
                cursor_seq = seq_i64;
                let entry = LedgerEntry {
                    seq: seq_i64 as u64,
                    idempotency_key: row
                        .try_get("idempotency_key")
                        .map_err(|e| LedgerError::Storage(e.to_string()))?,
                    source_service: row
                        .try_get("source_service")
                        .map_err(|e| LedgerError::Storage(e.to_string()))?,
                    correlation_id: row
                        .try_get("correlation_id")
                        .map_err(|e| LedgerError::Storage(e.to_string()))?,
                    prev_hash: row
                        .try_get::<String, _>("prev_hash")
                        .map_err(|e| LedgerError::Storage(e.to_string()))?
                        .trim()
                        .to_string(),
                    entry_hash: row
                        .try_get::<String, _>("entry_hash")
                        .map_err(|e| LedgerError::Storage(e.to_string()))?
                        .trim()
                        .to_string(),
                    canonical_json: row
                        .try_get("canonical_json")
                        .map_err(|e| LedgerError::Storage(e.to_string()))?,
                    timestamp_utc: row
                        .try_get("timestamp_utc")
                        .map_err(|e| LedgerError::Storage(e.to_string()))?,
                    lines: Vec::new(),
                    metadata: serde_json::Value::Null,
                    kafka_offset: None,
                };
                if let Some(failure) = verifier.step(&entry) {
                    return Ok(failure);
                }
            }
        }

        Ok(verifier.finish())
    }

    async fn simulate_tamper(&self, target_seq: Option<u64>) -> Result<TamperResult, LedgerError> {
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|e| LedgerError::Storage(format!("tamper tx begin failed: {e}")))?;

        let head_seq: i64 =
            sqlx::query_scalar("SELECT head_seq FROM ledger_state WHERE id = 1 FOR UPDATE")
                .fetch_one(&mut *tx)
                .await
                .map_err(|e| LedgerError::Storage(format!("tamper lock failed: {e}")))?;

        if head_seq == 0 {
            return Err(LedgerError::EmptyLedger);
        }

        let seq_i64 = match target_seq {
            Some(s) => to_pg_i64(s, "target_seq")?,
            None => head_seq,
        };
        let row =
            sqlx::query("SELECT canonical_json, entry_hash FROM audit_entries WHERE seq = $1")
                .bind(seq_i64)
                .fetch_optional(&mut *tx)
                .await
                .map_err(|e| LedgerError::Storage(e.to_string()))?
                .ok_or_else(|| LedgerError::NotFound(format!("entry seq {seq_i64} not found")))?;

        let orig_json: String = row
            .try_get("canonical_json")
            .map_err(|e| LedgerError::Storage(e.to_string()))?;
        let orig_hash: String = row
            .try_get::<String, _>("entry_hash")
            .map_err(|e| LedgerError::Storage(e.to_string()))?
            .trim()
            .to_string();

        sqlx::query(
            "INSERT INTO tamper_backups (seq, canonical_json, entry_hash)
             VALUES ($1, $2, $3)
             ON CONFLICT (seq) DO NOTHING",
        )
        .bind(seq_i64)
        .bind(&orig_json)
        .bind(&orig_hash)
        .execute(&mut *tx)
        .await
        .map_err(|e| LedgerError::Storage(format!("insert tamper_backups failed: {e}")))?;

        let (mutated, before_snippet, after_snippet) = flip_safe_ascii_bit(&orig_json)?;

        sqlx::query("SET LOCAL veriledger.sandbox_tamper_mode = 'on'")
            .execute(&mut *tx)
            .await
            .map_err(|e| LedgerError::Storage(format!("set tamper mode failed: {e}")))?;

        sqlx::query("UPDATE audit_entries SET canonical_json = $1 WHERE seq = $2")
            .bind(&mutated)
            .bind(seq_i64)
            .execute(&mut *tx)
            .await
            .map_err(|e| LedgerError::Storage(format!("tamper update failed: {e}")))?;

        tx.commit()
            .await
            .map_err(|e| LedgerError::Storage(format!("tamper commit failed: {e}")))?;

        Ok(TamperResult {
            tampered_seq: seq_i64 as u64,
            before_snippet,
            after_snippet,
        })
    }

    async fn reset_tamper(&self) -> Result<VerificationResult, LedgerError> {
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|e| LedgerError::Storage(format!("reset tx begin failed: {e}")))?;

        sqlx::query("SET LOCAL veriledger.sandbox_tamper_mode = 'on'")
            .execute(&mut *tx)
            .await
            .map_err(|e| LedgerError::Storage(format!("set tamper mode failed: {e}")))?;

        sqlx::query(
            "UPDATE audit_entries e
             SET canonical_json = b.canonical_json,
                 entry_hash = b.entry_hash
             FROM tamper_backups b
             WHERE e.seq = b.seq",
        )
        .execute(&mut *tx)
        .await
        .map_err(|e| LedgerError::Storage(format!("restore tamper_backups failed: {e}")))?;

        sqlx::query("DELETE FROM tamper_backups")
            .execute(&mut *tx)
            .await
            .map_err(|e| LedgerError::Storage(format!("delete tamper_backups failed: {e}")))?;

        tx.commit()
            .await
            .map_err(|e| LedgerError::Storage(format!("reset commit failed: {e}")))?;

        self.verify_chain().await
    }

    async fn is_tamper_active(&self) -> Result<bool, LedgerError> {
        let cnt: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM tamper_backups")
            .fetch_one(&self.pool)
            .await
            .map_err(|e| LedgerError::Storage(format!("tamper_backups count failed: {e}")))?;
        Ok(cnt > 0)
    }

    async fn head_state(&self) -> Result<(u64, String), LedgerError> {
        let row = sqlx::query("SELECT head_seq, head_hash FROM ledger_state WHERE id = 1")
            .fetch_one(&self.pool)
            .await
            .map_err(|e| LedgerError::Storage(format!("head_state failed: {e}")))?;
        let seq: i64 = row
            .try_get("head_seq")
            .map_err(|e| LedgerError::Storage(e.to_string()))?;
        let hash: String = row
            .try_get::<String, _>("head_hash")
            .map_err(|e| LedgerError::Storage(e.to_string()))?
            .trim()
            .to_string();
        Ok((seq as u64, hash))
    }

    async fn count_entries(&self) -> Result<u64, LedgerError> {
        let cnt: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM audit_entries")
            .fetch_one(&self.pool)
            .await
            .map_err(|e| LedgerError::Storage(format!("count_entries failed: {e}")))?;
        Ok(cnt.max(0) as u64)
    }

    async fn replay_by_seq(&self, from_seq: u64, to_seq: u64) -> Result<ReplayResult, LedgerError> {
        if from_seq == 0 || from_seq > to_seq {
            return Err(LedgerError::InvalidInput(
                "from_seq must be >= 1 and <= to_seq".to_string(),
            ));
        }
        let from_i64 = to_pg_i64(from_seq, "from_seq")?;
        let to_i64 = to_pg_i64(to_seq, "to_seq")?;
        let rows = sqlx::query(
            "SELECT e.seq, e.idempotency_key, e.source_service, e.correlation_id,
                    e.prev_hash, e.entry_hash, e.canonical_json, e.timestamp_utc, o.kafka_offset
             FROM audit_entries e
             LEFT JOIN veriledger_outbox_events o ON o.entry_seq = e.seq
             WHERE e.seq BETWEEN $1 AND $2
             ORDER BY e.seq ASC",
        )
        .bind(from_i64)
        .bind(to_i64)
        .fetch_all(&self.pool)
        .await
        .map_err(|e| LedgerError::Storage(format!("replay_by_seq failed: {e}")))?;

        let entries = self.hydrate_entries(rows).await?;
        if entries.is_empty() {
            return Err(LedgerError::NotFound(format!(
                "no entries in seq range {from_seq}..={to_seq}"
            )));
        }
        let actual_from = entries.first().map(|e| e.seq).unwrap_or(from_seq);
        let actual_to = entries.last().map(|e| e.seq).unwrap_or(to_seq);
        let entry_count = entries.len() as u64;
        let (balances, total_debits_by_currency, total_credits_by_currency) =
            fold_balances(entries.iter().map(|e| e.lines.as_slice()))?;

        Ok(ReplayResult {
            entry_count,
            from_seq: actual_from,
            to_seq: actual_to,
            balances,
            total_debits_by_currency,
            total_credits_by_currency,
        })
    }

    async fn replay_by_offset(
        &self,
        from_offset: i64,
        to_offset: i64,
    ) -> Result<ReplayResult, LedgerError> {
        if from_offset < 0 || from_offset > to_offset {
            return Err(LedgerError::InvalidInput(
                "from_offset must be >= 0 and <= to_offset".to_string(),
            ));
        }
        let rows = sqlx::query(
            "SELECT e.seq, e.idempotency_key, e.source_service, e.correlation_id,
                    e.prev_hash, e.entry_hash, e.canonical_json, e.timestamp_utc, o.kafka_offset
             FROM audit_entries e
             INNER JOIN veriledger_outbox_events o ON o.entry_seq = e.seq
             WHERE o.kafka_offset IS NOT NULL AND o.kafka_offset BETWEEN $1 AND $2
             ORDER BY e.seq ASC",
        )
        .bind(from_offset)
        .bind(to_offset)
        .fetch_all(&self.pool)
        .await
        .map_err(|e| LedgerError::Storage(format!("replay_by_offset failed: {e}")))?;

        let entries = self.hydrate_entries(rows).await?;
        if entries.is_empty() {
            return Err(LedgerError::NotFound(format!(
                "no current-generation entries in kafka offset range {from_offset}..={to_offset}"
            )));
        }
        let actual_from = entries.first().map(|e| e.seq).unwrap_or(0);
        let actual_to = entries.last().map(|e| e.seq).unwrap_or(0);
        let entry_count = entries.len() as u64;
        let (balances, total_debits_by_currency, total_credits_by_currency) =
            fold_balances(entries.iter().map(|e| e.lines.as_slice()))?;

        Ok(ReplayResult {
            entry_count,
            from_seq: actual_from,
            to_seq: actual_to,
            balances,
            total_debits_by_currency,
            total_credits_by_currency,
        })
    }

    async fn fold_all_balances(&self) -> Result<Vec<AccountBalance>, LedgerError> {
        let rows = sqlx::query(
            "SELECT account_code, currency,
                    SUM(CASE WHEN direction = 'DEBIT' THEN amount_cents ELSE 0 END)::BIGINT AS debit_cents,
                    SUM(CASE WHEN direction = 'CREDIT' THEN amount_cents ELSE 0 END)::BIGINT AS credit_cents
             FROM audit_lines
             GROUP BY account_code, currency
             ORDER BY account_code ASC, currency ASC",
        )
        .fetch_all(&self.pool)
        .await
        .map_err(|e| LedgerError::Storage(format!("fold_all_balances failed: {e}")))?;

        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            let account_code: String = row
                .try_get("account_code")
                .map_err(|e| LedgerError::Storage(e.to_string()))?;
            let currency: String = row
                .try_get::<String, _>("currency")
                .map_err(|e| LedgerError::Storage(e.to_string()))?
                .trim()
                .to_string();
            let debit_cents: i64 = row
                .try_get("debit_cents")
                .map_err(|e| LedgerError::Storage(e.to_string()))?;
            let credit_cents: i64 = row
                .try_get("credit_cents")
                .map_err(|e| LedgerError::Storage(e.to_string()))?;
            let net_cents = debit_cents.checked_sub(credit_cents).ok_or_else(|| {
                LedgerError::IntegerOverflow {
                    currency: currency.clone(),
                }
            })?;
            out.push(AccountBalance {
                account_code,
                currency,
                debit_cents,
                credit_cents,
                net_cents,
            });
        }
        Ok(out)
    }

    async fn fetch_pending_outbox(&self, limit: usize) -> Result<Vec<OutboxRow>, LedgerError> {
        let rows = sqlx::query(
            "SELECT id, entry_seq, topic, payload
             FROM veriledger_outbox_events
             WHERE status = 'PENDING' AND next_attempt_at <= NOW()
             ORDER BY entry_seq ASC
             LIMIT $1",
        )
        .bind(limit.max(1) as i64)
        .fetch_all(&self.pool)
        .await
        .map_err(|e| LedgerError::Storage(format!("fetch_pending_outbox failed: {e}")))?;

        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            let id: i64 = row
                .try_get("id")
                .map_err(|e| LedgerError::Storage(e.to_string()))?;
            let entry_seq: i64 = row
                .try_get("entry_seq")
                .map_err(|e| LedgerError::Storage(e.to_string()))?;
            let topic: String = row
                .try_get("topic")
                .map_err(|e| LedgerError::Storage(e.to_string()))?;
            let payload_json: serde_json::Value = row
                .try_get("payload")
                .map_err(|e| LedgerError::Storage(e.to_string()))?;
            let payload: OutboxEventPayload = serde_json::from_value(payload_json)
                .map_err(|e| LedgerError::Storage(format!("decode outbox payload: {e}")))?;

            out.push(OutboxRow {
                id,
                entry_seq: entry_seq as u64,
                topic,
                payload,
            });
        }
        Ok(out)
    }

    async fn mark_outbox_published(
        &self,
        entry_seq: u64,
        kafka_offset: i64,
    ) -> Result<(), LedgerError> {
        let seq_i64 = to_pg_i64(entry_seq, "entry_seq")?;
        sqlx::query(
            "UPDATE veriledger_outbox_events
             SET status = 'PUBLISHED', kafka_offset = $1, published_at = now()
             WHERE entry_seq = $2",
        )
        .bind(kafka_offset)
        .bind(seq_i64)
        .execute(&self.pool)
        .await
        .map_err(|e| LedgerError::Storage(format!("mark_outbox_published failed: {e}")))?;
        Ok(())
    }

    async fn mark_outbox_retry(&self, entry_seq: u64, _error_msg: &str) -> Result<(), LedgerError> {
        let seq_i64 = to_pg_i64(entry_seq, "entry_seq")?;
        sqlx::query(
            "UPDATE veriledger_outbox_events
             SET attempts = attempts + 1,
                 status = CASE WHEN attempts + 1 >= 5 THEN 'DEAD_LETTER' ELSE 'PENDING' END,
                 next_attempt_at = CASE
                     WHEN attempts + 1 >= 5 THEN next_attempt_at
                     ELSE NOW() + ((1 << LEAST(attempts, 5)) * INTERVAL '1 second')
                 END
             WHERE entry_seq = $1",
        )
        .bind(seq_i64)
        .execute(&self.pool)
        .await
        .map_err(|e| LedgerError::Storage(format!("mark_outbox_retry failed: {e}")))?;
        Ok(())
    }

    async fn prepare_rehydration(
        &self,
        tail_count: u64,
        topic: &str,
    ) -> Result<Vec<OutboxRow>, LedgerError> {
        let (head_seq, _) = self.head_state().await?;
        if head_seq == 0 {
            return Ok(Vec::new());
        }
        let span = tail_count.max(1);
        let rehydrate_start_seq = head_seq.saturating_sub(span - 1).max(1);
        let start_i64 = to_pg_i64(rehydrate_start_seq, "rehydrate_start_seq")?;
        let span_i64 = to_pg_i64(span, "tail_count")?;

        let rows = sqlx::query(
            "SELECT e.seq, e.idempotency_key, e.source_service, e.correlation_id,
                    e.prev_hash, e.entry_hash, e.canonical_json, e.timestamp_utc, o.kafka_offset
             FROM audit_entries e
             LEFT JOIN veriledger_outbox_events o ON o.entry_seq = e.seq
             WHERE e.seq >= $1
             ORDER BY e.seq DESC
             LIMIT $2",
        )
        .bind(start_i64)
        .bind(span_i64)
        .fetch_all(&self.pool)
        .await
        .map_err(|e| LedgerError::Storage(format!("read tail entries failed: {e}")))?;

        let mut entries = self.hydrate_entries(rows).await?;
        entries.reverse(); // seq ASC

        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|e| LedgerError::Storage(format!("rehydration tx begin failed: {e}")))?;

        // Topic high-watermark is 0, so every prior-generation kafka_offset is stale.
        sqlx::query("UPDATE veriledger_outbox_events SET kafka_offset = NULL")
            .execute(&mut *tx)
            .await
            .map_err(|e| LedgerError::Storage(format!("clear stale kafka_offset failed: {e}")))?;

        let mut out = Vec::with_capacity(entries.len());
        for e in entries {
            let id = to_pg_i64(e.seq, "seq")?;
            let payload = OutboxEventPayload {
                seq: e.seq,
                idempotency_key: e.idempotency_key,
                source_service: e.source_service,
                correlation_id: e.correlation_id,
                prev_hash: e.prev_hash,
                entry_hash: e.entry_hash,
                canonical_json: e.canonical_json,
                timestamp_utc: e.timestamp_utc,
                lines: e.lines,
                metadata: e.metadata,
                traceparent: None,
            };
            let payload_json = serde_json::to_value(&payload)
                .map_err(|err| LedgerError::Storage(format!("rehydrate json encode: {err}")))?;

            // Ensure every tail entry has a PENDING outbox row so partial broker failure
            // during rehydration is automatically completed by OutboxRelay.
            sqlx::query(
                "INSERT INTO veriledger_outbox_events (entry_seq, topic, event_type, payload, status, attempts, next_attempt_at, kafka_offset, published_at)
                 VALUES ($1, $2, 'ledger.entry.appended', $3, 'PENDING', 0, NOW(), NULL, NULL)
                 ON CONFLICT (entry_seq) DO UPDATE
                 SET topic = EXCLUDED.topic,
                     payload = EXCLUDED.payload,
                     status = 'PENDING',
                     attempts = 0,
                     next_attempt_at = NOW(),
                     kafka_offset = NULL,
                     published_at = NULL",
            )
            .bind(id)
            .bind(topic)
            .bind(payload_json)
            .execute(&mut *tx)
            .await
            .map_err(|err| LedgerError::Storage(format!("reset tail outbox row failed: {err}")))?;

            out.push(OutboxRow {
                id,
                entry_seq: e.seq,
                topic: topic.to_string(),
                payload,
            });
        }

        tx.commit()
            .await
            .map_err(|e| LedgerError::Storage(format!("rehydration tx commit failed: {e}")))?;

        Ok(out)
    }

    async fn verify_action_integrity(
        &self,
        action_id: Option<&str>,
    ) -> Result<(bool, i64), LedgerError> {
        let chain = self.verify_chain().await?;
        let filter = action_id.map(str::trim).filter(|s| !s.is_empty());

        let count: i64 = if let Some(aid) = filter {
            sqlx::query_scalar("SELECT COUNT(*) FROM audit_entries WHERE correlation_id = $1")
                .bind(aid)
                .fetch_one(&self.pool)
                .await
                .map_err(|e| LedgerError::Storage(format!("verify_action_integrity count: {e}")))?
        } else {
            sqlx::query_scalar("SELECT COUNT(*) FROM audit_entries")
                .fetch_one(&self.pool)
                .await
                .map_err(|e| LedgerError::Storage(format!("verify_action_integrity count: {e}")))?
        };

        let unbalanced_count: i64 = if let Some(aid) = filter {
            sqlx::query_scalar(
                "SELECT COUNT(*) FROM (
                    SELECT l.entry_seq
                    FROM audit_entries e
                    JOIN audit_lines l ON l.entry_seq = e.seq
                    WHERE e.correlation_id = $1
                    GROUP BY l.entry_seq, l.currency
                    HAVING SUM(CASE WHEN l.direction = 'DEBIT' THEN l.amount_cents::NUMERIC ELSE 0 END)
                        <> SUM(CASE WHEN l.direction = 'CREDIT' THEN l.amount_cents::NUMERIC ELSE 0 END)
                ) bad",
            )
            .bind(aid)
            .fetch_one(&self.pool)
            .await
            .map_err(|e| LedgerError::Storage(format!("verify_action_integrity check: {e}")))?
        } else {
            sqlx::query_scalar(
                "SELECT COUNT(*) FROM (
                    SELECT l.entry_seq
                    FROM audit_lines l
                    GROUP BY l.entry_seq, l.currency
                    HAVING SUM(CASE WHEN l.direction = 'DEBIT' THEN l.amount_cents::NUMERIC ELSE 0 END)
                        <> SUM(CASE WHEN l.direction = 'CREDIT' THEN l.amount_cents::NUMERIC ELSE 0 END)
                ) bad",
            )
            .fetch_one(&self.pool)
            .await
            .map_err(|e| LedgerError::Storage(format!("verify_action_integrity check: {e}")))?
        };

        Ok((chain.valid && unbalanced_count == 0, count))
    }

    async fn record_spans(&self, spans: Vec<SpanRecord>) -> Result<(), LedgerError> {
        if spans.is_empty() {
            return Ok(());
        }
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|e| LedgerError::Storage(format!("record_spans tx failed: {e}")))?;

        for span in spans {
            sqlx::query(
                "INSERT INTO otel_spans
                 (trace_id, span_id, parent_span_id, name, service_name,
                  status_code, attributes, start_time_ns, duration_ns)
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)
                 ON CONFLICT (trace_id, span_id) DO NOTHING",
            )
            .bind(&span.trace_id)
            .bind(&span.span_id)
            .bind(&span.parent_span_id)
            .bind(&span.name)
            .bind(&span.service_name)
            .bind(&span.status_code)
            .bind(&span.attributes)
            .bind(span.start_time_ns)
            .bind(span.duration_ns.max(0))
            .execute(&mut *tx)
            .await
            .map_err(|e| LedgerError::Storage(format!("insert otel_spans failed: {e}")))?;
        }

        tx.commit()
            .await
            .map_err(|e| LedgerError::Storage(format!("commit otel_spans failed: {e}")))?;
        Ok(())
    }

    async fn list_traces(&self, limit: usize) -> Result<Vec<SpanRecord>, LedgerError> {
        let cap = limit.clamp(1, OTEL_RING_CAPACITY) as i64;
        let rows = sqlx::query(
            "SELECT seq_id, trace_id, span_id, parent_span_id, name, service_name,
                    status_code, attributes, start_time_ns, duration_ns,
                    to_char(created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"') AS created_at_utc
             FROM otel_spans
             ORDER BY seq_id DESC
             LIMIT $1",
        )
        .bind(cap)
        .fetch_all(&self.pool)
        .await
        .map_err(|e| LedgerError::Storage(format!("list_traces failed: {e}")))?;

        let mut spans = Vec::with_capacity(rows.len());
        for row in rows {
            let seq_id: i64 = row
                .try_get("seq_id")
                .map_err(|e| LedgerError::Storage(e.to_string()))?;
            spans.push(SpanRecord {
                seq_id: seq_id as u64,
                trace_id: row
                    .try_get("trace_id")
                    .map_err(|e| LedgerError::Storage(e.to_string()))?,
                span_id: row
                    .try_get("span_id")
                    .map_err(|e| LedgerError::Storage(e.to_string()))?,
                parent_span_id: row
                    .try_get("parent_span_id")
                    .map_err(|e| LedgerError::Storage(e.to_string()))?,
                name: row
                    .try_get("name")
                    .map_err(|e| LedgerError::Storage(e.to_string()))?,
                service_name: row
                    .try_get("service_name")
                    .map_err(|e| LedgerError::Storage(e.to_string()))?,
                status_code: row
                    .try_get("status_code")
                    .map_err(|e| LedgerError::Storage(e.to_string()))?,
                attributes: row
                    .try_get("attributes")
                    .map_err(|e| LedgerError::Storage(e.to_string()))?,
                start_time_ns: row
                    .try_get("start_time_ns")
                    .map_err(|e| LedgerError::Storage(e.to_string()))?,
                duration_ns: row
                    .try_get("duration_ns")
                    .map_err(|e| LedgerError::Storage(e.to_string()))?,
                created_at: row
                    .try_get("created_at_utc")
                    .map_err(|e| LedgerError::Storage(e.to_string()))?,
            });
        }
        Ok(spans)
    }
}
