"""DK-18 S12-c — 수급 연속 강도·단측 streak·공매도 거래비중 태그(전부 가중 0 측정축).

검증 축:
  ① 지표 순수성 — 규모 무관(정규화), 결측 정직, 창 부족 → None
  ② 태그 판정 — COMBINED / FOREIGN_ONLY / INST_ONLY 상호배타 3분할, percentile 컷
  ③ seam 배선 — provider 능력이 있을 때만 태그가 붙고 ENRICH 표를 타고 engine_votes 까지 간다
  ④ **가중 0 락(뮤테이션)** — 6 태그를 전부 붙여도 랭킹 산출(context_score·순위·raw factor)이
     한 비트도 변하지 않는다. 이 테스트가 깨지면 누군가 측정축을 몰래 결정 경로에 태운 것이다.
"""
from __future__ import annotations

import math

import pytest

from stockbot.markets.kr.sources.kis_supply_short_providers import (
    ShortSaleDay,
    normalized_supply_strength,
    short_sale_ratio_level,
)
from stockbot.shared.contracts.scanner_models import (
    BarData,
    ClassifiedCandidate,
    ScoredCandidate,
    ScoutResult,
    SpecialistVote,
)
from stockbot.strategies.ranking.candidate_ranker import rank
from stockbot.strategies.signals.enrich.flow import (
    TAG_SHORT_SALE_RATIO_HIGH,
    TAG_SHORT_SALE_RATIO_LOW,
    TAG_SUPPLY_ACCEL,
    TAG_SUPPLY_FOREIGN_ONLY_STREAK,
    TAG_SUPPLY_INST_ONLY_STREAK,
    TAG_SUPPLY_STREAK,
    TAG_SUPPLY_STRENGTH_BOTTOM,
    TAG_SUPPLY_STRENGTH_TOP,
    FlowPercentileParams,
    enrich_supply_short,
    short_sale_ratio_vote,
    supply_flow_vote,
)
from stockbot.strategies.signals.flow_signals.supply_flow import (
    InvestorFlowDay,
    SupplyFlowParams,
    compute_supply_flow_signal,
)

TDATE = "2026-09-04"
NEW_TAGS = (
    TAG_SUPPLY_STRENGTH_TOP, TAG_SUPPLY_STRENGTH_BOTTOM,
    TAG_SUPPLY_FOREIGN_ONLY_STREAK, TAG_SUPPLY_INST_ONLY_STREAK,
    TAG_SHORT_SALE_RATIO_HIGH, TAG_SHORT_SALE_RATIO_LOW,
)


def _flows(pairs: list[tuple[float, float]], start_day: int = 1) -> list[InvestorFlowDay]:
    """(foreign, inst) 순서쌍 → 오름차순 InvestorFlowDay(날짜는 2026-09-01부터 연속)."""
    return [
        InvestorFlowDay(date=f"202609{start_day + i:02d}", foreign_net=f, inst_net=n)
        for i, (f, n) in enumerate(pairs)
    ]


# ── ① 지표 순수성 ────────────────────────────────────────────────────────────────

def test_supply_strength_is_scale_invariant():
    """대형주(백만원 단위가 큰 종목)와 소형주가 같은 축에서 비교돼야 한다 — 분모 정규화의 목적."""
    small = _flows([(1.0, 1.0)] * 5 + [(10.0, 10.0)] * 5)
    large = _flows([(1000.0, 1000.0)] * 5 + [(10000.0, 10000.0)] * 5)
    assert normalized_supply_strength(small) == pytest.approx(normalized_supply_strength(large))


def test_supply_strength_sign_follows_recent_net():
    buy = normalized_supply_strength(_flows([(-10.0, -10.0)] * 5 + [(10.0, 10.0)] * 5))
    sell = normalized_supply_strength(_flows([(10.0, 10.0)] * 5 + [(-10.0, -10.0)] * 5))
    assert buy is not None and sell is not None
    assert buy > 0 > sell


