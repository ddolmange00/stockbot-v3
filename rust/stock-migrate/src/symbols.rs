//! `symbols bootstrap` — today's universe files → the first `LISTED` events.
//!
//! # What this is and is not
//!
//! It is the **first generation** of the symbol-master ledger: one canonical id
//! per security that the current universe files name, with the venue and the
//! provider ticker that named it. It is *not* a history import. The universe
//! files are a snapshot — `data/state/kis_sector_master.json` and
//! `data/state/us_universe_master.json` say what is listed *now*, and neither
//! carries a listing date — so every window opens at the instant the snapshot
//! was fetched (`fetched_at_utc`), and that is stated rather than back-dated to
//! an invented IPO day. Filling in the real listing dates is a later revision
//! of the same ledger, which is exactly what the event model is for.
//!
//! # Determinism
//!
//! Ids are assigned in **sorted provider-symbol order**, so the same universe
//! file always produces the same id for the same security whoever runs it and
//! however many times. Nothing here reads a clock: every instant comes from the
//! document.
//!
//! # A second bootstrap does not re-issue
//!
//! `--lake-root` is read **before** anything is minted, across *every*
//! committed period of that market, not just the one this snapshot lands in.
//! Two things follow, and both are the point:
//!
//! * the counter starts past the highest id the ledger has ever handed out, so
//!   next year's bootstrap cannot give `KR-000000000` to a second security;
//! * a ticker the ledger already maps at the snapshot instant is **skipped**
//!   with that mapping named, instead of getting a second permanent id for a
//!   security that already has one.
//!
//! Without the load a 2027 run over a 2026 ledger restarts at sequence 0 and
//! silently duplicates every id in the file.
//!
//! # Every new id states its class
//!
//! An id minted here gets two events: the `LISTED` window and a `CLASSIFIED`
//! record saying what kind of security it is ([`InstrumentClass`]) — `STOCK`
//! for the two stock universes, `ETF`/`ETN`/`ETP` for an `etp_universe.v1`
//! document ([`ETP_SCHEMA`]), whose KR edition also states the listed vehicles
//! of KIS master groups `RT`/`IF`/`DR`/`FS`/`MF` (`REIT`, `INFRA_FUND`, `DR`,
//! `FOREIGN_SHARE`, `INVESTMENT_COMPANY`) — any class but `STOCK` is read from
//! it. Exchange-traded products share the ledger with
//! company shares, so "this id resolves" no longer means "this is a stock", and
//! a scan that enumerated the master without the class would rank SPY beside
//! AAPL. A ticker the ledger already maps whose instrument has **no** class yet
//! (the ids minted before classes existed) gets the `CLASSIFIED` record alone,
//! from the start of the instrument's earliest listing window: a class is a
//! property of the security for its whole life, and a reused ticker is a
//! different id. A class that disagrees with the one the ledger states is a
//! reported skip, not a reclassification.
//!
//! The scan universe files themselves are unchanged — the ETP documents are
//! separate files a stock scan never reads.
//!
//! # New events must sort after the committed ledger
//!
//! A generation is append-only by ledger order (`ingested_at_ns` first), and
//! every event this tool writes is stamped with the document's own
//! `fetched_at_utc`. A document fetched before the newest committed event of
//! its period would put the new events *inside* committed history, which the
//! commit refuses — so the run refuses first, dry run included, and says to
//! refetch the document.
//!
//! # Dry run is the default
//!
//! Without `--apply` the tool parses, mints into an in-memory master, and
//! writes one report. `--apply` additionally commits the ledger to the lake and
//! needs an owner approval file, because minting is the one act that cannot be
//! taken back: an id handed out and written into a bar partition is permanent.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use chrono::DateTime;
use serde::{Deserialize, Serialize};
use stock_domain::market::MarketId;
use stock_symbol::arrow_io::{self, CommitLedger};
use stock_symbol::class::InstrumentClass;
use stock_symbol::event::{Alias, EventKind, ListingEvent, NewListingEvent};
use stock_symbol::master::SymbolMaster;
use stock_symbol::resolver::{Resolution, ResolveQuery, Resolver};
use stock_symbol::venue::Venue;

use crate::error::MigrateError;
use crate::retention::ApprovalToken;

/// Contract name of the report document.
pub const REPORT_SCHEMA: &str = "symbols_bootstrap_report.v1";
/// File name [`write_report`] writes.
pub const REPORT_FILE: &str = "symbols_bootstrap_report.v1.json";
/// Default provider identity the ledger is registered under.
///
/// The realtime pipeline resolves as `kis`
/// (`stock_stream::pipeline::PROVIDER_ID`), and a mapping registered under a
/// different provider is simply not found — so the default matches the consumer
/// and `--provider` exists for a second one rather than as a guess.
pub const DEFAULT_PROVIDER_ID: &str = "kis";
/// `source_id` recorded on every event this tool writes.
pub const SOURCE_ID: &str = "universe-bootstrap";
/// Reason recorded against every id this tool mints.
pub const MINT_REASON: &str = "universe bootstrap: first canonical id for a listed security";
/// `schema_version` of the exchange-traded-product universe document
/// (`us_etp_master.json` / `kr_etp_master.json`).
pub const ETP_SCHEMA: &str = "etp_universe.v1";

// ── universe documents ──────────────────────────────────────────────────────

/// `data/state/kis_sector_master.json`.
///
/// `deny_unknown_fields`: the producer adding a column changed the contract,
/// and the honest answer is a loud refusal rather than a bootstrap that quietly
/// ignored it.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct KrSectorMaster {
    version: u32,
    fetched_at_utc: String,
    asof: String,
    /// Board (`KOSPI`/`KOSDAQ`) → code → `[name, security type, ...sector codes]`.
    markets: BTreeMap<String, BTreeMap<String, Vec<String>>>,
}

/// `data/state/us_universe_master.json`.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct UsUniverseMaster {
    schema_version: String,
    source: String,
    source_date: String,
    filter_revision: String,
    fetched_at_utc: String,
    /// Provenance of the producer's own filtering; not an input here.
    counts: serde_json::Value,
    /// Provenance of the producer's name table; not an input here.
    korean_names: serde_json::Value,
    symbols: Vec<UsUniverseSymbol>,
}

/// One row of the US universe file.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct UsUniverseSymbol {
    symbol: String,
    name: String,
    name_ko: String,
    name_en: String,
    exchange: String,
}

/// `etp_universe.v1` — the exchange-traded products of one market, written by
/// `stockbot.markets.us.sources.nasdaq_universe.refresh_us_etp_master` (NASDAQ
/// directory `ETF = Y`) and
/// `stockbot.markets.kr.sources.kis_sector_master.refresh_kr_etp_master` (KIS
/// master groups `EF`/`EN`).
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct EtpUniverse {
    schema_version: String,
    market: String,
    source: String,
    source_date: String,
    filter_revision: String,
    fetched_at_utc: String,
    /// Provenance of the producer's own filtering; not an input here.
    counts: serde_json::Value,
    symbols: Vec<EtpUniverseSymbol>,
}

