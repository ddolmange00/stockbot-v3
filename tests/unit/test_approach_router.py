"""approach_router — 매물대 접근 돌파/유지 라우팅 (W3-5·A-6 후반).

분기표(원칙 H): {재료 유/무/강약} x {4분류(BREAK/HOLD/NEUTRAL/CONFLICT)} x {재정렬 결과} +
NEUTRAL byte-parity + CONFLICT deny(evidence_conflict) + classify_thesis 통합 발화 영향.
"""
from __future__ import annotations

import pytest

from stockbot.scenario.scenario_intake import (
    SKIP_EVIDENCE_CONFLICT,
    SKIP_NO_ENTRY_OR_STOP,
    _convert,
)
from stockbot.scenario.thesis_classifier import classify_thesis
from stockbot.shared.contracts.candidate_schema import (
    APPROACH_ROUTE_BREAK_LEAN,
    APPROACH_ROUTE_CONFLICT,
    APPROACH_ROUTE_HOLD_LEAN,
    APPROACH_ROUTE_NEUTRAL,
    ApproachFacts,
    CandidateSchemaError,
    KeyLevels,
    parse_candidate_item,
)
from stockbot.strategies.ranking.approach_router import (
    classify_approach,
    route_allowed_playbooks,
)

_CLEAR = "OVERHEAD_SUPPLY_CLEAR"
_HEAVY = "OVERHEAD_SUPPLY_HEAVY"
_BID = "OBI_BID_HEAVY"
_ASK = "OBI_ASK_HEAVY"


# ── 순수 라우터 분기표 ──────────────────────────────────────────────────────────
def test_break_lean_when_break_axes_dominate():
    d = classify_approach(ApproachFacts(rvol=3.0, buy_strength_pct=70.0), (_CLEAR, _BID))
    assert d.route == APPROACH_ROUTE_BREAK_LEAN
    assert set(d.break_signals) == {
        "rvol_explosion", "supply_clear", "obi_bid_heavy", "buy_strength_dominant",
    }
    assert d.hold_signals == ()


def test_hold_lean_when_hold_axes_dominate():
    d = classify_approach(ApproachFacts(rvol=0.5, buy_strength_pct=30.0), (_HEAVY, _ASK))
    assert d.route == APPROACH_ROUTE_HOLD_LEAN
    assert set(d.hold_signals) == {
        "rvol_exhaustion", "supply_heavy", "obi_ask_heavy", "buy_strength_weak",
    }
    assert d.break_signals == ()


def test_conflict_needs_two_of_each_split():
    # rvol 폭발 + 매수호가(돌파 2) ∧ 위 매물벽 + 체결강도 약함(유지 2) = coinflip.
    d = classify_approach(ApproachFacts(rvol=3.0, buy_strength_pct=30.0), (_HEAVY, _BID))
    assert d.route == APPROACH_ROUTE_CONFLICT
    assert set(d.break_signals) == {"rvol_explosion", "obi_bid_heavy"}
    assert set(d.hold_signals) == {"supply_heavy", "buy_strength_weak"}


def test_neutral_when_evidence_insufficient():
    # 단일 돌파 축(rvol만) → break_strong 미달 → NEUTRAL(fail-open).
    d = classify_approach(ApproachFacts(rvol=3.0), ())
    assert d.route == APPROACH_ROUTE_NEUTRAL
    assert d.break_signals == ("rvol_explosion",)


def test_neutral_when_all_materials_none():
    d = classify_approach(None, ())
    assert d.route == APPROACH_ROUTE_NEUTRAL
    assert d.break_signals == () and d.hold_signals == ()
    # 빈 ApproachFacts 도 동일(fail-open)
    assert classify_approach(ApproachFacts(), frozenset()).route == APPROACH_ROUTE_NEUTRAL


