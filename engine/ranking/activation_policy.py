"""Baseline activation 정책 (SCAN-7).

문제(검증): candidate의 `activation_required`(candidate.v1, 트레이더 진입 게이트)는 specialist
vote들의 activation_conditions 합집합이다(candidate_ranker). 그런데 daily-structure 디텍터가
패턴을 DETECT할 때만 level_respect/rvol_confirm을 붙이므로, **패턴 미검출 candidate**(scout/
regime/liquidity만 통과)는 candidate_type이 INTRADAY_MOMENTUM이어도 rvol_confirm 없이 진입
가능했다(activation_engine: required 전부 PASS여야 ACTIVATED → 비면 거래량 확인 없이 진입).

해결: candidate의 candidate_type/playbook archetype에 맞는 **baseline activation 조건**을
정책으로 보장한다. ⚠️**rvol_confirm을 전 후보에 강제하지 않는다**(Codex 설계): 거래량 확장
자체가 thesis인 archetype(ORB/momentum/breakout/event continuation)에만 요구하고,
mean-reversion(pullback/oversold→SWING_PULLBACK_BUY/gapdown reclaim→EVENT_GAP_FILL)에는
요구하지 않는다 — 조용히 흡수되며 성립하는 좋은 평균회귀 후보를 live RVOL 게이트로 죽이지
않기 위함(rvol_band.py도 setup별 RVOL 구조 차이를 명시). 책임경계 A: activation_required는
스캐너 필터가 아니라 트레이더 게이트라 조건 추가가 recall을 해치지 않는다(진입에 확인을 요구할
뿐). 조건을 더할수록 트레이더는 더 보수적 = 더 안전.

universal baseline(KR long): spread_ok(미시구조 GARBAGE 필터)만. **시장 추세(kospi_trend_ok)는
universal 게이트에서 제거**(2026-06-13 대표님 지침): 시장 레짐은 진입을 전역 차단하는 hard gate가
아니라 trader-side 소프트 가중치(RiskEngine REGIME_WEAK risk_score) + P5-1 KospiRegimeState
BULL/SIDEWAYS/BEAR 코호트 측정축으로 분리한다 — 하락장이라고 좋은 가격에 도달한 좋은 종목을
차단하지 않는다(value/pullback 사냥터 보존). 안전(stop/kill/daily-loss/drawdown/gross/equity)·
쓰레기(spread/liquidity)만 hard block; 전략 신호(regime/RSI/MTF/volume/sector)는 전부 soft weight.
archetype별 setup-trigger(level_respect/rvol_confirm 등)는 "좋은 가격에 산다"의 진입 트리거라
유지(보수적 차단 아님). deprecated market_regime_ok·producer 없는 sector_alignment는 baseline 금지.

이 모듈은 순수(외부의존 0). 매핑은 config-overridable(ActivationPolicy)이고 모든 조건은
candidate_schema의 ACTIVATION_CONDITIONS 화이트리스트에 속한다(테스트가 강제).
"""
from __future__ import annotations

from collections.abc import Iterable, Sequence
from dataclasses import dataclass, field


@dataclass(frozen=True)
class ActivationPolicy:
    """archetype → baseline activation 조건 매핑(config, 매직넘버 아님 — 명명된 게이트).

    universal: 모든 KR long 후보에 항상 요구. by_candidate_type/by_playbook: archetype별 추가.
    조건 토큰은 candidate_schema.ACTIVATION_CONDITIONS 화이트리스트 값만(테스트 강제).
    """

    universal: tuple[str, ...] = ("spread_ok",)  # 미시구조 GARBAGE 필터만; 시장추세는 게이트 아님(소프트 가중치)
    by_candidate_type: dict[str, tuple[str, ...]] = field(default_factory=lambda: {
        # 참여도/거래량이 thesis인 type → rvol_confirm 요구.
        "INTRADAY_MOMENTUM": ("rvol_confirm", "vwap_control"),
        "INTRADAY_ORB": ("orb_hold", "rvol_confirm"),
        "INTRADAY_VWAP": ("vwap_control",),
        "SWING_BREAKOUT": ("level_respect", "rvol_confirm"),
        # mean-reversion → rvol_confirm 금지(조용한 흡수형 보존).
        "SWING_PULLBACK": ("level_respect",),
        "SWING_TREND": (),               # 일반 추세추종: producer-specific(volume_money_surge 등)에 위임
        "EVENT_DRIVEN": ("catalyst_confirm",),
        "GAP_FOLLOW": (),                # fill(reversal) vs continuation 모호 → playbook이 결정
    })
    by_playbook: dict[str, tuple[str, ...]] = field(default_factory=lambda: {
        "INTRADAY_ORB": ("orb_hold", "rvol_confirm"),
        "INTRADAY_VWAP_RECLAIM": ("vwap_control",),
        "INTRADAY_PULLBACK_RETEST": ("level_respect",),
        "INTRADAY_MOMENTUM_CHASE": ("vwap_control", "rvol_confirm"),
        "SWING_BREAKOUT": ("level_respect", "rvol_confirm"),
        "SWING_PULLBACK_BUY": ("level_respect",),       # oversold reversal: rvol_confirm 금지
        "SWING_TREND_FOLLOW": (),                        # volume_money_surge가 rvol_confirm 직접 emit(pocket_pivot은 vote-only)
        "EVENT_GAP_FILL": ("vwap_control",),             # gapdown reclaim: rvol_confirm 금지(continuation 아님)
        "EVENT_CONTINUATION": ("catalyst_confirm", "rvol_confirm"),
    })


