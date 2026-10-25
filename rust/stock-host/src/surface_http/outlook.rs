//! `ui.instrument_outlook.v1` — 종목 종합 전망 (`plan/UI.md` §19.2):
//! `GET /api/v1/instrument/outlook?market=KR|US&symbol=` answers, for any
//! instrument, what the runner's own rules say about it **from the same
//! functions over the same completed lake bars** — chart pattern, the S04
//! scenario, the ACCUMULATE (HIDDEN_GEM) reading and the stored horizon
//! scores — as one fact bundle the desk shows and a local LLM explains.
//! `POST /api/v1/instrument/outlook/summary` `{market, symbol}` queues that
//! explanation (one row in [`DB_FILE`], answered by
//! `scripts/ops/data_jobs/outlook_summaries.py`).
//!
//! Read only, like `ui.scenario_request.v1`: nothing is recorded, reserved,
//! ordered or changed in the runner; the POST writes one queue row and nothing
//! else. No new judgment is made here — every verdict is a kernel's, and the
//! two places this module combines verdicts are versioned rule tables stated
//! in the answer ([`PATTERN_RULE`], [`ACC_RULE`]). The stored horizon scores
//! are shown as their producer wrote them and never compared: a "relatively
//! favoured horizon" would be a judgement of the desk alone — the runner uses
//! none, and 단타 is a strategy the 2026-09-14 direction discontinued (the
//! desk-vs-runner audit, 2026-10-04 §A; the comparison rule is gone).
//!
//! # The same functions as the runner
//!
//! | block | runner | here |
//! |---|---|---|
//! | bars | the boot backfill over `daily_history` (`LakeDailyBackfill`) | the same, for the instrument and its market's benchmark (`scenario::history_with`), cached per lake `D1` generation set |
//! | `s04` | `STRUCTURE.BREAKOUT` + `swing_v1` | `scenario::answer_over` — byte for byte the `ui.scenario_request.v1` data for the same bars, without the runner's candidates (`runner_scenarios.status = NOT_READ`; a setup package's scenario is `SCENARIO_NOT_RECOMPUTED` — the runner's own is on the plan and the scenario route) |
//! | trend template · box | `derive_acc.rs` ④ (`chart_condition`) | `accumulate::chart::trend_facts` (the values `trend_template` compares) and `base_box` |
//! | `BENCHMARK.MA50_MA200` | `derive_acc::market_direction` over the benchmark lane | the same call, same lane |
//! | `HIDDEN_GEM.GRADE` · `THESIS.INVALIDATION` | `accumulate::evaluate` / `thesis` over the admissible `acc_inputs.v1` snapshot, ④ from `chart_of`, decision day = market-local date and the calendar's previous session | the same calls (`derive_acc::chart_of`, `derive_acc::walk`) |
//! | horizon scores | `company_analysis_scores.v1` (`stock-analysis scores`) | read through `overview::read` — the page's own read, the analysis-revision gate included |
//!
//! # Facts and their digest
//!
//! `facts[]` is the bundle a person or a model reads: `{id, group, text,
//! as_of, source}`, texts built from the values above only. `facts_digest` =
//! sha256 of the facts (without the request instant) and the rule versions —
//! the key an explanation is cached under: the same facts are never explained
//! twice.

use std::collections::{BTreeSet, HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime};

use axum::Router;
use axum::extract::rejection::QueryRejection;
use axum::extract::{Query, Request, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::Response;
use axum::routing::{get, post};
use chrono::NaiveDate;
use rusqlite::{Connection, OpenFlags, OptionalExtension, TransactionBehavior, params};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use stock_data::bar::Bar;
use stock_data::calendar::{MarketCalendar, local_datetime, market_tz};
use stock_domain::arrow_schema::Timeframe;
use stock_domain::market::MarketId;
use stock_strategy::accumulate::chart::{
    HIGH_WITHIN_PCT, LOOKBACK, MA_FAST, MA_MID, MA_SLOW, SLOW_TREND_WINDOW, TrendFacts, base_box,
    trend_facts,
};
use stock_strategy::accumulate::tranche::{
    GRADE_A_PPM, GRADE_B_PPM, MULT_MAX_PPM, MULT_MIN_PPM, TRANCHES,
};
use stock_strategy::accumulate::{self, DecisionDay, Evaluation as GemEvaluation, Verdict};
use stock_strategy::registry::store::ActiveSet;

use super::analysis::{self, COMPOSITE_KIND, overview};
use super::blank;
use super::command::{Refused as PostRefused, check_headers};
use super::envelope::{Effort, Published, SourceFile};
use super::materializer::{Store, now_us};
use super::scenario::{self, History};
use super::server::{AppState, json_error, respond};
use crate::composition::BarStore;
use crate::composition::acc_inputs::{AccInputBook, AccSnapshot};
use crate::composition::derive::held_bars;
use crate::composition::derive_acc::{self, market_direction};
use crate::legacy_import::SourceStatus;
use crate::legacy_import::py::rfc3339_micros;
use crate::shadow_config::ShadowConfig;

/// `ui.instrument_outlook.v1`.
pub const INSTRUMENT_OUTLOOK: &str = "ui.instrument_outlook.v1";
/// The pattern conclusion's rule table.
pub const PATTERN_RULE: &str = "outlook.pattern.v1";
/// The ACCUMULATE entry-eligibility conjunction.
pub const ACC_RULE: &str = "outlook.acc_eligibility.v1";
/// The refusal the runner gives every sized ACCUMULATE tranche:
/// `composition/plan.rs:1977` `size_tranche_one` refuses it `SAFETY_DENY`
/// with a condition starting `ACCUMULATE_UNMANAGED:` (module table "4T …
/// sized", `plan.rs:68`; "ACCUMULATE sizing", `plan.rs:176-181`) — no
/// ACCUMULATE lot management exists (`manage.rs` refuses the lot), so nothing
/// is reserved or ordered. The runner keeps it as a string literal; this is
/// the same code, restated for `acc.runner_execution` (not a desk verdict).
pub const ACCUMULATE_UNMANAGED: &str = "ACCUMULATE_UNMANAGED";
/// The no-trade reason the runner records with [`ACCUMULATE_UNMANAGED`].
pub const ACCUMULATE_UNMANAGED_REASON: &str = "SAFETY_DENY";
/// The fact texts' revision (a change re-keys every digest): v2 = no
/// horizon comparison fact.
pub const FACTS_REVISION: &str = "outlook.facts.v2";
/// The horizons block's note (`horizons.note`).
pub const HORIZONS_NOTE: &str = "생산자 점수 그대로 — 데스크는 지평을 서로 견주어 판정하지 않음(러너 미사용). 단타는 정본에서 폐기된 전략, 그 점수는 연구용 참고";
/// A stored analysis older than this (its `pit_cutoff`) is stale — the
/// analysis request route's own rule.
pub const SCORES_STALE_AFTER_HOURS: i64 = super::analysis_request::STALE_AFTER_HOURS;
/// Cached bar histories at most.
const CACHE_ENTRIES: usize = 48;
/// The horizons, in the producer's order.
const HORIZONS: [&str; 3] = ["INTRADAY", "SWING", "LONG_TERM"];

// ── the summary queue ───────────────────────────────────────────────────────

/// The explanation queue and store (below `--repo-root`).
pub const DB_FILE: &str = "data/state/outlook_summaries.sqlite";
/// `meta.schema` of [`DB_FILE`].
pub const SCHEMA: &str = "outlook_summaries.v1";
/// The schema — the job `outlook_summaries.py` holds the same text
/// (`tests/unit/test_outlook_summaries.py` compares the two).
pub const DDL: &str = "\
CREATE TABLE IF NOT EXISTS meta (
  key TEXT PRIMARY KEY,
  value TEXT NOT NULL
) STRICT;
CREATE TABLE IF NOT EXISTS requests (
  request_id TEXT PRIMARY KEY,
  market TEXT NOT NULL CHECK (market IN ('KR', 'US')),
  symbol TEXT NOT NULL,
  facts_digest TEXT NOT NULL,
  facts_json TEXT NOT NULL,
  state TEXT NOT NULL CHECK (state IN ('QUEUED', 'RUNNING', 'DONE', 'FAILED', 'EXPIRED')),
  requested_at_us INTEGER NOT NULL,
  started_at_us INTEGER,
  completed_at_us INTEGER,
  detail TEXT
) STRICT;
CREATE UNIQUE INDEX IF NOT EXISTS requests_one_active ON requests (market, symbol) WHERE state IN ('QUEUED', 'RUNNING');
CREATE INDEX IF NOT EXISTS requests_waiting ON requests (requested_at_us) WHERE state = 'QUEUED';
CREATE TABLE IF NOT EXISTS summaries (
  market TEXT NOT NULL,
  symbol TEXT NOT NULL,
  facts_digest TEXT NOT NULL,
  prompt_revision TEXT NOT NULL,
  model TEXT NOT NULL,
  status TEXT NOT NULL CHECK (status IN ('PRODUCED', 'LLM_UNAVAILABLE')),
  status_reason TEXT,
  summary_json TEXT,
  generated_at_us INTEGER NOT NULL,
  elapsed_ms INTEGER,
  PRIMARY KEY (market, symbol, facts_digest, prompt_revision)
) STRICT;
CREATE TABLE IF NOT EXISTS worker (
  id INTEGER PRIMARY KEY CHECK (id = 1),
  checked_at_us INTEGER NOT NULL,
  pid INTEGER NOT NULL,
  current_request_id TEXT,
  current_started_at_us INTEGER
) STRICT;
INSERT OR IGNORE INTO meta (key, value) VALUES ('schema', 'outlook_summaries.v1');
";
/// Largest POST body.
const BODY_MAX: usize = 512;
/// POSTs per [`RATE_WINDOW`].
const RATE_MAX: usize = 20;
const RATE_WINDOW: Duration = Duration::from_secs(60);
/// Requests waiting at most.
const QUEUE_MAX: i64 = 30;
/// A request not finished within this many hours no longer holds its slot.
const WINDOW_HOURS: i64 = 6;
const HOUR_US: i64 = 3_600_000_000;
/// The job counts as silent past this since its last check.
const WORKER_SILENT_AFTER_S: i64 = 180;
const BUSY_TIMEOUT: Duration = Duration::from_secs(2);

// ── small helpers ───────────────────────────────────────────────────────────

fn fixed_text(value: stock_domain::numeric::Fixed) -> String {
    super::runtime::read::decimal(value.raw(), i64::from(value.scale()))
}

fn at(ns: i64) -> Value {
    rfc3339_micros(ns.div_euclid(1_000)).map_or(Value::Null, Value::String)
}

fn local_date(market: MarketId, ns: i64) -> NaiveDate {
    local_datetime(ns, market_tz(market)).date_naive()
}

/// `value` with `decimals` places and thousands separators (display).
pub fn num(value: f64, decimals: usize) -> String {
    if !value.is_finite() {
        return "—".to_string();
    }
    let text = format!("{:.*}", decimals, value.abs());
    let (int, frac) = text
        .split_once('.')
        .map_or((text.as_str(), None), |(i, f)| (i, Some(f)));
    let mut grouped = String::new();
    for (i, c) in int.chars().enumerate() {
        if i > 0 && (int.len() - i) % 3 == 0 {
            grouped.push(',');
        }
        grouped.push(c);
    }
    let sign = if value < 0.0 && text.bytes().any(|b| b.is_ascii_digit() && b != b'0') {
        "-"
    } else {
        ""
    };
    match frac {
        Some(frac) => format!("{sign}{grouped}.{frac}"),
        None => format!("{sign}{grouped}"),
    }
}

/// A decimal price string (the scenario's wire form) with separators.
/// Trailing zeros past two decimals are dropped (`584.7300` → `584.73`,
/// `639.0000` → `639.00`) — the same value, never rounded.
pub(super) fn px_text(text: &str) -> String {
    let text = match text.split_once('.') {
        Some((int, frac)) if frac.len() > 2 => {
            let kept = frac.trim_end_matches('0');
            let kept = if kept.len() < 2 { &frac[..2] } else { kept };
            format!("{int}.{kept}")
        }
        _ => text.to_string(),
    };
    let decimals = text.split_once('.').map_or(0, |(_, f)| f.len());
    text.parse::<f64>()
        .map_or_else(|_| text.clone(), |v| num(v, decimals))
}

/// A confluence-zone bound (a computed level, not a traded price) for
/// reading: at most two decimals. The exact value stays in `levels`.
pub(super) fn zone_px(text: &str) -> String {
    let decimals = text.split_once('.').map_or(0, |(_, f)| f.len()).min(2);
    text.parse::<f64>()
        .map_or_else(|_| text.to_string(), |v| num(v, decimals))
}

/// An exact price of the trend window (raw at its scale) as [`px_text`].
fn raw_px(t: &TrendFacts, raw: i128) -> String {
    let raw = i64::try_from(raw).unwrap_or(i64::MAX);
    px_text(&super::runtime::read::decimal(raw, i64::from(t.scale)))
}

fn str_of<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value.get(key).and_then(Value::as_str)
}

// ── caches ──────────────────────────────────────────────────────────────────

/// The deployment, read once per `(path, mtime, length)`.
type ShadowKey = (PathBuf, Option<SystemTime>, u64);
static SHADOW: Mutex<Option<(ShadowKey, Arc<ShadowConfig>, String)>> = Mutex::new(None);

pub(crate) fn shadow(
    config: &super::runtime::RuntimeConfig,
) -> Result<(Arc<ShadowConfig>, String), String> {
    let Some(path) = config.shadow_configs.first() else {
        return Err(
            "배포 설정(--shadow-config) 미지정 — 일봉 이력·거래일 달력을 읽을 곳이 없음".into(),
        );
    };
    let meta = std::fs::metadata(path).map_err(|error| format!("배포 설정 읽기 실패 — {error}"))?;
    let key = (path.clone(), meta.modified().ok(), meta.len());
    if let Some((held, config, sha)) = SHADOW
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_ref()
        && *held == key
    {
        return Ok((Arc::clone(config), sha.clone()));
    }
    let (loaded, _) = scenario::shadow_config(config)?;
    let sha = loaded.sha256().to_string();
    let loaded = Arc::new(loaded);
    *SHADOW.lock().unwrap_or_else(PoisonError::into_inner) =
        Some((key, Arc::clone(&loaded), sha.clone()));
    Ok((loaded, sha))
}

