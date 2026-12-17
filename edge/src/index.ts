import { DurableObject } from "cloudflare:workers";

export interface Env {
  ASSETS: Fetcher;
  GLOBAL_GATE: DurableObjectNamespace<GlobalGateDO>;
  SANDBOX_WRITE_LIMITER: RateLimit;
  ORIGIN_API_URL: string;
  DAILY_WRITE_QUOTA?: string;
}

interface QuotaCheckResult {
  allowed: boolean;
  count: number;
  limit: number;
  utc_date: string;
  retry_after_seconds: number;
}

function currentUtcDate(): string {
  return new Date().toISOString().slice(0, 10);
}

function secondsUntilUtcMidnight(): number {
  const now = new Date();
  const nextMidnight = Date.UTC(
    now.getUTCFullYear(),
    now.getUTCMonth(),
    now.getUTCDate() + 1,
    0,
    0,
    0,
    0
  );
  return Math.max(1, Math.ceil((nextMidnight - now.getTime()) / 1000));
}

function extractTraceId(request: Request): string {
  const tp = request.headers.get("traceparent");
  if (tp) {
    const parts = tp.split("-");
    if (parts.length === 4 && /^[0-9a-f]{32}$/i.test(parts[1])) {
      return parts[1].toLowerCase();
    }
  }
  const bytes = new Uint8Array(16);
  crypto.getRandomValues(bytes);
  return Array.from(bytes, (b) => b.toString(16).padStart(2, "0")).join("");
}

function ensureTraceparent(headers: Headers, traceId: string): void {
  if (!headers.has("traceparent")) {
    const spanBytes = new Uint8Array(8);
    crypto.getRandomValues(spanBytes);
    const spanId = Array.from(spanBytes, (b) =>
      b.toString(16).padStart(2, "0")
    ).join("");
    headers.set("traceparent", `00-${traceId}-${spanId}-01`);
  }
}

function warmingUpResponse(traceId: string, phase = "cold_start"): Response {
  return new Response(
    JSON.stringify({
      status: "warming_up",
      ready: false,
      retry_after_ms: 1500,
      phase,
    }),
    {
      status: 202,
      headers: {
        "Content-Type": "application/json; charset=utf-8",
        "Cache-Control": "no-store",
        "Retry-After": "2",
        "X-Trace-Id": traceId,
      },
    }
  );
}

function rateLimitedResponse(
  message: string,
  retryAfterSeconds: number,
  traceId: string
): Response {
  return new Response(
    JSON.stringify({
      error: {
        code: "RATE_LIMITED",
        message,
        retry_after_seconds: retryAfterSeconds,
      },
      trace_id: traceId,
    }),
    {
      status: 429,
      headers: {
        "Content-Type": "application/json; charset=utf-8",
        "Cache-Control": "no-store",
        "Retry-After": String(retryAfterSeconds),
        "X-Trace-Id": traceId,
      },
    }
  );
}

export class GlobalGateDO extends DurableObject<Env> {
  private initialized = false;

  private ensureSchema(): void {
    if (this.initialized) return;
    this.ctx.storage.sql.exec(`
      CREATE TABLE IF NOT EXISTS daily_quota (
        utc_date TEXT PRIMARY KEY,
        count INTEGER NOT NULL
      )
    `);
    this.initialized = true;
  }

  async checkAndConsume(limit: number): Promise<QuotaCheckResult> {
    this.ensureSchema();
    const utcDate = currentUtcDate();
    const retryAfterSeconds = secondsUntilUtcMidnight();

    // Prune stale dates so the single-row quota table stays bounded.
    this.ctx.storage.sql.exec(
      "DELETE FROM daily_quota WHERE utc_date < ?",
      utcDate
    );

    const rows = this.ctx.storage.sql
      .exec<{ count: number }>(
        "SELECT count FROM daily_quota WHERE utc_date = ?",
        utcDate
      )
      .toArray();
    const currentCount = rows.length > 0 ? Number(rows[0].count) : 0;

    if (currentCount >= limit) {
      return {
        allowed: false,
        count: currentCount,
        limit,
        utc_date: utcDate,
        retry_after_seconds: retryAfterSeconds,
      };
    }

    const nextCount = currentCount + 1;
    this.ctx.storage.sql.exec(
      `INSERT INTO daily_quota (utc_date, count) VALUES (?, ?)
       ON CONFLICT(utc_date) DO UPDATE SET count = excluded.count`,
      utcDate,
      nextCount
    );

    return {
      allowed: true,
      count: nextCount,
      limit,
      utc_date: utcDate,
      retry_after_seconds: retryAfterSeconds,
    };
  }
}

