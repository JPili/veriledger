---
name: VeriLedger Explorer
description: Flight-test telemetry reduction sheet for tamper-evident SHA-256 Merkle audit ledger verification, checked i64 double-entry replay, Peppol/EU ViDA/JP-PINT validation, and redacted W3C trace inspection.
colors:
  primary: "#1D4ED8"
  primary-hover: "#1E40AF"
  primary-tint: "#EFF6FF"
  primary-border: "#BFDBFE"
  ground: "#F4F5F7"
  surface: "#FFFFFF"
  instrument: "#ECEFF3"
  surface-hover: "#F8FAFC"
  obsidian: "#11161D"
  obsidian-elevated: "#1A222D"
  obsidian-hover: "#243040"
  obsidian-border: "#2A3544"
  obsidian-border-hover: "#3D4E63"
  hairline: "#D5DBE3"
  hairline-strong: "#B8C2CF"
  ink-primary: "#0F172A"
  ink-secondary: "#475569"
  ink-muted: "#526071"
  ink-on-obsidian: "#F1F5F9"
  ink-obsidian-secondary: "#94A3B8"
  focus-on-dark: "#60A5FA"
  verified-ink: "#15803D"
  verified-bg: "#DCFCE7"
  verified-border: "#86EFAC"
  quarantine-ink: "#92400E"
  quarantine-ring: "#B45309"
  quarantine-bg: "#FFFBEB"
  quarantine-border: "#F59E0B"
  rejected-ink: "#B91C1C"
  rejected-bg: "#FEE2E2"
  rejected-border: "#FCA5A5"
  inflight-ink: "#0369A1"
  inflight-bg: "#E0F2FE"
  inflight-border: "#7DD3FC"
  obsidian-ok: "#4ADE80"
  obsidian-warn: "#FBBF24"
  obsidian-err: "#F87171"
typography:
  headline:
    fontFamily: "Inter, -apple-system, BlinkMacSystemFont, Segoe UI, sans-serif"
    fontSize: "1rem"
    fontWeight: 600
    lineHeight: 1.4
    letterSpacing: "-0.015em"
  body:
    fontFamily: "Inter, -apple-system, BlinkMacSystemFont, Segoe UI, sans-serif"
    fontSize: "0.875rem"
    fontWeight: 400
    lineHeight: 1.5
    letterSpacing: "0em"
  label:
    fontFamily: "Inter, -apple-system, BlinkMacSystemFont, Segoe UI, sans-serif"
    fontSize: "0.75rem"
    fontWeight: 600
    lineHeight: 1.4
    letterSpacing: "0em"
  mono:
    fontFamily: "JetBrains Mono, ui-monospace, SFMono-Regular, Menlo, monospace"
    fontSize: "0.75rem"
    fontWeight: 500
    lineHeight: 1.45
    letterSpacing: "0em"
rounded:
  sm: "4px"
  md: "6px"
spacing:
  xs: "4px"
  sm: "8px"
  md: "12px"
  lg: "16px"
  xl: "24px"
components:
  button-primary:
    backgroundColor: "{colors.primary}"
    textColor: "{colors.surface}"
    typography: "{typography.body}"
    rounded: "{rounded.sm}"
    padding: "0 12px"
    height: "36px"
  button-primary-hover:
    backgroundColor: "{colors.primary-hover}"
  button-secondary:
    backgroundColor: "{colors.surface}"
    textColor: "{colors.ink-primary}"
    typography: "{typography.body}"
    rounded: "{rounded.sm}"
    padding: "0 12px"
    height: "36px"
  button-obsidian:
    backgroundColor: "{colors.obsidian-elevated}"
    textColor: "{colors.ink-on-obsidian}"
    typography: "{typography.label}"
    rounded: "{rounded.sm}"
    padding: "0 12px"
    height: "36px"
  sheet-panel:
    backgroundColor: "{colors.surface}"
    textColor: "{colors.ink-primary}"
    rounded: "{rounded.md}"
    padding: "16px"
  badge-quarantine:
    backgroundColor: "{colors.quarantine-bg}"
    textColor: "{colors.quarantine-ink}"
    typography: "{typography.mono}"
    rounded: "{rounded.sm}"
    padding: "2px 7px"
---

# Design System: VeriLedger Explorer

## Overview

**Creative North Star: "The Flight-Test Telemetry Reduction Sheet"**