/// `(period, CURRENT)` of every `D1` month partition of `market`, oldest
/// first — the generation set a backfill reads; a new commit changes it.
pub(super) fn generations(lake_root: &Path, market: MarketId) -> Vec<(String, Option<u64>)> {
    let dir = lake_root
        .join(stock_stream::pipeline::BARS_DATASET)
        .join(format!("market={}", market.code()))
        .join("tf=D1");
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut months: Vec<String> = entries
        .filter_map(Result::ok)
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|name| name.starts_with("period="))
        .collect();
    months.sort_unstable();
    months
        .into_iter()
        .map(|month| {
            let generation = stock_lake::layout::read_current(&dir.join(&month))
                .ok()
                .flatten();
            (month, generation)
        })
        .collect()
}

/// One instrument's history (and its benchmark's), under the key it was read.
struct Held {
    key: String,
    history: Arc<History>,
    used: Instant,
}

static BARS: Mutex<Option<HashMap<(MarketId, String), Held>>> = Mutex::new(None);

/// The history of `instrument` (+ `benchmark`) as the runner's backfill
/// reads it — from the cache when the deployment, the active set, the date
/// and every `D1` generation of the market are the ones it was read under.
/// `(history, cache hit)`.
/// `instrument`'s completed weeks on the runner's price basis — the plan's `lanes.w1` — for a
/// caller outside the request path (the report bundle's desk pattern block, FIX-1025 H1's weekly
/// ATR). Empty when the lake cannot be read: the V2 factory then records the weekly ATR it lacks.
pub(crate) fn weeks_on_basis(
    shadow: &ShadowConfig,
    config: &super::runtime::RuntimeConfig,
    set: &ActiveSet,
    market: MarketId,
    instrument: &str,
    now_ns: i64,
) -> Vec<Bar> {
    let config_path = config
        .shadow_configs
        .first()
        .map(|p| p.display().to_string())
        .unwrap_or_default();
    let benchmark = shadow.benchmark(market).map(str::to_string);
    match bars(
        shadow,
        &config_path,
        set,
        market,
        instrument,
        benchmark.as_deref(),
        now_ns,
    ) {
        Ok((history, _)) => history.on_basis(instrument, market, now_ns).w1,
        Err(_) => Vec::new(),
    }
}

pub(super) fn bars(
    shadow: &ShadowConfig,
    config_path: &str,
    set: &ActiveSet,
    market: MarketId,
    instrument: &str,
    benchmark: Option<&str>,
    now_ns: i64,
) -> Result<(Arc<History>, bool), String> {
    let key = format!(
        "{}|{}|{}|{:?}|{:?}",
        shadow.sha256(),
        set.revision,
        local_date(market, now_ns),
        benchmark,
        generations(shadow.lake_root(), market)
    );
    let slot = (market, instrument.to_string());
    {
        let mut cache = BARS.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(held) = cache.get_or_insert_with(HashMap::new).get_mut(&slot)
            && held.key == key
        {
            held.used = Instant::now();
            return Ok((Arc::clone(&held.history), true));
        }
    }
    let mut instruments = BTreeSet::from([instrument.to_string()]);
    if let Some(benchmark) = benchmark {
        instruments.insert(benchmark.to_string());
    }
    let history = Arc::new(scenario::history_with(
        shadow,
        config_path.to_string(),
        set,
        market,
        instruments,
        now_ns,
    )?);
    let mut cache = BARS.lock().unwrap_or_else(PoisonError::into_inner);
    let cache = cache.get_or_insert_with(HashMap::new);
    if cache.len() >= CACHE_ENTRIES
        && !cache.contains_key(&slot)
        && let Some(oldest) = cache
            .iter()
            .min_by_key(|(_, held)| held.used)
            .map(|(slot, _)| slot.clone())
    {
        cache.remove(&oldest);
    }
    cache.insert(
        slot,
        Held {
            key,
            history: Arc::clone(&history),
            used: Instant::now(),
        },
    );
    Ok((history, false))
}

/// The `acc_inputs.v1` snapshots the runner's grade reads, refreshed on each
/// request (only files not read yet are opened).
static BOOK: Mutex<Option<AccInputBook>> = Mutex::new(None);

fn admissible(
    dir: Option<&Path>,
    market: MarketId,
    now_ns: i64,
) -> Result<Option<Arc<AccSnapshot>>, String> {
    let mut book = BOOK.lock().unwrap_or_else(PoisonError::into_inner);
    if book.as_ref().map(AccInputBook::dir) != Some(dir) {
        *book = Some(AccInputBook::new(dir.map(Path::to_path_buf)));
    }
    let book = book.as_mut().expect("set above");
    book.refresh(now_ns)?;
    Ok(book.admissible(market, now_ns).cloned())
}

// ── facts ───────────────────────────────────────────────────────────────────

/// One fact of the bundle.
#[derive(Clone, Debug)]
struct Fact {
    id: String,
    group: &'static str,
    text: String,
    as_of: Option<String>,
    source: &'static str,
}

impl Fact {
    fn json(&self) -> Value {
        json!({"id": self.id, "group": self.group, "text": self.text,
               "as_of": self.as_of, "source": self.source})
    }

    /// [`Fact::json`] as published, with why a fact has no time — the digest reads
    /// [`Fact::json`] alone, so the reason never changes it.
    fn published(&self) -> Value {
        let mut fact = self.json();
        let why = match (self.source, self.id.as_str()) {
            ("STRATEGY_CANON", _) => {
                blank::not_applicable("정본 전략 문서의 규칙 사실 — 기준 시각 없음")
            }
            ("HORIZON_SCORES", _) => blank::unjudgeable(
                "지평 점수가 없거나 그 분석 기준 시각(pit_cutoff)이 없음",
                "저장 지평 점수",
                "시각 없음",
            ),
            (_, "acc.market_gate") => blank::unjudgeable(
                "기준지수 완료 일봉이 없거나 배포가 기준지수를 정하지 않음 — 게이트 시각 없음",
                "기준지수 일봉",
                "시각 없음",
            ),
            _ => blank::unjudgeable(
                "lake 에 이 종목의 완료 일봉이 없어 이 사실의 기준 시각 없음",
                "lake 완료 일봉",
                "봉 없음",
            ),
        };
        blank::reason_nulls(&mut fact, |_| why.clone());
        fact
    }
}

#[derive(Default)]
struct Facts(Vec<Fact>);

impl Facts {
    fn push(
        &mut self,
        id: impl Into<String>,
        group: &'static str,
        text: impl Into<String>,
        as_of: Option<&str>,
        source: &'static str,
    ) {
        self.0.push(Fact {
            id: id.into(),
            group,
            text: text.into(),
            as_of: as_of.map(str::to_string),
            source,
        });
    }
}

/// sha256 of the facts and the rule versions (module doc).
fn digest(facts: &[Fact]) -> String {
    let body = json!({
        "revision": FACTS_REVISION,
        "rules": [PATTERN_RULE, ACC_RULE],
        "facts": facts.iter().map(Fact::json).collect::<Vec<_>>(),
    });
    hex::encode(Sha256::digest(body.to_string().as_bytes()))
}

// ── the chart blocks ────────────────────────────────────────────────────────

fn verdict_code(verdict: Verdict) -> &'static str {
    verdict.code()
}

/// Trend template (④ ⓐ) with the values it compared.
fn trend_block(d1: &[Bar], facts: &mut Facts, as_of: Option<&str>) -> (Value, Option<TrendFacts>) {
    match trend_facts(d1) {
        Err(why) => {
            facts.push(
                "pattern.trend",
                "pattern",
                format!("추세 템플릿 판정 안 됨 — {why}"),
                as_of,
                "RUNNER_KERNEL",
            );
            (
                json!({"evaluated": false, "verdict": "UNKNOWN", "items": [], "blank_reason": why}),
                None,
            )
        }
        Ok(t) => {
            let dp = usize::from(t.scale).min(2);
            let mut items = json!([
                {"key": "ALIGNED", "verdict": verdict_code(t.trend.aligned),
                 "rule": format!("SMA{MA_FAST} > SMA{MA_MID} > SMA{MA_SLOW}"),
                 "values": {"sma50": num(t.sma50(), dp), "sma150": num(t.sma150(), dp), "sma200": num(t.sma200(), dp)}},
                {"key": "RISING", "verdict": verdict_code(t.trend.rising),
                 "rule": format!("SMA{MA_SLOW} > {SLOW_TREND_WINDOW}거래일 전 SMA{MA_SLOW}"),
                 "values": {"sma200": num(t.sma200(), dp), "sma200_prev": num(t.sma200_prev(), dp)}},
                {"key": "NEAR_HIGH", "verdict": verdict_code(t.trend.near_high),
                 "rule": format!("종가가 {LOOKBACK}거래일 고가의 −{HIGH_WITHIN_PCT}% 이내"),
                 "values": {"close": raw_px(&t, t.close), "high_52w": raw_px(&t, t.high),
                            "from_high_pct": pct_below(t.close, t.high)}},
            ]);
            // `pct_below` of a non-positive high is not a number (serialised `null`).
            for item in items.as_array_mut().into_iter().flatten() {
                blank::reason_nulls(&mut item["values"], |key| match key {
                    "from_high_pct" => blank::unjudgeable(
                        "252거래일 고가가 0 이하 — 고가 대비 % 없음",
                        "lake 완료 일봉 고가",
                        "0 이하",
                    ),
                    _ => overview::unexplained("추세 템플릿 값", key),
                });
            }
            let all = t.trend.aligned.and(t.trend.rising).and(t.trend.near_high);
            facts.push(
                "pattern.trend.aligned",
                "pattern",
                format!(
                    "이동평균 정배열(SMA50 > SMA150 > SMA200) {} — SMA50 {} · SMA150 {} · SMA200 {}",
                    say_verdict(t.trend.aligned),
                    num(t.sma50(), dp),
                    num(t.sma150(), dp),
                    num(t.sma200(), dp)
                ),
                as_of,
                "RUNNER_KERNEL",
            );
            facts.push(
                "pattern.trend.rising",
                "pattern",
                format!(
                    "200일선 상승(22거래일 전 대비) {} — 지금 {} · 22거래일 전 {}",
                    say_verdict(t.trend.rising),
                    num(t.sma200(), dp),
                    num(t.sma200_prev(), dp)
                ),
                as_of,
                "RUNNER_KERNEL",
            );
            facts.push(
                "pattern.trend.near_high",
                "pattern",
                format!(
                    "52주 고가 −25% 이내 {} — 종가 {}, 252거래일 고가 {} 대비 {}% 아래",
                    say_verdict(t.trend.near_high),
                    raw_px(&t, t.close),
                    raw_px(&t, t.high),
                    num(pct_below(t.close, t.high), 1)
                ),
                as_of,
                "RUNNER_KERNEL",
            );
            (
                json!({"evaluated": true, "verdict": verdict_code(all), "items": items, "blank_reason": null}),
                Some(t),
            )
        }
    }
}

fn pct_below(close: i128, high: i128) -> f64 {
    if high <= 0 {
        return f64::NAN;
    }
    ((high - close) as f64 / high as f64 * 1_000.0).round() / 10.0
}

fn say_verdict(verdict: Verdict) -> &'static str {
    match verdict {
        Verdict::Met => "충족",
        Verdict::NotMet => "미충족",
        Verdict::Unknown => "판정 불가",
    }
}

/// 80-session box (④ ⓑ) and the rectangle's rails the scenario measured.
fn box_block(d1: &[Bar], s04: &Value, facts: &mut Facts, as_of: Option<&str>) -> Value {
    let dp = d1
        .last()
        .map_or(0, |bar| usize::from(bar.close().scale()).min(2));
    let (verdict, why) = base_box(d1);
    let rect = s04
        .get("detectors")
        .and_then(Value::as_array)
        .and_then(|list| {
            list.iter()
                .find(|d| str_of(d, "detector") == Some("RECTANGLE"))
        })
        .and_then(|d| d.get("facts"))
        .filter(|f| f.is_object())
        .cloned()
        .unwrap_or(Value::Null);
    let rails = if rect.is_null() {
        String::new()
    } else {
        let f = |key: &str| rect.get(key).and_then(Value::as_f64);
        match (f("box_top"), f("box_bottom"), f("box_width")) {
            (Some(top), Some(bottom), Some(width)) => format!(
                " — 상단 레일 {} · 하단 레일 {} · 폭 {}% · 길이 {}봉 · 상단 터치 {} · 하단 터치 {}",
                num(top, dp),
                num(bottom, dp),
                num(width * 100.0, 1),
                rect.get("box_length_bars")
                    .map_or("—".into(), Value::to_string),
                rect.get("top_touches").map_or("—".into(), Value::to_string),
                rect.get("bottom_touches")
                    .map_or("—".into(), Value::to_string),
            ),
            _ => String::new(),
        }
    };
    let text = match verdict {
        Verdict::Met => format!("최근 80거래일 박스(사각형 베이스) 성립{rails}"),
        _ => format!("최근 80거래일 박스 {} — {why}{rails}", say_verdict(verdict)),
    };
    facts.push("pattern.box", "pattern", text, as_of, "RUNNER_KERNEL");
    let mut boxed = json!({
        "verdict": verdict_code(verdict),
        "reason": (verdict != Verdict::Met).then_some(why),
        "rule": "최근 80거래일 스윙 고점·저점 레일 각 ≥ 2 · 폭 4~35% · 고저 교대(돌파 확인은 요구하지 않음)",
        "rectangle": rect,
    });
    blank::reason_nulls(&mut boxed, |key| match key {
        "reason" => blank::not_applicable("박스 성립 — 불성립 사유 없음"),
        "rectangle" => blank::unjudgeable(
            "S04 직사각형 검출기(RECTANGLE) 사실 없음 — 레일 값 없음",
            "S04 검출기 사실",
            "사실 없음",
        ),
        _ => overview::unexplained("박스 베이스", key),
    });
    boxed
}

