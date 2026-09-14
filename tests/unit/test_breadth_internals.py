"""시장 내부지표 커널(``trade.shared.quant.breadth_internals``) — 합성 패널 단위 테스트.

계산이 KR/US 공용이라 여기서는 시장 어휘를 쓰지 않는다. 검증 축 = ①직전 종가 대비 A/D ②이평
상회 비율의 분자·분모 ③52주 신고가/신저가 ④결손을 0 으로 강등하지 않는 정직성 ⑤조정기준 점프
가드가 주입될 때만 동작한다는 사실.
"""
from __future__ import annotations

import math

import pytest

from stockbot.market_data.breadth_internals import (
    REASON_AD_CORPORATE_ACTION,
    REASON_AD_NO_PRIOR_SESSION,
    REASON_NO_CA_GUARD,
    REASON_SUB_MIN_MEMBERS,
    BreadthInternalsAccumulator,
    BreadthInternalsParams,
    compute_breadth_internals,
)
from stockbot.shared.contracts.daily_bar import DailyBar

# 창을 짧게 잡은 테스트 파라미터(합성 패널을 252 세션으로 만들 필요가 없게).
SMALL = BreadthInternalsParams(
    ma_windows=(3, 5),
    high_low_window=5,
    ad_smoothing_sessions=3,
    min_members=2,
    min_window_coverage=1.0,
)


def _sessions(n: int) -> list[str]:
    """20260101 부터 n 개의 (테스트용) 연속 세션 라벨. 달력 사실이 아니라 축일 뿐이다."""
    return [f"202601{day:02d}" for day in range(1, n + 1)]


def _bars(sessions: list[str], closes: list[float], *, highs=None, lows=None) -> list[DailyBar]:
    highs = highs or [c * 1.01 for c in closes]
    lows = lows or [c * 0.99 for c in closes]
    return [
        DailyBar(date=s, open=c, high=h, low=lo, close=c, volume=1000.0)
        for s, c, h, lo in zip(sessions, closes, highs, lows, strict=True)
    ]


def _flat_panel(n_up: int, n_down: int, n_flat: int = 0, sessions_n: int = 6) -> dict:
    """마지막 세션에서만 방향이 갈리는 패널(그 앞은 전부 동일 종가)."""
    sessions = _sessions(sessions_n)
    panel: dict[str, list[DailyBar]] = {}
    for i in range(n_up):
        panel[f"UP{i}"] = _bars(sessions, [100.0] * (sessions_n - 1) + [101.0])
    for i in range(n_down):
        panel[f"DN{i}"] = _bars(sessions, [100.0] * (sessions_n - 1) + [99.0])
    for i in range(n_flat):
        panel[f"FL{i}"] = _bars(sessions, [100.0] * sessions_n)
    return panel


# ── A/D ────────────────────────────────────────────────────────────────────────────────


def test_advance_decline_is_versus_prior_close():
    panel = _flat_panel(30, 10, 5)
    snap = compute_breadth_internals(panel, _sessions(6), params=SMALL)
    assert snap is not None
    assert (snap.advance_decline.advances, snap.advance_decline.declines) == (30, 10)
    assert snap.advance_decline.unchanged == 5
    assert snap.member_count == 45
    assert snap.advance_decline_ratio == 3.0
    assert snap.advance_decline.net_advance_pct == pytest.approx(50.0)


def test_zero_declines_uses_advance_count_like_market_breadth():
    """dec==0 인 날의 비율 관례는 ``compute_market_breadth`` 와 같다(무한대 대신 adv)."""
    snap = compute_breadth_internals(_flat_panel(7, 0), _sessions(6), params=SMALL)
    assert snap is not None
    assert snap.advance_decline_ratio == 7.0


