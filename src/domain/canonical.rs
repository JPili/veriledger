use std::collections::BTreeMap;

use serde_json::Value;

pub use veriledger_core::domain::canonical::{format_timestamp_utc, normalize_json};

use crate::domain::accounting::{CurrencyTotal, EntryLine};
use crate::error::LedgerError;

pub fn build_canonical_json(
    idempotency_key: &str,
    source_service: &str,
    lines: &[EntryLine],
    currency_totals: &BTreeMap<String, CurrencyTotal>,
    metadata: &Value,
) -> Result<String, LedgerError> {
    veriledger_core::domain::canonical::build_canonical_json(
        idempotency_key,
        source_service,
        lines,
        currency_totals,
        metadata,
    )
    .map_err(LedgerError::from)
}

pub fn compute_request_hash(
    source_service: &str,
    correlation_id: &str,
    lines: &[EntryLine],
    metadata: &Value,
) -> Result<String, LedgerError> {
    veriledger_core::domain::canonical::compute_request_hash(
        source_service,
        correlation_id,
        lines,
        metadata,
    )
    .map_err(LedgerError::from)
}
