"""KP-3d core 체결 원장 계약 테스트 — 파일 접촉은 전부 tmp_path(전역 data/ 무접촉).

잠그는 계약:
  · **stop·1R 필드가 없다**(설계 §KP ⑦ core 종목별 스탑 금지 — 필드가 생기면 red)
  · 수량은 정수 주 · 가격/비용은 유한 · 사이드 allowlist · mode allowlist(portfolio_ledger 와 동일 집합)
  · 저널 = SSOT · 스냅샷 = 파생: ``fill_count`` 후퇴 금지 · 손상 스냅샷 덮어쓰기 금지
  · crash-tail(개행 없이 끊긴 마지막 줄)은 그 줄만 malformed · **중간** 손상은 전량 신뢰 불가
  · 재생은 저널이 자기일관일 때만(보유 없는 매도·초과 매도 = fail-loud)
  · 매수는 비용을 취득가에 얹고, 매도는 평균취득가를 유지하며 실현손익을 누적
  · 라이브 마크 판독: 나이 미상 = stale(신선으로 위장 금지)
"""
from __future__ import annotations

import json
from dataclasses import fields
from datetime import UTC, datetime, timedelta

import pytest

from stockbot.markets.kr.cost_model import DEFAULT_KR_COST
from stockbot.shared.contracts import core_book as cb
from stockbot.shared.contracts import portfolio_ledger as pl
from stockbot.shared.paths import core_book_path, core_fills_path, marks_path
from stockbot.shared.utils.atomic_json import write_json

MODE = "counterfactual"
NOW = datetime(2026, 8, 4, 5, 0, tzinfo=UTC)


def _fill(symbol="005930", *, side=cb.SIDE_BUY, qty=10, price=70_000.0, date="2026-08-04",
          cost=None, mode=MODE, reason="underweight_accumulate_to_target") -> cb.CoreFill:
    notional = qty * price
    return cb.CoreFill(
        symbol=symbol,
        side=side,
        qty=qty,
        price_krw=price,
        cost_krw=cb.leg_cost_krw(side, notional) if cost is None else cost,
        asof_utc=f"{date}T05:00:00+00:00",
        trade_date=date,
        reason=reason,
        mode=mode,
    )


# ══════════════════════════════════════════════════════════════════════════════════════
# 계약 형상 — 없는 것이 계약이다
# ══════════════════════════════════════════════════════════════════════════════════════

def test_core_fill_has_no_stop_or_risk_budget_field():
    """§KP ⑦ core 종목별 스탑 금지 — stop·1R 계열 필드가 생기면 설계가 바뀐 것이므로 red."""
    names = {f.name for f in fields(cb.CoreFill)} | {f.name for f in fields(cb.CoreHolding)}
    forbidden = {
        name for name in names
        if "stop" in name or name.startswith("r_") or "risk_budget" in name or "sl_" in name
    }
    assert not forbidden, (
        f"core 원장에 스탑/1R 계열 필드가 생겼다: {sorted(forbidden)} — "
        "설계 §KP ⑦(Kaminski-Lo)을 바꾸는 결정이지 필드 추가가 아니다"
    )


def test_core_book_mode_allowlist_matches_portfolio_ledger():
    """두 원장이 같은 파티션 디렉토리를 쓰므로 허용 모드가 갈리면 한쪽만 열리는 파티션이 생긴다."""
    assert cb.CORE_BOOK_MODES == pl.LEDGER_MODES


@pytest.mark.parametrize("kwargs", [
    {"qty": 0},
    {"qty": 1.5},
    {"qty": True},
    {"price": 0.0},
    {"price": float("inf")},
    {"side": "SHORT"},
    {"mode": "Live"},
    {"date": "2026-8-4"},
])
def test_core_fill_rejects_invalid_input(kwargs):
    with pytest.raises(cb.CoreBookError):
        _fill(**kwargs)


def test_core_fill_rejects_naive_timestamp_and_padded_symbol():
    with pytest.raises(cb.CoreBookError):
        cb.CoreFill(
            symbol="005930", side=cb.SIDE_BUY, qty=1, price_krw=1.0, cost_krw=0.0,
            asof_utc="2026-08-04T05:00:00", trade_date="2026-08-04", reason="x", mode=MODE,
        )
    with pytest.raises(cb.CoreBookError):
        _fill(symbol="005930 ")


def test_core_fill_round_trips_through_json():
    fill = _fill()
    assert cb.CoreFill.from_dict(json.loads(json.dumps(fill.to_dict()))) == fill


