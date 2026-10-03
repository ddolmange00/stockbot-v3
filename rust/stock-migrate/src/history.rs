//! `symbols history` — every security the KRX daily board printed, listed
//! today or not, gets a permanent id and its listed windows (IN-0086 PIT
//! universe, `plan/DAT.md` DAT-17).
//!
//! # Why the board, and what it proves
//!
//! The symbol master was bootstrapped from today's universe file, so it knows
//! only the securities listed **now**. A replay of 2012 against it resolves the
//! companies that later went bankrupt, merged away or moved off the board as
//! `UNKNOWN` — the survivorship bias the PIT universe rule forbids. The KRX daily
//! board (`sto/stk_bydd_trd` · `sto/ksq_bydd_trd`, ingested whole by
//! `scripts/ops/backfill_krx_board.py`) lists every security listed **on that
//! day**, halted ones included (a halted issue prints zero prices and lands as a
//! `NO_TRADE` marker, not as an absence). So, over the sessions the lake holds a
//! whole-board coverage marker for (`coverage:D1:<date>:krx_openapi:ALL`):
//!
//! * a code is **present** on a session when it has a bar or a `NO_TRADE`
//!   marker that day;
//! * a code is **absent** on a covered session otherwise — a `MISSING` marker
//!   (requested, not received) is neither;
//! * sessions without the marker say nothing either way.
//!
//! A **run** is a stretch of presence; it ends where the code is absent from more
//! than [`BRIDGE_MAX_SESSIONS`] covered sessions in a row (a shorter absence is
//! bridged and counted — a board does not drop a listed issue, but a source
//! glitch should not split a security in two). A run whose last presence is
//! followed by more than that many covered absent sessions is **delisted**; one
//! that reaches the end of the data is still listed. A first run that starts at
//! the first covered sessions of the data is **start-censored**: listed on or
//! before that day, not listed that day.
//!
//! # Identity: one code, one security?
//!
//! A KRX short code is the middle of the ISIN and is normally the security's for
//! life, but nothing in the board says that a code printed in 2012 and again in
//! 2019 after a gap is the same security. The optional `kr_listing_history.v1`
//! document (`python -m stockbot_io.jobs.collect_kr_listing_history`, KRX
//! Open API 종목기본정보 sampled at month starts) carries the ISIN behind each
//! code, its listing date and its security group. With it:
//!
//! * a run's identity = the one ISIN observed under the code at a snapshot
//!   inside the run (two = a contradiction, reported, nothing written);
//! * runs of one code with one ISIN are one id (`RELISTED` windows); different
//!   ISINs are different ids — **ticker reuse**;
//! * a start-censored run opens at the listing date (earliest over the boards
//!   the ISIN was seen on, so a KOSDAQ → KOSPI move keeps its first listing);
//! * security group `주권` = class `STOCK`; any other group (REIT, infrastructure
//!   fund, depositary receipt, foreign share…) leaves the class **unstated**
//!   (SYM-2: an id with no class is unknown, never "probably a stock").
//!
//! Without the document every run whose identity cannot be shown is its own id
//! (a reappearance after a long absence is not assumed to be the same security)
//! and no class is stated — so the board-only mode is a **dry run only**:
//! `--apply` refuses it, because a permanent id minted without its ISIN can
//! never be joined to its other windows later.
//!
//! # What is written
//!
//! For a security the master has no window for: a mint and `LISTED` (+
//! `DELISTED` restating the same key with `valid_to`, revision 1), `RELISTED`
//! (+ `DELISTED`) for later runs of the same ISIN, and `CLASSIFIED` (+
//! `DECLASSIFIED` at the last delisting) when the class is known. For an id the
//! master already has whose window opens after the run that contains it starts
//! (the bootstrap snapshot instant, or a board-transfer listing date): one
//! `MAPPING_CORRECTED` reopening the window at the run start, and the same for
//! its class record — the `symbols listing-dates` rule, with the board as the
//! evidence. Existing ids, windows and events are never edited; a run that
//! overlaps windows of two instruments is a reported skip.
//!
//! Windows are `[00:00 KST of the first session, 00:00 KST after the last)`.
//! `occurred_at` = the window edge, `available_at` = the edge (a listing or a
//! delisting is public when it happens) or the observation instant for a
//! correction and a class statement, `ingested_at` = the observation instant —
//! which must sort after the newest committed event of its period
//! (`symbols::sorts_after_committed`).
//!
//! **KR only**: a US ticker is renamed and reused, the US roster holds today's
//! listings only, and no free source here names a delisted US security's ticker
//! history.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};

use arrow::array::{Array, Int64Array, StringArray};
use chrono::{DateTime, Datelike, Duration, NaiveDate};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use stock_domain::market::MarketId;
use stock_lake::layout;
use stock_lake::reader::{Verify, read_manifest_at, read_partition};
use stock_symbol::CanonicalId;
use stock_symbol::class::InstrumentClass;
use stock_symbol::event::{Alias, EventKind, ListingEvent, NewListingEvent};
use stock_symbol::master::{Listing, SymbolMaster};
use stock_symbol::venue::Venue;

use crate::error::MigrateError;
use crate::retention::ApprovalToken;
use crate::symbols::{self, BootstrapOptions};

/// Contract name of the report.
pub const HISTORY_REPORT_SCHEMA: &str = "symbols_history_report.v1";
/// File name of the report.
pub const HISTORY_REPORT_FILE: &str = "symbols_history_report.v1.json";
/// Contract name of the listing-history document.
pub const LISTING_HISTORY_SCHEMA: &str = "kr_listing_history.v1";
/// Version of the run / identity / window rules above.
pub const HISTORY_RULE: &str = "symbols-history.2026-10-04.1";
/// `source_id` of the listing windows (the board appearances).
pub const APPEARANCE_SOURCE_ID: &str = "krx-board-appearance";
/// Provider whose whole-board coverage marker makes a session count.
pub const BOARD_SOURCE: &str = "krx_openapi";
/// Scope of a whole-board coverage marker.
pub const BOARD_SCOPE: &str = "ALL";
/// Longest run of covered absent sessions that is bridged instead of ending a
/// run (and the absence a delisting needs beyond the last presence).
pub const BRIDGE_MAX_SESSIONS: usize = 5;
/// The security group the listing-history document names an ordinary share by.
pub const STOCK_SECURITY_GROUP: &str = "주권";
/// Reason recorded against every id this tool mints.
pub const MINT_REASON: &str =
    "board history: a security the KRX daily board printed that the master had no window for";

const BARS_DATASET: &str = "bars";
const BENCHMARK_SOURCE_PREFIX: &str = "kis_index_daily";
const ID_SCHEME_PREFIX: &str = "id-scheme:";
const KST_OFFSET_S: i64 = 9 * 3_600;

/// Days since 0001-01-01 (`NaiveDate::num_days_from_ce`).
type Day = i32;

// ── board appearance ────────────────────────────────────────────────────────

/// Which codes the board printed on which sessions.
#[derive(Clone, Debug, Default)]
pub struct BoardAppearance {
    /// D1 month partitions read.
    pub periods: usize,
    /// Sessions with a whole-board coverage marker, ascending.
    pub covered: Vec<Day>,
    /// Code → sessions it was present on (bar or `NO_TRADE`), ascending.
    pub present: BTreeMap<String, Vec<Day>>,
    /// Instrument ids that are not a board short code (an index series), with
    /// the bar count.
    pub not_board_codes: BTreeMap<String, u64>,
}

