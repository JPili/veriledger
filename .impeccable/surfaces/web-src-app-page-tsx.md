---
version: 1
slug: "web-src-app-page-tsx"
primary_target: "web/src/app/page.tsx"
related_targets: []
---

# Surface Brief: VeriLedger Explorer (`web/src/app/page.tsx`)

- **Scope & Mode:** `Operate` — single-page zero-login Merkle audit ledger, double-entry replay, Peppol/EU ViDA/JP-PINT validator, and W3C Trace Waterfall workbench.
- **Audience & Job:** Backend/systems engineers, compliance architects, and `actguard` maintainers evaluating cryptographic chain integrity, `i64` integer-cent double-entry invariants, e-invoice diagnostics, and trace propagation in under two minutes without login or PII.
- **Constraints:** Static Next.js export (`output: 'export'`), same-origin API calls (`NEXT_PUBLIC_API_BASE` default `""`), WCAG 2.1 Level AA contrast (`>= 4.5:1` text, `>= 3:1` UI), zero horizontal overflow at `1440px` and `390px`, graceful `202 warming_up` handling, strictly synthetic zero-PII fixtures, and zero portfolio/resume/freelance framing.

## Direction contract

THESIS: VeriLedger is a live verification workbench that proves double-entry zero-sum conservation and SHA-256 Merkle chain linkage immediately on entry, refusing decorative metric-card walls and dark hacker-terminal cliches.

OWN-WORLD: Calibrated Daylight Metrology Desk — chalk-alabaster ground (`#F8FAFC`), crisp slate-white panels (`#FFFFFF`), deep marine operational header bar (`#0B192C`), calibration cobalt (`#1D4ED8`) for active controls, emerald pine (`#047857`) for verified proofs, amber (`#B45309`) for `202 warming_up`, and vermilion-crimson (`#B91C1C`) for 1-bit tamper pinpoint breaks and validation failures. Paired with `Public Sans` for UI clarity and `JetBrains Mono` strictly for hashes, amounts, sequences, payloads, and spans.

STORY: On load, an engineer inspects `/api/snapshot` readiness (or watches a non-blocking `202 warming_up` countdown resolve), verifies Genesis-to-Head SHA-256 linkage along a vertical Merkle chain rail, triggers a 1-bit tamper to see the exact `corrupted_seq` hash mismatch pinpointed and restored, replays deterministic point-in-time balances by `seq` or `kafka_offset`, validates and commits synthetic UBL 2.1 Peppol/EU ViDA/JP-PINT invoices, and inspects live redacted W3C trace waterfalls.

FIRST VIEWPORT: A persistent marine operational header bar anchors system readiness, chain integrity badge, head sequence/hash, and primary actions (`Verify Genesis-to-Head`, `Simulate 1-Bit Tamper` / `Restore Clean State`), directly above the tabbed workbench (`Ledger & Tamper`, `Point-in-Time Replay`, `Invoice Validator`, `Trace Waterfall`) with the live Merkle Hash-Chain Explorer and inline Append Entry panel immediately actionable in the primary viewport.

FORM: Calibrated Daylight Metrology & Customs Inspection Desk (position 7 of 7; `seed:2363fdec616a015a`), raised with Challenger 1's continuous off-center Merkle chain rail (`operate-c-emission-line-rail`), Challenger 2's persistent junction status strip (`wayfinding-cartography-signage-terminal-yellow-wayfinding`), and Challenger 3's coordinate-aligned tabular precision (`notation-diagram-systems-star-atlas`).

FINISH: unreviewed and undocumented is unfinished; this build ends with the finish review, the verdict, DESIGN.md, and every shipping raster carrying its provenance
