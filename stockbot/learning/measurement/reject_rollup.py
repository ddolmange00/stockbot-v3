"""flow D4 후속 — reject_records jsonl → parquet 롤업 (graceful-optional·pyarrow 선택 의존).

reject ``KR_<date>.jsonl`` 파티션을 컬럼나 parquet 로 **누적 집계**(verdict/edge 쿼리 효율 + 180d raw drop 前
이력 보존). owner 결정(2026-06-29)=retention 압축은 gzip(dep-free), parquet 롤업은 **pyarrow 선택 의존**
(미설치 시 graceful skip — gzip retention 은 그대로 적용). 누적+dedup(scan_id,symbol,reject_time)로 raw 삭제
(180d) 후에도 parquet 가 이력 보존한다(매 배치 raw→parquet 통과 → 압축/삭제 前 포착).

순수 절반(build_reject_rows/merge_dedup/_flatten_record)은 pyarrow 무관·결정론·단위테스트. parquet I/O 절반
(read/write_parquet_rows·rollup_reject_to_parquet)만 pyarrow 필요(호출부가 ``pyarrow_available()`` 선체크).
"""
from __future__ import annotations

import json
from pathlib import Path
from typing import Any

from stockbot.shared.utils.atomic_json import read_jsonl

# reject 관측의 고유 키(같은 scan 의 같은 종목·같은 reject 시점 = 1 행).
_DEDUP_KEYS = ("scan_id", "symbol", "reject_time")
REJECT_PARQUET_NAME = "reject_records.parquet"


def pyarrow_available() -> bool:
    """parquet I/O 가능 여부(pyarrow 설치). owner gzip-우선 결정이라 기본 미설치 → 롤업 graceful skip."""
    try:
        import pyarrow
        import pyarrow.parquet  # noqa: F401
    except ImportError:
        return False
    return True


def _flatten_record(rec: dict[str, Any]) -> dict[str, Any]:
    """중첩(dict/list) 값을 JSON 문자열로 — parquet 컬럼은 스칼라(str/num/bool/null)만(스키마 추론 안정)."""
    out: dict[str, Any] = {}
    for k, v in rec.items():
        out[k] = json.dumps(v, ensure_ascii=False, sort_keys=True) if isinstance(v, (dict, list)) else v
    return out


def build_reject_rows(jsonl_paths: list[Path]) -> list[dict[str, Any]]:
    """reject jsonl 파티션들 → flat dict rows. 비-dict 라인 skip. 손상 JSON 라인은 read_jsonl 이 raise(무결성)."""
    rows: list[dict[str, Any]] = []
    for p in jsonl_paths:
        for rec in read_jsonl(p):
            if isinstance(rec, dict):
                rows.append(_flatten_record(rec))
    return rows


def _dedup_key(row: dict[str, Any]) -> tuple:
    return tuple(row.get(k) for k in _DEDUP_KEYS)


def merge_dedup(existing: list[dict], new: list[dict]) -> list[dict]:
    """기존(parquet) + 신규(jsonl) union·dedup(scan_id,symbol,reject_time)·결정론 정렬. **first-wins**(기존
    parquet 행 보존 — raw 삭제돼도 이력 유지). 정렬 = dedup key(결정론)."""
    by_key: dict[tuple, dict] = {}
    for row in existing:  # 기존 먼저(보존·first-wins)
        by_key.setdefault(_dedup_key(row), row)
    for row in new:
        by_key.setdefault(_dedup_key(row), row)
    return [
        by_key[k]
        for k in sorted(by_key, key=lambda t: tuple("" if x is None else str(x) for x in t))
    ]


def read_parquet_rows(path: Path) -> list[dict]:
    """기존 parquet → rows(없으면 []). pyarrow 필수(호출부가 available 선체크)."""
    if not path.exists():
        return []
    import pyarrow.parquet as pq

    return pq.read_table(path).to_pylist()


def write_parquet_rows(rows: list[dict], path: Path) -> int:
    """rows → parquet(원자적 .tmp→rename). pyarrow 필수. 반환=행수."""
    import pyarrow as pa
    import pyarrow.parquet as pq

    path.parent.mkdir(parents=True, exist_ok=True)
    table = pa.Table.from_pylist(rows)
    tmp = path.with_name(path.name + ".tmp")
    pq.write_table(table, tmp)
    tmp.replace(path)
    return len(rows)


def rollup_reject_to_parquet(jsonl_paths: list[Path], out_path: Path) -> int:
    """jsonl 파티션 rows + 기존 parquet 누적·dedup → parquet write. 반환=총 행수. pyarrow 필수."""
    merged = merge_dedup(read_parquet_rows(out_path), build_reject_rows(jsonl_paths))
    return write_parquet_rows(merged, out_path)


__all__ = [
    "REJECT_PARQUET_NAME",
    "build_reject_rows",
    "merge_dedup",
    "pyarrow_available",
    "read_parquet_rows",
    "rollup_reject_to_parquet",
    "write_parquet_rows",
]
