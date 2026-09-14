"""KP-2 일별 시가평가 자본곡선 producer 계약 테스트 — 네트워크 0·전역 파일 미접촉(tmp_path).

잠그는 계약:
  · equity 산식(명목 + 실현 net + 미실현 mark)과 보유 가치 항등식(취득가 + 미실현)
  · 마크 결손 보유는 **취득가 평가 + 카운트**(날조 마크 금지)이고, **판독 불가** 보유는 행 자체를 안 만든다
  · 소스 결손(book 부재/손상·실현 누적 결손·명목자본 미확보) → 행 없음 + 사유(0 강등 금지)
  · 같은 날짜 재기록 = 갱신(중복 행 구조적 불가) · 값 동일 = write 0 · 최소 간격 스로틀
  · 손상된 원장은 덮어쓰지 않는다(과거 유실 방지)
  · shadow_book 파일명 SSOT drift lock(paths ↔ shadow_lifecycle ↔ surface_export ↔ dashboard)
  · **KP-2a 정합 센서**(2026-08-03 실사고): book 증분 누적기 ↔ 청산 저널 대조 — 누락을 GAP 으로
    표면화하되 값은 손대지 않는다 · CORRECTION 무효화 반영 · 판정 불가는 MATCH 로 강등 금지
  · **KP-2a 수리 스크립트**: 러너 가동 중 거부 · dry-run 무접촉 · 백업 후 저널 재계산 적용
"""
from __future__ import annotations

import dataclasses
import importlib.util
import json
import sys
from datetime import UTC, datetime, timedelta
from pathlib import Path

import pytest

from stockbot.portfolio import equity_curve as ec
from stockbot.shared.contracts.trade_journal import (
    ClosedOutcome,
    EntrySnapshot,
    ExitReason,
    ExitTier,
    Market,
    TradeEvent,
    TradeEventType,
    TradeSide,
)
from stockbot.shared.quant.trade_attribution import PnlAttribution
from stockbot.shared.utils.atomic_json import write_json

_KST_OFFSET = timedelta(hours=9)
_REPO_ROOT = Path(__file__).resolve().parents[2]
_REPAIR_SCRIPT = _REPO_ROOT / "scripts" / "ops" / "repair_shadow_book_realized.py"


def _at(kst: str) -> datetime:
    """'2026-08-02 14:00' (KST) → UTC aware datetime."""
    naive = datetime.strptime(kst, "%Y-%m-%d %H:%M")
    return (naive - _KST_OFFSET).replace(tzinfo=UTC)


@pytest.fixture(autouse=True)
def _fresh_journal_cache():
    """저널 합계 캐시를 테스트마다 비운다(tmp 디렉토리 재사용·같은 mtime 경합 배제)."""
    ec.clear_journal_total_cache()
    yield
    ec.clear_journal_total_cache()


def _position(symbol: str, *, entry: float, qty: int, last_seen: float | None) -> dict:
    """shadow_book.json 의 포지션 레코드 형상(shadow_lifecycle._persist 계약의 소비 부분)."""
    return {
        "position": {"symbol": symbol, "entry_price": entry, "qty_open": qty,
                     "qty_initial": qty, "state": "initial_risk"},
        "trade_id": f"t-{symbol}",
        "last_seen_price": last_seen,
    }


def _write_book(tmp_path, *, realized: float | None, positions: dict | None = None):
    book: dict = {"version": 2, "positions": positions or {}, "pending_limits": {}, "plans": {}}
    equity: dict = {"realized_net_today_krw": 0.0, "peak_equity_krw": 1.0}
    if realized is not None:
        equity["realized_net_total_krw"] = realized
    book["equity"] = equity
    path = tmp_path / "counterfactual" / "shadow_book.json"
    write_json(path, book)
    return path


def _record(tmp_path, *, book_path, now, base=20_000_000.0, min_interval=0.0):
    return ec.record_equity_point(
        book_path=book_path,
        curve_path=tmp_path / "equity_curve" / "counterfactual.json",
        mode="counterfactual",
        equity_base_krw=base,
        now=now,
        min_interval_sec=min_interval,
    )


def _closed_events(trade_id: str, *, exit_day: str, net: float | None, gross: float | None = None):
    """청산 1건의 저널 이벤트(ENTRY_SNAPSHOT + TRADE_CLOSED) — 러너 sink 가 쓰는 payload 계약 그대로."""
    entry_ts = f"{exit_day}T00:30:00+00:00"
    exit_ts = f"{exit_day}T05:00:00+00:00"
    entry = EntrySnapshot(
        trade_id=trade_id, symbol="005930", market=Market.KOSPI, side=TradeSide.LONG,
        entry_decision_ts=entry_ts, target_qty=10, entry_avg_fill_price_krw=1_000.0,
        initial_stop_price_krw=900.0, initial_risk_per_share_krw=100.0,
    )
    outcome = ClosedOutcome(
        exit_reason=ExitReason.TAKE_PROFIT, exit_tier=ExitTier.FINAL, closed_qty=10,
        exit_decision_ts=exit_ts,
        pnl=PnlAttribution(
            realized_gross_pnl_krw=gross if gross is not None else net,
            realized_net_pnl_krw=net,
            realized_r_multiple=(net / 1_000.0) if net is not None else None,
        ),
    )
    return [
        TradeEvent(event_id=f"{trade_id}-entry", event_type=TradeEventType.ENTRY_SNAPSHOT,
                   trade_id=trade_id, ts=entry_ts, payload=entry.to_dict()),
        TradeEvent(event_id=f"{trade_id}-close", event_type=TradeEventType.TRADE_CLOSED,
                   trade_id=trade_id, ts=exit_ts, payload=outcome.to_dict()),
    ]


def _write_journal(tmp_path, events, *, filename="trade_events-2026-07-02.jsonl", append=False):
    """청산 저널을 shadow_book 과 **같은 파티션 디렉토리**에 쓴다(러너 writer 배치와 동일)."""
    partition = tmp_path / "counterfactual"
    partition.mkdir(parents=True, exist_ok=True)
    body = "".join(json.dumps(e.to_dict(), ensure_ascii=False) + "\n" for e in events)
    path = partition / filename
    with open(path, "a" if append else "w", encoding="utf-8") as out:
        out.write(body)
    return partition


# ══════════════════════════════════════════════════════════════════════════════════════
# 1. equity 산식
# ══════════════════════════════════════════════════════════════════════════════════════

def test_equity_is_nominal_plus_realized_plus_unrealized_mark(tmp_path):
    book_path = _write_book(tmp_path, realized=-151_463.69, positions={
        "439960|S10": _position("439960", entry=14_365.0, qty=6, last_seen=14_740.0),
    })
    result = _record(tmp_path, book_path=book_path, now=_at("2026-08-02 23:36"))
    point = result.point

    assert result.status == ec.STATUS_WRITTEN
    assert point.basis == ec.BASIS_MARK_TO_MARKET_EQUITY
    # 미실현 = (14740-14365)*6 = 2250 · 취득가 = 14365*6 = 86190 · 보유가치 = 14740*6 = 88440
    assert point.unrealized_pnl_krw == 2_250.0
    assert point.cost_basis_krw == 86_190.0
    assert point.open_positions_value_krw == 88_440.0
    assert point.equity_krw == round(20_000_000.0 - 151_463.69 + 2_250.0, 4)
    assert point.realized_net_total_krw == -151_463.69
    assert (point.position_count, point.unmarked_position_count) == (1, 0)
    assert point.date == "2026-08-02"          # KST 거래일
    assert point.mark_asof is not None         # book 영속 시각(마크 신선도 상한)


def test_open_value_equals_cost_basis_plus_unrealized_for_every_position(tmp_path):
    """항등식 lock: 보유가치 = 취득가 합 + 미실현. 마크 없는 보유는 자동으로 취득가에 머문다
    (= gross 노출 게이트의 last_seen→entry 폴백과 **같은 값**)."""
    book_path = _write_book(tmp_path, realized=0.0, positions={
        "a|S1": _position("000100", entry=1_000.0, qty=10, last_seen=1_100.0),
        "b|S2": _position("000200", entry=2_000.0, qty=5, last_seen=None),   # 마크 결손
    })
    point = _record(tmp_path, book_path=book_path, now=_at("2026-08-03 16:00")).point

    assert point.unrealized_pnl_krw == 1_000.0                    # 마크 있는 보유만
    assert point.cost_basis_krw == 10_000.0 + 10_000.0
    assert point.open_positions_value_krw == point.cost_basis_krw + point.unrealized_pnl_krw
    assert point.open_positions_value_krw == 1_100.0 * 10 + 2_000.0 * 5
    assert point.unmarked_position_count == 1                     # 취득가 평가 사실을 숨기지 않는다


def test_no_positions_is_a_valid_row_not_a_blank(tmp_path):
    book_path = _write_book(tmp_path, realized=1_234.5)
    point = _record(tmp_path, book_path=book_path, now=_at("2026-08-02 16:00")).point

    assert (point.position_count, point.unrealized_pnl_krw, point.open_positions_value_krw) == (0, 0.0, 0.0)
    assert point.equity_krw == 20_000_000.0 + 1_234.5


