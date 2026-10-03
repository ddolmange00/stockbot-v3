from __future__ import annotations

import hashlib
import json
from dataclasses import replace

import pytest

from stockbot.analysis.analyze_symbol_jobs import CandidateAnalysisPin
from stockbot.analysis.build_instrument_workspace import build_instrument_workspace_section
from stockbot.analysis.daily_analysis_basis import completed_daily_series
from stockbot.shared.contracts.company_analysis import CandidateAnalysisSource, MarketSnapshot


def _analysis() -> dict:
    return {
        "symbol": "005930",
        "market": "KR",
        "analysis_id": "analysis-1",
        "revision": "analysis.rev1",
        "evidence_set_id": "evidence-1",
        "quick": {
            "pit_cutoff": "2026-07-30T01:00:00+00:00",
            "market_snapshot": {"bar_revision": "bars_111111111111111111111111"},
        },
    }


def _candidate(*, bar_revision: str = "bars_111111111111111111111111") -> dict:
    return {
        "symbol": "005930",
        "candidate_id": "scan-1:005930",
        "scan_run_id": "scan-1",
        "scan_price_as_of": "2026-07-30T00:59:00+00:00",
        "bar_revision": bar_revision,
    }


def _completed_input_fixture():
    from tests.unit.test_daily_analysis_basis import source
    raw = source("KR", "2026-07-30T01:00:00Z", ["2026-07-28", "2026-07-29", "2026-07-30"])
    child, basis = completed_daily_series(raw)
    pin = CandidateAnalysisPin(candidate_id="scan-1:005930", scan_run_id="scan-1",
        candidate_pit_cutoff=raw.as_of, bar_revision=raw.bar_set_id,
        current_price=100, current_price_asof=raw.as_of)
    document = json.dumps(pin.to_dict(), sort_keys=True, ensure_ascii=False, separators=(",", ":"))
    receipt = CandidateAnalysisSource(candidate_id=pin.candidate_id, scan_run_id=pin.scan_run_id,
        candidate_pit_cutoff=pin.candidate_pit_cutoff,
        input_revision="candidate_pin_" + hashlib.sha256(document.encode()).hexdigest()[:24],
        schema_version="candidate_analysis_source.v2", input_document=document)
    snapshot = MarketSnapshot(price=100, price_as_of=pin.current_price_asof,
        bar_revision=child.bar_set_id, daily_basis=basis, candidate_source=receipt)
    analysis = _analysis()
    analysis["quick"]["market_snapshot"] = snapshot.to_dict()
    candidate = _candidate(bar_revision=raw.bar_set_id)
    candidate["scan_price_as_of"] = pin.candidate_pit_cutoff
    return analysis, candidate, raw, child, receipt


def _completed_workspace(analysis, candidate, raw, child, *, archive=None, scenarios=(), positions=()):
    return build_instrument_workspace_section(
        analysis_items=[analysis], chart_items=[{"symbol": bar.symbol, "market": bar.market,
            "bar_set_id": bar.bar_set_id} for bar in (raw, child)],
        chart_series=(raw, child) if archive is None else archive,
        candidate_rows=[candidate] if candidate is not None else [], watchlist_rows=[],
        scenario_rows=scenarios, position_rows=positions)


def test_preserved_candidate_input_links_verified_archive_without_repinning_scenario():
    analysis, candidate, raw, child, receipt = _completed_input_fixture()
    scenario = _scenario()
    scenario["bar_revision"] = raw.bar_set_id
    section = _completed_workspace(analysis, candidate, raw, child, scenarios=[scenario])
    workspace = section["items"][0]
    assert workspace["chart_ref"] == {"bar_set_id": child.bar_set_id}
    assert workspace["candidate_ref"] is None and workspace["scenario_refs"] == []
    reference = workspace["candidate_input_ref"]
    assert reference["input_revision"] == receipt.input_revision
    assert reference["archive_membership"] == "VERIFIED"
    assert reference["display_candidate_status"] == "MATCHED_ORIGIN_IDENTITY"
    assert reference["source_bar_revision"] == raw.bar_set_id
    assert reference["analysis_bar_revision"] == child.bar_set_id
    assert {row["code"] for row in section["warnings"]} == {"CANDIDATE_NOT_PINNED", "SCENARIO_FROM_EARLIER_BARS"}
    absent = _completed_workspace(analysis, None, raw, child)["items"][0]
    assert absent["candidate_input_ref"]["display_candidate_status"] == "NOT_PRESENT"
    assert absent["candidate_ref"] is None


