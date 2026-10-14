//! The invalidation conditions of a held playbook lot (정민님 §19 ⑨; the table, its codes and its
//! `[U]` numbers are `stock_strategy::playbook::pm`'s, rule `.4`) as kernel columns, and the two
//! values PB-MOM and PB-EVT freeze. Ported from the host's `composition/invalid.rs` (deleted at
//! de's S6 switch), the readings unchanged:
//!
//! * every reading is a completed bar's close — no wick fires anything;
//! * a D1 window starts after the anchor's bar ends (`end > anchor`), an M15 window at the fill
//!   (`ts ≥ first fill`) — the tag's two conventions, kept as they are.
//!
//! A column is the condition alone, for every subject whose inputs it has. Which playbook a
//! condition applies to (`Invalidation::of`, PB-BRK read as PB-BRK-PB after its D1 confirmation),
//! the open ladder legs PB-PULL L2 asks for, a condition already taken and the raise levels (B2's
//! band floor, R2's spring low, M2's entry bar low) are the judgment layer's (`invalid.toml` rows,
//! level functions). Where the host's judge gave no verdict for a missing input, a cell says why;
//! a window not yet long enough is a warmup.
//!
//! A condition that holds notes its reading for the decision record ([`super::Memo::note_invalid`],
//! `SubjectExplanation::invalid`): the host's `Verdict.detail`, the same words and format
//! arguments. A number the host's text carried from a judgment-layer input (B2's floor from the
//! cushion, R2's spring low `X`, M2's entry bar low) is written when the subject's anchor states
//! it, and left out of the text when not.

use stock_data::bar::{Bar, to_f64};
use stock_data::indicators::sma;
use stock_data::structure::swings::{
    PivotTimeframe, SwingKind, detect_confirmed_swings, pivot_params,
};
use stock_domain::arrow_schema::Timeframe;
use stock_domain::numeric::{Fixed, Price};
use stock_strategy::lifecycle::BRK_PB_BAND_ATR_PPM;
use stock_strategy::playbook::pm::{
    B2_FOLLOW_THROUGH_ATR_PPM, B2_WINDOW_SESSIONS, E2_GAP_LOOKBACK, E2_GAP_OPEN_PPM, L1_TREND_SMA,
    L2_DEPTH_ATR_PPM, M2_RVOL_MIN_PPM, P2_PULLBACK_VOLUME_RATIO_PPM, P3_CLOSES, R2_WINDOW_SESSIONS,
};

use super::{Cell, Ctx, Value, less, missing, raw_at, undefined, unreadable, volume, warmup};
use crate::anchors::{Subject, params};

const PPM: i128 = 1_000_000;
const BP: i128 = 10_000;

/// The D1 bars a pullback is measured over: its high is the highest of the last this many (the
/// score's `pullback_depth_atr`, `score_geometry`'s window).
pub const PULLBACK_WINDOW: usize = 10;

/// `⌈atr × ppm / 10⁶⌉`.
fn atr_part(atr: i64, ppm: i64) -> i128 {
    (i128::from(atr) * i128::from(ppm) + PPM - 1).div_euclid(PPM)
}

/// The bars of `lane` alone.
fn bars_of(lane: &[(Bar, i64)]) -> Vec<Bar> {
    lane.iter().map(|(bar, _)| *bar).collect()
}

/// The lot's first fill, or why the column has nothing to start from.
fn first_fill(subject: &Subject, feature: &str) -> Result<i64, String> {
    subject
        .anchors
        .first_fill_ns
        .ok_or_else(|| undefined(feature, "no_fill"))
}