impl BoardAppearance {
    /// Content address of the appearance table: same table, same revision.
    pub fn digest(&self) -> String {
        let mut hasher = Sha256::new();
        hasher.update(format!("{HISTORY_RULE}\n"));
        hasher.update(b"covered:");
        for day in &self.covered {
            hasher.update(format!("{day},"));
        }
        for (code, days) in &self.present {
            hasher.update(format!("\n{code}:"));
            for day in days {
                hasher.update(format!("{day},"));
            }
        }
        hex::encode(hasher.finalize())[..16].to_string()
    }
}

/// Whether `id` is a KRX short code: six upper-case ASCII alphanumerics, the
/// first a digit (`005930`, `0091P0`) — never an index name.
pub fn is_board_code(id: &str) -> bool {
    id.len() == 6
        && id
            .bytes()
            .all(|b| b.is_ascii_digit() || b.is_ascii_uppercase())
        && id.as_bytes()[0].is_ascii_digit()
}

fn kst_day(ts_ns: i64) -> Day {
    (DateTime::from_timestamp_nanos(ts_ns) + Duration::seconds(KST_OFFSET_S))
        .date_naive()
        .num_days_from_ce()
}

fn day_date(day: Day) -> NaiveDate {
    NaiveDate::from_num_days_from_ce_opt(day).unwrap_or(NaiveDate::MIN)
}

fn day_iso(day: Day) -> String {
    day_date(day).format("%Y-%m-%d").to_string()
}

fn day_compact(day: Day) -> String {
    day_date(day).format("%Y%m%d").to_string()
}

fn parse_day(text: &str) -> Option<Day> {
    NaiveDate::parse_from_str(text, "%Y-%m-%d")
        .ok()
        .map(|date| date.num_days_from_ce())
}

/// 00:00 KST of `day`, UTC ns.
fn kst_midnight_ns(day: Day) -> Result<i64, MigrateError> {
    let midnight = day_date(day)
        .and_hms_opt(0, 0, 0)
        .ok_or_else(|| MigrateError::invalid("day", format!("{} has no midnight", day_iso(day))))?;
    (midnight.and_utc().timestamp() - KST_OFFSET_S)
        .checked_mul(1_000_000_000)
        .ok_or_else(|| {
            MigrateError::invalid("day", format!("{} leaves the ns range", day_iso(day)))
        })
}

/// `coverage:D1:<date>:<source>:<scope>` → the session when it is a
/// whole-board marker of [`BOARD_SOURCE`].
fn board_coverage_day(entry: &str) -> Option<Day> {
    let mut parts = entry.splitn(5, ':');
    match (
        parts.next(),
        parts.next(),
        parts.next(),
        parts.next(),
        parts.next(),
    ) {
        (Some("coverage"), Some("D1"), Some(date), Some(BOARD_SOURCE), Some(BOARD_SCOPE)) => {
            parse_day(date)
        }
        _ => None,
    }
}

/// `bar-status:D1:<date>:NO_TRADE:<id>` → `(session, id)`.
fn no_trade_marker(entry: &str) -> Option<(Day, &str)> {
    let mut parts = entry.splitn(5, ':');
    match (
        parts.next(),
        parts.next(),
        parts.next(),
        parts.next(),
        parts.next(),
    ) {
        (Some("bar-status"), Some("D1"), Some(date), Some("NO_TRADE"), Some(id)) => {
            parse_day(date).map(|day| (day, id))
        }
        _ => None,
    }
}

/// Reads every committed KR D1 month: bars, `NO_TRADE` markers and whole-board
/// coverage markers. Refuses a canonical-id generation (the board codes are the
/// raw scheme) and a generation with a file that did not verify.
pub fn load_board_appearance(lake_root: &Path) -> Result<BoardAppearance, MigrateError> {
    let lake = |err: stock_lake::LakeError| MigrateError::invalid("lake", err.to_string());
    let base = layout::partition_dir(lake_root, BARS_DATASET, "market=KR/tf=D1").map_err(lake)?;
    let mut out = BoardAppearance::default();
    let mut covered: BTreeSet<Day> = BTreeSet::new();
    let mut present: HashMap<String, Vec<Day>> = HashMap::new();
    if !base.is_dir() {
        return Ok(out);
    }
    let mut names: Vec<String> = layout::list_dir(&base)
        .map_err(lake)?
        .into_iter()
        .filter(|(name, is_dir)| *is_dir && name.starts_with("period="))
        .map(|(name, _)| name)
        .collect();
    names.sort();
    for name in names {
        let partition = format!("market=KR/tf=D1/{name}");
        let dir = layout::partition_dir(lake_root, BARS_DATASET, &partition).map_err(lake)?;
        let Some(generation) = layout::read_current(&dir).map_err(lake)? else {
            continue;
        };
        let outcome =
            read_partition(lake_root, BARS_DATASET, &partition, Verify::Sha256).map_err(lake)?;
        if !outcome.quarantined.is_empty() {
            return Err(MigrateError::invalid(
                "lake",
                format!(
                    "{partition} generation {} has {} file(s) that did not verify; a short month \
                     would read as absences",
                    outcome.generation,
                    outcome.quarantined.len()
                ),
            ));
        }
        let manifest =
            read_manifest_at(lake_root, BARS_DATASET, &partition, generation).map_err(lake)?;
        for entry in manifest.source_revisions() {
            if let Some(scheme) = entry.strip_prefix(ID_SCHEME_PREFIX)
                && scheme != "raw"
            {
                return Err(MigrateError::invalid(
                    "lake",
                    format!(
                        "{partition} is written in the {scheme} id scheme; the board history reads \
                         the raw short codes"
                    ),
                ));
            }
            if let Some(day) = board_coverage_day(entry) {
                covered.insert(day);
            } else if let Some((day, id)) = no_trade_marker(entry)
                && is_board_code(id)
            {
                present.entry(id.to_string()).or_default().push(day);
            }
        }
        for batch in &outcome.batches {
            let text = |column: &str| -> Result<&StringArray, MigrateError> {
                batch
                    .column_by_name(column)
                    .and_then(|c| c.as_any().downcast_ref::<StringArray>())
                    .ok_or_else(|| {
                        MigrateError::invalid("lake", format!("{partition}: {column} is not Utf8"))
                    })
            };
            let ids = text("instrument_id")?;
            let sources = text("source_id")?;
            let ts = batch
                .column_by_name("ts_ns")
                .and_then(|c| c.as_any().downcast_ref::<Int64Array>())
                .ok_or_else(|| {
                    MigrateError::invalid("lake", format!("{partition}: ts_ns is not Int64"))
                })?;
            for index in 0..batch.num_rows() {
                let id = ids.value(index);
                if sources.value(index).starts_with(BENCHMARK_SOURCE_PREFIX) || !is_board_code(id) {
                    *out.not_board_codes.entry(id.to_string()).or_default() += 1;
                    continue;
                }
                present
                    .entry(id.to_string())
                    .or_default()
                    .push(kst_day(ts.value(index)));
            }
        }
        out.periods += 1;
    }
    out.covered = covered.into_iter().collect();
    out.present = present
        .into_iter()
        .map(|(code, mut days)| {
            days.sort_unstable();
            days.dedup();
            (code, days)
        })
        .collect();
    Ok(out)
}

