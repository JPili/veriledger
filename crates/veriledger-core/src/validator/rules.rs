use crate::domain::accounting::{Direction, EntryLine};
use crate::validator::decimal::{
    DecimalError, minor_units_for_currency, multiply_qty_price, parse_decimal_to_minor_units,
    parse_rate_bps,
};
use crate::validator::{InvoiceProfile, ParsedInvoice, ValidationDiagnostic};

pub struct EvaluatedInvoice {
    pub valid: bool,
    pub profile: InvoiceProfile,
    pub invoice_id: String,
    pub currency: String,
    pub total_cents: i64,
    pub tax_total_cents: i64,
    pub diagnostics: Vec<ValidationDiagnostic>,
    pub proposed_lines: Vec<EntryLine>,
}

pub fn evaluate_invoice(invoice: &ParsedInvoice, profile: InvoiceProfile) -> EvaluatedInvoice {
    let mut diagnostics = Vec::new();

    if invoice.invoice_id.trim().is_empty() {
        push_err(
            &mut diagnostics,
            "PEPPOL-ID-01",
            "Invoice.ID",
            "Invoice ID is mandatory",
        );
    }

    let currency = invoice.currency.trim().to_ascii_uppercase();
    let decimals = match minor_units_for_currency(&currency) {
        Some(d) => d,
        None => {
            push_err(
                &mut diagnostics,
                "PEPPOL-CUR-01",
                "Invoice.DocumentCurrencyCode",
                format!(
                    "unsupported or invalid ISO 4217 currency '{}'",
                    invoice.currency
                ),
            );
            2
        }
    };

    if invoice.supplier_endpoint_id.is_none() || invoice.supplier_endpoint_scheme.is_none() {
        push_err(
            &mut diagnostics,
            "PEPPOL-SUP-01",
            "AccountingSupplierParty.Party.EndpointID",
            "Supplier EndpointID and EAS schemeID are mandatory",
        );
    }
    if invoice.customer_endpoint_id.is_none() || invoice.customer_endpoint_scheme.is_none() {
        push_err(
            &mut diagnostics,
            "PEPPOL-CUS-01",
            "AccountingCustomerParty.Party.EndpointID",
            "Customer EndpointID and EAS schemeID are mandatory",
        );
    }

    // Line-item integer reconciliation
    let mut line_sum_cents: i64 = 0;
    if invoice.lines.is_empty() {
        push_err(
            &mut diagnostics,
            "PEPPOL-LINE-01",
            "Invoice.InvoiceLine",
            "at least one InvoiceLine is required",
        );
    }

    for (idx, line) in invoice.lines.iter().enumerate() {
        let field = format!("InvoiceLine[{}]", idx + 1);
        let expected_ext = multiply_qty_price(&line.quantity_raw, &line.unit_price_raw, decimals);
        let actual_ext = parse_decimal_to_minor_units(&line.line_extension_raw, decimals);

        match (expected_ext, actual_ext) {
            (Ok(exp), Ok(act)) => {
                if exp != act {
                    push_err(
                        &mut diagnostics,
                        "PEPPOL-LINE-01",
                        format!("{field}.LineExtensionAmount"),
                        format!(
                            "line quantity * price ({exp}) != LineExtensionAmount ({act}) in minor units"
                        ),
                    );
                }
                match line_sum_cents.checked_add(act) {
                    Some(sum) => line_sum_cents = sum,
                    None => push_err(
                        &mut diagnostics,
                        "PEPPOL-SUM-01",
                        format!("{field}.LineExtensionAmount"),
                        "integer overflow summing invoice lines",
                    ),
                }
            }
            (Err(err), _) | (_, Err(err)) => {
                let code = if profile == InvoiceProfile::JpPint
                    && matches!(err, DecimalError::PrecisionMismatch { .. })
                {
                    "JP-PINT-CUR-01"
                } else {
                    "PEPPOL-LINE-01"
                };
                push_err(&mut diagnostics, code, field, err.to_string());
            }
        }
    }

    let tax_excl = parse_amount_field(
        invoice.tax_exclusive_raw.as_deref(),
        decimals,
        profile,
        "LegalMonetaryTotal.TaxExclusiveAmount",
        &mut diagnostics,
    );
    let tax_total = parse_amount_field(
        invoice.tax_total_raw.as_deref(),
        decimals,
        profile,
        "TaxTotal.TaxAmount",
        &mut diagnostics,
    );
    let tax_incl = parse_amount_field(
        invoice.tax_inclusive_raw.as_deref(),
        decimals,
        profile,
        "LegalMonetaryTotal.TaxInclusiveAmount",
        &mut diagnostics,
    );
    let payable = parse_amount_field(
        invoice.payable_amount_raw.as_deref(),
        decimals,
        profile,
        "LegalMonetaryTotal.PayableAmount",
        &mut diagnostics,
    );

    if let Some(te) = tax_excl
        && te != line_sum_cents
    {
        push_err(
            &mut diagnostics,
            "PEPPOL-SUM-01",
            "LegalMonetaryTotal.TaxExclusiveAmount",
            format!("sum of InvoiceLine amounts ({line_sum_cents}) != TaxExclusiveAmount ({te})"),
        );
    }

    if let (Some(te), Some(tt), Some(ti), Some(pay)) = (tax_excl, tax_total, tax_incl, payable) {
        match te.checked_add(tt) {
            Some(expected_incl) => {
                if expected_incl != ti || ti != pay {
                    push_err(
                        &mut diagnostics,
                        "PEPPOL-TAX-01",
                        "LegalMonetaryTotal.TaxInclusiveAmount",
                        format!(
                            "TaxExclusiveAmount ({te}) + TaxAmount ({tt}) = {expected_incl}, got TaxInclusiveAmount={ti} PayableAmount={pay}"
                        ),
                    );
                }
            }
            None => push_err(
                &mut diagnostics,
                "PEPPOL-TAX-01",
                "LegalMonetaryTotal.TaxInclusiveAmount",
                "integer overflow computing TaxExclusiveAmount + TaxAmount",
            ),
        }
    }

    // Profile-specific rules
    match profile {
        InvoiceProfile::PeppolBis3 => {}
        InvoiceProfile::EuVida => evaluate_eu_vida(invoice, &mut diagnostics),
        InvoiceProfile::JpPint => evaluate_jp_pint(invoice, &currency, &mut diagnostics),
        InvoiceProfile::Ehf30 => evaluate_ehf_3_0(invoice, &currency, &mut diagnostics),
        InvoiceProfile::Auto | InvoiceProfile::Iso20022Pacs008 | InvoiceProfile::SwissQrBill => {}
    }

    let valid = diagnostics.iter().all(|d| d.severity != "ERROR");
    let total_cents = payable.or(tax_incl).unwrap_or(0);
    let tax_total_cents = tax_total.unwrap_or(0);
    let tax_excl_cents = tax_excl.unwrap_or(0);

    let mut proposed_lines = Vec::new();
    if valid && total_cents > 0 && minor_units_for_currency(&currency).is_some() {
        proposed_lines.push(EntryLine {
            account_code: "AccountsReceivable".to_string(),
            direction: Direction::Debit,
            amount_cents: total_cents,
            currency: currency.clone(),
        });
        if tax_excl_cents > 0 {
            proposed_lines.push(EntryLine {
                account_code: "Revenue".to_string(),
                direction: Direction::Credit,
                amount_cents: tax_excl_cents,
                currency: currency.clone(),
            });
        }
        if tax_total_cents > 0 {
            proposed_lines.push(EntryLine {
                account_code: "TaxPayable".to_string(),
                direction: Direction::Credit,
                amount_cents: tax_total_cents,
                currency: currency.clone(),
            });
        }
    }

    EvaluatedInvoice {
        valid,
        profile,
        invoice_id: invoice.invoice_id.clone(),
        currency,
        total_cents,
        tax_total_cents,
        diagnostics,
        proposed_lines,
    }
}

