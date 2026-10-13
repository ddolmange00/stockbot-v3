//! The playbook trigger table (`plan/impl/STR-32-playbooks.md` §2 and §0-1, rule
//! [`PLAYBOOK_ENTRY_RULE`]): whether a playbook candidate may **arm** and **fire**, on its
//! price lane (`entry.price_tf`, M1) and its confirmation lane (`entry.confirm_tf`, M5), with the
//! [`crate::confirm`] kernels. It wraps the STR-31 timings (`setup_entry`) for `PB-EVT` and
//! replaces them for every other playbook; the T codes stay on the discovery side.
//!
//! **One defining condition and one confirmation (정민님 2026-10-13 03:0x).** Every other
//! condition of the §2 table is a [`Record`] on the decision row, never a filter. What stays is
//! feasibility: a playbook that buys at a marketable limit does not fire while the price is past
//! its chase cap (`E × (1 + chase)`) — the limit would rest under the market and fill only on a
//! failed move (review C X3) — and says so (`chase_exceeded`).
//!
//! | rule | arm | fire (definition + confirmation) | records |
//! |---|---|---|---|
//! | [`Rule::PullLimit`] (PB-PULL on T4, the ladder's leg 1) | latest price close `≤ E + 1 ATR` and `> X × (1 − b)` | = arm (the resting limit at `E` is the touch) | — |
//! | [`Rule::PullReclaim`] (PB-PULL on T3, T5, T6) | latest price close `≤ E + 1 ATR` | a confirmation bar since ready touched `E` (low `≤ E`), then [`crate::confirm::reclaim`] over the bars from the touch with band floor `X` | `reclaim_invalidated` |
//! | [`Rule::Brk`] (PB-BRK) | latest price close `≥ E − 0.5 ATR` | the latest price close `> E` | `close_location_ppm` of that bar (`(close − low) / (high − low)`) |
//! | [`Rule::BrkPb`] (PB-BRK-PB) | a completed D1 close `> E` since the pair's detection (the confirmed breakout; [`Lines::detected_at_ns`]) and the latest price close `≤ E + 0.5 ATR` | a confirmation bar after the breakout session touched `E + 0.5 ATR`, then `reclaim` from the touch with band floor `X` | `reclaim_invalidated` |
//! | [`Rule::Ret`] (PB-RET) | latest price close `≤ E + 1 ATR` | [`crate::confirm::retest_hold`] over the confirmation bars since ready, pivot `E`, touch [`RETEST_TOUCH_BP`] | — |
//! | [`Rule::Rev`] (PB-REV) | latest price close `≤ E + 1 ATR` | as `PullReclaim` | `volume_climax` = 1 when the touch bar's volume is the session's largest so far |
//! | [`Rule::Evt`] (PB-EVT) | `setup_entry::arm_fire` of its timing | the same | — |
//! | [`Rule::Mom`] (PB-MOM) | = fire | a completed price bar that began at or after the anchor bar's start closed `≥ E` (the anchor bar itself counts) | — |
//!
//! Every rule but `PullLimit` and `Ret` (both rest at `E`) and `Evt` T4 is marketable: its fire
//! is withheld while the latest price close is above `E × (1 + chase_bp)` ([`Lines::chase_bp`],
//! the planner's cap for the pair), recorded `chase_exceeded` = 1.
//!
//! **Unknown is not false.** `Ok(None)` = the held bars cannot decide (no price bar, no
//! confirmation bar since ready when the rule needs one, a confirm kernel's `Unknown`). The caller
//! makes the slot `MISSING`. `x_broken` stays `setup_entry::x_broken`.
//!
//! Exactness: every price is on the lane's one scale (the factory writes `E`, `X`, `H` there),
//! compared as integers; the ATR is the D1 ATR as a price delta on that scale.

use stock_domain::numeric::Price;

use crate::bar::{Bar, check_series};
use crate::confirm::{self, Decision};
use crate::error::KernelError;
use crate::screen::setups::Timing;
use crate::structure::setup_entry::{self, SessionPosition};

/// Rule version of this module (bump on any change of a rule or constant).
pub const PLAYBOOK_ENTRY_RULE: &str = "playbook-entry.2026-10-13.4";

/// `PB-RET`: how far over the level a confirmation bar may trade and still be its retest [U].
pub const RETEST_TOUCH_BP: u32 = 50;

const BP_PER_UNIT: i128 = 10_000;

