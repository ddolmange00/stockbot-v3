"""flow D4-S3 — 날짜파티션 retention (순수 planner + run_retention 래퍼).

trade_events 닫힌 파티션 90일 後 gzip 압축·**삭제 금지**(감사)·활성 파티션(오늘/최근 mtime) 미접촉·
dry-run 기본·멱등(.gz/.done). 순수 planner 는 결정론·I/O 무접촉.
"""
from __future__ import annotations

import gzip
import importlib.util
import os
import time
from datetime import date
from pathlib import Path

import pytest
from trade.learn.exit_attribution.retention import (
    FIRST5M_VOLUME_POLICY,
    TRADE_EVENTS_POLICY,
    PartitionFile,
    RetentionOp,
    RetentionPolicy,
    parse_partition_file,
    plan_file,
    plan_partition_dir,
)

_TODAY = date(2026, 9, 30)


def _pf(name: str, file_date: date, mtime_date: date, compressed: bool = False) -> PartitionFile:
    return PartitionFile(Path(name), file_date, mtime_date, compressed)


# ----------------------------------------------------------------------------- policy validation


def test_policy_rejects_negative_compress():
    with pytest.raises(ValueError, match="compress_after_days"):
        RetentionPolicy("x", compress_after_days=-1, delete_after_days=None)


def test_policy_rejects_delete_before_compress():
    with pytest.raises(ValueError, match="delete_after_days must be >="):
        RetentionPolicy("x", compress_after_days=90, delete_after_days=30)


def test_trade_events_policy_never_deletes():
    assert TRADE_EVENTS_POLICY.delete_after_days is None
    assert TRADE_EVENTS_POLICY.compress_after_days == 90


def test_first5m_volume_policy_c90_never_deletes():
    """S01-Q3: 첫5분 거래량 원장 = 90d 압축·삭제 없음(future v2 RVOL warm-up·감사 보존)."""
    assert FIRST5M_VOLUME_POLICY.stem == "first5m_volume"
    assert FIRST5M_VOLUME_POLICY.compress_after_days == 90
    assert FIRST5M_VOLUME_POLICY.delete_after_days is None
    # 파일명 규약 first5m_volume-<date>.jsonl 이 정책 stem 과 매칭(retention planner 접촉 보증).
    pf = parse_partition_file(
        Path("first5m_volume-2026-06-01.jsonl"), FIRST5M_VOLUME_POLICY.stem, _TODAY
    )
    assert pf is not None and pf.file_date == date(2026, 6, 1)
    # 영구 보존 정책은 DELETE 액션이 0 이어야(불변식·plan_partition_dir assert 동형).
    old = date(2026, 1, 1)
    actions = plan_partition_dir([_pf("first5m_volume-2026-01-01.jsonl", old, old)],
                                 FIRST5M_VOLUME_POLICY, today=_TODAY)
    assert all(a.op is not RetentionOp.DELETE for a in actions)


# ----------------------------------------------------------------------------- parse_partition_file


def test_parse_matches_dated_partition():
    pf = parse_partition_file(Path("trade_events-2026-06-29.jsonl"), "trade_events", _TODAY)
    assert pf is not None and pf.file_date == date(2026, 6, 29) and pf.compressed is False


def test_parse_matches_compressed():
    pf = parse_partition_file(Path("trade_events-2026-06-29.jsonl.gz"), "trade_events", _TODAY)
    assert pf is not None and pf.compressed is True


@pytest.mark.parametrize("name", [
    "trade_events.jsonl",            # legacy 단일 — 닫힘 판정 불가·미접촉
    "alerts-2026-06-29.jsonl",       # 다른 stem
    "trade_events-2026-13-99.jsonl",  # 비현실 날짜
    "cohort_report_2026-06-29.json",  # 무관
    "trade_events-2026-06-29.txt",   # 비-jsonl
])
def test_parse_rejects_non_partition(name: str):
    assert parse_partition_file(Path(name), "trade_events", _TODAY) is None


# ----------------------------------------------------------------------------- plan_file


def test_today_partition_is_active():
    a = plan_file(_pf("trade_events-2026-09-30.jsonl", _TODAY, _TODAY), TRADE_EVENTS_POLICY, today=_TODAY)
    assert a.op is RetentionOp.SKIP_ACTIVE