def test_supply_strength_needs_the_window_and_a_live_denominator():
    assert normalized_supply_strength(_flows([(1.0, 1.0)] * 4)) is None      # 행 부족
    assert normalized_supply_strength(_flows([(0.0, 0.0)] * 10)) is None     # 분모 0(무거래)


def test_supply_strength_treats_non_finite_as_zero_not_as_missing_row():
    """NaN 은 0 으로(강도를 조용히 부풀리지 않는다) — compute_supply_flow_signal._net 과 같은 규약."""
    with_nan = _flows([(math.nan, 5.0)] * 5 + [(math.nan, 5.0)] * 5)
    zeroed = _flows([(0.0, 5.0)] * 5 + [(0.0, 5.0)] * 5)
    assert normalized_supply_strength(with_nan) == pytest.approx(
        normalized_supply_strength(zeroed)
    )


def test_short_sale_ratio_level_is_the_window_mean():
    rows = [ShortSaleDay(date=f"2026090{i}", short_volume_ratio_pct=float(i)) for i in range(1, 8)]
    assert short_sale_ratio_level(rows) == pytest.approx((3 + 4 + 5 + 6 + 7) / 5)
    assert short_sale_ratio_level(rows[:2]) is None  # 창 부족 → None(0 강등 금지)


# ── ② 태그 판정 ─────────────────────────────────────────────────────────────────

def _tags(vote) -> set[str]:
    return {t for t in (vote.votes if vote is not None else []) if not t.startswith("SUPPLY_DATA")}


def test_single_side_streak_is_mutually_exclusive_with_the_combined_tag():
    """combined_streak == min(foreign, inst) 이므로 세 태그는 상호배타 3분할이다."""
    both = compute_supply_flow_signal(_flows([(1.0, 1.0)] * 3))
    foreign_only = compute_supply_flow_signal(_flows([(1.0, -1.0)] * 3))
    inst_only = compute_supply_flow_signal(_flows([(-1.0, 1.0)] * 3))

    assert _tags(supply_flow_vote(both)) == {TAG_SUPPLY_STREAK}
    assert _tags(supply_flow_vote(foreign_only)) == {TAG_SUPPLY_FOREIGN_ONLY_STREAK}
    assert _tags(supply_flow_vote(inst_only)) == {TAG_SUPPLY_INST_ONLY_STREAK}


def test_combined_streak_identity_backing_the_exclusivity():
    """배타성의 근거(combined == min)를 실제 계산으로 고정 — 이 항등식이 깨지면 위 3분할도 깨진다."""
    for pairs in (
        [(1.0, 1.0), (1.0, -1.0), (1.0, 1.0), (1.0, 1.0)],
        [(-1.0, 1.0), (1.0, 1.0), (1.0, 1.0)],
        [(1.0, 1.0)] * 6,
        [(-1.0, -1.0)] * 3,
    ):
        sig = compute_supply_flow_signal(_flows(pairs))
        assert sig.combined_streak == min(sig.foreign_streak, sig.inst_streak)


def test_single_side_streak_respects_the_existing_min_streak_param():
    sig = compute_supply_flow_signal(_flows([(1.0, -1.0)] * 2))   # 외인 2일 연속
    assert _tags(supply_flow_vote(sig)) == set()                   # 기본 min_streak=3 미달
    assert _tags(supply_flow_vote(sig, params=SupplyFlowParams(min_streak=2))) == {
        TAG_SUPPLY_FOREIGN_ONLY_STREAK
    }


def test_strength_percentile_cuts_top_bottom_and_stays_silent_in_the_middle():
    flat = compute_supply_flow_signal(_flows([(1.0, -1.0)]))  # streak 태그 없음(강도만 본다)
    assert _tags(supply_flow_vote(flat, strength_percentile=95.0)) == {TAG_SUPPLY_STRENGTH_TOP}
    assert _tags(supply_flow_vote(flat, strength_percentile=5.0)) == {TAG_SUPPLY_STRENGTH_BOTTOM}
    assert supply_flow_vote(flat, strength_percentile=50.0) is None
    assert supply_flow_vote(flat, strength_percentile=None) is None  # 미랭크 = 무태그(원칙 D)


