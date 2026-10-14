//! The company report's layout (`plan/impl/COMPANY-REPORT.md` §1-1, lead 08 2026-10-14): the
//! contract the desk builds against — every section's tables, each table's rows and columns and
//! the kind of value in a cell — fixed before the sentences, in a broker report's order: opinion,
//! key points and the scenario fair value; results, consensus revisions and surprises; the three
//! statements and the quality of earnings; the business; the multiple bands, peers and the DCF /
//! S-RIM sensitivities; shareholder return and ownership (US 13F and Form 4); dilution and
//! overhang; flows, positioning and the chart; the event calendar; the risks.
//!
//! # Closed
//!
//! A bundle (`company_report_bundle.v1`) holds every table of its market here, in this order and
//! no other, with exactly these rows ([`Rows::Fixed`], [`Rows::Grid`]) or one row per item
//! ([`Rows::Keyed`]), and these columns. A table of another market is absent, never an empty one.
//! A cell is an evidence id or a blank with its cause. The builder's last step is [`shape`]: a
//! table it could not make at all is present with its typed cause (`Table::blank`, its first
//! missing input's) and every cell blank; a fixed row it did not make is present with every cell
//! blank. [`conform`] names every departure; the builder refuses a bundle with one.
//!
//! # Ids
//!
//! A cell's address is `<table>.<row>.<column>` (`earnings_annual.revenue.2025A`,
//! `peers.000660.per`, `dcf_sensitivity.r+1.c-1`) — the desk keys cells by it. A keyed row's id
//! is the item's own identity where it has one (a ticker, a filing's receipt number, a holder's
//! name), else its ordinal in the order the bundle states. The evidence a cell shows is the
//! builder's per-fact id (`FIN-2025A-REVENUE`, `VAL-PER`, `PEER-000660-PER`): one fact, one id,
//! cited by every table that shows it and by the sentences; uppercase, `-`-joined, the input's
//! prefix first, the same for the same data.
//!
//! # Render kinds (the desk's)
//!
//! [`Render::PeriodGrid`] periods across (oldest first, estimates last), measures down;
//! [`Render::Scenario`] bear / base / bull across; [`Render::Stats`] a label → value list (one or
//! a few value columns); [`Render::Matrix`] a sensitivity grid (the axes' values in the row and
//! column labels the bundle states, the base at `r0` / `c0`); [`Render::List`] one row per item,
//! typed columns. A cell's [`CellKind`] tells the desk how to align and format it: its column's
//! when the column states one, else its row's, else the table's ([`cell_kind`]); the evidence's
//! `unit` agrees with it ([`unit_fits`]).
//!
//! # The opinion
//!
//! The investment opinion is the LLM's: `stance` on the cover's `VIEW` sentences
//! (`contract::Stance` — 매수 관점 / 관망 / 비중 축소 관점, one per horizon), shown as 'LLM 의견
//! — 봇 판단과 무관'. The desk makes no rating of its own (AGENTS §3).

use std::collections::BTreeSet;

use serde::Serialize;
use serde_json::{Value, json};

use super::contract::{Bundle, Cause, Cell, Column, Row, SECTIONS, Table, Unit};

/// The layout's revision: bumped with any change of a table, a row or a column.
pub const LAYOUT_REVISION: &str = "report-layout.2026-10-15.2";

/// The layout document's schema ([`document`]).
pub const LAYOUT_SCHEMA: &str = "report_layout.v1";

/// How the desk draws a table (module doc, "Render kinds").
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Render {
    /// Periods across, measures down.
    PeriodGrid,
    /// Bear / base / bull across.
    Scenario,
    /// A label → value list.
    Stats,
    /// A sensitivity grid.
    Matrix,
    /// One row per item, typed columns.
    List,
}

/// The markets a table or a row is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Markets {
    /// KR and US.
    Both,
    /// KR only.
    Kr,
    /// US only.
    Us,
}

impl Markets {
    /// Whether `market` (`KR` | `US`) is one of these.
    pub fn includes(self, market: &str) -> bool {
        match self {
            Markets::Both => true,
            Markets::Kr => market == "KR",
            Markets::Us => market == "US",
        }
    }
}

/// What a cell holds (module doc, "Render kinds").
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CellKind {
    /// An amount in the market's currency (`KRW` / `USD`).
    Money,
    /// A per-share amount in the market's currency (`KRW` / `USD`).
    PerShare,
    /// A percentage (12.3 = 12.3 %).
    Pct,
    /// Percentage points.
    Pp,
    /// Basis points.
    Bp,
    /// A multiple (8.5 = 8.5배).
    Multiple,
    /// A number of shares.
    Shares,
    /// A count.
    Count,
    /// A number of days.
    Days,
    /// Text.
    Text,
    /// A date (`YYYY-MM-DD`).
    Date,
    /// A disclosure category code of the disclosure kernel (`stock_strategy::disclosure`,
    /// `rights_issue` …), text evidence: a screen draws it in its words through the desk glossary's
    /// `disclosureCategory` — the one table of those words (lead 6e 2026-10-14).
    DisclosureCategory,
}

/// Whether evidence in `unit` fits a cell of `kind` in `market` (module doc, "Render kinds").
pub fn unit_fits(kind: CellKind, unit: Unit, market: &str) -> bool {
    let currency = if market == "US" { Unit::Usd } else { Unit::Krw };
    match kind {
        CellKind::Money | CellKind::PerShare => unit == currency,
        CellKind::Pct => unit == Unit::Pct,
        CellKind::Pp => unit == Unit::Pp,
        CellKind::Bp => unit == Unit::Bp,
        CellKind::Multiple => unit == Unit::Multiple,
        CellKind::Shares => unit == Unit::Shares,
        CellKind::Count => unit == Unit::Count,
        CellKind::Days => unit == Unit::Days,
        CellKind::Text | CellKind::DisclosureCategory => unit == Unit::Text,
        CellKind::Date => unit == Unit::Date,
    }
}

/// A row or a column of the layout.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct Field {
    /// Its id (the cell address's part).
    pub id: &'static str,
    /// Its label.
    pub label: &'static str,
    /// What its cells hold; `None` = the other axis says.
    pub kind: Option<CellKind>,
    /// The markets it is for.
    pub markets: Markets,
}

const fn f(id: &'static str, label: &'static str, kind: CellKind) -> Field {
    Field {
        id,
        label,
        kind: Some(kind),
        markets: Markets::Both,
    }
}

const fn kr(id: &'static str, label: &'static str, kind: CellKind) -> Field {
    Field {
        id,
        label,
        kind: Some(kind),
        markets: Markets::Kr,
    }
}

const fn us(id: &'static str, label: &'static str, kind: CellKind) -> Field {
    Field {
        id,
        label,
        kind: Some(kind),
        markets: Markets::Us,
    }
}

const fn axis(id: &'static str, label: &'static str) -> Field {
    Field {
        id,
        label,
        kind: None,
        markets: Markets::Both,
    }
}

