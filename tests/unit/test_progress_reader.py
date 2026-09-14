"""dashboard/progress_reader.py — 계층별 실증 진행(SH-8.2) + 데이터 정직성(SH-8.7) read-only 집계
회귀 테스트.

손기록(plan.md/PHASES.md) 비참조 원칙: 이 리더는 코드/git/실제 산출 파일에서만 사실을 도출한다.
검증 좌표(원칙 H): 계층별 코드/테스트/산출물/판정 · 호출부 0건 후보 · 자백형 dead code ·
계측 완결성 필드 채움률 · 60s TTL 캐시 · **SH-8.7 data_health**(워치리스트 asof 신선도 · 지수
이력 결손 연속일 · market_context blank_reason 정직-실패 · krx_index_history failures envelope
소비). tmp_path 합성 저장소만 사용(실 repo 미접촉).
"""
from __future__ import annotations

import json
import os
import time
from datetime import UTC, datetime, timedelta

from stockbot.surface.dashboard.progress_reader import (
    ProgressReader,
    _eod_close_asof_to_utc,
    _index_history_gap_report,
    _krx_failures_section,
    _market_context_blank_reason_violation,
    _top_section_blank_reason_violations,
    _watchlist_freshness_violations,
)


def _write(path, text=""):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text, encoding="utf-8")


def _make_repo(tmp_path):
    root = tmp_path
    # observe 계층 — candidates_dir 산출물 있음(신선) + 참조되는 top-level def 1개 + 미참조 1개.
    _write(root / "stockbot" / "market_data" / "scan.py", (
        "def build_candidates():\n"
        "    return []\n\n"
        "def orphan_function():\n"
        "    return None\n\n"
        "def _private_helper():\n"
        "    return None\n"
    ))
    _write(root / "stockbot" / "market_data" / "consumer.py", (
        "from stockbot.app.scan.scan import build_candidates\n\n"
        "def use_it():\n"
        "    return build_candidates()\n"
    ))
    _write(
        root / "data" / "observe" / "candidates" / "KR_INTRADAY_2026-07-21.json",
        json.dumps({"symbols": []}),
    )

    # risk 계층 — kill_switch.json 산출물 없음(미가동 케이스) + 자백형 dead-code 주석 1건.
    _write(root / "stockbot" / "risk" / "kill_switch.py", (
        "# LEGACY_ENV_LOADER 는 프로덕션 호출부 0 = dead config 라 미배선(원칙 D).\n"
        "def activate():\n"
        "    return True\n"
    ))

    # manage 계층 — 산출물이 오래됨(정체 케이스, mtime 을 뒤에서 과거로 되돌린다).
    _write(root / "stockbot" / "position" / "position_store.py", "def save():\n    return None\n")
    _write(root / "data" / "state" / "paper" / "runtime_state.json", json.dumps({}))

    # levels 계층 — 코드는 있으나 산출물 spec 자체가 None(매핑 미정의) 케이스 확인용 코드만 필요.
    _write(root / "stockbot" / "structure" / "level_map.py", "def build_level_map():\n    return {}\n")

    # tests/ — observe 계층 참조 카운트용.
    _write(root / "tests" / "test_observe.py", "from stockbot.market_data import scan\n")
    _write(root / "tests" / "test_unrelated.py", "from stockbot.risk import kill_switch\n")

    # counterfactual trade_events 파티션 — 계측 완결성 섹션.
    events = [
        {
            "event_type": "ENTRY_SNAPSHOT",
            "payload": {
                "policy_version": None,
                "policy_config_hash": None,
                "feature_snapshot": {"scenario_entry": 100.0, "scenario_stop": 90.0},
            },
        },
        {
            "event_type": "ENTRY_SNAPSHOT",
            "payload": {
                "policy_version": "policy-v1-abc",
                "policy_config_hash": "deadbeef",
                "feature_snapshot": {"scenario_entry": 200.0, "scenario_stop": 180.0},
            },
        },
        {
            "event_type": "TRADE_CLOSED",
            "payload": {
                "excursions": {"mfe_r": 0.1},
                "giveback_r": 0.05,
                "pnl": {"realized_r_multiple": -0.1, "realized_net_pnl_krw": -500.0},
                "exit_reason": "STOP_HIT",
            },
        },
        {"event_type": "FILL", "payload": {"side": "LONG"}},
    ]
    lines = "\n".join(json.dumps(e) for e in events) + "\n"
    _write(root / "data" / "ledger" / "counterfactual" / "trade_events-2026-07-21.jsonl", lines)
    return root


