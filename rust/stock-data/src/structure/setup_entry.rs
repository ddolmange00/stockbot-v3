//! Entry kernels of the setup packages (`plan/impl/STR-31-setups.md` §4, rule
//! [`SETUP_ENTRY_RULE`]): the six entry timings of [`crate::screen::setups`]
//! as `setup_arm` / `setup_fire` verdicts, plus `setup_needs_rvol` and
//! `setup_x_broken`, over a candidate's frozen scenario ([`Scenario`]: `E`,
//! `X`, `H` as the setup factory rounded them, its ready instant and the
//! package's `invalidation_confirm_buffer_bps`), the completed bars the caller
//! holds and the calendar's answer for the decision instant ([`Held`]). Pure:
//! no clock, no calendar lookup, no I/O.
//!
//! | T | `setup_fire` | `setup_arm` |
//! |---|---|---|
//! | T1 open range | the latest completed M1 bar began in `[open + 5 min, open + 30 min)` of a regular session that opened at or after ready, and a bar of that window up to it reached `max(E, ORH)` — ORH = the highest high of the bars that began in `[open, open + 5 min)` | = fire |
//! | T2 line cross | latest trigger-TF close `>= E` ([`resistance_break`]) | close `>= E × 1.001` ([`level_respect`]) |
//! | T3 close confirm | in a regular session that opened at or after ready, the latest completed D1 close `>= E` and `>= X × (1 − b)` | = fire |
//! | T4 limit at line | latest trigger-TF close `<= E × 1.01` ([`T4_BAND_BP`]) and `> X × (1 − b)` | = fire |
//! | T5 signal bar | a completed trigger-TF bar that began at or after ready had `high >= E` | = fire |
//! | T6 at close | the decision instant is in the first regular session that opened at or after ready | = fire |
//!
//! `b` = `invalidation_confirm_buffer_bps` / 10 000. Orders (chase caps, the
//! T4 limit at `E`, next-session stamps, one order per session) are the
//! planner's; this module only answers whether the candidate may arm and fire.
//!
//! **Arm = fire except T2.** The guard VM triggers only when `can_arm` and
//! `can_trigger` both hold (`stock_strategy::eval` `classify`), and a step that
//! arms is stepped again on the same input, so a timing with one condition
//! arms and fires on the same view. T2 keeps S04's two conditions (arm on the
//! 0.1 % clean break, fire on the line). T6's one shot needs no memory here: a
//! T6 candidate is not stepped once triggered, and from the second session
//! after ready it never fires again.
//!
//! **`setup_x_broken`** ([`x_broken`]): a completed D1 bar that began at or
//! after ready closed under `X × (1 − b)`, or a completed trigger-TF bar that
//! began at or after ready traded at or under `H`. "Since ready" on both lanes:
//! the D1 bar the setup was judged on is not re-judged (the screen admitted it,
//! with its own 0.5 % buffer), and a break on a bar no view saw still counts.
//!
//! **The T4 entry hold** ([`hold_pressure`], rule [`SETUP_HOLD_RULE`],
//! `plan/impl/STR-31-setups.md` v1.15-b §4 'T4 entry hold'): over the current
//! regular session's completed trigger-TF bars after ready, a **pressure bar**
//! `p` closes lower than each of the `n` bars before it in turn
//! (`close[p−n] > … > close[p]`, `n` = the package's
//! `anticipatory_confirm_bars`) inside the approach zone (`close[p] ≤ E + zone`)
//! and above `X`; a **release bar** `r > p` closes above the previous bar's high
//! or rises (`close > open`) without a new low (`low ≥` the previous low). The
//! verdict is "a pressure bar with no release bar after the last one" — the
//! session RVOL half of the hold is the caller's (a session fact, not a bar).
//! Stateless: the next session's bars start unheld.
//!
//! **Unknown is not false.** `Ok(None)` = the held bars cannot decide: no bar
//! at all, a "since ready" window the lane no longer covers (its oldest held
//! bar began after ready) with nothing found, an opening range the lane does
//! not cover or that holds no bar. The caller makes the slot `MISSING`.
//! Outside a regular session (`session: None`, the calendar's answer) T1, T3
//! and T6 are decided `false`.
//!
//! Exactness: every comparison is in integers at the operands' common (larger)
//! scale (`i128`, never rounded), as [`crate::structure::breakout_geometry`];
//! a non-positive price, `H < X < E` violated, a buffer of 100 % or more, an
//! unordered or mixed-scale lane and an intermediate that leaves `i128` are
//! [`KernelError`]s, never verdicts.

