import test from "node:test";
import assert from "node:assert/strict";
import worker, {
  GlobalGateDO,
  MAX_MUTATING_BODY_BYTES,
  ORIGIN_TIMEOUT_MS,
  SNAPSHOT_CACHE_CONTROL,
  normalizeOriginPrefix,
  resetL1CacheForTests,
  resolveSafeOriginUrl,
  type Env,
} from "../src/index";
import {
  GENESIS_PREV_HASH,
  computeEntryHash,
  isDisallowedEdgeHost,
  parseNeonHttpConfig,
} from "../src/neon-http";
import { BASE_SEPOLIA_RPC_RING, fetchBaseSepoliaUsdcWindow } from "../src/usdc-cron";

class InMemorySqlCursor<T> {
  private readonly rows: T[];
  constructor(rows: T[]) {
    this.rows = rows;
  }
  toArray(): T[] {
    return [...this.rows];
  }
}

class InMemorySqlStorage {
  dailyQuota = new Map<string, number>();
  snapshotCache = new Map<
    string,
    { cache_key: string; cached_at_ms: number; payload_json: string; etag: string }
  >();
  neonAwake = new Map<string, { utc_date: string; last_hit_ms: number; awake_ms: number }>();
  billingState: {
    paused: number;
    last_status: number;
    cooldown_until_ms: number;
    reason: string;
    unreachable_until_ms: number;
  } | null = null;
  wakeState: { last_wake_ms: number; active: number; last_status: number } | null = null;
  readRate = new Map<string, { window_start_ms: number; count: number }>();
  usdcTransfers = new Map<
    string,
    {
      tx_hash: string;
      block_number: number;
      block_hash: string;
      from_addr: string;
      to_addr: string;
      amount_usdc: string;
      basescan_url: string;
      status: string;
      seen_at_ms: number;
    }
  >();
  usdcMeta: {
    window_from: number;
    window_to: number;
    rpc_used: string;
    reorg_detected: number;
    updated_at_ms: number;
  } | null = null;

  exec<T>(query: string, ...bindings: unknown[]): InMemorySqlCursor<T> {
    const q = query.replace(/\s+/g, " ").trim();
    if (q.startsWith("CREATE TABLE IF NOT EXISTS")) {
      return new InMemorySqlCursor<T>([]);
    }
    if (q.startsWith("DELETE FROM daily_quota WHERE utc_date < ?")) {
      const d = String(bindings[0]);
      for (const k of this.dailyQuota.keys()) {
        if (k < d) this.dailyQuota.delete(k);
      }
      return new InMemorySqlCursor<T>([]);
    }
    if (q.startsWith("SELECT count FROM daily_quota WHERE utc_date = ?")) {
      const c = this.dailyQuota.get(String(bindings[0]));
      return new InMemorySqlCursor<T>(c !== undefined ? ([{ count: c }] as T[]) : []);
    }
    if (q.startsWith("INSERT INTO daily_quota")) {
      this.dailyQuota.set(String(bindings[0]), Number(bindings[1]));
      return new InMemorySqlCursor<T>([]);
    }
    if (q.startsWith("SELECT cached_at_ms, payload_json, etag FROM snapshot_cache")) {
      const r = this.snapshotCache.get(String(bindings[0]));
      return new InMemorySqlCursor<T>(r ? ([r] as T[]) : []);
    }
    if (q.startsWith("INSERT INTO snapshot_cache")) {
      const k = String(bindings[0]);
      this.snapshotCache.set(k, {
        cache_key: k,
        cached_at_ms: Number(bindings[1]),
        payload_json: String(bindings[2]),
        etag: String(bindings[3]),
      });
      return new InMemorySqlCursor<T>([]);
    }
    if (q.startsWith("DELETE FROM snapshot_cache WHERE cache_key NOT IN")) {
      return new InMemorySqlCursor<T>([]);
    }
    if (q === "DELETE FROM snapshot_cache") {
      this.snapshotCache.clear();
      return new InMemorySqlCursor<T>([]);
    }
    if (q.startsWith("DELETE FROM snapshot_cache WHERE cache_key = ?")) {
      this.snapshotCache.delete(String(bindings[0]));
      return new InMemorySqlCursor<T>([]);
    }
    if (q.startsWith("DELETE FROM neon_awake_window WHERE utc_date < ?")) {
      const d = String(bindings[0]);
      for (const k of this.neonAwake.keys()) {
        if (k < d) this.neonAwake.delete(k);
      }
      return new InMemorySqlCursor<T>([]);
    }
    if (q.startsWith("SELECT last_hit_ms, awake_ms FROM neon_awake_window")) {
      const r = this.neonAwake.get(String(bindings[0]));
      return new InMemorySqlCursor<T>(r ? ([r] as T[]) : []);
    }
    if (q.startsWith("SELECT awake_ms FROM neon_awake_window")) {
      const r = this.neonAwake.get(String(bindings[0]));
      return new InMemorySqlCursor<T>(r ? ([{ awake_ms: r.awake_ms }] as T[]) : []);
    }
    if (q.startsWith("INSERT INTO neon_awake_window")) {
      const d = String(bindings[0]);
      const prev = this.neonAwake.get(d);
      if (q.includes("DO UPDATE SET awake_ms = excluded.awake_ms") && !q.includes("last_hit_ms = excluded.last_hit_ms")) {
        this.neonAwake.set(d, {
          utc_date: d,
          last_hit_ms: prev?.last_hit_ms ?? Number(bindings[1]),
          awake_ms: Number(bindings[2]),
        });
      } else {
        this.neonAwake.set(d, {
          utc_date: d,
          last_hit_ms: Number(bindings[1]),
          awake_ms: Number(bindings[2]),
        });
      }
      return new InMemorySqlCursor<T>([]);
    }
    if (q.startsWith("SELECT paused, last_status, cooldown_until_ms")) {
      return new InMemorySqlCursor<T>(
        this.billingState ? ([this.billingState] as T[]) : [],
      );
    }
    if (q.startsWith("INSERT INTO billing_state (id, paused, last_status, cooldown_until_ms, reason, unreachable_until_ms) VALUES (1, 1")) {
      this.billingState = {
        paused: 1,
        last_status: Number(bindings[0]),
        cooldown_until_ms: Number(bindings[1]),
        reason: String(bindings[2]),
        unreachable_until_ms: this.billingState?.unreachable_until_ms ?? 0,
      };
      return new InMemorySqlCursor<T>([]);
    }
    if (q.startsWith("INSERT INTO billing_state (id, paused, last_status, cooldown_until_ms, reason, unreachable_until_ms) VALUES (1, 0, 200")) {
      this.billingState = {
        paused: 0,
        last_status: 200,
        cooldown_until_ms: 0,
        reason: "",
        unreachable_until_ms: 0,
      };
      return new InMemorySqlCursor<T>([]);
    }
    if (q.startsWith("INSERT INTO billing_state (id, paused, last_status, cooldown_until_ms, reason, unreachable_until_ms) VALUES (1, 0, ?")) {
      this.billingState = {
        paused: this.billingState?.paused ?? 0,
        last_status: Number(bindings[0]),
        cooldown_until_ms: this.billingState?.cooldown_until_ms ?? 0,
        reason: this.billingState?.reason ?? "",
        unreachable_until_ms: Number(bindings[1]),
      };
      return new InMemorySqlCursor<T>([]);
    }
    if (q.startsWith("SELECT last_wake_ms, active, last_status FROM wake_state")) {
      return new InMemorySqlCursor<T>(
        this.wakeState ? ([this.wakeState] as T[]) : [],
      );
    }
    if (q.startsWith("INSERT INTO wake_state")) {
      this.wakeState = {
        last_wake_ms: Number(bindings[0]),
        active: 1,
        last_status: 202,
      };
      return new InMemorySqlCursor<T>([]);
    }
    if (q.startsWith("UPDATE wake_state SET active = 0, last_status = ?")) {
      if (this.wakeState) {
        this.wakeState.active = 0;
        this.wakeState.last_status = Number(bindings[0]);
      }
      return new InMemorySqlCursor<T>([]);
    }
    if (q.startsWith("DELETE FROM read_rate_window")) {
      const cutoff = Number(bindings[0]);
      for (const [k, v] of this.readRate.entries()) {
        if (v.window_start_ms < cutoff) this.readRate.delete(k);
      }
      return new InMemorySqlCursor<T>([]);
    }
    if (q.startsWith("SELECT window_start_ms, count FROM read_rate_window")) {
      const r = this.readRate.get(String(bindings[0]));
      return new InMemorySqlCursor<T>(r ? ([r] as T[]) : []);
    }
    if (q.startsWith("INSERT INTO read_rate_window")) {
      this.readRate.set(String(bindings[0]), {
        window_start_ms: Number(bindings[1]),
        count: 1,
      });
      return new InMemorySqlCursor<T>([]);
    }
    if (q.startsWith("UPDATE read_rate_window SET count = ?")) {
      const r = this.readRate.get(String(bindings[1]));
      if (r) r.count = Number(bindings[0]);
      return new InMemorySqlCursor<T>([]);
    }
    if (q.startsWith("SELECT tx_hash, block_number, block_hash, from_addr, to_addr, amount_usdc, basescan_url, status FROM base_sepolia_usdc_transfers WHERE block_number >=")) {
      const lo = Number(bindings[0]);
      const hi = Number(bindings[1]);
      const matches = Array.from(this.usdcTransfers.values()).filter(
        (r) => r.block_number >= lo && r.block_number <= hi,
      );
      return new InMemorySqlCursor<T>(matches as T[]);
    }
    if (q.startsWith("SELECT tx_hash, block_number, block_hash, from_addr, to_addr, amount_usdc, basescan_url, status FROM base_sepolia_usdc_transfers ORDER BY")) {
      const lim = Number(bindings[0] ?? 50);
      const sorted = Array.from(this.usdcTransfers.values())
        .sort((a, b) => b.block_number - a.block_number || b.seen_at_ms - a.seen_at_ms)
        .slice(0, lim);
      return new InMemorySqlCursor<T>(sorted as T[]);
    }
    if (q.startsWith("INSERT OR REPLACE INTO base_sepolia_usdc_transfers")) {
      const txHash = String(bindings[0]);
      const isReorgLiteral = q.includes("'REORG_DETECTED'");
      this.usdcTransfers.set(txHash, {
        tx_hash: txHash,
        block_number: Number(bindings[1]),
        block_hash: String(bindings[2]),
        from_addr: String(bindings[3]),
        to_addr: String(bindings[4]),
        amount_usdc: String(bindings[5]),
        basescan_url: String(bindings[6]),
        status: isReorgLiteral ? "REORG_DETECTED" : String(bindings[7]),
        seen_at_ms: Number(isReorgLiteral ? bindings[7] : bindings[8]),
      });
      return new InMemorySqlCursor<T>([]);
    }
    if (q.startsWith("DELETE FROM base_sepolia_usdc_transfers WHERE tx_hash NOT IN")) {
      const lim = Number(bindings[0] ?? 50);
      const keep = new Set(
        Array.from(this.usdcTransfers.values())
          .sort((a, b) => b.block_number - a.block_number || b.seen_at_ms - a.seen_at_ms)
          .slice(0, lim)
          .map((r) => r.tx_hash),
      );
      for (const k of this.usdcTransfers.keys()) {
        if (!keep.has(k)) this.usdcTransfers.delete(k);
      }
      return new InMemorySqlCursor<T>([]);
    }
    if (q.startsWith("SELECT window_from, window_to, rpc_used, reorg_detected FROM base_sepolia_meta")) {
      return new InMemorySqlCursor<T>(this.usdcMeta ? ([this.usdcMeta] as T[]) : []);
    }
    if (q.startsWith("INSERT INTO base_sepolia_meta")) {
      this.usdcMeta = {
        window_from: Number(bindings[0]),
        window_to: Number(bindings[1]),
        rpc_used: String(bindings[2]),
        reorg_detected: Number(bindings[3]),
        updated_at_ms: Number(bindings[4]),
      };
      return new InMemorySqlCursor<T>([]);
    }
    throw new Error(`Unsupported SQL in test shim: ${q}`);
  }
}

