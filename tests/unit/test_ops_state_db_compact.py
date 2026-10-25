"""FIX-1025 B7: the deploy compacts the state databases right after the migration.

Generation 29 drops the tape and journal tables; the pages they held stay in the file until a VACUUM
(2026-10-25, a copy of the installed runtime.sqlite: 8.35 GB, 1,993,477 free pages after 28 -> 29,
179 MB after VACUUM in 4.4 s). `state_db.py compact` runs it on a stopped database nothing else holds
open, and `deploy-20261006.ps1` step v runs it between the first boot that migrates (o) and the runner
start (h). The fixture database is built from the real `rust/stock-domain/migrations/runtime.sql`.
"""

from __future__ import annotations

import json
import os
import re
import sqlite3
import subprocess
import sys
from pathlib import Path

import pytest

ROOT = Path(__file__).resolve().parents[2]
STATE_DB = ROOT / "scripts" / "ops" / "deploy" / "state_db.py"
DEPLOY = ROOT / "scripts" / "ops" / "deploy" / "deploy-20261006.ps1"
INSTALL = ROOT / "scripts" / "ops" / "opsbuttons" / "ops-install.ps1"
REHEARSAL = ROOT / "scripts" / "ops" / "deploy" / "migrate_rehearsal.py"
SCHEMA = ROOT / "rust" / "stock-domain" / "migrations" / "runtime.sql"
POWERSHELL = (
    Path(os.environ.get("SYSTEMROOT", r"C:\Windows"))
    / "System32"
    / "WindowsPowerShell"
    / "v1.0"
    / "powershell.exe"
)


def _compact(db: Path, *extra: str) -> tuple[int, dict]:
    done = subprocess.run(
        [sys.executable, str(STATE_DB), "compact", "--db", str(db), *extra],
        capture_output=True,
        text=True,
        encoding="utf-8",
        timeout=120,
        check=False,
    )
    return done.returncode, json.loads(done.stdout)


def _bloated(tmp: Path) -> Path:
    """A WAL runtime database at the schema's generation that grew and then dropped a large table."""
    db = tmp / "runtime.sqlite"
    conn = sqlite3.connect(db, isolation_level=None)
    conn.execute("PRAGMA journal_mode = WAL")
    conn.executescript(SCHEMA.read_text(encoding="utf-8"))
    conn.execute("PRAGMA user_version = 28")
    conn.execute("CREATE TABLE retired_tape (id INTEGER PRIMARY KEY, body TEXT NOT NULL)")
    conn.execute("BEGIN")
    conn.executemany(
        "INSERT INTO retired_tape (body) VALUES (?)", ((("x" * 2000),) for _ in range(4000))
    )
    conn.execute("COMMIT")
    conn.execute("PRAGMA wal_checkpoint(TRUNCATE)")
    conn.execute("DROP TABLE retired_tape")
    conn.close()
    return db


def test_compact_gives_back_the_freed_pages_and_keeps_the_generation(tmp_path: Path) -> None:
    db = _bloated(tmp_path)
    before = db.stat().st_size
    code, doc = _compact(db, "--wait-s", "0")
    assert code == 0, doc
    assert doc["user_version"] == 28
    assert doc["bytes_before"] == before
    assert doc["freelist_pages_before"] > 1000
    assert doc["freelist_pages_after"] == 0
    assert doc["bytes_after"] < before / 4
    assert doc["wal_bytes_after"] == 0
    assert doc["quick_check"] == "ok"
    for key in ("checkpoint_seconds", "vacuum_seconds", "quick_check_seconds", "seconds"):
        assert isinstance(doc[key], (int, float)), key
    conn = sqlite3.connect(f"{db.as_uri()}?mode=ro", uri=True)
    try:
        assert conn.execute("PRAGMA user_version").fetchone()[0] == 28
        assert (
            conn.execute(
                "SELECT count(*) FROM sqlite_master WHERE name = 'open_positions'"
            ).fetchone()[0]
            == 1
        )
    finally:
        conn.close()


def test_committed_rows_still_in_the_wal_survive(tmp_path: Path) -> None:
    db = _bloated(tmp_path)
    conn = sqlite3.connect(db, isolation_level=None)
    conn.execute("PRAGMA wal_autocheckpoint = 0")
    conn.execute("CREATE TABLE kept (v TEXT)")
    conn.execute("INSERT INTO kept VALUES ('after the checkpoint')")
    conn.close()
    code, doc = _compact(db, "--wait-s", "0")
    assert code == 0, doc
    conn = sqlite3.connect(f"{db.as_uri()}?mode=ro", uri=True)
    try:
        assert conn.execute("SELECT v FROM kept").fetchall() == [("after the checkpoint",)]
    finally:
        conn.close()


