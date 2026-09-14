"""수급/공매도 keyless 신호 → SpecialistVote 태그 (Phase 1-B 펀넬 통합).

검증: 긍정 신호만 태그, family_scores 비움(랭킹 무영향),
provider 미주입 omit(data-honest).
"""
from __future__ import annotations

from stockbot.strategies.signals.enrich import (
    TAG_SHORT_COVER,
    TAG_SHORT_SURGE,
    TAG_SUPPLY_ACCEL,
    TAG_SUPPLY_STREAK,
    enrich_supply_short,
    short_interest_vote,
    supply_flow_vote,
)
from stockbot.strategies.signals.flow_signals.short_interest import ShortBalanceDay, ShortSignal
from stockbot.strategies.signals.flow_signals.supply_flow import InvestorFlowDay, SupplyFlowSignal

# === supply_flow_vote ===

def test_supply_vote_qualifies_tags_streak_no_family_score():
    sig = SupplyFlowSignal(
        combined_streak=3, foreign_streak=3, inst_streak=3,
        combined_net_latest=200.0, accelerating=False, qualifies=True,
    )
    v = supply_flow_vote(sig)
    assert v is not None
    assert v.engine_name == "supply_flow"
    assert TAG_SUPPLY_STREAK in v.votes
    assert TAG_SUPPLY_ACCEL not in v.votes
    assert v.family_scores == {}  # 랭킹 무영향


def test_supply_vote_accelerating_adds_tag():
    sig = SupplyFlowSignal(
        combined_streak=3, foreign_streak=3, inst_streak=3,
        combined_net_latest=200.0, accelerating=True, qualifies=True,
    )
    v = supply_flow_vote(sig)
    assert set(v.votes) == {TAG_SUPPLY_STREAK, TAG_SUPPLY_ACCEL}


def test_supply_vote_no_signal_returns_none():
    """qualifies False·accelerating None → 태그 omit(data-honest)."""
    sig = SupplyFlowSignal(
        combined_streak=1, foreign_streak=1, inst_streak=0,
        combined_net_latest=None, accelerating=None, qualifies=False,
    )
    assert supply_flow_vote(sig) is None


# === short_interest_vote ===

def test_short_vote_cover_tags_no_family_score():
    sig = ShortSignal(
        current_ratio_pct=6.0, prior_ratio_pct=10.0, rel_change=-0.4,
        cover_drop=0.4, cover_meets=True, surge_risk=False, latest_balance_qty=600.0,
    )
    v = short_interest_vote(sig)
    assert v is not None
    assert v.engine_name == "short_interest"
    assert TAG_SHORT_COVER in v.votes
    assert TAG_SHORT_SURGE not in v.votes
    assert v.family_scores == {}


def test_short_vote_surge_tag():
    sig = ShortSignal(
        current_ratio_pct=12.0, prior_ratio_pct=8.0, rel_change=0.5,
        cover_drop=-0.5, cover_meets=False, surge_risk=True, latest_balance_qty=1200.0,
    )
    v = short_interest_vote(sig)
    assert v.votes == [TAG_SHORT_SURGE]


def test_short_vote_no_signal_returns_none():
    sig = ShortSignal(
        current_ratio_pct=None, prior_ratio_pct=None, rel_change=None,
        cover_drop=None, cover_meets=False, surge_risk=False, latest_balance_qty=None,
    )
    assert short_interest_vote(sig) is None


# === enrich_supply_short (seam) ===

class _FakeSupply:
    def __init__(self, flows):
        self._flows = flows

    def get_investor_flows(self, symbol, trading_date):
        return self._flows


class _FakeShort:
    def __init__(self, days):
        self._days = days

    def get_short_balances(self, symbol, trading_date):
        return self._days


def test_enrich_no_providers_is_empty():
    """provider 미주입 → 빈(data-honest, 신호 omit)."""
    assert enrich_supply_short("005930", "2026-06-01") == []


def test_enrich_supply_provider_yields_streak_tag():
    flows = [
        InvestorFlowDay(date="20260529", foreign_net=100.0, inst_net=100.0),
        InvestorFlowDay(date="20260530", foreign_net=100.0, inst_net=100.0),
        InvestorFlowDay(date="20260601", foreign_net=100.0, inst_net=100.0),
    ]
    votes = enrich_supply_short(
        "005930", "2026-06-01", supply_provider=_FakeSupply(flows),
    )
    assert len(votes) == 1
    assert TAG_SUPPLY_STREAK in votes[0].votes


