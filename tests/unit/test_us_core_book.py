"""W7 — 미장 CORE 체결 원장 계약(``trade/shared/contracts/us_core_book.py``) 단위 테스트.

국장 형제(``trade/shared/contracts/core_book.py``)와 **같은 계약**을 미장 통화·비용 모델로 잠근다:
저널 = SSOT · 스냅샷 = 파생 재생 · ``fill_count`` 좌표 · MISSING≠UNREADABLE · fail-loud 재생.
추가로 미장 전용 축 2개를 잠근다 — ①look-ahead 차단(``screen_asof < trade_date``) ②단일 회계
엔진(스냅샷 realized == Σ 청산 leg).
"""
from __future__ import annotations

import json

import pytest
from trade.shared.contracts.us_core_book import (
    SIDE_BUY,
    SIDE_SELL,
    US_CORE_BOOK_MISSING,
    US_CORE_BOOK_PRESENT,
    US_CORE_BOOK_UNREADABLE,
    UsCoreBook,
    UsCoreBookError,
    UsCoreFill,
    UsCoreHolding,
    append_us_core_fill,
    apply_us_slippage,
    load_us_core_book,
    load_us_core_fills,
    load_us_core_status,
    monthly_traded_notional_usd,
    next_us_fill_id,
    rebuild_us_core_book_from_fills,
    save_us_core_book,
    us_core_holdings_value_usd,
    us_core_realized_legs,
    us_leg_cost_usd,
)

_MODE = "counterfactual"


def _fill(
    symbol="AAA", side=SIDE_BUY, qty=10, price=100.0, *, trade_date="2026-07-01",
    screen_asof="2026-06-30", reason="core_screen_entry", cost=None, mode=_MODE,
) -> UsCoreFill:
    return UsCoreFill(
        symbol=symbol, side=side, qty=qty, price_usd=price,
        cost_usd=us_leg_cost_usd(side, price, qty) if cost is None else cost,
        asof_utc=f"{trade_date}T14:31:00+00:00", trade_date=trade_date,
        reason=reason, mode=mode, screen_asof=screen_asof,
    )


# ── 1. 체결 계약 ──────────────────────────────────────────────────────────────────────
def test_fill_rejects_screen_dated_on_or_after_the_trade_date():
    """look-ahead 차단: 등재 세션의 종가로 만든 순위를 그 세션(또는 미래)에 담을 수 없다."""
    for bad in ("2026-07-01", "2026-07-02"):
        with pytest.raises(UsCoreBookError, match="앞서야"):
            _fill(trade_date="2026-07-01", screen_asof=bad)
    assert _fill(trade_date="2026-07-01", screen_asof="2026-06-30").screen_asof == "2026-06-30"


def test_fill_has_no_stop_or_r_fields():
    """계약: CORE 체결에는 stop·1R 필드가 **없다**(누락이 아니라 설계 — 스톱 없는 자본 버킷)."""
    fields = set(UsCoreFill.__dataclass_fields__)
    assert not fields & {"stop", "stop_price_usd", "initial_risk_per_share_usd", "r_multiple"}


def test_fill_id_must_match_its_trade_date_and_symbol():
    with pytest.raises(UsCoreBookError, match="fill_id"):
        UsCoreFill(
            symbol="AAA", side=SIDE_BUY, qty=1, price_usd=10.0, cost_usd=0.025,
            asof_utc="2026-07-01T14:31:00+00:00", trade_date="2026-07-01",
            reason="core_screen_entry", mode=_MODE, fill_id="2026-07-02-AAA-0",
        )


def test_next_fill_id_is_deterministic_per_day_and_symbol():
    fills = [_fill(), _fill()]
    assert next_us_fill_id((), trade_date="2026-07-01", symbol="AAA") == "2026-07-01-AAA-0"
    assert next_us_fill_id(fills, trade_date="2026-07-01", symbol="AAA") == "2026-07-01-AAA-2"
    assert next_us_fill_id(fills, trade_date="2026-07-01", symbol="BBB") == "2026-07-01-BBB-0"