def test_symbol_without_prior_session_bar_is_excluded_from_ad_with_reason():
    sessions = _sessions(6)
    panel = _flat_panel(5, 5)
    # 마지막 세션에만 상장된 종목 — 직전 종가가 없으므로 '등락'을 말할 수 없다.
    panel["NEW"] = [DailyBar(date=sessions[-1], open=10.0, high=11.0, low=9.0, close=10.5, volume=1.0)]
    snap = compute_breadth_internals(panel, sessions, params=SMALL)
    assert snap is not None
    assert snap.member_count == 10          # NEW 는 A/D 분모에 없다
    assert snap.ad_missing_prior == 1
    assert any(r.startswith(REASON_AD_NO_PRIOR_SESSION) for r in snap.blank_reasons)


def test_below_min_members_returns_none_not_zero():
    snap = compute_breadth_internals(_flat_panel(1, 0), _sessions(6), params=SMALL)
    assert snap is None


def test_net_advance_moving_average_over_smoothing_window():
    sessions = _sessions(4)
    params = BreadthInternalsParams(
        ma_windows=(2,), high_low_window=2, ad_smoothing_sessions=3,
        min_members=2, min_window_coverage=1.0,
    )
    # 세션2: 2↑0↓ (+100) · 세션3: 0↑2↓ (-100) · 세션4: 1↑1↓ (0) → 평균 0.0
    panel = {
        "A": _bars(sessions, [100.0, 101.0, 100.0, 101.0]),
        "B": _bars(sessions, [100.0, 101.0, 100.0, 99.0]),
    }
    snap = compute_breadth_internals(panel, sessions, params=params)
    assert snap is not None
    assert [row.net_advance_pct for row in snap.session_advance_decline] == [100.0, -100.0, 0.0]
    assert snap.net_advance_pct_ma == pytest.approx(0.0)
    assert snap.smoothing_sessions_used == 3


# ── 이평 상회 비율 ─────────────────────────────────────────────────────────────────────


def test_above_moving_average_pct_numerator_and_denominator():
    sessions = _sessions(6)
    panel = {
        # 상승 추세 → 마지막 종가가 3·5 이평 위
        "UP": _bars(sessions, [100.0, 101.0, 102.0, 103.0, 104.0, 105.0]),
        # 하락 추세 → 이평 아래
        "DOWN": _bars(sessions, [105.0, 104.0, 103.0, 102.0, 101.0, 100.0]),
        "DOWN2": _bars(sessions, [110.0, 108.0, 106.0, 104.0, 102.0, 100.0]),
    }
    snap = compute_breadth_internals(panel, sessions, params=SMALL)
    assert snap is not None
    by_window = {ma.window: ma for ma in snap.moving_average}
    assert by_window[3].counted == 3
    assert by_window[3].above == 1
    assert by_window[3].pct == pytest.approx(100.0 / 3.0, abs=1e-3)
    assert by_window[5].counted == 3
    assert by_window[5].above == 1


def test_short_history_symbol_is_dropped_from_long_window_only():
    sessions = _sessions(6)
    panel = _flat_panel(3, 0)
    # 3 세션만 존재 → 5 세션 창은 커버리지 미달, 3 세션 창은 충족.
    panel["SHORT"] = _bars(sessions[-3:], [100.0, 101.0, 102.0])
    snap = compute_breadth_internals(panel, sessions, params=SMALL)
    assert snap is not None
    by_window = {ma.window: ma for ma in snap.moving_average}
    assert by_window[3].counted == 4
    assert by_window[5].counted == 3


def test_moving_average_below_min_members_is_none_with_reason():
    sessions = _sessions(6)
    params = BreadthInternalsParams(
        ma_windows=(3,), high_low_window=3, ad_smoothing_sessions=2,
        min_members=3, min_window_coverage=1.0,
    )
    panel = _flat_panel(2, 1)                       # A/D 분모 3 = min_members 충족
    for symbol in list(panel):                      # 이평 창은 2 세션만 보유 → 미달
        panel[symbol] = panel[symbol][-2:]
    snap = compute_breadth_internals(panel, sessions, params=params)
    assert snap is not None
    row = snap.moving_average[0]
    assert row.pct is None                          # 0.0 으로 강등하지 않는다
    assert row.blank_reason is not None
    assert row.blank_reason.startswith(REASON_SUB_MIN_MEMBERS)


