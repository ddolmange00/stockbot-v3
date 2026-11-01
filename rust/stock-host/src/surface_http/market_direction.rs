//! `ui.market_direction.v1` — the briefing's market direction (정민님 2026-10-27: "시장방향 근거에
//! snp 나스닥 vix만 보여지네 … 그래서 시장방향이 뭔데 알수가없다"; 옵션 · 야간 "그 수치가 나타내는게
//! 뭔지 위험한지 호재인지 간단해석"): per market a verdict word (우호 · 중립 · 경계) that is never
//! served without the evidence that made it, each evidence item a level read against its own
//! history plus one line of meaning, and the K200 option chain's volatility read. A materialized
//! model beside `ui.macro_panel.v1`, built every tick from the same readers — the market-context
//! lake reader ([`LakeFeatures::direction_points`]) and the atlas tree's completed `D1` closes of the
//! market benchmark (`KOSPI`, `SPY`) — never a second reader of the same rows.
//!
//! Display only: an interpretation aid stated as a fixed rule, not a measured edge. Nothing in the
//! runner reads it; it is never an input to selection, entry or sizing.
//!
//! # The rule ([`DIRECTION_RULE`])
//!
//! Every evidence item leans 우호 (+1), 중립 (0) or 경계 (−1); an item whose input is short or
//! absent leans nowhere and says why. Verdict = the sum over the items that lean: +2 or more
//! 우호, −2 or less 경계, otherwise 중립; fewer than [`MIN_EVIDENCE`] items that lean = no verdict
//! (the reason names how many).
//!
//! "Percentile" is the share of the window's points at or below today's (the same definition as
//! `ui.market_context.v1`'s series percentile), over the last [`WINDOW`] points — about a year of
//! sessions — or every kept point when fewer are held ([`MIN_WINDOW`] at least; the meaning line
//! then names the count).
//!
//! | market | item | input | lean |
//! |---|---|---|---|
//! | KR | 변동성 · VKOSPI | VKOSPI close (KIS `FHPUP02120000` 0503, `kr_mkt_vkospi`), the live value (`kr_mkt_vkospi_last`) standing last once it is no earlier than the last close's 15:30 KST — the desk tile's rule (`lakeIndexOf`; `as_of` · `stale` then the live value's) — its percentile | ≤ 30 우호 · ≥ 70 경계 |
//! | KR | 풋/콜 거래량 · 5일 | K200 option put/call volume ratio (KRX, `kr_opt_k200_put_call`), five-session mean — its percentile among the five-session means | ≥ 70 경계 · ≤ 30 우호 |
//! | KR | 코스피 추세 | the KOSPI benchmark lane's completed closes | [`trend_of`]: 상승 우호 · 하락 경계 |
//! | KR | 오른 종목 비율 · 5일 | KRX close counts of KOSPI advancers and decliners (`kr_breadth_kospi_adv_close` / `_dec_close`), five-session share of advancers — its percentile | ≥ 70 우호 · ≤ 30 경계 |
//! | US | S&P 500 추세 | the SPY benchmark lane's completed closes | [`trend_of`] |
//! | US | 변동성 · VIX | VIX close (KIS `FHKST03030100` N/VIX, `us_idx_vix_ovrs_nmix_prpr`) — its percentile ([`vix_item`]); below [`MIN_WINDOW`] closes the conventional bands ([`vix_band`]: < 15 우호 · 15–20 중립 · ≥ 20 경계) | ≤ 30 우호 · ≥ 70 경계 |
//! | US | 달러 · 20일 | Fed H.10 broad dollar index (`us_macro_usd_broad`, weekly posting), change over 20 points — its percentile among the 20-point changes | ≥ 80 경계 (dollar strength weighs on risk assets) · ≤ 20 우호 |
//! | US | 미 10년물 · 20일 | 10-year Treasury yield (`us_rate_ust_10y`), change over 20 points | ≥ +0.25 %p 경계 · ≤ −0.25 %p 우호 |
//!
//! The thresholds are stated conventions, neither fitted nor measured (31 session, 2026-10-27,
//! for the owner's "간단해석"): the 30/70 cuts split a year's range into low · normal · high
//! thirds; the VIX bands are the round levels market commentary commonly quotes (15 · 20 · 30),
//! now only the fallback below [`MIN_WINDOW`] closes (`.1` read VIX by the bands alone while the
//! lake held 15 sessions; `.2`, 2026-10-27, reads its percentile like VKOSPI's after the
//! owner-approved KIS history load left 333 sessions from 2025-07-01 — all KIS serves of VIX); the
//! 80/20 dollar cut keeps the weekly-posted dollar to its larger moves; a 25-basis-point move in a
//! month is a large move for the 10-year yield. A changed threshold is a new rule version.
//!
//! The night moves (`night`, KR): [`night_block`] — each night row's change sized against daily
//! moves, a big rise 우호 and a big fall 경계.
//!
//! The option read (`options_read`, KR): VKOSPI's band from the KR item above and the option chain's
//! monthly put/call of open interest (`options_chain.v1` — the number the option zone shows) ranked
//! among the sessions the chain reader holds (the newest month's): with at least
//! [`MIN_OI_SESSIONS`] of them, ≥ 70 % at or below today = 경계 (hedging above its recent level),
//! ≤ 30 % = 우호; fewer = the value and its rank only.

use serde_json::{Map, Value, json};
use stock_data::calendar::{local_datetime, market_tz};
use stock_domain::market::MarketId;

use super::atlas::AtlasIndex;
use super::atlas::intraday;
use super::atlas::lake::{date_text, usable_closes};
use super::blank;
use super::briefing::{NIGHT_FUTURE_KEY, NightMove};
use super::market_context::{LakeFeatures, MacroPoint};
use super::models::ModelOutput;
use super::options_chain::K200Options;

/// `ui.market_direction.v1`.
pub const MARKET_DIRECTION: &str = "ui.market_direction.v1";
/// The rule every verdict and lean of this model follows (module notes, "The rule").
pub const DIRECTION_RULE: &str = "direction.2026-10-27.2";
/// Points a percentile is read over: about a year of sessions.
pub const WINDOW: usize = 252;
/// The fewest points a percentile is read over.
pub const MIN_WINDOW: usize = 120;
/// The fewest items that lean for a verdict.
pub const MIN_EVIDENCE: usize = 3;
/// Sessions of the moving mean of the put/call volume and of the advancers' share.
const MEAN_SESSIONS: usize = 5;
/// Points of the dollar's and the yield's change.
const CHANGE_POINTS: usize = 20;
/// Closes [`trend_of`] needs: the 60-session mean and the 20-session mean five sessions back.
pub const TREND_CLOSES: usize = 65;
/// The yield move (percentage points over [`CHANGE_POINTS`]) that leans.
const YIELD_MOVE: f64 = 0.25;

