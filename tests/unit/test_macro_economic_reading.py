from __future__ import annotations

import json
from copy import deepcopy
from datetime import UTC, datetime

import pytest

from stockbot.analysis.llm_runtime import classify_choice
from stockbot.analysis.macro_economic_reading import build_economic_reading
from stockbot.analysis.macro_interpretation import interpret_macro_release
from stockbot.analysis.semantic import calendar
from stockbot.analysis.semantic.calendar import release_facts
from stockbot.analysis.semantic.llm import LlmAvailability
from stockbot.market_data.macro_release_store import MacroReleaseStore
from stockbot.markets.us.sources.official_macro_releases import attach_bls_actuals

AS_OF = "2026-08-12T12:32:00Z"


def _captured(tmp_path, kind="CPI", current=100.2, *, labor_series=None):
    series = "CES0000000001" if kind == "NFP" else "CUSR0000SA0"
    values = {"2026-05": 800., "2026-06": 1000., "2026-07": current} if kind == "NFP" else {
        "2026-05": 99.6, "2026-06": 100., "2026-07": current}
    event_id = f"US:BLS:{kind}:2026-08-12"
    [row] = attach_bls_actuals([{"event_id": event_id, "country": "US", "kind": kind,
        "scheduled_at_utc": "2026-08-12T12:30:00Z", "previous": 999}],
        {series: values, **(labor_series or {})}, now=datetime(2026, 8, 12, 12, 31, tzinfo=UTC))
    store = MacroReleaseStore(tmp_path / "macro_releases.sqlite3")
    store.capture([row], [{"event_id": event_id, "captured_at_utc": "2026-08-12T12:31:00Z",
        "source_type": "FACT", "raw_sha256": "a" * 64}])
    return store, row, store.latest(None, None, as_of_utc=AS_OF)[0]


def test_cpi_lower_positive_rate_is_not_price_decline_and_uses_official_previous(tmp_path):
    _, _, event = _captured(tmp_path)
    out = build_economic_reading(event, as_of=AS_OF)
    assert out["status"] == "OBSERVED_FACTOR"
    assert out["observation"]["value"] == .2
    assert out["observation"]["previous_current_series"] == .4
    assert out["observation"]["change_from_previous"] == pytest.approx(-.2)
    assert out["observation"]["state"] == "PRICES_INCREASED"
    assert "가격 하락을 뜻하지" in out["observation"]["text"]
    assert out["trade_weight"] == 0 and out["authority"] == "EXPLANATION_ONLY"
    assert out["other_factors"]["growth"] == "UNKNOWN"
    assert out["company_link_status"] == "NOT_EVALUATED_EXPOSURES_REQUIRED"
    assert out["source_receipt"]["values"]["actual_previous_current_series"] == .4


@pytest.mark.parametrize(("level", "actual", "state", "pace"), [
    (1050., 50., "EMPLOYMENT_INCREASED", "LOWER"),
    (950., -50., "EMPLOYMENT_DECREASED", "LOWER"),
    (1000., 0., "EMPLOYMENT_UNCHANGED", "LOWER"),
])
def test_payroll_growth_slowdown_decrease_and_actual_zero_are_distinct(tmp_path, level, actual, state, pace):
    _, _, event = _captured(tmp_path, "NFP", level)
    out = interpret_macro_release(event, {}, as_of=AS_OF)["economic_reading"]
    assert out["observation"]["value"] == actual
    assert out["observation"]["state"] == state
    assert out["observation"]["pace"] == pace
    if actual > 0:
        assert "일자리 감소를 뜻하지" in out["observation"]["text"]
    assert out["observation"]["previous_current_series"] == 200
    assert "실업률·참가율·임금" in out["hypotheses"][0]["condition"]


