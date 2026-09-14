from __future__ import annotations

import importlib.util
import os
from pathlib import Path
from types import SimpleNamespace

from stockbot.shared.utils import process_probe

_SCRIPT = Path(__file__).resolve().parents[2] / "desktop" / "stock_desk_windows.py"


def _load_module():
    spec = importlib.util.spec_from_file_location("stock_desk_windows_test", _SCRIPT)
    assert spec is not None and spec.loader is not None
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def test_configured_repo_root_wins_for_a_frozen_style_launcher(tmp_path, monkeypatch):
    (tmp_path / "scripts" / "ops").mkdir(parents=True)
    (tmp_path / "stockbot" / "surface" / "dashboard" / "templates").mkdir(parents=True)
    (tmp_path / "scripts" / "ops" / "stock_desk.py").write_text("", encoding="utf-8")
    (tmp_path / "stockbot" / "surface" / "dashboard" / "templates" / "desk.html").write_text("", encoding="utf-8")
    monkeypatch.setenv("STOCKBOT_ROOT", str(tmp_path))

    module = _load_module()

    assert module.resolve_repo_root() == tmp_path.resolve()


def test_external_link_bridge_rejects_non_web_urls(monkeypatch):
    module = _load_module()
    opened: list[str] = []
    monkeypatch.setattr(module.webbrowser, "open", lambda url, new: opened.append(url) or True)

    assert module._DesktopApi.open_external("file:///C:/secret.txt") is False
    assert module._DesktopApi.open_external("javascript:alert(1)") is False
    assert module._DesktopApi.open_external("https://example.com/report") is True
    assert opened == ["https://example.com/report"]


def test_loading_surface_does_not_claim_the_backend_failed():
    module = _load_module()

    loading = module._loading_html()

    assert "데스크를 준비하고 있습니다" in loading
    assert "데스크 백엔드에 연결하지 못했습니다" not in loading


def test_ensure_desk_uses_utf8_for_the_captured_child_protocol(tmp_path, monkeypatch):
    module = _load_module()
    script = tmp_path / "scripts" / "ops" / "stock_desk.py"
    script.parent.mkdir(parents=True)
    script.write_text("", encoding="utf-8")
    monkeypatch.setattr(module, "_REPO", tmp_path)
    monkeypatch.setenv("PYTHONIOENCODING", "cp949")
    captured = {}

    def _fake_run(argv, **kwargs):
        captured["argv"] = argv
        captured["kwargs"] = kwargs
        return SimpleNamespace(
            returncode=0,
            stdout="ready — 데스크 정상\n",
            stderr="",
        )

    monkeypatch.setattr(module, "run_without_console", _fake_run)

    ok, detail = module.ensure_desk()

    assert ok is True
    assert "ready — 데스크 정상" in detail
    assert captured["argv"][-2:] == [str(script), "--ensure"]
    assert captured["kwargs"]["encoding"] == "utf-8"
    assert captured["kwargs"]["errors"] == "replace"
    assert captured["kwargs"]["env"]["PYTHONIOENCODING"] == "utf-8"
    assert os.environ["PYTHONIOENCODING"] == "cp949"  # parent environment remains untouched


def test_shell_loads_when_dashboard_is_ready_even_if_auxiliary_worker_ensure_failed(monkeypatch):
    module = _load_module()
    monkeypatch.setattr(
        module,
        "ensure_desk",
        lambda: (False, "analysis worker did not become ready"),
    )
    monkeypatch.setattr(module, "_wait_for_backend", lambda: True)

    ready, detail = module._ensure_backend_for_shell()

    assert ready is True
    assert "analysis worker" in detail


def test_shell_reports_failure_only_when_ensure_and_backend_probe_both_fail(monkeypatch):
    module = _load_module()
    monkeypatch.setattr(module, "ensure_desk", lambda: (False, "server startup failed"))
    monkeypatch.setattr(module, "_wait_for_backend", lambda: False)

    assert module._ensure_backend_for_shell() == (False, "server startup failed")