// ── runs ────────────────────────────────────────────────────────────────────

/// One stretch of presence of one code.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Run {
    /// First session present.
    pub first: Day,
    /// Last session present.
    pub last: Day,
    /// Sessions present.
    pub sessions: usize,
    /// Listed on or before `first` (no covered absence before it).
    pub start_censored: bool,
    /// More than [`BRIDGE_MAX_SESSIONS`] covered absent sessions follow `last`.
    pub delisted: bool,
    /// Covered absent sessions after `last` (when not delisted: a recent
    /// absence that does not yet prove a delisting).
    pub trailing_absent: usize,
    /// Absences of 1..=[`BRIDGE_MAX_SESSIONS`] covered sessions bridged inside.
    pub bridged: usize,
}

/// Covered sessions strictly between `a` and `b`.
fn covered_between(covered: &[Day], a: Day, b: Day) -> usize {
    let from = covered.partition_point(|day| *day <= a);
    let to = covered.partition_point(|day| *day < b);
    to.saturating_sub(from)
}

/// The runs of one code's presence days (ascending, deduplicated).
pub fn runs_of(days: &[Day], covered: &[Day]) -> Vec<Run> {
    let mut out: Vec<Run> = Vec::new();
    let Some(&first) = days.first() else {
        return out;
    };
    let mut current = Run {
        first,
        last: first,
        sessions: 1,
        start_censored: covered.partition_point(|day| *day < first) <= BRIDGE_MAX_SESSIONS,
        delisted: false,
        trailing_absent: 0,
        bridged: 0,
    };
    for &day in &days[1..] {
        let absent = covered_between(covered, current.last, day);
        if absent > BRIDGE_MAX_SESSIONS {
            out.push(current.clone());
            current = Run {
                first: day,
                last: day,
                sessions: 1,
                start_censored: false,
                delisted: false,
                trailing_absent: 0,
                bridged: 0,
            };
            continue;
        }
        if absent > 0 {
            current.bridged += 1;
        }
        current.last = day;
        current.sessions += 1;
    }
    out.push(current);
    let nexts: Vec<Option<Day>> = out
        .iter()
        .skip(1)
        .map(|run| Some(run.first))
        .chain([None])
        .collect();
    for (run, next) in out.iter_mut().zip(nexts) {
        run.trailing_absent = match next {
            // The gap to the next run is longer than a bridge by construction.
            Some(next) => covered_between(covered, run.last, next),
            None => covered.len() - covered.partition_point(|day| *day <= run.last),
        };
        run.delisted = run.trailing_absent > BRIDGE_MAX_SESSIONS;
    }
    out
}

// ── listing-history document ────────────────────────────────────────────────

/// `kr_listing_history.v1`.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ListingHistoryDoc {
    schema_version: String,
    market: String,
    source_id: String,
    source_revision: String,
    fetched_at_utc: String,
    /// Base dates whose both boards were read, ascending.
    snapshots: Vec<String>,
    observations: Vec<Observation>,
    #[serde(default)]
    skipped: Vec<serde_json::Value>,
    #[serde(default)]
    #[allow(dead_code)]
    source_revisions: Vec<String>,
}

/// One (ISIN, short code) pair as the base-info snapshots saw it.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Observation {
    isin: String,
    symbol: String,
    name: String,
    boards: Vec<String>,
    list_date: Option<String>,
    security_group: Option<String>,
    share_kind: Option<String>,
    first_snapshot: String,
    last_snapshot: String,
    snapshots_seen: u32,
}

/// A parsed observation.
#[derive(Clone, Debug)]
struct Seen {
    isin: String,
    name: String,
    list_date: Option<Day>,
    group: Option<String>,
    first: Day,
    last: Day,
}

impl Seen {
    fn class(&self) -> Option<InstrumentClass> {
        (self.group.as_deref() == Some(STOCK_SECURITY_GROUP)).then_some(InstrumentClass::Stock)
    }
}

/// The listing-history evidence, indexed by code.
#[derive(Clone, Debug)]
struct ListingHistory {
    source_id: String,
    source_revision: String,
    fetched_at_ns: i64,
    snapshots: usize,
    by_symbol: HashMap<String, Vec<Seen>>,
    skipped: usize,
}

fn read_listing_history(path: &Path, market: MarketId) -> Result<ListingHistory, MigrateError> {
    let text = crate::read_text(path)?;
    let doc: ListingHistoryDoc =
        serde_json::from_str(&text).map_err(|err| MigrateError::json(path, err))?;
    if doc.schema_version != LISTING_HISTORY_SCHEMA {
        return Err(MigrateError::invalid(
            "listing-history",
            format!(
                "schema_version is {:?}, expected {LISTING_HISTORY_SCHEMA:?}",
                doc.schema_version
            ),
        ));
    }
    if doc.market != market.code() {
        return Err(MigrateError::invalid(
            "listing-history",
            format!(
                "the document is about {}, the run about {}",
                doc.market,
                market.code()
            ),
        ));
    }
    let fetched_at_ns = symbols::rfc3339_ns(&doc.fetched_at_utc)?;
    let mut by_symbol: HashMap<String, Vec<Seen>> = HashMap::new();
    for obs in &doc.observations {
        let bad = |what: &str| {
            MigrateError::invalid(
                "listing-history",
                format!("{}/{}: {what}", obs.symbol, obs.isin),
            )
        };
        let first = parse_day(&obs.first_snapshot)
            .ok_or_else(|| bad("first_snapshot is not YYYY-MM-DD"))?;
        let last =
            parse_day(&obs.last_snapshot).ok_or_else(|| bad("last_snapshot is not YYYY-MM-DD"))?;
        if last < first || obs.snapshots_seen == 0 {
            return Err(bad("the snapshot range is empty or reversed"));
        }
        let list_date = match &obs.list_date {
            Some(text) => Some(parse_day(text).ok_or_else(|| bad("list_date is not YYYY-MM-DD"))?),
            None => None,
        };
        let _ = (&obs.boards, &obs.share_kind);
        by_symbol.entry(obs.symbol.clone()).or_default().push(Seen {
            isin: obs.isin.clone(),
            name: obs.name.clone(),
            list_date,
            group: obs.security_group.clone(),
            first,
            last,
        });
    }
    Ok(ListingHistory {
        source_id: doc.source_id,
        source_revision: doc.source_revision,
        fetched_at_ns,
        snapshots: doc.snapshots.len(),
        by_symbol,
        skipped: doc.skipped.len(),
    })
}

/// What the document says about one run.
#[derive(Clone, Debug)]
enum Identity {
    /// No snapshot inside the run named the code.
    Unknown,
    /// Exactly one ISIN inside the run.
    Known(Seen),
    /// Several ISINs inside one run.
    Conflict(Vec<String>),
}

