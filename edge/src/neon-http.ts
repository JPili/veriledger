import { BUILTIN_FIXTURES, type InvoiceFixture } from "./fixtures";

export const GENESIS_PREV_HASH = "0".repeat(64);

export interface NeonHttpConfig {
  endpoint: string;
  connectionString?: string;
  authHeader?: string;
}

export interface SnapshotEntryLine {
  account_code: string;
  direction: "DEBIT" | "CREDIT";
  amount_cents: number;
  currency: string;
}

export interface SnapshotEntry {
  seq: number;
  idempotency_key: string;
  source_service: string;
  correlation_id: string;
  prev_hash: string;
  entry_hash: string;
  canonical_json: string;
  timestamp_utc: string;
  lines: SnapshotEntryLine[];
  metadata: Record<string, unknown>;
  kafka_offset: number | null;
}

export interface SnapshotBalance {
  account_code: string;
  currency: string;
  debit_cents: number;
  credit_cents: number;
  net_cents: number;
}

export interface SnapshotSpan {
  seq_id: number;
  trace_id: string;
  span_id: string;
  parent_span_id: string;
  name: string;
  service_name: string;
  status_code: string;
  attributes: Record<string, unknown>;
  start_time_ns: string;
  duration_ns: string;
  created_at: string;
}

export interface SnapshotPayload {
  status: "ready";
  ready: true;
  head_seq: number;
  head_hash: string;
  chain_valid: boolean;
  tamper_active: boolean;
  entries: SnapshotEntry[];
  balances: SnapshotBalance[];
  recent_traces: SnapshotSpan[];
  fixtures: readonly InvoiceFixture[];
  generated_at_utc: string;
}

interface NeonSqlResponse {
  rows?: Array<Record<string, unknown>>;
}

export const SNAPSHOT_SQL = `
WITH state AS (
  SELECT head_seq, TRIM(head_hash) AS head_hash
  FROM ledger_state
  WHERE id = 1
),
tamper AS (
  SELECT COUNT(*)::BIGINT AS cnt
  FROM tamper_backups
),
recent_entries AS (
  SELECT e.seq, e.idempotency_key, e.source_service, e.correlation_id,
         TRIM(e.prev_hash) AS prev_hash, TRIM(e.entry_hash) AS entry_hash,
         e.canonical_json, e.timestamp_utc, o.kafka_offset
  FROM audit_entries e
  LEFT JOIN veriledger_outbox_events o ON o.entry_seq = e.seq
  ORDER BY e.seq DESC
  LIMIT 50
),
entry_lines AS (
  SELECT l.entry_seq,
         json_agg(
           json_build_object(
             'account_code', l.account_code,
             'direction', l.direction,
             'amount_cents', l.amount_cents,
             'currency', TRIM(l.currency)
           ) ORDER BY l.line_index ASC
         ) AS lines
  FROM audit_lines l
  WHERE l.entry_seq IN (SELECT seq FROM recent_entries)
  GROUP BY l.entry_seq
),
entries_agg AS (
  SELECT COALESCE(
    json_agg(
      json_build_object(
        'seq', r.seq,
        'idempotency_key', r.idempotency_key,
        'source_service', r.source_service,
        'correlation_id', r.correlation_id,
        'prev_hash', r.prev_hash,
        'entry_hash', r.entry_hash,
        'canonical_json', r.canonical_json,
        'timestamp_utc', r.timestamp_utc,
        'lines', COALESCE(el.lines, '[]'::json),
        'kafka_offset', r.kafka_offset
      ) ORDER BY r.seq DESC
    ),
    '[]'::json
  ) AS items
  FROM recent_entries r
  LEFT JOIN entry_lines el ON el.entry_seq = r.seq
),
balances_agg AS (
  SELECT COALESCE(
    json_agg(
      json_build_object(
        'account_code', b.account_code,
        'currency', b.currency,
        'debit_cents', b.debit_cents,
        'credit_cents', b.credit_cents,
        'net_cents', b.debit_cents - b.credit_cents
      ) ORDER BY b.account_code ASC, b.currency ASC
    ),
    '[]'::json
  ) AS items
  FROM (
    SELECT account_code, TRIM(currency) AS currency,
           SUM(CASE WHEN direction = 'DEBIT' THEN amount_cents ELSE 0 END)::BIGINT AS debit_cents,
           SUM(CASE WHEN direction = 'CREDIT' THEN amount_cents ELSE 0 END)::BIGINT AS credit_cents
    FROM audit_lines
    GROUP BY account_code, TRIM(currency)
  ) b
),
traces_agg AS (
  SELECT COALESCE(
    json_agg(
      json_build_object(
        'seq_id', t.seq_id,
        'trace_id', t.trace_id,
        'span_id', t.span_id,
        'parent_span_id', t.parent_span_id,
        'name', t.name,
        'service_name', t.service_name,
        'status_code', t.status_code,
        'attributes', t.attributes,
        'start_time_ns', t.start_time_ns::TEXT,
        'duration_ns', t.duration_ns::TEXT,
        'created_at', to_char(t.created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD"T"HH24:MI:SS.US"Z"')
      ) ORDER BY t.seq_id DESC
    ),
    '[]'::json
  ) AS items
  FROM (
    SELECT seq_id, trace_id, span_id, parent_span_id, name, service_name,
           status_code, attributes, start_time_ns, duration_ns, created_at
    FROM otel_spans
    ORDER BY seq_id DESC
    LIMIT 100
  ) t
)
SELECT
  COALESCE((SELECT head_seq FROM state), 0)::BIGINT AS head_seq,
  COALESCE((SELECT head_hash FROM state), repeat('0', 64)) AS head_hash,
  (SELECT cnt FROM tamper)::BIGINT AS tamper_count,
  (SELECT items FROM entries_agg) AS entries,
  (SELECT items FROM balances_agg) AS balances,
  (SELECT items FROM traces_agg) AS recent_traces
`.trim();

