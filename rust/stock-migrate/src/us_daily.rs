//! `symbols us-daily` — the US symbol master's day-to-day changes after the
//! bootstrap (`plan/DAT.md` DAT-30 P4).
//!
//! Baseline: the ledger's **open** US listing windows. Today: the archived
//! universe documents of one US/Eastern day (`archive_us_identity`, the same
//! filtered `us_universe_master` + `us_etp_master` the bootstrap read — so the
//! rule is the bootstrap's), with SEC `company_tickers.json` for CIK pairing,
//! optionally the Massive delisted list for dates, and optionally an evidence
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
//!   (`nasdaqlisted`/`otherlisted` of the same day) → **kept open**: the roster
//!   is a filtered universe (its filter revision moves — 10-06's
//!   `common_stock_name_markers.v4` left out 930 names the bootstrap held), so
//!   leaving it is not leaving the exchange. Listed as `still_listed`; a Massive
//!   `delisted_utc` for it is recorded as a disagreement, never used.
//! * `T` gone from the roster **and** the directory with no positive evidence
//!   (no filing, no Massive `delisted_utc`, no CIK pairing) → closed only when
//!   the previous archived day's directory lacked it too (two consecutive
//!   archived days, dated at the first) — one day's absence is
//!   `pending_absence`, never a close (lead 2026-10-08: a one-day directory
//!   glitch must not close a live listing).
//! * `T` gone today → closed at Massive's `delisted_utc` when it has one, else
//!   at the first archived day it is absent (marked approx unless the previous
//!   archived day is the previous weekday). If its CIK names exactly one new
//!   ticker today (SEC `company_tickers`), that ticker continues the **same
//!   id** from the same instant (`RENAMED`); several → `UNRESOLVED`, listed.
//!
//! A ticker listed today that the ledger does not hold open and nothing
//! paired gets a new id (`LISTED`, with its class), from today.
//!
//! Closing a window restates its record key with `valid_to` and the next
//! revision — committed rows stay, nothing is superseded. Edges are 00:00
//! America/New_York; clocks occurred = available = the edge, ingested = the
//! run's `--ingested-at` (the archive's newest receipt).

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
use crate::retention::ApprovalToken;

