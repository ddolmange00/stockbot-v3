"""Branch-table tests for trade.entry.watch.Watcher.

The watcher maps (candidate primary playbook + key_levels + PriceSnapshot) to a
TriggerIntent. Tests assert each archetype's zones, the two Quant-review MAJOR
fixes (MOMENTUM_CHASE no resistance fallback; RECLAIM tighter cap), and the
safe-failure (WATCH) paths for missing/non-finite references.
"""
from __future__ import annotations

import math
from datetime import UTC, datetime
from datetime import time as dtime

import pytest

from stockbot.entry.entry_decider import TriggerIntent
from stockbot.entry.watch.models import Archetype
from stockbot.entry.watch.watcher import Watcher, WatcherParams
from stockbot.markets.kr.calendar.market_session import KST
from stockbot.shared.contracts.candidate_schema import (
    CandidateItem,
    EngineFamilyScores,
    KeyLevels,
)
from stockbot.shared.contracts.feed_models import PriceSnapshot

_TS = "2026-05-29T01:00:00+00:00"


def _cand(playbook: str, **levels: float) -> CandidateItem:
    return CandidateItem(
        symbol="005930", rank=1, context_score=80.0, intraday_potential_score=70.0,
        swing_context_score=60.0, candidate_types=("INTRADAY_MOMENTUM",),
        engine_family_scores=EngineFamilyScores(liquidity=90.0),
        allowed_playbooks=(playbook,), key_levels=KeyLevels(**levels),
        activation_required=("rvol_confirm",), risk_flags=(), engine_votes=(),
    )


def _snap(price: float, **kw: float) -> PriceSnapshot:
    return PriceSnapshot(symbol="005930", ts_iso=_TS, price=price, **kw)


def _chase_cand(scenario_stop: float, scenario_target: float, **levels: float) -> CandidateItem:
    """chase R:R 게이트(scenario_stop 소비)용 후보 — MOMENTUM_CHASE(prior_high 트리거)."""
    return CandidateItem(
        symbol="005930", rank=1, context_score=80.0, intraday_potential_score=70.0,
        swing_context_score=60.0, candidate_types=("INTRADAY_MOMENTUM",),
        engine_family_scores=EngineFamilyScores(liquidity=90.0),
        allowed_playbooks=("INTRADAY_MOMENTUM_CHASE",), key_levels=KeyLevels(**levels),
        activation_required=("rvol_confirm",), risk_flags=(), engine_votes=(),
        scenario_stop=scenario_stop, scenario_target=scenario_target,
    )


def test_chase_demote_relaxes_with_tighter_scenario_stop():
    """EntryGateProfile open_upside(돌파): 고정-TP chase R:R 강등 OFF.

    MOMENTUM_CHASE 는 BREAKOUT 이라 wide/tight scenario_stop 모두 IMMEDIATE(밴드 안).
    돌파 품질 게이트(% cap·dnc·VI·상한가)는 유지 — 이 테스트는 RR 축 면제만 고정.
    (구 F2② RR 소비 테스트는 돌파 RR 정책 폐기 후 이 계약으로 대체.)"""
    wide = _chase_cand(scenario_stop=97.0, scenario_target=104.0, prior_high=100.0)
    tight = _chase_cand(scenario_stop=98.5, scenario_target=104.0, prior_high=100.0)
    assert _w().evaluate(wide, _snap(100.0)).intent is TriggerIntent.IMMEDIATE
    assert _w().evaluate(tight, _snap(100.0)).intent is TriggerIntent.IMMEDIATE


def _w() -> Watcher:
    return Watcher()


# --- BREAKOUT archetype (chase_cap 3%, buffer 0.5%) ---------------------------

class TestBreakout:
    def test_below_trigger_watches(self):
        r = _w().evaluate(_cand("INTRADAY_ORB", orb_high=100.0), _snap(99.0))
        assert r.intent is TriggerIntent.WATCH
        assert r.archetype is Archetype.BREAKOUT
        assert r.trigger_ref == 100.0
        assert r.ref_source == "orb_high"
        assert r.limit_price is None

    def test_at_trigger_is_immediate(self):
        r = _w().evaluate(_cand("INTRADAY_ORB", orb_high=100.0), _snap(100.0))
        assert r.intent is TriggerIntent.IMMEDIATE
        assert r.limit_price is None

    def test_top_of_chase_band_is_immediate(self):
        # entry_high = 103.0; still IMMEDIATE up to wait_trip
        r = _w().evaluate(_cand("INTRADAY_ORB", orb_high=100.0), _snap(103.0))
        assert r.intent is TriggerIntent.IMMEDIATE

    def test_within_buffer_stays_immediate(self):
        # wait_trip = 103.0 * 1.005 = 103.515
        r = _w().evaluate(_cand("INTRADAY_ORB", orb_high=100.0), _snap(103.5))
        assert r.intent is TriggerIntent.IMMEDIATE

    def test_above_buffer_queues_to_trigger(self):
        r = _w().evaluate(_cand("INTRADAY_ORB", orb_high=100.0), _snap(103.6))
        assert r.intent is TriggerIntent.QUEUE
        assert r.limit_price == 100.0

    def test_swing_breakout_uses_resistance(self):
        r = _w().evaluate(
            _cand("SWING_BREAKOUT", resistance=200.0, prior_high=180.0), _snap(201.0)
        )
        assert r.intent is TriggerIntent.IMMEDIATE
        assert r.trigger_ref == 200.0
        assert r.ref_source == "resistance"

    def test_swing_breakout_falls_back_to_prior_high(self):
        r = _w().evaluate(_cand("SWING_BREAKOUT", prior_high=180.0), _snap(181.0))
        assert r.intent is TriggerIntent.IMMEDIATE
        assert r.ref_source == "prior_high"


# --- MOMENTUM_CHASE: MAJOR fix — no resistance fallback -----------------------

class TestMomentumChase:
    def test_uses_prior_high(self):
        r = _w().evaluate(
            _cand("INTRADAY_MOMENTUM_CHASE", prior_high=50.0), _snap(50.5)
        )
        assert r.intent is TriggerIntent.IMMEDIATE
        assert r.ref_source == "prior_high"

    def test_no_resistance_fallback_watches(self):
        # resistance present, prior_high absent -> must NOT enter at the wall
        r = _w().evaluate(
            _cand("INTRADAY_MOMENTUM_CHASE", resistance=50.0), _snap(60.0)
        )
        assert r.intent is TriggerIntent.WATCH
        assert r.ref_source == "none"
        assert r.trigger_ref is None


# --- RECLAIM archetype: tighter chase cap (1.5%), live vwap source ------------

