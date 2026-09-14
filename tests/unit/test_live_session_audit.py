"""실가동 세션 감사 — 원장 판독 → 항목 판정 → 워커 슬롯 → 데스크 카드까지의 회귀 락.

이 모듈이 잠그는 계약:

  ① **항목별 3경로** — 각 감사 항목이 정상/문제/판정 보류를 실제 원장 형상에서 갈라낸다.
     합성 원장은 **생산자 dataclass**(``BandTransitionRecord``·``EntryDenyRecord``·
     ``BarIntegrity``·``parse_candidate_file`` 계약)로 만든다 — 손으로 쓴 JSON 을 읽으면
     생산자 스키마가 바뀌어도 테스트가 옛 형상으로 통과한다.
  ② **미상을 정상으로 강등하지 않는다** — 원장 부재·손상은 PASS 가 아니라 판정 보류이고
     사유 문자열이 함께 나온다(§3-O② 조용한 폴백 금지).
  ③ **워커 슬롯** — 산출 파일을 실제로 쓰고, 같은 세션 재실행은 no-op 이며, 예외로 끝난
     실행은 파일을 남기지 않는다(미완료를 완료로 기록하지 않는다).
  ④ **계층 경계** — 감사 커널은 ``us_trade`` 를 import 하지 않는다(미장 원장은 판독만).
  ⑤ **데스크 카드** — 있음/없음/손상 3경로가 화면 문자열까지 도달한다. 키를 rename 한
     뮤테이션으로 카드가 그 키를 정말 읽는지 확인한다.
"""
from __future__ import annotations

import copy
import importlib.util
import json
import shutil
import subprocess
from datetime import UTC, date, datetime, timedelta
from pathlib import Path
from typing import Any

import pytest

from stockbot.learning.deny_ledger import EntryDenyRecord
from stockbot.learning.measurement.live_session_audit import (
    SESSION_NON_TRADING,
    STATUS_FAIL,
    STATUS_INSUFFICIENT,
    STATUS_PASS,
    audit_kr_session,
    audit_us_session,
)
from stockbot.shared.contracts.bar_integrity import BarIntegrity, BarIntegrityVerdict
from stockbot.shared.paths import live_session_audit_path

_WORKER = Path(__file__).resolve().parents[2] / "scripts/ops/stock_analysis_worker.py"
_HTML = (
    Path(__file__).resolve().parents[2] / "stockbot" / "surface" / "dashboard" / "templates" / "desk.html"
).read_text(encoding="utf-8")

_DATE = "2026-09-07"          # 월요일 · KR 개장일
_US_DATE = "2026-09-08"       # 화요일 · NYSE 개장일
_GEN = "2026-09-07T07:00:00+00:00"
_FAMILY = {
    "liquidity": 0.0, "volume": 0.0, "trend": 0.0, "level": 0.0,
    "event": 0.0, "regime": 0.0, "risk": 0.0, "playbook": 0.0,
}


# --------------------------------------------------------------------------- #
# 합성 원장 (전부 생산자 계약을 통과한 형상)
# --------------------------------------------------------------------------- #
def _roots(tmp_path: Path) -> dict[str, Path]:
    roots = {
        "state": tmp_path / "state",
        "observe": tmp_path / "observe",
        "ledger": tmp_path / "ledger" / "counterfactual",
        "us_state": tmp_path / "us" / "state",
        "us_observe": tmp_path / "us" / "observe",
        "us_ledger": tmp_path / "us" / "ledger" / "counterfactual",
    }
    for path in roots.values():
        path.mkdir(parents=True, exist_ok=True)
    return roots


def _jsonl(path: Path, rows: list[dict[str, Any]]) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(
        "".join(json.dumps(row, ensure_ascii=False) + "\n" for row in rows), encoding="utf-8"
    )


def _band_row(*, at_utc: str, to_state: str, reason: str, scenario_id: str) -> dict[str, Any]:
    """``BandTransitionRecord.to_dict()`` 그대로 — 원장 writer 와 같은 스키마."""
    from stockbot.scenario.scenario_queue import BandTransitionRecord

    return BandTransitionRecord(
        at_utc=at_utc, trading_date=_DATE, scenario_id=scenario_id, symbol="005930",
        playbook="SWING_BREAKOUT", style="SWING", archetype="breakout",
        from_state="WATCH", to_state=to_state, reason=reason, mark=1000.0,
        band_best=1010.0, band_worst=1010.0, entry1=1010.0, entry1_best=1010.0,
        entry2=None, stop=950.0, target=1200.0, zone_lo=None, zone_hi=None,
        invalidation_tokens=("trigger_level_break_intraday",),
        invalidation_fired=("trigger_level_break_intraday",) if reason == "invalidation" else (),
        cooldown_until=None, scan_strategy="SWING_BREAKOUT", entry_strategy="BREAKOUT_WAIT",
        origin="scan", coord_source="scan",
    ).to_dict()


def _deny_row(reason: str, *, stage: str = "entry_gate") -> dict[str, Any]:
    return EntryDenyRecord(
        at_utc=f"{_DATE}T02:00:00+00:00", trading_date=_DATE, symbol="005930",
        source="shadow", action="BLOCK", reason=reason, hard_block=None,
        playbook="SWING_BREAKOUT", situation="BREAKOUT_RETEST", would_trigger=True,
        features={"stage": stage},
    ).to_dict()


def _bar_row(verdict: BarIntegrityVerdict, codes: tuple[str, ...]) -> dict[str, Any]:
    integrity = BarIntegrity(verdict=verdict, codes=codes, expected_bars=10, observed_bars=10)
    return {
        "at_utc": f"{_DATE}T07:00:00+00:00", "market": "KR", "symbol": "005930",
        "interval": "1d", "bar_set_id": "bars_" + "a" * 24, **integrity.to_dict(),
    }


