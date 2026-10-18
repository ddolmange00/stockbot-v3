//! `stockcore` 커널 바인딩 — `stock-data`(S8 B 순수 커널) 노출층.
//!
//! 계산 의미의 정본은 Rust 하나다. 이 모듈은 값 변환만 한다 — 여기서 수식을 다시 쓰거나
//! 결측을 기본값으로 채우면 두 구현이 갈라진다(`plan/impl/IMP-20-KERNEL.md` §10).
//!
//! 값 변환 규약:
//!
//! * 가격 = `(raw, scale)` 튜플 또는 `{"raw", "scale"}` dict → `Fixed::new` 검증 경유.
//!   반환 가격도 `(raw, scale)` 튜플이다.
//! * 봉 = `{"ts_ns", "open", "high", "low", "close", "volume", "turnover"?}` dict — 가격은
//!   raw 정수이고 scale 은 공통 인자 `price_scale` 로 한 번만 받는다 → `Bar::new` 검증 경유.
//! * `KernelError`/`DomainError` → `ValueError`(문구 보존). `Ok(None)` → Python `None`
//!   (0 대체 금지).
//!
//! 1차 = 소형 리스트 인터페이스다. 대형 프레임의 Arrow C Data Interface 경로
//! (`IMP-20-KERNEL.md` §10)는 S8 E 몫이며 여기에 없다.

use std::collections::{BTreeMap, BTreeSet};

use chrono::NaiveDate;
use pyo3::exceptions::PyValueError;
use pyo3::prelude::*;
use pyo3::types::{PyBool, PyDict, PyList};

use stock_data::bar::Bar;
use stock_data::calendar::session::{LocalMinute, SessionHours, kr_session_phase as kr_phase};
use stock_data::calendar::us_rules::UsRuleCalendar;
use stock_data::calendar::{
    TradingDaySet, TradingDayVerdict, add_trading_days as kernel_add_trading_days,
    trading_days_between as kernel_trading_days_between, us_early_close_days as kernel_us_early,
    us_market_holidays as kernel_us_holidays, us_session_phase as us_phase,
};
use stock_data::cost::{CostModelVersion, KrCostModel, UsCostModel};
use stock_data::error::KernelError;
use stock_data::indicators;
use stock_data::integrity::{DailyIntegritySpec, daily_series_integrity as kernel_daily_integrity};
use stock_data::quant::candidate_grade::{
    GradeCuts, GradeInputs, compute_candidate_grade as grade,
};
use stock_data::quant::risk_metrics::VarMethod;
use stock_data::quant::setup_geometry::apply_stop_atr_floor as kernel_stop_floor;
use stock_data::quant::slippage::SizeAwareSlippageModel;
use stock_data::quant::trade_attribution::{ExcursionClamps, compute_mfe_mae as kernel_mfe_mae};
use stock_data::quant::{numeric, risk_metrics, slippage};
use stock_data::regime;
use stock_data::resample::{
    BarLabel, IntervalClosed, ResampleSpec, SessionContext, SessionPolicy,
    resample as kernel_resample,
};
use stock_data::sector_rs::{
    SectorMemberReturn, SectorRsParams, compute_sector_rs_map as kernel_rs,
};
use stock_data::structure::cluster::cluster_levels as kernel_cluster;
use stock_data::structure::swings::{
    Swing, SwingKind, SwingParams, contraction_depths as kernel_depths,
    detect_swings as kernel_swings, nearest_swing_levels as kernel_nearest,
};
use stock_data::structure::volume_profile::{
    VpParams, VpSource, profile_levels, session_profile as kernel_session_profile,
};
use stock_data::tick;
use stock_data::volume_delta::{Delta, VOLUME_DELTA_RULE};
use stock_domain::arrow_schema::Timeframe;
use stock_domain::market::MarketId;
use stock_domain::numeric::{Fixed, MAX_SCALE, Price, RoundMode};

// ── 오류·값 변환 ────────────────────────────────────────────────────────────

fn err<E: std::fmt::Display>(e: E) -> PyErr {
    PyValueError::new_err(e.to_string())
}

fn scale_of(scale: i64) -> PyResult<u8> {
    u8::try_from(scale)
        .ok()
        .filter(|s| *s <= MAX_SCALE)
        .ok_or_else(|| PyValueError::new_err(format!("scale 범위 밖(0..={MAX_SCALE}): {scale}")))
}

fn price_of(raw: i64, scale: u8) -> PyResult<Price> {
    Fixed::new(raw, scale).map_err(err)
}

/// 정수 틱 가격을 `(raw, scale)` 로 내보낸다. f64 로 환산하지 않는다 — 환산은 소비자 결정이다.
fn price_pair(p: Fixed) -> (i64, u8) {
    (p.raw(), p.scale())
}

fn need_i64(d: &Bound<'_, PyDict>, key: &str) -> PyResult<i64> {
    match d.get_item(key)? {
        Some(v) => v.extract(),
        None => Err(PyValueError::new_err(format!("필수 키 누락: {key}"))),
    }
}

fn opt_i64(d: &Bound<'_, PyDict>, key: &str) -> PyResult<Option<i64>> {
    match d.get_item(key)? {
        Some(v) if !v.is_none() => v.extract().map(Some),
        _ => Ok(None),
    }
}

fn need_f64(d: &Bound<'_, PyDict>, key: &str) -> PyResult<f64> {
    match d.get_item(key)? {
        Some(v) => v.extract(),
        None => Err(PyValueError::new_err(format!("필수 키 누락: {key}"))),
    }
}

fn opt_f64(d: &Bound<'_, PyDict>, key: &str) -> PyResult<Option<f64>> {
    match d.get_item(key)? {
        Some(v) if !v.is_none() => v.extract().map(Some),
        _ => Ok(None),
    }
}

fn need_str(d: &Bound<'_, PyDict>, key: &str) -> PyResult<String> {
    match d.get_item(key)? {
        Some(v) => v.extract(),
        None => Err(PyValueError::new_err(format!("필수 키 누락: {key}"))),
    }
}

fn opt_str(d: &Bound<'_, PyDict>, key: &str) -> PyResult<Option<String>> {
    match d.get_item(key)? {
        Some(v) if !v.is_none() => v.extract().map(Some),
        _ => Ok(None),
    }
}

fn opt_bool(d: &Bound<'_, PyDict>, key: &str, default: bool) -> PyResult<bool> {
    match d.get_item(key)? {
        Some(v) if !v.is_none() => v.extract(),
        _ => Ok(default),
    }
}

fn dict_of<'py>(obj: &Bound<'py, PyAny>, what: &str) -> PyResult<Bound<'py, PyDict>> {
    obj.cast::<PyDict>()
        .cloned()
        .map_err(|_| PyValueError::new_err(format!("{what} 는 dict 여야 한다")))
}

/// `(raw, scale)` 튜플 또는 `{"raw", "scale"}` dict → 검증된 가격.
fn to_price(obj: &Bound<'_, PyAny>) -> PyResult<Price> {
    if let Ok(d) = obj.cast::<PyDict>() {
        let raw = need_i64(d, "raw")?;
        let scale = scale_of(need_i64(d, "scale")?)?;
        return price_of(raw, scale);
    }
    let (raw, scale): (i64, i64) = obj.extract().map_err(|_| {
        PyValueError::new_err("가격은 (raw, scale) 튜플이거나 {\"raw\", \"scale\"} dict 여야 한다")
    })?;
    price_of(raw, scale_of(scale)?)
}

