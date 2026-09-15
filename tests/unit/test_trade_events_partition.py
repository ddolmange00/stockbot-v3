"""flow D4-S1+S2 — trade_events 날짜파티션 writer + reader span-glob.

writer 가 ``session_date`` 주입 시 ``trade_events-<date>.jsonl`` 로 쓰고(미주입=legacy byte-identical),
reader 가 legacy 단일 + 날짜파티션 전부를 span-glob 해 cross-day(swing) 페어링까지 살리는지 검증.
순수 substrate(order_loop 무접촉)·결정론. D7(ShadowBook durable) + D4 상호작용 E2E 포함.
"""
from __future__ import annotations

import json
from datetime import UTC, datetime
from pathlib import Path

import pytest

from stockbot.app.runtime.shadow_lifecycle import ShadowBook
from stockbot.learning.exit_attribution import (
    TRADE_EVENTS_GLOB,
    TRADE_EVENTS_LOG,
    TradeJournalWriter,
    build_closed_trades,
    read_trade_events_span,
    trade_event_partition_paths,
    trade_events_filename,
)
from stockbot.learning.trade_journal_sink import TradeJournalSink
from stockbot.shared.contracts.candidate_schema import (
    CandidateItem,
    EngineFamilyScores,
    KeyLevels,
)
from stockbot.shared.contracts.feed_models import PriceSnapshot
from stockbot.shared.contracts.trade_journal import (
    ClosedOutcome,
    EntrySnapshot,
    ExitReason,
    ExitTier,
    Market,
    TradeEvent,
    TradeEventType,
    TradeSide,
    TradeStatus,
    make_event_id,
)
from stockbot.shared.paths import shadow_comparison_book_dir
from stockbot.shared.quant.trade_attribution import PnlAttribution

from ._shadow_keys import _has_pos

# ----------------------------------------------------------------------------- event fixtures


def _entry_ev(trade_id: str, setup: str, ts: str) -> TradeEvent:
    snap = EntrySnapshot(
        trade_id=trade_id, symbol="005930", market=Market.KOSPI, side=TradeSide.LONG,
        entry_decision_ts=ts, target_qty=10, entry_avg_fill_price_krw=10000.0,
        initial_stop_price_krw=9000.0, initial_risk_per_share_krw=1000.0, setup_archetype=setup,
    )
    return TradeEvent(
        event_id=make_event_id("entry", trade_id, None, 10, 10000.0, ts),
        event_type=TradeEventType.ENTRY_SNAPSHOT, trade_id=trade_id, ts=ts, payload=snap.to_dict(),
    )


def _closed_ev(trade_id: str, r: float, ts: str) -> TradeEvent:
    outcome = ClosedOutcome(
        exit_reason=ExitReason.TRAILING_STOP_HIT, exit_tier=ExitTier.FINAL, closed_qty=10,
        pnl=PnlAttribution(realized_r_multiple=r),
    )
    return TradeEvent(
        event_id=make_event_id("closed", trade_id, None, 10, 0.0, ts),
        event_type=TradeEventType.TRADE_CLOSED, trade_id=trade_id, ts=ts, payload=outcome.to_dict(),
    )


# ----------------------------------------------------------------------------- trade_events_filename


def test_filename_none_is_legacy():
    assert trade_events_filename(None) == TRADE_EVENTS_LOG == "trade_events.jsonl"


def test_filename_date_is_partitioned():
    assert trade_events_filename("2026-06-29") == "trade_events-2026-06-29.jsonl"
    # 공백 trim
    assert trade_events_filename(" 2026-06-29 ") == "trade_events-2026-06-29.jsonl"


@pytest.mark.parametrize("bad", ["2026-6-29", "20260629", "2026/06/29", "yesterday", "", "../etc"])
def test_filename_invalid_date_raises(bad: str):
    with pytest.raises(ValueError, match="YYYY-MM-DD"):
        trade_events_filename(bad)


def test_legacy_not_matched_by_dated_glob():
    # legacy(trade_events.jsonl)는 날짜 glob(trade_events-*.jsonl)에 잡히지 않아야(이중 집계 차단).
    assert not Path(TRADE_EVENTS_LOG).match(TRADE_EVENTS_GLOB)
    assert Path("trade_events-2026-06-29.jsonl").match(TRADE_EVENTS_GLOB)