function makeCtx(): { ctx: ExecutionContext; pending: Promise<unknown>[] } {
  const pending: Promise<unknown>[] = [];
  const ctx = {
    waitUntil(promise: Promise<unknown>) {
      pending.push(promise);
    },
    passThroughOnException() {},
    props: {},
  } as unknown as ExecutionContext;
  return { ctx, pending };
}

function makeGateDO(
  envOverrides: Partial<Env> = {},
  pending?: Promise<unknown>[],
): {
  gate: GlobalGateDO;
  sql: InMemorySqlStorage;
} {
  const sql = new InMemorySqlStorage();
  const state = {
    storage: { sql },
    waitUntil(promise: Promise<unknown>) {
      if (pending) pending.push(promise);
    },
  } as unknown as DurableObjectState;
  const gate = new GlobalGateDO(state, {
    ORIGIN_API_URL: envOverrides.ORIGIN_API_URL ?? "https://veriledger-origin.onrender.com",
    ORIGIN_API_PREFIX: envOverrides.ORIGIN_API_PREFIX ?? "",
    ORIGIN_SHARED_SECRET: envOverrides.ORIGIN_SHARED_SECRET,
    ORIGIN_SECRET: envOverrides.ORIGIN_SECRET,
    DAILY_WRITE_QUOTA: envOverrides.DAILY_WRITE_QUOTA ?? "300",
    WAKE_MAX_MS: envOverrides.WAKE_MAX_MS ?? "40",
    WAKE_POLL_INTERVAL_MS: envOverrides.WAKE_POLL_INTERVAL_MS ?? "10",
  });
  return { gate, sql };
}

function makeEnv(
  overrides: Partial<Env> = {},
  pending?: Promise<unknown>[],
): { env: Env; gate: GlobalGateDO; sql: InMemorySqlStorage; kvStore: Map<string, string> } {
  const { gate, sql } = makeGateDO(overrides, pending);
  const kvStore = new Map<string, string>();
  const env: Env = {
    ASSETS: {
      fetch: async () =>
        new Response("<html>static-ok</html>", {
          status: 200,
          headers: { "Content-Type": "text/html; charset=utf-8" },
        }),
    } as unknown as Fetcher,
    SANDBOX_WRITE_LIMITER: {
      limit: async () => ({ success: true }),
    } as unknown as RateLimit,
    RL_READ_IP: {
      limit: async () => ({ success: true }),
    } as unknown as RateLimit,
    FALLBACK_KV: {
      get: async (k: string) => kvStore.get(k) ?? null,
      put: async (k: string, v: string) => {
        kvStore.set(k, v);
      },
      delete: async (k: string) => {
        kvStore.delete(k);
      },
    } as unknown as KVNamespace,
    GLOBAL_GATE: {
      idFromName: () => ({ toString: () => "gate-id" }),
      get: () => gate,
    } as unknown as Env["GLOBAL_GATE"],
    ORIGIN_API_URL: "https://veriledger-origin.onrender.com",
    ORIGIN_API_PREFIX: "",
    DAILY_WRITE_QUOTA: "300",
    ...overrides,
  };
  return { env, gate, sql, kvStore };
}