VeriLedger Explorer shares its calibrated daylight telemetry reduction-sheet visual system with sibling service `ActGuard`: cool-platinum paper ground, crisp architectural hairlines, tabular monospace timestamps and hashes, and unmistakable semantic state inks reserved strictly for cryptographic, double-entry, and compliance verdicts.

Rather than decorative dark-mode glow, hero KPI cards, or floating nested containers, the interface prioritizes fast visual scanning and fail-closed clarity. Evaluators inspect live `/api/snapshot` state immediately, handle `202 warming_up` cold starts via an explicit progress strip, walk the vertical SHA-256 Merkle hash-chain rail, trigger and pinpoint 1-bit tampering at exact `corrupted_seq`, replay deterministic integer-cent balances by sequence or Kafka offset, validate synthetic Peppol BIS 3.0 / EU ViDA / JP-PINT invoices, and audit nanosecond-aligned redacted W3C trace waterfalls without leaving the sheet.

**Key Characteristics:**
- High-legibility daylight engineering ground paired with a single dark obsidian control rail for global readiness, integrity status, and verification controls.
- Architectural 1px hairline divisions separating flush invariant cells, Merkle hash-chain rows, diagnostic tables, and span timelines with zero nested cards.
- Self-hosted Inter and JetBrains Mono faces ensuring zero external network requests under strict `connect-src 'self'` CSP.
- Semantic state inks strictly scoped to boundary verdicts (`CHAIN INTACT` / `PASS`, `202 WARMING UP` / `OUTBOX PENDING` quarantine, `TAMPER DETECTED` / `FAIL`).

## Colors

The palette anchors functional clarity on neutral cool platinum and deep ink, reserving steel cobalt for interactive focus/primary action and chromatic state inks exclusively for verification verdicts.

### Primary
- **Steel Cobalt** (`primary`): Primary action buttons, active workbench controls, selected Merkle chain underline highlights, W3C span bars, and keyboard focus rings on light surfaces.
- **Deep Cobalt** (`primary-hover`): Hover and active state for primary actions.
- **Cobalt Wash** (`primary-tint`): Subtle hover and selected-row wash on interactive chain rows and trace waterfall rows.

### Neutral
- **Cool Platinum** (`ground`): Page canvas background separating sheet panels without heavy drop shadows.
- **Calibration Paper** (`surface`): Work surface for ledger tables, invariant matrix panels, invoice sandboxes, and trace timelines.
- **Instrument Gray** (`instrument`): Sheet panel headers, secondary table headers, neutral line badges, and waterfall bar tracks.
- **Obsidian Rail** (`obsidian`): Sticky top control bar (`#11161D`) anchoring brand identity, passive snapshot readiness, integrity status chip, head pointer, verification/tamper triggers, and refresh.
- **Architectural Hairline** (`hairline`): Universal 1px border framing panels, matrix columns, and table rows.
- **Slate Ink** (`ink-primary` / `ink-secondary`): High-contrast primary copy and secondary metadata labels.

### Semantic State Inks
- **Verified Green** (`verified-ink` / `verified-bg`): `VERIFIED`, `COMPLIANT`, `ZERO-SUM`, `INVARIANTS SOUND`, and `PASS` boundary assertions.
- **Quarantine Amber** (`quarantine-ink` / `quarantine-ring` / `quarantine-bg`): `202 WARMING UP` progress strips and badges, `OUTBOX PENDING` rows, `WARNING` compliance findings, and `[REDACTED]` attribute notices, reinforced with a 2px ring on quarantine badges.
- **Fail-Closed Crimson** (`rejected-ink` / `rejected-bg`): `TAMPER DETECTED`, `CHAIN BREACH DETECTED`, `NON-COMPLIANT`, `409`/`422`/`429` inline error alerts, and error W3C spans.
- **In-Flight Cerulean** (`inflight-ink` / `inflight-bg`): `DEBIT` line tags and active in-flight operational markers.

### Named Rules
**The Verdict-Only Chroma Rule.** Semantic green, amber, and crimson inks appear exclusively on state badges, `202` warm-up strips, tampered `corrupted_seq` rows, inline error/success alerts, and error trace spans, never as decorative card borders or background illustrations.

