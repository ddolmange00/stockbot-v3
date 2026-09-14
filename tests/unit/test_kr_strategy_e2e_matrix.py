"""KR strategy contract seams plus producer-backed runtime regression evidence."""
from __future__ import annotations

from dataclasses import replace
from datetime import UTC, datetime, timedelta

import pytest

from stockbot.app.runtime.observe_loop import _dry_run_entry, _run_shadow_step
from stockbot.app.runtime.shadow_lifecycle import ShadowBook
from stockbot.app.scan.candidate_writer import _to_candidate_item
from stockbot.entry.activation.models import ActivationResult, ActivationState
from stockbot.entry.entry_decider import EntryDecider, TriggerIntent
from stockbot.entry.watch.watcher import Watcher
from stockbot.learning.measurement.shadow_trade_summary import load_shadow_closed_trades
from stockbot.markets.kr.kr_tick import round_to_kr_tick
from stockbot.markets.kr.signals.dart_disclosure import DisclosureAssessment
from stockbot.risk.models import RiskResult
from stockbot.scenario.invalidation import InvalidationParams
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
from stockbot.strategies.signals.enrich.intraday import intraday_vote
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
from stockbot.strategies.strategy_spec import resolve_strategy, select_primary_playbook
from stockbot.surface.dashboard.shadow_perf_reader import ShadowPerfReader
from tests.unit.test_crr_specialist import _downtrend_crr
from tests.unit.test_fundamentals_enrichment import _strong_by_label
from tests.unit.test_gapdown_specialist import _reclaim_bar, _uptrend
from tests.unit.test_gapup_continuation_specialist import _bars as _gapup_bars
from tests.unit.test_pullback_specialist import _pullback_bars
from tests.unit.test_signal_enrichment import _mb, _orb_breakout_bars
from tests.unit.test_vcp_specialist import _clean_vcp
from tests.unit.test_volume_surge_specialist import _bars as _volume_surge_bars
from tests.unit.test_wyckoff_spring import _bar as _wyckoff_bar
from tests.unit.test_wyckoff_spring import _range_bars

_NOW = datetime(2026, 7, 21, 1, 0, tzinfo=UTC)
_RUN = "counterfactual-20260721010000-e2e1"
# owner 2026-07-21 진입 도달성 수정(zone_entry_price) 후: "at" 존 즉시-진입 앵커는 raw kl.support
# 스칼라보다 근소하게 낮을 수 있다. invalidation._support_level 은 zone 무지 raw support 만 보므로
# (price < support*(1-buffer%)면 즉시 자기무효화), 시험 진입가를 그 경계보다 아래로 두지 않는다 —
# 단 필요한 최소치만 올린다(무조건 raw support 로 올리면 관계없는 후보까지 loose-entry proximity band
# 로 밀려들어가 조립 실패 등 무관한 부작용을 만든다, 2026-07-21 실측).
_SUPPORT_BREAK_BUFFER_PCT = InvalidationParams().support_break_buffer_pct


def _support_break_safe_price(scenario_entry: float, support: float) -> float:
    safe = max(scenario_entry, support * (1.0 - _SUPPORT_BREAK_BUFFER_PCT / 100.0))
    # round_to_kr_tick("up"): a downstream loose-entry leg1 rounds this price to the nearest KR
    # tick ("nearest") before comparing it against the live snapshot — a fractional-KRW safe value
    # at a low synthetic price scale (~100 KRW) can round *down* past the live price and never
    # fire on the first tick. Pre-rounding up keeps the nudge tick-stable for this fixture's scale.
    return float(round_to_kr_tick(safe, "up"))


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
    candidate_type = "INTRADAY_MOMENTUM" if playbook.startswith("INTRADAY_") else "SWING_SETUP"
    classified = ClassifiedCandidate(scout=scout, candidate_types=[candidate_type])
    trigger = row.grant_trigger_tags[0] if row.grant_trigger_tags else None
    return rank([ScoredCandidate(classified, [_grant_vote(playbook, trigger)])])[0]


_CANDIDATE_TYPE_BY_PLAYBOOK = {
    "INTRADAY_ORB": "INTRADAY_ORB",
    "INTRADAY_VWAP_RECLAIM": "INTRADAY_VWAP",
    "INTRADAY_PULLBACK_RETEST": "SWING_PULLBACK",
    "INTRADAY_MOMENTUM_CHASE": "INTRADAY_MOMENTUM",
    "SWING_BREAKOUT": "SWING_BREAKOUT",
    "SWING_PULLBACK_BUY": "SWING_PULLBACK",
    "VALUE_PULLBACK_BUY": "SWING_PULLBACK",
    "WYCKOFF_SPRING": "SWING_PULLBACK",
    "SWING_TREND_FOLLOW": "SWING_TREND",
    "EVENT_GAP_FILL": "GAP_FOLLOW",
    "EVENT_CONTINUATION": "EVENT_DRIVEN",
}


