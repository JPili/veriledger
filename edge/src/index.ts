import { BUILTIN_FIXTURES } from "./fixtures";
import {
  GlobalGateDO,
  type CachedSnapshotRow,
  type FallbackStatusResult,
  type QuotaCheckResult,
} from "./global-gate-do";
import {
  GENESIS_PREV_HASH,
  fetchNeonSnapshot,
  isDisallowedEdgeHost,
  type SnapshotPayload,
} from "./neon-http";
import {
  SEEDED_BASE_SEPOLIA_TRANSFERS,
  toPublicUsdcStreamPayload,
} from "./usdc-cron";

export { GlobalGateDO };

export type DemoRuntime =
  | "live-origin"
  | "edge-fallback"
  | "warming-up"
  | "offline-simulator";
export type FallbackReason =
  | "kv-force"
  | "billing-paused-403"
  | "daily-write-cap"
  | "neon-awake-cap"
  | "origin-unreachable";

export const ORIGIN_TIMEOUT_MS = 2500;
export const WAKE_TIMEOUT_MS = 10000;
export const WARMUP_RETRY_AFTER_MS = 3000;
export const MAX_MUTATING_BODY_BYTES = 16 * 1024;
export const SNAPSHOT_FRESH_MS = 15_000;
export const SNAPSHOT_SWR_MS = 60_000;
export const SNAPSHOT_CACHE_CONTROL =
  "public, max-age=15, stale-while-revalidate=60";

const SNAPSHOT_CACHE_KEY = "GET:/api/snapshot";
const USDC_STREAM_CACHE_KEY = "GET:/api/v1/chain/usdc-stream";
const MAX_L1_ENTRIES = 64;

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
  RL_READ_IP?: RateLimit;
  FALLBACK_KV?: KVNamespace;
  ORIGIN_API_URL?: string;
  ORIGIN_API_PREFIX?: string;
  ORIGIN_SHARED_SECRET?: string;
  ORIGIN_SECRET?: string;
  NEON_HTTP_URL?: string;
  NEON_DATABASE_URL?: string;
  DAILY_WRITE_QUOTA?: string;
  ALLOWED_ORIGINS?: string;
  WAKE_MAX_MS?: string;
  WAKE_POLL_INTERVAL_MS?: string;
}

interface L1CacheEntry {
  cachedAtMs: number;
  payloadJson: string;
  etag: string;
}

const l1Cache = new Map<string, L1CacheEntry>();

export function resetL1CacheForTests(): void {
  l1Cache.clear();
}

function setL1(key: string, entry: L1CacheEntry): void {
  if (l1Cache.size >= MAX_L1_ENTRIES && !l1Cache.has(key)) {
    const oldest = l1Cache.keys().next().value;
    if (oldest !== undefined) {
      l1Cache.delete(oldest);
    }
  }
  l1Cache.set(key, entry);
}

async function computeEtag(payloadJson: string): Promise<string> {
  const digest = await crypto.subtle.digest(
    "SHA-256",
    new TextEncoder().encode(payloadJson),
  );
  const bytes = new Uint8Array(digest).subarray(0, 8);
  let hex = "";
  for (const b of bytes) {
    hex += b.toString(16).padStart(2, "0");
  }
  return `W/"${hex}"`;
}

function getGateStub(env: Env): DurableObjectStub<GlobalGateDO> {
  const gateId = env.GLOBAL_GATE.idFromName("global-utc-sandbox-gate");
  return env.GLOBAL_GATE.get(gateId);
}

async function getL1L2Cache(
  env: Env,
  key: string,
): Promise<CachedSnapshotRow | null> {
  const mem = l1Cache.get(key);
  if (mem) {
    return {
      cached_at_ms: mem.cachedAtMs,
      payload_json: mem.payloadJson,
      etag: mem.etag,
    };
  }
  try {
    const gateStub = getGateStub(env);
    if (typeof gateStub.getCache === "function") {
      const l2 = await gateStub.getCache(key);
      if (l2) {
        setL1(key, {
          cachedAtMs: l2.cached_at_ms,
          payloadJson: l2.payload_json,
          etag: l2.etag,
        });
        return l2;
      }
    }
  } catch {
    // Non-fatal L2 read failure.
  }
  return null;
}

async function putL1L2Cache(
  env: Env,
  key: string,
  payloadJson: string,
  cachedAtMs = Date.now(),
): Promise<string> {
  const etag = await computeEtag(payloadJson);
  setL1(key, { cachedAtMs, payloadJson, etag });
  try {
    const gateStub = getGateStub(env);
    if (typeof gateStub.putCache === "function") {
      await gateStub.putCache(key, cachedAtMs, payloadJson, etag);
    }
  } catch {
    // Non-fatal L2 write failure.
  }
  return etag;
}

