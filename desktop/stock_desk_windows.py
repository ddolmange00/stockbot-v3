#!/usr/bin/env python3
"""STOCK DESK Windows shell — pywebview window + ensure local backend.

Parity with desktop/StockDeskShell.swift (macOS):
  ① ensure desk backend (scripts/ops/stock_desk.py --ensure) — server + analysis worker only
  ② load http://127.0.0.1:9101/desk in a native window
  ③ trade runner is NOT started here (desk ON toggle owns runner life)

Double-click entry: desktop/StockDesk.bat (created by Setup-Windows.ps1).
"""
from __future__ import annotations

import json
import os
import subprocess
import sys
import threading
import time
import traceback
import urllib.error
import urllib.request
import webbrowser
from datetime import UTC, datetime
from pathlib import Path


def _is_repo_root(path: Path) -> bool:
    return (
        (path / "scripts" / "ops" / "stock_desk.py").is_file()
        and (path / "stockbot" / "surface" / "dashboard" / "templates" / "desk.html").is_file()
    )


def resolve_repo_root() -> Path:
    """Find the checkout both from source and from a PyInstaller one-file EXE."""
    configured = os.environ.get("STOCKBOT_ROOT", "").strip()
    candidates: list[Path] = []
    if configured:
        candidates.append(Path(configured).expanduser())
    executable = Path(sys.executable).resolve()
    module_file = Path(__file__).resolve()
    cwd = Path.cwd().resolve()
    for base in (executable.parent, module_file.parent, cwd):
        candidates.extend((base, base.parent, base.parent.parent))
    seen: set[Path] = set()
    for candidate in candidates:
        try:
            resolved = candidate.resolve()
        except OSError:
            continue
        if resolved in seen:
            continue
        seen.add(resolved)
        if _is_repo_root(resolved):
            return resolved
    # Honest failure is rendered in the native window by ``ensure_desk``.
    return Path(configured).expanduser().resolve() if configured else cwd


_REPO = resolve_repo_root()
_DESKTOP = _REPO / "desktop"
if str(_REPO) not in sys.path:
    sys.path.insert(0, str(_REPO))

from stockbot.shared.utils.process_probe import (  # noqa: E402
    configure_utf8_stdio,
    repo_python,
    run_without_console,
)

_PORT = os.environ.get("DASHBOARD_PORT", "9101").strip() or "9101"
_DESK_URL = f"http://127.0.0.1:{_PORT}/desk"
_TITLE = "STOCK DESK"
_WIDTH = 1800
_HEIGHT = 1140
_MIN_W = 1280
_MIN_H = 800
_EDGE_GAP = 24
_SHELL_LOG = _REPO / "data" / "observe" / "stock_desk_shell.log"


def _python() -> str:
    return repo_python(_REPO, fallback=sys.executable)


def ensure_desk() -> tuple[bool, str]:
    """Run stock_desk.py --ensure. Return (ok, detail)."""
    py = _python()
    script = _REPO / "scripts" / "ops" / "stock_desk.py"
    if not script.is_file():
        return False, f"missing launcher: {script}"
    # ``capture_output`` makes the child write to a pipe.  On Korean Windows that pipe defaults
    # to CP949, which cannot encode the launcher's Unicode status text (for example an em dash).
    # Make both ends of this private subprocess protocol explicitly UTF-8 so a successful backend
    # start cannot be misreported as a failure merely while printing its final status line.
    env = dict(os.environ)
    env["PYTHONIOENCODING"] = "utf-8"
    try:
        completed = run_without_console(
            [py, str(script), "--ensure"],
            cwd=str(_REPO),
            capture_output=True,
            text=True,
            encoding="utf-8",
            errors="replace",
            env=env,
            timeout=60,
            check=False,
        )
    except (OSError, subprocess.SubprocessError) as exc:
        return False, f"ensure failed: {exc!r}"
    detail = (completed.stdout or "") + (completed.stderr or "")
    if completed.returncode != 0:
        return False, detail.strip() or f"exit {completed.returncode}"
    return True, detail.strip()


