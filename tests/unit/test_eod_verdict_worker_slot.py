"""S12-a 분석 워커 EOD verdict 슬롯 — "측정 후 가중" 사다리의 측정 계단 배선 계약.

이 슬롯이 없던 동안 태그 forward edge 산출자(``scripts/run_eod_verdict.py`` →
``tag_edge_report.measure_tag_edges``)는 macOS launchd plist 에만 걸려 있어서 Windows 운영에서
``data/learning/verdict_reports/`` 가 영원히 비었다 = 등록 태그 전부 0 관측 = 가중 0.

여기서 잠그는 계약:
  ① 슬롯 판정 = 평일 ∧ 확정 휴장 아님 ∧ 슬롯 시각(KST) 경과.
  ② 같은 KST 날짜 재실행 = no-op(스탬프 게이트), 다음 날은 다시 돈다(재시작 안전).
  ③ 래퍼가 no-op(휴장·reject 파일 부재 → rc 0)이어도 **시도는 스탬프로** 남는다.
  ④ rc≠0 · 예외는 **스탬프를 남기지 않는다** → 다음 주기가 재개하고, 예외는 데몬 루프의
     try 가 격리해 다른 슬롯을 죽이지 않는다.
  ⑤ 본체 호출은 subprocess 가 아니라 래퍼 ``main()`` **한 벌**(배치 계약 이원화 금지).
  ⑥ env 슬롯 시각은 KRX 마감(15:30 KST) 이전을 거부한다 — 마감 전 실행이 그날 스탬프를 먹으면
     하루치 측정이 통째로 사라진다.

S12-a2 이후 이 슬롯은 EOD 배치 5종 공용 러너(``_run_eod_batch_once``)와 단일 데몬
(``_eod_batches_loop``) 위에서 돈다 — 위 계약은 그대로이고 verdict 진입점 이름
(``_run_eod_verdict_once``)도 유지된다(대시보드가 생산자 근거로 각인). 나머지 4배치의 계약은
``tests/unit/test_eod_batch_worker_slots.py``.
"""
from __future__ import annotations

import ast
import importlib.util
import json
from datetime import UTC, datetime
from pathlib import Path

import pytest

from stockbot.shared.utils.env_loader import Settings

_WORKER = Path(__file__).resolve().parents[2] / "scripts/ops/stock_analysis_worker.py"
# 2026-09-04 = 금요일. 16:00 KST = 07:00 UTC.
_AFTER_SLOT = datetime(2026, 9, 4, 7, 0, tzinfo=UTC)
_BEFORE_SLOT = datetime(2026, 9, 4, 6, 0, tzinfo=UTC)   # 15:00 KST
_SATURDAY = datetime(2026, 9, 5, 7, 0, tzinfo=UTC)      # 2026-09-05 16:00 KST = 토요일
_REFRESH_DATE = "2026-09-04"


def _worker_module():
    spec = importlib.util.spec_from_file_location("eod_verdict_slot_test", _WORKER)
    module = importlib.util.module_from_spec(spec)
    assert spec.loader is not None
    spec.loader.exec_module(module)
    return module


def _wire(worker, monkeypatch, tmp_path, *, rc: int = 0, boom: bool = False):
    """dir 해석·캘린더·래퍼 main 을 주입 대역으로 — 파일 쓰기는 tmp 안에서만 일어난다."""
    observe = tmp_path / "observe"
    observe.mkdir(parents=True, exist_ok=True)
    calls: list[list[str]] = []

    monkeypatch.setattr(
        worker, "worker_dirs", lambda: (tmp_path / "state", observe, tmp_path / "ledger")
    )
    monkeypatch.setattr(worker, "_settings", lambda: Settings({}, source="<test>"))
    monkeypatch.setattr(worker, "_kr_holiday_calendar_or_none", lambda: None)
    # 자격증명 파일 유무로 --kis-env-file 분기가 갈리므로 부재로 고정(무네트워크 계약).
    monkeypatch.setattr(worker, "_ANALYZE_ENV", tmp_path / "absent" / "trade.env")

    def _main(argv):
        calls.append(list(argv))
        if boom:
            raise RuntimeError("archive unusable")
        return rc

    class _FakeModule:
        _MARKET = "KR"
        main = staticmethod(_main)

    monkeypatch.setattr(worker, "_eod_verdict_module", lambda: _FakeModule)
    # 요약은 리포트 파일 passthrough — 대역에서는 산출이 없으므로 전부 None 이 정상이다.
    return observe, calls


