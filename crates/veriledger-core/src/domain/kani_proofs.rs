use crate::domain::LedgerEntry;
use crate::domain::accounting::{Direction, EntryLine, fold_balances_kani, validate_lines_kani};
use crate::domain::merkle::{
    ChainVerifier, GENESIS_PREV_HASH, compute_entry_hash, encode_entry_preimage_buf,
};

#[inline]
fn kani_currency(is_eur: bool) -> String {
    let mut s = "USD".to_owned();
    if is_eur {
        // SAFETY: "EUR" is 3 valid ASCII bytes, matching "USD" length.
        unsafe {
            s.as_bytes_mut().copy_from_slice(b"EUR");
        }
    }
    s
}

#[kani::proof]
#[kani::unwind(5)]
fn proof_validate_lines_conservation_and_overflow() {
    let all_lines = [
        EntryLine {
            account_code: "100".to_owned(),
            direction: Direction::Debit,
            amount_cents: kani::any(),
            currency: "USD".to_owned(),
        },
        EntryLine {
            account_code: "400".to_owned(),
            direction: if kani::any::<bool>() {
                Direction::Debit
            } else {
                Direction::Credit
            },
            amount_cents: kani::any(),
            currency: kani_currency(kani::any()),
        },
        EntryLine {
            account_code: "100".to_owned(),
            direction: if kani::any::<bool>() {
                Direction::Debit
            } else {
                Direction::Credit
            },
            amount_cents: kani::any(),
            currency: kani_currency(kani::any()),
        },
    ];
    let lines = if kani::any::<bool>() {
        &all_lines[..2]
    } else {
        &all_lines[..3]
    };

    if let Some((totals, totals_len)) = validate_lines_kani(lines) {
        let mut usd_d: i64 = 0;
        let mut usd_c: i64 = 0;
        let mut eur_d: i64 = 0;
        let mut eur_c: i64 = 0;

        let mut li = 0;
        while li < lines.len() {
            let line = &lines[li];
            assert!(line.amount_cents > 0);
            let cb = line.currency.as_bytes();
            if cb == b"USD" {
                match line.direction {
                    Direction::Debit => usd_d += line.amount_cents,
                    Direction::Credit => usd_c += line.amount_cents,
                }
            } else if cb == b"EUR" {
                match line.direction {
                    Direction::Debit => eur_d += line.amount_cents,
                    Direction::Credit => eur_c += line.amount_cents,
                }
            } else {
                unreachable!();
            }
            li += 1;
        }

        let mut usd_debit = 0i64;
        let mut usd_credit = 0i64;
        let mut eur_debit = 0i64;
        let mut eur_credit = 0i64;
        let mut i = 0;
        while i < totals_len {
            let (cur, ref tot) = totals[i];
            if &cur == b"USD" {
                assert!(tot.debit_cents > 0);
                assert_eq!(tot.debit_cents, tot.credit_cents);
                usd_debit = tot.debit_cents;
                usd_credit = tot.credit_cents;
            } else if &cur == b"EUR" {
                assert!(tot.debit_cents > 0);
                assert_eq!(tot.debit_cents, tot.credit_cents);
                eur_debit = tot.debit_cents;
                eur_credit = tot.credit_cents;
            }
            i += 1;
        }

        assert_eq!(usd_debit, usd_d);
        assert_eq!(usd_credit, usd_c);
        assert_eq!(eur_debit, eur_d);
        assert_eq!(eur_credit, eur_c);
    }
}

#[kani::proof]
#[kani::unwind(6)]
fn proof_fold_balances_conservation() {
    let amt1: i64 = kani::any();
    kani::assume(amt1 > 0 && amt1 <= i64::MAX / 4);
    let e1 = [
        EntryLine {
            account_code: "100".to_owned(),
            direction: Direction::Debit,
            amount_cents: amt1,
            currency: "USD".to_owned(),
        },
        EntryLine {
            account_code: "400".to_owned(),
            direction: Direction::Credit,
            amount_cents: amt1,
            currency: "USD".to_owned(),
        },
    ];

    let amt2: i64 = kani::any();
    kani::assume(amt2 > 0 && amt2 <= i64::MAX / 4);
    let is_eur2: bool = kani::any();
    let e2 = [
        EntryLine {
            account_code: "100".to_owned(),
            direction: Direction::Debit,
            amount_cents: amt2,
            currency: kani_currency(is_eur2),
        },
        EntryLine {
            account_code: "400".to_owned(),
            direction: Direction::Credit,
            amount_cents: amt2,
            currency: kani_currency(is_eur2),
        },
    ];

    let entries: [&[EntryLine]; 2] = [&e1, &e2];
    let (balances, bal_len, total_debits, deb_len, total_credits, cred_len) =
        fold_balances_kani(&entries).unwrap();

    let mut usd_deb = 0i64;
    let mut eur_deb = 0i64;
    let mut i = 0;
    while i < deb_len {
        if &total_debits[i].0 == b"USD" {
            usd_deb = total_debits[i].1;
        } else if &total_debits[i].0 == b"EUR" {
            eur_deb = total_debits[i].1;
        }
        i += 1;
    }

    let mut usd_cred = 0i64;
    let mut eur_cred = 0i64;
    let mut i = 0;
    while i < cred_len {
        if &total_credits[i].0 == b"USD" {
            usd_cred = total_credits[i].1;
        } else if &total_credits[i].0 == b"EUR" {
            eur_cred = total_credits[i].1;
        }
        i += 1;
    }
    assert_eq!(usd_deb, usd_cred);
    assert_eq!(eur_deb, eur_cred);

    let mut usd_net = 0i64;
    let mut eur_net = 0i64;
    let mut i = 0;
    while i < bal_len {
        let b = &balances[i];
        assert_eq!(b.net_cents, b.debit_cents - b.credit_cents);
        if &b.currency == b"USD" {
            usd_net += b.net_cents;
        } else if &b.currency == b"EUR" {
            eur_net += b.net_cents;
        }
        i += 1;
    }
    assert_eq!(usd_net, 0);
    assert_eq!(eur_net, 0);
}

