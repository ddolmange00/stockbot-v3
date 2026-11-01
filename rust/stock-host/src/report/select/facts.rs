//! The facts one selection call reads (`ai_candidate_bundle.v1`, `ai_market_bundle.v1`) and the
//! desk's insight (`ai_insight_bundle.v1`, [`insight`]): code-built
//! evidence, each item with an id, a Korean name, a value as the desk states it, its source's grade,
//! the source and when it became known — the company report's evidence form
//! (`stock_analysis::report::contract::Evidence`), so a sentence's ids and numbers are checked the
//! same way ([`super::answer`]).
//!
//! # A candidate ([`candidate`])
//!
//! | block | what | from |
//! |---|---|---|
//! | public data | quote, chart pattern, flows, shorting, sector strength, calendar, profile, consensus (now and its changes), the latest four quarters and two years, the headline multiples, the newest eight filings (title · date · class · rule effect · digest), risk titles, segments, dilution, news | the company report's builder (`bundle::build`), **narrowed** by [`keep`] — the full bundle is ~850 items, the call reads ~150 |
//! | trade | the setup, the strategies, the card's grade · score · story · playbook · its known indicators, the stock grade and its basis, the scenario's `E` · `X` · `H` · target · wait · expiry and the numbers the code derives from them (risk %, `X` room in ATR, the close's distance to `E`) | the runner's `candidate_day` row ([`super::candidates`]) |
//! | price structure | MA 20 · 60 · 120, RSI 14, ATR, period returns, the 52-week range | the desk's own D1 chart answer (`chart::read_tf`, the overlays the instrument page draws) |
//! | level menu `L01`… | support and resistance zones, swing support / resistance, the moving averages, ATR multiples under the close and under `E`, the setup's `E` · `X` · `H` · target | the same chart answer and the scenario — **the only prices a scenario adjustment may pick** |
//! | market read | the session's regime, the favoured and disfavoured setups, the key risks | the market read stored first in the batch |
//!
//! # The desk's insight ([`insight`])
//!
//! The same core for any instrument, a candidate or not: the public data, the price structure and
//! the level menu; the trade block only when the runner holds a candidate row for the name (else
//! one fact says it is not a candidate, its stock grade beside it when a grade record holds one,
//! and the menu has no setup levels); then the market's newest market read and the desk's market
//! models (the [`market`] blocks: volatility and its percentile, the K200 option read, the night
//! moves, the investors' flows, the sector flows). A model the desk did not answer is a missing
//! input.
//!
//! An id two blocks both make is kept once and named among the missing inputs — never dropped
//! silently.
//!
//! Nothing of an account leaves (scope (a), 정민님 2026-11-01): no holding, quantity, average, P&L,
//! cash, order or account id — [`crate::report::insight::out_of_scope_key`] is checked over the
//! facts before any call.
//!
//! # The market ([`market`])
//!
//! The desk's own materialized models, read over its local HTTP API (GET only): the market
//! direction's evidence (VKOSPI / VIX, put/call, the benchmark's trend, breadth, the dollar, the
//! 10-year yield — each with its percentile), the K200 option read, the night moves, the KR
//! investors' 5 / 20-session flows of each board, the sector flows' top and bottom five, the US
//! sector ETFs' day, and the session's setups with their Korean names. A model the desk does not
//! answer is a missing input stated in the facts, never a guess.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::Path;

use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use stock_analysis::report::contract::{Evidence, EvidenceValue, Grade, Unit};
use stock_domain::market::MarketId;

use super::candidates::Candidate;
use crate::report::bundle;
use crate::report::bundle::format::display;
use crate::surface_http::analysis::{self, InstrumentReads, chart};
use crate::surface_http::runtime::RuntimeConfig;

/// The candidate facts' schema.
pub const CANDIDATE_BUNDLE: &str = "ai_candidate_bundle.v1";
/// The market facts' schema.
pub const MARKET_BUNDLE: &str = "ai_market_bundle.v1";
/// The desk insight's facts' schema.
pub const INSIGHT_BUNDLE: &str = "ai_insight_bundle.v1";
/// The rule revision of what is kept and derived here.
pub const FACTS_REVISION: &str = "ai-facts.2026-11-01.1";

/// The playbooks in Korean (the setups the batch names).
pub const SETUP_NAMES: [(&str, &str); 7] = [
    ("PB_PULL", "눌림 매수 — 지지 띠에서 분할"),
    ("PB_BRK", "돌파 직전 매수 — 수축 구간 안 지정가"),
    ("PB_BRK_PB", "돌파 뒤 첫 눌림"),
    ("PB_RET", "깨진 저항의 재확인(리테스트)"),
    ("PB_REV", "스프링·실패한 이탈의 회복(반전)"),
    ("PB_EVT", "공시·갭 이벤트"),
    ("PB_MOM", "장중 모멘텀"),
];

/// The Korean name of a setup code (the code itself when unknown).
#[must_use]
pub fn setup_name(code: &str) -> &str {
    SETUP_NAMES
        .iter()
        .find(|(c, _)| *c == code)
        .map_or(code, |(_, name)| name)
}

/// The playbook score card's measures in Korean (`stock_strategy::playbook::score` input ids, from
/// their definitions there) — the desk's score card names a measure by these, never by its id.
/// The story card's items are named by the desk's own term table (`storyItem`).
pub const MEASURE_NAMES: [(&str, &str); 35] = [
    ("rvol_tod", "시간대 거래량 배수(같은 시각 평균 대비)"),
    ("base_contractions", "베이스 수축 횟수"),
    ("base_last_contraction_pct", "마지막 수축 깊이"),
    (
        "base_volume_dryup_ratio",
        "마지막 수축 거래량(50일 평균 대비)",
    ),
    ("rs_3m_vs_market_pp", "3개월 수익률의 시장 대비"),
    ("rs_3m_vs_sector_pp", "3개월 수익률의 업종 대비"),
    ("regime_index_vs_sma200_pct", "시장 지수의 200일선 대비"),
    ("breadth_above_sma50_pct", "50일선 위 종목 비율"),
    ("breakout_close_location", "돌파 봉 종가 위치"),
    ("entry_pivot_distance_pct", "진입가의 피벗 대비 거리"),
    ("breakout_volume_multiple", "돌파일 거래량(50일 평균 대비)"),
    ("pullback_volume_ratio", "눌림 구간 거래량(50일 평균 대비)"),
    ("pullback_depth_atr", "돌파 뒤 고점에서 눌린 깊이(ATR)"),
    ("m5_reclaim_strength_atr", "5분봉 되찾기 강도"),
    ("zone_evidence_count", "지지 구간에 겹친 근거 수"),
    ("zone_timeframe_count", "지지 구간 근거의 시간 틀 수"),
    ("trend_d1_hh_hl", "일봉 고점·저점 높여 가기"),
    ("trend_w1_hh_hl", "주봉 고점·저점 높여 가기"),
    ("trend_sma50_slope_pct", "50일선 기울기(20일)"),
    ("next_resistance_r", "다음 저항까지 거리(R)"),
    (
        "capitulation_volume_multiple",
        "투매일 거래량(50일 평균 대비)",
    ),
    ("intraday_rank", "장중 상승률 순위"),
    ("intraday_change_pct", "전일 대비 등락률"),
    ("sector_leader_rank", "업종 안 상대 수익 순위"),
    ("catalyst_today", "오늘 재료(승인 공시·뉴스)"),
    ("sector_return_today_pct", "업종의 오늘 등락률"),
    ("sector_hot_count", "업종 안 급등·순위 종목 수"),
    ("sector_rs_strength", "업종 20일 상대강도"),
    ("vwap_position_sigma", "VWAP 대비 위치(σ)"),
    ("high52w_nearness", "52주 고점 근접도"),
    ("pullback_holds_breakout_low", "눌림이 돌파일 저점을 지킴"),
    ("no_news_window", "눌림 구간 중대 공시 없음"),
    ("tiers_alignment_rank", "시간 틀 추세 정렬"),
    ("zone_hold_at_e", "진입가 지지 구간의 버팀"),
    ("sma200_extension_pct", "200일선 대비 이격"),
];

/// The Korean name of a playbook score card measure, `None` for an id [`MEASURE_NAMES`] does not
/// hold (a story item, or a measure added since).
#[must_use]
pub fn measure_name(id: &str) -> Option<&'static str> {
    MEASURE_NAMES
        .iter()
        .find(|(m, _)| *m == id)
        .map(|(_, name)| *name)
}

