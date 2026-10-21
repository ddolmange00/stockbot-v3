//! The `acc_inputs.v1` snapshots the HIDDEN_GEM producers write
//! (`python/stockbot_io/jobs/ingest_acc_inputs.py`), read into the inputs of
//! the `STRATEGY.md` §3-2 kernel (`stock_strategy::accumulate`).
//!
//! # Files
//!
//! `<dir>/<MARKET>/<as_of_date>.<produced_at_ns>.acc_inputs.v1.json` — one
//! immutable file per producer run, written atomically (temp file + rename).
//! `produced_at_ns` is taken by the producer right before the rename and is
//! the snapshot's availability.
//!
//! ```json
//! {
//!   "schema": "acc_inputs.v1",
//!   "market": "KR",
//!   "as_of_date": "2026-09-25",
//!   "as_of_ns": 1790000000000000000,
//!   "produced_at_ns": 1790000100000000000,
//!   "producer": {"job": "stockbot_io.jobs.ingest_acc_inputs", "version": "1.0.0"},
//!   "sources": [{"source_id": "dart_list", "status": "OK", "detail": "…",
//!                "complete_from": "2026-03-01", "revision": "sha256:…"}],
//!   "defaults": {"coverage": {"status": "UNSUPPORTED", "reason": "…"}},
//!   "instruments": {
//!     "005930": {
//!       "financials": {"status": "PRESENT", "quality": "HEALTHY", "source_id": "…",
//!                      "basis": "CFS", "currency": "KRW", "period_end": "2026-06-30",
//!                      "available_date": "2026-08-14", "filings": ["…"],
//!                      "operating_income_ttm": 1, "operating_cash_flow_ttm": 1,
//!                      "net_income_ttm": 1, "net_income_owners_ttm": 1,
//!                      "equity": 1, "equity_year_ago": 1,
//!                      "equity_owners": 1, "equity_owners_year_ago": 1,
//!                      "total_liabilities": 1, "cash": 1, "short_term_investments": 1,
//!                      "interest_bearing_debt": 1, "lease_liabilities": 1,
//!                      "eps_quarter": {"raw": 1234, "scale": 0},
//!                      "eps_quarter_year_ago": {"raw": 1000, "scale": 0}},
//!       "coverage": {"status": "PRESENT", "quality": "HEALTHY",
//!                    "report_dates": ["2026-05-02"],
//!                    "census": {"complete_from": "2026-03-09", "complete_through": "2026-09-25"},
//!                    "sources": ["kis_invest_opinion"]},
//!       "turnover": {"status": "PRESENT", "quality": "HEALTHY", "value": 1200000000,
//!                    "currency": "KRW", "sector": "전기·전자", "sector_median": 3400000000,
//!                    "sector_size": 152, "trading_date": "2026-09-24",
//!                    "source": "core_screen_rows.median_turnover_krw"},
//!       "buybacks": {"status": "PRESENT", "quality": "HEALTHY", "complete_from": "2026-03-01",
//!                    "complete_through": "2026-09-25",
//!                    "records": [{"disclosed": "2026-08-01", "acquisition_end": "2026-10-31",
//!                                 "purpose": "주가안정", "filing": "…"}]},
//!       "insider": {"status": "PRESENT", "quality": "HEALTHY", "complete_from": "2026-03-01",
//!                   "complete_through": "2026-09-25", "records": ["2026-08-02"]},
//!       "flows": {"status": "PRESENT", "quality": "HEALTHY", "complete_from": "2026-07-01",
//!                 "complete_through": "2026-09-25",
//!                 "records": [{"date": "2026-09-25", "foreign": 10, "institution": -5,
//!                              "foreign_value": 700000, "institution_value": -350000,
//!                              "avg_traded_value_20d": 52000000}]},
//!       "earnings": {"status": "PRESENT", "quality": "HEALTHY", "complete_from": "2026-03-01",
//!                    "complete_through": "2026-09-25",
//!                    "records": [{"date": "2026-08-14", "operating_income": null,
//!                                 "operating_income_consensus": null}]},
//!       "disclosures": {"status": "PRESENT", "quality": "HEALTHY", "complete_from": "2026-06-27",
//!                       "complete_through": "2026-09-25",
//!                       "records": [{"date": "2026-09-01", "title": "…", "filing": "…"}]}
//!     }
//!   }
//! }
//! ```
//!
//! Every input is `{"status": "PRESENT", …}`, `{"status": "MISSING", "reason"}`
//! or `{"status": "UNSUPPORTED", "reason"}`. An input an instrument's entry
//! does not name takes the snapshot's `defaults` entry; one neither names is
//! `MISSING` ("not produced"). An instrument the snapshot does not list has
//! every input `MISSING` — never a value. A present input is `HEALTHY` or
//! `DEGRADED`; any other quality refuses the file (an absent value is stated by
//! the status, not by a quality). Amounts are whole units of the statement
//! currency (`i64`); EPS is exact (`raw`, `scale`). The four financials
//! fields the 2026-10-21 definitions added (`net_income_owners_ttm`,
//! `equity_owners`, `equity_owners_year_ago`, `lease_liabilities`) may be
//! absent — a snapshot written before the producer carried them; absent is
//! "not stated", never 0. A release states its `operating_income` and the
//! `operating_income_consensus` stored before it (`null` = none); the retired
//! `versus_estimate` is accepted only as `null` (every producer wrote `null`).
//! `disclosures` (the §7-2 thesis block list, 대표님 확정
//! 2026-09-27) holds every disclosure title filed in its span, dates within it.
//! `turnover` (② since the 2026-10-21 lead decision [U]) is the instrument's
//! median traded value and its sector's median off one core screen; a flow
//! record's `foreign_value`, `institution_value` (net amounts) and
//! `avg_traded_value_20d` may be absent — a snapshot written before the
//! producer carried them; absent is "not stated", never 0. The retired
//! `holdings` input (② before 2026-10-21; every producer wrote it
//! `UNSUPPORTED`) is accepted and not read, so the snapshots on disk stay
//! readable. Any other unknown field is refused, so a producer change cannot
//! pass silently.
//!
//! # Which snapshot a decision reads
//!
//! [`AccInputBook::admissible`]: the latest snapshot of the market whose
//! `produced_at_ns + ADMISSION_DELAY_NS` is at or before the decision instant.
//! The delay is longer than the runner's probe interval
//! (`runner::DAILY_PROBE_NS`), so a running host has read a file by the time
//! it is admissible and a replay of the same instants — which finds every file
//! already on disk — admits exactly the same one. A file whose
//! `produced_at_ns` is later than the instant the host first found it is
//! refused: an availability in the future is not a clock this reader can
//! honour.
//!
//! A file that does not parse is reported ([`AccInputBook::refused`]) and
//! skipped; the snapshots already held stay. The book keeps the latest
//! [`KEEP_PER_MARKET`] snapshots of each market.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use chrono::NaiveDate;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use stock_domain::market::MarketId;
use stock_domain::numeric::Fixed;
use stock_domain::quality::Quality;
use stock_strategy::accumulate::thesis::Disclosure;
use stock_strategy::accumulate::{
    Buyback, Catalyst, Coverage, Feed, Financials, FlowDay, HiddenGemInputs, Input, Release,
    Turnover,
};