/// A table's columns.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Columns {
    /// Fiscal years, oldest first: at most `actual` reported (`2025A`), then at most `estimate`
    /// consensus years (`2026E`).
    Annual {
        /// Reported years, at most.
        actual: usize,
        /// Consensus years after them, at most.
        estimate: usize,
    },
    /// Quarters, oldest first: at most `actual` reported (`2025Q2`), then at most `estimate`
    /// consensus quarters (`2026Q1E`).
    Quarters {
        /// Reported quarters, at most.
        actual: usize,
        /// Consensus quarters after them, at most.
        estimate: usize,
    },
    /// `bear`, `base`, `bull`.
    Scenarios,
    /// These columns, in order (the market's).
    Fixed {
        /// The columns.
        columns: &'static [Field],
    },
    /// A sensitivity grid's column axis: `c-<k>` … `c0` … `c+<k>` (`steps` = 2k + 1), each
    /// labelled by the bundle with the axis value at that step.
    Grid {
        /// What varies across.
        axis: &'static str,
        /// Steps (odd: the base in the middle).
        steps: usize,
    },
}

/// A table's rows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Rows {
    /// These rows, in order (the market's).
    Fixed {
        /// The rows.
        rows: &'static [Field],
    },
    /// One row per item (module doc, "Ids": `key` names it), at most `max`, in the order the
    /// bundle states; none = the input has no such item.
    Keyed {
        /// What names a row.
        key: &'static str,
        /// The most rows.
        max: usize,
    },
    /// A sensitivity grid's row axis: `r-<k>` … `r0` … `r+<k>`, labelled as [`Columns::Grid`].
    Grid {
        /// What varies down.
        axis: &'static str,
        /// Steps (odd).
        steps: usize,
    },
}

/// One table of the layout.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct TableSpec {
    /// The table id.
    pub id: &'static str,
    /// The section it belongs to.
    pub section: &'static str,
    /// Its title.
    pub title: &'static str,
    /// How the desk draws it.
    pub render: Render,
    /// The markets it is for.
    pub markets: Markets,
    /// The bundle inputs its cells read (its blanks carry their cause).
    pub inputs: &'static [&'static str],
    /// Its columns.
    pub columns: Columns,
    /// Its rows.
    pub rows: Rows,
    /// What every cell holds when neither axis says (a sensitivity grid).
    pub kind: Option<CellKind>,
}

// ── the layout ───────────────────────────────────────────────────────────────────────────────

const VALUE: &[Field] = &[axis("value", "값")];

const COVER_SNAPSHOT: &[Field] = &[
    f("price", "현재가", CellKind::PerShare),
    f("market_cap", "시가총액", CellKind::Money),
    f("shares_outstanding", "상장주식수", CellKind::Shares),
    f("high_52w", "52주 최고", CellKind::PerShare),
    f("low_52w", "52주 최저", CellKind::PerShare),
    f("position_52w", "52주 위치", CellKind::Pct),
    f("value_traded_20d", "20일 평균 거래대금", CellKind::Money),
    f("per", "PER", CellKind::Multiple),
    f("pbr", "PBR", CellKind::Multiple),
    f("dividend_yield", "배당수익률", CellKind::Pct),
    kr("foreign_ownership", "외국인 지분율", CellKind::Pct),
];

const FAIR_VALUE: &[Field] = &[
    f("fair", "적정가 (방법별 값의 중앙값)", CellKind::PerShare),
    f("gap", "현재가 대비 괴리", CellKind::Pct),
];

const ASSUMPTIONS: &[Field] = &[
    f("rf", "무위험금리", CellKind::Pct),
    f("erp", "주식 위험 프리미엄 (ERP)", CellKind::Pct),
    f("beta", "베타 (지수 대비)", CellKind::Multiple),
    f("ke", "자기자본비용 (CAPM)", CellKind::Pct),
    f("tax", "법정 세율", CellKind::Pct),
    f("kd", "세전 타인자본비용", CellKind::Pct),
    f("wacc", "가중평균자본비용 (WACC)", CellKind::Pct),
    f("g", "영구성장률", CellKind::Pct),
    f("growth", "명시 기간 성장률", CellKind::Pct),
];

const EARNINGS_ROWS: &[Field] = &[
    f("revenue", "매출", CellKind::Money),
    f("operating_profit", "영업이익", CellKind::Money),
    f("net_income", "순이익 (지배)", CellKind::Money),
    f("eps", "EPS", CellKind::PerShare),
    f("opm", "영업이익률", CellKind::Pct),
    f("npm", "순이익률", CellKind::Pct),
    f("revenue_yoy", "매출 YoY", CellKind::Pct),
    f("operating_profit_yoy", "영업이익 YoY", CellKind::Pct),
    f("eps_yoy", "EPS YoY", CellKind::Pct),
];

const CONSENSUS_ROWS: &[Field] = &[
    f("revenue_fy1", "올해 매출 전망", CellKind::Money),
    f(
        "operating_profit_fy1",
        "올해 영업이익 전망",
        CellKind::Money,
    ),
    f("eps_fy1", "올해 EPS 전망", CellKind::PerShare),
    f("eps_fy2", "내년 EPS 전망", CellKind::PerShare),
    f("target_price_avg", "목표가 평균", CellKind::PerShare),
    f("target_price_high", "목표가 최고", CellKind::PerShare),
    f("target_price_low", "목표가 최저", CellKind::PerShare),
    f("firms", "증권사 수", CellKind::Count),
    f("buy", "매수 의견", CellKind::Count),
    f("hold", "중립 의견", CellKind::Count),
    f("sell", "매도 의견", CellKind::Count),
];

const CONSENSUS_COLS: &[Field] = &[
    axis("now", "현재"),
    axis("w1", "1주 전"),
    axis("m1", "1개월 전"),
    axis("m3", "3개월 전"),
    f("change_m1", "1개월 변화율", CellKind::Pct),
];

const SURPRISE_COLS: &[Field] = &[
    f("announced_on", "발표일", CellKind::Date),
    f("operating_profit", "영업이익 실적", CellKind::Money),
    f(
        "operating_profit_consensus",
        "영업이익 컨센서스",
        CellKind::Money,
    ),
    f(
        "operating_profit_surprise",
        "영업이익 서프라이즈",
        CellKind::Pct,
    ),
    f("eps", "EPS 실적", CellKind::PerShare),
    f("eps_consensus", "EPS 컨센서스", CellKind::PerShare),
    f("eps_surprise", "EPS 서프라이즈", CellKind::Pct),
];

const INCOME_STATEMENT: &[Field] = &[
    f("revenue", "매출", CellKind::Money),
    f("cost_of_sales", "매출원가", CellKind::Money),
    f("gross_profit", "매출총이익", CellKind::Money),
    f("sga", "판매비와관리비", CellKind::Money),
    f("operating_profit", "영업이익", CellKind::Money),
    f("interest_expense", "이자비용", CellKind::Money),
    f("pretax_income", "법인세차감전이익", CellKind::Money),
    f("income_tax", "법인세", CellKind::Money),
    f("net_income", "당기순이익", CellKind::Money),
    f("net_income_controlling", "지배주주 순이익", CellKind::Money),
    f("depreciation", "감가상각비", CellKind::Money),
    f("ebitda", "EBITDA", CellKind::Money),
];

const BALANCE_SHEET: &[Field] = &[
    f("cash_and_equivalents", "현금성자산", CellKind::Money),
    f("receivables", "매출채권", CellKind::Money),
    f("inventory", "재고자산", CellKind::Money),
    f("current_assets", "유동자산", CellKind::Money),
    f("ppe", "유형자산", CellKind::Money),
    f("intangibles", "무형자산", CellKind::Money),
    f("total_assets", "자산총계", CellKind::Money),
    f("payables", "매입채무", CellKind::Money),
    f("short_term_debt", "단기 차입", CellKind::Money),
    f("long_term_debt", "장기 차입", CellKind::Money),
    f("debt", "이자부 차입금", CellKind::Money),
    f("total_liabilities", "부채총계", CellKind::Money),
    f("total_equity", "자본총계", CellKind::Money),
    f("equity_controlling", "지배주주 자본", CellKind::Money),
    f("net_debt", "순차입금", CellKind::Money),
];

