"""빗각(대각) 추세선 producer(L-8·B1) + 어댑터 + TRENDLINE_WAIT 라벨 refine + 시나리오 연결 테스트.

검증(계약 B1):
  ① 상승 추세선(저점 ≥3 터치) 검출 + as-of 투영값 수식 정확성
  ② 터치 2개 = 미검출(honest-ABSENT)
  ③ 관통 과다 = 기각
  ④ tol/lookback 파라미터(env-노출 knob) 반영
  ⑤ look-ahead: 마지막 봉 제외해도 동일 선(slope) — 완료봉만 사용 증명
  ⑥ TRENDLINE_WAIT 발급 조건 + 기존 라벨 회귀 0(가산 refine)
  ⑦ 시나리오 연결(trendline 존이 nearest_support_zone_below 로 자연 소비 → scenario_entry)
  + 어댑터: 등록(CONTEXT)·네임스페이스 키만·NOT_EVALUATED/PRESENT·F1 trade-inert.
"""
from __future__ import annotations

from dataclasses import dataclass

from stockbot.market_data.indicators.daily_indicators import wilder_atr
from stockbot.shared.contracts.candidate_schema import KeyLevels
from stockbot.structure.trendline import (
    TRENDLINE_LEVEL_PRESENT,
    TrendlineParams,
    _best_fit,
    compute_trendlines,
)


@dataclass(frozen=True)
class _Bar:
    date: str
    open: float
    high: float
    low: float
    close: float
    volume: float


def _bar(idx: int, o: float, hi: float, lo: float, c: float, v: float = 100000.0) -> _Bar:
    return _Bar(f"d{idx:05d}", o, hi, lo, c, v)


def _zigzag_support(
    *, slope: float = 2.0, base: float = 100.0, cycles: int = 4, cyc_len: int = 14,
    mid_offset: float = 0.0,
) -> list[_Bar]:
    """확정 swing-low 가 상승 직선 L(i)=base+slope·i 위에 놓이는 zigzag 일봉.

    각 cyc_len 봉 주기 시작(j==0)이 추세선 위 trough(확정 swing-low). ``mid_offset`` 은 두 번째
    trough(idx=cyc_len)를 선에서 벗어나게 해 tol 게이트를 실험(0=완전 collinear)."""
    bars: list[_Bar] = []
    for cyc in range(cycles):
        trough_x = cyc * cyc_len
        for j in range(cyc_len):
            idx = trough_x + j
            line = base + slope * idx
            if j == 0:
                lo = line + (mid_offset if cyc == 1 else 0.0)  # 2번째 trough 만 offset
                bars.append(_bar(idx, lo + 6, lo + 12, lo, lo + 8))
            elif j < cyc_len // 2:      # 상승 leg
                b = line + 6 * j
                bars.append(_bar(idx, b + 5, b + 12, b + 3, b + 8))
            else:                        # 하락 leg(다음 trough 로)
                b = line + 6 * (cyc_len - j)
                bars.append(_bar(idx, b + 7, b + 11, b + 2, b + 6))
    return bars


# --------------------------------------------------------------------------- #
# ① 검출 + as-of 투영 수식
# --------------------------------------------------------------------------- #
def test_ascending_support_detected_projection_exact():
    bars = _zigzag_support(slope=2.0, base=100.0, cycles=4)
    n = len(bars)
    atr = wilder_atr(bars, 14)
    price = bars[-1].close
    res = compute_trendlines(bars, price=price, atr=atr, params=TrendlineParams(touch_tol_atr_mult=0.5))
    assert res is not None and res.support is not None
    fit = res.support_fit
    assert fit is not None
    # 완료봉 swing-low 가 idx 0,14,28,42 에서 L(i)=100+2i → slope=2.0, 최소 3 터치.
    assert abs(fit.slope - 2.0) < 1e-6
    assert fit.touches >= 3
    # as-of 투영: 선의 오늘(x=n) 값 = base + slope·n = 100 + 2·n.
    assert abs(res.support - (100.0 + 2.0 * n)) < 1e-6
    # 지지선은 현재가 아래(방향 게이트).
    assert res.support < price