def test_core_fill_rejects_unknown_field_and_wrong_schema():
    payload = _fill().to_dict()
    with pytest.raises(cb.CoreBookError):
        cb.CoreFill.from_dict({**payload, "stop_price_krw": 1.0})
    with pytest.raises(cb.CoreBookError):
        cb.CoreFill.from_dict({**payload, "schema": "core_fill.v2"})


# ══════════════════════════════════════════════════════════════════════════════════════
# 비용·슬리피지
# ══════════════════════════════════════════════════════════════════════════════════════

def test_leg_cost_is_commission_for_buy_and_adds_tax_for_sell():
    notional = 1_000_000.0
    buy = cb.leg_cost_krw(cb.SIDE_BUY, notional)
    sell = cb.leg_cost_krw(cb.SIDE_SELL, notional)
    assert buy == pytest.approx(notional * DEFAULT_KR_COST.commission_rate_pct / 100.0)
    assert sell == pytest.approx(
        buy + notional * DEFAULT_KR_COST.tax_rate_pct / 100.0
    )
    assert sell > buy      # 매도가 비싸다 = 비대칭이 계약


def test_slippage_is_adverse_to_the_trade_direction():
    assert cb.apply_slippage(1000.0, cb.SIDE_BUY) > 1000.0
    assert cb.apply_slippage(1000.0, cb.SIDE_SELL) < 1000.0


# ══════════════════════════════════════════════════════════════════════════════════════
# 저널 재생 (회계 규약)
# ══════════════════════════════════════════════════════════════════════════════════════

def test_rebuild_folds_cost_into_average_and_keeps_it_on_sell():
    buy1 = _fill(qty=10, price=1000.0, date="2026-08-03")
    buy2 = _fill(qty=10, price=1200.0, date="2026-08-04")
    book = cb.rebuild_core_book_from_fills((buy1, buy2), mode=MODE)
    holding = book.by_symbol()["005930"]
    expected_cost = (
        buy1.notional_krw + buy1.cost_krw + buy2.notional_krw + buy2.cost_krw
    ) / 20
    assert holding.qty == 20
    assert holding.avg_cost_krw == pytest.approx(expected_cost, rel=1e-9)
    assert book.fill_count == 2

    sell = _fill(side=cb.SIDE_SELL, qty=5, price=1500.0, date="2026-08-05")
    after = cb.rebuild_core_book_from_fills((buy1, buy2, sell), mode=MODE)
    remaining = after.by_symbol()["005930"]
    assert remaining.qty == 15
    # 평균취득가는 남은 주식의 것이라 매도로 변하지 않는다.
    assert remaining.avg_cost_krw == pytest.approx(holding.avg_cost_krw, rel=1e-9)
    assert after.realized_net_krw == pytest.approx(
        sell.notional_krw - holding.avg_cost_krw * 5 - sell.cost_krw, rel=1e-9
    )


def test_rebuild_drops_symbol_when_fully_sold():
    buy = _fill(qty=5, price=1000.0)
    sell = _fill(side=cb.SIDE_SELL, qty=5, price=1100.0)
    book = cb.rebuild_core_book_from_fills((buy, sell), mode=MODE)
    assert book.holdings == ()       # 0주 보유 행을 남기지 않는다
    assert book.fill_count == 2


@pytest.mark.parametrize("sequence,message", [
    (("sell_only",), "보유가 없는데 매도"),
    (("buy", "oversell"), "보유"),
])
def test_rebuild_is_fail_loud_on_self_contradictory_journal(sequence, message):
    fills = []
    for step in sequence:
        if step == "sell_only":
            fills.append(_fill(side=cb.SIDE_SELL, qty=1, price=1000.0))
        elif step == "buy":
            fills.append(_fill(qty=1, price=1000.0))
        else:
            fills.append(_fill(side=cb.SIDE_SELL, qty=99, price=1000.0))
    with pytest.raises(cb.CoreBookError) as exc:
        cb.rebuild_core_book_from_fills(tuple(fills), mode=MODE)
    assert message in str(exc.value)


def test_rebuild_rejects_foreign_partition_fills():
    with pytest.raises(cb.CoreBookError):
        cb.rebuild_core_book_from_fills((_fill(mode="live"),), mode=MODE)


