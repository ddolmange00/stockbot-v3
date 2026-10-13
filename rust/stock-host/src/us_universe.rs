//! The `STRATEGY.md` §2 US universe file (owner 2026-10-05, replacing the
//! 135-symbol legacy list): the monthly producer behind the `us-universe` bin,
//! and the reader that finds the version valid on a date ([`latest_valid`],
//! the deploy's and the jobs').
//!
//! # A version
//!
//! A build reads, as knowable at its `known_at` instant:
//!
//! | input | what |
//! |---|---|
//! | the listing master | `us_universe_master.v1` (`data/state/us_universe_master.json`): the NASDAQ Symbol Directory's common stocks by its own filter (`filter_revision`), each with its listing exchange — the candidates, every one |
//! | the daily bars | the canonical lake's US `D1` generations through [`LakeDailyBackfill`] — the reader the runner warms its store with, one bar per session — and their coverage (the sessions the source stated without a trade) |
//! | the official values beside them | the canonical lake's US `daily_values` generations ([`DailyValueBook`]): for a bar of a trade without its own official value, the one observed beside it and knowable at `known_at` (staged 15 minutes before it, the reference book's grace) — the bar's own statement wins, and where both state a session they are compared ([`Disagreements`]) |
//! | the market cap | the analysis lake's NASDAQ screener rows ([`ReferenceBook`], `us_universe_gate::us_cap`), the book the runner's grade and gate read |
//!
//! and judges every candidate by the rule ([`us_universe`]: its venue, then
//! the floors over the [`US_ADV_SESSIONS`] sessions ending at the as-of
//! session, the average over the `n ≥ 5` of them of a known official value —
//! rule `us_liquidity_floor.v2`, owner decision 2026-10-13 05:0x; the
//! runner's gate reads the same floors, `us_universe_gate.rs`). Each member
//! carries its `n` (`adv_sessions`): a listing younger than the window is a
//! member on the sessions it has.
//! A master listing is a common stock by the master's own filter, so the
//! rule's common-stock test is the master's. The as-of session is the latest
//! completed at `known_at` on the NYSE rule calendar the boot runs US on
//! ([`UsRuleCalendar::nyse`]), or, when the lake has not collected it yet, the
//! latest of the [`STEP_BACK_SESSIONS`] before it that the lake has (the
//! version records both). A version is valid from the session after its as-of
//! session.
//!
//! Under the commit clock a `bars.v1` row is knowable from the commit of the
//! generation it is read from, and the daily ingest rewrites its months every
//! session — so a build reads the lake as it is at `known_at`, and a
//! `known_at` before the latest commits reads months that are not there yet.
//! `known_at` is the build's instant, not a way to rebuild the past.
//!
//! # Files
//!
//! `<out_dir>/US_LIQUIDITY_FLOOR@<valid_from>.json` is a `stockbot_universe.v1`
//! file — the deploy's `FILE` universe and `stockbot_io.universe.load_universe`
//! read it — whose members are the candidates the rule admits, each with the
//! figures it was admitted on. Beside it lies the evidence, every candidate's
//! reading (`US_LIQUIDITY_FLOOR@<valid_from>.<sha256 16 hex>.evidence.parquet`,
//! named by its content and by the file). Both are written under a temporary
//! name and linked into place, never over an existing file: a version is never
//! rewritten, and every version is kept — a deployment names the version it
//! read. A build whose version exists with the same as-of session and members
//! writes nothing ([`Outcome::Unchanged`]); one with others refuses.
//!
//! # Refused rather than written
//!
//! A master fetched after `known_at` (a listing from the version's future); a
//! `daily_values` partition that cannot be read whole (its values would read
//! as never observed); an
//! as-of session the lake holds bars of for fewer than half the candidates its
//! median session holds — not collected yet — and, inside the window, such a
//! session (a collection gap: a whole market does not stop trading for a
//! session); a lake with no bar of any candidate; a book with no screener cap
//! of any candidate; and a rule that admits no candidate. Each would otherwise
//! shrink the universe with no cause anyone could see.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use arrow::array::{ArrayRef, Date32Array, Float64Array, Int64Array, StringArray, UInt32Array};
use arrow::datatypes::{DataType, Field, Schema};
use arrow::record_batch::RecordBatch;
use chrono::{DateTime, Datelike, NaiveDate, SecondsFormat};
use parquet::arrow::ArrowWriter;
use parquet::basic::{Compression, ZstdLevel};
use parquet::file::metadata::KeyValue;
use parquet::file::properties::WriterProperties;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use stock_data::calendar::{MarketCalendar, UsRuleCalendar, local_datetime, market_tz};
use stock_data::resample::session_interval;
use stock_domain::arrow_schema::Timeframe;
use stock_domain::lake::canonical_partition_segment;
use stock_domain::market::MarketId;
use stock_provider::orchestrator::registry::ProviderId;
use stock_strategy::registry::capability::builtin;
use stock_strategy::us_universe::{
    US_ADV_MIN_SESSIONS, US_ADV_SESSIONS, US_MIN_ADV_USD, US_MIN_MARKET_CAP_USD, US_UNIVERSE_RULE,
    UsListing, UsReading, UsVerdict, session_window, us_universe,
};