def _candidate_row(*, breakout: bool) -> dict[str, Any]:
    """돌파 셋업 1건. ``breakout=False`` 면 구조 손절을 쓰지 않는 셋업이라 감사 대상 밖이다."""
    row: dict[str, Any] = {
        "symbol": "005930", "rank": 1,
        "context_score": 50.0, "intraday_potential_score": 50.0, "swing_context_score": 50.0,
        "candidate_types": ["SWING_BREAKOUT"], "engine_family_scores": dict(_FAMILY),
        "allowed_playbooks": ["SWING_BREAKOUT"] if breakout else ["SWING_PULLBACK_BUY"],
        "key_levels": {
            "resistance": 1000.0, "prior_high": 990.0, "prior_low": 900.0,
            "support_zone_lo": 940.0, "support_zone_hi": 960.0, "support_zone_count": 2,
        },
        "activation_required": [], "risk_flags": [], "engine_votes": [],
        "style": "SWING", "scenario_entry": 1000.0, "atr_at_scan": 30.0,
    }
    return row


def _candidate_file(rows: list[dict[str, Any]], *, votes: list[str] | None = None) -> dict[str, Any]:
    from stockbot.shared.contracts.candidate_schema import SCHEMA_VERSION

    if votes is not None and rows:
        rows[0]["engine_votes"] = list(votes)
    return {
        "schema_version": SCHEMA_VERSION, "trading_date": _DATE, "market": "KR",
        "scan_mode": "PREMARKET", "created_at_utc": f"{_DATE}T00:00:00+00:00",
        "expires_at": f"{_DATE}T23:00:00+00:00",
        "data_quality": {"status": "OK", "provider": "test", "stale_symbols": []},
        "candidates": rows,
    }


def _availability(observe_ledger: Path, *, start_utc: datetime, count: int, step_sec: int) -> None:
    rows = [
        {
            "at_utc": (start_utc + timedelta(seconds=step_sec * index)).isoformat(),
            "boot_id": "b", "seq": index, "state": "GOOD", "loop": "observe", "pid": 1,
            "monotonic_ns": index, "inputs": {},
        }
        for index in range(count)
    ]
    by_day: dict[str, list[dict[str, Any]]] = {}
    for row in rows:
        key = datetime.fromisoformat(row["at_utc"]).astimezone(UTC).date().isoformat()
        by_day.setdefault(key, []).append(row)
    for key, day_rows in by_day.items():
        _jsonl(observe_ledger / f"availability-{key}.jsonl", day_rows)


def _entry_snapshot_row(**liquidity) -> dict:
    """진입 저널 1행 — 유동성 구획(분모·출처·참여 비율·적용 상한)을 포함한다(L1-3 생산자 계약)."""
    stamp = {
        "avg_daily_turnover_krw": 5.0e9,
        "adv_basis": "official",
        "adv_official_days": 20,
        "adv_proxy_days": 0,
        "participation_pct": 0.06,
        "capped_by": None,
        "max_participation_pct": 1.0,
    }
    stamp.update(liquidity)
    return {
        "event_id": "e0", "event_type": "ENTRY_SNAPSHOT", "trade_id": "t1",
        "ts": f"{_DATE}T00:59:00+00:00",
        "payload": {"feature_snapshot": {"entry_meta": {"liquidity": stamp}}},
    }


def _kr_full_pass(roots: dict[str, Path]) -> None:
    """전 항목이 정상으로 판정되는 세션 원장 한 벌."""
    from stockbot.shared.utils.atomic_json import write_json

    ledger, observe, state = roots["ledger"], roots["observe"], roots["state"]
    _jsonl(
        ledger / f"band_transitions-{_DATE}.jsonl",
        [
            _band_row(at_utc=f"{_DATE}T01:00:00+00:00", to_state="IN_BAND",
                      reason="enter_band", scenario_id="scn_a"),
            _band_row(at_utc=f"{_DATE}T02:00:00+00:00", to_state="ABORTED",
                      reason="price_stop", scenario_id="scn_a"),
        ],
    )
    _jsonl(
        ledger / f"entry_deny-{_DATE}.jsonl",
        [_deny_row("liquidity_too_low"), _deny_row("spread_too_wide")],
    )
    write_json(
        state / "scenario_queue.json",
        {"version": 1, "records": {"scn_a": {"scenario_id": "scn_a", "trading_date": _DATE}}},
    )
    write_json(
        state / "scenario_evaluations" / "auto-1.json",
        {"schema_version": "scenario_evaluation.v1", "scenario_id": "scn_a"},
    )
    _jsonl(
        observe / f"bar_integrity_verdicts-{_DATE}.jsonl",
        [_bar_row(BarIntegrityVerdict.COMPLETE, ())],
    )
    write_json(
        observe / "candidates" / f"KR_PREMARKET_{_DATE}.json",
        _candidate_file([_candidate_row(breakout=True)], votes=["SHORT_COVER_CANDIDATE"]),
    )
    write_json(
        state / "krx_supply_short" / "short_balance" / f"KR_short_balance_{_DATE.replace('-', '')}.json",
        {"published_for": _DATE.replace("-", ""), "rows": []},
    )
    write_json(
        state / "market_internals_history.json",
        {"schema_version": "market_internals_history.v1",
         "sessions": {_DATE: {"KOSPI_above_ma20_pct": 44.9, "KOSDAQ_above_ma20_pct": 34.9}}},
    )
    _availability(
        ledger, start_utc=datetime(2026, 9, 7, 0, 0, tzinfo=UTC), count=80, step_sec=300
    )
    _jsonl(
        ledger / f"trade_events-{_DATE}.jsonl",
        [
            _entry_snapshot_row(),
            {"event_id": "e1", "event_type": "FILL", "trade_id": "t1",
             "ts": f"{_DATE}T01:00:00+00:00",
             "payload": {"fill_model_revision": "kr_l1_counterfactual.v3"}},
            {"event_id": "e2", "event_type": "EXIT", "trade_id": "t1",
             "ts": f"{_DATE}T05:00:00+00:00", "payload": {}},
        ],
    )


