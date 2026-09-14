"""Cross-platform process identity probes (cmdline / module token match).

Replaces /bin/ps and /usr/bin/pgrep so Windows and POSIX share one SSOT.
Uses psutil when available (declared dependency); falls back to OS tools.
"""
from __future__ import annotations

import os
import subprocess
import sys
from datetime import UTC, datetime
from pathlib import Path


def _windowless_argv(argv):
    """Use the GUI Python launcher when a Windows child must not own a console.

    A venv ``python.exe`` is a redirector that starts the base interpreter.  Even when the
    redirector receives ``CREATE_NO_WINDOW``, that second console-subsystem process can acquire a
    Windows Terminal window.  The sibling ``pythonw.exe`` follows the same venv while keeping the
    whole process tree windowless.  Non-Python commands and installations without pythonw are left
    unchanged and still receive ``CREATE_NO_WINDOW`` below.
    """
    command = list(argv)
    if sys.platform != "win32" or not command:
        return command
    executable = Path(os.fspath(command[0]))
    if executable.name.casefold() != "python.exe":
        return command
    pythonw = executable.with_name("pythonw.exe")
    if pythonw.is_file():
        command[0] = str(pythonw)
    return command


def run_without_console(argv, **kwargs):
    """Run a child with an explicit UTF-8 pipe protocol and no Windows console flash."""
    child_env = dict(os.environ if kwargs.get("env") is None else kwargs["env"])
    child_env["PYTHONIOENCODING"] = "utf-8"
    kwargs["env"] = child_env
    if kwargs.get("text") and "encoding" not in kwargs:
        kwargs["encoding"] = "utf-8"
        kwargs.setdefault("errors", "replace")
    if sys.platform == "win32":
        no_window = getattr(subprocess, "CREATE_NO_WINDOW", 0x08000000)
        kwargs["creationflags"] = int(kwargs.get("creationflags", 0)) | no_window
    return subprocess.run(_windowless_argv(argv), **kwargs)


def configure_utf8_stdio() -> None:
    """Make operator-facing Python output independent of the Windows ANSI code page.

    Redirected stdout/stderr use the system locale on Windows (often CP949).  Operational
    entrypoints intentionally print Korean text, arrows, dashes, and status emoji, so a strict
    locale encoder can otherwise turn a successful action into ``UnicodeEncodeError``.  Keep
    failures visible with replacement rather than allowing status reporting itself to crash.
    """
    # Child Python processes inherit environment variables, not the reconfigured stream objects.
    # Keep the whole process tree on the same protocol when this entrypoint later spawns work.
    os.environ["PYTHONIOENCODING"] = "utf-8"
    for stream in (sys.stdout, sys.stderr):
        reconfigure = getattr(stream, "reconfigure", None)
        if reconfigure is None:
            continue
        try:
            reconfigure(encoding="utf-8", errors="backslashreplace")
        except (OSError, ValueError):
            # Frozen/windowed apps may expose a closed or synthetic stream.  Their child process
            # protocol is still covered by ``spawn_detached`` / the desktop wrapper.
            continue


def repo_python(repo_root: Path, *, fallback: str | None = None) -> str:
    """Prefer the project venv interpreter on both Windows and POSIX."""
    if sys.platform == "win32":
        candidates = (
            repo_root / ".venv" / "Scripts" / "python.exe",
            repo_root / ".venv" / "Scripts" / "python",
        )
    else:
        candidates = (repo_root / ".venv" / "bin" / "python",)
    for path in candidates:
        if path.is_file():
            return str(path)
    return fallback or sys.executable


def process_cmdline(pid: int) -> str | None:
    """Return the full command line for *pid*, or None if dead / unreadable."""
    try:
        import psutil

        proc = psutil.Process(pid)
        if not proc.is_running():
            return None
        parts = proc.cmdline()
        if parts:
            return " ".join(parts)
        # Windows services / protected processes may hide argv; name is weaker.
        name = proc.name()
        return name or None
    except Exception:
        pass
    if sys.platform == "win32":
        return _win_wmic_cmdline(pid)
    return _posix_ps_cmdline(pid)


def process_alive(pid: int) -> bool:
    """True if *pid* exists (may still be a reused PID — pair with cmdline check)."""
    if pid <= 0:
        return False
    try:
        import psutil

        return psutil.pid_exists(pid)
    except Exception:
        pass
    try:
        os.kill(pid, 0)
        return True
    except (OSError, SystemError):
        return False


def process_started_at_utc(pid: int) -> str | None:
    """Return the OS process creation time as an aware UTC ISO string."""
    if pid <= 0:
        return None
    try:
        import psutil

        started = datetime.fromtimestamp(psutil.Process(pid).create_time(), tz=UTC)
        return started.isoformat()
    except Exception:
        return None