@pytest.mark.parametrize("fault", ["missing", "altered_raw", "altered_child", "duplicate"])
def test_index_or_poisoned_archive_cannot_prove_completed_candidate_input(fault):
    analysis, candidate, raw, child, _ = _completed_input_fixture()
    # Keep the claimed immutable id while altering a valid OHLCV body, to
    # catch identity-only matching rather than merely a schema parse failure.
    changed = replace(raw.bars[0], volume=raw.bars[0].volume + 100)
    archive = {"missing": (), "altered_raw": (replace(raw, bars=(changed, *raw.bars[1:])), child),
        "altered_child": (raw, replace(child, bars=(changed, *child.bars[1:]))),
        "duplicate": (raw, child, child)}[fault]
    section = _completed_workspace(analysis, candidate, raw, child, archive=archive)
    assert "candidate_input_ref" not in section["items"][0]
    assert section["items"][0]["candidate_ref"] is None
    codes = {row["code"] for row in [*section["errors"], *section["warnings"]]}
    assert ("CANDIDATE_INPUT_NOT_READY" if fault in {"missing", "duplicate"}
            else "CANDIDATE_INPUT_LINEAGE_INVALID") in codes


def test_source_receipt_stops_same_bar_from_linking_another_scan_candidate():
    analysis, candidate, raw, child, _ = _completed_input_fixture()
    candidate.update(candidate_id="another-scan:005930", scan_run_id="another-scan", bar_revision=child.bar_set_id)
    workspace = _completed_workspace(analysis, candidate, raw, child)["items"][0]
    assert workspace["candidate_ref"] is None
    assert workspace["candidate_input_ref"]["display_candidate_status"] == "NOT_PRESENT"


def test_legacy_hash_only_source_roundtrip_does_not_invent_original_input():
    analysis, candidate, raw, child, receipt = _completed_input_fixture()
    old = CandidateAnalysisSource(candidate_id=receipt.candidate_id, scan_run_id=receipt.scan_run_id,
        candidate_pit_cutoff=receipt.candidate_pit_cutoff, input_revision=receipt.input_revision)
    assert "input_document" not in old.to_dict()
    assert CandidateAnalysisSource.from_dict(old.to_dict()).to_dict() == old.to_dict()
    analysis["quick"]["market_snapshot"]["candidate_source"] = old.to_dict()
    section = _completed_workspace(analysis, candidate, raw, child)
    assert "candidate_input_ref" not in section["items"][0]
    assert "CANDIDATE_INPUT_NOT_PRESERVED" in {row["code"] for row in section["warnings"]}


def test_calendar_unknown_source_stays_not_ready_and_does_not_link_raw_candidate():
    analysis, candidate, raw, child, receipt = _completed_input_fixture()
    def missing(_market, _day):
        raise ValueError("calendar date not covered")
    unavailable, basis = completed_daily_series(raw, resolve_session=missing, calendar_revision="fixture:missing")
    assert unavailable is None
    analysis["quick"]["market_snapshot"] = MarketSnapshot(price=100, price_as_of=raw.as_of,
        bar_revision=raw.bar_set_id, daily_basis=basis, candidate_source=receipt).to_dict()
    section = _completed_workspace(analysis, candidate, raw, child)
    assert "candidate_input_ref" not in section["items"][0]
    assert section["items"][0]["candidate_ref"] is None
    assert "CANDIDATE_INPUT_NOT_READY" in {row["code"] for row in section["warnings"]}
    assert "CANDIDATE_INPUT_LINEAGE_INVALID" not in {row["code"] for row in section["errors"]}