# --------------------------------------------------------------------------- #
# ② 2 터치 = 미검출
# --------------------------------------------------------------------------- #
def test_two_touches_not_detected():
    bars = _zigzag_support(cycles=2)  # trough 2개(idx 0,14) → 터치 2 < min_touches 3
    atr = wilder_atr(bars, 14)
    res = compute_trendlines(bars, price=bars[-1].close, atr=atr,
                             params=TrendlineParams(touch_tol_atr_mult=0.5))
    assert res is not None       # 평가는 됨(봉/스윙 존재)
    assert res.support is None   # 유효선 없음 = honest-ABSENT(날조 아님)


# --------------------------------------------------------------------------- #
# ③ 관통 과다 = 기각 (_best_fit 화이트박스)
# --------------------------------------------------------------------------- #
def _flat_bars(closes: list[float], *, low_touch_idx: set[int], line: float = 100.0) -> list[_Bar]:
    """수평선(line) 대상: low_touch_idx 봉은 저가=line(터치), 그 외 저가=line-5(비터치)."""
    bars: list[_Bar] = []
    for k, c in enumerate(closes):
        lo = line if k in low_touch_idx else line - 5.0
        hi = max(lo, c) + 5.0
        op = (lo + c) / 2.0
        bars.append(_bar(k, op, hi, lo, c))
    return bars


def test_excess_penetration_rejected():
    pivots = [(0, 100.0), (10, 100.0), (20, 100.0)]  # 수평 지지선 후보(slope 0)
    n = 21
    p = TrendlineParams(touch_tol_atr_mult=0.25, min_touches=3, max_penetration_frac=0.1)
    atr = 4.0  # tol = 1.0

    # 관통 없음(비터치 봉 종가 = 101 > line) → 유효선(수평선 100 < price 200).
    clean = _flat_bars([100.0 if k in {0, 10, 20} else 101.0 for k in range(n)],
                       low_touch_idx={0, 10, 20})
    fit_ok = _best_fit(clean, pivots, side="support", tol=1.0, atr=atr, n=n, price=200.0, p=p)
    assert fit_ok is not None and fit_ok.touches == 3

    # 관통 과다(비터치 봉 대부분 종가 = 93 < line-tol) → 기각.
    pen = _flat_bars([100.0 if k in {0, 10, 20} else 93.0 for k in range(n)],
                     low_touch_idx={0, 10, 20})
    fit_rej = _best_fit(pen, pivots, side="support", tol=1.0, atr=atr, n=n, price=200.0, p=p)
    assert fit_rej is None


# --------------------------------------------------------------------------- #
# ④ tol / lookback 파라미터(env-노출 knob) 반영
# --------------------------------------------------------------------------- #
def test_tol_param_gates_touch_count():
    # 2번째 trough 를 선에서 offset 만큼 벗어나게 → 좁은 tol 은 3번째 터치 놓쳐 기각, 넓은 tol 은 채택.
    bars = _zigzag_support(cycles=3, mid_offset=6.0)
    atr = wilder_atr(bars, 14)
    price = bars[-1].close
    tight = compute_trendlines(bars, price=price, atr=atr,
                               params=TrendlineParams(touch_tol_atr_mult=0.05))
    loose = compute_trendlines(bars, price=price, atr=atr,
                               params=TrendlineParams(touch_tol_atr_mult=2.0))
    assert tight is not None and tight.support is None   # 좁은 tol → 3번째 터치 miss → 미검출
    assert loose is not None and loose.support is not None  # 넓은 tol → 3 터치 → 검출


def test_lookback_param_bounds_window():
    bars = _zigzag_support(cycles=4)  # trough idx 0,14,28,42 (n=56)
    atr = wilder_atr(bars, 14)
    price = bars[-1].close
    full = compute_trendlines(bars, price=price, atr=atr,
                              params=TrendlineParams(touch_tol_atr_mult=0.5, lookback_bars=120))
    tiny = compute_trendlines(bars, price=price, atr=atr,
                              params=TrendlineParams(touch_tol_atr_mult=0.5, lookback_bars=20))
    assert full is not None and full.support is not None   # 전 윈도우 → 4 trough 검출
    assert tiny is not None and tiny.support is None        # 20봉 창 → 1 trough 만 → 미검출


