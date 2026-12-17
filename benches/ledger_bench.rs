use std::hint::black_box;
use std::sync::Arc;

use criterion::{Criterion, criterion_group, criterion_main};
use serde_json::json;
use tokio::runtime::Runtime;

use veriledger::domain::AppendEntryInput;
use veriledger::domain::accounting::{Direction, EntryLine};
use veriledger::domain::merkle::verify_entries;
use veriledger::storage::LedgerStore;
use veriledger::storage::memory::InMemoryStore;
use veriledger::validator::{
    InvoiceFormat, InvoiceProfile, builtin_fixtures, validate_invoice_payload,
};

fn sample_input(idx: u64) -> AppendEntryInput {
    AppendEntryInput {
        idempotency_key: format!("bench-key-{idx}"),
        source_service: "bench-harness".to_string(),
        correlation_id: format!("corr-{idx}"),
        lines: vec![
            EntryLine {
                account_code: "1000:Cash".to_string(),
                direction: Direction::Debit,
                amount_cents: 12_500,
                currency: "EUR".to_string(),
            },
            EntryLine {
                account_code: "4000:Revenue".to_string(),
                direction: Direction::Credit,
                amount_cents: 12_500,
                currency: "EUR".to_string(),
            },
        ],
        metadata: json!({ "batch": idx, "region": "eu-west" }),
    }
}

fn bench_append_entry(c: &mut Criterion) {
    let rt = Runtime::new().expect("tokio runtime");
    let store = Arc::new(InMemoryStore::new());
    let mut counter = 0u64;

    c.bench_function("append_entry", |b| {
        b.iter(|| {
            counter += 1;
            let input = sample_input(counter);
            rt.block_on(async {
                let res = store
                    .append_entry(black_box(input), "veriledger.audit.v1", None)
                    .await
                    .expect("append succeeds");
                black_box(res);
            });
        });
    });
}

fn bench_verify_chain_1000(c: &mut Criterion) {
    let rt = Runtime::new().expect("tokio runtime");
    let store = InMemoryStore::new();
    let entries = rt.block_on(async {
        let mut out = Vec::with_capacity(1000);
        for i in 1..=1000u64 {
            let res = store
                .append_entry(sample_input(i), "veriledger.audit.v1", None)
                .await
                .expect("seed entry");
            out.push(res.entry);
        }
        out
    });

    c.bench_function("verify_chain_1000", |b| {
        b.iter(|| {
            let res = verify_entries(black_box(entries.iter()));
            assert!(res.valid);
            black_box(res);
        });
    });
}

fn bench_validate_invoices(c: &mut Criterion) {
    let fixtures = builtin_fixtures();
    let peppol = fixtures
        .iter()
        .find(|f| f.id == "peppol_bis3_valid")
        .expect("peppol fixture");
    let jp_pint = fixtures
        .iter()
        .find(|f| f.id == "jp_pint_valid")
        .expect("jp_pint fixture");

    c.bench_function("validate_peppol_xml", |b| {
        b.iter(|| {
            let res = validate_invoice_payload(
                InvoiceFormat::Xml,
                InvoiceProfile::Auto,
                black_box(peppol.payload),
            )
            .expect("valid peppol");
            assert!(res.valid);
            black_box(res);
        });
    });

    c.bench_function("validate_jp_pint_xml", |b| {
        b.iter(|| {
            let res = validate_invoice_payload(
                InvoiceFormat::Xml,
                InvoiceProfile::Auto,
                black_box(jp_pint.payload),
            )
            .expect("valid jp_pint");
            assert!(res.valid);
            black_box(res);
        });
    });
}

criterion_group!(
    benches,
    bench_append_entry,
    bench_verify_chain_1000,
    bench_validate_invoices
);
criterion_main!(benches);