fn to_bar(obj: &Bound<'_, PyAny>, scale: u8) -> PyResult<Bar> {
    let d = dict_of(obj, "bar")?;
    let bar = Bar::with_turnover(
        need_i64(&d, "ts_ns")?,
        price_of(need_i64(&d, "open")?, scale)?,
        price_of(need_i64(&d, "high")?, scale)?,
        price_of(need_i64(&d, "low")?, scale)?,
        price_of(need_i64(&d, "close")?, scale)?,
        need_i64(&d, "volume")?,
        opt_i64(&d, "turnover")?,
    );
    bar.map_err(err)
}

fn to_bars(bars: &Bound<'_, PyAny>, scale: u8) -> PyResult<Vec<Bar>> {
    let mut out = Vec::new();
    for item in bars.try_iter()? {
        out.push(to_bar(&item?, scale)?);
    }
    Ok(out)
}

fn to_prices(raws: &[i64], scale: u8) -> PyResult<Vec<Price>> {
    raws.iter().map(|raw| price_of(*raw, scale)).collect()
}

fn market_of(code: &str) -> PyResult<MarketId> {
    MarketId::from_code(code).map_err(err)
}

fn round_mode(mode: &str) -> PyResult<RoundMode> {
    match mode {
        "DOWN" => Ok(RoundMode::Down),
        "UP" => Ok(RoundMode::Up),
        "NEAREST" => Ok(RoundMode::Nearest),
        other => Err(PyValueError::new_err(format!(
            "알 수 없는 RoundMode: {other} (DOWN|UP|NEAREST)"
        ))),
    }
}

fn iso_date(value: &str) -> PyResult<NaiveDate> {
    NaiveDate::parse_from_str(value.trim(), "%Y-%m-%d")
        .map_err(|_| PyValueError::new_err(format!("날짜는 YYYY-MM-DD 여야 한다: {value}")))
}

/// serde `Serialize` 결과를 그대로 Python 값으로 옮긴다. 필드 이름·null 은 Rust 계약 그대로다.
fn json_to_py(py: Python<'_>, value: &serde_json::Value) -> PyResult<Py<PyAny>> {
    Ok(match value {
        serde_json::Value::Null => py.None(),
        serde_json::Value::Bool(b) => b.into_pyobject(py)?.to_owned().into_any().unbind(),
        serde_json::Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                i.into_pyobject(py)?.into_any().unbind()
            } else if let Some(u) = n.as_u64() {
                u.into_pyobject(py)?.into_any().unbind()
            } else if let Some(f) = n.as_f64() {
                f.into_pyobject(py)?.into_any().unbind()
            } else {
                return Err(PyValueError::new_err(format!("표현 불가 숫자: {n}")));
            }
        }
        serde_json::Value::String(s) => s.into_pyobject(py)?.into_any().unbind(),
        serde_json::Value::Array(items) => {
            let list = PyList::empty(py);
            for item in items {
                list.append(json_to_py(py, item)?)?;
            }
            list.into_any().unbind()
        }
        serde_json::Value::Object(map) => {
            let dict = PyDict::new(py);
            for (key, item) in map {
                dict.set_item(key, json_to_py(py, item)?)?;
            }
            dict.into_any().unbind()
        }
    })
}

fn serialized<T: serde::Serialize>(py: Python<'_>, value: &T) -> PyResult<Py<PyAny>> {
    let json = serde_json::to_value(value).map_err(err)?;
    json_to_py(py, &json)
}

// ── indicators ──────────────────────────────────────────────────────────────

/// Wilder ATR. 워밍업 부족·비양수 결과는 `None`(0 대체 금지).
#[pyfunction]
fn atr(
    py: Python<'_>,
    bars: &Bound<'_, PyAny>,
    period: usize,
    price_scale: i64,
) -> PyResult<Option<Py<PyAny>>> {
    let bars = to_bars(bars, scale_of(price_scale)?)?;
    let Some(value) = indicators::wilder_atr(&bars, period).map_err(err)? else {
        return Ok(None);
    };
    let out = PyDict::new(py);
    out.set_item("stat", value.stat())?;
    out.set_item("price_scale", value.price_scale())?;
    Ok(Some(out.into_any().unbind()))
}

/// 트레일링 `window` 봉 거래량 평균(RVOL 분모 기준선).
#[pyfunction]
fn avg_volume(bars: &Bound<'_, PyAny>, window: usize, price_scale: i64) -> PyResult<Option<f64>> {
    let bars = to_bars(bars, scale_of(price_scale)?)?;
    indicators::avg_volume(&bars, window).map_err(err)
}

/// Wilder RSI. `closes` 는 raw 정수 틱 배열이고 scale 은 `price_scale` 하나다.
#[pyfunction]
fn rsi(closes: Vec<i64>, period: usize, price_scale: i64) -> PyResult<Option<f64>> {
    let closes = to_prices(&closes, scale_of(price_scale)?)?;
    indicators::wilder_rsi(&closes, period).map_err(err)
}

/// 트레일링 `window` 종가 평균.
#[pyfunction]
fn sma(closes: Vec<i64>, window: usize, price_scale: i64) -> PyResult<Option<f64>> {
    let closes = to_prices(&closes, scale_of(price_scale)?)?;
    indicators::sma(&closes, window).map_err(err)
}

/// Bollinger Bands `(lower, mid, upper)`.
#[pyfunction]
fn bollinger(
    closes: Vec<i64>,
    window: usize,
    num_std: f64,
    price_scale: i64,
) -> PyResult<Option<(f64, f64, f64)>> {
    let closes = to_prices(&closes, scale_of(price_scale)?)?;
    indicators::bollinger_bands(&closes, window, num_std).map_err(err)
}

/// True range `(raw, scale)` — 정수 틱 정확 연산.
#[pyfunction]
fn true_range(prev_close: i64, bar: &Bound<'_, PyAny>, price_scale: i64) -> PyResult<(i64, u8)> {
    let scale = scale_of(price_scale)?;
    let bar = to_bar(bar, scale)?;
    let value = indicators::true_range(price_of(prev_close, scale)?, &bar).map_err(err)?;
    Ok(price_pair(value))
}

// ── tick grid ───────────────────────────────────────────────────────────────

/// `price` 에 적용되는 호가단위를 `price` 자신의 scale 로 표현해 반환한다.
#[pyfunction]
fn tick_size(market: &str, price: &Bound<'_, PyAny>) -> PyResult<(i64, u8)> {
    let value = tick::tick_size(market_of(market)?, to_price(price)?).map_err(err)?;
    Ok(price_pair(value))
}

/// 호가 격자 정렬. `mode` = DOWN|UP|NEAREST.
#[pyfunction]
fn round_to_market_tick(market: &str, price: &Bound<'_, PyAny>, mode: &str) -> PyResult<(i64, u8)> {
    let value = tick::round_to_market_tick(market_of(market)?, to_price(price)?, round_mode(mode)?)
        .map_err(err)?;
    Ok(price_pair(value))
}

/// 이미 격자 위인가. `price <= 0` 은 Python 의 `False` 가 아니라 오류다(`tick.rs` 모듈 문서).
#[pyfunction]
fn is_tick_aligned(market: &str, price: &Bound<'_, PyAny>) -> PyResult<bool> {
    tick::is_tick_aligned(market_of(market)?, to_price(price)?).map_err(err)
}

// ── cost ────────────────────────────────────────────────────────────────────

fn rate_field(d: &Bound<'_, PyDict>, key: &str) -> PyResult<Fixed> {
    match d.get_item(key)? {
        Some(v) => to_price(&v),
        None => Err(PyValueError::new_err(format!("필수 키 누락: {key}"))),
    }
}

fn kr_model(model: Option<&Bound<'_, PyDict>>) -> PyResult<KrCostModel> {
    let Some(d) = model else {
        return KrCostModel::default_2026().map_err(err);
    };
    KrCostModel::new(
        CostModelVersion::new(need_str(d, "version")?).map_err(err)?,
        need_str(d, "effective_from")?,
        rate_field(d, "commission_rate")?,
        rate_field(d, "tax_rate")?,
        rate_field(d, "slippage_rate")?,
    )
    .map_err(err)
}

