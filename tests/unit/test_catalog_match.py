"""전략 후보 ↔ 카탈로그 자동 대조(KN-1) 테스트.

두 축을 잠근다.
  · **드리프트 가드** — 개념 사전이 지목하는 카탈로그 키는 전부 실존해야 한다. 엔진 이름이 바뀌거나
    검색식이 사라지면 여기서 깨진다(사전이 조용히 낡아 "가장 가까운 것"을 유령으로 가리키는 경로 차단).
  · **판정 방향** — 신규 쪽으로 보수적인가. 진입 축 하나만 겹치면 EXISTS 가 아니라 VARIANT 이고,
    맥락 축만 겹치면 VARIANT, 아무것도 안 겹치면 NOVEL 이다.
"""
from __future__ import annotations

import pytest

from stockbot.analysis.strategy_catalog_match import CONCEPTS, catalog_digest, match_catalog
from stockbot.shared.contracts.strategy_proposal import (
    CATALOG_VERDICT_EXISTS,
    CATALOG_VERDICT_NOVEL,
    CATALOG_VERDICT_VARIANT,
    StrategyProposalContractError,
    more_novel,
)


def _catalog_keys() -> frozenset[str]:
    """현재 카탈로그의 전 키(엔진명 + 검색식 태그 + playbook) — 정의를 직접 읽는다(사본 금지)."""
    from stockbot.strategies.engine_registry import all_engine_names
    from stockbot.strategies.ranking.screeners import SCREENER_TAGS
    from stockbot.strategies.strategy_spec import PLAYBOOKS

    return frozenset({*all_engine_names(), *SCREENER_TAGS, *PLAYBOOKS})


def test_every_concept_ref_exists_in_the_live_catalog():
    """사전이 가리키는 엔진·검색식·playbook 이 실제로 존재하는지(사본·유령 지목 차단)."""
    keys = _catalog_keys()
    dangling = {
        concept.key: [ref for ref in concept.refs if ref not in keys]
        for concept in CONCEPTS
    }
    dangling = {key: refs for key, refs in dangling.items() if refs}
    assert dangling == {}, f"카탈로그에 없는 참조: {dangling}"


def test_concept_keys_and_terms_are_unique_and_non_empty():
    keys = [concept.key for concept in CONCEPTS]
    assert len(keys) == len(set(keys))
    for concept in CONCEPTS:
        assert concept.terms and concept.refs and concept.label


def test_breakout_with_volume_confirmation_is_recognized_as_existing():
    """스모크 기준선 — '전고점 돌파 + 거래량 확인'은 SWING_BREAKOUT 계열로 잡혀야 한다."""
    match = match_catalog(
        name="돌파 매매 기법",
        entry_logic="전고점 돌파 시 거래량 확인 후 진입한다",
        exit_logic="손절은 돌파선 아래",
    )
    assert match.verdict == CATALOG_VERDICT_EXISTS
    assert "breakout_pivot" in match.matched_by
    assert "SWING_BREAKOUT" in match.catalog_refs
    assert "momentum_breakout_engine" in match.catalog_refs


def test_single_entry_axis_is_a_variant_not_existing():
    """한 축만 겹치면 '이미 있음'이 아니다 — 같은 진입을 다른 규칙으로 쓰는 변형일 수 있다."""
    match = match_catalog(name="갭 전략", entry_logic="갭업 종목을 산다")
    assert match.verdict == CATALOG_VERDICT_VARIANT
    assert match.difference_note


def test_context_only_match_is_a_variant_with_reason():
    match = match_catalog(name="외국인 따라가기", entry_logic="외국인 순매수가 이어지면 매수")
    assert match.verdict == CATALOG_VERDICT_VARIANT
    assert "진입 규칙" in match.difference_note


def test_unmatched_strategy_is_novel_and_says_the_limit():
    match = match_catalog(
        name="월령 매매", entry_logic="보름달 3일 전 매수", exit_logic="그믐에 매도",
    )
    assert match.verdict == CATALOG_VERDICT_NOVEL
    assert match.matched_by == ()
    # 기계 한계를 판정에 적어 둔다(키워드 축이라 표현이 다르면 못 잡는다).
    assert "키워드" in match.difference_note


def test_machine_verdict_is_recorded_alongside_the_final_verdict():
    match = match_catalog(name="눌림목 매수", entry_logic="20일선 눌림에서 거래량 감소 후 매수")
    assert match.machine_verdict == match.verdict


def test_more_novel_only_moves_toward_novelty():
    assert more_novel(CATALOG_VERDICT_EXISTS, CATALOG_VERDICT_NOVEL) == CATALOG_VERDICT_NOVEL
    assert more_novel(CATALOG_VERDICT_NOVEL, CATALOG_VERDICT_EXISTS) == CATALOG_VERDICT_NOVEL
    assert more_novel(CATALOG_VERDICT_VARIANT, CATALOG_VERDICT_EXISTS) == CATALOG_VERDICT_VARIANT
    with pytest.raises(StrategyProposalContractError):
        more_novel("MAYBE", CATALOG_VERDICT_NOVEL)


def test_catalog_digest_is_derived_from_the_live_registries():
    digest = catalog_digest()
    assert "SWING_BREAKOUT" in digest
    assert len(digest.splitlines()) == len(CONCEPTS)
