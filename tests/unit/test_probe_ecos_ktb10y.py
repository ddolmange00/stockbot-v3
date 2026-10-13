"""The ECOS 10-year KTB probe's parsing (scripts/probe_ecos_ktb10y.py) against fixture answers."""
from __future__ import annotations

import importlib.util
from pathlib import Path

import pytest

SCRIPT = Path(__file__).resolve().parents[2] / "scripts" / "probe_ecos_ktb10y.py"
spec = importlib.util.spec_from_file_location("probe_ecos_ktb10y", SCRIPT)
probe = importlib.util.module_from_spec(spec)
spec.loader.exec_module(probe)

ITEMS = {
    "StatisticItemList": {
        "list_total_count": 4,
        "row": [
            {"STAT_CODE": "817Y002", "ITEM_CODE": "010200000", "ITEM_NAME": "국고채(3년)",
             "CYCLE": "D", "START_TIME": "19950103", "END_TIME": "20261013", "UNIT_NAME": "연%"},
            {"STAT_CODE": "817Y002", "ITEM_CODE": "0102X0000", "ITEM_NAME": "국고채(10년)",
             "CYCLE": "D", "START_TIME": "20000929", "END_TIME": "20261013", "UNIT_NAME": "연%"},
            {"STAT_CODE": "817Y002", "ITEM_CODE": "010300000", "ITEM_NAME": "회사채(3년, AA-)",
             "CYCLE": "D", "START_TIME": "19950103", "END_TIME": "20261013", "UNIT_NAME": "연%"},
            {"STAT_CODE": "817Y002", "ITEM_CODE": "0102Y0000", "ITEM_NAME": "국고채(20년)",
             "CYCLE": "D", "START_TIME": "20060116", "END_TIME": "20261013", "UNIT_NAME": "연%"},
        ],
    }
}


def test_the_ten_year_is_found_by_its_name_only():
    found = probe.ktb10y_candidates(probe.item_rows(ITEMS))
    assert [c["item_code"] for c in found] == ["0102X0000"]
    assert found[0]["unit"] == "연%"


def test_an_ecos_refusal_raises_with_its_code():
    with pytest.raises(ValueError, match="INFO-100"):
        probe.item_rows({"RESULT": {"CODE": "INFO-100", "MESSAGE": "인증키가 유효하지 않습니다."}})


def test_search_rows_keep_only_the_asked_item():
    body = {"StatisticSearch": {"row": [
        {"STAT_CODE": "817Y002", "ITEM_CODE1": "0102X0000", "TIME": "20261012",
         "DATA_VALUE": "3.105", "UNIT_NAME": "연%"},
    ]}}
    assert probe.search_rows(body, "0102X0000") == [
        {"time": "20261012", "value": "3.105", "unit": "연%"}
    ]
    with pytest.raises(ValueError):
        probe.search_rows(body, "010200000")