fn us_model(model: Option<&Bound<'_, PyDict>>) -> PyResult<UsCostModel> {
    let Some(d) = model else {
        return UsCostModel::default_2026().map_err(err);
    };
    UsCostModel::new(
        CostModelVersion::new(need_str(d, "version")?).map_err(err)?,
        need_str(d, "effective_from")?,
        rate_field(d, "commission_rate")?,
        rate_field(d, "sec_fee_rate")?,
        rate_field(d, "taf_per_share")?,
        rate_field(d, "taf_cap_per_trade")?,
        rate_field(d, "slippage_rate")?,
    )
    .map_err(err)
}

/// KR 왕복 비용(명목 대비 %). `model` 생략 = `KR-CASH-2026-01` 기본 스케줄.
#[pyfunction]
#[pyo3(signature = (market_entry, market_exit, model=None))]
fn kr_cost_round_trip_pct(
    market_entry: bool,
    market_exit: bool,
    model: Option<&Bound<'_, PyDict>>,
) -> PyResult<f64> {
    kr_model(model)?
        .round_trip_pct(market_entry, market_exit)
        .map_err(err)
}

/// US 왕복 비용(명목 대비 %). TAF cap 은 Python 과 같이 여기서 무시한다(보수적 screening).
#[pyfunction]
#[pyo3(signature = (price, market_entry, market_exit, model=None))]
fn us_cost_round_trip_pct(
    price: &Bound<'_, PyAny>,
    market_entry: bool,
    market_exit: bool,
    model: Option<&Bound<'_, PyDict>>,
) -> PyResult<f64> {
    us_model(model)?
        .round_trip_pct(to_price(price)?, market_entry, market_exit)
        .map_err(err)
}

/// KR 실현 비용 — `{"commission": (raw, scale), "tax": (raw, scale)}`. 반올림 없음.
#[pyfunction]
#[pyo3(signature = (entry, exit, qty, model=None))]
fn realized_costs_kr(
    py: Python<'_>,
    entry: &Bound<'_, PyAny>,
    exit: &Bound<'_, PyAny>,
    qty: i64,
    model: Option<&Bound<'_, PyDict>>,
) -> PyResult<Py<PyAny>> {
    let costs = stock_data::cost::realized_costs_kr(
        to_price(entry)?,
        to_price(exit)?,
        qty,
        &kr_model(model)?,
    )
    .map_err(err)?;
    let out = PyDict::new(py);
    out.set_item("commission", price_pair(costs.commission))?;
    out.set_item("tax", price_pair(costs.tax))?;
    Ok(out.into_any().unbind())
}

/// US 실현 비용 — `{"commission", "sec_fee", "taf"}` 각 `(raw, scale)`. TAF cap 은 거래 단위다.
#[pyfunction]
#[pyo3(signature = (entry, exit, qty, model=None))]
fn realized_costs_us(
    py: Python<'_>,
    entry: &Bound<'_, PyAny>,
    exit: &Bound<'_, PyAny>,
    qty: i64,
    model: Option<&Bound<'_, PyDict>>,
) -> PyResult<Py<PyAny>> {
    let costs = stock_data::cost::realized_costs_us(
        to_price(entry)?,
        to_price(exit)?,
        qty,
        &us_model(model)?,
    )
    .map_err(err)?;
    let out = PyDict::new(py);
    out.set_item("commission", price_pair(costs.commission))?;
    out.set_item("sec_fee", price_pair(costs.sec_fee))?;
    out.set_item("taf", price_pair(costs.taf))?;
    Ok(out.into_any().unbind())
}

// ── resample ────────────────────────────────────────────────────────────────

fn timeframe_of(code: &str) -> PyResult<Timeframe> {
    Timeframe::from_code(code).map_err(err)
}

/// 세션 정책 문자열 → [`SessionPolicy`].
///
/// `Explicit`(임의 조합)은 `SessionState` 역파싱이 필요해 이 슬라이스의 Python 표면에
/// 없다 — 근사하지 않고 거부한다(Rust 호출자는 `SessionPolicy::explicit` 사용).
fn session_policy_of(code: &str) -> PyResult<SessionPolicy> {
    match code {
        "REGULAR_ONLY" => Ok(SessionPolicy::RegularOnly),
        "REGULAR_WITH_AUCTIONS" => Ok(SessionPolicy::RegularWithAuctions),
        "EXTENDED" => Ok(SessionPolicy::Extended),
        other => Err(PyValueError::new_err(format!(
            "알 수 없는 session_policy: {other}              (REGULAR_ONLY|REGULAR_WITH_AUCTIONS|EXTENDED; EXPLICIT 은 Rust 전용)"
        ))),
    }
}

/// Conversion only: phase/finality invariants remain the Rust calendar's contract.
fn session_hours_of(spec: &Bound<'_, PyDict>) -> PyResult<SessionHours> {
    const FIELDS: [&str; 7] = [
        "pre_open",
        "open_auction",
        "regular_open",
        "close_auction",
        "after_hours",
        "closed",
        "session_complete",
    ];
    if spec.len() != FIELDS.len()
        || spec.keys().iter().any(|key| {
            key.extract::<String>()
                .map_or(true, |key| !FIELDS.contains(&key.as_str()))
        })
    {
        return Err(PyValueError::new_err(
            "session_hours must contain exactly the seven phase/finality fields",
        ));
    }
    let minute = |field: &str| -> PyResult<LocalMinute> {
        let value = spec.get_item(field)?.ok_or_else(|| {
            PyValueError::new_err(format!("missing session_hours field: {field}"))
        })?;
        if value.is_instance_of::<PyBool>() {
            return Err(PyValueError::new_err(format!(
                "session_hours {field} must be an integer minute"
            )));
        }
        let raw: u16 = value.extract()?;
        if raw >= LocalMinute::MINUTES_PER_DAY {
            return Err(PyValueError::new_err(format!(
                "session_hours {field} is outside the civil day"
            )));
        }
        LocalMinute::new((raw / 60) as u8, (raw % 60) as u8).map_err(err)
    };
    let hours = SessionHours {
        pre_open: minute("pre_open")?,
        open_auction: minute("open_auction")?,
        regular_open: minute("regular_open")?,
        close_auction: minute("close_auction")?,
        after_hours: minute("after_hours")?,
        closed: minute("closed")?,
        session_complete: minute("session_complete")?,
    };
    hours.validate().map_err(err)?;
    Ok(hours)
}

fn dated_hours_of(spec: &Bound<'_, PyDict>) -> PyResult<BTreeMap<NaiveDate, SessionHours>> {
    let mut hours = BTreeMap::new();
    if let Some(value) = spec.get_item("session_hours")?
        && !value.is_none()
    {
        for (date, table) in value.cast::<PyDict>()?.iter() {
            let date: String = date.extract()?;
            hours.insert(iso_date(&date)?, session_hours_of(table.cast::<PyDict>()?)?);
        }
    }
    Ok(hours)
}

