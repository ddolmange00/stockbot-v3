"""flow/10 D3 — cohort 측정 리포트 (read_trade_events + build_cohort_report) + launchd 래퍼.

봇-off·측정 전용·order_loop 무접촉. trade_events 원장 → setup별 net-R 코호트 스냅샷
(prior-first: 이론 prior 를 shadow 성과로 조정하는 입력).
"""

from __future__ import annotations

import importlib.util
import json
from pathlib import Path

import pytest
from trade.learn.exit_attribution.cohort_report import (
    COHORT_REPORT_VERSION,
    build_cohort_report,
    read_trade_events,
    summarize_leg_firing,
)
from trade.learn.exit_attribution.journal_writer import TRADE_EVENTS_LOG, TradeJournalWriter
from trade.shared.contracts.trade_journal import (
    ClosedOutcome,
    EntrySnapshot,
    ExitReason,
    ExitTier,
    Market,
    TradeEvent,
    TradeEventType,
    TradeFill,
    TradeSide,
    make_event_id,
)
from trade.shared.quant.trade_attribution import PnlAttribution

# ----------------------------------------------------------------------------- event fixtures


def _entry(trade_id: str, setup: str | None, ts: str = "2026-06-29T00:00:00Z") -> EntrySnapshot:
    return EntrySnapshot(
        trade_id=trade_id,
        symbol="005930",
        market=Market.KOSPI,
        side=TradeSide.LONG,
        entry_decision_ts=ts,
        target_qty=10,
        entry_avg_fill_price_krw=10000.0,
        initial_stop_price_krw=9000.0,
        initial_risk_per_share_krw=1000.0,
        setup_archetype=setup,
    )


def _entry_ev(trade_id: str, setup: str | None, ts: str = "2026-06-29T00:00:00Z") -> TradeEvent:
    return TradeEvent(
        event_id=make_event_id("entry", trade_id, None, 10, 10000.0, ts),
        event_type=TradeEventType.ENTRY_SNAPSHOT,
        trade_id=trade_id,
        ts=ts,
        payload=_entry(trade_id, setup, ts).to_dict(),
    )


def _closed_ev(
    trade_id: str,
    r: float | None,
    ts: str = "2026-06-29T02:00:00Z",
    reason: ExitReason = ExitReason.TRAILING_STOP_HIT,
) -> TradeEvent:
    pnl = PnlAttribution(realized_r_multiple=r) if r is not None else None
    outcome = ClosedOutcome(exit_reason=reason, exit_tier=ExitTier.FINAL, closed_qty=10, pnl=pnl)
    return TradeEvent(
        event_id=make_event_id("closed", trade_id, None, 10, 0.0, ts),
        event_type=TradeEventType.TRADE_CLOSED,
        trade_id=trade_id,
        ts=ts,
        payload=outcome.to_dict(),
    )


def _closed_trade_events(trade_id: str, setup: str, r: float) -> list[TradeEvent]:
    return [_entry_ev(trade_id, setup), _closed_ev(trade_id, r)]


def _fill_ev(trade_id: str, qty: int, price: float, fill_id: str, ts: str, **leg) -> TradeEvent:
    fill = TradeFill(side=TradeSide.LONG, qty=qty, price_krw=price, ts=ts, fill_id=fill_id, **leg)
    return TradeEvent(
        event_id=make_event_id("fill", trade_id, fill_id, qty, price, ts),
        event_type=TradeEventType.FILL, trade_id=trade_id, ts=ts, payload=fill.to_dict(),
    )


# ----------------------------------------------------------------- #12t leg 실발화 집계


def test_summarize_leg_firing_zero_for_plain_fills():
    from trade.learn.exit_attribution.closed_trade_builder import build_closed_trades
    events = [_entry_ev("t1", "INTRADAY_ORB"),
              _fill_ev("t1", 10, 10000.0, "f1", "2026-06-29T00:01:00Z"),
              _closed_ev("t1", 1.0)]
    lf = summarize_leg_firing(build_closed_trades(events))
    assert lf == {"pyramid_add_fills": 0, "pyramid_trades": 0, "max_pyramid_count": 0,
                  "ladder_add_fills": 0, "ladder_trades": 0}


