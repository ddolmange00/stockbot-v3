//! The chart's CVD pane (`overlays.cvd` — owner decision 2026-10-18 "차트 CVD 창, 실측 · 근사 둘
//! 다, 안 뜨는 경우 없게"): each served bar's volume delta (buy − sell volume) and its cumulative
//! candle, computed here from the bars the chart serves — the desk only draws it. The math is
//! `stock_data::volume_delta` ([`VOLUME_DELTA_RULE`]); this module says which volume each bar is
//! signed from, and why.
//!
//! # Measured or approximate — per bar, never per list
//!
//! A bar is **measured** when the collector's socket carried the instrument through it: the
//! seconds of `trade_flow.v1` inside the bar (the feed's own aggressor side) add up to the bar's
//! volume within [`COVERAGE_MIN_PPM`]–[`COVERAGE_MAX_PPM`] (`[U]`). `trade_flow` writes no row for
//! a second without a print, so a missing second is not "no volume" — a bar the socket did not
//! carry whole (the instrument came on the socket mid-bar, lost its slot, the connection dropped)
//! is not measured. Being on a list (held, watched, a candidate) is not the test; the coverage is.
//! KRX prints carry their own aggressor code (`MEASURED`); a US print's side is the step of the
//! feed's cumulative buy/sell volumes (`MEASURED_CUMULATIVE` — the owner's "미장 누적 증가분 근사",
//! shown apart from KR's). Measured seconds are the regular session's only.
//!
//! Every other bar is **approximate** (`APPROX`): its lower-timeframe bars signed by polarity
//! (TradingView's Up/Down Volume rule — `stock_data::volume_delta::bar_polarity`): an intraday
//! answer's one-minute bars (an `M1` bar is its own lower bar, an `M5` bar its five minutes);
//! a daily bar the stored session delta of `session_deltas.v1` (the evening builder's: the lake's
//! minutes, else the creon five-minute archive), put on the daily view's basis by the session's
//! multiple (the minutes' rule, [`intraday_basis::session_multiples`]); a weekly / monthly bar its
//! sessions joined. A measured session of `session_deltas.v1` is used the same way when its
//! coverage is in the band.
//!
//! # The cumulative candle (`cvd[]`)
//!
//! `[open, high, low, close]` of the running sum of deltas: it starts at 0 on the first bar of a
//! period — the session (and its extended part apart) on an intraday chart, the month on a daily
//! chart, the year on a weekly or monthly one — and again after a bar that has no delta (a gap is
//! never bridged; `fresh[]` marks where the sum started). The periods are calendar periods, so
//! every page of one instant draws the same candles (the bars before a page are read as warm-up,
//! as the other overlays').
//!
//! # A bar without a value
//!
//! Never a silent blank: `spans[]` groups the served bars by what they are (basis, resolution)
//! and, for a bar with no value or an approximate bar that could not be measured, why
//! (`note` — a closed-code reason with its sentence). A bar before the view's last price-basis cut
//! has no value (the other overlays' rule, `price_basis.overlay_from`).

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};

use chrono::NaiveDate;
use serde_json::{Value, json};
use stock_data::adjust::Ratio;
use stock_data::volume_delta::{CvdCandle, Delta, VOLUME_DELTA_RULE, bar_polarity, cumulate};
use stock_domain::market::MarketId;
use stock_lake::session_deltas::{SessionDelta, generation, partitions_for, read_ticker};
use stock_stream::flow::{FlowRow, SIDE_BIVL_ASVL_DELTA, SIDE_CCLD_DVSN};

use super::{BACK_ADJUSTED, ChartBasis, DayBar, Minute, RAW_NO_ACTION, Tf, intraday_basis};
use crate::surface_http::analysis::flow_intraday::{FlowCache, FlowLake, flow_seconds};
use crate::surface_http::blank;

/// Rule version of this overlay (bump on any change of a rule).
pub(crate) const CVD_RULE: &str = "chart-cvd.2026-10-18.1";

/// `rules.cvd` of the chart answer.
pub(crate) const CVD_RULE_TEXT: &str = "CVD(누적 거래량 델타) — 봉마다 매수 거래량 − 매도 거래량과 그 누적 캔들(시가 = 봉 앞 누적, 종가 = 봉 뒤 누적, \
고저 = 봉 안 누적 경로의 끝). 실측 = 그 봉 구간의 소켓 체결 기록(trade_flow, 체결 주도 방향 — 국장은 체결의 매수·매도 구분, 미장은 피드의 누적 매수·매도 \
거래량 증가분)이 봉 거래량의 98–102 %를 덮을 때만(정규장만). 그 밖은 근사 = 하위 봉 극성(트레이딩뷰 Up/Down Volume 규칙: 종가 > 시가 = 매수, \
종가 < 시가 = 매도, 같으면 같은 세션 앞 봉 종가와 비교 — 이상 = 매수, 미만 = 매도, 세션 첫 봉이면 미분류): 1분봉 = 그 봉, 5분봉 = 그 다섯 1분봉, \
일봉 = 저녁 계산본(lake 1분봉, 없으면 크레온 5분봉 보관본)을 일봉 가격 기준 배수로 나눈 값, 주봉 · 월봉 = 그 세션들의 합. 누적은 기간마다 0에서 \
시작(분봉 = 세션, 일봉 = 달, 주봉 · 월봉 = 해)하고 값 없는 봉 뒤에도 0에서 다시 시작. 봉 품질(quality[]) = 원천 품질 그대로 — 분봉 = 그 봉의 품질, \
일봉 = 저녁 계산본의 품질(입력 분봉 중 가장 나쁜 것, 크레온 5분봉은 장전 · 장후 시간외 종가 체결이 첫 · 마지막 봉에 접혀 DEGRADED), 주봉 · 월봉 = 세션 중 가장 나쁜 것. \
관측 전용 — 매매 규칙에 쓰지 않음";

