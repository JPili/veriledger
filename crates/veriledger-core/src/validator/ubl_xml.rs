use quick_xml::events::{BytesStart, Event};
use quick_xml::{Reader, XmlVersion, escape::resolve_predefined_entity};

use crate::error::DomainError;
use crate::validator::{ParsedInvoice, ParsedInvoiceLine, ParsedTaxSubtotal};

pub fn parse_ubl_xml(payload: &str) -> Result<ParsedInvoice, DomainError> {
    let mut reader = Reader::from_str(payload);
    reader.config_mut().trim_text(true);

    let mut invoice = ParsedInvoice::default();
    let mut stack: Vec<String> = Vec::new();
    let mut current_line: Option<ParsedInvoiceLine> = None;
    let mut current_subtotal: Option<ParsedTaxSubtotal> = None;
    let mut text_buf = String::new();
    let mut last_scheme_id: Option<String> = None;
    let mut last_currency_id: Option<String> = None;
    let mut xml_version = XmlVersion::Implicit1_0;

    loop {
        match reader.read_event() {
            Ok(Event::Decl(ref d)) => {
                if let Ok(ver) = d.xml_version() {
                    xml_version = ver;
                }
            }
            Ok(Event::Start(ref e)) => {
                let name = local_tag_name(e);
                capture_attrs(
                    &reader,
                    xml_version,
                    e,
                    &mut last_scheme_id,
                    &mut last_currency_id,
                );
                stack.push(name.clone());
                text_buf.clear();

                if name == "InvoiceLine" {
                    current_line = Some(ParsedInvoiceLine::default());
                } else if name == "TaxSubtotal" {
                    current_subtotal = Some(ParsedTaxSubtotal::default());
                }
            }
            Ok(Event::Empty(ref e)) => {
                let name = local_tag_name(e);
                capture_attrs(
                    &reader,
                    xml_version,
                    e,
                    &mut last_scheme_id,
                    &mut last_currency_id,
                );
                if stack.last().map(|s| s.as_str()) == Some("Party") && name == "EndpointID" {
                    apply_endpoint(&stack, &mut invoice, String::new(), last_scheme_id.take());
                }
                last_scheme_id = None;
                last_currency_id = None;
            }
            Ok(Event::Text(e)) => {
                let txt = e
                    .xml_content(xml_version)
                    .map_err(|err| DomainError::InvalidInput(format!("xml decode error: {err}")))?;
                text_buf.push_str(txt.as_ref());
            }
            Ok(Event::GeneralRef(e)) => {
                if let Some(ch) = e.resolve_char_ref().map_err(|err| {
                    DomainError::InvalidInput(format!("xml char ref error: {err}"))
                })? {
                    text_buf.push(ch);
                } else {
                    let name = e.xml_content(xml_version).map_err(|err| {
                        DomainError::InvalidInput(format!("xml entity decode error: {err}"))
                    })?;
                    if let Some(resolved) = resolve_predefined_entity(&name) {
                        text_buf.push_str(resolved);
                    }
                }
            }
            Ok(Event::End(ref e)) => {
                let name = local_tag_bytes(e.name().as_ref());
                let val = text_buf.trim().to_string();

                if let Some(line) = current_line.as_mut() {
                    apply_line_field(&stack, line, &name, val.clone());
                    if name == "InvoiceLine"
                        && let Some(finished) = current_line.take()
                    {
                        invoice.lines.push(finished);
                    }
                } else if let Some(sub) = current_subtotal.as_mut() {
                    apply_subtotal_field(&stack, sub, &name, val.clone());
                    if name == "TaxSubtotal"
                        && let Some(finished) = current_subtotal.take()
                    {
                        invoice.tax_subtotals.push(finished);
                    }
                } else {
                    apply_header_field(
                        &stack,
                        &mut invoice,
                        &name,
                        val,
                        last_scheme_id.take(),
                        last_currency_id.take(),
                    );
                }

                stack.pop();
                text_buf.clear();
                last_scheme_id = None;
                last_currency_id = None;
            }
            Ok(Event::Eof) => break,
            Err(err) => {
                return Err(DomainError::InvalidInput(format!(
                    "malformed UBL XML at position {}: {err}",
                    reader.error_position()
                )));
            }
            _ => {}
        }
    }

    if !stack.is_empty() {
        return Err(DomainError::InvalidInput(format!(
            "malformed XML: unclosed element(s): {}",
            stack.join(", ")
        )));
    }

    if invoice.invoice_id.is_empty() && invoice.lines.is_empty() && invoice.currency.is_empty() {
        return Err(DomainError::InvalidInput(
            "payload does not contain a recognizable UBL Invoice document".to_string(),
        ));
    }

    Ok(invoice)
}

fn local_tag_name(e: &BytesStart<'_>) -> String {
    local_tag_bytes(e.name().as_ref())
}

fn local_tag_bytes(raw: &[u8]) -> String {
    let full = String::from_utf8_lossy(raw);
    full.rsplit(':').next().unwrap_or(&full).to_string()
}

