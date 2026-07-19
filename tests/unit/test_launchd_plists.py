"""Regression contracts for launchd jobs that guard unattended Shadow operation."""

from __future__ import annotations

import plistlib
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]


def test_digest_launchd_loads_telegram_env() -> None:
    plist_path = ROOT / "scripts/launchd/com.stockbot.v3.digest.plist"
    with plist_path.open("rb") as fh:
        job = plistlib.load(fh)

    assert job["Label"] == "com.stockbot.v3.digest"
    assert job["ProgramArguments"] == [
        str(ROOT / ".venv/bin/python"),
        str(ROOT / "scripts/run_daily_digest.py"),
        "--env-file",
        str(ROOT / "env/trade.env"),
    ]


def test_shadow_heartbeat_launchd_contract() -> None:
    plist_path = ROOT / "scripts/launchd/com.stockbot.v3.heartbeat.plist"
    with plist_path.open("rb") as fh:
        job = plistlib.load(fh)

    assert job["Label"] == "com.stockbot.v3.heartbeat"
    assert job["ProgramArguments"] == [
        str(ROOT / ".venv/bin/python"),
        "-m",
        "trade.infra.runtime.heartbeat_check",
        "--env-file",
        str(ROOT / "env/trade.env"),
        "--threshold-sec",
        "180",
        "--loops",
        "observe",
        "--log-json",
    ]
    assert job["StartInterval"] == 60
    assert job["RunAtLoad"] is True
    assert job["WorkingDirectory"] == str(ROOT)
