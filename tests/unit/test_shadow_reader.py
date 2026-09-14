"""dashboard/shadow_reader.py — verdict 리포트 로딩·shape (O-4 절제 후).

검증 좌표: honest-offline 봉투(v2·ledger 無)·verdict 리포트 최신선택(mtime)·over_filter/tag_verdict
shape·eod 성과 시계열 dedup/정렬. Gen1 원장(FIFO 페어링) 테스트는 死 경로 절제와 함께 삭제
(git 이력 67a1df7 이전). shared/ 미접촉(tmp_path만).
"""
from __future__ import annotations

import json
import os

from stockbot.surface.dashboard.shadow_reader import (
    ShadowReader,
    _eod_date_from_name,
    eod_series,
    shape_over_filter,
    shape_tag_verdict,
)


def test_reader_offline_no_files(tmp_path):
    reader = ShadowReader(tmp_path / "nope", tmp_path / "nope")
    state = reader.state()
    assert state["schema_version"] == "shadow_dashboard.v2"
    assert "ledger" not in state  # O-4: Gen1 원장 축 절제(死 경로 — 실손익 = Gen2 ShadowPerfReader)
    assert state["data_status"] == {
        "over_filter": "offline",
        "tag_verdict": "offline",
        "performance_series": "offline",
    }
    assert state["over_filter"] is None and state["tag_verdict"] is None
    assert state["cost_model"]  # 요율 노출은 파일 무관(정직 상수)


def test_corrupt_latest_report_is_unreadable_not_offline(tmp_path):
    """SB-4 티켓: 부재(배치 미실행)와 손상(점검 필요)을 둘 다 offline 으로 축약하면 깨진 리포트가
    '아직 안 돌았다'로 위장된다 — 최신 파일이 있는데 파싱 불가면 unreadable + 파일명 지목."""
    (tmp_path / "KR_eod_2026-06-05.json").write_text("{not json", encoding="utf-8")
    state = ShadowReader(tmp_path, tmp_path).state()
    assert state["data_status"]["over_filter"] == "unreadable"
    assert state["data_status"]["tag_verdict"] == "offline"  # tag 파일은 정말 없음 — 축약 없이 구분
    assert state["unreadable_files"]["over_filter"] == "KR_eod_2026-06-05.json"
    assert state["unreadable_files"]["tag_verdict"] is None
    assert state["over_filter"] is None
    # 비객체(JSON 이지만 dict 아님)도 unreadable — 정상 스키마 위장 금지.
    (tmp_path / "KR_tag_verdict_2026-06-05.json").write_text("[1,2]", encoding="utf-8")
    state = ShadowReader(tmp_path, tmp_path).state()
    assert state["data_status"]["tag_verdict"] == "unreadable"


def test_latest_eod_report_by_mtime(tmp_path):
    old = tmp_path / "KR_eod_2026-06-04.json"
    new = tmp_path / "KR_eod_abc123_20260605.json"
    old.write_text(json.dumps({"label": "OLD", "total_rejects": 1, "per_gate": []}), encoding="utf-8")
    new.write_text(json.dumps({
        "label": "NEW", "total_rejects": 100, "missed_rejects": 10,
        "rejected_missed_rate": 0.1, "universe_opportunity_rate": 0.12,
        "accepted_hit_rate": 0.2, "baseline": {"universe_size": 1000, "accepted_count": 5, "rejected_count": 995},
        "per_gate": [{"gate": "universe_filter", "is_hard": True, "blocked_count": 80,
                      "missed_count": 8, "good_count": 50, "recoverable_missed_per_100_admitted": 10.0}],
    }), encoding="utf-8")
    # new를 더 최근 mtime으로.
    os.utime(old, (1000, 1000))
    os.utime(new, (2000, 2000))
    of = ShadowReader(tmp_path, tmp_path).over_filter()
    assert of["label"] == "NEW" and of["total_rejects"] == 100
    assert of["per_gate"][0]["gate"] == "universe_filter"
    assert of["baseline"]["universe_size"] == 1000


