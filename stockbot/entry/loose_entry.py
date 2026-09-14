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
from collections.abc import Mapping, Sequence
from dataclasses import dataclass, field, replace
from datetime import datetime
from enum import StrEnum

from stockbot.entry.entry_decider import TriggerIntent
from stockbot.entry.tranche_plan import TranchePlan, build_tranche_plan
from stockbot.entry.watch.models import Archetype, WatchResult
from stockbot.markets.kr.kr_tick import round_to_kr_tick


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


class ApproachSide(StrEnum):
    """논지가 기대하는 접근 방향 — archetype 이 **정책이 아니라 기하로** 공급하는 값.

    BELOW = 아래에서 anchor 로 상승해 오는 논지(돌파·리클레임: anchor=저항/VWAP).
    ABOVE = 위에서 anchor 로 하락해 오는 논지(눌림: anchor=지지/zone_hi).
    """

    BELOW = "below"
    ABOVE = "above"


@dataclass(frozen=True)
class EntryGeometry:
    """loose 판정에 필요한 기하 3요소. archetype 별 if 분기를 이 데이터로 대체한다(SH-3.0e).

    ``band_pct`` 는 **해당 archetype 이 이미 쓰던 watcher 밴드**를 그대로 재사용한다(새 상수 금지 —
    돌파 chase_cap_pct / 리클레임 reclaim_chase_cap_pct / 눌림 pullback_band_pct). loose 가 별도
    밴드를 발명하면 watcher 기하와 발산해 proximity·스케줄러 lockstep 이 깨진다.
    """

    anchor: float
    approach_side: ApproachSide
    band_pct: float


def decide_loose_entry(
    *,
    grade: str,
    extension_input: int,
    price: float,
    geometry: EntryGeometry,
    params: LooseEntryParams,
) -> LooseEntryDecision:
    """대기 중인 후보를 널널한 1차 즉시 진입으로 승격할지 결정(순수·전 archetype 공통 단일 식).

    **archetype 이름으로 분기하지 않는다**(owner 2026-07-21: "뭐는 뭐 적용하고 뭐는 뭐 적용 안 하고
    그런 게 있으면 안 돼. 그런 게 되려면 타당한 근거가 있어야 해"). 배제는 전부 **사실**로만 한다:
    논지 훼손 / 과열 / 등급 미달 / 근접 미달. 설계 근거 = flow_V2/entry/plan.md §SH-3.0e.

    입력:
      grade            = ConvictionGrade.grade ("A"/"B"/"C").
      extension_input  = ConvictionGrade.inputs["extension"] (-1 과열 / 0 중립 / +1 비과열).
      price            = 현재 관측가.
      geometry         = anchor·approach_side·band_pct (archetype 이 공급).
    fail-safe: 어느 조건이라도 미충족/비유한이면 loose=False(기존 대기 거동 유지).
    """
    if grade not in params.eligible_grades:
        return _not_loose(f"grade_ineligible:{grade}")
    if extension_input < 0:
        # 과열(진입가가 anchor 대비 penalty 임계 초과) → 추격 금지.
        return _not_loose("extended")
    anchor, side, band_pct = geometry.anchor, geometry.approach_side, geometry.band_pct
    if not (
        math.isfinite(price) and math.isfinite(anchor) and price > 0 and anchor > 0
        and math.isfinite(band_pct) and band_pct > 0
    ):
        return _not_loose("non_finite_levels")

    # ② 논지 유효성 — 이것이 눌림의 낙하칼을 막는 **근거 있는** 배제다(archetype 이름이 아님).
    if side is ApproachSide.BELOW:
        if price >= anchor:
            # 이미 anchor 를 넘음 = 돌파 발생 → 기존 IMMEDIATE/QUEUE 경로 소관(이 승격 불필요).
            return _not_loose("already_crossed_anchor")
    else:  # ABOVE — 눌림: anchor(지지) 아래로 내려가면 논지가 깨진 것이다.
        if price < anchor:
            return _not_loose("thesis_invalidated_below_anchor")

    # ③ 근접 — anchor 로부터의 거리(방향 무관 절대 비율)가 밴드 안인가.
    distance_pct = abs(price - anchor) / anchor * 100.0
    if distance_pct > band_pct:
        return _not_loose("outside_proximity_band")

    return LooseEntryDecision(
        loose=True,
        tranche_fraction=params.first_tranche_fraction,
        reason="loose_immediate",
    )


# archetype → 접근 방향. **정책이 아니라 기하 사실**이다(watcher._breakout 은 anchor 를 위에 두고
# 아래에서 오는 상승을, _pullback 은 anchor 를 아래에 두고 위에서 오는 하락을 기다린다).
_APPROACH_BY_ARCHETYPE: dict[Archetype, ApproachSide] = {
    Archetype.BREAKOUT: ApproachSide.BELOW,
    Archetype.RECLAIM: ApproachSide.BELOW,
    Archetype.PULLBACK: ApproachSide.ABOVE,
}

# 대기 계열 intent — 이 상태에서만 loose 승격이 의미가 있다(이미 IMMEDIATE 면 승격 불필요).
_WAITING_INTENTS = frozenset({
    TriggerIntent.WATCH, TriggerIntent.QUEUE, TriggerIntent.PULLBACK_LIMIT,
})


