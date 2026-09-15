"""flow/10 D3 — cohort 측정 리포트 (read_trade_events + build_cohort_report) + launchd 래퍼.

봇-off·측정 전용·order_loop 무접촉. trade_events 원장 → setup별 net-R 코호트 스냅샷
(prior-first: 이론 prior 를 shadow 성과로 조정하는 입력).
"""

from __future__ import annotations

import importlib.util
import json
from pathlib import Path

import pytest

from stockbot.learning.exit_attribution.cohort_report import (
    COHORT_REPORT_VERSION,
    SITUATION_COHORT_MIN_N,
    build_cohort_report,
    read_trade_events,
    summarize_leg_firing,
)
from stockbot.learning.exit_attribution.journal_writer import TRADE_EVENTS_LOG, TradeJournalWriter
from stockbot.shared.contracts.trade_journal import (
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
from stockbot.shared.paths import shadow_comparison_book_dir
from stockbot.shared.quant.trade_attribution import PnlAttribution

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
    from stockbot.learning.exit_attribution.closed_trade_builder import build_closed_trades
    events = [_entry_ev("t1", "SWING_BREAKOUT"),
              _fill_ev("t1", 10, 10000.0, "f1", "2026-06-29T00:01:00Z"),
              _closed_ev("t1", 1.0)]
    lf = summarize_leg_firing(build_closed_trades(events))
    assert lf == {"pyramid_add_fills": 0, "pyramid_trades": 0, "max_pyramid_count": 0,
                  "ladder_add_fills": 0, "ladder_trades": 0}


def test_report_leg_firing_counts_pyramid_and_ladder():
    events = [
        _entry_ev("t1", "SWING_BREAKOUT"),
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
    evs = _closed_trade_events("t1", "SWING_BREAKOUT", 2.0)
    for ev in evs:
        assert writer.emit(ev) is True
    events, malformed = read_trade_events(tmp_path / TRADE_EVENTS_LOG)
    assert malformed == 0
    assert [e.event_id for e in events] == [e.event_id for e in evs]
    assert [e.event_type for e in events] == [e.event_type for e in evs]


def test_read_malformed_event_skipped_and_counted(tmp_path: Path):
    path = tmp_path / TRADE_EVENTS_LOG
    good = _entry_ev("t1", "SWING_BREAKOUT")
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
        _closed_trade_events("a1", "SWING_BREAKOUT", 2.0)
        + _closed_trade_events("a2", "SWING_BREAKOUT", -1.0)
        + _closed_trade_events("b1", "EVENT_CONTINUATION", -1.0)
    )
    rep = build_cohort_report(events, shrinkage_k=0.0, **_META)
    by = {c["setup_archetype"]: c for c in rep["cohorts"]}
    assert by["SWING_BREAKOUT"]["n"] == 2
    assert by["SWING_BREAKOUT"]["expectancy_r"] == pytest.approx(0.5)
    assert by["EVENT_CONTINUATION"]["n"] == 1
    assert rep["summary"]["total_trades"] == 3
    assert rep["summary"]["closed_trades"] == 3
    assert rep["summary"]["open_trades"] == 0
    assert rep["summary"]["eligible_trades"] == 3
    assert rep["summary"]["cohort_count"] == 2
    # 랭킹: shrunk expectancy 내림차순 → SWING_BREAKOUT(+0.5) > EVENT_CONTINUATION(-1.0).
    assert [c["setup_archetype"] for c in rep["cohorts"]] == ["SWING_BREAKOUT", "EVENT_CONTINUATION"]


def test_report_open_trade_excluded_from_cohorts_but_counted():
    events = [_entry_ev("open1", "SWING_BREAKOUT")]  # ENTRY 만, TRADE_CLOSED 없음 → OPEN
    rep = build_cohort_report(events, **_META)
    assert rep["cohorts"] == []
    assert rep["summary"]["total_trades"] == 1
    assert rep["summary"]["open_trades"] == 1
    assert rep["summary"]["closed_trades"] == 0
    assert rep["summary"]["eligible_trades"] == 0


def test_report_closed_without_realized_r_not_eligible():
    # CLOSED 이나 realized_r 결손(pnl None) → cohort 입력 자격 0(setup_archetype 있어도).
    events = [_entry_ev("c1", "SWING_BREAKOUT"), _closed_ev("c1", None)]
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
    events = _closed_trade_events("a1", "SWING_BREAKOUT", 1.5)
    r1 = build_cohort_report(events, run_id="rid", git_sha="abc1234", **_META)
    r2 = build_cohort_report(events, run_id="rid", git_sha="abc1234", **_META)
    assert r1 == r2


def test_report_shrinkage_k_passthrough():
    # k=0 → shrunk == mean. k>0 → 소표본을 global mean 으로 수축(다름).
    events = (
        _closed_trade_events("a1", "SWING_BREAKOUT", 3.0)
        + _closed_trade_events("b1", "EVENT_CONTINUATION", -3.0)
    )
    r0 = build_cohort_report(events, shrinkage_k=0.0, **_META)
    rk = build_cohort_report(events, shrinkage_k=10.0, **_META)
    by0 = {c["setup_archetype"]: c for c in r0["cohorts"]}
    byk = {c["setup_archetype"]: c for c in rk["cohorts"]}
    assert by0["SWING_BREAKOUT"]["expectancy_r_shrunk"] == pytest.approx(3.0)
    # global mean = 0 → shrunk pulls toward 0.
    assert byk["SWING_BREAKOUT"]["expectancy_r_shrunk"] == pytest.approx(3.0 / 11.0)
    assert rk["shrinkage_k"] == 10.0


def test_report_malformed_passthrough():
    rep = build_cohort_report([], malformed_events=3, **_META)
    assert rep["summary"]["malformed_events_skipped"] == 3


# --------------------------------------------------- W5-L1 situation·regimexside 층화 귀속 코호트


def _entry_ev_strat(
    trade_id: str,
    *,
    strategy_id: str | None,
    market_regime: str | None = None,
    setup: str | None = "SWING_BREAKOUT",
    ts: str = "2026-06-29T00:00:00Z",
    llm_selection: dict[str, object] | None = None,
    policy_trial_id: str | None = None,
) -> TradeEvent:
    """strategy_id + (선택) market_regime feature 를 실은 ENTRY_SNAPSHOT (W5-L1 축 데이터)."""
    fs: dict[str, object] = {}
    if market_regime is not None:
        fs["market_regime"] = market_regime
    if strategy_id is not None:
        fs["strategy_id"] = strategy_id  # 생산자 병존 스탬프 (1급 필드도 병행)
    if llm_selection is not None:
        fs["llm_selection"] = dict(llm_selection)
    snap = EntrySnapshot(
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
        policy_trial_id=policy_trial_id,
    )
    return TradeEvent(
        event_id=make_event_id("entry", trade_id, None, 10, 10000.0, ts),
        event_type=TradeEventType.ENTRY_SNAPSHOT,
        trade_id=trade_id,
        ts=ts,
        payload=snap.to_dict(),
    )


def _strat_trade(
    trade_id: str, r: float, *, strategy_id: str | None, market_regime: str | None = None
) -> list[TradeEvent]:
    return [
        _entry_ev_strat(trade_id, strategy_id=strategy_id, market_regime=market_regime),
        _closed_ev(trade_id, r),
    ]


def test_situation_cohort_derived_from_strategy_id():
    # situation 은 진입 stamped strategy_id → 레지스트리 파생(S04=breakout_retest·S06=trend_continuation).
    events = (
        _strat_trade("a1", 2.0, strategy_id="S04_swing_breakout")
        + _strat_trade("a2", -1.0, strategy_id="S04_swing_breakout")
        + _strat_trade("b1", 1.0, strategy_id="S06_trend_follow")
    )
    rep = build_cohort_report(events, shrinkage_k=0.0, **_META)
    by = {c["setup_archetype"]: c for c in rep["situation_cohorts"]}
    assert set(by) == {"breakout_retest", "trend_continuation"}
    assert by["breakout_retest"]["n"] == 2
    assert by["breakout_retest"]["expectancy_r"] == pytest.approx(0.5)
    assert by["breakout_retest"]["win_rate"] == pytest.approx(0.5)
    assert by["trend_continuation"]["n"] == 1


def test_situation_honest_skip_when_no_strategy_id():
    # 구 레코드: strategy_id 부재 → situation 축 제외(빈손·honest-skip). setup 축은 정상(무영향).
    events = _closed_trade_events("n1", "SWING_BREAKOUT", 2.0)
    rep = build_cohort_report(events, **_META)
    assert rep["situation_cohorts"] == []
    assert rep["situation_regime_cohorts"] == []
    assert rep["cohorts"][0]["setup_archetype"] == "SWING_BREAKOUT"


def test_situation_unregistered_strategy_id_skipped():
    # 미등록 strategy_id → resolve None → situation 미상 → skip(부재 날조 금지).
    events = _strat_trade("u1", 1.0, strategy_id="BOGUS_STRAT")
    rep = build_cohort_report(events, **_META)
    assert rep["situation_cohorts"] == []


def test_regime_side_cohort_populated():
    events = (
        _strat_trade("a1", 2.0, strategy_id="S04_swing_breakout", market_regime="risk_on")
        + _strat_trade("a2", -1.0, strategy_id="S04_swing_breakout", market_regime="risk_on")
    )
    rep = build_cohort_report(events, shrinkage_k=0.0, **_META)
    by = {c["setup_archetype"]: c for c in rep["regime_side_cohorts"]}
    assert list(by) == ["regime=risk_on|side=LONG"]
    assert by["regime=risk_on|side=LONG"]["n"] == 2


def test_regime_axes_honest_skip_without_market_regime():
    # market_regime 미스탬프(현 생산자 실태) → regime 축 코호트 전부 빈손. situation 축은 채워짐.
    events = _strat_trade("a1", 2.0, strategy_id="S04_swing_breakout")
    rep = build_cohort_report(events, **_META)
    assert rep["regime_side_cohorts"] == []
    assert rep["situation_regime_cohorts"] == []
    assert rep["situation_cohorts"][0]["setup_archetype"] == "breakout_retest"


def test_situation_regime_combined_key():
    events = _strat_trade("a1", 1.5, strategy_id="S06_trend_follow", market_regime="risk_off")
    rep = build_cohort_report(events, **_META)
    keys = [c["setup_archetype"] for c in rep["situation_regime_cohorts"]]
    assert keys == ["situation=trend_continuation|regime=risk_off"]


def test_sparse_cell_annotation_below_and_at_min():
    # 한 situation 에 하한(10)건 → sufficient; 다른 situation 1건 → insufficient + 노트.
    events: list[TradeEvent] = []
    for i in range(SITUATION_COHORT_MIN_N):
        events += _strat_trade(f"big{i}", 0.5, strategy_id="S04_swing_breakout")  # breakout_retest x10
    events += _strat_trade("small1", -0.3, strategy_id="S06_trend_follow")  # trend_continuation x1
    rep = build_cohort_report(events, shrinkage_k=0.0, **_META)
    by = {c["setup_archetype"]: c for c in rep["situation_cohorts"]}
    assert by["breakout_retest"]["n"] == SITUATION_COHORT_MIN_N
    assert by["breakout_retest"]["sample_insufficient"] is False
    assert by["breakout_retest"]["sample_note"] is None
    assert by["trend_continuation"]["n"] == 1
    assert by["trend_continuation"]["sample_insufficient"] is True
    assert "표본 부족" in by["trend_continuation"]["sample_note"]


def test_situation_axes_do_not_mutate_existing_cohorts():
    # additive: 층화 축 추가가 setup/grade/strategy 배열을 변경하지 않는다(byte-parity) + wrapper 미적용.
    events = (
        _strat_trade("a1", 2.0, strategy_id="S04_swing_breakout", market_regime="risk_on")
        + _strat_trade("b1", -1.0, strategy_id="S06_trend_follow", market_regime="risk_on")
    )
    rep = build_cohort_report(events, shrinkage_k=0.0, **_META)
    assert {c["setup_archetype"] for c in rep["cohorts"]} == {"SWING_BREAKOUT"}
    assert {c["setup_archetype"] for c in rep["strategy_cohorts"]} == {
        "S04_swing_breakout",
        "S06_trend_follow",
    }
    # 기존 배열 dict 엔 신규 sparse 필드가 새지 않는다(wrapper 는 층화 축에만).
    assert "sample_insufficient" not in rep["cohorts"][0]
    assert "sample_insufficient" not in rep["strategy_cohorts"][0]


def test_report_empty_events_has_situation_axes_empty():
    rep = build_cohort_report([], **_META)
    assert rep["version"] == 2
    assert rep["situation_cohorts"] == []
    assert rep["regime_side_cohorts"] == []
    assert rep["situation_regime_cohorts"] == []
    assert rep["llm_arm_cohorts"] == []
    assert rep["llm_lineage_cohorts"] == []
    assert rep["llm_comparison"]["comparison_ready"] is False


def test_llm_selected_cohort_is_attributed_by_exact_model_prompt_and_facts():
    lineage = {
        "cohort": "LLM_SELECTED",
        "model": "qwen-test",
        "prompt_revision": "desk-trader.v3",
        "fact_fingerprint": "facts-abc",
    }
    events = [
        _entry_ev_strat(
            "llm1", strategy_id="S04_swing_breakout", llm_selection=lineage,
            policy_trial_id="trial-a",
        ),
        _closed_ev("llm1", 1.25),
    ]

    rep = build_cohort_report(events, shrinkage_k=0.0, **_META)

    assert rep["llm_arm_cohorts"][0]["setup_archetype"] == "LLM_SELECTED"
    assert rep["llm_arm_cohorts"][0]["expectancy_r"] == pytest.approx(1.25)
    key = rep["llm_lineage_cohorts"][0]["setup_archetype"]
    assert key == "model=qwen-test|prompt=desk-trader.v3|facts=facts-abc"
    assert rep["llm_comparison"]["coverage"] == {
        "LLM_SELECTED": 1,
        "DETERMINISTIC_BASELINE": 0,
        "ELIGIBLE_NOT_SELECTED": 0,
    }
    assert "LLM_COUNTERFACTUAL_COMPARISON_NOT_AVAILABLE" in rep["llm_comparison"]["warnings"]


def test_deterministic_operation_raises_no_llm_warnings_and_splits_selection_policies():
    """LLM 선정이 없는 정상 운영에서 LLM 경고가 무조건 뜨지 않는다(2026-09-14 장전 LLM 제거).

    결정론 선정 거래는 선정 규칙 revision 단위로 집계하고, 상한-5 fallback 거래와 적격-전부 거래를
    같은 코호트로 섞지 않는다.
    """
    current = {
        "cohort": "DETERMINISTIC_RULE",
        "selection_rule": "eligible_all.v2",
        "universe_fingerprint": "shadow-universe-1",
    }
    legacy = {
        "cohort": "DETERMINISTIC_FALLBACK",
        "selection_rule": "candidate_rank_asc_then_symbol_playbook_scenario.v1",
        "universe_fingerprint": "shadow-universe-0",
    }
    only_current = [
        _entry_ev_strat("d1", strategy_id="S04_swing_breakout", llm_selection=current),
        _closed_ev("d1", 1.0),
    ]

    rep = build_cohort_report(only_current, shrinkage_k=0.0, **_META)

    assert rep["llm_comparison"]["status"] == "NOT_OPERATING"
    assert rep["llm_comparison"]["warnings"] == []
    assert [c["setup_archetype"] for c in rep["selection_policy_cohorts"]] == [
        "source=DETERMINISTIC_RULE|rule=eligible_all.v2",
    ]

    mixed = build_cohort_report(
        [
            *only_current,
            _entry_ev_strat("f1", strategy_id="S04_swing_breakout", llm_selection=legacy),
            _closed_ev("f1", -1.0),
        ],
        shrinkage_k=0.0,
        **_META,
    )

    assert {c["setup_archetype"] for c in mixed["selection_policy_cohorts"]} == {
        "source=DETERMINISTIC_RULE|rule=eligible_all.v2",
        "source=DETERMINISTIC_FALLBACK|rule=candidate_rank_asc_then_symbol_playbook_scenario.v1",
    }
    assert {c["setup_archetype"] for c in mixed["llm_arm_cohorts"]} == {
        "DETERMINISTIC_RULE", "DETERMINISTIC_FALLBACK",
    }
    assert mixed["llm_comparison"]["warnings"] == ["MULTIPLE_SELECTION_POLICIES_MIXED"]


def test_cohort_report_warns_when_multiple_policy_trials_are_mixed():
    events: list[TradeEvent] = []
    for trade_id, trial in (("a", "trial-a"), ("b", "trial-b")):
        events += [
            _entry_ev_strat(trade_id, strategy_id="S04_swing_breakout", policy_trial_id=trial),
            _closed_ev(trade_id, 0.5),
        ]

    rep = build_cohort_report(events, **_META)

    assert rep["llm_comparison"]["policy_trial_ids"] == ["trial-a", "trial-b"]
    assert "MULTIPLE_POLICY_TRIALS_MIXED" in rep["llm_comparison"]["warnings"]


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
    for ev in _closed_trade_events("a1", "SWING_BREAKOUT", 2.0):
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
    assert report["cohorts"][0]["setup_archetype"] == "SWING_BREAKOUT"


def test_script_reads_comparison_arm_when_operational_journal_is_empty(tmp_path: Path):
    mod = _load_script()
    log_root = tmp_path / "logs"
    log_dir = log_root / "counterfactual"
    arm_dir = shadow_comparison_book_dir(log_dir, "DETERMINISTIC_BASELINE")
    writer = TradeJournalWriter(arm_dir)
    writer.emit(_entry_ev_strat(
        "baseline-only", strategy_id="S04_swing_breakout",
        llm_selection={"cohort": "DETERMINISTIC_BASELINE"},
    ))
    writer.emit(_closed_ev("baseline-only", 1.0))

    rc = mod.main([
        "--mode", "counterfactual",
        "--date", "2026-06-29",
        "--log-root", str(log_root),
        "--state-root", str(tmp_path / "state"),
    ])

    assert rc == 0
    report = json.loads(
        (log_dir / "cohort_report_2026-06-29.json").read_text(encoding="utf-8")
    )
    assert report["summary"]["eligible_trades"] == 1
    assert report["llm_comparison"]["coverage"]["DETERMINISTIC_BASELINE"] == 1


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