# --------------------------------------------------------------------------- #
# ⑤ look-ahead: 마지막 봉 제외해도 동일 선(slope)
# --------------------------------------------------------------------------- #
def test_lookahead_safe_line_stable_dropping_last_bar():
    bars = _zigzag_support(cycles=4)
    atr = wilder_atr(bars, 14)
    price = bars[-1].close
    p = TrendlineParams(touch_tol_atr_mult=0.5)
    full = compute_trendlines(bars, price=price, atr=atr, params=p)
    dropped = compute_trendlines(bars[:-1], price=bars[-2].close, atr=wilder_atr(bars[:-1], 14), params=p)
    assert full is not None and full.support_fit is not None
    assert dropped is not None and dropped.support_fit is not None
    # 같은 완료봉 피벗 → 같은 직선(slope 동일). 마지막(형성 중) 봉은 선 정의에 무영향.
    assert abs(full.support_fit.slope - dropped.support_fit.slope) < 1e-6
    # 투영값 차이 = slope·1(as-of 가 한 봉 뒤로 = 완료봉만 기하 연장). 미래 데이터 미참조 증명.
    assert abs((full.support - dropped.support) - full.support_fit.slope) < 1e-6


# --------------------------------------------------------------------------- #
# honest-None 게이트
# --------------------------------------------------------------------------- #
def test_none_on_bad_inputs():
    bars = _zigzag_support(cycles=4)
    atr = wilder_atr(bars, 14)
    assert compute_trendlines(bars, price=-1.0, atr=atr) is None       # price 비유효
    assert compute_trendlines(bars, price=bars[-1].close, atr=0.0) is None  # atr 비유효
    assert compute_trendlines(bars[:5], price=bars[4].close, atr=atr) is None  # 봉수 < min_bars


def test_params_reject_invalid():
    import pytest
    for kw in ({"touch_tol_atr_mult": 0.0}, {"lookback_bars": 0}, {"min_touches": 1},
               {"max_penetration_frac": 1.5}):
        with pytest.raises(ValueError):
            TrendlineParams(**kw)


# --------------------------------------------------------------------------- #
# 어댑터 (registry / namespaced / NOT_EVALUATED / F1)
# --------------------------------------------------------------------------- #
def _classified_from(bars: list[_Bar] | None):
    from stockbot.shared.contracts.scanner_models import BarData, ClassifiedCandidate, ScoutResult
    last = bars[-1] if bars else None
    bd = BarData(
        symbol="X", trading_date="2026-06-01",
        open=last.open if last else 100.0, high=last.high if last else 101.0,
        low=last.low if last else 99.0, close=last.close if last else 100.0,
        volume=1000, market_cap_krw=2e11, avg_volume_20=1000.0, atr_14=2.0, rvol=8.0,
    )
    scout = ScoutResult(symbol="X", bar=bd, scout_score=50.0, rvol_score=50.0,
                        level_proximity_score=50.0)
    return ClassifiedCandidate(
        scout=scout, candidate_types=["SWING_PULLBACK"],
        completed_daily_history=tuple(bars) if bars else None,
    )


def test_adapter_registered_context():
    from stockbot.strategies.engine_registry import EngineRole, get_engine_spec
    spec = get_engine_spec("trendline_levels_engine")
    assert spec is not None
    assert spec.role is EngineRole.CONTEXT
    assert spec.emits_playbooks == ()


def test_adapter_not_evaluated_without_history():
    from stockbot.strategies.signals.route.specialist_runner import run_specialist
    vote = run_specialist("trendline_levels_engine", _classified_from(None))
    assert vote.key_levels == {}
    assert vote.votes and "NOT_EVALUATED" in vote.votes[0]
    assert vote.family_scores == {}


def test_adapter_emits_only_namespaced_and_present_tag():
    from stockbot.strategies.signals.route.specialist_runner import run_specialist
    bars = _zigzag_support(cycles=4)
    vote = run_specialist("trendline_levels_engine", _classified_from(bars))
    assert vote.engine_name == "trendline_levels_engine"
    assert vote.family_scores == {}
    assert vote.allowed_playbooks == []
    for k in vote.key_levels:
        assert k in {"trendline_support", "trendline_resistance"}, k
        assert vote.key_levels[k] > 0
    # F1 trade-inert: plain support/resistance 절대 미방출.
    assert "support" not in vote.key_levels
    assert "resistance" not in vote.key_levels
    assert len(vote.votes) == 1
    if vote.key_levels:
        assert vote.votes[0] == TRENDLINE_LEVEL_PRESENT


