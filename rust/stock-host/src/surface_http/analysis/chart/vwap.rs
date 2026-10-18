//! The session VWAP, the anchored VWAPs and the volume profile's value area on the instrument
//! chart (`overlays.vwap`, `overlays.avwap[]`, `overlays.volume_profile.value_area` —
//! `plan/impl/DESK-1018.md` §3.6, lead 2026-10-18). The chart route computes none of them on its
//! own: each is the function the runner or the analysis producer already calls, over the bars the
//! chart serves.
//!
//! | overlay | function | bars |
//! |---|---|---|
//! | `vwap.session` | `stock_data::intraday_levels::session_vwap` — the runner's intraday evidence (`structure::intraday_bands::intraday_evidence`): the volume-weighted typical price `(H + L + C) / 3` and its volume-weighted σ, bands at ±1σ and ±2σ | an intraday answer's completed `REGULAR` bars of each trade date, each point from the session's first bar read (served or warm-up) through its own — no look-ahead; an `M5` answer reads its `M5` bars (`resolution`) |
//! | `avwap[]` | `stock_data::structure::intraday_bands::{vwap_anchors, VwapSums}` — the runner's anchored VWAP (`composition::derive`, "Confluence"): each bar adds `(H + L) / 2 × volume` (its volume spread evenly over its range), exact integers, one half-even rounding onto the price scale | the completed bars from the anchor's bar through each point |
//! | `volume_profile.value_area` | `stock_data::screen::context::value_area` — the analysis producer's (`stock_analysis::company_us::price::technicals`, the overview's `vp_poc` · `vp_vah` · `vp_val`) | the completed daily bars of the single-set window (the function reads its last 120, at least 60), the last close and the window's Wilder ATR14 |
//!
//! # Anchors (`avwap[].anchor_kind`)
//!
//! Every kind is an item, with its series or the reason it has none:
//!
//! * `GAP_DAY` — the runner's `gap_day` (`vwap_anchors`: the latest day that opened outside the
//!   previous day's range and whose gap no bar since has filled), daily answers;
//! * `SWING_LOW` — the runner's `swing_low_d1` (the latest confirmed `D1` swing low, the `D1`
//!   pivot parameters), daily answers;
//! * `HIGH_52W` — the day of the 252-session high, the very pick of `range_52w` (latest at a tie),
//!   daily answers;
//! * `PICKED` — the bar the person clicked (`avwap_anchor=<row_ts>`, the bar's start in Unix
//!   seconds), daily and intraday answers;
//! * `EARNINGS` — no source on the chart route: the runner's disclosure anchor reads the DART poll
//!   and the SEC 8-Ks inside the runner (`Derivation::set_event_anchors`), the chart route holds
//!   neither; blank with that reason.
//!
//! `vwap_anchors` is called with no completed weeks: its weekly anchors are not drawn here, and
//! the daily ones do not read the weeks.
//!
//! # What differs from the runner (stated in `basis`)
//!
//! The runner sums each completed session from its stored session profile when one is knowable
//! (`SESSION_SUMS`) and from the session's daily bar otherwise (`D1_PROXY`). The chart route holds
//! no session-profile book (the runner's `VolumeProfileBook` is refreshed per market inside the
//! runner), so every daily session here is the runner's `D1_PROXY` path (`basis: D1_PROXY`); where
//! the runner had stored sums the two values differ by the proxy's error. An intraday answer's
//! anchored VWAP adds its own bars (`basis: SESSION_BARS`), as the runner's intraday refold adds
//! the session's bars.

use serde_json::{Value, json};
use stock_data::bar::{Bar, to_f64};
use stock_data::intraday_levels::session_vwap;
use stock_data::screen::context::value_area;
use stock_data::screen::pyf::{ohlcv_of, wilder_atr as legacy_atr};
use stock_data::structure::intraday_bands::{VwapSums, vwap_anchors};

use super::{
    Minute, RANGE_WINDOW, Row, Tf, high_52w_index, label_at, label_reason, stat, view_bar,
};
use crate::surface_http::blank;