def test_intraday_flag_marks_a_provisional_row(tmp_path):
    book_path = _write_book(tmp_path, realized=0.0)
    curve = tmp_path / "equity_curve" / "counterfactual.json"

    assert ec.is_intraday_record(_at("2026-08-03 11:00")) is True      # 월요일 장중
    assert ec.is_intraday_record(_at("2026-08-03 15:30")) is False     # 마감 동시호가 완료
    assert ec.is_intraday_record(_at("2026-08-02 11:00")) is False     # 일요일 = 세션 없음

    intraday = ec.record_equity_point(
        book_path=book_path, curve_path=curve, mode="counterfactual",
        equity_base_krw=1_000.0, now=_at("2026-08-03 11:00"), min_interval_sec=0.0,
    )
    assert intraday.point.intraday is True


# ══════════════════════════════════════════════════════════════════════════════════════
# 2. 소스 결손 = 행 없음 + 사유 (0 강등 금지)
# ══════════════════════════════════════════════════════════════════════════════════════

def test_missing_book_writes_no_row(tmp_path):
    result = _record(tmp_path, book_path=tmp_path / "nope.json", now=_at("2026-08-02 16:00"))

    assert result.status == ec.STATUS_SKIPPED
    assert "부재" in result.reason
    assert not (tmp_path / "equity_curve" / "counterfactual.json").exists()


def test_corrupt_book_writes_no_row(tmp_path):
    path = tmp_path / "counterfactual" / "shadow_book.json"
    path.parent.mkdir(parents=True)
    path.write_text("{ broken", encoding="utf-8")
    result = _record(tmp_path, book_path=path, now=_at("2026-08-02 16:00"))

    assert result.status == ec.STATUS_SKIPPED and "손상" in result.reason


def test_missing_realized_total_is_not_treated_as_zero(tmp_path):
    """실현 누적이 없으면 자본을 모른다 — 0 으로 가정하고 그럴듯한 행을 쓰지 않는다."""
    book_path = _write_book(tmp_path, realized=None)
    result = _record(tmp_path, book_path=book_path, now=_at("2026-08-02 16:00"))

    assert result.status == ec.STATUS_SKIPPED and "realized_net_total_krw" in result.reason


def test_unparseable_position_blocks_the_row_instead_of_undercounting(tmp_path):
    """보유 1건이라도 판독 불가면 합계가 조용히 과소계상된다 → 행을 만들지 않는다."""
    book_path = _write_book(tmp_path, realized=0.0, positions={
        "a|S1": _position("000100", entry=1_000.0, qty=10, last_seen=1_100.0),
        "b|S2": {"position": {"symbol": "000200", "qty_open": 5}, "last_seen_price": 2_000.0},
    })
    result = _record(tmp_path, book_path=book_path, now=_at("2026-08-02 16:00"))

    assert result.status == ec.STATUS_SKIPPED and "판독 불가" in result.reason


def test_missing_nominal_equity_writes_no_row(tmp_path):
    book_path = _write_book(tmp_path, realized=0.0)
    result = _record(tmp_path, book_path=book_path, now=_at("2026-08-02 16:00"), base=None)

    assert result.status == ec.STATUS_SKIPPED and "명목자본" in result.reason


# ══════════════════════════════════════════════════════════════════════════════════════
# 3. 원장 append/갱신/중복 금지
# ══════════════════════════════════════════════════════════════════════════════════════

def test_each_day_appends_one_row_in_date_order(tmp_path):
    curve = tmp_path / "equity_curve" / "counterfactual.json"
    for day, realized in (("2026-08-03", 100.0), ("2026-08-04", 250.0), ("2026-08-05", -50.0)):
        book_path = _write_book(tmp_path, realized=realized)
        ec.record_equity_point(
            book_path=book_path, curve_path=curve, mode="counterfactual",
            equity_base_krw=1_000.0, now=_at(f"{day} 16:00"), min_interval_sec=0.0,
        )
    ledger = ec.load_equity_curve(curve)

    assert [p.date for p in ledger.rows] == ["2026-08-03", "2026-08-04", "2026-08-05"]
    assert [p.equity_krw for p in ledger.rows] == [1_100.0, 1_250.0, 950.0]
    assert ledger.error is None and ledger.malformed == 0


def test_same_date_rerecord_updates_instead_of_duplicating(tmp_path):
    curve = tmp_path / "equity_curve" / "counterfactual.json"
    first = ec.record_equity_point(
        book_path=_write_book(tmp_path, realized=100.0), curve_path=curve, mode="counterfactual",
        equity_base_krw=1_000.0, now=_at("2026-08-03 11:00"), min_interval_sec=0.0,
    )
    second = ec.record_equity_point(
        book_path=_write_book(tmp_path, realized=300.0), curve_path=curve, mode="counterfactual",
        equity_base_krw=1_000.0, now=_at("2026-08-03 16:00"), min_interval_sec=0.0,
    )
    ledger = ec.load_equity_curve(curve)
    raw = json.loads(curve.read_text(encoding="utf-8"))

    assert first.status == second.status == ec.STATUS_WRITTEN
    assert first.point.intraday is True and second.point.intraday is False
    assert len(ledger.rows) == 1 and ledger.rows[0].equity_krw == 1_300.0
    assert list(raw["days"]) == ["2026-08-03"]          # 일자 키 = 중복 행 구조적 불가
    assert raw["schema"] == ec.EQUITY_CURVE_SCHEMA and raw["mode"] == "counterfactual"


def test_unchanged_values_do_not_rewrite_the_ledger(tmp_path):
    curve = tmp_path / "equity_curve" / "counterfactual.json"
    book_path = _write_book(tmp_path, realized=100.0)
    ec.record_equity_point(
        book_path=book_path, curve_path=curve, mode="counterfactual",
        equity_base_krw=1_000.0, now=_at("2026-08-03 16:00"), min_interval_sec=0.0,
    )
    before = curve.read_text(encoding="utf-8")
    again = ec.record_equity_point(
        book_path=book_path, curve_path=curve, mode="counterfactual",
        equity_base_krw=1_000.0, now=_at("2026-08-03 17:30"), min_interval_sec=0.0,
    )

    assert again.status == ec.STATUS_UNCHANGED
    assert curve.read_text(encoding="utf-8") == before      # 파일 바이트 그대로


def test_minimum_interval_throttles_intraday_rewrites(tmp_path):
    curve = tmp_path / "equity_curve" / "counterfactual.json"
    ec.record_equity_point(
        book_path=_write_book(tmp_path, realized=100.0), curve_path=curve, mode="counterfactual",
        equity_base_krw=1_000.0, now=_at("2026-08-03 11:00"), min_interval_sec=300.0,
    )
    throttled = ec.record_equity_point(
        book_path=_write_book(tmp_path, realized=180.0), curve_path=curve, mode="counterfactual",
        equity_base_krw=1_000.0, now=_at("2026-08-03 11:02"), min_interval_sec=300.0,
    )
    passed = ec.record_equity_point(
        book_path=_write_book(tmp_path, realized=180.0), curve_path=curve, mode="counterfactual",
        equity_base_krw=1_000.0, now=_at("2026-08-03 11:10"), min_interval_sec=300.0,
    )

    assert throttled.status == ec.STATUS_THROTTLED
    assert passed.status == ec.STATUS_WRITTEN
    assert ec.load_equity_curve(curve).rows[0].equity_krw == 1_180.0


def test_a_corrupt_ledger_is_never_overwritten(tmp_path):
    """새 행을 얹느라 손상 파일을 덮어쓰면 그 순간 과거가 사라진다 — 멈추고 사유를 낸다."""
    curve = tmp_path / "equity_curve" / "counterfactual.json"
    curve.parent.mkdir(parents=True)
    curve.write_text("{ broken", encoding="utf-8")
    result = ec.record_equity_point(
        book_path=_write_book(tmp_path, realized=100.0), curve_path=curve, mode="counterfactual",
        equity_base_krw=1_000.0, now=_at("2026-08-03 16:00"), min_interval_sec=0.0,
    )

    assert result.status == ec.STATUS_SKIPPED and "덮어쓰지 않는다" in result.reason
    assert curve.read_text(encoding="utf-8") == "{ broken"


def test_malformed_rows_are_skipped_and_counted_not_hidden(tmp_path):
    curve = tmp_path / "equity_curve" / "counterfactual.json"
    write_json(curve, {
        "schema": ec.EQUITY_CURVE_SCHEMA, "mode": "counterfactual",
        "days": {
            "2026-08-03": {"date": "2026-08-03", "mode": "counterfactual",
                           "basis": ec.BASIS_MARK_TO_MARKET_EQUITY, "equity_krw": 1_100.0,
                           "equity_base_krw": 1_000.0, "realized_net_total_krw": 100.0,
                           "open_positions_value_krw": 0.0, "unrealized_pnl_krw": 0.0,
                           "cost_basis_krw": 0.0, "position_count": 0,
                           "unmarked_position_count": 0, "mark_asof": None, "intraday": False,
                           "recorded_at_utc": "2026-08-03T07:00:00+00:00"},
            "2026-08-04": {"date": "2026-08-04", "equity_krw": None},   # 값 결손
        },
    })
    ledger = ec.load_equity_curve(curve)

    assert [p.date for p in ledger.rows] == ["2026-08-03"]
    assert ledger.malformed == 1 and ledger.error is None


