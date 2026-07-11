"""dashboard/surface_reader.py — 운영표면 스냅샷 직독(offline/broken 구분·name 조인).

오프라인 완결(tmp_path·네트워크 0). name_resolver=None 으로 이름해결 회피(코드 그대로).
"""
from __future__ import annotations

from trade.shared.utils.atomic_json import write_json

from dashboard.surface_reader import SurfaceReader


def _doc(**over):
    doc = {
        "schema_version": "surface_snapshot.v1",
        "generated_at_utc": "2026-06-15T05:00:00+00:00",
        "system": {"loop_running": True, "kill_switch_active": False, "error": None},
        "performance": {"daily_realized_pnl_krw": 1.0, "error": None},
        "positions": {"rows": [{"symbol": "005930"}], "error": None},
        "scenarios": {"watching": [{"symbol": "000660"}], "entered": [], "error": None},
        "watchlist": {"rows": [{"symbol": "005930"}], "error": None},
        "candidates": {"top": [{"symbol": "005930"}], "count": 1, "error": None},
    }
    doc.update(over)
    return doc


def test_offline_when_absent(tmp_path):
    r = SurfaceReader(tmp_path / "nope.json")
    snap = r.state()
    assert snap["data_status"] == "offline"
    assert snap["positions"]["rows"] == [] and snap["positions"]["error"] is None
    assert snap["positions"]["blank_reason"]  # honest-blank
    assert snap["system"]["loop_running"] is False


def test_broken_when_corrupt(tmp_path):
    p = tmp_path / "s.json"
    p.write_text("{ not json", encoding="utf-8")
    snap = SurfaceReader(p).state()
    assert snap["data_status"] == "broken"
    assert snap["positions"]["error"] is not None
    assert snap["system"]["error"] is not None


def test_broken_when_wrong_schema(tmp_path):
    p = tmp_path / "s.json"
    write_json(p, {"schema_version": "surface_snapshot.v9"})
    snap = SurfaceReader(p).state()
    assert snap["data_status"] == "broken"


def test_live_passthrough(tmp_path):
    p = tmp_path / "s.json"
    write_json(p, _doc())
    snap = SurfaceReader(p).state()
    assert snap["data_status"] == "live"
    assert snap["positions"]["rows"][0]["symbol"] == "005930"
    assert snap["scenarios"]["watching"][0]["symbol"] == "000660"


def test_section_accessor(tmp_path):
    p = tmp_path / "s.json"
    write_json(p, _doc())
    r = SurfaceReader(p)
    assert r.section("candidates")["count"] == 1
    assert r.section("missing") == {}


class _StubResolver:
    def name_map(self, symbols):
        return {"005930": "삼성전자", "000660": "SK하이닉스"}


def test_name_join(tmp_path):
    p = tmp_path / "s.json"
    write_json(p, _doc())
    snap = SurfaceReader(p, name_resolver=_StubResolver()).state()
    assert snap["positions"]["rows"][0]["name"] == "삼성전자"
    assert snap["watchlist"]["rows"][0]["name"] == "삼성전자"
    assert snap["candidates"]["top"][0]["name"] == "삼성전자"
    assert snap["scenarios"]["watching"][0]["name"] == "SK하이닉스"
