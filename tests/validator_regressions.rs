use veriledger::validator::{InvoiceFormat, InvoiceProfile, validate_invoice_payload};

#[test]
fn truncated_xml_with_unclosed_root_tag_is_rejected() {
    let truncated =
        include_str!("../fixtures/invoices/peppol_bis3_valid.xml").replace("</Invoice>", "");
    let res = validate_invoice_payload(InvoiceFormat::Xml, InvoiceProfile::Auto, &truncated);
    assert!(
        res.is_err() || matches!(res, Ok(ref out) if !out.valid),
        "truncated XML missing </Invoice> must be rejected as malformed XML, got {res:?}"
    );
}

#[test]
fn party_legal_entity_company_id_does_not_overwrite_tax_scheme_company_id() {
    let with_legal_entity = include_str!("../fixtures/invoices/jp_pint_valid.xml").replace(
        "</cac:PartyTaxScheme>",
        "</cac:PartyTaxScheme>\n      <cac:PartyLegalEntity><cbc:CompanyID>0100-01-999999</cbc:CompanyID></cac:PartyLegalEntity>",
    );
    let outcome =
        validate_invoice_payload(InvoiceFormat::Xml, InvoiceProfile::Auto, &with_legal_entity)
            .expect("valid UBL XML with both PartyTaxScheme and PartyLegalEntity must parse");
    assert!(
        outcome.valid,
        "PartyLegalEntity/CompanyID must not overwrite PartyTaxScheme/CompanyID (JP-PINT-REG-01): {:?}",
        outcome.diagnostics
    );
}
