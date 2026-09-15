"""DAT-0 채움률 측정기 — 결손 5종을 서로 다른 사실로 낸다(0 강등 금지).

커버리지: ① 증거 종류별 계수(후보 필드·중첩 점 경로·key_levels·engine_votes prefix·
score_breakdown 축·파일 헤더·match_set outcome·MANAGE_DECISION payload) ② 사유 판정
(absent_producer·absent_imprint·absent_data·partial_fill·stale) ③ **달력 기준 신선도**(관측 파일
중 최신을 기준선으로 쓰는 자기참조 금지) ④ 프로파일 분리 분모(PREMARKET/INTRADAY/CLOSE 혼합 금지)
⑤ 결측 값 규율(NaN·빈 문자열 = 결손 · 빈 리스트 = 관측된 결과) ⑥ 표 드리프트 경고 ⑦ payload 형식
위반은 분모가 아니라 errors ⑧ `/api/data_completeness` OFFLINE/LIVE/STALE ⑨ `plan_reader` 의
additive `data_gaps`(KR 리포트만·`actionable` 포함).
"""
from __future__ import annotations

import json
from datetime import UTC, datetime
from pathlib import Path

import pytest
from fastapi.testclient import TestClient

from stockbot.learning.measurement.data_completeness import (
    BASELINE_CALENDAR,
    FRESHNESS_FRESH,
    FRESHNESS_NA,
    FRESHNESS_STALE,
    LEDGER_PROFILE,
    REASON_ABSENT_DATA,
    REASON_ABSENT_IMPRINT,
    REASON_ABSENT_PRODUCER,
    REASON_PARTIAL_FILL,
    REASON_STALE,
    SCHEMA_VERSION,
    STATUS_GAP,
    _is_filled,
    build_data_completeness,
    calendar_latest_completed_session,
    format_completeness_summary,
)
from stockbot.market_data.data_requirements import score_axis_id
from stockbot.shared.paths import data_completeness_dir
from stockbot.shared.utils.atomic_json import write_json
from stockbot.surface.dashboard.app import create_app
from stockbot.surface.dashboard.plan_reader import PlanReader

_DATES = ("2026-09-14", "2026-09-15")
#: 창(_DATES)의 마지막 날이 **달력상 최신 완료 세션**이 되는 시각 = 2026-09-15 16:00 KST.
_NOW_IN_WINDOW = datetime(2026, 9, 15, 7, 0, tzinfo=UTC)
#: 창보다 한 달 뒤 — 달력 기준선이 앞서 나가 창 전체가 stale 이 되는 시각.
_NOW_LONG_AFTER = datetime(2026, 10, 15, 7, 0, tzinfo=UTC)


def _candidate(symbol: str, **over) -> dict:
    """최소 후보 레코드 — 실 후보 파일(candidate.v1)의 축 자리만 재현한다."""
    row = {
        "symbol": symbol,
        "rank": 1,
        "context_score": 90.0,
        "capture_price": 5000.0,
        "capture_volume": 1000,
        "market_cap_krw": 1.0e11,
        "atr_at_scan": 100.0,
        "candidate_types": ["SWING_BREAKOUT"],
        "activation_required": ["level_respect"],
        "risk_flags": [],
        "approach_facts": {"rvol": 2.0},
        "engine_votes": ["OVERHEAD_SUPPLY_CLEAR", "KOSPI_REGIME_SOFT_WEIGHT"],
        "key_levels": {"support": 4900.0, "resistance": 5200.0, "weekly_support": 4800.0},
        "scenario_entry": 5210.0,
        "scenario_stop": 4890.0,
        "scenario_template_id": "T01",
        "invalidation": ["structure_break_intraday"],
        "do_not_chase_above": 5400.0,
        "candidate_grade": {"grade": "B"},
        "scenario_match_set": {
            "match_set_id": "sms_1",
            "outcomes": [{"target": 5600.0, "rr": 2.0}],
        },
    }
    row.update(over)
    return row