def test_ledger_absence_is_an_empty_curve_not_an_error(tmp_path):
    ledger = ec.load_equity_curve(tmp_path / "never" / "written.json")
    assert ledger.rows == () and ledger.error is None


# ══════════════════════════════════════════════════════════════════════════════════════
# 3-b. 종목별 비중 분해 (KP-2b — 목표비중 원장이 대조할 실제 구성)
# ══════════════════════════════════════════════════════════════════════════════════════

def test_position_weights_decompose_the_open_value_by_symbol(tmp_path):
    book_path = _write_book(tmp_path, realized=0.0, positions={
        "a|S1": _position("000100", entry=1_000.0, qty=10, last_seen=1_100.0),
        "b|S2": _position("000200", entry=2_000.0, qty=5, last_seen=None),   # 마크 결손 = 취득가
    })
    point = _record(tmp_path, book_path=book_path, now=_at("2026-08-03 16:00"), base=100_000.0).point

    # 마크 있는 보유는 마크 평가, 없는 보유는 취득가 — open_positions_value 와 **같은 폴백**.
    assert point.position_weights == (
        ("000100", 11_000.0, round(11_000.0 / point.equity_krw, 8)),
        ("000200", 10_000.0, round(10_000.0 / point.equity_krw, 8)),
    )
    # 항등식은 반올림 전 값에서 정확하고, 저장된 값끼리는 4자리 반올림 잔차만큼 어긋날 수 있다.
    assert sum(value for _s, value, _w in point.position_weights) == pytest.approx(
        point.open_positions_value_krw, abs=1e-4
    )
    assert sum(w for _s, _v, w in point.position_weights) == pytest.approx(
        point.open_positions_value_krw / point.equity_krw, abs=1e-7
    )


def test_position_weights_aggregate_multiple_sleeves_of_one_symbol(tmp_path):
    """같은 종목의 DAY·SWING 포지션은 한 비중으로 합산된다(포트폴리오 비중은 종목 단위)."""
    book_path = _write_book(tmp_path, realized=0.0, positions={
        "005930|DAY": _position("005930", entry=70_000.0, qty=1, last_seen=80_000.0),
        "005930|SWING": _position("005930", entry=60_000.0, qty=2, last_seen=80_000.0),
    })
    point = _record(tmp_path, book_path=book_path, now=_at("2026-08-03 16:00"), base=1_000_000.0).point

    assert [symbol for symbol, _v, _w in point.position_weights] == ["005930"]
    assert point.position_weights[0][1] == 240_000.0        # 80,000 x 3
    assert point.position_count == 2                         # 포지션 수는 그대로 2건


def test_position_weights_are_empty_when_equity_is_not_positive(tmp_path):
    """자본이 0 이하면 비중이 정의되지 않는다 — 0 으로 채우지 않고 비운다."""
    book_path = _write_book(tmp_path, realized=-1_000.0, positions={
        "a|S1": _position("000100", entry=100.0, qty=1, last_seen=100.0),
    })
    point = _record(tmp_path, book_path=book_path, now=_at("2026-08-03 16:00"), base=1_000.0).point

    assert point.equity_krw == 0.0 and point.position_weights == ()


def test_rows_written_before_position_weights_existed_still_load():
    """구 행에는 필드가 없다 — 없다고 자본 행을 버리지 않는다(하위호환)."""
    legacy = {
        "date": "2026-08-01", "mode": "counterfactual",
        "basis": ec.BASIS_MARK_TO_MARKET_EQUITY, "equity_krw": 1_100.0,
        "equity_base_krw": 1_000.0, "realized_net_total_krw": 100.0,
        "open_positions_value_krw": 0.0, "unrealized_pnl_krw": 0.0, "cost_basis_krw": 0.0,
        "position_count": 0, "unmarked_position_count": 0, "mark_asof": None,
        "intraday": False, "recorded_at_utc": "2026-08-01T07:00:00+00:00",
    }
    point = ec.EquityPoint.from_dict(legacy)

    assert point is not None and point.position_weights == ()
    assert ec.EquityPoint.from_dict(point.to_dict()) == point          # round-trip
    # JSON 왕복(tuple → list → tuple)도 같은 값이어야 한다.
    composed = ec.EquityPoint.from_dict(
        {**legacy, "position_weights": [["000100", 11_000.0, 0.11]]}
    )
    assert composed.position_weights == (("000100", 11_000.0, 0.11),)
    assert ec.EquityPoint.from_dict(json.loads(json.dumps(composed.to_dict()))) == composed
    # 구성이 바뀌면 같은 자본이어도 새 사실이다(재기록 대상).
    assert not point.same_values(composed)


def test_a_broken_position_weights_field_marks_the_row_malformed(tmp_path):
    """비중은 진단이 아니라 값이다 — 깨진 구성을 빈 tuple 로 강등하면 '보유 0' 과 구분되지 않는다."""
    base = {
        "date": "2026-08-03", "mode": "counterfactual",
        "basis": ec.BASIS_MARK_TO_MARKET_EQUITY, "equity_krw": 1_100.0,
        "equity_base_krw": 1_000.0, "realized_net_total_krw": 100.0,
        "open_positions_value_krw": 0.0, "unrealized_pnl_krw": 0.0, "cost_basis_krw": 0.0,
        "position_count": 0, "unmarked_position_count": 0, "mark_asof": None,
        "intraday": False, "recorded_at_utc": "2026-08-03T07:00:00+00:00",
    }
    for broken in ("nope", [["000100", 11_000.0]], [["000100", None, 0.11]], [[None, 1.0, 0.1]]):
        assert ec.EquityPoint.from_dict({**base, "position_weights": broken}) is None

    curve = tmp_path / "equity_curve" / "counterfactual.json"
    write_json(curve, {
        "schema": ec.EQUITY_CURVE_SCHEMA, "mode": "counterfactual",
        "days": {"2026-08-03": {**base, "position_weights": "nope"}},
    })
    ledger = ec.load_equity_curve(curve)
    assert ledger.rows == () and ledger.malformed == 1 and ledger.error is None


def test_a_row_built_with_lists_compares_equal_to_the_reloaded_row():
    """list 로 만든 인스턴스가 tuple 형과 영원히 '다른 값'이면 값이 안 변해도 매번 재기록된다."""
    from_list = ec.EquityPoint(
        date="2026-08-03", mode="counterfactual", basis=ec.BASIS_MARK_TO_MARKET_EQUITY,
        equity_krw=1_100.0, equity_base_krw=1_000.0, realized_net_total_krw=100.0,
        open_positions_value_krw=0.0, unrealized_pnl_krw=0.0, cost_basis_krw=0.0,
        position_count=1, unmarked_position_count=0, mark_asof=None, intraday=False,
        recorded_at_utc="2026-08-03T07:00:00+00:00",
        position_weights=[["005930", 1_100.0, 1.0]],          # list-of-list 로 생성
    )
    reloaded = ec.EquityPoint.from_dict(from_list.to_dict())

    assert from_list.position_weights == (("005930", 1_100.0, 1.0),)
    assert from_list.same_values(reloaded) and reloaded == from_list


def test_a_weight_above_one_is_legal_when_losses_shrank_equity():
    """실현 누적이 음수면 equity < 보유가치가 회계적으로 참 — 비중 > 1 을 손상으로 보지 않는다."""
    base = {
        "date": "2026-08-03", "mode": "counterfactual",
        "basis": ec.BASIS_MARK_TO_MARKET_EQUITY, "equity_krw": 500.0,
        "equity_base_krw": 1_000.0, "realized_net_total_krw": -600.0,
        "open_positions_value_krw": 1_100.0, "unrealized_pnl_krw": 100.0,
        "cost_basis_krw": 1_000.0, "position_count": 1, "unmarked_position_count": 0,
        "mark_asof": None, "intraday": False, "recorded_at_utc": "2026-08-03T07:00:00+00:00",
    }
    point = ec.EquityPoint.from_dict({**base, "position_weights": [["005930", 1_100.0, 2.2]]})

    assert point is not None and point.position_weights == (("005930", 1_100.0, 2.2),)
    # 음수 가치·음수 비중은 여전히 손상이다(관측 불가능한 값).
    assert ec.EquityPoint.from_dict({**base, "position_weights": [["005930", -1.0, 0.1]]}) is None
    assert ec.EquityPoint.from_dict({**base, "position_weights": [["005930", 1.0, -0.1]]}) is None


