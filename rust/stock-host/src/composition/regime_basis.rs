//! The regime basis: which index an instrument's `STRATEGY.md` §5-3
//! `regime_mult` and `vol_mult` read, and each index's vol target (대표님
//! 2026-10-06, `docs/research/2026-10-05-owner-decisions.md` — 3번 미장 레짐
//! and "국장 변동성 목표도 같은 원칙"; `docs/research/2026-10-05-us-regime-design.md`
//! §2-1).
//!
//! A KR instrument reads the KR basis — the market's benchmark, KOSPI — or, where the table
//! names its listing board (`markets.KR.boards`, SB-56: KOSPI → `KOSPI`, KOSDAQ → `KOSDAQ`),
//! its board's index, from the bar store (`forecast_inputs.rs` "Boards", `runner.rs`; each
//! board's basis must be the deployment's board benchmark — `deploy init` refuses another);
//! a US instrument reads the
//! basis its NASDAQ screener sector picks, from the lake ([`RegimeBasisBook`]).
//! Either way the same §3-4 labeler and table over the basis's completed
//! daily bars, and the same realized volatility against the basis's own
//! target:
//!
//! | what | from |
//! |---|---|
//! | the basis | the deployment's table ([`RegimeBasisTable`], `python/stockbot_io/universe/regime_basis.v1.json`): KR `markets.KR.basis` (`KOSPI`, which must be the KR benchmark), by board `markets.KR.boards` (each the board's benchmark); US by sector — Technology · Telecommunications → `QQQ`, the other nine and Miscellaneous → `SPY`; a sector the table does not name, and no sector, → `markets.US.default_basis` (`SPY`) |
//! | the US sector | the S04 grade's membership snapshot (`derive_grade::sector_of`: the analysis lake's `nasdaq_screener` row knowable at the instant) |
//! | `regime_mult` | `compute_trend_state` over the basis's window (420 calendar days, today's bar never, 21-bar floor, the stale rule) — KR through `forecast_inputs::regime_of`, unchanged; US through `forecast_inputs::basis_regime_of`, the same steps |
//! | `vol_mult` | `clamp(target / realized, 1.0, 1.5)`, `realized` = `forecast_inputs::realized_vol_annual_pct` of the same window, `target` the table's — each basis's long-run median: `SPY` 12.4, `QQQ` 16.2 (2010–2026); `KOSPI` not measured yet. A basis whose target is `null` keeps its `vol` axis not ready (1.0) while its label is read — there is no default target |
//!
//! # Sector indexes (`stock_features::sector_context`, lead 46 2026-10-13: "KR·US 같은 깊이")
//!
//! The same table names each market's sector indexes — `markets.<M>.sector_indexes`: US the
//! NASDAQ screener sector → its Select Sector SPDR (`docs/research/2026-10-05-us-regime-design.md`
//! §2-1's table, `[U]`), KR the KIS 업종 code of the instrument's `kis_sector_master` row
//! (`sector_code`, its board's own index: `0013` KOSPI 전기·전자, `1028` KOSDAQ 전기·전자) → the
//! lake id of that 업종 index's daily lane (`KRIDX<code>`, `kr_sector_indexes.v1.json`). The
//! sector context reads an instrument's sector index, every sector index of its market and the
//! market's basis (KR `markets.KR.basis`, US `markets.US.default_basis`) from this book, only
//! while the table's `sector_indexes_approved` is `true` — the owner approves the sector → index
//! table (`us_reference_etfs.v1.json`'s note); until then every sector context reading is
//! `SECTOR_BASIS_NOT_APPROVED` and the book reads no sector lane. A sector index is context:
//! never a universe member, never a regime basis of the sizing axes.
//!
//! A sector lane's bar is read once its generation committed [`SECTOR_READ_LAG_NS`] before the
//! instant — the reference rows' admission delay (`derive_reference.rs`
//! `REFERENCE_ADMISSION_DELAY_NS`, 15 min) — and, as every basis bar here, only a session before
//! the instant's date: in the session a decision reads the previous settled close.
//!
//! # The table is data
//!
//! `stockctl deploy init` reads the file (`paths.regime_basis`, by default
//! the repository's), checks it here ([`RegimeBasisTable::parse`]) and writes
//! it into the shadow config with the file's sha256
//! (`runner.derivations.regime_basis`), which the shadow config's own digest
//! then pins: the runner never reads the repository file, and a change to it
//! takes a new deployment. A deployment without the key reads no basis: every
//! `vol_mult` is 1.0 `NOT_READY` in both markets, every US `regime_mult` too
//! (the KR `regime_mult` reads the benchmark as before).
//!
//! # The US bars: read from the lake, not common truth
//!
//! A US basis is context, never a universe member, and is not always the
//! market's benchmark (`QQQ` never is). [`RegimeBasisBook`] therefore reads
//! the US bases' rows of the canonical lake's `market=US/tf=D1` partitions
//! itself — each row through the daily feed's own conversion
//! (`lake_daily::daily_fact` → `HeldBar::from_d1`: the session, the market's
//! price scale, the PIT order), received at its generation's commit instant
//! (`IngestClock::GenerationCommit`, the shadow config's daily ingest) — at
//! boot and at every daily probe, re-reading only a partition whose committed
//! generation moved. A decision at `now` reads a bar once it occurred, was
//! available and was committed by `now`. `SPY` is also the US benchmark the
//! bar store holds (the S04 grade's market series); both read the same lake
//! rows, and the US sizing axes read only this book's.
//!
//! # A refused row
//!
//! A basis row the conversion refuses (`lake_daily.rs`, "A refused row") is
//! that basis's, not the partition's: the other bases of the partition are
//! read, and the refused session is kept with why — unless a converting row
//! of the same session at its revision or a later one supersedes it (a
//! restated session). A decision whose window
//! (`[today - 420 days, today)`) reaches a refused session it could know —
//! committed by `now` — reads the basis `NOT_READY`
//! ([`BasisNotReady::Refused`], the capital link's `regime_basis_refused`),
//! never a window with the session missing from it; one whose window lies
//! after it reads normally. The KR basis, read from the bar store, is refused
//! the same way (`forecast_inputs::benchmark_basis`). Each refusal is said
//! once, when its partition is read ([`RegimeBasisBook::take_refused`], the
//! runner's `REGIME_BASIS_ROW_REFUSED`).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use chrono::{Datelike, Duration, NaiveDate};
use serde::{Deserialize, Deserializer};
use serde_json::Value;
use stock_data::bar::Bar;
use stock_data::calendar::{MarketCalendar, local_datetime, market_tz};
use stock_data::regime::TrendState;
use stock_domain::market::MarketId;
use stock_lake::layout;
use stock_provider::orchestrator::registry::ProviderId;
use stock_runtime::config::digest;
use stock_stream::pipeline::{BARS_DATASET, read_committed_bars_of};

