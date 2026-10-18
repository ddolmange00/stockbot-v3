//! `symbols us-history` — the US symbol master's past (`plan/DAT.md` DAT-30 P3).
//!
//! The US ledger began at the 2026-10-02/03 bootstrap: one window per listing
//! opening at the snapshot instant, nothing before. This derives the windows
//! *before* that instant from the stored Massive reference files
//! `stockbot_io.jobs.fetch_us_identity` wrote (monthly date-scoped lists, the
//! current and delisted lists, ticker-change events — Massive collection
//! stopped 2026-10-18 (lead), the files stay and nothing fetches them again)
//! and adds them **in front
//! of** the bootstrap windows — every new window that belongs to a bootstrapped
//! instrument ends exactly where its bootstrap window starts, so no committed
//! row changes.
//!
//! # Identity
//!
//! The instrument id stays the security id. A FIGI is an alias with its own
//! window (`SECURITY` records), never the key: share-class FIGI, else composite
//! FIGI, else `(CIK, ticker, venue)`. A run without a FIGI that sits one
//! snapshot next to a FIGI run of the same ticker and venue (and a compatible
//! CIK) is the same security that gained its FIGI later. Different tickers are
//! never merged without a FIGI or a ticker-change event — except the one
//! pairing the lead allowed: a delisted ticker whose CIK, one snapshot later,
//! has exactly one new ticker and no other listing (else `UNRESOLVED`).
//!
//! # Window edges (all at 00:00 America/New_York of a date)
//!
//! * start — the date of a ticker-change event naming the ticker, when one
//!   falls in (previous snapshot, this snapshot] (`exact`); else the first
//!   snapshot that lists it (`approx`, the later bound); `censored` when that
//!   is the first snapshot of the source (it listed earlier).
//! * end — the next ticker's exact start; the delisted date (`delisted_utc`
//!   = the first day not traded, measured on the D1 lane 10-07); for a venue
//!   move the next venue's start; for a bootstrapped instrument its bootstrap
//!   window's start; else the last snapshot that listed it plus one day — the
//!   gap after is unknown (`NOT_READY`), never handed to anyone.
//!
//! A window that would overlap another instrument's window of the same ticker
//! is dropped and reported, and so is one the rebuilt master does not resolve
//! back to its own instrument at both ends.
//!
//! # Clocks
//!
//! Each edge was public on its day: `occurred = available =` the edge instant;
//! `ingested =` the newest source receipt, so the events sort after the
//! committed ledger and a rerun over the same files produces the same events
//! (their sha256 is in the report — staging and promotion compare it).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use chrono::{Days, NaiveDate, TimeZone};
use serde::Serialize;
use sha2::{Digest, Sha256};
use stock_data::calendar::market_tz;
use stock_domain::market::MarketId;
use stock_symbol::arrow_io::{self, CommitLedger};
use stock_symbol::class::InstrumentClass;
use stock_symbol::event::{Alias, EventKind, ListingEvent, NewListingEvent};
use stock_symbol::id::CanonicalId;
use stock_symbol::master::SymbolMaster;
use stock_symbol::resolver::{Resolution, ResolveQuery, Resolver};
use stock_symbol::venue::{IssuerScheme, SecurityScheme, Venue};

use crate::error::MigrateError;
use crate::retention::ApprovalToken;

/// Contract name of the report.
pub const REPORT_SCHEMA: &str = "symbols_us_history_report.v1";
/// File the report is written to.
pub const REPORT_FILE: &str = "symbols_us_history_report.v1.json";
/// `source_id` of every event written.
pub const SOURCE_ID: &str = "massive-reference";
/// Provider the listing windows are registered under (the consumer's).
pub const LISTING_PROVIDER: &str = "kis";
/// Provider of the FIGI records.
pub const FIGI_PROVIDER: &str = "openfigi";
/// Provider of the CIK records.
pub const CIK_PROVIDER: &str = "sec";
/// Reason recorded against every id minted here.
pub const MINT_REASON: &str =
    "us history: a security listed since the source's first snapshot and gone before the bootstrap";
/// Ledger partition the events go to (the year they are ingested).
pub const PERIOD: &str = "2026";
/// Massive `type` values the master does not cover: counted, never minted.
pub const EXCLUDED_TYPES: [&str; 9] = [
    "INDEX", "WARRANT", "RIGHT", "UNIT", "PFD", "SP", "BOND", "ADRW", "ADRR",
];
/// Massive `type` → the class a minted id states.
fn class_of(kind: &str) -> Option<InstrumentClass> {
    match kind {
        "CS" | "ADRC" => Some(InstrumentClass::Stock),
        "ETF" => Some(InstrumentClass::Etf),
        "ETN" => Some(InstrumentClass::Etn),
        "ETV" | "ETS" => Some(InstrumentClass::Etp),
        _ => None,
    }
}

fn venue_of(exchange: &str) -> Option<Venue> {
    match exchange {
        "XNAS" => Some(Venue::Nas),
        "XNYS" => Some(Venue::Nys),
        "XASE" => Some(Venue::Ams),
        "ARCX" => Some(Venue::Arca),
        "BATS" => Some(Venue::Bats),
        _ => None,
    }
}

/// Why a source row is not a listing here, or `None`.
fn excluded(ticker: &str, exchange: &str, kind: Option<&str>) -> Option<&'static str> {
    if venue_of(exchange).is_none() {
        return Some("exchange");
    }
    if kind.is_some_and(|k| EXCLUDED_TYPES.contains(&k)) {
        return Some("type");
    }
    let (root, class) = match ticker.split_once('.') {
        Some((root, class)) => (root, Some(class)),
        None => (ticker, None),
    };
    let shape = !root.is_empty()
        && root.len() <= 6
        && root
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
        && root.as_bytes()[0].is_ascii_uppercase()
        && class.is_none_or(|c| c.len() == 1 && c.bytes().all(|b| b.is_ascii_uppercase()));
    if !shape {
        return Some("ticker_shape");
    }
    if class == Some("V") {
        return Some("when_issued");
    }
    // A NASDAQ fifth letter W/U/R on an untyped row is a warrant/unit/right.
    if kind.is_none()
        && exchange == "XNAS"
        && root.len() == 5
        && matches!(root.as_bytes()[4], b'W' | b'U' | b'R')
    {
        return Some("variant_suffix");
    }
    None
}

