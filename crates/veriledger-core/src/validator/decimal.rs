use thiserror::Error;

#[derive(Debug, Error)]
pub enum DecimalError {
    #[error("empty or invalid decimal '{0}'")]
    InvalidFormat(String),

    #[error("amount '{raw}' has {actual_decimals} decimal places, expected <= {expected_decimals}")]
    PrecisionMismatch {
        raw: String,
        expected_decimals: u32,
        actual_decimals: usize,
    },

    #[error("integer overflow while scaling '{0}'")]
    Overflow(String),
}

pub fn minor_units_for_currency(currency: &str) -> Option<u32> {
    let upper = currency.trim().to_ascii_uppercase();
    if upper.len() != 3 || !upper.bytes().all(|b| b.is_ascii_uppercase()) {
        return None;
    }
    match upper.as_str() {
        "JPY" | "KRW" | "VND" | "CLP" | "ISK" => Some(0),
        "BHD" | "JOD" | "KWD" | "OMR" | "TND" => Some(3),
        "EUR" | "USD" | "GBP" | "SEK" | "NOK" | "DKK" | "PLN" | "CHF" | "AUD" | "CAD" | "SGD"
        | "HKD" | "NZD" | "CZK" | "HUF" | "RON" | "BGN" | "PHP" | "MYR" | "THB" | "IDR" | "INR"
        | "CNY" | "TWD" | "ZAR" | "MXN" | "BRL" => Some(2),
        _ => None,
    }
}

pub fn parse_decimal_to_minor_units(
    raw: &str,
    expected_decimals: u32,
) -> Result<i64, DecimalError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(DecimalError::InvalidFormat(raw.to_string()));
    }

    let (neg, body) = if let Some(rest) = trimmed.strip_prefix('-') {
        (true, rest)
    } else if let Some(rest) = trimmed.strip_prefix('+') {
        (false, rest)
    } else {
        (false, trimmed)
    };

    if body.is_empty() {
        return Err(DecimalError::InvalidFormat(raw.to_string()));
    }

    let (int_part, frac_part) = match body.split_once('.') {
        Some((i, f)) => {
            if f.contains('.') || i.is_empty() || f.is_empty() {
                return Err(DecimalError::InvalidFormat(raw.to_string()));
            }
            (i, f)
        }
        None => (body, ""),
    };

    if !int_part.bytes().all(|b| b.is_ascii_digit())
        || !frac_part.bytes().all(|b| b.is_ascii_digit())
    {
        return Err(DecimalError::InvalidFormat(raw.to_string()));
    }

    let exp = expected_decimals as usize;
    if frac_part.len() > exp {
        return Err(DecimalError::PrecisionMismatch {
            raw: raw.to_string(),
            expected_decimals,
            actual_decimals: frac_part.len(),
        });
    }

    let mut acc: i64 = 0;
    for b in int_part.bytes() {
        acc = acc
            .checked_mul(10)
            .and_then(|v| v.checked_add((b - b'0') as i64))
            .ok_or_else(|| DecimalError::Overflow(raw.to_string()))?;
    }

    for b in frac_part.bytes() {
        acc = acc
            .checked_mul(10)
            .and_then(|v| v.checked_add((b - b'0') as i64))
            .ok_or_else(|| DecimalError::Overflow(raw.to_string()))?;
    }

    for _ in frac_part.len()..exp {
        acc = acc
            .checked_mul(10)
            .ok_or_else(|| DecimalError::Overflow(raw.to_string()))?;
    }

    if neg {
        acc.checked_neg()
            .ok_or_else(|| DecimalError::Overflow(raw.to_string()))
    } else {
        Ok(acc)
    }
}

/// Parses a tax rate string (e.g. `"21"`, `"10"`, `"8"`, `"21.5"`) into basis points (`2100`, `1000`, `800`, `2150`).
pub fn parse_rate_bps(raw: &str) -> Result<i64, DecimalError> {
    parse_decimal_to_minor_units(raw, 2)
}

/// Parses an arbitrary fixed-point quantity string into `(scaled_value, scale)` with up to 6 fractional digits.
pub fn parse_scaled(raw: &str) -> Result<(i128, u32), DecimalError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(DecimalError::InvalidFormat(raw.to_string()));
    }
    let (neg, body) = if let Some(rest) = trimmed.strip_prefix('-') {
        (true, rest)
    } else if let Some(rest) = trimmed.strip_prefix('+') {
        (false, rest)
    } else {
        (false, trimmed)
    };

    let (int_part, frac_part) = match body.split_once('.') {
        Some((i, f)) => {
            if f.contains('.') || i.is_empty() || f.is_empty() || f.len() > 6 {
                return Err(DecimalError::InvalidFormat(raw.to_string()));
            }
            (i, f)
        }
        None => (body, ""),
    };

    if !int_part.bytes().all(|b| b.is_ascii_digit())
        || !frac_part.bytes().all(|b| b.is_ascii_digit())
    {
        return Err(DecimalError::InvalidFormat(raw.to_string()));
    }

    let mut acc: i128 = 0;
    for b in int_part.bytes().chain(frac_part.bytes()) {
        acc = acc
            .checked_mul(10)
            .and_then(|v| v.checked_add((b - b'0') as i128))
            .ok_or_else(|| DecimalError::Overflow(raw.to_string()))?;
    }
    if neg {
        acc = acc
            .checked_neg()
            .ok_or_else(|| DecimalError::Overflow(raw.to_string()))?;
    }
    Ok((acc, frac_part.len() as u32))
}

pub fn multiply_qty_price(
    qty_raw: &str,
    price_raw: &str,
    currency_decimals: u32,
) -> Result<i64, DecimalError> {
    let (qty_scaled, qty_scale) = parse_scaled(qty_raw)?;
    let price_minor = parse_decimal_to_minor_units(price_raw, currency_decimals)? as i128;

    let product = qty_scaled
        .checked_mul(price_minor)
        .ok_or_else(|| DecimalError::Overflow(format!("{qty_raw} * {price_raw}")))?;

    let divisor = 10i128.pow(qty_scale);
    let half = divisor / 2;
    let adjusted = if product >= 0 {
        product
            .checked_add(half)
            .ok_or_else(|| DecimalError::Overflow(format!("{qty_raw} * {price_raw}")))?
    } else {
        product
            .checked_sub(half)
            .ok_or_else(|| DecimalError::Overflow(format!("{qty_raw} * {price_raw}")))?
    };
    let rounded = adjusted / divisor;

    i64::try_from(rounded).map_err(|_| DecimalError::Overflow(format!("{qty_raw} * {price_raw}")))
}