const KR: MarketId = MarketId::Kr;
const US: MarketId = MarketId::Us;

/// Which way an item leans.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lean {
    /// 우호 — supports a rising market.
    Favorable,
    /// 중립.
    Neutral,
    /// 경계 — calls for caution.
    Caution,
}

impl Lean {
    const fn code(self) -> &'static str {
        match self {
            Lean::Favorable => "FAVORABLE",
            Lean::Neutral => "NEUTRAL",
            Lean::Caution => "CAUTION",
        }
    }

    const fn word(self) -> &'static str {
        match self {
            Lean::Favorable => "우호",
            Lean::Neutral => "중립",
            Lean::Caution => "경계",
        }
    }

    const fn score(self) -> i32 {
        match self {
            Lean::Favorable => 1,
            Lean::Neutral => 0,
            Lean::Caution => -1,
        }
    }
}

/// A benchmark's trend over its completed closes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trend {
    /// The close above its 20-session mean, that mean above the 60-session one and rising over
    /// five sessions.
    Up,
    /// The mirror image.
    Down,
    /// Anything else.
    Sideways,
}

/// The share (0–100, one decimal) of `values` at or below `last` — `ui.market_context.v1`'s series
/// percentile; `None` for no values.
pub fn percentile(values: &[f64], last: f64) -> Option<f64> {
    if values.is_empty() {
        return None;
    }
    let at_or_below = values.iter().filter(|value| **value <= last).count();
    // usize → f64 is exact for a few hundred points.
    #[allow(clippy::cast_precision_loss)]
    let share = at_or_below as f64 / values.len() as f64;
    Some((share * 1000.0).round() / 10.0)
}

/// The mean of each run of `n` consecutive values, oldest first.
pub fn moving_means(values: &[f64], n: usize) -> Vec<f64> {
    if n == 0 || values.len() < n {
        return Vec::new();
    }
    // n is a handful of sessions.
    #[allow(clippy::cast_precision_loss)]
    let divisor = n as f64;
    values
        .windows(n)
        .map(|run| run.iter().sum::<f64>() / divisor)
        .collect()
}

fn mean(values: &[f64]) -> f64 {
    // A few dozen closes.
    #[allow(clippy::cast_precision_loss)]
    let divisor = values.len() as f64;
    values.iter().sum::<f64>() / divisor
}

/// The trend of `closes` (oldest first); `None` below [`TREND_CLOSES`] closes.
pub fn trend_of(closes: &[f64]) -> Option<Trend> {
    let n = closes.len();
    if n < TREND_CLOSES {
        return None;
    }
    let close = closes[n - 1];
    let ma20 = mean(&closes[n - 20..]);
    let ma60 = mean(&closes[n - 60..]);
    let ma20_before = mean(&closes[n - 25..n - 5]);
    Some(if close > ma20 && ma20 > ma60 && ma20 > ma20_before {
        Trend::Up
    } else if close < ma20 && ma20 < ma60 && ma20 < ma20_before {
        Trend::Down
    } else {
        Trend::Sideways
    })
}

/// The lean of a percentile `p` whose high end means `high`: ≥ 70 → `high`, ≤ 30 → its opposite.
pub fn lean_of(p: f64, high: Lean) -> Lean {
    let low = match high {
        Lean::Favorable => Lean::Caution,
        Lean::Caution => Lean::Favorable,
        Lean::Neutral => Lean::Neutral,
    };
    if p >= 70.0 {
        high
    } else if p <= 30.0 {
        low
    } else {
        Lean::Neutral
    }
}

/// VIX's conventional band: `(word, lean)`.
pub fn vix_band(vix: f64) -> (&'static str, Lean) {
    if vix < 15.0 {
        ("낮음", Lean::Favorable)
    } else if vix < 20.0 {
        ("보통", Lean::Neutral)
    } else if vix < 30.0 {
        ("높음", Lean::Caution)
    } else {
        ("매우 높음", Lean::Caution)
    }
}

/// The verdict over the leans: `(lean, score)`; `None` below [`MIN_EVIDENCE`] leans.
pub fn verdict(leans: &[Lean]) -> Option<(Lean, i32)> {
    if leans.len() < MIN_EVIDENCE {
        return None;
    }
    let score: i32 = leans.iter().map(|lean| lean.score()).sum();
    let lean = if score >= 2 {
        Lean::Favorable
    } else if score <= -2 {
        Lean::Caution
    } else {
        Lean::Neutral
    };
    Some((lean, score))
}

/// "1년 중" for a window of about a year, else "최근 n일 중".
fn window_words(n: usize) -> String {
    if n >= 240 {
        "1년 중".to_string()
    } else {
        format!("최근 {n}일 중")
    }
}

/// The last [`WINDOW`] of `values` when at least [`MIN_WINDOW`] are held.
fn window(values: &[f64]) -> Option<&[f64]> {
    (values.len() >= MIN_WINDOW).then(|| &values[values.len().saturating_sub(WINDOW)..])
}

fn local_date(market: MarketId, ns: i64) -> String {
    local_datetime(ns, market_tz(market))
        .date_naive()
        .to_string()
}

fn round2(value: f64) -> f64 {
    (value * 100.0).round() / 100.0
}

/// One evidence item before it is served.
struct Item {
    key: &'static str,
    label: &'static str,
    value: Option<f64>,
    unit: &'static str,
    percentile: Option<f64>,
    window_points: Option<usize>,
    lean: Option<Lean>,
    /// The short word a tile shows for the level (높음 · 보통 · 낮음, 상승 · 횡보 · 하락 …).
    band: Option<&'static str>,
    /// The phrase the verdict sentence takes when the item leans (`None` = neutral wording).
    phrase: Option<&'static str>,
    meaning: Option<String>,
    how: &'static str,
    source: &'static str,
    as_of: Option<String>,
    stale: Option<bool>,
    why: Option<Value>,
}

impl Item {
    fn new(
        key: &'static str,
        label: &'static str,
        unit: &'static str,
        how: &'static str,
        source: &'static str,
    ) -> Item {
        Item {
            key,
            label,
            value: None,
            unit,
            percentile: None,
            window_points: None,
            lean: None,
            band: None,
            phrase: None,
            meaning: None,
            how,
            source,
            as_of: None,
            stale: None,
            why: None,
        }
    }

    fn served(&self) -> Value {
        let mut out = json!({
            "key": self.key,
            "label": self.label,
            "value": self.value.map(round2),
            "unit": self.unit,
            "percentile": self.percentile,
            "window_points": self.window_points,
            "lean": self.lean.map(Lean::code),
            "lean_word": self.lean.map(Lean::word),
            "band": self.band,
            "meaning": self.meaning,
            "how": self.how,
            "source": self.source,
            "as_of": self.as_of,
            "stale": self.stale,
        });
        let why = self.why.clone();
        blank::reason_nulls(&mut out, |key| match (&why, key) {
            (Some(why), _) => why.clone(),
            (None, "percentile" | "window_points") => {
                blank::not_applicable("이 근거는 백분위가 아니라 고정 규칙으로 읽음")
            }
            (None, _) => blank::not_applicable("이 근거에 해당 칸 없음"),
        });
        out
    }
}