def test_symbol_whitespace_is_rejected_not_normalized():
    with pytest.raises(UsCoreBookError, match="whitespace"):
        _fill(symbol=" AAA")


# ── 2. 비용·슬리피지 ──────────────────────────────────────────────────────────────────
def test_leg_cost_uses_the_us_cost_model_for_both_sides():
    """매수 = 위탁수수료만 · 매도 = 수수료 + SEC fee + TAF(주당). 산식 SSOT = us_cost_model."""
    from trade.shared.quant.us_cost_model import DEFAULT_US_COST, buy_cost_usd, sell_cost_usd

    assert us_leg_cost_usd(SIDE_BUY, 100.0, 10) == buy_cost_usd(100.0, 10, DEFAULT_US_COST)
    assert us_leg_cost_usd(SIDE_SELL, 100.0, 10) == sell_cost_usd(100.0, 10, DEFAULT_US_COST)
    assert us_leg_cost_usd(SIDE_SELL, 100.0, 10) > us_leg_cost_usd(SIDE_BUY, 100.0, 10)


def test_slippage_is_always_adverse_and_never_double_counted():
    assert apply_us_slippage(100.0, SIDE_BUY) > 100.0
    assert apply_us_slippage(100.0, SIDE_SELL) < 100.0
    # 비용 함수는 슬리피지를 다시 얹지 않는다(체결가에 내재).
    assert us_leg_cost_usd(SIDE_BUY, 100.0, 10) == pytest.approx(0.25 / 100.0 * 1000.0)


def test_wrong_cost_is_rejected_at_write_time_only(tmp_path):
    """틀린 비용은 평단·실현손익을 조용히 오염시킨다 → 쓰는 순간 fail-loud. 판독은 막지 않는다."""
    bad = _fill(cost=0.0)
    assert bad.cost_usd == 0.0                      # 파싱 단계는 통과(구 요율 원장 보존)
    with pytest.raises(UsCoreBookError, match="비용 모델"):
        append_us_core_fill(bad, ledger_dir=tmp_path)


# ── 3. 재생(회계) ─────────────────────────────────────────────────────────────────────
def test_rebuild_puts_fees_into_cost_basis_and_realizes_net():
    buy = _fill(qty=10, price=100.0)
    sell = _fill(symbol="AAA", side=SIDE_SELL, qty=10, price=120.0, trade_date="2026-08-03",
                 screen_asof="2026-07-31", reason="core_screen_dropout")
    book = rebuild_us_core_book_from_fills([buy], mode=_MODE)
    holding = book.by_symbol()["AAA"]
    assert holding.qty == 10
    # 평균취득가 = (체결금액 + 비용) / 수량 — "현금에서 나간 만큼이 원가"
    assert holding.avg_cost_usd == pytest.approx((1000.0 + buy.cost_usd) / 10.0)

    closed = rebuild_us_core_book_from_fills([buy, sell], mode=_MODE)
    assert closed.holdings == ()                    # 0주 보유 행을 남기지 않는다
    assert closed.realized_net_usd == pytest.approx(
        1200.0 - (1000.0 + buy.cost_usd) - sell.cost_usd, abs=1e-4,
    )
    assert closed.fill_count == 2