class TestReclaim:
    def test_uses_snapshot_vwap_first(self):
        r = _w().evaluate(
            _cand("INTRADAY_VWAP_RECLAIM", vwap=90.0), _snap(101.0, vwap=100.0)
        )
        assert r.archetype is Archetype.RECLAIM
        assert r.trigger_ref == 100.0
        assert r.ref_source == "snapshot.vwap"
        assert r.intent is TriggerIntent.IMMEDIATE

    def test_falls_back_to_key_levels_vwap(self):
        r = _w().evaluate(
            _cand("INTRADAY_VWAP_RECLAIM", vwap=100.0), _snap(100.5)
        )
        assert r.ref_source == "key_levels.vwap"
        assert r.intent is TriggerIntent.IMMEDIATE

    def test_tighter_cap_queues_where_breakout_would_enter(self):
        # +2.5% past vwap: a 3% breakout band would be IMMEDIATE, reclaim QUEUEs.
        # reclaim entry_high = 101.5, wait_trip = 101.5*1.005 = 102.0075
        r = _w().evaluate(_cand("INTRADAY_VWAP_RECLAIM"), _snap(102.5, vwap=100.0))
        assert r.intent is TriggerIntent.QUEUE
        assert r.limit_price == 100.0

    def test_within_reclaim_band_is_immediate(self):
        r = _w().evaluate(_cand("INTRADAY_VWAP_RECLAIM"), _snap(101.0, vwap=100.0))
        assert r.intent is TriggerIntent.IMMEDIATE


# --- PULLBACK archetype (band 1%, chase cap 3%) -------------------------------

class TestPullback:
    def test_in_band_places_limit(self):
        r = _w().evaluate(_cand("INTRADAY_PULLBACK_RETEST", support=100.0), _snap(100.5))
        assert r.intent is TriggerIntent.PULLBACK_LIMIT
        assert r.limit_price == 100.0
        assert r.archetype is Archetype.PULLBACK
        assert r.ref_source == "support"

    def test_at_target_places_limit(self):
        r = _w().evaluate(_cand("SWING_PULLBACK_BUY", support=100.0), _snap(100.0))
        assert r.intent is TriggerIntent.PULLBACK_LIMIT
        assert r.limit_price == 100.0

    def test_above_band_within_cap_queues(self):
        # band_high = 101.0, chase_high = 103.0
        r = _w().evaluate(_cand("SWING_TREND_FOLLOW", support=100.0), _snap(102.0))
        assert r.intent is TriggerIntent.QUEUE
        assert r.limit_price == 100.0

    def test_above_chase_cap_watches(self):
        r = _w().evaluate(_cand("INTRADAY_PULLBACK_RETEST", support=100.0), _snap(104.0))
        assert r.intent is TriggerIntent.WATCH
        assert r.limit_price is None

    def test_below_target_watches(self):
        r = _w().evaluate(_cand("INTRADAY_PULLBACK_RETEST", support=100.0), _snap(99.0))
        assert r.intent is TriggerIntent.WATCH

    def test_gap_fill_ignores_premarket_low_dedeclared(self):
        # W3-1(2026-07-17): premarket_low 는 EVENT_GAP_FILL trigger_chain 에서 de-declare(support-only).
        # 라이브 분봉 provider 는 09:00~ 페이지백이라 프리마켓 봉을 fetch 하지 않아 premarket_low 가
        # 구조적으로 항상 None → 이전 ("premarket_low","support") 체인도 support 로 폴백해 라이브 거동은
        # support-only 와 byte-identical 이었다. 이 테스트는 premarket_low=80.0 이 **제공돼도** 무시되고
        # support(70.0)로 앵커함을 pin — 실질 없는 1순위 소스가 제거됐음을 직접 확인(honest de-declare).
        r = _w().evaluate(
            _cand("EVENT_GAP_FILL", premarket_low=80.0, support=70.0), _snap(70.3)
        )
        assert r.ref_source == "support"
        assert r.intent is TriggerIntent.PULLBACK_LIMIT

    def test_gap_fill_falls_back_to_support(self):
        r = _w().evaluate(_cand("EVENT_GAP_FILL", support=70.0), _snap(70.3))
        assert r.ref_source == "support"
        assert r.intent is TriggerIntent.PULLBACK_LIMIT


# --- Safe-failure paths -------------------------------------------------------

class TestSafeFailure:
    def test_missing_reference_watches(self):
        r = _w().evaluate(_cand("INTRADAY_ORB"), _snap(100.0))  # no orb_high
        assert r.intent is TriggerIntent.WATCH
        assert r.ref_source == "none"

    def test_non_finite_price_watches(self):
        r = _w().evaluate(_cand("INTRADAY_ORB", orb_high=100.0), _snap(math.nan))
        assert r.intent is TriggerIntent.WATCH
        assert r.archetype is None

    def test_non_positive_price_watches(self):
        r = _w().evaluate(_cand("INTRADAY_ORB", orb_high=100.0), _snap(0.0))
        assert r.intent is TriggerIntent.WATCH

    def test_empty_playbooks_watches(self):
        cand = CandidateItem(
            symbol="005930", rank=1, context_score=80.0, intraday_potential_score=70.0,
            swing_context_score=60.0, candidate_types=("INTRADAY_MOMENTUM",),
            engine_family_scores=EngineFamilyScores(),
            allowed_playbooks=(), key_levels=KeyLevels(orb_high=100.0),
            activation_required=("rvol_confirm",), risk_flags=(), engine_votes=(),
        )
        r = _w().evaluate(cand, _snap(101.0))
        assert r.intent is TriggerIntent.WATCH

    def test_structure_scenario_only_candidate_still_isolated(self):
        """S0D S2/S3 격리 불변식: generic 구조 시나리오·사다리 좌표만 있고 playbook 없는 후보는 여전히
        진입 불가(_WATCH_NONE = TriggerIntent.WATCH). ladder_*·structure_generic scenario 는 watcher 가
        읽지 않는 참고 필드 — allowed_playbooks 비면 진입 판정 자체가 안 열린다(watcher.py:222 무접촉)."""
        cand = CandidateItem(
            symbol="005930", rank=1, context_score=80.0, intraday_potential_score=70.0,
            swing_context_score=60.0, candidate_types=("INTRADAY_MOMENTUM",),
            engine_family_scores=EngineFamilyScores(),
            allowed_playbooks=(), key_levels=KeyLevels(support_zone_lo=95.0, support_zone_hi=99.0),
            activation_required=(), risk_flags=(), engine_votes=(),
            scenario_entry=99.0, scenario_stop=94.0, scenario_target=110.0, scenario_rr=2.2,
            scenario_basis="structure_generic",
            ladder_leg1=99.0, ladder_leg2=97.0, ladder_leg_source="structure",
        )
        r = _w().evaluate(cand, _snap(99.0))
        assert r.intent is TriggerIntent.WATCH   # 진입 불가 유지(격리)
        assert r.limit_price is None

    def test_non_finite_vwap_source_falls_through(self):
        # snapshot vwap is NaN -> skip, use key_levels.vwap
        r = _w().evaluate(
            _cand("INTRADAY_VWAP_RECLAIM", vwap=100.0), _snap(100.5, vwap=math.nan)
        )
        assert r.ref_source == "key_levels.vwap"


