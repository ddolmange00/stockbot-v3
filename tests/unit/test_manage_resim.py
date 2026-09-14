"""manage-resim 하네스 결정론 규약 테스트(plan §11-6 §H 분기표·§G 정확성).

R=10 표준 픽스처: entry=100·initial_stop=90·qty=100 → per_share_risk=10·initial_1r=1000.
gross_r 은 비용 무관이라 정확히 hand-verify(=(fill-avg)xqty / 1000)·net_r < gross_r(D2 비용 차감) 로 검증한다.
"""
from __future__ import annotations

import math

import pytest

from stockbot.learning.measurement.manage_resim import ResimBar, resim_campaign
from stockbot.position.models import ManageParams


def _run(bars, **kw):
    return resim_campaign(100.0, 90.0, 100, [ResimBar(*b) for b in bars], **kw)


# ── 청산(조기손절) ────────────────────────────────────────────────────────────
def test_stop_hit_intrabar_fills_at_stop_not_low():
    """장중 저가가 스탑을 관통해도 체결은 스탑가(90)이지 저가(88)가 아니다 — 과대손실 계상 금지."""
    # open 95>90(무발화)·low 88<=90(stop_hit)·bar.open 95>stop → fill=90(장중 관통).
    r = _run([(95.0, 96.0, 88.0, 91.0)])
    assert r.exit_reason == "stop_hit"
    assert r.closed_by == "exit"
    assert not r.win
    assert r.gross_r == pytest.approx(-1.0)  # (90-100)*100 / 1000
    assert r.net_r < r.gross_r               # 비용 차감 → 더 음(net<gross)
    assert [leg.kind for leg in r.legs] == ["entry", "full_exit"]
    assert r.legs[-1].price == pytest.approx(90.0)


def test_stop_hit_gap_down_fills_at_open():
    """스탑 아래로 갭다운 시가로 열리면 그 시가(85)에 체결(갭 관통) — 스탑가 아님."""
    r = _run([(85.0, 86.0, 80.0, 84.0)])
    assert r.exit_reason == "stop_hit"
    assert r.gross_r == pytest.approx(-1.5)  # (85-100)*100 / 1000
    assert r.legs[-1].price == pytest.approx(85.0)


# ── 부분익절(조기익절 사다리) ──────────────────────────────────────────────────
def test_tp1_partial_then_marks_remainder():
    """TP1(110) 도달 → 40% 부분청산·잔량 breakeven 스탑. forward 소진 시 잔량 mark.

    bar1 은 고점(111) 대비 giveback(반납 40%·M-3) 임계 아래로 안 떨어지게 유지(low 108 → 반납 0.27) →
    잔량이 살아 마지막 종가로 mark. (giveback 은 별 브랜치라 여기선 회피해 TP1 사다리+mark 만 격리.)
    """
    r = _run([(100.0, 111.0, 99.0, 110.0), (109.0, 110.0, 108.0, 109.0)])
    assert r.n_partials == 1
    kinds = [leg.kind for leg in r.legs]
    assert kinds == ["entry", "partial_exit", "full_exit"]
    partial = r.legs[1]
    assert partial.qty == 40                 # tp1_fraction 0.4 x 100
    assert partial.price == pytest.approx(110.0)  # tp1_price(=exit at target, not bar high 111)
    assert partial.realized_gross_krw == pytest.approx(400.0)  # (110-100)*40
    assert r.closed_by == "open_marked"
    assert r.legs[-1].qty == 60              # 잔량 mark
    # gross = 400(TP1) + (109-100)*60(mark 540) = 940 → 0.94R
    assert r.gross_r == pytest.approx(0.94)


def test_multi_leg_net_r_is_sum_of_legs():
    """멀티-leg net-R = Σleg realized / initial_1r (회계 정합)."""
    r = _run([(100.0, 111.0, 99.0, 110.0), (109.0, 110.0, 108.0, 109.0)])
    leg_net = sum(leg.realized_net_krw for leg in r.legs)
    assert r.net_r == pytest.approx(leg_net / r.initial_1r_krw)
    assert r.net_krw == pytest.approx(leg_net)
    assert r.net_r < r.gross_r               # 비용 차감


# ── 불타기(pyramid add) ──────────────────────────────────────────────────────
def test_pyramid_add_fires_on_new_high_after_tp1():
    """TP1_LOCKED 상태에서 신고가+MFE≥1R 이면 불타기 ADD(6.5) — add leg 등장·pyramid_adds 증가."""
    # bar0: TP1 at 110(→TP1_LOCKED·high_water 111). bar1 high 116>111·mfe 1.6≥1·<TP2(120) → pyramid ADD.
    r = _run([
        (100.0, 111.0, 99.0, 110.0),
        (112.0, 116.0, 112.0, 115.0),
        (114.0, 115.0, 113.0, 114.0),
    ])
    assert r.pyramid_adds == 1               # bar 당 1 add(일봉 cap) — open·high 둘 다 신고가여도 1회
    add_legs = [leg for leg in r.legs if leg.kind == "add"]
    assert len(add_legs) == 1
    assert add_legs[0].qty == 50             # prev_leg=qty_initial 100 x ratio 0.5
    assert add_legs[0].price == pytest.approx(112.0)  # 첫 신고가 tick(=open)에 체결(보수·고가 116 아님)
    assert r.n_fills == 2                     # 진입 + 1 add