@pytest.mark.parametrize("field", ["current_price", "market_cap_krw", "supply_snapshot"])
def test_changed_preserved_input_without_new_fingerprint_is_rejected(field):
    _, _, _, _, receipt = _completed_input_fixture()
    document = json.loads(receipt.input_document)
    document[field] = 1
    altered = json.dumps(document, sort_keys=True, ensure_ascii=False, separators=(",", ":"))
    with pytest.raises(ValueError, match="fingerprint mismatch"):
        replace(receipt, input_document=altered)


def _scenario(
    *,
    evidence_set_id: str = "evidence-1",
    scenario_revision: str = "scenario.rev1",
    created_at: str | None = None,
) -> dict:
    row = {
        "request_id": "evaluation-1",
        "symbol": "005930",
        "candidate_id": "scan-1:005930",
        "scan_run_id": "scan-1",
        "analysis_id": "analysis-1",
        "analysis_revision": "analysis.rev1",
        "evidence_set_id": evidence_set_id,
        "scenario_id": "scenario-1",
        "scenario_revision": scenario_revision,
        "trading_scenario_view_id": "scenario-view-1",
        "bar_revision": "bars_111111111111111111111111",
        "state": "WATCHING",
    }
    if created_at is not None:
        row["created_at"] = created_at
    return row


def _position(*, scenario_revision: str = "scenario.rev1") -> dict:
    return {
        "symbol": "005930",
        "trade_id": "trade-1",
        "originating_scenario_id": "scenario-1",
        "originating_scenario_revision": scenario_revision,
        "bar_revision": "bars_111111111111111111111111",
        "_position_lane": "BOT_SHADOW",
    }


def test_workspace_assembles_only_exact_identity_references() -> None:
    section = build_instrument_workspace_section(
        analysis_items=[_analysis()],
        chart_items=[{
            "symbol": "005930", "market": "KR",
            "bar_set_id": "bars_111111111111111111111111",
        }],
        candidate_rows=[_candidate()],
        watchlist_rows=[{"symbol": "005930", "active": True, "registered_at": "2026-07-30"}],
        scenario_rows=[_scenario()],
        position_rows=[_position()],
    )

    assert section["status"] == "VALID"
    (workspace,) = section["items"]
    assert workspace["analysis_ref"] == {
        "analysis_id": "analysis-1",
        "analysis_revision": "analysis.rev1",
        "evidence_set_id": "evidence-1",
    }
    assert workspace["chart_ref"]["bar_set_id"] == "bars_111111111111111111111111"
    assert workspace["candidate_ref"]["candidate_id"] == "scan-1:005930"
    assert workspace["watchlist_ref"]["active"] is True
    assert workspace["scenario_refs"][0]["scenario_revision"] == "scenario.rev1"
    assert workspace["scenario_refs"][0]["trading_scenario_view_id"] == "scenario-view-1"
    assert workspace["position_refs"][0]["position_id"] == "trade-1"


def test_workspace_keeps_watchlist_registration_identity_references() -> None:
    registration = {
        "source_context": "DISCOVER",
        "symbol": "005930",
        "market": "KR",
        "candidate_id": "scan-1:005930",
        "scan_run_id": "scan-1",
        "bar_revision": "bars_111111111111111111111111",
        "analysis_id": "analysis-1",
        "analysis_revision": "analysis.rev1",
        "evidence_set_id": "evidence-1",
    }
    section = build_instrument_workspace_section(
        analysis_items=[_analysis()],
        chart_items=[],
        candidate_rows=[_candidate()],
        watchlist_rows=[{
            "symbol": "005930",
            "active": True,
            "registered_at": "2026-07-30",
            "registration_provenance": registration,
        }],
        scenario_rows=[],
        position_rows=[],
    )

    assert section["items"][0]["watchlist_ref"]["registration_provenance"] == registration