const CASH_FLOW: &[Field] = &[
    f("operating_cash_flow", "영업활동 현금흐름", CellKind::Money),
    f("capex", "설비투자", CellKind::Money),
    f("free_cash_flow", "잉여현금흐름 (FCF)", CellKind::Money),
    f("investing_cash_flow", "투자활동 현금흐름", CellKind::Money),
    f("financing_cash_flow", "재무활동 현금흐름", CellKind::Money),
    f("dividends_paid", "배당금 지급", CellKind::Money),
    f("buybacks", "자기주식 취득", CellKind::Money),
    f("net_borrowing", "차입 순증감", CellKind::Money),
];

const EARNINGS_QUALITY: &[Field] = &[
    f("ocf_to_ni", "영업현금흐름 / 순이익", CellKind::Multiple),
    f("accruals", "발생액 비율", CellKind::Pct),
    f("fcf_conversion", "FCF 전환율", CellKind::Pct),
    f("dso", "매출채권 회전일수", CellKind::Days),
    f("dio", "재고 회전일수", CellKind::Days),
    f("dpo", "매입채무 회전일수", CellKind::Days),
    f("working_capital_days", "운전자본 회전일수", CellKind::Days),
    f(
        "capex_to_depreciation",
        "설비투자 / 감가상각",
        CellKind::Multiple,
    ),
    f("interest_coverage", "이자보상배율", CellKind::Multiple),
    f("debt_ratio", "부채비율", CellKind::Pct),
    f("current_ratio", "유동비율", CellKind::Pct),
    f(
        "net_debt_to_ebitda",
        "순차입금 / EBITDA",
        CellKind::Multiple,
    ),
    f("roe", "ROE", CellKind::Pct),
    f("roic", "ROIC", CellKind::Pct),
];

const PROFILE: &[Field] = &[
    f("exchange", "시장", CellKind::Text),
    f("sector", "업종", CellKind::Text),
    f("industry", "산업", CellKind::Text),
    f("listed_on", "상장일", CellKind::Date),
    f("fiscal_year_end", "결산월", CellKind::Text),
    f("employees", "임직원 수", CellKind::Count),
    f("description", "사업 개요", CellKind::Text),
];

const SEGMENT_COLS: &[Field] = &[
    f("revenue", "매출 (최근 연도)", CellKind::Money),
    f("revenue_share", "매출 비중", CellKind::Pct),
    f("revenue_yoy", "매출 YoY", CellKind::Pct),
    f("operating_profit", "영업이익", CellKind::Money),
    f("operating_margin", "영업이익률", CellKind::Pct),
];

const RELATION_COLS: &[Field] = &[
    f("relation", "관계 (고객 / 공급사)", CellKind::Text),
    f("share", "비중", CellKind::Pct),
    f("stated_on", "공시일", CellKind::Date),
];

/// What every multiple of the report divides (lead 08 2026-10-14, G4: one valuation, its basis
/// named — the price and its day, the per-share figures and their periods).
const VALUATION_BASIS: &[Field] = &[
    f("price", "기준 가격", CellKind::PerShare),
    f("price_on", "기준 가격 날짜", CellKind::Date),
    f("eps", "기준 EPS (지배)", CellKind::PerShare),
    f("eps_period", "EPS 기간 (TTM / 회계연도)", CellKind::Text),
    f("bps", "기준 BPS (지배)", CellKind::PerShare),
    f("bps_on", "BPS 기준일", CellKind::Date),
    f("sps", "기준 주당 매출", CellKind::PerShare),
    f("sps_period", "매출 기간 (TTM / 회계연도)", CellKind::Text),
];

const MULTIPLE_ROWS: &[Field] = &[
    f("per", "PER", CellKind::Multiple),
    f("pbr", "PBR", CellKind::Multiple),
    f("psr", "PSR", CellKind::Multiple),
    f("ev_ebitda", "EV/EBITDA", CellKind::Multiple),
];

const MULTIPLE_COLS: &[Field] = &[
    axis("current", "현재"),
    axis("min", "밴드 최저"),
    axis("p25", "밴드 25%"),
    axis("median", "밴드 중앙"),
    axis("p75", "밴드 75%"),
    axis("max", "밴드 최고"),
    f("percentile", "현재 분위", CellKind::Pct),
];

const PEER_COLS: &[Field] = &[
    f("market_cap", "시가총액", CellKind::Money),
    f("per", "PER", CellKind::Multiple),
    f("pbr", "PBR", CellKind::Multiple),
    f("psr", "PSR", CellKind::Multiple),
    f("roe", "ROE", CellKind::Pct),
    f("operating_margin", "영업이익률", CellKind::Pct),
    f("revenue_yoy", "매출 YoY", CellKind::Pct),
];

const METHOD_ROWS: &[Field] = &[
    f("dcf", "DCF (FCF 2단계)", CellKind::PerShare),
    f("srim", "S-RIM (잔여이익)", CellKind::PerShare),
    f("per_band", "PER 밴드 × EPS", CellKind::PerShare),
    f("pbr_band", "PBR 밴드 × BPS", CellKind::PerShare),
];

const DIVIDEND_ROWS: &[Field] = &[
    f("dps", "주당 배당", CellKind::PerShare),
    f("payout", "배당성향", CellKind::Pct),
    f("dividend_yield", "배당수익률", CellKind::Pct),
    f("dividends_total", "배당 총액", CellKind::Money),
    f("buyback_amount", "자기주식 취득", CellKind::Money),
    f("buyback_cancelled", "자기주식 소각", CellKind::Money),
    f("shareholder_yield", "주주환원 수익률", CellKind::Pct),
];

const HOLDER_COLS: &[Field] = &[
    f("relation", "관계", CellKind::Text),
    f("shares", "주식 수", CellKind::Shares),
    f("stake", "지분율", CellKind::Pct),
    f("change", "직전 보고 대비", CellKind::Pp),
    f("as_of", "기준일", CellKind::Date),
];

const INSIDER_COLS: &[Field] = &[
    f("traded_on", "거래일", CellKind::Date),
    f("person", "보고자", CellKind::Text),
    f("role", "지위", CellKind::Text),
    f(
        "transaction",
        "거래 (매수 / 매도 / 부여 / 행사)",
        CellKind::Text,
    ),
    f("shares", "주식 수", CellKind::Shares),
    f("price", "단가", CellKind::PerShare),
    f("value", "금액", CellKind::Money),
    f("holding_after", "거래 후 보유", CellKind::Shares),
];

/// A fund's position as its latest N-PORT report states it (US, `stock_analysis::nport_models`):
/// shares, the stake in the shares outstanding, the change against the fund's own previous report,
/// the position's weight in the fund, the value, the change in words, the report date.
const FUND_HOLDER_COLS: &[Field] = &[
    f("shares", "보유 주식 수", CellKind::Shares),
    f("stake", "지분율", CellKind::Pct),
    f("change_shares", "직전 보고 대비", CellKind::Shares),
    f("weight_in_fund", "펀드 내 비중", CellKind::Pct),
    f("value", "평가액", CellKind::Money),
    f("status", "변화", CellKind::Text),
    f("reported_for", "보고일", CellKind::Date),
];

