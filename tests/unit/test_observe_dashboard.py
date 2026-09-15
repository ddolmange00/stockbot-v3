"""Phase 1 — observe pass → dashboard projection (build_observe_dashboard_state).

The observe loop produces per-candidate judgment (activation/watcher/gate) but only LOGGED it,
leaving the dashboard's '트레이딩 루프 실시간' panel blank. This bridge maps a pass onto the existing
DashboardState contract so the live panel shows decision/state/unmet/blocks per candidate.

DK-1(2026-08-17): 데스크 표면의 ``POST /api/stock/evaluate_scenarios`` 요청 계약도 여기서 잠근다
(파일 끝 절) — 같은 '관측 → 데스크 표면' 축이고, 라우트 전용 파일을 새로 만들지 않는다.
"""
from __future__ import annotations

from dataclasses import replace

from fastapi.testclient import TestClient

from stockbot.analysis.evaluate_scenarios_jobs import (
    ScenarioEvaluationJobStatus,
    ScenarioEvaluationJobStore,
)
from stockbot.app.runtime.observe_loop import (
    EntryEvalRow,
    ObserveReport,
    _ShowAllCache,
    build_observe_dashboard_state,
)
from stockbot.execution.position_ownership import classify_holdings
from stockbot.risk.entry_freeze_gate import GateDecision
from stockbot.shared.contracts.candidate_schema import (
    CandidateItem,
    EngineFamilyScores,
    KeyLevels,
)
from stockbot.shared.contracts.dashboard_state import (
    DASHBOARD_STATE_SCHEMA,
    DashboardState,
    SystemStatus,
    WatchlistView,
)
from stockbot.shared.contracts.feed_models import PriceSnapshot
from stockbot.shared.paths import scenario_evaluation_jobs_dir
from stockbot.surface.dashboard.app import create_app

_TS = "2026-06-11T06:00:00+00:00"


def _cand(
    symbol: str, *, context_score: float = 80.0,
    capture_price: float | None = None, capture_volume: int | None = None,
    scenario_entry: float | None = None, scenario_stop: float | None = None,
    scenario_target: float | None = None, scenario_rr: float | None = None,
    scenario_basis: str | None = None,
) -> CandidateItem:
    return CandidateItem(
        symbol=symbol, rank=1, context_score=context_score, intraday_potential_score=70.0,
        swing_context_score=60.0, candidate_types=("SWING_BREAKOUT",),
        engine_family_scores=EngineFamilyScores(liquidity=90.0),
        allowed_playbooks=("SWING_BREAKOUT",),
        key_levels=KeyLevels(orb_high=72000.0, support=70000.0, resistance=80000.0),
        activation_required=("rvol_confirm",), risk_flags=(), engine_votes=(),
        capture_price=capture_price, capture_volume=capture_volume,
        scenario_entry=scenario_entry, scenario_stop=scenario_stop,
        scenario_target=scenario_target, scenario_rr=scenario_rr, scenario_basis=scenario_basis,
    )


def _eval(
    symbol: str, *, state: str = "activated", activated: bool = True,
    unmet: tuple[str, ...] = (), trigger_intent: str = "immediate",
    gate_allowed: bool = True, would_trigger: bool = False, limit_price: float | None = None,
    intent_demoted_by: str | None = None,
) -> EntryEvalRow:
    return EntryEvalRow(
        symbol=symbol, activation_state=state, activated=activated, unmet=unmet,
        trigger_intent=trigger_intent, limit_price=limit_price, gate_allowed=gate_allowed,
        would_trigger=would_trigger, intent_demoted_by=intent_demoted_by,
    )


def test_entry_eval_row_invalidation_fields_default_and_to_dict():
    """S2-c: 무효화 필드는 default(False/())라 직접 생성 caller/test 무변경(하위호환), to_dict에 노출."""
    row = _eval("005930")  # 신규 필드 미지정 → default
    assert row.invalidated is False
    assert row.invalidation_fired == () and row.invalidation_skipped == ()
    d = row.to_dict()
    assert d["invalidated"] is False
    assert d["invalidation_fired"] == [] and d["invalidation_skipped"] == []
    # 명시 값도 직렬화(리스트로)
    row2 = EntryEvalRow(
        symbol="000660", activation_state="activated", activated=True, unmet=(),
        trigger_intent="immediate", limit_price=None, gate_allowed=True, would_trigger=False,
        invalidated=True, invalidation_fired=("support_break_intraday",),
        invalidation_skipped=("sector_rs_break",),
    )
    d2 = row2.to_dict()
    assert d2["invalidated"] is True
    assert d2["invalidation_fired"] == ["support_break_intraday"]
    assert d2["invalidation_skipped"] == ["sector_rs_break"]