def _classified_with_history(
    history, *, symbol: str = "005930", candidate_type: str = "INTRADAY_MOMENTUM",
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
    if playbook in {
        "INTRADAY_ORB", "INTRADAY_VWAP_RECLAIM", "INTRADAY_PULLBACK_RETEST",
        "INTRADAY_MOMENTUM_CHASE",
    }:
        if playbook == "INTRADAY_ORB":
            bars = _orb_breakout_bars()
        elif playbook == "INTRADAY_VWAP_RECLAIM":
            bars = [_mb(9, i, 100.0, high=100.0, low=100.0) for i in range(5)]
            bars += [_mb(9, 10, 95.0, high=100.0, low=90.0), _mb(9, 30, 108.0, high=108.0, low=100.0)]
        elif playbook == "INTRADAY_PULLBACK_RETEST":
            bars = [_mb(9, i, 100.0, high=100.0, low=100.0) for i in range(10)]
            bars += [_mb(9, 20, 110.0, high=110.0, low=100.0), _mb(9, 40, 101.5, high=102.0, low=100.5)]
        else:
            bars = [_mb(9, i, 100.0, high=100.0, low=100.0) for i in range(10)]
            bars.append(_mb(9, 30, 110.0, high=110.0, low=100.0))
        vote = intraday_vote(bars)
        assert vote is not None
        return [vote]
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


def _actual_ranked(row, idx: int):
    playbook = row.playbooks[0]
    votes = _actual_producer_votes(playbook)
    classified = _classified_with_history(
        None,
        symbol=f"{idx + 1:06d}",
        candidate_type=_CANDIDATE_TYPE_BY_PLAYBOOK[playbook],
    )
    if resolve_strategy(playbook).archetype == "PULLBACK":
        # Keep scanner daily facts on the same price/volatility scale as the producer scenario.
        # They are ordinary scan inputs (not grant tags) and supply two real structures for the
        # default loose-entry ladder.  A preliminary writer pass resolves the canonical anchor.
        preliminary = rank([ScoredCandidate(classified, votes)])[0]
        preliminary_candidate, _ = _to_candidate_item(preliminary)
        assert preliminary_candidate is not None
        anchor = preliminary_candidate.scenario_entry or preliminary_candidate.key_levels.support
        assert anchor is not None
        atr = max(6.0, anchor * 0.02)
        classified.scout.bar.atr_14 = atr
        classified.scout.bar.vwap = anchor - atr / 6.0
        classified.scout.bar.prior_low = anchor - atr / 3.0
    return rank([ScoredCandidate(classified, votes)])[0]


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
        strategy_id="S01_orb",
    )
    assert decision.strategy_id == "S01_orb"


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
        max_stop_pct_day=0.49,
        max_stop_pct_swing=0.49,
        min_rr_day=0.1,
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


def test_s02_real_producer_crosses_observe_runtime_without_queue_rewrite(tmp_path):
    """A real reclaim producer reaches observe IMMEDIATE; QUEUE is never rewritten by the test."""
    from tests.unit.test_observe_loop import (
        _no_holdings_balance,
        _router,
        _runtime,
        build_observe_runtime,
    )

    row = next(r for r in STRATEGY_CATALOG if r.strategy_id == "S02_vwap_reclaim")
    classified = _classified_with_history(None, symbol="000002")
    [ranked] = rank([ScoredCandidate(classified, _actual_producer_votes(row.playbooks[0]))])
    candidate, _ = _to_candidate_item(ranked)
    assert candidate is not None
    trigger = candidate.key_levels.vwap
    assert trigger is not None

    rt, http = _runtime(tmp_path, _router(balance=_no_holdings_balance()))
    with http:
        obs = build_observe_runtime(rt)

    class _Indicators:
        @staticmethod
        def get_rvol(_symbol, *, today_volume=None):
            return 10.0

        @staticmethod
        def get_rsi(_symbol):
            return None

        @staticmethod
        def get_atr(_symbol):
            return candidate.atr_at_scan

    obs = replace(obs, indicators=_Indicators())
    snap = PriceSnapshot(
        candidate.symbol, _NOW.isoformat(), trigger * 1.001,
        bid=trigger * 0.999, ask=trigger * 1.001, vwap=trigger, volume=100_000_000,
    )
    ev = _dry_run_entry(obs, candidate, snap, True, now=_NOW)
    assert ev.would_trigger is True
    assert ev.trigger_intent == TriggerIntent.IMMEDIATE.value

    log_dir = tmp_path / "counterfactual"
    book = ShadowBook(
        log_dir, run_id=_RUN, sizing_params=SizingParams(),
        max_stop_pct_day=0.49, max_stop_pct_swing=0.49,
        min_rr_day=0.1, min_rr_swing=0.1,
    )
    _run_shadow_step(
        book, [candidate], {candidate.symbol: ev}, {candidate.symbol: snap}, _NOW,
        indicators=obs.indicators,
    )
    assert book.has_setup(candidate.symbol, row.strategy_id)
    position = next(iter(book.positions.values())).position
    assert book._manager._params_for(position) == resolve_strategy(row.playbooks[0]).manage


