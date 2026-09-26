//! `chart_series/<MARKET>_<SYMBOL>_1d.json` → `bars.v1` Parquet.
//!
//! # The four decisions this converter makes, and where each comes from
//!
//! | field | rule | source |
//! |---|---|---|
//! | `instrument_id` | the file's `symbol`, verbatim — unless `--symbol-master` is given, in which case the symbol resolves through the ledger and an unresolved one is a `SKIPPED` file | the only production producer of an `InstrumentId` today is `stock-provider/src/kis/frame.rs:1029`, which passes the raw KRX code through. `stock_domain::instrument::InstrumentId` enforces *non-blank* and nothing else, so a `KRX:` prefix would be this crate inventing a format. |
//! | `market` | `MarketId::from_code(file.market)`, cross-checked against the file name | `stock_domain::market` |
//! | `ts_ns` | the instant the exchange session **opens** on that trading date | `bars_schema` does not declare a label; the project's only bar-labelling contract is `stock_data::resample::BarLabel::Start` ("bucket start … the Python original's behaviour"), and `IMP-50-DATA.md` §13 bans stamping a date-only datum at midnight. The boundary itself is never written here: it is `KR_CONTINUOUS_OPEN` / `US_REGULAR_OPEN` from the S8 B session table. |
//! | `pit_available_at_ns` | the file's `as_of` | when the snapshot became knowable to this system; absent `as_of` is a `SKIPPED` file, never a guessed stamp |
//!
//! # Incomplete sessions
//!
//! `as_of` is one instant for the whole file, and a snapshot taken while (or
//! before) a trading date's session ran holds that date's bar unfinished — the
//! legacy US cache (`US_AS_OF`) is refreshed intraday. A bar whose `as_of`
//! precedes its own session's completion ([`session_close_ns`]: KR 15:30, US
//! 16:00 or the NYSE rule's 13:00 early close) is **not** a completed `D1` bar:
//! it is never written, and the file's report line counts it
//! (`incomplete_sessions`, with its dates) as `INCOMPLETE_SESSION`. The file's
//! price scale is still recovered over every bar of the range, so dropping one
//! does not re-scale the rest. A file whose every bar is incomplete is
//! `SKIPPED`.
//!
//! # Prices
//!
//! The legacy JSON stores prices as `f64`. The canonical schema stores integer
//! ticks plus a `price_scale`, so the converter has to recover the scale the
//! source rounded to. It takes the **smallest** scale that reproduces each value
//! within [`PRICE_TOLERANCE`], keeps the largest such scale over the whole file,
//! and refuses the file if that exceeds [`MAX_PRICE_SCALE`]. Every raw value is
//! then converted back and compared: a value that does not round-trip is a
//! `SKIPPED` file. Nothing is rounded into the contract.
//!
//! # Partitions
//!
//! One `D1` partition is one **month** — `stock_domain::lake::bars_period`
//! decides the grain and this crate never truncates a date itself. Rows of every
//! instrument and every trading date of that month go into a single generation,
//! so the converter groups by `(market, period)` and the report names the period
//! plus the number of dates in it.
//!
//! # Identity
//!
//! The legacy `symbol` is a raw KRX/US ticker, and tickers get reused and
//! renamed. With `--symbol-master <lake-root>` every bar resolves through
//! `stock-symbol` at **its own** `ts_ns`, so a row is attributed to the security
//! that actually printed it. A symbol the ledger cannot resolve at some date in
//! the file makes the whole file a `SKIPPED` — never a canonical row under a
//! guessed id (GPT-PROPOSAL-0003 §5-3: *"historical migration cannot emit
//! canonical rows for ambiguous symbol mapping"*). Without the flag the raw
//! symbol stays the id, which is what every generation on disk holds today, and
//! the generation's lineage says which of the two it is.
//!
//! # Idempotency
//!
//! One partition is one `commit_partition` call. On a re-run the converter reads
//! `CURRENT`, passes `expected_prev = current - 1`, and the lake's own retry path
//! verifies the committed generation byte for byte — same bytes and same
//! `source_revisions` returns the *existing* generation, anything else is
//! refused as `RetryContentMismatch` / `RetryProvenanceMismatch`. The generation
//! number therefore does not move on a re-run, and a partition is never appended
//! to blindly.
//!
//! # Superseding a generation (`--supersede`)
//!
//! A generation committed before the incomplete-session rule still holds those
//! bars, and the retry rule refuses the corrected plan. With
//! [`BarsOptions::supersede`] a partition whose committed generation differs
//! from the plan is compared row by row: when the committed rows are **exactly**
//! the planned rows plus the rows this run dropped as `INCOMPLETE_SESSION` —
//! every other row equal in every column, the lineage equal but for the
//! revisions of files whose only rows there were dropped — the plan is
//! committed as the **next** generation (`expected_prev` = the current one), and
//! the report names both (`superseded_generation`, `generation`). Any other
//! difference is a `MISMATCH` and nothing is written. The superseded generation
//! stays on disk for the lake's own retention; nothing here deletes a file. A
//! partition that already equals the plan takes the ordinary retry path. A dry
//! run performs the same comparison and reports what `--apply` would do.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use arrow::array::{Int64Array, RecordBatch, StringArray, UInt8Array, UInt32Array};
use arrow::datatypes::Schema;
use chrono::{DateTime, Datelike, NaiveDate, TimeZone};
use serde::{Deserialize, Serialize};
use stock_data::bar::Bar;
use stock_data::calendar::session::{
    KR_CONTINUOUS_OPEN, LocalMinute, US_REGULAR_OPEN, market_tz, session_complete_minute,
};
use stock_data::calendar::us_early_close_days;
use stock_domain::arrow_schema::{Timeframe, bars_schema};
use stock_domain::instrument::InstrumentId;
use stock_domain::market::MarketId;
use stock_domain::numeric::Fixed;
use stock_domain::quality::Quality;
use stock_feed::IdScheme;
use stock_lake::commit::{CommitRequest, commit_partition};
use stock_lake::reader::{Verify, read_manifest_at, read_partition};
use stock_lake::{layout, schema};
use stock_symbol::master::SymbolMaster;
use stock_symbol::resolver::{Resolution, ResolveQuery, Resolver};

use crate::error::MigrateError;

