import type {
  ApiErrorEnvelope,
  DemoRuntimeInfo,
  DemoRuntimeMode,
  EntryLine,
  FixtureSummary,
  LedgerEntry,
  OtelSpanRecord,
  ReplayResponse,
  SimulateTamperResponse,
  SnapshotReadyResponse,
  ThreeWayTieOutResponse,
  UsdcStreamResponse,
  ValidateInvoiceResponse,
  VerifyChainResponse,
  WarmingUpResponse,
} from "./types";

const API_BASE = (process.env.NEXT_PUBLIC_API_BASE || "").replace(/\/+$/, "");
const MAX_WARMUP_RETRIES = 20;
export const MAX_WARMUP_ATTEMPTS = 15;
const DEFAULT_WARMUP_RETRY_MS = 3000;

export interface OriginWarmupState {
  active: boolean;
  phase: string;
  retryAfterMs: number;
  attempt: number;
  endpoint: string;
}

type WarmupListener = (state: OriginWarmupState) => void;

const warmupListeners = new Set<WarmupListener>();
const pendingRetryWakeups = new Set<() => void>();

type RuntimeListener = (info: DemoRuntimeInfo) => void;
const runtimeListeners = new Set<RuntimeListener>();

let currentRuntimeInfo: DemoRuntimeInfo = {
  runtime: "live-origin",
  fallbackReason: null,
};

function normalizeRuntimeHeader(raw: string | null): DemoRuntimeMode | null {
  switch ((raw || "").trim().toLowerCase()) {
    case "live-origin":
      return "live-origin";
    case "edge-fallback":
      return "edge-fallback";
    case "warming-up":
      return "warming-up";
    case "offline-simulator":
      return "offline-simulator";
    default:
      return null;
  }
}

function emitRuntimeInfo(next: DemoRuntimeInfo): void {
  if (
    currentRuntimeInfo.runtime === next.runtime &&
    currentRuntimeInfo.fallbackReason === next.fallbackReason
  ) {
    return;
  }
  currentRuntimeInfo = next;
  for (const listener of runtimeListeners) {
    listener(next);
  }
}

export function subscribeDemoRuntime(listener: RuntimeListener): () => void {
  runtimeListeners.add(listener);
  listener(currentRuntimeInfo);
  return () => {
    runtimeListeners.delete(listener);
  };
}

let currentWarmupState: OriginWarmupState = {
  active: false,
  phase: "",
  retryAfterMs: 0,
  attempt: 0,
  endpoint: "",
};

function emitWarmupState(next: OriginWarmupState): void {
  currentWarmupState = next;
  for (const listener of warmupListeners) {
    listener(next);
  }
}

export function subscribeOriginWarmup(listener: WarmupListener): () => void {
  warmupListeners.add(listener);
  listener(currentWarmupState);
  return () => {
    warmupListeners.delete(listener);
  };
}

export function triggerWarmupRetryNow(): void {
  const wakeups = Array.from(pendingRetryWakeups);
  pendingRetryWakeups.clear();
  for (const wake of wakeups) {
    wake();
  }
}

function waitForWarmupRetry(ms: number): Promise<void> {
  return new Promise((resolve) => {
    let settled = false;
    const finish = () => {
      if (settled) return;
      settled = true;
      clearTimeout(timer);
      pendingRetryWakeups.delete(finish);
      resolve();
    };
    const timer = setTimeout(finish, ms);
    pendingRetryWakeups.add(finish);
  });
}

export class ApiClientError extends Error {
  status: number;
  code: string;
  traceId?: string;
  retryAfterSeconds?: number;

  constructor(
    status: number,
    code: string,
    message: string,
    traceId?: string,
    retryAfterSeconds?: number
  ) {
    super(message);
    this.name = "ApiClientError";
    this.status = status;
    this.code = code;
    this.traceId = traceId;
    this.retryAfterSeconds = retryAfterSeconds;
  }
}