def _run_kr(roots: dict[str, Path], *, is_trading_day: bool | None = True):
    return audit_kr_session(
        session_date=_DATE, generated_at_utc=_GEN,
        state_dir=roots["state"], observe_dir=roots["observe"],
        ledger_partition_dir=roots["ledger"], is_trading_day=is_trading_day,
    )


def _item(report, item_id: str):
    for item in report.items:
        if item.id == item_id:
            return item
    raise AssertionError(f"감사 항목 부재: {item_id} (있는 것: {[i.id for i in report.items]})")


# --------------------------------------------------------------------------- #
# ① KR — 원장이 전부 있을 때
# --------------------------------------------------------------------------- #
def test_kr_full_session_passes_every_item(tmp_path) -> None:
    roots = _roots(tmp_path)
    _kr_full_pass(roots)
    report = _run_kr(roots)
    assert report.session_status == "TRADING"
    failed = [(i.id, i.status, i.reason) for i in report.items if i.status != STATUS_PASS]
    assert failed == [], failed
    assert report.summary[STATUS_PASS] == len(report.items)
    payload = report.to_dict()
    assert payload["schema_version"] == "live_session_audit.v1"
    assert {"status", "value", "threshold", "reason", "source_path"} <= set(payload["items"][0])


def test_empty_roots_are_insufficient_not_pass(tmp_path) -> None:
    """②: 원장이 없다는 사실을 '정상'으로 강등하지 않는다 — 전 항목이 판정 보류 또는 문제다."""
    report = _run_kr(_roots(tmp_path))
    assert all(item.status != STATUS_PASS for item in report.items)
    assert all(item.reason for item in report.items)


def test_non_trading_day_records_no_items(tmp_path) -> None:
    report = _run_kr(_roots(tmp_path), is_trading_day=False)
    assert report.session_status == SESSION_NON_TRADING
    assert report.items == ()


def test_calendar_unknown_is_not_folded_into_non_trading(tmp_path) -> None:
    report = _run_kr(_roots(tmp_path), is_trading_day=None)
    assert report.session_status == "CALENDAR_UNKNOWN"
    assert report.items == ()


# --------------------------------------------------------------------------- #
# ② KR 항목별 FAIL 경로
# --------------------------------------------------------------------------- #
def test_premarket_abort_fails_and_names_the_reason(tmp_path) -> None:
    roots = _roots(tmp_path)
    _kr_full_pass(roots)
    _jsonl(
        roots["ledger"] / f"band_transitions-{_DATE}.jsonl",
        [
            _band_row(at_utc=f"{_DATE}T23:10:00+00:00", to_state="ABORTED",
                      reason="invalidation", scenario_id="scn_a"),
        ],
    )
    # 09-07 23:10 UTC = 09-08 08:10 KST. 파티션은 한국 날짜로 라우팅되므로 이 행은 **다음 세션의
    # 개장 전**이고, 시각(08:10)만 비교하는 구현은 이것을 이 세션의 결함으로 오탐한다.
    item = _item(_run_kr(roots), "setup_band_abort_premarket")
    assert item.status == STATUS_PASS
    _jsonl(
        roots["ledger"] / f"band_transitions-{_DATE}.jsonl",
        [
            _band_row(at_utc="2026-09-06T23:10:00+00:00", to_state="ABORTED",
                      reason="invalidation", scenario_id="scn_a"),
        ],
    )
    item = _item(_run_kr(roots), "setup_band_abort_premarket")
    assert item.status == STATUS_FAIL
    assert "invalidation" in item.reason
    assert "개장 전 무효화 1건" in item.value


def test_deny_mix_fails_only_when_one_reason_takes_everything(tmp_path) -> None:
    roots = _roots(tmp_path)
    _kr_full_pass(roots)
    _jsonl(roots["ledger"] / f"entry_deny-{_DATE}.jsonl", [_deny_row("no_approval")] * 9)
    assert _item(_run_kr(roots), "entry_deny_stage_mix").status == STATUS_PASS  # 표본 미달
    _jsonl(roots["ledger"] / f"entry_deny-{_DATE}.jsonl", [_deny_row("no_approval")] * 12)
    item = _item(_run_kr(roots), "entry_deny_stage_mix")
    assert item.status == STATUS_FAIL
    assert "no_approval" in item.reason


def test_queue_join_fails_when_a_live_scenario_has_no_evaluation(tmp_path) -> None:
    roots = _roots(tmp_path)
    _kr_full_pass(roots)
    _jsonl(
        roots["ledger"] / f"band_transitions-{_DATE}.jsonl",
        [
            _band_row(at_utc=f"{_DATE}T01:00:00+00:00", to_state="IN_BAND",
                      reason="enter_band", scenario_id=f"scn_{index}")
            for index in range(5)
        ],
    )
    item = _item(_run_kr(roots), "queue_evaluation_join")
    assert item.status == STATUS_FAIL
    assert "scn_0" in item.reason


def test_bar_integrity_fails_above_the_defect_rate(tmp_path) -> None:
    roots = _roots(tmp_path)
    _kr_full_pass(roots)
    _jsonl(
        roots["observe"] / f"bar_integrity_verdicts-{_DATE}.jsonl",
        [_bar_row(BarIntegrityVerdict.GAPPED, ("SESSION_BARS_MISSING",))] * 3
        + [_bar_row(BarIntegrityVerdict.COMPLETE, ())],
    )
    item = _item(_run_kr(roots), "bar_integrity_hold")
    assert item.status == STATUS_FAIL
    assert "SESSION_BARS_MISSING" in item.reason