/// The measured coverage band (`[U]`): the seconds' volume over the bar's, parts per million.
pub(crate) const COVERAGE_MIN_PPM: i64 = 980_000;
/// Upper end of the band.
pub(crate) const COVERAGE_MAX_PPM: i64 = 1_020_000;

/// `basis[]` of a KRX-measured bar.
const MEASURED: &str = "MEASURED";
/// `basis[]` of a US-measured bar (the feed's cumulative steps).
const MEASURED_CUMULATIVE: &str = "MEASURED_CUMULATIVE";
/// `basis[]` of an approximate bar.
const APPROX: &str = "APPROX";
/// `basis[]` of a rolled bar whose sessions differ.
const MIXED: &str = "MIXED";

const NS: i64 = 1_000_000_000;

/// One bar's delta and what it is.
#[derive(Clone, Debug, Default)]
struct BarCvd {
    delta: Option<Delta>,
    basis: Option<&'static str>,
    resolution: Option<&'static str>,
    /// Measured seconds' volume over the bar's, ppm (when seconds were read for it).
    coverage_ppm: Option<i64>,
    /// Why the bar has no value, or why an approximate bar is not measured.
    note: Option<Note>,
    /// The source's quality of a bar with a value (the served bar's, the stored session's; a
    /// rolled bar the worst of its sessions').
    quality: Option<String>,
}

/// A closed-code reason and its sentence.
#[derive(Clone, Debug)]
struct Note {
    code: &'static str,
    reason: Value,
}

impl Note {
    fn new(code: &'static str, reason: Value) -> Note {
        Note { code, reason }
    }
}

fn measured_basis(side: &str) -> Option<&'static str> {
    if side == SIDE_CCLD_DVSN {
        Some(MEASURED)
    } else if side == SIDE_BIVL_ASVL_DELTA {
        Some(MEASURED_CUMULATIVE)
    } else {
        None
    }
}

fn coverage_ppm(measured: i64, bar: i64) -> Option<i64> {
    (bar > 0).then(|| {
        i64::try_from(i128::from(measured) * 1_000_000 / i128::from(bar)).unwrap_or(i64::MAX)
    })
}

fn in_band(ppm: i64) -> bool {
    (COVERAGE_MIN_PPM..=COVERAGE_MAX_PPM).contains(&ppm)
}

fn percent(ppm: i64) -> String {
    format!("{:.1} %", ppm as f64 / 10_000.0)
}

fn before_cut() -> Note {
    Note::new(
        "BEFORE_PRICE_BASIS_CUT",
        blank::not_applicable(
            "가격 기준 단절 앞 봉 — 겹침은 단절 뒤 봉부터(price_basis.overlay_from)",
        ),
    )
}

/// The answer's `overlays.cvd` from each bar's delta (`bars`, oldest first, warm-up included),
/// where its period starts (`restart`), the first served bar (`from`) and the period's name.
fn wire(bars: &[BarCvd], restart: &[bool], from: usize, period: &'static str) -> Value {
    let deltas: Vec<Option<Delta>> = bars.iter().map(|b| b.delta).collect();
    let candles: Vec<Option<CvdCandle>> = match cumulate(&deltas, restart) {
        Ok(candles) => candles,
        Err(error) => {
            return json!({
                "rule_version": CVD_RULE,
                "kernel_rule": VOLUME_DELTA_RULE,
                "period": period,
                "values": null,
                "values_blank_reason": blank::error(
                    "누적 거래량 델타를 계산하지 못함",
                    "stock_data::volume_delta::cumulate",
                    &error.to_string(),
                    None,
                ),
            });
        }
    };
    let served = &bars[from.min(bars.len())..];
    let candles = &candles[from.min(candles.len())..];
    let num = |pick: fn(&Delta) -> i64| -> Vec<Value> {
        served
            .iter()
            .map(|b| b.delta.as_ref().map_or(Value::Null, |d| json!(pick(d))))
            .collect()
    };
    let mut spans: Vec<Value> = Vec::new();
    let mut open: Option<(usize, &BarCvd)> = None;
    let key = |b: &BarCvd| (b.basis, b.resolution, b.note.as_ref().map(|n| n.code));
    for (i, bar) in served.iter().enumerate() {
        match open {
            Some((_, first)) if key(first) == key(bar) => {}
            Some((start, first)) => {
                spans.push(span(start, i - 1, first));
                open = Some((i, bar));
            }
            None => open = Some((i, bar)),
        }
    }
    if let Some((start, first)) = open {
        spans.push(span(start, served.len() - 1, first));
    }
    let count = |basis: &[&str]| {
        served
            .iter()
            .filter(|b| b.basis.is_some_and(|code| basis.contains(&code)))
            .count()
    };
    let measured = count(&[MEASURED, MEASURED_CUMULATIVE]);
    let approx = count(&[APPROX, MIXED]);
    let blank_bars = served.iter().filter(|b| b.delta.is_none()).count();
    json!({
        "rule_version": CVD_RULE,
        "kernel_rule": VOLUME_DELTA_RULE,
        "period": period,
        "basis": served.iter().map(|b| b.basis).collect::<Vec<_>>(),
        "resolution": served.iter().map(|b| b.resolution).collect::<Vec<_>>(),
        "buy": num(|d| d.buy),
        "sell": num(|d| d.sell),
        "other": num(|d| d.other),
        "delta": num(Delta::net),
        "cvd": candles
            .iter()
            .map(|c| c.map_or(Value::Null, |c| json!([c.open, c.high, c.low, c.close])))
            .collect::<Vec<_>>(),
        "fresh": candles
            .iter()
            .map(|c| c.is_some_and(|c| c.fresh))
            .collect::<Vec<_>>(),
        "coverage_ppm": served.iter().map(|b| b.coverage_ppm).collect::<Vec<_>>(),
        "quality": served.iter().map(|b| b.quality.as_deref()).collect::<Vec<_>>(),
        "spans": spans,
        "counts": {"measured": measured, "approx": approx, "blank": blank_bars},
    })
}

