//! `stock-surface interest-symbols`: the runner's interest in one market as a symbols file, for the
//! fetchers that take `--symbols-file` (8f's `stock-filings dart-ownership` / `sec-form4`, lead
//! 2026-10-14). The rule stays in the desk's one reader ([`super::runtime::interest_parts`]: the
//! held venue symbols, oldest first, then the open candidates'), and the desk's request queues add
//! what the owner asked about:
//!
//! ```text
//! stock-surface interest-symbols --repo-root <repo> --runtime-state <dir> [--runtime-state …]
//!     --shadow-config <file> [--shadow-config …] --market KR|US --out <file> [--request-hours 72]
//!     [--priority-out <file>]
//! ```
//!
//! 1. held — `open_positions` with a quantity, oldest first;
//! 2. open candidates — the runner's open `candidate_record`s, not held;
//! 3. requested — the symbols of the market's analysis and report requests
//!    (`data/state/analysis_requests.sqlite`, `data/state/report_requests.sqlite`, any state) made in
//!    the last `--request-hours` (default 72, the analysis queue's window), newest first, not above;
//! 4. the owner's interest list — the market's active symbols of the desk's own ledger
//!    (`data/state/desk_interest.sqlite`, [`super::interest_list`], C10), in the owner's order, not
//!    above (a collection target only: the runner never reads it). It only adds: a ledger that
//!    does not read adds nothing and never blocks parts 1–3 — the file is written, the JSON line
//!    says `interest_list_status = UNREADABLE` with the cause, and stderr says it too.
//!
//! `--priority-out` (lead 2026-10-29, `stock-filings finnhub-earnings --priority-file`) also writes
//! the priority names: the held ones (part 1), then the open candidates at the scenario stage
//! (`SCENARIO_READY`) not held ([`super::runtime::interest_priority`]) — written the same way,
//! after `--out`.
//!
//! One symbol per line, each once, written atomically (a temporary file beside `--out`, synced,
//! renamed over it). An empty set is an empty file. Nothing is written — exit 2 — when the set
//! cannot be read whole: a runner database not read at its generation, a shadow config not read
//! (no instrument is attributed to a market without it), a request queue that exists but does not
//! read. A queue file that does not exist is no request. An interest row that does not read is
//! skipped and counted (`interest_list_row_defects`); the list is what its readable rows say. One
//! JSON line on stdout with the counts.
//!
//! Exit: 0 = written · 2 = not readable, nothing written · 64 = a usage error.

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;

use rusqlite::{Connection, OpenFlags, params};
use serde_json::json;

use super::runtime::{RuntimeConfig, RuntimeRead, interest_parts, interest_priority};
use crate::legacy_import::SourceStatus;

/// The arguments of one run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InterestArgs {
    /// `--repo-root`: where the request queues are.
    pub repo_root: PathBuf,
    /// `--runtime-state` (repeatable).
    pub state_dirs: Vec<PathBuf>,
    /// `--shadow-config` (repeatable).
    pub shadow_configs: Vec<PathBuf>,
    /// `--market`.
    pub market: &'static str,
    /// `--out`.
    pub out: PathBuf,
    /// `--request-hours`.
    pub request_hours: i64,
    /// `--priority-out`: where the priority names go, when given.
    pub priority_out: Option<PathBuf>,
}