def test_structure_stop_reports_the_floor_provenance(tmp_path) -> None:
    from stockbot.shared.utils.atomic_json import write_json

    roots = _roots(tmp_path)
    _kr_full_pass(roots)
    passed = _item(_run_kr(roots), "structure_stop_source")
    assert passed.status == STATUS_PASS
    assert "base_low" in passed.value
    # 지지 존이 없으면 구조가 없다 → 선언값 폴백만 남고 채택 0건 = 문제.
    row = _candidate_row(breakout=True)
    row["key_levels"] = {"resistance": 1000.0, "prior_high": 990.0}
    write_json(
        roots["observe"] / "candidates" / f"KR_PREMARKET_{_DATE}.json",
        _candidate_file([row]),
    )
    failed = _item(_run_kr(roots), "structure_stop_source")
    assert failed.status == STATUS_FAIL
    # 구조 손절을 쓰지 않는 셋업만 있으면 판정 대상이 없다.
    write_json(
        roots["observe"] / "candidates" / f"KR_PREMARKET_{_DATE}.json",
        _candidate_file([_candidate_row(breakout=False)]),
    )
    assert _item(_run_kr(roots), "structure_stop_source").status == STATUS_INSUFFICIENT


def test_short_balance_fails_when_the_ledger_is_stale(tmp_path) -> None:
    roots = _roots(tmp_path)
    _kr_full_pass(roots)
    ledger_dir = roots["state"] / "krx_supply_short" / "short_balance"
    for path in ledger_dir.glob("*.json"):
        path.unlink()
    item = _item(_run_kr(roots), "short_balance_tag")
    assert item.status == STATUS_FAIL
    assert item.reason


def test_breadth_fails_when_the_session_row_is_absent(tmp_path) -> None:
    from stockbot.shared.utils.atomic_json import write_json

    roots = _roots(tmp_path)
    _kr_full_pass(roots)
    write_json(
        roots["state"] / "market_internals_history.json",
        {"schema_version": "market_internals_history.v1", "sessions": {"2026-09-04": {"a_b": 1.0}}},
    )
    item = _item(_run_kr(roots), "breadth_internals")
    assert item.status == STATUS_FAIL


def test_runner_liveness_fails_on_a_mid_session_gap(tmp_path) -> None:
    roots = _roots(tmp_path)
    _kr_full_pass(roots)
    for path in roots["ledger"].glob("availability-*.jsonl"):
        path.unlink()
    # 09:00 KST 직후 2회 뒤 침묵 → 창 끝까지 공백.
    _availability(
        roots["ledger"], start_utc=datetime(2026, 9, 7, 0, 0, tzinfo=UTC), count=2, step_sec=60
    )
    item = _item(_run_kr(roots), "runner_liveness")
    assert item.status == STATUS_FAIL
    assert "최대 공백" in item.value


def test_fill_events_fail_without_a_fill_model_stamp(tmp_path) -> None:
    roots = _roots(tmp_path)
    _kr_full_pass(roots)
    _jsonl(
        roots["ledger"] / f"trade_events-{_DATE}.jsonl",
        [{"event_id": "e1", "event_type": "FILL", "trade_id": "t1",
          "ts": f"{_DATE}T01:00:00+00:00", "payload": {}}],
    )
    item = _item(_run_kr(roots), "fill_exit_events")
    assert item.status == STATUS_FAIL


def test_corrupt_ledger_is_reported_not_swallowed(tmp_path) -> None:
    roots = _roots(tmp_path)
    _kr_full_pass(roots)
    (roots["state"] / "market_internals_history.json").write_bytes(b"\x00" * 64)
    item = _item(_run_kr(roots), "breadth_internals")
    assert item.status == STATUS_INSUFFICIENT
    assert "손상" in item.reason


# --------------------------------------------------------------------------- #
# ③ US
# --------------------------------------------------------------------------- #
def _us_fill_gate_deny_row(reason: str) -> dict[str, Any]:
    """미장 체결 게이트 거절 1건(생산자 SSOT = ``stockbot.learning.us_entry_deny``)."""
    return {
        "schema_version": "entry_deny.v1",
        "event_id": f"us-entry-deny:{reason}",
        "at_utc": f"{_US_DATE}T14:00:00+00:00",
        "trading_date": _US_DATE,
        "symbol": "AAPL",
        "source": "shadow",
        "action": "BLOCK",
        "reason": reason,
        "hard_block": None,
        "playbook": "SWING_PULLBACK_BUY",
        "situation": None,
        "would_trigger": True,
        "features": {
            "market": "US", "stage": "FILL_GATE", "plan_id": "p1",
            "strategy_id": "US-S02_52W_HIGH_PULLBACK", "leg_index": 1,
            "limit_price": 100.0, "observed_price": 99.5, "gate_holds": [],
            "comparison_arm": "LLM_SELECTED", "metric": 0.1, "cap": 0.5,
        },
    }


