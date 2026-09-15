"""Time-stop governor -- a PURE decider for the dead-money middle of position management.

The existing manage chain (position_manager.py) covers the two ends of an open position:
protective stop owns LOSERS (last_price <= current_stop -> FULL_EXIT) and the trail/TP ladder
owns WINNERS (TP1 partial -> TP2 partial -> trailing the runner). Neither addresses the MIDDLE:
a position that filled, sat for many bars, NEVER reached a meaningful favorable excursion, and is
now just occupying capital. That dead money is an opportunity cost -- the capital could fund a
better setup. The time-stop frees it.

This is the LIVE-position analogue of the vertical (time) barrier in ``engine/shared/quant/triple_barrier.py``
(Lopez de Prado triple-barrier), but made CONDITIONAL: the time horizon fires ONLY for dead money
(a sub-threshold max-favorable-excursion), never for a position that actually moved.

STR-16 (2026-09-15, `STRATEGY.md` §7-1 "보유 상한"): the UNCONDITIONAL calendar cap now exists, but
it lives in ``position_manager`` as a SEPARATE branch (60 **trading** days, reason ``holding_limit``,
ACCUMULATE excluded) one rung ABOVE this module in the precedence lattice. The two are distinct
exits and must stay distinct in the cohort: this one = "never moved" (stall ∧ low MFE), that one =
"the SWING horizon expired" (1일~수주 정의 + 모멘텀 12개월 후 반전). This module still refuses to
flush on a calendar alone — its own MFE gate is unchanged. Methodology + adversarial design
review (Codex GPT-5.5 + deep-review, verified against real code) live in
``flow/09_position_management/research/00_time_stop_methodology.md``.

DESIGN INVARIANTS (why this shape):
  - INITIAL_RISK ONLY. A position that reached TP1_LOCKED/RUNNER has PROVEN it can move (the TP1
    partial booked) and is owned by the raise-only trail -- never time-stop it. So every
    non-INITIAL_RISK state short-circuits to HOLD here.
  - The exit is ALWAYS gated on MFE, even at the horizon. Do NOT assume "INITIAL_RISK => never
    moved": a position can sit in INITIAL_RISK with a high MFE while its entry BUY is still working
    or a partial fill could not book (order_loop.py:954-961 "stays INITIAL_RISK and keeps growing";
    high_water is a pure monotonic observation, order_loop.py:1026). So a high-MFE position in
    INITIAL_RISK is a WINNER/GIVEBACK we must not flush -- the MFE gate (``mfe_r < min_mfe_r``)
    protects it at every branch, including the time horizon.
  - STALL is judged by MFE, not current_r. ``mfe_r < min_mfe_r`` means "never once went anywhere".
    A position with a HIGH mfe_r but a low current_r is a giveback/failed-move, NOT dead money --
    that is a different exit (the stop, or a future giveback governor), deliberately out of scope
    here. current_r is carried in the decision record for cohort analysis only, never branched on.
  - mfe_r MUST be the CURRENT-tick-inclusive high-water excursion. The caller (wiring step) computes
    it from ``new_high = max(position.high_water_price, price)`` (position_manager.py:72) so a stock
    that moved on the horizon bar itself is not wrongly classed as a stall.
  - PURE + SHADOW-FIRST. This module never touches the broker or order_loop. The decision is meant to
    be RECORDED (counterfactual) first; thresholds are tuned from trade_journal forward cohorts
    (did time-stopped capital actually earn more elsewhere?) before any live wiring. ExitReason.TIME_STOP
    is the reserved sink. Wiring (Position.opened_at -> bars_held metadata, the position_manager branch)
    is a separate order-path/attended slice -- see the plan file.
"""
from __future__ import annotations

import math
from dataclasses import dataclass
from enum import StrEnum
from typing import Any

from stockbot.markets.kr.calendar.kr_calendar import trading_days_between
from stockbot.position.models import PositionState
from stockbot.shared.contracts.trade_journal import ExitReason
from stockbot.shared.utils.logging import get_logger

log = get_logger(__name__)


class TimeStopError(ValueError):
    """Raised on a contract violation in time-stop inputs (non-enum state, negative bars_held,
    negative MFE) -- a programming/wiring bug that must fail loud, never be silently masked into a HOLD."""


class TimeStopAction(StrEnum):
    HOLD = "hold"
    TIME_EXIT = "time_exit"