def test_report_leg_firing_counts_pyramid_and_ladder():
    events = [
        _entry_ev("t1", "INTRADAY_ORB"),
        _fill_ev("t1", 10, 10000.0, "f1", "2026-06-29T00:01:00Z"),                    # 진입 leg1(메타 없음)
        _fill_ev("t1", 8, 9800.0, "f2", "2026-06-29T00:30:00Z", tranche_id=2),        # 2차진입 ladder add
        _fill_ev("t1", 6, 10500.0, "f3", "2026-06-29T01:00:00Z",
                 is_pyramid=True, pyramid_count=1),                                    # 불타기 add
        _fill_ev("t1", 4, 11000.0, "f4", "2026-06-29T01:30:00Z",
                 is_pyramid=True, pyramid_count=2),                                    # 불타기 add 2
        _closed_ev("t1", 2.5),
    ]
    rep = build_cohort_report(events, **_META)
    lf = rep["leg_firing"]
    assert lf["pyramid_add_fills"] == 2
    assert lf["pyramid_trades"] == 1
    assert lf["max_pyramid_count"] == 2
    assert lf["ladder_add_fills"] == 1
    assert lf["ladder_trades"] == 1


# ----------------------------------------------------------------------------- read_trade_events


def test_read_missing_file_returns_empty(tmp_path: Path):
    events, malformed = read_trade_events(tmp_path / "nope.jsonl")
    assert events == []
    assert malformed == 0


def test_read_round_trip_writer_to_reader(tmp_path: Path):
    # 학습루프 물리 경로: writer → 파일 → reader → TradeEvent[] (sink E2E 동형).
    writer = TradeJournalWriter(tmp_path)
    evs = _closed_trade_events("t1", "INTRADAY_ORB", 2.0)
    for ev in evs:
        assert writer.emit(ev) is True
    events, malformed = read_trade_events(tmp_path / TRADE_EVENTS_LOG)
    assert malformed == 0
    assert [e.event_id for e in events] == [e.event_id for e in evs]
    assert [e.event_type for e in events] == [e.event_type for e in evs]


def test_read_malformed_event_skipped_and_counted(tmp_path: Path):
    path = tmp_path / TRADE_EVENTS_LOG
    good = _entry_ev("t1", "INTRADAY_ORB")
    lines = [
        json.dumps(good.to_dict()),
        json.dumps({"event_id": "x", "trade_id": "t2", "ts": "z"}),  # event_type 결손 → from_dict raise
        json.dumps(["not", "a", "dict"]),  # 비-dict 라인
    ]
    path.write_text("\n".join(lines) + "\n", encoding="utf-8")
    events, malformed = read_trade_events(path)
    assert len(events) == 1  # good 만 통과
    assert events[0].trade_id == "t1"
    assert events[0].event_type is TradeEventType.ENTRY_SNAPSHOT
    assert malformed == 2  # event_type 결손 + 비-dict


def test_read_corrupt_json_line_raises(tmp_path: Path):
    path = tmp_path / TRADE_EVENTS_LOG
    path.write_text("{not valid json\n", encoding="utf-8")
    with pytest.raises(json.JSONDecodeError):
        read_trade_events(path)


# ----------------------------------------------------------------------------- build_cohort_report

_META = {"mode": "counterfactual", "asof_session": "2026-06-29", "created_at": "2026-06-29T18:00:00Z"}


def test_report_empty_events_has_meta_and_zero_summary():
    rep = build_cohort_report([], **_META)
    assert rep["generator"] == "cohort_report"
    assert rep["version"] == COHORT_REPORT_VERSION
    assert rep["mode"] == "counterfactual"
    assert rep["asof_session"] == "2026-06-29"
    assert rep["cohorts"] == []
    assert rep["summary"] == {
        "total_trades": 0,
        "closed_trades": 0,
        "open_trades": 0,
        "eligible_trades": 0,
        "cohort_count": 0,
        "malformed_events_skipped": 0,
    }


def test_report_aggregates_two_setups():
    events = (
        _closed_trade_events("a1", "INTRADAY_ORB", 2.0)
        + _closed_trade_events("a2", "INTRADAY_ORB", -1.0)
        + _closed_trade_events("b1", "SWING_BREAKOUT", -1.0)
    )
    rep = build_cohort_report(events, shrinkage_k=0.0, **_META)
    by = {c["setup_archetype"]: c for c in rep["cohorts"]}
    assert by["INTRADAY_ORB"]["n"] == 2
    assert by["INTRADAY_ORB"]["expectancy_r"] == pytest.approx(0.5)
    assert by["SWING_BREAKOUT"]["n"] == 1
    assert rep["summary"]["total_trades"] == 3
    assert rep["summary"]["closed_trades"] == 3
    assert rep["summary"]["open_trades"] == 0
    assert rep["summary"]["eligible_trades"] == 3
    assert rep["summary"]["cohort_count"] == 2
    # 랭킹: shrunk expectancy 내림차순 → INTRADAY_ORB(+0.5) > SWING_BREAKOUT(-1.0).
    assert [c["setup_archetype"] for c in rep["cohorts"]] == ["INTRADAY_ORB", "SWING_BREAKOUT"]


