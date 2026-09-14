"""flow D4 후속 — reject_records → parquet 롤업 (graceful-optional·pyarrow 선택 의존).

순수 절반(flatten/build/merge_dedup)은 pyarrow 무관·결정론. parquet I/O 는 pyarrow 있을 때만(importorskip).
누적+dedup 로 raw 삭제 後 이력 보존. run_retention 의 graceful skip(pyarrow 미설치) 검증.
"""
from __future__ import annotations

import importlib.util
import json
import os
import time
from pathlib import Path

import pytest

from stockbot.learning.measurement.reject_rollup import (
    REJECT_PARQUET_NAME,
    build_reject_rows,
    merge_dedup,
    rollup_reject_to_parquet,
)


def _reject_rec(scan_id: str, symbol: str, rt: str, **over) -> dict:
    base = {
        "scan_id": scan_id, "symbol": symbol, "reject_time": rt, "market": "KR",
        "reference_price": 70000.0, "blocked_gate": "spread_too_wide",
        "gate_outcomes": [{"gate": "spread", "passed": False}],  # 중첩 → JSON 문자열로 평탄화
        "soft_score_snapshot": {"liquidity": 90.0}, "reject_context": {}, "archetype": None,
        "tier_attempted": "T1", "universe_baseline": None, "turnover_krw": 5.0e9,
    }
    base.update(over)
    return base


# ----------------------------------------------------------------------------- 순수(pyarrow 무관)
def test_build_rows_flattens_nested(tmp_path: Path):
    p = tmp_path / "KR_2026-06-29.jsonl"
    p.write_text(json.dumps(_reject_rec("s1", "005930", "2026-06-29T01:00:00+00:00")) + "\n", encoding="utf-8")
    rows = build_reject_rows([p])
    assert len(rows) == 1
    # 중첩 필드는 JSON 문자열(스칼라 컬럼)
    assert isinstance(rows[0]["gate_outcomes"], str)
    assert json.loads(rows[0]["gate_outcomes"]) == [{"gate": "spread", "passed": False}]
    assert rows[0]["symbol"] == "005930"  # 스칼라는 그대로


def test_build_rows_skips_non_dict_lines(tmp_path: Path):
    p = tmp_path / "KR_2026-06-29.jsonl"
    p.write_text(
        json.dumps(_reject_rec("s1", "A", "2026-06-29T01:00:00+00:00")) + "\n"
        + json.dumps(["not", "a", "dict"]) + "\n",
        encoding="utf-8",
    )
    assert len(build_reject_rows([p])) == 1


def test_merge_dedup_first_wins_and_deterministic():
    a = _reject_rec("s1", "005930", "2026-06-29T01:00:00+00:00", reference_price=100.0)
    a_dup = _reject_rec("s1", "005930", "2026-06-29T01:00:00+00:00", reference_price=999.0)  # 같은 키
    b = _reject_rec("s2", "000660", "2026-06-29T02:00:00+00:00")
    merged = merge_dedup([a], [a_dup, b])
    # 같은 키 → 기존(a·first-wins) 보존(999 아닌 100)·정렬 결정론
    keys = [(r["scan_id"], r["symbol"], r["reject_time"]) for r in merged]
    assert keys == sorted(keys)
    a_row = next(r for r in merged if r["scan_id"] == "s1")
    assert a_row["reference_price"] == 100.0  # raw 삭제돼도 기존 보존(first-wins)
    assert len(merged) == 2


# ----------------------------------------------------------------------------- parquet I/O (pyarrow 필요)
def test_rollup_writes_and_accumulates(tmp_path: Path):
    pytest.importorskip("pyarrow")
    out = tmp_path / REJECT_PARQUET_NAME
    p1 = tmp_path / "KR_2026-06-28.jsonl"
    p1.write_text(json.dumps(_reject_rec("s1", "A", "2026-06-28T01:00:00+00:00")) + "\n", encoding="utf-8")
    assert rollup_reject_to_parquet([p1], out) == 1
    assert out.exists()
    # 새 파티션 추가 → 누적(2행)·기존 보존
    p2 = tmp_path / "KR_2026-06-29.jsonl"
    p2.write_text(json.dumps(_reject_rec("s2", "B", "2026-06-29T01:00:00+00:00")) + "\n", encoding="utf-8")
    assert rollup_reject_to_parquet([p2], out) == 2  # p1 행은 parquet 에서, p2 신규 → 누적
    from stockbot.learning.measurement.reject_rollup import read_parquet_rows
    syms = {r["symbol"] for r in read_parquet_rows(out)}
    assert syms == {"A", "B"}  # raw p1 안 줘도 parquet 가 A 보존(180d drop 後 이력)


# ----------------------------------------------------------------------------- run_retention 통합(graceful)
_SCRIPT = Path(__file__).resolve().parents[2] / "scripts" / "run_retention.py"


def _load_script():
    spec = importlib.util.spec_from_file_location("run_retention", _SCRIPT)
    assert spec is not None and spec.loader is not None
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


def test_script_parquet_rollup_graceful_when_no_pyarrow(tmp_path: Path, capsys, monkeypatch):
    # pyarrow 미설치 모사 → graceful skip(배치 실패 안 함·exit 0). gzip retention 은 그대로.
    mod = _load_script()
    monkeypatch.setattr(mod, "pyarrow_available", lambda: False)
    reject_dir = tmp_path / "reject"
    reject_dir.mkdir()
    (reject_dir / "KR_2026-06-15.jsonl").write_text(
        json.dumps(_reject_rec("s1", "A", "2026-06-15T01:00:00+00:00")) + "\n", encoding="utf-8"
    )
    ts = time.time() - 107 * 86400
    os.utime(reject_dir / "KR_2026-06-15.jsonl", (ts, ts))
    rc = mod.main([
        "--mode", "counterfactual", "--today", "2026-09-30",
        "--log-root", str(tmp_path / "logs"), "--state-root", str(tmp_path / "state"),
        "--reject-dir", str(reject_dir), "--parquet-rollup", "--apply",
    ])
    assert rc == 0
    out = capsys.readouterr().out
    assert "pyarrow 미설치" in out
    assert not (reject_dir / REJECT_PARQUET_NAME).exists()  # parquet 미생성
    # gzip retention 은 그대로 적용(107d>90d 압축)
    assert (reject_dir / "KR_2026-06-15.jsonl.gz").exists()


def test_script_parquet_rollup_writes_when_pyarrow(tmp_path: Path):
    pytest.importorskip("pyarrow")
    mod = _load_script()
    reject_dir = tmp_path / "reject"
    reject_dir.mkdir()
    (reject_dir / "KR_2026-09-29.jsonl").write_text(  # 최근(미압축 유지)
        json.dumps(_reject_rec("s1", "A", "2026-09-29T01:00:00+00:00")) + "\n", encoding="utf-8"
    )
    rc = mod.main([
        "--mode", "counterfactual", "--today", "2026-09-30",
        "--log-root", str(tmp_path / "logs"), "--state-root", str(tmp_path / "state"),
        "--reject-dir", str(reject_dir), "--parquet-rollup", "--apply",
    ])
    assert rc == 0
    assert (reject_dir / REJECT_PARQUET_NAME).exists()
