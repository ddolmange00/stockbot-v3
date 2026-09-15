"""S12-a2 분석 워커 EOD 배치 슬롯(cohort·review·digest·improvement·완결성) 배선 계약.

S12-a 가 verdict 를 워커 슬롯으로 옮긴 뒤에도 같은 클래스의 배치 4종은 여전히 macOS launchd
plist(``scripts/launchd/*.plist``)에만 걸려 있어 Windows 운영에서 **한 번도 돌지 않았다** —
그래서 ``/api/cohort`` 는 영구 offline, ``/api/improvement`` 는 기록 0, 장마감 회고·다이제스트는
산출 자체가 없었다.

여기서 잠그는 계약:
  ① 슬롯 판정 = 평일 ∧ 확정 휴장 아님 ∧ 슬롯 시각(KST) 경과 — 시각 prior 는 plist 승계.
  ② 마감(15:30 KST) floor 는 마감 후 측정 배치에만 적용한다. cohort 는 누적 원장 집계라
     launchd 가 일부러 오프타임(03:00)에 뒀고 그 배치만 floor 밖이다.
  ③ 선행 산출이 없으면 **사유를 남기고 다음 주기** — 스탬프를 먹지 않는다
     (cohort ← trade_events 원장 · review ← 그날 verdict 슬롯 · improvement ← PREMARKET 후보).
  ④ 같은 KST 날짜 재실행 = no-op(스탬프 멱등) · rc≠0 · timeout · 예외는 스탬프 없이 재시도.
  ⑤ improvement 만 자식 프로세스다 — 그 래퍼의 실행 상한이 프로세스 전역 수단
     (``_thread.interrupt_main`` · ``socket.setdefaulttimeout`` · requests 몽키패치)이라
     in-process 로 부르면 워커 메인 스레드와 다른 슬롯의 HTTP 를 인질로 잡는다.
  ⑥ 산출 경로는 데스크가 읽는 것과 **같은 해석**(worker_dirs)으로 넘긴다 — 리포트가 리더가
     보지 않는 자리에 떨어지면 배선이 아니다.
  ⑦ DAT-0 완결성 리포트는 **시장별 2배치**다(KR 16:50 · US 22:00). 두 시장은 데이터 루트가
     달라(`data/observe` vs `data/us/observe`) 한 배치로 합치면 US 전 축이 거짓 결손으로 난다.
     US 슬롯이 21:00~21:45 US 프리마켓 스캔 **뒤**인 이유도 같다(그 산출을 읽어야 한다).
"""
from __future__ import annotations

import ast
import importlib.util
import json
import subprocess
from datetime import UTC, datetime
from pathlib import Path

import pytest

from stockbot.shared.utils.env_loader import Settings

_WORKER = Path(__file__).resolve().parents[2] / "scripts/ops/stock_analysis_worker.py"
_DATE = "2026-09-04"                                     # 금요일
_AFTER_1640 = datetime(2026, 9, 4, 7, 45, tzinfo=UTC)    # 16:45 KST — 전 슬롯 경과
_AFTER_0300 = datetime(2026, 9, 3, 18, 30, tzinfo=UTC)   # 2026-09-04 03:30 KST
_BEFORE_0300 = datetime(2026, 9, 3, 17, 30, tzinfo=UTC)  # 2026-09-04 02:30 KST
_SATURDAY = datetime(2026, 9, 5, 7, 45, tzinfo=UTC)      # 2026-09-05 16:45 KST
_AFTER_2200 = datetime(2026, 9, 4, 13, 30, tzinfo=UTC)   # 2026-09-04 22:30 KST


def _worker_module():
    spec = importlib.util.spec_from_file_location("eod_batch_slots_test", _WORKER)
    module = importlib.util.module_from_spec(spec)
    assert spec.loader is not None
    spec.loader.exec_module(module)
    return module


