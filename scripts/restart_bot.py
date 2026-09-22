#!/usr/bin/env python3
"""STOCKBOT V3 bot launcher — cross-platform SSOT (Windows · macOS · Linux).

Parity with scripts/restart_bot.sh:
  start | stop [name] | restart | force | status | sweep | scan MODE

Safety defaults are unchanged:
  • Does not flip ENABLE_TRADING / kill / env secrets.
  • Spawns only via this process (PID ledger under .run/).
  • Duplicate spawn rejected via PID file + cmdline scan.
  • Immediate-death detection after start (~2s).

Usage:
  .venv/Scripts/python.exe scripts/restart_bot.py start
  .venv/Scripts/python.exe scripts/restart_bot.py stop trade_runner
  .venv/Scripts/python.exe scripts/restart_bot.py status
"""
from __future__ import annotations

import contextlib
import os
import shutil
import sys
import time
from pathlib import Path

_REPO = Path(__file__).resolve().parents[1]
if str(_REPO) not in sys.path:
    sys.path.insert(0, str(_REPO))

from stockbot.shared.utils.process_probe import (  # noqa: E402
    any_cmdline_contains,
    configure_utf8_stdio,
    process_alive,
    process_cmdline,
    repo_python,
    spawn_detached,
    terminate_pid,
)

RUN_DIR = _REPO / ".run"
LOG_DIR = _REPO / "logs"
DEFAULT_TRADE_ENV = _REPO / "env" / "trade.env"
DEFAULT_DISCORD_ENV = _REPO / "env" / "discord.env"
LOG_ROTATE_BYTES = 10 * 1024 * 1024
START_HEALTH_WAIT_S = 2.0
GRACEFUL_WAIT_S = 10.0

# name → (module, env path resolver key, extra argv)
# 대표님 2026-09-16: discord 표면 폐기(운영 표면 = 대시보드 + 텔레그램). 기동 경로에서 뺀다.
# 모듈·env 해석기는 남겨 두어 `start discord_bot` 을 이름으로 지정하면 아직 뜬다(되돌리기용).
_DAEMON_ORDER = ("trade_runner",)
_MODULES = {
    "discord_bot": "stockbot.surface.discord.main",
    "trade_runner": "stockbot.app.runner",
}


def _trade_env() -> Path:
    raw = os.environ.get("TRADE_ENV", "").strip()
    return Path(raw) if raw else DEFAULT_TRADE_ENV


def _discord_env() -> Path:
    raw = os.environ.get("DISCORD_ENV", "").strip()
    return Path(raw) if raw else DEFAULT_DISCORD_ENV


def _env_for(name: str) -> Path:
    if name == "discord_bot":
        return _discord_env()
    return _trade_env()


def _extra_for(name: str) -> list[str]:
    if name == "discord_bot":
        return ["--log-json"]
    return []


def pidfile(name: str) -> Path:
    return RUN_DIR / f"{name}.pid"


def _read_pid(name: str) -> int | None:
    path = pidfile(name)
    try:
        raw = path.read_text(encoding="utf-8").strip()
        pid = int(raw)
    except (OSError, ValueError):
        return None
    return pid if pid > 0 else None


def _pid_ours(pid: int | None, module: str) -> bool:
    if pid is None or not process_alive(pid):
        return False
    if not module:
        return True
    cmd = process_cmdline(pid) or ""
    return module in cmd


def is_running(name: str) -> bool:
    module = _MODULES.get(name, "")
    return _pid_ours(_read_pid(name), module)


def _rotate_log(logf: Path) -> None:
    try:
        if logf.is_file() and logf.stat().st_size > LOG_ROTATE_BYTES:
            prev = Path(str(logf) + ".prev")
            if prev.exists():
                prev.unlink()
            shutil.move(str(logf), str(prev))
    except OSError:
        return