/// One row of an ETP universe document.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct EtpUniverseSymbol {
    symbol: String,
    name: String,
    exchange: String,
    instrument_class: String,
}

/// `schema_version` the US universe document must declare.
const US_SCHEMA: &str = "us_universe_master.v1";
/// `version` the KR sector master must declare.
const KR_VERSION: u32 = 1;
/// Security type of an ordinary share in the KIS master. Everything else is a
/// reported skip, not a silent drop.
const KR_COMMON_STOCK: &str = "ST";

/// One security the universe file names.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct UniverseEntry {
    symbol: String,
    venue: Venue,
    name: String,
    class: InstrumentClass,
}

/// A parsed universe snapshot, with the provenance every event inherits.
#[derive(Clone, Debug)]
struct Universe {
    source_revision: String,
    fetched_at_ns: i64,
    period: String,
    entries: Vec<UniverseEntry>,
    skipped: Vec<SkippedEntry>,
}

// ── report ──────────────────────────────────────────────────────────────────

/// One id this run would hand out.
#[derive(Clone, Debug, Serialize)]
pub struct Assignment {
    /// The canonical opaque id.
    pub instrument_id: String,
    /// Venue the ticker is printed on.
    pub venue: String,
    /// Provider ticker.
    pub symbol: String,
    /// Name as the universe file gives it, for a human reading the report.
    pub name: String,
    /// Class the document states (`STOCK`, `ETF`, `ETN`, `ETP`).
    pub instrument_class: String,
    /// Id of the `LISTED` event that opens the window.
    pub event_id: String,
}

/// One class record this run would add for an id the ledger already held.
#[derive(Clone, Debug, Serialize)]
pub struct Classification {
    /// The existing canonical id.
    pub instrument_id: String,
    /// Provider ticker the document names it by.
    pub symbol: String,
    /// The stated class.
    pub instrument_class: String,
    /// Window start: the instrument's earliest listing window.
    pub valid_from_ns: i64,
    /// Id of the `CLASSIFIED` event.
    pub event_id: String,
}

/// One universe row that did not become an event.
#[derive(Clone, Debug, Serialize)]
pub struct SkippedEntry {
    /// Provider ticker, when there was one.
    pub symbol: String,
    /// Why no id was minted for it.
    pub reason: String,
}

/// Outcome of one bootstrap run.
#[derive(Clone, Debug, Serialize)]
pub struct BootstrapReport {
    /// Contract name, [`REPORT_SCHEMA`].
    pub schema_version: &'static str,
    /// Universe file that was read.
    pub source: String,
    /// `source_id` recorded on every event.
    pub source_id: &'static str,
    /// `source_revision` recorded on every event.
    pub source_revision: String,
    /// Market the ids belong to.
    pub market: String,
    /// Provider the mappings are registered under.
    pub provider_id: String,
    /// Ledger partition period (calendar year of the snapshot).
    pub period: String,
    /// False only when `--apply` was given.
    pub dry_run: bool,
    /// Instant every window opens at, from the document's `fetched_at_utc`.
    pub valid_from_ns: i64,
    /// Highest id the ledger already held when this run started, so new ids
    /// resume after it. `None` on a market that has never been bootstrapped.
    ///
    /// An id rather than a bare counter: `stock-symbol` keeps the numeric
    /// allocator to itself, and an already-issued id is the honest way to say
    /// where the ledger stands without handing anyone the next number.
    pub resumed_after: Option<String>,
    /// Ids that would be (or were) minted, in sorted symbol order. Each comes
    /// with its `LISTED` and its `CLASSIFIED` event.
    pub assignments: Vec<Assignment>,
    /// Class records added to ids the ledger already held without one.
    pub classified: Vec<Classification>,
    /// Already-mapped tickers whose instrument already states the same class.
    pub already_classified: u64,
    /// `assignments` per class.
    pub minted_by_class: BTreeMap<String, u64>,
    /// `classified` per class.
    pub classified_by_class: BTreeMap<String, u64>,
    /// Universe rows that produced no event, with the reason.
    pub skipped: Vec<SkippedEntry>,
    /// `assignments.len()`.
    pub minted: u64,
    /// `skipped.len()`.
    pub skipped_count: u64,
    /// Committed generation; `None` on a dry run.
    pub generation: Option<u64>,
    /// Lake root written, when applied.
    pub lake_root: Option<String>,
}

impl BootstrapReport {
    /// True when every universe row became an event.
    pub fn is_clean(&self) -> bool {
        self.skipped.is_empty()
    }
}

/// What to bootstrap and whether to write.
#[derive(Clone, Debug)]
pub struct BootstrapOptions {
    /// Universe file (`data/state/kis_sector_master.json`, `…/us_universe_master.json`).
    pub from: PathBuf,
    /// Market the ids belong to.
    pub market: MarketId,
    /// Provider the mappings are registered under.
    pub provider_id: String,
    /// Lake root the ledger is committed to; required by `--apply`.
    pub lake_root: Option<PathBuf>,
    /// `false` = dry run (the default): parse, mint in memory, write the report.
    pub apply: bool,
}

impl BootstrapOptions {
    /// Dry-run options for one universe file.
    pub fn new(from: &Path, market: MarketId) -> BootstrapOptions {
        BootstrapOptions {
            from: from.to_path_buf(),
            market,
            provider_id: DEFAULT_PROVIDER_ID.to_string(),
            lake_root: None,
            apply: false,
        }
    }
}

// ── run ─────────────────────────────────────────────────────────────────────