# --- Param override -----------------------------------------------------------

def test_custom_chase_cap_widens_immediate_zone():
    w = Watcher(WatcherParams(chase_cap_pct=10.0))
    r = w.evaluate(_cand("INTRADAY_ORB", orb_high=100.0), _snap(109.0))
    assert r.intent is TriggerIntent.IMMEDIATE


# --- playbook-paired levels (audit 2026-06-10 M1) ------------------------------


class TestPairedLevels:
    def test_paired_level_wins_over_flat_merge(self):
        """primary playbook의 짝 레벨(playbook_levels)이 flat key_levels 병합보다 우선:
        SWING_PULLBACK_BUY의 진입가가 그 playbook을 emit한 thesis의 support로 잡힌다."""
        cand = _cand("SWING_PULLBACK_BUY", support=9800.0)
        cand = CandidateItem(
            **{**cand.__dict__, "playbook_levels": {
                "SWING_PULLBACK_BUY": KeyLevels(support=10500.0),
            }},
        )
        res = _w().evaluate(cand, _snap(10550.0))
        assert res.trigger_ref == 10500.0          # paired thesis, NOT the flat 9800
        assert res.ref_source == "paired.support"  # provenance surfaced

    def test_falls_back_to_flat_when_no_pairing(self):
        cand = _cand("SWING_PULLBACK_BUY", support=9800.0)
        res = _w().evaluate(cand, _snap(9850.0))
        assert res.trigger_ref == 9800.0
        assert res.ref_source == "support"

    def test_falls_back_per_source_when_paired_lacks_key(self):
        """짝 KeyLevels에 해당 키가 없으면 같은 source의 flat 값으로 폴백."""
        cand = _cand("SWING_BREAKOUT", resistance=12000.0)
        cand = CandidateItem(
            **{**cand.__dict__, "playbook_levels": {
                "SWING_BREAKOUT": KeyLevels(support=11000.0),  # resistance 없음
            }},
        )
        res = _w().evaluate(cand, _snap(12010.0))
        assert res.trigger_ref == 12000.0
        assert res.ref_source == "resistance"


class TestSnapshotSourceProvenance:
    def test_snapshot_vwap_never_labeled_paired(self):
        """deep-review 2026-06-10: snapshot.* source는 라이브 피드 값 — paired thesis가 있어도
        'paired.snapshot.vwap'으로 오표기하면 paired-vs-flat 측정 코호트가 오염된다."""
        cand = _cand("INTRADAY_VWAP_RECLAIM", vwap=90.0)
        cand = CandidateItem(
            **{**cand.__dict__, "playbook_levels": {
                "INTRADAY_VWAP_RECLAIM": KeyLevels(vwap=95.0),
            }},
        )
        res = _w().evaluate(cand, _snap(101.0, vwap=100.0))
        assert res.trigger_ref == 100.0               # 라이브 snapshot vwap이 트리거(종전과 동일)
        assert res.ref_source == "snapshot.vwap"      # paired 접두사 금지(라이브 피드 출처)

    def test_key_levels_vwap_fallback_can_be_paired(self):
        """snapshot vwap이 없으면 두 번째 source(key_levels.vwap)는 파일 데이터 — paired 우선이
        정당하고 라벨도 paired.key_levels.vwap."""
        cand = _cand("INTRADAY_VWAP_RECLAIM", vwap=90.0)
        cand = CandidateItem(
            **{**cand.__dict__, "playbook_levels": {
                "INTRADAY_VWAP_RECLAIM": KeyLevels(vwap=95.0),
            }},
        )
        res = _w().evaluate(cand, _snap(101.0))       # snapshot에 vwap 없음
        assert res.trigger_ref == 95.0                # paired thesis의 vwap
        assert res.ref_source == "paired.key_levels.vwap"


class TestWatcherParamsInvariants:
    def test_band_wider_than_chase_rejected(self):
        # band를 chase보다 먼저 검사하므로 band>chase 오설정 = resting-limit 존 조용한 확장
        with pytest.raises(ValueError, match="pullback_band_pct"):
            WatcherParams(pullback_band_pct=5.0, chase_cap_pct=3.0)

    def test_nonpositive_param_rejected(self):
        with pytest.raises(ValueError):
            WatcherParams(chase_cap_pct=0.0)


# --- PULLBACK 지지 ZONE 진입 (L1) ---------------------------------------------

class TestPullbackSupportZone:
    """지지선 '구간' 진입: flat support 앵커가 zone 안이면 target=zone_hi·stop floor=zone_lo."""

    def test_zone_override_uses_zone_hi_and_carries_floor(self):
        # flat support=100(앵커)·zone(98~101,count2). trigger 100 ∈ zone → target=zone_hi=101·
        # stop floor=zone_lo=98. price=101.5 ∈ [101, 101*1.01] → PULLBACK_LIMIT at zone_hi.
        c = _cand("SWING_PULLBACK_BUY", support=100.0,
                  support_zone_lo=98.0, support_zone_hi=101.0, support_zone_count=2)
        r = _w().evaluate(c, _snap(101.5))
        assert r.intent is TriggerIntent.PULLBACK_LIMIT
        assert r.limit_price == 101.0          # zone_hi(지지 구간 첫 터치)
        assert r.trigger_ref == 101.0          # proximity lockstep
        assert r.support_floor == 98.0         # zone_lo(sizer stop floor)
        assert r.ref_source == "support.zone"

    def test_no_zone_fields_single_line_no_floor(self):
        # zone 필드 없음 → 단일선 verbatim(support_floor=None). price=100.5 → limit=100(byte-동일).
        r = _w().evaluate(_cand("SWING_PULLBACK_BUY", support=100.0), _snap(100.5))
        assert r.intent is TriggerIntent.PULLBACK_LIMIT
        assert r.limit_price == 100.0
        assert r.support_floor is None
        assert r.ref_source == "support"

    def test_trigger_outside_zone_no_override(self):
        # 앵커(support=100)가 zone(150~151) 밖 → override 안 함(무관 클러스터로 점프 차단)=단일선.
        c = _cand("SWING_PULLBACK_BUY", support=100.0,
                  support_zone_lo=150.0, support_zone_hi=151.0, support_zone_count=2)
        r = _w().evaluate(c, _snap(100.5))
        assert r.limit_price == 100.0
        assert r.support_floor is None
        assert r.ref_source == "support"

    def test_paired_support_anchor_no_zone_override(self):
        # paired thesis support → ref_source="paired.support" → flat zone override 안 함(M1 audit:
        # paired 정밀 레벨을 flat 집계 zone과 mismatch 금지).
        c = CandidateItem(
            symbol="005930", rank=1, context_score=80.0, intraday_potential_score=70.0,
            swing_context_score=60.0, candidate_types=("INTRADAY_MOMENTUM",),
            engine_family_scores=EngineFamilyScores(liquidity=90.0),
            allowed_playbooks=("SWING_PULLBACK_BUY",),
            key_levels=KeyLevels(support=100.0, support_zone_lo=98.0, support_zone_hi=101.0,
                                 support_zone_count=2),
            playbook_levels={"SWING_PULLBACK_BUY": KeyLevels(support=100.0)},
            activation_required=("rvol_confirm",), risk_flags=(), engine_votes=(),
        )
        r = _w().evaluate(c, _snap(100.5))
        assert r.ref_source == "paired.support"
        assert r.support_floor is None
        assert r.limit_price == 100.0

    def test_nearest_level_map_zone_matches_scanner_scenario_authority(self):
        c = _cand("SWING_PULLBACK_BUY", support=340_000.0, ma_support=572_691.0)
        c = CandidateItem(
            **{
                **c.__dict__,
                "capture_price": 592_000.0,
                "atr_at_scan": 20_000.0,
            }
        )

        r = _w().evaluate(c, _snap(580_000.0))

        assert r.trigger_ref == 575_000.0
        assert r.support_floor == 570_191.0
        assert r.ref_source == "level_map.zone"