# Decision reasons. Distinct from watch/invalidation.py's "time_stop_expired" (C1 candidate expiry,
# handled upstream) so the two never collide in logs/journals.
REASON_NOT_APPLICABLE = "not_applicable_state"   # TP1_LOCKED/RUNNER/EXITED -> trail/TP/idempotent owns it
REASON_NO_HOLDING_DATA = "no_holding_data"       # bars_held metadata unavailable -> never act
REASON_TOO_EARLY = "too_early"                    # within the stall horizon
REASON_NO_MFE_DATA = "no_mfe_data"               # past horizon but mfe unavailable -> cannot judge stall
REASON_MAKING_PROGRESS = "making_progress"        # mfe cleared the dead-money threshold
REASON_STALL = "time_stop_stall"                  # held past horizon, never reached min MFE = dead money


@dataclass(frozen=True)
class TimeStopParams:
    """Env-tunable thresholds. Reasoned defaults -- NOT forward-validated; tuned from trade_journal
    cohorts before live wiring (measure-then-act). Validation extends triple_barrier.py:48's
    ``isinstance(int) and >= 1`` idiom with an explicit bool rejection (triple_barrier itself accepts
    True, an int-subclass footgun)."""

    stall_bars: int = 5     # bars in INITIAL_RISK before a dead-money (sub-threshold-MFE) exit fires
    min_mfe_r: float = 0.5  # strictly BELOW this MFE-in-R the position "never went anywhere" = dead money

    def __post_init__(self) -> None:
        # bool is an int subclass footgun (True == 1) -> reject explicitly, like the cohort guards.
        if type(self.stall_bars) is bool or not isinstance(self.stall_bars, int) or self.stall_bars < 1:
            raise TimeStopError(f"TimeStopParams.stall_bars must be an int >= 1, got {self.stall_bars!r}")
        # min_mfe_r must be STRICTLY positive: with min_mfe_r == 0 the stall test (mfe < min_mfe_r)
        # is unreachable for any validated mfe (>= 0), silently disabling the whole governor.
        if type(self.min_mfe_r) is bool or not isinstance(self.min_mfe_r, (int, float)) \
                or not math.isfinite(self.min_mfe_r) or self.min_mfe_r <= 0:
            raise TimeStopError(
                f"TimeStopParams.min_mfe_r must be a finite number > 0, got {self.min_mfe_r!r} "
                "(0 would make the stall trigger unreachable and silently disable the governor)"
            )


@dataclass(frozen=True)
class TimeStopContext:
    """One time-stop evaluation. bars_held / mfe_r are produced by the (deferred) order-path wiring;
    None means the datum is unavailable and the decider must NOT act on its absence."""

    state: PositionState
    bars_held: int | None          # completed bars since entry; None if metadata not yet available
    mfe_r: float | None            # max favorable excursion in R, >= 0, current-tick inclusive
    current_r: float | None = None  # current unrealized R -- RECORDED only, never branched on (Codex Q2)


@dataclass(frozen=True)
class TimeStopDecision:
    action: TimeStopAction
    reason: str
    exit_reason: ExitReason | None  # TIME_STOP on a TIME_EXIT, else None
    current_r: float | None = None  # echoed from the context for the SHADOW/cohort record; decision-inert

    def to_dict(self) -> dict[str, Any]:
        return {
            "action": self.action.value,
            "reason": self.reason,
            "exit_reason": self.exit_reason.value if self.exit_reason is not None else None,
            "current_r": self.current_r,
        }


