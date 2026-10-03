"""Desk section store (``stockbot/surface/desk_sections``) — the replacement of the legacy export.

Contracts under test:

* a run rewrites only the sections whose content changed; the heartbeat moves every run;
* the retired-producer sections are seeded once from the last legacy export, exactly as the
  export carried them (``auto`` without its unread bodies), and a desk run never touches them;
* the sections a run recomputes are the legacy export's own projections of the same inputs —
  compared here against ``build_surface_snapshot`` on the same state (envelope source/cutoff
  aside, which the store states differently by design);
* a network axis is fetched only when its TTL is due, across one-shot runs.
"""
from __future__ import annotations

import json
import sqlite3
from datetime import UTC, datetime, timedelta
from pathlib import Path

import pytest

from stockbot.shared.utils.env_loader import Settings
from stockbot.surface.desk_sections import build as desk_build
from stockbot.surface.desk_sections.build import (
    DESK_JOB_SECTIONS,
    LEGACY_FROZEN_SECTIONS,
    NETWORK_AXES,
    axis_due,
    build_desk_sections,
    run_desk_sections,
)
from stockbot.surface.desk_sections.seed import SeedError, read_top_level, seed_from_snapshot
from stockbot.surface.desk_sections.store import (
    ORIGIN_DESK_JOB,
    ORIGIN_LEGACY_FROZEN,
    DeskSectionStore,
)

NOW = datetime(2026, 10, 3, 3, 0, tzinfo=UTC)  # Saturday — both markets closed


def _settings(tmp_path: Path) -> Settings:
    return Settings(
        {
            "DATA_STATE_DIR": str(tmp_path / "state"),
            "DATA_OBSERVE_DIR": str(tmp_path / "observe"),
            "DATA_LEDGER_DIR": str(tmp_path / "ledger"),
            "TRADE_MODE": "shadow",
            "KIS_ENV": "prod",
        },
        "test",
    )


def _meta(path: Path) -> dict[str, str]:
    with sqlite3.connect(path) as conn:
        return dict(conn.execute("SELECT key, value FROM meta"))


def _rows(path: Path) -> dict[str, tuple[int, str]]:
    with sqlite3.connect(path) as conn:
        return {
            name: (revision, origin)
            for name, revision, origin in conn.execute(
                "SELECT name, revision, origin FROM section"
            )
        }


# ------------------------------------------------------------------ store


def test_only_changed_sections_are_rewritten_and_the_heartbeat_always_moves(tmp_path):
    store = DeskSectionStore(tmp_path / "desk_sections.sqlite")
    first = store.publish(
        {"a": {"x": 1}, "b": {"y": [1, 2]}},
        generated_at_utc="2026-10-03T03:00:00+00:00",
        surface_schema="surface_snapshot.v1",
    )
    assert first.revision == 1 and sorted(first.changed) == ["a", "b"]
    second = store.publish(
        {"a": {"x": 1}, "b": {"y": [1, 3]}},
        generated_at_utc="2026-10-03T03:02:00+00:00",
        surface_schema="surface_snapshot.v1",
    )
    assert second.revision == 2 and second.changed == ("b",)
    assert _rows(store.path) == {"a": (1, ORIGIN_DESK_JOB), "b": (2, ORIGIN_DESK_JOB)}
    idle = store.publish(
        {"a": {"x": 1}, "b": {"y": [1, 3]}},
        generated_at_utc="2026-10-03T03:04:00+00:00",
        surface_schema="surface_snapshot.v1",
    )
    assert idle.revision == 2 and idle.changed == ()
    meta = _meta(store.path)
    assert meta["revision"] == "2"
    assert meta["generated_at_utc"] == "2026-10-03T03:04:00+00:00"
    assert meta["schema"] == "desk_sections.v1"
    with sqlite3.connect(store.path) as conn:
        assert conn.execute("PRAGMA journal_mode").fetchone()[0] == "delete"


def test_a_non_finite_number_is_refused_not_written(tmp_path):
    store = DeskSectionStore(tmp_path / "desk_sections.sqlite")
    with pytest.raises(ValueError):
        store.publish(
            {"a": {"x": float("nan")}},
            generated_at_utc="2026-10-03T03:00:00+00:00",
            surface_schema="surface_snapshot.v1",
        )
    assert store.read_sections() == {}


# ------------------------------------------------------------------ seed


