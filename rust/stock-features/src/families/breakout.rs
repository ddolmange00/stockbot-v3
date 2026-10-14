//! A candidate's scenario against its breakout (the scan's and discovery's readings, one each):
//!
//! * `after_breakout_now` / `after_breakout_at_ready` — `playbook_entry::breakout_confirmed(E,
//!   detected, D1)`: a D1 bar begun at or after the detection closed over `E` (on `E`'s scale),
//!   over the bars completed now / ended by ready (discovery's `revise_setup`). Whether the pair is
//!   PB-BRK's (`scan::after_breakout`'s first clause) is the definition's.
//! * `x_close_broken_since_ready` — discovery's `revise_to_support` close leg: a D1 bar begun at or
//!   after ready closed under `X × (1 − b)` (`close·10⁴ < X·(10⁴ − b)`), a close on another scale
//!   than `X` not counted (the tag's reading — `setup_entry::x_broken` widens to a common scale
//!   instead); no such bar is false.
//! * `trigger_break_first` — the scan's `weakened_link`: the trigger lane's latest completed bar is
//!   the first to break `E` by the trigger-break buffer since the touch (`breakout_geometry::
//!   touched` over the highs since ready, `trigger_level_break` on the close). A lane that neither
//!   covers ready nor touched `E` cannot say.

use stock_data::bar::Bar;
use stock_data::structure::breakout_geometry::{touched, trigger_level_break};
use stock_data::structure::playbook_entry::breakout_confirmed;
use stock_domain::arrow_schema::Timeframe;
use stock_domain::numeric::Price;

use super::{Cell, Ctx, Value, missing, undefined};
use crate::anchors::{Subject, params};
use crate::sources::HeldBar;

/// The lane input a timeframe's bars are named by in a cause (`bars_m15` …).
fn lane_input(timeframe: Timeframe) -> String {
    format!("bars_{}", timeframe.code().to_ascii_lowercase())
}

fn bars(lane: &[HeldBar]) -> Vec<Bar> {
    lane.iter().map(|(bar, _)| *bar).collect()
}

/// `E` and the detection, or why the column has nothing to read.
fn entry_and_detection(subject: &Subject, feature: &str) -> Result<(Price, i64), String> {
    match (subject.anchors.entry_e, subject.anchors.detected_ns) {
        (Some(entry), Some(detected)) => Ok((entry, detected)),
        _ => Err(undefined(feature, "no_entry_or_detection")),
    }
}

/// `after_breakout_now` (module doc).
pub(super) fn after_breakout_now(ctx: &Ctx<'_>, _: usize, subject: &Subject) -> Cell {
    let (entry, detected) = entry_and_detection(subject, "after_breakout_now")?;
    let d1 = bars(ctx.bars(subject, Timeframe::D1, "bars_d1")?);
    Ok(Value::Bool(breakout_confirmed(entry, detected, &d1)))
}

/// `after_breakout_at_ready` (module doc).
pub(super) fn after_breakout_at_ready(ctx: &Ctx<'_>, _: usize, subject: &Subject) -> Cell {
    const F: &str = "after_breakout_at_ready";
    let (entry, detected) = entry_and_detection(subject, F)?;
    let ready = subject
        .anchors
        .ready_ns
        .ok_or_else(|| undefined(F, "not_ready"))?;
    let d1: Vec<Bar> = ctx
        .bars(subject, Timeframe::D1, "bars_d1")?
        .iter()
        .filter(|(_, end)| *end <= ready)
        .map(|(bar, _)| *bar)
        .collect();
    Ok(Value::Bool(breakout_confirmed(entry, detected, &d1)))
}

