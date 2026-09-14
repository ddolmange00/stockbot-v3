"""S9(d) 워커 정산 슬롯 — 하루 1회 게이트·멱등·실패 재개(네트워크 0 · 주문 0).

슬롯이 없으면 정산기는 사람이 손으로 돌려야만 도는 죽은 생산자가 된다(§3-O). 여기서 잠그는 계약.
  ① 같은 KST 날짜 재실행 = no-op(스탬프 게이트).
  ② 정산 결과가 0 건이어도 **시도는 스탬프로 남긴다**(사유는 리포트가 들고 있다).
  ③ 정산이 예외로 끝나면 **스탬프가 없다** → 다음 주기가 재개한다.
  ④ 슬롯이 producer 에 넘기는 루트가 워커의 dir 해석과 같다(경로가 갈리면 데스크가 못 읽는다).
  ⑤ 같은 데몬 루프가 스코어카드 정산과 **독립 try** 로 이 슬롯을 부른다(한쪽 실패가 다른 쪽을
     굶기지 않는다).
"""
from __future__ import annotations

import ast
import importlib.util
import json
from datetime import UTC, datetime
from pathlib import Path
from types import SimpleNamespace

import pytest

_KST_NOON = datetime(2026, 9, 4, 3, 0, tzinfo=UTC)   # = 2026-09-04 12:00 KST
_REFRESH_DATE = "2026-09-04"
_WORKER = Path(__file__).resolve().parents[2] / "scripts/ops/stock_analysis_worker.py"


def _worker_module():
    spec = importlib.util.spec_from_file_location("candidate_grade_forward_slot_test", _WORKER)
    module = importlib.util.module_from_spec(spec)
    assert spec.loader is not None
    spec.loader.exec_module(module)
    return module


def _wire(worker, monkeypatch, tmp_path, *, boom: bool = False):
    """dir 해석과 정산기를 주입 대역으로 — 파일 쓰기는 tmp 안에서만 일어난다."""
    observe = tmp_path / "observe"
    observe.mkdir(parents=True, exist_ok=True)
    learning = tmp_path / "learning"
    calls: list[dict] = []

    monkeypatch.setattr(
        worker, "worker_dirs", lambda: (tmp_path / "state", observe, tmp_path / "ledger")
    )
    monkeypatch.setattr(worker, "resolve_learning_dir", lambda _settings: learning)

    def _settle(**kwargs):
        calls.append(kwargs)
        if boom:
            raise RuntimeError("cache unreadable")
        verdict = SimpleNamespace(
            status="INSUFFICIENT_SAMPLE", observed_months=(), required_observations=12
        )
        report = SimpleNamespace(evaluations=(), verdict=verdict)
        return SimpleNamespace(
            report=report, path=learning / "candidate_grade_forward.json",
            measured_horizons=0, pending_horizons=3, other_markets=(), skipped_markets=())

    monkeypatch.setattr(
        "stockbot.learning.measurement.candidate_grade_forward.settle_candidate_grade_forward",
        _settle,
    )
    return observe, learning, calls


def test_slot_stamps_the_day_and_is_a_noop_on_rerun(monkeypatch, tmp_path):
    worker = _worker_module()
    observe, learning, calls = _wire(worker, monkeypatch, tmp_path)

    assert worker._run_candidate_grade_forward_once(now=_KST_NOON) is True
    stamp_path = observe / "candidate_grade_forward_settle.json"
    assert stamp_path.is_file()
    stamp = json.loads(stamp_path.read_text(encoding="utf-8"))
    assert stamp["refresh_date"] == _REFRESH_DATE
    assert stamp["schema_version"] == "candidate_grade_forward_settle.v1"
    # 정산 0 건이어도 시도는 남는다(사유는 리포트 소관 — 스탬프는 "오늘 돌았다"만 말한다).
    assert stamp["measured_horizons"] == 0 and stamp["pending_horizons"] == 3
    assert stamp["verdict_status"] == "INSUFFICIENT_SAMPLE"

    assert len(calls) == 1
    assert calls[0]["state_dir"] == tmp_path / "state"
    assert calls[0]["observe_dir"] == observe
    assert calls[0]["learning_dir"] == learning

    # 같은 KST 날짜 재실행 = no-op(정산기를 다시 부르지 않는다).
    assert worker._run_candidate_grade_forward_once(now=_KST_NOON) is False
    assert len(calls) == 1


def test_next_kst_day_settles_again(monkeypatch, tmp_path):
    worker = _worker_module()
    _observe, _learning, calls = _wire(worker, monkeypatch, tmp_path)

    assert worker._run_candidate_grade_forward_once(now=_KST_NOON) is True
    tomorrow = datetime(2026, 9, 5, 3, 0, tzinfo=UTC)
    assert worker._run_candidate_grade_forward_once(now=tomorrow) is True
    assert len(calls) == 2


def test_failure_leaves_no_stamp_so_the_next_cycle_retries(monkeypatch, tmp_path):
    worker = _worker_module()
    observe, _learning, calls = _wire(worker, monkeypatch, tmp_path, boom=True)

    with pytest.raises(RuntimeError):
        worker._run_candidate_grade_forward_once(now=_KST_NOON)
    assert not (observe / "candidate_grade_forward_settle.json").exists()
    assert len(calls) == 1


def test_settlement_daemon_calls_the_slot_in_its_own_try():
    """루프 배선 감사 — 스코어카드 정산과 **분리된 try** 안에서 불린다."""
    tree = ast.parse(_WORKER.read_text(encoding="utf-8"))
    loop = next(
        node for node in ast.walk(tree)
        if isinstance(node, ast.FunctionDef) and node.name == "_signal_scorecard_settle_loop"
    )
    guarded = [
        handler_call.func.id
        for block in ast.walk(loop)
        if isinstance(block, ast.Try)
        for handler_call in ast.walk(block)
        if isinstance(handler_call, ast.Call) and isinstance(handler_call.func, ast.Name)
    ]
    assert "_run_candidate_grade_forward_once" in guarded
    assert "_run_signal_scorecard_settle_once" in guarded
    # W6-e 로 시장 방향 forward 정산이 같은 데몬에 얹혔다 — 슬롯 수를 세지 않고 **슬롯마다
    # try 하나**라는 불변식을 센다(정산이 더 늘어도 이 계약은 그대로 유효하다).
    slots = {
        "_run_signal_scorecard_settle_once",
        "_run_candidate_grade_forward_once",
        "_run_market_direction_forward_once",
        "_run_stock_direction_grade_once",   # W6-b 종목 등급 2팔 정산
        "_run_us_stock_direction_grade_once",   # W6-g 미장 자매(ET 게이트)
        "_run_event_window_cohort_once",   # 이벤트 창 코호트(창 안/밖 net R, 가중 0)
    }
    tries = [node for node in ast.walk(loop) if isinstance(node, ast.Try)]
    called_in = [
        {
            call.func.id
            for call in ast.walk(block)
            if isinstance(call, ast.Call) and isinstance(call.func, ast.Name)
        } & slots
        for block in tries
    ]
    assert slots <= set().union(*called_in), "모든 정산 슬롯이 try 안에 있어야 한다"
    assert all(len(names) == 1 for names in called_in), (
        "두 정산을 한 try 에 묶으면 한쪽 실패가 다른 쪽을 굶긴다"
    )
    assert len(tries) == len(slots)
