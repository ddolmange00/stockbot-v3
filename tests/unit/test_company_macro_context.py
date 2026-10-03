from __future__ import annotations

import json
from copy import deepcopy
from dataclasses import replace

import pytest
from starlette.testclient import TestClient

from stockbot.analysis.company_analysis_store import CompanyAnalysisStore
from stockbot.analysis.company_decision_packet import build_company_decision_packet
from stockbot.analysis.company_macro_context import (
    build_company_macro_context,
    read_company_macro_inputs,
)
from stockbot.analysis.company_research_advisor import (
    _fit_fact_budget,
    _json_bytes,
    _tighten_optional_section,
    build_company_research_facts,
    cached_company_macro_review,
    generate_company_research_advice,
)
from stockbot.shared.contracts.company_analysis import (
    CompanyAnalysisContractError,
    parse_company_analysis,
)
from stockbot.surface.dashboard.app import _company_research_context, create_app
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


@pytest.mark.parametrize("tamper", [None, "company", "factor", "condition", "input"])
def test_research_packet_pins_macro_inputs_company_proof_and_conditions(tmp_path, tamper):
    analysis = _company()
    context = {"macro_inputs": _inputs(tmp_path)}
    facts = build_company_research_facts(analysis, context=context)
    macro = facts["company_macro_context"]
    assert _tighten_optional_section("company_macro_context", macro) == macro
    if tamper == "company":
        macro["company_document_sha256"] = "c" * 64
    elif tamper == "factor":
        macro["factors"][0]["economic_reading"]["observation"]["value"] = 0
    elif tamper == "condition":
        macro["conditional_paths"][0]["status"] = "CONFIRMED"
    elif tamper == "input":
        context["macro_inputs"]["events"][0]["actual"] = 0
    if tamper is not None:
        with pytest.raises(ValueError, match="PIT macro inputs"):
            build_company_decision_packet(analysis, context=context, company_facts=facts)
    else:
        packet = build_company_decision_packet(analysis, context=context, company_facts=facts)
        receipt = next(row for row in packet["coverage_receipt"]["sections"] if row["section"] == "company_macro_context")
        assert receipt["source_count"] == receipt["included_count"] == 2
        assert packet["company_facts"]["company_macro_context"] == macro


def test_dashboard_context_reads_macro_only_with_explicit_company_cutoff(tmp_path):
    _captured(tmp_path)
    assert "macro_inputs" not in _company_research_context({}, "FIX", "US")
    context = _company_research_context({}, "FIX", "US", macro_state_dir=tmp_path, macro_analysis_cutoff=CUTOFF)
    assert context["macro_inputs"]["pit_cutoff"] == CUTOFF
    assert context["macro_inputs"]["events"][0]["kind"] == "CPI"


def test_whole_macro_omission_keeps_input_and_company_pins_and_original_coverage(tmp_path):
    company = _company()
    context = {"macro_inputs": _inputs(tmp_path)}
    facts = build_company_research_facts(company, context=context)
    original = facts["company_macro_context"]
    target = _json_bytes(facts) - _json_bytes(original) + 2000
    fitted = _fit_fact_budget(facts, target_bytes=target, phase="macro_proof_budget")
    omitted = fitted["company_macro_context"]
    assert omitted["status"] == "OMITTED_PROMPT_BUDGET"
    assert omitted["input_sha256"] == original["input_sha256"]
    assert omitted["coverage"] == original["coverage"]
    packet = build_company_decision_packet(company, context=context, company_facts=fitted)
    assert packet["macro_review"] == build_company_macro_context(company, context["macro_inputs"])
    receipt = next(row for row in packet["coverage_receipt"]["sections"] if row["section"] == "company_macro_context")
    assert receipt["source_count"] == receipt["omitted_count"] == 2 and receipt["included_count"] == 0
    omitted["source_block_sha256"] = "bad"
    with pytest.raises(ValueError, match="omitted macro receipt"):
        build_company_decision_packet(company, context=context, company_facts=fitted)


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


