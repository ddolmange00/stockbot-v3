//! `ui.setup_screen.v1` — the setups screen (`/discover/setups`, `plan/UI.md` §5.3 셋업,
//! `plan/impl/STR-31-setups.md` §6): the latest knowable `scan_setup` run of one market (the
//! lake facts `stock-analysis setup-facts` publishes) as one row per fired pair, with the
//! server's facet counts, the runner's open candidate on the same pair and the filters applied
//! here. Display only: the order is the contract's (capital rank, proximity, id) and nothing
//! here ranks, sizes or orders.
//!
//! **Reading.** The newest [`MONTHS`] `period=` partitions of
//! `market=<M>/scope=INSTRUMENT/set=scan_setup` (read once per generation and held, the two
//! newest producer instants of each), rows of feature major `1.`. The run is the newest
//! producer instant (`ts_ns`) knowable now — `feature_knowable_ns(available_at_ns)`, the
//! runner's admission rule — and its `as_of` is the session it judged. Per instrument judged
//! (`scanned` = 1) and per fired pair: the bucket, E / X / H / ATR (decimal strings at the
//! lake's scale), `entry_dist_atr`, `proximity_ok`, `proximity_score`; the setup's archetype and
//! playbook from `setups::catalog`. Ids name venue symbols through the committed symbol master
//! at the run's instant, symbols names through the desk's name index.
//!
//! **Facets** count the whole run before any filter (`setup`, `timing`, `archetype`,
//! `bucket`, and `runner` = `HELD` / `NONE`, the lead-approved extension); the screen counts
//! nothing. **Runner**: the newest open candidate of any deployment whose structural scope is
//! the row's pair (`chart::setups::pair_of`) on the row's symbol. **Eligibility**: a row is a
//! lane the lake judged and published, so its window is one segment and it clears the floor;
//! what remains is the runner's universe — `OUTSIDE_RUNNER_UNIVERSE` when no deployment names a
//! runner instrument for the symbol — and the runner's own recorded §2 gate at the row's session
//! (`runner_gate`, `runtime::gate`; `RUNNER_GATE_EXCLUDED` first), `ELIGIBLE` only when that gate
//! admitted the instrument, nothing (with the reason) when the deployments cannot tell or the
//! runner did not judge it (the chart's codes and rule, `chart::setups::runner_eligibility`).
//! **Runner** levels: the joined candidate's scenario prices as the runner froze them
//! (`chart::setups::runner_levels`) beside the row's lake values (the scan's). **`capital_rank`** is the
//! planner's own: the deployed setup package whose discovery rule owns the row's pair (the
//! runtime's verified active set, `scenario::active_set`) and the deployment's pinned priority
//! table (`ShadowConfig::setup_priority`) read through `plan::rank_of` — the row the planner orders
//! and caps a draft by, so the screen and the planner cannot disagree. A rank the planner would
//! not read is null, the gaps saying why and for how many rows: `priority_row_missing`, no
//! deployed package trades the pair, the deployment not readable. `package` is that package
//! (`id@version`), else the joined candidate's.
//!
//! **Pages** (2026-10-26 — the 1 MB envelope cut US to 529 of 4,508 rows and KR to 465 of 1,318,
//! and the desk showed "+" for what it never got): a computed screen is kept for [`KEPT_US`] per
//! market and filters, its repeated reasons said once ([`blank::intern_reasons`]), and served in
//! pages of whole rows under [`PAGE_BUDGET`](super::envelope::PAGE_BUDGET) bytes — `offset` names the first row, `page` says the
//! total, the next offset and the kept `snapshot` a follow-up request names to page the same
//! computation. Nothing is dropped: the pages together are the whole screen.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};

use rusqlite::ToSql;
use serde_json::{Value, json};
use stock_analysis::ingest::read_committed;
use stock_analysis::setup_facts::{FEATURE_VERSION, SET as SETUP_SET};
use stock_data::screen::setups::{
    SETUP_CATALOG, SETUP_RULE, SETUP_TIMINGS, Timing, catalog, fact_id,
};
use stock_domain::feature_rows::feature_rows;
use stock_domain::lake::{
    FEATURES_DATASET, LAKE_CANONICAL, LAKE_FEATURES, instrument_features_segment,
};
use stock_domain::market::MarketId;
use stock_symbol::{CanonicalId, SymbolMaster};

use super::analysis::chart::setups::{pair_of, runner_eligibility, runner_levels, universe_of};
use super::analysis::last;
use super::blank;
use super::briefing::NameIndex;
use super::envelope::{PAGE_BUDGET, SourceFile, page_block, page_span};
use super::materializer::Store;
use super::runtime::gate::GateBook;
use super::runtime::lists::quotes;
use super::runtime::read::{Candidate, InstrumentMap, candidate_rows, decimal};
use super::runtime::{Answer, Refused, RuntimeConfig, open_all};
use super::scenario::{active_set, shadow_config};
use crate::composition::plan::rank_of;
use crate::composition::runner_inputs::feature_knowable_ns;
use crate::composition::setup_priority::SetupPriorityTable;
use crate::legacy_import::SourceStatus;
use crate::legacy_import::py::rfc3339_micros;
use stock_strategy::ir::{CompiledPackage, RuntimeState};
use stock_strategy::registry::policy::{DiscoveryKind, DiscoveryRule};
use stock_strategy::registry::store::ActiveSet;

/// The model's schema.
pub const SETUP_SCREEN: &str = "ui.setup_screen.v1";
/// Months of `scan_setup` partitions read (newest on disk first).
pub const MONTHS: usize = 2;
/// Producer instants held per partition (the newest may not be knowable yet).
const RUNS_HELD: usize = 2;
/// The screen's own rule (bump on a change of a field or a join): `.1` = the runner's recorded gate
/// (`runner_gate`, `RUNNER_GATE_EXCLUDED`) and the runner block's scenario levels (lead 46 2026-10-12).
pub const SCREEN_RULE: &str = "setup-screen.2026-10-12.1";
/// Open setup candidates read per deployment for the runner join (newest first).
const RUNNER_CANDIDATES: usize = 5_000;
/// The model's own name in `source.files`.
const SOURCE: &str = "scan_setup";
/// The feature major this reader reads (`setup_facts::FEATURE_VERSION`'s).
const MAJOR: &str = "1.";
/// How long a computed screen answers its first page before a request recomputes it (its later
/// pages are served from it for as long as it is kept and named by `snapshot`).
const KEPT_US: i64 = 60_000_000;
/// Computed screens kept (market × filters); the oldest goes first.
const KEPT_MAX: usize = 8;

/// One computed screen, whole (all rows, reasons interned).
struct Kept {
    at_us: i64,
    snapshot: String,
    data: std::sync::Arc<Value>,
    files: Vec<SourceFile>,
}

