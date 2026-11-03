//! `observed_tags` of the 종합 tab (contract c, 2026-10-07): the lake-fed candidate tags the
//! runner would record for one instrument at the request instant, each beside its row of the
//! stored tag-edge measurement — what was observed and whether it has been measured to matter.
//!
//! **The runner's reading, not a copy of it.** The tags are read with the runner's own reader
//! ([`LakeInputs`], refreshed through [`LakeInputs::refresh_screen`]) and its own tag functions
//! (`candidate_tags::{setup_tags, select_tags}`), at the instrument's as-of session — the
//! market-local date of its newest daily bar knowable now (`chart::knowable_session`), the
//! session the runner's screen reads. A fact the runner would read as unknown (stale, `MISSING`,
//! unresolved, not produced) is undecided here with the runner's own reason; nothing is filled.
//! The tags cover the three lake-fed sources: the screeners' input tags (`scrin_fund` ·
//! `scrin_flow` · `scrin_short`), the §19 scan setup facts (`scan_setup`) and the §3-2a
//! selection-quality rules (`scrin_select`). The bar-derived tags (trend template, engines, …)
//! are the chart's and the scan's, not this block's.
//!
//! **Edge.** Each present tag carries its STRATIFIED row of the market's committed tag edge
//! (`stock_analysis::tag_edge::read_run`) as stored — nothing is recomputed:
//!
//! * `NOT_MEASURED` — the tag is not in the candidate-tag registry, so tag edge never measures it
//!   (today `SHORT_COVER_CANDIDATE`; the `scrin_flow` tags are measured since 2026-10-07, the
//!   `scrin_fund` tags `FUND_QUALITY_STRONG` · `SUE_EARNINGS_PREMIUM` since 2026-10-08).
//! * `NOT_READY` — no committed tag edge for the market (or it cannot be read).
//! * `NO_SAMPLE` — measured, but no row, no treated candidate, or no reportable p.
//! * `NOT_SIGNIFICANT` / `SIGNIFICANT` — the row's own `significant` (FDR within its family).
//!
//! **Observation, weight 0**: no gate, grade, rank or size reads these tags.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{LazyLock, Mutex};

use chrono::NaiveDate;
use serde_json::{Map, Value, json};
use stock_analysis::tag_edge::{StoredRun, current_generation, fdr_family, read_run};
use stock_domain::lake::{LAKE_CANONICAL, LAKE_FEATURES};
use stock_domain::market::MarketId;
use stock_strategy::candidate_tags::{
    CANDIDATE_TAGS_RULE, ScreenTags, UNREGISTERED, family_of, select_tags, setup_tags,
};

use super::Instrument;
use super::overview::{reason_each, reason_row, unexplained};
use crate::composition::runner_inputs::{
    FEATURE_ADMISSION_DELAY_NS, LakeInputs, SCREEN_TAGS, SETUP_SET,
};
use crate::legacy_import::SourceStatus;
use crate::surface_http::blank;
use crate::surface_http::discover::CORE_LAKE;
use crate::surface_http::envelope::SourceFile;

/// Identity of this block's reading rule.
pub const OBSERVED_TAGS_RULE: &str = "observed-tags.2026-10-07.1";
/// How often the held [`LakeInputs`] is refreshed (it re-reads only what moved).
const REFRESH_EVERY_NS: i64 = 60 * 1_000_000_000;
/// The model's own name in `source.files`.
const SOURCE: &str = "observed_tags";

/// The block's weight note, in words.
pub const WEIGHT_NOTE: &str =
    "가중 0 관측 — 진입·순위·사이징 어디에도 쓰지 않음(측정 뒤 승격 전까지)";

/// One source of lake-fed tags.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Source {
    /// A `SCREEN_TAGS` feature set (`scrin_*`).
    Screen(&'static str),
    /// `scan_setup`.
    Setup,
    /// `scrin_select`.
    Select,
}

impl Source {
    fn id(self) -> &'static str {
        match self {
            Source::Screen(set) => set,
            Source::Setup => SETUP_SET,
            Source::Select => stock_analysis::selection::SET_SELECT,
        }
    }
}

/// What one repository root holds.
struct Held {
    inputs: LakeInputs,
    /// Market → (last refresh instant, its problem).
    refreshed: BTreeMap<&'static str, (i64, Option<String>)>,
    /// Market → (generation, the stored run).
    edges: HashMap<&'static str, (u64, StoredRun)>,
}

