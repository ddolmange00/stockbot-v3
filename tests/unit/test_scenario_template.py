"""ScenarioTemplate ST1 매핑 + ST2/ST3 소비 분기 + ST4 stale breakout."""
from __future__ import annotations

import pytest

from stockbot.scenario.scenario_intake import _resolve_entry2, candidate_to_scenario
from stockbot.scenario.scenario_template import (
    GAP_STALE_BREAKOUT,
    GATE_FIXED,
    GATE_OPEN,
    LEG2_OFF,
    LEG2_RANGE_MID,
    STALE_BREAKOUT_PCT_DAY,
    STALE_BREAKOUT_PCT_SWING,
    T01_OPEN_UPSIDE,
    T05_SUPPORT,
    T08_SCALP,
    T09_CLOSE_BET,
    T_DEFAULT,
    TARGET_NEAREST,
    TARGET_TRAIL,
    is_stale_breakout,
    resolve_scenario_template,
    stale_breakout_excess,
)
from stockbot.scenario.trade_plan import build_trade_plan
from stockbot.shared.contracts.candidate_schema import (
    CANDIDATE_TYPES,
    PLAYBOOKS,
    CandidateItem,
    EngineFamilyScores,
    KeyLevels,
)
from stockbot.strategies.ranking.screeners import SCREENER_TAGS


def test_all_playbooks_mapped():
    for pb in PLAYBOOKS:
        t = resolve_scenario_template(primary_playbook=pb)
        assert t is not T_DEFAULT, f"{pb} fell to default"
        assert t.template_id.startswith("T")


def test_all_screeners_mapped():
    for tag in SCREENER_TAGS:
        t = resolve_scenario_template(scan_strategy=tag)
        assert t.template_id != "T00", f"{tag} defaulted"


def test_all_candidate_types_mapped():
    for ct in CANDIDATE_TYPES:
        t = resolve_scenario_template(scan_strategy=ct)
        assert t.template_id != "T00", f"{ct} defaulted"


def test_screener_overrides_playbook_family():
    # SCREENER primary 가 가족 선택, playbook 은 좌표 앵커용(해석 우선순위).
    t = resolve_scenario_template(
        scan_strategy="SCREENER_DAY_SCALP_VOLATILITY",
        primary_playbook="SWING_BREAKOUT",
    )
    assert t is T08_SCALP
    assert t.leg2_policy == LEG2_OFF


def test_breakout_playbook_is_open_upside_trail():
    t = resolve_scenario_template(primary_playbook="SWING_BREAKOUT")
    assert t is T01_OPEN_UPSIDE
    assert t.target_policy == TARGET_TRAIL
    assert t.entry_gate_policy == GATE_OPEN
    assert t.leg2_policy == LEG2_RANGE_MID


def test_pullback_is_nearest_fixed():
    t = resolve_scenario_template(primary_playbook="SWING_PULLBACK_BUY")
    assert t is T05_SUPPORT
    assert t.target_policy == TARGET_NEAREST
    assert t.entry_gate_policy == GATE_FIXED


def test_unknown_defaults_conservative():
    t = resolve_scenario_template(scan_strategy=None, primary_playbook=None)
    assert t is T_DEFAULT
    assert t.target_policy == TARGET_NEAREST


def test_build_trade_plan_breakout_trail_no_target():
    """ST2: 돌파 open upside → target=None(trail), stop 은 산출 가능."""
    kl = KeyLevels(
        resistance=100.0,
        support=90.0,
        support_zone_lo=90.0,
        prior_high=100.0,
    )
    plan = build_trade_plan(
        "SWING_BREAKOUT", kl, daily_atr=2.0, price=101.0,
    )
    assert plan.entry_anchor is not None
    assert plan.plan_stop is not None
    assert plan.target is None  # trail
    assert plan.rr is None
    assert plan.gap_reason == "trail_mode"


def test_build_trade_plan_pullback_keeps_nearest_target():
    """ST2: 눌림 = nearest resistance 목표 유지(가능하면)."""
    kl = KeyLevels(
        support=95.0,
        support_zone_lo=94.0,
        support_zone_hi=96.0,
        resistance=110.0,
        resistance_zone_lo=108.0,
        resistance_zone_hi=112.0,
    )
    plan = build_trade_plan(
        "SWING_PULLBACK_BUY", kl, daily_atr=2.0, price=100.0,
    )
    assert plan.entry_anchor is not None
    # 목표가 산출되면 nearest 경로; 레벨 맵 구조에 따라 None 가능(honest) — trail 강제 아님.
    if plan.target is not None:
        assert plan.target > plan.entry_anchor
        assert plan.gap_reason is None or plan.gap_reason != "trail_mode"


def test_resolve_entry2_respects_frac():
    # entry1=100 stop=90 span=10 → frac 0.5 → 95, frac 0.3 → 97. W2-S3: (entry2, source) 반환.
    assert _resolve_entry2(100.0, 90.0, None, range_frac=0.5) == (95.0, "range_frac")
    shallow = _resolve_entry2(100.0, 90.0, None, range_frac=0.3)
    assert shallow is not None and shallow[0] > 95.0 and shallow[1] == "range_frac"


