//! `selection_quality` of the 재무 tab (`STRATEGY.md` §3-2a, PLAN STR-30) — the
//! selection-quality axis of one KR instrument as its producer wrote it
//! (`stock-analysis screen-inputs`, features set `scrin_select`): the latest
//! committed run that holds the instrument, every field of that one producer
//! instant, never one run's field beside another's.
//!
//! **Observation, weight 0**: the runner records the two rules as candidate
//! tags for tag edge and nothing reads them for a gate, grade, rank or size
//! until the §11 promotion. This block shows the producer's facts; it computes
//! no score, rank or verdict. What it does derive is wording the producer
//! already decided:
//!
//! * `ineligible` — the producer's `ineligible_bits`, split into its codes
//!   ([`INELIGIBLE_CODES`], `stock_analysis::selection::Ineligible`).
//! * a rule's `missing_reason` when its row is `MISSING` — the producer's own
//!   `rule_a_reason` / `rule_b_reason` row (rule `screen-inputs.2026-10-07.2`),
//!   named through its table `stock_analysis::screen_inputs::SELECT_MISSING_REASONS`.
//!   Nothing is re-derived here: a `MISSING` rule without a reason row (a run of
//!   the rule before `.2`) is `unrecorded`, a code the table does not list is
//!   `unlisted_reason_code` (its number in `missing_reason_code`), and a rule
//!   without a row (or a value other than 1/0) is `not_produced`.
//!
//! **Point in time — the runner's rule.** A run is shown from the instant the runner may read it,
//! [`feature_knowable_ns`] of its `available_at` (the producer's commit plus the runner's feature
//! admission delay), never earlier: the latest run knowable at the request instant, whole. A run
//! committed within the delay is not shown yet (the block says from when when it is the only
//! one). [`mark_session`] then compares the run's judged `session` with the instrument's as-of
//! session (the last completed daily bar knowable now) as the runner does
//! (`LakeInputs::select_quality`): a run of another session is `stale`, and the runner reads it
//! as unknown.
//!
//! The rows are keyed by symbol-master id: the symbol resolves through the
//! committed KR master (provider `kis`, any venue, valid now), as the runner
//! and the producer resolve it. The master is reloaded when a period's
//! committed generation moves. Of a `scrin_select` partition (the last
//! [`MONTHS`] months on disk) only the asked instrument's rows are read, once
//! per committed generation and instrument ([`Held::newest`]) — 2026-11-01,
//! DESK-1101-RUN P0-9: the whole partition, every KR name's rows of the month
//! (2.17 M rows in 2,107 files), was decoded to show one, 6.7–12.7 s on the
//! first 재무 tab after each generation move or desk restart.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};

use chrono::NaiveDate;
use serde_json::{Value, json};
use stock_analysis::screen_inputs::SELECT_MISSING_REASONS;
use stock_analysis::selection::{Ineligible, SET_SELECT};
use stock_domain::feature_rows::feature_rows;
use stock_domain::lake::{
    FEATURES_DATASET, LAKE_CANONICAL, LAKE_FEATURES, instrument_features_segment,
};
use stock_domain::market::MarketId;
use stock_lake::reader::{
    GenerationFiles, QuarantineReason, StringEq, Verify, read_files_where, read_manifest_at,
};
use stock_symbol::{ResolveQuery, Resolver, SymbolMaster};

use super::Instrument;
use super::overview::{reason_row, unexplained};
use crate::composition::runner_inputs::feature_knowable_ns;
use crate::legacy_import::SourceStatus;
use crate::legacy_import::py::rfc3339_micros;
// `reasons` — this module's own `blank` is the reason-only block below.
use crate::surface_http::blank as reasons;
use crate::surface_http::envelope::SourceFile;

/// The symbol-master naming the producer resolves its codes under.
const PROVIDER: &str = "kis";
/// Months of `scrin_select` partitions read (newest on disk first).
pub const MONTHS: usize = 2;
/// The model's own name in `source.files`.
const SOURCE: &str = "selection_quality";

/// `ineligible_bits` → code, in bit order (`stock_analysis::selection::Ineligible`).
pub const INELIGIBLE_CODES: [(i64, &str); 5] = [
    (Ineligible::NO_BAR, "no_bar"),
    (Ineligible::PRICE, "price_below_floor"),
    (Ineligible::TURNOVER, "turnover_below_floor"),
    (Ineligible::HISTORY, "history_short"),
    (Ineligible::FACTOR, "factor_uncomputable"),
];