test("normalizeOriginPrefix normalizes standalone and consolidated prefixes", () => {
  assert.equal(normalizeOriginPrefix(undefined), "");
  assert.equal(normalizeOriginPrefix(""), "");
  assert.equal(normalizeOriginPrefix("/"), "");
  assert.equal(normalizeOriginPrefix("veriledger"), "/veriledger");
  assert.equal(normalizeOriginPrefix("/veriledger/"), "/veriledger");
  assert.equal(normalizeOriginPrefix("  /veriledger/// "), "/veriledger");
});

test("loopback and direct IP hosts are blocked in prod to prevent CF 1003", () => {
  const prodReq = new URL("https://veriledger-edge.basespan.workers.dev/api/snapshot");
  assert.equal(resolveSafeOriginUrl(undefined, prodReq), null);
  assert.equal(resolveSafeOriginUrl("", prodReq), null);
  assert.equal(resolveSafeOriginUrl("http://127.0.0.1:8081", prodReq), null);
  assert.equal(resolveSafeOriginUrl("http://localhost:8081", prodReq), null);
  assert.equal(resolveSafeOriginUrl("http://[::1]:8081", prodReq), null);
  assert.equal(resolveSafeOriginUrl("http://0.0.0.0:8081", prodReq), null);
  assert.equal(resolveSafeOriginUrl("https://127.0.0.1:8081", prodReq), null);
  assert.equal(resolveSafeOriginUrl("https://10.0.0.5:8081", prodReq), null);
  assert.equal(
    resolveSafeOriginUrl("http://veriledger-origin.onrender.com", prodReq),
    null,
  );
  assert.equal(
    resolveSafeOriginUrl("https://veriledger-origin.onrender.com/", prodReq),
    "https://veriledger-origin.onrender.com",
  );

  const localReq = new URL("http://127.0.0.1:8787/api/snapshot");
  assert.equal(resolveSafeOriginUrl(undefined, localReq), "http://127.0.0.1:8081");
  assert.equal(
    resolveSafeOriginUrl("http://127.0.0.1:8081/", localReq),
    "http://127.0.0.1:8081",
  );

  assert.equal(isDisallowedEdgeHost("127.0.0.1"), true);
  assert.equal(isDisallowedEdgeHost("[::1]"), true);
  assert.equal(isDisallowedEdgeHost("ep-cool-leaf.us-east-2.aws.neon.tech"), false);
});

test("parseNeonHttpConfig handles postgres:// and https:// safely", () => {
  const fromPg = parseNeonHttpConfig(
    "postgres://user:pass@ep-demo-123.us-east-2.aws.neon.tech/neondb?sslmode=require",
  );
  assert.ok(fromPg);
  assert.equal(fromPg.endpoint, "https://ep-demo-123.us-east-2.aws.neon.tech/sql");
  assert.ok(fromPg.connectionString?.startsWith("postgres://"));

  const fromHttps = parseNeonHttpConfig(
    "https://ep-demo-123.us-east-2.aws.neon.tech/sql",
    "postgres://user:pass@ep-demo-123.us-east-2.aws.neon.tech/neondb",
  );
  assert.ok(fromHttps);
  assert.equal(fromHttps.endpoint, "https://ep-demo-123.us-east-2.aws.neon.tech/sql");
  assert.ok(fromHttps.connectionString?.startsWith("postgres://"));

  assert.equal(parseNeonHttpConfig("postgres://u:p@127.0.0.1:5432/db"), null);
  assert.equal(parseNeonHttpConfig("http://ep-demo.aws.neon.tech/sql"), null);
});

test("GET /api/snapshot serves direct Neon HTTP read with L1 RAM + L2 GlobalGateDO cache and zero Render wakes", async () => {
  resetL1CacheForTests();
  const prevFetch = globalThis.fetch;

  const canonical = JSON.stringify({
    currency_totals: { EUR: { credit_cents: 1000, debit_cents: 1000 } },
    idempotency_key: "k-1",
    lines: [
      { account_code: "1000:Cash", direction: "DEBIT", amount_cents: 1000, currency: "EUR" },
      { account_code: "4000:Rev", direction: "CREDIT", amount_cents: 1000, currency: "EUR" },
    ],
    metadata: { invoice: "INV-1" },
    source_service: "actguard",
  });
  const ts = "2026-12-18T00:00:00.000000Z";
  const validHash = await computeEntryHash(GENESIS_PREV_HASH, 1, canonical, ts);

  const calls: string[] = [];
  globalThis.fetch = (async (input: RequestInfo | URL, init?: RequestInit) => {
    const url = typeof input === "string" ? input : input.toString();
    calls.push(url);
    assert.equal(url, "https://ep-demo.aws.neon.tech/sql");
    assert.equal(init?.method, "POST");
    assert.ok(init?.signal, "Neon fetch must attach AbortSignal.timeout");

    return new Response(
      JSON.stringify({
        rows: [
          {
            head_seq: "1",
            head_hash: validHash,
            tamper_count: "0",
            entries: [
              {
                seq: 1,
                idempotency_key: "k-1",
                source_service: "actguard",
                correlation_id: "act-1",
                prev_hash: GENESIS_PREV_HASH,
                entry_hash: validHash,
                canonical_json: canonical,
                timestamp_utc: ts,
                lines: [
                  { account_code: "1000:Cash", direction: "DEBIT", amount_cents: 1000, currency: "EUR" },
                  { account_code: "4000:Rev", direction: "CREDIT", amount_cents: 1000, currency: "EUR" },
                ],
                kafka_offset: 0,
              },
            ],
            balances: [
              {
                account_code: "1000:Cash",
                currency: "EUR",
                debit_cents: 1000,
                credit_cents: 0,
                net_cents: 1000,
              },
            ],
            recent_traces: [
              {
                seq_id: 1,
                trace_id: "4bf92f3577b34da6a3ce929d0e0e4736",
                span_id: "00f067aa0ba902b7",
                parent_span_id: "",
                name: "HTTP POST /api/v1/entries",
                service_name: "veriledger",
                status_code: "OK",
                attributes: { "http.status_code": 201 },
                start_time_ns: "1797552000123456789",
                duration_ns: "450000",
                created_at: ts,
              },
            ],
          },
        ],
      }),
      { status: 200, headers: { "Content-Type": "application/json" } },
    );
  }) as typeof fetch;

  try {
    const { ctx, pending } = makeCtx();
    const { env } = makeEnv(
      { NEON_HTTP_URL: "postgres://ro:secret@ep-demo.aws.neon.tech/neondb?sslmode=require" },
      pending,
    );
    const req = new Request("https://veriledger-edge.basespan.workers.dev/api/snapshot");

    const resp = await worker.fetch(req, env, ctx);
    await Promise.all(pending);

    assert.equal(resp.status, 200);
    assert.equal(resp.headers.get("X-Snapshot-Source"), "neon-http");
    assert.equal(resp.headers.get("X-Edge-Cache"), "MISS");
    assert.equal(resp.headers.get("X-Demo-Runtime"), "live-origin");
    assert.equal(resp.headers.get("Cache-Control"), SNAPSHOT_CACHE_CONTROL);
    assert.equal(calls.length, 1);

    const body = (await resp.json()) as Record<string, unknown>;
    assert.equal(body.status, "ready");
    assert.equal(body.head_seq, 1);
    assert.equal(body.chain_valid, true);
    assert.equal(body.tamper_active, false);
    assert.equal((body.fixtures as unknown[]).length, 6);
    const traces = body.recent_traces as Array<{ start_time_ns: string }>;
    assert.equal(traces[0].start_time_ns, "1797552000123456789");

    // Second request hits L2 DO cache even after L1 isolate eviction -> 0 extra fetches!
    resetL1CacheForTests();
    const { ctx: ctx2 } = makeCtx();
    const cachedResp = await worker.fetch(req, env, ctx2);
    assert.equal(cachedResp.status, 200);
    assert.equal(cachedResp.headers.get("X-Edge-Cache"), "HIT");
    assert.equal(calls.length, 1);
  } finally {
    globalThis.fetch = prevFetch;
  }
});