const INSTITUTION_COLS: &[Field] = &[
    f("shares", "보유 주식 수", CellKind::Shares),
    f("stake", "지분율", CellKind::Pct),
    f("change_shares", "직전 분기 대비", CellKind::Shares),
    f("value", "평가액", CellKind::Money),
    f("reported_for", "보고 분기말", CellKind::Date),
];

const OVERHANG: &[Field] = &[
    f("potential_shares", "잠재 주식 수 합계", CellKind::Shares),
    f("potential_dilution", "잠재 희석률", CellKind::Pct),
    f("next_conversion_on", "다음 전환 가능일", CellKind::Date),
    f("next_lockup_on", "다음 보호예수 해제일", CellKind::Date),
];

const CONVERTIBLE_COLS: &[Field] = &[
    f("instrument", "종류 (CB / BW / EB)", CellKind::Text),
    f("issued_on", "발행일", CellKind::Date),
    f("outstanding", "미전환 잔액", CellKind::Money),
    f("conversion_price", "현 전환가", CellKind::PerShare),
    f("refix_floor", "리픽싱 하한", CellKind::PerShare),
    f("convertible_from", "전환 가능일", CellKind::Date),
    f("matures_on", "만기", CellKind::Date),
    f("shares_if_converted", "전환 시 주식 수", CellKind::Shares),
    f("dilution", "희석률", CellKind::Pct),
];

const ISSUE_COLS: &[Field] = &[
    f("decided_on", "결정일", CellKind::Date),
    f("method", "방식", CellKind::Text),
    f("shares", "주식 수", CellKind::Shares),
    f("price", "발행가", CellKind::PerShare),
    f("amount", "금액", CellKind::Money),
    f("dilution", "희석률", CellKind::Pct),
];

const LOCKUP_COLS: &[Field] = &[
    f("released_on", "해제일", CellKind::Date),
    f("holder_kind", "대상", CellKind::Text),
    f("shares", "주식 수", CellKind::Shares),
    f("share_of_listed", "상장주식 대비", CellKind::Pct),
];

const PERFORMANCE_ROWS: &[Field] = &[
    axis("w1", "1주"),
    axis("m1", "1개월"),
    axis("m3", "3개월"),
    axis("m6", "6개월"),
    axis("y1", "1년"),
    axis("ytd", "연초 이후"),
];

const PERFORMANCE_COLS: &[Field] = &[
    f("absolute", "주가", CellKind::Pct),
    f("vs_index", "지수 대비", CellKind::Pp),
    f("vs_sector", "업종 대비", CellKind::Pp),
];

const FLOW_ROWS: &[Field] = &[
    axis("foreign", "외국인"),
    axis("institution", "기관"),
    axis("individual", "개인"),
    axis("pension", "연기금"),
    axis("investment_trust", "투신"),
];

const FLOW_COLS: &[Field] = &[
    f("d5", "5거래일 순매수", CellKind::Money),
    f("d20", "20거래일 순매수", CellKind::Money),
    f("d60", "60거래일 순매수", CellKind::Money),
];

const POSITIONING: &[Field] = &[
    kr("foreign_limit_used", "외국인 한도 소진율", CellKind::Pct),
    kr("short_balance", "공매도 잔고", CellKind::Shares),
    kr("short_balance_ratio", "공매도 잔고 비율", CellKind::Pct),
    kr("loan_balance", "대차 잔고", CellKind::Shares),
    kr("credit_ratio", "신용 잔고율", CellKind::Pct),
    us("short_interest", "공매도 잔고 (FINRA)", CellKind::Shares),
    us("days_to_cover", "상환 일수", CellKind::Days),
    us("short_volume_ratio", "공매도 거래 비중", CellKind::Pct),
];

const CHART_COLS: &[Field] = &[
    f("setup", "셋업 · 타이밍 · 플레이북", CellKind::Text),
    f("entry", "진입", CellKind::PerShare),
    f("hard_stop", "손절", CellKind::PerShare),
    f("invalidation", "구조 무효", CellKind::PerShare),
    f("target", "목표", CellKind::PerShare),
];

const CHART_LEVELS: &[Field] = &[
    f("judged_on", "판정 봉", CellKind::Date),
    f("last_close", "판정 가격", CellKind::PerShare),
    f(
        "support_bands",
        "지지 띠 수 (러너 CONFLUENCE)",
        CellKind::Count,
    ),
    f("support_hi", "가까운 지지 띠 상단", CellKind::PerShare),
    f("support_lo", "가까운 지지 띠 하단", CellKind::PerShare),
    f(
        "nearest_distance",
        "가장 가까운 셋업 진입선까지 (ATR 배)",
        CellKind::Multiple,
    ),
    f("absent_setups", "구조가 서지 않은 셋업 수", CellKind::Count),
];

const CALENDAR_COLS: &[Field] = &[
    f("date", "날짜", CellKind::Date),
    f("event", "이벤트", CellKind::Text),
    f("detail", "내용", CellKind::Text),
    f("basis", "확정 / 추정", CellKind::Text),
];

/// A risk a filing names (RPT-N6): the heading it is under (KR 사업위험 · 회사위험 · 기타위험, or
/// 재무위험 관리 for a 사업보고서's risk-management item; the 10-K's category), its heading, the
/// start of its text, the document.
const RISK_FACTOR_COLS: &[Field] = &[
    f("category", "구분", CellKind::Text),
    f("title", "위험 요인", CellKind::Text),
    f("excerpt", "원문 발췌", CellKind::Text),
    f("source", "출처 문서", CellKind::Text),
];

/// A filing's row (lead 08 2026-10-14, G11·G12): the disclosure kernel's category
/// (`stock_strategy::disclosure`, read from the public title — no runner state) and its effect in
/// words, and whether the local model's digest of it is ready or why not.
const DISCLOSURE_COLS: &[Field] = &[
    f("filed_on", "날짜", CellKind::Date),
    f("title", "제목", CellKind::Text),
    f("category", "분류", CellKind::DisclosureCategory),
    f(
        "effect",
        "규칙 효과 (차단 · 청산 · 동결 · 경고 · 촉매 · 제외)",
        CellKind::Text,
    ),
    f("digest", "요지 상태", CellKind::Text),
];

