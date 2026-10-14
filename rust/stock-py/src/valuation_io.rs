//! `stockcore` 밸류에이션 기준 바인딩 — `stock_analysis::valuation::basis`(G4)를 심층 분석 생산자에
//! 노출한다(가격 = 생산자가 가진 완료 일봉 시계열의 마지막 종가, `MarketSnapshot.completed_close`).
//!
//! 규칙은 여기 없다. PER·PBR·PSR 이 나누는 값(최근 회계연도 EPS·최근 재무상태표 자본 ÷ 상장주식수·그해
//! 매출 ÷ 상장주식수)과 빈칸 사유는 `stock_analysis::valuation` 이 소유한다 — 1단 분석·리포트·데스크와
//! 같은 정의 하나.
//!
//! 오류: 인자 위반(시장 코드·기간 JSON) = `ValueError`.

use pyo3::exceptions::PyValueError;
use pyo3::prelude::*;
use serde_json::{Value, json};
use stock_analysis::valuation::{
    BasisPeriod, Figure, Gap, StatementFigures, basis, reference_deviation, statement_figures,
    statements_scope,
};
use stock_domain::market::MarketId;

fn gap_json(gap: &Gap) -> Value {
    json!({"gap": {"code": gap.code, "detail": gap.detail}})
}

fn figure_json(figure: &Result<Figure, Gap>) -> Value {
    match figure {
        Ok(f) => {
            // `period` only for a figure of a filed period (an index into `periods`); a figure of
            // the full statements (the TTM EPS, the controlling equity) has none.
            let mut out = json!({"value": f.value, "basis": f.basis});
            if let Some(period) = f.period {
                out["period"] = json!(period);
            }
            if let Some(caveat) = &f.caveat {
                out["caveat"] = json!({"code": caveat.code, "detail": caveat.detail});
            }
            out
        }
        Err(gap) => gap_json(gap),
    }
}

fn multiple_json(multiple: &Result<f64, Gap>) -> Value {
    match multiple {
        Ok(value) => json!({"value": value}),
        Err(gap) => gap_json(gap),
    }
}

/// The multiples' basis of `market` (`KR` | `US`) at the last completed close `price` over the
/// listed `shares` known at the instant, `periods` (a JSON list of `BasisPeriod`: `period`,
/// `period_type`, `fiscal_year`, `fiscal_quarter`, `statement_scope`, `currency`, `unit`, `eps`,
/// `eps_annual`, `total_equity`, `revenue`, `revenue_annual`) and, optionally, what the full
/// statements give (`statements`, the JSON of [`statement_figures_of`]). The answer, JSON:
/// `{"eps"|"bps"|"sps": {"value", "period" (the index into periods — absent for a figure of the
/// statements), "basis", "caveat"?} | {"gap": {"code", "detail"}}, "per"|"pbr"|"psr": {"value"} |
/// {"gap": …}}`.
#[pyfunction]
#[pyo3(signature = (market, price, shares, periods, statements=None))]
fn valuation_basis(
    market: &str,
    price: f64,
    shares: Option<f64>,
    periods: &str,
    statements: Option<&str>,
) -> PyResult<String> {
    MarketId::from_code(market).map_err(|err| PyValueError::new_err(err.to_string()))?;
    let periods: Vec<BasisPeriod> = serde_json::from_str(periods)
        .map_err(|err| PyValueError::new_err(format!("기간 JSON: {err}")))?;
    let figures: Option<StatementFigures> = statements
        .map(serde_json::from_str)
        .transpose()
        .map_err(|err| PyValueError::new_err(format!("재무 전 계정 JSON: {err}")))?;
    let b = basis(market, price, shares, &periods, figures.as_ref());
    Ok(json!({
        "eps": figure_json(&b.eps),
        "bps": figure_json(&b.bps),
        "sps": figure_json(&b.sps),
        "per": multiple_json(&b.per),
        "pbr": multiple_json(&b.pbr),
        "psr": multiple_json(&b.psr),
    })
    .to_string())
}

/// What the full statements (`statements.v1` under the analysis lake `lake`) give the basis of
/// `market:symbol` as of `day` (`YYYY-MM-DD`, its rows available by then): the JSON of
/// `stock_analysis::valuation::StatementFigures` (`eps_ttm`, `equity_controlling`,
/// `treasury_shares`, each null when it does not stand), for [`valuation_basis`]'s `statements`.
#[pyfunction]
fn statement_figures_of(lake: &str, market: &str, symbol: &str, day: &str) -> PyResult<String> {
    MarketId::from_code(market).map_err(|err| PyValueError::new_err(err.to_string()))?;
    let day = stock_analysis::time::parse_date(day)
        .map_err(|err| PyValueError::new_err(format!("날짜: {err}")))?;
    let rows = stock_analysis::statements::read(std::path::Path::new(lake), market, &[symbol])
        .map_err(|err| PyValueError::new_err(format!("statements.v1: {err}")))?
        .and_then(|mut by| by.remove(symbol))
        .unwrap_or_default();
    let seen = stock_analysis::statements::as_of(&rows, day);
    let figures = statement_figures(market, statements_scope(market, &seen), &seen);
    serde_json::to_string(&figures).map_err(|err| PyValueError::new_err(err.to_string()))
}

/// The basis's PBR against a vendor's reference PBR: `(deviation %, beyond the tolerance)`, or
/// `None` unless both are positive (`stock_analysis::valuation::reference_deviation`).
#[pyfunction]
fn valuation_reference_deviation(pbr: f64, reference: f64) -> Option<(f64, bool)> {
    reference_deviation(pbr, reference)
}

pub fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(valuation_basis, m)?)?;
    m.add_function(wrap_pyfunction!(statement_figures_of, m)?)?;
    m.add_function(wrap_pyfunction!(valuation_reference_deviation, m)?)?;
    Ok(())
}