def build_entry_geometry(
    watch: WatchResult, band_pct_by_archetype: Mapping[Archetype, float]
) -> EntryGeometry | None:
    """watcher verdict 에서 loose 판정용 기하를 **도출**한다(archetype 별 정책 분기 아님).

    ``band_pct_by_archetype`` = caller 가 watcher 파라미터에서 그대로 전달하는 밴드 맵
    (BREAKOUT=chase_cap_pct · RECLAIM=reclaim_chase_cap_pct · PULLBACK=pullback_band_pct).
    loose 가 자체 밴드를 발명하면 watcher 기하·스케줄러 proximity 와 발산한다(새 상수 금지).
    """
    if watch.archetype is None or watch.trigger_ref is None:
        return None
    side = _APPROACH_BY_ARCHETYPE.get(watch.archetype)
    band = band_pct_by_archetype.get(watch.archetype)
    if side is None or band is None:
        return None
    return EntryGeometry(anchor=watch.trigger_ref, approach_side=side, band_pct=band)


def band_pct_map(watcher_params) -> dict[Archetype, float]:
    """WatcherParams → archetype 별 근접 밴드 맵(loose 전용 상수를 만들지 않기 위한 단일 어댑터).

    loose 가 자체 밴드를 발명하면 watcher 기하·observe_scheduler proximity 와 발산한다. 밴드의
    권위는 언제나 WatcherParams 이고 loose 는 그것을 **읽기만** 한다(SH-3.0e).
    """
    return {
        Archetype.BREAKOUT: watcher_params.chase_cap_pct,
        Archetype.RECLAIM: watcher_params.reclaim_chase_cap_pct,
        Archetype.PULLBACK: watcher_params.pullback_band_pct,
    }


def apply_loose_entry(
    watch: WatchResult,
    *,
    grade: str,
    extension_input: int,
    price: float,
    band_pct_by_archetype: Mapping[Archetype, float],
    has_ladder_structure: bool,
    params: LooseEntryParams,
) -> tuple[WatchResult, LooseEntryDecision]:
    """대기 verdict 를 loose IMMEDIATE 로 승격하는 live/shadow 공용 순수 helper.

    SH-3.0e(owner 2026-07-21): **archetype 이름으로 분기하지 않는다.** archetype 은
    ``build_entry_geometry`` 를 통해 anchor·approach_side·band 만 공급하고, 승격 판정은
    전 archetype 공통 단일 식(`decide_loose_entry`)이 내린다. 배제는 전부 사실 기반이며
    (논지 훼손·과열·등급·근접) 사유가 그대로 영속된다.

    구 v1 이 쓰던 ``candidate_is_breakout``(candidate_types)은 **입력에서 제거**했다 — 그 분류는
    가산적이라(한 후보가 ORB·MOMENTUM·VWAP 동시 보유) 진입 기하의 권위가 될 수 없다. 기하 권위는
    primary playbook 의 ``watch.archetype`` 단일 축이다(safety-audit S2-1 의 근본 교훈).
    """
    if watch.intent not in _WAITING_INTENTS:
        return watch, _not_loose(f"not_waiting_intent:{watch.intent.value}")
    if not has_ladder_structure:
        # **순수 가산 불변식**: loose 는 진입을 추가할 수는 있어도 원래 되던 진입을 없애면 안 된다.
        # 승격해놓고 하류에서 사다리 조립에 실패하면 그 후보는 미진입으로 끝나는데(구 PULLBACK_LIMIT
        # 지정가 경로가 사라짐), 그건 "진입을 늘리는" 기능이 진입을 지우는 것이다(2026-07-21 회귀 실측:
        # test_pullback_limit_submits_resting_limit_buy → loose_ladder_unavailable). 따라서 2·3차를
        # 걸 구조 레벨이 없으면 **애초에 승격하지 않고** 기존 경로를 그대로 둔다.
        #
        # ⚠️ caller 는 이 값을 **min(price, anchor) 아래** 구조로 계산해야 한다(2026-07-21 실측):
        # 눌림은 손절이 곧 지지인 경우가 흔한데(SWING_PULLBACK_BUY: stop_source="support"),
        # 그러면 "가격 아래" 구조는 지지 하나뿐이고 그것이 손절이라 2차를 걸 자리가 없다. 그 형태는
        # **지지에 지정가를 거는 기존 경로가 정답**이며 loose 가 가로채면 진입이 사라진다.
        return watch, _not_loose("no_ladder_structure")
    geometry = build_entry_geometry(watch, band_pct_by_archetype)
    if geometry is None:
        return watch, _not_loose("no_entry_geometry")
    decision = decide_loose_entry(
        grade=grade,
        extension_input=extension_input,
        price=price,
        geometry=geometry,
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
        # 길이 검사는 append **앞**에 둔다(safety-audit S3-2): 뒤에 두면 len(qtys)==1 일 때
        # 첫 구조에서 이미 2개가 되어 `2 == 1` 이 영원히 거짓 → 단일 leg 계획이 구조적으로 불가능해지고
        # 전량이 no_submit 으로 떨어졌다(1주 사이징에서 진입 소멸).
        if len(prices) == len(qtys):
            break
        if not (math.isfinite(raw) and plan_stop < raw < prices[-1]):
            continue
        rounded = float(round_to_kr_tick(raw, "down"))
        if plan_stop < rounded < prices[-1]:
            prices.append(rounded)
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
