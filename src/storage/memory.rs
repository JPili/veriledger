use std::collections::{BTreeMap, HashMap, VecDeque};

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use tokio::sync::RwLock;

use crate::domain::accounting::{AccountBalance, fold_balances, validate_lines};
use crate::domain::canonical::{build_canonical_json, compute_request_hash, format_timestamp_utc};
use crate::domain::merkle::{
    GENESIS_PREV_HASH, compute_entry_hash, flip_safe_ascii_bit, verify_entries,
};
use crate::domain::{
    AppendEntryInput, AppendEntryOutput, LedgerEntry, ReplayResult, TamperResult,
    VerificationResult,
};
use crate::error::LedgerError;
use crate::storage::{LedgerStore, OutboxEventPayload, OutboxRow};
use crate::telemetry::ring_buffer::{SpanRecord, SpanRingBuffer};

pub const MAX_IN_MEMORY_ENTRIES: usize = 10_000;

#[derive(Debug, Clone)]
struct TamperBackup {
    canonical_json: String,
    entry_hash: String,
}

#[derive(Debug, Clone)]
struct MemOutbox {
    id: i64,
    entry_seq: u64,
    topic: String,
    payload: OutboxEventPayload,
    published: bool,
    dead_letter: bool,
    attempts: u32,
    next_attempt_at: DateTime<Utc>,
    kafka_offset: Option<i64>,
}

struct MemInner {
    head_seq: u64,
    head_hash: String,
    base_seq: u64,
    base_prev_hash: String,
    entries: VecDeque<LedgerEntry>,
    idempotency: HashMap<String, (String, u64)>,
    tamper_backups: BTreeMap<u64, TamperBackup>,
    outbox: VecDeque<MemOutbox>,
    next_outbox_id: i64,
    spans: SpanRingBuffer,
}

pub struct InMemoryStore {
    inner: RwLock<MemInner>,
}

impl Default for InMemoryStore {
    fn default() -> Self {
        Self::new()
    }
}

impl InMemoryStore {
    pub fn new() -> Self {
        Self {
            inner: RwLock::new(MemInner {
                head_seq: 0,
                head_hash: GENESIS_PREV_HASH.to_string(),
                base_seq: 1,
                base_prev_hash: GENESIS_PREV_HASH.to_string(),
                entries: VecDeque::with_capacity(256),
                idempotency: HashMap::new(),
                tamper_backups: BTreeMap::new(),
                outbox: VecDeque::with_capacity(256),
                next_outbox_id: 1,
                spans: SpanRingBuffer::new(),
            }),
        }
    }
}

#[async_trait]
impl LedgerStore for InMemoryStore {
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

        let mut guard = self.inner.write().await;

        if let Some((existing_req_hash, existing_seq)) =
            guard.idempotency.get(&input.idempotency_key)
        {
            if existing_req_hash != &request_hash {
                return Err(LedgerError::IdempotencyConflict {
                    idempotency_key: input.idempotency_key,
                });
            }
            if let Some(entry) = guard.entries.iter().find(|e| e.seq == *existing_seq) {
                return Ok(AppendEntryOutput {
                    entry: entry.clone(),
                    idempotent_replay: true,
                });
            }
            return Err(LedgerError::NotFound(format!(
                "idempotent entry seq {existing_seq} evicted from sandbox ring"
            )));
        }

        if !guard.tamper_backups.is_empty() {
            return Err(LedgerError::TamperActive);
        }

        let seq = guard
            .head_seq
            .checked_add(1)
            .ok_or_else(|| LedgerError::IntegerOverflow {
                currency: "SEQ".to_string(),
            })?;
        let prev_hash = guard.head_hash.clone();
        let timestamp_utc = format_timestamp_utc(Utc::now());
        let entry_hash = compute_entry_hash(&prev_hash, seq, &canonical_json, &timestamp_utc);

        let entry = LedgerEntry {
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
            kafka_offset: None,
        };

        if guard.entries.len() >= MAX_IN_MEMORY_ENTRIES
            && let Some(evicted) = guard.entries.pop_front()
        {
            guard.base_seq = evicted.seq.saturating_add(1);
            guard.base_prev_hash = evicted.entry_hash;
            guard.idempotency.remove(&evicted.idempotency_key);
        }
        guard.entries.push_back(entry.clone());
        guard.head_seq = seq;
        guard.head_hash = entry_hash.clone();
        guard
            .idempotency
            .insert(input.idempotency_key.clone(), (request_hash, seq));

