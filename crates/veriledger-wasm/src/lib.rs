use serde::Deserialize;
use veriledger_core::domain::LedgerEntry;
use veriledger_core::domain::merkle::{GENESIS_PREV_HASH, compute_entry_hash, verify_entries};
use veriledger_core::validator::usdc_reconcile::{
    ReconcileUsdcRequest, reconcile_document_with_usdc,
};
use veriledger_core::validator::{InvoiceFormat, InvoiceProfile, validate_invoice_payload};
use wasm_bindgen::prelude::*;

#[derive(Deserialize)]
#[serde(untagged)]
enum EntriesInput {
    Array(Vec<LedgerEntry>),
    Wrapped { entries: Vec<LedgerEntry> },
}

#[derive(Deserialize)]
struct ValidateRequest {
    format: String,
    #[serde(default = "default_auto")]
    profile: String,
    payload: String,
}

fn default_auto() -> String {
    "auto".to_string()
}

fn error_json(code: &str, message: &str) -> String {
    serde_json::json!({
        "valid": false,
        "error": {
            "code": code,
            "message": message,
        }
    })
    .to_string()
}

#[wasm_bindgen]
pub fn verify_merkle_chain_json(entries_json: &str) -> String {
    let entries = match serde_json::from_str::<EntriesInput>(entries_json) {
        Ok(EntriesInput::Array(v)) => v,
        Ok(EntriesInput::Wrapped { entries }) => entries,
        Err(err) => return error_json("INVALID_JSON", &format!("invalid entries JSON: {err}")),
    };
    let mut sorted = entries;
    sorted.sort_by_key(|e| e.seq);
    let res = verify_entries(sorted.iter());
    serde_json::to_string(&res).unwrap_or_else(|e| error_json("SERIALIZE_ERROR", &e.to_string()))
}

#[wasm_bindgen]
pub fn validate_invoice_json(request_json: &str) -> String {
    let req: ValidateRequest = match serde_json::from_str(request_json) {
        Ok(r) => r,
        Err(err) => return error_json("INVALID_JSON", &format!("invalid validate request: {err}")),
    };
    let fmt = match InvoiceFormat::parse(&req.format) {
        Ok(f) => f,
        Err(err) => return error_json(err.error_code(), &err.to_string()),
    };
    let prof = match InvoiceProfile::parse(&req.profile) {
        Ok(p) => p,
        Err(err) => return error_json(err.error_code(), &err.to_string()),
    };
    match validate_invoice_payload(fmt, prof, &req.payload) {
        Ok(out) => serde_json::to_string(&out)
            .unwrap_or_else(|e| error_json("SERIALIZE_ERROR", &e.to_string())),
        Err(err) => error_json(err.error_code(), &err.to_string()),
    }
}

#[wasm_bindgen]
pub fn reconcile_iso20022_usdc_json(request_json: &str) -> String {
    let req: ReconcileUsdcRequest = match serde_json::from_str(request_json) {
        Ok(r) => r,
        Err(err) => {
            return error_json(
                "INVALID_JSON",
                &format!("invalid reconcile request JSON: {err}"),
            );
        }
    };
    match reconcile_document_with_usdc(&req) {
        Ok(res) => serde_json::to_string(&res)
            .unwrap_or_else(|e| error_json("SERIALIZE_ERROR", &e.to_string())),
        Err(err) => error_json(err.error_code(), &err.to_string()),
    }
}