fn identity_of(run: &Run, seen: Option<&Vec<Seen>>) -> Identity {
    let Some(seen) = seen else {
        return Identity::Unknown;
    };
    let mut inside: Vec<&Seen> = seen
        .iter()
        .filter(|obs| obs.first <= run.last && obs.last >= run.first)
        .collect();
    inside.sort_by(|a, b| a.isin.cmp(&b.isin));
    inside.dedup_by(|a, b| a.isin == b.isin);
    match inside.as_slice() {
        [] => Identity::Unknown,
        [one] => {
            // The same ISIN may be observed more than once (a second row for the
            // same pair is not expected, but the earliest listing date wins).
            let list_date = seen
                .iter()
                .filter(|obs| obs.isin == one.isin)
                .filter_map(|obs| obs.list_date)
                .min();
            Identity::Known(Seen {
                list_date,
                ..(*one).clone()
            })
        }
        many => Identity::Conflict(many.iter().map(|obs| obs.isin.clone()).collect()),
    }
}

// ── report ──────────────────────────────────────────────────────────────────

/// One window a new or existing id gets.
#[derive(Clone, Debug, Serialize)]
pub struct WindowOut {
    /// First session (`YYYY-MM-DD`).
    pub first_session: String,
    /// Last session.
    pub last_session: String,
    /// Window start, UTC ns.
    pub valid_from_ns: i64,
    /// Window end, UTC ns; `None` = still listed.
    pub valid_to_ns: Option<i64>,
    /// `LISTED` or `RELISTED`.
    pub kind: String,
    /// The window opens at the listing date of the document (start-censored run).
    pub opened_at_listing_date: bool,
    /// Sessions present.
    pub sessions: usize,
}

/// One id this run mints.
#[derive(Clone, Debug, Serialize)]
pub struct HistoryAssignment {
    /// The new id.
    pub instrument_id: String,
    /// Board code.
    pub symbol: String,
    /// ISIN, when the document showed one.
    pub isin: Option<String>,
    /// Name from the document.
    pub name: Option<String>,
    /// Class stated (`STOCK`) or `None` (unstated).
    pub instrument_class: Option<String>,
    /// Security group the document gave.
    pub security_group: Option<String>,
    /// Windows.
    pub windows: Vec<WindowOut>,
}

/// One window of an existing id reopened earlier.
#[derive(Clone, Debug, Serialize)]
pub struct HistoryExtension {
    /// Existing id.
    pub instrument_id: String,
    /// Board code.
    pub symbol: String,
    /// Window start before.
    pub previous_valid_from_ns: i64,
    /// Window start after.
    pub valid_from_ns: i64,
    /// First session of the run.
    pub first_session: String,
    /// The class record was reopened too.
    pub class_reopened: bool,
    /// Event superseded.
    pub supersedes: String,
}

/// One run that produced nothing, with the reason.
#[derive(Clone, Debug, Serialize)]
pub struct HistorySkip {
    /// Board code.
    pub symbol: String,
    /// First session of the run.
    pub first_session: String,
    /// Why.
    pub reason: String,
}

/// A code more than one id stands behind.
#[derive(Clone, Debug, Serialize)]
pub struct CodeReuse {
    /// Board code.
    pub symbol: String,
    /// Ids, in window order.
    pub instruments: Vec<String>,
    /// ISINs behind them, when known.
    pub isins: Vec<Option<String>>,
    /// `ISIN` (the document proves different securities) or `NO_IDENTITY`
    /// (split because nothing showed they were one).
    pub basis: String,
}

/// Outcome of one `symbols history` run.
#[derive(Clone, Debug, Serialize)]
pub struct HistoryReport {
    /// [`HISTORY_REPORT_SCHEMA`].
    pub schema_version: &'static str,
    /// [`HISTORY_RULE`].
    pub rule: &'static str,
    /// Market.
    pub market: String,
    /// Provider the aliases are registered under.
    pub provider_id: String,
    /// Lake read.
    pub lake_root: String,
    /// Listing-history document, when given.
    pub listing_history: Option<String>,
    /// Its revision.
    pub listing_history_revision: Option<String>,
    /// Base-date snapshots it holds.
    pub listing_history_snapshots: usize,
    /// Its own skipped rows.
    pub listing_history_skipped: usize,
    /// Appearance-table revision (content address).
    pub appearance_revision: String,
    /// `ingested_at` of every event.
    pub observed_at_ns: i64,
    /// Ledger partition written.
    pub period: String,
    /// False only when `--apply` was given.
    pub dry_run: bool,
    /// D1 months read.
    pub d1_periods: usize,
    /// Sessions with a whole-board marker.
    pub covered_sessions: usize,
    /// First and last of them.
    pub covered_range: Option<(String, String)>,
    /// Codes present at least once.
    pub codes: usize,
    /// Runs.
    pub runs: usize,
    /// Runs that end in a delisting.
    pub delisted_runs: usize,
    /// Runs still listed at the end of the data.
    pub open_runs: usize,
    /// Open runs with a recent absence of 1..=BRIDGE sessions.
    pub recent_absence_runs: usize,
    /// Start-censored runs.
    pub start_censored_runs: usize,
    /// Bridged short absences.
    pub bridged_absences: usize,
    /// Runs already inside a window of the master.
    pub already_mapped_runs: usize,
    /// Highest id before this run.
    pub resumed_after: Option<String>,
    /// New ids.
    pub minted: usize,
    /// New ids per class (`UNSTATED` for none).
    pub minted_by_class: BTreeMap<String, usize>,
    /// New ids that are delisted today.
    pub minted_delisted: usize,
    /// New ids.
    pub assignments: Vec<HistoryAssignment>,
    /// Existing windows reopened earlier.
    pub extensions: Vec<HistoryExtension>,
    /// Windows added to an existing id (same ISIN, earlier or later run).
    pub windows_added_to_existing: usize,
    /// Codes more than one id stands behind.
    pub code_reuse: Vec<CodeReuse>,
    /// Runs that produced nothing.
    pub skipped: Vec<HistorySkip>,
    /// Master codes the board never printed (sample of 50).
    pub master_codes_not_on_board: Vec<String>,
    /// Count of them.
    pub master_codes_not_on_board_count: usize,
    /// Non-board ids in the D1 lake (index series), with bar counts.
    pub not_board_codes: BTreeMap<String, u64>,
    /// Events written (or that `--apply` would write).
    pub events: usize,
    /// Committed generation; `None` on a dry run.
    pub generation: Option<u64>,
}

/// What to read and whether to write.
#[derive(Clone, Debug)]
pub struct HistoryOptions {
    /// Market; KR only.
    pub market: MarketId,
    /// Provider the aliases are registered under.
    pub provider_id: String,
    /// Canonical lake root (bars and the symbol master).
    pub lake_root: PathBuf,
    /// `kr_listing_history.v1`, optional.
    pub listing_history: Option<PathBuf>,
    /// Observation instant; required without a document, else the document's
    /// `fetched_at_utc` (and then it must not be given).
    pub observed_at_ns: Option<i64>,
    /// `false` = dry run.
    pub apply: bool,
}

// ── run ─────────────────────────────────────────────────────────────────────

/// One run with its decision.
#[derive(Clone, Debug)]
struct Placed {
    symbol: String,
    run: Run,
    identity: Identity,
    start_day: Day,
    opened_at_listing_date: bool,
}