/// The trigger rule of a candidate (module doc table).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rule {
    /// PB-PULL on T4: the resting limit at `E`.
    PullLimit,
    /// PB-PULL on another timing: the band touch and an M5 reclaim.
    PullReclaim,
    /// PB-BRK: an M1 close over the pivot.
    Brk,
    /// PB-BRK-PB: after the D1 breakout, the band touch and an M5 reclaim.
    BrkPb,
    /// PB-RET: an M5 retest hold of the level.
    Ret,
    /// PB-REV: the touch and an M5 reclaim (volume climax recorded).
    Rev,
    /// PB-EVT: the STR-31 timing kernel.
    Evt(Timing),
    /// PB-MOM: an M1 close at or over the anchor's entry.
    Mom {
        /// Start of the anchor's trigger bar (`observed_at_ns` − the price TF).
        anchor_bar_ns: i64,
    },
}

impl Rule {
    /// Whether the rule buys at a marketable limit (its fire waits under the chase cap).
    pub const fn marketable(self) -> bool {
        !matches!(
            self,
            Rule::PullLimit | Rule::Ret | Rule::Evt(Timing::LimitAtLine)
        )
    }
}

/// The candidate's frozen lines, on the lane's price scale.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Lines {
    /// `E`.
    pub entry: Price,
    /// `X`.
    pub invalidation: Price,
    /// `H`.
    pub hard_stop: Price,
    /// The D1 ATR(14) as a price delta.
    pub atr: Price,
    /// When the candidate became ready.
    pub ready_at_ns: i64,
    /// When the pair was detected (its day's session completion): PB-BRK-PB's breakout
    /// counts from it, not from `ready_at_ns` — a scenario made after the breakout, or on
    /// the breakout day before its close, trades the first pullback all the same (lead 46
    /// C2 review 2; the host's `scan::after_breakout` reads the same instant).
    pub detected_at_ns: i64,
    /// The package's `invalidation_confirm_buffer_bps`.
    pub buffer_bp: u32,
    /// The planner's chase cap for the pair, bp of `E`.
    pub chase_bp: u32,
}

/// What the caller holds at the decision instant.
#[derive(Clone, Copy, Debug)]
pub struct Lanes<'a> {
    /// Completed price-TF bars (M1) of the current session, oldest first.
    pub price: &'a [Bar],
    /// Completed confirmation-TF bars (M5) of the current session, oldest first.
    pub confirm: &'a [Bar],
    /// Completed D1 bars, oldest first.
    pub d1: &'a [Bar],
    /// The regular session the decision instant falls in.
    pub session: Option<SessionPosition>,
}

/// A recorded reading of the decision (never a filter).
pub type Record = (&'static str, i64);

/// The rule's answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Verdict {
    /// The candidate may arm.
    pub arm: bool,
    /// The candidate fires.
    pub fire: bool,
    /// What the decision row records.
    pub records: Vec<Record>,
}