# ----------------------------------------------------------------------------- writer date partition


def test_writer_default_writes_legacy_byte_identical(tmp_path: Path):
    # session_date 미주입 = 전환 前 동작(legacy 파일·byte-identical).
    writer = TradeJournalWriter(tmp_path)
    writer.emit(_entry_ev("t1", "SWING_BREAKOUT", "2026-06-29T01:00:00Z"))
    assert (tmp_path / "trade_events.jsonl").exists()
    assert not list(tmp_path.glob("trade_events-*.jsonl"))


def test_writer_session_date_writes_partition(tmp_path: Path):
    writer = TradeJournalWriter(tmp_path, session_date="2026-06-29")
    writer.emit(_entry_ev("t1", "SWING_BREAKOUT", "2026-06-29T01:00:00Z"))
    assert (tmp_path / "trade_events-2026-06-29.jsonl").exists()
    assert not (tmp_path / "trade_events.jsonl").exists()  # legacy 미생성


# ----------------------------------------------------------------------------- partition discovery


def test_partition_paths_empty_dir(tmp_path: Path):
    assert trade_event_partition_paths(tmp_path) == []


def test_partition_paths_nonexistent_dir(tmp_path: Path):
    assert trade_event_partition_paths(tmp_path / "nope") == []


def test_partition_paths_legacy_only(tmp_path: Path):
    (tmp_path / "trade_events.jsonl").write_text("", encoding="utf-8")
    assert trade_event_partition_paths(tmp_path) == [tmp_path / "trade_events.jsonl"]


def test_partition_paths_ordering_legacy_then_dated_sorted(tmp_path: Path):
    # 의도된 순서: legacy 먼저 → 날짜 오름차순(결정론).
    for name in [
        "trade_events.jsonl",
        "trade_events-2026-06-30.jsonl",
        "trade_events-2026-06-28.jsonl",
        "trade_events-2026-06-29.jsonl",
        "cohort_report_2026-06-29.json",  # 무관 파일 미포함
        "alerts.jsonl",  # 무관
    ]:
        (tmp_path / name).write_text("", encoding="utf-8")
    got = [p.name for p in trade_event_partition_paths(tmp_path)]
    assert got == [
        "trade_events.jsonl",
        "trade_events-2026-06-28.jsonl",
        "trade_events-2026-06-29.jsonl",
        "trade_events-2026-06-30.jsonl",
    ]


# ----------------------------------------------------------------------------- read_trade_events_span


def test_span_reads_legacy_and_dated_and_sums_malformed(tmp_path: Path):
    (tmp_path / "trade_events.jsonl").write_text(
        json.dumps(_entry_ev("t1", "SWING_BREAKOUT", "2026-06-28T01:00:00Z").to_dict()) + "\n"
        + json.dumps({"event_id": "x", "trade_id": "t9", "ts": "z"}) + "\n",  # malformed
        encoding="utf-8",
    )
    (tmp_path / "trade_events-2026-06-29.jsonl").write_text(
        json.dumps(_entry_ev("t2", "SWING_BREAKOUT", "2026-06-29T01:00:00Z").to_dict()) + "\n"
        + json.dumps(["not", "a", "dict"]) + "\n",  # malformed
        encoding="utf-8",
    )
    events, malformed = read_trade_events_span(tmp_path)
    assert [e.trade_id for e in events] == ["t1", "t2"]
    assert malformed == 2  # 파일별 합산


def test_span_corrupt_line_raises(tmp_path: Path):
    (tmp_path / "trade_events-2026-06-29.jsonl").write_text("{bad json\n", encoding="utf-8")
    with pytest.raises(json.JSONDecodeError):
        read_trade_events_span(tmp_path)


def test_span_empty_dir_returns_empty(tmp_path: Path):
    events, malformed = read_trade_events_span(tmp_path)
    assert events == [] and malformed == 0