/// PB-BRK B2: the first [`B2_WINDOW_SESSIONS`] D1 bars that ended after the breakout bar; the
/// first of them to close under the pivot with none before it closed over `pivot + 1 ATR`.
pub(super) fn brk_b2(ctx: &Ctx<'_>, i: usize, subject: &Subject) -> Cell {
    const F: &str = "invalid_brk_b2_condition";
    let (Some(pivot), Some(breakout)) = (subject.anchors.pivot, subject.anchors.breakout_bar)
    else {
        return Err(undefined(F, "no_breakout_bar"));
    };
    let atr = ctx.number("atr_14", i)?;
    let d1 = ctx.bars(subject, Timeframe::D1, "bars_d1")?;
    let scale = pivot.scale();
    let atr = raw_at(atr, scale, F)?;
    let follow = i128::from(pivot.raw()) + atr_part(atr, B2_FOLLOW_THROUGH_ATR_PPM);
    for (k, (bar, _)) in d1
        .iter()
        .filter(|(_, end)| *end > breakout.end_ns)
        .take(B2_WINDOW_SESSIONS)
        .enumerate()
    {
        let close = i128::from(raw_at(bar.close(), scale, F)?);
        if close > follow {
            return Ok(Value::Bool(false));
        }
        if close < i128::from(pivot.raw()) {
            let floor = subject.anchors.cushion.map_or_else(String::new, |cushion| {
                let floor = i128::from(pivot.raw())
                    - atr_part(atr, i64::from(BRK_PB_BAND_ATR_PPM))
                    - i128::from(cushion);
                format!("; floor {floor}")
            });
            ctx.memo.note_invalid(
                i,
                F,
                format!(
                    "session {} after the breakout closed {close} under the pivot {} with no close over {follow} (pivot + 1 ATR){floor}",
                    k + 1,
                    pivot.raw(),
                ),
            );
            return Ok(Value::Bool(true));
        }
    }
    Ok(Value::Bool(false))
}

/// PB-BRK-PB P2 ([`pullback_heavy`]).
pub(super) fn brkpb_p2(ctx: &Ctx<'_>, i: usize, subject: &Subject) -> Cell {
    pullback_heavy(ctx, i, subject, "invalid_brkpb_p2_condition")
}

/// PB-RET P2 ([`pullback_heavy`]).
pub(super) fn ret_p2(ctx: &Ctx<'_>, i: usize, subject: &Subject) -> Cell {
    pullback_heavy(ctx, i, subject, "invalid_ret_p2_condition")
}

/// PB-BRK-PB / PB-RET P2: the score's `pullback_volume_ratio` over the D1 bars a decision may
/// read, over [`P2_PULLBACK_VOLUME_RATIO_PPM`]; `column` notes the reading.
fn pullback_heavy(ctx: &Ctx<'_>, i: usize, subject: &Subject, column: &'static str) -> Cell {
    const F: &str = "pullback_volume_ratio";
    let d1 = bars_of(ctx.bars(subject, Timeframe::D1, "bars_d1")?);
    let ratio = volume::pullback_volume_ratio(&d1).map_err(|why| volume::cause(F, &why))?;
    if !ratio.is_finite() {
        return Err(undefined(F, "not_finite"));
    }
    let limit = P2_PULLBACK_VOLUME_RATIO_PPM as f64 / PPM as f64;
    let heavy = ratio > limit;
    if heavy {
        ctx.memo.note_invalid(
            i,
            column,
            format!("pullback_volume_ratio {ratio:.4} over {limit}"),
        );
    }
    Ok(Value::Bool(heavy))
}

/// PB-RET P3: the last [`P3_CLOSES`] completed M15 closes since the fill all under
/// `level × (1 − b)` (`b` = the package's [`params::INVALIDATION_BUFFER_BPS`]), the last over `X`.
pub(super) fn ret_p3(ctx: &Ctx<'_>, i: usize, subject: &Subject) -> Cell {
    const F: &str = "invalid_ret_p3_condition";
    let first = first_fill(subject, F)?;
    let (Some(level), Some(x)) = (subject.anchors.entry_e, subject.anchors.x) else {
        return Err(undefined(F, "no_level"));
    };
    let buffer = *subject
        .params
        .get(params::INVALIDATION_BUFFER_BPS)
        .ok_or_else(|| missing("package"))?;
    let m15 = ctx.bars(subject, Timeframe::M15, "bars_m15")?;
    let scale = level.scale();
    let under = i128::from(level.raw()) * (BP - i128::from(buffer)) / BP;
    let since: Vec<&Bar> = m15
        .iter()
        .filter(|(bar, _)| bar.ts_ns() >= first)
        .map(|(bar, _)| bar)
        .collect();
    let Some(from) = since.len().checked_sub(P3_CLOSES) else {
        return Err(warmup(F, since.len(), P3_CLOSES));
    };
    let mut all_under = true;
    for bar in &since[from..] {
        all_under &= i128::from(raw_at(bar.close(), scale, F)?) < under;
    }
    let over_x = match since.last() {
        Some(bar) => raw_at(bar.close(), scale, F)? > raw_at(x, scale, F)?,
        None => false,
    };
    if all_under && over_x {
        ctx.memo.note_invalid(
            i,
            F,
            format!(
                "{P3_CLOSES} M15 closes under {under} (level {} less {buffer} bp), X {} unbroken",
                level.raw(),
                x.raw()
            ),
        );
    }
    Ok(Value::Bool(all_under && over_x))
}