// ── input ───────────────────────────────────────────────────────────────────

/// One row of a monthly snapshot.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Observation {
    /// Snapshot date.
    pub as_of: NaiveDate,
    /// Ticker, `.` class form.
    pub ticker: String,
    /// Massive `primary_exchange`.
    pub exchange: String,
    /// Massive `type` (often absent in old snapshots).
    pub kind: Option<String>,
    /// SEC CIK.
    pub cik: Option<String>,
    /// Composite FIGI.
    pub composite: Option<String>,
    /// Share-class FIGI.
    pub share_class: Option<String>,
}

/// One row of the delisted list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DelistedRow {
    /// Ticker.
    pub ticker: String,
    /// SEC CIK.
    pub cik: Option<String>,
    /// Composite FIGI.
    pub composite: Option<String>,
    /// Share-class FIGI.
    pub share_class: Option<String>,
    /// First day not traded.
    pub delisted: Option<NaiveDate>,
}

/// One ticker-change event of a composite FIGI.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TickerChange {
    /// Composite FIGI asked.
    pub composite: String,
    /// Date the ticker took effect.
    pub date: NaiveDate,
    /// The ticker from that date.
    pub ticker: String,
}

/// Everything [`derive`] reads.
#[derive(Clone, Debug, Default)]
pub struct Input {
    /// Snapshot dates, ascending (a month with no file is not a snapshot).
    pub snapshots: Vec<NaiveDate>,
    /// Every snapshot row.
    pub observations: Vec<Observation>,
    /// The delisted list.
    pub delisted: Vec<DelistedRow>,
    /// Ticker-change events.
    pub changes: Vec<TickerChange>,
    /// Newest source receipt — every event's `ingested_at_ns`.
    pub ingested_at_ns: i64,
    /// `massive:us_identity@<first>~<last>`.
    pub source_revision: String,
    /// Tickers of the D1 lane with their last bar (report ④ only).
    pub lane: BTreeMap<String, NaiveDate>,
    /// First bar of each lane ticker (the straddle check of report ④).
    pub lane_first: BTreeMap<String, NaiveDate>,
}