impl Placed {
    fn start_ns(&self) -> Result<i64, MigrateError> {
        kst_midnight_ns(self.start_day)
    }

    fn end_ns(&self) -> Result<Option<i64>, MigrateError> {
        if self.run.delisted {
            Ok(Some(kst_midnight_ns(self.run.last + 1)?))
        } else {
            Ok(None)
        }
    }

    fn isin(&self) -> Option<&str> {
        match &self.identity {
            Identity::Known(seen) => Some(&seen.isin),
            _ => None,
        }
    }
}

/// Builds the events, reports, and commits on `--apply`.
pub fn run(
    options: &HistoryOptions,
    approval: Option<&ApprovalToken>,
) -> Result<HistoryReport, MigrateError> {
    if options.market != MarketId::Kr {
        return Err(MigrateError::invalid(
            "market",
            format!(
                "{} board history is refused: a ticker is renamed and reused there and no source \
                 here names a delisted security's ticker history",
                options.market.code()
            ),
        ));
    }
    if options.apply && options.listing_history.is_none() {
        // A board-only run splits every reappearance into its own id and states
        // no class. Ids are permanent: once minted that way, a later document
        // cannot join them back. The board-only mode is a diagnostic dry run.
        return Err(MigrateError::invalid(
            "listing-history",
            "--apply needs --listing-history: without the ISIN evidence every reappearance \
             becomes its own permanent id and no class is stated; run the board-only mode as a \
             dry run",
        ));
    }
    let doc = match &options.listing_history {
        Some(path) => Some(read_listing_history(path, options.market)?),
        None => None,
    };
    let observed_at_ns = match (&doc, options.observed_at_ns) {
        (Some(doc), None) => doc.fetched_at_ns,
        (None, Some(at)) => at,
        (Some(_), Some(_)) => {
            return Err(MigrateError::invalid(
                "observed-at",
                "the listing-history document carries its own instant; --observed-at would \
                 contradict it",
            ));
        }
        (None, None) => {
            return Err(MigrateError::invalid(
                "observed-at",
                "without --listing-history the observation instant must be given (RFC 3339); \
                 this tool reads no clock",
            ));
        }
    };
    let period = DateTime::from_timestamp_nanos(observed_at_ns)
        .format("%Y")
        .to_string();

    let appearance = load_board_appearance(&options.lake_root)?;
    if appearance.covered.is_empty() {
        return Err(MigrateError::invalid(
            "lake",
            "no KR D1 session carries a whole-board coverage marker; absences cannot be told \
             from gaps",
        ));
    }
    let appearance_revision = appearance.digest();
    let source_revision = match &doc {
        Some(doc) => format!("board@{appearance_revision}+{}", doc.source_revision),
        None => format!("board@{appearance_revision}"),
    };

    let master = symbols::load_master(&options.lake_root, options.market)?;
    let committed = symbols::load_committed(&BootstrapOptions {
        from: options.lake_root.clone(),
        market: options.market,
        provider_id: options.provider_id.clone(),
        lake_root: Some(options.lake_root.clone()),
        apply: false,
    })?;
    let mut working = master.clone();
    let resumed_after = working.highest_issued(options.market);

    // Live KRX windows of the provider, by code.
    let mut windows: HashMap<String, Vec<Listing>> = HashMap::new();
    for listing in master.records() {
        if listing.provider_id() == options.provider_id && listing.venue() == Some(Venue::Krx) {
            windows
                .entry(listing.symbol().to_string())
                .or_default()
                .push(listing.clone());
        }
    }

    let mut report = HistoryReport {
        schema_version: HISTORY_REPORT_SCHEMA,
        rule: HISTORY_RULE,
        market: options.market.code().to_string(),
        provider_id: options.provider_id.clone(),
        lake_root: options.lake_root.display().to_string(),
        listing_history: options
            .listing_history
            .as_ref()
            .map(|path| path.display().to_string()),
        listing_history_revision: doc.as_ref().map(|d| d.source_revision.clone()),
        listing_history_snapshots: doc.as_ref().map_or(0, |d| d.snapshots),
        listing_history_skipped: doc.as_ref().map_or(0, |d| d.skipped),
        appearance_revision: appearance_revision.clone(),
        observed_at_ns,
        period: period.clone(),
        dry_run: !options.apply,
        d1_periods: appearance.periods,
        covered_sessions: appearance.covered.len(),
        covered_range: appearance
            .covered
            .first()
            .zip(appearance.covered.last())
            .map(|(a, b)| (day_iso(*a), day_iso(*b))),
        codes: appearance.present.len(),
        runs: 0,
        delisted_runs: 0,
        open_runs: 0,
        recent_absence_runs: 0,
        start_censored_runs: 0,
        bridged_absences: 0,
        already_mapped_runs: 0,
        resumed_after: resumed_after.map(|id| id.as_str().to_string()),
        minted: 0,
        minted_by_class: BTreeMap::new(),
        minted_delisted: 0,
        assignments: Vec::new(),
        extensions: Vec::new(),
        windows_added_to_existing: 0,
        code_reuse: Vec::new(),
        skipped: Vec::new(),
        master_codes_not_on_board: Vec::new(),
        master_codes_not_on_board_count: 0,
        not_board_codes: appearance.not_board_codes.clone(),
        events: 0,
        generation: None,
    };
    let mut not_on_board: Vec<String> = windows
        .keys()
        .filter(|code| !appearance.present.contains_key(*code))
        .cloned()
        .collect();
    not_on_board.sort();
    report.master_codes_not_on_board_count = not_on_board.len();
    report.master_codes_not_on_board = not_on_board.into_iter().take(50).collect();

    let mut events: Vec<ListingEvent> = Vec::new();
    // New-id groups in deterministic order: (code, first session of the group).
    let mut new_groups: Vec<(String, Vec<Placed>)> = Vec::new();

    for (symbol, days) in &appearance.present {
        let runs = runs_of(days, &appearance.covered);
        let seen = doc.as_ref().and_then(|d| d.by_symbol.get(symbol));
        let code_windows = windows.get(symbol).cloned().unwrap_or_default();
        let mut placed: Vec<Placed> = Vec::new();
        for run in runs {
            report.runs += 1;
            report.bridged_absences += run.bridged;
            if run.delisted {
                report.delisted_runs += 1;
            } else {
                report.open_runs += 1;
                if run.trailing_absent > 0 {
                    report.recent_absence_runs += 1;
                }
            }
            if run.start_censored {
                report.start_censored_runs += 1;
            }
            let identity = identity_of(&run, seen);
            if let Identity::Conflict(isins) = &identity {
                report.skipped.push(HistorySkip {
                    symbol: symbol.clone(),
                    first_session: day_iso(run.first),
                    reason: format!(
                        "the listing history names {} ISINs under this code inside one run ({}); \
                         one stretch of board presence cannot be two securities — nothing written",
                        isins.len(),
                        isins.join(", ")
                    ),
                });
                continue;
            }
            let (start_day, opened_at_listing_date) = match (&identity, run.start_censored) {
                (Identity::Known(obs), true) => match obs.list_date {
                    Some(listed) if listed < run.first => (listed, true),
                    _ => (run.first, false),
                },
                _ => (run.first, false),
            };
            placed.push(Placed {
                symbol: symbol.clone(),
                run,
                identity,
                start_day,
                opened_at_listing_date,
            });
        }

        // Pass 1: runs inside existing windows. They fix the id of their ISIN.
        let mut isin_ids: BTreeMap<String, CanonicalId> = BTreeMap::new();
        let mut pending: Vec<Placed> = Vec::new();
        let mut code_ids: Vec<(Day, String, Option<String>)> = Vec::new();
        let last_first = placed.last().map(|p| p.run.first);
        for item in placed {
            let start_ns = item.start_ns()?;
            let end_ns = item.end_ns()?;
            let overlapping: Vec<&Listing> = code_windows
                .iter()
                .filter(|w| {
                    w.valid_from_ns() < end_ns.unwrap_or(i64::MAX)
                        && w.valid_to_ns().is_none_or(|to| to > start_ns)
                })
                .collect();
            let mut instruments: Vec<&CanonicalId> =
                overlapping.iter().map(|w| w.instrument()).collect();
            instruments.sort();
            instruments.dedup();
            match instruments.as_slice() {
                [] => pending.push(item),
                [instrument] => {
                    let instrument = (*instrument).clone();
                    if let Some(isin) = item.isin() {
                        isin_ids.insert(isin.to_string(), instrument.clone());
                    }
                    code_ids.push((
                        item.run.first,
                        instrument.as_str().to_string(),
                        item.isin().map(str::to_string),
                    ));
                    let earliest = overlapping
                        .iter()
                        .min_by_key(|w| w.valid_from_ns())
                        .copied()
                        .cloned();
                    let Some(earliest) = earliest else { continue };
                    if earliest.valid_from_ns() <= start_ns {
                        report.already_mapped_runs += 1;
                        if item.run.delisted
                            && Some(item.run.first) == last_first
                            && overlapping.iter().any(|w| w.valid_to_ns().is_none())
                        {
                            report.skipped.push(HistorySkip {
                                symbol: item.symbol.clone(),
                                first_session: day_iso(item.run.first),
                                reason: format!(
                                    "the board stopped printing it after {} but the master window \
                                     {} is still open; not closed here (a halt the board omits, or \
                                     a delisting to confirm)",
                                    day_iso(item.run.last),
                                    earliest.event_id()
                                ),
                            });
                        }
                        continue;
                    }
                    // The run starts before the window that covers it: reopen it.
                    let clash = master.listings_of(&instrument).into_iter().find(|other| {
                        other.event_id() != earliest.event_id()
                            && other.provider_id() == options.provider_id
                            && other.venue() == Some(Venue::Krx)
                            && other.valid_from_ns() < earliest.valid_from_ns()
                            && other.valid_to_ns().is_none_or(|to| to > start_ns)
                    });
                    if let Some(other) = clash {
                        report.skipped.push(HistorySkip {
                            symbol: item.symbol.clone(),
                            first_session: day_iso(item.run.first),
                            reason: format!(
                                "{instrument} has another KRX window ({}, {}) inside the gap; a \
                                 rename history is not reopened from board presence",
                                other.symbol(),
                                other.event_id()
                            ),
                        });
                        continue;
                    }
                    let (extension, mut new_events) = extend(
                        &working,
                        &instrument,
                        &earliest,
                        &item,
                        start_ns,
                        options,
                        observed_at_ns,
                        &source_revision,
                        doc.as_ref(),
                    )?;
                    for event in &new_events {
                        working
                            .append(event.clone())
                            .map_err(|err| MigrateError::invalid("event", err.to_string()))?;
                    }
                    events.append(&mut new_events);
                    report.extensions.push(extension);
                }
                many => report.skipped.push(HistorySkip {
                    symbol: item.symbol.clone(),
                    first_session: day_iso(item.run.first),
                    reason: format!(
                        "the run overlaps master windows of {} instruments ({}); resolve the \
                         contradiction first",
                        many.len(),
                        many.iter()
                            .map(|id| id.as_str())
                            .collect::<Vec<_>>()
                            .join(", ")
                    ),
                }),
            }
        }

        // Pass 2: runs outside every window. Same ISIN as an existing id → its
        // window; same ISIN as another pending run → one new id; else its own id.
        let mut groups: BTreeMap<String, Vec<Placed>> = BTreeMap::new();
        for item in pending {
            if let Some(isin) = item.isin()
                && let Some(instrument) = isin_ids.get(isin).cloned()
            {
                let existing_first = working
                    .listings_of(&instrument)
                    .into_iter()
                    .filter(|l| l.provider_id() == options.provider_id && l.venue().is_some())
                    .map(Listing::valid_from_ns)
                    .min();
                let new_events = windows_events(
                    &instrument,
                    std::slice::from_ref(&item),
                    existing_first,
                    options,
                    observed_at_ns,
                    &source_revision,
                )?;
                for event in &new_events {
                    working
                        .append(event.clone())
                        .map_err(|err| MigrateError::invalid("event", err.to_string()))?;
                }
                events.extend(new_events);
                report.windows_added_to_existing += 1;
                code_ids.push((
                    item.run.first,
                    instrument.as_str().to_string(),
                    Some(isin.to_string()),
                ));
                continue;
            }
            let key = match item.isin() {
                Some(isin) => format!("isin:{isin}"),
                None => format!("run:{}", day_compact(item.run.first)),
            };
            groups.entry(key).or_default().push(item);
        }
        let mut ordered: Vec<Vec<Placed>> = groups.into_values().collect();
        ordered.sort_by_key(|group| group.first().map_or(Day::MAX, |p| p.run.first));
        for group in ordered {
            new_groups.push((symbol.clone(), group));
        }
        // Reuse is decided after minting; remember the existing ones now.
        if !code_ids.is_empty() {
            report.code_reuse.push(CodeReuse {
                symbol: symbol.clone(),
                instruments: code_ids.iter().map(|(_, id, _)| id.clone()).collect(),
                isins: code_ids.iter().map(|(_, _, isin)| isin.clone()).collect(),
                basis: String::new(),
            });
        }
    }

    // Mint in (code, first session) order — the determinism guarantee.
    new_groups.sort_by(|a, b| {
        a.0.cmp(&b.0)
            .then_with(|| a.1[0].run.first.cmp(&b.1[0].run.first))
    });
    for (symbol, group) in &new_groups {
        let instrument = working
            .mint(options.market, MINT_REASON, &source_revision)
            .map_err(|err| MigrateError::invalid("mint", err.to_string()))?;
        let mut new_events = windows_events(
            &instrument,
            group,
            None,
            options,
            observed_at_ns,
            &source_revision,
        )?;
        let identity = group.iter().find_map(|p| match &p.identity {
            Identity::Known(seen) => Some(seen.clone()),
            _ => None,
        });
        let class = identity.as_ref().and_then(Seen::class);
        if let (Some(class), Some(doc)) = (class, doc.as_ref()) {
            new_events.extend(class_events(
                &instrument,
                symbol,
                class,
                group,
                options,
                observed_at_ns,
                doc,
            )?);
        }
        for event in &new_events {
            working
                .append(event.clone())
                .map_err(|err| MigrateError::invalid("event", err.to_string()))?;
        }
        events.extend(new_events);
        let class_code = class.map(|c| c.code().to_string());
        *report
            .minted_by_class
            .entry(class_code.clone().unwrap_or_else(|| "UNSTATED".to_string()))
            .or_default() += 1;
        if group.last().is_some_and(|p| p.run.delisted) {
            report.minted_delisted += 1;
        }
        let mut windows_out = Vec::new();
        for (index, item) in group.iter().enumerate() {
            windows_out.push(WindowOut {
                first_session: day_iso(item.run.first),
                last_session: day_iso(item.run.last),
                valid_from_ns: item.start_ns()?,
                valid_to_ns: item.end_ns()?,
                kind: if index == 0 { "LISTED" } else { "RELISTED" }.to_string(),
                opened_at_listing_date: item.opened_at_listing_date,
                sessions: item.run.sessions,
            });
        }
        report.assignments.push(HistoryAssignment {
            instrument_id: instrument.as_str().to_string(),
            symbol: symbol.clone(),
            isin: identity.as_ref().map(|s| s.isin.clone()),
            name: identity.as_ref().map(|s| s.name.clone()),
            instrument_class: class_code,
            security_group: identity.as_ref().and_then(|s| s.group.clone()),
            windows: windows_out,
        });
        let isin = identity.as_ref().map(|s| s.isin.clone());
        if let Some(entry) = report.code_reuse.iter_mut().find(|r| r.symbol == *symbol) {
            entry.instruments.push(instrument.as_str().to_string());
            entry.isins.push(isin);
        } else {
            report.code_reuse.push(CodeReuse {
                symbol: symbol.clone(),
                instruments: vec![instrument.as_str().to_string()],
                isins: vec![isin],
                basis: String::new(),
            });
        }
    }
    report.minted = report.assignments.len();
    report.code_reuse.retain(|reuse| {
        let distinct: BTreeSet<&String> = reuse.instruments.iter().collect();
        distinct.len() > 1
    });
    for reuse in &mut report.code_reuse {
        let mut paired: Vec<(String, Option<String>)> = reuse
            .instruments
            .iter()
            .cloned()
            .zip(reuse.isins.iter().cloned())
            .collect();
        paired.sort();
        paired.dedup();
        reuse.instruments = paired.iter().map(|(id, _)| id.clone()).collect();
        reuse.isins = paired.iter().map(|(_, isin)| isin.clone()).collect();
        reuse.basis = if reuse.isins.iter().all(Option::is_some) {
            "ISIN".to_string()
        } else {
            "NO_IDENTITY".to_string()
        };
    }
    report.code_reuse.sort_by(|a, b| a.symbol.cmp(&b.symbol));
    report
        .skipped
        .sort_by(|a, b| (&a.symbol, &a.first_session).cmp(&(&b.symbol, &b.first_session)));
    report.events = events.len();

    // The ledger with the new events has to replay — the check every reader runs.
    let mut all: Vec<ListingEvent> = master.events().to_vec();
    all.extend(events.iter().cloned());
    SymbolMaster::replay(all)
        .map_err(|err| MigrateError::invalid("symbol-master", err.to_string()))?;
    let period_committed = committed.get(&period).map_or(&[][..], Vec::as_slice);
    symbols::sorts_after_committed(
        period_committed,
        &events,
        options
            .listing_history
            .as_deref()
            .unwrap_or_else(|| Path::new("--observed-at")),
    )?;

    if !options.apply || events.is_empty() {
        return Ok(report);
    }
    let approval = approval.ok_or_else(|| MigrateError::ApprovalRefused {
        reason: "writing board history into the symbol master needs --approval-file <path>"
            .to_string(),
    })?;
    let mut revisions = vec![
        format!("{APPEARANCE_SOURCE_ID}@{source_revision}"),
        stock_symbol::id_scheme_marker("canonical"),
    ];
    if let Some(doc) = &doc {
        revisions.push(format!("{}@{}", doc.source_id, doc.source_revision));
    }
    let generation = symbols::commit_period(
        &options.lake_root,
        options.market,
        &period,
        period_committed,
        &events,
        &revisions,
    )?;
    tracing::warn!(
        approval = %approval.line,
        market = options.market.code(),
        period = %period,
        generation,
        minted = report.minted,
        extended = report.extensions.len(),
        events = report.events,
        "symbol master board history written"
    );
    report.generation = Some(generation);
    Ok(report)
}