def test_run_without_console_sets_utf8_and_windows_hidden_flag(monkeypatch, tmp_path):
    captured = {}
    monkeypatch.setattr(process_probe.sys, "platform", "win32")
    python = tmp_path / "python.exe"
    pythonw = tmp_path / "pythonw.exe"
    python.touch()
    pythonw.touch()
    monkeypatch.setattr(
        process_probe.subprocess,
        "run",
        lambda argv, **kwargs: captured.update(argv=argv, kwargs=kwargs) or SimpleNamespace(),
    )

    process_probe.run_without_console([str(python), "child.py"], text=True)

    assert captured["argv"] == [str(pythonw), "child.py"]
    assert captured["kwargs"]["encoding"] == "utf-8"
    assert captured["kwargs"]["errors"] == "replace"
    assert captured["kwargs"]["env"]["PYTHONIOENCODING"] == "utf-8"
    assert captured["kwargs"]["creationflags"] & 0x08000000


def test_window_geometry_fits_and_centers_current_pc_work_area():
    module = _load_module()
    frame = SimpleNamespace(X=0, Y=0, Width=1707, Height=1019)

    assert module._fit_window_to_work_area(frame) == (
        24, 24, 1659, 971, (1280, 800),
    )


def test_window_geometry_keeps_default_size_on_a_large_monitor():
    module = _load_module()
    frame = SimpleNamespace(X=100, Y=50, Width=2200, Height=1400)

    assert module._fit_window_to_work_area(frame) == (
        300, 180, 1800, 1140, (1280, 800),
    )


def test_initial_geometry_uses_monitor_work_area_instead_of_full_bounds():
    module = _load_module()
    work_area = SimpleNamespace(X=0, Y=0, Width=1707, Height=1019)
    screen = SimpleNamespace(x=0, y=0, width=1707, height=1067, frame=work_area)

    selected, geometry = module._initial_window_geometry(
        SimpleNamespace(screens=[screen]),
    )

    assert selected is screen
    assert geometry == (24, 24, 1659, 971, (1280, 800))


def test_detached_python_processes_receive_utf8_stdio(tmp_path, monkeypatch):
    captured = {}
    python = tmp_path / "python.exe"
    pythonw = tmp_path / "pythonw.exe"
    python.touch()
    pythonw.touch()
    monkeypatch.setattr(process_probe.sys, "platform", "win32")

    def _fake_popen(argv, **kwargs):
        captured["argv"] = argv
        captured["kwargs"] = kwargs
        return SimpleNamespace(pid=1234)

    monkeypatch.setattr(process_probe.subprocess, "Popen", _fake_popen)

    proc = process_probe.spawn_detached(
        [str(python), "worker.py"],
        cwd=tmp_path,
        env={"TASK_MARKER": "desk"},
    )

    assert proc.pid == 1234
    assert captured["argv"] == [str(pythonw), "worker.py"]
    assert captured["kwargs"]["env"] == {
        "TASK_MARKER": "desk",
        "PYTHONIOENCODING": "utf-8",
    }
    assert captured["kwargs"]["creationflags"] & 0x08000000
    assert captured["kwargs"]["creationflags"] & 0x00000200
    assert not captured["kwargs"]["creationflags"] & 0x00000008


def test_entrypoint_persists_windowed_crash_traceback(tmp_path, monkeypatch):
    module = _load_module()
    log = tmp_path / "observe" / "stock_desk_shell.log"
    monkeypatch.setattr(module, "_SHELL_LOG", log)
    monkeypatch.setattr(module, "configure_utf8_stdio", lambda: None)

    def _crash():
        raise RuntimeError("webview startup probe")

    assert module.run_entrypoint(_crash) == 1
    rendered = log.read_text(encoding="utf-8")
    assert "shell failure" in rendered
    assert "RuntimeError: webview startup probe" in rendered


def test_entrypoint_success_does_not_create_failure_log(tmp_path, monkeypatch):
    module = _load_module()
    log = tmp_path / "observe" / "stock_desk_shell.log"
    monkeypatch.setattr(module, "_SHELL_LOG", log)
    monkeypatch.setattr(module, "configure_utf8_stdio", lambda: None)

    assert module.run_entrypoint(lambda: 0) == 0
    assert not log.exists()