def start_one(name: str) -> int:
    """Start one daemon. Return 0 on ok/skip, 1 on immediate death."""
    from stockbot.shared.legacy_retirement import require_legacy_authority
    require_legacy_authority()
    if name not in _MODULES:
        print(f"❌ unknown daemon: {name}")
        return 2
    module = _MODULES[name]
    env_path = _env_for(name)
    if is_running(name):
        print(f"[INFO] already running: {name} (PID={_read_pid(name)})")
        return 0
    py = repo_python(_REPO)
    if not Path(py).exists():
        print(f"❌ python missing: {py} (skip {name})")
        return 0
    if not env_path.is_file():
        print(f"❌ env file missing: {env_path} (skip {name})")
        return 0
    # Duplicate defense when the PID file was lost: same module + env path in cmdline.
    env_token = str(env_path)
    if any_cmdline_contains(module) and any_cmdline_contains(env_token):
        print(f"[INFO] already running (no PID file): {name} — spawn refused")
        return 0
    # Path separators differ on Windows; also accept forward-slash form.
    alt_env = env_token.replace("\\", "/")
    if alt_env != env_token and any_cmdline_contains(module) and any_cmdline_contains(alt_env):
        print(f"[INFO] already running (no PID file): {name} — spawn refused")
        return 0
    RUN_DIR.mkdir(parents=True, exist_ok=True)
    LOG_DIR.mkdir(parents=True, exist_ok=True)
    logf = LOG_DIR / f"{name}.log"
    _rotate_log(logf)
    argv = [py, "-m", module, "--env-file", str(env_path), *_extra_for(name)]
    log = open(logf, "ab", buffering=0)  # noqa: SIM115
    log.write(f"\n=== restart_bot start {time.strftime('%Y-%m-%d %H:%M:%S')} ===\n".encode())
    proc = spawn_detached(argv, cwd=_REPO, stdout=log, stderr=log)
    pid = proc.pid
    pidfile(name).write_text(f"{pid}\n", encoding="utf-8")
    time.sleep(START_HEALTH_WAIT_S)
    if not process_alive(pid):
        print(f"❌ start failed (exited immediately): {name}  PID={pid}")
        print(f"   ── last lines of {logf} ──")
        try:
            lines = logf.read_text(encoding="utf-8", errors="replace").splitlines()[-20:]
            for line in lines:
                print(f"   {line}")
        except OSError:
            pass
        with contextlib.suppress(OSError):
            pidfile(name).unlink(missing_ok=True)
        return 1
    print(f"✅ started: {name}  PID={pid}  log: {logf}")
    return 0


def _terminate(name: str, pid: int | None, module: str = "") -> None:
    module = module or _MODULES.get(name, "")
    if not pid:
        print(f"  [INFO] {name}: empty PID")
        return
    if not _pid_ours(pid, module):
        print(f"  [INFO] {name}: not ours or dead — no signal")
        return
    print(f"  → {name} (PID={pid}) terminate (graceful)…")
    terminate_pid(pid, force=False)
    deadline = time.monotonic() + GRACEFUL_WAIT_S
    while time.monotonic() < deadline:
        if not process_alive(pid):
            print(f"  ✅ {name} stopped")
            return
        time.sleep(1.0)
    print(f"  ⚠️ {name} ignored terminate — force kill")
    terminate_pid(pid, force=True)


def stop_one(name: str) -> int:
    if name not in _MODULES:
        print(f"❌ unknown daemon: {name}  (targets: {' '.join(_DAEMON_ORDER)})")
        return 2
    print(f"🛑 stopping {name}…(PID ledger only — other daemons untouched)")
    pf = pidfile(name)
    if not pf.is_file():
        print(f"[INFO] {name}: no PID file (already stopped or started outside launcher).")
        print("✅ stop complete")
        return 0
    pid = _read_pid(name)
    _terminate(name, pid)
    with contextlib.suppress(OSError):
        pf.unlink(missing_ok=True)
    print("✅ stop complete")
    return 0


def stop_all() -> int:
    print("🛑 stopping bots…(launcher PID files only)")
    found = False
    if RUN_DIR.is_dir():
        for pf in sorted(RUN_DIR.glob("*.pid")):
            found = True
            name = pf.stem
            pid = _read_pid(name)
            _terminate(name, pid)
            with contextlib.suppress(OSError):
                pf.unlink(missing_ok=True)
    if not found:
        print("[INFO] no launcher PID files. Orphans: use sweep (global — careful).")
    print("✅ stop complete")
    return 0