/// An item leaning on the percentile of `series`' last point.
fn percentile_item(
    mut item: Item,
    series: &[f64],
    high: Lean,
    phrases: (&'static str, &'static str),
    band: fn(Lean) -> (&'static str, &'static str),
) -> Item {
    let Some(&last) = series.last() else {
        item.why = Some(blank::not_ready(
            "값이 아직 없음",
            Some(0),
            u64::try_from(MIN_WINDOW).ok(),
            "점",
        ));
        return item;
    };
    item.value = Some(last);
    let Some(win) = window(series) else {
        item.why = Some(blank::not_ready(
            format!(
                "점 {}/{MIN_WINDOW} — 자기 이력과 비교하기에 모자람",
                series.len()
            ),
            u64::try_from(series.len()).ok(),
            u64::try_from(MIN_WINDOW).ok(),
            "점",
        ));
        return item;
    };
    let Some(p) = percentile(win, last) else {
        return item;
    };
    let lean = lean_of(p, high);
    item.percentile = Some(p);
    item.window_points = Some(win.len());
    item.lean = Some(lean);
    item.phrase = match lean {
        l if l == high => Some(phrases.0),
        Lean::Neutral => None,
        _ => Some(phrases.1),
    };
    let (short, long) = band(lean);
    item.band = Some(short);
    item.meaning = Some(format!("{} {p}% — {long}", window_words(win.len())));
    item
}

fn values(points: &[MacroPoint]) -> Vec<f64> {
    points.iter().map(|point| point.value).collect()
}

/// The as-of date and the age verdict of a lake feature's newest point.
fn feature_clock(
    item: &mut Item,
    lake: &LakeFeatures,
    market: MarketId,
    feature: &str,
    points: &[MacroPoint],
    now_ns: i64,
) {
    if let Some(last) = points.last() {
        item.as_of = Some(local_date(market, last.ts_ns));
        item.stale = Some(lake.daily_age(market, feature, last.ts_ns, now_ns).0);
    }
}

/// The completed closes of `market`'s benchmark lane knowable at `now_ns`, oldest first, with the
/// last date; `None` when the atlas holds no benchmark lane.
fn benchmark_closes(
    index: &AtlasIndex,
    market: &str,
    now_ns: i64,
) -> Option<(String, Vec<f64>, u32)> {
    let bench = intraday::benchmark_of(index, market)?;
    let rows = index.tree.series.get(market)?.get(&bench.instrument_id)?;
    let (closes, _) = usable_closes(rows, now_ns);
    let (&last, _) = closes.last_key_value()?;
    Some((
        bench.instrument_id.clone(),
        closes.into_values().collect(),
        last,
    ))
}

fn trend_item(
    index: &AtlasIndex,
    market: &str,
    key: &'static str,
    label: &'static str,
    source: &'static str,
    now_ns: i64,
) -> Item {
    let mut item = Item::new(
        key,
        label,
        "WORD",
        "종가가 20일 평균 위 · 20일 평균이 60일 평균 위 · 20일 평균이 5일 전보다 높음 = 상승 우호, 모두 반대 = 하락 경계, 그 밖 횡보 중립",
        source,
    );
    let Some((_, closes, last)) = benchmark_closes(index, market, now_ns) else {
        item.why = Some(blank::not_ready(
            "기준 지수(코스피 · SPY) 완료 일봉이 아직 없음",
            None,
            None,
            "",
        ));
        return item;
    };
    item.as_of = Some(date_text(last));
    item.stale = Some(false);
    item.value = closes.last().copied();
    match trend_of(&closes) {
        None => {
            item.why = Some(blank::not_ready(
                format!(
                    "일봉 {}/{TREND_CLOSES} — 60일 평균을 낼 수 없음",
                    closes.len()
                ),
                u64::try_from(closes.len()).ok(),
                u64::try_from(TREND_CLOSES).ok(),
                "봉",
            ));
        }
        Some(trend) => {
            let (word, lean, phrase) = match trend {
                Trend::Up => (
                    "상승",
                    Lean::Favorable,
                    Some(if market == "KR" {
                        "코스피 상승 추세"
                    } else {
                        "S&P 500 상승 추세"
                    }),
                ),
                Trend::Down => (
                    "하락",
                    Lean::Caution,
                    Some(if market == "KR" {
                        "코스피 하락 추세"
                    } else {
                        "S&P 500 하락 추세"
                    }),
                ),
                Trend::Sideways => ("횡보", Lean::Neutral, None),
            };
            item.lean = Some(lean);
            item.band = Some(word);
            item.phrase = phrase;
            item.meaning = Some(match trend {
                Trend::Up => "20일 · 60일 평균 위 — 상승 유지".to_string(),
                Trend::Down => "20일 · 60일 평균 아래 — 하락 이어짐".to_string(),
                Trend::Sideways => format!("{word} — 평균선 사이에서 방향 없음"),
            });
            item.why = Some(blank::not_applicable(
                "추세는 백분위가 아니라 평균선 규칙으로 읽음",
            ));
        }
    }
    item
}

/// 15:30 KST of the KST date of `ts_ns` — the close instant a KR daily row (labelled with its
/// session's open) stands for (`stock_data` `KR_SESSION_COMPLETE`, the desk's `closeMs`).
fn kr_close_ns(ts_ns: i64) -> Option<i64> {
    use chrono::TimeZone;
    let kst = chrono::FixedOffset::east_opt(9 * 3600)?;
    let day = chrono::DateTime::from_timestamp_nanos(ts_ns)
        .with_timezone(&kst)
        .date_naive();
    kst.from_local_datetime(&day.and_hms_opt(15, 30, 0)?)
        .single()?
        .timestamp_nanos_opt()
}

/// VKOSPI's series as the desk's tile reads it (`lakeIndexOf`, 2026-11-01 audit: the direction read
/// the D-1 close 51.42 of 10-29 while the tile showed 52.32 of 10-30 15:35): the daily closes, the
/// live value (`kr_mkt_vkospi_last`) taking the last point when it is no earlier than the last
/// close's 15:30 KST — in its place on the same KST date, after it on a later one. Returns the
/// points and whether the live value stands last.
fn vkospi_points(lake: &LakeFeatures) -> (Vec<MacroPoint>, bool) {
    let live = lake.latest_fact(KR, "kr_mkt_vkospi_last").and_then(|fact| {
        fact.value.map(|value| MacroPoint {
            ts_ns: fact.ts_ns,
            value,
            available_at_ns: fact.available_at_ns,
        })
    });
    with_live(lake.direction_points(KR, "kr_mkt_vkospi"), live)
}

