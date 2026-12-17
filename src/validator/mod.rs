pub mod decimal;
pub mod rules;
pub mod ubl_json;
pub mod ubl_xml;

use serde::{Deserialize, Serialize};

use crate::domain::accounting::EntryLine;
use crate::error::LedgerError;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InvoiceFormat {
    Xml,
    Json,
}

impl InvoiceFormat {
    pub fn parse(raw: &str) -> Result<Self, LedgerError> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "xml" => Ok(Self::Xml),
            "json" => Ok(Self::Json),
            other => Err(LedgerError::InvalidInput(format!(
                "unsupported invoice format '{other}'; expected 'xml' or 'json'"
            ))),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InvoiceProfile {
    Auto,
    PeppolBis3,
    EuVida,
    JpPint,
}

impl InvoiceProfile {
    pub fn parse(raw: &str) -> Result<Self, LedgerError> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "" | "auto" => Ok(Self::Auto),
            "peppol_bis_3" | "peppol-bis-3" | "peppol" => Ok(Self::PeppolBis3),
            "eu_vida" | "eu-vida" | "vida" => Ok(Self::EuVida),
            "jp_pint" | "jp-pint" | "pint" => Ok(Self::JpPint),
            other => Err(LedgerError::InvalidInput(format!(
                "unsupported profile '{other}'; expected auto, peppol_bis_3, eu_vida, or jp_pint"
            ))),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::PeppolBis3 => "peppol_bis_3",
            Self::EuVida => "eu_vida",
            Self::JpPint => "jp_pint",
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct ParsedInvoice {
    pub customization_id: Option<String>,
    pub profile_id: Option<String>,
    pub invoice_id: String,
    pub issue_date: Option<String>,
    pub currency: String,
    pub supplier_endpoint_id: Option<String>,
    pub supplier_endpoint_scheme: Option<String>,
    pub supplier_vat_or_reg_id: Option<String>,
    pub customer_endpoint_id: Option<String>,
    pub customer_endpoint_scheme: Option<String>,
    pub customer_vat_id: Option<String>,
    pub payment_means_code: Option<String>,
    pub tax_subtotals: Vec<ParsedTaxSubtotal>,
    pub tax_total_raw: Option<String>,
    pub tax_exclusive_raw: Option<String>,
    pub tax_inclusive_raw: Option<String>,
    pub payable_amount_raw: Option<String>,
    pub lines: Vec<ParsedInvoiceLine>,
}

#[derive(Debug, Clone, Default)]
pub struct ParsedTaxSubtotal {
    pub taxable_amount_raw: Option<String>,
    pub tax_amount_raw: Option<String>,
    pub category_code: Option<String>,
    pub percent_raw: Option<String>,
    pub exemption_reason_code: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct ParsedInvoiceLine {
    pub id: String,
    pub quantity_raw: String,
    pub unit_price_raw: String,
    pub line_extension_raw: String,
    pub tax_category_code: Option<String>,
    pub tax_percent_raw: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ValidationDiagnostic {
    pub rule_id: String,
    pub severity: String,
    pub field_path: String,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ValidationOutcome {
    pub valid: bool,
    pub profile: String,
    pub invoice_id: String,
    pub currency: String,
    pub total_cents: i64,
    pub tax_total_cents: i64,
    pub diagnostics: Vec<ValidationDiagnostic>,
    pub proposed_lines: Vec<EntryLine>,
}

#[derive(Debug, Clone, Serialize)]
pub struct InvoiceFixture {
    pub id: &'static str,
    pub title: &'static str,
    pub format: &'static str,
    pub profile: &'static str,
    pub expected_valid: bool,
    pub description: &'static str,
    pub payload: &'static str,
}

pub fn builtin_fixtures() -> Vec<InvoiceFixture> {
    vec![
        InvoiceFixture {
            id: "peppol_bis3_valid",
            title: "Peppol BIS 3.0 Valid (EUR 21% VAT)",
            format: "xml",
            profile: "peppol_bis_3",
            expected_valid: true,
            description: "Synthetic Nordic/EU B2B invoice with 2 lines and 21% VAT.",
            payload: include_str!("../../fixtures/invoices/peppol_bis3_valid.xml"),
        },
        InvoiceFixture {
            id: "peppol_bis3_invalid_tax",
            title: "Peppol BIS 3.0 Invalid Tax Reconciliation",
            format: "xml",
            profile: "peppol_bis_3",
            expected_valid: false,
            description: "Deliberate TaxInclusiveAmount mismatch for diagnostic testing.",
            payload: include_str!("../../fixtures/invoices/peppol_bis3_invalid_tax.xml"),
        },
        InvoiceFixture {
            id: "eu_vida_valid",
            title: "EU ViDA Valid Intra-EU Reverse Charge (JSON)",
            format: "json",
            profile: "eu_vida",
            expected_valid: true,
            description: "Intra-EU reverse-charge (AE) invoice with TaxExemptionReasonCode and 0 tax.",
            payload: include_str!("../../fixtures/invoices/eu_vida_valid.json"),
        },
        InvoiceFixture {
            id: "eu_vida_missing_vat",
            title: "EU ViDA Missing Buyer VAT & Exemption Code",
            format: "json",
            profile: "eu_vida",
            expected_valid: false,
            description: "Fails EU-VIDA-VAT-02 and EU-VIDA-EX-01.",
            payload: include_str!("../../fixtures/invoices/eu_vida_missing_vat.json"),
        },
        InvoiceFixture {
            id: "jp_pint_valid",
            title: "JP-PINT Valid Mixed 10% + 8% JPY Invoice",
            format: "xml",
            profile: "jp_pint",
            expected_valid: true,
            description: "Qualified Invoice Issuer T1234567890123 with 10% and 8% JPY tax lines.",
            payload: include_str!("../../fixtures/invoices/jp_pint_valid.xml"),
        },
        InvoiceFixture {
            id: "jp_pint_fractional_jpy",
            title: "JP-PINT Invalid Fractional JPY & Issuer ID",
            format: "xml",
            profile: "jp_pint",
            expected_valid: false,
            description: "Fails JP-PINT-CUR-01 (.50 fractional yen) and JP-PINT-REG-01.",
            payload: include_str!("../../fixtures/invoices/jp_pint_fractional_jpy.xml"),
        },
    ]
}

pub fn detect_profile(parsed: &ParsedInvoice, requested: InvoiceProfile) -> InvoiceProfile {
    if requested != InvoiceProfile::Auto {
        return requested;
    }
    let cust = parsed
        .customization_id
        .as_deref()
        .unwrap_or_default()
        .to_ascii_lowercase();
    let prof = parsed
        .profile_id
        .as_deref()
        .unwrap_or_default()
        .to_ascii_lowercase();

    if cust.contains("urn:peppol:pint:billing-1@jp-1") || cust.contains("jp:pint") {
        InvoiceProfile::JpPint
    } else if cust.contains("vida") || prof.contains("vida") {
        InvoiceProfile::EuVida
    } else {
        InvoiceProfile::PeppolBis3
    }
}

pub fn validate_invoice_payload(
    format: InvoiceFormat,
    requested_profile: InvoiceProfile,
    payload: &str,
) -> Result<ValidationOutcome, LedgerError> {
    let parsed = match format {
        InvoiceFormat::Xml => ubl_xml::parse_ubl_xml(payload)?,
        InvoiceFormat::Json => ubl_json::parse_ubl_json(payload)?,
    };

    let resolved = detect_profile(&parsed, requested_profile);
    let evaluated = rules::evaluate_invoice(&parsed, resolved);

    Ok(ValidationOutcome {
        valid: evaluated.valid,
        profile: evaluated.profile.as_str().to_string(),
        invoice_id: evaluated.invoice_id,
        currency: evaluated.currency,
        total_cents: evaluated.total_cents,
        tax_total_cents: evaluated.tax_total_cents,
        diagnostics: evaluated.diagnostics,
        proposed_lines: evaluated.proposed_lines,
    })
}