static CACHE: LazyLock<Mutex<HashMap<PathBuf, Held>>> = LazyLock::new(Mutex::default);

/// Whether each market's inputs were read once in this process (KR, US — [`screen_loaded`]).
static LOADED: [AtomicBool; 2] = [AtomicBool::new(false), AtomicBool::new(false)];
/// Whether each market's first read was started on its own thread ([`load_screen`]).
static LOADING: [AtomicBool; 2] = [AtomicBool::new(false), AtomicBool::new(false)];

fn slot_of(market: MarketId) -> usize {
    match market {
        MarketId::Kr => 0,
        MarketId::Us => 1,
    }
}

/// Whether `market`'s lake inputs were read once in this process — its first refresh landed,
/// with its problem or none. After it, a junk screen ([`junk_verdicts`]) reads what moved within
/// a refresh's time; before it, the screen's first call reads every instrument's inputs of the
/// market (KR 3.77 M observations, US 2.29 M) under the cache's one lock — 2026-11-03 the desk's
/// first tick waited 93 s on it (`calendar_lists`), beside the start's own warm reads.
pub(crate) fn screen_loaded(market: MarketId) -> bool {
    LOADED[slot_of(market)].load(Ordering::Acquire)
}

/// Starts the first read of `market`'s lake inputs under `root` on a thread of its own (once per
/// process; a thread that cannot start leaves the read to the next call) — a caller that cannot
/// wait for it ([`screen_loaded`]) says why its screen is not there yet.
pub(crate) fn load_screen(root: &Path, market: MarketId) {
    let slot = slot_of(market);
    if LOADING[slot].swap(true, Ordering::AcqRel) {
        return;
    }
    let root = root.to_path_buf();
    let started = std::thread::Builder::new()
        .name(format!("screen-inputs-{}", market.code()))
        .spawn(move || {
            land_apart(&LOADED[slot], || {
                let now_ns = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .ok()
                    .and_then(|since| i64::try_from(since.as_nanos()).ok())
                    .unwrap_or(0);
                let mut cache = CACHE
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                let held = cache
                    .entry(root.clone())
                    .or_insert_with(|| Held::new(&root));
                let _ = held.refresh(market, now_ns);
            });
        });
    if started.is_err() {
        LOADING[slot].store(false, Ordering::Release);
    }
}

/// Runs `read`, then says the first read landed in `loaded` whatever `read` gave — a panic
/// included: a read that did not land leaves the next screen to read in place, as the screen did
/// before the first read ran apart, never a list that waits for it for good.
fn land_apart(loaded: &AtomicBool, read: impl FnOnce()) {
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(read));
    loaded.store(true, Ordering::Release);
}

/// What the block keeps per repository root (the desk's `OPEN_CENSUS`, DESK-1101-RUN P3-3): the
/// runner's lake inputs it reads the tags with — every instrument's, refreshed each
/// [`REFRESH_EVERY_NS`] — and the tag-edge runs. A refresh holding the cache right now is said,
/// not waited for.
pub fn held_census() -> serde_json::Value {
    let held = match CACHE.try_lock() {
        Ok(held) => held,
        Err(std::sync::TryLockError::Poisoned(held)) => held.into_inner(),
        Err(std::sync::TryLockError::WouldBlock) => {
            return serde_json::json!({ "unavailable": "a read holds it now" });
        }
    };
    serde_json::Value::Array(
        held.iter()
            .map(|(root, held)| {
                serde_json::json!({
                    "root": root.display().to_string(),
                    "inputs": held.inputs.census(),
                    "edges": held.edges.len(),
                })
            })
            .collect(),
    )
}

fn file(path: String, status: SourceStatus, blank_reason: Option<String>) -> SourceFile {
    SourceFile {
        name: SOURCE,
        path,
        mtime: None,
        status,
        blank_reason,
    }
}

fn market_of(inst: &Instrument) -> MarketId {
    if inst.market == MarketId::Us.code() {
        MarketId::Us
    } else {
        MarketId::Kr
    }
}