/// `schema` of a snapshot file.
pub const ACC_INPUTS_SCHEMA: &str = "acc_inputs.v1";
/// File name suffix.
pub const ACC_INPUTS_SUFFIX: &str = ".acc_inputs.v1.json";
/// Delay between a snapshot's `produced_at_ns` and its admission (module doc):
/// two runner probe intervals.
pub const ADMISSION_DELAY_NS: i64 = 120_000_000_000;
/// Snapshots held per market.
pub const KEEP_PER_MARKET: usize = 3;
/// Largest file read (bytes).
pub const MAX_FILE_BYTES: u64 = 256 * 1024 * 1024;

/// One parsed snapshot.
#[derive(Debug)]
pub struct AccSnapshot {
    pub market: MarketId,
    pub as_of_date: NaiveDate,
    /// The instant the inputs describe: the as-of session's close.
    pub as_of_ns: i64,
    pub produced_at_ns: i64,
    /// `<MARKET>/<as_of_date>/<produced_at_ns>/<sha256 of the bytes, 16 hex>`.
    pub id: String,
    pub sources: Vec<SourceStatus>,
    instruments: BTreeMap<String, HiddenGemInputs>,
    defaults: HiddenGemInputs,
    statements: BTreeMap<String, Statements>,
}

/// Where an instrument's financials come from (the evidence a reader shows).
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct Statements {
    pub source_id: String,
    /// `CFS` | `OFS` (DART) or `US_GAAP` (SEC).
    pub basis: String,
    pub currency: String,
    pub period_end: NaiveDate,
    pub available_date: NaiveDate,
    /// Filing ids (DART `rcept_no`, SEC accession).
    pub filings: Vec<String>,
}