def _write_candidates(root: Path, date: str, rows: list[dict], *, profile: str = "PREMARKET"):
    root.mkdir(parents=True, exist_ok=True)
    body = {
        "schema_version": "candidate.v1",
        "trading_date": date,
        "market": "KR",
        # 실 계약의 헤더 형상(``DataQuality.to_dict``) — 축 증거가 ``data_quality.status`` 다.
        "data_quality": {"status": "OK", "provider": "test", "stale_symbols": []},
        "candidates": rows,
    }
    (root / f"KR_{profile}_{date}.json").write_text(
        json.dumps(body, ensure_ascii=False), encoding="utf-8"
    )


def _write_manage_events(root: Path, date: str, count: int, *, payload_override=None):
    root.mkdir(parents=True, exist_ok=True)
    lines = []
    for i in range(count):
        payload = {
            "symbol": "000001",
            "decision": {"selected_action": "hold"},
            "priced": True,
            "snapshot_age_sec": 10.0,
        } if payload_override is None else payload_override
        lines.append(json.dumps({
            "event_id": f"e{i}",
            "event_type": "MANAGE_DECISION",
            "trade_id": "t1",
            "ts": f"{date}T01:00:00+00:00",
            "payload": payload,
        }))
    (root / f"trade_events-{date}.jsonl").write_text("\n".join(lines) + "\n", encoding="utf-8")


@pytest.fixture
def dirs(tmp_path):
    return tmp_path / "observe" / "candidates", tmp_path / "ledger" / "counterfactual"


def _build(cand_dir, ledger_dir, *, now=_NOW_IN_WINDOW, sessions=5, market="KR"):
    return build_data_completeness(
        candidates_dir=cand_dir, ledger_partition_dir=ledger_dir,
        market=market, sessions=sessions, now=now,
    )


def _rows(report: dict) -> dict[str, dict]:
    return {row["id"]: row for row in report["axes"]}


# ── 값 규율 ──────────────────────────────────────────────────────────────────────────────
@pytest.mark.parametrize(
    ("value", "expected"),
    [
        (None, False),
        (float("nan"), False),
        (float("inf"), False),
        (0.0, True),          # 관측된 0 은 결손이 아니다
        ("", False),
        ("  ", False),
        ("x", True),
        ([], True),           # "재어 보니 없다" = 관측 결과
        ({}, True),
        (False, True),        # bool 은 판정 결과지 결측이 아니다
    ],
)
def test_is_filled_separates_unmeasured_from_measured_zero(value, expected) -> None:
    assert _is_filled(value) is expected


# ── 달력 기준선 ───────────────────────────────────────────────────────────────────────────
def test_calendar_baseline_is_the_market_calendar_not_the_newest_file() -> None:
    """기준선은 시장 캘린더가 소유한다 — 관측 파일 중 최신을 쓰면 자기참조다."""
    # 2026-09-15(화) 16:00 KST = 마감 뒤 → 당일이 완료 세션.
    assert calendar_latest_completed_session("KR", _NOW_IN_WINDOW) == "2026-09-15"
    # 같은 날 09:00 KST(마감 전) → 직전 거래일.
    before_close = datetime(2026, 9, 15, 0, 0, tzinfo=UTC)
    assert calendar_latest_completed_session("KR", before_close) == "2026-09-14"
    # US 는 당일 완료 규칙이 코드에 없어 보수적으로 어제까지만 센다.
    assert calendar_latest_completed_session("US", _NOW_IN_WINDOW) == "2026-09-14"
    assert calendar_latest_completed_session("JP", _NOW_IN_WINDOW) is None


