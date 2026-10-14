//! Valuation for the company report (`plan/impl/COMPANY-REPORT.md` §1 `cover`·`valuation`): pure
//! functions over filed numbers and stated assumptions. Every assumption is an input (grade D in
//! the report, from the dated table `config/report_valuation.v1.json`), never a constant here.
//!
//! | method | value per share |
//! |---|---|
//! | DCF (FCFF, two stages) | `(Σ FCFF_t/(1+WACC)^t + TV/(1+WACC)^N − net debt) / shares`, `TV = FCFF_N·(1+g)/(WACC−g)` |
//! | S-RIM (residual income, persistence ω) | `B₀ + B₀·(ROE−kₑ)·ω/(1+kₑ−ω)` per share — ω 1.0 / 0.9 / 0.8 = bull / base / bear |
//! | multiple band | the metric per share × the multiple's 75th / 50th / 25th percentile over five years |
//!
//! `kₑ = r_f + β·ERP` (CAPM); `WACC = E/(D+E)·kₑ + D/(D+E)·k_d·(1−t)`. β is the slope of the
//! instrument's weekly returns on its market index's ([`beta`]). Scenarios: each method gives a
//! bear / base / bull value; the report's range is the median of the methods per scenario
//! ([`scenario_range`]), and the gap is against the last close.
//!
//! A method that cannot run says why ([`Gap`]): a negative or missing input is a stated gap, never a
//! zero.
//!
//! **The multiples' basis** ([`basis`], G4 2026-10-14): what PER, PBR and PSR divide — one definition
//! that stage 1 (`compute`), the deep analysis (`stockcore.valuation_basis`), the report and the
//! desk all read, each figure named with its period:
//!
//! | figure | definition |
//! |---|---|
//! | price | the last **completed** D1 close, dated by the caller (never an intraday trade) |
//! | EPS | the trailing twelve months of the filed EPS attributable to the parent (KR 기본, US diluted) — `FY(N−1) + YTD(N, q) − YTD(N−1, q)` of the full statements ([`statement_figures`], lead 6e rule C 2026-10-14: filed per-share figures, no share-count approximation), when all three stand in one scope, the year-to-date pair a year apart and the fiscal year the one before the current year's start; else the latest fiscal year's filed EPS. The period says which (`최근 4분기(2026년 2분기까지: …)` / `FY2025 …`) |
//! | BPS | the latest balance sheet's equity attributable to the parent (the full statements' `equity_controlling`; without it the filed periods' equity — KR 자본총계 with non-controlling interests, said so) over the per-share count |
//! | SPS | the EPS year's revenue over the per-share count |
//! | per-share count | KR: the listed shares known at the instant less the treasury common shares of the latest report that stated them (자기주식 현황, lead 6e) — without one, the listed shares, said so (`TREASURY_SHARES_UNKNOWN`); US: the reporter's outstanding common count (SEC dei, treasury excluded) |
//!
//! PER, PBR and PSR = the price over each, blank with the gap when the figure is not positive.

use serde::{Deserialize, Serialize};

use crate::staging::PeriodRow;
use crate::statements::{Basis as Covers, Line, Scope, StatementRow};
use crate::time::date_label;

/// Why a method gives no value.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Gap {
    /// The code (`DCF_WACC_NOT_ABOVE_GROWTH`).
    pub code: &'static str,
    /// The detail.
    pub detail: String,
}

fn gap(code: &'static str, detail: impl Into<String>) -> Gap {
    Gap {
        code,
        detail: detail.into(),
    }
}

/// Finite and above zero.
fn positive(value: f64) -> bool {
    value.is_finite() && value > 0.0
}

/// `r_f + β·ERP`.
pub fn cost_of_equity(risk_free: f64, beta: f64, equity_premium: f64) -> f64 {
    risk_free + beta * equity_premium
}

/// The capital weights and costs of [`wacc`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CapitalInputs {
    /// Cost of equity (a fraction: 0.09 = 9 %).
    pub cost_of_equity: f64,
    /// Pre-tax cost of debt (a fraction).
    pub cost_of_debt: f64,
    /// Tax rate (a fraction).
    pub tax_rate: f64,
    /// Equity at market value.
    pub equity_value: f64,
    /// Interest-bearing debt.
    pub debt: f64,
}

/// The weighted average cost of capital; `Gap` without positive capital.
pub fn wacc(inputs: &CapitalInputs) -> Result<f64, Gap> {
    let total = inputs.equity_value + inputs.debt.max(0.0);
    if !positive(inputs.equity_value) || !total.is_finite() {
        return Err(gap("WACC_NO_EQUITY_VALUE", "시가총액이 없거나 0 이하"));
    }
    let debt = inputs.debt.max(0.0);
    Ok(inputs.equity_value / total * inputs.cost_of_equity
        + debt / total * inputs.cost_of_debt * (1.0 - inputs.tax_rate))
}

/// The inputs of the two-stage FCFF [`dcf`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DcfInputs {
    /// The base free cash flow to the firm (the last fiscal year's).
    pub fcff: f64,
    /// Growth of the explicit years (a fraction).
    pub growth: f64,
    /// Explicit years.
    pub years: u32,
    /// Terminal growth (a fraction).
    pub terminal_growth: f64,
    /// Discount rate (a fraction).
    pub wacc: f64,
    /// Net debt (debt − cash and short-term financial assets).
    pub net_debt: f64,
    /// Shares outstanding.
    pub shares: f64,
}

