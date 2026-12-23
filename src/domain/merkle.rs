pub use veriledger_core::domain::merkle::{
    ChainVerifier, GENESIS_PREV_HASH, compute_entry_hash, encode_entry_preimage_buf,
    verify_entries, write_entry_preimage,
};

use crate::error::LedgerError;

pub fn flip_safe_ascii_bit(input: &str) -> Result<(String, String, String), LedgerError> {
    veriledger_core::domain::merkle::flip_safe_ascii_bit(input).map_err(LedgerError::from)
}
