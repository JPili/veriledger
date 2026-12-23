"use client";

import React, { useEffect, useState } from "react";
import { CheckCircle2, Cpu, ShieldCheck } from "lucide-react";
import { truncateHash } from "@/lib/format";
import {
  computeEntryHashBrowser,
  getVerifierEngineKind,
  verifyMerkleChainBrowser,
  type VerifierEngineKind,
} from "@/lib/wasmVerifier";
import type { LedgerEntry, VerifyChainResponse } from "@/lib/types";

interface FormalWasmPanelProps {
  entries: LedgerEntry[];
}

const KANI_HARNESSES = [
  {
    harness: "proof_validate_lines_conservation_and_overflow",
    scope: "crates/veriledger-core/src/domain/accounting.rs",
    invariant:
      "Any accepted line vector (2..=4 lines) satisfies sum(DEBIT) == sum(CREDIT) > 0 per currency and rejects i64 overflow.",
    unwind: "32",
  },
  {
    harness: "proof_fold_balances_conservation",
    scope: "crates/veriledger-core/src/domain/accounting.rs",
    invariant:
      "Folding arbitrary balanced entries preserves net_cents == debit_cents - credit_cents and sum(net_cents) == 0 per currency.",
    unwind: "32",
  },
  {
    harness: "proof_preimage_framing_injective",
    scope: "crates/veriledger-core/src/domain/merkle.rs",
    invariant:
      "Length-framed write_entry_preimage(prev_hash || seq || len(cj) || cj || len(ts) || ts) is strictly injective across distinct inputs.",
    unwind: "130",
  },
  {
    harness: "proof_merkle_chain_tamper_detection",
    scope: "crates/veriledger-core/src/domain/merkle.rs",
    invariant:
      "Mutating seq, prev_hash, or entry_hash at any step deterministically fails ChainVerifier::step.",
    unwind: "160",
  },
];

const KANI_MUTATIONS = [
  {
    id: "Mutation A",
    target: "accounting.rs (`if debit_cents <= 0 || debit_cents != credit_cents` -> `if debit_cents <= 0`)",
    killedBy: "proof_validate_lines_conservation_and_overflow",
    status: "KILLED IN CI",
  },
  {
    id: "Mutation B1",
    target: "merkle.rs (`if entry.entry_hash != recomputed` -> `if false && ...`)",
    killedBy: "proof_merkle_chain_tamper_detection",
    status: "KILLED IN CI",
  },
  {
    id: "Mutation B2",
    target: "merkle.rs (drop `canonical_json.len()` framing prefix in `write_entry_preimage`)",
    killedBy: "proof_preimage_framing_injective",
    status: "KILLED IN CI",
  },
];

