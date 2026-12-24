#[cfg(not(kani))]
use sha2::{Digest, Sha256};

use crate::domain::{LedgerEntry, VerificationResult};
use crate::error::DomainError;

pub const GENESIS_PREV_HASH: &str =
    "0000000000000000000000000000000000000000000000000000000000000000";

/// Writes `prev_hash || seq || len(canonical_json) || canonical_json || len(timestamp_utc) || timestamp_utc`
/// without heap allocation so Kani can prove framing injectivity directly.
pub fn write_entry_preimage(
    prev_hash: &[u8],
    seq: u64,
    canonical_json: &[u8],
    timestamp_utc: &[u8],
    mut out: impl FnMut(&[u8]),
) {
    out(prev_hash);
    out(&seq.to_be_bytes());
    out(&(canonical_json.len() as u32).to_be_bytes());
    out(canonical_json);
    out(&(timestamp_utc.len() as u32).to_be_bytes());
    out(timestamp_utc);
}

pub fn encode_entry_preimage_buf<const N: usize>(
    prev_hash: &[u8],
    seq: u64,
    canonical_json: &[u8],
    timestamp_utc: &[u8],
) -> Option<([u8; N], usize)> {
    let total_len = prev_hash
        .len()
        .checked_add(8)?
        .checked_add(4)?
        .checked_add(canonical_json.len())?
        .checked_add(4)?
        .checked_add(timestamp_utc.len())?;
    if total_len > N {
        return None;
    }
    let mut buf = [0u8; N];
    let mut offset = 0usize;
    write_entry_preimage(prev_hash, seq, canonical_json, timestamp_utc, |chunk| {
        let end = offset + chunk.len();
        buf[offset..end].copy_from_slice(chunk);
        offset = end;
    });
    Some((buf, offset))
}

/// Computes `SHA256(prev_hash || seq || canonical_json || timestamp_utc)` with explicit
/// length framing on variable-length segments to guarantee injective preimage encoding.
#[cfg(not(kani))]
pub fn compute_entry_hash(
    prev_hash: &str,
    seq: u64,
    canonical_json: &str,
    timestamp_utc: &str,
) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let digest = if let Some((buf, len)) = encode_entry_preimage_buf::<256>(
        prev_hash.as_bytes(),
        seq,
        canonical_json.as_bytes(),
        timestamp_utc.as_bytes(),
    ) {
        Sha256::digest(&buf[..len])
    } else {
        let mut hasher = Sha256::new();
        write_entry_preimage(
            prev_hash.as_bytes(),
            seq,
            canonical_json.as_bytes(),
            timestamp_utc.as_bytes(),
            |chunk| hasher.update(chunk),
        );
        hasher.finalize()
    };
    let mut out = [0u8; 64];
    let mut i = 0;
    while i < 32 {
        let b = digest[i];
        out[i * 2] = HEX[(b >> 4) as usize];
        out[i * 2 + 1] = HEX[(b & 0x0f) as usize];
        i += 1;
    }
    // SAFETY: `HEX` contains only ASCII hexadecimal bytes (`0x30..=0x39`, `0x61..=0x66`).
    unsafe { String::from_utf8_unchecked(out.to_vec()) }
}

/// Fast deterministic digest under `#[cfg(kani)]` so CBMC verifies chain linking and
/// tamper checks across `write_entry_preimage` bytes without 64-round SHA-256 bit-blasting.
#[cfg(kani)]
pub fn compute_entry_hash(
    prev_hash: &str,
    seq: u64,
    canonical_json: &str,
    timestamp_utc: &str,
) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut s0: u64 = 0x243f_6a88_85a3_08d3;
    let mut s1: u64 = 0x1319_8a2e_0370_7344;
    let mut s2: u64 = 0xa409_3822_299f_31d0;
    let mut s3: u64 = 0x082e_fa98_ec4e_6c89;
    write_entry_preimage(
        prev_hash.as_bytes(),
        seq,
        canonical_json.as_bytes(),
        timestamp_utc.as_bytes(),
        |chunk| {
            let mut j = 0;
            while j + 8 <= chunk.len() {
                let w = u64::from_le_bytes([
                    chunk[j],
                    chunk[j + 1],
                    chunk[j + 2],
                    chunk[j + 3],
                    chunk[j + 4],
                    chunk[j + 5],
                    chunk[j + 6],
                    chunk[j + 7],
                ]);
                s0 = s0.wrapping_add(w).rotate_left(13) ^ s1;
                s1 = s1.wrapping_add(s0).rotate_left(29) ^ w;
                s2 = s2.wrapping_add(w ^ 0x9e37_79b9_7f4a_7c15).rotate_left(17) ^ s3;
                s3 = s3.wrapping_add(s2).rotate_left(7) ^ s0;
                j += 8;
            }
            while j < chunk.len() {
                let b = chunk[j] as u64;
                s0 = s0.wrapping_add(b).rotate_left(7) ^ s1;
                s1 = s1.wrapping_add(s0).rotate_left(19);
                s2 = s2.wrapping_add(b << 8).rotate_left(11) ^ s3;
                s3 = s3.wrapping_add(s2).rotate_left(23);
                j += 1;
            }
        },
    );
    let mixed = (s0 ^ s1.rotate_left(17)) ^ (s2.rotate_left(31) ^ s3.rotate_left(47));
    let bytes = mixed.to_le_bytes();
    let mut out = [0u8; 16];
    let mut bi = 0;
    while bi < 8 {
        let b = bytes[bi];
        out[bi * 2] = HEX[(b >> 4) as usize];
        out[bi * 2 + 1] = HEX[(b & 0x0f) as usize];
        bi += 1;
    }
    // SAFETY: `HEX` contains only ASCII hexadecimal bytes (`0x30..=0x39`, `0x61..=0x66`).
    unsafe { String::from_utf8_unchecked(out.to_vec()) }
}