/// One source's run, as the producer reported it.
#[derive(Clone, Debug, Deserialize, serde::Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct SourceStatus {
    pub source_id: String,
    pub status: String,
    #[serde(default)]
    pub detail: Option<String>,
    #[serde(default)]
    pub complete_from: Option<NaiveDate>,
    #[serde(default)]
    pub revision: Option<String>,
}

impl AccSnapshot {
    /// The inputs of `instrument`: its entry, or every input missing.
    pub fn inputs(&self, instrument: &str) -> HiddenGemInputs {
        self.instruments
            .get(instrument)
            .cloned()
            .unwrap_or_else(|| {
                let missing = || "스냅샷 유니버스에 없는 종목".to_string();
                HiddenGemInputs {
                    financials: Input::Missing(missing()),
                    coverage: Input::Missing(missing()),
                    turnover: Input::Missing(missing()),
                    catalyst: Catalyst {
                        buybacks: Input::Missing(missing()),
                        insider: Input::Missing(missing()),
                        flows: Input::Missing(missing()),
                        earnings: Input::Missing(missing()),
                    },
                    disclosures: Input::Missing(missing()),
                }
            })
    }

    /// The provenance of `instrument`'s financials, when present.
    pub fn statements(&self, instrument: &str) -> Option<&Statements> {
        self.statements.get(instrument)
    }

    /// The instruments listed, in order.
    pub fn instruments(&self) -> impl Iterator<Item = &str> {
        self.instruments.keys().map(String::as_str)
    }

    /// Whether the snapshot lists `instrument`.
    pub fn lists(&self, instrument: &str) -> bool {
        self.instruments.contains_key(instrument)
    }

    /// Instruments listed.
    pub fn len(&self) -> usize {
        self.instruments.len()
    }

    /// Whether no instrument is listed.
    pub fn is_empty(&self) -> bool {
        self.instruments.is_empty()
    }

    /// The defaults every instrument takes for an input its entry omits.
    pub fn defaults(&self) -> &HiddenGemInputs {
        &self.defaults
    }

    /// Parses one file's bytes.
    pub fn parse(bytes: &[u8]) -> Result<AccSnapshot, String> {
        let wire: SnapshotWire = serde_json::from_slice(bytes)
            .map_err(|e| format!("not an {ACC_INPUTS_SCHEMA}: {e}"))?;
        if wire.schema != ACC_INPUTS_SCHEMA {
            return Err(format!(
                "schema {:?} is not {ACC_INPUTS_SCHEMA}",
                wire.schema
            ));
        }
        let market = match wire.market.as_str() {
            "KR" => MarketId::Kr,
            "US" => MarketId::Us,
            other => return Err(format!("market {other:?} is not KR or US")),
        };
        if wire.as_of_ns <= 0 || wire.produced_at_ns < wire.as_of_ns {
            return Err("produced_at_ns precedes as_of_ns, or a clock is not an instant".into());
        }
        let defaults = wire.defaults.unwrap_or_default();
        let resolve = |entry: &InstrumentWire| -> Result<HiddenGemInputs, String> {
            Ok(HiddenGemInputs {
                financials: pick(&entry.financials, &defaults.financials, financials)?,
                coverage: pick(&entry.coverage, &defaults.coverage, coverage)?,
                turnover: pick(&entry.turnover, &defaults.turnover, turnover)?,
                catalyst: Catalyst {
                    buybacks: pick(&entry.buybacks, &defaults.buybacks, buybacks)?,
                    insider: pick(&entry.insider, &defaults.insider, insider)?,
                    flows: pick(&entry.flows, &defaults.flows, flows)?,
                    earnings: pick(&entry.earnings, &defaults.earnings, earnings)?,
                },
                disclosures: pick(&entry.disclosures, &defaults.disclosures, disclosures)?,
            })
        };
        let mut instruments = BTreeMap::new();
        let mut statements = BTreeMap::new();
        for (id, entry) in &wire.instruments {
            if id.trim().is_empty() {
                return Err("a blank instrument id".into());
            }
            if let Some(InputWire::Present(f)) = &entry.financials {
                statements.insert(
                    id.clone(),
                    Statements {
                        source_id: f.source_id.clone(),
                        basis: f.basis.clone(),
                        currency: f.currency.clone(),
                        period_end: f.period_end,
                        available_date: f.available_date,
                        filings: f.filings.clone(),
                    },
                );
            }
            instruments.insert(
                id.clone(),
                resolve(entry).map_err(|e| format!("{id}: {e}"))?,
            );
        }
        let defaults = resolve(&InstrumentWire::default())?;
        let digest = hex::encode(Sha256::digest(bytes));
        Ok(AccSnapshot {
            market,
            as_of_date: wire.as_of_date,
            as_of_ns: wire.as_of_ns,
            produced_at_ns: wire.produced_at_ns,
            id: format!(
                "{}/{}/{}/{}",
                market.code(),
                wire.as_of_date,
                wire.produced_at_ns,
                &digest[..16]
            ),
            sources: wire.sources,
            instruments,
            defaults,
            statements,
        })
    }
}

