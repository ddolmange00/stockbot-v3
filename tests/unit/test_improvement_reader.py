"""dashboard/improvement_reader.py — improvement_loop promotion 기록 read-only 집계 (P1-4b).

검증 좌표(원칙 H): 파일 부재/손상 → 정직 offline · 최신(mtime) = 상세 / 나머지 = 이력 ·
promoted/not_promoted shape passthrough · 깨진 JSON skip. shared/ 미접촉(tmp_path만).
"""
from __future__ import annotations

import json
import os

from stockbot.surface.dashboard.improvement_reader import (
    IMPROVEMENT_SCHEMA,
    ImprovementReader,
    shape_record,
)


def _record(label, *, promoted=(), not_promoted=(), insufficient=False, selection_mode="held_out"):
    """PromotionRecord.to_dict() 모양의 최소 레코드(실제 to_dict 키와 일치)."""
    return {
        "label": label,
        "generated_at_utc": "2026-06-12T00:00:00+00:00",
        "git_sha": "abcdef1234567890",
        "forward_days": 5,
        "n_cohorts": 2,
        "cohort_dates": [["2026-06-08", "2026-06-09"], ["2026-06-10", "2026-06-11"]],
        "thresholds": {},
        "hypothesis_rationale": "tag pre-screen",
        "n_configs_tested": 3,
        "significant_tags": ["VCP_DETECTED", "CONNORS_RSI_OVERSOLD"],
        "promoted": list(promoted),
        "not_promoted": list(not_promoted),
        "insufficient_evidence": insufficient,
        "selection_mode": selection_mode,
        "f2_caveat_applies": selection_mode == "pooled",
        "note": "evidence not weight",
        "aibrain_trial_contract_hint": [],
    }


def _verdict(name, *, promoted, cleared, evaluated):
    return {
        "config_name": name, "promoted": promoted,
        "n_cohorts_cleared": cleared, "n_cohorts_evaluated": evaluated,
        "evidence": [], "summary": f"{name}: {cleared}/{evaluated}",
    }


def _write(path, data, *, mtime=None):
    path.write_text(json.dumps(data), encoding="utf-8")
    if mtime is not None:
        os.utime(path, (mtime, mtime))


def test_offline_when_dir_absent(tmp_path):
    state = ImprovementReader(tmp_path / "nope").state()
    assert state["schema_version"] == IMPROVEMENT_SCHEMA
    assert state["data_status"] == "offline"
    assert state["latest"] is None
    assert state["history"] == []


def test_offline_when_no_records(tmp_path):
    (tmp_path / "unrelated.json").write_text("{}", encoding="utf-8")  # not a promotion_record_
    assert ImprovementReader(tmp_path).state()["data_status"] == "offline"


def test_reads_actual_kr_eod_improvement_filename(tmp_path):
    _write(
        tmp_path / "KR_improvement_2026-07-21.json",
        _record("eod-kr"),
        mtime=1000,
    )

    state = ImprovementReader(tmp_path).state()

    assert state["data_status"] == "live"
    assert state["latest"]["source_file"] == "KR_improvement_2026-07-21.json"
    assert state["latest"]["label"] == "eod-kr"


def test_latest_is_newest_by_mtime_rest_is_history(tmp_path):
    _write(tmp_path / "promotion_record_20260610T000000Z.json",
           _record("older", promoted=[_verdict("tag:A", promoted=True, cleared=2, evaluated=2)]),
           mtime=1000)
    _write(tmp_path / "promotion_record_20260612T000000Z.json",
           _record("newer", promoted=[_verdict("tag:B", promoted=True, cleared=2, evaluated=2)]),
           mtime=2000)
    state = ImprovementReader(tmp_path).state()
    assert state["data_status"] == "live"
    assert state["latest"]["label"] == "newer"          # newest mtime = 상세
    assert state["latest"]["promoted"][0]["config_name"] == "tag:B"
    assert [h["label"] for h in state["history"]] == ["older"]  # 나머지 = 이력 축약
    assert state["history"][0]["n_promoted"] == 1


def test_shape_passthrough_promoted_and_not_promoted():
    rec = _record(
        "L",
        promoted=[_verdict("tag:A", promoted=True, cleared=2, evaluated=2)],
        not_promoted=[_verdict("tag:B", promoted=False, cleared=1, evaluated=2)],
        selection_mode="pooled",
    )
    shaped = shape_record(rec, "promotion_record_x.json")
    assert shaped["source_file"] == "promotion_record_x.json"
    assert shaped["selection_mode"] == "pooled"
    assert shaped["f2_caveat_applies"] is True
    assert shaped["promoted"][0] == {
        "config_name": "tag:A", "promoted": True,
        "n_cohorts_cleared": 2, "n_cohorts_evaluated": 2, "summary": "tag:A: 2/2",
    }
    assert shaped["not_promoted"][0]["config_name"] == "tag:B"
    assert shaped["significant_tags"] == ["VCP_DETECTED", "CONNORS_RSI_OVERSOLD"]


def test_malformed_json_skipped_not_crash(tmp_path):
    # 깨진 최신 파일은 건너뛰고 그 다음 정상 파일을 latest로(절대 raise 안 함).
    _write(tmp_path / "promotion_record_good.json",
           _record("good", promoted=[_verdict("tag:A", promoted=True, cleared=2, evaluated=2)]),
           mtime=1000)
    bad = tmp_path / "promotion_record_bad.json"
    bad.write_text("{not json", encoding="utf-8")
    os.utime(bad, (2000, 2000))  # newest, but corrupt → skipped
    state = ImprovementReader(tmp_path).state()
    assert state["data_status"] == "live"
    assert state["latest"]["label"] == "good"


def test_insufficient_evidence_record(tmp_path):
    _write(tmp_path / "promotion_record_insuf.json",
           _record("insuf", insufficient=True), mtime=1000)
    state = ImprovementReader(tmp_path).state()
    assert state["latest"]["insufficient_evidence"] is True
    assert state["latest"]["promoted"] == []
