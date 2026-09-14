"""market_regime (flow/03 2단계 ①) — index trend_state 분류 + 신규 지표(SMA/ADX/Donchian)."""

from __future__ import annotations

import datetime
import math

import pytest

from stockbot.market_data.market_regime import (
    KrFlowMetrics,
    TrendMetrics,
    VolMetrics,
    _adx,
    _donchian_pos,
    _percentile_rank,
    _realized_vol,
    _sma,
    compute_kr_flow_state,
    compute_trend_state,
    compute_volatility_state,
)
from stockbot.shared.contracts.daily_bar import DailyBar


def _date(i: int) -> str:
    return (datetime.date(2024, 1, 1) + datetime.timedelta(days=i)).strftime("%Y%m%d")


def _bars(start: float, step: float, n: int, *, atr_pct: float = 0.008) -> list[DailyBar]:
    """선형 추세 합성봉: step>0 상승·<0 하락·=0 횡보. high/low = open/close ± atr_pct."""
    bars = []
    p = start
    for i in range(n):
        o = p
        c = p + step
        hi = max(o, c) * (1 + atr_pct)
        lo = min(o, c) * (1 - atr_pct)
        bars.append(DailyBar(date=_date(i), open=o, high=hi, low=lo, close=c, volume=1_000_000.0))
        p = c
    return bars


def test_uptrend_is_bull():
    res = compute_trend_state(_bars(1000.0, 2.0, 300))
    assert res is not None
    state, m = res
    assert state == "bull"
    assert m.vote >= 3
    assert m.adx_14 is not None and m.adx_14 >= 20.0
    assert m.ma200_dist_pct is not None and m.ma200_dist_pct > 0


def test_downtrend_is_bear():
    res = compute_trend_state(_bars(2000.0, -2.0, 300))
    assert res is not None
    state, m = res
    assert state == "bear"
    assert m.vote <= -3
    assert m.adx_14 is not None and m.adx_14 >= 20.0


def test_flat_is_sideways():
    res = compute_trend_state(_bars(1500.0, 0.0, 300))
    assert res is not None
    state, m = res
    assert state == "sideways"
    assert m.vote == 0
    # 무방향 → ADX 약함(추세 강도 낮음)
    assert m.adx_14 is None or m.adx_14 < 20.0


def test_insufficient_bars_none():
    assert compute_trend_state(_bars(1000.0, 2.0, 263)) is None  # < 264


def test_nonfinite_close_none():
    bars = _bars(1000.0, 2.0, 300)
    bars[-1] = DailyBar(date=_date(299), open=1.0, high=1.0, low=1.0, close=math.nan, volume=1e6)
    assert compute_trend_state(bars) is None


def test_corrupt_high_low_none():
    # high < low → 손상 OHLC → None (Codex MAJOR: corrupt를 state로 변환 금지)
    bars = _bars(1000.0, 2.0, 300)
    b = bars[-1]
    bars[-1] = DailyBar(date=b.date, open=b.open, high=b.low * 0.9, low=b.low, close=b.close, volume=b.volume)
    assert compute_trend_state(bars) is None


def test_close_outside_high_low_none():
    bars = _bars(1000.0, 2.0, 300)
    b = bars[-1]
    bars[-1] = DailyBar(date=b.date, open=b.open, high=b.high, low=b.low, close=b.high * 2.0, volume=b.volume)
    assert compute_trend_state(bars) is None


def test_nonfinite_high_none():
    bars = _bars(1000.0, 2.0, 300)
    b = bars[-1]
    bars[-1] = DailyBar(date=b.date, open=b.open, high=math.nan, low=b.low, close=b.close, volume=b.volume)
    assert compute_trend_state(bars) is None


def test_metrics_to_dict_keys():
    _, m = compute_trend_state(_bars(1000.0, 2.0, 300))
    assert set(m.to_dict()) == {
        "ma200_dist_pct", "ma50_200_spread_pct", "ma200_slope_20d_pct",
        "ret_63d_pct", "donchian_60_pos", "adx_14", "vote",
    }
    assert isinstance(m, TrendMetrics)


# ── 지표 단위 테스트 ──────────────────────────────────────────────


def test_sma_basic():
    closes = [float(i) for i in range(1, 11)]  # 1..10
    assert _sma(closes, 5) == pytest.approx(8.0)  # mean(6,7,8,9,10)
    assert _sma(closes, 20) is None  # 부족


def test_donchian_pos_range():
    bars = _bars(1000.0, 5.0, 80)  # 상승 → close 최고 근처
    pos = _donchian_pos(bars, 60)
    assert pos is not None and 0.0 <= pos <= 1.0
    assert pos > 0.66  # 상승추세 끝 = 상단


