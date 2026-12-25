use std::env;
use std::fs;
use std::io::{self, Read};
use std::path::Path;
use std::process::ExitCode;

use serde::Serialize;
use veriledger_core::error::DomainError;
use veriledger_core::validator::{
    InvoiceFormat, InvoiceProfile, ValidationOutcome, builtin_fixtures, validate_invoice_payload,
};

const VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OutputFormat {
    Text,
    Json,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum InputFormatChoice {
    Auto,
    Xml,
    Json,
    QrBill,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum CommandAction {
    Help,
    Version,
    ListFixtures,
    Validate { input_path: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct CliConfig {
    action: CommandAction,
    output_format: OutputFormat,
    profile: InvoiceProfile,
    input_format: InputFormatChoice,
}

#[derive(Debug, Serialize)]
struct FixtureMeta {
    id: &'static str,
    title: &'static str,
    format: &'static str,
    profile: &'static str,
    expected_valid: bool,
    description: &'static str,
}

#[derive(Debug, Serialize)]
struct ErrorEnvelope<'a> {
    valid: bool,
    error: &'a str,
}

fn help_text() -> &'static str {
    "veriledger-validate — Offline e-invoice, ISO 20022 pacs.008 & Swiss QR-bill validator

USAGE:
    veriledger-validate [OPTIONS] <FILE>
    veriledger-validate [OPTIONS] --file <FILE>
    veriledger-validate [OPTIONS] -
    veriledger-validate --list-fixtures [--format <json|text>]

OPTIONS:
    --file <FILE>              Input file path (or '-' to read from stdin)
    --format <json|text>       Output format (default: text)
    --profile <PROFILE>        Validation profile (default: auto):
                               auto, peppol_bis_3, eu_vida, jp_pint, ehf_3_0,
                               iso20022_pacs008, swiss_qr_bill
    --input-format <FORMAT>    Input syntax (default: auto):
                               auto, xml, json, qr_bill
    --list-fixtures            List built-in synthetic fixtures
    -h, --help                 Show this help text and exit 0
    -V, --version              Show version and exit 0

EXIT CODES:
    0    Parsed cleanly and validation passed (valid = true)
    1    Parsed cleanly and validation failed (valid = false)
    2    Invalid CLI arguments, unreadable file, or malformed input"
}

fn pre_scan_json_flag(args: &[String]) -> OutputFormat {
    let mut i = 0;
    while i < args.len() {
        let arg = &args[i];
        if arg == "--" {
            break;
        }
        if arg == "--format" {
            if let Some(val) = args.get(i + 1)
                && val.eq_ignore_ascii_case("json")
            {
                return OutputFormat::Json;
            }
            i += 2;
            continue;
        }
        if let Some(val) = arg.strip_prefix("--format=")
            && val.eq_ignore_ascii_case("json")
        {
            return OutputFormat::Json;
        }
        i += 1;
    }
    OutputFormat::Text
}

fn parse_output_format(raw: &str) -> Result<OutputFormat, String> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "text" => Ok(OutputFormat::Text),
        "json" => Ok(OutputFormat::Json),
        other => Err(format!(
            "unsupported --format '{other}'; expected 'json' or 'text'"
        )),
    }
}

fn parse_input_format(raw: &str) -> Result<InputFormatChoice, String> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "auto" => Ok(InputFormatChoice::Auto),
        "xml" => Ok(InputFormatChoice::Xml),
        "json" => Ok(InputFormatChoice::Json),
        "qr_bill" | "qr-bill" | "spc" => Ok(InputFormatChoice::QrBill),
        other => Err(format!(
            "unsupported --input-format '{other}'; expected auto, xml, json, or qr_bill"
        )),
    }
}

fn next_flag_value<'a>(
    args: &'a [String],
    index: &mut usize,
    flag: &str,
) -> Result<&'a str, String> {
    *index += 1;
    args.get(*index)
        .map(String::as_str)
        .ok_or_else(|| format!("missing value for {flag}"))
}