impl InterestArgs {
    /// Parses the arguments after `interest-symbols`.
    ///
    /// # Errors
    ///
    /// An unknown flag, a missing value or flag, a market other than KR / US.
    pub fn parse(args: impl IntoIterator<Item = String>) -> Result<InterestArgs, String> {
        let (mut repo, mut market, mut out, mut hours) = (None, None, None, 72_i64);
        let mut priority_out = None;
        let (mut state_dirs, mut shadow_configs) = (Vec::new(), Vec::new());
        let mut iter = args.into_iter();
        while let Some(flag) = iter.next() {
            let mut value =
                |name: &str| iter.next().ok_or_else(|| format!("{name} expects a value"));
            match flag.as_str() {
                "--repo-root" => repo = Some(PathBuf::from(value("--repo-root")?)),
                "--runtime-state" => state_dirs.push(PathBuf::from(value("--runtime-state")?)),
                "--shadow-config" => shadow_configs.push(PathBuf::from(value("--shadow-config")?)),
                "--market" => {
                    market = Some(match value("--market")?.as_str() {
                        "KR" => "KR",
                        "US" => "US",
                        other => return Err(format!("--market {other:?} is not KR or US")),
                    });
                }
                "--out" => out = Some(PathBuf::from(value("--out")?)),
                "--priority-out" => {
                    priority_out = Some(PathBuf::from(value("--priority-out")?));
                }
                "--request-hours" => {
                    let raw = value("--request-hours")?;
                    hours = raw
                        .trim()
                        .parse::<i64>()
                        .ok()
                        .filter(|h| (1..=24 * 30).contains(h))
                        .ok_or_else(|| format!("--request-hours {raw:?} is not 1..=720"))?;
                }
                other => return Err(format!("unknown flag {other:?}")),
            }
        }
        if state_dirs.is_empty() {
            return Err("--runtime-state is required (the runner's interest)".into());
        }
        if shadow_configs.is_empty() {
            return Err("--shadow-config is required (an instrument's market)".into());
        }
        Ok(InterestArgs {
            repo_root: repo.ok_or("--repo-root is required")?,
            state_dirs,
            shadow_configs,
            market: market.ok_or("--market is required")?,
            out: out.ok_or("--out is required")?,
            request_hours: hours,
            priority_out,
        })
    }
}

/// The interest set in its three parts, or why it cannot be read whole.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Interest {
    /// Held, oldest first.
    pub held: Vec<String>,
    /// Open candidates not held.
    pub open: Vec<String>,
    /// Requested in the window, newest first, not above.
    pub requested: Vec<String>,
    /// The owner's interest list (C10), in the owner's order, not above.
    pub owner: Vec<String>,
    /// Interest ledger rows that did not read (skipped).
    pub owner_row_defects: usize,
    /// Why the interest ledger did not read (part 4 then adds nothing); `None` = read or absent.
    pub owner_unread: Option<String>,
    /// The priority names: held, then the scenario-stage candidates not held (module doc).
    pub priority: Vec<String>,
}

impl Interest {
    /// Every symbol once, in the four parts' order.
    pub fn symbols(&self) -> Vec<&str> {
        self.held
            .iter()
            .chain(&self.open)
            .chain(&self.requested)
            .chain(&self.owner)
            .map(String::as_str)
            .collect()
    }
}

/// The symbols of `market` requested in `queue` since `since_us`, newest first; a queue file that
/// does not exist is none (also the alert feed's ④ interest, `runtime::alert_feed`).
pub(super) fn requested(path: &Path, market: &str, since_us: i64) -> Result<Vec<String>, String> {
    if !path.is_file() {
        return Ok(Vec::new());
    }
    let shown = path.display();
    let conn = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(|e| format!("{shown}: {e}"))?;
    conn.busy_timeout(Duration::from_secs(5))
        .map_err(|e| format!("{shown}: {e}"))?;
    let mut statement = conn
        .prepare(
            "SELECT symbol FROM requests WHERE market = ?1 AND requested_at_us >= ?2 \
             ORDER BY requested_at_us DESC",
        )
        .map_err(|e| format!("{shown}: {e}"))?;
    let rows = statement
        .query_map(params![market, since_us], |row| row.get::<_, String>(0))
        .map_err(|e| format!("{shown}: {e}"))?;
    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|e| format!("{shown}: {e}"))
}

