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

use serde::{Deserialize, Serialize};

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

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() <= 1e-9 * b.abs().max(1.0)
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