/// Contract name of the report document.
///
/// v2 made one partition one **month** (`stock_domain::lake::bars_period`), so
/// `partitions[].date` became `period` + `dates`. v3 adds `id_scheme` and
/// `files[].instrument_id`: with `--symbol-master` the row's `instrument_id` is
/// no longer the file's `symbol`, and a reader that assumed the two were the
/// same has to be told rather than left to misread an opaque id as a ticker.
/// v4 adds the incomplete-session counts (`files[].incomplete_sessions`,
/// `files[].incomplete_dates`, `partitions[].incomplete_sessions`,
/// `incomplete_sessions`) and `partitions[].superseded_generation`.
pub const REPORT_SCHEMA: &str = "bars_migration_report.v4";
/// File name [`write_report`] writes.
pub const REPORT_FILE: &str = "bars_migration_report.v4.json";
/// The report's name for a bar dropped because its snapshot precedes its own
/// session's completion (module doc, "Incomplete sessions").
pub const INCOMPLETE_SESSION: &str = "INCOMPLETE_SESSION";
/// Lake dataset written.
pub const DATASET: &str = "bars";
/// Directory of the legacy daily chart cache, relative to the observe root.
pub const CHART_SERIES_DIR: &str = "chart_series";
/// Suffix of the files this converter reads. `by_id/` revision copies are not
/// matched by it, because they are a subdirectory, not a suffix.
pub const DAILY_SUFFIX: &str = "_1d.json";
/// `schema_version` the legacy documents must declare.
pub const SOURCE_SCHEMA: &str = "chart_series.v1";
/// `interval` the legacy documents must declare.
pub const SOURCE_INTERVAL: &str = "1d";
/// Prefix of every `source_revisions` entry, so lineage names the legacy store.
pub const SOURCE_REVISION_PREFIX: &str = "legacy-chart-series:";
/// Commit key — the bar identity of `IMP-50-DATA.md` §8 that lives in the row.
/// Market and timeframe are in the partition path.
pub const KEY_COLUMNS: [&str; 3] = ["instrument_id", "ts_ns", "revision"];
/// Deepest decimal scale accepted from the legacy `f64` prices.
pub const MAX_PRICE_SCALE: u8 = 4;
/// Scales probed before declaring a value unrepresentable. Wider than
/// [`MAX_PRICE_SCALE`] so the report can say *how* deep the file actually was.
pub const PROBE_PRICE_SCALE: u8 = 9;
/// Relative tolerance of the price round trip.
pub const PRICE_TOLERANCE: f64 = 1e-9;
/// Revision of every migrated bar: these are the original prints, not a late
/// re-issue.
pub const REVISION: u32 = 0;
/// Provider identity a `--symbol-master` lookup is made under.
///
/// The legacy chart cache was built from KIS responses, so its tickers are KIS
/// naming and the ledger has to be asked under the same provider the bootstrap
/// registered (`stock_migrate::symbols::DEFAULT_PROVIDER_ID`).
pub const SYMBOL_PROVIDER_ID: &str = crate::symbols::DEFAULT_PROVIDER_ID;

// ── source document ─────────────────────────────────────────────────────────

/// The legacy `chart_series.v1` document.
///
/// `deny_unknown_fields` on purpose: a producer that added a field changed the
/// contract, and the honest answer is a loud `SKIPPED` on every file rather than
/// a conversion that quietly ignores the new column.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ChartSeriesDoc {
    schema_version: String,
    bar_set_id: String,
    symbol: String,
    market: String,
    interval: String,
    adjusted: bool,
    timezone: String,
    session: String,
    source: String,
    #[serde(default)]
    as_of: Option<String>,
    #[serde(default)]
    gap_count: Option<i64>,
    bars: Vec<ChartBarDoc>,
}

/// One legacy bar row.
#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ChartBarDoc {
    #[serde(with = "iso_date")]
    date: NaiveDate,
    open: f64,
    high: f64,
    low: f64,
    close: f64,
    volume: f64,
}

mod iso_date {
    use chrono::NaiveDate;
    use serde::{Deserialize, Deserializer};

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<NaiveDate, D::Error> {
        let raw = String::deserialize(d)?;
        NaiveDate::parse_from_str(&raw, "%Y-%m-%d").map_err(serde::de::Error::custom)
    }
}

// ── report ──────────────────────────────────────────────────────────────────

/// Outcome of one legacy file.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize)]
pub enum FileStatus {
    /// Converted; its rows are in a committed or planned partition.
    #[serde(rename = "OK")]
    Ok,
    /// Not converted. `reason` says why; the rows are not in the lake.
    #[serde(rename = "SKIPPED")]
    Skipped,
}

/// Outcome of one partition.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize)]
pub enum PartitionStatus {
    /// Dry run: rows built and validated, nothing written.
    #[serde(rename = "PLANNED")]
    Planned,
    /// Committed and read back; every row matches the source.
    #[serde(rename = "VERIFIED")]
    Verified,
    /// Committed but the read-back does not match the source, or the lake
    /// refused the commit. The run's exit code is non-zero.
    #[serde(rename = "MISMATCH")]
    Mismatch,
}

/// One legacy file in the report.
#[derive(Clone, Debug, Serialize)]
pub struct FileReport {
    /// Path relative to the observe root.
    pub path: String,
    /// Converted or skipped.
    pub status: FileStatus,
    /// Skip reason; `None` only for [`FileStatus::Ok`].
    pub reason: Option<String>,
    /// `symbol` as the document declares it, when it parsed.
    pub symbol: Option<String>,
    /// Id the rows were written under. Equal to `symbol` on the raw scheme, the
    /// canonical opaque id when `--symbol-master` resolved it, and `None` on a
    /// `SKIPPED` file.
    pub instrument_id: Option<String>,
    /// `market` as the document declares it, when it parsed.
    pub market: Option<String>,
    /// `bar_set_id`, which becomes the `source_revisions` entry.
    pub bar_set_id: Option<String>,
    /// Rows accepted from this file (after `--since`, less the incomplete
    /// sessions).
    pub bars: u64,
    /// Bars of the range dropped as [`INCOMPLETE_SESSION`]: the file's `as_of`
    /// precedes their session's completion.
    pub incomplete_sessions: u64,
    /// Their trading dates.
    pub incomplete_dates: Vec<String>,
    /// Decimal scale recovered from the file's prices.
    pub price_scale: Option<u8>,
    /// `HEALTHY` / `DEGRADED`, from `gap_count`.
    pub quality: Option<String>,
    /// `gap_count` as found; `null` in the source means "unknown", which is not
    /// `0` and therefore not `HEALTHY`.
    pub gap_count: Option<i64>,
    /// `pit_available_at_ns` taken from `as_of`.
    pub pit_available_at_ns: Option<i64>,
    /// `session` the document declares (`KRX_REGULAR`, `US_AS_OF`, …).
    ///
    /// Provenance, not a filter: it records whether the daily bar came from the
    /// exchange's regular-session close or from an as-of snapshot, which the
    /// `bars.v1` schema has no column for and a later audit will want.
    pub session: Option<String>,
}

/// One partition in the report.
#[derive(Clone, Debug, Serialize)]
pub struct PartitionReport {
    /// Partition below the dataset, e.g. `market=KR/tf=D1/period=2026-09`.
    pub partition: String,
    /// Market code.
    pub market: String,
    /// Period the partition owns, `YYYY-MM` for `D1`.
    pub period: String,
    /// Distinct trading dates inside it. A `D1` partition is a month, so one
    /// partition carries many dates and the count is the only place the report
    /// still says how many.
    pub dates: u64,
    /// Rows built for it.
    pub rows: u64,
    /// Rows of this period dropped as [`INCOMPLETE_SESSION`].
    pub incomplete_sessions: u64,
    /// Distinct instruments in it.
    pub instruments: u64,
    /// Lineage, sorted.
    pub source_revisions: Vec<String>,
    /// What happened.
    pub status: PartitionStatus,
    /// Committed generation; `None` on a dry run.
    pub generation: Option<u64>,
    /// The generation `--supersede` replaced (or, on a dry run, would replace).
    pub superseded_generation: Option<u64>,
    /// Bytes of the committed generation.
    pub bytes: Option<u64>,
    /// Failure detail for [`PartitionStatus::Mismatch`].
    pub detail: Option<String>,
}