@pytest.mark.parametrize("bad", ["unit", "series", "period", "amount", "capture", "naive", "hash", "missing"])
def test_mixed_or_future_measurement_is_not_explained_as_an_observed_factor(tmp_path, bad):
    _, _, event = _captured(tmp_path)
    if bad == "unit":
        event["unit"] = "% YoY"
    elif bad == "series":
        event["actual_series_id"] = "LEVEL_INDEX"
    elif bad == "period":
        event["data_period"] = "2026-08"
    elif bad == "amount":
        event["actual"] = True
    elif bad == "capture":
        event["actual_receipt"]["captured_at_utc"] = "2026-08-12T12:33:00Z"
    elif bad == "naive":
        event["actual_receipt"]["captured_at_utc"] = "2026-08-12T12:31:00"
    elif bad == "hash":
        event["actual_receipt"]["raw_sha256"] = "broken"
    else:
        event.pop("actual_receipt")
    out = build_economic_reading(event, as_of=AS_OF)
    assert out["status"] == "NOT_READY" and out["reason"]
    assert out["observation"] is None and out["hypotheses"] == []


def test_revision_uses_its_own_capture_not_first_actual_or_schedule_clock(tmp_path):
    store, row, first = _captured(tmp_path)
    old = deepcopy(first)
    revised = {**row, "actual": .3}
    store.capture([revised], [{"event_id": row["event_id"], "captured_at_utc": "2026-08-12T12:33:00Z",
        "source_type": "FACT", "raw_sha256": "b" * 64}])
    store.capture([{"event_id": row["event_id"], "unit": "% YoY"}], [
        {"event_id": row["event_id"], "captured_at_utc": "2026-08-12T12:34:00Z",
         "source_type": "FACT", "raw_sha256": "c" * 64}])
    current = store.latest(None, None, as_of_utc="2026-08-12T12:35:00Z")[0]
    assert current["actual_first_captured_at_utc"] == "2026-08-12T12:31:00Z"
    assert current["actual_receipt"]["captured_at_utc"] == "2026-08-12T12:33:00Z"
    assert current["actual_receipt"]["raw_sha256"] == "b" * 64
    assert build_economic_reading(current, as_of="2026-08-12T12:35:00Z")["status"] == "NOT_READY"
    assert store.latest(None, None, as_of_utc=AS_OF)[0] == old


def test_official_refresh_with_missing_prior_level_keeps_current_capture_unknown(tmp_path):
    store, row, first = _captured(tmp_path)
    [refreshed] = attach_bls_actuals([{"event_id": row["event_id"], "country": "US", "kind": "CPI",
        "scheduled_at_utc": row["scheduled_at_utc"]}],
        {"CUSR0000SA0": {"2026-06": 100., "2026-07": 100.3}},
        now=datetime(2026, 8, 12, 12, 33, tzinfo=UTC))
    assert refreshed["actual_previous_current_series"] is None
    store.capture([refreshed], [{"event_id": row["event_id"], "captured_at_utc": "2026-08-12T12:33:00Z",
        "source_type": "FACT", "raw_sha256": "b" * 64}])
    current = store.latest(None, None, as_of_utc="2026-08-12T12:34:00Z")[0]
    assert current["actual"] == .3
    assert current["actual_previous_current_series"] is None
    out = build_economic_reading(current, as_of="2026-08-12T12:34:00Z")
    assert out["status"] == "OBSERVED_FACTOR"
    assert out["observation"]["previous_current_series"] is None
    assert out["observation"]["pace"] == "UNKNOWN"
    assert out["source_receipt"]["raw_sha256"] == "b" * 64
    assert store.latest(None, None, as_of_utc=AS_OF)[0] == first


def test_previous_missing_is_unknown_not_survey_previous_and_semantic_facts_are_grounded(tmp_path):
    _, _, event = _captured(tmp_path)
    event["actual_previous_current_series"] = None
    event["actual_receipt"]["values"]["actual_previous_current_series"] = None
    interpretation = interpret_macro_release(event, {}, as_of=AS_OF)
    observed = interpretation["economic_reading"]["observation"]
    assert observed["previous_current_series"] is None and observed["pace"] == "UNKNOWN"
    assert observed["previous_unavailable_reason"]
    facts = {row["fact_id"]: row for row in release_facts(event, interpretation)}
    assert facts["R-ECONOMIC-OBSERVATION"]["value"] == observed
    assert facts["R-ECONOMIC-LIMITS"]["value"]