fn parse_args(args: &[String]) -> Result<CliConfig, String> {
    let mut output_format = OutputFormat::Text;
    let mut profile = InvoiceProfile::Auto;
    let mut input_format = InputFormatChoice::Auto;
    let mut list_fixtures = false;
    let mut show_help = false;
    let mut show_version = false;
    let mut file_arg: Option<String> = None;
    let mut positional_only = false;

    let mut i = 0;
    while i < args.len() {
        let arg = &args[i];
        if !positional_only && arg == "--" {
            positional_only = true;
            i += 1;
            continue;
        }

        if !positional_only {
            match arg.as_str() {
                "-h" | "--help" => {
                    show_help = true;
                    i += 1;
                    continue;
                }
                "-V" | "--version" => {
                    show_version = true;
                    i += 1;
                    continue;
                }
                "--list-fixtures" => {
                    list_fixtures = true;
                    i += 1;
                    continue;
                }
                "--format" => {
                    let val = next_flag_value(args, &mut i, "--format")?;
                    output_format = parse_output_format(val)?;
                    i += 1;
                    continue;
                }
                "--profile" => {
                    let val = next_flag_value(args, &mut i, "--profile")?;
                    profile = InvoiceProfile::parse(val).map_err(|e| e.to_string())?;
                    i += 1;
                    continue;
                }
                "--input-format" => {
                    let val = next_flag_value(args, &mut i, "--input-format")?;
                    input_format = parse_input_format(val)?;
                    i += 1;
                    continue;
                }
                "--file" => {
                    let val = next_flag_value(args, &mut i, "--file")?;
                    if file_arg.is_some() {
                        return Err("multiple input files specified".to_string());
                    }
                    file_arg = Some(val.to_string());
                    i += 1;
                    continue;
                }
                _ if arg.starts_with("--format=") => {
                    let val = &arg["--format=".len()..];
                    output_format = parse_output_format(val)?;
                    i += 1;
                    continue;
                }
                _ if arg.starts_with("--profile=") => {
                    let val = &arg["--profile=".len()..];
                    profile = InvoiceProfile::parse(val).map_err(|e| e.to_string())?;
                    i += 1;
                    continue;
                }
                _ if arg.starts_with("--input-format=") => {
                    let val = &arg["--input-format=".len()..];
                    input_format = parse_input_format(val)?;
                    i += 1;
                    continue;
                }
                _ if arg.starts_with("--file=") => {
                    let val = &arg["--file=".len()..];
                    if val.is_empty() {
                        return Err("missing value for --file=".to_string());
                    }
                    if file_arg.is_some() {
                        return Err("multiple input files specified".to_string());
                    }
                    file_arg = Some(val.to_string());
                    i += 1;
                    continue;
                }
                _ if arg != "-" && arg.starts_with('-') => {
                    return Err(format!("unknown option '{arg}'"));
                }
                _ => {}
            }
        }

        if file_arg.is_some() {
            return Err(format!("unexpected extra argument '{arg}'"));
        }
        file_arg = Some(arg.clone());
        i += 1;
    }

    if show_help {
        return Ok(CliConfig {
            action: CommandAction::Help,
            output_format,
            profile,
            input_format,
        });
    }
    if show_version {
        return Ok(CliConfig {
            action: CommandAction::Version,
            output_format,
            profile,
            input_format,
        });
    }
    if list_fixtures {
        return Ok(CliConfig {
            action: CommandAction::ListFixtures,
            output_format,
            profile,
            input_format,
        });
    }

    let input_path = file_arg.ok_or_else(|| {
        "missing input file (pass <FILE>, --file <FILE>, or '-' for stdin)".to_string()
    })?;

    Ok(CliConfig {
        action: CommandAction::Validate { input_path },
        output_format,
        profile,
        input_format,
    })
}

fn detect_invoice_format(
    choice: InputFormatChoice,
    path_hint: Option<&str>,
    payload: &str,
) -> Result<InvoiceFormat, DomainError> {
    match choice {
        InputFormatChoice::Xml => return Ok(InvoiceFormat::Xml),
        InputFormatChoice::Json => return Ok(InvoiceFormat::Json),
        InputFormatChoice::QrBill => return Ok(InvoiceFormat::QrBill),
        InputFormatChoice::Auto => {}
    }

    let trimmed = payload.trim_start_matches('\u{feff}').trim_start();

    if let Some(raw_path) = path_hint
        && raw_path != "-"
        && let Some(ext) = Path::new(raw_path).extension().and_then(|e| e.to_str())
    {
        match ext.to_ascii_lowercase().as_str() {
            "xml" => return Ok(InvoiceFormat::Xml),
            "json" => return Ok(InvoiceFormat::Json),
            "spc" => return Ok(InvoiceFormat::QrBill),
            "txt" => {
                if trimmed.starts_with("SPC") {
                    return Ok(InvoiceFormat::QrBill);
                }
                if trimmed.starts_with('<') {
                    return Ok(InvoiceFormat::Xml);
                }
                if trimmed.starts_with('{') {
                    return Ok(InvoiceFormat::Json);
                }
                return Ok(InvoiceFormat::QrBill);
            }
            _ => {}
        }
    }

    if trimmed.starts_with('<') {
        Ok(InvoiceFormat::Xml)
    } else if trimmed.starts_with('{') {
        Ok(InvoiceFormat::Json)
    } else if trimmed.starts_with("SPC") {
        Ok(InvoiceFormat::QrBill)
    } else {
        Err(DomainError::InvalidInput(
            "unable to auto-detect input format from file extension or content; pass --input-format <xml|json|qr_bill>".to_string(),
        ))
    }
}

