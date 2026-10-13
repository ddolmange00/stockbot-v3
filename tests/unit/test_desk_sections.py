"""Desk section store and collector (``stockbot/surface/desk_sections``, ``desk_sections.v2``).

Contracts under test:

* a publish rewrites only the rows whose content changed; the heartbeat moves every run and an
  unchanged observation still moves its TTL clock;
* a v1 store (the Python job also stored the projected sections) is upgraded in place: the
  projected rows and the TTL table go, the frozen rows stay;
* the retired-producer sections are seeded once from the last legacy export, exactly as the
  export carried them (``auto`` without its unread bodies);
* a collector run publishes only what a Python process observes — the job's facts, the XKRX
  holiday table and the network axes whose TTL is due — and never a projected section;
* the Python projection the Rust desk replaced (``reference.project_desk_sections``) still gives
  the frozen golden ``rust/stock-host/tests/fixtures/desk_projection/expected.json`` — the file
  the Rust projection is checked against. A change here means the golden (and the Rust port)
  must be regenerated and re-checked together. No retired module is imported.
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
    LEGACY_FROZEN_SECTIONS,
    NETWORK_AXES,
    PROJECTED_SECTIONS,
    axis_due,
    build_kr_calendar,
    run_desk_collect,
)
from stockbot.surface.desk_sections.seed import SeedError, read_top_level, seed_from_snapshot
from stockbot.surface.desk_sections.store import (
    ORIGIN_LEGACY_FROZEN,
    DeskSectionStore,
    Observation,
)

NOW = datetime(2026, 10, 3, 3, 0, tzinfo=UTC)  # Saturday — both markets closed
REPO = Path(__file__).resolve().parents[2]
GOLDEN = REPO / "rust" / "stock-host" / "tests" / "fixtures" / "desk_projection"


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


def _rows(path: Path, table: str) -> dict[str, tuple]:
    with sqlite3.connect(path) as conn:
        return {row[0]: row[1:] for row in conn.execute(f"SELECT name, revision FROM {table}")}


# ------------------------------------------------------------------ store


def test_only_changed_rows_are_rewritten_and_the_heartbeat_always_moves(tmp_path):
    store = DeskSectionStore(tmp_path / "desk_sections.sqlite")
    first = store.publish(
        sections={"a": {"x": 1}},
        observations={"axis": Observation({"y": [1, 2]}, "2026-10-03T03:00:00+00:00")},
        generated_at_utc="2026-10-03T03:00:00+00:00",
        surface_schema="surface_snapshot.v1",
    )
    assert first.revision == 1 and sorted(first.changed) == ["a", "axis"]
    second = store.publish(
        observations={"axis": Observation({"y": [1, 3]}, "2026-10-03T03:02:00+00:00")},
        generated_at_utc="2026-10-03T03:02:00+00:00",
        surface_schema="surface_snapshot.v1",
    )
    assert second.revision == 2 and second.changed == ("axis",)
    assert _rows(store.path, "section") == {"a": (1,)}
    assert _rows(store.path, "observation") == {"axis": (2,)}
    idle = store.publish(
        observations={"axis": Observation({"y": [1, 3]}, "2026-10-03T03:04:00+00:00")},
        generated_at_utc="2026-10-03T03:04:00+00:00",
        surface_schema="surface_snapshot.v1",
    )
    assert idle.revision == 2 and idle.changed == ()
    # Unchanged content: no revision, but the TTL clock moved.
    assert store.axis_fetched_at() == {"axis": "2026-10-03T03:04:00+00:00"}
    meta = _meta(store.path)
    assert meta["revision"] == "2"
    assert meta["generated_at_utc"] == "2026-10-03T03:04:00+00:00"
    assert meta["generated_at_utc.python"] == "2026-10-03T03:04:00+00:00"
    assert meta["schema"] == "desk_sections.v2"
    with sqlite3.connect(store.path) as conn:
        assert conn.execute("PRAGMA journal_mode").fetchone()[0] == "delete"


def test_a_non_finite_number_is_refused_not_written(tmp_path):
    store = DeskSectionStore(tmp_path / "desk_sections.sqlite")
    with pytest.raises(ValueError):
        store.publish(
            observations={"a": Observation({"x": float("nan")}, "t")},
            generated_at_utc="2026-10-03T03:00:00+00:00",
            surface_schema="surface_snapshot.v1",
        )
    assert store.read_observations() == {}


def test_a_v1_store_is_upgraded_in_place_and_an_unknown_schema_is_refused(tmp_path):
    path = tmp_path / "desk_sections.sqlite"
    with sqlite3.connect(path) as conn:
        conn.executescript(
            "CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);"
            "CREATE TABLE section (name TEXT PRIMARY KEY, payload TEXT NOT NULL,"
            " content_hash TEXT NOT NULL, revision INTEGER NOT NULL,"
            " written_at_utc TEXT NOT NULL, origin TEXT NOT NULL);"
            "CREATE TABLE axis_fetch (name TEXT PRIMARY KEY, fetched_at_utc TEXT NOT NULL);"
            "INSERT INTO meta VALUES ('schema', 'desk_sections.v1'), ('revision', '4'),"
            " ('store_id', 'kept');"
            "INSERT INTO section VALUES ('system', '{}', 'h', 4, 't', 'DESK_JOB'),"
            " ('auto', '{}', 'h', 1, 't', 'LEGACY_FROZEN');"
            "INSERT INTO axis_fetch VALUES ('us_futures', 't');"
        )
    conn.close()
    store = DeskSectionStore(path)
    receipt = store.publish(
        observations={"job_facts": Observation({"mode": "shadow"}, "t")},
        generated_at_utc="2026-10-03T03:00:00+00:00",
        surface_schema="surface_snapshot.v1",
    )
    assert receipt.revision == 6  # the upgrade bump, then this publish
    meta = _meta(path)
    assert meta["schema"] == "desk_sections.v2" and meta["store_id"] == "kept"
    assert set(store.origins()) == {"auto"}
    with sqlite3.connect(path) as conn:
        tables = {row[0] for row in conn.execute("SELECT name FROM sqlite_master WHERE type='table'")}
    assert "axis_fetch" not in tables
    with sqlite3.connect(path) as conn:
        conn.execute("UPDATE meta SET value = 'desk_sections.v9' WHERE key = 'schema'")
    with pytest.raises(ValueError, match=r"desk_sections\.v9"):
        store.publish(generated_at_utc="x", surface_schema="surface_snapshot.v1")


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
    assert auto["lanes"]["ENTERED"] == {
        "status": "SUPPORTED",
        "items": [{"request_id": "r1", "symbol": "005930"}, {"request_id": "r2", "symbol": "000660"}],
    }
    assert set(store.origins().values()) == {ORIGIN_LEGACY_FROZEN}
    # A seed is not a production run: the export-age heartbeat stays unset.
    assert "generated_at_utc" not in _meta(store.path)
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


# ------------------------------------------------------------------ collection


class _Table:
    """A stand-in for the memoised XKRX session table (``XkrxSessionTable``)."""


def _session_table(first: str, last: str, sessions: set[str]):
    from stockbot.markets.kr.calendar.kr_calendar import XkrxSessionTable

    return XkrxSessionTable(first, last, frozenset(sessions))


def test_the_holiday_table_lists_closed_weekdays_and_open_weekend_days():
    table = _session_table(
        "20260921", "20261004",
        {"20260921", "20260922", "20260923", "20260929", "20260930", "20261001", "20261002", "20261003"},
    )
    calendar = build_kr_calendar(table)
    assert calendar["status"] == "OBSERVED"
    assert calendar["first_session"] == "2026-09-21" and calendar["last_session"] == "2026-10-04"
    assert calendar["closed_weekdays"] == ["2026-09-24", "2026-09-25", "2026-09-28"]
    assert calendar["open_weekend_days"] == ["2026-10-03"]
    assert "2026-06-03" in calendar["ad_hoc_closures"]
    unavailable = build_kr_calendar(_Table())
    assert unavailable["status"] == "UNAVAILABLE" and unavailable["blank_reason"]


def test_a_run_publishes_the_job_facts_and_never_a_projected_section(tmp_path):
    settings = _settings(tmp_path)
    store = DeskSectionStore(tmp_path / "observe" / "desk_sections.sqlite")
    seed_from_snapshot(_legacy_export(tmp_path / "surface_snapshot.json", _frozen_sections()), store)
    receipt = run_desk_collect(
        settings, store=store, now=NOW, allow_network=False,
        calendar=_session_table("20260901", "20261031", {"20261002"}),
    )
    assert set(receipt.changed) == {"job_facts", "kr_calendar"}
    assert not set(store.read_sections()) & set(PROJECTED_SECTIONS)
    facts = store.read_observations()["job_facts"]
    assert facts["order_capability"] == {"status": "DISABLED", "reason": "SHADOW_READ_ONLY"}
    assert facts["mode"] == "shadow" and facts["env"] == "prod"
    assert facts["state_dir_resolved"] == str((tmp_path / "state").resolve())
    # Nothing secret is published: only the documented keys.
    assert set(facts) == {
        "schema", "mode", "env", "order_capability", "state_dir_resolved",
        "observe_dir_resolved", "ledger_dir_resolved", "cwd", "state_dir_exists", "entrypoint",
        "fetched_at_utc",
    }
    # The facts carry the run's own time — the desk's `system` section is dated by it, not by
    # the heartbeat another writer may move.
    assert facts["fetched_at_utc"] == NOW.isoformat()
    assert _meta(store.path)["generated_at_utc"] == NOW.isoformat()
    later = NOW + timedelta(minutes=2)
    again = run_desk_collect(
        settings, store=store, now=later, allow_network=False,
        calendar=_session_table("20260901", "20261031", {"20261002"}),
    )
    # Only the facts' time moved: their row is rewritten, nothing else is.
    assert again.changed == ("job_facts",)
    moved = store.read_observations()["job_facts"]
    assert moved["fetched_at_utc"] == later.isoformat()
    assert {k: v for k, v in moved.items() if k != "fetched_at_utc"} == {
        k: v for k, v in facts.items() if k != "fetched_at_utc"
    }
    assert _meta(store.path)["generated_at_utc"] == later.isoformat()


def test_a_not_due_network_axis_is_not_fetched_again(tmp_path, monkeypatch):
    settings = _settings(tmp_path)
    store = DeskSectionStore(tmp_path / "observe" / "desk_sections.sqlite")
    calls: list[str] = []

    def fake(name, value):
        def call(*_args, **_kwargs):
            calls.append(name)
            return value
        return call

    monkeypatch.setattr(desk_build.live_axes, "_us_futures_live", fake("us_futures", {
        "rows": [{"symbol": "ES=F", "change_pct": 0.4}], "fetched_at_utc": NOW.isoformat(), "source": "yahoo"}))
    monkeypatch.setattr(desk_build.live_axes, "_us_realtime_live", fake("us_realtime", {
        "index_live": {"rows": [], "fetched_at_utc": NOW.isoformat()},
        "sectors_live": {"rows": [], "fetched_at_utc": NOW.isoformat()}}))
    monkeypatch.setattr(desk_build.live_axes, "_kr_index_live", fake("kr_index_live", {
        "index": {"rows": []}, "kosdaq": {"rows": []}, "sectors": {"rows": []}}))
    monkeypatch.setattr(desk_build.live_axes, "_kr_night_live", fake("kr_night_live", {
        "status": "OBSERVED", "fetched_at_utc": NOW.isoformat()}))
    monkeypatch.setattr(desk_build.live_axes, "_fx_live", fake("fx_live", {
        "status": "OBSERVED", "usdkrw": 1400.0, "fetched_at_utc": NOW.isoformat()}))
    monkeypatch.setattr(desk_build.live_axes, "_tokenized_markets_live", fake("tokenized_markets", {
        "status": "OBSERVED", "rows": []}))
    monkeypatch.setattr(desk_build.live_axes, "_stock_whale_live", fake("external_position_consensus", {
        "status": "OBSERVED", "rows": []}))
    table = _session_table("20260901", "20261031", set())

    run_desk_collect(settings, store=store, now=NOW, allow_network=True, calendar=table)
    assert sorted(calls) == sorted(NETWORK_AXES)
    assert store.read_observations()["us_futures"]["source"] == "yahoo"
    calls.clear()
    # A minute later on a Saturday every axis is inside its TTL (the night axis, which works
    # while KR is closed, at 90 s; the others at their 30-minute off-session TTL or longer).
    receipt = run_desk_collect(
        settings, store=store, now=NOW + timedelta(minutes=1), allow_network=True, calendar=table
    )
    # No axis row is rewritten; only the job's facts, whose time moves with every run.
    assert calls == [] and receipt.changed == ("job_facts",)
    # Two minutes on, only the night axis (90 s) is due again.
    run_desk_collect(
        settings, store=store, now=NOW + timedelta(minutes=2), allow_network=True, calendar=table
    )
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
    assert axis_due(night, (saturday - timedelta(seconds=91)).isoformat(), saturday)
    assert not axis_due(night, (kr_session - timedelta(minutes=10)).isoformat(), kr_session)


def _rust_section_list(name: str) -> set[str]:
    """``pub const <name>: [&str; N] = [...]`` of the Rust desk projection (the reader of these lists)."""
    import re

    source = (Path(__file__).resolve().parents[2] / "rust" / "stock-host" / "src" / "legacy_import"
              / "desk_projection.rs").read_text(encoding="utf-8")
    block = re.search(rf"pub const {name}: \[&str; (\d+)\] = \[(.*?)\];", source, re.S)
    assert block is not None, name
    names = re.findall(r'"([a-z_]+)"', block.group(2))
    assert len(names) == int(block.group(1))
    return set(names)


def test_the_section_lists_agree_with_the_rust_reader():
    """A section the collector seeds as frozen must be the one Rust imports as frozen, and the other
    way round — sector_flow is projected from its live producer, not read from the seed."""
    assert set(LEGACY_FROZEN_SECTIONS) == _rust_section_list("FROZEN")
    assert set(PROJECTED_SECTIONS) == _rust_section_list("PROJECTED")
    assert "sector_flow" in PROJECTED_SECTIONS and "sector_flow" not in LEGACY_FROZEN_SECTIONS


def test_the_fx_axis_states_the_rate_and_its_change_only_against_a_stated_close():
    """USD/KRW axis (memo 2026-10-12 §1.3): the change is carried only when the source states the
    previous close; a failed fetch is a reason, never a zero."""
    live_axes = desk_build.live_axes
    row = {"symbol": "KRW=X", "current": 1400.0, "prev_close": 1386.0, "market_time_utc": "2026-10-13T01:00:00+00:00"}
    section = live_axes._fx_live(fetch=lambda _symbols: [row])
    assert section["status"] == "OBSERVED" and section["usdkrw"] == 1400.0
    assert section["change"] == 14.0 and section["change_pct"] == 1.01
    assert section["market_time_utc"] == "2026-10-13T01:00:00+00:00" and section["blank_reason"] is None

    no_close = live_axes._fx_live(fetch=lambda _symbols: [{**row, "prev_close": None}])
    assert no_close["usdkrw"] == 1400.0 and no_close["change_pct"] is None
    assert "전일 종가 없음" in no_close["blank_reason"]

    def boom(_symbols):
        raise TimeoutError("slow")

    failed = live_axes._fx_live(fetch=boom)
    assert failed["status"] == "UNAVAILABLE" and failed["usdkrw"] is None
    assert "TimeoutError" in failed["blank_reason"]
