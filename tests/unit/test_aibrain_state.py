"""aibrain control-plane integrity — wire the brain's invariants into CI.

The aibrain governance scripts (scripts/aibrain/{validate_state,manifest}.py) are the machine
enforcers of the self-development loop. Running them here means a backlog-schema violation, a
broken hash-chain in the META_LOG, a STATUS drift, or an engine-file tamper (MANIFEST mismatch)
all FAIL the test suite — the brain can't silently rot. These are subprocess calls (the scripts
live under scripts/, not an importable package) against the committed aibrain state.
"""
from __future__ import annotations

import json
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
VALIDATE = ROOT / "scripts" / "aibrain" / "validate_state.py"
MANIFEST = ROOT / "scripts" / "aibrain" / "manifest.py"
SYNC = ROOT / "scripts" / "aibrain" / "sync_claude_cursor.py"
HOOK_BASH = ROOT / ".claude" / "hooks" / "guard_bash_secrets.py"
HOOK_PATHS = ROOT / ".claude" / "hooks" / "guard_protected_paths.py"


def _run(script: Path, *args: str) -> subprocess.CompletedProcess:
    return subprocess.run(
        [sys.executable, str(script), *args],
        capture_output=True, text=True, encoding="utf-8", cwd=str(ROOT), check=False,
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


def test_root_wrappers_are_thin_delegators():
    """루트 wrapper 가 핀된 subdir 스크립트로의 thin 위임만 — boot 검증 약화 로직 주입 시 CI FAIL.

    wrapper 는 MANIFEST 핀 대상이 아니라(subdir 만 핀) 부트 pre-flight 경로의 무결성 사각이다.
    내용 핀(thin·의심토큰 0)으로 그 사각을 커밋 게이트에서 닫는다(엔진/ MANIFEST 무수정).
    """
    for name, target in (
        ("aibrain_validate_state.py", "validate_state.py"),
        ("aibrain_manifest.py", "manifest.py"),
    ):
        p = ROOT / "scripts" / name
        if not p.exists():
            return  # 인프라 미설치 환경은 통과
        src = p.read_text(encoding="utf-8")
        assert "runpy.run_path" in src and f'"{target}"' in src, f"{name} 위임 표식 부재"
        assert p.stat().st_size < 1500, f"{name} 비대 — boot 위임 외 로직 주입 의심"
        for bad in ("subprocess", "os.system", "eval(", "exec(", "__import__", "socket"):
            assert bad not in src, f"{name} 의심 토큰 {bad}"


def _hook_denies(script: Path, payload: dict) -> bool:
    r = subprocess.run(
        [sys.executable, str(script)], input=json.dumps(payload),
        capture_output=True, text=True, encoding="utf-8", cwd=str(ROOT), check=False,
    )
    return '"permissionDecision": "deny"' in r.stdout


def test_security_hooks_block_critical_cases():
    """무인 /goal 안전망(비밀유출·파괴·engine baseline 재생성·protected 쓰기) 차단이 약화되면 CI FAIL.

    Edit-hook 자기보호 대신 이 행동 테스트가 강제기 무결성 게이트 — 커밋(=/goal chokepoint)에서 막힌다.
    """
    if not (HOOK_BASH.exists() and HOOK_PATHS.exists()):
        return  # 인프라 미설치 환경(이식 전)은 통과
    block_bash = [
        "cat env/discord.env",
        "rm -r -f build",
        "grep TOKEN env/trader.paper.env",
        "echo $KIS_APP_KEY",
        "python scripts/aibrain/manifest.py --generate",
    ]
    for cmd in block_bash:
        assert _hook_denies(HOOK_BASH, {"tool_name": "Bash", "tool_input": {"command": cmd}}), cmd
    block_paths = [
        ("Write", "aibrain/engine/LOOP.md"),
        ("Edit", "env/discord.env"),
        ("Write", "data/state/kill_switch.json"),
        ("Write", "data/observe/candidates/x.json"),
    ]
    for tool, fp in block_paths:
        assert _hook_denies(HOOK_PATHS, {"tool_name": tool, "tool_input": {"file_path": fp}}), fp
    # 정상 작업 false-block 회귀 방지(개발 마비 금지).
    allow_bash = [
        ".venv/bin/pytest tests/ -q",
        "python -m stockbot.app.scan.scan_runner --env-file env/discord.env",
        "grep -n KIS_APP_KEY stockbot/shared/kis/config.py",
    ]
    for cmd in allow_bash:
        assert not _hook_denies(HOOK_BASH, {"tool_name": "Bash", "tool_input": {"command": cmd}}), cmd
    assert not _hook_denies(HOOK_PATHS, {"tool_name": "Edit", "tool_input": {"file_path": "CLAUDE.md"}})