/// The interest set of `args.market` at `now_us` (module doc).
///
/// # Errors
///
/// A runner database or shadow config not read, a request queue that does not read (an
/// interest ledger that does not read is [`Interest::owner_unread`], never an error).
pub fn interest(args: &InterestArgs, now_us: i64) -> Result<Interest, String> {
    let config = RuntimeConfig {
        state_dirs: args.state_dirs.clone(),
        shadow_configs: args.shadow_configs.clone(),
    };
    let read = RuntimeRead::poll(&config, now_us);
    let unread: Vec<String> = read
        .instruments
        .files
        .iter()
        .filter(|(_, status, _)| *status != SourceStatus::Ok)
        .map(|(path, status, why)| {
            format!(
                "{} {status:?}{}",
                path.display(),
                why.as_deref().map_or(String::new(), |w| format!(" — {w}"))
            )
        })
        .chain(
            read.deployments
                .iter()
                .filter(|d| d.facts.is_none())
                .map(|d| {
                    format!(
                        "{} runtime.sqlite {}",
                        d.state_dir.display(),
                        d.runtime.reason.as_deref().unwrap_or("not read")
                    )
                }),
        )
        .collect();
    if !unread.is_empty() {
        return Err(unread.join("; "));
    }
    let (held, open) = interest_parts(&read, args.market);
    let priority = interest_priority(&read, args.market);
    let since_us = now_us.saturating_sub(args.request_hours.saturating_mul(3_600_000_000));
    let mut asked = requested(
        &args.repo_root.join(super::analysis_request::DB_FILE),
        args.market,
        since_us,
    )?;
    asked.extend(requested(
        &args.repo_root.join(crate::report::queue::DB_FILE),
        args.market,
        since_us,
    )?);
    let mut requested_symbols: Vec<String> = Vec::new();
    for symbol in asked {
        if !held
            .iter()
            .chain(&open)
            .chain(&requested_symbols)
            .any(|known| *known == symbol)
        {
            requested_symbols.push(symbol);
        }
    }
    let (listed, owner_row_defects, owner_unread) =
        match super::interest_list::read(&args.repo_root) {
            super::interest_list::Ledger::Missing => (Vec::new(), 0, None),
            super::interest_list::Ledger::Read { active, defects } => (
                active
                    .into_iter()
                    .filter(|e| e.market == args.market)
                    .map(|e| e.symbol)
                    .collect::<Vec<_>>(),
                defects.len(),
                None,
            ),
            super::interest_list::Ledger::Unreadable(why) => (Vec::new(), 0, Some(why)),
        };
    let mut owner: Vec<String> = Vec::new();
    for symbol in listed {
        if !held
            .iter()
            .chain(&open)
            .chain(&requested_symbols)
            .chain(&owner)
            .any(|known| *known == symbol)
        {
            owner.push(symbol);
        }
    }
    Ok(Interest {
        held,
        open,
        requested: requested_symbols,
        owner,
        owner_row_defects,
        owner_unread,
        priority,
    })
}

