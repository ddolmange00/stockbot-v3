"""W7-2: 시나리오 무효화(ABORTED) → 워치리스트 자동 강등.

계약:
① 무효화/구조 붕괴 계열 reason → ``scenario_invalidated:<reason>`` (셋업 분류)
② TTL/orphan/handoff 등 수명 관리 reason → None (유지)
③ 미지/애매 reason → None (보수·유지)
④ 배선 통합: ABORTED 전이 발생 시 종목은 active 유지 + action_state=MONITOR
⑤ 워치 스토어 write 실패 시 advance 틱 예외 미전파(fail-soft)
⑥ 시각대와 무관하게 setup 실패가 종목 제거시각을 만들지 않음
⑦ CURATION_WRITE_LOCK 경합 시 timeout skip(하드 블록 없음·락 미보유 release 없음)
⑧ core/전술/수동 등록 모두 개별 셋업과 종목 관찰 가설을 분리해 존치
"""
from __future__ import annotations

import pytest

from stockbot.scenario.watchlist import (
    removal_reason_for_scenario_abort,
)


# ── ① 무효화/구조 붕괴 → 제거 ──────────────────────────────────────────────────
@pytest.mark.parametrize(
    "reason",
    [
        "invalidation",
        "price_stop",
        "c1c_retest",
        "c1c_retest_minute",
        "preentry_pattern_failed",
        "pattern_or_structure_failed",
        "price_below_scenario_stop",
    ],
)
def test_invalidation_reason_maps_to_removal(reason: str):
    assert removal_reason_for_scenario_abort(reason) == f"scenario_invalidated:{reason}"


def test_invalidation_reason_with_suffix_head_matches():
    # 미래 접미(``invalidation:vwap_loss``)도 head 토큰으로 흡수 → 제거.
    assert (
        removal_reason_for_scenario_abort("invalidation:vwap_loss")
        == "scenario_invalidated:invalidation:vwap_loss"
    )


# ── ② 수명 관리(TTL/orphan/handoff) → 유지 ──────────────────────────────────────
@pytest.mark.parametrize("reason", ["ttl_expired", "orphan_no_position", "handoff"])
def test_lifecycle_reason_keeps_watchlist(reason: str):
    assert removal_reason_for_scenario_abort(reason) is None


# ── ③ 미지/애매 → 유지(보수) ────────────────────────────────────────────────────
@pytest.mark.parametrize("reason", ["something_weird", "", None])
def test_ambiguous_reason_keeps_watchlist(reason):
    assert removal_reason_for_scenario_abort(reason) is None