def test_layers_section_reports_code_tests_artifact_and_verdict(tmp_path):
    root = _make_repo(tmp_path)
    reader = ProgressReader(root)
    rep = reader.report()

    by_layer = {row["layer"]: row for row in rep["layers"]}

    observe = by_layer["observe"]
    assert observe["code_files"] == 2
    assert observe["code_lines"] > 0
    assert observe["test_files_referencing"] == 1  # test_observe.py 만 stockbot.app.scan 참조
    assert observe["artifact"]["file_count"] == 1
    assert observe["artifact"]["latest_file"] == "data/observe/candidates/KR_INTRADAY_2026-07-21.json"
    assert observe["verdict"] == "가동"  # 방금 write 했으므로 mtime = now

    risk = by_layer["risk"]
    assert risk["artifact"]["file_count"] == 0
    assert risk["verdict"] == "미가동"

    levels = by_layer["levels"]
    assert levels["artifact"]["file_count"] is None
    assert levels["verdict"] == "매핑 미정의"


def test_stale_artifact_is_stagnant_not_active(tmp_path):
    root = _make_repo(tmp_path)
    stale = root / "data" / "state" / "paper" / "runtime_state.json"
    old = time.time() - 10 * 86400  # 10일 전 — 신선도 임계(3일) 초과
    os.utime(stale, (old, old))

    reader = ProgressReader(root)
    rep = reader.report()
    manage = next(row for row in rep["layers"] if row["layer"] == "manage")
    assert manage["artifact"]["file_count"] == 1
    assert manage["verdict"] == "정체"


def test_zero_reference_candidate_excludes_referenced_and_private(tmp_path):
    root = _make_repo(tmp_path)
    reader = ProgressReader(root)
    rep = reader.report()

    names = {c["name"] for c in rep["defects"]["zero_reference_candidates"]}
    assert "orphan_function" in names  # 정의뿐, 어디서도 참조 안 됨
    assert "build_candidates" not in names  # consumer.py 가 참조
    assert "_private_helper" not in names  # private 제외


def test_self_confessed_dead_code_hits_keyword_line(tmp_path):
    root = _make_repo(tmp_path)
    reader = ProgressReader(root)
    rep = reader.report()

    hits = rep["defects"]["self_confessed_dead_code"]
    matched = [h for h in hits if h["file"] == "stockbot/risk/kill_switch.py"]
    assert len(matched) == 1
    assert matched[0]["line"] == 1
    assert "dead config" in matched[0]["text"]


def test_instrumentation_field_fill_counts_match_payload(tmp_path):
    root = _make_repo(tmp_path)
    reader = ProgressReader(root)
    rep = reader.report()

    partitions = rep["instrumentation"]["partitions"]
    assert len(partitions) == 1
    p = partitions[0]
    assert p["date"] == "2026-07-21"
    assert p["n_entry_snapshot"] == 2
    assert p["n_trade_closed"] == 1
    assert p["entry_fields_filled"]["policy_version"] == 1  # 2건 중 1건만 채워짐
    assert p["entry_fields_filled"]["policy_config_hash"] == 1
    assert p["entry_fields_filled"]["feature_snapshot.scenario_entry"] == 2
    assert p["entry_fields_filled"]["feature_snapshot.scenario_stop"] == 2
    assert p["closed_fields_filled"]["excursions"] == 1
    assert p["closed_fields_filled"]["giveback_r"] == 1
    assert p["closed_fields_filled"]["pnl.realized_r_multiple"] == 1
    assert p["closed_fields_filled"]["pnl.realized_net_pnl_krw"] == 1
    assert p["closed_fields_filled"]["exit_reason"] == 1