# --------------------------------------------------------------------------- #
# ⑥ TRENDLINE_WAIT 라벨 refine (가산·회귀 0)
# --------------------------------------------------------------------------- #
def test_label_refine_issues_when_trendline_is_nearest_support():
    from stockbot.strategies.labels import EntryStrategyLabel
    from stockbot.strategies.ranking.candidate_ranker import _refine_entry_strategy_trendline
    SW = EntryStrategyLabel.SUPPORT_WAIT.value
    TW = EntryStrategyLabel.TRENDLINE_WAIT.value

    # trendline 이 유일/최근접 지지 → SUPPORT_WAIT 를 TRENDLINE_WAIT 로 정밀화.
    assert _refine_entry_strategy_trendline(SW, {"trendline_support": 9500.0}, 10000.0) == TW
    # base None(gap-fill) 도 발급.
    assert _refine_entry_strategy_trendline(None, {"trendline_support": 9500.0}, 10000.0) == TW
    # trendline 이 최근접(최고 지지) → 발급.
    assert _refine_entry_strategy_trendline(
        SW, {"trendline_support": 9500.0, "support": 9000.0}, 10000.0) == TW


def test_label_refine_conservative_no_regression():
    from stockbot.strategies.labels import EntryStrategyLabel
    from stockbot.strategies.ranking.candidate_ranker import _refine_entry_strategy_trendline
    SW = EntryStrategyLabel.SUPPORT_WAIT.value
    BW = EntryStrategyLabel.BREAKOUT_WAIT.value

    # trendline 없음 → 무변경(기존 후보 byte-identical).
    assert _refine_entry_strategy_trendline(SW, {"support": 9000.0}, 10000.0) == SW
    assert _refine_entry_strategy_trendline(BW, {}, 10000.0) == BW
    # 수평 지지가 더 가까움(9800 > trendline 9500) → operative 지지 아님 → SUPPORT_WAIT 유지.
    assert _refine_entry_strategy_trendline(
        SW, {"trendline_support": 9500.0, "support": 9800.0}, 10000.0) == SW
    # 다른 자세(BREAKOUT) 는 trendline 있어도 절대 flip 금지.
    assert _refine_entry_strategy_trendline(BW, {"trendline_support": 9500.0}, 10000.0) == BW
    # price 없음 → 무변경(비교 불가).
    assert _refine_entry_strategy_trendline(SW, {"trendline_support": 9500.0}, None) == SW


# --------------------------------------------------------------------------- #
# ⑦ 시나리오 연결 (build_trade_plan generic 지지-눌림이 trendline 존 자연 소비)
# --------------------------------------------------------------------------- #
def test_scenario_entry_anchored_to_trendline_zone():
    from stockbot.markets.kr.kr_tick import round_to_kr_tick
    from stockbot.scenario.trade_plan import build_trade_plan
    kl = KeyLevels(trendline_support=9500.0)  # 유일한 지지 = 빗각 추세선
    plan = build_trade_plan(None, kl, price=10000.0, daily_atr=100.0)
    # generic 지지-눌림 경로가 build_level_map 병합 존에서 trendline 지지를 진입 앵커로 소비.
    assert plan.entry_anchor is not None
    # W3-2: 단일 trendline 점 레벨(9500)이 존폭 하한(0.25x100=25)으로 밴드화 → 존 hi=9500+12.5=9512.5.
    # 진입 앵커 = 존 hi(nearest_support_zone_below) 이므로 tick-nearest 9510 으로 상승(lead 사전 고지한
    # "진입 앵커 위로 올림" 효과 — 점 레벨을 밴드 상단에서 리테스트하는 현실적 모델).
    assert plan.entry_anchor == float(round_to_kr_tick(9512.5, "nearest"))
    assert plan.basis == "structure_generic"


def test_scenario_none_when_trendline_removed():
    # trendline 이 유일 지지였으므로 제거하면 지지 존 부재 → 진입 앵커 없음(= 추세선이 load-bearing).
    from stockbot.scenario.trade_plan import build_trade_plan
    plan = build_trade_plan(None, KeyLevels(), price=10000.0, daily_atr=100.0)
    assert plan.entry_anchor is None
    assert plan.gap_reason is not None
