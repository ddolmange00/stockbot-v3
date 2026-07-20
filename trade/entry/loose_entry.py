"""LooseEntry — "널널한 1차 진입" 결정 (owner 2026-07-09 · AB-0009 진입모드 매트릭스 완성).

owner 철학([[feedback-us-priority-aggressive-20260709]]·[[feedback-dynamic-entry-exit-20260703]]):
1차는 완벽점(정확한 돌파 트리거)을 기다리지 말고 **편하게 작은 트랜치를 현재가 근처에서 즉시** 담그고,
구조 레벨은 계획된 2차/3차 추가로. 이 모듈은 그 "진입모드"를 결정하는 **순수 함수**다 —
``entry_decider``(TriggerIntent→EntryAction 매퍼)·``conviction.grade_entry``(4축 등급)와 동형으로
시세 피드 없이 완전 단위테스트 가능. ``apply_loose_entry``가 live/shadow의 WATCH 드롭 지점에서 같은
입력과 순서로 이 결정을 소비한다.

진입모드 매트릭스 (conviction 등급 x 과열 x archetype):

  grade∈{A,B} ∧ ¬과열(extension≥0) ∧ breakout ∧ 현재가가 트리거 아래 근접밴드 내
      → LOOSE_IMMEDIATE (현재가 즉시·트랜치 = first_tranche_fraction[1/3])
  grade∈{A,B} ∧ 과열(extension<0)
      → 해당 없음(loose=False) — 추격 금지, 기존 WAIT_PULLBACK/QUEUE 경로 유지(watcher chase-demote)
  그 외(grade C·비돌파·트리거 미근접)
      → 해당 없음(loose=False) — 기존 WAIT_TRIGGER 거동 유지

불변식(보존): 총 리스크 1R 고정(1차 + 계획된 2·3차의 합)·anti-martingale(사전계획 사다리이지
충동 물타기 아님)·SL 상향만·구조 손절. 결정 helper와 기존 ``build_tranche_plan``을 호출하는 순수
조립 helper만 두며 주문·포지션 상태는 건드리지 않는다.
"""
from __future__ import annotations

import math
from collections.abc import Sequence
from dataclasses import dataclass, field, replace
from datetime import datetime

from trade.entry.entry_decider import TriggerIntent
from trade.entry.watch.models import Archetype, WatchResult
from trade.shared.quant.tranche_plan import TranchePlan, build_tranche_plan
from trade.shared.utils.kr_tick import round_to_kr_tick


@dataclass(frozen=True)
class LooseEntryParams:
    """캘리브레이션 prior. loose entry 자체는 기본 매매 경로이며 on/off 스위치가 없다."""

    # owner 2026-07-09: A+B 등급까지 널널한 1차 허용(C=작전주 의심 등은 트리거 대기).
    eligible_grades: frozenset[str] = field(default_factory=lambda: frozenset({"A", "B"}))
    # owner 2026-07-09: 1차 트랜치 = 총량의 1/3(작게 담그고 2차·3차로 채움).
    first_tranche_fraction: float = 1.0 / 3.0
    # 현재가가 트리거 아래 이 % 이내여야 loose(근접 gate) — 너무 먼(임박하지 않은) 돌파는 계속 대기.
    # prior: 3% (돌파 임박 밴드). env LOOSE_ENTRY_PROXIMITY_PCT 로 shadow 조정.
    proximity_band_pct: float = 3.0

    def __post_init__(self) -> None:
        if not (
            math.isfinite(self.first_tranche_fraction)
            and 1.0 / 3.0 <= self.first_tranche_fraction <= 1.0
        ):
            raise ValueError(
                "first_tranche_fraction must be finite in [1/3, 1] so at most three "
                f"non-increasing tranches can complete the plan, got {self.first_tranche_fraction!r}"
            )
        if not (math.isfinite(self.proximity_band_pct) and self.proximity_band_pct > 0):
            raise ValueError(
                f"proximity_band_pct must be finite > 0, got {self.proximity_band_pct!r}"
            )
        if not self.eligible_grades:
            raise ValueError("eligible_grades must be non-empty")


@dataclass(frozen=True)
class LooseEntryDecision:
    """진입모드 결정 결과(측정 스탬프용 reason 포함)."""

    loose: bool               # True → WATCH 를 IMMEDIATE(작은 1차)로 전환
    tranche_fraction: float   # loose 면 first_tranche_fraction, 아니면 1.0(전량·기존 거동)
    reason: str

    def to_meta(self) -> dict[str, object]:
        return {
            "loose": self.loose,
            "tranche_fraction": self.tranche_fraction,
            "reason": self.reason,
        }


