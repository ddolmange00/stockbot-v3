from __future__ import annotations

from fastapi.testclient import TestClient

from stockbot.surface.dashboard.app import create_app


def _client(tmp_path):
    state = tmp_path / "state"
    ledger = tmp_path / "ledger"
    observe = tmp_path / "observe"
    state.mkdir()
    ledger.mkdir()
    return TestClient(
        create_app(
            state,
            ledger,
            surface_snapshot_path=observe / "surface_snapshot.json",
            observe_dir=observe,
            learning_dir=tmp_path / "learning",
            inbox_dir=tmp_path / "inbox",
            knowledge_root=tmp_path / "knowledge",
        )
    )


def test_v108_parallel_shell_exists_without_replacing_desk(tmp_path):
    client = _client(tmp_path)
    v108 = client.get("/v108")
    desk = client.get("/desk")
    assert v108.status_code == 200
    assert desk.status_code == 200
    assert 'data-v108="1"' in v108.text
    assert "V108 LIVE" in v108.text
    assert v108.text != desk.text


def test_symbol_presentation_empty_and_unknown_fallback_are_honest(tmp_path):
    client = _client(tmp_path)
    empty = client.get("/api/symbol/presentation").json()
    assert empty["schema_version"] == "symbol_presentation.v1"
    assert empty["count"] == 0

    row = client.get("/api/symbol/presentation?symbols=XYZ").json()["items"][0]
    assert row["symbol"] == "XYZ"
    assert row["display_name"] == "XYZ"
    assert row["name_source"] == "SYMBOL_FALLBACK"
    assert row["icon_source"] == "MONOGRAM"


def test_relation_route_is_read_only_and_has_explicit_missing_state(tmp_path):
    client = _client(tmp_path)
    missing = client.get("/api/stock/relations")
    assert missing.status_code == 400

    relation = client.get("/api/stock/relations?symbol=XYZ&market=US")
    assert relation.status_code == 200
    body = relation.json()
    assert body["schema_version"] == "stock_relations.v1"
    assert body["authority"] == "READ_ONLY_RELATION_PROJECTION"
    assert body["center"]["symbol"] == "XYZ"
    assert body["sector"]["status"] == "MISSING"
    assert client.post("/api/stock/relations?symbol=XYZ&market=US").status_code == 405


def test_relation_routes_are_not_duplicated(tmp_path):
    client = _client(tmp_path)
    paths = [getattr(route, "path", "") for route in client.app.routes]
    assert paths.count("/api/stock/relations") == 1
    assert paths.count("/api/stock/relations_legacy") == 1
    assert paths.count("/api/symbol/presentation") == 1