fn parse_amount_field(
    raw: Option<&str>,
    decimals: u32,
    profile: InvoiceProfile,
    field_path: &str,
    diagnostics: &mut Vec<ValidationDiagnostic>,
) -> Option<i64> {
    let Some(s) = raw else {
        push_err(
            diagnostics,
            "PEPPOL-TAX-01",
            field_path,
            format!("missing mandatory monetary field '{field_path}'"),
        );
        return None;
    };

    match parse_decimal_to_minor_units(s, decimals) {
        Ok(v) => Some(v),
        Err(err) => {
            let code = if profile == InvoiceProfile::JpPint
                && matches!(err, DecimalError::PrecisionMismatch { .. })
            {
                "JP-PINT-CUR-01"
            } else {
                "PEPPOL-TAX-01"
            };
            push_err(diagnostics, code, field_path, err.to_string());
            None
        }
    }
}

fn evaluate_eu_vida(invoice: &ParsedInvoice, diagnostics: &mut Vec<ValidationDiagnostic>) {
    if !invoice
        .supplier_vat_or_reg_id
        .as_deref()
        .is_some_and(is_valid_eu_vat)
    {
        push_err(
            diagnostics,
            "EU-VIDA-VAT-01",
            "AccountingSupplierParty.VAT",
            "valid seller EU VAT ID (^[A-Z]{2}[A-Za-z0-9]{2,12}$) is mandatory under EU ViDA DRR",
        );
    }
    if !invoice
        .customer_vat_id
        .as_deref()
        .is_some_and(is_valid_eu_vat)
    {
        push_err(
            diagnostics,
            "EU-VIDA-VAT-02",
            "AccountingCustomerParty.VAT",
            "valid buyer EU VAT ID (^[A-Z]{2}[A-Za-z0-9]{2,12}$) is mandatory under EU ViDA DRR",
        );
    }
    if invoice
        .payment_means_code
        .as_deref()
        .map(|s| s.trim().is_empty())
        .unwrap_or(true)
    {
        push_err(
            diagnostics,
            "EU-VIDA-PAY-01",
            "PaymentMeans.PaymentMeansCode",
            "PaymentMeansCode is required for EU ViDA digital reporting",
        );
    }

    for (idx, sub) in invoice.tax_subtotals.iter().enumerate() {
        let path = format!("TaxTotal.TaxSubtotal[{}]", idx + 1);
        match sub.category_code.as_deref() {
            Some(cat) if matches!(cat, "S" | "AE" | "K" | "E" | "Z") => {
                if matches!(cat, "AE" | "K" | "E" | "Z")
                    && sub
                        .exemption_reason_code
                        .as_deref()
                        .map(|s| s.trim().is_empty())
                        .unwrap_or(true)
                {
                    push_err(
                        diagnostics,
                        "EU-VIDA-EX-01",
                        format!("{path}.TaxExemptionReasonCode"),
                        format!("TaxExemptionReasonCode is mandatory for VAT category '{cat}'"),
                    );
                }
            }
            other => {
                push_err(
                    diagnostics,
                    "EU-VIDA-CAT-01",
                    format!("{path}.TaxCategory"),
                    format!("invalid EU ViDA VAT category '{other:?}'; expected S, AE, K, E, or Z"),
                );
            }
        }
    }
}

