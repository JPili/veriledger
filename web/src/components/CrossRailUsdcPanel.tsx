"use client";

import React, { useCallback, useEffect, useState } from "react";
import {
  AlertTriangle,
  ArrowLeftRight,
  CheckCircle2,
  ExternalLink,
  RefreshCw,
} from "lucide-react";
import {
  ApiClientError,
  fetchUsdcStream,
  reconcileUsdcTieOut,
} from "@/lib/api";
import { formatMinorUnits, truncateHash } from "@/lib/format";
import { reconcileUsdcWasmIfPresent } from "@/lib/wasmVerifier";
import type {
  EntryLine,
  ThreeWayTieOutResponse,
  UsdcStreamResponse,
} from "@/lib/types";

interface TieOutPreset {
  id: string;
  title: string;
  format: "xml" | "json" | "qr_bill";
  profile: string;
  payload: string;
  fx_rate_micros?: number;
  usdc_log: {
    tx_hash: string;
    block_number: number;
    contract: string;
    topics: string[];
    data: string;
  };
  ledger_lines: EntryLine[];
}

const USDC_CONTRACT = "0x036CbD53842c5426634e7929541eC2318f3dCF7e";
const TOPIC0_TRANSFER =
  "0xddf252ad1be2c89b69c2b068fc378daa952ba7f163c4a11628f55a4df523b3ef";
const TOPIC_FROM =
  "0x0000000000000000000000001111111111111111111111111111111111111111";
const TOPIC_TO =
  "0x0000000000000000000000002222222222222222222222222222222222222222";

function encodeUint256Hex(rawUnits: bigint): string {
  return `0x${rawUnits.toString(16).padStart(64, "0")}`;
}

const PACS008_USD_XML = `<?xml version="1.0" encoding="UTF-8"?>
<Document xmlns="urn:iso:std:iso:20022:tech:xsd:pacs.008.001.08">
  <FIToFICstmrCdtTrf>
    <GrpHdr>
      <MsgId>MSG-PACS008-2026-001</MsgId>
      <CreDtTm>2026-12-20T12:00:00Z</CreDtTm>
      <NbOfTxs>1</NbOfTxs>
      <CtrlSum>250.00</CtrlSum>
    </GrpHdr>
    <CdtTrfTxInf>
      <PmtId>
        <InstrId>INSTR-SYNTH-001</InstrId>
        <EndToEndId>E2E-SYNTH-2026-001</EndToEndId>
        <UETR>9b1deb4d-3b7d-4bad-9bdd-2b0d7b3dcb6d</UETR>
      </PmtId>
      <IntrBkSttlmAmt Ccy="USD">250.00</IntrBkSttlmAmt>
      <Dbtr><Nm>Helvetia Synthetic Trading AG</Nm></Dbtr>
      <DbtrAcct><Id><IBAN>CH9300762011623852957</IBAN></Id></DbtrAcct>
      <Cdtr><Nm>ZuriClear Sandbox GmbH</Nm></Cdtr>
      <CdtrAcct><Id><IBAN>CH9300762011623852957</IBAN></Id></CdtrAcct>
      <RmtInf><Ustrd>INV-2026-001 USDC Settlement</Ustrd></RmtInf>
    </CdtTrfTxInf>
  </FIToFICstmrCdtTrf>
</Document>`;

const SWISS_QR_CHF_PAYLOAD = [
  "SPC",
  "0200",
  "1",
  "CH4431999123000889012",
  "S",
  "ZuriClear Sandbox GmbH",
  "Bahnhofstrasse",
  "42",
  "8001",
  "Zurich",
  "CH",
  "",
  "",
  "",
  "",
  "",
  "",
  "",
  "1000.00",
  "CHF",
  "S",
  "Helvetia Synthetic Trading AG",
  "Seefeldstrasse",
  "10",
  "8008",
  "Zurich",
  "CH",
  "QRR",
  "210000000003139471430009017",
  "Synthetic Swiss QR-bill CHF -> USDC tie-out",
  "EPD",
].join("\n");