def test_strength_cuts_are_configurable_params():
    flat = compute_supply_flow_signal(_flows([(1.0, -1.0)]))
    loose = FlowPercentileParams(top_pctile=60.0, bottom_pctile=40.0)
    assert _tags(supply_flow_vote(flat, strength_percentile=65.0, pctile_params=loose)) == {
        TAG_SUPPLY_STRENGTH_TOP
    }
    with pytest.raises(ValueError):
        FlowPercentileParams(top_pctile=20.0, bottom_pctile=80.0)


def test_strength_tags_coexist_with_streak_tags_as_independent_axes():
    sig = compute_supply_flow_signal(_flows([(1.0, 1.0)] * 3))
    assert _tags(supply_flow_vote(sig, strength_percentile=99.0)) == {
        TAG_SUPPLY_STREAK, TAG_SUPPLY_STRENGTH_TOP
    }


def test_short_sale_ratio_vote_tags_and_keeps_provenance():
    v = short_sale_ratio_vote(90.0, "20260903")
    assert v is not None
    assert v.engine_name == "short_sale_volume"          # 잔고 vote 와 다른 엔진명(축 분리)
    assert TAG_SHORT_SALE_RATIO_HIGH in v.votes
    assert "SHORT_SALE_DATA_ASOF_20260903" in v.votes
    assert v.family_scores == {} and v.raw_factors == {}  # 가중 0
    assert TAG_SHORT_SALE_RATIO_LOW in (short_sale_ratio_vote(2.0, "20260903") or v).votes
    assert short_sale_ratio_vote(50.0, "20260903") is None
    assert short_sale_ratio_vote(None, "20260903") is None


# ── ③ seam 배선 ────────────────────────────────────────────────────────────────

class _Supply:
    """수급 시계열만 주는 구형 provider(강도·공매도 능력 없음)."""

    def __init__(self, flows):
        self._flows = flows

    def get_investor_flows(self, symbol, trading_date):
        return self._flows


class _SupplyRanked(_Supply):
    """강도 percentile + 공매도 거래비중 percentile 동반 능력을 갖춘 provider(라이브 형상)."""

    def __init__(self, flows, *, pctile=None, sale=None):
        super().__init__(flows)
        self._pctile = pctile
        self._sale = sale

    def supply_strength_percentile(self, symbol, trading_date):
        return self._pctile

    def short_sale_ratio_percentile(self, symbol, trading_date):
        return self._sale


_NEUTRAL = _flows([(1.0, -1.0)])  # streak 태그가 안 붙는 시계열 = 새 태그만 관찰


def test_strength_tag_appears_only_when_the_provider_ranks_it():
    """뮤테이션 락: 같은 시계열인데 provider 능력 유무만으로 태그가 생겼다 사라진다."""
    without = enrich_supply_short("005930", TDATE, supply_provider=_Supply(_NEUTRAL))
    assert without == []

    with_rank = enrich_supply_short(
        "005930", TDATE, supply_provider=_SupplyRanked(_NEUTRAL, pctile=93.0)
    )
    assert [v.engine_name for v in with_rank] == ["supply_flow"]
    assert TAG_SUPPLY_STRENGTH_TOP in with_rank[0].votes
    assert with_rank[0].family_scores == {} and with_rank[0].raw_factors == {}


def test_short_sale_tag_flows_through_the_supply_companion_capability():
    votes = enrich_supply_short(
        "005930", TDATE,
        supply_provider=_SupplyRanked(_NEUTRAL, sale=(97.0, "20260903")),
    )
    assert [v.engine_name for v in votes] == ["short_sale_volume"]
    assert TAG_SHORT_SALE_RATIO_HIGH in votes[0].votes


