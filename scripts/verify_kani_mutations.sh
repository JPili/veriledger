#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT_DIR"

ACCOUNTING_RS="crates/veriledger-core/src/domain/accounting.rs"
MERKLE_RS="crates/veriledger-core/src/domain/merkle.rs"

BACKUP_DIR="$(mktemp -d)"
cp "$ACCOUNTING_RS" "$BACKUP_DIR/accounting.rs"
cp "$MERKLE_RS" "$BACKUP_DIR/merkle.rs"

cleanup() {
  cp "$BACKUP_DIR/accounting.rs" "$ACCOUNTING_RS"
  cp "$BACKUP_DIR/merkle.rs" "$MERKLE_RS"
  rm -rf "$BACKUP_DIR"
}
trap cleanup EXIT

echo "[1/4] Running clean Kani verification across all 4 harnesses..."
cargo kani -p veriledger-core -j --output-format terse --no-assertion-reach-checks

echo "[2/4] Running Mutation A (drop debit == credit conservation check in accounting.rs)..."
python3 -B - <<'PY'
from pathlib import Path

path = Path("crates/veriledger-core/src/domain/accounting.rs")
src = path.read_text(encoding="utf-8")
target = "if debit_cents <= 0 || debit_cents != credit_cents {"
replacement = "if debit_cents <= 0 {"
assert target in src, f"Mutation A target not found in {path}"
path.write_text(src.replace(target, replacement, 1), encoding="utf-8")
PY

if cargo kani -p veriledger-core --harness proof_validate_lines_conservation_and_overflow --output-format terse --no-assertion-reach-checks; then
  echo "ERROR: Mutation A unexpectedly passed Kani!" >&2
  exit 1
else
  echo "PASS: Mutation A caught by Kani as expected."
fi

cp "$BACKUP_DIR/accounting.rs" "$ACCOUNTING_RS"

echo "[3/4] Running Mutation B1 (skip entry_hash verification in merkle.rs)..."
python3 -B - <<'PY'
from pathlib import Path

path = Path("crates/veriledger-core/src/domain/merkle.rs")
src = path.read_text(encoding="utf-8")
target = "if entry.entry_hash != recomputed {"
replacement = "if false && entry.entry_hash != recomputed {"
assert target in src, f"Mutation B1 target not found in {path}"
path.write_text(src.replace(target, replacement, 1), encoding="utf-8")
PY

if cargo kani -p veriledger-core --harness proof_merkle_chain_tamper_detection --output-format terse --no-assertion-reach-checks; then
  echo "ERROR: Mutation B1 unexpectedly passed Kani!" >&2
  exit 1
else
  echo "PASS: Mutation B1 caught by Kani as expected."
fi

cp "$BACKUP_DIR/merkle.rs" "$MERKLE_RS"

echo "[4/4] Running Mutation B2 (drop canonical_json length framing in write_entry_preimage)..."
python3 -B - <<'PY'
from pathlib import Path

path = Path("crates/veriledger-core/src/domain/merkle.rs")
src = path.read_text(encoding="utf-8")
target = "    out(&(canonical_json.len() as u32).to_be_bytes());"
replacement = "    // out(&(canonical_json.len() as u32).to_be_bytes());"
assert target in src, f"Mutation B2 target not found in {path}"
path.write_text(src.replace(target, replacement, 1), encoding="utf-8")
PY

if cargo kani -p veriledger-core --harness proof_preimage_framing_injective --output-format terse --no-assertion-reach-checks; then
  echo "ERROR: Mutation B2 unexpectedly passed Kani!" >&2
  exit 1
else
  echo "PASS: Mutation B2 caught by Kani as expected."
fi

cp "$BACKUP_DIR/merkle.rs" "$MERKLE_RS"

echo "ALL KANI CLEAN + MUTATION CHECKS PASSED."
