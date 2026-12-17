"use client";

import React, { useMemo, useState } from "react";
import {
  AlertOctagon,
  CheckCircle2,
  Copy,
  FilePlus2,
  Link2,
  Plus,
  RotateCcw,
  ShieldAlert,
  ShieldCheck,
  Trash2,
} from "lucide-react";
import {
  formatMinorUnits,
  formatPrettyJson,
  formatUtcTimestamp,
  truncateHash,
} from "@/lib/format";
import type {
  AccountBalance,
  EntryLine,
  LedgerEntry,
  SimulateTamperResponse,
  VerifyChainResponse,
} from "@/lib/types";

interface MerkleChainExplorerProps {
  loading: boolean;
  entries: LedgerEntry[];
  balances: AccountBalance[];
  verifyResult: VerifyChainResponse | null;
  tamperResult: SimulateTamperResponse | null;
  tamperActive: boolean;
  busyAction: string | null;
  onSelectTamperSeq: (seq: number) => void;
  onRestoreClean: () => void;
  onVerifyChain: () => void;
  onAppendEntry: (input: {
    idempotency_key: string;
    source_service: string;
    correlation_id: string;
    lines: EntryLine[];
  }) => Promise<void>;
}

function makeIdempotencyKey(): string {
  const rand = Math.random().toString(16).slice(2, 10);
  return `ui-${Date.now()}-${rand}`;
}