/// 52-week range over the trend template's window.
fn week52_block(
    t: Option<&TrendFacts>,
    d1_len: usize,
    facts: &mut Facts,
    as_of: Option<&str>,
) -> Value {
    let Some(t) = t else {
        let why = format!("완료 일봉 {d1_len}개 — 52주 범위는 {LOOKBACK}개 필요");
        facts.push(
            "pattern.week52",
            "pattern",
            format!("52주 범위 없음 — {why}"),
            as_of,
            "LAKE_D1",
        );
        return json!({"high": null, "low": null, "close": null, "position_pct": null, "sessions": LOOKBACK, "blank_reason": why});
    };
    let position = if t.high > t.low {
        Some(((t.close - t.low) as f64 / (t.high - t.low) as f64 * 1_000.0).round() / 10.0)
    } else {
        None
    };
    facts.push(
        "pattern.week52",
        "pattern",
        format!(
            "52주(252거래일) 범위 {} ~ {} 중 종가 {} = {}% 지점",
            raw_px(t, t.low),
            raw_px(t, t.high),
            raw_px(t, t.close),
            position.map_or("—".into(), |p| num(p, 1))
        ),
        as_of,
        "LAKE_D1",
    );
    let mut week52 = json!({
        "high": raw_px(t, t.high),
        "low": raw_px(t, t.low),
        "close": raw_px(t, t.close),
        "position_pct": position,
        "sessions": LOOKBACK,
        "blank_reason": null,
    });
    blank::reason_nulls(&mut week52, |key| match key {
        "position_pct" => {
            blank::not_applicable("252거래일 고가와 저가가 같음 — 범위 0, 위치 % 없음")
        }
        _ => overview::unexplained("52주 범위", key),
    });
    week52
}

/// Breakout detection and the detectors' unmet conditions, from the S04 data.
fn breakout_facts(s04: &Value, facts: &mut Facts, as_of: Option<&str>) {
    let detector_word = |code: &str| match code {
        "MOMENTUM_52W" => "52주 신고가 돌파",
        "RECTANGLE" => "박스 돌파",
        _ => "돌파",
    };
    if let Some(d) = s04.get("detection").filter(|d| d.is_object()) {
        facts.push(
            "pattern.breakout",
            "pattern",
            format!(
                "최근 {}거래일 안 돌파 검출: {} — 돌파 레벨 {}, 검출일 {} (경과 {}거래일)",
                d.get("live_window_trading_days")
                    .map_or("5".into(), Value::to_string),
                detector_word(str_of(d, "detector").unwrap_or("")),
                str_of(d, "breakout_level").map_or("—".into(), px_text),
                str_of(d, "detected_date").unwrap_or("—"),
                d.get("age_trading_days")
                    .filter(|v| !v.is_null())
                    .map_or("—".into(), Value::to_string),
            ),
            as_of,
            "RUNNER_KERNEL",
        );
        return;
    }
    let mut parts = Vec::new();
    for det in s04
        .get("detectors")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let name = detector_word(str_of(det, "detector").unwrap_or(""));
        if det.get("evaluated") != Some(&Value::Bool(true)) {
            parts.push(format!(
                "{name}: 판정 안 됨({})",
                str_of(det, "blank_reason").unwrap_or("—")
            ));
            continue;
        }
        let reasons: Vec<&str> = det
            .get("reasons")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(reason_word)
            .collect();
        parts.push(format!(
            "{name}: 마지막 일봉 미발화{}",
            if reasons.is_empty() {
                String::new()
            } else {
                format!("({})", reasons.join(" · "))
            }
        ));
    }
    facts.push(
        "pattern.breakout",
        "pattern",
        format!("최근 5거래일 안 돌파 검출 없음 — {}", parts.join(" / ")),
        as_of,
        "RUNNER_KERNEL",
    );
}

/// A detector reason code in words — the desk glossary's `detectorReason` words, so a code reads the same everywhere.
pub(super) fn reason_word(code: &str) -> &str {
    match code {
        "below_52w_proximity" => "52주 고가의 99% 미만",
        "not_bullish_close" => "양봉 아님",
        "base_too_wide" => "직전 30일 변동 6% 이상(베이스 넓음)",
        "volume_insufficient" => "거래량이 20일 평균의 2배 미만",
        "too_few_top_touches" => "상단 터치 부족",
        "too_few_bottom_touches" => "하단 터치 부족",
        "box_too_narrow" => "박스 폭 너무 좁음",
        "box_too_wide" => "박스 폭 너무 넓음",
        "touches_not_alternating" => "상·하단 터치가 번갈지 않음",
        "close_below_trend" => "종가가 추세 이평 아래",
        "no_breakout" => "상단 확인선(+0.5%) 미돌파",
        other => other,
    }
}

/// The confluence zones nearest the price, from the S04 data.
fn level_facts(s04: &Value, facts: &mut Facts, as_of: Option<&str>) {
    let Some(levels) = s04.get("levels").filter(|l| l.is_object()) else {
        return;
    };
    let zone = |z: &Value| {
        format!(
            "{} ~ {}(겹친 근거 {}개)",
            str_of(z, "lo").map_or("—".into(), zone_px),
            str_of(z, "hi").map_or("—".into(), zone_px),
            z.get("sources")
                .and_then(Value::as_array)
                .map_or(0, Vec::len)
        )
    };
    for (key, word, id) in [
        ("zones_above", "위 저항 구간", "levels.above"),
        ("zones_below", "아래 지지 구간", "levels.below"),
    ] {
        let list: Vec<String> = levels
            .get(key)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .map(zone)
            .collect();
        let text = if list.is_empty() {
            format!("{word}: 가격 근처 겹침 구간 없음")
        } else {
            format!("{word}(가까운 순): {}", list.join(" · "))
        };
        facts.push(id, "levels", text, as_of, "RUNNER_KERNEL");
    }
}

// ── the scenario facts ──────────────────────────────────────────────────────

fn s04_facts(s04: &Value, facts: &mut Facts, as_of: Option<&str>) {
    let verdict = s04.get("verdict").cloned().unwrap_or(Value::Null);
    let reason = str_of(&verdict, "reason").unwrap_or("—");
    let text = match (
        str_of(s04, "status"),
        s04.get("scenario").filter(|s| s.is_object()),
    ) {
        (Some("SCENARIO"), Some(s)) => format!(
            "S04 스윙 돌파 시나리오 성립 — 진입 트리거 {} · 손절 {} · 1차 익절 {} · 2차 익절 {} · 목표 = 추적 청산 · 유효기간 {}까지 · 상태 {}",
            str_of(s, "entry").map_or("—".into(), px_text),
            str_of(s, "stop").map_or("—".into(), px_text),
            s.get("take_profit")
                .and_then(|t| t.get("tp1"))
                .and_then(Value::as_str)
                .map_or("—".into(), px_text),
            s.get("take_profit")
                .and_then(|t| t.get("tp2"))
                .and_then(Value::as_str)
                .map_or("—".into(), px_text),
            str_of(s, "expiry_at").map_or("—".into(), |t| t.get(..10).unwrap_or(t).to_string()),
            match str_of(s, "state") {
                Some("BELOW_TRIGGER") => "가격이 트리거 아래(돌파 대기)",
                Some("AT_OR_ABOVE_TRIGGER") => "가격이 트리거 이상",
                Some("EXPIRED") => "만료",
                _ => "—",
            }
        ),
        (Some("NOT_READY"), _) => format!("S04 스윙 돌파 시나리오 판정 불가 — {reason}"),
        _ => format!("S04 스윙 돌파 시나리오 불성립 — {reason}"),
    };
    facts.push("scenario.s04", "scenario", text, as_of, "S04_PACKAGE");
}

// ── ACCUMULATE ──────────────────────────────────────────────────────────────

struct AccReading {
    block: Value,
    grade: Option<&'static str>,
    code: &'static str,
    eligibility: Verdict,
}

/// Everything the ACCUMULATE block reads: the bar store the runner's
/// backfill filled, the calendar, the snapshot the runner would admit.
pub struct AccCore<'a> {
    pub store: &'a BarStore,
    pub calendar: &'a dyn MarketCalendar,
    pub market: MarketId,
    pub instrument: &'a str,
    /// The market's benchmark (its lane is in `store`).
    pub benchmark: Option<&'a str>,
    /// The deployment's `acc_inputs` directory.
    pub acc_dir: Option<&'a Path>,
    /// The admissible snapshot at `now_ns` (`Err` = the folder could not be read).
    pub snapshot: Result<Option<Arc<AccSnapshot>>, String>,
    /// `acc.package` (the active ACC member, or null).
    pub package: Value,
    pub now_ns: i64,
}

/// The `acc` block alone (goldens compare it with the runner's facts).
pub fn acc_value(core: AccCore<'_>) -> Value {
    acc_block(core, &mut Facts::default(), &mut Vec::new()).block
}