impl Held {
    fn new(root: &Path) -> Held {
        Held {
            inputs: LakeInputs::from_lake(
                Some(root.join("data").join(LAKE_CANONICAL)),
                Some(root.join("data").join(LAKE_FEATURES)),
            ),
            refreshed: BTreeMap::new(),
            edges: HashMap::new(),
        }
    }

    /// Refreshes `market` when its last refresh is older than [`REFRESH_EVERY_NS`]; the problem
    /// of the last refresh (what was read stays).
    fn refresh(&mut self, market: MarketId, now_ns: i64) -> Option<String> {
        if let Some((at, problem)) = self.refreshed.get(market.code())
            && now_ns.saturating_sub(*at) < REFRESH_EVERY_NS
        {
            return problem.clone();
        }
        let problem = self.inputs.refresh_screen(&[market], now_ns).err();
        self.refreshed
            .insert(market.code(), (now_ns, problem.clone()));
        LOADED[slot_of(market)].store(true, Ordering::Release);
        problem
    }

    /// The committed tag edge of `market`, re-read when its generation moved.
    fn edge(&mut self, root: &Path, market: MarketId) -> Result<Option<&StoredRun>, String> {
        let lake = root.join(CORE_LAKE);
        let code = market.code();
        let Some(generation) =
            current_generation(&lake, code).map_err(|e| format!("tag edge 읽기 실패 — {e}"))?
        else {
            self.edges.remove(code);
            return Ok(None);
        };
        if self.edges.get(code).is_none_or(|(g, _)| *g != generation) {
            match read_run(&lake, code).map_err(|e| format!("tag edge 읽기 실패 — {e}"))? {
                Some(run) => {
                    self.edges.insert(code, (generation, run));
                }
                None => {
                    self.edges.remove(code);
                    return Ok(None);
                }
            }
        }
        Ok(self.edges.get(code).map(|(_, run)| run))
    }
}

/// The present and undecided tags of one source, and why the source is unknown when it is.
struct Read {
    source: Source,
    tags: ScreenTags,
    /// Per undecided tag (screen inputs) or for the whole source (setups, selection).
    why: BTreeMap<String, String>,
    unknown: Option<String>,
}

/// The tag-edge part of one present tag (module doc, "Edge"), with why each blank is blank.
fn edge_of(tag: &str, run: &Result<Option<&StoredRun>, String>) -> Value {
    let mut edge = edge_cells(tag, run);
    reason_row(&mut edge, edge_reason);
    edge
}

/// Why a tag-edge cell is blank: a measured row has no reason; a tag outside the candidate-tag
/// registry has no FDR family; a row without a sample (or a p) leaves its statistics empty for
/// the reason it states; a stored row's own empty cell is the measurement's.
fn edge_reason(row: &Map<String, Value>, key: &str) -> Value {
    let status = row
        .get("status")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let why = row.get("reason").and_then(Value::as_str);
    match (key, why) {
        ("reason", _) => {
            blank::not_applicable(format!("측정 결과 있음({status}) — 미측정 사유 없음"))
        }
        ("fdr_family", _) if status == "NOT_MEASURED" => {
            blank::not_applicable("후보 태그 목록 밖 태그 — FDR 묶음 없음")
        }
        (_, Some(why)) => {
            blank::unjudgeable(format!("{status} — {why}"), "tag edge 측정 행", "표본 없음")
        }
        _ => blank::unjudgeable(
            "tag edge 측정 행에 이 값 없음",
            "tag edge 측정 행",
            "값 없음",
        ),
    }
}