def test_enrich_both_providers_combine():
    flows = [
        InvestorFlowDay(date="20260529", foreign_net=100.0, inst_net=100.0),
        InvestorFlowDay(date="20260530", foreign_net=100.0, inst_net=100.0),
        InvestorFlowDay(date="20260601", foreign_net=100.0, inst_net=100.0),
    ]
    days = [
        ShortBalanceDay(date="20260529", short_ratio_pct=10.0, balance_qty=1000.0),
        ShortBalanceDay(date="20260601", short_ratio_pct=6.0, balance_qty=600.0),
    ]
    votes = enrich_supply_short(
        "005930", "2026-06-01",
        supply_provider=_FakeSupply(flows), short_provider=_FakeShort(days),
    )
    engines = {v.engine_name for v in votes}
    assert engines == {"supply_flow", "short_interest"}


def test_enrich_weak_signal_omits_vote():
    """streak 짧음 → supply vote 없음(provider 있어도 신호 없으면 omit)."""
    flows = [InvestorFlowDay(date="20260601", foreign_net=-50.0, inst_net=100.0)]  # 외인 매도
    votes = enrich_supply_short(
        "005930", "2026-06-01", supply_provider=_FakeSupply(flows),
    )
    assert votes == []


# === intraday_vote / enrich_intraday (SCAN-6 슬라이스4) ===

from datetime import datetime as _dt  # noqa: E402
from zoneinfo import ZoneInfo as _ZI  # noqa: E402

from stockbot.markets.kr.feed.kis_minute_records import MinuteBar  # noqa: E402
from stockbot.strategies.signals.enrich import (  # noqa: E402
    TAG_INTRADAY_ABOVE_VWAP,
    TAG_INTRADAY_ORB_BREAKOUT,
    TAG_INTRADAY_VWAP_RECLAIM,
    enrich_intraday,
    intraday_measurement_vote,
    intraday_vote,
)
from stockbot.strategies.signals.enrich.intraday import (  # noqa: E402
    TAG_INTRADAY_MOMENTUM_CHASE,
    TAG_INTRADAY_ORB_RANGE,
    TAG_INTRADAY_PULLBACK_RETEST,
)

_KST = _ZI("Asia/Seoul")


def _mb(hh, mm, close, *, vol=1000.0, open_=None, high=None, low=None):
    o = open_ if open_ is not None else close
    hi = high if high is not None else max(o, close)
    lo = low if low is not None else min(o, close)
    return MinuteBar(timestamp=_dt(2026, 6, 4, hh, mm, tzinfo=_KST),
                     open=o, high=hi, low=lo, close=close, volume=vol)


def _orb_breakout_bars():
    """is_orb=True 시나리오(슬라이스3 검증 형상): 대량거래 opening + breakout + surge + turnover."""
    bars = [_mb(9, i, 100.0, high=101.0, low=99.0, vol=2_000_000.0) for i in range(15)]
    for i in range(14):
        bars.append(_mb(9, 15 + i, 100.5, vol=2_000_000.0))
    bars.append(_mb(9, 30, 102.0, high=102.0, vol=6_000_000.0))
    return bars


def test_intraday_vote_orb_breakout_tag_no_family_score():
    v = intraday_vote(_orb_breakout_bars())
    assert v is not None
    assert v.engine_name == "intraday_signals"
    assert TAG_INTRADAY_ORB_BREAKOUT in v.votes
    assert v.family_scores == {}          # 랭킹 무영향
    assert v.activation_conditions == []  # activation 미영향
    # S01 Q0(2026-07-03): 5분 레인지 유효+자격 시 RANGE 태그(INTRADAY_ORB 부여 재구성 트리거) + orb 레벨 emit.
    # S05(2026-07-05): 이 형상은 above_vwap ∧ 세션 신고가 근접이라 MOMENTUM_CHASE 태그도 co-emit(배타 아님).
    # SL1b(2026-07-11): 어댑터 allowed_playbooks stamp 폐기 — 부여는 랭커가 이 태그들에서 매트릭스 재구성.
    assert TAG_INTRADAY_ORB_RANGE in v.votes         # INTRADAY_ORB 부여 트리거
    assert TAG_INTRADAY_MOMENTUM_CHASE in v.votes     # INTRADAY_MOMENTUM_CHASE 부여 트리거
    assert v.allowed_playbooks == []                  # 어댑터 stamp 폐기(부여는 votes 태그로 랭커 재구성)
    assert v.key_levels["orb_high"] > v.key_levels["orb_low"] > 0
    assert "orb_high_15m" in v.key_levels  # 15m = 측정 레벨 병행 스탬프