use super::bars::HeldBar;
use super::lake_daily::{daily_fact, provisional_session};
use super::plan::{BasisEvidence, BasisNotReady, BasisSector, Statistic};
use stock_features::regime_window::{REGIME_WINDOW_DAYS, WindowRefusal, basis_regime_of};

/// Schema id of the table file.
pub const REGIME_BASIS_SCHEMA: &str = "stockbot_regime_basis.v1";
/// The table's place in the repository (`paths.repo`), the deployment's
/// default.
pub const REGIME_BASIS_FILE: &str = "python/stockbot_io/universe/regime_basis.v1.json";
/// The route and provider the read rows are attributed to — labels of the
/// conversion only: no route of common truth carries them.
const BASIS_ROUTE: &str = "us-regime-basis";
const BASIS_PROVIDER: &str = "LAKE_D1";
/// The longest basis id (a raw ticker or index id).
const BASIS_ID_MAX: usize = 12;
/// How long after its generation's commit a sector lane's bar is read (module doc, "Sector
/// indexes"): the reference rows' admission delay.
pub const SECTOR_READ_LAG_NS: i64 = super::derive_reference::REFERENCE_ADMISSION_DELAY_NS;
/// Ids a basis may not take: the capital link states a basis as
/// `regime_basis_<id>` beside `regime_basis_bars`, `_stale`, `_insufficient`
/// and `_refused` (`plan.rs`, "Sizing"), and a label is unique per link.
const RESERVED_BASIS_IDS: [&str; 4] = ["BARS", "STALE", "INSUFFICIENT", "REFUSED"];

// ── the table ────────────────────────────────────────────────────────────────

/// `stockbot_regime_basis.v1`, as written. The free text is carried, not
/// read.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TableFile {
    schema: String,
    version: String,
    #[serde(default, rename = "decided")]
    _decided: Option<String>,
    #[serde(default, rename = "note")]
    _note: Option<String>,
    /// The owner's approval of the sector → index tables (module doc, "Sector indexes");
    /// absent = not approved.
    #[serde(default)]
    sector_indexes_approved: bool,
    /// Where the approval was given (carried, not read).
    #[serde(default, rename = "sector_indexes_decided")]
    _sector_indexes_decided: Option<String>,
    markets: MarketsFile,
    bases: BTreeMap<String, BasisFile>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct MarketsFile {
    #[serde(rename = "KR")]
    kr: KrFile,
    #[serde(rename = "US")]
    us: UsFile,
}

/// KR: the market's basis — its benchmark — and each listing board's (SB-56).
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct KrFile {
    basis: String,
    /// Listing board (`kis_sector_master` `board`) → its basis; absent = every KR instrument
    /// reads `basis`.
    #[serde(default)]
    boards: BTreeMap<String, String>,
    /// KIS 업종 code → the index lane's id; absent = none declared.
    #[serde(default)]
    sector_indexes: BTreeMap<String, String>,
}

/// US: the basis by sector.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct UsFile {
    /// The sector labels' source, `<source id>.sector` — must name
    /// [`super::derive_reference::US_SECTOR_SOURCE`] when stated (T4.12).
    #[serde(default)]
    sector_source: Option<String>,
    default_basis: String,
    sectors: BTreeMap<String, String>,
    /// NASDAQ screener sector → the sector index (ETF) lane's id; absent = none declared.
    #[serde(default)]
    sector_indexes: BTreeMap<String, String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BasisFile {
    /// Required, `null` included: `null` = not measured.
    #[serde(deserialize_with = "stated")]
    vol_target_annual_pct: Option<f64>,
    #[serde(default, rename = "measured")]
    _measured: Option<String>,
}