def test_monthly_traded_notional_splits_by_trade_date_not_utc_stamp():
    august = _fill(qty=10, price=1000.0, date="2026-08-04")
    july = _fill(qty=5, price=1000.0, date="2026-07-31")
    sold = _fill(side=cb.SIDE_SELL, qty=2, price=2000.0, date="2026-08-10")
    bought_krw, sold_krw = cb.monthly_traded_notional_krw((august, july, sold), year_month="2026-08")
    assert bought_krw == pytest.approx(10_000.0)
    assert sold_krw == pytest.approx(4_000.0)
    with pytest.raises(cb.CoreBookError):
        cb.monthly_traded_notional_krw((august,), year_month="2026-8")


# ══════════════════════════════════════════════════════════════════════════════════════
# 영속 (저널 append-only · 스냅샷 파생)
# ══════════════════════════════════════════════════════════════════════════════════════

def test_append_and_load_round_trip(tmp_path):
    fill = _fill()
    path = cb.append_core_fill(fill, ledger_dir=tmp_path)
    assert path == core_fills_path(tmp_path, mode=MODE)
    log = cb.load_core_fills(mode=MODE, ledger_dir=tmp_path)
    assert log.fills == (fill,)
    assert log.trustworthy


def test_load_core_fills_missing_file_is_empty_not_error(tmp_path):
    log = cb.load_core_fills(mode=MODE, ledger_dir=tmp_path)
    assert log.fills == () and log.error is None and log.trustworthy


def test_crash_tail_counts_only_the_truncated_line(tmp_path):
    cb.append_core_fill(_fill(), ledger_dir=tmp_path)
    path = core_fills_path(tmp_path, mode=MODE)
    with path.open("a", encoding="utf-8") as fh:
        fh.write('{"schema": "core_fill.v1", "symbol": "0059')   # 개행 없이 절단
    log = cb.load_core_fills(mode=MODE, ledger_dir=tmp_path)
    assert len(log.fills) == 1
    assert log.malformed == 1
    assert not log.trustworthy       # fail-closed — 집행기가 이 상태에서 append 하지 않는다


def test_mid_file_corruption_refuses_partial_parse(tmp_path):
    cb.append_core_fill(_fill(), ledger_dir=tmp_path)
    cb.append_core_fill(_fill(symbol="000660"), ledger_dir=tmp_path)
    path = core_fills_path(tmp_path, mode=MODE)
    lines = path.read_text(encoding="utf-8").splitlines()
    path.write_text("{broken\n" + "\n".join(lines) + "\n", encoding="utf-8")
    log = cb.load_core_fills(mode=MODE, ledger_dir=tmp_path)
    assert log.error is not None and log.fills == ()


def test_foreign_partition_lines_are_counted_not_mixed(tmp_path):
    cb.append_core_fill(_fill(), ledger_dir=tmp_path)
    # 다른 파티션 사건을 같은 파일에 억지로 넣는다(수동 손상 재현).
    path = core_fills_path(tmp_path, mode=MODE)
    with path.open("a", encoding="utf-8") as fh:
        fh.write(json.dumps(_fill(mode="live").to_dict(), ensure_ascii=False) + "\n")
    log = cb.load_core_fills(mode=MODE, ledger_dir=tmp_path)
    assert len(log.fills) == 1 and log.mode_mismatch == 1 and not log.trustworthy


def test_save_core_book_rejects_fill_count_regression(tmp_path):
    book = cb.rebuild_core_book_from_fills((_fill(), _fill(symbol="000660")), mode=MODE)
    cb.save_core_book(book, ledger_dir=tmp_path)
    behind = cb.rebuild_core_book_from_fills((_fill(),), mode=MODE)
    with pytest.raises(cb.CoreBookError):
        cb.save_core_book(behind, ledger_dir=tmp_path)


def test_save_core_book_refuses_to_overwrite_a_corrupt_snapshot(tmp_path):
    path = core_book_path(tmp_path, mode=MODE)
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text("{not json", encoding="utf-8")
    read = cb.load_core_book(mode=MODE, ledger_dir=tmp_path)
    assert read.status == cb.CORE_BOOK_UNREADABLE
    with pytest.raises(cb.CoreBookError):
        cb.save_core_book(
            cb.rebuild_core_book_from_fills((_fill(),), mode=MODE), ledger_dir=tmp_path
        )


def test_load_core_book_missing_is_not_unreadable(tmp_path):
    read = cb.load_core_book(mode=MODE, ledger_dir=tmp_path)
    assert read.status == cb.CORE_BOOK_MISSING and read.book is None and read.error is None


def test_load_core_book_detects_partition_mismatch(tmp_path):
    book = cb.rebuild_core_book_from_fills((_fill(mode="live"),), mode="live")
    write_json(core_book_path(tmp_path, mode=MODE), book.to_dict())
    read = cb.load_core_book(mode=MODE, ledger_dir=tmp_path)
    assert read.status == cb.CORE_BOOK_UNREADABLE and "mode" in (read.error or "")