use crate::composition::daily_values::{
    Comparison, DISAGREEMENT_THRESHOLD, DailyValue, DailyValueBook, Disagreements,
};
use crate::composition::derive_reference::ReferenceBook;
use crate::composition::lake_daily::{
    DailyHistory, DayStatus, LakeDailyBackfill, RefusedRow, month_committed,
};
use crate::composition::universe_gate::completed_session;
use crate::composition::us_universe_gate::{us_cap, window_from_store};
use crate::composition::{BarStore, IngestClock};

/// The universe id: a version is `<UNIVERSE_ID>@<valid_from>.json`.
pub const UNIVERSE_ID: &str = "US_LIQUIDITY_FLOOR";
/// The file format the deploy and the jobs read.
pub const UNIVERSE_SCHEMA: &str = "stockbot_universe.v1";
/// The listing master's format.
pub const MASTER_SCHEMA: &str = "us_universe_master.v1";
/// The master's listing exchange → the KIS overseas exchange code (`EXCD`). TXSE (Texas Stock
/// Exchange, otherlisted `F`) → `AMS`: the read-only probe of 2026-10-09
/// (`scripts/ops/probe_kis_txse.py`) found the five names that moved NYSE→TXSE on 2026-10-05 trading
/// under `AMS` while their `NYS` cell froze at the 10-02 price with zero volume. The order exchange
/// the deploy derives from `AMS` (`AMEX`) is not verified for them (a live prerequisite).
pub const KIS_EXCD_MAP: [(&str, &str); 4] = [
    ("NASDAQ", "NAS"),
    ("NYSE", "NYS"),
    ("AMEX", "AMS"),
    ("TXSE", "AMS"),
];
/// A listing outside [`KIS_EXCD_MAP`] whose KIS code was verified one by one —
/// symbol → `EXCD` (`stockbot_io.providers.us.kis_symbols.VERIFIED_VENUES`,
/// the same table). CBOE (BATS): one `HHDFS76240000` call on `AMS`,
/// 2026-10-05 — its quotes; the order exchange the deploy derives from the code
/// is not verified by it (Shadow).
pub const VERIFIED_VENUES: [(&str, &str); 1] = [("CBOE", "AMS")];
/// Sessions a build without an as-of steps back over to the latest the lake
/// has collected.
pub const STEP_BACK_SESSIONS: usize = 5;
/// The labels the build's daily facts carry: nothing is routed, the lake is
/// read.
const ROUTE: &str = "us-universe.OHLCV.D1";
const PROVIDER: &str = "US_UNIVERSE";
/// The revision label of the NYSE rule calendar a build reads.
const CALENDAR_REVISION: &str = "nyse-rule";
const CONSTRUCTION_RULE: &str = "STRATEGY.md §2 US (owner 2026-10-05): a common stock of the \
    listing master (the NASDAQ Symbol Directory's common stocks by its filter_revision) listed on \
    NASDAQ, NYSE or AMEX, with a market cap of at least 300,000,000 USD (the NASDAQ screener's, as \
    of the as-of session) and an average official traded value of at least 10,000,000 USD over the \
    20 sessions ending at the as-of session (each session's consolidated daily bar's own value, or, \
    for a bar of a trade without one, the consolidated value observed beside it in daily_values and \
    knowable at known_at; a session the source stated without a trade counts 0). A figure not \
    known excludes (NOT_READY), never admits.";
const RETENTION: &str = "Every version is kept: a deployment names the version it read, and a \
    version is never rewritten.";

/// One listing of the master.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Listing {
    pub symbol: String,
    pub name: String,
    /// `NASDAQ` · `NYSE` · `AMEX` · `ARCA` · `BATS`.
    pub exchange: String,
}

/// The listing master, read and checked ([`load_master`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Master {
    pub source: String,
    pub source_date: String,
    pub filter_revision: String,
    pub fetched_at_utc: String,
    pub fetched_at_ns: i64,
    pub listings: Vec<Listing>,
}

#[derive(Deserialize)]
struct MasterFile {
    schema_version: String,
    source: String,
    source_date: String,
    filter_revision: String,
    fetched_at_utc: String,
    symbols: Vec<Listing>,
}

/// Reads the listing master: its format, a fetch instant, and one listing per
/// symbol, none blank — a master that says otherwise is refused, not read in
/// part.
pub fn load_master(path: &Path) -> Result<Master, String> {
    let what = |error: String| format!("listing master {}: {error}", path.display());
    let bytes = fs::read(path).map_err(|error| what(error.to_string()))?;
    let file: MasterFile =
        serde_json::from_slice(&bytes).map_err(|error| what(error.to_string()))?;
    if file.schema_version != MASTER_SCHEMA {
        return Err(what(format!(
            "schema_version `{}` is not {MASTER_SCHEMA}",
            file.schema_version
        )));
    }
    let fetched_at_ns = DateTime::parse_from_rfc3339(&file.fetched_at_utc)
        .ok()
        .and_then(|at| at.timestamp_nanos_opt())
        .ok_or_else(|| {
            what(format!(
                "fetched_at_utc `{}` is not an instant",
                file.fetched_at_utc
            ))
        })?;
    if file.symbols.is_empty() {
        return Err(what("no symbol".into()));
    }
    let mut seen = BTreeSet::new();
    for listing in &file.symbols {
        let symbol = listing.symbol.as_str();
        if symbol.is_empty() || symbol != symbol.trim() {
            return Err(what(format!("a blank or padded symbol `{symbol}`")));
        }
        if !seen.insert(symbol) {
            return Err(what(format!("{symbol} is listed twice")));
        }
    }
    Ok(Master {
        source: file.source,
        source_date: file.source_date,
        filter_revision: file.filter_revision,
        fetched_at_utc: file.fetched_at_utc,
        fetched_at_ns,
        listings: file.symbols,
    })
}

