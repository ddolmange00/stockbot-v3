"""StrategySpec — 전략 1급 선언 단위 + 레지스트리 (flow/13_strategies S00 P1, overlay).

전략 = playbook 묶음에 신설 축(enabled·전략별 관리/사이징 오버라이드)을 싣는 선언 1개.
기존 트리거/activation/시나리오 테이블(watcher._PLAYBOOK_SPEC·activation_policy 등)은 **무접촉**
(overlay — 테이블 통합 파생은 Phase B에서 점진). `archetype` 은 watcher 스펙과 동일 어휘
(BREAKOUT/RECLAIM/PULLBACK — 드리프트 가드 테스트가 watcher 와 일치 강제)이며 P3 레짐x전략
소프트 가중의 조인 키다.

enabled 기본 = **true** (대표님 2026-07-02 — shadow 는 실자본이 아님·매매를 실제로 돌려 데이터를
쌓는다). false 는 성과 부진 전략을 일시 격리·수리하는 스위치로만: env ``STRATEGY_DISABLED``
(콤마 구분 strategy_id·SCAN_DISABLED_ENGINES 동형)가 **진입만** 차단하고 보유 포지션 관리/청산은
계속된다(격리 = 신규 진입 차단, 강제 청산 아님).
"""
from __future__ import annotations

import math
from collections.abc import Sequence
from dataclasses import dataclass
from typing import TYPE_CHECKING

from engine.shared.contracts.candidate_schema import PLAYBOOKS

if TYPE_CHECKING:  # annotation 전용 — engine.position 패키지와의 순환 import 절단(P4)
    from engine.position.models import ManageParams

_ARCHETYPES = frozenset({"BREAKOUT", "RECLAIM", "PULLBACK"})

# S0D-D0(flow/13, 2026-07-03): 손절을 구조 레벨 기반으로 배치할 때 참조할 KeyLevels 필드 화이트리스트
# (대표님 지시 [[feedback-dynamic-entry-exit-20260703]] — 하드코딩 ATR 단독 금지·구조가 1차 기준).
# 어휘 강제로 오타/미배선 필드를 boot fail-loud 로 차단.
_STOP_SOURCES = frozenset({"orb_low", "support_zone_lo", "support"})