def test_recent_mtime_on_old_date_is_active():
    # 닫힌 date 이나 오늘 기록(mtime=today) → 장수명 데몬 방어로 미접촉.
    a = plan_file(_pf("trade_events-2026-01-01.jsonl", date(2026, 1, 1), _TODAY), TRADE_EVENTS_POLICY, today=_TODAY)
    assert a.op is RetentionOp.SKIP_ACTIVE


def test_old_closed_partition_compresses():
    # 2026-06-01 → today 2026-09-30 = 121일 >= 90 → COMPRESS.
    old = date(2026, 6, 1)
    a = plan_file(_pf("trade_events-2026-06-01.jsonl", old, old), TRADE_EVENTS_POLICY, today=_TODAY)
    assert a.op is RetentionOp.COMPRESS


def test_within_window_keeps():
    # 2026-09-01 → 29일 < 90 → KEEP.
    d = date(2026, 9, 1)
    a = plan_file(_pf("trade_events-2026-09-01.jsonl", d, d), TRADE_EVENTS_POLICY, today=_TODAY)
    assert a.op is RetentionOp.KEEP


def test_already_compressed_skipped():
    old = date(2026, 6, 1)
    a = plan_file(_pf("trade_events-2026-06-01.jsonl.gz", old, old, compressed=True), TRADE_EVENTS_POLICY, today=_TODAY)
    assert a.op is RetentionOp.SKIP_COMPRESSED


def test_trade_events_never_deletes_even_ancient():
    # 1000일 지난 trade_events 도 COMPRESS(또는 이미 .gz면 skip)·절대 DELETE 아님(감사 무한보존).
    ancient = date(2024, 1, 1)
    a = plan_file(_pf("trade_events-2024-01-01.jsonl", ancient, ancient), TRADE_EVENTS_POLICY, today=_TODAY)
    assert a.op is RetentionOp.COMPRESS


def test_delete_policy_deletes_past_cutoff():
    # 삭제 정책이 있는 클래스(예: alerts)는 cutoff 초과 시 DELETE.
    pol = RetentionPolicy("alerts", compress_after_days=7, delete_after_days=30)
    old = date(2026, 8, 1)  # 60일 >= 30
    a = plan_file(_pf("alerts-2026-08-01.jsonl", old, old), pol, today=_TODAY)
    assert a.op is RetentionOp.DELETE


def test_plan_partition_dir_deterministic_and_no_delete_for_audit():
    files = [
        _pf("trade_events-2026-06-01.jsonl", date(2026, 6, 1), date(2026, 6, 1)),
        _pf("trade_events-2024-01-01.jsonl", date(2024, 1, 1), date(2024, 1, 1)),
    ]
    actions = plan_partition_dir(files, TRADE_EVENTS_POLICY, today=_TODAY)
    # path 정렬(2024 먼저)·전부 COMPRESS·DELETE 0(영구보존 불변식 assert 통과).
    assert [a.path.name for a in actions] == [
        "trade_events-2024-01-01.jsonl", "trade_events-2026-06-01.jsonl",
    ]
    assert all(a.op is RetentionOp.COMPRESS for a in actions)
    assert not any(a.op is RetentionOp.DELETE for a in actions)


# ----------------------------------------------------------------------------- run_retention.py (script)

_SCRIPT = Path(__file__).resolve().parents[2] / "scripts" / "run_retention.py"


def _load_script():
    spec = importlib.util.spec_from_file_location("run_retention", _SCRIPT)
    assert spec is not None and spec.loader is not None
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


def _make_partition(log_dir: Path, name: str, *, days_old_mtime: int, content: str = '{"x":1}\n') -> Path:
    log_dir.mkdir(parents=True, exist_ok=True)
    p = log_dir / name
    p.write_text(content, encoding="utf-8")
    ts = time.time() - days_old_mtime * 86400
    os.utime(p, (ts, ts))
    return p


def _args(tmp_path: Path, *extra: str) -> list[str]:
    return [
        "--mode", "counterfactual", "--today", "2026-09-30",
        "--log-root", str(tmp_path / "logs"), "--state-root", str(tmp_path / "state"),
        *extra,
    ]


def test_script_dry_run_does_not_touch_files(tmp_path: Path):
    mod = _load_script()
    log_dir = tmp_path / "logs" / "counterfactual"
    old = _make_partition(log_dir, "trade_events-2026-06-01.jsonl", days_old_mtime=100)
    rc = mod.main(_args(tmp_path))  # dry-run (no --apply)
    assert rc == 0
    assert old.exists()  # 미접촉
    assert not (log_dir / "trade_events-2026-06-01.jsonl.gz").exists()
    assert not (tmp_path / "logs" / ".retention" / "2026-09-30.done").exists()  # dry-run 마커 미기록


