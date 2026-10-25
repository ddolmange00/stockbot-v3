//! A held playbook lot's management values (what the pm table's rows read — the playbook raises
//! and adds run only through them since de 7096f6efc; the runner's `ladder_facts` reads,
//! `stock_strategy::playbook::pm`), each over the bars since the lot's first fill (a bar begun at
//! or after it):
//!
//! * the trail lane — the lot's PM variant's trail timeframe (`pm::params`): PB-MOM's M3 in its
//!   first session, then its after-close one; the others M15. M15 is the M15 lane; M3 is the M1
//!   lane rolled from each session's open ([`rolled_m1`]);
//! * `trail_close` — its last completed close since the fill;
//! * `trail_high_before_last` — the highest high of its bars since the fill before the last
//!   (PM-MOM's new-high add: the last close over it);
//! * `trail_swing_low` — its last confirmed fractal low (`pivot_bars` each side) whose bar began
//!   since the fill, the pivots read over the whole lane;
//! * `pullback_high` — the highest high of the last [`PULLBACK_WINDOW`] completed D1 bars ending
//!   at or before the fill (fewer when the lane holds fewer: the pullback the lot bought into);
//! * `pullback_high_broken` — PM-PULL's add: the last trail close since the fill over the
//!   pullback high and the one before it (since the fill) not — the break, once; a lone bar since
//!   the fill breaks on its close alone;
//! * `brk_pb_reclaim` — PM-BRK's add: after the fill, the first M5 bar ([`rolled_m1`]) whose low
//!   reached the breakout band's top (`pivot + ⌊ATR × BRK_PB_BAND_ATR⌋`) starts the pullback; the
//!   M5 reclaim over the band's floor (`pivot − the same`, less the `X` buffer) confirmed on the
//!   latest bar;
//! * `breakout_failed` — PB-BRK's failed breakout (`confirm::failed_breakout`) over the completed
//!   M15 bars begun at or after the frozen breakout bar's end, the `X` buffer;
//! * `m15_close` — the latest completed M15 bar's close;
//! * `session_structure_low_m3` — PB-MOM's structure low of its first session (A10, the host's
//!   `mom_day_low`; STR-32 §2 "마감 뒤에는 그날 구조 저점을 H 로 하는 스윙 관리"): once that session
//!   ended, the latest confirmed M3 fractal low (`pivot_bars` each side) of its M1 lane rolled to
//!   M3 ([`rolled_m1`], buckets begun at or after the fill, that session's), else its lowest M3
//!   low; a session with no M1 bar since the fill is the tag's `MOM_DAY_LOW` unjudged note
//!   (`INPUT_MISSING{bars_m1}`). The freeze and the playbook it applies to are the judgment
//!   layer's;
//! * `pullback_since_last_add_or_tp1` — FLOW-1018 §1-7's pyramid guard 2 ('눌림-재돌파'): on the
//!   trail lane, a confirmed fractal low (`pivot_bars` each side) whose bar began at or after
//!   `SubjectAnchors::pyramid_since_ns` (the TP1 guard set, or the latest add's fill after it) and
//!   that is higher than the confirmed low before it — one higher low since; no anchor yet is
//!   undefined (`no_pyramid_anchor`): the add rows read it as not there;
//! * `wide_up_bars_3` — FLOW-1018 §1-7's overheat (`b6_heat`): the last [`WIDE_UP_BARS`]
//!   completed D1 bars each wide (`high − low ≥` [`WIDE_RANGE_ATR_PPM`] × the D1 ATR14) and
//!   closed in their range's top quarter [U];
//! * `pullback_low_d1` — FIX-1025 H6's pyramid (정민님 O16 "추세 유지될 거 같고 약간 눌림이 발생했고
//!   그 눌림이 저점 같을 때 확인되면 불타기"): over the completed D1 bars ending after
//!   `SubjectAnchors::pullback_from_ns` (the lot's latest add taken, else its first fill), the
//!   lowest low (the latest of equals) after their highest high (the latest of equals), when it
//!   lies at least [`PULLBACK_DEPTH_ATR_PPM`] of the D1 ATR14 under it; no bar after the high, or
//!   a shallower dip, is undefined (`no_pullback`); no bar since is a warmup;
//! * `pullback_low_confirmed` — that low confirmed on the latest completed D1 bar, once: the first
//!   bar after the low that closes up (over its open) and over its previous bar's high is the
//!   latest; or the low's own bar is the latest and a lower-wick rebound — closing up, its lower
//!   wick at least half its range — off a line it reached and closed over (the entry's `E`, a
//!   breakout's pivot, else the D1 EMA20). No pullback is false.
//!
//! The lot's playbook is the host's (`SubjectAnchors::playbook`, the runner's `lot_playbook`).

use std::collections::HashMap;

use stock_data::bar::Bar;
use stock_data::calendar::session::{local_datetime, market_tz};
use stock_data::confirm::{self, Decision};
use stock_data::resample::minute_buckets;
use stock_data::structure::SwingKind;
use stock_data::structure::market_structure::fractal_pivots;
use stock_domain::arrow_schema::Timeframe;
use stock_domain::numeric::Price;
use stock_domain::quality::Quality;
use stock_strategy::lifecycle::BRK_PB_BAND_ATR_PPM;
use stock_strategy::playbook::pm;

use super::invalid::PULLBACK_WINDOW;

/// FLOW-1018 §1-7: how many completed D1 bars `wide_up_bars_3` reads.
pub const WIDE_UP_BARS: usize = 3;

/// FLOW-1018 §1-7: a wide bar's range against the D1 ATR14, ppm: `1.5·ATR` [U].
pub const WIDE_RANGE_ATR_PPM: i128 = 1_500_000;

/// FIX-1025 H6 (정민님 O16): a pyramid pullback's depth under its high, ppm of the D1 ATR14:
/// `0.75·ATR` (`pullback_low_d1`).
pub const PULLBACK_DEPTH_ATR_PPM: i128 = 750_000;
use super::{Cell, Ctx, Value, input_state, less, missing, raw_at, undefined, unreadable, warmup};
use crate::anchors::{Subject, params};