def test_observe_decision_invalidated_label():
    """S2-d: would_trigger ∧ invalidated → INVALIDATED 라벨(vetoed를 watching/ready와 구분 표면화)."""
    from stockbot.app.runtime.observe_loop import _observe_decision

    # would_trigger=True, invalidated=False → READY_ENTER (기존 동작 무변경)
    ready = _eval("A", would_trigger=True)
    assert _observe_decision(ready, gate_allowed=True) == "READY_ENTER"
    # would_trigger=True, invalidated=True → INVALIDATED (진입 veto 표면화)
    vetoed = EntryEvalRow(
        symbol="A", activation_state="activated", activated=True, unmet=(),
        trigger_intent="immediate", limit_price=None, gate_allowed=True, would_trigger=True,
        invalidated=True, invalidation_fired=("support_break_intraday",),
    )
    assert _observe_decision(vetoed, gate_allowed=True) == "INVALIDATED"
    # invalidated이지만 would_trigger=False → 진입 결정점 아님 → INVALIDATED 아님(WATCH/OBSERVING)
    not_ready = EntryEvalRow(
        symbol="A", activation_state="activated", activated=True, unmet=(),
        trigger_intent="watch", limit_price=None, gate_allowed=True, would_trigger=False,
        invalidated=True,
    )
    assert _observe_decision(not_ready, gate_allowed=True) != "INVALIDATED"


def _snap(symbol: str, *, price: float = 72600.0, bid: float | None = None,
          ask: float | None = None) -> PriceSnapshot:
    return PriceSnapshot(symbol=symbol, ts_iso=_TS, price=price, bid=bid, ask=ask)


def _report(
    *, entry_evals, gate_decisions, snapshots, auth_ok: bool = True,
    kis_calls_in_window: int = 0, kill_switch_active: bool = False,
) -> ObserveReport:
    return ObserveReport(
        run_id="paper-obs-1", auth_ok=auth_ok, holdings=(),
        ownership=classify_holdings((), ()), reconcile_findings=(),
        blocked_symbols=frozenset(), snapshots=snapshots,
        gate_decisions=gate_decisions, entry_evals=entry_evals,
        kis_calls_in_window=kis_calls_in_window, kill_switch_active=kill_switch_active,
    )


def test_kill_switch_active_shown_even_with_empty_watchlist():
    # 2.6-⑥ deep-review MINOR: 후보 0건이면 gate_decisions 빈 dict → 옛 any() 역산은 kill OFF 거짓표시.
    # report 의 권위 kill_switch_active 를 직접 읽어 ON 을 정확히 표시(장전/마감후/전부만료 = kill 알아야 할 때).
    report = _report(entry_evals={}, gate_decisions={}, snapshots={}, kill_switch_active=True)
    state = build_observe_dashboard_state(report, (), generated_at=_TS)
    assert state.system.kill_switch_active is True
    # OFF 도 정확히
    off = _report(entry_evals={}, gate_decisions={}, snapshots={}, kill_switch_active=False)
    assert build_observe_dashboard_state(off, (), generated_at=_TS).system.kill_switch_active is False


def test_loop_running_true_unblanks_panel():
    # The template blanks the panel unless system.loop_running — an observe pass IS running.
    report = _report(entry_evals={}, gate_decisions={}, snapshots={})
    state = build_observe_dashboard_state(report, (), generated_at=_TS)
    assert state.system.loop_running is True
    assert state.system.broker_connection == "connected"