def test_report_is_ttl_cached_and_refreshes_after_expiry(tmp_path, monkeypatch):
    root = _make_repo(tmp_path)
    reader = ProgressReader(root, ttl_seconds=5.0)

    clock = [1000.0]
    monkeypatch.setattr(time, "monotonic", lambda: clock[0])

    rep1 = reader.report()
    clock[0] += 1.0  # TTL 이내
    rep2 = reader.report()
    assert rep1 is rep2  # 캐시 재사용(재스캔 없음)

    clock[0] += 10.0  # TTL 초과
    # 산출물을 하나 늘려 재계산이 실제 일어났는지 관측 가능하게 만든다.
    _write(root / "data" / "observe" / "candidates" / "KR_INTRADAY_2026-07-22.json", "{}")
    rep3 = reader.report()
    assert rep3 is not rep1
    observe3 = next(row for row in rep3["layers"] if row["layer"] == "observe")
    assert observe3["artifact"]["file_count"] == 2


def test_no_writes_performed(tmp_path):
    """read-only 계약: report() 호출이 tmp_path 트리에 어떤 파일도 추가/변경하지 않는다."""
    root = _make_repo(tmp_path)
    before = sorted(str(p) for p in root.rglob("*"))
    ProgressReader(root).report()
    after = sorted(str(p) for p in root.rglob("*"))
    assert before == after


# ===========================================================================
# SH-8.7 — 데이터 정직성(data_health). owner 가 2026-07-22 수동으로 찾은 3건의 상시 검출.
# ===========================================================================


def _write_json(path, payload):
    _write(path, json.dumps(payload, ensure_ascii=False))


def _watchlist_row(symbol, *, price_basis, asof, stale=None, age_min=None):
    return {
        "symbol": symbol, "price_basis": price_basis, "current_price_asof": asof,
        "current_price_stale": stale, "current_price_age_min": age_min,
    }


def _write_data_health_repo(tmp_path):
    """SH-8.2 계층 기본틀 + SH-8.7 검출 대상(surface_snapshot.json/index_history.json) 합성 저장소."""
    root = _make_repo(tmp_path)
    return root


# ---- A. 신선도 위반 --------------------------------------------------------


def test_watchlist_eod_close_asof_flagged_when_older_than_threshold():
    now = datetime(2026, 7, 22, 2, 0, tzinfo=UTC)
    watchlist = {"rows": [_watchlist_row("000001", price_basis="eod_close", asof="2026-07-18")]}
    out = _watchlist_freshness_violations(watchlist, now)
    assert len(out) == 1
    assert out[0]["symbol"] == "000001"
    assert out[0]["age_hours"] > 33.0


def test_watchlist_eod_close_asof_not_flagged_when_within_threshold():
    now = datetime(2026, 7, 22, 2, 0, tzinfo=UTC)
    # 전날 거래일 종가 — 최악의 경우(자정 직전)에도 33h 임계 미만(§근거 주석의 32.48h 계산).
    watchlist = {"rows": [_watchlist_row("000001", price_basis="eod_close", asof="2026-07-21")]}
    out = _watchlist_freshness_violations(watchlist, now)
    assert out == []


def test_watchlist_live_mark_stale_flag_is_passed_through_not_recomputed():
    now = datetime(2026, 7, 22, 2, 0, tzinfo=UTC)
    watchlist = {
        "rows": [
            _watchlist_row("000002", price_basis="live", asof="2026-07-22T01:00:00+00:00", stale=True),
            _watchlist_row("000003", price_basis="live", asof="2026-07-22T01:59:00+00:00", stale=False),
        ]
    }
    out = _watchlist_freshness_violations(watchlist, now)
    assert [v["symbol"] for v in out] == ["000002"]


def test_eod_close_asof_to_utc_rejects_non_date_formats():
    assert _eod_close_asof_to_utc("2026-07-21T01:00:00+00:00") is None  # live 포맷은 skip 대상
    assert _eod_close_asof_to_utc(None) is None
    assert _eod_close_asof_to_utc("garbage") is None


# ---- B. 결손 연속일 --------------------------------------------------------


