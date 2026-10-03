from __future__ import annotations

import json
from copy import deepcopy
from dataclasses import replace

import pytest

from stockbot.analysis.company_analysis_store import CompanyAnalysisStore
from stockbot.analysis.company_macro_context import (
    build_company_macro_context,
    read_company_macro_inputs,
)
from stockbot.shared.contracts.company_analysis import (
    CompanyAnalysisContractError,
    parse_company_analysis,
)
from tests.unit.test_macro_economic_reading import _captured
from tests.unit.test_macro_interpretation import _measured_release
from tests.unit.test_sec_research import _dimension_analysis

CUTOFF = "2026-08-12T13:11:00Z"


def _company():
    original = _dimension_analysis()
    return replace(original, pit_cutoff=CUTOFF, evidence=replace(original.evidence, pit_cutoff=CUTOFF))


def _inputs(tmp_path, payroll=1100.):
    store, _, _ = _captured(tmp_path)
    _captured(tmp_path, "NFP", payroll)
    events = store.latest(None, None, as_of_utc=CUTOFF)
    events = [_measured_release(event) for event in events]
    return {"schema": "company_macro_inputs.v1", "pit_cutoff": CUTOFF,
            "status": "READABLE", "source": "macro_releases.sqlite3", "events": events}


@pytest.mark.parametrize(("payroll", "supported"), [(1100., 0), (900., 1), (1000., None)])
def test_official_factors_and_measured_reaction_distinguish_demand_conditions(tmp_path, payroll, supported):
    inputs = _inputs(tmp_path, payroll)
    out = build_company_macro_context(_company(), inputs)
    assert out["status"] == "OBSERVED_INPUTS_CONDITIONAL_REVIEW"
    assert len(out["factors"]) == 2
    assert out["factors"][0]["reaction"]["transmission"]["US2Y"] < 0
    paths = out["conditional_paths"]
    for index, path in enumerate(paths):
        assert path["status"] == ("PARTIAL_SUPPORT" if index == supported else "CONTRADICTED_INPUTS")
    assert out["authority"] == "EXPLANATION_ONLY" and out["trade_weight"] == 0
    assert out["candidate_status"] == "NOT_EVALUATED_STRATEGY_JOIN_REQUIRED"
    assert out["company_inputs"]["verified_quantity_count"] == 1
    assert out["company_inputs"]["exposure_effect_status"].startswith("NOT_EVALUATED")
    assert out["company_document_sha256"] and out["input_sha256"]
    if payroll == 1000.:
        assert out["factors"][1]["economic_reading"]["observation"]["value"] == 0


@pytest.mark.parametrize("change", ["reaction_missing", "future_capture", "different_period", "expired", "bad_expiry"])
def test_missing_late_misaligned_and_expired_conditions_never_support_a_path(tmp_path, change):
    inputs = _inputs(tmp_path)
    cpi = next(event for event in inputs["events"] if event["kind"] == "CPI")
    nfp = next(event for event in inputs["events"] if event["kind"] == "NFP")
    if change == "reaction_missing":
        cpi.pop("reaction_timeline")
    elif change == "future_capture":
        cpi["actual_receipt"]["captured_at_utc"] = "2026-08-12T13:12:00Z"
    elif change == "different_period":
        nfp["data_period"] = "2026-06"
        nfp["actual_receipt"]["values"]["data_period"] = "2026-06"
    else:
        cpi["next_revision_at_utc"] = CUTOFF if change == "expired" else "unknown"
    out = build_company_macro_context(_company(), inputs)
    assert all(path["status"] != "PARTIAL_SUPPORT" for path in out["conditional_paths"])
    if change in {"expired", "bad_expiry"}:
        assert out["conditional_paths"][0]["status"] == "INVALIDATED_OR_UNKNOWN_EXPIRY"
        assert out["factors"][0]["economic_reading"]["status"] == "OBSERVED_FACTOR"


def test_invalid_latest_cannot_silently_fall_back_to_old_official_factor(tmp_path):
    inputs = _inputs(tmp_path)
    cpi = next(event for event in inputs["events"] if event["kind"] == "CPI")
    invalid = deepcopy(cpi)
    invalid.update(event_id="newer-invalid", released_at_utc="2026-08-12T12:35:00Z", actual=None)
    inputs["events"].append(invalid)
    out = build_company_macro_context(_company(), inputs)
    assert [row["kind"] for row in out["factors"]] == ["NFP"]
    assert out["coverage"]["excluded_events"] == 2
    assert any(row["reason"] == "OLDER_FACTOR_SNAPSHOT" for row in out["excluded_events"])
    assert all(path["status"] != "PARTIAL_SUPPORT" for path in out["conditional_paths"])


def test_conflicting_simultaneous_events_are_excluded_without_event_id_tiebreak(tmp_path):
    inputs = _inputs(tmp_path)
    conflicting = deepcopy(inputs["events"][0])
    conflicting["event_id"] = "conflicting-copy"
    inputs["events"].append(conflicting)
    out = build_company_macro_context(_company(), inputs)
    assert out["coverage"]["excluded_reason_counts"]["AMBIGUOUS_FACTOR_CLOCK_OR_INPUT"] == 2
    assert len(out["factors"]) == 1