/// Parses the universe, mints one id per security, and reports.
///
/// `approval` is required by `--apply` and ignored on a dry run. Returns the
/// report and the master the run worked against — the committed ledger of every
/// period plus this run's new events, so a caller does not re-read the lake.
pub fn run(
    options: &BootstrapOptions,
    approval: Option<&ApprovalToken>,
) -> Result<(BootstrapReport, SymbolMaster), MigrateError> {
    let text = crate::read_text(&options.from)?;
    let universe = if declares_schema(&text, ETP_SCHEMA) {
        parse_etp(&options.from, &text, options.market)?
    } else {
        match options.market {
            MarketId::Kr => parse_kr(&options.from, &text)?,
            MarketId::Us => parse_us(&options.from, &text)?,
        }
    };

    // The whole ledger first, every period of it. Minting against a partial
    // ledger re-issues ids that are already permanent.
    let committed = load_committed(options)?;
    let mut master = SymbolMaster::replay(
        committed
            .values()
            .flat_map(|events| events.iter().cloned())
            .collect(),
    )
    .map_err(|err| MigrateError::invalid("symbol-master", err.to_string()))?;
    let resumed_after = master.highest_issued(options.market);

    let mut assignments = Vec::with_capacity(universe.entries.len());
    let mut classified: Vec<Classification> = Vec::new();
    let mut already_classified = 0_u64;
    let mut skipped = universe.skipped.clone();
    let mut seen: BTreeSet<String> = BTreeSet::new();
    let mut minted_events: Vec<ListingEvent> = Vec::new();

    // Sorted order is the whole determinism guarantee: the same file always
    // hands the same id to the same security.
    let mut entries = universe.entries.clone();
    entries.sort();
    for entry in entries {
        if !seen.insert(entry.symbol.clone()) {
            skipped.push(SkippedEntry {
                symbol: entry.symbol.clone(),
                reason: "the universe names this ticker twice".to_string(),
            });
            continue;
        }
        // Already mapped is already mapped. Minting a second permanent id for a
        // security that has one is the failure this whole ledger exists to
        // prevent, so it is a reported skip rather than a new number.
        let query = ResolveQuery::at_venue(
            &options.provider_id,
            entry.venue,
            &entry.symbol,
            universe.fetched_at_ns,
        );
        match master.resolve(&query) {
            Resolution::Resolved { instrument, .. } => {
                // The id stays; what may be missing is its class (ids minted
                // before classes existed). Stated once, never overwritten here.
                match classify_existing(&master, &instrument, &entry, options, &universe)? {
                    ClassOutcome::Add(added) => {
                        let (classification, event) = *added;
                        minted_events.push(event.clone());
                        master
                            .append(event)
                            .map_err(|err| MigrateError::invalid("event", err.to_string()))?;
                        classified.push(classification);
                    }
                    ClassOutcome::Same => already_classified += 1,
                    ClassOutcome::Conflict(reason) => skipped.push(SkippedEntry {
                        symbol: entry.symbol.clone(),
                        reason,
                    }),
                }
                skipped.push(SkippedEntry {
                    symbol: entry.symbol.clone(),
                    reason: format!(
                        "the ledger already maps {}/{} to {instrument} at {}; a second id would \
                         give one security two permanent identities",
                        entry.venue.code(),
                        entry.symbol,
                        universe.fetched_at_ns
                    ),
                });
                continue;
            }
            Resolution::Ambiguous(ids) => {
                skipped.push(SkippedEntry {
                    symbol: entry.symbol.clone(),
                    reason: format!(
                        "the ledger already maps {}/{} to {} instruments ({}); resolve the \
                         contradiction before minting",
                        entry.venue.code(),
                        entry.symbol,
                        ids.len(),
                        ids.iter()
                            .map(stock_symbol::CanonicalId::as_str)
                            .collect::<Vec<_>>()
                            .join(", ")
                    ),
                });
                continue;
            }
            Resolution::Unknown => {}
        }

        let instrument = master
            .mint(options.market, MINT_REASON, &universe.source_revision)
            .map_err(|err| MigrateError::invalid("mint", err.to_string()))?;
        let event_id = format!(
            "bootstrap:{}:{}:{}",
            options.market.code(),
            universe.source_revision,
            entry.symbol
        );
        let event = listing_event(&event_id, &instrument, &entry, options, &universe)?;
        assignments.push(Assignment {
            instrument_id: instrument.as_str().to_string(),
            venue: entry.venue.code().to_string(),
            symbol: entry.symbol.clone(),
            name: entry.name.clone(),
            instrument_class: entry.class.code().to_string(),
            event_id,
        });
        // The listing and its class land together: an id that exists without a
        // class is the mixed ledger this record is there to prevent.
        let class_event = class_event(
            &instrument,
            &entry,
            universe.fetched_at_ns,
            options,
            &universe,
        )?;
        for event in [event, class_event] {
            minted_events.push(event.clone());
            master
                .append(event)
                .map_err(|err| MigrateError::invalid("event", err.to_string()))?;
        }
    }
    skipped.sort_by(|left, right| left.symbol.cmp(&right.symbol));
    sorts_after_committed(
        committed
            .get(&universe.period)
            .map_or(&[][..], Vec::as_slice),
        &minted_events,
        &options.from,
    )?;
    let minted_by_class = count_by(assignments.iter().map(|a| a.instrument_class.as_str()));
    let classified_by_class = count_by(classified.iter().map(|c| c.instrument_class.as_str()));

    let mut report = BootstrapReport {
        schema_version: REPORT_SCHEMA,
        source: options.from.display().to_string(),
        source_id: SOURCE_ID,
        source_revision: universe.source_revision.clone(),
        market: options.market.code().to_string(),
        provider_id: options.provider_id.clone(),
        period: universe.period.clone(),
        dry_run: !options.apply,
        valid_from_ns: universe.fetched_at_ns,
        resumed_after: resumed_after.map(|id| id.as_str().to_string()),
        minted: assignments.len() as u64,
        skipped_count: skipped.len() as u64,
        assignments,
        classified,
        already_classified,
        minted_by_class,
        classified_by_class,
        skipped,
        generation: None,
        lake_root: None,
    };
    if !options.apply {
        return Ok((report, master));
    }

    let approval = approval.ok_or_else(|| MigrateError::ApprovalRefused {
        reason: "minting permanent ids needs --approval-file <path>".to_string(),
    })?;
    let lake_root = options
        .lake_root
        .as_ref()
        .ok_or_else(|| MigrateError::invalid("lake-root", "is required by --apply"))?;
    let revisions = vec![
        format!("{SOURCE_ID}@{}", universe.source_revision),
        stock_symbol::id_scheme_marker("canonical"),
    ];
    let generation = commit_period(
        lake_root,
        options.market,
        &universe.period,
        committed
            .get(&universe.period)
            .map_or(&[][..], Vec::as_slice),
        &minted_events,
        &revisions,
    )?;
    tracing::warn!(
        approval = %approval.line,
        market = options.market.code(),
        period = %universe.period,
        generation,
        minted = report.minted,
        "symbol master bootstrapped"
    );
    report.generation = Some(generation);
    report.lake_root = Some(lake_root.display().to_string());
    Ok((report, master))
}