// ── derivation ──────────────────────────────────────────────────────────────

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
enum StartMark {
    Exact,
    Approx,
    Censored,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
enum EndMark {
    Rename,
    Delisted,
    VenueMove,
    Bootstrap,
    LastSeen,
}

#[derive(Clone, Debug)]
struct Run {
    ticker: String,
    venue: Venue,
    first: usize,
    last: usize,
}

#[derive(Clone, Debug, Default)]
struct Identity {
    runs: Vec<Run>,
    ciks: BTreeSet<String>,
    composites: BTreeSet<String>,
    share_classes: BTreeSet<String>,
    kind: Option<String>,
    figi: bool,
}

/// One window to write.
#[derive(Clone, Debug)]
struct Window {
    ticker: String,
    venue: Venue,
    from: NaiveDate,
    to: Option<NaiveDate>,
    to_ns: Option<i64>,
    start: StartMark,
    end: EndMark,
    kind: EventKind,
}

/// The report (`symbols_us_history_report.v1`).
#[derive(Clone, Debug, Default, Serialize)]
pub struct Report {
    /// [`REPORT_SCHEMA`].
    pub schema_version: &'static str,
    /// Source revision.
    pub source_revision: String,
    /// False only with `--apply`.
    pub dry_run: bool,
    /// Counts.
    pub counts: BTreeMap<String, u64>,
    /// Source rows not taken, by reason.
    pub excluded: BTreeMap<String, u64>,
    /// ① renames paired by CIK adjacency.
    pub paired_by_cik: Vec<String>,
    /// ① pairings refused (ambiguous), with why.
    pub unresolved_pairings: Vec<String>,
    /// ② gaps between two holders of one ticker (`ticker: A..end | B from..`).
    pub reuse_gaps: Vec<String>,
    /// ② windows dropped because two instruments would overlap.
    pub overlaps_dropped: Vec<String>,
    /// Windows the rebuilt master did not resolve to their own instrument.
    pub self_check_dropped: Vec<String>,
    /// Identities listed now but not in the bootstrap (the daily job's).
    pub active_not_in_master: Vec<String>,
    /// ④ lane tickers resolved at their last bar.
    pub lane: BTreeMap<String, u64>,
    /// ④ lane tickers that do not resolve at their last bar.
    pub lane_unresolved: Vec<String>,
    /// ④ lanes whose bar range holds windows of **two or more** instruments of the ticker (one
    /// lane = two securities: resolving at the last bar would give the earlier bars to the later
    /// holder) — `ticker first..last: id [from..to] | id [from..to]`.
    pub lane_straddles: Vec<String>,
    /// sha256 over the new events' wire rows (staging = promotion).
    pub events_sha256: String,
    /// The lane-cut file judged against this event set (`--lane-cuts`): its rows and the sha256 of
    /// its bytes — `--apply` places exactly these bytes at `<data>/state/symbol_master/us_lane_cuts.csv`.
    pub lane_cuts: Vec<String>,
    /// sha256 of the lane-cut file's bytes (`None` without `--lane-cuts`).
    pub lane_cuts_sha256: Option<String>,
    /// Committed generation, on `--apply`.
    pub generation: Option<u64>,
}

/// Result of [`derive`].
#[derive(Debug)]
pub struct Derivation {
    /// New events (gen-3 events are not repeated here).
    pub events: Vec<ListingEvent>,
    /// The report.
    pub report: Report,
}

/// `(snapshot, identity, cik)` of a FIGI observation.
type FigiSeen = (usize, String, Option<String>);
/// `(cik, ticker, venue)` of rows without a FIGI.
type NoFigiKey = (String, String, Venue);
/// `(identity, attached id, windows with their edges in ns)`.
type Kept = (String, Option<CanonicalId>, Vec<(Window, i64, i64)>);

fn et_midnight_ns(date: NaiveDate) -> Result<i64, MigrateError> {
    let local = date
        .and_hms_opt(0, 0, 0)
        .ok_or_else(|| MigrateError::invalid("date", date.to_string()))?;
    market_tz(MarketId::Us)
        .from_local_datetime(&local)
        .earliest()
        .and_then(|t| t.timestamp_nanos_opt())
        .ok_or_else(|| MigrateError::invalid("date", format!("{date}: no ET midnight")))
}

fn next_day(date: NaiveDate) -> NaiveDate {
    date.checked_add_days(Days::new(1)).unwrap_or(date)
}

fn bump(map: &mut BTreeMap<String, u64>, key: impl Into<String>) {
    *map.entry(key.into()).or_default() += 1;
}

/// Derives the history events from `input` against the committed `master`.
pub fn derive(input: &Input, master: &SymbolMaster) -> Result<Derivation, MigrateError> {
    let mut report = Report {
        schema_version: REPORT_SCHEMA,
        source_revision: input.source_revision.clone(),
        dry_run: true,
        ..Report::default()
    };
    let snaps = &input.snapshots;
    if snaps.is_empty() {
        return Err(MigrateError::invalid(
            "snapshots",
            "no snapshot to derive from",
        ));
    }
    let index: BTreeMap<NaiveDate, usize> =
        snaps.iter().enumerate().map(|(i, d)| (*d, i)).collect();
    let last_snap = snaps.len() - 1;

    // 1. Usable observations, keyed by identity.
    let mut by_identity: BTreeMap<String, Vec<(usize, &Observation, Venue)>> = BTreeMap::new();
    let mut no_figi: Vec<(usize, &Observation, Venue)> = Vec::new();
    for o in &input.observations {
        let Some(&i) = index.get(&o.as_of) else {
            continue;
        };
        if let Some(why) = excluded(&o.ticker, &o.exchange, o.kind.as_deref()) {
            bump(&mut report.excluded, why);
            continue;
        }
        let venue = venue_of(&o.exchange).expect("checked by excluded");
        match o.share_class.as_ref().or(o.composite.as_ref()) {
            Some(figi) => by_identity
                .entry(format!("F:{figi}"))
                .or_default()
                .push((i, o, venue)),
            None => no_figi.push((i, o, venue)),
        }
    }
    // FIGI observations by (ticker, venue) → (snapshot, identity, cik).
    let mut figi_at: BTreeMap<(String, Venue), Vec<FigiSeen>> = BTreeMap::new();
    for (key, rows) in &by_identity {
        for (i, o, v) in rows {
            figi_at.entry((o.ticker.clone(), *v)).or_default().push((
                *i,
                key.clone(),
                o.cik.clone(),
            ));
        }
    }
    // No-FIGI rows: contiguous runs per (cik, ticker, venue); a run next to a
    // FIGI run of the same ticker/venue and a compatible CIK joins it.
    let mut nf_groups: BTreeMap<NoFigiKey, Vec<(usize, &Observation)>> = BTreeMap::new();
    for (i, o, v) in no_figi {
        nf_groups
            .entry((o.cik.clone().unwrap_or_default(), o.ticker.clone(), v))
            .or_default()
            .push((i, o));
    }
    for ((cik, ticker, venue), mut rows) in nf_groups {
        rows.sort_by_key(|(i, _)| *i);
        let mut start = 0;
        while start < rows.len() {
            let mut end = start;
            while end + 1 < rows.len() && rows[end + 1].0 == rows[end].0 + 1 {
                end += 1;
            }
            let (lo, hi) = (rows[start].0, rows[end].0);
            let neighbours: BTreeSet<String> = figi_at
                .get(&(ticker.clone(), venue))
                .into_iter()
                .flatten()
                .filter(|(i, _, c)| {
                    (*i + 1 == lo || *i == hi + 1 || (*i >= lo && *i <= hi))
                        && (cik.is_empty() || c.as_deref().is_none_or(|c| c == cik))
                })
                .map(|(_, key, _)| key.clone())
                .collect();
            let key = if neighbours.len() == 1 {
                bump(&mut report.counts, "no_figi_runs_joined_to_figi");
                neighbours.into_iter().next().expect("one")
            } else {
                bump(&mut report.counts, "no_figi_identities");
                format!("N:{cik}:{ticker}:{}:{lo}", venue.code())
            };
            let entry = by_identity.entry(key).or_default();
            for (i, o) in &rows[start..=end] {
                entry.push((*i, o, venue));
            }
            start = end + 1;
        }
    }

    // 2. Runs per identity.
    let mut identities: BTreeMap<String, Identity> = BTreeMap::new();
    for (key, mut rows) in by_identity {
        rows.sort_by(|a, b| (a.0, &a.1.ticker).cmp(&(b.0, &b.1.ticker)));
        let mut id = Identity {
            figi: key.starts_with("F:"),
            ..Identity::default()
        };
        for (i, o, v) in rows {
            if let Some(c) = &o.cik {
                id.ciks.insert(c.clone());
            }
            if let Some(c) = &o.composite {
                id.composites.insert(c.clone());
            }
            if let Some(c) = &o.share_class {
                id.share_classes.insert(c.clone());
            }
            if o.kind.is_some() {
                id.kind.clone_from(&o.kind);
            }
            match id.runs.last_mut() {
                Some(run)
                    if run.ticker == o.ticker
                        && run.venue == v
                        && (run.last == i || run.last + 1 == i) =>
                {
                    run.last = i;
                }
                _ => id.runs.push(Run {
                    ticker: o.ticker.clone(),
                    venue: v,
                    first: i,
                    last: i,
                }),
            }
        }
        identities.insert(key, id);
    }
    report
        .counts
        .insert("identities".into(), identities.len() as u64);

    // 3. CIK-adjacency pairing for identities without a FIGI that ended.
    let changes: BTreeMap<&str, Vec<&TickerChange>> =
        input.changes.iter().fold(BTreeMap::new(), |mut m, c| {
            m.entry(c.composite.as_str()).or_default().push(c);
            m
        });
    let delisted_by_ticker: BTreeMap<&str, Vec<&DelistedRow>> =
        input.delisted.iter().fold(BTreeMap::new(), |mut m, d| {
            m.entry(d.ticker.as_str()).or_default().push(d);
            m
        });
    let mut merges: Vec<(String, String)> = Vec::new();
    {
        // CIK → identities starting at snapshot i.
        let mut starts: BTreeMap<(String, usize), Vec<String>> = BTreeMap::new();
        let mut live: BTreeMap<(String, usize), usize> = BTreeMap::new();
        for (key, id) in &identities {
            for cik in &id.ciks {
                if let Some(first) = id.runs.first() {
                    starts
                        .entry((cik.clone(), first.first))
                        .or_default()
                        .push(key.clone());
                }
                for run in &id.runs {
                    for i in run.first..=run.last {
                        *live.entry((cik.clone(), i)).or_default() += 1;
                    }
                }
            }
        }
        for (key, id) in &identities {
            if id.figi || id.ciks.len() != 1 {
                continue;
            }
            let last = id.runs.last().expect("an identity has a run");
            if last.last == last_snap {
                continue;
            }
            let cik = id.ciks.iter().next().expect("one");
            let delisted = delisted_by_ticker
                .get(last.ticker.as_str())
                .into_iter()
                .flatten()
                .any(|d| d.cik.as_deref() == Some(cik.as_str()));
            if !delisted {
                continue;
            }
            let after = last.last + 1;
            let candidates: Vec<&String> = starts
                .get(&(cik.clone(), after))
                .into_iter()
                .flatten()
                .filter(|k| *k != key)
                .collect();
            let others_live = live.get(&(cik.clone(), after)).copied().unwrap_or(0);
            let what = format!("{} CIK {cik} last {}", last.ticker, snaps[last.last]);
            match candidates.as_slice() {
                [only] if others_live == 1 => {
                    report.paired_by_cik.push(format!("{what} → {only}"));
                    merges.push((key.clone(), (*only).clone()));
                }
                [] => {}
                many => report.unresolved_pairings.push(format!(
                    "{what}: {} candidates, {others_live} listings of the CIK at {}",
                    many.len(),
                    snaps[after]
                )),
            }
        }
    }
    // A pairing chain (A → B, B → C) lands every link in its final identity.
    let mut merged_into: BTreeMap<String, String> = BTreeMap::new();
    for (from, into) in merges {
        let mut target = into;
        while let Some(next) = merged_into.get(&target) {
            target = next.clone();
        }
        if target == from {
            continue;
        }
        if let Some(mut gone) = identities.remove(&from) {
            let Some(found) = identities.get_mut(&target) else {
                identities.insert(from, gone);
                continue;
            };
            found.runs.append(&mut gone.runs);
            found.runs.sort_by_key(|r| (r.first, r.ticker.clone()));
            found.ciks.extend(gone.ciks);
            merged_into.insert(from, target);
        }
    }

    // 4. Windows, attach or mint.
    let bootstrap_at = master
        .events()
        .iter()
        .filter(|e| e.alias().venue().is_some())
        .map(ListingEvent::valid_from_ns)
        .max()
        .unwrap_or(i64::MAX);
    let mut working = master.clone();
    let mut planned: Vec<(String, Option<CanonicalId>, Vec<Window>)> = Vec::new();
    for (key, id) in &identities {
        // Delisted after the source's last snapshot (between it and the bootstrap): listed in the
        // last snapshot, gone from the master — an ended security, not a current one.
        let late_delist = |run: &Run| -> Option<NaiveDate> {
            delisted_by_ticker
                .get(run.ticker.as_str())
                .into_iter()
                .flatten()
                .filter(|d| {
                    let figi_d = d.share_class.as_ref().or(d.composite.as_ref());
                    figi_d.is_none_or(|f| id.share_classes.contains(f) || id.composites.contains(f))
                })
                .filter_map(|d| d.delisted)
                .find(|d| *d > snaps[last_snap])
        };
        let last_run = id
            .runs
            .iter()
            .max_by_key(|r| r.last)
            .expect("an identity has a run");
        let ended_late = (last_run.last == last_snap)
            .then(|| late_delist(last_run))
            .flatten()
            .filter(|_| {
                !matches!(
                    master.resolve(&ResolveQuery::any_venue(
                        LISTING_PROVIDER,
                        &last_run.ticker,
                        bootstrap_at
                    )),
                    Resolution::Resolved { .. }
                )
            });
        let current = ended_late.is_none() && id.runs.iter().any(|r| r.last == last_snap);
        let mut target: Option<(CanonicalId, i64, Venue)> = None;
        if current {
            let run = id
                .runs
                .iter()
                .rev()
                .find(|r| r.last == last_snap)
                .expect("current run");
            match master.resolve(&ResolveQuery::any_venue(
                LISTING_PROVIDER,
                &run.ticker,
                bootstrap_at,
            )) {
                Resolution::Resolved {
                    instrument,
                    listing,
                } => {
                    let venue = listing.venue().unwrap_or(run.venue);
                    if venue != run.venue {
                        bump(&mut report.counts, "venue_from_master");
                    }
                    target = Some((instrument, listing.valid_from_ns(), venue));
                }
                other => {
                    report.active_not_in_master.push(format!(
                        "{} {} {} ({})",
                        run.ticker,
                        run.venue.code(),
                        id.kind.as_deref().unwrap_or("?"),
                        other.code()
                    ));
                    continue;
                }
            }
        } else if id
            .kind
            .as_deref()
            .is_some_and(|k| EXCLUDED_TYPES.contains(&k))
        {
            bump(&mut report.counts, "not_minted_type");
            continue;
        }
        let composite = id.composites.iter().next().map(String::as_str);
        let events = composite.and_then(|c| changes.get(c));
        let mut windows: Vec<Window> = Vec::new();
        for (n, run) in id.runs.iter().enumerate() {
            let prev_snap = run.first.checked_sub(1).map(|i| snaps[i]);
            let exact = events.into_iter().flatten().find(|c| {
                c.ticker == run.ticker
                    && c.date <= snaps[run.first]
                    && prev_snap.is_none_or(|p| c.date > p)
            });
            let (from, start) = match exact {
                Some(c) => (c.date, StartMark::Exact),
                None if run.first == 0 => (snaps[0], StartMark::Censored),
                None => (snaps[run.first], StartMark::Approx),
            };
            let renamed = n > 0 && id.runs[n - 1].ticker != run.ticker;
            let moved =
                n > 0 && id.runs[n - 1].ticker == run.ticker && id.runs[n - 1].venue != run.venue;
            let kind = if renamed {
                EventKind::Renamed
            } else if moved {
                EventKind::VenueAdded
            } else {
                EventKind::Listed
            };
            windows.push(Window {
                ticker: run.ticker.clone(),
                venue: run.venue,
                from,
                to: None,
                to_ns: None,
                start,
                end: EndMark::LastSeen,
                kind,
            });
        }
        // A contiguous rename with no ticker-change event: the delisted list carries the old
        // ticker under the same FIGI with `delisted_utc` = the first day under the new ticker
        // (measured 10-07: AIHS→VAI, ANY→DRK, FI→FISV) — that date closes the old window and
        // opens the next one exactly.
        for n in 0..windows.len().saturating_sub(1) {
            let (run, next_run) = (&id.runs[n], &id.runs[n + 1]);
            if next_run.first != run.last + 1
                || next_run.ticker == run.ticker
                || windows[n + 1].start == StartMark::Exact
            {
                continue;
            }
            let (lo, hi) = (snaps[run.last], snaps[next_run.first]);
            let dated = delisted_by_ticker
                .get(run.ticker.as_str())
                .into_iter()
                .flatten()
                .filter(|d| {
                    d.share_class
                        .as_ref()
                        .is_some_and(|f| id.share_classes.contains(f))
                        || d.composite
                            .as_ref()
                            .is_some_and(|f| id.composites.contains(f))
                })
                .filter_map(|d| d.delisted)
                .find(|d| *d > lo && *d <= hi);
            if let Some(date) = dated {
                windows[n + 1].from = date;
                windows[n + 1].start = StartMark::Exact;
                bump(&mut report.counts, "rename_dated_by_delisted_row");
            }
        }
        // Ends.
        for n in 0..windows.len() {
            let run = &id.runs[n];
            let next = windows.get(n + 1).cloned();
            let next_run = id.runs.get(n + 1);
            let (to, end) = match (next, next_run) {
                (Some(w), Some(nr))
                    if nr.first == run.last + 1
                        && w.start == StartMark::Exact
                        && w.ticker != run.ticker =>
                {
                    (Some(w.from), EndMark::Rename)
                }
                (Some(w), Some(nr)) if nr.first == run.last + 1 && w.ticker == run.ticker => {
                    (Some(w.from), EndMark::VenueMove)
                }
                _ if run.last == last_snap && n + 1 == id.runs.len() && ended_late.is_some() => {
                    (ended_late, EndMark::Delisted)
                }
                _ if run.last == last_snap => (None, EndMark::Bootstrap),
                _ => {
                    let lo = snaps[run.last];
                    let hi = snaps.get(run.last + 1).copied();
                    let dated = delisted_by_ticker
                        .get(run.ticker.as_str())
                        .into_iter()
                        .flatten()
                        .filter_map(|d| d.delisted)
                        .find(|d| *d > lo && hi.is_none_or(|h| *d <= h));
                    match dated {
                        Some(d) if n + 1 == windows.len() => (Some(d), EndMark::Delisted),
                        _ => (Some(next_day(lo)), EndMark::LastSeen),
                    }
                }
            };
            windows[n].to = to;
            windows[n].end = end;
            if end == EndMark::Delisted {
                windows[n].kind = EventKind::Delisted;
            }
        }
        // Attach: the windows of the bootstrapped instrument end where it starts.
        if let Some((_, start_ns, venue)) = &target {
            for w in &mut windows {
                if w.end == EndMark::Bootstrap {
                    w.to_ns = Some(*start_ns);
                    w.venue = *venue;
                }
            }
        }
        if windows.is_empty() {
            continue;
        }
        planned.push((key.clone(), target.map(|t| t.0), windows));
    }

    // 5. Overlaps between instruments for one ticker → drop the new window.
    let mut spans: BTreeMap<String, Vec<(i64, i64, String)>> = BTreeMap::new();
    for e in master.events() {
        if e.alias().venue().is_some() {
            spans
                .entry(e.alias().value().to_string())
                .or_default()
                .push((
                    e.valid_from_ns(),
                    e.valid_to_ns().unwrap_or(i64::MAX),
                    format!("bootstrap:{}", e.instrument()),
                ));
        }
    }
    let mut keep: Vec<Kept> = Vec::new();
    let mut new_spans: BTreeMap<String, Vec<(i64, i64, String)>> = BTreeMap::new();
    for (key, target, windows) in &planned {
        let mut kept = Vec::new();
        for w in windows {
            let from = et_midnight_ns(w.from)?;
            let to = match (w.to_ns, w.to) {
                (Some(ns), _) => ns,
                (None, Some(d)) => et_midnight_ns(d)?,
                (None, None) => continue,
            };
            if to <= from {
                bump(&mut report.counts, "empty_window");
                continue;
            }
            new_spans
                .entry(w.ticker.clone())
                .or_default()
                .push((from, to, key.clone()));
            kept.push((w.clone(), from, to));
        }
        keep.push((key.clone(), target.clone(), kept));
    }
    let mut doomed: BTreeSet<(String, String, i64)> = BTreeSet::new();
    for (ticker, list) in &new_spans {
        let mut all: Vec<(i64, i64, String)> = list.clone();
        let boot = spans.get(ticker).cloned().unwrap_or_default();
        for (f, t, owner) in list {
            let clash_boot = boot.iter().any(|(bf, bt, _)| f < bt && bf < t);
            let clash_new = list
                .iter()
                .any(|(of, ot, other)| other != owner && f < ot && of < t);
            if clash_boot || clash_new {
                doomed.insert((ticker.clone(), owner.clone(), *f));
                report
                    .overlaps_dropped
                    .push(format!("{ticker} {owner} from {f}"));
            }
        }
        all.extend(boot);
        all.sort();
        for pair in all.windows(2) {
            let (_, a_to, a) = &pair[0];
            let (b_from, _, b) = &pair[1];
            if a != b && a_to < b_from && !a.starts_with("bootstrap:") {
                report
                    .reuse_gaps
                    .push(format!("{ticker}: {a} ..{a_to} | {b} {b_from}.."));
            }
        }
    }

    // 6. Events.
    let mut events: Vec<ListingEvent> = Vec::new();
    let mut minted = 0u64;
    let mut class_counts: BTreeMap<String, u64> = BTreeMap::new();
    for (key, target, windows) in keep {
        let windows: Vec<(Window, i64, i64)> = windows
            .into_iter()
            .filter(|(w, f, _)| !doomed.contains(&(w.ticker.clone(), key.clone(), *f)))
            .collect();
        if windows.is_empty() {
            continue;
        }
        let id = &identities[&key];
        let is_minted = target.is_none();
        let instrument = match target {
            Some(instrument) => {
                bump(&mut report.counts, "attached_identities");
                instrument
            }
            None => {
                minted += 1;
                let class = id.kind.as_deref().and_then(class_of);
                bump(
                    &mut class_counts,
                    class.map_or("unclassified", |c| c.code()),
                );
                working
                    .mint(MarketId::Us, MINT_REASON, &input.source_revision)
                    .map_err(|e| MigrateError::invalid("mint", e.to_string()))?
            }
        };
        let base = &input.source_revision;
        for (w, from, to) in &windows {
            bump(
                &mut report.counts,
                format!(
                    "start_{}",
                    serde_json::to_value(w.start)
                        .unwrap_or_default()
                        .as_str()
                        .unwrap_or("?")
                ),
            );
            bump(
                &mut report.counts,
                format!(
                    "end_{}",
                    serde_json::to_value(w.end)
                        .unwrap_or_default()
                        .as_str()
                        .unwrap_or("?")
                ),
            );
            if w.ticker.contains('.') {
                bump(&mut report.counts, "class_share_windows");
            }
            let at = if w.kind == EventKind::Delisted {
                *to
            } else {
                *from
            };
            events.push(event(
                format!(
                    "us-history:{instrument}:{}:{}:{}",
                    w.venue.code(),
                    w.ticker,
                    w.from
                ),
                w.kind,
                &instrument,
                LISTING_PROVIDER,
                Alias::Venue {
                    venue: w.venue,
                    provider_symbol: w.ticker.clone(),
                },
                *from,
                Some(*to),
                format!("{base}#start={:?};end={:?}", w.start, w.end).to_lowercase(),
                at,
                input.ingested_at_ns,
            )?);
        }
        let first = windows.iter().map(|(_, f, _)| *f).min().expect("non-empty");
        let last = windows.iter().map(|(_, _, t)| *t).max().expect("non-empty");
        // Attached: the FIGI/CIK applies today too (open window); minted: until its last window.
        let span_to = if windows.iter().any(|(w, ..)| w.end == EndMark::Bootstrap) {
            None
        } else {
            Some(last)
        };
        for (scheme, codes) in [
            (SecurityScheme::FigiShareClass, &id.share_classes),
            (SecurityScheme::FigiComposite, &id.composites),
        ] {
            for code in codes {
                events.push(event(
                    format!("us-history:{instrument}:{}:{code}", scheme.code()),
                    EventKind::SecurityMapped,
                    &instrument,
                    FIGI_PROVIDER,
                    Alias::Security {
                        scheme,
                        security_code: code.clone(),
                    },
                    first,
                    span_to,
                    format!("{base}#figi"),
                    first,
                    input.ingested_at_ns,
                )?);
            }
        }
        for cik in &id.ciks {
            events.push(event(
                format!("us-history:{instrument}:SEC_CIK:{cik}"),
                EventKind::IssuerMapped,
                &instrument,
                CIK_PROVIDER,
                Alias::Issuer {
                    scheme: IssuerScheme::SecCik,
                    issuer_code: cik.clone(),
                },
                first,
                span_to,
                format!("{base}#cik"),
                first,
                input.ingested_at_ns,
            )?);
        }
        if is_minted && let Some(class) = id.kind.as_deref().and_then(class_of) {
            events.push(event(
                format!("us-history:{instrument}:CLASS:{}", class.code()),
                EventKind::Classified,
                &instrument,
                LISTING_PROVIDER,
                Alias::Class { class },
                first,
                None,
                format!("{base}#type"),
                first,
                input.ingested_at_ns,
            )?);
        }
    }
    report.counts.insert("minted".into(), minted);
    for (class, n) in class_counts {
        report.counts.insert(format!("minted_{class}"), n);
    }
    report.counts.insert(
        "active_not_in_master".into(),
        report.active_not_in_master.len() as u64,
    );
    report
        .counts
        .insert("reuse_gaps".into(), report.reuse_gaps.len() as u64);
    report.counts.insert(
        "overlaps_dropped".into(),
        report.overlaps_dropped.len() as u64,
    );
    report
        .counts
        .insert("paired_by_cik".into(), report.paired_by_cik.len() as u64);
    report.counts.insert(
        "unresolved_pairings".into(),
        report.unresolved_pairings.len() as u64,
    );

    // 7. Self-check: the rebuilt master resolves every new window to its own
    // instrument at both ends; anything else is dropped and reported.
    let mut all = master.events().to_vec();
    all.extend(events.iter().cloned());
    let rebuilt =
        SymbolMaster::replay(all).map_err(|e| MigrateError::invalid("replay", e.to_string()))?;
    let mut bad: BTreeSet<String> = BTreeSet::new();
    for e in &events {
        let Some(venue) = e.alias().venue() else {
            continue;
        };
        let ends = [
            e.valid_from_ns(),
            e.valid_to_ns().map_or(e.valid_from_ns(), |t| t - 1),
        ];
        for at in ends {
            let got = rebuilt.resolve(&ResolveQuery::at_venue(
                LISTING_PROVIDER,
                venue,
                e.alias().value(),
                at,
            ));
            if got.instrument() != Some(e.instrument()) {
                bad.insert(e.event_id().to_string());
                report
                    .self_check_dropped
                    .push(format!("{} at {at}: {}", e.event_id(), got.code()));
                break;
            }
        }
    }
    events.retain(|e| !bad.contains(e.event_id()));
    report.counts.insert("events".into(), events.len() as u64);

    // ④ lane tickers at their last bar (noon ET).
    let mut final_events = master.events().to_vec();
    final_events.extend(events.iter().cloned());
    let finished = SymbolMaster::replay(final_events)
        .map_err(|e| MigrateError::invalid("replay", e.to_string()))?;
    for (ticker, last_bar) in &input.lane {
        let at = et_midnight_ns(*last_bar)? + 12 * 3_600_000_000_000;
        let got = finished.resolve(&ResolveQuery::any_venue(LISTING_PROVIDER, ticker, at));
        bump(&mut report.lane, got.code());
        if got.instrument().is_none() {
            report
                .lane_unresolved
                .push(format!("{ticker} {last_bar} {}", got.code()));
        }
        let Some(first_bar) = input.lane_first.get(ticker) else {
            continue;
        };
        let (lo, hi) = (et_midnight_ns(*first_bar)?, at);
        let mut holders: BTreeMap<String, Vec<(i64, Option<i64>)>> = BTreeMap::new();
        for e in finished.events() {
            if e.alias().venue().is_some()
                && e.alias().value() == ticker
                && !finished.is_superseded(e.event_id())
                && e.valid_from_ns() <= hi
                && e.valid_to_ns().is_none_or(|t| t > lo)
            {
                holders
                    .entry(e.instrument().as_str().to_string())
                    .or_default()
                    .push((e.valid_from_ns(), e.valid_to_ns()));
            }
        }
        if holders.len() > 1 {
            let day = |ns: i64| {
                chrono::DateTime::from_timestamp_nanos(ns)
                    .date_naive()
                    .to_string()
            };
            let parts: Vec<String> = holders
                .iter()
                .map(|(id, spans)| {
                    let from = spans.iter().map(|s| s.0).min().unwrap_or(lo);
                    let to = spans
                        .iter()
                        .map(|s| s.1)
                        .max()
                        .flatten()
                        .map_or_else(|| "open".to_string(), day);
                    format!("{id} [{}..{to}]", day(from))
                })
                .collect();
            report.lane_straddles.push(format!(
                "{ticker} {first_bar}..{last_bar}: {}",
                parts.join(" | ")
            ));
        }
    }
    report
        .counts
        .insert("lane_straddles".into(), report.lane_straddles.len() as u64);

    let mut hasher = Sha256::new();
    let mut rows: Vec<String> = events
        .iter()
        .map(|e| serde_json::to_string(&e.to_wire()).unwrap_or_default())
        .collect();
    rows.sort();
    for row in &rows {
        hasher.update(row.as_bytes());
        hasher.update(b"\n");
    }
    report.events_sha256 = hex::encode(hasher.finalize());
    Ok(Derivation { events, report })
}

#[allow(clippy::too_many_arguments)]
fn event(
    event_id: String,
    kind: EventKind,
    instrument: &CanonicalId,
    provider: &str,
    alias: Alias,
    from: i64,
    to: Option<i64>,
    source_revision: String,
    at: i64,
    ingested: i64,
) -> Result<ListingEvent, MigrateError> {
    ListingEvent::new(NewListingEvent {
        event_id,
        revision: 0,
        kind,
        instrument: instrument.clone(),
        provider_id: provider.to_string(),
        alias,
        valid_from_ns: from,
        valid_to_ns: to,
        source_id: SOURCE_ID.to_string(),
        source_revision,
        occurred_at_ns: at,
        available_at_ns: at,
        ingested_at_ns: ingested.max(at),
        supersedes: None,
    })
    .map_err(|e| MigrateError::invalid("event", e.to_string()))
}

// ── files ───────────────────────────────────────────────────────────────────

/// What to read and whether to write.
#[derive(Clone, Debug)]
pub struct Options {
    /// The stored `fetch_us_identity --out` folder (snapshots/, lists/, events/;
    /// no longer fetched since 2026-10-18).
    pub source: PathBuf,
    /// Lake root holding the committed ledger (read; written on `apply`).
    pub lake_root: PathBuf,
    /// Optional `ticker,last_bar` CSV of the D1 lane (report ④).
    pub lane: Option<PathBuf>,
    /// Optional lane-cut file (`ticker,valid_from,reason`) promoted with the ledger.
    pub lane_cuts: Option<PathBuf>,
    /// Commit the events.
    pub apply: bool,
}

pub(crate) fn read_parquet(
    path: &Path,
) -> Result<Vec<arrow::record_batch::RecordBatch>, MigrateError> {
    let file = std::fs::File::open(path)
        .map_err(|e| MigrateError::invalid("source", format!("{}: {e}", path.display())))?;
    let reader = parquet::arrow::arrow_reader::ParquetRecordBatchReaderBuilder::try_new(file)
        .and_then(|b| b.build())
        .map_err(|e| MigrateError::invalid("source", format!("{}: {e}", path.display())))?;
    reader
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| MigrateError::invalid("source", format!("{}: {e}", path.display())))
}