def test_a_malformed_row_is_never_deleted_by_the_next_record(tmp_path):
    """재작성은 **로드된 행만** 다시 쓴다 — 판독 불가 행이 있으면 쓰지 않는다(영구 삭제 차단)."""
    curve = tmp_path / "equity_curve" / "counterfactual.json"
    broken = {
        "date": "2026-08-01", "mode": "counterfactual",
        "basis": ec.BASIS_MARK_TO_MARKET_EQUITY, "equity_krw": 1_100.0,
        "equity_base_krw": 1_000.0, "realized_net_total_krw": 100.0,
        "open_positions_value_krw": 0.0, "unrealized_pnl_krw": 0.0, "cost_basis_krw": 0.0,
        "position_count": 0, "unmarked_position_count": 0, "mark_asof": None,
        "intraday": False, "recorded_at_utc": "2026-08-01T07:00:00+00:00",
        "position_weights": "nope",                      # 판독 불가
    }
    write_json(curve, {
        "schema": ec.EQUITY_CURVE_SCHEMA, "mode": "counterfactual",
        "days": {"2026-08-01": broken},
    })
    book_path = _write_book(tmp_path, realized=0.0)

    result = _record(tmp_path, book_path=book_path, now=_at("2026-08-03 16:00"))

    assert result.status == ec.STATUS_SKIPPED
    assert "판독 불가 행 1개" in result.reason and "영구 삭제" in result.reason
    assert json.loads(curve.read_text(encoding="utf-8"))["days"] == {"2026-08-01": broken}


def test_a_position_without_a_symbol_blocks_the_row(tmp_path):
    """심볼이 없으면 그 보유가 무엇인지 모른다 — 다른 판독 불가와 같은 등급(행 없음)."""
    book_path = _write_book(tmp_path, realized=0.0, positions={
        "a|S1": {"position": {"entry_price": 1_000.0, "qty_open": 10}, "last_seen_price": 1_100.0},
    })
    result = _record(tmp_path, book_path=book_path, now=_at("2026-08-03 16:00"))

    assert result.status == ec.STATUS_SKIPPED and "판독 불가" in result.reason


# ══════════════════════════════════════════════════════════════════════════════════════
# 4. 경로·파일명 SSOT
# ══════════════════════════════════════════════════════════════════════════════════════

def test_shadow_book_filename_is_one_value_across_writer_and_readers():
    """paths(경로 SSOT) ↔ writer(shadow_lifecycle) ↔ 소비자 3곳이 같은 파일을 가리키는지 lock."""
    from stockbot.app.runtime.shadow_lifecycle import _BOOK_FILENAME as writer_name
    from stockbot.shared.paths import SHADOW_BOOK_FILENAME as path_name
    from stockbot.surface.dashboard.shadow_perf_reader import (
        _SHADOW_BOOK_FILENAME as dashboard_name,
    )
    from stockbot.surface.surface_export import SHADOW_BOOK_FILENAME as export_name

    assert writer_name == path_name == export_name == dashboard_name == "shadow_book.json"


def test_equity_curve_paths_are_mode_partitioned_and_traversal_safe(tmp_path):
    from stockbot.shared.paths import equity_curve_dir, equity_curve_path

    assert equity_curve_dir(tmp_path) == tmp_path / "equity_curve"
    assert equity_curve_path(tmp_path, mode="counterfactual").name == "counterfactual.json"
    assert equity_curve_path(tmp_path, mode="live") != equity_curve_path(
        tmp_path, mode="counterfactual"
    )
    for bad in ("../escape", "a/b", "", "."):
        with pytest.raises(ValueError):
            equity_curve_path(tmp_path, mode=bad)


# ══════════════════════════════════════════════════════════════════════════════════════
# 5. 실현 누적 정합 센서 (KP-2a — book 증분 누적기 ↔ 청산 저널)
# ══════════════════════════════════════════════════════════════════════════════════════

def test_reconcile_matches_when_the_book_scalar_equals_the_closed_journal(tmp_path):
    _write_journal(tmp_path, [
        *_closed_events("t1", exit_day="2026-07-02", net=100.0),
        *_closed_events("t2", exit_day="2026-07-13", net=-30.0),
    ])
    book_path = _write_book(tmp_path, realized=70.0)

    result = ec.reconcile_realized_totals(book_path)

    assert result.status == ec.RECONCILE_MATCH
    assert (result.gap_krw, result.closed_count, result.net_missing_count) == (0.0, 2, 0)
    assert result.journal_realized_net_krw == 70.0
    assert result.note is None                      # 일치는 조용하다


def test_reconcile_detects_a_closure_missing_from_the_book_accumulator(tmp_path):
    """이번 사고 재현 — 누적기 도입 전 청산이 book 에만 빠졌다.

    스칼라 하나만 보면 값이 유한하고 그럴듯해 아무 신호가 없다. 저널과 대조해야만 드러난다.
    """
    _write_journal(tmp_path, [
        *_closed_events("t-early", exit_day="2026-07-02", net=160_610.9627),   # 누적기 도입 전
        *_closed_events("t-late", exit_day="2026-07-13", net=-151_463.6944),
    ])
    book_path = _write_book(tmp_path, realized=-151_463.6944)                  # 뒤엣것만 누적

    result = ec.reconcile_realized_totals(book_path)

    assert result.status == ec.RECONCILE_GAP
    assert result.gap_krw == -160_610.9627          # 음수 = book 과소계상
    assert result.book_realized_net_krw == -151_463.6944
    assert result.journal_realized_net_krw == 9_147.2683
    assert "어긋난다" in result.note and "repair_shadow_book_realized" in result.note


def test_a_gap_is_surfaced_on_the_row_without_touching_the_value(tmp_path):
    """센서는 진단만 싣는다 — 몰래 맞추면 원장이 '언제부터 틀렸는지'를 잃는다."""
    _write_journal(tmp_path, [
        *_closed_events("t-early", exit_day="2026-07-02", net=160_610.9627),
        *_closed_events("t-late", exit_day="2026-07-13", net=-151_463.6944),
    ])
    book_path = _write_book(tmp_path, realized=-151_463.6944)

    point = _record(tmp_path, book_path=book_path, now=_at("2026-08-02 16:00")).point

    assert point.realized_reconcile_status == ec.RECONCILE_GAP
    assert point.realized_reconcile_gap_krw == -160_610.9627
    assert "어긋난다" in point.reconcile_note
    # 기록되는 값은 여전히 book 이 영속한 그대로다(보정 금지).
    assert point.realized_net_total_krw == -151_463.6944
    assert point.equity_krw == round(20_000_000.0 - 151_463.6944, 4)
    # 원장에도 그대로 실린다(화면·수리 스크립트가 읽는 durable 표면).
    row = json.loads(
        (tmp_path / "equity_curve" / "counterfactual.json").read_text(encoding="utf-8")
    )["days"]["2026-08-02"]
    assert row["realized_reconcile_status"] == ec.RECONCILE_GAP
    assert row["realized_reconcile_gap_krw"] == -160_610.9627


def test_a_new_gap_rewrites_the_row_even_when_the_equity_value_is_unchanged(tmp_path):
    """저널만 늘고 book 스칼라가 안 늘면 equity 는 그대로다 — 그때도 사실이 원장에 남아야 한다.

    (정확히 이번 사고의 형상: 청산은 났는데 누적기가 못 받은 상태.)
    """
    curve = tmp_path / "equity_curve" / "counterfactual.json"
    _write_journal(tmp_path, _closed_events("t1", exit_day="2026-07-02", net=100.0))
    book_path = _write_book(tmp_path, realized=100.0)
    first = _record(tmp_path, book_path=book_path, now=_at("2026-08-03 16:00"))

    ec.clear_journal_total_cache()
    _write_journal(                                     # book 은 그대로, 저널만 1건 증가
        tmp_path, _closed_events("t2", exit_day="2026-07-13", net=55.0),
        filename="trade_events-2026-07-13.jsonl",
    )
    second = _record(tmp_path, book_path=book_path, now=_at("2026-08-03 17:00"))

    assert first.point.realized_reconcile_status == ec.RECONCILE_MATCH
    assert second.status == ec.STATUS_WRITTEN          # 자본값은 동일하지만 새 사실이라 기록된다
    assert second.point.equity_krw == first.point.equity_krw
    assert second.point.realized_reconcile_status == ec.RECONCILE_GAP
    assert second.point.realized_reconcile_gap_krw == -55.0
    assert ec.load_equity_curve(curve).rows[-1].realized_reconcile_gap_krw == -55.0


def test_reconcile_excludes_a_voided_close_exactly_like_the_builder_does(tmp_path):
    """CORRECTION 으로 무효화된 청산은 저널 합계에서 빠진다(정정 규칙 = closed_trade_builder SSOT)."""
    voided = _closed_events("t-void", exit_day="2026-07-13", net=999.0)
    _write_journal(tmp_path, [
        *_closed_events("t-good", exit_day="2026-07-02", net=100.0),
        *voided,
        TradeEvent(
            event_id="corr-1", event_type=TradeEventType.CORRECTION, trade_id="t-void",
            ts="2026-07-13T06:00:00+00:00", payload={"reason": "오청산 정정"},
            correction_of="t-void-close",
        ),
    ])
    book_path = _write_book(tmp_path, realized=100.0)

    total = ec.journal_realized_net_total(tmp_path / "counterfactual")
    result = ec.reconcile_realized_totals(book_path)

    assert (total.total_net_krw, total.closed_count) == (100.0, 1)   # 무효화분 미포함
    assert result.status == ec.RECONCILE_MATCH
    # 무효화를 무시했다면 999 만큼 어긋났을 것 = 규칙이 실제로 걸렸다는 증거.
    assert result.journal_realized_net_krw == 100.0