def test_short_sale_tag_is_absent_without_a_companion_and_never_touches_the_balance_seam():
    assert enrich_supply_short("005930", TDATE, supply_provider=_Supply(_NEUTRAL)) == []
    # 동반 능력이 없으면 (None 반환) 축 자체가 빠진다 — 잔고 vote 로 강등되지 않는다.
    votes = enrich_supply_short(
        "005930", TDATE, supply_provider=_SupplyRanked(_NEUTRAL, sale=None)
    )
    assert votes == []


def test_stale_short_sale_ratio_is_skipped_not_silently_used():
    votes = enrich_supply_short(
        "005930", TDATE,
        supply_provider=_SupplyRanked(_NEUTRAL, sale=(97.0, "20260801")),  # 34일 지연
    )
    assert votes == []


def test_stale_supply_series_skips_the_strength_tag_too():
    """신선도 게이트는 기존 streak 뿐 아니라 새 강도 태그도 함께 막는다(같은 시계열이므로)."""
    stale = [InvestorFlowDay(date="20260801", foreign_net=1.0, inst_net=-1.0)]
    assert enrich_supply_short(
        "005930", TDATE, supply_provider=_SupplyRanked(stale, pctile=99.0)
    ) == []


def test_enrich_runner_table_carries_the_new_tags_to_engine_votes():
    """ENRICH 표(실제 스캔이 쓰는 경로)를 그대로 태워 태그가 votes 까지 도달하는지 증명한다."""
    from stockbot.strategies.signals.enrich.enrich_runner import EnrichContext, run_enrichers

    votes: list[SpecialistVote] = []
    run_enrichers(
        votes,
        EnrichContext(
            symbol="005930",
            trading_date=TDATE,
            news_now=None,
            intraday_eligible=True,
            supply=_SupplyRanked(_NEUTRAL, pctile=99.0, sale=(1.0, "20260903")),
        ),
        None,
    )
    emitted = {t for v in votes for t in v.votes}
    assert TAG_SUPPLY_STRENGTH_TOP in emitted
    assert TAG_SHORT_SALE_RATIO_LOW in emitted


def test_enrich_runner_skips_the_axis_outside_the_top_n_call_cap():
    """상위 N cap 밖 후보는 콜을 쓰지 않는다(공매도 1콜이 tail 전체로 번지지 않게)."""
    from stockbot.strategies.signals.enrich.enrich_runner import EnrichContext, run_enrichers

    votes: list[SpecialistVote] = []
    run_enrichers(
        votes,
        EnrichContext(
            symbol="005930",
            trading_date=TDATE,
            news_now=None,
            intraday_eligible=False,
            supply=_SupplyRanked(_NEUTRAL, pctile=99.0, sale=(1.0, "20260903")),
        ),
        None,
    )
    assert votes == []


# ── ④ 가중 0 락 (뮤테이션) ────────────────────────────────────────────────────────

def _bar(symbol: str) -> BarData:
    return BarData(
        symbol=symbol, trading_date="2026-09-04", open=100.0, high=101.0, low=99.0,
        close=100.0, volume=1000, market_cap_krw=2e11, avg_volume_20=1000.0,
        atr_14=2.0, rvol=8.0,
    )


def _scored(symbol: str, scout_score: float, votes: list[SpecialistVote]) -> ScoredCandidate:
    scout = ScoutResult(symbol=symbol, bar=_bar(symbol), scout_score=scout_score,
                        rvol_score=scout_score, level_proximity_score=scout_score)
    return ScoredCandidate(
        classified=ClassifiedCandidate(scout=scout, candidate_types=["INTRADAY_MOMENTUM"]),
        specialist_votes=votes,
    )


def _tag_vote(tags: tuple[str, ...]) -> SpecialistVote:
    return SpecialistVote(
        engine_name="supply_flow", family_scores={}, votes=list(tags), key_levels={},
        activation_conditions=[], risk_flags=[], allowed_playbooks=[],
    )