/// The KIS exchange code of `symbol` listed on `listing_exchange`: the
/// exchange's ([`KIS_EXCD_MAP`]), else the symbol's verified one
/// ([`VERIFIED_VENUES`]); `None` for a venue KIS cannot address (the daily
/// collector does not guess one either).
pub fn kis_excd(listing_exchange: &str, symbol: &str) -> Option<&'static str> {
    KIS_EXCD_MAP
        .iter()
        .find(|(exchange, _)| *exchange == listing_exchange)
        .or_else(|| {
            VERIFIED_VENUES
                .iter()
                .find(|(verified, _)| *verified == symbol)
        })
        .map(|(_, code)| *code)
}

/// What a build reads and where it writes.
#[derive(Clone, Debug)]
pub struct BuildRequest {
    /// The canonical lake (`data/lake/canonical`): the `bars` dataset's root.
    pub lake_root: PathBuf,
    /// The analysis lake (`data/lake/analysis`): `instrument_reference`.
    pub analysis_root: PathBuf,
    /// The listing master.
    pub master: PathBuf,
    /// Where the versions are kept.
    pub out_dir: PathBuf,
    /// The build's instant: nothing knowable later is read.
    pub known_at_ns: i64,
    /// The as-of session; `None` = the latest completed at `known_at_ns`
    /// that the lake has collected (module doc).
    pub as_of: Option<NaiveDate>,
}

/// Whether a build wrote its version.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Written,
    /// The version was there with the same as-of session and members.
    Unchanged,
}

/// The `NOT_READY` readings by what was not known; a reading may lack
/// several.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct NotReadyCauses {
    /// Fewer than five sessions of a known official value: no average
    /// (`TURNOVER_HISTORY_SHORT`).
    pub history_short: usize,
    /// Of those, a session of the window with neither a bar nor a no-trade
    /// statement.
    pub session_missing: usize,
    /// Of those, a session whose bar has no official traded value.
    pub session_unofficial: usize,
    /// No screener cap.
    pub cap_unknown: usize,
}

/// One candidate's reading: an evidence row.
#[derive(Clone, Debug, PartialEq)]
pub struct Candidate {
    pub listing: Listing,
    pub kis_excd: Option<&'static str>,
    pub reading: UsReading,
    /// The date the screener stated the cap for.
    pub cap_as_of: Option<NaiveDate>,
    /// The book's values its window read, by session.
    pub side_valued: Vec<(NaiveDate, DailyValue)>,
    /// The sessions of its window both the bar and the book stated.
    pub compared: Vec<Comparison>,
}

/// What a build read of the `daily_values` book.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct SideValues {
    /// Every partition held, `market=US/period=<YYYY>`, with the generation
    /// read.
    pub partitions: Vec<(String, u64)>,
    /// Sessions whose bar took its official value from the book.
    pub sessions: usize,
    /// Candidates with at least one.
    pub candidates: usize,
    /// The sessions both a bar and the book stated, compared.
    pub disagreements: Disagreements,
}

/// What a build did.
#[derive(Clone, Debug)]
pub struct Built {
    pub outcome: Outcome,
    pub file: PathBuf,
    /// The evidence the file names.
    pub evidence: PathBuf,
    pub as_of_requested: NaiveDate,
    pub as_of: NaiveDate,
    pub valid_from: NaiveDate,
    /// The window's first and last session.
    pub window: (NaiveDate, NaiveDate),
    pub candidates: usize,
    pub members: usize,
    /// Every verdict code, zero included.
    pub counts: BTreeMap<&'static str, usize>,
    pub not_ready: NotReadyCauses,
    /// The window's sessions, each with how many candidates have a bar of it.
    pub sessions: Vec<(NaiveDate, usize)>,
    /// Rows of the read range not knowable at `known_at` — a generation
    /// committed after it (another job writing while the build read): they
    /// read as not received.
    pub deferred: usize,
    /// Rows of the read range the daily conversion refused
    /// (`lake_daily.rs`, "A refused row"): each instrument's history is read
    /// only after its refused session, so a window that reaches it reads the
    /// session as not received (`NOT_READY`, never a window without it).
    pub refused: Vec<RefusedRow>,
    /// What the `daily_values` book gave the windows.
    pub side_values: SideValues,
}

const VERDICTS: [UsVerdict; 6] = [
    UsVerdict::Member,
    UsVerdict::UnsupportedExchange,
    UsVerdict::NotCommon,
    UsVerdict::BelowCap,
    UsVerdict::BelowAdv,
    UsVerdict::NotReady,
];