def test_net_missing_closures_are_unknown_not_a_gap(tmp_path):
    """book 누적기는 net 이 없으면 gross 를 더한다 — 두 합계는 애초에 같은 자가 아니다."""
    _write_journal(tmp_path, [
        *_closed_events("t1", exit_day="2026-07-02", net=100.0),
        *_closed_events("t2", exit_day="2026-07-13", net=None, gross=60.0),
    ])
    book_path = _write_book(tmp_path, realized=160.0)

    result = ec.reconcile_realized_totals(book_path)

    assert result.status == ec.RECONCILE_UNKNOWN
    assert result.net_missing_count == 1 and "net 결손" in result.note
    assert result.gap_krw is None                    # 어긋남을 지어내지 않는다


def test_a_missing_journal_is_unknown_not_a_match(tmp_path):
    book_path = _write_book(tmp_path, realized=100.0)

    result = ec.reconcile_realized_totals(book_path)

    assert result.status == ec.RECONCILE_UNKNOWN and "파티션 부재" in result.note
    assert result.gap_krw is None


def test_archived_partitions_suspend_the_verdict_instead_of_inventing_a_gap(tmp_path):
    """retention 이 90일 뒤 닫힌 파티션을 압축한다 — raw-only reader 는 그걸 못 읽는다.

    그 상태에서 대조하면 **없는 결손**을 GAP 으로 울린다(자동 경보의 거짓말). 판정을 보류한다.
    """
    partition = _write_journal(tmp_path, _closed_events("t1", exit_day="2026-07-02", net=100.0))
    (partition / "trade_events-2026-04-01.jsonl.gz").write_bytes(b"\x1f\x8b\x08")
    book_path = _write_book(tmp_path, realized=100.0)

    result = ec.reconcile_realized_totals(book_path)

    assert result.status == ec.RECONCILE_UNKNOWN and "압축" in result.note


def test_the_sensor_finds_the_journal_beside_the_book_without_extra_wiring(tmp_path):
    """러너는 book 경로만 넘긴다(``runner._resolve_equity_curve_paths``) — 저널은 같은 파티션이다.

    writer 계약: ``shadow_lifecycle`` 이 book(``:862``)과 저널(``:3034``)을 같은 ``log_dir`` 에 쓴다.
    이 관계가 깨지면 센서가 조용히 UNKNOWN 으로 눕는다 → 여기서 red.
    """
    from stockbot.learning.exit_attribution import trade_event_partition_paths
    from stockbot.shared.paths import shadow_book_path

    partition = _write_journal(tmp_path, _closed_events("t1", exit_day="2026-07-02", net=100.0))
    book_path = _write_book(tmp_path, realized=40.0)

    assert shadow_book_path(partition) == book_path
    assert [p.name for p in trade_event_partition_paths(book_path.parent)] == [
        "trade_events-2026-07-02.jsonl"
    ]
    # ledger_dir 를 넘기지 않아도(= 러너 호출 형태 그대로) 센서가 실제 저널을 본다.
    point = _record(tmp_path, book_path=book_path, now=_at("2026-08-02 16:00")).point
    assert point.realized_reconcile_status == ec.RECONCILE_GAP
    assert point.realized_reconcile_gap_krw == -60.0


def test_journal_total_cache_reparses_when_the_journal_changes(tmp_path):
    """캐시가 진실을 얼리면 센서가 죽는다 — 파티션이 자라면 반드시 재판독한다."""
    partition = _write_journal(tmp_path, _closed_events("t1", exit_day="2026-07-02", net=100.0))
    first = ec.journal_realized_net_total(partition)
    cached = ec.journal_realized_net_total(partition)
    _write_journal(tmp_path, _closed_events("t2", exit_day="2026-07-02", net=25.0),
                   append=True)
    after_growth = ec.journal_realized_net_total(partition)

    assert (first.total_net_krw, cached.total_net_krw) == (100.0, 100.0)
    assert (after_growth.total_net_krw, after_growth.closed_count) == (125.0, 2)


def test_rows_written_before_the_sensor_existed_still_load(tmp_path):
    """구 원장 행에는 진단 필드가 없다 — 없다고 자본 행을 버리지 않는다(하위호환)."""
    legacy = {
        "date": "2026-08-01", "mode": "counterfactual",
        "basis": ec.BASIS_MARK_TO_MARKET_EQUITY, "equity_krw": 1_100.0,
        "equity_base_krw": 1_000.0, "realized_net_total_krw": 100.0,
        "open_positions_value_krw": 0.0, "unrealized_pnl_krw": 0.0, "cost_basis_krw": 0.0,
        "position_count": 0, "unmarked_position_count": 0, "mark_asof": None,
        "intraday": False, "recorded_at_utc": "2026-08-01T07:00:00+00:00",
    }
    point = ec.EquityPoint.from_dict(legacy)

    assert point is not None and point.equity_krw == 1_100.0
    assert point.realized_reconcile_status is None
    assert point.realized_reconcile_gap_krw is None and point.reconcile_note is None
    # 진단이 붙은 같은 값의 행은 '같은 값'이 아니다(새 사실 = 기록 대상).
    diagnosed = ec.EquityPoint.from_dict(
        {**legacy, "realized_reconcile_status": ec.RECONCILE_MATCH,
         "realized_reconcile_gap_krw": 0.0}
    )
    assert not point.same_values(diagnosed)
    assert ec.EquityPoint.from_dict(point.to_dict()) == point      # round-trip


# ══════════════════════════════════════════════════════════════════════════════════════
# 6. KP-2a 수리 스크립트 (러너 정지 상태에서만·저널 재계산·백업 후 적용)
# ══════════════════════════════════════════════════════════════════════════════════════

@pytest.fixture(scope="module")
def repair():
    """수리 스크립트 모듈 로드(``scripts/ops`` 는 패키지가 아니라 파일 경로로 연다)."""
    spec = importlib.util.spec_from_file_location(
        "repair_shadow_book_realized_under_test", _REPAIR_SCRIPT
    )
    assert spec and spec.loader
    module = importlib.util.module_from_spec(spec)
    sys.modules[spec.name] = module
    spec.loader.exec_module(module)
    return module


def _incident_fixture(tmp_path, *, row_dates=("2026-08-02", "2026-08-03")):
    """실사고 형상 재현: 저널엔 승리 2건 + 손실 1건, book 은 앞의 승리 2건을 통째로 잃었다."""
    _write_journal(tmp_path, [
        *_closed_events("t-win1", exit_day="2026-07-02", net=33_497.6928),
        *_closed_events("t-win2", exit_day="2026-07-02", net=127_113.2699),
        *_closed_events("t-loss", exit_day="2026-07-13", net=-151_463.6944),
    ])
    book_path = tmp_path / "counterfactual" / "shadow_book.json"
    write_json(book_path, {
        "version": 2, "positions": {}, "pending_limits": {}, "plans": {},
        "equity": {
            "realized_net_total_krw": -151_463.6944,
            "realized_net_today_krw": 0.0,
            "peak_equity_krw": 20_004_556.5192,
            "session_anchor_equity_krw": None,
        },
    })
    curve_path = tmp_path / "equity_curve" / "counterfactual.json"
    rows = tuple(
        ec.EquityPoint(
            date=date, mode="counterfactual", basis=ec.BASIS_MARK_TO_MARKET_EQUITY,
            equity_krw=round(20_000_000.0 - 151_463.6944, 4), equity_base_krw=20_000_000.0,
            realized_net_total_krw=-151_463.6944, open_positions_value_krw=0.0,
            unrealized_pnl_krw=0.0, cost_basis_krw=0.0, position_count=0,
            unmarked_position_count=0, mark_asof=None, intraday=False,
            recorded_at_utc=f"{date}T07:00:00+00:00",
        )
        for date in row_dates
    )
    ec.write_equity_curve(curve_path, rows, mode="counterfactual")
    return book_path, curve_path


def test_repair_plan_recomputes_the_totals_from_the_journal(tmp_path, repair):
    book_path, curve_path = _incident_fixture(tmp_path)

    plan = repair.build_repair_plan(book_path, curve_path)

    assert plan.repairable and plan.reconcile.status == ec.RECONCILE_GAP
    assert plan.realized_before == -151_463.6944
    assert plan.realized_after == 9_147.2683                 # 저널 net 합계(하드코딩 아님)
    assert plan.delta_krw == 160_610.9627
    # peak = 명목 + 실현누적의 청산 순서 최댓값(= 07-02 두 승리 직후) — 기존 peak 보다 위여야 채택.
    assert plan.peak_before == 20_004_556.5192
    assert plan.peak_after == pytest.approx(20_160_610.9627, abs=1e-4)
    assert plan.equity_base_krw == 20_000_000.0              # 곡선 행에서 읽는다(env 미접촉)
    assert [r.date for r in plan.rows] == ["2026-08-02", "2026-08-03"]
    assert all(r.verified for r in plan.rows)
    assert plan.rows[0].realized_after == pytest.approx(9_147.2683, abs=1e-3)
    assert plan.rows[0].equity_after == pytest.approx(20_009_147.2683, abs=1e-3)