const EHF_NOK_XML = `<?xml version="1.0" encoding="UTF-8"?>
<Invoice xmlns="urn:oasis:names:specification:ubl:schema:xsd:Invoice-2"
         xmlns:cac="urn:oasis:names:specification:ubl:schema:xsd:CommonAggregateComponents-2"
         xmlns:cbc="urn:oasis:names:specification:ubl:schema:xsd:CommonBasicComponents-2">
  <cbc:CustomizationID>urn:cen.eu:en16931:2017#compliant#urn:fdc:peppol.eu:2017:poacc:billing:3.0</cbc:CustomizationID>
  <cbc:ProfileID>urn:fdc:peppol.eu:2017:poacc:billing:01:1.0</cbc:ProfileID>
  <cbc:ID>EHF-SYNTH-2026-0401</cbc:ID>
  <cbc:IssueDate>2026-12-15</cbc:IssueDate>
  <cbc:DocumentCurrencyCode>NOK</cbc:DocumentCurrencyCode>
  <cac:AccountingSupplierParty>
    <cac:Party>
      <cbc:EndpointID schemeID="0192">987654325</cbc:EndpointID>
      <cac:PartyTaxScheme>
        <cbc:CompanyID>NO987654325MVA</cbc:CompanyID>
        <cac:TaxScheme><cbc:ID>VAT</cbc:ID></cac:TaxScheme>
      </cac:PartyTaxScheme>
    </cac:Party>
  </cac:AccountingSupplierParty>
  <cac:AccountingCustomerParty>
    <cac:Party>
      <cbc:EndpointID schemeID="0192">812345672</cbc:EndpointID>
    </cac:Party>
  </cac:AccountingCustomerParty>
  <cac:TaxTotal>
    <cbc:TaxAmount currencyID="NOK">3000.00</cbc:TaxAmount>
    <cac:TaxSubtotal>
      <cbc:TaxableAmount currencyID="NOK">12000.00</cbc:TaxableAmount>
      <cbc:TaxAmount currencyID="NOK">3000.00</cbc:TaxAmount>
      <cac:TaxCategory>
        <cbc:ID>S</cbc:ID>
        <cbc:Percent>25</cbc:Percent>
        <cac:TaxScheme><cbc:ID>VAT</cbc:ID></cac:TaxScheme>
      </cac:TaxCategory>
    </cac:TaxSubtotal>
  </cac:TaxTotal>
  <cac:LegalMonetaryTotal>
    <cbc:TaxExclusiveAmount currencyID="NOK">12000.00</cbc:TaxExclusiveAmount>
    <cbc:TaxInclusiveAmount currencyID="NOK">15000.00</cbc:TaxInclusiveAmount>
    <cbc:PayableAmount currencyID="NOK">15000.00</cbc:PayableAmount>
  </cac:LegalMonetaryTotal>
  <cac:InvoiceLine>
    <cbc:ID>1</cbc:ID>
    <cbc:InvoicedQuantity unitCode="EA">10</cbc:InvoicedQuantity>
    <cbc:LineExtensionAmount currencyID="NOK">12000.00</cbc:LineExtensionAmount>
    <cac:Price><cbc:PriceAmount currencyID="NOK">1200.00</cbc:PriceAmount></cac:Price>
  </cac:InvoiceLine>
</Invoice>`;

