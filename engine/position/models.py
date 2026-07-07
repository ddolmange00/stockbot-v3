"""Position-management data models -- the state, the per-tick input, and the decision.

These back the post-entry leg of the state flow (architecture.md):
ENTERED -> INITIAL_RISK -> TP1_LOCKED -> RUNNER -> EXITED.

PositionManager is a PURE decider (same shape as EntryDecider): it consumes a Position
snapshot + a ManageContext (one price tick) and returns a ManageResult describing what to
do. It does NOT mutate the Position and does NOT call the broker -- the loop applies the
result (PaperBroker.fill_exit for PARTIAL/FULL_EXIT) and builds the next Position. This
keeps every position rule unit-testable without a feed or broker.

PositionState notes (deviations from the PHASES.md sketch, both justified):
  - PHASES sketches a transient ENTERED label at fill; we collapse it into INITIAL_RISK
    (the pre-TP1, full-initial-risk state) -- a separate ENTERED carries no distinct
    behavior (principle D: no meaningless states).
  - PHASES sketches a DANGER state for an unreliable feed. We deliberately do NOT persist
    it as a lifecycle state: data reliability is a PER-TICK property, not a lifecycle
    phase. A bad tick yields HOLD with the lifecycle state UNCHANGED, so management resumes
    automatically on the next good tick. Persisting DANGER made it an absorbing trap -- one
    transient stale tick permanently killed profit-taking (Risk Reviewer MAJOR, 2026-05-29).
    The danger condition is surfaced via the HOLD reason "data_unreliable_hold" + the
    position_action log for alerting.

Architecture invariants this layer must never violate (architecture.md "포지션 관리 원칙"):
  - a long stop may only be RAISED, never lowered (loss-avoidance SL widening is banned);
  - losing positions are never averaged down here (no ADD on a red position);
  - scaling IN (불타기) is advisor-gated and lives elsewhere -- not in this slice.
"""
from __future__ import annotations

import math
from dataclasses import dataclass
from enum import StrEnum
from typing import Any


class PositionState(StrEnum):
    INITIAL_RISK = "initial_risk"  # filled, pre-TP1, full initial stop on (PHASES "ENTERED")
    TP1_LOCKED = "tp1_locked"      # TP1 partial taken, stop raised to >= breakeven
    RUNNER = "runner"              # TP2 partial taken, trailing the remainder
    EXITED = "exited"              # flat


class PositionAction(StrEnum):
    HOLD = "hold"
    PARTIAL_EXIT = "partial_exit"  # TP1/TP2 scale-out (may also raise the stop)
    FULL_EXIT = "full_exit"        # stop hit -> close remaining
    TIGHTEN_SL = "tighten_sl"      # discrete stop raise (breakeven at TP1)
    TRAIL = "trail"                # continuous stop raise while running


class PositionError(ValueError):
    """Raised when a Position/ManageResult is constructed in an inconsistent state."""