/// A key that must be present, `null` included (an omitted `Option` would
/// otherwise read as `None`, and pass for a statement).
fn stated<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(deserializer)
}

/// The deployment's basis table — the KR basis, the US sector → basis table —
/// and the per-basis vol targets (module doc), checked.
#[derive(Clone, Debug, PartialEq)]
pub struct RegimeBasisTable {
    version: String,
    sha256: String,
    kr_basis: String,
    kr_boards: BTreeMap<String, String>,
    default_basis: String,
    sectors: BTreeMap<String, String>,
    targets: BTreeMap<String, Option<f64>>,
    sector_indexes_approved: bool,
    kr_sector_indexes: BTreeMap<String, String>,
    us_sector_indexes: BTreeMap<String, String>,
}

/// How an instrument's sector picks its sector index ([`RegimeBasisTable::sector_index_of`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SectorIndexPick {
    /// The table names it.
    Index(String),
    /// The market's table declares no sector index at all.
    NotDeclared,
    /// The owner has not approved the tables (`sector_indexes_approved`).
    NotApproved,
    /// The instrument's sector (or code) is one the table names no index for.
    Unnamed(String),
}

impl RegimeBasisTable {
    /// The table of the file's `bytes`, its identity their sha256.
    ///
    /// # Errors
    ///
    /// Not JSON, or a table [`RegimeBasisTable::from_value`] refuses.
    pub fn parse(bytes: &[u8]) -> Result<RegimeBasisTable, String> {
        let value: Value = serde_json::from_slice(bytes).map_err(|error| error.to_string())?;
        RegimeBasisTable::from_value(&value, &digest(bytes))
    }

