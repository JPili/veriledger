use crate::domain::LedgerEntry;
use crate::domain::accounting::{
    CurrencyTotal, Direction, EntryLine, fold_balances_vec, validate_lines_vec,
};
use crate::domain::merkle::{
    ChainVerifier, GENESIS_PREV_HASH, compute_entry_hash, encode_entry_preimage_buf,
};

#[inline]
fn str_bytes_eq(a: &str, b: &str) -> bool {
    let ab = a.as_bytes();
    let bb = b.as_bytes();
    if ab.len() != bb.len() {
        return false;
    }
    if ab.len() == 3 {
        return ab[0] == bb[0] && ab[1] == bb[1] && ab[2] == bb[2];
    }
    let mut i = 0;
    while i < ab.len() {
        if ab[i] != bb[i] {
            return false;
        }
        i += 1;
    }
    true
}

#[kani::proof]
#[kani::unwind(7)]
fn proof_validate_lines_conservation_and_overflow() {
    let n: usize = kani::any();
    kani::assume((2..=3).contains(&n));

    let mut lines = Vec::with_capacity(n);
    for i in 0..n {
        let is_debit: bool = kani::any();
        let is_usd: bool = kani::any();
        let amount_cents: i64 = kani::any();
        lines.push(EntryLine {
            account_code: if i % 2 == 0 {
                "100".to_owned()
            } else {
                "400".to_owned()
            },
            direction: if is_debit {
                Direction::Debit
            } else {
                Direction::Credit
            },
            amount_cents,
            currency: if is_usd {
                "USD".to_owned()
            } else {
                "EUR".to_owned()
            },
        });
    }

    if let Ok(totals) = validate_lines_vec(&lines) {
        let mut usd_d: i64 = 0;
        let mut usd_c: i64 = 0;
        let mut eur_d: i64 = 0;
        let mut eur_c: i64 = 0;

        for line in &lines {
            assert!(line.amount_cents > 0);
            if str_bytes_eq(&line.currency, "USD") {
                match line.direction {
                    Direction::Debit => {
                        usd_d = usd_d
                            .checked_add(line.amount_cents)
                            .expect("validated sum fits i64");
                    }
                    Direction::Credit => {
                        usd_c = usd_c
                            .checked_add(line.amount_cents)
                            .expect("validated sum fits i64");
                    }
                }
            } else if str_bytes_eq(&line.currency, "EUR") {
                match line.direction {
                    Direction::Debit => {
                        eur_d = eur_d
                            .checked_add(line.amount_cents)
                            .expect("validated sum fits i64");
                    }
                    Direction::Credit => {
                        eur_c = eur_c
                            .checked_add(line.amount_cents)
                            .expect("validated sum fits i64");
                    }
                }
            } else {
                unreachable!();
            }
        }

        let mut usd_total: Option<&CurrencyTotal> = None;
        let mut eur_total: Option<&CurrencyTotal> = None;
        let mut i = 0;
        while i < totals.len() {
            if str_bytes_eq(&totals[i].0, "USD") {
                usd_total = Some(&totals[i].1);
            } else if str_bytes_eq(&totals[i].0, "EUR") {
                eur_total = Some(&totals[i].1);
            }
            i += 1;
        }

        if let Some(usd) = usd_total {
            assert!(usd.debit_cents > 0);
            assert_eq!(usd.debit_cents, usd.credit_cents);
            assert_eq!(usd.debit_cents, usd_d);
            assert_eq!(usd.credit_cents, usd_c);
        } else {
            assert_eq!(usd_d, 0);
            assert_eq!(usd_c, 0);
        }

        if let Some(eur) = eur_total {
            assert!(eur.debit_cents > 0);
            assert_eq!(eur.debit_cents, eur.credit_cents);
            assert_eq!(eur.debit_cents, eur_d);
            assert_eq!(eur.credit_cents, eur_c);
        } else {
            assert_eq!(eur_d, 0);
            assert_eq!(eur_c, 0);
        }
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
    let c2 = if kani::any::<bool>() { "USD" } else { "EUR" };
    let e2 = [
        EntryLine {
            account_code: "100".to_owned(),
            direction: Direction::Debit,
            amount_cents: amt2,
            currency: c2.to_owned(),
        },
        EntryLine {
            account_code: "400".to_owned(),
            direction: Direction::Credit,
            amount_cents: amt2,
            currency: c2.to_owned(),
        },
    ];

    let entries: [&[EntryLine]; 2] = [&e1, &e2];
    let (balances, total_debits, total_credits) = fold_balances_vec(entries.iter().copied())
        .expect("bounded balanced entries must not overflow");

    let mut usd_deb = 0i64;
    let mut eur_deb = 0i64;
    let mut i = 0;
    while i < total_debits.len() {
        if str_bytes_eq(&total_debits[i].0, "USD") {
            usd_deb = total_debits[i].1;
        } else if str_bytes_eq(&total_debits[i].0, "EUR") {
            eur_deb = total_debits[i].1;
        }
        i += 1;
    }

    let mut usd_cred = 0i64;
    let mut eur_cred = 0i64;
    let mut i = 0;
    while i < total_credits.len() {
        if str_bytes_eq(&total_credits[i].0, "USD") {
            usd_cred = total_credits[i].1;
        } else if str_bytes_eq(&total_credits[i].0, "EUR") {
            eur_cred = total_credits[i].1;
        }
        i += 1;
    }
    assert_eq!(usd_deb, usd_cred);
    assert_eq!(eur_deb, eur_cred);

    let mut usd_net = 0i64;
    let mut eur_net = 0i64;
    let mut i = 0;
    while i < balances.len() {
        let b = &balances[i];
        assert_eq!(b.net_cents, b.debit_cents - b.credit_cents);
        if str_bytes_eq(&b.currency, "USD") {
            usd_net += b.net_cents;
        } else if str_bytes_eq(&b.currency, "EUR") {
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
        idempotency_key: "k1".to_string(),
        source_service: "svc".to_string(),
        correlation_id: "c1".to_string(),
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
        idempotency_key: "k2".to_string(),
        source_service: "svc".to_string(),
        correlation_id: "c2".to_string(),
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
            let mut buf = [0u8; 64];
            buf.copy_from_slice(hash1.as_bytes());
            buf[0] = alt;
            // SAFETY: `hash1` is 64 ASCII hex bytes and `alt` is in `'0'..='9'`.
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
            let mut buf = [0u8; 64];
            buf.copy_from_slice(hash2.as_bytes());
            buf[0] = alt;
            // SAFETY: `hash2` is 64 ASCII hex bytes and `alt` is in `'0'..='9'`.
            e2.entry_hash = unsafe { String::from_utf8_unchecked(buf.to_vec()) };
            let res = verifier
                .step(&e2)
                .expect("tampered entry must fail verification");
            assert!(!res.valid);
        }
    }
}