pub struct ChainVerifier {
    expected_seq: u64,
    expected_prev_hash: String,
    checked_count: u64,
    head_seq: u64,
    head_hash: String,
}

impl Default for ChainVerifier {
    fn default() -> Self {
        Self::new()
    }
}

impl ChainVerifier {
    pub fn new() -> Self {
        Self {
            expected_seq: 1,
            expected_prev_hash: GENESIS_PREV_HASH.to_string(),
            checked_count: 0,
            head_seq: 0,
            #[cfg(not(kani))]
            head_hash: GENESIS_PREV_HASH.to_string(),
            #[cfg(kani)]
            head_hash: String::new(),
        }
    }

    pub fn step(&mut self, entry: &LedgerEntry) -> Option<VerificationResult> {
        if entry.seq != self.expected_seq {
            return Some(VerificationResult {
                valid: false,
                checked_count: self.checked_count,
                head_seq: self.head_seq,
                #[cfg(not(kani))]
                head_hash: self.head_hash.clone(),
                #[cfg(kani)]
                head_hash: String::new(),
                corrupted_seq: Some(self.expected_seq),
                #[cfg(not(kani))]
                expected_hash: Some(self.expected_prev_hash.clone()),
                #[cfg(kani)]
                expected_hash: None,
                #[cfg(not(kani))]
                actual_hash: Some(entry.entry_hash.clone()),
                #[cfg(kani)]
                actual_hash: None,
                #[cfg(not(kani))]
                reason: Some(format!(
                    "sequence gap: expected seq {}, found {}",
                    self.expected_seq, entry.seq
                )),
                #[cfg(kani)]
                reason: None,
            });
        }

        if entry.prev_hash != self.expected_prev_hash {
            return Some(VerificationResult {
                valid: false,
                checked_count: self.checked_count,
                head_seq: self.head_seq,
                #[cfg(not(kani))]
                head_hash: self.head_hash.clone(),
                #[cfg(kani)]
                head_hash: String::new(),
                corrupted_seq: Some(entry.seq),
                #[cfg(not(kani))]
                expected_hash: Some(self.expected_prev_hash.clone()),
                #[cfg(kani)]
                expected_hash: None,
                #[cfg(not(kani))]
                actual_hash: Some(entry.prev_hash.clone()),
                #[cfg(kani)]
                actual_hash: None,
                #[cfg(not(kani))]
                reason: Some(format!(
                    "prev_hash mismatch at seq {}: expected {}, found {}",
                    entry.seq, self.expected_prev_hash, entry.prev_hash
                )),
                #[cfg(kani)]
                reason: None,
            });
        }

        let recomputed = compute_entry_hash(
            &entry.prev_hash,
            entry.seq,
            &entry.canonical_json,
            &entry.timestamp_utc,
        );

        if entry.entry_hash != recomputed {
            return Some(VerificationResult {
                valid: false,
                checked_count: self.checked_count,
                head_seq: self.head_seq,
                #[cfg(not(kani))]
                head_hash: self.head_hash.clone(),
                #[cfg(kani)]
                head_hash: String::new(),
                corrupted_seq: Some(entry.seq),
                #[cfg(not(kani))]
                expected_hash: Some(recomputed),
                #[cfg(kani)]
                expected_hash: None,
                #[cfg(not(kani))]
                actual_hash: Some(entry.entry_hash.clone()),
                #[cfg(kani)]
                actual_hash: None,
                #[cfg(not(kani))]
                reason: Some(format!(
                    "entry_hash mismatch at seq {}: content altered after commit",
                    entry.seq
                )),
                #[cfg(kani)]
                reason: None,
            });
        }

        self.checked_count += 1;
        self.expected_seq += 1;
        self.expected_prev_hash = entry.entry_hash.clone();
        self.head_seq = entry.seq;
        #[cfg(not(kani))]
        {
            self.head_hash = entry.entry_hash.clone();
        }
        None
    }