/// The table (module doc) for `rule`; `Ok(None)` = the held bars cannot decide.
pub fn decide(
    rule: Rule,
    lines: &Lines,
    lanes: &Lanes<'_>,
) -> Result<Option<Verdict>, KernelError> {
    check_series(lanes.price)?;
    check_series(lanes.confirm)?;
    let lane = lines.entry.scale();
    for (name, price) in [
        ("invalidation", lines.invalidation),
        ("hard_stop", lines.hard_stop),
        ("atr", lines.atr),
    ] {
        if price.scale() != lane {
            return Err(KernelError::InvalidParameter {
                name,
                reason: format!("must be on the entry's scale {lane}, got {}", price.scale()),
            });
        }
    }
    if let Rule::Evt(timing) = rule {
        let scenario = setup_entry::Scenario {
            entry: lines.entry,
            invalidation: lines.invalidation,
            hard_stop: lines.hard_stop,
            ready_at_ns: lines.ready_at_ns,
            buffer_bp: lines.buffer_bp,
        };
        let held = setup_entry::Held {
            trigger: lanes.price,
            d1: lanes.d1,
            session: lanes.session,
        };
        let Some(verdict) = setup_entry::arm_fire(timing, &scenario, &held)? else {
            return Ok(None);
        };
        return Ok(Some(chase_gate(
            rule,
            lines,
            lanes,
            verdict.arm,
            verdict.fire,
            Vec::new(),
        )?));
    }
    let Some(latest) = lanes.price.last() else {
        return Ok(None);
    };
    let close = on_lane(latest.close(), lane)?;
    let e = i128::from(lines.entry.raw());
    let atr = i128::from(lines.atr.raw());
    let x_floor = below_buffer(lines.invalidation, lines.buffer_bp)?;
    let mut records = Vec::new();
    let (arm, fire) = match rule {
        Rule::PullLimit => {
            let arm = close <= e + atr && close > x_floor;
            (arm, arm)
        }
        Rule::PullReclaim | Rule::Rev => {
            let arm = close <= e + atr;
            let since = after(lanes.confirm, lines.ready_at_ns);
            let Some(touch) = since
                .iter()
                .position(|bar| price_raw(bar.low(), lane).is_ok_and(|low| low <= e))
            else {
                return Ok(Some(chase_gate(rule, lines, lanes, arm, false, records)?));
            };
            if rule == Rule::Rev && climax_at(since, touch) {
                records.push(("volume_climax", 1));
            }
            let fire = match confirm::reclaim(&since[touch..], lines.invalidation, lines.buffer_bp)?
            {
                Decision::Confirmed(_) => true,
                Decision::Invalidated(_) => {
                    records.push(("reclaim_invalidated", 1));
                    false
                }
                Decision::NotYet => false,
                Decision::Unknown(_) => return Ok(None),
            };
            (arm, fire)
        }
        Rule::Brk => {
            let arm = 2 * close >= 2 * e - atr;
            let fire = close > e;
            if fire {
                records.push(("close_location_ppm", close_location_ppm(latest, lane)?));
            }
            (arm, fire)
        }
        Rule::BrkPb => {
            let Some(breakout) = lanes.d1.iter().find(|bar| {
                bar.ts_ns() >= lines.detected_at_ns
                    && price_raw(bar.close(), lane).is_ok_and(|close| close > e)
            }) else {
                return Ok(Some(Verdict {
                    arm: false,
                    fire: false,
                    records,
                }));
            };
            records.push(("brk_pb", 1));
            let band_top = e + atr / 2;
            let arm = close <= band_top;
            let since = after(lanes.confirm, breakout.ts_ns().max(lines.ready_at_ns));
            let Some(touch) = since
                .iter()
                .position(|bar| price_raw(bar.low(), lane).is_ok_and(|low| low <= band_top))
            else {
                return Ok(Some(chase_gate(rule, lines, lanes, arm, false, records)?));
            };
            let fire = match confirm::reclaim(&since[touch..], lines.invalidation, lines.buffer_bp)?
            {
                Decision::Confirmed(_) => true,
                Decision::Invalidated(_) => {
                    records.push(("reclaim_invalidated", 1));
                    false
                }
                Decision::NotYet => false,
                Decision::Unknown(_) => return Ok(None),
            };
            (arm, fire)
        }
        Rule::Ret => {
            let arm = close <= e + atr;
            let since = after(lanes.confirm, lines.ready_at_ns);
            let fire =
                match confirm::retest_hold(since, lines.entry, RETEST_TOUCH_BP, lines.buffer_bp)? {
                    Decision::Confirmed(_) => true,
                    Decision::Invalidated(_) | Decision::NotYet => false,
                    Decision::Unknown(_) => return Ok(None),
                };
            (arm, fire)
        }
        Rule::Mom { anchor_bar_ns } => {
            let fire = lanes.price.iter().any(|bar| {
                bar.ts_ns() >= anchor_bar_ns
                    && price_raw(bar.close(), lane).is_ok_and(|close| close >= e)
            });
            (fire, fire)
        }
        Rule::Evt(_) => unreachable!("decided above"),
    };
    Ok(Some(chase_gate(rule, lines, lanes, arm, fire, records)?))
}

/// Whether a PB-BRK candidate's breakout is confirmed: a completed D1 bar that began at or after
/// ready closed over `entry` — from then on it trades as PB-BRK-PB (STR-32 §2: the first
/// pullback after the breakout), never chasing the run. A lane on another scale is not confirmed.
pub fn breakout_confirmed(entry: Price, ready_at_ns: i64, d1: &[Bar]) -> bool {
    let lane = entry.scale();
    let e = i128::from(entry.raw());
    d1.iter().any(|bar| {
        bar.ts_ns() >= ready_at_ns && price_raw(bar.close(), lane).is_ok_and(|close| close > e)
    })
}

