import type {
  ApiErrorEnvelope,
  EntryLine,
  FixtureSummary,
  LedgerEntry,
  OtelSpanRecord,
  ReplayResponse,
  SimulateTamperResponse,
  SnapshotReadyResponse,
  ValidateInvoiceResponse,
  VerifyChainResponse,
  WarmingUpResponse,
} from "./types";

const API_BASE = (process.env.NEXT_PUBLIC_API_BASE || "").replace(/\/+$/, "");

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

function parseJsonPreservingBigInts(text: string): unknown {
  const safeText = text.replace(
    /("(?:start_time_ns|duration_ns)"\s*:\s*)(-?\d{16,})(?=\s*[,}])/g,
    '$1"$2"'
  );
  return JSON.parse(safeText);
}

async function requestJson<T>(
  path: string,
  init: RequestInit = {},
  options: { allowWarmingUp?: boolean } = {}
): Promise<{ status: number; data: T; traceId: string }> {
  const headers = new Headers(init.headers);
  const traceparent = createTraceparent();
  headers.set("traceparent", traceparent);
  if (init.body && !headers.has("Content-Type")) {
    headers.set("Content-Type", "application/json");
  }

  const response = await fetch(`${API_BASE}${path}`, {
    ...init,
    headers,
    cache: "no-store",
  });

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
    if (options.allowWarmingUp) {
      return {
        status: 202,
        data: (parsed ?? {
          status: "warming_up",
          ready: false,
          retry_after_ms: 1500,
        }) as T,
        traceId,
      };
    }
    throw new ApiClientError(
      202,
      "WARMING_UP",
      "Origin service is warming up; retry shortly.",
      traceId
    );
  }

  if (!response.ok) {
    const env = parsed as ApiErrorEnvelope | null;
    throw new ApiClientError(
      response.status,
      env?.error?.code || `HTTP_${response.status}`,
      env?.error?.message || `Request failed with HTTP ${response.status}`,
      env?.trace_id || traceId,
      env?.error?.retry_after_seconds
    );
  }

  return {
    status: response.status,
    data: parsed as T,
    traceId,
  };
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
        retry_after_ms: warming.retry_after_ms || 1500,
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
  format: "xml" | "json";
  profile: "auto" | "peppol_bis_3" | "eu_vida" | "jp_pint";
  payload: string;
  commit_to_ledger?: boolean;
}): Promise<ValidateInvoiceResponse> {
  const res = await requestJson<ValidateInvoiceResponse>("/api/v1/validate", {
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
