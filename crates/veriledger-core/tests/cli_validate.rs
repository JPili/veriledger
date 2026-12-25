use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use serde_json::Value;

fn cli_bin() -> &'static str {
    env!("CARGO_BIN_EXE_veriledger-validate")
}

fn fixture_path(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("fixtures")
        .join("invoices")
        .join(name)
}

#[test]
fn cli_validates_all_six_standards_valid_and_invalid_json_and_text() {
    let cases = [
        ("peppol_bis3_valid.xml", "peppol_bis_3", true, None),
        (
            "peppol_bis3_invalid_tax.xml",
            "peppol_bis_3",
            false,
            Some("PEPPOL-TAX-01"),
        ),
        ("eu_vida_valid.json", "eu_vida", true, None),
        (
            "eu_vida_missing_vat.json",
            "eu_vida",
            false,
            Some("EU-VIDA-VAT-02"),
        ),
        ("jp_pint_valid.xml", "jp_pint", true, None),
        (
            "jp_pint_fractional_jpy.xml",
            "jp_pint",
            false,
            Some("JP-PINT-CUR-01"),
        ),
        ("ehf_3_0_valid.xml", "ehf_3_0", true, None),
        (
            "ehf_3_0_invalid_org.xml",
            "ehf_3_0",
            false,
            Some("EHF-30-ORG-01"),
        ),
        ("iso20022_pacs008_valid.xml", "iso20022_pacs008", true, None),
        (
            "iso20022_pacs008_invalid_iban.xml",
            "iso20022_pacs008",
            false,
            Some("ISO20022-IBAN-01"),
        ),
        ("swiss_qr_bill_valid.txt", "swiss_qr_bill", true, None),
        (
            "swiss_qr_bill_invalid_qrr.txt",
            "swiss_qr_bill",
            false,
            Some("CH-QR-REF-01"),
        ),
    ];

    for (file, expected_profile, expected_valid, expected_rule) in cases {
        let path = fixture_path(file);
        assert!(path.exists(), "missing fixture {}", path.display());

        let json_out = Command::new(cli_bin())
            .args(["--format", "json"])
            .arg(&path)
            .output()
            .expect("run veriledger-validate --format json");

        let expected_code = if expected_valid { 0 } else { 1 };
        assert_eq!(
            json_out.status.code(),
            Some(expected_code),
            "json exit code mismatch for {file}: stderr={}",
            String::from_utf8_lossy(&json_out.stderr)
        );

        let parsed: Value = serde_json::from_slice(&json_out.stdout)
            .unwrap_or_else(|e| panic!("invalid JSON stdout for {file}: {e}"));
        assert_eq!(parsed["valid"], Value::Bool(expected_valid));
        assert_eq!(
            parsed["profile"],
            Value::String(expected_profile.to_string())
        );
        assert!(parsed["invoice_id"].is_string());
        assert!(parsed["currency"].is_string());
        assert!(parsed["total_cents"].is_i64());
        assert!(parsed["tax_total_cents"].is_i64());
        assert!(parsed["diagnostics"].is_array());
        assert!(parsed["proposed_lines"].is_array());

        if expected_valid {
            assert!(
                !parsed["proposed_lines"].as_array().unwrap().is_empty(),
                "valid fixture {file} should emit proposed_lines"
            );
        } else if let Some(rule) = expected_rule {
            let diags = parsed["diagnostics"].as_array().unwrap();
            assert!(
                diags.iter().any(|d| d["rule_id"] == rule),
                "expected rule {rule} for {file}, got {diags:?}"
            );
        }

        let text_out = Command::new(cli_bin())
            .args(["--format", "text", "--file"])
            .arg(&path)
            .output()
            .expect("run veriledger-validate --format text");

        assert_eq!(text_out.status.code(), Some(expected_code));
        let text_stdout = String::from_utf8_lossy(&text_out.stdout);
        let expected_status = if expected_valid {
            "STATUS: VALID"
        } else {
            "STATUS: INVALID"
        };
        assert!(
            text_stdout.contains(expected_status),
            "text output for {file} missing {expected_status}: {text_stdout}"
        );
        assert!(text_stdout.contains(&format!("profile: {expected_profile}")));
        if let Some(rule) = expected_rule {
            assert!(text_stdout.contains(rule));
        }
    }
}