def _backend_ready(timeout: float = 1.5) -> bool:
    """Prove that this checkout's read-only dashboard is serving the local Desk port.

    ``stock_desk.py --ensure`` also starts the analysis worker.  A worker startup failure therefore
    returns a non-zero exit even when the dashboard itself is already ready.  The native shell must
    not turn that auxiliary-service failure into the misleading "backend connection failed" page.
    """
    try:
        request = urllib.request.Request(
            f"http://127.0.0.1:{_PORT}/api/dev/status",
            headers={"Accept": "application/json"},
        )
        with urllib.request.urlopen(request, timeout=timeout) as response:
            payload = json.loads(response.read().decode("utf-8"))
        reported_root = payload.get("root") if isinstance(payload, dict) else None
        return isinstance(reported_root, str) and Path(reported_root).resolve() == _REPO.resolve()
    except (OSError, ValueError, urllib.error.URLError, json.JSONDecodeError):
        return False


def _wait_for_backend(timeout: float = 8.0, interval: float = 0.25) -> bool:
    """Allow a detached dashboard a short grace period after the launcher has returned."""
    deadline = time.monotonic() + timeout
    while True:
        if _backend_ready():
            return True
        if time.monotonic() >= deadline:
            return False
        time.sleep(interval)


def _ensure_backend_for_shell() -> tuple[bool, str]:
    """Return Desk readiness independently from optional analysis-worker readiness."""
    ok, detail = ensure_desk()
    return (True, detail) if ok or _wait_for_backend() else (False, detail)


def _frame_value(frame, *names: str) -> int | None:
    for name in names:
        value = getattr(frame, name, None)
        if isinstance(value, (int, float)):
            return int(value)
    return None