/// 1분봉 → 상위 TF. **완료 버킷만** 시간순 반환(벽시계 미참조).
///
/// `session_policy` 가 어떤 세션 상태의 봉을 담을지 정하고(`market`·`is_trading_day`·
/// `early_close` = 판정에 쓰는 달력 사실), 정책이 거부한 봉은 0 으로 접히지 않고
/// `excluded_by_policy` 로 센다. 반환 = `{"bars": [...], "excluded_by_policy": int}`.
#[pyfunction]
#[pyo3(signature = (
    bars,
    price_scale,
    source_tf,
    target_tf,
    session_policy,
    market,
    is_trading_day,
    early_close,
    session_anchor_offset_ns,
    tz_offset_ns,
    interval_closed,
    label,
    late_tick_grace_ns,
    session_hours=None,
))]
#[allow(clippy::too_many_arguments)]
fn resample(
    py: Python<'_>,
    bars: &Bound<'_, PyAny>,
    price_scale: i64,
    source_tf: &str,
    target_tf: &str,
    session_policy: &str,
    market: &str,
    is_trading_day: bool,
    early_close: bool,
    session_anchor_offset_ns: i64,
    tz_offset_ns: i64,
    interval_closed: &str,
    label: &str,
    late_tick_grace_ns: i64,
    session_hours: Option<&Bound<'_, PyDict>>,
) -> PyResult<Py<PyAny>> {
    let scale = scale_of(price_scale)?;
    let bars = to_bars(bars, scale)?;
    let spec = ResampleSpec {
        source_tf: timeframe_of(source_tf)?,
        target_tf: timeframe_of(target_tf)?,
        session_policy: session_policy_of(session_policy)?,
        session: SessionContext {
            hours: session_hours.map(session_hours_of).transpose()?,
            market: market_of(market)?,
            is_trading_day,
            early_close,
        },
        session_anchor_offset_ns,
        tz_offset_ns,
        interval_closed: match interval_closed {
            "LEFT" => IntervalClosed::Left,
            "RIGHT" => IntervalClosed::Right,
            other => {
                return Err(PyValueError::new_err(format!(
                    "알 수 없는 interval_closed: {other} (LEFT|RIGHT)"
                )));
            }
        },
        label: match label {
            "START" => BarLabel::Start,
            "END" => BarLabel::End,
            other => {
                return Err(PyValueError::new_err(format!(
                    "알 수 없는 label: {other} (START|END)"
                )));
            }
        },
        late_tick_grace_ns,
    };
    let resampled = kernel_resample(&bars, &spec).map_err(err)?;
    let rows = PyList::empty(py);
    for bar in resampled.bars() {
        let row = PyDict::new(py);
        row.set_item("ts_ns", bar.ts_ns())?;
        row.set_item("open", bar.open().raw())?;
        row.set_item("high", bar.high().raw())?;
        row.set_item("low", bar.low().raw())?;
        row.set_item("close", bar.close().raw())?;
        row.set_item("volume", bar.volume())?;
        row.set_item("turnover", bar.bar().turnover())?;
        row.set_item("price_scale", bar.bar().price_scale())?;
        row.set_item("source_bar_count", bar.source_bar_count())?;
        row.set_item("excluded_by_policy", bar.excluded_by_policy())?;
        row.set_item("period_minutes", bar.period_minutes())?;
        row.set_item("revision", bar.revision())?;
        rows.append(row)?;
    }
    let out = PyDict::new(py);
    out.set_item("bars", rows)?;
    out.set_item("excluded_by_policy", resampled.excluded_by_policy())?;
    Ok(out.into_any().unbind())
}

// ── structure ───────────────────────────────────────────────────────────────

fn swing_params(params: Option<&Bound<'_, PyDict>>) -> PyResult<SwingParams> {
    let default = SwingParams::default();
    let Some(d) = params else {
        return Ok(default);
    };
    Ok(SwingParams {
        atr_period: match opt_i64(d, "atr_period")? {
            Some(v) => usize::try_from(v).map_err(err)?,
            None => default.atr_period,
        },
        reversal_min_pct: opt_f64(d, "reversal_min_pct")?.unwrap_or(default.reversal_min_pct),
        reversal_atr_mult: opt_f64(d, "reversal_atr_mult")?.unwrap_or(default.reversal_atr_mult),
        min_leg_bars: match opt_i64(d, "min_leg_bars")? {
            Some(v) => usize::try_from(v).map_err(err)?,
            None => default.min_leg_bars,
        },
    })
}

fn swing_kind_code(kind: SwingKind) -> &'static str {
    match kind {
        SwingKind::High => "HIGH",
        SwingKind::Low => "LOW",
    }
}

/// 확정 zigzag pivot 목록. 미확정 trailing leg 은 포함하지 않는다.
#[pyfunction]
#[pyo3(signature = (bars, price_scale, params=None, volumes=None))]
fn detect_swings(
    py: Python<'_>,
    bars: &Bound<'_, PyAny>,
    price_scale: i64,
    params: Option<&Bound<'_, PyDict>>,
    volumes: Option<Vec<i64>>,
) -> PyResult<Py<PyAny>> {
    let bars = to_bars(bars, scale_of(price_scale)?)?;
    let swings = kernel_swings(&bars, &swing_params(params)?, volumes.as_deref()).map_err(err)?;
    let out = PyList::empty(py);
    for swing in swings {
        let row = PyDict::new(py);
        row.set_item("idx", swing.idx)?;
        row.set_item("kind", swing_kind_code(swing.kind))?;
        row.set_item("price", price_pair(swing.price))?;
        row.set_item("vol_strength", swing.vol_strength)?;
        out.append(row)?;
    }
    Ok(out.into_any().unbind())
}

/// `price` 아래 최근 swing low 와 위 최근 swing high 의 raw 값 `(below, above)`.
#[pyfunction]
fn nearest_swing_levels(
    bars: &Bound<'_, PyAny>,
    price_scale: i64,
    price: i64,
) -> PyResult<(Option<i64>, Option<i64>)> {
    let scale = scale_of(price_scale)?;
    let bars = to_bars(bars, scale)?;
    let (below, above) = kernel_nearest(&bars, price_of(price, scale)?).map_err(err)?;
    Ok((below.map(|p| p.raw()), above.map(|p| p.raw())))
}

/// HIGH → 다음 LOW 되돌림 깊이(고점 대비 분수). `swings` = `detect_swings` 출력 형식.
#[pyfunction]
fn contraction_depths(swings: &Bound<'_, PyAny>, price_scale: i64) -> PyResult<Vec<f64>> {
    let scale = scale_of(price_scale)?;
    let mut parsed: Vec<Swing> = Vec::new();
    for item in swings.try_iter()? {
        let d = dict_of(&item?, "swing")?;
        let kind = match need_str(&d, "kind")?.as_str() {
            "HIGH" => SwingKind::High,
            "LOW" => SwingKind::Low,
            other => {
                return Err(PyValueError::new_err(format!(
                    "알 수 없는 swing kind: {other} (HIGH|LOW)"
                )));
            }
        };
        let price = match d.get_item("price")? {
            Some(v) => to_price(&v)?,
            None => return Err(PyValueError::new_err("필수 키 누락: price")),
        };
        if price.scale() != scale {
            return Err(err(KernelError::MixedScale {
                left: scale,
                right: price.scale(),
            }));
        }
        parsed.push(Swing {
            idx: usize::try_from(need_i64(&d, "idx")?).map_err(err)?,
            kind,
            price,
            vol_strength: opt_f64(&d, "vol_strength")?,
        });
    }
    Ok(kernel_depths(&parsed))
}

/// 오름차순 수치열의 first-value greedy 클러스터.
#[pyfunction]
fn cluster_levels(values: Vec<f64>, tol: f64) -> Vec<Vec<f64>> {
    kernel_cluster(&values, tol, |v| *v)
}

// ── calendar / session ──────────────────────────────────────────────────────

/// NYSE 휴장일(관측일 기준) ISO 목록.
#[pyfunction]
fn us_market_holidays(year: i32) -> PyResult<Vec<String>> {
    Ok(kernel_us_holidays(year)
        .map_err(err)?
        .into_iter()
        .map(|d| d.to_string())
        .collect())
}