/// PB-PULL L1: the latest two confirmed D1 swing lows, the later one lower and confirmed after
/// the fill; confirmed by the latest D1 close under the D1 SMA [`L1_TREND_SMA`].
pub(super) fn pull_l1(ctx: &Ctx<'_>, i: usize, subject: &Subject) -> Cell {
    const F: &str = "invalid_pull_l1_condition";
    let first = first_fill(subject, F)?;
    let lane = ctx.bars(subject, Timeframe::D1, "bars_d1")?;
    let d1 = bars_of(lane);
    let swings = detect_confirmed_swings(&d1, &pivot_params(PivotTimeframe::D1), None)
        .map_err(|_| unreadable("bars_d1"))?;
    let lows: Vec<_> = swings
        .iter()
        .filter(|confirmed| confirmed.swing.kind == SwingKind::Low)
        .collect();
    let [.., previous, last] = lows.as_slice() else {
        return Ok(Value::Bool(false));
    };
    if last.swing.price.raw() >= previous.swing.price.raw() {
        return Ok(Value::Bool(false));
    }
    match lane.get(last.confirmed_idx) {
        Some((_, confirmed_end)) if *confirmed_end > first => {}
        _ => return Ok(Value::Bool(false)),
    }
    let closes: Vec<Price> = d1.iter().map(Bar::close).collect();
    let average = match sma(&closes, L1_TREND_SMA) {
        Ok(Some(average)) => average,
        Ok(None) if closes.len() < L1_TREND_SMA => {
            return Err(warmup(F, closes.len(), L1_TREND_SMA));
        }
        Ok(None) => return Err(undefined(F, "average_not_finite")),
        Err(_) => return Err(unreadable("bars_d1")),
    };
    let Some(close) = d1.last().map(Bar::close) else {
        return Err(warmup(F, 0, L1_TREND_SMA));
    };
    let under = to_f64(close) < average;
    if under {
        ctx.memo.note_invalid(
            i,
            F,
            format!(
                "D1 lower low {} under {} confirmed after the fill; close {} under SMA{L1_TREND_SMA} {average:.4}",
                last.swing.price.raw(),
                previous.swing.price.raw(),
                close.raw()
            ),
        );
    }
    Ok(Value::Bool(under))
}

/// PB-PULL L2 (recorded only, while a leg is open — the definition's): the highest D1 high of the
/// last [`PULLBACK_WINDOW`] bars less the latest D1 close over [`L2_DEPTH_ATR_PPM`] D1 ATR.
pub(super) fn pull_l2(ctx: &Ctx<'_>, i: usize, subject: &Subject) -> Cell {
    const F: &str = "invalid_pull_l2_condition";
    let atr = ctx.number("atr_14", i)?;
    let d1 = ctx.bars(subject, Timeframe::D1, "bars_d1")?;
    let Some(from) = d1.len().checked_sub(PULLBACK_WINDOW) else {
        return Err(warmup(F, d1.len(), PULLBACK_WINDOW));
    };
    let tail = &d1[from..];
    let Some((last, _)) = tail.last() else {
        return Err(warmup(F, 0, PULLBACK_WINDOW));
    };
    let scale = last.close().scale();
    let atr = raw_at(atr, scale, F)?;
    if atr <= 0 {
        return Err(undefined(F, "atr_not_positive"));
    }
    let mut high = i64::MIN;
    for (bar, _) in tail {
        high = high.max(raw_at(bar.high(), scale, F)?);
    }
    let depth = i128::from(high) - i128::from(last.close().raw());
    let deep = depth * PPM > i128::from(atr) * i128::from(L2_DEPTH_ATR_PPM);
    if deep {
        ctx.memo.note_invalid(
            i,
            F,
            format!(
                "pullback {depth} under the high {high} over {} ATR ({atr})",
                L2_DEPTH_ATR_PPM as f64 / PPM as f64
            ),
        );
    }
    Ok(Value::Bool(deep))
}