def _legacy_export(path: Path, sections: dict[str, object]) -> Path:
    document = {
        "schema_version": "surface_snapshot.v1",
        "generated_at_utc": "2026-10-03T03:48:04.151738+00:00",
        **sections,
        "company_analysis": {"items": [{"big": "x" * 100}]},
    }
    path.write_text(json.dumps(document, ensure_ascii=False, indent=2), encoding="utf-8")
    return path


def _frozen_sections() -> dict[str, object]:
    sections: dict[str, object] = {
        name: {"status": "OBSERVED", "health": "LIVE", "as_of": "2026-09-25T07:00:00+00:00",
               "note": f"{name} 원문\n두 줄"}
        for name in LEGACY_FROZEN_SECTIONS
    }
    sections["auto"] = {
        "status": "OBSERVED",
        "count": 3,
        "details": {"r1": {"huge": list(range(50))}},
        "lanes": {
            "ENTERED": {"status": "SUPPORTED", "items": [
                {"request_id": "r1", "symbol": "005930", "plan": {"x": 1}},
                {"request_id": "r2", "symbol": "000660", "plan": {"x": 2}},
            ]},
            "EXPIRED": {"status": "SUPPORTED", "items": [{"request_id": "r3"}]},
        },
        "health": "LIVE",
    }
    sections["candidates"] = {
        "created_at_utc": "2026-09-25T07:54:00+00:00",
        "trading_date": "2026-09-25",
        "items": [{"symbol": "005930"}],
        "health": "STALE",
    }
    sections["watchlist"] = {"rows": [{"symbol": "005930", "name": "삼성전자"}], "health": "LIVE"}
    return sections


def test_the_seed_copies_the_frozen_sections_as_exported(tmp_path):
    export = _legacy_export(tmp_path / "surface_snapshot.json", _frozen_sections())
    store = DeskSectionStore(tmp_path / "desk_sections.sqlite")
    receipt = seed_from_snapshot(export, store)
    assert sorted(receipt.changed) == sorted(LEGACY_FROZEN_SECTIONS)
    stored = store.read_sections()
    assert set(stored) == set(LEGACY_FROZEN_SECTIONS)
    expected = _frozen_sections()
    for name in LEGACY_FROZEN_SECTIONS:
        if name != "auto":
            assert stored[name] == expected[name], name
    auto = stored["auto"]
    assert "details" not in auto
    assert auto["count"] == 3
    assert auto["lanes"]["ENTERED"] == {
        "status": "SUPPORTED",
        "items": [{"request_id": "r1", "symbol": "005930"}, {"request_id": "r2", "symbol": "000660"}],
    }
    assert set(store.origins().values()) == {ORIGIN_LEGACY_FROZEN}
    # A seed is not a production run: the export-age heartbeat stays unset.
    assert "generated_at_utc" not in _meta(store.path)
    # Seeding the same export again changes nothing.
    assert seed_from_snapshot(export, store).changed == ()


def test_the_seed_refuses_a_document_that_is_not_the_legacy_layout(tmp_path):
    compact = tmp_path / "compact.json"
    compact.write_text(json.dumps({"schema_version": "surface_snapshot.v1", "auto": {}}), encoding="utf-8")
    with pytest.raises(SeedError):
        seed_from_snapshot(compact, DeskSectionStore(tmp_path / "s.sqlite"))
    with pytest.raises(SeedError):
        seed_from_snapshot(tmp_path / "absent.json", DeskSectionStore(tmp_path / "s.sqlite"))
    partial = _legacy_export(tmp_path / "partial.json", {"auto": {}})
    with pytest.raises(SeedError, match="lacks sections"):
        seed_from_snapshot(partial, DeskSectionStore(tmp_path / "s.sqlite"))


def test_read_top_level_slices_only_the_wanted_keys(tmp_path):
    export = _legacy_export(tmp_path / "e.json", {"x": {"a": "\"quoted\"\n  \"not_a_key\": 1"}, "y": [1]})
    assert read_top_level(export, ("x", "generated_at_utc")) == {
        "x": {"a": "\"quoted\"\n  \"not_a_key\": 1"},
        "generated_at_utc": "2026-10-03T03:48:04.151738+00:00",
    }


# ------------------------------------------------------------------ run


