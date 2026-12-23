use crate::domain::accounting::{Direction, EntryLine};
use crate::error::DomainError;
use crate::validator::decimal::parse_decimal_to_minor_units;
use crate::validator::iso20022::is_valid_iban;
use crate::validator::{ValidationDiagnostic, ValidationOutcome};

pub fn validate_swiss_qr_bill(payload: &str) -> Result<ValidationOutcome, DomainError> {
    let normalized = payload.replace("\r\n", "\n");
    let mut lines: Vec<&str> = normalized.split('\n').collect();
    while lines.last().is_some_and(|l| l.is_empty()) && lines.len() > 31 {
        lines.pop();
    }

    if lines.len() < 31 {
        return Err(DomainError::InvalidInput(format!(
            "Swiss QR-bill payload requires at least 31 lines (SPC\\n0200\\n1...), got {}",
            lines.len()
        )));
    }

    let mut diagnostics = Vec::new();
    if lines[0].trim() != "SPC" || lines[1].trim() != "0200" || lines[2].trim() != "1" {
        push_err(
            &mut diagnostics,
            "CH-QR-HDR-01",
            "SwissQR.Header",
            "Swiss QR-bill header must be SPC / 0200 / 1",
        );
    }

    let iban = lines[3].trim().to_ascii_uppercase();
    let is_ch_li = iban.starts_with("CH") || iban.starts_with("LI");
    if !is_ch_li || iban.len() != 21 || !is_valid_iban(&iban) {
        push_err(
            &mut diagnostics,
            "CH-QR-IBAN-01",
            "SwissQR.Creditor.IBAN",
            format!("invalid Swiss/Liechtenstein IBAN '{iban}'"),
        );
    }

    let is_qr_iban = is_ch_li
        && iban.len() == 21
        && iban[4..9]
            .parse::<u32>()
            .map(|iid| (30_000..=31_999).contains(&iid))
            .unwrap_or(false);

    let creditor_name = lines[5].trim();
    if creditor_name.is_empty() {
        push_err(
            &mut diagnostics,
            "CH-QR-CRD-01",
            "SwissQR.Creditor.Name",
            "creditor name is mandatory",
        );
    }

    let amount_raw = lines[18].trim();
    let currency = lines[19].trim().to_ascii_uppercase();
    if currency != "CHF" && currency != "EUR" {
        push_err(
            &mut diagnostics,
            "CH-QR-CUR-01",
            "SwissQR.Currency",
            format!("Swiss QR-bill currency must be CHF or EUR, got '{currency}'"),
        );
    }

    let mut total_cents: i64 = 0;
    if !amount_raw.is_empty() {
        match parse_decimal_to_minor_units(amount_raw, 2) {
            Ok(cents) if cents > 0 => total_cents = cents,
            Ok(cents) => push_err(
                &mut diagnostics,
                "CH-QR-AMT-01",
                "SwissQR.Amount",
                format!("Swiss QR-bill amount must be > 0, got {cents}"),
            ),
            Err(err) => push_err(
                &mut diagnostics,
                "CH-QR-AMT-01",
                "SwissQR.Amount",
                err.to_string(),
            ),
        }
    }

    let ref_type = lines[27].trim().to_ascii_uppercase();
    let reference = lines[28].trim();

    match ref_type.as_str() {
        "QRR" => {
            if !is_qr_iban {
                push_err(
                    &mut diagnostics,
                    "CH-QR-REF-01",
                    "SwissQR.ReferenceType",
                    "QRR reference requires a Swiss QR-IBAN (IID 30000..31999)",
                );
            }
            if !is_valid_qrr_reference(reference) {
                push_err(
                    &mut diagnostics,
                    "CH-QR-REF-01",
                    "SwissQR.Reference",
                    format!("invalid 27-digit QRR Mod-10 recursive reference '{reference}'"),
                );
            }
        }
        "SCOR" => {
            if is_qr_iban {
                push_err(
                    &mut diagnostics,
                    "CH-QR-REF-01",
                    "SwissQR.ReferenceType",
                    "QR-IBAN cannot be paired with SCOR reference; use QRR",
                );
            }
            if !is_valid_iso11649_rf(reference) {
                push_err(
                    &mut diagnostics,
                    "CH-QR-REF-01",
                    "SwissQR.Reference",
                    format!("invalid ISO 11649 RF creditor reference '{reference}'"),
                );
            }
        }
        "NON" => {
            if is_qr_iban {
                push_err(
                    &mut diagnostics,
                    "CH-QR-REF-01",
                    "SwissQR.ReferenceType",
                    "QR-IBAN requires QRR reference, cannot use NON",
                );
            }
            if !reference.is_empty() {
                push_err(
                    &mut diagnostics,
                    "CH-QR-REF-01",
                    "SwissQR.Reference",
                    "reference field must be empty when ReferenceType is NON",
                );
            }
        }
        other => push_err(
            &mut diagnostics,
            "CH-QR-REF-01",
            "SwissQR.ReferenceType",
            format!("invalid ReferenceType '{other}'; expected QRR, SCOR, or NON"),
        ),
    }

    if lines[30].trim() != "EPD" {
        push_err(
            &mut diagnostics,
            "CH-QR-EPD-01",
            "SwissQR.Trailer",
            "Swiss QR-bill trailer line 31 must be 'EPD'",
        );
    }

    let valid = diagnostics.iter().all(|d| d.severity != "ERROR");
    let mut proposed_lines = Vec::new();
    if valid && total_cents > 0 && matches!(currency.as_str(), "CHF" | "EUR") {
        proposed_lines.push(EntryLine {
            account_code: "1020:SwissQRSettlement".to_string(),
            direction: Direction::Debit,
            amount_cents: total_cents,
            currency: currency.clone(),
        });
        proposed_lines.push(EntryLine {
            account_code: "1200:AccountsReceivable".to_string(),
            direction: Direction::Credit,
            amount_cents: total_cents,
            currency: currency.clone(),
        });
    }

    let invoice_id = if !reference.is_empty() {
        reference.to_string()
    } else {
        iban
    };

    Ok(ValidationOutcome {
        valid,
        profile: "swiss_qr_bill".to_string(),
        invoice_id,
        currency,
        total_cents,
        tax_total_cents: 0,
        diagnostics,
        proposed_lines,
    })
}