def _wire(worker, monkeypatch, tmp_path):
    """dir 해석·캘린더·래퍼 모듈을 대역으로 — 쓰기는 전부 tmp 안에서만 일어난다."""
    state = tmp_path / "state"
    observe = tmp_path / "observe"
    ledger = tmp_path / "ledger"
    for path in (state, observe, ledger):
        path.mkdir(parents=True, exist_ok=True)
    monkeypatch.setattr(worker, "worker_dirs", lambda: (state, observe, ledger))
    monkeypatch.setattr(worker, "_settings", lambda: Settings({}, source="<test>"))
    monkeypatch.setattr(worker, "_kr_holiday_calendar_or_none", lambda: None)
    monkeypatch.setattr(worker, "_ANALYZE_ENV", tmp_path / "absent" / "trader.env")
    monkeypatch.setattr(worker, "_REPO", tmp_path)
    return state, observe, ledger


def _fake_wrapper(worker, monkeypatch, module_attr: str, *, rc: int = 0):
    calls: list[list[str]] = []

    def _main(argv):
        calls.append(list(argv))
        return rc

    class _FakeModule:
        _MARKET = "KR"
        main = staticmethod(_main)

    monkeypatch.setattr(worker, module_attr, lambda: _FakeModule)
    return calls


def _seed_trade_events(ledger: Path) -> None:
    partition = ledger / "counterfactual"
    partition.mkdir(parents=True, exist_ok=True)
    (partition / f"trade_events-{_DATE}.jsonl").write_text("{}\n", encoding="utf-8")


def _seed_premarket(tmp_path: Path, worker) -> None:
    path = tmp_path / worker.candidates_dir() / f"KR_PREMARKET_{_DATE}.json"
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text("{}", encoding="utf-8")


def _stamp_verdict(observe: Path, date_str: str = _DATE) -> None:
    (observe / "eod_verdict_refresh.json").write_text(
        json.dumps({"refresh_date": date_str}), encoding="utf-8"
    )


# --- 배치 목록/설정 계약 -------------------------------------------------------

def test_every_launchd_batch_has_a_worker_slot_in_schedule_order():
    """plist 4종 + verdict + 완결성 2종이 전부 슬롯이고, 순회 순서 = 슬롯 시각 오름차순."""
    worker = _worker_module()
    keys = [batch.key for batch in worker._EOD_BATCHES]
    assert keys == [
        "eod_cohort", "eod_verdict", "eod_review", "daily_digest", "eod_improvement",
        "data_completeness_kr", "data_completeness_us",
    ]
    priors = [batch.slot_prior for batch in worker._EOD_BATCHES]
    assert priors == sorted(priors)
    # 앞 다섯은 plist 승계, 뒤 둘은 DAT-0(KR 장마감 배치 뒤 · US 프리마켓 스캔 뒤).
    assert priors == [(3, 0), (16, 0), (16, 10), (16, 20), (16, 40), (16, 50), (22, 0)]
    # 스탬프 파일이 겹치면 한 배치가 다른 배치의 하루를 먹는다.
    assert len({batch.key for batch in worker._EOD_BATCHES}) == len(keys)
    for batch in worker._EOD_BATCHES:
        assert (batch.module_fn is None) != (batch.script is None)  # 실행 경로는 정확히 하나


def test_slot_env_floor_applies_only_to_post_close_batches():
    """② 마감 floor — cohort(오프타임 03:00)만 예외이고 나머지는 마감 전 값을 prior 로 되돌린다."""
    worker = _worker_module()

    def _with(batch, value):
        return worker._eod_batch_slot(batch, Settings({batch.slot_env: value}, source="<test>"))

    assert _with(worker._EOD_COHORT_BATCH, "03:30") == (3, 30)      # floor 없음
    assert _with(worker._EOD_REVIEW_BATCH, "17:05") == (17, 5)
    for batch in worker._EOD_BATCHES:
        if batch.close_floor:
            assert _with(batch, "10:00") == batch.slot_prior        # 마감 전 → prior
        assert _with(batch, "notatime") == batch.slot_prior         # 형식 위반 → prior
        assert _with(batch, "25:00") == batch.slot_prior            # 시계 범위 밖 → prior
    with pytest.raises(ValueError):
        worker._parse_eod_slot("03:00", close_floor=True)
    assert worker._parse_eod_slot("03:00", close_floor=False) == (3, 0)


