"""W13 §2-2 자동매매 payload 판독기 계약 테스트(KR/US 8블록).

무엇을 잠그나:
  - 8블록이 명세 순서대로 나오고 **전부** ``status`` + ``blank_reason`` 봉투를 갖는다(빈칸 금지).
  - 파이프라인이 **실제 생산자 출력**(``build_auto_section``)의 키를 읽는다 — 생산자가 키 이름을
    바꾸면 여기서 red 가 난다("읽는 키가 실제 생산되는가" 뮤테이션 락).
  - 타임라인이 밴드 전이·체결·청산·거부·rescue 를 같은 일자 파티션에서 합치고, 0건이면 마지막
    사건 시각을 **원장에서 찾아** 말한다(사유 없는 빈칸 금지).
  - 미장 탭이 US 원장(us_band_transitions·entry_deny)과 us_shadow_book 을 읽는다.

실 payload 근거: lane item 형상은 2026-09-06 실서버 ``/api/desk/surface`` 의 ``auto`` 섹션
(count 64 · ENTERED 2 · EXPIRED 40 · INVALIDATED 22)에서 잘라 온 행을 fixture 로 쓴다. 계좌·개인
식별 정보는 그 섹션에 없다(시나리오 id·심볼·가격뿐).
"""
from __future__ import annotations

import json
from pathlib import Path

import pytest

from stockbot.analysis.build_auto_detail import build_auto_section
from stockbot.analysis.nominate_candidate import (
    EvaluationEvent,
    EvaluationRequestState,
    ScenarioEvaluationRequest,
)
from stockbot.shared.contracts.scenario_match import ScenarioLeg
from stockbot.surface.dashboard.auto_desk_reader import BLOCK_ORDER, AutoDeskReader
from stockbot.surface.dashboard.us_entry_deny_reader import (
    STAGE_BAND_ABORT,
    STAGE_BAND_WAIT,
    STAGE_TOUCH_FILL,
    UsEntryDenyReader,
)

TRADING_DATE = "2026-09-04"
NOW = "2026-09-04T00:31:00+00:00"

# 실서버 ``auto`` 섹션에서 잘라 온 lane 행(2026-09-06 · ENTERED/EXPIRED 각 1건).
_LIVE_ENTERED_ITEM = {
    "request_id": "auto-evaluation-2c076aa4da8c640656b6f42f",
    "symbol": "010950",
    "state": "ENTERED",
    "candidate_id": "7912580e8841:010950",
    "scan_run_id": "7912580e8841",
    "analysis_id": "analysis_792e9081e4e281c3fb3d0aff",
    "analysis_revision": "company_analysis:stock_analyze_once.v1",
    "match_set_id": "sms_a50202e5094be3d3e49fb9e4",
    "scenario_id": "scn_1ed90bfd3fe93baaaa91db7d",
    "scenario_revision": "scenario.v1:git:a7abdd04:S04_swing_breakout:T01",
    "playbook": "SWING_BREAKOUT",
    "entry_band": [156800.0, 156800.0],
    "valid_until": "2026-09-04T07:00:00+00:00",
    "supported_scenario_count": 1,
    "rejected_scenario_count": 0,
    "position_present": False,
    "bar_revision": "bars_7fabcf6654672d9ca6e913bd",
    "current_price": 158100.0,
    "price_asof": "2026-09-04T09:21:19.206928+00:00",
    "price_health": "LIVE",
    "distance_to_entry_pct": 0.8290816326530612,
}
_LIVE_EXPIRED_ITEM = {
    **_LIVE_ENTERED_ITEM,
    "request_id": "auto-evaluation-918706b465c398f3cac3cd39",
    "symbol": "125490",
    "state": "EXPIRED",
    "scenario_id": "scn_303027e606c487ad58c65b75",
    "playbook": "SWING_PULLBACK_BUY",
    "entry_band": [9850.0, 9850.0],
    "rejected_scenario_count": 1,
    "current_price": 9700.0,
    "distance_to_entry_pct": -1.52,
}
_LANE_NAMES = (
    "REQUESTED", "WATCHING", "READY", "ENTERED", "REJECTED", "EXPIRED", "INVALIDATED",
)


def _auto_section() -> dict:
    lanes = {name: {"status": "SUPPORTED", "items": []} for name in _LANE_NAMES}
    lanes["ENTERED"]["items"] = [dict(_LIVE_ENTERED_ITEM)]
    lanes["EXPIRED"]["items"] = [dict(_LIVE_EXPIRED_ITEM)]
    return {"status": "VALID", "count": 2, "lanes": lanes, "errors": [], "blank_reason": None}