/// Commits one ledger partition: its committed events plus `new_events`.
///
/// A generation is the whole ledger **of its own partition**, so the commit
/// carries that period's committed events plus this run's new ones — not the
/// other periods, which have their own partitions and their own generations.
/// The lineage is the committed generation's plus `revisions` (a no-op retry
/// keeps the committed lineage), so the snapshot still names every source its
/// rows came from.
///
/// Three CAS positions, the same three the bars converter uses:
/// nothing committed -> 0, the first generation; nothing new to add ->
/// CURRENT - 1, the lake's retry path, which verifies the committed bytes and
/// returns the *existing* generation instead of publishing an identical one;
/// new events -> CURRENT, publish the next generation.
pub(crate) fn commit_period(
    lake_root: &Path,
    market: MarketId,
    period: &str,
    committed: &[ListingEvent],
    new_events: &[ListingEvent],
    revisions: &[String],
) -> Result<u64, MigrateError> {
    let current = arrow_io::current_generation(lake_root, market, period)
        .map_err(|err| MigrateError::invalid("symbol-master", err.to_string()))?;
    let expected_prev = match current {
        None => 0,
        Some(0) => {
            return Err(MigrateError::invalid(
                "symbol-master",
                "CURRENT holds generation 0, which no commit writes",
            ));
        }
        Some(current) if new_events.is_empty() => current - 1,
        Some(current) => current,
    };
    let mut lineage: BTreeSet<String> = BTreeSet::new();
    if current.is_some() {
        let read = arrow_io::read(lake_root, market, period)
            .map_err(|err| MigrateError::invalid("symbol-master", err.to_string()))?;
        lineage.extend(read.source_revisions);
    }
    // Nothing new = the retry path, which compares the lineage exactly: it has to
    // be the committed one, not this run's.
    if !new_events.is_empty() || current.is_none() {
        lineage.extend(revisions.iter().cloned());
    }
    let lineage: Vec<String> = lineage.into_iter().collect();
    let mut for_period: Vec<ListingEvent> = committed.to_vec();
    for_period.extend(new_events.iter().cloned());
    let manifest = arrow_io::commit(&CommitLedger {
        root: lake_root,
        market,
        period,
        events: &for_period,
        writer_id: crate::TOOL_ID,
        source_revisions: &lineage,
        expected_prev,
    })
    .map_err(|err| MigrateError::invalid("commit", err.to_string()))?;
    Ok(manifest.generation())
}

/// Every committed period of this market, keyed by period.
///
/// Empty when no `--lake-root` was given (a dry run that is not pointed at a
/// ledger has nothing to carry forward) or when the market has never been
/// bootstrapped.
pub(crate) fn load_committed(
    options: &BootstrapOptions,
) -> Result<BTreeMap<String, Vec<ListingEvent>>, MigrateError> {
    let Some(root) = &options.lake_root else {
        return Ok(BTreeMap::new());
    };
    let mut out = BTreeMap::new();
    for period in committed_periods(root, options.market)? {
        let read = arrow_io::read(root, options.market, &period)
            .map_err(|err| MigrateError::invalid("symbol-master", err.to_string()))?;
        if !read.quarantined.is_empty() {
            return Err(MigrateError::invalid(
                "symbol-master",
                format!(
                    "market={} period={period} generation {} has {} unreadable file(s); minting \
                     against a short ledger re-issues ids that are already permanent",
                    options.market.code(),
                    read.generation,
                    read.quarantined.len()
                ),
            ));
        }
        out.insert(period, read.events);
    }
    Ok(out)
}

/// Ledger partitions already committed for `market`, sorted.
///
/// Discovered from the directory rather than configured, so a converter that
/// resolves against the master cannot silently read one year of it.
pub fn committed_periods(lake_root: &Path, market: MarketId) -> Result<Vec<String>, MigrateError> {
    arrow_io::committed_periods(lake_root, market)
        .map_err(|err| MigrateError::invalid("symbol-master", err.to_string()))
}

/// Loads every committed period of `market` into one master.
pub fn load_master(lake_root: &Path, market: MarketId) -> Result<SymbolMaster, MigrateError> {
    let periods = committed_periods(lake_root, market)?;
    if periods.is_empty() {
        return Err(MigrateError::invalid(
            "symbol-master",
            format!(
                "{} holds no committed {} ledger; run `symbols bootstrap --apply` first",
                lake_root.display(),
                market.code()
            ),
        ));
    }
    arrow_io::load_master(lake_root, market, &periods)
        .map_err(|err| MigrateError::invalid("symbol-master", err.to_string()))
}

/// Writes the report into `out_dir` as [`REPORT_FILE`].
pub fn write_report(report: &BootstrapReport, out_dir: &Path) -> Result<PathBuf, MigrateError> {
    crate::write_report(out_dir, REPORT_FILE, report)
}

// ── parsing ─────────────────────────────────────────────────────────────────

fn listing_event(
    event_id: &str,
    instrument: &stock_symbol::CanonicalId,
    entry: &UniverseEntry,
    options: &BootstrapOptions,
    universe: &Universe,
) -> Result<ListingEvent, MigrateError> {
    ListingEvent::new(NewListingEvent {
        event_id: event_id.to_string(),
        revision: 0,
        kind: EventKind::Listed,
        instrument: instrument.clone(),
        provider_id: options.provider_id.clone(),
        alias: Alias::Venue {
            venue: entry.venue,
            provider_symbol: entry.symbol.clone(),
        },
        // The universe file is a snapshot with no listing date on it, so the
        // window opens when the snapshot was taken. Back-dating it to an
        // invented IPO day would be a fact nobody observed.
        valid_from_ns: universe.fetched_at_ns,
        valid_to_ns: None,
        source_id: SOURCE_ID.to_string(),
        source_revision: universe.source_revision.clone(),
        occurred_at_ns: universe.fetched_at_ns,
        available_at_ns: universe.fetched_at_ns,
        ingested_at_ns: universe.fetched_at_ns,
        supersedes: None,
    })
    .map_err(|err| MigrateError::invalid("event", err.to_string()))
}

/// The `CLASSIFIED` record of one instrument, opening at `valid_from_ns`.
fn class_event(
    instrument: &stock_symbol::CanonicalId,
    entry: &UniverseEntry,
    valid_from_ns: i64,
    options: &BootstrapOptions,
    universe: &Universe,
) -> Result<ListingEvent, MigrateError> {
    ListingEvent::new(NewListingEvent {
        event_id: format!(
            "class:{}:{}:{}",
            options.market.code(),
            universe.source_revision,
            entry.symbol
        ),
        revision: 0,
        kind: EventKind::Classified,
        instrument: instrument.clone(),
        provider_id: options.provider_id.clone(),
        alias: Alias::Class { class: entry.class },
        valid_from_ns,
        valid_to_ns: None,
        source_id: SOURCE_ID.to_string(),
        source_revision: universe.source_revision.clone(),
        occurred_at_ns: valid_from_ns,
        available_at_ns: universe.fetched_at_ns,
        ingested_at_ns: universe.fetched_at_ns,
        supersedes: None,
    })
    .map_err(|err| MigrateError::invalid("event", err.to_string()))
}