/// Every table, in report order (module doc).
pub const TABLES: &[TableSpec] = &[
    // cover — 투자 요약
    TableSpec {
        id: "cover_snapshot",
        section: "cover",
        title: "주가 정보",
        render: Render::Stats,
        markets: Markets::Both,
        inputs: &["quote", "valuation", "dividends", "shorting"],
        columns: Columns::Fixed { columns: VALUE },
        rows: Rows::Fixed {
            rows: COVER_SNAPSHOT,
        },
        kind: None,
    },
    TableSpec {
        id: "cover_fair_value",
        section: "cover",
        title: "시나리오별 적정가",
        render: Render::Scenario,
        markets: Markets::Both,
        inputs: &["quote", "valuation"],
        columns: Columns::Scenarios,
        rows: Rows::Fixed { rows: FAIR_VALUE },
        kind: None,
    },
    TableSpec {
        id: "valuation_assumptions",
        section: "cover",
        title: "가정 (값 · 출처 · 시점)",
        render: Render::Stats,
        markets: Markets::Both,
        inputs: &["valuation"],
        columns: Columns::Fixed { columns: VALUE },
        rows: Rows::Fixed { rows: ASSUMPTIONS },
        kind: None,
    },
    // earnings — 실적
    TableSpec {
        id: "earnings_annual",
        section: "earnings",
        title: "연간 실적과 전망",
        render: Render::PeriodGrid,
        markets: Markets::Both,
        inputs: &["financials_annual", "consensus"],
        columns: Columns::Annual {
            actual: 5,
            estimate: 2,
        },
        rows: Rows::Fixed {
            rows: EARNINGS_ROWS,
        },
        kind: None,
    },
    TableSpec {
        id: "earnings_quarterly",
        section: "earnings",
        title: "분기 실적",
        render: Render::PeriodGrid,
        markets: Markets::Both,
        inputs: &["financials_quarterly", "consensus"],
        columns: Columns::Quarters {
            actual: 8,
            estimate: 1,
        },
        rows: Rows::Fixed {
            rows: EARNINGS_ROWS,
        },
        kind: None,
    },
    TableSpec {
        id: "consensus_revisions",
        section: "earnings",
        title: "컨센서스와 수정 추이",
        render: Render::Stats,
        markets: Markets::Both,
        inputs: &["consensus"],
        columns: Columns::Fixed {
            columns: CONSENSUS_COLS,
        },
        rows: Rows::Fixed {
            rows: CONSENSUS_ROWS,
        },
        kind: None,
    },
    TableSpec {
        id: "earnings_surprises",
        section: "earnings",
        title: "실적 서프라이즈 (분기)",
        render: Render::List,
        markets: Markets::Both,
        inputs: &["consensus", "financials_quarterly"],
        columns: Columns::Fixed {
            columns: SURPRISE_COLS,
        },
        rows: Rows::Keyed {
            key: "period",
            max: 8,
        },
        kind: None,
    },
    // statements — 재무제표 요약
    TableSpec {
        id: "income_statement",
        section: "statements",
        title: "손익계산서",
        render: Render::PeriodGrid,
        markets: Markets::Both,
        inputs: &["statements", "financials_annual"],
        columns: Columns::Annual {
            actual: 5,
            estimate: 0,
        },
        rows: Rows::Fixed {
            rows: INCOME_STATEMENT,
        },
        kind: None,
    },
    TableSpec {
        id: "balance_sheet",
        section: "statements",
        title: "재무상태표",
        render: Render::PeriodGrid,
        markets: Markets::Both,
        inputs: &["statements", "financials_annual"],
        columns: Columns::Annual {
            actual: 5,
            estimate: 0,
        },
        rows: Rows::Fixed {
            rows: BALANCE_SHEET,
        },
        kind: None,
    },
    TableSpec {
        id: "cash_flow",
        section: "statements",
        title: "현금흐름표",
        render: Render::PeriodGrid,
        markets: Markets::Both,
        inputs: &["statements", "financials_annual"],
        columns: Columns::Annual {
            actual: 5,
            estimate: 0,
        },
        rows: Rows::Fixed { rows: CASH_FLOW },
        kind: None,
    },
    TableSpec {
        id: "earnings_quality",
        section: "statements",
        title: "이익의 질 · 재무 체력",
        render: Render::PeriodGrid,
        markets: Markets::Both,
        inputs: &["statements", "financials_annual"],
        columns: Columns::Annual {
            actual: 5,
            estimate: 0,
        },
        rows: Rows::Fixed {
            rows: EARNINGS_QUALITY,
        },
        kind: None,
    },
    // business — 사업
    TableSpec {
        id: "profile",
        section: "business",
        title: "기업 개요",
        render: Render::Stats,
        markets: Markets::Both,
        inputs: &["profile"],
        columns: Columns::Fixed { columns: VALUE },
        rows: Rows::Fixed { rows: PROFILE },
        kind: None,
    },
    TableSpec {
        id: "segments",
        section: "business",
        title: "부문별 실적",
        render: Render::List,
        markets: Markets::Both,
        inputs: &["segments"],
        columns: Columns::Fixed {
            columns: SEGMENT_COLS,
        },
        rows: Rows::Keyed {
            key: "segment",
            max: 12,
        },
        kind: None,
    },
    TableSpec {
        id: "relations",
        section: "business",
        title: "주요 고객 · 공급사",
        render: Render::List,
        markets: Markets::Both,
        inputs: &["relations"],
        columns: Columns::Fixed {
            columns: RELATION_COLS,
        },
        rows: Rows::Keyed {
            key: "counterparty",
            max: 12,
        },
        kind: None,
    },
    // valuation — 밸류에이션
    TableSpec {
        id: "valuation_basis",
        section: "valuation",
        title: "배수의 기준 (가격 · 주당 값 · 기간)",
        render: Render::Stats,
        markets: Markets::Both,
        inputs: &[
            "quote",
            "valuation",
            "financials_annual",
            "financials_quarterly",
        ],
        columns: Columns::Fixed { columns: VALUE },
        rows: Rows::Fixed {
            rows: VALUATION_BASIS,
        },
        kind: None,
    },
    TableSpec {
        id: "multiples",
        section: "valuation",
        title: "배수 — 현재와 밴드",
        render: Render::Stats,
        markets: Markets::Both,
        inputs: &["valuation", "valuation_history"],
        columns: Columns::Fixed {
            columns: MULTIPLE_COLS,
        },
        rows: Rows::Fixed {
            rows: MULTIPLE_ROWS,
        },
        kind: None,
    },
    TableSpec {
        id: "peers",
        section: "valuation",
        title: "피어 비교 (첫 행 = 이 종목)",
        render: Render::List,
        markets: Markets::Both,
        inputs: &["peers", "valuation", "quote", "financials_annual"],
        columns: Columns::Fixed { columns: PEER_COLS },
        rows: Rows::Keyed {
            key: "ticker",
            max: 11,
        },
        kind: None,
    },
    TableSpec {
        id: "valuation_methods",
        section: "valuation",
        title: "내재가치 — 방법별 주당가치",
        render: Render::Scenario,
        markets: Markets::Both,
        inputs: &["valuation", "valuation_history"],
        columns: Columns::Scenarios,
        rows: Rows::Fixed { rows: METHOD_ROWS },
        kind: None,
    },
    TableSpec {
        id: "dcf_sensitivity",
        section: "valuation",
        title: "DCF 민감도 — WACC × 영구성장률 (주당가치)",
        render: Render::Matrix,
        markets: Markets::Both,
        inputs: &["valuation"],
        columns: Columns::Grid {
            axis: "g",
            steps: 5,
        },
        rows: Rows::Grid {
            axis: "wacc",
            steps: 5,
        },
        kind: Some(CellKind::PerShare),
    },
    TableSpec {
        id: "rim_sensitivity",
        section: "valuation",
        title: "S-RIM 민감도 — 자기자본비용 × 초과이익 지속계수 (주당가치)",
        render: Render::Matrix,
        markets: Markets::Both,
        inputs: &["valuation"],
        columns: Columns::Grid {
            axis: "persistence",
            steps: 5,
        },
        rows: Rows::Grid {
            axis: "ke",
            steps: 5,
        },
        kind: Some(CellKind::PerShare),
    },
    // shareholder — 주주환원·지배구조
    TableSpec {
        id: "dividends",
        section: "shareholder",
        title: "배당 · 자기주식",
        render: Render::PeriodGrid,
        markets: Markets::Both,
        inputs: &["dividends", "ownership"],
        columns: Columns::Annual {
            actual: 5,
            estimate: 0,
        },
        rows: Rows::Fixed {
            rows: DIVIDEND_ROWS,
        },
        kind: None,
    },
    TableSpec {
        id: "major_holders",
        section: "shareholder",
        title: "주요 주주 (최대주주 · 특수관계인 · 5% 이상)",
        render: Render::List,
        markets: Markets::Both,
        inputs: &["ownership"],
        columns: Columns::Fixed {
            columns: HOLDER_COLS,
        },
        rows: Rows::Keyed {
            key: "holder",
            max: 15,
        },
        kind: None,
    },
    TableSpec {
        id: "insider_trades",
        section: "shareholder",
        title: "임원 · 주요주주 거래 (KR 소유상황 보고 / US Form 4)",
        render: Render::List,
        markets: Markets::Both,
        inputs: &["ownership"],
        columns: Columns::Fixed {
            columns: INSIDER_COLS,
        },
        rows: Rows::Keyed {
            key: "filing",
            max: 20,
        },
        kind: None,
    },
    TableSpec {
        id: "institutional_holders",
        section: "shareholder",
        title: "기관 보유 (13F)",
        render: Render::List,
        markets: Markets::Us,
        inputs: &["ownership"],
        columns: Columns::Fixed {
            columns: INSTITUTION_COLS,
        },
        rows: Rows::Keyed {
            key: "holder",
            max: 15,
        },
        kind: None,
    },
    TableSpec {
        id: "fund_holders",
        section: "shareholder",
        title: "펀드 보유 (N-PORT)",
        render: Render::List,
        markets: Markets::Us,
        inputs: &["nport"],
        columns: Columns::Fixed {
            columns: FUND_HOLDER_COLS,
        },
        rows: Rows::Keyed {
            key: "holder",
            max: 15,
        },
        kind: None,
    },
    // dilution — 희석·오버행
    TableSpec {
        id: "overhang",
        section: "dilution",
        title: "오버행 요약",
        render: Render::Stats,
        markets: Markets::Both,
        // The next lockup release is the KSD schedule's (G7), the lockups table's own fact.
        inputs: &["dilution", "calendar"],
        columns: Columns::Fixed { columns: VALUE },
        rows: Rows::Fixed { rows: OVERHANG },
        kind: None,
    },
    TableSpec {
        id: "convertibles",
        section: "dilution",
        title: "전환사채 · 신주인수권부사채 · 교환사채",
        render: Render::List,
        markets: Markets::Both,
        inputs: &["dilution"],
        columns: Columns::Fixed {
            columns: CONVERTIBLE_COLS,
        },
        rows: Rows::Keyed {
            key: "filing",
            max: 12,
        },
        kind: None,
    },
    TableSpec {
        id: "equity_issues",
        section: "dilution",
        title: "유상증자",
        render: Render::List,
        markets: Markets::Both,
        inputs: &["dilution"],
        columns: Columns::Fixed {
            columns: ISSUE_COLS,
        },
        rows: Rows::Keyed {
            key: "filing",
            max: 10,
        },
        kind: None,
    },
    TableSpec {
        id: "lockups",
        section: "dilution",
        title: "보호예수 해제 일정",
        render: Render::List,
        markets: Markets::Both,
        inputs: &["dilution", "calendar"],
        columns: Columns::Fixed {
            columns: LOCKUP_COLS,
        },
        rows: Rows::Keyed {
            key: "release",
            max: 12,
        },
        kind: None,
    },
    // market — 수급·시장
    TableSpec {
        id: "price_performance",
        section: "market",
        title: "주가 수익률",
        render: Render::Stats,
        markets: Markets::Both,
        inputs: &["quote", "sector"],
        columns: Columns::Fixed {
            columns: PERFORMANCE_COLS,
        },
        rows: Rows::Fixed {
            rows: PERFORMANCE_ROWS,
        },
        kind: None,
    },
    TableSpec {
        id: "flows",
        section: "market",
        title: "투자자별 순매수",
        render: Render::Stats,
        markets: Markets::Kr,
        inputs: &["flows"],
        columns: Columns::Fixed { columns: FLOW_COLS },
        rows: Rows::Fixed { rows: FLOW_ROWS },
        kind: None,
    },
    TableSpec {
        id: "positioning",
        section: "market",
        title: "공매도 · 대차 · 신용",
        render: Render::Stats,
        markets: Markets::Both,
        inputs: &["shorting"],
        columns: Columns::Fixed { columns: VALUE },
        rows: Rows::Fixed { rows: POSITIONING },
        kind: None,
    },
    TableSpec {
        id: "chart",
        section: "market",
        title: "차트 시나리오 (데스크 DESK_PATTERN, 표시 전용)",
        render: Render::List,
        markets: Markets::Both,
        inputs: &["chart"],
        columns: Columns::Fixed {
            columns: CHART_COLS,
        },
        rows: Rows::Keyed {
            key: "scenario",
            max: 9,
        },
        kind: None,
    },
    TableSpec {
        id: "chart_levels",
        section: "market",
        title: "차트 레벨",
        render: Render::Stats,
        markets: Markets::Both,
        inputs: &["chart"],
        columns: Columns::Fixed { columns: VALUE },
        rows: Rows::Fixed { rows: CHART_LEVELS },
        kind: None,
    },
    // calendar — 이벤트 달력
    TableSpec {
        id: "calendar",
        section: "calendar",
        title: "이벤트 달력",
        render: Render::List,
        markets: Markets::Both,
        inputs: &["calendar"],
        columns: Columns::Fixed {
            columns: CALENDAR_COLS,
        },
        rows: Rows::Keyed {
            key: "event",
            max: 20,
        },
        kind: None,
    },
    // risks — 리스크
    TableSpec {
        id: "risk_factors",
        section: "risks",
        title: "위험 요인 (증권신고서 · 사업보고서 / 10-K Item 1A)",
        render: Render::List,
        markets: Markets::Both,
        inputs: &["risk_factors"],
        columns: Columns::Fixed {
            columns: RISK_FACTOR_COLS,
        },
        rows: Rows::Keyed {
            key: "factor",
            max: 15,
        },
        kind: None,
    },
    TableSpec {
        id: "risk_disclosures",
        section: "risks",
        title: "공시 · 뉴스",
        render: Render::List,
        markets: Markets::Both,
        inputs: &["disclosures", "news"],
        columns: Columns::Fixed {
            columns: DISCLOSURE_COLS,
        },
        rows: Rows::Keyed {
            key: "filing",
            max: 20,
        },
        kind: None,
    },
];