async function purgeSnapshotCache(env: Env): Promise<void> {
  l1Cache.delete(SNAPSHOT_CACHE_KEY);
  try {
    const gateStub = getGateStub(env);
    if (typeof gateStub.purgeCache === "function") {
      await gateStub.purgeCache(SNAPSHOT_CACHE_KEY);
    }
  } catch {
    // Non-fatal cache purge failure.
  }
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
      b.toString(16).padStart(2, "0"),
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
  return (
    host === "localhost" ||
    host === "127.0.0.1" ||
    host === "[::1]" ||
    host === "::1"
  );
}

/**
 * Resolves the configured upstream origin base URL while preventing loopback / raw-IP
 * targets from issuing outbound fetches on Cloudflare Workers (which fail with error 1003).
 */
export function resolveSafeOriginUrl(
  rawOrigin: string | undefined,
  requestUrl: URL,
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
  traceId: string,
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
  traceId: string,
): Headers {
  const headers = new Headers(upstreamHeaders);
  for (const name of STRIPPED_UPSTREAM_HEADERS) {
    headers.delete(name);
  }
  headers.set("X-Content-Type-Options", "nosniff");
  headers.set("X-Frame-Options", "DENY");
  headers.set("Referrer-Policy", "no-referrer");
  headers.set("X-Trace-Id", traceId);
  return headers;
}

function applyAssetSecurityHeaders(response: Response): Response {
  const headers = new Headers(response.headers);
  headers.set("X-Content-Type-Options", "nosniff");
  headers.set("X-Frame-Options", "DENY");
  headers.set("Referrer-Policy", "no-referrer");
  headers.set("Permissions-Policy", "camera=(), microphone=(), geolocation=()");
  headers.set(
    "Strict-Transport-Security",
    "max-age=63072000; includeSubDomains; preload",
  );
  const ct = headers.get("Content-Type") ?? "";
  if (ct.includes("text/html") || !headers.has("Content-Security-Policy")) {
    headers.set(
      "Content-Security-Policy",
      "default-src 'self'; script-src 'self' 'unsafe-inline' 'wasm-unsafe-eval'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; object-src 'none'; base-uri 'self'; frame-ancestors 'none'; connect-src 'self'",
    );
  }
  return new Response(response.body, {
    status: response.status,
    statusText: response.statusText,
    headers,
  });
}

function jsonErrorResponse(
  status: number,
  code: string,
  message: string,
  traceId: string,
  extraHeaders: Record<string, string> = {},
  extraErrorFields: Record<string, unknown> = {},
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
        "Content-Security-Policy": "default-src 'none'",
        "X-Content-Type-Options": "nosniff",
        "X-Frame-Options": "DENY",
        "Referrer-Policy": "no-referrer",
        "X-Trace-Id": traceId,
        ...extraHeaders,
      },
    },
  );
}

function fallbackJsonResponse(
  payload: unknown,
  traceId: string,
  reason: FallbackReason,
  extraHeaders: Record<string, string> = {},
): Response {
  return new Response(JSON.stringify(payload), {
    status: 200,
    headers: {
      "Content-Type": "application/json; charset=utf-8",
      "Cache-Control": "no-store",
      "Content-Security-Policy": "default-src 'none'",
      "X-Content-Type-Options": "nosniff",
      "X-Frame-Options": "DENY",
      "Referrer-Policy": "no-referrer",
      "X-Demo-Runtime": "edge-fallback",
      "X-Fallback-Reason": reason,
      "X-Trace-Id": traceId,
      ...extraHeaders,
    },
  });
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
        "Content-Security-Policy": "default-src 'none'",
        "Retry-After": String(Math.ceil(WARMUP_RETRY_AFTER_MS / 1000)),
        "X-Content-Type-Options": "nosniff",
        "X-Demo-Runtime": "warming-up",
        "X-Trace-Id": traceId,
      },
    },
  );
}

function rateLimitedResponse(
  message: string,
  retryAfterSeconds: number,
  traceId: string,
): Response {
  return jsonErrorResponse(
    429,
    "RATE_LIMITED",
    message,
    traceId,
    { "Retry-After": String(retryAfterSeconds) },
    { retry_after_seconds: retryAfterSeconds },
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
  traceId: string,
): Response | null {
  const secFetchSite = request.headers.get("sec-fetch-site")?.trim().toLowerCase();
  const originHeader = request.headers.get("origin")?.trim();

  if (!secFetchSite && !originHeader) {
    return jsonErrorResponse(
      403,
      "CROSS_ORIGIN_FORBIDDEN",
      "Mutating API endpoints require same-origin context (Origin or Sec-Fetch-Site).",
      traceId,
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
      traceId,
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
        traceId,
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
      traceId,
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
        traceId,
      );
    }
  }

  return null;
}