/// The DCF value per share.
pub fn dcf(inputs: &DcfInputs) -> Result<f64, Gap> {
    if !positive(inputs.fcff) {
        return Err(gap("DCF_FCFF_NOT_POSITIVE", "기준 FCF 가 0 이하"));
    }
    if !positive(inputs.wacc - inputs.terminal_growth) {
        return Err(gap(
            "DCF_WACC_NOT_ABOVE_GROWTH",
            "할인율이 영구 성장률보다 높지 않음",
        ));
    }
    if !positive(inputs.shares) {
        return Err(gap("DCF_NO_SHARES", "주식 수 없음"));
    }
    let mut present = 0.0;
    let mut flow = inputs.fcff;
    for t in 1..=inputs.years {
        flow *= 1.0 + inputs.growth;
        present += flow / (1.0 + inputs.wacc).powi(t as i32);
    }
    let terminal = flow * (1.0 + inputs.terminal_growth) / (inputs.wacc - inputs.terminal_growth);
    present += terminal / (1.0 + inputs.wacc).powi(inputs.years as i32);
    Ok((present - inputs.net_debt) / inputs.shares)
}

/// The S-RIM value per share: `B₀ + B₀·(ROE−kₑ)·ω/(1+kₑ−ω)` over shares.
pub fn s_rim(
    book_equity: f64,
    roe: f64,
    cost_of_equity: f64,
    persistence: f64,
    shares: f64,
) -> Result<f64, Gap> {
    if !positive(book_equity) {
        return Err(gap("RIM_BOOK_NOT_POSITIVE", "자본총계가 0 이하"));
    }
    if !positive(shares) {
        return Err(gap("RIM_NO_SHARES", "주식 수 없음"));
    }
    if !positive(1.0 + cost_of_equity - persistence) {
        return Err(gap(
            "RIM_PERSISTENCE_OUT_OF_RANGE",
            "지속계수가 1 + 자기자본비용 이상",
        ));
    }
    let residual = book_equity * (roe - cost_of_equity);
    Ok((book_equity + residual * persistence / (1.0 + cost_of_equity - persistence)) / shares)
}

/// The `q`-quantile (0–1) of `values` by linear interpolation; `None` when empty.
pub fn quantile(values: &[f64], q: f64) -> Option<f64> {
    let mut sorted: Vec<f64> = values.iter().copied().filter(|v| v.is_finite()).collect();
    if sorted.is_empty() {
        return None;
    }
    sorted.sort_by(f64::total_cmp);
    let rank = q.clamp(0.0, 1.0) * (sorted.len() - 1) as f64;
    let low = rank.floor() as usize;
    let high = rank.ceil() as usize;
    Some(sorted[low] + (sorted[high] - sorted[low]) * (rank - low as f64))
}

/// Where `value` stands in `values`: the share of them at or below it, %.
pub fn percentile_rank(values: &[f64], value: f64) -> Option<f64> {
    let finite: Vec<f64> = values.iter().copied().filter(|v| v.is_finite()).collect();
    if finite.is_empty() || !value.is_finite() {
        return None;
    }
    let at_or_below = finite.iter().filter(|v| **v <= value).count();
    Some(at_or_below as f64 / finite.len() as f64 * 100.0)
}

/// The slope of `asset` returns on `market` returns (same length, aligned), with at least
/// `min_points` pairs.
pub fn beta(asset: &[f64], market: &[f64], min_points: usize) -> Result<f64, Gap> {
    let pairs: Vec<(f64, f64)> = asset
        .iter()
        .zip(market)
        .filter(|(a, m)| a.is_finite() && m.is_finite())
        .map(|(a, m)| (*a, *m))
        .collect();
    if pairs.len() < min_points.max(2) {
        return Err(gap(
            "BETA_SHORT_HISTORY",
            format!("수익률 쌍 {}개 < {min_points}", pairs.len()),
        ));
    }
    let n = pairs.len() as f64;
    let mean_a = pairs.iter().map(|(a, _)| a).sum::<f64>() / n;
    let mean_m = pairs.iter().map(|(_, m)| m).sum::<f64>() / n;
    let cov = pairs
        .iter()
        .map(|(a, m)| (a - mean_a) * (m - mean_m))
        .sum::<f64>();
    let var = pairs.iter().map(|(_, m)| (m - mean_m).powi(2)).sum::<f64>();
    if var <= 0.0 {
        return Err(gap("BETA_FLAT_MARKET", "지수 수익률 분산 0"));
    }
    Ok(cov / var)
}

/// One method's three scenario values per share.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MethodRange {
    /// The method id (`DCF`, `S_RIM`, `PER_BAND`, `PBR_BAND`, `EV_EBITDA_BAND`, `PSR_BAND`).
    pub method: String,
    /// Bear.
    pub bear: f64,
    /// Base.
    pub base: f64,
    /// Bull.
    pub bull: f64,
}

/// The report's fair-value range.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ScenarioRange {
    /// Median of the methods' bears.
    pub bear: f64,
    /// Median of the methods' bases.
    pub base: f64,
    /// Median of the methods' bulls.
    pub bull: f64,
    /// Methods that gave a value.
    pub methods: usize,
}

/// The median per scenario over the methods that gave a value; `Gap` with none.
pub fn scenario_range(methods: &[MethodRange]) -> Result<ScenarioRange, Gap> {
    if methods.is_empty() {
        return Err(gap("VALUATION_NO_METHOD", "값을 낸 평가 방법이 없음"));
    }
    let median = |pick: fn(&MethodRange) -> f64| {
        quantile(&methods.iter().map(pick).collect::<Vec<_>>(), 0.5).unwrap_or(f64::NAN)
    };
    Ok(ScenarioRange {
        bear: median(|m| m.bear),
        base: median(|m| m.base),
        bull: median(|m| m.bull),
        methods: methods.len(),
    })
}

/// `value` against `price`, %.
pub fn gap_pct(value: f64, price: f64) -> Option<f64> {
    (price > 0.0 && value.is_finite()).then(|| (value / price - 1.0) * 100.0)
}

// ── the multiples' basis (G4) ──────────────────────────────────────────────────────────────

/// How far a vendor's PBR (KIS `inquire-price`) may sit from the basis's before it is flagged, %.
pub const PBR_REFERENCE_TOLERANCE_PCT: f64 = 10.0;

