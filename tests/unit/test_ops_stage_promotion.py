"""The morning universe refresh's promotion (lead 46 2026-10-13): `scripts/ops/opsbuttons/ops-common.ps1`
`Invoke-StagePromotion`, which the ops restart runs after its stop and before its boot.

All or nothing: the staged documents (`deploy init --stage`, `<output_dir>/staged/stage_manifest.json`) replace the live
ones only when every staged file matches its sha and every live file still matches the base it was staged against; a
failure part way restores the whole backup, so the runner boots on the set in place. Run in Windows PowerShell 5.1, the
ops buttons' shell, against a fixture output directory.
"""

from __future__ import annotations

import hashlib
import json
import os
import subprocess
from pathlib import Path

import pytest

ROOT = Path(__file__).resolve().parents[2]
COMMON = ROOT / "scripts" / "ops" / "opsbuttons" / "ops-common.ps1"
POWERSHELL = Path(os.environ.get("SystemRoot", r"C:\Windows")) / "System32" / "WindowsPowerShell" / "v1.0" / "powershell.exe"

pytestmark = pytest.mark.skipif(not POWERSHELL.exists(), reason="Windows PowerShell 5.1 is the buttons' shell")

LIVE = {
    "boot.json": b'{"boot": "old"}',
    "shadow_config.json": b'{"shadow": "old"}',
    "stockctl.toml": b"old = true\n",
    "us_venues.json": b'{"AAPL": "NAS"}',
}
STAGED = {
    "boot.json": b'{"boot": "new"}',
    "shadow_config.json": b'{"shadow": "new"}',
    "stockctl.toml": b"new = true\n",
    "universe_diff.json": b'{"added": ["MSFT"]}',
}


def _sha(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def _fixture(tmp: Path, *, base: dict[str, bytes] | None = None, removes: list[str] | None = None,
             files: dict[str, str] | None = None) -> Path:
    out = tmp / "deploy"
    out.mkdir()
    for name, data in LIVE.items():
        (out / name).write_bytes(data)
    staged = out / "staged"
    staged.mkdir()
    for name, data in STAGED.items():
        (staged / name).write_bytes(data)
    base = LIVE if base is None else base
    manifest = {
        "schema": "deploy_stage.v1",
        "staged_at": "2026-10-14T07:30:00+09:00",
        "files": [{"name": n, "sha256": (files or {}).get(n, _sha(d))} for n, d in STAGED.items()],
        "base": [{"name": n, "sha256": _sha(base[n]) if n in base else None}
                 for n in sorted(set(LIVE) | set(STAGED))],
        "removes": ["us_venues.json"] if removes is None else removes,
    }
    (staged / "stage_manifest.json").write_text(json.dumps(manifest), encoding="utf-8")
    return out


def _promote(out: Path, extra: str = "") -> dict[str, str]:
    script = (
        f". '{COMMON}'; {extra}"
        f"$run = [pscustomobject]@{{ Doc = [pscustomobject]@{{ run_id = 'r1' }} }}; "
        f"$p = Invoke-StagePromotion $run '{out}'; "
        "[pscustomobject]@{ State = $p.State; Detail = $p.Detail } | ConvertTo-Json -Compress"
    )
    done = subprocess.run(
        [str(POWERSHELL), "-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-Command",
         "$ErrorActionPreference = 'Stop'; " + script],
        # Windows PowerShell writes the console's OEM code page.
        capture_output=True, text=True, encoding="oem", errors="replace", timeout=120,
    )
    assert done.returncode == 0, done.stderr
    return json.loads(done.stdout.strip().splitlines()[-1])


def _live(out: Path) -> dict[str, bytes]:
    return {p.name: p.read_bytes() for p in out.iterdir() if p.is_file()}


def test_nothing_staged_is_nothing_promoted(tmp_path: Path) -> None:
    out = tmp_path / "deploy"
    out.mkdir()
    (out / "boot.json").write_bytes(LIVE["boot.json"])
    result = _promote(out)
    assert result["State"] == "NONE", result
    assert (out / "boot.json").read_bytes() == LIVE["boot.json"]


def test_a_stage_that_matches_is_promoted_whole(tmp_path: Path) -> None:
    out = _fixture(tmp_path)
    result = _promote(out)
    assert result["State"] == "PROMOTED", result
    assert _live(out) == STAGED, "every staged document in place, the removed one gone"
    backup = out / "promote-backup" / "r1"
    assert {p.name: p.read_bytes() for p in backup.iterdir()} == LIVE, "the old set kept whole"
    assert not (out / "staged").exists() and (out / "promoted-r1" / "stage_manifest.json").exists()
    assert not list(out.glob("*.promote-tmp"))
    # The same stage is never promoted twice.
    assert _promote(out)["State"] == "NONE"


def test_a_live_set_changed_since_the_stage_is_not_promoted(tmp_path: Path) -> None:
    out = _fixture(tmp_path)
    (out / "shadow_config.json").write_bytes(b'{"shadow": "installed since"}')
    result = _promote(out)
    assert result["State"] == "SKIPPED" and "changed since the stage" in result["Detail"], result
    assert (out / "boot.json").read_bytes() == LIVE["boot.json"]
    assert (out / "staged" / "stage_manifest.json").exists(), "the stage is left as it is"


def test_a_staged_file_off_its_sha_is_not_promoted(tmp_path: Path) -> None:
    out = _fixture(tmp_path, files={"boot.json": "0" * 64})
    result = _promote(out)
    assert result["State"] == "SKIPPED" and "staged boot.json" in result["Detail"], result
    assert _live(out) == LIVE


def test_a_manifest_naming_a_path_is_refused(tmp_path: Path) -> None:
    out = _fixture(tmp_path, removes=[r"..\bin\stock-runtime.exe"])
    result = _promote(out)
    assert result["State"] == "SKIPPED" and "not a plain document name" in result["Detail"], result
    assert _live(out) == LIVE


def test_a_failure_part_way_restores_the_old_set(tmp_path: Path) -> None:
    out = _fixture(tmp_path)
    # stockctl.toml held open without delete sharing: its move fails after boot.json and shadow_config.json moved.
    with open(out / "stockctl.toml", "rb"):
        result = _promote(out)
    assert result["State"] == "FAILED" and result["Detail"].startswith("PROMOTE_FAILED"), result
    assert _live(out) == LIVE, "the runner boots on the set in place"
    assert (out / "staged" / "stage_manifest.json").exists()