/// What an already-mapped ticker contributes to the class records.
enum ClassOutcome {
    /// The instrument has no class yet: this record states it.
    Add(Box<(Classification, ListingEvent)>),
    /// The ledger already states the same class.
    Same,
    /// The ledger states another class (or several); reported, not changed.
    Conflict(String),
}

/// The class record an already-mapped instrument is missing, if any.
///
/// Asked at the document instant, where the ticker resolved. The window opens
/// at the instrument's earliest listing window known to the ledger — the class
/// belongs to the security, not to the snapshot that happened to name it, and a
/// reused ticker is a different id.
fn classify_existing(
    master: &SymbolMaster,
    instrument: &stock_symbol::CanonicalId,
    entry: &UniverseEntry,
    options: &BootstrapOptions,
    universe: &Universe,
) -> Result<ClassOutcome, MigrateError> {
    let stated =
        master.instrument_classes(&options.provider_id, instrument, universe.fetched_at_ns);
    match stated.as_slice() {
        [] => {}
        [class] if *class == entry.class => return Ok(ClassOutcome::Same),
        _ => {
            return Ok(ClassOutcome::Conflict(format!(
                "the ledger states {instrument} is {} and the document says {}; a different \
                 class is a correction, not a bootstrap",
                stated
                    .iter()
                    .map(|class| class.code())
                    .collect::<Vec<_>>()
                    .join(", "),
                entry.class.code()
            )));
        }
    }
    let valid_from_ns = master
        .listings_of(instrument)
        .into_iter()
        .filter(|listing| listing.provider_id() == options.provider_id && listing.venue().is_some())
        .map(stock_symbol::Listing::valid_from_ns)
        .min()
        .map_or(universe.fetched_at_ns, |earliest| {
            earliest.min(universe.fetched_at_ns)
        });
    let event = class_event(instrument, entry, valid_from_ns, options, universe)?;
    Ok(ClassOutcome::Add(Box::new((
        Classification {
            instrument_id: instrument.as_str().to_string(),
            symbol: entry.symbol.clone(),
            instrument_class: entry.class.code().to_string(),
            valid_from_ns,
            event_id: event.event_id().to_string(),
        },
        event,
    ))))
}

/// Refuses a run whose new events would sort into the committed ledger of
/// their period (see the module docs).
pub(crate) fn sorts_after_committed(
    committed: &[ListingEvent],
    new_events: &[ListingEvent],
    from: &Path,
) -> Result<(), MigrateError> {
    let (Some(last), Some(first)) = (
        committed.iter().map(ListingEvent::ledger_key).max(),
        new_events.iter().map(ListingEvent::ledger_key).min(),
    ) else {
        return Ok(());
    };
    if first > last {
        return Ok(());
    }
    Err(MigrateError::invalid(
        "from",
        format!(
            "{} was fetched at {} ns, not after the newest committed event of its period ({}, \
             ingested {} ns); its events would land inside committed history, which the \
             append-only ledger refuses — refetch the document",
            from.display(),
            first.0,
            last.2,
            last.0
        ),
    ))
}

fn count_by<'a>(values: impl Iterator<Item = &'a str>) -> BTreeMap<String, u64> {
    let mut out = BTreeMap::new();
    for value in values {
        *out.entry(value.to_string()).or_insert(0) += 1;
    }
    out
}

/// Whether the document's top-level `schema_version` is `schema`.
///
/// Only the ETP document is dispatched on this; the two stock universes keep
/// their own strict parsers (the KR one has no `schema_version` at all).
fn declares_schema(text: &str, schema: &str) -> bool {
    #[derive(Deserialize)]
    struct Probe {
        schema_version: Option<String>,
    }
    serde_json::from_str::<Probe>(text)
        .ok()
        .and_then(|probe| probe.schema_version)
        .is_some_and(|value| value == schema)
}

fn parse_etp(path: &Path, text: &str, market: MarketId) -> Result<Universe, MigrateError> {
    let doc: EtpUniverse =
        serde_json::from_str(text).map_err(|err| MigrateError::json(path, err))?;
    if doc.schema_version != ETP_SCHEMA {
        return Err(MigrateError::invalid(
            "from",
            format!(
                "schema_version is {:?}, expected {ETP_SCHEMA:?}",
                doc.schema_version
            ),
        ));
    }
    if doc.market != market.code() {
        return Err(MigrateError::invalid(
            "market",
            format!(
                "the document is about {}, the run about {}",
                doc.market,
                market.code()
            ),
        ));
    }
    let fetched_at_ns = rfc3339_ns(&doc.fetched_at_utc)?;
    let period = period_of(&doc.source_date)?;

    let mut entries = Vec::new();
    let mut skipped = Vec::new();
    for row in &doc.symbols {
        let skip = |reason: String| SkippedEntry {
            symbol: row.symbol.clone(),
            reason,
        };
        let class = match InstrumentClass::from_code(&row.instrument_class) {
            // A stock in a product document is a producer error, and minting it
            // here would give a company share the product document's provenance.
            Ok(class) if class.is_stock() => {
                skipped.push(skip(format!(
                    "class {} does not belong in an {ETP_SCHEMA} document",
                    class.code()
                )));
                continue;
            }
            Ok(class) => class,
            Err(err) => {
                skipped.push(skip(err.to_string()));
                continue;
            }
        };
        match Venue::from_universe_code(&row.exchange) {
            Ok(venue) if venue.market() == market => entries.push(UniverseEntry {
                symbol: row.symbol.clone(),
                venue,
                name: row.name.clone(),
                class,
            }),
            Ok(venue) => skipped.push(skip(format!(
                "venue {} is not a {} venue",
                venue.code(),
                market.code()
            ))),
            Err(err) => skipped.push(skip(err.to_string())),
        }
    }
    let _ = &doc.counts;
    Ok(Universe {
        source_revision: format!("{}@{}#{}", doc.source, doc.source_date, doc.filter_revision),
        fetched_at_ns,
        period,
        entries,
        skipped,
    })
}