/// Builds the version a [`BuildRequest`] names (module doc).
pub fn build(request: &BuildRequest) -> Result<Built, String> {
    let known_at = rfc3339(request.known_at_ns);
    let master = load_master(&request.master)?;
    if master.fetched_at_ns > request.known_at_ns {
        return Err(format!(
            "the listing master was fetched at {}, after known-at {known_at}: a listing from \
             the version's future",
            master.fetched_at_utc
        ));
    }
    let rule = UsRuleCalendar::nyse(CALENDAR_REVISION)
        .map_err(|error| format!("the NYSE rule calendar: {error}"))?;
    let calendar: Arc<dyn MarketCalendar + Send + Sync> = Arc::new(rule);
    let latest = completed_session(calendar.as_ref(), request.known_at_ns)
        .ok_or_else(|| format!("the calendar cannot place the session completed at {known_at}"))?;
    let requested = match request.as_of {
        Some(day) if day > latest => {
            return Err(format!(
                "as-of {day} is not completed at {known_at} (the latest completed session is \
                 {latest})"
            ));
        }
        Some(day) if calendar.is_open_day(day) != Some(true) => {
            return Err(format!("as-of {day} is not a session"));
        }
        Some(day) => day,
        None => latest,
    };
    // The read: the window ending at the requested as-of, with the sessions a
    // default as-of may step back over before it — through the last session
    // whose month the lake has opened (a month the ingest has not reached yet
    // is not collected, not missing).
    let reach = session_window(
        calendar.as_ref(),
        requested,
        US_ADV_SESSIONS + STEP_BACK_SESSIONS,
    )
    .ok_or_else(|| format!("the calendar cannot place the sessions before {requested}"))?;
    let mut to = requested;
    if request.as_of.is_none() {
        let mut opened = BTreeMap::new();
        let mut held = None;
        for day in reach.iter().rev().take(STEP_BACK_SESSIONS + 1) {
            let month = (day.year(), day.month());
            let committed = match opened.get(&month) {
                Some(committed) => *committed,
                None => {
                    let committed = month_committed(&request.lake_root, MarketId::Us, *day)
                        .map_err(|error| format!("the US daily lake: {error}"))?;
                    opened.insert(month, committed);
                    committed
                }
            };
            if committed {
                held = Some(*day);
                break;
            }
        }
        to = held.ok_or_else(|| {
            format!(
                "the US daily lake has no month of the {} sessions ending {requested}",
                STEP_BACK_SESSIONS + 1
            )
        })?;
    }
    let instruments: BTreeSet<String> = master
        .listings
        .iter()
        .map(|listing| listing.symbol.clone())
        .collect();
    let backfill = LakeDailyBackfill::with_calendar(
        calendar.clone(),
        DailyHistory {
            root: request.lake_root.clone(),
            market: MarketId::Us,
            route: ROUTE.to_owned(),
            provider: ProviderId::new(PROVIDER).map_err(|error| error.to_string())?,
            ingest: IngestClock::GenerationCommit,
            instruments,
            from: reach[0],
            to,
        },
    )
    .map_err(|error| format!("the US daily lake: {error}"))?;
    let mut store = BarStore::from_capabilities(&builtin()).with_calendar(calendar.clone())?;
    let report = backfill
        .backfill(&mut store, request.known_at_ns)
        .map_err(|error| format!("the US daily lake: {error}"))?;
    let rows_on = |day: NaiveDate| {
        master
            .listings
            .iter()
            .filter(|listing| report.coverage.status(&listing.symbol, day) == DayStatus::Traded)
            .count()
    };
    let read: Vec<(NaiveDate, usize)> = reach
        .iter()
        .filter(|day| **day <= to)
        .map(|day| (*day, rows_on(*day)))
        .collect();
    let mut counts_read: Vec<usize> = read.iter().map(|(_, rows)| *rows).collect();
    counts_read.sort_unstable();
    let median = counts_read[counts_read.len() / 2];
    if median == 0 {
        return Err(format!(
            "the US daily lake holds no bar of the {} candidates in {}..={to}",
            master.listings.len(),
            reach[0]
        ));
    }
    let complete = |rows: usize| rows * 2 >= median;
    let rows_of = |day: NaiveDate| {
        read.iter()
            .find(|(held, _)| *held == day)
            .map_or(0, |(_, rows)| *rows)
    };
    let as_of = match request.as_of {
        Some(day) => {
            if !complete(rows_of(day)) {
                return Err(format!(
                    "the lake holds bars of {day} for {} candidates, under half the {median} of \
                     its median session: {day} is not collected (yet)",
                    rows_of(day)
                ));
            }
            day
        }
        None => read
            .iter()
            .rev()
            .take(STEP_BACK_SESSIONS + 1)
            .find(|(_, rows)| complete(*rows))
            .map(|(day, _)| *day)
            .ok_or_else(|| {
                format!(
                    "none of the {} sessions ending {to} is collected: each holds bars for \
                     under half the {median} candidates of the median session",
                    STEP_BACK_SESSIONS + 1
                )
            })?,
    };
    let window = session_window(calendar.as_ref(), as_of, US_ADV_SESSIONS)
        .ok_or_else(|| format!("the calendar cannot place the sessions ending {as_of}"))?;
    let sessions: Vec<(NaiveDate, usize)> =
        window.iter().map(|day| (*day, rows_of(*day))).collect();
    if let Some((day, rows)) = sessions.iter().find(|(_, rows)| !complete(*rows)) {
        return Err(format!(
            "a collection gap on {day}: the lake holds bars of it for {rows} candidates, under \
             half the {median} of the median session"
        ));
    }

    let mut refs = ReferenceBook::from_lake(request.analysis_root.clone());
    refs.refresh(&[MarketId::Us], request.known_at_ns)
        .map_err(|error| format!("the NASDAQ screener rows: {error}"))?;
    let mut values = DailyValueBook::from_lake(Some(request.lake_root.clone()));
    values
        .refresh(&[MarketId::Us])
        .map_err(|error| format!("the daily values: {error}"))?;
    let mut candidates: Vec<Candidate> = master
        .listings
        .iter()
        .map(|listing| {
            let symbol = listing.symbol.as_str();
            let read = window_from_store(
                &store,
                &values,
                symbol,
                MarketId::Us,
                &window,
                request.known_at_ns,
                |day| report.coverage.status(symbol, day) == DayStatus::NoTrade,
            );
            let cap = us_cap(&refs, symbol, as_of, request.known_at_ns);
            let excd = kis_excd(&listing.exchange, symbol);
            // A master listing is a common stock by the master's filter.
            let reading = us_universe(
                &read.sessions,
                cap.map(|(cap, _)| cap),
                UsListing {
                    common_stock: true,
                    kis_excd: excd,
                },
            );
            Candidate {
                listing: listing.clone(),
                kis_excd: excd,
                reading,
                cap_as_of: cap.map(|(_, day)| day),
                side_valued: read.side_valued,
                compared: read.compared,
            }
        })
        .collect();
    // In symbol order whatever the master's: the evidence and the members are
    // the same bytes for the same readings.
    candidates.sort_by(|a, b| a.listing.symbol.cmp(&b.listing.symbol));
    let mut side_values = SideValues {
        partitions: values.read(),
        ..SideValues::default()
    };
    for candidate in &candidates {
        side_values.sessions += candidate.side_valued.len();
        side_values.candidates += usize::from(!candidate.side_valued.is_empty());
        for comparison in &candidate.compared {
            side_values.disagreements.add(comparison);
        }
    }
    if candidates
        .iter()
        .all(|candidate| candidate.reading.market_cap_usd.is_none())
    {
        return Err(format!(
            "the book holds no NASDAQ screener cap of any of the {} candidates as of {as_of} \
             knowable at {known_at} ({})",
            candidates.len(),
            request.analysis_root.display()
        ));
    }
    let mut counts: BTreeMap<&'static str, usize> =
        VERDICTS.iter().map(|verdict| (verdict.code(), 0)).collect();
    let mut not_ready = NotReadyCauses::default();
    for candidate in &candidates {
        let reading = &candidate.reading;
        *counts.entry(reading.verdict.code()).or_default() += 1;
        if reading.verdict == UsVerdict::NotReady {
            if reading.adv_usd.is_none() {
                not_ready.history_short += 1;
                not_ready.session_missing += usize::from(reading.missing_sessions > 0);
                not_ready.session_unofficial += usize::from(reading.unofficial_sessions > 0);
            }
            not_ready.cap_unknown += usize::from(reading.market_cap_usd.is_none());
        }
    }
    let members: Vec<&Candidate> = candidates
        .iter()
        .filter(|candidate| candidate.reading.verdict == UsVerdict::Member)
        .collect();
    if members.is_empty() {
        return Err(format!(
            "the rule admits none of the {} candidates as of {as_of}: {counts:?}",
            candidates.len()
        ));
    }
    let valid_from = next_session(calendar.as_ref(), as_of)
        .ok_or_else(|| format!("the calendar cannot place the session after {as_of}"))?;

    let mut built = Built {
        outcome: Outcome::Written,
        file: request
            .out_dir
            .join(format!("{UNIVERSE_ID}@{valid_from}.json")),
        evidence: PathBuf::new(),
        as_of_requested: requested,
        as_of,
        valid_from,
        window: (window[0], as_of),
        candidates: candidates.len(),
        members: members.len(),
        counts,
        not_ready,
        sessions,
        deferred: report.deferred,
        refused: report.refused.clone(),
        side_values,
    };
    let member_ids: Vec<(&str, &str)> = members
        .iter()
        .map(|member| {
            (
                member.listing.symbol.as_str(),
                member.kis_excd.unwrap_or_default(),
            )
        })
        .collect();
    if let Some(evidence) = existing(&built.file, as_of, &member_ids)? {
        built.outcome = Outcome::Unchanged;
        built.evidence = evidence;
        return Ok(built);
    }

    fs::create_dir_all(&request.out_dir)
        .map_err(|error| format!("{}: {error}", request.out_dir.display()))?;
    let metadata = [
        ("universe_id", UNIVERSE_ID.to_owned()),
        ("rule", US_UNIVERSE_RULE.to_owned()),
        ("valid_from", valid_from.to_string()),
        ("as_of", as_of.to_string()),
        ("known_at", known_at.clone()),
        ("window_first", window[0].to_string()),
        ("listing_master_source_date", master.source_date.clone()),
    ];
    let evidence_bytes = evidence_parquet(&candidates, &metadata)?;
    let sha = hex::encode(Sha256::digest(&evidence_bytes));
    let evidence_name = format!("{UNIVERSE_ID}@{valid_from}.{}.evidence.parquet", &sha[..16]);
    built.evidence = request.out_dir.join(&evidence_name);
    // Named by its content: one already there is these bytes.
    publish_new(&built.evidence, &evidence_bytes)?;

    let document = json!({
        "schema": UNIVERSE_SCHEMA,
        "universe_id": UNIVERSE_ID,
        "version": valid_from.to_string(),
        "market": "US",
        "id_scheme": "raw",
        "valid_from": valid_from,
        "rule": US_UNIVERSE_RULE,
        "construction_rule": CONSTRUCTION_RULE,
        "as_of": as_of,
        "as_of_requested": requested,
        "known_at": known_at,
        "window": {
            "first": window[0], "last": as_of, "sessions": US_ADV_SESSIONS,
            "min_known_sessions": US_ADV_MIN_SESSIONS,
        },
        "floors": {"market_cap_usd": US_MIN_MARKET_CAP_USD, "adv_usd": US_MIN_ADV_USD},
        "calendar": {"rule": "NYSE", "revision": calendar.revision().as_str()},
        "exchange_source": {
            "source": master.source,
            "source_date": master.source_date,
            "filter_revision": master.filter_revision,
            "fetched_at_utc": master.fetched_at_utc,
        },
        "kis_excd_map": KIS_EXCD_MAP.iter().copied().collect::<BTreeMap<&str, &str>>(),
        "verified_venues": VERIFIED_VENUES.iter().copied().collect::<BTreeMap<&str, &str>>(),
        "lake": report.partitions.iter().map(|partition| json!({
            "partition": partition.partition,
            "generation": partition.generation,
            "schema_version": partition.schema_version,
            "committed_at_ns": partition.committed_at_ns,
        })).collect::<Vec<_>>(),
        "sessions": built.sessions.iter().map(|(day, rows)| json!({
            "session": day, "candidates_with_a_bar": rows,
        })).collect::<Vec<_>>(),
        "counts": built.counts,
        "not_ready": built.not_ready,
        "lake_rows_deferred": built.deferred,
        "daily_values": {
            "dataset": "daily_values.v1",
            "precedence": "the bar's own official value; the book's only for a bar of a trade \
                without one",
            "partitions": built.side_values.partitions.iter().map(|(partition, generation)| json!({
                "partition": partition, "generation": generation,
            })).collect::<Vec<_>>(),
            "side_valued_sessions": built.side_values.sessions,
            "side_valued_candidates": built.side_values.candidates,
            "disagreement_threshold": DISAGREEMENT_THRESHOLD,
            "disagreements": built.side_values.disagreements,
        },
        "evidence": {"file": evidence_name, "sha256": sha, "rows": candidates.len()},
        "retention": RETENTION,
        "members": members.iter().map(|member| json!({
            "instrument_id": member.listing.symbol,
            "symbol": member.listing.symbol,
            "kis_excd": member.kis_excd,
            "listing_exchange": member.listing.exchange,
            "name": member.listing.name,
            "adv20_usd": member.reading.adv_usd,
            // The sessions `adv20_usd` is the mean of (`TURNOVER_MEAN_N`).
            "adv_sessions": member.reading.known_sessions(),
            "market_cap_usd": member.reading.market_cap_usd,
        })).collect::<Vec<_>>(),
    });
    let mut bytes = serde_json::to_vec_pretty(&document).map_err(|error| error.to_string())?;
    bytes.push(b'\n');
    if !publish_new(&built.file, &bytes)? {
        // Another build published the version since the check above.
        return match existing(&built.file, as_of, &member_ids)? {
            Some(evidence) => {
                built.outcome = Outcome::Unchanged;
                built.evidence = evidence;
                Ok(built)
            }
            None => Err(format!(
                "{} was published and removed while this build ran",
                built.file.display()
            )),
        };
    }
    Ok(built)
}