const TIEOUT_PRESETS: TieOutPreset[] = [
  {
    id: "iso_pacs008_usd_match",
    title: "ISO 20022 pacs.008 (250.00 USD <-> USDC)",
    format: "xml",
    profile: "iso20022_pacs008",
    payload: PACS008_USD_XML,
    usdc_log: {
      tx_hash:
        "0x4b18e7f98c1a2e8d2e1111111111111111111111111111111111111111110001",
      block_number: 19240100,
      contract: USDC_CONTRACT,
      topics: [TOPIC0_TRANSFER, TOPIC_FROM, TOPIC_TO],
      data: encodeUint256Hex(250_000_000n),
    },
    ledger_lines: [
      {
        account_code: "1015:BaseSepoliaUSDC",
        direction: "DEBIT",
        amount_cents: 25_000,
        currency: "USD",
      },
      {
        account_code: "1200:AccountsReceivable",
        direction: "CREDIT",
        amount_cents: 25_000,
        currency: "USD",
      },
    ],
  },
  {
    id: "swiss_qr_chf_match",
    title: "Swiss QR-bill SPC/0200 (1,000.00 CHF <-> 1,100.00 USDC)",
    format: "qr_bill",
    profile: "swiss_qr_bill",
    payload: SWISS_QR_CHF_PAYLOAD,
    fx_rate_micros: 1_100_000,
    usdc_log: {
      tx_hash:
        "0x9d3f22b4a7c88990222222222222222222222222222222222222222222220002",
      block_number: 19240115,
      contract: USDC_CONTRACT,
      topics: [TOPIC0_TRANSFER, TOPIC_FROM, TOPIC_TO],
      data: encodeUint256Hex(1_100_000_000n),
    },
    ledger_lines: [
      {
        account_code: "1015:BaseSepoliaUSDC",
        direction: "DEBIT",
        amount_cents: 110_000,
        currency: "USD",
      },
      {
        account_code: "1200:AccountsReceivable",
        direction: "CREDIT",
        amount_cents: 110_000,
        currency: "USD",
      },
    ],
  },
  {
    id: "ehf_nok_match",
    title: "Norwegian EHF 3.0 (15,000.00 NOK <-> 1,500.00 USDC)",
    format: "xml",
    profile: "ehf_3_0",
    payload: EHF_NOK_XML,
    fx_rate_micros: 100_000,
    usdc_log: {
      tx_hash:
        "0x77c109e33d8811aa333333333333333333333333333333333333333333330003",
      block_number: 19240128,
      contract: USDC_CONTRACT,
      topics: [TOPIC0_TRANSFER, TOPIC_FROM, TOPIC_TO],
      data: encodeUint256Hex(1_500_000_000n),
    },
    ledger_lines: [
      {
        account_code: "1015:BaseSepoliaUSDC",
        direction: "DEBIT",
        amount_cents: 150_000,
        currency: "USD",
      },
      {
        account_code: "1200:AccountsReceivable",
        direction: "CREDIT",
        amount_cents: 150_000,
        currency: "USD",
      },
    ],
  },
  {
    id: "iso_pacs008_mismatch",
    title: "Mismatch Demo (250.00 USD vs 249.00 USDC)",
    format: "xml",
    profile: "iso20022_pacs008",
    payload: PACS008_USD_XML,
    usdc_log: {
      tx_hash:
        "0x88f441c09b2277dd444444444444444444444444444444444444444444440004",
      block_number: 19240142,
      contract: USDC_CONTRACT,
      topics: [TOPIC0_TRANSFER, TOPIC_FROM, TOPIC_TO],
      data: encodeUint256Hex(249_000_000n),
    },
    ledger_lines: [
      {
        account_code: "1015:BaseSepoliaUSDC",
        direction: "DEBIT",
        amount_cents: 24_900,
        currency: "USD",
      },
      {
        account_code: "1200:AccountsReceivable",
        direction: "CREDIT",
        amount_cents: 24_900,
        currency: "USD",
      },
    ],
  },
];