/// One run of served bars `from..=to` that are the same thing: `basis` and `resolution`; `cause`
/// = the closed code of its note; `blank_reason` = why the bars have no value, or
/// `measured_blank_reason` = why approximate bars are not measured.
fn span(from: usize, to: usize, bar: &BarCvd) -> Value {
    let mut value = json!({
        "from": from,
        "to": to,
        "basis": bar.basis,
        "resolution": bar.resolution,
    });
    if let Some(note) = &bar.note {
        value["cause"] = json!(note.code);
        let key = if bar.delta.is_none() {
            "blank_reason"
        } else {
            "measured_blank_reason"
        };
        value[key] = note.reason.clone();
    } else if bar.delta.is_none() {
        value["blank_reason"] = blank::not_applicable("이 봉의 델타 없음");
    }
    value
}

// ── intraday ────────────────────────────────────────────────────────────────

/// One one-minute bar's approximate sign, made before the five-minute grouping (on the minute's
/// price basis — the served bars' own volumes).
pub(super) struct Signed {
    ts_ns: i64,
    trade_date: String,
    session: Option<&'static str>,
    buy: i64,
    sell: i64,
    other: i64,
}

/// Signs every minute (oldest first) by its polarity against the previous minute of the same
/// trade date and session (module doc).
pub(super) fn sign_minutes<'a>(minutes: impl Iterator<Item = &'a Minute>) -> Vec<Signed> {
    let mut out: Vec<Signed> = Vec::new();
    let mut prev: Option<(&'a str, Option<&'static str>, u8, i64)> = None;
    for m in minutes {
        let prev_close = prev
            .filter(|(day, session, scale, _)| {
                *day == m.trade_date.as_str() && *session == m.session && *scale == m.row.scale
            })
            .map(|(_, _, _, close)| close);
        let (buy, sell, other) =
            bar_polarity(m.row.open, m.row.close, prev_close).sign(m.row.volume.max(0));
        out.push(Signed {
            ts_ns: m.row.ts_ns,
            trade_date: m.trade_date.clone(),
            session: m.session,
            buy,
            sell,
            other,
        });
        prev = Some((m.trade_date.as_str(), m.session, m.row.scale, m.row.close));
    }
    out
}

/// What [`intraday_overlay`] reads.
pub(super) struct Intraday<'a> {
    /// Every bar read (warm-up and served), oldest first.
    pub(super) series: &'a [Minute],
    /// [`sign_minutes`] of the one-minute bars the series was made of.
    pub(super) signed: &'a [Signed],
    /// The first served bar.
    pub(super) from: usize,
    /// The first bar after the view's last cut.
    pub(super) basis_from: usize,
    /// `M1` or `M5`.
    pub(super) tf: Tf,
    /// The market.
    pub(super) market: MarketId,
    /// The venue symbol.
    pub(super) symbol: &'a str,
    /// The collector's lake and the panel's cache; `None` when the answer is read without the
    /// deployment (no measured bar, said so).
    pub(super) flow: Option<(&'a FlowLake, &'a FlowCache)>,
    /// The request's instant.
    pub(super) now_ns: i64,
}

