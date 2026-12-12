use horizon_economy::{Ledger, LedgerError, Transaction};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

#[test]
fn transfer_deposit_withdraw_keep_the_books_balanced() {
    let ledger = Ledger::in_memory();
    ledger.deposit("seed", "alice", 1_000).unwrap();
    assert_eq!(ledger.balance("alice"), 1_000);

    let receipt = ledger.transfer("pay-1", "alice", "bob", 250).unwrap();
    assert_eq!(receipt.from_balance, Some(750));
    assert_eq!(receipt.to_balance, Some(250));
    assert_eq!(ledger.balance("alice"), 750);
    assert_eq!(ledger.balance("bob"), 250);

    ledger.withdraw("fee", "bob", 50).unwrap();
    assert_eq!(ledger.balance("bob"), 200);
    assert_eq!(ledger.total_supply(), 950);
    assert_eq!(ledger.balance("nobody"), 0);
}

#[test]
fn insufficient_funds_is_atomic_and_cannot_go_negative() {
    let ledger = Ledger::in_memory();
    ledger.deposit("seed", "alice", 100).unwrap();
    let err = ledger
        .transfer("too-much", "alice", "bob", 101)
        .unwrap_err();
    assert!(matches!(
        err,
        LedgerError::InsufficientFunds {
            balance: 100,
            requested: 101,
            ..
        }
    ));
    assert_eq!(ledger.balance("alice"), 100);
    assert_eq!(ledger.balance("bob"), 0);
    assert_eq!(ledger.total_supply(), 100);

    ledger.transfer("exact", "alice", "bob", 100).unwrap();
    assert_eq!(ledger.balance("alice"), 0);
    assert_eq!(ledger.balance("bob"), 100);
}

#[test]
fn invalid_transactions_are_rejected_before_mutation() {
    let ledger = Ledger::in_memory();
    ledger.deposit("seed", "alice", 10).unwrap();
    assert!(matches!(
        ledger.transfer("x", "alice", "alice", 1),
        Err(LedgerError::SameAccount)
    ));
    assert!(matches!(
        ledger.transfer("x", "alice", "bob", 0),
        Err(LedgerError::NonPositiveAmount(0))
    ));
    assert!(matches!(
        ledger.transfer("bad id", "alice", "bob", 1),
        Err(LedgerError::InvalidId(_))
    ));
    assert!(matches!(
        ledger.apply(Transaction {
            id: "no-account".into(),
            from: None,
            to: None,
            amount: 1,
            memo: None,
        }),
        Err(LedgerError::NoAccount)
    ));
    assert_eq!(ledger.balance("alice"), 10);
}

#[test]
fn overflow_is_rejected_without_changing_balances() {
    let ledger = Ledger::in_memory();
    ledger.deposit("max", "alice", i64::MAX).unwrap();
    assert!(matches!(
        ledger.deposit("more", "alice", 1),
        Err(LedgerError::Overflow(_))
    ));
    assert_eq!(ledger.balance("alice"), i64::MAX);
}

#[test]
fn transaction_ids_are_idempotent_and_mismatch_is_rejected() {
    let ledger = Ledger::in_memory();
    ledger.deposit("seed", "alice", 500).unwrap();
    let first = ledger.transfer("job-42", "alice", "bob", 100).unwrap();
    let retry = ledger.transfer("job-42", "alice", "bob", 100).unwrap();
    assert_eq!(first, retry);
    assert_eq!(ledger.balance("alice"), 400);
    assert_eq!(ledger.balance("bob"), 100);

    let mismatch = ledger.transfer("job-42", "alice", "bob", 200).unwrap_err();
    assert!(matches!(mismatch, LedgerError::DuplicateMismatch(id) if id == "job-42"));
    assert_eq!(ledger.balance("alice"), 400);
}

#[test]
fn concurrent_transfers_never_go_negative_and_conserve_supply() {
    let ledger = Arc::new(Ledger::in_memory());
    ledger.deposit("seed", "alice", 10_000).unwrap();
    let successes = Arc::new(AtomicUsize::new(0));

    let mut handles = Vec::new();
    for thread in 0..8 {
        let ledger = Arc::clone(&ledger);
        let successes = Arc::clone(&successes);
        handles.push(std::thread::spawn(move || {
            for i in 0..150 {
                let id = format!("t{thread}-{i}");
                if ledger.transfer(id, "alice", "bob", 10).is_ok() {
                    successes.fetch_add(1, Ordering::Relaxed);
                }
            }
        }));
    }
    for handle in handles {
        handle.join().unwrap();
    }

    let moved = 10 * successes.load(Ordering::Relaxed) as i64;
    assert_eq!(ledger.balance("alice"), 10_000 - moved);
    assert_eq!(ledger.balance("bob"), moved);
    assert!(ledger.balance("alice") >= 0, "negative balance race");
    assert_eq!(ledger.total_supply(), 10_000);
    assert_eq!(successes.load(Ordering::Relaxed), 1_000, "all 1000 fit");
}