test("Origin timeout triggers 202 warming_up (retry_after_ms=3000) and GlobalGateDO wake with prefix + secret", async () => {
  resetL1CacheForTests();
  const prevFetch = globalThis.fetch;

  const seen: Array<{ url: string; secret: string | null; hasSignal: boolean }> = [];
  globalThis.fetch = (async (input: RequestInfo | URL, init?: RequestInit) => {
    const url = typeof input === "string" ? input : input.toString();
    const headers = new Headers(init?.headers);
    seen.push({
      url,
      secret: headers.get("X-Origin-Secret"),
      hasSignal: Boolean(init?.signal),
    });

    if (url.endsWith("/api/snapshot")) {
      throw new DOMException("The operation was aborted due to timeout", "TimeoutError");
    }
    return new Response(JSON.stringify({ status: "ok" }), { status: 200 });
  }) as typeof fetch;

  try {
    const { ctx, pending } = makeCtx();
    const { env } = makeEnv(
      {
        ORIGIN_API_URL: "https://actguard-consolidated.onrender.com",
        ORIGIN_API_PREFIX: "/veriledger",
        ORIGIN_SHARED_SECRET: "top-secret-origin-key",
      },
      pending,
    );
    const req = new Request("https://veriledger-edge.basespan.workers.dev/api/snapshot", {
      headers: { "X-Origin-Secret": "attacker-spoof" },
    });

    const resp = await worker.fetch(req, env, ctx);
    await Promise.all(pending);

    assert.equal(resp.status, 202);
    assert.equal(resp.headers.get("X-Demo-Runtime"), "warming-up");
    assert.equal(resp.headers.get("Cache-Control"), "no-store");
    assert.equal(resp.headers.get("Retry-After"), "3");
    const body = (await resp.json()) as Record<string, unknown>;
    assert.equal(body.status, "warming_up");
    assert.equal(body.retry_after_ms, 3000);
    assert.equal(ORIGIN_TIMEOUT_MS, 2500);

    assert.equal(seen.length, 2);
    assert.equal(
      seen[0].url,
      "https://actguard-consolidated.onrender.com/veriledger/api/snapshot",
    );
    assert.equal(seen[0].secret, "top-secret-origin-key");
    assert.equal(seen[0].hasSignal, true);
    assert.equal(
      seen[1].url,
      "https://actguard-consolidated.onrender.com/veriledger/healthz",
    );
    assert.equal(seen[1].secret, "top-secret-origin-key");
  } finally {
    globalThis.fetch = prevFetch;
  }
});

test("Mutating endpoints enforce Sec-Fetch-Site, Origin, 415 Content-Type, 16KB cap, and purge L1/L2 snapshot cache on 2xx", async () => {
  resetL1CacheForTests();
  const prevFetch = globalThis.fetch;

  let upstreamCalled = 0;
  globalThis.fetch = (async () => {
    upstreamCalled += 1;
    return new Response(JSON.stringify({ ok: true }), {
      status: 201,
      headers: {
        "Content-Type": "application/json",
        Server: "leaky-origin",
      },
    });
  }) as typeof fetch;

  try {
    const { ctx, pending } = makeCtx();
    const { env, gate, sql } = makeEnv({ ORIGIN_API_PREFIX: "/veriledger" }, pending);
    await gate.putCache("GET:/api/snapshot", Date.now(), "{}", 'W/"seed"');
    assert.equal(sql.snapshotCache.size, 1);

    const url = "https://veriledger-edge.basespan.workers.dev/api/v1/entries";

    const missingOriginCtx = await worker.fetch(
      new Request(url, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: "{}",
      }),
      env,
      makeCtx().ctx,
    );
    assert.equal(missingOriginCtx.status, 403);

    const crossSite = await worker.fetch(
      new Request(url, {
        method: "POST",
        headers: {
          "Content-Type": "application/json",
          "Sec-Fetch-Site": "cross-site",
        },
        body: "{}",
      }),
      env,
      makeCtx().ctx,
    );
    assert.equal(crossSite.status, 403);

    const badOrigin = await worker.fetch(
      new Request(url, {
        method: "POST",
        headers: {
          "Content-Type": "application/json",
          Origin: "https://evil.example",
        },
        body: "{}",
      }),
      env,
      makeCtx().ctx,
    );
    assert.equal(badOrigin.status, 403);

    const wrongType = await worker.fetch(
      new Request(url, {
        method: "POST",
        headers: {
          "Content-Type": "text/plain",
          "Sec-Fetch-Site": "same-origin",
        },
        body: "hello",
      }),
      env,
      makeCtx().ctx,
    );
    assert.equal(wrongType.status, 415);

    const tooLarge = await worker.fetch(
      new Request(url, {
        method: "POST",
        headers: {
          "Content-Type": "application/json",
          "Sec-Fetch-Site": "same-origin",
        },
        body: "x".repeat(MAX_MUTATING_BODY_BYTES + 1),
      }),
      env,
      makeCtx().ctx,
    );
    assert.equal(tooLarge.status, 413);
    assert.equal(upstreamCalled, 0);

    const okWrite = await worker.fetch(
      new Request(url, {
        method: "POST",
        headers: {
          "Content-Type": "application/json; charset=utf-8",
          "Sec-Fetch-Site": "same-origin",
          Origin: "https://veriledger-edge.basespan.workers.dev",
        },
        body: JSON.stringify({ test: true }),
      }),
      env,
      ctx,
    );
    await Promise.all(pending);

    assert.equal(okWrite.status, 201);
    assert.equal(okWrite.headers.get("server"), null);
    assert.equal(okWrite.headers.get("X-Content-Type-Options"), "nosniff");
    assert.equal(upstreamCalled, 1);
    assert.equal(sql.snapshotCache.size, 0);
  } finally {
    globalThis.fetch = prevFetch;
  }
});

test("Prod loopback ORIGIN_API_URL returns clean 503 without calling fetch (zero CF 1003)", async () => {
  const prevFetch = globalThis.fetch;
  let fetchCalled = false;
  globalThis.fetch = (async () => {
    fetchCalled = true;
    return new Response("should not happen", { status: 500 });
  }) as typeof fetch;

  try {
    const { env } = makeEnv({ ORIGIN_API_URL: "http://127.0.0.1:8081" });
    const req = new Request("https://veriledger-edge.basespan.workers.dev/api/v1/verify");
    const resp = await worker.fetch(req, env, makeCtx().ctx);
    assert.equal(resp.status, 503);
    assert.equal(fetchCalled, false);
  } finally {
    globalThis.fetch = prevFetch;
  }
});

test("GET /api/v1/validate/fixtures returns 6 static fixtures without waking origin", async () => {
  const prevFetch = globalThis.fetch;
  let fetchCalled = false;
  globalThis.fetch = (async () => {
    fetchCalled = true;
    return new Response("nope", { status: 500 });
  }) as typeof fetch;

  try {
    const { env } = makeEnv();
    const req = new Request(
      "https://veriledger-edge.basespan.workers.dev/api/v1/validate/fixtures",
    );
    const resp = await worker.fetch(req, env, makeCtx().ctx);
    assert.equal(resp.status, 200);
    assert.equal(fetchCalled, false);
    const fixtures = (await resp.json()) as unknown[];
    assert.equal(fixtures.length, 6);
  } finally {
    globalThis.fetch = prevFetch;
  }
});