def _not_loose(reason: str) -> LooseEntryDecision:
    return LooseEntryDecision(loose=False, tranche_fraction=1.0, reason=reason)


def decide_loose_entry(
    *,
    grade: str,
    extension_input: int,
    is_breakout_family: bool,
    price: float,
    trigger: float,
    params: LooseEntryParams,
) -> LooseEntryDecision:
    """WATCH(돌파 대기·현재가 < 트리거) 후보를 널널한 1차 즉시 진입으로 전환할지 결정(순수).

    입력:
      grade            = ConvictionGrade.grade ("A"/"B"/"C") — 현재가 기준으로 grade_entry 산출.
      extension_input  = ConvictionGrade.inputs["extension"] (-1 과열 / 0 중립 / +1 비과열).
      is_breakout_family = 이 setup 의 archetype 이 돌파 계열(BREAKOUT/RECLAIM)인가(caller 판정).
      price / trigger  = 현재가 / 돌파 트리거 레벨(watcher trigger_ref).
    반환: loose=True 면 caller 가 IMMEDIATE + qty*tranche_fraction 으로 진입, 나머지는 사다리.
    fail-safe: 어느 조건이라도 미충족/비유한이면 loose=False(=기존 WATCH 거동 유지·byte-identical).
    """
    if not is_breakout_family:
        # 비돌파(순수 눌림)는 이미 지지선 대기가 정상 — 이 슬라이스 대상 아님.
        return _not_loose("not_breakout_family")
    if grade not in params.eligible_grades:
        return _not_loose(f"grade_ineligible:{grade}")
    if extension_input < 0:
        # 과열(진입가가 트리거 위로 penalty 임계 초과) → 추격 금지, 눌림 대기 유지.
        return _not_loose("extended")
    if not (math.isfinite(price) and math.isfinite(trigger) and price > 0 and trigger > 0):
        return _not_loose("non_finite_levels")
    if not price < trigger:
        # 현재가가 이미 트리거 이상 = 돌파 발생 → 기존 IMMEDIATE/QUEUE 경로가 처리(이 override 불필요).
        return _not_loose("already_triggered")
    band_lo = trigger * (1.0 - params.proximity_band_pct / 100.0)
    if price < band_lo:
        # 트리거에서 너무 멀다(돌파 임박 아님) → 계속 대기.
        return _not_loose("below_proximity_band")
    return LooseEntryDecision(
        loose=True,
        tranche_fraction=params.first_tranche_fraction,
        reason="loose_immediate",
    )


def apply_loose_entry(
    watch: WatchResult,
    *,
    grade: str,
    extension_input: int,
    is_breakout_family: bool,
    price: float,
    params: LooseEntryParams,
) -> tuple[WatchResult, LooseEntryDecision]:
    """WATCH verdict를 loose IMMEDIATE로 전환하는 live/shadow 공용 순수 helper.

    ⚠️ **두 축을 모두 요구한다**(safety-audit S2-1, 2026-07-21): ``candidate_is_breakout`` 은
    ``candidate.candidate_types`` 를 읽는데 이 분류는 **가산적**이라(한 후보가 ORB·MOMENTUM·VWAP 를
    동시에 가짐) 돌파 타입을 겸한 **눌림/리클레임** 후보까지 True 가 된다. 반면 진입 기하를 정하는
    것은 primary playbook 의 ``watch.archetype`` 이라는 **독립 축**이다. 후자를 빼면 "VWAP 되찾기
    전엔 사지 않는다"가 전제인 S02_vwap_reclaim 이 **VWAP 아래에서 시장가 매수**로 뒤집힌다
    (전제 반전 = 전략 파괴). 저장소는 이 함정을 이미 한 번 겪어 ``breakout_retest_queue``
    (order_loop.py:3651 · observe_loop.py:1981)에서 두 조건을 AND 로 묶어 뒀다 — 같은 계약을 따른다.
    """
    if watch.intent is not TriggerIntent.WATCH:
        return watch, _not_loose("not_watch")
    if watch.archetype is not Archetype.BREAKOUT:
        # 눌림·리클레임은 "지지/기준선 대기"가 전략의 전제다. 널널한 1차를 이 계열까지 넓힐지는
        # owner 판단 사항이며(진입 정책), 넓힌다면 archetype 별 진입 기하를 따로 설계해야 한다.
        return watch, _not_loose(f"archetype_not_breakout:{watch.archetype.value}")
    decision = decide_loose_entry(
        grade=grade,
        extension_input=extension_input,
        is_breakout_family=is_breakout_family,
        price=price,
        trigger=watch.trigger_ref if watch.trigger_ref is not None else math.nan,
        params=params,
    )
    if not decision.loose:
        return watch, decision
    return replace(watch, intent=TriggerIntent.IMMEDIATE, limit_price=None), decision


