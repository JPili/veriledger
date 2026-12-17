# Design System: VeriLedger Explorer

## Overview

VeriLedger Explorer uses a daylight telemetry reduction-sheet visual system shared across the distributed suite (`ActGuard Console`, `VeriLedger Explorer`, and `Chaos & Trace Bench`): cool-platinum paper ground, 1px architectural hairlines, tabular monospace timestamps and hashes, and semantic state inks reserved strictly for cryptographic, double-entry, and compliance verdicts.

Rather than decorative dark-mode glow, hero KPI cards, or floating nested containers, the interface prioritizes fast visual scanning and fail-closed clarity. Evaluators inspect live `/api/snapshot` state immediately, observe non-blocking `202 warming_up` progress when waking sleeping compute, walk the vertical SHA-256 Merkle hash-chain rail, trigger and pinpoint 1-bit tampering at exact `corrupted_seq`, replay deterministic integer-cent balances by sequence or Kafka offset, validate synthetic Peppol BIS 3.0 / EU ViDA / JP-PINT invoices, and audit nanosecond-aligned redacted W3C trace waterfalls in one view.

**Key Characteristics:**
- High-legibility daylight engineering ground paired with a single dark obsidian control rail for suite navigation, global readiness, integrity status, and verification triggers.
- Architectural 1px hairline divisions separating flush invariant cells, Merkle hash-chain rows, diagnostic tables, and span timelines with zero nested cards.
- Self-hosted Inter and JetBrains Mono faces ensuring zero external network requests under strict `connect-src 'self'` CSP.
- Semantic state inks strictly scoped to boundary verdicts (`CHAIN INTACT` / `PASS`, `202 WARMING UP` / `OUTBOX PENDING` quarantine, `TAMPER DETECTED` / `FAIL`).

## Color Tokens

All UI components reference CSS custom properties defined in `web/src/app/globals.css` (`:root`) with zero hardcoded hex values outside `:root`.

| Role | Token | Hex / Value | Usage |
| :--- | :--- | :--- | :--- |
| Primary action | `--color-primary` / `--color-primary-hover` | `#1D4ED8` / `#1E40AF` | Primary buttons, selected chain underline, span bars, focus rings |
| Primary wash | `--color-primary-tint` / `--color-primary-border` | `#EFF6FF` / `#BFDBFE` | Selected row wash and active focus surface |
| Light canvas | `--color-ground` / `--color-surface` / `--color-instrument` | `#F4F5F7` / `#FFFFFF` / `#ECEFF3` | Page ground, sheet surface, sheet header band |
| Hairlines | `--color-hairline` / `--color-hairline-strong` | `#D5DBE3` / `#B8C2CF` | 1px panel, matrix, input, and row dividers |
| Light ink | `--color-ink-primary` / `--color-ink-secondary` / `--color-ink-muted` | `#0F172A` / `#475569` / `#526071` | Headings, body copy, column metadata |
| Obsidian rail | `--color-obsidian` / `--color-obsidian-elevated` / `--color-obsidian-hover` | `#11161D` / `#1A222D` / `#243040` | Top global control bar and suite console strip only |
| Obsidian borders & ink | `--color-obsidian-border` / `--color-obsidian-border-hover` / `--color-ink-on-obsidian` / `--color-ink-obsidian-secondary` | `#2A3544` / `#3D4E63` / `#F1F5F9` / `#94A3B8` | Header controls, chips, focus `#60A5FA` |
| Verified | `--color-verified-ink` / `--color-verified-bg` / `--color-verified-border` | `#15803D` / `#DCFCE7` / `#86EFAC` | `VERIFIED`, `COMPLIANT`, `ZERO-SUM`, `PASS` |
| Quarantine | `--color-quarantine-ink` / `--color-quarantine-ring` / `--color-quarantine-bg` / `--color-quarantine-border` | `#92400E` / `#B45309` / `#FFFBEB` / `#F59E0B` | `202 WARMING UP`, `OUTBOX PENDING`, `[REDACTED]` |
| Fail-closed | `--color-rejected-ink` / `--color-rejected-bg` / `--color-rejected-border` | `#B91C1C` / `#FEE2E2` / `#FCA5A5` | `TAMPER DETECTED`, `NON-COMPLIANT`, error spans |
| In-flight | `--color-inflight-ink` / `--color-inflight-bg` / `--color-inflight-border` | `#0369A1` / `#E0F2FE` / `#7DD3FC` | `DEBIT` line tags and active operational markers |

### Palette Rules
- **Verdict-Only Chroma:** Semantic green, amber, and crimson inks appear exclusively on state badges, `202` warm-up strips, tampered `corrupted_seq` rows, inline error/success alerts, and error trace spans.
- **Obsidian Isolation:** Dark surface tokens belong solely to the top `.obsidian-bar` (including the suite console navigation strip) so evaluators clearly separate global context from telemetry data sheets.