def test_realized_legs_and_book_share_one_accounting_engine():
    """이원화 금지 잠금: Σ leg.realized == 스냅샷 realized (두 산출이 각자 재생하지 않는다)."""
    fills = [
        _fill(symbol="AAA", qty=10, price=100.0),
        _fill(symbol="BBB", qty=5, price=50.0),
        _fill(symbol="AAA", side=SIDE_SELL, qty=10, price=120.0,
              trade_date="2026-08-03", screen_asof="2026-07-31"),
        _fill(symbol="BBB", side=SIDE_SELL, qty=5, price=40.0,
              trade_date="2026-09-01", screen_asof="2026-08-31"),
    ]
    book = rebuild_us_core_book_from_fills(fills, mode=_MODE)
    legs = us_core_realized_legs(fills, mode=_MODE)
    assert len(legs) == 2
    assert sum(leg.realized_net_usd for leg in legs) == pytest.approx(
        book.realized_net_usd, abs=1e-3,
    )
    aaa = next(leg for leg in legs if leg.symbol == "AAA")
    assert aaa.first_buy_date == "2026-07-01" and aaa.sell_trade_date == "2026-08-03"
    assert aaa.holding_days == 33
    assert aaa.realized_net_usd > 0 and legs[1].realized_net_usd < 0


def test_holding_period_restarts_after_a_full_liquidation():
    fills = [
        _fill(symbol="AAA", qty=10, price=100.0, trade_date="2026-07-01"),
        _fill(symbol="AAA", side=SIDE_SELL, qty=10, price=110.0,
              trade_date="2026-08-03", screen_asof="2026-07-31"),
        _fill(symbol="AAA", qty=10, price=105.0, trade_date="2026-09-01",
              screen_asof="2026-08-31"),
        _fill(symbol="AAA", side=SIDE_SELL, qty=10, price=115.0,
              trade_date="2026-09-10", screen_asof="2026-09-09"),
    ]
    legs = us_core_realized_legs(fills, mode=_MODE)
    assert [leg.first_buy_date for leg in legs] == ["2026-07-01", "2026-09-01"]
    assert [leg.holding_days for leg in legs] == [33, 9]


def test_rebuild_fails_loud_on_a_self_contradicting_journal():
    sell_only = _fill(side=SIDE_SELL, qty=1, price=10.0, trade_date="2026-08-03",
                      screen_asof="2026-07-31")
    with pytest.raises(UsCoreBookError, match="보유가 없는데"):
        rebuild_us_core_book_from_fills([sell_only], mode=_MODE)
    over = [
        _fill(qty=1, price=10.0),
        _fill(side=SIDE_SELL, qty=5, price=10.0, trade_date="2026-08-03",
              screen_asof="2026-07-31"),
    ]
    with pytest.raises(UsCoreBookError, match="넘는 매도"):
        rebuild_us_core_book_from_fills(over, mode=_MODE)


def test_rebuild_refuses_to_mix_partitions():
    with pytest.raises(UsCoreBookError, match="다른 파티션"):
        rebuild_us_core_book_from_fills([_fill(mode="paper")], mode=_MODE)


def test_monthly_traded_notional_is_attributed_by_trade_date():
    fills = [
        _fill(qty=10, price=100.0, trade_date="2026-07-01"),
        _fill(side=SIDE_SELL, qty=10, price=120.0, trade_date="2026-08-03",
              screen_asof="2026-07-31"),
    ]
    assert monthly_traded_notional_usd(fills, year_month="2026-07") == (1000.0, 0.0)
    assert monthly_traded_notional_usd(fills, year_month="2026-08") == (0.0, 1200.0)
    with pytest.raises(UsCoreBookError, match="YYYY-MM"):
        monthly_traded_notional_usd(fills, year_month="2026-8")


def test_holdings_value_falls_back_to_cost_and_counts_unmarked():
    book = rebuild_us_core_book_from_fills(
        [_fill(symbol="AAA", qty=10, price=100.0), _fill(symbol="BBB", qty=5, price=50.0)],
        mode=_MODE,
    )
    values, cost_basis, unmarked = us_core_holdings_value_usd(book, {"AAA": 110.0, "BBB": 0.0})
    assert values["AAA"] == pytest.approx(1100.0)
    assert unmarked == 1                                    # 0 이하 마크는 마크가 아니다
    assert values["BBB"] == pytest.approx(book.by_symbol()["BBB"].cost_basis_usd)
    assert cost_basis == pytest.approx(book.cost_basis_usd)
    assert us_core_holdings_value_usd(None) == ({}, 0.0, 0)


