from __future__ import annotations

from trade.observe.providers.dart_structured_risk import (
    AUDIT_OPINION_ENDPOINT,
    latest_periodic_report,
    load_dart_structured_risk,
)
from trade.strategy.signals.fundamentals.dart_disclosure import DisclosureRecord


def _records() -> tuple[DisclosureRecord, ...]:
    return (
        DisclosureRecord("분기보고서 (2026.03)", "20260515", "20260515000123"),
        DisclosureRecord("[기재정정]사업보고서 (2025.12)", "20260401", "20260401000456"),
        DisclosureRecord("반기보고서 (2026.06)", "20260814", "20260814000789"),
    )


def test_latest_periodic_report_is_point_in_time_and_maps_report_code() -> None:
    report = latest_periodic_report(_records(), as_of="20260812")

    assert report is not None
    assert report.receipt_no == "20260515000123"
    assert report.business_year == "2026" and report.report_code == "11013"


def test_adverse_audit_opinion_is_a_structured_hard_block_and_cache_is_exact(tmp_path) -> None:
    calls: list[tuple[str, dict[str, str]]] = []

    def get_json(url: str, params: dict[str, str]) -> dict:
        calls.append((url, params))
        assert url.endswith(f"{AUDIT_OPINION_ENDPOINT}.json")
        assert params["bsns_year"] == "2025" and params["reprt_code"] == "11011"
        return {"status": "000", "list": [{
            "rcept_no": "20260401000456",
            "bsns_year": "2025",
            "adtor": "테스트회계법인",
            "adt_opinion": "한정 의견",
            "emphs_matter": "계속기업 관련 중요한 불확실성이 존재합니다.",
        }]}

    first = load_dart_structured_risk(
        get_json, "KEY", "00126380", _records(), begin="20260501", as_of="20260812",
        include_events=False, cache_dir=tmp_path,
    )
    second = load_dart_structured_risk(
        get_json, "KEY", "00126380", _records(), begin="20260501", as_of="20260812",
        include_events=False, cache_dir=tmp_path,
    )

    assert first == second and len(calls) == 1
    assert first.evaluation_status == "COMPLETE"
    assert first.facts[0].block_entry is True
    assert first.facts[0].risk_level == "CRITICAL"
    assert "한정" in first.facts[0].summary


def test_no_audit_rows_is_partial_not_clean() -> None:
    load = load_dart_structured_risk(
        lambda _url, _params: {"status": "013", "message": "no data"},
        "KEY", "00126380", _records(), begin="20260501", as_of="20260812",
        include_events=False,
    )

    assert load.facts == ()
    assert load.evaluation_status == "PARTIAL"
    assert load.source_statuses == ((AUDIT_OPINION_ENDPOINT, "NO_DATA"),)


def test_default_event_keeps_official_fields_and_blocks() -> None:
    def get_json(url: str, _params: dict[str, str]) -> dict:
        if url.endswith(f"{AUDIT_OPINION_ENDPOINT}.json"):
            return {"status": "000", "list": [{
                "rcept_no": "20260401000456", "bsns_year": "2025",
                "adt_opinion": "적정", "adtor": "테스트회계법인",
            }]}
        if url.endswith("dfOcr.json"):
            return {"status": "000", "list": [{
                "rcept_no": "20260801000111", "df_cn": "원리금 미지급",
                "df_amt": "1000000000", "df_bnk": "테스트은행",
                "dfd": "2026-08-01", "df_rs": "유동성 부족",
            }]}
        return {"status": "013", "message": "no data"}

    load = load_dart_structured_risk(
        get_json, "KEY", "00126380", _records(), begin="20260501", as_of="20260812",
        include_events=True,
    )

    default = next(fact for fact in load.facts if fact.endpoint == "dfOcr")
    assert default.block_entry is True and default.category == "default_occurrence"
    assert "1000000000" in default.summary and "테스트은행" in default.summary
    assert load.evaluation_status == "COMPLETE"