/// [`vkospi_points`]' rule over the daily `points` and the `live` value.
fn with_live(mut points: Vec<MacroPoint>, live: Option<MacroPoint>) -> (Vec<MacroPoint>, bool) {
    let Some(live) = live else {
        return (points, false);
    };
    if let Some(last) = points.last().copied() {
        if kr_close_ns(last.ts_ns).is_none_or(|close| live.ts_ns < close) {
            return (points, false);
        }
        if local_date(KR, last.ts_ns) == local_date(KR, live.ts_ns) {
            points.pop();
        }
    }
    points.push(live);
    (points, true)
}

fn kr_items(lake: &LakeFeatures, index: &AtlasIndex, now_ns: i64) -> Vec<Item> {
    let mut items = Vec::new();

    let (vk, live) = vkospi_points(lake);
    let mut item = percentile_item(
        Item::new(
            "KR_VKOSPI",
            "변동성 · VKOSPI",
            "INDEX",
            "높을수록 큰 흔들림을 예상 · 30% 아래 우호, 70% 위 경계",
            if live {
                "한국거래소 VKOSPI 실시간 마지막 값(kr_mkt_vkospi_last — 마지막 종가 뒤 값) · 이력은 종가(KIS 업종 0503)"
            } else {
                "한국거래소 VKOSPI 종가(KIS 업종 0503)"
            },
        ),
        &values(&vk),
        Lean::Caution,
        ("변동성 높음", "변동성 낮음"),
        |lean| match lean {
            Lean::Caution => ("높음", "높은 수준"),
            Lean::Favorable => ("낮음", "낮은 수준"),
            Lean::Neutral => ("보통", "보통 수준"),
        },
    );
    let feature = if live {
        "kr_mkt_vkospi_last"
    } else {
        "kr_mkt_vkospi"
    };
    feature_clock(&mut item, lake, KR, feature, &vk, now_ns);
    items.push(item);

    let pc = lake.direction_points(KR, "kr_opt_k200_put_call");
    let means = moving_means(&values(&pc), MEAN_SESSIONS);
    let mut item = percentile_item(
        Item::new(
            "KR_PUT_CALL_5D",
            "풋/콜 거래량 · 5일",
            "RATIO",
            "풋 거래량 ÷ 콜 거래량의 5일 평균 · 높을수록 하락 대비 수요 · 70% 위 경계, 30% 아래 우호",
            "한국거래소 통계정보(K200 옵션 거래량)",
        ),
        &means,
        Lean::Caution,
        ("하락 대비(풋) 늘어남", "하락 대비 적음"),
        |lean| match lean {
            Lean::Caution => ("많음", "하락 대비가 평소보다 많음"),
            Lean::Favorable => ("적음", "하락 대비가 평소보다 적음"),
            Lean::Neutral => ("평소", "평소 수준"),
        },
    );
    feature_clock(&mut item, lake, KR, "kr_opt_k200_put_call", &pc, now_ns);
    items.push(item);

    items.push(trend_item(
        index,
        "KR",
        "KR_TREND",
        "코스피 추세",
        "코스피 완료 일봉",
        now_ns,
    ));

    let adv = lake.direction_points(KR, "kr_breadth_kospi_adv_close");
    let dec = lake.direction_points(KR, "kr_breadth_kospi_dec_close");
    let shares = advancer_shares(&adv, &dec);
    let mut item = percentile_item(
        Item::new(
            "KR_BREADTH_5D",
            "오른 종목 비율 · 5일",
            "PCT",
            "5일 동안 오른 종목 ÷ (오른 + 내린 종목) · 높을수록 많은 종목이 함께 오름 · 70% 위 우호, 30% 아래 경계",
            "한국거래소 코스피 등락 종목 수(종가)",
        ),
        &shares,
        Lean::Favorable,
        ("오르는 종목 많음", "오르는 종목 적음"),
        |lean| match lean {
            Lean::Favorable => ("많음", "많은 종목이 함께 오름"),
            Lean::Caution => ("적음", "오르는 종목이 적음"),
            Lean::Neutral => ("평소", "평소 수준"),
        },
    );
    feature_clock(
        &mut item,
        lake,
        KR,
        "kr_breadth_kospi_adv_close",
        &adv,
        now_ns,
    );
    items.push(item);
    items
}

/// VIX's item (direction.2026-10-27.2): its percentile, read like VKOSPI's, once [`MIN_WINDOW`]
/// closes are held — the owner-approved history load of 2026-10-27 left 333 sessions from
/// 2025-07-01, all KIS serves of VIX — else the conventional band ([`vix_band`]) with the count it
/// waits for.
fn vix_item(series: &[f64]) -> Item {
    let source = "VIX 종가(KIS 해외지수)";
    if series.len() >= MIN_WINDOW {
        return percentile_item(
            Item::new(
                "US_VIX",
                "변동성 · VIX",
                "INDEX",
                "높을수록 큰 흔들림을 예상 · 30% 아래 우호, 70% 위 경계",
                source,
            ),
            series,
            Lean::Caution,
            ("변동성 높음", "변동성 낮음"),
            |lean| match lean {
                Lean::Caution => ("높음", "높은 수준"),
                Lean::Favorable => ("낮음", "낮은 수준"),
                Lean::Neutral => ("보통", "보통 수준"),
            },
        );
    }
    let mut item = Item::new(
        "US_VIX",
        "변동성 · VIX",
        "INDEX",
        "이력이 120일보다 짧은 동안 관례 구간 — 15 아래 낮음 우호, 15–20 보통 중립, 20 위 높음 경계",
        source,
    );
    let Some(&last) = series.last() else {
        item.why = Some(blank::not_ready(
            "VIX 값이 아직 없음",
            Some(0),
            u64::try_from(MIN_WINDOW).ok(),
            "일",
        ));
        return item;
    };
    let (band, lean) = vix_band(last);
    item.value = Some(last);
    item.lean = Some(lean);
    item.band = Some(band);
    item.phrase = match lean {
        Lean::Favorable => Some("변동성 낮음"),
        Lean::Caution => Some("변동성 높음"),
        Lean::Neutral => None,
    };
    item.meaning = Some(format!(
        "관례 구간 {band} — 이력 {}일이라 자기 이력과는 아직 견주지 않음",
        series.len()
    ));
    item.why = Some(blank::not_ready(
        format!(
            "VIX 이력 {}/{MIN_WINDOW}일 — 모자라는 동안 관례 구간(15 · 20 · 30)으로 읽음",
            series.len()
        ),
        u64::try_from(series.len()).ok(),
        u64::try_from(MIN_WINDOW).ok(),
        "일",
    ));
    item
}