def test_workspace_rejects_same_symbol_revision_mismatches_instead_of_guessing() -> None:
    section = build_instrument_workspace_section(
        analysis_items=[_analysis()],
        chart_items=[],
        candidate_rows=[_candidate(bar_revision="bars_222222222222222222222222")],
        watchlist_rows=[],
        scenario_rows=[_scenario(evidence_set_id="evidence-other")],
        position_rows=[_position(scenario_revision="scenario.other")],
    )

    assert section["status"] == "PARTIAL"
    (workspace,) = section["items"]
    assert workspace["chart_ref"] is None
    assert workspace["candidate_ref"] is None
    assert workspace["scenario_refs"] == []
    assert workspace["position_refs"] == []
    codes = {item["code"] for item in section["errors"]}
    assert codes == {
        "CHART_REVISION_MISSING",
        "SCENARIO_EVIDENCE_MISMATCH",
        "POSITION_SCENARIO_MISMATCH",
    }
    assert section["warnings"] == [{
        "symbol": "005930",
        "code": "CANDIDATE_NOT_PINNED",
        "detail": "latest candidate does not pin analysis bar bars_111111111111111111111111",
    }]


def test_newer_manual_analysis_does_not_mark_an_old_candidate_as_corruption() -> None:
    section = build_instrument_workspace_section(
        analysis_items=[_analysis()],
        chart_items=[{
            "symbol": "005930", "market": "KR",
            "bar_set_id": "bars_111111111111111111111111",
        }],
        candidate_rows=[_candidate(bar_revision="bars_222222222222222222222222")],
        watchlist_rows=[], scenario_rows=[], position_rows=[],
    )

    assert section["status"] == "VALID"
    assert section["errors"] == []
    assert section["items"][0]["candidate_ref"] is None
    assert section["warnings"][0]["code"] == "CANDIDATE_NOT_PINNED"


def test_duplicate_exact_revision_candidates_remain_a_real_integrity_error() -> None:
    section = build_instrument_workspace_section(
        analysis_items=[_analysis()], chart_items=[],
        candidate_rows=[_candidate(), _candidate()],
        watchlist_rows=[], scenario_rows=[], position_rows=[],
    )

    assert section["status"] == "PARTIAL"
    assert {item["code"] for item in section["errors"]} == {
        "CHART_REVISION_MISSING", "CANDIDATE_REVISION_AMBIGUOUS",
    }
    assert section["warnings"] == []


def test_manual_external_position_is_kept_as_unlinked_overlay_not_bot_lineage() -> None:
    manual = {
        "symbol": "005930",
        "position_id": "toss-1",
        "_position_lane": "MANUAL_EXTERNAL",
        "actual_avg_entry": 71000.0,
    }
    section = build_instrument_workspace_section(
        analysis_items=[_analysis()],
        chart_items=[],
        candidate_rows=[],
        watchlist_rows=[],
        scenario_rows=[],
        position_rows=[manual],
    )

    (workspace,) = section["items"]
    assert workspace["position_refs"] == [{
        "position_id": "toss-1",
        "lane": "MANUAL_EXTERNAL",
        "link_status": "EXTERNAL_UNLINKED",
        "originating_scenario_id": None,
        "originating_scenario_revision": None,
        "bar_revision": None,
    }]


def test_workspace_keeps_research_when_market_snapshot_is_unsupported() -> None:
    analysis = _analysis()
    analysis["quick"]["market_snapshot"] = None

    section = build_instrument_workspace_section(
        analysis_items=[analysis], chart_items=[], candidate_rows=[], watchlist_rows=[],
        scenario_rows=[], position_rows=[],
    )

    assert section["status"] == "VALID"
    (workspace,) = section["items"]
    assert workspace["analysis_ref"]["analysis_id"] == "analysis-1"
    assert workspace["chart_ref"] is None