fn format_outcome_text(outcome: &ValidationOutcome) -> String {
    let mut lines = Vec::new();
    let status = if outcome.valid { "VALID" } else { "INVALID" };
    lines.push(format!("STATUS: {status}"));
    lines.push(format!("profile: {}", outcome.profile));
    lines.push(format!("invoice_id: {}", outcome.invoice_id));
    lines.push(format!("currency: {}", outcome.currency));
    lines.push(format!("total_cents: {}", outcome.total_cents));
    lines.push(format!("tax_total_cents: {}", outcome.tax_total_cents));

    if outcome.diagnostics.is_empty() {
        lines.push("diagnostics (0): none".to_string());
    } else {
        lines.push(format!("diagnostics ({}):", outcome.diagnostics.len()));
        for diag in &outcome.diagnostics {
            lines.push(format!(
                "  - [{}] {} ({}): {}",
                diag.rule_id, diag.field_path, diag.severity, diag.message
            ));
        }
    }

    if !outcome.proposed_lines.is_empty() {
        lines.push(format!(
            "proposed_lines ({}):",
            outcome.proposed_lines.len()
        ));
        for line in &outcome.proposed_lines {
            lines.push(format!(
                "  - {:?} {} {} {}",
                line.direction, line.account_code, line.amount_cents, line.currency
            ));
        }
    }

    lines.join("\n")
}

fn format_fixtures_text(fixtures: &[FixtureMeta]) -> String {
    let mut out = Vec::with_capacity(fixtures.len() + 1);
    out.push(format!("Built-in synthetic fixtures ({}):", fixtures.len()));
    for f in fixtures {
        let verdict = if f.expected_valid { "valid" } else { "invalid" };
        out.push(format!(
            "  - {} [profile={}, format={}, expected={}] - {}",
            f.id, f.profile, f.format, verdict, f.title
        ));
    }
    out.join("\n")
}

fn emit_error(format: OutputFormat, msg: &str) -> ExitCode {
    match format {
        OutputFormat::Json => {
            let envelope = ErrorEnvelope {
                valid: false,
                error: msg,
            };
            match serde_json::to_string(&envelope) {
                Ok(s) => println!("{s}"),
                Err(_) => println!("{{\"valid\":false,\"error\":\"serialization error\"}}"),
            }
        }
        OutputFormat::Text => {
            eprintln!("error: {msg}");
        }
    }
    ExitCode::from(2)
}

fn read_input_payload(path: &str) -> Result<String, String> {
    if path == "-" {
        let mut buf = String::new();
        io::stdin()
            .read_to_string(&mut buf)
            .map_err(|e| format!("failed to read stdin: {e}"))?;
        Ok(buf)
    } else {
        fs::read_to_string(path).map_err(|e| format!("failed to read '{path}': {e}"))
    }
}

