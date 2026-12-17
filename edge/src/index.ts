import { DurableObject } from "cloudflare:workers";
import { BUILTIN_FIXTURES } from "./fixtures";
import { fetchNeonSnapshot, isDisallowedEdgeHost } from "./neon-http";

export const ORIGIN_TIMEOUT_MS = 2500;
export const WAKE_TIMEOUT_MS = 10000;
export const WARMUP_RETRY_AFTER_MS = 3000;
export const MAX_MUTATING_BODY_BYTES = 16 * 1024;
export const SNAPSHOT_CACHE_CONTROL =
  "public, max-age=15, stale-while-revalidate=60";

const STRIPPED_UPSTREAM_HEADERS = [
  "server",
  "x-powered-by",
  "x-render-origin-server",
  "via",
  "x-origin-secret",
  "set-cookie",
];

export interface Env {
  ASSETS: Fetcher;
  GLOBAL_GATE: DurableObjectNamespace<GlobalGateDO>;
  SANDBOX_WRITE_LIMITER: RateLimit;
  ORIGIN_API_URL?: string;
  ORIGIN_API_PREFIX?: string;
  ORIGIN_SHARED_SECRET?: string;
  ORIGIN_SECRET?: string;
  NEON_HTTP_URL?: string;
  NEON_DATABASE_URL?: string;
  DAILY_WRITE_QUOTA?: string;
  ALLOWED_ORIGINS?: string;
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

export function normalizeOriginPrefix(raw: string | undefined): string {
  const trimmed = (raw ?? "").trim().replace(/\/+$/, "");
  if (!trimmed || trimmed === "/") return "";
  return trimmed.startsWith("/") ? trimmed : `/${trimmed}`;
}

function isLocalDevRequest(requestUrl: URL): boolean {
  const host = requestUrl.hostname.toLowerCase();
  return host === "localhost" || host === "127.0.0.1" || host === "[::1]" || host === "::1";
}

/**
 * Resolves the configured upstream origin base URL while preventing loopback / raw-IP
 * targets from issuing outbound fetches on Cloudflare Workers (which fail with error 1003).
 */
export function resolveSafeOriginUrl(
  rawOrigin: string | undefined,
  requestUrl: URL
): string | null {
  const localDev = isLocalDevRequest(requestUrl);
  const trimmed = (rawOrigin ?? "").trim();

  if (!trimmed) {
    return localDev ? "http://127.0.0.1:8081" : null;
  }

  let parsed: URL;
  try {
    parsed = new URL(trimmed);
  } catch {
    return null;
  }

  if (parsed.protocol !== "https:" && parsed.protocol !== "http:") {
    return null;
  }

  if (!localDev && isDisallowedEdgeHost(parsed.hostname)) {
    return null;
  }

  if (!localDev && parsed.protocol !== "https:") {
    return null;
  }

  return `${parsed.origin}${parsed.pathname}`.replace(/\/+$/, "");
}

export function isMutatingMethod(method: string): boolean {
  const upper = method.toUpperCase();
  return (
    upper === "POST" ||
    upper === "PUT" ||
    upper === "PATCH" ||
    upper === "DELETE"
  );
}

function getOriginSecret(env: Env): string | null {
  const secret = (env.ORIGIN_SHARED_SECRET || env.ORIGIN_SECRET || "").trim();
  return secret.length > 0 ? secret : null;
}

function buildUpstreamHeaders(
  request: Request,
  env: Env,
  traceId: string
): Headers {
  const headers = new Headers(request.headers);
  headers.delete("host");
  // Never trust client-supplied origin secrets.
  headers.delete("x-origin-secret");
  const secret = getOriginSecret(env);
  if (secret) {
    headers.set("X-Origin-Secret", secret);
  }
  ensureTraceparent(headers, traceId);
  return headers;
}

function sanitizeResponseHeaders(
  upstreamHeaders: Headers,
  traceId: string
): Headers {
  const headers = new Headers(upstreamHeaders);
  for (const name of STRIPPED_UPSTREAM_HEADERS) {
    headers.delete(name);
  }
  headers.set("X-Content-Type-Options", "nosniff");
  headers.set("X-Trace-Id", traceId);
  return headers;
}

function jsonErrorResponse(
  status: number,
  code: string,
  message: string,
  traceId: string,
  extraHeaders: Record<string, string> = {},
  extraErrorFields: Record<string, unknown> = {}
): Response {
  return new Response(
    JSON.stringify({
      error: {
        code,
        message,
        ...extraErrorFields,
      },
      trace_id: traceId,
    }),
    {
      status,
      headers: {
        "Content-Type": "application/json; charset=utf-8",
        "Cache-Control": "no-store",
        "X-Content-Type-Options": "nosniff",
        "X-Trace-Id": traceId,
        ...extraHeaders,
      },
    }
  );
}

function warmingUpResponse(traceId: string, phase = "origin_waking"): Response {
  return new Response(
    JSON.stringify({
      status: "warming_up",
      ready: false,
      retry_after_ms: WARMUP_RETRY_AFTER_MS,
      phase,
    }),
    {
      status: 202,
      headers: {
        "Content-Type": "application/json; charset=utf-8",
        "Cache-Control": "no-store",
        "Retry-After": String(Math.ceil(WARMUP_RETRY_AFTER_MS / 1000)),
        "X-Content-Type-Options": "nosniff",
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
  return jsonErrorResponse(
    429,
    "RATE_LIMITED",
    message,
    traceId,
    { "Retry-After": String(retryAfterSeconds) },
    { retry_after_seconds: retryAfterSeconds }
  );
}

function parseAllowedOrigins(env: Env, requestOrigin: string): Set<string> {
  const allowed = new Set<string>([requestOrigin]);
  if (env.ALLOWED_ORIGINS) {
    for (const raw of env.ALLOWED_ORIGINS.split(",")) {
      const trimmed = raw.trim();
      if (!trimmed) continue;
      try {
        allowed.add(new URL(trimmed).origin);
      } catch {
        // Ignore malformed configured origins.
      }
    }
  }
  return allowed;
}

export function validateMutatingRequestHeaders(
  request: Request,
  requestUrl: URL,
  env: Env,
  traceId: string
): Response | null {
  const secFetchSite = request.headers.get("sec-fetch-site")?.trim().toLowerCase();
  const originHeader = request.headers.get("origin")?.trim();

  if (!secFetchSite && !originHeader) {
    return jsonErrorResponse(
      403,
      "CROSS_ORIGIN_FORBIDDEN",
      "Mutating API endpoints require same-origin context (Origin or Sec-Fetch-Site).",
      traceId
    );
  }

  if (
    secFetchSite &&
    secFetchSite !== "same-origin" &&
    secFetchSite !== "none"
  ) {
    return jsonErrorResponse(
      403,
      "CROSS_ORIGIN_FORBIDDEN",
      "Cross-site mutating requests are not permitted.",
      traceId
    );
  }

  if (originHeader) {
    let parsedOrigin: string | null = null;
    try {
      parsedOrigin = new URL(originHeader).origin;
    } catch {
      parsedOrigin = null;
    }
    const allowedOrigins = parseAllowedOrigins(env, requestUrl.origin);
    if (!parsedOrigin || !allowedOrigins.has(parsedOrigin)) {
      return jsonErrorResponse(
        403,
        "CROSS_ORIGIN_FORBIDDEN",
        "Origin header does not match permitted same-origin policy.",
        traceId
      );
    }
  }

  const contentType = request.headers.get("content-type")?.trim().toLowerCase() ?? "";
  const mediaType = contentType.split(";")[0]?.trim() ?? "";
  if (mediaType !== "application/json") {
    return jsonErrorResponse(
      415,
      "UNSUPPORTED_MEDIA_TYPE",
      "Mutating API endpoints require Content-Type: application/json.",
      traceId
    );
  }

  const contentLengthRaw = request.headers.get("content-length");
  if (contentLengthRaw !== null) {
    const contentLength = Number.parseInt(contentLengthRaw, 10);
    if (Number.isFinite(contentLength) && contentLength > MAX_MUTATING_BODY_BYTES) {
      return jsonErrorResponse(
        413,
        "PAYLOAD_TOO_LARGE",
        `Request body exceeds ${MAX_MUTATING_BODY_BYTES} byte edge limit.`,
        traceId
      );
    }
  }

  return null;
}

export async function readCappedBody(
  request: Request,
  maxBytes = MAX_MUTATING_BODY_BYTES
): Promise<{ ok: true; body: Uint8Array } | { ok: false }> {
  if (!request.body) {
    return { ok: true, body: new Uint8Array(0) };
  }

  const reader = request.body.getReader();
  const chunks: Uint8Array[] = [];
  let totalBytes = 0;

  try {
    while (true) {
      const { done, value } = await reader.read();
      if (done) break;
      if (!value) continue;
      totalBytes += value.byteLength;
      if (totalBytes > maxBytes) {
        await reader.cancel();
        return { ok: false };
      }
      chunks.push(value);
    }
  } finally {
    reader.releaseLock();
  }

  const combined = new Uint8Array(totalBytes);
  let offset = 0;
  for (const chunk of chunks) {
    combined.set(chunk, offset);
    offset += chunk.byteLength;
  }
  return { ok: true, body: combined };
}

async function wakeOriginInBackground(
  originBase: string,
  originPrefix: string,
  env: Env,
  traceId: string
): Promise<void> {
  const headers = new Headers();
  const secret = getOriginSecret(env);
  if (secret) {
    headers.set("X-Origin-Secret", secret);
  }
  ensureTraceparent(headers, traceId);

  try {
    const resp = await fetch(`${originBase}${originPrefix}/healthz`, {
      method: "GET",
      headers,
      signal: AbortSignal.timeout(WAKE_TIMEOUT_MS),
    });
    // Drain body so connection can be cleanly released by Workers runtime.
    await resp.body?.cancel();
  } catch {
    // Best-effort background wake; client retry will observe readiness.
  }
}

async function purgeSnapshotCache(origin: string): Promise<void> {
  try {
    const cache = getDefaultCache();
    if (!cache) return;
    await Promise.all([
      cache.delete(new Request(`${origin}/api/snapshot`, { method: "GET" })),
      cache.delete(new Request(`${origin}/api/v1/snapshot`, { method: "GET" })),
    ]);
  } catch {
    // Non-fatal cache purge failure.
  }
}

function getDefaultCache(): Cache | null {
  if (typeof caches === "undefined") return null;
  const cacheStorage = caches as CacheStorage & { default?: Cache };
  return cacheStorage.default ?? null;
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
  if (request.method !== "GET" && request.method !== "HEAD") {
    return jsonErrorResponse(
      405,
      "METHOD_NOT_ALLOWED",
      "Snapshot endpoint supports GET and HEAD only.",
      traceId,
      { Allow: "GET, HEAD" }
    );
  }

  const url = new URL(request.url);
  const cache = getDefaultCache();
  const cacheKey = new Request(url.toString(), { method: "GET" });

  if (cache) {
    const cached = await cache.match(cacheKey);
    if (cached) {
      const hitHeaders = sanitizeResponseHeaders(cached.headers, traceId);
      hitHeaders.set("X-Edge-Cache", "HIT");
      return new Response(request.method === "HEAD" ? null : cached.body, {
        status: cached.status,
        statusText: cached.statusText,
        headers: hitHeaders,
      });
    }
  }

  // Primary read path: direct HTTPS Neon Postgres snapshot (zero Render wake).
  const neonSnapshot = await fetchNeonSnapshot(
    env.NEON_HTTP_URL,
    env.NEON_DATABASE_URL,
    ORIGIN_TIMEOUT_MS
  );
  if (neonSnapshot) {
    const headers = new Headers({
      "Content-Type": "application/json; charset=utf-8",
      "Cache-Control": SNAPSHOT_CACHE_CONTROL,
      "X-Edge-Cache": "MISS",
      "X-Snapshot-Source": "neon-http",
      "X-Content-Type-Options": "nosniff",
      "X-Trace-Id": traceId,
    });
    const bodyText = JSON.stringify(neonSnapshot);
    const cacheable = new Response(bodyText, { status: 200, headers });
    if (cache) {
      ctx.waitUntil(cache.put(cacheKey, cacheable.clone()));
    }
    if (request.method === "HEAD") {
      return new Response(null, { status: 200, headers });
    }
    return cacheable;
  }

  // Fallback read path: bounded 2500ms origin fetch -> clean 202 warming_up.
  const originBase = resolveSafeOriginUrl(env.ORIGIN_API_URL, url);
  if (!originBase) {
    return jsonErrorResponse(
      503,
      "ORIGIN_UNCONFIGURED",
      "Snapshot origin is not configured for edge routing.",
      traceId
    );
  }

  const originPrefix = normalizeOriginPrefix(env.ORIGIN_API_PREFIX);
  const upstreamHeaders = buildUpstreamHeaders(request, env, traceId);

  let upstream: Response;
  try {
    upstream = await fetch(
      `${originBase}${originPrefix}${url.pathname}${url.search}`,
      {
        method: "GET",
        headers: upstreamHeaders,
        signal: AbortSignal.timeout(ORIGIN_TIMEOUT_MS),
      }
    );
  } catch {
    ctx.waitUntil(wakeOriginInBackground(originBase, originPrefix, env, traceId));
    return warmingUpResponse(traceId, "origin_waking");
  }

  if (
    upstream.status === 202 ||
    upstream.status === 502 ||
    upstream.status === 503 ||
    upstream.status === 504
  ) {
    if (upstream.status >= 500) {
      ctx.waitUntil(wakeOriginInBackground(originBase, originPrefix, env, traceId));
    }
    await upstream.body?.cancel();
    // Strictly never cache 202 warming_up or 5xx responses.
    return warmingUpResponse(
      traceId,
      upstream.status === 202 ? "rehydrating" : "upstream_booting"
    );
  }

  const responseHeaders = sanitizeResponseHeaders(upstream.headers, traceId);
  responseHeaders.set("X-Edge-Cache", "MISS");
  responseHeaders.set("X-Snapshot-Source", "origin");

  if (upstream.status === 200) {
    responseHeaders.set("Cache-Control", SNAPSHOT_CACHE_CONTROL);
    const response = new Response(upstream.body, {
      status: 200,
      headers: responseHeaders,
    });
    // Strictly call cache.put ONLY on 200 OK responses.
    if (cache) {
      ctx.waitUntil(cache.put(cacheKey, response.clone()));
    }
    if (request.method === "HEAD") {
      await response.body?.cancel();
      return new Response(null, { status: 200, headers: responseHeaders });
    }
    return response;
  }

  responseHeaders.set("Cache-Control", "no-store");
  return new Response(request.method === "HEAD" ? null : upstream.body, {
    status: upstream.status,
    statusText: upstream.statusText,
    headers: responseHeaders,
  });
}

async function handleApiProxy(
  request: Request,
  env: Env,
  ctx: ExecutionContext,
  traceId: string
): Promise<Response> {
  const url = new URL(request.url);

  // Serve static zero-PII synthetic fixtures directly from edge without waking Render.
  if (
    request.method === "GET" &&
    url.pathname === "/api/v1/validate/fixtures"
  ) {
    return new Response(JSON.stringify(BUILTIN_FIXTURES), {
      status: 200,
      headers: {
        "Content-Type": "application/json; charset=utf-8",
        "Cache-Control": "public, max-age=300",
        "X-Edge-Cache": "STATIC",
        "X-Content-Type-Options": "nosniff",
        "X-Trace-Id": traceId,
      },
    });
  }

  const isWriteMethod = isMutatingMethod(request.method);
  let bufferedBody: Uint8Array | undefined;

  if (isWriteMethod) {
    const headerRejection = validateMutatingRequestHeaders(
      request,
      url,
      env,
      traceId
    );
    if (headerRejection) {
      return headerRejection;
    }

    const bodyResult = await readCappedBody(request, MAX_MUTATING_BODY_BYTES);
    if (!bodyResult.ok) {
      return jsonErrorResponse(
        413,
        "PAYLOAD_TOO_LARGE",
        `Request body exceeds ${MAX_MUTATING_BODY_BYTES} byte edge limit.`,
        traceId
      );
    }
    bufferedBody = bodyResult.body;
  }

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
    let quota: QuotaCheckResult;
    try {
      const gateId = env.GLOBAL_GATE.idFromName("global-utc-sandbox-gate");
      const gateStub = env.GLOBAL_GATE.get(gateId);
      quota = await gateStub.checkAndConsume(dailyLimit);
    } catch {
      return jsonErrorResponse(
        503,
        "QUOTA_GATE_UNAVAILABLE",
        "Sandbox quota gate temporarily unavailable. Retry shortly.",
        traceId
      );
    }
    if (!quota.allowed) {
      return rateLimitedResponse(
        `Daily sandbox write quota (${quota.limit} writes/UTC day) reached for ${quota.utc_date}. Resets at 00:00:00Z.`,
        quota.retry_after_seconds,
        traceId
      );
    }
  }

  const originBase = resolveSafeOriginUrl(env.ORIGIN_API_URL, url);
  if (!originBase) {
    return jsonErrorResponse(
      503,
      "ORIGIN_UNCONFIGURED",
      "Upstream API origin is not configured for edge routing.",
      traceId
    );
  }

  const originPrefix = normalizeOriginPrefix(env.ORIGIN_API_PREFIX);
  const upstreamHeaders = buildUpstreamHeaders(request, env, traceId);

  let upstream: Response;
  try {
    upstream = await fetch(
      `${originBase}${originPrefix}${url.pathname}${url.search}`,
      {
        method: request.method,
        headers: upstreamHeaders,
        body:
          request.method === "GET" || request.method === "HEAD"
            ? undefined
            : bufferedBody,
        signal: AbortSignal.timeout(ORIGIN_TIMEOUT_MS),
      }
    );
  } catch {
    ctx.waitUntil(wakeOriginInBackground(originBase, originPrefix, env, traceId));
    return warmingUpResponse(traceId, "origin_waking");
  }

  if (
    upstream.status === 202 ||
    upstream.status === 502 ||
    upstream.status === 503 ||
    upstream.status === 504
  ) {
    if (upstream.status >= 500) {
      ctx.waitUntil(wakeOriginInBackground(originBase, originPrefix, env, traceId));
    }
    await upstream.body?.cancel();
    return warmingUpResponse(
      traceId,
      upstream.status === 202 ? "rehydrating" : "upstream_booting"
    );
  }

  if (isWriteMethod && upstream.status >= 200 && upstream.status < 300) {
    ctx.waitUntil(purgeSnapshotCache(url.origin));
  }

  const responseHeaders = sanitizeResponseHeaders(upstream.headers, traceId);
  responseHeaders.set("Cache-Control", "no-store");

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
      return handleApiProxy(request, env, ctx, traceId);
    }

    return env.ASSETS.fetch(request);
  },
};

export default worker;