/// The M1 lane rolled into `minutes`-wide buckets (lead 6e V7 2026-10-14,
/// `stock_data::resample::minute_buckets`): each regular session's minutes from its open
/// (`Sources::set_sessions`; the lane holds the regular session's minutes only), only the buckets
/// ended by the instant. A minute without a bar is read by its session's receipt
/// (`Sources::set_m1_received_through`, by the session's local date — lead 6e decision):
///
/// * with a receipt, a minute missing before it traded nothing, so its bucket stands of the
///   minutes there are; a bucket ended by now past it is not known yet — `INPUT_STALE{m1_lane}`
///   from that session's receipt, never a bucket of part of its minutes. That holds for every
///   session the reader reads from `from_ns` (the lot's first fill) on — yesterday's the collector
///   left part-way as much as today's; a session ended by `from_ns` is the reader's left context
///   only (a pivot's bars before the fill) and stands of the buckets its receipt covers, the rest
///   left out as the tag leaves out a bucket missing a minute — a gap there never turns today's
///   trail unknown;
/// * a session without one (a day before the collector wrote its coverage, the replay), the
///   tag's rule (`roll_minutes`): a bucket missing a minute is left out.
pub(crate) fn rolled_m1(
    ctx: &Ctx<'_>,
    subject: &Subject,
    minutes: u32,
    from_ns: i64,
) -> Result<Vec<Bar>, String> {
    let m1 = ctx.bars(subject, Timeframe::M1, "bars_m1")?;
    let tz = market_tz(subject.market);
    let sessions = ctx
        .sources
        .sessions(subject.market)
        .ok_or_else(|| missing("sessions"))?;
    let width = i64::from(minutes) * 60_000_000_000;
    let whole = usize::try_from(minutes).unwrap_or(usize::MAX);
    let mut out = Vec::new();
    for &(open, end) in sessions {
        if open >= ctx.as_of {
            break;
        }
        let received = ctx.sources.m1_received_through(
            subject.market,
            &subject.instrument,
            local_datetime(open, tz).date_naive(),
        );
        let through = received.map_or(ctx.as_of, |received| received.min(ctx.as_of));
        if let Some(received) = received.filter(|_| end > from_ns) {
            let ended = open + (ctx.as_of.min(end) - open) / width * width;
            if ended > open && ended > received {
                return Err(
                    input_state("m1_lane", Quality::Stale, subject.market, received)
                        .unwrap_or_else(|| missing("m1_lane")),
                );
            }
        }
        let members: Vec<Bar> = m1
            .iter()
            .map(|(bar, _)| *bar)
            .filter(|bar| bar.ts_ns() >= open && bar.ts_ns() < end)
            .collect();
        let buckets = minute_buckets(&members, width, open, through.min(end))
            .map_err(|_| unreadable("bars_m1"))?;
        if received.is_some() {
            out.extend(buckets);
            continue;
        }
        let mut held: HashMap<i64, usize> = HashMap::new();
        for bar in &members {
            *held
                .entry(open + (bar.ts_ns() - open) / width * width)
                .or_default() += 1;
        }
        out.extend(
            buckets
                .into_iter()
                .filter(|bucket| held.get(&bucket.ts_ns()) == Some(&whole)),
        );
    }
    Ok(out)
}

/// The lot's first fill, or why the column has nothing to start from.
fn first_fill(subject: &Subject, feature: &str) -> Result<i64, String> {
    subject
        .anchors
        .first_fill_ns
        .ok_or_else(|| undefined(feature, "no_fill"))
}

/// The completed bars of a `minutes` lane: M15 the M15 lane, else the M1 lane rolled
/// ([`rolled_m1`]) for a reader from the lot's first fill `first`.
fn minute_lane(
    ctx: &Ctx<'_>,
    subject: &Subject,
    minutes: u32,
    first: i64,
) -> Result<Vec<Bar>, String> {
    let bars = |timeframe: Timeframe, input: &str| -> Result<Vec<Bar>, String> {
        Ok(ctx
            .bars(subject, timeframe, input)?
            .iter()
            .map(|(bar, _)| *bar)
            .collect())
    };
    if minutes == 15 {
        bars(Timeframe::M15, "bars_m15")
    } else {
        rolled_m1(ctx, subject, minutes, first)
    }
}

/// The lot's trail lane (module doc) and its first fill.
fn trail(ctx: &Ctx<'_>, subject: &Subject, feature: &str) -> Result<(Vec<Bar>, i64), String> {
    let first = first_fill(subject, feature)?;
    let playbook = subject
        .anchors
        .playbook
        .ok_or_else(|| undefined(feature, "no_playbook"))?;
    let params = pm::params(pm::variant_of(playbook));
    let tz = market_tz(subject.market);
    let day = |at: i64| local_datetime(at, tz).date_naive();
    let timeframe = match params.after_close {
        Some(after) if day(ctx.as_of) > day(first) => after.trail_tf,
        _ => params.trail_tf,
    };
    Ok((
        minute_lane(ctx, subject, timeframe.minutes(), first)?,
        first,
    ))
}

/// The trail bars begun at or after the first fill.
fn since(trail: &[Bar], first: i64) -> &[Bar] {
    &trail[trail.partition_point(|bar| bar.ts_ns() < first)..]
}

/// `price` as `feature`'s value, on the instrument's price scale.
fn at_scale(price: Price, subject: &Subject, feature: &str) -> Cell {
    price
        .normalize_to(subject.market.price_scale())
        .map(Value::Number)
        .map_err(|_| undefined(feature, "price_scale"))
}

/// `trail_close` (module doc).
pub(super) fn trail_close(ctx: &Ctx<'_>, _: usize, subject: &Subject) -> Cell {
    const F: &str = "trail_close";
    let (trail, first) = trail(ctx, subject, F)?;
    let last = since(&trail, first).last().ok_or_else(|| warmup(F, 0, 1))?;
    at_scale(last.close(), subject, F)
}

/// `trail_high_before_last` (module doc).
pub(super) fn trail_high_before_last(ctx: &Ctx<'_>, _: usize, subject: &Subject) -> Cell {
    const F: &str = "trail_high_before_last";
    let (trail, first) = trail(ctx, subject, F)?;
    let held = since(&trail, first);
    let earlier = held.split_last().map_or(&[][..], |(_, earlier)| earlier);
    let high = earlier
        .iter()
        .map(Bar::high)
        .max_by_key(|price| price.raw())
        .ok_or_else(|| warmup(F, held.len(), 2))?;
    at_scale(high, subject, F)
}