/// The five-session share (%) of advancers among advancers and decliners, over the sessions both
/// counts have, oldest first.
pub fn advancer_shares(adv: &[MacroPoint], dec: &[MacroPoint]) -> Vec<f64> {
    let decs: std::collections::BTreeMap<i64, f64> =
        dec.iter().map(|p| (p.ts_ns, p.value)).collect();
    let pairs: Vec<(f64, f64)> = adv
        .iter()
        .filter_map(|p| decs.get(&p.ts_ns).map(|d| (p.value, *d)))
        .collect();
    pairs
        .windows(MEAN_SESSIONS)
        .filter_map(|run| {
            let up: f64 = run.iter().map(|(a, _)| a).sum();
            let down: f64 = run.iter().map(|(_, d)| d).sum();
            (up + down > 0.0).then(|| (up / (up + down) * 1000.0).round() / 10.0)
        })
        .collect()
}

/// The change over [`CHANGE_POINTS`] of each point that has one, oldest first.
pub fn changes(values: &[f64]) -> Vec<f64> {
    values
        .windows(CHANGE_POINTS + 1)
        .map(|run| run[CHANGE_POINTS] - run[0])
        .collect()
}

fn us_items(lake: &LakeFeatures, index: &AtlasIndex, now_ns: i64) -> Vec<Item> {
    let mut items = vec![trend_item(
        index,
        "US",
        "US_TREND",
        "S&P 500 추세",
        "SPY 완료 일봉",
        now_ns,
    )];

    let vix = lake.direction_points(US, "us_idx_vix_ovrs_nmix_prpr");
    let mut item = vix_item(&values(&vix));
    feature_clock(
        &mut item,
        lake,
        US,
        "us_idx_vix_ovrs_nmix_prpr",
        &vix,
        now_ns,
    );
    items.push(item);

    let usd = lake.direction_points(US, "us_macro_usd_broad");
    let usd_changes = changes(&values(&usd));
    let mut item = percentile_item(
        Item::new(
            "US_DOLLAR_20D",
            "달러 · 20일",
            "INDEX_CHANGE",
            "연준 H.10 광의 달러지수의 20점 변화 · 높을수록 달러 강세(위험자산 부담) · 80% 위 경계, 20% 아래 우호 · 주 1회 발표라 며칠 늦음",
            "연준 H.10 광의 달러지수",
        ),
        &usd_changes,
        Lean::Caution,
        ("달러 강세", "달러 약세"),
        |lean| match lean {
            Lean::Caution => ("강세", "달러가 빠르게 강해짐"),
            Lean::Favorable => ("약세", "달러가 약해짐"),
            Lean::Neutral => ("평소", "평소 움직임"),
        },
    );
    // The dollar's cuts are 80/20, not the 30/70 of the other percentiles.
    if let Some(p) = item.percentile {
        let lean = if p >= 80.0 {
            Lean::Caution
        } else if p <= 20.0 {
            Lean::Favorable
        } else {
            Lean::Neutral
        };
        item.lean = Some(lean);
        item.phrase = match lean {
            Lean::Caution => Some("달러 강세"),
            Lean::Favorable => Some("달러 약세"),
            Lean::Neutral => None,
        };
        let (short, band) = match lean {
            Lean::Caution => ("강세", "달러가 빠르게 강해짐"),
            Lean::Favorable => ("약세", "달러가 약해짐"),
            Lean::Neutral => ("평소", "평소 움직임"),
        };
        item.band = Some(short);
        item.meaning = Some(format!(
            "{} {p}% — {band}",
            window_words(item.window_points.unwrap_or(0))
        ));
    }
    feature_clock(&mut item, lake, US, "us_macro_usd_broad", &usd, now_ns);
    items.push(item);

    let ten = lake.direction_points(US, "us_rate_ust_10y");
    let mut item = Item::new(
        "US_10Y_20D",
        "미 10년물 · 20일",
        "PCT_POINT",
        "10년 국채 금리의 20점 변화 · +0.25%p 이상 경계(금리 급등은 주식 부담), −0.25%p 이하 우호",
        "미 재무부 국채 금리(Treasury yields)",
    );
    let ten_values = values(&ten);
    match changes(&ten_values).last() {
        Some(&change) => {
            let lean = if change >= YIELD_MOVE {
                Lean::Caution
            } else if change <= -YIELD_MOVE {
                Lean::Favorable
            } else {
                Lean::Neutral
            };
            item.value = Some(round2(change));
            item.lean = Some(lean);
            item.band = Some(match lean {
                Lean::Caution => "급등",
                Lean::Favorable => "하락",
                Lean::Neutral => "보합",
            });
            item.phrase = match lean {
                Lean::Caution => Some("금리 급등"),
                Lean::Favorable => Some("금리 하락"),
                Lean::Neutral => None,
            };
            let level = ten_values.last().copied().unwrap_or(f64::NAN);
            item.meaning = Some(format!(
                "지금 {level:.2}% · 20일 {change:+.2}%p — {}",
                match lean {
                    Lean::Caution => "금리가 빠르게 오름",
                    Lean::Favorable => "금리가 내림",
                    Lean::Neutral => "큰 움직임 없음",
                }
            ));
            item.why = Some(blank::not_applicable(
                "금리 변화는 백분위가 아니라 고정 폭으로 읽음",
            ));
        }
        None => {
            item.why = Some(blank::not_ready(
                format!(
                    "금리 점 {}/{} — 20점 변화를 낼 수 없음",
                    ten_values.len(),
                    CHANGE_POINTS + 1
                ),
                u64::try_from(ten_values.len()).ok(),
                u64::try_from(CHANGE_POINTS + 1).ok(),
                "점",
            ));
        }
    }
    feature_clock(&mut item, lake, US, "us_rate_ust_10y", &ten, now_ns);
    items.push(item);
    items
}

fn market_block(market: MarketId, items: &[Item]) -> Value {
    let leans: Vec<Lean> = items.iter().filter_map(|item| item.lean).collect();
    let evidence: Vec<Value> = items.iter().map(Item::served).collect();
    let count = |lean: Lean| leans.iter().filter(|l| **l == lean).count();
    let mut block = Map::new();
    block.insert("market".into(), json!(market.code()));
    block.insert("evidence".into(), Value::Array(evidence));
    block.insert(
        "counts".into(),
        json!({
            "FAVORABLE": count(Lean::Favorable),
            "NEUTRAL": count(Lean::Neutral),
            "CAUTION": count(Lean::Caution),
        }),
    );
    match verdict(&leans) {
        Some((lean, score)) => {
            let favorable: Vec<&str> = items
                .iter()
                .filter(|i| i.lean == Some(Lean::Favorable))
                .filter_map(|i| i.phrase)
                .collect();
            let caution: Vec<&str> = items
                .iter()
                .filter(|i| i.lean == Some(Lean::Caution))
                .filter_map(|i| i.phrase)
                .collect();
            let sentence = match (favorable.is_empty(), caution.is_empty()) {
                (true, true) => "근거가 한쪽으로 기울지 않음".to_string(),
                (false, true) => favorable.join(" · "),
                (true, false) => caution.join(" · "),
                (false, false) => {
                    format!("{} · 그러나 {}", favorable.join(" · "), caution.join(" · "))
                }
            };
            block.insert("verdict".into(), json!(lean.code()));
            block.insert("verdict_word".into(), json!(lean.word()));
            block.insert("score".into(), json!(score));
            block.insert("sentence".into(), json!(sentence));
        }
        None => {
            let why = blank::not_ready(
                format!(
                    "기울기를 읽은 근거 {}/{MIN_EVIDENCE} — 판정하지 않음",
                    leans.len()
                ),
                u64::try_from(leans.len()).ok(),
                u64::try_from(MIN_EVIDENCE).ok(),
                "개",
            );
            for key in ["verdict", "verdict_word", "score", "sentence"] {
                block.insert(key.into(), Value::Null);
                block.insert(format!("{key}_blank_reason"), why.clone());
            }
        }
    }
    Value::Object(block)
}

