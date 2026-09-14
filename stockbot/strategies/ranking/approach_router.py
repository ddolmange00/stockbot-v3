"""매물대 = 전장 — 돌파 vs 유지 라우팅 (W3-5·A-6 후반, strategy 소유).

같은 매물대(레벨) 접근이라도 **접근의 성격**(돌파 우세 vs 유지 우세)이 어느 진입 family 를 우선할지
라우팅한다. "돌파확률"은 별도 숫자 모델이 아니라 **접근 성격 detector 조합의 등급**이다(크립토 04 Goal
§4.4 — 지지 반등 vs 붕괴 5년 연구: 지지 60% 유지·붕괴=패닉 접근·반등=질서 접근 → 판별자 = 접근의 성격).

이 모듈은 **순수 라우터**다(strategy 소유·이원화 경계). 입력 사실은 observe 가 단일 생산한다:
  · ``ApproachFacts`` (W3-4·candidate_writer 단일 생산): rvol·buy_strength_pct·nearest_level_dist_atr.
  · ``engine_votes`` (이미 실린 성격 태그): OBI 방향(OBI_BID_HEAVY/ASK_HEAVY)·overhead supply bucket
    (OVERHEAD_SUPPLY_CLEAR/LIGHT/HEAVY). 이 태그를 여기서 재계산하지 않는다(READ only·SSOT 파괴 금지).

분기표(원칙 H — 4축 binary 증거 조합, 각 축은 돌파 XOR 유지 XOR 중립):
  축 A 거래량   : rvol≥RVOL_BREAK → 돌파(폭발) · rvol≤RVOL_HOLD → 유지(소진) · 그 외 중립
  축 B 매물대   : OVERHEAD_SUPPLY_CLEAR → 돌파(clear sky) · OVERHEAD_SUPPLY_HEAVY → 유지(위 매물벽) · LIGHT/부재 중립
  축 C 호가     : OBI_BID_HEAVY → 돌파(매수 우위) · OBI_ASK_HEAVY → 유지(매도벽) · 부재 중립
  축 D 체결강도 : buy_strength≥BUY_BREAK → 돌파(매수 지배) · buy_strength≤BUY_HOLD → 유지(매도 흡수) · 그 외/None 중립
  break_strong = (돌파 축 수 ≥ BREAK_MIN) · hold_strong = (유지 축 수 ≥ HOLD_MIN)
  → BREAK_LEAN(break_strong ∧ ¬hold) · HOLD_LEAN(hold_strong ∧ ¬break)
  → CONFLICT(break_strong ∧ hold_strong = coinflip·선별 deny) · NEUTRAL(그 외 = 증거 불충분·fail-open)

각 축이 돌파/유지 중 한쪽에만 기여하므로(상호배타), CONFLICT 는 **4축 모두 결정적 + 2:2 분열**일 때만
성립한다(예: 거래량 폭발 + 매수호가 우위 [돌파 2] ∧ 위 매물벽 두꺼움 + 체결강도 약함 [유지 2]). 체결강도는
대개 부재(상위 소수만)라 CONFLICT 는 상위 후보 중 진짜 혼재 신호에만 드물게 발화한다(빈도 낮게·선별).

임계는 전부 이론 prior(문헌 근거)이며 env 노출·shadow 매매로 보정한다(원칙 G — 측정 통과 후 확정, 하드코딩
단정 아님). 재료 다수 None → 축 기여 0 → NEUTRAL(fail-open·무재정렬). trade-inert: 랭킹 점수/사이징 무영향,
효과는 primary playbook family 재정렬(BREAK/HOLD)과 CONFLICT deny 뿐(allowed_playbooks 안에서만·grant 확대 0).
"""
from __future__ import annotations

import math
import os
from dataclasses import dataclass

from stockbot.shared.contracts.candidate_schema import (
    APPROACH_ROUTE_BREAK_LEAN,
    APPROACH_ROUTE_CONFLICT,
    APPROACH_ROUTE_HOLD_LEAN,
    APPROACH_ROUTE_NEUTRAL,
    ApproachFacts,
)
from stockbot.strategies.strategy_spec import resolve_strategy

