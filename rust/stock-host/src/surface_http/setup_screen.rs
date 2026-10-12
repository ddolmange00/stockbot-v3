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
use super::briefing::NameIndex;
use super::envelope::SourceFile;
use super::materializer::Store;
use super::runtime::gate::GateBook;
use super::runtime::read::{Candidate, InstrumentMap, candidate_rows, decimal};
use super::runtime::{Answer, Refused, RuntimeConfig, open_all};
use super::scenario::{active_set, shadow_config};
use crate::composition::plan::rank_of;
use crate::composition::runner_inputs::feature_knowable_ns;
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
            let missing = matches!(row.quality, "MISSING" | "UNSUPPORTED");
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

/// The `scan_setup` periods of `market` on disk, newest first.
fn periods(features: &Path, market: MarketId) -> Result<Vec<String>, String> {
    let dir = features
        .join(FEATURES_DATASET)
        .join(format!("market={}", market.code()))
        .join("scope=INSTRUMENT")
        .join(format!("set={SETUP_SET}"));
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
    let partitions: Vec<String> = periods(features, market)?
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
fn symbol_of(master: &SymbolMaster, market: MarketId, id: &str, at_ns: i64) -> Option<String> {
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

fn runner_index(
    config: &RuntimeConfig,
    market: MarketId,
) -> (RunnerIndex, &'static str, Option<String>) {
    if !config.configured() {
        return (
            HashMap::new(),
            "NOT_CONFIGURED",
            Some("러너 상태 폴더가 지정되지 않음 — 러너 후보를 잇지 않음".into()),
        );
    }
    let opened = open_all(config);
    if !opened.instruments.configured() {
        return (
            HashMap::new(),
            "NOT_READY",
            Some("배포 설정(--shadow-config)이 없어 러너 종목을 잇지 못함".into()),
        );
    }
    let unread: Vec<String> = opened
        .files
        .iter()
        .filter(|f| f.name == "runtime_db" && f.status != SourceStatus::Ok)
        .filter_map(|f| f.blank_reason.clone())
        .collect();
    if !unread.is_empty() {
        return (HashMap::new(), "NOT_READY", Some(unread.join("; ")));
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
                return (
                    HashMap::new(),
                    "NOT_READY",
                    Some(format!("러너 DB 읽기 실패 — {e}")),
                );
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
    (index, "READY", None)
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
        json!({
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
        })
    }
}

/// The filters the request named (`None` = not filtered).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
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
        json!({"setup": self.setup, "timing": self.timing, "archetype": self.archetype, "bucket": self.bucket})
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
/// `runner_read` = the runtime was read (`runner_index` READY): otherwise the `runner` facet is
/// `null` — unknown, never "NONE" for every row (review G F1, 2026-10-13).
fn facets(rows: &[ScreenRow], runner_read: bool) -> Value {
    let setups: Vec<&str> = SETUP_CATALOG.iter().map(|(s, _, _)| *s).collect();
    json!({
        "setup": facet(rows.iter().map(|r| r.pair.0), &setups),
        "timing": facet(rows.iter().map(|r| r.pair.1.short()), &["T1", "T2", "T3", "T4", "T5", "T6"]),
        "archetype": facet(
            rows.iter().filter_map(|r| r.archetype),
            &["BREAKOUT", "RETEST", "PULLBACK", "SUPPORT", "REVERSAL", "EVENT"],
        ),
        "bucket": facet(rows.iter().filter_map(ScreenRow::bucket), &["READY", "WATCH"]),
        "runner": if runner_read {
            facet(
                rows.iter().map(|r| if r.runner.is_some() { "HELD" } else { "NONE" }),
                &["HELD", "NONE"],
            )
        } else {
            Value::Null
        },
    })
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
            missing.insert(
                format!("러너 배포를 읽지 못해 순위를 싣지 않음 — {reason}"),
                rows.len(),
            );
        }
        Ok((set, shadow)) => {
            for row in rows.iter_mut() {
                let Some(compiled) = package_of(&set, row.pair) else {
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
                        *missing
                            .entry(
                                "배포 고정 우선순위 표에 행 없음(priority_row_missing — 계획기도 목록 뒤 카탈로그 순)"
                                    .to_string(),
                            )
                            .or_default() += 1;
                    }
                    Err(why) => *missing.entry(why).or_default() += 1,
                }
            }
        }
    }
    missing
        .into_iter()
        .map(|(reason, n)| gap("capital_rank", format!("{reason} — {n}행")))
        .collect()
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