/// `overlays.cvd` of an intraday answer (module doc).
pub(super) fn intraday_overlay(a: &Intraday<'_>) -> Value {
    let width = if a.tf == Tf::M5 { 300 * NS } else { 60 * NS };
    let resolution = if a.tf == Tf::M5 { "M5_FROM_M1" } else { "M1" };
    // A date's seconds of the symbol, read once (only for the regular session's bars).
    let mut seconds: HashMap<String, Result<Option<Vec<FlowRow>>, String>> = HashMap::new();
    let mut bars: Vec<BarCvd> = Vec::with_capacity(a.series.len());
    let mut restart: Vec<bool> = Vec::with_capacity(a.series.len());
    let mut j = 0usize;
    for (k, bar) in a.series.iter().enumerate() {
        restart.push(
            k == 0 || {
                let prev = &a.series[k - 1];
                prev.trade_date != bar.trade_date || prev.session != bar.session
            },
        );
        let start = bar.row.ts_ns;
        while j < a.signed.len() && a.signed[j].ts_ns < start {
            j += 1;
        }
        if k < a.basis_from {
            bars.push(BarCvd {
                note: Some(before_cut()),
                ..BarCvd::default()
            });
            continue;
        }
        let mut approx = Delta::default();
        let mut failed = None;
        for s in a.signed[j..]
            .iter()
            .take_while(|s| s.ts_ns < start + width)
            .filter(|s| s.trade_date == bar.trade_date && s.session == bar.session)
        {
            if let Err(error) = approx.push(s.buy, s.sell, s.other) {
                failed = Some(error.to_string());
                break;
            }
        }
        if let Some(why) = failed {
            bars.push(BarCvd {
                note: Some(Note::new(
                    "ERROR",
                    blank::error(
                        "이 봉의 델타를 계산하지 못함",
                        "stock_data::volume_delta",
                        &why,
                        None,
                    ),
                )),
                ..BarCvd::default()
            });
            continue;
        }
        if approx.units == 0 {
            bars.push(BarCvd {
                note: Some(Note::new(
                    "NO_LOWER_BAR",
                    blank::unjudgeable("이 봉을 이룬 1분봉이 없음", "bars_m1", "1분봉 없음"),
                )),
                ..BarCvd::default()
            });
            continue;
        }
        let mut cell = BarCvd {
            delta: Some(approx),
            basis: Some(APPROX),
            resolution: Some(resolution),
            coverage_ppm: None,
            note: None,
            quality: Some(bar.quality.clone()),
        };
        if bar.session != Some("REGULAR") {
            cell.note = Some(Note::new(
                "OUTSIDE_REGULAR",
                blank::not_applicable("정규장 밖 봉 — 실측(소켓 체결 기록)은 정규장만"),
            ));
        } else if bar.row.volume <= 0 {
            // No volume: nothing to sign or to measure; the approximate zero stands.
        } else if let Some((lake, cache)) = a.flow {
            let day = seconds.entry(bar.trade_date.clone()).or_insert_with(|| {
                flow_seconds(lake, cache, a.market, a.symbol, &bar.trade_date, a.now_ns)
            });
            measure(&mut cell, day, start, start + width, bar.row.volume);
        } else {
            cell.note = Some(Note::new(
                "NO_FLOW_SOURCE",
                blank::not_applicable("이 답은 수집기 lake 위치 없이 읽음 — 실측 봉 없음(근사만)"),
            ));
        }
        bars.push(cell);
    }
    wire(&bars, &restart, a.from, "SESSION")
}

/// Upgrades `cell` (an approximate regular-session bar `[start, end)` of `volume`) to measured
/// when the date's seconds cover it, else says why not.
fn measure(
    cell: &mut BarCvd,
    day: &Result<Option<Vec<FlowRow>>, String>,
    start: i64,
    end: i64,
    volume: i64,
) {
    let rows = match day {
        Ok(Some(rows)) => rows,
        Ok(None) => {
            cell.note = Some(Note::new(
                "NO_FLOW_PARTITION",
                blank::not_ready(
                    "그날 소켓 체결 기록(trade_flow) 구획 없음 — 수집기가 이 데이터셋을 쓰기 전이거나 이 종목 버킷에 체결 기록 없음",
                    None,
                    None,
                    "",
                ),
            ));
            return;
        }
        Err(why) => {
            cell.note = Some(Note::new(
                "FLOW_UNREADABLE",
                blank::error(
                    "소켓 체결 기록(trade_flow)을 읽지 못함",
                    "trade_flow",
                    why,
                    None,
                ),
            ));
            return;
        }
    };
    let lo = rows.partition_point(|r| r.ts_ns < start);
    let hi = rows.partition_point(|r| r.ts_ns < end);
    let inside = &rows[lo..hi];
    if inside.is_empty() {
        cell.note = Some(Note::new(
            "NOT_STREAMED",
            blank::not_applicable(
                "이 봉 구간에 소켓 체결 기록 없음 — 소켓이 이 종목을 싣지 않은 시간(구독 전 · 슬롯 없음 · 연결 끊김)",
            ),
        ));
        return;
    }
    let mut measured = Delta::default();
    for row in inside {
        if measured
            .push(row.buy_volume, row.sell_volume, row.other_volume)
            .is_err()
        {
            cell.note = Some(Note::new(
                "FLOW_UNREADABLE",
                blank::error(
                    "소켓 체결 기록의 거래량을 더할 수 없음",
                    "trade_flow",
                    "음수 또는 범위 밖 거래량",
                    None,
                ),
            ));
            return;
        }
    }
    let ppm = coverage_ppm(measured.total(), volume);
    cell.coverage_ppm = ppm;
    let sides: BTreeSet<&str> = inside.iter().map(|r| r.side_source.as_str()).collect();
    let basis = (sides.len() == 1)
        .then(|| sides.first().and_then(|side| measured_basis(side)))
        .flatten();
    match (ppm, basis) {
        (Some(ppm), Some(basis)) if in_band(ppm) => {
            cell.delta = Some(measured);
            cell.basis = Some(basis);
            cell.resolution = Some("S1");
            cell.note = None;
        }
        (Some(ppm), _) if !in_band(ppm) => {
            cell.note = Some(Note::new(
                "FLOW_PARTIAL",
                blank::not_applicable(format!(
                    "소켓 체결 기록이 봉 거래량의 {} 만 덮음(실측 기준 98–102 %) — 구간 일부만 실린 봉",
                    percent(ppm)
                )),
            ));
        }
        _ => {
            cell.note = Some(Note::new(
                "FLOW_SIDE_MIXED",
                blank::not_applicable(format!(
                    "이 봉의 체결 방향 원천이 하나가 아님({}) — 실측으로 쓰지 않음",
                    sides.into_iter().collect::<Vec<_>>().join(" · ")
                )),
            ));
        }
    }
}