def test_watchlist_stamps_strategy_and_playbook():
    # D4: 정책축(strategy_id·playbook) 이 후보의 primary playbook 에서 스탬프된다(SWING_BREAKOUT → S04_swing_breakout).
    report = _report(
        entry_evals={"A": _eval("A", would_trigger=True)},
        gate_decisions={"A": GateDecision(allowed=True, reasons=())},
        snapshots={"A": _snap("A")},
    )
    row = build_observe_dashboard_state(report, (_cand("A"),), generated_at=_TS).watchlist[0]
    assert row.playbook == "SWING_BREAKOUT"
    assert row.strategy_id == "S04_swing_breakout"
    assert WatchlistView.from_dict(row.to_dict()).strategy_id == "S04_swing_breakout"  # 왕복 보존


def test_watchlist_carries_intent_demote_provenance_roundtrip():
    report = _report(
        entry_evals={"A": _eval(
            "A", trigger_intent="queue", intent_demoted_by="conviction",
        )},
        gate_decisions={"A": GateDecision(allowed=True, reasons=())},
        snapshots={"A": _snap("A")},
    )
    row = build_observe_dashboard_state(report, (_cand("A"),), generated_at=_TS).watchlist[0]
    assert row.intent_demoted_by == "conviction"
    assert WatchlistView.from_dict(row.to_dict()).intent_demoted_by == "conviction"


def test_governor_fields_default_none_and_roundtrip():
    # R7-D3: observe 는 포지션-레벨 거버너 값을 이 층에서 산출하지 않아 None honest(날조 0). additive
    # 필드가 to_dict/from_dict dashboard-JSON 왕복을 살아남고 None 을 보존한다.
    report = _report(entry_evals={}, gate_decisions={}, snapshots={})
    state = build_observe_dashboard_state(report, (), generated_at=_TS)
    sys = state.system
    assert sys.gross_exposure_pct is None
    assert sys.portfolio_heat_pct is None
    assert sys.cumulative_drawdown_pct is None
    assert sys.auto_kill_armed is None
    rt = SystemStatus.from_dict(sys.to_dict())
    assert (rt.gross_exposure_pct, rt.portfolio_heat_pct, rt.cumulative_drawdown_pct, rt.auto_kill_armed) == (
        None, None, None, None
    )


def test_governor_fields_backward_compat_absent_keys():
    # R7-D3: 구 dashboard.json(필드 부재) 파싱 → None(하위호환·KeyError 없음).
    old = {
        "loop_running": True, "kill_switch_active": False, "kill_switch_reason": None,
        "data_quality": "ok", "broker_connection": "connected", "daily_pnl_krw": 0.0,
        "updated_at_utc": "2026-06-15T00:00:00+00:00",
    }
    sys = SystemStatus.from_dict(old)
    assert sys.gross_exposure_pct is None and sys.auto_kill_armed is None


def test_governor_fields_present_roundtrip():
    # R7-D3: 거버너-aware 생산자가 값을 실으면 왕복 보존(float·bool).
    sys = SystemStatus(
        loop_running=True, kill_switch_active=False, kill_switch_reason=None,
        data_quality="ok", broker_connection="connected", daily_pnl_krw=0.0,
        updated_at_utc="2026-06-15T00:00:00+00:00",
        gross_exposure_pct=4.2, portfolio_heat_pct=3.1,
        cumulative_drawdown_pct=-1.5, auto_kill_armed=True,
    )
    rt = SystemStatus.from_dict(sys.to_dict())
    assert rt.gross_exposure_pct == 4.2 and rt.portfolio_heat_pct == 3.1
    assert rt.cumulative_drawdown_pct == -1.5 and rt.auto_kill_armed is True


def test_dashboard_surfaces_kis_call_count():
    # P2-7: the observe pass's rolling KIS call count (last 60s) flows to SystemStatus.kis_calls_per_min
    # for rate-limit observability (per-process; cross-process total is P2-6), and survives the
    # to_dict/from_dict dashboard-JSON roundtrip.
    report = _report(entry_evals={}, gate_decisions={}, snapshots={}, kis_calls_in_window=42)
    state = build_observe_dashboard_state(report, (), generated_at=_TS)
    assert state.system.kis_calls_per_min == 42
    assert state.system.to_dict()["kis_calls_per_min"] == 42
    assert SystemStatus.from_dict(state.system.to_dict()).kis_calls_per_min == 42
    assert state.positions == ()  # observe is read-only — no managed positions