/// The tables of `market`, in report order.
pub fn tables_of(market: &str) -> impl Iterator<Item = &'static TableSpec> {
    TABLES.iter().filter(move |t| t.markets.includes(market))
}

/// The table `id`, `None` outside the layout.
pub fn table_spec(id: &str) -> Option<&'static TableSpec> {
    TABLES.iter().find(|t| t.id == id)
}

/// A cell's address (module doc, "Ids").
pub fn cell_address(table: &str, row: &str, column: &str) -> String {
    format!("{table}.{row}.{column}")
}

/// Grid ids `<prefix>-<k>` … `<prefix>0` … `<prefix>+<k>` for `steps` (odd).
pub fn grid_ids(prefix: char, steps: usize) -> Vec<String> {
    let half = (steps / 2) as i64;
    (-half..=half)
        .map(|k| {
            if k > 0 {
                format!("{prefix}+{k}")
            } else {
                format!("{prefix}{k}")
            }
        })
        .collect()
}

/// The rows of `spec` for `market` the layout names: `(id, label)` — a grid's ids labelled with
/// themselves (the bundle states the axis values); `None` for keyed rows.
pub fn fixed_rows(spec: &TableSpec, market: &str) -> Option<Vec<(String, String)>> {
    match spec.rows {
        Rows::Fixed { rows } => Some(
            rows.iter()
                .filter(|r| r.markets.includes(market))
                .map(|r| (r.id.to_owned(), r.label.to_owned()))
                .collect(),
        ),
        Rows::Grid { steps, .. } => Some(
            grid_ids('r', steps)
                .into_iter()
                .map(|id| (id.clone(), id))
                .collect(),
        ),
        Rows::Keyed { .. } => None,
    }
}

