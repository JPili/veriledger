#![allow(unexpected_cfgs)]

pub mod accounting;
pub mod canonical;
#[cfg(kani)]
mod kani_proofs;
pub mod merkle;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LedgerEntry {
    pub seq: u64,
    pub idempotency_key: String,
    pub source_service: String,
    pub correlation_id: String,
    pub prev_hash: String,
    pub entry_hash: String,
    pub canonical_json: String,
    pub timestamp_utc: String,
    pub lines: Vec<accounting::EntryLine>,
    #[serde(default)]
    pub metadata: serde_json::Value,
    #[serde(default)]
    pub kafka_offset: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppendEntryInput {
    pub idempotency_key: String,
    pub source_service: String,
    pub correlation_id: String,
    pub lines: Vec<accounting::EntryLine>,
    #[serde(default = "default_metadata")]
    pub metadata: serde_json::Value,
}

fn default_metadata() -> serde_json::Value {
    serde_json::Value::Object(serde_json::Map::new())
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppendEntryOutput {
    pub entry: LedgerEntry,
    pub idempotent_replay: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct VerificationResult {
    pub valid: bool,
    pub checked_count: u64,
    pub head_seq: u64,
    pub head_hash: String,
    pub corrupted_seq: Option<u64>,
    pub expected_hash: Option<String>,
    pub actual_hash: Option<String>,
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TamperResult {
    pub tampered_seq: u64,
    pub before_snippet: String,
    pub after_snippet: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReplayResult {
    pub entry_count: u64,
    pub from_seq: u64,
    pub to_seq: u64,
    pub balances: Vec<accounting::AccountBalance>,
    pub total_debits_by_currency: std::collections::BTreeMap<String, i64>,
    pub total_credits_by_currency: std::collections::BTreeMap<String, i64>,
}