/// [`edge_of`] before its reasons.
fn edge_cells(tag: &str, run: &Result<Option<&StoredRun>, String>) -> Value {
    let family = family_of(tag);
    let base = |status: &str, reason: Option<String>| {
        json!({
            "status": status,
            "reason": reason,
            "fdr_family": (family != UNREGISTERED).then(|| fdr_family(tag)),
        })
    };
    if family == UNREGISTERED {
        return base(
            "NOT_MEASURED",
            Some("후보 태그 목록에 없는 태그 — tag edge 가 측정하지 않음".into()),
        );
    }
    let run = match run {
        Err(why) => return base("NOT_READY", Some(why.clone())),
        Ok(None) => {
            return base(
                "NOT_READY",
                Some("이 시장의 tag edge 가 아직 커밋되지 않음".into()),
            );
        }
        Ok(Some(run)) => run,
    };
    let Some(row) = run
        .edges
        .iter()
        .find(|row| row["tag"].as_str() == Some(tag))
    else {
        return base(
            "NO_SAMPLE",
            Some("측정 판에 이 태그 행 없음 — 이 태그를 단 후보 기록이 아직 없음".into()),
        );
    };
    let treat_n = row["treat_n"].as_i64().unwrap_or(0);
    let (status, reason) = if treat_n == 0 {
        ("NO_SAMPLE", Some("이 태그를 단 후보 0건".to_owned()))
    } else if row["p_value"].is_null() {
        (
            "NO_SAMPLE",
            Some("결과가 갈린 세션이 너무 적어 p 를 내지 않음".to_owned()),
        )
    } else if row["significant"] == json!(true) {
        ("SIGNIFICANT", None)
    } else {
        ("NOT_SIGNIFICANT", None)
    };
    json!({
        "status": status,
        "reason": reason,
        "fdr_family": fdr_family(tag),
        "treat_n": row["treat_n"],
        "treat_hits": row["treat_hits"],
        "control_n": row["control_n"],
        "treat_rate": row["pooled_treat_rate"],
        "control_rate": row["pooled_control_rate"],
        "edge": row["edge"],
        "p_value": row["p_value"],
        "q_value": row["q_value"],
        "significant": row["significant"],
        "n_informative": row["n_informative"],
    })
}

/// The KRX designation of each KR `ticker` at `now_ns` as the runner reads it — the runner's own
/// reader over the `LakeInputs` this block already holds for `root` (refreshed the same way,
/// [`LakeInputs::designation`]: the five `kr_status` fields of the latest knowable observation
/// made on or after `fresh_from`, `classify_features` over them) — and the refresh's problem (what
/// was read stays). The lists model's `flags` (`runtime::lists`) reads this; nothing here judges.
pub(crate) fn designations(
    root: &Path,
    tickers: &[String],
    now_ns: i64,
    fresh_from: NaiveDate,
) -> (
    Vec<(
        String,
        crate::composition::runner_inputs::DesignationReading,
    )>,
    Option<String>,
) {
    let mut cache = CACHE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let held = cache
        .entry(root.to_path_buf())
        .or_insert_with(|| Held::new(root));
    let problem = held.refresh(MarketId::Kr, now_ns);
    let readings = tickers
        .iter()
        .map(|ticker| {
            (
                ticker.clone(),
                held.inputs.designation(ticker, now_ns, fresh_from),
            )
        })
        .collect();
    (readings, problem)
}

/// The junk filter's verdict on each of `instruments` (runner instrument ids) of `market` for a
/// detection on the daily bar of `session` of `calendar`, at `now_ns` — the runner's own judge
/// ([`crate::composition::junk_filter::judge_at`]) over the `LakeInputs` this block holds for
/// `root` (refreshed the same way) — and the refresh's problem. The lists' first-filter screen
/// (`runtime::lists`, FLOW-1018 §1-1) reads this, as the runner's display pass did; nothing here
/// judges of its own.
pub(crate) fn junk_verdicts(
    root: &Path,
    market: MarketId,
    instruments: &[String],
    (session, calendar): (NaiveDate, &dyn stock_data::calendar::MarketCalendar),
    now_ns: i64,
) -> (
    Vec<(String, crate::composition::junk_filter::JunkVerdict)>,
    Option<String>,
) {
    let mut cache = CACHE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let held = cache
        .entry(root.to_path_buf())
        .or_insert_with(|| Held::new(root));
    let problem = held.refresh(market, now_ns);
    let verdicts = instruments
        .iter()
        .map(|instrument| {
            (
                instrument.clone(),
                crate::composition::junk_filter::judge_at(
                    &held.inputs,
                    market,
                    instrument,
                    (session, calendar),
                    now_ns,
                ),
            )
        })
        .collect();
    (verdicts, problem)
}

