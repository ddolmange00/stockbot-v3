"""EntryGateProfile — 전략별 진입 게이트 정책 (스캔/playbook → YES·NO 조건 차등).

owner 정석(2026-07-15): 스캔 전략마다 시나리오·진입 게이트가 달라야 한다.
특히 **돌파 계열은 고정 목표가 R:R hard gate 로 거절하면 안 된다** — 돌파 후 상방은 열린
자리(신고가·공백)라 nearest-resistance RR 은 구조적으로 과소 산출되고, 진짜 게이트는
돌파 품질(rvol·level hold·추격 한도·VI·상한가 NEAR)이다. 눌림/평균회귀는 고정 목표(다음
저항)가 자연스러워 sleeve 최소 R:R 이 유효.

EB-4 (2026-07-15): EntryBand·WaitBetter·force_at_edge·stop_width_hard 를 프로필에 승격.
family 표 §2-5 최소 3종(OPEN_UPSIDE / SUPPORT·RECLAIM / SCALP) 차등.

SSOT 위치: 이 모듈. 소비 = RiskEngine._chk_min_rr · shadow ``_min_rr_blocked`` ·
watcher ``_chase_demoted`` · band ``advance_band`` wait/force 정책.

해석 우선순위(resolve_entry_gate):
  1. strategy_id → StrategySpec
  2. playbook → StrategySpec
  3. candidate primary playbook(select_primary_playbook·style)
  4. 미상 → **보수 기본**(enforce_min_rr=True · chase_rr_gate=True) — unknown 을 느슨하게
     열지 않음(fail-closed 방향; 돌파 면제는 등록 전략에만).

archetype → 기본 정책(StrategySpec.archetype SSOT):
  BREAKOUT → open_upside (min RR hard OFF · chase RR demote OFF · wait OPEN)
  RECLAIM → reclaim wait family
  PULLBACK → fixed_target + SUPPORT wait
품질 조건(rvol/hold/…) = StrategySpec.activation_required (이미 전략별 차등·여기 중복 0).
"""
from __future__ import annotations

import math
from dataclasses import dataclass, replace
from typing import TYPE_CHECKING

from stockbot.entry.wait_better import (
    FAMILY_DEFAULT,
    FAMILY_OPEN,
    FAMILY_RECLAIM,
    FAMILY_SCALP,
    FAMILY_SUPPORT,
    WaitBetterPolicy,
    policy_for_family,
)
from stockbot.strategies.strategy_spec import (
    SITUATION_BOUNCE_RETEST,
    SITUATION_BREAKOUT_RETEST,
    SITUATION_IMPULSE,
    SITUATION_TREND_CONTINUATION,
    StrategySpec,
    resolve_strategy,
    resolve_strategy_id,
    select_primary_playbook,
)

if TYPE_CHECKING:
    from stockbot.shared.contracts.candidate_schema import CandidateItem

# 정책 id — 로그·측정 provenance (하드코딩 문자열 산재 금지).
POLICY_OPEN_UPSIDE = "open_upside"          # 돌파: 상방 열림 · 품질 게이트 본체
POLICY_FIXED_TARGET = "fixed_target"        # 눌림/리클레임: 구조 목표 RR 유효
POLICY_DEFAULT_CONSERVATIVE = "default_conservative"  # 미등록·미상
POLICY_SCALP = "immediate_scalp"            # EB-4: WAIT off · 점 band


