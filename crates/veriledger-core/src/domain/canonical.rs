use std::collections::BTreeMap;

use chrono::{DateTime, Utc};
use serde::Serialize;
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

use crate::domain::accounting::{CurrencyTotal, EntryLine};
use crate::error::DomainError;

pub fn normalize_json(value: &Value) -> Value {
    match value {
        Value::Object(map) => {
            let mut sorted = BTreeMap::new();
            for (k, v) in map {
                sorted.insert(k.clone(), normalize_json(v));
            }
            let mut out = Map::new();
            for (k, v) in sorted {
                out.insert(k, v);
            }
            Value::Object(out)
        }
        Value::Array(arr) => Value::Array(arr.iter().map(normalize_json).collect()),
        other => other.clone(),
    }
}

#[derive(Serialize)]
struct CanonicalPayload<'a> {
    currency_totals: &'a BTreeMap<String, CurrencyTotal>,
    idempotency_key: &'a str,
    lines: &'a [EntryLine],
    metadata: Value,
    source_service: &'a str,
}

pub fn build_canonical_json(
    idempotency_key: &str,
    source_service: &str,
    lines: &[EntryLine],
    currency_totals: &BTreeMap<String, CurrencyTotal>,
    metadata: &Value,
) -> Result<String, DomainError> {
    let payload = CanonicalPayload {
        currency_totals,
        idempotency_key,
        lines,
        metadata: normalize_json(metadata),
        source_service,
    };
    serde_json::to_string(&payload)
        .map_err(|e| DomainError::InvalidInput(format!("failed to serialize canonical json: {e}")))
}

#[derive(Serialize)]
struct RequestFingerprint<'a> {
    correlation_id: &'a str,
    lines: &'a [EntryLine],
    metadata: Value,
    source_service: &'a str,
}

pub fn compute_request_hash(
    source_service: &str,
    correlation_id: &str,
    lines: &[EntryLine],
    metadata: &Value,
) -> Result<String, DomainError> {
    let fp = RequestFingerprint {
        correlation_id,
        lines,
        metadata: normalize_json(metadata),
        source_service,
    };
    let json = serde_json::to_string(&fp)
        .map_err(|e| DomainError::InvalidInput(format!("failed to hash request: {e}")))?;
    let mut hasher = Sha256::new();
    hasher.update(json.as_bytes());
    Ok(hex::encode(hasher.finalize()))
}

pub fn format_timestamp_utc(dt: DateTime<Utc>) -> String {
    dt.format("%Y-%m-%dT%H:%M:%S%.6fZ").to_string()
}