/// The story card's items in Korean (`stock_strategy::playbook::story::ITEMS`) — the candidate
/// ledger's reason line names a story item by these (`surface_http::runtime::ledger`); the desk's
/// term table (`glossary.ts` `storyItem`) carries the same words.
pub const STORY_ITEM_NAMES: [(&str, &str); 10] = [
    ("earn_growth", "실적 성장(영업이익 전년 대비)"),
    ("earn_surprise", "실적 서프라이즈"),
    ("catalyst_filing", "호재 공시(최근 5세션)"),
    (
        "news_tone",
        "뉴스 어조 — 최근 3일 호재·악재가 평소보다 많은 정도",
    ),
    ("theme_lead", "주도 테마 편입"),
    ("smart_money_ud_ratio", "큰손 흐름 · 상승일 ÷ 하락일 거래량"),
    (
        "smart_money_net_buy",
        "큰손 흐름 · 외국인 · 기관 순매수(미장 13F 보유 변화)",
    ),
    ("quality", "현금 품질 · 이익 수익률"),
    ("insider_treasury", "자사주 매입 · 내부자 순매수"),
    ("adverse_clear", "90일 악재 공시 없음"),
];

/// The Korean name of a story card item ([`STORY_ITEM_NAMES`]), `None` for an id it does not hold.
#[must_use]
pub fn story_item_name(id: &str) -> Option<&'static str> {
    STORY_ITEM_NAMES
        .iter()
        .find(|(m, _)| *m == id)
        .map(|(_, name)| *name)
}

/// One level of the menu.
#[derive(Clone, Debug, PartialEq)]
pub struct MenuItem {
    /// `L01` ….
    pub id: String,
    /// `SUPPORT_BAND` · `RESISTANCE_BAND` · `SWING_LOW` · `SWING_HIGH` · `MA20` · `MA60` · `MA120` ·
    /// `ATR_MULTIPLE` · `SETUP_ENTRY` · `SETUP_INVALIDATION` · `SETUP_STOP` · `SETUP_TARGET`.
    pub kind: &'static str,
    /// In Korean.
    pub label: String,
    /// The price a pick of it means.
    pub price: f64,
    /// The band's edges, for a band.
    pub band: Option<(f64, f64)>,
}

/// One call's facts.
#[derive(Clone, Debug)]
pub struct Facts {
    /// [`CANDIDATE_BUNDLE`], [`MARKET_BUNDLE`] or the PM pass's.
    pub schema: &'static str,
    /// The header line (market, symbol, name, session, as-of).
    pub head: String,
    /// The citable items.
    pub evidence: Vec<Evidence>,
    /// The level menu (a candidate's).
    pub menu: Vec<MenuItem>,
    /// Inputs that could not be read, `CODE: words`.
    pub missing: Vec<String>,
    /// The D1 ATR the menu was built on, when read.
    pub atr: Option<f64>,
    /// The text the model reads.
    pub text: String,
    /// sha256 of `text` without its as-of line.
    pub hash: String,
    /// The last D1 closes `(trade date, close)` the structure was read from (the desk's scenario
    /// path; not in the text the model reads).
    pub closes: Vec<(String, f64)>,
}

impl Facts {
    /// The registry the checker reads: every evidence id.
    #[must_use]
    pub fn registry(&self) -> BTreeMap<&str, &Evidence> {
        self.evidence.iter().map(|e| (e.id.as_str(), e)).collect()
    }

    /// The menu item of `id`.
    #[must_use]
    pub fn menu_item(&self, id: &str) -> Option<&MenuItem> {
        self.menu.iter().find(|m| m.id == id)
    }

    /// The facts as one JSON value (the desk's "근거" list reads the cited items of it).
    #[must_use]
    pub fn to_json(&self) -> Value {
        json!({
            "schema": self.schema,
            "revision": FACTS_REVISION,
            "head": self.head,
            "evidence": self.evidence,
            "menu": self.menu.iter().map(|m| json!({
                "id": m.id, "kind": m.kind, "label": m.label, "price": m.price,
                "band": m.band.map(|(lo, hi)| json!([lo, hi])),
            })).collect::<Vec<_>>(),
            "missing": self.missing,
            "atr": self.atr,
        })
    }
}