@dataclass(frozen=True)
class EntryGateProfile:
    """전략 1개의 진입 게이트 정책(순수·trade-inert 선언).

    ``enforce_min_rr``: RiskEngine/shadow 가 scenario_target 기반 sleeve 최소 R:R 을
    hard-block 할지. False = 트레일 모드와 동일 면제(돌파 open upside).
    ``chase_rr_gate``: watcher 가 IMMEDIATE 돌파를 고정-TP R:R 로 QUEUE 강등할지.
    False 여도 % chase cap · do_not_chase_above · 상한가 NEAR · VI · 점심 억제는 유지.
    ``activation_required`` 는 StrategySpec 에 이미 있음(품질 조건 SSOT) — 여기 중복 안 함.

    EB-4 확장:
      stop_width_hard — 시나리오 백드 기본 False(EB-0 정합; 비시나리오 레거시만 True 가능)
      wait_better_enabled / wait_family — EB-3 WaitBetter 정책 키
      force_at_edge — band_worst FORCE (D1 잠금 기본 True)
      band_atr_frac — 점=0 · 구간 prior(ATR 배수 힌트; 기하 산출 후속)
    """

    enforce_min_rr: bool
    chase_rr_gate: bool
    policy_id: str
    stop_width_hard: bool = False
    wait_better_enabled: bool = True
    force_at_edge: bool = True
    band_atr_frac: float = 0.0
    wait_family: str = FAMILY_DEFAULT

    def __post_init__(self) -> None:
        if self.policy_id not in (
            POLICY_OPEN_UPSIDE,
            POLICY_FIXED_TARGET,
            POLICY_DEFAULT_CONSERVATIVE,
            POLICY_SCALP,
        ):
            raise ValueError(f"EntryGateProfile.policy_id unknown: {self.policy_id!r}")
        if not (math.isfinite(self.band_atr_frac) and self.band_atr_frac >= 0.0):
            raise ValueError(
                f"EntryGateProfile.band_atr_frac must be finite >= 0, got {self.band_atr_frac!r}"
            )
        if not self.wait_family.strip():
            raise ValueError("EntryGateProfile.wait_family must be non-empty")

    def wait_policy(self) -> WaitBetterPolicy:
        """EB-3 WaitBetterPolicy 해석. wait_better_enabled=False → enabled 강제 off."""
        base = policy_for_family(self.wait_family)
        if self.wait_better_enabled:
            return base
        return replace(base, enabled=False)


# 공개 상수 프로필(테스트·문서 인용용). §2-5 family 차등 최소 3종.
GATE_OPEN_UPSIDE = EntryGateProfile(
    enforce_min_rr=False,
    chase_rr_gate=False,
    policy_id=POLICY_OPEN_UPSIDE,
    stop_width_hard=False,
    wait_better_enabled=True,
    force_at_edge=True,
    band_atr_frac=0.15,  # 좁은 chase band prior
    wait_family=FAMILY_OPEN,
)
GATE_FIXED_TARGET = EntryGateProfile(
    enforce_min_rr=True,
    chase_rr_gate=True,
    policy_id=POLICY_FIXED_TARGET,
    stop_width_hard=False,
    wait_better_enabled=True,
    force_at_edge=True,
    band_atr_frac=0.25,  # zone 방향 구간 prior
    wait_family=FAMILY_SUPPORT,
)
GATE_RECLAIM = EntryGateProfile(
    enforce_min_rr=True,
    chase_rr_gate=True,
    policy_id=POLICY_FIXED_TARGET,
    stop_width_hard=False,
    wait_better_enabled=True,
    force_at_edge=True,
    band_atr_frac=0.20,
    wait_family=FAMILY_RECLAIM,
)
GATE_SCALP = EntryGateProfile(
    enforce_min_rr=True,
    chase_rr_gate=True,
    policy_id=POLICY_SCALP,
    stop_width_hard=False,
    wait_better_enabled=False,  # WAIT off → loose
    force_at_edge=True,
    band_atr_frac=0.0,  # 점
    wait_family=FAMILY_SCALP,
)
GATE_DEFAULT_CONSERVATIVE = EntryGateProfile(
    enforce_min_rr=True,
    chase_rr_gate=True,
    policy_id=POLICY_DEFAULT_CONSERVATIVE,
    stop_width_hard=False,
    wait_better_enabled=True,
    force_at_edge=True,
    band_atr_frac=0.0,
    wait_family=FAMILY_DEFAULT,
)