// ── the book ────────────────────────────────────────────────────────────────

/// The snapshots a host holds, per market, and the files it refused.
#[derive(Clone, Debug, Default)]
pub struct AccInputBook {
    dir: Option<PathBuf>,
    snapshots: BTreeMap<&'static str, Vec<Arc<AccSnapshot>>>,
    /// File name → the instant it was first found (refusal of future clocks).
    seen: BTreeMap<String, i64>,
    refused: BTreeMap<String, String>,
}

impl AccInputBook {
    /// A book over `dir` (nothing read yet); `None` reads nothing, ever.
    pub fn new(dir: Option<PathBuf>) -> AccInputBook {
        AccInputBook {
            dir,
            ..AccInputBook::default()
        }
    }

    /// The directory read.
    pub fn dir(&self) -> Option<&Path> {
        self.dir.as_deref()
    }

    /// Reads the files not read yet (module doc), found at `now_ns`. A missing
    /// directory or market folder is no snapshot, not an error; a directory
    /// that cannot be listed is.
    pub fn refresh(&mut self, now_ns: i64) -> Result<(), String> {
        let Some(dir) = self.dir.clone() else {
            return Ok(());
        };
        for market in [MarketId::Kr, MarketId::Us] {
            let folder = dir.join(market.code());
            let entries = match fs::read_dir(&folder) {
                Ok(entries) => entries,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                Err(error) => return Err(format!("{}: {error}", folder.display())),
            };
            let mut names: Vec<String> = entries
                .filter_map(|entry| entry.ok())
                .filter_map(|entry| entry.file_name().into_string().ok())
                .filter(|name| name.ends_with(ACC_INPUTS_SUFFIX))
                .collect();
            names.sort();
            for name in names {
                let key = format!("{}/{name}", market.code());
                if self.seen.contains_key(&key) {
                    continue;
                }
                self.seen.insert(key.clone(), now_ns);
                match read(&folder.join(&name), market, now_ns) {
                    Ok(snapshot) => self.insert(snapshot),
                    Err(reason) => {
                        self.refused.insert(key, reason);
                    }
                }
            }
        }
        Ok(())
    }

    /// Adds a parsed snapshot (tests, and [`AccInputBook::refresh`]).
    pub fn insert(&mut self, snapshot: AccSnapshot) {
        let held = self.snapshots.entry(snapshot.market.code()).or_default();
        if held.iter().any(|s| s.id == snapshot.id) {
            return;
        }
        held.push(Arc::new(snapshot));
        held.sort_by_key(|s| s.produced_at_ns);
        let excess = held.len().saturating_sub(KEEP_PER_MARKET);
        held.drain(..excess);
    }

    /// The snapshot a decision of `market` at `at_ns` reads (module doc).
    pub fn admissible(&self, market: MarketId, at_ns: i64) -> Option<&Arc<AccSnapshot>> {
        self.snapshots.get(market.code())?.iter().rev().find(|s| {
            s.produced_at_ns
                .checked_add(ADMISSION_DELAY_NS)
                .is_some_and(|admitted| admitted <= at_ns)
        })
    }

    /// Every snapshot held for `market`, oldest first.
    pub fn held(&self, market: MarketId) -> &[Arc<AccSnapshot>] {
        self.snapshots
            .get(market.code())
            .map(Vec::as_slice)
            .unwrap_or_default()
    }

    /// Files refused, `MARKET/name` → why.
    pub fn refused(&self) -> &BTreeMap<String, String> {
        &self.refused
    }
}