/**
 * Returns true if hostname is loopback, unspecified, or a raw IPv4/IPv6 literal
 * that Cloudflare Workers rejects with error code 1003 on outbound fetch().
 */
export function isDisallowedEdgeHost(hostname: string): boolean {
  const host = hostname.trim().toLowerCase();
  if (!host) return true;
  if (
    host === "localhost" ||
    host.endsWith(".localhost") ||
    host === "0.0.0.0" ||
    host === "::1" ||
    host === "[::1]" ||
    host === "::" ||
    host === "[::]"
  ) {
    return true;
  }
  // Raw IPv4 literal (including 127.x.x.x, 10.x.x.x, 169.254.x.x, etc.)
  if (/^\d{1,3}(\.\d{1,3}){3}$/.test(host)) {
    return true;
  }
  // Raw IPv6 literal
  if (host.startsWith("[") || host.includes(":")) {
    return true;
  }
  return false;
}

export function parseNeonHttpConfig(
  rawNeonUrl: string | undefined,
  fallbackConnString?: string
): NeonHttpConfig | null {
  const trimmed = rawNeonUrl?.trim();
  if (!trimmed) return null;

  let parsed: URL;
  try {
    parsed = new URL(trimmed);
  } catch {
    return null;
  }

  if (isDisallowedEdgeHost(parsed.hostname)) {
    return null;
  }

  if (parsed.protocol === "postgres:" || parsed.protocol === "postgresql:") {
    return {
      endpoint: `https://${parsed.hostname}/sql`,
      connectionString: trimmed,
    };
  }

  if (parsed.protocol === "https:") {
    let authHeader: string | undefined;
    if (parsed.username || parsed.password) {
      const creds = `${decodeURIComponent(parsed.username)}:${decodeURIComponent(parsed.password)}`;
      authHeader = `Basic ${btoa(creds)}`;
    }
    const cleanUrl = new URL(parsed.toString());
    cleanUrl.username = "";
    cleanUrl.password = "";
    const conn = fallbackConnString?.trim() || undefined;
    return {
      endpoint: cleanUrl.toString(),
      connectionString: conn,
      authHeader,
    };
  }

  return null;
}

const textEncoder = new TextEncoder();

/**
 * Exact byte-for-byte match of Rust `veriledger::domain::merkle::compute_entry_hash`:
 * SHA256(prev_hash || seq_u64_be || len_u32_be(canonical_json) || canonical_json
 *        || len_u32_be(timestamp_utc) || timestamp_utc)
 */