def test_empty_watchlist_note_out_of_session():
    # _TS = 06:00 UTC = 15:00 KST is in-session; use a post-close instant for the out-of-session note.
    report = _report(entry_evals={}, gate_decisions={}, snapshots={})
    state = build_observe_dashboard_state(report, (), generated_at="2026-06-11T09:30:00+00:00")  # 18:30 KST
    assert state.watchlist == ()
    assert state.watchlist_note is not None
    assert "장중 아님" in state.watchlist_note  # 마감 후 = 정상 대기


def test_empty_watchlist_note_in_session_no_candidates():
    report = _report(entry_evals={}, gate_decisions={}, snapshots={})
    # 2026-06-11 04:00 UTC = 13:00 KST (Thu) — within the continuous session.
    state = build_observe_dashboard_state(report, (), generated_at="2026-06-11T04:00:00+00:00")
    assert "장중인데 관찰 후보 0건" in (state.watchlist_note or "")


def test_empty_watchlist_note_load_failed_says_broken():
    # P1-5 (AC-7): load_failed overrides the calm '정상 0건' note with '고장 의심' — an empty panel
    # from a broken scan read must not falsely reassure.
    report = _report(entry_evals={}, gate_decisions={}, snapshots={})
    state = build_observe_dashboard_state(
        report, (), generated_at="2026-06-11T04:00:00+00:00", load_failed=True
    )
    assert "고장 의심" in (state.watchlist_note or "")
    assert "후보 로드 실패" in (state.watchlist_note or "")


def test_no_note_when_watchlist_has_rows():
    report = _report(
        entry_evals={"A": _eval("A")},
        gate_decisions={"A": GateDecision(allowed=True, reasons=())},
        snapshots={"A": _snap("A")},
    )
    state = build_observe_dashboard_state(report, (_cand("A"),), generated_at="2026-06-11T09:30:00+00:00")
    assert state.watchlist_note is None  # rows present -> no empty note


def test_decision_ready_enter_when_would_trigger():
    report = _report(
        entry_evals={"A": _eval("A", would_trigger=True)},
        gate_decisions={"A": GateDecision(allowed=True, reasons=())},
        snapshots={"A": _snap("A")},
    )
    state = build_observe_dashboard_state(report, (_cand("A"),), generated_at=_TS)
    row = state.watchlist[0]
    assert row.symbol == "A"
    assert row.decision == "READY_ENTER"
    assert row.score == 80.0
    assert row.sl is None and row.tp1 is None and row.rr is None  # 후보에 시나리오 없음 → blank


# ----------- Action 슬라이스: 대시보드는 스캐너 시나리오(scenario_*)를 read-only 투영 -----------
def test_scenario_projected_to_watchlist_row():
    # 대시보드가 계산하지 않는다 — 후보에 박힌 scenario_*를 그대로 투영(SL/TP/R:R/목표진입).
    cand = _cand("A", scenario_entry=80000.0, scenario_stop=73000.0,
                 scenario_target=88000.0, scenario_rr=1.14, scenario_basis="breakout_level")
    report = _report(
        entry_evals={"A": _eval("A", would_trigger=True)},
        gate_decisions={"A": GateDecision(allowed=True, reasons=())},
        snapshots={"A": _snap("A")},
    )
    row = build_observe_dashboard_state(report, (cand,), generated_at=_TS).watchlist[0]
    assert row.sl == 73000.0          # cand.scenario_stop (대시보드 계산 아님)
    assert row.tp1 == 88000.0         # cand.scenario_target
    assert row.rr == 1.14             # cand.scenario_rr
    assert row.target_price == 80000.0  # cand.scenario_entry = 계획 진입가(빈칸 해소)


def test_scenario_entry_fills_target_for_breakout_immediate():
    # 핵심 회귀: 돌파/즉시 후보(limit_price 없음)도 계획 진입가(scenario_entry)로 목표진입 채워짐.
    cand = _cand("B", scenario_entry=72000.0)
    report = _report(
        entry_evals={"B": _eval("B", trigger_intent="immediate", limit_price=None)},
        gate_decisions={"B": GateDecision(allowed=True, reasons=())},
        snapshots={"B": _snap("B")},
    )
    row = build_observe_dashboard_state(report, (cand,), generated_at=_TS).watchlist[0]
    assert row.target_price == 72000.0  # limit_price 없어도 scenario_entry로 채워짐