def test_comparison_arm_events_are_opt_in_and_known_arms_only(tmp_path: Path):
    TradeJournalWriter(tmp_path).emit(
        _entry_ev("selected", "SWING_BREAKOUT", "2026-06-29T01:00:00Z")
    )
    for arm, trade_id in (
        ("DETERMINISTIC_BASELINE", "baseline"),
        ("ELIGIBLE_NOT_SELECTED", "not-selected"),
    ):
        TradeJournalWriter(shadow_comparison_book_dir(tmp_path, arm)).emit(
            _entry_ev(trade_id, "SWING_BREAKOUT", "2026-06-29T01:00:00Z")
        )
    TradeJournalWriter(tmp_path / "comparison_arms" / "unknown").emit(
        _entry_ev("unknown", "SWING_BREAKOUT", "2026-06-29T01:00:00Z")
    )

    operational, _ = read_trade_events_span(tmp_path)
    experiment, _ = read_trade_events_span(tmp_path, include_comparison_arms=True)

    assert [event.trade_id for event in operational] == ["selected"]
    assert [event.trade_id for event in experiment] == [
        "selected", "baseline", "not-selected",
    ]


# ----------------------------------------------------------------------------- cross-day pairing (핵심)


def test_cross_day_pairing_entry_day1_close_day2(tmp_path: Path):
    """swing: ENTRY 가 day-1 파티션, TRADE_CLOSED 가 day-2 파티션 → span reader 가 cross-file 페어링 → CLOSED.

    날짜파티션의 핵심 불변식 — 같은 trade_id 의 진입/청산이 다른 날 파일에 흩어져도 reader span + builder
    event_id/trade_id 페어링으로 1 ClosedTrade 로 결합(D7 cross-restart 페어링과 동형).
    """
    day1 = TradeJournalWriter(tmp_path, session_date="2026-06-29")
    day1.emit(_entry_ev("t1", "SWING_BREAKOUT", "2026-06-29T01:00:00Z"))
    day2 = TradeJournalWriter(tmp_path, session_date="2026-06-30")
    day2.emit(_closed_ev("t1", 2.0, "2026-06-30T05:00:00Z"))

    events, malformed = read_trade_events_span(tmp_path)
    assert malformed == 0
    trades = build_closed_trades(events)
    assert len(trades) == 1
    assert trades[0].status is TradeStatus.CLOSED
    assert trades[0].entry.setup_archetype == "SWING_BREAKOUT"


def test_round_trip_partition_writer_to_span_reader(tmp_path: Path):
    # writer 날짜파티션 → span reader → build_closed_trades CLOSED(학습루프 물리 경로·byte 동작 보존).
    w = TradeJournalWriter(tmp_path, session_date="2026-06-29")
    w.emit(_entry_ev("t1", "SWING_BREAKOUT", "2026-06-29T01:00:00Z"))
    w.emit(_closed_ev("t1", 1.5, "2026-06-29T03:00:00Z"))
    events, _ = read_trade_events_span(tmp_path)
    trades = build_closed_trades(events)
    assert [t.status for t in trades] == [TradeStatus.CLOSED]


# ----------------------------------------------------------------------------- sink wiring (order-path 인접)


def test_sink_session_date_writes_partition(tmp_path: Path):
    # TradeJournalSink(session_date=...) 가 writer 로 전달 → 날짜파티션. emit/페어링 로직 무변경(가산).
    sink = TradeJournalSink(tmp_path, session_date="2026-06-29")
    sink._writer.emit(_entry_ev("t1", "SWING_BREAKOUT", "2026-06-29T01:00:00Z"))
    assert (tmp_path / "trade_events-2026-06-29.jsonl").exists()


def test_sink_default_legacy_byte_identical(tmp_path: Path):
    sink = TradeJournalSink(tmp_path)
    sink._writer.emit(_entry_ev("t1", "SWING_BREAKOUT", "2026-06-29T01:00:00Z"))
    assert (tmp_path / "trade_events.jsonl").exists()
    assert not list(tmp_path.glob("trade_events-*.jsonl"))


