//! Where a venue's preflight reads an account's kill switch (check 1,
//! `stock_execution::preflight` "kill switch": new BUY/ADD refused, a
//! protective SELL/REDUCE passes with its warning).
//!
//! The kill is a per-account row of `runtime.sqlite` whose single writer is
//! `stock-runtime` (`ARCHITECTURE.md` §5-2), and execd re-checks execution
//! safety right before a send (§3, the `stock-execd` row): so execd reads the
//! runtime's own rows through, with the reader runtime admission uses
//! (`service::durable::control::kill_view`) — never a second copy that could
//! lag the first. Each account answers for itself: one account's kill never
//! holds another's orders, whatever venue prices them (`plan/LIVE.md` LIVE-13 —
//! a Shadow account and a paper account share their market's tape).
//!
//! # A switch that does not read is not a kill
//!
//! A read that cannot be made — the database does not open, a lock outlasts
//! the busy wait, a row contradicts its partner or its receipt — is
//! [`KillRead::Unreadable`], with why: fail-closed for new risk, yet neither
//! a kill nor a refusal (§5-9: 판독 불가 = 차단). The venue holds a new-risk
//! order unsent — its preflight answers nothing, the host refuses the drive
//! and the intent stays queued for the next one — so a lock that outlasted
//! 250 ms delays a BUY instead of refusing it for good; a protective
//! SELL/REDUCE passes as under a kill. The driver states the reason among the
//! tick's faults (`KILL_SOURCE_UNREADABLE`), apart from a kill an operator
//! engaged (`safety-auditor` 2026-10-11).

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use rusqlite::{Connection, OpenFlags};
use stock_position::KillState;

use super::KillView;

/// The fault code a kill switch that does not read is stated under.
pub const KILL_SOURCE_UNREADABLE: &str = "KILL_SOURCE_UNREADABLE";

/// What a read of an account's kill switch found (module doc).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum KillRead {
    /// Nobody engaged it, or it was released: new risk may go.
    Clear,
    /// Engaged: new risk is refused, a protective exit passes (check 1).
    Engaged,
    /// The read could not be made, with why: a new-risk order is held unsent
    /// until a read answers, a protective exit passes as under a kill.
    Unreadable(String),
}

impl KillRead {
    /// The preflight's kill state for an order that adds risk
    /// (`risk_increasing`) or protects: `Err` holds a new-risk order whose
    /// account's switch does not read (module doc).
    ///
    /// # Errors
    ///
    /// `KILL_SOURCE_UNREADABLE: …` for a new-risk order on an unreadable
    /// switch.
    pub fn for_order(&self, risk_increasing: bool) -> Result<KillState, String> {
        match self {
            KillRead::Clear => Ok(KillState::Clear),
            KillRead::Engaged => Ok(KillState::Engaged),
            KillRead::Unreadable(why) if risk_increasing => Err(format!(
                "{KILL_SOURCE_UNREADABLE}: {why} — the order is held until the kill switch reads"
            )),
            KillRead::Unreadable(_) => Ok(KillState::Engaged),
        }
    }
}

/// An account's kill switch as a venue's preflight reads it.
pub trait KillSource: Send + Sync {
    /// `account_id`'s kill switch now.
    fn kill(&self, account_id: &str) -> KillRead;

    /// `account_id`'s kill switch for an order of `strategy` (the plan's
    /// strategy id, when known) on `instrument` (lead 46 2026-10-13): engaged
    /// when the account's kill is, or a scoped kill of that strategy or that
    /// instrument is. A source that keeps no scoped kills answers the
    /// account's.
    fn kill_scoped(&self, account_id: &str, strategy: Option<&str>, instrument: &str) -> KillRead {
        let _ = (strategy, instrument);
        self.kill(account_id)
    }

    /// Why the last read could not be made, while the source does not read
    /// (the driver's `KILL_SOURCE_UNREADABLE` fault); `None` once a read
    /// answered again.
    fn unreadable(&self) -> Option<String> {
        None
    }
}

/// No source: every account clear — a venue no deployment wired (a test
/// harness, a research replay that has no runtime). Execd's production
/// composition reads the runtime ([`RuntimeKillReader`],
/// `ShadowExecd::reading_kills`).
#[derive(Clone, Copy, Debug, Default)]
pub struct NoKillSource;