def test_window_behind_the_calendar_makes_every_daily_axis_stale(dirs) -> None:
    """스캔이 멈춰 창이 달력보다 뒤처지면 100% 채운 축도 fresh 가 아니라 **stale** 이다."""
    cand_dir, ledger_dir = dirs
    for date in _DATES:
        _write_candidates(cand_dir, date, [_candidate("000001")])
    fresh = _build(cand_dir, ledger_dir, now=_NOW_IN_WINDOW)
    assert fresh["window"]["baseline_basis"] == BASELINE_CALENDAR
    assert _rows(fresh)["scan.market_cap"]["reason"] is None
    assert _rows(fresh)["scan.market_cap"]["freshness_status"] == FRESHNESS_FRESH

    stale = _build(cand_dir, ledger_dir, now=_NOW_LONG_AFTER)
    row = _rows(stale)["scan.market_cap"]
    assert row["fill_rate"] == 1.0            # 창 안에서는 다 찼는데
    assert row["freshness_status"] == FRESHNESS_STALE
    assert row["reason"] == REASON_STALE      # 그래도 결손이다
    assert any("달력 최신 완료 세션" in err for err in stale["errors"])
    assert stale["summary"]["by_reason"][REASON_STALE] >= 1


# ── 계수·사유 ────────────────────────────────────────────────────────────────────────────
def test_counts_each_evidence_kind_from_real_shaped_artifacts(dirs) -> None:
    cand_dir, ledger_dir = dirs
    for date in _DATES:
        _write_candidates(cand_dir, date, [_candidate("000001"), _candidate("000002")])
        _write_manage_events(ledger_dir, date, 3)

    report = _build(cand_dir, ledger_dir)
    rows = _rows(report)

    # 후보 필드(2종목 x 2일 = 4회 시도, 전부 참)
    assert rows["scan.market_cap"]["attempted"] == 4
    assert rows["scan.market_cap"]["fill_rate"] == 1.0
    # 중첩 점 경로 — 컨테이너 존재가 아니라 **축 값**을 본다
    assert rows["scan.rvol"]["evidence_keys"] == ["approach_facts.rvol"]
    assert rows["scan.rvol"]["fill_rate"] == 1.0
    assert rows["entry.conviction_grade"]["evidence_keys"] == ["candidate_grade.grade"]
    assert rows["entry.conviction_grade"]["fill_rate"] == 1.0
    # 파일 헤더는 파일당 1회
    assert rows["scan.data_quality_verdict"]["attempted"] == 2
    assert rows["scan.data_quality_verdict"]["fill_rate"] == 1.0
    # key_levels
    assert rows["scan.weekly_levels"]["fill_rate"] == 1.0
    assert rows["scan.ma_levels"]["fill_rate"] == 0.0
    # engine_votes prefix
    assert rows["scan.overhead_supply"]["fill_rate"] == 1.0
    # match_set outcome
    assert rows["scenario.target_price"]["attempted"] == 4
    assert rows["scenario.target_price"]["fill_rate"] == 1.0
    # MANAGE_DECISION payload (3건 x 2일)
    assert rows["manage.last_price"]["attempted"] == 6
    assert rows["manage.last_price"]["fill_rate"] == 1.0
    assert rows["manage.last_price"]["per_profile"] == {
        LEDGER_PROFILE: {"attempted": 6, "filled": 6, "fill_rate": 1.0}
    }
    assert report["window"]["sessions_observed"] == list(_DATES)


def test_container_only_evidence_would_hide_a_missing_axis_value(dirs) -> None:
    """``approach_facts`` 가 있어도 ``rvol`` 이 없으면 **결손**이다(컨테이너 존재 ≠ 축 채움)."""
    cand_dir, ledger_dir = dirs
    _write_candidates(cand_dir, _DATES[1], [
        _candidate("000001"),
        _candidate("000002", approach_facts={"nearest_level_dist_atr": 0.5}),
    ])
    rows = _rows(_build(cand_dir, ledger_dir))
    assert rows["scan.rvol"]["fill_rate"] == 0.5
    assert rows["scan.rvol"]["reason"] == REASON_PARTIAL_FILL