def test_intraday_vote_vwap_reclaim_precedes_above():
    """장중 vwap 아래로 갔다가 회복 → RECLAIM 태그(above보다 우선, 둘 중 하나만)."""
    bars = [_mb(9, i, 100.0, high=100.0, low=100.0) for i in range(5)]
    bars.append(_mb(9, 10, 95.0, high=100.0, low=90.0))   # dip below vwap
    bars.append(_mb(9, 30, 108.0, high=108.0, low=100.0))  # recover above
    v = intraday_vote(bars)
    assert v is not None
    assert TAG_INTRADAY_VWAP_RECLAIM in v.votes  # SL1b: 이 태그가 INTRADAY_VWAP_RECLAIM 부여를 재구성
    assert TAG_INTRADAY_ABOVE_VWAP not in v.votes


def test_intraday_vote_above_vwap_only():
    bars = [_mb(9, i, 100.0, high=100.0, low=100.0) for i in range(10)]
    bars.append(_mb(9, 30, 105.0, high=105.0, low=100.0))  # above, never dipped below
    v = intraday_vote(bars)
    assert v is not None
    assert TAG_INTRADAY_ABOVE_VWAP in v.votes
    # above-only(리클레임 아님)는 셋업이 아니므로 부여 트리거 태그 미emit(대칭 가드·SL1b: allowed_playbooks stamp 폐기).
    assert TAG_INTRADAY_VWAP_RECLAIM not in v.votes


def test_intraday_vote_below_vwap_no_orb_returns_none():
    """positive 신호 없음(아래·돌파없음) → None(omit, data-honest)."""
    bars = [_mb(9, i, 100.0, high=100.0, low=100.0) for i in range(10)]
    bars.append(_mb(9, 30, 90.0, high=100.0, low=90.0))  # below vwap, no orb
    assert intraday_vote(bars) is None


def test_intraday_vote_no_raw_factors_after_split():
    """S1 raw-vote 분리: intraday_vote는 votes만(raw_factors 빈) — raw는 measurement vote가 담당."""
    v = intraday_vote(_orb_breakout_bars())
    assert v is not None
    assert v.raw_factors == {}                   # raw는 vote 생성과 분리(편향 차단)
    assert TAG_INTRADAY_ORB_BREAKOUT in v.votes  # votes 동작 불변


def test_first5m_volume_sums_opening_five_minutes():
    """S01-Q3: 첫5분([09:00,09:05)) 거래량 합. _orb_breakout_bars = 09:00~09:04 5봉 x 2e6 = 1e7."""
    from stockbot.strategies.signals.enrich.intraday import _first5m_volume
    from stockbot.strategies.signals.specialists.intraday_signals import IntradayParams

    assert _first5m_volume(_orb_breakout_bars(), IntradayParams()) == 5 * 2_000_000.0


def test_first5m_volume_none_when_no_opening_bars():
    """S01-Q3: 첫5분 봉 부재(09:05 이후만) → None(honest·날조 금지)."""
    from stockbot.strategies.signals.enrich.intraday import _first5m_volume
    from stockbot.strategies.signals.specialists.intraday_signals import IntradayParams

    late = [_mb(10, i, 100.0, vol=1000.0) for i in range(5)]  # 10:00~ = 첫5분 밖
    assert _first5m_volume(late, IntradayParams()) is None


def test_measurement_vote_carries_vol_5m():
    """S01-Q3: measurement vote raw_factors 에 vol_5m 수집(orchestrator first5m 원장 입력)."""
    mv = intraday_measurement_vote(_orb_breakout_bars())
    assert mv is not None
    assert mv.raw_factors["vol_5m"] == 5 * 2_000_000.0


def test_intraday_measurement_vote_collects_raw():
    """S1: measurement vote가 vwap_dev_pct·orb_vol_ratio·buy_strength_pct raw를 votes=[]로 수집."""
    mv = intraday_measurement_vote(_orb_breakout_bars())
    assert mv is not None
    assert mv.votes == []                        # 측정 전용·랭킹 무기여
    assert mv.family_scores == {}
    assert isinstance(mv.raw_factors["vwap_dev_pct"], float)
    assert "orb_vol_ratio" in mv.raw_factors