def test_script_apply_compresses_old_partition(tmp_path: Path):
    mod = _load_script()
    log_dir = tmp_path / "logs" / "counterfactual"
    _make_partition(log_dir, "trade_events-2026-06-01.jsonl", days_old_mtime=100, content='{"e":"FILL"}\n')
    rc = mod.main(_args(tmp_path, "--apply"))
    assert rc == 0
    assert not (log_dir / "trade_events-2026-06-01.jsonl").exists()  # 원본 제거
    gz = log_dir / "trade_events-2026-06-01.jsonl.gz"
    assert gz.exists()
    # 가역: gunzip 복구
    with gzip.open(gz, "rt", encoding="utf-8") as fh:
        assert fh.read() == '{"e":"FILL"}\n'
    assert (tmp_path / "logs" / ".retention" / "2026-09-30.done").exists()  # apply 마커 기록


def test_script_apply_skips_active_today_partition(tmp_path: Path):
    mod = _load_script()
    log_dir = tmp_path / "logs" / "counterfactual"
    today_part = _make_partition(log_dir, "trade_events-2026-09-30.jsonl", days_old_mtime=0)
    mod.main(_args(tmp_path, "--apply"))
    assert today_part.exists()  # 오늘 파티션 미접촉
    assert not (log_dir / "trade_events-2026-09-30.jsonl.gz").exists()


def test_script_apply_skips_old_date_with_recent_mtime(tmp_path: Path):
    # 닫힌 date(2026-06-01)이나 mtime 가 today(2026-09-30) → 활성 가드(미접촉·장수명 데몬 방어).
    from datetime import datetime
    from zoneinfo import ZoneInfo
    mod = _load_script()
    log_dir = tmp_path / "logs" / "counterfactual"
    log_dir.mkdir(parents=True, exist_ok=True)
    p = log_dir / "trade_events-2026-06-01.jsonl"
    p.write_text('{"x":1}\n', encoding="utf-8")
    ts = datetime(2026, 9, 30, 12, 0, tzinfo=ZoneInfo("Asia/Seoul")).timestamp()  # mtime date = today
    os.utime(p, (ts, ts))
    mod.main(_args(tmp_path, "--apply"))
    assert p.exists() and not (log_dir / "trade_events-2026-06-01.jsonl.gz").exists()


def test_script_never_deletes_trade_events(tmp_path: Path):
    mod = _load_script()
    log_dir = tmp_path / "logs" / "counterfactual"
    _make_partition(log_dir, "trade_events-2024-01-01.jsonl", days_old_mtime=600)  # 매우 오래됨
    mod.main(_args(tmp_path, "--apply"))
    # 압축은 되되 절대 삭제 안 됨(.gz 존재 = 데이터 보존).
    assert (log_dir / "trade_events-2024-01-01.jsonl.gz").exists()


def test_script_done_marker_idempotent(tmp_path: Path):
    mod = _load_script()
    log_dir = tmp_path / "logs" / "counterfactual"
    _make_partition(log_dir, "trade_events-2026-06-01.jsonl", days_old_mtime=100)
    assert mod.main(_args(tmp_path, "--apply")) == 0
    # 두 번째 apply: .done 마커로 no-op(새 파티션 추가해도 미접촉).
    new = _make_partition(log_dir, "trade_events-2026-06-02.jsonl", days_old_mtime=100)
    assert mod.main(_args(tmp_path, "--apply")) == 0
    assert new.exists() and not (log_dir / "trade_events-2026-06-02.jsonl.gz").exists()
    # --force 면 재실행.
    assert mod.main(_args(tmp_path, "--apply", "--force")) == 0
    assert (log_dir / "trade_events-2026-06-02.jsonl.gz").exists()


def test_script_legacy_file_untouched(tmp_path: Path):
    mod = _load_script()
    log_dir = tmp_path / "logs" / "counterfactual"
    legacy = _make_partition(log_dir, "trade_events.jsonl", days_old_mtime=100)
    mod.main(_args(tmp_path, "--apply"))
    assert legacy.exists() and not (log_dir / "trade_events.jsonl.gz").exists()  # legacy 미접촉