fn acc_block(core: AccCore<'_>, facts: &mut Facts, files: &mut Vec<SourceFile>) -> AccReading {
    let AccCore {
        store,
        calendar,
        market,
        instrument,
        benchmark,
        acc_dir: dir,
        snapshot,
        package,
        now_ns,
    } = core;
    let date = local_date(market, now_ns);
    let previous = derive_acc::walk(calendar, date, false);
    // ── market direction gate ──
    let gate = match benchmark {
        None => json!({"benchmark": null, "verdict": null,
            "blank_reason": format!("배포가 {} 기준지수를 정하지 않음 — 게이트 판정 없음(러너는 보류)", market.code())}),
        Some(bench) => {
            let lane = held_bars(store, bench, Timeframe::D1).unwrap_or_default();
            let as_of = lane
                .last()
                .map(|b| local_date(market, b.ts_ns()).to_string());
            match market_direction(lane) {
                Ok(Some(dir)) => json!({
                    "benchmark": bench, "verdict": if dir.pass { "PASS" } else { "FAIL" },
                    "close": fixed_text(dir.close), "sma50": fixed_text(dir.sma50), "sma200": fixed_text(dir.sma200),
                    "as_of": as_of, "blank_reason": null,
                    "rule": "기준지수 종가 > SMA50 ∧ SMA50 > SMA200(정수 비교)",
                }),
                Ok(None) => json!({"benchmark": bench, "verdict": null, "as_of": as_of,
                    "blank_reason": format!("기준지수 완료 일봉 {}개 — 200개 전에는 판정하지 않음(러너는 보류)", lane.len())}),
                Err(error) => json!({"benchmark": bench, "verdict": null, "as_of": as_of,
                    "blank_reason": format!("게이트 계산 거부 — {error}")}),
            }
        }
    };
    let gate_verdict = match str_of(&gate, "verdict") {
        Some("PASS") => Verdict::Met,
        Some("FAIL") => Verdict::NotMet,
        _ => Verdict::Unknown,
    };
    facts.push(
        "acc.market_gate",
        "acc",
        match str_of(&gate, "verdict") {
            Some(v) => format!(
                "시장 방향 게이트({}: 종가 > 50일선 ∧ 50일선 > 200일선) {} — 종가 {} · SMA50 {} · SMA200 {}",
                benchmark.unwrap_or("—"),
                if v == "PASS" { "통과" } else { "미통과" },
                str_of(&gate, "close").map_or("—".into(), px_text),
                str_of(&gate, "sma50").map_or("—".into(), |t| num(t.parse().unwrap_or(f64::NAN), 2)),
                str_of(&gate, "sma200").map_or("—".into(), |t| num(t.parse().unwrap_or(f64::NAN), 2)),
            ),
            None => format!("시장 방향 게이트 판정 없음 — {}", str_of(&gate, "blank_reason").unwrap_or("—")),
        },
        str_of(&gate, "as_of"),
        "RUNNER_KERNEL",
    );
    // ── ④ from the bars, as the runner reads it ──
    let chart = derive_acc::chart_of(store, instrument, now_ns).map(|(reading, _)| reading);
    let chart = match chart {
        Ok(reading) => reading,
        Err(error) => accumulate::Reading::new(Verdict::Unknown).note(
            Verdict::Unknown,
            "차트",
            format!("차트 판정 거부 — {error}"),
        ),
    };
    // ── the snapshot ──
    let (snapshot, snapshot_reason) = match (dir, snapshot) {
        (_, Ok(Some(snapshot))) => (Some(snapshot), None),
        (None, _) => (
            None,
            Some("배포가 꿀종목 입력(acc_inputs) 폴더를 정하지 않음".to_string()),
        ),
        (_, Err(error)) => (
            None,
            Some(format!("꿀종목 입력 폴더를 읽지 못함 — {error}")),
        ),
        (Some(dir), Ok(None)) => (
            None,
            Some(format!(
                "꿀종목 입력 자료 없음 — {} 입력 수집 작업이 아직 돌지 않음(폴더 {}) · ①~③ 판정 불가, 러너도 등급을 게시하지 않음",
                market.code(),
                dir.file_name().map_or_else(
                    || dir.display().to_string(),
                    |n| n.to_string_lossy().into_owned()
                )
            )),
        ),
    };
    files.push(SourceFile {
        name: "acc_inputs",
        path: dir.map_or_else(
            || "acc_inputs(미지정)".to_string(),
            |d| d.display().to_string(),
        ),
        mtime: snapshot
            .as_ref()
            .and_then(|s| rfc3339_micros(s.produced_at_ns / 1_000)),
        status: if snapshot.is_some() {
            SourceStatus::Ok
        } else {
            SourceStatus::Missing
        },
        blank_reason: snapshot_reason.clone(),
    });
    let conditions = |evaluation: Option<&GemEvaluation>| -> Vec<Value> {
        let row = |no: u8, key: &str, label: &str, reading: Option<&accumulate::Reading>| {
            json!({
                "no": no, "key": key, "label": label,
                "verdict": reading.map_or("UNKNOWN", |r| r.verdict.code()),
                "notes": reading.map_or_else(
                    || vec!["꿀종목 입력 스냅샷 없음 — 이 조건을 판정할 자료가 없음".to_string()],
                    |r| r.notes.clone()),
            })
        };
        vec![
            row(
                1,
                "QUALITY",
                "① 품질",
                evaluation.map(|e| &e.quality_condition),
            ),
            row(2, "NEGLECT", "② 소외", evaluation.map(|e| &e.neglect)),
            row(3, "CATALYST", "③ 촉매", evaluation.map(|e| &e.catalyst)),
            row(
                4,
                "CHART",
                "④ 차트",
                Some(evaluation.map_or(&chart, |e| &e.chart)),
            ),
        ]
    };
    let (gem, grade, thesis_value, thesis_verdict, gem_code) = match (&snapshot, previous) {
        (Some(snapshot), Some(previous_session)) => {
            let day = DecisionDay {
                date,
                previous_session,
            };
            let inputs = snapshot.inputs(instrument);
            let evaluation = accumulate::evaluate(&inputs, &chart, day);
            let thesis = accumulate::thesis::thesis(&inputs, &evaluation, day);
            let grade = evaluation.grade.map(|g| g.code());
            let code = match grade {
                Some("A") => "GRADE_A",
                Some("B") => "GRADE_B",
                Some(_) => "GRADE_C",
                None => "UNDECIDED",
            };
            let thesis_verdict = match thesis.invalidated {
                Some(false) => Verdict::Met,
                Some(true) => Verdict::NotMet,
                None => Verdict::Unknown,
            };
            (
                json!({
                    "snapshot": {"id": snapshot.id, "as_of_date": snapshot.as_of_date.to_string(),
                                 "produced_at": rfc3339_micros(snapshot.produced_at_ns / 1_000)},
                    "listed": snapshot.lists(instrument),
                    "decision_date": date.to_string(),
                    "conditions": conditions(Some(&evaluation)),
                    "met": evaluation.met, "unknown": evaluation.unknown,
                    "grade": grade, "at_least_three": evaluation.at_least_three,
                    "blank_reason": null,
                }),
                grade,
                json!({"invalidated": thesis.invalidated, "reason": thesis.reason, "notes": thesis.notes}),
                thesis_verdict,
                code,
            )
        }
        (Some(_), None) => {
            let why =
                "거래일 달력에 판정일의 이전 거래일이 없음 — 러너도 등급을 내지 않음".to_string();
            (
                json!({"snapshot": null, "listed": null, "decision_date": date.to_string(),
                       "conditions": conditions(None), "met": null, "unknown": null, "grade": null,
                       "at_least_three": null, "blank_reason": why}),
                None,
                json!({"invalidated": null, "reason": "UNDECIDED", "notes": [why]}),
                Verdict::Unknown,
                "NOT_READY",
            )
        }
        (None, _) => (
            json!({"snapshot": null, "listed": null, "decision_date": date.to_string(),
                   "conditions": conditions(None), "met": null, "unknown": null, "grade": null,
                   "at_least_three": null, "blank_reason": snapshot_reason}),
            None,
            json!({"invalidated": null, "reason": "UNDECIDED", "notes": [snapshot_reason.clone().unwrap_or_default()]}),
            Verdict::Unknown,
            "NOT_READY",
        ),
    };
    for c in gem
        .get("conditions")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let notes: Vec<&str> = c
            .get("notes")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .filter(|n| !n.is_empty())
            .collect();
        facts.push(
            format!(
                "gem.cond.{}",
                str_of(c, "key").unwrap_or("?").to_ascii_lowercase()
            ),
            "gem",
            format!(
                "꿀종목 조건 {} {}{}",
                str_of(c, "label").unwrap_or("?"),
                match str_of(c, "verdict") {
                    Some("MET") => "충족",
                    Some("NOT_MET") => "미충족",
                    _ => "판정 불가",
                },
                if notes.is_empty() {
                    String::new()
                } else {
                    format!(" — {}", notes.join(" · "))
                }
            ),
            str_of(&gem, "decision_date"),
            if str_of(c, "key") == Some("CHART") {
                "RUNNER_KERNEL"
            } else {
                "ACC_INPUTS"
            },
        );
    }
    facts.push(
        "gem.grade",
        "gem",
        match grade {
            Some(g) => format!("꿀종목 등급 {g} — 4조건 중 충족 {}개", gem.get("met").map_or("—".into(), Value::to_string)),
            None if gem_code == "UNDECIDED" => format!(
                "꿀종목 등급 미정 — 충족 {}개 · 판정 불가 {}개(판정 불가 조건이 등급을 바꿀 수 있어 게시하지 않음)",
                gem.get("met").map_or("—".into(), Value::to_string),
                gem.get("unknown").map_or("—".into(), Value::to_string)
            ),
            None if snapshot.is_none() => "꿀종목 등급 판정 불가 — 꿀종목 입력 스냅샷(재무·소외·촉매 자료)이 아직 없어 ①~③을 판정할 수 없음, 러너도 등급을 게시하지 않음".to_string(),
            None => format!("꿀종목 등급 판정 불가 — {}", str_of(&gem, "blank_reason").unwrap_or("—")),
        },
        str_of(&gem, "decision_date"),
        "ACC_INPUTS",
    );
    // ── eligibility (ACC_RULE): gate ∧ grade A ∧ thesis intact ──
    let grade_verdict = match (grade, gem_code) {
        (Some("A"), _) => Verdict::Met,
        (Some(_), _) => Verdict::NotMet,
        _ => Verdict::Unknown,
    };
    let eligibility = gate_verdict.and(grade_verdict).and(thesis_verdict);
    let parts = json!([
        {"part": "MARKET_GATE", "label": "시장 방향 게이트 통과", "verdict": gate_verdict.code()},
        {"part": "GRADE_A", "label": "꿀종목 등급 A", "verdict": grade_verdict.code()},
        {"part": "THESIS_INTACT", "label": "논지 무효 아님", "verdict": thesis_verdict.code()},
    ]);
    facts.push(
        "acc.eligibility",
        "acc",
        format!(
            "모아가기 신규 편입 자격 {} — 시장 방향 게이트 {} · 꿀종목 등급 A {} · 논지 유지 {} (스윙에서 모아가기로 넘기는 승격 경로는 판정 생산자가 없어 보지 않음)",
            say_verdict(eligibility),
            say_verdict(gate_verdict),
            say_verdict(grade_verdict),
            say_verdict(thesis_verdict)
        ),
        str_of(&gem, "decision_date"),
        "RULE",
    );
    let tranche = json!({
        "tranches": TRANCHES,
        "cadence": "ONE_PER_TRADING_WEEK",
        "grade_multiplier": {"A": GRADE_A_PPM as f64 / 1e6, "B": GRADE_B_PPM as f64 / 1e6},
        "multiplier_clamp": [MULT_MIN_PPM as f64 / 1e6, MULT_MAX_PPM as f64 / 1e6],
        "text": format!(
            "목표액 = 목표비중 × 자본(편입 때 고정) · 12회차 균등, 한 거래주에 한 회차 · 회차액 × clamp(등급 A 1.5 / B 1.0 × 레짐, 0.25~2.0) · 못 산 회차는 몰아 사지 않음 · 종목별 가격 손절 없음 · 청산 = 논지 무효·계획 익절·재평가 90일·보유 12개월 재심사 (STRATEGY §7-2)"
        ),
    });
    facts.push(
        "acc.tranche_rule",
        "acc",
        "모아가기 규칙: 12회차 균등 분할, 한 거래주에 한 회차, 등급 A 1.5배·B 1.0배, 종목별 가격 손절 없음, 논지 무효 시 청산 (STRATEGY §7-2)",
        None,
        "STRATEGY_CANON",
    );
    let mut block = json!({
        "package": package,
        "market_gate": gate,
        "hidden_gem": gem,
        "thesis": thesis_value,
        "eligibility": {"rule": ACC_RULE, "verdict": eligibility.code(), "parts": parts,
                        "note": "정본 편입 자격 = 꿀종목 A 또는 SWING 승격(§7-3) — 승격 판정 생산자가 없어 A 경로만 본다"},
        "tranche_rule": tranche,
        // What the runner does with a tranche today (`ACCUMULATE_UNMANAGED`).
        "runner_execution": {
            "status": "REFUSED",
            "code": ACCUMULATE_UNMANAGED,
            "no_trade_reason": ACCUMULATE_UNMANAGED_REASON,
            "text": "러너는 모아가기 트랜치를 주문하지 않음 — 관리 경로 없음(ACCUMULATE_UNMANAGED)",
        },
    });
    reason_acc(&mut block);
    AccReading {
        block,
        grade,
        code: gem_code,
        eligibility,
    }
}

/// Why a cell of the ACCUMULATE block is blank: the market gate and the hidden-gem reading say
/// why they could not judge (`blank_reason`: no benchmark, too few benchmark bars, no
/// `acc_inputs` snapshot, no previous session); a graded reading with unknown conditions is
/// `UNDECIDED` (`accumulate::evaluate` — an unknown condition could change the grade); the
/// thesis is undecided with its code; no ACC member in the active set has no package.
fn reason_acc(block: &mut Value) {
    for part in ["market_gate", "hidden_gem"] {
        let why = block[part]["blank_reason"].as_str().map(str::to_string);
        let unknown = block[part]["unknown"].as_i64();
        blank::reason_nulls(&mut block[part], |key| match (key, &why) {
            (_, Some(why)) => blank::unjudgeable(why.clone(), "꿀종목 판정 입력", "판정 불가"),
            ("grade", None) => blank::not_ready(
                format!(
                    "꿀종목 등급 미정(UNDECIDED) — 판정 불가 조건 {}개가 등급을 바꿀 수 있어 게시하지 않음",
                    unknown.map_or_else(|| "칸 없음".to_string(), |n| n.to_string())
                ),
                None,
                None,
                "",
            ),
            ("at_least_three", None) => blank::not_ready(
                "판정 불가 조건이 있어 4조건 중 3개 이상 충족 여부 미정",
                None,
                None,
                "",
            ),
            _ => overview::unexplained("꿀종목 판정", key),
        });
    }
    let code = block["thesis"]["reason"]
        .as_str()
        .unwrap_or("사유 칸 없음")
        .to_string();
    blank::reason_nulls(&mut block["thesis"], |key| match key {
        "invalidated" => blank::not_ready(format!("논지 무효 여부 미정({code})"), None, None, ""),
        _ => overview::unexplained("꿀종목 논지", key),
    });
    blank::reason_nulls(block, |key| match key {
        "package" => blank::not_applicable("활성 패키지 세트에 꿀종목(ACC_HIDDEN_GEM) 구성원 없음"),
        _ => overview::unexplained("모아가기 블록", key),
    });
}

// ── horizons ────────────────────────────────────────────────────────────────

/// The stored horizon scores as the overview page reads them — shown, never
/// compared (module doc).
fn horizon_block(
    root: &Path,
    names: &super::briefing::NameIndex,
    inst: &analysis::Instrument,
    now_ns: i64,
    facts: &mut Facts,
    files: &mut Vec<SourceFile>,
) -> Value {
    let read = overview::read(root, names, inst, overview::Section::Overview);
    let (data, read_files) = match read {
        Ok(found) => found,
        Err(_) => {
            let why = "종목분석을 지금 읽지 못함(잠시 뒤 다시)".to_string();
            facts.push(
                "horizon.missing",
                "horizon",
                format!("지평 점수 없음 — {why}"),
                None,
                "HORIZON_SCORES",
            );
            return json!({"scores": [], "note": HORIZONS_NOTE, "blank_reason": why});
        }
    };
    files.extend(read_files);
    let mut hs = data
        .get("body")
        .and_then(|b| b.get("horizon_scores"))
        .filter(|h| h.is_object())
        .cloned();
    // The overview read already falls back to the deep analysis' own scores
    // and marks them (`analysis_basis`).
    let mut basis = match hs.as_ref().and_then(|h| str_of(h, "analysis_basis")) {
        Some("DEEP_ANALYSIS") => "DEEP_ANALYSIS",
        _ => "ANALYSIS",
    };
    // The page layers the daily stage-1 prices over the deep analysis and
    // gates the stored scores on the layered id (`<deep>+universe:…`), which
    // the scores producer — computing from the deep analysis alone — never
    // writes. The scores are the deep analysis' own: read them on its id,
    // stated as such (`analysis_basis`), with their own as-of below.
    if hs.is_none()
        && let Some(deep) = data
            .get("analysis")
            .and_then(|a| a.get("stage1"))
            .and_then(|s| s.get("deep_analysis_id"))
            .and_then(Value::as_str)
    {
        let extras = super::refdata::instrument_extras(root, inst, Some(deep), true);
        if extras.horizon.is_object() {
            hs = Some(extras.horizon);
            basis = "DEEP_ANALYSIS";
        }
    }
    let hs = hs.as_ref();
    let gap = data
        .get("body")
        .and_then(|b| b.get("gaps"))
        .and_then(Value::as_array)
        .and_then(|gaps| {
            gaps.iter()
                .find(|g| str_of(g, "field") == Some("horizon_decision_scores"))
        })
        .and_then(|g| str_of(g, "reason"))
        .map(str::to_string)
        .or_else(|| str_of(&data, "blank_reason").map(str::to_string));
    let Some(hs) = hs else {
        let why = gap.unwrap_or_else(|| "지평 점수 없음".to_string());
        facts.push(
            "horizon.missing",
            "horizon",
            format!("단타·스윙·중장기 지평 점수 없음 — {why}"),
            None,
            "HORIZON_SCORES",
        );
        return json!({"scores": [], "note": HORIZONS_NOTE, "blank_reason": why});
    };
    let pit = str_of(hs, "pit_cutoff").map(str::to_string);
    let pit_ns = pit
        .as_deref()
        .and_then(|t| chrono::DateTime::parse_from_rfc3339(t).ok())
        .and_then(|t| t.timestamp_nanos_opt());
    let age_hours = pit_ns.map(|p| (now_ns - p) / 3_600_000_000_000);
    let stale = age_hours.map(|h| h > SCORES_STALE_AFTER_HOURS);
    let mut rows = Vec::new();
    for horizon in HORIZONS {
        let score = hs.get("scores").and_then(|s| s.get(horizon));
        let status = score.and_then(|s| str_of(s, "status")).unwrap_or("MISSING");
        let value = score
            .and_then(|s| s.get("score"))
            .and_then(Value::as_f64)
            .filter(|v| v.is_finite());
        let grade = score.and_then(|s| str_of(s, "grade"));
        let coverage = score
            .and_then(|s| s.get("coverage"))
            .and_then(Value::as_f64);
        let missing: Vec<String> = score
            .and_then(|s| s.get("missing_evidence"))
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect();
        let gates: Vec<String> = score
            .and_then(|s| s.get("eligibility_gates"))
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .chain(
                score
                    .and_then(|s| s.get("hard_gates"))
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten(),
            )
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect();
        let axes: Vec<Value> = score
            .and_then(|s| s.get("axes"))
            .and_then(Value::as_object)
            .map(|axes| {
                axes.iter()
                    .map(|(name, axis)| json!({"axis": name, "score": axis.get("score").and_then(Value::as_f64), "weight": axis.get("weight").and_then(Value::as_f64)}))
                    .collect()
            })
            .unwrap_or_default();
        let word = horizon_word(horizon);
        let axes_text: Vec<String> = axes
            .iter()
            .filter_map(|a| {
                Some(format!(
                    "{} {}",
                    axis_word(str_of(a, "axis")?),
                    a.get("score")
                        .and_then(Value::as_f64)
                        .map_or("—".into(), |s| num(s, 0))
                ))
            })
            .collect();
        facts.push(
            format!("horizon.{}", horizon.to_ascii_lowercase()),
            "horizon",
            match (status, value) {
                ("SCORED", Some(v)) => format!(
                    "{word} 지평 점수 {} (등급 {}, 근거 충족률 {}%) — 축: {}",
                    num(v, 1),
                    grade.unwrap_or("—"),
                    coverage.map_or("—".into(), |c| num(c * 100.0, 0)),
                    axes_text.join(" · ")
                ),
                // The missing-evidence and gate codes stay in `scores[]` (the
                // desk names them); the sentence carries counts only.
                _ => format!(
                    "{word} 지평 점수 없음({}) — 근거 충족률 {}%(필요 {}%){}",
                    status_word(status),
                    coverage.map_or("—".into(), |c| num(c * 100.0, 0)),
                    score
                        .and_then(|s| s.get("minimum_coverage"))
                        .and_then(Value::as_f64)
                        .map_or("—".into(), |c| num(c * 100.0, 0)),
                    if missing.is_empty() && gates.is_empty() {
                        String::new()
                    } else {
                        format!(
                            " · 빠진 근거 {}개 · 충족 안 된 조건 {}개",
                            missing.len(),
                            gates.len()
                        )
                    }
                ),
            },
            pit.as_deref(),
            "HORIZON_SCORES",
        );
        let mut row = json!({
            "horizon": horizon, "status": status, "score": value, "grade": grade, "coverage": coverage,
            "minimum_coverage": score.and_then(|s| s.get("minimum_coverage")).and_then(Value::as_f64),
            "missing_evidence": missing, "gates": gates, "axes": axes,
        });
        reason_horizon_row(&mut row);
        rows.push(row);
    }
    if basis == "DEEP_ANALYSIS" {
        facts.push(
            "horizon.basis",
            "horizon",
            "지평 점수는 심층 종목분석 기준으로 계산된 저장값 — 그 뒤 일봉 가격 변화는 반영되지 않았을 수 있음",
            pit.as_deref(),
            "HORIZON_SCORES",
        );
    }
    if stale == Some(true) {
        facts.push(
            "horizon.stale",
            "horizon",
            format!(
                "지평 점수의 분석 기준 시각이 {}시간 전 — {SCORES_STALE_AFTER_HOURS}시간 넘은 분석(오래됨)",
                age_hours.unwrap_or_default()
            ),
            pit.as_deref(),
            "HORIZON_SCORES",
        );
    }
    let mut block = json!({
        "scores": rows,
        "pit_cutoff": pit,
        "age_hours": age_hours,
        "stale": stale,
        "stale_after_hours": SCORES_STALE_AFTER_HOURS,
        "analysis_basis": basis,
        "authority": str_of(hs, "authority"),
        "aggregation_rule": str_of(hs, "aggregation_rule"),
        "formula_revision": str_of(hs, "formula_revision"),
        "note": HORIZONS_NOTE,
        "blank_reason": null,
    });
    blank::reason_nulls(&mut block, |key| match key {
        "pit_cutoff" | "age_hours" | "stale" => blank::unjudgeable(
            "저장 지평 점수에 분석 기준 시각(pit_cutoff)이 없거나 RFC 3339 가 아님 — 경과·오래됨 판정 없음",
            "저장 지평 점수 pit_cutoff",
            "시각 없음",
        ),
        _ => blank::unjudgeable("저장 지평 점수에 이 칸 없음", "저장 지평 점수", "칸 없음"),
    });
    block
}

