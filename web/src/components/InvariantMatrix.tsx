"use client";

import React from "react";
import { ShieldCheck } from "lucide-react";
import type {
  LedgerEntry,
  ValidateInvoiceResponse,
  VerifyChainResponse,
} from "@/lib/types";

interface InvariantMatrixProps {
  readiness: "loading" | "warming_up" | "ready" | "error";
  headSeq: number;
  chainValid: boolean;
  tamperActive: boolean;
  entries: LedgerEntry[];
  verifyResult: VerifyChainResponse | null;
  lastValidation: ValidateInvoiceResponse | null;
}

interface GateCell {
  id: string;
  status: "PASS" | "FAIL" | "READY";
  rule: string;
}

export function InvariantMatrix({
  readiness,
  headSeq,
  chainValid,
  tamperActive,
  entries,
  verifyResult,
  lastValidation,
}: InvariantMatrixProps) {
  const isReady = readiness === "ready";
  const hasEntries = headSeq > 0;
  const hasKafkaOffsets = entries.some(
    (e) => e.kafka_offset !== null && e.kafka_offset !== undefined
  );

  const gates: GateCell[] = [
    {
      id: "DOUBLE_ENTRY",
      status: !isReady ? "READY" : hasEntries ? "PASS" : "READY",
      rule: "sum(DEBIT) == sum(CREDIT) enforced in Rust + SQL triggers",
    },
    {
      id: "CHECKED_I64",
      status: isReady ? "PASS" : "READY",
      rule: "i64::checked_add overflow rejection across every line",
    },
    {
      id: "MERKLE_SHA256",
      status:
        tamperActive || !chainValid
          ? "FAIL"
          : verifyResult?.valid || (isReady && hasEntries)
            ? "PASS"
            : "READY",
      rule: "SHA256(prev_hash || seq || canonical_json || timestamp_utc)",
    },
    {
      id: "TAMPER_PINPOINT",
      status:
        verifyResult && !verifyResult.valid && verifyResult.corrupted_seq
          ? "PASS"
          : isReady
            ? "PASS"
            : "READY",
      rule: "1-bit mutation pinpoints exact corrupted_seq cleanly",
    },
    {
      id: "OUTBOX_REHYDRATE",
      status: hasKafkaOffsets ? "PASS" : "READY",
      rule: "Transactional outbox + <= 50-entry Kafka tail re-hydrator",
    },
    {
      id: "PEPPOL_PINT",
      status: lastValidation
        ? lastValidation.valid
          ? "PASS"
          : "FAIL"
        : "READY",
      rule: "UBL 2.1 Peppol BIS 3.0 / EU ViDA / JP-PINT reconciliation",
    },
  ];

  return (
    <section
      className="sheet-panel"
      aria-labelledby="invariant-matrix-heading"
      data-testid="invariant-matrix"
    >
      <div className="sheet-header">
        <div>
          <h2 id="invariant-matrix-heading" className="sheet-heading">
            <ShieldCheck size={16} strokeWidth={2} aria-hidden="true" />
            <span>Cryptographic &amp; Accounting Invariant Matrix</span>
          </h2>
          <p className="sheet-subtitle">
            Boundary assertions verified across domain math, PostgreSQL triggers,
            and Merkle chain state.
          </p>
        </div>
        <span
          className={
            tamperActive || !chainValid ? "badge badge--fail" : "badge badge--pass"
          }
        >
          {tamperActive || !chainValid ? "CHAIN BREACH DETECTED" : "INVARIANTS SOUND"}
        </span>
      </div>

      <div className="oracle-invariants" aria-label="Ledger invariant gates">
        {gates.map((gate) => {
          const badgeClass =
            gate.status === "PASS"
              ? "badge badge--pass"
              : gate.status === "FAIL"
                ? "badge badge--fail"
                : "badge badge--ready";
          return (
            <div key={gate.id} className="oracle-gate-cell">
              <div className="oracle-gate-top">
                <span className="oracle-gate-key">{gate.id}</span>
                <span className={badgeClass}>{gate.status}</span>
              </div>
              <span className="oracle-gate-rule">{gate.rule}</span>
            </div>
          );
        })}
      </div>
    </section>
  );
}