def _us_pass(roots: dict[str, Path], tmp_path: Path) -> Path:
    from stockbot.shared.utils.atomic_json import write_json

    write_json(
        roots["us_observe"] / "candidates" / f"US_CLOSE_{_US_DATE}.json",
        {"schema_version": "candidate.v1", "trading_date": _US_DATE, "market": "US",
         "candidates": [{"symbol": "AAPL"}]},
    )
    write_json(
        roots["us_state"] / "us_shadow_book.json",
        {"schema_version": "us_shadow_book.v2",
         "pending": [{"plan_id": "p1", "symbol": "AAPL", "trading_date": _US_DATE,
                      "plan_stop_atr_floor": 0.5}],
         "positions": {}, "realized_net_usd_total": 0.0, "consumed_plan_ids": {}},
    )
    write_json(
        roots["us_ledger"] / "us_core_status.json",
        {"schema": "us_core_status.v1", "trading_date": _US_DATE, "status": "NO_ACTION",
         "fills": [], "holdings": {}, "alert": None},
    )
    write_json(
        roots["us_state"] / "us_breadth_daily.json",
        {"version": 1, "market": "US",
         "sessions": {_US_DATE.replace("-", ""): {"session": _US_DATE, "panel_source": "ledger"}}},
    )
    # 체결 게이트 발동은 이제 **durable 원장**에 남는다(구 구현은 러너 stdout 줄을 셌다 —
    # 그 로그는 회전하면 사라져 증거가 없어졌다). stage 가 갈래를 가른다.
    _jsonl(
        roots["us_ledger"] / f"entry_deny-{_US_DATE}.jsonl",
        [
            _deny_row("entry_hold"),
            _us_fill_gate_deny_row("fill_rejected_stop_atr_floor"),
        ],
    )
    _availability(
        roots["ledger"], start_utc=datetime(2026, 9, 8, 13, 0, tzinfo=UTC), count=100, step_sec=300
    )
    log = tmp_path / "trade_runner.log"
    log.write_text(
        f"[us-shadow] {_US_DATE} phase=regular registered=1 rejects=['AAPL leg1 "
        "fill_rejected_stop_atr_floor stop_atr=0.100 floor=0.500'] net_total=$0.00\n",
        encoding="utf-8",
    )
    return log


def _run_us(roots: dict[str, Path], log: Path | None, *, is_trading_day: bool | None = True):
    return audit_us_session(
        session_date=_US_DATE, generated_at_utc=_GEN,
        us_state_dir=roots["us_state"], us_observe_dir=roots["us_observe"],
        us_ledger_partition_dir=roots["us_ledger"],
        kr_ledger_partition_dir=roots["ledger"], kr_observe_dir=roots["observe"],
        runner_log_path=log, is_trading_day=is_trading_day,
    )


def test_us_full_session_passes_every_item(tmp_path) -> None:
    roots = _roots(tmp_path)
    log = _us_pass(roots, tmp_path)
    report = _run_us(roots, log)
    failed = [(i.id, i.status, i.reason) for i in report.items if i.status != STATUS_PASS]
    assert failed == [], failed
    assert "세션 발동 1건" in _item(report, "us_fill_atr_gate").value


def test_us_fill_gate_count_comes_from_the_durable_ledger_not_the_runner_log(tmp_path) -> None:
    """로그 줄이 몇 개든 원장이 있으면 원장이 권위다(같은 사건을 두 출처로 합산하지 않는다)."""
    roots = _roots(tmp_path)
    log = _us_pass(roots, tmp_path)
    log.write_text(
        log.read_text(encoding="utf-8") * 4, encoding="utf-8",   # 로그만 4배로 부풀린다
    )
    item = _item(_run_us(roots, log), "us_fill_atr_gate")
    assert "세션 발동 1건" in item.value
    assert str(roots["us_ledger"]) in item.source_path


def test_us_fill_gate_falls_back_to_the_runner_log_only_for_pre_wiring_sessions(
    tmp_path,
) -> None:
    """원장 파티션 자체가 없는 옛 세션은 러너 로그가 유일한 증거다 — 그때만 폴백한다."""
    roots = _roots(tmp_path)
    log = _us_pass(roots, tmp_path)
    (roots["us_ledger"] / f"entry_deny-{_US_DATE}.jsonl").unlink()
    item = _item(_run_us(roots, log), "us_fill_atr_gate")
    assert "세션 발동 1건" in item.value and str(log) in item.source_path


def test_us_plan_registration_fails_when_candidates_never_became_plans(tmp_path) -> None:
    from stockbot.shared.utils.atomic_json import write_json

    roots = _roots(tmp_path)
    log = _us_pass(roots, tmp_path)
    write_json(
        roots["us_state"] / "us_shadow_book.json",
        {"schema_version": "us_shadow_book.v2", "pending": [], "positions": {},
         "realized_net_usd_total": 0.0, "consumed_plan_ids": {}},
    )
    item = _item(_run_us(roots, log), "us_plan_registration")
    assert item.status == STATUS_FAIL


def test_us_atr_gate_fails_when_no_plan_carries_the_floor(tmp_path) -> None:
    from stockbot.shared.utils.atomic_json import write_json

    roots = _roots(tmp_path)
    log = _us_pass(roots, tmp_path)
    write_json(
        roots["us_state"] / "us_shadow_book.json",
        {"schema_version": "us_shadow_book.v2",
         "pending": [{"plan_id": "p1", "symbol": "AAPL", "trading_date": _US_DATE,
                      "plan_stop_atr_floor": 0.0}],
         "positions": {}, "realized_net_usd_total": 0.0, "consumed_plan_ids": {}},
    )
    item = _item(_run_us(roots, log), "us_fill_atr_gate")
    assert item.status == STATUS_FAIL


def test_us_core_and_breadth_fail_on_a_different_session(tmp_path) -> None:
    from stockbot.shared.utils.atomic_json import write_json

    roots = _roots(tmp_path)
    log = _us_pass(roots, tmp_path)
    write_json(
        roots["us_ledger"] / "us_core_status.json",
        {"schema": "us_core_status.v1", "trading_date": "2026-09-04", "status": "NO_ACTION",
         "fills": [], "holdings": {}, "alert": None},
    )
    write_json(
        roots["us_state"] / "us_breadth_daily.json",
        {"version": 1, "market": "US", "sessions": {"20260904": {"panel_source": "ledger"}}},
    )
    report = _run_us(roots, log)
    assert _item(report, "us_core_rebalance").status == STATUS_FAIL
    assert _item(report, "us_breadth_provenance").status == STATUS_FAIL