# --- S0D X-2/X-3: chase-cap R:R 정규화 + 상한가 NEAR + 상방 VI chase 강등 -----------

def _breakout_cand(
    *,
    orb_high: float,
    scenario_target: float | None = None,
    scenario_stop: float | None = None,
    limit_up_price: float | None = None,
    do_not_chase_above: float | None = None,
) -> CandidateItem:
    """A breakout (INTRADAY_ORB) candidate with X-2 chase inputs on the item + key_levels."""
    return CandidateItem(
        symbol="005930", rank=1, context_score=80.0, intraday_potential_score=70.0,
        swing_context_score=60.0, candidate_types=("INTRADAY_ORB",),
        engine_family_scores=EngineFamilyScores(liquidity=90.0),
        allowed_playbooks=("INTRADAY_ORB",),
        key_levels=KeyLevels(orb_high=orb_high, limit_up_price=limit_up_price),
        activation_required=("rvol_confirm",), risk_flags=(), engine_votes=(),
        scenario_target=scenario_target, scenario_stop=scenario_stop,
        do_not_chase_above=do_not_chase_above,
    )


class TestDoNotChaseAbove:
    """E2/G8: 절대 추격 상한가(do_not_chase_above) → IMMEDIATE 강등(QUEUE). % 밴드와 별개 절대 축."""

    def test_price_above_cap_demotes_to_queue(self):
        # price 101 (within % band·healthy R:R) 이지만 do_not_chase_above 100.5 초과 → QUEUE 강등.
        c = _breakout_cand(orb_high=100.0, scenario_target=200.0, scenario_stop=90.0,
                           do_not_chase_above=100.5)
        r = _w().evaluate(c, _snap(101.0))
        assert r.intent is TriggerIntent.QUEUE
        assert r.limit_price == 100.0  # 기존 강등 경로 상속(trigger 에 rest)

    def test_price_at_cap_is_immediate(self):
        # 한도 정타(price==cap)는 허용(초과만 강등) → IMMEDIATE.
        c = _breakout_cand(orb_high=100.0, scenario_target=200.0, scenario_stop=90.0,
                           do_not_chase_above=100.5)
        r = _w().evaluate(c, _snap(100.5))
        assert r.intent is TriggerIntent.IMMEDIATE

    def test_price_below_cap_is_immediate(self):
        c = _breakout_cand(orb_high=100.0, scenario_target=200.0, scenario_stop=90.0,
                           do_not_chase_above=105.0)
        r = _w().evaluate(c, _snap(101.0))
        assert r.intent is TriggerIntent.IMMEDIATE

    def test_cap_none_fail_open_immediate(self):
        c = _breakout_cand(orb_high=100.0, scenario_target=200.0, scenario_stop=90.0,
                           do_not_chase_above=None)
        r = _w().evaluate(c, _snap(101.0))
        assert r.intent is TriggerIntent.IMMEDIATE


class TestChaseCapRR:
    """돌파 EntryGateProfile.open_upside: 고정-TP chase R:R 강등 OFF. % cap 등 품질 게이트 유지."""

    def test_healthy_rr_still_immediate(self):
        c = _breakout_cand(orb_high=100.0, scenario_target=110.0, scenario_stop=98.0)
        r = _w().evaluate(c, _snap(100.0))
        assert r.intent is TriggerIntent.IMMEDIATE

    def test_low_rr_no_longer_demotes_breakout(self):
        # price 103 (within % band), stop 98, target 105 -> rr 0.4 — 구계약 QUEUE, 신계약 IMMEDIATE
        c = _breakout_cand(orb_high=100.0, scenario_target=105.0, scenario_stop=98.0)
        r = _w().evaluate(c, _snap(103.0))
        assert r.intent is TriggerIntent.IMMEDIATE

    def test_rr_exactly_at_min_is_immediate(self):
        c = _breakout_cand(orb_high=100.0, scenario_target=104.0, scenario_stop=98.0)
        r = _w().evaluate(c, _snap(100.0))
        assert r.intent is TriggerIntent.IMMEDIATE

    def test_target_none_exempts_rr_check(self):
        c = _breakout_cand(orb_high=100.0, scenario_target=None, scenario_stop=98.0)
        r = _w().evaluate(c, _snap(100.0))
        assert r.intent is TriggerIntent.IMMEDIATE

    def test_stop_none_exempts_rr_check(self):
        c = _breakout_cand(orb_high=100.0, scenario_target=110.0, scenario_stop=None)
        r = _w().evaluate(c, _snap(100.0))
        assert r.intent is TriggerIntent.IMMEDIATE

    def test_pct_cap_still_applies_with_healthy_rr(self):
        # % chase 밴드 초과 → QUEUE (open upside 와 무관 dual safety)
        c = _breakout_cand(orb_high=100.0, scenario_target=200.0, scenario_stop=98.0)
        r = _w().evaluate(c, _snap(103.6))  # above wait_trip 103.515
        assert r.intent is TriggerIntent.QUEUE

    def test_below_trigger_still_watches_regardless_of_rr(self):
        c = _breakout_cand(orb_high=100.0, scenario_target=105.0, scenario_stop=98.0)
        r = _w().evaluate(c, _snap(99.0))
        assert r.intent is TriggerIntent.WATCH


class TestChaseLimitUpNear:
    def test_near_limit_up_demotes(self):
        # price 100, limit_up 103 -> dist 3% <= 5% NEAR -> demote (healthy rr present, isolates limit-up)
        c = _breakout_cand(
            orb_high=100.0, scenario_target=200.0, scenario_stop=90.0, limit_up_price=103.0
        )
        r = _w().evaluate(c, _snap(100.0))
        assert r.intent is TriggerIntent.QUEUE

    def test_far_from_limit_up_stays_immediate(self):
        # price 100, limit_up 130 -> dist 30% > 5% -> not a chase -> IMMEDIATE
        c = _breakout_cand(
            orb_high=100.0, scenario_target=200.0, scenario_stop=90.0, limit_up_price=130.0
        )
        r = _w().evaluate(c, _snap(100.0))
        assert r.intent is TriggerIntent.IMMEDIATE

    def test_limit_up_none_exempts(self):
        c = _breakout_cand(
            orb_high=100.0, scenario_target=200.0, scenario_stop=90.0, limit_up_price=None
        )
        r = _w().evaluate(c, _snap(100.0))
        assert r.intent is TriggerIntent.IMMEDIATE