    /// The table of a parsed file, identified by `sha256` (the file's).
    ///
    /// # Errors
    ///
    /// A key outside the schema or one missing (a basis's
    /// `vol_target_annual_pct` included — `null` is a statement, absence is
    /// not; both markets); another schema; a blank version or sector; a basis
    /// id that is not 1–12 of `A-Z0-9`, or one whose capital link label
    /// another label already is (`BARS`, `STALE`, `INSUFFICIENT`); no basis; a
    /// target that is not a positive finite percent; the KR basis, a KR board (or a blank one),
    /// a sector or the US default naming a basis the table does not hold; a `sha256` that
    /// is not 64 lowercase hex digits.
    pub fn from_value(value: &Value, sha256: &str) -> Result<RegimeBasisTable, String> {
        let file = TableFile::deserialize(value).map_err(|error| error.to_string())?;
        if file.schema != REGIME_BASIS_SCHEMA {
            return Err(format!(
                "schema `{}` is not {REGIME_BASIS_SCHEMA}",
                file.schema
            ));
        }
        if file.version.trim().is_empty() {
            return Err("a blank version".into());
        }
        if sha256.len() != 64
            || !sha256
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        {
            return Err(format!("sha256 `{sha256}` is not 64 lowercase hex digits"));
        }
        if file.bases.is_empty() {
            return Err("no basis".into());
        }
        let mut targets = BTreeMap::new();
        for (id, basis) in &file.bases {
            if id.is_empty()
                || id.len() > BASIS_ID_MAX
                || !id
                    .bytes()
                    .all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit())
            {
                return Err(format!("basis `{id}` is not 1–{BASIS_ID_MAX} of A-Z0-9"));
            }
            if RESERVED_BASIS_IDS.contains(&id.as_str()) {
                return Err(format!(
                    "basis `{id}` would state a capital link label the link already has"
                ));
            }
            if let Some(target) = basis.vol_target_annual_pct
                && !(target.is_finite() && target > 0.0)
            {
                return Err(format!(
                    "basis {id}: vol_target_annual_pct {target} is not a positive percent"
                ));
            }
            targets.insert(id.clone(), basis.vol_target_annual_pct);
        }
        let MarketsFile { kr, us } = file.markets;
        if !targets.contains_key(&kr.basis) {
            return Err(format!(
                "markets.KR.basis `{}` is not a basis of the table",
                kr.basis
            ));
        }
        for (board, basis) in &kr.boards {
            if board.trim().is_empty() {
                return Err("markets.KR.boards: a blank board".into());
            }
            if !targets.contains_key(basis) {
                return Err(format!(
                    "markets.KR.boards: board `{board}` names `{basis}`, not a basis of the table"
                ));
            }
        }
        // The sector keys are the labels of the runner's US sector source: a file naming another
        // source states a basis table for sectors the runner does not read (T4.12).
        let us_sector_source = format!("{}.sector", super::derive_reference::US_SECTOR_SOURCE.id());
        if let Some(stated) = &us.sector_source
            && *stated != us_sector_source
        {
            return Err(format!(
                "markets.US.sector_source `{stated}` is not the runner's US sector source \
                 `{us_sector_source}` (derive_reference::US_SECTOR_SOURCE)"
            ));
        }
        if !targets.contains_key(&us.default_basis) {
            return Err(format!(
                "markets.US.default_basis `{}` is not a basis of the table",
                us.default_basis
            ));
        }
        for (sector, basis) in &us.sectors {
            if sector.trim().is_empty() {
                return Err("a blank sector".into());
            }
            if !targets.contains_key(basis) {
                return Err(format!(
                    "sector `{sector}` names `{basis}`, not a basis of the table"
                ));
            }
        }
        for (market, indexes) in [("KR", &kr.sector_indexes), ("US", &us.sector_indexes)] {
            for (sector, index) in indexes {
                if sector.trim().is_empty() {
                    return Err(format!("markets.{market}.sector_indexes: a blank sector"));
                }
                if index.is_empty()
                    || index.len() > BASIS_ID_MAX
                    || !index
                        .bytes()
                        .all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit())
                {
                    return Err(format!(
                        "markets.{market}.sector_indexes: `{index}` is not 1–{BASIS_ID_MAX} of \
                         A-Z0-9"
                    ));
                }
                if targets.contains_key(index) {
                    return Err(format!(
                        "markets.{market}.sector_indexes: `{index}` is a regime basis — a sector \
                         index is context only"
                    ));
                }
            }
        }
        if let Some(code) = kr
            .sector_indexes
            .keys()
            .find(|code| code.len() != 4 || !code.bytes().all(|byte| byte.is_ascii_digit()))
        {
            return Err(format!(
                "markets.KR.sector_indexes: `{code}` is not a four-digit KIS 업종 code"
            ));
        }
        Ok(RegimeBasisTable {
            version: file.version,
            sha256: sha256.to_owned(),
            kr_basis: kr.basis,
            kr_boards: kr.boards,
            default_basis: us.default_basis,
            sectors: us.sectors,
            targets,
            sector_indexes_approved: file.sector_indexes_approved,
            kr_sector_indexes: kr.sector_indexes,
            us_sector_indexes: us.sector_indexes,
        })
    }

    /// The file's `version`.
    pub fn version(&self) -> &str {
        &self.version
    }

    /// The file's sha256.
    pub fn sha256(&self) -> &str {
        &self.sha256
    }

    /// Every basis the table holds.
    pub fn bases(&self) -> BTreeSet<&str> {
        self.targets.keys().map(String::as_str).collect()
    }

    /// The bases a US instrument may read: the default and every sector's.
    pub fn us_bases(&self) -> BTreeSet<&str> {
        self.sectors
            .values()
            .map(String::as_str)
            .chain([self.default_basis.as_str()])
            .collect()
    }

    /// The KR basis: the KR benchmark — every KR instrument's where the table names no board.
    pub fn kr_basis(&self) -> &str {
        &self.kr_basis
    }

    /// The KR basis of listing board `board` (SB-56, module doc); `None` = the table names none
    /// for it.
    pub fn kr_board_basis(&self, board: &str) -> Option<&str> {
        self.kr_boards.get(board).map(String::as_str)
    }

    /// Whether `basis` is a KR instrument's: the KR basis or a board's.
    pub fn is_kr_basis(&self, basis: &str) -> bool {
        self.kr_basis == basis || self.kr_boards.values().any(|named| named == basis)
    }

    /// The US basis `sector` picks (module doc), and how.
    pub fn basis_of(&self, sector: Option<&str>) -> (&str, BasisSector) {
        match sector {
            None => (&self.default_basis, BasisSector::Absent),
            Some(sector) => match self.sectors.get(sector) {
                Some(basis) => (basis, BasisSector::Mapped),
                None => (&self.default_basis, BasisSector::Unmapped),
            },
        }
    }

    /// `basis`'s vol target, percent; `None` = not measured (or not a basis).
    pub fn vol_target_annual_pct(&self, basis: &str) -> Option<f64> {
        self.targets.get(basis).copied().flatten()
    }

    /// `market`'s sector → sector index table (KR keyed by KIS 업종 code, US by NASDAQ sector).
    fn sector_index_table(&self, market: MarketId) -> &BTreeMap<String, String> {
        match market {
            MarketId::Kr => &self.kr_sector_indexes,
            _ => &self.us_sector_indexes,
        }
    }

    /// The basis a market's sector context is measured against: KR the KR basis, US the
    /// default basis (`SPY`).
    pub fn market_basis(&self, market: MarketId) -> &str {
        match market {
            MarketId::Kr => &self.kr_basis,
            _ => &self.default_basis,
        }
    }

    /// Whether the owner approved the sector → index tables (module doc, "Sector indexes").
    pub fn sector_indexes_approved(&self) -> bool {
        self.sector_indexes_approved
    }

    /// Every sector index of `market` (one lane each), whatever the approval.
    pub fn sector_indexes(&self, market: MarketId) -> BTreeSet<&str> {
        self.sector_index_table(market)
            .values()
            .map(String::as_str)
            .collect()
    }

    /// The sector index of an instrument of `market` whose sector key is `key` (KR its KIS 업종
    /// code, US its NASDAQ sector), or why none. An instrument without a key is the caller's
    /// `SECTOR_UNMAPPED`.
    pub fn sector_index_of(&self, market: MarketId, key: &str) -> SectorIndexPick {
        let table = self.sector_index_table(market);
        if table.is_empty() {
            return SectorIndexPick::NotDeclared;
        }
        if !self.sector_indexes_approved {
            return SectorIndexPick::NotApproved;
        }
        match table.get(key) {
            Some(index) => SectorIndexPick::Index(index.clone()),
            None => SectorIndexPick::Unnamed(key.to_owned()),
        }
    }

    /// The lanes the book reads for `market`: its regime bases, and — while the owner's approval
    /// stands — its sector indexes and the basis they are measured against.
    fn wanted(&self, market: MarketId) -> BTreeSet<String> {
        let mut wanted: BTreeSet<String> = match market {
            MarketId::Kr => BTreeSet::new(),
            _ => self.us_bases().into_iter().map(str::to_owned).collect(),
        };
        if self.sector_indexes_approved && !self.sector_index_table(market).is_empty() {
            wanted.extend(self.sector_indexes(market).into_iter().map(str::to_owned));
            wanted.insert(self.market_basis(market).to_owned());
        }
        wanted
    }
}