def _snapshot(**over) -> dict:
    doc = {
        "schema_version": "surface_snapshot.v1",
        "generated_at_utc": NOW,
        "system": {
            "mode": "shadow", "env": "prod",
            "order_capability": {"status": "DISABLED", "reason": "SHADOW_READ_ONLY"},
            "loops": {"observe": {"present": True, "alive": True, "tick": 200}},
        },
        "auto": _auto_section(),
        "scenarios": {
            "watching": [{
                "symbol": "059120", "scenario_id": "scn_d5f7691f872b8feda273b57c",
                "scenario_revision": "scenario.v1:git:a7abdd04:S04_swing_breakout:T01",
                "playbook": "SWING_BREAKOUT", "archetype": "pullback", "state": "watch",
                "style": "SWING", "entry1": 6910.0, "entry2": 6800.0, "stop": 6500.0,
                "target": 7600.0, "zone_lo": 6850.0, "zone_hi": 6990.0,
                "current_price": 7140.0, "current_price_stale": False,
                "entry_distance_pct": -6.022, "expires_at": "2026-09-04T07:00:00+00:00",
                "execution_eligible": True, "execution_ineligible_reason": None,
                "leadership_evidence": [],
            }],
            "entered": [], "inactive_count": 3, "lane_blank_reasons": {}, "error": None,
        },
        "positions": {
            "rows": [{
                "trade_id": "counterfactual-1", "symbol": "005930", "entry_price": 70000.0,
                "actual_avg_entry": 70000.0, "current_price": 73000.0, "active_sl": 71000.0,
                "initial_stop": 68000.0, "per_share_risk": 2000.0, "qty_open": 10,
                "qty_initial": 12, "position_state": "tp1_locked", "tp1_done": True,
                "r_now": 1.5, "mfe_r": 2.1, "mae_r": -0.3, "sleeve": "SWING",
                "sleeve_source": "style_at_entry", "strategy_id": "S04_swing_breakout",
                "target_policy": "trail", "originating_scenario_id": "scn_x",
                "pending_effects": [],
            }],
            "book_source": "shadow_book", "blank_reason": None, "error": None,
        },
        "performance": {"daily_realized_pnl_krw": -30090.24},
    }
    doc.update(over)
    return doc


def _control(**over) -> dict:
    state = {
        "kill": {"active": False}, "kill_active": False,
        "entry_pause": {"active": True, "reason": "operator:dashboard — 점검"},
        "entry_paused": True, "runner_alive": True, "pending_control_requests": [],
    }
    state.update(over)
    return state


def _reader(tmp_path: Path, **over) -> AutoDeskReader:
    kwargs = {
        "snapshot_fn": lambda: _snapshot(),
        "control_fn": _control,
        "ledger_dir": tmp_path / "ledger",
        "us_ledger_dir": tmp_path / "us" / "ledger",
        "observation_fn": lambda date: {
            "trading_date": date or TRADING_DATE, "count": 1, "available_dates": [TRADING_DATE],
            "rows": [{
                "symbol": "005930", "name": "삼성전자", "passes": 12,
                "last_decision": "WATCH_TRIGGER", "ever_ready": False,
                "reason": "spread_too_wide", "last_price": 71000.0, "low_price": 70500.0,
                "high_price": 71500.0, "last_seen_utc": "2026-09-04T05:00:00+00:00",
            }],
        },
        "us_why_not_fn": lambda date: {"status": "EMPTY", "rows": [], "pending": [],
                                       "position_axes": {}, "book_status": "MISSING",
                                       "book_blank_reason": "장부 없음", "blank_reason": "없음",
                                       "available_dates": [], "counts_by_reason": {}},
        "kr_perf_fn": lambda: {"by_sleeve": {"rows": [{"sleeve": "DAY", "n_closed": 0}],
                                             "currency": "KRW"}},
        "us_perf_fn": lambda: {"open_positions": [], "currency": "USD", "book_loaded": False,
                               "by_sleeve": {"rows": []}},
        "portfolio_fn": lambda: {"core": {"rows": [], "position_count": 0,
                                          "rebalance": {"available": False,
                                                        "blank_reason": "미실행"},
                                          "blank_reason": "core 적립 체결이 아직 없습니다.",
                                          "notes": [], "error": None}},
    }
    kwargs.update(over)
    return AutoDeskReader(**kwargs)


def _write_jsonl(path: Path, rows: list[dict]) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    with path.open("a", encoding="utf-8") as handle:
        for row in rows:
            handle.write(json.dumps(row, ensure_ascii=False) + "\n")


# ── 블록 계약 ────────────────────────────────────────────────────────────────────────
def test_every_block_is_present_in_spec_order_with_a_status_envelope(tmp_path):
    state = _reader(tmp_path).state("KR", TRADING_DATE)

    assert state["block_order"] == list(BLOCK_ORDER)
    for name in BLOCK_ORDER:
        block = state[name]
        assert isinstance(block, dict), name
        assert block["status"] in {"LIVE", "EMPTY", "UNSUPPORTED", "BROKEN"}, name
        # 사유 키가 **존재**해야 한다 — LIVE 는 None 이어도 되지만 키가 없으면 화면이 빈칸을
        # 사유 없이 그린다(W13 §4).
        assert "blank_reason" in block, name
        if block["status"] != "LIVE":
            assert block["blank_reason"], f"{name} 은 사유 없는 빈 상태를 내면 안 된다"