/// Writes the report into `out_dir`.
pub fn write_report(report: &HistoryReport, out_dir: &Path) -> Result<PathBuf, MigrateError> {
    crate::write_report(out_dir, HISTORY_REPORT_FILE, report)
}

// ── events ──────────────────────────────────────────────────────────────────

#[allow(clippy::too_many_arguments)]
fn event(
    event_id: String,
    revision: u32,
    kind: EventKind,
    instrument: &CanonicalId,
    alias: Alias,
    valid: (i64, Option<i64>),
    source: (&str, &str),
    pit: (i64, i64, i64),
    supersedes: Option<String>,
    provider_id: &str,
) -> Result<ListingEvent, MigrateError> {
    ListingEvent::new(NewListingEvent {
        event_id,
        revision,
        kind,
        instrument: instrument.clone(),
        provider_id: provider_id.to_string(),
        alias,
        valid_from_ns: valid.0,
        valid_to_ns: valid.1,
        source_id: source.0.to_string(),
        source_revision: source.1.to_string(),
        occurred_at_ns: pit.0,
        available_at_ns: pit.1,
        ingested_at_ns: pit.2,
        supersedes,
    })
    .map_err(|err| MigrateError::invalid("event", err.to_string()))
}

/// Listing windows of one id: the first opens with `LISTED`, later ones with
/// `RELISTED`, each closed one restated by `DELISTED` (same key, revision 1).
/// `existing_first_ns` = start of the earliest window the id already has.
fn windows_events(
    instrument: &CanonicalId,
    runs: &[Placed],
    existing_first_ns: Option<i64>,
    options: &HistoryOptions,
    observed_at_ns: i64,
    source_revision: &str,
) -> Result<Vec<ListingEvent>, MigrateError> {
    let mut out = Vec::new();
    for (index, item) in runs.iter().enumerate() {
        let alias = Alias::Venue {
            venue: Venue::Krx,
            provider_symbol: item.symbol.clone(),
        };
        let start_ns = item.start_ns()?;
        // The id's first window is its listing; every later one a relisting. A
        // window added beside an existing id's own is `LISTED` only when it
        // comes before all of them.
        let kind = if index == 0 && existing_first_ns.is_none_or(|first| start_ns < first) {
            EventKind::Listed
        } else {
            EventKind::Relisted
        };
        let stem = format!(
            "history:{}:{source_revision}:{}:{}",
            options.market.code(),
            item.symbol,
            day_compact(item.run.first)
        );
        out.push(event(
            format!("{stem}:{}", kind.code().to_ascii_lowercase()),
            0,
            kind,
            instrument,
            alias.clone(),
            (start_ns, None),
            (APPEARANCE_SOURCE_ID, source_revision),
            (start_ns, start_ns, observed_at_ns),
            None,
            &options.provider_id,
        )?);
        if let Some(end_ns) = item.end_ns()? {
            out.push(event(
                format!("{stem}:delisted"),
                1,
                EventKind::Delisted,
                instrument,
                alias,
                (start_ns, Some(end_ns)),
                (APPEARANCE_SOURCE_ID, source_revision),
                (end_ns, end_ns, observed_at_ns),
                None,
                &options.provider_id,
            )?);
        }
    }
    Ok(out)
}

