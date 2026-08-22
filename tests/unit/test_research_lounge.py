from dashboard.broker_report_reader import project_research_item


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
