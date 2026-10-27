"""Review F-2 (2026-10-13): the ops buttons' paper-holding guard (`scripts/ops/opsbuttons/ops-common.ps1`
`Get-PaperHoldingReason`), which shadow stop and shadow restart call before taking the stack down.

It must fail closed: an unread config, status or database is a refusal, never "no paper account". It must also count
only what is still at stake, since runtime.sqlite keeps closed lots at zero shares and sealed orders in place.

The function runs in Windows PowerShell 5.1, the shell the buttons' scheduled tasks use, against a fixture state
directory. Its database is built from the real `rust/stock-domain/migrations/runtime.sql`.
"""

from __future__ import annotations

import json
import os
import sqlite3
import subprocess
import sys
from pathlib import Path

import pytest

ROOT = Path(__file__).resolve().parents[2]
COMMON = ROOT / "scripts" / "ops" / "opsbuttons" / "ops-common.ps1"
SCHEMA = ROOT / "rust" / "stock-domain" / "migrations" / "runtime.sql"
# The execution chain's tables in the same database (execution_intents, execution_truth, open_orders), read too.
CHAIN = ROOT / "rust" / "stock-domain" / "migrations" / "execution_chain.sql"
POWERSHELL = Path(os.environ.get("SystemRoot", r"C:\Windows")) / "System32" / "WindowsPowerShell" / "v1.0" / "powershell.exe"

pytestmark = pytest.mark.skipif(not POWERSHELL.exists(), reason="Windows PowerShell 5.1 is the buttons' shell")

PAPER = "KR-PAPER-1"


def _config(tmp: Path, paper: object | None) -> Path:
    doc: dict[str, object] = {"schema": "shadow_config.v1", "accounts": []}
    if paper is not None:
        doc["paper"] = paper
    path = tmp / "shadow_config.json"
    path.write_text(json.dumps(doc), encoding="utf-8")
    return path


def _status(state: Path, accounts: list[dict[str, object]]) -> None:
    doc = {"schema": "paper_account_status.v1", "accounts": accounts}
    (state / "paper_account_status.json").write_text(json.dumps(doc), encoding="utf-8")


def _row(conn: sqlite3.Connection, table: str, values: dict[str, object]) -> None:
    """One row with every NOT NULL column filled: the given values, else a placeholder the CHECKs accept."""
    row: dict[str, object] = {}
    for _cid, name, kind, notnull, default, _pk in conn.execute(f"PRAGMA table_info({table})"):
        if name in values:
            row[name] = values[name]
        elif notnull and default is None:
            if name == "market":
                row[name] = "KR"
            elif name == "side":
                row[name] = "BUY"
            elif name == "order_kind":
                row[name] = "LIMIT"
            else:
                row[name] = 1 if "INT" in kind.upper() else f"{name}-{len(row)}"
    cols = ",".join(row)
    conn.execute(f"INSERT INTO {table} ({cols}) VALUES ({','.join('?' * len(row))})", list(row.values()))


def _db(state: Path, positions: list[int] = (), orders: list[str] = ()) -> None:
    conn = sqlite3.connect(state / "runtime.sqlite")
    conn.executescript(SCHEMA.read_text(encoding="utf-8"))
    conn.executescript(CHAIN.read_text(encoding="utf-8"))
    for i, qty in enumerate(positions):
        _row(conn, "open_positions", {"position_id": f"p{i}", "account_id": PAPER, "qty_raw": qty})
    for i, order_state in enumerate(orders):
        _row(conn, "open_orders", {"intent_id": f"o{i}", "idempotency_key": f"k{i}", "account_id": PAPER, "state": order_state})
    conn.commit()
    conn.close()


def _reason(state: Path, config: Path, python: str = sys.executable, common: Path = COMMON) -> str:
    script = (
        f". '{common}'; $r = Get-PaperHoldingReason '{state}' '{python}' '{config}'; "
        "if ($null -eq $r) { 'PASS' } else { 'REFUSE: ' + $r }"
    )
    done = subprocess.run(
        [str(POWERSHELL), "-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-Command",
         "$ErrorActionPreference = 'Stop'; " + script],
        # Windows PowerShell writes the console's OEM code page; its exception text is localized (cp949 here).
        capture_output=True, text=True, encoding="oem", errors="replace", timeout=120,
    )
    assert done.returncode == 0, done.stderr
    return done.stdout.strip()


@pytest.fixture()
def state(tmp_path: Path) -> Path:
    path = tmp_path / "state"
    path.mkdir()
    return path


def test_no_paper_declared_and_no_status_passes(tmp_path: Path, state: Path) -> None:
    assert _reason(state, _config(tmp_path, None)) == "PASS"


def test_a_declared_account_without_the_status_file_refuses(tmp_path: Path, state: Path) -> None:
    _db(state)
    out = _reason(state, _config(tmp_path, {"account_id": PAPER, "market": "KR"}))
    assert out.startswith("REFUSE: ") and "is missing" in out and PAPER in out


def test_an_unreadable_config_refuses(tmp_path: Path, state: Path) -> None:
    out = _reason(state, tmp_path / "absent.json")
    assert out.startswith("REFUSE: ") and "could not be read" in out


def test_a_corrupt_status_file_refuses(tmp_path: Path, state: Path) -> None:
    (state / "paper_account_status.json").write_text("{not json", encoding="utf-8")
    out = _reason(state, _config(tmp_path, None))
    assert out.startswith("REFUSE: ") and "could not be read" in out