/// The class record of a new id: from its first window to its last delisting.
fn class_events(
    instrument: &CanonicalId,
    symbol: &str,
    class: InstrumentClass,
    runs: &[Placed],
    options: &HistoryOptions,
    observed_at_ns: i64,
    doc: &ListingHistory,
) -> Result<Vec<ListingEvent>, MigrateError> {
    let (Some(first), Some(last)) = (runs.first(), runs.last()) else {
        return Ok(Vec::new());
    };
    let start_ns = first.start_ns()?;
    let stem = format!(
        "history-class:{}:{}:{symbol}:{}",
        options.market.code(),
        doc.source_revision,
        day_compact(first.run.first)
    );
    let alias = Alias::Class { class };
    let mut out = vec![event(
        format!("{stem}:classified"),
        0,
        EventKind::Classified,
        instrument,
        alias.clone(),
        (start_ns, None),
        (&doc.source_id, &doc.source_revision),
        (start_ns, observed_at_ns, observed_at_ns),
        None,
        &options.provider_id,
    )?];
    if let Some(end_ns) = last.end_ns()? {
        out.push(event(
            format!("{stem}:declassified"),
            1,
            EventKind::Declassified,
            instrument,
            alias,
            (start_ns, Some(end_ns)),
            (&doc.source_id, &doc.source_revision),
            (end_ns, observed_at_ns, observed_at_ns),
            None,
            &options.provider_id,
        )?);
    }
    Ok(out)
}