def test_adx_strong_in_trend_weak_in_range():
    adx_trend = _adx(_bars(1000.0, 3.0, 120), 14)
    adx_flat = _adx(_bars(1500.0, 0.0, 120), 14)
    assert adx_trend is not None and adx_trend >= 20.0  # 단조추세 = 강
    # 횡보는 방향성 약 → ADX 낮음(or None)
    assert adx_flat is None or adx_flat < 20.0


def test_adx_insufficient_none():
    assert _adx(_bars(1000.0, 2.0, 20), 14) is None  # < 2*14+1


# ── volatility_state (slice ②) ──────────────────────────────────────────────


def _vol_bars(n: int, base: float = 1000.0, amp: float = 50.0) -> list[DailyBar]:
    """고변동 합성: close 가 base±amp 번갈아(약 ±5%/day) → 큰 realized vol."""
    bars = []
    for i in range(n):
        c = base + (amp if i % 2 == 0 else -amp)
        o = base
        hi = max(o, c) * 1.01
        lo = min(o, c) * 0.99
        bars.append(DailyBar(date=_date(i), open=o, high=hi, low=lo, close=c, volume=1_000_000.0))
    return bars


def test_low_vol_is_calm():
    # 저변동(거의 일정 상승) + KOSPI history<252 → 절대값 fallback rv20<12 → calm
    res = compute_volatility_state(_bars(1000.0, 0.3, 100, atr_pct=0.002), board="KOSPI")
    assert res is not None
    state, m = res
    assert state == "calm"
    assert m.rv20_annual_pct is not None and m.rv20_annual_pct < 12.0
    assert m.rv20_percentile is None  # history < 252


def test_high_vol_is_panic():
    # 고변동(±5%/day) + KOSPI 절대값 → rv20 >= 35 → panic
    res = compute_volatility_state(_vol_bars(100), board="KOSPI")
    assert res is not None
    state, m = res
    assert state == "panic"
    assert m.rv20_annual_pct is not None and m.rv20_annual_pct >= 35.0


def test_kosdaq_short_history_none():
    # KOSDAQ은 절대값 금지 → history < 252 면 분류 불가 None(honest)
    assert compute_volatility_state(_bars(1000.0, 0.3, 100), board="KOSDAQ") is None


def test_invalid_board_raises():
    with pytest.raises(ValueError):
        compute_volatility_state(_bars(1000.0, 0.3, 100), board="NASDAQ")


def test_vol_insufficient_bars_none():
    assert compute_volatility_state(_bars(1000.0, 0.3, 60), board="KOSPI") is None  # < 61


def test_vol_corrupt_ohlc_none():
    bars = _bars(1000.0, 0.3, 100)
    b = bars[-1]
    bars[-1] = DailyBar(date=b.date, open=b.open, high=b.low * 0.9, low=b.low, close=b.close, volume=b.volume)
    assert compute_volatility_state(bars, board="KOSPI") is None


def test_percentile_rank_unit():
    # mid-rank: [1,2,3,4,5] 에서 3 → (below=2 + at_or_below=3)/(2*5)*100 = 50
    assert _percentile_rank([1.0, 2.0, 3.0, 4.0, 5.0], 3.0) == pytest.approx(50.0)
    assert _percentile_rank([1.0, 2.0, 3.0], 5.0) == pytest.approx(100.0)  # 모두 5 미만
    assert _percentile_rank([], 1.0) is None


def test_realized_vol_unit():
    # 일정 비율 상승 → log-return 일정 → std ~0 → rv ~0
    closes = [1000.0 * (1.001 ** i) for i in range(30)]
    rv = _realized_vol(closes, 20)
    assert rv is not None and rv < 1.0
    assert _realized_vol([1000.0], 20) is None  # 부족


def test_vol_metrics_to_dict_keys():
    _, m = compute_volatility_state(_vol_bars(100), board="KOSPI")
    assert set(m.to_dict()) == {
        "rv20_annual_pct", "rv60_annual_pct", "atr_pct", "rv20_percentile",
        "atr_percentile", "vol_of_vol_z",
    }
    assert isinstance(m, VolMetrics)


