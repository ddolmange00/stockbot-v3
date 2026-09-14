"""US cash/BP 원장(U5·§6-6) — 현금 차감·BP 게이트·equity·daily-loss anchor·DD·durable roundtrip."""
from __future__ import annotations

import pytest

from stockbot.portfolio.us_cash_ledger import UsCashLedger


def _led(tmp_path, cash=100_000.0):
    return UsCashLedger(path=tmp_path / "ledger.json", cash_usd=cash, peak_equity_usd=cash)


def test_buy_fill_deducts_cash_and_cost_and_creates_position(tmp_path):
    led = _led(tmp_path)
    led.on_buy_fill("AAPL", 10, 200.0, cost=1.0)
    assert led.cash_usd == pytest.approx(100_000.0 - 2000.0 - 1.0)
    assert led.positions["AAPL"].qty == 10
    assert led.positions["AAPL"].avg_price == pytest.approx(200.0)


def test_second_buy_averages_cost_basis(tmp_path):
    led = _led(tmp_path)
    led.on_buy_fill("AAPL", 10, 200.0, cost=0.0)
    led.on_buy_fill("AAPL", 10, 180.0, cost=0.0)
    assert led.positions["AAPL"].qty == 20
    assert led.positions["AAPL"].avg_price == pytest.approx(190.0)


def test_sell_fill_adds_cash_reduces_and_removes_at_zero(tmp_path):
    led = _led(tmp_path)
    led.on_buy_fill("AAPL", 10, 200.0, cost=0.0)
    led.on_sell_fill("AAPL", 4, 210.0, cost=1.0)
    assert led.positions["AAPL"].qty == 6
    assert led.cash_usd == pytest.approx(100_000.0 - 2000.0 + 840.0 - 1.0)
    led.on_sell_fill("AAPL", 6, 210.0, cost=0.0)
    assert "AAPL" not in led.positions


def test_can_afford_gate(tmp_path):
    led = _led(tmp_path, cash=1000.0)
    assert led.can_afford(4, 200.0, cost=1.0) is True      # 801 <= 1000
    assert led.can_afford(6, 200.0, cost=1.0) is False     # 1201 > 1000
    assert led.can_afford(0, 200.0, 0.0) is False          # qty<1
    assert led.can_afford(1, 0.0, 0.0) is False            # price<=0


def test_buying_power_floors_at_zero_when_overcommitted(tmp_path):
    led = _led(tmp_path, cash=100.0)
    led.on_buy_fill("AAPL", 10, 200.0, cost=0.0)           # cash → -1900 (과커밋)
    assert led.cash_usd < 0
    assert led.buying_power_usd() == 0.0
    assert led.can_afford(1, 1.0, 0.0) is False            # 신규 발주 차단


def test_equity_uses_marks_then_avg_fallback(tmp_path):
    led = _led(tmp_path, cash=50_000.0)
    led.on_buy_fill("AAPL", 100, 200.0, cost=0.0)          # cash → 30_000, pos avg 200
    marks = {"AAPL": 210.0}
    assert led.equity_usd(lambda s: marks.get(s)) == pytest.approx(30_000.0 + 21_000.0)
    # mark 미가용 → avg 폴백(날조 아님)
    assert led.equity_usd(lambda s: None) == pytest.approx(30_000.0 + 20_000.0)


def test_roll_day_anchors_first_equity_only(tmp_path):
    led = _led(tmp_path)
    led.roll_day("2026-07-13", 100_000.0)
    assert led.day_anchor_equity_usd == 100_000.0
    led.roll_day("2026-07-13", 95_000.0)   # 같은 날 재소싱 = 재-anchor 안 함
    assert led.day_anchor_equity_usd == 100_000.0
    led.roll_day("2026-07-14", 95_000.0)   # 새 날 = 재-anchor
    assert led.day_anchor_equity_usd == 95_000.0


def test_daily_loss_and_drawdown_pct(tmp_path):
    led = _led(tmp_path)
    led.roll_day("2026-07-13", 100_000.0)
    led.update_peak(110_000.0)
    assert led.daily_loss_pct(97_000.0) == pytest.approx(0.03)     # 3% below anchor
    assert led.daily_loss_pct(102_000.0) == pytest.approx(-0.02)   # 이익 = 음수
    assert led.drawdown_pct(99_000.0) == pytest.approx((110_000 - 99_000) / 110_000)


def test_durable_roundtrip(tmp_path):
    led = _led(tmp_path)
    led.on_buy_fill("AAPL", 10, 200.0, cost=1.0)
    led.roll_day("2026-07-13", 98_000.0)
    led.update_peak(101_000.0)
    led.persist()
    led2 = UsCashLedger.load_or_seed(led.path, seed_cash_usd=None)
    assert led2.cash_usd == pytest.approx(led.cash_usd)
    assert led2.positions["AAPL"].qty == 10
    assert led2.day_anchor_equity_usd == 98_000.0
    assert led2.peak_equity_usd == 101_000.0


def test_load_or_seed_fail_loud_without_durable_or_seed(tmp_path):
    with pytest.raises(RuntimeError, match="seed"):
        UsCashLedger.load_or_seed(tmp_path / "missing.json", seed_cash_usd=None)


def test_load_or_seed_seeds_cash_and_peak(tmp_path):
    led = UsCashLedger.load_or_seed(tmp_path / "new.json", seed_cash_usd=50_000.0)
    assert led.cash_usd == 50_000.0
    assert led.peak_equity_usd == 50_000.0