/// The ladder's pivot bars (`params::PIVOT_BARS`).
fn pivot_bars(subject: &Subject, feature: &str) -> Result<usize, String> {
    let pivot_bars = subject
        .params
        .get(params::PIVOT_BARS)
        .copied()
        .ok_or_else(|| missing("package"))?;
    usize::try_from(pivot_bars).map_err(|_| undefined(feature, "param_out_of_range"))
}

/// `pullback_since_last_add_or_tp1` (module doc).
pub(super) fn pullback_since_last_add_or_tp1(ctx: &Ctx<'_>, _: usize, subject: &Subject) -> Cell {
    const F: &str = "pullback_since_last_add_or_tp1";
    let since = subject
        .anchors
        .pyramid_since_ns
        .ok_or_else(|| undefined(F, "no_pyramid_anchor"))?;
    let pivot_bars = pivot_bars(subject, F)?;
    let (trail, _) = trail(ctx, subject, F)?;
    let lows: Vec<(i64, i64)> = fractal_pivots(&trail, pivot_bars)
        .into_iter()
        .filter(|pivot| pivot.kind == SwingKind::Low)
        .map(|pivot| (trail[pivot.idx].ts_ns(), pivot.price.raw()))
        .collect();
    let higher = lows
        .windows(2)
        .any(|pair| pair[1].0 >= since && pair[1].1 > pair[0].1);
    Ok(Value::Bool(higher))
}

/// `wide_up_bars_3` (module doc).
pub(super) fn wide_up_bars_3(ctx: &Ctx<'_>, i: usize, subject: &Subject) -> Cell {
    const F: &str = "wide_up_bars_3";
    let daily = ctx.bars(subject, Timeframe::D1, "bars_d1")?;
    if daily.len() < WIDE_UP_BARS {
        return Err(warmup(F, daily.len(), WIDE_UP_BARS));
    }
    let last = &daily[daily.len() - WIDE_UP_BARS..];
    let scale = last[0].0.high().scale();
    let atr = i128::from(raw_at(ctx.number("atr_14", i)?, scale, F)?);
    let mut wide = true;
    for (bar, _) in last {
        let [high, low, close] = [bar.high(), bar.low(), bar.close()]
            .map(|price| raw_at(price, scale, F).map(i128::from));
        let (high, low, close) = (high?, low?, close?);
        let range = high - low;
        wide &= range * 1_000_000 >= atr * WIDE_RANGE_ATR_PPM && (close - low) * 4 >= range * 3;
    }
    Ok(Value::Bool(wide))
}

/// `trail_swing_low` (module doc).
pub(super) fn trail_swing_low(ctx: &Ctx<'_>, _: usize, subject: &Subject) -> Cell {
    const F: &str = "trail_swing_low";
    let pivot_bars = pivot_bars(subject, F)?;
    let (trail, first) = trail(ctx, subject, F)?;
    let low = fractal_pivots(&trail, pivot_bars)
        .into_iter()
        .rfind(|pivot| pivot.kind == SwingKind::Low && trail[pivot.idx].ts_ns() >= first)
        .map(|pivot| pivot.price)
        .ok_or_else(|| undefined(F, "no_confirmed_low_since_fill"))?;
    at_scale(low, subject, F)
}

/// The pullback the lot bought into: the highest high of the last [`PULLBACK_WINDOW`] completed
/// D1 bars ending at or before the first fill.
fn pullback(ctx: &Ctx<'_>, subject: &Subject, first: i64, feature: &str) -> Result<Price, String> {
    let d1 = ctx.bars(subject, Timeframe::D1, "bars_d1")?;
    let before = &d1[..d1.partition_point(|(_, end)| *end <= first)];
    before[before.len().saturating_sub(PULLBACK_WINDOW)..]
        .iter()
        .map(|(bar, _)| bar.high())
        .max_by_key(|price| price.raw())
        .ok_or_else(|| warmup(feature, 0, 1))
}

/// `pullback_high` (module doc).
pub(super) fn pullback_high(ctx: &Ctx<'_>, _: usize, subject: &Subject) -> Cell {
    const F: &str = "pullback_high";
    let first = first_fill(subject, F)?;
    at_scale(pullback(ctx, subject, first, F)?, subject, F)
}

/// `pullback_high_broken` (module doc).
pub(super) fn pullback_high_broken(ctx: &Ctx<'_>, _: usize, subject: &Subject) -> Cell {
    const F: &str = "pullback_high_broken";
    let (trail, first) = trail(ctx, subject, F)?;
    let high = pullback(ctx, subject, first, F)?;
    let over = |bar: &Bar| less(high, bar.close()).ok_or_else(|| undefined(F, "price_scale"));
    Ok(Value::Bool(match since(&trail, first) {
        [.., previous, last] => over(last)? && !over(previous)?,
        [last] => over(last)?,
        [] => false,
    }))
}

/// `brk_pb_reclaim` (module doc).
pub(super) fn brk_pb_reclaim(ctx: &Ctx<'_>, i: usize, subject: &Subject) -> Cell {
    const F: &str = "brk_pb_reclaim";
    let first = first_fill(subject, F)?;
    let pivot = subject
        .anchors
        .pivot
        .ok_or_else(|| undefined(F, "no_pivot"))?;
    let buffer_bp = subject
        .params
        .get(params::INVALIDATION_BUFFER_BPS)
        .copied()
        .ok_or_else(|| missing("package"))?;
    let buffer_bp = u32::try_from(buffer_bp).map_err(|_| undefined(F, "param_out_of_range"))?;
    let atr = raw_at(ctx.number("atr_14", i)?, pivot.scale(), F)?;
    let half = i128::from(atr) * i128::from(BRK_PB_BAND_ATR_PPM) / 1_000_000;
    let touch = i128::from(pivot.raw()) + half;
    let band_low = i64::try_from(i128::from(pivot.raw()) - half)
        .ok()
        .and_then(|raw| Price::new(raw, pivot.scale()).ok())
        .ok_or_else(|| undefined(F, "band_out_of_range"))?;
    let m5 = minute_lane(ctx, subject, 5, first)?;
    let held = since(&m5, first);
    let Some(at) = held.iter().position(|bar| {
        raw_at(bar.low(), pivot.scale(), F).is_ok_and(|low| i128::from(low) <= touch)
    }) else {
        return Ok(Value::Bool(false));
    };
    match confirm::reclaim(&held[at..], band_low, buffer_bp) {
        Ok(Decision::Confirmed(verdict)) => Ok(Value::Bool(at + verdict.index + 1 == held.len())),
        Ok(Decision::Invalidated(_) | Decision::NotYet | Decision::Unknown(_)) => {
            Ok(Value::Bool(false))
        }
        Err(_) => Err(undefined(F, "reclaim_refused")),
    }
}