function randomHex(byteLength: number): string {
  const bytes = new Uint8Array(byteLength);
  if (
    typeof globalThis.crypto !== "undefined" &&
    globalThis.crypto.getRandomValues
  ) {
    globalThis.crypto.getRandomValues(bytes);
  } else {
    for (let i = 0; i < byteLength; i += 1) {
      bytes[i] = Math.floor(Math.random() * 256);
    }
  }
  return Array.from(bytes, (b) => b.toString(16).padStart(2, "0")).join("");
}

export function createTraceparent(): string {
  return `00-${randomHex(16)}-${randomHex(8)}-01`;
}

export function parseJsonPreservingBigInts(text: string): unknown {
  const safeText = text.replace(
    /("(?:start_time_ns|duration_ns)"\s*:\s*)(-?\d{16,})(?=\s*[,}])/g,
    '$1"$2"'
  );
  return JSON.parse(safeText);
}

function isMutatingMethod(method: string | undefined): boolean {
  const upper = (method || "GET").toUpperCase();
  return (
    upper === "POST" ||
    upper === "PUT" ||
    upper === "PATCH" ||
    upper === "DELETE"
  );
}

async function requestJson<T>(
  path: string,
  init: RequestInit = {},
  options: { allowWarmingUp?: boolean; maxWarmupRetries?: number } = {}
): Promise<{ status: number; data: T; traceId: string }> {
  const maxRetries = options.maxWarmupRetries ?? MAX_WARMUP_RETRIES;

  for (let attempt = 0; attempt <= maxRetries; attempt += 1) {
    const headers = new Headers(init.headers);
    const traceparent = createTraceparent();
    headers.set("traceparent", traceparent);
    if ((init.body || isMutatingMethod(init.method)) && !headers.has("Content-Type")) {
      headers.set("Content-Type", "application/json");
    }

    const response = await fetch(`${API_BASE}${path}`, {
      ...init,
      headers,
      cache: "no-store",
    });

    const headerRuntime = normalizeRuntimeHeader(
      response.headers.get("x-demo-runtime")
    );
    const fallbackReason =
      response.headers.get("x-fallback-reason")?.trim() || null;

    const traceId =
      response.headers.get("x-trace-id") || traceparent.split("-")[1];

    const text = await response.text();
    let parsed: unknown = null;
    if (text.length > 0) {
      try {
        parsed = parseJsonPreservingBigInts(text);
      } catch {
        parsed = null;
      }
    }

    const isWarmingPayload =
      Boolean(parsed) &&
      typeof parsed === "object" &&
      "status" in (parsed as Record<string, unknown>) &&
      (parsed as { status?: string }).status === "warming_up";

    if (response.status === 202 || isWarmingPayload) {
      emitRuntimeInfo({
        runtime: headerRuntime || "warming-up",
        fallbackReason,
      });
      const warming = (parsed ?? {}) as Partial<WarmingUpResponse>;
      const retryAfterMs = Math.min(
        5000,
        Math.max(400, warming.retry_after_ms || DEFAULT_WARMUP_RETRY_MS)
      );
      const phase = warming.phase || "origin_waking";

      if (options.allowWarmingUp) {
        return {
          status: 202,
          data: {
            status: "warming_up",
            ready: false,
            retry_after_ms: warming.retry_after_ms || DEFAULT_WARMUP_RETRY_MS,
            phase,
          } as T,
          traceId,
        };
      }

      if (attempt < maxRetries) {
        emitWarmupState({
          active: true,
          phase,
          retryAfterMs,
          attempt,
          endpoint: path.split("?")[0],
        });
        await waitForWarmupRetry(retryAfterMs);
        continue;
      }

      emitWarmupState({
        active: false,
        phase: "",
        retryAfterMs: 0,
        attempt: 0,
        endpoint: "",
      });
      throw new ApiClientError(
        202,
        "WARMING_UP",
        "Origin service is still warming up; please retry shortly.",
        traceId
      );
    }

    if (currentWarmupState.active && !options.allowWarmingUp) {
      emitWarmupState({
        active: false,
        phase: "",
        retryAfterMs: 0,
        attempt: 0,
        endpoint: "",
      });
    }

    if (!response.ok) {
      if (headerRuntime) {
        emitRuntimeInfo({ runtime: headerRuntime, fallbackReason });
      }
      const env = parsed as ApiErrorEnvelope | null;
      throw new ApiClientError(
        response.status,
        env?.error?.code || `HTTP_${response.status}`,
        env?.error?.message || `Request failed with HTTP ${response.status}`,
        env?.trace_id || traceId,
        env?.error?.retry_after_seconds
      );
    }

    emitRuntimeInfo({
      runtime: headerRuntime || "live-origin",
      fallbackReason,
    });

    return {
      status: response.status,
      data: parsed as T,
      traceId,
    };
  }

  throw new ApiClientError(
    202,
    "WARMING_UP",
    "Origin service is still warming up; please retry shortly."
  );
}