# --- cohort ------------------------------------------------------------------

def test_cohort_slot_runs_off_hours_and_targets_the_desk_partition(monkeypatch, tmp_path):
    worker = _worker_module()
    _state, observe, ledger = _wire(worker, monkeypatch, tmp_path)
    calls = _fake_wrapper(worker, monkeypatch, "_eod_cohort_module")
    _seed_trade_events(ledger)

    # ① 슬롯 시각 전(02:30 KST)에는 돌지 않는다.
    assert worker._run_eod_batch_once(worker._EOD_COHORT_BATCH, now=_BEFORE_0300) is False
    assert calls == []

    assert worker._run_eod_batch_once(worker._EOD_COHORT_BATCH, now=_AFTER_0300) is True
    # ⑥ 데스크가 읽는 것과 같은 해석(worker_dirs)을 래퍼에 넘긴다.
    assert calls == [[
        "--mode", "counterfactual", "--date", _DATE,
        "--state-root", str(tmp_path / "state"), "--log-root", str(ledger),
    ]]
    stamp = json.loads((observe / "eod_cohort_refresh.json").read_text(encoding="utf-8"))
    assert stamp["schema_version"] == "eod_cohort_refresh.v1"
    assert stamp["refresh_date"] == _DATE
    # 리포트가 없으면 요약은 0 이 아니라 None(측정 0 과 판독 실패를 섞지 않는다).
    assert stamp["closed_trades"] is None and stamp["cohort_count"] is None

    # ④ 같은 날 재실행 = no-op · 주말은 닫힘.
    assert worker._run_eod_batch_once(worker._EOD_COHORT_BATCH, now=_AFTER_0300) is False
    assert worker._run_eod_batch_once(worker._EOD_COHORT_BATCH, now=_SATURDAY) is False
    assert len(calls) == 1


def test_cohort_waits_when_the_trade_event_ledger_is_absent(monkeypatch, tmp_path, capsys):
    """③ 러너 미가동(원장 부재) = 사유만 남기고 다음 주기 — 스탬프를 먹지 않는다."""
    worker = _worker_module()
    _state, observe, ledger = _wire(worker, monkeypatch, tmp_path)
    calls = _fake_wrapper(worker, monkeypatch, "_eod_cohort_module")

    assert worker._run_eod_batch_once(worker._EOD_COHORT_BATCH, now=_AFTER_0300) is False
    assert calls == []
    assert not (observe / "eod_cohort_refresh.json").exists()
    out = capsys.readouterr().out
    assert "trade_events 원장 부재" in out
    # 같은 사유는 1회만 출력(로그 폭주 방지)하되 재시도는 계속한다.
    assert worker._run_eod_batch_once(worker._EOD_COHORT_BATCH, now=_AFTER_0300) is False
    assert "trade_events 원장 부재" not in capsys.readouterr().out

    # 러너가 그날 늦게 켜져 원장이 생기면 바로 돈다(하루를 통째로 잃지 않는다).
    _seed_trade_events(ledger)
    assert worker._run_eod_batch_once(worker._EOD_COHORT_BATCH, now=_AFTER_0300) is True
    assert len(calls) == 1


