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
    /// Id of the `LISTED` event that opens the window.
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
    /// Ids that would be (or were) minted, in sorted symbol order.
    pub assignments: Vec<Assignment>,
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
    let universe = match options.market {
        MarketId::Kr => parse_kr(&options.from, &text)?,
        MarketId::Us => parse_us(&options.from, &text)?,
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
            event_id,
        });
        minted_events.push(event.clone());
        master
            .append(event)
            .map_err(|err| MigrateError::invalid("event", err.to_string()))?;
    }
    skipped.sort_by(|left, right| left.symbol.cmp(&right.symbol));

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
    // A generation is the whole ledger **of its own partition**, so the commit
    // carries that period's committed events plus this run's new ones — not the
    // other periods, which have their own partitions and their own generations.
    let mut for_period: Vec<ListingEvent> =
        committed.get(&universe.period).cloned().unwrap_or_default();
    for_period.extend(minted_events.iter().cloned());
    // Three CAS positions, the same three the bars converter uses:
    //   nothing committed          -> 0, the first generation;
    //   nothing new to add         -> CURRENT - 1, the lake's retry path, which
    //                                 verifies the committed bytes and returns
    //                                 the *existing* generation instead of
    //                                 publishing an identical one;
    //   new events                 -> CURRENT, publish the next generation.
    let expected_prev =
        match arrow_io::current_generation(lake_root, options.market, &universe.period)
            .map_err(|err| MigrateError::invalid("symbol-master", err.to_string()))?
        {
            None => 0,
            Some(0) => {
                return Err(MigrateError::invalid(
                    "symbol-master",
                    "CURRENT holds generation 0, which no commit writes",
                ));
            }
            Some(current) if minted_events.is_empty() => current - 1,
            Some(current) => current,
        };
    let manifest = arrow_io::commit(&CommitLedger {
        root: lake_root,
        market: options.market,
        period: &universe.period,
        events: &for_period,
        writer_id: crate::TOOL_ID,
        source_revisions: &revisions,
        expected_prev,
    })
    .map_err(|err| MigrateError::invalid("commit", err.to_string()))?;
    tracing::warn!(
        approval = %approval.line,
        market = options.market.code(),
        period = %universe.period,
        generation = manifest.generation(),
        minted = report.minted,
        "symbol master bootstrapped"
    );
    report.generation = Some(manifest.generation());
    report.lake_root = Some(lake_root.display().to_string());
    Ok((report, master))
}

/// Every committed period of this market, keyed by period.
///
/// Empty when no `--lake-root` was given (a dry run that is not pointed at a
/// ledger has nothing to carry forward) or when the market has never been
/// bootstrapped.
fn load_committed(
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
fn rfc3339_ns(raw: &str) -> Result<i64, MigrateError> {
    DateTime::parse_from_rfc3339(raw)
        .map_err(|err| MigrateError::invalid("fetched_at_utc", format!("{raw:?}: {err}")))?
        .timestamp_nanos_opt()
        .ok_or_else(|| {
            MigrateError::invalid("fetched_at_utc", format!("{raw:?} leaves the ns range"))
        })
}