// ── the bars ─────────────────────────────────────────────────────────────────

/// What a US instrument's §5-3 axes read of its basis at an instant
/// ([`RegimeBasisBook::read`]).
#[derive(Clone, Debug, PartialEq)]
pub struct BasisRead {
    /// The basis's §3-4 trend label; `None` = not decided.
    pub regime: Option<TrendState>,
    /// The basis's realized annual volatility, percent; `None` = not read.
    pub realized_vol_annual_pct: Option<f64>,
    /// What the capital link states of it.
    pub evidence: BasisEvidence,
}

/// One `D1` partition's basis bars, as committed at `generation`.
#[derive(Debug)]
struct BasisPartition {
    generation: u64,
    /// The generation's commit instant: when its refusals became knowable.
    committed_at_ns: i64,
    bars: BTreeMap<String, Vec<HeldBar>>,
    /// Basis -> its refused sessions, each with why (module doc, "A refused
    /// row").
    refused: BTreeMap<String, BTreeMap<NaiveDate, String>>,
}

/// The deployment's table and its bases' completed daily bars, read from the
/// canonical lake (module doc, "The bars").
#[derive(Debug, Default)]
pub struct RegimeBasisBook {
    root: Option<PathBuf>,
    table: Option<RegimeBasisTable>,
    partitions: BTreeMap<String, BasisPartition>,
    /// Refusals read and not said yet ([`RegimeBasisBook::take_refused`]).
    unsaid: Vec<String>,
    /// Each market's sector lanes as last built ([`RegimeBasisBook::sector_lanes`]).
    lane_cache: Mutex<BTreeMap<&'static str, LaneCache>>,
}

/// A market's sector lanes, built once for the span of instants they stay the same: the
/// partitions' generations they were read from, and the instants they hold for.
#[derive(Debug)]
struct LaneCache {
    /// `(partition, committed generation)` of the market's partitions read.
    partitions: Vec<(String, u64)>,
    /// The instant they were built at, and the first later instant a bar or a refusal of them
    /// becomes knowable or the local date turns: the lanes hold for `[built_ns, valid_until_ns)`.
    built_ns: i64,
    valid_until_ns: i64,
    lanes: Arc<BTreeMap<String, LaneRead>>,
}

impl RegimeBasisBook {
    /// A book over the canonical lake at `root` (`None` = no lake: no bar)
    /// for the deployment's `table` (`None` = no basis is read).
    pub fn new(root: Option<PathBuf>, table: Option<RegimeBasisTable>) -> RegimeBasisBook {
        RegimeBasisBook {
            root,
            table,
            partitions: BTreeMap::new(),
            unsaid: Vec::new(),
            lane_cache: Mutex::new(BTreeMap::new()),
        }
    }

    /// The deployment's table, when it names one.
    pub fn table(&self) -> Option<&RegimeBasisTable> {
        self.table.as_ref()
    }

    /// Reads the `market=US/tf=D1` partitions of the window ending at `now_ns`'s
    /// US date (the months its 420 days reach) whose committed generation
    /// moved since they were read — `calendar` the US boot calendar — and
    /// drops those that left it. The partitions read; nothing without a table
    /// or a lake.
    ///
    /// A basis row the conversion refuses does not fail its partition
    /// (module doc, "A refused row"): it is kept refused, and said once
    /// ([`RegimeBasisBook::take_refused`]).
    ///
    /// # Errors
    ///
    /// Every partition that could not be read, joined; what was read of it
    /// before stays.
    pub fn refresh(&mut self, calendar: &dyn MarketCalendar, now_ns: i64) -> Result<usize, String> {
        self.refresh_market(MarketId::Us, calendar, now_ns)
    }