def test_buy_strength_none_cannot_conflict():
    # 체결강도 부재(대개 게이팅) → 3축만 → 상호배타라 2:2 분열 불가 → CONFLICT 안 됨.
    # rvol 폭발(돌파) + 위 매물벽(유지) + 매수호가(돌파) = 돌파2/유지1 → BREAK_LEAN.
    d = classify_approach(ApproachFacts(rvol=3.0), (_HEAVY, _BID))
    assert d.route == APPROACH_ROUTE_BREAK_LEAN


def test_buy_strength_neutral_band_no_axis():
    # 체결강도 40~60 중립대 → 축 기여 0.
    d = classify_approach(ApproachFacts(rvol=3.0, buy_strength_pct=50.0), (_CLEAR,))
    assert "buy_strength_dominant" not in d.break_signals
    assert "buy_strength_weak" not in d.hold_signals
    assert d.route == APPROACH_ROUTE_BREAK_LEAN  # rvol + clear = 2


def test_env_threshold_override(monkeypatch):
    monkeypatch.setenv("W3_5_RVOL_BREAK_THR", "5.0")
    # rvol=3.0 < 5.0 → 폭발 축 미발화 → clear 1축뿐 → NEUTRAL.
    d = classify_approach(ApproachFacts(rvol=3.0), (_CLEAR,))
    assert d.route == APPROACH_ROUTE_NEUTRAL


# ── 재정렬(재정렬만·grant 확대 0·byte-parity) ────────────────────────────────────
def test_reorder_break_puts_breakout_family_first():
    r = route_allowed_playbooks(
        ("SWING_PULLBACK_BUY", "SWING_BREAKOUT", "EVENT_CONTINUATION"), APPROACH_ROUTE_BREAK_LEAN,
    )
    assert r == ("SWING_BREAKOUT", "EVENT_CONTINUATION", "SWING_PULLBACK_BUY")


def test_reorder_hold_puts_hold_family_first():
    r = route_allowed_playbooks(
        ("SWING_BREAKOUT", "SWING_PULLBACK_BUY"), APPROACH_ROUTE_HOLD_LEAN,
    )
    assert r == ("SWING_PULLBACK_BUY", "SWING_BREAKOUT")


def test_reorder_neutral_and_conflict_are_identity():
    pbs = ("SWING_BREAKOUT", "SWING_PULLBACK_BUY", "EVENT_CONTINUATION")
    assert route_allowed_playbooks(pbs, APPROACH_ROUTE_NEUTRAL) == pbs
    assert route_allowed_playbooks(pbs, APPROACH_ROUTE_CONFLICT) == pbs


def test_reorder_preserves_set_no_grant_expansion():
    pbs = ("SWING_PULLBACK_BUY", "SWING_BREAKOUT", "VALUE_PULLBACK_BUY")
    for route in (APPROACH_ROUTE_BREAK_LEAN, APPROACH_ROUTE_HOLD_LEAN):
        r = route_allowed_playbooks(pbs, route)
        assert set(r) == set(pbs) and len(r) == len(pbs)


def test_reorder_single_playbook_unchanged():
    assert route_allowed_playbooks(("SWING_BREAKOUT",), APPROACH_ROUTE_BREAK_LEAN) == (
        "SWING_BREAKOUT",
    )
    # 단일 family(둘 다 돌파) 도 무변경
    assert route_allowed_playbooks(
        ("SWING_BREAKOUT", "EVENT_CONTINUATION"), APPROACH_ROUTE_HOLD_LEAN,
    ) == ("SWING_BREAKOUT", "EVENT_CONTINUATION")


def test_reorder_stable_within_family():
    # HOLD_LEAN: 유지 family(PULLBACK 계열) 상대순서 보존.
    r = route_allowed_playbooks(
        ("EVENT_CONTINUATION", "SWING_PULLBACK_BUY", "VALUE_PULLBACK_BUY"), APPROACH_ROUTE_HOLD_LEAN,
    )
    assert r == ("SWING_PULLBACK_BUY", "VALUE_PULLBACK_BUY", "EVENT_CONTINUATION")


