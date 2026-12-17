import test from "node:test";
import assert from "node:assert/strict";
import worker, {
  MAX_MUTATING_BODY_BYTES,
  ORIGIN_TIMEOUT_MS,
  SNAPSHOT_CACHE_CONTROL,
  normalizeOriginPrefix,
  resolveSafeOriginUrl,
  type Env,
} from "../src/index";
import {
  GENESIS_PREV_HASH,
  computeEntryHash,
  isDisallowedEdgeHost,
  parseNeonHttpConfig,
} from "../src/neon-http";

class InMemoryCache {
  private map = new Map<string, Response>();

  async match(req: Request | string): Promise<Response | undefined> {
    const key = typeof req === "string" ? req : req.url;
    const hit = this.map.get(key);
    return hit ? hit.clone() : undefined;
  }

  async put(req: Request | string, resp: Response): Promise<void> {
    const key = typeof req === "string" ? req : req.url;
    this.map.set(key, resp.clone());
  }

  async delete(req: Request | string): Promise<boolean> {
    const key = typeof req === "string" ? req : req.url;
    return this.map.delete(key);
  }

  size(): number {
    return this.map.size;
  }
}

function makeCtx(): { ctx: ExecutionContext; pending: Promise<unknown>[] } {
  const pending: Promise<unknown>[] = [];
  const ctx = {
    waitUntil(promise: Promise<unknown>) {
      pending.push(promise);
    },
    passThroughOnException() {
      // no-op
    },
    props: {},
  } as unknown as ExecutionContext;
  return { ctx, pending };
}

function makeEnv(overrides: Partial<Env> = {}): Env {
  return {
    ASSETS: {
      fetch: async () => new Response("static-ok", { status: 200 }),
    } as unknown as Fetcher,
    SANDBOX_WRITE_LIMITER: {
      limit: async () => ({ success: true }),
    } as unknown as RateLimit,
    GLOBAL_GATE: {
      idFromName: () => ({ toString: () => "gate-id" }),
      get: () => ({
        checkAndConsume: async () => ({
          allowed: true,
          count: 1,
          limit: 500,
          utc_date: "2026-12-18",
          retry_after_seconds: 3600,
        }),
      }),
    } as unknown as Env["GLOBAL_GATE"],
    ORIGIN_API_URL: "https://veriledger-origin.onrender.com",
    ORIGIN_API_PREFIX: "",
    DAILY_WRITE_QUOTA: "500",
    ...overrides,
  };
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
    null
  );
  assert.equal(
    resolveSafeOriginUrl("https://veriledger-origin.onrender.com/", prodReq),
    "https://veriledger-origin.onrender.com"
  );

  // Local wrangler dev permits loopback
  const localReq = new URL("http://127.0.0.1:8787/api/snapshot");
  assert.equal(resolveSafeOriginUrl(undefined, localReq), "http://127.0.0.1:8081");
  assert.equal(
    resolveSafeOriginUrl("http://127.0.0.1:8081/", localReq),
    "http://127.0.0.1:8081"
  );

  assert.equal(isDisallowedEdgeHost("127.0.0.1"), true);
  assert.equal(isDisallowedEdgeHost("[::1]"), true);
  assert.equal(isDisallowedEdgeHost("ep-cool-leaf.us-east-2.aws.neon.tech"), false);
});

test("parseNeonHttpConfig handles postgres:// and https:// safely", () => {
  const fromPg = parseNeonHttpConfig(
    "postgres://user:pass@ep-demo-123.us-east-2.aws.neon.tech/neondb?sslmode=require"
  );
  assert.ok(fromPg);
  assert.equal(fromPg.endpoint, "https://ep-demo-123.us-east-2.aws.neon.tech/sql");
  assert.ok(fromPg.connectionString?.startsWith("postgres://"));

  const fromHttps = parseNeonHttpConfig(
    "https://ep-demo-123.us-east-2.aws.neon.tech/sql",
    "postgres://user:pass@ep-demo-123.us-east-2.aws.neon.tech/neondb"
  );
  assert.ok(fromHttps);
  assert.equal(fromHttps.endpoint, "https://ep-demo-123.us-east-2.aws.neon.tech/sql");
  assert.ok(fromHttps.connectionString?.startsWith("postgres://"));

  // Blocks loopback / insecure http
  assert.equal(parseNeonHttpConfig("postgres://u:p@127.0.0.1:5432/db"), null);
  assert.equal(parseNeonHttpConfig("http://ep-demo.aws.neon.tech/sql"), null);
});

