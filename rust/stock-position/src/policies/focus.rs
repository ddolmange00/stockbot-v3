//! 집중관찰 구간 — `STRATEGY.md` §4-1 "집중관찰 구간 (K)".
//!
//! > 평소: 보유 lot 은 체결 틱(S1)으로 H 만 감시하고, 관리 격자는 닫힌 M15 로
//! > 돈다. 구간 = 각 레벨(H·X·leg·TP rung·트리거·존 경계) ± 근접폭(패키지 선언,
//! > 초기값 0.3 ATR [U]). 가격이 구간에 들어오면 `FOCUS_ENTER` 를 기록하고, 그
//! > 레벨 종류에 맞는 판단을 패키지가 선언한 상위 판단 TF … 로 한다 … 문제
//! > 없으면 `FOCUS_EXIT` 만 남기고 행동 없음. §7-1 ① 선제손절은 **X 집중관찰
//! > 구간 안에서만** 평가한다.
//!
//! This module is the pure half: which kinds of level a price is near, how a
//! lot's focus set moves, and the ① streak inside the `X` zone. Focus decides
//! **nothing that trades** — no exit, no add, no stop move; it only gates
//! which observations a unit-dependent rule (①) may count. The protective stop
//! ③ is judged on every print whatever the focus.
//!
//! # Levels
//!
//! [`LevelKind`] names every kind §4-1 lists, in the order zones are reported.
//! The caller supplies the levels it has ([`FocusLevel`]); a kind with no
//! producer yet is simply absent from the list — the slot exists so the §4-1
//! invalidation line `X` and hard stop `H` (PLAN STR-27) enter as levels, not
//! as a new mechanism.
//!
//! # Zones and transitions
//!
//! A zone is `|price − level| ≤ band`, `band = ceil(band_atr × ATR)` on the
//! price scale (rounded up: a wider band only starts the attention earlier,
//! and attention trades nothing). A lot without an ATR has no band and is in
//! no zone.
//!
//! | observation | the kinds in a zone | the rest of the focus set |
//! |---|---|---|
//! | [`Observation::Mark`] (one print) | entered | kept |
//! | [`Observation::Close`] (a completed bar's close) | entered | left |
//!
//! A print may start the attention — "어느 가격 근처로 가는지 알 수 있으니" — but
//! only a completed bar ends it, so one print bouncing over a band edge does
//! not record an exit and an entry per tick.

use stock_domain::numeric::Price;

use crate::error::PositionError;
use crate::policies::breakeven::same_scale;
use crate::policies::take_profit;
use crate::policies::{LadderStage, Ratio, Tp1Anchor};

code_enum! {
    /// The kinds of level §4-1 watches, in reporting order.
    pub enum LevelKind {
        /// `H`: the hard stop (today the stop in force).
        HardStop => "HARD_STOP",
        /// `X`: the scenario's invalidation line (today the entry-frozen
        /// structure level).
        Invalidation => "INVALIDATION",
        /// A planned or working ladder leg.
        Ladder => "LADDER",
        /// The take-profit rung still ahead.
        TakeProfit => "TAKE_PROFIT",
        /// The scenario trigger (a starter lot's planned main entry).
        Trigger => "TRIGGER",
        /// A support/resistance zone boundary.
        ZoneBoundary => "ZONE_BOUNDARY",
    }
}

code_enum! {
    /// A change of a lot's focus set.
    pub enum FocusEvent {
        /// The price came into a level's zone.
        Enter => "FOCUS_ENTER",
        /// A completed bar closed outside it again.
        Exit => "FOCUS_EXIT",
    }
}

/// What a price was.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Observation {
    /// One print: may enter a zone, never leaves one.
    Mark,
    /// A completed bar's close: enters and leaves.
    Close,
}

/// One level a lot watches.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FocusLevel {
    /// Its kind.
    pub kind: LevelKind,
    /// Its price.
    pub price: Price,
}

/// `ceil(band_atr × atr)`: the half-width of every zone, on the price scale.
///
/// # Errors
///
/// [`PositionError::Overflow`] on integer overflow.
pub fn band(band_atr: Ratio, atr: Price) -> Result<i64, PositionError> {
    band_atr.mul_ceil(atr.raw())
}