def test_cohort_summary_passes_through_the_written_report(monkeypatch, tmp_path):
    worker = _worker_module()
    _state, observe, ledger = _wire(worker, monkeypatch, tmp_path)
    _fake_wrapper(worker, monkeypatch, "_eod_cohort_module")
    _seed_trade_events(ledger)
    (ledger / "counterfactual" / f"cohort_report_{_DATE}.json").write_text(
        json.dumps({"summary": {
            "total_trades": 6, "closed_trades": 5, "eligible_trades": 5, "cohort_count": 2,
        }}),
        encoding="utf-8",
    )

    assert worker._run_eod_batch_once(worker._EOD_COHORT_BATCH, now=_AFTER_0300) is True
    stamp = json.loads((observe / "eod_cohort_refresh.json").read_text(encoding="utf-8"))
    assert stamp["total_trades"] == 6 and stamp["closed_trades"] == 5
    assert stamp["eligible_trades"] == 5 and stamp["cohort_count"] == 2


# --- review ------------------------------------------------------------------

def test_review_waits_for_the_verdict_slot_of_the_same_day(monkeypatch, tmp_path, capsys):
    """③ 거절 코호트는 verdict 산출물 — 선행 슬롯이 그날 돌기 전에는 회고를 만들지 않는다."""
    worker = _worker_module()
    _state, observe, _ledger = _wire(worker, monkeypatch, tmp_path)
    calls = _fake_wrapper(worker, monkeypatch, "_eod_review_module")

    assert worker._run_eod_batch_once(worker._EOD_REVIEW_BATCH, now=_AFTER_1640) is False
    assert calls == []
    assert "선행 EOD verdict 슬롯 미완료" in capsys.readouterr().out
    assert not (observe / "eod_review_refresh.json").exists()

    # 전날 스탬프는 오늘의 선행 조건이 아니다.
    _stamp_verdict(observe, "2026-09-03")
    assert worker._run_eod_batch_once(worker._EOD_REVIEW_BATCH, now=_AFTER_1640) is False

    _stamp_verdict(observe)
    assert worker._run_eod_batch_once(worker._EOD_REVIEW_BATCH, now=_AFTER_1640) is True
    assert calls == [["--date", _DATE, "--mode", "counterfactual", "--log-root",
                      str(tmp_path / "ledger")]]


def test_review_runs_inside_the_single_local_llm_slot(monkeypatch, tmp_path):
    """로컬 14b 회고는 해석·공시·인물 데몬과 같은 단일 Ollama 슬롯을 통과한다(모델 재적재 방지)."""
    worker = _worker_module()
    _state, observe, _ledger = _wire(worker, monkeypatch, tmp_path)
    _fake_wrapper(worker, monkeypatch, "_eod_review_module")
    _stamp_verdict(observe)
    operations: list[str] = []
    real_slot = worker._run_local_llm

    def _spy(operation, producer, /, *args, **kwargs):
        operations.append(operation)
        return real_slot(operation, producer, *args, **kwargs)

    monkeypatch.setattr(worker, "_run_local_llm", _spy)
    assert worker._run_eod_batch_once(worker._EOD_REVIEW_BATCH, now=_AFTER_1640) is True
    assert operations == ["eod_review"]
    # 로컬 LLM 을 쓰지 않는 배치는 그 슬롯을 잡지 않는다(장문 배치가 시세 축을 굶기지 않게).
    assert [batch.key for batch in worker._EOD_BATCHES if batch.local_llm] == ["eod_review"]


def test_review_summary_passes_through_the_brief(monkeypatch, tmp_path):
    worker = _worker_module()
    _state, observe, _ledger = _wire(worker, monkeypatch, tmp_path)
    _fake_wrapper(worker, monkeypatch, "_eod_review_module")
    _stamp_verdict(observe)
    brief_dir = tmp_path / worker.eod_review_dir()
    brief_dir.mkdir(parents=True, exist_ok=True)
    (brief_dir / f"KR_eod_review_{_DATE}.json").write_text(
        json.dumps({
            "trade_count": 2, "owner_asks": [{"area": "전략"}], "model": "gemma4:12b",
            "caveats": "청산 건수가 2건으로 매우 적어 일반화 불가",
        }),
        encoding="utf-8",
    )

    assert worker._run_eod_batch_once(worker._EOD_REVIEW_BATCH, now=_AFTER_1640) is True
    stamp = json.loads((observe / "eod_review_refresh.json").read_text(encoding="utf-8"))
    assert stamp["trade_count"] == 2 and stamp["owner_asks"] == 1
    assert stamp["model"] == "gemma4:12b" and "일반화 불가" in stamp["caveats"]


