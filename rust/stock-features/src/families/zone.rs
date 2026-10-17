//! The zone machine's readings of a held playbook lot (TRADING-PIPELINE §12-1; the host's
//! `manage.rs` `zone_fact` · `zone_res1` · `zone_step` · `band_reclaim`, ported unchanged — de's
//! zone tables are the machine, these its inputs):
//!
//! * `res1_ready` — the instrument's `STRUCTURE.CONFLUENCE` fact carries a first resistance band
//!   the machine may read: the view's capability actionable (`HEALTHY` or `DEGRADED`, the tag's
//!   `actionable`), the fact occurred and available by the instant, its band not of intraday
//!   evidence only (`res1_intraday_only` as a value ≠ 0 or a flag — af: such a band never moves
//!   `X`), and both its edges stated. A fact without `res1_lo`/`res1_hi` states no band above:
//!   false. Whether the band was published after the lot's first fill (`band_present`) is the
//!   definition's (`res1_occurred_ns > first_fill_ns`);
//! * `res1_occurred_ns` — that fact's occurrence, when `res1_ready`;
//! * `res1_lo` · `res1_hi` · `res1_strength` · `res1_id` — the ready band's edges at the lot's price
//!   scale (its average's, else the instrument's), its strength (scale 3) and af's band id, the one
//!   reading of the fact (the host read it again for its own band values — no longer). An edge off
//!   that scale is no band the machine may read: the tag dropped it, here the cell says so;
//! * `m15_high_since_judged` — the highest high of the completed M15 bars ended after the last one
//!   the machine judged (`SubjectAnchors::last_judged_m15_end_ns`; all of them before the first);
//! * `m5_reclaim_band` — the broken band's retest (`SubjectAnchors::broken_band`): from the band's
//!   break on, the first M5 bar whose low reaches its high + ⌊ATR × [`ZONE_APPROACH_ATR_PPM`]⌋
//!   starts it, then the M5 reclaim over its low (`confirm::reclaim`, its floor the low less the `X`
//!   buffer) confirmed on the latest bar. M5 is the M1 lane rolled on the session grid
//!   ([`super::held::rolled_m1`], V7, read from the break); no M1 bar at all is the tag's
//!   `ZONE_RETEST` unjudged note — `INPUT_MISSING{bars_m1}`, never a quiet false;
//! * `m5_reclaim_protected` — a held playbook lot's protected zone (`SubjectAnchors::
//!   protected_zone`, FLOW-1018 §1-6) dipped into and reclaimed the same way from when the zone
//!   was taken — confirmed on any M5 bar since (latched: the support-confirmed raise reads it on
//!   the trigger bar, whose close it also asks over the zone);
//! * `m5_reclaim_protected_failed` — that reclaim invalidated: after the touch an M5 close under
//!   the zone's floor came before any confirmation, so it never can confirm (`confirm::reclaim`'s
//!   own verdict, one source: the pm table retires the zone on it and the host looks for the next).

use stock_data::bar::Bar;
use stock_data::confirm::{self, Decision};
use stock_domain::arrow_schema::Timeframe;
use stock_domain::numeric::{Fixed, Price};
use stock_domain::quality::Quality;

use super::held::rolled_m1;
use super::{Cell, Ctx, Value, input_state, missing, raw_at, undefined, unreadable, warmup};
use crate::anchors::{BrokenBand, Subject, params};
use crate::sources::FactSnapshot;

/// The fact the zone machine reads its bands from.
pub const CONFLUENCE: &str = "STRUCTURE.CONFLUENCE";

/// The input its causes name.
const INPUT: &str = "structure_confluence";

/// How near the broken band's high an M5 low starts its retest, and how near a band's low the
/// close puts it under watch: 0.3 D1 ATR (the host's `ZONE_APPROACH_ATR_PPM`).
pub const ZONE_APPROACH_ATR_PPM: i128 = 300_000;

/// The first resistance band of a ready fact, at the lot's scale.
struct Band<'a> {
    lo: Price,
    hi: Price,
    fact: &'a FactSnapshot,
}

/// The lot's price scale: its average's, else the instrument's.
fn lot_scale(subject: &Subject) -> u8 {
    subject
        .anchors
        .avg_price
        .map_or_else(|| subject.market.price_scale(), |avg| avg.scale())
}

