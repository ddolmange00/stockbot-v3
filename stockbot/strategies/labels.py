"""2단 전략 라벨 — 1차(스캔 전략 provenance) + 2차(진입 대기 상태) 라벨 도출 (D3-1·D3-3).

flow_V2/strategy/README.md §4 (2차 라벨). 2단 라벨 = 후보 표시 계약(owner 지시):
  ① scan_strategy(1차) = 어떤 검색식/엔진 조합이 이 후보를 뽑았나(provenance 라벨).
  ② entry_strategy(2차) = 장중 진입의 현재 대기 상태(EntryStrategyLabel).

1차 도출 우선순위(derive_scan_strategy) = ① SCREENER_* cohort(검색식 최명시) ② specialist DETECTED
대표(strategy_catalog grant-trigger 매핑) ③ candidate_type[0] fallback(coarse). 2차 도출은 v0 근사
(derive_entry_strategy_v0) — SL1b 의 스캔→진입 정합 매트릭스 lookup 이 이 함수를 교체한다(D3-2).

trade-inert: 라벨은 표시·매트릭스 키 전용(랭킹 점수·정렬·진입 게이트 무영향, 원칙 G). 어휘는 전부 기존
SSOT 재사용(screeners.SCREENER_TAGS·strategy_catalog grant-trigger·strategy_spec archetype — 리터럴 날조
금지). 순수·결정론(같은 입력 → 같은 출력).
"""
from __future__ import annotations

from collections.abc import Iterable, Sequence
from enum import StrEnum

from stockbot.shared.contracts.candidate_schema import PLAYBOOK_ORDER, PLAYBOOKS
from stockbot.shared.contracts.strategy_catalog import derive_grant_trigger_map
from stockbot.strategies.ranking.screeners import SCREENER_TAGS
from stockbot.strategies.strategy_spec import derive_watcher_spec, resolve_strategy


class EntryStrategyLabel(StrEnum):
    """2차 라벨 = 장중 진입 대기 상태(D3-3). SL1b 매트릭스가 scan_strategy → 이 라벨 집합을 결정한다."""

    SUPPORT_WAIT = "SUPPORT_WAIT"                    # 지지선/지지 존 터치 대기(PULLBACK archetype)
    BREAKOUT_WAIT = "BREAKOUT_WAIT"                  # 돌파 트리거 대기(BREAKOUT archetype)
    VWAP_RECLAIM_WAIT = "VWAP_RECLAIM_WAIT"          # VWAP 회복 대기(RECLAIM archetype)
    RETEST_WAIT = "RETEST_WAIT"                      # 돌파 후 되돌림 리테스트 대기(watcher chase-강등 상태 표면화)
    REVERSAL_CONFIRM_WAIT = "REVERSAL_CONFIRM_WAIT"  # 반등 확인 대기(CRR·reversal 게이트)
    IMMEDIATE = "IMMEDIATE"                          # 즉시 진입(LOOSE — B-1 트랙; v0 도출 미발급)
    # 빗각(추세선) 터치 대기 — B1(2026-07-12) 좌표 생산 신설(stockbot/structure/trendline.py)로 발급 개시.
    # 발급 지점 = 랭커 _refine_entry_strategy_trendline(매트릭스 lookup 결과를 가산 정밀화): 추세선이
    # 후보의 최근접 지지인 지지-대기(SUPPORT_WAIT/None) 후보만 이 라벨로 정밀화(회귀 0·다른 자세 flip
    # 금지). scan-strategy 조건부 매트릭스(resolve_entry_strategy)는 좌표를 못 봐서 이 라벨을 직접 내지
    # 않는다 — 좌표 의존이라 후단 refine 이 담당(2단 라벨 정합).
    TRENDLINE_WAIT = "TRENDLINE_WAIT"


# 2차 라벨 어휘(스키마 검증·표시 계약이 참조할 수 있는 화이트리스트). StrEnum 멤버는 str 이라 값 멤버십.
ENTRY_STRATEGY_LABELS: frozenset[str] = frozenset(label.value for label in EntryStrategyLabel)


# ── 1차 스캔 전략 도출 ──────────────────────────────────────────────────────────
# specialist DETECTED 태그 → playbook 역인덱스. strategy_catalog 의 grant-trigger 맵(RECONSTRUCTABLE
# 전략만 — ranker 복합 grant[EVENT_CONTINUATION·VALUE_PULLBACK_BUY]은 단일 태그로 안 줄어 제외)에서 파생.
# 태그는 catalog import 가드로 playbook 당 유일 → 역매핑 결정론(원칙 A·드리프트 시 catalog 가 fail-loud).
_TAG_TO_PLAYBOOK: dict[str, str] = {
    tag: playbook
    for playbook, tags in derive_grant_trigger_map().items()
    for tag in tags
}
_PB_ORDER_IDX: dict[str, int] = {pb: i for i, pb in enumerate(PLAYBOOK_ORDER)}


