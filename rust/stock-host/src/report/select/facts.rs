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
//! | the grade's news `GN-` (2026-11-03) | US: the stock grade's news item read at the bundle's as-of — the recent three days' 호재 · 악재 · 중립 headline counts, the days counted, and the newest 15 headlines with each one's tone and its terms; KR: none — a missing line (Naver terms K1 §2.3 bar AI input); no row read or a window not counted is a missing line with its cause | `company_news.v1` through `stock_analysis::grade_inputs::us_grade_news` (the story run's own count) |
//! | NXT pre-market `TRD-NXT-PRE-` (KR, OVERHAUL-1103 D10) | the session's NXT pre-market as the collector wrote it up to the bundle's as-of: the last traded minute's close against the session before's D1 close (%), and the minutes and shares traded; none traded or none collected is a missing line with its cause. The AI may only narrow on it; the planner's own pre-open read (`runner/resting/pre_open.rs`) decides the order | `bars_nxt` (KIS `NX` minutes — the seated candidates' and the lots', from 08:00) |
//! | trade | the setup, the strategies, the card's grade · score · story · playbook · its known indicators, the stock grade, its story score and its coverage (`TRD-STOCK-COVERAGE`: the items used, the items missing with their cause, the deciding source), the scenario's `E` · `X` · `H` · target · wait · expiry and the numbers the code derives from them (risk %, `X` room in ATR, the close's distance to `E`) | the runner's `candidate_day` row ([`super::candidates`]) |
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
//! cash, order or account id — [`crate::report::insight::out_of_scope`] is checked over the
//! facts before any call: their keys, and each fact's `label` and `input` for an account word
//! (보유수량 · 평단 · 평가손익 · 예수금 · 주문가능 · 계좌, `avg_price` · `qty` · `pnl` · `account` · `eval`).
//!
//! # The market ([`market`])
//!
//! The desk's own materialized models, read over its local HTTP API (GET only, [`DESK_MODELS`]),
//! each fact named with its date (or quote time) and `지연` where the desk judged it stale:
//!
//! | id | what | KR | US | from |
//! |---|---|---|---|---|
//! | `MKT-<key>` (`-PCTL` · `-BAND`) | the market direction's evidence — VKOSPI (the live close when it is the newer, as the desk's tile) · put/call volume 5-day · KOSPI trend (value = the benchmark's last completed close) · advancers 5-day; S&P 500 trend · VIX · the dollar 20-point change · the 10-year 20-point change — each with its 1-year percentile and rule band | own + the last US session's | own | `ui.market_direction.v1` |
//! | `STRIP-<key>` (`-CHG`) | KOSPI · KOSDAQ · the K200 perp · USD/KRW · SPY · QQQ · DIA levels and changes, VIX's change, the fear-greed gauge — status, trade date or quote time, a US row's last completed daily close | ✓ | SPY · QQQ · DIA · VIX | `ui.index_strip.v1` |
//! | `NIGHT-<key>` (`-SIZE`) | the night moves; the night future's with its session state (마감 · 진행 중 and the US regular hours by the clock) and query time | ✓ | | the direction's `night[]` + the strip's `KR_NIGHT_FUTURES` |
//! | `OPT-K200-…` | the all-months put/call of open interest and its rank, the all-months put/call of volume, the 코스피 200 close, the front month's two ratios, at-the-money strike and IV pair, largest call and put open-interest strikes with their contracts, the first two months' last trading day and sessions left — every label with the option session (the chain loads the next morning) | ✓ | | the direction's `options_read` + `ui.macro_panel.v1` `k200_options` |
//! | `MACRO-<id>` (`-CHG`) | rates (KR 국고 3·10년 · 회사채; US 2·10년 · 2–10), the dollar and currencies (not USD/KRW — the strip's), WTI · Brent; KR also the US sector ETFs' day and the KR industry indexes' top and bottom five | ✓ | US rates · currencies · oil | `ui.macro_panel.v1` |
//! | `FLOW-…` · `SECFLOW-…` · `USSEC-…` | the KR investors' 5 / 20-session flows of each board and the sector flows' top and bottom five; the US sector ETFs' day | KR | US | `/api/v1/sector-flow` |
//! | `CAL-<market>-<code>-<MMDD>` (`-PREV` · `-ACTUAL` · `-EXP`) | the session week's indicator rows (Monday–Sunday): time, name, importance, released or not, the previous value or why there is none, the expectation | every market's, KST | US, ET | `ui.calendar.v1` |
//! | `SETUP-<code>` | the session's setups with their Korean names | ✓ | ✓ | the candidate rows |
//!
//! A model the desk does not answer, a row or a cell without a value, is a missing line with its
//! reason (`[읽지 못한 입력]`), never a guess or a 0 — a semiconductor index the macro panel does not
//! hold among them, with the panel's own reason.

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
pub const FACTS_REVISION: &str = "ai-facts.2026-11-04.4";

/// OVERHAUL-1103 O-17: the earnings block's id prefix (`ERN-`).
pub const EARNINGS_ID_PREFIX: &str = "ERN-";
/// The earnings block's window line (its value starts [`EARNINGS_IN_WINDOW`] when the next
/// announced event reacts in the window).
pub const EARNINGS_WINDOW_ID: &str = "ERN-WINDOW";
/// The window line's words of an event in the window.
pub const EARNINGS_IN_WINDOW: &str = "창 안";
/// The earnings block's source.
const EARNINGS_SOURCE: &str = "earnings_events.v1 (Finnhub 일정·컨센서스 / DART IR·잠정실적 공시 / 정기보고서 패턴 / 8-K 2.02 · 일봉 반응)";