use stock_domain::numeric::Price;

use crate::bar::{Bar, check_series};
use crate::error::KernelError;
use crate::screen::setups::Timing;
use crate::structure::breakout_geometry::{level_respect, resistance_break};

/// Rule version of this module (bump on any change of a rule or constant).
pub const SETUP_ENTRY_RULE: &str = "setup-entry.2026-10-11.1";

/// Rule version of the T4 entry hold ([`hold_pressure`], [`hold_lane`]; bump on any change).
/// `.2026-10-19.1` (FLOW-1018 §1-9, lead 10-19): the hold's window is time, not a bar count
/// ([`hold_lane`]).
pub const SETUP_HOLD_RULE: &str = "setup-hold.2026-10-19.1";

/// The narrowest bar the T4 hold judges its pressure on, minutes `[U]` (FLOW-1018 §1-9, lead
/// 10-19): a finer trigger lane's hold reads the completed 15-minute lane, so a run of falling
/// closes means the same stretch of time on every lane.
pub const HOLD_BAR_MINUTES: u32 = 15;

/// The T4 hold's lane and run for a package whose trigger lane is `trigger_minutes` wide and
/// whose run is `falling` of those bars (`anticipatory_confirm_bars`): its window is `falling ×
/// trigger_minutes` minutes, judged on bars `max(trigger_minutes, HOLD_BAR_MINUTES)` wide —
/// `(bar minutes, ⌈window / bar minutes⌉ falling closes, at least one)`. An M15 package's three
/// closes stay three M15 closes; an M1 package's forty-five (the same 45 minutes) become three
/// M15 closes, not forty-five M1 ones.
pub const fn hold_lane(trigger_minutes: u32, falling: u32) -> (u32, u32) {
    let width = if trigger_minutes > HOLD_BAR_MINUTES {
        trigger_minutes
    } else {
        HOLD_BAR_MINUTES
    };
    let window = falling.saturating_mul(trigger_minutes);
    let run = window.div_ceil(width);
    (width, if run == 0 { 1 } else { run })
}

const NS_PER_MINUTE: i64 = 60_000_000_000;

/// T1: the opening range is the bars that began in the session's first five minutes.
pub const T1_RANGE_NS: i64 = 5 * NS_PER_MINUTE;

/// T1: the window closes 30 minutes after the open (exclusive): KR 09:05–09:30,
/// US 09:35–10:00 ET.
pub const T1_WINDOW_END_NS: i64 = 30 * NS_PER_MINUTE;

/// T4: how far over `E` the latest close may sit for the limit at `E` to rest —
/// 100 bp, the pullback band (`STRATEGY.md` §5-1; the host's
/// `LEG_ARMING_BAND_BP`).
pub const T4_BAND_BP: i64 = 100;

/// Basis points per unit (`10 000 bp = 100 %`).
const BP_PER_UNIT: i64 = 10_000;

/// Where the decision instant sits in the market calendar, relative to the
/// candidate's ready instant — the caller's calendar fact.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SessionPosition {
    /// Open of the regular session the decision instant falls in (UTC ns).
    pub open_ns: i64,
    /// Which regular session that is among those that opened at or after
    /// `ready_at_ns`: `0` = it opened before ready, `1` = the first one, `2` =
    /// the second, …
    pub after_ready: u32,
}

/// A candidate's frozen scenario as the entry rules read it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Scenario {
    /// `E`, on the tick grid (the factory rounds it).
    pub entry: Price,
    /// `X`.
    pub invalidation: Price,
    /// `H`.
    pub hard_stop: Price,
    /// When the candidate became ready (UTC ns).
    pub ready_at_ns: i64,
    /// The package's `invalidation_confirm_buffer_bps`.
    pub buffer_bp: u32,
}

impl Scenario {
    /// Refuses a non-positive price, `H < X < E` violated, or a buffer of
    /// 100 % or more.
    pub fn validate(&self) -> Result<(), KernelError> {
        buffer(self.buffer_bp)?;
        let [e, x, h] = common([
            ("entry", self.entry),
            ("invalidation", self.invalidation),
            ("hard_stop", self.hard_stop),
        ])?;
        if !(h < x && x < e) {
            return Err(KernelError::InvalidParameter {
                name: "scenario",
                reason: format!(
                    "needs hard stop < invalidation < entry, got H {:?} X {:?} E {:?}",
                    self.hard_stop, self.invalidation, self.entry
                ),
            });
        }
        Ok(())
    }
}