#[test]
fn cli_supports_stdin_and_explicit_profile_flags() {
    let qr_payload = include_str!("../../../fixtures/invoices/swiss_qr_bill_valid.txt");
    let mut child = Command::new(cli_bin())
        .args([
            "--format",
            "json",
            "--profile",
            "swiss_qr_bill",
            "--input-format",
            "qr_bill",
            "-",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn veriledger-validate stdin");

    child
        .stdin
        .as_mut()
        .expect("stdin pipe")
        .write_all(qr_payload.as_bytes())
        .expect("write stdin");

    let out = child.wait_with_output().expect("wait stdin");
    assert_eq!(out.status.code(), Some(0));
    let parsed: Value = serde_json::from_slice(&out.stdout).expect("json stdin");
    assert_eq!(parsed["valid"], true);
    assert_eq!(parsed["profile"], "swiss_qr_bill");
}

#[test]
fn cli_list_fixtures_help_and_version_exit_zero() {
    let ver = Command::new(cli_bin())
        .arg("--version")
        .output()
        .expect("run --version");
    assert_eq!(ver.status.code(), Some(0));
    let ver_str = String::from_utf8_lossy(&ver.stdout);
    assert!(ver_str.contains("veriledger-validate 0.2.0"));

    let help = Command::new(cli_bin())
        .arg("--help")
        .output()
        .expect("run --help");
    assert_eq!(help.status.code(), Some(0));
    assert!(String::from_utf8_lossy(&help.stdout).contains("USAGE:"));

    let list_json = Command::new(cli_bin())
        .args(["--list-fixtures", "--format", "json"])
        .output()
        .expect("run --list-fixtures --format json");
    assert_eq!(list_json.status.code(), Some(0));
    let items: Value = serde_json::from_slice(&list_json.stdout).expect("fixtures json");
    assert_eq!(items.as_array().unwrap().len(), 6);

    let list_text = Command::new(cli_bin())
        .args(["--list-fixtures"])
        .output()
        .expect("run --list-fixtures");
    assert_eq!(list_text.status.code(), Some(0));
    assert!(String::from_utf8_lossy(&list_text.stdout).contains("peppol_bis3_valid"));
}

#[test]
fn cli_returns_exit_2_on_bad_args_missing_files_and_malformed_inputs() {
    let bad_flag = Command::new(cli_bin())
        .args(["--format", "json", "--nonexistent-flag"])
        .output()
        .expect("run bad flag");
    assert_eq!(bad_flag.status.code(), Some(2));
    let err_json: Value = serde_json::from_slice(&bad_flag.stdout).expect("json error");
    assert_eq!(err_json["valid"], false);
    assert!(
        err_json["error"]
            .as_str()
            .unwrap()
            .contains("unknown option")
    );

    let missing_file = Command::new(cli_bin())
        .args(["--format", "json", "/nonexistent/path/invoice.xml"])
        .output()
        .expect("run missing file");
    assert_eq!(missing_file.status.code(), Some(2));
    let missing_json: Value = serde_json::from_slice(&missing_file.stdout).expect("json error");
    assert_eq!(missing_json["valid"], false);

    let mut malformed_xml = Command::new(cli_bin())
        .args(["--format", "json", "--input-format", "xml", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn malformed xml");
    malformed_xml
        .stdin
        .as_mut()
        .unwrap()
        .write_all(b"<Invoice><broken>")
        .unwrap();
    let xml_out = malformed_xml.wait_with_output().unwrap();
    assert_eq!(xml_out.status.code(), Some(2));
    let xml_json: Value = serde_json::from_slice(&xml_out.stdout).expect("json error");
    assert_eq!(xml_json["valid"], false);
    assert!(xml_json["error"].is_string());

    let mut malformed_json = Command::new(cli_bin())
        .args(["--input-format", "json", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn malformed json");
    malformed_json
        .stdin
        .as_mut()
        .unwrap()
        .write_all(b"{not-valid-json")
        .unwrap();
    let json_out = malformed_json.wait_with_output().unwrap();
    assert_eq!(json_out.status.code(), Some(2));
    assert!(!String::from_utf8_lossy(&json_out.stderr).is_empty());

    let mut malformed_qr = Command::new(cli_bin())
        .args(["--format", "json", "--input-format", "qr_bill", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn malformed qr");
    malformed_qr
        .stdin
        .as_mut()
        .unwrap()
        .write_all(b"SPC\n0200\n1\n")
        .unwrap();
    let qr_out = malformed_qr.wait_with_output().unwrap();
    assert_eq!(qr_out.status.code(), Some(2));
    let qr_json: Value = serde_json::from_slice(&qr_out.stdout).expect("json error");
    assert_eq!(qr_json["valid"], false);
}