def start_all() -> int:
    print(
        f"🚀 STOCKBOT V3 start — single trade runner · trade env={_trade_env().name}"
    )
    code = 0
    for name in _DAEMON_ORDER:
        rc = start_one(name)
        if rc not in (0,):
            code = max(code, rc)
    print()
    print("  ▶ scans run in-process inside the trade runner (KST schedule).")
    print(f"  status: {sys.executable} {Path(__file__).name} status")
    print(f"  logs:   {LOG_DIR / 'trade_runner.log'}")
    print("  entry window KST 09:00-15:20 · live needs env 3-gate. Off-hours = manage only.")
    return code


def status() -> int:
    print("📊 STOCKBOT V3 status")
    for name in _DAEMON_ORDER:
        pf = pidfile(name)
        if is_running(name):
            print(f"  ✅ {name}  PID={_read_pid(name)}  RUNNING")
        else:
            print(f"  ⬜ {name}  STOPPED  ({pf if pf.exists() else 'no pidfile'})")
    return 0


def sweep_orphans() -> int:
    print("🧹 SWEEP: terminate global processes matching daemon modules")
    print("   ⚠️ also kills non-launcher sessions of the same modules.")
    any_found = False
    from stockbot.shared.utils.process_probe import pids_with_token

    for module in _MODULES.values():
        for pid in pids_with_token(module):
            any_found = True
            print(f"  found: {module} (PID={pid})")
            _terminate(f"sweep:{module}", pid, module)
    if not any_found:
        print("  (none)")
    print("✅ sweep complete")
    return 0


def run_scan(mode: str = "premarket") -> int:
    py = repo_python(_REPO)
    env_path = _trade_env()
    mode_l = mode.lower()
    if mode_l in ("premarket",):
        argv = [py, "-m", "stockbot.app.scan.scan_runner", "--env-file", str(env_path),
                "--scan-mode", "PREMARKET", "--log-json"]
        print("🔍 premarket scan…")
    elif mode_l in ("intraday", "intraday_hot"):
        argv = [py, "-m", "stockbot.app.scan.scan_runner", "--env-file", str(env_path),
                "--profile", "intraday_hot", "--log-json"]
        print("🔍 intraday scan…")
    elif mode_l in ("measurement", "eod"):
        argv = [py, "-m", "stockbot.app.scan.scan_runner", "--env-file", str(env_path),
                "--measurement"]
        print("🔍 EOD measurement scan…")
    else:
        print(f"❌ unknown scan mode: {mode}  (premarket | intraday | measurement)")
        return 2
    return _run_fg(argv)


def _run_fg(argv: list[str]) -> int:
    import subprocess

    return subprocess.call(argv, cwd=str(_REPO))


def usage() -> None:
    print(
        """STOCKBOT V3 bot launcher (cross-platform)
  python scripts/restart_bot.py [start]     start daemons (default)
  python scripts/restart_bot.py --force     stop then start
  python scripts/restart_bot.py restart     same
  python scripts/restart_bot.py --stop      stop all launcher-owned daemons
  python scripts/restart_bot.py stop NAME   stop one (trade_runner | discord_bot[폐기])
  python scripts/restart_bot.py sweep       ⚠️ global same-module kill
  python scripts/restart_bot.py --status    status
  python scripts/restart_bot.py scan MODE   premarket | intraday | measurement

Env:
  TRADE_ENV=...   default env/trade.env
  DISCORD_ENV=... default env/discord.env (missing file → skip discord)
"""
    )


def main(argv: list[str] | None = None) -> int:
    configure_utf8_stdio()
    args = list(sys.argv[1:] if argv is None else argv)
    cmd = args[0] if args else "start"
    RUN_DIR.mkdir(parents=True, exist_ok=True)
    LOG_DIR.mkdir(parents=True, exist_ok=True)

    if cmd in ("start", "--start"):
        return start_all()
    if cmd in ("--force", "force", "restart", "--restart"):
        stop_all()
        print()
        return start_all()
    if cmd in ("stop", "--stop"):
        if len(args) >= 2 and args[1]:
            return stop_one(args[1])
        return stop_all()
    if cmd in ("sweep", "--sweep"):
        return sweep_orphans()
    if cmd in ("status", "--status"):
        return status()
    if cmd == "scan":
        return run_scan(args[1] if len(args) >= 2 else "premarket")
    if cmd in ("help", "--help", "-h"):
        usage()
        return 0
    print(f"❌ unknown command: {cmd}")
    usage()
    return 2


if __name__ == "__main__":
    raise SystemExit(main())
