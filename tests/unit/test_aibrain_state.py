"""aibrain control-plane integrity — wire the brain's invariants into CI.

The aibrain governance scripts (scripts/aibrain/{validate_state,manifest}.py) are the machine
enforcers of the self-development loop. Running them here means a backlog-schema violation, a
broken hash-chain in the META_LOG, a STATUS drift, or an engine-file tamper (MANIFEST mismatch)
all FAIL the test suite — the brain can't silently rot. These are subprocess calls (the scripts
live under scripts/, not an importable package) against the committed aibrain state.
"""
from __future__ import annotations

import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
VALIDATE = ROOT / "scripts" / "aibrain" / "validate_state.py"
MANIFEST = ROOT / "scripts" / "aibrain" / "manifest.py"
SYNC = ROOT / "scripts" / "aibrain" / "sync_claude_cursor.py"


def _run(script: Path, *args: str) -> subprocess.CompletedProcess:
    return subprocess.run(
        [sys.executable, str(script), *args],
        capture_output=True, text=True, cwd=str(ROOT), check=False,
    )


def test_aibrain_state_invariants_hold():
    r = _run(VALIDATE, "--quiet")
    assert r.returncode == 0, f"validate_state failed:\n{r.stdout}\n{r.stderr}"


def test_aibrain_engine_manifest_intact():
    r = _run(MANIFEST, "--verify")
    assert r.returncode == 0, f"manifest --verify failed (engine tamper/drift):\n{r.stdout}\n{r.stderr}"


def test_aibrain_scripts_present():
    # Guard against the control-plane being half-installed.
    assert VALIDATE.exists() and MANIFEST.exists()
    assert (ROOT / "aibrain" / "engine" / "MANIFEST.sha256").exists()
    assert (ROOT / "aibrain" / "state" / "META_LOG" / "events.jsonl").exists()


def test_claude_cursor_mirror_in_sync():
    """CLAUDE.md §1 커서 미러가 STATUS.md 와 일치 — SSOT 표류 CI 게이트 (2026-06-08 WS1-2).

    STATUS.md 갱신 후 sync_claude_cursor.py 미실행으로 커밋하면 여기서 FAIL → 인간/자율 양쪽에서
    '현재 단계'가 진짜 커서와 표류하던 근본원인을 닫는다.
    """
    r = _run(SYNC, "--check", "--quiet")
    assert r.returncode == 0, f"cursor drift (STATUS↔CLAUDE 미러 불일치):\n{r.stdout}\n{r.stderr}"


def test_aibrain_root_wrappers_delegate():
    """불변 engine 부트경로(scripts/aibrain_*.py 루트 언더스코어)가 wrapper 로 작동 — LOOP boot pre-flight 양립."""
    vw = ROOT / "scripts" / "aibrain_validate_state.py"
    mw = ROOT / "scripts" / "aibrain_manifest.py"
    assert vw.exists() and mw.exists(), "루트 wrapper 부재 — engine LOOP.md:25/26 경로가 작동 안 함"
    assert _run(vw, "--quiet").returncode == 0
    assert _run(mw, "--verify").returncode == 0
