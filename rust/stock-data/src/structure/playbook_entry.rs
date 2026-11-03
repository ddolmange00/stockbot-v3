//! The playbook trigger table (`plan/impl/STR-32-playbooks.md` §2, rule [`PLAYBOOK_ENTRY_RULE`];
//! `plan/FIX-1021.md` §2-2): whether a playbook candidate may **arm** and **fire** on its price
//! lane (`entry.price_tf`, M1). It wraps the STR-31 timings (`setup_entry`) for `PB-EVT` and
//! replaces them for every other playbook; the T codes stay on the discovery side.
//!
//! **The scenario's order rests at `E` (정민님 2026-10-21, FIX-1021 O1·O3).** A pullback, a
//! retest, a reversal, the pullback after a confirmed breakout and — 2026-10-28 — a breakout pair
//! before its breakout (its `E` the factory's pre-breakout line inside the base, under the pivot)
//! buy with a limit at `E` placed before the session (the planner's resting entry) — no
//! confirmation bar, no reclaim, no wait on a close: the exchange fills the limit when the price
//! comes to it. The print-at-the-pivot breakout entry is gone (2026-10-28). What stays is
//! feasibility: a marketable rule (PB-MOM, PB-EVT but T4) does not fire while the price is past
//! its chase cap (`E × (1 + chase)`) — the limit would rest under the market and fill only on a
//! failed move (review C X3) — and says so (`chase_exceeded`). Every other reading is a
//! [`Record`] on the decision row, never a filter.
//!
//! | rule | arm | fire | records |
//! |---|---|---|---|
//! | [`Rule::Resting`] (PB-PULL on every timing, PB-RET, PB-REV, PB-BRK before its breakout) | = fire | the latest price is over `X × (1 − b)`; before the regular session no price held = true (the limit rests for the opening auction) | — |
//! | [`Rule::BrkPb`] (PB-BRK-PB) | = fire | a completed D1 close `> E` since the pair's detection (the confirmed breakout; [`Lines::detected_at_ns`]), and as `Resting` | `brk_pb` |
//! | [`Rule::Evt`] (PB-EVT) | `setup_entry::arm_fire` of its timing | the same | — |
//! | [`Rule::Mom`] (PB-MOM) | = fire | a completed price bar that began at or after the anchor bar's start closed `≥ E` (the anchor bar itself counts) | — |
//!
//! The **latest price** is the live print's last price when it is no older than the latest price
//! bar, else that bar's close. Inside a regular session only a print or a bar of that session
//! counts, and until the session's first one every rule is undecided (`Ok(None)`): the last
//! completed bar there is the previous session's close, not the price now (2026-11-03, 039200:
//! a reversal fired at 09:00:18 on the previous close over `X` and bought a gap 2.4 % under it).
//! `Mom` and `Evt` but T4 are marketable ([`Rule::marketable`]):
//! their fire is withheld while the latest price is above `E × (1 + chase_bp)` ([`Lines::chase_bp`],
//! the planner's cap for the pair), recorded `chase_exceeded` = 1. The resting rules have no cap: the
//! limit is `E` itself.
//!
//! **Unknown is not false.** `Ok(None)` = the held bars cannot decide: PB-MOM without a price bar,
//! a timing kernel's own unknown, any rule inside a regular session before its first print or bar.
//! The caller makes the slot `MISSING`. Before the regular session a resting rule always decides —
//! its order needs no intraday bar. `x_broken` stays `setup_entry::x_broken`.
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
    /// PB-PULL, PB-RET, PB-REV and PB-BRK before its breakout: the resting limit at `E`.
    Resting,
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
/// lane's price scale: the latest price when it is newer than the lane's last bar (module doc).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tick {
    /// Its instant, UTC ns.
    pub at_ns: i64,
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
    // Inside a regular session the previous session's close is not the price now (module doc).
    if lanes.session.is_some() && latest_price(lanes, lane)?.is_none() {
        return Ok(None);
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
/// price bar, else that bar's close; inside a regular session only the session's own print and
/// bars count; `None` without either.
fn latest_price(lanes: &Lanes<'_>, lane: u8) -> Result<Option<i128>, KernelError> {
    let open = lanes.session.map(|session| session.open_ns);
    // A bar is stamped at its start, a print at its end: one ending at the open is pre-market's.
    let bar = lanes
        .price
        .last()
        .filter(|bar| open.is_none_or(|open| bar.ts_ns() >= open));
    let tick = lanes
        .tick
        .filter(|tick| open.is_none_or(|open| tick.at_ns > open));
    match (tick, bar) {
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

    /// Review C X3: past the chase cap (10,300) a marketable limit (PB-MOM's) would rest under the
    /// market, so the rule does not fire and records why; a resting rule has no cap.
    #[test]
    fn a_marketable_rule_waits_past_its_chase_cap() {
        let mom = Rule::Mom {
            anchor_bar_ns: OPEN,
        };
        let verdict = run(mom, &[bar(0, 10_000, 10_400, 10_000, 10_350)]);
        assert!(!verdict.fire);
        assert!(verdict.records.contains(&("chase_exceeded", 1)));
        let resting = run(Rule::Resting, &[bar(0, 10_000, 10_400, 10_000, 10_350)]);
        assert!(resting.fire, "a resting limit has no chase cap");
    }

    /// 2026-11-03 (039200): inside the session the previous session's last bar (9 600, over X) is
    /// not the price at the open — every rule waits for the session's first print or bar; a print
    /// of the session under X does not fire the resting limit and its first bar over X does. Before
    /// the session the same lanes still rest the limit for the opening auction.
    #[test]
    fn inside_the_session_the_previous_close_is_not_the_latest_price() {
        let yesterday = [bar(-30, 9_600, 9_650, 9_590, 9_600)];
        let lanes = Lanes {
            price: &yesterday,
            d1: &[],
            session: in_session(),
            tick: None,
        };
        for rule in [
            Rule::Resting,
            Rule::BrkPb,
            Rule::Mom {
                anchor_bar_ns: OPEN - 31 * MIN,
            },
        ] {
            assert_eq!(
                decide(rule, &lines(), &lanes).expect("decides"),
                None,
                "{rule:?}"
            );
        }
        let gap = Lanes {
            tick: Some(Tick {
                at_ns: OPEN + 18_000_000_000,
                close: p(9_000),
            }),
            ..lanes
        };
        let held = decide(Rule::Resting, &lines(), &gap)
            .expect("decides")
            .expect("known");
        assert!(!held.arm && !held.fire, "{held:?}");
        let first = [
            bar(-30, 9_600, 9_650, 9_590, 9_600),
            bar(0, 9_600, 9_700, 9_590, 9_650),
        ];
        let over = run(Rule::Resting, &first);
        assert!(over.fire, "{over:?}");
        let before = on(Rule::Resting, &yesterday, &[], None);
        assert!(before.arm && before.fire, "{before:?}");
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
