"""flow/11 ④ — 주간 캘리브레이션 리포트 (build_calibration_report + 래퍼).

봇-off·측정 전용·evidence-only(자동 조정 값 0)·order_loop/레지스트리 무접촉. trade_events 원장 →
전략별 net-R + 현 prior + owner 검토 판정 + §9.7 divergence/fallback 진단.
"""

from __future__ import annotations

import importlib.util
import json
from pathlib import Path

import pytest

from stockbot.learning.exit_attribution.journal_writer import TradeJournalWriter
from stockbot.learning.measurement.calibration_report import (
    CALIBRATION_REPORT_VERSION,
    SAMPLE_MIN,
    build_calibration_report,
)
from stockbot.shared.contracts.trade_journal import (
    ClosedOutcome,
    EntrySnapshot,
    ExitReason,
    ExitTier,
    Market,
    TradeEvent,
    TradeEventType,
    TradeSide,
    make_event_id,
)
from stockbot.shared.quant.trade_attribution import PnlAttribution

# ----------------------------------------------------------------------------- event fixtures


def _entry(
    trade_id: str,
    *,
    setup: str | None,
    strategy_id: str | None = None,
    allowed_playbooks: list[str] | None = None,
    candidate_types: list[str] | None = None,
    ts: str = "2026-07-06T00:00:00Z",
) -> EntrySnapshot:
    fs: dict[str, object] = {}
    if allowed_playbooks is not None:
        fs["allowed_playbooks"] = allowed_playbooks
    if candidate_types is not None:
        fs["candidate_types"] = candidate_types
    if strategy_id is not None:
        fs["strategy_id"] = strategy_id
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
        strategy_id=strategy_id,
        feature_snapshot=fs,
    )


def _entry_ev(trade_id: str, snap: EntrySnapshot) -> TradeEvent:
    return TradeEvent(
        event_id=make_event_id("entry", trade_id, None, 10, 10000.0, snap.entry_decision_ts),
        event_type=TradeEventType.ENTRY_SNAPSHOT,
        trade_id=trade_id,
        ts=snap.entry_decision_ts,
        payload=snap.to_dict(),
    )