## Typography

- **Display / Body Font:** Self-hosted `Inter` (`@fontsource/inter`, weights 400, 500, 600, 700).
- **Label / Telemetry Mono Font:** Self-hosted `JetBrains Mono` (`@fontsource/jetbrains-mono`, weights 400, 500, 600).

| Style | Size | Weight | Line Height | Notes |
| :--- | :--- | :--- | :--- | :--- |
| Headline | `1rem` | `600` | `1.4` | `-0.015em` tracking; brand title and `.sheet-heading` |
| Body | `0.875rem` | `400` | `1.5` | Descriptions, inline alerts, table cells |
| Label | `0.75rem` | `600` | `1.4` | Column headers, form labels, control captions |
| Telemetry Mono | `0.75rem` | `500` | `1.45` | `tabular-nums`; SHA-256 hashes, `seq`, `i64` cents, `BigInt` ns |

- **Zero-Kicker Rule:** Headings stand on their own without uppercase eyebrow labels or numbered section tags above them.
- **Tabular Numerals Rule:** Every timestamp, duration, integer-cent amount, `seq`, `kafka_offset`, and `seq_id` renders with `font-variant-numeric: tabular-nums`.

## Layout

The workbench renders inside a centered `1440px` max-width workspace (`20px` desktop padding, `12px` mobile padding) organized as a vertical stack of full-width architectural sheet panels separated by `20px` vertical gaps:

1. **Obsidian Control Bar & Suite Console Strip:** Sticky `100%` header (`position: static` below `768px`) hosting the cross-console suite strip (`ActGuard Console`, `VeriLedger Explorer`, `Chaos & Trace Bench`) above brand identity, `/api/snapshot` readiness chip, chain integrity chip, head pointer chip, `Verify Genesis-to-Head`, `Simulate 1-Bit Tamper` / `Restore Clean State`, and `Refresh`.
2. **Cryptographic & Accounting Invariant Matrix:** 6-column flush boundary invariant row (`DOUBLE_ENTRY`, `CHECKED_I64`, `MERKLE_SHA256`, `TAMPER_PINPOINT`, `OUTBOX_REHYDRATE`, `PEPPOL_PINT`; `3x2` below `1120px`, `2x3` below `768px`) directly below any conditional `role="status"` `202` warm-up progress strip.
3. **Tabbed Workbench (`Ledger & Tamper`, `Point-in-Time Replay`, `Invoice Validator`, `Trace Waterfall`):** Single WAI-ARIA `tablist` with arrow-key cycling:
   - **Merkle Hash-Chain Explorer & Inspector:** `1.35fr / 1fr` split (`1fr` stacked below `1120px`) pairing the vertical Merkle Hash-Chain Rail, inline Append Double-Entry drawer, and Account Balances table with the Canonical JSON Entry Inspector.
   - **Point-in-Time Sequence / Kafka Offset Replayer:** Inclusive range controls folding checked `i64` balances with zero-sum conservation verification.
   - **Peppol BIS 3.0 / EU ViDA / JP-PINT Sandbox:** `1fr / 1fr` split (`1fr` stacked below `1120px`) pairing the 6 synthetic fixtures + XML/JSON editor with structured rule diagnostics and proposed double-entry lines.
   - **W3C Trace Waterfall & Redacted Span Inspector:** `1.45fr / 1fr` split timeline (`1fr` stacked below `1120px`) with keyboard listbox navigation, `BigInt` nanosecond alignment, and redacted attribute inspector.

## Elevation, Shapes & Controls

- **Flat-By-Default:** Sheet panels (`6px` radius, `overflow: hidden`, `1px` `#D5DBE3` border) and table cells carry zero ambient drop shadows at rest.
- **Shadow Vocabulary:** Only two functional shadows are permitted:
  - **Quarantine Ring** (`0 0 0 2px #B45309`) on `202 WARMING UP`, `OUTBOX PENDING`, and `WARNING` badges.
  - **Pressed Trigger Underline** (`inset 0 -2px 0 0 #1D4ED8`) on actively selected Merkle chain rows.
- **Controls & Touch Targets:** `4px` radius (`--radius-sm`), `36px` height on desktop and `40px` minimum height on viewports `<= 768px`.
- **Inline Alerts:** Always framed with a full 4-sided `1px` border (never one-sided `border-left` accent bars).
- **Icons & Motion:** `lucide-react` icons only (zero emojis or decorative glyphs), with instant transitions under `@media (prefers-reduced-motion: reduce)`.
