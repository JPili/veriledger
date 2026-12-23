use std::collections::BTreeMap;

pub use veriledger_core::domain::accounting::{
    AccountBalance, CurrencyTotal, Direction, EntryLine, FoldedBalances,
};

use crate::error::LedgerError;

pub fn validate_account_code(code: &str) -> Result<(), LedgerError> {
    veriledger_core::domain::accounting::validate_account_code(code).map_err(LedgerError::from)
}

pub fn validate_currency(currency: &str) -> Result<(), LedgerError> {
    veriledger_core::domain::accounting::validate_currency(currency).map_err(LedgerError::from)
}

pub fn validate_lines(lines: &[EntryLine]) -> Result<BTreeMap<String, CurrencyTotal>, LedgerError> {
    veriledger_core::domain::accounting::validate_lines(lines).map_err(LedgerError::from)
}

pub fn fold_balances<'a>(
    entries: impl IntoIterator<Item = &'a [EntryLine]>,
) -> Result<FoldedBalances, LedgerError> {
    veriledger_core::domain::accounting::fold_balances(entries).map_err(LedgerError::from)
}