def test_shadow_loose_plan_failure_falls_back_to_original_pullback_limit(tmp_path):
    """Loose promotion must not erase the original fillable watcher route."""
    from tests.unit.test_observe_loop import (
        _no_holdings_balance,
        _router,
        _runtime,
        build_observe_runtime,
    )

    row = next(r for r in STRATEGY_CATALOG if r.strategy_id == "S03d_pullback_day")
    classified = _classified_with_history(
        None, symbol="000003", candidate_type="SWING_PULLBACK",
    )
    [ranked] = rank([ScoredCandidate(classified, _actual_producer_votes(row.playbooks[0]))])
    candidate, _ = _to_candidate_item(ranked)
    assert candidate is not None and candidate.scenario_entry is not None
    # owner 2026-07-21 진입 도달성 수정 후: 이 후보의 "at" 존(support/prior_high/vwap 이 전부 진입가
    # 근방에 몰림)은 아래에 별도 구조 레벨이 없어 has_ladder_structure 가 True 가 될 수 없다 — 그러면
    # loose 시도 자체가 안 열려(원 pullback_limit 유지) 이 테스트가 검증하려는 "loose 시도 후 사다리
    # 조립 실패 폴백"이 아니라 다른(정상적인) 경로를 타게 된다. 진짜 아래 구조 레벨 하나를 부여해
    # loose 시도는 열리게 하되(아래 사다리 조립 자체는 여전히 실패하도록 남겨둔다) 이 테스트의 원래
    # 의도(조립 실패 시 원래 route 보존)를 계속 검증한다. 앵커(zone hi=100.667)와 병합되지 않을 만큼
    # 멀어(atr=2.0, merge tol=1.0) "at" 존 선택 자체는 무변경.
    candidate = replace(
        candidate, key_levels=replace(candidate.key_levels, weekly_support=90.0),
    )

    rt, http = _runtime(tmp_path, _router(balance=_no_holdings_balance()))
    with http:
        obs = build_observe_runtime(rt)

    class _Indicators:
        @staticmethod
        def get_rvol(_symbol, *, today_volume=None):
            return 10.0

        @staticmethod
        def get_rsi(_symbol):
            return None

        @staticmethod
        def get_atr(_symbol):
            return 2.0

    obs = replace(obs, indicators=_Indicators())
    price = _support_break_safe_price(
        candidate.scenario_entry, candidate.key_levels.support or candidate.scenario_entry,
    )
    snap = PriceSnapshot(
        candidate.symbol, _NOW.isoformat(), price,
        bid=price * 0.999, ask=price * 1.001, vwap=price * 0.999,
        volume=100_000_000,
    )
    ev = _dry_run_entry(obs, candidate, snap, True, now=_NOW)
    assert ev.trigger_intent == TriggerIntent.IMMEDIATE.value
    assert ev.entry_meta["loose_entry"]["loose"] is True

    book = ShadowBook(
        tmp_path / "counterfactual", run_id=_RUN, sizing_params=SizingParams(),
        max_stop_pct_day=0.49, max_stop_pct_swing=0.49,
        min_rr_day=0.1, min_rr_swing=0.1,
    )
    _run_shadow_step(
        book, [candidate], {candidate.symbol: ev}, {candidate.symbol: snap}, _NOW,
        indicators=obs.indicators,
    )
    assert book.has_setup(candidate.symbol, row.strategy_id)
    assert book.position_keys() == []
    [pending_key] = book.pending_keys()
    # 원 watcher route 의 진입가 = candidate.scenario_entry(watcher 앵커, capture_price 기준) — 위 `price`
    # (스냅샷 라이브가)는 자기무효화 회피용으로 지지 참조까지 올려뒀으므로 둘이 다를 수 있다(owner
    # 2026-07-21 진입 도달성 수정).
    assert book.pending_limits[pending_key].limit_price == candidate.scenario_entry

    for non_firing in (TriggerIntent.WATCH, TriggerIntent.QUEUE):
        guarded = replace(
            ev,
            entry_meta={
                "loose_entry": {
                    **ev.entry_meta["loose_entry"],
                    "original_trigger_intent": non_firing.value,
                    "original_limit_price": price,
                }
            },
        )
        guarded_book = ShadowBook(
            tmp_path / non_firing.value, run_id=f"{_RUN}-{non_firing.value}",
            sizing_params=SizingParams(), max_stop_pct_day=0.49, max_stop_pct_swing=0.49,
            min_rr_day=0.1, min_rr_swing=0.1,
        )
        _run_shadow_step(
            guarded_book, [candidate], {candidate.symbol: guarded},
            {candidate.symbol: snap}, _NOW, indicators=obs.indicators,
        )
        assert not guarded_book.has_setup(candidate.symbol, row.strategy_id)