@dataclass(frozen=True)
class ManageParams:
    """Reasoned defaults (NOT V2-validated) -- expose via env and tune. R = per_share_risk
    = entry - initial_stop. TP targets are entry + k*R; fractions are of the OPEN quantity
    at the moment the level fires."""

    tp1_r: float = 1.0          # TP1 target distance in R
    tp1_fraction: float = 0.4   # take 40% at TP1 (architecture: 30~50%)
    tp2_r: float = 2.0          # TP2 target distance in R
    tp2_fraction: float = 0.5   # take half of the remainder at TP2
    trail_r: float = 1.0        # runner trail distance: stop = high_water - trail_r*R
    # R2-c pre-TP1 giveback protection (미검증 prior — flow/09 §R2-c). 최대유리이탈(MFE)이 arm_r R 에
    # 도달하면 INITIAL_RISK 스톱을 entry+lock_r*R 로 상향(lock_r=0 → breakeven). +0.9R 까지 갔다 되돌려
    # -1R 전손실 나던 pre-TP1 구멍(architecture "SL 올릴-수만"의 미방어)을 닫는다. lock_r=0.0 = 손실
    # 고정 없이 breakeven 만. arm_r < tp1_r 이 불변식(armed 스톱이 TP1 아래·TP1 을 선점하지 않음).
    arm_r: float = 0.75
    lock_r: float = 0.0
    # M-3 giveback 청산(flow/13 S0D §4 M-3·research/03 E4 §4). 실현이익을 지키는 이익보호 청산: 최대유리
    # 이탈(MFE)이 giveback_arm_r R 이상 도달한 뒤(=진짜로 움직인 포지션에만 arming, capture ratio 근거로
    # 노이즈 청산 방지) 고점 대비 반납률이 giveback_frac 을 넘으면 잔량 전량 청산. "고점 +13%→-7% 반납"
    # (감사 실측) 직접 수리. 문헌 합의 30~50% 반납(브레이크아웃)·러너 20% → prior 0.4(shadow forward 로
    # 보정·prior-first). arm 1.0R = MFE 가 1R 미만이면 미평가(E4 capture ratio "진짜 움직인" 기준).
    giveback_arm_r: float = 1.0
    giveback_frac: float = 0.4
    # M-7 time-stop 배선(flow/13 S0D §4 M-7·research/03 §6 시간손절). engine.position.time_stop 의 순수
    # decider 임계를 env 로 노출(TimeStopParams 필드명 그대로: stall_bars/min_mfe_r). manage() 가 최하위
    # precedence 로 compute_time_stop 을 평가(다른 액션 미발동 시). bars_held 는 caller(shadow)가 세션 기준
    # 산출·미제공(live)이면 time_stop 이 자체 None-계약으로 HOLD. 기본값 = TimeStopParams 기본(5봉/0.5R).
    time_stop_stall_bars: int = 5
    time_stop_min_mfe_r: float = 0.5

    def __post_init__(self) -> None:
        # P3-1: env-tunable이라 잘못된 값을 boot에서 fail-loud로 거부한다(음수 R→음수 target,
        # 0/음수 fraction→scale-out 0주, 비유한→NaN 전파). 정상 기본값은 전부 통과한다.
        for _name, _val in (("tp1_r", self.tp1_r), ("tp2_r", self.tp2_r), ("trail_r", self.trail_r)):
            if not (math.isfinite(_val) and _val > 0):
                raise ValueError(f"ManageParams.{_name} must be a finite number > 0, got {_val!r}")
        for _name, _val in (("tp1_fraction", self.tp1_fraction), ("tp2_fraction", self.tp2_fraction)):
            if not (math.isfinite(_val) and 0.0 < _val <= 1.0):
                raise ValueError(f"ManageParams.{_name} must be in (0, 1], got {_val!r}")
        # R2-c 상호작용 불변식 0 <= lock_r <= arm_r < tp1_r(armed 스톱 레벨이 TP1 아래). arm_r 는 finite
        # > 0(도달 가능한 arming 임계), lock_r 는 [0, arm_r](음수=손실 고정·> arm_r=arming 이탈 위 스톱
        # 금지), arm_r < tp1_r(arm 이 TP1 을 선점하면 상태머신 붕괴). 전략 오버라이드 ManageParams 도 이
        # 생성자를 거치므로 arm 기본값(0.75)이 각 tp1_r 과 자동 정합 검증된다(StrategySpec 별도 교차검증 불요).
        if not (math.isfinite(self.arm_r) and self.arm_r > 0):
            raise ValueError(f"ManageParams.arm_r must be a finite number > 0, got {self.arm_r!r}")
        if not (math.isfinite(self.lock_r) and 0.0 <= self.lock_r <= self.arm_r):
            raise ValueError(
                f"ManageParams.lock_r must be a finite number in [0, arm_r={self.arm_r}], "
                f"got {self.lock_r!r}"
            )
        if not (self.arm_r < self.tp1_r):
            raise ValueError(
                f"ManageParams.arm_r ({self.arm_r}) must be < tp1_r ({self.tp1_r}) "
                "-- the armed breakeven stop must sit below the TP1 target"
            )
        # M-3 giveback: arm 은 finite > 0(도달 가능한 MFE 임계), frac 은 (0, 1) 개구간(0=진입 즉시 전량
        # 청산·1=고점 전액 반납까지 홀드=사실상 무력·둘 다 무의미) → fail-loud(P3-1 env fail-loud 동형).
        if not (math.isfinite(self.giveback_arm_r) and self.giveback_arm_r > 0):
            raise ValueError(
                f"ManageParams.giveback_arm_r must be a finite number > 0, got {self.giveback_arm_r!r}"
            )
        if not (math.isfinite(self.giveback_frac) and 0.0 < self.giveback_frac < 1.0):
            raise ValueError(
                f"ManageParams.giveback_frac must be in (0, 1), got {self.giveback_frac!r}"
            )
        # M-7 time-stop: stall_bars 는 int >= 1(bool 은 int subclass footgun → 배제, TimeStopParams 동형),
        # min_mfe_r 는 finite > 0(0 이면 stall 판정 mfe<min 이 도달 불가 → 거버너 무음 무력화, TimeStopParams
        # 동형). 여기서 fail-loud 로 걸러 compute_time_stop 이 TimeStopParams 를 재구성할 때 안전.
        if type(self.time_stop_stall_bars) is bool or not isinstance(self.time_stop_stall_bars, int) \
                or self.time_stop_stall_bars < 1:
            raise ValueError(
                f"ManageParams.time_stop_stall_bars must be an int >= 1, got {self.time_stop_stall_bars!r}"
            )
        if not (math.isfinite(self.time_stop_min_mfe_r) and self.time_stop_min_mfe_r > 0):
            raise ValueError(
                f"ManageParams.time_stop_min_mfe_r must be a finite number > 0, "
                f"got {self.time_stop_min_mfe_r!r}"
            )


