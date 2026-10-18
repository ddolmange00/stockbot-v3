//! `symbols us-daily` — the US symbol master's day-to-day changes after the
//! bootstrap (`plan/DAT.md` DAT-30 P4).
//!
//! Baseline: the ledger's **open** US listing windows. Today: the archived
//! universe documents of one US/Eastern day (`archive_us_identity`, the same
//! filtered `us_universe_master` + `us_etp_master` the bootstrap read — so the
//! rule is the bootstrap's), with SEC `company_tickers.json` for CIK pairing,
//! optionally a stored Massive delisted list for dates (no longer fetched:
//! Massive collection stopped 2026-10-18, lead), and optionally an evidence
//! file of filing-sourced changes (an 8-K) that wins over every inference.
//!
//! For each open window of ticker `T` on venue `V`:
//!
//! * evidence names it → as the filing says (`DELISTED`, `RENAMED` to a new
//!   ticker/venue, `VENUE_MOVED`), dated by the filing; a disagreeing source
//!   (Massive's `delisted_utc`) is recorded beside it, never used;
//! * `T` listed today on another venue → the old window closes and a new one
//!   opens on the new venue (`VENUE_REMOVED` / `VENUE_ADDED`);
//! * `T` gone from the roster but still in the exchange directories
//!   (`nasdaqlisted`/`otherlisted` of the same day — the day folder's own
//!   files in archives written before 2026-10-18, else the one kept copy
//!   `<archive>/nasdaqtrader/` when its manifest's `date_et` is that day and
//!   its bytes are the ones the day's manifest recorded; nasdaqtrader's terms
//!   allow one unaltered copy, so once the next day's archive replaces it the
//!   day has no directory and is refused, never guessed) → **kept open**: the roster
//!   is a filtered universe (its filter revision moves — 10-06's
//!   `common_stock_name_markers.v4` left out 930 names the bootstrap held), so
//!   leaving it is not leaving the exchange. Listed as `still_listed`; a Massive
//!   `delisted_utc` for it is recorded as a disagreement, never used.
//! * `T` gone from the roster **and** the directory with no positive evidence
//!   (no filing, no Massive `delisted_utc`, no CIK pairing) → closed only when
//!   it was absent on the previous archived day too (two consecutive archived
//!   days, dated at the first): that day's directory lacked it (old archives
//!   that still hold the files), or that day's report
//!   (`<daily-dir>/<previous date>.json`) lists it in `pending_absence` — no
//!   such directory or report (a one-shot run without `--daily-dir`) is no
//!   evidence, and the absence stays pending. One day's absence is
//!   `pending_absence`, never a close (lead 2026-10-08: a one-day directory
//!   glitch must not close a live listing).
//! * `T` gone today → closed at Massive's `delisted_utc` when it has one, else
//!   at the first archived day it is absent (marked approx unless the previous
//!   archived day is the previous weekday). Positive evidence in place of
//!   Massive's list (stopped 2026-10-18 — T4.12): a withdrawal filing of `T`'s
//!   CIK (`25`, `25-NSE`, `15-12B`, `15-12G` in the analysis lake's
//!   `sec_filings`, accepted by the day's judging instant = the archive's newest
//!   receipt, filed within [`WITHDRAWAL_LOOKBACK_DAYS`]; `--analysis-lake`,
//!   basis `FILING`, `sec:<form>:<accession>`), else the KIS overseas master's
//!   read of the day not listing `T` (`--kis-dictionary`, basis `KIS_ABSENT`)
//!   — each closes on the first absent day without the second day's wait; a
//!   filing for a `T` the directory still lists is a disagreement, kept open.
//!   If its CIK names exactly one new
//!   ticker today (SEC `company_tickers`), that ticker continues the **same
//!   id** from the same instant (`RENAMED`); several → `UNRESOLVED`, listed.
//!
//! A ticker listed today that the ledger does not hold open and nothing
//! paired gets a new id (`LISTED`, with its class), from today.
//!
//! Closing a window restates its record key with `valid_to` and the next
//! revision — committed rows stay, nothing is superseded. Edges are 00:00
//! America/New_York; clocks occurred = available = the edge, ingested = the
//! archive's newest receipt, floored after the ledger's newest row.
//!
//! # Standing run (DAT-30 ④, owner 2026-10-08)
//!
//! [`run_standing`] resumes after the last archived day the ledger took in
//! (a manifest's `us_identity_archive@<date>`, or a daily report `APPLIED` /
//! `NO_CHANGE`) and judges each later archived day in order, one generation
//! per day. A day commits only when every [`gates`] check passes under the
//! owner's standing approval (`retention::read_standing_approval`); otherwise
//! nothing is written, the day's report says `GATE_HOLD` with the failed gate,
//! and the run stops there — a held day is resolved by a one-shot
//! `--apply --approval-file` for that day, never skipped. Every judged day
//! writes `<daily-dir>/<ET date>.json` (this report), which the desk reads.
//!
//! With the one kept nasdaqtrader copy a day written since 2026-10-18 has its
//! directory only until the next day's archive replaces the copy; a day not
//! judged by then can never be judged. That is the one cause the standing run
//! skips a day for (lead 2026-10-18): its report says
//! [`SKIPPED_UNJUDGEABLE`] with cause [`DIRECTORY_COPY_REPLACED`] and the kept
//! copy's date, the cursor moves past it, the run goes on, and every later
//! report names it in `skipped_days` until a later day is judged. A skipped day
//! is not "the previous archived day": the next day reads the last *judged*
//! day — its directory count for gate ④, its report's `pending_absence` for
//! the two-day absence, its SEC tickers for pairing — so an absence across a
//! skip is counted on judged days only (and marked approx). Everything else
//! still stops the run as before: a gate hold (a day held at a gate before its
//! copy moved on stays held, its report kept), an old-layout folder missing a
//! directory file, a kept copy not of a later day (or none), an unreadable
//! archive or report, a sha256 mismatch, a missing roster or SEC file.
//!
//! # A held day's copy is protected (lead 2026-10-18, decision (b))
//!
//! A day held at a gate must stay judgeable until it is resolved, so the
//! standing run writes the hold marker `<archive>/`[`HOLD_MARKER`]
//! ([`HOLD_SCHEMA`]: the held date, its failed gates, the report and the
//! one-shot command that resolves it) **before** the day's `GATE_HOLD`
//! report, and `archive_us_identity` does not replace the kept copy while the
//! marker is there: each new day's folder is still written, its directory
//! entries `kept: "HELD"` ([`KEPT_HELD`], with the held day). Those days have
//! no directory and never will: the standing run reports them
//! [`SKIPPED_UNJUDGEABLE`] with cause [`DIRECTORY_COPY_HELD`] (the held day
//! and its gate) right after the hold, and stops at the held day, which it
//! judges again each run from its intact copy. The marker goes when the held
//! day is taken in — a later standing run that passes it, or a one-shot
//! `--apply` for it ([`run`]) — and the archive then replaces the copy
//! again. A missing marker means no hold (the only reading under which the
//! archive ever resumes); an unreadable one keeps the copy on the archive's
//! side (one more skipped day costs less than a held day lost for good) and
//! is removed by the next standing run that ends without a hold. The
//! owner-request ledger raises `SYMBOL_MASTER_GATE_HOLD` from the same marker.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;
use std::path::{Path, PathBuf};

use chrono::{Datelike, NaiveDate, TimeZone, Weekday};
use serde::Serialize;
use sha2::{Digest, Sha256};
use stock_data::calendar::market_tz;
use stock_domain::market::MarketId;
use stock_symbol::arrow_io::{self, CommitLedger};
use stock_symbol::class::InstrumentClass;
use stock_symbol::event::{Alias, EventKind, ListingEvent, NewListingEvent};
use stock_symbol::id::CanonicalId;
use stock_symbol::master::SymbolMaster;
use stock_symbol::venue::{IssuerScheme, Venue};

use crate::error::MigrateError;
use crate::retention::{ApprovalToken, StandingApproval};

/// Contract name of the report (also each `<daily-dir>/<date>.json`). v3 (2026-10-18): `result`
/// adds [`SKIPPED_UNJUDGEABLE`], with `cause`, `cause_detail` and `skipped_days`; v2 files stay as
/// they were written.
pub const REPORT_SCHEMA: &str = "symbols_us_daily_report.v3";
/// File the report is written to (`--out`).
pub const REPORT_FILE: &str = "symbols_us_daily_report.v3.json";
/// `result` of a day the standing run could not judge and passed over — only for
/// [`DIRECTORY_COPY_REPLACED`] or [`DIRECTORY_COPY_HELD`].
pub const SKIPPED_UNJUDGEABLE: &str = "SKIPPED_UNJUDGEABLE";
/// Why a day was skipped: its exchange directory lived only in the one kept nasdaqtrader copy, and
/// a later day's archive replaced that copy (its date is in `cause_detail`).
pub const DIRECTORY_COPY_REPLACED: &str = "DIRECTORY_COPY_REPLACED";
/// Why a day was skipped: the archive did not keep its exchange directory because a held day's
/// copy was protected (the held day and its gate are in `cause_detail`; module doc).
pub const DIRECTORY_COPY_HELD: &str = "DIRECTORY_COPY_HELD";
/// `<archive>/<HOLD_MARKER>`: the standing run's hold marker, read by `archive_us_identity` and the
/// owner-request ledger.
pub const HOLD_MARKER: &str = "nasdaqtrader.hold.json";
/// Contract name of the hold marker: `schema`, `date_et`, `failed_gates`, `written_at_utc`,
/// `report`, `resolve`.
pub const HOLD_SCHEMA: &str = "nasdaqtrader_hold.v1";
/// `kept` of a day manifest's directory entry whose files the archive did not keep (a held day's
/// copy was protected); `held_day` / `held_gates` name the hold, `hold_error` an unreadable marker.
pub const KEPT_HELD: &str = "HELD";
/// The standing approval's scope.
pub const STANDING_SCOPE: &str = "symbols-us-daily";
/// What gate ③ counts as a close.
pub const CLOSES_DEFINITION: &str = "every listing window the day closes: DELISTED, the old window of a RENAMED, the old venue of a VENUE_MOVED";
/// Gate ④: the day's directory symbol count may differ from the previous archived day's by at
/// most this share.
pub const DIRECTORY_DRIFT: f64 = 0.05;
/// `<archive>/<LATEST_DIR>/`: the one kept copy of the nasdaqtrader directory files
/// (`archive_us_identity`; their terms allow one unaltered copy), of the day its manifest names.
pub const LATEST_DIR: &str = "nasdaqtrader";
/// Contract name of the kept copy's manifest.
pub const LATEST_SCHEMA: &str = "nasdaqtrader_latest.v1";
/// The directory files (each `<name>.gz`).
const DIRECTORY_FILES: [&str; 2] = ["nasdaqlisted.txt", "otherlisted.txt"];
/// Provider of the listing windows.
pub const PROVIDER: &str = "kis";
/// Ledger partition (ingest year).
pub const PERIOD: &str = "2026";
const MINT_REASON: &str = "us daily: a security listed after the bootstrap";

/// One filing-sourced change.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Evidence {
    /// `DELISTED` | `RENAMED` | `VENUE_MOVED`.
    pub kind: String,
    /// The ticker the ledger holds open.
    pub ticker: String,
    /// The new ticker (`RENAMED`).
    pub new_ticker: Option<String>,
    /// The new venue code (`RENAMED`, `VENUE_MOVED`), e.g. `NYS`.
    pub venue: Option<Venue>,
    /// Effective date (the first day of the new state).
    pub date: NaiveDate,
    /// Filing id (8-K accession) — the event's `source_revision`.
    pub accession: String,
}