/// Validates a 27-digit Swiss QRR reference using ISO 7064 Mod 10 recursive check digit.
pub fn is_valid_qrr_reference(raw: &str) -> bool {
    let cleaned: String = raw.chars().filter(|c| !c.is_ascii_whitespace()).collect();
    let bytes = cleaned.as_bytes();
    if bytes.len() != 27 || !bytes.iter().all(|b| b.is_ascii_digit()) {
        return false;
    }
    const TABLE: [u8; 10] = [0, 9, 4, 6, 8, 2, 7, 1, 3, 5];
    let mut carry: usize = 0;
    for &b in &bytes[..26] {
        let d = usize::from(b - b'0');
        carry = usize::from(TABLE[(carry + d) % 10]);
    }
    let expected = (10 - carry) % 10;
    usize::from(bytes[26] - b'0') == expected
}

/// Validates an ISO 11649 creditor reference (`RF` + 2 check digits + 1..21 alphanumeric chars).
pub fn is_valid_iso11649_rf(raw: &str) -> bool {
    let cleaned: String = raw
        .chars()
        .filter(|c| !c.is_ascii_whitespace())
        .collect::<String>()
        .to_ascii_uppercase();
    let bytes = cleaned.as_bytes();
    if bytes.len() < 5 || bytes.len() > 25 {
        return false;
    }
    if !cleaned.starts_with("RF")
        || !bytes[2].is_ascii_digit()
        || !bytes[3].is_ascii_digit()
        || !bytes[4..].iter().all(|b| b.is_ascii_alphanumeric())
    {
        return false;
    }
    let mut rem: u32 = 0;
    for &b in bytes[4..].iter().chain(bytes[..4].iter()) {
        if b.is_ascii_digit() {
            rem = (rem * 10 + u32::from(b - b'0')) % 97;
        } else {
            let val = u32::from(b - b'A') + 10;
            rem = (rem * 100 + val) % 97;
        }
    }
    rem == 1
}

fn push_err(
    diagnostics: &mut Vec<ValidationDiagnostic>,
    rule_id: &'static str,
    field_path: impl Into<String>,
    message: impl Into<String>,
) {
    diagnostics.push(ValidationDiagnostic {
        rule_id: rule_id.to_string(),
        severity: "ERROR".to_string(),
        field_path: field_path.into(),
        message: message.into(),
    });
}