def test_company_research_route_reads_ledger_and_returns_exact_backend_review_without_execution(tmp_path):
    state = tmp_path / "state"
    state.mkdir()
    _captured(state)
    _captured(state, "NFP", 1100.)
    observe = tmp_path / "observe"
    analysis = _company()
    CompanyAnalysisStore(observe).save(analysis)
    seen = {}

    def research(received, **kwargs):
        seen.update(kwargs)
        return {"source_analysis_id": received.analysis_id, "execution_authority": "RESEARCH_ONLY"}, False

    with TestClient(create_app(state, tmp_path / "ledger", observe_dir=observe,
                              surface_snapshot_path=tmp_path / "no_surface.json",
                              knowledge_root=tmp_path / "knowledge", company_research_fn=research)) as client:
        response = client.post("/api/stock/research", json={"symbol": "FIX", "market": "US"})
    assert response.status_code == 200
    body = response.json()
    review = body["macro_review"]
    assert body["execution_authority"] == "RESEARCH_ONLY"
    assert review == seen["decision_packet"]["macro_review"] == body["advice"]["macro_review"]
    assert review["analysis_id"] == analysis.analysis_id and review["pit_cutoff"] == CUTOFF
    assert review["candidate_status"] == "NOT_EVALUATED_STRATEGY_JOIN_REQUIRED"
    assert all(path["status"] != "PARTIAL_SUPPORT" for path in review["conditional_paths"])
    assert len(review["factors"]) == 2


def _research_output(_model, facts):
    from stockbot.analysis.company_research_advisor import _subject_anchor
    from tests.unit.test_company_research_advisor import _valid_output

    output = _valid_output()
    output["headline"] = _subject_anchor(facts) + " 지표의 원 입력과 반대 조건을 확인한다."
    output["filing_read"] = []
    output["executive_summary"] = ["공식 수집 지표와 기록된 시장 반응을 대조했다."]
    return output


def test_research_caches_full_backend_review_and_invalidates_when_macro_inputs_change(tmp_path):
    analysis = _company()
    first_context = {"macro_inputs": _inputs(tmp_path / "first-inputs", 1100.)}
    second_context = {"macro_inputs": _inputs(tmp_path / "second-inputs", 900.)}
    calls = []

    def generate(model, facts):
        calls.append(deepcopy(facts))
        return _research_output(model, facts)

    common = {"state_dir": tmp_path / "state", "knowledge_root": tmp_path / "knowledge",
              "generate_fn": generate}
    first, used = generate_company_research_advice(analysis, context=first_context, **common)
    repeat, reused = generate_company_research_advice(analysis, context=first_context, **common)
    second, updated = generate_company_research_advice(analysis, context=second_context, **common)
    assert (used, reused, updated) == (False, True, False)
    assert len(calls) == 2
    assert repeat == first
    assert first["research_basis_fingerprint"] != second["research_basis_fingerprint"]
    assert first["macro_review"] == build_company_macro_context(analysis, first_context["macro_inputs"])
    assert second["macro_review"] == build_company_macro_context(analysis, second_context["macro_inputs"])
    assert cached_company_macro_review(first) == (first["macro_review"], "CAPTURED_RESEARCH_INPUT")
    assert cached_company_macro_review(second) == (second["macro_review"], "CAPTURED_RESEARCH_INPUT")
    assert first["execution_authority"] == "RESEARCH_ONLY" and first["order_calls"] == 0
    from stockbot.analysis.analysis_artifact_history import captured_artifact_history

    captured = [json.loads(row["document"]) for row in captured_artifact_history(
        common["state_dir"], "US", analysis.identity.symbol, kind="COMPANY_RESEARCH")]
    assert len(captured) == 2
    assert {row["research_basis_fingerprint"] for row in captured} == {
        first["research_basis_fingerprint"], second["research_basis_fingerprint"],
    }
    assert {row["macro_review"]["input_sha256"] for row in captured} == {
        first["macro_review"]["input_sha256"], second["macro_review"]["input_sha256"],
    }
    assert all(cached_company_macro_review(row)[1] == "CAPTURED_RESEARCH_INPUT" for row in captured)


