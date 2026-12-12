//! Transactional economy ledger.
//!
//! Balances are `i64` minor units. All mutations are serialised through one
//! mutex (one writer), validated before any change (so a failed transfer can
//! never leave a negative balance), written to an append-only journal with
//! `fsync` before the in-memory state changes, and idempotent by transaction
//! id so a retried job payout cannot pay twice.

use std::collections::{BTreeMap, HashMap};
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

pub type AccountId = String;
pub type TxId = String;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Transaction {
    pub id: TxId,
    pub from: Option<AccountId>,
    pub to: Option<AccountId>,
    pub amount: i64,
    pub memo: Option<String>,
}

impl Transaction {
    pub fn transfer(
        id: impl Into<TxId>,
        from: impl Into<AccountId>,
        to: impl Into<AccountId>,
        amount: i64,
    ) -> Self {
        Self {
            id: id.into(),
            from: Some(from.into()),
            to: Some(to.into()),
            amount,
            memo: None,
        }
    }

    pub fn deposit(id: impl Into<TxId>, to: impl Into<AccountId>, amount: i64) -> Self {
        Self {
            id: id.into(),
            from: None,
            to: Some(to.into()),
            amount,
            memo: None,
        }
    }

    pub fn withdraw(id: impl Into<TxId>, from: impl Into<AccountId>, amount: i64) -> Self {
        Self {
            id: id.into(),
            from: Some(from.into()),
            to: None,
            amount,
            memo: None,
        }
    }