/// The version at `file` when it is the one a build would write — the same
/// as-of session and members — with the evidence it names; `None` when there
/// is no file. A version with others is refused: it is never rewritten.
fn existing(
    file: &Path,
    as_of: NaiveDate,
    members: &[(&str, &str)],
) -> Result<Option<PathBuf>, String> {
    let bytes = match fs::read(file) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(format!("{}: {error}", file.display())),
    };
    let held: Value =
        serde_json::from_slice(&bytes).map_err(|error| format!("{}: {error}", file.display()))?;
    let held_members: Vec<(&str, &str)> = held["members"]
        .as_array()
        .map(|members| {
            members
                .iter()
                .map(|member| {
                    (
                        member["instrument_id"].as_str().unwrap_or_default(),
                        member["kis_excd"].as_str().unwrap_or_default(),
                    )
                })
                .collect()
        })
        .unwrap_or_default();
    let held_as_of = held["as_of"].as_str().unwrap_or_default();
    if held_as_of != as_of.to_string() || held_members != members {
        return Err(format!(
            "{} exists with other members (as of {held_as_of}, {} members; this build: as of \
             {as_of}, {} members) — a version is never rewritten; move it aside to build it again",
            file.display(),
            held_members.len(),
            members.len()
        ));
    }
    let evidence = held["evidence"]["file"].as_str().unwrap_or_default();
    Ok(Some(file.with_file_name(evidence)))
}

