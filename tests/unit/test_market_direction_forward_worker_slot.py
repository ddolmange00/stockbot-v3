"""W6-e 워커 정산 슬롯 — 국면 플랜 방향 판정의 forward 정산(네트워크 0 · 주문 0).

정산기·판정 원장·내부지표 원장이 다 있어도 **부르는 곳이 0** 이면 "봇이 시장 방향을 맞혔나"는
영원히 미측정이고, 그 답 없이는 국면 플랜의 가중을 올릴 근거가 생기지 않는다(§3-O). 여기서
잠그는 계약.

  ① 슬롯이 **실제 파일**을 읽어 리포트를 쓴다(스텁 정산기가 아니라 end-to-end — 읽는 키를
     생산자가 실제로 쓰는지 확인).
  ② 같은 KST 날짜 재실행 = no-op(스탬프 게이트).
  ③ 표본 미달은 ``INSUFFICIENT_SAMPLE`` 로 정직하게 남고 그래도 시도는 스탬프된다.
  ④ 예외로 끝나면 스탬프가 없다 → 다음 주기가 재개한다.
  ⑤ 같은 데몬 루프가 다른 두 정산 슬롯과 **독립 try** 로 이 슬롯을 부른다.
  ⑥ 쓰기는 주입된 learning/observe 루트 안에서만 일어난다.
"""
from __future__ import annotations

import contextlib
import importlib.util
import json
from datetime import UTC, datetime
from pathlib import Path

import pytest

_WORKER = Path(__file__).resolve().parents[2] / "scripts/ops/stock_analysis_worker.py"
_KST_NOON = datetime(2026, 2, 20, 3, 0, tzinfo=UTC)     # = 2026-02-20 12:00 KST
_REFRESH_DATE = "2026-02-20"
_SESSIONS = [f"2026-01-{day:02d}" for day in range(1, 29)]


def _worker_module():
    spec = importlib.util.spec_from_file_location("market_direction_slot_test", _WORKER)
    module = importlib.util.module_from_spec(spec)
    assert spec.loader is not None
    spec.loader.exec_module(module)
    return module


def _wire(worker, monkeypatch, tmp_path):
    state = tmp_path / "state"
    observe = tmp_path / "observe"
    learning = tmp_path / "learning"
    for path in (state, observe, learning):
        path.mkdir(parents=True, exist_ok=True)
    monkeypatch.setattr(
        worker, "worker_dirs", lambda: (state, observe, tmp_path / "ledger")
    )
    monkeypatch.setattr(worker, "resolve_learning_dir", lambda _settings: learning)
    monkeypatch.setattr(worker, "_ANALYZE_ENV", tmp_path / "absent" / "trader.env")
    return state, observe, learning


def _seed_inputs(state: Path, learning: Path, *, labels=("bull", "bull", "bear")) -> Path:
    """판정 원장 + 지수 캐시 — 정산기가 실제로 읽는 그 세 파일 중 둘(내부지표는 선택)."""
    from stockbot.markets.kr.market_context.krx_index_history import save_cache
    from stockbot.shared.paths import (
        REGIME_PLAN_JUDGMENT_LOG_FILENAME,
        index_history_cache_path,
        regime_plan_dir,
    )

    cache = {
        session.replace("-", ""): [100.0 + i, 101.0 + i, 99.0 + i, 100.0 + i]
        for i, session in enumerate(_SESSIONS)
    }
    save_cache(index_history_cache_path("KOSPI", state), cache, idx_name="코스피")

    plan_dir = Path(regime_plan_dir(learning))
    plan_dir.mkdir(parents=True, exist_ok=True)
    rows = [
        {
            "judgment_id": f"rj-{_SESSIONS[index]}-{label}",
            "asof_session": _SESSIONS[index],
            "trading_date": _SESSIONS[index],
            "trend_state": label,
            "horizons_sessions": [5],
        }
        for index, label in enumerate(labels)
    ]
    (plan_dir / REGIME_PLAN_JUDGMENT_LOG_FILENAME).write_text(
        "\n".join(json.dumps(row) for row in rows) + "\n", encoding="utf-8"
    )
    return plan_dir


def _report(plan_dir: Path) -> dict:
    from stockbot.learning.measurement.market_direction_forward import (
        MARKET_DIRECTION_FORWARD_FILENAME,
    )

    return json.loads(
        (plan_dir / MARKET_DIRECTION_FORWARD_FILENAME).read_text(encoding="utf-8")
    )