def test_unknown_market_is_rejected(tmp_path):
    with pytest.raises(ValueError):
        _reader(tmp_path).state("JP")


# ── ① status ────────────────────────────────────────────────────────────────────────
def test_status_carries_pause_and_capability_reasons(tmp_path):
    block = _reader(tmp_path).state("KR", TRADING_DATE)["status"]

    assert block["runner_alive"] is True
    assert block["entry_paused"] is True
    assert block["entry_pause_reason"] == "operator:dashboard — 점검"
    assert block["order_capability"] == "DISABLED"
    assert block["order_capability_reason"] == "SHADOW_READ_ONLY"
    assert block["toggle_supported"] is True


def test_status_hides_a_stale_pause_reason_when_the_switch_is_open(tmp_path):
    """OFF 인데 과거 사유를 노출하면 "진입 개방 + 일시정지 사유" 모순이 화면에 뜬다."""
    reader = _reader(tmp_path, control_fn=lambda: _control(
        entry_paused=False, entry_pause={"active": False, "reason": "지난 점검"},
    ))

    assert reader.state("KR", TRADING_DATE)["status"]["entry_pause_reason"] is None


def test_us_status_says_the_toggle_is_not_its_to_own(tmp_path):
    block = _reader(tmp_path).state("US", TRADING_DATE)["status"]

    assert block["toggle_supported"] is False
    assert "러너" in block["toggle_unsupported_reason"]


# ── ② timeline ──────────────────────────────────────────────────────────────────────
def test_timeline_merges_band_fill_exit_deny_and_rescue(tmp_path):
    ledger = tmp_path / "ledger" / "counterfactual"
    _write_jsonl(ledger / f"band_transitions-{TRADING_DATE}.jsonl", [{
        "schema_version": "band_transition.v1", "at_utc": "2026-09-04T00:31:00+00:00",
        "trading_date": TRADING_DATE, "scenario_id": "scn_1", "symbol": "005930",
        "playbook": "SWING_BREAKOUT", "from_state": "watch", "to_state": "aborted",
        "reason": "price_stop", "mark": 69000.0, "entry1": 70000.0, "stop": 69500.0,
    }])
    _write_jsonl(ledger / f"entry_deny-{TRADING_DATE}.jsonl", [
        {
            "schema_version": "entry_deny.v1", "at_utc": "2026-09-04T00:35:00+00:00",
            "trading_date": TRADING_DATE, "symbol": "000660", "source": "shadow",
            "action": "BLOCK", "reason": "spread_too_wide", "hard_block": "spread",
            "playbook": "ORB", "situation": None, "would_trigger": True, "features": {},
        },
        {
            "schema_version": "entry_deny.v1", "at_utc": "2026-09-04T00:36:00+00:00",
            "trading_date": TRADING_DATE, "symbol": "035720", "source": "shadow",
            "action": "BLOCK", "reason": "rescue_bars_missing", "hard_block": None,
            "playbook": None, "situation": None, "would_trigger": False,
            "features": {"stage": "rescue_stop"},
        },
    ])
    _write_jsonl(ledger / f"trade_events-{TRADING_DATE}.jsonl", [
        {"event_type": "FILL", "at_utc": "2026-09-04T00:40:00+00:00", "symbol": "005930",
         "trade_id": "t1", "payload": {"qty": 10, "price": 70100.0}},
        {"event_type": "TRADE_CLOSED", "at_utc": "2026-09-04T06:00:00+00:00", "symbol": "005930",
         "trade_id": "t1", "payload": {"closed_qty": 10, "exit_reason": "stop_loss"}},
        {"event_type": "MANAGE_DECISION", "at_utc": "2026-09-04T03:00:00+00:00",
         "symbol": "005930", "trade_id": "t1", "payload": {}},
    ])

    block = _reader(tmp_path).state("KR", TRADING_DATE)["timeline"]

    assert block["status"] == "LIVE"
    assert block["counts_by_kind"] == {
        "BAND": 1, "FILL": 1, "EXIT": 1, "DENY": 1, "RESCUE": 1, "RETEST_HOLD": 0,
    }
    # MANAGE_DECISION 은 타임라인 어휘가 아니다 — 조용히 다른 종류로 접히지 않는다.
    assert block["count"] == 5
    assert [row["at_utc"] for row in block["rows"]] == sorted(
        (row["at_utc"] for row in block["rows"]), reverse=True
    )
    band = next(row for row in block["rows"] if row["kind"] == "BAND")
    assert band["reason"] == "price_stop" and band["detail"]["mark"] == 69000.0


