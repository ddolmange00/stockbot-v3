from stockbot.shared.paths import broker_report_symbol_dir
from stockbot.surface.dashboard.broker_report_reader import (
    BrokerReportReader,
    project_research_item,
)


def test_paid_report_body_is_not_exported() -> None:
    row = project_research_item({
        "license": "LOCAL_ONLY",
        "body": "full text",
        "excerpt": "licensed excerpt",
        "title": "리포트",
        "local_document_id": "doc-1",
    })

    assert "body" not in row
    assert row["excerpt"] is None
    assert row["local_document_id"] == "doc-1"


def test_public_excerpt_remains_bounded_to_projection_field() -> None:
    row = project_research_item({
        "license": "PUBLIC",
        "title": "IR",
        "excerpt": "public excerpt",
        "unexpected": "drop",
    })
    assert row["excerpt"] == "public excerpt"
    assert "unexpected" not in row


def test_library_reports_broken_records_instead_of_reassuring_emptiness(tmp_path) -> None:
    """전건 파손이면 자료실도 라운지도 BROKEN 이어야 한다(자료 없음으로 강등 금지)."""
    symbol_dir = broker_report_symbol_dir(tmp_path / "observe", "005930")
    symbol_dir.mkdir(parents=True)
    (symbol_dir / "broken.json").write_text("{not json", encoding="utf-8")

    library = BrokerReportReader(tmp_path / "observe", tmp_path / "inbox").library()

    assert library["status"] == "BROKEN"
    assert library["count"] == 0
    assert len(library["broken"]) == 1
    assert library["research_lounge"]["status"] == "BROKEN"
    assert "읽지 못했습니다" in library["research_lounge"]["blank_reason"]
    assert "읽지 못했습니다" in library["blank_reason"]
    assert "등록된 자료가 없습니다" not in library["blank_reason"]


def test_library_keeps_empty_state_distinct_from_broken(tmp_path) -> None:
    library = BrokerReportReader(tmp_path / "observe", tmp_path / "inbox").library()

    assert library["status"] == "EMPTY"
    assert library["research_lounge"]["status"] == "EMPTY"
    assert "등록된 자료가 없습니다" in library["blank_reason"]