/// One day's inputs.
#[derive(Clone, Debug, Default)]
pub struct Day {
    /// The US/Eastern date judged.
    pub date: NaiveDate,
    /// The previous judged archived date (for exactness, the two-day absence and gate ④), if any —
    /// a day the standing run skipped ([`SKIPPED_UNJUDGEABLE`]) is passed over.
    pub previous: Option<NaiveDate>,
    /// Today's listings: ticker → (venue, class).
    pub listed: BTreeMap<String, (Venue, InstrumentClass)>,
    /// Today's SEC ticker → CIK (10 digits).
    pub cik_today: BTreeMap<String, String>,
    /// The previous day's SEC ticker → CIK.
    pub cik_before: BTreeMap<String, String>,
    /// Massive delisted list: ticker → first day not traded (old archive days; Massive is stopped).
    pub delisted: BTreeMap<String, NaiveDate>,
    /// SEC listing-withdrawal filings by CIK (10 digits), each accepted by the day's judging
    /// instant ([`sec_withdrawals`], T4.12 — the allowed source in place of Massive's list).
    pub sec_withdrawn: BTreeMap<String, Withdrawal>,
    /// The KIS overseas master's tickers ([`directory_key`] spelling) as of the day; `None` = not
    /// known for the day ([`kis_listed`]).
    pub kis_listed: Option<BTreeSet<String>>,
    /// What [`Day::sec_withdrawn`] and [`Day::kis_listed`] were read from, or why not (the
    /// report's `withdrawal_sources`).
    pub withdrawal_sources: Vec<String>,
    /// Filing-sourced changes.
    pub evidence: Vec<Evidence>,
    /// The day's exchange directory symbols ([`directory_key`] spelling); empty = not known
    /// (then a roster absence alone closes — only fixtures; [`load_day`] requires it).
    pub directory: BTreeSet<String>,
    /// The day's directory symbol lines, both files (the archive manifests' `symbols`; gate ④).
    pub directory_symbols: Option<u64>,
    /// The previous archived day's directory symbols (empty = no such day, or its folder no longer
    /// holds the files — they went with the one kept copy).
    pub previous_directory: BTreeSet<String>,
    /// The previous archived day's directory symbol lines: from its files, else from its manifest's
    /// `symbols` (`None` = neither).
    pub previous_directory_symbols: Option<u64>,
    /// The previous archived day's report's `pending_absence` (`"{ticker} {instrument}"`, each absent
    /// from that day's roster and directory); empty = no such report.
    pub previous_pending: BTreeSet<String>,
    /// Sources the archive day's manifest lists as missing.
    pub missing: Vec<String>,
    /// Every event's `ingested_at_ns`.
    pub ingested_at_ns: i64,
    /// `us_identity_archive@<date>` (+ sources).
    pub source_revision: String,
}

/// The report.
#[derive(Clone, Debug, Default, Serialize)]
pub struct Report {
    /// [`REPORT_SCHEMA`].
    pub schema_version: &'static str,
    /// The day judged.
    pub date: String,
    /// False only with `--apply`.
    pub dry_run: bool,
    /// Every change, one line each (`kind id ticker → … @date source`).
    pub changes: Vec<String>,
    /// Sources that disagreed with the one used.
    pub disagreements: Vec<String>,
    /// Pairings refused (several candidates).
    pub unresolved: Vec<String>,
    /// Open windows out of the roster but still in the exchange directories (kept open).
    pub still_listed: Vec<String>,
    /// Gone from roster and directory today with no positive evidence, not yet absent on the
    /// previous archived day — not closed.
    pub pending_absence: Vec<String>,
    /// Counts.
    pub counts: BTreeMap<String, u64>,
    /// sha256 over the new events' wire rows.
    pub events_sha256: String,
    /// Committed generation, on `--apply`.
    pub generation: Option<u64>,
    /// `DRY_RUN` | `APPLIED` | `NO_CHANGE` (gates passed, nothing to write) | `GATE_HOLD` |
    /// [`SKIPPED_UNJUDGEABLE`] (not judged, passed over — see `cause`).
    pub result: &'static str,
    /// Every change, structured (the desk's list; gate ① reads `basis`).
    pub items: Vec<Item>,
    /// The standing run's gates, in order (empty for a one-shot run).
    pub gates: Vec<Gate>,
    /// The generation the day was judged against.
    pub generation_before: Option<u64>,
    /// `still_listed` minus the previous archived day's report's, when there is one.
    pub still_listed_delta: Option<i64>,
    /// The approval the write ran under (one line).
    pub approval: Option<String>,
    /// The Massive delisted list read for the day, or why none.
    pub inactive_source: Option<String>,
    /// The allowed delisting evidence read for the day (SEC withdrawal filings, the KIS master), or
    /// why none — one line each.
    pub withdrawal_sources: Vec<String>,
    /// [`CLOSES_DEFINITION`].
    pub closes_definition: &'static str,
    /// Why the day was not judged — only with [`SKIPPED_UNJUDGEABLE`]: [`DIRECTORY_COPY_REPLACED`] |
    /// [`DIRECTORY_COPY_HELD`].
    pub cause: Option<&'static str>,
    /// The cause in words, with `cause` (which day's kept copy replaced the day's directory).
    pub cause_detail: Option<String>,
    /// The days skipped since the last judged day before this one, oldest first — a skipped day is
    /// named in every later report until a later day is judged.
    pub skipped_days: Vec<SkippedDay>,
}

/// What one change rests on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Basis {
    /// A filing: one in the evidence file (8-K accession), or a listing-withdrawal filing of the
    /// ticker's CIK ([`Day::sec_withdrawn`], `sec:<form>:<accession>`).
    Filing,
    /// Massive's `delisted_utc` for the ticker.
    Massive,
    /// The KIS overseas master no longer lists the ticker (T4.12).
    KisAbsent,
    /// The CIK named exactly one new ticker (SEC `company_tickers`).
    CikPair,
    /// Gone from the exchange directory on two consecutive archived days.
    Absent2d,
    /// The exchange directory lists the ticker on another venue.
    Directory,
    /// In the day's roster and directory (a new listing).
    Roster,
    /// None of the above (only when the day has no directory — fixtures).
    Unbacked,
}

/// One change, structured.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Item {
    /// `DELISTED` | `RENAMED` | `VENUE_MOVED` | `LISTED`.
    pub kind: &'static str,
    /// The ticker before the change (the new ticker for `LISTED`).
    pub ticker: String,
    /// The instrument id.
    pub instrument: String,
    /// The venue before the change.
    pub venue: String,
    /// The ticker after (`RENAMED`).
    pub new_ticker: Option<String>,
    /// The venue after (`RENAMED`, `VENUE_MOVED`).
    pub new_venue: Option<String>,
    /// First day of the new state (US/Eastern).
    pub effective: String,
    /// What it rests on.
    pub basis: Basis,
    /// The evidence in words: an accession, `massive:<date>`, `absent:<d1>+<d2>`, `cik:<cik>;…`.
    pub evidence: String,
    /// Whether it closes a listing window (gate ③).
    pub closes_window: bool,
}

/// One gate of the standing run.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Gate {
    /// ① … ⑥.
    pub id: u8,
    /// Short name.
    pub name: &'static str,
    /// Passed.
    pub ok: bool,
    /// What was checked and found.
    pub detail: String,
}

/// A day the standing run passed over ([`SKIPPED_UNJUDGEABLE`]), as later reports name it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct SkippedDay {
    /// The US/Eastern date.
    pub date: String,
    /// Its report's `cause`.
    pub cause: String,
    /// Its report's `cause_detail`.
    pub detail: String,
}

/// The standing approval's caps (or a dry run's).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Caps {
    /// Most ledger events a day may write.
    pub max_events: u64,
    /// Most windows a day may close.
    pub max_closes: u64,
}

fn et_day(ns: i64) -> String {
    chrono::DateTime::from_timestamp_nanos(ns)
        .with_timezone(&market_tz(MarketId::Us))
        .date_naive()
        .to_string()
}

/// A symbol as both the ledger and the directories can be compared: the class/series
/// separators (`.` `/` `-` `$`) folded to `.`, upper case.
pub fn directory_key(symbol: &str) -> String {
    symbol
        .trim()
        .to_ascii_uppercase()
        .chars()
        .map(|c| if matches!(c, '/' | '-' | '$') { '.' } else { c })
        .collect()
}

fn et_midnight(date: NaiveDate) -> Result<i64, MigrateError> {
    let local = date
        .and_hms_opt(0, 0, 0)
        .ok_or_else(|| MigrateError::invalid("date", date.to_string()))?;
    market_tz(MarketId::Us)
        .from_local_datetime(&local)
        .earliest()
        .and_then(|t| t.timestamp_nanos_opt())
        .ok_or_else(|| MigrateError::invalid("date", format!("{date}: no ET midnight")))
}

/// The weekday before `date`.
fn previous_weekday(date: NaiveDate) -> NaiveDate {
    let mut d = date.pred_opt().unwrap_or(date);
    while matches!(d.weekday(), Weekday::Sat | Weekday::Sun) {
        d = d.pred_opt().unwrap_or(d);
    }
    d
}

struct Writer<'a> {
    day: &'a Day,
    events: Vec<ListingEvent>,
}

impl Writer<'_> {
    #[allow(clippy::too_many_arguments)]
    fn push(
        &mut self,
        event_id: String,
        revision: u32,
        kind: EventKind,
        instrument: &CanonicalId,
        alias: Alias,
        from: i64,
        to: Option<i64>,
        source_id: &str,
        source_revision: String,
        at: i64,
    ) -> Result<(), MigrateError> {
        let event = ListingEvent::new(NewListingEvent {
            event_id,
            revision,
            kind,
            instrument: instrument.clone(),
            provider_id: PROVIDER.to_string(),
            alias,
            valid_from_ns: from,
            valid_to_ns: to,
            source_id: source_id.to_string(),
            source_revision,
            occurred_at_ns: at,
            available_at_ns: at,
            ingested_at_ns: self.day.ingested_at_ns.max(at),
            supersedes: None,
        })
        .map_err(|e| MigrateError::invalid("event", e.to_string()))?;
        self.events.push(event);
        Ok(())
    }
}