**The Obsidian Isolation Rule.** Dark surface tokens (`obsidian`, `obsidian-elevated`, `obsidian-border`) belong solely to the top global control bar so evaluators immediately distinguish global sandbox context from telemetry data sheets.

## Typography

**Display / Body Font:** Self-hosted `Inter` (`@fontsource/inter`, weights 400, 500, 600, 700)
**Label / Telemetry Mono Font:** Self-hosted `JetBrains Mono` (`@fontsource/jetbrains-mono`, weights 400, 500, 600)

**Character:** Tight, unembellished geometric sans for structural headings and controls paired with tabular monospace for SHA-256 hashes, integer-cent amounts, `seq` numbers, Kafka offsets, XML/JSON payloads, and 64-bit nanosecond timestamps.

### Hierarchy
- **Headline** (weight 600, 1rem, line-height 1.4, -0.015em tracking): Top bar brand title and panel/section titles inside `.sheet-header`.
- **Body** (weight 400, 0.875rem, line-height 1.5): Explanatory descriptions, alert messages, and table content.
- **Label** (weight 600, 0.75rem, line-height 1.4): Table column headers, form field labels, and control captions.
- **Telemetry Mono** (weight 500, 0.75rem, line-height 1.45, `tabular-nums`): SHA-256 hashes, `trace_id`, `start_time_ns`, `duration_ns`, minor-unit integer totals, and diagnostic rule IDs.

### Named Rules
**The Zero-Kicker Rule.** Headings stand on their own without uppercase eyebrow labels or numbered section tags above them.

**The Tabular Numerals Rule.** Every timestamp, duration, integer-cent amount, `seq`, `kafka_offset`, and `seq_id` renders with `font-variant-numeric: tabular-nums` so columns align vertically during live state updates.

## Layout

The workbench renders inside a centered `1440px` max-width workspace (`20px` desktop padding, `12px` mobile padding) organized as a vertical stack of full-width architectural sheet panels separated by `20px` vertical gaps:

1. **Obsidian Control Bar**: Sticky `100%` header (`position: static` below `768px` so mobile scrolling remains unobstructed) wrapping brand identity, `/api/snapshot` readiness chip, chain integrity chip, head pointer chip, `Verify Genesis-to-Head`, `Simulate 1-Bit Tamper` / `Restore Clean State`, and `Refresh`.
2. **Cryptographic & Accounting Invariant Matrix**: 6-column flush boundary invariant row (`DOUBLE_ENTRY`, `CHECKED_I64`, `MERKLE_SHA256`, `TAMPER_PINPOINT`, `OUTBOX_REHYDRATE`, `PEPPOL_PINT`; `3x2` below `1120px`, `2x3` below `768px`) directly below any conditional `role="status"` `202` warm-up progress strip.
3. **Tabbed Workbench (`Ledger & Tamper`, `Point-in-Time Replay`, `Invoice Validator`, `Trace Waterfall`)**: Single WAI-ARIA `tablist` with arrow-key support switching between:
   - **Merkle Hash-Chain Explorer & Inspector**: `1.35fr / 1fr` split (`1fr` stacked below `1120px`) pairing the continuous vertical Merkle Hash-Chain Rail, inline Append Double-Entry drawer, and Account Balances table with the Canonical JSON Entry Inspector.
   - **Point-in-Time Sequence / Kafka Offset Replayer**: Inclusive range controls folding checked `i64` balances with zero-sum conservation verification.
   - **Peppol BIS 3.0 / EU ViDA / JP-PINT Sandbox**: `1fr / 1fr` split (`1fr` stacked below `1120px`) pairing the 6 zero-PII synthetic fixtures + XML/JSON editor with structured rule diagnostics and proposed double-entry lines.
   - **W3C Trace Waterfall & Redacted Span Inspector**: `1.45fr / 1fr` split timeline (`1fr` stacked below `1120px`) with `BigInt` nanosecond alignment and redacted attribute inspector.

## Elevation & Depth

Surfaces are flat by default and rely on background contrast (`#FFFFFF` over `#F4F5F7`) and `1px` `#D5DBE3` hairlines rather than drop shadows.

### Shadow Vocabulary
- **Quarantine Ring** (`box-shadow: 0 0 0 2px #B45309`): Applied exclusively to `202 WARMING UP`, `OUTBOX PENDING`, and `WARNING` quarantine badges so active triage states cannot be missed.
- **Pressed Trigger Underline** (`box-shadow: inset 0 -2px 0 0 #1D4ED8`): Applied inside flush Merkle hash-chain rows while actively selected for inspection.