/// Why a cell of one horizon row is blank (`horizon_scoring.py` `_finalize`): only a `SCORED`
/// horizon has a score and grade — a hard gate, an unmet eligibility gate or minimum coverage,
/// or a future analysis leaves them empty; a missing horizon has none of its cells; an axis
/// without a score misses its evidence (`missing_evidence`).
fn reason_horizon_row(row: &mut Value) {
    let status = row["status"].as_str().unwrap_or_default().to_string();
    let list = |key: &str| -> String {
        row[key]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>()
            .join("·")
    };
    let gates = list("gates");
    let missing = list("missing_evidence");
    let percent = |key: &str| {
        row[key]
            .as_f64()
            .map_or_else(|| "기록 없음".to_string(), |v| num(v * 100.0, 0))
    };
    let (coverage, minimum) = (percent("coverage"), percent("minimum_coverage"));
    let why = match status.as_str() {
        "MISSING" => blank::unjudgeable(
            "저장 점수 파일에 이 지평 없음",
            "저장 지평 점수",
            "지평 없음",
        ),
        "SCORED" => blank::unjudgeable("저장 점수 행에 이 칸 없음", "저장 지평 점수", "칸 없음"),
        "BLOCKED" => blank::not_applicable(format!(
            "지평 차단(하드 게이트 {gates}) — 차단된 지평은 점수·등급을 내지 않음"
        )),
        "FUTURE_DATA_BLOCKED" => blank::unjudgeable(
            "분석 기준 시각이 판단 시각 뒤(미래 자료 차단) — 점수·등급 없음",
            "분석 정본 pit_cutoff",
            "판단 시각 이후",
        ),
        "INSUFFICIENT_DATA" if !gates.is_empty() => blank::unjudgeable(
            format!("자격 조건 미충족({gates}) — 점수·등급 없음"),
            "지평 자격 조건",
            "미충족",
        ),
        _ => blank::unjudgeable(
            format!("근거 충족률 {coverage}% < 필요 {minimum}% — 점수·등급 없음"),
            "지평 점수 축 근거",
            "충족률 부족",
        ),
    };
    if let Some(axes) = row.get_mut("axes") {
        overview::reason_each(axes, |_, key| match key {
            "score" => blank::unjudgeable(
                format!(
                    "축 근거 없음 — 지평의 빠진 근거 {}",
                    if missing.is_empty() {
                        "표기 없음"
                    } else {
                        missing.as_str()
                    }
                ),
                "지평 점수 축 입력",
                "근거 없음",
            ),
            _ => overview::unexplained("지평 점수 축", key),
        });
    }
    blank::reason_nulls(row, |key| match key {
        "score" | "grade" | "coverage" | "minimum_coverage" => why.clone(),
        _ => overview::unexplained("지평 점수 행", key),
    });
}

fn horizon_word(code: &str) -> &'static str {
    match code {
        "INTRADAY" => "단타",
        "SWING" => "스윙",
        "LONG_TERM" => "중장기",
        _ => "—",
    }
}

fn status_word(code: &str) -> &'static str {
    match code {
        "INSUFFICIENT_DATA" => "근거 부족",
        "BLOCKED" => "차단 조건",
        "FUTURE_DATA_BLOCKED" => "미래 자료 차단",
        "MISSING" => "저장 점수 없음",
        _ => "점수 없음",
    }
}

fn axis_word(code: &str) -> &str {
    match code {
        "price_integrity" => "가격 신선도",
        "liquidity" => "유동성",
        "timing" => "타이밍",
        "event_and_filing_risk" => "공시·이벤트 위험",
        "trend_structure" => "추세 구조",
        "momentum_and_volatility" => "모멘텀·변동성",
        "participation_and_relative_strength" => "수급·상대강도",
        "fundamental_catalyst" => "실적 촉매",
        "filing_risk_resilience" => "공시 위험 내성",
        "financial_quality" => "재무 품질",
        "growth_durability" => "성장 지속성",
        "balance_sheet" => "재무 안정성",
        "valuation" => "밸류에이션",
        "capital_allocation" => "자본 배분",
        "business_and_filing_evidence" => "사업·공시 근거",
        other => other,
    }
}

// ── conclusions ─────────────────────────────────────────────────────────────

/// [`PATTERN_RULE`]: the primary pattern by precedence, every tag that holds.
fn pattern_conclusion(s04: &Value, trend: &Value, boxed: &Value) -> Value {
    let live = s04.get("detection").is_some_and(Value::is_object);
    let trend_met = str_of(trend, "verdict") == Some("MET");
    let box_met = str_of(boxed, "verdict") == Some("MET");
    let evaluated = trend.get("evaluated") == Some(&Value::Bool(true))
        || s04
            .get("detectors")
            .and_then(Value::as_array)
            .is_some_and(|d| {
                d.iter()
                    .any(|x| x.get("evaluated") == Some(&Value::Bool(true)))
            });
    let mut tags = Vec::new();
    if live {
        tags.push("BREAKOUT_LIVE");
    }
    if box_met {
        tags.push("BOX_BASE");
    }
    if trend_met {
        tags.push("TREND_TEMPLATE");
    }
    let code = match tags.first() {
        Some(first) => *first,
        None if evaluated => "NO_PATTERN",
        None => "NOT_READY",
    };
    json!({
        "rule": PATTERN_RULE,
        "code": code,
        "tags": tags,
        "detector": s04.get("detection").and_then(|d| str_of(d, "detector")),
        "precedence": ["BREAKOUT_LIVE", "BOX_BASE", "TREND_TEMPLATE", "NO_PATTERN"],
    })
}

/// The rule tables, as stated in every answer.
fn rules_value() -> Value {
    json!({
        "pattern": {
            "id": PATTERN_RULE,
            "rows": [
                {"code": "BREAKOUT_LIVE", "when": "최근 5거래일 안 돌파 검출(52주 신고가 또는 박스 돌파 — 러너 STRUCTURE.BREAKOUT 생존 창)"},
                {"code": "BOX_BASE", "when": "최근 80거래일 박스 성립(꿀종목 ④ⓑ 커널)"},
                {"code": "TREND_TEMPLATE", "when": "추세 템플릿 3항목 모두 충족(정배열 · 200일선 상승 · 52주 고가 −25% 이내)"},
                {"code": "NO_PATTERN", "when": "위 셋 모두 판정됐고 아무것도 성립하지 않음"},
                {"code": "NOT_READY", "when": "완료 일봉이 모자라 어느 것도 판정하지 못함"},
            ],
            "note": "여러 개가 성립하면 모두 tags 에 싣고, 대표 코드는 위 순서의 첫 것",
        },
        "acc": {
            "id": ACC_RULE,
            "rows": [
                {"part": "MARKET_GATE", "when": "기준지수 종가 > SMA50 ∧ SMA50 > SMA200"},
                {"part": "GRADE_A", "when": "꿀종목 등급 A(4조건 모두 충족)"},
                {"part": "THESIS_INTACT", "when": "논지 무효 아님(①·③ 충족 ∧ 90일 공시 목록 완전)"},
            ],
            "note": "세 부분의 3값 논리곱(하나라도 미충족 = 미충족, 그 밖 판정 불가 = 판정 불가) — STRATEGY §7-2 편입 자격",
        },
    })
}

// ── the model ───────────────────────────────────────────────────────────────

/// Everything [`outlook`] answers from, beside the request.
pub struct Inputs<'a> {
    pub config: &'a super::runtime::RuntimeConfig,
    pub root: &'a Path,
    pub names: &'a super::briefing::NameIndex,
}

/// The outlook's `NOT_READY` answer: the identity and rules in `out`, `code` and `reason`, every
/// block empty with that reason, the horizon scores and facts read so far.
fn not_ready_answer(
    mut out: Map<String, Value>,
    code: &str,
    reason: String,
    files: Vec<SourceFile>,
    facts: Facts,
    horizons: Value,
) -> (Value, Vec<SourceFile>) {
    let not_read = blank::not_ready(format!("{code} — {reason}"), None, None, "");
    out.insert("status".into(), json!("NOT_READY"));
    out.insert(
        "status_reason".into(),
        json!({"code": code, "reason": reason}),
    );
    out.insert("basis".into(), Value::Null);
    let mut conclusions = json!({
        "pattern": {"rule": PATTERN_RULE, "code": "NOT_READY", "tags": [], "detector": null},
        "scenario": {"s04": {"status": "NOT_READY", "code": code}, "acc": {"code": "NOT_READY"}},
        "hidden_gem": {"code": "NOT_READY", "grade": null},
    });
    for part in ["pattern", "hidden_gem"] {
        blank::reason_nulls(&mut conclusions[part], |_| not_read.clone());
    }
    out.insert("conclusions".into(), conclusions);
    out.insert("pattern".into(), Value::Null);
    out.insert("s04".into(), Value::Null);
    out.insert("acc".into(), Value::Null);
    // The bars or the package could not be read: no block over them (`status_reason`).
    for key in ["basis", "pattern", "s04", "acc"] {
        out.insert(format!("{key}_blank_reason"), not_read.clone());
    }
    out.insert("horizons".into(), horizons);
    out.insert("facts_digest".into(), json!(digest(&facts.0)));
    out.insert(
        "facts".into(),
        Value::Array(facts.0.iter().map(Fact::published).collect()),
    );
    (Value::Object(out), files)
}

/// The outlook of `inst` as the route serves it (FIX-1025 E12, `prepared`): computed now on the
/// runner's candidate when the runner holds one, else the outlook kept this session, else computed
/// on this request and kept for the session; `NOT_READY` with why only when it cannot be read (the
/// horizon scores still read — they need no bars).
pub fn prepared_outlook(
    inputs: &Inputs<'_>,
    inst: &analysis::Instrument,
    now_ns: i64,
) -> (Value, Vec<SourceFile>) {
    let market = if inst.market == "US" {
        MarketId::Us
    } else {
        MarketId::Kr
    };
    let now_us = now_ns / 1_000;
    let mut identity = scenario::identity(inputs.config, inputs.names, market, &inst.symbol);
    identity.insert("symbol".into(), json!(inst.symbol));
    let not_ready = |code: &str, reason: String| {
        let mut out = identity.clone();
        out.insert("rules".into(), rules_value());
        let mut facts = Facts::default();
        let mut files = Vec::new();
        let horizons = horizon_block(
            inputs.root,
            inputs.names,
            inst,
            now_ns,
            &mut facts,
            &mut files,
        );
        not_ready_answer(out, code, reason, files, facts, horizons).0
    };
    match super::prepared::serve(
        inputs.root,
        inst,
        super::prepared::Kind::Outlook,
        super::prepared::runner_holds(inputs.config, inputs.names, inst, now_us),
        now_us,
        || identity.clone(),
        || Ok(()),
        || Ok(outlook(inputs, inst, now_ns)),
    ) {
        Ok(answer) => answer,
        Err(_) => (
            not_ready("PREPARED_NOT_READY", "전망을 읽지 못함".to_owned()),
            Vec::new(),
        ),
    }
}