def test_scenario_from_an_earlier_scan_of_the_same_symbol_is_temporal_not_broken() -> None:
    """스캔은 회차마다 새 candidate_id 를 발급한다 — 어제 스캔을 pin 한 시나리오는 정상 공존이다."""
    scenario = _scenario()
    scenario["candidate_id"] = "scan-other:005930"
    section = build_instrument_workspace_section(
        analysis_items=[_analysis()],
        chart_items=[{
            "symbol": "005930", "market": "KR",
            "bar_set_id": "bars_111111111111111111111111",
        }],
        candidate_rows=[_candidate()],
        watchlist_rows=[], scenario_rows=[scenario], position_rows=[],
    )

    (workspace,) = section["items"]
    assert section["errors"] == []
    assert section["status"] == "VALID"
    assert workspace["scenario_refs"] == []  # no-fallback 계약 불변 — 등급만 바뀐다
    assert [item["code"] for item in section["warnings"]] == ["SCENARIO_FROM_EARLIER_SCAN"]


def test_workspace_rejects_scenario_pinning_another_symbols_candidate() -> None:
    scenario = _scenario()
    scenario["candidate_id"] = "scan-1:000660"
    section = build_instrument_workspace_section(
        analysis_items=[_analysis()], chart_items=[], candidate_rows=[_candidate()],
        watchlist_rows=[], scenario_rows=[scenario], position_rows=[],
    )

    (workspace,) = section["items"]
    assert workspace["scenario_refs"] == []
    assert "SCENARIO_CANDIDATE_MISMATCH" in {item["code"] for item in section["errors"]}
    assert section["warnings"] == []


def test_workspace_rejects_scenario_whose_candidate_id_has_no_scan_lineage() -> None:
    scenario = _scenario()
    scenario["candidate_id"] = "candidate-1"
    section = build_instrument_workspace_section(
        analysis_items=[_analysis()], chart_items=[], candidate_rows=[_candidate()],
        watchlist_rows=[], scenario_rows=[scenario], position_rows=[],
    )

    assert "SCENARIO_CANDIDATE_MISMATCH" in {item["code"] for item in section["errors"]}
    assert section["warnings"] == []


def test_scenario_written_before_a_reanalysis_is_temporal_not_broken() -> None:
    section = build_instrument_workspace_section(
        analysis_items=[_analysis()],
        chart_items=[{
            "symbol": "005930", "market": "KR",
            "bar_set_id": "bars_111111111111111111111111",
        }],
        candidate_rows=[_candidate()],
        watchlist_rows=[],
        scenario_rows=[_scenario(
            evidence_set_id="evidence-older", created_at="2026-07-29T04:00:00+00:00",
        )],
        position_rows=[],
    )

    assert section["errors"] == []
    assert section["status"] == "VALID"
    assert section["items"][0]["scenario_refs"] == []
    assert [item["code"] for item in section["warnings"]] == ["SCENARIO_FROM_EARLIER_ANALYSIS"]


def test_scenario_pinning_evidence_newer_than_the_analysis_stays_an_error() -> None:
    """분석보다 **뒤에** 만들어졌는데 신원이 다르면 시간 공존이 아니라 실제 계보 손상이다."""
    section = build_instrument_workspace_section(
        analysis_items=[_analysis()],
        chart_items=[{
            "symbol": "005930", "market": "KR",
            "bar_set_id": "bars_111111111111111111111111",
        }],
        candidate_rows=[_candidate()],
        watchlist_rows=[],
        scenario_rows=[_scenario(
            evidence_set_id="evidence-newer", created_at="2026-07-30T02:00:00+00:00",
        )],
        position_rows=[],
    )

    assert [item["code"] for item in section["errors"]] == ["SCENARIO_EVIDENCE_MISMATCH"]
    assert section["warnings"] == []