fn parse_kr(path: &Path, text: &str) -> Result<Universe, MigrateError> {
    let doc: KrSectorMaster =
        serde_json::from_str(text).map_err(|err| MigrateError::json(path, err))?;
    if doc.version != KR_VERSION {
        return Err(MigrateError::invalid(
            "from",
            format!(
                "kis_sector_master version is {}, expected {KR_VERSION}",
                doc.version
            ),
        ));
    }
    let fetched_at_ns = rfc3339_ns(&doc.fetched_at_utc)?;
    let period = period_of(&doc.asof)?;

    let mut entries = Vec::new();
    let mut skipped = Vec::new();
    for (board, codes) in &doc.markets {
        let venue = match Venue::from_universe_code(board) {
            Ok(venue) => venue,
            Err(err) => {
                skipped.push(SkippedEntry {
                    symbol: format!("<board {board}>"),
                    reason: err.to_string(),
                });
                continue;
            }
        };
        for (code, columns) in codes {
            let Some(name) = columns.first() else {
                skipped.push(SkippedEntry {
                    symbol: code.clone(),
                    reason: "the master row carries no columns".to_string(),
                });
                continue;
            };
            match columns.get(1) {
                Some(kind) if kind == KR_COMMON_STOCK => {}
                Some(kind) => {
                    skipped.push(SkippedEntry {
                        symbol: code.clone(),
                        reason: format!(
                            "security type {kind:?} is not {KR_COMMON_STOCK}; this bootstrap \
                             mints ids for ordinary shares only"
                        ),
                    });
                    continue;
                }
                None => {
                    skipped.push(SkippedEntry {
                        symbol: code.clone(),
                        reason: "the master row carries no security type".to_string(),
                    });
                    continue;
                }
            }
            entries.push(UniverseEntry {
                symbol: code.clone(),
                venue,
                name: name.clone(),
                class: InstrumentClass::Stock,
            });
        }
    }
    Ok(Universe {
        source_revision: format!("kis_sector_master@{}", doc.asof),
        fetched_at_ns,
        period,
        entries,
        skipped,
    })
}

fn parse_us(path: &Path, text: &str) -> Result<Universe, MigrateError> {
    let doc: UsUniverseMaster =
        serde_json::from_str(text).map_err(|err| MigrateError::json(path, err))?;
    if doc.schema_version != US_SCHEMA {
        return Err(MigrateError::invalid(
            "from",
            format!(
                "us universe schema_version is {:?}, expected {US_SCHEMA:?}",
                doc.schema_version
            ),
        ));
    }
    let fetched_at_ns = rfc3339_ns(&doc.fetched_at_utc)?;
    let period = period_of(&doc.source_date)?;

    let mut entries = Vec::new();
    let mut skipped = Vec::new();
    for row in &doc.symbols {
        match Venue::from_universe_code(&row.exchange) {
            Ok(venue) => entries.push(UniverseEntry {
                symbol: row.symbol.clone(),
                venue,
                // Display only, never identity. The registry's own spelling
                // first, then the directory line, then the producer's
                // translation — a blank name in the report would make a human
                // audit of 6,000 minted ids unreadable.
                name: first_non_blank(&[&row.name_en, &row.name, &row.name_ko]),
                // The producer's filter keeps `ETF = N` common-stock rows only.
                class: InstrumentClass::Stock,
            }),
            Err(err) => skipped.push(SkippedEntry {
                symbol: row.symbol.clone(),
                reason: err.to_string(),
            }),
        }
    }
    let _ = (&doc.source, &doc.counts, &doc.korean_names);
    Ok(Universe {
        source_revision: format!("{}@{}#{}", doc.source, doc.source_date, doc.filter_revision),
        fetched_at_ns,
        period,
        entries,
        skipped,
    })
}

/// `(ticker, venue, class)` of a US universe document by the bootstrap's own
/// parser: `us_universe_master.v1` when `etp_market` is `None`, else an
/// `etp_universe.v1` of that market (`symbols us-daily`, DAT-30 P4).
pub(crate) fn us_universe_entries(
    path: &Path,
    text: &str,
    etp_market: Option<MarketId>,
) -> Result<Vec<(String, Venue, InstrumentClass)>, MigrateError> {
    let universe = match etp_market {
        None => parse_us(path, text)?,
        Some(market) => parse_etp(path, text, market)?,
    };
    Ok(universe
        .entries
        .into_iter()
        .map(|e| (e.symbol, e.venue, e.class))
        .collect())
}

/// The first of `candidates` that is not blank, or the empty string.
fn first_non_blank(candidates: &[&String]) -> String {
    candidates
        .iter()
        .find(|value| !value.trim().is_empty())
        .map_or_else(String::new, |value| (*value).clone())
}

/// `YYYYMMDD` or `YYYY-MM-DD` → the four-digit ledger period.
fn period_of(as_of: &str) -> Result<String, MigrateError> {
    let year: String = as_of.chars().take(4).collect();
    if year.len() != 4 || !year.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(MigrateError::invalid(
            "asof",
            format!("{as_of:?} does not start with a four-digit year"),
        ));
    }
    Ok(year)
}

/// RFC 3339 → UTC nanoseconds. The only instant this tool uses, and it comes
/// from the document rather than from a clock.
pub(crate) fn rfc3339_ns(raw: &str) -> Result<i64, MigrateError> {
    DateTime::parse_from_rfc3339(raw)
        .map_err(|err| MigrateError::invalid("fetched_at_utc", format!("{raw:?}: {err}")))?
        .timestamp_nanos_opt()
        .ok_or_else(|| {
            MigrateError::invalid("fetched_at_utc", format!("{raw:?} leaves the ns range"))
        })
}

// ── listing dates: the revision the bootstrap left open ─────────────────────

/// Contract name of the listing-date document a collector writes
/// (`python/stockbot_io/jobs/collect_listing_dates.py`).
pub const LISTING_DATES_SCHEMA: &str = "symbol_listing_dates.v1";
/// Contract name of the `symbols listing-dates` report.
pub const LISTING_DATES_REPORT_SCHEMA: &str = "symbols_listing_dates_report.v1";
/// File name of that report.
pub const LISTING_DATES_REPORT_FILE: &str = "symbols_listing_dates_report.v1.json";

/// `symbol_listing_dates.v1` — one source's listing date per ticker, as fetched.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ListingDatesDoc {
    schema_version: String,
    market: String,
    /// Upstream source identity (`krx_openapi:isu_base_info`, `kis:CTPF1002R`).
    source_id: String,
    /// Upstream revision: what was fetched, content-addressed by the collector.
    source_revision: String,
    /// When the document's responses were received.
    fetched_at_utc: String,
    rows: Vec<ListingDateRow>,
    /// What the collector could not turn into a row, with the reason. Carried
    /// into the report, never acted on.
    #[serde(default)]
    skipped: Vec<serde_json::Value>,
    /// Per-response provenance of the collector. The document's own
    /// `source_revision` content-addresses the rows and is what the ledger
    /// records; this list is accepted for the audit trail and not copied into
    /// the generation lineage (thousands of per-symbol entries for the KIS source).
    #[serde(default)]
    #[allow(dead_code)]
    source_revisions: Vec<String>,
}

/// One ticker's listing date.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ListingDateRow {
    /// Provider ticker exactly as the master's alias spells it.
    symbol: String,
    /// Venue code (`KRX`) or a universe spelling `Venue::from_universe_code` takes.
    venue: String,
    /// `YYYY-MM-DD`, local date of the venue.
    listing_date: String,
}

