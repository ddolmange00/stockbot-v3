from __future__ import annotations

import importlib.util
from pathlib import Path

_SCRIPT = Path(__file__).resolve().parents[2] / "scripts" / "run_eod_improvement.py"


def _load_script():
    spec = importlib.util.spec_from_file_location("run_eod_improvement", _SCRIPT)
    assert spec is not None and spec.loader is not None
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


def test_script_noop_when_daily_candidate_input_is_missing(tmp_path, monkeypatch, capsys):
    mod = _load_script()
    monkeypatch.setattr(mod, "_REPO", tmp_path)
    called = {"n": 0}

    def forbidden_main(argv):
        called["n"] += 1
        raise AssertionError("core must not run without the daily input")

    monkeypatch.setattr(mod, "improvement_main", forbidden_main)

    rc = mod.main(["--date", "2026-07-21", "--env-file", "/opaque/discord.env"])

    assert rc == 0
    assert called["n"] == 0
    assert "no premarket candidates" in capsys.readouterr().out


def test_script_passes_accumulated_inputs_and_kis_opt_in(tmp_path, monkeypatch):
    mod = _load_script()
    monkeypatch.setattr(mod, "_REPO", tmp_path)
    candidate_dir = tmp_path / mod.candidates_dir()
    candidate_dir.mkdir(parents=True)
    old = candidate_dir / "KR_PREMARKET_2026-07-18.json"
    today = candidate_dir / "KR_PREMARKET_2026-07-21.json"
    future = candidate_dir / "KR_PREMARKET_2026-07-22.json"
    for path in (old, today, future):
        path.write_text("{}", encoding="utf-8")
    captured: list[str] = []

    def fake_main(argv):
        captured.extend(argv)
        return 0

    monkeypatch.setattr(mod, "improvement_main", fake_main)

    rc = mod.main([
        "--date", "2026-07-21",
        "--env-file", "/opaque/discord.env",
        "--kis-env-file", "/opaque/trade.env",
    ])

    assert rc == 0
    assert captured[captured.index("--env-file") + 1] == "/opaque/discord.env"
    assert captured[captured.index("--kis-env-file") + 1] == "/opaque/trade.env"
    files_start = captured.index("--candidates-file") + 1
    files_end = captured.index("--market")
    assert captured[files_start:files_end] == [str(old), str(today)]
    out = Path(captured[captured.index("--out") + 1])
    assert out == tmp_path / mod.improvement_dir() / "KR_improvement_2026-07-21.json"


def test_script_omits_kis_arg_when_not_configured(tmp_path, monkeypatch):
    mod = _load_script()
    monkeypatch.setattr(mod, "_REPO", tmp_path)
    candidate_dir = tmp_path / mod.candidates_dir()
    candidate_dir.mkdir(parents=True)
    (candidate_dir / "KR_PREMARKET_2026-07-21.json").write_text("{}", encoding="utf-8")
    captured: list[str] = []
    monkeypatch.setattr(mod, "improvement_main", lambda argv: captured.extend(argv) or 0)

    assert mod.main(["--date", "2026-07-21", "--env-file", "/opaque/discord.env"]) == 0
    assert "--kis-env-file" not in captured