/// Derives the day's events against `master`.
pub fn derive(
    day: &Day,
    master: &SymbolMaster,
) -> Result<(Vec<ListingEvent>, Report), MigrateError> {
    let mut report = Report {
        schema_version: REPORT_SCHEMA,
        date: day.date.to_string(),
        dry_run: true,
        result: "DRY_RUN",
        closes_definition: CLOSES_DEFINITION,
        withdrawal_sources: day.withdrawal_sources.clone(),
        ..Report::default()
    };
    let today = et_midnight(day.date)?;
    let exact_day = day.previous == Some(previous_weekday(day.date));
    // Open listing windows at today's start: ticker → (instrument, venue, from, revision, event_id).
    let mut open: BTreeMap<String, (CanonicalId, Venue, i64, u32)> = BTreeMap::new();
    for e in master.events() {
        if e.instrument().market() != MarketId::Us || master.is_superseded(e.event_id()) {
            continue;
        }
        if let Some(venue) = e.alias().venue() {
            let listing_open = e.valid_from_ns() < today && e.valid_to_ns().is_none();
            if listing_open {
                let key = e.alias().value().to_string();
                let entry = (
                    e.instrument().clone(),
                    venue,
                    e.valid_from_ns(),
                    e.revision(),
                );
                match open.get(&key) {
                    Some(old) if old.2 >= entry.2 => {}
                    _ => {
                        open.insert(key, entry);
                    }
                }
            }
        }
    }
    // A restated (closed) key drops out: a later revision with valid_to on the same key.
    for e in master.events() {
        if let (Some(_), Some(_)) = (e.alias().venue(), e.valid_to_ns())
            && let Some(o) = open.get(e.alias().value())
            && o.0 == *e.instrument()
            && o.2 == e.valid_from_ns()
            && e.revision() > o.3
        {
            open.remove(e.alias().value());
        }
    }
    let mut w = Writer {
        day,
        events: Vec::new(),
    };
    let base = &day.source_revision;
    let mut taken: BTreeSet<String> = BTreeSet::new(); // new tickers already given an id
    let evidence: BTreeMap<&str, &Evidence> = day
        .evidence
        .iter()
        .map(|e| (e.ticker.as_str(), e))
        .collect();

    let close = |w: &mut Writer<'_>,
                 ticker: &str,
                 held: &(CanonicalId, Venue, i64, u32),
                 kind: EventKind,
                 at: i64,
                 source_id: &str,
                 rev: String| {
        w.push(
            format!(
                "us-daily:{}:{}:{}:{}:close",
                held.0,
                held.1.code(),
                ticker,
                day.date
            ),
            held.3 + 1,
            kind,
            &held.0,
            Alias::Venue {
                venue: held.1,
                provider_symbol: ticker.to_string(),
            },
            held.2,
            Some(at),
            source_id,
            rev,
            at,
        )
    };

    for (ticker, held) in &open {
        let (instrument, venue, _from, _rev) = held;
        if let Some(ev) = evidence.get(ticker.as_str()) {
            let at = et_midnight(ev.date)?;
            let rev = format!("sec-8k:{}", ev.accession);
            if let Some(m) = day.delisted.get(ticker)
                && *m != ev.date
            {
                report.disagreements.push(format!(
                    "{ticker} {instrument}: filing {} says {}, Massive delisted_utc says {m} — filing used",
                    ev.accession, ev.date
                ));
            }
            match ev.kind.as_str() {
                "DELISTED" => {
                    close(&mut w, ticker, held, EventKind::Delisted, at, "sec-8k", rev)?;
                    report.changes.push(format!(
                        "DELISTED {instrument} {ticker} @{} {}",
                        ev.date, ev.accession
                    ));
                    report.items.push(Item {
                        kind: "DELISTED",
                        ticker: ticker.clone(),
                        instrument: instrument.to_string(),
                        venue: venue.code().to_string(),
                        new_ticker: None,
                        new_venue: None,
                        effective: ev.date.to_string(),
                        basis: Basis::Filing,
                        evidence: ev.accession.clone(),
                        closes_window: true,
                    });
                }
                "RENAMED" | "VENUE_MOVED" => {
                    let new_ticker = ev.new_ticker.clone().unwrap_or_else(|| ticker.clone());
                    let new_venue = ev.venue.unwrap_or(*venue);
                    let kind = if ev.kind == "RENAMED" {
                        EventKind::Renamed
                    } else {
                        EventKind::VenueRemoved
                    };
                    close(&mut w, ticker, held, kind, at, "sec-8k", rev.clone())?;
                    w.push(
                        format!(
                            "us-daily:{instrument}:{}:{new_ticker}:{}:open",
                            new_venue.code(),
                            ev.date
                        ),
                        0,
                        if ev.kind == "RENAMED" {
                            EventKind::Renamed
                        } else {
                            EventKind::VenueAdded
                        },
                        instrument,
                        Alias::Venue {
                            venue: new_venue,
                            provider_symbol: new_ticker.clone(),
                        },
                        at,
                        None,
                        "sec-8k",
                        rev,
                        at,
                    )?;
                    taken.insert(new_ticker.clone());
                    report.changes.push(format!(
                        "{} {instrument} {ticker}@{} → {new_ticker}@{} @{} {}",
                        ev.kind,
                        venue.code(),
                        new_venue.code(),
                        ev.date,
                        ev.accession
                    ));
                    report.items.push(Item {
                        kind: if ev.kind == "RENAMED" {
                            "RENAMED"
                        } else {
                            "VENUE_MOVED"
                        },
                        ticker: ticker.clone(),
                        instrument: instrument.to_string(),
                        venue: venue.code().to_string(),
                        new_ticker: (new_ticker != *ticker).then(|| new_ticker.clone()),
                        new_venue: Some(new_venue.code().to_string()),
                        effective: ev.date.to_string(),
                        basis: Basis::Filing,
                        evidence: ev.accession.clone(),
                        closes_window: true,
                    });
                }
                other => {
                    return Err(MigrateError::invalid(
                        "evidence",
                        format!("{other:?} is not DELISTED/RENAMED/VENUE_MOVED"),
                    ));
                }
            }
            continue;
        }
        match day.listed.get(ticker) {
            Some((v, _)) if v == venue => {}
            Some((v, _)) => {
                let mark = if exact_day { "day" } else { "approx" };
                let rev = format!("{base}#venue={mark}");
                close(
                    &mut w,
                    ticker,
                    held,
                    EventKind::VenueRemoved,
                    today,
                    "us-identity-archive",
                    rev.clone(),
                )?;
                w.push(
                    format!(
                        "us-daily:{instrument}:{}:{ticker}:{}:open",
                        v.code(),
                        day.date
                    ),
                    0,
                    EventKind::VenueAdded,
                    instrument,
                    Alias::Venue {
                        venue: *v,
                        provider_symbol: ticker.clone(),
                    },
                    today,
                    None,
                    "us-identity-archive",
                    rev,
                    today,
                )?;
                report.changes.push(format!(
                    "VENUE {instrument} {ticker} {}→{} @{} ({mark})",
                    venue.code(),
                    v.code(),
                    day.date
                ));
                report.items.push(Item {
                    kind: "VENUE_MOVED",
                    ticker: ticker.clone(),
                    instrument: instrument.to_string(),
                    venue: venue.code().to_string(),
                    new_ticker: None,
                    new_venue: Some(v.code().to_string()),
                    effective: day.date.to_string(),
                    basis: Basis::Directory,
                    evidence: format!("directory:{mark}"),
                    closes_window: true,
                });
            }
            None if !day.directory.is_empty() && day.directory.contains(&directory_key(ticker)) => {
                if let Some(d) = day.delisted.get(ticker) {
                    report.disagreements.push(format!(
                        "{ticker} {instrument}: Massive delisted_utc says {d}, the exchange directory still lists it — kept open"
                    ));
                }
                let cik = day
                    .cik_before
                    .get(ticker)
                    .or_else(|| day.cik_today.get(ticker));
                if let Some(w) = cik.and_then(|c| day.sec_withdrawn.get(c)) {
                    report.disagreements.push(format!(
                        "{ticker} {instrument}: SEC {} {} filed {}, the exchange directory still lists it — kept open",
                        w.form, w.accession, w.filed
                    ));
                }
                report.still_listed.push(format!("{ticker} {instrument}"));
            }
            None => {
                let cik = day
                    .cik_before
                    .get(ticker)
                    .or_else(|| day.cik_today.get(ticker))
                    .cloned()
                    .or_else(|| {
                        master
                            .listings_of(instrument)
                            .into_iter()
                            .find(|l| {
                                l.alias().namespace() == IssuerScheme::SecCik.code()
                                    && l.valid_to_ns().is_none()
                            })
                            .map(|l| l.symbol().to_string())
                    });
                let census = !day.directory.is_empty();
                let absent_before = (!day.previous_directory.is_empty()
                    && !day.previous_directory.contains(&directory_key(ticker)))
                    || day
                        .previous_pending
                        .contains(&format!("{ticker} {instrument}"));
                // The first archived day it was absent: the previous one when that day says so.
                let first_absent = match day.previous {
                    Some(prev) if census && absent_before => et_midnight(prev)?,
                    _ => today,
                };
                // Positive evidence closes on the first absent day: Massive's date (old archive
                // days), else a withdrawal filing of the ticker's CIK accepted by the judging
                // instant, else the KIS master no longer listing it (T4.12).
                let withdrawn = cik.as_ref().and_then(|c| day.sec_withdrawn.get(c));
                let kis_absent = day
                    .kis_listed
                    .as_ref()
                    .is_some_and(|listed| !listed.contains(&directory_key(ticker)));
                let (at, mark) = match (day.delisted.get(ticker), withdrawn) {
                    (Some(d), _) => (et_midnight(*d)?, format!("massive:{d}")),
                    (None, Some(w)) => (first_absent, format!("sec:{}:{}", w.form, w.accession)),
                    (None, None) if kis_absent => {
                        (first_absent, format!("kis-absent:{}", day.date))
                    }
                    (None, None) => (
                        today,
                        if exact_day {
                            "day".to_string()
                        } else {
                            "approx".to_string()
                        },
                    ),
                };
                // No positive evidence: absence alone closes only after two archived directory
                // days, dated at the first of them — the previous day's directory (old archives)
                // or its report's pending_absence says it was absent then too.
                let positive =
                    day.delisted.contains_key(ticker) || withdrawn.is_some() || kis_absent;
                let pending = census && !positive && !absent_before;
                let (at, mark) = match day.previous {
                    Some(prev) if census && !positive && absent_before => {
                        (et_midnight(prev)?, format!("absent:{prev}+{}", day.date))
                    }
                    _ => (at, mark),
                };
                let candidates: Vec<&String> = cik
                    .as_ref()
                    .map(|c| {
                        day.cik_today
                            .iter()
                            .filter(|(t, k)| {
                                *k == c && !open.contains_key(*t) && day.listed.contains_key(*t)
                            })
                            .map(|(t, _)| t)
                            .collect()
                    })
                    .unwrap_or_default();
                match candidates.as_slice() {
                    [new_ticker] if !taken.contains(*new_ticker) => {
                        let (nv, _) = day.listed[*new_ticker];
                        let rev = format!(
                            "{base}#rename=cik:{};date={mark}",
                            cik.as_deref().unwrap_or("?")
                        );
                        close(
                            &mut w,
                            ticker,
                            held,
                            EventKind::Renamed,
                            at,
                            "us-identity-archive",
                            rev.clone(),
                        )?;
                        w.push(
                            format!(
                                "us-daily:{instrument}:{}:{new_ticker}:{}:open",
                                nv.code(),
                                day.date
                            ),
                            0,
                            EventKind::Renamed,
                            instrument,
                            Alias::Venue {
                                venue: nv,
                                provider_symbol: (*new_ticker).clone(),
                            },
                            at,
                            None,
                            "us-identity-archive",
                            rev,
                            at,
                        )?;
                        taken.insert((*new_ticker).clone());
                        report.changes.push(format!(
                            "RENAMED {instrument} {ticker} → {new_ticker}@{} ({mark})",
                            nv.code()
                        ));
                        report.items.push(Item {
                            kind: "RENAMED",
                            ticker: ticker.clone(),
                            instrument: instrument.to_string(),
                            venue: venue.code().to_string(),
                            new_ticker: Some((*new_ticker).clone()),
                            new_venue: Some(nv.code().to_string()),
                            effective: et_day(at),
                            basis: Basis::CikPair,
                            evidence: format!("cik:{};{mark}", cik.as_deref().unwrap_or("?")),
                            closes_window: true,
                        });
                    }
                    _ if pending => {
                        report
                            .pending_absence
                            .push(format!("{ticker} {instrument}"));
                    }
                    [] | [_] => {
                        let rev = format!("{base}#delisted={mark}");
                        close(
                            &mut w,
                            ticker,
                            held,
                            EventKind::Delisted,
                            at,
                            "us-identity-archive",
                            rev,
                        )?;
                        report
                            .changes
                            .push(format!("DELISTED {instrument} {ticker} ({mark})"));
                        report
                            .items
                            .push(delisted_item(ticker, instrument, *venue, at, &mark));
                    }
                    many => {
                        report.unresolved.push(format!(
                            "{ticker} {instrument}: CIK {} names {} new tickers {:?} — not paired, closed as DELISTED",
                            cik.as_deref().unwrap_or("?"),
                            many.len(),
                            many
                        ));
                        let rev = format!("{base}#delisted={mark}");
                        close(
                            &mut w,
                            ticker,
                            held,
                            EventKind::Delisted,
                            at,
                            "us-identity-archive",
                            rev,
                        )?;
                        report
                            .items
                            .push(delisted_item(ticker, instrument, *venue, at, &mark));
                    }
                }
            }
        }
    }

    // New listings.
    let mut minted = master.clone();
    for (ticker, (venue, class)) in &day.listed {
        if open.contains_key(ticker) || taken.contains(ticker) {
            continue;
        }
        let instrument = minted
            .mint(MarketId::Us, MINT_REASON, base)
            .map_err(|e| MigrateError::invalid("mint", e.to_string()))?;
        let mark = if exact_day { "day" } else { "approx" };
        let rev = format!("{base}#listed={mark}");
        w.push(
            format!(
                "us-daily:{instrument}:{}:{ticker}:{}:open",
                venue.code(),
                day.date
            ),
            0,
            EventKind::Listed,
            &instrument,
            Alias::Venue {
                venue: *venue,
                provider_symbol: ticker.clone(),
            },
            today,
            None,
            "us-identity-archive",
            rev.clone(),
            today,
        )?;
        w.push(
            format!("us-daily:{instrument}:CLASS:{}", class.code()),
            0,
            EventKind::Classified,
            &instrument,
            Alias::Class { class: *class },
            today,
            None,
            "us-identity-archive",
            rev,
            today,
        )?;
        report.changes.push(format!(
            "LISTED {instrument} {ticker}@{} ({mark})",
            venue.code()
        ));
        report.items.push(Item {
            kind: "LISTED",
            ticker: ticker.clone(),
            instrument: instrument.to_string(),
            venue: venue.code().to_string(),
            new_ticker: None,
            new_venue: None,
            effective: day.date.to_string(),
            basis: Basis::Roster,
            evidence: format!("roster:{} {mark}", class.code()),
            closes_window: false,
        });
    }

    // The rebuilt ledger must replay.
    let mut all = master.events().to_vec();
    all.extend(w.events.iter().cloned());
    SymbolMaster::replay(all).map_err(|e| MigrateError::invalid("replay", e.to_string()))?;

    for line in &report.changes {
        *report
            .counts
            .entry(line.split_whitespace().next().unwrap_or("?").to_string())
            .or_default() += 1;
    }
    let mut rows: Vec<String> = w
        .events
        .iter()
        .map(|e| serde_json::to_string(&e.to_wire()).unwrap_or_default())
        .collect();
    rows.sort();
    let mut hasher = Sha256::new();
    for row in &rows {
        hasher.update(row.as_bytes());
        hasher.update(b"\n");
    }
    report.events_sha256 = hex::encode(hasher.finalize());
    report.counts.insert("events".into(), w.events.len() as u64);
    report
        .counts
        .insert("still_listed".into(), report.still_listed.len() as u64);
    report.counts.insert(
        "pending_absence".into(),
        report.pending_absence.len() as u64,
    );
    Ok((w.events, report))
}

