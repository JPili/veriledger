use quick_xml::events::{BytesStart, Event};
use quick_xml::{Reader, XmlVersion, escape::resolve_predefined_entity};

use crate::domain::accounting::{Direction, EntryLine};
use crate::error::DomainError;
use crate::validator::decimal::{minor_units_for_currency, parse_decimal_to_minor_units};
use crate::validator::{ValidationDiagnostic, ValidationOutcome};

#[derive(Debug, Clone, Default)]
pub struct ParsedPacs008 {
    pub msg_id: String,
    pub cre_dt_tm: Option<String>,
    pub nb_of_txs: Option<String>,
    pub ctrl_sum: Option<String>,
    pub sttlm_mtd: Option<String>,
    pub txs: Vec<ParsedPacs008Tx>,
}

#[derive(Debug, Clone, Default)]
pub struct ParsedPacs008Tx {
    pub instr_id: Option<String>,
    pub end_to_end_id: String,
    pub uetr: Option<String>,
    pub amount_raw: String,
    pub currency: String,
    pub dbtr_name: Option<String>,
    pub dbtr_iban: Option<String>,
    pub dbtr_bic: Option<String>,
    pub cdtr_name: Option<String>,
    pub cdtr_iban: Option<String>,
    pub cdtr_bic: Option<String>,
    pub remittance_info: Option<String>,
}