# --- daily digest ------------------------------------------------------------

def test_digest_is_stdout_only_until_an_env_file_is_configured(monkeypatch, tmp_path):
    """외부 발송(텔레그램)은 owner 결정 — 기본 = 트레이더 env(승인 2026-09-05), 빈 문자열이면 명시 OFF,
    요약 본문은 늘 로그에 남는다."""
    worker = _worker_module()
    _state, observe, ledger = _wire(worker, monkeypatch, tmp_path)
    calls = _fake_wrapper(worker, monkeypatch, "_daily_digest_module")
    monkeypatch.setattr(
        worker, "_settings", lambda: Settings({"DAILY_DIGEST_ENV_FILE": ""}, source="<test>"),
    )

    assert worker._run_eod_batch_once(worker._DAILY_DIGEST_BATCH, now=_AFTER_1640) is True
    assert calls == [[
        "--mode", "counterfactual", "--date", _DATE,
        "--state-root", str(tmp_path / "state"), "--log-root", str(ledger),
    ]]
    stamp = json.loads((observe / "daily_digest_refresh.json").read_text(encoding="utf-8"))
    assert stamp["delivery"] == "stdout"

    monkeypatch.setattr(
        worker, "_settings",
        lambda: Settings({"DAILY_DIGEST_ENV_FILE": "env/trader.env"}, source="<test>"),
    )
    tomorrow = datetime(2026, 9, 7, 7, 45, tzinfo=UTC)  # 월요일 16:45 KST
    assert worker._run_eod_batch_once(worker._DAILY_DIGEST_BATCH, now=tomorrow) is True
    assert calls[-1][-2:] == ["--env-file", "env/trader.env"]
    stamp = json.loads((observe / "daily_digest_refresh.json").read_text(encoding="utf-8"))
    assert stamp["delivery"] == "telegram"


def test_digest_delivery_failure_leaves_no_stamp(monkeypatch, tmp_path):
    """④ 래퍼가 전달 실패로 rc 1 을 내면 스탬프 없이 다음 주기가 재시도한다(영수증은 멱등)."""
    worker = _worker_module()
    _state, observe, _ledger = _wire(worker, monkeypatch, tmp_path)
    calls = _fake_wrapper(worker, monkeypatch, "_daily_digest_module", rc=1)

    assert worker._run_eod_batch_once(worker._DAILY_DIGEST_BATCH, now=_AFTER_1640) is False
    assert not (observe / "daily_digest_refresh.json").exists()
    assert worker._run_eod_batch_once(worker._DAILY_DIGEST_BATCH, now=_AFTER_1640) is False
    assert len(calls) == 2


# --- improvement (자식 프로세스) ------------------------------------------------

def _fake_spawn(worker, monkeypatch, *, rc: int = 0, timeout: bool = False):
    spawned: list[list[str]] = []

    class _Completed:
        def __init__(self) -> None:
            self.returncode = rc
            self.stdout = "line-1\nline-2\n"
            self.stderr = "boom\n" if rc else ""

    def _run(argv, **kwargs):
        spawned.append((list(argv), kwargs))
        if timeout:
            raise subprocess.TimeoutExpired(cmd=argv, timeout=kwargs.get("timeout", 0))
        return _Completed()

    monkeypatch.setattr(worker, "run_without_console", _run)
    return spawned


