"""ScanCommands /scan 로직 테스트 (mode fallback / not-found / refresh dispatch).

discord interaction 없이 순수 헬퍼(_load_scan_embed / _run_live_scan)만 검증. parse/format은
monkeypatch로 대체해 파일 선택·dispatch 로직에 집중(스키마/embed 내용은 다른 테스트가 커버).
"""
from __future__ import annotations

from pathlib import Path

import pytest

import v3_discord.interface.bot.commands.scan as scan_mod
from v3_discord.interface.bot.commands.scan import ScanCommands


def _cog(tmp_path: Path, settings=None) -> ScanCommands:
    cog = ScanCommands.__new__(ScanCommands)
    cog._bot = None
    cog._candidates_dir = tmp_path
    cog._settings = settings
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


def test_run_live_scan_uses_current_profile_when_none(tmp_path, monkeypatch, _stub_parse_format):
    """refresh with no mode -> execute_live_scan is called with the clock-resolved runnable profile."""
    from engine.shared.market_data.market_session import ScanProfile

    captured = {}

    class _Report:
        path = tmp_path / "KR_CLOSE_2026-06-04.json"

    def fake_execute(settings, *, market, profile, top_n, capture_rejects):
        captured.update(market=market, profile=profile, capture_rejects=capture_rejects)
        _Report.path.write_text('{"x": 1}')
        return _Report()

    monkeypatch.setattr(scan_mod, "market_trading_date", lambda m: "2026-06-04")
    import v3_discord.scan_runner as sr
    monkeypatch.setattr(sr, "execute_live_scan", fake_execute)
    monkeypatch.setattr(sr, "current_scan_mode", lambda now=None: "CLOSE")

    cog = _cog(tmp_path, settings={"_": "present"})
    embed = cog._run_live_scan("KR", None, 5)
    assert embed == {"title": "embed"}
    assert captured["profile"] is ScanProfile.CLOSE_REVIEW   # clock CLOSE -> CLOSE_REVIEW
    assert captured["capture_rejects"] is False              # on-demand never persists rejects


def test_run_live_scan_intraday_routes_to_intraday_hot(tmp_path, monkeypatch, _stub_parse_format):
    """explicit INTRADAY -> INTRADAY_HOT (SCAN-6 슬라이스4: KRX 일봉 + KIS UN 분봉, no degrade)."""
    from engine.shared.market_data.market_session import ScanProfile

    captured = {}

    class _Report:
        path = tmp_path / "KR_INTRADAY_2026-06-04.json"

    def fake_execute(settings, *, market, profile, top_n, capture_rejects):
        captured["profile"] = profile
        _Report.path.write_text('{"x": 1}')
        return _Report()

    import v3_discord.scan_runner as sr
    monkeypatch.setattr(sr, "execute_live_scan", fake_execute)

    cog = _cog(tmp_path, settings={"_": "present"})
    cog._run_live_scan("KR", "INTRADAY", 5)
    assert captured["profile"] is ScanProfile.INTRADAY_HOT  # runnable hot scan, no CLOSE degrade