export async function readCappedBody(
  request: Request,
  maxBytes = MAX_MUTATING_BODY_BYTES,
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

async function wakeOriginViaGateDO(
  originBase: string,
  originPrefix: string,
  env: Env,
): Promise<void> {
  const secret = getOriginSecret(env);
  try {
    const gateStub = getGateStub(env);
    if (typeof gateStub.triggerWake === "function") {
      await gateStub.triggerWake(originBase, originPrefix, secret);
      return;
    }
  } catch {
    // Fall back to direct one-shot wake if DO stub mock lacks triggerWake.
  }

  const normalizedPrefix = originPrefix.replace(/\/+$/, "");
  const wakeTarget = `${originBase}${normalizedPrefix ? `${normalizedPrefix}/healthz` : "/readyz"}`;
  const headers = new Headers();
  if (secret) {
    headers.set("X-Origin-Secret", secret);
  }
  try {
    const resp = await fetch(wakeTarget, {
      method: "GET",
      headers,
      signal: AbortSignal.timeout(WAKE_TIMEOUT_MS),
    });
    await resp.body?.cancel().catch(() => {});
  } catch {
    // Best-effort wake.
  }
}

async function checkEdgeFallbackState(env: Env): Promise<{
  forceFallback: boolean;
  reason?: FallbackReason;
  neonCapped: boolean;
}> {
  try {
    if (env.FALLBACK_KV) {
      const kvVal = await env.FALLBACK_KV.get("FORCE_EDGE_FALLBACK");
      if (kvVal === "true") {
        return { forceFallback: true, reason: "kv-force", neonCapped: false };
      }
    }
  } catch {
    // Non-fatal KV error.
  }

  try {
    const gateStub = getGateStub(env);
    if (typeof gateStub.getFallbackStatus === "function") {
      const status: FallbackStatusResult = await gateStub.getFallbackStatus();
      if (status.billing_paused) {
        return {
          forceFallback: true,
          reason: "billing-paused-403",
          neonCapped: status.neon_capped,
        };
      }
      if (status.origin_unreachable) {
        return {
          forceFallback: true,
          reason: "origin-unreachable",
          neonCapped: status.neon_capped,
        };
      }
      return { forceFallback: false, neonCapped: status.neon_capped };
    }
  } catch {
    // Non-fatal DO read error.
  }

  return { forceFallback: false, neonCapped: false };
}

async function isStructuredAppErrorJson(
  resp: Response,
): Promise<{ isAppError: boolean; bodyText: string }> {
  const ct = (resp.headers.get("Content-Type") ?? "").toLowerCase();
  const bodyText = await resp.text();
  if (!ct.includes("application/json")) {
    return { isAppError: false, bodyText };
  }
  try {
    const parsed = JSON.parse(bodyText) as Record<string, unknown> | null;
    const hasAppKey =
      parsed !== null &&
      typeof parsed === "object" &&
      !Array.isArray(parsed) &&
      (("error" in parsed && Boolean(parsed.error)) ||
        ("error_code" in parsed && Boolean(parsed.error_code)));
    return { isAppError: hasAppKey, bodyText };
  } catch {
    return { isAppError: false, bodyText };
  }
}

async function recordBillingPaused(env: Env, status: number): Promise<void> {
  try {
    const gateStub = getGateStub(env);
    if (typeof gateStub.setBillingPaused === "function") {
      await gateStub.setBillingPaused(status, "billing-paused-403");
    }
  } catch {
    // Non-fatal.
  }
}

function buildFallbackSnapshotPayload(): SnapshotPayload & {
  runtime: "edge-fallback";
} {
  return {
    status: "ready",
    ready: true,
    head_seq: 0,
    head_hash: GENESIS_PREV_HASH,
    chain_valid: true,
    tamper_active: false,
    entries: [],
    balances: [],
    recent_traces: [],
    fixtures: BUILTIN_FIXTURES,
    generated_at_utc: new Date().toISOString(),
    runtime: "edge-fallback",
  };
}

function buildFallbackApiResponse(
  pathname: string,
  traceId: string,
  reason: FallbackReason,
): Response {
  if (pathname === "/healthz") {
    return fallbackJsonResponse(
      { status: "ok", mode: "edge-fallback", fallback_reason: reason },
      traceId,
      reason,
    );
  }
  if (pathname === "/api/v1/verify") {
    return fallbackJsonResponse(
      {
        valid: true,
        head_seq: 0,
        head_hash: GENESIS_PREV_HASH,
        checked_entries: 0,
        mode: "edge-fallback",
      },
      traceId,
      reason,
    );
  }
  if (pathname === "/api/v1/entries") {
    return fallbackJsonResponse(
      {
        seq: 1,
        entry_hash: GENESIS_PREV_HASH,
        prev_hash: GENESIS_PREV_HASH,
        entries: [],
        mode: "edge-fallback",
      },
      traceId,
      reason,
    );
  }
  if (pathname === "/api/v1/replay") {
    return fallbackJsonResponse(
      {
        replayed: true,
        chain_valid: true,
        entries: [],
        mode: "edge-fallback",
      },
      traceId,
      reason,
    );
  }
  if (pathname === "/api/v1/traces") {
    return fallbackJsonResponse(
      { traces: [], mode: "edge-fallback" },
      traceId,
      reason,
    );
  }
  return fallbackJsonResponse(
    {
      ok: true,
      valid: true,
      mode: "edge-fallback",
      fallback_reason: reason,
    },
    traceId,
    reason,
  );
}

async function refreshSnapshotFromNeonOrOrigin(
  request: Request,
  url: URL,
  env: Env,
  ctx: ExecutionContext,
  traceId: string,
): Promise<{ response: Response; cacheBody?: string }> {
  // Mandatory pre-Neon checks: FALLBACK_KV + GlobalGateDO (billing_paused + 11.5h/d Neon awake cap)
  const fb = await checkEdgeFallbackState(env);
  if (fb.forceFallback && fb.reason !== "origin-unreachable") {
    const reason = fb.reason ?? "kv-force";
    return {
      response: fallbackJsonResponse(
        buildFallbackSnapshotPayload(),
        traceId,
        reason,
        { "X-Edge-Cache": "FALLBACK", "X-Snapshot-Source": "edge-fallback" },
      ),
    };
  }
  if (fb.neonCapped) {
    return {
      response: fallbackJsonResponse(
        buildFallbackSnapshotPayload(),
        traceId,
        "neon-awake-cap",
        { "X-Edge-Cache": "FALLBACK", "X-Snapshot-Source": "edge-fallback" },
      ),
    };
  }

  let neonAllowed = true;
  if (env.NEON_HTTP_URL || env.NEON_DATABASE_URL) {
    try {
      const gateStub = getGateStub(env);
      if (typeof gateStub.checkNeonAwakeAndRecord === "function") {
        const res = await gateStub.checkNeonAwakeAndRecord();
        neonAllowed = res.allowed;
      }
    } catch {
      neonAllowed = true;
    }
  }

  if (!neonAllowed) {
    return {
      response: fallbackJsonResponse(
        buildFallbackSnapshotPayload(),
        traceId,
        "neon-awake-cap",
        { "X-Edge-Cache": "FALLBACK", "X-Snapshot-Source": "edge-fallback" },
      ),
    };
  }

  // Primary read path: direct HTTPS Neon Postgres snapshot (zero Render wake).
  const neonSnapshot = await fetchNeonSnapshot(
    env.NEON_HTTP_URL,
    env.NEON_DATABASE_URL,
    ORIGIN_TIMEOUT_MS,
  );
  if (neonSnapshot) {
    const bodyText = JSON.stringify(neonSnapshot);
    const headers = new Headers({
      "Content-Type": "application/json; charset=utf-8",
      "Cache-Control": SNAPSHOT_CACHE_CONTROL,
      "Content-Security-Policy": "default-src 'none'",
      "X-Edge-Cache": "MISS",
      "X-Snapshot-Source": "neon-http",
      "X-Demo-Runtime": "live-origin",
      "X-Content-Type-Options": "nosniff",
      "X-Frame-Options": "DENY",
      "Referrer-Policy": "no-referrer",
      "X-Trace-Id": traceId,
    });
    return {
      response: new Response(request.method === "HEAD" ? null : bodyText, {
        status: 200,
        headers,
      }),
      cacheBody: bodyText,
    };
  }

  if (fb.forceFallback && fb.reason === "origin-unreachable") {
    return {
      response: fallbackJsonResponse(
        buildFallbackSnapshotPayload(),
        traceId,
        "origin-unreachable",
        { "X-Edge-Cache": "FALLBACK", "X-Snapshot-Source": "edge-fallback" },
      ),
    };
  }

  // Fallback read path: bounded 2500ms origin fetch -> clean 202 warming_up.
  const originBase = resolveSafeOriginUrl(env.ORIGIN_API_URL, url);
  if (!originBase) {
    return {
      response: jsonErrorResponse(
        503,
        "ORIGIN_UNCONFIGURED",
        "Snapshot origin is not configured for edge routing.",
        traceId,
      ),
    };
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
      },
    );
  } catch {
    ctx.waitUntil(wakeOriginViaGateDO(originBase, originPrefix, env));
    return { response: warmingUpResponse(traceId, "origin_waking") };
  }

  if (upstream.status === 402) {
    await upstream.body?.cancel();
    await recordBillingPaused(env, 402);
    return {
      response: fallbackJsonResponse(
        buildFallbackSnapshotPayload(),
        traceId,
        "billing-paused-403",
        { "X-Edge-Cache": "FALLBACK", "X-Snapshot-Source": "edge-fallback" },
      ),
    };
  }

  if (upstream.status === 403) {
    const check = await isStructuredAppErrorJson(upstream);
    if (!check.isAppError) {
      await recordBillingPaused(env, upstream.status);
      return {
        response: fallbackJsonResponse(
          buildFallbackSnapshotPayload(),
          traceId,
          "billing-paused-403",
          { "X-Edge-Cache": "FALLBACK", "X-Snapshot-Source": "edge-fallback" },
        ),
      };
    }
    const errHeaders = sanitizeResponseHeaders(upstream.headers, traceId);
    errHeaders.set("Cache-Control", "no-store");
    errHeaders.set("Content-Security-Policy", "default-src 'none'");
    errHeaders.set("X-Demo-Runtime", "live-origin");
    return {
      response: new Response(request.method === "HEAD" ? null : check.bodyText, {
        status: upstream.status,
        statusText: upstream.statusText,
        headers: errHeaders,
      }),
    };
  }

  if (upstream.status === 404) {
    const bodyText = await upstream.text();
    const errHeaders = sanitizeResponseHeaders(upstream.headers, traceId);
    errHeaders.set("Cache-Control", "no-store");
    errHeaders.set("Content-Security-Policy", "default-src 'none'");
    errHeaders.set("X-Demo-Runtime", "live-origin");
    return {
      response: new Response(request.method === "HEAD" ? null : bodyText, {
        status: 404,
        statusText: upstream.statusText,
        headers: errHeaders,
      }),
    };
  }

  if (
    upstream.status === 202 ||
    upstream.status === 502 ||
    upstream.status === 503 ||
    upstream.status === 504
  ) {
    if (upstream.status >= 500) {
      ctx.waitUntil(wakeOriginViaGateDO(originBase, originPrefix, env));
    }
    await upstream.body?.cancel();
    return {
      response: warmingUpResponse(
        traceId,
        upstream.status === 202 ? "rehydrating" : "upstream_booting",
      ),
    };
  }

  if (upstream.status >= 500) {
    await upstream.body?.cancel();
    return {
      response: fallbackJsonResponse(
        buildFallbackSnapshotPayload(),
        traceId,
        "origin-unreachable",
        { "X-Edge-Cache": "FALLBACK", "X-Snapshot-Source": "edge-fallback" },
      ),
    };
  }

  const responseHeaders = sanitizeResponseHeaders(upstream.headers, traceId);
  responseHeaders.set("X-Edge-Cache", "MISS");
  responseHeaders.set("X-Snapshot-Source", "origin");
  responseHeaders.set("X-Demo-Runtime", "live-origin");
  responseHeaders.set("Content-Security-Policy", "default-src 'none'");

  if (upstream.status === 200) {
    responseHeaders.set("Cache-Control", SNAPSHOT_CACHE_CONTROL);
    const bodyText = await upstream.text();
    return {
      response: new Response(request.method === "HEAD" ? null : bodyText, {
        status: 200,
        headers: responseHeaders,
      }),
      cacheBody: bodyText,
    };
  }

  responseHeaders.set("Cache-Control", "no-store");
  return {
    response: new Response(request.method === "HEAD" ? null : upstream.body, {
      status: upstream.status,
      statusText: upstream.statusText,
      headers: responseHeaders,
    }),
  };
}