def build_loose_tranche_plan(
    *,
    plan_id: str,
    symbol: str,
    entry_price: float,
    plan_stop: float,
    planned_qty: int,
    tranche_fraction: float,
    structures_below: Sequence[float],
    account_equity: float,
    max_position_pct: float,
    created_at: datetime,
) -> TranchePlan | None:
    """기존 ``build_tranche_plan``으로 loose 1차와 남은 계획 수량을 2·3차 구조 rung에 배분한다.

    1차는 ``floor(planned_qty * tranche_fraction)``이고 후속 수량은 1차 이하로만 배분한다. 구조
    레벨이 부족해 남은 수량을 최대 3개 leg 안에 계획할 수 없으면 부분 포지션만 열지 않고 None을
    반환한다. 총 계획 리스크는 원래 전량을 현재가에 진입했을 때의 리스크를 넘지 않는다.
    """
    if not (
        planned_qty >= 1
        and math.isfinite(entry_price)
        and math.isfinite(plan_stop)
        and entry_price > plan_stop > 0.0
        and math.isfinite(tranche_fraction)
        and 1.0 / 3.0 <= tranche_fraction <= 1.0
    ):
        return None
    # 정수 주식에서 floor(Q/3)는 Q%3 잔여를 3개 non-increasing leg에 담을 수 없다. 1차를 ceil해
    # 전체 Q를 보존하고([14,13,13] for Q=40) 실제 비율 오차를 1주 이내로 제한한다.
    first_qty = max(1, math.ceil(planned_qty * tranche_fraction))
    target_qty = planned_qty
    remaining = target_qty - first_qty
    qtys = [first_qty]
    if remaining:
        second = min(first_qty, remaining)
        qtys.append(second)
        remaining -= second
    if remaining:
        third = min(qtys[-1], remaining)
        qtys.append(third)
        remaining -= third
    if remaining:
        return None

    prices = [float(round_to_kr_tick(entry_price, "nearest"))]
    for raw in structures_below:
        if not (math.isfinite(raw) and plan_stop < raw < prices[-1]):
            continue
        rounded = float(round_to_kr_tick(raw, "down"))
        if plan_stop < rounded < prices[-1]:
            prices.append(rounded)
        if len(prices) == len(qtys):
            break
    if len(prices) != len(qtys):
        return None

    exact_risk = sum(q * (p - plan_stop) for q, p in zip(qtys, prices, strict=True))
    original_risk = planned_qty * (entry_price - plan_stop)
    if exact_risk > original_risk + 1e-9:
        return None
    # weights=exact quantities and base=1 makes the existing planner reproduce the requested
    # non-increasing integer split. nextafter avoids a binary-float floor of 0.999999... .
    return build_tranche_plan(
        plan_id=plan_id,
        symbol=symbol,
        ladder_prices=prices,
        plan_stop=plan_stop,
        total_risk_budget_krw=math.nextafter(exact_risk, math.inf),
        account_equity=account_equity,
        created_at_utc=created_at.isoformat(),
        max_position_pct=max_position_pct,
        weights=[float(q) for q in qtys],
        first_is_immediate=True,
    )


def load_loose_entry_params(settings) -> LooseEntryParams:
    """캘리브레이션 env → params. on/off 키는 의도적으로 읽지 않는다."""
    d = LooseEntryParams()
    raw_grades = settings.get("LOOSE_ENTRY_ELIGIBLE_GRADES", ",".join(sorted(d.eligible_grades)))
    grades = frozenset(x.strip().upper() for x in str(raw_grades or "").split(",") if x.strip())
    return LooseEntryParams(
        eligible_grades=grades,
        first_tranche_fraction=settings.get_float(
            "LOOSE_ENTRY_FIRST_TRANCHE_FRACTION", d.first_tranche_fraction
        ),
        proximity_band_pct=settings.get_float(
            "LOOSE_ENTRY_PROXIMITY_PCT", d.proximity_band_pct
        ),
    )