/// `ui.instrument_outlook.v1` `data` and its files for one instrument at
/// `now_ns` (without the summary block — `with_summary` adds it).
pub fn outlook(
    inputs: &Inputs<'_>,
    inst: &analysis::Instrument,
    now_ns: i64,
) -> (Value, Vec<SourceFile>) {
    let market = if inst.market == "US" {
        MarketId::Us
    } else {
        MarketId::Kr
    };
    let instrument = inst.symbol.as_str();
    // Each reader's share of a slow outlook (`blocking::Parts`).
    let mut parts = super::blocking::Parts::new(
        "outlook.outlook",
        format!("{}:{}", inst.market, inst.symbol),
    );
    let mut files = Vec::new();
    let mut facts = Facts::default();
    let identity = scenario::identity(inputs.config, inputs.names, market, instrument);
    parts.mark("identity");
    let mut out = Map::new();
    out.extend(identity.clone());
    out.insert("symbol".into(), json!(instrument));
    out.insert("rules".into(), rules_value());
    let not_ready = not_ready_answer;
    // Horizon scores need no bars: read them first so a NOT_READY answer still carries them.
    let horizons = horizon_block(
        inputs.root,
        inputs.names,
        inst,
        now_ns,
        &mut facts,
        &mut files,
    );
    parts.mark("horizon_block");
    let active = scenario::active_set(inputs.config, now_ns);
    parts.mark("active_set");
    let (set, dir) = match active {
        Ok(found) => found,
        Err(reason) => {
            files.push(scenario::file(
                "runtime_db",
                "runtime.sqlite",
                SourceStatus::Missing,
                Some(reason.clone()),
            ));
            return not_ready(out, "PACKAGE_UNAVAILABLE", reason, files, facts, horizons);
        }
    };
    files.push(scenario::file("runtime_db", &dir, SourceStatus::Ok, None));
    let deployment = shadow(inputs.config);
    parts.mark("shadow");
    let (shadow, _) = match deployment {
        Ok(found) => found,
        Err(reason) => {
            files.push(scenario::file(
                "shadow_config",
                "(미지정)",
                SourceStatus::Missing,
                Some(reason.clone()),
            ));
            return not_ready(out, "HISTORY_UNREADABLE", reason, files, facts, horizons);
        }
    };
    let config_path = inputs
        .config
        .shadow_configs
        .first()
        .map(|p| p.display().to_string())
        .unwrap_or_default();
    let benchmark = shadow.benchmark(market).map(str::to_string);
    let bars_read = bars(
        &shadow,
        &config_path,
        &set,
        market,
        instrument,
        benchmark.as_deref(),
        now_ns,
    );
    parts.mark("bars");
    if let Ok((_, hit)) = &bars_read {
        parts.note("bars_cache", json!(if *hit { "HIT" } else { "MISS" }));
    }
    let (history, hit) = match bars_read {
        Ok(found) => found,
        Err(reason) => {
            files.push(scenario::file(
                "lake_d1",
                &shadow.lake_root().display().to_string(),
                SourceStatus::Unreadable,
                Some(reason.clone()),
            ));
            return not_ready(out, "HISTORY_UNREADABLE", reason, files, facts, horizons);
        }
    };
    files.push(scenario::file(
        "shadow_config",
        &history.config,
        SourceStatus::Ok,
        None,
    ));
    files.push(scenario::file(
        "lake_d1",
        &shadow.lake_root().display().to_string(),
        SourceStatus::Ok,
        None,
    ));
    // The runner's price basis: the stored lane, or its DAT-13 view from the
    // last cut (`scenario::lanes_on_basis`) — the S04 answer and the pattern
    // blocks read the bars the runner's daily facts read.
    let lanes = history.on_basis(instrument, market, now_ns);
    files.extend(lanes.file(&history.lake_root));
    parts.mark("on_basis");
    let (d1, w1) = (&lanes.d1, &lanes.w1);
    let calendar = history.calendar.as_ref();
    // ── basis ──
    let last = d1.last();
    let last_date = last.map(|bar| local_date(market, bar.ts_ns()));
    let today = local_date(market, now_ns);
    let expected = derive_acc::walk(calendar, today, false);
    let fresh = match (last_date, expected) {
        (Some(last), Some(expected)) => Some(last >= expected),
        _ => None,
    };
    let as_of = last_date.map(|d| d.to_string());
    let as_of = as_of.as_deref();
    let stale_reason = match (fresh, last_date, expected) {
        (Some(false), Some(last), Some(expected)) => Some(format!(
            "마지막 완료 일봉 {last} — 직전 거래일 {expected} 봉이 아직 없음(일봉 적재 지연)"
        )),
        (None, None, _) => Some("lake 에 이 종목의 완료 일봉이 없음".to_string()),
        (None, _, None) => Some("거래일 달력에 직전 거래일이 없음 — 신선도 판정 없음".to_string()),
        _ => None,
    };
    let mut basis = json!({
        "bars": "LAKE_COMPLETED_D1",
        "d1_count": d1.len(),
        "w1_count": w1.len(),
        "last_trade_date": as_of,
        "last_close": last.map(|b| fixed_text(b.close())),
        "expected_session": expected.map(|d| d.to_string()),
        "fresh": fresh,
        "stale_reason": stale_reason,
        "benchmark": benchmark,
        "evaluated_at": at(now_ns),
        "decision_date": today.to_string(),
        "cache": if hit { "HIT" } else { "MISS" },
        "price_basis": lanes.basis.clone(),
    });
    blank::reason_nulls(&mut basis, |key| match key {
        "last_trade_date" | "last_close" => blank::unjudgeable(
            "lake 에 이 종목의 완료 일봉이 없음",
            "lake 완료 일봉",
            "봉 없음",
        ),
        "expected_session" => blank::unjudgeable(
            "거래일 달력에 판정일의 직전 거래일이 없음",
            "거래일 달력",
            "날짜 없음",
        ),
        "fresh" => blank::unjudgeable(
            stale_reason.clone().unwrap_or_else(|| {
                "마지막 완료 일봉·직전 거래일 중 하나가 없어 신선도 판정 없음".into()
            }),
            "lake 완료 일봉 · 거래일 달력",
            "신선도 판정 없음",
        ),
        "benchmark" => {
            blank::not_applicable(format!("배포가 {} 기준지수를 정하지 않음", market.code()))
        }
        _ => overview::unexplained("전망 기준", key),
    });
    out.insert("basis".into(), basis);
    match (last, last_date) {
        (Some(bar), Some(date)) => facts.push(
            "bars.last",
            "bars",
            format!(
                "마지막 완료 일봉 {date} 종가 {} (lake 완료 일봉 {}개{})",
                px_text(&fixed_text(bar.close())),
                d1.len(),
                if fresh == Some(false) {
                    " — 직전 거래일 봉 없음, 오래됨"
                } else {
                    ""
                }
            ),
            as_of,
            "LAKE_D1",
        ),
        _ => facts.push(
            "bars.last",
            "bars",
            "lake 에 이 종목의 완료 일봉이 없음",
            None,
            "LAKE_D1",
        ),
    }
    // ── S04 (the scenario route's own answer over these bars) ──
    // The outlook is a fact bundle over the bars (its explanation is keyed by
    // those facts): the runner's candidates are not read here, and a setup
    // package's scenario says so (`scenario.rs`, "Setup packages").
    parts.mark("basis");
    let mut s04 = scenario::answer_over(&identity, &set, market, d1, w1, calendar, now_ns, None);
    lanes.annotate(&mut s04);
    breakout_facts(&s04, &mut facts, as_of);
    parts.mark("s04");
    // ── pattern ──
    let (trend, trend_facts) = trend_block(d1, &mut facts, as_of);
    let boxed = box_block(d1, &s04, &mut facts, as_of);
    let week52 = week52_block(trend_facts.as_ref(), d1.len(), &mut facts, as_of);
    level_facts(&s04, &mut facts, as_of);
    s04_facts(&s04, &mut facts, as_of);
    let pattern = pattern_conclusion(&s04, &trend, &boxed);
    parts.mark("pattern");
    // ── ACCUMULATE ──
    let package = set
        .members
        .iter()
        .find(|(id, _)| id.as_str() == "ACC_HIDDEN_GEM")
        .map(|(id, member)| {
            json!({"strategy_id": id,
                   "runtime_state": stock_strategy::registry::store::runtime_state_code(member.runtime_state)})
        })
        .unwrap_or(Value::Null);
    let acc_dir = shadow.acc_inputs_dir();
    // Read here, before the core that carries it, to time it alone (nothing else in the core
    // reads a file).
    let snapshot = admissible(acc_dir, market, now_ns);
    parts.mark("admissible");
    let acc = acc_block(
        AccCore {
            store: &history.store,
            calendar,
            market,
            instrument,
            benchmark: benchmark.as_deref(),
            acc_dir,
            snapshot,
            package,
            now_ns,
        },
        &mut facts,
        &mut files,
    );
    parts.mark("acc_block");
    facts.push(
        "policy.intraday",
        "policy",
        "봇의 매매 전략은 스윙 돌파와 모아가기뿐 — 단타 전략은 정본에서 폐기됨(STRATEGY §3-2b), 단타 지평 점수는 연구용 참고",
        None,
        "STRATEGY_CANON",
    );
    let status = if str_of(&s04, "status") == Some("NOT_READY") || fresh != Some(true) {
        "PARTIAL"
    } else {
        "READY"
    };
    out.insert("status".into(), json!(status));
    out.insert(
        "status_reason".into(),
        match status {
            "READY" => Value::Null,
            _ => json!({
                "code": if fresh != Some(true) { "BARS_STALE" } else { "S04_NOT_READY" },
                "reason": stale_reason.clone().or_else(|| s04.get("verdict").and_then(|v| str_of(v, "reason")).map(str::to_string)),
            }),
        },
    );
    let mut conclusions = json!({
        "pattern": pattern,
        "scenario": {
            "s04": {"status": str_of(&s04, "status"), "code": s04.get("verdict").and_then(|v| str_of(v, "code")),
                    "state": s04.get("scenario").and_then(|s| str_of(s, "state"))},
            "acc": {"code": acc.eligibility.code(), "rule": ACC_RULE},
        },
        "hidden_gem": {
            "code": acc.code,
            "grade": acc.grade,
            "chart": acc.block.get("hidden_gem").and_then(|g| g.get("conditions")).and_then(Value::as_array)
                .and_then(|c| c.iter().find(|x| str_of(x, "key") == Some("CHART"))).and_then(|x| str_of(x, "verdict")),
            "met": acc.block.get("hidden_gem").and_then(|g| g.get("met")).cloned(),
        },
    });
    // The conclusions restate the blocks below: their own reasons.
    let gem_why = acc.block["hidden_gem"]["blank_reason"]
        .as_str()
        .map(str::to_string);
    blank::reason_nulls(&mut conclusions["pattern"], |key| match key {
        "detector" => blank::not_applicable(
            "최근 5거래일 안 돌파 검출 없음 — 검출기 없음(미발화 사유는 pattern.breakout.detectors)",
        ),
        _ => overview::unexplained("전망 패턴 결론", key),
    });
    blank::reason_nulls(&mut conclusions["scenario"]["s04"], |key| match key {
        "state" => blank::not_applicable(
            "S04 시나리오 불성립·판정 불가 — 시나리오 상태 없음(사유는 s04.verdict)",
        ),
        _ => blank::unjudgeable("S04 답에 이 칸 없음", "S04 시나리오 답", "칸 없음"),
    });
    blank::reason_nulls(&mut conclusions["hidden_gem"], |key| {
        match (key, acc.code, gem_why.as_deref()) {
            ("grade", "UNDECIDED", _) => blank::not_ready(
                "꿀종목 등급 미정 — 판정 불가 조건이 등급을 바꿀 수 있어 게시하지 않음",
                None,
                None,
                "",
            ),
            (_, _, Some(why)) => blank::unjudgeable(why, "꿀종목 입력 스냅샷", "판정 불가"),
            ("chart", _, None) => {
                blank::unjudgeable("④ 차트 조건 판정 없음", "러너 차트 판독", "판정 없음")
            }
            _ => overview::unexplained("꿀종목 결론", key),
        }
    });
    out.insert("conclusions".into(), conclusions);
    let mut breakout = json!({"detection": s04.get("detection").cloned(), "detectors": s04.get("detectors").cloned()});
    blank::reason_nulls(&mut breakout, |key| match key {
        "detection" => blank::not_applicable(
            "최근 5거래일 안 돌파 검출 없음 — 검출기별 미발화 사유는 detectors",
        ),
        _ => blank::unjudgeable("S04 답에 이 칸 없음", "S04 시나리오 답", "칸 없음"),
    });
    let mut pattern = json!({"trend_template": trend, "box": boxed, "week52": week52,
           "breakout": breakout, "levels": s04.get("levels").cloned()});
    blank::reason_nulls(&mut pattern, |_| {
        blank::unjudgeable("S04 답에 이 블록 없음", "S04 시나리오 답", "블록 없음")
    });
    out.insert("pattern".into(), pattern);
    out.insert("s04".into(), s04);
    out.insert("acc".into(), acc.block);
    out.insert("horizons".into(), horizons);
    out.insert("facts_digest".into(), json!(digest(&facts.0)));
    out.insert(
        "facts".into(),
        Value::Array(facts.0.iter().map(Fact::published).collect()),
    );
    parts.mark("assemble");
    (Value::Object(out), files)
}

// ── the summary block ───────────────────────────────────────────────────────

/// Opens [`DB_FILE`] below `root` (`create` = make it and its schema).
fn open(root: &Path, create: bool) -> Result<Option<Connection>, String> {
    let path = root.join(DB_FILE);
    if !create && !path.is_file() {
        return Ok(None);
    }
    let fail = |error: rusqlite::Error| format!("요약 대기열({DB_FILE})을 열지 못함 — {error}");
    let flags = if create {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)
                .map_err(|error| format!("요약 대기열 폴더를 만들지 못함 — {error}"))?;
        }
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_CREATE
    } else {
        OpenFlags::SQLITE_OPEN_READ_ONLY
    };
    let conn = Connection::open_with_flags(&path, flags | OpenFlags::SQLITE_OPEN_NO_MUTEX)
        .map_err(fail)?;
    conn.busy_timeout(BUSY_TIMEOUT).map_err(fail)?;
    if create {
        let mode: String = conn
            .query_row("PRAGMA journal_mode = WAL", [], |row| row.get(0))
            .map_err(fail)?;
        if !mode.eq_ignore_ascii_case("wal") {
            return Err(format!(
                "요약 대기열이 WAL 로 열리지 않음(journal_mode = {mode})"
            ));
        }
        conn.execute_batch(DDL).map_err(fail)?;
    }
    let schema: Option<String> = conn
        .query_row("SELECT value FROM meta WHERE key = 'schema'", [], |row| {
            row.get(0)
        })
        .optional()
        .map_err(fail)?;
    if schema.as_deref() != Some(SCHEMA) {
        return Err(format!(
            "요약 대기열의 형식이 {} — 이 표면은 {SCHEMA} 만 읽음",
            schema.as_deref().unwrap_or("없음")
        ));
    }
    Ok(Some(conn))
}

