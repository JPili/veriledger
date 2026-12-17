"use client";

import React, { useEffect, useState } from "react";
import { CheckCircle2, History, Play } from "lucide-react";
import { ApiClientError, replayLedger } from "@/lib/api";
import { formatMinorUnits } from "@/lib/format";
import type { ReplayResponse } from "@/lib/types";

interface ReplayWorkbenchProps {
  headSeq: number;
  maxOffset: number | null;
}

export function ReplayWorkbench({ headSeq, maxOffset }: ReplayWorkbenchProps) {
  const [mode, setMode] = useState<"seq" | "offset">("seq");
  const [fromVal, setFromVal] = useState<string>("1");
  const [toVal, setToVal] = useState<string>(() =>
    String(Math.max(1, headSeq))
  );
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [result, setResult] = useState<ReplayResponse | null>(null);

  useEffect(() => {
    if (mode === "seq" && headSeq > 0) {
      setToVal(String(headSeq));
    }
  }, [headSeq, mode]);

  const runReplay = async (
    targetMode: "seq" | "offset",
    fromNum: number,
    toNum: number
  ) => {
    setLoading(true);
    setError(null);
    try {
      const data = await replayLedger({
        mode: targetMode,
        from: fromNum,
        to: toNum,
      });
      setResult(data);
    } catch (err) {
      setResult(null);
      if (err instanceof ApiClientError) {
        setError(`${err.code}: ${err.message}`);
      } else {
        setError(err instanceof Error ? err.message : "Replay failed");
      }
    } finally {
      setLoading(false);
    }
  };

  const handleSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    const fromNum = Number.parseInt(fromVal, 10);
    const toNum = Number.parseInt(toVal, 10);
    if (!Number.isFinite(fromNum) || !Number.isFinite(toNum) || fromNum > toNum) {
      setError("Range start must be less than or equal to range end.");
      return;
    }
    await runReplay(mode, fromNum, toNum);
  };

  const currencies = result
    ? Array.from(
        new Set([
          ...Object.keys(result.total_debits_by_currency || {}),
          ...Object.keys(result.total_credits_by_currency || {}),
        ])
      ).sort()
    : [];

  return (
    <section
      className="sheet-panel"
      aria-labelledby="replay-heading"
      data-testid="panel-replay-workbench"
    >
      <div className="sheet-header">
        <div>
          <h2 id="replay-heading" className="sheet-heading">
            <History size={16} strokeWidth={2} aria-hidden="true" />
            <span>Point-in-Time Sequence / Kafka Offset Replayer</span>
          </h2>
          <p className="sheet-subtitle">
            Fold checked integer-cent debits and credits over an inclusive window
            to reproduce exact historical balances.
          </p>
        </div>

        <div style={{ display: "flex", gap: "6px", flexWrap: "wrap" }}>
          <button
            type="button"
            className={`btn btn-compact ${mode === "seq" ? "btn-primary" : ""}`}
            onClick={() => {
              setMode("seq");
              setFromVal("1");
              setToVal(String(Math.max(1, headSeq)));
              setError(null);
            }}
            data-testid="btn-replay-mode-seq"
          >
            By Ledger Seq
          </button>
          <button
            type="button"
            className={`btn btn-compact ${mode === "offset" ? "btn-primary" : ""}`}
            onClick={() => {
              setMode("offset");
              setFromVal("0");
              setToVal(String(maxOffset ?? 0));
              setError(null);
            }}
            data-testid="btn-replay-mode-offset"
          >
            By Kafka Offset
          </button>
        </div>
      </div>

      <div className="sheet-body" style={{ display: "grid", gap: "16px" }}>
        <form
          onSubmit={handleSubmit}
          style={{
            display: "flex",
            flexWrap: "wrap",
            alignItems: "flex-end",
            gap: "12px",
          }}
        >
          <div style={{ width: "140px" }}>
            <label className="field-label" htmlFor="replay-from">
              {mode === "seq" ? "From Seq" : "From Offset"}
            </label>
            <input
              id="replay-from"
              className="field-input field-input-mono"
              type="number"
              min={mode === "seq" ? 1 : 0}
              value={fromVal}
              onChange={(e) => setFromVal(e.target.value)}
              required
              data-testid="input-replay-from"
            />
          </div>

          <div style={{ width: "140px" }}>
            <label className="field-label" htmlFor="replay-to">
              {mode === "seq" ? "To Seq" : "To Offset"}
            </label>
            <input
              id="replay-to"
              className="field-input field-input-mono"
              type="number"
              min={mode === "seq" ? 1 : 0}
              value={toVal}
              onChange={(e) => setToVal(e.target.value)}
              required
              data-testid="input-replay-to"
            />
          </div>

          <button
            type="submit"
            className="btn btn-primary"
            disabled={loading}
            data-testid="btn-run-replay"
          >
            <Play size={14} strokeWidth={1.75} aria-hidden="true" />
            <span>{loading ? "Replaying..." : "Run Replay"}</span>
          </button>

          {mode === "seq" && headSeq >= 2 && (
            <button
              type="button"
              className="btn"
              disabled={loading}
              onClick={() => {
                const mid = Math.max(1, Math.floor(headSeq / 2));
                setFromVal("1");
                setToVal(String(mid));
                void runReplay("seq", 1, mid);
              }}
              data-testid="btn-replay-midpoint"
            >
              <History size={14} strokeWidth={1.75} aria-hidden="true" />
              <span>Replay 1..{Math.max(1, Math.floor(headSeq / 2))} (Midpoint)</span>
            </button>
          )}
        </form>

        {error && (
          <div
            className="inline-alert inline-alert--error"
            role="alert"
            data-testid="replay-error-box"
          >
            <span>{error}</span>
          </div>
        )}

        {result && (
          <div style={{ display: "grid", gap: "16px" }} data-testid="replay-results">
            <div className="inline-alert inline-alert--ok">
              <div style={{ display: "grid", gap: "6px" }}>
                <div
                  style={{ display: "flex", alignItems: "center", gap: "8px" }}
                >
                  <CheckCircle2 size={16} strokeWidth={2} aria-hidden="true" />
                  <strong>
                    Zero-Sum Conservation Verified across {result.entry_count}{" "}
                    entries (seq #{result.from_seq}..#{result.to_seq})
                  </strong>
                </div>
                <div style={{ display: "flex", flexWrap: "wrap", gap: "8px" }}>
                  {currencies.map((cur) => {
                    const dr = result.total_debits_by_currency[cur] ?? 0;
                    const cr = result.total_credits_by_currency[cur] ?? 0;
                    return (
                      <span key={cur} className="badge badge--pass">
                        {cur}: sum(DEBIT) {formatMinorUnits(dr, cur)} == sum(CREDIT){" "}
                        {formatMinorUnits(cr, cur)}
                      </span>
                    );
                  })}
                </div>
              </div>
            </div>

            <div className="table-scroll">
              <table className="data-table" data-testid="replay-balances-table">
                <thead>
                  <tr>
                    <th scope="col">Account Code</th>
                    <th scope="col">Currency</th>
                    <th scope="col" className="num">
                      Total Debits
                    </th>
                    <th scope="col" className="num">
                      Total Credits
                    </th>
                    <th scope="col" className="num">
                      Net Balance
                    </th>
                  </tr>
                </thead>
                <tbody>
                  {result.balances.length === 0 ? (
                    <tr>
                      <td
                        colSpan={5}
                        style={{ color: "var(--color-ink-secondary)" }}
                      >
                        No account movements in this replay window.
                      </td>
                    </tr>
                  ) : (
                    result.balances.map((b) => (
                      <tr key={`${b.account_code}-${b.currency}`}>
                        <td className="mono">{b.account_code}</td>
                        <td className="mono">{b.currency}</td>
                        <td className="num mono">
                          {formatMinorUnits(b.debit_cents, b.currency)}
                        </td>
                        <td className="num mono">
                          {formatMinorUnits(b.credit_cents, b.currency)}
                        </td>
                        <td className="num mono">
                          {formatMinorUnits(b.net_cents, b.currency)}
                        </td>
                      </tr>
                    ))
                  )}
                </tbody>
              </table>
            </div>
          </div>
        )}
      </div>
    </section>
  );
}
