use std::time::Duration;

use reqwest::Client;
use serde_json::{Value, json};
use tracing::warn;

use crate::telemetry::ring_buffer::SpanRecord;

#[derive(Clone)]
pub struct OtlpHttpExporter {
    client: Client,
    endpoint: String,
    headers: Vec<(String, String)>,
}

impl OtlpHttpExporter {
    pub fn new(endpoint: String, raw_headers: Option<&str>) -> Option<Self> {
        let client = Client::builder()
            .timeout(Duration::from_secs(5))
            .build()
            .ok()?;

        let trimmed = endpoint.trim_end_matches('/');
        let target = if trimmed.ends_with("/v1/traces") {
            trimmed.to_string()
        } else {
            format!("{trimmed}/v1/traces")
        };

        let mut headers = Vec::new();
        if let Some(raw) = raw_headers {
            for pair in raw.split(',') {
                if let Some((k, v)) = pair.split_once('=') {
                    let key = k.trim();
                    let val = v.trim();
                    if !key.is_empty() && !val.is_empty() {
                        headers.push((key.to_string(), val.to_string()));
                    }
                }
            }
        }

        Some(Self {
            client,
            endpoint: target,
            headers,
        })
    }

    pub async fn export_batch(&self, service_name: &str, spans: &[SpanRecord]) {
        if spans.is_empty() {
            return;
        }
        let payload = build_otlp_payload(service_name, spans);
        let mut req = self
            .client
            .post(&self.endpoint)
            .header("content-type", "application/json")
            .json(&payload);
        for (k, v) in &self.headers {
            req = req.header(k.as_str(), v.as_str());
        }
        if let Err(err) = req.send().await {
            warn!(error = %err, "otlp http export failed; continuing");
        }
    }
}

pub fn build_otlp_payload(service_name: &str, spans: &[SpanRecord]) -> Value {
    let otlp_spans: Vec<Value> = spans
        .iter()
        .map(|s| {
            let start_ns = s.start_time_ns.max(0) as u128;
            let end_ns = start_ns + (s.duration_ns.max(0) as u128);
            let attrs = match &s.attributes {
                Value::Object(map) => map
                    .iter()
                    .map(|(k, v)| {
                        let attr_val = match v {
                            Value::String(st) => json!({ "stringValue": st }),
                            Value::Bool(b) => json!({ "boolValue": b }),
                            Value::Number(n) => {
                                if let Some(i) = n.as_i64() {
                                    json!({ "intValue": i.to_string() })
                                } else {
                                    json!({ "doubleValue": n.as_f64().unwrap_or(0.0) })
                                }
                            }
                            other => json!({ "stringValue": other.to_string() }),
                        };
                        json!({ "key": k, "value": attr_val })
                    })
                    .collect::<Vec<_>>(),
                _ => Vec::new(),
            };
            let kind = match s
                .attributes
                .get("span.kind")
                .and_then(|v| v.as_str())
                .unwrap_or("INTERNAL")
            {
                "SERVER" => 2,
                "CLIENT" => 3,
                "PRODUCER" => 4,
                "CONSUMER" => 5,
                _ => 1,
            };
            let status_code = if s.status_code == "ERROR" { 2 } else { 1 };
            let mut obj = serde_json::Map::new();
            obj.insert("traceId".to_string(), json!(s.trace_id));
            obj.insert("spanId".to_string(), json!(s.span_id));
            if !s.parent_span_id.is_empty() {
                obj.insert("parentSpanId".to_string(), json!(s.parent_span_id));
            }
            obj.insert("name".to_string(), json!(s.name));
            obj.insert("kind".to_string(), json!(kind));
            obj.insert("startTimeUnixNano".to_string(), json!(start_ns.to_string()));
            obj.insert("endTimeUnixNano".to_string(), json!(end_ns.to_string()));
            obj.insert("attributes".to_string(), Value::Array(attrs));
            obj.insert(
                "status".to_string(),
                json!({ "code": status_code, "message": s.status_code }),
            );
            Value::Object(obj)
        })
        .collect();

    json!({
        "resourceSpans": [{
            "resource": {
                "attributes": [{
                    "key": "service.name",
                    "value": { "stringValue": service_name }
                }]
            },
            "scopeSpans": [{
                "scope": { "name": "veriledger.telemetry", "version": "0.1.0" },
                "spans": otlp_spans
            }]
        }]
    })
}
