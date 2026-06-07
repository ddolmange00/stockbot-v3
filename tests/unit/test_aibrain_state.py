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