pub(crate) fn text(
    batch: &arrow::record_batch::RecordBatch,
    name: &str,
    row: usize,
) -> Option<String> {
    use arrow::array::{Array, StringArray};
    let col = batch.column_by_name(name)?;
    let col = col.as_any().downcast_ref::<StringArray>()?;
    (!col.is_null(row))
        .then(|| col.value(row).to_string())
        .filter(|s| !s.is_empty())
}

fn received(batch: &arrow::record_batch::RecordBatch, row: usize) -> i64 {
    use arrow::array::{Array, Int64Array};
    batch
        .column_by_name("received_at_ns")
        .and_then(|c| {
            c.as_any()
                .downcast_ref::<Int64Array>()
                .map(|a| if a.is_null(row) { 0 } else { a.value(row) })
        })
        .unwrap_or(0)
}

fn files(dir: &Path) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "parquet"))
        .collect();
    out.sort();
    out
}

/// Reads the fetch job's files into an [`Input`].
pub fn load_input(source: &Path, lane: Option<&Path>) -> Result<Input, MigrateError> {
    let mut input = Input::default();
    let mut newest = 0i64;
    for path in files(&source.join("snapshots")) {
        let name = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or_default();
        let Some(day) = name
            .strip_prefix("date=")
            .and_then(|d| NaiveDate::parse_from_str(d, "%Y-%m-%d").ok())
        else {
            continue;
        };
        input.snapshots.push(day);
        for batch in read_parquet(&path)? {
            for row in 0..batch.num_rows() {
                newest = newest.max(received(&batch, row));
                let (Some(ticker), Some(exchange)) = (
                    text(&batch, "ticker", row),
                    text(&batch, "primary_exchange", row),
                ) else {
                    continue;
                };
                input.observations.push(Observation {
                    as_of: day,
                    ticker,
                    exchange,
                    kind: text(&batch, "type", row),
                    cik: text(&batch, "cik", row),
                    composite: text(&batch, "composite_figi", row),
                    share_class: text(&batch, "share_class_figi", row),
                });
            }
        }
    }
    input.snapshots.sort();
    let inactive = source.join("lists").join("inactive.parquet");
    if inactive.is_file() {
        for batch in read_parquet(&inactive)? {
            for row in 0..batch.num_rows() {
                newest = newest.max(received(&batch, row));
                let Some(ticker) = text(&batch, "ticker", row) else {
                    continue;
                };
                input.delisted.push(DelistedRow {
                    ticker,
                    cik: text(&batch, "cik", row),
                    composite: text(&batch, "composite_figi", row),
                    share_class: text(&batch, "share_class_figi", row),
                    delisted: text(&batch, "delisted_utc", row)
                        .and_then(|d| NaiveDate::parse_from_str(d.get(..10)?, "%Y-%m-%d").ok()),
                });
            }
        }
    }
    for path in files(&source.join("events")) {
        for batch in read_parquet(&path)? {
            for row in 0..batch.num_rows() {
                newest = newest.max(received(&batch, row));
                let (Some(composite), Some(date), Some(ticker)) = (
                    text(&batch, "query_id", row),
                    text(&batch, "event_date", row),
                    text(&batch, "ticker", row),
                ) else {
                    continue;
                };
                if let Ok(date) = NaiveDate::parse_from_str(&date, "%Y-%m-%d") {
                    input.changes.push(TickerChange {
                        composite,
                        date,
                        ticker,
                    });
                }
            }
        }
    }
    input.ingested_at_ns = newest;
    let (first, last) = (input.snapshots.first(), input.snapshots.last());
    input.source_revision = format!(
        "massive:us_identity@{}~{}",
        first.map(ToString::to_string).unwrap_or_default(),
        last.map(ToString::to_string).unwrap_or_default()
    );
    if let Some(lane) = lane {
        let text = std::fs::read_to_string(lane)
            .map_err(|e| MigrateError::invalid("lane", format!("{}: {e}", lane.display())))?;
        // `ticker,last_bar[,first_bar]`.
        for line in text.lines().skip(1) {
            let cols: Vec<&str> = line.split(',').map(str::trim).collect();
            let date = |i: usize| {
                cols.get(i)
                    .and_then(|d| NaiveDate::parse_from_str(d, "%Y-%m-%d").ok())
            };
            if let (Some(t), Some(last)) = (cols.first(), date(1)) {
                input.lane.insert((*t).to_string(), last);
                if let Some(first) = date(2) {
                    input.lane_first.insert((*t).to_string(), first);
                }
            }
        }
    }
    Ok(input)
}