export function MerkleChainExplorer({
  loading,
  entries,
  balances,
  verifyResult,
  tamperResult,
  tamperActive,
  busyAction,
  onSelectTamperSeq,
  onRestoreClean,
  onVerifyChain,
  onAppendEntry,
}: MerkleChainExplorerProps) {
  const [selectedSeq, setSelectedSeq] = useState<number | null>(null);
  const [copiedHash, setCopiedHash] = useState<string | null>(null);

  const [showAppendForm, setShowAppendForm] = useState(false);
  const [idempotencyKey, setIdempotencyKey] = useState<string>(() =>
    makeIdempotencyKey()
  );
  const [sourceService, setSourceService] = useState("explorer-sandbox");
  const [correlationId, setCorrelationId] = useState("corr-manual-001");
  const [lines, setLines] = useState<EntryLine[]>([
    {
      account_code: "1010:CashSettlement",
      direction: "DEBIT",
      amount_cents: 125000,
      currency: "EUR",
    },
    {
      account_code: "4000:InvoiceRevenue",
      direction: "CREDIT",
      amount_cents: 125000,
      currency: "EUR",
    },
  ]);
  const [appendError, setAppendError] = useState<string | null>(null);

  const activeEntry = useMemo(() => {
    if (entries.length === 0) return null;
    if (selectedSeq !== null) {
      const found = entries.find((e) => e.seq === selectedSeq);
      if (found) return found;
    }
    if (verifyResult?.corrupted_seq) {
      const corrupted = entries.find(
        (e) => e.seq === verifyResult.corrupted_seq
      );
      if (corrupted) return corrupted;
    }
    return entries[0];
  }, [entries, selectedSeq, verifyResult]);

  const draftTotals = useMemo(() => {
    const byCur: Record<string, { debit: number; credit: number }> = {};
    for (const line of lines) {
      const cur = (line.currency || "USD").toUpperCase();
      if (!byCur[cur]) byCur[cur] = { debit: 0, credit: 0 };
      const amt = Number.isFinite(line.amount_cents)
        ? Math.trunc(line.amount_cents)
        : 0;
      if (line.direction === "DEBIT") byCur[cur].debit += amt;
      else byCur[cur].credit += amt;
    }
    return byCur;
  }, [lines]);

  const corruptedSeq =
    verifyResult && !verifyResult.valid
      ? verifyResult.corrupted_seq ?? tamperResult?.tampered_seq ?? null
      : null;

  const handleCopy = async (value: string) => {
    try {
      await navigator.clipboard.writeText(value);
      setCopiedHash(value);
      setTimeout(() => setCopiedHash(null), 1500);
    } catch {
      // Clipboard unavailable in restricted contexts.
    }
  };

  const handleSubmitEntry = async (e: React.FormEvent) => {
    e.preventDefault();
    setAppendError(null);
    try {
      await onAppendEntry({
        idempotency_key: idempotencyKey.trim() || makeIdempotencyKey(),
        source_service: sourceService.trim() || "explorer-sandbox",
        correlation_id: correlationId.trim() || "corr-manual",
        lines: lines.map((l) => ({
          account_code: l.account_code.trim(),
          direction: l.direction,
          amount_cents: Math.trunc(Number(l.amount_cents)),
          currency: l.currency.trim().toUpperCase(),
        })),
      });
      setIdempotencyKey(makeIdempotencyKey());
      setShowAppendForm(false);
    } catch (err) {
      setAppendError(
        err instanceof Error ? err.message : "Failed to append ledger entry"
      );
    }
  };

  return (
    <div
      style={{ display: "flex", flexDirection: "column", gap: "var(--space-4)" }}
      data-testid="panel-ledger-explorer"
    >
      {verifyResult && !verifyResult.valid && (
        <div
          className="inline-alert inline-alert--error"
          role="alert"
          data-testid="tamper-alert-banner"
        >
          <div style={{ minWidth: 0, flex: "1 1 320px" }}>
            <div
              style={{
                display: "flex",
                alignItems: "center",
                gap: "8px",
                marginBottom: "6px",
              }}
            >
              <AlertOctagon size={17} strokeWidth={2} aria-hidden="true" />
              <strong>
                Merkle Chain Break Pinpointed at Sequence #{corruptedSeq ?? "?"}
              </strong>
            </div>
            <p style={{ margin: "0 0 8px", fontSize: "var(--text-xs)" }}>
              {verifyResult.reason ||
                "Recomputed SHA-256 entry hash does not match stored entry_hash."}
            </p>
            <div
              className="mono"
              style={{
                fontSize: "var(--text-xs)",
                display: "grid",
                gap: "4px",
                wordBreak: "break-all",
              }}
            >
              <div>
                <strong>Expected:</strong>{" "}
                {verifyResult.expected_hash || "--"}
              </div>
              <div>
                <strong>Actual:</strong> {verifyResult.actual_hash || "--"}
              </div>
            </div>
            {tamperResult && (
              <div
                className="mono"
                style={{
                  marginTop: "8px",
                  padding: "8px 10px",
                  background: "var(--color-surface)",
                  border: "1px solid var(--color-rejected-border)",
                  borderRadius: "var(--radius-sm)",
                  fontSize: "var(--text-xs)",
                  wordBreak: "break-all",
                }}
                data-testid="tamper-snippet-diff"
              >
                <div>
                  <strong>Before 1-bit flip:</strong>{" "}
                  {tamperResult.before_snippet}
                </div>
                <div>
                  <strong>After 1-bit flip:</strong>{" "}
                  {tamperResult.after_snippet}
                </div>
              </div>
            )}
          </div>
          <button
            type="button"
            className="btn btn-verified"
            onClick={onRestoreClean}
            disabled={busyAction !== null}
            data-testid="btn-banner-restore"
          >
            <RotateCcw size={14} strokeWidth={1.75} aria-hidden="true" />
            <span>Restore Clean State</span>
          </button>
        </div>
      )}

      {verifyResult && verifyResult.valid && (
        <div
          className="inline-alert inline-alert--ok"
          role="status"
          data-testid="verify-proof-banner"
        >
          <div style={{ display: "flex", alignItems: "center", gap: "10px" }}>
            <CheckCircle2 size={17} strokeWidth={2} aria-hidden="true" />
            <div>
              <strong>
                Genesis-to-Head Proof Verified ({verifyResult.checked_count}{" "}
                entries intact)
              </strong>
              <div
                className="mono"
                style={{ fontSize: "var(--text-xs)", wordBreak: "break-all" }}
              >
                HEAD #{verifyResult.head_seq} · {verifyResult.head_hash}
              </div>
            </div>
          </div>
          <button
            type="button"
            className="btn btn-compact"
            onClick={onVerifyChain}
            disabled={busyAction !== null}
          >
            Re-Verify
          </button>
        </div>
      )}

      <div className="workbench-split">
        <div style={{ display: "grid", gap: "var(--space-5)", minWidth: 0 }}>
          <section
            className="sheet-panel"
            aria-labelledby="chain-explorer-heading"
          >
          <div className="sheet-header">
            <div>
              <h2 id="chain-explorer-heading" className="sheet-heading">
                <Link2 size={16} strokeWidth={2} aria-hidden="true" />
                <span>Merkle Hash-Chain Explorer ({entries.length})</span>
              </h2>
              <p className="sheet-subtitle">
                Append-only SHA-256 chain linked from genesis 0000... to head.
              </p>
            </div>
            <button
              type="button"
              className="btn btn-compact btn-primary"
              onClick={() => setShowAppendForm((prev) => !prev)}
              disabled={tamperActive}
              data-testid="btn-toggle-append"
            >
              <FilePlus2 size={13} strokeWidth={1.75} aria-hidden="true" />
              <span>{showAppendForm ? "Close Form" : "Append Double-Entry"}</span>
            </button>
          </div>

          {showAppendForm && (
            <form
              onSubmit={handleSubmitEntry}
              style={{
                padding: "var(--space-4)",
                borderBottom: "1px solid var(--color-hairline)",
                backgroundColor: "var(--color-surface-hover)",
              }}
              data-testid="append-entry-form"
            >
              <div
                style={{
                  display: "flex",
                  justifyContent: "space-between",
                  alignItems: "center",
                  flexWrap: "wrap",
                  gap: "8px",
                  marginBottom: "12px",
                }}
              >
                <strong style={{ fontSize: "var(--text-sm)" }}>
                  New Checked i64 Double-Entry
                </strong>
                <div style={{ display: "flex", gap: "6px", flexWrap: "wrap" }}>
                  <button
                    type="button"
                    className="btn btn-compact"
                    onClick={() => {
                      setAppendError(null);
                      setIdempotencyKey(makeIdempotencyKey());
                      setLines([
                        {
                          account_code: "1010:CashSettlement",
                          direction: "DEBIT",
                          amount_cents: 242000,
                          currency: "EUR",
                        },
                        {
                          account_code: "4000:InvoiceRevenue",
                          direction: "CREDIT",
                          amount_cents: 200000,
                          currency: "EUR",
                        },
                        {
                          account_code: "2100:TaxPayable",
                          direction: "CREDIT",
                          amount_cents: 42000,
                          currency: "EUR",
                        },
                      ]);
                    }}
                  >
                    Load Balanced Sample
                  </button>
                  <button
                    type="button"
                    className="btn btn-compact"
                    onClick={() => {
                      setAppendError(null);
                      setIdempotencyKey(makeIdempotencyKey());
                      setLines([
                        {
                          account_code: "1010:CashSettlement",
                          direction: "DEBIT",
                          amount_cents: 10000,
                          currency: "USD",
                        },
                        {
                          account_code: "4000:InvoiceRevenue",
                          direction: "CREDIT",
                          amount_cents: 9900,
                          currency: "USD",
                        },
                      ]);
                    }}
                  >
                    Load Unbalanced (Test 422)
                  </button>
                </div>
              </div>

              <div
                style={{
                  display: "grid",
                  gridTemplateColumns: "repeat(auto-fit, minmax(170px, 1fr))",
                  gap: "10px",
                  marginBottom: "12px",
                }}
              >
                <div>
                  <label className="field-label" htmlFor="entry-idem-key">
                    Idempotency Key
                  </label>
                  <input
                    id="entry-idem-key"
                    className="field-input field-input-mono"
                    value={idempotencyKey}
                    onChange={(e) => setIdempotencyKey(e.target.value)}
                    required
                  />
                </div>
                <div>
                  <label className="field-label" htmlFor="entry-source-svc">
                    Source Service
                  </label>
                  <input
                    id="entry-source-svc"
                    className="field-input field-input-mono"
                    value={sourceService}
                    onChange={(e) => setSourceService(e.target.value)}
                    required
                  />
                </div>
                <div>
                  <label className="field-label" htmlFor="entry-corr-id">
                    Correlation ID
                  </label>
                  <input
                    id="entry-corr-id"
                    className="field-input field-input-mono"
                    value={correlationId}
                    onChange={(e) => setCorrelationId(e.target.value)}
                    required
                  />
                </div>
              </div>

              <div style={{ display: "grid", gap: "8px", marginBottom: "12px" }}>
                {lines.map((line, idx) => (
                  <div key={idx} className="append-line-grid">
                    <div>
                      <label
                        className="field-label"
                        htmlFor={`line-account-${idx}`}
                      >
                        Account Code
                      </label>
                      <input
                        id={`line-account-${idx}`}
                        className="field-input field-input-mono"
                        value={line.account_code}
                        onChange={(e) => {
                          const next = [...lines];
                          next[idx] = {
                            ...next[idx],
                            account_code: e.target.value,
                          };
                          setLines(next);
                        }}
                        required
                      />
                    </div>
                    <div>
                      <label
                        className="field-label"
                        htmlFor={`line-dir-${idx}`}
                      >
                        Direction
                      </label>
                      <select
                        id={`line-dir-${idx}`}
                        className="field-select field-select-mono"
                        value={line.direction}
                        onChange={(e) => {
                          const next = [...lines];
                          next[idx] = {
                            ...next[idx],
                            direction: e.target.value as "DEBIT" | "CREDIT",
                          };
                          setLines(next);
                        }}
                      >
                        <option value="DEBIT">DEBIT</option>
                        <option value="CREDIT">CREDIT</option>
                      </select>
                    </div>
                    <div>
                      <label
                        className="field-label"
                        htmlFor={`line-amount-${idx}`}
                      >
                        Minor Units
                      </label>
                      <input
                        id={`line-amount-${idx}`}
                        className="field-input field-input-mono"
                        type="number"
                        min={1}
                        step={1}
                        value={line.amount_cents}
                        onChange={(e) => {
                          const next = [...lines];
                          next[idx] = {
                            ...next[idx],
                            amount_cents: Number(e.target.value),
                          };
                          setLines(next);
                        }}
                        required
                      />
                    </div>
                    <div>
                      <label
                        className="field-label"
                        htmlFor={`line-ccy-${idx}`}
                      >
                        CCY
                      </label>
                      <input
                        id={`line-ccy-${idx}`}
                        className="field-input field-input-mono"
                        maxLength={3}
                        value={line.currency}
                        onChange={(e) => {
                          const next = [...lines];
                          next[idx] = {
                            ...next[idx],
                            currency: e.target.value.toUpperCase(),
                          };
                          setLines(next);
                        }}
                        required
                      />
                    </div>
                    <button
                      type="button"
                      className="btn btn-compact"
                      onClick={() =>
                        setLines(lines.filter((_, i) => i !== idx))
                      }
                      disabled={lines.length <= 2}
                      aria-label={`Remove line ${idx + 1}`}
                    >
                      <Trash2 size={13} aria-hidden="true" />
                    </button>
                  </div>
                ))}
              </div>

              <div
                style={{
                  display: "flex",
                  flexWrap: "wrap",
                  justifyContent: "space-between",
                  alignItems: "center",
                  gap: "10px",
                }}
              >
                <div style={{ display: "flex", gap: "8px", flexWrap: "wrap" }}>
                  {Object.entries(draftTotals).map(([cur, t]) => {
                    const balanced = t.debit === t.credit && t.debit > 0;
                    return (
                      <span
                        key={cur}
                        className={`badge ${
                          balanced ? "badge--pass" : "badge--fail"
                        }`}
                      >
                        {cur}: DR {formatMinorUnits(t.debit, cur)} / CR{" "}
                        {formatMinorUnits(t.credit, cur)}
                      </span>
                    );
                  })}
                </div>

                <div style={{ display: "flex", gap: "8px" }}>
                  <button
                    type="button"
                    className="btn btn-compact"
                    onClick={() =>
                      setLines([
                        ...lines,
                        {
                          account_code: "2100:TaxPayable",
                          direction: "CREDIT",
                          amount_cents: 0,
                          currency: lines[0]?.currency || "EUR",
                        },
                      ])
                    }
                  >
                    <Plus size={13} aria-hidden="true" />
                    <span>Add Line</span>
                  </button>
                  <button
                    type="submit"
                    className="btn btn-compact btn-primary"
                    disabled={busyAction !== null}
                    data-testid="btn-submit-entry"
                  >
                    {busyAction === "append" ? "Appending..." : "Commit Entry"}
                  </button>
                </div>
              </div>

              {appendError && (
                <div
                  className="inline-alert inline-alert--error"
                  style={{ marginTop: "10px" }}
                  role="alert"
                  data-testid="append-error-box"
                >
                  <span>{appendError}</span>
                </div>
              )}
            </form>
          )}

          {loading ? (
            <div style={{ padding: "16px", display: "grid", gap: "10px" }}>
              <div className="skeleton-row" />
              <div className="skeleton-row" />
              <div className="skeleton-row" />
            </div>
          ) : entries.length === 0 ? (
            <div className="sheet-body">
              <p style={{ margin: 0, color: "var(--color-ink-secondary)" }}>
                No ledger entries committed yet. Append a checked double-entry
                transaction above or commit a validated e-invoice from the
                Invoice Validator tab.
              </p>
            </div>
          ) : (
            <ul className="chain-list" data-testid="merkle-chain-list">
              {entries.map((entry) => {
                const isCorrupted = corruptedSeq === entry.seq;
                const isSelected = activeEntry?.seq === entry.seq;
                const isPendingKafka =
                  entry.kafka_offset === null ||
                  entry.kafka_offset === undefined;

                return (
                  <li key={entry.seq}>
                    <button
                      type="button"
                      className="chain-row-btn"
                      aria-pressed={isSelected}
                      data-selected={isSelected ? "true" : "false"}
                      data-corrupted={isCorrupted ? "true" : "false"}
                      data-pending={
                        !isCorrupted && isPendingKafka ? "true" : "false"
                      }
                      onClick={() => setSelectedSeq(entry.seq)}
                      data-testid={`chain-row-${entry.seq}`}
                    >
                      <div className="chain-rail-cell" aria-hidden="true">
                        <span className="chain-rail-line" />
                        <span className="chain-node" />
                      </div>
                      <div className="chain-content">
                        <div className="chain-top">
                          <div
                            style={{
                              display: "flex",
                              alignItems: "center",
                              gap: "8px",
                              flexWrap: "wrap",
                            }}
                          >
                            <strong
                              className="mono"
                              style={{ fontSize: "var(--text-sm)" }}
                            >
                              seq #{entry.seq}
                            </strong>
                            <span className="badge">{entry.source_service}</span>
                            {isCorrupted ? (
                              <span className="badge badge--fail">
                                TAMPER DETECTED
                              </span>
                            ) : isPendingKafka ? (
                              <span className="badge badge--quarantine">
                                OUTBOX PENDING
                              </span>
                            ) : (
                              <span className="badge badge--pass">
                                VERIFIED
                              </span>
                            )}
                          </div>
                          <span
                            className="mono"
                            style={{
                              fontSize: "var(--text-xs)",
                              color: "var(--color-ink-secondary)",
                            }}
                          >
                            {formatUtcTimestamp(entry.timestamp_utc)}
                          </span>
                        </div>

                        <div className="chain-meta mono">
                          <span>
                            prev: {truncateHash(entry.prev_hash, 8, 6)}
                          </span>
                          <span>
                            hash: {truncateHash(entry.entry_hash, 10, 8)}
                          </span>
                          <span>
                            kafka:{" "}
                            {isPendingKafka
                              ? "pending"
                              : `offset ${entry.kafka_offset}`}
                          </span>
                          <span>{entry.lines.length} lines</span>
                        </div>
                      </div>
                    </button>
                  </li>
                );
              })}
            </ul>
          )}
        </section>

          <section className="sheet-panel" aria-labelledby="balances-heading">
            <div className="sheet-header">
              <div>
                <h2 id="balances-heading" className="sheet-heading">
                  <ShieldCheck size={16} strokeWidth={2} aria-hidden="true" />
                  <span>Account Balances</span>
                </h2>
                <p className="sheet-subtitle">
                  Cumulative integer minor-unit conservation across entries.
                </p>
              </div>
              <span className="badge badge--pass">ZERO-SUM</span>
            </div>
            <div className="table-scroll">
              <table className="data-table" data-testid="balances-table">
                <thead>
                  <tr>
                    <th scope="col">Account</th>
                    <th scope="col">CCY</th>
                    <th scope="col" className="num">
                      Net Balance
                    </th>
                  </tr>
                </thead>
                <tbody>
                  {balances.length === 0 ? (
                    <tr>
                      <td
                        colSpan={3}
                        style={{ color: "var(--color-ink-secondary)" }}
                      >
                        No account balances recorded yet.
                      </td>
                    </tr>
                  ) : (
                    balances.map((b) => (
                      <tr key={`${b.account_code}-${b.currency}`}>
                        <td className="mono">{b.account_code}</td>
                        <td className="mono">{b.currency}</td>
                        <td className="num mono">
                          {formatMinorUnits(b.net_cents, b.currency)}
                        </td>
                      </tr>
                    ))
                  )}
                </tbody>
              </table>
            </div>
          </section>
        </div>

        <section
          className="sheet-panel"
          aria-labelledby="entry-inspector-heading"
        >
            <div className="sheet-header">
              <div>
                <h2 id="entry-inspector-heading" className="sheet-heading">
                  <span>
                    {activeEntry
                      ? `Entry Inspector · seq #${activeEntry.seq}`
                      : "Entry Inspector"}
                  </span>
                </h2>
                <p className="sheet-subtitle">
                  Canonical hash preimage &amp; checked integer-cent journal lines.
                </p>
              </div>
              {activeEntry && !tamperActive && (
                <button
                  type="button"
                  className="btn btn-compact btn-danger"
                  onClick={() => onSelectTamperSeq(activeEntry.seq)}
                  disabled={busyAction !== null}
                  data-testid="btn-tamper-selected"
                >
                  <ShieldAlert size={13} strokeWidth={1.75} aria-hidden="true" />
                  <span>Flip 1 Bit at #{activeEntry.seq}</span>
                </button>
              )}
            </div>

            {activeEntry ? (
              <div
                className="sheet-body"
                style={{ display: "grid", gap: "12px" }}
              >
                <div
                  style={{
                    display: "grid",
                    gap: "8px",
                    fontSize: "var(--text-xs)",
                  }}
                >
                  <div>
                    <span className="field-label">Entry Hash (SHA-256)</span>
                    <div
                      style={{
                        display: "flex",
                        alignItems: "center",
                        gap: "8px",
                        justifyContent: "space-between",
                      }}
                    >
                      <code
                        className="mono"
                        style={{ wordBreak: "break-all" }}
                      >
                        {activeEntry.entry_hash}
                      </code>
                      <button
                        type="button"
                        className="btn btn-compact"
                        onClick={() => handleCopy(activeEntry.entry_hash)}
                        aria-label="Copy entry hash"
                      >
                        <Copy size={12} aria-hidden="true" />
                        <span>
                          {copiedHash === activeEntry.entry_hash
                            ? "Copied"
                            : "Copy"}
                        </span>
                      </button>
                    </div>
                  </div>

                  <div>
                    <span className="field-label">Previous Hash Link</span>
                    <code className="mono" style={{ wordBreak: "break-all" }}>
                      {activeEntry.prev_hash}
                    </code>
                  </div>

                  <div
                    style={{
                      display: "flex",
                      flexWrap: "wrap",
                      gap: "12px",
                      color: "var(--color-ink-secondary)",
                    }}
                  >
                    <span>
                      <strong>Idempotency:</strong>{" "}
                      <code className="mono">
                        {activeEntry.idempotency_key}
                      </code>
                    </span>
                    <span>
                      <strong>Correlation:</strong>{" "}
                      <code className="mono">
                        {activeEntry.correlation_id}
                      </code>
                    </span>
                  </div>
                </div>

                <div className="table-scroll">
                  <table className="data-table">
                    <thead>
                      <tr>
                        <th scope="col">Account</th>
                        <th scope="col">Dir</th>
                        <th scope="col" className="num">
                          Minor Units
                        </th>
                        <th scope="col" className="num">
                          Amount
                        </th>
                      </tr>
                    </thead>
                    <tbody>
                      {activeEntry.lines.map((line, i) => (
                        <tr key={i}>
                          <td className="mono">{line.account_code}</td>
                          <td>
                            <span
                              className={`badge ${
                                line.direction === "DEBIT"
                                  ? "badge--inflight"
                                  : "badge--pass"
                              }`}
                            >
                              {line.direction}
                            </span>
                          </td>
                          <td className="num mono">{line.amount_cents}</td>
                          <td className="num mono">
                            {formatMinorUnits(line.amount_cents, line.currency)}
                          </td>
                        </tr>
                      ))}
                    </tbody>
                  </table>
                </div>

                <div>
                  <span className="field-label">
                    Canonical Hash Preimage JSON
                  </span>
                  <pre className="code-block">
                    {formatPrettyJson(activeEntry.canonical_json)}
                  </pre>
                </div>
              </div>
            ) : (
              <div className="sheet-body">
                <p style={{ margin: 0, color: "var(--color-ink-secondary)" }}>
                  Select a Merkle chain entry to inspect its hash linkage,
                  double-entry lines, and canonical preimage JSON.
                </p>
              </div>
            )}
          </section>
      </div>
    </div>
  );
}
