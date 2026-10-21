//! The playbook trigger table (`plan/impl/STR-32-playbooks.md` §2, rule [`PLAYBOOK_ENTRY_RULE`];
//! `plan/FIX-1021.md` §2-2): whether a playbook candidate may **arm** and **fire** on its price
//! lane (`entry.price_tf`, M1). It wraps the STR-31 timings (`setup_entry`) for `PB-EVT` and
//! replaces them for every other playbook; the T codes stay on the discovery side.
//!
//! **The scenario's order rests at `E` (정민님 2026-10-21, FIX-1021 O1·O3).** A pullback, a
//! retest, a reversal and the pullback after a confirmed breakout buy with a limit at `E` placed
//! before the session (the planner's resting entry) — no confirmation bar, no reclaim, no wait on
//! a close: the exchange fills the limit when the price comes to it. Only a breakout before its
//! D1 confirmation waits for the price, and then for one print at or over `E` in the session, not
//! a bar's close. What stays is feasibility: the breakout's marketable limit does not fire while
//! the price is past its chase cap (`E × (1 + chase)`) — the limit would rest under the market
//! and fill only on a failed move (review C X3) — and says so (`chase_exceeded`). Every other
//! reading is a [`Record`] on the decision row, never a filter.
//!
//! | rule | arm | fire | records |
//! |---|---|---|---|
//! | [`Rule::Resting`] (PB-PULL on every timing, PB-RET, PB-REV) | = fire | the latest price is over `X × (1 − b)`; no price held = true (the limit rests before the session's first print) | — |
//! | [`Rule::BrkPb`] (PB-BRK-PB) | = fire | a completed D1 close `> E` since the pair's detection (the confirmed breakout; [`Lines::detected_at_ns`]), and as `Resting` | `brk_pb` |
//! | [`Rule::Brk`] (PB-BRK) | latest price `≥ E − 0.5 ATR` | a print at or over `E` in the current regular session, at or after ready: the live print ([`Lanes::tick`], `high ≥ E`) or a completed price bar's high — never a bar's close; outside a regular session false | `close_location_ppm` of the first such price bar (`(close − low) / (high − low)`), when a bar holds it |
//! | [`Rule::Evt`] (PB-EVT) | `setup_entry::arm_fire` of its timing | the same | — |
//! | [`Rule::Mom`] (PB-MOM) | = fire | a completed price bar that began at or after the anchor bar's start closed `≥ E` (the anchor bar itself counts) | — |
//!
//! The **latest price** is the live print's last price when it is no older than the latest price
//! bar, else that bar's close. `Brk`, `Mom` and `Evt` but T4 are marketable ([`Rule::marketable`]):
//! their fire is withheld while the latest price is above `E × (1 + chase_bp)` ([`Lines::chase_bp`],
//! the planner's cap for the pair), recorded `chase_exceeded` = 1. The resting rules have no cap: the
//! limit is `E` itself.
//!
//! **Unknown is not false.** `Ok(None)` = the held bars cannot decide: PB-BRK without any price
//! (no bar, no print), PB-MOM without a price bar, a timing kernel's own unknown. The caller makes the slot `MISSING`. A resting
//! rule always decides — its order needs no intraday bar. `x_broken` stays `setup_entry::x_broken`.
//!
//! Exactness: every price is on the lane's one scale (the factory writes `E`, `X`, `H` there),
//! compared as integers; the ATR is the D1 ATR as a price delta on that scale.

use stock_domain::numeric::Price;

use crate::bar::{Bar, check_series};
use crate::error::KernelError;
use crate::screen::setups::Timing;
use crate::structure::setup_entry::{self, SessionPosition};

/// Rule version of this module (bump on any change of a rule or constant).
/// `.2026-10-21.1` (FIX-1021 §2-2): the reclaim, the retest hold and the band touch are gone —
/// PB-PULL, PB-RET, PB-REV and PB-BRK-PB rest at `E`; PB-BRK fires on a print at `E`.
pub const PLAYBOOK_ENTRY_RULE: &str = "playbook-entry.2026-10-21.1";