# ── 52주 신고가/신저가 ─────────────────────────────────────────────────────────────────


def test_new_high_and_new_low_use_high_low_not_close():
    sessions = _sessions(6)
    panel = {
        # 마지막 고가가 창 최고 → 신고가(종가는 창 최고가 아니어도 된다)
        "HIGH": _bars(sessions, [100.0] * 6, highs=[101.0] * 5 + [120.0], lows=[99.0] * 6),
        "LOW": _bars(sessions, [100.0] * 6, highs=[101.0] * 6, lows=[99.0] * 5 + [80.0]),
        # 창 내내 고가·저가가 같은 종목: '갱신'이 없으므로 신고가도 신저가도 아니다.
        "MID": _bars(sessions, [100.0] * 6, highs=[105.0] * 6, lows=[95.0] * 6),
    }
    snap = compute_breadth_internals(panel, sessions, params=SMALL)
    assert snap is not None
    nhl = snap.new_high_low
    assert (nhl.new_highs, nhl.new_lows, nhl.counted) == (1, 1, 3)
    assert nhl.nh_nl_ratio == pytest.approx(0.5)
    assert nhl.net_new_high_pct == pytest.approx(0.0)


def test_nh_nl_ratio_is_none_when_neither_side_prints():
    sessions = _sessions(6)
    # MID 만 3개 — 창 안에서 고가·저가 모두 갱신하지 않는다.
    panel = {
        f"MID{i}": _bars(sessions, [100.0] * 6, highs=[105.0] * 5 + [104.0],
                         lows=[95.0] * 5 + [96.0])
        for i in range(3)
    }
    snap = compute_breadth_internals(panel, sessions, params=SMALL)
    assert snap is not None
    assert snap.new_high_low.new_highs == 0
    assert snap.new_high_low.new_lows == 0
    # 0/0 을 0.5(중립)로 접지 않는다.
    assert snap.new_high_low.nh_nl_ratio is None
    assert snap.new_high_low.new_high_pct == 0.0


# ── 조정기준 가드 ──────────────────────────────────────────────────────────────────────


def _log_jump(series, limit: float = 0.4) -> bool:
    prev = None
    for _date, close in series:
        if close <= 0:
            prev = None
            continue
        if prev is not None and abs(math.log(close / prev)) >= limit:
            return True
        prev = close
    return False


def test_corporate_action_guard_excludes_split_from_history_axes():
    sessions = _sessions(6)
    panel = _flat_panel(3, 0)
    panel["SPLIT"] = _bars(sessions, [200.0, 200.0, 200.0, 100.0, 100.0, 101.0])
    with_guard = compute_breadth_internals(panel, sessions, params=SMALL, ca_jump=_log_jump)
    without = compute_breadth_internals(panel, sessions, params=SMALL)
    assert with_guard is not None and without is not None
    assert with_guard.corporate_action_suspect == 1
    assert without.corporate_action_suspect == 0
    counted = {ma.window: ma.counted for ma in with_guard.moving_average}
    assert counted[3] == 4        # 분할이 3 세션 창 밖 → 그 창은 유효
    assert counted[5] == 3        # 5 세션 창은 봉합면 포함 → 제외
    assert with_guard.new_high_low.counted == 3


def test_corporate_action_guard_excludes_split_day_from_advance_decline():
    sessions = _sessions(6)
    panel = _flat_panel(3, 0)
    # 마지막 세션에 2:1 분할 = -50% → '하락'이 아니라 기준 변경이다.
    panel["SPLIT"] = _bars(sessions, [200.0] * 5 + [100.0])
    snap = compute_breadth_internals(panel, sessions, params=SMALL, ca_jump=_log_jump)
    assert snap is not None
    assert snap.advance_decline.declines == 0
    assert snap.ad_corporate_action_suspect == 1
    assert any(r.startswith(REASON_AD_CORPORATE_ACTION) for r in snap.blank_reasons)