/// Sessions of the chain's put/call of open interest a lean needs (fewer = the value and its rank
/// only).
pub const MIN_OI_SESSIONS: usize = 5;

/// The K200 option chain's volatility read (KR): VKOSPI's band and the chain's monthly put/call of
/// open interest — the same number the option zone shows (`ui.macro_panel.v1` `k200_options`) —
/// ranked among the sessions the chain reader holds (the newest month's).
fn options_read(options: &K200Options, kr: &[Item]) -> Value {
    let vk = kr.iter().find(|item| item.key == "KR_VKOSPI");
    let vk_word = vk.and_then(|item| item.band);
    let sessions = options.put_call_oi_sessions();
    let mut out = json!({
        "vkospi_band": vk_word,
        "vkospi_percentile": vk.and_then(|item| item.percentile),
        "put_call_oi": sessions.last().map(|(_, v)| round2(*v)),
        "put_call_oi_rank": null,
        "put_call_oi_rank_word": null,
        "put_call_oi_points": sessions.len(),
        "lean": null,
        "lean_word": null,
        "sentence": null,
        "as_of": sessions.last().map(|(day, _)| day.to_string()),
    });
    let values: Vec<f64> = sessions.iter().map(|(_, v)| *v).collect();
    let mut why_lean = blank::not_ready(
        "K200 전 월물 풋/콜 미결제 값이 아직 없음",
        Some(0),
        u64::try_from(MIN_OI_SESSIONS).ok(),
        "거래일",
    );
    if let Some(&last) = values.last() {
        let rank = 1 + values.iter().filter(|v| **v > last).count();
        out["put_call_oi_rank"] = json!(rank);
        let place = format!(
            "최근 {}거래일 중 {}",
            values.len(),
            rank_words(&values, last)
        );
        out["put_call_oi_rank_word"] = json!(place);
        let vol = vk_word.map_or_else(|| "변동성 판정 없음".to_string(), |w| format!("변동성 {w}"));
        let head = format!("{vol}, 풋 미결제가 콜의 {last:.2}배 — {place}");
        if values.len() >= MIN_OI_SESSIONS {
            let p = percentile(&values, last).unwrap_or(50.0);
            let lean = lean_of(p, Lean::Caution);
            let hedge = match lean {
                Lean::Caution => "하락 대비가 최근보다 많음",
                Lean::Favorable => "하락 대비가 최근보다 적음",
                Lean::Neutral => "하락 대비는 최근 수준",
            };
            out["lean"] = json!(lean.code());
            out["lean_word"] = json!(lean.word());
            out["sentence"] = json!(format!("{head}, {hedge}"));
        } else {
            out["sentence"] = json!(format!("{head}(이력이 짧아 기울기는 읽지 않음)"));
            why_lean = blank::not_ready(
                format!(
                    "전 월물 풋/콜 미결제 이력 {}/{MIN_OI_SESSIONS}거래일 — 기울기를 읽기에 짧음",
                    values.len()
                ),
                u64::try_from(values.len()).ok(),
                u64::try_from(MIN_OI_SESSIONS).ok(),
                "거래일",
            );
        }
    }
    blank::reason_nulls(&mut out, |key| match key {
        "vkospi_band" | "vkospi_percentile" => blank::not_ready(
            "VKOSPI 근거가 판정되지 않음(시장 방향 KR_VKOSPI 칸의 사유)",
            None,
            None,
            "",
        ),
        _ => why_lean.clone(),
    });
    out
}

/// Where `last` stands among `values` (it is one of them), counted from the nearer end: "가장 높음",
/// "n번째로 높음", "가장 낮음" or "n번째로 낮음" (10-27 live: the second lowest of nine read
/// "8번째로 높음").
fn rank_words(values: &[f64], last: f64) -> String {
    let from_top = 1 + values.iter().filter(|v| **v > last).count();
    let from_bottom = 1 + values.iter().filter(|v| **v < last).count();
    match (from_top <= from_bottom, from_top, from_bottom) {
        (true, 1, _) => "가장 높음".to_string(),
        (true, n, _) => format!("{n}번째로 높음"),
        (false, _, 1) => "가장 낮음".to_string(),
        (false, _, n) => format!("{n}번째로 낮음"),
    }
}

/// A move's place among the daily moves from the share `p` at or below it, counted from the nearer
/// end: "상위 n% 크기" from the top, "하위 n% 크기" from the bottom (10-27 live: a −0.17 % night
/// move read "상위 96% 크기"), "가장 큰 크기" at the top.
fn size_words(p: f64) -> String {
    let top = 100.0 - p;
    if top < 0.05 {
        "가장 큰 크기".to_string()
    } else if p >= 50.0 {
        format!("상위 {top:.0}% 크기")
    } else {
        format!("하위 {p:.0}% 크기")
    }
}

/// A night move's size word and lean from the share `p` of daily moves at or below it and its sign.
pub fn night_size(p: f64, change: f64) -> (&'static str, Lean) {
    let big = p >= 80.0;
    let word = if p >= 95.0 {
        if change >= 0.0 {
            "매우 큰 상승"
        } else {
            "매우 큰 하락"
        }
    } else if big {
        if change >= 0.0 {
            "큰 상승"
        } else {
            "큰 하락"
        }
    } else {
        "평소 크기"
    };
    let lean = match (big, change >= 0.0) {
        (true, true) => Lean::Favorable,
        (true, false) => Lean::Caution,
        _ => Lean::Neutral,
    };
    (word, lean)
}

/// The absolute daily moves (%) of `closes`, the last [`WINDOW`].
pub fn daily_moves(closes: &[f64]) -> Vec<f64> {
    let moves: Vec<f64> = closes
        .windows(2)
        .filter(|pair| pair[0] > 0.0)
        .map(|pair| ((pair[1] / pair[0] - 1.0) * 100.0).abs())
        .collect();
    moves[moves.len().saturating_sub(WINDOW)..].to_vec()
}

