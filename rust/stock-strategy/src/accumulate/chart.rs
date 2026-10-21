//! `STRATEGY.md` §3-2 ④ 차트 — 대표님 확정 2026-09-27: the legacy rules as
//! they are, over **completed** daily bars only.
//!
//! * **Trend template** (`stockbot/strategies/signals/specialists/trend_template.py`
//!   `TrendTemplateParams`: `ma_fast` 50, `ma_mid` 150, `ma_slow` 200,
//!   `ma_slow_trend_window` 22, `high_lookback` 252, `high_within_pct` 25,
//!   `min_bars` 252), the three parts the ruling names, each computed as
//!   `compute_trend_template` computes it over the latest 252 bars:
//!   SMA50 > SMA150 > SMA200 (its criteria 2 and 4), SMA200 above the SMA200
//!   of the closes without the last 22 bars (criterion 3), and the close within
//!   25 % under the 52-week high — the highest high of those 252 bars
//!   (criterion 7). A window whose lowest low is not positive or whose high is
//!   not above its low is degenerate: not judged, as the legacy returns `None`.
//! * **Box** (`rectangle_breakout.py` `RectangleParams`, ported as
//!   `stock_data::structure::breakout::rectangle_facts`, `base_window` 80): a
//!   horizontal base in the latest 80 bars — two or more swing highs and two or
//!   more swing lows clustered into rails, a width of 4–35 % and touches that
//!   alternate. The breakout confirmation and the close-above-MA50 test are
//!   the detector's entry parts, not the base: they are not required. No rail
//!   in the window (the detector finds nothing to cluster) is no box.
//!
//! Every comparison is exact integer arithmetic on the prices at one scale.
//! Fewer than 252 bars: `Unknown` (warm-up), never `NotMet`.

use stock_data::bar::Bar;
use stock_data::structure::breakout::rectangle_facts;
use stock_domain::numeric::Fixed;

use super::{Part, Reading, Verdict};

/// `ma_fast`.
pub const MA_FAST: usize = 50;
/// `ma_mid`.
pub const MA_MID: usize = 150;
/// `ma_slow`.
pub const MA_SLOW: usize = 200;
/// `ma_slow_trend_window`: SMA200 now against SMA200 this many bars ago.
pub const SLOW_TREND_WINDOW: usize = 22;
/// `high_lookback` and `min_bars` (52 weeks of sessions).
pub const LOOKBACK: usize = 252;
/// `high_within_pct`: the close at most this % under the 52-week high.
pub const HIGH_WITHIN_PCT: i128 = 25;
/// The rectangle's structural reasons — the base; `close_below_trend` and
/// `no_breakout` are the detector's entry parts (module doc).
const BOX_REASONS: [&str; 5] = [
    "too_few_top_touches",
    "too_few_bottom_touches",
    "box_too_narrow",
    "box_too_wide",
    "touches_not_alternating",
];

