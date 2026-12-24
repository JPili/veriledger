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
            #[cfg(not(kani))]
            message: format!("account_code '{code}' contains invalid characters"),
            #[cfg(kani)]
            message: "account_code contains invalid characters".to_string(),
        });
    }
    Ok(())
}

pub fn validate_currency(currency: &str) -> Result<(), DomainError> {
    let bytes = currency.as_bytes();
    if bytes.len() != 3 || !bytes.iter().all(|b| b.is_ascii_uppercase()) {
        return Err(DomainError::Validation {
            code: "INVALID_CURRENCY",
            #[cfg(not(kani))]
            message: format!("currency '{currency}' must be 3 uppercase ASCII letters"),
            #[cfg(kani)]
            message: "currency must be 3 uppercase ASCII letters".to_string(),
        });
    }
    Ok(())
}

pub fn validate_lines_vec(
    lines: &[EntryLine],
) -> Result<Vec<(String, CurrencyTotal)>, DomainError> {
    if lines.len() < 2 {
        return Err(DomainError::Validation {
            code: "INSUFFICIENT_LINES",
            #[cfg(not(kani))]
            message: format!("at least 2 entry lines required, got {}", lines.len()),
            #[cfg(kani)]
            message: "at least 2 entry lines required".to_string(),
        });
    }

    let mut sums: Vec<(String, i64, i64)> = Vec::new();

    for (_idx, line) in lines.iter().enumerate() {
        validate_account_code(&line.account_code)?;
        validate_currency(&line.currency)?;
        if line.amount_cents <= 0 {
            return Err(DomainError::Validation {
                code: "NON_POSITIVE_AMOUNT",
                #[cfg(not(kani))]
                message: format!(
                    "line {_idx} amount_cents must be > 0, got {}",
                    line.amount_cents
                ),
                #[cfg(kani)]
                message: "line amount_cents must be > 0".to_string(),
            });
        }

        let pos = sums.iter().position(|(c, _, _)| c == &line.currency);
        let entry = match pos {
            Some(i) => &mut sums[i],
            None => {
                sums.push((line.currency.clone(), 0, 0));
                let last = sums.len() - 1;
                &mut sums[last]
            }
        };
        match line.direction {
            Direction::Debit => {
                entry.1 = entry.1.checked_add(line.amount_cents).ok_or_else(|| {
                    DomainError::IntegerOverflow {
                        currency: line.currency.clone(),
                    }
                })?;
            }
            Direction::Credit => {
                entry.2 = entry.2.checked_add(line.amount_cents).ok_or_else(|| {
                    DomainError::IntegerOverflow {
                        currency: line.currency.clone(),
                    }
                })?;
            }
        }
    }

    let mut totals = Vec::with_capacity(sums.len());
    for (currency, debit_cents, credit_cents) in sums {
        if debit_cents <= 0 || debit_cents != credit_cents {
            return Err(DomainError::UnbalancedEntry {
                currency,
                debit_cents,
                credit_cents,
            });
        }
        totals.push((
            currency,
            CurrencyTotal {
                debit_cents,
                credit_cents,
            },
        ));
    }

    Ok(totals)
}

pub fn validate_lines(lines: &[EntryLine]) -> Result<BTreeMap<String, CurrencyTotal>, DomainError> {
    Ok(validate_lines_vec(lines)?.into_iter().collect())
}

pub type FoldedBalances = (
    Vec<AccountBalance>,
    BTreeMap<String, i64>,
    BTreeMap<String, i64>,
);

pub type FoldedBalancesVec = (Vec<AccountBalance>, Vec<(String, i64)>, Vec<(String, i64)>);

pub fn fold_balances_vec<'a>(
    entries: impl IntoIterator<Item = &'a [EntryLine]>,
) -> Result<FoldedBalancesVec, DomainError> {
    let mut acct_sums: Vec<(String, String, i64, i64)> = Vec::new();
    let mut total_debits: Vec<(String, i64)> = Vec::new();
    let mut total_credits: Vec<(String, i64)> = Vec::new();

    for lines in entries {
        for line in lines {
            let pos = acct_sums
                .iter()
                .position(|(a, c, _, _)| a == &line.account_code && c == &line.currency);
            let pair = match pos {
                Some(i) => &mut acct_sums[i],
                None => {
                    acct_sums.push((line.account_code.clone(), line.currency.clone(), 0, 0));
                    let last = acct_sums.len() - 1;
                    &mut acct_sums[last]
                }
            };
            match line.direction {
                Direction::Debit => {
                    pair.2 = pair.2.checked_add(line.amount_cents).ok_or_else(|| {
                        DomainError::IntegerOverflow {
                            currency: line.currency.clone(),
                        }
                    })?;
                    let cur_pos = total_debits.iter().position(|(c, _)| c == &line.currency);
                    let cur_total = match cur_pos {
                        Some(i) => &mut total_debits[i].1,
                        None => {
                            total_debits.push((line.currency.clone(), 0));
                            let last = total_debits.len() - 1;
                            &mut total_debits[last].1
                        }
                    };
                    *cur_total = cur_total.checked_add(line.amount_cents).ok_or_else(|| {
                        DomainError::IntegerOverflow {
                            currency: line.currency.clone(),
                        }
                    })?;
                }
                Direction::Credit => {
                    pair.3 = pair.3.checked_add(line.amount_cents).ok_or_else(|| {
                        DomainError::IntegerOverflow {
                            currency: line.currency.clone(),
                        }
                    })?;
                    let cur_pos = total_credits.iter().position(|(c, _)| c == &line.currency);
                    let cur_total = match cur_pos {
                        Some(i) => &mut total_credits[i].1,
                        None => {
                            total_credits.push((line.currency.clone(), 0));
                            let last = total_credits.len() - 1;
                            &mut total_credits[last].1
                        }
                    };
                    *cur_total = cur_total.checked_add(line.amount_cents).ok_or_else(|| {
                        DomainError::IntegerOverflow {
                            currency: line.currency.clone(),
                        }
                    })?;
                }
            }
        }
    }

    let mut balances = Vec::with_capacity(acct_sums.len());
    for (account_code, currency, debit_cents, credit_cents) in acct_sums {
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

pub fn fold_balances<'a>(
    entries: impl IntoIterator<Item = &'a [EntryLine]>,
) -> Result<FoldedBalances, DomainError> {
    let (mut balances, total_debits, total_credits) = fold_balances_vec(entries)?;
    balances.sort_by(|a, b| {
        a.account_code
            .cmp(&b.account_code)
            .then_with(|| a.currency.cmp(&b.currency))
    });
    Ok((
        balances,
        total_debits.into_iter().collect(),
        total_credits.into_iter().collect(),
    ))
}