__all__ = [
    "ApproachDecision",
    "classify_approach",
    "route_allowed_playbooks",
]

# engine_votes 성격 태그(이미 실린 값 — READ only·재계산 금지, W3-4 이원화 경계). 리터럴은 producer SSOT.
_TAG_OBI_BID_HEAVY = "OBI_BID_HEAVY"        # stockbot.strategies.signals.enrich.intraday
_TAG_OBI_ASK_HEAVY = "OBI_ASK_HEAVY"
_TAG_SUPPLY_CLEAR = "OVERHEAD_SUPPLY_CLEAR"  # stockbot.structure.producers.overhead_supply
_TAG_SUPPLY_HEAVY = "OVERHEAD_SUPPLY_HEAVY"


def _env_float(name: str, default: float) -> float:
    """양수 유한 env float(scenario_queue._env_float 동형·부재/무효 → default)."""
    raw = os.getenv(name)
    if raw is None or str(raw).strip() == "":
        return default
    try:
        v = float(raw)
    except (TypeError, ValueError):
        return default
    return v if (v == v and math.isfinite(v) and v > 0.0) else default


def _env_int(name: str, default: int) -> int:
    """양수 env int(부재/무효 → default)."""
    raw = os.getenv(name)
    if raw is None or str(raw).strip() == "":
        return default
    try:
        v = int(raw)
    except (TypeError, ValueError):
        return default
    return v if v > 0 else default


# 이론 prior(env 노출·shadow 보정·원칙 G). 근거: 돌파 확인 거래량 ~1.5-2x 평균(brereakout literature),
# 체결강도 up-volume 60/40 = 매수/매도 지배 경계, 소진 = 평균 이하 거래량.
def _rvol_break_thr() -> float:
    return _env_float("W3_5_RVOL_BREAK_THR", 2.0)      # rvol≥ → 거래량 폭발(돌파)


def _rvol_hold_thr() -> float:
    return _env_float("W3_5_RVOL_HOLD_THR", 0.8)       # rvol≤ → 거래량 소진/조용한 grind(유지)


def _buy_break_thr() -> float:
    return _env_float("W3_5_BUY_STRENGTH_BREAK_THR", 60.0)  # buy_strength≥ → 매수 지배(돌파)


def _buy_hold_thr() -> float:
    return _env_float("W3_5_BUY_STRENGTH_HOLD_THR", 40.0)   # buy_strength≤ → 매도 흡수(유지)


def _break_min() -> int:
    return _env_int("W3_5_BREAK_MIN_AXES", 2)          # 돌파 축 ≥ → break_strong


def _hold_min() -> int:
    return _env_int("W3_5_HOLD_MIN_AXES", 2)           # 유지 축 ≥ → hold_strong


@dataclass(frozen=True)
class ApproachDecision:
    """접근 성격 라우팅 판정(순수·결정론·trade-inert).

    ``route`` ∈ APPROACH_ROUTES(BREAK_LEAN/HOLD_LEAN/NEUTRAL/CONFLICT). ``break_signals``/``hold_signals`` =
    발화한 축 라벨 tuple(로그·provenance 근거 조합 — 후보엔 route 만 스탬프, 근거는 재구성 가능).
    """

    route: str
    break_signals: tuple[str, ...]
    hold_signals: tuple[str, ...]


def _finite(v: float | None) -> bool:
    return isinstance(v, (int, float)) and not isinstance(v, bool) and math.isfinite(v)