/// PB-REV R2: [`R2_WINDOW_SESSIONS`] D1 bars ended after the fill and none closed over the range's
/// low (`E`).
pub(super) fn rev_r2(ctx: &Ctx<'_>, i: usize, subject: &Subject) -> Cell {
    const F: &str = "invalid_rev_r2_condition";
    let first = first_fill(subject, F)?;
    let Some(level) = subject.anchors.entry_e else {
        return Err(undefined(F, "no_level"));
    };
    let d1 = ctx.bars(subject, Timeframe::D1, "bars_d1")?;
    let window: Vec<&Bar> = d1
        .iter()
        .filter(|(_, end)| *end > first)
        .map(|(bar, _)| bar)
        .collect();
    if window.len() < R2_WINDOW_SESSIONS {
        return Err(warmup(F, window.len(), R2_WINDOW_SESSIONS));
    }
    let mut held = false;
    for bar in &window[..R2_WINDOW_SESSIONS] {
        held |= raw_at(bar.close(), level.scale(), F)? > level.raw();
    }
    if !held {
        let spring = subject
            .anchors
            .x
            .map_or_else(String::new, |x| format!("; spring low {}", x.raw()));
        ctx.memo.note_invalid(
            i,
            F,
            format!(
                "no close over the range low {} in {R2_WINDOW_SESSIONS} sessions after the fill{spring}",
                level.raw()
            ),
        );
    }
    Ok(Value::Bool(!held))
}

/// PB-MOM M2: the latest completed M15 bar since the fill closed under the session VWAP, the
/// session RVOL under [`M2_RVOL_MIN_PPM`].
pub(super) fn mom_m2(ctx: &Ctx<'_>, i: usize, subject: &Subject) -> Cell {
    const F: &str = "invalid_mom_m2_condition";
    let first = first_fill(subject, F)?;
    let vwap = ctx.number("vwap_turnover_session", i)?;
    let rvol = ctx.number("tick_rvol", i)?;
    let m15 = ctx.bars(subject, Timeframe::M15, "bars_m15")?;
    let Some((bar, _)) = m15.iter().rfind(|(bar, _)| bar.ts_ns() >= first) else {
        return Err(warmup(F, 0, 1));
    };
    let rvol_min = Fixed::new(M2_RVOL_MIN_PPM, 6).map_err(|_| undefined(F, "rvol_min"))?;
    let (Some(under_vwap), Some(quiet)) = (less(bar.close(), vwap), less(rvol, rvol_min)) else {
        return Err(undefined(F, "price_scale"));
    };
    if under_vwap && quiet {
        let entry_low = subject
            .anchors
            .entry_bar_low
            .map_or_else(String::new, |low| format!("; entry bar low {}", low.raw()));
        ctx.memo.note_invalid(
            i,
            F,
            format!(
                "M15 close {} under the session VWAP {:.4}, RVOL {:.4} under {}{entry_low}",
                bar.close().raw(),
                to_f64(vwap),
                to_f64(rvol),
                M2_RVOL_MIN_PPM as f64 / PPM as f64
            ),
        );
    }
    Ok(Value::Bool(under_vwap && quiet))
}

/// PB-EVT E2: the latest D1 bar ended after the fill closed under the gap's midpoint — the frozen
/// one (the anchor), else the column's value now.
pub(super) fn evt_e2(ctx: &Ctx<'_>, i: usize, subject: &Subject) -> Cell {
    const F: &str = "invalid_evt_e2_condition";
    let first = first_fill(subject, F)?;
    let mid = match subject.anchors.gap_mid {
        Some(mid) => mid,
        None => ctx.number("gap_midpoint", i)?,
    };
    let d1 = ctx.bars(subject, Timeframe::D1, "bars_d1")?;
    let Some((bar, _)) = d1.iter().rfind(|(_, end)| *end > first) else {
        return Err(warmup(F, 0, 1));
    };
    let close = raw_at(bar.close(), mid.scale(), F)?;
    if close < mid.raw() {
        ctx.memo.note_invalid(
            i,
            F,
            format!("D1 close {close} under the gap midpoint {}", mid.raw()),
        );
    }
    Ok(Value::Bool(close < mid.raw()))
}