def test_schedule_only_event_does_not_invalidate_observed_prior_release(tmp_path):
    inputs = _inputs(tmp_path)
    inputs["events"].append({"event_id": "upcoming-cpi", "kind": "CPI", "actual": None,
                             "scheduled_at_utc": "2026-09-12T12:30:00Z"})
    out = build_company_macro_context(_company(), inputs)
    assert len(out["factors"]) == 2
    assert out["conditional_paths"][0]["status"] == "PARTIAL_SUPPORT"
    assert out["coverage"]["excluded_reason_counts"] == {"NO_ACTUAL_SNAPSHOT": 1}


def test_missing_previous_official_series_is_unknown_not_a_failed_inflation_condition(tmp_path):
    inputs = _inputs(tmp_path)
    cpi = next(event for event in inputs["events"] if event["kind"] == "CPI")
    for key in ("actual_previous_current_series", "actual_previous_period"):
        cpi[key] = cpi["actual_receipt"]["values"][key] = None
    out = build_company_macro_context(_company(), inputs)
    path = out["conditional_paths"][0]
    assert path["observed_conditions"]["inflation_pace_lower"] is None
    assert path["status"] == "INSUFFICIENT_INPUTS"


def test_ledger_reads_prior_receipt_without_future_revision_or_database_creation(tmp_path):
    import gc

    store, row, _ = _captured(tmp_path)
    future = dict(row, actual=.1)
    store.capture([future], [{"event_id": row["event_id"], "captured_at_utc": "2026-08-12T14:00:00Z",
                             "source_type": "FACT", "raw_sha256": "b" * 64}])
    path = tmp_path / "macro_releases.sqlite3"
    names_before = {file.name for file in tmp_path.iterdir()}
    before = {file.name: file.read_bytes() for file in tmp_path.iterdir() if file.is_file() and file.suffix != ".sqlite3-shm"}
    inputs = read_company_macro_inputs(path, as_of=CUTOFF)
    assert inputs["events"][0]["actual"] == .2
    assert inputs["events"][0]["actual_receipt"]["raw_sha256"] == "a" * 64
    gc.collect()  # A released writer must not checkpoint later during a read-only consumer.
    # SQLite WAL readers use shared-memory read marks; that is not a data/schema write.
    assert names_before == {file.name for file in tmp_path.iterdir()}
    assert before == {file.name: file.read_bytes() for file in tmp_path.iterdir() if file.is_file() and file.suffix != ".sqlite3-shm"}
    absent = tmp_path / "absent" / "macro_releases.sqlite3"
    assert read_company_macro_inputs(absent, as_of=CUTOFF)["reason"] == "MACRO_LEDGER_MISSING"
    assert not absent.parent.exists()


def test_corrupt_and_mismatched_inputs_stay_not_ready(tmp_path):
    path = tmp_path / "macro_releases.sqlite3"
    path.write_bytes(b"invalid sqlite")
    assert read_company_macro_inputs(path, as_of=CUTOFF)["status"] == "BROKEN"
    assert read_company_macro_inputs(path, as_of="naive")["reason"] == "INVALID_ANALYSIS_CUTOFF"
    inputs = {"schema": "company_macro_inputs.v1", "status": "READABLE", "pit_cutoff": "2026-08-12T13:12:00Z", "events": []}
    assert build_company_macro_context(_company(), inputs)["status"] == "NOT_READY"


@pytest.mark.parametrize("field", ["period_start", "period_end", "period_kind"])
def test_missing_stored_xbrl_period_is_a_reported_contract_failure_not_a_usable_fact(tmp_path, monkeypatch, field):
    raw = _company().to_dict()
    del raw["us_research"]["components"][0]["records"][0]["xbrl_evidence"][field]
    with pytest.raises(CompanyAnalysisContractError, match="US research source evidence is invalid"):
        parse_company_analysis(raw)
    store = CompanyAnalysisStore(tmp_path / "observe")
    monkeypatch.setattr(store, "texts", lambda market: [("FIX", json.dumps(raw))])
    catalog = store.load_all(("US",))
    assert not catalog.analyses
    assert catalog.errors[0][0] == "US_FIX" and "XBRL reporting period" in catalog.errors[0][1]


def _retained_inputs(state, *, as_of=CUTOFF):
    """Persist real fixture collector reactions, then use the actual ledger fold."""
    from stockbot.market_data.macro_release_store import MacroReleaseStore

    supplied = _inputs(state)
    store = MacroReleaseStore(state / "macro_releases.sqlite3")
    for event in supplied["events"]:
        store.capture([{"event_id": event["event_id"], **{key: deepcopy(value)
            for key, value in event.items() if key.startswith("reaction")}}],
            [{"event_id": event["event_id"], "captured_at_utc": "2026-08-12T13:10:00Z",
              "source_type": "REACTION", "raw_sha256": "b" * 64}])
    return read_company_macro_inputs(store.path, as_of=as_of)