// ── daily ───────────────────────────────────────────────────────────────────

/// (partition, ticker) → the generation read and the ticker's rows of it.
type DeltaRows = BTreeMap<(String, String), (u64, Arc<Vec<SessionDelta>>)>;

/// Decoded `session_deltas.v1` rows of one ticker, by (partition, ticker), each with the
/// generation read; at most [`DELTA_CACHE_ENTRIES`].
#[derive(Default)]
pub struct DeltaCache {
    held: Mutex<DeltaRows>,
}

impl DeltaCache {
    /// `{entries, rows, shallow_bytes}` kept (the desk's `OPEN_CENSUS`, DESK-1101-RUN P3-3).
    pub fn census(&self) -> serde_json::Value {
        let held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
        let rows: usize = held.values().map(|(_, rows)| rows.len()).sum();
        serde_json::json!({
            "entries": held.len(),
            "rows": rows,
            "shallow_bytes": rows * std::mem::size_of::<SessionDelta>(),
        })
    }
}

impl std::fmt::Debug for DeltaCache {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
        f.debug_struct("DeltaCache")
            .field("entries", &held.len())
            .finish()
    }
}

/// Entries [`DeltaCache`] keeps (a ticker's page reads a few year partitions).
const DELTA_CACHE_ENTRIES: usize = 96;

impl DeltaCache {
    fn rows(
        &self,
        lake: &Path,
        partition: &str,
        symbol: &str,
        generation: u64,
        now_ns: i64,
    ) -> Result<Arc<Vec<SessionDelta>>, String> {
        let key = (partition.to_string(), symbol.to_string());
        {
            let held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some((kept, rows)) = held.get(&key)
                && *kept == generation
            {
                return Ok(Arc::clone(rows));
            }
        }
        let rows = Arc::new(
            read_ticker(lake, partition, symbol, now_ns).map_err(|error| error.to_string())?,
        );
        let mut held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
        held.insert(key, (generation, Arc::clone(&rows)));
        while held.len() > DELTA_CACHE_ENTRIES {
            let Some(first) = held.keys().next().cloned() else {
                break;
            };
            held.remove(&first);
        }
        Ok(rows)
    }
}

/// Each daily session's delta on the view's basis ([`daily_sessions`]), aligned with the lane.
pub(super) struct DailySessions {
    sessions: Vec<BarCvd>,
}

/// `value` (raw shares) ÷ `multiple` (the daily view's price multiple), half-even, sign kept.
fn on_basis(value: i64, multiple: Ratio) -> Result<i64, String> {
    let magnitude =
        i64::try_from(value.unsigned_abs()).map_err(|_| format!("{value} — 범위 밖"))?;
    let scaled = multiple
        .recip()
        .apply(magnitude, 0, 0)
        .map_err(|error| error.to_string())?;
    Ok(if value < 0 { -scaled } else { scaled })
}

fn delta_on_basis(row: &SessionDelta, multiple: Ratio) -> Result<Delta, String> {
    if multiple.is_one() {
        return Ok(Delta {
            buy: row.buy,
            sell: row.sell,
            other: row.other,
            path_high: row.path_high,
            path_low: row.path_low,
            units: row.units,
        });
    }
    Ok(Delta {
        buy: on_basis(row.buy, multiple)?,
        sell: on_basis(row.sell, multiple)?,
        other: on_basis(row.other, multiple)?,
        path_high: on_basis(row.path_high, multiple)?,
        path_low: on_basis(row.path_low, multiple)?,
        units: row.units,
    })
}