# ══════════════════════════════════════════════════════════════════════════════════════
# 마크 판독 · 보유 평가 · 합산
# ══════════════════════════════════════════════════════════════════════════════════════

def _write_marks(state_dir, marks):
    write_json(marks_path(state_dir), {"version": 1, "marks": marks})


def test_read_live_marks_flags_stale_and_unknown_age(tmp_path):
    fresh = (NOW - timedelta(seconds=10)).isoformat()
    old = (NOW - timedelta(seconds=3600)).isoformat()
    _write_marks(tmp_path, {
        "005930": {"price": 70000, "at": fresh},
        "000660": {"price": 200000, "at": old},
        "035420": {"price": 150000},                 # 나이 미상
        "junk": {"price": -1, "at": fresh},          # 음수 = 값이 아니다
    })
    marks = cb.read_live_marks(tmp_path, now=NOW)
    assert marks["005930"].stale is False
    assert marks["000660"].stale is True
    assert marks["035420"].stale is True             # 모르는 나이를 신선으로 강등하지 않는다
    assert "junk" not in marks


def test_read_live_marks_missing_file_is_empty(tmp_path):
    assert cb.read_live_marks(tmp_path, now=NOW) == {}


def test_core_holdings_value_falls_back_to_cost_and_counts_unmarked():
    book = cb.rebuild_core_book_from_fills(
        (_fill(symbol="005930", qty=10, price=1000.0), _fill(symbol="000660", qty=5, price=2000.0)),
        mode=MODE,
    )
    values, cost, unmarked = cb.core_holdings_value_by_symbol(book, {"005930": 1500.0})
    holdings = book.by_symbol()
    assert values["005930"] == pytest.approx(15_000.0)
    assert values["000660"] == pytest.approx(holdings["000660"].cost_basis_krw)
    assert unmarked == 1
    assert cost == pytest.approx(
        holdings["005930"].cost_basis_krw + holdings["000660"].cost_basis_krw
    )


def test_core_holdings_value_of_none_book_is_empty():
    assert cb.core_holdings_value_by_symbol(None, {"005930": 1.0}) == ({}, 0.0, 0)


def test_merge_position_values_sums_same_symbol_and_keeps_the_sleeve_split():
    """합산과 분해를 **함께** 낸다 — 트림은 core 축, 매수 억제는 합산 축(비대칭이 설계)."""
    merged = cb.merge_position_values({"B": 1.0, "A": 2.0}, {"A": 3.0})
    assert merged.total == {"A": 5.0, "B": 1.0}
    assert list(merged.total) == ["A", "B"]
    assert merged.satellite == {"A": 2.0, "B": 1.0}
    assert merged.core == {"A": 3.0}


@pytest.mark.parametrize("bad", [
    {"005930": -1.0},
    {"005930": float("nan")},
    {"005930": "많이"},
    {"005930": True},
    {"": 1.0},
])
def test_merge_position_values_is_fail_loud_on_bad_input(bad):
    """조용히 건너뛰면 그 종목이 빠진 합계로 비중이 부풀려진다(compute_drift 규약 대칭 — CR-22)."""
    with pytest.raises(cb.CoreBookError):
        cb.merge_position_values(bad, {})
    with pytest.raises(cb.CoreBookError):
        cb.merge_position_values({}, bad)


def test_merge_position_values_with_no_parts_is_empty():
    merged = cb.merge_position_values()
    assert merged.total == {} and merged.satellite == {} and merged.core == {}


# ══════════════════════════════════════════════════════════════════════════════════════
# KP-3d 검수 수리 — fill_id · 비용 검증 · 필수 필드 · 멱등 저장 · 저널 락
# ══════════════════════════════════════════════════════════════════════════════════════

def test_fill_id_is_deterministic_per_trade_date_and_symbol():
    """재실행 dedup 의 근거 — 같은 입력이면 같은 id(uuid 면 판정 자체가 불가능하다)."""
    existing = (_fill(symbol="005930", date="2026-08-04"),)
    assert cb.next_fill_id(existing, trade_date="2026-08-04", symbol="005930") == (
        "2026-08-04-005930-1"
    )
    assert cb.next_fill_id(existing, trade_date="2026-08-04", symbol="000660") == (
        "2026-08-04-000660-0"
    )
    assert cb.next_fill_id(existing, trade_date="2026-08-05", symbol="005930") == (
        "2026-08-05-005930-0"
    )