def classify_approach(
    approach_facts: ApproachFacts | None,
    engine_votes: frozenset[str] | set[str] | tuple[str, ...],
) -> ApproachDecision:
    """접근 성격 4분류(원칙 H 분기표). 재료 부재는 축 기여 0(fail-open → NEUTRAL). 판정만·부수효과 없음."""
    votes = frozenset(engine_votes)
    af = approach_facts if approach_facts is not None else ApproachFacts()
    rvol = af.rvol
    buy = af.buy_strength_pct

    break_sig: list[str] = []
    hold_sig: list[str] = []

    # 축 A — 거래량(rvol high 폭발 / low 소진, 상호배타)
    if _finite(rvol) and rvol >= _rvol_break_thr():
        break_sig.append("rvol_explosion")
    elif _finite(rvol) and rvol <= _rvol_hold_thr():
        hold_sig.append("rvol_exhaustion")
    # 축 B — 매물대 bucket(CLEAR 돌파 / HEAVY 유지, 상호배타)
    if _TAG_SUPPLY_CLEAR in votes:
        break_sig.append("supply_clear")
    elif _TAG_SUPPLY_HEAVY in votes:
        hold_sig.append("supply_heavy")
    # 축 C — OBI 방향(BID 돌파 / ASK 유지, 상호배타)
    if _TAG_OBI_BID_HEAVY in votes:
        break_sig.append("obi_bid_heavy")
    elif _TAG_OBI_ASK_HEAVY in votes:
        hold_sig.append("obi_ask_heavy")
    # 축 D — 체결강도(buy≥ 매수지배 / buy≤ 매도흡수, 중립대 40-60/None)
    if _finite(buy) and buy >= _buy_break_thr():
        break_sig.append("buy_strength_dominant")
    elif _finite(buy) and buy <= _buy_hold_thr():
        hold_sig.append("buy_strength_weak")

    break_strong = len(break_sig) >= _break_min()
    hold_strong = len(hold_sig) >= _hold_min()
    if break_strong and hold_strong:
        route = APPROACH_ROUTE_CONFLICT
    elif break_strong:
        route = APPROACH_ROUTE_BREAK_LEAN
    elif hold_strong:
        route = APPROACH_ROUTE_HOLD_LEAN
    else:
        route = APPROACH_ROUTE_NEUTRAL
    return ApproachDecision(
        route=route, break_signals=tuple(break_sig), hold_signals=tuple(hold_sig),
    )


def _is_break_family(playbook: str) -> bool:
    """playbook 이 돌파 family 인가 = strategy_spec archetype == BREAKOUT(SSOT 재사용·리터럴 표 신설 금지).
    미등록 playbook(전략 레이어 밖) = False(돌파 아님·재정렬 시 뒤로 — 조용한 드롭 아님)."""
    spec = resolve_strategy(playbook)
    return spec is not None and spec.archetype == "BREAKOUT"


def route_allowed_playbooks(
    allowed_playbooks: tuple[str, ...] | list[str], route: str
) -> tuple[str, ...]:
    """접근 라우팅에 따라 allowed_playbooks 를 **안정 분할 재정렬**(grant 확대 0·집합 불변).

    · BREAK_LEAN → 돌파 family(archetype BREAKOUT) 를 앞으로(그 안 상대순서 보존) → select_primary_playbook 이
      돌파 playbook 을 primary 로 집는다.
    · HOLD_LEAN → 유지 family(비-BREAKOUT: PULLBACK/RECLAIM) 를 앞으로.
    · NEUTRAL·CONFLICT → 원 순서 그대로(byte-identical). CONFLICT 는 deny(재정렬 무의미)·NEUTRAL 은 무재정렬.

    단일 family(또는 단일 playbook) 후보는 분할이 항등이라 무변경("기존 단일 playbook 후보는 무변경").
    stable partition 이라 각 family 내 PLAYBOOK_ORDER canonical 순서는 유지된다."""
    pbs = tuple(allowed_playbooks)
    if route not in (APPROACH_ROUTE_BREAK_LEAN, APPROACH_ROUTE_HOLD_LEAN):
        return pbs
    want_break_first = route == APPROACH_ROUTE_BREAK_LEAN
    preferred = [p for p in pbs if _is_break_family(p) == want_break_first]
    rest = [p for p in pbs if _is_break_family(p) != want_break_first]
    return tuple(preferred + rest)