/// The night moves (`night`, KR): each tokenized perp's change against its KRX close and the
/// KOSPI200 night future's against its base price, sized against daily moves over the last
/// [`WINDOW`] sessions — the perp's own KR stock, the future's the KOSPI benchmark (no night-future
/// history is kept): the share of those absolute daily moves at or below tonight's. ≥ 95 매우 큰,
/// ≥ 80 큰, otherwise 평소 크기; a big rise leans 우호, a big fall 경계. Fewer than [`MIN_WINDOW`]
/// daily moves = the change only, with why.
fn night_block(index: &AtlasIndex, moves: &[NightMove], now_ns: i64) -> Value {
    let kr_bench = benchmark_closes(index, "KR", now_ns).map(|(_, closes, _)| closes);
    let rows: Vec<Value> = moves
        .iter()
        .map(|night| {
            let future = night.key == NIGHT_FUTURE_KEY;
            let closes: Option<Vec<f64>> = if future {
                kr_bench.clone()
            } else {
                index
                    .tree
                    .series
                    .get("KR")
                    .and_then(|series| series.get(&night.key))
                    .map(|rows| usable_closes(rows, now_ns).0.into_values().collect())
            };
            let basis = if future {
                "코스피 하루 변동과 비교(야간선물 자체 이력은 쌓지 않음)"
            } else {
                "이 종목 정규장 하루 변동과 비교"
            };
            let history = closes.as_deref().map(daily_moves).unwrap_or_default();
            let mut row = json!({
                "key": night.key,
                "name": night.name,
                "change_pct": night.change_pct,
                "price": night.price,
                "move_percentile": null,
                "move_points": history.len(),
                "size": null,
                "lean": null,
                "lean_word": null,
                "read": null,
                "basis": basis,
            });
            if history.len() >= MIN_WINDOW
                && let Some(p) = percentile(&history, night.change_pct.abs())
            {
                let (word, lean) = night_size(p, night.change_pct);
                let span = if history.len() >= 240 {
                    "1년".to_string()
                } else {
                    format!("최근 {}일", history.len())
                };
                let size = format!("{span} 하루 변동 중 {}", size_words(p));
                row["move_percentile"] = json!(p);
                row["size"] = json!(word);
                row["lean"] = json!(lean.code());
                row["lean_word"] = json!(lean.word());
                row["read"] = json!(format!("{size} — {word}"));
            }
            let why = if closes.is_none() {
                blank::not_ready(
                    if future {
                        "코스피 완료 일봉이 아직 없음".to_string()
                    } else {
                        format!("{} 완료 일봉이 아직 없음", night.key)
                    },
                    None,
                    None,
                    "",
                )
            } else {
                blank::not_ready(
                    format!(
                        "하루 변동 {}/{MIN_WINDOW} — 크기를 견주기에 모자람",
                        history.len()
                    ),
                    u64::try_from(history.len()).ok(),
                    u64::try_from(MIN_WINDOW).ok(),
                    "거래일",
                )
            };
            blank::reason_nulls(&mut row, |key| match key {
                "price" => blank::not_applicable("야간 행에 가격 없음"),
                _ => why.clone(),
            });
            row
        })
        .collect();
    Value::Array(rows)
}

/// The model's inputs: the readers the materializer keeps.
pub struct Inputs<'a> {
    /// The market features reader `ui.market_context.v1` reads.
    pub lake: &'a LakeFeatures,
    /// The atlas index (its tree's `D1` closes and the benchmark registry).
    pub index: &'a AtlasIndex,
    /// The KOSPI200 option chain reader (`options_chain.v1`, KRX daily rows).
    pub options: &'a K200Options,
    /// The night axis's moves of this tick ([`super::briefing::night_moves`]).
    pub night: &'a [NightMove],
}

