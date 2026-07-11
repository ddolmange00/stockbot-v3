"""Runner (single trade-process entry point) — offline boot dispatch + scan scheduler.

No network: the trade loop is exercised only via --dry-dispatch (boot + mode resolve,
no loop run) and the scan scheduler's _run_scan is monkeypatched (marker/window/catch-up
logic only).
"""
from __future__ import annotations

import threading
from datetime import datetime
from zoneinfo import ZoneInfo

import pytest
from trade.infra import runner
from trade.shared.utils.env_loader import Settings

_KST = ZoneInfo("Asia/Seoul")
PAPER_URL = "https://openapivts.koreainvestment.com:29443"
PROD_URL = "https://openapi.koreainvestment.com:9443"


def _env_file(tmp_path, *, mode="shadow", kis_env="paper", base=PAPER_URL, enable="false"):
    p = tmp_path / "trade.env"
    p.write_text(
        f"KIS_ENV={kis_env}\n"
        f"KIS_BASE_URL={base}\n"
        "KIS_APP_KEY=" + "k" * 36 + "\n"
        "KIS_APP_SECRET=" + "s" * 180 + "\n"
        "KIS_ACCOUNT_NO=12345678\n"
        f"ENABLE_TRADING={enable}\n"
        f"TRADE_MODE={mode}\n"
        f"SHARED_STATE_DIR={tmp_path / 'state'}\n"
        f"SHARED_LOG_DIR={tmp_path / 'logs'}\n"
    )
    return str(p)


# --------------------------- boot dispatch ---------------------------

def test_dry_dispatch_shadow_boots_and_returns(tmp_path):
    runner.main(["--env-file", _env_file(tmp_path, mode="shadow"), "--no-scan", "--dry-dispatch"])


def test_dry_dispatch_live_prod_boots_without_order_client(tmp_path):
    # live + prod + ENABLE_TRADING=false: guard passes (confirm only required when enabled),
    # dry-dispatch returns before order_loop.main -> no KisOrderClient is ever built.
    runner.main([
        "--env-file", _env_file(tmp_path, mode="live", kis_env="prod", base=PROD_URL),
        "--no-scan", "--dry-dispatch",
    ])


def test_bad_trade_mode_exits_nonzero(tmp_path):
    p = tmp_path / "trade.env"
    p.write_text(
        f"KIS_ENV=paper\nKIS_BASE_URL={PAPER_URL}\nKIS_APP_KEY={'k' * 36}\n"
        f"KIS_APP_SECRET={'s' * 180}\nKIS_ACCOUNT_NO=12345678\nENABLE_TRADING=false\n"
        f"TRADE_MODE=bogus\nSHARED_STATE_DIR={tmp_path / 'state'}\nSHARED_LOG_DIR={tmp_path / 'logs'}\n"
    )
    with pytest.raises(SystemExit) as exc:
        runner.main(["--env-file", str(p), "--no-scan", "--dry-dispatch"])
    assert exc.value.code == 1


def test_boot_guard_failure_exits_nonzero(tmp_path):
    p = tmp_path / "bad.env"
    p.write_text("KIS_ENV=bogus\nKIS_BASE_URL=https://example.com\n")
    with pytest.raises(SystemExit) as exc:
        runner.main(["--env-file", str(p), "--no-scan", "--dry-dispatch"])
    assert exc.value.code == 1


# --------------------------- scan scheduler ---------------------------

def _scheduler(tmp_path):
    settings = Settings({"SHARED_STATE_DIR": str(tmp_path / "state")}, "test")
    sched = runner._ScanScheduler(settings, stop=threading.Event())
    calls: list[str] = []
    sched._run_scan = lambda mode: calls.append(mode)  # type: ignore[method-assign]
    return sched, calls


def _at(h, m):
    return datetime(2026, 6, 1, h, m, tzinfo=_KST)  # 2026-06-01 = Monday


def test_slot_triggers_in_window_and_marks_done(tmp_path):
    sched, calls = _scheduler(tmp_path)
    # premarket window 0830-1520; 09:00 is inside.
    assert sched._maybe_scan("premarket", "PREMARKET", 830, 1520, _at(9, 0)) is True
    assert calls == ["PREMARKET"]
    # second call same day -> done marker present -> no re-run
    assert sched._maybe_scan("premarket", "PREMARKET", 830, 1520, _at(9, 5)) is False
    assert calls == ["PREMARKET"]


def test_slot_not_yet_due_before_start(tmp_path):
    sched, calls = _scheduler(tmp_path)
    assert sched._maybe_scan("orb0906", "INTRADAY", 906, 1000, _at(9, 0)) is False
    assert calls == []


def test_slot_window_elapsed_marks_done_no_backlog(tmp_path):
    sched, calls = _scheduler(tmp_path)
    # intraday1 window 1000-1130; 12:00 is past expiry -> mark done, do NOT run a backlog scan
    assert sched._maybe_scan("intraday1", "INTRADAY", 1000, 1130, _at(12, 0)) is False
    assert calls == []
    assert sched._done_marker("intraday1", "20260601").exists()


def test_catch_up_fires_when_late_but_still_in_window(tmp_path):
    sched, calls = _scheduler(tmp_path)
    # premarket 0830-1520: booting late at 14:00 (still in window, not done) -> catch-up fires once
    assert sched._maybe_scan("premarket", "PREMARKET", 830, 1520, _at(14, 0)) is True
    assert calls == ["PREMARKET"]


def test_three_failures_gives_up_for_day(tmp_path):
    sched, _ = _scheduler(tmp_path)

    def boom(mode):
        raise RuntimeError("scan blew up")

    sched._run_scan = boom  # type: ignore[method-assign]
    for _ in range(3):
        # each failing attempt returns True (triggered) but no done marker until the 3rd
        assert sched._maybe_scan("premarket", "PREMARKET", 830, 1520, _at(9, 0)) is True
    assert sched._done_marker("premarket", "20260601").exists()  # gave up -> marked done


def test_measurement_slot_routes_measurement_mode(tmp_path):
    sched, calls = _scheduler(tmp_path)
    assert sched._maybe_scan("measurement", "MEASUREMENT", 1610, 2359, _at(17, 0)) is True
    assert calls == ["MEASUREMENT"]


def test_old_markers_cleaned_today_kept(tmp_path):
    sched, _ = _scheduler(tmp_path)
    old = sched._marker_dir / "scan.premarket.20250101.done"
    today = sched._marker_dir / "scan.premarket.20260601.done"
    old.touch()
    today.touch()
    sched._cleanup_old_markers("20260601")
    assert not old.exists()
    assert today.exists()