def test_intraday_measurement_vote_below_vwap_still_emits_raw():
    """S1 편향 차단(Codex MAJOR): below-vwap(intraday_vote None)이어도 measurement vote가 raw 수집."""
    bars = [_mb(9, i, 100.0, high=100.0, low=100.0) for i in range(10)]
    bars.append(_mb(9, 30, 90.0, high=100.0, low=90.0))  # below vwap·no orb → intraday_vote None
    assert intraday_vote(bars) is None                    # positive tag 없음(랭킹 신호 X)
    mv = intraday_measurement_vote(bars)
    assert mv is not None                                 # 그래도 raw 수집(selection-conditioned 편향 차단)
    assert mv.raw_factors["vwap_dev_pct"] < 0             # below = 음수 dev(snapshot서 누락 안 됨)


# === 배선② 슬라이스1: 판정의 기저 관찰 승격 (additive·거동 불변) ===

def test_measurement_vote_promotes_orb5_position_raw():
    """P1: 5분 오프닝 레인지 하단 대비 last_close 위치%를 측정 raw로 승격(판정 임계 재적용 없이 순수 관찰).
    _orb_breakout_bars: 5분 레인지 [09:00,09:05) high=101/low=99, last_close(09:30)=102 →
    (102-99)/99*100 = 3.0303...%. 판정(range_low<=last_close<=range_high x 1.035)이 쓰던 원시 위치."""
    mv = intraday_measurement_vote(_orb_breakout_bars())
    assert mv is not None
    assert mv.raw_factors["orb5_pos_pct"] == (102.0 - 99.0) / 99.0 * 100.0


def test_measurement_vote_promotes_session_high_offset_raw():
    """P3: 세션 고가로부터 last_close 이격%를 측정 raw로 승격(near_high 판정의 원시 근접 관찰).
    _orb_breakout_bars: session_high=102(09:30 봉 high), last_close=102 → 이격 0.0%(신고가)."""
    mv = intraday_measurement_vote(_orb_breakout_bars())
    assert mv is not None
    assert mv.raw_factors["session_high_offset_pct"] == 0.0


def test_measurement_vote_session_high_offset_nonzero_when_pulled_back():
    """P3: 고가에서 물러난 형상 → 이격% > 0(순수 관찰·자격 임계 무관). 09:20 high=110,
    last_close(09:30)=100 → (110-100)/110*100 = 9.0909...%(near_high 밴드 1% 밖이어도 관찰은 수집)."""
    bars = [_mb(9, i, 100.0, high=100.0, low=100.0) for i in range(10)]
    bars.append(_mb(9, 20, 110.0, high=110.0, low=100.0))  # session high spike
    bars.append(_mb(9, 30, 100.0, high=100.0, low=100.0))  # pulled back off high
    mv = intraday_measurement_vote(bars)
    assert mv is not None
    assert mv.raw_factors["session_high_offset_pct"] == (110.0 - 100.0) / 110.0 * 100.0


def test_measurement_vote_orb5_pos_honest_none_when_no_range():
    """P1: 5분 레인지 미형성(09:05 이후 봉만) → orb5_pos_pct omit(honest·날조 금지)."""
    late = [_mb(10, i, 100.0, high=101.0, low=99.0) for i in range(20)]
    mv = intraday_measurement_vote(late)
    if mv is not None:  # 다른 raw(vwap_dev_pct 등)로 vote 자체는 생성될 수 있음
        assert "orb5_pos_pct" not in mv.raw_factors  # 5분 레인지 부재 → 스탬프 없음


def test_measurement_vote_promotion_does_not_change_verdict_emit():
    """거동 불변: 관찰 승격이 intraday_vote 판정(votes/allowed_playbooks/key_levels)에 무영향.
    measurement raw 추가는 votes=[] 채널이라 판정 emit 과 구조적으로 분리 — 판정 결과가 스탬프
    존재 여부와 독립임을 박제(additive-only 계약)."""
    bars = _orb_breakout_bars()
    verdict = intraday_vote(bars)
    assert verdict is not None
    # 판정 emit 은 배선① 병합 시점의 canonical 형상과 동일(스탬프 추가와 무관).
    assert verdict.votes == [
        TAG_INTRADAY_ORB_RANGE,
        TAG_INTRADAY_ORB_BREAKOUT,
        TAG_INTRADAY_ABOVE_VWAP,
        TAG_INTRADAY_MOMENTUM_CHASE,
    ]
    assert verdict.allowed_playbooks == []  # SL1b: 어댑터 stamp 폐기(부여는 votes 태그로 랭커 재구성)
    assert verdict.raw_factors == {}  # 판정 vote 는 여전히 raw 무수집(measurement 로 분리)
    # 승격된 관찰은 별도 measurement vote 에만 존재.
    mv = intraday_measurement_vote(bars)
    assert mv is not None
    assert "orb5_pos_pct" in mv.raw_factors
    assert "session_high_offset_pct" in mv.raw_factors


