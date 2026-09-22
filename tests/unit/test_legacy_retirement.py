"""Real isolated interpreters prove import, cached-call and durable cutover fencing."""
from __future__ import annotations

import ast
import os
import subprocess
import sys
from pathlib import Path

import pytest

from stockbot.shared.legacy_retirement import RETIRED_MODULES

ROOT = Path(__file__).resolve().parents[2]


def run(code, tmp_path, *, mode="rust", state_dir=None, cwd=None):
    """``state_dir``/``cwd`` default to ``tmp_path`` (they differ only in the SSOT cases)."""
    env = {key: os.environ[key] for key in ("SYSTEMROOT", "PATH", "TEMP", "TMP") if key in os.environ}
    env.update(PYTHONPATH=str(ROOT), PYTHONDONTWRITEBYTECODE="1",
               DATA_STATE_DIR=str(tmp_path if state_dir is None else state_dir),
               STOCKBOT_TRADING_AUTHORITY=mode)
    return subprocess.run([sys.executable, "-c", code], cwd=cwd or tmp_path, env=env,
                          capture_output=True, text=True, timeout=45)


@pytest.mark.parametrize("module", sorted(RETIRED_MODULES))
def test_rust_rejects_every_inventoried_import_before_module_execution(module, tmp_path):
    result = run(f"import importlib; importlib.import_module({module!r})", tmp_path)
    assert result.returncode != 0
    assert "Python trading authority retired" in result.stderr
    assert "ModuleNotFoundError" not in result.stderr
    assert list(tmp_path.iterdir()) == []


@pytest.mark.parametrize("mode", ["", "RUST", "unknown-secret-value"])
def test_invalid_selector_fails_closed_without_value_echo(mode, tmp_path):
    result = run("import stockbot.app.runner", tmp_path, mode=mode)
    assert result.returncode != 0
    assert "invalid trading authority selector" in result.stderr
    assert "unknown-secret-value" not in result.stderr


@pytest.mark.parametrize("marker", ["rust-authority.v1", "runtime.sqlite", "execution.sqlite"])
def test_durable_cutover_cannot_fallback_when_environment_selects_python(marker, tmp_path):
    (tmp_path / marker).write_bytes(b"deliberately not parsed or repaired")
    result = run("import stockbot.app.runtime.order_loop", tmp_path, mode="python-legacy")
    assert result.returncode != 0
    assert "Python trading authority retired" in result.stderr
    assert (tmp_path / marker).read_bytes() == b"deliberately not parsed or repaired"


def test_cached_order_client_is_fenced_even_after_selector_removed(tmp_path):
    result = run('''
import os
from types import SimpleNamespace
from stockbot.execution.brokers.kis_order_client import KisOrderClient
from stockbot.shared.legacy_retirement import LegacyAuthorityRetired, require_legacy_authority
client = object.__new__(KisOrderClient)
client._config = SimpleNamespace(env="prod", enable_trading=True, confirm_live=True)
os.environ["STOCKBOT_TRADING_AUTHORITY"] = "rust"
for check in (client._assert_can_trade, require_legacy_authority):
    try: check()
    except LegacyAuthorityRetired: pass
    else: raise AssertionError("cached authority revived")
    os.environ.pop("STOCKBOT_TRADING_AUTHORITY", None)
''', tmp_path, mode="python-legacy")
    assert result.returncode == 0, result.stderr


def test_cached_kill_and_position_writer_refuse_before_io(tmp_path):
    result = run('''
import os
from pathlib import Path
from stockbot.risk.kill_switch import KillSwitch, read_active
from stockbot.position.position_store import RuntimeStateStore, RuntimeState
from stockbot.shared.legacy_retirement import LegacyAuthorityRetired, read_legacy_kill
path = Path("kill_switch.json")
kill = KillSwitch(path)
store = RuntimeStateStore(Path.cwd())
os.environ["STOCKBOT_TRADING_AUTHORITY"] = "rust"
for action in (kill.deactivate, lambda: kill.activate("fixture"),
               lambda: read_active(path), lambda: store.save(RuntimeState.empty())):
    try: action()
    except LegacyAuthorityRetired: pass
    else: raise AssertionError("old authority still active")
view = read_legacy_kill(path)
assert view.legacy_only and not view.runtime_authority
assert not path.exists() and not store.path.exists()
''', tmp_path, mode="python-legacy")
    assert result.returncode == 0, result.stderr


def test_settings_cannot_select_rust_then_restore_python(tmp_path):
    result = run('''
from stockbot.shared.utils.env_loader import Settings, TraderEnvGuard
from stockbot.shared.legacy_retirement import LegacyAuthorityRetired, require_legacy_authority
for action in (lambda: TraderEnvGuard.check(Settings({"STOCKBOT_TRADING_AUTHORITY":"rust"}, "fixture")),
               lambda: require_legacy_authority({"STOCKBOT_TRADING_AUTHORITY":"python-legacy"})):
    try: action()
    except LegacyAuthorityRetired: pass
    else: raise AssertionError("settings cutover not retained")
''', tmp_path, mode="python-legacy")
    assert result.returncode == 0, result.stderr