/// Rule version of these overlays (bump on any change of a rule).
pub(crate) const VWAP_RULE: &str = "chart-vwap.2026-10-18.1";

/// `rules.vwap` of the chart answer.
pub(crate) const VWAP_RULE_TEXT: &str = "세션 VWAP — 분봉 답만: 거래일마다 정규장(REGULAR) 완료 봉의 대표가 (고 + 저 + 종) / 3 를 거래량으로 \
가중한 평균, 밴드 = 거래량 가중 표준편차 ±1σ · ±2σ(stock_data::intraday_levels::session_vwap — 러너의 장중 근거와 같은 함수). \
점마다 그 세션 첫 봉부터 그 봉까지(미래 봉 없음). 5분봉 답은 5분봉으로 셈(resolution). null = 정규장 밖 봉 · 진행 중 봉 · 가격 기준 단절 앞 봉 · 거래량 0";

/// `rules.avwap` of the chart answer.
pub(crate) const AVWAP_RULE_TEXT: &str = "앵커드 VWAP — 앵커 봉부터 그 봉까지 완료 봉마다 (고 + 저) / 2 × 거래량을 더해(봉의 거래량을 고저에 고르게 \
펼침) 정수로 나눈 값, 한 번만 가격 자릿수로 반올림(짝수 쪽)(stock_data::structure::intraday_bands::VwapSums — 러너의 앵커드 VWAP 과 같은 함수). \
앵커 = 갭 날(러너 gap_day) · 스윙 저점(러너 swing_low_d1) · 252세션 최고가 날 · 고른 봉(avwap_anchor=, 봉 시작 유닉스 초) · 실적일(차트 조회 모델에 원천 없음). \
일봉 세션은 러너의 일봉 대용 경로(D1_PROXY) — 러너는 저장된 세션 매물대가 있으면 그 합(SESSION_SUMS)을 써서 값이 다를 수 있음. \
분봉 답은 고른 봉만, 주봉 · 월봉은 그리지 않음";

/// `rules.volume_profile`'s value-area sentence.
pub(crate) const VALUE_AREA_RULE_TEXT: &str = "가치 영역(일봉만) — 분석 정본의 vp_poc · vp_vah · vp_val 과 같은 함수(stock_data::screen::context::value_area): \
최근 120봉(최소 60)의 거래량을 칸 폭 max(ATR14 × 0.5, 종가 × 0.5 %) 히스토그램에 저가–고가 균등 분배, POC = 가장 무거운 칸의 가운데(같으면 범위 \
가운데에 가까운 칸), 가치 영역 = POC 에서 위 두 칸 합 · 아래 두 칸 합 중 큰 쪽을 두 칸씩 더해(같으면 위) 거래량 70 % 에 이를 때까지, VAH = 맨 위 칸 \
윗변 · VAL = 맨 아래 칸 아랫변. 그리는 24칸 분포와는 다른 칸이다";

/// Nanoseconds a second.
const NS: i64 = 1_000_000_000;

/// The source of every anchored VWAP point (module doc).
const HL2_SPREAD: &str = "HL2_SPREAD";

// ── session VWAP (intraday) ─────────────────────────────────────────────────

/// `overlays.vwap` of a daily-grain answer: no session VWAP (one bar is one session).
pub(super) fn session_blank(tf: Tf) -> Value {
    let mut value = json!({
        "rule_version": VWAP_RULE,
        "source": "HLC3",
        "resolution": tf.code(),
        "session": null,
        "sessions": [],
        "blank_reason": null,
    });
    blank::reason_nulls(&mut value, |_| {
        blank::not_applicable(
            "세션 VWAP 은 분봉(1분 · 5분) 차트에서 — 일 · 주 · 월봉은 봉 하나가 세션 하나 이상",
        )
    });
    value
}

/// One trade date's run of `REGULAR` bars in `series`: `start..end`.
fn regular_runs(series: &[Minute]) -> Vec<(usize, usize)> {
    let mut runs = Vec::new();
    let mut i = 0;
    while i < series.len() {
        if series[i].session != Some("REGULAR") {
            i += 1;
            continue;
        }
        let day = &series[i].trade_date;
        let mut end = i + 1;
        while end < series.len()
            && series[end].session == Some("REGULAR")
            && series[end].trade_date == *day
        {
            end += 1;
        }
        runs.push((i, end));
        i = end;
    }
    runs
}