def test_slot_runs_after_the_kst_slot_and_stamps_the_day(monkeypatch, tmp_path):
    worker = _worker_module()
    observe, calls = _wire(worker, monkeypatch, tmp_path)

    assert worker._run_eod_verdict_once(now=_AFTER_SLOT) is True
    assert calls == [["--date", _REFRESH_DATE]]  # subprocess 아님 · 인자 재조립 없음

    stamp_path = observe / "eod_verdict_refresh.json"
    stamp = json.loads(stamp_path.read_text(encoding="utf-8"))
    assert stamp["schema_version"] == "eod_verdict_refresh.v1"
    assert stamp["refresh_date"] == _REFRESH_DATE
    # 산출 리포트가 없으면 요약은 0 이 아니라 None(측정 0 과 판독 실패를 섞지 않는다).
    assert stamp["measured_tags"] is None and stamp["significant_tags"] is None
    assert stamp["sample_days"] is None

    # ② 같은 KST 날짜 재실행 = no-op.
    assert worker._run_eod_verdict_once(now=_AFTER_SLOT) is False
    assert len(calls) == 1


def test_before_slot_and_weekend_do_not_run(monkeypatch, tmp_path):
    worker = _worker_module()
    observe, calls = _wire(worker, monkeypatch, tmp_path)

    assert worker._run_eod_verdict_once(now=_BEFORE_SLOT) is False   # 15:00 KST
    assert worker._run_eod_verdict_once(now=_SATURDAY) is False      # 토요일
    assert calls == []
    assert not (observe / "eod_verdict_refresh.json").exists()


def test_confirmed_holiday_closes_the_slot(monkeypatch, tmp_path):
    worker = _worker_module()
    _observe, calls = _wire(worker, monkeypatch, tmp_path)

    class _Closed:
        def is_open_day(self, _yyyymmdd):
            return False

    monkeypatch.setattr(worker, "_kr_holiday_calendar_or_none", lambda: _Closed())
    assert worker._eod_batch_due(worker._EOD_VERDICT_BATCH, now=_AFTER_SLOT) is None
    assert worker._run_eod_verdict_once(now=_AFTER_SLOT) is False
    assert calls == []

    # 캘린더 미가용(None = 모름)은 요일 폴백을 유지한다 — 모름을 휴장으로 날조하지 않는다.
    class _Unknown:
        def is_open_day(self, _yyyymmdd):
            return None

    monkeypatch.setattr(worker, "_kr_holiday_calendar_or_none", lambda: _Unknown())
    assert worker._eod_batch_due(worker._EOD_VERDICT_BATCH, now=_AFTER_SLOT) == _REFRESH_DATE


def test_next_kst_day_runs_again(monkeypatch, tmp_path):
    worker = _worker_module()
    _observe, calls = _wire(worker, monkeypatch, tmp_path)

    assert worker._run_eod_verdict_once(now=_AFTER_SLOT) is True
    monday = datetime(2026, 9, 7, 7, 0, tzinfo=UTC)  # 2026-09-07 16:00 KST (월)
    assert worker._run_eod_verdict_once(now=monday) is True
    assert [c[1] for c in calls] == [_REFRESH_DATE, "2026-09-07"]