/// Every candidate's reading as one Parquet file, `metadata` in its footer.
fn evidence_parquet(
    candidates: &[Candidate],
    metadata: &[(&str, String)],
) -> Result<Vec<u8>, String> {
    let schema = Arc::new(Schema::new(vec![
        Field::new("instrument_id", DataType::Utf8, false),
        Field::new("listing_exchange", DataType::Utf8, false),
        Field::new("kis_excd", DataType::Utf8, true),
        Field::new("verdict", DataType::Utf8, false),
        Field::new("adv20_usd", DataType::Float64, true),
        Field::new("market_cap_usd", DataType::Float64, true),
        Field::new("market_cap_as_of", DataType::Date32, true),
        Field::new("traded_sessions", DataType::UInt32, false),
        Field::new("no_trade_sessions", DataType::UInt32, false),
        Field::new("unofficial_sessions", DataType::UInt32, false),
        Field::new("missing_sessions", DataType::UInt32, false),
        Field::new("why", DataType::Utf8, true),
        // The sessions whose official value came from the `daily_values`
        // book, the partitions (`<partition>@<generation>`) and the latest
        // `available_at_ns` of the values read.
        Field::new("side_valued_sessions", DataType::UInt32, false),
        Field::new("daily_values_read", DataType::Utf8, true),
        Field::new("daily_values_available_at_ns", DataType::Int64, true),
    ]));
    let epoch = NaiveDate::from_ymd_opt(1970, 1, 1).ok_or("the epoch")?;
    let count = |value: usize| u32::try_from(value).unwrap_or(u32::MAX);
    let readings = || candidates.iter().map(|candidate| &candidate.reading);
    let columns: Vec<ArrayRef> = vec![
        Arc::new(StringArray::from_iter_values(
            candidates.iter().map(|c| c.listing.symbol.as_str()),
        )),
        Arc::new(StringArray::from_iter_values(
            candidates.iter().map(|c| c.listing.exchange.as_str()),
        )),
        Arc::new(StringArray::from(
            candidates.iter().map(|c| c.kis_excd).collect::<Vec<_>>(),
        )),
        Arc::new(StringArray::from_iter_values(
            readings().map(|reading| reading.verdict.code()),
        )),
        Arc::new(Float64Array::from(
            readings()
                .map(|reading| reading.adv_usd)
                .collect::<Vec<_>>(),
        )),
        Arc::new(Float64Array::from(
            readings()
                .map(|reading| reading.market_cap_usd)
                .collect::<Vec<_>>(),
        )),
        Arc::new(Date32Array::from(
            candidates
                .iter()
                .map(|c| {
                    c.cap_as_of
                        .and_then(|day| i32::try_from((day - epoch).num_days()).ok())
                })
                .collect::<Vec<_>>(),
        )),
        Arc::new(UInt32Array::from_iter_values(
            readings().map(|reading| count(reading.traded_sessions)),
        )),
        Arc::new(UInt32Array::from_iter_values(
            readings().map(|reading| count(reading.no_trade_sessions)),
        )),
        Arc::new(UInt32Array::from_iter_values(
            readings().map(|reading| count(reading.unofficial_sessions)),
        )),
        Arc::new(UInt32Array::from_iter_values(
            readings().map(|reading| count(reading.missing_sessions)),
        )),
        Arc::new(StringArray::from(
            readings()
                .map(|reading| reading.why.as_deref())
                .collect::<Vec<_>>(),
        )),
        Arc::new(UInt32Array::from_iter_values(
            candidates.iter().map(|c| count(c.side_valued.len())),
        )),
        Arc::new(StringArray::from(
            candidates
                .iter()
                .map(|c| {
                    let read: BTreeSet<String> = c
                        .side_valued
                        .iter()
                        .map(|(session, value)| {
                            format!(
                                "{}@{}",
                                canonical_partition_segment(
                                    MarketId::Us.code(),
                                    &format!("{:04}", session.year())
                                ),
                                value.generation
                            )
                        })
                        .collect();
                    (!read.is_empty()).then(|| read.into_iter().collect::<Vec<_>>().join(";"))
                })
                .collect::<Vec<_>>(),
        )),
        Arc::new(Int64Array::from(
            candidates
                .iter()
                .map(|c| {
                    c.side_valued
                        .iter()
                        .map(|(_, value)| value.available_at_ns)
                        .max()
                })
                .collect::<Vec<_>>(),
        )),
    ];
    let batch = RecordBatch::try_new(schema.clone(), columns).map_err(|error| error.to_string())?;
    let properties = WriterProperties::builder()
        .set_compression(Compression::ZSTD(ZstdLevel::default()))
        .set_key_value_metadata(Some(
            metadata
                .iter()
                .map(|(key, value)| KeyValue::new((*key).to_owned(), value.clone()))
                .collect(),
        ))
        .build();
    let mut writer = ArrowWriter::try_new(Vec::new(), schema, Some(properties))
        .map_err(|error| error.to_string())?;
    writer.write(&batch).map_err(|error| error.to_string())?;
    writer.into_inner().map_err(|error| error.to_string())
}