export type SnapshotResult =
  | { kind: "warming_up"; payload: WarmingUpResponse; traceId: string }
  | { kind: "ready"; payload: SnapshotReadyResponse; traceId: string };

export async function fetchSnapshot(): Promise<SnapshotResult> {
  const res = await requestJson<SnapshotReadyResponse | WarmingUpResponse>(
    "/api/snapshot",
    {},
    { allowWarmingUp: true }
  );
  if (
    res.status === 202 ||
    (res.data && "status" in res.data && res.data.status === "warming_up")
  ) {
    const warming = res.data as WarmingUpResponse;
    return {
      kind: "warming_up",
      payload: {
        status: "warming_up",
        ready: false,
        retry_after_ms: warming.retry_after_ms || DEFAULT_WARMUP_RETRY_MS,
        phase: warming.phase || "rehydrating",
      },
      traceId: res.traceId,
    };
  }

  return {
    kind: "ready",
    payload: res.data as SnapshotReadyResponse,
    traceId: res.traceId,
  };
}

export interface SnapshotPollCallbacks {
  onReady: (snap: SnapshotReadyResponse) => void | Promise<void>;
  onWarmingUp: (info: {
    phase: string;
    waitMs: number;
    attempt: number;
  }) => void;
  onExhausted: (message: string) => void;
  onError: (err: unknown) => void;
  scheduleRetry: (nextAttempt: number, waitMs: number) => void;
  clearTimers: () => void;
}

export async function pollSnapshotStep(
  attempt: number,
  callbacks: SnapshotPollCallbacks,
  maxAttempts = MAX_WARMUP_ATTEMPTS
): Promise<"ready" | "warming_up" | "exhausted" | "error"> {
  callbacks.clearTimers();
  try {
    const res = await fetchSnapshot();
    if (res.kind === "warming_up") {
      if (attempt + 1 >= maxAttempts) {
        callbacks.onExhausted(
          `WARMING_UP_TIMEOUT: Origin remained warming_up after ${maxAttempts} attempts. Click Retry Snapshot to try again or use local WASM verification.`
        );
        return "exhausted";
      }
      const waitMs = Math.max(
        400,
        res.payload.retry_after_ms || DEFAULT_WARMUP_RETRY_MS
      );
      const phase = res.payload.phase || "rehydrating";
      callbacks.onWarmingUp({ phase, waitMs, attempt });
      callbacks.scheduleRetry(attempt + 1, waitMs);
      return "warming_up";
    }
    await callbacks.onReady(res.payload);
    return "ready";
  } catch (err) {
    callbacks.onError(err);
    return "error";
  }
}

export async function fetchEntries(
  limit = 50,
  beforeSeq?: number
): Promise<LedgerEntry[]> {
  const params = new URLSearchParams({ limit: String(limit) });
  if (beforeSeq !== undefined) {
    params.set("before_seq", String(beforeSeq));
  }
  const res = await requestJson<LedgerEntry[] | { entries: LedgerEntry[] }>(
    `/api/v1/entries?${params.toString()}`
  );
  return Array.isArray(res.data) ? res.data : res.data.entries || [];
}