def test_always_present_axes_are_flagged_so_totals_do_not_overstate(dirs) -> None:
    """``to_dict`` 가 무조건 직렬화하는 자리는 100% 가 '늘 채워진다'는 뜻이 아니다."""
    cand_dir, ledger_dir = dirs
    _write_candidates(cand_dir, _DATES[1], [_candidate("000001")])
    rows = _rows(_build(cand_dir, ledger_dir))
    assert rows["entry.risk_flags"]["always_present"] is True
    assert rows["scan.candidate_types"]["always_present"] is True
    assert rows["entry.activation_required"]["always_present"] is True
    assert rows["scan.market_cap"]["always_present"] is False
    assert "entry.risk_flags" in _build(
        cand_dir, ledger_dir
    )["requirements"]["axes_always_present"]


def test_reason_vocabulary_distinguishes_four_kinds_of_gap(dirs) -> None:
    cand_dir, ledger_dir = dirs
    for date in _DATES:
        # 한 종목만 ma_support 를 갖는다 → partial_fill
        _write_candidates(cand_dir, date, [
            _candidate("000001"),
            _candidate("000002", key_levels={
                "support": 4900.0, "resistance": 5200.0,
                "weekly_support": 4800.0, "ma_support": 4950.0,
            }),
        ])
        _write_manage_events(ledger_dir, date, 1)
    report = _build(cand_dir, ledger_dir)
    rows = _rows(report)

    assert rows[score_axis_id("premarket_range")]["reason"] == REASON_ABSENT_PRODUCER
    assert rows["manage.rvol"]["reason"] == REASON_ABSENT_IMPRINT
    assert rows["manage.rvol"]["attempted"] == 0  # 0% 가 아니라 '측정 불가'
    assert rows["scan.fibonacci_levels"]["reason"] == REASON_ABSENT_DATA
    assert rows["scan.ma_levels"]["reason"] == REASON_PARTIAL_FILL
    assert rows["scan.ma_levels"]["fill_rate"] == 0.5
    assert rows["scan.market_cap"]["reason"] is None
    by_reason = report["summary"]["by_reason"]
    assert by_reason[REASON_ABSENT_PRODUCER] >= 1
    assert by_reason[REASON_ABSENT_IMPRINT] >= 1
    assert report["summary"]["gaps"] == len(report["summary"]["gap_axis_ids"])
    # actionable = 지금 데이터를 채워 줄일 수 있는 결손만(생산자 구현·각인 신설은 제외)
    assert report["summary"]["actionable"] == sum(
        by_reason.get(r, 0) for r in (REASON_ABSENT_DATA, REASON_PARTIAL_FILL, REASON_STALE)
    )


def test_manage_axis_stale_when_the_latest_session_has_no_decisions(dirs) -> None:
    """이전일은 100%, 최신일은 판정 0건 → 관리 축은 stale(창 안 100% 로 위장되지 않는다)."""
    cand_dir, ledger_dir = dirs
    for date in _DATES:
        _write_candidates(cand_dir, date, [_candidate("000001")])
    _write_manage_events(ledger_dir, _DATES[0], 4)  # 최신일(_DATES[1]) 은 원장 없음
    rows = _rows(_build(cand_dir, ledger_dir))
    row = rows["manage.last_price"]
    assert row["fill_rate"] == 1.0
    assert row["last_seen_at"] == _DATES[0]
    assert row["freshness_status"] == FRESHNESS_STALE
    assert row["reason"] == REASON_STALE


def test_frozen_and_monthly_axes_are_not_judged_stale(dirs) -> None:
    cand_dir, ledger_dir = dirs
    _write_candidates(cand_dir, _DATES[1], [_candidate("000001")])
    rows = _rows(_build(cand_dir, ledger_dir, now=_NOW_LONG_AFTER))
    assert rows["manage.orb_low"]["freshness_status"] == FRESHNESS_NA
    assert rows["scan.liquidity_floor"]["freshness_status"] == FRESHNESS_NA