/// The basis's PBR against a vendor's reference PBR: (deviation %, beyond
/// [`PBR_REFERENCE_TOLERANCE_PCT`]); `None` unless both are positive.
pub fn reference_deviation(pbr: f64, reference: f64) -> Option<(f64, bool)> {
    (positive(pbr) && positive(reference)).then(|| {
        let deviation = (pbr / reference - 1.0) * 100.0;
        (deviation, deviation.abs() > PBR_REFERENCE_TOLERANCE_PCT)
    })
}

/// One filed period as [`basis`] reads it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BasisPeriod {
    /// The filed label (`2025FY`, `2026Q2`).
    pub period: String,
    /// `ANNUAL` | `QUARTERLY`.
    pub period_type: String,
    /// Fiscal year.
    pub fiscal_year: i32,
    /// Fiscal quarter of a quarterly period.
    pub fiscal_quarter: Option<i32>,
    /// `CONSOLIDATED` | `SEPARATE` | `UNKNOWN`.
    pub statement_scope: String,
    /// ISO currency of the amounts.
    pub currency: String,
    /// The amounts' multiplier (EPS is stated per share, never multiplied).
    pub unit: i64,
    /// EPS as filed.
    pub eps: Option<f64>,
    /// The EPS spans the fiscal year (a SEC receipt proves its annual duration; a period without a
    /// receipt counts as its type says).
    pub eps_annual: bool,
    /// Total equity as filed (× `unit`).
    pub total_equity: Option<f64>,
    /// Revenue as filed (× `unit`).
    pub revenue: Option<f64>,
    /// The revenue spans the fiscal year (as `eps_annual`).
    pub revenue_annual: bool,
}

impl BasisPeriod {
    /// `p` as the basis reads it.
    pub fn of(p: &PeriodRow) -> BasisPeriod {
        let annual = p.period_type == "ANNUAL";
        BasisPeriod {
            period: p.period.clone(),
            period_type: p.period_type.clone(),
            fiscal_year: p.fiscal_year,
            fiscal_quarter: p.fiscal_quarter,
            statement_scope: p.statement_scope.clone(),
            currency: p.currency.clone(),
            unit: p.unit,
            eps: p.number("eps"),
            eps_annual: annual && p.same_flow_duration(&["eps"]),
            total_equity: p.number("total_equity"),
            revenue: p.number("revenue"),
            revenue_annual: annual && p.same_flow_duration(&["revenue"]),
        }
    }

    fn annual(&self) -> bool {
        self.period_type == "ANNUAL"
    }

    /// The balance sheet's end: a fiscal year ends with its fourth quarter.
    fn end_key(&self) -> (i32, i32) {
        (
            self.fiscal_year,
            if self.annual() {
                4
            } else {
                self.fiscal_quarter.unwrap_or(0)
            },
        )
    }
}

/// A per-share figure of the basis.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Figure {
    /// Its value, per share in the price's currency.
    pub value: f64,
    /// The index of the filed period (in [`basis`]'s input) it is of; `None` for a figure of the
    /// full statements ([`StatementFigures`]).
    pub period: Option<usize>,
    /// What it is, in the desk's words (`FY2025 EPS (지배 기본)`).
    pub basis: String,
    /// What the figure stands on that a reader must know (`TREASURY_SHARES_UNKNOWN`: the
    /// per-share count includes the treasury shares).
    pub caveat: Option<Gap>,
}

/// One figure of the full statements the basis reads.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Stated {
    /// The value: an amount in the price's currency, or a count of shares.
    pub value: f64,
    /// Its period end, `YYYY-MM-DD`.
    pub on: String,
    /// Its account and receipt.
    pub source: String,
}

/// The trailing twelve months' EPS (module doc, rule C).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TtmEps {
    /// `FY(N−1) + YTD(N, q) − YTD(N−1, q)`.
    pub value: f64,
    /// `최근 4분기(2026년 2분기까지: FY2025 + 2026 H1 − 2025 H1, 지배 기본 EPS)` — the desk's words
    /// (84: no code-like shorthand on screen).
    pub label: String,
    /// The last quarter's end, `YYYY-MM-DD`.
    pub through: String,
    /// The fiscal year label `FY(N−1)` is of: a filed fiscal year after it is newer than the TTM.
    pub base_fiscal_year: i32,
}

/// What the full statements give the basis ([`statement_figures`]).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct StatementFigures {
    /// The trailing twelve months' EPS, when all its parts stand.
    pub eps_ttm: Option<TtmEps>,
    /// The latest balance sheet's equity attributable to the parent.
    pub equity_controlling: Option<Stated>,
    /// The treasury common shares of the latest report that stated them (KR).
    pub treasury_shares: Option<Stated>,
}

/// The year-to-date word of a fiscal quarter.
fn ytd_word(quarter: i32) -> &'static str {
    match quarter {
        1 => "1Q",
        2 => "H1",
        3 => "9M",
        _ => "YTD",
    }
}

/// The scope a market's basis reads the full statements in: US GAAP; KR consolidated where the
/// filer has consolidated rows, else separate (the normaliser's order).
pub fn statements_scope(market: &str, seen: &[&StatementRow]) -> Scope {
    match market {
        "US" => Scope::UsGaap,
        _ if seen.iter().any(|row| row.scope == Scope::Cfs) => Scope::Cfs,
        _ => Scope::Ofs,
    }
}