@dataclass(frozen=True)
class Position:
    """Immutable snapshot of an open (or just-closed) long position."""

    run_id: str
    symbol: str
    entry_price: float
    initial_stop: float
    per_share_risk: float  # entry_price - initial_stop, > 0 (long-only)
    qty_initial: int
    qty_open: int
    current_stop: float
    high_water_price: float
    state: PositionState
    # P1(flow/13 S00): 이 포지션을 연 전략 id(STRATEGY_REGISTRY·예 "S01_orb"). None = 미상(구
    # 포지션/미배선 경로) — P4 전략별 관리 오버라이드의 조인 키(None=글로벌 ManageParams).
    strategy_id: str | None = None
    # S0D-D1(flow/13, 2026-07-03): 선제 손절 기준 구조(지지) 레벨 — 진입 시점 동결(stop_source 레벨·
    # 예 orb_low). 이 레벨을 확정 이탈하면 실제 스톱(레벨-버퍼) 前 선제 청산. None = 미적용(구조 스톱
    # 아닌 전략·구 포지션). initial_stop 과 별개(stop 은 레벨-버퍼, structure_lo 는 레벨 자체).
    structure_lo: float | None = None

    def __post_init__(self) -> None:
        for name, val in (
            ("entry_price", self.entry_price), ("initial_stop", self.initial_stop),
            ("per_share_risk", self.per_share_risk), ("current_stop", self.current_stop),
            ("high_water_price", self.high_water_price),
        ):
            if not math.isfinite(val):
                raise PositionError(f"{name} must be finite, got {val!r}")
        if self.per_share_risk <= 0:
            raise PositionError(f"per_share_risk must be > 0, got {self.per_share_risk}")
        if self.initial_stop >= self.entry_price:
            raise PositionError("long initial_stop must be below entry_price")
        # per_share_risk MUST equal entry_price - initial_stop. The field arrives independently
        # of entry/stop, so a Phase-5 loop that builds a Position from a fill but copies the
        # pre-fill decision.per_share_risk (fill_price != decision.entry_price under slippage or
        # a pullback limit) would silently corrupt every R-anchored target (TP = entry + k*R,
        # trail = high_water - k*R). Make that mismatch a loud error at construction.
        if not math.isclose(
            self.per_share_risk, self.entry_price - self.initial_stop, rel_tol=1e-9, abs_tol=1e-9
        ):
            raise PositionError(
                "per_share_risk must equal entry_price - initial_stop "
                f"({self.entry_price - self.initial_stop}), got {self.per_share_risk} "
                "-- rebuild the Position from the actual fill_price, do not copy the pre-fill R"
            )
        if self.current_stop < self.initial_stop:
            raise PositionError("current_stop below initial_stop violates raise-only rule")
        # R2-c 검수 F3(2026-07-06): arm_breakeven 의 mfe_r=(high_water-entry)/r 가 음수면 매 틱
        # fail-loud(재시작 루프化) — 도달 가능한 전 구축 경로는 high_water>=entry(생성 시 fill 가·
        # blend max)이므로 위반 = 손상/수기편집 영속 상태. boot 에서 즉시 잡는다(corrupt fail-loud 정합).
        if self.high_water_price < self.entry_price:
            raise PositionError(
                f"high_water_price ({self.high_water_price}) below entry_price "
                f"({self.entry_price}) — corrupt persisted state"
            )
        if self.qty_open < 0 or self.qty_initial < 1 or self.qty_open > self.qty_initial:
            raise PositionError(
                f"bad qty: open={self.qty_open} initial={self.qty_initial}"
            )


@dataclass(frozen=True)
class ManageContext:
    """One evaluation tick for an open position."""

    last_price: float
    data_ok: bool = True  # False = stale/corrupt feed -> do not act on this price
    # M-7 time-stop 입력. 진입 후 완료 세션(봉) 수 — caller(shadow)가 관측 trading_date 기준 산출.
    # None = 미배선(live 경로) → compute_time_stop 이 REASON_NO_HOLDING_DATA 로 HOLD(절대 유령 청산
    # 안 함, time_stop.py None-계약). manage() 는 mfe_r 을 Position(high_water/entry/R)에서 자체 산출.
    bars_held: int | None = None


@dataclass(frozen=True)
class ManageResult:
    """The decision for one tick. The loop applies it: sells exit_qty via the broker,
    then rebuilds the next Position from new_* fields."""

    run_id: str
    evaluated_at_utc: str
    symbol: str
    action: PositionAction
    reason: str
    exit_qty: int          # shares to sell this tick (0 unless PARTIAL/FULL_EXIT)
    exit_price: float | None
    new_stop_loss: float
    new_qty_open: int
    new_high_water: float
    new_state: PositionState

    def to_dict(self) -> dict[str, Any]:
        return {
            "run_id": self.run_id,
            "evaluated_at_utc": self.evaluated_at_utc,
            "symbol": self.symbol,
            "action": self.action.value,
            "reason": self.reason,
            "exit_qty": self.exit_qty,
            "exit_price": self.exit_price,
            "new_stop_loss": self.new_stop_loss,
            "new_qty_open": self.new_qty_open,
            "new_high_water": self.new_high_water,
            "new_state": self.new_state.value,
        }
