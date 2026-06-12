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

universal baseline(KR long): spread_ok(미시구조)만. kospi_trend_ok는 SWING_TREND 타입에만
유지한다 — "추세 추종" archetype만 KOSPI 대세 조건이 thesis의 일부이고, SWING_PULLBACK(지지선
매수)·INTRADAY(분봉 확인)·SWING_BREAKOUT(레벨 돌파)는 개별 종목/분봉 조건으로 자립한다.
하락장에서도 우량주 지지선 매수가 가능하도록 설계(VALUE_PULLBACK 아키타입 포함).
신호 부재 시 트레이더에서 NA→pending이라 data-honest(deprecated market_regime_ok·producer 없는
sector_alignment는 baseline 금지).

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

    universal: tuple[str, ...] = ("spread_ok",)
    by_candidate_type: dict[str, tuple[str, ...]] = field(default_factory=lambda: {
        # 참여도/거래량이 thesis인 type → rvol_confirm 요구.
        "INTRADAY_MOMENTUM": ("rvol_confirm", "vwap_control"),
        "INTRADAY_ORB": ("orb_hold", "rvol_confirm"),
        "INTRADAY_VWAP": ("vwap_control",),
        "SWING_BREAKOUT": ("level_respect", "rvol_confirm"),
        # mean-reversion / 지지선 매수 → rvol_confirm 금지 + kospi_trend_ok 불요.
        # 하락장에서 우량주 지지선 매수(VALUE_PULLBACK)가 주력 사냥터.
        "SWING_PULLBACK": ("level_respect",),
        # 추세 추종: KOSPI 대세 상승이 thesis → kospi_trend_ok 유지.
        "SWING_TREND": ("kospi_trend_ok",),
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


def baseline_conditions(
    candidate_types: Sequence[str],
    allowed_playbooks: Iterable[str],
    *,
    policy: ActivationPolicy = DEFAULT_ACTIVATION_POLICY,
) -> tuple[str, ...]:
    """candidate의 type/playbook archetype에 대한 baseline activation 조건(순서보존·dedup).

    universal + 각 candidate_type 매핑 + 각 playbook 매핑을 합친다. 정책에 없는 type/playbook은
    추가 조건 없음(KeyError 아님 — 미등록 archetype은 universal만). 반환 조건은 전부 화이트리스트.
    """
    out: list[str] = []

    def _add(conds: Iterable[str]) -> None:
        for c in conds:
            if c not in out:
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
    policy: ActivationPolicy = DEFAULT_ACTIVATION_POLICY,
) -> list[str]:
    """vote 합집합(existing)에 baseline 조건을 순서보존 병합(dedup). 랭커가 호출.

    existing(디텍터가 emit한 조건, producer-specific 포함)을 앞에 두고 baseline을 뒤에 붙여
    중복 제거 — 디텍터의 archetype-특정 조건과 정책 baseline이 모두 보장된다.
    """
    out: list[str] = []
    for c in existing:
        if c not in out:
            out.append(c)
    for c in baseline_conditions(candidate_types, allowed_playbooks, policy=policy):
        if c not in out:
            out.append(c)
    return out