/// What the caller holds at the decision instant.
#[derive(Clone, Copy, Debug)]
pub struct Held<'a> {
    /// Completed bars of the candidate's trigger timeframe, oldest first,
    /// labelled at their interval start (M1 for T1).
    pub trigger: &'a [Bar],
    /// Completed D1 bars, oldest first, labelled at their interval start.
    pub d1: &'a [Bar],
    /// The regular session the decision instant falls in; `None` = in none.
    pub session: Option<SessionPosition>,
}

/// The two entry verdicts of one view.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ArmFire {
    /// `setup_arm`.
    pub arm: bool,
    /// `setup_fire`.
    pub fire: bool,
}

/// `setup_needs_rvol`: only T2 waits on the intraday volume pace.
pub fn needs_rvol(timing: Timing) -> bool {
    timing == Timing::LineCross
}

/// `setup_arm` and `setup_fire` of `timing` (module doc); `Ok(None)` when the
/// held bars cannot decide.
pub fn arm_fire(
    timing: Timing,
    scenario: &Scenario,
    held: &Held<'_>,
) -> Result<Option<ArmFire>, KernelError> {
    scenario.validate()?;
    check_series(held.trigger)?;
    check_series(held.d1)?;
    let same = |fire: Option<bool>| fire.map(|fire| ArmFire { arm: fire, fire });
    let latest_close = held.trigger.last().map(Bar::close);
    Ok(match timing {
        Timing::OpenRange => same(t1_fire(scenario.entry, held.session, held.trigger)?),
        Timing::LineCross => match latest_close {
            Some(close) => Some(ArmFire {
                arm: level_respect(close, scenario.entry)?,
                fire: resistance_break(close, scenario.entry)?,
            }),
            None => None,
        },
        Timing::CloseConfirm => same(t3_fire(
            scenario.entry,
            scenario.invalidation,
            scenario.buffer_bp,
            held.session,
            held.d1,
        )?),
        Timing::LimitAtLine => match latest_close {
            Some(close) => same(Some(t4_fire(
                close,
                scenario.entry,
                scenario.invalidation,
                scenario.buffer_bp,
            )?)),
            None => None,
        },
        Timing::SignalBar => same(t5_fire(scenario.entry, scenario.ready_at_ns, held.trigger)?),
        Timing::AtClose => same(Some(t6_fire(held.session))),
    })
}

/// `setup_x_broken` (module doc): `Some(true)` on a break since ready on either
/// lane, `Some(false)` when both lanes cover ready and neither broke, `None`
/// otherwise.
pub fn x_broken(scenario: &Scenario, held: &Held<'_>) -> Result<Option<bool>, KernelError> {
    scenario.validate()?;
    check_series(held.d1)?;
    check_series(held.trigger)?;
    let floor = BP_PER_UNIT - i64::from(scenario.buffer_bp);
    let ready = scenario.ready_at_ns;
    let mut broken = false;
    for bar in held.d1.iter().filter(|bar| bar.ts_ns() >= ready) {
        let [close, x] = common([
            ("close", bar.close()),
            ("invalidation", scenario.invalidation),
        ])?;
        broken |= times(close, BP_PER_UNIT)? < times(x, floor)?;
    }
    for bar in held.trigger.iter().filter(|bar| bar.ts_ns() >= ready) {
        let [low, h] = common([("low", bar.low()), ("hard_stop", scenario.hard_stop)])?;
        broken |= low <= h;
    }
    if broken {
        return Ok(Some(true));
    }
    Ok((covers(held.d1, ready) && covers(held.trigger, ready)).then_some(false))
}