class TestUpsideViChaseDemotion:
    def test_vi_recent_demotes_to_queue(self):
        # healthy rr + far from limit-up, but vi_recent=True -> demote (already ran up post-VI)
        c = _breakout_cand(orb_high=100.0, scenario_target=200.0, scenario_stop=90.0)
        r = _w().evaluate(c, _snap(100.0), vi_recent=True)
        assert r.intent is TriggerIntent.QUEUE
        assert r.limit_price == 100.0

    def test_vi_not_recent_stays_immediate(self):
        c = _breakout_cand(orb_high=100.0, scenario_target=200.0, scenario_stop=90.0)
        r = _w().evaluate(c, _snap(100.0), vi_recent=False)
        assert r.intent is TriggerIntent.IMMEDIATE

    def test_vi_recent_does_not_affect_below_trigger(self):
        # below trigger stays WATCH even with vi_recent (demotion only replaces IMMEDIATE)
        c = _breakout_cand(orb_high=100.0, scenario_target=200.0, scenario_stop=90.0)
        r = _w().evaluate(c, _snap(99.0), vi_recent=True)
        assert r.intent is TriggerIntent.WATCH


class TestChaseParamsValidation:
    def test_bad_chase_min_rr_fails_loud(self):
        with pytest.raises(ValueError):
            WatcherParams(chase_min_rr=0.0)

    def test_bad_limit_up_near_fails_loud(self):
        with pytest.raises(ValueError):
            WatcherParams(limit_up_near_pct=float("nan"))


# --- S0D X-5: 점심(11:30-13:00 KST) breakout-family IMMEDIATE → QUEUE 소프트 강등 ----

def _kst_at(h: int, m: int, s: int = 0) -> datetime:
    """2026-06-04(목·평일) HH:MM:SS KST — X-5 점심 창 판정용 tz-aware 순간."""
    return datetime(2026, 6, 4, h, m, s, tzinfo=KST)


def _healthy_breakout() -> CandidateItem:
    """R:R·상한가·VI 세 chase 축이 전부 면제/건강한 breakout-family 후보 — lunch 축만 분리 관측."""
    return _breakout_cand(orb_high=100.0, scenario_target=200.0, scenario_stop=90.0)


class TestLunchSuppression:
    def test_lunch_window_demotes_breakout_immediate_to_queue(self):
        r = _w().evaluate(_healthy_breakout(), _snap(100.0), now=_kst_at(12, 0))
        assert r.intent is TriggerIntent.QUEUE
        assert r.limit_price == 100.0  # 기존 강등 메커니즘 재사용(트리거에 resting = 리테스트 허용)

    def test_now_none_is_fail_open_immediate(self):
        # now 미제공 = 판정 면제 — 기존 호출/테스트 byte-identical.
        r = _w().evaluate(_healthy_breakout(), _snap(100.0), now=None)
        assert r.intent is TriggerIntent.IMMEDIATE

    def test_boundaries_start_inclusive_end_exclusive(self):
        w = _w()
        c = _healthy_breakout()
        assert w.evaluate(c, _snap(100.0), now=_kst_at(11, 29, 59)).intent is TriggerIntent.IMMEDIATE
        assert w.evaluate(c, _snap(100.0), now=_kst_at(11, 30)).intent is TriggerIntent.QUEUE
        assert w.evaluate(c, _snap(100.0), now=_kst_at(12, 59, 59)).intent is TriggerIntent.QUEUE
        assert w.evaluate(c, _snap(100.0), now=_kst_at(13, 0)).intent is TriggerIntent.IMMEDIATE

    def test_utc_instant_same_moment_demotes(self):
        # 12:00 KST 를 UTC 로 표기한 같은 순간 — 호출자(order/observe)는 utc_now() 를 넘긴다.
        utc_noon_kst = _kst_at(12, 0).astimezone(UTC)
        r = _w().evaluate(_healthy_breakout(), _snap(100.0), now=utc_noon_kst)
        assert r.intent is TriggerIntent.QUEUE

    def test_disabled_stays_immediate_in_lunch(self):
        w = Watcher(WatcherParams(lunch_suppress_enabled=False))
        r = w.evaluate(_healthy_breakout(), _snap(100.0), now=_kst_at(12, 0))
        assert r.intent is TriggerIntent.IMMEDIATE

    def test_outside_lunch_stays_immediate(self):
        r = _w().evaluate(_healthy_breakout(), _snap(100.0), now=_kst_at(10, 0))
        assert r.intent is TriggerIntent.IMMEDIATE

    def test_non_breakout_family_reclaim_unaffected(self):
        # INTRADAY_VWAP(비 breakout-family) 리클레임 — 점심 창이어도 IMMEDIATE 유지(X-A 파티션 게이트).
        c = CandidateItem(
            symbol="005930", rank=1, context_score=80.0, intraday_potential_score=70.0,
            swing_context_score=60.0, candidate_types=("INTRADAY_VWAP",),
            engine_family_scores=EngineFamilyScores(liquidity=90.0),
            allowed_playbooks=("INTRADAY_VWAP_RECLAIM",), key_levels=KeyLevels(),
            activation_required=("rvol_confirm",), risk_flags=(), engine_votes=(),
        )
        r = _w().evaluate(c, _snap(101.0, vwap=100.0), now=_kst_at(12, 0))
        assert r.archetype is Archetype.RECLAIM
        assert r.intent is TriggerIntent.IMMEDIATE

    def test_pullback_path_unaffected(self):
        # 눌림(resting PULLBACK_LIMIT)은 점심 창에서도 무영향 — 신규 즉시진입만 억제.
        r = _w().evaluate(
            _cand("INTRADAY_PULLBACK_RETEST", support=100.0), _snap(100.5), now=_kst_at(12, 0)
        )
        assert r.intent is TriggerIntent.PULLBACK_LIMIT

    def test_below_trigger_stays_watch_in_lunch(self):
        # 강등은 IMMEDIATE 만 대체 — WATCH 는 그대로.
        r = _w().evaluate(_healthy_breakout(), _snap(99.0), now=_kst_at(12, 0))
        assert r.intent is TriggerIntent.WATCH


class TestLunchParamsValidation:
    def test_empty_window_enabled_fails_loud(self):
        with pytest.raises(ValueError, match="lunch_start"):
            WatcherParams(lunch_start=dtime(13, 0), lunch_end=dtime(11, 30))

    def test_equal_window_enabled_fails_loud(self):
        with pytest.raises(ValueError, match="lunch_start"):
            WatcherParams(lunch_start=dtime(12, 0), lunch_end=dtime(12, 0))

    def test_empty_window_disabled_is_allowed(self):
        # 억제 꺼짐이면 창 검증 불요(창이 소비되지 않음).
        p = WatcherParams(
            lunch_suppress_enabled=False, lunch_start=dtime(13, 0), lunch_end=dtime(11, 30)
        )
        assert p.lunch_suppress_enabled is False