class _FakeIntradayProvider:
    name = "fake_intraday"
    capabilities = frozenset({"minute_bars"})

    def __init__(self, bars_by_symbol):
        self._b = bars_by_symbol

    def get_intraday_bars(self, symbol):
        return self._b.get(symbol)


def test_enrich_intraday_attaches_tag():
    prov = _FakeIntradayProvider({"005930": _orb_breakout_bars()})
    votes = enrich_intraday("005930", intraday_provider=prov)
    engines = {v.engine_name for v in votes}
    assert "intraday_signals" in engines       # ORB/VWAP tag vote(랭킹 신호)
    assert "intraday_measurement" in engines    # S1 raw measurement vote(votes=[]·편향 차단)
    sig_vote = next(v for v in votes if v.engine_name == "intraday_signals")
    assert TAG_INTRADAY_ORB_BREAKOUT in sig_vote.votes
    meas = next(v for v in votes if v.engine_name == "intraday_measurement")
    assert meas.votes == [] and meas.raw_factors  # 측정 전용·raw 수집됨


def test_enrich_intraday_no_provider_omits():
    assert enrich_intraday("005930", intraday_provider=None) == []


def test_enrich_intraday_none_bars_omits():
    prov = _FakeIntradayProvider({})  # symbol absent → None
    assert enrich_intraday("005930", intraday_provider=prov) == []


def test_enrich_intraday_empty_bars_omits():
    prov = _FakeIntradayProvider({"005930": []})
    assert enrich_intraday("005930", intraday_provider=prov) == []


# ── Provider Protocol @runtime_checkable 가드 (2026-06-14 AST 데코레이터 누락 버그 회귀방지) ──
# signal_enrichment god-file→패키지 분할 시 ast.get_source_segment가 @runtime_checkable를
# 드롭했던 잠복버그(isinstance 미사용이라 기존 테스트 미적발). 모든 Provider가 runtime-checkable임을 고정.
import pytest as _pytest  # noqa: E402

from stockbot.strategies.signals.enrich import (  # noqa: E402
    BrokerFlowProvider,
    CreditBalanceProvider,
    DisclosureProvider,
    DynamicMomentumProvider,
    ForeignMemberProvider,
    FundamentalsProvider,
    IntradayBarsProvider,
    MarketBreadthProvider,
    NewsVelocityProvider,
    OrderBookProvider,
    ResidualMomentumProvider,
    RsRatingProvider,
    SectorRsProvider,
    ShortInterestProvider,
    SupplyFlowProvider,
)


@_pytest.mark.parametrize("proto", [
    SupplyFlowProvider, ShortInterestProvider, NewsVelocityProvider, IntradayBarsProvider,
    SectorRsProvider, FundamentalsProvider, DisclosureProvider, RsRatingProvider,
    OrderBookProvider, CreditBalanceProvider, BrokerFlowProvider, ForeignMemberProvider,
    ResidualMomentumProvider, DynamicMomentumProvider, MarketBreadthProvider,
])
def test_provider_protocols_are_runtime_checkable(proto):
    # @runtime_checkable이 살아있으면 isinstance가 TypeError 없이 동작한다(빈 객체는 False).
    assert isinstance(object(), proto) is False


# ----------------------------------------------------------------- S01 Q0: ORB 자격 게이트 분기
def test_orb_playbook_not_granted_when_broken_below_range():
    # 마지막 연속체결가 < 레인지 하단 → 셋업 사망: 레벨은 스탬프(측정), 진입권한/RANGE 태그는 미부여.
    bars = [_mb(9, i, 100.0, high=101.0, low=99.0, vol=2_000_000.0) for i in range(15)]
    bars.append(_mb(9, 30, 95.0, high=100.0, low=95.0, vol=2_000_000.0))  # 하향 이탈
    v = intraday_vote(bars)
    assert v is not None
    assert TAG_INTRADAY_ORB_RANGE not in v.votes  # SL1b: RANGE 태그 미emit → 랭커가 INTRADAY_ORB 미부여
    assert v.key_levels["orb_high"] > 0  # 레벨 자체는 측정용으로 스탬프