/// NYSE 조기폐장일(13:00 ET) ISO 목록.
#[pyfunction]
fn us_early_close_days(year: i32) -> PyResult<Vec<String>> {
    Ok(kernel_us_early(year)
        .map_err(err)?
        .into_iter()
        .map(|d| d.to_string())
        .collect())
}

/// KR 세션 국면 코드. `hour`/`minute` 는 **거래소 현지(KST) 벽시계**다.
#[pyfunction]
fn kr_session_phase(hour: u8, minute: u8, is_trading_day: bool) -> PyResult<String> {
    let local = LocalMinute::new(hour, minute).map_err(err)?;
    Ok(kr_phase(local, is_trading_day).code().to_string())
}

/// US 세션 국면 코드. `hour`/`minute` 는 거래소 현지(ET) 벽시계다.
#[pyfunction]
fn us_session_phase(
    hour: u8,
    minute: u8,
    is_trading_day: bool,
    early_close: bool,
) -> PyResult<String> {
    let local = LocalMinute::new(hour, minute).map_err(err)?;
    Ok(us_phase(local, is_trading_day, early_close)
        .code()
        .to_string())
}

/// 캘린더 두 형태를 한 핸들로 묶는다 — 규칙 계산(US) 또는 주입된 세션표(KR·그 밖).
enum CalendarHandle {
    Rule(UsRuleCalendar),
    Set(TradingDaySet),
}

impl CalendarHandle {
    fn calendar(&self) -> &dyn stock_data::calendar::MarketCalendar {
        match self {
            CalendarHandle::Rule(cal) => cal,
            CalendarHandle::Set(cal) => cal,
        }
    }

    fn verdict(&self) -> &dyn TradingDayVerdict {
        match self {
            CalendarHandle::Rule(cal) => cal,
            CalendarHandle::Set(cal) => cal,
        }
    }
}

fn dates_of(d: &Bound<'_, PyDict>, key: &str) -> PyResult<BTreeSet<NaiveDate>> {
    let mut out = BTreeSet::new();
    let Some(value) = d.get_item(key)? else {
        return Ok(out);
    };
    if value.is_none() {
        return Ok(out);
    }
    for item in value.try_iter()? {
        let text: String = item?.extract()?;
        out.insert(iso_date(&text)?);
    }
    Ok(out)
}

/// 캘린더 spec dict → 핸들.
///
/// * `{"market": "US", "revision": "..."}` → 규칙 계산 NYSE 캘린더.
/// * `{"market": ..., "revision": ..., "open_days": [...], "range": ["...", "..."]}`
///   → 주입된 세션표. 범위 밖 날짜는 `Unknown` 이며 "휴장"으로 접히지 않는다.
///
/// `revision` 은 필수다 — 판정은 그것을 만든 캘린더 판본과 함께여야 재현된다.
fn build_calendar(spec: &Bound<'_, PyDict>) -> PyResult<CalendarHandle> {
    let market = market_of(&need_str(spec, "market")?)?;
    let revision = need_str(spec, "revision")?;
    let hours = dated_hours_of(spec)?;
    let has_open_days = spec
        .get_item("open_days")?
        .is_some_and(|value| !value.is_none());
    if !has_open_days {
        if !hours.is_empty() {
            return Err(PyValueError::new_err(
                "dated session_hours require an explicit open_days/range calendar",
            ));
        }
        if market != MarketId::Us {
            return Err(PyValueError::new_err(
                "규칙 계산 캘린더는 US 뿐이다 — 그 밖의 시장은 open_days·range 를 주입해야 한다",
            ));
        }
        return Ok(CalendarHandle::Rule(
            UsRuleCalendar::nyse(&revision).map_err(err)?,
        ));
    }
    let range = match spec.get_item("range")? {
        Some(v) if !v.is_none() => {
            let bounds: Vec<String> = v.extract()?;
            let [start, end] = bounds.as_slice() else {
                return Err(PyValueError::new_err(format!(
                    "range 는 (start, end) 두 날짜여야 한다 — {}개를 받았다",
                    bounds.len()
                )));
            };
            (iso_date(start)?, iso_date(end)?)
        }
        _ => {
            return Err(PyValueError::new_err(
                "open_days 를 주면 range 도 필수다 — 표가 덮지 않는 날짜는 Unknown 이어야 한다",
            ));
        }
    };
    Ok(CalendarHandle::Set(
        TradingDaySet::new(
            market,
            dates_of(spec, "open_days")?,
            dates_of(spec, "early_close_days")?,
            dates_of(spec, "ad_hoc_closures")?,
            range,
            &revision,
        )
        .and_then(|calendar| calendar.with_session_hours(hours))
        .map_err(err)?,
    ))
}

/// Resolved dated phase/finality boundaries, as local minutes from midnight.
#[pyfunction]
fn calendar_session_hours(
    py: Python<'_>,
    calendar: &Bound<'_, PyDict>,
    date: &str,
) -> PyResult<Py<PyAny>> {
    let handle = build_calendar(calendar)?;
    serialized(
        py,
        &handle
            .calendar()
            .session_hours(iso_date(date)?)
            .map_err(err)?,
    )
}

/// Batch calendar conversion: validate the injected table once, then resolve each date.
#[pyfunction]
fn calendar_session_hours_many(
    py: Python<'_>,
    calendar: &Bound<'_, PyDict>,
    dates: Vec<String>,
) -> PyResult<Py<PyAny>> {
    let handle = build_calendar(calendar)?;
    let calendar = handle.calendar();
    let mut hours = BTreeMap::new();
    for text in dates {
        let date = iso_date(&text)?;
        if calendar.is_open_day(date) != Some(true) {
            return Err(PyValueError::new_err(format!(
                "no known trading session on {date}"
            )));
        }
        hours.insert(text, calendar.session_hours(date).map_err(err)?);
    }
    serialized(py, &hours)
}

/// `(start, end]` 구간의 거래일 수. 미상 하루라도 있으면 `None`(부분 집계 금지).
#[pyfunction]
fn trading_days_between(
    calendar: &Bound<'_, PyDict>,
    start: &str,
    end: &str,
) -> PyResult<Option<u32>> {
    let handle = build_calendar(calendar)?;
    kernel_trading_days_between(handle.verdict(), iso_date(start)?, iso_date(end)?).map_err(err)
}

/// `start` 에서 거래일 `days` 개 뒤 날짜(ISO). 미상·스캔 한도 초과는 `None`.
#[pyfunction]
fn add_trading_days(
    calendar: &Bound<'_, PyDict>,
    start: &str,
    days: u32,
) -> PyResult<Option<String>> {
    let handle = build_calendar(calendar)?;
    let out = kernel_add_trading_days(handle.verdict(), iso_date(start)?, days).map_err(err)?;
    Ok(out.map(|d| d.to_string()))
}

// ── quant ───────────────────────────────────────────────────────────────────

/// 표준정규 역누적분포 `Φ⁻¹(p)`. `p` 는 열린 구간 `(0, 1)`.
#[pyfunction]
fn norm_ppf(p: f64) -> PyResult<f64> {
    numeric::norm_ppf(p).map_err(err)
}

fn var_method(method: &str) -> PyResult<VarMethod> {
    match method {
        "historical" => Ok(VarMethod::Historical),
        "parametric" => Ok(VarMethod::Parametric),
        other => Err(PyValueError::new_err(format!(
            "알 수 없는 VaR method: {other} (historical|parametric)"
        ))),
    }
}

/// VaR(alpha) — 양수 손실 크기. 표본 부족은 `None`.
#[pyfunction]
fn value_at_risk(returns: Vec<f64>, alpha: f64, method: &str) -> PyResult<Option<f64>> {
    risk_metrics::value_at_risk(&returns, alpha, var_method(method)?).map_err(err)
}

