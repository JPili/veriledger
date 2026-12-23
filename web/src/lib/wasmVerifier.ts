import type {
  LedgerEntry,
  ThreeWayTieOutResponse,
  ValidateInvoiceResponse,
  ValidationDiagnostic,
  VerifyChainResponse,
} from "./types";

export type VerifierEngineKind = "wasm" | "ts-webcrypto-fallback";

interface WasmExportsModule {
  default: (moduleOrPath?: unknown) => Promise<unknown>;
  verify_merkle_chain_json: (entriesJson: string) => string;
  validate_invoice_json: (requestJson: string) => string;
  reconcile_iso20022_usdc_json: (requestJson: string) => string;
  compute_entry_hash_wasm: (
    prevHash: string,
    seq: bigint,
    canonicalJson: string,
    timestampUtc: string
  ) => string;
}

const GENESIS_PREV_HASH = "0".repeat(64);
let cachedWasmPromise: Promise<WasmExportsModule | null> | null = null;

async function loadWasmModule(): Promise<WasmExportsModule | null> {
  if (typeof window === "undefined" || typeof WebAssembly === "undefined") {
    return null;
  }
  if (cachedWasmPromise) {
    return cachedWasmPromise;
  }

  cachedWasmPromise = (async () => {
    try {
      const wasmResponsePromise = fetch("/wasm/veriledger_core_bg.wasm", {
        cache: "no-store",
      });
      const probe = await wasmResponsePromise;
      if (!probe.ok) {
        return null;
      }
      const contentType = (probe.headers.get("content-type") || "").toLowerCase();
      if (contentType.includes("text/html")) {
        return null;
      }

      const modUrl = "/wasm/veriledger_core.js";
      const mod = (await import(
        /* webpackIgnore: true */ modUrl
      )) as WasmExportsModule;
      if (typeof mod.default !== "function") {
        return null;
      }

      if (typeof WebAssembly.instantiateStreaming === "function") {
        await mod.default(probe);
      } else {
        const bytes = await probe.arrayBuffer();
        await mod.default(bytes);
      }
      return mod;
    } catch {
      return null;
    }
  })();

  return cachedWasmPromise;
}

export async function getVerifierEngineKind(): Promise<VerifierEngineKind> {
  const mod = await loadWasmModule();
  return mod ? "wasm" : "ts-webcrypto-fallback";
}

export async function computeEntryHashBrowser(
  prevHash: string,
  seq: number | bigint,
  canonicalJson: string,
  timestampUtc: string
): Promise<{ hash: string; engine: VerifierEngineKind }> {
  const prev = prevHash.trim() || GENESIS_PREV_HASH;
  const wasm = await loadWasmModule();
  if (wasm) {
    const hash = wasm.compute_entry_hash_wasm(
      prev,
      BigInt(seq),
      canonicalJson,
      timestampUtc
    );
    return { hash, engine: "wasm" };
  }
  const hash = await computeEntryHashWebCrypto(
    prev,
    BigInt(seq),
    canonicalJson,
    timestampUtc
  );
  return { hash, engine: "ts-webcrypto-fallback" };
}

export async function verifyMerkleChainBrowser(
  entries: LedgerEntry[]
): Promise<{ result: VerifyChainResponse; engine: VerifierEngineKind }> {
  const sorted = [...entries].sort((a, b) => a.seq - b.seq);
  const wasm = await loadWasmModule();
  if (wasm) {
    const raw = wasm.verify_merkle_chain_json(JSON.stringify(sorted));
    return {
      result: parseWasmVerifyResponse(raw),
      engine: "wasm",
    };
  }

  let expectedSeq = 1;
  let expectedPrev = GENESIS_PREV_HASH;
  let checkedCount = 0;
  let headSeq = 0;
  let headHash = GENESIS_PREV_HASH;

  for (const entry of sorted) {
    if (entry.seq !== expectedSeq) {
      return {
        engine: "ts-webcrypto-fallback",
        result: {
          valid: false,
          checked_count: checkedCount,
          head_seq: headSeq,
          head_hash: headHash,
          corrupted_seq: expectedSeq,
          expected_hash: expectedPrev,
          actual_hash: entry.entry_hash,
          reason: `sequence gap: expected seq ${expectedSeq}, found ${entry.seq}`,
        },
      };
    }

    if (entry.prev_hash !== expectedPrev) {
      return {
        engine: "ts-webcrypto-fallback",
        result: {
          valid: false,
          checked_count: checkedCount,
          head_seq: headSeq,
          head_hash: headHash,
          corrupted_seq: entry.seq,
          expected_hash: expectedPrev,
          actual_hash: entry.prev_hash,
          reason: `prev_hash mismatch at seq ${entry.seq}`,
        },
      };
    }

    const recomputed = await computeEntryHashWebCrypto(
      entry.prev_hash,
      BigInt(entry.seq),
      entry.canonical_json,
      entry.timestamp_utc
    );

    if (entry.entry_hash !== recomputed) {
      return {
        engine: "ts-webcrypto-fallback",
        result: {
          valid: false,
          checked_count: checkedCount,
          head_seq: headSeq,
          head_hash: headHash,
          corrupted_seq: entry.seq,
          expected_hash: recomputed,
          actual_hash: entry.entry_hash,
          reason: `entry_hash mismatch at seq ${entry.seq}: content altered after commit`,
        },
      };
    }

    checkedCount += 1;
    expectedSeq += 1;
    expectedPrev = entry.entry_hash;
    headSeq = entry.seq;
    headHash = entry.entry_hash;
  }

  return {
    engine: "ts-webcrypto-fallback",
    result: {
      valid: true,
      checked_count: checkedCount,
      head_seq: headSeq,
      head_hash: headHash,
      corrupted_seq: null,
      expected_hash: null,
      actual_hash: null,
      reason: null,
    },
  };
}