/// A `DELISTED` item of the inference branch, its basis read from the mark.
fn delisted_item(
    ticker: &str,
    instrument: &CanonicalId,
    venue: Venue,
    at: i64,
    mark: &str,
) -> Item {
    let basis = if mark.starts_with("massive:") {
        Basis::Massive
    } else if mark.starts_with("sec:") {
        Basis::Filing
    } else if mark.starts_with("kis-absent:") {
        Basis::KisAbsent
    } else if mark.starts_with("absent:") {
        Basis::Absent2d
    } else {
        Basis::Unbacked
    };
    Item {
        kind: "DELISTED",
        ticker: ticker.to_string(),
        instrument: instrument.to_string(),
        venue: venue.code().to_string(),
        new_ticker: None,
        new_venue: None,
        effective: et_day(at),
        basis,
        evidence: mark.to_string(),
        closes_window: true,
    }
}

/// Gates ①–⑤ of the standing run over a derived day (⑥ — the generation is the one judged — is
/// the commit's compare-and-swap; [`run_standing`] appends it). `universe` = the runner's US
/// universe symbols ([`directory_key`] spelling) valid on the day, `None` when there is no file.
pub fn gates(
    report: &Report,
    day: &Day,
    caps: &Caps,
    universe: Option<&BTreeSet<String>>,
) -> Vec<Gate> {
    let closing: Vec<&Item> = report.items.iter().filter(|i| i.closes_window).collect();
    let unbacked: Vec<String> = closing
        .iter()
        .filter(|i| i.basis == Basis::Unbacked)
        .map(|i| format!("{} {}", i.ticker, i.instrument))
        .collect();
    let events = report.counts.get("events").copied().unwrap_or(0);
    let closes = closing.len() as u64;
    let mut out = vec![
        Gate {
            id: 1,
            name: "positive evidence per close",
            ok: unbacked.is_empty(),
            detail: if unbacked.is_empty() {
                format!(
                    "{closes} closes, each on a filing, a Massive date, a KIS master absence, a \
                     CIK pairing or two absent days"
                )
            } else {
                format!("no evidence: {}", unbacked.join(", "))
            },
        },
        Gate {
            id: 2,
            name: "no unresolved pairing",
            ok: report.unresolved.is_empty(),
            detail: if report.unresolved.is_empty() {
                "0".to_string()
            } else {
                report.unresolved.join("; ")
            },
        },
        Gate {
            id: 3,
            name: "caps",
            ok: events <= caps.max_events && closes <= caps.max_closes,
            detail: format!(
                "events {events}/{} · closes {closes}/{}",
                caps.max_events, caps.max_closes
            ),
        },
    ];
    // Symbol lines on both sides (the previous day's may only survive as its manifest's count).
    let now = day.directory_symbols.unwrap_or(0);
    let before = day.previous_directory_symbols.unwrap_or(0);
    let drift = if before == 0 {
        f64::INFINITY
    } else {
        (now as f64 - before as f64).abs() / before as f64
    };
    let mut gaps: Vec<String> = day.missing.iter().map(|m| format!("missing {m}")).collect();
    if day.cik_today.is_empty() {
        gaps.push("no SEC company_tickers".to_string());
    }
    if day.directory.is_empty() || now == 0 {
        gaps.push("no exchange directory".to_string());
    }
    if before == 0 {
        gaps.push(
            "no previous archived directory count (neither its files nor its manifest's symbols)"
                .to_string(),
        );
    } else if drift > DIRECTORY_DRIFT {
        gaps.push(format!(
            "directory {now} vs {before} on the previous day ({:.1} % > {:.0} %)",
            drift * 100.0,
            DIRECTORY_DRIFT * 100.0
        ));
    }
    out.push(Gate {
        id: 4,
        name: "archive day complete",
        ok: gaps.is_empty(),
        detail: if gaps.is_empty() {
            format!(
                "directory {now} vs {before} ({:+.2} %)",
                (now as f64 - before as f64) / before as f64 * 100.0
            )
        } else {
            gaps.join("; ")
        },
    });
    let (ok, detail) = match universe {
        None => (
            false,
            "no runner universe file valid on the day".to_string(),
        ),
        Some(members) => {
            // A runner-universe name's close needs positive evidence: a filing (the evidence
            // file's, or a listing-withdrawal filing of its CIK), Massive's date (old archive
            // days), or the KIS master no longer listing it (T4.12); a CIK pairing counts when
            // its date rests on one of them.
            let backed = |i: &&Item| {
                matches!(i.basis, Basis::Filing | Basis::Massive | Basis::KisAbsent)
                    || (i.basis == Basis::CikPair
                        && ["massive:", "sec:", "kis-absent:"]
                            .iter()
                            .any(|mark| i.evidence.contains(mark)))
            };
            let member_closes: Vec<&Item> = closing
                .iter()
                .copied()
                .filter(|i| members.contains(&directory_key(&i.ticker)))
                .collect();
            let weak: Vec<String> = member_closes
                .iter()
                .filter(|i| !backed(*i))
                .map(|i| format!("{} {} ({:?})", i.ticker, i.kind, i.basis))
                .collect();
            if weak.is_empty() {
                let causes: Vec<String> = member_closes
                    .iter()
                    .map(|i| format!("{} {} {}", i.ticker, i.kind, i.evidence))
                    .collect();
                (
                    true,
                    format!(
                        "{} universe members; their closes carry a filing, a Massive date or a KIS \
                         master absence{}",
                        members.len(),
                        if causes.is_empty() {
                            String::new()
                        } else {
                            format!(": {}", causes.join(", "))
                        }
                    ),
                )
            } else {
                (
                    false,
                    format!(
                        "universe names closed without a filing, a SEC withdrawal (Form 25 / 15-12), a \
                         KIS master absence or a Massive date: {} — the standing run reads no evidence \
                         file (resolve the day with a one-shot --evidence <csv> --apply --approval-file); \
                         Massive retired 2026-10-18, no new --lists-dir day",
                        weak.join(", ")
                    ),
                )
            }
        }
    };
    out.push(Gate {
        id: 5,
        name: "runner universe",
        ok,
        detail,
    });
    out
}

// ── allowed delisting evidence (T4.12) ──────────────────────────────────────

/// The SEC forms that end a listing — the allowed source in place of Massive's delisted list
/// (stopped 2026-10-18: unclear terms, a commercial source): the notification of removal from
/// listing an exchange (`25-NSE`) or an issuer (`25`) files, and the certification of termination
/// of registration (`15-12B` for an exchange-registered class, `15-12G`). Amendments are not read.
pub const WITHDRAWAL_FORMS: [&str; 4] = ["25", "25-NSE", "15-12B", "15-12G"];
/// How far back of the judged day a withdrawal filing is read [U]: a Form 25 takes effect ten days
/// after it is filed (Rule 12d2-2(d)(1)) and a 15-12B follows the delisting; sixty days spans both
/// and an archive gap.
pub const WITHDRAWAL_LOOKBACK_DAYS: i64 = 60;
/// How long a KIS master read is the day's [U]: the dictionary job reads it once a day.
pub const KIS_MASTER_MAX_AGE_NS: i64 = 36 * 3_600 * 1_000_000_000;
/// The analysis lake's SEC filings list (`stock_analysis::sec_filings`, `sec_filings.v1`,
/// `market=US/bucket=<NN>`, CIK mod 64).
const SEC_FILINGS_DATASET: &str = "sec_filings";
const SEC_FILINGS_BUCKETS: u32 = 64;

/// One listing-withdrawal filing of a CIK ([`WITHDRAWAL_FORMS`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Withdrawal {
    /// The form, as SEC states it.
    pub form: String,
    /// The accession number.
    pub accession: String,
    /// The filing day.
    pub filed: NaiveDate,
    /// When SEC accepted it (else when this system first listed it), UTC ns.
    pub knowable_ns: i64,
}

/// Each CIK's (10 digits) latest withdrawal filing knowable at `judged_at_ns` — accepted by then
/// (`acceptanceDateTime`; a filing SEC states none for, from its first sighting) and filed on or
/// after `since` — from the analysis lake's `sec_filings` (every bucket). `None` when no bucket is
/// committed (the filings were not read — not "no filing").
///
/// # Errors
///
/// A bucket that does not verify, or a column of another type.
pub fn sec_withdrawals(
    analysis: &Path,
    judged_at_ns: i64,
    since: NaiveDate,
) -> Result<Option<BTreeMap<String, Withdrawal>>, MigrateError> {
    use arrow::array::{Array, Date32Array, Int64Array, StringArray};
    use stock_lake::layout;
    use stock_lake::reader::{Verify, read_partition};

    let epoch = NaiveDate::from_ymd_opt(1970, 1, 1)
        .ok_or_else(|| MigrateError::invalid("withdrawals", "the epoch is not a date"))?;
    let mut out: BTreeMap<String, Withdrawal> = BTreeMap::new();
    let mut read_any = false;
    for bucket in 0..SEC_FILINGS_BUCKETS {
        let partition = format!("market=US/bucket={bucket:02}");
        let dir = layout::partition_dir(analysis, SEC_FILINGS_DATASET, &partition)?;
        if layout::read_current(&dir)?.is_none() {
            continue;
        }
        let outcome = read_partition(analysis, SEC_FILINGS_DATASET, &partition, Verify::Sha256)?;
        if !outcome.quarantined.is_empty() {
            return Err(MigrateError::invalid(
                "withdrawals",
                format!(
                    "{SEC_FILINGS_DATASET}/{partition}: {} file(s) did not verify — a short list \
                     would read as no filing",
                    outcome.quarantined.len()
                ),
            ));
        }
        read_any = true;
        for batch in &outcome.batches {
            let column = |name: &str| {
                batch.column_by_name(name).ok_or_else(|| {
                    MigrateError::invalid("withdrawals", format!("{partition}: no column {name}"))
                })
            };
            let kind = |name: &str| {
                MigrateError::invalid(
                    "withdrawals",
                    format!("{partition}: {name} of another type"),
                )
            };
            let cik = column("cik")?
                .as_any()
                .downcast_ref::<Int64Array>()
                .ok_or_else(|| kind("cik"))?;
            let accession = column("accession")?
                .as_any()
                .downcast_ref::<StringArray>()
                .ok_or_else(|| kind("accession"))?;
            let form = column("form")?
                .as_any()
                .downcast_ref::<StringArray>()
                .ok_or_else(|| kind("form"))?;
            let filed = column("filing_date")?
                .as_any()
                .downcast_ref::<Date32Array>()
                .ok_or_else(|| kind("filing_date"))?;
            let accepted = column("accepted_at_ns")?
                .as_any()
                .downcast_ref::<Int64Array>()
                .ok_or_else(|| kind("accepted_at_ns"))?;
            let first_seen = column("first_seen_ns")?
                .as_any()
                .downcast_ref::<Int64Array>()
                .ok_or_else(|| kind("first_seen_ns"))?;
            for row in 0..batch.num_rows() {
                if !WITHDRAWAL_FORMS.contains(&form.value(row)) {
                    continue;
                }
                let knowable_ns = if accepted.is_null(row) {
                    first_seen.value(row)
                } else {
                    accepted.value(row)
                };
                let Some(day) =
                    epoch.checked_add_signed(chrono::Duration::days(i64::from(filed.value(row))))
                else {
                    continue;
                };
                if knowable_ns > judged_at_ns || day < since {
                    continue;
                }
                let found = Withdrawal {
                    form: form.value(row).to_string(),
                    accession: accession.value(row).to_string(),
                    filed: day,
                    knowable_ns,
                };
                let key = format!("{:010}", cik.value(row));
                match out.get(&key) {
                    Some(held)
                        if (held.knowable_ns, &held.accession)
                            >= (knowable_ns, &found.accession) => {}
                    _ => {
                        out.insert(key, found);
                    }
                }
            }
        }
    }
    Ok(read_any.then_some(out))
}