def test_us_regular_exposure_fails_without_heartbeat(tmp_path) -> None:
    roots = _roots(tmp_path)
    log = _us_pass(roots, tmp_path)
    for path in roots["ledger"].glob("availability-*.jsonl"):
        path.unlink()
    item = _item(_run_us(roots, log), "us_runner_regular_exposure")
    assert item.status == STATUS_FAIL
    assert "심박 0건" in item.value


def test_us_missing_runner_log_does_not_crash(tmp_path) -> None:
    roots = _roots(tmp_path)
    _us_pass(roots, tmp_path)
    report = _run_us(roots, tmp_path / "absent.log")
    assert _item(report, "us_fill_atr_gate").status == STATUS_PASS


# --------------------------------------------------------------------------- #
# ④ 계층 경계
# --------------------------------------------------------------------------- #
def test_audit_kernel_does_not_import_us_trade() -> None:
    """주석의 언급이 아니라 **실제 import 문**을 본다(문자열 grep 은 docstring 에 걸린다)."""
    import ast

    source = (
        Path(__file__).resolve().parents[2]
        / "stockbot" / "learning" / "measurement" / "live_session_audit.py"
    ).read_text(encoding="utf-8")
    modules: list[str] = []
    for node in ast.walk(ast.parse(source)):
        if isinstance(node, ast.Import):
            modules.extend(alias.name for alias in node.names)
        elif isinstance(node, ast.ImportFrom) and node.module:
            modules.append(node.module)
    offending = [m for m in modules if m == "us_trade" or m.startswith("us_trade.")]
    assert offending == [], offending


# --------------------------------------------------------------------------- #
# ⑤ 워커 슬롯
# --------------------------------------------------------------------------- #
def _worker_module():
    spec = importlib.util.spec_from_file_location("live_audit_slot_test", _WORKER)
    module = importlib.util.module_from_spec(spec)
    assert spec.loader is not None
    spec.loader.exec_module(module)
    return module


def _wire_worker(worker, monkeypatch, roots: dict[str, Path]) -> None:
    monkeypatch.setattr(
        worker, "worker_dirs",
        lambda: (roots["state"], roots["observe"], roots["ledger"].parent),
    )
    monkeypatch.setattr(
        worker, "_worker_us_roots",
        lambda: (roots["us_state"], roots["us_observe"], roots["us_state"].parent / "learning"),
    )
    monkeypatch.setattr(
        worker, "worker_us_dirs",
        lambda: (roots["us_state"], roots["observe"], roots["us_ledger"].parent),
    )


def test_worker_slot_writes_both_markets_and_is_idempotent(tmp_path, monkeypatch) -> None:
    roots = _roots(tmp_path)
    _kr_full_pass(roots)
    worker = _worker_module()
    _wire_worker(worker, monkeypatch, roots)
    now = datetime(2026, 9, 7, 7, 0, tzinfo=UTC)  # 16:00 KST 월 · 03:00 ET 월
    assert worker._run_live_session_audit_once(now=now) is True
    kr_path = live_session_audit_path(roots["observe"], "KR", _DATE)
    assert kr_path.is_file()
    payload = json.loads(kr_path.read_text(encoding="utf-8"))
    assert payload["market"] == "KR" and payload["session_date"] == _DATE
    assert payload["summary"][STATUS_PASS] == len(payload["items"])
    # 같은 세션 재실행은 아무것도 쓰지 않는다.
    assert worker._run_live_session_audit_once(now=now) is False


def test_worker_slot_leaves_no_file_when_the_audit_raises(tmp_path, monkeypatch) -> None:
    roots = _roots(tmp_path)
    worker = _worker_module()
    _wire_worker(worker, monkeypatch, roots)
    import stockbot.learning.measurement.live_session_audit as kernel

    def _boom(**_kwargs):
        raise RuntimeError("kernel down")

    monkeypatch.setattr(kernel, "audit_kr_session", _boom)
    with pytest.raises(RuntimeError):
        worker._run_live_session_audit_once(now=datetime(2026, 9, 7, 7, 0, tzinfo=UTC))
    assert not live_session_audit_path(roots["observe"], "KR", _DATE).exists()
    assert not live_session_audit_path(roots["observe"], "US", "2026-09-06").exists()


def test_worker_slot_records_a_holiday_as_non_trading(tmp_path, monkeypatch) -> None:
    roots = _roots(tmp_path)
    worker = _worker_module()
    _wire_worker(worker, monkeypatch, roots)
    # 2026-09-05 는 토요일 — KR/US 둘 다 휴장.
    worker._run_live_session_audit_once(now=datetime(2026, 9, 5, 7, 0, tzinfo=UTC))
    payload = json.loads(
        live_session_audit_path(roots["observe"], "KR", "2026-09-05").read_text(encoding="utf-8")
    )
    assert payload["session_status"] == SESSION_NON_TRADING
    assert payload["items"] == []


def test_eod_daemon_calls_the_slot_in_its_own_try() -> None:
    source = _WORKER.read_text(encoding="utf-8")
    loop = source[source.index("def _eod_batches_loop("):]
    loop = loop[: loop.index("\ndef ", 1)]
    assert "_run_live_session_audit_once()" in loop
    assert loop.count("try:") >= 2


# --------------------------------------------------------------------------- #
# ⑥ 대시보드 라우트
# --------------------------------------------------------------------------- #
def _client(tmp_path, roots):
    from fastapi.testclient import TestClient

    from stockbot.surface.dashboard.app import create_app

    return TestClient(
        create_app(
            roots["state"], roots["ledger"].parent,
            surface_snapshot_path=roots["observe"] / "surface_snapshot.json",
            observe_dir=roots["observe"],
        )
    )