/// `breakout_failed` (module doc).
pub(super) fn breakout_failed(ctx: &Ctx<'_>, _: usize, subject: &Subject) -> Cell {
    const F: &str = "breakout_failed";
    let (Some(pivot), Some(breakout)) = (subject.anchors.pivot, subject.anchors.breakout_bar)
    else {
        return Err(undefined(F, "no_breakout_bar"));
    };
    let buffer_bp = subject
        .params
        .get(params::INVALIDATION_BUFFER_BPS)
        .copied()
        .ok_or_else(|| missing("package"))?;
    let buffer_bp = u32::try_from(buffer_bp).map_err(|_| undefined(F, "param_out_of_range"))?;
    let after: Vec<Bar> = ctx
        .bars(subject, Timeframe::M15, "bars_m15")?
        .iter()
        .map(|(bar, _)| *bar)
        .filter(|bar| bar.ts_ns() >= breakout.end_ns)
        .collect();
    match confirm::failed_breakout(&after, pivot, buffer_bp, breakout.low) {
        Ok(Decision::Confirmed(_)) => Ok(Value::Bool(true)),
        Ok(Decision::Invalidated(_) | Decision::NotYet) => Ok(Value::Bool(false)),
        Ok(Decision::Unknown(confirm::Unknown::NoBars)) => Err(warmup(F, 0, 1)),
        Ok(Decision::Unknown(_)) => Err(undefined(F, "bars_cannot_decide")),
        Err(_) => Err(undefined(F, "failed_breakout_refused")),
    }
}

/// `m15_close` (module doc).
pub(super) fn m15_close(ctx: &Ctx<'_>, _: usize, subject: &Subject) -> Cell {
    const F: &str = "m15_close";
    let (bar, _) = ctx
        .bars(subject, Timeframe::M15, "bars_m15")?
        .last()
        .ok_or_else(|| warmup(F, 0, 1))?;
    at_scale(bar.close(), subject, F)
}

/// FIX-1025 H6: the D1 pullback since the lot's latest add, else its first fill (module doc,
/// `pullback_low_d1`) — the bars since, their raw prices' scale and the low's index; `None`
/// when no bar follows the highest high or the dip is shallower than
/// [`PULLBACK_DEPTH_ATR_PPM`] of the D1 ATR14.
fn d1_pullback(
    ctx: &Ctx<'_>,
    i: usize,
    subject: &Subject,
    feature: &str,
) -> Result<Option<(Vec<Bar>, u8, usize)>, String> {
    let from = subject
        .anchors
        .pullback_from_ns
        .or(subject.anchors.first_fill_ns)
        .ok_or_else(|| undefined(feature, "no_fill"))?;
    let daily = ctx.bars(subject, Timeframe::D1, "bars_d1")?;
    let bars: Vec<Bar> = daily[daily.partition_point(|(_, end)| *end <= from)..]
        .iter()
        .map(|(bar, _)| *bar)
        .collect();
    let Some(first) = bars.first() else {
        return Err(warmup(feature, 0, 1));
    };
    let scale = first.high().scale();
    let raw = |price: Price| raw_at(price, scale, feature).map(i128::from);
    let mut high = 0;
    for (k, bar) in bars.iter().enumerate() {
        if raw(bar.high())? >= raw(bars[high].high())? {
            high = k;
        }
    }
    let mut low: Option<usize> = None;
    for (k, bar) in bars.iter().enumerate().skip(high + 1) {
        let below = match low {
            Some(at) => raw(bar.low())? <= raw(bars[at].low())?,
            None => true,
        };
        if below {
            low = Some(k);
        }
    }
    let Some(low) = low else {
        return Ok(None);
    };
    let atr = i128::from(raw_at(ctx.number("atr_14", i)?, scale, feature)?);
    let depth = raw(bars[high].high())? - raw(bars[low].low())?;
    if depth * 1_000_000 < atr * PULLBACK_DEPTH_ATR_PPM {
        return Ok(None);
    }
    Ok(Some((bars, scale, low)))
}

/// `pullback_low_d1` (module doc).
pub(super) fn pullback_low_d1(ctx: &Ctx<'_>, i: usize, subject: &Subject) -> Cell {
    const F: &str = "pullback_low_d1";
    let (bars, _, low) =
        d1_pullback(ctx, i, subject, F)?.ok_or_else(|| undefined(F, "no_pullback"))?;
    at_scale(bars[low].low(), subject, F)
}

/// `pullback_low_confirmed` (module doc).
pub(super) fn pullback_low_confirmed(ctx: &Ctx<'_>, i: usize, subject: &Subject) -> Cell {
    const F: &str = "pullback_low_confirmed";
    let Some((bars, scale, low)) = d1_pullback(ctx, i, subject, F)? else {
        return Ok(Value::Bool(false));
    };
    let raw = |price: Price| raw_at(price, scale, F).map(i128::from);
    let last = bars.len() - 1;
    if low < last {
        // The first up bar over its previous bar's high since the low: the latest, once.
        for (k, pair) in bars.windows(2).enumerate().skip(low) {
            let (previous, bar) = (&pair[0], &pair[1]);
            if raw(bar.close())? > raw(bar.open())? && raw(bar.close())? > raw(previous.high())? {
                return Ok(Value::Bool(k + 1 == last));
            }
        }
        return Ok(Value::Bool(false));
    }
    // The low's own bar is the latest: a lower-wick rebound off a line it closed over.
    let bar = &bars[last];
    let (open, high, low, close) = (
        raw(bar.open())?,
        raw(bar.high())?,
        raw(bar.low())?,
        raw(bar.close())?,
    );
    if close <= open || (open.min(close) - low) * 2 < high - low {
        return Ok(Value::Bool(false));
    }
    let touched = |line: i128| low <= line && line <= close;
    for line in [subject.anchors.entry_e, subject.anchors.pivot]
        .into_iter()
        .flatten()
    {
        if line.scale() == scale && touched(i128::from(line.raw())) {
            return Ok(Value::Bool(true));
        }
    }
    let ema20 = i128::from(raw_at(ctx.number("ema20_d1", i)?, scale, F)?);
    Ok(Value::Bool(touched(ema20)))
}