/// The basis's figures of the full statements a reader sees (`statements::as_of`) in `scope`
/// (module doc): the TTM EPS, the latest controlling equity, the latest treasury count.
pub fn statement_figures(market: &str, scope: Scope, seen: &[&StatementRow]) -> StatementFigures {
    let currency = price_currency(market);
    let eps_line = if market == "US" {
        Line::EpsDiluted
    } else {
        Line::EpsBasic
    };
    let eps: Vec<&StatementRow> = seen
        .iter()
        .copied()
        .filter(|row| {
            row.line == eps_line
                && row.scope == scope
                && row.currency == currency
                && row.value.is_finite()
        })
        .collect();
    let cumulative = |row: &&&StatementRow| {
        matches!(
            (row.basis, row.fiscal_quarter),
            (Covers::FiledYtd, Some(2 | 3)) | (Covers::Filed3m, Some(1))
        )
    };
    let eps_ttm = (|| {
        let now = *eps
            .iter()
            .filter(cumulative)
            .max_by_key(|row| row.period_end)?;
        let quarter = now.fiscal_quarter?;
        if eps
            .iter()
            .any(|row| row.basis == Covers::FiledAnnual && row.period_end >= now.period_end)
        {
            return None;
        }
        let before = *eps
            .iter()
            .filter(cumulative)
            .filter(|row| {
                row.fiscal_quarter == Some(quarter)
                    && (357..=372).contains(&(now.period_end - row.period_end))
            })
            .max_by_key(|row| row.period_end)?;
        let year = *eps.iter().find(|row| {
            row.basis == Covers::FiledAnnual
                && row.period_start.is_some()
                && row.period_start == before.period_start
        })?;
        if now.period_start != Some(year.period_end + 1) {
            return None;
        }
        let kind = if market == "US" { "희석" } else { "기본" };
        Some(TtmEps {
            value: year.value + now.value - before.value,
            label: format!(
                "최근 4분기({}년 {quarter}분기까지: FY{} + {} {} − {} {}, 지배 {kind} EPS)",
                now.fiscal_year,
                year.fiscal_year,
                now.fiscal_year,
                ytd_word(quarter),
                before.fiscal_year,
                ytd_word(quarter)
            ),
            through: date_label(now.period_end),
            base_fiscal_year: year.fiscal_year,
        })
    })();
    let latest = |line: Line, scope: Scope| {
        seen.iter()
            .copied()
            .filter(|row| row.line == line && row.scope == scope && row.basis == Covers::Balance)
            .max_by_key(|row| row.period_end)
    };
    let stated = |row: &StatementRow| Stated {
        value: row.value,
        on: date_label(row.period_end),
        source: format!("{} · 접수 {}", row.source_account, row.source_revision),
    };
    StatementFigures {
        eps_ttm,
        equity_controlling: latest(Line::EquityControlling, scope)
            .filter(|row| row.currency == currency)
            .map(stated),
        treasury_shares: latest(Line::TreasurySharesCommon, Scope::Issuer).map(stated),
    }
}

/// EBITDA a reader sees in `scope` (EV/EBITDA's denominator): operating profit + D&A over the
/// trailing twelve months when both stand through the same quarter (`statements::ttm`), else over
/// the latest fiscal year both state; the D&A is the one line filed, else depreciation +
/// amortisation, else depreciation alone (said). With the words of what was read.
pub fn ebitda(seen: &[&StatementRow], scope: Scope) -> Option<(f64, String)> {
    use crate::statements::ttm;
    let words = |amortisation: bool, both: bool| {
        if both {
            "감가상각비·무형자산상각비 한 줄"
        } else if amortisation {
            "감가상각비 + 무형자산상각비"
        } else {
            "감가상각비만 — 무형자산상각비 미공시"
        }
    };
    if let Some(op) = ttm(seen, Line::OperatingProfit, scope) {
        let through = |t: &crate::statements::Ttm| t.end == op.end;
        let da = match ttm(seen, Line::DepreciationAmortisation, scope).filter(through) {
            Some(both) => Some((both.value, words(false, true))),
            None => ttm(seen, Line::Depreciation, scope)
                .filter(through)
                .map(
                    |dep| match ttm(seen, Line::Amortisation, scope).filter(through) {
                        Some(am) => (dep.value + am.value, words(true, false)),
                        None => (dep.value, words(false, false)),
                    },
                ),
        };
        if let Some((da, how)) = da {
            let (year, quarter) = op.through;
            return Some((
                op.value + da,
                format!("최근 4분기({year}년 {quarter}분기까지) 영업이익 + {how}"),
            ));
        }
    }
    let annual = |line: Line, end: i32| {
        seen.iter().copied().find(|row| {
            row.line == line
                && row.scope == scope
                && row.basis == Covers::FiledAnnual
                && row.period_end == end
        })
    };
    let mut years: Vec<&StatementRow> = seen
        .iter()
        .copied()
        .filter(|row| {
            row.line == Line::OperatingProfit
                && row.scope == scope
                && row.basis == Covers::FiledAnnual
        })
        .collect();
    years.sort_by_key(|row| std::cmp::Reverse(row.period_end));
    years.into_iter().find_map(|op| {
        let end = op.period_end;
        let (da, how) = match annual(Line::DepreciationAmortisation, end) {
            Some(both) => (both.value, words(false, true)),
            None => {
                let dep = annual(Line::Depreciation, end)?;
                match annual(Line::Amortisation, end) {
                    Some(am) => (dep.value + am.value, words(true, false)),
                    None => (dep.value, words(false, false)),
                }
            }
        };
        Some((
            op.value + da,
            format!("FY{} 영업이익 + {how}", op.fiscal_year),
        ))
    })
}

/// What the full statements give the basis for every instrument of `market` as of `day` (Date32,
/// a reader's `statements::as_of`): [`statement_figures`] in [`statements_scope`], one bucket at a
/// time; an instrument whose statements give nothing is absent.
///
/// # Errors
///
/// A bucket that cannot be read.
pub fn market_figures(
    lake: &std::path::Path,
    market: &str,
    day: i32,
) -> crate::error::Result<std::collections::HashMap<String, StatementFigures>> {
    let mut out = std::collections::HashMap::new();
    crate::statements::read_market(lake, market, |rows| {
        let mut by: std::collections::BTreeMap<&str, Vec<&StatementRow>> =
            std::collections::BTreeMap::new();
        for row in &rows {
            by.entry(row.instrument_id.as_str()).or_default().push(row);
        }
        for (instrument, rows) in by {
            let seen = crate::statements::as_of(rows, day);
            let figures = statement_figures(market, statements_scope(market, &seen), &seen);
            if figures != StatementFigures::default() {
                out.insert(instrument.to_owned(), figures);
            }
        }
        Ok(())
    })?;
    Ok(out)
}