def test_tag_verdict_shape_sorts_by_lift():
    report = {
        "label": "KR_tag_verdict", "total_candidates": 20, "overall_hit_rate": 0.1,
        "candidate_dates": 2, "git_shas": ["a", "b"],
        "per_tag": [
            {"tag": "LOW", "n": 4, "hits": 0, "hit_rate": 0.0, "lift": 0.0},
            {"tag": "HIGH", "n": 4, "hits": 1, "hit_rate": 0.25, "lift": 2.5},
        ],
    }
    shaped = shape_tag_verdict(report, "f.json")
    assert shaped["per_tag"][0]["tag"] == "HIGH"  # lift 내림차순
    assert shaped["source_file"] == "f.json"


def test_eod_date_from_name_both_formats():
    assert _eod_date_from_name("KR_eod_2026-06-05.json") == "2026-06-05"
    assert _eod_date_from_name("KR_eod_446783b_20260604.json") == "2026-06-04"
    assert _eod_date_from_name("no_date_here.json") is None


def test_performance_series_dedups_by_date_and_sorts(tmp_path):
    # 같은 날(06-04) 두 리포트 → 최신 mtime만. 날짜순 오름차순.
    (tmp_path / "KR_eod_2026-06-05.json").write_text(json.dumps({
        "accepted_hit_rate": 0.2, "universe_opportunity_rate": 0.13,
        "rejected_missed_rate": 0.11, "total_rejects": 2516, "missed_rejects": 288}), encoding="utf-8")
    older_0604 = tmp_path / "KR_eod_aaa_20260604.json"
    newer_0604 = tmp_path / "KR_eod_2026-06-04.json"
    older_0604.write_text(json.dumps({"accepted_hit_rate": 0.99}), encoding="utf-8")  # stale dup
    newer_0604.write_text(json.dumps({"accepted_hit_rate": 0.0, "universe_opportunity_rate": 0.30}), encoding="utf-8")
    os.utime(older_0604, (1000, 1000))
    os.utime(newer_0604, (2000, 2000))
    series = eod_series(tmp_path)
    assert [r["date"] for r in series] == ["2026-06-04", "2026-06-05"]  # 정렬
    assert series[0]["accepted_hit_rate"] == 0.0                        # 06-04 최신 dup 채택(0.99 아님)
    assert series[1]["total_rejects"] == 2516


def test_performance_series_empty(tmp_path):
    assert eod_series(tmp_path) == []
    assert ShadowReader(tmp_path, tmp_path).state()["data_status"]["performance_series"] == "offline"


def test_shape_over_filter_missing_fields_are_none_not_zero():
    shaped = shape_over_filter({"label": "X"}, "x.json")
    assert shaped["total_rejects"] is None and shaped["per_gate"] == []
    assert shaped["rejected_missed_rate"] is None
    assert shaped["baseline"] is None  # baseline 부재 → None(0 날조 금지)


# --------------------------------------------------------------------------- #
# S12-a tag edge (일자 층화 CMH + BHY FDR) — /api/tag_edge 소스
# --------------------------------------------------------------------------- #
def _edge_report(**over):
    body = {
        "label": "KR_tag_verdict_edge_suite",
        "generated_from": {"pairs": 478, "days": 8},
        "bars_provenance": {"archive_as_of": "20260901"},
        "tag_edges": {
            "label": "per-stock tag edge (day-stratified, FDR-controlled)",
            "fdr_method": "bhy", "fdr_level": 0.1,
            "n_tags": 89, "n_tags_in_fdr_family": 57, "n_significant": 1,
            "git_shas": ["2dc05263"],
            "caveats": ["screening only: significant != proven edge"],
            "rows": [
                {"tag": "VOLUME_MONEY_SURGE_DETECTED", "family": "volume", "n_days": 8,
                 "n_informative": 8, "treat_n": 53, "treat_hits": 28, "control_n": 425,
                 "control_hits": 113, "edge": 0.2594, "odds_ratio_mh": 2.6,
                 "p_value": 0.00012, "q_value": 0.0317, "significant": True,
                 "all_days_zero_treatment": False},
                {"tag": "FOREIGN_BROKER_NET_BUY", "family": "flow", "n_days": 8,
                 "n_informative": 0, "treat_n": 0, "treat_hits": 0, "control_n": 478,
                 "control_hits": 141, "edge": None, "odds_ratio_mh": None,
                 "p_value": None, "q_value": None, "significant": False,
                 "all_days_zero_treatment": True},
            ],
        },
    }
    body.update(over)
    return body