# --- C1a: 시나리오-우선 트리거 해석 (entry_strategy 2차 라벨 + scenario_entry 좌표 = 집행 SSOT) ---
#
# flow_V2/entry/plan.md C1a 계약 + 시나리오-less 파리티 + chase-demote/lunch 시나리오 경로 발동.


def _scen_cand(
    entry_strategy: str | None,
    *,
    scenario_entry: float | None = None,
    scenario_target: float | None = None,
    scenario_stop: float | None = None,
    candidate_types: tuple[str, ...] = ("INTRADAY_ORB",),
    allowed_playbooks: tuple[str, ...] = ("INTRADAY_ORB",),
    limit_up_price: float | None = None,
    **levels: float,
) -> CandidateItem:
    """A candidate carrying a 2차 라벨 + 시나리오 좌표 (drives the scenario-first path)."""
    return CandidateItem(
        symbol="005930", rank=1, context_score=80.0, intraday_potential_score=70.0,
        swing_context_score=60.0, candidate_types=candidate_types,
        engine_family_scores=EngineFamilyScores(liquidity=90.0),
        allowed_playbooks=allowed_playbooks,
        key_levels=KeyLevels(limit_up_price=limit_up_price, **levels),
        activation_required=("rvol_confirm",), risk_flags=(), engine_votes=(),
        entry_strategy=entry_strategy, scenario_entry=scenario_entry,
        scenario_target=scenario_target, scenario_stop=scenario_stop,
    )


class TestScenarioFirstBreakout:
    """BREAKOUT_WAIT / IMMEDIATE — 좌표=피벗, 기존 _breakout 시맨틱 (RETEST_WAIT 은 pullback — S2 정정)."""

    def test_below_trigger_watches(self):
        r = _w().evaluate(_scen_cand("BREAKOUT_WAIT", scenario_entry=100.0), _snap(99.0))
        assert r.intent is TriggerIntent.WATCH
        assert r.archetype is Archetype.BREAKOUT
        assert r.trigger_ref == 100.0
        assert r.ref_source == "scenario_entry"

    def test_at_trigger_is_immediate(self):
        r = _w().evaluate(
            _scen_cand("BREAKOUT_WAIT", scenario_entry=100.0,
                       scenario_target=110.0, scenario_stop=98.0),
            _snap(100.0),
        )
        assert r.intent is TriggerIntent.IMMEDIATE
        assert r.trigger_ref == 100.0

    def test_above_band_queues_at_scenario_entry(self):
        r = _w().evaluate(_scen_cand("BREAKOUT_WAIT", scenario_entry=100.0), _snap(103.6))
        assert r.intent is TriggerIntent.QUEUE
        assert r.limit_price == 100.0  # QUEUE limit = scenario pivot (retest)

    def test_retest_wait_uses_pullback_geometry(self):
        # safety-audit S2 정정: 리테스트 = 돌파 레벨 복귀 대기 지정가(pullback-to-anchor) — breakout
        # 분류는 INTRADAY_PULLBACK_RETEST 류의 지지 지정가 대기를 시장가 추격으로 뒤집는 오분류였다.
        r = _w().evaluate(_scen_cand("RETEST_WAIT", scenario_entry=100.0,
                       allowed_playbooks=("INTRADAY_PULLBACK_RETEST",)), _snap(100.5))
        assert r.archetype is Archetype.PULLBACK
        assert r.intent is TriggerIntent.PULLBACK_LIMIT
        assert r.limit_price == 100.0  # 돌파 레벨에 resting limit — 시장가 추격 없음

    def test_immediate_label_reuses_breakout_geometry(self):
        # IMMEDIATE 라벨(v0 미발급·inert) = breakout 기하 재사용(scenario_entry 피벗·chase 캡 적용).
        r = _w().evaluate(
            _scen_cand("IMMEDIATE", scenario_entry=100.0,
                       scenario_target=200.0, scenario_stop=90.0),
            _snap(100.0),
        )
        assert r.archetype is Archetype.BREAKOUT
        assert r.intent is TriggerIntent.IMMEDIATE

    def test_immediate_label_below_pivot_watches(self):
        r = _w().evaluate(_scen_cand("IMMEDIATE", scenario_entry=100.0), _snap(99.0))
        assert r.intent is TriggerIntent.WATCH


class TestScenarioFirstPullback:
    """SUPPORT_WAIT / TRENDLINE_WAIT / REVERSAL_CONFIRM_WAIT — 좌표=target, 기존 _pullback 시맨틱."""

    def test_below_anchor_watches(self):
        r = _w().evaluate(_scen_cand("SUPPORT_WAIT", scenario_entry=100.0,
                       allowed_playbooks=("SWING_PULLBACK_BUY",)), _snap(99.0))
        assert r.intent is TriggerIntent.WATCH
        assert r.archetype is Archetype.PULLBACK
        assert r.ref_source == "scenario_entry"

    def test_within_band_rests_limit_at_anchor(self):
        r = _w().evaluate(_scen_cand("SUPPORT_WAIT", scenario_entry=100.0,
                       allowed_playbooks=("SWING_PULLBACK_BUY",)), _snap(100.5))
        assert r.intent is TriggerIntent.PULLBACK_LIMIT
        assert r.limit_price == 100.0
        assert r.trigger_ref == 100.0

    def test_above_band_within_chase_queues(self):
        r = _w().evaluate(_scen_cand("SUPPORT_WAIT", scenario_entry=100.0,
                       allowed_playbooks=("SWING_PULLBACK_BUY",)), _snap(102.0))
        assert r.intent is TriggerIntent.QUEUE
        assert r.limit_price == 100.0

    def test_above_chase_cap_watches(self):
        r = _w().evaluate(_scen_cand("SUPPORT_WAIT", scenario_entry=100.0,
                       allowed_playbooks=("SWING_PULLBACK_BUY",)), _snap(104.0))
        assert r.intent is TriggerIntent.WATCH

    def test_trendline_wait_uses_pullback_geometry(self):
        r = _w().evaluate(_scen_cand("TRENDLINE_WAIT", scenario_entry=100.0,
                       allowed_playbooks=("SWING_PULLBACK_BUY",)), _snap(100.5))
        assert r.archetype is Archetype.PULLBACK
        assert r.intent is TriggerIntent.PULLBACK_LIMIT
        assert r.limit_price == 100.0

    def test_reversal_confirm_wait_uses_pullback_geometry(self):
        # 확인신호는 호출부 entry_confirm 소관 — watcher 는 pullback 좌표만 해석.
        r = _w().evaluate(
            _scen_cand("REVERSAL_CONFIRM_WAIT", scenario_entry=100.0,
                       candidate_types=("SWING_PULLBACK",),
                       allowed_playbooks=("SWING_PULLBACK_BUY",)),
            _snap(100.5),
        )
        assert r.archetype is Archetype.PULLBACK
        assert r.intent is TriggerIntent.PULLBACK_LIMIT
        assert r.limit_price == 100.0