@pytest.mark.parametrize("row", STRATEGY_CATALOG, ids=lambda r: r.strategy_id)
def test_each_kr_strategy_crosses_grant_writer_watcher_decision_shadow_and_measurement(
    tmp_path, row,
):
    """The same real producer output crosses writer, watcher, shadow, and measurement seams."""
    idx = list(STRATEGY_CATALOG).index(row)
    ranked = _actual_ranked(row, idx)
    playbook = row.playbooks[0]
    assert playbook in ranked.allowed_playbooks

    candidate, _split_reason = _to_candidate_item(ranked)
    assert candidate is not None
    assert select_primary_playbook(candidate.allowed_playbooks, style=candidate.style) == playbook
    spec = resolve_strategy(playbook)
    assert spec is not None and spec.strategy_id == row.strategy_id

    if spec.archetype == "PULLBACK" and candidate.key_levels.support is not None:
        # owner 2026-07-21 진입 도달성 수정 후: 이 합성 픽스처(100원대·ATR 6%)의 PULLBACK "at" 존은
        # 그 자체가 이미 최상단 구조라 앵커 아래에 결질 구조가 하나도 안 남을 수 있다(has_ladder_
        # structure=False → loose 시도가 안 열리거나 부분 조립 실패) — 실제 KR 종목(1,000원+·tick
        # 무시 가능)에서는 드문 밀집이다. "at" 존과 병합/경쟁하지 않을 만큼 먼 진짜 지지 레벨 하나를
        # 부여해 하류 사다리 조립 경로가 실환경처럼 작동하게 한다(entry/신호 자체는 무변경).
        candidate = replace(
            candidate,
            key_levels=replace(
                candidate.key_levels, weekly_support=candidate.key_levels.support * 0.5,
            ),
        )

    # The real watcher must resolve this strategy's trigger contract, not merely its registry row.
    if spec.archetype == "RECLAIM" and candidate.key_levels.vwap is not None:
        trigger_price = candidate.key_levels.vwap * 1.001
        live_vwap = candidate.key_levels.vwap
    elif spec.archetype == "PULLBACK" and candidate.key_levels.support is not None:
        # owner 2026-07-21 진입 도달성 수정(zone_entry_price) 후: "at" 존 즉시-진입 앵커(scenario_entry)
        # 는 zone 상단 대신 현재가를 쓸 수 있어 raw kl.support 스칼라보다 근소하게 낮을 수 있다 —
        # _support_break_safe_price 로 invalidation 자기무효화만 회피(최소 개입, 상단 주석 참조).
        trigger_price = _support_break_safe_price(
            candidate.scenario_entry or candidate.key_levels.support, candidate.key_levels.support,
        )
        live_vwap = trigger_price * 0.999
    else:
        breakout_level = (
            candidate.key_levels.orb_high
            or candidate.key_levels.resistance
            or candidate.key_levels.prior_high
            or candidate.scenario_entry
            or 100.0
        )
        trigger_price = breakout_level * 1.001
        live_vwap = trigger_price * 0.999
    snap = PriceSnapshot(
        candidate.symbol, _NOW.isoformat(), trigger_price,
        bid=trigger_price * 0.999, ask=trigger_price * 1.001,
        vwap=live_vwap,
        day_high=max(trigger_price, candidate.key_levels.orb_high or trigger_price),
        day_low=min(trigger_price, candidate.key_levels.orb_low or trigger_price),
        volume=100_000_000,
    )
    watch = Watcher().evaluate(candidate, snap)
    assert watch.intent in (
        TriggerIntent.IMMEDIATE, TriggerIntent.PULLBACK_LIMIT, TriggerIntent.QUEUE,
    )

    from tests.unit.test_observe_loop import (
        _no_holdings_balance,
        _router,
        _runtime,
        build_observe_runtime,
    )

    rt, http = _runtime(tmp_path, _router(balance=_no_holdings_balance()))
    with http:
        obs = build_observe_runtime(rt)

    class _Indicators:
        @staticmethod
        def get_rvol(_symbol, *, today_volume=None):
            return 10.0

        @staticmethod
        def get_rsi(_symbol):
            return None

        @staticmethod
        def get_atr(_symbol):
            return candidate.atr_at_scan

    obs = replace(obs, indicators=_Indicators())
    ev = _dry_run_entry(obs, candidate, snap, True, now=_NOW)
    assert ev.activated is True and ev.would_trigger is True

    # EntryDecider is a decision-carrier seam.  Its activation/trigger inputs come from the
    # real observe evaluation above; risk/sizing stay explicit because observe is read-only.
    observed_trigger = TriggerIntent(ev.trigger_intent)
    observed_entry_price = (
        ev.limit_price
        if observed_trigger in (TriggerIntent.PULLBACK_LIMIT, TriggerIntent.QUEUE)
        else snap.price
    )
    assert observed_entry_price is not None
    decision = EntryDecider().decide(
        run_id=_RUN, trading_date="2026-07-21", symbol=candidate.symbol,
        activation=ActivationResult(
            ActivationState(ev.activation_state), {}, ev.unmet, None, ev.soft_unmet,
        ),
        trigger=observed_trigger,
        risk=RiskResult.passed((), rr_checked=False), sizing=_sizing(),
        entry_price=float(observed_entry_price), limit_price=ev.limit_price,
        strategy_id=spec.strategy_id,
    )
    assert decision.strategy_id == row.strategy_id

    log_dir = tmp_path / "counterfactual"
    book = ShadowBook(
        log_dir, run_id=_RUN, max_stop_pct_day=0.49, max_stop_pct_swing=0.49,
        min_rr_day=0.1, min_rr_swing=0.1, sizing_params=SizingParams(),
    )
    _run_shadow_step(
        book, [candidate], {candidate.symbol: ev}, {candidate.symbol: snap}, _NOW,
        indicators=obs.indicators,
    )
    if observed_trigger is TriggerIntent.PULLBACK_LIMIT:
        fill = PriceSnapshot(
            candidate.symbol, (_NOW + timedelta(seconds=1)).isoformat(),
            float(ev.limit_price), volume=100_000_000,
        )
        _run_shadow_step(
            book, [candidate], {candidate.symbol: ev}, {candidate.symbol: fill},
            _NOW + timedelta(seconds=1), indicators=obs.indicators,
        )
    assert book.has_setup(candidate.symbol, row.strategy_id)
    position = next(iter(book.positions.values())).position
    selected_manage = book._manager._params_for(position)
    assert selected_manage == (spec.manage if spec.manage is not None else book._manager._p)
    if spec.manage is not None:
        qty_before_tp1 = position.qty_open
        tp1_price = position.entry_price + spec.manage.tp1_r * position.per_share_risk
        book.consider_manage(
            candidate.symbol,
            PriceSnapshot(
                candidate.symbol, (_NOW + timedelta(minutes=1)).isoformat(), tp1_price,
            ),
            now=_NOW + timedelta(minutes=1),
        )
        position = next(iter(book.positions.values())).position
        assert position.qty_open == qty_before_tp1 - int(
            qty_before_tp1 * spec.manage.tp1_fraction
        )
        assert position.qty_open < qty_before_tp1
    book.consider_manage(
        candidate.symbol,
        PriceSnapshot(
            candidate.symbol,
            (_NOW + timedelta(minutes=2)).isoformat(),
            position.current_stop - position.per_share_risk,
        ),
        now=_NOW + timedelta(minutes=2),
    )

    state = ShadowPerfReader(tmp_path, mode="counterfactual").state()
    [promotion_input] = load_shadow_closed_trades(log_dir)
    assert promotion_input.entry.strategy_id == row.strategy_id
    assert state["kpis"]["n_closed"] == 1
    assert [bucket["strategy_id"] for bucket in state["by_strategy"]] == [row.strategy_id]
    assert state["promotion_report"]["n_closed"] == 1