/// The fact's first resistance band as the machine reads it (module doc): `Ok(None)` when the
/// fact states none it may read (intraday evidence only, no edges), the cause when it cannot tell.
fn res1<'a>(ctx: &Ctx<'a>, subject: &Subject, feature: &str) -> Result<Option<Band<'a>>, String> {
    let fact = ctx
        .sources
        .fact(subject.market, &subject.instrument, CONFLUENCE)
        .ok_or_else(|| missing(INPUT))?;
    if fact.capability_quality != Quality::Degraded
        && let Some(cause) = input_state(
            INPUT,
            fact.capability_quality,
            subject.market,
            fact.occurred_ns,
        )
    {
        return Err(cause);
    }
    if fact.occurred_ns > ctx.as_of || fact.available_ns > ctx.as_of {
        return Err(undefined(feature, "fact_after_as_of"));
    }
    let intraday_only = fact
        .values
        .get("res1_intraday_only")
        .is_some_and(|flag| flag.raw() != 0)
        || fact
            .flags
            .get("res1_intraday_only")
            .copied()
            .unwrap_or(false);
    if intraday_only {
        return Ok(None);
    }
    let (Some(lo), Some(hi)) = (fact.values.get("res1_lo"), fact.values.get("res1_hi")) else {
        return Ok(None);
    };
    let scale = lot_scale(subject);
    if lo.scale() != scale || hi.scale() != scale {
        return Err(undefined(feature, "price_scale"));
    }
    let edge = |value: &Fixed| Price::new(value.raw(), scale).map_err(|_| unreadable(INPUT));
    Ok(Some(Band {
        lo: edge(lo)?,
        hi: edge(hi)?,
        fact,
    }))
}

/// The ready band, or why a band column has no value.
fn ready<'a>(ctx: &Ctx<'a>, subject: &Subject, feature: &str) -> Result<Band<'a>, String> {
    res1(ctx, subject, feature)?.ok_or_else(|| undefined(feature, "no_band"))
}

/// `res1_ready` (module doc).
pub(super) fn res1_ready(ctx: &Ctx<'_>, _: usize, subject: &Subject) -> Cell {
    Ok(Value::Bool(res1(ctx, subject, "res1_ready")?.is_some()))
}

/// `res1_occurred_ns` (module doc).
pub(super) fn res1_occurred_ns(ctx: &Ctx<'_>, _: usize, subject: &Subject) -> Cell {
    const F: &str = "res1_occurred_ns";
    let band = ready(ctx, subject, F)?;
    Fixed::new(band.fact.occurred_ns, 0)
        .map(Value::Number)
        .map_err(|_| unreadable(INPUT))
}

/// `res1_lo` (module doc).
pub(super) fn res1_lo(ctx: &Ctx<'_>, _: usize, subject: &Subject) -> Cell {
    Ok(Value::Number(ready(ctx, subject, "res1_lo")?.lo))
}

/// `res1_hi` (module doc).
pub(super) fn res1_hi(ctx: &Ctx<'_>, _: usize, subject: &Subject) -> Cell {
    Ok(Value::Number(ready(ctx, subject, "res1_hi")?.hi))
}

/// `res1_strength` (module doc): af's strength at scale 3; one at another scale is none (the tag's
/// filter).
pub(super) fn res1_strength(ctx: &Ctx<'_>, _: usize, subject: &Subject) -> Cell {
    const F: &str = "res1_strength";
    let band = ready(ctx, subject, F)?;
    let strength = band
        .fact
        .values
        .get("res1_strength")
        .ok_or_else(|| undefined(F, "not_stated"))?;
    if strength.scale() != 3 {
        return Err(undefined(F, "strength_scale"));
    }
    Ok(Value::Number(*strength))
}

/// `res1_id` (module doc).
pub(super) fn res1_id(ctx: &Ctx<'_>, _: usize, subject: &Subject) -> Cell {
    const F: &str = "res1_id";
    let band = ready(ctx, subject, F)?;
    band.fact
        .codes
        .get("res1_id")
        .map(|id| Value::Code(id.clone()))
        .ok_or_else(|| undefined(F, "not_stated"))
}