def test_cached_get_and_cached_post_keep_original_macro_and_packet_after_quote_change(tmp_path, monkeypatch):
    from stockbot.analysis import company_research_advisor as adviser
    from stockbot.surface.dashboard import app as dashboard

    analysis = _company()
    observe, state = tmp_path / "observe", tmp_path / "state"
    CompanyAnalysisStore(observe).save(analysis)
    context = {"macro_inputs": _retained_inputs(state),
               "price_receipt": {"value": "100", "as_of": CUTOFF, "stale": False}}
    monkeypatch.setattr(dashboard, "_company_research_context", lambda *_args, **_kwargs: deepcopy(context))
    calls = []

    def generate(model, facts):
        calls.append(deepcopy(facts))
        return _research_output(model, facts)

    monkeypatch.setattr(adviser, "_default_generate", generate)
    with TestClient(create_app(state, tmp_path / "ledger", observe_dir=observe,
                              surface_snapshot_path=tmp_path / "no_surface.json",
                              knowledge_root=tmp_path / "knowledge")) as client:
        first_response = client.post("/api/stock/research", json={"symbol": "FIX", "market": "US"})
        assert first_response.status_code == 200, first_response.text
        first = first_response.json()
        context["price_receipt"]["value"] = "101"
        cached_response = client.post("/api/stock/research", json={"symbol": "FIX", "market": "US"})
        assert cached_response.status_code == 200, cached_response.text
        second = cached_response.json()
        get_response = client.get("/api/stock/research/cached?symbol=FIX&market=US")
        assert get_response.status_code == 200
        stored = get_response.json()
    assert first["cached"] is False and second["cached"] is True
    assert len(calls) == 1
    assert first["decision_packet_is_current"] is True
    assert second["decision_packet_is_current"] is False
    assert second["decision_packet_id"] == first["decision_packet_id"] == stored["decision_packet_id"]
    assert second["current_decision_packet_id"] != second["decision_packet_id"]
    assert second["advice"]["decision_packet_id"] == second["decision_packet_id"]
    assert first["macro_review"] == second["macro_review"] == stored["macro_review"]
    assert stored["advice"]["macro_review"] == stored["macro_review"]
    assert stored["macro_review_status"] == "CAPTURED_RESEARCH_INPUT"
    assert "fact_sheet" not in stored["advice"]


@pytest.mark.parametrize("damage", ["hash", "basis", "source", "authority", "nan", "no_receipt", "facts",
                                    "input_document", "input_receipt", "publication_requirement"])
def test_corrupt_cached_macro_is_not_displayed_as_an_observation(tmp_path, damage):
    from stockbot.analysis.company_research_advisor import _content_sha256
    from stockbot.shared.paths import company_research_advice_path
    from stockbot.shared.utils.atomic_json import write_json

    analysis = _company()
    state, observe = tmp_path / "state", tmp_path / "observe"
    CompanyAnalysisStore(observe).save(analysis)
    advice, _used = generate_company_research_advice(analysis,
        context={"macro_inputs": _inputs(tmp_path / "inputs")}, state_dir=state,
        knowledge_root=tmp_path / "knowledge", generate_fn=_research_output)
    if damage == "hash":
        advice["macro_review"]["status"] = "fabricated"
    elif damage == "basis":
        advice["research_basis_fingerprint"] = "wrong"
    elif damage == "source":
        advice["source_analysis_revision"] = "different"
    elif damage == "authority":
        advice["macro_review"]["trade_weight"] = True
        receipt = advice["research_basis_receipt"]
        receipt["macro_review_sha256"] = _content_sha256(advice["macro_review"])
        advice["research_basis_fingerprint"] = _content_sha256(receipt)
    elif damage == "nan":
        advice["macro_review"]["invalid_value"] = float("nan")
    elif damage == "facts":
        advice["fact_sheet"]["identity"]["name"] = "corrupt-company-facts"
    elif damage == "input_document":
        advice["macro_input_receipt"]["input_document"]["events"][0]["actual"] = 0
    elif damage == "input_receipt":
        advice["macro_input_receipt"]["input_document_sha256"] = "f" * 64
    elif damage == "publication_requirement":
        advice["macro_publication_source_requirement"] = {"status": "PUBLISHED"}
    else:
        del advice["research_basis_receipt"]
    assert cached_company_macro_review(advice)[0] is None
    path = company_research_advice_path(state, "US", "FIX")
    if damage == "nan":
        path.write_text(json.dumps(advice), encoding="utf-8")
    else:
        write_json(path, advice)
    original = path.read_bytes()
    with TestClient(create_app(state, tmp_path / "ledger", observe_dir=observe,
                              surface_snapshot_path=tmp_path / "no_surface.json")) as client:
        response = client.get("/api/stock/research/cached?symbol=FIX&market=US")
    assert response.status_code == 200
    body = response.json()
    assert body["macro_review"] is None
    assert body["macro_review_status"].startswith("NOT_READY")
    assert "macro_review" not in body["advice"]
    assert path.read_bytes() == original