/// The per-share count (module doc), its words and what it stands on.
fn per_share_count(
    market: &str,
    listed: Option<f64>,
    figures: Option<&StatementFigures>,
) -> (Option<f64>, String, Option<Gap>) {
    if market == "US" {
        return (listed, "주식수 (SEC 보고 유통주식수)".to_owned(), None);
    }
    let Some(listed) = listed else {
        return (None, "상장주식수".to_owned(), None);
    };
    match figures.and_then(|f| f.treasury_shares.as_ref()) {
        Some(treasury) if listed - treasury.value > 0.0 => (
            Some(listed - treasury.value),
            format!("(상장주식수 − 자기주식 {} 기말)", treasury.on),
            None,
        ),
        Some(treasury) => (
            Some(listed),
            "상장주식수 (자기주식 포함)".to_owned(),
            Some(gap(
                "TREASURY_SHARES_INCONSISTENT",
                format!(
                    "자기주식 {} ({} 기말)이 상장주식수 {listed} 이상 — 상장주식수(자기주식 포함) 기준",
                    treasury.value, treasury.on
                ),
            )),
        ),
        None => (
            Some(listed),
            "상장주식수 (자기주식 포함)".to_owned(),
            Some(gap(
                "TREASURY_SHARES_UNKNOWN",
                "자기주식 수 미확인(자기주식 현황 미기재·미수집) — 상장주식수(자기주식 포함) 기준",
            )),
        ),
    }
}

/// The multiples' basis ([`basis`]).
#[derive(Clone, Debug, PartialEq)]
pub struct Basis {
    /// The EPS.
    pub eps: Result<Figure, Gap>,
    /// The book value per share.
    pub bps: Result<Figure, Gap>,
    /// The revenue per share.
    pub sps: Result<Figure, Gap>,
    /// Price over EPS.
    pub per: Result<f64, Gap>,
    /// Price over BPS.
    pub pbr: Result<f64, Gap>,
    /// Price over SPS.
    pub psr: Result<f64, Gap>,
}

/// The price's currency in `market`.
fn price_currency(market: &str) -> &'static str {
    if market == "US" { "USD" } else { "KRW" }
}

/// The scope and currency guards every figure passes.
fn usable(p: &BasisPeriod, market: &str, what: &str) -> Result<(), Gap> {
    if p.statement_scope == "UNKNOWN" {
        return Err(gap(
            "SCOPE_UNKNOWN",
            format!("{} {what} 연결·개별 범위 미확인", p.period),
        ));
    }
    if p.currency != price_currency(market) {
        return Err(gap(
            "CURRENCY_MISMATCH",
            format!(
                "{} {what} 통화 {} ≠ 가격 통화 {} — 통화 불일치, 환산 근거 없음",
                p.period,
                p.currency,
                price_currency(market)
            ),
        ));
    }
    Ok(())
}

/// `price` over a figure, blank when the figure is not positive.
fn multiple(price: f64, figure: &Result<Figure, Gap>, name: &str) -> Result<f64, Gap> {
    let figure = figure.as_ref().map_err(Clone::clone)?;
    if !positive(figure.value) {
        return Err(gap(
            "FIGURE_NOT_POSITIVE",
            format!("{} 0 이하({}) — {name} 없음", figure.basis, figure.value),
        ));
    }
    Some(price / figure.value)
        .filter(|v| positive(*v))
        .ok_or_else(|| gap("NOT_COMPUTABLE", format!("{name} 산술 범위 밖")))
}