    /// [`RegimeBasisBook::refresh`] for `market`'s partitions — `calendar` its boot calendar.
    /// KR holds no regime basis here (its sizing reads the bar store): KR reads only its sector
    /// lanes and its basis, and only while the owner's approval of the sector tables stands
    /// (module doc, "Sector indexes"); nothing otherwise.
    ///
    /// # Errors
    ///
    /// As [`RegimeBasisBook::refresh`].
    pub fn refresh_market(
        &mut self,
        market: MarketId,
        calendar: &dyn MarketCalendar,
        now_ns: i64,
    ) -> Result<usize, String> {
        let (Some(root), Some(table)) = (self.root.clone(), self.table.as_ref()) else {
            return Ok(0);
        };
        let wanted = table.wanted(market);
        let prefix = format!("market={}/", market.code());
        let today = local_datetime(now_ns, market_tz(market)).date_naive();
        let window = if wanted.is_empty() {
            BTreeSet::new()
        } else {
            window_partitions(market, today)
        };
        self.partitions
            .retain(|partition, _| !partition.starts_with(&prefix) || window.contains(partition));
        let mut read = 0;
        let mut problems = Vec::new();
        for partition in &window {
            match self.read_partition(&root, partition, &wanted, market, calendar) {
                Ok(true) => read += 1,
                Ok(false) => {}
                Err(problem) => problems.push(problem),
            }
        }
        if problems.is_empty() {
            Ok(read)
        } else {
            Err(problems.join("; "))
        }
    }

    /// One partition, when its committed generation moved: `true` when read.
    fn read_partition(
        &mut self,
        root: &Path,
        partition: &str,
        wanted: &BTreeSet<String>,
        market: MarketId,
        calendar: &dyn MarketCalendar,
    ) -> Result<bool, String> {
        let what = |error: String| format!("{BARS_DATASET}/{partition}: {error}");
        let dir = layout::partition_dir(root, BARS_DATASET, partition)
            .map_err(|error| what(error.to_string()))?;
        let Some(current) = layout::read_current(&dir).map_err(|error| what(error.to_string()))?
        else {
            self.partitions.remove(partition);
            return Ok(false);
        };
        if self
            .partitions
            .get(partition)
            .is_some_and(|held| held.generation == current)
        {
            return Ok(false);
        }
        // Only the bases' rows decoded (DESK-1101 P3-4: the whole US month, ~120 k rows, was
        // decoded to keep a handful): the `D1` rule is per instrument and session, so the
        // bases' rows are the ones the whole read gives (`read_committed_bars_of`).
        let Some(committed) = read_committed_bars_of(root, partition, wanted)
            .map_err(|error| what(error.to_string()))?
        else {
            self.partitions.remove(partition);
            return Ok(false);
        };
        if !committed.quarantined.is_empty() {
            return Err(what(format!(
                "generation {} has files that did not verify",
                committed.generation
            )));
        }
        let provider = ProviderId::new(BASIS_PROVIDER).map_err(|error| what(error.to_string()))?;
        let tz = market_tz(market);
        let mut bars: BTreeMap<String, Vec<HeldBar>> = BTreeMap::new();
        // (basis, session) → the newest revision read, and the refusals.
        let mut converted: BTreeMap<(String, NaiveDate), u32> = BTreeMap::new();
        let mut refusals: Vec<(String, NaiveDate, u32, String)> = Vec::new();
        // A provisional US row is not its session's bar (`lake_daily.rs`, "A provisional
        // row"): the basis reads the session from its final revision on, as the lanes do.
        for row in committed
            .rows
            .iter()
            .filter(|row| wanted.contains(&row.instrument_id))
            .filter(|row| provisional_session(row, calendar).is_none())
        {
            // The daily feed's conversion, then the store's bar: a refusal of
            // either is the basis's session, not the partition's (module doc,
            // "A refused row").
            let held = daily_fact(
                row,
                calendar,
                BASIS_ROUTE,
                provider.clone(),
                committed.committed_at_ns,
            )
            .map_err(|error| error.to_string())
            .and_then(|fact| {
                HeldBar::from_d1(&fact, calendar)
                    .map_err(|error| format!("{} at {}: {error:?}", row.instrument_id, row.ts_ns))
            });
            let session = local_datetime(row.ts_ns, tz).date_naive();
            match held {
                Ok(held) => {
                    let newest = converted
                        .entry((row.instrument_id.clone(), session))
                        .or_insert(row.revision);
                    *newest = (*newest).max(row.revision);
                    bars.entry(row.instrument_id.clone())
                        .or_default()
                        .push(held);
                }
                Err(reason) => {
                    refusals.push((row.instrument_id.clone(), session, row.revision, reason));
                }
            }
        }
        // A refusal a converting row of the same session at its revision or
        // a later one supersedes is none (`lake_daily.rs`, "A refused row":
        // a restated session reads at its newer revision).
        let mut refused: BTreeMap<String, BTreeMap<NaiveDate, String>> = BTreeMap::new();
        for (basis, session, revision, reason) in refusals {
            if converted
                .get(&(basis.clone(), session))
                .is_some_and(|newest| *newest >= revision)
            {
                continue;
            }
            self.unsaid.push(format!(
                "{basis} {session} ({BARS_DATASET}/{partition} generation {}): {reason}",
                committed.generation
            ));
            refused.entry(basis).or_default().insert(session, reason);
        }
        self.partitions.insert(
            partition.to_owned(),
            BasisPartition {
                generation: committed.generation,
                committed_at_ns: committed.committed_at_ns,
                bars,
                refused,
            },
        );
        Ok(true)
    }

    /// The refusals read since the last call, one line each (`<basis>
    /// <session> (<partition> generation <g>): <why>`) — what the runner's
    /// probe reports (`REGIME_BASIS_ROW_REFUSED`), once.
    pub fn take_refused(&mut self) -> Vec<String> {
        std::mem::take(&mut self.unsaid)
    }