def test_history_gap_flags_consecutive_weekday_none_run(tmp_path):
    # 2026-07-14(화)~07-21(화) 평일: 07-14 값 있음, 07-15~07-21 None(5거래일 연속 결손 재현).
    bars = {
        "20260713": None,        # 월요일이지만 실제로는 일요일(무시 — 아래서 실제 요일 확인)
    }
    # 실제 요일 안전을 위해 파이썬으로 평일만 계산해 구성한다.
    trading_days = []
    d = datetime(2026, 7, 6)
    while len(trading_days) < 14:
        if d.weekday() < 5:
            trading_days.append(d.strftime("%Y%m%d"))
        d += timedelta(days=1)
    bars = {day: [100.0, 101.0, 99.0, 100.5] for day in trading_days[:-5]}
    for day in trading_days[-5:]:
        bars[day] = None
    path = tmp_path / "kosdaq_index_history.json"
    _write_json(path, {"version": 1, "idx_name": "코스닥", "bars": bars})

    rep = _index_history_gap_report("kosdaq", path, min_run=2)
    assert rep["available"] is True
    assert rep["trailing_weekday_none_run"] == 5
    assert rep["last_non_none_trading_date"] == trading_days[-6]
    assert rep["violation"] is True


def test_history_gap_not_flagged_when_run_below_threshold(tmp_path):
    trading_days = []
    d = datetime(2026, 7, 6)
    while len(trading_days) < 10:
        if d.weekday() < 5:
            trading_days.append(d.strftime("%Y%m%d"))
        d += timedelta(days=1)
    bars = {day: [100.0, 101.0, 99.0, 100.5] for day in trading_days}
    bars[trading_days[-1]] = None  # 최신 1일만 결손
    path = tmp_path / "kospi_index_history.json"
    _write_json(path, {"version": 1, "idx_name": "코스피", "bars": bars})

    rep = _index_history_gap_report("kospi", path, min_run=2)
    assert rep["trailing_weekday_none_run"] == 1
    assert rep["violation"] is False


def test_history_gap_ignores_weekend_none_in_trailing_run(tmp_path):
    # 금(구멍 아님) -> 토/일(None, 주말=정상) -> 그 다음주 월(구멍 아님)까지 있어도 trailing run=0
    # (평일만 카운트 — 주말 None 은 결손이 아니다).
    bars = {
        "20260717": [100.0, 101.0, 99.0, 100.5],  # 금
        "20260718": None,                          # 토(비거래일 — 카운트 제외)
        "20260719": None,                          # 일(비거래일 — 카운트 제외)
        "20260720": [100.0, 101.0, 99.0, 100.5],  # 월
    }
    path = tmp_path / "kospi_index_history.json"
    _write_json(path, {"version": 1, "idx_name": "코스피", "bars": bars})

    rep = _index_history_gap_report("kospi", path, min_run=2)
    assert rep["weekday_total"] == 2  # 금/월만 평일
    assert rep["trailing_weekday_none_run"] == 0
    assert rep["violation"] is False


def test_history_gap_reports_honest_unavailable_when_file_missing(tmp_path):
    rep = _index_history_gap_report("kospi", tmp_path / "missing.json", min_run=2)
    assert rep["available"] is False
    assert "error" in rep


# ---- C. blank_reason 미설정 ------------------------------------------------


def test_market_context_flags_regime_null_without_blank_reason():
    snapshot = {
        "candidates": {
            "market_context": {
                "blank_reason": None,
                "kospi": {"trend_state": None, "composite_regime": None},
                "kosdaq": {"trend_state": None, "composite_regime": None},
            }
        }
    }
    out = _market_context_blank_reason_violation(snapshot)
    assert out is not None
    assert set(out["null_markets"]) == {"kospi", "kosdaq"}


def test_market_context_no_violation_when_blank_reason_set():
    snapshot = {
        "candidates": {
            "market_context": {
                "blank_reason": "index_history 결손 — regime 라벨 계산 불가",
                "kospi": {"trend_state": None, "composite_regime": None},
                "kosdaq": {"trend_state": None, "composite_regime": None},
            }
        }
    }
    assert _market_context_blank_reason_violation(snapshot) is None


def test_market_context_no_violation_when_regime_fields_populated():
    snapshot = {
        "candidates": {
            "market_context": {
                "blank_reason": None,
                "kospi": {"trend_state": "bull", "composite_regime": "risk_on"},
                "kosdaq": {"trend_state": "bull", "composite_regime": "risk_on"},
            }
        }
    }
    assert _market_context_blank_reason_violation(snapshot) is None


