//! `overlays.rsi` · `overlays.macd` — the chart's lower panes (owner 2026-10-07: "차트 지표도 너무
//! 비어 있다"). Display only, not a trading input. Both come from the kernel's own functions, no
//! new formula: RSI is `stock_data::indicators::wilder_rsi_series` (one pass; each point equals the
//! single-value `wilder_rsi` on the closes up to that bar — pinned in stock-data), MACD is
//! `ema_series(12) − ema_series(26)` with the signal `ema_series_values(9)` over that line.
//! Values align with the served bars `closes[from..]`; a bar whose value does not exist yet is null.

use serde_json::{Value, json};
use stock_data::indicators::{ema_series, ema_series_values, wilder_rsi_series};
use stock_domain::numeric::Price;

use super::unstated;
use crate::surface_http::blank;

/// RSI period (bars).
pub const RSI_PERIOD: usize = 14;
/// MACD fast · slow · signal windows (bars).
pub const MACD_WINDOWS: (usize, usize, usize) = (12, 26, 9);

/// The `rsi` rule in words (the desk shows it as the source note).
pub const RSI_RULE_TEXT: &str = "와일더 RSI(종가, 14봉) — stock_data::indicators::wilder_rsi_series(봉마다 wilder_rsi 와 같은 값), \
    15봉이 차기 전은 null · 표시 전용(매매 판단 입력 아님)";
/// The `macd` rule in words.
pub const MACD_RULE_TEXT: &str = "MACD(종가, 12·26·9) — ema_series(12) − ema_series(26), 시그널 = ema_series_values(9), \
    히스토그램 = MACD − 시그널 · 표시 전용(매매 판단 입력 아님)";

fn round(value: f64, places: i32) -> Value {
    if !value.is_finite() {
        return Value::Null;
    }
    let factor = 10f64.powi(places);
    json!((value * factor).round() / factor)
}

fn points(series: &[Option<f64>], from: usize, places: i32) -> Vec<Value> {
    series[from.min(series.len())..]
        .iter()
        .map(|v| v.map_or(Value::Null, |v| round(v, places)))
        .collect()
}

/// Why an oscillator's last value is blank: the kernel refused the closes (`error`), fewer than
/// `need` of the `have` bars it reads (`scope` names them) — its warm-up — or a value that is
/// not finite once warm.
fn last_blank(what: &str, need: usize, have: usize, scope: &str, error: Option<&str>) -> Value {
    if let Some(why) = error {
        return blank::error(
            format!("{what} 계산 실패 — {why}"),
            "stock_data::indicators",
            why,
            None,
        );
    }
    if have < need {
        return blank::not_ready(
            format!("{scope} {have}개 — {what} 값은 봉 {need}개부터"),
            u64::try_from(have).ok(),
            u64::try_from(need).ok(),
            "봉",
        );
    }
    blank::unjudgeable(
        format!("{what} 값이 유한하지 않음 — 표시하지 않음"),
        "종가",
        "유한하지 않음",
    )
}

/// `overlays.rsi` over every completed close (`scope` names them — what a blank `last` counts).
pub(crate) fn rsi_overlay(closes: &[Price], from: usize, scope: &str) -> Value {
    let (series, error) = match wilder_rsi_series(closes, RSI_PERIOD) {
        Ok(series) => (series, None),
        Err(why) => (vec![None; closes.len()], Some(why.to_string())),
    };
    let mut value = json!({
        "period": RSI_PERIOD,
        "values": points(&series, from, 2),
        "last": series.last().copied().flatten().map_or(Value::Null, |v| round(v, 2)),
    });
    // `wilder_rsi_series`: the first value needs the period's changes, `RSI_PERIOD` + 1 closes.
    blank::reason_nulls(&mut value, |key: &str| match key {
        "last" => last_blank(
            &format!("RSI({RSI_PERIOD})"),
            RSI_PERIOD + 1,
            closes.len(),
            scope,
            error.as_deref(),
        ),
        _ => unstated("chart overlays.rsi", key),
    });
    value
}