/// One correction this run would install (or installed).
#[derive(Clone, Debug, Serialize)]
pub struct ListingCorrection {
    /// Canonical id whose window is reopened earlier.
    pub instrument_id: String,
    /// Venue of the alias.
    pub venue: String,
    /// Provider ticker.
    pub symbol: String,
    /// The listing date the source states.
    pub listing_date: String,
    /// Window start before the correction (the bootstrap snapshot instant).
    pub previous_valid_from_ns: i64,
    /// Window start after it (00:00 local of the listing date).
    pub valid_from_ns: i64,
    /// Event being superseded.
    pub supersedes: String,
    /// The `MAPPING_CORRECTED` event id.
    pub event_id: String,
}

/// Outcome of one `symbols listing-dates` run.
#[derive(Clone, Debug, Serialize)]
pub struct ListingDatesReport {
    /// [`LISTING_DATES_REPORT_SCHEMA`].
    pub schema_version: &'static str,
    /// Document that was read.
    pub source: String,
    /// The document's `source_id`.
    pub source_id: String,
    /// The document's `source_revision`.
    pub source_revision: String,
    /// Market.
    pub market: String,
    /// Provider the aliases are registered under.
    pub provider_id: String,
    /// Ledger partition the corrections go to (UTC year of `fetched_at_utc`).
    pub period: String,
    /// False only when `--apply` was given.
    pub dry_run: bool,
    /// Corrections, in symbol order.
    pub corrections: Vec<ListingCorrection>,
    /// Rows that produced no correction, with the reason.
    pub skipped: Vec<SkippedEntry>,
    /// Tickers whose window already opens at or before the stated date (a
    /// rerun after `--apply` lands here, not in `corrections`).
    pub already_open: u64,
    /// What the collector itself skipped (copied from the document).
    pub source_skipped: Vec<serde_json::Value>,
    /// Committed generation; `None` on a dry run or when there was nothing to add.
    pub generation: Option<u64>,
}

/// What to revise and whether to write.
#[derive(Clone, Debug)]
pub struct ListingDatesOptions {
    /// The `symbol_listing_dates.v1` document.
    pub from: PathBuf,
    /// Market the document is about; must match the document.
    pub market: MarketId,
    /// Provider the aliases are registered under.
    pub provider_id: String,
    /// Lake root holding the committed ledger (required: the master is the input).
    pub lake_root: PathBuf,
    /// `false` = dry run (the default).
    pub apply: bool,
}

/// UTC offset of the KR venue's calendar date.
const KST_OFFSET_S: i32 = 9 * 3_600;

