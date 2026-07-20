from __future__ import annotations

import importlib.util
from pathlib import Path

_SCRIPT = Path(__file__).resolve().parents[2] / "scripts" / "run_eod_verdict.py"


def _load_script():
    spec = importlib.util.spec_from_file_location("run_eod_verdict", _SCRIPT)
    assert spec is not None and spec.loader is not None
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


def test_script_passes_kis_env_to_verdict_core(tmp_path, monkeypatch):
    mod = _load_script()
    monkeypatch.setattr(mod, "_REPO", tmp_path)
    reject_dir = tmp_path / mod.reject_records_dir()
    reject_dir.mkdir(parents=True)
    (reject_dir / "KR_2026-07-21.jsonl").write_text("{}\n", encoding="utf-8")
    captured: list[str] = []
    monkeypatch.setattr(mod, "verdict_main", lambda argv: captured.extend(argv) or 0)

    rc = mod.main([
        "--date", "2026-07-21",
        "--env-file", "/opaque/discord.env",
        "--kis-env-file", "/opaque/trade.env",
    ])

    assert rc == 0
    assert captured[captured.index("--kis-env-file") + 1] == "/opaque/trade.env"
