use serde::Deserialize;

use crate::error::LedgerError;
use crate::validator::{ParsedInvoice, ParsedInvoiceLine, ParsedTaxSubtotal};

#[derive(Debug, Deserialize)]
struct JsonInvoiceDoc {
    customization_id: Option<String>,
    profile_id: Option<String>,
    #[serde(default)]
    invoice_id: String,
    issue_date: Option<String>,
    #[serde(default)]
    currency: String,
    supplier: Option<JsonParty>,
    customer: Option<JsonParty>,
    payment_means_code: Option<String>,
    tax_total: Option<JsonTaxTotal>,
    monetary_total: Option<JsonMonetaryTotal>,
    #[serde(default)]
    lines: Vec<JsonLine>,
}

#[derive(Debug, Deserialize)]
struct JsonParty {
    endpoint_id: Option<String>,
    scheme_id: Option<String>,
    vat_id: Option<String>,
}

#[derive(Debug, Deserialize)]
struct JsonTaxTotal {
    tax_amount: Option<String>,
    #[serde(default)]
    subtotals: Vec<JsonTaxSubtotal>,
}

#[derive(Debug, Deserialize)]
struct JsonTaxSubtotal {
    taxable_amount: Option<String>,
    tax_amount: Option<String>,
    category_code: Option<String>,
    percent: Option<String>,
    exemption_reason_code: Option<String>,
}

#[derive(Debug, Deserialize)]
struct JsonMonetaryTotal {
    tax_exclusive_amount: Option<String>,
    tax_inclusive_amount: Option<String>,
    payable_amount: Option<String>,
}

#[derive(Debug, Deserialize)]
struct JsonLine {
    #[serde(default)]
    id: String,
    #[serde(default)]
    quantity: String,
    #[serde(default)]
    unit_price: String,
    #[serde(default)]
    line_extension_amount: String,
    tax_category_code: Option<String>,
    tax_percent: Option<String>,
}

pub fn parse_ubl_json(payload: &str) -> Result<ParsedInvoice, LedgerError> {
    let doc: JsonInvoiceDoc = serde_json::from_str(payload)
        .map_err(|e| LedgerError::InvalidInput(format!("malformed invoice JSON: {e}")))?;

    let mut invoice = ParsedInvoice {
        customization_id: non_empty(doc.customization_id),
        profile_id: non_empty(doc.profile_id),
        invoice_id: doc.invoice_id.trim().to_string(),
        issue_date: non_empty(doc.issue_date),
        currency: doc.currency.trim().to_string(),
        payment_means_code: non_empty(doc.payment_means_code),
        ..Default::default()
    };

    if let Some(sup) = doc.supplier {
        invoice.supplier_endpoint_id = non_empty(sup.endpoint_id);
        invoice.supplier_endpoint_scheme = non_empty(sup.scheme_id);
        invoice.supplier_vat_or_reg_id = non_empty(sup.vat_id);
    }

    if let Some(cus) = doc.customer {
        invoice.customer_endpoint_id = non_empty(cus.endpoint_id);
        invoice.customer_endpoint_scheme = non_empty(cus.scheme_id);
        invoice.customer_vat_id = non_empty(cus.vat_id);
    }

    if let Some(tt) = doc.tax_total {
        invoice.tax_total_raw = non_empty(tt.tax_amount);
        invoice.tax_subtotals = tt
            .subtotals
            .into_iter()
            .map(|s| ParsedTaxSubtotal {
                taxable_amount_raw: non_empty(s.taxable_amount),
                tax_amount_raw: non_empty(s.tax_amount),
                category_code: non_empty(s.category_code),
                percent_raw: non_empty(s.percent),
                exemption_reason_code: non_empty(s.exemption_reason_code),
            })
            .collect();
    }

    if let Some(mt) = doc.monetary_total {
        invoice.tax_exclusive_raw = non_empty(mt.tax_exclusive_amount);
        invoice.tax_inclusive_raw = non_empty(mt.tax_inclusive_amount);
        invoice.payable_amount_raw = non_empty(mt.payable_amount);
    }

    invoice.lines = doc
        .lines
        .into_iter()
        .map(|l| ParsedInvoiceLine {
            id: l.id,
            quantity_raw: l.quantity,
            unit_price_raw: l.unit_price,
            line_extension_raw: l.line_extension_amount,
            tax_category_code: non_empty(l.tax_category_code),
            tax_percent_raw: non_empty(l.tax_percent),
        })
        .collect();

    Ok(invoice)
}

fn non_empty(opt: Option<String>) -> Option<String> {
    opt.and_then(|s| {
        let t = s.trim().to_string();
        if t.is_empty() { None } else { Some(t) }
    })
}
