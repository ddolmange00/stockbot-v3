//! What the collector's REST minute tape received of the held instruments (`bars_rest_coverage`,
//! 84 c74393e7a; lead 6e V7 2026-10-14): the feature layer's M1 receipt
//! (`stock_features::Sources::set_m1_received_through`), which tells a minute nobody traded from
//! a minute not received yet in the M1 roll-ups.
//!
//! # What is read
//!
//! The coverage dataset's bucket partitions of each market's local date and its previous trading
//! session (`bars_rest_coverage/market=<M>/tf=M1/date=<D>/bucket=<NN>`: the sessions the M1 lane
//! holds), refreshed on every tick as the
//! extended tape is (`extended_tape.rs`, F-6): each bucket's `CURRENT` once, in name order, the
//! bucket read again only when it moved; a new set of held instruments reads every bucket again.
//! A generation is the session's snapshot of every statement, so a bucket keeps the held
//! instruments' statements of every revision, and the earliest receipt of any statement it holds.
//!
//! # Received through, by session (lead 6e 2026-10-14)
//!
//! At decision time `t` an instrument's lane of one session date was received through the later
//! of its newest regular M1 bar of that date (the bar store's `M1` lane, the REST tape) and its
//! newest statement of that date, each received by `t`
//! (`stock_stream::rest_coverage::{rows_as_of, received_through}`; a date's statements are
//! numbered by their own revisions). The collector states only a zero-volume tail: a bar proves
//! its minute and every one before it from the regular open received — a lane commits nothing
//! until it paged back to the open (84 fb2e1e35a). An extended-session bar proves nothing of the
//! minutes before it (a pre-market first contact pages back one page only) and is not read: the
//! statements speak from the regular open. One receipt per session: a session received only
//! in part (the collector down an hour) never lends a later session's receipt to its missing
//! minutes — the false low V7 keeps out.
//!
//! A date's receipt is stated only once its coverage holds a statement received by `t` (any
//! instrument's): a session before the collector wrote coverage — the replay of a day the tag
//! traded — states none, and the feature layer rolls its minutes by the tag's rule (`rolled_m1`:
//! a bucket missing a minute is left out), never a receipt from the bars alone, which would read
//! every quiet minute after the last trade as not received.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use chrono::NaiveDate;
use stock_domain::market::MarketId;
use stock_stream::rest_coverage::{
    BARS_REST_COVERAGE_DATASET, RestCoverageRow, read_committed_rest_coverage, received_through,
    rows_as_of,
};

/// What one bucket generation held.
struct Bucket {
    generation: u64,
    /// The earliest receipt of any statement in it (any instrument): the date's coverage began.
    first_receipt_ns: Option<i64>,
    /// The held instruments' statements, every revision.
    rows: BTreeMap<String, Vec<RestCoverageRow>>,
}

/// The coverage statements of the held instruments (module doc).
#[derive(Default)]
pub struct RestCoverageBook {
    root: Option<PathBuf>,
    /// The instruments the buckets were read for.
    instruments: BTreeSet<String>,
    /// `(market code, date, bucket dir)` → what was read of it.
    buckets: BTreeMap<(&'static str, NaiveDate, String), Bucket>,
    /// The last refresh's failure, `None` once one succeeds.
    error: Option<String>,
}

impl RestCoverageBook {
    /// The coverage the canonical lake `root` holds; nothing read until
    /// [`RestCoverageBook::refresh`].
    pub fn from_lake(root: Option<PathBuf>) -> RestCoverageBook {
        RestCoverageBook {
            root,
            ..RestCoverageBook::default()
        }
    }

    /// The last refresh's failure.
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// Reads again the buckets of `days` (market, local date) whose `CURRENT` moved — every one
    /// when `instruments` changed — keeping `instruments`' statements, and drops the dates not
    /// asked. `Err` names what could not be read; what was read stays.
    pub fn refresh(
        &mut self,
        days: &[(MarketId, NaiveDate)],
        instruments: &BTreeSet<String>,
    ) -> Result<(), String> {
        if self.instruments != *instruments {
            self.buckets.clear();
            self.instruments.clone_from(instruments);
        }
        let Some(root) = self.root.clone() else {
            return Ok(());
        };
        self.buckets
            .retain(|(code, date, _), _| days.iter().any(|(m, d)| m.code() == *code && d == date));
        let mut problems = Vec::new();
        for &(market, date) in days {
            let dir = root
                .join(BARS_REST_COVERAGE_DATASET)
                .join(format!("market={}", market.code()))
                .join("tf=M1")
                .join(format!("date={date}"));
            let entries = match std::fs::read_dir(&dir) {
                Ok(entries) => entries,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                Err(error) => {
                    problems.push(format!("{}: {error}", dir.display()));
                    continue;
                }
            };
            // Name order: the problems a refresh names read the same on every host.
            let mut names: Vec<String> = entries
                .flatten()
                .map(|entry| entry.file_name().to_string_lossy().into_owned())
                .filter(|name| name.starts_with("bucket="))
                .collect();
            names.sort();
            for name in names {
                let current = match std::fs::read_to_string(dir.join(&name).join("CURRENT")) {
                    Ok(text) => text.trim().parse::<u64>().ok(),
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                    Err(error) => {
                        problems.push(format!("{}/{name}/CURRENT: {error}", dir.display()));
                        continue;
                    }
                };
                let key = (market.code(), date, name.clone());
                if current.is_some() && self.buckets.get(&key).map(|b| b.generation) == current {
                    continue;
                }
                let partition = format!("market={}/tf=M1/date={date}/{name}", market.code());
                match read_committed_rest_coverage(&root, &partition) {
                    Ok(Some((generation, statements))) => {
                        let first_receipt_ns =
                            statements.iter().map(|row| row.pit_available_at_ns).min();
                        let mut rows: BTreeMap<String, Vec<RestCoverageRow>> = BTreeMap::new();
                        for row in statements {
                            if instruments.contains(&row.instrument_id) {
                                rows.entry(row.instrument_id.clone()).or_default().push(row);
                            }
                        }
                        self.buckets.insert(
                            key,
                            Bucket {
                                generation,
                                first_receipt_ns,
                                rows,
                            },
                        );
                    }
                    Ok(None) => {}
                    Err(error) => {
                        problems.push(format!("{BARS_REST_COVERAGE_DATASET}/{partition}: {error}"))
                    }
                }
            }
        }
        self.error = (!problems.is_empty()).then(|| problems.join("; "));
        match &self.error {
            Some(error) => Err(error.clone()),
            None => Ok(()),
        }
    }

    /// What `instrument`'s M1 lane of `market`'s session `date` was received through at
    /// `now_ns`, its newest M1 bar of that date received by then ending at `newest_bar_end_ns`
    /// (module doc); `None` = no receipt stated for the session.
    pub fn received_through(
        &self,
        market: MarketId,
        date: NaiveDate,
        instrument: &str,
        newest_bar_end_ns: Option<i64>,
        now_ns: i64,
    ) -> Option<i64> {
        let code = market.code();
        let mut stated = false;
        let mut rows: Vec<RestCoverageRow> = Vec::new();
        for ((held, day, _), bucket) in &self.buckets {
            if *held != code || *day != date {
                continue;
            }
            stated |= bucket.first_receipt_ns.is_some_and(|first| first <= now_ns);
            if let Some(statements) = bucket.rows.get(instrument) {
                rows.extend(statements.iter().cloned());
            }
        }
        if !stated {
            return None;
        }
        received_through(newest_bar_end_ns, rows_as_of(&rows, now_ns).get(instrument))
    }
}