class TestScenarioFirstChaseDemote:
    """불변식 1: chase-demote(상한가·VI·lunch·%cap)가 시나리오 breakout 경로에서도 발동.
    고정-TP R:R 강등은 돌파 open_upside 정책으로 OFF(EntryGateProfile)."""

    def test_low_rr_no_longer_demotes_scenario_breakout(self):
        # price 103(band 내), stop 98, target 105 -> rr 0.4 — open upside → IMMEDIATE 유지.
        r = _w().evaluate(
            _scen_cand("BREAKOUT_WAIT", scenario_entry=100.0,
                       scenario_target=105.0, scenario_stop=98.0),
            _snap(103.0),
        )
        assert r.intent is TriggerIntent.IMMEDIATE

    def test_limit_up_near_demotes(self):
        r = _w().evaluate(
            _scen_cand("BREAKOUT_WAIT", scenario_entry=100.0,
                       scenario_target=200.0, scenario_stop=90.0, limit_up_price=103.0),
            _snap(100.0),
        )
        assert r.intent is TriggerIntent.QUEUE

    def test_vi_recent_demotes(self):
        r = _w().evaluate(
            _scen_cand("BREAKOUT_WAIT", scenario_entry=100.0,
                       scenario_target=200.0, scenario_stop=90.0),
            _snap(100.0), vi_recent=True,
        )
        assert r.intent is TriggerIntent.QUEUE

    def test_lunch_window_demotes(self):
        # breakout-family candidate_types 필요(candidate_is_breakout 파티션 게이트).
        r = _w().evaluate(
            _scen_cand("BREAKOUT_WAIT", scenario_entry=100.0,
                       scenario_target=200.0, scenario_stop=90.0),
            _snap(100.0), now=_kst_at(12, 0),
        )
        assert r.intent is TriggerIntent.QUEUE

    def test_label_playbook_mismatch_falls_back_to_playbook_spec(self):
        # 정합 게이트(Grok 교차 MAJOR-1): 라벨=BREAKOUT_WAIT 인데 primary playbook 이 눌림(PULLBACK)이면
        # 시나리오 좌표는 눌림 기하 — breakout 해석(시장가 격상) 금지, 현행 playbook 경로로 폴백한다.
        r = _w().evaluate(
            _scen_cand("BREAKOUT_WAIT", scenario_entry=100.0,
                       scenario_target=200.0, scenario_stop=90.0,
                       candidate_types=("SWING_PULLBACK",),
                       allowed_playbooks=("SWING_PULLBACK_BUY",),
                       support=100.0),
            _snap(100.5), now=_kst_at(12, 0),
        )
        # 폴백 = playbook(pullback) 경로: 지지 100 에 resting limit — 시장가 IMMEDIATE 가 아님.
        assert r.intent is TriggerIntent.PULLBACK_LIMIT
        assert r.ref_source != "scenario_entry"


class TestScenarioFirstParity:
    """불변식 3: 시나리오-less(라벨 None / 좌표 무효 / 위임 라벨) → 현행 _PLAYBOOK_SPEC byte-보존."""

    def test_no_label_falls_through_to_playbook_spec(self):
        # 좌표만 있고 라벨 없음 → _PLAYBOOK_SPEC(orb_high) 경로 = 현행 거동.
        r = _w().evaluate(
            _scen_cand(None, scenario_entry=100.0, orb_high=150.0), _snap(150.0),
        )
        assert r.ref_source == "orb_high"
        assert r.trigger_ref == 150.0
        assert r.intent is TriggerIntent.IMMEDIATE

    def test_label_without_scenario_entry_falls_through(self):
        # 라벨만 있고 좌표 없음 → 시나리오 브랜치 skip → _PLAYBOOK_SPEC(orb_high).
        r = _w().evaluate(
            _scen_cand("BREAKOUT_WAIT", scenario_entry=None, orb_high=150.0), _snap(150.0),
        )
        assert r.ref_source == "orb_high"
        assert r.trigger_ref == 150.0

    def test_invalid_scenario_entry_falls_through(self):
        r = _w().evaluate(
            _scen_cand("BREAKOUT_WAIT", scenario_entry=0.0, orb_high=150.0), _snap(150.0),
        )
        assert r.ref_source == "orb_high"

    def test_reclaim_wait_defers_to_existing_vwap_chain(self):
        # VWAP_RECLAIM_WAIT ∈ _SCENARIO_DEFER — scenario_entry(50) 무시, 라이브 vwap(100) 소스 체인 사용.
        c = _scen_cand(
            "VWAP_RECLAIM_WAIT", scenario_entry=50.0,
            candidate_types=("INTRADAY_VWAP",),
            allowed_playbooks=("INTRADAY_VWAP_RECLAIM",),
        )
        r = _w().evaluate(c, _snap(101.0, vwap=100.0))
        assert r.archetype is Archetype.RECLAIM
        assert r.ref_source != "scenario_entry"
        assert r.trigger_ref == 100.0  # vwap, not scenario_entry

    def test_secondary_setup_override_bypasses_scenario_first(self):
        # primary_override 지정(2차 setup) = 자기 playbook 축 → 라벨 무시, _PLAYBOOK_SPEC(override) 경로.
        c = _scen_cand(
            "SUPPORT_WAIT", scenario_entry=100.0, orb_high=150.0,
            allowed_playbooks=("INTRADAY_ORB",),
        )
        r = _w().evaluate(c, _snap(150.0), primary_override="INTRADAY_ORB")
        assert r.archetype is Archetype.BREAKOUT
        assert r.ref_source == "orb_high"


# --- 후행섹터 chase 강등 (flow_V2/manage/plan.md) -------------------------------------------