fn read(path: &Path, market: MarketId, now_ns: i64) -> Result<AccSnapshot, String> {
    let size = fs::metadata(path).map_err(|e| e.to_string())?.len();
    if size > MAX_FILE_BYTES {
        return Err(format!("{size} bytes, above {MAX_FILE_BYTES}"));
    }
    let bytes = fs::read(path).map_err(|e| e.to_string())?;
    let snapshot = AccSnapshot::parse(&bytes)?;
    if snapshot.market != market {
        return Err(format!(
            "a {} snapshot in the {} folder",
            snapshot.market.code(),
            market.code()
        ));
    }
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default();
    let expected = format!(
        "{}.{}{ACC_INPUTS_SUFFIX}",
        snapshot.as_of_date, snapshot.produced_at_ns
    );
    if name != expected {
        return Err(format!("the file name is not {expected}"));
    }
    if snapshot.produced_at_ns > now_ns {
        return Err(format!(
            "produced_at_ns {} is after the instant the file was found ({now_ns})",
            snapshot.produced_at_ns
        ));
    }
    Ok(snapshot)
}

// ── wire ────────────────────────────────────────────────────────────────────

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SnapshotWire {
    schema: String,
    market: String,
    as_of_date: NaiveDate,
    as_of_ns: i64,
    produced_at_ns: i64,
    #[allow(dead_code)]
    producer: ProducerWire,
    sources: Vec<SourceStatus>,
    #[serde(default)]
    defaults: Option<InstrumentWire>,
    instruments: BTreeMap<String, InstrumentWire>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ProducerWire {
    #[allow(dead_code)]
    job: String,
    #[allow(dead_code)]
    version: String,
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct InstrumentWire {
    #[serde(default)]
    financials: Option<InputWire<FinancialsWire>>,
    #[serde(default)]
    coverage: Option<InputWire<CoverageWire>>,
    #[serde(default)]
    turnover: Option<InputWire<TurnoverWire>>,
    /// Retired 2026-10-21 (module doc): accepted, never read.
    #[serde(default, rename = "holdings")]
    _holdings: Option<serde::de::IgnoredAny>,
    #[serde(default)]
    buybacks: Option<InputWire<FeedWire<BuybackWire>>>,
    #[serde(default)]
    insider: Option<InputWire<FeedWire<NaiveDate>>>,
    #[serde(default)]
    flows: Option<InputWire<FeedWire<FlowWire>>>,
    #[serde(default)]
    earnings: Option<InputWire<FeedWire<ReleaseWire>>>,
    #[serde(default)]
    disclosures: Option<InputWire<FeedWire<DisclosureWire>>>,
}

/// `status` = `PRESENT` (the body, which states its `quality`), `MISSING` or
/// `UNSUPPORTED` (a reason).
#[derive(Clone, Deserialize)]
#[serde(
    tag = "status",
    rename_all = "SCREAMING_SNAKE_CASE",
    deny_unknown_fields
)]
enum InputWire<T> {
    Present(T),
    Missing { reason: String },
    Unsupported { reason: String },
}