/// The columns of `spec` for `market` the layout names: `(id, label)` — a grid's ids labelled
/// with themselves; `None` for period columns (the bundle's fiscal years and quarters).
pub fn fixed_columns(spec: &TableSpec, market: &str) -> Option<Vec<(String, String)>> {
    match spec.columns {
        Columns::Fixed { columns } => Some(
            columns
                .iter()
                .filter(|c| c.markets.includes(market))
                .map(|c| (c.id.to_owned(), c.label.to_owned()))
                .collect(),
        ),
        Columns::Scenarios => Some(
            [("bear", "약세"), ("base", "기본"), ("bull", "강세")]
                .iter()
                .map(|(id, label)| ((*id).to_owned(), (*label).to_owned()))
                .collect(),
        ),
        Columns::Grid { steps, .. } => Some(
            grid_ids('c', steps)
                .into_iter()
                .map(|id| (id.clone(), id))
                .collect(),
        ),
        Columns::Annual { .. } | Columns::Quarters { .. } => None,
    }
}

/// What the cell `row` × `column` of `spec` holds (module doc, "Render kinds"): the column's
/// kind, else the row's, else the table's.
pub fn cell_kind(spec: &TableSpec, row: &str, column: &str) -> Option<CellKind> {
    let of = |fields: &[Field], id: &str| {
        fields
            .iter()
            .find(|field| field.id == id)
            .and_then(|field| field.kind)
    };
    let by_column = match spec.columns {
        Columns::Fixed { columns } => of(columns, column),
        _ => None,
    };
    let by_row = match spec.rows {
        Rows::Fixed { rows } => of(rows, row),
        _ => None,
    };
    by_column.or(by_row).or(spec.kind)
}

/// `id` read as a period column of `columns`: `Some(false)` reported (`2025A`, `2025Q2`),
/// `Some(true)` consensus (`2026E`, `2026Q1E`), `None` outside the grammar.
fn period_column(columns: Columns, id: &str) -> Option<bool> {
    let year = |s: &str| s.len() == 4 && s.bytes().all(|b| b.is_ascii_digit());
    match columns {
        Columns::Annual { .. } => match id.split_at_checked(4)? {
            (y, "A") if year(y) => Some(false),
            (y, "E") if year(y) => Some(true),
            _ => None,
        },
        Columns::Quarters { .. } => {
            let (base, estimate) = match id.strip_suffix('E') {
                Some(base) => (base, true),
                None => (id, false),
            };
            match base.split_at_checked(4)? {
                (y, "Q1" | "Q2" | "Q3" | "Q4") if year(y) => Some(estimate),
                _ => None,
            }
        }
        _ => None,
    }
}

// ── conformance ──────────────────────────────────────────────────────────────────────────────

/// A way a bundle departs from the layout.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Violation {
    /// The table (`-` for the bundle).
    pub table: String,
    /// What is wrong.
    pub detail: String,
}

fn violation(table: &str, detail: impl Into<String>) -> Violation {
    Violation {
        table: table.to_owned(),
        detail: detail.into(),
    }
}

/// Every way `bundle` departs from the layout of its market (module doc, "Closed"): a missing,
/// extra or misplaced table; a section, inputs, rows or columns not the layout's; period columns
/// out of their grammar, count or order; a keyed row twice or past the most; a row whose cells do
/// not match its columns; a cell citing evidence the bundle does not register, of an input the
/// table does not read, or in a unit its kind does not take.
pub fn conform(bundle: &Bundle) -> Vec<Violation> {
    let mut out = Vec::new();
    let market = bundle.market.as_str();
    if market != "KR" && market != "US" {
        out.push(violation("-", format!("market {market:?} is not KR or US")));
        return out;
    }
    let registry = bundle.registry();
    let want: Vec<&str> = tables_of(market).map(|t| t.id).collect();
    let got: Vec<&str> = bundle.tables.iter().map(|t| t.id.as_str()).collect();
    if want != got {
        out.push(violation(
            "-",
            format!("tables {got:?} — the layout's for {market} are {want:?}"),
        ));
    }
    for table in &bundle.tables {
        let Some(spec) = tables_of(market).find(|t| t.id == table.id) else {
            continue;
        };
        if table.section != spec.section {
            out.push(violation(
                &table.id,
                format!(
                    "section {} — the layout's is {}",
                    table.section, spec.section
                ),
            ));
        }
        if table.inputs != spec.inputs {
            out.push(violation(
                &table.id,
                format!(
                    "inputs {:?} — the layout's are {:?}",
                    table.inputs, spec.inputs
                ),
            ));
        }
        // Columns.
        let columns: Vec<&str> = table.columns.iter().map(|c| c.id.as_str()).collect();
        match fixed_columns(spec, market) {
            Some(want) => {
                let want: Vec<&str> = want.iter().map(|(id, _)| id.as_str()).collect();
                if columns != want {
                    out.push(violation(
                        &table.id,
                        format!("columns {columns:?} — the layout's are {want:?}"),
                    ));
                }
            }
            None => {
                let (actual, estimate) = match spec.columns {
                    Columns::Annual { actual, estimate }
                    | Columns::Quarters { actual, estimate } => (actual, estimate),
                    _ => (0, 0),
                };
                let read: Vec<Option<bool>> = columns
                    .iter()
                    .map(|id| period_column(spec.columns, id))
                    .collect();
                let reported = read.iter().filter(|e| **e == Some(false)).count();
                let estimated = read.iter().filter(|e| **e == Some(true)).count();
                // Reported before consensus, oldest first, none twice.
                let ordered = read.windows(2).all(|w| w[0] <= w[1])
                    && columns.windows(2).all(|w| w[0] < w[1]);
                if read.contains(&None) || reported > actual || estimated > estimate || !ordered {
                    out.push(violation(
                        &table.id,
                        format!(
                            "period columns {columns:?}: at most {actual} reported then \
                             {estimate} consensus, oldest first, of the layout's grammar"
                        ),
                    ));
                }
            }
        }
        // Rows.
        let rows: Vec<&str> = table.rows.iter().map(|r| r.id.as_str()).collect();
        match (spec.rows, fixed_rows(spec, market)) {
            (Rows::Keyed { max, .. }, _) => {
                if rows.len() > max {
                    out.push(violation(
                        &table.id,
                        format!("{} rows — the layout's most is {max}", rows.len()),
                    ));
                }
                let mut seen = BTreeSet::new();
                if let Some(twice) = rows.iter().find(|id| !seen.insert(**id)) {
                    out.push(violation(&table.id, format!("row {twice} twice")));
                }
            }
            (_, want) => {
                let want: Vec<String> = want.unwrap_or_default().into_iter().map(|r| r.0).collect();
                if rows != want.iter().map(String::as_str).collect::<Vec<_>>() {
                    out.push(violation(
                        &table.id,
                        format!("rows {rows:?} — the layout's are {want:?}"),
                    ));
                }
            }
        }
        // Cells.
        for row in &table.rows {
            if row.cells.len() != table.columns.len() {
                out.push(violation(
                    &table.id,
                    format!(
                        "row {}: {} cells for {} columns",
                        row.id,
                        row.cells.len(),
                        table.columns.len()
                    ),
                ));
                continue;
            }
            for (cell, column) in row.cells.iter().zip(&table.columns) {
                let Cell::Evidence { evidence_id } = cell else {
                    continue;
                };
                let at = cell_address(&table.id, &row.id, &column.id);
                let Some(evidence) = registry.get(evidence_id.as_str()) else {
                    out.push(violation(
                        &table.id,
                        format!("{at} cites {evidence_id}, not registered"),
                    ));
                    continue;
                };
                if !table.inputs.contains(&evidence.input) {
                    out.push(violation(
                        &table.id,
                        format!(
                            "{at} cites {evidence_id} of input {} — the table reads {:?}",
                            evidence.input, table.inputs
                        ),
                    ));
                }
                if let Some(kind) = cell_kind(spec, &row.id, &column.id)
                    && !unit_fits(kind, evidence.unit, market)
                {
                    out.push(violation(
                        &table.id,
                        format!(
                            "{at} cites {evidence_id} in {:?}, the cell holds {kind:?}",
                            evidence.unit
                        ),
                    ));
                }
            }
        }
    }
    out
}