@pytest.mark.parametrize("value", [float("nan"), float("inf"), float("-inf")])
def test_invalid_original_number_is_retained_as_an_explicit_marker_not_zero(tmp_path, value):
    _, _, event = _captured(tmp_path)
    event["actual"] = value
    event["actual_receipt"]["values"]["actual"] = value
    result = build_economic_reading(event, as_of=AS_OF)
    assert result["status"] == "NOT_READY" and result["observation"] is None
    assert "invalid_numeric_value" in result["source_receipt"]["values"]["actual"]
    json.dumps(result, allow_nan=False)


@pytest.mark.parametrize("kind", ["CPI", "NFP"])
def test_calendar_publishes_economic_receipt_and_facts_without_an_llm_digest(tmp_path, kind):
    state = tmp_path / "state"
    state.mkdir()
    _, _, event = _captured(state, kind, 1050. if kind == "NFP" else 100.2,
                          labor_series=_labor_series() if kind == "NFP" else None)
    ledger = state / "macro_releases.sqlite3"
    before = ledger.read_bytes()

    def classify(state, **kwargs):
        return classify_choice(state, **kwargs, post_fn=lambda *_: {
            "answers": {"direction": {"type": "choice", "choice": "neutral", "confidence": .1}}})

    result = calendar.run(state_dir=state, observe_dir=tmp_path / "observe",
        now=datetime.fromisoformat(AS_OF.replace("Z", "+00:00")),
        llm=LlmAvailability("UNAVAILABLE", "fixture", "모델 연결 없음"), classify_fn=classify)
    published = json.loads((tmp_path / "observe" / "semantic" / calendar.OUTPUT_FILENAME).read_text(encoding="utf-8"))
    reading = published["items"][event["event_id"]]["release_reading"]
    assert reading["economic_reading"] == build_economic_reading(event, as_of=result.record["generated_at_utc"])
    assert reading["digest"]["status"] == "UNAVAILABLE"
    assert any(f["fact_id"] == "R-ECONOMIC-SOURCE" for f in reading["facts"])
    if kind == "NFP":
        assert reading["economic_reading"]["labor_context"]["status"] == "COMPLETE_LEVELS"
        assert any(f["fact_id"] == "R-LABOR-UNEMPLOYMENT_RATE" for f in reading["facts"])
    assert ledger.read_bytes() == before


def _labor_series():
    return {
        "LNS14000000": {"2026-06": 4.3, "2026-07": 4.1},
        "LNS11300000": {"2026-06": 62.5, "2026-07": 62.4},
        "CES0500000003": {"2026-06": 32., "2026-07": 32.16},
        "CES0500000002": {"2026-06": 34.5, "2026-07": 34.},
    }


def test_labor_rates_percentage_points_nominal_earnings_and_hours_share_the_capture(tmp_path):
    _, _, event = _captured(tmp_path, "NFP", 1050., labor_series=_labor_series())
    interpretation = interpret_macro_release(event, {}, as_of=AS_OF)
    labor = interpretation["economic_reading"]["labor_context"]
    components = {row["metric"]: row for row in labor["components"]}
    assert labor["status"] == "COMPLETE_LEVELS"
    assert labor["coverage"] == {"observed_levels": 4, "required_levels": 4}
    assert components["UNEMPLOYMENT_RATE"]["observation"]["change"] == -.2
    assert components["UNEMPLOYMENT_RATE"]["observation"]["change_unit"] == "%p"
    assert components["HOURLY_EARNINGS"]["observation"]["value"] == 32.16
    assert components["HOURLY_EARNINGS"]["observation"]["change"] == .5
    assert components["HOURLY_EARNINGS"]["observation"]["change_unit"] == "%"
    assert components["WEEKLY_HOURS"]["observation"]["change"] == -.5
    assert components["WEEKLY_HOURS"]["observation"]["change_unit"] == "시간"
    assert {note["code"] for note in labor["observation_notes"]} == {
        "UNEMPLOYMENT_DOWN_PARTICIPATION_DOWN", "AVERAGE_EARNINGS_UP_HOURS_DOWN"}
    assert labor["regime_status"] == "NOT_DETERMINED" and labor["company_effect_status"] == "NOT_EVALUATED"
    assert labor["raw_sha256"] == event["actual_receipt"]["raw_sha256"]
    facts = {row["fact_id"]: row for row in release_facts(event, interpretation)}
    assert "-0.2%p" in facts["R-LABOR-UNEMPLOYMENT_RATE"]["text"]
    assert "명목 평균" in facts["R-LABOR-LIMITS"]["text"]