def _ranking_fingerprint(extra: tuple[str, ...]):
    ranked = rank([
        _scored("AAA", 60.0, [_tag_vote(extra)]),
        _scored("BBB", 55.0, []),
        _scored("CCC", 50.0, [_tag_vote(extra)]),
    ])
    # engine_votes(태그 목록 자체)를 뺀 **랭커 산출 전 필드**를 지문으로 삼는다 — 점수·순위뿐 아니라
    # 진입권한·레벨·등급·전략 라벨까지 포함해야 "몰래 결정 경로에 태움"을 놓치지 않는다.
    return [
        (r.rank, r.scored.classified.scout.symbol, r.context_score,
         r.intraday_potential_score, r.swing_context_score,
         sorted(r.engine_family_scores.items()), sorted(r.key_levels.items()),
         sorted(r.activation_conditions), sorted(r.risk_flags),
         sorted(r.allowed_playbooks), sorted(r.playbook_levels),
         r.scan_strategy, r.scan_strategies, r.entry_strategy, r.candidate_grade)
        for r in ranked
    ]


def test_new_flow_tags_do_not_move_ranking_by_one_bit():
    """6 태그 전부를 붙여도 순위·점수·진입권한이 동일해야 한다(측정축 = 가중 0)."""
    assert _ranking_fingerprint(NEW_TAGS) == _ranking_fingerprint(())


def test_old_binary_supply_tag_still_moves_ranking_so_the_lock_is_not_vacuous():
    """대조군: 랭킹에 실제로 배선된 기존 태그는 위 지문을 바꾼다 — 락이 무의미하지 않음을 증명."""
    assert _ranking_fingerprint((TAG_SUPPLY_STREAK, TAG_SUPPLY_ACCEL)) != _ranking_fingerprint(())


def test_new_tags_are_absent_from_every_ranking_ordinal_map():
    """정적 증명: 태그→raw factor 도출표(_TAG_ORDINAL_FACTORS) 어디에도 신규 태그가 없다."""
    from stockbot.strategies.ranking import candidate_ranker as cr

    mapped = {tag for tag_map, _ in cr._TAG_ORDINAL_FACTORS for tag in tag_map}
    assert mapped.isdisjoint(NEW_TAGS)


def test_new_tags_grant_no_playbook():
    """진입권한(playbook) 부여표에도 없어야 한다 — 태그가 진입 경로를 열면 가중 0 이 아니다."""
    from stockbot.strategies.ranking.candidate_ranker import _GRANT_TRIGGER_MAP

    granted = {t for triggers in _GRANT_TRIGGER_MAP.values() for t in triggers}
    assert granted.isdisjoint(NEW_TAGS)


# ── 조립 경계(공매도 거래량 축 배선) ─────────────────────────────────────────────

def test_scan_orchestration_attaches_the_short_sale_axis_without_reviving_the_balance_seam(
    tmp_path,
):
    from stockbot.app.scan import scan_orchestration
    from stockbot.markets.kr.sources.kis_supply_short_providers import (
        KisShortSaleVolumeProvider,
        KisSupplyFlowProvider,
    )
    from stockbot.shared.utils.env_loader import Settings

    class _StubQuote:
        def query(self, *, tr_id, path, params):
            return {}

    supply = scan_orchestration._build_supply_flow_provider_or_none(
        Settings({"DATA_STATE_DIR": str(tmp_path)}, "test"), client=_StubQuote()
    )
    assert isinstance(supply, KisSupplyFlowProvider)
    assert isinstance(supply._short_sale, KisShortSaleVolumeProvider)
    # 공매도 **잔고** seam 은 여전히 부재 — 거래량이 잔고 자리를 차지하지 않는다.
    assert not hasattr(supply, "get_short_balances")
    assert not hasattr(supply._short_sale, "get_short_balances")