def test_constant_series_not_panic():
    # 273봉 완전 상수 → zero-dispersion percentile(변별력 0) → None → 절대값 fallback → calm.
    # (Codex MAJOR: strict `<=` percentile은 상수를 100→panic 으로 오분류했다.)
    bars = [
        DailyBar(date=_date(i), open=1000.0, high=1000.0, low=1000.0, close=1000.0, volume=1e6)
        for i in range(273)
    ]
    res = compute_volatility_state(bars, board="KOSPI")
    assert res is not None
    state, m = res
    assert state != "panic"
    assert state == "calm"  # rv20 = 0 < 12 (절대값)
    assert m.rv20_percentile is None  # zero-dispersion → percentile 미산출


def test_percentile_rank_midrank_ties():
    # 동률 mid-rank: [5,5,5,5] 에서 5 의 percentile = (0 + 4)/(2*4)*100 = 50 (not 100)
    assert _percentile_rank([5.0, 5.0, 5.0, 5.0], 5.0) == pytest.approx(50.0)


# ── kr_flow_state (slice ④) ──────────────────────────────────────────────


def test_kr_flow_accum():
    res = compute_kr_flow_state([0.0] * 19 + [1000.0], [0.0] * 20)
    assert res is not None
    state, m = res
    assert state == "foreign_accum"
    assert m.foreign_net_z20 is not None and m.foreign_net_z20 > 1.0
    assert isinstance(m, KrFlowMetrics)


def test_kr_flow_distrib():
    res = compute_kr_flow_state([0.0] * 19 + [-1000.0], [0.0] * 20)
    assert res is not None and res[0] == "foreign_distrib"


def test_kr_flow_neutral():
    # 마지막값이 분포 평균 근처 → z 작음 → neutral
    foreign = [10.0, -10.0] * 9 + [10.0, 0.0]
    res = compute_kr_flow_state(foreign, [0.0] * 20)
    assert res is not None and res[0] == "neutral"


def test_kr_flow_insufficient_none():
    assert compute_kr_flow_state([1.0] * 19, [1.0] * 19) is None  # < 20


def test_kr_flow_zero_dispersion_none():
    # 전부 동일 → zero-dispersion z None → state None (honest)
    assert compute_kr_flow_state([5.0] * 20, [5.0] * 20) is None


def test_kr_flow_metrics_keys():
    _, m = compute_kr_flow_state([0.0] * 19 + [1000.0], [0.0] * 19 + [500.0])
    assert set(m.to_dict()) == {
        "foreign_net_z20", "inst_net_z20", "foreign_cum5_krw", "foreign_cum20_krw",
    }


def test_kr_flow_param_guards():
    # primitive common 함수 param 검증 (Codex MINOR-2)
    with pytest.raises(ValueError):
        compute_kr_flow_state([0.0] * 20, [0.0] * 20, window=1)
    with pytest.raises(ValueError):
        compute_kr_flow_state([0.0] * 20, [0.0] * 20, z_threshold=float("nan"))


# ── market_posture (다층 국면 — 장기 x 단기, owner 2026-07-19) ─────────────────────────────
class TestMarketPosture:
    def _rally_then_crash(self, crash_pct: float) -> list[DailyBar]:
        """장기 상승 랠리(60→고점) 후 최근 20봉 급락 — trend 앵커는 bull 유지·단기는 down."""
        up = _bars(100.0, 0.8, 280)          # 꾸준한 상승(SMA200 위·vote 강세)
        peak = up[-1].close
        # 최근 20봉: peak → peak*(1+crash_pct/100) 로 선형 급락
        crash = _bars(peak, peak * (crash_pct / 100.0) / 20.0, 20)
        return up + crash

    def test_bull_with_crash_is_correction_in_uptrend(self):
        # posture 는 trend_state 를 입력으로 받는 순수 함수 — 여기선 "bull" 직접 주입(단위 경계).
        # "실제 급락에서 trend 분류기가 bull 을 유지하는" 결합 사례는 실코스피 캐시로 실증
        # (2026-07-19 스모크: trend=bull·posture=correction_in_uptrend·ret20 -19.8%).
        from stockbot.market_data.market_regime import compute_market_posture
        bars = self._rally_then_crash(-18.0)
        pr = compute_market_posture(bars, "bull")
        assert pr is not None
        posture, m = pr
        assert m.short_state == "down" and posture == "correction_in_uptrend"
        assert m.ret_20d_pct is not None and m.ret_20d_pct < -10.0
        assert m.dd_from_high_60d_pct is not None and m.dd_from_high_60d_pct < 0.0

    def test_bull_with_momentum_is_uptrend_run(self):
        from stockbot.market_data.market_regime import compute_market_posture
        bars = _bars(100.0, 1.5, 300)  # 지속 상승 = ret20 > +5%·MA20 위
        pr = compute_market_posture(bars, "bull")
        assert pr is not None and pr[0] == "uptrend_run" and pr[1].short_state == "up"

    def test_bull_flat_is_uptrend_pause(self):
        from stockbot.market_data.market_regime import compute_market_posture
        up = _bars(100.0, 0.8, 280)
        flat = _bars(up[-1].close, 0.0, 20)  # 최근 20봉 횡보
        pr = compute_market_posture(up + flat, "bull")
        assert pr is not None and pr[0] == "uptrend_pause" and pr[1].short_state == "flat"

    def test_bear_down_is_downtrend(self):
        from stockbot.market_data.market_regime import compute_market_posture
        bars = _bars(300.0, -0.8, 300)  # 지속 하락
        pr = compute_market_posture(bars, "bear")
        assert pr is not None and pr[0] == "downtrend"

    def test_trend_none_yields_none(self):
        from stockbot.market_data.market_regime import compute_market_posture
        bars = _bars(100.0, 0.5, 300)
        assert compute_market_posture(bars, None) is None  # 장기 미분류 = 반쪽 라벨 날조 금지

    def test_insufficient_bars_none(self):
        from stockbot.market_data.market_regime import compute_market_posture
        assert compute_market_posture(_bars(100.0, 0.5, 60), "bull") is None