@dataclass(frozen=True)
class StrategySpec:
    """전략 1개의 선언. ``manage``/``grade_risk_mult``/``stop_source`` = None 이면 글로벌 기본
    (오버라이드 0 = 기존 동작 byte-identical). 값 오버라이드는 각 전략 트랙(S01~)의 research/plan 을 거쳐 설정."""

    strategy_id: str                     # flow/13 카탈로그와 1:1 (예: "S01_orb")
    playbooks: tuple[str, ...]           # 이 전략이 소유한 playbook (PLAYBOOKS ⊆ 강제)
    archetype: str                       # BREAKOUT/RECLAIM/PULLBACK (watcher 와 드리프트 가드)
    enabled: bool = True                 # 기본 true — false = 격리·수리 중
    manage: ManageParams | None = None   # 전략별 관리 오버라이드 (P4 훅·None=글로벌)
    grade_risk_mult: dict[str, float] | None = None  # 전략별 등급 배수 오버라이드 (P2·None=공통)
    # S0D-D0: 이 전략의 손절 기준 구조 레벨(KeyLevels 필드명·∈ _STOP_SOURCES). None = 기존 tier
    # ATR 배수 스톱(byte-identical). 예: S01_orb="orb_low"(레인지 하단). 사이저가 구조-버퍼로 배치
    # (risk_sizer.size_long·버퍼가 곧 최소거리 보장자).
    stop_source: str | None = None
    # S01-Q2(flow/13, 2026-07-03): 단타 전략은 장마감 연속체결 종료(15:20) 직전 강제청산
    # (research S01-01 Q3: 15:19 하드컷·동시호가 반전 회피). 스윙/이벤트는 False(오버나이트 허용).
    eod_flatten: bool = False
    # R2(flow/13, 2026-07-03): 분산 테이블 흡수 — 이 전략(primary playbook)이 트리거·activation 되는 축을
    # 여기 단일 선언한다. 파생 함수(derive_watcher_spec/derive_scenario_geometry/derive_activation_by_playbook)가
    # watcher._PLAYBOOK_SPEC·thesis_classifier._SCENARIO_GEOMETRY·activation_policy.by_playbook 를 구축한다.
    # trigger_chain = watcher 가 트리거 레벨을 찾는 우선순위 소스 체인(첫 유한 양수 레벨 win). scanner scenario
    # geometry 는 라이브 ``snapshot.*`` 를 제거한 파생(스캐너에 시세 부재). archetype 이 이미 있으므로 여기엔
    # 소스 체인·activation 조건만 싣는다(값은 R2 이전 3테이블에서 verbatim 이식 — 행동 byte-identical).
    trigger_chain: tuple[str, ...] = ()
    activation_required: tuple[str, ...] = ()

    def __post_init__(self) -> None:
        if not self.strategy_id.strip():
            raise ValueError("StrategySpec.strategy_id must be non-empty")
        if not self.playbooks:
            raise ValueError(f"StrategySpec {self.strategy_id}: playbooks must be non-empty")
        unknown = set(self.playbooks) - PLAYBOOKS
        if unknown:
            raise ValueError(
                f"StrategySpec {self.strategy_id}: unknown playbooks {sorted(unknown)}"
            )
        if self.archetype not in _ARCHETYPES:
            raise ValueError(
                f"StrategySpec {self.strategy_id}: archetype {self.archetype!r} "
                f"not in {sorted(_ARCHETYPES)}"
            )
        if self.stop_source is not None and self.stop_source not in _STOP_SOURCES:
            raise ValueError(
                f"StrategySpec {self.strategy_id}: stop_source {self.stop_source!r} "
                f"not in {sorted(_STOP_SOURCES)}"
            )


# 카탈로그 SSOT = flow/13_strategies/plan.md (S01~S08). playbook→전략 매핑은 유일해야
# 하며(아래 역인덱스가 중복 시 import 시점 fail-loud), 9개 playbook 전부가 정확히 한 전략에 속한다.
STRATEGY_REGISTRY: tuple[StrategySpec, ...] = (
    # 단타(intraday) 전략 = eod_flatten=True(15:19 하드컷). S03 은 단타/스윙 눌림을 분리(S01-Q2 결정):
    # 한 전략에 묶으면 단타 전용 규칙(EOD)을 못 실어서 → 의미상으로도 별개 전략.
    StrategySpec("S01_orb", ("INTRADAY_ORB",), "BREAKOUT", stop_source="orb_low", eod_flatten=True,
                 trigger_chain=("orb_high",), activation_required=("orb_hold", "rvol_confirm")),
    StrategySpec("S02_vwap_reclaim", ("INTRADAY_VWAP_RECLAIM",), "RECLAIM", eod_flatten=True,
                 trigger_chain=("snapshot.vwap", "key_levels.vwap"), activation_required=("vwap_control",)),
    StrategySpec("S03d_pullback_day", ("INTRADAY_PULLBACK_RETEST",), "PULLBACK", eod_flatten=True,
                 trigger_chain=("support",), activation_required=("level_respect",)),
    StrategySpec("S03s_pullback_swing", ("SWING_PULLBACK_BUY",), "PULLBACK",
                 trigger_chain=("support",), activation_required=("level_respect",)),
    StrategySpec("S04_swing_breakout", ("SWING_BREAKOUT",), "BREAKOUT",
                 trigger_chain=("resistance", "prior_high"), activation_required=("level_respect", "rvol_confirm")),
    StrategySpec("S05_momentum_chase", ("INTRADAY_MOMENTUM_CHASE",), "BREAKOUT", eod_flatten=True,
                 trigger_chain=("prior_high",), activation_required=("vwap_control", "rvol_confirm")),
    StrategySpec("S06_trend_follow", ("SWING_TREND_FOLLOW",), "PULLBACK",
                 trigger_chain=("support",), activation_required=()),
    StrategySpec("S07_gap_fill", ("EVENT_GAP_FILL",), "PULLBACK",
                 trigger_chain=("premarket_low", "support"), activation_required=("vwap_control",)),
    StrategySpec("S08_event_continuation", ("EVENT_CONTINUATION",), "BREAKOUT",
                 trigger_chain=("resistance", "prior_high"), activation_required=("catalyst_confirm", "rvol_confirm")),
)

