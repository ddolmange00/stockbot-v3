"""``scripts/ops/migrate_core_screens.py`` — the per-date core screen files → the analysis lake (CLEAN-5).

Locks: a dry run writes nothing; ``--apply`` stores every readable file and reads it back as the file's
own ``to_dict()`` (KR and US — the US rows carry the market-axis keys a KR row omits); a second run finds
them already there; an unreadable file is counted and fails the run without stopping the others; a
session the lake holds with another screen is kept, not overwritten. The old files are never touched.
"""
from __future__ import annotations

import importlib.util
import json
from pathlib import Path

from stockbot.shared.contracts.core_screen import (
    CoreScreenSnapshot,
    core_screen_dates,
    read_core_screen,
    save_core_screen_snapshot,
)
from tests.unit.test_core_screen import _build, _universe, _us_documents

_SCRIPT = Path(__file__).resolve().parents[2] / "scripts" / "ops" / "migrate_core_screens.py"


def _module():
    spec = importlib.util.spec_from_file_location("migrate_core_screens", _SCRIPT)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def _us_snapshot() -> CoreScreenSnapshot:
    """A US screen as the producer writes it (the Rust core screen's golden document)."""
    return CoreScreenSnapshot.from_dict(json.loads(_us_documents()[0]))


def _write(directory: Path, name: str, payload: dict | str) -> Path:
    directory.mkdir(parents=True, exist_ok=True)
    path = directory / name
    text = payload if isinstance(payload, str) else json.dumps(payload, ensure_ascii=False)
    path.write_text(text, encoding="utf-8")
    return path


def test_files_move_to_the_lake_and_read_back_as_themselves(tmp_path, capsys):
    kr = _build(_universe(30))
    us = _us_snapshot()
    observe, us_observe, lake = tmp_path / "observe", tmp_path / "us" / "observe", tmp_path / "lake"
    kr_file = _write(observe / "core_screen", f"KR_{kr.trading_date}.json", kr.to_dict())
    _write(us_observe / "core_screen", f"US_{us.trading_date}.json", us.to_dict())
    _write(observe / "core_screen", "KR_2026-08-04.json", "{not json")
    argv = ["--observe-dir", str(observe), "--us-observe-dir", str(us_observe),
            "--analysis-root", str(lake)]
    main = _module().main

    assert main(argv) == 1  # the broken file fails the run, the others are still checked
    dry = json.loads(capsys.readouterr().out.splitlines()[0])
    assert (dry["would_write"], dry["failed"], dry["written"]) == (2, 1, 0)
    assert core_screen_dates(market="KR", analysis_root=lake) == []

    assert main([*argv, "--apply"]) == 1
    applied = json.loads(capsys.readouterr().out.splitlines()[0])
    assert (applied["written"], applied["failed"]) == (2, 1)
    assert read_core_screen("KR", kr.trading_date, analysis_root=lake).snapshot.to_dict() == kr.to_dict()
    back = read_core_screen("US", us.trading_date, analysis_root=lake).snapshot
    assert back.to_dict() == us.to_dict()
    assert back.rows[0].exchange and back.rows[0].shares_asof  # the US market-axis keys came back
    assert (back.rows[0].exchange, back.rows[0].shares_asof) == (us.rows[0].exchange, us.rows[0].shares_asof)
    assert kr_file.exists()  # the old files are only read

    assert main([*argv, "--apply"]) == 1
    again = json.loads(capsys.readouterr().out.splitlines()[0])
    assert (again["already"], again["written"]) == (2, 0)


def test_a_session_the_lake_already_holds_differently_is_kept(tmp_path, capsys):
    newer = _build(_universe(30), generated_at_utc="2026-08-05T00:00:00+00:00")
    older = _build(_universe(30))
    observe, lake = tmp_path / "observe", tmp_path / "lake"
    save_core_screen_snapshot(newer, analysis_root=lake)
    _write(observe / "core_screen", f"KR_{older.trading_date}.json", older.to_dict())

    code = _module().main([
        "--observe-dir", str(observe), "--us-observe-dir", str(tmp_path / "none"),
        "--analysis-root", str(lake), "--apply",
    ])
    out = capsys.readouterr().out
    assert code == 0
    assert json.loads(out.splitlines()[0])["conflict"] == 1
    held = read_core_screen("KR", newer.trading_date, analysis_root=lake).snapshot
    assert held.generated_at_utc == "2026-08-05T00:00:00+00:00"