def test_nonzero_rc_leaves_no_stamp_so_the_next_cycle_retries(monkeypatch, tmp_path):
    worker = _worker_module()
    observe, calls = _wire(worker, monkeypatch, tmp_path, rc=1)

    assert worker._run_eod_verdict_once(now=_AFTER_SLOT) is False
    assert not (observe / "eod_verdict_refresh.json").exists()
    assert worker._run_eod_verdict_once(now=_AFTER_SLOT) is False
    assert len(calls) == 2


def test_exception_leaves_no_stamp(monkeypatch, tmp_path):
    worker = _worker_module()
    observe, calls = _wire(worker, monkeypatch, tmp_path, boom=True)

    with pytest.raises(RuntimeError):
        worker._run_eod_verdict_once(now=_AFTER_SLOT)
    assert not (observe / "eod_verdict_refresh.json").exists()
    assert len(calls) == 1


def test_summary_reads_the_produced_reports(monkeypatch, tmp_path):
    """④ 결과 요약 = 리포트 passthrough(측정 태그 수·유의 태그 수·표본일수)."""
    worker = _worker_module()
    observe, _calls = _wire(worker, monkeypatch, tmp_path)
    reports = tmp_path / "verdict_reports"
    reports.mkdir()
    (reports / f"KR_tag_verdict_{_REFRESH_DATE}.json").write_text(
        json.dumps({"candidate_dates": 8, "known": 478}), encoding="utf-8"
    )
    (reports / f"KR_edge_{_REFRESH_DATE}.json").write_text(
        json.dumps({"tag_edges": {"n_tags": 89, "n_tags_in_fdr_family": 57, "n_significant": 1}}),
        encoding="utf-8",
    )
    monkeypatch.setattr(worker, "_REPO", tmp_path)
    monkeypatch.setattr(worker, "verdict_reports_dir", lambda: Path("verdict_reports"))

    assert worker._run_eod_verdict_once(now=_AFTER_SLOT) is True
    stamp = json.loads((observe / "eod_verdict_refresh.json").read_text(encoding="utf-8"))
    assert stamp["measured_tags"] == 89
    assert stamp["fdr_family_tags"] == 57
    assert stamp["significant_tags"] == 1
    assert stamp["sample_days"] == 8 and stamp["known_candidates"] == 478
    assert stamp["edge_error"] is None


def test_summary_surfaces_a_failed_edge_section(monkeypatch, tmp_path):
    """edge 스위트는 섹션별 fail-soft — 실패를 '태그 0 개 측정'으로 위장하지 않는다."""
    worker = _worker_module()
    observe, _calls = _wire(worker, monkeypatch, tmp_path)
    reports = tmp_path / "verdict_reports"
    reports.mkdir()
    (reports / f"KR_edge_{_REFRESH_DATE}.json").write_text(
        json.dumps({"tag_edges": {"error": "ValueError('bad fdr')"}}), encoding="utf-8"
    )
    monkeypatch.setattr(worker, "_REPO", tmp_path)
    monkeypatch.setattr(worker, "verdict_reports_dir", lambda: Path("verdict_reports"))

    assert worker._run_eod_verdict_once(now=_AFTER_SLOT) is True
    stamp = json.loads((observe / "eod_verdict_refresh.json").read_text(encoding="utf-8"))
    assert stamp["edge_error"] == "ValueError('bad fdr')"
    assert stamp["measured_tags"] is None


def test_env_slot_override_and_close_floor(monkeypatch, tmp_path):
    worker = _worker_module()
    _wire(worker, monkeypatch, tmp_path)

    def _with(value):
        return worker._eod_batch_slot(
            worker._EOD_VERDICT_BATCH, Settings({"EOD_VERDICT_SLOT_KST": value}, source="<test>")
        )

    assert worker._eod_batch_slot(
        worker._EOD_VERDICT_BATCH, Settings({}, source="<test>")
    ) == (16, 0)  # launchd prior 승계
    assert _with("18:30") == (18, 30)
    # ⑥ 마감(15:30 KST) 전 · 형식 위반 · 시계 범위 밖은 전부 prior 로 되돌린다(침묵 정지 금지).
    assert _with("10:00") == (16, 0)
    assert _with("1600") == (16, 0)
    assert _with("25:00") == (16, 0)
    assert _with("15:30") == (15, 30)  # 마감 정각은 허용(경계 포함)

    with pytest.raises(ValueError):
        worker._parse_eod_slot("09:00", close_floor=True)