const BP_PER_UNIT: i128 = 10_000;

/// The trigger rule of a candidate (module doc table).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rule {
    /// PB-PULL, PB-RET, PB-REV: the resting limit at `E`.
    Resting,
    /// PB-BRK: a print at or over the pivot in the session.
    Brk,
    /// PB-BRK-PB: after the D1 breakout, the resting limit at `E`.
    BrkPb,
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
            Rule::Resting | Rule::BrkPb | Rule::Evt(Timing::LimitAtLine)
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
    /// Completed price-TF bars (M1), oldest first.
    pub price: &'a [Bar],
    /// Completed D1 bars, oldest first.
    pub d1: &'a [Bar],
    /// The regular session the decision instant falls in.
    pub session: Option<SessionPosition>,
    /// The instrument's latest live print, when the caller holds one it may decide on.
    pub tick: Option<Tick>,
}

/// The instrument's latest live print (the host's `OHLCV.S1`, the tape's one-second bar), on the
/// lane's price scale: what PB-BRK fires on without waiting for a bar to complete.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tick {
    /// Its instant, UTC ns.
    pub at_ns: i64,
    /// Its highest price.
    pub high: Price,
    /// Its last price.
    pub close: Price,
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
    let x_floor = below_buffer(lines.invalidation, lines.buffer_bp)?;
    let e = i128::from(lines.entry.raw());
    let mut records = Vec::new();
    let (arm, fire) = match rule {
        Rule::Evt(timing) => {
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
            (verdict.arm, verdict.fire)
        }
        Rule::Resting => {
            let rests = resting(lanes, lane, x_floor)?;
            (rests, rests)
        }
        Rule::BrkPb => {
            let confirmed = lanes.d1.iter().any(|bar| {
                bar.ts_ns() >= lines.detected_at_ns
                    && price_raw(bar.close(), lane).is_ok_and(|close| close > e)
            });
            if !confirmed {
                return Ok(Some(Verdict {
                    arm: false,
                    fire: false,
                    records,
                }));
            }
            records.push(("brk_pb", 1));
            let rests = resting(lanes, lane, x_floor)?;
            (rests, rests)
        }
        Rule::Brk => {
            let Some(close) = latest_price(lanes, lane)? else {
                return Ok(None);
            };
            let atr = i128::from(lines.atr.raw());
            let arm = 2 * close >= 2 * e - atr;
            let (mut touch, mut printed) = (None, false);
            if let Some(session) = lanes.session {
                let since = session.open_ns.max(lines.ready_at_ns);
                for bar in after(lanes.price, since) {
                    if price_raw(bar.high(), lane)? >= e {
                        touch = Some(bar);
                        break;
                    }
                }
                if let Some(tick) = lanes.tick {
                    printed = tick.at_ns >= since && price_raw(tick.high, lane)? >= e;
                }
            }
            if let Some(bar) = touch {
                records.push(("close_location_ppm", close_location_ppm(bar, lane)?));
            }
            (arm, touch.is_some() || printed)
        }
        Rule::Mom { anchor_bar_ns } => {
            if lanes.price.is_empty() {
                return Ok(None);
            }
            let fire = lanes.price.iter().any(|bar| {
                bar.ts_ns() >= anchor_bar_ns
                    && price_raw(bar.close(), lane).is_ok_and(|close| close >= e)
            });
            (fire, fire)
        }
    };
    chase_gate(rule, lines, lanes, arm, fire, records).map(Some)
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

/// A resting limit at `E` (module doc): the latest price over `X × (1 − b)`, or no price held.
fn resting(lanes: &Lanes<'_>, lane: u8, x_floor: i128) -> Result<bool, KernelError> {
    Ok(latest_price(lanes, lane)?.is_none_or(|price| price > x_floor))
}