/// `ui.market_direction.v1` at `now_us`.
pub fn model(inputs: &Inputs<'_>, now_us: i64) -> ModelOutput {
    let now_ns = now_us.saturating_mul(1_000);
    let kr = kr_items(inputs.lake, inputs.index, now_ns);
    let us = us_items(inputs.lake, inputs.index, now_ns);
    let rules = json!({
        "verdict": "근거마다 우호 +1 · 중립 0 · 경계 −1 → 합 +2 이상 우호, −2 이하 경계, 그 밖 중립 · 기울기를 읽은 근거가 3개 미만이면 판정 없음",
        "percentile": "% = 최근 252거래일(모자라면 가진 점 전부, 120점 이상) 가운데 지금 값 이하인 점의 비율 · 30% 아래 · 70% 위를 낮음 · 높음으로 읽음(달러는 20 · 80)",
        "trend": "종가 > 20일 평균 > 60일 평균이고 20일 평균이 5일 전보다 높으면 상승, 모두 반대면 하락, 그 밖 횡보",
        "vix": "VIX 는 VKOSPI 와 같은 백분위(30% 아래 우호 · 70% 위 경계) — 이력이 120일보다 짧은 동안만 관례 구간(15 · 20 · 30)",
        "note": "해석 도움말 — 고정 규칙이며 측정된 매매 우위가 아님 · 러너의 선정 · 진입 · 수량에 쓰지 않음",
    });
    let mut files = vec![inputs.lake.lake_file(KR), inputs.lake.lake_file(US)];
    files.push(inputs.index.lake_file.clone());
    files.push(inputs.options.file());
    ModelOutput {
        data: json!({
            "rule": DIRECTION_RULE,
            "markets": [market_block(KR, &kr), market_block(US, &us)],
            "options_read": options_read(inputs.options, &kr),
            "night": night_block(inputs.index, inputs.night, now_ns),
            "rules": rules,
        }),
        files,
        volatile: &[],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percentile_is_the_share_at_or_below() {
        assert_eq!(percentile(&[1.0, 2.0, 3.0, 4.0], 3.0), Some(75.0));
        assert_eq!(percentile(&[], 1.0), None);
    }

    #[test]
    fn trend_needs_sixty_five_closes_and_reads_the_means() {
        assert_eq!(trend_of(&vec![1.0; 64]), None);
        let up: Vec<f64> = (1..=80).map(f64::from).collect();
        assert_eq!(trend_of(&up), Some(Trend::Up));
        let down: Vec<f64> = (1..=80).rev().map(f64::from).collect();
        assert_eq!(trend_of(&down), Some(Trend::Down));
        assert_eq!(trend_of(&vec![5.0; 80]), Some(Trend::Sideways));
    }

    #[test]
    fn leans_cut_at_thirty_and_seventy() {
        assert_eq!(lean_of(70.0, Lean::Caution), Lean::Caution);
        assert_eq!(lean_of(30.0, Lean::Caution), Lean::Favorable);
        assert_eq!(lean_of(50.0, Lean::Caution), Lean::Neutral);
        assert_eq!(lean_of(80.0, Lean::Favorable), Lean::Favorable);
        assert_eq!(lean_of(10.0, Lean::Favorable), Lean::Caution);
    }

    #[test]
    fn vix_bands_are_the_conventional_levels() {
        assert_eq!(vix_band(14.9).1, Lean::Favorable);
        assert_eq!(vix_band(18.39), ("보통", Lean::Neutral));
        assert_eq!(vix_band(20.0).1, Lean::Caution);
        assert_eq!(vix_band(31.0).0, "매우 높음");
    }

    #[test]
    fn vix_reads_its_percentile_once_min_window_closes_are_held() {
        // 200 rising closes: today is the highest → 100 % → 경계 (high VIX = caution).
        let rising: Vec<f64> = (1..=200).map(f64::from).collect();
        let served = vix_item(&rising).served();
        assert_eq!(served["percentile"], json!(100.0));
        assert_eq!(served["window_points"], json!(200));
        assert_eq!(served["lean"], json!(Lean::Caution.code()));
        assert_eq!(served["band"], json!("높음"));
        assert_eq!(served["meaning"], json!("최근 200일 중 100% — 높은 수준"));
        assert!(served.get("percentile_blank_reason").is_none());

        // 119 closes: the conventional band, the count it waits for — no approval left to wait on.
        let short = vix_item(&[18.39; 119]).served();
        assert_eq!(short["band"], json!("보통"));
        assert_eq!(short["lean"], json!(Lean::Neutral.code()));
        assert_eq!(short["percentile"], Value::Null);
        let why = short["percentile_blank_reason"]["text"].as_str().unwrap();
        assert!(why.starts_with("VIX 이력 119/120일"), "{why}");
        assert!(!why.contains("승인"), "{why}");

        let none = vix_item(&[]).served();
        assert_eq!(none["value"], Value::Null);
        assert_eq!(none["lean"], Value::Null);
    }

    #[test]
    fn verdict_needs_three_leans_and_a_margin_of_two() {
        use Lean::{Caution, Favorable, Neutral};
        assert_eq!(verdict(&[Favorable, Favorable]), None);
        assert_eq!(
            verdict(&[Favorable, Neutral, Caution, Neutral]),
            Some((Neutral, 0))
        );
        assert_eq!(
            verdict(&[Favorable, Favorable, Neutral]),
            Some((Favorable, 2))
        );
        assert_eq!(
            verdict(&[Caution, Caution, Favorable, Caution]),
            Some((Caution, -2))
        );
    }

    #[test]
    fn advancer_shares_pair_the_same_sessions() {
        let p = |ts: i64, value: f64| MacroPoint {
            ts_ns: ts,
            value,
            available_at_ns: ts,
        };
        let adv: Vec<MacroPoint> = (0..6).map(|i| p(i, 600.0)).collect();
        // Session 2 has no decliner count: it drops out, leaving five pairs → one share.
        let dec: Vec<MacroPoint> = [0, 1, 3, 4, 5].iter().map(|&i| p(i, 400.0)).collect();
        assert_eq!(advancer_shares(&adv, &dec), vec![60.0]);
    }

    #[test]
    fn night_moves_size_against_the_daily_ones() {
        assert_eq!(night_size(96.0, 2.6), ("매우 큰 상승", Lean::Favorable));
        assert_eq!(night_size(85.0, -1.9), ("큰 하락", Lean::Caution));
        assert_eq!(night_size(52.0, 1.0), ("평소 크기", Lean::Neutral));
        let closes = [100.0, 101.0, 100.0, 102.0];
        let moves = daily_moves(&closes);
        assert_eq!(moves.len(), 3);
        assert!((moves[0] - 1.0).abs() < 1e-9);
    }

    #[test]
    fn ranks_and_sizes_count_from_the_nearer_end() {
        let nine = [1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0, 9.0];
        assert_eq!(rank_words(&nine, 9.0), "가장 높음");
        assert_eq!(rank_words(&nine, 8.0), "2번째로 높음");
        assert_eq!(rank_words(&nine, 2.0), "2번째로 낮음");
        assert_eq!(rank_words(&nine, 1.0), "가장 낮음");
        assert_eq!(rank_words(&nine, 5.0), "5번째로 높음");
        assert_eq!(size_words(100.0), "가장 큰 크기");
        assert_eq!(size_words(67.0), "상위 33% 크기");
        assert_eq!(size_words(4.0), "하위 4% 크기");
    }

    #[test]
    fn changes_span_twenty_points() {
        let v: Vec<f64> = (0..22).map(f64::from).collect();
        assert_eq!(changes(&v), vec![20.0, 20.0]);
    }

    #[test]
    fn vkospi_takes_the_live_value_once_it_is_after_the_last_close() {
        let at = |text: &str| {
            chrono::DateTime::parse_from_rfc3339(text)
                .expect("t")
                .timestamp_nanos_opt()
                .expect("ns")
        };
        let point = |ts: &str, value: f64| MacroPoint {
            ts_ns: at(ts),
            value,
            available_at_ns: at(ts),
        };
        // Daily closes labelled with the session's open (09:00 KST = 00:00Z).
        let daily = vec![
            point("2026-10-28T00:00:00Z", 50.0),
            point("2026-10-29T00:00:00Z", 51.42),
        ];
        // 10-30 15:35 KST: later than the 10-29 close — a new last point (the tile's 52.32).
        let (points, live) = with_live(daily.clone(), Some(point("2026-10-30T06:35:00Z", 52.32)));
        assert!(live);
        assert_eq!(
            points.iter().map(|p| p.value).collect::<Vec<_>>(),
            vec![50.0, 51.42, 52.32]
        );
        // 10-29 15:40 KST: after the same day's close — it takes that day's place.
        let (points, live) = with_live(daily.clone(), Some(point("2026-10-29T06:40:00Z", 51.6)));
        assert!(live);
        assert_eq!(
            points.iter().map(|p| p.value).collect::<Vec<_>>(),
            vec![50.0, 51.6]
        );
        // 10-29 11:00 KST: stopped inside the session the close covers — the close stands.
        let (points, live) = with_live(daily.clone(), Some(point("2026-10-29T02:00:00Z", 49.0)));
        assert!(!live);
        assert_eq!(points.last().map(|p| p.value), Some(51.42));
        assert_eq!(with_live(daily.clone(), None), (daily, false));
    }

    #[test]
    fn a_short_series_leans_nowhere_and_says_why() {
        let item = percentile_item(
            Item::new("K", "k", "INDEX", "", ""),
            &[1.0; 10],
            Lean::Caution,
            ("a", "b"),
            |_| ("", ""),
        );
        assert_eq!(item.lean, None);
        let served = item.served();
        assert_eq!(served["percentile"], Value::Null);
        assert_eq!(
            served["percentile_blank_reason"]["code"],
            json!("NOT_READY")
        );
    }
}
