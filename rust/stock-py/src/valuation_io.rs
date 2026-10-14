//! `stockcore` 밸류에이션 기준 바인딩 — `stock_analysis::valuation::basis`(G4)와 그 가격(마지막 완료 일봉
//! 종가) 판독을 심층 분석 생산자에 노출한다.
//!
//! 규칙은 여기 없다. PER·PBR·PSR 이 나누는 값(최근 회계연도 EPS·최근 재무상태표 자본 ÷ 상장주식수·그해
//! 매출 ÷ 상장주식수)과 빈칸 사유는 `stock_analysis::valuation` 이, 가격은
//! `stock_analysis::daily_view::last_close` 가 소유한다 — 1단 분석·리포트·데스크와 같은 정의 하나.
//!
//! 오류: 인자 위반(시장 코드·기간 JSON) = `ValueError`, lake 를 읽지 못함 = `RuntimeError`.

use std::path::Path;

use pyo3::exceptions::{PyRuntimeError, PyValueError};
use pyo3::prelude::*;
use serde_json::{Value, json};
use stock_analysis::daily_view::last_close;
use stock_analysis::valuation::{BasisPeriod, Figure, Gap, basis, reference_deviation};
use stock_domain::market::MarketId;

fn gap_json(gap: &Gap) -> Value {
    json!({"gap": {"code": gap.code, "detail": gap.detail}})
}

fn figure_json(figure: &Result<Figure, Gap>) -> Value {
    match figure {
        Ok(f) => json!({"value": f.value, "period": f.period, "basis": f.basis}),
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
/// listed `shares` known at the instant and `periods` (a JSON list of `BasisPeriod`: `period`,
/// `period_type`, `fiscal_year`, `fiscal_quarter`, `statement_scope`, `currency`, `unit`, `eps`,
/// `eps_annual`, `total_equity`, `revenue`, `revenue_annual`). The answer, JSON:
/// `{"eps"|"bps"|"sps": {"value", "period" (the index into periods), "basis"} | {"gap": {"code",
/// "detail"}}, "per"|"pbr"|"psr": {"value"} | {"gap": …}}`.
#[pyfunction]
#[pyo3(signature = (market, price, shares, periods))]
fn valuation_basis(
    market: &str,
    price: f64,
    shares: Option<f64>,
    periods: &str,
) -> PyResult<String> {
    MarketId::from_code(market).map_err(|err| PyValueError::new_err(err.to_string()))?;
    let periods: Vec<BasisPeriod> = serde_json::from_str(periods)
        .map_err(|err| PyValueError::new_err(format!("기간 JSON: {err}")))?;
    let b = basis(market, price, shares, &periods);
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

/// The basis's PBR against a vendor's reference PBR: `(deviation %, beyond the tolerance)`, or
/// `None` unless both are positive (`stock_analysis::valuation::reference_deviation`).
#[pyfunction]
fn valuation_reference_deviation(pbr: f64, reference: f64) -> Option<(f64, bool)> {
    reference_deviation(pbr, reference)
}

/// `symbol`'s last completed D1 close known at `known_at_ns` in the canonical lake at
/// `canonical_root`, as traded: `(session ISO date, close)`, or `None` when no bar is known in the
/// month before the instant.
#[pyfunction]
fn bars_last_close(
    py: Python<'_>,
    canonical_root: &str,
    market: &str,
    symbol: &str,
    known_at_ns: i64,
) -> PyResult<Option<(String, f64)>> {
    let market =
        MarketId::from_code(market).map_err(|err| PyValueError::new_err(err.to_string()))?;
    let root = Path::new(canonical_root);
    let close = py
        .detach(|| last_close(root, market, symbol, known_at_ns))
        .map_err(|err| PyRuntimeError::new_err(err.to_string()))?;
    Ok(close.map(|(day, close)| (day.to_string(), close)))
}

pub fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(valuation_basis, m)?)?;
    m.add_function(wrap_pyfunction!(valuation_reference_deviation, m)?)?;
    m.add_function(wrap_pyfunction!(bars_last_close, m)?)?;
    Ok(())
}