/// `overlays.vwap` of an intraday answer (module doc): `series` every bar read, oldest first, the
/// served ones `series[from..]`; a bar before `basis_from` (the view's last cut) enters nothing.
/// Every array is aligned with the served bars.
pub(super) fn session_overlay(series: &[Minute], from: usize, basis_from: usize, tf: Tf) -> Value {
    let served = series.len().saturating_sub(from);
    let mut lines: [Vec<Value>; 5] = std::array::from_fn(|_| vec![Value::Null; served]);
    let mut sessions = Vec::new();
    let mut failures = Vec::new();
    for (start, end) in regular_runs(series) {
        if end <= from {
            continue;
        }
        if start < basis_from {
            sessions.push(json!({
                "trade_date": series[start].trade_date,
                "first_bar_ts": series[start].row.ts_ns.div_euclid(NS),
                "bars": 0,
                "status": "BEFORE_PRICE_BASIS_CUT",
            }));
            continue;
        }
        let session_start = series[start].row.ts_ns;
        let mut bars: Vec<Bar> = Vec::with_capacity(end - start);
        let mut failed = None;
        for (k, minute) in series.iter().enumerate().take(end).skip(start) {
            if !minute.complete {
                continue;
            }
            match view_bar(&minute.row) {
                Ok(bar) => bars.push(bar),
                Err(why) => {
                    failed = Some(why);
                    break;
                }
            }
            if k < from {
                continue;
            }
            match session_vwap(&bars, session_start) {
                Ok(Some(v)) => {
                    let scale = minute.row.scale;
                    for (line, value) in lines
                        .iter_mut()
                        .zip([v.vwap, v.upper_1, v.lower_1, v.upper_2, v.lower_2])
                    {
                        line[k - from] = stat(value, scale);
                    }
                }
                Ok(None) => {}
                Err(error) => {
                    failed = Some(error.to_string());
                    break;
                }
            }
        }
        let mut session = json!({
            "trade_date": series[start].trade_date,
            "first_bar_ts": series[start].row.ts_ns.div_euclid(NS),
            "bars": bars.len(),
            "status": if failed.is_some() { "ERROR" } else { "READ" },
        });
        if let Some(why) = failed {
            failures.push(format!("{}: {why}", series[start].trade_date));
            session["error"] = json!(why);
        }
        sessions.push(session);
    }
    let any = sessions.iter().any(|s| s["status"] == "READ");
    let [values, upper_1, lower_1, upper_2, lower_2] = lines;
    let mut value = json!({
        "rule_version": VWAP_RULE,
        "source": "HLC3",
        "resolution": tf.code(),
        "session": any.then(|| json!({
            "values": values,
            "upper_1": upper_1,
            "lower_1": lower_1,
            "upper_2": upper_2,
            "lower_2": lower_2,
        })),
        "sessions": sessions,
        "blank_reason": null,
    });
    let before_cut = !sessions.is_empty();
    blank::reason_nulls(&mut value, |_| {
        if !failures.is_empty() {
            blank::error(
                "세션 VWAP 을 계산하지 못함",
                "stock_data::intraday_levels::session_vwap",
                &failures.join("; "),
                None,
            )
        } else if before_cut {
            blank::not_applicable(
                "이 쪽의 정규장 세션이 모두 가격 기준 단절 앞 — 겹침은 단절 뒤 봉부터(price_basis.overlay_from)",
            )
        } else {
            blank::not_applicable(
                "이 쪽에 정규장(REGULAR) 분봉 없음 — 장외 세션 봉뿐이거나 봉 없음",
            )
        }
    });
    value
}

// ── anchored VWAPs ──────────────────────────────────────────────────────────

