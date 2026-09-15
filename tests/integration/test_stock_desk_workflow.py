"""AUTOMATION OFF 끝→끝 인수 — durable store → surface snapshot → 웹 데스크 reader.

2026-08-01 curses Desk(`surface/desk/`) 은퇴 후 소비자는 웹 데스크뿐이다. 프레임 렌더 단언은
`dashboard.surface_reader.SurfaceReader`(= `/api/surface` 가 서빙하는 바로 그 투영) 단언으로
대체했다 — 계약(=identity·lane·근거)은 그대로 검사하고, 사라진 것은 curses 화면 조립뿐이다.
"""
from __future__ import annotations

from datetime import UTC, datetime, timedelta

from stockbot.analysis.build_auto_detail import build_auto_detail, build_auto_section
from stockbot.analysis.company_analysis_store import CompanyAnalysisStore
from stockbot.analysis.nominate_candidate import (
    EvaluationRequestState,
    ScenarioEvaluationRequest,
    ScenarioEvaluationStore,
    nominate_candidate,
)
from stockbot.app.runtime.control_requests import (
    ControlAction,
    ControlRequest,
    validate_arm_against_evaluations,
)
from stockbot.scenario.scenario_matcher import build_scenario_match_set
from stockbot.scenario.watchlist import WatchlistCurationStore, add_registration
from stockbot.shared.contracts.candidate_schema import CandidateItem, EngineFamilyScores, KeyLevels
from stockbot.shared.contracts.instrument_evidence import CandidateEvidence, ScanRunEvidence
from stockbot.shared.contracts.watchlist import WatchlistRegistrationProvenance
from stockbot.shared.paths import candidates_dir, external_broker_snapshot_path, watchlist_path
from stockbot.shared.utils.atomic_json import read_json_or_none, write_json
from stockbot.shared.utils.env_loader import Settings
from stockbot.surface.dashboard.surface_reader import SurfaceReader
from stockbot.surface.operator_commands import submit_external_position_annotation
from stockbot.surface.surface_export import export_surface_snapshot

NOW = datetime(2026, 7, 30, 1, 0, tzinfo=UTC)