def test_intake_leg2_off_for_day_scalp_screener():
    """ST3: DAY_SCALP template → entry2 None."""
    item = CandidateItem(
        symbol="005930",
        rank=1,
        context_score=80.0,
        intraday_potential_score=70.0,
        swing_context_score=60.0,
        candidate_types=("INTRADAY_MOMENTUM",),
        engine_family_scores=EngineFamilyScores(liquidity=90.0),
        allowed_playbooks=("INTRADAY_MOMENTUM_CHASE",),
        key_levels=KeyLevels(prior_high=100.0, resistance=100.0),
        activation_required=("rvol_confirm",),
        risk_flags=(),
        engine_votes=(),
        scenario_entry=100.0,
        scenario_stop=95.0,
        scenario_target=None,
        scan_strategy="SCREENER_DAY_SCALP_VOLATILITY",
        style="DAY",
    )
    rec = candidate_to_scenario(item)
    assert rec is not None
    assert rec.entry2 is None


def test_intake_leg2_on_for_pullback():
    item = CandidateItem(
        symbol="005930",
        rank=1,
        context_score=80.0,
        intraday_potential_score=70.0,
        swing_context_score=60.0,
        candidate_types=("SWING_PULLBACK",),
        engine_family_scores=EngineFamilyScores(liquidity=90.0),
        allowed_playbooks=("SWING_PULLBACK_BUY",),
        key_levels=KeyLevels(support=95.0, support_zone_lo=94.0),
        activation_required=("level_respect",),
        risk_flags=(),
        engine_votes=(),
        scenario_entry=100.0,
        scenario_stop=90.0,
        scan_strategy="SWING_PULLBACK_BUY",
        style="SWING",
    )
    rec = candidate_to_scenario(item)
    assert rec is not None
    assert rec.entry2 is not None
    assert 90.0 < rec.entry2 < 100.0


def test_close_bet_leg2_off():
    t = resolve_scenario_template(scan_strategy="SCREENER_CLOSE_BET_WHIPLASH")
    assert t is T09_CLOSE_BET
    assert t.leg2_policy == LEG2_OFF


# ── ST4 stale breakout ──────────────────────────────────────────────────────

def test_stale_excess_formula():
    assert stale_breakout_excess(100.0, 90.0) == pytest.approx(0.10)
    assert stale_breakout_excess(100.0, 100.0) is None  # 정타 = 대기 가능
    assert stale_breakout_excess(90.0, 100.0) is None   # 아직 레벨 아래
    assert stale_breakout_excess(None, 100.0) is None


def test_is_stale_breakout_thresholds():
    # 스윙 10%: (112-100)/112≈10.7% → True · (111-100)/111≈9.9% → False · 5% → False
    assert is_stale_breakout(112.0, 100.0, eod_flatten=False) is True
    assert is_stale_breakout(111.0, 100.0, eod_flatten=False) is False
    assert is_stale_breakout(105.0, 100.0, eod_flatten=False) is False
    # 단타 5%: (106-100)/106≈5.7% → True · (104-100)/104≈3.8% → False
    assert is_stale_breakout(106.0, 100.0, eod_flatten=True) is True
    assert is_stale_breakout(104.0, 100.0, eod_flatten=True) is False
    assert STALE_BREAKOUT_PCT_DAY == 0.05
    assert STALE_BREAKOUT_PCT_SWING == 0.10


def test_build_trade_plan_stale_breakout_discards():
    """오늘형: 저항 14.7만 · 현재가 20.3만 → 스윙 돌파 시나리오 폐기."""
    kl = KeyLevels(resistance=147_000.0, support=100_000.0, prior_high=200_000.0)
    plan = build_trade_plan(
        "SWING_BREAKOUT", kl, daily_atr=5_000.0, price=203_500.0,
    )
    assert plan.entry_anchor is None
    assert plan.plan_stop is None
    assert plan.target is None
    assert plan.gap_reason == GAP_STALE_BREAKOUT


def test_build_trade_plan_fresh_breakout_kept():
    """레벨 직상(3%) — 스윙 임계 미만 → 시나리오 유지(trail)."""
    kl = KeyLevels(resistance=100_000.0, support=90_000.0, prior_high=120_000.0)
    plan = build_trade_plan(
        "SWING_BREAKOUT", kl, daily_atr=2_000.0, price=103_000.0,
    )
    assert plan.entry_anchor == 100_000.0
    assert plan.gap_reason == "trail_mode"  # open upside trail, not stale


def test_build_trade_plan_pullback_not_stale_when_price_above():
    """눌림: 현재가 > 진입(지지) 이 정상이라 stale 폐기 안 함."""
    kl = KeyLevels(
        support=95_000.0, support_zone_lo=94_000.0, support_zone_hi=96_000.0,
        resistance=120_000.0,
    )
    plan = build_trade_plan(
        "SWING_PULLBACK_BUY", kl, daily_atr=2_000.0, price=110_000.0,
    )
    assert plan.entry_anchor is not None
    assert plan.gap_reason != GAP_STALE_BREAKOUT