async function handleSnapshot(
  request: Request,
  env: Env,
  ctx: ExecutionContext,
  traceId: string,
): Promise<Response> {
  if (request.method !== "GET" && request.method !== "HEAD") {
    return jsonErrorResponse(
      405,
      "METHOD_NOT_ALLOWED",
      "Snapshot endpoint supports GET and HEAD only.",
      traceId,
      { Allow: "GET, HEAD" },
    );
  }

  const url = new URL(request.url);
  const fb = await checkEdgeFallbackState(env);
  if (fb.forceFallback && fb.reason !== "origin-unreachable") {
    const reason = fb.reason ?? "kv-force";
    return fallbackJsonResponse(buildFallbackSnapshotPayload(), traceId, reason, {
      "X-Edge-Cache": "FALLBACK",
      "X-Snapshot-Source": "edge-fallback",
    });
  }

  const cached = await getL1L2Cache(env, SNAPSHOT_CACHE_KEY);
  if (cached) {
    const ageMs =
      cached.cached_at_ms > 0
        ? Math.max(0, Date.now() - cached.cached_at_ms)
        : SNAPSHOT_SWR_MS;

    if (ageMs < SNAPSHOT_FRESH_MS) {
      return new Response(request.method === "HEAD" ? null : cached.payload_json, {
        status: 200,
        headers: {
          "Content-Type": "application/json; charset=utf-8",
          "Cache-Control": SNAPSHOT_CACHE_CONTROL,
          "Content-Security-Policy": "default-src 'none'",
          "X-Edge-Cache": "HIT",
          "X-Snapshot-Source": "edge-cache",
          "X-Demo-Runtime": "live-origin",
          "X-Content-Type-Options": "nosniff",
          "X-Frame-Options": "DENY",
          "Referrer-Policy": "no-referrer",
          "X-Trace-Id": traceId,
          ...(cached.etag ? { ETag: cached.etag } : {}),
        },
      });
    }

    if (ageMs < SNAPSHOT_SWR_MS) {
      ctx.waitUntil(
        (async () => {
          const refreshed = await refreshSnapshotFromNeonOrOrigin(
            request,
            url,
            env,
            ctx,
            traceId,
          );
          if (refreshed.cacheBody) {
            await putL1L2Cache(env, SNAPSHOT_CACHE_KEY, refreshed.cacheBody);
          }
        })().catch(() => {}),
      );
      return new Response(request.method === "HEAD" ? null : cached.payload_json, {
        status: 200,
        headers: {
          "Content-Type": "application/json; charset=utf-8",
          "Cache-Control": SNAPSHOT_CACHE_CONTROL,
          "Content-Security-Policy": "default-src 'none'",
          "X-Edge-Cache": "STALE",
          "X-Snapshot-Source": "edge-cache",
          "X-Demo-Runtime": "live-origin",
          "X-Content-Type-Options": "nosniff",
          "X-Frame-Options": "DENY",
          "Referrer-Policy": "no-referrer",
          "X-Trace-Id": traceId,
          ...(cached.etag ? { ETag: cached.etag } : {}),
        },
      });
    }
  }

  const result = await refreshSnapshotFromNeonOrOrigin(
    request,
    url,
    env,
    ctx,
    traceId,
  );
  if (result.cacheBody) {
    ctx.waitUntil(putL1L2Cache(env, SNAPSHOT_CACHE_KEY, result.cacheBody));
  }
  return result.response;
}

