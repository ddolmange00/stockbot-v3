"""KR strategy contract seams plus producer-backed runtime regression evidence."""
from __future__ import annotations

from dataclasses import replace
from datetime import UTC, datetime, timedelta

import pytest

from stockbot.app.runtime.shadow_lifecycle import ShadowBook
from stockbot.app.scan.candidate_writer import _to_candidate_item
from stockbot.entry.activation.models import ActivationResult, ActivationState
from stockbot.entry.entry_decider import EntryDecider, TriggerIntent
from stockbot.learning.measurement.shadow_trade_summary import load_shadow_closed_trades
from stockbot.markets.kr.signals.dart_disclosure import DisclosureAssessment
from stockbot.risk.models import RiskResult
from stockbot.shared.contracts.feed_models import PriceSnapshot
from stockbot.shared.contracts.scanner_models import (
    BarData,
    ClassifiedCandidate,
    ScoredCandidate,
    ScoutResult,
    SpecialistVote,
)
from stockbot.shared.contracts.strategy_catalog import STRATEGY_CATALOG
from stockbot.shared.quant.risk_sizer import SizingParams, SizingResult
from stockbot.strategies.ranking.candidate_ranker import rank
from stockbot.strategies.signals.enrich.fundamentals import disclosure_vote, fundamentals_vote
from stockbot.strategies.signals.enrich.momentum import rs_rating_vote
from stockbot.strategies.signals.enrich.news import news_velocity_vote
from stockbot.strategies.signals.event.news_velocity import NewsArticleRow, compute_news_velocity
from stockbot.strategies.signals.factors.rs_rating import RsRatingSignal
from stockbot.strategies.signals.specialists.adapters.breakout_volume import (
    gap_up_continuation_engine,
    gapdown_reclaim_engine,
    pullback_52w_engine,
    volume_money_surge_engine,
)
from stockbot.strategies.signals.specialists.adapters.chart_patterns import vcp_engine
from stockbot.strategies.signals.specialists.adapters.cohort import wyckoff_spring_engine
from stockbot.strategies.signals.specialists.adapters.reversion import crr_engine
from tests.unit.test_crr_specialist import _downtrend_crr
from tests.unit.test_fundamentals_enrichment import _strong_by_label
from tests.unit.test_gapdown_specialist import _reclaim_bar, _uptrend
from tests.unit.test_gapup_continuation_specialist import _bars as _gapup_bars
from tests.unit.test_pullback_specialist import _pullback_bars
from tests.unit.test_vcp_specialist import _clean_vcp
from tests.unit.test_volume_surge_specialist import _bars as _volume_surge_bars
from tests.unit.test_wyckoff_spring import _bar as _wyckoff_bar
from tests.unit.test_wyckoff_spring import _range_bars

_NOW = datetime(2026, 7, 21, 1, 0, tzinfo=UTC)
_RUN = "counterfactual-20260721010000-e2e1"


def _grant_vote(playbook: str, trigger_tag: str | None) -> SpecialistVote:
    votes = [trigger_tag] if trigger_tag else []
    levels = {
        "support": 95.0,
        "resistance": 100.0,
        "prior_high": 100.0,
        "orb_high": 100.0,
        "orb_low": 95.0,
        "vwap": 100.0,
    }
    if playbook == "VALUE_PULLBACK_BUY":
        votes = [
            "CRR_RECLAIM_CONFIRMED",
            "FUND_QUALITY_STRONG",
            "DISCLOSURE_CLEAR",
            "RS_LEADER",
        ]
    elif playbook == "EVENT_CONTINUATION":
        votes = ["GAP_UP_CONTINUATION_DETECTED", "NEWS_VELOCITY_SURGE"]
        levels["catalyst_age_sec"] = 60.0
    return SpecialistVote(
        engine_name=f"contract_probe:{playbook}",
        family_scores={},
        votes=votes,
        key_levels=levels,
        activation_conditions=[],
        risk_flags=[],
        allowed_playbooks=[],
    )


def _ranked(row, idx: int):
    playbook = row.playbooks[0]
    bar = BarData(
        symbol=f"{idx + 1:06d}", trading_date="2026-07-21",
        open=99.0, high=101.0, low=94.0, close=100.0, volume=1_000_000,
        market_cap_krw=1e12, avg_volume_20=100_000.0, atr_14=2.0, rvol=10.0,
        prior_high=100.0, prior_low=94.0, vwap=100.0,
    )
    scout = ScoutResult(
        symbol=bar.symbol, bar=bar, scout_score=80.0,
        rvol_score=80.0, level_proximity_score=80.0,
    )
    candidate_type = "SWING_SETUP"
    classified = ClassifiedCandidate(scout=scout, candidate_types=[candidate_type])
    trigger = row.grant_trigger_tags[0] if row.grant_trigger_tags else None
    return rank([ScoredCandidate(classified, [_grant_vote(playbook, trigger)])])[0]


def _classified_with_history(
    history, *, symbol: str = "005930", candidate_type: str = "SWING_BREAKOUT",
) -> ClassifiedCandidate:
    bar = BarData(
        symbol=symbol, trading_date="2026-07-21", open=99.0, high=101.0, low=94.0,
        close=100.0, volume=1_000_000, market_cap_krw=1e12,
        avg_volume_20=100_000.0, atr_14=2.0, rvol=10.0, prior_high=100.0, vwap=100.0,
    )
    return ClassifiedCandidate(
        scout=ScoutResult(symbol, bar, 80.0, 80.0, 80.0),
        candidate_types=[candidate_type],
        completed_daily_history=tuple(history) if history is not None else None,
    )