#[wasm_bindgen]
pub fn compute_entry_hash_wasm(
    prev_hash: &str,
    seq: u64,
    canonical_json: &str,
    timestamp_utc: &str,
) -> String {
    let prev = if prev_hash.trim().is_empty() {
        GENESIS_PREV_HASH
    } else {
        prev_hash.trim()
    };
    compute_entry_hash(prev, seq, canonical_json, timestamp_utc)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;
    use veriledger_core::domain::accounting::{Direction, EntryLine};
    use veriledger_core::validator::usdc_reconcile::{
        BASE_SEPOLIA_USDC_CONTRACT, encode_usdc_transfer_log_data,
    };

    #[test]
    fn wasm_entry_hash_and_chain_verify_roundtrip() {
        let cj1 = r#"{"currency_totals":{"EUR":{"credit_cents":1000,"debit_cents":1000}},"idempotency_key":"k1","lines":[],"metadata":{},"source_service":"wasm-test"}"#;
        let ts1 = "2026-12-20T00:00:00.000000Z";
        let h1 = compute_entry_hash_wasm(GENESIS_PREV_HASH, 1, cj1, ts1);
        assert_eq!(h1.len(), 64);

        let entries = serde_json::json!([
            {
                "seq": 1,
                "idempotency_key": "k1",
                "source_service": "wasm-test",
                "correlation_id": "c1",
                "prev_hash": GENESIS_PREV_HASH,
                "entry_hash": h1,
                "canonical_json": cj1,
                "timestamp_utc": ts1,
                "lines": [
                    { "account_code": "1000:Cash", "direction": "DEBIT", "amount_cents": 1000, "currency": "EUR" },
                    { "account_code": "4000:Rev", "direction": "CREDIT", "amount_cents": 1000, "currency": "EUR" }
                ],
                "metadata": {}
            }
        ]);
        let res: Value =
            serde_json::from_str(&verify_merkle_chain_json(&entries.to_string())).unwrap();
        assert_eq!(res["valid"], true);
        assert_eq!(res["checked_count"], 1);
    }

    #[test]
    fn wasm_validate_and_reconcile_pacs008_usdc() {
        let pacs008 = r#"<?xml version="1.0" encoding="UTF-8"?>
<Document xmlns="urn:iso:std:iso:20022:tech:xsd:pacs.008.001.08">
  <FIToFICstmrCdtTrf>
    <GrpHdr>
      <MsgId>MSG-PACS008-001</MsgId>
      <CreDtTm>2026-12-20T12:00:00Z</CreDtTm>
      <NbOfTxs>1</NbOfTxs>
      <CtrlSum>250.00</CtrlSum>
    </GrpHdr>
    <CdtTrfTxInf>
      <PmtId>
        <EndToEndId>E2E-SYNTH-2026-001</EndToEndId>
        <UETR>9b1deb4d-3b7d-4bad-9bdd-2b0d7b3dcb6d</UETR>
      </PmtId>
      <IntrBkSttlmAmt Ccy="USD">250.00</IntrBkSttlmAmt>
      <Dbtr><Nm>Synthetic Sender AG</Nm></Dbtr>
      <DbtrAcct><Id><IBAN>CH9300762011623852957</IBAN></Id></DbtrAcct>
      <Cdtr><Nm>Synthetic Receiver GmbH</Nm></Cdtr>
      <CdtrAcct><Id><IBAN>CH9300762011623852957</IBAN></Id></CdtrAcct>
    </CdtTrfTxInf>
  </FIToFICstmrCdtTrf>
</Document>"#;

        let val_req = serde_json::json!({
            "format": "xml",
            "profile": "iso20022_pacs008",
            "payload": pacs008,
        });
        let val_res: Value =
            serde_json::from_str(&validate_invoice_json(&val_req.to_string())).unwrap();
        assert_eq!(val_res["valid"], true);
        assert_eq!(val_res["total_cents"], 25_000);

        let from_addr = "0x1111111111111111111111111111111111111111"
            .parse()
            .unwrap();
        let to_addr = "0x2222222222222222222222222222222222222222"
            .parse()
            .unwrap();
        let raw_units = "250000000".parse().unwrap(); // 250.000000 USDC
        let (topics, data) = encode_usdc_transfer_log_data(from_addr, to_addr, raw_units);

        let tie_req = serde_json::json!({
            "format": "xml",
            "profile": "iso20022_pacs008",
            "payload": pacs008,
            "usdc_log": {
                "tx_hash": "0xaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
                "block_number": 19000042,
                "contract": BASE_SEPOLIA_USDC_CONTRACT,
                "topics": topics,
                "data": data
            },
            "ledger_lines": [
                EntryLine {
                    account_code: "1015:BaseSepoliaUSDC".to_string(),
                    direction: Direction::Debit,
                    amount_cents: 25_000,
                    currency: "USD".to_string(),
                },
                EntryLine {
                    account_code: "1200:AccountsReceivable".to_string(),
                    direction: Direction::Credit,
                    amount_cents: 25_000,
                    currency: "USD".to_string(),
                }
            ]
        });
        let tie_res: Value =
            serde_json::from_str(&reconcile_iso20022_usdc_json(&tie_req.to_string())).unwrap();
        assert_eq!(tie_res["matched"], true);
        assert_eq!(tie_res["usdc_transfer"]["amount_usdc"], "250.000000");
        assert_eq!(tie_res["usdc_transfer"]["amount_cents"], 25_000);
    }
}