export function FormalWasmPanel({ entries }: FormalWasmPanelProps) {
  const [engineKind, setEngineKind] = useState<VerifierEngineKind>(
    "ts-webcrypto-fallback"
  );
  const [chainCheck, setChainCheck] = useState<VerifyChainResponse | null>(null);
  const [checking, setChecking] = useState(false);

  const [prevHash, setPrevHash] = useState(
    "0000000000000000000000000000000000000000000000000000000000000000"
  );
  const [seq, setSeq] = useState("1");
  const [canonicalJson, setCanonicalJson] = useState("{}");
  const [timestampUtc, setTimestampUtc] = useState("2026-12-20T00:00:00.000000Z");
  const [computedHash, setComputedHash] = useState<string>("");

  useEffect(() => {
    void getVerifierEngineKind().then((k) => setEngineKind(k));
  }, []);

  useEffect(() => {
    if (entries.length > 0) {
      const sample = entries[entries.length - 1];
      setPrevHash(sample.prev_hash);
      setSeq(String(sample.seq));
      setCanonicalJson(sample.canonical_json);
      setTimestampUtc(sample.timestamp_utc);
    }
  }, [entries]);

  const handleVerifyInBrowser = async () => {
    setChecking(true);
    try {
      const out = await verifyMerkleChainBrowser(entries);
      setChainCheck(out.result);
      setEngineKind(out.engine);
    } finally {
      setChecking(false);
    }
  };

  const handleComputeHash = async (e: React.FormEvent) => {
    e.preventDefault();
    const seqNum = BigInt(Math.max(1, Number.parseInt(seq, 10) || 1));
    const out = await computeEntryHashBrowser(
      prevHash,
      seqNum,
      canonicalJson,
      timestampUtc
    );
    setComputedHash(out.hash);
    setEngineKind(out.engine);
  };

  return (
    <div className="panel-stack" data-testid="panel-formal-wasm">
      <section
        className="sheet-panel"
        aria-labelledby="wasm-verifier-heading"
        data-testid="panel-wasm-verifier"
      >
        <div className="sheet-header">
          <div>
            <h2 id="wasm-verifier-heading" className="sheet-heading">
              <Cpu size={16} strokeWidth={2} aria-hidden="true" />
              <span>
                In-Browser veriledger_core.wasm Verifier (Zero Origin Wake)
              </span>
            </h2>
            <p className="sheet-subtitle">
              Executes <code className="mono">veriledger_core_bg.wasm</code> via{" "}
              <code className="mono">WebAssembly.instantiateStreaming</code>{" "}
              when present, with deterministic WebCrypto SHA-256 fallback
              locally.
            </p>
          </div>
          <span
            className={`badge ${
              engineKind === "wasm" ? "badge--pass" : "badge--ready"
            }`}
            data-testid="wasm-engine-badge"
          >
            {engineKind === "wasm"
              ? "WASM: veriledger_core_bg.wasm"
              : "TS WEBCRYPTO FALLBACK"}
          </span>
        </div>

        <div className="sheet-body sheet-body-stack--lg">
          <div className="action-group">
            <button
              type="button"
              className="btn btn-primary"
              disabled={checking}
              onClick={() => void handleVerifyInBrowser()}
              data-testid="btn-wasm-verify-chain"
            >
              <ShieldCheck size={14} strokeWidth={1.75} aria-hidden="true" />
              <span>
                {checking
                  ? "Verifying locally..."
                  : `Verify ${entries.length} Entries Locally in Browser`}
              </span>
            </button>
          </div>

          {chainCheck && (
            <div
              className={`inline-alert ${
                chainCheck.valid ? "inline-alert--ok" : "inline-alert--error"
              }`}
              data-testid="wasm-verify-result"
            >
              <div className="alert-heading">
                <CheckCircle2 size={16} strokeWidth={2} aria-hidden="true" />
                <div>
                  <strong>
                    {chainCheck.valid
                      ? `Browser Proof Verified (${chainCheck.checked_count} entries)`
                      : `Chain Break at seq #${chainCheck.corrupted_seq ?? "?"}`}
                  </strong>
                  <div className="mono alert-inline-meta">
                    HEAD #{chainCheck.head_seq} ·{" "}
                    {truncateHash(chainCheck.head_hash, 12, 8)}
                    {chainCheck.reason ? ` · ${chainCheck.reason}` : ""}
                  </div>
                </div>
              </div>
            </div>
          )}

          <form onSubmit={handleComputeHash} className="sheet-body-stack">
            <h3 className="subsection-heading">
              Preimage Hash Calculator (
              <code className="mono">compute_entry_hash_wasm</code>)
            </h3>
            <div className="field-grid-2">
              <div>
                <label className="field-label" htmlFor="wasm-prev-hash">
                  prev_hash (64-hex)
                </label>
                <input
                  id="wasm-prev-hash"
                  className="field-input field-input-mono"
                  value={prevHash}
                  onChange={(e) => setPrevHash(e.target.value)}
                />
              </div>
              <div>
                <label className="field-label" htmlFor="wasm-seq">
                  seq (u64) &amp; timestamp_utc
                </label>
                <div className="field-grid-2">
                  <input
                    id="wasm-seq"
                    className="field-input field-input-mono"
                    type="number"
                    min={1}
                    value={seq}
                    onChange={(e) => setSeq(e.target.value)}
                  />
                  <input
                    id="wasm-ts"
                    className="field-input field-input-mono"
                    value={timestampUtc}
                    onChange={(e) => setTimestampUtc(e.target.value)}
                    aria-label="timestamp_utc"
                  />
                </div>
              </div>
            </div>
            <div>
              <label className="field-label" htmlFor="wasm-cj">
                canonical_json
              </label>
              <textarea
                id="wasm-cj"
                className="field-textarea field-textarea-mono"
                rows={3}
                value={canonicalJson}
                onChange={(e) => setCanonicalJson(e.target.value)}
                spellCheck={false}
              />
            </div>
            <div className="action-group">
              <button
                type="submit"
                className="btn btn-compact"
                data-testid="btn-wasm-compute-hash"
              >
                Compute SHA-256 Preimage Hash
              </button>
              {computedHash && (
                <code
                  className="mono hash-value"
                  data-testid="wasm-computed-hash"
                >
                  {computedHash}
                </code>
              )}
            </div>
          </form>
        </div>
      </section>

      <section
        className="sheet-panel"
        aria-labelledby="kani-explorer-heading"
        data-testid="panel-kani-explorer"
      >
        <div className="sheet-header">
          <div>
            <h2 id="kani-explorer-heading" className="sheet-heading">
              <ShieldCheck size={16} strokeWidth={2} aria-hidden="true" />
              <span>AWS Kani CBMC Formal Proofs &amp; 3-Mutation-Kill Gate</span>
            </h2>
            <p className="sheet-subtitle">
              Bounded model checking in{" "}
              <code className="mono">
                crates/veriledger-core/src/domain/kani_proofs.rs
              </code>{" "}
              verified by{" "}
              <code className="mono">./scripts/verify_kani_mutations.sh</code>.
            </p>
          </div>
          <span className="badge badge--pass">4 HARNESSES · 3 MUTATIONS KILLED</span>
        </div>

        <div className="sheet-body sheet-body-stack--lg">
          <div className="table-scroll">
            <table className="data-table" data-testid="kani-harnesses-table">
              <thead>
                <tr>
                  <th scope="col">Kani Harness</th>
                  <th scope="col">Unwind</th>
                  <th scope="col">Module</th>
                  <th scope="col">Proven Invariant</th>
                </tr>
              </thead>
              <tbody>
                {KANI_HARNESSES.map((h) => (
                  <tr key={h.harness}>
                    <td className="mono">{h.harness}</td>
                    <td className="mono">{h.unwind}</td>
                    <td className="mono">{h.scope}</td>
                    <td>{h.invariant}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>

          <div className="table-scroll">
            <table className="data-table" data-testid="kani-mutations-table">
              <thead>
                <tr>
                  <th scope="col">Mutation</th>
                  <th scope="col">Injected Defect</th>
                  <th scope="col">Caught By Harness</th>
                  <th scope="col">CI Gate</th>
                </tr>
              </thead>
              <tbody>
                {KANI_MUTATIONS.map((m) => (
                  <tr key={m.id}>
                    <td className="mono">{m.id}</td>
                    <td className="mono">{m.target}</td>
                    <td className="mono">{m.killedBy}</td>
                    <td>
                      <span className="badge badge--pass">{m.status}</span>
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        </div>
      </section>
    </div>
  );
}