fn run_cli(args: &[String]) -> ExitCode {
    let fallback_format = pre_scan_json_flag(args);
    let cfg = match parse_args(args) {
        Ok(c) => c,
        Err(msg) => return emit_error(fallback_format, &msg),
    };

    match cfg.action {
        CommandAction::Help => {
            println!("{}", help_text());
            ExitCode::SUCCESS
        }
        CommandAction::Version => {
            println!("veriledger-validate {VERSION}");
            ExitCode::SUCCESS
        }
        CommandAction::ListFixtures => {
            let metas: Vec<FixtureMeta> = builtin_fixtures()
                .into_iter()
                .map(|f| FixtureMeta {
                    id: f.id,
                    title: f.title,
                    format: f.format,
                    profile: f.profile,
                    expected_valid: f.expected_valid,
                    description: f.description,
                })
                .collect();
            match cfg.output_format {
                OutputFormat::Json => match serde_json::to_string_pretty(&metas) {
                    Ok(json) => {
                        println!("{json}");
                        ExitCode::SUCCESS
                    }
                    Err(e) => emit_error(OutputFormat::Json, &e.to_string()),
                },
                OutputFormat::Text => {
                    println!("{}", format_fixtures_text(&metas));
                    ExitCode::SUCCESS
                }
            }
        }
        CommandAction::Validate { input_path } => {
            let payload = match read_input_payload(&input_path) {
                Ok(p) => p,
                Err(msg) => return emit_error(cfg.output_format, &msg),
            };
            let trimmed_payload = payload.trim_start_matches('\u{feff}');
            let fmt =
                match detect_invoice_format(cfg.input_format, Some(&input_path), trimmed_payload) {
                    Ok(f) => f,
                    Err(err) => return emit_error(cfg.output_format, &err.to_string()),
                };
            let outcome = match validate_invoice_payload(fmt, cfg.profile, trimmed_payload) {
                Ok(o) => o,
                Err(err) => return emit_error(cfg.output_format, &err.to_string()),
            };

            match cfg.output_format {
                OutputFormat::Json => match serde_json::to_string_pretty(&outcome) {
                    Ok(json) => println!("{json}"),
                    Err(e) => return emit_error(OutputFormat::Json, &e.to_string()),
                },
                OutputFormat::Text => {
                    println!("{}", format_outcome_text(&outcome));
                }
            }

            if outcome.valid {
                ExitCode::SUCCESS
            } else {
                ExitCode::from(1)
            }
        }
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    run_cli(&args)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(items: &[&str]) -> Vec<String> {
        items.iter().map(|x| (*x).to_string()).collect()
    }

    #[test]
    fn parse_args_supports_flags_equals_and_stdin() {
        let cfg = parse_args(&s(&[
            "--format=json",
            "--profile",
            "iso20022_pacs008",
            "--input-format",
            "xml",
            "-",
        ]))
        .expect("parse args");
        assert_eq!(cfg.output_format, OutputFormat::Json);
        assert_eq!(cfg.profile, InvoiceProfile::Iso20022Pacs008);
        assert_eq!(cfg.input_format, InputFormatChoice::Xml);
        assert_eq!(
            cfg.action,
            CommandAction::Validate {
                input_path: "-".to_string()
            }
        );
    }

    #[test]
    fn parse_args_supports_file_flag_and_double_dash() {
        let cfg =
            parse_args(&s(&["--file", "invoice.xml", "--format", "text"])).expect("parse --file");
        assert_eq!(
            cfg.action,
            CommandAction::Validate {
                input_path: "invoice.xml".to_string()
            }
        );

        let dash_cfg = parse_args(&s(&["--", "-weird-name.xml"])).expect("parse --");
        assert_eq!(
            dash_cfg.action,
            CommandAction::Validate {
                input_path: "-weird-name.xml".to_string()
            }
        );
    }

    #[test]
    fn parse_args_rejects_unknown_flags_and_missing_file() {
        assert!(parse_args(&s(&["--unknown-flag"])).is_err());
        assert!(parse_args(&s(&["--format", "yaml", "a.xml"])).is_err());
        assert!(parse_args(&s(&[])).is_err());
        assert!(parse_args(&s(&["a.xml", "b.xml"])).is_err());
    }

    #[test]
    fn detect_invoice_format_covers_extensions_and_payload_sniffs() {
        assert_eq!(
            detect_invoice_format(InputFormatChoice::Auto, Some("inv.xml"), "anything").unwrap(),
            InvoiceFormat::Xml
        );
        assert_eq!(
            detect_invoice_format(InputFormatChoice::Auto, Some("inv.JSON"), "anything").unwrap(),
            InvoiceFormat::Json
        );
        assert_eq!(
            detect_invoice_format(InputFormatChoice::Auto, Some("bill.spc"), "anything").unwrap(),
            InvoiceFormat::QrBill
        );
        assert_eq!(
            detect_invoice_format(InputFormatChoice::Auto, Some("-"), "  <Document/>").unwrap(),
            InvoiceFormat::Xml
        );
        assert_eq!(
            detect_invoice_format(InputFormatChoice::Auto, Some("-"), "\n{\"a\":1}").unwrap(),
            InvoiceFormat::Json
        );
        assert_eq!(
            detect_invoice_format(InputFormatChoice::Auto, Some("-"), "SPC\n0200\n1").unwrap(),
            InvoiceFormat::QrBill
        );
        assert!(
            detect_invoice_format(InputFormatChoice::Auto, Some("-"), "random plain text").is_err()
        );
    }

    #[test]
    fn format_outcome_text_includes_status_and_diagnostics() {
        let valid_xml = include_str!("../../../../fixtures/invoices/peppol_bis3_valid.xml");
        let outcome =
            validate_invoice_payload(InvoiceFormat::Xml, InvoiceProfile::Auto, valid_xml).unwrap();
        let text = format_outcome_text(&outcome);
        assert!(text.contains("STATUS: VALID"));
        assert!(text.contains("profile: peppol_bis_3"));
        assert!(text.contains("diagnostics (0): none"));

        let bad_xml = include_str!("../../../../fixtures/invoices/peppol_bis3_invalid_tax.xml");
        let bad_outcome =
            validate_invoice_payload(InvoiceFormat::Xml, InvoiceProfile::Auto, bad_xml).unwrap();
        let bad_text = format_outcome_text(&bad_outcome);
        assert!(bad_text.contains("STATUS: INVALID"));
        assert!(bad_text.contains("PEPPOL-TAX-01"));
    }
}