def test_timeline_zero_rows_names_the_last_event_instead_of_a_bare_blank(tmp_path):
    ledger = tmp_path / "ledger" / "counterfactual"
    _write_jsonl(ledger / "band_transitions-2026-09-02.jsonl", [{
        "schema_version": "band_transition.v1", "at_utc": "2026-09-02T01:00:00+00:00",
        "symbol": "005930", "from_state": "watch", "to_state": "in_band", "reason": "enter_band",
    }])

    block = _reader(tmp_path).state("KR", TRADING_DATE)["timeline"]

    assert block["status"] == "EMPTY" and block["count"] == 0
    assert block["last_event"]["at_utc"] == "2026-09-02T01:00:00+00:00"
    # 파일명 날짜는 KST 파티션 키다 — 거래일이라고 부르지 않는다(US 는 둘이 어긋난다).
    assert block["last_event"]["partition_date"] == "2026-09-02"
    assert "2026-09-02T01:00:00+00:00" in block["blank_reason"]


def test_timeline_counts_malformed_lines_instead_of_dying(tmp_path):
    ledger = tmp_path / "ledger" / "counterfactual"
    path = ledger / f"entry_deny-{TRADING_DATE}.jsonl"
    _write_jsonl(path, [{
        "schema_version": "entry_deny.v1", "at_utc": "2026-09-04T00:35:00+00:00",
        "trading_date": TRADING_DATE, "symbol": "000660", "source": "shadow", "action": "BLOCK",
        "reason": "spread_too_wide", "would_trigger": True, "features": {},
    }])
    with path.open("a", encoding="utf-8") as handle:
        handle.write("{ this is not json\n")

    block = _reader(tmp_path).state("KR", TRADING_DATE)["timeline"]

    assert block["count"] == 1 and block["malformed_line_count"] == 1
    assert block["status"] == "LIVE"


# ── ③ pipeline (생산자 계약 락) ──────────────────────────────────────────────────────
def test_pipeline_projects_the_live_lane_payload(tmp_path):
    block = _reader(tmp_path).state("KR", TRADING_DATE)["pipeline"]

    assert block["lane_vocab"] == "SCENARIO_EVALUATION_STATE"
    assert [lane["lane"] for lane in block["lanes"]] == list(_LANE_NAMES)
    assert {lane["lane"]: lane["count"] for lane in block["lanes"]}["EXPIRED"] == 1
    entered = next(row for row in block["items"] if row["lane"] == "ENTERED")
    assert entered["playbook"] == "SWING_BREAKOUT"
    assert entered["entry_band"] == [156800.0, 156800.0]
    assert entered["distance_to_entry_pct"] == pytest.approx(0.829081, rel=1e-4)
    assert entered["price_health"] == "LIVE"
    assert entered["valid_until"] == "2026-09-04T07:00:00+00:00"
    assert entered["supported_scenario_count"] == 1
    assert entered["rejected_scenario_count"] == 0


def test_pipeline_reads_the_keys_the_producer_actually_writes(tmp_path):
    """뮤테이션 락: 생산자(``build_auto_section``) 출력을 그대로 먹여 **키 드리프트**를 잡는다.

    화면이 읽는 6축(playbook·entry_band·valid_until·distance_to_entry_pct·price_health·
    supported/rejected count)이 생산자 산출에서 하나라도 이름이 바뀌면 아래 단언이 None 으로
    떨어져 red 가 된다 — fixture 만 보고 통과하는 거짓 위안을 막는다.
    """
    now = "2026-09-04T01:00:00+00:00"
    request = ScenarioEvaluationRequest(
        request_id="evaluation-1", actor="desk", symbol="005930", candidate_id="candidate-1",
        scan_run_id="scan-1", analysis_id="analysis-1", analysis_revision="analysis.rev1",
        evidence_set_id="evidence-1", match_set_id="match-1", scenario_id="scenario-1",
        scenario_revision="scenario.rev1", playbook="breakout", supported_scenario_count=2,
        rejected_scenario_count=1,
        legs=(ScenarioLeg(leg=1, entry_price=100.0, source="scenario"),),
        entry_band=(99.0, 100.0), stop=90.0, target=120.0,
        valid_until="2026-09-04T07:00:00+00:00", invalidation_predicates=("support_lost",),
        data_quality_status="VALID", bar_revision="bars.rev1", price=101.0, price_asof=now,
        distance_to_entry_pct=1.0, state=EvaluationRequestState.WATCHING, created_at=now,
        timeline=(
            EvaluationEvent(
                None, EvaluationRequestState.REQUESTED, now, "operator nomination",
                "scenario.rev1",
            ),
            EvaluationEvent(
                EvaluationRequestState.REQUESTED, EvaluationRequestState.WATCHING, now,
                "queued", "scenario.rev1",
            ),
        ),
    )
    produced = build_auto_section(
        [request], marks={"005930": {"price": 101.0, "asof": now, "stale": False}}, positions=[],
    )
    reader = _reader(tmp_path, snapshot_fn=lambda: _snapshot(auto=produced))

    row = reader.state("KR", TRADING_DATE)["pipeline"]["items"][0]

    assert row["lane"] == "WATCHING"
    assert row["playbook"] == "breakout"
    assert row["entry_band"] == [99.0, 100.0]
    assert row["valid_until"] == "2026-09-04T07:00:00+00:00"
    assert row["price_health"] == "LIVE"
    assert row["current_price"] == 101.0
    assert row["distance_to_entry_pct"] is not None
    assert row["supported_scenario_count"] == 2
    assert row["rejected_scenario_count"] == 1

    # 생산자 키를 지우면(=이름이 바뀌면) 화면 값이 사라진다 — 이 대칭이 뮤테이션 증명이다.
    mutated = json.loads(json.dumps(produced))
    for item in mutated["lanes"]["WATCHING"]["items"]:
        item["distance_pct"] = item.pop("distance_to_entry_pct")
    mutated_row = _reader(
        tmp_path, snapshot_fn=lambda: _snapshot(auto=mutated),
    ).state("KR", TRADING_DATE)["pipeline"]["items"][0]
    assert mutated_row["distance_to_entry_pct"] is None