/// Writes `bytes` to `path` under a temporary name and links it into place:
/// `Ok(false)`, and nothing replaced, when `path` exists — a hard link is
/// never made over a file.
fn publish_new(path: &Path, bytes: &[u8]) -> Result<bool, String> {
    let fail = |error: std::io::Error| format!("{}: {error}", path.display());
    let name = path
        .file_name()
        .ok_or_else(|| format!("{} names no file", path.display()))?
        .to_string_lossy()
        .into_owned();
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_nanos());
    let temporary = path.with_file_name(format!(".{name}.{}.{nonce}.tmp", std::process::id()));
    let written = fs::File::create_new(&temporary).and_then(|mut file| {
        file.write_all(bytes)?;
        file.sync_all()
    });
    if let Err(error) = written {
        let _ = fs::remove_file(&temporary);
        return Err(fail(error));
    }
    let linked = fs::hard_link(&temporary, path);
    let removed = fs::remove_file(&temporary);
    match linked {
        Ok(()) => removed.map(|()| true).map_err(fail),
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => Ok(false),
        Err(error) => Err(fail(error)),
    }
}

/// The session after `day`.
fn next_session(calendar: &dyn MarketCalendar, day: NaiveDate) -> Option<NaiveDate> {
    let mut next = day;
    for _ in 0..10 {
        next = next.succ_opt()?;
        if calendar.is_open_day(next)? {
            return Some(next);
        }
    }
    None
}