    /// The newest session of `basis` refused in `[earliest, today)` that a
    /// decision at `now_ns` could know, with why.
    fn refused_in(
        &self,
        basis: &str,
        earliest: NaiveDate,
        today: NaiveDate,
        now_ns: i64,
    ) -> Option<(NaiveDate, &str)> {
        self.partitions
            .values()
            .filter(|partition| partition.committed_at_ns <= now_ns)
            .filter_map(|partition| partition.refused.get(basis))
            .flatten()
            .filter(|(session, _)| **session >= earliest && **session < today)
            .map(|(session, reason)| (*session, reason.as_str()))
            .max_by_key(|(session, _)| *session)
    }

    /// What a US instrument of `sector` (`None` = not known) reads of its
    /// basis at `now_ns` — `calendar` the US boot calendar; `None` without a
    /// table (module doc).
    pub fn read(
        &self,
        sector: Option<&str>,
        calendar: &dyn MarketCalendar,
        now_ns: i64,
    ) -> Option<BasisRead> {
        let table = self.table.as_ref()?;
        let (basis, how) = table.basis_of(sector);
        let tz = market_tz(MarketId::Us);
        let today = local_datetime(now_ns, tz).date_naive();
        let mut dated: Vec<(NaiveDate, Bar)> = self
            .partitions
            .values()
            .filter_map(|partition| partition.bars.get(basis))
            .flatten()
            .filter(|held| {
                held.provenance.occurred_at_ns <= now_ns
                    && held.provenance.available_at_ns <= now_ns
                    && held.provenance.ingested_at_ns <= now_ns
            })
            .map(|held| (local_datetime(held.bar.ts_ns(), tz).date_naive(), held.bar))
            .collect();
        dated.sort_by_key(|(date, _)| *date);
        let earliest = today - Duration::days(REGIME_WINDOW_DAYS);
        let newest_before = |dated: &[(NaiveDate, Bar)]| {
            dated
                .iter()
                .map(|(date, _)| *date)
                .rfind(|date| *date >= earliest && *date < today)
        };
        let (regime, realized, bars, as_of, not_ready) =
            match self.refused_in(basis, earliest, today, now_ns) {
                // The window reaches a refused session (module doc, "A
                // refused row"): not read, never read without it.
                Some(_) => (
                    None,
                    None,
                    dated
                        .iter()
                        .filter(|(date, _)| *date >= earliest && *date < today)
                        .count(),
                    newest_before(&dated),
                    Some(BasisNotReady::Refused),
                ),
                None => match basis_regime_of(&dated, today, calendar) {
                    Ok(reading) => (
                        reading.trend,
                        reading.realized_vol_annual_pct,
                        reading.bars,
                        Some(reading.as_of),
                        None,
                    ),
                    Err(WindowRefusal::Insufficient { bars }) => (
                        None,
                        None,
                        bars,
                        newest_before(&dated),
                        Some(BasisNotReady::Insufficient),
                    ),
                    Err(WindowRefusal::Stale { bars, newest }) => {
                        (None, None, bars, Some(newest), Some(BasisNotReady::Stale))
                    }
                    Err(WindowRefusal::Refused { bars, .. }) => (
                        None,
                        None,
                        bars,
                        newest_before(&dated),
                        Some(BasisNotReady::Refused),
                    ),
                },
            };
        Some(BasisRead {
            regime,
            realized_vol_annual_pct: realized,
            evidence: BasisEvidence {
                basis: basis.to_owned(),
                sector: how,
                bars,
                as_of,
                vol_target_annual_pct: table.vol_target_annual_pct(basis).map(Statistic),
                not_ready,
            },
        })
    }
}

/// One sector-context lane — a sector index or the basis it is measured against — as a
/// decision may read it ([`RegimeBasisBook::lane`]).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LaneRead {
    /// Its bars of the sessions before the instant's local date, each read
    /// [`SECTOR_READ_LAG_NS`] after its generation committed, oldest first, one per session.
    pub bars: Vec<Bar>,
    /// The newest refused session of the window ([`REGIME_WINDOW_DAYS`]) the decision could
    /// know, with why: a lane with one is not read (module doc, "A refused row").
    pub refused: Option<(NaiveDate, String)>,
}