/// The KIS overseas master's US tickers ([`directory_key`] spelling) as the dictionary job read
/// them (`symbol_dictionary.v1`, its `US` block: stocks and ETPs), when that read is the day's —
/// fetched by `judged_at_ns` and at most [`KIS_MASTER_MAX_AGE_NS`] before it; `Err(why)` otherwise
/// (a later read is not the day's: an absence from it is not known at the judged instant).
pub fn kis_listed(dictionary: &Path, judged_at_ns: i64) -> Result<BTreeSet<String>, String> {
    let bytes = std::fs::read(dictionary).map_err(|e| format!("{}: {e}", dictionary.display()))?;
    let doc: serde_json::Value =
        serde_json::from_slice(&bytes).map_err(|e| format!("{}: {e}", dictionary.display()))?;
    let us = doc
        .get("markets")
        .and_then(|m| m.get("US"))
        .ok_or_else(|| format!("{}: no US block", dictionary.display()))?;
    if us.get("status").and_then(|s| s.as_str()) != Some("OK") {
        return Err(format!(
            "{}: the US block is not a fresh read",
            dictionary.display()
        ));
    }
    let fetched = us
        .get("fetched_at_utc")
        .and_then(|s| s.as_str())
        .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
        .and_then(|t| t.timestamp_nanos_opt())
        .ok_or_else(|| format!("{}: no US fetched_at_utc", dictionary.display()))?;
    if fetched > judged_at_ns || judged_at_ns - fetched > KIS_MASTER_MAX_AGE_NS {
        return Err(format!(
            "{}: the KIS master read of {} is not the judged day's",
            dictionary.display(),
            us.get("fetched_at_utc")
                .and_then(|s| s.as_str())
                .unwrap_or("?")
        ));
    }
    let rows = us
        .get("rows")
        .and_then(|r| r.as_object())
        .ok_or_else(|| format!("{}: no US rows", dictionary.display()))?;
    if rows.is_empty() {
        return Err(format!("{}: no US rows", dictionary.display()));
    }
    Ok(rows.keys().map(|t| directory_key(t.as_str())).collect())
}

// ── files ───────────────────────────────────────────────────────────────────

/// What to read and whether to write.
#[derive(Clone, Debug)]
pub struct Options {
    /// `archive_us_identity --out`.
    pub archive: PathBuf,
    /// The day folder to judge (`YYYY-MM-DD`); `None` = the newest.
    pub day: Option<NaiveDate>,
    /// Massive delisted list (`inactive.parquet`), optional.
    pub inactive: Option<PathBuf>,
    /// Evidence CSV, optional.
    pub evidence: Option<PathBuf>,
    /// The analysis lake (`sec_filings.v1` — [`sec_withdrawals`]), optional (T4.12).
    pub analysis_lake: Option<PathBuf>,
    /// The dictionary job's `symbol_dictionary.json` (the KIS master read — [`kis_listed`]),
    /// optional (T4.12).
    pub kis_dictionary: Option<PathBuf>,
    /// Lake root.
    pub lake_root: PathBuf,
    /// Commit.
    pub apply: bool,
    /// Also write the day's report as `<dir>/<ET date>.json` (the standing run's cursor counts an
    /// `APPLIED` / `NO_CHANGE` one — so a one-shot that resolves a held day is seen), and read the
    /// previous judged archived day's there (its `pending_absence` is the first day of a two-day
    /// absence; a day whose report is [`SKIPPED_UNJUDGEABLE`] is passed over; `None` = no such
    /// evidence, an absence stays pending).
    pub daily_dir: Option<PathBuf>,
}

fn gunzip(path: &Path) -> Result<Vec<u8>, MigrateError> {
    let raw = std::fs::read(path)
        .map_err(|e| MigrateError::invalid("archive", format!("{}: {e}", path.display())))?;
    let mut out = Vec::new();
    flate2::read::GzDecoder::new(raw.as_slice())
        .read_to_end(&mut out)
        .map_err(|e| MigrateError::invalid("archive", format!("{}: {e}", path.display())))?;
    Ok(out)
}

fn day_folders(archive: &Path) -> Vec<NaiveDate> {
    let mut out: Vec<NaiveDate> = std::fs::read_dir(archive)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .filter_map(|e| e.file_name().into_string().ok())
        .filter_map(|n| NaiveDate::parse_from_str(n.strip_prefix("date=")?, "%Y-%m-%d").ok())
        .filter(|d| {
            archive
                .join(format!("date={d}"))
                .join("manifest.json")
                .is_file()
        })
        .collect();
    out.sort();
    out
}

fn sec_tickers(folder: &Path) -> Result<BTreeMap<String, String>, MigrateError> {
    let path = folder.join("company_tickers.json.gz");
    if !path.is_file() {
        return Ok(BTreeMap::new());
    }
    let doc: serde_json::Value = serde_json::from_slice(&gunzip(&path)?)
        .map_err(|e| MigrateError::invalid("archive", format!("{}: {e}", path.display())))?;
    let mut out = BTreeMap::new();
    for row in doc.as_object().into_iter().flat_map(|o| o.values()) {
        if let (Some(t), Some(c)) = (
            row.get("ticker").and_then(|t| t.as_str()),
            row.get("cik_str").and_then(serde_json::Value::as_u64),
        ) {
            // SEC spells a class share with "-" (BRK-B); the ledger with "." (BRK.B).
            out.insert(t.replace('-', "."), format!("{c:010}"));
        }
    }
    Ok(out)
}

fn read_json(path: &Path, what: &str) -> Result<serde_json::Value, MigrateError> {
    let bytes = std::fs::read(path)
        .map_err(|e| MigrateError::invalid(what, format!("{}: {e}", path.display())))?;
    serde_json::from_slice(&bytes)
        .map_err(|e| MigrateError::invalid(what, format!("{}: {e}", path.display())))
}

/// The entry named `name` in a manifest's `key` list.
fn manifest_entry<'a>(
    manifest: &'a serde_json::Value,
    key: &str,
    name: &str,
) -> Option<&'a serde_json::Value> {
    manifest
        .get(key)?
        .as_array()?
        .iter()
        .find(|e| e.get("name").and_then(|n| n.as_str()) == Some(name))
}

/// One day's exchange directory.
struct Directory {
    /// Its symbols ([`directory_key`] spelling).
    symbols: BTreeSet<String>,
    /// Its symbol lines, both files — what `archive_us_identity` records as `symbols`.
    lines: u64,
}

/// The two directory files in `dir`, with each one's sha256 (of the unzipped bytes), or `None`
/// when either is missing.
fn read_directory(dir: &Path) -> Result<Option<(Directory, Vec<String>)>, MigrateError> {
    let mut out = Directory {
        symbols: BTreeSet::new(),
        lines: 0,
    };
    let mut sha = Vec::new();
    for name in DIRECTORY_FILES {
        let path = dir.join(format!("{name}.gz"));
        if !path.is_file() {
            return Ok(None);
        }
        let bytes = gunzip(&path)?;
        sha.push(hex::encode(Sha256::digest(&bytes)));
        let text = String::from_utf8(bytes)
            .map_err(|e| MigrateError::invalid("archive", format!("{}: {e}", path.display())))?;
        for line in text.lines().skip(1) {
            if line.starts_with("File Creation Time") {
                continue;
            }
            if let Some(symbol) = line.split('|').next().filter(|s| !s.trim().is_empty()) {
                out.symbols.insert(directory_key(symbol));
                out.lines += 1;
            }
        }
    }
    Ok(Some((out, sha)))
}

/// The exchange directory of archived day `date`: the day folder's own two files (archives written
/// before 2026-10-18 hold them), else the one kept copy `<archive>/nasdaqtrader/` when its
/// manifest's `date_et` is that day. `Ok(None)` = the day has no directory (any more — the kept
/// copy moved on). A kept copy that says it is the day's but whose bytes are not the ones both
/// manifests recorded is an error, never an absence.
fn day_directory(archive: &Path, date: NaiveDate) -> Result<Option<Directory>, MigrateError> {
    let folder = archive.join(format!("date={date}"));
    if let Some((dir, _)) = read_directory(&folder)? {
        return Ok(Some(dir));
    }
    let latest = archive.join(LATEST_DIR);
    let kept_path = latest.join("manifest.json");
    if !kept_path.is_file() {
        return Ok(None);
    }
    let kept = read_json(&kept_path, "archive")?;
    if kept.get("schema").and_then(|s| s.as_str()) != Some(LATEST_SCHEMA) {
        return Err(MigrateError::invalid(
            "archive",
            format!("{}: not {LATEST_SCHEMA}", kept_path.display()),
        ));
    }
    let day_text = date.to_string();
    if kept.get("date_et").and_then(|d| d.as_str()) != Some(day_text.as_str()) {
        return Ok(None);
    }
    let day_manifest = read_json(&folder.join("manifest.json"), "archive")?;
    let Some((dir, sha)) = read_directory(&latest)? else {
        return Err(MigrateError::invalid(
            "archive",
            format!(
                "{}: the manifest names {date} but a directory file is missing",
                latest.display()
            ),
        ));
    };
    for (name, got) in DIRECTORY_FILES.iter().zip(&sha) {
        for (whose, doc, key) in [
            ("kept copy", &kept, "files"),
            ("day", &day_manifest, "sources"),
        ] {
            let want = manifest_entry(doc, key, name)
                .and_then(|e| e.get("sha256"))
                .and_then(|s| s.as_str());
            if want != Some(got.as_str()) {
                return Err(MigrateError::invalid(
                    "archive",
                    format!(
                        "{}: {name} sha256 {got} is not the {whose} manifest's {want:?} — not the copy {date} recorded",
                        latest.display()
                    ),
                ));
            }
        }
    }
    Ok(Some(dir))
}

/// Why [`day_directory`] found none for `date`, in words.
fn no_directory(archive: &Path, date: NaiveDate) -> String {
    let kept = std::fs::read(archive.join(LATEST_DIR).join("manifest.json"))
        .ok()
        .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok())
        .and_then(|v| {
            v.get("date_et")
                .and_then(|d| d.as_str())
                .map(str::to_string)
        });
    format!(
        "date={date} holds no nasdaqlisted/otherlisted and {} — without the exchange directory a roster absence is not a delisting",
        match kept {
            Some(d) => format!("the one kept nasdaqtrader copy is of {d}"),
            None => "there is no kept nasdaqtrader copy".to_string(),
        }
    )
}

