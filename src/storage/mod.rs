pub mod memory;
pub mod postgres;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use crate::domain::accounting::AccountBalance;
use crate::domain::{
    AppendEntryInput, AppendEntryOutput, LedgerEntry, ReplayResult, TamperResult,
    VerificationResult,
};
use crate::error::LedgerError;
use crate::telemetry::ring_buffer::SpanRecord;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OutboxEventPayload {
    pub seq: u64,
    pub idempotency_key: String,
    pub source_service: String,
    pub correlation_id: String,
    pub prev_hash: String,
    pub entry_hash: String,
    pub canonical_json: String,
    pub timestamp_utc: String,
    pub lines: Vec<crate::domain::accounting::EntryLine>,
    pub metadata: serde_json::Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub traceparent: Option<String>,
}

#[derive(Debug, Clone)]
pub struct OutboxRow {
    pub id: i64,
    pub entry_seq: u64,
    pub topic: String,
    pub payload: OutboxEventPayload,
}

#[async_trait]
pub trait LedgerStore: Send + Sync {
    async fn append_entry(
        &self,
        input: AppendEntryInput,
        topic: &str,
        traceparent: Option<&str>,
    ) -> Result<AppendEntryOutput, LedgerError>;

    async fn get_entry(&self, seq: u64) -> Result<LedgerEntry, LedgerError>;

    async fn list_entries(
        &self,
        limit: usize,
        before_seq: Option<u64>,
    ) -> Result<(Vec<LedgerEntry>, u64), LedgerError>;

    async fn verify_chain(&self) -> Result<VerificationResult, LedgerError>;

    async fn simulate_tamper(&self, target_seq: Option<u64>) -> Result<TamperResult, LedgerError>;

    async fn reset_tamper(&self) -> Result<VerificationResult, LedgerError>;

    async fn is_tamper_active(&self) -> Result<bool, LedgerError>;

    async fn head_state(&self) -> Result<(u64, String), LedgerError>;

    async fn count_entries(&self) -> Result<u64, LedgerError>;

    async fn replay_by_seq(&self, from_seq: u64, to_seq: u64) -> Result<ReplayResult, LedgerError>;

    async fn replay_by_offset(
        &self,
        from_offset: i64,
        to_offset: i64,
    ) -> Result<ReplayResult, LedgerError>;

    async fn fold_all_balances(&self) -> Result<Vec<AccountBalance>, LedgerError>;

    async fn fetch_pending_outbox(&self, limit: usize) -> Result<Vec<OutboxRow>, LedgerError>;

    async fn mark_outbox_published(
        &self,
        entry_seq: u64,
        kafka_offset: i64,
    ) -> Result<(), LedgerError>;

    async fn mark_outbox_retry(&self, entry_seq: u64, error_msg: &str) -> Result<(), LedgerError>;

    async fn prepare_rehydration(
        &self,
        tail_count: u64,
        topic: &str,
    ) -> Result<Vec<OutboxRow>, LedgerError>;

    async fn verify_action_integrity(
        &self,
        action_id: Option<&str>,
    ) -> Result<(bool, i64), LedgerError>;

    async fn record_spans(&self, spans: Vec<SpanRecord>) -> Result<(), LedgerError>;

    async fn list_traces(&self, limit: usize) -> Result<Vec<SpanRecord>, LedgerError>;
}