/// CVaR(alpha) — 양수 손실 크기. 표본 부족은 `None`.
#[pyfunction]
fn cvar(returns: Vec<f64>, alpha: f64, method: &str) -> PyResult<Option<f64>> {
    risk_metrics::conditional_value_at_risk(&returns, alpha, var_method(method)?).map_err(err)
}

/// equity 곡선의 최대 낙폭(비음수 분수).
#[pyfunction]
fn max_drawdown(equity_curve: Vec<f64>) -> PyResult<f64> {
    risk_metrics::max_drawdown(&equity_curve).map_err(err)
}

/// Bouchaud 제곱근 임팩트(bps).
#[pyfunction]
fn square_root_impact_bps(
    notional: f64,
    adv: f64,
    sigma_daily_bps: f64,
    coefficient: f64,
) -> PyResult<f64> {
    slippage::square_root_impact_bps(notional, adv, sigma_daily_bps, coefficient).map_err(err)
}

/// 주문 크기를 반영한 편측 슬리피지(bps). 계수 생략 = V2 기본 모델.
#[pyfunction]
#[pyo3(signature = (
    notional,
    adv,
    sigma_daily_bps,
    spread_bps,
    is_market_order,
    bouchaud_y=None,
    taker_impact_bps=None,
))]
#[allow(clippy::too_many_arguments)]
fn size_aware_slippage_bps(
    notional: f64,
    adv: f64,
    sigma_daily_bps: f64,
    spread_bps: f64,
    is_market_order: bool,
    bouchaud_y: Option<f64>,
    taker_impact_bps: Option<f64>,
) -> PyResult<f64> {
    let default = SizeAwareSlippageModel::default();
    let model = SizeAwareSlippageModel::new(
        bouchaud_y.unwrap_or(default.bouchaud_y()),
        taker_impact_bps.unwrap_or(default.taker_impact_bps()),
    )
    .map_err(err)?;
    slippage::size_aware_slippage_bps(
        notional,
        adv,
        sigma_daily_bps,
        spread_bps,
        is_market_order,
        &model,
    )
    .map_err(err)
}

/// ATR 스톱거리 하한 적용(넓히기 전용).
///
/// `stop_stat` = Python 원본의 미반올림 float, `stop_price` = `mode` 로 격자에 되올린 `(raw, scale)`.
#[pyfunction]
#[pyo3(signature = (entry, stop, atr, min_stop_atr, mode))]
fn apply_stop_atr_floor(
    py: Python<'_>,
    entry: &Bound<'_, PyAny>,
    stop: &Bound<'_, PyAny>,
    atr: Option<f64>,
    min_stop_atr: f64,
    mode: &str,
) -> PyResult<Py<PyAny>> {
    let floor = kernel_stop_floor(
        to_price(entry)?,
        to_price(stop)?,
        atr,
        min_stop_atr,
        round_mode(mode)?,
    )
    .map_err(err)?;
    let out = PyDict::new(py);
    out.set_item("stop_stat", floor.stop_stat())?;
    out.set_item("stop_price", price_pair(floor.stop_price()))?;
    out.set_item("floored", floor.floored())?;
    out.set_item("floor_distance", floor.floor_distance())?;
    Ok(out.into_any().unbind())
}

/// 진입 이후 경로의 MFE/MAE. 전방 봉이 없으면 `None`(0 대체 금지).
///
/// `mfe_bar`/`mae_bar` 는 Python 의 `-1` 센티널이 아니라 `None` 이다.
#[pyfunction]
#[pyo3(signature = (
    entry_price,
    highs,
    lows,
    price_scale,
    stop_price=None,
    mae_r_floor=None,
    mfe_r_cap=None,
))]
#[allow(clippy::too_many_arguments)]
fn compute_mfe_mae(
    py: Python<'_>,
    entry_price: i64,
    highs: Vec<i64>,
    lows: Vec<i64>,
    price_scale: i64,
    stop_price: Option<i64>,
    mae_r_floor: Option<f64>,
    mfe_r_cap: Option<f64>,
) -> PyResult<Option<Py<PyAny>>> {
    let scale = scale_of(price_scale)?;
    let clamps = ExcursionClamps::new(mae_r_floor, mfe_r_cap).map_err(err)?;
    let stop = match stop_price {
        Some(raw) => Some(price_of(raw, scale)?),
        None => None,
    };
    let excursions = kernel_mfe_mae(
        price_of(entry_price, scale)?,
        &to_prices(&highs, scale)?,
        &to_prices(&lows, scale)?,
        stop,
        &clamps,
    )
    .map_err(err)?;
    let Some(value) = excursions else {
        return Ok(None);
    };
    let out = PyDict::new(py);
    out.set_item("mfe_pct", value.mfe_pct())?;
    out.set_item("mae_pct", value.mae_pct())?;
    out.set_item("mfe_r", value.mfe_r())?;
    out.set_item("mae_r", value.mae_r())?;
    out.set_item("mfe_bar", value.mfe_bar())?;
    out.set_item("mae_bar", value.mae_bar())?;
    Ok(Some(out.into_any().unbind()))
}

/// 5축 confluence 등급. 컷은 인자로만 들어온다 — 커널은 env 를 읽지 않는다.
#[pyfunction]
#[pyo3(signature = (
    votes,
    candidate_types,
    support_zone_count,
    leadership_measured,
    screener_tags,
    leader_tags,
    playbook_score,
    a_cut,
    b_cut,
    playbook_cut,
))]
#[allow(clippy::too_many_arguments)]
fn compute_candidate_grade(
    py: Python<'_>,
    votes: Vec<String>,
    candidate_types: Vec<String>,
    support_zone_count: Option<i64>,
    leadership_measured: bool,
    screener_tags: Option<Vec<String>>,
    leader_tags: Vec<String>,
    playbook_score: Option<f64>,
    a_cut: usize,
    b_cut: usize,
    playbook_cut: f64,
) -> PyResult<Py<PyAny>> {
    let cuts = GradeCuts::new(a_cut, b_cut, playbook_cut).map_err(err)?;
    let inputs = GradeInputs {
        votes: &votes,
        candidate_types: &candidate_types,
        support_zone_count,
        leadership_measured,
        screener_tags: screener_tags.as_deref(),
        leader_tags: &leader_tags,
        playbook_score,
    };
    let result = grade(&inputs, &cuts);
    let contract = PyDict::new(py);
    contract.set_item("metric", result.measurement_contract.metric)?;
    contract.set_item("horizon_days", result.measurement_contract.horizon_days)?;
    contract.set_item("basis", result.measurement_contract.basis)?;
    contract.set_item(
        "observation_unit",
        result.measurement_contract.observation_unit,
    )?;
    contract.set_item(
        "min_observations",
        result.measurement_contract.min_observations,
    )?;
    contract.set_item("min_abs_t", result.measurement_contract.min_abs_t)?;
    contract.set_item(
        "rule_version",
        result.measurement_contract.rule_version.as_str(),
    )?;
    let out = PyDict::new(py);
    out.set_item("grade", result.grade.code())?;
    out.set_item(
        "axes_hit",
        result
            .axes_hit
            .iter()
            .map(|axis| axis.code())
            .collect::<Vec<_>>(),
    )?;
    out.set_item(
        "axes_missing",
        result
            .axes_missing
            .iter()
            .map(|axis| axis.code())
            .collect::<Vec<_>>(),
    )?;
    out.set_item("basis", result.basis.code())?;
    out.set_item("measurement_contract", contract)?;
    Ok(out.into_any().unbind())
}

// ── regime ──────────────────────────────────────────────────────────────────