    pub fn with_memo(mut self, memo: impl Into<String>) -> Self {
        self.memo = Some(memo.into());
        self
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Receipt {
    pub id: TxId,
    pub amount: i64,
    pub from_balance: Option<i64>,
    pub to_balance: Option<i64>,
}

#[derive(Debug, thiserror::Error)]
pub enum LedgerError {
    #[error("amount must be positive, got {0}")]
    NonPositiveAmount(i64),
    #[error("source and destination accounts must differ")]
    SameAccount,
    #[error("transaction needs at least one account")]
    NoAccount,
    #[error("invalid transaction/account id `{0}` (allowed: alphanumeric and `: - _ .`)")]
    InvalidId(String),
    #[error("insufficient funds in `{account}`: balance {balance}, requested {requested}")]
    InsufficientFunds {
        account: AccountId,
        balance: i64,
        requested: i64,
    },
    #[error("balance overflow on `{0}`")]
    Overflow(AccountId),
    #[error("transaction id `{0}` was reused with different contents")]
    DuplicateMismatch(TxId),
    #[error("journal i/o error: {0}")]
    Io(#[from] std::io::Error),
    #[error("corrupt journal line {line}: {reason}")]
    CorruptJournal { line: usize, reason: String },
}

#[derive(Debug)]
struct State {
    balances: BTreeMap<AccountId, i64>,
    applied: HashMap<TxId, (Transaction, Receipt)>,
}

/// A ledger with an optional write-ahead journal.
#[derive(Debug)]
pub struct Ledger {
    state: Mutex<State>,
    journal: Option<Journal>,
}

#[derive(Debug)]
struct Journal {
    path: PathBuf,
    file: Mutex<File>,
    fsync: bool,
}

impl Ledger {
    pub fn in_memory() -> Self {
        Self {
            state: Mutex::new(State {
                balances: BTreeMap::new(),
                applied: HashMap::new(),
            }),
            journal: None,
        }
    }

    /// Opens (or creates) a journal-backed ledger and replays it.
    pub fn open(path: impl AsRef<Path>, fsync: bool) -> Result<Self, LedgerError> {
        let path = path.as_ref().to_path_buf();
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let file = OpenOptions::new()
            .create(true)
            .append(true)
            .read(true)
            .open(&path)?;
        let ledger = Self {
            state: Mutex::new(State {
                balances: BTreeMap::new(),
                applied: HashMap::new(),
            }),
            journal: Some(Journal {
                path,
                file: Mutex::new(file),
                fsync,
            }),
        };
        ledger.replay()?;
        Ok(ledger)
    }

    fn replay(&self) -> Result<(), LedgerError> {
        let journal = self.journal.as_ref().expect("replay only with a journal");
        let bytes = std::fs::read(&journal.path)?;
        let mut state = self.state.lock().expect("economy ledger poisoned");
        let mut offset = 0usize;
        let mut line_number = 0usize;
        while offset < bytes.len() {
            let Some(rel) = bytes[offset..].iter().position(|b| *b == b'\n') else {
                break;
            };
            let line = &bytes[offset..offset + rel];
            offset += rel + 1;
            line_number += 1;
            if line.is_empty() {
                continue;
            }
            let line = std::str::from_utf8(line).map_err(|_| LedgerError::CorruptJournal {
                line: line_number,
                reason: "not utf-8".into(),
            })?;
            let fields: Vec<&str> = line.split('\t').collect();
            if fields.len() != 6 {
                return Err(LedgerError::CorruptJournal {
                    line: line_number,
                    reason: format!("expected 6 fields, got {}", fields.len()),
                });
            }
            let tx = Transaction {
                id: fields[0].to_string(),
                from: opt_account(fields[1]),
                to: opt_account(fields[2]),
                amount: fields[3].parse().map_err(|_| LedgerError::CorruptJournal {
                    line: line_number,
                    reason: "bad amount".into(),
                })?,
                memo: None,
            };
            let receipt = Receipt {
                id: tx.id.clone(),
                amount: tx.amount,
                from_balance: opt_i64(fields[4], line_number)?,
                to_balance: opt_i64(fields[5], line_number)?,
            };
            apply_to_state(&mut state, &tx, &receipt);
        }
        // A partial final line (no trailing newline) is a torn write from a
        // kill -9; it is ignored and truncated so future appends stay valid.
        if bytes.len() > offset {
            let file = OpenOptions::new().write(true).open(&journal.path)?;
            file.set_len(offset as u64)?;
            file.sync_all()?;
        }
        Ok(())
    }

    pub fn balance(&self, account: &str) -> i64 {
        self.state
            .lock()
            .expect("economy ledger poisoned")
            .balances
            .get(account)
            .copied()
            .unwrap_or(0)
    }

    pub fn balances(&self) -> BTreeMap<AccountId, i64> {
        self.state
            .lock()
            .expect("economy ledger poisoned")
            .balances
            .clone()
    }

    pub fn total_supply(&self) -> i64 {
        self.state
            .lock()
            .expect("economy ledger poisoned")
            .balances
            .values()
            .copied()
            .sum()
    }

    /// Applies a transaction atomically. Idempotent on the transaction id.
    pub fn apply(&self, tx: Transaction) -> Result<Receipt, LedgerError> {
        if tx.amount <= 0 {
            return Err(LedgerError::NonPositiveAmount(tx.amount));
        }
        if tx.from.is_none() && tx.to.is_none() {
            return Err(LedgerError::NoAccount);
        }
        if tx.from.is_some() && tx.from == tx.to {
            return Err(LedgerError::SameAccount);
        }
        validate_id(&tx.id)?;
        if let Some(from) = &tx.from {
            validate_id(from)?;
        }
        if let Some(to) = &tx.to {
            validate_id(to)?;
        }

        let mut state = self.state.lock().expect("economy ledger poisoned");
        if let Some((existing, receipt)) = state.applied.get(&tx.id) {
            if existing == &tx {
                return Ok(receipt.clone());
            }
            return Err(LedgerError::DuplicateMismatch(tx.id.clone()));
        }

        let from_balance = match &tx.from {
            Some(from) => {
                let balance = state.balances.get(from).copied().unwrap_or(0);
                let after = balance
                    .checked_sub(tx.amount)
                    .ok_or(LedgerError::Overflow(from.clone()))?;
                if after < 0 {
                    return Err(LedgerError::InsufficientFunds {
                        account: from.clone(),
                        balance,
                        requested: tx.amount,
                    });
                }
                Some(after)
            }
            None => None,
        };
        let to_balance = match &tx.to {
            Some(to) => {
                let balance = state.balances.get(to).copied().unwrap_or(0);
                Some(
                    balance
                        .checked_add(tx.amount)
                        .ok_or(LedgerError::Overflow(to.clone()))?,
                )
            }
            None => None,
        };

        let receipt = Receipt {
            id: tx.id.clone(),
            amount: tx.amount,
            from_balance,
            to_balance,
        };

        // Write-ahead: journal + fsync before the balances move.
        if let Some(journal) = &self.journal {
            let line = format!(
                "{}\t{}\t{}\t{}\t{}\t{}\n",
                tx.id,
                tx.from.as_deref().unwrap_or("-"),
                tx.to.as_deref().unwrap_or("-"),
                tx.amount,
                receipt
                    .from_balance
                    .map_or("-".to_string(), |v| v.to_string()),
                receipt
                    .to_balance
                    .map_or("-".to_string(), |v| v.to_string()),
            );
            let mut file = journal.file.lock().expect("journal poisoned");
            file.write_all(line.as_bytes())?;
            if journal.fsync {
                file.sync_all()?;
            }
        }

        apply_to_state(&mut state, &tx, &receipt);
        Ok(receipt)
    }

    pub fn transfer(
        &self,
        id: impl Into<TxId>,
        from: impl Into<AccountId>,
        to: impl Into<AccountId>,
        amount: i64,
    ) -> Result<Receipt, LedgerError> {
        self.apply(Transaction::transfer(id, from, to, amount))
    }

    pub fn deposit(
        &self,
        id: impl Into<TxId>,
        to: impl Into<AccountId>,
        amount: i64,
    ) -> Result<Receipt, LedgerError> {
        self.apply(Transaction::deposit(id, to, amount))
    }

    pub fn withdraw(
        &self,
        id: impl Into<TxId>,
        from: impl Into<AccountId>,
        amount: i64,
    ) -> Result<Receipt, LedgerError> {
        self.apply(Transaction::withdraw(id, from, amount))
    }
}

fn apply_to_state(state: &mut State, tx: &Transaction, receipt: &Receipt) {
    if let (Some(from), Some(after)) = (&tx.from, receipt.from_balance) {
        state.balances.insert(from.clone(), after);
    }
    if let (Some(to), Some(after)) = (&tx.to, receipt.to_balance) {
        state.balances.insert(to.clone(), after);
    }
    state
        .applied
        .insert(tx.id.clone(), (tx.clone(), receipt.clone()));
}

fn opt_account(value: &str) -> Option<AccountId> {
    (value != "-").then(|| value.to_string())
}

fn opt_i64(value: &str, line: usize) -> Result<Option<i64>, LedgerError> {
    if value == "-" {
        return Ok(None);
    }
    value
        .parse::<i64>()
        .map(Some)
        .map_err(|_| LedgerError::CorruptJournal {
            line,
            reason: format!("bad balance `{value}`"),
        })
}

fn validate_id(id: &str) -> Result<(), LedgerError> {
    if id.is_empty()
        || !id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, ':' | '-' | '_' | '.'))
    {
        return Err(LedgerError::InvalidId(id.to_string()));
    }
    Ok(())
}
