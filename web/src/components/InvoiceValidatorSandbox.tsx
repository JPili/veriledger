"use client";

import React, { useEffect, useState } from "react";
import { AlertTriangle, CheckCircle2, FileCheck2, Send } from "lucide-react";
import { ApiClientError, fetchFixtures, validateInvoice } from "@/lib/api";
import { formatMinorUnits } from "@/lib/format";
import type {
  FixtureSummary,
  LedgerEntry,
  ValidateInvoiceResponse,
} from "@/lib/types";

interface InvoiceValidatorSandboxProps {
  initialFixtures: FixtureSummary[];
  tamperActive: boolean;
  onCommittedEntry: (entry: LedgerEntry) => void;
  onValidationResult?: (res: ValidateInvoiceResponse) => void;
}

export function InvoiceValidatorSandbox({
  initialFixtures,
  tamperActive,
  onCommittedEntry,
  onValidationResult,
}: InvoiceValidatorSandboxProps) {
  const [fixtures, setFixtures] = useState<FixtureSummary[]>(initialFixtures);
  const [selectedFixtureId, setSelectedFixtureId] = useState<string>("");
  const [format, setFormat] = useState<"xml" | "json">("xml");
  const [profile, setProfile] = useState<
    "auto" | "peppol_bis_3" | "eu_vida" | "jp_pint"
  >("auto");
  const [payload, setPayload] = useState<string>("");
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [result, setResult] = useState<ValidateInvoiceResponse | null>(null);

  useEffect(() => {
    if (initialFixtures.length > 0) {
      setFixtures(initialFixtures);
      if (!selectedFixtureId) {
        const first = initialFixtures[0];
        setSelectedFixtureId(first.id);
        setFormat(first.format);
        setProfile(first.profile);
        setPayload(first.payload);
      }
      return;
    }

    let cancelled = false;
    fetchFixtures()
      .then((list) => {
        if (cancelled || list.length === 0) return;
        setFixtures(list);
        if (!selectedFixtureId) {
          setSelectedFixtureId(list[0].id);
          setFormat(list[0].format);
          setProfile(list[0].profile);
          setPayload(list[0].payload);
        }
      })
      .catch(() => {
        // Fixtures will load once backend finishes warming up.
      });
    return () => {
      cancelled = true;
    };
  }, [initialFixtures, selectedFixtureId]);

  const handlePickFixture = (fixture: FixtureSummary) => {
    setSelectedFixtureId(fixture.id);
    setFormat(fixture.format);
    setProfile(fixture.profile);
    setPayload(fixture.payload);
    setError(null);
    setResult(null);
  };

  const runValidation = async (commitToLedger: boolean) => {
    setLoading(true);
    setError(null);
    try {
      const res = await validateInvoice({
        format,
        profile,
        payload,
        commit_to_ledger: commitToLedger,
      });
      setResult(res);
      onValidationResult?.(res);
      if (res.committed_entry) {
        onCommittedEntry(res.committed_entry);
      }
    } catch (err) {
      if (err instanceof ApiClientError) {
        setError(`${err.code}: ${err.message}`);
      } else {
        setError(err instanceof Error ? err.message : "Validation failed");
      }
    } finally {
      setLoading(false);
    }
  };

  return (
    <div className="workbench-equal" data-testid="panel-invoice-validator">
      <section
        className="sheet-panel"
        aria-labelledby="validator-input-heading"
      >
        <div className="sheet-header">
          <div>
            <h2 id="validator-input-heading" className="sheet-heading">
              <FileCheck2 size={16} strokeWidth={2} aria-hidden="true" />
              <span>Peppol BIS 3.0 / EU ViDA / JP-PINT Sandbox</span>
            </h2>
            <p className="sheet-subtitle">
              Fixed-point currency precision, tax rate, and schema validation on
              zero-PII fixtures.
            </p>
          </div>
          <span className="badge badge--ready">SYNTHETIC FIXTURES</span>
        </div>

        <div className="sheet-body" style={{ display: "grid", gap: "12px" }}>
          <div>
            <span className="field-label">
              Built-in Representative Fixtures ({fixtures.length})
            </span>
            <div
              style={{ display: "flex", flexWrap: "wrap", gap: "6px" }}
              data-testid="fixture-picker"
            >
              {fixtures.length === 0 ? (
                <span
                  style={{
                    fontSize: "var(--text-xs)",
                    color: "var(--color-ink-secondary)",
                  }}
                >
                  Waiting for fixture catalog from /api/v1/validate/fixtures...
                </span>
              ) : (
                fixtures.map((f) => (
                  <button
                    key={f.id}
                    type="button"
                    className={`btn btn-compact ${
                      selectedFixtureId === f.id ? "btn-primary" : ""
                    }`}
                    onClick={() => handlePickFixture(f)}
                    data-testid={`fixture-btn-${f.id}`}
                  >
                    {f.title}
                  </button>
                ))
              )}
            </div>
          </div>

          <div
            style={{
              display: "grid",
              gridTemplateColumns: "1fr 1fr",
              gap: "10px",
            }}
          >
            <div>
              <label className="field-label" htmlFor="validator-format">
                Payload Format
              </label>
              <select
                id="validator-format"
                className="field-select"
                value={format}
                onChange={(e) => setFormat(e.target.value as "xml" | "json")}
                data-testid="select-validator-format"
              >
                <option value="xml">UBL 2.1 XML</option>
                <option value="json">Structured JSON</option>
              </select>
            </div>

            <div>
              <label className="field-label" htmlFor="validator-profile">
                Compliance Profile
              </label>
              <select
                id="validator-profile"
                className="field-select"
                value={profile}
                onChange={(e) =>
                  setProfile(
                    e.target.value as
                      | "auto"
                      | "peppol_bis_3"
                      | "eu_vida"
                      | "jp_pint"
                  )
                }
                data-testid="select-validator-profile"
              >
                <option value="auto">Auto-Detect Profile</option>
                <option value="peppol_bis_3">Peppol BIS 3.0 (EN 16931)</option>
                <option value="eu_vida">EU ViDA DRR</option>
                <option value="jp_pint">JP-PINT (Qualified Invoice)</option>
              </select>
            </div>
          </div>

          <div>
            <label className="field-label" htmlFor="validator-payload">
              Invoice Payload
            </label>
            <textarea
              id="validator-payload"
              className="field-textarea field-textarea-mono"
              rows={15}
              style={{ minHeight: "280px" }}
              value={payload}
              onChange={(e) => setPayload(e.target.value)}
              spellCheck={false}
              data-testid="textarea-validator-payload"
            />
          </div>

          <div style={{ display: "flex", flexWrap: "wrap", gap: "8px" }}>
            <button
              type="button"
              className="btn btn-primary"
              disabled={loading || !payload.trim()}
              onClick={() => void runValidation(false)}
              data-testid="btn-validate-invoice"
            >
              <FileCheck2 size={14} strokeWidth={1.75} aria-hidden="true" />
              <span>{loading ? "Validating..." : "Validate Invoice"}</span>
            </button>

            <button
              type="button"
              className="btn btn-verified"
              disabled={loading || !payload.trim() || tamperActive}
              onClick={() => void runValidation(true)}
              data-testid="btn-commit-invoice"
            >
              <Send size={14} strokeWidth={1.75} aria-hidden="true" />
              <span>Commit to Ledger</span>
            </button>
          </div>

          {error && (
            <div
              className="inline-alert inline-alert--error"
              role="alert"
              data-testid="validator-error-box"
            >
              <span>{error}</span>
            </div>
          )}
        </div>
      </section>

      <section
        className="sheet-panel"
        aria-labelledby="validator-output-heading"
      >
        <div className="sheet-header">
          <div>
            <h2 id="validator-output-heading" className="sheet-heading">
              <span>Diagnostics &amp; Canonical Double-Entry Preview</span>
            </h2>
            <p className="sheet-subtitle">
              Rule findings and positive-amount integer journal lines.
            </p>
          </div>
          {result && (
            <span
              className={`badge ${
                result.valid ? "badge--pass" : "badge--fail"
              }`}
              data-testid="validator-status-badge"
            >
              {result.valid ? "COMPLIANT" : "NON-COMPLIANT"} · {result.profile}
            </span>
          )}
        </div>

        <div className="sheet-body" style={{ display: "grid", gap: "16px" }}>
          {!result ? (
            <p style={{ margin: 0, color: "var(--color-ink-secondary)" }}>
              Select one of the 6 representative synthetic fixtures on the left
              (or edit the XML/JSON directly) and click{" "}
              <strong>Validate Invoice</strong> to inspect rule diagnostics,
              tax/currency reconciliation, and canonical double-entry lines.
            </p>
          ) : (
            <>
              <div
                className={`inline-alert ${
                  result.valid ? "inline-alert--ok" : "inline-alert--error"
                }`}
              >
                <div
                  style={{ display: "flex", alignItems: "center", gap: "8px" }}
                >
                  {result.valid ? (
                    <CheckCircle2 size={16} strokeWidth={2} aria-hidden="true" />
                  ) : (
                    <AlertTriangle
                      size={16}
                      strokeWidth={2}
                      aria-hidden="true"
                    />
                  )}
                  <div style={{ fontSize: "var(--text-xs)" }}>
                    <strong>
                      Invoice {result.invoice_id || "--"} ({result.profile})
                    </strong>
                    {result.currency && (
                      <div className="mono">
                        Total:{" "}
                        {formatMinorUnits(result.total_cents, result.currency)} ·
                        Tax:{" "}
                        {formatMinorUnits(
                          result.tax_total_cents,
                          result.currency
                        )}
                      </div>
                    )}
                  </div>
                </div>
                {result.committed_entry && (
                  <span className="badge badge--pass">
                    Committed as seq #{result.committed_entry.seq}
                  </span>
                )}
              </div>

              <div>
                <h3
                  style={{
                    margin: "0 0 8px",
                    fontSize: "var(--text-sm)",
                    fontWeight: 600,
                  }}
                >
                  Rule Diagnostics ({result.diagnostics.length})
                </h3>
                <div className="table-scroll">
                  <table
                    className="data-table"
                    data-testid="validator-diagnostics-table"
                  >
                    <thead>
                      <tr>
                        <th scope="col">Rule ID</th>
                        <th scope="col">Severity</th>
                        <th scope="col">Field Path</th>
                        <th scope="col">Message</th>
                      </tr>
                    </thead>
                    <tbody>
                      {result.diagnostics.length === 0 ? (
                        <tr>
                          <td
                            colSpan={4}
                            style={{ color: "var(--color-verified-ink)" }}
                          >
                            All structural, currency-precision, tax-rate, and
                            integer-cent reconciliation rules passed.
                          </td>
                        </tr>
                      ) : (
                        result.diagnostics.map((d, idx) => (
                          <tr key={`${d.rule_id}-${idx}`}>
                            <td className="mono">{d.rule_id}</td>
                            <td>
                              <span
                                className={`badge ${
                                  d.severity === "ERROR"
                                    ? "badge--fail"
                                    : "badge--quarantine"
                                }`}
                              >
                                {d.severity}
                              </span>
                            </td>
                            <td className="mono">{d.field_path}</td>
                            <td>{d.message}</td>
                          </tr>
                        ))
                      )}
                    </tbody>
                  </table>
                </div>
              </div>

              <div>
                <h3
                  style={{
                    margin: "0 0 8px",
                    fontSize: "var(--text-sm)",
                    fontWeight: 600,
                  }}
                >
                  Proposed Canonical Journal Lines (
                  {result.proposed_lines.length})
                </h3>
                <div className="table-scroll">
                  <table
                    className="data-table"
                    data-testid="validator-proposed-lines-table"
                  >
                    <thead>
                      <tr>
                        <th scope="col">Account</th>
                        <th scope="col">Direction</th>
                        <th scope="col" className="num">
                          Minor Units
                        </th>
                        <th scope="col" className="num">
                          Formatted
                        </th>
                      </tr>
                    </thead>
                    <tbody>
                      {result.proposed_lines.length === 0 ? (
                        <tr>
                          <td
                            colSpan={4}
                            style={{ color: "var(--color-ink-secondary)" }}
                          >
                            No journal lines emitted for invalid payload.
                          </td>
                        </tr>
                      ) : (
                        result.proposed_lines.map((line, i) => (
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
                              {formatMinorUnits(
                                line.amount_cents,
                                line.currency
                              )}
                            </td>
                          </tr>
                        ))
                      )}
                    </tbody>
                  </table>
                </div>
              </div>
            </>
          )}
        </div>
      </section>
    </div>
  );
}