/// The previous archived day's directory symbols (when its folder still holds the files) and its
/// symbol-line count: from the files, else the sum of its manifest's `symbols` over the two
/// `LATEST_ONLY` entries (the bytes went with the kept copy, the count stayed); `None` = neither.
fn read_previous_directory(
    archive: &Path,
    previous: NaiveDate,
) -> Result<(BTreeSet<String>, Option<u64>), MigrateError> {
    if let Some(dir) = day_directory(archive, previous)? {
        return Ok((dir.symbols, Some(dir.lines)));
    }
    let manifest = read_json(
        &archive
            .join(format!("date={previous}"))
            .join("manifest.json"),
        "archive",
    )?;
    let count = DIRECTORY_FILES
        .iter()
        .map(|name| {
            manifest_entry(&manifest, "sources", name)
                .filter(|e| e.get("kept").and_then(|k| k.as_str()) == Some("LATEST_ONLY"))
                .and_then(|e| e.get("symbols"))
                .and_then(serde_json::Value::as_u64)
        })
        .sum::<Option<u64>>();
    Ok((BTreeSet::new(), count))
}

/// `pending_absence` of the previous archived day's report (`<daily_dir>/<previous>.json`). Each
/// `"{ticker} {instrument}"` there was absent from that day's roster and directory (a derive
/// observation, whatever the report's result; the no-directory hold lists none). No directory or
/// no report = empty (no evidence).
fn read_previous_pending(
    daily_dir: Option<&Path>,
    previous: Option<NaiveDate>,
) -> Result<BTreeSet<String>, MigrateError> {
    let (Some(dir), Some(previous)) = (daily_dir, previous) else {
        return Ok(BTreeSet::new());
    };
    let Some(doc) = daily_report(dir, previous)? else {
        return Ok(BTreeSet::new());
    };
    Ok(doc
        .get("pending_absence")
        .and_then(|p| p.as_array())
        .into_iter()
        .flatten()
        .filter_map(|p| p.as_str().map(str::to_string))
        .collect())
}

/// The report `<daily_dir>/<date>.json`, `None` when there is none. Unreadable, or another day's,
/// is an error — never read as no report.
fn daily_report(
    daily_dir: &Path,
    date: NaiveDate,
) -> Result<Option<serde_json::Value>, MigrateError> {
    let path = daily_dir.join(format!("{date}.json"));
    if !path.is_file() {
        return Ok(None);
    }
    let doc = read_json(&path, "daily-dir")?;
    let text = date.to_string();
    if doc.get("date").and_then(|d| d.as_str()) != Some(text.as_str()) {
        return Err(MigrateError::invalid(
            "daily-dir",
            format!("{}: not the report of {date}", path.display()),
        ));
    }
    Ok(Some(doc))
}

/// The last archived day before `date` that was judged, and the days skipped since it (oldest
/// first): walking `days` back, a day whose report in `daily_dir` is [`SKIPPED_UNJUDGEABLE`] is
/// passed over and named; any other report, or none (a day taken in without a report), is the
/// judged one. Without `daily_dir` nothing is passed over.
fn judged_before(
    days: &[NaiveDate],
    daily_dir: Option<&Path>,
    date: NaiveDate,
) -> Result<(Option<NaiveDate>, Vec<SkippedDay>), MigrateError> {
    let mut skipped = Vec::new();
    let mut judged = None;
    for day in days.iter().rev().filter(|d| **d < date) {
        let report = match daily_dir {
            Some(dir) => daily_report(dir, *day)?,
            None => None,
        };
        let Some(doc) = report
            .filter(|r| r.get("result").and_then(|x| x.as_str()) == Some(SKIPPED_UNJUDGEABLE))
        else {
            judged = Some(*day);
            break;
        };
        let field = |key: &str| {
            doc.get(key)
                .and_then(|v| v.as_str())
                .map(str::to_string)
                .ok_or_else(|| {
                    MigrateError::invalid(
                        "daily-dir",
                        format!("{day}.json: {SKIPPED_UNJUDGEABLE} without its {key}"),
                    )
                })
        };
        skipped.push(SkippedDay {
            date: day.to_string(),
            cause: field("cause")?,
            detail: field("cause_detail")?,
        });
    }
    skipped.reverse();
    Ok((judged, skipped))
}

/// The one cause the standing run skips a day for ([`DIRECTORY_COPY_REPLACED`]): the day's folder
/// is the new layout (its manifest keeps both directory files `LATEST_ONLY` and the folder holds
/// neither) and the one kept copy is of a **later** day — its directory is gone for good. Then the
/// kept copy's date; `None` for any other missing directory (that day is held, as before).
fn copy_replaced(archive: &Path, date: NaiveDate) -> Result<Option<NaiveDate>, MigrateError> {
    let folder = archive.join(format!("date={date}"));
    let manifest = read_json(&folder.join("manifest.json"), "archive")?;
    let new_layout = DIRECTORY_FILES.iter().all(|name| {
        manifest_entry(&manifest, "sources", name)
            .and_then(|e| e.get("kept"))
            .and_then(|k| k.as_str())
            == Some("LATEST_ONLY")
            && !folder.join(format!("{name}.gz")).exists()
    });
    let kept_path = archive.join(LATEST_DIR).join("manifest.json");
    if !new_layout || !kept_path.is_file() {
        return Ok(None);
    }
    let kept = read_json(&kept_path, "archive")?;
    let kept_date = kept
        .get("date_et")
        .and_then(|d| d.as_str())
        .and_then(|d| NaiveDate::parse_from_str(d, "%Y-%m-%d").ok())
        .ok_or_else(|| {
            MigrateError::invalid(
                "archive",
                format!("{}: no date_et (YYYY-MM-DD)", kept_path.display()),
            )
        })?;
    Ok((kept_date > date).then_some(kept_date))
}

/// The failed gates of a hold already reported for `date` on a day that was judged (it had its
/// directory: the report counts `events`), in words; `None` otherwise (no report, another result,
/// or the no-directory hold).
fn earlier_hold(daily_dir: &Path, date: NaiveDate) -> Result<Option<String>, MigrateError> {
    let Some(doc) = daily_report(daily_dir, date)? else {
        return Ok(None);
    };
    if doc.get("result").and_then(|r| r.as_str()) != Some("GATE_HOLD")
        || doc.pointer("/counts/events").is_none()
    {
        return Ok(None);
    }
    let failed: Vec<String> = doc
        .get("gates")
        .and_then(|g| g.as_array())
        .into_iter()
        .flatten()
        .filter(|g| g.get("ok").and_then(serde_json::Value::as_bool) == Some(false))
        .map(|g| {
            format!(
                "gate {} {}: {}",
                g.get("id").and_then(serde_json::Value::as_u64).unwrap_or(0),
                g.get("name").and_then(|n| n.as_str()).unwrap_or("?"),
                g.get("detail").and_then(|n| n.as_str()).unwrap_or("")
            )
        })
        .collect();
    Ok(Some(failed.join(" | ")))
}

/// Why `date` has no directory when the archive protected a held day's copy: both of its
/// manifest's directory entries say `kept: "HELD"` ([`KEPT_HELD`]). The cause in words, or `None`.
fn copy_held(archive: &Path, date: NaiveDate) -> Result<Option<String>, MigrateError> {
    let manifest = read_json(
        &archive.join(format!("date={date}")).join("manifest.json"),
        "archive",
    )?;
    let entries: Vec<&serde_json::Value> = DIRECTORY_FILES
        .iter()
        .filter_map(|name| manifest_entry(&manifest, "sources", name))
        .filter(|e| e.get("kept").and_then(|k| k.as_str()) == Some(KEPT_HELD))
        .collect();
    let [first, ..] = entries.as_slice() else {
        return Ok(None);
    };
    if entries.len() != DIRECTORY_FILES.len() {
        return Ok(None);
    }
    let text = |key: &str| first.get(key).and_then(|v| v.as_str()).unwrap_or("");
    Ok(Some(match first.get("held_day").and_then(|d| d.as_str()) {
        Some(held) => format!(
            "the archive did not keep date={date}'s exchange directory: {held} was held at a gate ({}) and its copy was protected — this day can never be judged; passed over",
            text("held_gates")
        ),
        None => format!(
            "the archive did not keep date={date}'s exchange directory: an unreadable hold marker protected the copy ({}) — this day can never be judged; passed over",
            text("hold_error")
        ),
    }))
}

/// A skipped day's report.
fn skipped(
    date: NaiveDate,
    cause: &'static str,
    detail: String,
    skipped_days: Vec<SkippedDay>,
) -> Report {
    Report {
        schema_version: REPORT_SCHEMA,
        date: date.to_string(),
        dry_run: true,
        result: SKIPPED_UNJUDGEABLE,
        closes_definition: CLOSES_DEFINITION,
        cause: Some(cause),
        cause_detail: Some(detail),
        skipped_days,
        ..Report::default()
    }
}

/// What `<archive>/`[`HOLD_MARKER`] says.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Hold {
    /// No marker: no hold.
    Absent,
    /// The held date.
    Day(NaiveDate),
    /// A marker that is not a [`HOLD_SCHEMA`] with a `date_et` (why).
    Unreadable(String),
}

fn read_hold(archive: &Path) -> Hold {
    let path = archive.join(HOLD_MARKER);
    let bytes = match std::fs::read(&path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Hold::Absent,
        Err(e) => return Hold::Unreadable(format!("{}: {e}", path.display())),
    };
    serde_json::from_slice::<serde_json::Value>(&bytes)
        .ok()
        .filter(|doc| doc.get("schema").and_then(|s| s.as_str()) == Some(HOLD_SCHEMA))
        .and_then(|doc| {
            doc.get("date_et")
                .and_then(|d| d.as_str())
                .and_then(|d| NaiveDate::parse_from_str(d, "%Y-%m-%d").ok())
        })
        .map_or_else(
            || {
                Hold::Unreadable(format!(
                    "{}: not {HOLD_SCHEMA} with a date_et",
                    path.display()
                ))
            },
            Hold::Day,
        )
}

/// Writes the hold marker for `report`'s day (atomic), before its `GATE_HOLD` report.
fn write_hold(
    archive: &Path,
    report: &Report,
    daily_dir: &Path,
    resolve: &str,
) -> Result<(), MigrateError> {
    let failed: Vec<String> = report
        .gates
        .iter()
        .filter(|g| !g.ok)
        .map(|g| format!("gate {} {}: {}", g.id, g.name, g.detail))
        .collect();
    let doc = serde_json::json!({
        "schema": HOLD_SCHEMA,
        "date_et": report.date,
        "failed_gates": failed.join(" | "),
        "written_at_utc": chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
        "report": daily_dir.join(format!("{}.json", report.date)).display().to_string(),
        "resolve": resolve,
    });
    let path = archive.join(HOLD_MARKER);
    let tmp = archive.join(format!("{HOLD_MARKER}.tmp"));
    let text = serde_json::to_string_pretty(&doc)
        .map_err(|e| MigrateError::invalid("hold", e.to_string()))?;
    std::fs::write(&tmp, text + "\n")
        .map_err(|e| MigrateError::invalid("hold", format!("{}: {e}", tmp.display())))?;
    std::fs::rename(&tmp, &path)
        .map_err(|e| MigrateError::invalid("hold", format!("{}: {e}", path.display())))
}

fn remove_hold(archive: &Path) -> Result<(), MigrateError> {
    let path = archive.join(HOLD_MARKER);
    match std::fs::remove_file(&path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(MigrateError::invalid(
            "hold",
            format!("{}: {e}", path.display()),
        )),
    }
}

/// Removes the hold marker when the day it holds is `taken` or earlier — the archive replaces the
/// copy again from its next run.
fn release_hold(archive: &Path, taken: NaiveDate) -> Result<(), MigrateError> {
    if let Hold::Day(held) = read_hold(archive)
        && held <= taken
    {
        remove_hold(archive)?;
        tracing::info!(held = %held, taken = %taken, "us-daily: hold released, the archive replaces the copy again");
    }
    Ok(())
}

/// The one-shot command that resolves a held `date` (the hold marker's `resolve`).
fn resolve_command(options: &StandingOptions, date: NaiveDate) -> String {
    let mut out = format!(
        "stock-migrate symbols us-daily --archive {} --lake-root {} --day {date} --daily-dir {}",
        options.archive.display(),
        options.lake_root.display(),
        options.daily_dir.display()
    );
    if let Some(lake) = &options.analysis_lake {
        out += &format!(" --analysis-lake {}", lake.display());
    }
    if let Some(dictionary) = &options.kis_dictionary {
        out += &format!(" --kis-dictionary {}", dictionary.display());
    }
    out + " --out <report dir> --evidence <filings.csv> --apply --approval-file <APPROVED-BY-OWNER file>"
}