def test_kr_candidate_to_multi_scenario_auto_arm_stays_readable_for_the_desk(tmp_path):
    evidence = CandidateEvidence(
        candidate_id="scan-acceptance:005930", scan_run_id="scan-acceptance",
        symbol="005930", market="KR", selection_rank=1, display_rank=1,
        origin="UNIVERSE_SCAN", pit_cutoff=NOW.isoformat(),
        feature_revision="features.rev1", bar_revision="bars.rev1",
    )
    candidate = CandidateItem(
        symbol="005930", rank=1, context_score=85.0,
        intraday_potential_score=70.0, swing_context_score=82.0,
        candidate_types=("SWING_BREAKOUT", "SWING_PULLBACK"),
        engine_family_scores=EngineFamilyScores(),
        allowed_playbooks=("SWING_BREAKOUT", "SWING_PULLBACK_BUY"),
        key_levels=KeyLevels(
            support=90.0, support_zone_lo=88.0, support_zone_hi=92.0,
            support_zone_count=2, resistance=110.0, prior_high=120.0, prior_low=80.0,
        ),
        activation_required=(), risk_flags=(), engine_votes=(), atr_at_scan=5.0,
        capture_price=100.0, style="SWING", candidate_evidence=evidence,
    )
    match_set = build_scenario_match_set(
        candidate, expires_at=(NOW + timedelta(hours=4)).isoformat(),
        strategy_revision="strategy.rev1",
    )
    assert match_set is not None
    supported = [row for row in match_set.outcomes if row.status.value == "SUPPORTED"]
    assert len(supported) == 2
    assert len({row.scenario_id for row in supported}) == 2

    candidate_payload = candidate.to_dict()
    candidate_payload.update({
        "candidate_id": evidence.candidate_id, "scan_run_id": evidence.scan_run_id,
        "evidence_status": "VALID", "bar_revision": evidence.bar_revision,
        "current_price": 101.0, "current_price_asof": NOW.isoformat(),
        "current_price_stale": False, "scenario_match_set": match_set.to_dict(),
    })
    analysis = {
        "symbol": "005930", "market": "KR", "analysis_id": "analysis-acceptance",
        "revision": "analysis.rev1", "evidence_set_id": "evidence-set-1",
        "quick": {
            "market_snapshot": {
                "bar_revision": evidence.bar_revision, "price_as_of": NOW.isoformat(),
            },
            "section_health": [["price_bars", "LIVE"]],
        },
    }
    requests = [
        nominate_candidate(
            tmp_path, candidate=candidate_payload, analysis=analysis,
            scenario_id=outcome.scenario_id,
            expected_analysis_revision="analysis.rev1", actor="desk", now=NOW,
            request_id=f"evaluation-{index}",
        )
        for index, outcome in enumerate(supported, start=1)
    ]
    store = ScenarioEvaluationStore(tmp_path)
    winner = store.transition(
        requests[0].request_id, EvaluationRequestState.WATCHING,
        at=(NOW + timedelta(minutes=1)).isoformat(), reason="queue attached",
        evidence_revision=requests[0].scenario_revision,
    )
    winner = store.transition(
        winner.request_id, EvaluationRequestState.READY,
        at=(NOW + timedelta(minutes=2)).isoformat(), reason="activation confirmed",
        evidence_revision=winner.scenario_revision,
    )
    current = store.load_all().requests
    arm = ControlRequest.new(
        action=ControlAction.ARM_ENTRY_COHORT, requested_by="desk", reason="acceptance",
        request_id="arm-acceptance", requested_at_utc=(NOW + timedelta(minutes=2)).isoformat(),
        payload={
            "scan_run_id": winner.scan_run_id, "scenario_ids": [winner.scenario_id],
            "scenario_revisions": {winner.scenario_id: winner.scenario_revision},
            "evidence_revision": winner.match_set_id,
            "expires_at": (NOW + timedelta(hours=1)).isoformat(),
        },
    )
    assert validate_arm_against_evaluations(
        tmp_path, arm, now_utc=(NOW + timedelta(minutes=3)).isoformat(),
    )[0] is True

    auto = build_auto_section(
        current,
        marks={"005930": {"price": 101.0, "asof": NOW.isoformat(), "stale": False}},
        positions=[],
    )
    auto["details"] = {
        request.request_id: build_auto_detail(request.request_id, current, positions=[])
        for request in current
    }

    # 웹 데스크가 읽는 auto 섹션 계약: 두 시나리오가 독립 request 로 남고, ARM 승자만 READY lane 에
    # 있으며, 상세는 원 scenario_id 를 그대로 들고 있다(화면 조립이 아니라 데이터 계약을 검사).
    assert auto["count"] == 2
    lane_rows = {
        row["request_id"]: (lane_name, row)
        for lane_name, lane in auto["lanes"].items()
        for row in lane.get("items", [])
    }
    assert set(lane_rows) == {request.request_id for request in requests}
    assert lane_rows[winner.request_id][0] == EvaluationRequestState.READY.value
    winner_detail = auto["details"][winner.request_id]["selected_scenario"]
    assert winner_detail["scenario_id"] == winner.scenario_id
    assert winner_detail["scenario_revision"] == winner.scenario_revision


