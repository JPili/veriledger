use proptest::prelude::*;
use serde_json::json;
use tokio::runtime::Runtime;

use veriledger::domain::AppendEntryInput;
use veriledger::domain::accounting::{Direction, EntryLine, fold_balances, validate_lines};
use veriledger::domain::canonical::build_canonical_json;
use veriledger::domain::merkle::{flip_safe_ascii_bit, verify_entries};
use veriledger::error::LedgerError;
use veriledger::storage::LedgerStore;
use veriledger::storage::memory::InMemoryStore;

fn arb_currency() -> impl Strategy<Value = String> {
    prop_oneof![
        Just("EUR".to_string()),
        Just("USD".to_string()),
        Just("JPY".to_string()),
        Just("GBP".to_string()),
    ]
}

fn arb_balanced_lines() -> impl Strategy<Value = Vec<EntryLine>> {
    (
        arb_currency(),
        prop::collection::vec(1i64..=1_000_000_000i64, 1..=6),
    )
        .prop_map(|(currency, amounts)| {
            let total: i64 = amounts.iter().sum();
            let mut lines: Vec<EntryLine> = amounts
                .into_iter()
                .enumerate()
                .map(|(i, amt)| EntryLine {
                    account_code: format!("100{i}:Asset"),
                    direction: Direction::Debit,
                    amount_cents: amt,
                    currency: currency.clone(),
                })
                .collect();
            lines.push(EntryLine {
                account_code: "4000:Revenue".to_string(),
                direction: Direction::Credit,
                amount_cents: total,
                currency,
            });
            lines
        })
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(10_000))]

    #[test]
    fn prop_i64_overflow_rejected(
        a in (i64::MAX / 2 + 1)..=i64::MAX,
        b in (i64::MAX / 2 + 1)..=i64::MAX,
    ) {
        prop_assume!(a.checked_add(b).is_none());
        let lines = vec![
            EntryLine {
                account_code: "1000:Cash".to_string(),
                direction: Direction::Debit,
                amount_cents: a,
                currency: "USD".to_string(),
            },
            EntryLine {
                account_code: "1001:Reserve".to_string(),
                direction: Direction::Debit,
                amount_cents: b,
                currency: "USD".to_string(),
            },
            EntryLine {
                account_code: "4000:Equity".to_string(),
                direction: Direction::Credit,
                amount_cents: i64::MAX,
                currency: "USD".to_string(),
            },
        ];
        let err = validate_lines(&lines).unwrap_err();
        let is_overflow = matches!(err, LedgerError::IntegerOverflow { .. });
        prop_assert!(is_overflow, "expected IntegerOverflow, got {err:?}");

        // Also verify fold_balances rejects overflow
        let overflow_lines = vec![
            EntryLine {
                account_code: "1000:Cash".to_string(),
                direction: Direction::Debit,
                amount_cents: a,
                currency: "USD".to_string(),
            },
            EntryLine {
                account_code: "1000:Cash".to_string(),
                direction: Direction::Debit,
                amount_cents: b,
                currency: "USD".to_string(),
            },
        ];
        let fold_err = fold_balances([overflow_lines.as_slice()]).unwrap_err();
        let is_fold_overflow = matches!(fold_err, LedgerError::IntegerOverflow { .. });
        prop_assert!(is_fold_overflow, "expected IntegerOverflow, got {fold_err:?}");
    }

    #[test]
    fn prop_zero_sum_conservation_and_imbalance_rejection(
        lines in arb_balanced_lines(),
        delta in 1i64..=10_000i64,
    ) {
        let totals = validate_lines(&lines).expect("balanced lines must pass");
        for (_cur, tot) in totals {
            prop_assert_eq!(tot.debit_cents, tot.credit_cents);
            prop_assert!(tot.debit_cents > 0);
        }

        let mut unbalanced = lines.clone();
        unbalanced[0].amount_cents = unbalanced[0].amount_cents.saturating_add(delta);
        let err = validate_lines(&unbalanced).unwrap_err();
        let is_unbalanced = matches!(err, LedgerError::UnbalancedEntry { .. });
        prop_assert!(is_unbalanced, "expected UnbalancedEntry, got {err:?}");

        let mut non_positive = lines;
        non_positive[0].amount_cents = 0;
        let err_zero = validate_lines(&non_positive).unwrap_err();
        let is_non_pos = matches!(
            err_zero,
            LedgerError::Validation { code: "NON_POSITIVE_AMOUNT", .. }
        );
        prop_assert!(is_non_pos, "expected NON_POSITIVE_AMOUNT, got {err_zero:?}");
    }

    #[test]
    fn prop_single_bit_mutation_pinpoints_exact_seq(
        chain_len in 1usize..=8,
        target_idx in 0usize..8,
        field_choice in 0u8..3,
        bit_pos in 0u8..8,
    ) {
        let rt = Runtime::new().expect("tokio runtime");
        let store = InMemoryStore::new();
        let mut entries = rt.block_on(async {
            let mut out = Vec::with_capacity(chain_len);
            for i in 0..chain_len {
                let input = AppendEntryInput {
                    idempotency_key: format!("prop-seq-{i}"),
                    source_service: "proptest".to_string(),
                    correlation_id: format!("corr-{i}"),
                    lines: vec![
                        EntryLine {
                            account_code: "1000:Cash".to_string(),
                            direction: Direction::Debit,
                            amount_cents: (i as i64 + 1) * 500,
                            currency: "EUR".to_string(),
                        },
                        EntryLine {
                            account_code: "4000:Sales".to_string(),
                            direction: Direction::Credit,
                            amount_cents: (i as i64 + 1) * 500,
                            currency: "EUR".to_string(),
                        },
                    ],
                    metadata: json!({ "b": 2, "a": { "z": i, "m": "日本語テスト" } }),
                };
                let res = store.append_entry(input, "veriledger.audit.v1", None).await.expect("append");
                out.push(res.entry);
            }
            out
        });

        let clean = verify_entries(entries.iter());
        prop_assert!(clean.valid);

        let idx = target_idx % chain_len;
        let expected_corrupted_seq = entries[idx].seq;

        match field_choice {
            0 => {
                let (mutated, _, _) = flip_safe_ascii_bit(&entries[idx].canonical_json)
                    .expect("safe ascii bit flip");
                entries[idx].canonical_json = mutated;
            }
            1 => {
                let mut bytes = entries[idx].timestamp_utc.as_bytes().to_vec();
                let pos = bytes.len() - 2;
                bytes[pos] ^= 1 << (bit_pos % 3); // stays ASCII
                if bytes == entries[idx].timestamp_utc.as_bytes() {
                    bytes[pos] ^= 0x01;
                }
                entries[idx].timestamp_utc = String::from_utf8(bytes).expect("ascii");
            }
            _ => {
                let mut bytes = entries[idx].entry_hash.as_bytes().to_vec();
                bytes[0] = if bytes[0] == b'0' { b'1' } else { b'0' };
                entries[idx].entry_hash = String::from_utf8(bytes).expect("hex");
            }
        }

        let res = verify_entries(entries.iter());
        prop_assert!(!res.valid);
        prop_assert_eq!(res.corrupted_seq, Some(expected_corrupted_seq));
    }

    #[test]
    fn prop_idempotency_and_out_of_order_replay(
        amt_a in 100i64..=50_000i64,
        amt_b in 100i64..=50_000i64,
        k1 in "[a-z]{3,8}",
        k2 in "[a-z]{3,8}",
    ) {
        prop_assume!(k1 != k2);
        let rt = Runtime::new().expect("tokio runtime");
        let store = InMemoryStore::new();

        rt.block_on(async {
            let input1 = AppendEntryInput {
                idempotency_key: "idem-key-1".to_string(),
                source_service: "svc-a".to_string(),
                correlation_id: "c1".to_string(),
                lines: vec![
                    EntryLine {
                        account_code: "1000:Cash".to_string(),
                        direction: Direction::Debit,
                        amount_cents: amt_a,
                        currency: "USD".to_string(),
                    },
                    EntryLine {
                        account_code: "4000:Rev".to_string(),
                        direction: Direction::Credit,
                        amount_cents: amt_a,
                        currency: "USD".to_string(),
                    },
                ],
                metadata: json!({ k1.clone(): 1, k2.clone(): { "y": 2, "x": 1 } }),
            };

            let first = store.append_entry(input1.clone(), "t", None).await.expect("first");
            assert!(!first.idempotent_replay);

            // Identical retry with reversed JSON key order must produce identical canonical_json & replay
            let mut input1_reordered = input1.clone();
            input1_reordered.metadata = json!({ k2.clone(): { "x": 1, "y": 2 }, k1.clone(): 1 });
            let retry = store.append_entry(input1_reordered, "t", None).await.expect("retry");
            assert!(retry.idempotent_replay);
            assert_eq!(retry.entry.seq, first.entry.seq);
            assert_eq!(retry.entry.entry_hash, first.entry.entry_hash);

            // Conflicting payload on same idempotency key must fail with IdempotencyConflict
            let mut conflicting = input1;
            conflicting.lines[0].amount_cents = amt_a + 1;
            conflicting.lines[1].amount_cents = amt_a + 1;
            let conflict_err = store.append_entry(conflicting, "t", None).await.unwrap_err();
            assert!(matches!(conflict_err, LedgerError::IdempotencyConflict { .. }));

            // Second distinct entry
            let input2 = AppendEntryInput {
                idempotency_key: "idem-key-2".to_string(),
                source_service: "svc-b".to_string(),
                correlation_id: "c2".to_string(),
                lines: vec![
                    EntryLine {
                        account_code: "1000:Cash".to_string(),
                        direction: Direction::Debit,
                        amount_cents: amt_b,
                        currency: "USD".to_string(),
                    },
                    EntryLine {
                        account_code: "4000:Rev".to_string(),
                        direction: Direction::Credit,
                        amount_cents: amt_b,
                        currency: "USD".to_string(),
                    },
                ],
                metadata: json!({}),
            };
            let second = store.append_entry(input2, "t", None).await.expect("second");
            assert_eq!(second.entry.seq, 2);

            // Canonical JSON determinism test
            let totals = validate_lines(&first.entry.lines).expect("valid");
            let c1 = build_canonical_json("k", "s", &first.entry.lines, &totals, &json!({ "b": 1, "a": 2 })).expect("c1");
            let c2 = build_canonical_json("k", "s", &first.entry.lines, &totals, &json!({ "a": 2, "b": 1 })).expect("c2");
            assert_eq!(c1, c2);

            // Point-in-time replay at seq=1 vs seq=1..=2
            let r1 = store.replay_by_seq(1, 1).await.expect("r1");
            assert_eq!(r1.total_debits_by_currency.get("USD"), Some(&amt_a));
            let r2 = store.replay_by_seq(1, 2).await.expect("r2");
            assert_eq!(r2.total_debits_by_currency.get("USD"), Some(&(amt_a + amt_b)));
        });
    }
}