def _closed_ev(
    trade_id: str,
    r: float | None,
    ts: str = "2026-07-06T02:00:00Z",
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


def _trade(
    trade_id: str,
    *,
    setup: str | None,
    strategy_id: str | None,
    r: float | None,
    allowed_playbooks: list[str] | None = None,
    candidate_types: list[str] | None = None,
    entry_ts: str = "2026-07-06T00:00:00Z",
) -> list[TradeEvent]:
    snap = _entry(
        trade_id,
        setup=setup,
        strategy_id=strategy_id,
        allowed_playbooks=allowed_playbooks,
        candidate_types=candidate_types,
        ts=entry_ts,
    )
    evs = [_entry_ev(trade_id, snap)]
    if r is not None or setup is not None:
        evs.append(_closed_ev(trade_id, r))
    return evs


_META = {
    "mode": "counterfactual",
    "asof_session": "2026-07-06",
    "created_at": "2026-07-06T18:00:00Z",
}


# ----------------------------------------------------------------------------- meta / empty


def test_report_empty_events_has_meta_and_zero_summary():
    rep = build_calibration_report([], **_META)
    assert rep["generator"] == "calibration_report"
    assert rep["version"] == CALIBRATION_REPORT_VERSION
    assert rep["mode"] == "counterfactual"
    assert rep["sample_min"] == SAMPLE_MIN
    assert rep["relabel_cutoff"] == "2026-07-05"
    assert rep["summary"]["total_trades"] == 0
    assert rep["divergence"] == {"count": 0, "net_r_total": 0.0, "eligible_n": 0}
    assert rep["fallback_shape"] == {"count": 0, "unresolved": 0}
    # 전략은 레지스트리 전량 등재(표본 0 = HOLD).
    assert len(rep["strategies"]) >= 8
    assert all(row["verdict"].startswith("HOLD") for row in rep["strategies"])
    assert all(row["closed_n"] == 0 for row in rep["strategies"])


# ----------------------------------------------------------------------------- 표본하한 판정


def test_sample_min_verdict_hold_vs_review():
    # S01_orb: SAMPLE_MIN 미만 → HOLD, S04_swing_breakout: SAMPLE_MIN 이상 → REVIEW.
    events: list[TradeEvent] = []
    for i in range(SAMPLE_MIN - 1):
        events += _trade(f"orb{i}", setup="INTRADAY_ORB", strategy_id="S01_orb", r=1.0)
    for i in range(SAMPLE_MIN):
        events += _trade(f"sw{i}", setup="SWING_BREAKOUT", strategy_id="S04_swing_breakout", r=0.5)
    rep = build_calibration_report(events, **_META)
    by = {row["strategy_id"]: row for row in rep["strategies"]}
    assert by["S01_orb"]["closed_n"] == SAMPLE_MIN - 1
    assert by["S01_orb"]["verdict"].startswith("HOLD")
    assert by["S04_swing_breakout"]["closed_n"] == SAMPLE_MIN
    assert by["S04_swing_breakout"]["verdict"].startswith("REVIEW")
    # net-R 집계 정합 + 현 prior 값 표 존재(자동 조정 값 없음 — verdict 라벨만).
    assert by["S04_swing_breakout"]["net_r_total"] == SAMPLE_MIN * 0.5
    assert by["S04_swing_breakout"]["net_r_avg"] == 0.5
    assert by["S04_swing_breakout"]["win_rate"] == 1.0
    assert by["S04_swing_breakout"]["current_prior"]["manage"]["tp1_r"] == 1.0
    assert by["S04_swing_breakout"]["current_prior"]["eod_flatten"] is False
    assert by["S01_orb"]["current_prior"]["stop_source"] == "orb_low"
    assert by["S01_orb"]["current_prior"]["eod_flatten"] is True
    # evidence-only: 조정 제안 키가 없어야 함.
    for row in rep["strategies"]:
        assert "suggested" not in json.dumps(row)
        assert "proposed" not in json.dumps(row)


# ----------------------------------------------------------------------------- §9.7 divergence


def test_divergence_count_and_net_r():
    # divergent: primary(setup) != allowed[0]. non-divergent: primary == allowed[0].
    events = (
        # SWING primary but allowed[0]=INTRADAY_MOMENTUM_CHASE → divergence, r=2.0
        _trade(
            "d1", setup="SWING_BREAKOUT", strategy_id="S04_swing_breakout", r=2.0,
            allowed_playbooks=["INTRADAY_MOMENTUM_CHASE", "SWING_BREAKOUT"],
            candidate_types=["SWING_BREAKOUT"], entry_ts="2026-07-06T00:00:00Z",
        )
        # aligned: primary == allowed[0]
        + _trade(
            "a1", setup="INTRADAY_ORB", strategy_id="S01_orb", r=-1.0,
            allowed_playbooks=["INTRADAY_ORB"], candidate_types=["INTRADAY_ORB"],
            entry_ts="2026-07-06T00:00:00Z",
        )
    )
    rep = build_calibration_report(events, **_META)
    assert rep["divergence"]["count"] == 1
    assert rep["divergence"]["net_r_total"] == 2.0
    assert rep["divergence"]["eligible_n"] == 1


# ----------------------------------------------------------------------------- §9.7 fallback shape


def test_fallback_shape_count_and_unresolved():
    events = (
        # SWING style(candidate_types) 인데 primary=INTRADAY_* → fallback shape
        _trade(
            "f1", setup="INTRADAY_MOMENTUM_CHASE", strategy_id="S05_momentum_chase", r=1.0,
            allowed_playbooks=["INTRADAY_MOMENTUM_CHASE"], candidate_types=["SWING_BREAKOUT"],
        )
        # SWING style + SWING primary → 정상(카운트 아님)
        + _trade(
            "f2", setup="SWING_BREAKOUT", strategy_id="S04_swing_breakout", r=1.0,
            allowed_playbooks=["SWING_BREAKOUT"], candidate_types=["SWING_BREAKOUT"],
        )
        # 양 리스트 모두 부재 → 미판정 (union 재구성 불가만 unresolved — 검수 MAJOR 반영)
        + _trade(
            "f3", setup="INTRADAY_ORB", strategy_id="S01_orb", r=1.0,
            allowed_playbooks=None, candidate_types=None,
        )
        # ★ 확장 스윙 회귀(검수 MAJOR 표적 모집단): types 에서 SWING 탈락·playbooks 에만 SWING 잔존
        #   — prefix-only 재구성은 이 케이스를 무음 탈락시켰다. union(_derive_style SSOT)이면 카운트.
        + _trade(
            "f4", setup="INTRADAY_MOMENTUM_CHASE", strategy_id="S05_momentum_chase", r=1.0,
            allowed_playbooks=["INTRADAY_MOMENTUM_CHASE", "SWING_BREAKOUT"],
            candidate_types=["INTRADAY_MOMENTUM"],
        )
        # types 부재·playbooks 만 존재(비스윙) → union 으로 해결 가능(DAY) = 미판정 아님·카운트 아님
        + _trade(
            "f5", setup="INTRADAY_ORB", strategy_id="S01_orb", r=1.0,
            allowed_playbooks=["INTRADAY_ORB"], candidate_types=None,
        )
    )
    rep = build_calibration_report(events, **_META)
    assert rep["fallback_shape"]["count"] == 2  # f1 + f4(확장 스윙)
    assert rep["fallback_shape"]["unresolved"] == 1  # f3 만(양 리스트 부재)


# ----------------------------------------------------------------------------- 재라벨 필터 버킷


def test_relabel_filter_separates_pre_cutoff_multi_playbook():
    events = (
        # pre-cutoff(2026-07-04) ∧ 복수-playbook → relabel_pending(main 제외)
        _trade(
            "old_multi", setup="SWING_BREAKOUT", strategy_id="S04_swing_breakout", r=5.0,
            allowed_playbooks=["INTRADAY_ORB", "SWING_BREAKOUT"],
            candidate_types=["SWING_BREAKOUT"],
            entry_ts="2026-07-04T00:00:00Z",
        )
        # pre-cutoff ∧ 단일-playbook → main(재라벨 위험 없음)
        + _trade(
            "old_single", setup="INTRADAY_ORB", strategy_id="S01_orb", r=1.0,
            allowed_playbooks=["INTRADAY_ORB"], candidate_types=["INTRADAY_ORB"],
            entry_ts="2026-07-04T00:00:00Z",
        )
        # post-cutoff ∧ 복수-playbook → main(sleeve-aware primary 신뢰)
        + _trade(
            "new_multi", setup="SWING_BREAKOUT", strategy_id="S04_swing_breakout", r=2.0,
            allowed_playbooks=["INTRADAY_ORB", "SWING_BREAKOUT"],
            candidate_types=["SWING_BREAKOUT"], entry_ts="2026-07-06T00:00:00Z",
        )
    )
    rep = build_calibration_report(events, **_META)
    assert rep["summary"]["relabel_pending_trades"] == 1
    assert rep["summary"]["main_bucket_trades"] == 2
    assert rep["relabel_pending"]["count"] == 1
    by = {row["strategy_id"]: row for row in rep["strategies"]}
    # old_multi(r=5.0) 는 S04 캘리브레이션에서 제외 → S04 는 new_multi(r=2.0) 만.
    assert by["S04_swing_breakout"]["closed_n"] == 1
    assert by["S04_swing_breakout"]["net_r_total"] == 2.0
    assert by["S01_orb"]["closed_n"] == 1


def test_window_start_excludes_older_entries():
    events = (
        _trade("old", setup="INTRADAY_ORB", strategy_id="S01_orb", r=1.0,
               allowed_playbooks=["INTRADAY_ORB"], entry_ts="2026-06-01T00:00:00Z")
        + _trade("new", setup="INTRADAY_ORB", strategy_id="S01_orb", r=2.0,
                 allowed_playbooks=["INTRADAY_ORB"], entry_ts="2026-07-06T00:00:00Z")
    )
    rep = build_calibration_report(events, window_start="2026-06-30", **_META)
    assert rep["summary"]["total_trades"] == 2
    assert rep["summary"]["in_window_trades"] == 1
    assert rep["summary"]["out_of_window_trades"] == 1
    by = {row["strategy_id"]: row for row in rep["strategies"]}
    assert by["S01_orb"]["closed_n"] == 1
    assert by["S01_orb"]["net_r_total"] == 2.0


# ----------------------------------------------------------------------------- no-op / 결정론


def test_report_open_trade_excluded_from_strategy_but_counted():
    events = _trade("o1", setup=None, strategy_id="S01_orb", r=None,
                    allowed_playbooks=["INTRADAY_ORB"])  # ENTRY 만 → OPEN
    rep = build_calibration_report(events, **_META)
    assert rep["summary"]["open_trades"] == 1
    assert rep["summary"]["closed_trades"] == 0
    by = {row["strategy_id"]: row for row in rep["strategies"]}
    assert by["S01_orb"]["closed_n"] == 0


def test_report_deterministic():
    events = _trade("a1", setup="INTRADAY_ORB", strategy_id="S01_orb", r=1.5,
                    allowed_playbooks=["INTRADAY_ORB"], candidate_types=["INTRADAY_ORB"])
    r1 = build_calibration_report(events, run_id="rid", git_sha="abc1234", **_META)
    r2 = build_calibration_report(events, run_id="rid", git_sha="abc1234", **_META)
    assert r1 == r2


def test_report_malformed_passthrough():
    rep = build_calibration_report([], malformed_events=3, **_META)
    assert rep["summary"]["malformed_events_skipped"] == 3


# ----------------------------------------------------------------------------- 래퍼 (script)

_SCRIPT = Path(__file__).resolve().parents[2] / "scripts" / "run_calibration_report.py"


def _load_script():
    spec = importlib.util.spec_from_file_location("run_calibration_report", _SCRIPT)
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
    for ev in _trade("a1", setup="INTRADAY_ORB", strategy_id="S01_orb", r=2.0,
                     allowed_playbooks=["INTRADAY_ORB"], candidate_types=["INTRADAY_ORB"]):
        writer.emit(ev)

    rc = mod.main([
        "--mode", "counterfactual",
        "--date", "2026-07-06",
        "--days", "7",
        "--log-root", str(log_root),
        "--state-root", str(tmp_path / "state"),
    ])
    assert rc == 0
    out = log_dir / "calibration_report_2026-07-06.json"
    assert out.exists()
    report = json.loads(out.read_text(encoding="utf-8"))
    assert report["mode"] == "counterfactual"
    assert report["window_start"] == "2026-06-30"
    by = {row["strategy_id"]: row for row in report["strategies"]}
    assert by["S01_orb"]["closed_n"] == 1


def test_script_noop_when_no_trade_events(tmp_path: Path):
    mod = _load_script()
    log_root = tmp_path / "logs"
    rc = mod.main([
        "--mode", "counterfactual",
        "--date", "2026-07-06",
        "--log-root", str(log_root),
        "--state-root", str(tmp_path / "state"),
    ])
    assert rc == 0
    assert not (log_root / "counterfactual" / "calibration_report_2026-07-06.json").exists()


def test_script_invalid_mode_returns_2(tmp_path: Path):
    mod = _load_script()
    rc = mod.main(["--mode", "bogus", "--log-root", str(tmp_path / "logs")])
    assert rc == 2


def test_script_invalid_days_returns_2(tmp_path: Path):
    mod = _load_script()
    rc = mod.main(["--days", "0", "--log-root", str(tmp_path / "logs")])
    assert rc == 2


def test_window_end_excludes_entries_after_asof():
    """재검 MINOR(2026-07-06): backdated 재실행 — asof(window_end) 이후 진입 trade 제외 회귀."""
    events = (
        _trade("in_w", setup="SWING_BREAKOUT", strategy_id="S04_swing_breakout", r=1.0,
               allowed_playbooks=["SWING_BREAKOUT"], candidate_types=["SWING_BREAKOUT"],
               entry_ts="2026-07-06T00:00:00Z")
        + _trade("after_asof", setup="SWING_BREAKOUT", strategy_id="S04_swing_breakout", r=9.0,
                 allowed_playbooks=["SWING_BREAKOUT"], candidate_types=["SWING_BREAKOUT"],
                 entry_ts="2026-07-08T00:00:00Z")
    )
    meta = dict(_META)
    rep = build_calibration_report(events, window_start="2026-07-06", window_end="2026-07-06", **meta)
    assert rep["summary"]["in_window_trades"] == 1
    assert rep["summary"]["out_of_window_trades"] == 1
    assert rep["window_end"] == "2026-07-06"


def test_calibration_net_r_is_raw_not_shrunk():
    """CROSS_REVIEW F4 정직 표기: 캘리브레이션 net-R 은 raw 평균이지 shrunk 아님.

    ``_strategy_rows`` 는 shrinkage_k=0 으로 집계하므로 ``net_r_avg`` = 원 산술평균이어야 한다
    (소표본을 global 로 수축한 값이 아님) + 리포트에 shrunk 라벨/필드가 새지 않는지 lock.
    """
    events = (
        _trade("t1", setup="SWING_BREAKOUT", strategy_id="S04_swing_breakout", r=3.0,
               allowed_playbooks=["SWING_BREAKOUT"], candidate_types=["SWING_BREAKOUT"])
        + _trade("t2", setup="SWING_BREAKOUT", strategy_id="S04_swing_breakout", r=-1.0,
                 allowed_playbooks=["SWING_BREAKOUT"], candidate_types=["SWING_BREAKOUT"])
    )
    rep = build_calibration_report(events, **_META)
    row = next(r for r in rep["strategies"] if r["strategy_id"] == "S04_swing_breakout")
    assert row["closed_n"] == 2
    assert row["net_r_avg"] == pytest.approx(1.0)  # (3 + -1)/2 = raw mean, shrink 아님
    assert "shrunk" not in json.dumps(rep, ensure_ascii=False)  # shrunk 오라벨 누수 0
