use std::collections::VecDeque;

use serde::{Deserialize, Serialize};

pub const OTEL_RING_CAPACITY: usize = 5_000;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SpanRecord {
    pub seq_id: u64,
    pub trace_id: String,
    pub span_id: String,
    pub parent_span_id: String,
    pub name: String,
    pub service_name: String,
    pub status_code: String,
    pub attributes: serde_json::Value,
    pub start_time_ns: i64,
    pub duration_ns: i64,
    pub created_at: String,
}

#[derive(Debug)]
pub struct SpanRingBuffer {
    next_seq_id: u64,
    spans: VecDeque<SpanRecord>,
}

impl Default for SpanRingBuffer {
    fn default() -> Self {
        Self::new()
    }
}

impl SpanRingBuffer {
    pub fn new() -> Self {
        Self {
            next_seq_id: 1,
            spans: VecDeque::with_capacity(256),
        }
    }

    pub fn push(&mut self, mut span: SpanRecord) {
        if span.seq_id == 0 {
            span.seq_id = self.next_seq_id;
        }
        self.next_seq_id = self.next_seq_id.max(span.seq_id + 1);
        if self.spans.len() >= OTEL_RING_CAPACITY {
            self.spans.pop_front();
        }
        self.spans.push_back(span);
    }

    pub fn push_batch(&mut self, batch: Vec<SpanRecord>) {
        for span in batch {
            self.push(span);
        }
    }

    pub fn recent(&self, limit: usize) -> Vec<SpanRecord> {
        let cap = limit.clamp(1, OTEL_RING_CAPACITY);
        self.spans.iter().rev().take(cap).cloned().collect()
    }

    pub fn len(&self) -> usize {
        self.spans.len()
    }

    pub fn is_empty(&self) -> bool {
        self.spans.is_empty()
    }
}