# ── effective_manage_regime (trend x vol 결합 — owner 2026-07-19 승인) ─────────────────────
class TestEffectiveManageRegime:
    def test_branch_table(self):
        from stockbot.market_data.market_regime import effective_manage_regime as f
        # bull + 고변동 = sideways(+여유 중립화·demote-only)
        assert f("bull", "elevated") == "sideways"
        assert f("bull", "panic") == "sideways"
        # bull + 저변동/미산출 = bull 유지(fail-open — 미관측을 페널티로 안 씀)
        assert f("bull", "calm") == "bull"
        assert f("bull", "normal") == "bull"
        assert f("bull", None) == "bull"
        # bear 는 vol 무관 유지(EXIT 민감 - 방향 = 위험 감소 보존)
        for v in ("calm", "normal", "elevated", "panic", None):
            assert f("bear", v) == "bear"
        assert f("sideways", "panic") == "sideways"
        # trend 미분류 = None(반쪽 라벨 금지)
        assert f(None, "panic") is None
        assert f("junk", "panic") is None

    def test_flow_axis_r3(self):
        # R3: bull ∧ foreign_distrib = sideways(+여유 중립화) · accum/neutral/None = 무영향 ·
        # bear/sideways 불변 · vol 과 OR 결합.
        from stockbot.market_data.market_regime import effective_manage_regime as f
        assert f("bull", "calm", "foreign_distrib") == "sideways"
        assert f("bull", None, "foreign_distrib") == "sideways"
        assert f("bull", "calm", "foreign_accum") == "bull"
        assert f("bull", "calm", "neutral") == "bull"
        assert f("bull", "calm", None) == "bull"
        assert f("bear", "calm", "foreign_distrib") == "bear"
        assert f("sideways", "calm", "foreign_distrib") == "sideways"
        assert f("bull", "panic", "foreign_accum") == "sideways"  # vol 축은 여전히 독립 발동

    def test_demote_axes_ssot_coherence(self):
        """O-3: 강등 조건 SSOT = effective_demote_axes — 축 비어있음 ⇔ 무강등이 전 조합에서 성립
        (두 함수가 어긋날 표면 자체가 없음을 기계 확인). 축 라벨 = 표면 투영 계약(vol/flow)."""
        from stockbot.market_data.market_regime import (
            effective_demote_axes as axes,
        )
        from stockbot.market_data.market_regime import (
            effective_manage_regime as f,
        )
        assert axes("bull", "panic") == ("vol",)
        assert axes("bull", "calm", "foreign_distrib") == ("flow",)
        assert axes("bull", "elevated", "foreign_distrib") == ("vol", "flow")
        assert axes("bull", "normal", "neutral") == ()
        assert axes("bear", "panic", "foreign_distrib") == ()   # bull 외 = 강등 개념 없음
        assert axes("sideways", "panic") == ()
        assert axes(None, "panic") == ()
        for t in ("bull", "sideways", "bear", None, "junk"):
            for v in ("calm", "normal", "elevated", "panic", None):
                for fl in ("foreign_accum", "foreign_distrib", "neutral", None):
                    eff = f(t, v, fl)
                    if t == "bull":
                        assert (eff == "sideways") == bool(axes(t, v, fl))
                    else:
                        assert axes(t, v, fl) == ()