# W2-S1(2026-07-17): 진입 게이트 성격은 archetype 이 아니라 **situation** 이 지배(단일 결정 테이블 —
# archetype 분기와 이중 소유 금지). 배경(§3-J 최우선): S06_trend_follow 는 archetype=PULLBACK 이라
# 구 archetype 분기가 GATE_FIXED_TARGET(enforce_min_rr=True·nearest RR hard)로 강등해 **추세추종 러너를
# 죽였다**(돌파·추세지속의 상방은 열린 자리라 nearest-RR 이 구조적 과소 → 자기충돌). situation 축이
# 러너(breakout_retest·impulse·trend_continuation)=open upside, reclaim(bounce_retest)=reclaim wait,
# 나머지(pullback_ladder·mean_revert·sweep_reclaim·gap_fill)=fixed target 으로 일원화한다. archetype 은
# 진입 기하(진입 앵커 소스)에만 계속 쓰이고 게이트엔 무관여(직교). S06 만 거동 변경, 나머지 전략은
# situation→gate 가 구 archetype→gate 와 byte-identical(전수 대조 = test_entry_gate_profile).
_SITUATION_GATE_PROFILE: dict[str, EntryGateProfile] = {
    SITUATION_BREAKOUT_RETEST: GATE_OPEN_UPSIDE,
    SITUATION_IMPULSE: GATE_OPEN_UPSIDE,
    SITUATION_TREND_CONTINUATION: GATE_OPEN_UPSIDE,  # S06 fix: PULLBACK 강등 → open upside 러너
    SITUATION_BOUNCE_RETEST: GATE_RECLAIM,
    # pullback_ladder·mean_revert·sweep_reclaim·gap_fill → fixed target (미등재 = 폴백)
}


def profile_for_spec(spec: StrategySpec | None) -> EntryGateProfile:
    """StrategySpec → EntryGateProfile. None = 보수 기본.

    situation 지배(§3-J S06 러너 fix): breakout_retest/impulse/trend_continuation=open upside ·
    bounce_retest=reclaim wait · 그 외(pullback/mean_revert/sweep/gap)=fixed target.
    """
    if spec is None:
        return GATE_DEFAULT_CONSERVATIVE
    profile = _SITUATION_GATE_PROFILE.get(spec.situation)
    if profile is not None:
        return profile
    # pullback_ladder·mean_revert·sweep_reclaim·gap_fill = 구조 목표 RR 유효(fixed target).
    return GATE_FIXED_TARGET


def profile_for_wait_family(family: str | None) -> EntryGateProfile:
    """WaitBetter/ScenarioTemplate family 문자열 → 대표 EntryGateProfile (표시·band 정책)."""
    if family is None or not str(family).strip():
        return GATE_DEFAULT_CONSERVATIVE
    fam = str(family)
    if fam in (FAMILY_OPEN, "ORB", "CHASE"):
        return GATE_OPEN_UPSIDE
    if fam == FAMILY_RECLAIM:
        return GATE_RECLAIM
    if fam in (FAMILY_SCALP, "IMMEDIATE_CLOSE", "EVENT"):
        return GATE_SCALP if fam == FAMILY_SCALP else replace(
            GATE_DEFAULT_CONSERVATIVE, wait_family=fam,
        )
    if fam in (FAMILY_SUPPORT, "RETEST", "REVERSAL", "TREND"):
        return GATE_FIXED_TARGET if fam == FAMILY_SUPPORT else replace(
            GATE_FIXED_TARGET, wait_family=fam,
        )
    return GATE_DEFAULT_CONSERVATIVE


def resolve_entry_gate(
    *,
    strategy_id: str | None = None,
    playbook: str | None = None,
    candidate: CandidateItem | None = None,
    style: str | None = None,
) -> EntryGateProfile:
    """호출부가 가진 식별자로 EntryGateProfile 을 해석(순수·결정론).

    strategy_id / playbook / candidate 중 하나 이상. 전부 없거나 미등록 → 보수 기본.
    candidate 가 있으면 style 미지정 시 candidate.style 사용.
    """
    if strategy_id:
        spec = resolve_strategy_id(strategy_id)
        if spec is not None:
            return profile_for_spec(spec)
    if playbook:
        spec = resolve_strategy(playbook)
        if spec is not None:
            return profile_for_spec(spec)
    if candidate is not None:
        st = style if style is not None else candidate.style
        primary = select_primary_playbook(candidate.allowed_playbooks, style=st)
        if primary is not None:
            spec = resolve_strategy(primary)
            if spec is not None:
                return profile_for_spec(spec)
    return GATE_DEFAULT_CONSERVATIVE