def derive_scan_strategy(
    engine_votes: Iterable[str], candidate_types: Sequence[str]
) -> tuple[str | None, tuple[str, ...]]:
    """(primary 1차 라벨, 전체 스캔 전략 tuple) 도출. 순수·결정론·부수효과 없음.

    우선순위: ① SCREENER_* cohort(SCREENER_TAGS canonical 순 — 복수 매칭 시 tie-break) ② specialist
    DETECTED 대표 → playbook(grant-trigger 매핑·PLAYBOOK_ORDER 순·매핑 불가 태그는 무시) ③
    candidate_type[0] fallback. primary = 전체 tuple 의 [0](비면 None). candidate_type fallback 은
    ①② 가 하나도 없을 때만 tuple 에 실린다(cohort/DETECTED 가 있으면 coarse type 은 배제 — 검색식이 더 명시).
    """
    votes = frozenset(engine_votes)
    all_strategies: list[str] = []
    # ① SCREENER_* cohort — 검색식이 후보를 가장 명시적으로 정의. SCREENER_TAGS 순으로 결정론 tie-break.
    for tag in SCREENER_TAGS:
        if tag in votes:
            all_strategies.append(tag)
    # ② specialist DETECTED 대표 → playbook. 같은 playbook 다중 태그 → 1회. PLAYBOOK_ORDER 순 결정론.
    matched_playbooks: set[str] = {
        pb for tag in votes if (pb := _TAG_TO_PLAYBOOK.get(tag)) is not None
    }
    for playbook in sorted(
        matched_playbooks, key=lambda p: (_PB_ORDER_IDX.get(p, len(PLAYBOOK_ORDER)), p)
    ):
        all_strategies.append(playbook)
    if all_strategies:
        return all_strategies[0], tuple(all_strategies)
    # ③ coarse fallback — candidate_type[0](스키마가 이미 검증한 값). 부재 시 None.
    if candidate_types:
        primary = candidate_types[0]
        return primary, (primary,)
    return None, ()


# ── 2차 진입 라벨 v0 근사(SL1b 매트릭스가 교체) ──────────────────────────────────
# archetype(strategy_spec SSOT: BREAKOUT/RECLAIM/PULLBACK) → 진입 대기 라벨. 특정 playbook 은 archetype
# 보다 정밀한 대기 상태를 가짐(RETEST/REVERSAL_CONFIRM) → override 우선.
_ARCHETYPE_ENTRY_V0: dict[str, EntryStrategyLabel] = {
    "BREAKOUT": EntryStrategyLabel.BREAKOUT_WAIT,
    "RECLAIM": EntryStrategyLabel.VWAP_RECLAIM_WAIT,
    "PULLBACK": EntryStrategyLabel.SUPPORT_WAIT,
}
_PLAYBOOK_ENTRY_OVERRIDE_V0: dict[str, EntryStrategyLabel] = {
    "INTRADAY_PULLBACK_RETEST": EntryStrategyLabel.RETEST_WAIT,
    "VALUE_PULLBACK_BUY": EntryStrategyLabel.REVERSAL_CONFIRM_WAIT,
    # S10(배치2): Wyckoff Spring = 리클레임 확인 후 진입 — 단순 지지 대기가 아니라 spring 실패 시
    # 브레이크다운이므로 반전 확인 대기가 정직한 라벨(S09 동형).
    "WYCKOFF_SPRING": EntryStrategyLabel.REVERSAL_CONFIRM_WAIT,
}
# 드리프트 가드(원칙 A·미래 결합 J): override playbook ∈ PLAYBOOKS · archetype 매핑이 registry 전
# archetype 을 커버(strategy_spec 이 신 archetype 추가 시 import-time fail-loud).
_unknown_override = set(_PLAYBOOK_ENTRY_OVERRIDE_V0) - set(PLAYBOOKS)
if _unknown_override:
    raise RuntimeError(f"entry override references unknown playbooks: {sorted(_unknown_override)}")
_registry_archetypes = frozenset(archetype for archetype, _ in derive_watcher_spec().values())
_uncovered_archetypes = _registry_archetypes - set(_ARCHETYPE_ENTRY_V0)
if _uncovered_archetypes:
    raise RuntimeError(f"entry v0 missing archetype mapping: {sorted(_uncovered_archetypes)}")


def derive_entry_strategy_v0(allowed_playbooks: Sequence[str]) -> str | None:
    """v0 2차 라벨 근사 — primary playbook → archetype → 진입 대기 라벨. 순수·결정론·부수효과 없음.

    ⚠️ SL1b 가 scan_strategy → 진입 전략 정합 매트릭스 lookup 으로 이 함수를 교체한다(D3-2·D3-3). playbook
    없는(vote-only) 후보 = None(매트릭스가 scan_strategy 기반 fallback 담당). IMMEDIATE(B-1 LOOSE 트랙)·
    TRENDLINE_WAIT(빗각 좌표 선결)은 v0 미발급. allowed_playbooks[0] = ranker 가 PLAYBOOK_ORDER canonical
    정렬한 primary(결정론). 미등록 playbook(전략 레이어 밖) = None(조용한 차단 아님 — 라벨 부재만).
    """
    if not allowed_playbooks:
        return None
    primary_playbook = allowed_playbooks[0]
    override = _PLAYBOOK_ENTRY_OVERRIDE_V0.get(primary_playbook)
    if override is not None:
        return override.value
    spec = resolve_strategy(primary_playbook)
    if spec is None:
        return None
    label = _ARCHETYPE_ENTRY_V0.get(spec.archetype)
    return label.value if label is not None else None