@pytest.mark.skipif(
    sys.platform != "win32", reason="the sole-access check is the Windows share mode"
)
def test_an_idle_reader_holding_the_file_refuses_and_changes_nothing(tmp_path: Path) -> None:
    db = _bloated(tmp_path)
    before = db.read_bytes()
    reader = sqlite3.connect(f"{db.as_uri()}?mode=ro", uri=True)
    try:
        reader.execute("SELECT count(*) FROM sqlite_master").fetchone()
        code, doc = _compact(db, "--wait-s", "0")
    finally:
        reader.close()
    assert code == 1, doc
    assert doc["refused"].startswith("held open by another process")
    assert str(db) in doc["held"]
    # Restart Manager names this test's own process as the holder.
    assert any(f"pid {os.getpid()}" in holder for holder in doc["holders"]), doc["holders"]
    assert db.read_bytes() == before


def test_a_missing_database_refuses(tmp_path: Path) -> None:
    code, doc = _compact(tmp_path / "absent.sqlite", "--wait-s", "0")
    assert code == 1 and "is missing" in doc["refused"]
    assert not (tmp_path / "absent.sqlite").exists()


# ---- the deploy script: step v between the migrating first boot (o) and the runner start (h)


def _deploy() -> str:
    return DEPLOY.read_text(encoding="utf-8")


def test_step_v_runs_between_o_and_h_and_is_no_shadow_step() -> None:
    text = _deploy()
    order = text[text.index("$order = [ordered]@{") :]
    order = order[: order.index("\n}")]
    letters = re.findall(r"'([a-z])' = \{", order)
    assert letters.index("o") + 1 == letters.index("v") == letters.index("h") - 1, letters
    assert "'v' = { Step-V-Compact }" in order
    shadow = re.search(r"\$shadowSteps = @\(([^)]*)\)", text).group(1)
    assert "'v'" not in shadow
    # The install phase without -ShadowStart leaves v out with o (no migration ran, the desk may hold the file).
    install = re.search(r"Where-Object \{ @\(([^)]*)\) -notcontains \$_ \}", text).group(1)
    assert "'v'" in install and "'o'" in install


def test_step_v_compacts_each_state_database_and_logs_it() -> None:
    text = _deploy()
    start = text.index("function Step-V-Compact {")
    body = text[start : text.index("\nfunction ", start + 1)]
    assert "foreach ($name in $StateDbs.Keys)" in body
    assert "Get-StateDbPath $name" in body
    assert "'compact'" in body and "$StateDbPy" in body
    assert "Invoke-Change" in body
    assert "Get-StackProcesses" in body
    for field in ("bytes_before", "bytes_after", "vacuum_seconds", "quick_check"):
        assert field in body, field


def test_the_install_button_accepts_step_v() -> None:
    text = INSTALL.read_text(encoding="utf-8")
    pattern = re.search(r"-cnotmatch '(\^\[[^']*\]\$)'", text).group(1)
    assert (
        re.fullmatch(pattern, "v") and re.fullmatch(pattern, "p") and not re.fullmatch(pattern, "q")
    )


def test_the_rehearsal_compacts_its_migrated_copies() -> None:
    text = REHEARSAL.read_text(encoding="utf-8")
    assert '"compact"' in text


@pytest.mark.skipif(not POWERSHELL.exists(), reason="Windows PowerShell 5.1 runs the deploy")
def test_the_touched_scripts_parse_and_stay_ascii() -> None:
    for script in (DEPLOY, INSTALL):
        raw = script.read_bytes()
        assert all(byte < 128 for byte in raw), script
        check = (
            "$e = $null; [void][System.Management.Automation.Language.Parser]::ParseFile("
            f"'{script}', [ref]$null, [ref]$e); if ($e.Count) {{ $e | ForEach-Object {{ $_.ToString() }}; exit 1 }}"
        )
        done = subprocess.run(
            [str(POWERSHELL), "-NoProfile", "-NonInteractive", "-Command", check],
            capture_output=True,
            text=True,
            encoding="oem",
            errors="replace",
            timeout=120,
            check=False,
        )
        assert done.returncode == 0, (script, done.stdout, done.stderr)
