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
//! a Shadow account and a paper account share their market's tape). A row the
//! read cannot make sense of, or a database that does not open, is engaged
//! (§5-9: 판독 불가 = 차단).

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use rusqlite::{Connection, OpenFlags};
use stock_position::KillState;

use super::KillView;

/// An account's kill switch as a venue's preflight reads it.
pub trait KillSource: Send + Sync {
    /// `account_id`'s kill switch now: [`KillState::Engaged`] whenever it
    /// refuses new risk.
    fn kill(&self, account_id: &str) -> KillState;
}

/// No source: every account clear — a venue no deployment wired (a test
/// harness, a research replay that has no runtime). Execd's production
/// composition reads the runtime ([`RuntimeKillReader`],
/// `ShadowExecd::reading_kills`).
#[derive(Clone, Copy, Debug, Default)]
pub struct NoKillSource;

impl KillSource for NoKillSource {
    fn kill(&self, _account_id: &str) -> KillState {
        KillState::Clear
    }
}

/// The runtime's control rows (`kill_switch` and `human_account_control` of
/// `runtime.sqlite`), read only, through the reader runtime admission uses:
/// no rows and a clear switch are [`KillState::Clear`]; an engaged switch, a
/// row missing its partner or its receipt, a failed read and a database that
/// does not open are [`KillState::Engaged`]. The connection is opened at the
/// first read, and again after a read that could not be made sense of — a
/// database migrated under the reader is not read through an old handle.
#[derive(Debug)]
pub struct RuntimeKillReader {
    path: PathBuf,
    conn: Mutex<Option<Connection>>,
}

impl RuntimeKillReader {
    /// A reader of the runtime database at `path`; nothing is opened yet.
    pub fn new(path: impl Into<PathBuf>) -> RuntimeKillReader {
        RuntimeKillReader {
            path: path.into(),
            conn: Mutex::new(None),
        }
    }

    fn open(path: &Path) -> Option<Connection> {
        let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY).ok()?;
        conn.busy_timeout(std::time::Duration::from_millis(250))
            .ok()?;
        conn.pragma_update(None, "query_only", true).ok()?;
        Some(conn)
    }
}

impl KillSource for RuntimeKillReader {
    fn kill(&self, account_id: &str) -> KillState {
        let Ok(mut held) = self.conn.lock() else {
            return KillState::Engaged;
        };
        if held.is_none() {
            *held = RuntimeKillReader::open(&self.path);
        }
        let Some(conn) = held.as_ref() else {
            return KillState::Engaged;
        };
        let (view, _paused) = crate::service::durable::control::kill_view(conn, account_id);
        if view == KillView::Unreadable {
            *held = None;
        }
        if view.blocks_new_risk() {
            KillState::Engaged
        } else {
            KillState::Clear
        }
    }
}