def test_scenario_absent_is_honest_blank():
    # 시나리오 산출 불가(필드 None) → 빈칸(진입 불가 아님). target_price는 watcher limit으로 폴백.
    report = _report(
        entry_evals={"A": _eval("A", trigger_intent="pullback_limit", limit_price=69500.0)},
        gate_decisions={"A": GateDecision(allowed=True, reasons=())},
        snapshots={"A": _snap("A")},
    )
    row = build_observe_dashboard_state(report, (_cand("A"),), generated_at=_TS).watchlist[0]
    assert row.sl is None and row.tp1 is None and row.rr is None
    assert row.target_price == 69500.0  # scenario_entry 부재 → watcher 라이브 풀백 목표로 폴백


def test_decision_watch_when_activated_not_triggering():
    report = _report(
        entry_evals={"A": _eval("A", activated=True, would_trigger=False, trigger_intent="watch_trigger")},
        gate_decisions={"A": GateDecision(allowed=True, reasons=())},
        snapshots={"A": _snap("A")},
    )
    state = build_observe_dashboard_state(report, (_cand("A"),), generated_at=_TS)
    assert state.watchlist[0].decision == "WATCH:watch_trigger"


def test_decision_observing_when_not_activated_surfaces_unmet():
    report = _report(
        entry_evals={"A": _eval("A", state="context_only", activated=False, unmet=("rvol_confirm", "kospi_trend_ok"))},
        gate_decisions={"A": GateDecision(allowed=True, reasons=())},
        snapshots={"A": _snap("A")},
    )
    state = build_observe_dashboard_state(report, (_cand("A"),), generated_at=_TS)
    row = state.watchlist[0]
    assert row.decision == "OBSERVING"
    assert row.missing_confirmations == ("rvol_confirm", "kospi_trend_ok")  # 왜 진입 안 되는지


def test_decision_blocked_carries_gate_reasons():
    report = _report(
        entry_evals={"A": _eval("A", gate_allowed=False)},
        gate_decisions={"A": GateDecision(allowed=False, reasons=("symbol_blocked",))},
        snapshots={"A": _snap("A")},
    )
    state = build_observe_dashboard_state(report, (_cand("A"),), generated_at=_TS)
    row = state.watchlist[0]
    assert row.decision == "BLOCKED"
    assert row.hard_blocks == ("symbol_blocked",)


def test_kill_switch_from_report_authoritative_value():
    # 2.6-⑥: kill state = report 의 권위값(observe_once 입력)을 직접 읽는다(gate reasons 역산 폐기). 후보가 있어도
    # report.kill_switch_active 가 진실 소스 — 빈 워치리스트(위 test)에서도 정확.
    report = _report(
        entry_evals={"A": _eval("A", gate_allowed=False)},
        gate_decisions={"A": GateDecision(allowed=False, reasons=("kill_switch_active",))},
        snapshots={"A": _snap("A")},
        kill_switch_active=True,
    )
    state = build_observe_dashboard_state(report, (_cand("A"),), generated_at=_TS)
    assert state.system.kill_switch_active is True


def test_spread_computed_from_book_else_none():
    report = _report(
        entry_evals={"A": _eval("A"), "B": _eval("B")},
        gate_decisions={"A": GateDecision(allowed=True, reasons=()),
                        "B": GateDecision(allowed=True, reasons=())},
        snapshots={"A": _snap("A", price=1000.0, bid=999.0, ask=1001.0), "B": _snap("B")},  # B: no book
    )
    state = build_observe_dashboard_state(report, (_cand("A"), _cand("B")), generated_at=_TS)
    rows = {r.symbol: r for r in state.watchlist}
    assert rows["A"].spread_pct is not None and rows["A"].spread_pct > 0
    assert rows["B"].spread_pct is None  # no bid/ask -> no fabricated spread