def test_allowed_data_research_and_legacy_compatibility_imports(tmp_path):
    result = run('''
import stockbot.shared.quant.risk_metrics
import stockbot.market_data.bar_integrity
import stockbot.shared.kis.client
import stockbot.execution.us_order_query
from stockbot.shared.legacy_retirement import read_legacy_kill
from pathlib import Path
assert read_legacy_kill(Path("missing.json")).runtime_authority is False
''', tmp_path)
    assert result.returncode == 0, result.stderr


def test_old_process_entrypoint_refuses_before_env_file_or_spawn(tmp_path):
    result = run('''
from stockbot.app.runner import main
main(["--env-file", "must-not-be-read.env"])
''', tmp_path)
    assert "Python trading authority retired" in result.stderr
    assert "env file not found" not in result.stderr
    result = run(f'''
import runpy
launcher = runpy.run_path({str(ROOT / 'scripts/restart_bot.py')!r})
launcher["start_one"]("trade_runner")
''', tmp_path)
    assert "Python trading authority retired" in result.stderr


# --------------------------------------------------------------- authority-root SSOT (S1-2)

def test_rust_state_directory_elsewhere_still_fences_through_the_ssot_root(tmp_path):
    """The marker is read from ONE place: ``paths.DATA_STATE_DIR`` for this deployment.

    The Rust host is started with ``--authority-root`` pointing at that same root even when
    its ``state-directory`` (SQLite home) is elsewhere, so a different service directory can
    no longer leave the Python boundary open the way the old env list + cwd fallback did.
    """
    ssot = tmp_path / "state"
    ssot.mkdir()
    rust_state_directory = tmp_path / "rust-service"
    rust_state_directory.mkdir()
    (ssot / "rust-authority.v1").write_bytes(b"deliberately not parsed or repaired")
    result = run(
        "import os\n"
        "from pathlib import Path\n"
        "from stockbot.shared.legacy_retirement import authority_root, require_legacy_authority\n"
        "assert authority_root() == Path(os.environ['DATA_STATE_DIR']), authority_root()\n"
        "require_legacy_authority()\n",
        tmp_path, mode="python-legacy", state_dir=ssot, cwd=rust_state_directory,
    )
    assert result.returncode != 0
    assert "Python trading authority retired" in result.stderr


def test_authority_root_reads_only_the_ssot_and_never_the_working_directory(tmp_path):
    """A marker in some unrelated working directory is not an authority statement."""
    ssot = tmp_path / "state"
    ssot.mkdir()
    elsewhere = tmp_path / "cwd"
    elsewhere.mkdir()
    (elsewhere / "rust-authority.v1").write_bytes(b"not the authority root")
    result = run(
        "from stockbot.shared.legacy_retirement import require_legacy_authority, rust_selected\n"
        "require_legacy_authority()\n"
        "assert rust_selected() is False\n",
        tmp_path, mode="python-legacy", state_dir=ssot, cwd=elsewhere,
    )
    assert result.returncode == 0, result.stderr


def test_relative_state_root_is_anchored_at_the_repository_not_the_cwd(tmp_path):
    result = run(
        "from pathlib import Path\n"
        "from stockbot.shared.legacy_retirement import authority_root\n"
        f"assert authority_root() == Path({str(ROOT)!r}) / 'data/state/fixture', authority_root()\n",
        tmp_path, mode="python-legacy", state_dir="data/state/fixture",
    )
    assert result.returncode == 0, result.stderr


# ------------------------------------------------- probe failure is not a retirement (S2-10)

def test_unreadable_root_raises_a_probe_error_and_the_protective_path_retries_once(
    monkeypatch, tmp_path
):
    from stockbot.shared import legacy_retirement as fence

    monkeypatch.setattr(fence, "_rust_selected", False)
    monkeypatch.setattr(fence, "_probe_at_mono", None)
    monkeypatch.setenv("DATA_STATE_DIR", str(tmp_path))
    monkeypatch.delenv(fence.AUTHORITY_ENV, raising=False)
    attempts = []

    def denied(self):
        attempts.append(self)
        raise PermissionError(13, "authority root denied")

    monkeypatch.setattr(Path, "lstat", denied)
    with pytest.raises(fence.AuthorityProbeError):
        fence.require_legacy_authority()
    assert len(attempts) == 1
    assert not issubclass(fence.AuthorityProbeError, fence.LegacyAuthorityRetired)
    attempts.clear()
    with pytest.raises(fence.AuthorityProbeError):
        fence.require_legacy_authority_for_protective_write()
    assert len(attempts) == 2, "protective/persist boundary retries the probe exactly once"
    assert fence._rust_selected is False, "an unreadable probe must not latch a cutover"


# ----------------------------------------------------- RETIRED_MODULES completeness (S2-9)