test("Neon snapshot fallback returns 202 warming_up when Neon fails and origin times out", async () => {
  resetL1CacheForTests();
  const prevFetch = globalThis.fetch;

  const calledUrls: string[] = [];
  globalThis.fetch = (async (input: RequestInfo | URL) => {
    const url = typeof input === "string" ? input : input.toString();
    calledUrls.push(url);
    if (url.includes("neon.tech")) {
      return new Response("db overloaded", { status: 503 });
    }
    if (url.endsWith("/api/v1/snapshot")) {
      throw new DOMException("Timeout", "TimeoutError");
    }
    return new Response(JSON.stringify({ status: "ok" }), { status: 200 });
  }) as typeof fetch;

  try {
    const { ctx, pending } = makeCtx();
    const { env } = makeEnv(
      { NEON_HTTP_URL: "postgres://ro:pw@ep-demo.aws.neon.tech/neondb?sslmode=require" },
      pending,
    );
    const req = new Request("https://veriledger-edge.basespan.workers.dev/api/v1/snapshot");
    const resp = await worker.fetch(req, env, ctx);
    await Promise.all(pending);

    assert.equal(resp.status, 202);
    assert.equal(calledUrls.length, 3);
    assert.ok(calledUrls[0].includes("neon.tech/sql"));
    assert.ok(calledUrls[1].endsWith("/api/v1/snapshot"));
    assert.ok(calledUrls[2].endsWith("/readyz"));
  } finally {
    globalThis.fetch = prevFetch;
  }
});

test("Neon direct read detects 1-bit tampered canonical_json via WebCrypto SHA-256", async () => {
  resetL1CacheForTests();
  const prevFetch = globalThis.fetch;

  const origCanonical = '{"idempotency_key":"k-1","metadata":{}}';
  const ts = "2026-12-18T00:00:00.000000Z";
  const origHash = await computeEntryHash(GENESIS_PREV_HASH, 1, origCanonical, ts);

  globalThis.fetch = (async () =>
    new Response(
      JSON.stringify({
        rows: [
          {
            head_seq: "1",
            head_hash: origHash,
            tamper_count: "0",
            entries: [
              {
                seq: 1,
                idempotency_key: "k-1",
                source_service: "actguard",
                correlation_id: "c-1",
                prev_hash: GENESIS_PREV_HASH,
                entry_hash: origHash,
                canonical_json: '{"idempotency_key":"k-2","metadata":{}}',
                timestamp_utc: ts,
                lines: [],
                kafka_offset: 0,
              },
            ],
            balances: [],
            recent_traces: [],
          },
        ],
      }),
      { status: 200, headers: { "Content-Type": "application/json" } },
    )) as typeof fetch;

  try {
    const { ctx, pending } = makeCtx();
    const { env } = makeEnv(
      { NEON_HTTP_URL: "postgres://ro:pw@ep-demo.aws.neon.tech/neondb?sslmode=require" },
      pending,
    );
    const resp = await worker.fetch(
      new Request("https://veriledger-edge.basespan.workers.dev/api/snapshot"),
      env,
      ctx,
    );
    await Promise.all(pending);

    assert.equal(resp.status, 200);
    const body = (await resp.json()) as Record<string, unknown>;
    assert.equal(body.chain_valid, false);
  } finally {
    globalThis.fetch = prevFetch;
  }
});

test("Streaming body > 16 KB without Content-Length is rejected with 413", async () => {
  const stream = new ReadableStream<Uint8Array>({
    start(controller) {
      controller.enqueue(new Uint8Array(10_000).fill(97));
      controller.enqueue(new Uint8Array(10_000).fill(98));
      controller.close();
    },
  });
  const req = new Request(
    "https://veriledger-edge.basespan.workers.dev/api/v1/entries",
    {
      method: "POST",
      headers: {
        "Content-Type": "application/json",
        "Sec-Fetch-Site": "same-origin",
      },
      body: stream,
      // @ts-expect-error Node fetch requires duplex for ReadableStream bodies
      duplex: "half",
    },
  );
  const { env } = makeEnv();
  const resp = await worker.fetch(req, env, makeCtx().ctx);
  assert.equal(resp.status, 413);
});

test("U5 Base-Sepolia Cron fails over RPC ring (never drpc.org), detects reorg, and serves /api/v1/chain/usdc-stream with 0 Neon/origin wakes", async () => {
  resetL1CacheForTests();
  const prevFetch = globalThis.fetch;

  assert.equal(BASE_SEPOLIA_RPC_RING.some((u) => u.includes("drpc.org")), false);
  assert.deepEqual(BASE_SEPOLIA_RPC_RING, [
    "https://base-sepolia-rpc.publicnode.com",
    "https://sepolia.base.org",
    "https://base-sepolia.gateway.tenderly.co",
    "https://base-sepolia.api.onfinality.io/public",
  ]);

  let currentBlockHash = "0x" + "1".repeat(64);
  const calledRpcs: string[] = [];

  globalThis.fetch = (async (input: RequestInfo | URL, init?: RequestInit) => {
    const url = typeof input === "string" ? input : input.toString();
    calledRpcs.push(url);
    if (url.includes("publicnode.com")) {
      return new Response("down", { status: 503 });
    }
    const rpcReq = JSON.parse(String(init?.body ?? "{}")) as {
      method: string;
      params: unknown[];
    };
    if (rpcReq.method === "eth_blockNumber") {
      return new Response(JSON.stringify({ jsonrpc: "2.0", id: 1, result: "0x4822a22" }), {
        status: 200,
      });
    }
    if (rpcReq.method === "eth_getLogs") {
      const filter = rpcReq.params[0] as { fromBlock: string; toBlock: string };
      const from = Number.parseInt(filter.fromBlock, 16);
      const to = Number.parseInt(filter.toBlock, 16);
      assert.equal(to - from, 149);
      assert.equal(to - from + 1, 150);
      return new Response(
        JSON.stringify({
          jsonrpc: "2.0",
          id: 1,
          result: [
            {
              transactionHash: "0x" + "a".repeat(64),
              blockNumber: "0x4822a00",
              blockHash: currentBlockHash,
              topics: [
                "0xddf252ad1be2c89b69c2b068fc378daa952ba7f163c4a11628f55a4df523b3ef",
                "0x0000000000000000000000001111111111111111111111111111111111111111",
                "0x0000000000000000000000002222222222222222222222222222222222222222",
              ],
              data: "0x000000000000000000000000000000000000000000000000000000000042c1d8",
            },
          ],
        }),
        { status: 200 },
      );
    }
    return new Response("unexpected", { status: 500 });
  }) as typeof fetch;

  try {
    const { ctx, pending } = makeCtx();
    const { env } = makeEnv({}, pending);

    await worker.scheduled(
      { cron: "*/15 * * * *", scheduledTime: Date.now(), noRetry: () => {} } as ScheduledController,
      env,
      ctx,
    );
    await Promise.all(pending);

    assert.ok(calledRpcs.includes("https://base-sepolia-rpc.publicnode.com"));
    assert.ok(calledRpcs.includes("https://sepolia.base.org"));

    const streamResp = await worker.fetch(
      new Request("https://veriledger-edge.basespan.workers.dev/api/v1/chain/usdc-stream"),
      env,
      makeCtx().ctx,
    );
    assert.equal(streamResp.status, 200);
    const streamJson = (await streamResp.json()) as {
      network: string;
      contract: string;
      rpc_used: string;
      reorg_detected: boolean;
      transfers: Array<{ amount_usdc: string; status: string; basescan_url: string }>;
    };
    assert.equal(streamJson.network, "base-sepolia");
    assert.equal(streamJson.contract, "0x036CbD53842c5426634e7929541eC2318f3dCF7e");
    assert.equal(streamJson.rpc_used, "https://sepolia.base.org");
    assert.equal(streamJson.reorg_detected, false);
    assert.equal(streamJson.transfers[0].amount_usdc, "4.375000");
    assert.equal(streamJson.transfers[0].status, "FINALIZED");
    assert.ok(streamJson.transfers[0].basescan_url.startsWith("https://sepolia.basescan.org/tx/"));

    // Simulate reorg on overlapping block hash change
    currentBlockHash = "0x" + "2".repeat(64);
    const { ctx: ctx2, pending: pending2 } = makeCtx();
    await worker.scheduled(
      { cron: "*/15 * * * *", scheduledTime: Date.now(), noRetry: () => {} } as ScheduledController,
      env,
      ctx2,
    );
    await Promise.all(pending2);

    resetL1CacheForTests();
    const reorgResp = await worker.fetch(
      new Request("https://veriledger-edge.basespan.workers.dev/api/v1/chain/usdc-stream"),
      env,
      makeCtx().ctx,
    );
    const reorgJson = (await reorgResp.json()) as {
      reorg_detected: boolean;
      transfers: Array<{ status: string }>;
    };
    assert.equal(reorgJson.reorg_detected, true);
    assert.ok(reorgJson.transfers.some((t) => t.status === "REORG_DETECTED"));
  } finally {
    globalThis.fetch = prevFetch;
  }
});

