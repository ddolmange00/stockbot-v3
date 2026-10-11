"""E2 (d) 진입 시점 후보 파일 — E1 후보에서 진입 트리거만 신호 세션 종가로 바꾼다(사전등록 E2 §3 (d), 결과 전에 고정).

    C:/stock/venv-dev/Scripts/python.exe -I -X utf8 scripts/research/e2_candidates.py [<root>]   # 기본 data/research/l2-e1

* R0 카탈로그 대조(variant N1A2: 다음 세션 시가) → `AT_CLOSE`(결정 세션 T 종가), variant `CLA2`.
* T3 쌍(A5 T3 · A8 T3 · E1 · E2 · E3 T3): `T3_NEXT_SESSION`(확인 다음 세션 DAY LIMIT) → `CLOSE_CONFIRM`(확인 종가), variant `CLOSE`.
* T6 쌍(E4 · F3 · E3 T6): `T6_ONE_SHOT`(준비 다음 세션 한 번) → `AT_CLOSE`(신호 봉 종가), variant `CLOSE`.
나머지 칸(E·X·대기·쿨다운)은 그대로 — 같은 신호, 진입만 다르다. 기준 = E1 M0C8 실행의 같은 (종목, 결정일, 쌍) 행.
산출 = <root>/candidates_KR.e2d.parquet (+ .summary.json); E1′ 기준이면 root = data/research/l2-e1p(E1 사전등록 v2.3 §10-6).
"""

from __future__ import annotations

import hashlib
import json
import sys
from pathlib import Path

import pyarrow as pa
import pyarrow.compute as pc
import pyarrow.parquet as pq

REPO = Path(__file__).resolve().parents[2]
OUT = REPO / "data" / "research" / "l2-e1"
SOURCE = OUT / "candidates_KR.parquet"
TARGET = OUT / "candidates_KR.e2d.parquet"
T3_PAIRS = ("A5_HIGH_TIGHT_FLAG:T3", "A8_STAGE2_WEEKLY:T3", "E1_SPRING:T3", "E2_FAILED_BREAKDOWN:T3",
            "E3_CRR_RECLAIM:T3")
T6_PAIRS = ("E4_RSI2_OVERSOLD:T6", "F3_GAPDOWN_RECLAIM:T6", "E3_CRR_RECLAIM:T6")


def swapped(t: pa.Table, trigger: str, variant: str) -> pa.Table:
    """같은 행, 트리거·variant·candidate_id 만 바꾼다."""
    ids = [f"{s}|{variant}|{i}|{d}" for s, i, d in zip(t["source"].to_pylist(), t["instrument"].to_pylist(),
                                                         t["decided"].to_pylist(), strict=True)]
    t = t.set_column(t.schema.get_field_index("candidate_id"), "candidate_id", pa.array(ids, pa.string()))
    t = t.set_column(t.schema.get_field_index("variant"), "variant", pa.array([variant] * t.num_rows, pa.string()))
    return t.set_column(t.schema.get_field_index("trigger"), "trigger", pa.array([trigger] * t.num_rows, pa.string()))


def main() -> None:
    global OUT, SOURCE, TARGET
    if len(sys.argv) > 1:
        OUT = Path(sys.argv[1])
        SOURCE, TARGET = OUT / "candidates_KR.parquet", OUT / "candidates_KR.e2d.parquet"
    t = pq.read_table(SOURCE)
    catalog_r0 = pc.and_(pc.starts_with(t["source"], "R0_"),
                         pc.and_(pc.match_substring(t["source"], ":"), pc.equal(t["variant"], "N1A2")))
    parts = {
        "R0_N1A2->AT_CLOSE": swapped(t.filter(catalog_r0), "AT_CLOSE", "CLA2"),
        "T3->CLOSE_CONFIRM": swapped(t.filter(pc.is_in(t["source"], value_set=pa.array(T3_PAIRS))),
                                     "CLOSE_CONFIRM", "CLOSE"),
        "T6->AT_CLOSE": swapped(t.filter(pc.is_in(t["source"], value_set=pa.array(T6_PAIRS))), "AT_CLOSE", "CLOSE"),
    }
    out = pa.concat_tables(parts.values())
    tmp = TARGET.with_suffix(".parquet.partial")
    pq.write_table(out, tmp, compression="zstd")
    tmp.replace(TARGET)
    digest = hashlib.sha256(TARGET.read_bytes()).hexdigest()
    summary = {"schema": "l2_candidates.v1", "derived_from": SOURCE.name,
               "source_sha256": hashlib.sha256(SOURCE.read_bytes()).hexdigest(),
               "preregistration": "docs/research/2026-10-11-e2-regime-entry-management/PREREGISTRATION.md §3 (d)",
               "parts": {k: v.num_rows for k, v in parts.items()}, "rows": out.num_rows, "output_sha256": digest}
    TARGET.with_suffix(".summary.json").write_text(json.dumps(summary, indent=1), encoding="utf-8")
    print(json.dumps(summary, indent=1))


if __name__ == "__main__":
    main()