export async function computeEntryHash(
  prevHash: string,
  seq: number,
  canonicalJson: string,
  timestampUtc: string
): Promise<string> {
  const prevBytes = textEncoder.encode(prevHash);
  const jsonBytes = textEncoder.encode(canonicalJson);
  const tsBytes = textEncoder.encode(timestampUtc);

  const totalLen =
    prevBytes.byteLength + 8 + 4 + jsonBytes.byteLength + 4 + tsBytes.byteLength;
  const buf = new Uint8Array(totalLen);
  const view = new DataView(buf.buffer);

  let offset = 0;
  buf.set(prevBytes, offset);
  offset += prevBytes.byteLength;

  view.setBigUint64(offset, BigInt(seq), false);
  offset += 8;

  view.setUint32(offset, jsonBytes.byteLength, false);
  offset += 4;

  buf.set(jsonBytes, offset);
  offset += jsonBytes.byteLength;

  view.setUint32(offset, tsBytes.byteLength, false);
  offset += 4;

  buf.set(tsBytes, offset);

  const digest = await crypto.subtle.digest("SHA-256", buf);
  return Array.from(new Uint8Array(digest), (b) =>
    b.toString(16).padStart(2, "0")
  ).join("");
}

function extractMetadata(canonicalJson: string): Record<string, unknown> {
  try {
    const parsed = JSON.parse(canonicalJson) as Record<string, unknown>;
    const meta = parsed?.metadata;
    if (meta && typeof meta === "object" && !Array.isArray(meta)) {
      return meta as Record<string, unknown>;
    }
  } catch {
    // Tampered canonical_json may intentionally violate JSON syntax.
  }
  return {};
}

function parseJsonArray<T>(raw: unknown): T[] {
  if (Array.isArray(raw)) return raw as T[];
  if (typeof raw === "string") {
    try {
      const parsed = JSON.parse(raw);
      return Array.isArray(parsed) ? (parsed as T[]) : [];
    } catch {
      return [];
    }
  }
  return [];
}

function toSafeNumber(val: unknown, fallback = 0): number {
  if (typeof val === "number" && Number.isFinite(val)) return val;
  if (typeof val === "string" && val.trim() !== "") {
    const parsed = Number(val);
    if (Number.isFinite(parsed)) return parsed;
  }
  return fallback;
}

async function verifyTailEntries(
  entriesDesc: SnapshotEntry[],
  headSeq: number,
  headHash: string,
  tamperActive: boolean
): Promise<boolean> {
  if (tamperActive) return false;
  if (headSeq === 0 && entriesDesc.length === 0) return true;
  if (entriesDesc.length === 0) return false;

  // Verify head pointer matches latest returned row
  if (
    entriesDesc[0].seq !== headSeq ||
    entriesDesc[0].entry_hash !== headHash
  ) {
    return false;
  }

  // Walk ascending from oldest fetched entry to head
  const asc = [...entriesDesc].reverse();
  for (let i = 0; i < asc.length; i += 1) {
    const entry = asc[i];
    if (i === 0 && entry.seq === 1 && entry.prev_hash !== GENESIS_PREV_HASH) {
      return false;
    }
    if (i > 0) {
      const prev = asc[i - 1];
      if (entry.seq !== prev.seq + 1 || entry.prev_hash !== prev.entry_hash) {
        return false;
      }
    }
    const recomputed = await computeEntryHash(
      entry.prev_hash,
      entry.seq,
      entry.canonical_json,
      entry.timestamp_utc
    );
    if (recomputed !== entry.entry_hash) {
      return false;
    }
  }
  return true;
}