def test_labor_partial_data_real_zero_and_zero_prior_wages_are_not_filled(tmp_path):
    series = _labor_series()
    series.pop("LNS14000000")
    series["CES0500000002"] = {"2026-06": 0., "2026-07": 0.}
    series["CES0500000003"]["2026-06"] = 0.
    _, _, event = _captured(tmp_path, "NFP", 1050., labor_series=series)
    labor = build_economic_reading(event, as_of=AS_OF)["labor_context"]
    components = {row["metric"]: row for row in labor["components"]}
    assert labor["status"] == "PARTIAL" and labor["coverage"]["observed_levels"] == 3
    assert components["UNEMPLOYMENT_RATE"]["observation"] is None
    assert components["UNEMPLOYMENT_RATE"]["reason"]
    assert components["WEEKLY_HOURS"]["observation"]["value"] == 0
    assert components["WEEKLY_HOURS"]["observation"]["change"] == 0
    assert components["HOURLY_EARNINGS"]["observation"]["change"] is None
    assert "0이어서" in components["HOURLY_EARNINGS"]["observation"]["change_unavailable_reason"]


def test_new_actual_revision_cannot_borrow_old_labor_components(tmp_path):
    store, row, original = _captured(tmp_path, "NFP", 1050., labor_series=_labor_series())
    revised = {key: value for key, value in row.items() if key != "actual_labor_components"}
    revised["actual"] = 40
    store.capture([revised], [{"event_id": row["event_id"], "captured_at_utc": "2026-08-12T12:33:00Z",
        "source_type": "FACT", "raw_sha256": "b" * 64}])
    current = store.latest(None, None, as_of_utc="2026-08-12T12:34:00Z")[0]
    economic = build_economic_reading(current, as_of="2026-08-12T12:34:00Z")
    assert economic["status"] == "OBSERVED_FACTOR" and economic["observation"]["value"] == 40
    assert economic["labor_context"]["status"] == "NOT_READY"
    assert economic["labor_context"]["raw_sha256"] == "b" * 64
    assert store.latest(None, None, as_of_utc=AS_OF)[0] == original


@pytest.mark.parametrize(("payroll_level", "expected"), [
    (1050., "PAYROLL_UP_UNEMPLOYMENT_UP"),
    (950., "PAYROLL_DOWN_UNEMPLOYMENT_UP"),
])
def test_payroll_and_household_unemployment_directions_remain_separate(tmp_path, payroll_level, expected):
    series = _labor_series()
    series["LNS14000000"]["2026-07"] = 4.5
    _, _, event = _captured(tmp_path, "NFP", payroll_level, labor_series=series)
    labor = build_economic_reading(event, as_of=AS_OF)["labor_context"]
    assert expected in {note["code"] for note in labor["observation_notes"]}
    assert labor["regime_status"] == "NOT_DETERMINED"
    assert {row["definition"]["survey"] for row in labor["components"]} == {"CPS", "CES"}


@pytest.mark.parametrize("bad", ["period", "unit", "series", "duplicate", "nan", "bool", "range"])
def test_invalid_labor_component_is_excluded_without_erasing_headline(tmp_path, bad):
    _, _, event = _captured(tmp_path, "NFP", 1050., labor_series=_labor_series())
    raw = event["actual_receipt"]["labor_components"]
    item = raw["components"][0]
    if bad == "period":
        item["current"]["period"] = "2026-08"
    elif bad == "unit":
        item["unit"] = "%p"
    elif bad == "series":
        item["series_id"] = "OTHER"
    elif bad == "duplicate":
        raw["components"].append(deepcopy(item))
    else:
        item["current"]["value"] = {"nan": float("nan"), "bool": True, "range": 101.}[bad]
    economic = build_economic_reading(event, as_of=AS_OF)
    assert economic["status"] == "OBSERVED_FACTOR"
    assert economic["labor_context"]["status"] == "PARTIAL"
    assert economic["labor_context"]["components"][0]["observation"] is None
    assert economic["labor_context"]["components"][0]["reason"]
    json.dumps(economic, allow_nan=False)