DEFAULT_ACTIVATION_POLICY = ActivationPolicy()


# 신호-의존 조건 → 평가에 필요한 **정적**(후보 생성 시점 확정) 신호 키. 이 신호가 후보에 없으면
# activation_engine 은 그 조건을 영구 NA 로 보고(평가 불가), required 가 하나라도 non-PASS 면
# 후보는 영구 PENDING → would_trigger 영구 False (observe·order 공통). 진단(2026-06-29): 모든
# premarket 후보가 orb_hold(orb_high 부재)·catalyst_confirm(catalyst 신호 인프라 부재)에 막혀
# 섀도우 진입 0 이었다. → 평가할 신호가 실제 있는 후보에만 그 트리거를 required 로 단다(아래
# baseline/merge 의 available_levels 게이팅). 안전 게이트 spread_ok 는 여기 없다(슬라이스 2 의
# 호가 배선으로 실제 평가 — 무력화 금지). rvol_confirm/vwap_control 도 없다(진입 시점 라이브
# 신호라 후보 정적 가용성으로 단정 불가 — 진입 시점에 들어오면 정상 평가).
# catalyst_age_sec 는 진입 신호 인프라(뉴스 velocity 시각)가 아직 없어 key_levels 에 절대
# 없으므로 현재 항상 제외된다(dead gate). 인프라가 생기면 그 신호 키를 후보에 stamp + 아래
# available_levels 소스에 포함하면 자동 부활한다(정책 매핑은 그대로 보존 — backlog AB-0004).
_SIGNAL_DEPENDENT_CONDITIONS: dict[str, str] = {
    "orb_hold": "orb_high",
    "pre_range_hold": "premarket_high",
    "catalyst_confirm": "catalyst_age_sec",
}


def _signal_available(condition: str, available_levels: frozenset[str] | None) -> bool:
    """condition 을 required 로 달아도 평가 가능한가. available_levels=None 이면 게이팅 비활성
    (기존 동작·하위호환). 신호-비의존 조건은 항상 True. 의존 조건은 그 신호가 가용할 때만 True."""
    if available_levels is None:
        return True
    dep = _SIGNAL_DEPENDENT_CONDITIONS.get(condition)
    return dep is None or dep in available_levels


def baseline_conditions(
    candidate_types: Sequence[str],
    allowed_playbooks: Iterable[str],
    *,
    available_levels: frozenset[str] | None = None,
    policy: ActivationPolicy = DEFAULT_ACTIVATION_POLICY,
) -> tuple[str, ...]:
    """candidate의 type/playbook archetype에 대한 baseline activation 조건(순서보존·dedup).

    universal + 각 candidate_type 매핑 + 각 playbook 매핑을 합친다. 정책에 없는 type/playbook은
    추가 조건 없음(KeyError 아님 — 미등록 archetype은 universal만). 반환 조건은 전부 화이트리스트.

    available_levels: 후보가 제공하는 정적 신호 키 집합(예: key_levels 의 키). 주어지면 신호-의존
    조건(orb_hold 등)은 그 신호가 가용할 때만 포함한다(영구 NA hard-block 차단). None=게이팅 비활성.
    """
    out: list[str] = []

    def _add(conds: Iterable[str]) -> None:
        for c in conds:
            if c not in out and _signal_available(c, available_levels):
                out.append(c)

    _add(policy.universal)
    for t in candidate_types:
        _add(policy.by_candidate_type.get(t, ()))
    for pb in allowed_playbooks:
        _add(policy.by_playbook.get(pb, ()))
    return tuple(out)


def merge_activation_conditions(
    existing: Sequence[str],
    candidate_types: Sequence[str],
    allowed_playbooks: Iterable[str],
    *,
    available_levels: frozenset[str] | None = None,
    policy: ActivationPolicy = DEFAULT_ACTIVATION_POLICY,
) -> list[str]:
    """vote 합집합(existing)에 baseline 조건을 순서보존 병합(dedup). 랭커가 호출.

    existing(디텍터가 emit한 조건, producer-specific 포함)을 앞에 두고 baseline을 뒤에 붙여
    중복 제거 — 디텍터의 archetype-특정 조건과 정책 baseline이 모두 보장된다. available_levels 가
    주어지면 existing 의 신호-의존 조건도 동일 게이팅한다(디텍터가 orb_hold 를 emit해도 그 후보에
    orb_high 가 없으면 영구 NA 차단을 만들지 않게 — 일관 적용).
    """
    out: list[str] = []
    for c in existing:
        if c not in out and _signal_available(c, available_levels):
            out.append(c)
    for c in baseline_conditions(
        candidate_types, allowed_playbooks, available_levels=available_levels, policy=policy
    ):
        if c not in out:
            out.append(c)
    return out