/// The stored session deltas of `symbol`'s daily lane `days` (market-local `YYYY-MM-DD`, oldest
/// first) on the daily view `basis` (module doc): measured where its coverage is in the band,
/// else approximate, else the reason.
pub(super) fn daily_sessions(
    lake: &Path,
    cache: &DeltaCache,
    market: MarketId,
    symbol: &str,
    days: &[String],
    basis: &ChartBasis,
    now_ns: i64,
) -> DailySessions {
    let blank_all = |note: Note| DailySessions {
        sessions: days
            .iter()
            .map(|_| BarCvd {
                note: Some(note.clone()),
                ..BarCvd::default()
            })
            .collect(),
    };
    let parsed: Option<Vec<(NaiveDate, i32)>> = days
        .iter()
        .map(|day| {
            let date = NaiveDate::parse_from_str(day, "%Y-%m-%d").ok()?;
            let session = stock_analysis::time::parse_date(day).ok()?;
            Some((date, session))
        })
        .collect();
    let Some(parsed) = parsed else {
        return blank_all(Note::new(
            "ERROR",
            blank::unjudgeable("일봉 거래일을 날짜로 읽지 못함", "bars_d1", "거래일 형식"),
        ));
    };
    let (Some(&(first, _)), Some(&(last, _))) = (parsed.first(), parsed.last()) else {
        return DailySessions {
            sessions: Vec::new(),
        };
    };
    // The session multiples of the daily view (the minutes' rule — the stored deltas are raw
    // prints' volumes, as the minutes are).
    let wanted: BTreeSet<i32> = parsed.iter().map(|(_, s)| *s).collect();
    let multiples: HashMap<i32, Result<Ratio, String>> = match basis.code {
        BACK_ADJUSTED => intraday_basis::session_multiples(basis, &wanted)
            .into_iter()
            .collect(),
        RAW_NO_ACTION => wanted.iter().map(|s| (*s, Ok(Ratio::ONE))).collect(),
        _ => {
            return blank_all(Note::new(
                "PRICE_BASIS_UNREADABLE",
                basis.cause.clone().unwrap_or_else(|| {
                    blank::unjudgeable(
                        "일봉 가격 기준을 정할 수 없어 저장 델타를 일봉 기준에 맞출 수 없음",
                        "corporate_actions",
                        "가격 기준 없음",
                    )
                }),
            ));
        }
    };
    let mut approx: HashMap<NaiveDate, SessionDelta> = HashMap::new();
    let mut measured: HashMap<NaiveDate, SessionDelta> = HashMap::new();
    for partition in partitions_for(market, symbol, first, last) {
        let generation = generation(lake, &partition).map_err(|error| error.to_string());
        let generation = match generation {
            Ok(Some(generation)) => generation,
            Ok(None) => continue,
            Err(why) => {
                return blank_all(Note::new(
                    "DELTAS_UNREADABLE",
                    blank::error(
                        "세션 델타(session_deltas)를 읽지 못함",
                        "session_deltas",
                        &format!("{partition}: {why}"),
                        None,
                    ),
                ));
            }
        };
        match cache.rows(lake, &partition, symbol, generation, now_ns) {
            Ok(rows) => {
                for row in rows.iter() {
                    let target = if row.method == "MEASURED_FLOW" {
                        &mut measured
                    } else {
                        &mut approx
                    };
                    target.insert(row.session, row.clone());
                }
            }
            Err(why) => {
                return blank_all(Note::new(
                    "DELTAS_UNREADABLE",
                    blank::error(
                        "세션 델타(session_deltas)를 읽지 못함",
                        "session_deltas",
                        &format!("{partition}: {why}"),
                        None,
                    ),
                ));
            }
        }
    }
    let sessions = parsed
        .iter()
        .map(|(date, session)| {
            let multiple = match multiples.get(session) {
                Some(Ok(multiple)) => *multiple,
                Some(Err(why)) => {
                    return BarCvd {
                        note: Some(Note::new(
                            "SESSION_MULTIPLE_UNKNOWN",
                            blank::unjudgeable(
                                format!("이 세션의 일봉 가격 기준 배수를 정할 수 없음 — {why}"),
                                "corporate_actions",
                                "배수 없음",
                            ),
                        )),
                        ..BarCvd::default()
                    };
                }
                None => {
                    return BarCvd {
                        note: Some(Note::new(
                            "SESSION_MULTIPLE_UNKNOWN",
                            blank::unjudgeable(
                                "이 세션의 일봉 가격 기준 배수가 계산되지 않음",
                                "corporate_actions",
                                "배수 없음",
                            ),
                        )),
                        ..BarCvd::default()
                    };
                }
            };
            session_cell(measured.get(date), approx.get(date), multiple, market)
        })
        .collect();
    DailySessions { sessions }
}