/// 장기 추세 라벨 + raw 지표. 히스토리 부족·손상봉은 `None`.
#[pyfunction]
fn compute_trend_state(
    py: Python<'_>,
    bars: &Bound<'_, PyAny>,
    price_scale: i64,
) -> PyResult<Option<Py<PyAny>>> {
    let bars = to_bars(bars, scale_of(price_scale)?)?;
    let Some((state, metrics)) = regime::compute_trend_state(&bars).map_err(err)? else {
        return Ok(None);
    };
    let out = PyDict::new(py);
    out.set_item("state", state.code())?;
    out.set_item("metrics", serialized(py, &metrics)?)?;
    Ok(Some(out.into_any().unbind()))
}

/// 변동성 라벨 + raw 지표. `board` = KOSPI|KOSDAQ.
#[pyfunction]
fn compute_volatility_state(
    py: Python<'_>,
    bars: &Bound<'_, PyAny>,
    price_scale: i64,
    board: &str,
) -> PyResult<Option<Py<PyAny>>> {
    let bars = to_bars(bars, scale_of(price_scale)?)?;
    let board = regime::Board::from_code(board).map_err(err)?;
    let Some((state, metrics)) = regime::compute_volatility_state(&bars, board).map_err(err)?
    else {
        return Ok(None);
    };
    let out = PyDict::new(py);
    out.set_item("state", state.code())?;
    out.set_item("metrics", serialized(py, &metrics)?)?;
    Ok(Some(out.into_any().unbind()))
}

/// `trend x volatility` 합성 코호트 라벨. 한쪽이라도 없으면 `None`.
#[pyfunction]
#[pyo3(signature = (trend_state=None, volatility_state=None))]
fn compute_composite_regime(
    trend_state: Option<&str>,
    volatility_state: Option<&str>,
) -> PyResult<Option<String>> {
    let trend = match trend_state {
        Some(code) => Some(regime::TrendState::from_code(code).map_err(err)?),
        None => None,
    };
    let vol = match volatility_state {
        Some(code) => Some(regime::VolatilityState::from_code(code).map_err(err)?),
        None => None,
    };
    Ok(regime::compute_composite_regime(trend, vol))
}

// ── sector RS ───────────────────────────────────────────────────────────────

/// 횡단면 섹터 상대강도표(랭크 오름차순, 1 = 최강).
#[pyfunction]
#[pyo3(signature = (members, params=None))]
fn compute_sector_rs_map(
    py: Python<'_>,
    members: &Bound<'_, PyAny>,
    params: Option<&Bound<'_, PyDict>>,
) -> PyResult<Py<PyAny>> {
    let mut parsed: Vec<SectorMemberReturn> = Vec::new();
    for item in members.try_iter()? {
        let d = dict_of(&item?, "member")?;
        parsed.push(SectorMemberReturn {
            symbol: need_str(&d, "symbol")?,
            sector: need_str(&d, "sector")?,
            market_cap_krw: need_f64(&d, "market_cap_krw")?,
            return_pct: need_f64(&d, "return_pct")?,
        });
    }
    let default = SectorRsParams::default();
    let params = match params {
        None => default,
        Some(d) => SectorRsParams::new(
            match opt_i64(d, "min_members")? {
                Some(v) => usize::try_from(v).map_err(err)?,
                None => default.min_members(),
            },
            match opt_i64(d, "min_sectors_for_rank")? {
                Some(v) => usize::try_from(v).map_err(err)?,
                None => default.min_sectors_for_rank(),
            },
            opt_f64(d, "leading_quantile")?.unwrap_or(default.leading_quantile()),
            opt_f64(d, "lagging_quantile")?.unwrap_or(default.lagging_quantile()),
        )
        .map_err(err)?,
    };
    let map = kernel_rs(&parsed, params);
    let out = PyList::empty(py);
    for signal in map.signals() {
        out.append(serialized(py, signal)?)?;
    }
    Ok(out.into_any().unbind())
}

// ── bar integrity ───────────────────────────────────────────────────────────

/// 일봉 시계열 무결성. 캘린더가 없으면 `UNKNOWN` 이며 기대 봉 수를 0 으로 채우지 않는다.
///
/// `spec` 키: `latest_completed_session`(ISO), `pit_cutoff_ns`, `price_basis`,
/// `price_basis_boundary`, `age_seconds`, `max_age_seconds` — 전부 선택.
#[pyfunction]
#[pyo3(signature = (bars, price_scale, market, spec=None, calendar=None))]
fn daily_series_integrity(
    py: Python<'_>,
    bars: &Bound<'_, PyAny>,
    price_scale: i64,
    market: &str,
    spec: Option<&Bound<'_, PyDict>>,
    calendar: Option<&Bound<'_, PyDict>>,
) -> PyResult<Py<PyAny>> {
    let bars = to_bars(bars, scale_of(price_scale)?)?;
    let market = market_of(market)?;
    let handle = match calendar {
        Some(d) => Some(build_calendar(d)?),
        None => None,
    };
    let integrity_spec = match spec {
        None => DailyIntegritySpec::default(),
        Some(d) => DailyIntegritySpec {
            latest_completed_session: match opt_str(d, "latest_completed_session")? {
                Some(text) => Some(iso_date(&text)?),
                None => None,
            },
            pit_cutoff_ns: opt_i64(d, "pit_cutoff_ns")?,
            price_basis: opt_str(d, "price_basis")?,
            price_basis_boundary: opt_bool(d, "price_basis_boundary", false)?,
            age_seconds: opt_f64(d, "age_seconds")?,
            max_age_seconds: opt_f64(d, "max_age_seconds")?,
        },
    };
    let integrity = kernel_daily_integrity(
        &bars,
        market,
        handle.as_ref().map(CalendarHandle::verdict),
        &integrity_spec,
    )
    .map_err(err)?;
    serialized(py, &integrity)
}

// ── 등록 ────────────────────────────────────────────────────────────────────

/// 커널 함수를 `stockcore` 모듈에 등록한다.
/// `stock_data::structure::volume_profile::session_profile` — one session's
/// regular-session volume at price on the tick at its high (the
/// `volume_profiles.v1` row's grid and bins), plus the default levels' POC and
/// value-area bins (the overlap check compares them). The session's
/// regular-session bars come as columns, oldest first (`ts_ns` = bar start,
/// prices raw at `scale`) — a 5-year archive is ~250M bars, so no dict per bar.
/// `None` when no volume landed.
#[pyfunction]
#[pyo3(signature = (market, bar_source, ts_ns, open, high, low, close, volume, scale))]
#[allow(clippy::too_many_arguments)]
fn volume_profile_session(
    py: Python<'_>,
    market: &str,
    bar_source: &str,
    ts_ns: Vec<i64>,
    open: Vec<i64>,
    high: Vec<i64>,
    low: Vec<i64>,
    close: Vec<i64>,
    volume: Vec<i64>,
    scale: u8,
) -> PyResult<Py<PyAny>> {
    let market = market_of(market)?;
    let source = match bar_source {
        "M1" => VpSource::M1,
        "M5" => VpSource::M5,
        other => {
            return Err(PyValueError::new_err(format!(
                "bar_source 는 M1 또는 M5 다: {other}"
            )));
        }
    };
    let n = ts_ns.len();
    if [open.len(), high.len(), low.len(), close.len(), volume.len()]
        .iter()
        .any(|&len| len != n)
    {
        return Err(PyValueError::new_err(
            "ts_ns·open·high·low·close·volume 의 길이가 같아야 한다",
        ));
    }
    let bars = (0..n)
        .map(|k| {
            Bar::new(
                ts_ns[k],
                price_of(open[k], scale)?,
                price_of(high[k], scale)?,
                price_of(low[k], scale)?,
                price_of(close[k], scale)?,
                volume[k],
            )
            .map_err(err)
        })
        .collect::<PyResult<Vec<Bar>>>()?;
    let Some(profile) = kernel_session_profile(market, source, &bars).map_err(err)? else {
        return Ok(py.None());
    };
    let Some(first_bin) = profile.first_bin() else {
        return Ok(py.None());
    };
    let Some(levels) = profile_levels(&profile, &VpParams::default()).map_err(err)? else {
        return Ok(py.None());
    };
    let bin = profile.grid().bin();
    let volumes = profile
        .volumes()
        .iter()
        .map(|&v| i64::try_from(v).map_err(err))
        .collect::<PyResult<Vec<i64>>>()?;
    let total = i64::try_from(profile.total_volume()).map_err(err)?;
    let d = PyDict::new(py);
    d.set_item("price_scale", profile.grid().price_scale())?;
    d.set_item("bin_width", bin)?;
    d.set_item("first_bin", first_bin)?;
    d.set_item("volumes", volumes)?;
    d.set_item("total_volume", total)?;
    d.set_item("session_bars", profile.bars())?;
    d.set_item("first_bar_ns", profile.first_ns())?;
    d.set_item("last_bar_ns", profile.last_ns())?;
    d.set_item("poc_bin", levels.poc.bin)?;
    d.set_item("val_bin", levels.val.raw().div_euclid(bin))?;
    d.set_item("vah_bin", levels.vah.raw().div_euclid(bin) - 1)?;
    Ok(d.into_any().unbind())
}