def test_fill_id_must_match_its_trade_date_and_symbol():
    with pytest.raises(cb.CoreBookError, match="fill_id"):
        cb.CoreFill(
            symbol="005930", side=cb.SIDE_BUY, qty=1, price_krw=1000.0,
            cost_krw=cb.leg_cost_krw(cb.SIDE_BUY, 1000.0),
            asof_utc="2026-08-04T05:00:00+00:00", trade_date="2026-08-04",
            reason="x", mode=MODE, fill_id="2026-08-05-000660-0",
        )


def test_append_rejects_a_cost_that_does_not_match_the_model(tmp_path):
    """틀린 비용은 평단·실현손익을 조용히 오염시킨다 — 원장에 들어가기 전에 막는다."""
    bad = _fill(qty=10, price=1000.0, cost=0.0)
    with pytest.raises(cb.CoreBookError, match="비용 모델"):
        cb.append_core_fill(bad, ledger_dir=tmp_path)
    assert not core_fills_path(tmp_path, mode=MODE).exists()


def test_reading_an_old_fill_with_a_different_cost_rate_still_parses():
    """세율이 개정돼도 **구 체결은 그대로 읽힌다** — 판독에 비용 검증을 걸지 않는 이유."""
    payload = _fill(qty=10, price=1000.0).to_dict()
    payload["cost_krw"] = 999.0          # 현행 모델과 다른 값(구 세율 가정)
    parsed = cb.CoreFill.from_dict(payload)
    assert parsed.cost_krw == 999.0


@pytest.mark.parametrize("missing", ["holdings", "realized_net_krw"])
def test_core_book_required_fields_are_not_downgraded_to_zero(tmp_path, missing):
    """필수 블록 부재는 "보유 0" 이 아니라 **판독 불가**다(사라진 보유가 재생으로 확정되는 것 방지)."""
    payload = cb.rebuild_core_book_from_fills((_fill(),), mode=MODE).to_dict()
    payload.pop(missing)
    write_json(core_book_path(tmp_path, mode=MODE), payload)
    read = cb.load_core_book(mode=MODE, ledger_dir=tmp_path)
    assert read.status == cb.CORE_BOOK_UNREADABLE and missing in (read.error or "")


def test_same_fill_count_with_different_holdings_is_refused(tmp_path):
    """같은 저널 줄 수인데 보유가 다르면 둘 중 하나가 틀렸다 — 조용히 덮어쓰지 않는다."""
    first = cb.rebuild_core_book_from_fills((_fill(symbol="005930"),), mode=MODE)
    cb.save_core_book(first, ledger_dir=tmp_path)
    other = cb.rebuild_core_book_from_fills((_fill(symbol="000660"),), mode=MODE)
    assert other.fill_count == first.fill_count
    with pytest.raises(cb.CoreBookError, match="다른 보유"):
        cb.save_core_book(other, ledger_dir=tmp_path)


def test_identical_replay_is_idempotent_even_with_a_new_stamp(tmp_path):
    """같은 저널의 재생은 **멱등** — 재생 시각(asof)만 달라도 재저장이 막히면 자가 치유가 죽는다."""
    fills = (_fill(),)
    cb.save_core_book(
        cb.rebuild_core_book_from_fills(fills, mode=MODE, asof_utc="2026-08-04T01:00:00+00:00"),
        ledger_dir=tmp_path,
    )
    cb.save_core_book(
        cb.rebuild_core_book_from_fills(fills, mode=MODE, asof_utc="2026-08-04T09:00:00+00:00"),
        ledger_dir=tmp_path,
    )
    assert cb.load_core_book(mode=MODE, ledger_dir=tmp_path).book.fill_count == 1


def test_concurrent_core_appends_never_interleave_a_line(tmp_path):
    """두 스레드가 동시에 append 해도 모든 줄이 온전하다(저널 락 — portfolio_events 동형)."""
    import threading

    total = 40

    def _writer(prefix: str) -> None:
        for index in range(total):
            cb.append_core_fill(
                _fill(symbol=f"{prefix}{index:04d}", qty=10, price=1000.0),
                ledger_dir=tmp_path,
            )

    threads = [threading.Thread(target=_writer, args=(p,)) for p in ("A", "B")]
    for thread in threads:
        thread.start()
    for thread in threads:
        thread.join()

    log = cb.load_core_fills(mode=MODE, ledger_dir=tmp_path)
    assert log.error is None and log.malformed == 0 and log.trustworthy
    assert len(log.fills) == total * 2