def test_a_missing_database_refuses(tmp_path: Path, state: Path) -> None:
    _status(state, [{"account_id": PAPER, "reason_code": None}])
    out = _reason(state, _config(tmp_path, [{"account_id": PAPER}]))
    assert out.startswith("REFUSE: ") and "holdings could not be read" in out


def test_closed_lots_and_sealed_orders_pass(tmp_path: Path, state: Path) -> None:
    _status(state, [{"account_id": PAPER, "reason_code": None}])
    _db(state, positions=[0, 0], orders=["FILLED", "CANCELLED", "REJECTED"])
    assert _reason(state, _config(tmp_path, {"account_id": PAPER})) == "PASS"


def test_a_held_lot_refuses(tmp_path: Path, state: Path) -> None:
    _status(state, [{"account_id": PAPER, "reason_code": None}])
    _db(state, positions=[0, 10])
    out = _reason(state, _config(tmp_path, {"account_id": PAPER}))
    assert out.startswith("REFUSE: ") and f"positions: {PAPER} x1" in out and "kill first" in out


@pytest.mark.parametrize("order_state", ["INTENT", "SUBMITTED", "ACK", "PARTIAL", "PENDING_CANCEL", "UNKNOWN_RECOVERY"])
def test_a_working_order_refuses(tmp_path: Path, state: Path, order_state: str) -> None:
    _status(state, [{"account_id": PAPER, "reason_code": None}])
    _db(state, orders=["FILLED", order_state])
    out = _reason(state, _config(tmp_path, {"account_id": PAPER}))
    assert out.startswith("REFUSE: ") and f"working orders: {PAPER} x1" in out


def test_an_account_only_the_config_declares_is_still_read(tmp_path: Path, state: Path) -> None:
    # The status file names no account (an older runner) - the declared one is checked all the same.
    _status(state, [])
    _db(state, positions=[5])
    out = _reason(state, _config(tmp_path, [{"account_id": PAPER}]))
    assert out.startswith("REFUSE: ") and f"positions: {PAPER} x1" in out


def test_broker_holdings_flag_refuses(tmp_path: Path, state: Path) -> None:
    _status(state, [{"account_id": PAPER, "reason_code": "PAPER_ACCOUNT_HOLDINGS_PRESENT"}])
    out = _reason(state, _config(tmp_path, {"account_id": PAPER}))
    assert out.startswith("REFUSE: ") and "PAPER_ACCOUNT_HOLDINGS_PRESENT" in out


# ---- the shared file (deploy\paper-holding.ps1) and the deploy script's -Rollback (SB-48 D1)

DEPLOY = ROOT / "scripts" / "ops" / "deploy"


def test_buttons_without_the_shared_file_refuse(tmp_path: Path, state: Path) -> None:
    # ops-common.ps1 alone (neither layout's deploy\paper-holding.ps1 beside it): every call refuses.
    alone = tmp_path / "alone"
    alone.mkdir()
    (alone / "ops-common.ps1").write_bytes(COMMON.read_bytes())
    out = _reason(state, _config(tmp_path, None), common=alone / "ops-common.ps1")
    assert out.startswith("REFUSE: ") and "paper-holding.ps1 is missing" in out


def _rollback_body() -> list[str]:
    text = (DEPLOY / "deploy-20261006.ps1").read_text(encoding="utf-8")
    start = text.index("function Invoke-Rollback {")
    end = text.index("\nfunction ", start + 1)
    return [line for line in text[start:end].splitlines() if not line.lstrip().startswith("#")]


def test_rollback_reads_the_paper_holdings_before_it_touches_anything() -> None:
    body = _rollback_body()
    first = lambda token: next(i for i, line in enumerate(body) if token in line)  # noqa: E731
    check = first("Get-PaperHoldingReason")
    assert "Assert (-not $paper)" in body[check + 1]
    for change in ("Invoke-Change", "Stop-Stack", "Disable-ScheduledTask", "Stop-Process"):
        assert check < first(change), change


def test_the_deploy_script_and_the_pinned_copy_carry_the_shared_file() -> None:
    deploy = (DEPLOY / "deploy-20261006.ps1").read_text(encoding="utf-8")
    assert "Join-Path $PSScriptRoot 'paper-holding.ps1'" in deploy
    register = (ROOT / "scripts" / "ops" / "opsbuttons" / "register-ops-tasks.ps1").read_text(encoding="utf-8")
    assert "To = 'deploy\\paper-holding.ps1'" in register


def test_the_touched_scripts_parse_and_stay_ascii() -> None:
    scripts = [COMMON, DEPLOY / "paper-holding.ps1", DEPLOY / "deploy-20261006.ps1",
               COMMON.with_name("ops-shadow-up.ps1"), COMMON.with_name("ops-shadow-stop.ps1"),
               COMMON.with_name("register-ops-tasks.ps1")]
    for path in scripts:
        assert path.read_bytes().isascii(), path
        probe = (
            f"$t = $null; $e = $null; [void][System.Management.Automation.Language.Parser]::ParseFile('{path}', "
            "[ref]$t, [ref]$e); $e.Count"
        )
        done = subprocess.run([str(POWERSHELL), "-NoProfile", "-NonInteractive", "-Command", probe],
                              capture_output=True, text=True, encoding="oem", errors="replace", timeout=120)
        assert done.stdout.strip() == "0", (path, done.stdout, done.stderr)