/// The latest price (module doc): the live print's last price when it is no older than the latest
/// price bar, else that bar's close; `None` without either.
fn latest_price(lanes: &Lanes<'_>, lane: u8) -> Result<Option<i128>, KernelError> {
    let bar = lanes.price.last();
    match (lanes.tick, bar) {
        (Some(tick), Some(bar)) if tick.at_ns < bar.ts_ns() => {
            price_raw(bar.close(), lane).map(Some)
        }
        (Some(tick), _) => price_raw(tick.close, lane).map(Some),
        (None, Some(bar)) => price_raw(bar.close(), lane).map(Some),
        (None, None) => Ok(None),
    }
}

/// The feasibility gate of a marketable rule (module doc): no fire while the latest price close
/// is above `E × (1 + chase)`, recorded.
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
    let Some(close) = latest_price(lanes, lines.entry.scale())? else {
        return Ok(Verdict { arm, fire, records });
    };
    let cap = i128::from(lines.entry.raw()) * (BP_PER_UNIT + i128::from(lines.chase_bp));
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

#[cfg(test)]
mod tests {
    use super::*;

    const MIN: i64 = 60_000_000_000;
    const DAY: i64 = 1_440 * MIN;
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

    fn in_session() -> Option<SessionPosition> {
        Some(SessionPosition {
            open_ns: OPEN,
            after_ready: 1,
        })
    }

    fn on(rule: Rule, price: &[Bar], d1: &[Bar], session: Option<SessionPosition>) -> Verdict {
        let lanes = Lanes {
            price,
            d1,
            session,
            tick: None,
        };
        decide(rule, &lines(), &lanes)
            .expect("decides")
            .expect("known")
    }

    fn run(rule: Rule, price: &[Bar]) -> Verdict {
        on(rule, price, &[], in_session())
    }

    /// FIX-1021 §2-2: a pullback, retest or reversal rests its limit at E — it fires before the
    /// session's first bar and wherever the price is over X less the buffer (8 955 is X × 0.995 =
    /// 9 452.5 → 9 452), never on a confirmation bar.
    #[test]
    fn a_resting_rule_fires_without_an_intraday_bar() {
        let none = on(Rule::Resting, &[], &[], None);
        assert!(none.arm && none.fire, "{none:?}");
        let far = run(Rule::Resting, &[bar(0, 10_900, 11_000, 10_850, 10_950)]);
        assert!(far.fire, "a limit at E rests under any price: {far:?}");
        let at_floor = run(Rule::Resting, &[bar(0, 9_500, 9_500, 9_452, 9_452)]);
        assert!(!at_floor.arm && !at_floor.fire, "{at_floor:?}");
        let over = run(Rule::Resting, &[bar(0, 9_500, 9_500, 9_453, 9_453)]);
        assert!(over.fire, "{over:?}");
        assert!(over.records.is_empty());
    }

    /// FIX-1021 §2-2: a breakout fires on one print at or over E in the session — the bar's high,
    /// not its close — and stays fired after the price falls back.
    #[test]
    fn brk_fires_on_a_print_at_the_pivot_in_the_session() {
        let verdict = run(Rule::Brk, &[bar(0, 9_900, 10_000, 9_890, 9_950)]);
        assert!(verdict.arm && verdict.fire, "{verdict:?}");
        // (9,950 − 9,890) / (10,000 − 9,890) = 60 / 110.
        assert_eq!(verdict.records, vec![("close_location_ppm", 545_454)]);
        let fell_back = run(
            Rule::Brk,
            &[
                bar(0, 9_900, 10_010, 9_890, 9_950),
                bar(1, 9_950, 9_960, 9_800, 9_820),
            ],
        );
        assert!(fell_back.fire, "{fell_back:?}");
        let below = run(Rule::Brk, &[bar(0, 9_900, 9_999, 9_890, 9_990)]);
        assert!(below.arm && !below.fire, "{below:?}");
    }

