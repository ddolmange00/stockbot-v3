"""Instrument logos job (``scripts/ops/data_jobs/instrument_logos.py``, plan/UI.md §21.2).

The contract under test: only a PNG or a clean SVG within the size cap is stored, sources are tried
in order, a logo is fetched once, a refusal is kept with its reason and not retried at once, and the
store is the schema the Rust surface reads (``meta.schema``, one BLOB per instrument). No network.
"""
from __future__ import annotations

import argparse
import json
import sqlite3
import sys
from pathlib import Path

_JOBS = Path(__file__).resolve().parents[2] / "scripts" / "ops" / "data_jobs"
sys.path.insert(0, str(_JOBS))

import instrument_logos as il  # noqa: E402

PNG = b"\x89PNG\r\n\x1a\n" + b"\x00" * 32
SVG = b'<svg width="40" height="40" viewBox="0 0 40 40"><circle cx="20" cy="20" r="20" fill="#1428A0"/></svg>'


def test_only_png_and_clean_svg_within_the_cap_are_accepted() -> None:
    assert il.accept("image/png", PNG) == ("image/png", None)
    assert il.accept("image/svg+xml", SVG) == ("image/svg+xml", None)
    for hostile in (
        b'<svg><script>alert(1)</script></svg>',
        b'<svg onload="x()"><circle/></svg>',
        b'<svg><a href="javascript:x()"/></svg>',
        b'<svg><foreignObject><div/></foreignObject></svg>',
        b'<svg><image href="https://tracker.example/x.png"/></svg>',
        b'<?xml version="1.0"?><!DOCTYPE svg [<!ENTITY x "y">]><svg/>',
    ):
        kind, reason = il.accept("image/svg+xml", hostile)
        assert kind is None and reason, hostile
    assert il.accept("text/html", b"<html></html>")[0] is None
    assert il.accept("image/png", PNG + b"\x00" * il.MAX_BYTES)[0] is None
    assert il.accept("image/png", b"")[1] == "빈 응답"


def _repo(tmp_path: Path) -> Path:
    state = tmp_path / "data" / "state"
    state.mkdir(parents=True)
    (state / "kis_sector_master.json").write_text(
        json.dumps({"markets": {"KOSPI": {"005930": ["삼성전자", "ST", "0027", "0013", "0000"], "069500": ["KODEX 200", "EF", "0000", "0000", "0000"]}}}),
        encoding="utf-8",
    )
    (state / "us_universe_master.json").write_text(
        json.dumps({"symbols": [{"symbol": "NVDA", "exchange": "NASDAQ"}, {"symbol": "ZZZZ", "exchange": "NYSE"}]}),
        encoding="utf-8",
    )
    return tmp_path / "data"


def test_sources_in_order_once_and_misses_kept(tmp_path: Path) -> None:
    data = _repo(tmp_path)
    calls: list[str] = []

    def get(url: str) -> tuple[int, str, bytes]:
        calls.append(url)
        if "Stock005930.svg" in url:
            return 200, "image/svg+xml", SVG
        if "parqet" in url and "NVDA" in url:
            return 200, "image/png", PNG
        return 404, "", b""

    args = argparse.Namespace(
        data_root=str(data), db=None, markets="KR,US", workers=1, limit=0, sample=0,
        retry_missed_after_days=30.0, refresh=False,
    )
    assert il.run(args, lambda _: None, get=get) == 0
    # KR ETFs are not atlas nodes; NVDA's Naver .O was tried before Parqet.
    assert not any("069500" in u for u in calls)
    assert calls.index("https://ssl.pstatic.net/imgstock/fn/real/logo/stock/StockNVDA.O.svg") < next(
        i for i, u in enumerate(calls) if "parqet" in u and "NVDA" in u
    )
    db = data / "state" / "instrument_logos.sqlite"
    conn = sqlite3.connect(db)
    assert conn.execute("SELECT value FROM meta WHERE key = 'schema'").fetchone() == (il.SCHEMA,)
    rows = {(m, c): (s, t) for m, c, s, t in conn.execute("SELECT market, code, source, content_type FROM logos")}
    assert rows == {("KR", "005930"): ("naver", "image/svg+xml"), ("US", "NVDA"): ("parqet", "image/png")}
    assert conn.execute("SELECT bytes FROM logos WHERE code = 'NVDA'").fetchone()[0] == PNG
    miss = conn.execute("SELECT reason FROM misses WHERE code = 'ZZZZ'").fetchone()[0]
    assert "404" in miss
    assert conn.execute("PRAGMA journal_mode").fetchone()[0] == "delete"
    conn.close()
    # A second run fetches nothing: stored once, the miss not yet due.
    calls.clear()
    assert il.run(args, lambda _: None, get=get) == 0
    assert calls == []