fn evaluate_jp_pint(
    invoice: &ParsedInvoice,
    currency: &str,
    diagnostics: &mut Vec<ValidationDiagnostic>,
) {
    if currency != "JPY" {
        push_err(
            diagnostics,
            "JP-PINT-CUR-01",
            "Invoice.DocumentCurrencyCode",
            format!("JP-PINT requires JPY currency with 0 decimal places, got '{currency}'"),
        );
    }

    if !invoice
        .supplier_vat_or_reg_id
        .as_deref()
        .is_some_and(is_valid_jp_issuer_id)
    {
        push_err(
            diagnostics,
            "JP-PINT-REG-01",
            "AccountingSupplierParty.CompanyID",
            "JP-PINT Qualified Invoice Issuer ID must match ^T[0-9]{13}$",
        );
    }

    for (idx, sub) in invoice.tax_subtotals.iter().enumerate() {
        let path = format!("TaxTotal.TaxSubtotal[{}].TaxCategory.Percent", idx + 1);
        match sub.percent_raw.as_deref().map(parse_rate_bps) {
            Some(Ok(1000)) | Some(Ok(800)) => {}
            Some(Ok(0)) if matches!(sub.category_code.as_deref(), Some("E" | "Z")) => {}
            Some(Ok(bps)) => {
                push_err(
                    diagnostics,
                    "JP-PINT-TAX-01",
                    path,
                    format!(
                        "JP-PINT consumption tax rate must be 10% or 8% (got {} bps)",
                        bps
                    ),
                );
            }
            _ => {
                push_err(
                    diagnostics,
                    "JP-PINT-TAX-01",
                    path,
                    "JP-PINT tax rate (10% or 8%) is required",
                );
            }
        }
    }
}