    pub fn finish(self) -> VerificationResult {
        VerificationResult {
            valid: true,
            checked_count: self.checked_count,
            head_seq: self.head_seq,
            head_hash: self.head_hash,
            corrupted_seq: None,
            expected_hash: None,
            actual_hash: None,
            reason: None,
        }
    }
}

pub fn verify_entries<'a>(
    entries: impl IntoIterator<Item = &'a LedgerEntry>,
) -> VerificationResult {
    let mut verifier = ChainVerifier::new();
    for entry in entries {
        if let Some(failure) = verifier.step(entry) {
            return failure;
        }
    }
    verifier.finish()
}

/// Flips 1 safe ASCII bit (`b < 0x80 && (b ^ 0x01) in 0x20..=0x7E`) so UTF-8 and Postgres TEXT
/// remain strictly valid while breaking the SHA-256 preimage at that exact entry.
pub fn flip_safe_ascii_bit(input: &str) -> Result<(String, String, String), DomainError> {
    let mut bytes = input.as_bytes().to_vec();
    let idx = bytes
        .iter()
        .position(|&b| {
            let flipped = b ^ 0x01;
            b < 0x80 && (0x20..=0x7E).contains(&flipped)
        })
        .ok_or_else(|| {
            DomainError::InvalidInput("no safe printable ASCII byte available to flip".to_string())
        })?;

    bytes[idx] ^= 0x01;
    let mutated = String::from_utf8(bytes)
        .map_err(|e| DomainError::InvalidInput(format!("utf8 invariant failed: {e}")))?;

    let start = idx.saturating_sub(16);
    let end_before = (idx + 24).min(input.len());
    let end_after = (idx + 24).min(mutated.len());

    // Snap slice boundaries to UTF-8 char boundaries safely
    let before_snippet = safe_slice(input, start, end_before);
    let after_snippet = safe_slice(&mutated, start, end_after);

    Ok((mutated, before_snippet, after_snippet))
}

fn safe_slice(s: &str, mut start: usize, mut end: usize) -> String {
    while start < s.len() && !s.is_char_boundary(start) {
        start += 1;
    }
    while end > start && !s.is_char_boundary(end) {
        end -= 1;
    }
    s.get(start..end).unwrap_or(s).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn precomputed_kani_chain_hashes_match_compute_entry_hash() {
        const HASH1: &str = "7ee8ca1973a2101f3675bc626bb417cd404564b665f9bca1d24c97246d9c5e2b";
        const HASH2: &str = "9f0f4ec632f2f3cf637dd0cd5162d75b669287da946c71faf8bf4d1b91ce5865";

        let computed1 = compute_entry_hash(GENESIS_PREV_HASH, 1, "{}", "2026-12-18T00:00:00Z");
        assert_eq!(computed1, HASH1);

        let computed2 = compute_entry_hash(HASH1, 2, "{\"a\":1}", "2026-12-18T00:00:01Z");
        assert_eq!(computed2, HASH2);
    }

    #[test]
    fn mutation_b2_causes_bounded_preimage_collision() {
        fn encode_without_json_len(
            prev_hash: &[u8],
            seq: u64,
            canonical_json: &[u8],
            timestamp_utc: &[u8],
        ) -> Vec<u8> {
            let mut out = Vec::new();
            out.extend_from_slice(prev_hash);
            out.extend_from_slice(&seq.to_be_bytes());
            out.extend_from_slice(canonical_json);
            out.extend_from_slice(&(timestamp_utc.len() as u32).to_be_bytes());
            out.extend_from_slice(timestamp_utc);
            out
        }

        let prev = [0x11u8; 4];
        let seq = 42u64;
        let enc1 = encode_without_json_len(&prev, seq, &[], &[0, 0, 0, 0]);
        let enc2 = encode_without_json_len(&prev, seq, &[0, 0, 0, 4], &[]);
        assert_eq!(enc1, enc2);

        let (framed1, len1) =
            encode_entry_preimage_buf::<32>(&prev, seq, &[], &[0, 0, 0, 0]).unwrap();
        let (framed2, len2) =
            encode_entry_preimage_buf::<32>(&prev, seq, &[0, 0, 0, 4], &[]).unwrap();
        assert_ne!(&framed1[..len1], &framed2[..len2]);
    }
}