### Named Rules
**The Flat-By-Default Rule.** Sheet panels and table cells carry zero ambient blur shadows at rest; separation comes strictly from 1px architectural hairlines.

## Shapes

Corners stay restrained and orthogonal: `4px` (`--radius-sm`) for buttons, badges, inputs, and status chips; `6px` (`--radius-md`) for outer sheet panels; and `0px` for internal flush matrix cells, chain rows, waterfall rows, and table rows so dividers meet panel edges cleanly.

## Components

### Buttons
- **Shape:** Subtle architectural corner (`4px` radius).
- **Primary:** Steel cobalt background (`#1D4ED8`), pure white ink (`#FFFFFF`), `36px` height (`40px` on `<= 768px`), `0 12px` horizontal padding (`0 9px` compact).
- **Hover / Focus:** Transitions over `150ms ease` to Deep Cobalt (`#1E40AF`) with a `2px` `#1D4ED8` focus ring (`outline-offset: 2px`).
- **Secondary / Danger / Verified / Obsidian:** Paper background with `1px` `#B8C2CF` border on light surfaces; semantic border/ink outlines for danger and verified recovery actions; `#1A222D` background with `1px` `#2A3544` border and `#60A5FA` focus ring on the obsidian bar.

### Chips & State Badges
- **Style:** Monospace `0.75rem` weight `600`, `2px 7px` padding, `4px` radius, full `1px` semantic border.
- **Quarantine Variant:** `#FFFBEB` background, `#92400E` ink, `#B45309` 2px outer ring plus leading triangle icon.

### Sheet Panels
- **Corner Style:** `6px` outer radius with `1px` `#D5DBE3` full perimeter border.
- **Header:** `#ECEFF3` instrument band separated by a `1px` bottom hairline.
- **Internal Padding:** `16px` on body panels, `0px` when hosting flush tables, chain rails, or matrix cells.

### Inputs & Selectors
- **Style:** `36px` height (`40px` on `<= 768px`), `1px` `#B8C2CF` border, `4px` radius, monospace `0.75rem` text, `#1D4ED8` caret color.
- **Focus:** `2px` `#1D4ED8` outline with `2px` offset.

### Navigation (Workbench Tabs)
- **Workbench Tabs:** WAI-ARIA `tablist` with arrow-key cycling (`Ledger & Tamper`, `Point-in-Time Replay`, `Invoice Validator`, `Trace Waterfall`), raising the active tab onto `#FFFFFF` with a `1px` `#D5DBE3` border.

### Signature Component: Merkle Hash-Chain Rail & Invariant Matrix
- **Behavior:** Combines a 6-cell boundary invariant strip (`DOUBLE_ENTRY`, `CHECKED_I64`, `MERKLE_SHA256`, `TAMPER_PINPOINT`, `OUTBOX_REHYDRATE`, `PEPPOL_PINT`) above the continuous vertical SHA-256 hash-chain spine (`prev_hash -> entry_hash`), pinpointing the exact `corrupted_seq` break node and expected-vs-actual bit-diff whenever a 1-bit tamper is active.

## Do's and Don'ts

### Do:
- **Do** self-host `Inter` and `JetBrains Mono` via `@fontsource` so the static export emits zero external font requests under `connect-src 'self'`.
- **Do** parse and format `start_time_ns` and `duration_ns` exclusively with `BigInt` so 64-bit nanosecond epoch timestamps retain full precision.
- **Do** format every financial amount from exact integer minor units (`i64`) without floating-point arithmetic.
- **Do** keep `GET /api/snapshot` passive on initial mount and surface `202` warm-up progress via `role="status"` when hydrating a sleeping origin.
- **Do** preserve instant state transitions under `@media (prefers-reduced-motion: reduce)`.

### Don't:
- **Don't** render kickers/eyebrows above headings, hero-metric stat cards, gradient skeletons, or nested cards inside sheet panels.
- **Don't** use one-sided `border-left` accent bars on rounded alert boxes; always frame inline alerts with a full 4-sided `1px` border.
- **Don't** use emoji or raw Unicode glyphs in place of `lucide-react` icons, or leak pricing tables, commercial CTAs, hiring/resume framing, real PII, or OPSEC strings into the console.
