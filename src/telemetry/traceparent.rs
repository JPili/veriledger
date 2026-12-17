use rand::RngCore;
use serde_json::{Map, Value};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TraceContext {
    pub trace_id: String,
    pub parent_span_id: Option<String>,
    pub span_id: String,
    pub trace_flags: String,
}

impl TraceContext {
    pub fn from_header_or_new(header: Option<&str>) -> Self {
        if let Some(raw) = header
            && let Some((trace_id, parent_id, flags)) = parse_traceparent(raw)
        {
            return Self {
                trace_id,
                parent_span_id: Some(parent_id),
                span_id: generate_span_id(),
                trace_flags: flags,
            };
        }
        Self {
            trace_id: generate_trace_id(),
            parent_span_id: None,
            span_id: generate_span_id(),
            trace_flags: "01".to_string(),
        }
    }

    pub fn child(&self) -> Self {
        Self {
            trace_id: self.trace_id.clone(),
            parent_span_id: Some(self.span_id.clone()),
            span_id: generate_span_id(),
            trace_flags: self.trace_flags.clone(),
        }
    }

    pub fn to_traceparent(&self) -> String {
        format!("00-{}-{}-{}", self.trace_id, self.span_id, self.trace_flags)
    }
}

pub fn parse_traceparent(raw: &str) -> Option<(String, String, String)> {
    let trimmed = raw.trim();
    let parts: Vec<&str> = trimmed.split('-').collect();
    if parts.len() != 4 {
        return None;
    }
    let (version, trace_id, parent_id, flags) = (parts[0], parts[1], parts[2], parts[3]);
    if version != "00" || trace_id.len() != 32 || parent_id.len() != 16 || flags.len() != 2 {
        return None;
    }
    if !is_hex(trace_id) || !is_hex(parent_id) || !is_hex(flags) {
        return None;
    }
    if trace_id.bytes().all(|b| b == b'0') || parent_id.bytes().all(|b| b == b'0') {
        return None;
    }
    Some((
        trace_id.to_ascii_lowercase(),
        parent_id.to_ascii_lowercase(),
        flags.to_ascii_lowercase(),
    ))
}

fn is_hex(s: &str) -> bool {
    s.bytes().all(|b| b.is_ascii_hexdigit())
}

pub fn generate_trace_id() -> String {
    let mut bytes = [0u8; 16];
    rand::thread_rng().fill_bytes(&mut bytes);
    if bytes == [0u8; 16] {
        bytes[15] = 1;
    }
    hex::encode(bytes)
}

pub fn generate_span_id() -> String {
    let mut bytes = [0u8; 8];
    rand::thread_rng().fill_bytes(&mut bytes);
    if bytes == [0u8; 8] {
        bytes[7] = 1;
    }
    hex::encode(bytes)
}

const SENSITIVE_KEYS: &[&str] = &[
    "authorization",
    "cookie",
    "set-cookie",
    "x-api-key",
    "x-origin-secret",
    "proxy-authorization",
    "x-auth-token",
];

pub fn is_sensitive_key(key: &str) -> bool {
    let lower = key.trim().to_ascii_lowercase();
    SENSITIVE_KEYS.iter().any(|&s| lower == s)
}

pub fn redact_header_value(key: &str, value: &str) -> String {
    if is_sensitive_key(key) {
        "[REDACTED]".to_string()
    } else {
        value.to_string()
    }
}

pub fn redact_attributes(value: Value) -> Value {
    match value {
        Value::Object(map) => {
            let mut out = Map::new();
            for (k, v) in map {
                if is_sensitive_key(&k) {
                    out.insert(k, Value::String("[REDACTED]".to_string()));
                } else {
                    out.insert(k, redact_attributes(v));
                }
            }
            Value::Object(out)
        }
        Value::Array(arr) => Value::Array(arr.into_iter().map(redact_attributes).collect()),
        other => other,
    }
}