/// Contract name of the report.
pub const REPORT_SCHEMA: &str = "symbols_us_daily_report.v1";
/// File the report is written to.
pub const REPORT_FILE: &str = "symbols_us_daily_report.v1.json";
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
    /// The previous archived date (for exactness), if any.
    pub previous: Option<NaiveDate>,
    /// Today's listings: ticker → (venue, class).
    pub listed: BTreeMap<String, (Venue, InstrumentClass)>,
    /// Today's SEC ticker → CIK (10 digits).
    pub cik_today: BTreeMap<String, String>,
    /// The previous day's SEC ticker → CIK.
    pub cik_before: BTreeMap<String, String>,
    /// Massive delisted list: ticker → first day not traded.
    pub delisted: BTreeMap<String, NaiveDate>,
    /// Filing-sourced changes.
    pub evidence: Vec<Evidence>,
    /// The day's exchange directory symbols ([`directory_key`] spelling); empty = not known
    /// (then a roster absence alone closes — only fixtures; [`load_day`] requires it).
    pub directory: BTreeSet<String>,
    /// The previous archived day's directory symbols (empty = no such day with a directory).
    pub previous_directory: BTreeSet<String>,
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
            }
            None if !day.directory.is_empty() && day.directory.contains(&directory_key(ticker)) => {
                if let Some(d) = day.delisted.get(ticker) {
                    report.disagreements.push(format!(
                        "{ticker} {instrument}: Massive delisted_utc says {d}, the exchange directory still lists it — kept open"
                    ));
                }
                report.still_listed.push(format!("{ticker} {instrument}"));
            }
            None => {
                let (at, mark) = match day.delisted.get(ticker) {
                    Some(d) => (et_midnight(*d)?, format!("massive:{d}")),
                    None => (
                        today,
                        if exact_day {
                            "day".to_string()
                        } else {
                            "approx".to_string()
                        },
                    ),
                };
                // No positive evidence (Massive date): absence alone closes only after two archived
                // directory days, dated at the first of them.
                let census = !day.directory.is_empty();
                let positive = day.delisted.contains_key(ticker);
                let absent_before = !day.previous_directory.is_empty()
                    && !day.previous_directory.contains(&directory_key(ticker));
                let pending = census && !positive && !absent_before;
                let (at, mark) = match day.previous {
                    Some(prev) if census && !positive && absent_before => {
                        (et_midnight(prev)?, format!("absent:{prev}+{}", day.date))
                    }
                    _ => (at, mark),
                };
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
    /// Lake root.
    pub lake_root: PathBuf,
    /// Commit.
    pub apply: bool,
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

/// The exchange directory symbols of one archived day folder ([`directory_key`] spelling), or
/// `None` when either file is missing.
fn directories(folder: &Path) -> Result<Option<BTreeSet<String>>, MigrateError> {
    let mut out = BTreeSet::new();
    for name in ["nasdaqlisted.txt.gz", "otherlisted.txt.gz"] {
        let path = folder.join(name);
        if !path.is_file() {
            return Ok(None);
        }
        let text = String::from_utf8(gunzip(&path)?)
            .map_err(|e| MigrateError::invalid("archive", e.to_string()))?;
        for line in text.lines().skip(1) {
            if line.starts_with("File Creation Time") {
                continue;
            }
            if let Some(symbol) = line.split('|').next().filter(|s| !s.trim().is_empty()) {
                out.insert(directory_key(symbol));
            }
        }
    }
    Ok(Some(out))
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
    let previous = days.iter().rev().find(|d| **d < date).copied();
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
    let directory = directories(&folder)?.ok_or_else(|| {
        MigrateError::invalid(
            "archive",
            format!(
                "{}: no nasdaqlisted/otherlisted — without the exchange directory a roster absence is not a delisting",
                folder.display()
            ),
        )
    })?;
    let previous_directory = match previous {
        Some(p) => directories(&options.archive.join(format!("date={p}")))?.unwrap_or_default(),
        None => BTreeSet::new(),
    };
    let mut day = Day {
        date,
        previous,
        listed,
        directory,
        previous_directory,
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
    Ok(day)
}

/// Loads, derives and on `apply` commits.
pub fn run(options: &Options, approval: Option<&ApprovalToken>) -> Result<Report, MigrateError> {
    let mut day = load_day(options)?;
    let master = crate::symbols::load_master(&options.lake_root, MarketId::Us)?;
    // The ledger is append-only in ingestion order: what it takes in now cannot sort before what
    // it already holds (10-08: the 10-06 archive's receipt, 10-06 22:40Z, preceded the history's
    // 10-07 rows and the commit refused). Floor at the newest committed instant + 1 ns.
    day.ingested_at_ns = day.ingested_at_ns.max(ingestion_floor(&master));
    let (events, mut report) = derive(&day, &master)?;
    if !options.apply || events.is_empty() {
        return Ok(report);
    }
    let approval = approval.ok_or_else(|| MigrateError::ApprovalRefused {
        reason: "writing US daily changes into the symbol master needs --approval-file <path>"
            .to_string(),
    })?;
    tracing::info!(approval = %approval.line, events = events.len(), sha = %report.events_sha256, "committing US daily changes");
    let mut for_period: Vec<ListingEvent> = master.events().to_vec();
    for_period.extend(events);
    let expected_prev = arrow_io::current_generation(&options.lake_root, MarketId::Us, PERIOD)
        .map_err(|e| MigrateError::invalid("generation", e.to_string()))?
        .unwrap_or(0);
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
    Ok(report)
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