def test_repair_dry_run_touches_nothing(tmp_path, repair):
    book_path, curve_path = _incident_fixture(tmp_path)
    before = (book_path.read_bytes(), curve_path.read_bytes())

    code = repair.main(
        ["--book", str(book_path), "--curve", str(curve_path)],
        runner_alive_fn=lambda: False,
    )

    assert code == 0
    assert (book_path.read_bytes(), curve_path.read_bytes()) == before
    assert not list(book_path.parent.glob("*.bak-*"))


def test_repair_apply_backs_up_then_reconciles(tmp_path, repair, capsys):
    book_path, curve_path = _incident_fixture(tmp_path)

    code = repair.main(
        ["--book", str(book_path), "--curve", str(curve_path), "--apply"],
        runner_alive_fn=lambda: False, now=_at("2026-08-03 21:00"),
    )
    out = capsys.readouterr().out

    assert code == 0 and "완료" in out
    book = json.loads(book_path.read_text(encoding="utf-8"))
    assert book["equity"]["realized_net_total_krw"] == 9_147.2683
    assert book["equity"]["peak_equity_krw"] == pytest.approx(20_160_610.9627, abs=1e-4)
    assert book["equity"]["realized_net_today_krw"] == 0.0        # 다른 필드 무접촉
    assert book["positions"] == {}
    rows = ec.load_equity_curve(curve_path).rows
    assert [r.realized_net_total_krw for r in rows] == [9_147.2683, 9_147.2683]
    assert [r.equity_krw for r in rows] == [20_009_147.2683, 20_009_147.2683]
    assert all(r.realized_reconcile_status == ec.RECONCILE_MATCH for r in rows)
    assert all("KP-2a 수리" in (r.reconcile_note or "") for r in rows)   # 정정 provenance
    # 백업은 원본 그대로의 사본(수리 전 값을 되살릴 수 있어야 한다).
    backup = book_path.with_name(f"{book_path.name}.bak-20260803")
    assert json.loads(backup.read_text(encoding="utf-8"))["equity"][
        "realized_net_total_krw"] == -151_463.6944
    assert curve_path.with_name(f"{curve_path.name}.bak-20260803").exists()
    ec.clear_journal_total_cache()
    assert ec.reconcile_realized_totals(book_path).status == ec.RECONCILE_MATCH


def test_repair_rescales_position_weights_to_the_corrected_equity(tmp_path, repair):
    """equity 를 고치면 비중의 분모가 바뀐다 — 가치는 그대로 두고 비중만 재계산해야 항등식이 산다."""
    book_path, curve_path = _incident_fixture(tmp_path)
    old_rows = ec.load_equity_curve(curve_path).rows
    stale_equity = old_rows[0].equity_krw
    ec.write_equity_curve(curve_path, tuple(
        dataclasses.replace(row, position_weights=(
            ("005930", 1_000_000.0, round(1_000_000.0 / stale_equity, 8)),
        ))
        for row in old_rows
    ), mode="counterfactual")

    code = repair.main(
        ["--book", str(book_path), "--curve", str(curve_path), "--apply"],
        runner_alive_fn=lambda: False, now=_at("2026-08-03 21:00"),
    )

    assert code == 0
    for row in ec.load_equity_curve(curve_path).rows:
        symbol, value, weight = row.position_weights[0]
        assert (symbol, value) == ("005930", 1_000_000.0)         # 관측 가치는 무접촉
        assert weight == pytest.approx(1_000_000.0 / row.equity_krw, abs=1e-8)
        assert weight != pytest.approx(1_000_000.0 / stale_equity, abs=1e-8)


def test_repair_leaves_empty_position_weights_empty(tmp_path, repair):
    """구 행(미분해)에 비중을 지어내지 않는다 — 과거 마크가 없어 소급 분해가 불가능하다."""
    book_path, curve_path = _incident_fixture(tmp_path)

    assert repair.main(
        ["--book", str(book_path), "--curve", str(curve_path), "--apply"],
        runner_alive_fn=lambda: False, now=_at("2026-08-03 21:00"),
    ) == 0
    assert all(r.position_weights == () for r in ec.load_equity_curve(curve_path).rows)


def test_repair_refuses_to_rewrite_a_curve_holding_an_unreadable_row(tmp_path, repair, capsys):
    """곡선 재작성은 로드된 행만 다시 쓴다 — 판독 불가 행이 있으면 그 행이 영구 삭제된다.

    두 겹으로 막는다: ①계획 단계 blocker(CLI 는 여기서 멈춘다 — 아무것도 건드리지 않는다)
    ②apply 단계 재확인(계획 수립 후 파일이 바뀌는 창 — book 재판독 guard 의 곡선판).
    """
    book_path, curve_path = _incident_fixture(tmp_path)
    healthy = json.loads(curve_path.read_text(encoding="utf-8"))
    broken = json.loads(json.dumps(healthy))
    broken["days"]["2026-08-02"]["position_weights"] = "nope"
    write_json(curve_path, broken)
    before = (book_path.read_bytes(), curve_path.read_bytes())

    code = repair.main(
        ["--book", str(book_path), "--curve", str(curve_path), "--apply"],
        runner_alive_fn=lambda: False, now=_at("2026-08-03 21:00"),
    )
    out = capsys.readouterr().out

    assert code == 1 and "판독 불가 행" in out
    assert (book_path.read_bytes(), curve_path.read_bytes()) == before     # 무접촉
    assert not list(curve_path.parent.glob("*.bak-*"))

    # ② 계획은 온전한 곡선에서 세우고, 적용 직전에 곡선이 손상된 경우.
    write_json(curve_path, healthy)
    plan = repair.build_repair_plan(book_path, curve_path)
    assert plan.repairable
    write_json(curve_path, broken)
    with pytest.raises(RuntimeError, match="판독 불가 행"):
        repair.apply_repair(plan, now=_at("2026-08-03 21:00"))

    after = json.loads(curve_path.read_text(encoding="utf-8"))
    assert after["days"]["2026-08-02"]["position_weights"] == "nope"       # 삭제 0
    assert set(after["days"]) == {"2026-08-02", "2026-08-03"}


def test_repair_refuses_while_the_runner_is_alive(tmp_path, repair, capsys):
    """book·곡선의 writer 는 러너다 — 살아 있는 동안 고치면 다음 영속에서 덮인다."""
    book_path, curve_path = _incident_fixture(tmp_path)
    before = (book_path.read_bytes(), curve_path.read_bytes())

    code = repair.main(
        ["--book", str(book_path), "--curve", str(curve_path), "--apply"],
        runner_alive_fn=lambda: True,
    )

    assert code == 1 and "거부" in capsys.readouterr().out
    assert (book_path.read_bytes(), curve_path.read_bytes()) == before
    assert not list(book_path.parent.glob("*.bak-*"))


def test_repair_refuses_when_a_row_predates_the_missing_closures(tmp_path, repair):
    """상수 오프셋 전제가 깨지는 행(누락 청산보다 앞선 날짜)이 있으면 추정으로 덮지 않는다."""
    book_path, curve_path = _incident_fixture(tmp_path, row_dates=("2026-07-01", "2026-08-02"))

    plan = repair.build_repair_plan(book_path, curve_path)

    assert not plan.repairable
    assert any("2026-07-01" in b for b in plan.blockers)


def test_repair_is_a_noop_when_the_book_already_matches(tmp_path, repair, capsys):
    _write_journal(tmp_path, _closed_events("t1", exit_day="2026-07-02", net=100.0))
    book_path = _write_book(tmp_path, realized=100.0)
    curve_path = tmp_path / "equity_curve" / "counterfactual.json"

    code = repair.main(
        ["--book", str(book_path), "--curve", str(curve_path), "--apply"],
        runner_alive_fn=lambda: False,
    )

    assert code == 0 and "수리 대상 없음" in capsys.readouterr().out
    assert not list(book_path.parent.glob("*.bak-*"))


def test_repair_never_overwrites_an_existing_backup(tmp_path, repair, capsys):
    """같은 날짜 백업이 이미 있으면 멈춘다 — 덮어쓰면 되돌릴 원본이 사라진다."""
    book_path, curve_path = _incident_fixture(tmp_path)
    stale = book_path.with_name(f"{book_path.name}.bak-20260803")
    stale.write_bytes(b'{"earlier": "backup"}')
    before = book_path.read_bytes()

    code = repair.main(
        ["--book", str(book_path), "--curve", str(curve_path), "--apply"],
        runner_alive_fn=lambda: False, now=_at("2026-08-03 21:00"),
    )

    assert code == 1 and "백업이 이미 있다" in capsys.readouterr().out
    assert stale.read_bytes() == b'{"earlier": "backup"}'      # 기존 백업 무접촉
    assert book_path.read_bytes() == before                    # 원본도 그대로


def test_repair_refuses_when_the_verdict_is_unknown(tmp_path, repair):
    """정합을 판정할 수 없으면(저널 부재 등) 무엇으로 고칠지도 모른다 — 멈춘다."""
    book_path = _write_book(tmp_path, realized=-151_463.6944)      # 저널 없음
    curve_path = tmp_path / "equity_curve" / "counterfactual.json"

    plan = repair.build_repair_plan(book_path, curve_path)

    assert not plan.repairable and plan.blockers
    assert "정합 판정 불가" in plan.blockers[0]


