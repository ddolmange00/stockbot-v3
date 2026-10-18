//! `desk_interest_copy.v1`: the owner's interest list (C10) as the collector reads it — the desk
//! server's copy of its ledger in the runtime state directory (lead decision 2026-10-18, path (가)).
//!
//! ```text
//!  stock-surface serve (POST /api/v1/interest · serve start) ──atomic write──▶
//!      <state-dir>/desk_interest_copy.v1.json ──read every plan──▶ stock-stream (investor poll)
//! ```
//!
//! The list itself is the desk's ledger below the desk's `--repo-root` (`stock-host`
//! `surface_http::interest_list`, `desk_interest.sqlite`); the collector reads only the state
//! directory and the lake, so the desk writes this copy beside `ui_demand.v2.json`, one writer (the
//! desk server), one reader (the collector), temp-file-and-rename.
//!
//! # Not a lease
//!
//! Unlike `ui_demand` the copy does not expire: the list is the owner's standing choice, not a page
//! someone is looking at, and it holds while the desk is closed. The desk rewrites it after every
//! list command and when it starts; a desk whose ledger does not read writes nothing (the last
//! readable list stands — an unreadable ledger never empties the collection targets), and says why
//! on its own model.
//!
//! # What it may cost
//!
//! Only the investor poll reads it (`crate::investor_intraday::targets_with_interest`): interest
//! names join the poll after the runner's claims, within its cap, and every name the cap leaves out
//! is counted on the collector's health. No socket slot, no order, no candidate.

use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::StreamError;

/// Schema tag of the document.
pub const DESK_INTEREST_SCHEMA: &str = "desk_interest_copy.v1";
/// File name below the state directory.
pub const DESK_INTEREST_FILE: &str = "desk_interest_copy.v1.json";
/// Symbols a market's list may carry (the ledger's own `ACTIVE_MAX`).
pub const DESK_INTEREST_MAX: usize = 200;

/// The copy (module doc).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeskInterestCopy {
    /// Always [`DESK_INTEREST_SCHEMA`].
    pub schema: String,
    /// When the desk wrote it.
    pub produced_at_ns: i64,
    /// Who wrote it (`stock-surface serve`).
    pub producer: String,
    /// The KR list in the owner's order (six-character codes).
    pub kr: Vec<String>,
    /// The US list in the owner's order (tickers).
    pub us: Vec<String>,
}

/// `<state_dir>/desk_interest_copy.v1.json`.
pub fn desk_interest_path(state_dir: &Path) -> PathBuf {
    state_dir.join(DESK_INTEREST_FILE)
}

impl DeskInterestCopy {
    /// Parses and checks a copy: the schema, each list within [`DESK_INTEREST_MAX`], every symbol a
    /// non-empty, trimmed, printable token of at most 16 characters, each once.
    ///
    /// # Errors
    ///
    /// The JSON error, or which rule the document breaks.
    pub fn parse(bytes: &[u8]) -> Result<DeskInterestCopy, StreamError> {
        let copy: DeskInterestCopy =
            serde_json::from_slice(bytes).map_err(|error| StreamError::Config {
                field: "desk interest copy",
                reason: error.to_string(),
            })?;
        copy.check()?;
        Ok(copy)
    }

    /// The rules [`DeskInterestCopy::parse`] holds a copy to — the writer checks them too
    /// ([`DeskInterestCopy::write`]), so a copy the reader would refuse is never written.
    ///
    /// # Errors
    ///
    /// Which rule the document breaks.
    pub fn check(&self) -> Result<(), StreamError> {
        let copy = self;
        let refuse = |reason: String| StreamError::Config {
            field: "desk interest copy",
            reason,
        };
        if copy.schema != DESK_INTEREST_SCHEMA {
            return Err(refuse(format!(
                "schema {:?}, not {DESK_INTEREST_SCHEMA}",
                copy.schema
            )));
        }
        for (market, list) in [("KR", &copy.kr), ("US", &copy.us)] {
            if list.len() > DESK_INTEREST_MAX {
                return Err(refuse(format!(
                    "{market}: {} symbols (at most {DESK_INTEREST_MAX})",
                    list.len()
                )));
            }
            let mut seen = std::collections::BTreeSet::new();
            for symbol in list {
                let ok = !symbol.is_empty()
                    && symbol.len() <= 16
                    && symbol.trim() == symbol
                    && symbol.chars().all(|c| c.is_ascii_graphic());
                if !ok {
                    return Err(refuse(format!("{market}: symbol {symbol:?}")));
                }
                if !seen.insert(symbol.as_str()) {
                    return Err(refuse(format!("{market}: {symbol} twice")));
                }
            }
        }
        Ok(())
    }

    /// The copy below `state_dir`, `Ok(None)` when the desk has not written one.
    ///
    /// # Errors
    ///
    /// The OS error of an unreadable file; [`DeskInterestCopy::parse`]'s.
    pub fn read(state_dir: &Path) -> Result<Option<DeskInterestCopy>, StreamError> {
        let path = desk_interest_path(state_dir);
        match std::fs::read(&path) {
            Ok(bytes) => DeskInterestCopy::parse(&bytes).map(Some),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(StreamError::Config {
                field: "desk interest copy",
                reason: format!("{}: {error}", path.display()),
            }),
        }
    }

    /// Writes `<state-dir>/desk_interest_copy.v1.json` by temp file, sync and rename — after the
    /// reader's own rules ([`DeskInterestCopy::check`]).
    ///
    /// # Errors
    ///
    /// A copy that breaks a rule; the OS error from creating, writing, syncing or renaming.
    pub fn write(&self, state_dir: &Path) -> io::Result<()> {
        self.check().map_err(io::Error::other)?;
        let bytes = serde_json::to_vec_pretty(self).map_err(io::Error::other)?;
        super::demand::write_atomic(state_dir, DESK_INTEREST_FILE, &bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn copy(kr: &[&str]) -> DeskInterestCopy {
        DeskInterestCopy {
            schema: DESK_INTEREST_SCHEMA.to_string(),
            produced_at_ns: 1,
            producer: "test".to_string(),
            kr: kr.iter().map(|s| (*s).to_string()).collect(),
            us: vec!["NVDA".to_string()],
        }
    }

    #[test]
    fn a_written_copy_reads_back_and_a_missing_one_is_none() {
        let dir = std::env::temp_dir().join(format!("desk-interest-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        assert_eq!(DeskInterestCopy::read(&dir).expect("read"), None);
        let written = copy(&["005930", "000660"]);
        written.write(&dir).expect("write");
        assert_eq!(DeskInterestCopy::read(&dir).expect("read"), Some(written));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_copy_that_breaks_a_rule_is_refused() {
        let bytes = |c: &DeskInterestCopy| serde_json::to_vec(c).expect("json");
        assert!(DeskInterestCopy::parse(&bytes(&copy(&["005930", "005930"]))).is_err());
        assert!(DeskInterestCopy::parse(&bytes(&copy(&[" 005930"]))).is_err());
        let mut other = copy(&[]);
        other.schema = "ui_demand.v2".to_string();
        assert!(DeskInterestCopy::parse(&bytes(&other)).is_err());
        assert!(DeskInterestCopy::parse(br#"{"schema":"desk_interest_copy.v1"}"#).is_err());
        // The writer holds the same rules: a 17-character symbol is never written.
        let dir = std::env::temp_dir().join(format!("desk-interest-rule-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        assert!(copy(&["ABCDEFGHIJKLMNOPQ"]).write(&dir).is_err());
        assert!(!desk_interest_path(&dir).exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