/// What [`anchored_overlay`] reads: the completed bars `whole` (oldest first, one price scale —
/// the warm-up and the served ones), the single-set window's first bar `set_from`, the first
/// served bar `from`, the served bars' labels, the answer's timeframe and the clicked bar's start
/// (`avwap_anchor`, Unix seconds).
pub(super) struct Anchoring<'a> {
    pub(super) whole: &'a [Row],
    pub(super) set_from: usize,
    pub(super) from: usize,
    pub(super) labels: &'a [String],
    pub(super) tf: Tf,
    pub(super) picked_s: Option<i64>,
}

/// Where an anchor is: its bar in `whole` and the runner's label, or why there is none.
type Found = Result<(usize, Option<&'static str>), Value>;

/// The clicked bar in `whole` (module doc, `PICKED`).
fn picked(whole: &[Row], picked_s: Option<i64>) -> Found {
    let Some(at) = picked_s else {
        return Err(blank::not_applicable(
            "고른 봉 없음 — 차트에서 봉을 눌러 앵커를 고름(avwap_anchor=)",
        ));
    };
    if let Some(idx) = whole.iter().position(|r| r.ts_ns.div_euclid(NS) == at) {
        return Ok((idx, None));
    }
    let (first, last) = match (whole.first(), whole.last()) {
        (Some(first), Some(last)) => (first.ts_ns.div_euclid(NS), last.ts_ns.div_euclid(NS)),
        _ => return Err(blank::not_applicable("완료 봉 없음 — 앵커를 둘 봉이 없음")),
    };
    Err(if at < first {
        blank::not_applicable(format!(
            "고른 봉(시작 {at})이 읽은 완료 봉보다 앞 — 가격 기준 단절 앞이거나 레이크 첫 봉 앞(첫 봉 시작 {first})"
        ))
    } else if at > last {
        blank::not_ready(
            format!(
                "고른 봉(시작 {at})이 마지막 완료 봉(시작 {last}) 뒤 — 진행 중 봉은 완료되면 앵커가 됨"
            ),
            None,
            None,
            "",
        )
    } else {
        blank::unjudgeable(
            format!("시작 시각 {at} 에 시작한 완료 봉 없음 — 봉 시작(row_ts)을 보내야 함"),
            "avwap_anchor",
            "봉 시작과 맞지 않음",
        )
    })
}

/// The runner's daily anchors over the window (module doc): `gap_day` and `swing_low_d1`.
fn runner_anchors(window: &[Bar], offset: usize) -> (Found, Found) {
    let (anchors, _missing) = match vwap_anchors(window, &[]) {
        Ok(found) => found,
        Err(error) => {
            let why = blank::error(
                "러너 앵커를 찾지 못함",
                "stock_data::structure::intraday_bands::vwap_anchors",
                &error.to_string(),
                None,
            );
            return (Err(why.clone()), Err(why));
        }
    };
    let find = |label: &'static str, none: &str| -> Found {
        match anchors.iter().find(|a| a.label == label) {
            Some(anchor) => Ok((offset + anchor.idx, Some(label))),
            None => Err(blank::not_applicable(none)),
        }
    };
    (
        find(
            "gap_day",
            "이 창(완료 일봉)에 아직 메워지지 않은 갭 날 없음 — 갭 앵커 없음",
        ),
        find(
            "swing_low_d1",
            "이 창(완료 일봉)에 확정 스윙 저점 없음 — 스윙 저점 앵커 없음",
        ),
    )
}