/// `m15_high_since_judged` (module doc).
pub(super) fn m15_high_since_judged(ctx: &Ctx<'_>, _: usize, subject: &Subject) -> Cell {
    const F: &str = "m15_high_since_judged";
    let judged = subject.anchors.last_judged_m15_end_ns;
    ctx.bars(subject, Timeframe::M15, "bars_m15")?
        .iter()
        .filter(|(_, end)| judged.is_none_or(|last| *end > last))
        .map(|(bar, _)| bar.high())
        .max_by_key(|high| high.raw())
        .map(Value::Number)
        .ok_or_else(|| warmup(F, 0, 1))
}

/// `m5_reclaim_band` (module doc).
pub(super) fn m5_reclaim_band(ctx: &Ctx<'_>, i: usize, subject: &Subject) -> Cell {
    const F: &str = "m5_reclaim_band";
    let band = subject
        .anchors
        .broken_band
        .ok_or_else(|| undefined(F, "no_broken_band"))?;
    reclaim_of(ctx, i, subject, band, F, false)
}

/// `m5_reclaim_protected` (module doc).
pub(super) fn m5_reclaim_protected(ctx: &Ctx<'_>, i: usize, subject: &Subject) -> Cell {
    const F: &str = "m5_reclaim_protected";
    let band = subject
        .anchors
        .protected_zone
        .ok_or_else(|| undefined(F, "no_protected_zone"))?;
    reclaim_of(ctx, i, subject, band, F, true)
}

/// `m5_reclaim_protected_failed` (module doc).
pub(super) fn m5_reclaim_protected_failed(ctx: &Ctx<'_>, i: usize, subject: &Subject) -> Cell {
    const F: &str = "m5_reclaim_protected_failed";
    let band = subject
        .anchors
        .protected_zone
        .ok_or_else(|| undefined(F, "no_protected_zone"))?;
    let decision = retest(ctx, i, subject, band, F)?;
    Ok(Value::Bool(matches!(
        decision,
        Some((Decision::Invalidated(_), _))
    )))
}

/// The M5 reclaim of `band` from its `at_ns` ([`retest`]) — confirmed on the latest bar, or
/// (`latched`) on any bar since.
fn reclaim_of(
    ctx: &Ctx<'_>,
    i: usize,
    subject: &Subject,
    band: BrokenBand,
    feature: &str,
    latched: bool,
) -> Cell {
    let confirmed = match retest(ctx, i, subject, band, feature)? {
        Some((Decision::Confirmed(verdict), last)) => latched || verdict.index == last,
        _ => false,
    };
    Ok(Value::Bool(confirmed))
}