/// `session_structure_low_m3` (module doc).
pub(super) fn session_structure_low_m3(ctx: &Ctx<'_>, _: usize, subject: &Subject) -> Cell {
    const F: &str = "session_structure_low_m3";
    let first = first_fill(subject, F)?;
    let pivot_bars = subject
        .params
        .get(params::PIVOT_BARS)
        .copied()
        .ok_or_else(|| missing("package"))?;
    let pivot_bars = usize::try_from(pivot_bars).map_err(|_| undefined(F, "param_out_of_range"))?;
    let tz = market_tz(subject.market);
    let day = |at: i64| local_datetime(at, tz).date_naive();
    let first_day = day(first);
    if day(ctx.as_of) <= first_day {
        return Err(undefined(F, "first_session_not_ended"));
    }
    let in_session = |ts: i64| ts >= first && day(ts) == first_day;
    if !ctx
        .bars(subject, Timeframe::M1, "bars_m1")?
        .iter()
        .any(|(bar, _)| in_session(bar.ts_ns()))
    {
        return Err(missing("bars_m1"));
    }
    let m3: Vec<Bar> = rolled_m1(ctx, subject, 3, first)?
        .into_iter()
        .filter(|bucket| in_session(bucket.ts_ns()))
        .collect();
    let low = fractal_pivots(&m3, pivot_bars)
        .into_iter()
        .rfind(|pivot| pivot.kind == SwingKind::Low)
        .map(|pivot| pivot.price)
        .or_else(|| m3.iter().map(Bar::low).min_by_key(|low| low.raw()))
        .ok_or_else(|| warmup(F, 0, 1))?;
    at_scale(low, subject, F)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use chrono::NaiveDate;
    use stock_data::calendar::session::{local_datetime, market_tz};
    use stock_domain::arrow_schema::Timeframe;
    use stock_domain::market::MarketId;
    use stock_domain::numeric::Fixed;
    use stock_strategy::eval::{Column, Kleene};
    use stock_strategy::playbook::Playbook;

    use super::super::fixtures::{DAY, bar, flat_days, lot, p};
    use crate::anchors::{BreakoutBar, Subject, params};
    use crate::sources::HeldBar;
    use crate::{AsOf, FeatureLayer, Sources, Supply};

    const MIN: i64 = 60_000_000_000;

    /// A KR lot of `playbook` filled at `first`, pivot bars 1, buffer 50 bp.
    fn held(playbook: Playbook, first: i64) -> Subject {
        let mut subject = lot(first);
        subject.anchors.playbook = Some(playbook);
        subject.params = BTreeMap::from([
            (params::PIVOT_BARS, 1),
            (params::INVALIDATION_BUFFER_BPS, 50),
        ]);
        subject
    }

    /// `(open = close, high, low)` bars `width` apart from `start`.
    fn lane(start: i64, width: i64, bars: &[(i64, i64, i64)]) -> Vec<HeldBar> {
        bars.iter()
            .enumerate()
            .map(|(k, &(close, high, low))| {
                let ts = start + i64::try_from(k).expect("k") * width;
                (bar(ts, close, high, low, close, 100), ts + width)
            })
            .collect()
    }

    /// The KR local date of `at`, a session's receipt key.
    fn kr_day(at: i64) -> NaiveDate {
        local_datetime(at, market_tz(MarketId::Kr)).date_naive()
    }

    /// The KR regular sessions of `days` (390 minutes from each day's start), each of instrument
    /// `000001`'s received through `received` or its end, the earlier.
    fn market(sources: &mut Sources, days: std::ops::RangeInclusive<i64>, received: i64) {
        sources.set_sessions(
            MarketId::Kr,
            days.clone()
                .map(|d| (d * DAY, d * DAY + 390 * MIN))
                .collect(),
        );
        for d in days {
            let through = received.min(d * DAY + 390 * MIN);
            sources.set_m1_received_through(MarketId::Kr, "000001", kr_day(d * DAY), through);
        }
    }

    fn supply(sources: Sources, names: &[&str], subjects: &[Subject], at: i64) -> Supply {
        FeatureLayer::new(sources)
            .supply(names, subjects, AsOf::at(at))
            .expect("supply")
    }

    /// Column `name`'s cell of subject `i`: `raw` of a number, `0`/`1` of a truth, or its cause.
    fn cell(supply: &Supply, name: &str, i: usize) -> Result<i64, String> {
        let (_, column) = supply
            .columns
            .iter()
            .find(|(asked, _)| asked == name)
            .expect("asked");
        let value = match column {
            Column::Number(values) => values[i].map(Fixed::raw),
            Column::Bool(words) => Kleene::<u64>::lane(words, i).map(i64::from),
            Column::Code(_) => None,
        };
        value.ok_or_else(|| supply.causes[&(name.to_owned(), i)].clone())
    }

    /// V7 (lead 6e): a minute missing where the lane was received traded nothing — its bucket
    /// stands of the minutes there are; a bucket ended past what was received is not known yet;
    /// without a receipt, the tag's rule leaves a bucket missing a minute out.
    #[test]
    fn a_missing_minute_keeps_its_bucket_and_an_unreceived_one_is_stale() {
        let mut sources = Sources::default();
        let now = 10 * DAY + 6 * MIN;
        market(&mut sources, 10..=10, now);
        let m1 = [0, 1, 2, 4, 5]
            .iter()
            .map(|&k| {
                let close = 10_000 + k * 10;
                let ts = 10 * DAY + k * MIN;
                (bar(ts, close, close + 5, close - 5, close, 10), ts + MIN)
            })
            .collect();
        sources.set_bars(MarketId::Kr, "000001", Timeframe::M1, m1);
        let lot = [held(Playbook::Mom, 10 * DAY)];
        let names = ["trail_close", "trail_high_before_last"];
        let mut unreceived = Sources::default();
        unreceived.set_sessions(MarketId::Kr, vec![(10 * DAY, 10 * DAY + 390 * MIN)]);
        let lane = sources
            .bars(MarketId::Kr, "000001", Timeframe::M1)
            .expect("lane")
            .to_vec();
        unreceived.set_bars(MarketId::Kr, "000001", Timeframe::M1, lane);
        // Without a receipt the tag's rule: [3, 6) misses minute 3 and is left out.
        let tag = supply(unreceived, &names, &lot, now);
        assert_eq!(cell(&tag, "trail_close", 0), Ok(10_020));
        let received = supply(sources.clone(), &names, &lot, now);
        // [3, 6) is minutes 4 and 5: its close is minute 5's; [0, 3)'s high minute 2's.
        assert_eq!(cell(&received, "trail_close", 0), Ok(10_050));
        assert_eq!(cell(&received, "trail_high_before_last", 0), Ok(10_025));
        let behind_by = 10 * DAY + 4 * MIN;
        sources.set_m1_received_through(MarketId::Kr, "000001", kr_day(10 * DAY), behind_by);
        let behind = supply(sources, &names, &lot, now);
        assert_eq!(
            cell(&behind, "trail_close", 0),
            Err(format!("INPUT_STALE{{input=m1_lane,as_of={behind_by}}}"))
        );
    }

    /// The receipt is per session (lead 6e, de 5f61b39da): yesterday's session the collector
    /// left at minute 7 is not known past it for a lot that reads it (PM-BRK's M5 since a fill
    /// yesterday), though today's was received through now — one receipt for the lane would read
    /// yesterday's missing minutes as no trade. A session stated none is the tag's rule. For a lot
    /// filled today yesterday is left context only: its gap leaves its buckets out, today's
    /// trail stands.
    #[test]
    fn a_session_received_part_way_is_stale_past_its_own_receipt() {
        let first = 20 * DAY;
        let now = 21 * DAY + 10 * MIN;
        // Yesterday: three 5-minute buckets, each of five minutes (the breakout lot's test).
        let yesterday: Vec<HeldBar> = [
            (10_015, 10_030, 10_005),
            (10_040, 10_050, 10_020),
            (10_060, 10_070, 10_050),
        ]
        .iter()
        .enumerate()
        .flat_map(|(bucket, &(close, high, low))| {
            (0..5).map(move |k| {
                let ts = first + (i64::try_from(bucket).expect("bucket") * 5 + k) * MIN;
                (bar(ts, close, high, low, close, 10), ts + MIN)
            })
        })
        .collect();
        // Today: minutes 0–5, closes 11,000 + 10k.
        let today = (0..6).map(|k| {
            let close = 11_000 + k * 10;
            let ts = 21 * DAY + k * MIN;
            (bar(ts, close, close + 5, close - 5, close, 10), ts + MIN)
        });
        let mut sources = Sources::default();
        sources.set_sessions(
            MarketId::Kr,
            vec![
                (20 * DAY, 20 * DAY + 390 * MIN),
                (21 * DAY, 21 * DAY + 390 * MIN),
            ],
        );
        sources.set_bars(MarketId::Kr, "000001", Timeframe::D1, flat_days(20, 9_800));
        sources.set_bars(
            MarketId::Kr,
            "000001",
            Timeframe::M1,
            yesterday.into_iter().chain(today).collect(),
        );
        sources.set_m1_received_through(MarketId::Kr, "000001", kr_day(21 * DAY), now);
        let mut brk = held(Playbook::Brk, first);
        brk.anchors.pivot = Some(p(10_000));
        let mom = held(Playbook::Mom, 21 * DAY);
        let subjects = [brk, mom];
        let names = ["brk_pb_reclaim", "trail_close"];
        // Yesterday stated none: the tag's rule keeps its whole buckets; the reclaim confirmed on
        // yesterday's second bucket is not the latest.
        let tag = supply(sources.clone(), &names, &subjects, now);
        assert_eq!(cell(&tag, "brk_pb_reclaim", 0), Ok(0));
        assert_eq!(cell(&tag, "trail_close", 1), Ok(11_050));
        let part_way = 20 * DAY + 7 * MIN;
        sources.set_m1_received_through(MarketId::Kr, "000001", kr_day(20 * DAY), part_way);
        let stale = supply(sources, &names, &subjects, now);
        assert_eq!(
            cell(&stale, "brk_pb_reclaim", 0),
            Err(format!("INPUT_STALE{{input=m1_lane,as_of={part_way}}}"))
        );
        assert_eq!(cell(&stale, "trail_close", 1), Ok(11_050));
    }

    /// PB-MOM's day structure low (A10): once the first session ended, the latest confirmed M3
    /// fractal low of its M1 lane since the fill (k = 1: 1,003, not the lowest 1,000); none while
    /// that session is open; a first session with no M1 bar since the fill says so.
    #[test]
    fn the_day_structure_low_is_the_first_sessions_latest_m3_swing_low() {
        let first = 10 * DAY;
        let mut sources = Sources::default();
        market(&mut sources, 10..=11, 12 * DAY);
        let m1: Vec<HeldBar> = [1_010, 1_000, 1_006, 1_003, 1_008]
            .iter()
            .enumerate()
            .flat_map(|(bucket, &low)| {
                (0..3).map(move |k| {
                    let ts = first + (i64::try_from(bucket).expect("bucket") * 3 + k) * MIN;
                    (bar(ts, low + 5, low + 10, low, low + 5, 10), ts + MIN)
                })
            })
            .collect();
        sources.set_bars(MarketId::Kr, "000001", Timeframe::M1, m1);
        let name = "session_structure_low_m3";
        let mom = [held(Playbook::Mom, first)];
        let open = supply(sources.clone(), &[name], &mom, first + 30 * MIN);
        assert_eq!(
            cell(&open, name, 0),
            Err(
                "FEATURE_UNDEFINED{feature=session_structure_low_m3,why=first_session_not_ended}"
                    .to_owned()
            )
        );
        let next_day = supply(sources.clone(), &[name], &mom, 11 * DAY + MIN);
        assert_eq!(cell(&next_day, name, 0), Ok(1_003));
        let filled_after = [held(Playbook::Mom, first + 20 * MIN)];
        let empty = supply(sources, &[name], &filled_after, 11 * DAY + MIN);
        assert_eq!(
            cell(&empty, name, 0),
            Err("INPUT_MISSING{input=bars_m1}".to_owned())
        );
    }

    /// FLOW-1018 §1-7 pyramid guard 2: lows 10,000 (bar 1) and 10,050 (bar 4) are the confirmed
    /// M15 fractal lows (one bar each side) — the second higher. From an anchor before bar 4 there
    /// is a higher low since; from one after it, none; without an anchor, undefined.
    #[test]
    fn a_higher_low_since_the_guard_or_the_last_add_is_the_pullback() {
        let mut sources = Sources::default();
        sources.set_bars(MarketId::Kr, "000001", Timeframe::D1, flat_days(10, 9_800));
        let lows = [10_100, 10_000, 10_100, 10_200, 10_050, 10_150, 10_250];
        let m15 = lane(
            10 * DAY,
            15 * MIN,
            &lows.map(|low| (low + 50, low + 100, low)),
        );
        sources.set_bars(MarketId::Kr, "000001", Timeframe::M15, m15);
        let at = |since: Option<i64>| {
            let mut subject = held(Playbook::Pull, 10 * DAY);
            subject.anchors.pyramid_since_ns = since;
            subject
        };
        let subjects = [
            at(Some(10 * DAY + 30 * MIN)),
            at(Some(10 * DAY + 75 * MIN)),
            at(None),
        ];
        let name = "pullback_since_last_add_or_tp1";
        let supplied = supply(sources, &[name], &subjects, 10 * DAY + 105 * MIN);
        assert_eq!(cell(&supplied, name, 0), Ok(1));
        assert_eq!(cell(&supplied, name, 1), Ok(0));
        assert_eq!(
            cell(&supplied, name, 2),
            Err(
                "FEATURE_UNDEFINED{feature=pullback_since_last_add_or_tp1,why=no_pyramid_anchor}"
                    .to_owned()
            )
        );
    }

    /// FLOW-1018 §1-7 overheat: three D1 bars of range 2,000 (the ATR14 well under 1,334) each
    /// closing in its top quarter are wide up bars; the third closing mid-range is not.
    #[test]
    fn three_wide_bars_closing_high_are_wide_up_bars() {
        let wide = |closes: [i64; 3]| {
            let mut d1 = flat_days(17, 9_800);
            let mut low = 9_790;
            for (k, close) in closes.into_iter().enumerate() {
                let ts = i64::try_from(17 + k).expect("k") * DAY;
                d1.push((bar(ts, low, low + 2_000, low, close, 1_000), ts + DAY));
                low = close;
            }
            let mut sources = Sources::default();
            sources.set_bars(MarketId::Kr, "000001", Timeframe::D1, d1);
            sources
        };
        let subject = [held(Playbook::Pull, 10 * DAY)];
        let name = "wide_up_bars_3";
        let up = supply(wide([11_700, 13_600, 15_500]), &[name], &subject, 20 * DAY);
        assert_eq!(cell(&up, name, 0), Ok(1));
        let mid = supply(wide([11_700, 13_600, 14_500]), &[name], &subject, 20 * DAY);
        assert_eq!(cell(&mid, name, 0), Ok(0), "the third closes mid-range");
    }

    /// PM-PULL trails M15: the close, the highest high before it and the swing low since the fill;
    /// the pullback high of the D1 bars before it and its break, once — a lone bar since the fill
    /// breaks on its close and has no high before it.
    #[test]
    fn the_pull_trail_reads_the_m15_lane_since_the_fill() {
        let mut d1 = flat_days(10, 9_800);
        d1[5].0 = bar(5 * DAY, 9_800, 10_200, 9_790, 9_800, 1_000);
        let mut sources = Sources::default();
        sources.set_bars(MarketId::Kr, "000001", Timeframe::D1, d1);
        let m15 = lane(
            10 * DAY,
            15 * MIN,
            &[
                (10_500, 10_510, 10_490),
                (10_100, 10_150, 10_050),
                (10_000, 10_120, 9_950),
                (10_150, 10_160, 10_040),
                (10_250, 10_300, 10_100),
            ],
        );
        sources.set_bars(MarketId::Kr, "000001", Timeframe::M15, m15);
        let subjects = [
            held(Playbook::Pull, 10 * DAY + 15 * MIN),
            held(Playbook::Pull, 10 * DAY + 60 * MIN),
        ];
        let names = [
            "trail_close",
            "trail_high_before_last",
            "trail_swing_low",
            "pullback_high",
            "pullback_high_broken",
            "m15_close",
        ];
        let supplied = supply(sources, &names, &subjects, 10 * DAY + 75 * MIN);
        let column = |name: &str| [cell(&supplied, name, 0), cell(&supplied, name, 1)];
        assert_eq!(column("trail_close"), [Ok(10_250), Ok(10_250)]);
        assert_eq!(
            column("trail_high_before_last"),
            [
                Ok(10_160),
                Err("FEATURE_WARMUP{feature=trail_high_before_last,have=1,need=2}".to_owned())
            ]
        );
        assert_eq!(
            column("trail_swing_low"),
            [
                Ok(9_950),
                Err(
                    "FEATURE_UNDEFINED{feature=trail_swing_low,why=no_confirmed_low_since_fill}"
                        .to_owned()
                )
            ]
        );
        assert_eq!(column("pullback_high"), [Ok(10_200), Ok(10_200)]);
        assert_eq!(column("pullback_high_broken"), [Ok(1), Ok(1)]);
        assert_eq!(column("m15_close"), [Ok(10_250), Ok(10_250)]);
    }

    /// PB-MOM trails M3 (the M1 lane rolled) in its first session, M15 after it.
    #[test]
    fn the_mom_trail_is_m3_on_the_fill_day_then_m15() {
        let mut sources = Sources::default();
        let m1 = (0..7)
            .map(|k| {
                let close = 10_000 + k * 10;
                (
                    bar(10 * DAY + k * MIN, close, close + 5, close - 5, close, 10),
                    10 * DAY + (k + 1) * MIN,
                )
            })
            .collect();
        sources.set_bars(MarketId::Kr, "000001", Timeframe::M1, m1);
        sources.set_bars(
            MarketId::Kr,
            "000001",
            Timeframe::M15,
            lane(11 * DAY, 15 * MIN, &[(10_300, 10_310, 10_290)]),
        );
        market(&mut sources, 10..=11, 12 * DAY);
        let lot = [held(Playbook::Mom, 10 * DAY)];
        let fill_day = supply(sources.clone(), &["trail_close"], &lot, 10 * DAY + 7 * MIN);
        assert_eq!(cell(&fill_day, "trail_close", 0), Ok(10_050));
        let next_day = supply(sources, &["trail_close"], &lot, 11 * DAY + 60 * MIN);
        assert_eq!(cell(&next_day, "trail_close", 0), Ok(10_300));
    }

    /// PM-BRK's add: the M5 bar that touched the band's top starts the pullback; the reclaim
    /// confirmed on the latest bar adds, a later bar no longer does. A failed breakout: a close
    /// under the pivot less the buffer once the breakout bar's low was traded under.
    #[test]
    fn the_breakout_lot_reads_its_reclaim_and_its_failure() {
        let mut sources = Sources::default();
        market(&mut sources, 20..=20, 21 * DAY);
        // ATR 20: the band 10,000 ± 10.
        sources.set_bars(MarketId::Kr, "000001", Timeframe::D1, flat_days(20, 9_800));
        let first = 20 * DAY;
        let m1: Vec<HeldBar> = [
            (10_015, 10_030, 10_005),
            (10_040, 10_050, 10_020),
            (10_060, 10_070, 10_050),
        ]
        .iter()
        .enumerate()
        .flat_map(|(bucket, &(close, high, low))| {
            (0..5).map(move |k| {
                let ts = first + (i64::try_from(bucket).expect("bucket") * 5 + k) * MIN;
                (bar(ts, close, high, low, close, 10), ts + MIN)
            })
        })
        .collect();
        sources.set_bars(MarketId::Kr, "000001", Timeframe::M1, m1);
        sources.set_bars(
            MarketId::Kr,
            "000001",
            Timeframe::M15,
            lane(
                first,
                15 * MIN,
                &[(9_990, 10_000, 9_970), (9_940, 9_990, 9_930)],
            ),
        );
        let mut brk = held(Playbook::Brk, first);
        brk.anchors.pivot = Some(p(10_000));
        brk.anchors.breakout_bar = Some(BreakoutBar {
            low: p(9_980),
            end_ns: first,
        });
        let unfrozen = {
            let mut lot = brk.clone();
            lot.anchors.breakout_bar = None;
            lot
        };
        let subjects = [brk, unfrozen];
        let names = ["brk_pb_reclaim", "breakout_failed"];
        let on_the_reclaim = supply(sources.clone(), &names, &subjects, first + 10 * MIN);
        assert_eq!(cell(&on_the_reclaim, "brk_pb_reclaim", 0), Ok(1));
        let later = supply(sources, &names, &subjects, first + 30 * MIN);
        assert_eq!(cell(&later, "brk_pb_reclaim", 0), Ok(0));
        assert_eq!(cell(&later, "breakout_failed", 0), Ok(1));
        assert_eq!(
            cell(&later, "breakout_failed", 1),
            Err("FEATURE_UNDEFINED{feature=breakout_failed,why=no_breakout_bar}".to_owned())
        );
    }

    /// FIX-1025 H6: a lot filled on day 20 after twenty flat days (range 20): the run to 10,600 on
    /// day 21, the dip to 10,150 on day 23 — 450 under the high, far over 0.75 of the D1 ATR14
    /// (under 90 then) — confirmed on day 24 by an up bar closing over day 23's high, once; or, on
    /// a day-23 bar of its own, by a lower-wick rebound off the entry's `E`.
    ///
    /// ```text
    /// day  open    high    low     close
    /// 20   10,000  10,300   9,990  10,250
    /// 21   10,250  10,600  10,200  10,550   the high
    /// 22   10,550  10,560  10,300  10,320
    /// 23   10,320  10,340  10,150  10,200   the low (a down bar: no rebound)
    /// 24   10,200  10,380  10,180  10,360   up, over 10,340: confirmed
    /// 25   10,360  10,450  10,340  10,430   up again: not the first
    /// 23'  10,300  10,330  10,100  10,310   wick 200 of 230, off E 10,200: confirmed on the low
    /// ```
    #[test]
    fn a_d1_pullback_low_is_confirmed_once_on_its_latest_bar() {
        let days = |rows: &[(i64, i64, i64, i64)]| {
            let mut d1 = flat_days(20, 10_000);
            for (k, &(open, high, low, close)) in rows.iter().enumerate() {
                let ts = i64::try_from(20 + k).expect("k") * DAY;
                d1.push((bar(ts, open, high, low, close, 1_000), ts + DAY));
            }
            let mut sources = Sources::default();
            sources.set_bars(MarketId::Kr, "000001", Timeframe::D1, d1);
            sources
        };
        let run = [
            (10_000, 10_300, 9_990, 10_250),
            (10_250, 10_600, 10_200, 10_550),
            (10_550, 10_560, 10_300, 10_320),
            (10_320, 10_340, 10_150, 10_200),
            (10_200, 10_380, 10_180, 10_360),
            (10_360, 10_450, 10_340, 10_430),
        ];
        let mut subject = held(Playbook::Pull, 20 * DAY + 60 * MIN);
        subject.anchors.entry_e = Some(p(10_200));
        let subjects = [subject];
        let names = ["pullback_low_d1", "pullback_low_confirmed"];
        let at = |day: i64| supply(days(&run), &names, &subjects, day * DAY);

        // Day 21 the high is the latest bar: no pullback yet.
        let rising = at(22);
        assert_eq!(
            cell(&rising, "pullback_low_d1", 0),
            Err("FEATURE_UNDEFINED{feature=pullback_low_d1,why=no_pullback}".to_owned())
        );
        assert_eq!(cell(&rising, "pullback_low_confirmed", 0), Ok(0));
        // Day 23 the low, a down bar; day 24 confirms; day 25 is not the first.
        for (day, confirmed) in [(24, 0), (25, 1), (26, 0)] {
            let read = at(day);
            assert_eq!(cell(&read, "pullback_low_d1", 0), Ok(10_150), "day {day}");
            assert_eq!(
                cell(&read, "pullback_low_confirmed", 0),
                Ok(confirmed),
                "day {day}"
            );
        }
        // The low's own bar a lower-wick rebound off `E` 10,200 (wick 200 of a 230 range).
        let mut wick = run[..3].to_vec();
        wick.push((10_300, 10_330, 10_100, 10_310));
        let read = supply(days(&wick), &names, &subjects, 24 * DAY);
        assert_eq!(cell(&read, "pullback_low_d1", 0), Ok(10_100));
        assert_eq!(cell(&read, "pullback_low_confirmed", 0), Ok(1));
        // Counted from the latest add (day 22): its high is day 22's, its low still 10,150.
        let mut added = subjects[0].clone();
        added.anchors.pullback_from_ns = Some(22 * DAY + 60 * MIN);
        let read = supply(days(&run), &names, &[added], 25 * DAY);
        assert_eq!(cell(&read, "pullback_low_d1", 0), Ok(10_150));
        assert_eq!(cell(&read, "pullback_low_confirmed", 0), Ok(1));
    }
}