/// The multiples' basis of `market` (`KR` | `US`): the last completed close `price`, the listed
/// `shares` known at the instant, the `periods` known at the instant and what the full statements
/// give at the instant (`figures`, [`statement_figures`]; `None` = none read) (module doc, "The
/// multiples' basis").
pub fn basis(
    market: &str,
    price: f64,
    shares: Option<f64>,
    periods: &[BasisPeriod],
    figures: Option<&StatementFigures>,
) -> Basis {
    let (shares, shares_word, shares_caveat) =
        per_share_count(market, shares.filter(|s| positive(*s)), figures);
    let latest_annual = periods
        .iter()
        .enumerate()
        .filter(|(_, p)| p.annual())
        .max_by_key(|(_, p)| p.fiscal_year);
    let latest_balance = periods
        .iter()
        .enumerate()
        .filter(|(_, p)| p.total_equity.is_some())
        .max_by_key(|(_, p)| p.end_key());
    let no_annual = || gap("NO_ANNUAL_PERIOD", "공시 연간 재무 없음");
    let eps_word = if market == "US" {
        "EPS (희석, 지배)"
    } else {
        "EPS (지배 기본)"
    };
    let ttm = figures.and_then(|f| f.eps_ttm.as_ref()).filter(|ttm| {
        !periods
            .iter()
            .any(|p| p.annual() && p.fiscal_year > ttm.base_fiscal_year)
    });
    let eps = if let Some(ttm) = ttm {
        Ok(Figure {
            value: ttm.value,
            period: None,
            basis: ttm.label.clone(),
            caveat: None,
        })
    } else {
        latest_annual.ok_or_else(no_annual).and_then(|(i, p)| {
            usable(p, market, "EPS")?;
            let value = p
                .eps
                .filter(|v| v.is_finite())
                .ok_or_else(|| gap("EPS_NOT_FILED", format!("{} EPS 없음", p.period)))?;
            if !p.eps_annual {
                return Err(gap(
                    "EPS_PERIOD_UNVERIFIED",
                    format!("{} EPS 의 기간이 회계연도 전체로 확인되지 않음", p.period),
                ));
            }
            if market == "US" && p.unit != 1 {
                return Err(gap(
                    "EPS_UNIT_UNVERIFIED",
                    format!(
                        "{} EPS 의 주당 통화 단위 확인 필요 (unit {})",
                        p.period, p.unit
                    ),
                ));
            }
            Ok(Figure {
                value,
                period: Some(i),
                basis: format!("FY{} {eps_word}", p.fiscal_year),
                caveat: None,
            })
        })
    };
    let no_shares = || gap("SHARES_MISSING", "그날까지 알려진 상장주식수 없음");
    let equity_word = if market == "US" {
        "지배주주 자본"
    } else {
        "자본총계 (비지배 포함)"
    };
    let controlling = figures.and_then(|f| f.equity_controlling.as_ref());
    let bps = if let Some(equity) = controlling {
        shares.ok_or_else(no_shares).map(|shares| Figure {
            value: equity.value / shares,
            period: None,
            basis: format!("{} 말 지배주주 자본 ÷ {shares_word}", equity.on),
            caveat: shares_caveat.clone(),
        })
    } else {
        latest_balance
            .ok_or_else(|| gap("NO_BALANCE_SHEET", "공시 재무상태표 자본 없음"))
            .and_then(|(i, p)| {
                usable(p, market, "자본")?;
                let shares = shares.ok_or_else(no_shares)?;
                let equity = p.total_equity.unwrap_or(f64::NAN) * p.unit as f64;
                if !equity.is_finite() {
                    return Err(gap(
                        "NOT_COMPUTABLE",
                        format!("{} 자본 산술 범위 밖", p.period),
                    ));
                }
                Ok(Figure {
                    value: equity / shares,
                    period: Some(i),
                    basis: format!("{} 말 {equity_word} ÷ {shares_word}", p.period),
                    caveat: shares_caveat.clone(),
                })
            })
    };
    let sps = latest_annual.ok_or_else(no_annual).and_then(|(i, p)| {
        usable(p, market, "매출")?;
        let shares = shares.ok_or_else(no_shares)?;
        let revenue = p
            .revenue
            .filter(|v| v.is_finite())
            .ok_or_else(|| gap("REVENUE_NOT_FILED", format!("{} 매출 없음", p.period)))?;
        if !p.revenue_annual {
            return Err(gap(
                "REVENUE_PERIOD_UNVERIFIED",
                format!("{} 매출의 기간이 회계연도 전체로 확인되지 않음", p.period),
            ));
        }
        Ok(Figure {
            value: revenue * p.unit as f64 / shares,
            period: Some(i),
            basis: format!("FY{} 매출 ÷ {shares_word}", p.fiscal_year),
            caveat: shares_caveat.clone(),
        })
    });
    let price_ok = positive(price);
    let no_price = || gap("PRICE_MISSING", "완료 일봉 종가 없음");
    Basis {
        per: if price_ok {
            multiple(price, &eps, "PER")
        } else {
            Err(no_price())
        },
        pbr: if price_ok {
            multiple(price, &bps, "PBR")
        } else {
            Err(no_price())
        },
        psr: if price_ok {
            multiple(price, &sps, "PSR")
        } else {
            Err(no_price())
        },
        eps,
        bps,
        sps,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::statements::{Basis as Covers, Line, Scope, StatementRow};

    fn period(label: &str, year: i32, quarter: Option<i32>) -> BasisPeriod {
        BasisPeriod {
            period: label.into(),
            period_type: if quarter.is_none() {
                "ANNUAL"
            } else {
                "QUARTERLY"
            }
            .into(),
            fiscal_year: year,
            fiscal_quarter: quarter,
            statement_scope: "CONSOLIDATED".into(),
            currency: "KRW".into(),
            unit: 1,
            eps: None,
            eps_annual: quarter.is_none(),
            total_equity: None,
            revenue: None,
            revenue_annual: quarter.is_none(),
        }
    }

    /// Hand-computed: close 10,000; FY2025 EPS 500 → PER 20; the 2026Q2 balance (newer than the
    /// fiscal year's) 4,000,000 over 1,000 shares → BPS 4,000, PBR 2.5; FY2025 revenue 2,000,000
    /// over 1,000 shares → SPS 2,000, PSR 5.
    #[test]
    fn the_basis_reads_the_fiscal_year_and_the_latest_balance_sheet() {
        let mut year = period("2025FY", 2025, None);
        year.eps = Some(500.0);
        year.total_equity = Some(3_000_000.0);
        year.revenue = Some(2_000_000.0);
        let mut quarter = period("2026Q2", 2026, Some(2));
        quarter.total_equity = Some(4_000_000.0);
        quarter.eps = Some(9_999.0);
        let b = basis("KR", 10_000.0, Some(1_000.0), &[quarter, year], None);
        assert!(close(b.per.clone().unwrap(), 20.0));
        assert_eq!(
            b.eps.clone().unwrap().period,
            Some(1),
            "the fiscal year, never a quarter"
        );
        assert_eq!(b.eps.unwrap().basis, "FY2025 EPS (지배 기본)");
        assert!(close(b.bps.clone().unwrap().value, 4_000.0));
        assert_eq!(b.bps.unwrap().period, Some(0), "the latest balance sheet");
        assert!(close(b.pbr.unwrap(), 2.5));
        assert!(close(b.sps.unwrap().value, 2_000.0));
        assert!(close(b.psr.unwrap(), 5.0));
    }

    #[test]
    fn every_blank_says_why() {
        let mut year = period("2025FY", 2025, None);
        year.eps = Some(-30.0);
        year.total_equity = Some(1_000.0);
        year.revenue = Some(5_000.0);
        // A loss: EPS stated, PER blank with its cause.
        let b = basis(
            "KR",
            10_000.0,
            Some(10.0),
            std::slice::from_ref(&year),
            None,
        );
        assert!(close(b.eps.unwrap().value, -30.0));
        assert_eq!(b.per.unwrap_err().code, "FIGURE_NOT_POSITIVE");
        // No shares: the per-share book and revenue are blank, PER is not.
        let b = basis("KR", 10_000.0, None, std::slice::from_ref(&year), None);
        assert_eq!(b.bps.unwrap_err().code, "SHARES_MISSING");
        assert_eq!(b.psr.unwrap_err().code, "SHARES_MISSING");
        // Scope unknown, another currency, an EPS not proved annual, no price.
        let mut unknown = year.clone();
        unknown.statement_scope = "UNKNOWN".into();
        assert_eq!(
            basis("KR", 1.0, Some(10.0), &[unknown], None)
                .eps
                .unwrap_err()
                .code,
            "SCOPE_UNKNOWN"
        );
        assert_eq!(
            basis("US", 1.0, Some(10.0), std::slice::from_ref(&year), None)
                .eps
                .unwrap_err()
                .code,
            "CURRENCY_MISMATCH"
        );
        let mut unproved = year.clone();
        unproved.eps = Some(5.0);
        unproved.eps_annual = false;
        assert_eq!(
            basis("KR", 1.0, Some(10.0), &[unproved], None)
                .per
                .unwrap_err()
                .code,
            "EPS_PERIOD_UNVERIFIED"
        );
        assert_eq!(
            basis("KR", 0.0, Some(10.0), std::slice::from_ref(&year), None)
                .pbr
                .unwrap_err()
                .code,
            "PRICE_MISSING"
        );
        assert_eq!(
            basis("KR", 1.0, Some(10.0), &[], None)
                .eps
                .unwrap_err()
                .code,
            "NO_ANNUAL_PERIOD"
        );
    }

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() <= 1e-9 * b.abs().max(1.0)
    }

    /// A KR full-statements row of instrument `X`.
    fn row(
        line: Line,
        basis: Covers,
        quarter: Option<i32>,
        span: (Option<i32>, i32),
        value: f64,
    ) -> StatementRow {
        let (start, end) = span;
        StatementRow {
            instrument_id: "X".into(),
            market: "KR".into(),
            issuer_code: "00000001".into(),
            fiscal_year: crate::time::date_of(end).map_or(0, |d| chrono::Datelike::year(&d)),
            fiscal_quarter: quarter,
            period_start: start,
            period_end: end,
            basis,
            scope: if line == Line::TreasurySharesCommon {
                Scope::Issuer
            } else {
                Scope::Cfs
            },
            line,
            value,
            currency: if line == Line::TreasurySharesCommon {
                "SHARES".into()
            } else {
                "KRW".into()
            },
            source_account: "a".into(),
            source_revision: "r".into(),
            source_period_end: end,
            derivation: None,
            restated: false,
            available_date: end + 45,
            rule_version: "test".into(),
            computed_at_ns: 0,
        }
    }

    /// Date32 of 2025-01-01, -06-30, -12-31 and 2026-01-01, -06-30.
    const Y25: i32 = 20_089;
    const H25: i32 = 20_269;
    const E25: i32 = 20_453;
    const Y26: i32 = 20_454;
    const H26: i32 = 20_634;

    /// Hand-computed (rule C): FY2025 EPS 1,000 + 2026 H1 600 − 2025 H1 500 = TTM 1,100 at a close
    /// of 11,000 → PER 10; the controlling equity 4,000,000 at 2026-06-30 over the listed 1,100
    /// less the treasury 100 at 2025-12-31 → BPS 4,000, PBR 2.75. A filed fiscal year newer than
    /// the TTM's base, or the statements' own year after the half, puts the FY EPS back; no
    /// treasury count is the listed shares, said so.
    #[test]
    fn the_ttm_eps_and_the_controlling_book_over_the_shares_less_treasury() {
        let rows = [
            row(
                Line::EpsBasic,
                Covers::FiledAnnual,
                None,
                (Some(Y25), E25),
                1_000.0,
            ),
            row(
                Line::EpsBasic,
                Covers::FiledYtd,
                Some(2),
                (Some(Y26), H26),
                600.0,
            ),
            row(
                Line::EpsBasic,
                Covers::FiledYtd,
                Some(2),
                (Some(Y25), H25),
                500.0,
            ),
            row(
                Line::EquityControlling,
                Covers::Balance,
                Some(2),
                (None, H26),
                4_000_000.0,
            ),
            row(
                Line::EquityControlling,
                Covers::Balance,
                None,
                (None, E25),
                3_000_000.0,
            ),
            row(
                Line::TreasurySharesCommon,
                Covers::Balance,
                None,
                (None, E25),
                100.0,
            ),
        ];
        let seen: Vec<&StatementRow> = rows.iter().collect();
        assert_eq!(statements_scope("KR", &seen), Scope::Cfs);
        let figures = statement_figures("KR", Scope::Cfs, &seen);
        let ttm = figures.eps_ttm.clone().expect("the three parts stand");
        assert!(close(ttm.value, 1_100.0));
        assert_eq!(
            ttm.label,
            "최근 4분기(2026년 2분기까지: FY2025 + 2026 H1 − 2025 H1, 지배 기본 EPS)"
        );
        assert_eq!(
            (ttm.through.as_str(), ttm.base_fiscal_year),
            ("2026-06-30", 2025)
        );
        let mut year = period("2025FY", 2025, None);
        year.eps = Some(900.0);
        year.total_equity = Some(9.0);
        year.revenue = Some(2_200_000.0);
        let b = basis(
            "KR",
            11_000.0,
            Some(1_100.0),
            std::slice::from_ref(&year),
            Some(&figures),
        );
        assert!(close(b.per.clone().unwrap(), 10.0));
        assert_eq!(b.eps.clone().unwrap().period, None);
        let bps = b.bps.clone().unwrap();
        assert!(close(bps.value, 4_000.0));
        assert_eq!(
            bps.basis,
            "2026-06-30 말 지배주주 자본 ÷ (상장주식수 − 자기주식 2025-12-31 기말)"
        );
        assert_eq!(bps.caveat, None);
        assert!(close(b.pbr.unwrap(), 2.75));
        assert!(
            close(b.sps.unwrap().value, 2_200.0),
            "revenue over the same count"
        );
        // A filed fiscal year after the TTM's base: the FY EPS.
        let mut newer = period("2026FY", 2026, None);
        newer.eps = Some(1_200.0);
        let b = basis(
            "KR",
            12_000.0,
            Some(1_100.0),
            &[year.clone(), newer],
            Some(&figures),
        );
        assert_eq!(b.eps.unwrap().basis, "FY2026 EPS (지배 기본)");
        // The statements' own fiscal year after the half: no TTM.
        let mut later = rows.to_vec();
        later.push(row(
            Line::EpsBasic,
            Covers::FiledAnnual,
            None,
            (Some(Y26), H26 + 184),
            1_300.0,
        ));
        let seen: Vec<&StatementRow> = later.iter().collect();
        assert_eq!(statement_figures("KR", Scope::Cfs, &seen).eps_ttm, None);
        // No treasury count: the listed shares, said so.
        let without = StatementFigures {
            treasury_shares: None,
            ..figures
        };
        let b = basis("KR", 11_000.0, Some(1_100.0), &[year], Some(&without));
        let bps = b.bps.unwrap();
        assert!(close(bps.value, 4_000_000.0 / 1_100.0));
        assert_eq!(bps.caveat.map(|g| g.code), Some("TREASURY_SHARES_UNKNOWN"));
    }

    /// Hand-computed: FCFF 100 growing 10 % for 2 years at WACC 10 %, terminal 2 %, net debt 50,
    /// 10 shares. Flows 110 / 1.1 = 100 and 121 / 1.21 = 100; TV = 121·1.02/0.08 = 1,542.75,
    /// discounted 1,275; total 1,475 − 50 = 1,425 → 142.5 per share.
    #[test]
    fn dcf_by_hand() {
        let value = dcf(&DcfInputs {
            fcff: 100.0,
            growth: 0.10,
            years: 2,
            terminal_growth: 0.02,
            wacc: 0.10,
            net_debt: 50.0,
            shares: 10.0,
        })
        .expect("a value");
        assert!(close(value, 142.5), "{value}");
        let bad = DcfInputs {
            fcff: 100.0,
            growth: 0.0,
            years: 5,
            terminal_growth: 0.03,
            wacc: 0.03,
            net_debt: 0.0,
            shares: 1.0,
        };
        assert_eq!(dcf(&bad).unwrap_err().code, "DCF_WACC_NOT_ABOVE_GROWTH");
        assert_eq!(
            dcf(&DcfInputs { fcff: -1.0, ..bad }).unwrap_err().code,
            "DCF_FCFF_NOT_POSITIVE"
        );
    }

    /// B₀ 1,000, ROE 15 %, kₑ 10 %, ω 0.9, 10 shares: RI 50 · 0.9 / 0.2 = 225 → 122.5 per share;
    /// ω 1.0 → 50 / 0.1 = 500 → 150.
    #[test]
    fn s_rim_by_hand() {
        assert!(close(s_rim(1_000.0, 0.15, 0.10, 0.9, 10.0).unwrap(), 122.5));
        assert!(close(s_rim(1_000.0, 0.15, 0.10, 1.0, 10.0).unwrap(), 150.0));
        // ROE below kₑ: the value is below book.
        assert!(s_rim(1_000.0, 0.05, 0.10, 0.9, 10.0).unwrap() < 100.0);
        assert_eq!(
            s_rim(-1.0, 0.1, 0.1, 0.9, 1.0).unwrap_err().code,
            "RIM_BOOK_NOT_POSITIVE"
        );
    }

    #[test]
    fn capm_wacc_beta_and_bands() {
        assert!(close(cost_of_equity(0.03, 1.2, 0.06), 0.102));
        let w = wacc(&CapitalInputs {
            cost_of_equity: 0.10,
            cost_of_debt: 0.05,
            tax_rate: 0.2,
            equity_value: 300.0,
            debt: 100.0,
        })
        .unwrap();
        assert!(close(w, 0.75 * 0.10 + 0.25 * 0.05 * 0.8));
        let market = [0.01, -0.02, 0.03, 0.0, 0.015];
        let asset: Vec<f64> = market.iter().map(|m| 1.5 * m + 0.001).collect();
        assert!(close(beta(&asset, &market, 5).unwrap(), 1.5));
        assert_eq!(
            beta(&asset, &market, 6).unwrap_err().code,
            "BETA_SHORT_HISTORY"
        );
        let band = [5.0, 6.0, 7.0, 8.0, 9.0];
        assert_eq!(quantile(&band, 0.5), Some(7.0));
        assert_eq!(quantile(&band, 0.25), Some(6.0));
        assert_eq!(percentile_rank(&band, 8.0), Some(80.0));
        let range = scenario_range(&[
            MethodRange {
                method: "A".into(),
                bear: 80.0,
                base: 100.0,
                bull: 130.0,
            },
            MethodRange {
                method: "B".into(),
                bear: 90.0,
                base: 110.0,
                bull: 120.0,
            },
            MethodRange {
                method: "C".into(),
                bear: 70.0,
                base: 120.0,
                bull: 160.0,
            },
        ])
        .unwrap();
        assert_eq!((range.bear, range.base, range.bull), (80.0, 110.0, 130.0));
        assert!(close(gap_pct(110.0, 100.0).unwrap(), 10.0));
    }
}
