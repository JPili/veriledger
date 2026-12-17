use std::collections::VecDeque;

use serde::{Deserialize, Serialize};

pub const OTEL_RING_CAPACITY: usize = 5_000;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CompactSpan {
    pub span_seq: u64,
    pub trace_id: String,
    pub span_id: String,
    pub parent_span_id: Option<String>,
    pub service_name: String,
    pub span_name: String,
    pub span_kind: String,
    pub status: String,
    pub start_unix_ms: i64,
    pub duration_us: i64,
    pub attributes: serde_json::Value,
}

#[derive(Debug)]
pub struct SpanRingBuffer {
    next_seq: u64,
    spans: VecDeque<CompactSpan>,
}

impl Default for SpanRingBuffer {
    fn default() -> Self {
        Self::new()
    }
}

impl SpanRingBuffer {
    pub fn new() -> Self {
        Self {
            next_seq: 1,
            spans: VecDeque::with_capacity(256),
        }
    }

    pub fn push(&mut self, mut span: CompactSpan) {
        if span.span_seq == 0 {
            span.span_seq = self.next_seq;
        }
        self.next_seq = self.next_seq.max(span.span_seq + 1);
        if self.spans.len() >= OTEL_RING_CAPACITY {
            self.spans.pop_front();
        }
        self.spans.push_back(span);
    }

    pub fn push_batch(&mut self, batch: Vec<CompactSpan>) {
        for span in batch {
            self.push(span);
        }
    }

    pub fn recent(&self, limit: usize) -> Vec<CompactSpan> {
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