# ── 4. 영속(저널·스냅샷) ──────────────────────────────────────────────────────────────
def test_journal_round_trip_and_partition_isolation(tmp_path):
    append_us_core_fill(_fill(symbol="AAA"), ledger_dir=tmp_path)
    append_us_core_fill(_fill(symbol="BBB", price=50.0, qty=5), ledger_dir=tmp_path)
    log = load_us_core_fills(mode=_MODE, ledger_dir=tmp_path)
    assert log.trustworthy and [f.symbol for f in log.fills] == ["AAA", "BBB"]
    # 다른 파티션은 빈 원장(같은 루트라도 섞이지 않는다)
    assert load_us_core_fills(mode="paper", ledger_dir=tmp_path).fills == ()


def test_crash_tail_is_tolerated_but_mid_file_corruption_is_not(tmp_path):
    append_us_core_fill(_fill(symbol="AAA"), ledger_dir=tmp_path)
    path = tmp_path / _MODE / "us_core_fills.jsonl"
    with path.open("a", encoding="utf-8") as fh:
        fh.write('{"schema": "us_core_fi')          # write 중 사망 = 개행 없는 절단
    log = load_us_core_fills(mode=_MODE, ledger_dir=tmp_path)
    assert len(log.fills) == 1 and log.malformed == 1 and log.error is None
    assert log.trustworthy is False                  # 집행은 멈춘다(부분 판독으로 담지 않는다)

    path.write_text('{"broken"\n' + path.read_text(encoding="utf-8"), encoding="utf-8")
    mid = load_us_core_fills(mode=_MODE, ledger_dir=tmp_path)
    assert mid.error is not None and mid.fills == ()


def test_snapshot_missing_and_unreadable_are_different(tmp_path):
    assert load_us_core_book(mode=_MODE, ledger_dir=tmp_path).status == US_CORE_BOOK_MISSING
    path = tmp_path / _MODE / "us_core_book.json"
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text("{not json", encoding="utf-8")
    assert load_us_core_book(mode=_MODE, ledger_dir=tmp_path).status == US_CORE_BOOK_UNREADABLE


def test_snapshot_absent_holdings_block_is_corruption_not_empty(tmp_path):
    """부재를 빈 보유로 강등하면 사라진 보유가 재생으로 영구 확정된다."""
    path = tmp_path / _MODE / "us_core_book.json"
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps({
        "schema": "us_core_book.v1", "mode": _MODE,
        "asof_utc": "2026-07-01T14:31:00+00:00", "fill_count": 1,
    }), encoding="utf-8")
    read = load_us_core_book(mode=_MODE, ledger_dir=tmp_path)
    assert read.status == US_CORE_BOOK_UNREADABLE and "holdings" in read.error


def test_save_rejects_fill_count_regression_and_divergent_replay(tmp_path):
    book = rebuild_us_core_book_from_fills([_fill(), _fill(symbol="BBB")], mode=_MODE)
    save_us_core_book(book, ledger_dir=tmp_path)
    assert load_us_core_book(mode=_MODE, ledger_dir=tmp_path).status == US_CORE_BOOK_PRESENT

    # 같은 fill_count·같은 payload = 멱등(관측 스탬프만 달라도 통과)
    same = UsCoreBook(
        mode=book.mode, asof_utc="2030-01-01T00:00:00+00:00", fill_count=book.fill_count,
        holdings=book.holdings, realized_net_usd=book.realized_net_usd,
    )
    save_us_core_book(same, ledger_dir=tmp_path)

    with pytest.raises(UsCoreBookError, match="후퇴"):
        save_us_core_book(
            rebuild_us_core_book_from_fills([_fill()], mode=_MODE), ledger_dir=tmp_path,
        )
    divergent = UsCoreBook(
        mode=_MODE, asof_utc=book.asof_utc, fill_count=book.fill_count,
        holdings=(UsCoreHolding("ZZZ", 1, 1.0, "2026-07-01"),), realized_net_usd=0.0,
    )
    with pytest.raises(UsCoreBookError, match="다른 보유"):
        save_us_core_book(divergent, ledger_dir=tmp_path)