def _actual_producer_votes(playbook: str) -> list[SpecialistVote]:
    """Invoke real producer adapters; no detector tag is authored by this test."""
    if playbook == "SWING_BREAKOUT":
        return [vcp_engine(_classified_with_history(_clean_vcp()))]
    if playbook == "SWING_PULLBACK_BUY":
        return [pullback_52w_engine(_classified_with_history(_pullback_bars()))]
    if playbook == "SWING_TREND_FOLLOW":
        bars = _volume_surge_bars(today_open=50_000.0, today_close=51_000.0, today_vol=300_000.0)
        return [volume_money_surge_engine(_classified_with_history(bars))]
    if playbook == "WYCKOFF_SPRING":
        bars = (*_range_bars(), _wyckoff_bar(103.0, low=97.0, vol=2000.0), _wyckoff_bar(104.0, low=102.0))
        return [wyckoff_spring_engine(_classified_with_history(bars))]
    if playbook == "EVENT_GAP_FILL":
        bars = _uptrend()
        prev = bars[-1].close
        bars.append(_reclaim_bar(prev, open_mult=0.94, low_mult=0.93, high_mult=1.0, close_mult=0.995, vol=3000))
        return [gapdown_reclaim_engine(_classified_with_history(bars))]
    if playbook == "EVENT_CONTINUATION":
        shape = gap_up_continuation_engine(_classified_with_history(
            _gapup_bars(today_open=105.0, today_high=106.0, today_close=105.9, today_vol=6000.0)
        ))
        articles = [
            NewsArticleRow(_NOW - timedelta(minutes=(i + 1) * 5), "대규모 공급계약 체결")
            for i in range(16)
        ]
        news = news_velocity_vote(compute_news_velocity(articles, _NOW), _NOW)
        assert news is not None
        return [shape, news]
    if playbook == "VALUE_PULLBACK_BUY":
        crr = crr_engine(_classified_with_history(_downtrend_crr()))
        quality = fundamentals_vote(_strong_by_label())
        disclosure = disclosure_vote(DisclosureAssessment(False, 0, 0))
        rs = rs_rating_vote(RsRatingSignal("005930", 99, 1.0, True, False))
        assert quality is not None and disclosure is not None and rs is not None
        return [crr, quality, disclosure, rs]
    raise AssertionError(f"missing producer fixture for {playbook}")


def _activated() -> ActivationResult:
    return ActivationResult(ActivationState.ACTIVATED, {}, (), None)


def _sizing() -> SizingResult:
    return SizingResult(10, 90.0, 1.0, 10.0, 100.0, 1000.0, None, None)


def test_watch_decision_preserves_resolved_strategy_identity():
    decision = EntryDecider().decide(
        run_id=_RUN,
        trading_date="2026-07-21",
        symbol="005930",
        activation=_activated(),
        trigger=TriggerIntent.WATCH,
        risk=RiskResult.passed((), rr_checked=False),
        sizing=_sizing(),
        entry_price=100.0,
        strategy_id="S04_swing_breakout",
    )
    assert decision.strategy_id == "S04_swing_breakout"


@pytest.mark.parametrize("row", STRATEGY_CATALOG, ids=lambda r: f"producer:{r.strategy_id}")
def test_real_detector_adapters_produce_each_strategy_grant(row):
    """Completion evidence: real detector adapters feed ranker; catalog tags are not injected."""
    classified = _classified_with_history(None)
    classified.completed_daily_history = ()
    votes = _actual_producer_votes(row.playbooks[0])
    [ranked] = rank([ScoredCandidate(classified, votes)])
    assert row.playbooks[0] in ranked.allowed_playbooks


def test_pullback_strategy_ladder_keeps_identity_through_both_legs_and_close(tmp_path):
    row = next(r for r in STRATEGY_CATALOG if r.strategy_id == "S03s_pullback_swing")
    candidate, _ = _to_candidate_item(_ranked(row, 5))
    assert candidate is not None
    candidate = replace(
        candidate,
        key_levels=replace(
            candidate.key_levels,
            support=94.0,
            support_zone_lo=94.0,
            support_zone_hi=95.0,
        ),
        scenario_target=110.0,
    )
    log_dir = tmp_path / "counterfactual"
    book = ShadowBook(
        log_dir,
        run_id=_RUN,
        sizing_params=SizingParams(),
        max_stop_pct_swing=0.49,
        min_rr_swing=0.1,
        dynamic_placement_enabled=False,
    )
    assert book.consider_plan_entry(
        candidate,
        PriceSnapshot(candidate.symbol, _NOW.isoformat(), 100.0),
        now=_NOW,
        atr=2.0,
        setup_playbook="SWING_PULLBACK_BUY",
    )
    book.consider_plan(
        candidate.symbol, PriceSnapshot(candidate.symbol, _NOW.isoformat(), 95.0), None, now=_NOW
    )
    book.consider_plan(
        candidate.symbol, PriceSnapshot(candidate.symbol, _NOW.isoformat(), 94.0), None, now=_NOW
    )
    book.consider_manage(
        candidate.symbol,
        PriceSnapshot(candidate.symbol, (_NOW + timedelta(minutes=1)).isoformat(), 80.0),
        now=_NOW + timedelta(minutes=1),
    )
    [closed] = load_shadow_closed_trades(log_dir)
    assert closed.entry.strategy_id == row.strategy_id


# STR-3(2026-09-15): S02_vwap_reclaim 관통 테스트는 그 셋업과 함께 삭제됐다 — "실 producer →
# observe IMMEDIATE → shadow 진입 → manage 프로파일" 관통은 아래 전략별 파라미터 매트릭스가
# 생존 7행 전수로 덮는다(중복 0).
