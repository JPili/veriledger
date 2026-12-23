export type DemoRuntimeMode =
  | "live-origin"
  | "edge-fallback"
  | "warming-up"
  | "offline-simulator";

export interface DemoRuntimeInfo {
  runtime: DemoRuntimeMode;
  fallbackReason: string | null;
}

export type Direction = "DEBIT" | "CREDIT";

export interface EntryLine {
  account_code: string;
  direction: Direction;
  amount_cents: number;
  currency: string;
}

export interface LedgerEntry {
  seq: number;
  idempotency_key: string;
  source_service: string;
  correlation_id: string;
  prev_hash: string;
  entry_hash: string;
  canonical_json: string;
  timestamp_utc: string;
  lines: EntryLine[];
  metadata?: Record<string, unknown>;
  kafka_offset?: number | null;
}

export interface AccountBalance {
  account_code: string;
  currency: string;
  debit_cents: number;
  credit_cents: number;
  net_cents: number;
}

export interface OtelSpanRecord {
  seq_id: number;
  trace_id: string;
  span_id: string;
  parent_span_id: string;
  name: string;
  service_name: string;
  status_code: string;
  attributes: Record<string, unknown>;
  start_time_ns: string | number;
  duration_ns: string | number;
  created_at: string;
}

export interface FixtureSummary {
  id: string;
  title: string;
  format: "xml" | "json";
  profile: "peppol_bis_3" | "eu_vida" | "jp_pint";
  expected_valid: boolean;
  description: string;
  payload: string;
}

export interface UsdcTransferRecord {
  tx_hash: string;
  block_number: number;
  from: string;
  to: string;
  amount_usdc: string;
  basescan_url: string;
  status: "FINALIZED" | "REORG_DETECTED";
}

export interface UsdcStreamResponse {
  network: string;
  contract: string;
  window_blocks: {
    from: number;
    to: number;
  };
  rpc_used: string;
  reorg_detected: boolean;
  transfers: UsdcTransferRecord[];
}

export interface DecodedUsdcTransfer {
  tx_hash: string;
  block_number: number;
  contract: string;
  from: string;
  to: string;
  raw_units: string;
  amount_usdc: string;
  amount_cents: number;
}

export interface ThreeWayTieOutResponse {
  matched: boolean;
  document_valid: boolean;
  document_profile: string;
  document_id: string;
  document_currency: string;
  document_total_cents: number;
  expected_usd_cents: number;
  usdc_transfer?: DecodedUsdcTransfer | null;
  ledger_balanced: boolean;
  ledger_lines: EntryLine[];
  tie_out_hash: string;
  diagnostics: ValidationDiagnostic[];
}

export interface SnapshotReadyResponse {
  status: "ready";
  ready: true;
  head_seq: number;
  head_hash: string;
  chain_valid: boolean;
  tamper_active: boolean;
  entries: LedgerEntry[];
  balances: AccountBalance[];
  recent_traces: OtelSpanRecord[];
  fixtures: FixtureSummary[];
  generated_at_utc: string;
}

export interface WarmingUpResponse {
  status: "warming_up";
  ready: false;
  retry_after_ms: number;
  phase?: string;
}

export interface VerifyChainResponse {
  valid: boolean;
  checked_count: number;
  head_seq: number;
  head_hash: string;
  corrupted_seq?: number | null;
  expected_hash?: string | null;
  actual_hash?: string | null;
  reason?: string | null;
}

export interface SimulateTamperResponse {
  tampered_seq: number;
  before_snippet: string;
  after_snippet: string;
}

export interface ReplayResponse {
  entry_count: number;
  from_seq: number;
  to_seq: number;
  balances: AccountBalance[];
  total_debits_by_currency: Record<string, number>;
  total_credits_by_currency: Record<string, number>;
}

export interface ValidationDiagnostic {
  rule_id: string;
  severity: "ERROR" | "WARNING" | "INFO" | string;
  field_path: string;
  message: string;
}

export interface ValidateInvoiceResponse {
  valid: boolean;
  profile: string;
  invoice_id: string;
  currency: string;
  total_cents: number;
  tax_total_cents: number;
  diagnostics: ValidationDiagnostic[];
  proposed_lines: EntryLine[];
  committed_entry?: LedgerEntry | null;
}

export interface ApiErrorEnvelope {
  error: {
    code: string;
    message: string;
    retry_after_seconds?: number;
    details?: unknown;
  };
  trace_id?: string;
}