/// The migration report.
#[derive(Clone, Debug, Serialize)]
pub struct BarsReport {
    /// Contract name, [`REPORT_SCHEMA`].
    pub schema_version: &'static str,
    /// Observe root that was read.
    pub observe_root: String,
    /// Lake root that was (or would be) written.
    pub lake_root: String,
    /// Symbol-master lake root used to resolve the legacy tickers, when given.
    pub symbol_master: Option<String>,
    /// `raw` or `canonical` — how the committed rows spell `instrument_id`.
    pub id_scheme: String,
    /// False only when `--apply` was given.
    pub dry_run: bool,
    /// Market filter, if any.
    pub market_filter: Option<String>,
    /// `--since` filter, if any.
    pub since: Option<String>,
    /// `--limit` filter, if any.
    pub limit: Option<usize>,
    /// Files considered, sorted by path.
    pub files: Vec<FileReport>,
    /// Partitions built, sorted by partition path.
    pub partitions: Vec<PartitionReport>,
    /// Files with [`FileStatus::Ok`].
    pub files_ok: u64,
    /// Files with [`FileStatus::Skipped`].
    pub files_skipped: u64,
    /// Rows across every partition.
    pub rows_total: u64,
    /// Partitions with [`PartitionStatus::Mismatch`]. Non-zero means the caller
    /// must exit non-zero.
    pub mismatches: u64,
    /// Files skipped because the symbol master would not attribute them.
    pub unresolved_files: u64,
    /// Bars dropped as [`INCOMPLETE_SESSION`] across every file.
    pub incomplete_sessions: u64,
    /// Whether `--supersede` was given.
    pub supersede: bool,
}

impl BarsReport {
    /// True when the run proved every committed row against its source.
    pub fn is_clean(&self) -> bool {
        self.mismatches == 0
    }
}

/// What to convert and whether to write.
#[derive(Clone, Debug)]
pub struct BarsOptions {
    /// `data/observe` (or a copy of it).
    pub observe_root: PathBuf,
    /// Lake root, e.g. `data/lake/canonical`.
    pub lake_root: PathBuf,
    /// `false` = dry run (the default): parse, validate, plan, write nothing.
    pub apply: bool,
    /// Only this market's files.
    pub market: Option<MarketId>,
    /// Drop bars before this trading date.
    pub since: Option<NaiveDate>,
    /// Stop after this many files (applied after the market filter, in path
    /// order).
    pub limit: Option<usize>,
    /// Symbol-master lake root. `None` (the default) keeps the raw ticker as
    /// the `instrument_id`, exactly as every committed generation holds it.
    pub symbol_master: Option<PathBuf>,
    /// Provider the ledger is asked under.
    pub symbol_provider: String,
    /// `--supersede` (module doc): replace a committed generation that differs
    /// from the plan by exactly the dropped incomplete sessions.
    pub supersede: bool,
}

impl BarsOptions {
    /// Dry-run options for a root pair.
    pub fn new(observe_root: &Path, lake_root: &Path) -> BarsOptions {
        BarsOptions {
            observe_root: observe_root.to_path_buf(),
            lake_root: lake_root.to_path_buf(),
            apply: false,
            market: None,
            since: None,
            limit: None,
            symbol_master: None,
            symbol_provider: SYMBOL_PROVIDER_ID.to_string(),
            supersede: false,
        }
    }

    /// How the committed rows spell `instrument_id`.
    ///
    /// Derived from the resolver rather than configured separately: a second
    /// switch could disagree with the thing that actually rewrites the ids.
    pub fn id_scheme(&self) -> IdScheme {
        match self.symbol_master {
            Some(_) => IdScheme::Canonical,
            None => IdScheme::Raw,
        }
    }
}

// ── conversion ──────────────────────────────────────────────────────────────

/// One canonical row, before it becomes Arrow.
#[derive(Clone, Debug)]
struct BarRow {
    instrument_id: String,
    market: MarketId,
    /// Trading date; decides the partition, and `ts_ns` is its session open.
    date: NaiveDate,
    ts_ns: i64,
    open: i64,
    high: i64,
    low: i64,
    close: i64,
    price_scale: u8,
    volume: i64,
    pit_available_at_ns: i64,
    quality: Quality,
    source_id: String,
}

/// Rows accumulating for one partition.
///
/// Keyed on the market **code** and the period label rather than on [`MarketId`]
/// and a date: the domain enum is deliberately not `Ord` (its variants have no
/// ranking), and a `BTreeMap` is what keeps the partition order — and therefore
/// the report — deterministic. `YYYY-MM` sorts chronologically as a string.
struct PartitionBuild {
    market: MarketId,
    /// `2026-09`, from [`stock_domain::lake::bars_period`].
    period: String,
    /// Any trading date of the period. Every date of one period maps to the
    /// same partition, so the path does not depend on which one this is; it is
    /// kept so the path is still built by `bars_partition` rather than
    /// assembled from the label here.
    anchor_date: NaiveDate,
    /// Every distinct trading date that landed in this period, for the report.
    dates: BTreeSet<NaiveDate>,
    rows: Vec<BarRow>,
    source_revisions: BTreeSet<String>,
    /// Rows of this period the run dropped as [`INCOMPLETE_SESSION`], with the
    /// revision of the file each came from.
    incomplete: Vec<(BarRow, String)>,
}