    /// A touch before the session's open or outside a regular session does not fire; no price bar
    /// at all cannot decide.
    #[test]
    fn brk_reads_the_current_session_only() {
        let yesterday =
            [Bar::new(OPEN - DAY, p(9_900), p(10_100), p(9_890), p(9_950), 10).expect("bar")];
        let verdict = run(Rule::Brk, &yesterday);
        assert!(!verdict.fire, "{verdict:?}");
        let closed = on(Rule::Brk, &[bar(0, 9_900, 10_050, 9_890, 9_990)], &[], None);
        assert!(!closed.fire, "{closed:?}");
        let lanes = Lanes {
            price: &[],
            d1: &[],
            session: in_session(),
            tick: None,
        };
        assert_eq!(decide(Rule::Brk, &lines(), &lanes), Ok(None));
    }

    /// FIX-1021 §2-2: the live print fires PB-BRK before its minute completes — a print at E in the
    /// session, with no price bar at or over it; a print before the session's open does not; past
    /// the chase cap (10,300) the print's last price holds the fire back.
    #[test]
    fn brk_fires_on_the_live_print() {
        let fired = |tick: Tick, price: &[Bar]| {
            let lanes = Lanes {
                price,
                d1: &[],
                session: in_session(),
                tick: Some(tick),
            };
            decide(Rule::Brk, &lines(), &lanes)
                .expect("decides")
                .expect("known")
        };
        let below = [bar(0, 9_900, 9_990, 9_890, 9_980)];
        let print = |at_ns: i64, high: i64, close: i64| Tick {
            at_ns,
            high: p(high),
            close: p(close),
        };
        let verdict = fired(print(OPEN + 90_000_000_000, 10_010, 10_005), &below);
        assert!(verdict.arm && verdict.fire, "{verdict:?}");
        assert!(verdict.records.is_empty(), "no bar holds the touch");
        let verdict = fired(print(OPEN + 90_000_000_000, 10_010, 10_005), &[]);
        assert!(verdict.fire, "a print alone decides: {verdict:?}");
        let early = fired(print(OPEN - MIN, 10_010, 10_005), &below);
        assert!(!early.fire, "{early:?}");
        let chased = fired(print(OPEN + 90_000_000_000, 10_400, 10_350), &below);
        assert!(!chased.fire && chased.records.contains(&("chase_exceeded", 1)));
    }

    /// Review C X3: past the chase cap (10,300) the marketable limit would rest under the
    /// market, so the rule does not fire and records why; a resting rule has no cap.
    #[test]
    fn a_marketable_rule_waits_past_its_chase_cap() {
        let verdict = run(Rule::Brk, &[bar(0, 10_000, 10_400, 10_000, 10_350)]);
        assert!(!verdict.fire);
        assert!(verdict.records.contains(&("chase_exceeded", 1)));
        let resting = run(Rule::Resting, &[bar(0, 10_000, 10_400, 10_000, 10_350)]);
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
    /// the scenario's attach — a scenario attached after the breakout day rests its limit at E
    /// (FIX-1021: no band touch, no reclaim); counted from ready there is no breakout yet.
    #[test]
    fn brk_pb_counts_the_breakout_from_the_detection_and_rests_at_e() {
        let d1 = [Bar::new(
            OPEN - 2 * DAY,
            p(9_950),
            p(10_150),
            p(9_900),
            p(10_100),
            1_000,
        )
        .expect("the breakout day")];
        let price = [bar(0, 10_250, 10_600, 10_240, 10_550)];
        let after_breakout = Lines {
            ready_at_ns: OPEN,
            detected_at_ns: OPEN - 3 * DAY,
            ..lines()
        };
        let lanes = Lanes {
            price: &price,
            d1: &d1,
            session: in_session(),
            tick: None,
        };
        let verdict = decide(Rule::BrkPb, &after_breakout, &lanes)
            .expect("decides")
            .expect("known");
        assert!(verdict.arm && verdict.fire, "{verdict:?}");
        assert_eq!(verdict.records, vec![("brk_pb", 1)]);
        let from_ready = Lines {
            detected_at_ns: OPEN,
            ..after_breakout
        };
        let verdict = decide(Rule::BrkPb, &from_ready, &lanes)
            .expect("decides")
            .expect("known");
        assert!(!verdict.arm && !verdict.fire);
    }
}