def test_sink_bind_session_date_rotates_partition(tmp_path: Path):
    # order_tick 가 매 틱 호출하는 bind: 날짜 롤 시 새 파티션으로 회전(cross-midnight)·같은 날짜=no-op.
    sink = TradeJournalSink(tmp_path)  # None → legacy default
    sink.bind_session_date("2026-06-29")
    sink._writer.emit(_entry_ev("t1", "SWING_BREAKOUT", "2026-06-29T05:00:00Z"))
    # 같은 날짜 재bind = no-op(writer 동일 객체·_seen 보존)
    same_writer = sink._writer
    sink.bind_session_date("2026-06-29")
    assert sink._writer is same_writer
    # 자정 롤 → 새 파티션 writer
    sink.bind_session_date("2026-06-30")
    sink._writer.emit(_closed_ev("t1", 1.0, "2026-06-30T01:00:00Z"))
    assert (tmp_path / "trade_events-2026-06-29.jsonl").exists()
    assert (tmp_path / "trade_events-2026-06-30.jsonl").exists()
    assert not (tmp_path / "trade_events.jsonl").exists()
    # span reader 가 두 파티션을 합쳐 1 CLOSED(cross-midnight 페어링)
    events, _ = read_trade_events_span(tmp_path)
    trades = build_closed_trades(events)
    assert [t.status for t in trades] == [TradeStatus.CLOSED]


# ----------------------------------------------------------------------------- ShadowBook D4 x D7 E2E


_RUN1 = "counterfactual-20260629010000-aa11"
_RUN2 = "counterfactual-20260630010000-bb22"


def _cand(symbol: str = "005930") -> CandidateItem:
    return CandidateItem(
        symbol=symbol, rank=1, context_score=80.0, intraday_potential_score=70.0,
        swing_context_score=60.0, candidate_types=("SWING_BREAKOUT",),
        engine_family_scores=EngineFamilyScores(liquidity=90.0),
        allowed_playbooks=("SWING_BREAKOUT",),
        key_levels=KeyLevels(orb_high=72000.0, support=70000.0, resistance=80000.0),
        activation_required=("rvol_confirm",), risk_flags=(), engine_votes=(),
        market_cap_krw=5.0e11,
        scenario_entry=72000.0, scenario_stop=70000.0, scenario_target=80000.0,
    )


def test_shadowbook_cross_restart_cross_day_partition_pairs(tmp_path: Path):
    """D4 x D7: day-1 run 진입(trade_events-day1) → 재시작 day-2 run 청산(trade_events-day2) →
    span reader 가 두 파티션을 합쳐 ENTRY(run1)↔CLOSE(run2) 페어링 → CLOSED(swing/overnight orphan 차단)."""
    # day-1: 진입(stop 70000, entry 72000) → shadow_book.json 영속 + trade_events-2026-06-29.jsonl
    book1 = ShadowBook(tmp_path, run_id=_RUN1, session_date="2026-06-29")
    now1 = datetime(2026, 6, 29, 1, 0, 0, tzinfo=UTC)
    assert book1.consider_entry(_cand(), PriceSnapshot(symbol="005930", ts_iso=now1.isoformat(), price=72000.0), would_trigger=True, now=now1)
    assert (tmp_path / "trade_events-2026-06-29.jsonl").exists()

    # day-2: 새 run 이 book 복원(이전 trade_id 보존) → 가격 급락(stop 이탈) → 완전청산 TRADE_CLOSED
    book2 = ShadowBook(tmp_path, run_id=_RUN2, session_date="2026-06-30")
    assert _has_pos(book2, "005930")  # D7 복원
    now2 = datetime(2026, 6, 30, 5, 0, 0, tzinfo=UTC)
    book2.consider_manage("005930", PriceSnapshot(symbol="005930", ts_iso=now2.isoformat(), price=69000.0), now=now2)
    assert not _has_pos(book2, "005930")  # 완전청산
    assert (tmp_path / "trade_events-2026-06-30.jsonl").exists()

    # span reader: 두 날짜 파티션 합쳐 1 CLOSED trade.
    events, malformed = read_trade_events_span(tmp_path)
    assert malformed == 0
    trades = build_closed_trades(events)
    assert len(trades) == 1
    assert trades[0].status is TradeStatus.CLOSED
    assert trades[0].entry.setup_archetype == "SWING_BREAKOUT"