/// The `observed_tags` block of `inst` at `now_ns` for its as-of `session`, and its
/// `source.files` entry (module doc). Never an error of the tab: what cannot be read is a
/// `blank_reason` (no session) or a source's `unknown` reason.
pub fn read(
    root: &Path,
    inst: &Instrument,
    session: &Result<NaiveDate, String>,
    now_ns: i64,
) -> (Value, SourceFile) {
    let market = market_of(inst);
    let path = format!("data/{LAKE_FEATURES}");
    let session = match session {
        Ok(day) => *day,
        Err(why) => {
            let why = format!("판정 세션을 정할 수 없음 — {why}");
            return (
                json!({ "rule": OBSERVED_TAGS_RULE, "blank_reason": why }),
                file(path, SourceStatus::Missing, Some(why)),
            );
        }
    };
    let mut cache = CACHE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let held = cache
        .entry(root.to_path_buf())
        .or_insert_with(|| Held::new(root));
    let problem = held.refresh(market, now_ns);

    let mut reads: Vec<Read> = Vec::new();
    let screen = held
        .inputs
        .screen_inputs(market, &inst.symbol, now_ns, session);
    for (set, _, tag, _) in SCREEN_TAGS {
        let source = Source::Screen(set);
        let at = match reads.iter().position(|r| r.source == source) {
            Some(at) => at,
            None => {
                reads.push(Read {
                    source,
                    tags: ScreenTags::default(),
                    why: BTreeMap::new(),
                    unknown: None,
                });
                reads.len() - 1
            }
        };
        let read = &mut reads[at];
        match (screen.decided.get(tag), screen.undecided.get(tag)) {
            (Some(true), _) => read.tags.present.push(tag.to_owned()),
            (Some(false), _) => {}
            (None, why) => {
                read.tags.undecided.push(tag.to_owned());
                read.why.insert(
                    tag.to_owned(),
                    why.cloned().unwrap_or_else(|| "판정 없음".into()),
                );
            }
        }
    }
    // A screen source whose every tag is undecided for one reason is unknown as a whole.
    for read in &mut reads {
        let reasons: Vec<&String> = read.why.values().collect();
        if read.tags.present.is_empty()
            && !reasons.is_empty()
            && reasons.len()
                == SCREEN_TAGS
                    .iter()
                    .filter(|t| t.0 == read.source.id())
                    .count()
            && reasons.iter().all(|r| *r == reasons[0])
        {
            read.unknown = Some(reasons[0].clone());
        }
    }
    let setup = held
        .inputs
        .scan_setups(market, &inst.symbol, now_ns, session);
    reads.push(Read {
        source: Source::Setup,
        unknown: match &setup {
            stock_strategy::candidate_tags::SetupReading::Unknown(why) => Some(why.clone()),
            stock_strategy::candidate_tags::SetupReading::Scanned { .. } => None,
        },
        tags: setup_tags(&setup),
        why: BTreeMap::new(),
    });
    let select = held
        .inputs
        .select_quality(market, &inst.symbol, now_ns, session);
    reads.push(Read {
        source: Source::Select,
        unknown: match &select {
            stock_strategy::candidate_tags::SelectReading::Unknown(why) => Some(why.clone()),
            stock_strategy::candidate_tags::SelectReading::Judged { .. } => None,
        },
        tags: select_tags(&select),
        why: BTreeMap::new(),
    });

    let edge_run = held.edge(root, market);
    let mut items: Vec<Value> = Vec::new();
    let mut sources: Vec<Value> = Vec::new();
    for read in &reads {
        for tag in &read.tags.present {
            items.push(json!({
                "code": tag,
                "family": family_of(tag),
                "source": read.source.id(),
                "edge": edge_of(tag, &edge_run),
            }));
        }
        let mut undecided = Value::Array(if read.unknown.is_some() {
            Vec::new()
        } else {
            read.tags
                .undecided
                .iter()
                .map(|tag| json!({ "code": tag, "reason": read.why.get(tag) }))
                .collect()
        });
        reason_each(&mut undecided, |_, key| match key {
            "reason" => blank::unjudgeable(
                "러너 판독이 이 태그를 미판정으로 두면서 사유를 남기지 않음",
                "러너 화면 입력 판독",
                "사유 없음",
            ),
            _ => unexplained("관측 태그 미판정", key),
        });
        let mut source = json!({
            "id": read.source.id(),
            "status": if read.unknown.is_some() { "UNKNOWN" } else { "READ" },
            "reason": read.unknown,
            "present": read.tags.present.len(),
            "undecided": undecided,
        });
        blank::reason_nulls(&mut source, |key| match key {
            "reason" => blank::not_applicable("원천을 읽음(READ) — 원천 전체 미판정 사유 없음"),
            _ => unexplained("관측 태그 원천", key),
        });
        sources.push(source);
    }
    let mut head = match &edge_run {
        Ok(Some(run)) => {
            let h = &run.head;
            json!({
                "status": "READY",
                "reason": Value::Null,
                "rule": h["rule"],
                "as_of_date": h["as_of_date"],
                "forward_rule": h["forward_rule"],
                "hit_threshold_pct": h["hit_threshold_pct"],
                "fdr_method": h["fdr_method"],
                "fdr_level": h["fdr_level"],
                "generation": run.generation,
            })
        }
        Ok(None) => {
            json!({ "status": "NOT_READY", "reason": "이 시장의 tag edge 가 아직 커밋되지 않음" })
        }
        Err(why) => json!({ "status": "NOT_READY", "reason": why }),
    };
    blank::reason_nulls(&mut head, |key| match key {
        "reason" => blank::not_applicable("이 시장의 tag edge 커밋됨(READY) — 미준비 사유 없음"),
        _ => blank::unjudgeable(
            "tag edge 머리에 이 칸 없음",
            "tag edge 커밋 머리",
            "칸 없음",
        ),
    });
    let mut block = Map::new();
    block.insert("rule".into(), json!(OBSERVED_TAGS_RULE));
    block.insert("tags_rule".into(), json!(CANDIDATE_TAGS_RULE));
    block.insert("authority".into(), json!("OBSERVATION_WEIGHT_0"));
    block.insert("weight_note".into(), json!(WEIGHT_NOTE));
    block.insert(
        "as_of_session".into(),
        json!(session.format("%Y-%m-%d").to_string()),
    );
    block.insert(
        "admission_delay_minutes".into(),
        json!(FEATURE_ADMISSION_DELAY_NS / 60_000_000_000),
    );
    block.insert("items".into(), Value::Array(items));
    block.insert("sources".into(), Value::Array(sources));
    block.insert("tag_edge".into(), head);
    block.insert("refresh_problem".into(), json!(problem));
    block.insert("blank_reason".into(), Value::Null);
    let status = if problem.is_some() {
        SourceStatus::Unreadable
    } else {
        SourceStatus::Ok
    };
    let mut block = Value::Object(block);
    blank::reason_nulls(&mut block, |key| match key {
        "refresh_problem" => {
            blank::not_applicable("마지막 lake 새로 읽기에 문제 없음 — 문제 칸 비움")
        }
        _ => unexplained("관측 태그", key),
    });
    (block, file(path, status, problem))
}