# ── classify_thesis 통합: 발화 영향(어떤 후보의 primary 가 바뀌나) ────────────────
def _thesis(playbooks, votes=(), af=None, kl=None):
    return classify_thesis(
        (), playbooks, votes, kl or KeyLevels(), approach_facts=af,
    )


def test_break_route_flips_primary_to_breakout():
    af = ApproachFacts(rvol=3.0, buy_strength_pct=70.0)
    m = _thesis(("SWING_PULLBACK_BUY", "SWING_BREAKOUT"), votes=(_CLEAR, _BID), af=af)
    assert m.approach_route == APPROACH_ROUTE_BREAK_LEAN
    assert m.allowed_playbooks == ("SWING_BREAKOUT", "SWING_PULLBACK_BUY")
    assert m.thesis_type == "breakout_momentum_long"  # 재정렬된 primary 를 따라감


def test_hold_route_flips_primary_to_pullback():
    af = ApproachFacts(rvol=0.5, buy_strength_pct=30.0)
    m = _thesis(("SWING_BREAKOUT", "SWING_PULLBACK_BUY"), votes=(_HEAVY, _ASK), af=af)
    assert m.approach_route == APPROACH_ROUTE_HOLD_LEAN
    assert m.allowed_playbooks == ("SWING_PULLBACK_BUY", "SWING_BREAKOUT")
    assert m.thesis_type == "pullback_to_support_long"


def test_neutral_route_byte_identical_to_no_approach():
    playbooks = ("SWING_BREAKOUT", "SWING_PULLBACK_BUY")
    kl = KeyLevels(resistance=80000.0)
    base = classify_thesis((), playbooks, (), kl)  # approach_facts 미주입
    neutral = _thesis(playbooks, af=ApproachFacts(rvol=3.0), kl=kl)  # 단일축 → NEUTRAL
    assert neutral.approach_route is None or neutral.approach_route == APPROACH_ROUTE_NEUTRAL
    # 재정렬·thesis·시나리오 전부 base 와 동일(byte-parity)
    assert neutral.allowed_playbooks == playbooks
    assert base.allowed_playbooks == playbooks
    assert neutral.thesis_type == base.thesis_type
    assert neutral.scenario_entry == base.scenario_entry
    assert neutral.scenario_stop == base.scenario_stop


def test_conflict_stamps_evidence_conflict_gap():
    af = ApproachFacts(rvol=3.0, buy_strength_pct=30.0)
    m = _thesis(("SWING_BREAKOUT", "SWING_PULLBACK_BUY"), votes=(_HEAVY, _BID), af=af)
    assert m.approach_route == APPROACH_ROUTE_CONFLICT
    assert m.scenario_gap_reason == "evidence_conflict"
    # CONFLICT 는 재정렬 안 함(원 순서 유지)
    assert m.allowed_playbooks == ("SWING_BREAKOUT", "SWING_PULLBACK_BUY")


def test_missing_approach_facts_is_neutral_default():
    m = _thesis(("SWING_BREAKOUT",))  # af=None
    assert m.approach_route is None or m.approach_route == APPROACH_ROUTE_NEUTRAL
    assert m.allowed_playbooks == ("SWING_BREAKOUT",)


# ── CONFLICT deny → scenario_intake 큐 미적재 + 사유 원장 ─────────────────────────
def _conflict_item():
    """CONFLICT 스탬프된 후보(좌표 유효)를 라운드트립으로 만든다."""
    raw = {
        "symbol": "005930", "rank": 1, "context_score": 1.0,
        "intraday_potential_score": 1.0, "swing_context_score": 1.0,
        "candidate_types": ["SWING_BREAKOUT"],
        "engine_family_scores": {},
        "allowed_playbooks": ["SWING_BREAKOUT"],
        "key_levels": {}, "activation_required": [], "risk_flags": [], "engine_votes": [],
        "scenario_entry": 80000.0, "scenario_stop": 78000.0,
        "scenario_gap_reason": "evidence_conflict",
        "approach_route": "CONFLICT",
    }
    return parse_candidate_item(raw)