/// The two rules: `(field, candidate tag, its reason field)`.
const RULES: [(&str, &str, &str); 2] = [
    (
        "rule_a_trend_cash",
        stock_strategy::candidate_tags::SELECT_QUALITY_TREND_CASH,
        "rule_a_reason",
    ),
    (
        "rule_b_high_value",
        stock_strategy::candidate_tags::SELECT_QUALITY_HIGH_VALUE,
        "rule_b_reason",
    ),
];

/// A `MISSING` rule of a run written before the reason rows (module doc).
pub const UNRECORDED: &str = "unrecorded";
/// A reason code the producer's table does not list (module doc).
pub const UNLISTED_REASON_CODE: &str = "unlisted_reason_code";
/// A rule without a readable row (module doc).
pub const NOT_PRODUCED: &str = "not_produced";

/// The factor values shown as written (`STAT`).
const FACTORS: [&str; 5] = [
    "near_high",
    "trend_tpl",
    "cash_quality",
    "earn_yield",
    "adv20_research",
];

/// One producer run of one instrument: field → value (`None` = `MISSING`).
#[derive(Clone, Debug, Default, PartialEq)]
struct Run {
    ts_ns: i64,
    available_at_ns: i64,
    version: String,
    fields: BTreeMap<String, Option<f64>>,
}

impl Run {
    fn key(&self) -> (i64, i64) {
        (self.ts_ns, self.available_at_ns)
    }

    /// When the runner may read this run ([`feature_knowable_ns`]).
    fn knowable_ns(&self) -> i64 {
        feature_knowable_ns(self.available_at_ns)
    }

    fn get(&self, field: &str) -> Option<Option<f64>> {
        self.fields.get(field).copied()
    }
}

/// The symbol master's `(period, committed generation)` list.
type MasterStamp = Vec<(String, Option<u64>)>;

/// The two newest runs of one instrument in one partition: a request picks the newest one
/// knowable at its instant (module doc, "Point in time") — a run committed within the admission
/// delay leaves the one before it shown.
#[derive(Clone, Debug, Default, PartialEq)]
struct Newest {
    latest: Run,
    prior: Option<Run>,
}

impl Newest {
    /// The newest of the two knowable at `now_ns`.
    fn knowable(&self, now_ns: i64) -> Option<&Run> {
        std::iter::once(&self.latest)
            .chain(self.prior.as_ref())
            .find(|run| run.knowable_ns() <= now_ns)
    }
}

/// Reads of one partition's generation before it is refused as moving ([`Held::newest`]).
const READ_ATTEMPTS: usize = 3;

/// What is held of one `scrin_select` partition's committed generation: the files its manifest
/// lists (the manifest read once per generation) and, per master id asked, its two newest runs
/// there (`None` = no row of the id) — each read from the id's own rows ([`Held::newest`]).
struct Part {
    files: GenerationFiles,
    runs: HashMap<String, Option<Newest>>,
}

/// What one repository root has read.
#[derive(Default)]
struct Held {
    /// Partition → what is held of its committed generation.
    parts: HashMap<String, Part>,
    /// The master and the stamp it was loaded at.
    master: Option<(MasterStamp, SymbolMaster)>,
}

static CACHE: LazyLock<Mutex<HashMap<PathBuf, Held>>> = LazyLock::new(Mutex::default);

fn file(path: String, status: SourceStatus, blank_reason: Option<String>) -> SourceFile {
    SourceFile {
        name: SOURCE,
        path,
        mtime: None,
        status,
        blank_reason,
    }
}

fn blank(reason: String) -> Value {
    json!({ "blank_reason": reason })
}