def test_improvement_runs_as_a_child_process_with_a_bounded_timeout(monkeypatch, tmp_path):
    """⑤ 자식 프로세스 + 상한 — 저장소 인터프리터 절대경로로 래퍼 스크립트를 부른다."""
    worker = _worker_module()
    _state, observe, _ledger = _wire(worker, monkeypatch, tmp_path)
    _seed_premarket(tmp_path, worker)
    spawned = _fake_spawn(worker, monkeypatch)
    monkeypatch.setattr(worker, "_python", lambda: "C:/repo/.venv/Scripts/python.exe")

    assert worker._run_eod_batch_once(worker._EOD_IMPROVEMENT_BATCH, now=_AFTER_1640) is True
    (argv, kwargs), = spawned
    assert argv == [
        "C:/repo/.venv/Scripts/python.exe",
        str(tmp_path / "scripts" / "run_eod_improvement.py"),
        "--date", _DATE,
    ]
    assert kwargs["timeout"] == worker._EOD_IMPROVEMENT_BATCH.timeout_sec == 2100.0
    assert kwargs["capture_output"] is True and kwargs["cwd"] == str(tmp_path)
    stamp = json.loads((observe / "eod_improvement_refresh.json").read_text(encoding="utf-8"))
    assert stamp["schema_version"] == "eod_improvement_refresh.v1"
    assert stamp["n_configs_tested"] is None  # 기록 파일 부재 → None(0 으로 강등하지 않는다)


def test_improvement_waits_for_the_premarket_candidate_file(monkeypatch, tmp_path, capsys):
    """③ 스캔 미가동이면 자식 프로세스를 띄우지 않고 사유만 남긴다(스탬프 없음 = 그날 재개 가능)."""
    worker = _worker_module()
    _state, observe, _ledger = _wire(worker, monkeypatch, tmp_path)
    spawned = _fake_spawn(worker, monkeypatch)

    assert worker._run_eod_batch_once(worker._EOD_IMPROVEMENT_BATCH, now=_AFTER_1640) is False
    assert spawned == []
    assert not (observe / "eod_improvement_refresh.json").exists()
    assert f"PREMARKET 후보 파일 부재(KR_PREMARKET_{_DATE}.json)" in capsys.readouterr().out

    _seed_premarket(tmp_path, worker)
    assert worker._run_eod_batch_once(worker._EOD_IMPROVEMENT_BATCH, now=_AFTER_1640) is True
    assert len(spawned) == 1


def test_improvement_nonzero_rc_and_timeout_leave_no_stamp(monkeypatch, tmp_path, capsys):
    worker = _worker_module()
    _state, observe, _ledger = _wire(worker, monkeypatch, tmp_path)
    _seed_premarket(tmp_path, worker)

    _fake_spawn(worker, monkeypatch, rc=2)
    assert worker._run_eod_batch_once(worker._EOD_IMPROVEMENT_BATCH, now=_AFTER_1640) is False
    assert not (observe / "eod_improvement_refresh.json").exists()
    assert "boom" in capsys.readouterr().err        # 자식 stderr 꼬리를 삼키지 않는다

    _fake_spawn(worker, monkeypatch, timeout=True)
    assert worker._run_eod_batch_once(worker._EOD_IMPROVEMENT_BATCH, now=_AFTER_1640) is False
    assert not (observe / "eod_improvement_refresh.json").exists()
    assert "timeout after 2100s" in capsys.readouterr().err


def test_improvement_summary_passes_through_the_promotion_record(monkeypatch, tmp_path):
    worker = _worker_module()
    _state, observe, _ledger = _wire(worker, monkeypatch, tmp_path)
    _seed_premarket(tmp_path, worker)
    _fake_spawn(worker, monkeypatch)
    record_dir = tmp_path / worker.improvement_dir()
    record_dir.mkdir(parents=True, exist_ok=True)
    (record_dir / f"KR_improvement_{_DATE}.json").write_text(
        json.dumps({
            "n_configs_tested": 4, "n_cohorts": 0, "promoted": [],
            "not_promoted": [{"config_name": "a"}], "insufficient_evidence": True,
        }),
        encoding="utf-8",
    )

    assert worker._run_eod_batch_once(worker._EOD_IMPROVEMENT_BATCH, now=_AFTER_1640) is True
    stamp = json.loads((observe / "eod_improvement_refresh.json").read_text(encoding="utf-8"))
    assert stamp["n_configs_tested"] == 4 and stamp["n_cohorts"] == 0
    assert stamp["n_promoted"] == 0 and stamp["n_not_promoted"] == 1
    assert stamp["insufficient_evidence"] is True


