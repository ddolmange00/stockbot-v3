//! The US regime basis: which index a US instrument's `STRATEGY.md` §5-3
//! `regime_mult` and `vol_mult` read (대표님 2026-10-06,
//! `docs/research/2026-10-05-owner-decisions.md` — 3번 미장 레짐;
//! `docs/research/2026-10-05-us-regime-design.md` §2-1).
//!
//! KR reads its benchmark (KOSPI) for every instrument (`forecast_inputs.rs`,
//! untouched here). A US instrument reads the basis its NASDAQ screener
//! sector picks — the same §3-4 labeler and table over the basis's completed
//! daily bars, and the same realized volatility against the basis's own
//! target:
//!
//! | what | from |
//! |---|---|
//! | sector → basis | the deployment's table ([`RegimeBasisTable`], `python/stockbot_io/universe/us_regime_basis.v1.json`): Technology · Telecommunications → `QQQ`, the other nine and Miscellaneous → `SPY`; a sector the table does not name, and no sector, → its `default_basis` (`SPY`) |
//! | the sector | the S04 grade's membership snapshot (`derive_grade::sector_of`: the analysis lake's `nasdaq_screener` row knowable at the instant) |
//! | `regime_mult` | `forecast_inputs::basis_regime_of` → `compute_trend_state` over the basis's window (420 calendar days, today's bar never, 21-bar floor, the stale rule) |
//! | `vol_mult` | `clamp(target / realized, 1.0, 1.5)`, `realized` = `forecast_inputs::realized_vol_annual_pct` of the same window, `target` the table's — `SPY` 12.4 (measured 2010–2026), `QQQ` not measured (`null`): its `vol` axis stays not ready while its label is read |
//!
//! Sector ETFs (`us_reference_etfs.v1.json`) are observed elsewhere, weight 0;
//! nothing here reads them.
//!
//! # The table is data
//!
//! `stockctl deploy init` reads the file (`paths.us_regime_basis`, by default
//! the repository's), checks it here ([`RegimeBasisTable::parse`]) and writes
//! it into the shadow config with the file's sha256
//! (`runner.derivations.us_regime_basis`), which the shadow config's own
//! digest then pins: the runner never reads the repository file, and a change
//! to it takes a new deployment. A deployment without the key reads no basis:
//! every US `regime_mult` and `vol_mult` is 1.0 `NOT_READY`, as before.
//!
//! # The bars: read from the lake, not common truth
//!
//! A basis is context, never a universe member, and is not the market's
//! `BENCHMARK.MA50_MA200` instrument (`derive_acc.rs` names exactly one, and
//! only while the gate is derived). [`RegimeBasisBook`] therefore reads the
//! bases' rows of the canonical lake's `market=US/tf=D1` partitions itself —
//! each row through the daily feed's own conversion (`lake_daily::daily_fact`
//! → `HeldBar::from_d1`: the session, the market's price scale, the PIT
//! order), received at its generation's commit instant
//! (`IngestClock::GenerationCommit`, the shadow config's daily ingest) — at
//! boot and at every daily probe, re-reading only a partition whose committed
//! generation moved. A decision at `now` reads a bar once it occurred, was
//! available and was committed by `now`.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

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
use stock_stream::pipeline::{BARS_DATASET, read_committed_bars};

use super::bars::HeldBar;
use super::forecast_inputs::{REGIME_WINDOW_DAYS, WindowRefusal, basis_regime_of};
use super::lake_daily::daily_fact;
use super::plan::{BasisEvidence, BasisNotReady, BasisSector, Statistic};

/// Schema id of the table file.
pub const US_REGIME_BASIS_SCHEMA: &str = "stockbot_us_regime_basis.v1";
/// The table's place in the repository (`paths.repo`), the deployment's
/// default.
pub const US_REGIME_BASIS_FILE: &str = "python/stockbot_io/universe/us_regime_basis.v1.json";
/// The route and provider the read rows are attributed to — labels of the
/// conversion only: no route of common truth carries them.
const BASIS_ROUTE: &str = "us-regime-basis";
const BASIS_PROVIDER: &str = "LAKE_D1";
/// The longest basis id (a raw US ticker).
const BASIS_ID_MAX: usize = 12;
/// Ids a basis may not take: the capital link states a basis as
/// `regime_basis_<id>` beside `regime_basis_bars`, `_stale` and
/// `_insufficient` (`plan.rs`, "Sizing"), and a label is unique per link.
const RESERVED_BASIS_IDS: [&str; 3] = ["BARS", "STALE", "INSUFFICIENT"];

// ── the table ────────────────────────────────────────────────────────────────

/// `stockbot_us_regime_basis.v1`, as written. The free text is carried, not
/// read.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TableFile {
    schema: String,
    version: String,
    market: String,
    #[serde(default, rename = "decided")]
    _decided: Option<String>,
    #[serde(default, rename = "note")]
    _note: Option<String>,
    #[serde(default, rename = "sector_source")]
    _sector_source: Option<String>,
    default_basis: String,
    sectors: BTreeMap<String, String>,
    bases: BTreeMap<String, BasisFile>,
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

