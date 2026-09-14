"""Regression contracts for launchd jobs that guard unattended Shadow operation."""

from __future__ import annotations

import plistlib
from pathlib import Path, PurePosixPath

ROOT = Path(__file__).resolve().parents[2]


def test_digest_launchd_loads_telegram_env() -> None:
    plist_path = ROOT / "scripts/launchd/com.stockbot.v3.digest.plist"
    with plist_path.open("rb") as fh:
        job = plistlib.load(fh)
    deploy_root = PurePosixPath(job["WorkingDirectory"])

    assert job["Label"] == "com.stockbot.v3.digest"
    assert job["ProgramArguments"] == [
        str(deploy_root / ".venv/bin/python"),
        str(deploy_root / "scripts/run_daily_digest.py"),
        "--env-file",
        str(deploy_root / "env/trade.env"),
    ]


def test_shadow_heartbeat_launchd_contract() -> None:
    plist_path = ROOT / "scripts/launchd/com.stockbot.v3.heartbeat.plist"
    with plist_path.open("rb") as fh:
        job = plistlib.load(fh)
    deploy_root = PurePosixPath(job["WorkingDirectory"])

    assert job["Label"] == "com.stockbot.v3.heartbeat"
    assert job["ProgramArguments"] == [
        str(deploy_root / ".venv/bin/python"),
        "-m",
        "stockbot.app.runtime.runtime_watchdog",
        "--env-file",
        str(deploy_root / "env/trade.env"),
        "--threshold-sec",
        "180",
        "--max-restarts",
        "5",
        "--restart-window-sec",
        "300",
        "--log-json",
    ]
    assert job["StartInterval"] == 60
    assert job["RunAtLoad"] is True
    assert job["AbandonProcessGroup"] is True
    assert job["WorkingDirectory"] == str(deploy_root)


def test_verdict_plist_carries_kis_fallback_arg():
    """verdict 는 KRX 차단 시 KIS 폴백으로 forward 를 지속해야 한다(2026-07-21 owner 배치).
    이 인자가 빠지면 다음 KRX 차단 창에서 다시 조용히… 가 아니라 fail-loud 로 죽는다(수리됨) —
    폴백 인자가 있어야 죽지 않고 측정이 지속된다."""
    text = (ROOT / "scripts/launchd" / "com.stockbot.v3.discord.verdict.plist").read_text(
        encoding="utf-8"
    )
    assert "--kis-env-file" in text
    assert "run_eod_verdict.py" in text


def test_improvement_plist_contract():
    """improvement EOD 잡(2026-07-21 신설·평일 16:40): runner·KIS 폴백 인자·라벨."""
    text = (ROOT / "scripts/launchd" / "com.stockbot.v3.trader.improvement.plist").read_text(
        encoding="utf-8"
    )
    assert "run_eod_improvement.py" in text
    assert "--kis-env-file" in text
    assert "com.stockbot.v3.trader.improvement" in text
    assert "<integer>40</integer>" in text  # 16:40 — verdict(16:00)와 간격
