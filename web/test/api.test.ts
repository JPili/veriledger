import test from "node:test";
import assert from "node:assert/strict";
import {
  MAX_WARMUP_ATTEMPTS,
  parseJsonPreservingBigInts,
  pollSnapshotStep,
  subscribeOriginWarmup,
  triggerWarmupRetryNow,
  verifyChain,
  simulateTamper,
  type OriginWarmupState,
} from "../src/lib/api";
import {
  formatDurationFromNs,
  formatMinorUnits,
  parseNsBigInt,
} from "../src/lib/format";
import {
  parseWasmTieOutResponse,
  parseWasmValidateResponse,
  parseWasmVerifyResponse,
} from "../src/lib/wasmVerifier";

test("parseJsonPreservingBigInts keeps 64-bit nanosecond timestamps exact", () => {
  const raw =
    '{"start_time_ns":1797552000123456789,"duration_ns":9223372036854775807,"seq_id":42}';
  const parsed = parseJsonPreservingBigInts(raw) as {
    start_time_ns: string;
    duration_ns: string;
    seq_id: number;
  };
  assert.equal(parsed.start_time_ns, "1797552000123456789");
  assert.equal(parsed.duration_ns, "9223372036854775807");
  assert.equal(parsed.seq_id, 42);
  assert.equal(parseNsBigInt(parsed.start_time_ns), 1797552000123456789n);
});

test("formatMinorUnits and formatDurationFromNs format integers without float drift", () => {
  assert.equal(formatMinorUnits(151250, "EUR"), "1,512.50 EUR");
  assert.equal(formatMinorUnits(16400, "JPY"), "16,400 JPY");
  assert.equal(formatMinorUnits(-505, "USD"), "-5.05 USD");
  assert.equal(formatDurationFromNs(850n), "850 ns");
  assert.equal(formatDurationFromNs(45_200n), "45.2 us");
  assert.equal(formatDurationFromNs(12_340_000n), "12.34 ms");
});

test("interactive endpoints handle 202 warming_up with warmup event + auto-retry", async () => {
  const prevFetch = globalThis.fetch;
  let calls = 0;
  const states: OriginWarmupState[] = [];
  const unsubscribe = subscribeOriginWarmup((s) => states.push({ ...s }));

  globalThis.fetch = (async (_input: RequestInfo | URL, init?: RequestInit) => {
    calls += 1;
    const headers = new Headers(init?.headers);
    assert.ok(headers.get("traceparent"), "traceparent must be sent");

    if (calls === 1) {
      return new Response(
        JSON.stringify({
          status: "warming_up",
          ready: false,
          retry_after_ms: 400,
          phase: "origin_waking",
        }),
        { status: 202, headers: { "Content-Type": "application/json" } }
      );
    }

    return new Response(
      JSON.stringify({
        valid: true,
        checked_count: 3,
        head_seq: 3,
        head_hash: "a".repeat(64),
      }),
      { status: 200, headers: { "Content-Type": "application/json" } }
    );
  }) as typeof fetch;

  try {
    const resultPromise = verifyChain();
    // Allow first attempt to emit warmup state, then wake immediately via Retry Now
    await new Promise((r) => setTimeout(r, 20));
    triggerWarmupRetryNow();
    const res = await resultPromise;

    assert.equal(calls, 2);
    assert.equal(res.valid, true);
    assert.equal(res.checked_count, 3);
    assert.ok(
      states.some(
        (s) => s.active && s.phase === "origin_waking" && s.endpoint === "/api/v1/verify"
      )
    );
    assert.equal(states[states.length - 1].active, false);
  } finally {
    unsubscribe();
    globalThis.fetch = prevFetch;
  }
});

test("mutating requests always attach Content-Type: application/json", async () => {
  const prevFetch = globalThis.fetch;
  let seenContentType: string | null = null;
  globalThis.fetch = (async (_input: RequestInfo | URL, init?: RequestInit) => {
    seenContentType = new Headers(init?.headers).get("content-type");
    return new Response(
      JSON.stringify({
        tampered_seq: 1,
        before_snippet: "a",
        after_snippet: "b",
      }),
      { status: 200, headers: { "Content-Type": "application/json" } }
    );
  }) as typeof fetch;

  try {
    const out = await simulateTamper(1);
    assert.equal(out.tampered_seq, 1);
    assert.equal(seenContentType, "application/json");
  } finally {
    globalThis.fetch = prevFetch;
  }
});

test("wasmVerifier maps WASM error envelopes into structured diagnostics without undefined fields", () => {
  const errJson = JSON.stringify({
    valid: false,
    error: {
      code: "INVALID_INPUT",
      message: "unsupported invoice format 'csv'",
    },
  });

  const tieOut = parseWasmTieOutResponse(errJson);
  assert.equal(tieOut.matched, false);
  assert.equal(tieOut.document_valid, false);
  assert.equal(tieOut.diagnostics.length, 1);
  assert.equal(tieOut.diagnostics[0].rule_id, "INVALID_INPUT");
  assert.equal(tieOut.diagnostics[0].severity, "ERROR");
  assert.match(tieOut.diagnostics[0].message, /unsupported invoice format/);
  assert.deepEqual(tieOut.ledger_lines, []);

  const valOut = parseWasmValidateResponse(errJson);
  assert.equal(valOut.valid, false);
  assert.equal(valOut.diagnostics.length, 1);
  assert.equal(valOut.diagnostics[0].rule_id, "INVALID_INPUT");
  assert.deepEqual(valOut.proposed_lines, []);

  const verifyOut = parseWasmVerifyResponse(errJson);
  assert.equal(verifyOut.valid, false);
  assert.match(verifyOut.reason || "", /INVALID_INPUT/);
});

test("pollSnapshotStep terminates unbounded 202 warming_up loops at MAX_WARMUP_ATTEMPTS", async () => {
  const prevFetch = globalThis.fetch;
  let fetchCalls = 0;

  globalThis.fetch = (async () => {
    fetchCalls += 1;
    return new Response(
      JSON.stringify({
        status: "warming_up",
        ready: false,
        retry_after_ms: 400,
        phase: "origin_waking",
      }),
      { status: 202, headers: { "Content-Type": "application/json" } }
    );
  }) as typeof fetch;

  try {
    let scheduledRetries = 0;
    let exhaustedMessage = "";
    const observedAttempts: number[] = [];

    const runAttempt = async (attempt: number): Promise<void> => {
      let nextAttemptToRun: number | null = null;
      await pollSnapshotStep(attempt, {
        clearTimers: () => {},
        onWarmingUp: ({ attempt: a }) => {
          observedAttempts.push(a);
        },
        scheduleRetry: (nextAttempt) => {
          scheduledRetries += 1;
          nextAttemptToRun = nextAttempt;
        },
        onExhausted: (msg) => {
          exhaustedMessage = msg;
        },
        onReady: () => {
          throw new Error("should not reach onReady");
        },
        onError: (err) => {
          throw err instanceof Error ? err : new Error(String(err));
        },
      });
      if (nextAttemptToRun !== null) {
        await runAttempt(nextAttemptToRun);
      }
    };

    await runAttempt(0);

    assert.equal(MAX_WARMUP_ATTEMPTS, 15);
    assert.equal(fetchCalls, MAX_WARMUP_ATTEMPTS);
    assert.equal(scheduledRetries, MAX_WARMUP_ATTEMPTS - 1);
    assert.equal(observedAttempts.length, MAX_WARMUP_ATTEMPTS - 1);
    assert.match(exhaustedMessage, /WARMING_UP_TIMEOUT/);
  } finally {
    globalThis.fetch = prevFetch;
  }
});