test("Enforces wasm-unsafe-eval CSP on static assets, 11.5h/d Neon cap, KV force, and 403 app-vs-CloudRun disambiguation", async () => {
  resetL1CacheForTests();
  const prevFetch = globalThis.fetch;

  try {
    const { env, gate, sql, kvStore } = makeEnv({
      NEON_HTTP_URL: "postgres://ro:pw@ep-demo.aws.neon.tech/neondb?sslmode=require",
    });

    // 1. Static assets include 'wasm-unsafe-eval' in CSP
    const assetResp = await worker.fetch(
      new Request("https://veriledger-edge.basespan.workers.dev/"),
      env,
      makeCtx().ctx,
    );
    assert.ok(
      assetResp.headers.get("Content-Security-Policy")?.includes("'wasm-unsafe-eval'"),
    );

    // 2. 11.5h/d (41,400,000 ms) Neon awake cap trips Tier-2 BEFORE Neon fetch
    let fetchCalls = 0;
    globalThis.fetch = (async () => {
      fetchCalls += 1;
      return new Response("should not be called", { status: 500 });
    }) as typeof fetch;

    const today = new Date().toISOString().slice(0, 10);
    sql.neonAwake.set(today, {
      utc_date: today,
      last_hit_ms: Date.now(),
      awake_ms: 41_400_000,
    });
    const neonCappedResp = await worker.fetch(
      new Request("https://veriledger-edge.basespan.workers.dev/api/snapshot"),
      env,
      makeCtx().ctx,
    );
    assert.equal(neonCappedResp.status, 200);
    assert.equal(neonCappedResp.headers.get("X-Demo-Runtime"), "edge-fallback");
    assert.equal(neonCappedResp.headers.get("X-Fallback-Reason"), "neon-awake-cap");
    assert.equal(fetchCalls, 0);

    // 3. Direct proxy app 403 JSON passes through; Cloud Run HTML 403 sets billing_paused -> Tier-2 200
    sql.neonAwake.clear();
    globalThis.fetch = (async () =>
      new Response(JSON.stringify({ error: "four_eyes_violation" }), {
        status: 403,
        headers: { "Content-Type": "application/json" },
      })) as typeof fetch;

    const app403Resp = await worker.fetch(
      new Request("https://veriledger-edge.basespan.workers.dev/api/v1/verify"),
      env,
      makeCtx().ctx,
    );
    assert.equal(app403Resp.status, 403);
    assert.equal((await app403Resp.json() as { error: string }).error, "four_eyes_violation");

    globalThis.fetch = (async () =>
      new Response("<html>403 Billing Paused</html>", {
        status: 403,
        headers: { "Content-Type": "text/html" },
      })) as typeof fetch;
    const html403Resp = await worker.fetch(
      new Request("https://veriledger-edge.basespan.workers.dev/api/v1/verify"),
      env,
      makeCtx().ctx,
    );
    assert.equal(html403Resp.status, 200);
    assert.equal(html403Resp.headers.get("X-Demo-Runtime"), "edge-fallback");
    assert.equal(html403Resp.headers.get("X-Fallback-Reason"), "billing-paused-403");

    // 4. probeOriginUntilAwake immediately aborts on 403 and sets billing_paused
    sql.billingState = null;
    const probeRes = await gate.probeOriginUntilAwake(
      "https://veriledger-origin.onrender.com",
      "",
      null,
    );
    assert.equal(probeRes.billing_paused, true);
    assert.equal(probeRes.status, 403);

    // 5. FORCE_EDGE_FALLBACK=true -> Tier-2 kv-force on both /api/snapshot and /api/v1/chain/usdc-stream
    kvStore.set("FORCE_EDGE_FALLBACK", "true");
    const kvResp = await worker.fetch(
      new Request("https://veriledger-edge.basespan.workers.dev/api/snapshot"),
      env,
      makeCtx().ctx,
    );
    assert.equal(kvResp.status, 200);
    assert.equal(kvResp.headers.get("X-Fallback-Reason"), "kv-force");

    const usdcKvResp = await worker.fetch(
      new Request("https://veriledger-edge.basespan.workers.dev/api/v1/chain/usdc-stream"),
      env,
      makeCtx().ctx,
    );
    assert.equal(usdcKvResp.status, 200);
    assert.equal(usdcKvResp.headers.get("X-Demo-Runtime"), "edge-fallback");
    assert.equal(usdcKvResp.headers.get("X-Fallback-Reason"), "kv-force");

    // 6. billing_paused without KV force -> /api/v1/chain/usdc-stream emits edge-fallback + billing-paused-403
    kvStore.delete("FORCE_EDGE_FALLBACK");
    await gate.setBillingPaused(403, "billing-paused-403");
    const usdcBillingResp = await worker.fetch(
      new Request("https://veriledger-edge.basespan.workers.dev/api/v1/chain/usdc-stream"),
      env,
      makeCtx().ctx,
    );
    assert.equal(usdcBillingResp.status, 200);
    assert.equal(usdcBillingResp.headers.get("X-Demo-Runtime"), "edge-fallback");
    assert.equal(usdcBillingResp.headers.get("X-Fallback-Reason"), "billing-paused-403");
  } finally {
    globalThis.fetch = prevFetch;
  }
});

