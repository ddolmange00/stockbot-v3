"""ScanCommands /scan 로직 테스트 (mode fallback / not-found / keyless refresh marker).

discord interaction 없이 순수 헬퍼(_load_scan_embed / _request_live_scan)만 검증. parse/format은
monkeypatch로 대체해 파일 선택·요청 마커 로직에 집중(스키마/embed 내용은 다른 테스트가 커버).
"""
from __future__ import annotations

from pathlib import Path

import pytest

import stockbot.surface.discord.bot.commands.scan as scan_mod
from stockbot.shared.utils.atomic_json import read_json_or_none
from stockbot.surface.discord.bot.commands.scan import ScanCommands


def _cog(tmp_path: Path, requests_dir: Path | None = None) -> ScanCommands:
    cog = ScanCommands.__new__(ScanCommands)
    cog._bot = None
    cog._candidates_dir = tmp_path
    cog._requests_dir = requests_dir if requests_dir is not None else tmp_path / "scan_requests"
    return cog


@pytest.fixture
def _stub_parse_format(monkeypatch):
    monkeypatch.setattr(scan_mod, "parse_candidate_file", lambda raw: raw)
    monkeypatch.setattr(scan_mod, "format_scan_embed", lambda cf, top_n: {"title": "embed"})
    monkeypatch.setattr(scan_mod, "market_trading_date", lambda market: "2026-06-04")


def test_load_scan_embed_explicit_mode(tmp_path, _stub_parse_format):
    (tmp_path / "KR_CLOSE_2026-06-04.json").write_text('{"x": 1}')
    cog = _cog(tmp_path)
    assert cog._load_scan_embed("KR", "CLOSE", 5) == {"title": "embed"}


def test_load_scan_embed_mode_fallback_prefers_close(tmp_path, _stub_parse_format):
    # both present -> fallback order is CLOSE first
    (tmp_path / "KR_CLOSE_2026-06-04.json").write_text('{"c": 1}')
    (tmp_path / "KR_PREMARKET_2026-06-04.json").write_text('{"p": 1}')
    cog = _cog(tmp_path)
    # _load_scan_embed returns the stubbed embed regardless, but it must find a file (no raise)
    assert cog._load_scan_embed("KR", None, 5) == {"title": "embed"}


def test_load_scan_embed_fallback_to_premarket(tmp_path, _stub_parse_format):
    # only PREMARKET present -> fallback walks past CLOSE/INTRADAY and finds it
    (tmp_path / "KR_PREMARKET_2026-06-04.json").write_text('{"p": 1}')
    cog = _cog(tmp_path)
    assert cog._load_scan_embed("KR", None, 5) == {"title": "embed"}


def test_load_scan_embed_not_found_raises(tmp_path, _stub_parse_format):
    cog = _cog(tmp_path)
    with pytest.raises(FileNotFoundError, match="No scan file"):
        cog._load_scan_embed("KR", None, 5)


def test_request_live_scan_writes_marker(tmp_path):
    """keyless refresh -> a scan-request marker with market/mode is dropped for the trade runner."""
    req_dir = tmp_path / "scan_requests"
    cog = _cog(tmp_path, requests_dir=req_dir)
    path = cog._request_live_scan("KR", "INTRADAY")
    assert path.exists()
    assert path.parent == req_dir
    payload = read_json_or_none(path)
    assert payload == {"market": "KR", "mode": "INTRADAY"}


def test_request_live_scan_marker_mode_none(tmp_path):
    req_dir = tmp_path / "scan_requests"
    cog = _cog(tmp_path, requests_dir=req_dir)
    path = cog._request_live_scan("US", None)
    payload = read_json_or_none(path)
    assert payload == {"market": "US", "mode": None}