_BY_PLAYBOOK: dict[str, StrategySpec] = {}
for _spec in STRATEGY_REGISTRY:
    for _pb in _spec.playbooks:
        if _pb in _BY_PLAYBOOK:
            raise ValueError(
                f"playbook {_pb!r} mapped to two strategies "
                f"({_BY_PLAYBOOK[_pb].strategy_id}, {_spec.strategy_id})"
            )
        _BY_PLAYBOOK[_pb] = _spec

# R2 검수 S3-2: 전량 커버 강제 — 레지스트리에서 전략이 삭제되면 해당 playbook은 watcher .get→None
# 침묵 무트리거(진입 기회 상실)가 되므로 import 시점 fail-loud(⊆는 __post_init__, ⊇는 여기).
if set(_BY_PLAYBOOK) != PLAYBOOKS:
    raise ValueError(
        f"strategy registry does not cover all playbooks: "
        f"missing={sorted(PLAYBOOKS - set(_BY_PLAYBOOK))}"
    )


_BY_ID: dict[str, StrategySpec] = {s.strategy_id: s for s in STRATEGY_REGISTRY}


def resolve_strategy_id(strategy_id: str) -> StrategySpec | None:
    """strategy_id → StrategySpec (P4 관리 오버라이드 조인). 미등록 = None(글로벌 기본)."""
    return _BY_ID.get(strategy_id)


def eod_flatten_enabled(strategy_id: str | None) -> bool:
    """R4-a-1(불변식 ②): 이 전략이 장마감 강제청산(단타 EOD) 대상인가 = L1 결정 정책.

    실행 계층(order_loop·shadow)이 StrategySpec.eod_flatten 필드를 직접 해석하던 것을 이 함수 호출로
    치환한다 — 전략 정책을 아는 곳은 L1 단 하나(전략은 주문을 모르고 실행은 전략을 모른다). semantics 는
    기존과 완전 동일: strategy_id None(구 포지션·비전략 leg) 또는 미등록 = False(글로벌 오버나이트 기본).
    """
    if strategy_id is None:
        return False
    spec = _BY_ID.get(strategy_id)
    return spec is not None and spec.eod_flatten


def resolve_strategy(playbook: str) -> StrategySpec | None:
    """primary playbook → StrategySpec. 미등록 playbook = None (전략 레이어 밖 — 게이트 없음:
    None 을 차단으로 해석하지 말 것 — 조용한 무거래 침묵 금지)."""
    return _BY_PLAYBOOK.get(playbook)


def derive_watcher_spec() -> dict[str, tuple[str, tuple[str, ...]]]:
    """R2: playbook → (archetype str, trigger_chain). watcher._PLAYBOOK_SPEC 의 파생 소스.

    archetype 은 str(BREAKOUT/RECLAIM/PULLBACK) — enum 변환은 소비자(watcher)가 순환 import 를
    피하려 자기 쪽에서 수행(Archetype[archetype]). trigger_chain 은 verbatim(값 이동만)."""
    return {
        pb: (spec.archetype, spec.trigger_chain)
        for spec in STRATEGY_REGISTRY
        for pb in spec.playbooks
    }