def test_daemon_loop_isolates_failures_and_main_starts_the_slot():
    """배선 감사 — 전용 데몬 try 가 예외를 격리하고, main() 이 실제로 슬롯을 띄운다.

    S12-a2 이후 이 슬롯은 EOD 배치 5종을 슬롯 시각 순서로 도는 공용 데몬(``_eod_batches_loop``)
    안에서 실행된다 — 격리 계약은 그 루프가 소유한다.
    """
    tree = ast.parse(_WORKER.read_text(encoding="utf-8"))
    loop = next(
        node for node in ast.walk(tree)
        if isinstance(node, ast.FunctionDef) and node.name == "_eod_batches_loop"
    )
    guarded = [
        call.func.id
        for block in ast.walk(loop) if isinstance(block, ast.Try)
        for call in ast.walk(block)
        if isinstance(call, ast.Call) and isinstance(call.func, ast.Name)
    ]
    assert "_run_eod_batch_once" in guarded

    main_fn = next(
        node for node in ast.walk(tree)
        if isinstance(node, ast.FunctionDef) and node.name == "main"
    )
    started = {
        call.func.id
        for call in ast.walk(main_fn)
        if isinstance(call, ast.Call) and isinstance(call.func, ast.Name)
    }
    assert "_start_eod_batches" in started


def test_slot_calls_the_wrapper_main_not_a_subprocess(monkeypatch, tmp_path):
    """⑤ 배치 계약 1벌 — verdict 배치는 래퍼 ``main()`` in-process 이고 subprocess 를 쓰지 않는다."""
    worker = _worker_module()
    _observe, calls = _wire(worker, monkeypatch, tmp_path)

    batch = worker._EOD_VERDICT_BATCH
    assert batch.script is None and batch.timeout_sec == 0.0   # subprocess 경로 미사용
    assert batch.module_fn is not None
    spawned: list[list[str]] = []
    monkeypatch.setattr(
        worker, "run_without_console",
        lambda argv, **kw: spawned.append(list(argv)),
    )

    assert worker._run_eod_verdict_once(now=_AFTER_SLOT) is True
    assert spawned == []                                       # 자식 프로세스 0
    assert calls == [["--date", _REFRESH_DATE]]                # 래퍼 main() 한 벌


