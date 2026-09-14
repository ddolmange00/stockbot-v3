"""Tests for dashboard.cohort_reader — 측정 탭 EOD cohort 리더 (W6-S5).

오프라인 완결(tmp_path). 커버 축:
  - v2 리포트 → 축별(setup·grade·situation·regimexside) 투영 + sparse 표본부족 각인
  - 구버전(v1) 스키마 → broken 정직 표기(situation/regime 축 부재를 라이브 위장하지 않음)
  - 파일 부재 → offline · 손상/비-dict → broken(무raise)
  - 최신(mtime) 1개 선택
"""
from __future__ import annotations

import json

from stockbot.learning.exit_attribution.cohort_report import (
    COHORT_REPORT_VERSION,
    SITUATION_COHORT_MIN_N,
)
from stockbot.surface.dashboard.cohort_reader import CohortReader


def _cohort_row(label: str, *, n: int, win_rate: float, expectancy_r: float, net_r_total: float):
    """CohortStats.to_dict 형상(생산자 계약)의 최소 미러."""
    return {
        "setup_archetype": label,
        "n": n,
        "win_rate": win_rate,
        "expectancy_r": expectancy_r,
        "expectancy_r_shrunk": expectancy_r,
        "shrinkage_effective": False,
        "ranking_key_basis": "raw(보정무효)",
        "sqn": None,
        "profit_factor": None,
        "payoff_ratio": None,
        "net_r_total": net_r_total,
    }


def _annotated(row: dict, *, insufficient: bool):
    """생산자 _annotate_sparse 가 situation/regime 축에 얹는 필드 미러."""
    row = dict(row)
    row["sample_insufficient"] = insufficient
    row["sample_note"] = (
        f"표본 부족(n={row['n']} < {SITUATION_COHORT_MIN_N}) — 판정 보류" if insufficient else None
    )
    return row


def _v2_doc():
    big = SITUATION_COHORT_MIN_N + 5
    return {
        "generator": "cohort_report",
        "version": COHORT_REPORT_VERSION,
        "mode": "counterfactual",
        "asof_session": "2026-07-17",
        "created_at": "2026-07-17T09:00:00+00:00",
        "summary": {
            "total_trades": 12, "closed_trades": 7, "open_trades": 5,
            "eligible_trades": 7, "cohort_count": 1, "malformed_events_skipped": 0,
        },
        "cohorts": [_cohort_row("SWING_BREAKOUT", n=7, win_rate=0.29, expectancy_r=-0.05, net_r_total=-0.35)],
        "grade_cohorts": [_cohort_row("SWING_BREAKOUT|grade=A", n=3, win_rate=0.33, expectancy_r=0.1, net_r_total=0.3)],
        "situation_cohorts": [
            _annotated(_cohort_row("breakout", n=big, win_rate=0.5, expectancy_r=0.2, net_r_total=2.0), insufficient=False),
            _annotated(_cohort_row("pullback", n=4, win_rate=0.25, expectancy_r=-0.1, net_r_total=-0.4), insufficient=True),
        ],
        "regime_side_cohorts": [
            _annotated(_cohort_row("regime=RISK_ON|side=LONG", n=6, win_rate=0.4, expectancy_r=0.05, net_r_total=0.3), insufficient=True),
        ],
        "llm_arm_cohorts": [
            _annotated(_cohort_row("LLM_SELECTED", n=4, win_rate=0.5, expectancy_r=0.1, net_r_total=0.4), insufficient=True),
        ],
        "llm_lineage_cohorts": [
            _annotated(_cohort_row("model=gpt-x|prompt=p1|facts=f1", n=4, win_rate=0.5, expectancy_r=0.1, net_r_total=0.4), insufficient=True),
        ],
        "llm_comparison": {
            "coverage": {"LLM_SELECTED": 4, "DETERMINISTIC_BASELINE": 0, "ELIGIBLE_NOT_SELECTED": 0},
            "comparison_ready": False,
            "policy_trial_ids": ["trial-a"],
            "warnings": ["LLM_COUNTERFACTUAL_COMPARISON_NOT_AVAILABLE"],
            "note": "실행된 arm만 집계",
        },
        "situation_regime_cohorts": [],
    }