def test_pipeline_keeps_the_producer_blank_reason_when_the_queue_is_empty(tmp_path):
    empty = {
        "status": "VALID", "count": 0, "errors": [],
        "lanes": {name: {"status": "SUPPORTED", "items": []} for name in _LANE_NAMES},
        "blank_reason": "지정된 자동매매 평가 후보 없음.",
    }
    block = _reader(
        tmp_path, snapshot_fn=lambda: _snapshot(auto=empty),
    ).state("KR", TRADING_DATE)["pipeline"]

    assert block["status"] == "EMPTY"
    assert block["blank_reason"] == "지정된 자동매매 평가 후보 없음."


# ── ④ watching ──────────────────────────────────────────────────────────────────────
def test_watching_marks_whether_the_scenario_is_in_the_evaluation_queue(tmp_path):
    block = _reader(tmp_path).state("KR", TRADING_DATE)["watching"]

    assert block["count"] == 1
    row = block["rows"][0]
    assert row["symbol"] == "059120"
    assert row["entry1"] == 6910.0 and row["stop"] == 6500.0
    # 이 시나리오는 auto lane 에 없다 — "큐 값 0"이 아니라 "큐에 없음"이라고 말해야 한다.
    assert row["evaluation"] is None
    assert row["evaluation_join_status"] == "NOT_IN_QUEUE"


def test_watching_joins_the_queue_row_when_identity_matches(tmp_path):
    snapshot = _snapshot()
    watching = snapshot["scenarios"]["watching"][0]
    lane_item = dict(_LIVE_ENTERED_ITEM)
    lane_item["scenario_id"] = watching["scenario_id"]
    lane_item["scenario_revision"] = watching["scenario_revision"]
    snapshot["auto"]["lanes"]["WATCHING"]["items"] = [lane_item]

    block = _reader(
        tmp_path, snapshot_fn=lambda: snapshot,
    ).state("KR", TRADING_DATE)["watching"]

    row = block["rows"][0]
    assert row["evaluation_join_status"] == "JOINED"
    assert row["evaluation"]["lane"] == "WATCHING"
    assert row["evaluation"]["distance_to_entry_pct"] is not None


def test_watching_zero_keeps_the_card_with_a_reason(tmp_path):
    snapshot = _snapshot()
    snapshot["scenarios"]["watching"] = []
    snapshot["scenarios"]["lane_blank_reasons"] = {"watching": "관심 등록 0건이라 관찰 큐가 비었습니다."}

    block = _reader(tmp_path, snapshot_fn=lambda: snapshot).state("KR", TRADING_DATE)["watching"]

    assert block["status"] == "EMPTY"
    assert block["blank_reason"] == "관심 등록 0건이라 관찰 큐가 비었습니다."


# ── ⑤ positions ─────────────────────────────────────────────────────────────────────
def test_positions_projects_management_axes_and_names_the_missing_ones(tmp_path):
    block = _reader(tmp_path).state("KR", TRADING_DATE)["positions"]

    row = block["rows"][0]
    assert row["stop_state"] == "tp1_locked" and row["tp1_done"] is True
    assert row["stop_above_entry"] is True     # 71,000 스톱 ≥ 70,000 평단
    assert row["mfe_r"] == 2.1 and row["r_now"] == 1.5
    assert row["sleeve"] == "SWING"
    # 표면 화이트리스트에 없는 축은 **없다고 이름을 대고** 말한다(0 으로 위장 금지).
    assert set(block["unsupported_axes"]) == {"trail_source"}
    assert "structure_lo" in block["unsupported_axes"]["trail_source"]