/// Reopens each bootstrapped window at the security's real listing date.
///
/// The bootstrap opened every window at the snapshot instant because the
/// universe file has no listing date, so a filing or a bar dated before the
/// snapshot resolves `UNKNOWN` (2026-10-03: every DS005 filing of 10-01/10-02).
/// This writes, per ticker, one `MAPPING_CORRECTED` event that supersedes the
/// open window and installs the same `(instrument, venue, ticker)` from 00:00
/// local of the listing date — the revision the event model exists for. No id
/// is minted and no window moves to another instrument.
///
/// **KR only.** A KRX short code is the security's own code for its whole life
/// (it is the middle of the ISIN), and both KRX boards are one venue in the
/// master, so the ticker the security trades under today is the one it listed
/// under. A US ticker is not: symbols are renamed and reused (FB → META), and
/// back-dating today's ticker to the issuer's listing date would resolve a
/// different security's past prints to this id. Without a ticker-history source
/// a US run is refused.
///
/// Exchange-traded products are under the same rule, for the same reason. A
/// KRX ETF/ETN short code is the product's own code for its life, like a
/// share's. A US product ticker is not: a fund that closes frees its ticker and
/// a later product takes it, and the NASDAQ directory names only today's
/// holder — so a US ETP stays opened at its snapshot instant too.
///
/// A row is skipped — with the reason, never guessed — when: the ticker does
/// not resolve to exactly one open window at the document instant; another
/// window of the same alias or another window of the same instrument on that
/// venue lies inside the gap; the date is after the document instant; or the
/// window already opens at or before it (`already_open`, which is how a rerun
/// is idempotent).
pub fn revise_listing_dates(
    options: &ListingDatesOptions,
    approval: Option<&ApprovalToken>,
) -> Result<ListingDatesReport, MigrateError> {
    if options.market != MarketId::Kr {
        return Err(MigrateError::invalid(
            "market",
            format!(
                "{} listing dates are refused: a ticker can be renamed or reused there, and \
                 back-dating today's ticker to the listing date needs a ticker-history source \
                 this tool does not have",
                options.market.code()
            ),
        ));
    }
    let text = crate::read_text(&options.from)?;
    let doc: ListingDatesDoc =
        serde_json::from_str(&text).map_err(|err| MigrateError::json(&options.from, err))?;
    if doc.schema_version != LISTING_DATES_SCHEMA {
        return Err(MigrateError::invalid(
            "from",
            format!(
                "schema_version is {:?}, expected {LISTING_DATES_SCHEMA:?}",
                doc.schema_version
            ),
        ));
    }
    if doc.market != options.market.code() {
        return Err(MigrateError::invalid(
            "market",
            format!(
                "the document is about {}, the run about {}",
                doc.market,
                options.market.code()
            ),
        ));
    }
    for (field, value) in [
        ("source_id", &doc.source_id),
        ("source_revision", &doc.source_revision),
    ] {
        if value.trim().is_empty() || value.trim() != value {
            return Err(MigrateError::invalid(field, "is blank or padded"));
        }
    }
    let fetched_at_ns = rfc3339_ns(&doc.fetched_at_utc)?;
    let period = DateTime::from_timestamp_nanos(fetched_at_ns)
        .format("%Y")
        .to_string();

    let master = load_master(&options.lake_root, options.market)?;
    let committed = load_committed(&BootstrapOptions {
        from: options.from.clone(),
        market: options.market,
        provider_id: options.provider_id.clone(),
        lake_root: Some(options.lake_root.clone()),
        apply: false,
    })?;

    let mut rows = doc.rows.clone();
    rows.sort_by(|left, right| left.symbol.cmp(&right.symbol));
    let mut seen: BTreeSet<String> = BTreeSet::new();
    let mut corrections = Vec::new();
    let mut events = Vec::new();
    let mut skipped = Vec::new();
    let mut already_open = 0_u64;
    for row in rows {
        let skip = |reason: String| SkippedEntry {
            symbol: row.symbol.clone(),
            reason,
        };
        if !seen.insert(row.symbol.clone()) {
            skipped.push(skip("the document names this ticker twice".to_string()));
            continue;
        }
        let venue = match Venue::from_universe_code(&row.venue) {
            Ok(venue) if venue.market() == options.market => venue,
            Ok(venue) => {
                skipped.push(skip(format!(
                    "venue {} is not a {} venue",
                    venue.code(),
                    options.market.code()
                )));
                continue;
            }
            Err(err) => {
                skipped.push(skip(err.to_string()));
                continue;
            }
        };
        let start_ns = match local_midnight_ns(&row.listing_date, KST_OFFSET_S) {
            Ok(ns) => ns,
            Err(reason) => {
                skipped.push(skip(reason));
                continue;
            }
        };
        if start_ns > fetched_at_ns {
            skipped.push(skip(format!(
                "listing date {} is after the document instant {}",
                row.listing_date, doc.fetched_at_utc
            )));
            continue;
        }
        let query = ResolveQuery::at_venue(&options.provider_id, venue, &row.symbol, fetched_at_ns);
        let listing = match master.resolve(&query) {
            Resolution::Resolved { listing, .. } => listing,
            other => {
                skipped.push(skip(other.reason(&query)));
                continue;
            }
        };
        if listing.valid_to_ns().is_some() {
            skipped.push(skip(format!(
                "the window {} is closed; only an open listing is reopened earlier",
                listing.event_id()
            )));
            continue;
        }
        if listing.valid_from_ns() <= start_ns {
            already_open += 1;
            continue;
        }
        let (gap_start, gap_end) = (start_ns, listing.valid_from_ns());
        let overlaps =
            |from: i64, to: Option<i64>| from < gap_end && to.is_none_or(|to| to > gap_start);
        let alias_clash = master.records().find(|other| {
            other.event_id() != listing.event_id()
                && other.provider_id() == options.provider_id
                && other.symbol() == row.symbol
                && other.alias().namespace() == venue.code()
                && overlaps(other.valid_from_ns(), other.valid_to_ns())
        });
        if let Some(other) = alias_clash {
            skipped.push(skip(format!(
                "{} already maps {}/{} to {} inside the gap; the listing date cannot reopen \
                 over it",
                other.event_id(),
                venue.code(),
                row.symbol,
                other.instrument()
            )));
            continue;
        }
        let instrument_clash = master
            .listings_of(listing.instrument())
            .into_iter()
            .find(|other| {
                other.event_id() != listing.event_id()
                    && other.provider_id() == options.provider_id
                    && other.venue() == Some(venue)
                    && overlaps(other.valid_from_ns(), other.valid_to_ns())
            });
        if let Some(other) = instrument_clash {
            skipped.push(skip(format!(
                "{} printed under {} inside the gap ({}); a rename history is not reopened from \
                 a listing date",
                listing.instrument(),
                other.symbol(),
                other.event_id()
            )));
            continue;
        }
        let event_id = format!(
            "listing-date:{}:{}:{}",
            options.market.code(),
            doc.source_revision,
            row.symbol
        );
        let event = ListingEvent::new(NewListingEvent {
            event_id: event_id.clone(),
            revision: listing.revision() + 1,
            kind: EventKind::MappingCorrected,
            instrument: listing.instrument().clone(),
            provider_id: options.provider_id.clone(),
            alias: listing.alias().clone(),
            valid_from_ns: start_ns,
            valid_to_ns: None,
            source_id: doc.source_id.clone(),
            source_revision: doc.source_revision.clone(),
            occurred_at_ns: start_ns,
            available_at_ns: fetched_at_ns,
            ingested_at_ns: fetched_at_ns,
            supersedes: Some(listing.event_id().to_string()),
        })
        .map_err(|err| MigrateError::invalid("event", err.to_string()))?;
        corrections.push(ListingCorrection {
            instrument_id: listing.instrument().as_str().to_string(),
            venue: venue.code().to_string(),
            symbol: row.symbol.clone(),
            listing_date: row.listing_date.clone(),
            previous_valid_from_ns: listing.valid_from_ns(),
            valid_from_ns: start_ns,
            supersedes: listing.event_id().to_string(),
            event_id,
        });
        events.push(event);
    }
    skipped.sort_by(|left, right| left.symbol.cmp(&right.symbol));

    // The corrected ledger has to replay before anything is written: the same
    // check every later reader runs.
    let mut all: Vec<ListingEvent> = master.events().to_vec();
    all.extend(events.iter().cloned());
    SymbolMaster::replay(all)
        .map_err(|err| MigrateError::invalid("symbol-master", err.to_string()))?;

    let mut report = ListingDatesReport {
        schema_version: LISTING_DATES_REPORT_SCHEMA,
        source: options.from.display().to_string(),
        source_id: doc.source_id.clone(),
        source_revision: doc.source_revision.clone(),
        market: options.market.code().to_string(),
        provider_id: options.provider_id.clone(),
        period: period.clone(),
        dry_run: !options.apply,
        corrections,
        skipped,
        already_open,
        source_skipped: doc.skipped.clone(),
        generation: None,
    };
    if !options.apply || events.is_empty() {
        return Ok(report);
    }
    let approval = approval.ok_or_else(|| MigrateError::ApprovalRefused {
        reason: "revising the symbol master needs --approval-file <path>".to_string(),
    })?;
    let revisions = vec![
        format!("{}@{}", doc.source_id, doc.source_revision),
        stock_symbol::id_scheme_marker("canonical"),
    ];
    let generation = commit_period(
        &options.lake_root,
        options.market,
        &period,
        committed.get(&period).map_or(&[][..], Vec::as_slice),
        &events,
        &revisions,
    )?;
    tracing::warn!(
        approval = %approval.line,
        market = options.market.code(),
        period = %period,
        generation,
        corrected = events.len(),
        "symbol master listing dates revised"
    );
    report.generation = Some(generation);
    Ok(report)
}

/// Writes the listing-date report into `out_dir`.
pub fn write_listing_dates_report(
    report: &ListingDatesReport,
    out_dir: &Path,
) -> Result<PathBuf, MigrateError> {
    crate::write_report(out_dir, LISTING_DATES_REPORT_FILE, report)
}

/// `YYYY-MM-DD` → 00:00 at `offset_s` east of UTC, in UTC nanoseconds.
///
/// Midnight, not the session open: a listing date says the security exists on
/// that day, and a filing received before 09:00 on it is still about it. This
/// is a validity window, not an availability clock — nothing is claimed to have
/// been knowable at that instant (the event's `available_at_ns` is the fetch).
fn local_midnight_ns(date: &str, offset_s: i32) -> Result<i64, String> {
    let day = chrono::NaiveDate::parse_from_str(date, "%Y-%m-%d")
        .map_err(|err| format!("listing date {date:?} is not YYYY-MM-DD ({err})"))?;
    let midnight = day
        .and_hms_opt(0, 0, 0)
        .ok_or_else(|| format!("listing date {date:?} has no midnight"))?;
    let utc = midnight.and_utc().timestamp() - i64::from(offset_s);
    utc.checked_mul(1_000_000_000)
        .ok_or_else(|| format!("listing date {date:?} leaves the ns range"))
}