# ── 프로파일 분리 분모 ────────────────────────────────────────────────────────────────────
def test_profiles_are_counted_separately_not_mixed_into_one_denominator(dirs) -> None:
    """같은 날 PREMARKET+INTRADAY 가 한 분모에 섞이면 분봉 축 채움률이 거짓으로 낮아진다."""
    cand_dir, ledger_dir = dirs
    date = _DATES[1]
    _write_candidates(cand_dir, date, [_candidate("000001"), _candidate("000002")],
                      profile="PREMARKET")
    _write_candidates(cand_dir, date, [
        _candidate("000001", key_levels={"support": 4900.0, "orb_high": 5100.0, "orb_low": 5000.0}),
        _candidate("000002", key_levels={"support": 4900.0, "orb_high": 5100.0, "orb_low": 5000.0}),
    ], profile="INTRADAY")

    report = _build(cand_dir, ledger_dir)
    rows = _rows(report)
    orb = rows["scan.intraday_orb"]
    assert report["window"]["profiles_observed"] == ["INTRADAY", "PREMARKET"]
    # 합산은 파생물이라 절반이지만…
    assert orb["fill_rate"] == 0.5
    # …프로파일 분해가 진짜 사실을 낸다: 분봉이 있는 프로파일에서는 100%.
    assert orb["per_profile"]["INTRADAY"]["fill_rate"] == 1.0
    assert orb["per_profile"]["PREMARKET"]["fill_rate"] == 0.0
    # 같은 날 두 파일이 한 날짜 분모로 합쳐진다(파생 per_date).
    assert orb["per_date"][date] == {"attempted": 4, "filled": 2}


# ── 채점 축·드리프트 ─────────────────────────────────────────────────────────────────────
def test_score_axes_count_only_declared_breakdown_entries(dirs) -> None:
    cand_dir, ledger_dir = dirs
    breakdown = {
        "playbook": "SWING_BREAKOUT",
        "score": 70.0,
        "axes": [
            {"axis": "rvol", "weight": 1.0, "score": 20.0, "state": "scored"},
            {"axis": "leadership", "weight": 1.0, "score": None, "state": "absent_data"},
            {"axis": "premarket_range", "weight": 1.0, "score": None,
             "state": "absent_producer"},
        ],
    }
    _write_candidates(cand_dir, _DATES[1], [
        _candidate("000001", score_breakdown=breakdown),
        _candidate("000002"),  # 분해 없음 = 이 축의 관측 기회가 아니다
    ])
    rows = _rows(_build(cand_dir, ledger_dir))
    assert rows[score_axis_id("rvol")]["attempted"] == 1
    assert rows[score_axis_id("rvol")]["fill_rate"] == 1.0
    assert rows[score_axis_id("leadership")]["attempted"] == 1
    assert rows[score_axis_id("leadership")]["fill_rate"] == 0.0
    assert rows[score_axis_id("leadership")]["reason"] == REASON_ABSENT_DATA
    # 생산자 부재 축은 분해에 나와도 사유가 absent_producer 로 유지된다
    assert rows[score_axis_id("premarket_range")]["reason"] == REASON_ABSENT_PRODUCER


def test_unregistered_score_axis_is_reported_as_table_drift(dirs) -> None:
    cand_dir, ledger_dir = dirs
    _write_candidates(cand_dir, _DATES[1], [_candidate("000001", score_breakdown={
        "playbook": "SWING_BREAKOUT",
        "score": 50.0,
        "axes": [{"axis": "brand_new_axis", "weight": 1.0, "score": 50.0, "state": "scored"}],
    })])
    report = _build(cand_dir, ledger_dir)
    assert report["drift"]["unregistered_score_axes"] == ["brand_new_axis"]
    assert any("표 드리프트" in err for err in report["errors"])


