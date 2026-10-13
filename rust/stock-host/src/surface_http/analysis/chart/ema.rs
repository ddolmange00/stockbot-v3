//! `overlays.ema` — exponential moving averages of the close
//! (`stock_data::indicators::ema_series`), the same item shape as `overlays.ma`
//! (`window`, `values` aligned with the served bars, `last`, `close_vs_pct`), so the chart's
//! completed-bar alignment treats both alike. `ma` stays the simple average.

use serde_json::{Value, json};
use stock_data::bar::to_f64;
use stock_data::indicators::ema_series;
use stock_domain::numeric::Price;

use super::{average_blank, unstated};
use crate::surface_http::blank;

/// EMA windows (bars).
pub const EMA_WINDOWS: [usize; 4] = [8, 14, 21, 55];

/// The `ema` overlay rule in words (the desk shows it as the source note).
pub const EMA_RULE_TEXT: &str = "지수 이동평균(종가, 창 8·14·21·55봉) — stock_data::indicators::ema_series, \
    첫 창 단순평균에서 시작해 봉마다 2/(창+1) 가중, 창이 차기 전은 null";

fn stat(value: f64, scale: u8) -> Value {
    if !value.is_finite() {
        return Value::Null;
    }
    let factor = 10f64.powi(i32::from(scale) + 2);
    json!((value * factor).round() / factor)
}

fn pct(value: f64) -> Value {
    if value.is_finite() {
        json!((value * 100.0).round() / 100.0)
    } else {
        Value::Null
    }
}

/// The `ema` overlay over `closes` (every completed bar, one scale `scale`; `scope` names them —
/// what a blank `last` counts); `values` covers the served bars `closes[from..]`.
pub(crate) fn ema_overlay(closes: &[Price], from: usize, scale: u8, scope: &str) -> Value {
    let last_close = closes.last().map(|c| to_f64(*c));
    let items: Vec<Value> = EMA_WINDOWS
        .iter()
        .map(|&w| {
            let (series, error) = match ema_series(closes, w) {
                Ok(series) => (series, None),
                Err(why) => (vec![None; closes.len()], Some(why.to_string())),
            };
            let last = series.last().copied().flatten();
            let mut item = json!({
                "window": w,
                "values": series[from.min(series.len())..]
                    .iter()
                    .map(|v| v.map_or(Value::Null, |v| stat(v, scale)))
                    .collect::<Vec<_>>(),
                "last": last.map_or(Value::Null, |v| stat(v, scale)),
                "close_vs_pct": match (last, last_close) {
                    (Some(v), Some(c)) => pct((c / v - 1.0) * 100.0),
                    _ => Value::Null,
                },
            });
            // `ema_series`: a refusal, the window not full yet, or a series that stopped at a
            // value that is not a positive finite number.
            let why_last = || match &error {
                Some(why) => blank::error(
                    format!("지수 이동평균 {w}봉 계산 실패 — {why}"),
                    "stock_data::indicators::ema_series",
                    why,
                    None,
                ),
                None => average_blank("지수 이동평균", w, closes.len(), scope),
            };
            blank::reason_nulls(&mut item, |key: &str| match key {
                "last" => why_last(),
                "close_vs_pct" if last.is_none() => why_last(),
                "close_vs_pct" => blank::unjudgeable(
                    "마지막 종가 대비 % 가 유한하지 않음",
                    "종가·지수 이동평균",
                    "유한하지 않음",
                ),
                _ => unstated("chart overlays.ema", key),
            });
            item
        })
        .collect();
    json!(items)
}

#[cfg(test)]
mod tests {
    use super::*;
    use stock_domain::numeric::Fixed;

    #[test]
    fn values_cover_the_served_bars_and_null_before_the_window_fills() {
        let closes: Vec<Price> = (0..60).map(|i| Fixed::new(1_000 + i, 0).unwrap()).collect();
        let v = ema_overlay(&closes, 10, 0, "완료 봉");
        let items = v.as_array().unwrap();
        assert_eq!(items.len(), EMA_WINDOWS.len());
        for item in items {
            let w = item["window"].as_u64().unwrap() as usize;
            let values = item["values"].as_array().unwrap();
            assert_eq!(values.len(), 50);
            for (k, value) in values.iter().enumerate() {
                assert_eq!(value.is_null(), 10 + k + 1 < w, "window {w} bar {}", 10 + k);
            }
            assert!(item["last"].is_number());
        }
    }
}