/// ④ over completed daily bars, oldest first.
pub fn chart_condition(d1: &[Bar]) -> Reading {
    if d1.len() < LOOKBACK {
        return Reading::new(Verdict::Unknown).note(
            Verdict::Unknown,
            "차트",
            format!(
                "완료 일봉 {}개 — {LOOKBACK}개 전에는 판정하지 않음",
                d1.len()
            ),
        );
    }
    let facts = match trend_facts(d1) {
        Ok(facts) => facts,
        Err(why) => {
            return Reading::new(Verdict::Unknown).note(Verdict::Unknown, "차트", why);
        }
    };
    let trend = facts.trend;
    let boxed = base_box(d1);
    let verdict = trend
        .aligned
        .and(trend.rising)
        .and(trend.near_high)
        .and(boxed.0);
    // The window's last session date is the caller's to state (it knows the market's zone).
    let part = |id: &str, words: &str, verdict: Verdict, value: String| {
        Part::new(id, words, verdict, value).from(&["bars.d1"], "완료 일봉 252개")
    };
    let px = |raw: i128| facts.price(raw);
    let drop_pct = if facts.high > 0 {
        (facts.high - facts.close) as f64 * 100.0 / facts.high as f64
    } else {
        0.0
    };
    Reading::new(verdict)
        .with(part(
            "chart.aligned",
            "SMA50 > SMA150 > SMA200",
            trend.aligned,
            format!(
                "SMA50 {:.2} · SMA150 {:.2} · SMA200 {:.2}",
                facts.sma50(),
                facts.sma150(),
                facts.sma200()
            ),
        ))
        .with(part(
            "chart.rising",
            "SMA200 상승(22거래일)",
            trend.rising,
            format!(
                "SMA200 {:.2} vs 22거래일 전 {:.2}",
                facts.sma200(),
                facts.sma200_prev()
            ),
        ))
        .with(part(
            "chart.near_high",
            "52주 고가 −25% 이내",
            trend.near_high,
            format!(
                "종가 {} · 52주 고가 {} · 고가 대비 −{drop_pct:.1}%",
                px(facts.close),
                px(facts.high)
            ),
        ))
        .with(part(
            "chart.box",
            "80거래일 박스",
            boxed.0,
            if boxed.1.is_empty() {
                "최근 80거래일에 상·하단 레일 박스(폭 4–35%, 터치 교대)".to_string()
            } else {
                boxed.1
            },
        ))
}

/// The three trend-template parts the ruling names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Trend {
    /// SMA50 > SMA150 > SMA200.
    pub aligned: Verdict,
    /// SMA200 above the SMA200 of the closes without the last 22 bars.
    pub rising: Verdict,
    /// The close at most 25 % under the highest high of the window.
    pub near_high: Verdict,
}

/// The trend template over the latest [`LOOKBACK`] of `d1` (completed daily
/// bars, oldest first); `Err` = fewer bars, a scale that cannot be shared, or
/// a degenerate window (module doc).
pub fn trend_template(d1: &[Bar]) -> Result<Trend, String> {
    trend_facts(d1).map(|facts| facts.trend)
}

/// What [`trend_template`] measured, beside its verdicts: the sums it
/// compared, at one price scale, so a reader can show the numbers the verdict
/// rests on without computing its own. `sma*()` are the sums divided out —
/// for display; the verdicts are the exact integer comparisons.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TrendFacts {
    pub trend: Trend,
    /// The price scale every raw value below is at.
    pub scale: u8,
    /// Σ of the latest 50 / 150 / 200 closes.
    pub sum50: i128,
    pub sum150: i128,
    pub sum200: i128,
    /// Σ of the 200 closes ending [`SLOW_TREND_WINDOW`] bars earlier.
    pub sum200_prev: i128,
    /// Highest high and lowest low of the [`LOOKBACK`] window (52 weeks).
    pub high: i128,
    pub low: i128,
    /// The latest close.
    pub close: i128,
}

impl TrendFacts {
    fn mean(&self, sum: i128, n: usize) -> f64 {
        sum as f64 / n as f64 / 10f64.powi(i32::from(self.scale))
    }
    /// SMA50 (display).
    pub fn sma50(&self) -> f64 {
        self.mean(self.sum50, MA_FAST)
    }
    /// SMA150 (display).
    pub fn sma150(&self) -> f64 {
        self.mean(self.sum150, MA_MID)
    }
    /// SMA200 (display).
    pub fn sma200(&self) -> f64 {
        self.mean(self.sum200, MA_SLOW)
    }
    /// SMA200 [`SLOW_TREND_WINDOW`] bars earlier (display).
    pub fn sma200_prev(&self) -> f64 {
        self.mean(self.sum200_prev, MA_SLOW)
    }
    /// A raw price of this scale as a decimal number (display).
    pub fn price(&self, raw: i128) -> f64 {
        raw as f64 / 10f64.powi(i32::from(self.scale))
    }
}