# ── ⑥ why_not ───────────────────────────────────────────────────────────────────────
def test_why_not_kr_normalizes_the_observation_history_rows(tmp_path):
    block = _reader(tmp_path).state("KR", TRADING_DATE)["why_not"]

    assert block["status"] == "LIVE" and block["count"] == 1
    row = block["rows"][0]
    assert row["stage"] == "observe_pass"
    assert row["reason"] == "spread_too_wide"
    assert row["would_trigger"] is False
    assert row["at_utc"] == "2026-09-04T05:00:00+00:00"
    assert block["counts_by_reason"] == {"spread_too_wide": 1}


def test_missing_injection_says_so_instead_of_pretending_zero(tmp_path):
    block = _reader(tmp_path, observation_fn=None).state("KR", TRADING_DATE)["why_not"]

    assert block["status"] == "UNSUPPORTED"
    assert "주입" in block["blank_reason"]


# ── ⑦⑧ sleeve_perf · core ───────────────────────────────────────────────────────────
def test_sleeve_and_core_blocks_come_from_the_existing_readers(tmp_path):
    state = _reader(tmp_path).state("KR", TRADING_DATE)

    assert state["sleeve_perf"]["rows"] == [{"sleeve": "DAY", "n_closed": 0}]
    assert state["core"]["status"] == "EMPTY"
    assert state["core"]["blank_reason"] == "core 적립 체결이 아직 없습니다."
    assert state["core"]["alerts"][0]["text"] == "미실행"


def test_us_core_alerts_on_an_unfinished_rebalance(tmp_path):
    class _Status:
        last_run_date = "2026-08-03"
        last_status = "PARTIAL"
        last_rebalance_month = "2026-08"
        last_run_at_utc = "2026-08-03T20:00:00+00:00"
        last_rebalance_due = True
        last_rebalance_completed = False

    block = _reader(
        tmp_path, us_core_status_fn=_Status,
    ).state("US", TRADING_DATE)["core"]

    assert block["rebalance"]["due"] is True and block["rebalance"]["completed"] is False
    assert block["alerts"][0]["severity"] == "WARN"
    assert "미완" in block["alerts"][0]["text"]


# ── US 원장 경로(신규 판독기) ────────────────────────────────────────────────────────
def _us_reader(tmp_path: Path) -> UsEntryDenyReader:
    return UsEntryDenyReader(tmp_path / "us" / "ledger", tmp_path / "us" / "state")


