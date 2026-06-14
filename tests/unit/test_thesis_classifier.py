"""thesis_classifier — 매매 논리 메타 결정론 도출 검증 (슬라이스 1b)."""
from __future__ import annotations

import pytest

from common.contracts.candidate_schema import (
    EXPECTED_PATHS,
    INVALIDATION_CONDITIONS,
    THESIS_TYPES,
    KeyLevels,
)
from v3_discord.scanner.pipeline.thesis_classifier import ThesisMeta, classify_thesis


def _classify(types=(), playbooks=(), votes=(), kl=None):
    return classify_thesis(types, playbooks, votes, kl or KeyLevels())


def test_pullback_playbook_maps_full_thesis():
    kl = KeyLevels(support_zone_lo=72000.0, support_zone_hi=72800.0, support_zone_count=3)
    m = _classify(types=("SWING_PULLBACK",), playbooks=("SWING_PULLBACK_BUY",), kl=kl)
    assert isinstance(m, ThesisMeta)
    assert m.thesis_type == "pullback_to_support_long"
    assert m.style == "SWING"
    assert m.expected_path == "pullback_to_support_rebound"
    assert "support_break_close" in m.invalidation
    # 눌림형 추격상한 = support_zone_hi x 1.02
    assert m.do_not_chase_above == pytest.approx(72800.0 * 1.02, rel=1e-6)


def test_breakout_playbook_and_chase_cap_off_resistance():
    kl = KeyLevels(resistance=80000.0)
    m = _classify(types=("SWING_BREAKOUT",), playbooks=("SWING_BREAKOUT",), kl=kl)
    assert m.thesis_type == "breakout_momentum_long"
    assert m.expected_path == "breakout_extension"
    assert m.do_not_chase_above == pytest.approx(80000.0 * 1.03, rel=1e-6)  # 돌파형 x1.03


def test_oversold_vote_overrides_playbook():
    m = _classify(playbooks=("SWING_BREAKOUT",), votes=("CONNORS_RSI_OVERSOLD",))
    assert m.thesis_type == "oversold_reversion_long"   # override, breakout 아님
    assert m.expected_path == "oversold_snapback"


def test_supply_vote_when_base_is_event():
    m = _classify(playbooks=("EVENT_CONTINUATION",), votes=("SUPPLY_FOREIGN_INST_STREAK",))
    assert m.thesis_type == "supply_accumulation_long"


def test_sector_leading_pullback_upgrades_to_sector_strength():
    m = _classify(playbooks=("SWING_PULLBACK_BUY",), votes=("SECTOR_LEADING",))
    assert m.thesis_type == "sector_strength_long"
    assert "sector_rs_break" in m.invalidation


def test_intraday_style_is_day():
    m = _classify(types=("INTRADAY_ORB",), playbooks=("INTRADAY_ORB",))
    assert m.style == "DAY"
    assert m.thesis_type == "breakout_momentum_long"


def test_honest_none_on_empty_input():
    m = _classify()
    assert m.thesis_type is None and m.style is None and m.expected_path is None
    assert m.invalidation == () and m.do_not_chase_above is None


def test_do_not_chase_none_when_no_level():
    m = _classify(playbooks=("SWING_BREAKOUT",))  # resistance 없음
    assert m.thesis_type == "breakout_momentum_long"
    assert m.do_not_chase_above is None            # honest: 레벨 없으면 None


def test_all_mapped_outputs_in_contract_whitelists():
    # 모든 thesis_type/expected_path/invalidation 출력이 계약 화이트리스트 안(드리프트 0).
    seen_types, seen_paths, seen_inv = set(), set(), set()
    for pb in ("SWING_PULLBACK_BUY", "SWING_BREAKOUT", "INTRADAY_ORB", "INTRADAY_VWAP_RECLAIM",
               "SWING_TREND_FOLLOW", "EVENT_GAP_FILL", "EVENT_CONTINUATION",
               "INTRADAY_PULLBACK_RETEST", "INTRADAY_MOMENTUM_CHASE"):
        m = _classify(playbooks=(pb,))
        if m.thesis_type:
            seen_types.add(m.thesis_type)
        if m.expected_path:
            seen_paths.add(m.expected_path)
        seen_inv.update(m.invalidation)
    # override 경로도 포함
    for v in ("CONNORS_RSI_OVERSOLD", "SUPPLY_FOREIGN_INST_STREAK"):
        m = _classify(playbooks=("EVENT_CONTINUATION",), votes=(v,))
        seen_types.add(m.thesis_type)
    assert seen_types <= THESIS_TYPES
    assert seen_paths <= EXPECTED_PATHS
    assert seen_inv <= INVALIDATION_CONDITIONS
    assert len(seen_types) >= 6   # 실제로 다양한 type을 도출하는지(비공허)


def test_ranking_inert_pure_function():
    # 같은 입력 → 같은 출력(결정론), 입력 객체 무변경(순수).
    types, pbs, votes = ("SWING_PULLBACK",), ("SWING_PULLBACK_BUY",), ("SECTOR_LEADING",)
    kl = KeyLevels(support=70000.0)
    a = classify_thesis(types, pbs, votes, kl)
    b = classify_thesis(types, pbs, votes, kl)
    assert a == b