/// Runs the conversion and returns the report.
///
/// The report is the product even when files are skipped; only a failure that
/// makes the whole question unanswerable (unreadable root, lake IO error) comes
/// back as `Err`.
pub fn run(options: &BarsOptions) -> Result<BarsReport, MigrateError> {
    let dir = options.observe_root.join(CHART_SERIES_DIR);
    let mut files = Vec::new();
    for (name, path) in crate::sorted_dir(&dir)? {
        if !name.ends_with(DAILY_SUFFIX) {
            continue;
        }
        if let Some(market) = options.market
            && !name.starts_with(&format!("{}_", market.code()))
        {
            continue;
        }
        files.push((format!("{CHART_SERIES_DIR}/{name}"), path));
    }
    if let Some(limit) = options.limit {
        files.truncate(limit);
    }

    // One ledger load per market that actually has files: the master is a pure
    // fold over committed events, so re-reading it per file would only add I/O
    // — and demanding a ledger for a market this run has no files for would be
    // a refusal with nothing behind it.
    let mut masters: BTreeMap<&'static str, SymbolMaster> = BTreeMap::new();
    if let Some(root) = &options.symbol_master {
        for market in [MarketId::Kr, MarketId::Us] {
            let prefix = format!("{CHART_SERIES_DIR}/{}_", market.code());
            if files.iter().any(|(rel, _)| rel.starts_with(&prefix)) {
                masters.insert(market.code(), crate::symbols::load_master(root, market)?);
            }
        }
    }

    let mut file_reports = Vec::with_capacity(files.len());
    let mut partitions: BTreeMap<(&'static str, String), PartitionBuild> = BTreeMap::new();
    let mut claimed: BTreeMap<(&'static str, String), String> = BTreeMap::new();

    for (rel_path, path) in &files {
        match convert_file(path, rel_path, options, &masters, &mut claimed) {
            Ok(converted) => {
                let complete = converted.rows.into_iter().map(|row| (row, true));
                let dropped = converted.incomplete.into_iter().map(|row| (row, false));
                for (row, is_complete) in complete.chain(dropped) {
                    // The period, not the date, is the partition. `bars_period`
                    // is the only truncation authority — a `&date[..7]` here
                    // would be a second one.
                    let period =
                        stock_domain::lake::bars_period(Timeframe::D1, &row.date.to_string())?
                            .label;
                    let entry = partitions
                        .entry((row.market.code(), period.clone()))
                        .or_insert_with(|| PartitionBuild {
                            market: row.market,
                            period,
                            anchor_date: row.date,
                            dates: BTreeSet::new(),
                            rows: Vec::new(),
                            source_revisions: BTreeSet::new(),
                            incomplete: Vec::new(),
                        });
                    if is_complete {
                        entry
                            .source_revisions
                            .insert(converted.source_revision.clone());
                        entry.dates.insert(row.date);
                        entry.rows.push(row);
                    } else {
                        entry
                            .incomplete
                            .push((row, converted.source_revision.clone()));
                    }
                }
                file_reports.push(converted.report);
            }
            Err(report) => file_reports.push(*report),
        }
    }

    let mut partition_reports = Vec::with_capacity(partitions.len());
    let mut rows_total = 0_u64;
    let mut mismatches = 0_u64;
    for (_, mut build) in partitions {
        build.rows.sort_by(|left, right| {
            (&left.instrument_id, left.ts_ns).cmp(&(&right.instrument_id, right.ts_ns))
        });
        rows_total += build.rows.len() as u64;
        let Some(report) = commit_one(&build, options)? else {
            continue;
        };
        if report.status == PartitionStatus::Mismatch {
            mismatches += 1;
        }
        partition_reports.push(report);
    }

    let files_ok = file_reports
        .iter()
        .filter(|file| file.status == FileStatus::Ok)
        .count() as u64;
    let unresolved_files = file_reports
        .iter()
        .filter(|file| {
            file.reason
                .as_deref()
                .is_some_and(|reason| reason.starts_with(UNRESOLVED_PREFIX))
        })
        .count() as u64;
    let incomplete_sessions = file_reports
        .iter()
        .map(|file| file.incomplete_sessions)
        .sum();
    Ok(BarsReport {
        schema_version: REPORT_SCHEMA,
        observe_root: options.observe_root.display().to_string(),
        lake_root: options.lake_root.display().to_string(),
        symbol_master: options
            .symbol_master
            .as_ref()
            .map(|root| root.display().to_string()),
        id_scheme: options.id_scheme().code().to_string(),
        dry_run: !options.apply,
        market_filter: options.market.map(|market| market.code().to_string()),
        since: options.since.map(|date| date.to_string()),
        limit: options.limit,
        files_skipped: file_reports.len() as u64 - files_ok,
        files_ok,
        files: file_reports,
        partitions: partition_reports,
        rows_total,
        mismatches,
        unresolved_files,
        incomplete_sessions,
        supersede: options.supersede,
    })
}

/// Prefix of every skip reason the symbol master caused. The report counts them
/// separately from a malformed document: one is missing identity, the other is
/// a broken file, and an operator fixes them in different places.
pub const UNRESOLVED_PREFIX: &str = "symbol master: ";

/// A converted file: its rows, its lineage entry and its report line.
struct Converted {
    rows: Vec<BarRow>,
    /// Bars dropped as [`INCOMPLETE_SESSION`], under the same identity.
    incomplete: Vec<BarRow>,
    source_revision: String,
    report: FileReport,
}

/// Skip helper: builds the `SKIPPED` report line for a file.
fn skipped(path: &str, reason: impl Into<String>, doc: Option<&ChartSeriesDoc>) -> Box<FileReport> {
    Box::new(FileReport {
        path: path.to_string(),
        status: FileStatus::Skipped,
        reason: Some(reason.into()),
        symbol: doc.map(|doc| doc.symbol.clone()),
        instrument_id: None,
        market: doc.map(|doc| doc.market.clone()),
        bar_set_id: doc.map(|doc| doc.bar_set_id.clone()),
        bars: 0,
        incomplete_sessions: 0,
        incomplete_dates: Vec::new(),
        price_scale: None,
        quality: None,
        gap_count: doc.and_then(|doc| doc.gap_count),
        pit_available_at_ns: None,
        session: doc.map(|doc| doc.session.clone()),
    })
}

fn convert_file(
    path: &Path,
    rel_path: &str,
    options: &BarsOptions,
    masters: &BTreeMap<&'static str, SymbolMaster>,
    claimed: &mut BTreeMap<(&'static str, String), String>,
) -> Result<Converted, Box<FileReport>> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(err) => return Err(skipped(rel_path, format!("unreadable: {err}"), None)),
    };
    let doc: ChartSeriesDoc = match serde_json::from_str(&text) {
        Ok(doc) => doc,
        Err(err) => return Err(skipped(rel_path, format!("invalid JSON: {err}"), None)),
    };

    if doc.schema_version != SOURCE_SCHEMA {
        let reason = format!(
            "schema_version is {:?}, expected {SOURCE_SCHEMA:?}",
            doc.schema_version
        );
        return Err(skipped(rel_path, reason, Some(&doc)));
    }
    if doc.interval != SOURCE_INTERVAL {
        let reason = format!(
            "interval is {:?}, expected {SOURCE_INTERVAL:?}",
            doc.interval
        );
        return Err(skipped(rel_path, reason, Some(&doc)));
    }
    let market = match MarketId::from_code(&doc.market) {
        Ok(market) => market,
        Err(err) => return Err(skipped(rel_path, err.to_string(), Some(&doc))),
    };
    // The file name is the other statement of the same fact; disagreement means
    // one of the two is wrong and neither may be preferred silently.
    let expected_name = format!(
        "{CHART_SERIES_DIR}/{}_{}{DAILY_SUFFIX}",
        market.code(),
        doc.symbol
    );
    if rel_path != expected_name {
        let reason = format!("file name disagrees with its content (expected {expected_name})");
        return Err(skipped(rel_path, reason, Some(&doc)));
    }
    // Two price meanings cannot share a partition: `bars.v1` has no adjustment
    // column, so a raw-price file next to a split-adjusted one would be
    // indistinguishable to every later reader.
    if !doc.adjusted {
        return Err(skipped(
            rel_path,
            "adjusted is false; bars.v1 has no column to separate raw from adjusted prices",
            Some(&doc),
        ));
    }
    // The document's own timezone is the third statement of the market (after
    // the file name and the `market` field). A disagreement means the session
    // open this converter stamps would be the wrong instant.
    let expected_tz = market_tz(market).name();
    if doc.timezone != expected_tz {
        let reason = format!(
            "timezone is {:?}, but {} trades in {expected_tz}",
            doc.timezone, market
        );
        return Err(skipped(rel_path, reason, Some(&doc)));
    }
    let instrument_id = match InstrumentId::new(doc.symbol.clone()) {
        Ok(id) => id,
        Err(err) => return Err(skipped(rel_path, err.to_string(), Some(&doc))),
    };
    if doc.source.trim().is_empty() {
        return Err(skipped(rel_path, "source is blank", Some(&doc)));
    }
    let Some(as_of) = doc.as_of.as_deref() else {
        return Err(skipped(
            rel_path,
            "as_of is absent; pit_available_at_ns may not be invented",
            Some(&doc),
        ));
    };
    let pit_available_at_ns = match parse_rfc3339_ns(as_of) {
        Ok(ns) => ns,
        Err(reason) => return Err(skipped(rel_path, reason, Some(&doc))),
    };

    let selected: Vec<&ChartBarDoc> = doc
        .bars
        .iter()
        .filter(|bar| options.since.is_none_or(|since| bar.date >= since))
        .collect();
    if selected.is_empty() {
        return Err(skipped(rel_path, "no bars in range", Some(&doc)));
    }
    let mut seen_dates = BTreeSet::new();
    for bar in &selected {
        if !seen_dates.insert(bar.date) {
            let reason = format!("duplicate bar date {}", bar.date);
            return Err(skipped(rel_path, reason, Some(&doc)));
        }
    }

    let price_scale = match file_price_scale(&selected) {
        Ok(scale) => scale,
        Err(reason) => return Err(skipped(rel_path, reason, Some(&doc))),
    };
    // `gap_count == 0` is the only statement that supports HEALTHY. `null` is
    // "unknown", which is not zero.
    let quality = if doc.gap_count == Some(0) {
        Quality::Healthy
    } else {
        Quality::Degraded
    };

    let mut rows = Vec::with_capacity(selected.len());
    for bar in &selected {
        let row = match build_row(bar, price_scale, market, &doc, quality, pit_available_at_ns) {
            Ok(row) => row,
            Err(reason) => return Err(skipped(rel_path, reason, Some(&doc))),
        };
        rows.push(row);
    }

    // Identity last, because it needs the rows: the mapping is asked at each
    // bar's own instant, so a file that spans a rename still lands on the
    // security that printed it.
    let resolved = match masters.get(market.code()) {
        None => instrument_id.as_str().to_string(),
        Some(master) => match resolve_file(master, options, &doc.symbol, &rows) {
            Ok(id) => id,
            Err(reason) => return Err(skipped(rel_path, reason, Some(&doc))),
        },
    };
    for row in &mut rows {
        row.instrument_id.clone_from(&resolved);
    }

    // A bar the snapshot saw before its session completed is not a daily bar
    // (module doc, "Incomplete sessions").
    let mut incomplete = Vec::new();
    let mut complete = Vec::with_capacity(rows.len());
    for row in rows {
        let close = match session_close_ns(market, row.date) {
            Ok(close) => close,
            Err(reason) => return Err(skipped(rel_path, reason, Some(&doc))),
        };
        if row.pit_available_at_ns < close {
            incomplete.push(row);
        } else {
            complete.push(row);
        }
    }
    let rows = complete;
    let incomplete_dates: Vec<String> = incomplete.iter().map(|row| row.date.to_string()).collect();
    if rows.is_empty() {
        let reason = format!(
            "{INCOMPLETE_SESSION}: every bar in range ({}) precedes its session's completion at \
             as_of {as_of}",
            incomplete_dates.join(", ")
        );
        return Err(skipped(rel_path, reason, Some(&doc)));
    }

    // The duplicate check is on the **identity**, not on the file name: two
    // legacy files (an old ticker and its rename) legitimately resolve to one
    // instrument, and committing both would write the same bar twice.
    if let Some(first) = claimed.insert((market.code(), resolved.clone()), rel_path.to_string()) {
        let reason = format!("instrument already converted from {first}");
        return Err(skipped(rel_path, reason, Some(&doc)));
    }

    let report = FileReport {
        path: rel_path.to_string(),
        status: FileStatus::Ok,
        reason: None,
        symbol: Some(doc.symbol.clone()),
        instrument_id: Some(resolved),
        market: Some(doc.market.clone()),
        bar_set_id: Some(doc.bar_set_id.clone()),
        bars: rows.len() as u64,
        incomplete_sessions: incomplete.len() as u64,
        incomplete_dates,
        price_scale: Some(price_scale),
        quality: Some(quality.code().to_string()),
        gap_count: doc.gap_count,
        pit_available_at_ns: Some(pit_available_at_ns),
        session: Some(doc.session.clone()),
    };
    Ok(Converted {
        rows,
        incomplete,
        source_revision: format!("{SOURCE_REVISION_PREFIX}{}", doc.bar_set_id),
        report,
    })
}

/// The one canonical id every row of this file belongs to, or the skip reason.
///
/// Every bar is resolved at its **own** `ts_ns`, not at one instant for the
/// file: a ticker that changed hands mid-history would otherwise attribute the
/// whole file to whichever security happened to hold it on the day the resolver
/// was asked. Two different ids inside one file means the legacy document mixed
/// two securities under one ticker, and that is a skip, not a split — the
/// converter is an adapter, and deciding how to cut a legacy file in half is an
/// operator's call.
fn resolve_file(
    master: &SymbolMaster,
    options: &BarsOptions,
    symbol: &str,
    rows: &[BarRow],
) -> Result<String, String> {
    let mut found: BTreeSet<String> = BTreeSet::new();
    for row in rows {
        let query = ResolveQuery::any_venue(&options.symbol_provider, symbol, row.ts_ns);
        match master.resolve(&query) {
            Resolution::Resolved { instrument, .. } => {
                found.insert(instrument.as_str().to_string());
            }
            verdict => {
                return Err(format!("{UNRESOLVED_PREFIX}{}", verdict.reason(&query)));
            }
        }
    }
    let mut found: Vec<String> = found.into_iter().collect();
    match found.len() {
        1 => found
            .pop()
            .ok_or_else(|| format!("{UNRESOLVED_PREFIX}{symbol} lost its mapping between checks")),
        0 => Err(format!(
            "{UNRESOLVED_PREFIX}{symbol} has no bars left to resolve"
        )),
        _ => Err(format!(
            "{UNRESOLVED_PREFIX}{symbol} maps to {} instruments across this file ({}); one legacy \
             file may not be split across securities",
            found.len(),
            found.join(", ")
        )),
    }
}

fn build_row(
    bar: &ChartBarDoc,
    price_scale: u8,
    market: MarketId,
    doc: &ChartSeriesDoc,
    quality: Quality,
    pit_available_at_ns: i64,
) -> Result<BarRow, String> {
    let open =
        to_fixed(bar.open, price_scale).map_err(|err| format!("{} open: {err}", bar.date))?;
    let high =
        to_fixed(bar.high, price_scale).map_err(|err| format!("{} high: {err}", bar.date))?;
    let low = to_fixed(bar.low, price_scale).map_err(|err| format!("{} low: {err}", bar.date))?;
    let close =
        to_fixed(bar.close, price_scale).map_err(|err| format!("{} close: {err}", bar.date))?;
    let volume = to_count(bar.volume).map_err(|err| format!("{} volume: {err}", bar.date))?;
    // `Bar::new` owns the OHLC invariants; re-deriving them here would let the
    // two definitions drift.
    let checked = Bar::new(
        session_open_ns(market, bar.date).map_err(|err| format!("{}: {err}", bar.date))?,
        open,
        high,
        low,
        close,
        volume,
    )
    .map_err(|err| format!("{}: {err}", bar.date))?;
    Ok(BarRow {
        instrument_id: doc.symbol.clone(),
        market,
        date: bar.date,
        ts_ns: checked.ts_ns(),
        open: open.raw(),
        high: high.raw(),
        low: low.raw(),
        close: close.raw(),
        price_scale,
        volume,
        pit_available_at_ns,
        quality,
        source_id: doc.source.clone(),
    })
}

/// The instant the regular session opens on `date`, in UTC nanoseconds.
///
/// The wall-clock boundary is not written here: it is the S8 B session table's
/// own constant, so a change to a market's opening time moves one constant and
/// this converter follows. `single()` refuses an ambiguous or non-existent local
/// time instead of picking one — neither zone has a DST transition at its open,
/// so a `None` means the input is wrong, not that a choice has to be made.
pub fn session_open_ns(market: MarketId, date: NaiveDate) -> Result<i64, String> {
    let minute: LocalMinute = match market {
        MarketId::Kr => KR_CONTINUOUS_OPEN,
        MarketId::Us => US_REGULAR_OPEN,
    };
    local_instant_ns(market, date, minute)
}

/// The instant `date`'s regular session completes — when its daily bar is
/// final — in UTC nanoseconds: the session table's
/// `session_complete_minute` (KR 15:30; US 16:00, 13:00 on an NYSE early-close
/// day), the minute the runtime's `session_interval` ends a `D1` bar at.
pub fn session_close_ns(market: MarketId, date: NaiveDate) -> Result<i64, String> {
    let early = match market {
        MarketId::Kr => false,
        MarketId::Us => us_early_close_days(date.year())
            .map_err(|err| format!("{date}: {err}"))?
            .contains(&date),
    };
    local_instant_ns(market, date, session_complete_minute(market, early))
}

fn local_instant_ns(market: MarketId, date: NaiveDate, minute: LocalMinute) -> Result<i64, String> {
    let naive = date
        .and_hms_opt(u32::from(minute.hour()), u32::from(minute.minute()), 0)
        .ok_or_else(|| {
            format!(
                "{date} {:02}:{:02} is not a civil time",
                minute.hour(),
                minute.minute()
            )
        })?;
    let zoned = market_tz(market)
        .from_local_datetime(&naive)
        .single()
        .ok_or_else(|| format!("{naive} is ambiguous or does not exist in {market}"))?;
    zoned
        .timestamp_nanos_opt()
        .ok_or_else(|| format!("{naive} leaves the nanosecond range"))
}

/// Parses an RFC 3339 stamp into UTC nanoseconds.
fn parse_rfc3339_ns(raw: &str) -> Result<i64, String> {
    let parsed =
        DateTime::parse_from_rfc3339(raw).map_err(|err| format!("as_of {raw:?}: {err}"))?;
    parsed
        .timestamp_nanos_opt()
        .ok_or_else(|| format!("as_of {raw:?} leaves the nanosecond range"))
}

/// Smallest scale in `0..=PROBE_PRICE_SCALE` that reproduces `value`.
fn value_scale(value: f64) -> Option<u8> {
    (0..=PROBE_PRICE_SCALE).find(|scale| round_trips(value, *scale))
}

fn round_trips(value: f64, scale: u8) -> bool {
    let factor = 10_f64.powi(i32::from(scale));
    let raw = (value * factor).round();
    if !raw.is_finite() || raw.abs() > i64::MAX as f64 {
        return false;
    }
    let back = raw / factor;
    (back - value).abs() <= PRICE_TOLERANCE * value.abs().max(1.0)
}

/// The scale the whole file needs: the deepest any single price needs.
fn file_price_scale(bars: &[&ChartBarDoc]) -> Result<u8, String> {
    let mut scale = 0_u8;
    for bar in bars {
        for (name, value) in [
            ("open", bar.open),
            ("high", bar.high),
            ("low", bar.low),
            ("close", bar.close),
        ] {
            if !value.is_finite() {
                return Err(format!("{} {name} is {value}", bar.date));
            }
            let found = value_scale(value).ok_or_else(|| {
                format!(
                    "{} {name}={value} is not representable within {PROBE_PRICE_SCALE} decimals",
                    bar.date
                )
            })?;
            scale = scale.max(found);
        }
    }
    if scale > MAX_PRICE_SCALE {
        return Err(format!(
            "price scale {scale} exceeds the accepted maximum {MAX_PRICE_SCALE}"
        ));
    }
    Ok(scale)
}

/// `f64` price → integer ticks at `scale`, refusing anything that does not come
/// back as the same number.
fn to_fixed(value: f64, scale: u8) -> Result<Fixed, String> {
    if !round_trips(value, scale) {
        return Err(format!(
            "{value} does not round-trip at scale {scale} within {PRICE_TOLERANCE}"
        ));
    }
    let raw = (value * 10_f64.powi(i32::from(scale))).round();
    let raw = raw as i64;
    Fixed::new(raw, scale).map_err(|err| err.to_string())
}

/// `f64` volume → integer count. A fractional share count in a KR/US equity
/// daily bar is a corrupt source, not something to round.
fn to_count(value: f64) -> Result<i64, String> {
    if !value.is_finite() {
        return Err(format!("{value} is not finite"));
    }
    if value.fract() != 0.0 {
        return Err(format!("{value} is not a whole number"));
    }
    if value < 0.0 {
        return Err(format!("{value} is negative"));
    }
    if value > i64::MAX as f64 {
        return Err(format!("{value} exceeds i64"));
    }
    Ok(value as i64)
}

// ── commit + verification ───────────────────────────────────────────────────

/// Commits one partition — or, for a period whose every row this run dropped,
/// reports it only when a committed generation still holds those rows
/// (`None` otherwise: there is nothing to plan).
fn commit_one(
    build: &PartitionBuild,
    options: &BarsOptions,
) -> Result<Option<PartitionReport>, MigrateError> {
    let market = build.market;
    // Every date of the period yields the same partition, so the anchor date is
    // enough and `bars_partition` stays the only place the path is spelled.
    let domain_path =
        stock_domain::lake::bars_partition(market, Timeframe::D1, &build.anchor_date.to_string())?;
    let partition = layout::from_domain_partition(DATASET, &domain_path)?;
    let mut source_revisions: Vec<String> = build.source_revisions.iter().cloned().collect();
    // Which id spelling this generation holds. The two schemes must never be
    // mixed inside one (GPT-PROPOSAL-0003 §1).
    source_revisions.push(stock_symbol::id_scheme_marker(options.id_scheme().code()));
    source_revisions.sort();
    source_revisions.dedup();
    let instruments = build
        .rows
        .iter()
        .map(|row| row.instrument_id.as_str())
        .collect::<BTreeSet<_>>()
        .len() as u64;
    let mut report = PartitionReport {
        partition: partition.clone(),
        market: market.code().to_string(),
        period: build.period.clone(),
        dates: build.dates.len() as u64,
        rows: build.rows.len() as u64,
        incomplete_sessions: build.incomplete.len() as u64,
        instruments,
        source_revisions: source_revisions.clone(),
        status: PartitionStatus::Planned,
        generation: None,
        superseded_generation: None,
        bytes: None,
        detail: None,
    };

    let partition_dir = layout::partition_dir(&options.lake_root, DATASET, &partition)?;
    let current = layout::read_current(&partition_dir)?;
    if build.rows.is_empty() {
        // Every row of the period was an incomplete session.
        if current.is_none() {
            return Ok(None);
        }
        report.status = PartitionStatus::Mismatch;
        report.detail = Some(format!(
            "every row of this period is an {INCOMPLETE_SESSION}; the committed generation \
             still holds them and an empty generation is not committed"
        ));
        return Ok(Some(report));
    }
    let batch = to_batch(&build.rows)?;
    if current == Some(0) {
        report.status = PartitionStatus::Mismatch;
        report.detail = Some("CURRENT holds generation 0, which no commit writes".to_string());
        return Ok(Some(report));
    }

    // `--supersede`: judge the committed generation against the plan first.
    let mut supersedes = None;
    if options.supersede
        && let Some(current) = current
    {
        match supersede_verdict(
            &options.lake_root,
            &partition,
            current,
            build,
            &source_revisions,
        ) {
            Supersede::Equal => {}
            Supersede::Replace => supersedes = Some(current),
            Supersede::Refused(detail) => {
                report.status = PartitionStatus::Mismatch;
                report.detail = Some(detail);
                return Ok(Some(report));
            }
        }
    }
    report.superseded_generation = supersedes;
    if !options.apply {
        if let Some(old) = supersedes {
            report.detail = Some(format!(
                "--apply commits generation {} over {old}, dropping {} {INCOMPLETE_SESSION} row(s)",
                old + 1,
                build.incomplete.len()
            ));
        }
        return Ok(Some(report));
    }

    let expected_prev = match (supersedes, current) {
        // The next generation, on the one the verdict was taken against: a
        // writer that moved `CURRENT` since is refused by the lake's CAS.
        (Some(old), _) => old,
        (None, None) => 0,
        // One behind the committed generation: the lake's retry path verifies
        // the committed bytes instead of appending a duplicate generation.
        (None, Some(current)) => current - 1,
    };
    let request = CommitRequest {
        root: &options.lake_root,
        dataset: DATASET,
        partition: &partition,
        batches: std::slice::from_ref(&batch),
        schema_version: schema::BARS_V1,
        key_columns: &KEY_COLUMNS,
        expected_prev,
        writer_id: crate::TOOL_ID,
        source_revisions: &source_revisions,
        // Default row-group cadence: one heartbeat per HEARTBEAT_ROWS rows.
        heartbeat_rows: None,
    };
    let manifest = match commit_partition(&request) {
        Ok(manifest) => manifest,
        Err(err) => {
            report.status = PartitionStatus::Mismatch;
            let hint = if build.incomplete.is_empty() || options.supersede {
                String::new()
            } else {
                format!(
                    " (this run drops {} {INCOMPLETE_SESSION} row(s) the committed generation \
                     holds; --supersede replaces it when that is the only difference)",
                    build.incomplete.len()
                )
            };
            report.detail = Some(format!("{err}{hint}"));
            return Ok(Some(report));
        }
    };
    report.generation = Some(manifest.generation());
    report.bytes = Some(manifest.total_bytes());

    match verify(&options.lake_root, &partition, &build.rows) {
        Ok(()) => report.status = PartitionStatus::Verified,
        Err(detail) => {
            report.status = PartitionStatus::Mismatch;
            report.detail = Some(detail);
        }
    }
    Ok(Some(report))
}

/// What `--supersede` makes of a committed generation.
enum Supersede {
    /// It already holds the plan: the ordinary retry path.
    Equal,
    /// It holds the plan plus exactly the dropped incomplete sessions.
    Replace,
    /// Anything else; nothing is written.
    Refused(String),
}

/// Compares the committed generation `current` with the plan (module doc,
/// "Superseding a generation").
fn supersede_verdict(
    lake_root: &Path,
    partition: &str,
    current: u64,
    build: &PartitionBuild,
    planned_revisions: &[String],
) -> Supersede {
    let refused = |why: String| {
        Supersede::Refused(format!(
            "--supersede refused: committed generation {current} {why}; nothing written"
        ))
    };
    let outcome = match read_partition(lake_root, DATASET, partition, Verify::Sha256) {
        Ok(outcome) => outcome,
        Err(err) => return refused(format!("could not be read: {err}")),
    };
    if outcome.generation != current {
        return refused(format!(
            "is no longer current (generation {} is)",
            outcome.generation
        ));
    }
    if !outcome.quarantined.is_empty() {
        return refused("has files that did not verify".to_string());
    }
    let manifest = match read_manifest_at(lake_root, DATASET, partition, current) {
        Ok(manifest) => manifest,
        Err(err) => return refused(format!("has no readable manifest: {err}")),
    };
    let mut committed: BTreeMap<RowKey, RowValue> = BTreeMap::new();
    for batch in &outcome.batches {
        if let Err(err) = read_rows(batch, &mut committed) {
            return refused(format!("could not be decoded: {err}"));
        }
    }
    let planned: BTreeMap<RowKey, RowValue> = build.rows.iter().map(row_entry).collect();
    let dropped: BTreeMap<RowKey, RowValue> = build
        .incomplete
        .iter()
        .map(|(row, _)| row_entry(row))
        .collect();
    let committed_revisions: BTreeSet<&str> = manifest
        .source_revisions()
        .iter()
        .map(String::as_str)
        .collect();
    let planned_set: BTreeSet<&str> = planned_revisions.iter().map(String::as_str).collect();
    if committed == planned && committed_revisions == planned_set {
        return Supersede::Equal;
    }

    // Committed = planned + dropped, key for key and column for column.
    let mut expected = planned.clone();
    for (key, value) in &dropped {
        if expected.insert(key.clone(), value.clone()).is_some() {
            return refused(format!(
                "would be judged against a row planned twice ({key:?})"
            ));
        }
    }
    for (key, want) in &expected {
        match committed.get(key) {
            None if dropped.contains_key(key) => {
                return refused(format!(
                    "does not hold the dropped {INCOMPLETE_SESSION} row {} @ {}",
                    key.0, key.1
                ));
            }
            None => return refused(format!("lacks the planned row {} @ {}", key.0, key.1)),
            Some(got) if got != want => {
                return refused(format!(
                    "differs at {} @ {}: committed {got:?}, planned {want:?}",
                    key.0, key.1
                ));
            }
            Some(_) => {}
        }
    }
    if let Some(key) = committed.keys().find(|key| !expected.contains_key(*key)) {
        return refused(format!(
            "holds {} @ {}, which this run neither plans nor drops",
            key.0, key.1
        ));
    }
    if dropped.is_empty() {
        // Rows equal, lineage not.
        return refused(format!(
            "holds the planned rows under other source revisions ({committed_revisions:?})"
        ));
    }
    // Lineage: the committed revisions are the planned ones plus the
    // revisions of files whose only rows here were dropped.
    let dropped_only: BTreeSet<&str> = build
        .incomplete
        .iter()
        .map(|(_, revision)| revision.as_str())
        .filter(|revision| !planned_set.contains(revision))
        .collect();
    let lineage: BTreeSet<&str> = planned_set.union(&dropped_only).copied().collect();
    if committed_revisions != lineage {
        return refused(format!(
            "names source revisions {committed_revisions:?}, not the plan's plus the dropped \
             files' {lineage:?}"
        ));
    }
    Supersede::Replace
}

/// The read-back key and value of one planned row.
fn row_entry(row: &BarRow) -> (RowKey, RowValue) {
    (
        (row.instrument_id.clone(), row.ts_ns),
        (
            row.open,
            row.high,
            row.low,
            row.close,
            row.price_scale,
            row.volume,
            row.pit_available_at_ns,
            row.quality.code().to_string(),
            row.source_id.clone(),
            REVISION,
        ),
    )
}

/// Key of one row for the read-back comparison.
type RowKey = (String, i64);
/// Comparable payload of one row.
type RowValue = (i64, i64, i64, i64, u8, i64, i64, String, String, u32);

fn verify(lake_root: &Path, partition: &str, rows: &[BarRow]) -> Result<(), String> {
    let outcome = read_partition(lake_root, DATASET, partition, Verify::Sha256)
        .map_err(|err| format!("read-back failed: {err}"))?;
    if !outcome.quarantined.is_empty() {
        let detail = outcome
            .quarantined
            .iter()
            .map(|entry| format!("{}: {}", entry.path, entry.reason))
            .collect::<Vec<_>>()
            .join("; ");
        return Err(format!(
            "quarantined files in the committed generation: {detail}"
        ));
    }
    let mut found: BTreeMap<RowKey, RowValue> = BTreeMap::new();
    for batch in &outcome.batches {
        read_rows(batch, &mut found)?;
    }
    let expected: BTreeMap<RowKey, RowValue> = rows.iter().map(row_entry).collect();
    if found.len() != expected.len() {
        return Err(format!(
            "row count mismatch: source {} rows, lake {} rows",
            expected.len(),
            found.len()
        ));
    }
    for (key, want) in &expected {
        match found.get(key) {
            None => return Err(format!("{} @ {} is missing from the lake", key.0, key.1)),
            Some(got) if got != want => {
                return Err(format!(
                    "{} @ {}: source {want:?}, lake {got:?}",
                    key.0, key.1
                ));
            }
            Some(_) => {}
        }
    }
    Ok(())
}

fn read_rows(batch: &RecordBatch, into: &mut BTreeMap<RowKey, RowValue>) -> Result<(), String> {
    let text = |name: &str| -> Result<StringArray, String> {
        batch
            .column_by_name(name)
            .and_then(|column| column.as_any().downcast_ref::<StringArray>())
            .cloned()
            .ok_or_else(|| format!("column {name} is missing or not Utf8"))
    };
    let ints = |name: &str| -> Result<Int64Array, String> {
        batch
            .column_by_name(name)
            .and_then(|column| column.as_any().downcast_ref::<Int64Array>())
            .cloned()
            .ok_or_else(|| format!("column {name} is missing or not Int64"))
    };
    let instrument = text("instrument_id")?;
    let quality = text("quality")?;
    let source = text("source_id")?;
    let ts = ints("ts_ns")?;
    let open = ints("open")?;
    let high = ints("high")?;
    let low = ints("low")?;
    let close = ints("close")?;
    let volume = ints("volume")?;
    let pit = ints("pit_available_at_ns")?;
    let scale = batch
        .column_by_name("price_scale")
        .and_then(|column| column.as_any().downcast_ref::<UInt8Array>())
        .cloned()
        .ok_or_else(|| "column price_scale is missing or not UInt8".to_string())?;
    let revision = batch
        .column_by_name("revision")
        .and_then(|column| column.as_any().downcast_ref::<UInt32Array>())
        .cloned()
        .ok_or_else(|| "column revision is missing or not UInt32".to_string())?;

    for index in 0..batch.num_rows() {
        into.insert(
            (instrument.value(index).to_string(), ts.value(index)),
            (
                open.value(index),
                high.value(index),
                low.value(index),
                close.value(index),
                scale.value(index),
                volume.value(index),
                pit.value(index),
                quality.value(index).to_string(),
                source.value(index).to_string(),
                revision.value(index),
            ),
        );
    }
    Ok(())
}

fn to_batch(rows: &[BarRow]) -> Result<RecordBatch, MigrateError> {
    let schema: Schema = bars_schema(Timeframe::D1);
    let instrument: StringArray = rows
        .iter()
        .map(|row| Some(row.instrument_id.as_str()))
        .collect();
    let market: StringArray = rows.iter().map(|row| Some(row.market.code())).collect();
    let ts: Int64Array = rows.iter().map(|row| Some(row.ts_ns)).collect();
    let open: Int64Array = rows.iter().map(|row| Some(row.open)).collect();
    let high: Int64Array = rows.iter().map(|row| Some(row.high)).collect();
    let low: Int64Array = rows.iter().map(|row| Some(row.low)).collect();
    let close: Int64Array = rows.iter().map(|row| Some(row.close)).collect();
    let price_scale: UInt8Array = rows.iter().map(|row| Some(row.price_scale)).collect();
    let volume: Int64Array = rows.iter().map(|row| Some(row.volume)).collect();
    // The legacy document has no traded value. Absent stays absent.
    let turnover: Int64Array = rows.iter().map(|_| None::<i64>).collect();
    let pit: Int64Array = rows
        .iter()
        .map(|row| Some(row.pit_available_at_ns))
        .collect();
    let quality: StringArray = rows.iter().map(|row| Some(row.quality.code())).collect();
    let source: StringArray = rows
        .iter()
        .map(|row| Some(row.source_id.as_str()))
        .collect();
    let revision: UInt32Array = rows.iter().map(|_| Some(REVISION)).collect();
    Ok(RecordBatch::try_new(
        Arc::new(schema),
        vec![
            Arc::new(instrument),
            Arc::new(market),
            Arc::new(ts),
            Arc::new(open),
            Arc::new(high),
            Arc::new(low),
            Arc::new(close),
            Arc::new(price_scale),
            Arc::new(volume),
            Arc::new(turnover),
            Arc::new(pit),
            Arc::new(quality),
            Arc::new(source),
            Arc::new(revision),
        ],
    )?)
}

/// Writes the report into `out_dir` as [`REPORT_FILE`].
pub fn write_report(report: &BarsReport, out_dir: &Path) -> Result<PathBuf, MigrateError> {
    crate::write_report(out_dir, REPORT_FILE, report)
}