class TestSectorChaseDemote:
    """분기표: SECTOR_LAGGING vote = IMMEDIATE→QUEUE 강등(soft·리테스트 resting 유지) ·
    SECTOR_LEADING = 미소비(완화/격상 구조적 불가) · disabled = byte-identical · 눌림 무접촉."""

    def _vcand(self, votes: tuple, playbook: str = "INTRADAY_ORB", **levels: float) -> CandidateItem:
        return CandidateItem(
            symbol="005930", rank=1, context_score=80.0, intraday_potential_score=70.0,
            swing_context_score=60.0, candidate_types=("INTRADAY_MOMENTUM",),
            engine_family_scores=EngineFamilyScores(liquidity=90.0),
            allowed_playbooks=(playbook,), key_levels=KeyLevels(**levels),
            activation_required=("rvol_confirm",), risk_flags=(), engine_votes=votes,
        )

    def test_lagging_demotes_immediate_to_queue_with_retest_limit(self):
        # 무vote 면 IMMEDIATE 인 지점(트리거 정타) — lagging 이면 QUEUE + 리테스트 지정가(트리거).
        base = _w().evaluate(self._vcand((), orb_high=100.0), _snap(100.0))
        assert base.intent is TriggerIntent.IMMEDIATE
        r = _w().evaluate(self._vcand(("SECTOR_LAGGING",), orb_high=100.0), _snap(100.0))
        assert r.intent is TriggerIntent.QUEUE
        assert r.limit_price == 100.0  # soft: 리테스트 resting 은 허용(하드 차단 아님)

    def test_leading_is_not_consumed_no_relaxation(self):
        # 강섹터 vote 는 이 체인 미소비: IMMEDIATE 존은 그대로 IMMEDIATE(가산 없음)…
        r = _w().evaluate(self._vcand(("SECTOR_LEADING",), orb_high=100.0), _snap(100.0))
        assert r.intent is TriggerIntent.IMMEDIATE
        # …그리고 밴드 밖 QUEUE 를 IMMEDIATE 로 격상하지도 않는다(§0 비대칭: 추격 열기 금지).
        r2 = _w().evaluate(self._vcand(("SECTOR_LEADING",), orb_high=100.0), _snap(103.6))
        assert r2.intent is TriggerIntent.QUEUE

    def test_disabled_param_restores_immediate(self):
        w = Watcher(WatcherParams(sector_chase_demote_enabled=False))
        r = w.evaluate(self._vcand(("SECTOR_LAGGING",), orb_high=100.0), _snap(100.0))
        assert r.intent is TriggerIntent.IMMEDIATE

    def test_lagging_below_trigger_still_watches(self):
        # 강등 축은 IMMEDIATE 존에서만 의미 — WATCH(트리거 미도달)는 불변.
        r = _w().evaluate(self._vcand(("SECTOR_LAGGING",), orb_high=100.0), _snap(99.0))
        assert r.intent is TriggerIntent.WATCH

    def test_lagging_does_not_touch_pullback_path(self):
        # 눌림(PULLBACK) 경로는 _chase_demoted 무접촉 — lagging 이어도 resting-limit 존 동작 불변.
        c = self._vcand(("SECTOR_LAGGING",), playbook="INTRADAY_PULLBACK_RETEST", support=100.0)
        r = _w().evaluate(c, _snap(100.5))
        assert r.intent is TriggerIntent.PULLBACK_LIMIT  # band 내 resting-limit(기존 pullback 거동)
        assert r.archetype is Archetype.PULLBACK

    def test_lagging_tag_literal_matches_producer_ssot(self):
        # 드리프트 가드(원칙 A·conviction _TAG_TREND_* 선례): 로컬 리터럴이 producer SSOT
        # (momentum.TAG_SECTOR_LAGGING)와 어긋나면 강등 축이 조용히 무력화된다.
        from stockbot.entry.watch.watcher import _TAG_SECTOR_LAGGING
        from stockbot.strategies.signals.enrich.momentum import TAG_SECTOR_LAGGING
        assert _TAG_SECTOR_LAGGING == TAG_SECTOR_LAGGING

    def test_d3_sector_caution_demotes_immediate(self):
        # D-3: caller 계산 sector_caution=True → IMMEDIATE→QUEUE(리테스트) 강등·False = byte-identical.
        c = self._vcand((), orb_high=100.0)
        base = _w().evaluate(c, _snap(100.0))
        assert base.intent is TriggerIntent.IMMEDIATE
        r = _w().evaluate(c, _snap(100.0), sector_caution=True)
        assert r.intent is TriggerIntent.QUEUE and r.limit_price == 100.0
        # per-call 리셋(인스턴스 상태 누출 불가): 같은 인스턴스 후속 호출 False = IMMEDIATE 복원.
        w = _w()
        w.evaluate(c, _snap(100.0), sector_caution=True)
        assert w.evaluate(c, _snap(100.0)).intent is TriggerIntent.IMMEDIATE


# --- R2: chase 밴드 ATR 정규화 (현행 entry 계약) -------------------------------------------

class TestAtrChaseNormalization:
    def _cand_atr(self, atr, **levels):
        return CandidateItem(
            symbol="005930", rank=1, context_score=80.0, intraday_potential_score=70.0,
            swing_context_score=60.0, candidate_types=("INTRADAY_MOMENTUM",),
            engine_family_scores=EngineFamilyScores(liquidity=90.0),
            allowed_playbooks=("INTRADAY_ORB",), key_levels=KeyLevels(**levels),
            activation_required=("rvol_confirm",), risk_flags=(), engine_votes=(),
            atr_at_scan=atr,
        )

    def test_high_atr_widens_band_capped_2x(self):
        # ATR 7.8%(패닉) → scale 2.6 → 상한 2.0 클램프: entry_high 100→106(기존 103).
        c = self._cand_atr(7.8, orb_high=100.0)
        r = _w().evaluate(c, _snap(105.9))  # 기존 밴드(103) 밖·정규화 밴드(106) 안
        assert r.intent is TriggerIntent.IMMEDIATE

    def test_low_atr_narrows_band_floored_half(self):
        # ATR 0.9% → scale 0.3 → 하한 0.5: entry_high 100→101.5. 102 = 기존 IMMEDIATE·정규화 QUEUE.
        c = self._cand_atr(0.9, orb_high=100.0)
        r = _w().evaluate(c, _snap(102.2))  # wait_trip(101.5*1.005=102.0) 초과 → QUEUE
        assert r.intent is TriggerIntent.QUEUE

    def test_normal_atr_is_identity(self):
        # ATR 3.0% = ref → scale 1.0 = 기존 밴드 그대로(103 IMMEDIATE·103.6 QUEUE).
        c = self._cand_atr(3.0, orb_high=100.0)
        assert _w().evaluate(c, _snap(103.0)).intent is TriggerIntent.IMMEDIATE
        assert _w().evaluate(c, _snap(103.6)).intent is TriggerIntent.QUEUE

    def test_atr_absent_byte_identical(self):
        c = self._cand_atr(None, orb_high=100.0)
        assert _w().evaluate(c, _snap(103.0)).intent is TriggerIntent.IMMEDIATE
        assert _w().evaluate(c, _snap(103.6)).intent is TriggerIntent.QUEUE

    def test_disabled_byte_identical(self):
        w = Watcher(WatcherParams(atr_chase_norm_enabled=False))
        c = self._cand_atr(7.8, orb_high=100.0)
        assert w.evaluate(c, _snap(103.6)).intent is TriggerIntent.QUEUE  # 확장 없음

    def test_params_fail_loud(self):
        import pytest as _pt
        with _pt.raises(ValueError, match="atr_chase_ref_pct"):
            WatcherParams(atr_chase_ref_pct=0.0)
        with _pt.raises(ValueError, match="scale bounds"):
            WatcherParams(atr_chase_scale_min=1.2)  # min > 1
