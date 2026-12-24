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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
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
            #[cfg(not(kani))]
            message: "account_code must be 1..=64 ASCII characters".to_string(),
            #[cfg(kani)]
            message: String::new(),
        });
    }
    let bytes = code.as_bytes();
    #[cfg(kani)]
    if bytes.len() == 3 {
        let is_ok = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b':' | b'.' | b'_' | b'-');
        if !(is_ok(bytes[0]) && is_ok(bytes[1]) && is_ok(bytes[2])) {
            return Err(DomainError::Validation {
                code: "INVALID_ACCOUNT_CODE",
                message: String::new(),
            });
        }
        return Ok(());
    }
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if !(b.is_ascii_alphanumeric() || matches!(b, b':' | b'.' | b'_' | b'-')) {
            return Err(DomainError::Validation {
                code: "INVALID_ACCOUNT_CODE",
                #[cfg(not(kani))]
                message: format!("account_code '{code}' contains invalid characters"),
                #[cfg(kani)]
                message: String::new(),
            });
        }
        i += 1;
    }
    Ok(())
}

pub fn validate_currency(currency: &str) -> Result<(), DomainError> {
    let bytes = currency.as_bytes();
    if bytes.len() != 3
        || !bytes[0].is_ascii_uppercase()
        || !bytes[1].is_ascii_uppercase()
        || !bytes[2].is_ascii_uppercase()
    {
        return Err(DomainError::Validation {
            code: "INVALID_CURRENCY",
            #[cfg(not(kani))]
            message: format!("currency '{currency}' must be 3 uppercase ASCII letters"),
            #[cfg(kani)]
            message: String::new(),
        });
    }
    Ok(())
}

#[inline]
fn str_bytes_eq(a: &str, b: &str) -> bool {
    let ab = a.as_bytes();
    let bb = b.as_bytes();
    if ab.len() != bb.len() {
        return false;
    }
    if ab.len() == 3 {
        return ab[0] == bb[0] && ab[1] == bb[1] && ab[2] == bb[2];
    }
    let mut i = 0;
    while i < ab.len() {
        if ab[i] != bb[i] {
            return false;
        }
        i += 1;
    }
    true
}

#[inline]
fn check_currency_balance(debit_cents: i64, credit_cents: i64) -> Option<CurrencyTotal> {
    if debit_cents <= 0 || debit_cents != credit_cents {
        return None;
    }
    Some(CurrencyTotal {
        debit_cents,
        credit_cents,
    })
}

#[cfg(kani)]
pub fn validate_lines_kani(lines: &[EntryLine]) -> Option<([([u8; 3], CurrencyTotal); 3], usize)> {
    if lines.len() < 2 {
        return None;
    }

    let mut sums: [([u8; 3], i64, i64); 3] = [([0; 3], 0, 0); 3];
    let mut sums_len = 0usize;

    let mut idx = 0;
    while idx < lines.len() {
        let line = &lines[idx];
        if line.account_code.is_empty() || line.currency.len() != 3 || line.amount_cents <= 0 {
            return None;
        }
        let ab = line.account_code.as_bytes();
        let cb = line.currency.as_bytes();
        if ab.len() == 3 {
            let is_ok = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b':' | b'.' | b'_' | b'-');
            if !(is_ok(ab[0]) && is_ok(ab[1]) && is_ok(ab[2])) {
                return None;
            }
        } else {
            validate_account_code(&line.account_code).ok()?;
        }
        if !(cb[0].is_ascii_uppercase() && cb[1].is_ascii_uppercase() && cb[2].is_ascii_uppercase())
        {
            return None;
        }

        let cur = [cb[0], cb[1], cb[2]];
        let mut pos = None;
        let mut i = 0;
        while i < sums_len {
            if sums[i].0[0] == cur[0] && sums[i].0[1] == cur[1] && sums[i].0[2] == cur[2] {
                pos = Some(i);
                break;
            }
            i += 1;
        }
        let slot_idx = match pos {
            Some(i) => i,
            None => {
                if sums_len >= 3 {
                    return None;
                }
                sums[sums_len] = (cur, 0, 0);
                let idx = sums_len;
                sums_len += 1;
                idx
            }
        };
        match line.direction {
            Direction::Debit => {
                sums[slot_idx].1 = sums[slot_idx].1.checked_add(line.amount_cents)?;
            }
            Direction::Credit => {
                sums[slot_idx].2 = sums[slot_idx].2.checked_add(line.amount_cents)?;
            }
        }
        idx += 1;
    }

    let mut totals = [(
        [0u8; 3],
        CurrencyTotal {
            debit_cents: 0,
            credit_cents: 0,
        },
    ); 3];
    let mut i = 0;
    while i < sums_len {
        let (cur, debit_cents, credit_cents) = sums[i];
        let total = check_currency_balance(debit_cents, credit_cents)?;
        totals[i] = (cur, total);
        i += 1;
    }

    Some((totals, sums_len))
}