fn session_cell(
    measured: Option<&SessionDelta>,
    approx: Option<&SessionDelta>,
    multiple: Ratio,
    market: MarketId,
) -> BarCvd {
    let mut not_measured: Option<Note> = None;
    let mut coverage = None;
    if let Some(row) = measured {
        let ppm = coverage_ppm(row.buy + row.sell + row.other, row.bars_volume);
        coverage = ppm;
        match (ppm, measured_basis(&row.side_source)) {
            (Some(ppm), Some(basis)) if in_band(ppm) => {
                return match delta_on_basis(row, multiple) {
                    Ok(delta) => BarCvd {
                        delta: Some(delta),
                        basis: Some(basis),
                        resolution: Some("S1"),
                        coverage_ppm: Some(ppm),
                        note: None,
                        quality: Some(row.quality.clone()),
                    },
                    Err(why) => BarCvd {
                        note: Some(Note::new(
                            "ERROR",
                            blank::error(
                                "세션 델타를 일봉 가격 기준에 맞추지 못함",
                                "session_deltas",
                                &why,
                                None,
                            ),
                        )),
                        ..BarCvd::default()
                    },
                };
            }
            (Some(ppm), _) => {
                not_measured = Some(Note::new(
                    "FLOW_PARTIAL",
                    blank::not_applicable(format!(
                        "그 세션의 소켓 체결 기록이 정규장 분봉 거래량의 {} 만 덮음(실측 기준 98–102 %)",
                        percent(ppm)
                    )),
                ));
            }
            (None, _) => {}
        }
    }
    let Some(row) = approx else {
        let first = if market == MarketId::Kr {
            "국장 2021-07-22"
        } else {
            "미장 2026-09-04"
        };
        return BarCvd {
            coverage_ppm: coverage,
            note: Some(Note::new(
                "NO_LOWER_TIMEFRAME",
                blank::not_ready(
                    format!(
                        "이 세션의 분봉 델타 없음 — 분봉 보관 시작({first}) 전이거나 그날 분봉 적재 · 저녁 델타 계산 전"
                    ),
                    None,
                    None,
                    "",
                ),
            )),
            ..BarCvd::default()
        };
    };
    let resolution = if row.resolution == "M5" { "M5" } else { "M1" };
    match delta_on_basis(row, multiple) {
        Ok(delta) => BarCvd {
            delta: Some(delta),
            basis: Some(APPROX),
            resolution: Some(resolution),
            coverage_ppm: coverage,
            note: not_measured,
            quality: Some(row.quality.clone()),
        },
        Err(why) => BarCvd {
            note: Some(Note::new(
                "ERROR",
                blank::error(
                    "세션 델타를 일봉 가격 기준에 맞추지 못함",
                    "session_deltas",
                    &why,
                    None,
                ),
            )),
            ..BarCvd::default()
        },
    }
}

/// `overlays.cvd` of a daily-grain answer: `lane` = the served grain's bars (warm-up and page,
/// oldest first), `d1_days` = the daily sessions [`daily_sessions`] was made for (the lane itself
/// on a `D1` answer; the rolled bars' sessions otherwise — the committed ones), `from` = the first
/// served bar, `basis_from` = the first bar after the view's last cut. A forming bar (or a period
/// that holds one) has no value (`FORMING`).
pub(super) fn daily_overlay(
    sessions: &DailySessions,
    d1_days: &[String],
    lane: &[DayBar],
    from: usize,
    basis_from: usize,
    tf: Tf,
) -> Value {
    let period: &'static str = if tf == Tf::D1 { "MONTH" } else { "YEAR" };
    let period_of = |day: &str| -> String {
        if tf == Tf::D1 {
            day.get(..7).unwrap_or(day).to_string()
        } else {
            day.get(..4).unwrap_or(day).to_string()
        }
    };
    let mut bars: Vec<BarCvd> = Vec::with_capacity(lane.len());
    let mut restart: Vec<bool> = Vec::with_capacity(lane.len());
    let mut s = 0usize;
    for (k, bar) in lane.iter().enumerate() {
        restart.push(k == 0 || period_of(&lane[k - 1].day) != period_of(&bar.day));
        // The sessions of this bar: from its first session through its last.
        while s < d1_days.len() && d1_days[s].as_str() < bar.day.as_str() {
            s += 1;
        }
        let mut e = s;
        while e < d1_days.len() && d1_days[e].as_str() <= bar.last_day.as_str() {
            e += 1;
        }
        let cells =
            &sessions.sessions[s.min(sessions.sessions.len())..e.min(sessions.sessions.len())];
        s = e;
        if k < basis_from {
            bars.push(BarCvd {
                note: Some(before_cut()),
                ..BarCvd::default()
            });
            continue;
        }
        // The forming daily bar (or the period that holds it) enters no overlay
        // (`chart` module doc, "The forming daily bar").
        if bar.forming {
            bars.push(BarCvd {
                note: Some(Note::new(
                    "FORMING",
                    blank::not_ready(
                        "진행 중 일봉(그날 일봉 커밋 전) — 커밋 뒤 계산",
                        None,
                        None,
                        "",
                    ),
                )),
                ..BarCvd::default()
            });
            continue;
        }
        bars.push(join(cells));
    }
    wire(&bars, &restart, from, period)
}