def any_cmdline_contains(token: str) -> bool:
    """True if any process cmdline contains *token* (pgrep -f equivalent)."""
    if not token:
        return False
    try:
        import psutil

        for proc in psutil.process_iter(attrs=["cmdline"]):
            try:
                parts = proc.info.get("cmdline") or []
            except (psutil.Error, TypeError):
                continue
            if not parts:
                continue
            if token in " ".join(parts):
                return True
        return False
    except Exception:
        pass
    if sys.platform == "win32":
        return _win_scan_token(token)
    return _posix_pgrep(token)


def pids_with_token(token: str) -> list[int]:
    """All PIDs whose cmdline contains *token*."""
    out: list[int] = []
    if not token:
        return out
    try:
        import psutil

        for proc in psutil.process_iter(attrs=["pid", "cmdline"]):
            try:
                parts = proc.info.get("cmdline") or []
                pid = int(proc.info["pid"])
            except (psutil.Error, TypeError, ValueError, KeyError):
                continue
            if parts and token in " ".join(parts):
                out.append(pid)
        return out
    except Exception:
        pass
    if sys.platform != "win32":
        try:
            completed = subprocess.run(
                ["pgrep", "-f", token],
                capture_output=True, text=True, timeout=5, check=False,
            )
            if completed.returncode == 0:
                for line in completed.stdout.splitlines():
                    line = line.strip()
                    if line.isdigit():
                        out.append(int(line))
        except (OSError, subprocess.SubprocessError):
            return out
    return out


def terminate_pid(pid: int, *, force: bool = False) -> None:
    """Send graceful terminate (or kill if force). No-op on missing PID."""
    try:
        import psutil

        proc = psutil.Process(pid)
        if force:
            proc.kill()
        else:
            proc.terminate()
        return
    except Exception:
        pass
    if sys.platform == "win32":
        flag = "/F" if force else ""
        try:
            subprocess.run(
                ["taskkill", flag, "/PID", str(pid)] if force else ["taskkill", "/PID", str(pid)],
                capture_output=True, timeout=5, check=False,
            )
        except (OSError, subprocess.SubprocessError):
            return
        return
    import signal

    try:
        os.kill(pid, signal.SIGKILL if force else signal.SIGINT)
    except OSError:
        return


def spawn_detached(
    argv: list[str],
    *,
    cwd: str | Path,
    env: dict[str, str] | None = None,
    stdout=None,
    stderr=None,
) -> subprocess.Popen:
    """Start a background process that outlives the parent shell/app."""
    child_env = dict(os.environ if env is None else env)
    child_env["PYTHONIOENCODING"] = "utf-8"
    kwargs: dict = {
        "cwd": str(cwd),
        "env": child_env,
        "stdout": stdout,
        "stderr": stderr,
        "stdin": subprocess.DEVNULL,
    }
    if sys.platform == "win32":
        # CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW.  DETACHED_PROCESS must not be combined with
        # CREATE_NO_WINDOW: Windows ignores CREATE_NO_WINDOW in that combination.
        create_flags = 0x00000200 | 0x08000000
        kwargs["creationflags"] = create_flags
        kwargs["close_fds"] = True
    else:
        kwargs["start_new_session"] = True
    return subprocess.Popen(_windowless_argv(argv), **kwargs)


def _posix_ps_cmdline(pid: int) -> str | None:
    try:
        out = subprocess.run(
            ["ps", "-p", str(int(pid)), "-o", "command="],
            capture_output=True, text=True, timeout=5, check=False,
        )
    except (OSError, subprocess.SubprocessError):
        return None
    return out.stdout.strip() if out.returncode == 0 and out.stdout.strip() else None


def _posix_pgrep(token: str) -> bool:
    try:
        out = subprocess.run(
            ["pgrep", "-f", token],
            capture_output=True, text=True, timeout=5, check=False,
        )
    except (OSError, subprocess.SubprocessError):
        return False
    return out.returncode == 0 and out.stdout.strip() != ""


def _win_wmic_cmdline(pid: int) -> str | None:
    try:
        out = subprocess.run(
            [
                "powershell",
                "-NoProfile",
                "-Command",
                f"(Get-CimInstance Win32_Process -Filter \"ProcessId={int(pid)}\")"
                f".CommandLine",
            ],
            capture_output=True, text=True, timeout=5, check=False,
        )
    except (OSError, subprocess.SubprocessError):
        return None
    text = (out.stdout or "").strip()
    return text or None


def _win_scan_token(token: str) -> bool:
    try:
        out = subprocess.run(
            [
                "powershell",
                "-NoProfile",
                "-Command",
                "Get-CimInstance Win32_Process | "
                "Select-Object -ExpandProperty CommandLine | "
                f"Where-Object {{ $_ -and $_.Contains('{token.replace(chr(39), '')}') }} | "
                "Select-Object -First 1",
            ],
            capture_output=True, text=True, timeout=15, check=False,
        )
    except (OSError, subprocess.SubprocessError):
        return False
    return bool((out.stdout or "").strip())