impl KillSource for NoKillSource {
    fn kill(&self, _account_id: &str) -> KillRead {
        KillRead::Clear
    }
}

/// The runtime's control rows (`kill_switch` and `human_account_control` of
/// `runtime.sqlite`), read only, through the reader runtime admission uses:
/// no rows and a clear switch are [`KillRead::Clear`], an engaged switch
/// [`KillRead::Engaged`]; a row missing its partner or its receipt, a failed
/// read (a lock that outlasted the 250 ms busy wait included) and a database
/// that does not open are [`KillRead::Unreadable`]. The connection is opened
/// at the first read, and again after a read that could not be made sense of
/// — a database migrated under the reader is not read through an old handle.
#[derive(Debug)]
pub struct RuntimeKillReader {
    path: PathBuf,
    conn: Mutex<Option<Connection>>,
    /// Why the last read failed; cleared by a read that answers.
    failed: Mutex<Option<String>>,
}

impl RuntimeKillReader {
    /// A reader of the runtime database at `path`; nothing is opened yet.
    pub fn new(path: impl Into<PathBuf>) -> RuntimeKillReader {
        RuntimeKillReader {
            path: path.into(),
            conn: Mutex::new(None),
            failed: Mutex::new(None),
        }
    }

    fn open(path: &Path) -> Option<Connection> {
        let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY).ok()?;
        conn.busy_timeout(std::time::Duration::from_millis(250))
            .ok()?;
        conn.pragma_update(None, "query_only", true).ok()?;
        Some(conn)
    }

    fn read(&self, account_id: &str) -> KillRead {
        let Ok(mut held) = self.conn.lock() else {
            return KillRead::Unreadable("the reader's lock is poisoned".to_owned());
        };
        if held.is_none() {
            *held = RuntimeKillReader::open(&self.path);
        }
        let Some(conn) = held.as_ref() else {
            return KillRead::Unreadable(format!("{} does not open", self.path.display()));
        };
        let (view, _paused) = crate::service::durable::control::kill_view(conn, account_id);
        match view {
            KillView::Unreadable => {
                *held = None;
                KillRead::Unreadable(format!(
                    "the kill rows of {account_id} in {} could not be read (a lock past the busy \
                     wait, or a row that contradicts its partner or receipt)",
                    self.path.display()
                ))
            }
            view if view.blocks_new_risk() => KillRead::Engaged,
            _ => KillRead::Clear,
        }
    }
}

impl RuntimeKillReader {
    /// The account's engaged scoped kills; `Err` = why they cannot be read.
    fn scopes(&self, account_id: &str) -> Result<std::collections::BTreeSet<String>, String> {
        let Ok(mut held) = self.conn.lock() else {
            return Err("the reader's lock is poisoned".to_owned());
        };
        if held.is_none() {
            *held = RuntimeKillReader::open(&self.path);
        }
        let Some(conn) = held.as_ref() else {
            return Err(format!("{} does not open", self.path.display()));
        };
        crate::service::durable::control::engaged_scopes(conn, account_id).map_err(|error| {
            *held = None;
            format!(
                "the scoped kills of {account_id} in {} could not be read: {error}",
                self.path.display()
            )
        })
    }

    fn noted(&self, read: KillRead) -> KillRead {
        if let Ok(mut failed) = self.failed.lock() {
            *failed = match &read {
                KillRead::Unreadable(why) => Some(why.clone()),
                KillRead::Clear | KillRead::Engaged => None,
            };
        }
        read
    }
}

impl KillSource for RuntimeKillReader {
    fn kill(&self, account_id: &str) -> KillRead {
        self.noted(self.read(account_id))
    }

    fn kill_scoped(&self, account_id: &str, strategy: Option<&str>, instrument: &str) -> KillRead {
        let read = self.read(account_id);
        if read != KillRead::Clear {
            return self.noted(read);
        }
        let read = match self.scopes(account_id) {
            Err(why) => KillRead::Unreadable(why),
            Ok(scopes) => {
                let hit = strategy.is_some_and(|id| scopes.contains(&format!("STRATEGY:{id}")))
                    || scopes.contains(&format!("INSTRUMENT:{instrument}"));
                if hit {
                    KillRead::Engaged
                } else {
                    KillRead::Clear
                }
            }
        };
        self.noted(read)
    }

    fn unreadable(&self) -> Option<String> {
        self.failed.lock().ok().and_then(|failed| failed.clone())
    }
}