def test_improvement_is_never_imported_or_called_in_process():
    """⑤ 감사 — 워커 어디에서도 improvement 래퍼/코어를 in-process 로 적재하지 않는다."""
    worker = _worker_module()
    assert worker._EOD_IMPROVEMENT_BATCH.module_fn is None
    assert worker._EOD_IMPROVEMENT_BATCH.script == "run_eod_improvement"

    source = _WORKER.read_text(encoding="utf-8")
    tree = ast.parse(source)
    imported = {
        node.module
        for node in ast.walk(tree)
        if isinstance(node, ast.ImportFrom) and node.module
    }
    assert not any("improvement_loop" in name for name in imported)
    # 경로 적재기에 improvement 래퍼 stem 을 넘기는 자리도 없어야 한다.
    loaded_stems = {
        node.args[0].value
        for node in ast.walk(tree)
        if isinstance(node, ast.Call)
        and isinstance(node.func, ast.Name)
        and node.func.id == "_eod_script_module"
        and node.args
        and isinstance(node.args[0], ast.Constant)
    }
    # in-process 로 적재해도 되는 래퍼 목록(improvement 만 제외 — 그 래퍼의 실행 상한이
    # 프로세스 전역 수단이라 워커 메인 스레드를 인질로 잡는다). 완결성 래퍼는 디스크 판독만
    # 하고 네트워크·전역 타임아웃이 0 이라 in-process 로 둔다.
    assert loaded_stems == {
        "run_eod_verdict", "run_eod_cohort", "run_eod_review", "run_daily_digest",
        "run_data_completeness",
    }
    assert "run_eod_improvement" not in loaded_stems


# --- 데몬 배선 ----------------------------------------------------------------

def test_daemon_isolates_one_batch_failure_from_the_rest(monkeypatch, tmp_path):
    """한 배치의 예외가 나머지 배치와 데몬을 죽이지 않는다(루프 try 격리)."""
    worker = _worker_module()
    _wire(worker, monkeypatch, tmp_path)
    ran: list[str] = []

    def _once(batch, now=None):
        ran.append(batch.key)
        if batch.key == "eod_verdict":
            raise RuntimeError("archive unusable")
        return False

    monkeypatch.setattr(worker, "_run_eod_batch_once", _once)
    monkeypatch.setattr(worker, "time", type("T", (), {"sleep": staticmethod(
        lambda _s: (_ for _ in ()).throw(KeyboardInterrupt())
    )}))
    with pytest.raises(KeyboardInterrupt):
        worker._eod_batches_loop()
    assert ran == [batch.key for batch in worker._EOD_BATCHES]


def test_daemon_thread_is_started_once_and_named(monkeypatch, tmp_path):
    worker = _worker_module()
    _wire(worker, monkeypatch, tmp_path)
    monkeypatch.setattr(worker, "_eod_batches_loop", lambda: None)
    first = worker._start_eod_batches()
    assert first.name == "desk-eod-batches" and first.daemon is True
    first.join(timeout=5)
    second = worker._start_eod_batches()
    assert second is not first or not first.is_alive()  # 죽은 스레드만 재기동


def test_digest_env_defaults_to_the_trader_env_when_present(monkeypatch, tmp_path):
    """owner 승인(2026-09-05) — env 키가 없으면 트레이더 env 파일이 있을 때만 그 경로, 없으면 stdout."""
    worker = _worker_module()
    monkeypatch.setattr(worker, "_settings", lambda: Settings({}, source="<test>"))
    monkeypatch.setattr(worker, "_REPO", tmp_path)
    assert worker._daily_digest_env_file() == ""
    (tmp_path / "env").mkdir()
    (tmp_path / "env" / "trade.env").write_text("# fixture\n", encoding="utf-8")
    assert worker._daily_digest_env_file() == str(tmp_path / "env" / "trade.env")