fn rfc3339_ns(ns: i64) -> String {
    chrono::DateTime::<chrono::Utc>::from_timestamp_nanos(ns)
        .to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

fn currency(market: MarketId) -> Unit {
    match market {
        MarketId::Kr => Unit::Krw,
        MarketId::Us => Unit::Usd,
    }
}

fn price_decimals(market: MarketId) -> u32 {
    match market {
        MarketId::Kr => 0,
        MarketId::Us => 2,
    }
}

/// The builder of one call's evidence.
struct Items {
    as_of: String,
    evidence: Vec<Evidence>,
    ids: BTreeSet<String>,
    /// Ids a later item repeated (the first kept).
    repeated: Vec<String>,
}

impl Items {
    fn new(as_of_ns: i64) -> Items {
        Items {
            as_of: rfc3339_ns(as_of_ns),
            evidence: Vec::new(),
            ids: BTreeSet::new(),
            repeated: Vec::new(),
        }
    }

    fn push(&mut self, e: Evidence) {
        if self.ids.insert(e.id.clone()) {
            self.evidence.push(e);
        } else {
            self.repeated.push(e.id);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn number(
        &mut self,
        id: String,
        input: &str,
        label: String,
        value: f64,
        unit: Unit,
        decimals: u32,
        source: &str,
        available_at: Option<String>,
    ) {
        if !value.is_finite() {
            return;
        }
        let value = if matches!(unit, Unit::Krw) {
            value.round()
        } else {
            value
        };
        self.push(Evidence {
            id,
            input: input.to_owned(),
            label,
            value: EvidenceValue::Number(value),
            unit,
            decimals: Some(decimals),
            display: display(value, unit, decimals),
            grade: Grade::A,
            source: source.to_owned(),
            source_url: None,
            available_at: available_at.unwrap_or_else(|| self.as_of.clone()),
            finding_category: None,
        });
    }

    /// A unitless measure (an index level, RSI, a rank): its number as text, so the checker reads
    /// it as words — a bare number in a sentence is not a money or ratio claim.
    #[allow(clippy::too_many_arguments)]
    fn plain(
        &mut self,
        id: String,
        input: &str,
        label: String,
        value: f64,
        decimals: usize,
        source: &str,
        available_at: Option<String>,
    ) {
        if !value.is_finite() {
            return;
        }
        let shown = format!("{value:.decimals$}");
        self.push(Evidence {
            id,
            input: input.to_owned(),
            label,
            value: EvidenceValue::Text(shown.clone()),
            unit: Unit::Text,
            decimals: None,
            display: shown,
            grade: Grade::A,
            source: source.to_owned(),
            source_url: None,
            available_at: available_at.unwrap_or_else(|| self.as_of.clone()),
            finding_category: None,
        });
    }

    fn text(&mut self, id: String, input: &str, label: String, value: &str, source: &str) {
        if value.trim().is_empty() {
            return;
        }
        self.push(Evidence {
            id,
            input: input.to_owned(),
            label,
            value: EvidenceValue::Text(value.to_owned()),
            unit: Unit::Text,
            decimals: None,
            display: value.to_owned(),
            grade: Grade::A,
            source: source.to_owned(),
            source_url: None,
            available_at: self.as_of.clone(),
            finding_category: None,
        });
    }
}

// ── which public evidence a candidate keeps ──────────────────────────────────

/// Inputs kept whole.
const WHOLE: [&str; 8] = [
    "quote", "chart", "flows", "shorting", "sector", "calendar", "dilution", "news",
];

/// Whether the company report's evidence item `e` goes into a candidate's facts (module doc), the
/// latest quarters and years given.
fn keep(e: &Evidence, quarters: &BTreeSet<String>, years: &BTreeSet<String>) -> bool {
    let id = e.id.as_str();
    match e.input.as_str() {
        input if WHOLE.contains(&input) => true,
        "profile" => !id.starts_with("PROF-FACT-") || matches!(id, "PROF-FACT-0" | "PROF-FACT-1"),
        "consensus" => id.ends_with("-NOW") || id.contains("-CHG-"),
        "financials_quarterly" => period_of(id).is_some_and(|p| quarters.contains(&p)),
        "financials_annual" => {
            period_of(id).is_some_and(|p| years.contains(&p))
                && [
                    "REVENUE",
                    "OPERATING_PROFIT",
                    "NET_INCOME",
                    "OPERATING_MARGIN",
                ]
                .iter()
                .any(|line| id.ends_with(line))
        }
        "valuation" => {
            [
                "VAL-PER", "VAL-PBR", "VAL-PSR", "VAL-EV", "VAL-ROE", "VAL-FCF", "VAL-DIV",
                "VAL-FAIR",
            ]
            .iter()
            .any(|p| id.starts_with(p))
                && !id.ends_with("-PERIOD")
                && !id.ends_with("-ON")
        }
        "disclosures" => [
            "-TITLE",
            "-FILED_ON",
            "-CATEGORY",
            "-EFFECT",
            "-SUMMARY",
            "-DIGEST",
        ]
        .iter()
        .any(|s| id.ends_with(s)),
        "risk_factors" => id.ends_with("-TITLE"),
        "segments" => true,
        _ => false,
    }
}

/// `FIN-2025Q3-REVENUE` → `2025Q3`; `FIN-2025A-…` → `2025A`.
fn period_of(id: &str) -> Option<String> {
    let rest = id.strip_prefix("FIN-")?;
    let period = rest.split('-').next()?;
    (period.len() >= 5).then(|| period.to_owned())
}

/// The newest eight filings' receipts (by the `DISC-<rcept>-FILED_ON` date, then the receipt).
fn newest_filings(evidence: &[Evidence], n: usize) -> BTreeSet<String> {
    let mut filed: Vec<(String, String)> = evidence
        .iter()
        .filter(|e| e.input == "disclosures" && e.id.ends_with("-FILED_ON"))
        .filter_map(|e| {
            let receipt = e.id.strip_prefix("DISC-")?.strip_suffix("-FILED_ON")?;
            Some((e.display.clone(), receipt.to_owned()))
        })
        .collect();
    filed.sort();
    filed.reverse();
    filed.into_iter().take(n).map(|(_, r)| r).collect()
}

fn latest_periods(evidence: &[Evidence], input: &str, n: usize) -> BTreeSet<String> {
    let periods: BTreeSet<String> = evidence
        .iter()
        .filter(|e| e.input == input)
        .filter_map(|e| period_of(&e.id))
        .collect();
    periods.into_iter().rev().take(n).collect()
}

/// The company report evidence a candidate keeps (module doc).
fn public_evidence(all: Vec<Evidence>) -> Vec<Evidence> {
    let quarters = latest_periods(&all, "financials_quarterly", 4);
    let years = latest_periods(&all, "financials_annual", 2);
    let filings = newest_filings(&all, 8);
    let mut risks = 0usize;
    all.into_iter()
        .filter(|e| keep(e, &quarters, &years))
        .filter(|e| {
            e.input != "disclosures"
                || e.id
                    .strip_prefix("DISC-")
                    .and_then(|rest| rest.split('-').next())
                    .is_some_and(|receipt| filings.contains(receipt))
        })
        .filter(|e| {
            if e.input == "risk_factors" {
                risks += 1;
                risks <= 5
            } else {
                true
            }
        })
        .collect()
}

// ── the candidate ────────────────────────────────────────────────────────────

/// A scenario coordinate (`coordinates.<key>`, `{raw, scale}`) as a number.
pub(super) fn coordinate(scenario: &Value, key: &str) -> Option<f64> {
    let point = &scenario["coordinates"][key];
    let raw = point["raw"].as_i64()?;
    let scale = point["scale"].as_u64().unwrap_or(0);
    Some(raw as f64 / 10f64.powi(i32::try_from(scale).ok()?))
}

fn json_price(value: &Value) -> Option<f64> {
    match value {
        Value::String(s) => s.parse().ok(),
        Value::Number(n) => n.as_f64(),
        _ => None,
    }
    .filter(|v: &f64| v.is_finite() && *v > 0.0)
}

/// What every instrument's facts hold before the call's own blocks: the public evidence, the
/// trade block of a candidate, the D1 structure, the level menu and the D1 closes.
struct Core {
    items: Items,
    menu: Vec<MenuItem>,
    missing: Vec<String>,
    atr: Option<f64>,
    name: String,
    closes: Vec<(String, f64)>,
}

/// D1 closes kept for the desk's scenario path (the last this many completed sessions).
pub const PATH_CLOSES: usize = 60;

/// The core of `market:symbol`'s facts (module doc): `trade` = the runner's candidate row when
/// it holds one — its trade block and its scenario's levels in the menu; `None` = neither.
fn core(
    root: &Path,
    runtime: &RuntimeConfig,
    reads: &InstrumentReads,
    market: MarketId,
    symbol: &str,
    trade: Option<&Candidate>,
    now_us: i64,
) -> Result<Core, String> {
    let as_of_ns = now_us.saturating_mul(1_000);
    let report = bundle::build(root, market.code(), symbol, now_us, Some(runtime))?;
    let mut items = Items::new(as_of_ns);
    let mut missing: Vec<String> = report
        .inputs
        .iter()
        .filter(|i| i.status != "OK")
        .map(|i| {
            format!(
                "{}: {}",
                i.id,
                i.cause
                    .as_ref()
                    .map_or_else(|| i.status.clone(), |c| format!("{} {}", c.code, c.detail))
            )
        })
        .collect();
    for e in public_evidence(report.evidence) {
        items.push(e);
    }
    let unit = currency(market);
    let decimals = price_decimals(market);
    let close = items
        .evidence
        .iter()
        .find(|e| e.id == "Q-CLOSE")
        .and_then(Evidence::number);
    if let Some(cand) = trade {
        trade_items(&mut items, cand, close, unit, decimals);
    }
    // The price structure and the menu: the instrument page's D1 chart answer.
    let scenario = trade.map_or(&Value::Null, |c| &c.scenario);
    let mut menu = Vec::new();
    let mut atr = None;
    let mut closes = Vec::new();
    match analysis::instrument(Some(market.code()), Some(symbol)) {
        Ok(inst) => match chart::read_tf(reads, &inst, chart::Tf::D1, 260, false) {
            Ok((answer, _)) => {
                let overlays = &answer["overlays"];
                atr = overlays["zones"]["atr"].as_f64().filter(|a| *a > 0.0);
                structure_items(&mut items, overlays, atr, unit, decimals);
                menu = level_menu(overlays, scenario, close, atr, unit, decimals);
                closes = daily_closes(&answer);
            }
            Err(refused) => missing.push(format!("chart: {refused:?}")),
        },
        Err(refused) => missing.push(format!("chart: {refused:?}")),
    }
    for m in &menu {
        items.number(
            m.id.clone(),
            "levels",
            m.label.clone(),
            m.price,
            unit,
            decimals,
            "레벨 메뉴 (코드 계산 — 데스크 D1 차트·시나리오)",
            None,
        );
    }
    Ok(Core {
        items,
        menu,
        missing,
        atr,
        name: report.name,
        closes,
    })
}

/// The last [`PATH_CLOSES`] `(trade date, close)` of a D1 chart answer (`rows[]` in
/// [`chart::COLUMNS`] order).
fn daily_closes(answer: &Value) -> Vec<(String, f64)> {
    let at = |name: &str| chart::COLUMNS.iter().position(|c| *c == name);
    let (Some(day), Some(close)) = (at("trade_date"), at("close")) else {
        return Vec::new();
    };
    let rows: Vec<(String, f64)> = answer["rows"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|row| {
            let d = match &row[day] {
                Value::String(s) => s.clone(),
                Value::Number(n) => n.to_string(),
                _ => return None,
            };
            Some((d, json_price(&row[close])?))
        })
        .collect();
    let skip = rows.len().saturating_sub(PATH_CLOSES);
    rows.into_iter().skip(skip).collect()
}

/// The candidate's facts (module doc). `market_read` = the session's stored market read answer.
///
/// # Errors
///
/// The instrument does not parse, or the company report builder fails.
pub fn candidate(
    root: &Path,
    runtime: &RuntimeConfig,
    reads: &InstrumentReads,
    cand: &Candidate,
    market_read: Option<&Value>,
    now_us: i64,
) -> Result<Facts, String> {
    let mut core = core(
        root,
        runtime,
        reads,
        cand.market,
        &cand.symbol,
        Some(cand),
        now_us,
    )?;
    if let Some(read) = market_read {
        market_read_items(&mut core.items, read);
    }
    let head = format!(
        "{CANDIDATE_BUNDLE} · {} {} {} · 세션 {} · 셋업 {} ({}) · 기준 {}",
        cand.market.code(),
        cand.symbol,
        core.name,
        cand.session,
        cand.setup,
        setup_name(&cand.setup),
        rfc3339_ns(now_us.saturating_mul(1_000))
    );
    finish_core(CANDIDATE_BUNDLE, head, core)
}

/// What the desk's insight reads beyond an instrument's core facts.
#[derive(Clone, Debug)]
pub struct InsightContext<'a> {
    /// The runner session whose candidate rows were read, when the market has one ahead.
    pub session: Option<chrono::NaiveDate>,
    /// Why the runner's rows could not be read (then whether the name is a candidate is not
    /// known — never stated as "not a candidate").
    pub rows_unread: Option<String>,
    /// The name's standing candidate row of that session (the reviewed first, then the score).
    pub trade: Option<&'a Candidate>,
    /// The name's other setups of that session.
    pub other_setups: Vec<String>,
    /// A name with no candidate row: its newest stock grade record (grade, the day read).
    pub stock_grade: Option<(String, String)>,
    /// The market's newest stored market read (its answer, its session), or why there is none.
    pub market_read: Result<(&'a Value, String), String>,
    /// The desk's market models (`None` = not asked; a model the desk did not answer is `None`
    /// inside).
    pub desk: Option<&'a DeskModels>,
}

/// The desk insight's facts of `market:symbol` (`ai_insight_bundle.v1`): the candidate's facts
/// when the runner holds a row for the name, else the same public facts, structure and menu
/// with the trade block replaced by one fact saying it is not a candidate (and its stock grade
/// when a record holds one); then the newest market read and the desk's market models
/// (derivatives, volatility, flows, sectors).
///
/// # Errors
///
/// The instrument does not parse, the company report builder fails, or the facts name account
/// state (scope (a)).
pub fn insight(
    root: &Path,
    runtime: &RuntimeConfig,
    reads: &InstrumentReads,
    market: MarketId,
    symbol: &str,
    ctx: &InsightContext<'_>,
    now_us: i64,
) -> Result<Facts, String> {
    let mut core = core(root, runtime, reads, market, symbol, ctx.trade, now_us)?;
    let src = "러너 후보 행 (candidate_day)";
    let session = ctx
        .session
        .map_or_else(|| "다음 세션".to_owned(), |s| format!("{s} 세션"));
    let basis = match ctx.trade {
        Some(cand) => {
            if !ctx.other_setups.is_empty() {
                core.items.text(
                    "TRD-OTHER-SETUPS".into(),
                    "trade",
                    "같은 세션 이 종목의 다른 셋업".into(),
                    &ctx.other_setups
                        .iter()
                        .map(|s| format!("{s} — {}", setup_name(s)))
                        .collect::<Vec<_>>()
                        .join(", "),
                    src,
                );
            }
            format!(
                "봇 후보 · {session} · 셋업 {} ({})",
                cand.setup,
                setup_name(&cand.setup)
            )
        }
        None if ctx.rows_unread.is_some() => {
            let why = ctx.rows_unread.as_deref().unwrap_or_default();
            core.items.text(
                "TRD-NONE".into(),
                "trade",
                "봇 후보 여부".into(),
                &format!("확인하지 못함 — 러너 후보 행을 읽지 못함 ({why})"),
                src,
            );
            core.missing.push(format!("candidate_day: {why}"));
            "봇 후보 여부 확인 못함".to_owned()
        }
        None => {
            core.items.text(
                "TRD-NONE".into(),
                "trade",
                "봇 후보 여부".into(),
                &format!(
                    "후보 아님 — {session}에 이 종목의 러너 후보 행이 없음 (셋업·시나리오 없음)"
                ),
                src,
            );
            if let Some((grade, day)) = &ctx.stock_grade {
                core.items.text(
                    "TRD-STOCK-GRADE".into(),
                    "trade",
                    "종목 등급 (S·A·B·C)".into(),
                    grade,
                    &format!("종목 등급 보완 기록 ({day})"),
                );
            }
            "봇 후보 아님".to_owned()
        }
    };
    match &ctx.market_read {
        Ok((read, read_session)) => {
            core.items.text(
                "MR-SESSION".into(),
                "market_read",
                "시장 판독이 본 세션".into(),
                read_session,
                "오늘 시장 판독 (같은 배치의 AI 판독)",
            );
            market_read_items(&mut core.items, read);
        }
        Err(why) => core.missing.push(format!("market_read: {why}")),
    }
    match ctx.desk {
        Some(models) => {
            match &models.direction {
                Some(direction) => direction_items(&mut core.items, direction, market),
                None => core
                    .missing
                    .push("market_direction: 데스크가 답하지 않음".to_owned()),
            }
            match &models.sector_flow {
                Some(flow) => flow_items(&mut core.items, flow, market),
                None => core
                    .missing
                    .push("sector_flow: 데스크가 답하지 않음".to_owned()),
            }
        }
        None => core
            .missing
            .push("desk: 데스크의 시장 모델을 묻지 않음".to_owned()),
    }
    let head = format!(
        "{INSIGHT_BUNDLE} · {} {symbol} {} · {basis} · 기준 {}",
        market.code(),
        core.name,
        rfc3339_ns(now_us.saturating_mul(1_000))
    );
    finish_core(INSIGHT_BUNDLE, head, core)
}

fn trade_items(items: &mut Items, cand: &Candidate, close: Option<f64>, unit: Unit, decimals: u32) {
    let src = "러너 후보 행 (candidate_day)";
    items.text(
        "TRD-SETUP".into(),
        "trade",
        "셋업".into(),
        &format!("{} — {}", cand.setup, setup_name(&cand.setup)),
        src,
    );
    items.text(
        "TRD-STRATEGIES".into(),
        "trade",
        "이 셋업으로 후보를 낸 전략".into(),
        &cand.strategies.join(", "),
        src,
    );
    items.text(
        "TRD-CARD-GRADE".into(),
        "trade",
        "셋업 카드 등급".into(),
        &cand.card_grade,
        src,
    );
    let ppm = |v: i64| v as f64 / 10_000.0;
    items.number(
        "TRD-CARD-SCORE".into(),
        "trade",
        "셋업 카드 점수 C (100점 만점의 %)".into(),
        ppm(cand.score_ppm),
        Unit::Pct,
        1,
        src,
        None,
    );
    for (id, label, value) in [
        ("TRD-STORY-S", "카드의 종목 이야기 점수 S", cand.s_ppm),
        ("TRD-PLAYBOOK-P", "카드의 셋업 점수 P", cand.p_ppm),
        ("TRD-STORY-W", "카드에서 이야기 점수의 비중 w", cand.w_ppm),
    ] {
        if let Some(v) = value {
            items.number(
                id.into(),
                "trade",
                label.into(),
                ppm(v),
                Unit::Pct,
                1,
                src,
                None,
            );
        }
    }
    for row in cand.indicators.as_array().into_iter().flatten() {
        let Some(id) = row["id"].as_str() else {
            continue;
        };
        let group = row["group"].as_str().unwrap_or("");
        let card = row["card"].as_str().unwrap_or("");
        let weight = row["weight_ppm"].as_i64().map_or(0.0, ppm);
        match (row["status"].as_str(), row["f_ppm"].as_i64()) {
            (Some("KNOWN"), Some(f)) => items.number(
                format!("TRD-IND-{id}"),
                "trade",
                format!("점수 항목 {id} ({card} 카드 · {group} · 가중 {weight:.1}%) 충족도"),
                ppm(f),
                Unit::Pct,
                1,
                src,
                None,
            ),
            (status, _) => items.text(
                format!("TRD-IND-{id}"),
                "trade",
                format!("점수 항목 {id} ({card} 카드 · {group})"),
                &format!(
                    "{}{}",
                    status.unwrap_or("UNKNOWN"),
                    row["code"]
                        .as_str()
                        .map(|c| format!(" · {c}"))
                        .unwrap_or_default()
                ),
                src,
            ),
        }
    }
    items.text(
        "TRD-STOCK-GRADE".into(),
        "trade",
        "종목 등급 (S·A·B·C)".into(),
        &cand.stock_grade,
        "종목 등급 (러너 판정 · 등급 보완 기록)",
    );
    if let Some(story) = cand.stock_grade_basis["story_ppm"]
        .as_i64()
        .or_else(|| cand.stock_grade_basis["basis"]["score_ppm"].as_i64())
    {
        items.number(
            "TRD-STOCK-SCORE".into(),
            "trade",
            "종목 등급의 이야기 점수".into(),
            ppm(story),
            Unit::Pct,
            1,
            "종목 등급 (러너 판정 · 등급 보완 기록)",
            None,
        );
    }
    let scenario = &cand.scenario;
    let e = coordinate(scenario, "entry");
    let h = coordinate(scenario, "stop");
    let x = coordinate(scenario, "structure_floor");
    let t = coordinate(scenario, "target");
    let src = "러너 시나리오 (factory v2)";
    for (id, label, value) in [
        ("TRD-E", "시나리오 진입가 E", e),
        ("TRD-X", "시나리오 무효선 X (종가 이탈 시 무효)", x),
        ("TRD-H", "시나리오 손절가 H (장중 닿으면 손절)", h),
        ("TRD-T", "시나리오 목표가", t),
    ] {
        if let Some(v) = value {
            items.number(
                id.into(),
                "trade",
                label.into(),
                v,
                unit,
                decimals,
                src,
                None,
            );
        }
    }
    if t.is_none() {
        items.text(
            "TRD-T".into(),
            "trade",
            "시나리오 목표가".into(),
            "없음 — 추적 청산(트레일) 방식",
            src,
        );
    }
    if let Some(wait) = scenario["coordinates"]["wait_label"].as_str() {
        items.text(
            "TRD-WAIT".into(),
            "trade",
            "진입 대기 조건".into(),
            wait,
            src,
        );
    }
    if let Some(expiry) = scenario["coordinates"]["expiry_at_ns"].as_i64() {
        items.text(
            "TRD-EXPIRY".into(),
            "trade",
            "시나리오 유효기간 끝".into(),
            &rfc3339_ns(expiry),
            src,
        );
    }
    let ladder: Vec<f64> = scenario["coordinates"]["ladder_legs"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|leg| {
            let raw = leg["raw"].as_i64()?;
            let scale = leg["scale"].as_u64().unwrap_or(0);
            Some(raw as f64 / 10f64.powi(i32::try_from(scale).ok()?))
        })
        .collect();
    for (i, leg) in ladder.iter().enumerate() {
        items.number(
            format!("TRD-LEG{}", i + 1),
            "trade",
            format!("사다리 {}번째 다리 가격", i + 1),
            *leg,
            unit,
            decimals,
            src,
            None,
        );
    }
    let derived = "코드 계산 (시나리오 좌표)";
    if let (Some(e), Some(h)) = (e, h)
        && e > 0.0
    {
        items.number(
            "TRD-RISK-PCT".into(),
            "trade",
            "진입가에서 손절가까지 (진입가 대비)".into(),
            (e - h) / e * 100.0,
            Unit::Pct,
            1,
            derived,
            None,
        );
        if let Some(t) = t
            && e > h
        {
            items.number(
                "TRD-RR1".into(),
                "trade",
                "목표가까지 손익비 (목표−진입)÷(진입−손절)".into(),
                (t - e) / (e - h),
                Unit::Multiple,
                2,
                derived,
                None,
            );
        }
    }
    if let (Some(e), Some(close)) = (e, close)
        && close > 0.0
    {
        items.number(
            "TRD-E-FROM-CLOSE".into(),
            "trade",
            "종가에서 진입가까지 (종가 대비, 음수 = 종가 아래)".into(),
            (e - close) / close * 100.0,
            Unit::Pct,
            1,
            derived,
            None,
        );
    }
    if let Some(gate) = &cand.gate_verdict {
        items.text(
            "TRD-GATE".into(),
            "trade",
            "러너 관문 미리보기 (지금 진입하면)".into(),
            &format!("{gate} {}", cand.gate_codes.as_deref().unwrap_or("")),
            "러너 관문 미리보기 (gate preview)",
        );
    }
}

fn structure_items(
    items: &mut Items,
    overlays: &Value,
    atr: Option<f64>,
    unit: Unit,
    decimals: u32,
) {
    let src = "데스크 D1 차트 (코드 계산)";
    for ma in overlays["ma"].as_array().into_iter().flatten() {
        let (Some(window), Some(last)) = (ma["window"].as_u64(), ma["last"].as_f64()) else {
            continue;
        };
        if window < 20 {
            continue;
        }
        items.number(
            format!("PX-MA{window}"),
            "price",
            format!("{window}일 이동평균"),
            last,
            unit,
            decimals,
            src,
            None,
        );
        if let Some(vs) = ma["close_vs_pct"].as_f64() {
            items.number(
                format!("PX-MA{window}-GAP"),
                "price",
                format!("종가의 {window}일 이동평균 대비"),
                vs,
                Unit::Pct,
                2,
                src,
                None,
            );
        }
    }
    if let Some(rsi) = overlays["rsi"]["last"].as_f64() {
        items.plain(
            "PX-RSI14".into(),
            "price",
            "RSI(14)".into(),
            rsi,
            1,
            src,
            None,
        );
    }
    if let Some(atr) = atr {
        items.number(
            "PX-ATR".into(),
            "price",
            "일봉 ATR (평균 하루 변동폭)".into(),
            atr,
            unit,
            decimals.max(1),
            src,
            None,
        );
        if let Some(close) = json_price(&overlays["zones"]["as_of_close"])
            && close > 0.0
        {
            items.number(
                "PX-ATR-PCT".into(),
                "price",
                "ATR 의 종가 대비".into(),
                atr / close * 100.0,
                Unit::Pct,
                2,
                src,
                None,
            );
        }
    }
    let returns = &overlays["period_returns"];
    for (key, label) in [
        ("w1", "1주 수익률"),
        ("m1", "1개월 수익률"),
        ("m3", "3개월 수익률"),
        ("m6", "6개월 수익률"),
        ("y1", "1년 수익률"),
    ] {
        if let Some(v) = returns[key].as_f64() {
            items.number(
                format!("PX-RET-{}", key.to_uppercase()),
                "price",
                label.into(),
                v,
                Unit::Pct,
                2,
                src,
                None,
            );
        }
    }
    let change = overlays["change_pct"]
        .as_array()
        .and_then(|values| values.iter().rev().find_map(Value::as_f64));
    if let Some(change) = change {
        items.number(
            "PX-CHANGE-LAST".into(),
            "price",
            "마지막 완료 일봉의 등락률".into(),
            change,
            Unit::Pct,
            2,
            src,
            None,
        );
    }
}

/// One level before it is numbered: kind, label, price, band.
type RawLevel = (&'static str, String, f64, Option<(f64, f64)>);

/// The level menu (module doc): every price a scenario adjustment may pick, high to low, numbered.
fn level_menu(
    overlays: &Value,
    scenario: &Value,
    close: Option<f64>,
    atr: Option<f64>,
    unit: Unit,
    decimals: u32,
) -> Vec<MenuItem> {
    let show = |v: f64| display(v, unit, decimals);
    let round = |v: f64| {
        let f = 10f64.powi(i32::try_from(decimals).unwrap_or(0));
        (v * f).round() / f
    };
    let mut raw: Vec<RawLevel> = Vec::new();
    let zones = &overlays["zones"];
    for (side, kind, word) in [
        ("supports", "SUPPORT_BAND", "지지"),
        ("resistances", "RESISTANCE_BAND", "저항"),
    ] {
        for zone in zones[side].as_array().into_iter().flatten() {
            let (Some(lo), Some(hi)) = (json_price(&zone["lo"]), json_price(&zone["hi"])) else {
                continue;
            };
            let price = if kind == "SUPPORT_BAND" { hi } else { lo };
            raw.push((
                kind,
                format!(
                    "{word} 구간 {}–{} (상태 {}, 강도 {}, 닿은 횟수 {})",
                    show(lo),
                    show(hi),
                    zone["state"].as_str().unwrap_or("?"),
                    zone["strength"].as_i64().unwrap_or(0),
                    zone["touches"].as_i64().unwrap_or(0)
                ),
                price,
                Some((lo, hi)),
            ));
        }
    }
    let swings = &overlays["swings"];
    if let Some(p) = json_price(&swings["support"]) {
        raw.push(("SWING_LOW", "가까운 스윙 저점 (종가 아래)".into(), p, None));
    }
    if let Some(p) = json_price(&swings["resistance"]) {
        raw.push(("SWING_HIGH", "가까운 스윙 고점 (종가 위)".into(), p, None));
    }
    for ma in overlays["ma"].as_array().into_iter().flatten() {
        let (Some(window), Some(last)) = (ma["window"].as_u64(), ma["last"].as_f64()) else {
            continue;
        };
        let kind = match window {
            20 => "MA20",
            60 => "MA60",
            120 => "MA120",
            _ => continue,
        };
        raw.push((kind, format!("{window}일 이동평균"), last, None));
    }
    let e = coordinate(scenario, "entry");
    if let Some(atr) = atr {
        if let Some(close) = close {
            for m in [1.0, 1.5, 2.0, 3.0] {
                raw.push((
                    "ATR_MULTIPLE",
                    format!("종가 − {m} ATR"),
                    round(close - m * atr),
                    None,
                ));
            }
            for m in [2.0, 3.0, 5.0] {
                raw.push((
                    "ATR_MULTIPLE",
                    format!("종가 + {m} ATR"),
                    round(close + m * atr),
                    None,
                ));
            }
        }
        if let Some(e) = e {
            for m in [1.0, 1.5, 2.0] {
                raw.push((
                    "ATR_MULTIPLE",
                    format!("진입가 − {m} ATR"),
                    round(e - m * atr),
                    None,
                ));
            }
        }
    }
    for (key, kind, label) in [
        ("entry", "SETUP_ENTRY", "셋업 기본 진입가 E"),
        (
            "structure_floor",
            "SETUP_INVALIDATION",
            "셋업 기본 무효선 X",
        ),
        ("stop", "SETUP_STOP", "셋업 기본 손절가 H"),
        ("target", "SETUP_TARGET", "셋업 기본 목표가"),
    ] {
        if let Some(v) = coordinate(scenario, key) {
            raw.push((kind, label.into(), v, None));
        }
    }
    raw.retain(|(_, _, price, _)| price.is_finite() && *price > 0.0);
    raw.sort_by(|a, b| b.2.total_cmp(&a.2).then_with(|| a.0.cmp(b.0)));
    raw.into_iter()
        .enumerate()
        .map(|(i, (kind, label, price, band))| MenuItem {
            id: format!("L{:02}", i + 1),
            kind,
            label,
            price,
            band,
        })
        .collect()
}

fn market_read_items(items: &mut Items, read: &Value) {
    let src = "오늘 시장 판독 (같은 배치의 AI 판독)";
    if let Some(regime) = read["regime"].as_str() {
        items.text(
            "MR-REGIME".into(),
            "market_read",
            "시장 국면".into(),
            regime,
            src,
        );
    }
    for (key, label) in [
        ("favored_setups", "오늘 유리한 셋업"),
        ("disfavored_setups", "오늘 불리한 셋업"),
    ] {
        for (i, row) in read[key].as_array().into_iter().flatten().enumerate() {
            let setup = row["setup"].as_str().unwrap_or("");
            let why = row["sentence"]["text"].as_str().unwrap_or("");
            items.text(
                format!(
                    "MR-{}-{}",
                    if key.starts_with("fav") { "FAV" } else { "DIS" },
                    i + 1
                ),
                "market_read",
                format!("{label} {setup}"),
                why,
                src,
            );
        }
    }
    for (i, row) in read["key_risks"]
        .as_array()
        .into_iter()
        .flatten()
        .enumerate()
    {
        if let Some(text) = row["text"].as_str() {
            items.text(
                format!("MR-RISK-{}", i + 1),
                "market_read",
                "오늘의 핵심 위험".into(),
                text,
                src,
            );
        }
    }
    for (i, row) in read["summary"].as_array().into_iter().flatten().enumerate() {
        if let Some(text) = row["text"].as_str() {
            items.text(
                format!("MR-SUM-{}", i + 1),
                "market_read",
                "시장 판독 요약".into(),
                text,
                src,
            );
        }
    }
}

// ── the market ───────────────────────────────────────────────────────────────

/// The desk's models a market read reads (module doc), each `None` when the desk did not answer.
#[derive(Clone, Debug, Default)]
pub struct DeskModels {
    /// `/api/v1/market-direction`.
    pub direction: Option<Value>,
    /// `/api/v1/sector-flow`.
    pub sector_flow: Option<Value>,
}

/// The market read's facts of `market`'s `session` from the desk's models and the session's setups.
///
/// # Errors
///
/// None so far; a model the desk did not answer is a missing input.
pub fn market(
    market: MarketId,
    session: chrono::NaiveDate,
    models: &DeskModels,
    setups: &[(String, usize)],
    now_us: i64,
) -> Result<Facts, String> {
    let as_of_ns = now_us.saturating_mul(1_000);
    let mut items = Items::new(as_of_ns);
    let mut missing = Vec::new();
    match &models.direction {
        Some(direction) => direction_items(&mut items, direction, market),
        None => missing.push("market_direction: 데스크가 답하지 않음".to_owned()),
    }
    match &models.sector_flow {
        Some(flow) => flow_items(&mut items, flow, market),
        None => missing.push("sector_flow: 데스크가 답하지 않음".to_owned()),
    }
    for (code, count) in setups {
        items.text(
            format!("SETUP-{code}"),
            "setups",
            format!("오늘 후보 셋업 {code} (후보 {count}개)"),
            setup_name(code),
            "러너 후보 행 (candidate_day)",
        );
    }
    let head = format!(
        "{MARKET_BUNDLE} · {} · 세션 {session} · 기준 {}",
        market.code(),
        rfc3339_ns(as_of_ns)
    );
    finish(
        MARKET_BUNDLE,
        head,
        items,
        Vec::new(),
        missing,
        None,
        Vec::new(),
    )
}

fn date_at(date: Option<&str>) -> Option<String> {
    date.filter(|d| d.len() == 10)
        .map(|d| format!("{d}T00:00:00Z"))
}

fn direction_items(items: &mut Items, direction: &Value, market: MarketId) {
    let data = direction.get("data").unwrap_or(direction);
    for m in data["markets"].as_array().into_iter().flatten() {
        if m["market"].as_str() != Some(market.code()) {
            continue;
        }
        for e in m["evidence"].as_array().into_iter().flatten() {
            let Some(key) = e["key"].as_str() else {
                continue;
            };
            let label = e["label"].as_str().unwrap_or(key);
            let source = e["source"].as_str().unwrap_or("데스크 시장 방향");
            let at = date_at(e["as_of"].as_str());
            let unit = match e["unit"].as_str() {
                Some("PCT") => Some((Unit::Pct, 1)),
                Some("PCT_POINT") => Some((Unit::Pp, 2)),
                Some("RATIO") => Some((Unit::Multiple, 2)),
                _ => None,
            };
            match (unit, e["value"].as_f64()) {
                (Some((unit, decimals)), Some(value)) => items.number(
                    format!("MKT-{key}"),
                    "direction",
                    label.into(),
                    value,
                    unit,
                    decimals,
                    source,
                    at.clone(),
                ),
                (None, Some(value)) => items.plain(
                    format!("MKT-{key}"),
                    "direction",
                    format!("{label} (값)"),
                    value,
                    2,
                    source,
                    at.clone(),
                ),
                _ => {}
            }
            if let Some(p) = e["percentile"].as_f64() {
                items.number(
                    format!("MKT-{key}-PCTL"),
                    "direction",
                    format!("{label} — 1년 안 백분위 (낮을수록 드묾)"),
                    p,
                    Unit::Pct,
                    1,
                    source,
                    at.clone(),
                );
            }
            if let Some(band) = e["band"].as_str() {
                items.text(
                    format!("MKT-{key}-BAND"),
                    "direction",
                    format!(
                        "{label} — 코드 구간 판정 (규칙: {})",
                        e["how"].as_str().unwrap_or("")
                    ),
                    &format!("{band} · {}", e["meaning"].as_str().unwrap_or("")),
                    source,
                );
            }
        }
    }
    if market == MarketId::Kr {
        let o = &data["options_read"];
        if let Some(v) = o["put_call_oi"].as_f64() {
            items.number(
                "OPT-K200-PC-OI".into(),
                "options",
                "K200 월물 풋/콜 미결제 비율".into(),
                v,
                Unit::Multiple,
                2,
                "K200 옵션 체인 (options_chain.v1)",
                date_at(o["as_of"].as_str()),
            );
        }
        if let (Some(rank), Some(points)) = (
            o["put_call_oi_rank"].as_f64(),
            o["put_call_oi_points"].as_f64(),
        ) {
            items.plain(
                "OPT-K200-PC-OI-RANK".into(),
                "options",
                format!("풋/콜 미결제 비율의 최근 {points:.0}거래일 중 순위 (1 = 가장 높음)"),
                rank,
                0,
                "K200 옵션 체인 (options_chain.v1)",
                date_at(o["as_of"].as_str()),
            );
        }
        for row in data["night"].as_array().into_iter().flatten() {
            let (Some(key), Some(change)) = (row["key"].as_str(), row["change_pct"].as_f64())
            else {
                continue;
            };
            let name = row["name"].as_str().unwrap_or(key);
            items.number(
                format!("NIGHT-{key}"),
                "night",
                format!("{name} 야간 변동 ({})", row["basis"].as_str().unwrap_or("")),
                change,
                Unit::Pct,
                2,
                "야간 거래 (데스크 시장 방향)",
                None,
            );
            if let Some(p) = row["move_percentile"].as_f64() {
                items.number(
                    format!("NIGHT-{key}-SIZE"),
                    "night",
                    format!("{name} 야간 변동의 크기 — 1년 하루 변동 중 백분위"),
                    p,
                    Unit::Pct,
                    1,
                    "야간 거래 (데스크 시장 방향)",
                    None,
                );
            }
        }
    }
}

fn flow_items(items: &mut Items, flow: &Value, market: MarketId) {
    let data = flow.get("data").unwrap_or(flow);
    if market == MarketId::Kr {
        let at = date_at(data["flows"]["as_of_session"].as_str());
        for board in data["flows"]["boards"].as_array().into_iter().flatten() {
            let name = board["board"].as_str().unwrap_or("?");
            for (key, label) in [
                ("foreign_cum5_krw", "외국인 5거래일 순매수"),
                ("foreign_cum20_krw", "외국인 20거래일 순매수"),
                ("institution_cum5_krw", "기관 5거래일 순매수"),
                ("institution_cum20_krw", "기관 20거래일 순매수"),
            ] {
                if let Some(v) = board[key].as_f64() {
                    items.number(
                        format!("FLOW-{name}-{}", key.to_uppercase()),
                        "flows",
                        format!("{name} {label}"),
                        v,
                        Unit::Krw,
                        0,
                        "KIS 투자자별 매매 (데스크 수급)",
                        at.clone(),
                    );
                }
            }
        }
        let mut sectors: Vec<&Value> = data["sector_flows"]["sectors"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|s| s["total_net"].as_f64().is_some())
            .collect();
        sectors.sort_by(|a, b| {
            b["total_net"]
                .as_f64()
                .unwrap_or(0.0)
                .total_cmp(&a["total_net"].as_f64().unwrap_or(0.0))
        });
        let at = date_at(data["sector_flows"]["data_date"].as_str());
        let n = sectors.len();
        for (rank, s) in sectors.iter().enumerate() {
            if rank >= 5 && rank + 5 < n {
                continue;
            }
            let (Some(name), Some(v)) = (s["sector"].as_str(), s["total_net"].as_f64()) else {
                continue;
            };
            items.number(
                format!("SECFLOW-{}", s["sector_code"].as_str().unwrap_or(name)),
                "sector_flows",
                format!(
                    "업종 {name}({}) 외국인+기관 순매수 — 순위 {}/{n}",
                    s["board"].as_str().unwrap_or(""),
                    rank + 1
                ),
                v,
                Unit::Krw,
                0,
                "KIS 업종별 투자자 매매 (데스크 수급)",
                at.clone(),
            );
        }
    } else {
        let daily = &data["us_sectors"]["daily"];
        for row in daily["rows"].as_array().into_iter().flatten() {
            let (Some(symbol), Some(change)) = (row["symbol"].as_str(), row["change_pct"].as_f64())
            else {
                continue;
            };
            items.number(
                format!("USSEC-{symbol}"),
                "sectors",
                format!(
                    "미국 섹터 ETF {symbol} ({}) 하루 등락",
                    row["label"].as_str().unwrap_or("")
                ),
                change,
                Unit::Pct,
                2,
                "미국 섹터 ETF (데스크 섹터)",
                None,
            );
        }
    }
}

// ── the PM pass ──────────────────────────────────────────────────────────────

/// One final candidate as the PM pass reads it.
#[derive(Clone, Debug)]
pub struct Final {
    /// The symbol.
    pub symbol: String,
    /// The setup.
    pub setup: String,
    /// The name, when the facts stated one.
    pub name: String,
    /// The candidate review's own rank.
    pub rank: i64,
    /// Its confidence.
    pub confidence: String,
    /// Its one line.
    pub one_line: String,
    /// Its first thesis sentence.
    pub thesis: String,
    /// Its first bear-case sentence.
    pub bear: String,
    /// The card score, ppm.
    pub score_ppm: i64,
    /// The stock grade.
    pub stock_grade: String,
    /// The sector words the facts stated (`MKT-RS-SECTOR-*` label), when any.
    pub sector: String,
}

/// The PM pass's facts: the session's final candidates side by side.
///
/// # Errors
///
/// As [`finish`].
pub fn pm(
    market: MarketId,
    session: chrono::NaiveDate,
    finals: &[Final],
    now_us: i64,
) -> Result<Facts, String> {
    let as_of_ns = now_us.saturating_mul(1_000);
    let mut items = Items::new(as_of_ns);
    let src = "같은 배치의 후보 검수";
    for f in finals {
        let key = format!("PM-{}-{}", f.symbol, f.setup);
        let who = format!("{} {} ({})", f.symbol, f.name, setup_name(&f.setup));
        items.text(
            format!("{key}-LINE"),
            "finals",
            format!("{who} 한 줄"),
            &f.one_line,
            src,
        );
        items.text(
            format!("{key}-THESIS"),
            "finals",
            format!("{who} 논거"),
            &f.thesis,
            src,
        );
        items.text(
            format!("{key}-BEAR"),
            "finals",
            format!("{who} 반대 논거"),
            &f.bear,
            src,
        );
        items.text(
            format!("{key}-CONF"),
            "finals",
            format!("{who} 확신도 · 검수 순위"),
            &format!("{} · {}", f.confidence, f.rank),
            src,
        );
        items.text(
            format!("{key}-GRADE"),
            "finals",
            format!("{who} 종목 등급"),
            &f.stock_grade,
            src,
        );
        items.number(
            format!("{key}-SCORE"),
            "finals",
            format!("{who} 셋업 카드 점수 (100점 만점의 %)"),
            f.score_ppm as f64 / 10_000.0,
            Unit::Pct,
            1,
            src,
            None,
        );
        if !f.sector.is_empty() {
            items.text(
                format!("{key}-SECTOR"),
                "finals",
                format!("{who} 업종"),
                &f.sector,
                src,
            );
        }
    }
    let head = format!(
        "ai_pm_bundle.v1 · {} · 세션 {session} · 최종 후보 {}개 · 기준 {}",
        market.code(),
        finals.len(),
        rfc3339_ns(as_of_ns)
    );
    finish(
        "ai_pm_bundle.v1",
        head,
        items,
        Vec::new(),
        Vec::new(),
        None,
        Vec::new(),
    )
}

// ── rendering ────────────────────────────────────────────────────────────────

fn finish_core(schema: &'static str, head: String, core: Core) -> Result<Facts, String> {
    finish(
        schema,
        head,
        core.items,
        core.menu,
        core.missing,
        core.atr,
        core.closes,
    )
}

fn finish(
    schema: &'static str,
    head: String,
    items: Items,
    menu: Vec<MenuItem>,
    mut missing: Vec<String>,
    atr: Option<f64>,
    closes: Vec<(String, f64)>,
) -> Result<Facts, String> {
    if !items.repeated.is_empty() {
        missing.push(format!(
            "evidence: 같은 근거 id 가 두 번 — 첫 항목만 둠 ({})",
            items.repeated.join(", ")
        ));
    }
    let mut body = String::new();
    let mut input = "";
    let _ = writeln!(
        body,
        "[근거] id | 이름 | 값 | 출처 등급 | 출처 | 알려진 시각"
    );
    for e in &items.evidence {
        if e.input != input {
            input = &e.input;
            let _ = writeln!(body, "## {}", section_title(input));
        }
        let _ = writeln!(
            body,
            "{} | {} | {} | {:?} | {} | {}",
            e.id,
            e.label,
            e.display.replace('\n', " "),
            e.grade,
            e.source,
            e.available_at.get(..10).unwrap_or(&e.available_at)
        );
    }
    if !menu.is_empty() {
        let _ = writeln!(
            body,
            "\n[레벨 메뉴] 시나리오 조정은 이 id 로만 고른다 (위에서 아래로 가격이 낮아짐)"
        );
        for m in &menu {
            let _ = writeln!(body, "{} | {} | {}", m.id, m.kind, m.label);
        }
    }
    if !missing.is_empty() {
        let _ = writeln!(body, "\n[읽지 못한 입력] (모르는 칸 — 지어내지 않는다)");
        for m in &missing {
            let _ = writeln!(body, "- {m}");
        }
    }
    let text = format!("{head}\n\n{body}");
    let hash = hex::encode(Sha256::digest(body.as_bytes()));
    let facts = Facts {
        schema,
        head,
        evidence: items.evidence,
        menu,
        missing,
        atr,
        text,
        hash,
        closes,
    };
    let json = facts.to_json();
    if let Some(key) = crate::report::insight::out_of_scope_key(&json) {
        return Err(format!(
            "AI_SCOPE_REFUSED: 사실 묶음에 범위 (a) 밖 키 {key}"
        ));
    }
    Ok(facts)
}

fn section_title(input: &str) -> &str {
    match input {
        "quote" => "시세",
        "chart" => "차트 패턴 (러너 구조 사실)",
        "flows" => "수급",
        "shorting" => "공매도·신용·외국인 한도",
        "sector" => "시장·업종 대비 상대강도",
        "calendar" => "일정",
        "profile" => "회사",
        "consensus" => "전망 (컨센서스)",
        "financials_quarterly" => "분기 실적",
        "financials_annual" => "연간 실적",
        "valuation" => "밸류에이션",
        "disclosures" => "최근 공시",
        "risk_factors" => "사업보고서 위험 요인",
        "segments" => "사업 부문",
        "dilution" => "희석·오버행",
        "news" => "뉴스",
        "trade" => "봇의 셋업·점수·시나리오",
        "price" => "가격 구조",
        "levels" => "레벨 메뉴 가격",
        "market_read" => "오늘 시장 판독",
        "direction" => "시장 방향 지표",
        "options" => "옵션",
        "night" => "야간 변동",
        "sector_flows" => "업종 수급",
        "sectors" => "섹터",
        "setups" => "오늘의 셋업",
        "finals" => "오늘의 최종 후보",
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(id: &str, input: &str, display: &str) -> Evidence {
        Evidence {
            id: id.into(),
            input: input.into(),
            label: id.into(),
            value: EvidenceValue::Number(1.0),
            unit: Unit::Count,
            decimals: Some(0),
            display: display.into(),
            grade: Grade::A,
            source: "s".into(),
            source_url: None,
            available_at: "2026-11-01T00:00:00Z".into(),
            finding_category: None,
        }
    }

    #[test]
    fn the_public_evidence_is_narrowed() {
        let mut all = vec![
            ev("Q-CLOSE", "quote", "1"),
            ev("CON-REVENUE_FY1-NOW", "consensus", "1"),
            ev("CON-REVENUE_FY1-W1", "consensus", "1"),
            ev("CON-REVENUE_FY1-CHG-M1", "consensus", "1"),
            ev("OWN-1", "ownership", "1"),
            ev("PROF-FACT-0", "profile", "1"),
            ev("PROF-FACT-4", "profile", "1"),
            ev("PROF-EXCHANGE", "profile", "1"),
        ];
        for q in ["2024Q4", "2025Q1", "2025Q2", "2025Q3", "2025Q4"] {
            all.push(ev(&format!("FIN-{q}-REVENUE"), "financials_quarterly", "1"));
        }
        for (i, day) in [
            "2026-10-01",
            "2026-10-02",
            "2026-10-03",
            "2026-10-04",
            "2026-10-05",
            "2026-10-06",
            "2026-10-07",
            "2026-10-08",
            "2026-10-09",
        ]
        .iter()
        .enumerate()
        {
            all.push(ev(&format!("DISC-R{i}-FILED_ON"), "disclosures", day));
            all.push(ev(&format!("DISC-R{i}-TITLE"), "disclosures", "t"));
        }
        let kept: BTreeSet<String> = public_evidence(all).into_iter().map(|e| e.id).collect();
        for id in [
            "Q-CLOSE",
            "CON-REVENUE_FY1-NOW",
            "CON-REVENUE_FY1-CHG-M1",
            "PROF-FACT-0",
            "PROF-EXCHANGE",
            "FIN-2025Q4-REVENUE",
            "FIN-2025Q1-REVENUE",
            "DISC-R8-TITLE",
            "DISC-R1-TITLE",
        ] {
            assert!(kept.contains(id), "{id} kept: {kept:?}");
        }
        for id in [
            "CON-REVENUE_FY1-W1",
            "OWN-1",
            "PROF-FACT-4",
            "FIN-2024Q4-REVENUE",
            "DISC-R0-TITLE",
            "DISC-R0-FILED_ON",
        ] {
            assert!(!kept.contains(id), "{id} dropped: {kept:?}");
        }
    }

    #[test]
    fn the_menu_is_priced_high_to_low_from_the_chart_and_the_scenario() {
        let overlays = json!({
            "ma": [{"window": 5, "last": 101.0}, {"window": 20, "last": 103.0},
                   {"window": 60, "last": 99.0}],
            "zones": {"atr": 2.0, "as_of_close": "100",
                      "supports": [{"lo": "95", "hi": "96", "state": "ACTIVE", "strength": 3, "touches": 2}],
                      "resistances": [{"lo": "108", "hi": "110", "state": "FLIPPED", "strength": 6, "touches": 9}]},
            "swings": {"support": "94", "resistance": "112"}
        });
        let scenario = json!({"coordinates": {
            "entry": {"raw": 98, "scale": 0}, "stop": {"raw": 93, "scale": 0},
            "structure_floor": {"raw": 95, "scale": 0}, "target": null}});
        let menu = level_menu(&overlays, &scenario, Some(100.0), Some(2.0), Unit::Krw, 0);
        assert_eq!(menu[0].id, "L01");
        assert!(menu.windows(2).all(|w| w[0].price >= w[1].price));
        let kinds: BTreeSet<&str> = menu.iter().map(|m| m.kind).collect();
        for kind in [
            "SUPPORT_BAND",
            "RESISTANCE_BAND",
            "SWING_LOW",
            "SWING_HIGH",
            "MA20",
            "MA60",
            "ATR_MULTIPLE",
            "SETUP_ENTRY",
            "SETUP_STOP",
            "SETUP_INVALIDATION",
        ] {
            assert!(kinds.contains(kind), "{kind}: {menu:#?}");
        }
        // MA5 is not a level; a support band is picked at its top, a resistance at its bottom.
        assert!(!menu.iter().any(|m| m.label.starts_with("5일")));
        assert_eq!(
            menu.iter()
                .find(|m| m.kind == "SUPPORT_BAND")
                .map(|m| m.price),
            Some(96.0)
        );
        assert_eq!(
            menu.iter()
                .find(|m| m.kind == "RESISTANCE_BAND")
                .map(|m| m.price),
            Some(108.0)
        );
        assert!(
            menu.iter()
                .any(|m| m.label == "진입가 − 1.5 ATR" && (m.price - 95.0).abs() < 1e-9)
        );
    }

    #[test]
    fn market_facts_read_the_desk_models_and_say_what_is_missing() {
        let direction = json!({"data": {"markets": [{"market": "KR", "evidence": [
            {"key": "KR_VKOSPI", "label": "변동성 · VKOSPI", "unit": "INDEX", "value": 51.42,
             "percentile": 49.0, "band": "보통", "meaning": "1년 중 49%", "how": "h",
             "source": "KRX", "as_of": "2026-10-29"}]}],
            "options_read": {"put_call_oi": 1.18, "put_call_oi_rank": 13, "put_call_oi_points": 13,
                             "as_of": "2026-10-30"},
            "night": []}});
        let models = DeskModels {
            direction: Some(direction),
            sector_flow: None,
        };
        let facts = market(
            MarketId::Kr,
            chrono::NaiveDate::from_ymd_opt(2026, 11, 2).expect("d"),
            &models,
            &[("PB_PULL".to_owned(), 4)],
            1_761_955_200_000_000,
        )
        .expect("facts");
        let reg = facts.registry();
        assert_eq!(reg["MKT-KR_VKOSPI"].display, "51.42");
        assert_eq!(reg["MKT-KR_VKOSPI-PCTL"].number(), Some(49.0));
        assert_eq!(reg["OPT-K200-PC-OI"].number(), Some(1.18));
        assert!(reg.contains_key("SETUP-PB_PULL"));
        assert_eq!(facts.missing.len(), 1);
        assert!(facts.text.contains("[읽지 못한 입력]"));
        assert_eq!(facts.hash.len(), 64);
    }
}
