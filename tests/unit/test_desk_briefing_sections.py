from __future__ import annotations

from stockbot.analysis.public_figure_store import PublicFigureStore
from stockbot.surface.surface_export import (
    _read_public_figure_posts,
    _read_versioned_section,
    _section_health,
)


def test_public_figure_surface_is_whitelisted_and_https_only(tmp_path) -> None:
    store = PublicFigureStore(tmp_path / "public_figure_posts.sqlite3")
    store.capture([{
        "post_id": "p1",
        "person_id": "FEDERAL_RESERVE_BOARD",
        "display_name": "Federal Reserve",
        "platform": "RSS",
        "verification": "DOMAIN_OWNED",
        "published_at_utc": "2026-08-20T12:00:00Z",
        "collected_at_utc": "2026-08-21T00:00:00Z",
        "source_url": "javascript:alert(1)",
        "raw_title": (
            "Federal Reserve Board announces approval of application by Example Bank"
        ),
        "raw_excerpt": "Short excerpt",
        "raw_sha256": "a" * 64,
        "mapped_symbols": [],
        "interpretation": {"category": "STALE_POLICY", "legacy_note": "preserve me"},
        "body": "must not reach surface",
    }])

    section = _read_public_figure_posts(tmp_path)
    assert section["rows"][0]["source_url"] is None
    assert "body" not in section["rows"][0]
    assert section["rows"][0]["interpretation"]["category"] == "BANK_SUPERVISION_CASE"
    assert section["rows"][0]["interpretation"]["relevance"] == "LOW"
    assert section["rows"][0]["interpretation"]["legacy_note"] == "preserve me"


def test_versioned_section_rejects_wrong_schema(tmp_path) -> None:
    (tmp_path / "linked_ideas.json").write_text(
        '{"schema":"wrong","rows":[{"secret":"x"}]}', encoding="utf-8"
    )
    section = _read_versioned_section(
        tmp_path, "linked_ideas.json", schema="linked_ideas.v1", blank_reason="missing"
    )
    assert section["status"] == "UNAVAILABLE"
    assert section["rows"] == []


def test_versioned_section_whitelists_rows_and_https_links(tmp_path) -> None:
    (tmp_path / "linked_ideas.json").write_text(
        """{
          "schema":"linked_ideas.v1",
          "status":"OBSERVED",
          "secret":"must not reach surface",
          "rows":[{
            "relation_id":"r1",
            "kr_symbol":"005930",
            "linked_symbol":"SOXX",
            "relation_type":"INDUSTRY_DEMAND_PROXY",
            "label":"반도체 수요 연계",
            "evidence_url":"javascript:alert(1)",
            "secret":"must not reach surface"
          }]
        }""",
        encoding="utf-8",
    )

    section = _read_versioned_section(
        tmp_path, "linked_ideas.json", schema="linked_ideas.v1", blank_reason="missing"
    )

    assert "secret" not in section
    assert "secret" not in section["rows"][0]
    assert section["rows"][0]["relation_type"] == "INDUSTRY_DEMAND_PROXY"
    assert section["rows"][0]["label"] == "반도체 수요 연계"
    assert section["rows"][0]["evidence_url"] is None


def test_unavailable_model_never_looks_live() -> None:
    assert _section_health({"status": "UNAVAILABLE_NO_APPROVED_MODEL"}) == (
        "UNSUPPORTED", "SECTION_UNSUPPORTED",
    )