/// The `scrin_select` periods on disk, newest first.
fn periods(features: &Path) -> Result<Vec<String>, String> {
    let dir = features
        .join(FEATURES_DATASET)
        .join(format!("market={}", MarketId::Kr.code()))
        .join("scope=INSTRUMENT")
        .join(format!("set={SET_SELECT}"));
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

/// Master id → its two newest runs in one partition's batches.
fn latest_runs(batches: &[arrow::array::RecordBatch]) -> Result<HashMap<String, Newest>, String> {
    let prefix = format!("{SET_SELECT}__");
    // One pass, two runs per id: a row of a newer producer instant starts a new latest run and
    // keeps the old latest as the prior, a row between them starts a new prior, an older one is
    // skipped.
    let mut latest: HashMap<String, Newest> = HashMap::new();
    for batch in batches {
        let rows = feature_rows(std::slice::from_ref(batch)).map_err(|e| e.to_string())?;
        for row in rows {
            let Some(field) = row.feature_id.strip_prefix(&prefix) else {
                continue;
            };
            let value = match row.quality {
                "MISSING" | "UNSUPPORTED" => None,
                _ => row.value.or_else(|| {
                    row.value_raw.map(|raw| {
                        raw as f64 / 10_f64.powi(i32::from(row.value_scale.unwrap_or(0)))
                    })
                }),
            }
            .filter(|v| v.is_finite());
            let key = (row.ts_ns, row.available_at_ns);
            let fresh = || Run {
                ts_ns: row.ts_ns,
                available_at_ns: row.available_at_ns,
                version: row.feature_version.to_owned(),
                fields: BTreeMap::new(),
            };
            let held = latest
                .entry(row.instrument_id.to_owned())
                .or_insert_with(|| Newest {
                    latest: fresh(),
                    prior: None,
                });
            let run = if held.latest.key() < key {
                held.prior = Some(std::mem::replace(&mut held.latest, fresh()));
                &mut held.latest
            } else if held.latest.key() == key {
                &mut held.latest
            } else {
                match &mut held.prior {
                    Some(prior) if prior.key() == key => prior,
                    Some(prior) if prior.key() > key => continue,
                    slot => slot.insert(fresh()),
                }
            };
            run.fields.insert(field.to_owned(), value);
        }
    }
    Ok(latest)
}

impl Held {
    /// The committed KR master, reloaded when a period's generation moved;
    /// `None` when none is committed.
    fn master(&mut self, canonical: &Path) -> Result<Option<&SymbolMaster>, String> {
        let periods = stock_symbol::arrow_io::committed_periods(canonical, MarketId::Kr)
            .map_err(|e| format!("symbol master KR: {e}"))?;
        if periods.is_empty() {
            self.master = None;
            return Ok(None);
        }
        let mut seen = Vec::with_capacity(periods.len());
        for period in periods {
            let generation =
                stock_symbol::arrow_io::current_generation(canonical, MarketId::Kr, &period)
                    .map_err(|e| format!("symbol master KR {period}: {e}"))?;
            seen.push((period, generation));
        }
        if self.master.as_ref().is_none_or(|(at, _)| *at != seen) {
            let master = stock_symbol::arrow_io::load_committed(canonical, MarketId::Kr)
                .map_err(|e| format!("symbol master KR: {e}"))?;
            self.master = Some((seen, master));
        }
        Ok(self.master.as_ref().map(|(_, master)| master))
    }

    /// `id`'s two newest runs in `partition`'s committed generation (`None` = nothing committed
    /// or no row of `id`) and whether its rows were read now (`false` = held). Only `id`'s rows
    /// are decoded — a file's row group and page only when its `instrument_id` statistics can
    /// hold `id` (`read_files_where`), every file of the generation verified as a whole read
    /// verifies it — once per generation and id; the manifest is read once per generation. A
    /// generation with a quarantined file is refused whole, as the whole read refused it (never a
    /// short partition taken for the complete one); one collected while it was being read
    /// (`CURRENT` moved on) is read again at the new `CURRENT`, up to [`READ_ATTEMPTS`] times.
    fn newest(
        &mut self,
        features: &Path,
        partition: &str,
        id: &str,
    ) -> Result<(Option<Newest>, bool), String> {
        let dir = stock_lake::layout::partition_dir(features, FEATURES_DATASET, partition)
            .map_err(|e| e.to_string())?;
        let mut moved: Vec<u64> = Vec::with_capacity(READ_ATTEMPTS);
        for _ in 0..READ_ATTEMPTS {
            let Some(current) =
                stock_lake::layout::read_current(&dir).map_err(|e| e.to_string())?
            else {
                self.parts.remove(partition);
                return Ok((None, false));
            };
            if self
                .parts
                .get(partition)
                .is_none_or(|part| part.files.generation() != current)
            {
                let manifest = read_manifest_at(features, FEATURES_DATASET, partition, current)
                    .map_err(|e| e.to_string())?;
                self.parts.insert(
                    partition.to_owned(),
                    Part {
                        files: GenerationFiles::of(&manifest),
                        runs: HashMap::new(),
                    },
                );
            }
            let Some(part) = self.parts.get_mut(partition) else {
                return Err(format!("generation {current} not held after reading it"));
            };
            if let Some(held) = part.runs.get(id) {
                return Ok((held.clone(), false));
            }
            let outcome = read_files_where(
                features,
                &part.files,
                Verify::Sha256,
                StringEq {
                    column: "instrument_id",
                    value: id,
                },
            )
            .map_err(|e| e.to_string())?;
            if !outcome.quarantined.is_empty() {
                if outcome
                    .quarantined
                    .iter()
                    .any(|file| file.reason == QuarantineReason::Missing)
                    && stock_lake::layout::read_current(&dir).map_err(|e| e.to_string())?
                        != Some(current)
                {
                    moved.push(current);
                    continue;
                }
                return Err(format!(
                    "generation {current} has quarantined files ({})",
                    outcome
                        .quarantined
                        .iter()
                        .map(|file| format!("{}: {}", file.path, file.reason))
                        .collect::<Vec<_>>()
                        .join(", ")
                ));
            }
            let newest = latest_runs(&outcome.batches)?.remove(id);
            part.runs.insert(id.to_owned(), newest.clone());
            return Ok((newest, true));
        }
        Err(format!(
            "CURRENT moved during each of {READ_ATTEMPTS} reads (generations {moved:?} collected)"
        ))
    }

    /// The latest run of `id` knowable at `now_ns` over the newest [`MONTHS`] partitions and the
    /// partition it is in — or, when none is knowable yet, `Err` of the earliest instant one is
    /// (`Err(None)` = no run at all). `read` counts the partitions whose rows of `id` were read
    /// now ([`Held::newest`]).
    fn run(
        &mut self,
        features: &Path,
        id: &str,
        now_ns: i64,
        read: &mut usize,
    ) -> Result<Result<(String, Run), Option<i64>>, String> {
        let mut best: Option<(String, Run)> = None;
        let mut pending: Option<i64> = None;
        let partitions: Vec<String> = periods(features)?
            .into_iter()
            .take(MONTHS)
            .map(|period| instrument_features_segment(MarketId::Kr, SET_SELECT, &period))
            .collect();
        self.parts
            .retain(|partition, _| partitions.contains(partition));
        for partition in partitions {
            let (newest, fresh) = self
                .newest(features, &partition, id)
                .map_err(|e| format!("{partition}: {e}"))?;
            *read += usize::from(fresh);
            let Some(newest) = newest else {
                continue;
            };
            if newest.latest.knowable_ns() > now_ns {
                let at = newest.latest.knowable_ns();
                pending = Some(pending.map_or(at, |p| p.min(at)));
            }
            if let Some(run) = newest.knowable(now_ns)
                && best.as_ref().is_none_or(|(_, b)| b.key() < run.key())
            {
                best = Some((partition.clone(), run.clone()));
            }
        }
        Ok(best.ok_or(pending))
    }
}

/// The selection-quality block of `inst` at `now_ns` and its `source.files`
/// entry (module doc). A US instrument, an unresolved symbol, no run and an
/// unreadable lake are a block with `blank_reason`, never an error of the tab.
pub fn read(root: &Path, inst: &Instrument, now_ns: i64) -> (Value, SourceFile) {
    let features = root.join("data").join(LAKE_FEATURES);
    let canonical = root.join("data").join(LAKE_CANONICAL);
    let set_path = format!(
        "data/{LAKE_FEATURES}/{FEATURES_DATASET}/market=KR/scope=INSTRUMENT/set={SET_SELECT}"
    );
    if inst.market != MarketId::Kr.code() {
        let why = format!(
            "{} 선정 품질 축 미생산 — 국장만(STRATEGY §3-2a: 미장은 생존 편향 표본이라 규칙을 그대로 쓰지 않음, 측정 대기)",
            inst.market
        );
        return (
            blank(why.clone()),
            file(set_path, SourceStatus::Missing, Some(why)),
        );
    }
    // Each step's share of a slow block (`blocking::Parts`).
    let mut parts = crate::surface_http::blocking::Parts::new(
        "selection.read",
        format!("{}:{}", inst.market, inst.symbol),
    );
    let mut cache = CACHE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    parts.mark("lock");
    let held = cache.entry(root.to_path_buf()).or_default();
    let resolved = held.master(&canonical);
    parts.mark("master");
    let id = match resolved {
        Ok(Some(master)) => master
            .resolve(&ResolveQuery::any_venue(PROVIDER, &inst.symbol, now_ns))
            .instrument()
            .map(|id| id.as_str().to_owned()),
        Ok(None) => {
            let why = "심볼 마스터(KR) 미커밋 — 선정 품질 행을 찾을 수 없음".to_owned();
            return (
                blank(why.clone()),
                file(set_path, SourceStatus::Missing, Some(why)),
            );
        }
        Err(error) => {
            let why = format!("심볼 마스터를 읽을 수 없음 — {error}");
            return (
                blank(why.clone()),
                file(set_path, SourceStatus::Unreadable, Some(why)),
            );
        }
    };
    let Some(id) = id else {
        let why = format!(
            "심볼 마스터가 {} 를 해석하지 못함 — 선정 품질 행을 찾을 수 없음",
            inst.symbol
        );
        return (
            blank(why.clone()),
            file(set_path, SourceStatus::Missing, Some(why)),
        );
    };
    let mut read = 0;
    let found = held.run(&features, &id, now_ns, &mut read);
    parts.mark("rows");
    parts.note("partitions_read", json!(read));
    match found {
        Err(error) => {
            let why = format!("선정 품질 lake 를 읽을 수 없음 — {error}");
            (
                blank(why.clone()),
                file(set_path, SourceStatus::Unreadable, Some(why)),
            )
        }
        Ok(Err(None)) => {
            let why = "선정 품질 미생산 — screen-inputs(가족 select)가 이 종목을 아직 판정하지 않음(최근 두 달 없음)"
                .to_owned();
            (
                blank(why.clone()),
                file(set_path, SourceStatus::Missing, Some(why)),
            )
        }
        Ok(Err(Some(at))) => {
            let kst = stock_data::calendar::local_datetime(
                at,
                stock_data::calendar::market_tz(MarketId::Kr),
            );
            let why = format!(
                "선정 품질 첫 실행이 아직 판독 전 — 러너와 같이 적재 15분 뒤(한국시각 {})부터 보임",
                kst.format("%m-%d %H:%M")
            );
            (
                blank(why.clone()),
                file(set_path, SourceStatus::Missing, Some(why)),
            )
        }
        Ok(Ok((partition, run))) => (
            block(&run),
            file(
                format!("data/{LAKE_FEATURES}/{FEATURES_DATASET}/{partition}"),
                SourceStatus::Ok,
                None,
            ),
        ),
    }
}

/// Marks a `selection_quality` block with the instrument's as-of `session` (module doc, "Point in
/// time"): `as_of_session`, and `stale` = the run judged another session (the runner reads it as
/// unknown). `session` `Err` = no as-of session knowable: `stale` is null with the reason. A block
/// without a run (`blank_reason`) is left as it is.
pub fn mark_session(block: &mut Value, session: &Result<NaiveDate, String>) {
    let Some(map) = block.as_object_mut() else {
        return;
    };
    if !map.get("blank_reason").is_none_or(Value::is_null) {
        return;
    }
    let judged = map
        .get("session")
        .and_then(Value::as_str)
        .map(str::to_owned);
    match session {
        Ok(day) => {
            let day = day.format("%Y-%m-%d").to_string();
            map.insert(
                "stale".into(),
                json!(judged.as_deref() != Some(day.as_str())),
            );
            map.insert("as_of_session".into(), json!(day));
            map.insert("as_of_session_blank_reason".into(), Value::Null);
        }
        Err(why) => {
            map.insert("stale".into(), Value::Null);
            map.insert("as_of_session".into(), Value::Null);
            map.insert("as_of_session_blank_reason".into(), json!(why));
            map.insert(
                "stale_blank_reason".into(),
                reasons::unjudgeable(
                    format!("종목의 기준 세션을 정할 수 없어 실행 세션과 견주지 않음 — {why}"),
                    "lake 일봉 기준 세션",
                    "세션 없음",
                ),
            );
        }
    }
}

fn session_of(value: Option<f64>) -> Option<String> {
    let v = value.filter(|v| v.fract() == 0.0)?;
    NaiveDate::parse_from_str(&format!("{}", v as i64), "%Y%m%d")
        .ok()
        .map(|d| d.format("%Y-%m-%d").to_string())
}

/// The block of one run (module doc).
fn block(run: &Run) -> Value {
    let value = |field: &str| run.get(field).flatten();
    let eligible = match value("eligible") {
        Some(1.0) => Some(true),
        Some(0.0) => Some(false),
        _ => None,
    };
    let bits = value("ineligible_bits")
        .filter(|v| v.fract() == 0.0)
        .map(|v| v as i64);
    let ineligible: Option<Vec<&str>> = bits.map(|bits| {
        INELIGIBLE_CODES
            .iter()
            .filter(|(bit, _)| bits & bit != 0)
            .map(|(_, code)| *code)
            .collect()
    });
    let rules: Vec<Value> = RULES
        .iter()
        .zip(["pctile_a", "pctile_b"])
        .map(|(&(field, tag, reason_field), pctile)| {
            let verdict = match run.get(field) {
                Some(Some(1.0)) => Some(true),
                Some(Some(0.0)) => Some(false),
                _ => None,
            };
            // The producer's reason row, read as written (module doc).
            let code = value(reason_field)
                .filter(|v| v.fract() == 0.0)
                .map(|v| v as i64);
            let (missing_reason, missing_reason_code) = match (run.get(field), verdict) {
                (_, Some(_)) => (None, None),
                (Some(None), None) => match code {
                    None => (Some(UNRECORDED), None),
                    Some(code) => (
                        Some(
                            SELECT_MISSING_REASONS
                                .iter()
                                .find(|(c, _)| *c == code)
                                .map_or(UNLISTED_REASON_CODE, |(_, name)| *name),
                        ),
                        Some(code),
                    ),
                },
                // No row, or a value other than 1/0: a producer contract the block cannot read.
                (_, None) => (Some(NOT_PRODUCED), None),
            };
            json!({
                "id": field,
                "tag": tag,
                "verdict": verdict,
                "missing_reason": missing_reason,
                "missing_reason_code": missing_reason_code,
                "pctile": value(pctile),
            })
        })
        .collect();
    let factors: serde_json::Map<String, Value> = FACTORS
        .iter()
        .map(|f| ((*f).to_owned(), json!(value(f))))
        .collect();
    let scope = match value("fund_scope") {
        Some(1.0) => Some("consolidated"),
        Some(2.0) => Some("separate"),
        _ => None,
    };
    let failed = ineligible.clone().unwrap_or_default().join("·");
    let mut out = json!({
        "authority": "OBSERVATION_WEIGHT_0",
        "set": SET_SELECT,
        "feature_version": run.version,
        "session": session_of(value("session")),
        "cutoff_at": rfc3339_micros(run.ts_ns.div_euclid(1_000)),
        "produced_at": rfc3339_micros(run.available_at_ns.div_euclid(1_000)),
        "knowable_at": rfc3339_micros(run.knowable_ns().div_euclid(1_000)),
        "eligible": eligible,
        "ineligible_bits": bits,
        "ineligible": ineligible,
        "rules": rules,
        "factors": factors,
        "fund_fiscal_year": value("fund_fiscal_year").map(|v| v as i64),
        "fund_scope": scope,
        "blank_reason": Value::Null,
    });
    // A field of the run is `MISSING` (no row, or a quality the runner reads as unknown) unless
    // the producer wrote it; the rules name their own missing reason (module doc). One cause for
    // every missing field of the run (the key names the field).
    let missing = reasons::unjudgeable(
        if failed.is_empty() {
            "생산자 실행에 이 값 없음(MISSING)".to_string()
        } else {
            format!("생산자 실행에 이 값 없음(MISSING) — 부적격 {failed}")
        },
        "screen-inputs scrin_select",
        "MISSING",
    );
    reason_row(&mut out["factors"], |_, _| missing.clone());
    if let Some(rules) = out.get_mut("rules").and_then(Value::as_array_mut) {
        for rule in rules {
            reason_row(rule, |view, key| rule_reason(view, key, &missing));
        }
    }
    reason_row(&mut out, |_, key| match key {
        "session" => reasons::unjudgeable(
            "생산자 실행에 판정 세션(session) 행 없음 또는 YYYYMMDD 정수 아님",
            "screen-inputs scrin_select session",
            "MISSING",
        ),
        "eligible" => reasons::unjudgeable(
            "생산자 실행에 적격(eligible) 행 없음 또는 1·0 아닌 값",
            "screen-inputs scrin_select eligible",
            "MISSING",
        ),
        "ineligible_bits" | "ineligible" | "fund_fiscal_year" => missing.clone(),
        "fund_scope" => reasons::unjudgeable(
            "생산자 실행의 재무 범위(fund_scope)가 없거나 1(연결)·2(별도) 아님",
            "screen-inputs scrin_select fund_scope",
            "MISSING",
        ),
        "cutoff_at" | "produced_at" | "knowable_at" => reasons::unjudgeable(
            "실행의 이 시각을 UTC 시각으로 바꾸지 못함",
            "screen-inputs scrin_select 시각",
            "범위 밖",
        ),
        _ => unexplained("선정 품질 실행", key),
    });
    out
}

/// Why a rule cell of a run is blank: a judged rule has no missing reason code; a `MISSING` rule
/// names the producer's reason row (`SELECT_MISSING_REASONS`), or that the run predates the
/// reason rows (`unrecorded`), or that it has no readable row (`not_produced`).
fn rule_reason(rule: &serde_json::Map<String, Value>, key: &str, missing: &Value) -> Value {
    let judged = rule
        .get("verdict")
        .is_some_and(|verdict| !verdict.is_null());
    let why = rule.get("missing_reason").and_then(Value::as_str);
    let code = rule.get("missing_reason_code").and_then(Value::as_i64);
    match (key, why) {
        ("missing_reason_code", _) if judged => {
            reasons::not_applicable("규칙 판정 있음 — 미판정 사유 코드 없음")
        }
        (_, Some(UNRECORDED)) if key != "pctile" => reasons::unjudgeable(
            "규칙 값 MISSING — 사유 행 없음(사유 행 도입 전 실행)",
            "screen-inputs scrin_select 규칙 사유",
            "사유 행 없음",
        ),
        (_, Some(NOT_PRODUCED)) if key != "pctile" => reasons::unjudgeable(
            "규칙 행 없음 또는 1·0 아닌 값 — 생산자 계약으로 읽지 못함",
            "screen-inputs scrin_select 규칙",
            "행 없음",
        ),
        ("verdict", Some(UNLISTED_REASON_CODE)) => reasons::unjudgeable(
            format!(
                "규칙 값 MISSING — 생산자 사유 코드 {}(설명 표 밖)",
                code.map_or_else(|| "칸 없음".to_string(), |c| c.to_string())
            ),
            "screen-inputs scrin_select 규칙 사유",
            "설명 표 밖",
        ),
        ("verdict", Some(name)) => reasons::unjudgeable(
            format!("규칙 값 MISSING — 생산자 사유 {name}"),
            "screen-inputs scrin_select 규칙 사유",
            "MISSING",
        ),
        ("pctile", _) => missing.clone(),
        _ => unexplained("선정 품질 규칙", key),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(fields: &[(&str, Option<f64>)]) -> Run {
        Run {
            ts_ns: 1_000_000_000,
            available_at_ns: 2_000_000_000,
            version: "1.0.0".into(),
            fields: fields.iter().map(|(k, v)| ((*k).to_owned(), *v)).collect(),
        }
    }

    /// The bits split into codes; a `MISSING` rule names the producer's own reason row, a run
    /// before the reason rows says so, an unlisted code is shown as unlisted with its number, and
    /// a rule without a row is not produced — nothing is inferred from the other fields.
    #[test]
    fn bits_and_missing_reasons_are_the_producers_rows() {
        let outside = block(&run(&[
            ("session", Some(20_261_006.0)),
            ("eligible", Some(0.0)),
            ("ineligible_bits", Some(f64::from(2 | 8))),
            ("rule_a_trend_cash", None),
            ("rule_a_reason", Some(1.0)),
            ("rule_b_high_value", None),
            ("rule_b_reason", Some(1.0)),
        ]));
        assert_eq!(outside["session"], "2026-10-06");
        assert_eq!(
            outside["ineligible"],
            json!(["price_below_floor", "history_short"])
        );
        assert_eq!(outside["rules"][0]["missing_reason"], "outside_population");
        assert_eq!(outside["rules"][0]["missing_reason_code"], 1);
        assert_eq!(outside["rules"][1]["verdict"], Value::Null);

        // The reason row decides, not the other fields: eligible with a fiscal year and its
        // input present, yet the producer said "no annual statement" — that is what is shown.
        let stated = block(&run(&[
            ("eligible", Some(1.0)),
            ("ineligible_bits", Some(0.0)),
            ("fund_fiscal_year", Some(2025.0)),
            ("cash_quality", Some(1.0)),
            ("rule_a_trend_cash", None),
            ("rule_a_reason", Some(2.0)),
            ("rule_b_high_value", None),
            ("rule_b_reason", Some(9.0)),
        ]));
        assert_eq!(stated["ineligible"], json!([]));
        assert_eq!(stated["rules"][0]["missing_reason"], "no_annual_statement");
        assert_eq!(stated["rules"][1]["missing_reason"], UNLISTED_REASON_CODE);
        assert_eq!(stated["rules"][1]["missing_reason_code"], 9);

        // A run of rule .1: MISSING without a reason row is unrecorded, never a guess.
        let old = block(&run(&[
            ("eligible", Some(0.0)),
            ("ineligible_bits", Some(2.0)),
            ("rule_a_trend_cash", None),
            ("rule_b_high_value", Some(0.0)),
        ]));
        assert_eq!(old["rules"][0]["missing_reason"], UNRECORDED);
        assert_eq!(old["rules"][0]["missing_reason_code"], Value::Null);
        assert_eq!(old["rules"][1]["missing_reason"], Value::Null);

        let decided = block(&run(&[
            ("eligible", Some(1.0)),
            ("fund_fiscal_year", Some(2025.0)),
            ("fund_scope", Some(2.0)),
            ("cash_quality", Some(1.0)),
            ("earn_yield", None),
            ("rule_a_trend_cash", Some(1.0)),
            ("pctile_a", Some(0.04)),
        ]));
        assert_eq!(decided["rules"][0]["verdict"], true);
        assert_eq!(decided["rules"][0]["missing_reason"], Value::Null);
        assert_eq!(decided["rules"][0]["tag"], "SELECT_QUALITY_TREND_CASH");
        assert_eq!(decided["rules"][0]["pctile"], 0.04);
        // No rule-b row at all.
        assert_eq!(decided["rules"][1]["missing_reason"], NOT_PRODUCED);
        assert_eq!(decided["fund_scope"], "separate");
        assert_eq!(decided["factors"]["earn_yield"], Value::Null);
        assert_eq!(decided["authority"], "OBSERVATION_WEIGHT_0");
    }

    /// The newest run knowable at a request instant is shown — the runner's admission rule, never
    /// the commit instant: a run committed within the delay leaves the one before it shown.
    #[test]
    fn the_newest_knowable_run_is_shown_from_the_runners_admission_on() {
        use crate::composition::runner_inputs::FEATURE_ADMISSION_DELAY_NS;
        let at = |ts: i64, available: i64| Run {
            ts_ns: ts,
            available_at_ns: available,
            version: "1.0.0".into(),
            fields: BTreeMap::new(),
        };
        let held = Newest {
            latest: at(20, 200),
            prior: Some(at(10, 100)),
        };
        let shown = |now: i64| held.knowable(now).map(|r| r.ts_ns);
        assert_eq!(shown(200), None);
        assert_eq!(shown(100 + FEATURE_ADMISSION_DELAY_NS), Some(10));
        assert_eq!(shown(200 + FEATURE_ADMISSION_DELAY_NS - 1), Some(10));
        assert_eq!(shown(200 + FEATURE_ADMISSION_DELAY_NS), Some(20));
    }

    /// The as-of session marks a run of another session stale, and a missing one says why.
    #[test]
    fn mark_session_compares_the_judged_session_with_the_as_of_one() {
        let mut b = block(&run(&[("session", Some(20_261_006.0))]));
        let day = NaiveDate::from_ymd_opt(2026, 10, 6).unwrap();
        mark_session(&mut b, &Ok(day));
        assert_eq!(b["stale"], false);
        assert_eq!(b["as_of_session"], "2026-10-06");
        mark_session(&mut b, &Ok(day.succ_opt().unwrap()));
        assert_eq!(b["stale"], true);
        mark_session(&mut b, &Err("완료 일봉 없음".into()));
        assert!(b["stale"].is_null());
        assert_eq!(b["as_of_session_blank_reason"], "완료 일봉 없음");
        let mut empty = blank("미생산".into());
        mark_session(&mut empty, &Ok(day));
        assert!(empty.get("stale").is_none());
    }

    /// Every code the producer's table lists reaches the block under its own name.
    #[test]
    fn every_producer_reason_code_is_named() {
        assert_eq!(SELECT_MISSING_REASONS.len(), 4);
        for (code, name) in SELECT_MISSING_REASONS {
            let b = block(&run(&[
                ("rule_a_trend_cash", None),
                ("rule_a_reason", Some(code as f64)),
            ]));
            assert_eq!(b["rules"][0]["missing_reason"], name, "{code}");
            assert_eq!(b["rules"][0]["missing_reason_code"], code);
        }
    }
}