def test_top_section_blank_reason_violation_flags_silent_empty():
    snapshot = {"positions": {"rows": [], "blank_reason": None, "error": None}}
    out = _top_section_blank_reason_violations(snapshot)
    assert [v["section"] for v in out] == ["positions"]


def test_top_section_blank_reason_no_violation_when_reason_set():
    snapshot = {"positions": {"rows": [], "blank_reason": "관리 중 포지션 0건(정상).", "error": None}}
    assert _top_section_blank_reason_violations(snapshot) == []


def test_top_section_blank_reason_no_violation_when_not_empty():
    snapshot = {"positions": {"rows": [{"symbol": "000001"}], "blank_reason": None, "error": None}}
    assert _top_section_blank_reason_violations(snapshot) == []


def test_top_section_blank_reason_skips_section_without_blank_reason_key():
    # blank_reason 키 자체가 없는 섹션(계약 없음)은 이 검출기가 새 계약을 발명하지 않는다.
    snapshot = {"positions": {"rows": []}}
    assert _top_section_blank_reason_violations(snapshot) == []


# ---- D. krx_index_history failures envelope 소비 ---------------------------


def test_krx_failures_section_consumes_failures_envelope(tmp_path):
    _write_json(tmp_path / "data" / "state" / "kospi_index_history.json", {
        "version": 1, "idx_name": "코스피", "bars": {},
        "failures": {"20260721": "exception:TimeoutError", "20260722": "empty_response"},
    })
    _write_json(tmp_path / "data" / "state" / "kosdaq_index_history.json", {
        "version": 1, "idx_name": "코스닥", "bars": {},
    })
    out = _krx_failures_section(tmp_path)
    assert len(out) == 1
    assert out[0]["index"] == "kospi"
    assert out[0]["n_failures"] == 2
    assert out[0]["sample"]["20260721"] == "exception:TimeoutError"


def test_krx_failures_section_empty_when_no_failures_key(tmp_path):
    _write_json(tmp_path / "data" / "state" / "kospi_index_history.json", {"version": 1, "idx_name": "코스피", "bars": {}})
    _write_json(tmp_path / "data" / "state" / "kosdaq_index_history.json", {"version": 1, "idx_name": "코스닥", "bars": {}})
    assert _krx_failures_section(tmp_path) == []


# ---- 통합: ProgressReader.report() 배선 확인 -------------------------------


def test_report_wires_data_health_section_with_reproduced_owner_findings(tmp_path):
    """owner 가 2026-07-21 수동으로 찾은 3건을 합성 데이터로 재현 — 실제 배선(report())까지 확인."""
    root = _write_data_health_repo(tmp_path)

    # 극단값(10일 전 asof)을 써서 실행 시각(wall clock)과 무관하게 항상 위반으로 잡히게 한다.
    ancient = (datetime.now(UTC) - timedelta(days=10)).strftime("%Y-%m-%d")
    snapshot = {
        "watchlist": {
            "rows": [_watchlist_row("000001", price_basis="eod_close", asof=ancient)],
            "blank_reason": None, "error": None,
        },
        "candidates": {
            "market_context": {
                "blank_reason": None,
                "kospi": {"trend_state": None, "composite_regime": None},
                "kosdaq": {"trend_state": None, "composite_regime": None},
            },
            "count": 1, "blank_reason": None, "error": None,
        },
    }
    _write_json(root / "data" / "observe" / "surface_snapshot.json", snapshot)

    trading_days = []
    d = datetime(2026, 7, 6)
    while len(trading_days) < 14:
        if d.weekday() < 5:
            trading_days.append(d.strftime("%Y%m%d"))
        d += timedelta(days=1)
    bars = {day: [100.0, 101.0, 99.0, 100.5] for day in trading_days[:-5]}
    for day in trading_days[-5:]:
        bars[day] = None
    _write_json(root / "data" / "state" / "kosdaq_index_history.json", {
        "version": 1, "idx_name": "코스닥", "bars": bars,
    })
    _write_json(root / "data" / "state" / "kospi_index_history.json", {
        "version": 1, "idx_name": "코스피", "bars": {trading_days[0]: [100.0, 101.0, 99.0, 100.5]},
        "failures": {trading_days[-1]: "exception:TimeoutError"},
    })

    rep = ProgressReader(root).report()
    dh = rep["data_health"]

    # 1) 워치리스트 asof 신선도 위반
    assert any(v["symbol"] == "000001" for v in dh["freshness_violations"])
    # 2) 결손 연속일(5거래일)
    kosdaq_gap = next(g for g in dh["history_gaps"] if g["index"] == "kosdaq")
    assert kosdaq_gap["trailing_weekday_none_run"] == 5
    assert kosdaq_gap["violation"] is True
    # 3) market_context blank_reason 미설정
    assert any(
        v["section"] == "candidates.market_context" for v in dh["blank_reason"]["violations"]
    )
    assert dh["blank_reason"]["sections_with_blank_reason_currently_set"] == []
    # D) failures envelope 소비 배선
    kospi_failures = next(f for f in dh["krx_failures"] if f["index"] == "kospi")
    assert kospi_failures["n_failures"] == 1