def test_a_run_recomputes_the_live_sections_and_leaves_the_frozen_ones(tmp_path):
    settings = _settings(tmp_path)
    store = DeskSectionStore(tmp_path / "observe" / "desk_sections.sqlite")
    seed_from_snapshot(_legacy_export(tmp_path / "surface_snapshot.json", _frozen_sections()), store)
    state = tmp_path / "state"
    state.mkdir(parents=True, exist_ok=True)
    (state / "entry_pause.json").write_text(
        json.dumps({"active": True, "reason": "operator:dashboard"}), encoding="utf-8"
    )
    receipt = run_desk_sections(settings, store=store, now=NOW, allow_network=False)
    rows = _rows(store.path)
    assert set(rows) == set(DESK_JOB_SECTIONS) | set(LEGACY_FROZEN_SECTIONS)
    assert set(receipt.changed) == set(DESK_JOB_SECTIONS)
    assert {rows[name][1] for name in LEGACY_FROZEN_SECTIONS} == {ORIGIN_LEGACY_FROZEN}
    stored = store.read_sections()
    system = stored["system"]
    assert system["entry_paused"] is True
    assert system["entry_pause_reason"] == "operator:dashboard"
    assert system["kill_switch_active"] is False
    assert system["order_capability"] == {"status": "DISABLED", "reason": "SHADOW_READ_ONLY"}
    assert system["health"] == "LIVE"
    # No time of its own: the reader dates it by the store's generated_at_utc.
    assert "as_of" not in system
    assert stored["kr_index_live"]["status"] == "NOT_REQUESTED"
    assert stored["us_market"]["futures_live"]["status"] == "NOT_REQUESTED"
    health = stored["section_health"]
    assert health["candidates"] == "STALE"
    assert set(health) == (set(DESK_JOB_SECTIONS) | set(LEGACY_FROZEN_SECTIONS)) - {
        "producer_roots", "section_health",
    }
    # The briefing anchor reads the frozen scan's trading date beside the live context.
    assert stored["briefing_session"]["source_dates"]["candidate_scan"] == "2026-09-25"
    assert _meta(store.path)["generated_at_utc"] == NOW.isoformat()
    # A second run on the same inputs only moves the heartbeat (and the producer's pid row).
    later = NOW + timedelta(minutes=2)
    again = run_desk_sections(settings, store=store, now=later, allow_network=False)
    assert set(again.changed) <= {"producer_roots"}
    assert _meta(store.path)["generated_at_utc"] == later.isoformat()


def test_a_not_due_network_axis_keeps_its_stored_observation(tmp_path, monkeypatch):
    settings = _settings(tmp_path)
    store = DeskSectionStore(tmp_path / "observe" / "desk_sections.sqlite")
    calls: list[str] = []

    def fake(name, value):
        def call(*_args, **_kwargs):
            calls.append(name)
            return value
        return call

    monkeypatch.setattr(desk_build.live_axes, "_us_futures_live", fake("us_futures", {
        "status": "OBSERVED", "rows": [], "fetched_at_utc": NOW.isoformat(), "source": "yahoo"}))
    monkeypatch.setattr(desk_build.live_axes, "_us_realtime_live", fake("us_realtime", {
        "index_live": {"status": "OBSERVED", "rows": [], "fetched_at_utc": NOW.isoformat()},
        "sectors_live": {"status": "OBSERVED", "rows": [], "fetched_at_utc": NOW.isoformat()}}))
    monkeypatch.setattr(desk_build.live_axes, "_kr_index_live", fake("kr_index_live", {
        "status": "OBSERVED", "index": {"rows": []}, "kosdaq": {"rows": []}, "sectors": {"rows": []},
        "fetched_at_utc": NOW.isoformat()}))
    monkeypatch.setattr(desk_build.live_axes, "_kr_night_live", fake("kr_night_live", {
        "status": "OBSERVED", "fetched_at_utc": NOW.isoformat()}))
    monkeypatch.setattr(desk_build.live_axes, "_tokenized_markets_live", fake("tokenized_markets", {
        "status": "OBSERVED", "rows": [], "fetched_at_utc": NOW.isoformat()}))
    monkeypatch.setattr(desk_build.live_axes, "_stock_whale_live", fake("external_position_consensus", {
        "status": "OBSERVED", "rows": [], "fetched_at_utc": NOW.isoformat()}))

    run_desk_sections(settings, store=store, now=NOW, allow_network=True)
    assert sorted(calls) == sorted(NETWORK_AXES)
    calls.clear()
    # A minute later on a Saturday every axis is inside its TTL (the night axis, which works
    # while KR is closed, at 90 s; the others at their 30-minute off-session TTL or longer):
    # nothing is fetched and the stored observations are published unchanged.
    receipt = run_desk_sections(settings, store=store, now=NOW + timedelta(minutes=1), allow_network=True)
    assert calls == []
    assert not set(receipt.changed) & {
        "us_market", "kr_index_live", "kr_night_live", "tokenized_markets",
        "external_position_consensus",
    }
    assert store.read_sections()["us_market"]["futures_live"]["source"] == "yahoo"
    # Two minutes on, only the night axis (90 s) is due again.
    run_desk_sections(settings, store=store, now=NOW + timedelta(minutes=2), allow_network=True)
    assert calls == ["kr_night_live"]