# ══════════════════════════════════════════════════════════════════════════════════════
# KP-3d — core(장기 적립) 원장 편입 회계
# ══════════════════════════════════════════════════════════════════════════════════════

def _core_book(*fills):
    from stockbot.shared.contracts.core_book import rebuild_core_book_from_fills

    return rebuild_core_book_from_fills(tuple(fills), mode="counterfactual")


def _core_fill(symbol="005930", *, qty=10, price=1_000.0, side=None, date="2026-08-04"):
    from stockbot.shared.contracts.core_book import SIDE_BUY, CoreFill, leg_cost_krw

    side = side or SIDE_BUY
    return CoreFill(
        symbol=symbol, side=side, qty=qty, price_krw=price,
        cost_krw=leg_cost_krw(side, qty * price),
        asof_utc=f"{date}T05:00:00+00:00", trade_date=date,
        reason="underweight_accumulate_to_target", mode="counterfactual",
    )


def test_core_buy_moves_cash_into_assets_without_inventing_equity(tmp_path):
    """core 매수는 현금을 자산으로 옮길 뿐 — 마크가 취득가와 같으면 자본은 수수료만큼만 줄어든다."""
    book_path = _write_book(tmp_path, realized=0.0)
    book = ec.read_shadow_book_equity(book_path)
    fill = _core_fill(qty=10, price=1_000.0)
    core = _core_book(fill)

    point = ec.build_equity_point(
        book, equity_base_krw=1_000_000.0, mode="counterfactual", now=_at("2026-08-04 11:00"),
        core_book=core, core_marks={"005930": 1_000.0},
    )
    assert point.core_position_count == 1
    assert point.core_positions_value_krw == pytest.approx(10_000.0)
    assert point.core_cost_basis_krw == pytest.approx(10_000.0 + fill.cost_krw)
    assert point.core_unrealized_pnl_krw == pytest.approx(-fill.cost_krw)
    assert point.equity_krw == pytest.approx(1_000_000.0 - fill.cost_krw, abs=0.01)
    # 항등식: 기초 + 실현(sat) + 실현(core) + 미실현(합계) = 자본.
    assert point.equity_krw == pytest.approx(
        point.equity_base_krw + point.realized_net_total_krw
        + point.core_realized_net_krw + point.unrealized_pnl_krw, abs=0.01
    )


def test_core_and_satellite_positions_merge_on_the_same_symbol(tmp_path):
    """같은 종목의 satellite + core 는 **하나의 비중**으로 합산된다(목표 원장과 같은 키)."""
    book_path = _write_book(tmp_path, realized=0.0, positions={
        "005930|day": _position("005930", entry=1_000.0, qty=5, last_seen=1_200.0),
    })
    book = ec.read_shadow_book_equity(book_path)
    point = ec.build_equity_point(
        book, equity_base_krw=1_000_000.0, mode="counterfactual", now=_at("2026-08-04 11:00"),
        core_book=_core_book(_core_fill(qty=10, price=1_000.0)),
        core_marks={"005930": 1_200.0},
    )
    weights = {symbol: value for symbol, value, _frac in point.position_weights}
    assert list(weights) == ["005930"]
    assert weights["005930"] == pytest.approx(1_200.0 * 15)     # satellite 5주 + core 10주
    assert point.position_count == 2                            # 원장 2건(book 1 + core 1)


def test_core_mark_falls_back_to_cost_and_is_counted(tmp_path):
    """마크 없는 core 보유는 취득원가로 평가되고 그 수가 unmarked 로 남는다(가격 날조 금지)."""
    book_path = _write_book(tmp_path, realized=0.0)
    book = ec.read_shadow_book_equity(book_path)
    fill = _core_fill(qty=10, price=1_000.0)
    point = ec.build_equity_point(
        book, equity_base_krw=1_000_000.0, mode="counterfactual", now=_at("2026-08-04 11:00"),
        core_book=_core_book(fill), core_marks=None,
    )
    assert point.core_unmarked_position_count == 1
    assert point.unmarked_position_count == 1
    assert point.core_unrealized_pnl_krw == pytest.approx(0.0)
    assert point.core_positions_value_krw == pytest.approx(10_000.0 + fill.cost_krw)


def test_satellite_last_seen_price_marks_the_same_core_symbol(tmp_path):
    """같은 종목의 가격은 하나여야 한다 — core 마크 미주입이어도 satellite ``last_seen`` 을 쓴다."""
    book_path = _write_book(tmp_path, realized=0.0, positions={
        "005930|day": _position("005930", entry=1_000.0, qty=1, last_seen=1_500.0),
    })
    book = ec.read_shadow_book_equity(book_path)
    point = ec.build_equity_point(
        book, equity_base_krw=1_000_000.0, mode="counterfactual", now=_at("2026-08-04 11:00"),
        core_book=_core_book(_core_fill(qty=10, price=1_000.0)),
    )
    assert point.core_unmarked_position_count == 0
    assert point.core_positions_value_krw == pytest.approx(1_500.0 * 10)


def test_core_realized_is_carried_separately_from_the_shadow_scalar(tmp_path):
    """core 실현은 equity 에 들어가되 ``realized_net_total_krw``(정합 센서 대상)를 오염시키지 않는다."""
    from stockbot.shared.contracts.core_book import SIDE_SELL

    book_path = _write_book(tmp_path, realized=1_234.0)
    book = ec.read_shadow_book_equity(book_path)
    core = _core_book(
        _core_fill(qty=10, price=1_000.0, date="2026-08-03"),
        _core_fill(qty=4, price=2_000.0, side=SIDE_SELL, date="2026-08-04"),
    )
    assert core.realized_net_krw > 0.0
    point = ec.build_equity_point(
        book, equity_base_krw=1_000_000.0, mode="counterfactual", now=_at("2026-08-04 11:00"),
        core_book=core, core_marks={"005930": 1_000.0},
    )
    assert point.realized_net_total_krw == pytest.approx(1_234.0)   # shadow 스칼라 그대로
    assert point.core_realized_net_krw == pytest.approx(core.realized_net_krw)
    assert point.equity_krw == pytest.approx(
        point.equity_base_krw + point.realized_net_total_krw
        + point.core_realized_net_krw + point.unrealized_pnl_krw, abs=0.01
    )


def test_old_rows_without_core_fields_load_as_zero_core(tmp_path):
    """KP-3d 이전 행은 core 축이 0 으로 읽힌다(합계 = satellite — 소급 왜곡 0)."""
    payload = {
        "date": "2026-08-01", "mode": "counterfactual", "basis": ec.BASIS_MARK_TO_MARKET_EQUITY,
        "equity_krw": 100.0, "equity_base_krw": 100.0, "realized_net_total_krw": 0.0,
        "open_positions_value_krw": 0.0, "unrealized_pnl_krw": 0.0, "cost_basis_krw": 0.0,
        "position_count": 0, "unmarked_position_count": 0, "mark_asof": None,
        "intraday": False, "recorded_at_utc": "2026-08-01T06:00:00+00:00",
    }
    point = ec.EquityPoint.from_dict(payload)
    assert point is not None
    assert point.core_positions_value_krw == 0.0
    assert point.core_position_count == 0
    assert point.core_realized_net_krw == 0.0


def test_malformed_core_field_makes_the_row_malformed(tmp_path):
    """core 값이 깨졌으면 그 행은 malformed — 0 으로 강등하면 합계와 내역이 서로 모순된다."""
    payload = {
        "date": "2026-08-01", "mode": "counterfactual", "basis": ec.BASIS_MARK_TO_MARKET_EQUITY,
        "equity_krw": 100.0, "equity_base_krw": 100.0, "realized_net_total_krw": 0.0,
        "open_positions_value_krw": 0.0, "unrealized_pnl_krw": 0.0, "cost_basis_krw": 0.0,
        "position_count": 0, "unmarked_position_count": 0, "mark_asof": None,
        "intraday": False, "recorded_at_utc": "2026-08-01T06:00:00+00:00",
        "core_positions_value_krw": "많이",
    }
    assert ec.EquityPoint.from_dict(payload) is None
    payload["core_positions_value_krw"] = 1.0
    payload["core_position_count"] = -1
    assert ec.EquityPoint.from_dict(payload) is None


def test_core_only_change_is_still_recorded_as_a_new_row(tmp_path):
    """core 매수는 자본을 거의 바꾸지 않는다 — 값 비교에서 빠지면 **그날 산 core 가 원장에 안 남는다**."""
    book_path = _write_book(tmp_path, realized=0.0)
    now = _at("2026-08-04 11:00")
    first = _record(tmp_path, book_path=book_path, now=now, base=1_000_000.0)
    assert first.status == ec.STATUS_WRITTEN

    core = _core_book(_core_fill(qty=10, price=1_000.0))
    second = ec.record_equity_point(
        book_path=book_path,
        curve_path=tmp_path / "equity_curve" / "counterfactual.json",
        mode="counterfactual", equity_base_krw=1_000_000.0, now=now,
        core_book=core, core_marks={"005930": 1_000.0}, min_interval_sec=0.0,
    )
    assert second.status == ec.STATUS_WRITTEN
    assert second.point is not None and second.point.core_position_count == 1

    # 같은 상태를 다시 기록하면 write 0(무의미한 재기록 없음).
    third = ec.record_equity_point(
        book_path=book_path,
        curve_path=tmp_path / "equity_curve" / "counterfactual.json",
        mode="counterfactual", equity_base_krw=1_000_000.0, now=now,
        core_book=core, core_marks={"005930": 1_000.0}, min_interval_sec=0.0,
    )
    assert third.status == ec.STATUS_UNCHANGED