#[cfg(test)]
mod tests {
    use super::*;
    use stock_data::screen::screeners::tags::{SHORT_COVER, SHORT_SURGE_RISK};

    fn run(edges: Vec<Value>) -> StoredRun {
        StoredRun {
            generation: 3,
            head: json!({"rule": "tag-edge.test"}),
            edges,
            verdict: Vec::new(),
        }
    }

    /// The census lists a held root with its lake inputs' counts (nothing read yet: no market)
    /// and leaves with it.
    #[test]
    fn the_held_census_lists_each_root_with_its_inputs() {
        let root = std::env::temp_dir().join(format!("observed-census-{}", std::process::id()));
        CACHE
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(root.clone(), Held::new(&root));
        let named = root.display().to_string();
        let census = held_census();
        let mine: Vec<&Value> = census
            .as_array()
            .map(|roots| {
                roots
                    .iter()
                    .filter(|r| r["root"] == named.as_str())
                    .collect()
            })
            .unwrap_or_default();
        assert_eq!(mine.len(), 1, "{census}");
        assert_eq!(mine[0]["inputs"], json!({}));
        assert_eq!(mine[0]["edges"], 0);
        CACHE
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(&root);
    }

    /// The first read of a market's inputs runs on its own thread and is said loaded once its
    /// refresh lands (a lake that is not there included: its problem is the screen's to say), so
    /// the importer's tick never waits for it (`Materializer::calendar_lists`).
    #[test]
    fn the_first_read_of_the_inputs_runs_apart_and_is_said_when_it_lands() {
        let root = std::env::temp_dir().join(format!("observed-load-{}", std::process::id()));
        load_screen(&root, MarketId::Us);
        load_screen(&root, MarketId::Us);
        let started = std::time::Instant::now();
        while !screen_loaded(MarketId::Us) {
            assert!(
                started.elapsed() < std::time::Duration::from_secs(30),
                "the first read never landed"
            );
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        CACHE
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(&root);
        // A first read that panics still lands: the next screen reads in place.
        static LANDED: AtomicBool = AtomicBool::new(false);
        std::thread::spawn(|| land_apart(&LANDED, || panic!("an unreadable lake")))
            .join()
            .expect("the panic is the read's");
        assert!(LANDED.load(Ordering::Acquire));
    }

    /// Each status is the stored row's own: an unregistered tag is never measured, no run is not
    /// ready, a missing row · no treated candidate · no p is no sample, and `significant` is the
    /// row's — never recomputed from q.
    #[test]
    fn the_edge_status_is_the_stored_rows_own() {
        assert_eq!(family_of(SHORT_COVER), UNREGISTERED);
        let none: Result<Option<&StoredRun>, String> = Ok(None);
        assert_eq!(edge_of(SHORT_COVER, &none)["status"], "NOT_MEASURED");
        assert_eq!(edge_of(SHORT_SURGE_RISK, &none)["status"], "NOT_READY");
        let failed: Result<Option<&StoredRun>, String> = Err("lake".into());
        assert_eq!(edge_of(SHORT_SURGE_RISK, &failed)["reason"], "lake");

        let row = |treat_n: i64, p: Value, significant: bool| {
            json!({"tag": SHORT_SURGE_RISK, "treat_n": treat_n, "treat_hits": 3, "control_n": 90,
                   "pooled_treat_rate": 0.3, "pooled_control_rate": 0.1, "edge": 0.2,
                   "p_value": p, "q_value": 0.5, "significant": significant, "n_informative": 4})
        };
        let empty = run(Vec::new());
        assert_eq!(
            edge_of(SHORT_SURGE_RISK, &Ok(Some(&empty)))["status"],
            "NO_SAMPLE"
        );
        let zero = run(vec![row(0, json!(0.01), false)]);
        assert_eq!(
            edge_of(SHORT_SURGE_RISK, &Ok(Some(&zero)))["status"],
            "NO_SAMPLE"
        );
        let no_p = run(vec![row(10, Value::Null, false)]);
        assert_eq!(
            edge_of(SHORT_SURGE_RISK, &Ok(Some(&no_p)))["status"],
            "NO_SAMPLE"
        );
        // q = 0.5 but the stored row says significant: the row decides.
        let sig = run(vec![row(10, json!(0.01), true)]);
        let e = edge_of(SHORT_SURGE_RISK, &Ok(Some(&sig)));
        assert_eq!(e["status"], "SIGNIFICANT");
        assert_eq!(e["treat_rate"], 0.3);
        assert_eq!(e["fdr_family"], "base");
        let not = run(vec![row(10, json!(0.2), false)]);
        assert_eq!(
            edge_of(SHORT_SURGE_RISK, &Ok(Some(&not)))["status"],
            "NOT_SIGNIFICANT"
        );
    }

    /// No session: a blank with the reason. An empty repository: every source unknown with the
    /// runner's reason, the tag edge not ready, the refresh problem named — never an error.
    #[test]
    fn an_empty_lake_reads_as_unknown_sources_not_an_error() {
        let root = std::env::temp_dir().join(format!("host-observed-{}", std::process::id()));
        let inst = crate::surface_http::analysis::instrument(Some("KR"), Some("005930")).unwrap();
        let (blank, file) = read(&root, &inst, &Err("일봉 없음".into()), 1);
        assert!(
            blank["blank_reason"]
                .as_str()
                .unwrap()
                .contains("일봉 없음")
        );
        assert_eq!(file.status, SourceStatus::Missing);

        let day = NaiveDate::from_ymd_opt(2026, 10, 6).unwrap();
        let (block, _) = read(&root, &inst, &Ok(day), 1_791_320_400_000_000_000);
        assert_eq!(block["as_of_session"], "2026-10-06");
        assert_eq!(block["items"], json!([]));
        assert_eq!(block["tag_edge"]["status"], "NOT_READY");
        assert_eq!(block["authority"], "OBSERVATION_WEIGHT_0");
        for source in block["sources"].as_array().unwrap() {
            assert_eq!(source["status"], "UNKNOWN", "{source}");
            assert!(source["reason"].is_string());
        }
    }
}