def test_dash2_observation_context_current_support_target():
    # DASH-2: live price (snapshot), support (candidate key level), and the pullback target
    # (limit_price) are surfaced; a breakout/immediate trigger leaves target None (honest blank).
    report = _report(
        entry_evals={
            "A": _eval("A", trigger_intent="pullback_limit", limit_price=69500.0),  # pullback target
            "B": _eval("B", trigger_intent="immediate"),                            # breakout: no target
        },
        gate_decisions={"A": GateDecision(allowed=True, reasons=()),
                        "B": GateDecision(allowed=True, reasons=())},
        snapshots={"A": _snap("A", price=70200.0), "B": _snap("B", price=71000.0)},
    )
    state = build_observe_dashboard_state(report, (_cand("A"), _cand("B")), generated_at=_TS)
    rows = {r.symbol: r for r in state.watchlist}
    assert rows["A"].current_price == 70200.0
    assert rows["A"].support == 70000.0          # from candidate.key_levels.support
    assert rows["A"].target_price == 69500.0     # pullback fill target
    assert rows["B"].target_price is None        # breakout/immediate -> honest blank


def test_dash2b_capture_price_volume_surfaced():
    # DASH-2b: the scan-time price/volume stamped on the candidate flows to the panel ('포착 때 얼마').
    report = _report(
        entry_evals={"A": _eval("A")},
        gate_decisions={"A": GateDecision(allowed=True, reasons=())},
        snapshots={"A": _snap("A", price=72600.0)},
    )
    state = build_observe_dashboard_state(
        report, (_cand("A", capture_price=70000.0, capture_volume=1500000),), generated_at=_TS,
    )
    row = state.watchlist[0]
    assert row.capture_price == 70000.0
    assert row.capture_volume == 1500000
    assert row.current_price == 72600.0  # vs captured 70000 -> moved up since flagged


def test_dash2_current_price_blank_when_unpriced():
    report = _report(
        entry_evals={"A": _eval("A")},
        gate_decisions={"A": GateDecision(allowed=True, reasons=())},
        snapshots={"A": None},  # transient gap
    )
    state = build_observe_dashboard_state(report, (_cand("A"),), generated_at=_TS)
    assert state.watchlist[0].current_price is None  # never fabricated


def test_roundtrips_through_dashboard_contract():
    # The dashboard reads the written JSON via DashboardState.parse — must survive the round trip.
    report = _report(
        entry_evals={"A": _eval("A", would_trigger=True)},
        gate_decisions={"A": GateDecision(allowed=True, reasons=())},
        snapshots={"A": _snap("A")},
    )
    state = build_observe_dashboard_state(report, (_cand("A"),), generated_at=_TS)
    parsed = DashboardState.parse(state.to_dict())
    assert parsed.schema_version == DASHBOARD_STATE_SCHEMA
    assert parsed.system.loop_running is True
    assert parsed.watchlist[0].symbol == "A" and parsed.watchlist[0].decision == "READY_ENTER"


# --------------------------- AC-4/AC-5: tier + last-seen age ---------------------------


def _eval_tiered(symbol: str, *, tier: str, proximity: float | None) -> EntryEvalRow:
    return EntryEvalRow(
        symbol=symbol, activation_state="context_only", activated=False, unmet=("rvol_confirm",),
        trigger_intent="watch", limit_price=None, gate_allowed=True, would_trigger=False,
        proximity=proximity, tier=tier,
    )


def test_ac5_tier_and_age_surface_on_watchlist():
    report = _report(
        entry_evals={"A": _eval_tiered("A", tier="hot", proximity=0.8)},
        gate_decisions={"A": GateDecision(allowed=True, reasons=())},
        snapshots={"A": _snap("A")},
    )
    state = build_observe_dashboard_state(
        report, (_cand("A"),), generated_at=_TS, age_by_symbol={"A": 45.0},
    )
    row = state.watchlist[0]
    assert row.tier == "hot"
    assert row.data_age_sec == 45.0
    # tier must survive the JSON round trip the dashboard reads
    assert DashboardState.parse(state.to_dict()).watchlist[0].tier == "hot"


def test_ac5_age_none_when_not_provided():
    # uniform polling passes no ages -> data_age_sec is an honest None (always-fresh), tier blank
    report = _report(
        entry_evals={"A": _eval("A")},
        gate_decisions={"A": GateDecision(allowed=True, reasons=())},
        snapshots={"A": _snap("A")},
    )
    state = build_observe_dashboard_state(report, (_cand("A"),), generated_at=_TS)
    row = state.watchlist[0]
    assert row.data_age_sec is None
    assert row.tier is None  # _eval() sets no tier -> honest blank, never fabricated