def test_orb_playbook_not_granted_when_overextended():
    # 마지막가 > 상단 x 1.035 → 과확장(watcher 도 진입 안 함): 진입권한 미부여.
    bars = [_mb(9, i, 100.0, high=101.0, low=99.0, vol=2_000_000.0) for i in range(15)]
    bars.append(_mb(9, 30, 110.0, high=110.0, vol=6_000_000.0))  # +8.9% 과확장
    v = intraday_vote(bars)
    assert v is not None
    assert TAG_INTRADAY_ORB_RANGE not in v.votes  # SL1b: 과확장 → RANGE 태그 미emit → INTRADAY_ORB 미부여


def test_orb_5m_and_15m_ranges_are_distinct_levels():
    # 09:00~04 고가 103 > 09:05~14 고가 101 → 5m 상단(103) != 15m 상단(103? no)…
    # 5m 창(09:00-09:05) 고가 103, 15m 창(09:00-09:15) 고가 = max(103, 101)=103 이면 동일해지므로
    # 15m 창 후반에 더 높은 고가 105 를 넣어 분리 검증.
    bars = [_mb(9, i, 102.0, high=103.0, low=99.0, vol=2_000_000.0) for i in range(5)]
    bars += [_mb(9, 5 + i, 104.0, high=105.0, low=101.0, vol=2_000_000.0) for i in range(10)]
    bars.append(_mb(9, 20, 104.5, vol=2_000_000.0))
    v = intraday_vote(bars)
    assert v is not None
    assert v.key_levels["orb_high"] == 103.0       # 5m = 트리거 SSOT
    assert v.key_levels["orb_high_15m"] == 105.0   # 15m = 측정 레벨
    assert v.key_levels["orb_low"] == 99.0 and v.key_levels["orb_low_15m"] == 99.0


def test_intraday_vote_reclaim_stamps_kl_vwap():
    """S02(2026-07-05): 리클레임 승격 시 key_levels["vwap"] stamp — stop_source="vwap" 생산자.
    비승격(above-only)은 무접촉(byte-additive 대칭)."""
    bars = [_mb(9, i, 100.0, high=100.0, low=100.0) for i in range(5)]
    bars.append(_mb(9, 10, 95.0, high=100.0, low=90.0))
    bars.append(_mb(9, 30, 108.0, high=108.0, low=100.0))
    v = intraday_vote(bars)
    assert v is not None and TAG_INTRADAY_VWAP_RECLAIM in v.votes  # SL1b: 부여는 이 태그로 재구성
    assert "vwap" in v.key_levels
    from stockbot.strategies.signals.specialists.intraday_signals import compute_vwap
    expected = compute_vwap(bars)
    assert expected is not None and v.key_levels["vwap"] == expected.vwap_price  # 값 동등 핀(검수 MINOR-2)

    above_only = [_mb(9, i, 100.0, high=100.0, low=100.0) for i in range(10)]
    above_only.append(_mb(9, 30, 105.0, high=105.0, low=100.0))
    v2 = intraday_vote(above_only)
    assert v2 is not None and "vwap" not in v2.key_levels


# ----------------------------------------------------------------- S05: 모멘텀 추격 진입권한 자격
def test_intraday_vote_momentum_chase_qualifies_near_session_high():
    # above_vwap ∧ 마지막 종가가 세션 신고가 근접(밴드 1% 이내) → INTRADAY_MOMENTUM_CHASE 진입권한 승격.
    bars = [_mb(9, i, 100.0, high=100.0, low=100.0) for i in range(10)]
    bars.append(_mb(9, 30, 110.0, high=110.0, low=100.0))  # 신고가·above vwap·종가=고가
    v = intraday_vote(bars)
    assert v is not None
    assert TAG_INTRADAY_MOMENTUM_CHASE in v.votes  # SL1b: 이 태그가 INTRADAY_MOMENTUM_CHASE 부여를 재구성


