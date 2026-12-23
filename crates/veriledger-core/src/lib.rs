#![allow(unexpected_cfgs)]

pub mod domain;
pub mod error;
pub mod validator;

#[cfg(test)]
mod tests {
    use crate::domain::accounting::{Direction, EntryLine};
    use crate::validator::usdc_reconcile::{
        BASE_SEPOLIA_USDC_CONTRACT, ReconcileUsdcRequest, UsdcTransferLogInput,
        encode_usdc_transfer_log_data, reconcile_document_with_usdc,
    };
    use crate::validator::{InvoiceFormat, InvoiceProfile, validate_invoice_payload};

    #[test]
    fn iso20022_pacs008_valid_and_invalid_rules() {
        let valid_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<Document xmlns="urn:iso:std:iso:20022:tech:xsd:pacs.008.001.08">
  <FIToFICstmrCdtTrf>
    <GrpHdr>
      <MsgId>MSG-001</MsgId>
      <CreDtTm>2026-12-20T10:00:00Z</CreDtTm>
      <NbOfTxs>1</NbOfTxs>
      <CtrlSum>100.00</CtrlSum>
    </GrpHdr>
    <CdtTrfTxInf>
      <PmtId>
        <EndToEndId>E2E-001</EndToEndId>
        <UETR>9b1deb4d-3b7d-4bad-9bdd-2b0d7b3dcb6d</UETR>
      </PmtId>
      <IntrBkSttlmAmt Ccy="CHF">100.00</IntrBkSttlmAmt>
      <DbtrAcct><Id><IBAN>CH9300762011623852957</IBAN></Id></DbtrAcct>
      <CdtrAcct><Id><IBAN>CH9300762011623852957</IBAN></Id></CdtrAcct>
    </CdtTrfTxInf>
  </FIToFICstmrCdtTrf>
</Document>"#;
        let out =
            validate_invoice_payload(InvoiceFormat::Xml, InvoiceProfile::Auto, valid_xml).unwrap();
        assert!(out.valid, "{:?}", out.diagnostics);
        assert_eq!(out.profile, "iso20022_pacs008");
        assert_eq!(out.total_cents, 10_000);

        let bad_iban = valid_xml.replace("CH9300762011623852957", "CH0000762011623852957");
        let bad_out =
            validate_invoice_payload(InvoiceFormat::Xml, InvoiceProfile::Auto, &bad_iban).unwrap();
        assert!(!bad_out.valid);
        assert!(
            bad_out
                .diagnostics
                .iter()
                .any(|d| d.rule_id == "ISO20022-IBAN-01")
        );
    }

    #[test]
    fn swiss_qr_bill_validates_qrr_mod10_and_iban() {
        let valid_qr = [
            "SPC",
            "0200",
            "1",
            "CH4431999123000889012",
            "S",
            "ZuriClear Sandbox GmbH",
            "Bahnhofstrasse",
            "42",
            "8001",
            "Zurich",
            "CH",
            "",
            "",
            "",
            "",
            "",
            "",
            "",
            "1000.00",
            "CHF",
            "S",
            "Helvetia AG",
            "Seefeldstrasse",
            "10",
            "8008",
            "Zurich",
            "CH",
            "QRR",
            "210000000003139471430009017",
            "Invoice 2026-01",
            "EPD",
        ]
        .join("\n");

        let out = validate_invoice_payload(
            InvoiceFormat::QrBill,
            InvoiceProfile::SwissQrBill,
            &valid_qr,
        )
        .unwrap();
        assert!(out.valid, "{:?}", out.diagnostics);
        assert_eq!(out.total_cents, 100_000);
        assert_eq!(out.currency, "CHF");

        let bad_qrr =
            valid_qr.replace("210000000003139471430009017", "210000000003139471430009018");
        let bad_out =
            validate_invoice_payload(InvoiceFormat::QrBill, InvoiceProfile::SwissQrBill, &bad_qrr)
                .unwrap();
        assert!(!bad_out.valid);
        assert!(
            bad_out
                .diagnostics
                .iter()
                .any(|d| d.rule_id == "CH-QR-REF-01")
        );
    }

    #[test]
    fn usdc_three_way_tie_out_rejects_subcent_dust_and_mismatch() {
        let from = "0x1111111111111111111111111111111111111111"
            .parse()
            .unwrap();
        let to = "0x2222222222222222222222222222222222222222"
            .parse()
            .unwrap();
        let (topics, dust_data) =
            encode_usdc_transfer_log_data(from, to, "100000001".parse().unwrap());

        let pacs008 = r#"<?xml version="1.0" encoding="UTF-8"?>
<Document xmlns="urn:iso:std:iso:20022:tech:xsd:pacs.008.001.08">
  <FIToFICstmrCdtTrf>
    <GrpHdr><MsgId>MSG-DUST</MsgId><NbOfTxs>1</NbOfTxs><CtrlSum>100.00</CtrlSum></GrpHdr>
    <CdtTrfTxInf>
      <PmtId><EndToEndId>E2E-DUST</EndToEndId></PmtId>
      <IntrBkSttlmAmt Ccy="USD">100.00</IntrBkSttlmAmt>
      <CdtrAcct><Id><IBAN>CH9300762011623852957</IBAN></Id></CdtrAcct>
    </CdtTrfTxInf>
  </FIToFICstmrCdtTrf>
</Document>"#;

        let res = reconcile_document_with_usdc(&ReconcileUsdcRequest {
            format: "xml".to_string(),
            profile: "iso20022_pacs008".to_string(),
            payload: pacs008.to_string(),
            usdc_log: UsdcTransferLogInput {
                tx_hash: "0x01".to_string(),
                block_number: 1,
                contract: Some(BASE_SEPOLIA_USDC_CONTRACT.to_string()),
                topics,
                data: dust_data,
            },
            fx_rate_micros: None,
            ledger_lines: Some(vec![
                EntryLine {
                    account_code: "1015:BaseSepoliaUSDC".to_string(),
                    direction: Direction::Debit,
                    amount_cents: 10_000,
                    currency: "USD".to_string(),
                },
                EntryLine {
                    account_code: "1200:AccountsReceivable".to_string(),
                    direction: Direction::Credit,
                    amount_cents: 10_000,
                    currency: "USD".to_string(),
                },
            ]),
        })
        .unwrap();
        assert!(!res.matched);
        assert!(res.diagnostics.iter().any(|d| d.rule_id == "USDC-PREC-01"));
    }
}