def test_auto_off_research_desk_durable_workflow_is_immediately_readable(tmp_path):
    """Candidate→analysis→scenarios→watchlist→briefing, with no runtime/order producer."""
    from tests.unit.test_company_analysis import _analysis

    state_dir = tmp_path / "state"
    observe_dir = tmp_path / "observe"
    analysis = _analysis()
    assert analysis.market_snapshot is not None
    bar_revision = analysis.market_snapshot.bar_revision
    evidence = CandidateEvidence(
        candidate_id="scan-research:005930", scan_run_id="scan-research",
        symbol="005930", market="KR", selection_rank=1, display_rank=1,
        origin="UNIVERSE_SCAN", pit_cutoff=analysis.pit_cutoff,
        feature_revision="features.research.v1", bar_revision=bar_revision,
    )
    candidate = CandidateItem(
        symbol="005930", rank=1, context_score=85.0,
        intraday_potential_score=70.0, swing_context_score=82.0,
        candidate_types=("SWING_BREAKOUT", "SWING_PULLBACK"),
        engine_family_scores=EngineFamilyScores(),
        allowed_playbooks=("SWING_BREAKOUT", "SWING_PULLBACK_BUY"),
        key_levels=KeyLevels(
            support=90.0, support_zone_lo=88.0, support_zone_hi=92.0,
            support_zone_count=2, resistance=110.0, prior_high=120.0, prior_low=80.0,
        ),
        activation_required=(), risk_flags=(), engine_votes=(), atr_at_scan=5.0,
        capture_price=100.0, style="SWING", candidate_evidence=evidence,
    )
    match_set = build_scenario_match_set(
        candidate, expires_at=(NOW + timedelta(hours=4)).isoformat(),
        strategy_revision="strategy.research.v1",
    )
    assert match_set is not None
    supported = [row for row in match_set.outcomes if row.status.value == "SUPPORTED"]
    assert len(supported) == 2
    candidate_payload = candidate.to_dict()
    candidate_payload.update({
        "candidate_evidence": evidence.to_dict(),
        "candidate_id": evidence.candidate_id,
        "scan_run_id": evidence.scan_run_id,
        "evidence_status": "VALID",
        "bar_revision": bar_revision,
        "scenario_match_set": match_set.to_dict(),
        "current_price": 101.0,
        "current_price_asof": NOW.isoformat(),
        "current_price_stale": False,
    })
    scan = ScanRunEvidence(
        scan_run_id=evidence.scan_run_id, market="KR", scan_profile="PREMARKET",
        pit_cutoff=analysis.pit_cutoff,
        started_at=(NOW - timedelta(minutes=1)).isoformat(), completed_at=NOW.isoformat(),
        generator_revision="git:research-fixture", universe_count=1, filtered_count=1,
        scout_count=1, candidate_count=1,
    )
    write_json(candidates_dir(observe_dir) / "KR_PREMARKET_20260730.json", {
        "schema_version": "candidate.v1",
        "trading_date": "2026-07-30",
        "scan_mode": "PREMARKET",
        "created_at_utc": NOW.isoformat(),
        "expires_at": (NOW + timedelta(hours=4)).isoformat(),
        "scan_run_evidence": scan.to_dict(),
        "candidates": [candidate_payload],
        "provenance": {"git_sha": "research-fixture", "generator": "integration", "run_id": "scan-research"},
    })
    CompanyAnalysisStore(observe_dir).save(analysis)

    provenance = WatchlistRegistrationProvenance(
        source_context="DISCOVER", symbol="005930", market="KR",
        candidate_id=evidence.candidate_id, scan_run_id=evidence.scan_run_id,
        bar_revision=bar_revision,
        analysis_id=analysis.analysis_id, analysis_revision=analysis.revision,
        evidence_set_id=analysis.evidence.evidence_set_id,
    )
    records = add_registration(
        {}, "005930", "manual", "research acceptance", on_date="2026-07-30",
        capture_price=100.0, scan_strategy="SWING_BREAKOUT",
        registration_provenance=provenance,
    )
    WatchlistCurationStore(watchlist_path(state_dir)).save(records)

    analysis_projection = {
        "symbol": "005930", "market": "KR", "analysis_id": analysis.analysis_id,
        "revision": analysis.revision, "evidence_set_id": analysis.evidence.evidence_set_id,
        "quick": {
            "market_snapshot": {"bar_revision": bar_revision, "price_as_of": NOW.isoformat()},
            "section_health": [["price_bars", "LIVE"]],
        },
    }
    requests = [
        nominate_candidate(
            state_dir, candidate=candidate_payload, analysis=analysis_projection,
            scenario_id=row.scenario_id, expected_analysis_revision=analysis.revision,
            actor="research_fixture", now=NOW, request_id=f"research-evaluation-{index}",
        )
        for index, row in enumerate(supported, start=1)
    ]
    ScenarioEvaluationStore(state_dir).transition(
        requests[0].request_id, EvaluationRequestState.WATCHING,
        at=(NOW + timedelta(minutes=1)).isoformat(), reason="exact queue attached",
        evidence_revision=requests[0].scenario_revision,
    )

    settings = Settings({
        "TRADE_MODE": "shadow", "DATA_STATE_DIR": str(state_dir),
        "DATA_LEDGER_DIR": str(tmp_path / "ledger"),
        "DATA_OBSERVE_DIR": str(observe_dir), "SCAN_MARKET": "KR",
    }, source="integration")
    output = export_surface_snapshot(
        settings, now=NOW + timedelta(minutes=2),
        dest=observe_dir / "surface_snapshot.json", allow_network_enrichment=False,
    )
    snapshot = read_json_or_none(output)
    assert isinstance(snapshot, dict)

    assert snapshot["system"]["runtime"]["observed_state"] == "NOT_OBSERVED"
    assert snapshot["system"]["order_capability"]["status"] != "ENABLED"
    assert snapshot["candidates"]["scan_evidence_status"] == "VALID"
    assert snapshot["company_analysis"]["count"] == 1
    assert snapshot["watchlist"]["rows"][0]["registration_provenance"] == provenance.to_dict()
    assert snapshot["auto"]["count"] == 2
    assert snapshot["instrument_workspaces"]["items"][0]["candidate_ref"]["candidate_id"] == evidence.candidate_id
    assert len(snapshot["instrument_workspaces"]["items"][0]["scenario_refs"]) == 2
    premarket = snapshot["market_briefs"]["kinds"]["PREMARKET"]
    assert premarket["status"] == "PRODUCED"
    assert premarket["items"][0]["source_snapshot_ids"]

    desk = SurfaceReader(output).state()
    assert desk["data_status"] == "live"
    assert len(desk["candidates"]["items"]) == 1
    assert len(desk["watchlist"]["rows"]) == 1
    assert sum(
        len(lane.get("items", [])) for lane in desk["auto"]["lanes"].values()
    ) == 2
    assert desk["market_briefs"]["kinds"]["PREMARKET"]["items"][0]["kind"] == "PREMARKET"

    # Restart-equivalent acceptance: discard every reader/exporter object, rebuild from the
    # durable stores, and prove domain identities and request cardinality do not change.
    first_identity = {
        "candidate_ids": [row["candidate_id"] for row in snapshot["candidates"]["items"]],
        "analysis_ids": [row["analysis_id"] for row in snapshot["company_analysis"]["items"]],
        "request_ids": sorted(
            row["request_id"]
            for lane in snapshot["auto"]["lanes"].values()
            for row in lane.get("items", [])
        ),
        "watchlist_provenance": snapshot["watchlist"]["rows"][0]["registration_provenance"],
        "workspace_scenarios": snapshot["instrument_workspaces"]["items"][0]["scenario_refs"],
    }
    restarted_catalog = ScenarioEvaluationStore(state_dir).load_all()
    restarted_watchlist = WatchlistCurationStore(watchlist_path(state_dir)).load()
    assert restarted_catalog.errors == ()
    assert len(restarted_catalog.requests) == 2
    assert restarted_watchlist["005930"].registration_provenance == provenance

    restarted_output = export_surface_snapshot(
        Settings({
            "TRADE_MODE": "shadow", "DATA_STATE_DIR": str(state_dir),
            "DATA_LEDGER_DIR": str(tmp_path / "ledger"),
            "DATA_OBSERVE_DIR": str(observe_dir), "SCAN_MARKET": "KR",
        }, source="integration-restarted"),
        now=NOW + timedelta(minutes=3),
        dest=observe_dir / "surface_snapshot.json",
        allow_network_enrichment=False,
        archive_market_brief=False,
    )
    restarted_snapshot = read_json_or_none(restarted_output)
    assert isinstance(restarted_snapshot, dict)
    restarted_identity = {
        "candidate_ids": [
            row["candidate_id"] for row in restarted_snapshot["candidates"]["items"]
        ],
        "analysis_ids": [
            row["analysis_id"] for row in restarted_snapshot["company_analysis"]["items"]
        ],
        "request_ids": sorted(
            row["request_id"]
            for lane in restarted_snapshot["auto"]["lanes"].values()
            for row in lane.get("items", [])
        ),
        "watchlist_provenance": (
            restarted_snapshot["watchlist"]["rows"][0]["registration_provenance"]
        ),
        "workspace_scenarios": (
            restarted_snapshot["instrument_workspaces"]["items"][0]["scenario_refs"]
        ),
    }
    assert restarted_identity == first_identity
    restarted_desk = SurfaceReader(restarted_output).state()
    assert len(restarted_desk["candidates"]["items"]) == 1
    assert len(restarted_desk["watchlist"]["rows"]) == 1
    assert sum(
        len(lane.get("items", [])) for lane in restarted_desk["auto"]["lanes"].values()
    ) == 2