def test_data_health_reports_no_violations_on_fresh_synthetic_snapshot(tmp_path):
    """오탐률 확인용 음성 경로 — 전부 신선/설명된 데이터에는 위반 0건."""
    root = _write_data_health_repo(tmp_path)
    now = datetime.now(UTC)
    fresh_live_iso = now.isoformat()
    snapshot = {
        "watchlist": {
            "rows": [_watchlist_row("000001", price_basis="live", asof=fresh_live_iso, stale=False)],
            "blank_reason": None, "error": None,
        },
        "candidates": {
            "market_context": {
                "blank_reason": None,
                "kospi": {"trend_state": "bull", "composite_regime": "risk_on"},
                "kosdaq": {"trend_state": "bull", "composite_regime": "risk_on"},
            },
            "count": 1, "freshness": "fresh", "blank_reason": None, "error": None,
        },
        "positions": {"rows": [{"symbol": "000001"}], "blank_reason": None, "error": None},
    }
    _write_json(root / "data" / "observe" / "surface_snapshot.json", snapshot)
    trading_days = []
    d = datetime(2026, 7, 6)
    while len(trading_days) < 5:
        if d.weekday() < 5:
            trading_days.append(d.strftime("%Y%m%d"))
        d += timedelta(days=1)
    bars = {day: [100.0, 101.0, 99.0, 100.5] for day in trading_days}
    for idx_name in ("kospi", "kosdaq"):
        _write_json(root / "data" / "state" / f"{idx_name}_index_history.json", {
            "version": 1, "idx_name": idx_name, "bars": bars,
        })

    rep = ProgressReader(root).report()
    dh = rep["data_health"]
    assert dh["freshness_violations"] == []
    assert dh["blank_reason"]["violations"] == []
    assert all(not g["violation"] for g in dh["history_gaps"])


def test_history_gap_min_days_env_override(tmp_path, monkeypatch):
    monkeypatch.setenv("DATA_HEALTH_HISTORY_GAP_MIN_DAYS", "1")
    root = _write_data_health_repo(tmp_path)
    trading_days = []
    d = datetime(2026, 7, 6)
    while len(trading_days) < 5:
        if d.weekday() < 5:
            trading_days.append(d.strftime("%Y%m%d"))
        d += timedelta(days=1)
    bars = {day: [100.0, 101.0, 99.0, 100.5] for day in trading_days}
    bars[trading_days[-1]] = None  # 1거래일만 결손 — 기본 임계(2)로는 미검출
    for idx_name in ("kospi", "kosdaq"):
        _write_json(root / "data" / "state" / f"{idx_name}_index_history.json", {
            "version": 1, "idx_name": idx_name, "bars": bars,
        })
    rep = ProgressReader(root).report()
    dh = rep["data_health"]
    assert dh["thresholds"]["history_gap_min_trading_days"] == 1
    assert all(g["violation"] for g in dh["history_gaps"])


def test_data_health_no_writes_performed(tmp_path):
    root = _write_data_health_repo(tmp_path)
    _write_json(root / "data" / "observe" / "surface_snapshot.json", {"watchlist": {"rows": []}})
    before = sorted(str(p) for p in root.rglob("*"))
    ProgressReader(root).report()
    after = sorted(str(p) for p in root.rglob("*"))
    assert before == after