/// One bar of several sessions (a single session's cell as it is).
fn join(cells: &[BarCvd]) -> BarCvd {
    match cells {
        [] => BarCvd {
            note: Some(Note::new(
                "NO_SESSION",
                blank::unjudgeable("이 봉의 세션을 일봉에서 찾지 못함", "bars_d1", "세션 없음"),
            )),
            ..BarCvd::default()
        },
        [one] => one.clone(),
        many => {
            if let Some(gap) = many.iter().find(|c| c.delta.is_none()) {
                let missing = many.iter().filter(|c| c.delta.is_none()).count();
                let mut note = gap.note.clone();
                if let Some(note) = note.as_mut() {
                    note.reason = blank::not_ready(
                        format!(
                            "이 기간 세션 {}개 중 {missing}개의 델타 없음 — {}",
                            many.len(),
                            note.reason["text"].as_str().unwrap_or("")
                        ),
                        u64::try_from(many.len() - missing).ok(),
                        u64::try_from(many.len()).ok(),
                        "세션",
                    );
                }
                return BarCvd {
                    note,
                    ..BarCvd::default()
                };
            }
            let mut delta = Delta::default();
            for cell in many {
                if let Some(d) = &cell.delta
                    && delta.then(d).is_err()
                {
                    return BarCvd {
                        note: Some(Note::new(
                            "ERROR",
                            blank::error(
                                "기간 델타를 더할 수 없음",
                                "stock_data::volume_delta",
                                "범위 밖",
                                None,
                            ),
                        )),
                        ..BarCvd::default()
                    };
                }
            }
            let same = |pick: fn(&BarCvd) -> Option<&'static str>| {
                let first = pick(&many[0]);
                many.iter()
                    .all(|c| pick(c) == first)
                    .then_some(first)
                    .flatten()
            };
            let quality = many
                .iter()
                .filter_map(|c| c.quality.as_deref())
                .find(|q| *q != "HEALTHY")
                .unwrap_or("HEALTHY")
                .to_string();
            BarCvd {
                delta: Some(delta),
                basis: Some(same(|c| c.basis).unwrap_or(MIXED)),
                resolution: Some(same(|c| c.resolution).unwrap_or("MIXED")),
                coverage_ppm: None,
                note: None,
                quality: Some(quality),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn delta(buy: i64, sell: i64) -> Delta {
        let mut d = Delta::default();
        d.push(buy, sell, 0).unwrap();
        d
    }

    fn cell(buy: i64, sell: i64, basis: &'static str) -> BarCvd {
        BarCvd {
            delta: Some(delta(buy, sell)),
            basis: Some(basis),
            resolution: Some("M1"),
            quality: Some("HEALTHY".to_string()),
            ..BarCvd::default()
        }
    }

    #[test]
    fn the_wire_serves_from_the_page_and_groups_spans() {
        let bars = vec![
            cell(5, 0, APPROX),
            cell(0, 2, APPROX),
            cell(4, 1, MEASURED),
            BarCvd {
                note: Some(before_cut()),
                ..BarCvd::default()
            },
        ];
        let value = wire(&bars, &[true, false, false, false], 1, "SESSION");
        // The warm-up bar moves the sum but is not served.
        assert_eq!(value["cvd"][0], json!([5, 5, 3, 3]));
        assert_eq!(value["cvd"][1], json!([3, 6, 3, 6]));
        assert_eq!(value["cvd"][2], Value::Null);
        assert_eq!(value["delta"], json!([-2, 3, null]));
        assert_eq!(value["basis"], json!(["APPROX", "MEASURED", null]));
        let spans = value["spans"].as_array().unwrap();
        assert_eq!(spans.len(), 3);
        assert_eq!(spans[2]["cause"], "BEFORE_PRICE_BASIS_CUT");
        assert_eq!(blank::reasonless_nulls(&value), Vec::<String>::new());
        assert_eq!(
            value["counts"],
            json!({"measured": 1, "approx": 1, "blank": 1})
        );
    }

    #[test]
    fn coverage_outside_the_band_is_not_measured() {
        let rows: Result<Option<Vec<FlowRow>>, String> = Ok(Some(vec![FlowRow {
            instrument_id: "005930".into(),
            market: "KR".into(),
            ts_ns: 10 * NS,
            buy_volume: 50,
            sell_volume: 20,
            other_volume: 0,
            trades: 3,
            cttr: None,
            side_source: SIDE_CCLD_DVSN.into(),
            pit_available_at_ns: 11 * NS,
            ingested_at_ns: 11 * NS,
            source_id: "x".into(),
            revision: 0,
        }]));
        let mut whole = cell(1, 0, APPROX);
        measure(&mut whole, &rows, 0, 60 * NS, 70);
        assert_eq!(whole.basis, Some(MEASURED));
        assert_eq!(whole.delta.unwrap().net(), 30);
        let mut part = cell(1, 0, APPROX);
        measure(&mut part, &rows, 0, 60 * NS, 100);
        assert_eq!(part.basis, Some(APPROX));
        assert_eq!(part.coverage_ppm, Some(700_000));
        assert_eq!(part.note.unwrap().code, "FLOW_PARTIAL");
        let mut none = cell(1, 0, APPROX);
        measure(&mut none, &rows, 60 * NS, 120 * NS, 100);
        assert_eq!(none.note.unwrap().code, "NOT_STREAMED");
    }

    #[test]
    fn a_rolled_bar_joins_its_sessions_or_names_the_gap() {
        let degraded = BarCvd {
            quality: Some("DEGRADED".to_string()),
            ..cell(2, 4, MEASURED)
        };
        let joined = join(&[cell(5, 1, APPROX), degraded]);
        assert_eq!(joined.basis, Some(MIXED));
        assert_eq!(joined.quality.as_deref(), Some("DEGRADED"));
        assert_eq!(joined.delta.unwrap().net(), 2);
        let gap = join(&[
            cell(5, 1, APPROX),
            BarCvd {
                note: Some(Note::new(
                    "NO_LOWER_TIMEFRAME",
                    blank::not_applicable("없음"),
                )),
                ..BarCvd::default()
            },
        ]);
        assert!(gap.delta.is_none());
        assert_eq!(gap.note.unwrap().code, "NO_LOWER_TIMEFRAME");
    }

    #[test]
    fn a_volume_on_a_split_basis_divides_by_the_multiple() {
        let half = Ratio::new(1, 2).unwrap();
        assert_eq!(on_basis(-7, half).unwrap(), -14);
        assert_eq!(on_basis(7, Ratio::new(2, 1).unwrap()).unwrap(), 4);
    }
}