/// T1 `setup_fire` (module doc) over the M1 lane `m1`.
pub fn t1_fire(
    entry: Price,
    session: Option<SessionPosition>,
    m1: &[Bar],
) -> Result<Option<bool>, KernelError> {
    positive("entry", entry)?;
    check_series(m1)?;
    let Some(session) = session.filter(|s| s.after_ready >= 1) else {
        return Ok(Some(false));
    };
    let Some(latest) = m1.last() else {
        return Ok(None);
    };
    let open = session.open_ns;
    let range_end = open.checked_add(T1_RANGE_NS).ok_or(KernelError::Overflow)?;
    let window_end = open
        .checked_add(T1_WINDOW_END_NS)
        .ok_or(KernelError::Overflow)?;
    if !(range_end..window_end).contains(&latest.ts_ns()) {
        return Ok(Some(false));
    }
    // The opening range is known only while the lane still holds the session from its open.
    if !covers(m1, open) {
        return Ok(None);
    }
    let scale = entry.scale().max(latest.price_scale());
    let e = widen(entry, scale)?;
    let (mut range_high, mut window_high): (Option<i128>, Option<i128>) = (None, None);
    for bar in m1 {
        let at = bar.ts_ns();
        let high = widen(positive("high", bar.high())?, scale)?;
        if (open..range_end).contains(&at) {
            range_high = Some(range_high.map_or(high, |h| h.max(high)));
        } else if (range_end..window_end).contains(&at) {
            window_high = Some(window_high.map_or(high, |h| h.max(high)));
        }
    }
    // No bar in the first five minutes: there is no opening range to clear.
    let Some(range_high) = range_high else {
        return Ok(None);
    };
    Ok(Some(window_high.is_some_and(|h| h >= e.max(range_high))))
}

/// T3 `setup_fire` (module doc) over the D1 lane `d1`.
pub fn t3_fire(
    entry: Price,
    invalidation: Price,
    buffer_bp: u32,
    session: Option<SessionPosition>,
    d1: &[Bar],
) -> Result<Option<bool>, KernelError> {
    let floor = BP_PER_UNIT - buffer(buffer_bp)?;
    positive("entry", entry)?;
    positive("invalidation", invalidation)?;
    if !session.is_some_and(|s| s.after_ready >= 1) {
        return Ok(Some(false));
    }
    let Some(last) = d1.last() else {
        return Ok(None);
    };
    let [close, e, x] = common([
        ("close", last.close()),
        ("entry", entry),
        ("invalidation", invalidation),
    ])?;
    Ok(Some(
        close >= e && times(close, BP_PER_UNIT)? >= times(x, floor)?,
    ))
}

/// T4 `setup_fire` (module doc) on the latest trigger-TF `close`.
pub fn t4_fire(
    close: Price,
    entry: Price,
    invalidation: Price,
    buffer_bp: u32,
) -> Result<bool, KernelError> {
    let floor = BP_PER_UNIT - buffer(buffer_bp)?;
    let [close, e, x] = common([
        ("close", close),
        ("entry", entry),
        ("invalidation", invalidation),
    ])?;
    let close = times(close, BP_PER_UNIT)?;
    Ok(close <= times(e, BP_PER_UNIT + T4_BAND_BP)? && close > times(x, floor)?)
}

/// T5 `setup_fire` (module doc) over the trigger lane `trigger`.
pub fn t5_fire(
    entry: Price,
    ready_at_ns: i64,
    trigger: &[Bar],
) -> Result<Option<bool>, KernelError> {
    positive("entry", entry)?;
    check_series(trigger)?;
    let mut reached = false;
    for bar in trigger.iter().filter(|bar| bar.ts_ns() >= ready_at_ns) {
        let [high, e] = common([("high", bar.high()), ("entry", entry)])?;
        reached |= high >= e;
    }
    Ok((reached || covers(trigger, ready_at_ns)).then_some(reached))
}

/// T6 `setup_fire` (module doc).
pub fn t6_fire(session: Option<SessionPosition>) -> bool {
    session.is_some_and(|s| s.after_ready == 1)
}

