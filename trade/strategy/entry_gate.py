"""EntryGateProfile — 전략별 진입 게이트 정책 (스캔/playbook → YES·NO 조건 차등).

owner 정석(2026-07-15): 스캔 전략마다 시나리오·진입 게이트가 달라야 한다.
특히 **돌파 계열은 고정 목표가 R:R hard gate 로 거절하면 안 된다** — 돌파 후 상방은 열린
자리(신고가·공백)라 nearest-resistance RR 은 구조적으로 과소 산출되고, 진짜 게이트는
돌파 품질(rvol·level hold·추격 한도·VI·상한가 NEAR)이다. 눌림/평균회귀는 고정 목표(다음
저항)가 자연스러워 sleeve 최소 R:R 이 유효.

SSOT 위치: 이 모듈. 소비 = RiskEngine._chk_min_rr · shadow ``_min_rr_blocked`` ·
watcher ``_chase_demoted`` (동일 정책 · 이원화 금지).

해석 우선순위(resolve_entry_gate):
  1. strategy_id → StrategySpec
  2. playbook → StrategySpec
  3. candidate primary playbook(select_primary_playbook·style)
  4. 미상 → **보수 기본**(enforce_min_rr=True · chase_rr_gate=True) — unknown 을 느슨하게
     열지 않음(fail-closed 방향; 돌파 면제는 등록 전략에만).

archetype → 기본 정책(StrategySpec.archetype SSOT):
  BREAKOUT → open_upside (min RR hard OFF · chase RR demote OFF)
  RECLAIM / PULLBACK → fixed_target (min RR hard ON · chase RR ON)
품질 조건(rvol/hold/…) = StrategySpec.activation_required (이미 전략별 차등·여기 중복 0).
"""
from __future__ import annotations

from dataclasses import dataclass
from typing import TYPE_CHECKING

from trade.strategy.strategy_spec import (
    StrategySpec,
    resolve_strategy,
    resolve_strategy_id,
    select_primary_playbook,
)

if TYPE_CHECKING:
    from trade.shared.contracts.candidate_schema import CandidateItem

# 정책 id — 로그·측정 provenance (하드코딩 문자열 산재 금지).
POLICY_OPEN_UPSIDE = "open_upside"          # 돌파: 상방 열림 · 품질 게이트 본체
POLICY_FIXED_TARGET = "fixed_target"        # 눌림/리클레임: 구조 목표 RR 유효
POLICY_DEFAULT_CONSERVATIVE = "default_conservative"  # 미등록·미상


@dataclass(frozen=True)
class EntryGateProfile:
    """전략 1개의 진입 게이트 정책(순수·trade-inert 선언).

    ``enforce_min_rr``: RiskEngine/shadow 가 scenario_target 기반 sleeve 최소 R:R 을
    hard-block 할지. False = 트레일 모드와 동일 면제(돌파 open upside).
    ``chase_rr_gate``: watcher 가 IMMEDIATE 돌파를 고정-TP R:R 로 QUEUE 강등할지.
    False 여도 % chase cap · do_not_chase_above · 상한가 NEAR · VI · 점심 억제는 유지.
    ``activation_required`` 는 StrategySpec 에 이미 있음(품질 조건 SSOT) — 여기 중복 안 함.
    """

    enforce_min_rr: bool
    chase_rr_gate: bool
    policy_id: str

    def __post_init__(self) -> None:
        if self.policy_id not in (
            POLICY_OPEN_UPSIDE,
            POLICY_FIXED_TARGET,
            POLICY_DEFAULT_CONSERVATIVE,
        ):
            raise ValueError(f"EntryGateProfile.policy_id unknown: {self.policy_id!r}")


# 공개 상수 프로필(테스트·문서 인용용).
GATE_OPEN_UPSIDE = EntryGateProfile(
    enforce_min_rr=False, chase_rr_gate=False, policy_id=POLICY_OPEN_UPSIDE
)
GATE_FIXED_TARGET = EntryGateProfile(
    enforce_min_rr=True, chase_rr_gate=True, policy_id=POLICY_FIXED_TARGET
)
GATE_DEFAULT_CONSERVATIVE = EntryGateProfile(
    enforce_min_rr=True, chase_rr_gate=True, policy_id=POLICY_DEFAULT_CONSERVATIVE
)


def profile_for_spec(spec: StrategySpec | None) -> EntryGateProfile:
    """StrategySpec → EntryGateProfile. None = 보수 기본. BREAKOUT=open upside, 그 외=fixed target."""
    if spec is None:
        return GATE_DEFAULT_CONSERVATIVE
    if spec.archetype == "BREAKOUT":
        return GATE_OPEN_UPSIDE
    return GATE_FIXED_TARGET  # RECLAIM · PULLBACK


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
