use std::collections::HashMap;
use std::time::Duration;

use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::json;
use tokio::sync::RwLock;

use crate::error::LedgerError;
use crate::storage::OutboxEventPayload;

pub const MAX_OUTBOX_RECORD_BYTES: usize = 64 * 1024;

pub const OUTBOX_EVENT_JSON_SCHEMA: &str = r#"{
  "$schema": "https://json-schema.org/draft/2020-12/schema",
  "title": "OutboxAuditEvent",
  "type": "object",
  "required": ["seq", "idempotency_key", "source_service", "correlation_id", "prev_hash", "entry_hash", "canonical_json", "timestamp_utc", "lines"],
  "properties": {
    "seq": { "type": "integer", "minimum": 1 },
    "idempotency_key": { "type": "string", "minLength": 1 },
    "source_service": { "type": "string", "minLength": 1 },
    "correlation_id": { "type": "string" },
    "prev_hash": { "type": "string", "minLength": 64, "maxLength": 64 },
    "entry_hash": { "type": "string", "minLength": 64, "maxLength": 64 },
    "canonical_json": { "type": "string" },
    "timestamp_utc": { "type": "string" },
    "lines": { "type": "array", "minItems": 2 },
    "metadata": { "type": "object" },
    "traceparent": { "type": ["string", "null"] }
  }
}"#;

#[derive(Debug, Serialize)]
struct RegisterSchemaRequest<'a> {
    #[serde(rename = "schemaType")]
    schema_type: &'a str,
    schema: &'a str,
}

#[derive(Debug, Deserialize)]
struct RegisterSchemaResponse {
    id: u32,
}

pub struct KarapaceClient {
    base_url: Option<String>,
    user: Option<String>,
    pass: Option<String>,
    client: Client,
    cache: RwLock<HashMap<String, u32>>,
}

impl KarapaceClient {
    pub fn new(
        base_url: Option<String>,
        user: Option<String>,
        pass: Option<String>,
    ) -> Result<Self, LedgerError> {
        let client = Client::builder()
            .timeout(Duration::from_secs(5))
            .build()
            .map_err(|e| LedgerError::Kafka(format!("karapace http client build failed: {e}")))?;

        Ok(Self {
            base_url: base_url.map(|u| u.trim_end_matches('/').to_string()),
            user,
            pass,
            client,
            cache: RwLock::new(HashMap::new()),
        })
    }

    pub async fn ensure_schema_id(&self, topic: &str) -> Result<u32, LedgerError> {
        let subject = format!("{topic}-value");
        if let Some(id) = self.cache.read().await.get(&subject).copied() {
            return Ok(id);
        }

        let Some(base) = &self.base_url else {
            // Offline / local validation mode uses deterministic schema ID 1
            self.cache.write().await.insert(subject, 1);
            return Ok(1);
        };

        let url = format!("{base}/subjects/{subject}/versions");
        let body = RegisterSchemaRequest {
            schema_type: "JSON",
            schema: OUTBOX_EVENT_JSON_SCHEMA,
        };

        let mut req = self.client.post(&url).json(&body);
        if let Some(user) = &self.user {
            req = req.basic_auth(user, self.pass.as_deref());
        }

        let resp = req
            .send()
            .await
            .map_err(|e| LedgerError::Kafka(format!("karapace register failed: {e}")))?;
        if !resp.status().is_success() {
            let status = resp.status();
            let text = resp.text().await.unwrap_or_default();
            return Err(LedgerError::Kafka(format!(
                "karapace returned {status}: {text}"
            )));
        }

        let parsed: RegisterSchemaResponse = resp
            .json()
            .await
            .map_err(|e| LedgerError::Kafka(format!("karapace response decode failed: {e}")))?;
        self.cache.write().await.insert(subject, parsed.id);
        Ok(parsed.id)
    }

    pub async fn encode_wire_value(
        &self,
        topic: &str,
        payload: &OutboxEventPayload,
    ) -> Result<Vec<u8>, LedgerError> {
        validate_outbox_payload(payload)?;
        let schema_id = self.ensure_schema_id(topic).await?;
        let json_bytes = serde_json::to_vec(payload)
            .map_err(|e| LedgerError::Kafka(format!("outbox json encode failed: {e}")))?;

        if 5 + json_bytes.len() > MAX_OUTBOX_RECORD_BYTES {
            return Err(LedgerError::Kafka(format!(
                "outbox record exceeds 64 KB cap ({} bytes)",
                5 + json_bytes.len()
            )));
        }

        let mut wire = Vec::with_capacity(5 + json_bytes.len());
        wire.push(0x00);
        wire.extend_from_slice(&schema_id.to_be_bytes());
        wire.extend_from_slice(&json_bytes);
        Ok(wire)
    }
}

pub fn decode_wire_value(bytes: &[u8]) -> Result<(u32, OutboxEventPayload), LedgerError> {
    if bytes.len() < 6 || bytes[0] != 0x00 {
        return Err(LedgerError::Kafka(
            "invalid Karapace 5-byte wire framing".to_string(),
        ));
    }
    let schema_id = u32::from_be_bytes([bytes[1], bytes[2], bytes[3], bytes[4]]);
    let payload: OutboxEventPayload = serde_json::from_slice(&bytes[5..])
        .map_err(|e| LedgerError::Kafka(format!("wire payload json decode failed: {e}")))?;
    Ok((schema_id, payload))
}

pub fn validate_outbox_payload(payload: &OutboxEventPayload) -> Result<(), LedgerError> {
    if payload.seq == 0
        || payload.idempotency_key.is_empty()
        || payload.source_service.is_empty()
        || payload.prev_hash.len() != 64
        || payload.entry_hash.len() != 64
        || payload.lines.len() < 2
    {
        return Err(LedgerError::Kafka(
            "outbox payload failed embedded JSON schema invariants".to_string(),
        ));
    }
    let _schema_check = json!(payload.seq);
    Ok(())
}