#[kani::proof]
#[kani::unwind(34)]
fn proof_preimage_framing_injective() {
    let prev1: [u8; 4] = kani::any();
    let prev2: [u8; 4] = kani::any();
    let seq1: u64 = kani::any();
    let seq2: u64 = kani::any();

    let json1_buf: [u8; 4] = kani::any();
    let json2_buf: [u8; 4] = kani::any();
    let l1: usize = kani::any();
    let l2: usize = kani::any();
    kani::assume(l1 <= 4 && l2 <= 4);

    let ts1_buf: [u8; 4] = kani::any();
    let ts2_buf: [u8; 4] = kani::any();
    let t1: usize = kani::any();
    let t2: usize = kani::any();
    kani::assume(t1 <= 4 && t2 <= 4);

    let json1 = &json1_buf[..l1];
    let json2 = &json2_buf[..l2];
    let ts1 = &ts1_buf[..t1];
    let ts2 = &ts2_buf[..t2];

    let (enc1, len1) = encode_entry_preimage_buf::<32>(&prev1, seq1, json1, ts1)
        .expect("32-byte buffer fits max 28-byte preimage");
    let (enc2, len2) = encode_entry_preimage_buf::<32>(&prev2, seq2, json2, ts2)
        .expect("32-byte buffer fits max 28-byte preimage");

    let inputs_differ = prev1 != prev2 || seq1 != seq2 || json1 != json2 || ts1 != ts2;
    if inputs_differ {
        assert!(len1 != len2 || enc1[..len1] != enc2[..len2]);
    }
}

#[kani::proof]
#[kani::unwind(74)]
fn proof_merkle_chain_tamper_detection() {
    let ts1 = "2026-12-18T00:00:00Z";
    let cj1 = "{}";
    let hash1 = compute_entry_hash(GENESIS_PREV_HASH, 1, cj1, ts1);
    let e1 = LedgerEntry {
        seq: 1,
        idempotency_key: String::new(),
        source_service: String::new(),
        correlation_id: String::new(),
        prev_hash: GENESIS_PREV_HASH.to_string(),
        entry_hash: hash1.clone(),
        canonical_json: cj1.to_string(),
        timestamp_utc: ts1.to_string(),
        lines: Vec::new(),
        metadata: serde_json::Value::Null,
        kafka_offset: None,
    };

    let ts2 = "2026-12-18T00:00:01Z";
    let cj2 = "{\"a\":1}";
    let hash2 = compute_entry_hash(&hash1, 2, cj2, ts2);
    let mut e2 = LedgerEntry {
        seq: 2,
        idempotency_key: String::new(),
        source_service: String::new(),
        correlation_id: String::new(),
        prev_hash: hash1.clone(),
        entry_hash: hash2.clone(),
        canonical_json: cj2.to_string(),
        timestamp_utc: ts2.to_string(),
        lines: Vec::new(),
        metadata: serde_json::Value::Null,
        kafka_offset: None,
    };

    let mut verifier = ChainVerifier::new();
    assert!(verifier.step(&e1).is_none());

    let mode: u8 = kani::any();
    kani::assume(mode < 3);
    match mode {
        0 => {
            let bad_seq: u64 = kani::any();
            kani::assume(bad_seq != 2);
            e2.seq = bad_seq;
            let res = verifier
                .step(&e2)
                .expect("tampered entry must fail verification");
            assert!(!res.valid);
        }
        1 => {
            let alt: u8 = kani::any();
            let orig = e2.prev_hash.as_bytes()[0];
            kani::assume((b'0'..=b'9').contains(&alt) && alt != orig);
            let mut buf = [0u8; 16];
            buf.copy_from_slice(hash1.as_bytes());
            buf[0] = alt;
            // SAFETY: `hash1` is 16 ASCII hex bytes and `alt` is in `'0'..='9'`.
            e2.prev_hash = unsafe { String::from_utf8_unchecked(buf.to_vec()) };
            let res = verifier
                .step(&e2)
                .expect("tampered entry must fail verification");
            assert!(!res.valid);
        }
        _ => {
            let alt: u8 = kani::any();
            let orig = e2.entry_hash.as_bytes()[0];
            kani::assume((b'0'..=b'9').contains(&alt) && alt != orig);
            let mut buf = [0u8; 16];
            buf.copy_from_slice(hash2.as_bytes());
            buf[0] = alt;
            // SAFETY: `hash2` is 16 ASCII hex bytes and `alt` is in `'0'..='9'`.
            e2.entry_hash = unsafe { String::from_utf8_unchecked(buf.to_vec()) };
            let res = verifier
                .step(&e2)
                .expect("tampered entry must fail verification");
            assert!(!res.valid);
        }
    }
}