/// The deployment's sector → basis table and per-basis vol targets (module
/// doc), checked.
#[derive(Clone, Debug, PartialEq)]
pub struct RegimeBasisTable {
    version: String,
    sha256: String,
    default_basis: String,
    sectors: BTreeMap<String, String>,
    targets: BTreeMap<String, Option<f64>>,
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
    /// not); another schema or market; a blank version or sector; a basis id
    /// that is not 1–12 of `A-Z0-9`, or one whose capital link label another
    /// label already is (`BARS`, `STALE`, `INSUFFICIENT`); no basis; a target
    /// that is not a positive finite percent; a sector or the default naming a
    /// basis the table does not hold; a `sha256` that is not 64 lowercase hex
    /// digits.
    pub fn from_value(value: &Value, sha256: &str) -> Result<RegimeBasisTable, String> {
        let file = TableFile::deserialize(value).map_err(|error| error.to_string())?;
        if file.schema != US_REGIME_BASIS_SCHEMA {
            return Err(format!(
                "schema `{}` is not {US_REGIME_BASIS_SCHEMA}",
                file.schema
            ));
        }
        if file.market != MarketId::Us.code() {
            return Err(format!("market `{}` is not US", file.market));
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
        if !targets.contains_key(&file.default_basis) {
            return Err(format!(
                "default_basis `{}` is not a basis of the table",
                file.default_basis
            ));
        }
        for (sector, basis) in &file.sectors {
            if sector.trim().is_empty() {
                return Err("a blank sector".into());
            }
            if !targets.contains_key(basis) {
                return Err(format!(
                    "sector `{sector}` names `{basis}`, not a basis of the table"
                ));
            }
        }
        Ok(RegimeBasisTable {
            version: file.version,
            sha256: sha256.to_owned(),
            default_basis: file.default_basis,
            sectors: file.sectors,
            targets,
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

    /// The basis `sector` picks (module doc), and how.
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
    bars: BTreeMap<String, Vec<HeldBar>>,
}

/// The deployment's table and its bases' completed daily bars, read from the
/// canonical lake (module doc, "The bars").
#[derive(Debug, Default)]
pub struct RegimeBasisBook {
    root: Option<PathBuf>,
    table: Option<RegimeBasisTable>,
    partitions: BTreeMap<String, BasisPartition>,
}

impl RegimeBasisBook {
    /// A book over the canonical lake at `root` (`None` = no lake: no bar)
    /// for the deployment's `table` (`None` = no basis is read).
    pub fn new(root: Option<PathBuf>, table: Option<RegimeBasisTable>) -> RegimeBasisBook {
        RegimeBasisBook {
            root,
            table,
            partitions: BTreeMap::new(),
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
    /// # Errors
    ///
    /// Every partition that could not be read, joined; what was read of it
    /// before stays.
    pub fn refresh(&mut self, calendar: &dyn MarketCalendar, now_ns: i64) -> Result<usize, String> {
        let (Some(root), Some(table)) = (self.root.clone(), self.table.as_ref()) else {
            return Ok(0);
        };
        let wanted: BTreeSet<String> = table.bases().into_iter().map(str::to_owned).collect();
        let today = local_datetime(now_ns, market_tz(MarketId::Us)).date_naive();
        let window = window_partitions(today);
        self.partitions
            .retain(|partition, _| window.contains(partition));
        let mut read = 0;
        let mut problems = Vec::new();
        for partition in &window {
            match self.read_partition(&root, partition, &wanted, calendar) {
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
        let Some(committed) =
            read_committed_bars(root, partition).map_err(|error| what(error.to_string()))?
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
        let mut bars: BTreeMap<String, Vec<HeldBar>> = BTreeMap::new();
        for row in committed
            .rows
            .iter()
            .filter(|row| wanted.contains(&row.instrument_id))
        {
            let fact = daily_fact(
                row,
                calendar,
                BASIS_ROUTE,
                provider.clone(),
                committed.committed_at_ns,
            )
            .map_err(|error| what(error.to_string()))?;
            let held = HeldBar::from_d1(&fact, calendar)
                .map_err(|error| what(format!("{} {}: {error:?}", row.instrument_id, row.ts_ns)))?;
            bars.entry(row.instrument_id.clone())
                .or_default()
                .push(held);
        }
        self.partitions.insert(
            partition.to_owned(),
            BasisPartition {
                generation: committed.generation,
                bars,
            },
        );
        Ok(true)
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
        let (regime, realized, bars, as_of, not_ready) =
            match basis_regime_of(&dated, today, calendar) {
                Ok(reading) => (
                    reading.trend,
                    reading.realized_vol_annual_pct,
                    reading.bars,
                    Some(reading.as_of),
                    None,
                ),
                Err(WindowRefusal::Insufficient { bars }) => {
                    let earliest = today - Duration::days(REGIME_WINDOW_DAYS);
                    let newest = dated
                        .iter()
                        .map(|(date, _)| *date)
                        .rfind(|date| *date >= earliest && *date < today);
                    (None, None, bars, newest, Some(BasisNotReady::Insufficient))
                }
                Err(WindowRefusal::Stale { bars, newest }) => {
                    (None, None, bars, Some(newest), Some(BasisNotReady::Stale))
                }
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

/// `market=US/tf=D1/period=YYYY-MM` of every month the regime window ending
/// at `today` reaches.
fn window_partitions(today: NaiveDate) -> BTreeSet<String> {
    let first = today - Duration::days(REGIME_WINDOW_DAYS);
    let mut out = BTreeSet::new();
    let (mut year, mut month) = (first.year(), first.month());
    while (year, month) <= (today.year(), today.month()) {
        out.insert(format!(
            "market={}/tf=D1/period={year:04}-{month:02}",
            MarketId::Us.code()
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