async function handleUsdcStream(
  request: Request,
  env: Env,
  traceId: string,
): Promise<Response> {
  if (request.method !== "GET" && request.method !== "HEAD") {
    return jsonErrorResponse(
      405,
      "METHOD_NOT_ALLOWED",
      "USDC stream endpoint supports GET and HEAD only.",
      traceId,
      { Allow: "GET, HEAD" },
    );
  }

  const fb = await checkEdgeFallbackState(env);
  const runtimeHeader: DemoRuntime = fb.forceFallback ? "edge-fallback" : "live-origin";
  const fallbackHeaders: Record<string, string> =
    fb.forceFallback && fb.reason ? { "X-Fallback-Reason": fb.reason } : {};

  const cached = await getL1L2Cache(env, USDC_STREAM_CACHE_KEY);
  if (cached && Date.now() - cached.cached_at_ms < SNAPSHOT_FRESH_MS) {
    return new Response(request.method === "HEAD" ? null : cached.payload_json, {
      status: 200,
      headers: {
        "Content-Type": "application/json; charset=utf-8",
        "Cache-Control": SNAPSHOT_CACHE_CONTROL,
        "Content-Security-Policy": "default-src 'none'",
        "X-Edge-Cache": "HIT",
        "X-Demo-Runtime": runtimeHeader,
        ...fallbackHeaders,
        "X-Content-Type-Options": "nosniff",
        "X-Trace-Id": traceId,
      },
    });
  }

  let payloadJson: string;
  try {
    const gateStub = getGateStub(env);
    if (typeof gateStub.getUsdcStream === "function") {
      const stream = await gateStub.getUsdcStream();
      payloadJson = JSON.stringify(stream);
    } else {
      payloadJson = JSON.stringify(
        toPublicUsdcStreamPayload(
          SEEDED_BASE_SEPOLIA_TRANSFERS,
          { from: 75629120, to: 75629270 },
          "seeded-historical-fallback",
          false,
        ),
      );
    }
  } catch {
    payloadJson = JSON.stringify(
      toPublicUsdcStreamPayload(
        SEEDED_BASE_SEPOLIA_TRANSFERS,
        { from: 75629120, to: 75629270 },
        "seeded-historical-fallback",
        false,
      ),
    );
  }

  await putL1L2Cache(env, USDC_STREAM_CACHE_KEY, payloadJson);
  return new Response(request.method === "HEAD" ? null : payloadJson, {
    status: 200,
    headers: {
      "Content-Type": "application/json; charset=utf-8",
      "Cache-Control": SNAPSHOT_CACHE_CONTROL,
      "Content-Security-Policy": "default-src 'none'",
      "X-Edge-Cache": "MISS",
      "X-Demo-Runtime": runtimeHeader,
      ...fallbackHeaders,
      "X-Content-Type-Options": "nosniff",
      "X-Trace-Id": traceId,
    },
  });
}