def test_intraday_vote_momentum_chase_not_granted_far_from_high():
    # above_vwap 이나 마지막 종가가 세션 신고가에서 밴드 밖(>1% 아래) → 추격 셋업 아님·진입권한 미승격(대칭).
    bars = [_mb(9, i, 100.0, high=100.0, low=100.0) for i in range(10)]
    bars.append(_mb(9, 20, 105.0, high=112.0, low=104.0))  # 세션 고가 112, 종가 105 (>1% 아래)
    v = intraday_vote(bars)
    assert v is not None
    assert TAG_INTRADAY_ABOVE_VWAP in v.votes  # above_vwap 은 성립(자격 게이트만 미충족)
    assert TAG_INTRADAY_MOMENTUM_CHASE not in v.votes  # SL1b: 태그 미emit → INTRADAY_MOMENTUM_CHASE 미부여


# --------------------------------------------------- S03d: 눌림 리테스트 진입권한 자격 (분기표 = plan §2)
def test_intraday_vote_pullback_retest_qualifies_near_vwap_off_high():
    """분기표 #2: above_vwap ∧ 비근접고가 ∧ 비리클레임 ∧ VWAP 근접(dev ≤ 2%) → RETEST 승격."""
    bars = [_mb(9, i, 100.0, high=100.0, low=100.0) for i in range(10)]
    bars.append(_mb(9, 20, 110.0, high=110.0, low=100.0))   # 오전 drive — 세션 고가 110
    bars.append(_mb(9, 40, 101.5, high=102.0, low=100.5))   # VWAP 근접까지 되돌림·고가 밴드 밖
    v = intraday_vote(bars)
    assert v is not None
    assert TAG_INTRADAY_PULLBACK_RETEST in v.votes  # SL1b: 이 태그가 INTRADAY_PULLBACK_RETEST 부여를 재구성
    assert TAG_INTRADAY_MOMENTUM_CHASE not in v.votes  # 상호배타(구조적)
    assert v.key_levels["support"] > 0


def test_intraday_vote_pullback_retest_excluded_when_near_high():
    """분기표 #1: 신고가 근접(chase 밴드 내)이면 VWAP 근접이어도 RETEST 아님 — CHASE 가 소유."""
    bars = [_mb(9, i, 100.0, high=100.0, low=100.0) for i in range(10)]
    bars.append(_mb(9, 20, 100.5, high=100.5, low=100.0))  # 신고가 100.5·종가=고가·dev ~0.5% ≤ 2%
    v = intraday_vote(bars)
    assert v is not None
    assert TAG_INTRADAY_MOMENTUM_CHASE in v.votes  # CHASE 가 소유(SL1b: 부여는 태그로 재구성)
    assert TAG_INTRADAY_PULLBACK_RETEST not in v.votes


def test_intraday_vote_pullback_retest_excluded_when_reclaimed():
    """분기표 #4: VWAP 붕괴 이력(reclaimed) 형상은 S02 소유 — VWAP 근접·비근접고가여도 RETEST 금지
    (cohort 귀속 오염 방지)."""
    bars = [_mb(9, i, 100.0, high=100.0, low=100.0) for i in range(5)]
    bars.append(_mb(9, 10, 95.0, high=100.0, low=90.0))     # VWAP 아래 종가(붕괴)
    bars.append(_mb(9, 20, 103.0, high=103.5, low=95.0))    # 회복(세션 고가 103.5)
    bars.append(_mb(9, 40, 100.8, high=101.2, low=100.2))   # VWAP 근접·고가 밴드 밖
    v = intraday_vote(bars)
    assert v is not None
    assert TAG_INTRADAY_VWAP_RECLAIM in v.votes  # 리클레임 형상 = S02 소유(SL1b: 부여는 태그로 재구성)
    assert TAG_INTRADAY_PULLBACK_RETEST not in v.votes


def test_intraday_vote_pullback_retest_excluded_mid_zone():
    """분기표 #3: above_vwap·고가 밴드 밖이나 VWAP 근접 미달(dev > 2%) = 눌림 미완 — ABOVE 태그만."""
    bars = [_mb(9, i, 100.0, high=100.0, low=100.0) for i in range(10)]
    bars.append(_mb(9, 20, 105.0, high=112.0, low=104.0))  # dev ≈ +4.3% > 2%
    v = intraday_vote(bars)
    assert v is not None
    assert TAG_INTRADAY_ABOVE_VWAP in v.votes
    assert TAG_INTRADAY_PULLBACK_RETEST not in v.votes  # 눌림 미완 → 부여 트리거 미emit