/// PB-MOM's entry bar: the low of the completed M1 bar the first fill fell in (`ts ≤ first <
/// end`); the judgment layer freezes it at the first decision that holds it.
pub(super) fn fill_bar_low(ctx: &Ctx<'_>, _: usize, subject: &Subject) -> Cell {
    const F: &str = "fill_bar_low";
    let first = first_fill(subject, F)?;
    ctx.bars(subject, Timeframe::M1, "bars_m1")?
        .iter()
        .find(|(bar, end)| bar.ts_ns() <= first && first < *end)
        .map(|(bar, _)| Value::Number(bar.low()))
        .ok_or_else(|| undefined(F, "no_m1_bar_at_the_fill"))
}

/// PB-EVT's gap: of the last [`E2_GAP_LOOKBACK`] D1 bars ended at or before the fill, the latest
/// whose open is at least [`E2_GAP_OPEN_PPM`] of the prior close; its midpoint
/// `⌊(prior close + open) / 2⌋`. The judgment layer freezes it.
pub(super) fn gap_midpoint(ctx: &Ctx<'_>, _: usize, subject: &Subject) -> Cell {
    const F: &str = "gap_midpoint";
    let first = first_fill(subject, F)?;
    let before: Vec<&Bar> = ctx
        .bars(subject, Timeframe::D1, "bars_d1")?
        .iter()
        .filter(|(_, end)| *end <= first)
        .map(|(bar, _)| bar)
        .collect();
    let from = before.len().saturating_sub(E2_GAP_LOOKBACK + 1);
    before[from..]
        .windows(2)
        .rev()
        .find_map(|pair| {
            let (prior, day) = (pair[0], pair[1]);
            let prior_close = i128::from(prior.close().raw());
            let open = i128::from(day.open().raw());
            (prior_close > 0 && open * PPM >= prior_close * i128::from(E2_GAP_OPEN_PPM))
                .then(|| {
                    i64::try_from((prior_close + open).div_euclid(2))
                        .ok()
                        .filter(|raw| *raw > 0)
                        .and_then(|raw| Price::new(raw, day.close().scale()).ok())
                })
                .flatten()
        })
        .map(Value::Number)
        .ok_or_else(|| undefined(F, "no_gap_in_the_lookback"))
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use stock_domain::arrow_schema::Timeframe;
    use stock_domain::market::MarketId;
    use stock_domain::numeric::Fixed;
    use stock_domain::quality::Quality;
    use stock_strategy::eval::{Column, Kleene};

    use super::super::fixtures::{DAY, M15, bar, flat_days, lot, p, walk};
    use crate::anchors::{BreakoutBar, Subject, params};
    use crate::sources::HeldBar;
    use crate::{AsOf, FeatureLayer, SessionActivity, Sources};

    /// One subject's cell of each of `names`: `Ok(truth)` / `Ok(number)` or its cause.
    fn cells(
        sources: Sources,
        subject: Subject,
        names: &[&str],
        at: i64,
    ) -> Vec<Result<String, String>> {
        let (columns, causes) = FeatureLayer::new(sources)
            .subject_columns(names, &[subject], AsOf::at(at))
            .expect("supply");
        columns
            .iter()
            .map(|(name, column)| {
                let value = match column {
                    Column::Bool(words) => Kleene::<u64>::lane(words, 0).map(|t| t.to_string()),
                    Column::Number(values) => values[0].map(|v| v.raw().to_string()),
                    Column::Code(values) => values[0].clone(),
                };
                value.ok_or_else(|| causes[&(name.clone(), 0)].clone())
            })
            .collect()
    }

    fn truth(sources: Sources, subject: Subject, name: &str, at: i64) -> Result<bool, String> {
        cells(sources, subject, &[name], at)
            .remove(0)
            .map(|t| t == "true")
    }

    fn lanes(d1: &[HeldBar], m15: &[HeldBar]) -> Sources {
        let mut sources = Sources::default();
        sources.set_bars(MarketId::Kr, "000001", Timeframe::D1, d1.to_vec());
        sources.set_bars(MarketId::Kr, "000001", Timeframe::M15, m15.to_vec());
        sources
    }

    const NOW: i64 = 1_000 * DAY;

    /// PB-BRK B2: the breakout day (session 1) closes under the pivot with no close over pivot +
    /// 1 ATR; a follow-through close first: no.
    #[test]
    fn brk_b2_fires_without_follow_through() {
        let ts = 60 * DAY;
        let mut breakout = lot(0);
        breakout.anchors.pivot = Some(p(10_000));
        breakout.anchors.breakout_bar = Some(BreakoutBar {
            low: p(9_950),
            end_ns: ts + 3_600_000_000_000,
        });
        let mut d1 = flat_days(60, 10_000);
        d1.push((bar(ts, 10_050, 10_080, 9_950, 9_990, 1_000), ts + DAY));
        let name = "invalid_brk_b2_condition";
        assert_eq!(
            truth(lanes(&d1, &[]), breakout.clone(), name, NOW),
            Ok(true)
        );

        let mut d1 = flat_days(60, 10_000);
        d1.push((bar(ts, 10_050, 10_200, 10_040, 10_150, 1_000), ts + DAY));
        d1.push((
            bar(ts + DAY, 10_100, 10_100, 9_900, 9_950, 1_000),
            ts + 2 * DAY,
        ));
        assert_eq!(
            truth(lanes(&d1, &[]), breakout.clone(), name, NOW),
            Ok(false),
            "a follow-through close came first"
        );
        // Its ATR's cause rises: no D1 lane.
        assert_eq!(
            truth(Sources::default(), breakout, name, NOW),
            Err("INPUT_MISSING{input=bars_d1}".into())
        );
    }

    /// PB-RET P3: two M15 closes under 10,000 × (1 − 30 bp) = 9,970, X 9,800 unbroken; two bars
    /// whose lows pierce it but close over it are no close under it. No buffer stated: the
    /// package's input is missing.
    #[test]
    fn ret_p3_reads_closes_and_never_a_wick() {
        let mut ret = lot(0);
        ret.anchors.entry_e = Some(p(10_000));
        ret.anchors.x = Some(p(9_800));
        ret.params = BTreeMap::from([(params::INVALIDATION_BUFFER_BPS, 30)]);
        let m15 = [
            (bar(0, 10_000, 10_010, 9_950, 9_960, 10), M15),
            (bar(M15, 9_960, 9_980, 9_940, 9_965, 10), 2 * M15),
        ];
        let name = "invalid_ret_p3_condition";
        assert_eq!(truth(lanes(&[], &m15), ret.clone(), name, NOW), Ok(true));
        let wicks = [
            (bar(0, 10_000, 10_010, 9_900, 9_990, 10), M15),
            (bar(M15, 9_990, 10_000, 9_850, 9_995, 10), 2 * M15),
        ];
        assert_eq!(truth(lanes(&[], &wicks), ret.clone(), name, NOW), Ok(false));
        assert_eq!(
            truth(lanes(&[], &m15), ret.clone(), name, M15),
            Err("FEATURE_WARMUP{feature=invalid_ret_p3_condition,have=1,need=2}".into())
        );
        ret.params.clear();
        assert_eq!(
            truth(lanes(&[], &m15), ret, name, NOW),
            Err("INPUT_MISSING{input=package}".into())
        );
    }

    /// PB-REV R2: three sessions after the fill, none closed over the range low 10,000; one close
    /// over it holds.
    #[test]
    fn rev_r2_fires_after_three_sessions_under_the_range_low() {
        let d1: Vec<HeldBar> = (1..=3)
            .map(|i| (bar(i * DAY, 9_950, 10_000, 9_900, 9_960, 10), (i + 1) * DAY))
            .collect();
        let mut rev = lot(DAY);
        rev.anchors.entry_e = Some(p(10_000));
        let name = "invalid_rev_r2_condition";
        assert_eq!(truth(lanes(&d1, &[]), rev.clone(), name, NOW), Ok(true));
        let mut held = d1.clone();
        held[1].0 = bar(2 * DAY, 9_950, 10_100, 9_900, 10_050, 10);
        assert_eq!(truth(lanes(&held, &[]), rev, name, NOW), Ok(false));
    }

    /// PB-MOM M2: the M15 close 10,040 under the VWAP 10,050 with RVOL 0.8; RVOL 1.2 holds.
    #[test]
    fn mom_m2_fires_under_the_vwap_on_a_quiet_session() {
        let m15 = [(bar(0, 10_060, 10_070, 10_030, 10_040, 10), M15)];
        let session = |rvol: i64| {
            let mut sources = lanes(&[], &m15);
            sources.set_session_activity(
                MarketId::Kr,
                "000001",
                SessionActivity {
                    quality: Quality::Healthy,
                    turnover: Some(Fixed::new(1_005_000, 0).expect("turnover")),
                    volume: Some(Fixed::new(100, 0).expect("volume")),
                    tick_rvol: Some(Fixed::new(rvol, 4).expect("rvol")),
                    observed_ns: 0,
                },
            );
            sources
        };
        let name = "invalid_mom_m2_condition";
        assert_eq!(truth(session(8_000), lot(0), name, NOW), Ok(true));
        assert_eq!(truth(session(12_000), lot(0), name, NOW), Ok(false));
    }

    /// PB-EVT E2: the gap day opened 11,000 over the prior close 10,000 (≥ 1.10): midpoint 10,500;
    /// a D1 close 10,400 after the fill is under it — from the column before it is frozen and
    /// from the anchor after.
    #[test]
    fn evt_e2_reads_the_gap_midpoint() {
        let mut d1 = flat_days(5, 10_000);
        d1.push((bar(5 * DAY, 11_000, 11_500, 10_900, 11_400, 10), 6 * DAY));
        d1.push((bar(6 * DAY, 11_000, 11_000, 10_300, 10_400, 10), 7 * DAY));
        let evt = lot(6 * DAY);
        assert_eq!(
            cells(
                lanes(&d1, &[]),
                evt.clone(),
                &["gap_midpoint", "invalid_evt_e2_condition"],
                NOW
            ),
            [Ok("10500".to_owned()), Ok("true".to_owned())]
        );
        let mut frozen = evt;
        frozen.anchors.gap_mid = Some(p(10_300));
        assert_eq!(
            truth(lanes(&d1, &[]), frozen, "invalid_evt_e2_condition", NOW),
            Ok(false)
        );
    }

    /// A condition that holds notes the host's `Verdict.detail` for the decision record; one that
    /// does not notes nothing. R2's spring low is the anchor's `X`, left out without it.
    #[test]
    fn a_condition_that_holds_notes_the_hosts_detail() {
        let mut d1 = flat_days(5, 10_000);
        d1.push((bar(5 * DAY, 11_000, 11_500, 10_900, 11_400, 10), 6 * DAY));
        d1.push((bar(6 * DAY, 11_000, 11_000, 10_300, 10_400, 10), 7 * DAY));
        let names = ["invalid_evt_e2_condition", "invalid_rev_r2_condition"];
        let mut rev = lot(0);
        rev.anchors.entry_e = Some(p(12_000));
        let supply = FeatureLayer::new(lanes(&d1, &[]))
            .supply(&names, &[lot(6 * DAY), rev.clone()], AsOf::at(NOW))
            .expect("supply");
        let e2 = &supply.explanation(0).expect("E2 held").invalid;
        assert_eq!(
            e2.get("invalid_evt_e2_condition").map(String::as_str),
            Some("D1 close 10400 under the gap midpoint 10500")
        );
        let r2 = &supply.explanation(1).expect("R2 held").invalid;
        assert_eq!(
            r2.get("invalid_rev_r2_condition"),
            Some(&format!(
                "no close over the range low 12000 in {} sessions after the fill",
                super::R2_WINDOW_SESSIONS
            ))
        );
        rev.anchors.x = Some(p(9_500));
        rev.anchors.entry_e = Some(p(9_000));
        let held = FeatureLayer::new(lanes(&d1, &[]))
            .supply(&names[1..], &[rev], AsOf::at(NOW))
            .expect("supply");
        assert!(held.explanation(0).is_none(), "R2 does not hold: no note");
    }

    /// PB-PULL L2: 10,010 − 9,650 = 360 over 3 ATR (ATR 47); flat days are no pullback. The open
    /// legs are the definition's.
    #[test]
    fn pull_l2_measures_the_pullback_in_atr() {
        let mut d1 = flat_days(20, 10_000);
        d1.push((bar(20 * DAY, 10_000, 10_000, 9_600, 9_650, 10), 21 * DAY));
        let name = "invalid_pull_l2_condition";
        assert_eq!(truth(lanes(&d1, &[]), lot(0), name, NOW), Ok(true));
        assert_eq!(
            truth(lanes(&flat_days(21, 10_000), &[]), lot(0), name, NOW),
            Ok(false)
        );
    }

    /// PB-PULL L1: lows 8,975 then 8,475 (a lower low) confirmed after the fill (at the 8,500
    /// close's bar), the last close 9,300 under the SMA50 (9,767); filled after the
    /// confirmation: no.
    #[test]
    fn pull_l1_needs_a_lower_low_confirmed_after_the_fill_under_the_average() {
        let d1 = walk(
            10_000,
            &[
                (10_000, 29),
                (11_000, 10),
                (9_000, 10),
                (10_500, 10),
                (8_500, 10),
                (9_300, 8),
            ],
            |_| 1_000,
        );
        let low_bar = d1
            .iter()
            .position(|(bar, _)| bar.close().raw() == 8_500)
            .expect("the 8,500 close");
        let name = "invalid_pull_l1_condition";
        assert_eq!(
            truth(lanes(&d1, &[]), lot(d1[low_bar].1), name, NOW),
            Ok(true)
        );
        let last = d1.last().expect("a bar").1;
        assert_eq!(
            truth(lanes(&d1, &[]), lot(last), name, NOW),
            Ok(false),
            "the lower low was confirmed before the fill"
        );
    }

    /// PB-BRK-PB / PB-RET P2: a confirmed D1 high at 11,000 after 55 sessions of 1,000 shares, the
    /// pullback after it on 3,000 — the ratio 3.0 over 1.5; on 1,200 (1.2) no. One reading, two
    /// columns.
    #[test]
    fn p2_reads_a_heavy_pullback() {
        let heavy = walk(10_000, &[(10_000, 55), (11_000, 10), (10_400, 5)], |i| {
            if i >= 65 { 3_000 } else { 1_000 }
        });
        let names = ["invalid_brkpb_p2_condition", "invalid_ret_p2_condition"];
        let both = |d1: &[HeldBar]| cells(lanes(d1, &[]), lot(0), &names, NOW);
        assert_eq!(both(&heavy), [Ok("true".to_owned()), Ok("true".to_owned())]);
        let light = walk(10_000, &[(10_000, 55), (11_000, 10), (10_400, 5)], |i| {
            if i >= 65 { 1_200 } else { 1_000 }
        });
        assert_eq!(
            both(&light),
            [Ok("false".to_owned()), Ok("false".to_owned())]
        );
    }

    /// PB-MOM's entry bar is the M1 bar the fill fell in; none holds a later fill yet.
    #[test]
    fn the_fill_bar_holds_the_fill() {
        let minute = 60_000_000_000;
        let mut sources = Sources::default();
        sources.set_bars(
            MarketId::Kr,
            "000001",
            Timeframe::M1,
            vec![
                (bar(0, 100, 105, 99, 104, 1), minute),
                (bar(minute, 104, 110, 103, 109, 1), 2 * minute),
            ],
        );
        let low = |first: i64| cells(sources.clone(), lot(first), &["fill_bar_low"], NOW).remove(0);
        assert_eq!(low(minute + 5), Ok("103".to_owned()));
        assert_eq!(
            low(3 * minute),
            Err("FEATURE_UNDEFINED{feature=fill_bar_low,why=no_m1_bar_at_the_fill}".into())
        );
    }
}
