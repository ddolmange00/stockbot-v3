import json
import subprocess
from pathlib import Path

from scripts.probe_kis_live_chart_quality import measure_series

_REPO = Path(__file__).resolve().parents[2]


def test_quality_probe_runs_as_a_repository_cli(tmp_path: Path) -> None:
    (tmp_path / "live_chart_bars.json").write_text(
        json.dumps({"series": [{
            "market": "US", "symbol": "AAPL", "freshness": "LIVE", "age_sec": 1,
            "bars": [{"time": "2026-08-05T09:30:00-04:00", "complete": False}],
        }]}),
        encoding="utf-8",
    )
    result = subprocess.run(
        [str(_REPO / ".venv/bin/python"), "scripts/probe_kis_live_chart_quality.py",
         "--state-dir", str(tmp_path), "--market", "US", "--symbol", "AAPL"],
        cwd=_REPO,
        capture_output=True,
        text=True,
        check=False,
    )
    assert result.returncode == 0, result.stderr
    assert json.loads(result.stdout)["series"][0]["symbol"] == "AAPL"


def test_quality_measurement_reports_gaps_duplicates_partial_and_stale() -> None:
    result = measure_series({
        "market": "US", "symbol": "AAPL", "freshness": "STALE", "age_sec": 20,
        "bars": [
            {"time": "2026-08-05T09:30:00-04:00", "complete": True},
            {"time": "2026-08-05T09:30:00-04:00", "complete": True},
            {"time": "2026-08-05T09:32:00-04:00", "complete": False},
        ],
    })
    assert result == {
        "market": "US", "symbol": "AAPL", "bars": 3, "duplicate_bars": 1,
        "missing_minutes": 1, "partial_bars": 1, "freshness": "STALE", "age_sec": 20.0,
    }