fn capture_attrs(
    reader: &Reader<&[u8]>,
    xml_version: XmlVersion,
    e: &BytesStart<'_>,
    scheme_id: &mut Option<String>,
    currency_id: &mut Option<String>,
) {
    *scheme_id = None;
    *currency_id = None;
    for attr in e.attributes().flatten() {
        let key = local_tag_bytes(attr.key.as_ref());
        if let Ok(val) = attr.decoded_and_normalized_value(xml_version, reader.decoder()) {
            if key == "schemeID" {
                *scheme_id = Some(val.trim().to_string());
            } else if key == "currencyID" {
                *currency_id = Some(val.trim().to_string());
            }
        }
    }
}

fn apply_endpoint(
    stack: &[String],
    invoice: &mut ParsedInvoice,
    val: String,
    scheme: Option<String>,
) {
    if stack.iter().any(|s| s == "AccountingSupplierParty") {
        if !val.is_empty() {
            invoice.supplier_endpoint_id = Some(val);
        }
        if scheme.is_some() {
            invoice.supplier_endpoint_scheme = scheme;
        }
    } else if stack.iter().any(|s| s == "AccountingCustomerParty") {
        if !val.is_empty() {
            invoice.customer_endpoint_id = Some(val);
        }
        if scheme.is_some() {
            invoice.customer_endpoint_scheme = scheme;
        }
    }
}

fn apply_header_field(
    stack: &[String],
    invoice: &mut ParsedInvoice,
    name: &str,
    val: String,
    scheme: Option<String>,
    _currency: Option<String>,
) {
    let depth = stack.len();
    match name {
        "CustomizationID" if depth == 2 => invoice.customization_id = non_empty(val),
        "ProfileID" if depth == 2 => invoice.profile_id = non_empty(val),
        "ID" if depth == 2 => invoice.invoice_id = val,
        "IssueDate" if depth == 2 => invoice.issue_date = non_empty(val),
        "DocumentCurrencyCode" if depth == 2 => invoice.currency = val,
        "EndpointID" => apply_endpoint(stack, invoice, val, scheme),
        "CompanyID" if stack.iter().any(|s| s == "PartyTaxScheme") => {
            if stack.iter().any(|s| s == "AccountingSupplierParty") {
                invoice.supplier_vat_or_reg_id = non_empty(val);
            } else if stack.iter().any(|s| s == "AccountingCustomerParty") {
                invoice.customer_vat_id = non_empty(val);
            }
        }
        "PaymentMeansCode" if stack.iter().any(|s| s == "PaymentMeans") => {
            invoice.payment_means_code = non_empty(val);
        }
        "TaxAmount"
            if stack.iter().any(|s| s == "TaxTotal")
                && !stack.iter().any(|s| s == "TaxSubtotal") =>
        {
            if invoice.tax_total_raw.is_none() {
                invoice.tax_total_raw = non_empty(val);
            }
        }
        "TaxExclusiveAmount" if stack.iter().any(|s| s == "LegalMonetaryTotal") => {
            invoice.tax_exclusive_raw = non_empty(val);
        }
        "TaxInclusiveAmount" if stack.iter().any(|s| s == "LegalMonetaryTotal") => {
            invoice.tax_inclusive_raw = non_empty(val);
        }
        "PayableAmount" if stack.iter().any(|s| s == "LegalMonetaryTotal") => {
            invoice.payable_amount_raw = non_empty(val);
        }
        _ => {}
    }
}

fn apply_subtotal_field(stack: &[String], sub: &mut ParsedTaxSubtotal, name: &str, val: String) {
    match name {
        "TaxableAmount" => sub.taxable_amount_raw = non_empty(val),
        "TaxAmount" => sub.tax_amount_raw = non_empty(val),
        "ID" if stack.iter().any(|s| s == "TaxCategory")
            && !stack.iter().any(|s| s == "TaxScheme") =>
        {
            sub.category_code = non_empty(val);
        }
        "Percent" if stack.iter().any(|s| s == "TaxCategory") => {
            sub.percent_raw = non_empty(val);
        }
        "TaxExemptionReasonCode" => {
            sub.exemption_reason_code = non_empty(val);
        }
        _ => {}
    }
}

fn apply_line_field(stack: &[String], line: &mut ParsedInvoiceLine, name: &str, val: String) {
    match name {
        "ID" if stack.last().map(|s| s.as_str()) == Some("ID")
            && stack.get(stack.len().saturating_sub(2)).map(|s| s.as_str())
                == Some("InvoiceLine") =>
        {
            line.id = val;
        }
        "InvoicedQuantity" => line.quantity_raw = val,
        "LineExtensionAmount" => line.line_extension_raw = val,
        "PriceAmount" if stack.iter().any(|s| s == "Price") => {
            line.unit_price_raw = val;
        }
        "ID" if stack.iter().any(|s| s == "ClassifiedTaxCategory")
            && !stack.iter().any(|s| s == "TaxScheme") =>
        {
            line.tax_category_code = non_empty(val);
        }
        "Percent" if stack.iter().any(|s| s == "ClassifiedTaxCategory") => {
            line.tax_percent_raw = non_empty(val);
        }
        _ => {}
    }
}

fn non_empty(s: String) -> Option<String> {
    let trimmed = s.trim().to_string();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed)
    }
}