export function CrossRailUsdcPanel() {
  const [stream, setStream] = useState<UsdcStreamResponse | null>(null);
  const [streamLoading, setStreamLoading] = useState(false);
  const [streamError, setStreamError] = useState<string | null>(null);

  const [selectedPresetId, setSelectedPresetId] = useState(TIEOUT_PRESETS[0].id);
  const [tieOutResult, setTieOutResult] = useState<ThreeWayTieOutResponse | null>(
    null
  );
  const [tieOutEngine, setTieOutEngine] = useState<string>("origin-api");
  const [tieOutLoading, setTieOutLoading] = useState(false);
  const [tieOutError, setTieOutError] = useState<string | null>(null);

  const selectedPreset =
    TIEOUT_PRESETS.find((p) => p.id === selectedPresetId) || TIEOUT_PRESETS[0];

  const loadUsdcStream = useCallback(async () => {
    setStreamLoading(true);
    setStreamError(null);
    try {
      const data = await fetchUsdcStream();
      setStream(data);
    } catch (err) {
      setStreamError(
        err instanceof ApiClientError
          ? `${err.code}: ${err.message}`
          : err instanceof Error
            ? err.message
            : "Unable to load Base-Sepolia USDC stream"
      );
    } finally {
      setStreamLoading(false);
    }
  }, []);

  useEffect(() => {
    void loadUsdcStream();
  }, [loadUsdcStream]);

  const runTieOut = async (preset: TieOutPreset) => {
    setTieOutLoading(true);
    setTieOutError(null);
    try {
      const wasmOutcome = await reconcileUsdcWasmIfPresent({
        format: preset.format,
        profile: preset.profile,
        payload: preset.payload,
        usdc_log: preset.usdc_log,
        fx_rate_micros: preset.fx_rate_micros,
        ledger_lines: preset.ledger_lines,
      });
      if (wasmOutcome) {
        setTieOutResult(wasmOutcome.result);
        setTieOutEngine("veriledger_core.wasm (in-browser)");
        return;
      }

      const apiRes = await reconcileUsdcTieOut({
        format: preset.format,
        profile: preset.profile,
        payload: preset.payload,
        usdc_log: preset.usdc_log,
        fx_rate_micros: preset.fx_rate_micros,
        ledger_lines: preset.ledger_lines,
      });
      setTieOutResult(apiRes);
      setTieOutEngine("origin REST (/api/v1/reconcile/usdc)");
    } catch (err) {
      setTieOutError(
        err instanceof ApiClientError
          ? `${err.code}: ${err.message}`
          : err instanceof Error
            ? err.message
            : "3-way tie-out failed"
      );
    } finally {
      setTieOutLoading(false);
    }
  };

  return (
    <div className="panel-stack" data-testid="panel-crossrail-usdc">
      <section
        className="sheet-panel"
        aria-labelledby="usdc-stream-heading"
        data-testid="panel-usdc-stream"
      >
        <div className="sheet-header">
          <div>
            <h2 id="usdc-stream-heading" className="sheet-heading">
              <ArrowLeftRight size={16} strokeWidth={2} aria-hidden="true" />
              <span>Base-Sepolia USDC Transfer Stream (Circle ERC-20)</span>
            </h2>
            <p className="sheet-subtitle">
              Finalized 150-block EVM logs from Circle Base-Sepolia USDC (
              <code className="mono">{USDC_CONTRACT}</code>) via{" "}
              <code className="mono">GET /api/v1/chain/usdc-stream</code>.
            </p>
          </div>
          <div className="action-group">
            {stream && (
              <span
                className={`badge ${
                  stream.reorg_detected ? "badge--fail" : "badge--pass"
                }`}
                data-testid="usdc-reorg-badge"
              >
                {stream.reorg_detected ? "REORG DETECTED" : "FINALIZED RING"}
              </span>
            )}
            <button
              type="button"
              className="btn btn-compact"
              onClick={() => void loadUsdcStream()}
              disabled={streamLoading}
              data-testid="btn-refresh-usdc-stream"
            >
              <RefreshCw size={13} strokeWidth={1.75} aria-hidden="true" />
              <span>{streamLoading ? "Polling..." : "Refresh Stream"}</span>
            </button>
          </div>
        </div>

        <div className="sheet-body sheet-body-stack">
          {streamError && (
            <div className="inline-alert inline-alert--warn" role="alert">
              <span>{streamError}</span>
            </div>
          )}

          {stream && (
            <div className="inspector-kv-row mono">
              <span>
                <strong>Network:</strong> {stream.network}
              </span>
              <span>
                <strong>Window:</strong> #{stream.window_blocks.from}..#
                {stream.window_blocks.to}
              </span>
              <span>
                <strong>RPC:</strong> {stream.rpc_used}
              </span>
            </div>
          )}

          <div className="table-scroll">
            <table className="data-table" data-testid="usdc-stream-table">
              <thead>
                <tr>
                  <th scope="col">Tx Hash</th>
                  <th scope="col">Block</th>
                  <th scope="col">From</th>
                  <th scope="col">To</th>
                  <th scope="col" className="num">
                    Amount (USDC)
                  </th>
                  <th scope="col">Status</th>
                </tr>
              </thead>
              <tbody>
                {!stream || stream.transfers.length === 0 ? (
                  <tr>
                    <td colSpan={6} className="text-secondary">
                      No Base-Sepolia transfers in the local origin stream yet
                      (edge 15-min Cron populates{" "}
                      <code className="mono">GlobalGateDO</code> SQLite on
                      Cloudflare Workers). Use the 3-way tie-out workbench below
                      to decode &amp; reconcile USDC Transfer logs.
                    </td>
                  </tr>
                ) : (
                  stream.transfers.map((tx) => (
                    <tr key={`${tx.tx_hash}-${tx.block_number}`}>
                      <td className="mono">
                        <a
                          href={
                            tx.basescan_url ||
                            `https://sepolia.basescan.org/tx/${tx.tx_hash}`
                          }
                          target="_blank"
                          rel="noopener noreferrer"
                          className="inline-link"
                        >
                          <span>{truncateHash(tx.tx_hash, 10, 8)}</span>
                          <ExternalLink
                            size={11}
                            strokeWidth={2}
                            aria-hidden="true"
                          />
                        </a>
                      </td>
                      <td className="mono">{tx.block_number}</td>
                      <td className="mono">{truncateHash(tx.from, 8, 6)}</td>
                      <td className="mono">{truncateHash(tx.to, 8, 6)}</td>
                      <td className="num mono">{tx.amount_usdc} USDC</td>
                      <td>
                        <span
                          className={`badge ${
                            tx.status === "REORG_DETECTED"
                              ? "badge--fail"
                              : "badge--pass"
                          }`}
                        >
                          {tx.status}
                        </span>
                      </td>
                    </tr>
                  ))
                )}
              </tbody>
            </table>
          </div>
        </div>
      </section>

      <section
        className="sheet-panel"
        aria-labelledby="threeway-tieout-heading"
        data-testid="panel-threeway-tieout"
      >
        <div className="sheet-header">
          <div>
            <h2 id="threeway-tieout-heading" className="sheet-heading">
              <span>
                ISO 20022 pacs.008 / Swiss QR-bill / EHF 3.0 &harr; USDC 3-Way
                Tie-Out
              </span>
            </h2>
            <p className="sheet-subtitle">
              Deterministic reconciliation across (1) regulatory document, (2)
              alloy-sol-types ERC-20 Transfer log, and (3) checked i64
              double-entry lines.
            </p>
          </div>
          {tieOutResult && (
            <span
              className={`badge ${
                tieOutResult.matched ? "badge--pass" : "badge--fail"
              }`}
              data-testid="tieout-status-badge"
            >
              {tieOutResult.matched ? "3-WAY MATCHED" : "MISMATCH DETECTED"}
            </span>
          )}
        </div>

        <div className="sheet-body sheet-body-stack--lg">
          <div>
            <span className="field-label">Cross-Rail Synthetic Scenarios</span>
            <div className="action-group--tight">
              {TIEOUT_PRESETS.map((p) => (
                <button
                  key={p.id}
                  type="button"
                  className={`btn btn-compact ${
                    selectedPresetId === p.id ? "btn-primary" : ""
                  }`}
                  aria-pressed={selectedPresetId === p.id}
                  onClick={() => {
                    setSelectedPresetId(p.id);
                    setTieOutResult(null);
                    setTieOutError(null);
                  }}
                  data-testid={`tieout-preset-${p.id}`}
                >
                  {p.title}
                </button>
              ))}
            </div>
          </div>

          <div className="workbench-equal">
            <div>
              <span className="field-label">
                Document Payload ({selectedPreset.profile})
              </span>
              <pre className="code-block">{selectedPreset.payload}</pre>
            </div>
            <div>
              <span className="field-label">
                EVM USDC Transfer Log (topic0 + ABI uint256)
              </span>
              <pre className="code-block">
                {JSON.stringify(
                  {
                    usdc_log: selectedPreset.usdc_log,
                    fx_rate_micros: selectedPreset.fx_rate_micros ?? null,
                    ledger_lines: selectedPreset.ledger_lines,
                  },
                  null,
                  2
                )}
              </pre>
            </div>
          </div>

          <div className="action-group">
            <button
              type="button"
              className="btn btn-primary"
              disabled={tieOutLoading}
              onClick={() => void runTieOut(selectedPreset)}
              data-testid="btn-run-tieout"
            >
              <ArrowLeftRight size={14} strokeWidth={1.75} aria-hidden="true" />
              <span>
                {tieOutLoading
                  ? "Reconciling..."
                  : "Run 3-Way Tie-Out Verification"}
              </span>
            </button>
            <span className="badge">{tieOutEngine}</span>
          </div>

          {tieOutError && (
            <div className="inline-alert inline-alert--error" role="alert">
              <span>{tieOutError}</span>
            </div>
          )}

          {tieOutResult && (
            <div
              className="sheet-body-stack"
              data-testid="tieout-result-summary"
            >
              <div
                className={`inline-alert ${
                  tieOutResult.matched ? "inline-alert--ok" : "inline-alert--error"
                }`}
              >
                <div className="alert-heading">
                  {tieOutResult.matched ? (
                    <CheckCircle2 size={16} strokeWidth={2} aria-hidden="true" />
                  ) : (
                    <AlertTriangle size={16} strokeWidth={2} aria-hidden="true" />
                  )}
                  <div>
                    <strong>
                      {tieOutResult.matched
                        ? `3-Way Tie-Out Verified (${tieOutResult.document_profile})`
                        : `3-Way Tie-Out Failed (${tieOutResult.document_profile})`}
                    </strong>
                    <div className="mono alert-inline-meta">
                      Doc: {tieOutResult.document_id} (
                      {formatMinorUnits(
                        tieOutResult.document_total_cents,
                        tieOutResult.document_currency
                      )}
                      ) · Expected USD:{" "}
                      {formatMinorUnits(tieOutResult.expected_usd_cents, "USD")}{" "}
                      · USDC:{" "}
                      {tieOutResult.usdc_transfer
                        ? `${tieOutResult.usdc_transfer.amount_usdc} USDC`
                        : "--"}{" "}
                      · Tie-Out Hash: {truncateHash(tieOutResult.tie_out_hash, 12, 8)}
                    </div>
                  </div>
                </div>
              </div>

              {tieOutResult.diagnostics.length > 0 && (
                <div className="table-scroll">
                  <table className="data-table">
                    <thead>
                      <tr>
                        <th scope="col">Rule ID</th>
                        <th scope="col">Severity</th>
                        <th scope="col">Field</th>
                        <th scope="col">Message</th>
                      </tr>
                    </thead>
                    <tbody>
                      {tieOutResult.diagnostics.map((d, idx) => (
                        <tr key={`${d.rule_id}-${idx}`}>
                          <td className="mono">{d.rule_id}</td>
                          <td>
                            <span className="badge badge--fail">
                              {d.severity}
                            </span>
                          </td>
                          <td className="mono">{d.field_path}</td>
                          <td>{d.message}</td>
                        </tr>
                      ))}
                    </tbody>
                  </table>
                </div>
              )}
            </div>
          )}
        </div>
      </section>
    </div>
  );
}