/// `x_close_broken_since_ready` (module doc).
pub(super) fn x_close_broken_since_ready(ctx: &Ctx<'_>, _: usize, subject: &Subject) -> Cell {
    const F: &str = "x_close_broken_since_ready";
    let (Some(x), Some(ready)) = (subject.anchors.x, subject.anchors.ready_ns) else {
        return Err(undefined(F, "no_x_or_ready"));
    };
    let buffer = *subject
        .params
        .get(params::INVALIDATION_BUFFER_BPS)
        .ok_or_else(|| missing("package"))?;
    let under = |close: Price| {
        close.scale() == x.scale()
            && i128::from(close.raw()) * 10_000
                < i128::from(x.raw()) * (10_000 - i128::from(buffer))
    };
    Ok(Value::Bool(
        ctx.bars(subject, Timeframe::D1, "bars_d1")?
            .iter()
            .any(|(bar, _)| bar.ts_ns() >= ready && under(bar.close())),
    ))
}

/// `trigger_break_first` (module doc).
pub(super) fn trigger_break_first(ctx: &Ctx<'_>, _: usize, subject: &Subject) -> Cell {
    const F: &str = "trigger_break_first";
    let (Some(entry), Some(ready), Some(timeframe)) = (
        subject.anchors.entry_e,
        subject.anchors.ready_ns,
        subject.anchors.trigger_tf,
    ) else {
        return Err(undefined(F, "no_entry_ready_or_trigger_tf"));
    };
    let lane = bars(ctx.bars(subject, timeframe, &lane_input(timeframe))?);
    let broken = |lane: &[Bar]| -> Result<Option<bool>, String> {
        let Some(last) = lane.last() else {
            return Ok(Some(false));
        };
        let reached = touched(
            lane.iter()
                .filter(|bar| bar.ts_ns() >= ready)
                .map(Bar::high),
            entry,
        )
        .map_err(|_| undefined(F, "geometry_refused"))?;
        let covered = lane.first().is_some_and(|oldest| oldest.ts_ns() <= ready);
        if !reached && !covered {
            return Ok(None);
        }
        trigger_level_break(reached, last.close(), entry)
            .map(Some)
            .map_err(|_| undefined(F, "geometry_refused"))
    };
    let now = broken(&lane)?;
    let before = broken(&lane[..lane.len().saturating_sub(1)])?;
    match (now, before) {
        (Some(true), Some(false)) => Ok(Value::Bool(true)),
        (None, _) | (Some(true), None) => Err(undefined(F, "lane_not_covering_ready")),
        _ => Ok(Value::Bool(false)),
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use stock_domain::arrow_schema::Timeframe;
    use stock_domain::market::MarketId;
    use stock_domain::numeric::Price;
    use stock_strategy::eval::{Column, Kleene};

    use super::super::fixtures::{DAY, M15, bar, flat_days, lot, p};
    use crate::anchors::{Subject, params};
    use crate::sources::HeldBar;
    use crate::{AsOf, FeatureLayer, Sources};

    fn truths(
        sources: &Sources,
        name: &str,
        subjects: &[Subject],
        at: i64,
    ) -> Vec<Result<bool, String>> {
        let (columns, causes) = FeatureLayer::new(sources.clone())
            .subject_columns(&[name], subjects, AsOf::at(at))
            .expect("supply");
        let Column::Bool(words) = &columns[0].1 else {
            panic!("a truth column");
        };
        (0..subjects.len())
            .map(|i| {
                Kleene::<u64>::lane(words, i).ok_or_else(|| causes[&(name.to_owned(), i)].clone())
            })
            .collect()
    }

    fn d1_lane(d1: Vec<HeldBar>) -> Sources {
        let mut sources = Sources::default();
        sources.set_bars(MarketId::Kr, "000001", Timeframe::D1, d1);
        sources
    }

    /// Detected on day 5, E 10,000: day 7's close 10,100 confirms it now; the bars ended by a ready
    /// inside day 7 do not hold it, by day 9 they do.
    #[test]
    fn after_breakout_reads_the_bars_completed_now_and_by_ready() {
        let mut d1 = flat_days(10, 9_900);
        d1[7].0 = bar(7 * DAY, 9_900, 10_150, 9_900, 10_100, 10);
        let sources = d1_lane(d1);
        let candidate = |ready: i64| {
            let mut subject = lot(0);
            subject.anchors.first_fill_ns = None;
            subject.anchors.entry_e = Some(p(10_000));
            subject.anchors.detected_ns = Some(5 * DAY);
            subject.anchors.ready_ns = Some(ready);
            subject
        };
        let subjects = [candidate(7 * DAY + DAY / 2), candidate(9 * DAY)];
        assert_eq!(
            truths(&sources, "after_breakout_now", &subjects, 20 * DAY),
            [Ok(true), Ok(true)]
        );
        assert_eq!(
            truths(&sources, "after_breakout_at_ready", &subjects, 20 * DAY),
            [Ok(false), Ok(true)]
        );
    }

    /// X 9,800 less 30 bp: a close of 9,760 after ready is under, 9,780 is not, a close stated at
    /// another scale is not counted (the tag's reading); before ready nothing counts.
    #[test]
    fn x_close_broken_since_ready_is_discoverys_close_leg() {
        let with_close = |close: Price| {
            let mut d1 = flat_days(4, 9_900);
            d1.push((
                stock_data::bar::Bar::new(4 * DAY, close, close, close, close, 10).expect("bar"),
                5 * DAY,
            ));
            d1_lane(d1)
        };
        let mut candidate = lot(0);
        candidate.anchors.x = Some(p(9_800));
        candidate.anchors.ready_ns = Some(2 * DAY);
        candidate.params = BTreeMap::from([(params::INVALIDATION_BUFFER_BPS, 30)]);
        let name = "x_close_broken_since_ready";
        let one =
            |sources: Sources| truths(&sources, name, &[candidate.clone()], 10 * DAY).remove(0);
        assert_eq!(one(with_close(p(9_760))), Ok(true));
        assert_eq!(one(with_close(p(9_780))), Ok(false));
        assert_eq!(
            one(with_close(Price::new(976_000, 2).expect("price"))),
            Ok(false),
            "another scale is not under"
        );
        let mut late = candidate.clone();
        late.anchors.ready_ns = Some(6 * DAY);
        assert_eq!(
            truths(&with_close(p(9_760)), name, &[late], 10 * DAY),
            [Ok(false)]
        );
    }

    /// E 10,000, ready 0, on M15: a touch (high 10,050), a close of 9,960 (not under the 50 bp
    /// buffer, 9,950), then 9,940 — the first break; the next close under it is not the first. A
    /// lane that starts after ready without touching cannot say.
    #[test]
    fn trigger_break_first_is_the_first_close_under_the_buffer_since_the_touch() {
        let m15 = [
            (bar(0, 10_000, 10_050, 9_990, 10_020, 10), M15),
            (bar(M15, 10_020, 10_030, 9_950, 9_960, 10), 2 * M15),
            (bar(2 * M15, 9_960, 9_970, 9_930, 9_940, 10), 3 * M15),
            (bar(3 * M15, 9_940, 9_950, 9_920, 9_930, 10), 4 * M15),
        ];
        let mut sources = Sources::default();
        sources.set_bars(MarketId::Kr, "000001", Timeframe::M15, m15.to_vec());
        let mut candidate = lot(0);
        candidate.anchors.entry_e = Some(p(10_000));
        candidate.anchors.ready_ns = Some(0);
        candidate.anchors.trigger_tf = Some(Timeframe::M15);
        let name = "trigger_break_first";
        let at = |end: i64| truths(&sources, name, &[candidate.clone()], end).remove(0);
        assert_eq!(at(2 * M15), Ok(false));
        assert_eq!(at(3 * M15), Ok(true));
        assert_eq!(at(4 * M15), Ok(false));
        let mut late = candidate.clone();
        late.anchors.ready_ns = Some(-M15);
        late.anchors.entry_e = Some(p(10_500));
        assert_eq!(
            truths(&sources, name, &[late], 4 * M15),
            [Err(
                "FEATURE_UNDEFINED{feature=trigger_break_first,why=lane_not_covering_ready}"
                    .to_owned()
            )]
        );
    }
}