def test_watchlistview_tier_absent_from_dict_is_none():
    # An older state file / external JSON without the optional 'tier' key must not crash from_dict.
    from stockbot.shared.contracts.dashboard_state import WatchlistView
    row = WatchlistView.from_dict({"symbol": "A", "state": "x", "decision": "OBSERVING"})
    assert row.tier is None  # absent -> honest None, no KeyError


def test_show_all_cache_keeps_good_snapshot_when_fresh_unpriced():
    # deep-review MINOR: a polled-but-unpriced candidate (fresh snapshot None) must keep its last-good
    # cached snapshot in the merged view, not overwrite it with None (coherent stale row + advancing age).
    cache = _ShowAllCache()
    r1 = _report(
        entry_evals={"A": _eval("A")},
        gate_decisions={"A": GateDecision(allowed=True, reasons=())},
        snapshots={"A": _snap("A", price=1000.0)},
    )
    cache.update(r1, now_mono=0.0)
    r2 = _report(  # next pass: A polled but feed returned no price -> not evaluated, snapshot None
        entry_evals={},
        gate_decisions={"A": GateDecision(allowed=True, reasons=())},
        snapshots={"A": None},
    )
    merged = cache.merged_report(r2, ["A"])
    assert "A" in merged.entry_evals                       # cached eval persists
    assert merged.snapshots["A"] is not None               # cached good price NOT blanked by fresh None
    assert merged.snapshots["A"].price == 1000.0


# ── DK-1: 데스크 EVALUATE_SCENARIOS 요청 라우트 ────────────────────────────────────
# 데스크(keyless)는 요청 마커 하나만 쓴다 — matcher 실행·판정은 워커 슬롯 소관이고
# (tests/unit/test_stock_analysis_worker_surface.py), 근거 없는 좌표 합성은 여기서 400 으로 막는다.


def _evaluation_client(tmp_path):
    from stockbot.analysis.company_analysis_store import CompanyAnalysisStore
    from tests.unit.test_company_analysis import _analysis

    base = _analysis()
    analysis = replace(
        base,
        evidence=replace(
            base.evidence,
            sections=tuple(
                replace(section, section="price_bars")
                if section.section == "price_supply"
                else section
                for section in base.evidence.sections
            ),
        ),
    )
    state_dir, ledger_dir, observe_dir = (
        tmp_path / "state", tmp_path / "ledger", tmp_path / "observe",
    )
    for path in (state_dir, ledger_dir, observe_dir):
        path.mkdir(parents=True, exist_ok=True)
    CompanyAnalysisStore(observe_dir).save(analysis)
    client = TestClient(create_app(
        state_dir, ledger_dir,
        surface_snapshot_path=observe_dir / "surface_snapshot.json",
        observe_dir=observe_dir, inbox_dir=tmp_path / "inbox",
        knowledge_root=tmp_path / "knowledge",
    ))
    return client, state_dir, analysis


def test_evaluate_scenarios_route_persists_one_pending_job_with_server_pinned_identity(tmp_path):
    client, state_dir, analysis = _evaluation_client(tmp_path)

    response = client.post("/api/stock/evaluate_scenarios", json={"symbol": "005930"})
    body = response.json()

    assert (response.status_code, body["ok"], body["status"]) == (200, True, "PENDING")
    assert body["identity_source"] == "STORED_ANALYSIS"  # 화면 입력이 아니라 정본에서 각인
    assert body["evaluation"] == "PENDING_WORKER"        # 판정 전이라는 사실을 숨기지 않는다
    assert (body["analysis_id"], body["analysis_revision"]) == (
        analysis.analysis_id, analysis.revision,
    )
    assert body["evidence_set_id"] == analysis.evidence.evidence_set_id
    assert analysis.market_snapshot is not None
    assert body["bar_revision"] == analysis.market_snapshot.bar_revision
    assert (body["candidate_id"], body["scan_run_id"]) == (None, None)
    job = ScenarioEvaluationJobStore(state_dir).load(body["request_id"])
    assert job is not None and job.status is ScenarioEvaluationJobStatus.PENDING
    assert job.actor == "desk" and job.market == "KR"