fn evaluate_ehf_3_0(
    invoice: &ParsedInvoice,
    currency: &str,
    diagnostics: &mut Vec<ValidationDiagnostic>,
) {
    if currency != "NOK" {
        push_err(
            diagnostics,
            "EHF-30-CUR-01",
            "Invoice.DocumentCurrencyCode",
            format!(
                "Norwegian EHF 3.0 requires NOK currency with 2 decimal places, got '{currency}'"
            ),
        );
    }

    let valid_org = invoice.supplier_endpoint_scheme.as_deref() == Some("0192")
        && invoice
            .supplier_endpoint_id
            .as_deref()
            .is_some_and(is_valid_norwegian_org_nr);
    if !valid_org {
        push_err(
            diagnostics,
            "EHF-30-ORG-01",
            "AccountingSupplierParty.Party.EndpointID",
            "Norwegian EHF 3.0 supplier EndpointID requires schemeID=\"0192\" and a Mod11-valid 9-digit organization number",
        );
    }

    let requires_mva = invoice.tax_subtotals.iter().any(|sub| {
        sub.category_code.as_deref() == Some("S")
            || sub
                .percent_raw
                .as_deref()
                .and_then(|p| parse_rate_bps(p).ok())
                .is_some_and(|bps| bps > 0)
    });
    if requires_mva
        && !invoice
            .supplier_vat_or_reg_id
            .as_deref()
            .is_some_and(is_valid_norwegian_mva_id)
    {
        push_err(
            diagnostics,
            "EHF-30-MVA-01",
            "AccountingSupplierParty.PartyTaxScheme.CompanyID",
            "Norwegian EHF 3.0 VAT-registered supplier CompanyID must match ^NO[0-9]{9}MVA$ with a Mod11-valid organization number",
        );
    }

    for (idx, sub) in invoice.tax_subtotals.iter().enumerate() {
        let path = format!("TaxTotal.TaxSubtotal[{}].TaxCategory.Percent", idx + 1);
        match sub.percent_raw.as_deref().map(parse_rate_bps) {
            Some(Ok(2500)) | Some(Ok(1500)) | Some(Ok(1200)) => {}
            Some(Ok(0)) if matches!(sub.category_code.as_deref(), Some("E" | "Z" | "AE" | "K")) => {
            }
            Some(Ok(bps)) => {
                push_err(
                    diagnostics,
                    "EHF-30-TAX-01",
                    path,
                    format!(
                        "Norwegian EHF 3.0 MVA rate must be 25%, 15%, 12%, or 0% (E/Z/AE/K) (got {} bps)",
                        bps
                    ),
                );
            }
            _ => {
                push_err(
                    diagnostics,
                    "EHF-30-TAX-01",
                    path,
                    "Norwegian EHF 3.0 MVA rate (25%, 15%, 12%, or 0%) is required",
                );
            }
        }
    }
}

fn is_valid_norwegian_org_nr(raw: &str) -> bool {
    let bytes = raw.trim().as_bytes();
    if bytes.len() != 9 || !bytes.iter().all(|b| b.is_ascii_digit()) {
        return false;
    }
    const WEIGHTS: [u32; 8] = [3, 2, 7, 6, 5, 4, 3, 2];
    let sum: u32 = bytes[..8]
        .iter()
        .zip(WEIGHTS.iter())
        .map(|(b, w)| u32::from(b - b'0') * w)
        .sum();
    let rem = sum % 11;
    if rem == 1 {
        return false;
    }
    let expected = if rem == 0 { 0 } else { 11 - rem };
    u32::from(bytes[8] - b'0') == expected
}

fn is_valid_norwegian_mva_id(raw: &str) -> bool {
    let trimmed = raw.trim();
    let Some(rest) = trimmed.strip_prefix("NO") else {
        return false;
    };
    let Some(org_nr) = rest.strip_suffix("MVA") else {
        return false;
    };
    is_valid_norwegian_org_nr(org_nr)
}

fn is_valid_eu_vat(vat: &str) -> bool {
    let bytes = vat.trim().as_bytes();
    if bytes.len() < 4 || bytes.len() > 14 {
        return false;
    }
    bytes[0].is_ascii_uppercase()
        && bytes[1].is_ascii_uppercase()
        && bytes[2..].iter().all(|b| b.is_ascii_alphanumeric())
}

fn is_valid_jp_issuer_id(id: &str) -> bool {
    let bytes = id.trim().as_bytes();
    bytes.len() == 14 && bytes[0] == b'T' && bytes[1..].iter().all(|b| b.is_ascii_digit())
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