/// The session a deployment made at `now_ns` trades next on `calendar`: the
/// market-local day's while its regular session has not closed, else the
/// next one — the day a deploy reads a versions folder on (`deploy.rs`) and
/// `us-universe latest --next-session` names.
pub fn session_traded_next(
    calendar: &dyn MarketCalendar,
    now_ns: i64,
) -> Result<NaiveDate, String> {
    let market = calendar.market();
    let mut day = local_datetime(now_ns, market_tz(market)).date_naive();
    for _ in 0..14 {
        let interval = session_interval(Timeframe::D1, calendar, day)
            .map_err(|error| format!("the {market} calendar on {day}: {error}"))?;
        if interval.is_some_and(|interval| interval.end_ns > now_ns) {
            return Ok(day);
        }
        day = day
            .succ_opt()
            .ok_or("the calendar runs past the last date")?;
    }
    Err(format!(
        "the {market} calendar has no session in the 14 days from {}",
        local_datetime(now_ns, market_tz(market)).date_naive()
    ))
}

fn rfc3339(unix_ns: i64) -> String {
    DateTime::from_timestamp_nanos(unix_ns).to_rfc3339_opts(SecondsFormat::Secs, true)
}

/// The version in `dir` valid on `date`: of the `<universe id>@<valid_from>.json`
/// files, the one with the latest `valid_from` on or before `date`, its own
/// `universe_id` and `valid_from` checked to say so; `None` when no version is
/// valid on `date` yet. A directory holding two universe ids' versions is
/// refused — which one was meant is not guessed.
pub fn latest_valid(dir: &Path, date: NaiveDate) -> Result<Option<PathBuf>, String> {
    let entries = fs::read_dir(dir).map_err(|error| format!("{}: {error}", dir.display()))?;
    let mut ids = BTreeSet::new();
    let mut best: Option<(NaiveDate, String, PathBuf)> = None;
    for entry in entries {
        let entry = entry.map_err(|error| format!("{}: {error}", dir.display()))?;
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        let Some((id, day)) = name
            .strip_suffix(".json")
            .and_then(|stem| stem.rsplit_once('@'))
        else {
            continue;
        };
        let Ok(valid_from) = NaiveDate::parse_from_str(day, "%Y-%m-%d") else {
            continue;
        };
        ids.insert(id.to_owned());
        if valid_from <= date && best.as_ref().is_none_or(|(held, _, _)| valid_from > *held) {
            best = Some((valid_from, id.to_owned(), entry.path()));
        }
    }
    if ids.len() > 1 {
        return Err(format!(
            "{} holds the versions of {} universes ({}): name the file",
            dir.display(),
            ids.len(),
            ids.into_iter().collect::<Vec<_>>().join(", ")
        ));
    }
    let Some((valid_from, id, path)) = best else {
        return Ok(None);
    };
    let held: Value = serde_json::from_slice(
        &fs::read(&path).map_err(|error| format!("{}: {error}", path.display()))?,
    )
    .map_err(|error| format!("{}: {error}", path.display()))?;
    if held["schema"] != UNIVERSE_SCHEMA
        || held["universe_id"] != id.as_str()
        || held["valid_from"] != valid_from.to_string().as_str()
    {
        return Err(format!(
            "{}: its name says {id} valid from {valid_from}, the file says {} valid from {} \
             ({}) — a renamed version is not read",
            path.display(),
            held["universe_id"],
            held["valid_from"],
            held["schema"]
        ));
    }
    Ok(Some(path))
}