type KeptKey = (&'static str, Filters);

static KEPT: LazyLock<Mutex<HashMap<KeptKey, Kept>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

/// A `(setup, timing)` pair.
type Pair = (&'static str, Timing);

/// One fired pair of one instrument in a run (`setup_facts::facts_rows`).
#[derive(Clone, Debug, Default, PartialEq)]
struct PairFields {
    bucket: Option<f64>,
    entry: Option<(i64, u8)>,
    invalidation: Option<(i64, u8)>,
    hard_stop: Option<(i64, u8)>,
    atr: Option<(i64, u8)>,
    entry_dist_atr: Option<f64>,
    proximity_ok: Option<f64>,
    proximity_score: Option<f64>,
    /// The fields whose row the run carries: `Some(quality)` when that row was `MISSING` /
    /// `UNSUPPORTED` (why a blank field is blank, [`ScreenRow::lake_blank`]).
    seen: BTreeMap<&'static str, Option<&'static str>>,
}

/// One instrument in a run.
#[derive(Clone, Debug, Default, PartialEq)]
struct InstrumentRun {
    /// `scan_setup__as_of` (YYYYMMDD).
    as_of: Option<f64>,
    /// `scan_setup__scanned`: `Some(Some(1))` judged, `Some(None)` a `MISSING` row (not
    /// judgeable), `None` no row.
    scanned: Option<Option<f64>>,
    pairs: BTreeMap<Pair, PairFields>,
}

/// One producer instant of a market.
#[derive(Clone, Debug, Default, PartialEq)]
struct Run {
    ts_ns: i64,
    /// When every row of the run is knowable.
    knowable_ns: i64,
    version: String,
    instruments: BTreeMap<String, InstrumentRun>,
}

/// One feature id's meaning (module doc).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Field {
    AsOf,
    Scanned,
    Pair(Pair, &'static str),
}

/// `scan_setup__as_of` · `scan_setup__scanned` · `scan_setup__<id>__<field>`; `None` = not this
/// reader's (another set, an unlisted pair, a field nothing here reads).
fn field_of(feature_id: &str, pairs: &HashMap<String, Pair>) -> Option<Field> {
    let rest = feature_id.strip_prefix(SETUP_SET)?.strip_prefix("__")?;
    match rest {
        "as_of" => return Some(Field::AsOf),
        "scanned" => return Some(Field::Scanned),
        _ => {}
    }
    let (id, name) = rest.split_once("__")?;
    let pair = *pairs.get(id)?;
    let name = [
        "bucket",
        "entry",
        "invalidation",
        "hard_stop",
        "atr",
        "entry_dist_atr",
        "proximity_ok",
        "proximity_score",
    ]
    .into_iter()
    .find(|n| *n == name)?;
    Some(Field::Pair(pair, name))
}

/// The newest [`RUNS_HELD`] runs of one partition's batches.
fn runs_of(batches: &[arrow::array::RecordBatch]) -> Result<BTreeMap<i64, Run>, String> {
    let pairs: HashMap<String, Pair> = SETUP_TIMINGS
        .iter()
        .map(|&(setup, timing)| (fact_id(setup, timing), (setup, timing)))
        .collect();
    let mut runs: BTreeMap<i64, Run> = BTreeMap::new();
    for batch in batches {
        let rows = feature_rows(std::slice::from_ref(batch)).map_err(|e| e.to_string())?;
        for row in rows {
            if !row.feature_version.starts_with(MAJOR) {
                continue;
            }
            let Some(field) = field_of(row.feature_id, &pairs) else {
                continue;
            };
            if !runs.contains_key(&row.ts_ns) {
                if runs.len() >= RUNS_HELD {
                    let oldest = *runs.keys().next().expect("held runs");
                    if row.ts_ns < oldest {
                        continue;
                    }
                    runs.remove(&oldest);
                }
                runs.insert(
                    row.ts_ns,
                    Run {
                        ts_ns: row.ts_ns,
                        version: row.feature_version.to_owned(),
                        ..Run::default()
                    },
                );
            }
            let run = runs.get_mut(&row.ts_ns).expect("inserted");
            run.knowable_ns = run
                .knowable_ns
                .max(feature_knowable_ns(row.available_at_ns));
            let missing_quality = match row.quality {
                "MISSING" => Some("MISSING"),
                "UNSUPPORTED" => Some("UNSUPPORTED"),
                _ => None,
            };
            let missing = missing_quality.is_some();
            let value = (!missing)
                .then(|| {
                    row.value.or_else(|| {
                        row.value_raw.map(|raw| {
                            raw as f64 / 10_f64.powi(i32::from(row.value_scale.unwrap_or(0)))
                        })
                    })
                })
                .flatten()
                .filter(|v| v.is_finite());
            let raw = (!missing)
                .then(|| row.value_raw.zip(row.value_scale))
                .flatten();
            let held = run
                .instruments
                .entry(row.instrument_id.to_owned())
                .or_default();
            match field {
                Field::AsOf => held.as_of = value,
                Field::Scanned => held.scanned = Some(value),
                Field::Pair(pair, name) => {
                    let f = held.pairs.entry(pair).or_default();
                    f.seen.insert(name, missing_quality);
                    match name {
                        "bucket" => f.bucket = value,
                        "entry" => f.entry = raw,
                        "invalidation" => f.invalidation = raw,
                        "hard_stop" => f.hard_stop = raw,
                        "atr" => f.atr = raw,
                        "entry_dist_atr" => f.entry_dist_atr = value,
                        "proximity_ok" => f.proximity_ok = value,
                        "proximity_score" => f.proximity_score = value,
                        _ => {}
                    }
                }
            }
        }
    }
    Ok(runs)
}

/// What one repository root and market has read: partition → (generation, its held runs).
#[derive(Default)]
struct Held {
    parts: HashMap<String, (u64, BTreeMap<i64, Run>)>,
}

static CACHE: LazyLock<Mutex<HashMap<(PathBuf, &'static str), Held>>> =
    LazyLock::new(Mutex::default);

/// The `period=` partitions of the instrument feature `set` of `market` on disk, newest first
/// (`scan_setup` here, `scrin_honey` for the 꿀종목 list, `super::honey`).
pub(super) fn periods(features: &Path, market: MarketId, set: &str) -> Result<Vec<String>, String> {
    let dir = features
        .join(FEATURES_DATASET)
        .join(format!("market={}", market.code()))
        .join("scope=INSTRUMENT")
        .join(format!("set={set}"));
    let entries = match std::fs::read_dir(&dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(format!("{}: {error}", dir.display())),
    };
    let mut out: Vec<String> = entries
        .filter_map(Result::ok)
        .filter_map(|e| {
            e.file_name()
                .to_str()
                .and_then(|n| n.strip_prefix("period="))
                .map(str::to_owned)
        })
        .collect();
    out.sort_unstable_by(|a, b| b.cmp(a));
    Ok(out)
}

/// The newest run of `market` knowable at `now_ns` — or, when none is, the instant the newest
/// one becomes knowable (`Err(Some)`), or no run at all (`Err(None)`).
fn latest_run(
    features: &Path,
    market: MarketId,
    now_ns: i64,
) -> Result<Result<Run, Option<i64>>, String> {
    let mut cache = CACHE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let held = cache
        .entry((features.to_path_buf(), market.code()))
        .or_default();
    let partitions: Vec<String> = periods(features, market, SETUP_SET)?
        .into_iter()
        .take(MONTHS)
        .map(|period| instrument_features_segment(market, SETUP_SET, &period))
        .collect();
    held.parts
        .retain(|partition, _| partitions.contains(partition));
    for partition in &partitions {
        let dir = stock_lake::layout::partition_dir(features, FEATURES_DATASET, partition)
            .map_err(|e| format!("{partition}: {e}"))?;
        let Some(current) =
            stock_lake::layout::read_current(&dir).map_err(|e| format!("{partition}: {e}"))?
        else {
            continue;
        };
        if held.parts.get(partition).is_none_or(|(g, _)| *g != current) {
            let Some((generation, batches)) = read_committed(features, FEATURES_DATASET, partition)
                .map_err(|e| format!("{partition}: {e}"))?
            else {
                continue;
            };
            let runs = runs_of(&batches).map_err(|e| format!("{partition}: {e}"))?;
            held.parts.insert(partition.clone(), (generation, runs));
        }
    }
    let all: Vec<&Run> = held
        .parts
        .values()
        .flat_map(|(_, runs)| runs.values())
        .collect();
    let knowable = all
        .iter()
        .filter(|run| run.knowable_ns <= now_ns)
        .max_by_key(|run| run.ts_ns);
    Ok(match knowable {
        Some(run) => Ok((*run).clone()),
        None => Err(all.iter().map(|run| run.knowable_ns).min()),
    })
}

/// The venue symbol of a master id in `market` at `at_ns` (the listing valid then, else the
/// current one, else the one that started last).
pub(super) fn symbol_of(
    master: &SymbolMaster,
    market: MarketId,
    id: &str,
    at_ns: i64,
) -> Option<String> {
    let canonical = CanonicalId::parse(id).ok()?;
    let listings: Vec<_> = master
        .listings_of(&canonical)
        .into_iter()
        .filter(|l| l.venue().is_some_and(|v| v.market() == market))
        .collect();
    listings
        .iter()
        .find(|l| l.is_valid_at(at_ns))
        .or_else(|| listings.iter().find(|l| l.valid_to_ns().is_none()))
        .or_else(|| listings.iter().max_by_key(|l| l.valid_from_ns()))
        .map(|l| l.symbol().to_string())
}

/// The runner's newest open candidate per `(symbol, pair)` of `market` — `(candidate id, entry
/// state, package)` — and how the read went.
type RunnerIndex = HashMap<(String, Pair), (Value, String)>;

/// The runner join of a run ([`runner_index`]): the index, how the read went (`status`, the
/// gap's sentence `reason`) and, when the join was not made, why a row has no runner block
/// (`unjoined`, the coded reason of `reason`).
struct RunnerJoin {
    index: RunnerIndex,
    status: &'static str,
    reason: Option<String>,
    unjoined: Option<Value>,
}

impl RunnerJoin {
    /// No join: `status`, the sentence and its coded reason.
    fn unread(status: &'static str, reason: String, why: Value) -> RunnerJoin {
        RunnerJoin {
            index: RunnerIndex::new(),
            status,
            reason: Some(reason),
            unjoined: Some(why),
        }
    }
}

fn runner_index(config: &RuntimeConfig, market: MarketId) -> RunnerJoin {
    if !config.configured() {
        let reason = "러너 상태 폴더가 지정되지 않음 — 러너 후보를 잇지 않음".to_string();
        let why = blank::unjudgeable(
            reason.clone(),
            "러너 상태 폴더(--runtime-state)",
            "지정 안 됨",
        );
        return RunnerJoin::unread("NOT_CONFIGURED", reason, why);
    }
    let opened = open_all(config);
    if !opened.instruments.configured() {
        let reason = "배포 설정(--shadow-config)이 없어 러너 종목을 잇지 못함".to_string();
        let why = blank::unjudgeable(reason.clone(), "배포 설정(--shadow-config)", "없음");
        return RunnerJoin::unread("NOT_READY", reason, why);
    }
    let unread: Vec<String> = opened
        .files
        .iter()
        .filter(|f| f.name == "runtime_db" && f.status != SourceStatus::Ok)
        .filter_map(|f| f.blank_reason.clone())
        .collect();
    if !unread.is_empty() {
        let reason = unread.join("; ");
        let why = blank::error(reason.clone(), "runtime_db (runtime.sqlite)", &reason, None);
        return RunnerJoin::unread("NOT_READY", reason, why);
    }
    let sql = format!(
        "SELECT candidate_id, instrument_id, record_json FROM candidate_record \
         WHERE state <> 'CLOSED' AND structural_scope LIKE 'D1_SETUP_%' \
         ORDER BY created_at_ns DESC, candidate_id LIMIT {RUNNER_CANDIDATES}"
    );
    let none: [&dyn ToSql; 0] = [];
    let mut found: Vec<Candidate> = Vec::new();
    let mut defects = Vec::new();
    for (_, runtime, _) in &opened.deployments {
        let Some(conn) = runtime else {
            continue;
        };
        match candidate_rows(conn, &sql, &none, &mut defects) {
            Ok(rows) => found.extend(rows),
            Err(e) => {
                let reason = format!("러너 DB 읽기 실패 — {e}");
                let why = blank::error(
                    reason.clone(),
                    "runtime.sqlite candidate_record",
                    &e.to_string(),
                    None,
                );
                return RunnerJoin::unread("NOT_READY", reason, why);
            }
        }
    }
    found.sort_by(|a, b| {
        b.record
            .created
            .decision_at_ns()
            .cmp(&a.record.created.decision_at_ns())
    });
    let mut index = RunnerIndex::new();
    for candidate in &found {
        if opened.instruments.market(&candidate.instrument_id) != Some(market.code()) {
            continue;
        }
        let (Some(symbol), Some(pair)) = (
            opened.instruments.symbol(&candidate.instrument_id),
            pair_of(candidate),
        ) else {
            continue;
        };
        let id = &candidate.record.id;
        index.entry((symbol.to_string(), pair)).or_insert_with(|| {
            (
                runner_levels(candidate),
                format!("{}@{}", id.strategy_id(), id.strategy_version()),
            )
        });
    }
    RunnerJoin {
        index,
        status: "READY",
        reason: None,
        unjoined: None,
    }
}

/// One row before filters (module doc).
#[derive(Clone, Debug, PartialEq)]
struct ScreenRow {
    instrument_id: String,
    symbol: Option<String>,
    name: Option<String>,
    pair: Pair,
    archetype: Option<&'static str>,
    playbook: Option<&'static str>,
    fields: PairFields,
    /// `(runner block, package)` of the runner's open candidate on the pair.
    runner: Option<(Value, String)>,
    /// The runner's universe (module doc, "Eligibility"): in it, or why that is unknown.
    universe: Result<bool, String>,
    /// `(runner_gate, runner_gate_blank_reason)` at the row's session (module doc).
    gate: (Value, Option<String>),
    /// The deployed setup package that trades the pair (`id@version`, module doc).
    package: Option<String>,
    /// The planner's capital rank (module doc).
    capital_rank: Option<u32>,
    /// Why a cell is blank, stated where the row is read ([`rows_of`]: symbol, name, runner) and
    /// ranked ([`rank_rows`]: package, capital rank); the lake cells' come from `fields`.
    blanks: BTreeMap<&'static str, Value>,
}

impl ScreenRow {
    fn bucket(&self) -> Option<&'static str> {
        match self.fields.bucket {
            Some(1.0) => Some("READY"),
            Some(0.0) => Some("WATCH"),
            _ => None,
        }
    }

    fn json(&self) -> Value {
        let (setup, timing) = self.pair;
        // A published row cleared the lake's gates (module doc, "Eligibility").
        // Candidate-shaped = READY ∧ within reach (`OBSERVE_ONLY` is empty, golden
        // `rule_five_keeps_rule_three_s_pairs`; the screen does not read the observe-only flag).
        let shaped = match (self.bucket(), self.fields.proximity_ok) {
            (Some(bucket), Some(near)) => Some(bucket == "READY" && near == 1.0),
            _ => None,
        };
        let (eligibility, eligibility_reason) = runner_eligibility(
            Vec::new(),
            Vec::new(),
            true,
            &self.universe,
            &self.gate.0,
            self.gate.1.as_deref(),
            shaped,
        );
        let price = |v: Option<(i64, u8)>| v.map(|(raw, scale)| decimal(raw, i64::from(scale)));
        let four = |v: Option<f64>| v.map(|v| (v * 10_000.0).round() / 10_000.0);
        let flag = |v: Option<f64>| match v {
            Some(1.0) => Some(true),
            Some(0.0) => Some(false),
            _ => None,
        };
        let mut value = json!({
            "instrument_id": self.instrument_id,
            "symbol": self.symbol,
            "name": self.name,
            "setup": setup,
            "timing": timing.short(),
            "fact_id": fact_id(setup, timing),
            "archetype": self.archetype,
            "playbook": self.playbook,
            "package": self.package.clone().or_else(|| self.runner.as_ref().map(|r| r.1.clone())),
            "bucket": self.bucket(),
            "proximity_ok": flag(self.fields.proximity_ok),
            "proximity_score": four(self.fields.proximity_score),
            "entry": price(self.fields.entry),
            "invalidation": price(self.fields.invalidation),
            "hard_stop": price(self.fields.hard_stop),
            "atr": price(self.fields.atr),
            "entry_dist_atr": four(self.fields.entry_dist_atr),
            "capital_rank": self.capital_rank,
            "runner": self.runner.as_ref().map(|(block, _)| block.clone()),
            "runner_gate": self.gate.0,
            "runner_gate_blank_reason": self.gate.1,
            "eligibility": eligibility,
            "eligibility_blank_reason": eligibility_reason,
        });
        blank::reason_nulls(&mut value, |key: &str| self.cell_blank(key));
        value
    }

    /// Why one cell of the row is blank: the reason its read or rank left ([`ScreenRow::blanks`]),
    /// the setup catalog for the archetype and playbook, the lake row of a pair field
    /// ([`ScreenRow::lake_blank`]).
    fn cell_blank(&self, key: &str) -> Value {
        if let Some(why) = self.blanks.get(key) {
            return why.clone();
        }
        match key {
            "archetype" | "playbook" => blank::unjudgeable(
                format!(
                    "셋업 {} 이 셋업 카탈로그(SETUP_CATALOG)에 없음 — 아키타입·플레이북 없음",
                    self.pair.0
                ),
                "stock_data::screen::setups::catalog",
                "카탈로그에 없음",
            ),
            "bucket" | "proximity_ok" | "proximity_score" | "entry" | "invalidation"
            | "hard_stop" | "atr" | "entry_dist_atr" => self.lake_blank(key),
            "name" if self.symbol.is_none() => blank::unjudgeable(
                "종목 코드가 없어 종목명을 찾지 않음",
                "심볼 마스터 상장",
                "종목 코드 없음",
            ),
            _ => missing_value(key, "셋업 화면 행"),
        }
    }

    /// Why a pair field the lake publishes is blank — `setup_facts::facts_rows` writes all eight
    /// `HEALTHY` per fired pair: the run carries no row of the feature, its row is `MISSING` /
    /// `UNSUPPORTED`, a flag is neither 0 nor 1, or the row holds no finite number (a price: no
    /// exact value and scale).
    fn lake_blank(&self, key: &str) -> Value {
        let (setup, timing) = self.pair;
        let feature = format!("{SETUP_SET}__{}__{key}", fact_id(setup, timing));
        let flag = match key {
            "bucket" => self.fields.bucket,
            "proximity_ok" => self.fields.proximity_ok,
            _ => None,
        };
        let price = matches!(key, "entry" | "invalidation" | "hard_stop" | "atr");
        match (self.fields.seen.get(key), flag) {
            (None, _) => blank::unjudgeable(
                format!(
                    "이 실행에 {feature} 행이 없음 — 생산자(setup-facts)는 발화한 쌍마다 이 값을 적재함"
                ),
                &feature,
                "행 없음",
            ),
            (Some(Some(quality)), _) => blank::unjudgeable(
                format!("{feature} 행의 품질이 {quality} — 값 없음"),
                &feature,
                quality,
            ),
            (Some(None), Some(value)) => blank::unjudgeable(
                format!("{feature} 값 {value} 이 0·1 이 아님 — 표지로 읽지 않음"),
                &feature,
                "0·1 아님",
            ),
            (Some(None), None) if price => blank::unjudgeable(
                format!("{feature} 행에 정수 값·자릿수(value_raw·value_scale)가 없음"),
                &feature,
                "값 없음",
            ),
            (Some(None), None) => blank::unjudgeable(
                format!("{feature} 행에 유한한 수 값이 없음"),
                &feature,
                "값 없음",
            ),
        }
    }
}

/// A cell `source` left blank with no cause named for it — the defensive line: names the source
/// and the field.
fn missing_value(key: &str, source: &str) -> Value {
    blank::unjudgeable(
        format!("{source} 의 {key} 값이 비어 있음"),
        source,
        "값 없음",
    )
}

/// The filters the request named (`None` = not filtered).
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
struct Filters {
    setup: Option<String>,
    timing: Option<String>,
    archetype: Option<String>,
    bucket: Option<String>,
}

impl Filters {
    fn of(pairs: &[(String, String)]) -> Filters {
        let get = |key: &str| {
            last(pairs, key)
                .filter(|v| !v.is_empty())
                .map(str::to_owned)
        };
        Filters {
            setup: get("setup"),
            // A long timing code (`T2_LINE_CROSS`) names the same timing as its short one.
            timing: get("timing").map(|t| t.get(..2).unwrap_or(&t).to_string()),
            archetype: get("archetype"),
            bucket: get("bucket"),
        }
    }

    fn keeps(&self, row: &ScreenRow) -> bool {
        let is = |want: &Option<String>, have: Option<&str>| {
            want.as_deref().is_none_or(|w| have == Some(w))
        };
        is(&self.setup, Some(row.pair.0))
            && is(&self.timing, Some(row.pair.1.short()))
            && is(&self.archetype, row.archetype)
            && is(&self.bucket, row.bucket())
    }

    fn json(&self) -> Value {
        let mut value = json!({"setup": self.setup, "timing": self.timing, "archetype": self.archetype, "bucket": self.bucket});
        blank::reason_nulls(&mut value, |key: &str| {
            blank::not_applicable(format!("요청에 {key} 필터 없음 — 이 칸으로 거르지 않음"))
        });
        value
    }
}

/// `[{value, count}]` of `values`, in `order` (values outside it after, by text).
fn facet<'a>(values: impl Iterator<Item = &'a str>, order: &[&str]) -> Value {
    let mut counts: BTreeMap<&str, u64> = BTreeMap::new();
    for v in values {
        *counts.entry(v).or_default() += 1;
    }
    let rank = |v: &str| order.iter().position(|o| *o == v).unwrap_or(usize::MAX);
    let mut list: Vec<(&str, u64)> = counts.into_iter().collect();
    list.sort_by(|a, b| rank(a.0).cmp(&rank(b.0)).then_with(|| a.0.cmp(b.0)));
    json!(
        list.into_iter()
            .map(|(value, count)| json!({"value": value, "count": count}))
            .collect::<Vec<_>>()
    )
}

/// The facet counts of the whole run (module doc).
/// `runner_unread` = why the runtime's candidates were not joined (`runner_index` not READY, or
/// no run to join): then the `runner` facet is `null` with that reason — never "NONE" for every
/// row (review G F1, 2026-10-13).
fn facets(rows: &[ScreenRow], runner_unread: Option<&Value>) -> Value {
    let setups: Vec<&str> = SETUP_CATALOG.iter().map(|(s, _, _)| *s).collect();
    let mut value = json!({
        "setup": facet(rows.iter().map(|r| r.pair.0), &setups),
        "timing": facet(rows.iter().map(|r| r.pair.1.short()), &["T1", "T2", "T3", "T4", "T5", "T6"]),
        "archetype": facet(
            rows.iter().filter_map(|r| r.archetype),
            &["BREAKOUT", "RETEST", "PULLBACK", "SUPPORT", "REVERSAL", "EVENT"],
        ),
        "bucket": facet(rows.iter().filter_map(ScreenRow::bucket), &["READY", "WATCH"]),
        "runner": if runner_unread.is_none() {
            facet(
                rows.iter().map(|r| if r.runner.is_some() { "HELD" } else { "NONE" }),
                &["HELD", "NONE"],
            )
        } else {
            Value::Null
        },
    });
    if let Some(why) = runner_unread {
        value["runner_blank_reason"] = why.clone();
    }
    value
}

/// The contract's order: capital rank (none yet — module doc), proximity score descending,
/// instrument id, then the `SETUP_TIMINGS` order.
fn order(rows: &mut [ScreenRow]) {
    let index = |pair: &Pair| {
        SETUP_TIMINGS
            .iter()
            .position(|p| p == pair)
            .unwrap_or(usize::MAX)
    };
    rows.sort_by(|a, b| {
        let rank = |r: &ScreenRow| r.capital_rank.unwrap_or(u32::MAX);
        let score = |r: &ScreenRow| r.fields.proximity_score.unwrap_or(f64::NEG_INFINITY);
        rank(a)
            .cmp(&rank(b))
            .then_with(|| score(b).total_cmp(&score(a)))
            .then_with(|| a.instrument_id.cmp(&b.instrument_id))
            .then_with(|| index(&a.pair).cmp(&index(&b.pair)))
    });
}

/// The deployed setup package that trades `pair` — the one whose discovery rule owns it — when
/// the active set holds one (a retired member takes no new work).
fn package_of(set: &ActiveSet, pair: Pair) -> Option<&CompiledPackage> {
    set.members
        .values()
        .filter(|member| member.runtime_state != RuntimeState::Retired)
        .map(|member| &member.verified.compiled)
        .find(|compiled| {
            compiled
                .frozen
                .ir
                .discovery
                .policy_ref
                .as_ref()
                .and_then(DiscoveryRule::of)
                .is_some_and(|rule| {
                    rule.kind() == DiscoveryKind::Setups && rule.pairs().contains(&pair)
                })
        })
}

/// The capital rank of one runner candidate's setup pair (③ #8, lead 6e 2026-10-14): the
/// planner's own (`plan::rank_of` over the deployment's pinned priority table and the deployed
/// package that trades the pair, as [`rank_rows`] reads it) — `{rank, package}`, a `null` rank
/// with `rank_blank_reason` when the candidate is no setup candidate, the deployment cannot be
/// read, no deployed package trades the pair or the table has no row of it.
pub(crate) fn candidate_capital_rank(
    config: &RuntimeConfig,
    candidate: &super::runtime::read::Candidate,
    now_ns: i64,
) -> Value {
    let none = |package: Option<String>, why: Value| json!({"rank": null, "package": package, "rank_blank_reason": why});
    let Some(pair) = pair_of(candidate) else {
        return none(
            None,
            blank::not_applicable("셋업 후보가 아님 — 자본 순위는 셋업 패키지의 쌍마다 정해짐"),
        );
    };
    let deployed = active_set(config, now_ns)
        .and_then(|(set, _)| shadow_config(config).map(|(shadow, _)| (set, shadow)));
    let (set, shadow) = match deployed {
        Ok(found) => found,
        Err(reason) => {
            return none(
                None,
                blank::error(
                    format!("러너 배포를 읽지 못해 순위를 싣지 않음 — {reason}"),
                    "러너 배포(runtime.sqlite 활성 패키지 · --shadow-config)",
                    &reason,
                    None,
                ),
            );
        }
    };
    let Some(compiled) = package_of(&set, pair) else {
        return none(
            None,
            blank::not_applicable(
                "이 쌍을 거래하는 셋업 패키지가 배포되지 않음 — 계획기 순위 없음",
            ),
        );
    };
    let ir = &compiled.frozen.ir;
    let package = format!("{}@{}", ir.identity.strategy_id, ir.identity.version);
    match rank_of(shadow.setup_priority(), compiled, pair.0, pair.1) {
        Ok(Some(rank)) => json!({"rank": rank, "package": package, "rank_blank_reason": null}),
        Ok(None) => none(
            Some(package),
            priority_missing(shadow.setup_priority(), compiled, pair),
        ),
        Err(why) => none(
            Some(package),
            blank::unjudgeable(
                format!("계획기가 이 쌍을 순위에 올리지 않음 — {why}"),
                "composition::plan::rank_of",
                "순위 대상 아님",
            ),
        ),
    }
}

/// Every row's capital rank and package (module doc), and the gaps that say why a rank is
/// missing — one per reason, with how many rows it covers.
fn rank_rows(rows: &mut [ScreenRow], config: &RuntimeConfig, now_ns: i64) -> Vec<Value> {
    if rows.is_empty() {
        return Vec::new();
    }
    let mut missing: BTreeMap<String, usize> = BTreeMap::new();
    let deployed = active_set(config, now_ns)
        .and_then(|(set, _)| shadow_config(config).map(|(shadow, _)| (set, shadow)));
    match deployed {
        Err(reason) => {
            let source = "러너 배포(runtime.sqlite 활성 패키지 · --shadow-config)";
            for row in rows.iter_mut() {
                row.blanks.insert(
                    "capital_rank",
                    blank::error(
                        format!("러너 배포를 읽지 못해 순위를 싣지 않음 — {reason}"),
                        source,
                        &reason,
                        None,
                    ),
                );
                row.blanks.insert(
                    "package",
                    blank::error(
                        format!(
                            "러너 배포를 읽지 못해 이 쌍을 거래하는 패키지를 정하지 않음(러너 후보도 없음) — {reason}"
                        ),
                        source,
                        &reason,
                        None,
                    ),
                );
            }
            missing.insert(
                format!("러너 배포를 읽지 못해 순위를 싣지 않음 — {reason}"),
                rows.len(),
            );
        }
        Ok((set, shadow)) => {
            for row in rows.iter_mut() {
                let Some(compiled) = package_of(&set, row.pair) else {
                    row.blanks.insert(
                        "capital_rank",
                        blank::not_applicable(
                            "이 쌍을 거래하는 셋업 패키지가 배포되지 않음 — 계획기 순위 없음",
                        ),
                    );
                    row.blanks.insert(
                        "package",
                        blank::not_applicable(
                            "이 쌍을 거래하는 셋업 패키지가 배포되지 않았고 러너 후보도 없음",
                        ),
                    );
                    *missing
                        .entry("이 쌍을 거래하는 셋업 패키지가 배포되지 않음".to_string())
                        .or_default() += 1;
                    continue;
                };
                let ir = &compiled.frozen.ir;
                row.package = Some(format!(
                    "{}@{}",
                    ir.identity.strategy_id, ir.identity.version
                ));
                match rank_of(shadow.setup_priority(), compiled, row.pair.0, row.pair.1) {
                    Ok(Some(rank)) => row.capital_rank = Some(rank),
                    Ok(None) => {
                        row.blanks.insert(
                            "capital_rank",
                            priority_missing(shadow.setup_priority(), compiled, row.pair),
                        );
                        *missing
                            .entry(
                                "배포 고정 우선순위 표에 행 없음(priority_row_missing — 계획기도 목록 뒤 카탈로그 순)"
                                    .to_string(),
                            )
                            .or_default() += 1;
                    }
                    Err(why) => {
                        row.blanks.insert(
                            "capital_rank",
                            blank::unjudgeable(
                                format!("계획기가 이 쌍을 순위에 올리지 않음 — {why}"),
                                "composition::plan::rank_of",
                                "순위 대상 아님",
                            ),
                        );
                        *missing.entry(why).or_default() += 1;
                    }
                }
            }
        }
    }
    missing
        .into_iter()
        .map(|(reason, n)| gap("capital_rank", format!("{reason} — {n}행")))
        .collect()
}

/// Why the planner reads no rank for `pair` in the deployed package `compiled` (`rank_of` =
/// `Ok(None)`, `priority_row_missing`), in `setup_priority::planner_row`'s order: the package's
/// position policy has no §4-1 width cap to match a row by (or cannot be read), the deployment
/// pinned no table, the table has no row of the pair in the package, or the row was measured
/// under another width cap or PM axis.
fn priority_missing(
    table: Option<&SetupPriorityTable>,
    compiled: &CompiledPackage,
    pair: Pair,
) -> Value {
    let ir = &compiled.frozen.ir;
    let package = format!("{}@{}", ir.identity.strategy_id, ir.identity.version);
    let (setup, timing) = pair;
    let input = "배포 고정 셋업 우선순위 표(runner.derivations.setup_priority)";
    let tail = "계획기도 목록 뒤 카탈로그 순(priority_row_missing)";
    let params = match stock_strategy::position_policy_params(ir) {
        Ok(params) => params,
        Err(error) => {
            return blank::error(
                format!(
                    "패키지 {package} 의 포지션 정책을 읽지 못해 우선순위 표의 행과 맞추지 않음 — {error}"
                ),
                "패키지 IR position_policy",
                &error.to_string(),
                None,
            );
        }
    };
    let Some(cap_ppm) = params
        .invalidation_model()
        .map(|model| model.stop_width_cap_ppm())
    else {
        return blank::unjudgeable(
            format!(
                "패키지 {package} 에 §4-1 손절 폭 상한이 없어 우선순위 표의 행과 맞추지 않음 — {tail}"
            ),
            "패키지 IR position_policy (stop_width_cap_pct)",
            "상한 없음",
        );
    };
    let Some(table) = table else {
        return blank::unjudgeable(
            format!("배포에 고정된 셋업 우선순위 표 없음 — {tail}"),
            input,
            "표 없음",
        );
    };
    let Some(row) = table.row(&package, setup, timing) else {
        return blank::unjudgeable(
            format!(
                "우선순위 표에 {package} {setup} {} 행 없음 — {tail}",
                timing.short()
            ),
            input,
            "행 없음",
        );
    };
    if row.cap_ppm != cap_ppm {
        return blank::unjudgeable(
            format!(
                "표의 행은 손절 폭 상한 {}ppm 으로 잰 것 — 패키지 상한 {cap_ppm}ppm 과 다름 — {tail}",
                row.cap_ppm
            ),
            input,
            "다른 상한의 행",
        );
    }
    blank::unjudgeable(
        format!(
            "표의 행은 다른 PM 축({})으로 잰 것 — 패키지 지문의 PM 축({})과 다름 — {tail}",
            row.pm, compiled.abi.pm_policy_version
        ),
        input,
        "다른 PM 축의 행",
    )
}

/// `YYYYMMDD` → `YYYY-MM-DD`.
fn day_text(yyyymmdd: f64) -> Option<String> {
    if !(yyyymmdd.is_finite() && (1.0e7..1.0e8).contains(&yyyymmdd)) {
        return None;
    }
    let d = yyyymmdd as i64;
    Some(format!(
        "{:04}-{:02}-{:02}",
        d / 10_000,
        d / 100 % 100,
        d % 100
    ))
}

fn gap(field: &str, reason: String) -> Value {
    json!({"field": field, "reason": reason})
}

/// The rows of `run` (every judged instrument's fired pairs), named and joined: `master` = the
/// committed symbol master, or why it was not read.
fn rows_of(
    run: &Run,
    market: MarketId,
    master: Result<&SymbolMaster, &str>,
    names: &NameIndex,
    runner: &RunnerJoin,
    instruments: Option<&InstrumentMap>,
    gates: &GateBook,
) -> Vec<ScreenRow> {
    let mut rows = Vec::new();
    for (id, inst) in &run.instruments {
        if inst.scanned != Some(Some(1.0)) {
            continue;
        }
        let symbol = master
            .ok()
            .and_then(|m| symbol_of(m, market, id, run.ts_ns));
        let mut blanks: BTreeMap<&'static str, Value> = BTreeMap::new();
        if symbol.is_none() {
            let why = match master {
                Err(error) => blank::error(
                    format!("심볼 마스터를 읽지 못해 종목 코드를 잇지 않음 — {error}"),
                    "lake canonical 심볼 마스터",
                    error,
                    None,
                ),
                Ok(_) if CanonicalId::parse(id).is_err() => blank::unjudgeable(
                    format!(
                        "스캔 사실의 종목 id {id} 가 정본 id 형식이 아님 — 종목 코드를 찾지 않음"
                    ),
                    "lake features instrument_id",
                    "정본 id 아님",
                ),
                Ok(_) => blank::unjudgeable(
                    format!(
                        "심볼 마스터에 {id} 의 {} 상장이 없음 — 마스터 id 로 표시",
                        market.code()
                    ),
                    "심볼 마스터 상장",
                    "상장 없음",
                ),
            };
            blanks.insert("symbol", why);
        }
        let name = match symbol.as_deref() {
            Some(s) => match names.resolve(Some(market.code()), s) {
                Ok((name, _)) => Some(name),
                Err(why) => {
                    blanks.insert("name", blank::unjudgeable(why, "종목명 사전", "이름 없음"));
                    None
                }
            },
            None => {
                blanks.insert(
                    "name",
                    blank::unjudgeable(
                        "종목 코드가 없어 종목명을 찾지 않음",
                        "심볼 마스터 상장",
                        "종목 코드 없음",
                    ),
                );
                None
            }
        };
        let universe = match (instruments, symbol.as_deref()) {
            (Some(map), Some(s)) => universe_of(map, market.code(), s),
            (None, _) => {
                Err("러너 상태 폴더가 지정되지 않음 — 러너 유니버스 판정 불가".to_string())
            }
            (_, None) => Err("종목 코드 없음 — 러너 유니버스 판정 불가".to_string()),
        };
        let session = inst
            .as_of
            .and_then(day_text)
            .and_then(|d| chrono::NaiveDate::parse_from_str(&d, "%Y-%m-%d").ok());
        let gate = match (instruments, symbol.as_deref(), session) {
            (Some(map), Some(s), Some(day)) => {
                gates.judge(market.code(), &map.ids_of(market.code(), s), day)
            }
            (None, _, _) => (
                Value::Null,
                Some("러너 상태 폴더가 지정되지 않음 — 러너 관문 결과를 읽지 않음".to_string()),
            ),
            (_, None, _) => (
                Value::Null,
                Some("종목 코드 없음 — 러너 관문 결과를 잇지 않음".to_string()),
            ),
            (_, _, None) => (
                Value::Null,
                Some("판정 세션 없음 — 러너 관문 결과를 잇지 않음".to_string()),
            ),
        };
        for (pair, fields) in &inst.pairs {
            let row_catalog = catalog(pair.0);
            let joined = symbol
                .as_ref()
                .and_then(|s| runner.index.get(&(s.clone(), *pair)).cloned());
            let mut row_blanks = blanks.clone();
            if joined.is_none() {
                let why = match (&runner.unjoined, &symbol) {
                    (Some(why), _) => why.clone(),
                    (None, None) => blank::unjudgeable(
                        "종목 코드가 없어 러너 후보를 잇지 않음",
                        "심볼 마스터 상장",
                        "종목 코드 없음",
                    ),
                    (None, Some(_)) => blank::not_applicable(format!(
                        "러너에 이 종목의 셋업 쌍({} {}) 열린 후보 없음",
                        pair.0,
                        pair.1.short()
                    )),
                };
                row_blanks.insert("runner", why);
            }
            rows.push(ScreenRow {
                instrument_id: id.clone(),
                symbol: symbol.clone(),
                name: name.clone(),
                pair: *pair,
                archetype: row_catalog.map(|(a, _)| a.code()),
                playbook: row_catalog.map(|(_, p)| p),
                fields: fields.clone(),
                runner: joined,
                universe: universe.clone(),
                gate: gate.clone(),
                package: None,
                capital_rank: None,
                blanks: row_blanks,
            });
        }
    }
    rows
}

/// `ui.setup_screen.v1` at `now_us` (module doc): `market` required, the four filters optional.
/// The page of the kept screen that starts at `offset` (module doc, **Pages**).
fn page_of(
    full: &Value,
    files: &[SourceFile],
    offset: usize,
    snapshot: &str,
) -> (Value, Vec<SourceFile>) {
    let empty = Vec::new();
    let rows = full.get("rows").and_then(Value::as_array).unwrap_or(&empty);
    let (start, end) = page_span(rows, offset, PAGE_BUDGET);
    let mut data = serde_json::Map::new();
    if let Some(map) = full.as_object() {
        for (key, value) in map {
            if key != "rows" {
                data.insert(key.clone(), value.clone());
            }
        }
    }
    data.insert("rows".into(), Value::Array(rows[start..end].to_vec()));
    data.insert("page".into(), page_block(start, end, rows.len(), snapshot));
    (Value::Object(data), files.to_vec())
}

/// `ui.setup_screen.v1` for a request (module doc): the kept screen of its market and filters —
/// recomputed when none is kept, it is older than [`KEPT_US`] and the request names no
/// `snapshot` of it — paged at `offset`.
pub fn read(store: &Store, pairs: &[(String, String)], now_us: i64) -> Answer {
    let market = match last(pairs, "market") {
        Some("KR") => "KR",
        Some("US") => "US",
        // `compute` refuses it with the screen's own words.
        _ => return compute(store, pairs, now_us),
    };
    let offset = match last(pairs, "offset").filter(|v| !v.is_empty()) {
        None => 0,
        Some(text) => text.parse::<usize>().map_err(|_| {
            Refused::Invalid(
                "INVALID_OFFSET",
                format!("offset 는 0 이상의 정수 — 받은 값 {text:?}"),
            )
        })?,
    };
    let wanted = last(pairs, "snapshot").filter(|v| !v.is_empty());
    let (data, files, snapshot) = kept_or_computed(store, pairs, market, wanted, now_us)?;
    Ok(page_of(&data, &files, offset, &snapshot))
}

/// The whole kept screen of `market` with no filter — `(data, files)`, the rows in the screen's
/// order — recomputed as [`read`] does (none kept, or older than [`KEPT_US`]): the candidate
/// ledger's rows of the setups no runner candidate holds (`runtime::ai_selection`).
///
/// # Errors
///
/// The screen's own refusal.
pub(crate) fn kept_screen(
    store: &Store,
    market: &'static str,
    now_us: i64,
) -> Result<(std::sync::Arc<Value>, Vec<SourceFile>), Refused> {
    let pairs = [("market".to_owned(), market.to_owned())];
    kept_or_computed(store, &pairs, market, None, now_us).map(|(data, files, _)| (data, files))
}

/// The kept screen of `pairs`' market and filters (the one `wanted` names, else one younger than
/// [`KEPT_US`]), else computed now and kept: `(data, files, snapshot)`.
fn kept_or_computed(
    store: &Store,
    pairs: &[(String, String)],
    market: &'static str,
    wanted: Option<&str>,
    now_us: i64,
) -> Result<(std::sync::Arc<Value>, Vec<SourceFile>, String), Refused> {
    let key: KeptKey = (market, Filters::of(pairs));
    let kept = {
        let guard = KEPT
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard
            .get(&key)
            .filter(|k| wanted == Some(k.snapshot.as_str()) || now_us - k.at_us < KEPT_US)
            .map(|k| {
                (
                    std::sync::Arc::clone(&k.data),
                    k.files.clone(),
                    k.snapshot.clone(),
                )
            })
    };
    let (data, files, snapshot) = match kept {
        Some(kept) => kept,
        None => {
            let (mut data, files) = compute(store, pairs, now_us)?;
            blank::intern_reasons(&mut data);
            let snapshot = format!("{market}-{now_us}");
            let data = std::sync::Arc::new(data);
            let mut guard = KEPT
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if guard.len() >= KEPT_MAX
                && !guard.contains_key(&key)
                && let Some(oldest) = guard
                    .iter()
                    .min_by_key(|(_, k)| k.at_us)
                    .map(|(k, _)| k.clone())
            {
                guard.remove(&oldest);
            }
            guard.insert(
                key,
                Kept {
                    at_us: now_us,
                    snapshot: snapshot.clone(),
                    data: std::sync::Arc::clone(&data),
                    files: files.clone(),
                },
            );
            (data, files, snapshot)
        }
    };
    Ok((data, files, snapshot))
}

/// The whole screen of a request's market and filters, computed now.
fn compute(store: &Store, pairs: &[(String, String)], now_us: i64) -> Answer {
    let market = match last(pairs, "market") {
        Some("KR") => MarketId::Kr,
        Some("US") => MarketId::Us,
        other => {
            return Err(Refused::Invalid(
                "INVALID_MARKET",
                format!("market 은 KR 또는 US — 받은 값 {other:?}"),
            ));
        }
    };
    let filters = Filters::of(pairs);
    // Where a slow computation's time went (`blocking::Parts`: observation only).
    let mut parts = crate::surface_http::blocking::Parts::new(
        "setup_screen.compute",
        market.code().to_string(),
    );
    let root = store.instrument().root();
    let features = root.join("data").join(LAKE_FEATURES);
    let set_path = format!(
        "data/{LAKE_FEATURES}/{FEATURES_DATASET}/market={}/scope=INSTRUMENT/set={SETUP_SET}",
        market.code()
    );
    let now_ns = now_us.saturating_mul(1_000);
    let mut gaps = Vec::new();
    // No run to show: the run's instant and date, its rule and the runner facet are blank for the
    // reason the rows are (`why`).
    let empty = |gaps: Vec<Value>, file: SourceFile, why: Value| -> Answer {
        let mut data = json!({
            "market": market.code(),
            "as_of": null,
            "source": {"set": SETUP_SET, "run_ts": null},
            "rule_version": null,
            "screen_rule": SCREEN_RULE,
            "facets": facets(&[], Some(&why)),
            "rows": [],
            "filters": filters.json(),
            "gaps": gaps,
        });
        blank::reason_nulls(&mut data, |_key: &str| why.clone());
        if let Some(source) = data.get_mut("source") {
            blank::reason_nulls(source, |_key: &str| why.clone());
        }
        Ok((data, vec![file]))
    };
    let run = match latest_run(&features, market, now_ns) {
        Ok(Ok(run)) => run,
        Ok(Err(pending)) => {
            let why = match pending {
                Some(at) => format!(
                    "{} 셋업 스캔의 가장 새 실행은 {}부터 읽음(적재 뒤 15분 — 러너와 같은 규칙)",
                    market.code(),
                    rfc3339_micros(at.div_euclid(1_000)).unwrap_or_else(|| at.to_string())
                ),
                None => format!(
                    "{} 셋업 스캔 실행 없음 — stock-analysis setup-facts 가 이 시장을 아직 쓰지 않음",
                    market.code()
                ),
            };
            gaps.push(gap("rows", why.clone()));
            let not_yet = blank::not_ready(why.clone(), None, None, "");
            return empty(
                gaps,
                SourceFile {
                    name: SOURCE,
                    path: set_path,
                    mtime: None,
                    status: SourceStatus::Missing,
                    blank_reason: Some(why),
                },
                not_yet,
            );
        }
        Err(problem) => {
            gaps.push(gap(
                "rows",
                format!("셋업 스캔 레이크를 읽지 못함 — {problem}"),
            ));
            let unread = blank::error(
                format!("셋업 스캔 레이크를 읽지 못함 — {problem}"),
                &set_path,
                &problem,
                None,
            );
            return empty(
                gaps,
                SourceFile {
                    name: SOURCE,
                    path: set_path,
                    mtime: None,
                    status: SourceStatus::Unreadable,
                    blank_reason: Some(problem),
                },
                unread,
            );
        }
    };
    parts.mark("latest_run");
    let canonical = root.join("data").join(LAKE_CANONICAL);
    let master = match stock_symbol::arrow_io::load_committed_cached(&canonical, market) {
        Ok(master) => Ok(master),
        Err(e) => {
            gaps.push(gap(
                "symbol",
                format!("심볼 마스터를 읽지 못해 종목 코드를 잇지 않음 — {e}"),
            ));
            Err(e.to_string())
        }
    };
    parts.mark("master");
    let join = runner_index(store.runtime_config(), market);
    parts.mark("runner_index");
    if join.status != "READY"
        && let Some(reason) = &join.reason
    {
        gaps.push(gap("runner", reason.clone()));
    }
    let names = store.names();
    let config = store.runtime_config();
    let instruments = config
        .configured()
        .then(|| InstrumentMap::load_cached(&config.shadow_configs));
    let gates = GateBook::load(config, now_ns);
    parts.mark("gates");
    let mut rows = rows_of(
        &run,
        market,
        master.as_deref().map_err(String::as_str),
        &names,
        &join,
        instruments.as_ref(),
        &gates,
    );
    parts.mark("rows");
    parts.note("rows", json!(rows.len()));
    let unnamed = rows.iter().filter(|r| r.symbol.is_none()).count();
    if unnamed > 0 && master.is_ok() {
        gaps.push(gap(
            "symbol",
            format!(
                "심볼 마스터가 실행 시점의 {} 상장을 찾지 못한 행 {unnamed}개 — 마스터 id 로 표시",
                market.code()
            ),
        ));
    }
    let facet_counts = facets(&rows, join.unjoined.as_ref());
    gaps.extend(rank_rows(&mut rows, store.runtime_config(), now_ns));
    parts.mark("rank");
    rows.retain(|row| filters.keeps(row));
    order(&mut rows);
    // Each row's price now (FIX-1021 B4): the lists' quote column over the rows' symbols — the
    // map sweep's KIS quote.
    let mut files = Vec::new();
    let mut quote_sources = Vec::new();
    let quote = {
        let symbols: std::collections::BTreeSet<String> =
            rows.iter().filter_map(|row| row.symbol.clone()).collect();
        quotes(
            store,
            (market.code(), None),
            &symbols,
            now_ns,
            &mut files,
            &mut quote_sources,
        )
    };
    parts.mark("quotes");
    let rows_json: Vec<Value> = rows
        .iter()
        .map(|row| {
            let mut value = row.json();
            if let Value::Object(map) = &mut value {
                quote.put(map, "quote", row.symbol.as_deref());
            }
            value
        })
        .collect();
    let as_of = run
        .instruments
        .values()
        .find_map(|i| i.as_of)
        .and_then(day_text);
    let rule_version = if run.version == FEATURE_VERSION {
        SETUP_RULE.to_string()
    } else {
        format!("scan_setup feature {}", run.version)
    };
    let mut data = json!({
        "market": market.code(),
        "as_of": as_of,
        "source": {
            "set": SETUP_SET,
            "run_ts": rfc3339_micros(run.ts_ns.div_euclid(1_000)),
            "runner_source": {"status": join.status, "blank_reason": join.reason},
        },
        "rule_version": rule_version,
        "screen_rule": SCREEN_RULE,
        "facets": facet_counts,
        "rows": rows_json,
        "quote_source": quote_sources.into_iter().next(),
        "filters": filters.json(),
        "gaps": gaps,
    });
    // The run's date is the first judged instrument's `scan_setup__as_of` (YYYYMMDD).
    blank::reason_nulls(&mut data, |key: &str| match key {
        "as_of" => match run.instruments.values().find_map(|i| i.as_of) {
            None => blank::unjudgeable(
                "이 실행의 어느 종목에도 scan_setup__as_of 값이 없음 — 판정 세션 없음",
                "lake features scan_setup__as_of",
                "값 없음",
            ),
            Some(value) => blank::unjudgeable(
                format!("scan_setup__as_of 값 {value} 이 YYYYMMDD 날짜가 아님"),
                "lake features scan_setup__as_of",
                "날짜 아님",
            ),
        },
        _ => missing_value(key, "셋업 화면"),
    });
    if let Some(source) = data.get_mut("source") {
        blank::reason_nulls(source, |key: &str| match key {
            "run_ts" => blank::unjudgeable(
                "실행 시각(ts_ns)이 RFC 3339 로 쓸 수 있는 범위 밖",
                "lake features scan_setup ts_ns",
                "범위 밖",
            ),
            _ => missing_value(key, "셋업 화면 source"),
        });
    }
    files.insert(
        0,
        SourceFile {
            name: SOURCE,
            path: set_path,
            mtime: None,
            status: SourceStatus::Ok,
            blank_reason: None,
        },
    );
    Ok((data, files))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(
        setup: &'static str,
        timing: Timing,
        bucket: f64,
        score: f64,
        id: &str,
        held: bool,
    ) -> ScreenRow {
        let (archetype, playbook) = catalog(setup).expect("cataloged");
        ScreenRow {
            instrument_id: id.into(),
            symbol: Some(format!("S{id}")),
            name: None,
            pair: (setup, timing),
            archetype: Some(archetype.code()),
            playbook: Some(playbook),
            fields: PairFields {
                bucket: Some(bucket),
                entry: Some((2_770_000_000, 4)),
                proximity_ok: Some(1.0),
                proximity_score: Some(score),
                ..PairFields::default()
            },
            runner: held.then(|| {
                (
                    // `runner_levels`' shape: a candidate before its scenario, its blank stop
                    // reasoned.
                    json!({"candidate_id": "cand:1", "entry_state": "WATCH", "hard_stop": null,
                           "hard_stop_blank_reason": {"code": "NOT_READY",
                               "text": "시나리오 생성 전(SCENARIO_NOT_BUILT, 관찰 단계) — 진입·무효·손절 가격과 만료 없음"},
                           "levels_blank_reason": "SCENARIO_NOT_BUILT"}),
                    "S04_SWING_BREAKOUT@1.5.0".to_string(),
                )
            }),
            universe: Ok(held),
            gate: if held {
                (json!({"status": "ADMITTED"}), None)
            } else {
                (Value::Null, Some("러너 유니버스 밖 종목".to_string()))
            },
            package: None,
            capital_rank: None,
            blanks: BTreeMap::new(),
        }
    }

    fn sample() -> Vec<ScreenRow> {
        vec![
            row(
                "A2_BOX_BREAKOUT",
                Timing::LineCross,
                1.0,
                0.83,
                "KR-1",
                true,
            ),
            row(
                "C2_EMA21_PULLBACK",
                Timing::LimitAtLine,
                1.0,
                0.61,
                "KR-2",
                false,
            ),
            row(
                "D3_DOWNTREND_SUPPORT_LADDER",
                Timing::LimitAtLine,
                0.0,
                0.2,
                "KR-3",
                false,
            ),
        ]
    }

    #[test]
    fn pages_carry_every_row_once_under_the_budget() {
        // ~300 KB of rows: the page budget (768 KB) takes two or three rows short of all, so
        // the rows come in pages that, joined, are the whole screen in order.
        let rows: Vec<Value> = (0..3_000)
            .map(|i| json!({"id": i, "pad": "x".repeat(300)}))
            .collect();
        let full = json!({"market": "US", "facets": {}, "rows": rows});
        let mut seen = Vec::new();
        let mut offset = 0;
        let mut pages = 0;
        loop {
            let (page, _) = page_of(&full, &[], offset, "US-1");
            assert!(page.to_string().len() < super::super::envelope::MAX_BODY_BYTES);
            assert_eq!(page["page"]["total"], 3_000);
            assert_eq!(page["page"]["snapshot"], "US-1");
            assert_eq!(page["market"], "US");
            let got = page["rows"].as_array().unwrap();
            assert_eq!(page["page"]["count"], got.len());
            seen.extend(got.iter().map(|r| r["id"].as_u64().unwrap()));
            pages += 1;
            match page["page"]["next_offset"].as_u64() {
                Some(next) => offset = next as usize,
                None => {
                    assert_eq!(
                        page["page"]["next_offset_blank_reason"]["code"],
                        "NOT_APPLICABLE"
                    );
                    break;
                }
            }
        }
        assert!(pages >= 2, "{pages}");
        assert_eq!(seen, (0..3_000).collect::<Vec<u64>>());
        // Past the end: no rows, no next page.
        let (past, _) = page_of(&full, &[], 9_999, "US-1");
        assert_eq!(past["rows"], json!([]));
        assert!(past["page"]["next_offset"].is_null());
    }

    #[test]
    fn feature_ids_name_their_pair_and_field() {
        let pairs: HashMap<String, Pair> = SETUP_TIMINGS
            .iter()
            .map(|&(s, t)| (fact_id(s, t), (s, t)))
            .collect();
        assert_eq!(field_of("scan_setup__as_of", &pairs), Some(Field::AsOf));
        assert_eq!(
            field_of("scan_setup__scanned", &pairs),
            Some(Field::Scanned)
        );
        assert_eq!(
            field_of("scan_setup__a2_box_breakout_t2__entry", &pairs),
            Some(Field::Pair(("A2_BOX_BREAKOUT", Timing::LineCross), "entry"))
        );
        // A field nothing here reads, an unlisted pair, another set.
        assert_eq!(
            field_of("scan_setup__a2_box_breakout_t2__observe_only", &pairs),
            None
        );
        assert_eq!(field_of("scan_setup__z9_none_t2__entry", &pairs), None);
        assert_eq!(field_of("scrin_select__session", &pairs), None);
    }

    #[test]
    fn facets_count_the_whole_run_and_filters_keep_the_rows_they_name() {
        let rows = sample();
        let f = facets(&rows, None);
        assert!(f.get("runner_blank_reason").is_none(), "{f:#}");
        let unread = crate::surface_http::blank::unjudgeable(
            "러너 상태 폴더가 지정되지 않음 — 러너 후보를 잇지 않음",
            "러너 상태 폴더(--runtime-state)",
            "지정 안 됨",
        );
        let not_joined = facets(&rows, Some(&unread));
        assert_eq!(
            not_joined["runner"],
            Value::Null,
            "unread runtime: not counted"
        );
        assert_eq!(not_joined["runner_blank_reason"], unread);
        // An unrequested filter says so (SB-52).
        let named = Filters {
            timing: Some("T4".into()),
            ..Filters::default()
        }
        .json();
        assert_eq!(named["setup_blank_reason"]["code"], "NOT_APPLICABLE");
        assert!(named.get("timing_blank_reason").is_none());
        assert!(crate::surface_http::blank::reasonless_nulls(&named).is_empty());
        assert_eq!(
            f["archetype"],
            json!([
                {"value": "BREAKOUT", "count": 1}, {"value": "PULLBACK", "count": 1}, {"value": "SUPPORT", "count": 1}
            ])
        );
        assert_eq!(
            f["bucket"],
            json!([{"value": "READY", "count": 2}, {"value": "WATCH", "count": 1}])
        );
        assert_eq!(
            f["runner"],
            json!([{"value": "HELD", "count": 1}, {"value": "NONE", "count": 2}])
        );
        assert_eq!(
            f["timing"],
            json!([{"value": "T2", "count": 1}, {"value": "T4", "count": 2}])
        );
        let t4 = Filters {
            timing: Some("T4".into()),
            ..Filters::default()
        };
        let kept: Vec<&str> = rows
            .iter()
            .filter(|r| t4.keeps(r))
            .map(|r| r.pair.0)
            .collect();
        assert_eq!(kept, ["C2_EMA21_PULLBACK", "D3_DOWNTREND_SUPPORT_LADDER"]);
        // A long timing code names the same timing.
        let long = Filters::of(&[("timing".into(), "T4_LIMIT_AT_LINE".into())]);
        assert_eq!(long.timing.as_deref(), Some("T4"));
        let watch = Filters {
            bucket: Some("WATCH".into()),
            ..Filters::default()
        };
        assert_eq!(rows.iter().filter(|r| watch.keeps(r)).count(), 1);
    }

    #[test]
    fn rows_go_by_proximity_then_id_and_state_server_values() {
        let mut rows = sample();
        rows.reverse();
        order(&mut rows);
        let ids: Vec<&str> = rows.iter().map(|r| r.instrument_id.as_str()).collect();
        assert_eq!(ids, ["KR-1", "KR-2", "KR-3"]);
        let j = rows[0].json();
        assert_eq!(j["timing"], "T2");
        assert_eq!(j["fact_id"], "a2_box_breakout_t2");
        assert_eq!(j["archetype"], "BREAKOUT");
        assert_eq!(j["playbook"], "S04");
        assert_eq!(j["bucket"], "READY");
        assert_eq!(j["entry"], "277000.0000");
        assert_eq!(j["capital_rank"], Value::Null);
        assert_eq!(j["runner"]["candidate_id"], "cand:1");
        assert_eq!(j["package"], "S04_SWING_BREAKOUT@1.5.0");
        assert_eq!(rows[2].json()["runner"], Value::Null);
        assert_eq!(rows[2].json()["bucket"], "WATCH");
        assert_eq!(j["runner"]["levels_blank_reason"], "SCENARIO_NOT_BUILT");
        // A lake row's remaining gates are the runner's universe and its recorded gate.
        assert_eq!(j["eligibility"], json!(["ELIGIBLE"]));
        assert_eq!(j["runner_gate"]["status"], "ADMITTED");
        let mut refused = rows[0].clone();
        refused.gate = (json!({"status": "EXCLUDED", "code": "DESIGNATED"}), None);
        assert_eq!(
            refused.json()["eligibility"],
            json!(["RUNNER_GATE_EXCLUDED"])
        );
        let mut unjudged = rows[0].clone();
        unjudged.gate = (
            json!({"status": "NOT_JUDGED", "not_judged": "RUNNER_BEHIND_SESSION"}),
            None,
        );
        assert_eq!(unjudged.json()["eligibility"], json!([]));
        assert!(
            unjudged.json()["eligibility_blank_reason"]
                .as_str()
                .is_some_and(|r| r.contains("아직 판정하지 않음"))
        );
        // A WATCH row is not candidate-shaped: the runner never acts on it (review G F5).
        assert_eq!(
            rows[2].json()["eligibility"],
            json!(["OUTSIDE_RUNNER_UNIVERSE", "NOT_CANDIDATE_SHAPED"])
        );
        let mut far = rows[0].clone();
        far.fields.proximity_ok = Some(0.0);
        assert_eq!(far.json()["eligibility"], json!(["NOT_CANDIDATE_SHAPED"]));
        // Every blank cell says why (SB-52): a lake field the run did not carry names its row.
        assert!(
            j["invalidation_blank_reason"]["text"].as_str().is_some_and(
                |why| why.contains("scan_setup__a2_box_breakout_t2__invalidation 행이 없음")
            ),
            "{j:#}"
        );
        for row in [
            j,
            rows[2].json(),
            refused.json(),
            unjudged.json(),
            far.json(),
        ] {
            let unreasoned = crate::surface_http::blank::reasonless_nulls(&row);
            assert!(
                unreasoned.is_empty(),
                "setup screen row: null without a reason at {unreasoned:?}"
            );
        }
    }

    /// A run read without a symbol master, a runner or a deployment: every blank of the row
    /// says which read is missing — the master (`ERROR`), the name for want of a code, the
    /// runner join, the rank and the package for want of a deployment — and a lake field the run
    /// did not carry, or carried as `MISSING`, names its feature row.
    #[test]
    fn a_row_says_why_each_cell_is_blank() {
        let pair = ("A2_BOX_BREAKOUT", Timing::LineCross);
        let fields = PairFields {
            bucket: Some(1.0),
            entry: Some((2_770_000_000, 4)),
            proximity_ok: Some(1.0),
            proximity_score: Some(0.8),
            seen: BTreeMap::from([
                ("bucket", None),
                ("entry", None),
                ("proximity_ok", None),
                ("proximity_score", None),
                ("hard_stop", Some("MISSING")),
            ]),
            ..PairFields::default()
        };
        let run = Run {
            ts_ns: 1,
            knowable_ns: 1,
            version: FEATURE_VERSION.to_string(),
            instruments: BTreeMap::from([(
                "KR-0000001".to_string(),
                InstrumentRun {
                    as_of: Some(20_261_012.0),
                    scanned: Some(Some(1.0)),
                    pairs: BTreeMap::from([(pair, fields)]),
                },
            )]),
        };
        let config = RuntimeConfig::default();
        let join = runner_index(&config, MarketId::Kr);
        assert_eq!(join.status, "NOT_CONFIGURED");
        let mut rows = rows_of(
            &run,
            MarketId::Kr,
            Err("CURRENT 세대 없음"),
            &NameIndex::default(),
            &join,
            None,
            &GateBook::default(),
        );
        assert_eq!(rank_rows(&mut rows, &config, 0).len(), 1);
        let j = rows[0].json();
        assert_eq!(j["symbol_blank_reason"]["code"], "ERROR", "{j:#}");
        assert_eq!(j["name_blank_reason"]["code"], "UNJUDGEABLE");
        assert_eq!(j["runner_blank_reason"]["code"], "UNJUDGEABLE");
        assert_eq!(j["capital_rank_blank_reason"]["code"], "ERROR");
        assert_eq!(j["package_blank_reason"]["code"], "ERROR");
        assert_eq!(j["hard_stop_blank_reason"]["quality"], "MISSING");
        assert!(
            j["atr_blank_reason"]["text"]
                .as_str()
                .is_some_and(|why| why.contains("scan_setup__a2_box_breakout_t2__atr 행이 없음"))
        );
        assert!(j["runner_gate_blank_reason"].is_string());
        let unreasoned = crate::surface_http::blank::reasonless_nulls(&j);
        assert!(
            unreasoned.is_empty(),
            "setup screen row: null without a reason at {unreasoned:?}"
        );
    }

    #[test]
    fn a_ranked_row_goes_before_any_unranked_one_then_proximity() {
        let mut rows = sample();
        rows[2].capital_rank = Some(3);
        rows[1].capital_rank = Some(1);
        order(&mut rows);
        let ids: Vec<&str> = rows.iter().map(|r| r.instrument_id.as_str()).collect();
        assert_eq!(ids, ["KR-2", "KR-3", "KR-1"]);
        assert_eq!(rows[0].json()["capital_rank"], 1);
        assert_eq!(rows[2].json()["capital_rank"], Value::Null);
    }

    #[test]
    fn as_of_is_a_date_or_nothing() {
        assert_eq!(day_text(20_261_012.0).as_deref(), Some("2026-10-12"));
        assert_eq!(day_text(f64::NAN), None);
        assert_eq!(day_text(12.0), None);
    }
}