function extractWasmError(
  parsed: Record<string, unknown>
): { code: string; message: string } | null {
  if (!("error" in parsed) || !parsed.error || typeof parsed.error !== "object") {
    return null;
  }
  const errObj = parsed.error as Record<string, unknown>;
  const code =
    typeof errObj.code === "string" && errObj.code.trim()
      ? errObj.code
      : "WASM_ERROR";
  const message =
    typeof errObj.message === "string" && errObj.message.trim()
      ? errObj.message
      : "WASM verification failed";
  return { code, message };
}

export function parseWasmVerifyResponse(raw: string): VerifyChainResponse {
  const parsed = JSON.parse(raw) as Record<string, unknown>;
  const err = extractWasmError(parsed);
  if (err) {
    return {
      valid: false,
      checked_count: 0,
      head_seq: 0,
      head_hash: GENESIS_PREV_HASH,
      corrupted_seq: null,
      expected_hash: null,
      actual_hash: null,
      reason: `${err.code}: ${err.message}`,
    };
  }
  return parsed as unknown as VerifyChainResponse;
}

export function parseWasmValidateResponse(raw: string): ValidateInvoiceResponse {
  const parsed = JSON.parse(raw) as Record<string, unknown>;
  const err = extractWasmError(parsed);
  if (err) {
    return {
      valid: false,
      profile: "unknown",
      invoice_id: "",
      currency: "",
      total_cents: 0,
      tax_total_cents: 0,
      diagnostics: [
        {
          rule_id: err.code,
          severity: "ERROR",
          field_path: "request",
          message: err.message,
        },
      ],
      proposed_lines: [],
      committed_entry: null,
    };
  }
  const outcome = parsed as unknown as ValidateInvoiceResponse;
  return {
    ...outcome,
    diagnostics: Array.isArray(outcome.diagnostics) ? outcome.diagnostics : [],
    proposed_lines: Array.isArray(outcome.proposed_lines)
      ? outcome.proposed_lines
      : [],
  };
}

export function parseWasmTieOutResponse(raw: string): ThreeWayTieOutResponse {
  const parsed = JSON.parse(raw) as Record<string, unknown>;
  const err = extractWasmError(parsed);
  if (err) {
    const diag: ValidationDiagnostic = {
      rule_id: err.code,
      severity: "ERROR",
      field_path: "request",
      message: err.message,
    };
    return {
      matched: false,
      document_valid: false,
      document_profile: "unknown",
      document_id: "",
      document_currency: "",
      document_total_cents: 0,
      expected_usd_cents: 0,
      usdc_transfer: null,
      ledger_balanced: false,
      ledger_lines: [],
      tie_out_hash: "",
      diagnostics: [diag],
    };
  }
  const res = parsed as unknown as ThreeWayTieOutResponse;
  return {
    ...res,
    diagnostics: Array.isArray(res.diagnostics) ? res.diagnostics : [],
    ledger_lines: Array.isArray(res.ledger_lines) ? res.ledger_lines : [],
  };
}

export async function validateInvoiceWasmIfPresent(request: {
  format: string;
  profile: string;
  payload: string;
}): Promise<{ outcome: ValidateInvoiceResponse; engine: VerifierEngineKind } | null> {
  const wasm = await loadWasmModule();
  if (!wasm) return null;
  const raw = wasm.validate_invoice_json(JSON.stringify(request));
  return { outcome: parseWasmValidateResponse(raw), engine: "wasm" };
}

export async function reconcileUsdcWasmIfPresent(
  request: unknown
): Promise<{ result: ThreeWayTieOutResponse; engine: VerifierEngineKind } | null> {
  const wasm = await loadWasmModule();
  if (!wasm) return null;
  const raw = wasm.reconcile_iso20022_usdc_json(JSON.stringify(request));
  return { result: parseWasmTieOutResponse(raw), engine: "wasm" };
}

async function computeEntryHashWebCrypto(
  prevHash: string,
  seq: bigint,
  canonicalJson: string,
  timestampUtc: string
): Promise<string> {
  const enc = new TextEncoder();
  const prevBytes = enc.encode(prevHash);
  const cjBytes = enc.encode(canonicalJson);
  const tsBytes = enc.encode(timestampUtc);

  const totalLen =
    prevBytes.length + 8 + 4 + cjBytes.length + 4 + tsBytes.length;
  const preimage = new Uint8Array(totalLen);
  const view = new DataView(preimage.buffer);

  let offset = 0;
  preimage.set(prevBytes, offset);
  offset += prevBytes.length;

  view.setBigUint64(offset, seq, false);
  offset += 8;

  view.setUint32(offset, cjBytes.length, false);
  offset += 4;

  preimage.set(cjBytes, offset);
  offset += cjBytes.length;

  view.setUint32(offset, tsBytes.length, false);
  offset += 4;

  preimage.set(tsBytes, offset);

  const digest = await crypto.subtle.digest("SHA-256", preimage);
  return Array.from(new Uint8Array(digest), (b) =>
    b.toString(16).padStart(2, "0")
  ).join("");
}