def test_script_noop_when_empty(tmp_path: Path):
    mod = _load_script()
    assert mod.main(_args(tmp_path, "--apply")) == 0  # 파티션 없음 → no-op


def test_script_invalid_mode_returns_2(tmp_path: Path):
    mod = _load_script()
    assert mod.main(["--mode", "bogus", "--log-root", str(tmp_path / "logs")]) == 2


def test_script_invalid_today_returns_2(tmp_path: Path):
    mod = _load_script()
    assert mod.main(["--today", "13-99", "--log-root", str(tmp_path / "logs")]) == 2


# ----------------------------------------------------------------------------- 다중 클래스 정책 (D4 후속)
def test_default_policies_cover_all_log_classes():
    from trade.learn.exit_attribution.retention import DEFAULT_POLICIES
    stems = {p.stem for p in DEFAULT_POLICIES}
    assert stems == {"trade_events", "risk_score_log", "rvol_band_log", "alerts", "reconciliation_log"}


def test_script_compresses_telemetry_and_deletes_old_alerts(tmp_path: Path):
    mod = _load_script()
    log_dir = tmp_path / "logs" / "counterfactual"
    # risk_score 60일 전(>30d 압축·<90d 미삭제) → COMPRESS
    _make_partition(log_dir, "risk_score_log-2026-08-01.jsonl", days_old_mtime=60)
    # alerts 매우 오래됨(>30d 삭제) → DELETE
    _make_partition(log_dir, "alerts-2026-01-01.jsonl", days_old_mtime=200)
    # reconciliation 60일(>30d 압축·삭제 없음) → COMPRESS
    _make_partition(log_dir, "reconciliation_log-2026-08-01.jsonl", days_old_mtime=60)
    rc = mod.main(_args(tmp_path, "--apply"))
    assert rc == 0
    assert (log_dir / "risk_score_log-2026-08-01.jsonl.gz").exists()       # 압축
    assert (log_dir / "reconciliation_log-2026-08-01.jsonl.gz").exists()   # 압축
    assert not (log_dir / "alerts-2026-01-01.jsonl").exists()              # 삭제(cutoff)
    assert not (log_dir / "alerts-2026-01-01.jsonl.gz").exists()


# ----------------------------------------------------------------------------- reject_records (separator="_")
def test_reject_policy_separator_underscore():
    from trade.learn.exit_attribution.retention import REJECT_POLICY
    assert REJECT_POLICY.separator == "_" and REJECT_POLICY.stem == "KR"
    assert REJECT_POLICY.compress_after_days == 90 and REJECT_POLICY.delete_after_days == 180


def test_reject_parse_underscore_and_rejects_hyphen():
    from trade.learn.exit_attribution.retention import parse_partition_file
    assert parse_partition_file(Path("KR_2026-06-29.jsonl"), "KR", _TODAY, separator="_") is not None
    # 하이픈 구분자(기본)로는 KR_<date> 미매칭(구분자 엄격)
    assert parse_partition_file(Path("KR_2026-06-29.jsonl"), "KR", _TODAY) is None


def test_script_compresses_and_deletes_reject_partitions(tmp_path: Path):
    mod = _load_script()
    reject_dir = tmp_path / "reject"
    _make_partition(reject_dir, "KR_2026-06-15.jsonl", days_old_mtime=107)   # >90d 압축·<180d
    _make_partition(reject_dir, "KR_2025-01-01.jsonl", days_old_mtime=600)   # >180d 삭제
    _make_partition(reject_dir, "KR_2026-09-29.jsonl", days_old_mtime=1)     # 최근 유지
    rc = mod.main(_args(tmp_path, "--reject-dir", str(reject_dir), "--apply"))
    assert rc == 0
    assert (reject_dir / "KR_2026-06-15.jsonl.gz").exists()        # 압축
    assert not (reject_dir / "KR_2025-01-01.jsonl").exists()       # 삭제(cutoff 180d)
    assert not (reject_dir / "KR_2025-01-01.jsonl.gz").exists()
    assert (reject_dir / "KR_2026-09-29.jsonl").exists()           # 최근 유지


# --------------------------------------------------------------------- runtime logs prune (logs/)
# 2026-07-16 디스크풀 사고 재발 방지: keep_days 초과 최상위 로그파일 삭제·활성/.gitkeep/하위dir 보존.