/// Reads one archived day (and the previous one) into a [`Day`].
pub fn load_day(options: &Options) -> Result<Day, MigrateError> {
    let days = day_folders(&options.archive);
    let date = match options.day {
        Some(d) => d,
        None => *days
            .last()
            .ok_or_else(|| MigrateError::invalid("archive", "no archived day"))?,
    };
    let folder = options.archive.join(format!("date={date}"));
    let (previous, _) = judged_before(&days, options.daily_dir.as_deref(), date)?;
    let read = |name: &str| -> Result<Option<(PathBuf, String)>, MigrateError> {
        let path = folder.join(format!("{name}.gz"));
        if !path.is_file() {
            return Ok(None);
        }
        let text = String::from_utf8(gunzip(&path)?)
            .map_err(|e| MigrateError::invalid("archive", e.to_string()))?;
        Ok(Some((path, text)))
    };
    let mut listed = BTreeMap::new();
    let us = read("us_universe_master.json")?.ok_or_else(|| {
        MigrateError::invalid(
            "archive",
            format!("{}: no us_universe_master.json", folder.display()),
        )
    })?;
    for (symbol, venue, class) in crate::symbols::us_universe_entries(&us.0, &us.1, None)? {
        listed.insert(symbol, (venue, class));
    }
    if let Some(etp) = read("us_etp_master.json")? {
        for (symbol, venue, class) in
            crate::symbols::us_universe_entries(&etp.0, &etp.1, Some(MarketId::Us))?
        {
            listed.entry(symbol).or_insert((venue, class));
        }
    }
    let manifest: serde_json::Value = serde_json::from_slice(
        &std::fs::read(folder.join("manifest.json"))
            .map_err(|e| MigrateError::invalid("archive", e.to_string()))?,
    )
    .map_err(|e| MigrateError::invalid("archive", e.to_string()))?;
    let ingested_at_ns = manifest
        .get("sources")
        .and_then(|s| s.as_array())
        .into_iter()
        .flatten()
        .filter_map(|s| s.get("received_at_ns").and_then(serde_json::Value::as_i64))
        .max()
        .unwrap_or(0);
    // The exchange's own lists of the day: without them a roster absence cannot be told from a
    // delisting (the roster is filtered), so the day is refused.
    let directory = day_directory(&options.archive, date)?.ok_or_else(|| {
        MigrateError::invalid(
            "archive",
            format!(
                "{}: {}",
                options.archive.display(),
                no_directory(&options.archive, date)
            ),
        )
    })?;
    let (previous_directory, previous_directory_symbols) = match previous {
        Some(p) => read_previous_directory(&options.archive, p)?,
        None => (BTreeSet::new(), None),
    };
    let missing = manifest
        .get("missing")
        .and_then(|m| m.as_array())
        .into_iter()
        .flatten()
        .filter_map(|m| m.as_str().map(str::to_string))
        .collect();
    let mut day = Day {
        date,
        previous,
        listed,
        directory_symbols: Some(directory.lines),
        directory: directory.symbols,
        previous_directory,
        previous_directory_symbols,
        previous_pending: read_previous_pending(options.daily_dir.as_deref(), previous)?,
        missing,
        cik_today: sec_tickers(&folder)?,
        cik_before: match previous {
            Some(p) => sec_tickers(&options.archive.join(format!("date={p}")))?,
            None => BTreeMap::new(),
        },
        ingested_at_ns,
        source_revision: format!("us_identity_archive@{date}"),
        ..Day::default()
    };
    if let Some(path) = &options.inactive {
        for batch in crate::us_history::read_parquet(path)? {
            for row in 0..batch.num_rows() {
                if let (Some(t), Some(d)) = (
                    crate::us_history::text(&batch, "ticker", row),
                    crate::us_history::text(&batch, "delisted_utc", row),
                ) && let Some(d) = d
                    .get(..10)
                    .and_then(|d| NaiveDate::parse_from_str(d, "%Y-%m-%d").ok())
                {
                    day.delisted
                        .entry(t)
                        .and_modify(|x| *x = (*x).max(d))
                        .or_insert(d);
                }
            }
        }
    }
    if let Some(path) = &options.evidence {
        let text = std::fs::read_to_string(path)
            .map_err(|e| MigrateError::invalid("evidence", format!("{}: {e}", path.display())))?;
        for (n, line) in text.lines().enumerate().skip(1) {
            if line.trim().is_empty() {
                continue;
            }
            let c: Vec<&str> = line.split(',').map(str::trim).collect();
            let bad = || {
                MigrateError::invalid(
                    "evidence",
                    format!(
                        "line {}: {line:?} is not kind,ticker,new_ticker,venue,date,accession",
                        n + 1
                    ),
                )
            };
            if c.len() < 6 {
                return Err(bad());
            }
            day.evidence.push(Evidence {
                kind: c[0].to_string(),
                ticker: c[1].to_string(),
                new_ticker: (!c[2].is_empty()).then(|| c[2].to_string()),
                venue: if c[3].is_empty() {
                    None
                } else {
                    Some(Venue::from_code(c[3]).map_err(|_| bad())?)
                },
                date: NaiveDate::parse_from_str(c[4], "%Y-%m-%d").map_err(|_| bad())?,
                accession: c[5].to_string(),
            });
        }
    }
    // The allowed delisting evidence (T4.12), PIT at the day's judging instant = the archive's
    // newest receipt (before the ledger floor moves it).
    let judged_at_ns = day.ingested_at_ns;
    match &options.analysis_lake {
        Some(lake) => {
            let since = day.date - chrono::Duration::days(WITHDRAWAL_LOOKBACK_DAYS);
            match sec_withdrawals(lake, judged_at_ns, since)? {
                Some(found) => {
                    day.withdrawal_sources.push(format!(
                        "sec_filings {}: {} CIKs with {} accepted by {judged_at_ns} and filed since {since}",
                        lake.display(),
                        found.len(),
                        WITHDRAWAL_FORMS.join("/")
                    ));
                    day.sec_withdrawn = found;
                }
                None => day.withdrawal_sources.push(format!(
                    "sec_filings {}: no committed bucket — SEC_FILINGS_NOT_READ, no SEC evidence",
                    lake.display()
                )),
            }
        }
        None => day
            .withdrawal_sources
            .push("no --analysis-lake — no SEC withdrawal evidence".to_string()),
    }
    match &options.kis_dictionary {
        Some(path) => match kis_listed(path, judged_at_ns) {
            Ok(listed) => {
                day.withdrawal_sources.push(format!(
                    "kis master {}: {} tickers",
                    path.display(),
                    listed.len()
                ));
                day.kis_listed = Some(listed);
            }
            Err(why) => day
                .withdrawal_sources
                .push(format!("{why} — no KIS master evidence")),
        },
        None => day
            .withdrawal_sources
            .push("no --kis-dictionary — no KIS master evidence".to_string()),
    }
    Ok(day)
}

/// Loads, derives and on `apply` commits.
pub fn run(options: &Options, approval: Option<&ApprovalToken>) -> Result<Report, MigrateError> {
    let mut day = load_day(options)?;
    // The generation judged is the one the commit must replace (compare-and-swap): read it before
    // the ledger, so a write in between refuses the commit instead of being overwritten.
    let expected_prev = generation(&options.lake_root)?;
    let master = crate::symbols::load_master(&options.lake_root, MarketId::Us)?;
    // The ledger is append-only in ingestion order: what it takes in now cannot sort before what
    // it already holds (10-08: the 10-06 archive's receipt, 10-06 22:40Z, preceded the history's
    // 10-07 rows and the commit refused). Floor at the newest committed instant + 1 ns.
    day.ingested_at_ns = day.ingested_at_ns.max(ingestion_floor(&master));
    let (events, mut report) = derive(&day, &master)?;
    report.generation_before = Some(expected_prev);
    report.inactive_source = options.inactive.as_ref().map(|p| p.display().to_string());
    report.skipped_days = judged_before(
        &day_folders(&options.archive),
        options.daily_dir.as_deref(),
        day.date,
    )?
    .1;
    if !options.apply || events.is_empty() {
        if options.apply {
            report.result = "NO_CHANGE";
            report.approval = approval.map(|a| a.line.clone());
        }
        write_daily(&report, options.daily_dir.as_deref())?;
        if options.apply {
            release_hold(&options.archive, day.date)?;
        }
        return Ok(report);
    }
    let approval = approval.ok_or_else(|| MigrateError::ApprovalRefused {
        reason: "writing US daily changes into the symbol master needs --approval-file <path>"
            .to_string(),
    })?;
    tracing::info!(approval = %approval.line, events = events.len(), sha = %report.events_sha256, "committing US daily changes");
    let mut for_period: Vec<ListingEvent> = master.events().to_vec();
    for_period.extend(events);
    let lineage = vec![
        day.source_revision.clone(),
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
    report.result = "APPLIED";
    report.approval = Some(approval.line.clone());
    write_daily(&report, options.daily_dir.as_deref())?;
    // A held day resolved by hand: the archive may replace its copy again.
    release_hold(&options.archive, day.date)?;
    Ok(report)
}

/// The committed generation of the US ledger partition (0 = none).
fn generation(lake_root: &Path) -> Result<u64, MigrateError> {
    Ok(
        arrow_io::current_generation(lake_root, MarketId::Us, PERIOD)
            .map_err(|e| MigrateError::invalid("generation", e.to_string()))?
            .unwrap_or(0),
    )
}

/// Writes `report` as `<dir>/<date>.json` (atomic), when a directory is given.
pub fn write_daily(report: &Report, dir: Option<&Path>) -> Result<Option<PathBuf>, MigrateError> {
    let Some(dir) = dir else {
        return Ok(None);
    };
    std::fs::create_dir_all(dir)
        .map_err(|e| MigrateError::invalid("daily-dir", format!("{}: {e}", dir.display())))?;
    let path = dir.join(format!("{}.json", report.date));
    let tmp = dir.join(format!("{}.json.tmp", report.date));
    let text = serde_json::to_string_pretty(report)
        .map_err(|e| MigrateError::invalid("report", e.to_string()))?;
    std::fs::write(&tmp, text + "\n")
        .map_err(|e| MigrateError::invalid("daily-dir", format!("{}: {e}", tmp.display())))?;
    std::fs::rename(&tmp, &path)
        .map_err(|e| MigrateError::invalid("daily-dir", format!("{}: {e}", path.display())))?;
    Ok(Some(path))
}

/// The newest archived day the ledger took in: a manifest's `us_identity_archive@<date>` (any
/// generation, any period) or a daily report whose result is `APPLIED` / `NO_CHANGE`. A skipped day
/// ([`SKIPPED_UNJUDGEABLE`]) is not taken in — [`run_standing`] passes over its report instead, so
/// a held day before it stays the next one judged.
pub fn last_taken_day(
    lake_root: &Path,
    daily_dir: &Path,
) -> Result<Option<NaiveDate>, MigrateError> {
    let mut newest: Option<NaiveDate> = None;
    let mut see = |d: NaiveDate| newest = Some(newest.map_or(d, |n| n.max(d)));
    let periods = arrow_io::committed_periods(lake_root, MarketId::Us)
        .map_err(|e| MigrateError::invalid("ledger", e.to_string()))?;
    for period in periods {
        let dir = lake_root
            .join("symbol_master")
            .join("market=US")
            .join(format!("period={period}"))
            .join("_manifests");
        for entry in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            let Ok(bytes) = std::fs::read(entry.path()) else {
                continue;
            };
            let Ok(doc) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
                continue;
            };
            for rev in doc
                .get("source_revisions")
                .and_then(|s| s.as_array())
                .into_iter()
                .flatten()
                .filter_map(|s| s.as_str())
            {
                if let Some(d) = rev
                    .strip_prefix("us_identity_archive@")
                    .and_then(|r| r.get(..10))
                    .and_then(|r| NaiveDate::parse_from_str(r, "%Y-%m-%d").ok())
                {
                    see(d);
                }
            }
        }
    }
    for entry in std::fs::read_dir(daily_dir).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        let Some(d) = name
            .strip_suffix(".json")
            .and_then(|n| NaiveDate::parse_from_str(n, "%Y-%m-%d").ok())
        else {
            continue;
        };
        let taken = std::fs::read(entry.path())
            .ok()
            .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok())
            .and_then(|v| v.get("result").and_then(|r| r.as_str()).map(str::to_string))
            .is_some_and(|r| r == "APPLIED" || r == "NO_CHANGE");
        if taken {
            see(d);
        }
    }
    Ok(newest)
}