/// [`trend_template`] with the values it compared.
pub fn trend_facts(d1: &[Bar]) -> Result<TrendFacts, String> {
    if d1.len() < LOOKBACK {
        return Err(format!("완료 일봉 {}개 — {LOOKBACK}개 필요", d1.len()));
    }
    let window = &d1[d1.len() - LOOKBACK..];
    let scale = window
        .iter()
        .flat_map(|bar| [bar.close().scale(), bar.high().scale(), bar.low().scale()])
        .max()
        .unwrap_or(0);
    let at = |price: Fixed| -> Result<i128, String> {
        price
            .normalize_to(scale)
            .map(|p| i128::from(p.raw()))
            .map_err(|error| format!("가격 스케일을 맞출 수 없음: {error}"))
    };
    let closes = window
        .iter()
        .map(|bar| at(bar.close()))
        .collect::<Result<Vec<_>, _>>()?;
    let n = closes.len();
    let sum = |from: usize, to: usize| closes[from..to].iter().sum::<i128>();
    let s50 = sum(n - MA_FAST, n);
    let s150 = sum(n - MA_MID, n);
    let s200 = sum(n - MA_SLOW, n);
    let prev = n - SLOW_TREND_WINDOW;
    let s200_prev = sum(prev - MA_SLOW, prev);
    let mut high = i128::MIN;
    let mut low = i128::MAX;
    for bar in window {
        high = high.max(at(bar.high())?);
        low = low.min(at(bar.low())?);
    }
    if low <= 0 || high <= low {
        return Err("52주 고저가 퇴화(저가 ≤ 0 또는 고가 ≤ 저가) — 판정하지 않음".to_string());
    }
    let close = closes[n - 1];
    let trend = Trend {
        // Σ50/50 > Σ150/150 ⟺ 3·Σ50 > Σ150; Σ150/150 > Σ200/200 ⟺ 4·Σ150 > 3·Σ200.
        aligned: Verdict::of(3 * s50 > s150 && 4 * s150 > 3 * s200),
        rising: Verdict::of(s200 > s200_prev),
        // (high − close)/high ≤ 25/100 ⟺ 100·(high − close) ≤ 25·high.
        near_high: Verdict::of(100 * (high - close) <= HIGH_WITHIN_PCT * high),
    };
    Ok(TrendFacts {
        trend,
        scale,
        sum50: s50,
        sum150: s150,
        sum200: s200,
        sum200_prev: s200_prev,
        high,
        low,
        close,
    })
}

/// The 80-session base (module doc): the verdict and, when not met, why.
pub fn base_box(d1: &[Bar]) -> (Verdict, String) {
    match rectangle_facts(d1, None) {
        Err(error) => (Verdict::Unknown, format!("박스 판정 불가: {error}")),
        Ok(None) => (
            Verdict::NotMet,
            "최근 80거래일에 스윙 고점·저점 레일이 없음".to_string(),
        ),
        Ok(Some(facts)) => {
            let failed: Vec<&str> = facts
                .reasons
                .iter()
                .copied()
                .filter(|reason| BOX_REASONS.contains(reason))
                .collect();
            if failed.is_empty() {
                (Verdict::Met, String::new())
            } else {
                (
                    Verdict::NotMet,
                    failed
                        .iter()
                        .map(|reason| box_reason(reason))
                        .collect::<Vec<_>>()
                        .join(" · "),
                )
            }
        }
    }
}

fn box_reason(code: &str) -> &'static str {
    match code {
        "too_few_top_touches" => "상단 레일 터치 2회 미만",
        "too_few_bottom_touches" => "하단 레일 터치 2회 미만",
        "box_too_narrow" => "박스 폭 4% 미만",
        "box_too_wide" => "박스 폭 35% 초과",
        _ => "고점·저점 터치가 번갈지 않음",
    }
}