def test_axis_registered_for_another_market_is_not_drift(dirs) -> None:
    """KR 표에만 없고 US 표에 있는 축을 '미등록'으로 부르면 거짓 경고다(전 표와 대조)."""
    cand_dir, ledger_dir = dirs
    _write_candidates(cand_dir, _DATES[1], [_candidate("000001", score_breakdown={
        "playbook": "SWING_TREND_FOLLOW",
        "score": 50.0,
        "axes": [{"axis": "money_surge", "weight": 1.0, "score": 50.0, "state": "scored"}],
    })])
    report = _build(cand_dir, ledger_dir)
    assert report["drift"]["unregistered_score_axes"] == []


# ── 정직한 실패 ───────────────────────────────────────────────────────────────────────────
def test_malformed_manage_payload_is_an_error_not_a_denominator(dirs) -> None:
    """payload 가 dict 가 아니면 그 이벤트로는 어떤 축도 못 잰다 — 분모를 늘리지 않는다."""
    cand_dir, ledger_dir = dirs
    _write_candidates(cand_dir, _DATES[1], [_candidate("000001")])
    _write_manage_events(ledger_dir, _DATES[1], 2, payload_override="not-a-dict")
    report = _build(cand_dir, ledger_dir)
    assert _rows(report)["manage.last_price"]["attempted"] == 0
    assert any("payload 형식 위반" in err for err in report["errors"])


def test_no_candidate_files_is_an_honest_error_not_a_clean_report(dirs) -> None:
    cand_dir, ledger_dir = dirs
    cand_dir.mkdir(parents=True)
    report = _build(cand_dir, ledger_dir)
    assert report["window"]["sessions_observed"] == []
    assert any("후보 파일" in err for err in report["errors"])
    assert report["summary"]["gaps"] == report["summary"]["total_axes"]
    assert all(row["status"] == STATUS_GAP for row in report["axes"])


def test_session_window_keeps_only_the_most_recent_dates(dirs) -> None:
    cand_dir, ledger_dir = dirs
    for date in ("2026-09-10", "2026-09-11", "2026-09-14", "2026-09-15"):
        _write_candidates(cand_dir, date, [_candidate("000001")])
    report = _build(cand_dir, ledger_dir, sessions=2)
    assert report["window"]["sessions_observed"] == ["2026-09-14", "2026-09-15"]


def test_corrupt_candidate_file_is_recorded_not_swallowed(dirs) -> None:
    cand_dir, ledger_dir = dirs
    cand_dir.mkdir(parents=True)
    (cand_dir / "KR_PREMARKET_2026-09-15.json").write_text("{not json", encoding="utf-8")
    report = _build(cand_dir, ledger_dir)
    assert any("판독 실패" in err for err in report["errors"])


def test_format_summary_lists_every_gap_reason(dirs) -> None:
    cand_dir, ledger_dir = dirs
    for date in _DATES:
        _write_candidates(cand_dir, date, [_candidate("000001")])
    report = _build(cand_dir, ledger_dir, now=_NOW_LONG_AFTER)
    text = format_completeness_summary(report)
    assert REASON_ABSENT_PRODUCER in text
    assert REASON_ABSENT_IMPRINT in text
    assert REASON_STALE in text                     # 창 전체가 달력보다 뒤처졌다
    assert "scan.market_cap" in text                # 결손 축 id 를 숨기지 않는다
    assert str(report["summary"]["gaps"]) in text


# ── 표면 ─────────────────────────────────────────────────────────────────────────────────
@pytest.fixture
def client(tmp_path):
    state_dir = tmp_path / "state"
    log_dir = tmp_path / "logs"
    state_dir.mkdir()
    log_dir.mkdir()
    learning_dir = tmp_path / "learning"
    learning_dir.mkdir()
    app = create_app(state_dir, log_dir, learning_dir=learning_dir)
    return TestClient(app), learning_dir


def _report_doc(*, sessions: list[str], gaps: int) -> dict:
    return {
        "schema_version": SCHEMA_VERSION,
        "market": "KR",
        "generated_at_utc": datetime.now(UTC).isoformat(),
        "window": {"sessions_observed": sessions},
        "summary": {"gaps": gaps},
    }