test("GET /api/snapshot serves direct Neon HTTP read with 15s/60s cache and zero Render wakes", async () => {
  const memCache = new InMemoryCache();
  const prevCaches = (globalThis as Record<string, unknown>).caches;
  const prevFetch = globalThis.fetch;
  (globalThis as Record<string, unknown>).caches = { default: memCache };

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
      { status: 200, headers: { "Content-Type": "application/json" } }
    );
  }) as typeof fetch;

  try {
    const env = makeEnv({
      NEON_HTTP_URL: "postgres://ro:secret@ep-demo.aws.neon.tech/neondb?sslmode=require",
    });
    const { ctx, pending } = makeCtx();
    const req = new Request("https://veriledger-edge.basespan.workers.dev/api/snapshot");

    const resp = await worker.fetch(req, env, ctx);
    await Promise.all(pending);

    assert.equal(resp.status, 200);
    assert.equal(resp.headers.get("X-Snapshot-Source"), "neon-http");
    assert.equal(resp.headers.get("X-Edge-Cache"), "MISS");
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

    // Second request hits edge cache -> 0 fetches!
    const { ctx: ctx2 } = makeCtx();
    const cachedResp = await worker.fetch(req, env, ctx2);
    assert.equal(cachedResp.status, 200);
    assert.equal(cachedResp.headers.get("X-Edge-Cache"), "HIT");
    assert.equal(calls.length, 1);
  } finally {
    globalThis.fetch = prevFetch;
    (globalThis as Record<string, unknown>).caches = prevCaches;
  }
});

test("Origin timeout triggers 202 warming_up (retry_after_ms=3000) and background wake with prefix + secret", async () => {
  const prevCaches = (globalThis as Record<string, unknown>).caches;
  const prevFetch = globalThis.fetch;
  (globalThis as Record<string, unknown>).caches = { default: new InMemoryCache() };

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
      const err = new DOMException("The operation was aborted due to timeout", "TimeoutError");
      throw err;
    }
    return new Response(JSON.stringify({ status: "ok" }), { status: 200 });
  }) as typeof fetch;

  try {
    const env = makeEnv({
      ORIGIN_API_URL: "https://actguard-consolidated.onrender.com",
      ORIGIN_API_PREFIX: "/veriledger",
      ORIGIN_SHARED_SECRET: "top-secret-origin-key",
    });
    const { ctx, pending } = makeCtx();
    const req = new Request("https://veriledger-edge.basespan.workers.dev/api/snapshot", {
      headers: { "X-Origin-Secret": "attacker-spoof" },
    });

    const resp = await worker.fetch(req, env, ctx);
    await Promise.all(pending);

    assert.equal(resp.status, 202);
    assert.equal(resp.headers.get("Cache-Control"), "no-store");
    assert.equal(resp.headers.get("Retry-After"), "3");
    const body = (await resp.json()) as Record<string, unknown>;
    assert.equal(body.status, "warming_up");
    assert.equal(body.retry_after_ms, 3000);
    assert.equal(ORIGIN_TIMEOUT_MS, 2500);

    assert.equal(seen.length, 2);
    assert.equal(
      seen[0].url,
      "https://actguard-consolidated.onrender.com/veriledger/api/snapshot"
    );
    assert.equal(seen[0].secret, "top-secret-origin-key");
    assert.equal(seen[0].hasSignal, true);
    assert.equal(
      seen[1].url,
      "https://actguard-consolidated.onrender.com/veriledger/healthz"
    );
    assert.equal(seen[1].secret, "top-secret-origin-key");
  } finally {
    globalThis.fetch = prevFetch;
    (globalThis as Record<string, unknown>).caches = prevCaches;
  }
});