def test_axis_due_follows_the_axis_ttl_and_the_session():
    saturday = NOW
    kr_session = datetime(2026, 10, 5, 1, 0, tzinfo=UTC)  # Monday 10:00 KST
    kr_rule = NETWORK_AXES["kr_index_live"]
    assert axis_due(kr_rule, None, saturday)
    assert not axis_due(kr_rule, (saturday - timedelta(minutes=10)).isoformat(), saturday)
    assert axis_due(kr_rule, (saturday - timedelta(minutes=31)).isoformat(), saturday)
    assert axis_due(kr_rule, (kr_session - timedelta(seconds=61)).isoformat(), kr_session)
    night = NETWORK_AXES["kr_night_live"]
    # The night axis works while the KR regular session is closed …
    assert axis_due(night, (saturday - timedelta(seconds=91)).isoformat(), saturday)
    # … and holds while it is open.
    assert not axis_due(night, (kr_session - timedelta(minutes=10)).isoformat(), kr_session)


# ------------------------------------------------------------------ parity with the export


def test_recomputed_sections_equal_the_legacy_export_on_the_same_state(tmp_path):
    from stockbot.surface.surface_export import build_surface_snapshot

    settings = _settings(tmp_path)
    state = tmp_path / "state"
    state.mkdir(parents=True)
    (state / "kr_market_news.json").write_text(json.dumps({
        "schema": "kr_market_news.v1", "status": "OK", "generated_at_utc": "2026-10-03T02:00:00+00:00",
        "source": "naver", "rows": [{"market": "KR", "topic": "증시", "title": "코스피 상승",
                                     "url": "https://n.example/1", "published_at": "2026-10-03T01:00:00+00:00",
                                     "source": "naver"}],
    }, ensure_ascii=False), encoding="utf-8")
    (state / "kr_earnings_calendar.json").write_text(json.dumps({
        "kst_date": "2026-10-03", "source": "dart",
        "rows": [{"symbol": "005930", "date": "2026-10-30", "basis": "pattern", "estimated": True,
                  "n_samples": 4, "deadline": "2026-11-14", "extra": 1}],
    }), encoding="utf-8")
    legacy = build_surface_snapshot(settings, now=NOW, allow_network_enrichment=False)
    store = DeskSectionStore(tmp_path / "observe" / "desk_sections.sqlite")
    desk = build_desk_sections(settings, store=store, now=NOW, allow_network=False).sections

    def normalized(section: dict) -> dict:
        out = dict(section)
        if out.get("source") in ("stockbot.surface.surface_export", "stockbot.surface.desk_sections"):
            out.pop("source")
        if out.get("as_of") == legacy["generated_at_utc"]:
            out.pop("as_of")
        return out

    same = (
        "kr_market_news", "watchlist_news", "kr_earnings", "kr_macro_calendar", "open_gap_forecast",
        "macro_release_analysis", "public_figure_posts", "us_market", "kr_index_live",
        "kr_night_live", "tokenized_markets", "external_position_consensus", "market_briefs",
        "market_flows", "briefing_session",
    )
    for name in same:
        assert normalized(desk[name]) == normalized(legacy[name]), name
    for key in ("kill_switch_active", "kill_switch_reason", "entry_paused", "entry_pause_reason",
                "order_capability", "mode", "env"):
        assert desk["system"][key] == legacy["system"][key], key
    assert desk["producer_roots"]["state_dir_resolved"] == legacy["producer_roots"]["state_dir_resolved"]
    assert desk["producer_roots"]["state_layer_anomaly"] == legacy["producer_roots"]["state_layer_anomaly"]
