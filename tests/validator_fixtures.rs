use veriledger::domain::accounting::validate_lines;
use veriledger::validator::{
    InvoiceFormat, InvoiceProfile, builtin_fixtures, validate_invoice_payload,
};

#[test]
fn all_six_builtin_fixtures_match_expected_outcomes() {
    let fixtures = builtin_fixtures();
    assert_eq!(fixtures.len(), 6);

    for f in fixtures {
        let fmt = InvoiceFormat::parse(f.format).expect("valid fixture format");
        let outcome = validate_invoice_payload(fmt, InvoiceProfile::Auto, f.payload)
            .expect("fixture parses cleanly");

        assert_eq!(
            outcome.valid, f.expected_valid,
            "fixture {} expected valid={}, got diagnostics={:?}",
            f.id, f.expected_valid, outcome.diagnostics
        );
        assert_eq!(
            outcome.profile, f.profile,
            "fixture {} profile auto-detect mismatch",
            f.id
        );

        if outcome.valid {
            assert!(
                !outcome.proposed_lines.is_empty(),
                "valid fixture {} must emit proposed_lines",
                f.id
            );
            assert!(
                outcome.proposed_lines.iter().all(|l| l.amount_cents > 0),
                "fixture {} emitted non-positive proposed line",
                f.id
            );
            validate_lines(&outcome.proposed_lines)
                .expect("proposed_lines must pass double-entry conservation");
        }
    }
}

#[test]
fn eu_vida_reverse_charge_omits_zero_tax_payable_line() {
    let fixtures = builtin_fixtures();
    let f = fixtures
        .iter()
        .find(|x| x.id == "eu_vida_valid")
        .expect("eu_vida_valid fixture");

    let outcome = validate_invoice_payload(InvoiceFormat::Json, InvoiceProfile::Auto, f.payload)
        .expect("valid parse");
    assert!(outcome.valid);
    assert_eq!(outcome.tax_total_cents, 0);
    assert_eq!(outcome.total_cents, 240_000);
    assert_eq!(outcome.proposed_lines.len(), 2);
    assert!(
        outcome
            .proposed_lines
            .iter()
            .all(|l| l.account_code != "TaxPayable")
    );
}

#[test]
fn diagnostic_rule_ids_match_spec_for_invalid_fixtures() {
    let fixtures = builtin_fixtures();

    let peppol_bad = fixtures
        .iter()
        .find(|x| x.id == "peppol_bis3_invalid_tax")
        .expect("peppol_bis3_invalid_tax");
    let res =
        validate_invoice_payload(InvoiceFormat::Xml, InvoiceProfile::Auto, peppol_bad.payload)
            .expect("parse");
    assert!(res.diagnostics.iter().any(|d| d.rule_id == "PEPPOL-TAX-01"));

    let vida_bad = fixtures
        .iter()
        .find(|x| x.id == "eu_vida_missing_vat")
        .expect("eu_vida_missing_vat");
    let res = validate_invoice_payload(InvoiceFormat::Json, InvoiceProfile::Auto, vida_bad.payload)
        .expect("parse");
    assert!(
        res.diagnostics
            .iter()
            .any(|d| d.rule_id == "EU-VIDA-VAT-02")
    );
    assert!(res.diagnostics.iter().any(|d| d.rule_id == "EU-VIDA-EX-01"));

    let jp_bad = fixtures
        .iter()
        .find(|x| x.id == "jp_pint_fractional_jpy")
        .expect("jp_pint_fractional_jpy");
    let res = validate_invoice_payload(InvoiceFormat::Xml, InvoiceProfile::Auto, jp_bad.payload)
        .expect("parse");
    assert!(
        res.diagnostics
            .iter()
            .any(|d| d.rule_id == "JP-PINT-CUR-01")
    );
    assert!(
        res.diagnostics
            .iter()
            .any(|d| d.rule_id == "JP-PINT-REG-01")
    );
}

#[test]
fn jp_pint_auto_detects_short_jp_pint_customization_id() {
    let xml = include_str!("../fixtures/invoices/jp_pint_valid.xml").replace(
        "urn:peppol:pint:billing-1@jp-1",
        "urn:fdc:peppol:jp:pint:billing-1",
    );
    let outcome = validate_invoice_payload(InvoiceFormat::Xml, InvoiceProfile::Auto, &xml)
        .expect("valid parse");
    assert!(outcome.valid);
    assert_eq!(outcome.profile, "jp_pint");
    assert_eq!(outcome.total_cents, 16_400);
    assert_eq!(outcome.tax_total_cents, 1_400);
}

#[test]
fn ehf_3_0_valid_auto_and_explicit_profiles_produce_balanced_nok_lines() {
    let xml = include_str!("../fixtures/invoices/ehf_3_0_valid.xml");
    for profile in [InvoiceProfile::Auto, InvoiceProfile::Ehf30] {
        let outcome = validate_invoice_payload(InvoiceFormat::Xml, profile, xml)
            .expect("ehf_3_0_valid parses cleanly");
        assert!(
            outcome.valid,
            "expected ehf_3_0_valid to pass for {profile:?}: {:?}",
            outcome.diagnostics
        );
        assert_eq!(outcome.profile, "ehf_3_0");
        assert_eq!(outcome.currency, "NOK");
        assert_eq!(outcome.total_cents, 1_500_000);
        assert_eq!(outcome.tax_total_cents, 300_000);
        validate_lines(&outcome.proposed_lines)
            .expect("proposed_lines must satisfy double-entry conservation");
    }
}

#[test]
fn ehf_3_0_invalid_org_and_bad_rates_emit_expected_diagnostics() {
    let bad_org = include_str!("../fixtures/invoices/ehf_3_0_invalid_org.xml");
    for profile in [InvoiceProfile::Auto, InvoiceProfile::Ehf30] {
        let outcome = validate_invoice_payload(InvoiceFormat::Xml, profile, bad_org)
            .expect("ehf_3_0_invalid_org parses cleanly");
        assert!(!outcome.valid);
        assert_eq!(outcome.profile, "ehf_3_0");
        assert!(
            outcome
                .diagnostics
                .iter()
                .any(|d| d.rule_id == "EHF-30-ORG-01")
        );
        assert!(
            outcome
                .diagnostics
                .iter()
                .any(|d| d.rule_id == "EHF-30-MVA-01")
        );
    }

    let bad_rate = include_str!("../fixtures/invoices/ehf_3_0_valid.xml").replace(
        "<cbc:Percent>25</cbc:Percent>",
        "<cbc:Percent>21</cbc:Percent>",
    );
    let rate_out = validate_invoice_payload(InvoiceFormat::Xml, InvoiceProfile::Ehf30, &bad_rate)
        .expect("bad_rate parses");
    assert!(!rate_out.valid);
    assert!(
        rate_out
            .diagnostics
            .iter()
            .any(|d| d.rule_id == "EHF-30-TAX-01")
    );

    let bad_cur = include_str!("../fixtures/invoices/ehf_3_0_valid.xml").replace(
        "<cbc:DocumentCurrencyCode>NOK</cbc:DocumentCurrencyCode>",
        "<cbc:DocumentCurrencyCode>EUR</cbc:DocumentCurrencyCode>",
    );
    let cur_out = validate_invoice_payload(InvoiceFormat::Xml, InvoiceProfile::Ehf30, &bad_cur)
        .expect("bad_cur parses");
    assert!(!cur_out.valid);
    assert!(
        cur_out
            .diagnostics
            .iter()
            .any(|d| d.rule_id == "EHF-30-CUR-01")
    );
}