impl RegimeBasisBook {
    /// `id`'s lane of `market` as a decision at `now_ns` reads it (module doc, "Sector
    /// indexes"): only the partitions [`RegimeBasisBook::refresh_market`] read for it, so an
    /// empty lane is one the lake (or the approval) gives nothing of.
    pub fn lane(&self, market: MarketId, id: &str, now_ns: i64) -> LaneRead {
        let prefix = format!("market={}/", market.code());
        let prefix = prefix.as_str();
        let tz = market_tz(market);
        let today = local_datetime(now_ns, tz).date_naive();
        let earliest = today - Duration::days(REGIME_WINDOW_DAYS);
        let mine = || {
            self.partitions
                .iter()
                .filter(move |(partition, _)| partition.starts_with(prefix))
                .map(|(_, held)| held)
        };
        let mut dated: BTreeMap<NaiveDate, (u32, Bar)> = BTreeMap::new();
        for held in mine()
            .filter_map(|partition| partition.bars.get(id))
            .flatten()
            .filter(|held| {
                held.provenance.occurred_at_ns <= now_ns
                    && held.provenance.available_at_ns <= now_ns
                    && held
                        .provenance
                        .ingested_at_ns
                        .saturating_add(SECTOR_READ_LAG_NS)
                        <= now_ns
            })
        {
            let date = local_datetime(held.bar.ts_ns(), tz).date_naive();
            // One bar per session, its newest revision read.
            if date < today
                && dated
                    .get(&date)
                    .is_none_or(|(revision, _)| *revision < held.provenance.revision)
            {
                dated.insert(date, (held.provenance.revision, held.bar));
            }
        }
        let refused = mine()
            .filter(|partition| {
                partition.committed_at_ns.saturating_add(SECTOR_READ_LAG_NS) <= now_ns
            })
            .filter_map(|partition| partition.refused.get(id))
            .flatten()
            .filter(|(session, _)| **session >= earliest && **session < today)
            .max_by_key(|(session, _)| **session)
            .map(|(session, reason)| (*session, reason.clone()));
        LaneRead {
            bars: dated.into_values().map(|(_, bar)| bar).collect(),
            refused,
        }
    }

    /// Every sector index lane of `market` and its basis's ([`RegimeBasisBook::lane`]) as a
    /// decision at `now_ns` reads them — built once per span they stay the same (lead 46: no
    /// judging latency): again only when a partition's committed generation moved, a held bar
    /// or refusal became knowable, or the local date turned. `None` without a table.
    pub fn sector_lanes(
        &self,
        market: MarketId,
        now_ns: i64,
    ) -> Option<Arc<BTreeMap<String, LaneRead>>> {
        let table = self.table.as_ref()?;
        let mut ids: BTreeSet<&str> = table.sector_indexes(market);
        ids.insert(table.market_basis(market));
        let prefix = format!("market={}/", market.code());
        let partitions: Vec<(String, u64)> = self
            .partitions
            .iter()
            .filter(|(partition, _)| partition.starts_with(&prefix))
            .map(|(partition, held)| (partition.clone(), held.generation))
            .collect();
        let mut cache = self
            .lane_cache
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(held) = cache.get(market.code())
            && held.partitions == partitions
            && held.built_ns <= now_ns
            && now_ns < held.valid_until_ns
        {
            return Some(Arc::clone(&held.lanes));
        }
        let lanes: Arc<BTreeMap<String, LaneRead>> = Arc::new(
            ids.iter()
                .map(|id| ((*id).to_owned(), self.lane(market, id, now_ns)))
                .collect(),
        );
        cache.insert(
            market.code(),
            LaneCache {
                partitions,
                built_ns: now_ns,
                valid_until_ns: self.next_change(market, &ids, now_ns),
                lanes: Arc::clone(&lanes),
            },
        );
        Some(lanes)
    }

    /// The first instant after `now_ns` at which [`RegimeBasisBook::lane`] of one of `ids` could
    /// read differently with the partitions unchanged: a held bar or a partition's refusals
    /// becoming knowable, or `market`'s next local midnight (the sessions "before today" and
    /// the window move).
    fn next_change(&self, market: MarketId, ids: &BTreeSet<&str>, now_ns: i64) -> i64 {
        use chrono::TimeZone;
        let tz = market_tz(market);
        let today = local_datetime(now_ns, tz).date_naive();
        let mut next = today
            .succ_opt()
            .and_then(|day| day.and_hms_opt(0, 0, 0))
            .and_then(|midnight| tz.from_local_datetime(&midnight).earliest())
            .and_then(|midnight| midnight.timestamp_nanos_opt())
            .unwrap_or(now_ns.saturating_add(3_600_000_000_000));
        let prefix = format!("market={}/", market.code());
        for (_, partition) in self
            .partitions
            .iter()
            .filter(|(partition, _)| partition.starts_with(&prefix))
        {
            let committed = partition.committed_at_ns.saturating_add(SECTOR_READ_LAG_NS);
            if committed > now_ns {
                next = next.min(committed);
            }
            for held in ids
                .iter()
                .filter_map(|id| partition.bars.get(*id))
                .flatten()
            {
                let knowable = held
                    .provenance
                    .occurred_at_ns
                    .max(held.provenance.available_at_ns)
                    .max(
                        held.provenance
                            .ingested_at_ns
                            .saturating_add(SECTOR_READ_LAG_NS),
                    );
                if knowable > now_ns {
                    next = next.min(knowable);
                }
            }
        }
        next
    }
}

/// `market=<M>/tf=D1/period=YYYY-MM` of every month the regime window ending
/// at `today` reaches.
fn window_partitions(market: MarketId, today: NaiveDate) -> BTreeSet<String> {
    let first = today - Duration::days(REGIME_WINDOW_DAYS);
    let mut out = BTreeSet::new();
    let (mut year, mut month) = (first.year(), first.month());
    while (year, month) <= (today.year(), today.month()) {
        out.insert(format!(
            "market={}/tf=D1/period={year:04}-{month:02}",
            market.code()
        ));
        if month == 12 {
            year += 1;
            month = 1;
        } else {
            month += 1;
        }
    }
    out
}