/// The feasibility gate of a marketable rule (module doc): no fire while the latest price close
/// is above `anchor × (1 + chase)`, recorded — the anchor `E`, PB-BRK-PB's its touch line
/// `E + ⌊ATR / 2⌋` (lead 6e D8 2026-10-14 [U]: the rule fires on a pullback into the band over
/// `E`, so a chase cap on `E` held every high-ATR name's reclaim back; the host's order limit is
/// the same, `stock-host` `plan.rs` `chase_anchor`).
fn chase_gate(
    rule: Rule,
    lines: &Lines,
    lanes: &Lanes<'_>,
    arm: bool,
    fire: bool,
    mut records: Vec<Record>,
) -> Result<Verdict, KernelError> {
    if !fire || !rule.marketable() {
        return Ok(Verdict { arm, fire, records });
    }
    let Some(latest) = lanes.price.last() else {
        return Ok(Verdict { arm, fire, records });
    };
    let close = on_lane(latest.close(), lines.entry.scale())?;
    let anchor = match rule {
        Rule::BrkPb => i128::from(lines.entry.raw()) + i128::from(lines.atr.raw()) / 2,
        _ => i128::from(lines.entry.raw()),
    };
    let cap = anchor * (BP_PER_UNIT + i128::from(lines.chase_bp));
    if close * BP_PER_UNIT > cap {
        records.push(("chase_exceeded", 1));
        return Ok(Verdict {
            arm,
            fire: false,
            records,
        });
    }
    Ok(Verdict { arm, fire, records })
}

/// The bars that began at or after `since_ns`.
fn after(bars: &[Bar], since_ns: i64) -> &[Bar] {
    let start = bars.partition_point(|bar| bar.ts_ns() < since_ns);
    &bars[start..]
}

/// Whether bar `at` of `bars` carries the largest volume of `bars[..=at]`.
fn climax_at(bars: &[Bar], at: usize) -> bool {
    let volume = bars[at].volume();
    bars[..=at].iter().all(|bar| bar.volume() <= volume)
}

/// `(close − low) / (high − low)` in ppm; 1 000 000 for a bar with no range.
fn close_location_ppm(bar: &Bar, lane: u8) -> Result<i64, KernelError> {
    let high = price_raw(bar.high(), lane)?;
    let low = price_raw(bar.low(), lane)?;
    let close = price_raw(bar.close(), lane)?;
    if high <= low {
        return Ok(1_000_000);
    }
    i64::try_from((close - low) * 1_000_000 / (high - low)).map_err(|_| KernelError::Overflow)
}

/// `level × (1 − b)` as an integer on the level's scale.
fn below_buffer(level: Price, buffer_bp: u32) -> Result<i128, KernelError> {
    let b = i128::from(buffer_bp);
    if b >= BP_PER_UNIT {
        return Err(KernelError::InvalidParameter {
            name: "buffer_bp",
            reason: format!("must be under {BP_PER_UNIT} bp, got {buffer_bp}"),
        });
    }
    Ok(i128::from(level.raw()) * (BP_PER_UNIT - b) / BP_PER_UNIT)
}

/// A bar price on the lane's scale, exactly; another scale is refused.
fn price_raw(price: Price, lane: u8) -> Result<i128, KernelError> {
    if price.scale() != lane {
        return Err(KernelError::InvalidParameter {
            name: "bar",
            reason: format!("a bar price on scale {}, the lane is {lane}", price.scale()),
        });
    }
    Ok(i128::from(price.raw()))
}

