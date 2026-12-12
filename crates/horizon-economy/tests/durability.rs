use horizon_economy::{Ledger, LedgerError};

#[test]
fn journal_replays_after_restart_and_stays_idempotent() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("economy.journal");
    {
        let ledger = Ledger::open(&path, true).unwrap();
        ledger.deposit("seed", "alice", 500).unwrap();
        ledger.transfer("job-1", "alice", "bob", 200).unwrap();
        assert_eq!(ledger.balance("alice"), 300);
    }
    {
        let ledger = Ledger::open(&path, true).unwrap();
        assert_eq!(ledger.balance("alice"), 300);
        assert_eq!(ledger.balance("bob"), 200);
        let receipt = ledger.transfer("job-1", "alice", "bob", 200).unwrap();
        assert_eq!(receipt.from_balance, Some(300));
        assert_eq!(ledger.balance("alice"), 300);
        ledger.transfer("job-2", "bob", "alice", 50).unwrap();
    }
    {
        let ledger = Ledger::open(&path, false).unwrap();
        assert_eq!(ledger.balance("alice"), 350);
        assert_eq!(ledger.balance("bob"), 150);
        assert_eq!(ledger.total_supply(), 500);
    }
}

#[test]
fn torn_final_journal_line_is_ignored_and_truncated() {
    use std::io::Write;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("economy.journal");
    {
        let mut file = std::fs::File::create(&path).unwrap();
        file.write_all(b"seed\t-\talice\t100\t-\t100\n").unwrap();
        // A kill -9 mid-append leaves no trailing newline.
        file.write_all(b"torn\talice\tbob\t5").unwrap();
        file.sync_all().unwrap();
    }
    let ledger = Ledger::open(&path, true).unwrap();
    assert_eq!(ledger.balance("alice"), 100);
    assert_eq!(ledger.balance("bob"), 0);
    ledger.transfer("after", "alice", "bob", 10).unwrap();
    assert_eq!(ledger.balance("alice"), 90);
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(
        !text.contains("torn"),
        "torn line must be truncated: {text:?}"
    );
    assert!(text.ends_with('\n'));
}

#[test]
fn corrupt_complete_journal_line_fails_loudly() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("economy.journal");
    std::fs::write(&path, b"this is not a ledger line\n").unwrap();
    let err = Ledger::open(&path, true).unwrap_err();
    assert!(matches!(err, LedgerError::CorruptJournal { line: 1, .. }));
}