def test_slot_settles_real_files_end_to_end(monkeypatch, tmp_path, capsys):
    worker = _worker_module()
    state, observe, learning = _wire(worker, monkeypatch, tmp_path)
    plan_dir = _seed_inputs(state, learning)

    assert worker._run_market_direction_forward_once(now=_KST_NOON) is True

    report = _report(plan_dir)
    # 판정 3건이 실제로 채점됐다(원장→정산기→리포트 경로가 끊기지 않았다).
    assert len(report["outcomes"]) == 3
    assert {row["judgment_id"] for row in report["outcomes"]} == {
        "rj-2026-01-01-bull", "rj-2026-01-02-bull", "rj-2026-01-03-bear",
    }
    horizon = next(h for h in report["horizons"] if h["horizon_sessions"] == 5)
    # 표본 미달은 정직하게 미달 — 방향 주장 없음.
    assert horizon["status"] == "INSUFFICIENT_SAMPLE"
    assert horizon["independent_windows"] <= horizon["observed_days"]
    assert report["overlap_caveat"]
    assert "market direction forward" in capsys.readouterr().out

    stamp = json.loads(
        (observe / "market_direction_forward_settle.json").read_text(encoding="utf-8")
    )
    assert stamp["schema_version"] == "market_direction_forward_settle.v1"
    assert stamp["refresh_date"] == _REFRESH_DATE
    assert stamp["outcomes"] == 3
    assert stamp["horizon_status"]["5"] == "INSUFFICIENT_SAMPLE"


def test_slot_is_a_noop_on_the_same_kst_day(monkeypatch, tmp_path):
    worker = _worker_module()
    state, _observe, learning = _wire(worker, monkeypatch, tmp_path)
    plan_dir = _seed_inputs(state, learning)

    assert worker._run_market_direction_forward_once(now=_KST_NOON) is True
    first = _report(plan_dir)
    assert worker._run_market_direction_forward_once(now=_KST_NOON) is False
    assert _report(plan_dir) == first          # 재계산조차 하지 않는다


def test_empty_inputs_still_stamp_the_attempt_with_a_reason(monkeypatch, tmp_path):
    """입력이 아예 없어도 '오늘 돌았다'는 남는다 — 사유는 리포트가 든다."""
    worker = _worker_module()
    _state, observe, _learning = _wire(worker, monkeypatch, tmp_path)

    assert worker._run_market_direction_forward_once(now=_KST_NOON) is True
    stamp = json.loads(
        (observe / "market_direction_forward_settle.json").read_text(encoding="utf-8")
    )
    assert stamp["outcomes"] == 0
    assert stamp["blank_reason"]               # 조용한 빈 값 금지
    assert stamp["internals_days"] == 0


def test_a_failed_settle_leaves_no_stamp(monkeypatch, tmp_path):
    worker = _worker_module()
    _state, observe, _learning = _wire(worker, monkeypatch, tmp_path)
    monkeypatch.setattr(
        "stockbot.learning.measurement.market_direction_forward.settle_market_direction_forward",
        lambda **_kwargs: (_ for _ in ()).throw(RuntimeError("index cache unreadable")),
    )
    with pytest.raises(RuntimeError):
        worker._run_market_direction_forward_once(now=_KST_NOON)
    assert not (observe / "market_direction_forward_settle.json").exists()


def test_internals_history_is_paired_into_the_report(monkeypatch, tmp_path):
    """내부지표 일 원장이 있으면 지표별 IC 축이 리포트에 실린다(없으면 0일·주장 없음)."""
    from stockbot.shared.paths import market_internals_history_path
    from stockbot.shared.utils.atomic_json import write_json

    worker = _worker_module()
    state, _observe, learning = _wire(worker, monkeypatch, tmp_path)
    plan_dir = _seed_inputs(state, learning)
    write_json(market_internals_history_path(state), {
        "version": 1,
        "sessions": {
            session.replace("-", ""): {"kospi_above_ma200_pct": 40.0 + index}
            for index, session in enumerate(_SESSIONS[:10])
        },
    })

    worker._run_market_direction_forward_once(now=_KST_NOON)
    report = _report(plan_dir)
    assert report["internals_days"] == 10


def test_the_settle_daemon_calls_this_slot_with_an_isolated_try(monkeypatch, tmp_path, capsys):
    worker = _worker_module()
    _wire(worker, monkeypatch, tmp_path)
    calls: list[str] = []

    def _named(name, *, boom=False, stop=False):
        def _fn(*_a, **_k):
            calls.append(name)
            if boom:
                raise RuntimeError(f"{name} exploded")
            if stop:
                raise KeyboardInterrupt
            return True
        return _fn

    monkeypatch.setattr(worker, "_run_signal_scorecard_settle_once", _named("scorecard"))
    monkeypatch.setattr(
        worker, "_run_candidate_grade_forward_once", _named("grade", boom=True)
    )
    monkeypatch.setattr(
        worker, "_run_market_direction_forward_once", _named("direction", stop=True)
    )
    with contextlib.suppress(KeyboardInterrupt):
        worker._signal_scorecard_settle_loop()

    # 앞 슬롯의 예외가 이 슬롯을 굶기지 않는다.
    assert calls == ["scorecard", "grade", "direction"]
    assert "candidate grade forward settle failed" in capsys.readouterr().err