def test_slot_produces_real_reports_from_a_fake_ledger(monkeypatch, tmp_path):
    """본체 함수 호출 계약 — 대역 없이 실제 래퍼 ``main()`` 을 태워 리포트 파일까지 만든다.

    아카이브만 무DB fake(``_FakeMarketQuery``)로 바꾸고 나머지(래퍼 인자 조립·코어 argparse·
    tag/edge 층)는 실코드다. 슬롯이 만든 산출이 ``verdict_reports_dir()`` 에 실제로 떨어지고,
    스탬프 요약이 그 리포트를 읽어오는 것까지 한 경로로 잠근다.
    """
    from datetime import time as _time
    from datetime import timedelta

    from stockbot.learning.measurement.archive_bar_source import ArchiveBarSource
    from stockbot.learning.measurement.reject_tracker import tag_verdict as tag_verdict_module
    from stockbot.learning.measurement.reject_tracker import verdict_runner as verdict_runner_module
    from stockbot.markets.kr.calendar.market_session import KST
    from stockbot.shared.utils.atomic_json import append_jsonl, read_json_or_none, write_json
    from stockbot.strategies.ranking.candidate_ranker import SELECTION_POLICY
    from tests.unit.test_reject_verdict_runner import _FakeMarketQuery, _record

    worker = _worker_module()
    wrapper = worker._eod_verdict_module()          # 실제 scripts/run_eod_verdict.py (대역 주입 전)
    observe, _calls = _wire(worker, monkeypatch, tmp_path)
    monkeypatch.setattr(wrapper, "_REPO", tmp_path)
    monkeypatch.setattr(worker, "_REPO", tmp_path)  # 요약 판독 루트를 같은 곳으로
    monkeypatch.setattr(worker, "_eod_verdict_module", lambda: wrapper)

    # 코호트 날짜는 벽시계에서 파생한다(고정 날짜는 아카이브 as-of 창을 언젠가 벗어난다).
    trade_day = (datetime.now(KST) - timedelta(days=1)).date()
    date_str = trade_day.strftime("%Y-%m-%d")
    yyyymmdd = trade_day.strftime("%Y%m%d")
    premarket = datetime.combine(trade_day, _time(8, 30), tzinfo=KST)

    reject_dir = tmp_path / wrapper.reject_records_dir()
    reject_dir.mkdir(parents=True)
    append_jsonl(
        reject_dir / f"KR_{date_str}.jsonl",
        _record(
            symbol="005930", ref=1000.0, policy=SELECTION_POLICY,
            reject_time=premarket.isoformat(),
        ).to_dict(),
    )
    cand_dir = tmp_path / wrapper.candidates_dir()
    cand_dir.mkdir(parents=True)
    write_json(cand_dir / f"KR_PREMARKET_{date_str}.json", {
        "market": "KR", "scan_mode": "PREMARKET", "trading_date": date_str,
        "created_at_utc": premarket.astimezone(UTC).isoformat(),
        "provenance": {"git_sha": "deadbeef", "market_regime": "NEUTRAL"},
        "candidates": [{"symbol": "035720", "engine_votes": ["POCKET_PIVOT_DETECTED"]}],
    })

    query = _FakeMarketQuery({yyyymmdd: {"KOSPI": {"005930": (1100.0, 950.0, 1050.0)},
                                         "KOSDAQ": {"035720": (220.0, 180.0, 200.0)}}})
    factory = lambda db_path=None, **kw: ArchiveBarSource(query=query)  # noqa: E731
    monkeypatch.setattr(verdict_runner_module, "ArchiveBarSource", factory)
    monkeypatch.setattr(tag_verdict_module, "ArchiveBarSource", factory)

    # 슬롯 판정을 그날 16:00 KST 로 고정(대상 거래일 = trade_day).
    now = datetime.combine(trade_day, _time(16, 0), tzinfo=KST).astimezone(UTC)
    if now.astimezone(KST).weekday() >= 5:
        pytest.skip("파생 코호트 날짜가 주말 — 슬롯 게이트가 정당하게 닫힌다")

    assert worker._run_eod_verdict_once(now=now) is True

    out_dir = tmp_path / wrapper.verdict_reports_dir()
    eod = read_json_or_none(out_dir / f"KR_eod_{date_str}.json")
    edge = read_json_or_none(out_dir / f"KR_edge_{date_str}.json")
    assert eod is not None and eod["total_rejects"] == 1
    assert edge is not None and isinstance(edge["tag_edges"], dict)
    # 등록 태그 전수가 측정 대상으로 들어간다(표본이 얕아 유의 0 인 것은 정직한 결과).
    assert edge["tag_edges"]["n_tags"] > 0

    stamp = json.loads((observe / "eod_verdict_refresh.json").read_text(encoding="utf-8"))
    assert stamp["measured_tags"] == edge["tag_edges"]["n_tags"]
    assert stamp["significant_tags"] == edge["tag_edges"]["n_significant"]
    assert stamp["edge_error"] is None