def test_tag_edge_offline_is_honest_not_empty_table(tmp_path):
    body = ShadowReader(tmp_path, tmp_path).tag_edge()
    assert body["schema_version"] == "tag_edge.v1"
    assert body["data_status"] == "offline"
    assert body["report"] is None
    assert "EOD verdict" in body["blank_reason"]  # 부재 사유를 이름으로 지목


def test_tag_edge_live_passthrough(tmp_path):
    (tmp_path / "KR_edge_2026-09-04.json").write_text(
        json.dumps(_edge_report()), encoding="utf-8"
    )
    body = ShadowReader(tmp_path, tmp_path).tag_edge()
    assert body["data_status"] == "live" and body["blank_reason"] is None
    assert body["source_file"] == "KR_edge_2026-09-04.json"
    report = body["report"]
    assert report["report_date"] == "2026-09-04"
    assert report["generated_from"] == {"pairs": 478, "days": 8}
    edges = report["tag_edges"]
    assert (edges["n_tags"], edges["n_tags_in_fdr_family"], edges["n_significant"]) == (89, 57, 1)
    assert edges["fdr_method"] == "bhy" and edges["fdr_level"] == 0.1
    assert edges["caveats"]  # 해석 경고를 요약하지 않고 그대로 싣는다
    first, second = edges["rows"]
    assert first["tag"] == "VOLUME_MONEY_SURGE_DETECTED" and first["significant"] is True
    assert first["q_value"] == 0.0317 and first["edge"] == 0.2594
    # 미발화 태그: edge/p/q 를 0 으로 강등하지 않고 None + 생산자 점검 플래그로 남긴다.
    assert second["edge"] is None and second["q_value"] is None
    assert second["all_days_zero_treatment"] is True


def test_tag_edge_reports_a_failed_section_instead_of_an_empty_table(tmp_path):
    (tmp_path / "KR_edge_2026-09-04.json").write_text(
        json.dumps(_edge_report(tag_edges={"error": "ValueError('bad fdr')"})), encoding="utf-8"
    )
    body = ShadowReader(tmp_path, tmp_path).tag_edge()
    assert body["data_status"] == "live"          # 파일은 읽혔다
    assert body["report"]["tag_edges"] is None    # 그러나 섹션은 실패
    assert "ValueError" in body["blank_reason"]


def test_tag_edge_corrupt_file_is_unreadable(tmp_path):
    (tmp_path / "KR_edge_2026-09-04.json").write_text("{not json", encoding="utf-8")
    body = ShadowReader(tmp_path, tmp_path).tag_edge()
    assert body["data_status"] == "unreadable"
    assert body["unreadable_file"] == "KR_edge_2026-09-04.json"
    assert body["report"] is None


def test_tag_edge_needle_does_not_collide_with_the_other_reports(tmp_path):
    """``eod``/``tag_verdict`` 리포트를 edge 로 오독하면 화면이 엉뚱한 표를 낸다."""
    (tmp_path / "KR_eod_2026-09-04.json").write_text(json.dumps({"label": "eod"}), encoding="utf-8")
    (tmp_path / "KR_tag_verdict_2026-09-04.json").write_text(
        json.dumps({"label": "tag"}), encoding="utf-8"
    )
    assert ShadowReader(tmp_path, tmp_path).tag_edge()["data_status"] == "offline"