/// The rows of `run` (every judged instrument's fired pairs), named and joined.
fn rows_of(
    run: &Run,
    market: MarketId,
    master: Option<&SymbolMaster>,
    names: &NameIndex,
    runner: &RunnerIndex,
    instruments: Option<&InstrumentMap>,
    gates: &GateBook,
) -> Vec<ScreenRow> {
    let mut rows = Vec::new();
    for (id, inst) in &run.instruments {
        if inst.scanned != Some(Some(1.0)) {
            continue;
        }
        let symbol = master.and_then(|m| symbol_of(m, market, id, run.ts_ns));
        let name = symbol
            .as_deref()
            .and_then(|s| names.resolve(Some(market.code()), s).ok().map(|(n, _)| n));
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
                .and_then(|s| runner.get(&(s.clone(), *pair)).cloned());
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
            });
        }
    }
    rows
}

/// `ui.setup_screen.v1` at `now_us` (module doc): `market` required, the four filters optional.
pub fn read(store: &Store, pairs: &[(String, String)], now_us: i64) -> Answer {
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
    let root = store.instrument().root();
    let features = root.join("data").join(LAKE_FEATURES);
    let set_path = format!(
        "data/{LAKE_FEATURES}/{FEATURES_DATASET}/market={}/scope=INSTRUMENT/set={SETUP_SET}",
        market.code()
    );
    let now_ns = now_us.saturating_mul(1_000);
    let mut gaps = Vec::new();
    let empty = |gaps: Vec<Value>, file: SourceFile| -> Answer {
        Ok((
            json!({
                "market": market.code(),
                "as_of": null,
                "source": {"set": SETUP_SET, "run_ts": null},
                "rule_version": null,
                "screen_rule": SCREEN_RULE,
                "facets": facets(&[], false),
                "rows": [],
                "filters": filters.json(),
                "gaps": gaps,
            }),
            vec![file],
        ))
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
            return empty(
                gaps,
                SourceFile {
                    name: SOURCE,
                    path: set_path,
                    mtime: None,
                    status: SourceStatus::Missing,
                    blank_reason: Some(why),
                },
            );
        }
        Err(problem) => {
            gaps.push(gap(
                "rows",
                format!("셋업 스캔 레이크를 읽지 못함 — {problem}"),
            ));
            return empty(
                gaps,
                SourceFile {
                    name: SOURCE,
                    path: set_path,
                    mtime: None,
                    status: SourceStatus::Unreadable,
                    blank_reason: Some(problem),
                },
            );
        }
    };
    let canonical = root.join("data").join(LAKE_CANONICAL);
    let master = match stock_symbol::arrow_io::load_committed_cached(&canonical, market) {
        Ok(master) => Some(master),
        Err(e) => {
            gaps.push(gap(
                "symbol",
                format!("심볼 마스터를 읽지 못해 종목 코드를 잇지 않음 — {e}"),
            ));
            None
        }
    };
    let (runner, runner_status, runner_reason) = runner_index(store.runtime_config(), market);
    if runner_status != "READY"
        && let Some(reason) = &runner_reason
    {
        gaps.push(gap("runner", reason.clone()));
    }
    let names = store.names();
    let config = store.runtime_config();
    let instruments = config
        .configured()
        .then(|| InstrumentMap::load_cached(&config.shadow_configs));
    let gates = GateBook::load(config, now_ns);
    let mut rows = rows_of(
        &run,
        market,
        master.as_deref(),
        &names,
        &runner,
        instruments.as_ref(),
        &gates,
    );
    let unnamed = rows.iter().filter(|r| r.symbol.is_none()).count();
    if unnamed > 0 && master.is_some() {
        gaps.push(gap(
            "symbol",
            format!(
                "심볼 마스터가 실행 시점의 {} 상장을 찾지 못한 행 {unnamed}개 — 마스터 id 로 표시",
                market.code()
            ),
        ));
    }
    let facet_counts = facets(&rows, runner_status == "READY");
    gaps.extend(rank_rows(&mut rows, store.runtime_config(), now_ns));
    rows.retain(|row| filters.keeps(row));
    order(&mut rows);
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
    Ok((
        json!({
            "market": market.code(),
            "as_of": as_of,
            "source": {
                "set": SETUP_SET,
                "run_ts": rfc3339_micros(run.ts_ns.div_euclid(1_000)),
                "runner_source": {"status": runner_status, "blank_reason": runner_reason},
            },
            "rule_version": rule_version,
            "screen_rule": SCREEN_RULE,
            "facets": facet_counts,
            "rows": rows.iter().map(ScreenRow::json).collect::<Vec<_>>(),
            "filters": filters.json(),
            "gaps": gaps,
        }),
        vec![SourceFile {
            name: SOURCE,
            path: set_path,
            mtime: None,
            status: SourceStatus::Ok,
            blank_reason: None,
        }],
    ))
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
                    json!({"candidate_id": "cand:1", "entry_state": "WATCH", "hard_stop": null,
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
        let f = facets(&rows, true);
        assert_eq!(
            facets(&rows, false)["runner"],
            Value::Null,
            "unread runtime: unknown"
        );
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
