pub use veriledger_core::validator::{
    InvoiceFixture, InvoiceFormat, InvoiceProfile, ParsedInvoice, ParsedInvoiceLine,
    ParsedTaxSubtotal, ValidationDiagnostic, ValidationOutcome, builtin_fixtures, decimal,
    detect_profile, iso20022, rules, swiss_qr, ubl_json, ubl_xml, usdc_reconcile,
};

use crate::error::LedgerError;

pub fn validate_invoice_payload(
    format: InvoiceFormat,
    requested_profile: InvoiceProfile,
    payload: &str,
) -> Result<ValidationOutcome, LedgerError> {
    veriledger_core::validator::validate_invoice_payload(format, requested_profile, payload)
        .map_err(LedgerError::from)
}