def compute_time_stop(ctx: TimeStopContext, params: TimeStopParams) -> TimeStopDecision:
    """Pure decider. Case order is load-bearing (principle H); see the plan file's branch table.

    Targets ONLY genuine dead money: a position still in INITIAL_RISK that has lingered past the
    stall horizon AND never reached a meaningful favorable excursion (mfe_r < min_mfe_r). A position
    that moved (high mfe_r) is HELD at every branch -- the MFE gate is the winner-protection. Loud on
    contract violations (non-enum state / negative bars_held / negative MFE); HOLD on legitimately
    absent data; never acts on a runner/winner. current_r is echoed into the record but never branched on.
    """
    cr = ctx.current_r

    def hold(reason: str) -> TimeStopDecision:
        return TimeStopDecision(
            action=TimeStopAction.HOLD, reason=reason, exit_reason=None, current_r=cr
        )

    def time_exit(reason: str) -> TimeStopDecision:
        return TimeStopDecision(
            action=TimeStopAction.TIME_EXIT, reason=reason,
            exit_reason=ExitReason.TIME_STOP, current_r=cr,
        )

    # 0. State must be a real PositionState. PositionState is a StrEnum, so a raw string that merely
    #    EQUALS the value ("initial_risk") would slip past the value-equality gate below and reach a
    #    live exit -- a non-enum state is a wiring contract violation -> fail loud (like bars_held/mfe).
    if not isinstance(ctx.state, PositionState):
        raise TimeStopError(f"state must be a PositionState, got {ctx.state!r}")

    # 1. Only INITIAL_RISK positions are candidates. A position that reached TP1/RUNNER proved movement
    #    and is owned by the raise-only trail -- never time-stop it. (state is now a verified enum.)
    #    This gate INTENTIONALLY precedes bars_held/mfe_r validation: a non-candidate's inputs are
    #    never consumed here, so they are not scrutinized (guard-clause precedence; runner data
    #    integrity is the position_manager's concern, not the time-stop's).
    if ctx.state is not PositionState.INITIAL_RISK:
        return hold(REASON_NOT_APPLICABLE)

    # 2/3. Holding duration. None = metadata not wired/available -> never act on its absence. A
    #      negative / bool / non-int count is a contract violation (wiring bug) -> fail loud.
    bars = ctx.bars_held
    if bars is None:
        return hold(REASON_NO_HOLDING_DATA)
    if type(bars) is bool or not isinstance(bars, int) or bars < 0:
        raise TimeStopError(f"bars_held must be an int >= 0 or None, got {bars!r}")

    # 4. Inside the stall horizon: give the thesis its window.
    if bars < params.stall_bars:
        return hold(REASON_TOO_EARLY)

    # 5/6. Past the horizon: judge dead money by MFE. None = cannot judge -> HOLD (never flush on a
    #      calendar alone). A negative / bool / non-finite MFE violates the MFE >= 0 invariant -> loud.
    mfe = ctx.mfe_r
    if mfe is None:
        return hold(REASON_NO_MFE_DATA)
    if type(mfe) is bool or not isinstance(mfe, (int, float)) or not math.isfinite(mfe) or mfe < 0:
        raise TimeStopError(f"mfe_r must be a finite number >= 0 or None, got {mfe!r}")

    # 7. Dead money: held past the horizon and never once reached a meaningful favorable move.
    #    A position that DID move (mfe_r >= min_mfe_r) is a winner/giveback -> HELD (case 8), even
    #    here at the horizon -- the MFE gate, not the calendar, decides.
    if mfe < params.min_mfe_r:
        return time_exit(REASON_STALL)

    # 8. Moved past the dead-money threshold -> let the trail/stop own it.
    return hold(REASON_MAKING_PROGRESS)


# ----------------------------------------------------------------------------------------------
# STR-16 보유 거래일 수 — 보유 상한(`ManageContext.trading_days_held`)의 단일 산출 지점
# ----------------------------------------------------------------------------------------------
def resolve_trading_days_held(
    entry_trading_date: str | None,
    today_trading_date: str | None,
    *,
    market: str = "KR",
) -> int | None:
    """``Position.entry_trading_date`` + 오늘 거래일 → 보유 **거래일** 수. 미상은 ``None``.

    live(order_loop)·shadow(shadow_lifecycle) 양 관리 틱의 **단일 소스** — 두 경로가 같은 숫자를
    쓰지 않으면 보유 상한이 장부마다 다른 날에 발화한다. 산식 SSOT 는
    :func:`stockbot.markets.kr.calendar.kr_calendar.trading_days_between` (진입 당일 = 0).

    ``None`` 반환 = **미상**이고 그때 보유 상한 분기는 미발화한다(honest-absent):
      · 진입 거래일 미스탬프(구 포지션·미배선 생산자) 또는 오늘 거래일 미상
      · XKRX 캘린더 미탑재 구간(``trading_days_between`` 자체가 None)
      · 날짜 형식 오류·시계 역행(end < start) = **결함**이라 경고 로그 + None(0 으로 강등하면 상한이
        영원히 안 걸리고, 큰 수로 날조하면 정상 자리를 조기 청산한다)
    """
    if not entry_trading_date or not today_trading_date:
        return None
    try:
        return trading_days_between(market, entry_trading_date, today_trading_date)
    except ValueError as exc:
        log.warning(
            "trading_days_held_unresolvable",
            extra={
                "entry_trading_date": entry_trading_date,
                "today_trading_date": today_trading_date,
                "market": market,
                "error": repr(exc),
            },
        )
        return None