        let outbox_id = guard.next_outbox_id;
        guard.next_outbox_id = guard.next_outbox_id.saturating_add(1);
        let payload = OutboxEventPayload {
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
            traceparent: traceparent.map(|s| s.to_string()),
        };
        if guard.outbox.len() >= MAX_IN_MEMORY_ENTRIES {
            guard.outbox.pop_front();
        }
        guard.outbox.push_back(MemOutbox {
            id: outbox_id,
            entry_seq: seq,
            topic: topic.to_string(),
            payload,
            published: false,
            dead_letter: false,
            attempts: 0,
            next_attempt_at: Utc::now(),
            kafka_offset: None,
        });

        Ok(AppendEntryOutput {
            entry,
            idempotent_replay: false,
        })
    }

    async fn get_entry(&self, seq: u64) -> Result<LedgerEntry, LedgerError> {
        let guard = self.inner.read().await;
        guard
            .entries
            .iter()
            .find(|e| e.seq == seq)
            .cloned()
            .ok_or_else(|| LedgerError::NotFound(format!("entry seq {seq} not found")))
    }

    async fn list_entries(
        &self,
        limit: usize,
        before_seq: Option<u64>,
    ) -> Result<(Vec<LedgerEntry>, u64), LedgerError> {
        let cap = limit.clamp(1, 200);
        let guard = self.inner.read().await;
        let items: Vec<LedgerEntry> = guard
            .entries
            .iter()
            .rev()
            .filter(|e| before_seq.map(|b| e.seq < b).unwrap_or(true))
            .take(cap)
            .cloned()
            .collect();
        Ok((items, guard.head_seq))
    }

    async fn verify_chain(&self) -> Result<VerificationResult, LedgerError> {
        let guard = self.inner.read().await;
        if guard.base_seq == 1 {
            return Ok(verify_entries(guard.entries.iter()));
        }
        // When ring evicted entries > 10k, verify from current ring anchor
        let mut expected_prev_hash = guard.base_prev_hash.clone();
        let mut checked_count = 0u64;
        let mut head_seq = guard.base_seq - 1;
        let mut head_hash = guard.base_prev_hash.clone();

        for (expected_seq, entry) in (guard.base_seq..).zip(guard.entries.iter()) {
            if entry.seq != expected_seq || entry.prev_hash != expected_prev_hash {
                return Ok(VerificationResult {
                    valid: false,
                    checked_count,
                    head_seq,
                    head_hash,
                    corrupted_seq: Some(entry.seq),
                    expected_hash: Some(expected_prev_hash),
                    actual_hash: Some(entry.prev_hash.clone()),
                    reason: Some(format!("chain break at seq {}", entry.seq)),
                });
            }
            let recomputed = compute_entry_hash(
                &entry.prev_hash,
                entry.seq,
                &entry.canonical_json,
                &entry.timestamp_utc,
            );
            if entry.entry_hash != recomputed {
                return Ok(VerificationResult {
                    valid: false,
                    checked_count,
                    head_seq,
                    head_hash,
                    corrupted_seq: Some(entry.seq),
                    expected_hash: Some(recomputed),
                    actual_hash: Some(entry.entry_hash.clone()),
                    reason: Some(format!(
                        "entry_hash mismatch at seq {}: content altered after commit",
                        entry.seq
                    )),
                });
            }
            checked_count += 1;
            expected_prev_hash = entry.entry_hash.clone();
            head_seq = entry.seq;
            head_hash = entry.entry_hash.clone();
        }

        Ok(VerificationResult {
            valid: true,
            checked_count,
            head_seq,
            head_hash,
            corrupted_seq: None,
            expected_hash: None,
            actual_hash: None,
            reason: None,
        })
    }

    async fn simulate_tamper(&self, target_seq: Option<u64>) -> Result<TamperResult, LedgerError> {
        let mut guard = self.inner.write().await;
        if guard.head_seq == 0 {
            return Err(LedgerError::EmptyLedger);
        }
        let seq = target_seq.unwrap_or(guard.head_seq);
        let idx = guard
            .entries
            .iter()
            .position(|e| e.seq == seq)
            .ok_or_else(|| LedgerError::NotFound(format!("entry seq {seq} not found")))?;

        let (orig_json, orig_hash) = {
            let entry = &guard.entries[idx];
            (entry.canonical_json.clone(), entry.entry_hash.clone())
        };

        guard
            .tamper_backups
            .entry(seq)
            .or_insert_with(|| TamperBackup {
                canonical_json: orig_json.clone(),
                entry_hash: orig_hash,
            });

        let (mutated, before_snippet, after_snippet) = flip_safe_ascii_bit(&orig_json)?;
        guard.entries[idx].canonical_json = mutated;

        Ok(TamperResult {
            tampered_seq: seq,
            before_snippet,
            after_snippet,
        })
    }

    async fn reset_tamper(&self) -> Result<VerificationResult, LedgerError> {
        {
            let mut guard = self.inner.write().await;
            let backups: Vec<(u64, TamperBackup)> = guard
                .tamper_backups
                .iter()
                .map(|(&s, b)| (s, b.clone()))
                .collect();
            for (seq, backup) in backups {
                if let Some(entry) = guard.entries.iter_mut().find(|e| e.seq == seq) {
                    entry.canonical_json = backup.canonical_json;
                    entry.entry_hash = backup.entry_hash;
                }
            }
            guard.tamper_backups.clear();
        }
        self.verify_chain().await
    }

    async fn is_tamper_active(&self) -> Result<bool, LedgerError> {
        let guard = self.inner.read().await;
        Ok(!guard.tamper_backups.is_empty())
    }

    async fn head_state(&self) -> Result<(u64, String), LedgerError> {
        let guard = self.inner.read().await;
        Ok((guard.head_seq, guard.head_hash.clone()))
    }

    async fn count_entries(&self) -> Result<u64, LedgerError> {
        let guard = self.inner.read().await;
        Ok(guard.head_seq)
    }

    async fn replay_by_seq(&self, from_seq: u64, to_seq: u64) -> Result<ReplayResult, LedgerError> {
        if from_seq == 0 || from_seq > to_seq {
            return Err(LedgerError::InvalidInput(
                "from_seq must be >= 1 and <= to_seq".to_string(),
            ));
        }
        let guard = self.inner.read().await;
        let matching: Vec<&LedgerEntry> = guard
            .entries
            .iter()
            .filter(|e| e.seq >= from_seq && e.seq <= to_seq)
            .collect();
        if matching.is_empty() {
            return Err(LedgerError::NotFound(format!(
                "no entries in seq range {from_seq}..={to_seq}"
            )));
        }
        let actual_from = matching.first().map(|e| e.seq).unwrap_or(from_seq);
        let actual_to = matching.last().map(|e| e.seq).unwrap_or(to_seq);
        let entry_count = matching.len() as u64;
        let (balances, total_debits_by_currency, total_credits_by_currency) =
            fold_balances(matching.iter().map(|e| e.lines.as_slice()))?;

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
        let guard = self.inner.read().await;
        let matching: Vec<&LedgerEntry> = guard
            .entries
            .iter()
            .filter(|e| {
                e.kafka_offset
                    .map(|off| off >= from_offset && off <= to_offset)
                    .unwrap_or(false)
            })
            .collect();
        if matching.is_empty() {
            return Err(LedgerError::NotFound(format!(
                "no current-generation entries in kafka offset range {from_offset}..={to_offset}"
            )));
        }
        let actual_from = matching.first().map(|e| e.seq).unwrap_or(0);
        let actual_to = matching.last().map(|e| e.seq).unwrap_or(0);
        let entry_count = matching.len() as u64;
        let (balances, total_debits_by_currency, total_credits_by_currency) =
            fold_balances(matching.iter().map(|e| e.lines.as_slice()))?;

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
        let guard = self.inner.read().await;
        let (balances, _, _) = fold_balances(guard.entries.iter().map(|e| e.lines.as_slice()))?;
        Ok(balances)
    }

    async fn fetch_pending_outbox(&self, limit: usize) -> Result<Vec<OutboxRow>, LedgerError> {
        let now = Utc::now();
        let guard = self.inner.read().await;
        let rows = guard
            .outbox
            .iter()
            .filter(|o| !o.published && !o.dead_letter && o.next_attempt_at <= now)
            .take(limit.max(1))
            .map(|o| OutboxRow {
                id: o.id,
                entry_seq: o.entry_seq,
                topic: o.topic.clone(),
                payload: o.payload.clone(),
            })
            .collect();
        Ok(rows)
    }

    async fn mark_outbox_published(
        &self,
        entry_seq: u64,
        kafka_offset: i64,
    ) -> Result<(), LedgerError> {
        let mut guard = self.inner.write().await;
        if let Some(ob) = guard.outbox.iter_mut().find(|o| o.entry_seq == entry_seq) {
            ob.published = true;
            ob.kafka_offset = Some(kafka_offset);
        }
        if let Some(entry) = guard.entries.iter_mut().find(|e| e.seq == entry_seq) {
            entry.kafka_offset = Some(kafka_offset);
        }
        Ok(())
    }

    async fn mark_outbox_retry(&self, entry_seq: u64, _error_msg: &str) -> Result<(), LedgerError> {
        let mut guard = self.inner.write().await;
        if let Some(ob) = guard.outbox.iter_mut().find(|o| o.entry_seq == entry_seq) {
            ob.attempts = ob.attempts.saturating_add(1);
            if ob.attempts >= 5 {
                ob.dead_letter = true;
            } else {
                let backoff_secs = 1i64 << (ob.attempts - 1).min(5);
                ob.next_attempt_at = Utc::now() + chrono::Duration::seconds(backoff_secs);
            }
        }
        Ok(())
    }

    async fn prepare_rehydration(
        &self,
        tail_count: u64,
        topic: &str,
    ) -> Result<Vec<OutboxRow>, LedgerError> {
        let mut guard = self.inner.write().await;
        if guard.head_seq == 0 {
            return Ok(Vec::new());
        }
        let span = tail_count.max(1);
        let rehydrate_start_seq = guard.head_seq.saturating_sub(span - 1).max(1);

        // Topic HWM is 0, so clear all stale offsets from the wiped Kafka generation.
        for entry in guard.entries.iter_mut() {
            entry.kafka_offset = None;
        }
        let now = Utc::now();
        for ob in guard.outbox.iter_mut() {
            ob.kafka_offset = None;
            if ob.entry_seq >= rehydrate_start_seq {
                ob.topic = topic.to_string();
                ob.published = false;
                ob.dead_letter = false;
                ob.attempts = 0;
                ob.next_attempt_at = now;
            }
        }

        let tail: Vec<OutboxRow> = guard
            .entries
            .iter()
            .filter(|e| e.seq >= rehydrate_start_seq)
            .map(|e| OutboxRow {
                id: e.seq as i64,
                entry_seq: e.seq,
                topic: topic.to_string(),
                payload: OutboxEventPayload {
                    seq: e.seq,
                    idempotency_key: e.idempotency_key.clone(),
                    source_service: e.source_service.clone(),
                    correlation_id: e.correlation_id.clone(),
                    prev_hash: e.prev_hash.clone(),
                    entry_hash: e.entry_hash.clone(),
                    canonical_json: e.canonical_json.clone(),
                    timestamp_utc: e.timestamp_utc.clone(),
                    lines: e.lines.clone(),
                    metadata: e.metadata.clone(),
                    traceparent: None,
                },
            })
            .collect();

        Ok(tail)
    }

    async fn verify_action_integrity(
        &self,
        action_id: Option<&str>,
    ) -> Result<(bool, i64), LedgerError> {
        let chain = self.verify_chain().await?;
        let guard = self.inner.read().await;
        let filter = action_id.map(str::trim).filter(|s| !s.is_empty());

        let mut count = 0i64;
        let mut all_balanced = chain.valid;
        for entry in &guard.entries {
            if let Some(aid) = filter
                && entry.correlation_id != aid
            {
                continue;
            }
            count += 1;
            if validate_lines(&entry.lines).is_err() {
                all_balanced = false;
            }
        }
        Ok((all_balanced, count))
    }

    async fn record_spans(&self, spans: Vec<SpanRecord>) -> Result<(), LedgerError> {
        let mut guard = self.inner.write().await;
        guard.spans.push_batch(spans);
        Ok(())
    }

    async fn list_traces(&self, limit: usize) -> Result<Vec<SpanRecord>, LedgerError> {
        let guard = self.inner.read().await;
        Ok(guard.spans.recent(limit))
    }
}
