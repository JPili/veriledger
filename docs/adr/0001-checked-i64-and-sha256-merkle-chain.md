# ADR 0001: Checked `i64` Double-Entry Accounting and Length-Framed SHA-256 Merkle Chain

- **Status:** Accepted
- **Date:** 2026-12-17

## Context

Financial audit ledgers require exact monetary conservation (`sum(debits) == sum(credits)`) and verifiable ordering across every committed entry. Two common implementation shortcuts break these guarantees:

1. **Floating-point (`f64`) amounts and application-only checks:** Binary floating-point arithmetic introduces rounding drift on base-10 decimal fractions, and application-level balance checks alone can be bypassed by direct SQL writes or partial transaction failures.
2. **Mutable audit logs or unframed hash concatenation:** Standard `UPDATE`/`DELETE`-capable tables permit silent post-hoc edits, while naive delimiter concatenation (such as `prev_hash || "|" || json`) introduces preimage ambiguity when payload text contains delimiter characters.

## Decision

### 1. Checked `i64` Integer-Cent Accounting at Both Rust and PostgreSQL Layers

- **Domain validation (`src/domain/accounting.rs`):** Every `EntryLine` requires a valid ASCII `account_code` (`[A-Za-z0-9:._-]{1,64}`), a 3-letter uppercase ISO 4217 `currency`, `amount_cents > 0`, and at least two lines per entry. `validate_lines` and `fold_balances` accumulate per-currency debits and credits strictly via `i64::checked_add` and `i64::checked_sub`, returning `LedgerError::IntegerOverflow` (HTTP `422` / gRPC `INVALID_ARGUMENT`) on overflow and `LedgerError::UnbalancedEntry` on debit/credit mismatch.
- **PostgreSQL enforcement (`migrations/0001_init.sql`):**
  - `audit_lines` enforces `amount_cents > 0` and `direction IN ('DEBIT', 'CREDIT')`.
  - `CONSTRAINT TRIGGER`s (`trg_enforce_double_entry_entries`, `trg_enforce_double_entry_lines`) execute `DEFERRABLE INITIALLY DEFERRED` at transaction commit, summing debits and credits in `NUMERIC`, rejecting any currency total exceeding `i64::MAX` (`9223372036854775807`), and requiring `line_cnt >= 2`, `debit_sum > 0`, and `debit_sum = credit_sum`.
  - `BEFORE UPDATE OR DELETE` triggers (`trg_audit_entries_immutable`, `trg_audit_lines_immutable`) reject mutations unless transaction-local `SET LOCAL veriledger.sandbox_tamper_mode = 'on'` is explicitly enabled by the sandbox tamper simulation and reset endpoints (`tamper_backups` stores clean pre-tamper bytes for exact restoration).

### 2. Gap-Free Sequencing and Length-Framed SHA-256 Merkle Chain

- **Sequence serialization (`src/storage/postgres.rs`):** Append transactions acquire `SELECT head_seq, head_hash FROM ledger_state WHERE id = 1 FOR UPDATE`, ensuring `seq` remains strictly gap-free (`1, 2, 3, ...`) even if concurrent transactions roll back.
- **Deterministic canonicalization (`src/domain/canonical.rs`):** `build_canonical_json` serializes a fixed-field-order struct (`currency_totals`, `idempotency_key`, `lines`, `metadata`, `source_service`) after recursively normalizing all nested JSON objects in `metadata` into `BTreeMap`s so key ordering never affects the digest. Timestamps use fixed 6-digit microsecond UTC format (`%Y-%m-%dT%H:%M:%S%.6fZ`).
- **Injective preimage (`src/domain/merkle.rs`):** Starting from 64 `'0'` characters (`GENESIS_PREV_HASH`), `compute_entry_hash` computes `hex_lower(SHA256(prev_hash || seq || canonical_json || timestamp_utc))` using 8-byte big-endian `seq` and 4-byte big-endian length prefixes on `canonical_json` and `timestamp_utc`.
- **O(1)-memory verification:** `PostgresStore::verify_chain` streams `audit_entries` in `500`-row keyset-paginated chunks (`WHERE seq > $1 ORDER BY seq ASC LIMIT 500`) into `ChainVerifier`, pinpointing the first corrupted `seq` on any sequence gap, `prev_hash` break, or recomputed `entry_hash` mismatch.
- **Safe 1-bit tamper simulation:** `flip_safe_ascii_bit` selects the first byte where `b < 0x80` and `(b ^ 0x01)` stays printable ASCII (`0x20..=0x7E`), preserving valid UTF-8 for PostgreSQL `TEXT` columns (including JP-PINT Japanese payloads) while breaking the SHA-256 preimage at that exact `seq`.

## Consequences

- **Positive:** Eliminates floating-point drift, blocks unbalanced or overflowing writes even via direct SQL, guarantees injective hash preimages, and keeps chain verification memory bounded regardless of ledger depth.
- **Tradeoff:** Locking the single-row `ledger_state` table serializes appends on a single PostgreSQL writer. This is an intentional single-region consistency tradeoff that prevents sequence gaps and hash forks.