/// The M5 retest of `band` from its `at_ns`: `None` before the first M5 low at or under its high +
/// ⌊ATR × [`ZONE_APPROACH_ATR_PPM`]⌋, else `confirm::reclaim` over its low (the floor its low less
/// the `X` buffer) on the bars from that one, with the index of the latest among them.
fn retest(
    ctx: &Ctx<'_>,
    i: usize,
    subject: &Subject,
    band: BrokenBand,
    feature: &str,
) -> Result<Option<(Decision, usize)>, String> {
    let buffer_bp = subject
        .params
        .get(params::INVALIDATION_BUFFER_BPS)
        .copied()
        .ok_or_else(|| missing("package"))?;
    let buffer_bp =
        u32::try_from(buffer_bp).map_err(|_| undefined(feature, "param_out_of_range"))?;
    let scale = band.lo.scale();
    let atr = raw_at(ctx.number("atr_14", i)?, scale, feature)?;
    let touch = i128::from(raw_at(band.hi, scale, feature)?)
        + i128::from(atr) * ZONE_APPROACH_ATR_PPM / 1_000_000;
    if ctx.bars(subject, Timeframe::M1, "bars_m1")?.is_empty() {
        return Err(missing("bars_m1"));
    }
    let m5 = rolled_m1(ctx, subject, 5, band.at_ns)?;
    let since: Vec<Bar> = m5
        .into_iter()
        .filter(|bar| bar.ts_ns() >= band.at_ns)
        .collect();
    let mut reached = None;
    for (k, bar) in since.iter().enumerate() {
        if i128::from(raw_at(bar.low(), scale, feature)?) <= touch {
            reached = Some(k);
            break;
        }
    }
    let Some(at) = reached else {
        return Ok(None);
    };
    let decision = confirm::reclaim(&since[at..], band.lo, buffer_bp)
        .map_err(|_| undefined(feature, "reclaim_refused"))?;
    Ok(Some((decision, since.len() - at - 1)))
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use stock_data::calendar::session::{local_datetime, market_tz};
    use stock_domain::arrow_schema::Timeframe;
    use stock_domain::market::MarketId;
    use stock_domain::numeric::Fixed;
    use stock_domain::quality::Quality;
    use stock_strategy::eval::{Column, Kleene};

    use super::super::fixtures::{DAY, M15, bar, flat_days, lot, p};
    use super::CONFLUENCE;
    use crate::anchors::{BrokenBand, Subject, params};
    use crate::sources::{FactSnapshot, HeldBar};
    use crate::{AsOf, FeatureLayer, Sources};

    const MIN: i64 = 60_000_000_000;

    /// One subject's cell of each of `names`: a truth, a raw number or a code, or its cause.
    fn cells(
        sources: Sources,
        subject: &Subject,
        names: &[&str],
        at: i64,
    ) -> Vec<Result<String, String>> {
        let (columns, causes) = FeatureLayer::new(sources)
            .subject_columns(names, std::slice::from_ref(subject), AsOf::at(at))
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

    /// af's confluence fact of a band 10,100–10,200, strength 4.159, id `R-7`, occurred and
    /// available at 100.
    fn confluence(quality: Quality) -> FactSnapshot {
        FactSnapshot {
            capability_quality: quality,
            occurred_ns: 100,
            available_ns: 100,
            values: BTreeMap::from([
                ("res1_lo".to_owned(), p(10_100)),
                ("res1_hi".to_owned(), p(10_200)),
                (
                    "res1_strength".to_owned(),
                    Fixed::new(4_159, 3).expect("strength"),
                ),
            ]),
            codes: BTreeMap::from([("res1_id".to_owned(), "R-7".to_owned())]),
            flags: BTreeMap::new(),
        }
    }

    fn with(fact: FactSnapshot) -> Sources {
        let mut sources = Sources::default();
        sources.set_fact(MarketId::Kr, "000001", CONFLUENCE, fact);
        sources
    }

    const BAND: [&str; 6] = [
        "res1_ready",
        "res1_occurred_ns",
        "res1_lo",
        "res1_hi",
        "res1_strength",
        "res1_id",
    ];

    fn ok(text: &str) -> Result<String, String> {
        Ok(text.to_owned())
    }

    fn cause(text: &str) -> Result<String, String> {
        Err(text.to_owned())
    }

    /// The fact's band as the zone machine reads it: an actionable capability (a degraded one
    /// too, the host's `actionable`), by the instant, not of intraday evidence only, both edges at
    /// the lot's scale. No band above is false; a fact it cannot read says why.
    #[test]
    fn the_first_resistance_band_is_read_as_the_zone_machine_reads_it() {
        let lot = lot(0);
        assert_eq!(
            cells(with(confluence(Quality::Healthy)), &lot, &BAND, 1_000),
            [
                ok("true"),
                ok("100"),
                ok("10100"),
                ok("10200"),
                ok("4159"),
                ok("R-7")
            ]
        );
        assert_eq!(
            cells(with(confluence(Quality::Degraded)), &lot, &BAND[..1], 1_000),
            [ok("true")]
        );
        assert_eq!(
            cells(with(confluence(Quality::Stale)), &lot, &BAND[..1], 1_000),
            [cause("INPUT_STALE{input=structure_confluence,as_of=100}")]
        );
        let mut intraday = confluence(Quality::Healthy);
        intraday.flags.insert("res1_intraday_only".to_owned(), true);
        assert_eq!(
            cells(with(intraday), &lot, &BAND[..3], 1_000),
            [
                ok("false"),
                cause("FEATURE_UNDEFINED{feature=res1_occurred_ns,why=no_band}"),
                cause("FEATURE_UNDEFINED{feature=res1_lo,why=no_band}"),
            ]
        );
        let mut none_above = confluence(Quality::Healthy);
        none_above.values.remove("res1_hi");
        assert_eq!(
            cells(with(none_above), &lot, &BAND[..1], 1_000),
            [ok("false")]
        );
        assert_eq!(
            cells(with(confluence(Quality::Healthy)), &lot, &BAND[..1], 99),
            [cause(
                "FEATURE_UNDEFINED{feature=res1_ready,why=fact_after_as_of}"
            )]
        );
        let mut off_scale = confluence(Quality::Healthy);
        off_scale
            .values
            .insert("res1_lo".to_owned(), Fixed::new(1_010_000, 2).expect("lo"));
        assert_eq!(
            cells(with(off_scale), &lot, &BAND[..1], 1_000),
            [cause(
                "FEATURE_UNDEFINED{feature=res1_ready,why=price_scale}"
            )]
        );
        let mut unstated = confluence(Quality::Healthy);
        unstated.values.remove("res1_strength");
        unstated.codes.clear();
        assert_eq!(
            cells(with(unstated), &lot, &BAND[4..], 1_000),
            [
                cause("FEATURE_UNDEFINED{feature=res1_strength,why=not_stated}"),
                cause("FEATURE_UNDEFINED{feature=res1_id,why=not_stated}"),
            ]
        );
        assert_eq!(
            cells(Sources::default(), &lot, &BAND[..1], 1_000),
            [cause("INPUT_MISSING{input=structure_confluence}")]
        );
    }

    /// The highest high of the M15 bars ended after the last one judged — all of them before the
    /// first judgement; none after it yet is a warmup.
    #[test]
    fn the_m15_high_reads_the_bars_after_the_last_judged() {
        let mut sources = Sources::default();
        let m15: Vec<HeldBar> = [(0, 10_010), (M15, 10_030), (2 * M15, 10_020)]
            .iter()
            .map(|&(ts, high)| (bar(ts, 10_000, high, 9_990, 10_000, 10), ts + M15))
            .collect();
        sources.set_bars(MarketId::Kr, "000001", Timeframe::M15, m15);
        let name = ["m15_high_since_judged"];
        let mut lot = lot(0);
        assert_eq!(cells(sources.clone(), &lot, &name, DAY), [ok("10030")]);
        lot.anchors.last_judged_m15_end_ns = Some(2 * M15);
        assert_eq!(cells(sources.clone(), &lot, &name, DAY), [ok("10020")]);
        lot.anchors.last_judged_m15_end_ns = Some(3 * M15);
        assert_eq!(
            cells(sources, &lot, &name, DAY),
            [cause(
                "FEATURE_WARMUP{feature=m15_high_since_judged,have=0,need=1}"
            )]
        );
    }

    /// The broken band 9,990–10,004 (ATR 20: its retest starts at a low reaching 10,004 + 6): the
    /// first M5 bucket's low 10,005 starts it, the reclaim over 9,990 confirmed on the second —
    /// true while that bucket is the latest, false after. Buckets before the break are not read;
    /// no broken band and no M1 bar at all say why.
    #[test]
    fn the_broken_band_is_retested_on_the_latest_m5_bucket() {
        let open = 20 * DAY;
        let mut sources = Sources::default();
        sources.set_sessions(MarketId::Kr, vec![(open, open + 390 * MIN)]);
        let day = local_datetime(open, market_tz(MarketId::Kr)).date_naive();
        sources.set_m1_received_through(MarketId::Kr, "000001", day, open + 390 * MIN);
        sources.set_bars(MarketId::Kr, "000001", Timeframe::D1, flat_days(20, 9_800));
        let m1: Vec<HeldBar> = [
            (10_015, 10_030, 10_005),
            (10_040, 10_050, 10_020),
            (10_060, 10_070, 10_050),
        ]
        .iter()
        .enumerate()
        .flat_map(|(bucket, &(close, high, low))| {
            (0..5).map(move |k| {
                let ts = open + (i64::try_from(bucket).expect("bucket") * 5 + k) * MIN;
                (bar(ts, close, high, low, close, 10), ts + MIN)
            })
        })
        .collect();
        sources.set_bars(MarketId::Kr, "000001", Timeframe::M1, m1);
        let mut held = lot(open);
        held.params = BTreeMap::from([(params::INVALIDATION_BUFFER_BPS, 50)]);
        let band = |at_ns: i64| BrokenBand {
            lo: p(9_990),
            hi: p(10_004),
            at_ns,
        };
        held.anchors.broken_band = Some(band(open));
        let name = ["m5_reclaim_band"];
        assert_eq!(
            cells(sources.clone(), &held, &name, open + 10 * MIN),
            [ok("true")]
        );
        assert_eq!(
            cells(sources.clone(), &held, &name, open + 15 * MIN),
            [ok("false")]
        );
        let mut later = held.clone();
        later.anchors.broken_band = Some(band(open + 5 * MIN));
        assert_eq!(
            cells(sources.clone(), &later, &name, open + 15 * MIN),
            [ok("false")],
            "from the break: the later buckets' lows never reach 10,010"
        );
        let mut unbroken = held.clone();
        unbroken.anchors.broken_band = None;
        assert_eq!(
            cells(sources.clone(), &unbroken, &name, open + 10 * MIN),
            [cause(
                "FEATURE_UNDEFINED{feature=m5_reclaim_band,why=no_broken_band}"
            )]
        );
        sources.set_bars(MarketId::Kr, "000001", Timeframe::M1, Vec::new());
        assert_eq!(
            cells(sources, &held, &name, open + 10 * MIN),
            [cause("INPUT_MISSING{input=bars_m1}")]
        );
    }

    /// One session of three M5 buckets of `(close, high, low)` each (five equal M1 bars).
    fn session_of(buckets: &[(i64, i64, i64)]) -> (Sources, i64) {
        let open = 20 * DAY;
        let mut sources = Sources::default();
        sources.set_sessions(MarketId::Kr, vec![(open, open + 390 * MIN)]);
        let day = local_datetime(open, market_tz(MarketId::Kr)).date_naive();
        sources.set_m1_received_through(MarketId::Kr, "000001", day, open + 390 * MIN);
        sources.set_bars(MarketId::Kr, "000001", Timeframe::D1, flat_days(20, 9_800));
        let m1: Vec<HeldBar> = buckets
            .iter()
            .enumerate()
            .flat_map(|(bucket, &(close, high, low))| {
                (0..5).map(move |k| {
                    let ts = open + (i64::try_from(bucket).expect("bucket") * 5 + k) * MIN;
                    (bar(ts, close, high, low, close, 10), ts + MIN)
                })
            })
            .collect();
        sources.set_bars(MarketId::Kr, "000001", Timeframe::M1, m1);
        (sources, open)
    }

    /// FLOW-1018 §1-6: the protected zone 9,990–10,004 (floor 9,990 × (1 − 50 bp) = 9,940.05),
    /// taken at the open. Touched by the first bucket's low 10,005 and reclaimed on the second
    /// (a higher low, a close over 10,030): `m5_reclaim_protected` stays true after (latched),
    /// never failed. Closed at 9,900 on the second instead, under the floor before any
    /// confirmation: failed, and the reclaim false from then on.
    #[test]
    fn the_protected_zone_reclaim_latches_and_a_close_under_its_floor_fails_it() {
        let names = ["m5_reclaim_protected", "m5_reclaim_protected_failed"];
        let mut held = lot(20 * DAY);
        held.params = BTreeMap::from([(params::INVALIDATION_BUFFER_BPS, 50)]);
        let zone = |at_ns: i64| BrokenBand {
            lo: p(9_990),
            hi: p(10_004),
            at_ns,
        };
        let (sources, open) = session_of(&[
            (10_015, 10_030, 10_005),
            (10_040, 10_050, 10_020),
            (10_060, 10_070, 10_050),
        ]);
        held.anchors.protected_zone = Some(zone(open));
        assert_eq!(
            cells(sources.clone(), &held, &names, open + 15 * MIN),
            [ok("true"), ok("false")],
            "confirmed on the second bucket, read on the third"
        );
        let (broken, open) = session_of(&[
            (10_015, 10_030, 10_005),
            (9_900, 10_016, 9_890),
            (10_060, 10_070, 10_050),
        ]);
        assert_eq!(
            cells(broken, &held, &names, open + 15 * MIN),
            [ok("false"), ok("true")],
            "9,900 < 9,940.05 before a reclaim"
        );
        held.anchors.protected_zone = None;
        assert_eq!(
            cells(sources, &held, &names[1..], open + 15 * MIN),
            [cause(
                "FEATURE_UNDEFINED{feature=m5_reclaim_protected_failed,why=no_protected_zone}"
            )]
        );
    }
}