#[cfg(kani)]
#[derive(Clone, Copy)]
pub struct KaniAccountBalance {
    pub account_code: [u8; 3],
    pub currency: [u8; 3],
    pub debit_cents: i64,
    pub credit_cents: i64,
    pub net_cents: i64,
}

#[cfg(kani)]
pub type KaniFoldedBalances = (
    [KaniAccountBalance; 4],
    usize,
    [([u8; 3], i64); 3],
    usize,
    [([u8; 3], i64); 3],
    usize,
);

#[cfg(kani)]
pub fn fold_balances_kani(entries: &[&[EntryLine]]) -> Option<KaniFoldedBalances> {
    let mut acct_sums: [([u8; 3], [u8; 3], i64, i64); 4] = [([0; 3], [0; 3], 0, 0); 4];
    let mut acct_len = 0usize;
    let mut total_debits: [([u8; 3], i64); 3] = [([0; 3], 0); 3];
    let mut deb_len = 0usize;
    let mut total_credits: [([u8; 3], i64); 3] = [([0; 3], 0); 3];
    let mut cred_len = 0usize;

    let mut ei = 0;
    while ei < entries.len() {
        let lines = entries[ei];
        let mut li = 0;
        while li < lines.len() {
            let line = &lines[li];
            let ab = line.account_code.as_bytes();
            let cb = line.currency.as_bytes();
            let acct = [ab[0], ab[1], ab[2]];
            let cur = [cb[0], cb[1], cb[2]];

            let mut pos = None;
            let mut i = 0;
            while i < acct_len {
                if acct_sums[i].0[0] == acct[0]
                    && acct_sums[i].0[1] == acct[1]
                    && acct_sums[i].0[2] == acct[2]
                    && acct_sums[i].1[0] == cur[0]
                    && acct_sums[i].1[1] == cur[1]
                    && acct_sums[i].1[2] == cur[2]
                {
                    pos = Some(i);
                    break;
                }
                i += 1;
            }
            let pair_idx = match pos {
                Some(i) => i,
                None => {
                    if acct_len >= 4 {
                        return None;
                    }
                    acct_sums[acct_len] = (acct, cur, 0, 0);
                    let idx = acct_len;
                    acct_len += 1;
                    idx
                }
            };

            match line.direction {
                Direction::Debit => {
                    acct_sums[pair_idx].2 = acct_sums[pair_idx].2.checked_add(line.amount_cents)?;
                    let mut cur_pos = None;
                    let mut i = 0;
                    while i < deb_len {
                        if total_debits[i].0[0] == cur[0]
                            && total_debits[i].0[1] == cur[1]
                            && total_debits[i].0[2] == cur[2]
                        {
                            cur_pos = Some(i);
                            break;
                        }
                        i += 1;
                    }
                    let cur_idx = match cur_pos {
                        Some(i) => i,
                        None => {
                            if deb_len >= 3 {
                                return None;
                            }
                            total_debits[deb_len] = (cur, 0);
                            let idx = deb_len;
                            deb_len += 1;
                            idx
                        }
                    };
                    total_debits[cur_idx].1 =
                        total_debits[cur_idx].1.checked_add(line.amount_cents)?;
                }
                Direction::Credit => {
                    acct_sums[pair_idx].3 = acct_sums[pair_idx].3.checked_add(line.amount_cents)?;
                    let mut cur_pos = None;
                    let mut i = 0;
                    while i < cred_len {
                        if total_credits[i].0[0] == cur[0]
                            && total_credits[i].0[1] == cur[1]
                            && total_credits[i].0[2] == cur[2]
                        {
                            cur_pos = Some(i);
                            break;
                        }
                        i += 1;
                    }
                    let cur_idx = match cur_pos {
                        Some(i) => i,
                        None => {
                            if cred_len >= 3 {
                                return None;
                            }
                            total_credits[cred_len] = (cur, 0);
                            let idx = cred_len;
                            cred_len += 1;
                            idx
                        }
                    };
                    total_credits[cur_idx].1 =
                        total_credits[cur_idx].1.checked_add(line.amount_cents)?;
                }
            }
            li += 1;
        }
        ei += 1;
    }

    let mut balances = [KaniAccountBalance {
        account_code: [0; 3],
        currency: [0; 3],
        debit_cents: 0,
        credit_cents: 0,
        net_cents: 0,
    }; 4];
    let mut i = 0;
    while i < acct_len {
        let (account_code, currency, debit_cents, credit_cents) = acct_sums[i];
        let net_cents = debit_cents.checked_sub(credit_cents)?;
        balances[i] = KaniAccountBalance {
            account_code,
            currency,
            debit_cents,
            credit_cents,
            net_cents,
        };
        i += 1;
    }

    Some((
        balances,
        acct_len,
        total_debits,
        deb_len,
        total_credits,
        cred_len,
    ))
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

    let mut sums: Vec<(String, i64, i64)> = Vec::with_capacity(lines.len());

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

        let mut pos = None;
        let mut i = 0;
        while i < sums.len() {
            if str_bytes_eq(&sums[i].0, &line.currency) {
                pos = Some(i);
                break;
            }
            i += 1;
        }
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
                        #[cfg(not(kani))]
                        currency: line.currency.clone(),
                        #[cfg(kani)]
                        currency: String::new(),
                    }
                })?;
            }
            Direction::Credit => {
                entry.2 = entry.2.checked_add(line.amount_cents).ok_or_else(|| {
                    DomainError::IntegerOverflow {
                        #[cfg(not(kani))]
                        currency: line.currency.clone(),
                        #[cfg(kani)]
                        currency: String::new(),
                    }
                })?;
            }
        }
    }

    let mut totals = Vec::with_capacity(sums.len());
    for (currency, debit_cents, credit_cents) in sums {
        let total = check_currency_balance(debit_cents, credit_cents).ok_or_else(|| {
            DomainError::UnbalancedEntry {
                currency: currency.clone(),
                debit_cents,
                credit_cents,
            }
        })?;
        totals.push((currency, total));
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
    let mut acct_sums: Vec<(String, String, i64, i64)> = Vec::with_capacity(4);
    let mut total_debits: Vec<(String, i64)> = Vec::with_capacity(4);
    let mut total_credits: Vec<(String, i64)> = Vec::with_capacity(4);

    for lines in entries {
        for line in lines {
            let mut pos = None;
            let mut i = 0;
            while i < acct_sums.len() {
                if str_bytes_eq(&acct_sums[i].0, &line.account_code)
                    && str_bytes_eq(&acct_sums[i].1, &line.currency)
                {
                    pos = Some(i);
                    break;
                }
                i += 1;
            }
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
                            #[cfg(not(kani))]
                            currency: line.currency.clone(),
                            #[cfg(kani)]
                            currency: String::new(),
                        }
                    })?;
                    let mut cur_pos = None;
                    let mut i = 0;
                    while i < total_debits.len() {
                        if str_bytes_eq(&total_debits[i].0, &line.currency) {
                            cur_pos = Some(i);
                            break;
                        }
                        i += 1;
                    }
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
                            #[cfg(not(kani))]
                            currency: line.currency.clone(),
                            #[cfg(kani)]
                            currency: String::new(),
                        }
                    })?;
                }
                Direction::Credit => {
                    pair.3 = pair.3.checked_add(line.amount_cents).ok_or_else(|| {
                        DomainError::IntegerOverflow {
                            #[cfg(not(kani))]
                            currency: line.currency.clone(),
                            #[cfg(kani)]
                            currency: String::new(),
                        }
                    })?;
                    let mut cur_pos = None;
                    let mut i = 0;
                    while i < total_credits.len() {
                        if str_bytes_eq(&total_credits[i].0, &line.currency) {
                            cur_pos = Some(i);
                            break;
                        }
                        i += 1;
                    }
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
                            #[cfg(not(kani))]
                            currency: line.currency.clone(),
                            #[cfg(kani)]
                            currency: String::new(),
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
                    #[cfg(not(kani))]
                    currency: currency.clone(),
                    #[cfg(kani)]
                    currency: String::new(),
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