def derive_scenario_geometry() -> dict[str, tuple[str, tuple[str, ...]]]:
    """R2: playbook → (archetype 소문자 라벨, 진입 소스 체인). thesis_classifier._SCENARIO_GEOMETRY 파생.

    투영 규칙: watcher trigger_chain 에서 라이브 ``snapshot.*`` 소스 제거(스캐너에 시세 부재) + archetype
    소문자화(Archetype.value 규약과 정합)."""
    return {
        pb: (
            spec.archetype.lower(),
            tuple(s for s in spec.trigger_chain if not s.startswith("snapshot.")),
        )
        for spec in STRATEGY_REGISTRY
        for pb in spec.playbooks
    }


def derive_activation_by_playbook() -> dict[str, tuple[str, ...]]:
    """R2: playbook → baseline activation 조건. activation_policy.by_playbook 파생(verbatim)."""
    return {
        pb: spec.activation_required
        for spec in STRATEGY_REGISTRY
        for pb in spec.playbooks
    }


def resolve_stop_source_level(spec: StrategySpec | None, key_levels: object) -> float | None:
    """S0D-D0: ``spec.stop_source`` 필드명으로 후보 ``key_levels`` 의 구조 스톱 레벨 값을 뽑는다.

    spec/stop_source 부재·레벨 부재·비유한·<=0 → **None**(honest — 호출부는 기존 tier ATR 경로로
    fallback). 순수 함수 — order/observe/shadow 가 같은 candidate.key_levels 로 같은 값을 얻어 parity.
    (key_levels 는 KeyLevels dataclass; getattr 로 duck-type 접근.)"""
    if spec is None or spec.stop_source is None:
        return None
    level = getattr(key_levels, spec.stop_source, None)
    if level is None or not isinstance(level, (int, float)):
        return None
    val = float(level)
    if not math.isfinite(val) or val <= 0.0:
        return None
    return val


def parse_disabled_strategies(raw: str | None) -> frozenset[str]:
    """env ``STRATEGY_DISABLED``("S05_momentum_chase,S07_gap_fill") → 격리 집합.

    미등록 strategy_id 는 boot fail-loud — 오타가 조용히 "아무것도 안 끔"이 되는 것을 차단
    (env-tunable 값의 boot 검증 관례와 정합)."""
    if not raw or not raw.strip():
        return frozenset()
    ids = frozenset(t.strip() for t in raw.split(",") if t.strip())
    known = {s.strategy_id for s in STRATEGY_REGISTRY}
    unknown = ids - known
    if unknown:
        raise ValueError(
            f"STRATEGY_DISABLED unknown strategy ids {sorted(unknown)} (known: {sorted(known)})"
        )
    return ids


def select_primary_playbook(
    allowed_playbooks: Sequence[str], *, style: str | None
) -> str | None:
    """sleeve-aware primary 선택. style=SWING이면 첫 SWING_* playbook(리스트 순서 유지),
    그 외(None/DAY/SWING_* 부재)는 기존 [0] — 단일-playbook·비스윙 후보는 byte-identical."""
    if not allowed_playbooks:
        return None
    if style == "SWING":
        for pb in allowed_playbooks:
            if pb.startswith("SWING_"):
                return pb
    return allowed_playbooks[0]


def strategy_disabled(
    candidate_playbooks: tuple[str, ...], disabled: frozenset[str], *, style: str | None
) -> str | None:
    """primary playbook(sleeve-aware·select_primary_playbook)의 전략이 격리 중이면 strategy_id
    반환(진입 veto 사유), 아니면 None. 진입 경로 전용 — 보유 관리/청산은 무게이트.
    style 은 keyword 필수(기본값 없음) — 누락 시 veto 축이 entry primary 와 침묵 분열하는
    latent coupling 차단(2026-07-05 v3-safety S3-1)."""
    if not disabled or not candidate_playbooks:
        return None
    primary = select_primary_playbook(candidate_playbooks, style=style)
    spec = _BY_PLAYBOOK.get(primary) if primary is not None else None
    if spec is not None and spec.strategy_id in disabled:
        return spec.strategy_id
    return None