def test_scenario_analysis_revision_drift_follows_the_same_temporal_rule() -> None:
    earlier = _scenario(created_at="2026-07-29T04:00:00+00:00")
    earlier["analysis_id"] = "analysis-0"
    later = _scenario(created_at="2026-07-30T02:00:00+00:00")
    later["analysis_id"] = "analysis-2"

    warned = build_instrument_workspace_section(
        analysis_items=[_analysis()],
        chart_items=[{
            "symbol": "005930", "market": "KR",
            "bar_set_id": "bars_111111111111111111111111",
        }],
        candidate_rows=[_candidate()], watchlist_rows=[],
        scenario_rows=[earlier], position_rows=[],
    )
    errored = build_instrument_workspace_section(
        analysis_items=[_analysis()],
        chart_items=[{
            "symbol": "005930", "market": "KR",
            "bar_set_id": "bars_111111111111111111111111",
        }],
        candidate_rows=[_candidate()], watchlist_rows=[],
        scenario_rows=[later], position_rows=[],
    )

    assert warned["errors"] == []
    assert [item["code"] for item in warned["warnings"]] == ["SCENARIO_FROM_EARLIER_ANALYSIS"]
    assert [item["code"] for item in errored["errors"]] == ["SCENARIO_ANALYSIS_MISMATCH"]


def test_scenario_pinning_the_analysis_before_its_technicals_refill_is_a_warning() -> None:
    """The refill keeps evidence and pit_cutoff, so a later scenario is not provably 'earlier'
    by time — the revision mark says it pins the same analysis before the technicals were added."""
    refilled = {**_analysis(), "analysis_id": "analysis-2", "revision": "analysis.rev1+technicals_refill.v1"}
    other = {**_analysis(), "analysis_id": "analysis-2", "revision": "analysis.rev2"}
    chart = [{"symbol": "005930", "market": "KR", "bar_set_id": "bars_111111111111111111111111"}]
    scenario = _scenario(created_at="2026-07-30T02:00:00+00:00")

    warned = build_instrument_workspace_section(
        analysis_items=[refilled], chart_items=chart, candidate_rows=[_candidate()],
        watchlist_rows=[], scenario_rows=[scenario], position_rows=[],
    )
    errored = build_instrument_workspace_section(
        analysis_items=[other], chart_items=chart, candidate_rows=[_candidate()],
        watchlist_rows=[], scenario_rows=[scenario], position_rows=[],
    )

    assert warned["errors"] == []
    assert [item["code"] for item in warned["warnings"]] == ["SCENARIO_FROM_PRE_REFILL_ANALYSIS"]
    assert warned["items"][0]["scenario_refs"] == []  # still no link (no-fallback)
    assert [item["code"] for item in errored["errors"]] == ["SCENARIO_ANALYSIS_MISMATCH"]


def test_bar_revision_drift_across_rescans_is_a_warning_not_corruption() -> None:
    """2026-09-08 실측 755건: 장중 재스캔이 봉 캐시를 갱신하면 bar_revision 이 바뀐다 — 시간 공존."""
    scenario = _scenario()
    scenario["bar_revision"] = "bars.rev-earlier"
    section = build_instrument_workspace_section(
        analysis_items=[_analysis()],
        chart_items=[{
            "symbol": "005930", "market": "KR",
            "bar_set_id": "bars_111111111111111111111111",
        }],
        candidate_rows=[_candidate()],
        watchlist_rows=[], scenario_rows=[scenario], position_rows=[],
    )
    (workspace,) = section["items"]
    assert section["errors"] == [] and section["status"] == "VALID"
    assert workspace["scenario_refs"] == []          # no-fallback 계약 불변 — 등급만 바뀐다
    assert "SCENARIO_FROM_EARLIER_BARS" in {item["code"] for item in section["warnings"]}