def test_evaluate_scenarios_route_creates_no_job_without_a_stored_analysis(tmp_path):
    """분석 identity 가 없으면 400 — 근거 없는 평가 좌표를 만들지 않는다(D-047)."""
    client, state_dir, _analysis = _evaluation_client(tmp_path)

    response = client.post("/api/stock/evaluate_scenarios", json={"symbol": "000660"})
    body = response.json()

    assert (response.status_code, body["ok"]) == (400, False)
    assert body["error_code"] == "ANALYSIS_REQUIRED"
    assert not scenario_evaluation_jobs_dir(state_dir).exists()


def test_evaluate_scenarios_route_rejects_incomplete_or_stale_identity_without_a_job(tmp_path):
    client, state_dir, analysis = _evaluation_client(tmp_path)

    no_symbol = client.post("/api/stock/evaluate_scenarios", json={})
    assert (no_symbol.status_code, no_symbol.json()["error_code"]) == (400, "SYMBOL_REQUIRED")
    half_candidate = client.post("/api/stock/evaluate_scenarios", json={
        "symbol": "005930", "candidate_id": "cand-1",
    })
    assert (half_candidate.status_code, half_candidate.json()["error_code"]) == (
        400, "CANDIDATE_IDENTITY_INCOMPLETE",
    )
    # 미장 후보는 별도 관측 루트라 여기서 pin 하면 영원히 REJECTED 가 된다 — 만들지 않는다.
    us_candidate = client.post("/api/stock/evaluate_scenarios", json={
        "symbol": "AAPL", "market": "US", "candidate_id": "c-1", "scan_run_id": "r-1",
    })
    assert (us_candidate.status_code, us_candidate.json()["error_code"]) == (
        400, "CANDIDATE_MARKET_UNSUPPORTED",
    )
    stale_pin = client.post("/api/stock/evaluate_scenarios", json={
        "symbol": "005930", "analysis_revision": "company_analysis.v1:git:old",
    })
    stale_body = stale_pin.json()
    assert (stale_pin.status_code, stale_body["error_code"]) == (
        409, "ANALYSIS_IDENTITY_MISMATCH",
    )
    assert stale_body["mismatched_fields"] == ["analysis_revision"]
    assert stale_body["current"]["analysis_revision"] == analysis.revision
    assert not scenario_evaluation_jobs_dir(state_dir).exists()


def test_evaluate_scenarios_route_pins_the_stored_symbol_not_the_request_casing(tmp_path):
    """소문자 요청도 정본 심볼로 각인한다 — 워커의 exact identity 대조를 통과해야 한다."""
    from stockbot.analysis.company_analysis_store import CompanyAnalysisStore

    client, state_dir, kr_analysis = _evaluation_client(tmp_path)
    us_analysis = replace(
        kr_analysis,
        analysis_id="analysis-AAPL-1",
        identity=replace(kr_analysis.identity, symbol="AAPL", market="US"),
        evidence=replace(kr_analysis.evidence, symbol="AAPL", market="US"),
    )
    CompanyAnalysisStore(tmp_path / "observe").save(us_analysis)

    body = client.post(
        "/api/stock/evaluate_scenarios", json={"symbol": "aapl", "market": "us"},
    ).json()

    assert (body["ok"], body["symbol"], body["market"]) == (True, "AAPL", "US")
    job = ScenarioEvaluationJobStore(state_dir).load(body["request_id"])
    assert job is not None and (job.symbol, job.market) == ("AAPL", "US")


def test_evaluate_scenarios_route_folds_repeat_requests_into_one_job(tmp_path):
    """같은 분석 identity 재요청은 job 을 늘리지 않고 같은 영수증을 돌려준다(멱등)."""
    client, state_dir, _analysis = _evaluation_client(tmp_path)

    first = client.post("/api/stock/evaluate_scenarios", json={"symbol": "005930"}).json()
    second = client.post("/api/stock/evaluate_scenarios", json={"symbol": "005930"}).json()

    assert first["request_id"] == second["request_id"]
    assert (first["reused"], second["reused"]) == (False, True)
    assert len(list(scenario_evaluation_jobs_dir(state_dir).glob("*.json"))) == 1