test("Enforces separate 60/60s GET vs 6/60s write limiters, 300/day DO cap, 402/404 fail-fast, drpc.org skip, and 100% KV fallback across endpoints", async () => {
  resetL1CacheForTests();
  const prevFetch = globalThis.fetch;

  try {
    let originCalls = 0;
    globalThis.fetch = (async () => {
      originCalls += 1;
      return new Response(JSON.stringify({ ok: true, valid: true }), {
        status: 200,
        headers: { "Content-Type": "application/json" },
      });
    }) as typeof fetch;

    const ipCounts = new Map<string, number>();
    const { env, sql, kvStore } = makeEnv({
      RL_READ_IP: undefined,
      SANDBOX_WRITE_LIMITER: {
        limit: async ({ key }: { key: string }) => {
          const next = (ipCounts.get(key) ?? 0) + 1;
          ipCounts.set(key, next);
          return { success: next <= 6 };
        },
      } as unknown as RateLimit,
    });

    // 1. Exhaust 6/60s write limiter on IP-A -> 7th write returns 429, while GET /api/v1/verify remains 200
    for (let i = 0; i < 6; i++) {
      const w = await worker.fetch(
        new Request("https://veriledger-edge.basespan.workers.dev/api/v1/entries", {
          method: "POST",
          headers: {
            "Content-Type": "application/json",
            "Sec-Fetch-Site": "same-origin",
            "CF-Connecting-IP": "198.51.100.81",
          },
          body: "{}",
        }),
        env,
        makeCtx().ctx,
      );
      assert.equal(w.status, 200);
    }
    const writeBlocked = await worker.fetch(
      new Request("https://veriledger-edge.basespan.workers.dev/api/v1/entries", {
        method: "POST",
        headers: {
          "Content-Type": "application/json",
          "Sec-Fetch-Site": "same-origin",
          "CF-Connecting-IP": "198.51.100.81",
        },
        body: "{}",
      }),
      env,
      makeCtx().ctx,
    );
    assert.equal(writeBlocked.status, 429);

    const readAfterWriteCap = await worker.fetch(
      new Request("https://veriledger-edge.basespan.workers.dev/api/v1/verify", {
        headers: { "CF-Connecting-IP": "198.51.100.81" },
      }),
      env,
      makeCtx().ctx,
    );
    assert.equal(readAfterWriteCap.status, 200);

    // 2. Separate 60/60s GET limiter via DO read_rate_window on IP-B -> 61st GET returns 429, write still 200
    for (let i = 0; i < 60; i++) {
      const r = await worker.fetch(
        new Request("https://veriledger-edge.basespan.workers.dev/api/v1/verify", {
          headers: { "CF-Connecting-IP": "198.51.100.82" },
        }),
        env,
        makeCtx().ctx,
      );
      assert.equal(r.status, 200);
    }
    const get61 = await worker.fetch(
      new Request("https://veriledger-edge.basespan.workers.dev/api/v1/verify", {
        headers: { "CF-Connecting-IP": "198.51.100.82" },
      }),
      env,
      makeCtx().ctx,
    );
    assert.equal(get61.status, 429);
    assert.equal(get61.headers.get("Retry-After"), "60");

    const writeOnReadCappedIp = await worker.fetch(
      new Request("https://veriledger-edge.basespan.workers.dev/api/v1/entries", {
        method: "POST",
        headers: {
          "Content-Type": "application/json",
          "Sec-Fetch-Site": "same-origin",
          "CF-Connecting-IP": "198.51.100.82",
        },
        body: "{}",
      }),
      env,
      makeCtx().ctx,
    );
    assert.equal(writeOnReadCappedIp.status, 200);

    // 3. 300/UTC-day DO write quota triggers Tier-2 daily-write-cap HTTP 200
    const today = new Date().toISOString().slice(0, 10);
    sql.dailyQuota.set(today, 300);
    const originBeforeDaily = originCalls;
    const dailyCapResp = await worker.fetch(
      new Request("https://veriledger-edge.basespan.workers.dev/api/v1/entries", {
        method: "POST",
        headers: {
          "Content-Type": "application/json",
          "Sec-Fetch-Site": "same-origin",
          "CF-Connecting-IP": "198.51.100.83",
        },
        body: "{}",
      }),
      env,
      makeCtx().ctx,
    );
    assert.equal(dailyCapResp.status, 200);
    assert.equal(dailyCapResp.headers.get("X-Demo-Runtime"), "edge-fallback");
    assert.equal(dailyCapResp.headers.get("X-Fallback-Reason"), "daily-write-cap");
    assert.equal(originCalls, originBeforeDaily);

    // 4. 402 on API and non-JSON 404 on /healthz (-> /readyz) fail-fast to Tier-2 HTTP 200;
    //    non-health plain-text 404 on /api/v1/verify passes through without poisoning billingState;
    //    app {"error":"forbidden"} passes through as 403
    sql.billingState = null;
    globalThis.fetch = (async () =>
      new Response("<html>402</html>", {
        status: 402,
        headers: { "Content-Type": "text/html" },
      })) as typeof fetch;
    const r402 = await worker.fetch(
      new Request("https://veriledger-edge.basespan.workers.dev/api/v1/verify", {
        headers: { "CF-Connecting-IP": "198.51.100.84" },
      }),
      env,
      makeCtx().ctx,
    );
    assert.equal(r402.status, 200);
    assert.equal(r402.headers.get("X-Demo-Runtime"), "edge-fallback");
    assert.equal(r402.headers.get("X-Fallback-Reason"), "billing-paused-403");

    sql.billingState = null;
    let healthProbeUrl = "";
    globalThis.fetch = (async (input: RequestInfo | URL) => {
      healthProbeUrl = typeof input === "string" ? input : input.toString();
      return new Response("<html>404</html>", {
        status: 404,
        headers: { "Content-Type": "text/html" },
      });
    }) as typeof fetch;
    const health404 = await worker.fetch(
      new Request("https://veriledger-edge.basespan.workers.dev/healthz", {
        headers: { "CF-Connecting-IP": "198.51.100.84" },
      }),
      env,
      makeCtx().ctx,
    );
    assert.equal(health404.status, 200);
    assert.equal(health404.headers.get("X-Demo-Runtime"), "edge-fallback");
    assert.equal(health404.headers.get("X-Fallback-Reason"), "billing-paused-403");
    assert.ok(healthProbeUrl.endsWith("/readyz"));
    assert.equal(sql.billingState?.paused, 1);

    // Non-health plain-text 404 passes through with X-Demo-Runtime: live-origin and does NOT poison billingState
    sql.billingState = null;
    globalThis.fetch = (async () =>
      new Response("plain not found", {
        status: 404,
        headers: { "Content-Type": "text/plain" },
      })) as typeof fetch;
    const nonHealth404 = await worker.fetch(
      new Request("https://veriledger-edge.basespan.workers.dev/api/v1/verify", {
        headers: { "CF-Connecting-IP": "198.51.100.84" },
      }),
      env,
      makeCtx().ctx,
    );
    assert.equal(nonHealth404.status, 404);
    assert.equal(nonHealth404.headers.get("X-Demo-Runtime"), "live-origin");
    assert.equal(nonHealth404.headers.get("Cache-Control"), "no-store");
    assert.equal(await nonHealth404.text(), "plain not found");
    assert.equal(sql.billingState, null);

    sql.billingState = null;
    globalThis.fetch = (async () =>
      new Response(JSON.stringify({ error: "forbidden" }), {
        status: 403,
        headers: { "Content-Type": "application/json" },
      })) as typeof fetch;
    const forbiddenPass = await worker.fetch(
      new Request("https://veriledger-edge.basespan.workers.dev/api/v1/verify", {
        headers: { "CF-Connecting-IP": "198.51.100.85" },
      }),
      env,
      makeCtx().ctx,
    );
    assert.equal(forbiddenPass.status, 403);
    assert.equal((await forbiddenPass.json() as { error: string }).error, "forbidden");

    // 5. FORCE_EDGE_FALLBACK=true serves 100% HTTP 200 across all endpoints with 0 origin/Neon calls
    let zeroFetchCalls = 0;
    globalThis.fetch = (async () => {
      zeroFetchCalls += 1;
      return new Response("should not happen", { status: 500 });
    }) as typeof fetch;
    kvStore.set("FORCE_EDGE_FALLBACK", "true");
    for (const [method, path] of [
      ["GET", "/healthz"],
      ["GET", "/api/snapshot"],
      ["GET", "/api/v1/verify"],
      ["GET", "/api/v1/replay"],
      ["GET", "/api/v1/traces"],
      ["GET", "/api/v1/validate/fixtures"],
      ["GET", "/api/v1/chain/usdc-stream"],
      ["POST", "/api/v1/entries"],
    ] as const) {
      const resp = await worker.fetch(
        new Request(`https://veriledger-edge.basespan.workers.dev${path}`, {
          method,
          headers: {
            "CF-Connecting-IP": "198.51.100.86",
            ...(method === "POST"
              ? { "Content-Type": "application/json", "Sec-Fetch-Site": "same-origin" }
              : {}),
          },
          body: method === "POST" ? "{}" : undefined,
        }),
        env,
        makeCtx().ctx,
      );
      assert.equal(resp.status, 200, `${method} ${path} must return 200 under KV fallback`);
    }
    assert.equal(zeroFetchCalls, 0);

    // 6. fetchBaseSepoliaUsdcWindow explicitly skips drpc.org even if injected
    const calledRpcHosts: string[] = [];
    const drpcRes = await fetchBaseSepoliaUsdcWindow(
      (async (input: RequestInfo | URL) => {
        const u = typeof input === "string" ? input : input.toString();
        calledRpcHosts.push(u);
        return new Response("down", { status: 503 });
      }) as typeof fetch,
      ["https://base-sepolia.drpc.org", "https://sepolia.base.org"],
    );
    assert.equal(drpcRes, null);
    assert.deepEqual(calledRpcHosts, ["https://sepolia.base.org"]);
  } finally {
    globalThis.fetch = prevFetch;
  }
});