def test_same_symbol_bot_and_manual_positions_remain_separate_end_to_end(tmp_path):
    """One symbol in two ownership lanes must retain independent prices, thesis and authority."""
    from tests.unit.test_auto_detail import _request
    from tests.unit.test_company_analysis import _analysis
    from tests.unit.test_surface_export import _shadow_pos_record, _write_shadow_book

    state_dir = tmp_path / "state"
    observe_dir = tmp_path / "observe"
    ledger_dir = tmp_path / "logs"
    analysis = _analysis()
    CompanyAnalysisStore(observe_dir).save(analysis)

    request: ScenarioEvaluationRequest = _request(
        analysis_id=analysis.analysis_id,
        analysis_revision=analysis.revision,
        evidence_set_id=analysis.evidence.evidence_set_id,
        bar_revision=analysis.market_snapshot.bar_revision,
    )
    ScenarioEvaluationStore(state_dir).create(request)
    bot_record = _shadow_pos_record("005930", last_seen=105.0)
    bot_record["position"].update({
        "originating_scenario_id": request.scenario_id,
        "originating_scenario_revision": request.scenario_revision,
        "bar_revision": request.bar_revision,
    })
    _write_shadow_book(tmp_path, positions={"005930|S04_swing_breakout": bot_record})

    write_json(external_broker_snapshot_path(state_dir), {
        "schema_version": "external_broker_snapshot.v1",
        "snapshot_id": "external_snapshot_0123456789abcdef01234567",
        "broker": "TOSS",
        "account_id": "toss_acct_0123456789abcdef01234567",
        "observed_at": NOW.isoformat(),
        "status": "LIVE",
        "positions": [{
            "position_id": "external_pos_0123456789abcdef01234567",
            "symbol": "005930", "name": "삼성전자", "market": "KR", "currency": "KRW",
            "quantity": "3", "current_price": "103.50", "actual_avg_entry": "95.00",
            "market_value": {"purchase_amount": "285", "amount": "310.5",
                             "amount_after_cost": "310"},
            "profit_loss": {"amount": "25.5", "amount_after_cost": "25",
                            "rate": "0.08947", "rate_after_cost": "0.08771"},
            "daily_profit_loss": {"amount": "1.5", "rate": "0.0147"},
            "cost": {"commission": "0.5", "tax": None},
            "ownership": "MANUAL_EXTERNAL", "execution_authority": "ADVISORY_ONLY",
        }],
    })
    submit_external_position_annotation(
        state_dir,
        row={
            "position_id": "external_pos_0123456789abcdef01234567",
            "symbol": "005930", "ownership": "MANUAL_EXTERNAL",
            "_position_lane": "MANUAL_EXTERNAL",
        },
        thesis="장기 실적 thesis",
        strategy_tag="MANUAL_SWING",
        stop="90",
        target="120",
        horizon="4W",
        actor="acceptance_fixture",
        request_id="dual-position-annotation-1",
        updated_at=NOW.isoformat(),
    )

    settings = Settings({
        "TRADE_MODE": "shadow", "DATA_STATE_DIR": str(state_dir),
        "DATA_LEDGER_DIR": str(ledger_dir), "DATA_OBSERVE_DIR": str(observe_dir),
        "SCAN_MARKET": "KR",
    }, source="dual-position-integration")
    output = export_surface_snapshot(
        settings,
        now=NOW + timedelta(minutes=1),
        dest=observe_dir / "surface_snapshot.json",
        allow_network_enrichment=False,
        archive_market_brief=False,
    )
    snapshot = read_json_or_none(output)
    assert isinstance(snapshot, dict)
    positions = snapshot["positions"]
    bot = positions["lanes"]["BOT_SHADOW"]["items"][0]
    manual = positions["lanes"]["MANUAL_EXTERNAL"]["items"][0]

    assert bot["symbol"] == manual["symbol"] == "005930"
    assert bot["trade_id"] != manual["trade_id"]
    assert bot["ownership"] == "BOT_SHADOW"
    assert manual["ownership"] == "MANUAL_EXTERNAL"
    assert bot["execution_authority"] == "SHADOW_ONLY"
    assert bot["actual_avg_entry"] == 100.0 and bot["current_price"] == 105.0
    assert manual["actual_avg_entry"] == "95.00" and manual["current_price"] == "103.50"
    assert bot["_position_detail"]["originating_scenario"]["scenario_id"] == request.scenario_id
    assert manual["_position_detail"]["originating_scenario"] is None
    assert manual["_position_detail"]["operator_thesis"] == "장기 실적 thesis"
    assert manual["_position_review"]["execution_authority"] == "ADVISORY_ONLY"
    # rows = bot lane 과 같은 투영이되, 무거운 trade movie 는 rows 에만 실린다(RD-8.10 중복 제거).
    row = positions["rows"][0]
    assert len(positions["rows"]) == 1
    assert "_trade_timeline" in row and "_trade_timeline" not in bot
    assert {k: v for k, v in row.items() if k != "_trade_timeline"} == bot

    # 웹 데스크가 실제로 읽는 투영(SurfaceReader = /api/surface)에서도 두 lane 이 합쳐지지 않고,
    # 각 lane 상세가 자기 진입가·시나리오·권한을 그대로 보존하는지 확인한다.
    desk = SurfaceReader(output).state()
    desk_lanes = desk["positions"]["lanes"]
    desk_bot = desk_lanes["BOT_SHADOW"]["items"][0]
    desk_manual = desk_lanes["MANUAL_EXTERNAL"]["items"][0]

    assert desk_bot["trade_id"] != desk_manual["trade_id"]
    assert desk_bot["_position_detail"]["actual_avg_entry"] == 100.0
    assert desk_bot["_position_detail"]["current_stop_source"] == "DURABLE_POSITION_CURRENT_STOP"
    assert desk_bot["_position_detail"]["originating_scenario"]["scenario_id"] == request.scenario_id
    assert desk_bot["execution_authority"] == "SHADOW_ONLY"
    assert desk_manual["_position_detail"]["actual_avg_entry"] == "95.00"
    assert desk_manual["_position_detail"]["originating_scenario"] is None
    assert desk_manual["_position_detail"]["operator_thesis"] == "장기 실적 thesis"
    assert desk_manual["_position_detail"]["operator_stop"] == "90"
    assert desk_manual["execution_authority"] == "ADVISORY_ONLY"
    desk_row = desk["positions"]["rows"][0]
    assert len(desk["positions"]["rows"]) == 1
    assert {k: v for k, v in desk_row.items() if k != "_trade_timeline"} == desk_bot