def test_us_why_not_reader_reads_deny_band_and_pending(tmp_path):
    ledger = tmp_path / "us" / "ledger" / "counterfactual"
    _write_jsonl(ledger / "entry_deny-2026-09-03.jsonl", [{
        "schema_version": "entry_deny.v1", "event_id": "us-entry-deny:abc",
        "at_utc": "2026-09-03T15:15:20+00:00", "trading_date": "2026-09-03", "symbol": "AAPL",
        "source": "shadow", "action": "BLOCK", "reason": "entry_hold_active", "hard_block": None,
        "playbook": "GAP_FOLLOW", "situation": None, "would_trigger": True,
        "features": {"market": "US", "stage": "TOUCH_FILL", "plan_id": "p1",
                     "strategy_id": "S05", "leg_index": 1, "limit_price": 200.0,
                     "observed_price": 199.5, "gate_holds": ["cost_r"],
                     "comparison_arm": "primary"},
    }])
    _write_jsonl(ledger / "us_band_transitions-2026-09-03.jsonl", [
        {"schema_version": "us_band_transition.v1", "at_utc": "2026-09-03T14:31:00+00:00",
         "trading_date": "2026-09-03", "scenario_id": "p2", "symbol": "MSFT",
         "playbook": "PULLBACK", "from_state": "WATCH", "to_state": "ABORTED",
         "reason": "price_stop", "intent": "ABORT", "mark": 400.0, "entry1": 405.0,
         "stop": 402.0},
        {"schema_version": "us_band_transition.v1", "at_utc": "2026-09-03T14:35:00+00:00",
         "trading_date": "2026-09-03", "scenario_id": "p3", "symbol": "NVDA",
         "playbook": "PULLBACK", "from_state": "IN_BAND", "to_state": "IN_BAND",
         "reason": "better_level", "intent": "WAIT", "wait_ticks": 2, "wait_score": 0.4},
        {"schema_version": "us_band_transition.v1", "at_utc": "2026-09-03T14:36:00+00:00",
         "trading_date": "2026-09-03", "scenario_id": "p4", "symbol": "AMD",
         "playbook": "PULLBACK", "from_state": "WATCH", "to_state": "IN_BAND",
         "reason": "enter_band", "intent": "ENTER_BAND"},
    ])
    (tmp_path / "us" / "state").mkdir(parents=True, exist_ok=True)
    (tmp_path / "us" / "state" / "us_shadow_book.json").write_text(json.dumps({
        "schema_version": "us_shadow_book.v2",
        "pending": [{
            "plan_id": "p5", "symbol": "TSLA", "strategy_id": "S05", "playbook": "PULLBACK",
            "leg_index": 1, "price": 300.0, "qty": 3, "plan_stop": 290.0, "target": 330.0,
            "time_stop_sessions": 3, "trading_date": "2026-09-03", "band_state": "IN_BAND",
            "band_best": 295.0, "band_wait_ticks": 1, "wait_policy": "GAP_ATR",
            "atr_at_entry": 5.0, "invalidation_unsupported": ["earnings_within_2d"],
        }],
        "positions": {"AAPL": {
            "trade_id": "t9", "symbol": "AAPL", "qty": 5, "avg_price": 200.0, "stop": 205.0,
            "initial_stop": 190.0, "state": "TP1_LOCKED", "mfe_price": 220.0,
            "mae_price": 197.0, "atr_at_entry": 4.0, "runner_swing_low": 203.0,
            "closed_qty_sum": 2, "realized_net_usd_sum": 30.0, "last_price_phase": "regular",
        }},
        "realized_net_usd_total": 30.0,
    }), encoding="utf-8")

    state = _us_reader(tmp_path).state()

    assert state["trading_date"] == "2026-09-03"
    assert state["available_dates"] == ["2026-09-03"]
    stages = {row["stage"] for row in state["rows"]}
    assert stages == {STAGE_TOUCH_FILL, STAGE_BAND_ABORT, STAGE_BAND_WAIT}
    touch = next(row for row in state["rows"] if row["stage"] == STAGE_TOUCH_FILL)
    assert touch["detail"]["limit_price"] == 200.0 and touch["would_trigger"] is True
    abort = next(row for row in state["rows"] if row["stage"] == STAGE_BAND_ABORT)
    assert abort["would_trigger"] is False  # 계획 사망은 기회가 아니다(합산 금지)
    assert state["book_status"] == "LOADED"
    pending = state["pending"][0]
    assert pending["band_state"] == "IN_BAND" and pending["entry_price"] == 300.0
    assert pending["invalidation_unsupported"] == ["earnings_within_2d"]
    axes = state["position_axes"]["AAPL"]
    assert axes["stop_state"] == "TP1_LOCKED" and axes["stop_above_entry"] is True
    assert axes["trail_source"] == "runner_swing_low"
    assert axes["mfe_r"] == pytest.approx(2.0)  # (220-200)/(200-190)


def test_us_why_not_reader_separates_missing_book_from_zero_pending(tmp_path):
    state = _us_reader(tmp_path).state()

    assert state["status"] == "EMPTY"
    assert state["book_status"] == "MISSING"
    assert "러너" in state["book_blank_reason"] or "없습니다" in state["book_blank_reason"]
    assert state["pending"] == [] and state["position_axes"] == {}


def test_us_why_not_reader_marks_a_corrupt_book_unreadable(tmp_path):
    (tmp_path / "us" / "state").mkdir(parents=True, exist_ok=True)
    (tmp_path / "us" / "state" / "us_shadow_book.json").write_text("{ broken", encoding="utf-8")

    state = _us_reader(tmp_path).state()

    assert state["book_status"] == "UNREADABLE"
    assert "판독 실패" in state["book_blank_reason"]


def test_us_tab_uses_the_us_ledgers_through_the_auto_reader(tmp_path):
    ledger = tmp_path / "us" / "ledger" / "counterfactual"
    _write_jsonl(ledger / f"us_band_transitions-{TRADING_DATE}.jsonl", [{
        "schema_version": "us_band_transition.v1", "at_utc": "2026-09-04T14:31:00+00:00",
        "trading_date": TRADING_DATE, "scenario_id": "p1", "symbol": "AAPL",
        "playbook": "GAP_FOLLOW", "from_state": "WATCH", "to_state": "IN_BAND",
        "reason": "enter_band", "intent": "ENTER_BAND",
    }])
    us_reader = _us_reader(tmp_path)
    (tmp_path / "us" / "state").mkdir(parents=True, exist_ok=True)
    (tmp_path / "us" / "state" / "us_shadow_book.json").write_text(json.dumps({
        "schema_version": "us_shadow_book.v2",
        "pending": [{"plan_id": "p1", "symbol": "AAPL", "strategy_id": "S05",
                     "playbook": "GAP_FOLLOW", "leg_index": 1, "price": 200.0, "qty": 2,
                     "plan_stop": 190.0, "target": 220.0, "time_stop_sessions": 2,
                     "trading_date": TRADING_DATE, "band_state": "IN_BAND"}],
        "positions": {}, "realized_net_usd_total": 0.0,
    }), encoding="utf-8")
    reader = _reader(tmp_path, us_why_not_fn=us_reader.state)

    state = reader.state("US", TRADING_DATE)

    assert state["timeline"]["count"] == 1
    assert state["timeline"]["rows"][0]["detail"]["intent"] == "ENTER_BAND"
    assert state["pipeline"]["lane_vocab"] == "US_BAND_STATE"
    assert state["pipeline"]["lanes"] == [
        {"lane": "IN_BAND", "count": 1, "status": "SUPPORTED", "missing_capability": None},
    ]
    assert state["watching"]["rows"][0]["symbol"] == "AAPL"
    # KR 원장은 US 탭에 새어 들어오지 않는다.
    assert state["timeline"]["ledger_dir"].endswith("counterfactual")
    assert "us" in state["timeline"]["ledger_dir"].replace("\\", "/").split("/")