/// One anchor's item (module doc): its series aligned with the served bars, or why none.
fn item(a: &Anchoring<'_>, bars: &[Bar], kind: &str, found: Found, basis: &str) -> Value {
    let served = a.whole.len().saturating_sub(a.from);
    let (idx, runner) = match found {
        Ok(at) => at,
        Err(why) => {
            let mut cell = json!({
                "anchor_kind": kind,
                "anchor_at": null,
                "anchor_ts": null,
                "runner_label": null,
                "basis": basis,
                "source": HL2_SPREAD,
                "series": null,
                "last": null,
                "bars": null,
            });
            blank::reason_nulls(&mut cell, |_| why.clone());
            return cell;
        }
    };
    let scale = a.whole.first().map_or(0, |r| r.scale);
    let mut series = vec![Value::Null; served];
    let mut sums = VwapSums::default();
    let mut last = Value::Null;
    let mut failed = None;
    for (k, bar) in bars.iter().enumerate().skip(idx) {
        if let Err(error) = sums.add_bar(bar) {
            failed = Some(error.to_string());
            break;
        }
        let point = match sums.price(scale) {
            Ok(Some(price)) => json!(to_f64(price)),
            Ok(None) => Value::Null,
            Err(error) => {
                failed = Some(error.to_string());
                break;
            }
        };
        if k >= a.from {
            series[k - a.from] = point.clone();
        }
        last = point;
    }
    let mut cell = json!({
        "anchor_kind": kind,
        "anchor_at": label_at(a.labels, a.from, idx),
        "anchor_ts": a.whole[idx].ts_ns.div_euclid(NS),
        "runner_label": runner,
        "basis": basis,
        "source": HL2_SPREAD,
        "series": failed.is_none().then_some(series),
        "last": if failed.is_none() { last } else { Value::Null },
        "bars": bars.len() - idx,
    });
    let (labels, from) = (a.labels, a.from);
    blank::reason_nulls(&mut cell, |key: &str| match (key, &failed) {
        ("series" | "last", Some(why)) => blank::error(
            "앵커드 VWAP 을 더하지 못함",
            "stock_data::structure::intraday_bands::VwapSums",
            why,
            None,
        ),
        ("last", None) => blank::not_applicable("앵커부터 거래량 0 — 평균 가격 없음"),
        ("anchor_at", _) => label_reason(labels, from, idx),
        ("runner_label", _) => blank::not_applicable("러너 앵커 아님 — 차트가 고른 앵커"),
        _ => blank::unjudgeable(
            format!("앵커드 VWAP 의 {key} 없음"),
            "chart overlays.avwap",
            "값 없음",
        ),
    });
    cell
}

/// `overlays.avwap[]` (module doc): one item per anchor kind, each series aligned with the served
/// bars `whole[from..]` (the caller aligns them with the forming ones).
pub(super) fn anchored_overlay(a: &Anchoring<'_>) -> Value {
    let kinds = ["GAP_DAY", "SWING_LOW", "HIGH_52W", "PICKED", "EARNINGS"];
    let blank_all = |why: Value, basis: &str| -> Value {
        json!(
            kinds
                .iter()
                .map(|kind| item(a, &[], kind, Err(why.clone()), basis))
                .collect::<Vec<_>>()
        )
    };
    if matches!(a.tf, Tf::W1 | Tf::MN1) {
        return blank_all(
            blank::not_applicable("주봉 · 월봉 — 앵커드 VWAP 은 일봉 · 분봉 차트에서"),
            "D1_PROXY",
        );
    }
    let daily = a.tf == Tf::D1;
    let basis = if daily { "D1_PROXY" } else { "SESSION_BARS" };
    let scale = a.whole.first().map_or(0, |r| r.scale);
    let bars = match super::kernel_bars(a.whole, scale) {
        Ok(bars) => bars,
        Err(why) => {
            return blank_all(
                blank::error(
                    "봉을 커널 입력으로 옮길 수 없음",
                    "chart overlays.avwap",
                    &why,
                    None,
                ),
                basis,
            );
        }
    };
    let intraday_only = || -> Found {
        Err(blank::not_applicable(
            "일봉 앵커 — 분봉 차트에서는 고른 봉만(이 앵커는 일봉 차트에서 보임)",
        ))
    };
    let set_from = a.set_from.min(bars.len());
    let (gap, swing) = if daily {
        runner_anchors(&bars[set_from..], set_from)
    } else {
        (intraday_only(), intraday_only())
    };
    let window = &a.whole[set_from..];
    let high: Found = if !daily {
        intraday_only()
    } else if window.len() < RANGE_WINDOW {
        Err(blank::not_ready(
            format!(
                "완료 일봉 {}세션 — 252세션 최고가 날은 {RANGE_WINDOW}세션 필요",
                window.len()
            ),
            u64::try_from(window.len()).ok(),
            u64::try_from(RANGE_WINDOW).ok(),
            "세션",
        ))
    } else {
        Ok((set_from + high_52w_index(window), None))
    };
    let earnings: Found = Err(blank::unjudgeable(
        "차트 조회 모델에 실적 발표 · 주요 공시 시각 원천이 없음 — 러너의 공시 앵커(DART 폴링 · SEC 8-K)는 러너 안에서만 읽힘",
        "실적 · 공시 시각",
        "원천 없음",
    ));
    let found = [gap, swing, high, picked(a.whole, a.picked_s), earnings];
    json!(
        kinds
            .iter()
            .zip(found)
            .map(|(kind, found)| item(a, &bars, kind, found, basis))
            .collect::<Vec<_>>()
    )
}