test("R1: enforces allowlist (404 unknown, 405 wrong method, HEAD empty body) and 10x 404-flood anti-poisoning", async () => {
  resetL1CacheForTests();
  const prevFetch = globalThis.fetch;

  try {
    let originCalls = 0;
    globalThis.fetch = (async (input: RequestInfo | URL) => {
      const url = typeof input === "string" ? input : input.toString();
      originCalls += 1;
      if (url.endsWith("/api/snapshot")) {
        return new Response(
          JSON.stringify({
            status: "ready",
            ready: true,
            head_seq: 0,
            head_hash: GENESIS_PREV_HASH,
            chain_valid: true,
            tamper_active: false,
            entries: [],
            balances: [],
            recent_traces: [],
            fixtures: [],
            generated_at_utc: "2026-12-24T00:00:00Z",
          }),
          { status: 200, headers: { "Content-Type": "application/json" } },
        );
      }
      return new Response(JSON.stringify({ status: "ok", ready: true }), {
        status: 200,
        headers: { "Content-Type": "application/json" },
      });
    }) as typeof fetch;

    const { env, sql } = makeEnv();

    // 1. 10x 404-flood on unknown routes -> 404 JSON, 0 origin calls, 0 billing poisoning
    for (let i = 1; i <= 10; i++) {
      const path = i % 2 === 0 ? "/api/unknown/route" : `/api/v1/nonexistent-probe-${i}`;
      const r = await worker.fetch(
        new Request(`https://veriledger-edge.basespan.workers.dev${path}`, {
          headers: { "CF-Connecting-IP": "198.51.100.91" },
        }),
        env,
        makeCtx().ctx,
      );
      assert.equal(r.status, 404);
      assert.equal(r.headers.get("Content-Type"), "application/json; charset=utf-8");
      assert.equal(r.headers.get("Cache-Control"), "no-store");
      assert.equal(r.headers.get("Content-Security-Policy"), "default-src 'none'");
      assert.equal(r.headers.get("X-Content-Type-Options"), "nosniff");
    }
    assert.equal(originCalls, 0);
    assert.equal(sql.billingState, null);
    assert.equal(sql.readRate.size, 0);

    // 2. Subsequent GET /api/snapshot & GET /healthz remain live-origin
    const snap = await worker.fetch(
      new Request("https://veriledger-edge.basespan.workers.dev/api/snapshot"),
      env,
      makeCtx().ctx,
    );
    assert.equal(snap.status, 200);
    assert.equal(snap.headers.get("X-Demo-Runtime"), "live-origin");

    const hz = await worker.fetch(
      new Request("https://veriledger-edge.basespan.workers.dev/healthz"),
      env,
      makeCtx().ctx,
    );
    assert.equal(hz.status, 200);
    assert.equal(hz.headers.get("X-Demo-Runtime"), "live-origin");

    // 3. 405 Method Not Allowed on known routes with 0 origin calls
    const callsBefore405 = originCalls;
    for (const [method, path, expectedAllow] of [
      ["POST", "/api/v1/verify", "GET, HEAD"],
      ["DELETE", "/api/v1/entries", "GET, HEAD, POST"],
      ["GET", "/api/v1/simulate-tamper", "POST"],
    ] as const) {
      const r = await worker.fetch(
        new Request(`https://veriledger-edge.basespan.workers.dev${path}`, { method }),
        env,
        makeCtx().ctx,
      );
      assert.equal(r.status, 405);
      assert.equal(r.headers.get("Allow"), expectedAllow);
      assert.equal(r.headers.get("Content-Type"), "application/json; charset=utf-8");
      assert.equal(r.headers.get("Cache-Control"), "no-store");
    }
    assert.equal(originCalls, callsBefore405);

    // 4. HEAD returns 200 with empty body on read/health routes
    for (const path of [
      "/healthz",
      "/api/snapshot",
      "/api/v1/verify",
      "/api/v1/validate/fixtures",
      "/api/v1/chain/usdc-stream",
    ]) {
      const r = await worker.fetch(
        new Request(`https://veriledger-edge.basespan.workers.dev${path}`, {
          method: "HEAD",
        }),
        env,
        makeCtx().ctx,
      );
      assert.equal(r.status, 200, `HEAD ${path} should return 200`);
      assert.equal(await r.text(), "", `HEAD ${path} must have empty body`);
    }
  } finally {
    globalThis.fetch = prevFetch;
  }
});

test("Public snapshot and read endpoints degrade upstream 500 to HTTP 200 Tier-2 edge fallback", async () => {
  resetL1CacheForTests();
  const prevFetch = globalThis.fetch;

  globalThis.fetch = (async () =>
    new Response("internal server error", {
      status: 500,
      headers: { "Content-Type": "text/plain" },
    })) as typeof fetch;

  try {
    const { env } = makeEnv();

    const snapResp = await worker.fetch(
      new Request("https://veriledger-edge.basespan.workers.dev/api/snapshot"),
      env,
      makeCtx().ctx,
    );
    assert.equal(snapResp.status, 200);
    assert.equal(snapResp.headers.get("X-Demo-Runtime"), "edge-fallback");
    assert.equal(snapResp.headers.get("X-Fallback-Reason"), "origin-unreachable");
    assert.equal(snapResp.headers.get("X-Edge-Cache"), "FALLBACK");

    const verifyResp = await worker.fetch(
      new Request("https://veriledger-edge.basespan.workers.dev/api/v1/verify"),
      env,
      makeCtx().ctx,
    );
    assert.equal(verifyResp.status, 200);
    assert.equal(verifyResp.headers.get("X-Demo-Runtime"), "edge-fallback");
    assert.equal(verifyResp.headers.get("X-Fallback-Reason"), "origin-unreachable");
  } finally {
    globalThis.fetch = prevFetch;
  }
});