/// Reopens an existing window (and its class record) at the run start.
#[allow(clippy::too_many_arguments)]
fn extend(
    master: &SymbolMaster,
    instrument: &CanonicalId,
    window: &Listing,
    item: &Placed,
    start_ns: i64,
    options: &HistoryOptions,
    observed_at_ns: i64,
    source_revision: &str,
    doc: Option<&ListingHistory>,
) -> Result<(HistoryExtension, Vec<ListingEvent>), MigrateError> {
    let stem = format!(
        "history:{}:{source_revision}:{}:{}",
        options.market.code(),
        item.symbol,
        day_compact(item.run.first)
    );
    let mut out = vec![event(
        format!("{stem}:extend"),
        window.revision() + 1,
        EventKind::MappingCorrected,
        instrument,
        window.alias().clone(),
        (start_ns, window.valid_to_ns()),
        (APPEARANCE_SOURCE_ID, source_revision),
        (start_ns, observed_at_ns, observed_at_ns),
        Some(window.event_id().to_string()),
        &options.provider_id,
    )?];
    // The class belongs to the security for its whole life: a class record that
    // opened with the old window start moves with it. Only one record, and only
    // one that starts after the new start; anything else is left as it is.
    let classes: Vec<&Listing> = master
        .listings_of(instrument)
        .into_iter()
        .filter(|l| l.provider_id() == options.provider_id && l.alias().class().is_some())
        .collect();
    let mut class_reopened = false;
    if let [record] = classes.as_slice()
        && record.valid_from_ns() > start_ns
    {
        let (source_id, revision) = match doc {
            Some(doc) => (doc.source_id.as_str(), doc.source_revision.as_str()),
            None => (APPEARANCE_SOURCE_ID, source_revision),
        };
        out.push(event(
            format!("{stem}:extend-class"),
            record.revision() + 1,
            EventKind::MappingCorrected,
            instrument,
            record.alias().clone(),
            (start_ns, record.valid_to_ns()),
            (source_id, revision),
            (start_ns, observed_at_ns, observed_at_ns),
            Some(record.event_id().to_string()),
            &options.provider_id,
        )?);
        class_reopened = true;
    }
    Ok((
        HistoryExtension {
            instrument_id: instrument.as_str().to_string(),
            symbol: item.symbol.clone(),
            previous_valid_from_ns: window.valid_from_ns(),
            valid_from_ns: start_ns,
            first_session: day_iso(item.run.first),
            class_reopened,
            supersedes: window.event_id().to_string(),
        },
        out,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(y: i32, m: u32, day: u32) -> Day {
        NaiveDate::from_ymd_opt(y, m, day)
            .unwrap()
            .num_days_from_ce()
    }

    #[test]
    fn board_codes_and_markers() {
        assert!(is_board_code("005930"));
        assert!(is_board_code("0091P0"));
        assert!(!is_board_code("KOSPI"));
        assert!(!is_board_code("KOSDAQ"));
        assert_eq!(
            board_coverage_day("coverage:D1:2012-03-05:krx_openapi:ALL"),
            Some(d(2012, 3, 5))
        );
        assert_eq!(
            board_coverage_day("coverage:D1:2012-03-05:krx_openapi:LISTED:2:ab"),
            None
        );
        assert_eq!(
            no_trade_marker("bar-status:D1:2012-03-05:NO_TRADE:015760"),
            Some((d(2012, 3, 5), "015760"))
        );
        assert_eq!(
            no_trade_marker("bar-status:D1:2012-03-05:MISSING:015760"),
            None
        );
    }

    #[test]
    fn runs_split_on_long_absence_and_bridge_short_ones() {
        let covered: Vec<Day> = (0..40).map(|i| d(2012, 1, 2) + i).collect();
        let c = |i: i32| d(2012, 1, 2) + i;
        // present 0..10, absent 10..12 (2 sessions, bridged), present 12..20,
        // absent 20..30 (10 sessions, split), present 30..33, absent to the end (7).
        let mut days: Vec<Day> = (0..10).map(c).collect();
        days.extend((12..20).map(c));
        days.extend((30..33).map(c));
        let runs = runs_of(&days, &covered);
        assert_eq!(runs.len(), 2);
        assert!(runs[0].start_censored && runs[0].delisted);
        assert_eq!(runs[0].bridged, 1);
        assert_eq!((runs[0].first, runs[0].last), (c(0), c(19)));
        assert!(!runs[1].start_censored);
        assert!(
            runs[1].delisted,
            "seven covered absences after the last presence"
        );
        assert_eq!(runs[1].trailing_absent, 7);
        // Absent only 3 sessions at the end: still listed, recent absence.
        let tail: Vec<Day> = (6..37).map(c).collect();
        let runs = runs_of(&tail, &covered);
        assert_eq!(runs.len(), 1);
        assert!(
            !runs[0].start_censored,
            "six covered absences before the first presence"
        );
        assert!(!runs[0].delisted && runs[0].trailing_absent == 3);
    }

    #[test]
    fn kst_window_edges() {
        // 2012-03-05 00:00 KST = 2012-03-04 15:00 UTC.
        let ns = kst_midnight_ns(d(2012, 3, 5)).unwrap();
        assert_eq!(ns, 1_330_873_200_000_000_000);
        assert_eq!(kst_day(ns), d(2012, 3, 5));
        // A 09:00 KST bar label lands on its own date.
        assert_eq!(kst_day(ns + 9 * 3_600 * 1_000_000_000), d(2012, 3, 5));
    }
}