fn on_lane(price: Price, lane: u8) -> Result<i128, KernelError> {
    price_raw(price, lane)
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIN: i64 = 60_000_000_000;
    const OPEN: i64 = 1_000 * MIN;

    fn p(raw: i64) -> Price {
        Price::new(raw, 0).expect("price")
    }

    fn bar(minute: i64, o: i64, h: i64, l: i64, c: i64) -> Bar {
        Bar::new(OPEN + minute * MIN, p(o), p(h), p(l), p(c), 1_000).expect("bar")
    }

    fn lines() -> Lines {
        Lines {
            entry: p(10_000),
            invalidation: p(9_500),
            hard_stop: p(9_300),
            atr: p(400),
            ready_at_ns: OPEN - MIN,
            detected_at_ns: OPEN - MIN,
            buffer_bp: 50,
            chase_bp: 300,
        }
    }

    fn run(rule: Rule, price: &[Bar]) -> Verdict {
        let lanes = Lanes {
            price,
            confirm: &[],
            d1: &[],
            session: None,
        };
        decide(rule, &lines(), &lanes)
            .expect("decides")
            .expect("known")
    }

    #[test]
    fn brk_fires_on_one_close_over_the_pivot_and_records_the_rest() {
        let verdict = run(Rule::Brk, &[bar(0, 9_900, 10_060, 9_890, 10_050)]);
        assert!(verdict.arm && verdict.fire);
        // (10,050 − 9,890) / (10,060 − 9,890) = 160 / 170.
        assert_eq!(verdict.records, vec![("close_location_ppm", 941_176)]);
        let below = run(Rule::Brk, &[bar(0, 9_900, 10_000, 9_890, 10_000)]);
        assert!(below.arm && !below.fire, "at the pivot is not over it");
    }

    /// Review C X3: past the chase cap (10,300) the marketable limit would rest under the
    /// market, so the rule does not fire and records why.
    #[test]
    fn a_marketable_rule_waits_past_its_chase_cap() {
        let verdict = run(Rule::Brk, &[bar(0, 10_000, 10_400, 10_000, 10_350)]);
        assert!(!verdict.fire);
        assert!(verdict.records.contains(&("chase_exceeded", 1)));
        let resting = run(Rule::PullLimit, &[bar(0, 10_000, 10_400, 10_000, 10_350)]);
        assert!(resting.fire, "a resting limit has no chase cap");
    }

    /// PB-MOM fires on the anchor's own bar: no one-bar lag (02, 2026-10-13).
    #[test]
    fn mom_fires_on_the_anchor_bar() {
        let price = [
            bar(0, 9_950, 9_990, 9_940, 9_980),
            bar(1, 9_980, 10_020, 9_970, 10_010),
        ];
        let rule = Rule::Mom {
            anchor_bar_ns: OPEN + MIN,
        };
        assert!(run(rule, &price).fire);
        let later = Rule::Mom {
            anchor_bar_ns: OPEN + 2 * MIN,
        };
        assert!(!run(later, &price).fire);
    }

    /// Lead 46 C2 review 2: PB-BRK-PB counts the breakout from the pair's detection, not from
    /// the scenario's attach — a scenario attached after the breakout day (ready at the open)
    /// arms on the pullback into the band (≤ 10,200) and fires on the M5 reclaim; counted from
    /// ready it would never arm.
    #[test]
    fn brk_pb_counts_the_breakout_from_the_detection() {
        const DAY: i64 = 1_440 * MIN;
        let d1 = [Bar::new(
            OPEN - 2 * DAY,
            p(9_950),
            p(10_150),
            p(9_900),
            p(10_100),
            1_000,
        )
        .expect("the breakout day")];
        let price = [bar(0, 10_250, 10_260, 10_140, 10_150)];
        let confirm = [
            bar(0, 10_250, 10_260, 10_180, 10_190),
            bar(5, 10_190, 10_300, 10_185, 10_290),
        ];
        let lanes = Lanes {
            price: &price,
            confirm: &confirm,
            d1: &d1,
            session: None,
        };
        let after_breakout = Lines {
            ready_at_ns: OPEN,
            detected_at_ns: OPEN - 3 * DAY,
            ..lines()
        };
        let verdict = decide(Rule::BrkPb, &after_breakout, &lanes)
            .expect("decides")
            .expect("known");
        assert!(verdict.arm && verdict.fire, "{verdict:?}");
        assert!(verdict.records.contains(&("brk_pb", 1)));
        let from_ready = Lines {
            detected_at_ns: OPEN,
            ..after_breakout
        };
        let verdict = decide(Rule::BrkPb, &from_ready, &lanes)
            .expect("decides")
            .expect("known");
        assert!(!verdict.arm && !verdict.fire);
    }

    /// Lead 6e D8 (2026-10-14) [U]: PB-BRK-PB's chase cap is on its touch line — (E + ATR/2) ×
    /// 1.03 = 10,200 × 1.03 = 10,506 — so a reclaim printing 10,400 (over E × 1.03 = 10,300, which
    /// held it back before) fires, and one printing 10,550 waits, `chase_exceeded`.
    #[test]
    fn brk_pbs_chase_cap_is_on_its_touch_line() {
        const DAY: i64 = 1_440 * MIN;
        let d1 = [Bar::new(
            OPEN - 2 * DAY,
            p(9_950),
            p(10_150),
            p(9_900),
            p(10_100),
            1_000,
        )
        .expect("the breakout day")];
        let confirm = [
            bar(0, 10_250, 10_260, 10_180, 10_190),
            bar(5, 10_190, 10_300, 10_185, 10_290),
        ];
        let touch = Lines {
            ready_at_ns: OPEN,
            detected_at_ns: OPEN - 3 * DAY,
            ..lines()
        };
        let at = |close: i64| {
            let price = [bar(0, close, close, close, close)];
            let lanes = Lanes {
                price: &price,
                confirm: &confirm,
                d1: &d1,
                session: None,
            };
            decide(Rule::BrkPb, &touch, &lanes)
                .expect("decides")
                .expect("known")
        };
        let within = at(10_400);
        assert!(within.fire, "{within:?}");
        assert!(!within.records.contains(&("chase_exceeded", 1)));
        let past = at(10_550);
        assert!(!past.fire, "{past:?}");
        assert!(past.records.contains(&("chase_exceeded", 1)));
    }
}
