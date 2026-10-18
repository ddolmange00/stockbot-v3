"""`scripts/ops/probe_kis_option_board.py` — the board's shape without its values (rows, strike range, ATM labels, field
names), and the usage refusals before any credential is read."""

from __future__ import annotations

import importlib.util
from pathlib import Path

_REPO = Path(__file__).resolve().parents[2]


def _probe():
    spec = importlib.util.spec_from_file_location(
        "probe_kis_option_board", _REPO / "scripts" / "ops" / "probe_kis_option_board.py"
    )
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def test_a_side_is_summarized_without_its_values():
    probe = _probe()
    rows = [
        {"acpr": "1,595.00", "atm_cls_name": "OTM", "optn_prpr": "0.01"},
        {"acpr": "1,347.50", "atm_cls_name": "OTM", "optn_prpr": "0.02"},
        {"acpr": "", "atm_cls_name": ""},
    ]
    side = probe.summarize_side(rows)
    assert side["rows"] == 3
    assert (side["strike_min"], side["strike_max"], side["strike_unparsed"]) == (
        "1347.50",
        "1595.00",
        1,
    )
    assert side["atm_cls_name"] == {"OTM": 2, "빈 칸": 1}
    assert side["fields"] == ["acpr", "atm_cls_name", "optn_prpr"]
    assert "0.01" not in str(side)  # no price is printed
    assert probe.summarize_side(None)["rows"] is None


def test_usage_is_refused_before_any_credential():
    probe = _probe()
    lines: list[str] = []
    assert probe.main([], environ={}, out=lines.append) == probe.EXIT_USAGE
    assert probe.main(["--month", "202613"], environ={}, out=lines.append) == probe.EXIT_USAGE
    assert all("자격" not in line for line in lines)