def _fit_window_to_work_area(frame) -> tuple[int, int, int, int, tuple[int, int]]:
    """Fit and center the first frame inside the selected monitor's working area."""
    left = _frame_value(frame, "X", "x", "Left", "left") or 0
    top = _frame_value(frame, "Y", "y", "Top", "top") or 0
    work_w = _frame_value(frame, "Width", "width")
    work_h = _frame_value(frame, "Height", "height")
    if work_w is None or work_h is None:
        right = _frame_value(frame, "Right", "right")
        bottom = _frame_value(frame, "Bottom", "bottom")
        work_w = (right - left) if right is not None else _WIDTH
        work_h = (bottom - top) if bottom is not None else _HEIGHT
    width = max(320, min(_WIDTH, max(320, work_w - 2 * _EDGE_GAP)))
    height = max(240, min(_HEIGHT, max(240, work_h - 2 * _EDGE_GAP)))
    x = left + max(0, (work_w - width) // 2)
    y = top + max(0, (work_h - height) // 2)
    return x, y, width, height, (min(_MIN_W, width), min(_MIN_H, height))


def _initial_window_geometry(webview_module):
    screens = tuple(getattr(webview_module, "screens", ()) or ())
    if not screens:
        return None, (None, None, _WIDTH, _HEIGHT, (_MIN_W, _MIN_H))
    screen = next(
        (item for item in screens if bool(getattr(item, "is_primary", False))),
        screens[0],
    )
    return screen, _fit_window_to_work_area(getattr(screen, "frame", screen))


def _failure_html(reason: str) -> str:
    esc = (
        reason.replace("&", "&amp;")
        .replace("<", "&lt;")
        .replace(">", "&gt;")
        .replace('"', "&quot;")
    )
    return f"""<!DOCTYPE html>
<html><body style="margin:0;height:100vh;display:flex;align-items:center;justify-content:center;
background:#0e1218;color:#e7eaf0;font:14px 'Segoe UI',sans-serif">
<div style="text-align:center;max-width:560px;padding:32px">
<div style="font-size:20px;font-weight:700;color:#d4a94a;margin-bottom:12px">STOCK DESK</div>
<div style="color:#99a3b3;line-height:1.6">데스크 백엔드에 연결하지 못했습니다.<br>{esc}</div>
<div style="margin-top:20px;font-size:12px;color:#6b7484">
PowerShell: <code>.\\.venv\\Scripts\\python.exe scripts\\ops\\stock_desk.py --ensure</code><br>
저장소를 옮겼다면 <code>STOCKBOT_ROOT</code> 환경변수에 새 경로를 지정하세요.
</div></div></body></html>"""


def _loading_html() -> str:
    """Neutral startup surface; backend failure language is reserved for an actual failure."""
    return """<!DOCTYPE html>
<html><body style="margin:0;height:100vh;display:flex;align-items:center;justify-content:center;
background:#0e1218;color:#e7eaf0;font:14px 'Segoe UI',sans-serif">
<div style="text-align:center;max-width:560px;padding:32px">
<div style="font-size:20px;font-weight:700;color:#d4a94a;margin-bottom:12px">STOCK DESK</div>
<div style="color:#99a3b3;line-height:1.7">데스크를 준비하고 있습니다.<br>
백엔드와 분석 워커의 상태를 확인한 뒤 화면을 엽니다.</div>
<div style="margin-top:18px;font-size:12px;color:#6b7484">첫 실행이나 재기동은 잠시 걸릴 수 있습니다.</div>
</div></body></html>"""


class _DesktopApi:
    """Native-only bridge for links that request a separate browser window."""

    @staticmethod
    def open_external(url: str) -> bool:
        if not isinstance(url, str) or not url.lower().startswith(("http://", "https://")):
            return False
        return bool(webbrowser.open(url, new=2))


_EXTERNAL_LINK_JS = r"""
(() => {
  if (window.__stockDeskExternalLinksInstalled) return;
  window.__stockDeskExternalLinksInstalled = true;
  document.addEventListener('click', (event) => {
    const anchor = event.target && event.target.closest
      ? event.target.closest('a[target="_blank"]') : null;
    if (!anchor || !anchor.href || !window.pywebview || !window.pywebview.api) return;
    event.preventDefault();
    window.pywebview.api.open_external(anchor.href);
  }, true);
})();
"""


def main() -> int:
    try:
        import webview
    except ImportError:
        print(
            "pywebview 가 없습니다. Setup-Windows.ps1 을 다시 실행하거나:\n"
            "  .\\.venv\\Scripts\\python.exe -m pip install pywebview",
            file=sys.stderr,
        )
        return 2

    screen, (x, y, width, height, min_size) = _initial_window_geometry(webview)
    window = webview.create_window(
        _TITLE,
        html=_loading_html(),
        js_api=_DesktopApi(),
        width=width,
        height=height,
        x=x,
        y=y,
        screen=screen,
        min_size=min_size,
        background_color="#0e1218",
        text_select=True,
    )

    def _boot() -> None:
        ok, detail = _ensure_backend_for_shell()
        try:
            if ok:
                window.load_url(_DESK_URL)
            else:
                window.load_html(_failure_html(detail or "데스크 백엔드 기동 실패"))
        except Exception:
            # Window may already be closed.
            traceback.print_exc()

    def _install_browser_bridge() -> None:
        try:
            window.evaluate_js(_EXTERNAL_LINK_JS)
        except Exception:
            traceback.print_exc()

    window.events.loaded += _install_browser_bridge
    threading.Thread(target=_boot, daemon=True).start()
    webview.start(debug=False, private_mode=False)
    return 0


def _append_shell_failure(exc: BaseException) -> None:
    """Persist a frozen/windowed crash because that process has no visible stderr console."""
    try:
        _SHELL_LOG.parent.mkdir(parents=True, exist_ok=True)
        rendered = "".join(traceback.format_exception(type(exc), exc, exc.__traceback__))
        with _SHELL_LOG.open("a", encoding="utf-8") as handle:
            handle.write(f"\n=== shell failure {datetime.now(UTC).isoformat()} ===\n")
            handle.write(rendered)
    except OSError:
        # The original failure remains the exit reason. Logging must not replace it with another.
        return


def run_entrypoint(main_fn=main) -> int:
    """Configure the Windows text protocol and make top-level GUI failures observable."""
    configure_utf8_stdio()
    try:
        return int(main_fn())
    except Exception as exc:
        _append_shell_failure(exc)
        return 1


if __name__ == "__main__":
    raise SystemExit(run_entrypoint())