// ── value area (daily) ──────────────────────────────────────────────────────

/// `volume_profile.value_area` (module doc) over the window `series` (one price scale `scale`),
/// or `Err(why)`.
pub(super) fn value_area_cell(series: &[Row], scale: u8, tf: Tf) -> Result<Value, Value> {
    if tf != Tf::D1 {
        return Err(blank::not_applicable(
            "가치 영역은 일봉에서 — 분석 정본과 같은 규칙(완료 일봉 120봉 히스토그램)",
        ));
    }
    let bars = super::kernel_bars(series, scale).map_err(|why| {
        blank::error(
            "봉을 커널 입력으로 옮길 수 없음",
            "chart overlays.volume_profile.value_area",
            &why,
            None,
        )
    })?;
    let ohlcv = ohlcv_of(&bars);
    let Some(price) = ohlcv.last().map(|b| b.close) else {
        return Err(blank::not_applicable("완료 일봉 없음"));
    };
    let Some(atr) = legacy_atr(&ohlcv, 14) else {
        return Err(blank::not_ready(
            format!("완료 일봉 {}개 — ATR14 에 15봉 필요", ohlcv.len()),
            u64::try_from(ohlcv.len()).ok(),
            Some(15),
            "봉",
        ));
    };
    let area = value_area(&ohlcv, price, atr).ok_or_else(|| {
        blank::unjudgeable(
            "가치 영역을 정하지 못함 — 최근 120봉(최소 60) 가격 범위 · 거래량 합 · ATR 중 하나가 0 이거나 유한하지 않음",
            "완료 일봉",
            "범위 0 · 거래량 0 · ATR 0",
        )
    })?;
    Ok(json!({
        "poc": stat(area.poc, scale),
        "vah": stat(area.vah, scale),
        "val": stat(area.val, scale),
        "share_pct": 70,
        "function": "stock_data::screen::context::value_area",
    }))
}

#[cfg(test)]
mod tests {
    use super::super::{NO_SOURCE, NO_TURNOVER, RowBasis, Source};
    use super::*;

    const DAY_NS: i64 = 86_400 * NS;

    /// A completed bar `i` (scale 0): close `close`, a range of ±`half`, volume `volume`.
    fn bar(i: i64, close: i64, half: i64, volume: i64, step_ns: i64) -> Row {
        Row {
            ts_ns: (i + 1) * step_ns,
            open: close,
            high: close + half,
            low: close - half,
            close,
            volume,
            turnover_raw: NO_TURNOVER,
            available_ns: (i + 2) * step_ns,
            revision: 1,
            scale: 0,
            quality: 0,
            source: NO_SOURCE,
        }
    }

    fn labels(rows: &[Row], from: usize) -> Vec<String> {
        (from..rows.len()).map(|i| format!("bar-{i}")).collect()
    }

    fn kinds(value: &Value) -> Vec<&str> {
        value
            .as_array()
            .unwrap()
            .iter()
            .map(|item| item["anchor_kind"].as_str().unwrap())
            .collect()
    }