def test_build_trade_plan_no_price_skips_stale_check():
    """price 미제공 → stale 판정 안 함(스캐너 외 경로 호환)."""
    kl = KeyLevels(resistance=100_000.0, support=90_000.0)
    plan = build_trade_plan("SWING_BREAKOUT", kl, daily_atr=2_000.0, price=None)
    assert plan.entry_anchor == 100_000.0


# ── ST5 SCREENER overrides · ST6 template id ────────────────────────────────

def test_mega_near_tighter_chase_cap():
    t = resolve_scenario_template(scan_strategy="SCREENER_MEGA_MULTIDAY_NEAR")
    assert t.template_id == "T01"
    assert t.chase_cap_pct == 1.5
    plain = resolve_scenario_template(scan_strategy="SCREENER_MEGA_MULTIDAY")
    assert plain.chase_cap_pct is None  # 글로벌 3% 사용


def test_limit_up_stale_and_chase_overrides():
    t = resolve_scenario_template(scan_strategy="SCREENER_LIMIT_UP_IMMINENT")
    assert t.chase_cap_pct == 1.0
    assert t.stale_pct_swing == 0.05
    assert t.limit_up_near_pct == 8.0
    # 스윙 6% excess: 기본 10%면 fresh, LIMIT_UP override 5%면 stale
    assert is_stale_breakout(106.0, 100.0, eod_flatten=False, template=None) is False
    assert is_stale_breakout(106.0, 100.0, eod_flatten=False, template=t) is True


def test_chase_cap_pct_for_helper():
    from stockbot.scenario.scenario_template import chase_cap_pct_for

    near = resolve_scenario_template(scan_strategy="SCREENER_MEGA_MULTIDAY_NEAR")
    assert chase_cap_pct_for(
        near, default_chase=3.0, default_reclaim=1.5, is_reclaim=False,
    ) == 1.5
    plain = resolve_scenario_template(primary_playbook="SWING_BREAKOUT")
    assert chase_cap_pct_for(
        plain, default_chase=3.0, default_reclaim=1.5, is_reclaim=False,
    ) == 3.0
    reclaim = resolve_scenario_template(primary_playbook="INTRADAY_VWAP_RECLAIM")
    assert chase_cap_pct_for(
        reclaim, default_chase=3.0, default_reclaim=1.5, is_reclaim=True,
    ) == 1.5


def test_watcher_mega_near_tighter_immediate_band():
    """ST5: MEGA_NEAR chase_cap 1.5% — 2% 확장은 QUEUE, 1% 는 IMMEDIATE."""
    from stockbot.entry.entry_decider import TriggerIntent
    from stockbot.entry.watch.watcher import Watcher
    from stockbot.shared.contracts.feed_models import PriceSnapshot

    def _cand(scan: str) -> CandidateItem:
        return CandidateItem(
            symbol="005930", rank=1, context_score=80.0,
            intraday_potential_score=70.0, swing_context_score=60.0,
            candidate_types=("SWING_BREAKOUT",),
            engine_family_scores=EngineFamilyScores(liquidity=90.0),
            allowed_playbooks=("SWING_BREAKOUT",),
            key_levels=KeyLevels(resistance=100.0, prior_high=100.0),
            activation_required=("rvol_confirm",), risk_flags=(), engine_votes=(),
            scenario_entry=100.0, scenario_stop=90.0, scenario_target=None,
            scan_strategy=scan, style="SWING",
            entry_strategy="BREAKOUT_WAIT",
        )

    w = Watcher()
    # 글로벌 3%: wait_trip≈103.515 → price 102 IMMEDIATE
    r_plain = w.evaluate(
        _cand("SCREENER_MEGA_MULTIDAY"),
        PriceSnapshot(symbol="005930", ts_iso="2026-07-15T01:00:00+00:00", price=102.0),
    )
    assert r_plain.intent is TriggerIntent.IMMEDIATE
    # NEAR 1.5%: entry_high=101.5 · wait_trip≈102.007 → price 102.5 QUEUE
    r_near = w.evaluate(
        _cand("SCREENER_MEGA_MULTIDAY_NEAR"),
        PriceSnapshot(symbol="005930", ts_iso="2026-07-15T01:00:00+00:00", price=102.5),
    )
    assert r_near.intent is TriggerIntent.QUEUE


def test_candidate_schema_template_id_roundtrip():
    item = CandidateItem(
        symbol="005930", rank=1, context_score=1.0,
        intraday_potential_score=1.0, swing_context_score=1.0,
        candidate_types=("SWING_BREAKOUT",),
        engine_family_scores=EngineFamilyScores(liquidity=1.0),
        allowed_playbooks=("SWING_BREAKOUT",),
        key_levels=KeyLevels(),
        activation_required=(), risk_flags=(), engine_votes=(),
        scenario_template_id="T01",
    )
    assert item.scenario_template_id == "T01"
    assert item.to_dict()["scenario_template_id"] == "T01"