def test_report_open_trade_excluded_from_cohorts_but_counted():
    events = [_entry_ev("open1", "INTRADAY_ORB")]  # ENTRY 만, TRADE_CLOSED 없음 → OPEN
    rep = build_cohort_report(events, **_META)
    assert rep["cohorts"] == []
    assert rep["summary"]["total_trades"] == 1
    assert rep["summary"]["open_trades"] == 1
    assert rep["summary"]["closed_trades"] == 0
    assert rep["summary"]["eligible_trades"] == 0


def test_report_closed_without_realized_r_not_eligible():
    # CLOSED 이나 realized_r 결손(pnl None) → cohort 입력 자격 0(setup_archetype 있어도).
    events = [_entry_ev("c1", "INTRADAY_ORB"), _closed_ev("c1", None)]
    rep = build_cohort_report(events, **_META)
    assert rep["cohorts"] == []
    assert rep["summary"]["closed_trades"] == 1
    assert rep["summary"]["eligible_trades"] == 0


def test_report_none_setup_excluded():
    events = [_entry_ev("n1", None), _closed_ev("n1", 2.0)]  # setup None → 미상 → 제외
    rep = build_cohort_report(events, **_META)
    assert rep["cohorts"] == []
    assert rep["summary"]["closed_trades"] == 1
    assert rep["summary"]["eligible_trades"] == 0


def test_report_deterministic():
    events = _closed_trade_events("a1", "INTRADAY_ORB", 1.5)
    r1 = build_cohort_report(events, run_id="rid", git_sha="abc1234", **_META)
    r2 = build_cohort_report(events, run_id="rid", git_sha="abc1234", **_META)
    assert r1 == r2


def test_report_shrinkage_k_passthrough():
    # k=0 → shrunk == mean. k>0 → 소표본을 global mean 으로 수축(다름).
    events = (
        _closed_trade_events("a1", "INTRADAY_ORB", 3.0)
        + _closed_trade_events("b1", "SWING_BREAKOUT", -3.0)
    )
    r0 = build_cohort_report(events, shrinkage_k=0.0, **_META)
    rk = build_cohort_report(events, shrinkage_k=10.0, **_META)
    by0 = {c["setup_archetype"]: c for c in r0["cohorts"]}
    byk = {c["setup_archetype"]: c for c in rk["cohorts"]}
    assert by0["INTRADAY_ORB"]["expectancy_r_shrunk"] == pytest.approx(3.0)
    # global mean = 0 → shrunk pulls toward 0.
    assert byk["INTRADAY_ORB"]["expectancy_r_shrunk"] == pytest.approx(3.0 / 11.0)
    assert rk["shrinkage_k"] == 10.0


def test_report_malformed_passthrough():
    rep = build_cohort_report([], malformed_events=3, **_META)
    assert rep["summary"]["malformed_events_skipped"] == 3


# ----------------------------------------------------------------------------- launchd 래퍼 (script)

_SCRIPT = Path(__file__).resolve().parents[2] / "scripts" / "run_eod_cohort.py"


def _load_script():
    spec = importlib.util.spec_from_file_location("run_eod_cohort", _SCRIPT)
    assert spec is not None and spec.loader is not None
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


def test_script_writes_report_for_counterfactual(tmp_path: Path):
    mod = _load_script()
    log_root = tmp_path / "logs"
    log_dir = log_root / "counterfactual"
    log_dir.mkdir(parents=True)
    writer = TradeJournalWriter(log_dir)
    for ev in _closed_trade_events("a1", "INTRADAY_ORB", 2.0):
        writer.emit(ev)

    rc = mod.main([
        "--mode", "counterfactual",
        "--date", "2026-06-29",
        "--log-root", str(log_root),
        "--state-root", str(tmp_path / "state"),
    ])
    assert rc == 0
    out = log_dir / "cohort_report_2026-06-29.json"
    assert out.exists()
    report = json.loads(out.read_text(encoding="utf-8"))
    assert report["mode"] == "counterfactual"
    assert report["summary"]["eligible_trades"] == 1
    assert report["cohorts"][0]["setup_archetype"] == "INTRADAY_ORB"


def test_script_noop_when_no_trade_events(tmp_path: Path):
    mod = _load_script()
    log_root = tmp_path / "logs"
    rc = mod.main([
        "--mode", "counterfactual",
        "--date", "2026-06-29",
        "--log-root", str(log_root),
        "--state-root", str(tmp_path / "state"),
    ])
    assert rc == 0
    # no-op: 리포트 미생성.
    assert not (log_root / "counterfactual" / "cohort_report_2026-06-29.json").exists()


def test_script_invalid_mode_returns_2(tmp_path: Path):
    mod = _load_script()
    rc = mod.main(["--mode", "bogus", "--log-root", str(tmp_path / "logs")])
    assert rc == 2