/// The runner's US universe valid on `day`: `members[].symbol` of the newest `<rule>@<date>.json`
/// in `dir` with `date <= day` ([`directory_key`] spelling), and the file read.
pub fn universe_on(
    dir: &Path,
    day: NaiveDate,
) -> Result<Option<(PathBuf, BTreeSet<String>)>, MigrateError> {
    let mut best: Option<(NaiveDate, PathBuf)> = None;
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        let Some(d) = name
            .strip_suffix(".json")
            .and_then(|n| n.rsplit_once('@'))
            .and_then(|(_, d)| NaiveDate::parse_from_str(d, "%Y-%m-%d").ok())
        else {
            continue;
        };
        if d <= day && best.as_ref().is_none_or(|(b, _)| d > *b) {
            best = Some((d, entry.path()));
        }
    }
    let Some((_, path)) = best else {
        return Ok(None);
    };
    let doc: serde_json::Value = serde_json::from_slice(
        &std::fs::read(&path)
            .map_err(|e| MigrateError::invalid("universe", format!("{}: {e}", path.display())))?,
    )
    .map_err(|e| MigrateError::invalid("universe", format!("{}: {e}", path.display())))?;
    let members = doc
        .get("members")
        .and_then(|m| m.as_array())
        .into_iter()
        .flatten()
        .filter_map(|m| m.get("symbol").and_then(|s| s.as_str()))
        .map(directory_key)
        .collect();
    Ok(Some((path, members)))
}

/// What the standing run reads and writes.
#[derive(Clone, Debug)]
pub struct StandingOptions {
    /// `archive_us_identity --out`.
    pub archive: PathBuf,
    /// The stored `fetch_us_identity --lists-only` root (`lists/`): day D reads `date=<D>/inactive.parquet`.
    /// Nothing writes new days since Massive collection stopped (lead 2026-10-18), so a later day has
    /// no file and is judged without Massive evidence.
    pub lists_dir: Option<PathBuf>,
    /// The analysis lake: each day's SEC withdrawal filings ([`sec_withdrawals`], T4.12).
    pub analysis_lake: Option<PathBuf>,
    /// `symbol_dictionary.json`: the KIS master read, used for a day it is the day's ([`kis_listed`]).
    pub kis_dictionary: Option<PathBuf>,
    /// Lake root.
    pub lake_root: PathBuf,
    /// Where each day's report goes (and the cursor's second source).
    pub daily_dir: PathBuf,
    /// The runner's US universe files (gate ⑤).
    pub universe_dir: PathBuf,
}

/// Judges every archived day after the last one taken in, in order. With `approval` a day whose
/// gates all pass is committed (one generation per day, `NO_CHANGE` when it has no event) and the
/// run goes on; a held day stops it. Without, the first pending day is judged under `caps` and
/// reported `DRY_RUN` — nothing is written to the ledger. A day whose directory copy was replaced
/// ([`DIRECTORY_COPY_REPLACED`]) or not kept for a held day ([`DIRECTORY_COPY_HELD`]) is reported
/// [`SKIPPED_UNJUDGEABLE`] and passed over, with or without `approval`; a day already reported so
/// is passed over as it is. A day held at a gate writes the hold marker first, and the days after
/// it that the archive did not keep are reported skipped; a held day taken in releases it (module
/// doc).
pub fn run_standing(
    options: &StandingOptions,
    approval: Option<&StandingApproval>,
    caps: Caps,
) -> Result<Vec<Report>, MigrateError> {
    let caps = approval.map_or(caps, |a| Caps {
        max_events: a.max_events,
        max_closes: a.max_closes,
    });
    let cursor = last_taken_day(&options.lake_root, &options.daily_dir)?.ok_or_else(|| {
        MigrateError::invalid(
            "standing",
            "no archived day was taken in yet — the first day is a one-shot --apply --approval-file",
        )
    })?;
    let mut reports = Vec::new();
    let mut held_day: Option<NaiveDate> = None;
    let folders = day_folders(&options.archive);
    for date in folders.iter().copied().filter(|d| *d > cursor) {
        // Reported skipped before: it has no directory and never will — passed over as it is.
        if daily_report(&options.daily_dir, date)?.is_some_and(|doc| {
            doc.get("result").and_then(|r| r.as_str()) == Some(SKIPPED_UNJUDGEABLE)
        }) {
            continue;
        }
        let inactive = options
            .lists_dir
            .as_ref()
            .map(|l| l.join(format!("date={date}")).join("inactive.parquet"));
        let inactive_present = inactive.as_ref().is_some_and(|p| p.is_file());
        let (_, skipped_days) = judged_before(&folders, Some(options.daily_dir.as_path()), date)?;
        if day_directory(&options.archive, date)?.is_none() {
            // Gate ④ before anything else: without the census the day cannot be judged.
            let gone = no_directory(&options.archive, date);
            let held_before = earlier_hold(&options.daily_dir, date)?;
            if held_before.is_none()
                && let Some(why) = copy_held(&options.archive, date)?
            {
                // Not kept while a held day's copy was protected: never judgeable.
                let report = skipped(date, DIRECTORY_COPY_HELD, why, skipped_days);
                write_daily(&report, Some(&options.daily_dir))?;
                reports.push(report);
                continue;
            }
            let replaced = match held_before {
                Some(_) => None,
                None => copy_replaced(&options.archive, date)?,
            };
            if let Some(kept) = replaced {
                // This day can never be judged again.
                let report = skipped(
                    date,
                    DIRECTORY_COPY_REPLACED,
                    format!(
                        "{gone} — {kept}'s archive replaced the copy, so this day can never be judged; passed over"
                    ),
                    skipped_days,
                );
                write_daily(&report, Some(&options.daily_dir))?;
                reports.push(report);
                continue;
            }
            let keep_earlier = held_before.is_some();
            let detail = match held_before {
                Some(failed) => format!(
                    "{gone}; held at a gate before its copy moved on ({failed}) — a hold is never skipped, its report is kept"
                ),
                None => gone,
            };
            let report = Report {
                schema_version: REPORT_SCHEMA,
                date: date.to_string(),
                dry_run: true,
                result: "GATE_HOLD",
                closes_definition: CLOSES_DEFINITION,
                gates: vec![Gate {
                    id: 4,
                    name: "archive day complete",
                    ok: false,
                    detail,
                }],
                skipped_days,
                ..Report::default()
            };
            // The earlier hold's report says why the day is held: it stays the desk's record.
            if !keep_earlier {
                write_daily(&report, Some(&options.daily_dir))?;
            }
            reports.push(report);
            break;
        }
        let one = Options {
            archive: options.archive.clone(),
            day: Some(date),
            inactive: inactive.clone().filter(|_| inactive_present),
            evidence: None,
            analysis_lake: options.analysis_lake.clone(),
            kis_dictionary: options.kis_dictionary.clone(),
            lake_root: options.lake_root.clone(),
            apply: false,
            // Read only (the previous day's report); this run writes the day's report below.
            daily_dir: Some(options.daily_dir.clone()),
        };
        let mut day = load_day(&one)?;
        let expected_prev = generation(&options.lake_root)?;
        let master = crate::symbols::load_master(&options.lake_root, MarketId::Us)?;
        day.ingested_at_ns = day.ingested_at_ns.max(ingestion_floor(&master));
        let (events, mut report) = derive(&day, &master)?;
        report.generation_before = Some(expected_prev);
        report.approval = approval.map(|a| a.line.clone());
        report.skipped_days = skipped_days;
        report.inactive_source = Some(match (&inactive, inactive_present) {
            (Some(p), true) => p.display().to_string(),
            (Some(p), false) => format!("missing {} — no Massive evidence this day", p.display()),
            (None, _) => "no --lists-dir — no Massive evidence".to_string(),
        });
        report.still_listed_delta = day.previous.and_then(|p| {
            let doc: serde_json::Value = serde_json::from_slice(
                &std::fs::read(options.daily_dir.join(format!("{p}.json"))).ok()?,
            )
            .ok()?;
            let before = doc.get("counts")?.get("still_listed")?.as_i64()?;
            Some(report.still_listed.len() as i64 - before)
        });
        let universe = universe_on(&options.universe_dir, date)?;
        report.gates = gates(&report, &day, &caps, universe.as_ref().map(|(_, m)| m));
        if let Some((path, _)) = &universe
            && let Some(g) = report.gates.iter_mut().find(|g| g.id == 5)
        {
            g.detail = format!("{} · {}", g.detail, path.display());
        }
        let held = report.gates.iter().any(|g| !g.ok);
        let stop = if held {
            report.result = "GATE_HOLD";
            true
        } else if approval.is_none() {
            report.result = "DRY_RUN";
            true
        } else if events.is_empty() {
            report.result = "NO_CHANGE";
            false
        } else {
            let mut for_period: Vec<ListingEvent> = master.events().to_vec();
            for_period.extend(events);
            let lineage = vec![
                day.source_revision.clone(),
                format!("sha256:{}", report.events_sha256),
            ];
            match arrow_io::commit(&CommitLedger {
                root: &options.lake_root,
                market: MarketId::Us,
                period: PERIOD,
                events: &for_period,
                writer_id: crate::TOOL_ID,
                source_revisions: &lineage,
                expected_prev,
            }) {
                Ok(manifest) => {
                    report.dry_run = false;
                    report.generation = Some(manifest.generation());
                    report.result = "APPLIED";
                    report.gates.push(Gate {
                        id: 6,
                        name: "generation unchanged since judged",
                        ok: true,
                        detail: format!("{expected_prev} → {}", manifest.generation()),
                    });
                    false
                }
                Err(e) => {
                    report.result = "GATE_HOLD";
                    report.gates.push(Gate {
                        id: 6,
                        name: "generation unchanged since judged",
                        ok: false,
                        detail: format!("commit refused, nothing written: {e}"),
                    });
                    true
                }
            }
        };
        let derived_hold = report.result == "GATE_HOLD";
        if derived_hold {
            // The marker first: a crash before the report still protects the day's copy.
            write_hold(
                &options.archive,
                &report,
                &options.daily_dir,
                &resolve_command(options, date),
            )?;
            held_day = Some(date);
        } else if matches!(report.result, "APPLIED" | "NO_CHANGE") {
            release_hold(&options.archive, date)?;
        }
        write_daily(&report, Some(&options.daily_dir))?;
        reports.push(report);
        if stop {
            if derived_hold {
                // The days the archive did not keep while this day's copy was protected.
                for later in folders.iter().copied().filter(|d| *d > date) {
                    let Some(why) = copy_held(&options.archive, later)? else {
                        break;
                    };
                    let (_, skipped_days) =
                        judged_before(&folders, Some(options.daily_dir.as_path()), later)?;
                    let report = skipped(later, DIRECTORY_COPY_HELD, why, skipped_days);
                    write_daily(&report, Some(&options.daily_dir))?;
                    reports.push(report);
                }
            }
            break;
        }
    }
    if held_day.is_none() {
        match read_hold(&options.archive) {
            Hold::Unreadable(why) => {
                // Healed here: no day is held now (the archive kept the copy meanwhile).
                tracing::warn!(%why, "us-daily: unreadable hold marker removed — no day is held");
                remove_hold(&options.archive)?;
            }
            Hold::Day(_) => {
                // Resolved since (a one-shot that did not reach its own release): released.
                if let Some(taken) = last_taken_day(&options.lake_root, &options.daily_dir)? {
                    release_hold(&options.archive, taken)?;
                }
            }
            Hold::Absent => {}
        }
    }
    Ok(reports)
}

/// One nanosecond after the newest `ingested_at_ns` the ledger holds (0 when empty).
pub fn ingestion_floor(master: &SymbolMaster) -> i64 {
    master
        .events()
        .iter()
        .map(|e| e.pit().ingested_at_ns())
        .max()
        .map_or(0, |n| n.saturating_add(1))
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