/// One span's `{buy, sell, other, path_high, path_low, units}` (`stock_data::volume_delta::Delta`).
fn delta_dict(py: Python<'_>, delta: &Delta) -> PyResult<Py<PyAny>> {
    let d = PyDict::new(py);
    d.set_item("buy", delta.buy)?;
    d.set_item("sell", delta.sell)?;
    d.set_item("other", delta.other)?;
    d.set_item("path_high", delta.path_high)?;
    d.set_item("path_low", delta.path_low)?;
    d.set_item("units", delta.units)?;
    Ok(d.into_any().unbind())
}

/// `stock_data::volume_delta::Delta::approximate` — one session's approximate volume delta: each
/// regular-session bar (oldest first; `opens`·`closes` raw at one scale) signed by its polarity
/// (TradingView's Up/Down Volume, the previous bar of the same session for a bar that closes at its
/// open; the session's first such bar is `other`). The `session_deltas.v1` `APPROX_BARS` row's span.
/// Columns, not a dict per bar.
#[pyfunction]
#[pyo3(signature = (opens, closes, volumes))]
fn volume_delta_bars(
    py: Python<'_>,
    opens: Vec<i64>,
    closes: Vec<i64>,
    volumes: Vec<i64>,
) -> PyResult<Py<PyAny>> {
    let delta = Delta::approximate(&opens, &closes, &volumes).map_err(err)?;
    delta_dict(py, &delta)
}

/// `stock_data::volume_delta::Delta::push` over one session's seconds, in time order — the measured
/// volume delta of the `trade_flow.v1` rows (`buys[i]`·`sells[i]`·`others[i]` = second `i`'s
/// buy-initiated, sell-initiated and no-side volume). The `session_deltas.v1` `MEASURED_FLOW` row's
/// span.
#[pyfunction]
#[pyo3(signature = (buys, sells, others))]
fn volume_delta_seconds(
    py: Python<'_>,
    buys: Vec<i64>,
    sells: Vec<i64>,
    others: Vec<i64>,
) -> PyResult<Py<PyAny>> {
    if sells.len() != buys.len() || others.len() != buys.len() {
        return Err(PyValueError::new_err(format!(
            "buys·sells·others 의 길이가 같아야 한다 ({}·{}·{})",
            buys.len(),
            sells.len(),
            others.len()
        )));
    }
    let mut delta = Delta::default();
    for ((&buy, &sell), &other) in buys.iter().zip(&sells).zip(&others) {
        delta.push(buy, sell, other).map_err(err)?;
    }
    delta_dict(py, &delta)
}

pub fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(volume_profile_session, m)?)?;
    m.add_function(wrap_pyfunction!(volume_delta_bars, m)?)?;
    m.add_function(wrap_pyfunction!(volume_delta_seconds, m)?)?;
    // The rule the two above compute by — the `session_deltas.v1` row's `rule`.
    m.add("VOLUME_DELTA_RULE", VOLUME_DELTA_RULE)?;
    m.add_function(wrap_pyfunction!(calendar_session_hours, m)?)?;
    m.add_function(wrap_pyfunction!(calendar_session_hours_many, m)?)?;
    m.add_function(wrap_pyfunction!(atr, m)?)?;
    m.add_function(wrap_pyfunction!(avg_volume, m)?)?;
    m.add_function(wrap_pyfunction!(rsi, m)?)?;
    m.add_function(wrap_pyfunction!(sma, m)?)?;
    m.add_function(wrap_pyfunction!(bollinger, m)?)?;
    m.add_function(wrap_pyfunction!(true_range, m)?)?;
    m.add_function(wrap_pyfunction!(tick_size, m)?)?;
    m.add_function(wrap_pyfunction!(round_to_market_tick, m)?)?;
    m.add_function(wrap_pyfunction!(is_tick_aligned, m)?)?;
    m.add_function(wrap_pyfunction!(kr_cost_round_trip_pct, m)?)?;
    m.add_function(wrap_pyfunction!(us_cost_round_trip_pct, m)?)?;
    m.add_function(wrap_pyfunction!(realized_costs_kr, m)?)?;
    m.add_function(wrap_pyfunction!(realized_costs_us, m)?)?;
    m.add_function(wrap_pyfunction!(resample, m)?)?;
    m.add_function(wrap_pyfunction!(detect_swings, m)?)?;
    m.add_function(wrap_pyfunction!(nearest_swing_levels, m)?)?;
    m.add_function(wrap_pyfunction!(contraction_depths, m)?)?;
    m.add_function(wrap_pyfunction!(cluster_levels, m)?)?;
    m.add_function(wrap_pyfunction!(us_market_holidays, m)?)?;
    m.add_function(wrap_pyfunction!(us_early_close_days, m)?)?;
    m.add_function(wrap_pyfunction!(kr_session_phase, m)?)?;
    m.add_function(wrap_pyfunction!(us_session_phase, m)?)?;
    m.add_function(wrap_pyfunction!(trading_days_between, m)?)?;
    m.add_function(wrap_pyfunction!(add_trading_days, m)?)?;
    m.add_function(wrap_pyfunction!(norm_ppf, m)?)?;
    m.add_function(wrap_pyfunction!(value_at_risk, m)?)?;
    m.add_function(wrap_pyfunction!(cvar, m)?)?;
    m.add_function(wrap_pyfunction!(max_drawdown, m)?)?;
    m.add_function(wrap_pyfunction!(square_root_impact_bps, m)?)?;
    m.add_function(wrap_pyfunction!(size_aware_slippage_bps, m)?)?;
    m.add_function(wrap_pyfunction!(apply_stop_atr_floor, m)?)?;
    m.add_function(wrap_pyfunction!(compute_mfe_mae, m)?)?;
    m.add_function(wrap_pyfunction!(compute_candidate_grade, m)?)?;
    m.add_function(wrap_pyfunction!(compute_trend_state, m)?)?;
    m.add_function(wrap_pyfunction!(compute_volatility_state, m)?)?;
    m.add_function(wrap_pyfunction!(compute_composite_regime, m)?)?;
    m.add_function(wrap_pyfunction!(compute_sector_rs_map, m)?)?;
    m.add_function(wrap_pyfunction!(daily_series_integrity, m)?)?;
    Ok(())
}