    fn of<'v>(value: &'v Value, kind: &str) -> &'v Value {
        value
            .as_array()
            .unwrap()
            .iter()
            .find(|item| item["anchor_kind"] == kind)
            .unwrap()
    }

    /// A picked anchor's series is the runner's own sums (`VwapSums::add_bar` from the anchor's
    /// bar, one half-even rounding) at each served bar, null before the anchor; every kind is an
    /// item, the ones with no anchor carrying their reason, never a zero.
    #[test]
    fn a_picked_anchor_sums_the_runners_way_from_its_bar() {
        let rows: Vec<Row> = (0..30)
            .map(|i| bar(i, 1_000 + i * 10, 20, 100 + i, DAY_NS))
            .collect();
        let from = 10;
        let served = labels(&rows, from);
        let anchor = rows[15].ts_ns.div_euclid(NS);
        let value = anchored_overlay(&Anchoring {
            whole: &rows,
            set_from: 0,
            from,
            labels: &served,
            tf: Tf::D1,
            picked_s: Some(anchor),
        });
        assert_eq!(
            kinds(&value),
            ["GAP_DAY", "SWING_LOW", "HIGH_52W", "PICKED", "EARNINGS"]
        );
        let picked = of(&value, "PICKED");
        assert_eq!(picked["anchor_at"], "bar-15");
        assert_eq!(picked["anchor_ts"], anchor);
        assert_eq!(picked["basis"], "D1_PROXY");
        assert_eq!(picked["source"], "HL2_SPREAD");
        let series = picked["series"].as_array().unwrap();
        assert_eq!(series.len(), served.len());
        assert!(series[..5].iter().all(Value::is_null));
        let bars = super::super::kernel_bars(&rows, 0).unwrap();
        let mut sums = VwapSums::default();
        for (k, b) in bars.iter().enumerate().skip(15) {
            sums.add_bar(b).unwrap();
            let want = to_f64(sums.price(0).unwrap().unwrap());
            assert_eq!(series[k - from].as_f64(), Some(want), "bar {k}");
        }
        assert_eq!(picked["last"], series.last().unwrap().clone());
        // Fewer than 252 sessions: the 52-week-high day is not ready, with its progress.
        assert_eq!(
            of(&value, "HIGH_52W")["series_blank_reason"]["code"],
            "NOT_READY"
        );
        assert_eq!(
            of(&value, "EARNINGS")["series_blank_reason"]["code"],
            "UNJUDGEABLE"
        );
        assert_eq!(blank::reasonless_nulls(&value), Vec::<String>::new());
    }

    /// The runner's gap anchor is `vwap_anchors`' own `gap_day` (an unfilled gap up), offset into
    /// the single-set window; a clicked bar that is not a served bar's start says why.
    #[test]
    fn the_gap_anchor_is_the_runners_and_a_stray_pick_is_reasoned() {
        let mut rows: Vec<Row> = (0..40)
            .map(|i| bar(i, 1_000 + (i % 3), 5, 100, DAY_NS))
            .collect();
        // Day 30 opens above day 29's high and no bar since comes back under it.
        for (i, r) in rows.iter_mut().enumerate().skip(30) {
            let close = 1_200 + i as i64;
            *r = Row {
                open: close,
                high: close + 5,
                low: close - 5,
                close,
                ..*r
            };
        }
        let served = labels(&rows, 20);
        let a = Anchoring {
            whole: &rows,
            set_from: 5,
            from: 20,
            labels: &served,
            tf: Tf::D1,
            picked_s: Some(rows[25].ts_ns.div_euclid(NS) + 1),
        };
        let value = anchored_overlay(&a);
        let gap = of(&value, "GAP_DAY");
        assert_eq!(gap["anchor_at"], "bar-30");
        assert_eq!(gap["runner_label"], "gap_day");
        assert_eq!(
            of(&value, "PICKED")["series_blank_reason"]["code"],
            "UNJUDGEABLE"
        );
        assert_eq!(blank::reasonless_nulls(&value), Vec::<String>::new());
    }

    /// Weekly and monthly answers draw no anchored VWAP; an intraday one draws the picked bar
    /// only, its daily anchors reasoned.
    #[test]
    fn rolled_and_intraday_answers_say_which_anchors_they_draw() {
        let rows: Vec<Row> = (0..5).map(|i| bar(i, 1_000, 5, 10, 60 * NS)).collect();
        let served = labels(&rows, 0);
        let weekly = anchored_overlay(&Anchoring {
            whole: &rows,
            set_from: 0,
            from: 0,
            labels: &served,
            tf: Tf::W1,
            picked_s: None,
        });
        assert!(
            weekly
                .as_array()
                .unwrap()
                .iter()
                .all(|item| item["series"].is_null() && item["series_blank_reason"].is_object())
        );
        let minute = anchored_overlay(&Anchoring {
            whole: &rows,
            set_from: 0,
            from: 0,
            labels: &served,
            tf: Tf::M1,
            picked_s: Some(rows[2].ts_ns.div_euclid(NS)),
        });
        assert_eq!(of(&minute, "PICKED")["basis"], "SESSION_BARS");
        assert!(of(&minute, "PICKED")["series"].is_array());
        assert_eq!(
            of(&minute, "GAP_DAY")["series_blank_reason"]["code"],
            "NOT_APPLICABLE"
        );
    }

    fn minute(i: i64, session: &'static str, day: &str, complete: bool) -> Minute {
        Minute {
            row: bar(i, 1_000 + i, 3, 10 + i, 60 * NS),
            trade_date: day.into(),
            quality: "HEALTHY".into(),
            session: Some(session),
            source: Source::Live,
            basis: RowBasis::ExchangePrintsOnly,
            complete,
        }
    }

    /// Each served point of the session VWAP is the runner's `session_vwap` over that trade
    /// date's completed regular bars up to it (warm-up bars before the page included); extended
    /// and forming bars, and a new trade date, start nothing from the previous session.
    #[test]
    fn the_session_vwap_is_the_runners_function_over_each_sessions_prefix() {
        let mut series: Vec<Minute> = vec![minute(0, "PRE", "2026-10-01", true)];
        for i in 1..6 {
            series.push(minute(i, "REGULAR", "2026-10-01", true));
        }
        for i in 6..9 {
            series.push(minute(i, "REGULAR", "2026-10-02", true));
        }
        series.push(minute(9, "REGULAR", "2026-10-02", false));
        let from = 3;
        let value = session_overlay(&series, from, 0, Tf::M1);
        let values = value["session"]["values"].as_array().unwrap();
        assert_eq!(values.len(), series.len() - from);
        let bars: Vec<Bar> = series.iter().map(|m| view_bar(&m.row).unwrap()).collect();
        let want = |range: std::ops::Range<usize>| {
            let read = &bars[range];
            stat(
                session_vwap(read, read[0].ts_ns()).unwrap().unwrap().vwap,
                0,
            )
        };
        assert_eq!(values[0], want(1..4));
        assert_eq!(values[2], want(1..6));
        assert_eq!(values[3], want(6..7));
        assert_eq!(values[5], want(6..9));
        assert!(values[6].is_null(), "a forming bar enters nothing");
        assert_eq!(value["sessions"].as_array().unwrap().len(), 2);
        assert_eq!(blank::reasonless_nulls(&value), Vec::<String>::new());
        let daily = session_blank(Tf::D1);
        assert_eq!(daily["session_blank_reason"]["code"], "NOT_APPLICABLE");
    }

    /// The value area is the analysis producer's `value_area` over the same bars (daily only).
    #[test]
    fn the_value_area_is_the_producers_function() {
        let rows: Vec<Row> = (0..80)
            .map(|i| bar(i, 1_000 + (i % 7) * 10, 15, 100 + (i % 5) * 40, DAY_NS))
            .collect();
        let cell = value_area_cell(&rows, 0, Tf::D1).unwrap();
        let ohlcv = ohlcv_of(&super::super::kernel_bars(&rows, 0).unwrap());
        let close = ohlcv.last().unwrap().close;
        let area = value_area(&ohlcv, close, legacy_atr(&ohlcv, 14).unwrap()).unwrap();
        assert_eq!(cell["poc"], stat(area.poc, 0));
        assert_eq!(cell["vah"], stat(area.vah, 0));
        assert_eq!(cell["val"], stat(area.val, 0));
        assert_eq!(
            value_area_cell(&rows, 0, Tf::M5).unwrap_err()["code"],
            "NOT_APPLICABLE"
        );
    }
}