async function checkReadRateLimit(
  request: Request,
  env: Env,
): Promise<boolean> {
  const clientIp =
    request.headers.get("cf-connecting-ip") ||
    request.headers.get("x-forwarded-for")?.split(",")[0]?.trim() ||
    "anonymous";

  if (env.RL_READ_IP) {
    const res = await env.RL_READ_IP.limit({ key: clientIp });
    return res.success;
  }

  try {
    const gateStub = getGateStub(env);
    if (typeof gateStub.checkReadRateLimit === "function") {
      const res = await gateStub.checkReadRateLimit(clientIp);
      return res.success;
    }
  } catch {
    // Allow read if DO check transiently unavailable.
  }

  return true;
}

const VERILEDGER_ROUTE_METHODS: Readonly<Record<string, readonly string[]>> = {
  "/healthz": ["GET", "HEAD"],
  "/api/snapshot": ["GET", "HEAD"],
  "/api/v1/snapshot": ["GET", "HEAD"],
  "/api/v1/validate/fixtures": ["GET", "HEAD"],
  "/api/v1/chain/usdc-stream": ["GET", "HEAD"],
  "/api/v1/entries": ["GET", "HEAD", "POST"],
  "/api/v1/verify": ["GET", "HEAD"],
  "/api/v1/replay": ["GET", "HEAD"],
  "/api/v1/traces": ["GET", "HEAD"],
  "/api/v1/simulate-tamper": ["POST"],
  "/api/v1/simulate-tamper/reset": ["POST"],
  "/api/v1/validate": ["POST"],
  "/api/v1/reconcile/usdc": ["POST"],
};