def test_save_refuses_to_overwrite_a_corrupt_snapshot(tmp_path):
    path = tmp_path / _MODE / "us_core_book.json"
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text("{not json", encoding="utf-8")
    with pytest.raises(UsCoreBookError, match="덮어쓰지 않는다"):
        save_us_core_book(rebuild_us_core_book_from_fills([_fill()], mode=_MODE),
                          ledger_dir=tmp_path)


def test_status_receipt_read_is_never_fatal(tmp_path):
    """영수증은 관측 파일이라 부재·손상이 빈 상태다(원장 손상과 달리 집행을 잠그지 않는다)."""
    assert load_us_core_status(mode=_MODE, ledger_dir=tmp_path).last_run_date is None
    path = tmp_path / _MODE / "us_core_status.json"
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text("{not json", encoding="utf-8")
    assert load_us_core_status(mode=_MODE, ledger_dir=tmp_path).payload == {}
    path.write_text(json.dumps({
        "schema": "us_core_status.v1", "trading_date": "2026-08-03", "status": "EXECUTED",
        "last_rebalance_month": "2026-08", "asof_utc": "2026-08-03T20:00:00+00:00",
        "marks": {"AAA": {"price_usd": 12.0}},
    }), encoding="utf-8")
    status = load_us_core_status(mode=_MODE, ledger_dir=tmp_path)
    assert status.last_run_date == "2026-08-03" and status.last_rebalance_month == "2026-08"
    assert status.last_run_at_utc == "2026-08-03T20:00:00+00:00"


# ── 5. KR 형제와의 계약 정합(드리프트 잠금) ────────────────────────────────────────────
def test_field_names_mirror_the_kr_core_book_contract():
    """통화 접미사만 다르고 **필드 이름·순서가 같다** — 두 시장 원장을 같은 자로 읽기 위한 대칭."""
    from trade.shared.contracts.core_book import CoreBook, CoreFill, CoreHolding

    def _norm(cls) -> list[str]:
        return [f.replace("_krw", "_X").replace("_usd", "_X") for f in cls.__dataclass_fields__]

    # US 는 등가중 집행이라 proposed_frac 이 없고(항상 target_frac 과 같은 값), 스크린 계보 3필드가
    # 더 있다. 나머지는 이름·순서가 동일해야 한다.
    assert [f for f in _norm(CoreFill) if f != "proposed_frac"] == [
        f for f in _norm(UsCoreFill) if f not in ("screen_asof", "screen_rank")
    ]
    assert _norm(CoreHolding) == _norm(UsCoreHolding)
    assert _norm(CoreBook) == _norm(UsCoreBook)


def test_us_contract_never_imports_the_kr_cost_kernel():
    """원화 수수료·증권거래세가 달러 체결에 침묵 적용되는 함정 차단(us_flow I절 함정 2·3)."""
    import ast
    from pathlib import Path

    src = Path(__file__).resolve().parents[2] / "trade" / "shared" / "contracts" / "us_core_book.py"
    tree = ast.parse(src.read_text(encoding="utf-8"), filename=str(src))
    mods: list[str] = []
    for node in ast.walk(tree):
        if isinstance(node, ast.Import):
            mods += [a.name for a in node.names]
        elif isinstance(node, ast.ImportFrom) and node.level == 0 and node.module:
            mods.append(node.module)
    assert "trade.shared.quant.cost_model" not in mods
    assert "trade.shared.utils.kr_tick" not in mods
    assert "trade.shared.quant.us_cost_model" in mods
    # 기저 계층 규율: 상위 레이어·us_trade 실행 계층을 끌어오지 않는다.
    assert not [m for m in mods if m.startswith(("us_trade", "dashboard", "surface"))]