pub fn parse_pacs008_xml(payload: &str) -> Result<ParsedPacs008, DomainError> {
    let mut reader = Reader::from_str(payload);
    reader.config_mut().trim_text(true);

    let mut doc = ParsedPacs008::default();
    let mut stack: Vec<String> = Vec::new();
    let mut current_tx: Option<ParsedPacs008Tx> = None;
    let mut text_buf = String::new();
    let mut last_ccy: Option<String> = None;
    let mut xml_version = XmlVersion::Implicit1_0;
    let mut saw_pacs008_root = false;

    loop {
        match reader.read_event() {
            Ok(Event::Decl(ref d)) => {
                if let Ok(ver) = d.xml_version() {
                    xml_version = ver;
                }
            }
            Ok(Event::Start(ref e)) => {
                let name = local_tag_name(e);
                last_ccy = extract_ccy_attr(&reader, xml_version, e);
                stack.push(name.clone());
                text_buf.clear();

                if name == "FIToFICstmrCdtTrf" {
                    saw_pacs008_root = true;
                } else if name == "CdtTrfTxInf" {
                    current_tx = Some(ParsedPacs008Tx::default());
                }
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

                if let Some(tx) = current_tx.as_mut() {
                    apply_tx_field(&stack, tx, &name, val, last_ccy.take());
                    if name == "CdtTrfTxInf"
                        && let Some(finished) = current_tx.take()
                    {
                        doc.txs.push(finished);
                    }
                } else if stack.iter().any(|s| s == "GrpHdr") {
                    match name.as_str() {
                        "MsgId" => doc.msg_id = val,
                        "CreDtTm" => doc.cre_dt_tm = non_empty(val),
                        "NbOfTxs" => doc.nb_of_txs = non_empty(val),
                        "CtrlSum" => doc.ctrl_sum = non_empty(val),
                        "SttlmMtd" => doc.sttlm_mtd = non_empty(val),
                        _ => {}
                    }
                }

                stack.pop();
                text_buf.clear();
                last_ccy = None;
            }
            Ok(Event::Eof) => break,
            Err(err) => {
                return Err(DomainError::InvalidInput(format!(
                    "malformed ISO 20022 pacs.008 XML at position {}: {err}",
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

    if !saw_pacs008_root {
        return Err(DomainError::InvalidInput(
            "payload does not contain an ISO 20022 FIToFICstmrCdtTrf (pacs.008) document"
                .to_string(),
        ));
    }

    Ok(doc)
}

pub fn validate_pacs008_xml(payload: &str) -> Result<ValidationOutcome, DomainError> {
    let parsed = parse_pacs008_xml(payload)?;
    let mut diagnostics = Vec::new();

    if parsed.msg_id.trim().is_empty() {
        push_err(
            &mut diagnostics,
            "ISO20022-HDR-01",
            "GrpHdr.MsgId",
            "ISO 20022 GrpHdr/MsgId is mandatory",
        );
    }

    if parsed.txs.is_empty() {
        push_err(
            &mut diagnostics,
            "ISO20022-HDR-02",
            "FIToFICstmrCdtTrf.CdtTrfTxInf",
            "at least one CdtTrfTxInf credit transfer is required",
        );
    } else if let Some(nb_raw) = parsed.nb_of_txs.as_deref() {
        match nb_raw.parse::<usize>() {
            Ok(n) if n == parsed.txs.len() => {}
            _ => push_err(
                &mut diagnostics,
                "ISO20022-HDR-02",
                "GrpHdr.NbOfTxs",
                format!(
                    "GrpHdr/NbOfTxs ('{nb_raw}') != CdtTrfTxInf count ({})",
                    parsed.txs.len()
                ),
            ),
        }
    } else {
        push_err(
            &mut diagnostics,
            "ISO20022-HDR-02",
            "GrpHdr.NbOfTxs",
            "GrpHdr/NbOfTxs is mandatory",
        );
    }

    let mut primary_currency = String::new();
    let mut total_cents: i64 = 0;

    for (idx, tx) in parsed.txs.iter().enumerate() {
        let prefix = format!("CdtTrfTxInf[{}]", idx + 1);
        if tx.end_to_end_id.trim().is_empty()
            || tx.end_to_end_id.eq_ignore_ascii_case("NOTPROVIDED")
        {
            push_err(
                &mut diagnostics,
                "ISO20022-E2E-01",
                format!("{prefix}.PmtId.EndToEndId"),
                "EndToEndId must be non-empty and not NOTPROVIDED",
            );
        }

        if let Some(uetr) = tx.uetr.as_deref()
            && !is_valid_uuid_v4(uetr)
        {
            push_err(
                &mut diagnostics,
                "ISO20022-UETR-01",
                format!("{prefix}.PmtId.UETR"),
                format!("UETR '{uetr}' is not a valid RFC 4122 UUIDv4"),
            );
        }

        let ccy = tx.currency.trim().to_ascii_uppercase();
        let decimals = match minor_units_for_currency(&ccy) {
            Some(d) => d,
            None => {
                push_err(
                    &mut diagnostics,
                    "ISO20022-CUR-01",
                    format!("{prefix}.IntrBkSttlmAmt@Ccy"),
                    format!("unsupported or invalid ISO 4217 currency '{}'", tx.currency),
                );
                2
            }
        };
        if primary_currency.is_empty() && !ccy.is_empty() {
            primary_currency = ccy.clone();
        } else if !ccy.is_empty() && ccy != primary_currency {
            push_err(
                &mut diagnostics,
                "ISO20022-CUR-01",
                format!("{prefix}.IntrBkSttlmAmt@Ccy"),
                format!(
                    "mixed settlement currencies '{primary_currency}' and '{ccy}' in single batch"
                ),
            );
        }

        match parse_decimal_to_minor_units(&tx.amount_raw, decimals) {
            Ok(amt) if amt > 0 => match total_cents.checked_add(amt) {
                Some(sum) => total_cents = sum,
                None => push_err(
                    &mut diagnostics,
                    "ISO20022-SUM-01",
                    format!("{prefix}.IntrBkSttlmAmt"),
                    "integer overflow summing IntrBkSttlmAmt",
                ),
            },
            Ok(amt) => push_err(
                &mut diagnostics,
                "ISO20022-SUM-01",
                format!("{prefix}.IntrBkSttlmAmt"),
                format!("IntrBkSttlmAmt must be > 0, got {amt}"),
            ),
            Err(err) => push_err(
                &mut diagnostics,
                "ISO20022-SUM-01",
                format!("{prefix}.IntrBkSttlmAmt"),
                err.to_string(),
            ),
        }

        if let Some(iban) = tx.dbtr_iban.as_deref()
            && !is_valid_iban(iban)
        {
            push_err(
                &mut diagnostics,
                "ISO20022-IBAN-01",
                format!("{prefix}.DbtrAcct.Id.IBAN"),
                format!("invalid debtor IBAN '{iban}' (mod-97 failed)"),
            );
        }

        match tx.cdtr_iban.as_deref() {
            Some(iban) if is_valid_iban(iban) => {}
            Some(iban) => push_err(
                &mut diagnostics,
                "ISO20022-IBAN-01",
                format!("{prefix}.CdtrAcct.Id.IBAN"),
                format!("invalid creditor IBAN '{iban}' (mod-97 failed)"),
            ),
            None => push_err(
                &mut diagnostics,
                "ISO20022-IBAN-01",
                format!("{prefix}.CdtrAcct.Id.IBAN"),
                "creditor IBAN is mandatory",
            ),
        }
    }

    if let Some(ctrl_raw) = parsed.ctrl_sum.as_deref()
        && let Some(decimals) = minor_units_for_currency(&primary_currency)
    {
        match parse_decimal_to_minor_units(ctrl_raw, decimals) {
            Ok(ctrl_cents) if ctrl_cents == total_cents => {}
            Ok(ctrl_cents) => push_err(
                &mut diagnostics,
                "ISO20022-SUM-01",
                "GrpHdr.CtrlSum",
                format!("GrpHdr/CtrlSum ({ctrl_cents}) != sum(IntrBkSttlmAmt) ({total_cents})"),
            ),
            Err(err) => push_err(
                &mut diagnostics,
                "ISO20022-SUM-01",
                "GrpHdr.CtrlSum",
                err.to_string(),
            ),
        }
    }

    let valid = diagnostics.iter().all(|d| d.severity != "ERROR");
    let mut proposed_lines = Vec::new();
    if valid && total_cents > 0 && minor_units_for_currency(&primary_currency).is_some() {
        proposed_lines.push(EntryLine {
            account_code: "1010:ISO20022Settlement".to_string(),
            direction: Direction::Debit,
            amount_cents: total_cents,
            currency: primary_currency.clone(),
        });
        proposed_lines.push(EntryLine {
            account_code: "1200:AccountsReceivable".to_string(),
            direction: Direction::Credit,
            amount_cents: total_cents,
            currency: primary_currency.clone(),
        });
    }

    Ok(ValidationOutcome {
        valid,
        profile: "iso20022_pacs008".to_string(),
        invoice_id: parsed.msg_id,
        currency: primary_currency,
        total_cents,
        tax_total_cents: 0,
        diagnostics,
        proposed_lines,
    })
}

pub fn is_valid_iban(raw: &str) -> bool {
    let cleaned: String = raw
        .chars()
        .filter(|c| !c.is_ascii_whitespace())
        .collect::<String>()
        .to_ascii_uppercase();
    let bytes = cleaned.as_bytes();
    if bytes.len() < 15 || bytes.len() > 34 {
        return false;
    }
    if !bytes[0].is_ascii_uppercase()
        || !bytes[1].is_ascii_uppercase()
        || !bytes[2].is_ascii_digit()
        || !bytes[3].is_ascii_digit()
        || !bytes[4..].iter().all(|b| b.is_ascii_alphanumeric())
    {
        return false;
    }

    let mut rem: u32 = 0;
    for &b in bytes[4..].iter().chain(bytes[..4].iter()) {
        if b.is_ascii_digit() {
            rem = (rem * 10 + u32::from(b - b'0')) % 97;
        } else {
            let val = u32::from(b - b'A') + 10;
            rem = (rem * 100 + val) % 97;
        }
    }
    rem == 1
}

fn is_valid_uuid_v4(raw: &str) -> bool {
    let bytes = raw.trim().as_bytes();
    if bytes.len() != 36 {
        return false;
    }
    for (i, &b) in bytes.iter().enumerate() {
        if matches!(i, 8 | 13 | 18 | 23) {
            if b != b'-' {
                return false;
            }
        } else if !b.is_ascii_hexdigit() {
            return false;
        }
    }
    bytes[14] == b'4' && matches!(bytes[19].to_ascii_lowercase(), b'8' | b'9' | b'a' | b'b')
}

fn apply_tx_field(
    stack: &[String],
    tx: &mut ParsedPacs008Tx,
    name: &str,
    val: String,
    ccy: Option<String>,
) {
    match name {
        "InstrId" if stack.iter().any(|s| s == "PmtId") => tx.instr_id = non_empty(val),
        "EndToEndId" if stack.iter().any(|s| s == "PmtId") => tx.end_to_end_id = val,
        "UETR" if stack.iter().any(|s| s == "PmtId") => tx.uetr = non_empty(val),
        "IntrBkSttlmAmt" => {
            tx.amount_raw = val;
            if let Some(c) = ccy {
                tx.currency = c;
            }
        }
        "Nm" if stack.iter().any(|s| s == "Dbtr") => tx.dbtr_name = non_empty(val),
        "Nm" if stack.iter().any(|s| s == "Cdtr") => tx.cdtr_name = non_empty(val),
        "IBAN" if stack.iter().any(|s| s == "DbtrAcct") => tx.dbtr_iban = non_empty(val),
        "IBAN" if stack.iter().any(|s| s == "CdtrAcct") => tx.cdtr_iban = non_empty(val),
        "BICFI" if stack.iter().any(|s| s == "DbtrAgt") => tx.dbtr_bic = non_empty(val),
        "BICFI" if stack.iter().any(|s| s == "CdtrAgt") => tx.cdtr_bic = non_empty(val),
        "Ustrd" if stack.iter().any(|s| s == "RmtInf") => tx.remittance_info = non_empty(val),
        _ => {}
    }
}

fn local_tag_name(e: &BytesStart<'_>) -> String {
    local_tag_bytes(e.name().as_ref())
}

fn local_tag_bytes(raw: &[u8]) -> String {
    let full = String::from_utf8_lossy(raw);
    full.rsplit(':').next().unwrap_or(&full).to_string()
}

fn extract_ccy_attr(
    reader: &Reader<&[u8]>,
    xml_version: XmlVersion,
    e: &BytesStart<'_>,
) -> Option<String> {
    for attr in e.attributes().flatten() {
        let key = local_tag_bytes(attr.key.as_ref());
        if key == "Ccy"
            && let Ok(val) = attr.decoded_and_normalized_value(xml_version, reader.decoder())
        {
            let trimmed = val.trim().to_string();
            if !trimmed.is_empty() {
                return Some(trimmed);
            }
        }
    }
    None
}

fn non_empty(s: String) -> Option<String> {
    let t = s.trim().to_string();
    if t.is_empty() { None } else { Some(t) }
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