function matchAllowedVeriledgerMethods(pathname: string): readonly string[] | null {
  return VERILEDGER_ROUTE_METHODS[pathname] ?? null;
}

async function stripBodyIfHead(method: string, response: Response): Promise<Response> {
  if (method !== "HEAD" || response.body === null) {
    return response;
  }
  await response.body.cancel().catch(() => {});
  return new Response(null, {
    status: response.status,
    statusText: response.statusText,
    headers: response.headers,
  });
}

async function handleApiProxy(
  request: Request,
  env: Env,
  ctx: ExecutionContext,
  traceId: string,
): Promise<Response> {
  const url = new URL(request.url);

  // Serve static zero-PII synthetic fixtures directly from edge without waking Render.
  if (
    (request.method === "GET" || request.method === "HEAD") &&
    url.pathname === "/api/v1/validate/fixtures"
  ) {
    return new Response(
      request.method === "HEAD" ? null : JSON.stringify(BUILTIN_FIXTURES),
      {
        status: 200,
        headers: {
          "Content-Type": "application/json; charset=utf-8",
          "Cache-Control": "public, max-age=300",
          "Content-Security-Policy": "default-src 'none'",
          "X-Edge-Cache": "STATIC",
          "X-Demo-Runtime": "live-origin",
          "X-Content-Type-Options": "nosniff",
          "X-Trace-Id": traceId,
        },
      },
    );
  }

  if (url.pathname === "/api/v1/chain/usdc-stream") {
    return handleUsdcStream(request, env, traceId);
  }

  const isWriteMethod = isMutatingMethod(request.method);
  let bufferedBody: Uint8Array | undefined;

  if (isWriteMethod) {
    const headerRejection = validateMutatingRequestHeaders(
      request,
      url,
      env,
      traceId,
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
        traceId,
      );
    }
    bufferedBody = bodyResult.body;
  }

  // Separate generous 60/60s/IP read bucket for origin-proxied GETs (/healthz exempt)
  if (!isWriteMethod && url.pathname !== "/healthz") {
    const readAllowed = await checkReadRateLimit(request, env);
    if (!readAllowed) {
      return rateLimitedResponse(
        "Per-minute read rate limit exceeded. Retry shortly.",
        60,
        traceId,
      );
    }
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
        traceId,
      );
    }

    const fbPre = await checkEdgeFallbackState(env);
    if (fbPre.forceFallback) {
      return buildFallbackApiResponse(
        url.pathname,
        traceId,
        fbPre.reason ?? "kv-force",
      );
    }

    const dailyLimit = Math.max(
      1,
      Number.parseInt(env.DAILY_WRITE_QUOTA || "300", 10) || 300,
    );
    let quota: QuotaCheckResult;
    try {
      const gateStub = getGateStub(env);
      quota = await gateStub.checkAndConsume(dailyLimit);
    } catch {
      return jsonErrorResponse(
        503,
        "QUOTA_GATE_UNAVAILABLE",
        "Sandbox quota gate temporarily unavailable. Retry shortly.",
        traceId,
      );
    }
    if (!quota.allowed) {
      return buildFallbackApiResponse(url.pathname, traceId, "daily-write-cap");
    }
  } else {
    const fb = await checkEdgeFallbackState(env);
    if (fb.forceFallback) {
      return buildFallbackApiResponse(
        url.pathname,
        traceId,
        fb.reason ?? "kv-force",
      );
    }
  }

  const originBase = resolveSafeOriginUrl(env.ORIGIN_API_URL, url);
  if (!originBase) {
    return jsonErrorResponse(
      503,
      "ORIGIN_UNCONFIGURED",
      "Upstream API origin is not configured for edge routing.",
      traceId,
    );
  }

  const originPrefix = normalizeOriginPrefix(env.ORIGIN_API_PREFIX);
  const upstreamHeaders = buildUpstreamHeaders(request, env, traceId);
  const upstreamPath =
    url.pathname === "/healthz"
      ? originPrefix
        ? "/healthz"
        : "/readyz"
      : url.pathname;
  const upstreamMethod = request.method === "HEAD" ? "GET" : request.method;

  let upstream: Response;
  try {
    upstream = await fetch(
      `${originBase}${originPrefix}${upstreamPath}${url.search}`,
      {
        method: upstreamMethod,
        headers: upstreamHeaders,
        body:
          request.method === "GET" || request.method === "HEAD"
            ? undefined
            : bufferedBody,
        signal: AbortSignal.timeout(ORIGIN_TIMEOUT_MS),
      },
    );
  } catch {
    ctx.waitUntil(wakeOriginViaGateDO(originBase, originPrefix, env));
    return warmingUpResponse(traceId, "origin_waking");
  }

  if (upstream.status === 402) {
    await upstream.body?.cancel();
    await recordBillingPaused(env, 402);
    return buildFallbackApiResponse(url.pathname, traceId, "billing-paused-403");
  }

  if (upstream.status === 403) {
    const check = await isStructuredAppErrorJson(upstream);
    if (!check.isAppError) {
      await recordBillingPaused(env, upstream.status);
      return buildFallbackApiResponse(url.pathname, traceId, "billing-paused-403");
    }
    const responseHeaders = sanitizeResponseHeaders(upstream.headers, traceId);
    responseHeaders.set("Cache-Control", "no-store");
    responseHeaders.set("Content-Security-Policy", "default-src 'none'");
    responseHeaders.set("X-Demo-Runtime", "live-origin");
    return new Response(check.bodyText, {
      status: upstream.status,
      statusText: upstream.statusText,
      headers: responseHeaders,
    });
  }

  if (upstream.status === 404) {
    const check = await isStructuredAppErrorJson(upstream);
    if (url.pathname === "/healthz" && !check.isAppError) {
      await recordBillingPaused(env, 404);
      return buildFallbackApiResponse(url.pathname, traceId, "billing-paused-403");
    }
    const responseHeaders = sanitizeResponseHeaders(upstream.headers, traceId);
    responseHeaders.set("Cache-Control", "no-store");
    responseHeaders.set("Content-Security-Policy", "default-src 'none'");
    responseHeaders.set("X-Demo-Runtime", "live-origin");
    return new Response(check.bodyText, {
      status: 404,
      statusText: upstream.statusText,
      headers: responseHeaders,
    });
  }

  if (
    upstream.status === 202 ||
    upstream.status === 502 ||
    upstream.status === 503 ||
    upstream.status === 504
  ) {
    if (upstream.status >= 500) {
      ctx.waitUntil(wakeOriginViaGateDO(originBase, originPrefix, env));
    }
    await upstream.body?.cancel();
    return warmingUpResponse(
      traceId,
      upstream.status === 202 ? "rehydrating" : "upstream_booting",
    );
  }

  if (!isWriteMethod && upstream.status >= 500) {
    await upstream.body?.cancel();
    return buildFallbackApiResponse(url.pathname, traceId, "origin-unreachable");
  }

  if (isWriteMethod && upstream.status >= 200 && upstream.status < 300) {
    ctx.waitUntil(purgeSnapshotCache(env));
  }

  const responseHeaders = sanitizeResponseHeaders(upstream.headers, traceId);
  responseHeaders.set("Cache-Control", "no-store");
  responseHeaders.set("Content-Security-Policy", "default-src 'none'");
  responseHeaders.set("X-Demo-Runtime", "live-origin");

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
    ctx: ExecutionContext,
  ): Promise<Response> {
    const url = new URL(request.url);
    const traceId = extractTraceId(request);

    if (url.pathname.startsWith("/api/") || url.pathname === "/healthz") {
      const allowedMethods = matchAllowedVeriledgerMethods(url.pathname);
      if (!allowedMethods) {
        return stripBodyIfHead(
          request.method,
          jsonErrorResponse(
            404,
            "NOT_FOUND",
            `Route not found: ${url.pathname}`,
            traceId,
          ),
        );
      }
      if (!allowedMethods.includes(request.method)) {
        return stripBodyIfHead(
          request.method,
          jsonErrorResponse(
            405,
            "METHOD_NOT_ALLOWED",
            `Method ${request.method} not allowed for ${url.pathname}`,
            traceId,
            { Allow: allowedMethods.join(", ") },
          ),
        );
      }

      const resp =
        url.pathname === "/api/snapshot" || url.pathname === "/api/v1/snapshot"
          ? await handleSnapshot(request, env, ctx, traceId)
          : await handleApiProxy(request, env, ctx, traceId);
      return stripBodyIfHead(request.method, resp);
    }

    const assetResp = await env.ASSETS.fetch(request);
    return applyAssetSecurityHeaders(assetResp);
  },

  async scheduled(
    _controller: ScheduledController,
    env: Env,
    ctx: ExecutionContext,
  ): Promise<void> {
    // U5 15-min Base-Sepolia USDC Cron (0 Neon wakes, $0.00 GCP)
    ctx.waitUntil(
      (async () => {
        const gateStub = getGateStub(env);
        if (typeof gateStub.syncUsdcTransfers === "function") {
          const stream = await gateStub.syncUsdcTransfers();
          await putL1L2Cache(
            env,
            USDC_STREAM_CACHE_KEY,
            JSON.stringify(stream),
          );
        }
      })().catch(() => {}),
    );
  },
};

export default worker;