async function handleSnapshot(
  request: Request,
  env: Env,
  ctx: ExecutionContext,
  traceId: string
): Promise<Response> {
  const url = new URL(request.url);
  const cache = caches.default;
  const cacheKey = new Request(url.toString(), { method: "GET" });

  if (request.method === "GET") {
    const cached = await cache.match(cacheKey);
    if (cached) {
      const hitHeaders = new Headers(cached.headers);
      hitHeaders.set("X-Edge-Cache", "HIT");
      hitHeaders.set("X-Trace-Id", traceId);
      return new Response(cached.body, {
        status: cached.status,
        statusText: cached.statusText,
        headers: hitHeaders,
      });
    }
  }

  const originBase = (env.ORIGIN_API_URL || "http://127.0.0.1:8081").replace(
    /\/+$/,
    ""
  );
  const upstreamHeaders = new Headers(request.headers);
  upstreamHeaders.delete("host");
  ensureTraceparent(upstreamHeaders, traceId);

  let upstream: Response;
  try {
    upstream = await fetch(`${originBase}${url.pathname}${url.search}`, {
      method: "GET",
      headers: upstreamHeaders,
    });
  } catch {
    return warmingUpResponse(traceId, "origin_unreachable");
  }

  if (
    upstream.status === 202 ||
    upstream.status === 502 ||
    upstream.status === 503 ||
    upstream.status === 504
  ) {
    // Strictly never cache 202 warming_up or 5xx responses.
    return warmingUpResponse(
      traceId,
      upstream.status === 202 ? "rehydrating" : "upstream_booting"
    );
  }

  const responseHeaders = new Headers(upstream.headers);
  responseHeaders.set("X-Edge-Cache", "MISS");
  responseHeaders.set("X-Trace-Id", traceId);

  if (upstream.status === 200) {
    responseHeaders.set(
      "Cache-Control",
      "public, max-age=5, stale-while-revalidate=30"
    );
    const response = new Response(upstream.body, {
      status: 200,
      headers: responseHeaders,
    });
    // Strictly call cache.put ONLY on 200 OK responses.
    ctx.waitUntil(cache.put(cacheKey, response.clone()));
    return response;
  }

  responseHeaders.set("Cache-Control", "no-store");
  return new Response(upstream.body, {
    status: upstream.status,
    statusText: upstream.statusText,
    headers: responseHeaders,
  });
}

async function handleApiProxy(
  request: Request,
  env: Env,
  traceId: string
): Promise<Response> {
  const url = new URL(request.url);
  const isWriteMethod =
    request.method === "POST" ||
    request.method === "PUT" ||
    request.method === "PATCH" ||
    request.method === "DELETE";

  if (isWriteMethod && url.pathname.startsWith("/api/v1/")) {
    const clientIp =
      request.headers.get("cf-connecting-ip") ||
      request.headers.get("x-forwarded-for")?.split(",")[0]?.trim() ||
      "anonymous";

    const rateResult = await env.SANDBOX_WRITE_LIMITER.limit({
      key: clientIp,
    });
    if (!rateResult.success) {
      return rateLimitedResponse(
        "Per-minute sandbox write rate limit exceeded. Retry shortly.",
        60,
        traceId
      );
    }

    const dailyLimit = Math.max(
      1,
      Number.parseInt(env.DAILY_WRITE_QUOTA || "500", 10) || 500
    );
    const gateId = env.GLOBAL_GATE.idFromName("global-utc-sandbox-gate");
    const gateStub = env.GLOBAL_GATE.get(gateId);
    const quota = await gateStub.checkAndConsume(dailyLimit);
    if (!quota.allowed) {
      return rateLimitedResponse(
        `Daily sandbox write quota (${quota.limit} writes/UTC day) reached for ${quota.utc_date}. Resets at 00:00:00Z.`,
        quota.retry_after_seconds,
        traceId
      );
    }
  }

  const originBase = (env.ORIGIN_API_URL || "http://127.0.0.1:8081").replace(
    /\/+$/,
    ""
  );
  const upstreamHeaders = new Headers(request.headers);
  upstreamHeaders.delete("host");
  ensureTraceparent(upstreamHeaders, traceId);

  let upstream: Response;
  try {
    upstream = await fetch(`${originBase}${url.pathname}${url.search}`, {
      method: request.method,
      headers: upstreamHeaders,
      body:
        request.method === "GET" || request.method === "HEAD"
          ? undefined
          : request.body,
    });
  } catch {
    return warmingUpResponse(traceId, "origin_unreachable");
  }

  if (
    upstream.status === 202 ||
    upstream.status === 502 ||
    upstream.status === 503 ||
    upstream.status === 504
  ) {
    return warmingUpResponse(
      traceId,
      upstream.status === 202 ? "rehydrating" : "upstream_booting"
    );
  }

  const responseHeaders = new Headers(upstream.headers);
  responseHeaders.set("Cache-Control", "no-store");
  responseHeaders.set("X-Trace-Id", traceId);

  return new Response(upstream.body, {
    status: upstream.status,
    statusText: upstream.statusText,
    headers: responseHeaders,
  });
}

const worker = {
  async fetch(
    request: Request,
    env: Env,
    ctx: ExecutionContext
  ): Promise<Response> {
    const url = new URL(request.url);
    const traceId = extractTraceId(request);

    if (
      url.pathname === "/api/snapshot" ||
      url.pathname === "/api/v1/snapshot"
    ) {
      return handleSnapshot(request, env, ctx, traceId);
    }

    if (url.pathname.startsWith("/api/") || url.pathname === "/healthz") {
      return handleApiProxy(request, env, traceId);
    }

    return env.ASSETS.fetch(request);
  },
};

export default worker;