def _write(dir_path, doc, name="cohort_report_2026-07-17.json"):
    part = dir_path / "counterfactual"
    part.mkdir(parents=True, exist_ok=True)
    p = part / name
    p.write_text(json.dumps(doc), encoding="utf-8")
    return p


def test_offline_when_no_report(tmp_path):
    st = CohortReader(tmp_path).state()
    assert st["available"] is False
    assert st["data_status"] == "offline"
    assert st["error"] is None
    assert st["blank_reason"]
    assert st["axes"] == {
        "setup": [], "grade": [], "situation": [], "regime_side": [],
        "llm_arm": [], "llm_lineage": [],
    }
    assert st["llm_comparison"] == {}


def test_v2_report_projects_axes_and_sparse(tmp_path):
    _write(tmp_path, _v2_doc())
    st = CohortReader(tmp_path).state()
    assert st["available"] is True
    assert st["data_status"] == "live"
    assert st["asof_session"] == "2026-07-17"
    assert st["summary"]["closed_trades"] == 7
    axes = st["axes"]
    assert {"setup", "grade", "situation", "regime_side", "llm_arm", "llm_lineage"} == set(axes)
    # setup 축 투영
    (setup,) = axes["setup"]
    assert setup["label"] == "SWING_BREAKOUT"
    assert setup["n"] == 7
    assert setup["expectancy_r"] == -0.05
    assert setup["net_r_total"] == -0.35
    # setup 축은 생산자 sample_insufficient 미각인 → n<하한 파생(7<10 → sparse True, note 파생)
    assert setup["sparse"] is True
    assert setup["sample_note"] is not None
    # situation 축: 생산자 각인 그대로 존중
    by = {r["label"]: r for r in axes["situation"]}
    assert by["breakout"]["sparse"] is False
    assert by["breakout"]["sample_note"] is None
    assert by["pullback"]["sparse"] is True
    assert "판정 보류" in by["pullback"]["sample_note"]
    assert axes["llm_arm"][0]["label"] == "LLM_SELECTED"
    assert axes["llm_lineage"][0]["label"] == "model=gpt-x|prompt=p1|facts=f1"
    assert st["llm_comparison"]["comparison_ready"] is False
    assert st["llm_comparison"]["coverage"]["DETERMINISTIC_BASELINE"] == 0
    assert st["llm_comparison"]["warnings"] == ["LLM_COUNTERFACTUAL_COMPARISON_NOT_AVAILABLE"]


def test_old_version_is_broken(tmp_path):
    doc = _v2_doc()
    doc["version"] = 1
    doc.pop("situation_cohorts")
    doc.pop("regime_side_cohorts")
    _write(tmp_path, doc)
    st = CohortReader(tmp_path).state()
    assert st["available"] is False
    assert st["data_status"] == "broken"
    assert "구버전" in st["error"]
    assert st["axes"] == {
        "setup": [], "grade": [], "situation": [], "regime_side": [],
        "llm_arm": [], "llm_lineage": [],
    }


def test_corrupt_json_is_broken_not_raise(tmp_path):
    part = tmp_path / "counterfactual"
    part.mkdir(parents=True, exist_ok=True)
    (part / "cohort_report_bad.json").write_text("{not json", encoding="utf-8")
    st = CohortReader(tmp_path).state()
    assert st["data_status"] == "broken"
    assert st["error"]


def test_non_dict_report_is_broken(tmp_path):
    _write(tmp_path, [1, 2, 3])
    st = CohortReader(tmp_path).state()
    assert st["data_status"] == "broken"
    assert "객체가 아님" in st["error"]


def test_latest_by_mtime_selected(tmp_path):
    import os
    import time

    old = _v2_doc()
    old["asof_session"] = "2026-07-16"
    p_old = _write(tmp_path, old, name="cohort_report_2026-07-16.json")
    new = _v2_doc()
    new["asof_session"] = "2026-07-17"
    p_new = _write(tmp_path, new, name="cohort_report_2026-07-17.json")
    # p_new 을 확실히 더 최근으로(mtime 조작·이름정렬 아님 검증).
    now = time.time()
    os.utime(p_old, (now - 100, now - 100))
    os.utime(p_new, (now, now))
    st = CohortReader(tmp_path).state()
    assert st["asof_session"] == "2026-07-17"
    assert st["source_file"] == "cohort_report_2026-07-17.json"