def test_conflict_candidate_not_enqueued_and_recorded():
    item = _conflict_item()
    rec, reason, primary, _e2 = _convert(item, scan_profile=None, trading_date=None)
    assert rec is None                       # 큐 미적재
    assert reason == SKIP_EVIDENCE_CONFLICT   # 사유 원장(deny 관측)
    assert primary == "SWING_BREAKOUT"        # primary 는 resolve 됨(관측용)


def test_valid_coords_without_conflict_still_convert():
    raw = {
        "symbol": "005930", "rank": 1, "context_score": 1.0,
        "intraday_potential_score": 1.0, "swing_context_score": 1.0,
        "candidate_types": ["SWING_BREAKOUT"], "engine_family_scores": {},
        "allowed_playbooks": ["SWING_BREAKOUT"], "key_levels": {},
        "activation_required": [], "risk_flags": [], "engine_votes": [],
        "scenario_entry": 80000.0, "scenario_stop": 78000.0,
    }
    item = parse_candidate_item(raw)
    rec, reason, _p, _e2 = _convert(item, scan_profile=None, trading_date=None)
    assert rec is not None and reason is None


def test_no_coords_reason_unaffected_by_route():
    raw = {
        "symbol": "005930", "rank": 1, "context_score": 1.0,
        "intraday_potential_score": 1.0, "swing_context_score": 1.0,
        "candidate_types": ["SWING_BREAKOUT"], "engine_family_scores": {},
        "allowed_playbooks": ["SWING_BREAKOUT"], "key_levels": {},
        "activation_required": [], "risk_flags": [], "engine_votes": [],
        "approach_route": "BREAK_LEAN",
    }
    item = parse_candidate_item(raw)
    _rec, reason, _p, _e2 = _convert(item, scan_profile=None, trading_date=None)
    assert reason == SKIP_NO_ENTRY_OR_STOP  # 좌표 부재 사유(라우팅과 독립)


# ── 스키마 라운드트립(approach_route provenance) ─────────────────────────────────
def test_schema_roundtrip_approach_route():
    raw = {
        "symbol": "005930", "rank": 1, "context_score": 1.0,
        "intraday_potential_score": 1.0, "swing_context_score": 1.0,
        "candidate_types": ["SWING_BREAKOUT"], "engine_family_scores": {},
        "allowed_playbooks": ["SWING_BREAKOUT"], "key_levels": {},
        "activation_required": [], "risk_flags": [], "engine_votes": [],
        "approach_route": "HOLD_LEAN",
    }
    item = parse_candidate_item(raw)
    assert item.approach_route == "HOLD_LEAN"
    assert item.to_dict()["approach_route"] == "HOLD_LEAN"
    # round-trip
    assert parse_candidate_item(item.to_dict()).approach_route == "HOLD_LEAN"


def test_schema_absent_approach_route_omitted():
    raw = {
        "symbol": "005930", "rank": 1, "context_score": 1.0,
        "intraday_potential_score": 1.0, "swing_context_score": 1.0,
        "candidate_types": ["SWING_BREAKOUT"], "engine_family_scores": {},
        "allowed_playbooks": ["SWING_BREAKOUT"], "key_levels": {},
        "activation_required": [], "risk_flags": [], "engine_votes": [],
    }
    item = parse_candidate_item(raw)
    assert item.approach_route is None
    assert "approach_route" not in item.to_dict()  # 구파일 byte-동일


def test_schema_rejects_unknown_route():
    raw = {
        "symbol": "005930", "rank": 1, "context_score": 1.0,
        "intraday_potential_score": 1.0, "swing_context_score": 1.0,
        "candidate_types": ["SWING_BREAKOUT"], "engine_family_scores": {},
        "allowed_playbooks": ["SWING_BREAKOUT"], "key_levels": {},
        "activation_required": [], "risk_flags": [], "engine_votes": [],
        "approach_route": "BOGUS",
    }
    with pytest.raises(CandidateSchemaError):
        parse_candidate_item(raw)