export async function fetchNeonSnapshot(
  rawNeonUrl: string | undefined,
  fallbackConnString: string | undefined,
  timeoutMs = 2500
): Promise<SnapshotPayload | null> {
  const cfg = parseNeonHttpConfig(rawNeonUrl, fallbackConnString);
  if (!cfg) return null;

  const headers: Record<string, string> = {
    "Content-Type": "application/json",
    "Neon-Array-Mode": "false",
    "Neon-Raw-Text-Output": "false",
  };
  if (cfg.connectionString) {
    headers["Neon-Connection-String"] = cfg.connectionString;
  }
  if (cfg.authHeader) {
    headers["Authorization"] = cfg.authHeader;
  }

  let response: Response;
  try {
    response = await fetch(cfg.endpoint, {
      method: "POST",
      headers,
      body: JSON.stringify({ query: SNAPSHOT_SQL, params: [] }),
      signal: AbortSignal.timeout(timeoutMs),
    });
  } catch {
    return null;
  }

  if (!response.ok) {
    return null;
  }

  let payload: NeonSqlResponse;
  try {
    payload = (await response.json()) as NeonSqlResponse;
  } catch {
    return null;
  }

  const row = payload.rows?.[0];
  if (!row || typeof row !== "object") {
    return null;
  }

  const headSeq = toSafeNumber(row.head_seq, 0);
  const headHash =
    typeof row.head_hash === "string" && row.head_hash.trim().length > 0
      ? row.head_hash.trim()
      : GENESIS_PREV_HASH;
  const tamperActive = toSafeNumber(row.tamper_count, 0) > 0;

  const rawEntries = parseJsonArray<Record<string, unknown>>(row.entries);
  const entries: SnapshotEntry[] = rawEntries.map((item) => {
    const canonicalJson = String(item.canonical_json ?? "");
    const rawLines = parseJsonArray<Record<string, unknown>>(item.lines);
    return {
      seq: toSafeNumber(item.seq, 0),
      idempotency_key: String(item.idempotency_key ?? ""),
      source_service: String(item.source_service ?? ""),
      correlation_id: String(item.correlation_id ?? ""),
      prev_hash: String(item.prev_hash ?? "").trim(),
      entry_hash: String(item.entry_hash ?? "").trim(),
      canonical_json: canonicalJson,
      timestamp_utc: String(item.timestamp_utc ?? ""),
      lines: rawLines.map((l) => ({
        account_code: String(l.account_code ?? ""),
        direction:
          String(l.direction ?? "").toUpperCase() === "CREDIT"
            ? "CREDIT"
            : "DEBIT",
        amount_cents: toSafeNumber(l.amount_cents, 0),
        currency: String(l.currency ?? "").trim(),
      })),
      metadata: extractMetadata(canonicalJson),
      kafka_offset:
        item.kafka_offset === null || item.kafka_offset === undefined
          ? null
          : toSafeNumber(item.kafka_offset, 0),
    };
  });

  const rawBalances = parseJsonArray<Record<string, unknown>>(row.balances);
  const balances: SnapshotBalance[] = rawBalances.map((b) => {
    const debit = toSafeNumber(b.debit_cents, 0);
    const credit = toSafeNumber(b.credit_cents, 0);
    return {
      account_code: String(b.account_code ?? ""),
      currency: String(b.currency ?? "").trim(),
      debit_cents: debit,
      credit_cents: credit,
      net_cents: toSafeNumber(b.net_cents, debit - credit),
    };
  });

  const rawTraces = parseJsonArray<Record<string, unknown>>(row.recent_traces);
  const recentTraces: SnapshotSpan[] = rawTraces.map((t) => ({
    seq_id: toSafeNumber(t.seq_id, 0),
    trace_id: String(t.trace_id ?? ""),
    span_id: String(t.span_id ?? ""),
    parent_span_id: String(t.parent_span_id ?? ""),
    name: String(t.name ?? ""),
    service_name: String(t.service_name ?? ""),
    status_code: String(t.status_code ?? "OK"),
    attributes:
      t.attributes && typeof t.attributes === "object" && !Array.isArray(t.attributes)
        ? (t.attributes as Record<string, unknown>)
        : {},
    start_time_ns: String(t.start_time_ns ?? "0"),
    duration_ns: String(t.duration_ns ?? "0"),
    created_at: String(t.created_at ?? ""),
  }));

  const chainValid = await verifyTailEntries(
    entries,
    headSeq,
    headHash,
    tamperActive
  );

  return {
    status: "ready",
    ready: true,
    head_seq: headSeq,
    head_hash: headHash,
    chain_valid: chainValid,
    tamper_active: tamperActive,
    entries,
    balances,
    recent_traces: recentTraces,
    fixtures: BUILTIN_FIXTURES,
    generated_at_utc: new Date().toISOString(),
  };
}