test("Mutating endpoints enforce Sec-Fetch-Site, Origin, 415 Content-Type, 16KB cap, and purge snapshot cache on 2xx", async () => {
  const memCache = new InMemoryCache();
  await memCache.put(
    "https://veriledger-edge.basespan.workers.dev/api/snapshot",
    new Response("{}", { status: 200 })
  );

  const prevCaches = (globalThis as Record<string, unknown>).caches;
  const prevFetch = globalThis.fetch;
  (globalThis as Record<string, unknown>).caches = { default: memCache };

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
    const env = makeEnv({ ORIGIN_API_PREFIX: "/veriledger" });
    const url = "https://veriledger-edge.basespan.workers.dev/api/v1/entries";

    // 0. Missing both Sec-Fetch-Site and Origin -> 403
    const missingOriginCtx = await worker.fetch(
      new Request(url, {
        method: "POST",
        headers: {
          "Content-Type": "application/json",
        },
        body: "{}",
      }),
      env,
      makeCtx().ctx
    );
    assert.equal(missingOriginCtx.status, 403);

    // 1. Cross-site Sec-Fetch-Site -> 403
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
      makeCtx().ctx
    );
    assert.equal(crossSite.status, 403);

    // 2. Foreign Origin -> 403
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
      makeCtx().ctx
    );
    assert.equal(badOrigin.status, 403);

    // 3. Non-JSON Content-Type -> 415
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
      makeCtx().ctx
    );
    assert.equal(wrongType.status, 415);

    // 4. Oversized body (> 16 KB) -> 413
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
      makeCtx().ctx
    );
    assert.equal(tooLarge.status, 413);
    assert.equal(upstreamCalled, 0);

    // 5. Valid same-origin JSON write -> 201, strips leaky Server header, purges snapshot cache
    const { ctx, pending } = makeCtx();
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
      ctx
    );
    await Promise.all(pending);

    assert.equal(okWrite.status, 201);
    assert.equal(okWrite.headers.get("server"), null);
    assert.equal(okWrite.headers.get("X-Content-Type-Options"), "nosniff");
    assert.equal(upstreamCalled, 1);
    assert.equal(memCache.size(), 0);
  } finally {
    globalThis.fetch = prevFetch;
    (globalThis as Record<string, unknown>).caches = prevCaches;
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
    const env = makeEnv({ ORIGIN_API_URL: "http://127.0.0.1:8081" });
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
    const env = makeEnv();
    const req = new Request(
      "https://veriledger-edge.basespan.workers.dev/api/v1/validate/fixtures"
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
  const prevCaches = (globalThis as Record<string, unknown>).caches;
  const prevFetch = globalThis.fetch;
  (globalThis as Record<string, unknown>).caches = { default: new InMemoryCache() };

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
    const env = makeEnv({
      NEON_HTTP_URL: "postgres://ro:pw@ep-demo.aws.neon.tech/neondb?sslmode=require",
    });
    const { ctx, pending } = makeCtx();
    const req = new Request("https://veriledger-edge.basespan.workers.dev/api/v1/snapshot");
    const resp = await worker.fetch(req, env, ctx);
    await Promise.all(pending);

    assert.equal(resp.status, 202);
    assert.equal(calledUrls.length, 3);
    assert.ok(calledUrls[0].includes("neon.tech/sql"));
    assert.ok(calledUrls[1].endsWith("/api/v1/snapshot"));
    assert.ok(calledUrls[2].endsWith("/healthz"));
  } finally {
    globalThis.fetch = prevFetch;
    (globalThis as Record<string, unknown>).caches = prevCaches;
  }
});

test("Neon direct read detects 1-bit tampered canonical_json via WebCrypto SHA-256", async () => {
  const prevCaches = (globalThis as Record<string, unknown>).caches;
  const prevFetch = globalThis.fetch;
  (globalThis as Record<string, unknown>).caches = { default: new InMemoryCache() };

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
      { status: 200, headers: { "Content-Type": "application/json" } }
    )) as typeof fetch;

  try {
    const env = makeEnv({
      NEON_HTTP_URL: "postgres://ro:pw@ep-demo.aws.neon.tech/neondb?sslmode=require",
    });
    const { ctx, pending } = makeCtx();
    const resp = await worker.fetch(
      new Request("https://veriledger-edge.basespan.workers.dev/api/snapshot"),
      env,
      ctx
    );
    await Promise.all(pending);

    assert.equal(resp.status, 200);
    const body = (await resp.json()) as Record<string, unknown>;
    assert.equal(body.chain_valid, false);
  } finally {
    globalThis.fetch = prevFetch;
    (globalThis as Record<string, unknown>).caches = prevCaches;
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
    }
  );
  const resp = await worker.fetch(req, makeEnv(), makeCtx().ctx);
  assert.equal(resp.status, 413);
});