/// The explanation of `digest`, or where its request is.
pub fn summary_value(root: &Path, market: &str, symbol: &str, digest: &str, now_us: i64) -> Value {
    let mut summary = summary_cells(root, market, symbol, digest, now_us);
    reason_summary(&mut summary);
    summary
}

/// Why a cell of the summary block is blank: a summary not produced (queued, running, never
/// requested, failed, expired, no local LLM) has no text, model, time or caveats — its own
/// `blank_reason` says which; a produced one without caveats wrote none; a request not started
/// or finished has no instant yet; no request row means none was made for these facts.
fn reason_summary(summary: &mut Value) {
    let status = summary["status"].as_str().unwrap_or_default().to_string();
    let row_why = summary["blank_reason"]
        .as_str()
        .filter(|why| !why.is_empty())
        .map(str::to_string);
    if let Some(request) = summary.get_mut("request").filter(|r| r.is_object()) {
        let state = request["state"].as_str().unwrap_or_default().to_string();
        let open = matches!(state.as_str(), "QUEUED" | "RUNNING");
        blank::reason_nulls(request, |key| match key {
            "started_at" | "completed_at" if open => blank::not_ready(
                format!("요청 상태 {state} — 아직 그 단계 전"),
                None,
                None,
                "",
            ),
            "detail" => blank::not_applicable("요청 상세 메모 없음 — 실패·만료 때만 적음"),
            _ => blank::unjudgeable(
                format!("요약 요청 행(상태 {state})에 이 기록 없음"),
                "outlook_summaries.sqlite requests",
                "기록 없음",
            ),
        });
    }
    blank::reason_nulls(summary, |key| match (key, status.as_str(), &row_why) {
        ("caveats", "READY", _) => blank::not_applicable("요약 생산자가 단서(caveats)를 적지 않음"),
        ("request", _, _) => blank::not_applicable("이 사실 묶음의 요약 요청 기록 없음"),
        ("elapsed_ms", "READY", _) => blank::unjudgeable(
            "요약 소요 시간 기록 없음",
            "outlook_summaries.sqlite summaries",
            "기록 없음",
        ),
        (_, "QUEUED", _) => blank::not_ready(
            "요약 요청이 대기열에 있음 — 로컬 LLM 처리 전",
            None,
            None,
            "",
        ),
        (_, "RUNNING", _) => blank::not_ready("로컬 LLM 이 요약을 만드는 중", None, None, ""),
        (_, _, Some(why)) => {
            blank::unjudgeable(why.clone(), "outlook_summaries.sqlite", "요약 없음")
        }
        _ => blank::unjudgeable(
            format!("요약 상태 {status} — 요약 없음"),
            "outlook_summaries.sqlite",
            "요약 없음",
        ),
    });
}

/// [`summary_value`] before its reasons.
fn summary_cells(root: &Path, market: &str, symbol: &str, digest: &str, now_us: i64) -> Value {
    let none = |status: &str, reason: Option<String>| {
        json!({"status": status, "facts_digest": digest, "authority": "EXPLANATION_ONLY",
               "paragraphs": [], "caveats": null, "model": null, "prompt_revision": null,
               "generated_at": null, "elapsed_ms": null, "request": null, "worker": null,
               "blank_reason": reason})
    };
    let conn = match open(root, false) {
        Ok(Some(conn)) => conn,
        Ok(None) => {
            return none(
                "NONE",
                Some("요약 대기열 없음 — 아직 요청된 요약이 없음".into()),
            );
        }
        Err(error) => return none("UNAVAILABLE", Some(error)),
    };
    let summary = conn
        .query_row(
            "SELECT status, status_reason, summary_json, model, prompt_revision, generated_at_us, elapsed_ms
             FROM summaries WHERE market = ?1 AND symbol = ?2 AND facts_digest = ?3
             ORDER BY (status = 'PRODUCED') DESC, generated_at_us DESC LIMIT 1",
            params![market, symbol, digest],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, Option<String>>(1)?,
                    row.get::<_, Option<String>>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, String>(4)?,
                    row.get::<_, i64>(5)?,
                    row.get::<_, Option<i64>>(6)?,
                ))
            },
        )
        .optional();
    let request = conn
        .query_row(
            "SELECT request_id, state, requested_at_us, started_at_us, completed_at_us, detail
             FROM requests WHERE market = ?1 AND symbol = ?2 AND facts_digest = ?3
             ORDER BY requested_at_us DESC LIMIT 1",
            params![market, symbol, digest],
            |row| {
                Ok(json!({
                    "request_id": row.get::<_, String>(0)?,
                    "state": row.get::<_, String>(1)?,
                    "requested_at": rfc3339_micros(row.get::<_, i64>(2)?),
                    "started_at": row.get::<_, Option<i64>>(3)?.and_then(rfc3339_micros),
                    "completed_at": row.get::<_, Option<i64>>(4)?.and_then(rfc3339_micros),
                    "detail": row.get::<_, Option<String>>(5)?,
                }))
            },
        )
        .optional()
        .ok()
        .flatten();
    let worker = conn
        .query_row("SELECT checked_at_us, current_started_at_us FROM worker WHERE id = 1", [], |row| {
            Ok((row.get::<_, i64>(0)?, row.get::<_, Option<i64>>(1)?))
        })
        .optional()
        .ok()
        .flatten()
        .map(|(checked, current)| {
            let silent = now_us - checked > WORKER_SILENT_AFTER_S * 1_000_000 && current.is_none();
            json!({"checked_at": rfc3339_micros(checked), "silent": silent,
                   "blank_reason": silent.then_some("요약 작업이 3분 넘게 확인되지 않음 — 요청은 대기열에 남아 있음")})
        })
        .unwrap_or_else(|| json!({"checked_at": null, "silent": true, "blank_reason": "요약 작업이 아직 한 번도 확인되지 않음"}));
    match summary {
        Ok(Some((status, reason, body, model, prompt, generated, elapsed)))
            if status == "PRODUCED" =>
        {
            let body: Value = body
                .as_deref()
                .and_then(|b| serde_json::from_str(b).ok())
                .unwrap_or(Value::Null);
            json!({
                "status": "READY", "facts_digest": digest, "authority": "EXPLANATION_ONLY",
                "paragraphs": body.get("paragraphs").cloned().unwrap_or(json!([])),
                "caveats": body.get("caveats").cloned().unwrap_or(Value::Null),
                "model": model, "prompt_revision": prompt,
                "generated_at": rfc3339_micros(generated), "elapsed_ms": elapsed,
                "request": request, "worker": worker, "blank_reason": reason,
            })
        }
        Ok(Some((_, reason, _, model, prompt, generated, elapsed))) => {
            let state = request
                .as_ref()
                .and_then(|r| str_of(r, "state"))
                .unwrap_or("DONE");
            let status = if matches!(state, "QUEUED" | "RUNNING") {
                state
            } else {
                "LLM_UNAVAILABLE"
            };
            json!({
                "status": status, "facts_digest": digest, "authority": "EXPLANATION_ONLY",
                "paragraphs": [], "caveats": null, "model": model, "prompt_revision": prompt,
                "generated_at": rfc3339_micros(generated), "elapsed_ms": elapsed,
                "request": request, "worker": worker,
                "blank_reason": reason.or_else(|| Some("로컬 LLM 이 요약을 만들지 못함".into())),
            })
        }
        _ => {
            let state = request
                .as_ref()
                .and_then(|r| str_of(r, "state"))
                .map(str::to_string);
            let (status, reason) = match state.as_deref() {
                Some("QUEUED") => ("QUEUED", None),
                Some("RUNNING") => ("RUNNING", None),
                Some("FAILED") => (
                    "FAILED",
                    request
                        .as_ref()
                        .and_then(|r| str_of(r, "detail"))
                        .map(str::to_string),
                ),
                Some("EXPIRED") => (
                    "NONE",
                    Some(format!(
                        "요청이 {WINDOW_HOURS}시간 안에 처리되지 않아 만료됨"
                    )),
                ),
                _ => (
                    "NONE",
                    Some("이 사실 묶음의 요약이 아직 요청되지 않음".to_string()),
                ),
            };
            let mut value = none(status, reason);
            value["request"] = request.unwrap_or(Value::Null);
            value["worker"] = worker;
            value
        }
    }
}

/// `data` with its `summary` block (read now, never cached).
fn with_summary(root: &Path, mut data: Value, now_us: i64) -> Value {
    let digest = str_of(&data, "facts_digest")
        .unwrap_or_default()
        .to_string();
    let market = str_of(&data, "market").unwrap_or_default().to_string();
    let symbol = str_of(&data, "symbol").unwrap_or_default().to_string();
    data["summary"] = summary_value(root, &market, &symbol, &digest, now_us);
    data
}

// ── writing a request ──────────────────────────────────────────────────────

static POSTS: Mutex<VecDeque<Instant>> = Mutex::new(VecDeque::new());

fn rate() -> Result<(), PostRefused> {
    let mut posts = POSTS.lock().unwrap_or_else(PoisonError::into_inner);
    let now = Instant::now();
    while posts
        .front()
        .is_some_and(|at| now.duration_since(*at) >= RATE_WINDOW)
    {
        posts.pop_front();
    }
    if posts.len() >= RATE_MAX {
        return Err(PostRefused(
            StatusCode::TOO_MANY_REQUESTS,
            "RATE_LIMITED",
            format!(
                "요약 요청은 {}초에 {RATE_MAX}번까지 — 잠시 뒤 다시",
                RATE_WINDOW.as_secs()
            ),
        ));
    }
    posts.push_back(now);
    Ok(())
}

/// Queues an explanation of `data`'s facts, unless one exists or is on its
/// way: `EXISTS` · `MERGED` · `CREATED`.
pub(super) fn submit(root: &Path, data: &Value, now_us: i64) -> Result<&'static str, PostRefused> {
    let unavailable = |message: String| {
        PostRefused(
            StatusCode::SERVICE_UNAVAILABLE,
            "QUEUE_UNAVAILABLE",
            message,
        )
    };
    let sql = |error: rusqlite::Error| unavailable(format!("요약 대기열에 쓰지 못함 — {error}"));
    let market = str_of(data, "market").unwrap_or_default();
    let symbol = str_of(data, "symbol").unwrap_or_default();
    let digest = str_of(data, "facts_digest").unwrap_or_default();
    let facts = data
        .get("facts")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if facts.is_empty() || digest.is_empty() {
        return Err(PostRefused(
            StatusCode::UNPROCESSABLE_ENTITY,
            "NO_FACTS",
            "요약할 사실이 없음".to_string(),
        ));
    }
    let mut conn = open(root, true)
        .map_err(unavailable)?
        .ok_or_else(|| unavailable("요약 대기열을 만들지 못함".into()))?;
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(sql)?;
    let produced: Option<i64> = tx
        .query_row(
            "SELECT 1 FROM summaries WHERE market = ?1 AND symbol = ?2 AND facts_digest = ?3 AND status = 'PRODUCED' LIMIT 1",
            params![market, symbol, digest],
            |row| row.get(0),
        )
        .optional()
        .map_err(sql)?;
    if produced.is_some() {
        tx.commit().map_err(sql)?;
        return Ok("EXISTS");
    }
    let since = now_us - WINDOW_HOURS * HOUR_US;
    tx.execute(
        "UPDATE requests SET state = 'EXPIRED', completed_at_us = ?1, detail = '처리 시간 초과'
         WHERE market = ?2 AND symbol = ?3 AND state IN ('QUEUED', 'RUNNING') AND requested_at_us < ?4",
        params![now_us, market, symbol, since],
    )
    .map_err(sql)?;
    let active: Option<(String, String, String)> = tx
        .query_row(
            "SELECT request_id, facts_digest, state FROM requests WHERE market = ?1 AND symbol = ?2 AND state IN ('QUEUED', 'RUNNING')",
            params![market, symbol],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()
        .map_err(sql)?;
    if let Some((id, held, state)) = active {
        if held == digest {
            tx.commit().map_err(sql)?;
            return Ok("MERGED");
        }
        if state == "RUNNING" {
            // The job is explaining an older bundle; this one waits for it.
            tx.commit().map_err(sql)?;
            return Ok("MERGED");
        }
        tx.execute(
            "UPDATE requests SET state = 'EXPIRED', completed_at_us = ?1, detail = '사실 묶음이 바뀌어 새 요청으로 대체'
             WHERE request_id = ?2",
            params![now_us, id],
        )
        .map_err(sql)?;
    }
    let waiting: i64 = tx
        .query_row(
            "SELECT COUNT(*) FROM requests WHERE state = 'QUEUED'",
            [],
            |row| row.get(0),
        )
        .map_err(sql)?;
    if waiting >= QUEUE_MAX {
        tx.commit().map_err(sql)?;
        return Err(PostRefused(
            StatusCode::TOO_MANY_REQUESTS,
            "QUEUE_FULL",
            format!("기다리는 요약 요청이 {QUEUE_MAX}건 — 앞의 요청이 끝난 뒤 다시"),
        ));
    }
    let packet = json!({
        "schema": INSTRUMENT_OUTLOOK,
        "facts_revision": FACTS_REVISION,
        "market": market, "symbol": symbol, "name": data.get("name"),
        "decision_date": data.get("basis").and_then(|b| b.get("decision_date")),
        "last_trade_date": data.get("basis").and_then(|b| b.get("last_trade_date")),
        "conclusions": data.get("conclusions"),
        "facts": facts,
    });
    let id = format!(
        "desk-outlook-{}-{}-{now_us}",
        market.to_ascii_lowercase(),
        symbol.replace(|c: char| !c.is_ascii_alphanumeric(), "_")
    );
    tx.execute(
        "INSERT INTO requests (request_id, market, symbol, facts_digest, facts_json, state, requested_at_us)
         VALUES (?1, ?2, ?3, ?4, ?5, 'QUEUED', ?6)",
        params![id, market, symbol, digest, packet.to_string(), now_us],
    )
    .map_err(sql)?;
    tx.commit().map_err(sql)?;
    Ok("CREATED")
}