// ── shaping ──────────────────────────────────────────────────────────────────────────────────

/// The cause of `spec`'s first missing input, `None` when every input it reads is present.
fn missing_cause(spec: &TableSpec, bundle: &Bundle) -> Option<Cause> {
    spec.inputs
        .iter()
        .filter_map(|id| bundle.inputs.iter().find(|state| state.id == *id))
        .find_map(|state| state.cause.clone())
}

/// The cause of a blank of `spec` the builder did not fill: its first missing input's, else
/// `LAYOUT_NOT_BUILT` (every input present and the builder does not fill it — a builder gap,
/// never a data gap).
fn blank_cause(spec: &TableSpec, bundle: &Bundle, what: &str) -> Cause {
    missing_cause(spec, bundle).unwrap_or_else(|| Cause {
        code: "LAYOUT_NOT_BUILT".to_owned(),
        detail: format!("{} {what}: 묶음 빌더가 채우지 않음", spec.id),
    })
}

/// Puts `bundle`'s tables in the layout of its market (module doc, "Closed"), in order: a table
/// the builder did not make is present with the layout's columns and fixed rows, every cell
/// blank, and `blank` = the cause of its first missing input; a keyed table without rows takes
/// that cause too when an input is missing (no rows with every input present = no such item); a
/// fixed or grid row the builder did not make is present, every cell blank with that cause.
/// Tables and rows outside the layout are kept, after the layout's, for [`conform`] to name —
/// shaping never hides a builder's departure.
pub fn shape(bundle: &mut Bundle) {
    let market = bundle.market.clone();
    let mut built: Vec<Table> = std::mem::take(&mut bundle.tables);
    let mut out: Vec<Table> = Vec::new();
    for spec in tables_of(&market) {
        let mut table = match built.iter().position(|t| t.id == spec.id) {
            Some(at) => built.remove(at),
            None => Table {
                id: spec.id.to_owned(),
                section: spec.section.to_owned(),
                title: spec.title.to_owned(),
                inputs: spec.inputs.iter().map(|s| (*s).to_owned()).collect(),
                columns: fixed_columns(spec, &market)
                    .unwrap_or_default()
                    .into_iter()
                    .map(|(id, label)| Column { id, label })
                    .collect(),
                rows: Vec::new(),
                note: None,
                blank: Some(blank_cause(spec, bundle, "표")),
            },
        };
        if let Some(wanted) = fixed_rows(spec, &market) {
            let width = table.columns.len();
            let mut rows: Vec<Row> = Vec::new();
            for (id, label) in wanted {
                match table.rows.iter().position(|r| r.id == id) {
                    Some(at) => rows.push(table.rows.remove(at)),
                    None => {
                        let cause = blank_cause(spec, bundle, &format!("행 {id}"));
                        rows.push(Row {
                            id,
                            label,
                            cells: vec![Cell::Blank { blank: cause }; width],
                        });
                    }
                }
            }
            rows.append(&mut table.rows);
            table.rows = rows;
        } else if table.rows.is_empty() && table.blank.is_none() {
            table.blank = missing_cause(spec, bundle);
        }
        out.push(table);
    }
    out.append(&mut built);
    bundle.tables = out;
}

// ── the layout document ──────────────────────────────────────────────────────────────────────

/// The layout as the desk reads it ([`LAYOUT_SCHEMA`]): the sections in order, each with its
/// tables (render kind, markets, inputs, columns, rows, cell kinds), and the grammar of ids,
/// periods, grids, cell kinds, blanks and the opinion (module doc).
pub fn document() -> Value {
    let sections: Vec<Value> = SECTIONS
        .iter()
        .map(|(id, title)| {
            let tables: Vec<&TableSpec> = TABLES.iter().filter(|t| t.section == *id).collect();
            json!({"id": id, "title": title, "tables": tables})
        })
        .collect();
    json!({
        "schema": LAYOUT_SCHEMA,
        "layout_revision": LAYOUT_REVISION,
        "cell_address": "<table>.<row>.<column>",
        "evidence_id": "the builder's per-fact id (FIN-2025A-REVENUE): one fact, one id, cited by \
                        every table that shows it and by the sentences",
        "keyed_row_id": "the item's own identity (ticker, receipt number, holder), else its \
                         ordinal in the order the bundle states",
        "period_columns": {
            "ANNUAL": "<YYYY>A reported, then <YYYY>E consensus; oldest first",
            "QUARTERS": "<YYYY>Q<n> reported, then <YYYY>Q<n>E consensus; oldest first"
        },
        "grid_ids": {
            "rows": "r-2 … r0 … r+2",
            "columns": "c-2 … c0 … c+2",
            "labels": "the axis value at each step, stated by the bundle; r0 / c0 = the base"
        },
        "cell_kind": "the column's kind, else the row's, else the table's",
        "cell_kind_units": {
            "money": "KRW (KR) / USD (US)",
            "per_share": "KRW (KR) / USD (US)",
            "pct": "pct", "pp": "pp", "bp": "bp", "multiple": "multiple", "shares": "shares",
            "count": "count", "days": "days", "text": "text", "date": "date"
        },
        "blank": "a cell {\"blank\": {code, detail}}; a table the builder could not make has \
                  blank = its first missing input's cause and every cell blank",
        "stance": {
            "on": "the cover's VIEW sentences, one per horizon",
            "values": {"POSITIVE": "매수 관점", "NEUTRAL": "관망", "NEGATIVE": "비중 축소 관점"},
            "label": "LLM 의견 — 봇 판단과 무관"
        },
        "sections": sections
    })
}