def test_route_serves_recent_sessions_newest_first(tmp_path, monkeypatch) -> None:
    roots = _roots(tmp_path)
    _kr_full_pass(roots)
    worker = _worker_module()
    _wire_worker(worker, monkeypatch, roots)
    worker._run_live_session_audit_once(now=datetime(2026, 9, 7, 7, 0, tzinfo=UTC))
    body = _client(tmp_path, roots).get("/api/live_session_audit?market=KR").json()
    assert body["market"] == "KR"
    assert body["sessions"][0]["session_date"] == _DATE
    assert body["blank_reason"] is None


def test_route_is_honest_about_missing_and_corrupt_records(tmp_path) -> None:
    roots = _roots(tmp_path)
    client = _client(tmp_path, roots)
    empty = client.get("/api/live_session_audit?market=US").json()
    assert empty["sessions"] == [] and "아직 감사한 세션이 없습니다" in empty["blank_reason"]
    path = live_session_audit_path(roots["observe"], "US", _US_DATE)
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(b"\x00" * 32)
    corrupt = client.get("/api/live_session_audit?market=US").json()
    assert corrupt["sessions"] == [] and "손상" in corrupt["blank_reason"]
    assert client.get("/api/live_session_audit?market=CRYPTO").status_code == 400


# --------------------------------------------------------------------------- #
# ⑦ 데스크 카드 (node 런타임)
# --------------------------------------------------------------------------- #
def _fn(name: str) -> str:
    start = _HTML.index(f"\nfunction {name}(")
    return _HTML[start : _HTML.index("\nfunction ", start + 1)]


def _var(name: str) -> str:
    start = _HTML.index(f"\nvar {name}=")
    return _HTML[start + 1 : _HTML.index("\n", start + 1)] + "\n"


_STUBS = r"""
function esc(v){return String(v==null?'':v).replace(/[&<>"']/g,function(c){
  return {'&':'&amp;','<':'&lt;','>':'&gt;','"':'&quot;',"'":'&#39;'}[c];});}
function fmtNum(v){if(v==null||v==='')return '—';var n=Number(v);return isFinite(n)?String(n):'—';}
function blankBlock(sec,title){
  var reason=(sec&&sec.blank_reason)||(sec&&sec.error)||'해당 데이터가 스냅샷에 없습니다.';
  return '<div class="blank">'+esc(title||'데이터 없음')+'|'+esc(reason)+'</div>';}
function cardT(tier,title,asof,body){return '<div class="card">'+esc(title)+'|'+esc(asof)+'|'+body+'</div>';}
function marketTabs(view,meta){return '<div class="subtabs">'+Object.keys(meta||{}).join(',')+'</div>';}
function tabPanel(group,key,panelId,body){return '<div id="'+panelId+'">'+body+'</div>';}
function viewMarket(){return _TEST_MARKET;}
var curView='system', SNAP=null;
function renderSystem(){}
"""


def _render(tmp_path: Path, payload: Any, *, market: str = "KR") -> str:
    node = shutil.which("node")
    if node is None:
        pytest.skip("node 부재 — 데스크 카드 런타임 검증 미실행")
    source = tmp_path / "audit_card.js"
    source.write_text(
        f"var _TEST_MARKET={json.dumps(market)};\n"
        + _STUBS
        + _var("LSA_STATUS_KO")
        + _var("LSA_STATUS_TONE")
        + "var _LSAUDIT={}, _lsaBusy={};\n"
        + "function loadLiveSessionAudit(){return Promise.resolve();}\n"
        + _fn("lsaBadge")
        + _fn("lsaSessionNote")
        + _fn("liveSessionAuditCard")
        + f"\n_LSAUDIT[{json.dumps(market)}]={json.dumps(payload, ensure_ascii=False)};\n"
        + "process.stdout.write(liveSessionAuditCard());",
        encoding="utf-8",
    )
    proc = subprocess.run([node, str(source)], capture_output=True, text=True, encoding="utf-8")
    assert proc.returncode == 0, f"카드 런타임 실패:\n{proc.stderr}"
    return proc.stdout


def _card_payload(tmp_path, monkeypatch) -> dict:
    roots = _roots(tmp_path / "roots")
    _kr_full_pass(roots)
    worker = _worker_module()
    _wire_worker(worker, monkeypatch, roots)
    worker._run_live_session_audit_once(now=datetime(2026, 9, 7, 7, 0, tzinfo=UTC))
    report = json.loads(
        live_session_audit_path(roots["observe"], "KR", _DATE).read_text(encoding="utf-8")
    )
    return {"market": "KR", "sessions": [report], "blank_reason": None}


def test_card_renders_the_real_producer_payload(tmp_path, monkeypatch) -> None:
    payload = _card_payload(tmp_path, monkeypatch)
    html = _render(tmp_path, payload)
    assert "실가동 세션 감사" in html
    assert _DATE in html
    assert "정상" in html
    # 항목 제목·수치·사유가 전부 화면 문자열까지 도달한다.
    first = payload["sessions"][0]["items"][0]
    assert first["title"] in html
    assert first["value"] in html
    assert first["threshold"] in html


def test_card_reads_items_and_status_not_some_other_key(tmp_path, monkeypatch) -> None:
    """뮤테이션 2건: 카드가 ``items``·``status`` 를 정말 읽는다(다른 키에서 줍지 않는다)."""
    payload = _card_payload(tmp_path, monkeypatch)
    first_title = payload["sessions"][0]["items"][0]["title"]

    renamed_items = copy.deepcopy(payload)
    renamed_items["sessions"][0]["rows"] = renamed_items["sessions"][0].pop("items")
    assert first_title not in _render(tmp_path, renamed_items)

    renamed_status = copy.deepcopy(payload)
    for item in renamed_status["sessions"][0]["items"]:
        item["verdict"] = item.pop("status")
    html = _render(tmp_path, renamed_status)
    assert "미상" in html and ">정상<" not in html