# --- DAT-0 완결성(KR/US 2배치) -------------------------------------------------

def test_data_completeness_runs_once_per_market_with_the_market_argument(monkeypatch, tmp_path):
    """⑦ 두 배치가 **각자 market 인자**로 같은 래퍼를 부른다 — 한 배치로 합치면 US 가 거짓 결손."""
    worker = _worker_module()
    _wire(worker, monkeypatch, tmp_path)
    calls = _fake_wrapper(worker, monkeypatch, "_data_completeness_module")

    assert worker._run_eod_batch_once(worker._DATA_COMPLETENESS_KR_BATCH, now=_AFTER_2200)
    assert worker._run_eod_batch_once(worker._DATA_COMPLETENESS_US_BATCH, now=_AFTER_2200)
    assert calls == [["--market", "KR"], ["--market", "US"]]
    # ``--date`` 를 주지 않는다: 이 배치는 특정 하루가 아니라 최근 N 거래일 창을 재는 측정이다.
    assert all("--date" not in argv for argv in calls)


def test_data_completeness_us_slot_is_after_the_us_premarket_scan(monkeypatch, tmp_path):
    """US 배치가 21:00~21:45 스캔 전에 돌면 그날 US 후보를 못 읽는다(빈 창 = 거짓 결손)."""
    worker = _worker_module()
    _wire(worker, monkeypatch, tmp_path)
    calls = _fake_wrapper(worker, monkeypatch, "_data_completeness_module")
    # 21:30 KST = US 스캔 진행 중 — 아직 슬롯 아님.
    assert not worker._run_eod_batch_once(
        worker._DATA_COMPLETENESS_US_BATCH,
        now=datetime(2026, 9, 4, 12, 30, tzinfo=UTC),
    )
    assert calls == []
    assert worker._DATA_COMPLETENESS_US_BATCH.slot_prior == (22, 0)


def test_data_completeness_summary_passes_through_the_written_report(monkeypatch, tmp_path):
    """요약은 리포트를 직독한다 — 워커가 결손 수를 재계산하지 않는다(판정 SSOT 1곳)."""
    worker = _worker_module()
    _wire(worker, monkeypatch, tmp_path)
    learning = tmp_path / "learning"
    monkeypatch.setattr(worker, "resolve_learning_dir", lambda _s: learning)
    root = learning / worker.DATA_COMPLETENESS_DIRNAME
    root.mkdir(parents=True, exist_ok=True)
    (root / "KR_2026-09-04.json").write_text(json.dumps({
        "window": {"sessions_observed": ["2026-09-03", "2026-09-04"]},
        "summary": {"total_axes": 96, "gaps": 79, "actionable": 54},
    }), encoding="utf-8")

    summary, line = worker._DATA_COMPLETENESS_KR_BATCH.summary_fn(_DATE)
    assert summary["total_axes"] == 96
    assert summary["gaps"] == 79
    assert summary["actionable"] == 54
    assert summary["sessions_observed"] == ["2026-09-03", "2026-09-04"]
    assert "결손 79" in line


def test_data_completeness_summary_is_honest_when_the_report_is_absent(monkeypatch, tmp_path):
    """리포트가 없으면 0 이 아니라 None — '결손 0' 으로 위장하지 않는다."""
    worker = _worker_module()
    _wire(worker, monkeypatch, tmp_path)
    monkeypatch.setattr(worker, "resolve_learning_dir", lambda _s: tmp_path / "absent")
    summary, _line = worker._DATA_COMPLETENESS_KR_BATCH.summary_fn(_DATE)
    assert summary["total_axes"] is None
    assert summary["gaps"] is None