def _make_log(logs_dir: Path, name: str, *, days_old_mtime: int) -> Path:
    logs_dir.mkdir(parents=True, exist_ok=True)
    p = logs_dir / name
    p.write_text("x" * 32, encoding="utf-8")
    ts = time.time() - days_old_mtime * 86400
    os.utime(p, (ts, ts))
    return p


def _prune_args(tmp_path: Path, logs_dir: Path, *extra: str) -> list[str]:
    # --today 미지정 = 스크립트가 실제 오늘(KST) 사용 → days_old_mtime(실제 now 기준)과 정합.
    return [
        "--mode", "counterfactual",
        "--log-root", str(tmp_path / "logs"), "--state-root", str(tmp_path / "state"),
        "--runtime-logs-dir", str(logs_dir), *extra,
    ]


def test_runtime_logs_prune_deletes_old_keeps_active(tmp_path: Path):
    mod = _load_script()
    logs_dir = tmp_path / "rtlogs"
    old_out = _make_log(logs_dir, "launchd_observe.out", days_old_mtime=30)     # >14d 삭제
    old_prev = _make_log(logs_dir, "trade_runner.log.prev", days_old_mtime=20)  # >14d 삭제
    active = _make_log(logs_dir, "trade_runner.log", days_old_mtime=0)          # 활성 보존
    recent = _make_log(logs_dir, "scheduler.log", days_old_mtime=3)             # <14d 보존
    gitkeep = _make_log(logs_dir, ".gitkeep", days_old_mtime=100)               # 항상 보존
    marker_dir = logs_dir / ".retention"
    marker_dir.mkdir()
    (marker_dir / "done.txt").write_text("x")                                  # 하위dir 보존

    rc = mod.main(_prune_args(tmp_path, logs_dir, "--runtime-logs-keep-days", "14", "--apply"))
    assert rc == 0
    assert not old_out.exists()
    assert not old_prev.exists()
    assert active.exists()      # 활성 로그 미접촉(mtime 최신)
    assert recent.exists()      # <14d 미접촉
    assert gitkeep.exists()     # .gitkeep 항상 보존
    assert (marker_dir / "done.txt").exists()  # 하위dir(.retention) 미접촉


def test_runtime_logs_prune_structurally_excludes_active_named_logs(tmp_path: Path):
    """2026-07-17 사고 회귀: 실행 중 러너가 열어둔 trade_runner.log 를 스윕이 삭제 → 고아 inode.
    현행 데몬 활성 로그(trade_runner.log·discord_bot.log)는 mtime 이 stale(crash/hang 로 동결)이거나
    keep_days=0 이어도 mtime/keep-days 무관 구조적으로 보존된다 — 열린 파일 unlink 재발 방지.
    동시에 defunct 무날짜 로그(재설계前 trader_observe.log 류)는 여전히 프루닝돼 디스크풀 방어 유지."""
    mod = _load_script()
    logs_dir = tmp_path / "rtlogs"
    # 활성 로그를 stale mtime(30일 전)으로 — crash/hang 로 mtime 동결 실패모드 재현.
    active_run = _make_log(logs_dir, "trade_runner.log", days_old_mtime=30)
    active_bot = _make_log(logs_dir, "discord_bot.log", days_old_mtime=30)
    # defunct 무날짜 로그(재설계前) — 무날짜여도 화이트리스트가 아니므로 age 컷으로 삭제돼야.
    defunct = _make_log(logs_dir, "trader_observe.log", days_old_mtime=30)

    # keep_days=0(공격적 firefighting)이어도 활성 로그 보존, defunct 는 삭제.
    rc = mod.main(_prune_args(tmp_path, logs_dir, "--runtime-logs-keep-days", "0", "--apply"))
    assert rc == 0
    assert active_run.exists()   # 열린 활성 로그 구조적 보존(mtime stale·keep_days=0 무관)
    assert active_bot.exists()
    assert not defunct.exists()  # defunct 무날짜 로그는 여전히 프루닝(디스크풀 방어 유지)


def test_runtime_logs_prune_dry_run_no_delete(tmp_path: Path):
    mod = _load_script()
    logs_dir = tmp_path / "rtlogs"
    old_out = _make_log(logs_dir, "launchd_old.out", days_old_mtime=30)
    # --apply 없음 = dry-run
    rc = mod.main(_prune_args(tmp_path, logs_dir, "--runtime-logs-keep-days", "14"))
    assert rc == 0
    assert old_out.exists()  # dry-run 은 삭제 안 함