/// Whether `facts` state an earnings event reacting in the window (the checker then requires the
/// answer's `earnings_view`, `super::answer`).
#[must_use]
pub fn earnings_in_window(facts: &Facts) -> bool {
    facts
        .evidence
        .iter()
        .any(|e| e.id == EARNINGS_WINDOW_ID && e.display.starts_with(EARNINGS_IN_WINDOW))
}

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

    /// An index level (an index, VKOSPI · VIX, a strike, a currency): its number as grouped text
    /// with its decimals stated (`5,730.74`, `decimals = Some(2)`) — the checker reads a bare
    /// number of a sentence citing it as a claim of this level (`answer` `INDEX_LEVEL_MISMATCH`).
    #[allow(clippy::too_many_arguments)]
    fn level(
        &mut self,
        id: String,
        input: &str,
        label: String,
        value: f64,
        decimals: u32,
        source: &str,
        available_at: Option<String>,
    ) {
        if !value.is_finite() {
            return;
        }
        let shown = grouped(value, decimals);
        self.push(Evidence {
            id,
            input: input.to_owned(),
            label,
            value: EvidenceValue::Text(shown.clone()),
            unit: Unit::Text,
            decimals: Some(decimals),
            display: shown,
            grade: Grade::A,
            source: source.to_owned(),
            source_url: None,
            available_at: available_at.unwrap_or_else(|| self.as_of.clone()),
            finding_category: None,
        });
    }

    /// A number in `unit` shown as `display`, unrounded (USD/KRW `1,334.30원` — [`Items::number`]
    /// rounds won to the won).
    #[allow(clippy::too_many_arguments)]
    fn exact(
        &mut self,
        id: String,
        input: &str,
        label: String,
        value: f64,
        unit: Unit,
        decimals: u32,
        display: String,
        source: &str,
        available_at: Option<String>,
    ) {
        if !value.is_finite() {
            return;
        }
        self.push(Evidence {
            id,
            input: input.to_owned(),
            label,
            value: EvidenceValue::Number(value),
            unit,
            decimals: Some(decimals),
            display,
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

/// The company report's inputs no item of which [`keep`] takes (DESK-1101-RUN L-7, R-11 Part C):
/// the facts state neither their evidence nor their missing line — a line naming an input the
/// model is never shown read as a hole in what it was shown. `statements` is not among them: its
/// evidence is the `financials_*` items, kept.
const NOT_CARRIED: [&str; 6] = [
    "dividends",
    "nport",
    "ownership",
    "peers",
    "relations",
    "valuation_history",
];

/// Missing causes that say an input does not exist for the market at all — no hole in what the
/// model is shown: the US has no bond dilution ledger (`dilution.v1` is KR's; every US review of
/// 11-02 carried the line).
const NOT_APPLICABLE_CAUSES: [&str; 1] = ["DILUTION_LEDGER_NOT_PRODUCED"];

/// Whether a report input's missing state is a line of the facts ([`NOT_CARRIED`],
/// [`NOT_APPLICABLE_CAUSES`]).
fn states_missing(input: &stock_analysis::report::contract::InputState) -> bool {
    input.status != "OK"
        && !NOT_CARRIED.contains(&input.id.as_str())
        && !input
            .cause
            .as_ref()
            .is_some_and(|c| NOT_APPLICABLE_CAUSES.contains(&c.code.as_str()))
}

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
/// it holds one — its trade block and its scenario's levels in the menu; `None` = neither;
/// `budget` = the run's assembly budget of a US document the lake does not store.
#[allow(clippy::too_many_arguments)]
fn core(
    root: &Path,
    runtime: &RuntimeConfig,
    reads: &InstrumentReads,
    market: MarketId,
    symbol: &str,
    trade: Option<&Candidate>,
    now_us: i64,
    budget: &bundle::sources::AssembleBudget,
) -> Result<Core, String> {
    let as_of_ns = now_us.saturating_mul(1_000);
    let (report, assembly) =
        bundle::build_assembling(root, market.code(), symbol, now_us, Some(runtime), budget)?;
    // A US document assembled at bundle time: its wall clock logged per name (the measurement
    // of 11-04's US run), and a name left without it says why.
    if assembly != bundle::sources::Assembly::NotAsked {
        super::log(json!({"event": "AI_FACTS_ASSEMBLE", "symbol": symbol,
                          "outcome": assembly.code(), "ms": assembly.ms(),
                          "budget_left_ms": budget.left_ms()}));
    }
    let mut items = Items::new(as_of_ns);
    let mut missing: Vec<String> = report
        .inputs
        .iter()
        .filter(|i| states_missing(i))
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
    if let Some((code, why)) = assembly.missing() {
        missing.push(format!("deep_document: {code} {why}"));
    }
    for e in public_evidence(report.evidence) {
        items.push(e);
    }
    grade_news_items(&mut items, &mut missing, root, market, symbol, as_of_ns);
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

/// The source of the grade's news facts (`GN-`).
const GRADE_NEWS_SOURCE: &str = "company_news.v1 Finnhub — 종목 등급 뉴스 어조 항목과 같은 읽기";

/// The news the stock grade's news item reads, at the bundle's as-of (module doc, `GN-`; 정민님
/// 2026-11-03): US only — the recent window's tone counts and its newest headlines, each with its
/// tone (`stock_analysis::grade_inputs::us_grade_news`). KR's news (Naver) may not be an AI input
/// (terms K1 §2.3) — a missing line says so. A window not counted, or no row read, is a missing
/// line with its cause, never an empty section.
fn grade_news_items(
    items: &mut Items,
    missing: &mut Vec<String>,
    root: &Path,
    market: MarketId,
    symbol: &str,
    as_of_ns: i64,
) {
    use stock_analysis::grade_inputs::us_grade_news;
    use stock_analysis::news_tone::Tone;
    if market == MarketId::Kr {
        missing.push(
            "grade_news: NOT_AN_AI_INPUT 국장 뉴스(네이버 검색 수집분)는 약관(K1 §2.3)상 AI 입력 금지 — 제목·어조 수를 넣지 않음"
                .into(),
        );
        return;
    }
    let lake = root.join("data").join(stock_analysis::ANALYSIS_LAKE);
    let news = match us_grade_news(&lake, symbol, as_of_ns) {
        Ok(news) => news,
        Err(error) => {
            missing.push(format!(
                "grade_news: GRADE_NEWS_UNREADABLE 뉴스 수집분(company_news.v1)을 읽지 못함 — {error}"
            ));
            return;
        }
    };
    if news.rows == 0 {
        missing.push(
            "grade_news: NEWS_NOT_COLLECTED 이 종목의 Finnhub 뉴스 수집 행이 없음 — 수집 대상 밖이거나 아직 수집 전"
                .into(),
        );
        return;
    }
    let day = stock_analysis::time::date_label;
    let tone_word = |tone: Tone| match tone {
        Tone::Good => "호재",
        Tone::Bad => "악재",
        Tone::Neutral => "중립",
    };
    match (news.tone.recent, news.tone.as_of) {
        (Ok(counts), Some(newest)) => {
            items.text(
                "GN-WINDOW".into(),
                "grade_news",
                "등급 뉴스 어조가 세는 기간".into(),
                &format!(
                    "{} ~ {} (뉴욕 날짜, 최신 수집일 {} 전 3일)",
                    day(newest - stock_analysis::story_inputs::NEWS_RECENT_DAYS),
                    day(newest - 1),
                    day(newest)
                ),
                GRADE_NEWS_SOURCE,
            );
            for (id, label, n) in [
                ("GN-GOOD-3D", "최근 3일 호재 제목 수", counts.good),
                ("GN-BAD-3D", "최근 3일 악재 제목 수", counts.bad),
                ("GN-NEUTRAL-3D", "최근 3일 중립 제목 수", counts.neutral),
            ] {
                items.plain(
                    id.into(),
                    "grade_news",
                    label.into(),
                    n as f64,
                    0,
                    GRADE_NEWS_SOURCE,
                    None,
                );
            }
            items.text(
                "GN-TONE".into(),
                "grade_news",
                "최근 3일 제목 어조 (호재 수와 악재 수 비교 — 등급 뉴스 항목의 방향)".into(),
                match counts.tone() {
                    Tone::Good => "호재 우세",
                    Tone::Bad => "악재 우세",
                    Tone::Neutral => "같음 (또는 제목 없음)",
                },
                GRADE_NEWS_SOURCE,
            );
        }
        (Err(cause), _) => missing.push(format!(
            "grade_news: {} 최근 3일 뉴스 어조 수를 셀 수 없음 — 등급의 뉴스 항목도 비어 있음",
            cause.name()
        )),
        (Ok(_), None) => missing.push(
            "grade_news: NOT_IN_COVERAGE 최근 3일 뉴스 어조 수를 셀 수 없음 — 완전한 수집일 없음"
                .into(),
        ),
    }
    for (i, h) in news.headlines.iter().enumerate() {
        let terms = h.terms.join(" · ");
        let with_terms = format!(
            "뉴스 제목 ({} 뉴욕, {} — {terms})",
            day(h.day),
            tone_word(h.tone)
        );
        // A term never puts an account word into a label (scope (a) refuses the whole bundle).
        let label =
            if terms.is_empty() || crate::report::insight::account_word(&with_terms).is_some() {
                format!("뉴스 제목 ({} 뉴욕, {})", day(h.day), tone_word(h.tone))
            } else {
                with_terms
            };
        let shown = h.title.replace(['\n', '|'], " ");
        items.push(Evidence {
            id: format!("GN-{:02}", i + 1),
            input: "grade_news".to_owned(),
            label,
            value: EvidenceValue::Text(shown.clone()),
            unit: Unit::Text,
            decimals: None,
            display: shown,
            grade: Grade::B,
            source: format!(
                "{} (Finnhub)",
                h.source.as_deref().unwrap_or("발행처 미기재")
            ),
            source_url: h.url.clone(),
            available_at: rfc3339_ns(h.published_ns),
            finding_category: None,
        });
    }
    if news.in_window > news.headlines.len() {
        items.text(
            "GN-SHOWN".into(),
            "grade_news",
            "보인 제목".into(),
            &format!(
                "최근 3일 제목 {}건 중 최신 {}건",
                news.in_window,
                news.headlines.len()
            ),
            GRADE_NEWS_SOURCE,
        );
    }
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

/// The source of the NXT pre-market facts (`TRD-NXT-PRE-`).
const NXT_PRE_SOURCE: &str = "bars_nxt — KIS NX 분봉(수집기, 장전 08:00–08:50)";

/// OVERHAUL-1103 D10 (module doc, `TRD-NXT-PRE-`): a KR candidate's NXT pre-market of its session as
/// the collector wrote it (`bars_nxt`), up to `as_of_ns` — each minute that ended and was received
/// by then, its highest revision: the last traded minute's close against the session before's D1
/// close (`closes`, the chart's), and the minutes and shares traded. None traded, none collected or
/// no close is a missing line with its cause, never a 0.
fn nxt_pre_items(
    items: &mut Items,
    missing: &mut Vec<String>,
    reads: &InstrumentReads,
    cand: &Candidate,
    closes: &[(String, f64)],
    as_of_ns: i64,
) {
    const MINUTE_NS: i64 = 60_000_000_000;
    let tz = stock_data::calendar::market_tz(MarketId::Kr);
    let at = |hour: u32, minute: u32| {
        use chrono::TimeZone;
        cand.session
            .and_hms_opt(hour, minute, 0)
            .and_then(|local| tz.from_local_datetime(&local).single())
            .and_then(|instant| instant.timestamp_nanos_opt())
    };
    let (Some(open), Some(close_of_window)) = (at(8, 0), at(8, 50)) else {
        missing.push("NXT 장전: 세션 시각을 계산하지 못함".to_owned());
        return;
    };
    let lake = chart::lake_root(reads.root());
    let dir = lake
        .join(stock_stream::nxt::NXT_DATASET)
        .join("market=KR")
        .join("tf=M1")
        .join(format!("date={}", cand.session));
    let mut buckets: Vec<String> = match std::fs::read_dir(&dir) {
        Ok(entries) => entries
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|name| name.starts_with("bucket="))
            .collect(),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            missing.push(format!(
                "NXT 장전: {} 세션의 NXT 분봉이 수집되지 않음",
                cand.session
            ));
            return;
        }
        Err(error) => {
            missing.push(format!("NXT 장전: {}: {error}", dir.display()));
            return;
        }
    };
    buckets.sort();
    // Start → (revision, close, volume): the highest revision knowable at the as-of.
    let mut minutes: BTreeMap<i64, (u32, f64, i64)> = BTreeMap::new();
    for bucket in buckets {
        let partition = format!("market=KR/tf=M1/date={}/{bucket}", cand.session);
        match stock_stream::pipeline::read_committed_bars_in_one(
            &lake,
            stock_stream::nxt::NXT_DATASET,
            &partition,
            2_000_000,
            &cand.symbol,
        ) {
            Ok(Some(committed)) => {
                for row in committed.rows {
                    if row.instrument_id != cand.symbol
                        || row.ts_ns < open
                        || row.ts_ns >= close_of_window
                        || row.ts_ns.saturating_add(MINUTE_NS) > as_of_ns
                        || row.pit_available_at_ns > as_of_ns
                        || row.volume <= 0
                    {
                        continue;
                    }
                    #[allow(clippy::cast_precision_loss)]
                    let close = row.close as f64 / 10_f64.powi(i32::from(row.price_scale));
                    let held =
                        minutes
                            .entry(row.ts_ns)
                            .or_insert((row.revision, close, row.volume));
                    if row.revision >= held.0 {
                        *held = (row.revision, close, row.volume);
                    }
                }
            }
            Ok(None) => {}
            Err(error) => missing.push(format!("NXT 장전: {partition}: {error}")),
        }
    }
    let Some((&last_ns, &(_, last_close, _))) = minutes.iter().next_back() else {
        missing.push(format!(
            "NXT 장전: {} 기준 체결 있는 NXT 장전 분봉 없음",
            kst_text(chrono::DateTime::<chrono::Utc>::from_timestamp_nanos(
                as_of_ns
            ))
        ));
        return;
    };
    let first_ns = *minutes.keys().next().unwrap_or(&last_ns);
    let hm = |ns: i64| {
        chrono::DateTime::<chrono::Utc>::from_timestamp_nanos(ns)
            .with_timezone(&tz)
            .format("%H:%M")
            .to_string()
    };
    let session = cand.session.format("%Y%m%d").to_string();
    let prev = closes
        .iter()
        .rev()
        .find(|(day, _)| day.replace('-', "") < session)
        .filter(|(_, close)| *close > 0.0);
    let available = Some(rfc3339_ns(last_ns.saturating_add(MINUTE_NS)));
    match prev {
        Some((day, prev_close)) => items.number(
            "TRD-NXT-PRE-CHG".into(),
            "trade",
            format!(
                "NXT 장전 등락 — {} 마지막 체결 분 종가 {} 대 전일({day}) 종가 {}",
                hm(last_ns),
                grouped(last_close, 0),
                grouped(*prev_close, 0)
            ),
            (last_close - prev_close) / prev_close * 100.0,
            Unit::Pct,
            2,
            NXT_PRE_SOURCE,
            available.clone(),
        ),
        None => missing.push("NXT 장전 등락: 전일 종가를 읽지 못함 (D1 차트)".to_owned()),
    }
    #[allow(clippy::cast_precision_loss)]
    let count = minutes.len() as f64;
    items.number(
        "TRD-NXT-PRE-MIN".into(),
        "trade",
        format!(
            "NXT 장전 거래 분 수 (체결 있는 분, {}–{})",
            hm(first_ns),
            hm(last_ns)
        ),
        count,
        Unit::Count,
        0,
        NXT_PRE_SOURCE,
        available.clone(),
    );
    #[allow(clippy::cast_precision_loss)]
    let shares = minutes.values().map(|(_, _, volume)| volume).sum::<i64>() as f64;
    items.number(
        "TRD-NXT-PRE-VOL".into(),
        "trade",
        "NXT 장전 거래량 (주)".to_owned(),
        shares,
        Unit::Shares,
        0,
        NXT_PRE_SOURCE,
        available,
    );
}

/// OVERHAUL-1103 O-17: the candidate's earnings block from the market's earnings events file
/// (`<root>/data/state/earnings_events/<M>.json`): the next announced event (day, hour, source,
/// fiscal quarter), its first reaction session after the candidate's session and whether that is in
/// the default window (weekdays — the runner's own judgement reads the exchange calendar), the
/// EPS and revenue consensus and its change across the stored reads, and the last four quarters'
/// surprises. An unknown date is a missing line with its cause (never "no earnings"); a KR
/// estimate (the periodic-report pattern or deadline) is stated as an estimate.
fn earnings_items(items: &mut Items, missing: &mut Vec<String>, root: &Path, cand: &Candidate) {
    use chrono::Datelike;
    use stock_strategy::playbook::earnings::{
        DEFAULT_WINDOW_SESSIONS, EarningsAhead, EarningsEvent, EarningsFile, ahead, file_path,
    };
    let path = file_path(&root.join("data").join("state"), cand.market.code());
    let file = match std::fs::read_to_string(&path) {
        Ok(text) => match EarningsFile::parse(&text) {
            Ok(file) => Some(file),
            Err(error) => {
                missing.push(format!(
                    "실적 일정: {} 를 읽지 못함 — {error}",
                    path.display()
                ));
                return;
            }
        },
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => {
            missing.push(format!("실적 일정: {}: {error}", path.display()));
            return;
        }
    };
    let weekdays = |day: chrono::NaiveDate| day.weekday().num_days_from_monday() < 5;
    let read = ahead(
        file.as_ref(),
        &cand.symbol,
        cand.session,
        cand.session,
        DEFAULT_WINDOW_SESSIONS,
        &weekdays,
    );
    let row = file
        .as_ref()
        .and_then(|file| file.instruments.get(&cand.symbol));
    let read_at = row.map(|row| rfc3339_ns(row.read_at_ns));
    let next = |items: &mut Items, event: &EarningsEvent, first: Option<i64>| {
        items.text(
            "ERN-NEXT".into(),
            "earnings",
            format!(
                "다음 실적 발표 (출처 {} · {}{})",
                event.source.code(),
                event.source.ko(),
                event
                    .fiscal
                    .as_deref()
                    .map_or_else(String::new, |fiscal| format!(" · 회계 분기 {fiscal}"))
            ),
            &format!("{} {}", event.date, event.hour.ko()),
            EARNINGS_SOURCE,
        );
        #[allow(clippy::cast_precision_loss)]
        let days = (event.date - cand.session).num_days() as f64;
        items.number(
            "ERN-DAYS".into(),
            "earnings",
            "실적 발표까지 달력 일수 (세션 기준)".to_owned(),
            days,
            Unit::Days,
            0,
            EARNINGS_SOURCE,
            read_at.clone(),
        );
        if let Some(first) = first {
            #[allow(clippy::cast_precision_loss)]
            let first = first as f64;
            items.number(
                "ERN-SESSIONS".into(),
                "earnings",
                "실적 첫 반응 세션 — 이 세션(0) 뒤 몇 번째 세션 (평일 기준)".to_owned(),
                first,
                Unit::Count,
                0,
                EARNINGS_SOURCE,
                read_at.clone(),
            );
        }
        if let Some(eps) = event.eps_estimate {
            items.number(
                "ERN-EPS-EST".into(),
                "earnings",
                "이번 분기 EPS 컨센서스".to_owned(),
                eps,
                Unit::Usd,
                4,
                EARNINGS_SOURCE,
                read_at.clone(),
            );
        }
        if let Some(revenue) = event.revenue_estimate {
            items.number(
                "ERN-REV-EST".into(),
                "earnings",
                "이번 분기 매출 컨센서스".to_owned(),
                revenue,
                Unit::Usd,
                0,
                EARNINGS_SOURCE,
                read_at.clone(),
            );
        }
        if let Some(detail) = &event.detail {
            items.text(
                "ERN-NOTE".into(),
                "earnings",
                "실적 일정 원문 (공시 목적 · 보고서)".to_owned(),
                detail,
                EARNINGS_SOURCE,
            );
        }
    };
    let window = match &read {
        EarningsAhead::InWindow {
            event,
            reaction,
            stale,
            ..
        } => {
            next(items, event, Some(reaction.first));
            format!(
                "{EARNINGS_IN_WINDOW} — 첫 반응 세션이 이 세션 뒤 {DEFAULT_WINDOW_SESSIONS}세션 진입 창 안{}",
                if *stale {
                    " (일정 읽기가 오래됨)"
                } else {
                    ""
                }
            )
        }
        EarningsAhead::Clear {
            next: Some((event, first)),
        } => {
            next(items, event, *first);
            format!("창 밖 — 발표가 {DEFAULT_WINDOW_SESSIONS}세션 진입 창 뒤")
        }
        EarningsAhead::Clear { next: None } => "창 밖".to_owned(),
        EarningsAhead::Unknown { cause, estimate } => {
            missing.push(format!(
                "실적 발표일 확정 안 됨 — {cause} (실적이 없다는 뜻이 아님)"
            ));
            if let Some(estimate) = estimate {
                items.text(
                    "ERN-EST".into(),
                    "earnings",
                    format!(
                        "추정 실적 일자 (출처 {}, 반응일 아님)",
                        estimate.source.code()
                    ),
                    &format!(
                        "{} {}",
                        estimate.date,
                        estimate.detail.as_deref().unwrap_or("")
                    ),
                    EARNINGS_SOURCE,
                );
            }
            "확정 안 됨 — 발표일이 정해진 일정이 없음".to_owned()
        }
    };
    items.text(
        EARNINGS_WINDOW_ID.into(),
        "earnings",
        "실적 발표와 진입 창".to_owned(),
        &window,
        EARNINGS_SOURCE,
    );
    let Some(row) = row else {
        return;
    };
    if let (Some(first), Some(last)) = (row.revisions.first(), row.revisions.last())
        && row.revisions.len() >= 2
    {
        let change = |a: Option<f64>, b: Option<f64>| match (a, b) {
            (Some(a), Some(b)) if a.abs() > f64::EPSILON => Some((b - a) / a.abs() * 100.0),
            _ => None,
        };
        if let Some(eps) = change(first.eps_estimate, last.eps_estimate) {
            items.number(
                "ERN-EPS-REVISION".into(),
                "earnings",
                format!(
                    "EPS 컨센서스 변화 ({} → {}, 저장된 읽기 {}번)",
                    first.read_day,
                    last.read_day,
                    row.revisions.len()
                ),
                eps,
                Unit::Pct,
                2,
                EARNINGS_SOURCE,
                read_at.clone(),
            );
        }
        if let Some(revenue) = change(first.revenue_estimate, last.revenue_estimate) {
            items.number(
                "ERN-REV-REVISION".into(),
                "earnings",
                format!(
                    "매출 컨센서스 변화 ({} → {})",
                    first.read_day, last.read_day
                ),
                revenue,
                Unit::Pct,
                2,
                EARNINGS_SOURCE,
                read_at.clone(),
            );
        }
    }
    let reported_at = row.reported_at_ns.map(rfc3339_ns);
    for (i, quarter) in row.reported.iter().enumerate() {
        let Some(surprise) = quarter.surprise_pct else {
            continue;
        };
        items.number(
            format!("ERN-Q{}-SURPRISE", i + 1),
            "earnings",
            format!(
                "{} 분기 EPS 서프라이즈 (실제 {} 대 컨센서스 {})",
                quarter.period,
                quarter
                    .actual
                    .map_or_else(|| "?".to_owned(), |actual| actual.to_string()),
                quarter
                    .estimate
                    .map_or_else(|| "?".to_owned(), |estimate| estimate.to_string())
            ),
            surprise,
            Unit::Pct,
            2,
            EARNINGS_SOURCE,
            reported_at.clone(),
        );
    }
    let season = file.as_ref().map_or_else(
        || Err("SECTOR_SEASON_NOT_BUILT 실적 일정 파일 없음".to_owned()),
        |file| stock_strategy::playbook::earnings::sector_season(file, &cand.symbol),
    );
    earnings_expectation_items(items, missing, row, cand.market.code(), &read_at, season);
}

/// OVERHAUL-1103 O-17b (정민님 2026-11-04 item 3): the rule's expectation facts beside the
/// schedule, the same values the desk and the runner read
/// (`stock_strategy::playbook::earnings::rule_expectation`): the EPS consensus' 7- and 30-day
/// revision, the reported quarters' beat count and mean surprise, the past reactions in ATR with
/// the gap-down count (and the US measured chance), the 20-session move before, the rule's verdict.
/// What is not there is a missing line with its cause — never made up.
fn earnings_expectation_items(
    items: &mut Items,
    missing: &mut Vec<String>,
    row: &stock_strategy::playbook::earnings::InstrumentEarnings,
    market: &str,
    read_at: &Option<String>,
    season: Result<stock_strategy::playbook::earnings::SectorSeasonRead, String>,
) {
    use stock_strategy::playbook::earnings::{US_P_BIG_GAP_DOWN_PCT, rule_expectation};
    for days in [7_i64, 30] {
        match row.eps_revision_pct(days) {
            Some((from, pct)) => items.number(
                format!("ERN-EPS-REV-{days}D"),
                "earnings",
                format!("EPS 컨센서스 {days}일 개정 ({from} 읽기 → 최신 읽기)"),
                pct,
                Unit::Pct,
                2,
                EARNINGS_SOURCE,
                read_at.clone(),
            ),
            None if market == "US" => missing.push(format!(
                "EPS 컨센서스 {days}일 개정: {days}일 전 저장된 읽기 없음 (EARNINGS_REVISION_SHORT)"
            )),
            None => {}
        }
    }
    if let Some((beats, quarters, mean)) = row.surprise_record() {
        items.text(
            "ERN-BEAT-RECORD".into(),
            "earnings",
            "최근 분기 EPS 상회 횟수 · 평균 서프라이즈".to_owned(),
            &format!("{quarters}분기 중 상회 {beats}번 · 평균 {mean:+.2} %"),
            EARNINGS_SOURCE,
        );
    }
    if market == "KR" {
        missing.push(
            "국장 실적 컨센서스: 약관상 쓸 수 있는 원천이 없음 (KR_CONSENSUS_SOURCE_NONE) — 전년·전분기 대비로 판단"
                .to_owned(),
        );
    }
    // O-17b (정민님 11-04 "같은 업종 이번 시즌 결과"): the industry's reporters this season — a
    // fact, no gate reads it, no weight before a measurement.
    match season {
        Ok(read) => {
            items.text(
                "ERN-SECTOR-SEASON".into(),
                "earnings",
                format!(
                    "같은 업종 이번 시즌 발표 결과 (업종 {}, {}부터, 이 종목 제외 · 반응 = 발표 뒤 1~2세션 ATR · 관문 아님)",
                    read.sector, read.season_from
                ),
                &read.words(),
                EARNINGS_SOURCE,
            );
            #[allow(clippy::cast_precision_loss)]
            items.number(
                "ERN-SECTOR-REPORTED".into(),
                "earnings",
                format!("같은 업종({}) 이번 시즌 발표한 다른 종목 수", read.sector),
                read.reported as f64,
                Unit::Count,
                0,
                EARNINGS_SOURCE,
                read_at.clone(),
            );
            if let Some(mean) = read.mean_gap_atr {
                items.plain(
                    "ERN-SECTOR-MEAN-REACTION".into(),
                    "earnings",
                    format!("같은 업종({}) 이번 시즌 발표 반응 평균 (ATR 단위)", read.sector),
                    mean,
                    2,
                    EARNINGS_SOURCE,
                    read_at.clone(),
                );
            }
            if let Some((n, beats, mean)) = read.surprises {
                items.text(
                    "ERN-SECTOR-SURPRISE".into(),
                    "earnings",
                    format!("같은 업종({}) 이번 시즌 EPS 서프라이즈", read.sector),
                    &format!("{n}곳 중 상회 {beats} · 평균 {mean:+.2} %"),
                    EARNINGS_SOURCE,
                );
            } else if market == "KR" {
                missing.push(
                    "같은 업종 이번 시즌 서프라이즈: 국장 컨센서스 원천 없음 (KR_CONSENSUS_SOURCE_NONE) — 반응만"
                        .to_owned(),
                );
            }
        }
        Err(why) => missing.push(format!("같은 업종 이번 시즌 발표 결과·반응: {why}")),
    }
    match row.reaction_risk(market) {
        Some(risk) => {
            items.number(
                "ERN-GAPDOWN-4".into(),
                "earnings",
                format!(
                    "지난 실적 반응 {}번 중 −1 ATR 이하 횟수 (측정: 0·1·2·3번 → 다음 반응 −1.5 ATR 이하 {:.1}·{:.1}·{:.1}·{:.1} %, 미장 2016~ — 관문 아님)",
                    risk.measured,
                    US_P_BIG_GAP_DOWN_PCT[0],
                    US_P_BIG_GAP_DOWN_PCT[1],
                    US_P_BIG_GAP_DOWN_PCT[2],
                    US_P_BIG_GAP_DOWN_PCT[3]
                ),
                f64::from(risk.gap_downs),
                Unit::Count,
                0,
                EARNINGS_SOURCE,
                read_at.clone(),
            );
            for (i, (session, gap)) in risk.gaps.iter().enumerate() {
                items.plain(
                    format!("ERN-R{}-REACTION", i + 1),
                    "earnings",
                    format!(
                        "지난 실적 반응 {}번째 최근 ({session} 세션, ATR 단위)",
                        i + 1
                    ),
                    *gap,
                    2,
                    EARNINGS_SOURCE,
                    read_at.clone(),
                );
            }
        }
        None => missing.push(format!(
            "지난 실적 반응: {} (EARNINGS_REACTIONS_NONE)",
            row.reactions_blank.as_deref().unwrap_or("측정된 반응 없음")
        )),
    }
    match row.change_20d {
        Some((day, pct)) => items.number(
            "ERN-PRE-20D".into(),
            "earnings",
            format!("발표 전 20세션 주가 변화 ({day} 종가까지)"),
            pct,
            Unit::Pct,
            1,
            EARNINGS_SOURCE,
            read_at.clone(),
        ),
        None => missing.push(
            "발표 전 20세션 주가 변화: 일봉 부족 또는 수정주가 단절 (EARNINGS_PRE_MOVE_NONE)"
                .to_owned(),
        ),
    }
    let rule = rule_expectation(row, market);
    items.text(
        "ERN-RULE".into(),
        "earnings",
        "규칙 기대치 (지난 반응 −1 ATR 이하 2번 이상 또는 발표 전 20세션 −6 % 이하 = 약함; 11-04 측정에서 가르는 힘 없음 — 관문 아님)".to_owned(),
        &format!("{} — {}", rule.verdict_ko(), rule.reasons.join(" · ")),
        EARNINGS_SOURCE,
    );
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
    budget: &bundle::sources::AssembleBudget,
) -> Result<Facts, String> {
    let mut core = core(
        root,
        runtime,
        reads,
        cand.market,
        &cand.symbol,
        Some(cand),
        now_us,
        budget,
    )?;
    if cand.market == MarketId::Kr {
        nxt_pre_items(
            &mut core.items,
            &mut core.missing,
            reads,
            cand,
            &core.closes,
            now_us.saturating_mul(1_000),
        );
    }
    // OVERHAUL-1103 O-17: the next earnings event, its consensus and its revision, the last four
    // quarters' surprises.
    earnings_items(&mut core.items, &mut core.missing, root, cand);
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
    // The desk's insight: one name, one name's assembly budget.
    let budget = bundle::sources::AssembleBudget::one();
    let mut core = core(
        root, runtime, reads, market, symbol, ctx.trade, now_us, &budget,
    )?;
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
                Some(direction) => direction_evidence(
                    &mut core.items,
                    &mut core.missing,
                    direction,
                    market,
                    "direction",
                ),
                None => core.missing.push(models.missing("market_direction")),
            }
            if market == MarketId::Kr {
                night_items(&mut core.items, &mut core.missing, models);
                options_items(&mut core.items, &mut core.missing, models);
                if models.macro_panel.is_none() {
                    core.missing.push(format!(
                        "{} — K200 근월물·최대 미결제 행사가·만기 없음",
                        models.missing("macro_panel")
                    ));
                }
            }
            match &models.sector_flow {
                Some(flow) => flow_items(&mut core.items, &mut core.missing, flow, market),
                None => core.missing.push(models.missing("sector_flow")),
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
    coverage_item(items, cand);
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

/// `TRD-STOCK-COVERAGE`: the stock grade's basis — the known items' weight share (the card's
/// coverage), the items it used and the items missing with their cause, and which source decided
/// it — from the grade the candidate row carries (`ROW`: `candidate_day.stock_grade_json`, the
/// planner's `GradeBasis`) or the grade-fill record it fell back to (`RECORD <day>`: the record's
/// items, `PRESENT` · `FETCHED_NOW` used, `MISSING` with its cause). Without a coverage the fact
/// says why.
fn coverage_item(items: &mut Items, cand: &Candidate) {
    let src = "종목 등급 근거 (러너 판정 · 등급 보완 기록)";
    let basis = &cand.stock_grade_basis;
    let from = basis["from"].as_str().unwrap_or("");
    let strings = |v: &Value| -> Vec<String> {
        v.as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect()
    };
    let (coverage, used, missing, decided, cause) = if from == "ROW" {
        let b = &basis["basis"];
        let missing: Vec<(String, String)> = b["missing"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|m| {
                Some((
                    m["id"].as_str()?.to_owned(),
                    m["cause"].as_str().unwrap_or("사유 없음").to_owned(),
                ))
            })
            .collect();
        let session = b["story_session"]
            .as_str()
            .map(|s| format!(" · 판정 세션 {s}"))
            .unwrap_or_default();
        let decided = match b["record"].as_str() {
            Some("FILL") => format!("등급 보완 기록(FILL){session}"),
            Some("STORY_RUN") => format!("이야기 실행(STORY_RUN){session}"),
            Some(other) => format!("{other}{session}"),
            None => format!("판정 원천 없음{session}"),
        };
        (
            b["coverage_ppm"].as_i64(),
            strings(&b["used"]),
            missing,
            decided,
            b["cause"].as_str().map(str::to_owned),
        )
    } else if let Some(day) = from.strip_prefix("RECORD") {
        let mut used = Vec::new();
        let mut missing = Vec::new();
        for item in basis["items"].as_array().into_iter().flatten() {
            let Some(id) = item["item"].as_str() else {
                continue;
            };
            if item["state"].as_str() == Some("MISSING") {
                let cause = item["cause"]
                    .as_str()
                    .or_else(|| item["not_fetched"].as_str())
                    .or_else(|| item["outcome"].as_str())
                    .unwrap_or("사유 없음");
                missing.push((id.to_owned(), cause.to_owned()));
            } else {
                used.push(id.to_owned());
            }
        }
        (
            basis["coverage_ppm"].as_i64(),
            used,
            missing,
            format!("등급 보완 기록 ({})", day.trim()),
            basis["ungraded"].as_str().map(str::to_owned),
        )
    } else {
        (
            None,
            Vec::new(),
            Vec::new(),
            "판정 원천 없음".to_owned(),
            basis["cause"].as_str().map(str::to_owned),
        )
    };
    let name = |id: &str| story_item_name(id).unwrap_or(id).to_owned();
    let used_words = if used.is_empty() {
        "없음".to_owned()
    } else {
        used.iter()
            .map(|id| name(id))
            .collect::<Vec<_>>()
            .join(", ")
    };
    let missing_words = if missing.is_empty() {
        "없음".to_owned()
    } else {
        missing
            .iter()
            .map(|(id, cause)| format!("{} ({cause})", name(id)))
            .collect::<Vec<_>>()
            .join(", ")
    };
    let label = format!(
        "종목 등급 {} 근거의 반영 비중 (알려진 항목의 가중 합) — 반영 항목: {used_words} · 빠진 항목: \
         {missing_words} · 판정 원천 {decided}",
        cand.stock_grade
    );
    match coverage {
        Some(ppm) => items.number(
            "TRD-STOCK-COVERAGE".into(),
            "trade",
            label,
            ppm as f64 / 10_000.0,
            Unit::Pct,
            1,
            src,
            None,
        ),
        None => items.text(
            "TRD-STOCK-COVERAGE".into(),
            "trade",
            label,
            &format!(
                "반영 비중 없음 — {}",
                cause
                    .as_deref()
                    .unwrap_or("등급 근거가 반영 비중을 싣지 않음")
            ),
            src,
        ),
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

/// The desk's models the market facts read, `(name, path)` — the name a missing line says.
pub const DESK_MODELS: [(&str, &str); 5] = [
    ("market_direction", "/api/v1/market-direction"),
    ("sector_flow", "/api/v1/sector-flow"),
    ("index_strip", "/api/v1/index-strip"),
    ("macro_panel", "/api/v1/macro-panel"),
    ("calendar", "/api/v1/calendar"),
];

/// The desk's models a market read reads (module doc), each `None` when the desk did not answer —
/// why in [`DeskModels::unread`].
#[derive(Clone, Debug, Default)]
pub struct DeskModels {
    /// `/api/v1/market-direction` (`ui.market_direction.v1`).
    pub direction: Option<Value>,
    /// `/api/v1/sector-flow`.
    pub sector_flow: Option<Value>,
    /// `/api/v1/index-strip` (`ui.index_strip.v1`).
    pub index_strip: Option<Value>,
    /// `/api/v1/macro-panel` (`ui.macro_panel.v1`).
    pub macro_panel: Option<Value>,
    /// `/api/v1/calendar` (`ui.calendar.v1`).
    pub calendar: Option<Value>,
    /// Why a model is `None`: its [`DESK_MODELS`] name → the GET's failure.
    pub unread: BTreeMap<&'static str, String>,
    /// Not a desk model (OVERHAUL-1103 O-17b item 3): this week's earnings events of the session's
    /// S · A candidates from the market's earnings events file ([`week_earnings`]); `Err` = why it
    /// did not read; `None` = not asked (no line).
    pub week_earnings: Option<Result<Vec<WeekEarning>, String>>,
}

/// One S · A candidate's earnings event this week (the market read's `EARN-` lines).
#[derive(Clone, Debug, PartialEq)]
pub struct WeekEarning {
    /// The runner's instrument id.
    pub symbol: String,
    /// The candidate's stock grade.
    pub stock_grade: String,
    /// The event.
    pub event: stock_strategy::playbook::earnings::EarningsEvent,
    /// The past reactions' risk words, when measured.
    pub risk: Option<String>,
}

/// This week's (Monday … Sunday of `session`) earnings events of `candidates` (`(symbol, stock
/// grade)`, S · A only) in the market's earnings events file below `root` — the announced and the
/// reaction-proxy days, one a name, by date (O-17b item 3).
///
/// # Errors
///
/// The file cannot be read or does not parse (not written yet = an empty list is not claimed:
/// `Err` with why).
pub fn week_earnings(
    root: &Path,
    market: MarketId,
    session: chrono::NaiveDate,
    candidates: &[(String, String)],
) -> Result<Vec<WeekEarning>, String> {
    use chrono::Datelike;
    use stock_strategy::playbook::earnings::{EarningsFile, file_path};
    let path = file_path(&root.join("data").join("state"), market.code());
    let text = std::fs::read_to_string(&path).map_err(|error| {
        format!(
            "실적 일정 파일 {} 을 읽지 못함 — {error} (실적이 없다는 뜻이 아님)",
            path.display()
        )
    })?;
    let file = EarningsFile::parse(&text).map_err(|error| format!("실적 일정 파일: {error}"))?;
    let monday =
        session - chrono::Duration::days(i64::from(session.weekday().num_days_from_monday()));
    let sunday = monday + chrono::Duration::days(6);
    let mut out: Vec<WeekEarning> = Vec::new();
    let mut seen = BTreeSet::new();
    for (symbol, grade) in candidates {
        if !matches!(grade.as_str(), "S" | "A") || !seen.insert(symbol.clone()) {
            continue;
        }
        let Some(row) = file.instruments.get(symbol) else {
            continue;
        };
        let Some(event) = row
            .events
            .iter()
            .filter(|event| event.reacts())
            .find(|event| event.date >= monday && event.date <= sunday)
        else {
            continue;
        };
        out.push(WeekEarning {
            symbol: symbol.clone(),
            stock_grade: grade.clone(),
            event: event.clone(),
            risk: row.reaction_risk(market.code()).map(|risk| risk.words()),
        });
    }
    out.sort_by(|a, b| {
        a.event
            .date
            .cmp(&b.event.date)
            .then(a.symbol.cmp(&b.symbol))
    });
    Ok(out)
}

/// The market read's `EARN-<symbol>` lines (O-17b item 3), or `EARN-NONE`, or the missing line.
fn week_earnings_items(
    items: &mut Items,
    missing: &mut Vec<String>,
    week: Option<&Result<Vec<WeekEarning>, String>>,
) {
    let Some(week) = week else {
        return;
    };
    match week {
        Err(why) => missing.push(format!("이번 주 S·A 후보 실적: {why}")),
        Ok(rows) if rows.is_empty() => items.text(
            "EARN-NONE".into(),
            "earnings",
            "이번 주(월~일) S·A 후보의 실적 발표".to_owned(),
            "없음 — 실적 일정 파일에 이번 주 발표(확정 · 잠정실적 패턴 추정)가 있는 S·A 후보 없음",
            EARNINGS_SOURCE,
        ),
        Ok(rows) => {
            for row in rows {
                items.text(
                    format!("EARN-{}", row.symbol),
                    "earnings",
                    format!(
                        "이번 주 실적 — {} (종목 등급 {}, 출처 {}{})",
                        row.symbol,
                        row.stock_grade,
                        row.event.source.ko(),
                        if row.event.estimated {
                            " · 추정"
                        } else {
                            ""
                        }
                    ),
                    &format!(
                        "{} {}{}",
                        row.event.date,
                        row.event.hour.ko(),
                        row.risk
                            .as_deref()
                            .map_or_else(String::new, |risk| format!(" · {risk}"))
                    ),
                    EARNINGS_SOURCE,
                );
            }
        }
    }
}

impl DeskModels {
    /// The missing line of model `name`.
    fn missing(&self, name: &str) -> String {
        format!(
            "{name}: {}",
            self.unread
                .get(name)
                .map_or("데스크가 답하지 않음", String::as_str)
        )
    }
}

/// The market read's facts of `market`'s `session` from the desk's models and the session's setups
/// (module doc, "The market"): KR — the KR market direction, the last US session's, the index strip,
/// the night moves, the K200 options, rates · currencies · oil, the US sector ETFs and the KR
/// industry indexes' top and bottom five, the investors' and the sectors' flows, the week's
/// indicator calendar; US — the US market direction, the strip's US rows, rates · currencies · oil,
/// the sector ETFs' day, the week's US calendar. Every model or cell that is not there is a missing
/// line with its reason.
///
/// # Errors
///
/// As [`finish`].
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
        Some(direction) => {
            direction_evidence(&mut items, &mut missing, direction, market, "direction");
            if market == MarketId::Kr {
                direction_evidence(
                    &mut items,
                    &mut missing,
                    direction,
                    MarketId::Us,
                    "direction_us",
                );
            }
        }
        None => missing.push(models.missing("market_direction")),
    }
    match &models.index_strip {
        Some(strip) => strip_items(&mut items, &mut missing, strip, market),
        None => missing.push(models.missing("index_strip")),
    }
    if market == MarketId::Kr {
        night_items(&mut items, &mut missing, models);
        options_items(&mut items, &mut missing, models);
    }
    match &models.macro_panel {
        Some(panel) => macro_items(&mut items, &mut missing, panel, market),
        None => missing.push(models.missing("macro_panel")),
    }
    match &models.sector_flow {
        Some(flow) => flow_items(&mut items, &mut missing, flow, market),
        None => missing.push(models.missing("sector_flow")),
    }
    match &models.calendar {
        Some(calendar) => calendar_items(
            &mut items,
            &mut missing,
            calendar,
            (market, session),
            now_us,
        ),
        None => missing.push(models.missing("calendar")),
    }
    week_earnings_items(&mut items, &mut missing, models.week_earnings.as_ref());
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

/// A model's `data` (the envelope's), or the value itself.
fn data_of(model: &Value) -> &Value {
    model.get("data").unwrap_or(model)
}

/// The reason the desk gives for a blank `key` of `row` (`<key>_blank_reason`, its text), or
/// that it gave none.
fn blank_text(row: &Value, key: &str) -> String {
    let reason = &row[format!("{key}_blank_reason").as_str()];
    reason["text"]
        .as_str()
        .or_else(|| reason.as_str())
        .or_else(|| row["blank_reason"].as_str())
        .map_or_else(
            || format!("{key} 비어 있음 — 데스크가 사유를 싣지 않음"),
            str::to_owned,
        )
}

/// `label` with its as-of date, and `지연` when the desk judged the value stale (task: a stale
/// VKOSPI read as current).
fn dated(label: &str, as_of: Option<&str>, stale: Option<bool>) -> String {
    match (as_of, stale == Some(true)) {
        (Some(day), true) => format!("{label} (지연 · {day})"),
        (Some(day), false) => format!("{label} ({day})"),
        (None, _) => format!("{label} (기준일 없음)"),
    }
}

fn parse_at(text: &str) -> Option<chrono::DateTime<chrono::Utc>> {
    chrono::DateTime::parse_from_rfc3339(text)
        .ok()
        .map(|t| t.with_timezone(&chrono::Utc))
}

/// `2026-11-01 17:06 KST`.
fn kst_text(at: chrono::DateTime<chrono::Utc>) -> String {
    let kst = chrono::FixedOffset::east_opt(9 * 3600).expect("+09:00 is a valid offset");
    at.with_timezone(&kst)
        .format("%Y-%m-%d %H:%M KST")
        .to_string()
}

/// `market`'s civil date of `at`.
fn local_date(at: chrono::DateTime<chrono::Utc>, market: MarketId) -> chrono::NaiveDate {
    at.with_timezone(&stock_data::calendar::market_tz(market))
        .date_naive()
}

/// `at` in `market`'s civil time, formatted (`%H:%M ET`).
fn local_text(at: chrono::DateTime<chrono::Utc>, market: MarketId, format: &str) -> String {
    at.with_timezone(&stock_data::calendar::market_tz(market))
        .format(format)
        .to_string()
}

/// The minute of the ET day of `at`.
fn et_minute(at: chrono::DateTime<chrono::Utc>) -> u32 {
    use chrono::Timelike;
    let et = at.with_timezone(&stock_data::calendar::market_tz(MarketId::Us));
    et.hour() * 60 + et.minute()
}

/// `value` with `decimals` places, the integer part grouped (`5,730.74`).
fn grouped(value: f64, decimals: u32) -> String {
    let text = format!("{:.*}", decimals as usize, value.abs());
    let (int, frac) = text.split_once('.').unwrap_or((text.as_str(), ""));
    let mut out = String::new();
    for (i, c) in int.chars().enumerate() {
        if i > 0 && (int.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    let zero = text.chars().all(|c| c == '0' || c == '.');
    let sign = if value < 0.0 && !zero { "-" } else { "" };
    if frac.is_empty() {
        format!("{sign}{out}")
    } else {
        format!("{sign}{out}.{frac}")
    }
}

/// The direction evidence of `market` (`ui.market_direction.v1` `markets[].evidence[]`): each item's
/// value in its unit — an index level and a trend's benchmark close as a level — with its as-of
/// date and the desk's stale verdict in the name; its 1-year percentile and its rule band.
fn direction_evidence(
    items: &mut Items,
    missing: &mut Vec<String>,
    direction: &Value,
    market: MarketId,
    input: &str,
) {
    let data = data_of(direction);
    let Some(block) = data["markets"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|m| m["market"].as_str() == Some(market.code()))
    else {
        missing.push(format!(
            "market_direction {}: 시장 블록 없음",
            market.code()
        ));
        return;
    };
    for e in block["evidence"].as_array().into_iter().flatten() {
        let Some(key) = e["key"].as_str() else {
            continue;
        };
        let label = e["label"].as_str().unwrap_or(key);
        let source = e["source"].as_str().unwrap_or("데스크 시장 방향");
        let as_of = e["as_of"].as_str();
        let at = date_at(as_of);
        let head = dated(label, as_of, e["stale"].as_bool());
        let id = format!("MKT-{key}");
        match (e["unit"].as_str(), e["value"].as_f64()) {
            (_, None) => missing.push(format!(
                "market_direction {key}: {}",
                blank_text(e, "value")
            )),
            (Some("PCT"), Some(v)) => {
                items.number(id, input, head.clone(), v, Unit::Pct, 1, source, at.clone());
            }
            (Some("PCT_POINT"), Some(v)) => {
                items.number(id, input, head.clone(), v, Unit::Pp, 2, source, at.clone());
            }
            (Some("RATIO"), Some(v)) => items.number(
                id,
                input,
                head.clone(),
                v,
                Unit::Multiple,
                2,
                source,
                at.clone(),
            ),
            (Some("INDEX"), Some(v)) => items.level(
                id,
                input,
                format!("{head} — 수준"),
                v,
                2,
                source,
                at.clone(),
            ),
            (Some("WORD"), Some(v)) => items.level(
                id,
                input,
                format!("{head} — 기준 지수의 마지막 완료 종가 (추세는 구간 판정 칸)"),
                v,
                2,
                source,
                at.clone(),
            ),
            (Some("INDEX_CHANGE"), Some(v)) => items.plain(
                id,
                input,
                format!("{head} — 지수 포인트 변화"),
                v,
                2,
                source,
                at.clone(),
            ),
            (_, Some(v)) => {
                items.plain(id, input, format!("{head} (값)"), v, 2, source, at.clone())
            }
        }
        if let Some(p) = e["percentile"].as_f64() {
            items.number(
                format!("MKT-{key}-PCTL"),
                input,
                format!("{head} — 1년 안 백분위 (낮을수록 드묾)"),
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
                input,
                format!(
                    "{head} — 코드 구간 판정 (규칙: {})",
                    e["how"].as_str().unwrap_or("")
                ),
                &format!("{band} · {}", e["meaning"].as_str().unwrap_or("")),
                source,
            );
        }
    }
}

/// `옵션 세션 2026-10-30 (다음 날 아침 적재 — 장전 판독은 전 거래일 옵션)`, `지연` first when the desk
/// judged it stale.
fn option_session(session: Option<&str>, stale: bool) -> String {
    let late = if stale { "지연 · " } else { "" };
    session.map_or_else(
        || "옵션 세션 날짜 없음 — 옵션 판독에 session 칸 없음".to_owned(),
        |day| format!("{late}옵션 세션 {day} (다음 날 아침 적재 — 장전 판독은 전 거래일 옵션)"),
    )
}

/// `202611` → `2026년 11월물`.
fn month_words(month: &str) -> String {
    match (month.get(..4), month.get(4..)) {
        (Some(y), Some(m)) if m.len() == 2 => {
            format!("{y}년 {}월물", m.trim_start_matches('0'))
        }
        _ => format!("{month} 월물"),
    }
}

/// The K200 option facts (KR): the direction's option read (the all-months put/call of open
/// interest and its rank among the chain reader's sessions), then the macro panel's option block —
/// the all-months put/call of volume, the 코스피 200 close, the front month's two ratios, its
/// at-the-money strike and IV pair, its largest call and put open-interest strikes, and the first
/// two months' last trading day with the sessions left. Every label names the option session.
fn options_items(items: &mut Items, missing: &mut Vec<String>, models: &DeskModels) {
    let src = "K200 옵션 체인 (options_chain.v1 · 한국거래소 통계정보)";
    if let Some(direction) = &models.direction {
        let o = &data_of(direction)["options_read"];
        let session = o["as_of"].as_str();
        let when = option_session(session, false);
        match o["put_call_oi"].as_f64() {
            Some(v) => items.number(
                "OPT-K200-PC-OI".into(),
                "options",
                format!("K200 전 월물(정규 월물 전체 합) 풋/콜 미결제 비율 — {when}"),
                v,
                Unit::Multiple,
                2,
                src,
                date_at(session),
            ),
            None => missing.push(format!(
                "options_read put_call_oi: {}",
                blank_text(o, "put_call_oi")
            )),
        }
        if let (Some(rank), Some(points)) = (
            o["put_call_oi_rank"].as_f64(),
            o["put_call_oi_points"].as_f64(),
        ) {
            items.plain(
                "OPT-K200-PC-OI-RANK".into(),
                "options",
                format!(
                    "전 월물 풋/콜 미결제 비율의 최근 {points:.0}거래일 중 순위 (1 = 가장 높음) — {when}"
                ),
                rank,
                0,
                src,
                date_at(session),
            );
        }
    }
    let Some(panel) = &models.macro_panel else {
        return;
    };
    let k = &data_of(panel)["k200_options"];
    let Some(session) = k["session"].as_str() else {
        missing.push(format!(
            "macro_panel k200_options: {}",
            blank_text(k, "session")
        ));
        return;
    };
    let when = option_session(Some(session), k["stale"].as_bool() == Some(true));
    let at = date_at(Some(session));
    let thin = |ratio: &Value| {
        if ratio["thin_sample"].as_bool() == Some(true) {
            " · 콜 합 100계약 미만의 얇은 표본"
        } else {
            ""
        }
    };
    let ratio =
        |items: &mut Items, missing: &mut Vec<String>, id: &str, what: String, r: &Value| {
            match r["value"].as_f64() {
                Some(v) => items.number(
                    id.to_owned(),
                    "options",
                    format!("{what}{} — {when}", thin(r)),
                    v,
                    Unit::Multiple,
                    2,
                    src,
                    at.clone(),
                ),
                None => missing.push(format!("macro_panel {id}: {}", blank_text(r, "value"))),
            }
        };
    ratio(
        items,
        missing,
        "OPT-K200-PC-VOL",
        "K200 전 월물 풋/콜 거래량 비율".to_owned(),
        &k["put_call_volume"],
    );
    match k["underlying"].as_f64() {
        Some(close) => items.level(
            "OPT-K200-CLOSE".into(),
            "options",
            format!("코스피 200 종가 — {when}"),
            close,
            2,
            src,
            at.clone(),
        ),
        None => missing.push(format!(
            "macro_panel k200_options underlying: {}",
            blank_text(k, "underlying")
        )),
    }
    let expiries: Vec<&Value> = k["expiries"].as_array().into_iter().flatten().collect();
    match expiries.first() {
        None => missing.push(format!(
            "macro_panel k200_options expiries: 월물 없음 — {}",
            blank_text(k, "expiries")
        )),
        Some(near) => {
            let month = month_words(near["expiry"].as_str().unwrap_or("?"));
            ratio(
                items,
                missing,
                "OPT-K200-NEAR-PC-OI",
                format!("K200 근월물({month}) 풋/콜 미결제 비율"),
                &near["put_call_oi"],
            );
            ratio(
                items,
                missing,
                "OPT-K200-NEAR-PC-VOL",
                format!("K200 근월물({month}) 풋/콜 거래량 비율"),
                &near["put_call_volume"],
            );
            match near["atm_strike"].as_f64() {
                Some(strike) => items.level(
                    "OPT-K200-NEAR-ATM".into(),
                    "options",
                    format!("근월물({month}) 등가격 행사가 (코스피 200 종가에 가장 가까운 행사가) — {when}"),
                    strike,
                    1,
                    src,
                    at.clone(),
                ),
                None => missing.push(format!(
                    "macro_panel OPT-K200-NEAR-ATM: {}",
                    blank_text(near, "atm_strike")
                )),
            }
            for (key, id, side) in [
                ("max_oi_call", "OPT-K200-NEAR-CALL-WALL", "콜"),
                ("max_oi_put", "OPT-K200-NEAR-PUT-WALL", "풋"),
            ] {
                let wall = &near[key];
                match (wall["strike"].as_f64(), wall["open_interest"].as_f64()) {
                    (Some(strike), oi) => {
                        items.level(
                            id.to_owned(),
                            "options",
                            format!(
                                "근월물({month}) {side} 미결제약정이 가장 많은 행사가 — {when}"
                            ),
                            strike,
                            1,
                            src,
                            at.clone(),
                        );
                        if let Some(oi) = oi {
                            items.plain(
                                format!("{id}-OI"),
                                "options",
                                format!("그 행사가의 {side} 미결제약정 (계약 수) — {when}"),
                                oi,
                                0,
                                src,
                                at.clone(),
                            );
                        }
                    }
                    (None, _) => {
                        missing.push(format!("macro_panel {id}: {}", blank_text(near, key)))
                    }
                }
            }
            for (key, id, side) in [
                ("call_iv", "OPT-K200-NEAR-ATM-IV-CALL", "콜"),
                ("put_iv", "OPT-K200-NEAR-ATM-IV-PUT", "풋"),
            ] {
                match near[key].as_f64() {
                    Some(iv) => items.plain(
                        id.into(),
                        "options",
                        format!(
                            "근월물({month}) 등가격 {side} 내재변동성 (KRX 표기 그대로 — 단위는 KRX 가 밝히지 않음) — {when}"
                        ),
                        iv,
                        1,
                        src,
                        at.clone(),
                    ),
                    None => missing.push(format!("macro_panel {id}: {}", blank_text(near, key))),
                }
            }
        }
    }
    for e in expiries.iter().take(2) {
        let code = e["expiry"].as_str().unwrap_or("?");
        let month = month_words(code);
        let id = format!("OPT-K200-EXPIRY-{code}");
        let label = format!(
            "K200 {month} 최종거래일과 남은 거래일 (오늘 장이 끝나기 전이면 오늘 포함 · 최종거래일 포함)"
        );
        match (e["expiry_date"].as_str(), e["sessions_to_expiry"].as_u64()) {
            (Some(day), Some(n)) => items.text(
                id,
                "options",
                label,
                &format!("최종거래일 {day} · 남은 거래일 {n}"),
                src,
            ),
            (Some(day), None) => items.text(
                id,
                "options",
                label,
                &format!(
                    "최종거래일 {day} · 남은 거래일 없음 — {}",
                    blank_text(e, "sessions_to_expiry")
                ),
                src,
            ),
            (None, _) => missing.push(format!(
                "macro_panel {id}: {}",
                blank_text(e, "expiry_date")
            )),
        }
    }
}

/// The index strip's `key` item.
fn strip_item<'a>(strip: &'a Value, key: &str) -> Option<&'a Value> {
    data_of(strip)["items"]
        .as_array()?
        .iter()
        .find(|item| item["key"].as_str() == Some(key))
}

/// The night future's session in words, from the index strip's `KR_NIGHT_FUTURES` row
/// (`kr_night_live.night_futures` `session_state`, `observed_at_utc` — the collector's query
/// time, the source states none): `마감 — 마지막 야간 세션 값 · 조회 …`, or `진행 중 · 미장 정규장
/// 시각(09:30 ET) 전 · 조회 …`.
fn night_session_words(models: &DeskModels) -> (String, Option<String>) {
    let Some(strip) = &models.index_strip else {
        return (
            format!("세션 상태 없음 — {}", models.missing("index_strip")),
            None,
        );
    };
    let Some(item) = strip_item(strip, "KR_NIGHT_FUTURES") else {
        return (
            "세션 상태 없음 — 지수 띠에 KR_NIGHT_FUTURES 행 없음".to_owned(),
            None,
        );
    };
    let as_of = item["as_of"].as_str().map(str::to_owned);
    let at = as_of.as_deref().and_then(parse_at);
    let query = at.map_or_else(
        || format!(" · 조회 시각 없음 ({})", blank_text(item, "as_of")),
        |at| format!(" · 조회 {}", kst_text(at)),
    );
    let state = match item["session"].as_str() {
        Some("CLOSED") => "마감 — 마지막 야간 세션 값".to_owned(),
        Some("OPEN") => {
            let us = at.map_or("미장 정규장 시각 비교 못 함", |at| {
                let minute = et_minute(at);
                if minute < 9 * 60 + 30 {
                    "미장 정규장 시각(09:30 ET) 전"
                } else if minute < 16 * 60 {
                    "미장 정규장 시각(09:30–16:00 ET) 중"
                } else {
                    "미장 정규장 시각(16:00 ET) 뒤"
                }
            });
            format!("진행 중 · {us}")
        }
        Some(other) => format!("세션 상태 {other}"),
        None => format!("세션 상태 없음 — {}", blank_text(item, "session")),
    };
    let basis = item["change_basis"]
        .as_str()
        .map(|b| b.split(" — ").next().unwrap_or(b).to_owned());
    let words = match basis {
        Some(basis) => format!("{basis} · {state}{query}"),
        None => format!("{state}{query}"),
    };
    (words, as_of)
}

/// The night moves (KR, `ui.market_direction.v1` `night[]`): each row's change, the night future's
/// with its session state and query time ([`night_session_words`]); each move's size against the
/// daily moves.
fn night_items(items: &mut Items, missing: &mut Vec<String>, models: &DeskModels) {
    let Some(direction) = &models.direction else {
        return;
    };
    let rows: Vec<&Value> = data_of(direction)["night"]
        .as_array()
        .into_iter()
        .flatten()
        .collect();
    if rows.is_empty() {
        missing.push(
            "market_direction night: 등락이 있는 야간 행 없음 — 야간 축(kr_night_live)이 비었거나 등락을 싣지 않음"
                .to_owned(),
        );
    }
    let src = "야간 거래 (데스크 시장 방향)";
    for row in rows {
        let (Some(key), Some(change)) = (row["key"].as_str(), row["change_pct"].as_f64()) else {
            continue;
        };
        let name = row["name"].as_str().unwrap_or(key);
        let (label, at) = if key == "K200_NIGHT_FUTURE" {
            let (words, at) = night_session_words(models);
            (format!("{name} 야간 등락 ({words})"), at)
        } else {
            (
                format!("{name} perp 야간 등락 (KRX 정규장 종가 대비)"),
                None,
            )
        };
        items.number(
            format!("NIGHT-{key}"),
            "night",
            label,
            change,
            Unit::Pct,
            2,
            src,
            at,
        );
        if let Some(p) = row["move_percentile"].as_f64() {
            items.number(
                format!("NIGHT-{key}-SIZE"),
                "night",
                format!(
                    "{name} 야간 등락의 크기 — {} · 1년 하루 변동 중 백분위",
                    row["basis"].as_str().unwrap_or("")
                ),
                p,
                Unit::Pct,
                1,
                src,
                None,
            );
        }
    }
}

/// The index strip's rows a market read reads (`ui.index_strip.v1`): KR — KOSPI · KOSDAQ, the
/// K200 perp, USD/KRW, SPY · QQQ · DIA, VIX's change, the fear-greed gauge; US — SPY · QQQ · DIA
/// and VIX's change. Each a level and its change, the name stating the status (실시간 · 종가 ·
/// 지연), the trade date or the quote time, and for a US row without a trade date its last
/// completed daily close's date. VIX's level is the direction's (`MKT-US_VIX`); the night future is
/// the night block's.
fn strip_items(items: &mut Items, missing: &mut Vec<String>, strip: &Value, market: MarketId) {
    let keys: &[&str] = match market {
        MarketId::Kr => &[
            "KOSPI",
            "KOSDAQ",
            "KR200_PERP",
            "USDKRW",
            "US_SPY",
            "US_QQQ",
            "US_DIA",
            "VIX",
            "KR_FEAR_GREED",
        ],
        MarketId::Us => &["US_SPY", "US_QQQ", "US_DIA", "VIX"],
    };
    for key in keys {
        let Some(item) = strip_item(strip, key) else {
            missing.push(format!("index_strip {key}: 지수 띠에 그 행 없음"));
            continue;
        };
        let label = item["label"].as_str().unwrap_or(*key);
        let Some(value) = item["value"].as_f64() else {
            missing.push(format!(
                "index_strip {key}: {}",
                item["blank_reason"]
                    .as_str()
                    .unwrap_or("값 없음 — 사유 없음")
            ));
            continue;
        };
        let status = match item["status"].as_str() {
            Some("LIVE") => "실시간",
            Some("CLOSE") => "종가",
            Some("STALE") => "지연",
            Some(other) => other,
            None => "상태 없음",
        };
        let as_of = item["as_of"].as_str();
        let trade_date = item["trade_date"].as_str();
        let when = match (trade_date, as_of.and_then(parse_at)) {
            (Some(day), _) => format!("거래일 {day}"),
            (None, Some(at)) => format!("시세 {}", kst_text(at)),
            (None, None) => "시각 없음".to_owned(),
        };
        let last_close = if item["market"].as_str() == Some("US") && trade_date.is_none() {
            item["spark"]["points"]
                .as_array()
                .and_then(|points| points.last())
                .and_then(|p| p["date"].as_str())
                .map(|day| format!(" · 마지막 완료 일봉 {day}"))
                .unwrap_or_default()
        } else {
            String::new()
        };
        let head = format!("{label} — {status} · {when}{last_close}");
        let at = as_of
            .filter(|t| parse_at(t).is_some())
            .map(str::to_owned)
            .or_else(|| date_at(trade_date));
        let source = format!(
            "데스크 지수 띠 ({})",
            item["source"].as_str().unwrap_or("ui.index_strip.v1")
        );
        let id = format!("STRIP-{key}");
        match *key {
            "VIX" => {}
            "USDKRW" => items.exact(
                id.clone(),
                "index_strip",
                format!("{head} — 원/달러 환율"),
                value,
                Unit::Krw,
                2,
                format!("{}원", grouped(value, 2)),
                &source,
                at.clone(),
            ),
            "KR_FEAR_GREED" => items.level(
                id.clone(),
                "index_strip",
                format!("{head} — 0~100 합성 점수 (낮을수록 공포)"),
                value,
                1,
                &source,
                at.clone(),
            ),
            _ => items.level(
                id.clone(),
                "index_strip",
                format!("{head} — 수준"),
                value,
                2,
                &source,
                at.clone(),
            ),
        }
        if *key == "KR_FEAR_GREED" {
            continue;
        }
        match item["change_pct"].as_f64() {
            Some(change) => {
                let basis = item["change_basis"].as_str().map_or_else(
                    || "전 거래일 종가 대비".to_owned(),
                    |b| match b {
                        "PREV_CLOSE" => "전 거래일 종가 대비".to_owned(),
                        other => other.split(" — ").next().unwrap_or(other).to_owned(),
                    },
                );
                items.number(
                    format!("{id}-CHG"),
                    "index_strip",
                    format!("{label} 등락률 ({basis}) — {status} · {when}{last_close}"),
                    change,
                    Unit::Pct,
                    2,
                    &source,
                    at,
                );
            }
            None => missing.push(format!(
                "index_strip {key} change_pct: {}",
                blank_text(item, "change_pct")
            )),
        }
    }
}

/// A macro-panel feature cell's Korean name (`ui.macro_panel.v1` ids).
fn macro_name(id: &str) -> Option<&'static str> {
    Some(match id {
        "kr_rate_ktb_3y" => "국고채 3년 금리",
        "kr_rate_ktb_10y" => "국고채 10년 금리",
        "kr_rate_corp_aa_3y" => "회사채 AA- 3년 금리",
        "kr_rate_corp_bbb_3y" => "회사채 BBB- 3년 금리",
        "us_rate_ust_2y" => "미 국채 2년 금리",
        "us_rate_ust_10y" => "미 국채 10년 금리",
        "us_rate_ust_2s10s" => "미 국채 10년 − 2년 금리 차",
        "us_macro_usd_broad" => "달러 지수 (연준 H.10 광의 · 주간 게시)",
        "us_macro_usd_afe" => "달러 지수 (H.10 선진국 통화 대비 · 주간 게시)",
        "us_macro_usd_eme" => "달러 지수 (H.10 신흥국 통화 대비 · 주간 게시)",
        "us_macro_fx_eur" => "달러/유로 (H.10 · 주간 게시)",
        "us_macro_fx_jpy" => "엔/달러 (H.10 · 주간 게시)",
        "us_macro_fx_cny" => "위안/달러 (H.10 · 주간 게시)",
        "us_macro_wti" => "WTI 원유 현물 (EIA)",
        "us_macro_brent" => "브렌트 원유 현물 (EIA)",
        _ => return None,
    })
}

/// A feature cell (`RATES` · `FX` · `COMMODITIES`): its value in its unit — a rate in %, the
/// spread in %p, oil in dollars, an index or a currency as a level — and its change from the
/// point before (`-CHG`: %p for a rate, % otherwise), with the cell's date and stale verdict.
fn macro_cell(items: &mut Items, missing: &mut Vec<String>, cell: &Value, input: &str) {
    let Some(cid) = cell["id"].as_str() else {
        return;
    };
    let id = format!("MACRO-{}", cid.to_uppercase());
    let name = macro_name(cid)
        .map(str::to_owned)
        .or_else(|| cell["name"].as_str().map(str::to_owned))
        .unwrap_or_else(|| cid.to_owned());
    let date = cell["date"].as_str();
    let head = dated(&name, date, cell["stale"].as_bool());
    let at = date_at(date);
    let source = format!(
        "데스크 매크로 패널 ({})",
        cell["source"].as_str().unwrap_or("ui.macro_panel.v1")
    );
    let since = cell["previous_date"]
        .as_str()
        .map_or_else(|| "직전 점".to_owned(), |d| format!("{d} 값"));
    let Some(value) = cell["value"].as_f64() else {
        missing.push(format!("macro_panel {cid}: {}", blank_text(cell, "value")));
        return;
    };
    let unit = cell["unit"].as_str().unwrap_or("");
    match unit {
        "PCT" => items.number(
            id.clone(),
            input,
            head,
            value,
            Unit::Pct,
            3,
            &source,
            at.clone(),
        ),
        "PCT_POINT" => {
            items.number(
                id.clone(),
                input,
                head,
                value,
                Unit::Pp,
                2,
                &source,
                at.clone(),
            );
        }
        "USD_PER_BBL" => items.number(
            id.clone(),
            input,
            format!("{head} — 배럴당"),
            value,
            Unit::Usd,
            2,
            &source,
            at.clone(),
        ),
        _ => items.level(
            id.clone(),
            input,
            format!("{head} — 수준"),
            value,
            if matches!(unit, "USD_PER_EUR" | "CNY_PER_USD") {
                4
            } else {
                2
            },
            &source,
            at.clone(),
        ),
    }
    let (change, change_unit, decimals) = match unit {
        "PCT" => (cell["change"].as_f64(), Unit::Pp, 3),
        "PCT_POINT" => (cell["change"].as_f64(), Unit::Pp, 2),
        _ => (cell["change_pct"].as_f64(), Unit::Pct, 2),
    };
    match change {
        Some(change) => items.number(
            format!("{id}-CHG"),
            input,
            format!("{name} 변화 ({since} 대비)"),
            change,
            change_unit,
            decimals,
            &source,
            at,
        ),
        None => missing.push(format!(
            "macro_panel {cid} 변화: {}",
            blank_text(
                cell,
                if matches!(unit, "PCT" | "PCT_POINT") {
                    "change"
                } else {
                    "change_pct"
                }
            )
        )),
    }
}

/// The macro panel's cells a market read reads (`ui.macro_panel.v1`): rates (KR — KR and US; US —
/// US), the dollar and the currencies but the two USD/KRW (the strip states the rate), oil; KR only
/// — the US sector ETFs' day (QQQ is the strip's) and the KR industry indexes' top and bottom five.
/// A semiconductor index or ETF the panel does not hold is a missing line with the panel's own
/// reason (`omitted`).
fn macro_items(items: &mut Items, missing: &mut Vec<String>, panel: &Value, market: MarketId) {
    let data = data_of(panel);
    let mut semis = false;
    for section in data["sections"].as_array().into_iter().flatten() {
        let cells: Vec<&Value> = section["cells"].as_array().into_iter().flatten().collect();
        match section["id"].as_str() {
            Some("RATES") => {
                for cell in cells {
                    if market == MarketId::Kr || cell["market"].as_str() == Some("US") {
                        macro_cell(items, missing, cell, "macro_rates");
                    }
                }
            }
            Some("FX") => {
                for cell in cells {
                    let id = cell["id"].as_str().unwrap_or("");
                    if !id.contains("krw") {
                        macro_cell(items, missing, cell, "macro_fx");
                    }
                }
            }
            Some("COMMODITIES") => {
                for cell in cells {
                    macro_cell(items, missing, cell, "macro_commodities");
                }
            }
            Some("SECTOR_ETF") if market == MarketId::Kr => {
                for cell in cells {
                    let id = cell["id"].as_str().unwrap_or("");
                    semis |= matches!(id, "SMH" | "SOXX" | "SOXQ" | "XSD");
                    if cell["market"].as_str() != Some("US") || id == "QQQ" {
                        continue;
                    }
                    let name = cell["name"].as_str().unwrap_or(id);
                    match cell["change_pct"].as_f64() {
                        Some(change) => items.number(
                            format!("MACRO-{id}-CHG"),
                            "sectors_us",
                            dated(
                                &format!("미국 섹터 ETF {id} ({name}) 하루 등락 — 완료 일봉"),
                                cell["date"].as_str(),
                                cell["stale"].as_bool(),
                            ),
                            change,
                            Unit::Pct,
                            2,
                            "데스크 매크로 패널 (lake D1 완료 일봉)",
                            date_at(cell["date"].as_str()),
                        ),
                        None => missing.push(format!(
                            "macro_panel {id}: {}",
                            blank_text(cell, "change_pct")
                        )),
                    }
                }
            }
            Some("KR_SECTOR") if market == MarketId::Kr => kr_sector_items(items, missing, &cells),
            _ => {}
        }
    }
    if market == MarketId::Kr && !semis {
        let omitted = data["omitted"].as_array().into_iter().flatten().find(|o| {
            o["items"]
                .as_array()
                .is_some_and(|i| i.iter().any(|x| x.as_str() == Some("SOX")))
        });
        missing.push(match omitted {
            Some(o) => format!(
                "macro_panel 반도체 (SOX · 반도체 ETF): {}",
                o["reason"].as_str().unwrap_or("패널이 사유를 싣지 않음")
            ),
            None => "macro_panel 반도체 (SOX · 반도체 ETF): 패널에 반도체 칸 없음".to_owned(),
        });
    }
}

/// The KR industry indexes' day (`KR_SECTOR`): the top and the bottom five by change, each named
/// with its rank.
fn kr_sector_items(items: &mut Items, missing: &mut Vec<String>, cells: &[&Value]) {
    let mut ranked: Vec<(&Value, f64)> = cells
        .iter()
        .filter_map(|c| c["change_pct"].as_f64().map(|v| (*c, v)))
        .collect();
    if ranked.is_empty() {
        missing.push("macro_panel KR_SECTOR: 업종지수 등락 없음".to_owned());
        return;
    }
    ranked.sort_by(|a, b| b.1.total_cmp(&a.1));
    let n = ranked.len();
    for (rank, (cell, change)) in ranked.iter().enumerate() {
        if rank >= 5 && rank + 5 < n {
            continue;
        }
        let id = cell["id"].as_str().unwrap_or("?");
        let name = cell["name"].as_str().unwrap_or(id);
        items.number(
            format!("MACRO-{id}-CHG"),
            "sectors_kr",
            dated(
                &format!("업종지수 {name} 하루 등락 — {n}개 중 상승률 {}위", rank + 1),
                cell["date"].as_str(),
                cell["stale"].as_bool(),
            ),
            *change,
            Unit::Pct,
            2,
            "데스크 매크로 패널 (KIS 업종지수 완료 일봉)",
            date_at(cell["date"].as_str()),
        );
    }
}

/// The calendar's indicator rows of the session's week (Monday through Sunday): KR — every
/// market's, dated in KST; US — the US rows, dated in ET. Each row its time (KST and ET for a US
/// row), name, importance, whether it is out, the previous value (or why there is none) and the
/// expectation; a `%` row's previous · actual · expected also as numbers. No row = one fact saying
/// so.
fn calendar_items(
    items: &mut Items,
    missing: &mut Vec<String>,
    calendar: &Value,
    (market, session): (MarketId, chrono::NaiveDate),
    now_us: i64,
) {
    use chrono::Datelike;
    let data = data_of(calendar);
    if !data["rows"].is_array() {
        missing.push(format!(
            "calendar rows: 달력 행 목록 없음 — {}",
            blank_text(data, "rows")
        ));
        return;
    }
    let reasons = &data["blank_reasons"];
    // A blank cell's reason: an id into `blank_reasons`, or the reason itself.
    let why = |row: &Value, key: &str| -> String {
        let r = &row[format!("{key}_blank_reason").as_str()];
        r.as_str()
            .and_then(|id| reasons[id]["text"].as_str())
            .or_else(|| r["text"].as_str())
            .unwrap_or("사유 없음")
            .to_owned()
    };
    let monday = session - chrono::Days::new(u64::from(session.weekday().num_days_from_monday()));
    let sunday = monday + chrono::Days::new(6);
    let src = "데스크 달력 (ui.calendar.v1)";
    let mut rows: Vec<(
        chrono::NaiveDate,
        Option<chrono::DateTime<chrono::Utc>>,
        &Value,
    )> = data["rows"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|r| r["kind"].as_str() == Some("MACRO"))
        .filter(|r| market == MarketId::Kr || r["market"].as_str() == Some("US"))
        .filter_map(|r| {
            let at = r["at"].as_str().and_then(parse_at);
            let day = at.map(|at| local_date(at, market)).or_else(|| {
                r["date"]
                    .as_str()
                    .and_then(|d| chrono::NaiveDate::parse_from_str(d, "%Y-%m-%d").ok())
            })?;
            (monday..=sunday).contains(&day).then_some((day, at, r))
        })
        .collect();
    rows.sort_by_key(|row| (row.0, row.1));
    if rows.is_empty() {
        items.text(
            "CAL-NONE".into(),
            "calendar_macro",
            format!("이번 주({monday}~{sunday}) 지표 일정"),
            "데스크 달력에 이 주의 지표 일정 행 없음",
            src,
        );
        return;
    }
    let now = chrono::DateTime::<chrono::Utc>::from_timestamp_micros(now_us);
    for (day, at, row) in rows {
        let mkt = row["market"].as_str().unwrap_or("?");
        let code: String = row["code"]
            .as_str()
            .unwrap_or("EVENT")
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() {
                    c.to_ascii_uppercase()
                } else {
                    '_'
                }
            })
            .collect();
        let id = format!("CAL-{mkt}-{code}-{}", day.format("%m%d"));
        let place = match mkt {
            "KR" => "국내",
            "US" => "미국",
            other => other,
        };
        let time = match at {
            Some(at) => {
                let kst = kst_text(at);
                match (market, mkt) {
                    (MarketId::Us, _) => format!(
                        "{} ({})",
                        local_text(at, MarketId::Us, "%Y-%m-%d %H:%M ET"),
                        kst.get(11..).unwrap_or(&kst)
                    ),
                    (MarketId::Kr, "US") => {
                        format!("{kst} ({})", local_text(at, MarketId::Us, "%H:%M ET"))
                    }
                    (MarketId::Kr, _) => kst,
                }
            }
            None => format!("{day} (시각 없음 — {})", why(row, "at")),
        };
        let today = if day == session {
            " · 오늘 세션"
        } else {
            ""
        };
        let name = row["label"]
            .as_str()
            .or_else(|| row["title"].as_str())
            .unwrap_or(&code);
        let unit = row["unit"].as_str().unwrap_or("");
        let importance = match row["importance"].as_str() {
            Some("HIGH") => "중요도 높음".to_owned(),
            Some("MEDIUM") => "중요도 보통".to_owned(),
            Some("LOW") => "중요도 낮음".to_owned(),
            Some(other) => format!("중요도 {other}"),
            None => "중요도 표시 없음".to_owned(),
        };
        let actual = row["actual"].as_f64();
        let status = match (actual, row["released_at"].as_str()) {
            (Some(v), _) => format!("발표 {v}{unit}"),
            (None, Some(_)) => "발표됨 — 실제값 아직 없음".to_owned(),
            (None, None) if at.zip(now).is_some_and(|(at, now)| at <= now) => {
                "발표 시각 지남 — 실제값 아직 없음".to_owned()
            }
            (None, None) => "발표 전".to_owned(),
        };
        let previous = &row["previous"];
        let prev_value = previous["value"].as_f64();
        let prev = match prev_value {
            Some(v) => format!("이전 {v}{unit}"),
            None if previous.is_object() => format!("이전값 없음 — {}", why(previous, "value")),
            None => format!("이전값 없음 — {}", why(row, "previous")),
        };
        let expected = &row["expected"];
        let mut expect = Vec::new();
        if let Some(v) = expected["survey_consensus"].as_f64() {
            expect.push(format!("설문 예상 {v}{unit}"));
        }
        if let Some(v) = expected["model_nowcast"].as_f64() {
            let unit_words = if unit.is_empty() {
                " (단위 표기 없음)"
            } else {
                unit
            };
            expect.push(format!(
                "모델 예측 {v}{unit_words}{}",
                expected["model_nowcast_source"]
                    .as_str()
                    .map(|s| format!(" · {s}"))
                    .unwrap_or_default()
            ));
        }
        if expect.is_empty() {
            expect.push("예상치 없음".to_owned());
        }
        items.text(
            id.clone(),
            "calendar_macro",
            format!("{place} 지표 일정 — {time}{today}"),
            &format!(
                "{name} · {importance} · {status} · {prev} · {}",
                expect.join(" · ")
            ),
            src,
        );
        if unit == "%" {
            for (suffix, what, value) in [
                ("PREV", "이전값", prev_value),
                ("ACTUAL", "발표값", actual),
                ("EXP", "설문 예상", expected["survey_consensus"].as_f64()),
            ] {
                if let Some(v) = value {
                    items.number(
                        format!("{id}-{suffix}"),
                        "calendar_macro",
                        format!("{place} {name} {what} ({day})"),
                        v,
                        Unit::Pct,
                        2,
                        src,
                        None,
                    );
                }
            }
        }
    }
}

fn flow_items(items: &mut Items, missing: &mut Vec<String>, flow: &Value, market: MarketId) {
    let data = data_of(flow);
    if market == MarketId::Kr {
        let flows = &data["flows"];
        let session = flows["as_of_session"].as_str();
        let at = date_at(session);
        let boards: Vec<&Value> = flows["boards"].as_array().into_iter().flatten().collect();
        if boards.is_empty() {
            missing.push(format!(
                "sector_flow flows: {}",
                flows["blank_reason"]
                    .as_str()
                    .unwrap_or("투자자별 수급 보드 없음 — 사유 없음")
            ));
        }
        for board in boards {
            let name = board["board"].as_str().unwrap_or("?");
            for (key, label) in [
                ("foreign_cum5_krw", "외국인 5거래일 순매수"),
                ("foreign_cum20_krw", "외국인 20거래일 순매수"),
                ("institution_cum5_krw", "기관 5거래일 순매수"),
                ("institution_cum20_krw", "기관 20거래일 순매수"),
            ] {
                match board[key].as_f64() {
                    Some(v) => items.number(
                        format!("FLOW-{name}-{}", key.to_uppercase()),
                        "flows",
                        dated(&format!("{name} {label}"), session, None),
                        v,
                        Unit::Krw,
                        0,
                        "KIS 투자자별 매매 (데스크 수급)",
                        at.clone(),
                    ),
                    None => missing.push(format!(
                        "sector_flow {name} {key}: {}",
                        blank_text(board, key)
                    )),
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
        let day = data["sector_flows"]["data_date"].as_str();
        if sectors.is_empty() {
            missing.push(format!(
                "sector_flow sector_flows: {}",
                data["sector_flows"]["blank_reason"]
                    .as_str()
                    .unwrap_or("업종별 수급 행 없음 — 사유 없음")
            ));
        }
        let at = date_at(day);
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
                dated(
                    &format!(
                        "업종 {name}({}) 외국인+기관 순매수 — 순위 {}/{n}",
                        s["board"].as_str().unwrap_or(""),
                        rank + 1
                    ),
                    day,
                    None,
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
        let fetched = daily["fetched_at"].as_str().and_then(parse_at).map_or_else(
            || "조회 시각 없음".to_owned(),
            |at| format!("조회 {}", kst_text(at)),
        );
        let rows: Vec<&Value> = daily["rows"].as_array().into_iter().flatten().collect();
        if rows.is_empty() {
            missing.push(format!(
                "sector_flow us_sectors: {}",
                daily["blank_reason"]
                    .as_str()
                    .unwrap_or("미국 섹터 ETF 행 없음 — 사유 없음")
            ));
        }
        for row in rows {
            let (Some(symbol), Some(change)) = (row["symbol"].as_str(), row["change_pct"].as_f64())
            else {
                continue;
            };
            items.number(
                format!("USSEC-{symbol}"),
                "sectors",
                format!(
                    "미국 섹터 ETF {symbol} ({}) 하루 등락 — {fetched}",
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

/// A candidate's facts built without the session's market read ([`candidate`] with `None`) with
/// the read laid on after them (OVERHAUL-1103 O-19: the batch builds the facts while the market
/// read's call runs): the same facts [`candidate`] gives with the read at the same instant —
/// `as_of_ns` = the instant they were built, the as-of of the read's items as of theirs — and the
/// hash of the new text.
///
/// # Errors
///
/// The facts with the read name account state (scope (a)).
pub fn with_market_read(facts: Facts, read: &Value, as_of_ns: i64) -> Result<Facts, String> {
    let mut items = Items::new(as_of_ns);
    for e in facts.evidence {
        items.push(e);
    }
    market_read_items(&mut items, read);
    finish(
        facts.schema,
        facts.head,
        items,
        facts.menu,
        facts.missing,
        facts.atr,
        facts.closes,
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
    if let Some(what) = crate::report::insight::out_of_scope(&json) {
        return Err(format!(
            "AI_SCOPE_REFUSED: 사실 묶음에 범위 (a) 밖 항목 {what}"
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
        "grade_news" => {
            "뉴스 — 종목 등급의 뉴스 어조 항목이 읽는 최근 3일 (Finnhub 제목 · 어조 사전)"
        }
        "trade" => "봇의 셋업·점수·시나리오",
        "earnings" => "실적 일정 · 컨센서스 · 최근 분기 서프라이즈 (실적 발표 전 판단용)",
        "price" => "가격 구조",
        "levels" => "레벨 메뉴 가격",
        "market_read" => "오늘 시장 판독",
        "direction" => "시장 방향 지표",
        "direction_us" => "지난 미장의 시장 방향 지표",
        "index_strip" => "지수·환율·선물 (데스크 지수 띠)",
        "options" => "옵션 (K200)",
        "night" => "야간 등락",
        "macro_rates" => "금리",
        "macro_fx" => "달러·통화",
        "macro_commodities" => "원유",
        "sectors_us" => "미국 섹터 ETF",
        "sectors_kr" => "국장 업종지수 (등락 상·하위 5)",
        "calendar_macro" => "이번 주 지표 일정",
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

    /// O-19: facts built without the market read and the read laid on after them are the facts
    /// built with it at the same instant — the same text, the same hash, the same items in the
    /// same order (a repeated id said once); the read changes the hash.
    #[test]
    fn the_market_read_laid_on_after_is_the_facts_built_with_it() {
        let as_of = 1_762_000_000_000_000_000;
        let read = json!({
            "regime": "RISK_ON",
            "favored_setups": [{"setup": "PB_PULL", "sentence": {"text": "눌림 우위"}}],
            "disfavored_setups": [],
            "key_risks": [{"text": "금리 발표"}],
            "summary": [{"text": "위험 선호"}],
        });
        let core = || {
            let mut items = Items::new(as_of);
            items.push(ev("Q-CLOSE", "quote", "52,700"));
            items.push(ev("TRD-E", "trade", "52,000"));
            items.push(ev("TRD-E", "trade", "51,000"));
            items
        };
        let menu = || {
            vec![MenuItem {
                id: "L01".into(),
                kind: "SUPPORT_BAND",
                label: "지지".into(),
                price: 51_500.0,
                band: None,
            }]
        };
        let built = |items: Items| {
            finish(
                CANDIDATE_BUNDLE,
                "head".to_owned(),
                items,
                menu(),
                vec!["chart: 없음".to_owned()],
                Some(1_200.0),
                vec![("20261102".to_owned(), 52_700.0)],
            )
            .expect("facts")
        };
        let mut with = core();
        market_read_items(&mut with, &read);
        let direct = built(with);
        let without = built(core());
        let laid = with_market_read(without.clone(), &read, as_of).expect("laid on");
        assert_eq!(laid.text, direct.text);
        assert_eq!(laid.hash, direct.hash);
        assert_eq!(laid.missing, direct.missing);
        assert_eq!(laid.head, direct.head);
        let ids = |f: &Facts| f.evidence.iter().map(|e| e.id.clone()).collect::<Vec<_>>();
        assert_eq!(ids(&laid), ids(&direct));
        assert!(ids(&laid).contains(&"MR-REGIME".to_owned()));
        assert_ne!(laid.hash, without.hash);
        assert_eq!(laid.menu.len(), 1);
        assert_eq!(laid.atr, Some(1_200.0));
        assert_eq!(laid.closes, without.closes);
    }

    /// Scope (a) before any call (11-02 audit): the builder every call's facts go through refuses
    /// a fact whose label or input names account state, as it refuses an account key.
    #[test]
    fn the_builder_refuses_a_fact_labelled_with_an_account_word() {
        let build = |input: &str, label: &str| {
            let mut items = Items::new(1_762_000_000_000_000_000);
            items.push(ev("Q-CLOSE", "quote", "52,700"));
            let mut fact = ev("TRD-X", input, "3");
            fact.label = label.to_owned();
            items.push(fact);
            finish(
                CANDIDATE_BUNDLE,
                "head".to_owned(),
                items,
                Vec::new(),
                Vec::new(),
                None,
                Vec::new(),
            )
        };
        for (input, label) in [
            ("trade", "보유 수량"),
            ("trade", "평단"),
            ("account", "합계"),
        ] {
            let refused = build(input, label).expect_err("refused");
            assert!(refused.starts_with("AI_SCOPE_REFUSED"), "{refused}");
        }
        assert!(build("trade", "셋업 카드 등급").is_ok());
    }

    /// The grade's news (2026-11-03): US — the count and the headlines the grade item reads, each a
    /// citable fact that passes scope (a); no row of the name and KR (Naver terms) — a missing
    /// line, never an empty section.
    #[test]
    fn the_grade_news_is_what_the_grade_item_reads() {
        use stock_analysis::company_news;
        let root = std::env::temp_dir().join(format!("facts-grade-news-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let lake = root.join("data").join(stock_analysis::ANALYSIS_LAKE);
        std::fs::create_dir_all(&lake).expect("a temp lake");
        let at = |d: u32, h: u32| {
            chrono::NaiveDate::from_ymd_opt(2026, 10, d)
                .and_then(|day| day.and_hms_opt(h, 0, 0))
                .expect("a time")
                .and_utc()
                .timestamp()
        };
        let received = at(30, 12) * 1_000_000_000;
        // 10:00 New York, Friday 2026-10-30.
        let now = at(30, 14) * 1_000_000_000;
        let item = |title: &str, published: i64| {
            company_news::item(
                &json!({"headline": title, "datetime": published, "source": "Reuters",
                        "url": format!("https://news.example/{published}")}),
                "PLTR",
                "US:PLTR",
                received,
                received,
            )
            .expect("an item")
        };
        company_news::commit(
            &lake,
            vec![
                company_news::read_row(
                    "PLTR",
                    Some("US:PLTR"),
                    chrono::NaiveDate::from_ymd_opt(2026, 10, 30).expect("a day"),
                    None,
                    Some(2),
                    company_news::OK,
                    received,
                    received,
                ),
                item("Palantir faces lawsuit over contract", at(29, 18)),
                item("Palantir to present at a conference", at(28, 13)),
            ],
        )
        .expect("commit");
        let mut items = Items::new(now);
        let mut missing = Vec::new();
        grade_news_items(&mut items, &mut missing, &root, MarketId::Us, "PLTR", now);
        assert!(missing.is_empty(), "{missing:?}");
        let ids: Vec<&str> = items.evidence.iter().map(|e| e.id.as_str()).collect();
        assert_eq!(
            ids,
            [
                "GN-WINDOW",
                "GN-GOOD-3D",
                "GN-BAD-3D",
                "GN-NEUTRAL-3D",
                "GN-TONE",
                "GN-01",
                "GN-02"
            ]
        );
        assert_eq!(
            items.evidence[5].display,
            "Palantir faces lawsuit over contract"
        );
        assert!(matches!(items.evidence[5].grade, Grade::B));
        let total: i64 = ["GN-GOOD-3D", "GN-BAD-3D", "GN-NEUTRAL-3D"]
            .iter()
            .map(|id| {
                let e = items
                    .evidence
                    .iter()
                    .find(|e| e.id == *id)
                    .expect("a count");
                e.display.parse::<i64>().expect("a whole count")
            })
            .sum();
        assert_eq!(total, 2, "the count is the listed window");
        let facts = finish(
            CANDIDATE_BUNDLE,
            "head".to_owned(),
            items,
            Vec::new(),
            missing,
            None,
            Vec::new(),
        )
        .expect("scope (a) passes");
        assert!(facts.text.contains("## 뉴스 — 종목 등급"), "{}", facts.text);
        assert!(facts.registry().contains_key("GN-01"));
        // No row of the name; KR (Naver terms K1).
        let mut items = Items::new(now);
        let mut missing = Vec::new();
        grade_news_items(&mut items, &mut missing, &root, MarketId::Us, "MSFT", now);
        grade_news_items(&mut items, &mut missing, &root, MarketId::Kr, "005930", now);
        assert!(items.evidence.is_empty());
        assert!(
            missing[0].starts_with("grade_news: NEWS_NOT_COLLECTED"),
            "{missing:?}"
        );
        assert!(
            missing[1].starts_with("grade_news: NOT_AN_AI_INPUT"),
            "{missing:?}"
        );
        let _ = std::fs::remove_dir_all(&root);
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

    /// L-7: an input no item of which is kept states no missing line either — and every such
    /// input's evidence is indeed dropped (the list and [`keep`] agree).
    #[test]
    fn an_input_the_facts_never_carry_states_no_missing_line() {
        let none = BTreeSet::new();
        for input in NOT_CARRIED {
            let e = ev(&format!("{input}-1"), input, "1");
            assert!(!keep(&e, &none, &none), "{input} kept");
        }
        // The financials' report input stays: its evidence is `financials_*`.
        assert!(!NOT_CARRIED.contains(&"statements"));
        for input in WHOLE {
            assert!(!NOT_CARRIED.contains(&input), "{input}");
        }
        use stock_analysis::report::contract::{Cause, InputState};
        let state = |id: &str, status: &str, code: Option<&str>| InputState {
            id: id.into(),
            status: status.into(),
            cause: code.map(|code| Cause {
                code: code.into(),
                detail: String::new(),
            }),
        };
        assert!(states_missing(&state(
            "consensus",
            "MISSING",
            Some("CONSENSUS_MISSING")
        )));
        assert!(!states_missing(&state("consensus", "OK", None)));
        assert!(!states_missing(&state(
            "nport",
            "MISSING",
            Some("NPORT_NOT_COLLECTED")
        )));
        // The US has no bond dilution ledger; a KR name not in it is a hole.
        assert!(!states_missing(&state(
            "dilution",
            "MISSING",
            Some("DILUTION_LEDGER_NOT_PRODUCED")
        )));
        assert!(states_missing(&state(
            "dilution",
            "MISSING",
            Some("DILUTION_NOT_FETCHED")
        )));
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

    /// 2026-11-02 07:00 KST (Monday, before the KR open), µs.
    fn monday_morning_us() -> i64 {
        chrono::DateTime::parse_from_rfc3339("2026-11-01T22:00:00Z")
            .expect("t")
            .timestamp_micros()
    }

    /// The desk's models in the shapes they serve (`ui.market_direction.v1`, `ui.index_strip.v1`,
    /// `ui.macro_panel.v1`, `ui.calendar.v1`), values of the 2026-10-30 session.
    fn desk_models() -> DeskModels {
        let direction = json!({"data": {"markets": [
            {"market": "KR", "evidence": [
                {"key": "KR_VKOSPI", "label": "변동성 · VKOSPI", "unit": "INDEX", "value": 52.32,
                 "percentile": 49.0, "band": "보통", "meaning": "1년 중 49%", "how": "h",
                 "source": "KRX", "as_of": "2026-10-30", "stale": false},
                {"key": "KR_TREND", "label": "코스피 추세", "unit": "WORD", "value": 5730.74,
                 "band": "하락", "meaning": "m", "how": "h", "source": "s", "as_of": "2026-10-30",
                 "stale": false},
                {"key": "KR_BREADTH_5D", "label": "오른 종목 비율 · 5일", "unit": "PCT",
                 "value": null, "value_blank_reason": {"code": "NOT_READY", "text": "값이 아직 없음"},
                 "source": "s", "as_of": null}]},
            {"market": "US", "evidence": [
                {"key": "US_VIX", "label": "변동성 · VIX", "unit": "INDEX", "value": 19.42,
                 "percentile": 77.6, "source": "s", "as_of": "2026-10-30", "stale": true}]}],
            "options_read": {"put_call_oi": 1.18, "put_call_oi_rank": 13, "put_call_oi_points": 13,
                             "as_of": "2026-10-30"},
            "night": [{"key": "K200_NIGHT_FUTURE", "name": "K200 야간선물", "change_pct": -2.93,
                       "move_percentile": 69.4, "basis": "코스피 하루 변동과 비교"}]}});
        let strip = json!({"data": {"items": [
            {"key": "KOSPI", "label": "KOSPI", "market": "KR", "value": 5730.74, "change_pct": -3.48,
             "status": "CLOSE", "trade_date": "2026-10-30", "as_of": null, "source": "s"},
            {"key": "KR_NIGHT_FUTURES", "label": "KOSPI200 야간선물", "market": "KR", "value": 873.1,
             "change_pct": -2.93, "status": "CLOSE", "session": "CLOSED",
             "as_of": "2026-11-01T21:50:00.000000Z",
             "change_basis": "기준가(futs_sdpr) 대비 — 야간세션은 T+1 거래일 소속이라 전일 종가가 아니다"},
            {"key": "USDKRW", "label": "USD/KRW", "market": "KR", "value": 1334.3, "change_pct": -0.39,
             "change_basis": "PREV_CLOSE", "status": "STALE", "as_of": "2026-11-01T08:06:06.971432Z"},
            {"key": "US_SPY", "label": "S&P 500 (SPY)", "market": "US", "value": 755.72,
             "change_pct": -1.77, "status": "STALE", "trade_date": null,
             "as_of": "2026-11-01T08:06:00.878633Z",
             "spark": {"points": [{"date": "2026-10-29", "value": 769.36},
                                  {"date": "2026-10-30", "value": 755.72}]}},
            {"key": "VIX", "label": "VIX", "market": "US", "value": 19.42, "change_pct": 12.91,
             "status": "STALE", "trade_date": "2026-10-30"},
            {"key": "KR_FEAR_GREED", "label": "공포·탐욕", "market": "KR", "value": null,
             "blank_reason": "공포·탐욕 판정불가"}]}});
        let panel = json!({"data": {
            "sections": [
                {"id": "RATES", "cells": [
                    {"id": "kr_rate_ktb_3y", "market": "KR", "unit": "PCT", "value": 3.715,
                     "change": -0.051, "date": "2026-10-30", "previous_date": "2026-10-29",
                     "stale": false, "source": "BOK_ECOS"},
                    {"id": "us_rate_ust_2s10s", "market": "US", "unit": "PCT_POINT", "value": 0.38,
                     "change": 0.01, "date": "2026-10-30", "stale": true, "source": "US_TREASURY"}]},
                {"id": "FX", "cells": [
                    {"id": "kr_fx_fx_krw_ovrs_nmix_prpr", "market": "KR", "unit": "KRW_PER_USD",
                     "value": 1335.5, "change_pct": -0.21, "date": "2026-10-30"},
                    {"id": "us_macro_fx_jpy", "market": "US", "unit": "JPY_PER_USD", "value": 156.87,
                     "change_pct": -0.15, "date": "2026-10-23", "stale": false}]},
                {"id": "VOLATILITY", "cells": [
                    {"id": "kr_mkt_vkospi", "market": "KR", "unit": "INDEX", "value": 51.42,
                     "date": "2026-10-29", "stale": true}]},
                {"id": "COMMODITIES", "cells": [
                    {"id": "us_macro_wti", "market": "US", "unit": "USD_PER_BBL", "value": 103.37,
                     "change_pct": -1.79, "date": "2026-10-27", "stale": false}]},
                {"id": "SECTOR_ETF", "cells": [
                    {"id": "QQQ", "market": "US", "kind": "D1_LANE", "unit": "PRICE", "value": 690.49,
                     "change_pct": -3.47, "date": "2026-10-30", "name": "Invesco QQQ Trust"},
                    {"id": "XLK", "market": "US", "kind": "D1_LANE", "unit": "PRICE", "value": 179.51,
                     "change_pct": -4.89, "date": "2026-10-30",
                     "name": "Technology Select Sector SPDR", "stale": false}]},
                {"id": "KR_SECTOR", "cells": [
                    {"id": "KRIDX0009", "market": "KR", "unit": "INDEX", "value": 15700.04,
                     "change_pct": 4.9, "date": "2026-10-30", "name": "KOSPI 제약"},
                    {"id": "KRIDX0014", "market": "KR", "unit": "INDEX", "value": 1851.85,
                     "change_pct": -7.13, "date": "2026-10-30", "name": "KOSPI 의료·정밀기기"}]}],
            "omitted": [{"code": "DESK_MACRO_CODE_UNVERIFIED", "items": ["SOX"],
                         "reason": "필라델피아 반도체 지수 — KIS 해외지수 코드를 확인하지 않아 수집 계열에 없음"}],
            "k200_options": {
                "session": "2026-10-30", "stale": false, "underlying": 899.78,
                "put_call_volume": {"value": 0.4608, "thin_sample": false},
                "expiries": [
                    {"expiry": "202611", "atm_strike": 900.0, "call_iv": 49.1, "put_iv": 50.9,
                     "max_oi_call": {"strike": 1100.0, "open_interest": 7293},
                     "max_oi_put": {"strike": 750.0, "open_interest": 5969},
                     "put_call_oi": {"value": 0.4651, "thin_sample": false},
                     "put_call_volume": {"value": 0.3861, "thin_sample": false},
                     "expiry_date": "2026-11-12", "sessions_to_expiry": 9},
                    {"expiry": "202612", "expiry_date": null,
                     "expiry_date_blank_reason": {"code": "UNJUDGEABLE",
                                                  "text": "최종거래일의 개장 여부가 달력에 없음"},
                     "sessions_to_expiry": null}]}}});
        let calendar = json!({"data": {
            "blank_reasons": {
                "r1": {"code": "NOT_APPLICABLE", "text": "국장 공식 일정 — 이전값 칸 없음"},
                "r2": {"code": "UNJUDGEABLE", "text": "원천 일정 행에 이전값(previous) 없음"}},
            "rows": [
                {"kind": "MACRO", "market": "KR", "code": "CPI", "label": "소비자물가동향",
                 "title": "2026년 10월 소비자물가동향", "date": "2026-11-03",
                 "at": "2026-11-02T23:00:00.000000Z", "importance": "HIGH", "previous": null,
                 "previous_blank_reason": "r1", "expected": null, "actual": null, "unit": null,
                 "released_at": null},
                {"kind": "MACRO", "market": "US", "code": "NFP", "title": "NFP", "date": "2026-11-06",
                 "at": "2026-11-06T13:30:00.000000Z", "importance": "HIGH",
                 "previous": {"value": null, "value_blank_reason": "r2"},
                 "expected": {"survey_consensus": null, "model_nowcast": null}, "actual": null,
                 "unit": null, "released_at": null},
                {"kind": "MACRO", "market": "US", "code": "PPI", "title": "PPI", "date": "2026-11-05",
                 "at": "2026-11-05T13:30:00.000000Z", "importance": "HIGH",
                 "previous": {"value": 0.4}, "expected": {"survey_consensus": null}, "actual": null,
                 "unit": "%", "released_at": null},
                {"kind": "MACRO", "market": "US", "code": "CPI", "title": "CPI", "date": "2026-10-14",
                 "at": "2026-10-14T12:30:00.000000Z", "previous": {"value": 0.4}, "actual": 0.6,
                 "unit": "%"},
                {"kind": "EARNINGS", "market": "US", "code": "AAPL", "date": "2026-11-03",
                 "at": "2026-11-03T21:00:00.000000Z"}]}});
        DeskModels {
            direction: Some(direction),
            sector_flow: None,
            index_strip: Some(strip),
            macro_panel: Some(panel),
            calendar: Some(calendar),
            unread: [("sector_flow", "데스크에 닿지 못함 — timed out".to_owned())]
                .into_iter()
                .collect(),
            week_earnings: None,
        }
    }

    /// OVERHAUL-1103 O-17b item 3: the candidate's rule-side expectation lines — the 7/30-day EPS
    /// revision, the beat record, the past reactions with the gap-down count, the pre-event move,
    /// the rule's verdict — and the missing lines (KR consensus, the sector season) with causes.
    #[test]
    fn the_earnings_block_states_the_rule_side_expectation() {
        use stock_strategy::playbook::earnings::{
            EarningsHour, EstimateRead, InstrumentEarnings, PastReaction, ReportedQuarter,
        };
        let day = |text: &str| chrono::NaiveDate::parse_from_str(text, "%Y-%m-%d").expect("d");
        let read = |read_day: &str, eps: f64| EstimateRead {
            read_day: day(read_day),
            eps_estimate: Some(eps),
            revenue_estimate: None,
        };
        let reaction = |filed: &str, gap: f64| PastReaction {
            filed: day(filed),
            hour: EarningsHour::Amc,
            session: Some(day(filed)),
            gap_atr: Some(gap),
            unmeasured: None,
        };
        let row = InstrumentEarnings {
            symbol: "SHOP".to_owned(),
            read_day: day("2026-11-02"),
            read_at_ns: 1,
            events: vec![],
            revisions: vec![
                read("2026-09-28", 0.50),
                read("2026-10-26", 0.48),
                read("2026-11-02", 0.4684),
            ],
            reported: vec![
                ReportedQuarter {
                    period: "2026-06-30".into(),
                    actual: Some(0.42),
                    estimate: Some(0.41),
                    surprise_pct: Some(2.5),
                },
                ReportedQuarter {
                    period: "2026-03-31".into(),
                    actual: Some(0.30),
                    estimate: Some(0.33),
                    surprise_pct: Some(-9.0),
                },
            ],
            reported_at_ns: None,
            reactions: vec![
                reaction("2026-08-06", -2.0),
                reaction("2026-05-08", 0.4),
                reaction("2026-02-11", -1.1),
                reaction("2025-11-04", 0.9),
            ],
            reactions_blank: None,
            change_20d: Some((day("2026-10-30"), 3.2)),
        };
        let mut items = Items::new(1);
        let mut missing = Vec::new();
        let season = stock_strategy::playbook::earnings::SectorSeasonRead {
            sector: "SIC 73".to_owned(),
            season_from: day("2026-10-01"),
            reported: 2,
            mean_gap_atr: Some(-0.4),
            down: 1,
            up: 0,
            surprises: Some((2, 1, 1.5)),
            latest: vec![],
        };
        earnings_expectation_items(&mut items, &mut missing, &row, "US", &None, Ok(season));
        let by: BTreeMap<&str, &Evidence> =
            items.evidence.iter().map(|e| (e.id.as_str(), e)).collect();
        assert!(by.contains_key("ERN-EPS-REV-7D") && by.contains_key("ERN-EPS-REV-30D"));
        assert_eq!(
            by["ERN-GAPDOWN-4"].value,
            EvidenceValue::Number(2.0),
            "{:?}",
            by["ERN-GAPDOWN-4"]
        );
        assert_eq!(by["ERN-R1-REACTION"].display, "-2.00");
        assert!(by.contains_key("ERN-R4-REACTION"));
        assert!(by["ERN-BEAT-RECORD"].display.contains("2분기 중 상회 1번"));
        assert!(
            by["ERN-RULE"].display.starts_with("규칙 기대치 약함"),
            "{:?}",
            by["ERN-RULE"]
        );
        assert!(
            by["ERN-RULE"].display.contains("20.8 %"),
            "{:?}",
            by["ERN-RULE"]
        );
        assert!(
            !missing
                .iter()
                .any(|m| m.contains("SECTOR_SEASON_NOT_BUILT"))
        );
        assert!(by["ERN-SECTOR-SEASON"].display.contains("2곳 발표"), "{:?}", by["ERN-SECTOR-SEASON"]);
        assert_eq!(by["ERN-SECTOR-REPORTED"].value, EvidenceValue::Number(2.0));
        assert_eq!(by["ERN-SECTOR-MEAN-REACTION"].display, "-0.40");
        assert!(by["ERN-SECTOR-SURPRISE"].display.contains("2곳 중 상회 1"));
        assert!(
            !missing
                .iter()
                .any(|m| m.contains("KR_CONSENSUS_SOURCE_NONE"))
        );
        let mut kr = Items::new(1);
        let mut kr_missing = Vec::new();
        let mut bare = row.clone();
        bare.revisions.clear();
        bare.reported.clear();
        bare.reactions.clear();
        bare.reactions_blank = Some("일봉 없음 (canonical lake D1)".to_owned());
        earnings_expectation_items(
            &mut kr,
            &mut kr_missing,
            &bare,
            "KR",
            &None,
            Err("SECTOR_UNCLASSIFIED 이 종목의 업종 분류가 없음".to_owned()),
        );
        assert!(
            kr_missing
                .iter()
                .any(|m| m.contains("KR_CONSENSUS_SOURCE_NONE"))
        );
        assert!(
            kr_missing
                .iter()
                .any(|m| m.contains("EARNINGS_REACTIONS_NONE") && m.contains("일봉 없음")),
            "{kr_missing:?}"
        );
        let kr_by: BTreeMap<&str, &Evidence> =
            kr.evidence.iter().map(|e| (e.id.as_str(), e)).collect();
        assert!(
            kr_by["ERN-RULE"]
                .display
                .starts_with("규칙 기대치 약하지 않음")
        );
    }

    /// OVERHAUL-1103 O-17b item 3: the market read states this week's earnings of the S · A
    /// candidates (a KR 잠정실적 pattern day included, a B candidate and next week's left out), with
    /// the past reactions' risk; none = `EARN-NONE`; a file that does not read is a missing line.
    #[test]
    fn the_market_read_states_this_weeks_earnings_of_s_and_a_candidates() {
        use stock_strategy::playbook::earnings::{
            EarningsEvent, EarningsFile, EarningsHour, EarningsSource, InstrumentEarnings,
            PastReaction, SCHEMA, file_path,
        };
        let root = std::env::temp_dir().join(format!("facts-week-earn-{}", std::process::id()));
        let day = |text: &str| chrono::NaiveDate::parse_from_str(text, "%Y-%m-%d").expect("d");
        let event = |date: &str, source: EarningsSource, proxy: bool| EarningsEvent {
            date: day(date),
            hour: EarningsHour::Unknown,
            source,
            estimated: proxy,
            reaction_proxy: proxy,
            window_from: None,
            window_to: None,
            fiscal: None,
            eps_estimate: None,
            revenue_estimate: None,
            detail: None,
        };
        let row = |symbol: &str, events: Vec<EarningsEvent>| InstrumentEarnings {
            symbol: symbol.to_owned(),
            read_day: day("2026-11-02"),
            read_at_ns: 1,
            events,
            revisions: vec![],
            reported: vec![],
            reported_at_ns: None,
            reactions: vec![PastReaction {
                filed: day("2026-07-28"),
                hour: EarningsHour::Unknown,
                session: Some(day("2026-07-28")),
                gap_atr: Some(-1.4),
                unmeasured: None,
            }],
            reactions_blank: None,
            change_20d: None,
        };
        let mut instruments = BTreeMap::new();
        for (symbol, events) in [
            (
                "000660",
                vec![event(
                    "2026-11-05",
                    EarningsSource::KrPreliminaryPattern,
                    true,
                )],
            ),
            (
                "005930",
                vec![event("2026-11-04", EarningsSource::DartIr, false)],
            ),
            (
                "035420",
                vec![event("2026-11-12", EarningsSource::DartIr, false)],
            ),
            (
                "068270",
                vec![event("2026-11-03", EarningsSource::DartIr, false)],
            ),
        ] {
            instruments.insert(symbol.to_owned(), row(symbol, events));
        }
        let file = EarningsFile {
            schema: SCHEMA.to_owned(),
            market: "KR".to_owned(),
            produced_at_ns: 1,
            stale_after_days: 3,
            sources: vec![],
            instruments,
            reaction_sources: vec![],
            sector_seasons: stock_strategy::playbook::earnings::SectorSeasons::default(),
            inputs: BTreeMap::new(),
        };
        let path = file_path(&root.join("data").join("state"), "KR");
        std::fs::create_dir_all(path.parent().expect("dir")).expect("dir");
        std::fs::write(&path, serde_json::to_string(&file).expect("json")).expect("write");
        let session = day("2026-11-03");
        let graded = [
            ("000660".to_owned(), "S".to_owned()),
            ("005930".to_owned(), "A".to_owned()),
            ("035420".to_owned(), "A".to_owned()),
            ("068270".to_owned(), "B".to_owned()),
        ];
        let week = week_earnings(&root, MarketId::Kr, session, &graded).expect("read");
        let symbols: Vec<&str> = week.iter().map(|w| w.symbol.as_str()).collect();
        assert_eq!(symbols, vec!["005930", "000660"]);
        let mut models = desk_models();
        models.week_earnings = Some(Ok(week));
        let facts =
            market(MarketId::Kr, session, &models, &[], monday_morning_us()).expect("facts");
        let reg = facts.registry();
        assert!(
            reg["EARN-000660"].label.contains("잠정실적 패턴 추정"),
            "{}",
            reg["EARN-000660"].label
        );
        assert!(
            reg["EARN-005930"].display.contains("−1 ATR 이하 1번"),
            "{}",
            reg["EARN-005930"].display
        );
        models.week_earnings = Some(Ok(vec![]));
        let none = market(MarketId::Kr, session, &models, &[], monday_morning_us()).expect("facts");
        assert!(none.registry().contains_key("EARN-NONE"));
        models.week_earnings = Some(week_earnings(
            &root.join("absent"),
            MarketId::Kr,
            session,
            &graded,
        ));
        let unread =
            market(MarketId::Kr, session, &models, &[], monday_morning_us()).expect("facts");
        assert!(
            unread
                .missing
                .iter()
                .any(|m| m.starts_with("이번 주 S·A 후보 실적:")),
            "{:?}",
            unread.missing
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn market_facts_read_the_desk_models_and_say_what_is_missing() {
        let session = chrono::NaiveDate::from_ymd_opt(2026, 11, 2).expect("d");
        let facts = market(
            MarketId::Kr,
            session,
            &desk_models(),
            &[("PB_PULL".to_owned(), 4)],
            monday_morning_us(),
        )
        .expect("facts");
        let reg = facts.registry();
        let missing = |prefix: &str| facts.missing.iter().find(|m| m.starts_with(prefix));
        // The direction: a level as a level with its date, the US session's VIX stale.
        assert_eq!(reg["MKT-KR_VKOSPI"].display, "52.32");
        assert_eq!(reg["MKT-KR_VKOSPI"].decimals, Some(2));
        assert!(reg["MKT-KR_VKOSPI"].label.contains("(2026-10-30)"));
        assert_eq!(reg["MKT-KR_VKOSPI-PCTL"].number(), Some(49.0));
        assert_eq!(reg["MKT-KR_TREND"].display, "5,730.74");
        assert!(reg["MKT-US_VIX"].label.contains("지연 · 2026-10-30"));
        assert_eq!(reg["MKT-US_VIX"].input, "direction_us");
        assert!(missing("market_direction KR_BREADTH_5D: 값이 아직 없음").is_some());
        // The strip: the KR close by its trade date, USD/KRW unrounded, a stale US row with its
        // last completed close, VIX's change only, the fear-greed blank with its reason.
        assert_eq!(reg["STRIP-KOSPI-CHG"].number(), Some(-3.48));
        assert!(reg["STRIP-KOSPI-CHG"].label.contains("거래일 2026-10-30"));
        assert_eq!(reg["STRIP-USDKRW"].display, "1,334.30원");
        assert_eq!(reg["STRIP-USDKRW"].number(), Some(1334.3));
        let spy = &reg["STRIP-US_SPY-CHG"].label;
        assert!(
            spy.contains("지연 · 시세 2026-11-01 17:06 KST · 마지막 완료 일봉 2026-10-30"),
            "{spy}"
        );
        assert!(!reg.contains_key("STRIP-VIX"));
        assert_eq!(reg["STRIP-VIX-CHG"].number(), Some(12.91));
        assert!(missing("index_strip KR_FEAR_GREED: 공포·탐욕 판정불가").is_some());
        assert!(missing("index_strip KOSDAQ:").is_some());
        // The night future with its session and query time.
        let night = &reg["NIGHT-K200_NIGHT_FUTURE"].label;
        assert!(
            night.contains(
                "기준가(futs_sdpr) 대비 · 마감 — 마지막 야간 세션 값 · 조회 2026-11-02 06:50 KST"
            ),
            "{night}"
        );
        // The options: all months named so, the front month's ratio, walls and expiry.
        assert!(reg["OPT-K200-PC-OI"].label.contains("전 월물"));
        assert!(reg["OPT-K200-PC-OI"].label.contains("옵션 세션 2026-10-30"));
        assert_eq!(reg["OPT-K200-NEAR-PC-OI"].number(), Some(0.4651));
        assert!(
            reg["OPT-K200-NEAR-PC-OI"]
                .label
                .contains("근월물(2026년 11월물)")
        );
        assert_eq!(reg["OPT-K200-NEAR-CALL-WALL"].display, "1,100.0");
        assert_eq!(reg["OPT-K200-NEAR-PUT-WALL"].display, "750.0");
        assert_eq!(reg["OPT-K200-NEAR-PUT-WALL-OI"].display, "5969");
        assert_eq!(
            reg["OPT-K200-EXPIRY-202611"].display,
            "최종거래일 2026-11-12 · 남은 거래일 9"
        );
        assert!(missing("macro_panel OPT-K200-EXPIRY-202612: 최종거래일의 개장 여부").is_some());
        // The macro panel: rates and their change in %p, the KRW pair and VKOSPI not twice, oil in
        // dollars, the sector ETFs but QQQ, the KR industry ranks, semiconductors missing with why.
        assert_eq!(reg["MACRO-KR_RATE_KTB_3Y"].number(), Some(3.715));
        assert_eq!(reg["MACRO-KR_RATE_KTB_3Y-CHG"].unit, Unit::Pp);
        assert!(
            reg["MACRO-US_RATE_UST_2S10S"]
                .label
                .contains("지연 · 2026-10-30")
        );
        assert_eq!(reg["MACRO-US_MACRO_FX_JPY"].display, "156.87");
        assert_eq!(reg["MACRO-US_MACRO_WTI"].display, "$103.37");
        assert!(!reg.contains_key("MACRO-KR_FX_FX_KRW_OVRS_NMIX_PRPR"));
        assert!(!reg.contains_key("MACRO-KR_MKT_VKOSPI"));
        assert!(reg.contains_key("MACRO-XLK-CHG"));
        assert!(!reg.contains_key("MACRO-QQQ-CHG"));
        assert!(
            reg["MACRO-KRIDX0014-CHG"]
                .label
                .contains("2개 중 상승률 2위")
        );
        assert!(
            missing("macro_panel 반도체")
                .is_some_and(|m| m.contains("KIS 해외지수 코드를 확인하지 않아"))
        );
        // The week's calendar, KST, the US row with its ET time; another week's row and an
        // earnings row are not read.
        assert!(
            reg["CAL-KR-CPI-1103"]
                .label
                .contains("국내 지표 일정 — 2026-11-03 08:00 KST")
        );
        let nfp = &reg["CAL-US-NFP-1106"];
        assert!(
            nfp.label.contains("2026-11-06 22:30 KST (08:30 ET)"),
            "{}",
            nfp.label
        );
        assert!(
            nfp.display
                .contains("이전값 없음 — 원천 일정 행에 이전값(previous) 없음")
        );
        assert!(
            reg["CAL-KR-CPI-1103"]
                .display
                .contains("이전값 없음 — 국장 공식 일정")
        );
        assert_eq!(reg["CAL-US-PPI-1105-PREV"].number(), Some(0.4));
        assert!(!reg.contains_key("CAL-US-CPI-1014"));
        assert!(!reg.keys().any(|k| k.contains("AAPL")));
        // The unanswered model with its cause.
        assert_eq!(
            missing("sector_flow:").map(String::as_str),
            Some("sector_flow: 데스크에 닿지 못함 — timed out")
        );
        assert!(reg.contains_key("SETUP-PB_PULL"));
        assert!(facts.text.contains("## 이번 주 지표 일정"));
        assert!(facts.text.contains("[읽지 못한 입력]"));
        assert_eq!(facts.hash.len(), 64);
        assert!(facts.missing.iter().all(|m| !m.starts_with("evidence:")));

        // The US read: the US rows only, in ET.
        let us = market(
            MarketId::Us,
            session,
            &desk_models(),
            &[],
            monday_morning_us(),
        )
        .expect("facts");
        let reg = us.registry();
        assert!(
            reg["CAL-US-NFP-1106"]
                .label
                .contains("2026-11-06 08:30 ET (22:30 KST)")
        );
        assert!(!reg.contains_key("CAL-KR-CPI-1103"));
        assert!(reg.contains_key("STRIP-US_SPY-CHG"));
        assert!(!reg.contains_key("STRIP-KOSPI-CHG"));
        assert!(!reg.contains_key("MACRO-KR_RATE_KTB_3Y"));
        assert!(reg.contains_key("MACRO-US_RATE_UST_2S10S"));
        assert!(!reg.contains_key("OPT-K200-PC-OI"));

        // No model at all: each is a missing line.
        let none = market(
            MarketId::Kr,
            session,
            &DeskModels::default(),
            &[],
            monday_morning_us(),
        )
        .expect("facts");
        for (name, _) in DESK_MODELS {
            assert!(
                none.missing
                    .iter()
                    .any(|m| m == &format!("{name}: 데스크가 답하지 않음")),
                "{name}: {:?}",
                none.missing
            );
        }
    }

    fn candidate_with(basis: Value) -> Candidate {
        Candidate {
            market: MarketId::Kr,
            session: chrono::NaiveDate::from_ymd_opt(2026, 11, 2).expect("d"),
            symbol: "005930".into(),
            setup: "PB_PULL".into(),
            strategies: vec!["S06@1.6.0".into()],
            card_grade: "A".into(),
            score_ppm: 700_000,
            s_ppm: None,
            p_ppm: None,
            w_ppm: None,
            indicators: json!([]),
            scenario: json!({"coordinates": {}}),
            stock_grade: "S".into(),
            stock_grade_basis: basis,
            gate_verdict: None,
            gate_codes: None,
        }
    }

    #[test]
    fn the_stock_grade_states_its_coverage_used_and_missing_items() {
        let facts_of = |basis: Value| -> Vec<Evidence> {
            let mut items = Items::new(0);
            trade_items(
                &mut items,
                &candidate_with(basis),
                Some(100.0),
                Unit::Krw,
                0,
            );
            items.evidence
        };
        let find = |ev: &[Evidence], id: &str| ev.iter().find(|e| e.id == id).cloned();
        let row = facts_of(json!({"from": "ROW", "basis": {
            "score_ppm": 810_000, "coverage_ppm": 900_000, "rule_id": "r",
            "used": ["earn_growth", "catalyst_filing"],
            "missing": [{"id": "news_tone", "cause": "NO_NEWS_ROWS"}],
            "record": "FILL", "cause": null, "story_session": "2026-10-30", "as_of_ns": 5}}));
        let coverage = find(&row, "TRD-STOCK-COVERAGE").expect("coverage");
        assert_eq!(coverage.number(), Some(90.0));
        for words in [
            "종목 등급 S",
            "반영 항목: 실적 성장(영업이익 전년 대비), 호재 공시(최근 5세션)",
            "빠진 항목: 뉴스 어조 — 최근 3일 호재·악재가 평소보다 많은 정도 (NO_NEWS_ROWS)",
            "등급 보완 기록(FILL) · 판정 세션 2026-10-30",
        ] {
            assert!(
                coverage.label.contains(words),
                "{words}: {}",
                coverage.label
            );
        }
        assert_eq!(
            find(&row, "TRD-STOCK-SCORE").and_then(|e| e.number()),
            Some(81.0)
        );
        let record = facts_of(json!({"from": "RECORD 2026-11-01", "story_ppm": 800_000,
            "coverage_ppm": 700_000, "items": [
                {"item": "earn_growth", "weight_ppm": 1, "state": "PRESENT"},
                {"item": "theme_lead", "weight_ppm": 1, "state": "MISSING", "cause": "NO_THEME"}]}));
        let coverage = find(&record, "TRD-STOCK-COVERAGE").expect("coverage");
        assert_eq!(coverage.number(), Some(70.0));
        assert!(coverage.label.contains("주도 테마 편입 (NO_THEME)"));
        assert!(coverage.label.contains("등급 보완 기록 (2026-11-01)"));
        let none = facts_of(json!({"from": "NONE", "cause": "NO_ROW_GRADE_NO_RECORD"}));
        assert_eq!(
            find(&none, "TRD-STOCK-COVERAGE").map(|e| e.display),
            Some("반영 비중 없음 — NO_ROW_GRADE_NO_RECORD".to_owned())
        );
    }
}