def test_pyramid_disabled_no_add():
    """pyramid_max_adds=0 이면 불타기 완전 무발화(byte-inert 게이트)."""
    p = ManageParams(pyramid_max_adds=0)
    r = _run([(100.0, 111.0, 99.0, 110.0), (112.0, 116.0, 112.0, 115.0)], params=p)
    assert r.pyramid_adds == 0
    assert all(leg.kind != "add" for leg in r.legs)


# ── 시간손절(조기손절·dead money) + bars_held off-by-one ────────────────────────
def test_time_stop_dead_money_at_stall_bars():
    """5봉 정체·MFE<0.5R(dead money) → bar_index 5 에서 time_stop(bars_held off-by-one 고정).

    conviction 변조 OFF 로 stall 임계를 정적 격리(P-DYN-1 EXIT lean 이 stall 단축 가능).
    """
    p = ManageParams(
        winner_conviction_modulated=False,
        reverse_signal_enabled=False,
        dynamic_tp_enabled=False,
        promote_to_swing_enabled=False,
        pyramid_conviction_gated=False,
        rescenario_enabled=False,  # day_low 구조 재작성 격리(time_stop only)
    )
    flat = (100.0, 102.0, 99.0, 100.0)       # high 102 → MFE 0.2R < 0.5·스탑/TP 무접촉
    r = _run([flat] * 6, params=p)             # bar 0..5 → bar5 bars_held=5 == stall_bars
    assert r.exit_reason == "time_stop"
    assert r.bars_held == 5
    assert r.closed_by == "exit"

    r4 = _run([flat] * 5, params=p)            # bar 0..4 → bars_held 최대 4 < 5 → 미발화·mark
    assert r4.exit_reason == "open_marked"


# ── 트레일(손절끌어올리기) ────────────────────────────────────────────────────
def test_runner_trail_raises_stop_no_fill():
    """RUNNER 진입 후 신고가에서 트레일 스탑 상향 — 무체결(TRAIL leg 없음·최종 mark).

    불타기는 끄고(pyramid_max_adds=0) TP1→TP2→RUNNER 트레일만 격리 검증.
    """
    p = ManageParams(pyramid_max_adds=0)
    r = _run([
        (100.0, 111.0, 99.0, 110.0),   # TP1 → TP1_LOCKED
        (112.0, 121.0, 111.0, 120.0),  # TP2 → RUNNER(50% out)·트레일 시작
        (122.0, 130.0, 121.0, 129.0),  # 신고가 → 트레일 raise(무체결)
    ], params=p)
    assert r.n_partials == 2                   # TP1 + TP2
    assert r.pyramid_adds == 0
    # 트레일은 체결이 아니므로 leg 로 안 남고, 잔량은 마지막 종가로 mark
    assert r.closed_by == "open_marked"
    assert [leg.kind for leg in r.legs] == ["entry", "partial_exit", "partial_exit", "full_exit"]


# ── 경계/degenerate ──────────────────────────────────────────────────────────
def test_no_forward_bars():
    r = _run([])
    assert r.exit_reason == "no_bars"
    assert r.closed_by == "no_bars"
    assert r.net_r == 0.0
    assert r.n_fills == 1


def test_data_unreliable_bar_holds_no_spurious_exit():
    """NaN 봉(불량 feed)은 HOLD — 유령 청산 금지."""
    good = (100.0, 101.0, 99.0, 100.0)
    nan = (float("nan"), float("nan"), float("nan"), float("nan"))
    r = _run([good, nan, good])
    # NaN 봉에서 청산되지 않고 마지막 정상 종가로 mark(또는 hold 후 mark).
    assert r.exit_reason in ("open_marked",)
    assert math.isfinite(r.net_r)


def test_invalid_inputs_raise():
    with pytest.raises(ValueError):
        resim_campaign(100.0, 100.0, 100, [ResimBar(100, 101, 99, 100)])  # stop==entry (psr<=0)
    with pytest.raises(ValueError):
        resim_campaign(100.0, 110.0, 100, [ResimBar(100, 101, 99, 100)])  # stop>entry
    with pytest.raises(ValueError):
        resim_campaign(100.0, 90.0, 0, [ResimBar(100, 101, 99, 100)])     # qty<1


def test_winning_run_net_below_gross():
    """비용 차감 검증 — 승리 캠페인도 net_r < gross_r (D2 commission/STT)."""
    r = _run([(100.0, 125.0, 99.0, 124.0), (123.0, 124.0, 120.0, 122.0)])
    assert r.gross_r > 0
    assert r.net_r < r.gross_r