def test_card_says_why_when_there_is_nothing_and_when_it_is_broken(tmp_path) -> None:
    empty = _render(tmp_path, {"market": "KR", "sessions": [],
                               "blank_reason": "아직 감사한 세션이 없습니다."})
    assert "아직 감사한 세션이 없습니다." in empty
    broken = _render(tmp_path, {"market": "KR", "error": "boom"})
    assert "세션 감사 조회 실패" in broken


def test_card_states_a_holiday_instead_of_an_empty_table(tmp_path) -> None:
    html = _render(tmp_path, {
        "market": "KR",
        "sessions": [{"market": "KR", "session_date": "2026-09-05",
                      "session_status": SESSION_NON_TRADING, "summary": {}, "items": []}],
        "blank_reason": None,
    })
    assert "장이 열리지 않아" in html


def test_system_screen_places_the_card_after_the_alerts(tmp_path) -> None:
    body = _fn("renderSystem")
    assert "liveSessionAuditCard()" in body
    assert body.index("alertsCard()") < body.index("liveSessionAuditCard()")
    assert body.index("liveSessionAuditCard()") < body.index("opsProcessCard()")


def test_card_text_carries_no_operator_identifiers() -> None:
    """사용자 문장 규약 — 카드가 내는 문장에 함수명·경로·env 플래그가 없다."""
    card = _fn("liveSessionAuditCard") + _fn("lsaSessionNote") + _fn("lsaBadge")
    for token in ("_run_", ".py", "data/observe", "ENABLED", "jsonl"):
        assert token not in card, token


def test_audit_reasons_carry_no_operator_identifiers(tmp_path) -> None:
    roots = _roots(tmp_path)
    _kr_full_pass(roots)
    for item in _run_kr(roots).items:
        for token in ("_run_", ".py", ".jsonl", "ENABLED", "()"):
            assert token not in item.reason, (item.id, item.reason)


def test_previous_us_session_walks_back_over_the_weekend() -> None:
    from stockbot.learning.measurement.live_session_audit import previous_us_session
    from stockbot.markets.us.calendar.us_calendar import UsTradingCalendar

    assert previous_us_session(date(2026, 9, 7), calendar=UsTradingCalendar()) == date(2026, 9, 4)


# --------------------------------------------------------------------------- #
# 주문 크기 유동성 상한(L1-3 소비자)
# --------------------------------------------------------------------------- #
def test_participation_cap_item_reads_the_entry_liquidity_stamp(tmp_path) -> None:
    roots = _roots(tmp_path)
    _kr_full_pass(roots)
    item = _item(_run_kr(roots), "participation_cap_applied")
    assert item.status == STATUS_PASS
    assert "진입 1건" in item.value and "근거 기록 1건" in item.value
    assert "공식 체결대금" in item.value          # 분모 출처가 사람 문장으로 보인다


def test_participation_cap_item_fails_when_the_stamp_is_missing(tmp_path) -> None:
    """뮤테이션 잠금: 진입 경로가 스탬프를 끊으면 이 항목이 red 여야 한다(조용한 통과 금지)."""
    roots = _roots(tmp_path)
    _kr_full_pass(roots)
    _jsonl(
        roots["ledger"] / f"trade_events-{_DATE}.jsonl",
        [
            {"event_id": "e0", "event_type": "ENTRY_SNAPSHOT", "trade_id": "t1",
             "ts": f"{_DATE}T00:59:00+00:00", "payload": {"feature_snapshot": {}}},
            {"event_id": "e1", "event_type": "FILL", "trade_id": "t1",
             "ts": f"{_DATE}T01:00:00+00:00",
             "payload": {"fill_model_revision": "kr_l1_counterfactual.v3"}},
        ],
    )
    item = _item(_run_kr(roots), "participation_cap_applied")
    assert item.status == STATUS_FAIL
    assert "근거 기록 0건" in item.value


def test_participation_cap_item_fails_when_no_entry_could_measure_the_denominator(tmp_path) -> None:
    roots = _roots(tmp_path)
    _kr_full_pass(roots)
    _jsonl(
        roots["ledger"] / f"trade_events-{_DATE}.jsonl",
        [_entry_snapshot_row(
            avg_daily_turnover_krw=None, adv_basis="unavailable", participation_pct=None,
        )],
    )
    item = _item(_run_kr(roots), "participation_cap_applied")
    assert item.status == STATUS_FAIL
    assert "비율 미측정 1건" in item.value and "분모 없음" in item.value


def test_participation_cap_item_counts_the_sessions_where_the_cap_bound(tmp_path) -> None:
    roots = _roots(tmp_path)
    _kr_full_pass(roots)
    _jsonl(
        roots["ledger"] / f"trade_events-{_DATE}.jsonl",
        [
            _entry_snapshot_row(capped_by="participation", participation_pct=1.0),
            _entry_snapshot_row(capped_by="max_position+participation", participation_pct=0.9,
                                adv_basis="mixed"),
            _entry_snapshot_row(capped_by="max_position", participation_pct=0.2),
        ],
    )
    item = _item(_run_kr(roots), "participation_cap_applied")
    assert item.status == STATUS_PASS
    assert "진입 3건" in item.value and "상한 적용 2건" in item.value
    assert "공식+근사 혼합" in item.value


def test_participation_cap_item_is_insufficient_without_entries(tmp_path) -> None:
    roots = _roots(tmp_path)
    _kr_full_pass(roots)
    _jsonl(
        roots["ledger"] / f"trade_events-{_DATE}.jsonl",
        [{"event_id": "e1", "event_type": "FILL", "trade_id": "t1",
          "ts": f"{_DATE}T01:00:00+00:00",
          "payload": {"fill_model_revision": "kr_l1_counterfactual.v3"}}],
    )
    item = _item(_run_kr(roots), "participation_cap_applied")
    assert item.status == STATUS_INSUFFICIENT and "진입 0건" in item.value
