"""US-1 워커 슬롯(desk-us-facts-bulk → desk-us-core-screen) — 하루 1회 게이트·재개·선행조건.

이 슬롯이 없으면 스크린은 사람이 손으로 돌려야만 나온다(생산자만 만들고 소비 배선을 끊는 실패).
여기서 잠그는 계약 넷.
  ① 같은 KST 날짜 재실행 = no-op(중복 6천 콜 금지).
  ② 자식 프로세스 실패/예산 중단(exit != 0) = **스탬프 없음** → 다음 주기 재개.
  ③ 스크린은 **그날 재무 수집이 완주한 뒤에만** 돈다(절반 수집으로 세운 순위 금지).
  ④ 두 슬롯이 미장 계층 루트(us observe/learning/state)를 producer 와 같은 해석으로 넘긴다.
자식 프로세스는 전부 주입 대역이다 — 네트워크 0.
"""
from __future__ import annotations

import importlib.util
from datetime import UTC, datetime
from pathlib import Path
from types import SimpleNamespace

_KST_NOON = datetime(2026, 8, 23, 3, 0, tzinfo=UTC)  # = 2026-08-23 12:00 KST
_REFRESH_DATE = "2026-08-23"


def _worker_module():
    path = Path(__file__).resolve().parents[2] / "scripts/ops/stock_analysis_worker.py"
    spec = importlib.util.spec_from_file_location("us_core_screen_worker_slot_test", path)
    module = importlib.util.module_from_spec(spec)
    assert spec.loader is not None
    spec.loader.exec_module(module)
    return module


def _wire(worker, monkeypatch, tmp_path, *, returncode: int = 0):
    """워커의 디렉토리 해석과 자식 프로세스를 주입 대역으로 바꾼다(파일 쓰기는 tmp 안에서만)."""
    observe = tmp_path / "observe"
    observe.mkdir(parents=True, exist_ok=True)
    us_state = tmp_path / "us" / "state"
    us_observe = tmp_path / "us" / "observe"
    us_learning = tmp_path / "us" / "learning"
    commands: list[list[str]] = []

    monkeypatch.setattr(
        worker, "worker_dirs", lambda: (tmp_path / "state", observe, tmp_path / "ledger")
    )
    monkeypatch.setattr(
        worker, "_worker_us_roots", lambda: (us_state, us_observe, us_learning)
    )
    monkeypatch.setattr(worker, "_python", lambda: "python")

    def _run(command, **_kwargs):
        commands.append(list(command))
        return SimpleNamespace(returncode=returncode, stdout="", stderr="")

    monkeypatch.setattr(worker, "run_without_console", _run)
    return observe, commands, (us_state, us_observe, us_learning)


def test_facts_slot_stamps_the_day_and_is_a_noop_on_rerun(monkeypatch, tmp_path):
    worker = _worker_module()
    observe, commands, roots = _wire(worker, monkeypatch, tmp_path)

    assert worker._run_us_sec_facts_bulk_once(now=_KST_NOON) is True
    stamp = observe / "us_sec_facts_refresh.json"
    assert stamp.is_file()
    assert len(commands) == 1
    command = commands[0]
    assert command[1:3] == ["-m", "stockbot.markets.us.sources.sec_facts_store"]
    assert "--refresh-date" in command
    assert command[command.index("--refresh-date") + 1] == _REFRESH_DATE
    # 미장 계층 루트를 producer 와 같은 해석으로 넘긴다(경로가 갈리면 스크린이 재무를 못 찾는다).
    assert command[command.index("--observe-dir") + 1] == str(roots[1])
    assert command[command.index("--us-state-dir") + 1] == str(roots[0])

    assert worker._run_us_sec_facts_bulk_once(now=_KST_NOON) is False
    assert len(commands) == 1  # 같은 KST 날짜 = 콜 0


def test_facts_slot_leaves_no_stamp_when_the_sweep_is_incomplete(monkeypatch, tmp_path):
    worker = _worker_module()
    observe, commands, _roots = _wire(worker, monkeypatch, tmp_path, returncode=1)

    assert worker._run_us_sec_facts_bulk_once(now=_KST_NOON) is False
    assert not (observe / "us_sec_facts_refresh.json").exists()
    # 다음 주기가 이어서 수집한다(미완료를 완료로 기록하지 않는다).
    assert worker._run_us_sec_facts_bulk_once(now=_KST_NOON) is False
    assert len(commands) == 2


def test_screen_slot_waits_for_the_same_day_facts_sweep(monkeypatch, tmp_path):
    worker = _worker_module()
    observe, commands, roots = _wire(worker, monkeypatch, tmp_path)

    # 재무 스탬프 없음 → 스크린은 아예 돌지 않는다(절반 수집으로 순위를 세우지 않는다).
    assert worker._run_us_core_screen_once(now=_KST_NOON) is False
    assert commands == []

    assert worker._run_us_sec_facts_bulk_once(now=_KST_NOON) is True
    commands.clear()
    assert worker._run_us_core_screen_once(now=_KST_NOON) is True
    assert (observe / "us_core_screen_refresh.json").is_file()
    command = commands[0]
    assert command[1] == "scripts/run_us_core_screen.py"
    assert command[command.index("--observe-dir") + 1] == str(roots[1])
    assert command[command.index("--learning-dir") + 1] == str(roots[2])
    # 같은 날 재실행 = no-op
    assert worker._run_us_core_screen_once(now=_KST_NOON) is False
    assert len(commands) == 1


def test_screen_slot_leaves_no_stamp_on_failure(monkeypatch, tmp_path):
    worker = _worker_module()
    observe, _commands, _roots = _wire(worker, monkeypatch, tmp_path, returncode=1)
    worker.write_json(
        observe / "us_sec_facts_refresh.json",
        {"schema_version": "us_sec_facts_refresh.v1", "refresh_date": _REFRESH_DATE},
    )
    assert worker._run_us_core_screen_once(now=_KST_NOON) is False
    assert not (observe / "us_core_screen_refresh.json").exists()


def test_worker_main_actually_starts_the_slot():
    """생산자를 만들고 기동 배선을 끊으면 스크린은 영영 안 나온다(§3-O ①) — 소스로 잠근다."""
    import ast

    path = Path(__file__).resolve().parents[2] / "scripts/ops/stock_analysis_worker.py"
    tree = ast.parse(path.read_text(encoding="utf-8"), filename=str(path))
    main_fn = next(
        node for node in tree.body
        if isinstance(node, ast.FunctionDef) and node.name == "main"
    )
    started = {
        node.func.id
        for node in ast.walk(main_fn)
        if isinstance(node, ast.Call) and isinstance(node.func, ast.Name)
    }
    assert "_start_us_core_screen" in started


def test_stale_stamp_from_a_previous_day_does_not_block_today(monkeypatch, tmp_path):
    worker = _worker_module()
    observe, commands, _roots = _wire(worker, monkeypatch, tmp_path)
    worker.write_json(
        observe / "us_sec_facts_refresh.json",
        {"schema_version": "us_sec_facts_refresh.v1", "refresh_date": "2026-08-22"},
    )
    assert worker._run_us_sec_facts_bulk_once(now=_KST_NOON) is True
    assert len(commands) == 1