/// What a present body states besides its data.
trait Stated {
    fn quality(&self) -> &str;
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct FinancialsWire {
    quality: String,
    source_id: String,
    basis: String,
    currency: String,
    period_end: NaiveDate,
    available_date: NaiveDate,
    #[serde(default)]
    filings: Vec<String>,
    operating_income_ttm: Option<i64>,
    operating_cash_flow_ttm: Option<i64>,
    net_income_ttm: Option<i64>,
    #[serde(default)]
    net_income_owners_ttm: Option<i64>,
    equity: Option<i64>,
    equity_year_ago: Option<i64>,
    #[serde(default)]
    equity_owners: Option<i64>,
    #[serde(default)]
    equity_owners_year_ago: Option<i64>,
    total_liabilities: Option<i64>,
    cash: Option<i64>,
    short_term_investments: Option<i64>,
    interest_bearing_debt: Option<i64>,
    #[serde(default)]
    lease_liabilities: Option<i64>,
    eps_quarter: Option<FixedWire>,
    eps_quarter_year_ago: Option<FixedWire>,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
struct FixedWire {
    raw: i64,
    scale: u8,
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct CoverageWire {
    quality: String,
    report_dates: Vec<NaiveDate>,
    census: Option<SpanWire>,
    #[serde(default)]
    #[allow(dead_code)]
    sources: Vec<String>,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
struct SpanWire {
    complete_from: NaiveDate,
    complete_through: NaiveDate,
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct TurnoverWire {
    quality: String,
    value: i64,
    currency: String,
    sector: String,
    sector_median: i64,
    sector_size: u32,
    trading_date: NaiveDate,
    source: String,
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct FeedWire<T> {
    quality: String,
    complete_from: NaiveDate,
    complete_through: NaiveDate,
    records: Vec<T>,
}

impl<T> FeedWire<T> {
    fn span(&self) -> Result<(NaiveDate, NaiveDate), String> {
        if self.complete_from > self.complete_through {
            return Err("complete_from is after complete_through".into());
        }
        Ok((self.complete_from, self.complete_through))
    }
}

impl Stated for FinancialsWire {
    fn quality(&self) -> &str {
        &self.quality
    }
}

impl Stated for CoverageWire {
    fn quality(&self) -> &str {
        &self.quality
    }
}

impl Stated for TurnoverWire {
    fn quality(&self) -> &str {
        &self.quality
    }
}

impl<T> Stated for FeedWire<T> {
    fn quality(&self) -> &str {
        &self.quality
    }
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct BuybackWire {
    disclosed: NaiveDate,
    acquisition_end: Option<NaiveDate>,
    purpose: String,
    #[allow(dead_code)]
    filing: String,
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct FlowWire {
    date: NaiveDate,
    foreign: i64,
    institution: i64,
    #[serde(default)]
    foreign_value: Option<i64>,
    #[serde(default)]
    institution_value: Option<i64>,
    #[serde(default)]
    avg_traded_value_20d: Option<i64>,
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct ReleaseWire {
    date: NaiveDate,
    #[serde(default)]
    versus_estimate: Option<String>,
    #[serde(default)]
    operating_income: Option<i64>,
    #[serde(default)]
    operating_income_consensus: Option<i64>,
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct DisclosureWire {
    date: NaiveDate,
    title: String,
    filing: String,
}

/// The entry's input, else the default's, else missing.
fn pick<W: Clone + Stated, T>(
    entry: &Option<InputWire<W>>,
    default: &Option<InputWire<W>>,
    convert: fn(W, Quality) -> Result<T, String>,
) -> Result<Input<T>, String> {
    let Some(wire) = entry.as_ref().or(default.as_ref()) else {
        return Ok(Input::Missing("생산되지 않음".to_string()));
    };
    Ok(match wire.clone() {
        InputWire::Present(body) => {
            let quality = Quality::from_code(body.quality()).map_err(|e| e.to_string())?;
            if !matches!(quality, Quality::Healthy | Quality::Degraded) {
                return Err(format!(
                    "a present input is {quality}; an absent value is a status"
                ));
            }
            Input::Present(convert(body, quality)?)
        }
        InputWire::Missing { reason } => Input::Missing(nonblank(reason)?),
        InputWire::Unsupported { reason } => Input::Unsupported(nonblank(reason)?),
    })
}

fn nonblank(reason: String) -> Result<String, String> {
    if reason.trim().is_empty() {
        Err("a blank reason".into())
    } else {
        Ok(reason)
    }
}

fn fixed(wire: Option<FixedWire>) -> Result<Option<Fixed>, String> {
    wire.map(|w| Fixed::new(w.raw, w.scale).map_err(|e| e.to_string()))
        .transpose()
}

fn financials(w: FinancialsWire, quality: Quality) -> Result<Financials, String> {
    if w.source_id.trim().is_empty() || w.basis.trim().is_empty() || w.currency.trim().is_empty() {
        return Err("financials name no source, basis or currency".into());
    }
    if w.available_date < w.period_end {
        return Err("financials available before their period ended".into());
    }
    Ok(Financials {
        operating_income_ttm: w.operating_income_ttm,
        operating_cash_flow_ttm: w.operating_cash_flow_ttm,
        net_income_ttm: w.net_income_ttm,
        net_income_owners_ttm: w.net_income_owners_ttm,
        equity: w.equity,
        equity_year_ago: w.equity_year_ago,
        equity_owners: w.equity_owners,
        equity_owners_year_ago: w.equity_owners_year_ago,
        total_liabilities: w.total_liabilities,
        cash: w.cash,
        short_term_investments: w.short_term_investments,
        interest_bearing_debt: w.interest_bearing_debt,
        lease_liabilities: w.lease_liabilities,
        eps_quarter: fixed(w.eps_quarter)?,
        eps_quarter_year_ago: fixed(w.eps_quarter_year_ago)?,
        quality,
    })
}

fn coverage(w: CoverageWire, quality: Quality) -> Result<Coverage, String> {
    if w.census
        .is_some_and(|span| span.complete_from > span.complete_through)
    {
        return Err("census complete_from is after complete_through".into());
    }
    Ok(Coverage {
        report_dates: w.report_dates,
        census: w
            .census
            .map(|span| (span.complete_from, span.complete_through)),
        quality,
    })
}

fn turnover(w: TurnoverWire, quality: Quality) -> Result<Turnover, String> {
    if w.sector.trim().is_empty() || w.currency.trim().is_empty() || w.source.trim().is_empty() {
        return Err("turnover names no sector, currency or source".into());
    }
    if w.value < 0 || w.sector_median < 0 || w.sector_size == 0 {
        return Err("turnover is negative or its sector is empty".into());
    }
    Ok(Turnover {
        value: w.value,
        currency: w.currency,
        sector: w.sector,
        sector_median: w.sector_median,
        sector_size: w.sector_size,
        trading_date: w.trading_date,
        source: w.source,
        quality,
    })
}

fn buybacks(w: FeedWire<BuybackWire>, quality: Quality) -> Result<Feed<Buyback>, String> {
    let (complete_from, complete_through) = w.span()?;
    Ok(Feed {
        complete_from,
        complete_through,
        records: w
            .records
            .into_iter()
            .map(|r| Buyback {
                disclosed: r.disclosed,
                acquisition_end: r.acquisition_end,
                purpose: r.purpose,
            })
            .collect(),
        quality,
    })
}

fn insider(w: FeedWire<NaiveDate>, quality: Quality) -> Result<Feed<NaiveDate>, String> {
    let (complete_from, complete_through) = w.span()?;
    Ok(Feed {
        complete_from,
        complete_through,
        records: w.records,
        quality,
    })
}

fn flows(w: FeedWire<FlowWire>, quality: Quality) -> Result<Feed<FlowDay>, String> {
    let (complete_from, complete_through) = w.span()?;
    let records: Vec<FlowDay> = w
        .records
        .into_iter()
        .map(|r| FlowDay {
            date: r.date,
            foreign: r.foreign,
            institution: r.institution,
            foreign_value: r.foreign_value,
            institution_value: r.institution_value,
            avg_traded_value_20d: r.avg_traded_value_20d,
        })
        .collect();
    if records.windows(2).any(|pair| pair[0].date >= pair[1].date) {
        return Err("flow sessions are not strictly ascending".into());
    }
    if records
        .first()
        .is_some_and(|first| first.date < complete_from)
        || records
            .last()
            .is_some_and(|last| last.date > complete_through)
    {
        return Err("a flow session lies outside complete_from ..= complete_through".into());
    }
    Ok(Feed {
        complete_from,
        complete_through,
        records,
        quality,
    })
}

fn earnings(w: FeedWire<ReleaseWire>, quality: Quality) -> Result<Feed<Release>, String> {
    let (complete_from, complete_through) = w.span()?;
    let mut records = Vec::with_capacity(w.records.len());
    for r in w.records {
        if let Some(other) = r.versus_estimate {
            return Err(format!(
                "versus_estimate {other:?} is retired — a release states operating_income and operating_income_consensus"
            ));
        }
        records.push(Release {
            date: r.date,
            operating_income: r.operating_income,
            consensus_before: r.operating_income_consensus,
        });
    }
    Ok(Feed {
        complete_from,
        complete_through,
        records,
        quality,
    })
}

fn disclosures(w: FeedWire<DisclosureWire>, quality: Quality) -> Result<Feed<Disclosure>, String> {
    let (complete_from, complete_through) = w.span()?;
    let mut records = Vec::with_capacity(w.records.len());
    for r in w.records {
        if r.date < complete_from || r.date > complete_through {
            return Err("a disclosure lies outside complete_from ..= complete_through".into());
        }
        if r.title.trim().is_empty() || r.filing.trim().is_empty() {
            return Err("a disclosure has a blank title or filing".into());
        }
        records.push(Disclosure {
            date: r.date,
            title: r.title,
            filing: r.filing,
        });
    }
    Ok(Feed {
        complete_from,
        complete_through,
        records,
        quality,
    })
}