def test_missing_ca_guard_is_declared_not_hidden():
    snap = compute_breadth_internals(_flat_panel(3, 1), _sessions(6), params=SMALL)
    assert snap is not None
    assert REASON_NO_CA_GUARD in snap.blank_reasons


# ── 누산기 계약(청크 판독) ─────────────────────────────────────────────────────────────


def test_accumulator_chunked_feed_equals_single_shot():
    sessions = _sessions(6)
    panel = _flat_panel(6, 4, 2)
    one_shot = compute_breadth_internals(panel, sessions, params=SMALL)
    acc = BreadthInternalsAccumulator(sessions, params=SMALL)
    items = list(panel.items())
    for chunk in (items[:4], items[4:9], items[9:]):
        for symbol, bars in chunk:
            acc.add(symbol, bars)
    assert acc.snapshot() == one_shot


def test_duplicate_symbol_is_not_double_counted():
    sessions = _sessions(6)
    panel = _flat_panel(3, 2)
    acc = BreadthInternalsAccumulator(sessions, params=SMALL)
    for symbol, bars in panel.items():
        acc.add(symbol, bars)
        acc.add(symbol, bars)          # 청크 경계 중복
    snap = acc.snapshot()
    assert snap is not None
    assert snap.member_count == 5
    assert snap.symbols_seen == 5


# ── 계약 가드 ──────────────────────────────────────────────────────────────────────────


@pytest.mark.parametrize(
    "sessions",
    [["20260101"], ["20260102", "20260101"], ["20260101", "20260101"], ["2026-01-01", "20260102"]],
)
def test_invalid_session_axis_raises(sessions):
    with pytest.raises(ValueError):
        BreadthInternalsAccumulator(sessions, params=SMALL)


@pytest.mark.parametrize(
    "kwargs",
    [
        {"ma_windows": ()},
        {"ma_windows": (5, 3)},
        {"ma_windows": (1,)},
        {"high_low_window": 1},
        {"ad_smoothing_sessions": 0},
        {"min_members": 0},
        {"min_window_coverage": 0.0},
        {"min_window_coverage": 1.5},
    ],
)
def test_invalid_params_raise(kwargs):
    with pytest.raises(ValueError):
        BreadthInternalsParams(**kwargs)


def test_non_finite_or_non_positive_bars_are_dropped():
    sessions = _sessions(6)
    panel = _flat_panel(3, 1)
    panel["BROKEN"] = [
        DailyBar(date=s, open=0.0, high=float("nan"), low=-1.0, close=0.0, volume=1.0)
        for s in sessions
    ]
    snap = compute_breadth_internals(panel, sessions, params=SMALL)
    assert snap is not None
    assert snap.member_count == 4       # BROKEN 은 어느 축에도 없다
    assert snap.absent_at_session == 1


def test_to_dict_exposes_board_context_field_names():
    """이평 축 키는 ``BoardContext.above_ma200_pct`` 와 같은 이름이어야 국장 null 축을 채운다."""
    params = BreadthInternalsParams(
        ma_windows=(200,), high_low_window=200, ad_smoothing_sessions=2,
        min_members=2, min_window_coverage=1.0,
    )
    sessions = [f"2026{month:02d}{day:02d}" for month in range(1, 13) for day in range(1, 22)][:201]
    panel = {
        f"UP{i}": _bars(sessions, [100.0 + n * 0.1 for n in range(len(sessions))])
        for i in range(3)
    }
    snap = compute_breadth_internals(panel, sessions, params=params)
    assert snap is not None
    payload = snap.to_dict()
    assert payload["above_ma200_pct"] == 100.0
    assert payload["above_ma200_counted"] == 3
    assert payload["advance_decline_ratio"] == 3.0
    assert payload["session"] == sessions[-1]