#: Modules under the authority tree that persist JSON but are NOT trading authority. Every
#: entry carries the reason it may still write after the Rust cutover.
NON_AUTHORITY_WRITERS = {
    "stockbot.portfolio.equity_curve": "측정 자본곡선 producer — 주문·포지션 권위 아님",
    "stockbot.portfolio.external_position_annotations": "대표님 수동 주석(표시 전용)",
    "stockbot.portfolio.manual_positions": "대표님 수동 선언 보유(advisory 표시 전용)",
    "stockbot.portfolio.portfolio_admission_jobs": "데스크→워커 편입 job 큐(표면 계층)",
    "stockbot.portfolio.regime_plan_runner": "국면 플랜·판정 원장(연구 산출·발주 없음)",
    "stockbot.portfolio.toss_account_ledger": "Toss read-only 폴러 원장(KEEP 표면)",
    "stockbot.portfolio.us_portfolio": "USD 리서치 목표·편입 job(발주 없음)",
    "stockbot.app.runtime.availability": "세션 분모 가용성 체크포인트(측정 축)",
    "stockbot.app.runtime.heartbeat": "러너 생사 하트비트(표시·관제 축)",
    "stockbot.app.runtime.heartbeat_check": "외부 생사 확인기(판독 + 결과 기록)",
    "stockbot.app.runtime.run_mode": "파티션 sentinel(모드 방화벽 — 매매 결정 아님)",
    "stockbot.app.runtime.runtime_manifest": "레거시 러너 매니페스트 — Rust 컷오버가 읽는 증거원",
    "stockbot.app.scan.candidate_writer": "candidate.v1 관측 산출(매수 신호 아님 — security.md 계약)",
    "stockbot.app.scan.scan_orchestration": "스캔 1회 산출 영속(관측·측정 축)",
    "stockbot.app.scan.scan_orchestrator": "스캔 펀넬 배선(관측 산출)",
}
_WRITE_NAMES = frozenset({"write_json", "KisOrderClient", "UsKisOrderClient", "PaperBroker"})
_GUARDS = frozenset({"require_legacy_authority", "require_legacy_authority_for_protective_write"})
_AUTHORITY_TREE = ("execution", "risk", "position", "portfolio", "scenario", "app")


def _own_call_names(node):
    """Call names in ``node``'s own body, excluding nested function/class bodies."""
    names = set()
    for child in ast.iter_child_nodes(node):
        if isinstance(child, (ast.FunctionDef, ast.AsyncFunctionDef, ast.ClassDef)):
            continue
        for inner in ast.walk(child):
            if isinstance(inner, ast.Call):
                name = getattr(inner.func, "id", None) or getattr(inner.func, "attr", None)
                if name:
                    names.add(name)
    return names


def _unguarded_writers(node, guarded=False):
    """Functions calling a write/order-client name with no guard in their own or outer scope."""
    offenders = []
    for child in ast.iter_child_nodes(node):
        if isinstance(child, (ast.FunctionDef, ast.AsyncFunctionDef)):
            calls = _own_call_names(child)
            covered = guarded or bool(calls & _GUARDS)
            if calls & _WRITE_NAMES and not covered:
                offenders.append(child.name)
            offenders.extend(_unguarded_writers(child, covered))
        elif isinstance(child, ast.ClassDef):
            offenders.extend(_unguarded_writers(child, guarded))
    return offenders


def _write_capable_authority_modules():
    for package in _AUTHORITY_TREE:
        for path in sorted((ROOT / "stockbot" / package).rglob("*.py")):
            if "__pycache__" in path.parts:
                continue
            tree = ast.parse(path.read_text(encoding="utf-8"))
            imported = {
                alias.name
                for statement in ast.walk(tree)
                if isinstance(statement, ast.ImportFrom)
                for alias in statement.names
            }
            if imported & _WRITE_NAMES:
                yield ".".join(path.relative_to(ROOT).with_suffix("").parts), tree


def test_every_write_capable_authority_module_is_retired_guarded_or_justified():
    modules = dict(_write_capable_authority_modules())
    assert modules, "authority tree scan found nothing — the scan itself regressed"
    unclassified = {}
    for module, tree in modules.items():
        if module in RETIRED_MODULES or module in NON_AUTHORITY_WRITERS:
            continue
        offenders = _unguarded_writers(tree)
        if _own_call_names(tree) & _WRITE_NAMES:
            offenders.append("<module scope>")
        if offenders:
            unclassified[module] = offenders
    assert unclassified == {}, (
        "add to RETIRED_MODULES, guard the writing function, or justify in "
        f"NON_AUTHORITY_WRITERS: {unclassified}"
    )
    assert all(reason.strip() for reason in NON_AUTHORITY_WRITERS.values())
    assert set(NON_AUTHORITY_WRITERS) <= set(modules), "stale NON_AUTHORITY_WRITERS entry"
    assert not set(NON_AUTHORITY_WRITERS) & RETIRED_MODULES, "a module cannot be both"
