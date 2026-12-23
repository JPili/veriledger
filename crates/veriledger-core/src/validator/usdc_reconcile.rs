use alloy_primitives::{Address, B256, U256};
use alloy_sol_types::{SolEvent, sol};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::domain::accounting::{Direction, EntryLine, validate_lines};
use crate::error::DomainError;
use crate::validator::{
    InvoiceFormat, InvoiceProfile, ValidationDiagnostic, validate_invoice_payload,
};

pub const BASE_SEPOLIA_USDC_CONTRACT: &str = "0x036CbD53842c5426634e7929541eC2318f3dCF7e";

sol! {
    event Transfer(address indexed from, address indexed to, uint256 value);
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UsdcTransferLogInput {
    pub tx_hash: String,
    pub block_number: u64,
    #[serde(default)]
    pub contract: Option<String>,
    pub topics: Vec<String>,
    pub data: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DecodedUsdcTransfer {
    pub tx_hash: String,
    pub block_number: u64,
    pub contract: String,
    pub from: String,
    pub to: String,
    pub raw_units: String,
    pub amount_usdc: String,
    pub amount_cents: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReconcileUsdcRequest {
    pub format: String,
    #[serde(default = "default_auto")]
    pub profile: String,
    pub payload: String,
    pub usdc_log: UsdcTransferLogInput,
    #[serde(default)]
    pub fx_rate_micros: Option<u64>,
    #[serde(default)]
    pub ledger_lines: Option<Vec<EntryLine>>,
}

fn default_auto() -> String {
    "auto".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ThreeWayTieOutResult {
    pub matched: bool,
    pub document_valid: bool,
    pub document_profile: String,
    pub document_id: String,
    pub document_currency: String,
    pub document_total_cents: i64,
    pub expected_usd_cents: i64,
    pub usdc_transfer: Option<DecodedUsdcTransfer>,
    pub ledger_balanced: bool,
    pub ledger_lines: Vec<EntryLine>,
    pub tie_out_hash: String,
    pub diagnostics: Vec<ValidationDiagnostic>,
}

pub fn encode_usdc_transfer_log_data(
    from: Address,
    to: Address,
    raw_units: U256,
) -> (Vec<String>, String) {
    let mut t0 = [0u8; 32];
    t0.copy_from_slice(Transfer::SIGNATURE_HASH.as_slice());
    let mut t1 = [0u8; 32];
    t1[12..].copy_from_slice(from.as_slice());
    let mut t2 = [0u8; 32];
    t2[12..].copy_from_slice(to.as_slice());
    let data = raw_units.to_be_bytes::<32>();
    (
        vec![
            format!("0x{}", hex::encode(t0)),
            format!("0x{}", hex::encode(t1)),
            format!("0x{}", hex::encode(t2)),
        ],
        format!("0x{}", hex::encode(data)),
    )
}

pub fn decode_usdc_transfer_log(
    input: &UsdcTransferLogInput,
) -> Result<DecodedUsdcTransfer, DomainError> {
    let mut parsed_topics: Vec<B256> = Vec::with_capacity(input.topics.len());
    for (idx, t) in input.topics.iter().enumerate() {
        let bytes = decode_hex_bytes(t).map_err(|e| {
            DomainError::InvalidInput(format!("invalid topic[{idx}] hex '{t}': {e}"))
        })?;
        if bytes.len() != 32 {
            return Err(DomainError::InvalidInput(format!(
                "topic[{idx}] must be 32 bytes, got {}",
                bytes.len()
            )));
        }
        parsed_topics.push(B256::from_slice(&bytes));
    }

    let data_bytes = decode_hex_bytes(&input.data)
        .map_err(|e| DomainError::InvalidInput(format!("invalid log data hex: {e}")))?;

    let decoded =
        Transfer::decode_raw_log(parsed_topics.iter().copied(), &data_bytes).map_err(|e| {
            DomainError::InvalidInput(format!("ERC-20 Transfer ABI decode failed: {e}"))
        })?;

    let scale = U256::from(10_000u64);
    let (cents_u256, rem) = decoded.value.div_rem(scale);
    if rem != U256::ZERO {
        return Err(DomainError::Validation {
            code: "USDC-PREC-01",
            message: format!(
                "USDC amount {} has sub-cent dust (remainder {} units); expected exact USD cents",
                decoded.value, rem
            ),
        });
    }

    let amount_cents = i64::try_from(cents_u256).map_err(|_| DomainError::IntegerOverflow {
        currency: "USD".to_string(),
    })?;
    if amount_cents <= 0 {
        return Err(DomainError::Validation {
            code: "USDC-AMT-01",
            message: "decoded USDC Transfer value must be > 0".to_string(),
        });
    }

    let usdc_divisor = U256::from(1_000_000u64);
    let (whole, frac) = decoded.value.div_rem(usdc_divisor);
    let amount_usdc = format!("{whole}.{:06}", frac);

    Ok(DecodedUsdcTransfer {
        tx_hash: input.tx_hash.clone(),
        block_number: input.block_number,
        contract: input
            .contract
            .clone()
            .unwrap_or_else(|| BASE_SEPOLIA_USDC_CONTRACT.to_string()),
        from: format!("{:#x}", decoded.from),
        to: format!("{:#x}", decoded.to),
        raw_units: decoded.value.to_string(),
        amount_usdc,
        amount_cents,
    })
}

pub fn reconcile_document_with_usdc(
    req: &ReconcileUsdcRequest,
) -> Result<ThreeWayTieOutResult, DomainError> {
    let fmt = InvoiceFormat::parse(&req.format)?;
    let prof = InvoiceProfile::parse(&req.profile)?;
    let doc = validate_invoice_payload(fmt, prof, &req.payload)?;

    let mut diagnostics = doc.diagnostics.clone();

    let usdc_transfer = match decode_usdc_transfer_log(&req.usdc_log) {
        Ok(t) => Some(t),
        Err(err) => {
            diagnostics.push(ValidationDiagnostic {
                rule_id: err.error_code().to_string(),
                severity: "ERROR".to_string(),
                field_path: "usdc_log".to_string(),
                message: err.to_string(),
            });
            None
        }
    };

    let expected_usd_cents = compute_expected_usd_cents(
        doc.total_cents,
        &doc.currency,
        req.fx_rate_micros,
        &mut diagnostics,
    );

    let ledger_lines = match req.ledger_lines.clone() {
        Some(lines) => lines,
        None => {
            let amt = usdc_transfer
                .as_ref()
                .map(|t| t.amount_cents)
                .unwrap_or(expected_usd_cents)
                .max(0);
            if amt > 0 {
                vec![
                    EntryLine {
                        account_code: "1015:BaseSepoliaUSDC".to_string(),
                        direction: Direction::Debit,
                        amount_cents: amt,
                        currency: "USD".to_string(),
                    },
                    EntryLine {
                        account_code: "1200:AccountsReceivable".to_string(),
                        direction: Direction::Credit,
                        amount_cents: amt,
                        currency: "USD".to_string(),
                    },
                ]
            } else {
                Vec::new()
            }
        }
    };

    let ledger_usd_cents = match validate_lines(&ledger_lines) {
        Ok(totals) => match totals.get("USD") {
            Some(usd) => Some(usd.debit_cents),
            None => {
                diagnostics.push(ValidationDiagnostic {
                    rule_id: "TIEOUT-LEDGER-01".to_string(),
                    severity: "ERROR".to_string(),
                    field_path: "ledger_lines".to_string(),
                    message: "3-way USDC tie-out requires balanced USD ledger lines".to_string(),
                });
                None
            }
        },
        Err(err) => {
            diagnostics.push(ValidationDiagnostic {
                rule_id: err.error_code().to_string(),
                severity: "ERROR".to_string(),
                field_path: "ledger_lines".to_string(),
                message: err.to_string(),
            });
            None
        }
    };

    if let Some(ref transfer) = usdc_transfer
        && doc.valid
        && expected_usd_cents != transfer.amount_cents
    {
        diagnostics.push(ValidationDiagnostic {
            rule_id: "TIEOUT-AMT-01".to_string(),
            severity: "ERROR".to_string(),
            field_path: "usdc_log.value".to_string(),
            message: format!(
                "document expected {} USD cents != decoded USDC Transfer {} USD cents",
                expected_usd_cents, transfer.amount_cents
            ),
        });
    }

    if let (Some(transfer), Some(ledger_cents)) = (&usdc_transfer, ledger_usd_cents)
        && ledger_cents != transfer.amount_cents
    {
        diagnostics.push(ValidationDiagnostic {
            rule_id: "TIEOUT-LEDGER-02".to_string(),
            severity: "ERROR".to_string(),
            field_path: "ledger_lines".to_string(),
            message: format!(
                "ledger USD total ({ledger_cents} cents) != decoded USDC Transfer ({} cents)",
                transfer.amount_cents
            ),
        });
    }

    let ledger_balanced = ledger_usd_cents.is_some();
    let matched = doc.valid
        && usdc_transfer.is_some()
        && ledger_balanced
        && diagnostics.iter().all(|d| d.severity != "ERROR");

    let tie_out_hash = compute_tie_out_hash(
        &doc.profile,
        &doc.invoice_id,
        expected_usd_cents,
        usdc_transfer.as_ref(),
        &ledger_lines,
        matched,
    );

    Ok(ThreeWayTieOutResult {
        matched,
        document_valid: doc.valid,
        document_profile: doc.profile,
        document_id: doc.invoice_id,
        document_currency: doc.currency,
        document_total_cents: doc.total_cents,
        expected_usd_cents,
        usdc_transfer,
        ledger_balanced,
        ledger_lines,
        tie_out_hash,
        diagnostics,
    })
}

fn compute_expected_usd_cents(
    doc_total_minor: i64,
    doc_currency: &str,
    fx_rate_micros: Option<u64>,
    diagnostics: &mut Vec<ValidationDiagnostic>,
) -> i64 {
    let cur = doc_currency.trim().to_ascii_uppercase();
    if cur == "USD" && fx_rate_micros.is_none() {
        return doc_total_minor;
    }
    let Some(rate) = fx_rate_micros else {
        diagnostics.push(ValidationDiagnostic {
            rule_id: "TIEOUT-FX-01".to_string(),
            severity: "ERROR".to_string(),
            field_path: "fx_rate_micros".to_string(),
            message: format!(
                "fx_rate_micros is required to tie non-USD document currency '{cur}' to Base-Sepolia USDC"
            ),
        });
        return 0;
    };

    // Scale 0-decimal currencies (e.g. JPY) to 2-decimal USD cents via * 100
    let scaled_minor = if matches!(cur.as_str(), "JPY" | "KRW" | "VND" | "CLP" | "ISK") {
        (doc_total_minor as i128).saturating_mul(100)
    } else if matches!(cur.as_str(), "BHD" | "JOD" | "KWD" | "OMR" | "TND") {
        (doc_total_minor as i128) / 10
    } else {
        doc_total_minor as i128
    };

    let product = scaled_minor.saturating_mul(rate as i128);
    let rounded = (product + 500_000) / 1_000_000;
    i64::try_from(rounded).unwrap_or(0)
}

fn compute_tie_out_hash(
    profile: &str,
    doc_id: &str,
    expected_usd_cents: i64,
    usdc: Option<&DecodedUsdcTransfer>,
    ledger_lines: &[EntryLine],
    matched: bool,
) -> String {
    let payload = serde_json::json!({
        "profile": profile,
        "doc_id": doc_id,
        "expected_usd_cents": expected_usd_cents,
        "usdc_tx_hash": usdc.map(|u| u.tx_hash.as_str()).unwrap_or(""),
        "usdc_cents": usdc.map(|u| u.amount_cents).unwrap_or(0),
        "ledger_lines": ledger_lines,
        "matched": matched,
    });
    let mut hasher = Sha256::new();
    hasher.update(payload.to_string().as_bytes());
    hex::encode(hasher.finalize())
}

fn decode_hex_bytes(raw: &str) -> Result<Vec<u8>, hex::FromHexError> {
    let trimmed = raw.trim();
    let stripped = trimmed
        .strip_prefix("0x")
        .or_else(|| trimmed.strip_prefix("0X"))
        .unwrap_or(trimmed);
    hex::decode(stripped)
}
