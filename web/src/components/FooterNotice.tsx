"use client";

import React from "react";

export function FooterNotice() {
  return (
    <footer
      style={{
        maxWidth: "1440px",
        width: "100%",
        margin: "0 auto",
        padding: "0 20px 28px",
        fontSize: "var(--text-xs)",
        color: "var(--color-ink-secondary)",
        display: "flex",
        flexWrap: "wrap",
        justifyContent: "space-between",
        gap: "8px",
      }}
    >
      <span>
        VeriLedger · Apache-2.0 Open Source Cryptographic Audit Ledger &amp; E-Invoice Sandbox
      </span>
      <span className="mono">
        Strictly synthetic zero-PII fixtures · Non-goals: not a bank core, no live payment processing, single-region sandbox
      </span>
    </footer>
  );
}