/// Entry point of `stock-surface interest-symbols <args…>`.
pub fn main(args: impl IntoIterator<Item = String>) -> ExitCode {
    let args = match InterestArgs::parse(args) {
        Ok(args) => args,
        Err(error) => {
            eprintln!("stock-surface interest-symbols refused: {error}");
            return ExitCode::from(64);
        }
    };
    let now_us = chrono::Utc::now().timestamp_micros();
    let set = match interest(&args, now_us) {
        Ok(set) => set,
        Err(why) => {
            eprintln!("stock-surface interest-symbols: not written — {why}");
            return ExitCode::from(2);
        }
    };
    if let Some(why) = &set.owner_unread {
        eprintln!(
            "stock-surface interest-symbols: the owner's interest list did not read — written without it: {why}"
        );
    }
    let mut text = String::new();
    for symbol in set.symbols() {
        text.push_str(symbol);
        text.push('\n');
    }
    if let Err(error) = stock_broker_view::ledger::write_atomic(&args.out, text.as_bytes()) {
        eprintln!(
            "stock-surface interest-symbols: {} not written — {error}",
            args.out.display()
        );
        return ExitCode::from(2);
    }
    if let Some(path) = &args.priority_out {
        let mut text = String::new();
        for symbol in &set.priority {
            text.push_str(symbol);
            text.push('\n');
        }
        if let Err(error) = stock_broker_view::ledger::write_atomic(path, text.as_bytes()) {
            eprintln!(
                "stock-surface interest-symbols: {} not written — {error}",
                path.display()
            );
            return ExitCode::from(2);
        }
    }
    println!(
        "{}",
        json!({
            "service": "stock-surface",
            "mode": "interest-symbols",
            "market": args.market,
            "out": args.out,
            "held": set.held.len(),
            "open_candidates": set.open.len(),
            "requested": set.requested.len(),
            "interest_list": set.owner.len(),
            "interest_list_row_defects": set.owner_row_defects,
            "interest_list_status": if set.owner_unread.is_some() { "UNREADABLE" } else { "OK" },
            "interest_list_blank_reason": set.owner_unread,
            "written": set.symbols().len(),
            "priority_out": args.priority_out,
            "priority": args.priority_out.as_ref().map(|_| set.priority.len()),
        })
    );
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(list: &[&str]) -> Result<InterestArgs, String> {
        InterestArgs::parse(list.iter().map(|a| (*a).to_owned()))
    }

    #[test]
    fn the_arguments_of_a_run() {
        let ok = parse(&[
            "--repo-root",
            "r",
            "--runtime-state",
            "s",
            "--shadow-config",
            "c",
            "--market",
            "US",
            "--out",
            "o",
        ])
        .expect("parsed");
        assert_eq!((ok.market, ok.request_hours), ("US", 72));
        assert_eq!(ok.priority_out, None);
        let with = parse(&[
            "--repo-root",
            "r",
            "--runtime-state",
            "s",
            "--shadow-config",
            "c",
            "--market",
            "US",
            "--out",
            "o",
            "--priority-out",
            "p",
        ])
        .expect("parsed");
        assert_eq!(with.priority_out, Some(PathBuf::from("p")));
        assert!(parse(&["--repo-root", "r", "--market", "KR", "--out", "o"]).is_err());
        assert!(
            parse(&[
                "--repo-root",
                "r",
                "--runtime-state",
                "s",
                "--shadow-config",
                "c",
                "--market",
                "JP",
                "--out",
                "o"
            ])
            .is_err()
        );
    }

    /// The request queues: the market's rows in the window, newest first; a missing file is none;
    /// a file that is not a queue does not read.
    #[test]
    fn requested_reads_the_queues_window() {
        let dir = std::env::temp_dir().join(format!(
            "stock-host-interest-{}-{}",
            std::process::id(),
            chrono::Utc::now().timestamp_micros()
        ));
        std::fs::create_dir_all(&dir).expect("dir");
        let path = dir.join("analysis_requests.sqlite");
        let conn = Connection::open(&path).expect("db");
        conn.execute_batch(super::super::analysis_request::DDL)
            .expect("ddl");
        for (id, market, symbol, at) in [
            ("a", "KR", "005930", 100),
            ("b", "KR", "000660", 300),
            ("c", "US", "AAPL", 200),
            ("d", "KR", "035420", 10),
        ] {
            conn.execute(
                "INSERT INTO requests (request_id, market, symbol, state, requested_at_us) \
                 VALUES (?1, ?2, ?3, 'DONE', ?4)",
                params![id, market, symbol, at],
            )
            .expect("row");
        }
        drop(conn);
        assert_eq!(
            requested(&path, "KR", 50).expect("read"),
            ["000660", "005930"]
        );
        assert_eq!(
            requested(&dir.join("absent.sqlite"), "KR", 0).expect("none"),
            Vec::<String>::new()
        );
        let broken = dir.join("broken.sqlite");
        std::fs::write(&broken, b"not a database").expect("file");
        assert!(requested(&broken, "KR", 0).is_err());
        let _ = std::fs::remove_dir_all(dir);
    }
}