/// Loads, derives, and on `apply` commits one generation (gen + the new events).
pub fn run(options: &Options, approval: Option<&ApprovalToken>) -> Result<Report, MigrateError> {
    let input = load_input(&options.source, options.lane.as_deref())?;
    let master = crate::symbols::load_master(&options.lake_root, MarketId::Us)?;
    let Derivation { events, mut report } = derive(&input, &master)?;
    let cuts_bytes = match &options.lane_cuts {
        Some(path) => {
            let bytes = std::fs::read(path).map_err(|e| {
                MigrateError::invalid("lane-cuts", format!("{}: {e}", path.display()))
            })?;
            let text = String::from_utf8(bytes.clone())
                .map_err(|e| MigrateError::invalid("lane-cuts", e.to_string()))?;
            let cuts = stock_lake::lane_cuts::LaneCuts::parse(&text).map_err(|e| {
                MigrateError::invalid("lane-cuts", format!("{}: {e}", path.display()))
            })?;
            report.lane_cuts = cuts
                .iter()
                .map(|(ticker, ns)| {
                    let day = chrono::DateTime::from_timestamp_nanos(ns).date_naive();
                    format!("{ticker}@{day}")
                })
                .collect();
            report.lane_cuts_sha256 = Some(hex::encode(Sha256::digest(&bytes)));
            Some(bytes)
        }
        None => None,
    };
    if !options.apply {
        return Ok(report);
    }
    let approval = approval.ok_or_else(|| MigrateError::ApprovalRefused {
        reason: "writing US history into the symbol master needs --approval-file <path>"
            .to_string(),
    })?;
    tracing::info!(approval = %approval.line, events = events.len(), sha = %report.events_sha256, "committing US history");
    let committed: Vec<ListingEvent> = master
        .events()
        .iter()
        .filter(|e| e.instrument().market() == MarketId::Us)
        .cloned()
        .collect();
    let mut for_period = committed;
    for_period.extend(events);
    let expected_prev = arrow_io::current_generation(&options.lake_root, MarketId::Us, PERIOD)
        .map_err(|e| MigrateError::invalid("generation", e.to_string()))?
        .unwrap_or(0);
    let lineage = vec![
        input.source_revision.clone(),
        format!("sha256:{}", report.events_sha256),
    ];
    let manifest = arrow_io::commit(&CommitLedger {
        root: &options.lake_root,
        market: MarketId::Us,
        period: PERIOD,
        events: &for_period,
        writer_id: crate::TOOL_ID,
        source_revisions: &lineage,
        expected_prev,
    })
    .map_err(|e| MigrateError::invalid("commit", e.to_string()))?;
    report.dry_run = false;
    report.generation = Some(manifest.generation());
    // The cuts judged against this event set become effective with it (lead 2026-10-07).
    if let Some(bytes) = cuts_bytes {
        let data_root = options
            .lake_root
            .parent()
            .and_then(Path::parent)
            .ok_or_else(|| MigrateError::invalid("lake-root", "has no data root above it"))?;
        let target = data_root.join(stock_lake::lane_cuts::relative_path(MarketId::Us));
        if let Some(dir) = target.parent() {
            std::fs::create_dir_all(dir).map_err(|e| {
                MigrateError::invalid("lane-cuts", format!("{}: {e}", dir.display()))
            })?;
        }
        let tmp = target.with_extension("csv.tmp");
        std::fs::write(&tmp, &bytes)
            .map_err(|e| MigrateError::invalid("lane-cuts", format!("{}: {e}", tmp.display())))?;
        std::fs::rename(&tmp, &target).map_err(|e| {
            MigrateError::invalid("lane-cuts", format!("{}: {e}", target.display()))
        })?;
        tracing::info!(target = %target.display(), "lane cuts placed with the ledger");
    }
    Ok(report)
}

/// Writes the report into `out_dir`.
pub fn write_report(report: &Report, out_dir: &Path) -> Result<PathBuf, MigrateError> {
    std::fs::create_dir_all(out_dir)
        .map_err(|e| MigrateError::invalid("out", format!("{}: {e}", out_dir.display())))?;
    let path = out_dir.join(REPORT_FILE);
    let text = serde_json::to_string_pretty(report)
        .map_err(|e| MigrateError::invalid("report", e.to_string()))?;
    std::fs::write(&path, text + "\n")
        .map_err(|e| MigrateError::invalid("out", format!("{}: {e}", path.display())))?;
    Ok(path)
}