/// The lane still holds every bar since `since_ns`: its oldest bar began at or
/// before it.
/// The T4 entry hold's bar half (module doc, "The T4 entry hold"): whether
/// `session` — the current regular session's completed trigger-TF bars at or
/// after ready, oldest first — holds a pressure bar with no release bar after
/// the last one. `falling_closes` ≥ 1 is the run of lower closes a pressure bar
/// ends; `zone` ≥ 0 the approach zone above `E` (the caller's `hold_zone_atr ×
/// ATR`, at any scale). No bar = `false`: nothing pressed in this session yet.
pub fn hold_pressure(
    scenario: &Scenario,
    falling_closes: u32,
    zone: Price,
    session: &[Bar],
) -> Result<bool, KernelError> {
    scenario.validate()?;
    check_series(session)?;
    if falling_closes == 0 {
        return Err(KernelError::InvalidParameter {
            name: "falling_closes",
            reason: "a pressure bar ends at least one lower close".to_owned(),
        });
    }
    if zone.raw() < 0 {
        return Err(KernelError::InvalidParameter {
            name: "zone",
            reason: format!("the approach zone is not negative, got {zone:?}"),
        });
    }
    let run = usize::try_from(falling_closes).map_err(|_| KernelError::Overflow)?;
    let mut held = false;
    for (index, bar) in session.iter().enumerate() {
        if index >= run && pressure(scenario, zone, &session[index - run..=index])? {
            held = true;
        } else if held && index > 0 && release(&session[index - 1], bar)? {
            held = false;
        }
    }
    Ok(held)
}

/// `window` = the bars `p − n … p`: their closes fall bar by bar, and the last
/// one sits in the approach zone and above `X`.
fn pressure(scenario: &Scenario, zone: Price, window: &[Bar]) -> Result<bool, KernelError> {
    for pair in window.windows(2) {
        let [before, after] = common([("close", pair[0].close()), ("close", pair[1].close())])?;
        if after >= before {
            return Ok(false);
        }
    }
    let Some(last) = window.last() else {
        return Ok(false);
    };
    let [close, e, zone, x] = common([
        ("close", last.close()),
        ("entry", scenario.entry),
        ("zone", zone),
        ("invalidation", scenario.invalidation),
    ])?;
    let ceiling = e.checked_add(zone).ok_or(KernelError::Overflow)?;
    Ok(close <= ceiling && close > x)
}

/// `bar` ends the pressure: it closes above `previous`'s high, or it rises
/// without a new low.
fn release(previous: &Bar, bar: &Bar) -> Result<bool, KernelError> {
    let [close, high_before, open, low, low_before] = common([
        ("close", bar.close()),
        ("high", previous.high()),
        ("open", bar.open()),
        ("low", bar.low()),
        ("low", previous.low()),
    ])?;
    Ok(close > high_before || (close > open && low >= low_before))
}

fn covers(bars: &[Bar], since_ns: i64) -> bool {
    bars.first()
        .is_some_and(|oldest| oldest.ts_ns() <= since_ns)
}

/// `buffer_bp` as `i64`, refusing 100 % or more (`X × (1 − b)` would not be a
/// positive price).
fn buffer(buffer_bp: u32) -> Result<i64, KernelError> {
    let b = i64::from(buffer_bp);
    if b >= BP_PER_UNIT {
        return Err(KernelError::InvalidParameter {
            name: "buffer_bp",
            reason: format!("must be under {BP_PER_UNIT} bp, got {buffer_bp}"),
        });
    }
    Ok(b)
}

/// The prices as integers at their common (larger) scale, after refusing a
/// non-positive one (each labelled by its name).
fn common<const N: usize>(prices: [(&'static str, Price); N]) -> Result<[i128; N], KernelError> {
    let scale = prices.iter().map(|(_, p)| p.scale()).max().unwrap_or(0);
    let mut out = [0_i128; N];
    for (slot, (name, price)) in out.iter_mut().zip(prices) {
        *slot = widen(positive(name, price)?, scale)?;
    }
    Ok(out)
}

/// `value` unchanged, or a refusal when it is not positive.
fn positive(name: &'static str, value: Price) -> Result<Price, KernelError> {
    if value.raw() <= 0 {
        return Err(KernelError::InvalidParameter {
            name,
            reason: format!("a setup price must be positive, got raw {}", value.raw()),
        });
    }
    Ok(value)
}

/// `value` re-expressed at `scale` (`>= value.scale()`), exactly.
fn widen(value: Price, scale: u8) -> Result<i128, KernelError> {
    let factor = 10_i128
        .checked_pow(u32::from(scale - value.scale()))
        .ok_or(KernelError::Overflow)?;
    i128::from(value.raw())
        .checked_mul(factor)
        .ok_or(KernelError::Overflow)
}

/// `value × multiplier`, refusing an overflow instead of wrapping it.
fn times(value: i128, multiplier: i64) -> Result<i128, KernelError> {
    value
        .checked_mul(i128::from(multiplier))
        .ok_or(KernelError::Overflow)
}