/// Whether `price` is in the zone of `level` (module doc, "Zones").
pub fn in_zone(level: Price, band: i64, price: Price) -> bool {
    let distance = i128::from(price.raw()) - i128::from(level.raw());
    distance.abs() <= i128::from(band)
}

/// The kinds whose zone holds `price`, in [`LevelKind::ALL`] order, each once.
///
/// # Errors
///
/// [`PositionError::ScaleMismatch`] when a level is not on the price's scale.
pub fn kinds_near(
    levels: &[FocusLevel],
    band: i64,
    price: Price,
) -> Result<Vec<LevelKind>, PositionError> {
    let mut near = Vec::new();
    for level in levels {
        same_scale("focus.level", price, level.price)?;
        if in_zone(level.price, band, price) && !near.contains(&level.kind) {
            near.push(level.kind);
        }
    }
    Ok(ordered(near))
}

/// The focus set after one observation (module doc, "Zones and
/// transitions"), in [`LevelKind::ALL`] order.
pub fn next_focus(
    current: &[LevelKind],
    observation: Observation,
    near: &[LevelKind],
) -> Vec<LevelKind> {
    let mut next = near.to_vec();
    if observation == Observation::Mark {
        next.extend(current.iter().copied().filter(|kind| !near.contains(kind)));
    }
    ordered(next)
}

/// The events that take `before` to `after`: every exit, then every entry,
/// each in [`LevelKind::ALL`] order.
pub fn focus_events(before: &[LevelKind], after: &[LevelKind]) -> Vec<(FocusEvent, LevelKind)> {
    let exits = LevelKind::ALL
        .into_iter()
        .filter(|kind| before.contains(kind) && !after.contains(kind))
        .map(|kind| (FocusEvent::Exit, kind));
    let enters = LevelKind::ALL
        .into_iter()
        .filter(|kind| after.contains(kind) && !before.contains(kind))
        .map(|kind| (FocusEvent::Enter, kind));
    exits.chain(enters).collect()
}

fn ordered(kinds: Vec<LevelKind>) -> Vec<LevelKind> {
    LevelKind::ALL
        .into_iter()
        .filter(|kind| kinds.contains(kind))
        .collect()
}

/// §7-1 ① "연속 N 관측가 < 구조 레벨", evaluated only inside the `X` zone
/// (§4-1): the streak after one observation-unit close. A close counts when it
/// is in the `X` zone **and** below `X`; any other close — above `X`, or
/// outside the zone (far below it the hard stop owns the lot) — resets it.
pub const fn anticipatory_streak(streak: u32, close: Price, x: Price, in_x_zone: bool) -> u32 {
    if in_x_zone && close.raw() < x.raw() {
        streak.saturating_add(1)
    } else {
        0
    }
}

/// What [`next_take_profit`] reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NextTakeProfit {
    /// Cost basis per share.
    pub entry: Price,
    /// The managed R.
    pub per_share_risk: Price,
    /// TP1 distance in R.
    pub tp1_r: Ratio,
    /// TP1's anchor.
    pub tp1_anchor: Tp1Anchor,
    /// The entry-frozen structure target.
    pub target_at_entry: Option<Price>,
    /// TP2 distance in R.
    pub tp2_r: Ratio,
}

/// The take-profit rung still ahead of a lot at `stage`: TP1 (its effective
/// price, [`take_profit::tp1_target_price`]) before it is taken, TP2 after,
/// none once the runner trail owns the remainder.
///
/// # Errors
///
/// Whatever [`take_profit::tp1_target_price`] and [`take_profit::tp_target`]
/// refuse.
pub fn next_take_profit(
    stage: LadderStage,
    tp: &NextTakeProfit,
) -> Result<Option<Price>, PositionError> {
    match stage {
        LadderStage::InitialRisk => take_profit::tp1_target_price(&take_profit::Tp1Inputs {
            entry: tp.entry,
            per_share_risk: tp.per_share_risk,
            tp1_r: tp.tp1_r,
            anchor: tp.tp1_anchor,
            target_at_entry: tp.target_at_entry,
        })
        .map(Some),
        LadderStage::Tp1Locked => {
            take_profit::tp_target(tp.entry, tp.per_share_risk, tp.tp2_r).map(Some)
        }
        LadderStage::Runner => Ok(None),
    }
}