// ── routes ───────────────────────────────────────────────────────────────────

/// The two routes, merged into the server's router.
pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/v1/instrument/outlook", get(outlook_route))
        .route("/api/v1/instrument/outlook/summary", post(summary_route))
}

fn compute(
    store: &Store,
    token: Option<&str>,
    inst: &analysis::Instrument,
    now_us: i64,
    parts: &mut super::blocking::Parts,
) -> (Value, Vec<SourceFile>) {
    let root = store.instrument().root().to_path_buf();
    let names = store.names();
    let inputs = Inputs {
        config: store.runtime_config(),
        root: &root,
        names: &names,
    };
    let (data, mut files) = prepared_outlook(&inputs, inst, now_us.saturating_mul(1_000));
    parts.mark("outlook");
    let mut data = with_summary(&root, data, now_us);
    parts.mark("with_summary");
    data["csrf_token"] = token.map_or(Value::Null, |t| json!(t));
    files.push(SourceFile {
        name: "outlook_summaries",
        path: DB_FILE.to_string(),
        mtime: None,
        status: if root.join(DB_FILE).is_file() {
            SourceStatus::Ok
        } else {
            SourceStatus::Missing
        },
        blank_reason: (!root.join(DB_FILE).is_file())
            .then(|| "요약 대기열 없음 — 아직 요청된 요약이 없음".to_string()),
    });
    (data, files)
}

async fn answer(
    state: AppState,
    inst: analysis::Instrument,
    headers: HeaderMap,
    post: bool,
) -> Response {
    let store = Arc::clone(&state.store);
    let token = state.commands.token().to_string();
    // A POST asks for a new outlook row: a write; a GET only reads — one of the instrument
    // page's heavy reads, apart from the light routes (`blocking::heavy`).
    let pool = if post {
        super::blocking::writes()
    } else {
        super::blocking::heavy()
    };
    let task = pool
        .run(INSTRUMENT_OUTLOOK, move || {
            // The outlook against its summary block and envelope (`blocking::Parts`; the
            // outlook's own steps are its own line, `outlook.outlook`).
            let mut parts = super::blocking::Parts::new(
                INSTRUMENT_OUTLOOK,
                format!("{}:{}", inst.market, inst.symbol),
            );
            let now = now_us();
            let (data, files) = compute(&store, Some(&token), &inst, now, &mut parts);
            let outcome = if post {
                let submitted = match submit(store.instrument().root(), &data, now) {
                    Ok(outcome) => Some(Ok(outcome)),
                    Err(refused) => Some(Err(refused)),
                };
                parts.mark("submit");
                submitted
            } else {
                None
            };
            let (data, files) = match outcome {
                Some(Ok(_)) => {
                    // The block again, now the row exists.
                    let root = store.instrument().root().to_path_buf();
                    let mut data = data;
                    data["summary"] = summary_value(
                        &root,
                        inst.market,
                        &inst.symbol,
                        str_of(&data, "facts_digest").unwrap_or_default(),
                        now,
                    );
                    (data, files)
                }
                _ => (data, files),
            };
            parts.mark("summary_again");
            let mut data = data;
            data["answer"] = match &outcome {
                Some(Ok(code)) => json!(code),
                _ => Value::Null,
            };
            let published = Published::build_kind(
                COMPOSITE_KIND,
                INSTRUMENT_OUTLOOK,
                &data,
                &files,
                now,
                String::new(),
                Effort::Dynamic,
            );
            parts.mark("publish");
            (published, outcome)
        })
        .await;
    match task {
        Ok((_, Some(Err(refused)))) => refused.response(),
        Ok((published, outcome)) => {
            let mut response = respond(&published, &headers);
            response
                .headers_mut()
                .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
            if matches!(outcome, Some(Ok("CREATED"))) && response.status() == StatusCode::OK {
                *response.status_mut() = StatusCode::ACCEPTED;
            }
            response
        }
        Err(denied) => denied.response(),
    }
}

type QueryPairs = Result<Query<Vec<(String, String)>>, QueryRejection>;

async fn outlook_route(
    State(state): State<AppState>,
    query: QueryPairs,
    headers: HeaderMap,
) -> Response {
    let Ok(Query(pairs)) = query else {
        return json_error(
            StatusCode::BAD_REQUEST,
            "INVALID_QUERY",
            "query string is not form-encoded",
        );
    };
    match analysis::instrument(
        analysis::last(&pairs, "market"),
        analysis::last(&pairs, "symbol"),
    ) {
        Ok(inst) => answer(state, inst, headers, false).await,
        Err(super::runtime::Refused::Invalid(code, message)) => {
            json_error(StatusCode::UNPROCESSABLE_ENTITY, code, &message)
        }
        Err(_) => json_error(
            StatusCode::UNPROCESSABLE_ENTITY,
            "INVALID_SYMBOL",
            "market·symbol 이 맞지 않음",
        ),
    }
}

/// A POST body.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Body {
    market: String,
    symbol: String,
}

async fn summary_route(State(state): State<AppState>, request: Request) -> Response {
    let (parts, body) = request.into_parts();
    let headers = parts.headers;
    if let Err(refused) = check_headers(&state.commands, &headers) {
        return refused.response();
    }
    if let Err(refused) = rate() {
        let mut response = refused.response();
        response
            .headers_mut()
            .insert(header::RETRY_AFTER, HeaderValue::from_static("60"));
        return response;
    }
    let Ok(bytes) = axum::body::to_bytes(body, BODY_MAX).await else {
        return PostRefused(
            StatusCode::PAYLOAD_TOO_LARGE,
            "BODY_TOO_LARGE",
            format!("본문은 {BODY_MAX}바이트까지"),
        )
        .response();
    };
    let body: Body = match serde_json::from_slice(&bytes) {
        Ok(body) => body,
        Err(error) => {
            return json_error(
                StatusCode::UNPROCESSABLE_ENTITY,
                "INVALID_BODY",
                &format!("본문은 {{market, symbol}} 만 — {error}"),
            );
        }
    };
    match analysis::instrument(Some(&body.market), Some(&body.symbol)) {
        Ok(inst) => answer(state, inst, headers, true).await,
        Err(super::runtime::Refused::Invalid(code, message)) => {
            json_error(StatusCode::UNPROCESSABLE_ENTITY, code, &message)
        }
        Err(_) => json_error(
            StatusCode::UNPROCESSABLE_ENTITY,
            "INVALID_SYMBOL",
            "market·symbol 이 맞지 않음",
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A scratch repository root below the OS temp directory (never `data/`).
    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "outlook-test-{name}-{}-{}",
            std::process::id(),
            now_us()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn detectors(evaluated: bool) -> Value {
        json!([
            {"detector": "MOMENTUM_52W", "evaluated": evaluated, "fired": false, "reasons": []},
            {"detector": "RECTANGLE", "evaluated": evaluated, "fired": false, "reasons": []},
        ])
    }

    /// `PATTERN_RULE`: every pattern that holds is a tag, the first by
    /// precedence is the code; nothing held after an evaluation is
    /// `NO_PATTERN`, nothing evaluated is `NOT_READY`.
    #[test]
    fn the_pattern_rule_orders_breakout_box_trend() {
        let live = json!({"detection": {"detector": "RECTANGLE"}, "detectors": detectors(true)});
        let met = json!({"verdict": "MET", "evaluated": true});
        let not_met = json!({"verdict": "NOT_MET", "evaluated": true});
        let c = pattern_conclusion(&live, &met, &met);
        assert_eq!(c["code"], "BREAKOUT_LIVE");
        assert_eq!(
            c["tags"],
            json!(["BREAKOUT_LIVE", "BOX_BASE", "TREND_TEMPLATE"])
        );
        assert_eq!(c["detector"], "RECTANGLE");
        let quiet = json!({"detection": null, "detectors": detectors(true)});
        let c = pattern_conclusion(&quiet, &met, &not_met);
        assert_eq!(c["code"], "TREND_TEMPLATE");
        let c = pattern_conclusion(&quiet, &not_met, &met);
        assert_eq!(c["code"], "BOX_BASE");
        let c = pattern_conclusion(&quiet, &not_met, &not_met);
        assert_eq!(c["code"], "NO_PATTERN");
        let short = json!({"detection": null, "detectors": detectors(false)});
        let unknown = json!({"verdict": "UNKNOWN", "evaluated": false});
        let c = pattern_conclusion(&short, &unknown, &json!({"verdict": "UNKNOWN"}));
        assert_eq!(c["code"], "NOT_READY");
        assert_eq!(c["tags"], json!([]));
    }

    #[test]
    fn numbers_are_grouped_and_never_signed_zero() {
        assert_eq!(num(1_234_567.891, 2), "1,234,567.89");
        assert_eq!(num(286_500.0, 0), "286,500");
        assert_eq!(num(-1_234.5, 1), "-1,234.5");
        assert_eq!(num(-0.04, 1), "0.0");
        assert_eq!(num(f64::NAN, 1), "—");
        assert_eq!(px_text("6889.74"), "6,889.74");
        assert_eq!(px_text("584.7300"), "584.73");
        assert_eq!(px_text("639.0000"), "639.00");
        assert_eq!(px_text("12.3456"), "12.3456");
        assert_eq!(px_text("286500"), "286,500");
        assert_eq!(zone_px("713.5288"), "713.53");
    }

    fn outlook_data(digest: &str) -> Value {
        json!({
            "market": "KR", "symbol": "005930", "name": "삼성전자",
            "facts_digest": digest,
            "basis": {"decision_date": "2026-09-28", "last_trade_date": "2026-09-23"},
            "conclusions": {"pattern": {"code": "TREND_TEMPLATE"}},
            "facts": [{"id": "bars.last", "group": "bars", "text": "마지막 완료 일봉", "as_of": "2026-09-23", "source": "LAKE_D1"}],
        })
    }

    /// The queue: a new digest is `CREATED` (and listed as `QUEUED`), the
    /// same digest again `MERGED`, a changed digest replaces the waiting row,
    /// a produced explanation answers `EXISTS` and is read back `READY`.
    #[test]
    fn a_summary_request_is_made_once_per_fact_bundle() {
        let root = scratch("queue");
        let now = 1_790_000_000_000_000;
        assert_eq!(
            summary_value(&root, "KR", "005930", "d1", now)["status"],
            "NONE"
        );
        assert!(
            !root.join(DB_FILE).exists(),
            "a read never creates the queue"
        );
        assert_eq!(
            submit(&root, &outlook_data("d1"), now)
                .map_err(|r| r.2)
                .unwrap(),
            "CREATED"
        );
        assert_eq!(
            summary_value(&root, "KR", "005930", "d1", now)["status"],
            "QUEUED"
        );
        assert_eq!(
            submit(&root, &outlook_data("d1"), now + 1)
                .map_err(|r| r.2)
                .unwrap(),
            "MERGED"
        );
        // The facts changed before the job took the row: the new bundle replaces it.
        assert_eq!(
            submit(&root, &outlook_data("d2"), now + 2)
                .map_err(|r| r.2)
                .unwrap(),
            "CREATED"
        );
        let conn = Connection::open(root.join(DB_FILE)).unwrap();
        let states: Vec<(String, String)> = conn
            .prepare("SELECT facts_digest, state FROM requests ORDER BY requested_at_us")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        assert_eq!(
            states,
            vec![
                ("d1".into(), "EXPIRED".into()),
                ("d2".into(), "QUEUED".into())
            ]
        );
        // The job answered d2.
        conn.execute(
            "UPDATE requests SET state = 'DONE', completed_at_us = ?1 WHERE facts_digest = 'd2'",
            params![now + 3],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO summaries (market, symbol, facts_digest, prompt_revision, model, status, summary_json, generated_at_us, elapsed_ms)
             VALUES ('KR', '005930', 'd2', 'outlook-summary-v1', 'm', 'PRODUCED', ?1, ?2, 1200)",
            params![json!({"paragraphs": [{"topic": "PATTERN", "text": "t", "fact_ids": ["bars.last"]}], "caveats": null}).to_string(), now + 3],
        )
        .unwrap();
        assert_eq!(
            submit(&root, &outlook_data("d2"), now + 4)
                .map_err(|r| r.2)
                .unwrap(),
            "EXISTS"
        );
        let read = summary_value(&root, "KR", "005930", "d2", now + 5);
        assert_eq!(read["status"], "READY");
        assert_eq!(read["authority"], "EXPLANATION_ONLY");
        assert_eq!(read["paragraphs"][0]["fact_ids"][0], "bars.last");
        assert_eq!(read["elapsed_ms"], 1200);
        // Another bundle of the same instrument has no explanation yet.
        assert_eq!(
            summary_value(&root, "KR", "005930", "d3", now + 5)["status"],
            "NONE"
        );
        drop(conn);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A row the job is explaining keeps its slot: a newer bundle waits.
    #[test]
    fn a_running_request_is_not_replaced() {
        let root = scratch("running");
        let now = 1_790_000_000_000_000;
        submit(&root, &outlook_data("d1"), now)
            .map_err(|r| r.2)
            .unwrap();
        let conn = Connection::open(root.join(DB_FILE)).unwrap();
        conn.execute(
            "UPDATE requests SET state = 'RUNNING', started_at_us = ?1",
            params![now + 1],
        )
        .unwrap();
        assert_eq!(
            submit(&root, &outlook_data("d2"), now + 2)
                .map_err(|r| r.2)
                .unwrap(),
            "MERGED"
        );
        let running: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM requests WHERE state = 'RUNNING' AND facts_digest = 'd1'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(running, 1);
        drop(conn);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// The digest covers the fact texts and the rule versions — not the
    /// request instant.
    #[test]
    fn the_digest_is_the_facts() {
        let fact = |text: &str| Fact {
            id: "bars.last".into(),
            group: "bars",
            text: text.into(),
            as_of: Some("2026-09-23".into()),
            source: "LAKE_D1",
        };
        assert_eq!(digest(&[fact("a")]), digest(&[fact("a")]));
        assert_ne!(digest(&[fact("a")]), digest(&[fact("b")]));
        assert_eq!(digest(&[fact("a")]).len(), 64);
    }
}