/// `overlays.macd` over every completed close; `scale` = the price scale (MACD is in price units),
/// `scope` names the closes (what a blank `last` counts).
pub(crate) fn macd_overlay(closes: &[Price], from: usize, scale: u8, scope: &str) -> Value {
    let (fast, slow, signal) = MACD_WINDOWS;
    let empty = || vec![None; closes.len()];
    // A refused series is all null and says why (`last` below).
    let mut errors: Vec<String> = Vec::new();
    let f = ema_series(closes, fast).unwrap_or_else(|why| {
        errors.push(why.to_string());
        empty()
    });
    let s = ema_series(closes, slow).unwrap_or_else(|why| {
        errors.push(why.to_string());
        empty()
    });
    let line: Vec<Option<f64>> = f.iter().zip(&s).map(|(a, b)| Some((*a)? - (*b)?)).collect();
    let sig = ema_series_values(&line, signal).unwrap_or_else(|why| {
        errors.push(why.to_string());
        empty()
    });
    let hist: Vec<Option<f64>> = line
        .iter()
        .zip(&sig)
        .map(|(m, g)| Some((*m)? - (*g)?))
        .collect();
    let places = i32::from(scale) + 2;
    let last = |xs: &[Option<f64>]| {
        xs.last()
            .copied()
            .flatten()
            .map_or(Value::Null, |v| round(v, places))
    };
    let mut latest =
        json!({"macd": last(&line), "signal_line": last(&sig), "histogram": last(&hist)});
    // The MACD line needs the slow average's window; the signal (and the histogram) another
    // `signal` − 1 points of that line.
    let error = (!errors.is_empty()).then(|| errors.join("; "));
    blank::reason_nulls(&mut latest, |key: &str| match key {
        "macd" => last_blank(
            &format!("MACD 선({fast}·{slow})"),
            slow,
            closes.len(),
            scope,
            error.as_deref(),
        ),
        "signal_line" | "histogram" => last_blank(
            &format!("MACD 시그널({signal})"),
            slow + signal - 1,
            closes.len(),
            scope,
            error.as_deref(),
        ),
        _ => unstated("chart overlays.macd.last", key),
    });
    json!({
        "fast": fast,
        "slow": slow,
        "signal": signal,
        "macd": points(&line, from, places),
        "signal_line": points(&sig, from, places),
        "histogram": points(&hist, from, places),
        "last": latest,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use stock_data::indicators::wilder_rsi;
    use stock_domain::numeric::Fixed;

    fn closes(raw: &[i64]) -> Vec<Price> {
        raw.iter()
            .map(|r| Fixed::new(*r, 0).expect("scale 0"))
            .collect()
    }

    #[test]
    fn rsi_points_equal_the_single_value_function_at_each_bar() {
        let c = closes(&[
            100, 102, 101, 105, 107, 106, 108, 111, 109, 112, 115, 113, 116, 118, 117, 121, 119,
            122, 125, 124,
        ]);
        let v = rsi_overlay(&c, 0, "완료 봉");
        let values = v["values"].as_array().expect("values");
        assert_eq!(values.len(), c.len());
        for (i, point) in values.iter().enumerate() {
            match wilder_rsi(&c[..=i], RSI_PERIOD).expect("well formed") {
                None => assert!(point.is_null(), "bar {i} warms up"),
                Some(x) => assert_eq!(point, &round(x, 2), "bar {i}"),
            }
        }
        assert!(values[..RSI_PERIOD].iter().all(Value::is_null));
        assert!(!values[RSI_PERIOD].is_null());
        assert_eq!(v["last"], values[values.len() - 1]);
    }

    #[test]
    fn macd_is_fast_minus_slow_and_the_histogram_is_macd_minus_signal() {
        let raw: Vec<i64> = (0..60).map(|i| 1000 + (i * 7) % 23 * 3 + i * 2).collect();
        let c = closes(&raw);
        let v = macd_overlay(&c, 0, 0, "완료 봉");
        let f = ema_series(&c, 12).expect("fast");
        let s = ema_series(&c, 26).expect("slow");
        let macd = v["macd"].as_array().expect("macd");
        let sig = v["signal_line"].as_array().expect("signal");
        let hist = v["histogram"].as_array().expect("hist");
        assert_eq!(macd.len(), 60);
        assert!(
            macd[..25].iter().all(Value::is_null),
            "slow EMA warms up at bar 25"
        );
        assert_eq!(macd[25], round(f[25].unwrap() - s[25].unwrap(), 2));
        assert!(
            sig[..33].iter().all(Value::is_null),
            "signal needs 9 MACD points"
        );
        assert!(!sig[33].is_null());
        let h = hist[40].as_f64().unwrap();
        let expect = macd[40].as_f64().unwrap() - sig[40].as_f64().unwrap();
        assert!((h - expect).abs() < 0.011, "rounded parts");
    }

    /// Timing only (run with `--ignored --nocapture`): the longest chart input (~20 sessions of
    /// 1-minute bars) — the one-pass series against the per-bar recomputation it replaced.
    #[test]
    #[ignore]
    fn timing_one_pass_vs_per_bar_recompute() {
        let raw: Vec<i64> = (0..8_000)
            .map(|i| 50_000 + (i * 37 % 211) - 105 + i / 7)
            .collect();
        let c = closes(&raw);
        let t0 = std::time::Instant::now();
        let v = rsi_overlay(&c, c.len() - 731, "완료 봉");
        let m = macd_overlay(&c, c.len() - 731, 0, "완료 봉");
        let one_pass = t0.elapsed();
        let t1 = std::time::Instant::now();
        let old: Vec<Option<f64>> = (1..=c.len())
            .map(|end| wilder_rsi(&c[..end], RSI_PERIOD).ok().flatten())
            .collect();
        let per_bar = t1.elapsed();
        assert_eq!(v["last"], round(old.last().copied().flatten().unwrap(), 2));
        assert!(m["last"]["macd"].is_number());
        println!(
            "bars {} · rsi+macd one pass {:?} · rsi per-bar recompute {:?}",
            c.len(),
            one_pass,
            per_bar
        );
    }

    #[test]
    fn served_window_starts_at_from() {
        let c = closes(&(0..40).map(|i| 500 + i).collect::<Vec<_>>());
        assert_eq!(
            rsi_overlay(&c, 30, "완료 봉")["values"]
                .as_array()
                .unwrap()
                .len(),
            10
        );
        assert_eq!(
            macd_overlay(&c, 30, 0, "완료 봉")["histogram"]
                .as_array()
                .unwrap()
                .len(),
            10
        );
    }
}