export async function appendEntry(input: {
  idempotency_key: string;
  source_service: string;
  correlation_id: string;
  lines: EntryLine[];
  metadata?: Record<string, unknown>;
}): Promise<LedgerEntry> {
  const res = await requestJson<LedgerEntry | { entry: LedgerEntry }>(
    "/api/v1/entries",
    {
      method: "POST",
      body: JSON.stringify(input),
    }
  );
  return "entry" in res.data ? res.data.entry : res.data;
}

export async function verifyChain(): Promise<VerifyChainResponse> {
  const res = await requestJson<VerifyChainResponse>("/api/v1/verify");
  return res.data;
}

export async function simulateTamper(
  seq?: number
): Promise<SimulateTamperResponse> {
  const res = await requestJson<SimulateTamperResponse>(
    "/api/v1/simulate-tamper",
    {
      method: "POST",
      body: JSON.stringify(seq !== undefined ? { seq } : {}),
    }
  );
  return res.data;
}

export async function resetTamper(): Promise<VerifyChainResponse> {
  const res = await requestJson<VerifyChainResponse>(
    "/api/v1/simulate-tamper/reset",
    {
      method: "POST",
      body: JSON.stringify({}),
    }
  );
  return res.data;
}

export async function replayLedger(
  params:
    | { mode: "seq"; from: number; to: number }
    | { mode: "offset"; from: number; to: number }
): Promise<ReplayResponse> {
  const query = new URLSearchParams();
  if (params.mode === "seq") {
    query.set("from_seq", String(params.from));
    query.set("to_seq", String(params.to));
  } else {
    query.set("from_offset", String(params.from));
    query.set("to_offset", String(params.to));
  }
  const res = await requestJson<ReplayResponse>(
    `/api/v1/replay?${query.toString()}`
  );
  return res.data;
}

export async function fetchFixtures(): Promise<FixtureSummary[]> {
  const res = await requestJson<
    FixtureSummary[] | { fixtures: FixtureSummary[] }
  >("/api/v1/validate/fixtures");
  return Array.isArray(res.data) ? res.data : res.data.fixtures || [];
}

export async function validateInvoice(input: {
  format: "xml" | "json" | "qr_bill";
  profile:
    | "auto"
    | "peppol_bis_3"
    | "eu_vida"
    | "jp_pint"
    | "ehf_3_0"
    | "iso20022_pacs008"
    | "swiss_qr_bill";
  payload: string;
  commit_to_ledger?: boolean;
}): Promise<ValidateInvoiceResponse> {
  const res = await requestJson<ValidateInvoiceResponse>("/api/v1/validate", {
    method: "POST",
    body: JSON.stringify(input),
  });
  return res.data;
}

export async function fetchUsdcStream(): Promise<UsdcStreamResponse> {
  const res = await requestJson<UsdcStreamResponse>("/api/v1/chain/usdc-stream");
  return res.data;
}

export async function reconcileUsdcTieOut(input: {
  format: "xml" | "json" | "qr_bill";
  profile: string;
  payload: string;
  usdc_log: {
    tx_hash: string;
    block_number: number;
    contract?: string;
    topics: string[];
    data: string;
  };
  fx_rate_micros?: number;
  ledger_lines?: EntryLine[];
}): Promise<ThreeWayTieOutResponse> {
  const res = await requestJson<ThreeWayTieOutResponse>("/api/v1/reconcile/usdc", {
    method: "POST",
    body: JSON.stringify(input),
  });
  return res.data;
}

export async function fetchTraces(limit = 100): Promise<OtelSpanRecord[]> {
  const res = await requestJson<OtelSpanRecord[] | { spans: OtelSpanRecord[] }>(
    `/api/v1/traces?limit=${limit}`
  );
  return Array.isArray(res.data) ? res.data : res.data.spans || [];
}