def test_us_positions_merge_book_management_axes_into_the_perf_rows(tmp_path):
    reader = _reader(
        tmp_path,
        us_perf_fn=lambda: {
            "currency": "USD", "book_loaded": True, "by_sleeve": {"rows": []},
            "open_positions": [{"symbol": "AAPL", "qty": 5, "avg_price_usd": 200.0,
                                "stop_usd": 205.0, "unrealized_r": 1.5}],
        },
        us_why_not_fn=lambda date: {
            "status": "EMPTY", "rows": [], "pending": [], "book_status": "LOADED",
            "book_blank_reason": None, "blank_reason": None, "available_dates": [],
            "counts_by_reason": {},
            "position_axes": {"AAPL": {"stop_state": "TP1_LOCKED", "mfe_r": 2.0,
                                       "atr_at_entry": 4.0, "trail_source": "runner_swing_low"}},
        },
    )

    row = reader.state("US", TRADING_DATE)["positions"]["rows"][0]

    assert row["unrealized_r"] == 1.5          # 성과 판독기 값 보존
    assert row["stop_state"] == "TP1_LOCKED"   # 장부 관리 축 병합
    assert row["atr_at_entry"] == 4.0


def test_us_deny_rows_separate_the_hold_gate_from_the_fill_gate(tmp_path) -> None:
    """생산자가 갈래를 나눈 뒤의 소비자 배선 — 체결 게이트 거절을 "보류 게이트"로 라벨하지 않는다.

    구 코드는 화면 단계를 ``STAGE_TOUCH_FILL`` 로 하드코딩해, 계획을 깨는 가격이라 막힌 건도
    "지금 사면 안 되는 국면이라 막힘"으로 읽혔다(사용자에게 다른 이야기다).
    """
    from stockbot.learning.us_entry_deny import (
        DENY_STAGE_FILL_GATE,
        UsEntryDenyLedger,
        UsEntryDenyRecord,
    )
    from stockbot.surface.dashboard.us_entry_deny_reader import (
        STAGE_FILL_GATE,
        STAGE_TOUCH_FILL,
        UsEntryDenyReader,
    )

    ledger_dir = tmp_path / "us-ledger" / "counterfactual"
    ledger = UsEntryDenyLedger(ledger_dir)
    base = {
        "at_utc": "2026-09-08T14:00:00+00:00", "trading_date": "2026-09-08",
        "symbol": "AAPL", "playbook": "52W_HIGH_PULLBACK", "plan_id": "p1",
        "strategy_id": "US-S02_52W_HIGH_PULLBACK", "leg_index": 1, "limit_price": 100.0,
        "observed_price": 99.5, "comparison_arm": "LLM_SELECTED",
    }
    assert ledger.record(UsEntryDenyRecord(
        **base, reason="kill_switch_active", gate_holds=("kill_switch_active",),
    )) is True
    assert ledger.record(UsEntryDenyRecord(
        **base, reason="fill_rejected_stop_atr_floor", gate_holds=(),
        stage=DENY_STAGE_FILL_GATE, metric=0.1, cap=0.5,
    )) is True

    state = UsEntryDenyReader(
        tmp_path / "us-ledger", tmp_path / "us-state", mode="counterfactual",
    ).state("2026-09-08")

    by_stage = {row["stage"]: row for row in state["rows"]}
    assert set(by_stage) == {STAGE_TOUCH_FILL, STAGE_FILL_GATE}
    gate = by_stage[STAGE_FILL_GATE]
    assert gate["reason"] == "fill_rejected_stop_atr_floor"
    assert gate["detail"]["metric"] == 0.1 and gate["detail"]["cap"] == 0.5
    # 보류 갈래엔 그 축이 없다 — 0 으로 채우지 않는다.
    assert by_stage[STAGE_TOUCH_FILL]["detail"]["metric"] is None
