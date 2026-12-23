use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::error::DomainError;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum Direction {
    Debit,
    Credit,
}

impl Direction {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Debit => "DEBIT",
            Self::Credit => "CREDIT",
        }
    }

    pub fn parse(s: &str) -> Result<Self, DomainError> {
        match s.trim().to_ascii_uppercase().as_str() {
            "DEBIT" => Ok(Self::Debit),
            "CREDIT" => Ok(Self::Credit),
            other => Err(DomainError::Validation {
                code: "INVALID_DIRECTION",
                message: format!("invalid direction '{other}'; expected DEBIT or CREDIT"),
            }),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EntryLine {
    pub account_code: String,
    pub direction: Direction,
    pub amount_cents: i64,
    pub currency: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CurrencyTotal {
    pub debit_cents: i64,
    pub credit_cents: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccountBalance {
    pub account_code: String,
    pub currency: String,
    pub debit_cents: i64,
    pub credit_cents: i64,
    pub net_cents: i64,
}

pub fn validate_account_code(code: &str) -> Result<(), DomainError> {
    if code.is_empty() || code.len() > 64 {
        return Err(DomainError::Validation {
            code: "INVALID_ACCOUNT_CODE",
            message: "account_code must be 1..=64 ASCII characters".to_string(),
        });
    }
    if !code
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b':' | b'.' | b'_' | b'-'))
    {
        return Err(DomainError::Validation {
            code: "INVALID_ACCOUNT_CODE",
            message: format!("account_code '{code}' contains invalid characters"),
        });
    }
    Ok(())
}

pub fn validate_currency(currency: &str) -> Result<(), DomainError> {
    let bytes = currency.as_bytes();
    if bytes.len() != 3 || !bytes.iter().all(|b| b.is_ascii_uppercase()) {
        return Err(DomainError::Validation {
            code: "INVALID_CURRENCY",
            message: format!("currency '{currency}' must be 3 uppercase ASCII letters"),
        });
    }
    Ok(())
}

pub fn validate_lines(lines: &[EntryLine]) -> Result<BTreeMap<String, CurrencyTotal>, DomainError> {
    if lines.len() < 2 {
        return Err(DomainError::Validation {
            code: "INSUFFICIENT_LINES",
            message: format!("at least 2 entry lines required, got {}", lines.len()),
        });
    }

    let mut sums: BTreeMap<String, (i64, i64)> = BTreeMap::new();

    for (idx, line) in lines.iter().enumerate() {
        validate_account_code(&line.account_code)?;
        validate_currency(&line.currency)?;
        if line.amount_cents <= 0 {
            return Err(DomainError::Validation {
                code: "NON_POSITIVE_AMOUNT",
                message: format!(
                    "line {idx} amount_cents must be > 0, got {}",
                    line.amount_cents
                ),
            });
        }

        let entry = sums.entry(line.currency.clone()).or_insert((0, 0));
        match line.direction {
            Direction::Debit => {
                entry.0 = entry.0.checked_add(line.amount_cents).ok_or_else(|| {
                    DomainError::IntegerOverflow {
                        currency: line.currency.clone(),
                    }
                })?;
            }
            Direction::Credit => {
                entry.1 = entry.1.checked_add(line.amount_cents).ok_or_else(|| {
                    DomainError::IntegerOverflow {
                        currency: line.currency.clone(),
                    }
                })?;
            }
        }
    }

    let mut totals = BTreeMap::new();
    for (currency, (debit_cents, credit_cents)) in sums {
        if debit_cents <= 0 || debit_cents != credit_cents {
            return Err(DomainError::UnbalancedEntry {
                currency,
                debit_cents,
                credit_cents,
            });
        }
        totals.insert(
            currency,
            CurrencyTotal {
                debit_cents,
                credit_cents,
            },
        );
    }

    Ok(totals)
}

pub type FoldedBalances = (
    Vec<AccountBalance>,
    BTreeMap<String, i64>,
    BTreeMap<String, i64>,
);

pub fn fold_balances<'a>(
    entries: impl IntoIterator<Item = &'a [EntryLine]>,
) -> Result<FoldedBalances, DomainError> {
    let mut acct_map: BTreeMap<(String, String), (i64, i64)> = BTreeMap::new();
    let mut total_debits: BTreeMap<String, i64> = BTreeMap::new();
    let mut total_credits: BTreeMap<String, i64> = BTreeMap::new();

    for lines in entries {
        for line in lines {
            let key = (line.account_code.clone(), line.currency.clone());
            let pair = acct_map.entry(key).or_insert((0, 0));
            match line.direction {
                Direction::Debit => {
                    pair.0 = pair.0.checked_add(line.amount_cents).ok_or_else(|| {
                        DomainError::IntegerOverflow {
                            currency: line.currency.clone(),
                        }
                    })?;
                    let cur_total = total_debits.entry(line.currency.clone()).or_insert(0);
                    *cur_total = cur_total.checked_add(line.amount_cents).ok_or_else(|| {
                        DomainError::IntegerOverflow {
                            currency: line.currency.clone(),
                        }
                    })?;
                }
                Direction::Credit => {
                    pair.1 = pair.1.checked_add(line.amount_cents).ok_or_else(|| {
                        DomainError::IntegerOverflow {
                            currency: line.currency.clone(),
                        }
                    })?;
                    let cur_total = total_credits.entry(line.currency.clone()).or_insert(0);
                    *cur_total = cur_total.checked_add(line.amount_cents).ok_or_else(|| {
                        DomainError::IntegerOverflow {
                            currency: line.currency.clone(),
                        }
                    })?;
                }
            }
        }
    }

    let mut balances = Vec::with_capacity(acct_map.len());
    for ((account_code, currency), (debit_cents, credit_cents)) in acct_map {
        let net_cents =
            debit_cents
                .checked_sub(credit_cents)
                .ok_or_else(|| DomainError::IntegerOverflow {
                    currency: currency.clone(),
                })?;
        balances.push(AccountBalance {
            account_code,
            currency,
            debit_cents,
            credit_cents,
            net_cents,
        });
    }

    Ok((balances, total_debits, total_credits))
}