def test_api_data_completeness_is_offline_without_a_report(client) -> None:
    api, _learning = client
    res = api.get("/api/data_completeness")
    assert res.status_code == 200
    body = res.json()
    assert body["status"] == "OFFLINE"
    assert body["schema_version"] == SCHEMA_VERSION
    assert body["blank_reason"]


def test_api_data_completeness_serves_the_latest_report(client) -> None:
    api, learning = client
    root = data_completeness_dir(learning)
    today = calendar_latest_completed_session("KR", datetime.now(UTC))
    write_json(root / "KR_2026-09-14.json", _report_doc(sessions=[today], gaps=9))
    write_json(root / "KR_2026-09-15.json", _report_doc(sessions=[today], gaps=7))
    body = api.get("/api/data_completeness").json()
    assert body["status"] == "LIVE"
    assert body["summary"]["gaps"] == 7
    assert body["available"] == ["2026-09-14", "2026-09-15"]
    assert body["sessions_observed"] == [today]
    assert body["report_age_sec"] is not None and body["report_age_sec"] >= 0

    dated = api.get("/api/data_completeness", params={"date": "2026-09-14"}).json()
    assert dated["summary"]["gaps"] == 9
    assert api.get("/api/data_completeness", params={"date": "nope"}).status_code == 400
    assert api.get("/api/data_completeness", params={"market": "JP"}).status_code == 400
    assert api.get("/api/data_completeness", params={"date": "2020-01-01"}).status_code == 404


def test_api_data_completeness_reports_stale_when_the_window_lags_the_calendar(client) -> None:
    api, learning = client
    write_json(
        data_completeness_dir(learning) / "KR_2020-01-02.json",
        _report_doc(sessions=["2020-01-02"], gaps=5),
    )
    body = api.get("/api/data_completeness").json()
    assert body["status"] == "STALE"
    assert body["blank_reason"] and "오래됐" in body["blank_reason"]
    assert body["calendar_latest_session"] > "2020-01-02"


def test_plan_reader_attaches_data_gaps_only_when_the_kr_report_exists(tmp_path) -> None:
    repo_root = Path(__file__).resolve().parents[2]
    learning = tmp_path / "learning"
    learning.mkdir()
    root = data_completeness_dir(learning)

    before = PlanReader(repo_root, learning_dir=learning).report()
    bp2 = next(bp for bp in before["big_picture"] if "DAT-0" in bp["related_ids"])
    assert "data_gaps" not in bp2["progress"]

    # US 리포트가 **더 늦은 날짜**로 있어도 계획 페이지는 KR 만 읽는다(두 시장은 별 리포트다).
    write_json(root / "US_2026-09-20.json", {
        "schema_version": SCHEMA_VERSION, "market": "US",
        "summary": {"total_axes": 63, "gaps": 49, "actionable": 26, "by_reason": {}},
    })
    write_json(root / "KR_2026-09-15.json", {
        "schema_version": SCHEMA_VERSION,
        "market": "KR",
        "generated_at_utc": "2026-09-15T00:00:00+00:00",
        "window": {"sessions_observed": ["2026-09-15"]},
        "summary": {
            "total_axes": 96, "gaps": 79, "actionable": 54,
            "by_reason": {REASON_ABSENT_DATA: 19},
        },
    })
    after = PlanReader(repo_root, learning_dir=learning).report()
    bp2 = next(bp for bp in after["big_picture"] if "DAT-0" in bp["related_ids"])
    gaps = bp2["progress"]["data_gaps"]
    assert gaps["market"] == "KR"
    assert gaps["gaps"] == 79
    assert gaps["actionable"] == 54
    assert gaps["sessions_observed"] == ["2026-09-15"]
    assert gaps["source"] == "KR_2026-09-15.json"
    # 다른 BP 에는 붙지 않는다(보조 필드는 데이터 완결 BP 전용)
    others = [bp for bp in after["big_picture"] if "DAT-0" not in bp["related_ids"]]
    assert others and all("data_gaps" not in bp["progress"] for bp in others)