def test_core_read_status_distinguishes_absent_from_present(tmp_path):
    """core 원장 **부재**(첫 체결 전)와 **읽어서 0**을 행이 스스로 구분한다."""
    book_path = _write_book(tmp_path, realized=0.0)
    book = ec.read_shadow_book_equity(book_path)

    absent = ec.build_equity_point(
        book, equity_base_krw=1_000_000.0, mode="counterfactual", now=_at("2026-08-04 11:00")
    )
    assert absent.core_read_status == ec.CORE_READ_ABSENT

    present = ec.build_equity_point(
        book, equity_base_krw=1_000_000.0, mode="counterfactual", now=_at("2026-08-04 11:00"),
        core_book=_core_book(),
    )
    assert present.core_read_status == ec.CORE_READ_PRESENT
    assert present.core_position_count == 0


def test_unreadable_core_blocks_the_row_like_a_broken_shadow_book(tmp_path):
    """core 를 **모르면** 행을 쓰지 않는다 — 0 으로 적으면 core 보유가치만큼 조용히 과소계상된다."""
    book_path = _write_book(tmp_path, realized=0.0)
    curve = tmp_path / "equity_curve" / "counterfactual.json"

    blocked = ec.record_equity_point(
        book_path=book_path, curve_path=curve, mode="counterfactual",
        equity_base_krw=1_000_000.0, now=_at("2026-08-04 11:00"),
        core_blocked_reason="core 보유 스냅샷 손상.", min_interval_sec=0.0,
    )
    assert blocked.status == ec.STATUS_SKIPPED
    assert "과소계상" in (blocked.reason or "")
    assert not curve.exists()

    # 차단이 풀리면 같은 입력으로 정상 기록된다(영구 봉쇄가 아니다).
    ok = ec.record_equity_point(
        book_path=book_path, curve_path=curve, mode="counterfactual",
        equity_base_krw=1_000_000.0, now=_at("2026-08-04 11:00"), min_interval_sec=0.0,
    )
    assert ok.status == ec.STATUS_WRITTEN and curve.exists()


def test_unknown_core_read_status_makes_the_row_malformed(tmp_path):
    """진단 값이 어휘 밖이면 그 행은 malformed — 모르는 라벨을 정상으로 읽지 않는다."""
    payload = {
        "date": "2026-08-01", "mode": "counterfactual", "basis": ec.BASIS_MARK_TO_MARKET_EQUITY,
        "equity_krw": 100.0, "equity_base_krw": 100.0, "realized_net_total_krw": 0.0,
        "open_positions_value_krw": 0.0, "unrealized_pnl_krw": 0.0, "cost_basis_krw": 0.0,
        "position_count": 0, "unmarked_position_count": 0, "mark_asof": None,
        "intraday": False, "recorded_at_utc": "2026-08-01T06:00:00+00:00",
        "core_read_status": "MAYBE",
    }
    assert ec.EquityPoint.from_dict(payload) is None
    payload["core_read_status"] = ec.CORE_READ_ABSENT
    assert ec.EquityPoint.from_dict(payload) is not None


def test_curve_load_rejects_a_row_that_breaks_the_accounting_identity(tmp_path):
    """항등식(기초+실현+core실현+미실현=자본) 위반 행은 malformed — 조용히 수용하면 화면이 거짓을 말한다."""
    curve = tmp_path / "equity_curve" / "counterfactual.json"
    broken = {
        "date": "2026-08-01", "mode": "counterfactual", "basis": ec.BASIS_MARK_TO_MARKET_EQUITY,
        "equity_krw": 999.0,                       # 좌우가 안 맞는다
        "equity_base_krw": 100.0, "realized_net_total_krw": 0.0,
        "open_positions_value_krw": 0.0, "unrealized_pnl_krw": 0.0, "cost_basis_krw": 0.0,
        "position_count": 0, "unmarked_position_count": 0, "mark_asof": None,
        "intraday": False, "recorded_at_utc": "2026-08-01T06:00:00+00:00",
    }
    write_json(curve, {
        "schema": ec.EQUITY_CURVE_SCHEMA, "mode": "counterfactual",
        "basis": ec.BASIS_MARK_TO_MARKET_EQUITY, "days": {"2026-08-01": broken},
    })
    ledger = ec.load_equity_curve(curve)
    assert ledger.rows == () and ledger.malformed == 1


def test_old_rows_without_core_fields_satisfy_the_identity(tmp_path):
    """core 도입 전 행은 core 축이 0 이라 같은 항등식이 그대로 성립한다(하위호환 — 2행 통과)."""
    curve = tmp_path / "equity_curve" / "counterfactual.json"

    def _row(date: str, realized: float, unrealized: float) -> dict:
        return {
            "date": date, "mode": "counterfactual", "basis": ec.BASIS_MARK_TO_MARKET_EQUITY,
            "equity_krw": 20_000_000.0 + realized + unrealized,
            "equity_base_krw": 20_000_000.0, "realized_net_total_krw": realized,
            "open_positions_value_krw": unrealized, "unrealized_pnl_krw": unrealized,
            "cost_basis_krw": 0.0, "position_count": 0, "unmarked_position_count": 0,
            "mark_asof": None, "intraday": False, "recorded_at_utc": f"{date}T06:00:00+00:00",
        }

    write_json(curve, {
        "schema": ec.EQUITY_CURVE_SCHEMA, "mode": "counterfactual",
        "basis": ec.BASIS_MARK_TO_MARKET_EQUITY,
        "days": {
            "2026-08-02": _row("2026-08-02", 9_147.0, 0.0),
            "2026-08-03": _row("2026-08-03", 9_147.0, 1_000.0),
        },
    })
    ledger = ec.load_equity_curve(curve, mode="counterfactual")
    assert len(ledger.rows) == 2 and ledger.malformed == 0
    assert all(row.core_read_status is None for row in ledger.rows)   # 구 행 = 진단 미기록


def test_curve_load_rejects_a_foreign_partition(tmp_path):
    """다른 파티션의 자본을 한 곡선에 섞으면 그 곡선은 아무 계좌도 표현하지 않는다."""
    curve = tmp_path / "equity_curve" / "counterfactual.json"
    write_json(curve, {
        "schema": ec.EQUITY_CURVE_SCHEMA, "mode": "live",
        "basis": ec.BASIS_MARK_TO_MARKET_EQUITY, "days": {},
    })
    ledger = ec.load_equity_curve(curve, mode="counterfactual")
    assert ledger.error is not None and "mode" in ledger.error


def test_naive_datetime_is_refused_at_the_public_entry_points(tmp_path):
    """naive 시각은 로컬 타임존을 가정해 거래일을 조용히 바꾼다(환경 의존 사고)."""
    from datetime import datetime as _dt

    book_path = _write_book(tmp_path, realized=0.0)
    with pytest.raises(ValueError, match="timezone-aware"):
        ec.record_equity_point(
            book_path=book_path,
            curve_path=tmp_path / "equity_curve" / "counterfactual.json",
            mode="counterfactual", equity_base_krw=1.0, now=_dt(2026, 8, 4, 11, 0),
        )
    book = ec.read_shadow_book_equity(book_path)
    with pytest.raises(ValueError, match="timezone-aware"):
        ec.build_equity_point(
            book, equity_base_krw=1.0, mode="counterfactual", now=_dt(2026, 8, 4, 11, 0)
        )


def test_concurrent_curve_writes_do_not_lose_a_day(tmp_path):
    """두 writer 가 겹쳐도 하루치 행이 사라지지 않는다(read→merge→write 임계구역)."""
    import threading

    curve = tmp_path / "equity_curve" / "counterfactual.json"

    def _write(day: str) -> None:
        for _ in range(20):
            with ec.equity_curve_write_lock(curve):
                rows = list(ec.load_equity_curve(curve).rows)
                rows.append(ec.EquityPoint(
                    date=day, mode="counterfactual", basis=ec.BASIS_MARK_TO_MARKET_EQUITY,
                    equity_krw=100.0, equity_base_krw=100.0, realized_net_total_krw=0.0,
                    open_positions_value_krw=0.0, unrealized_pnl_krw=0.0, cost_basis_krw=0.0,
                    position_count=0, unmarked_position_count=0, mark_asof=None,
                    intraday=False, recorded_at_utc=f"{day}T06:00:00+00:00",
                ))
                ec.write_equity_curve(
                    curve, tuple({p.date: p for p in rows}.values()), mode="counterfactual"
                )

    threads = [threading.Thread(target=_write, args=(d,))
               for d in ("2026-08-01", "2026-08-02")]
    for thread in threads:
        thread.start()
    for thread in threads:
        thread.join()

    ledger = ec.load_equity_curve(curve)
    assert {row.date for row in ledger.rows} == {"2026-08-01", "2026-08-02"}
