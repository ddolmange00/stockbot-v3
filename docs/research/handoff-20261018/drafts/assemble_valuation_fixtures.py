#!/usr/bin/env python3
"""T4.8 초안 — `pipeline.rs` 가 `SB6_NATIVE_VALUATION_FIXTURE_DIR` 로 내보낸 문서를 저장소 fixture 로 조립한다.

    C:/stock/venv-dev/Scripts/python.exe -X utf8 -I assemble_valuation_fixtures.py \\
        --export-dir <%TEMP%\\sb6-valuation-…> --fixtures rust/stock-analysis/tests/fixtures [--check]

내보내기(stock-analysis `tests/pipeline.rs` `export_valuation_fixture`, 각각 serde_json 압축 배열 = 문서 목록):

| 내보낸 파일 | 쓰는 시험 | → 저장소 fixture |
|---|---|---|
| ``normal.json``(1: VALUE) | ``valuation_pins_annual_income_quarter_equity_and_actual_share_reference_separately`` | ``valuation_input_cases.json`` documents[0] |
| ``invalid.json``(3: FOREIGN·OVERFLOW·UNKNOWN_SCOPE) | ``native_currency_conflict_and_scaled_denominator_overflow_are_not_normal_values`` | 같은 파일 documents[1:] |
| ``reference-metadata.json``(2: SOURCE_WAVG·SOURCE_COMMON) | ``original_sec_share_metadata_survives_staging_schema_upgrade_and_native_valuation`` | ``reference_metadata_documents.json`` documents |
| ``piotroski_account_period_documents.json`` | ``original_account_durations_exclusions_and_both_pins_survive_native_pipeline`` | 받는 fixture 없음(저장소 어디도 안 읽음) — 버린다 |

조립 규칙(2026-10-03 6eb960682 의 커밋된 바이트에서 거꾸로 읽음):
* 겉 칸(schema·scope / schema·producer)은 **지금 저장소 파일의 값을 그대로** 쓴다 — 바뀌는 것은 documents 뿐.
* 문서 순서 = 내보낸 순서(normal 다음 invalid). 문서 안 키 순서는 serde 출력 그대로(이미 정렬됨) — 다시 정렬하지 않는다.
* ``valuation_input_cases.json`` = 압축 한 줄(``,``·``:`` 뒤 공백 없음), 한글 그대로(``ensure_ascii=False``), **끝 줄바꿈 없음**.
* ``reference_metadata_documents.json`` = 들여쓰기 2, 한글 그대로, 끝 줄바꿈 하나(LF — 작업 트리 CRLF 는 git 변환).
* 문서 안 ``input_receipt.source_utf8``·``sha256`` 은 문자열이라 다시 써도 바이트가 같다(시험이 sha256 을 다시 잰다).
* ``--check`` = 쓰지 않고, 만들 내용이 지금 파일과 같은지(파싱 비교)·다르면 문서별 다른 최상위 키만 출력.
쓰기 대상은 위 두 파일뿐. 확인 = ``pytest tests/unit/test_valuation_inputs.py tests/unit/test_reference_valuation_metadata.py``.
"""

from __future__ import annotations

import argparse
import json
import sys
from pathlib import Path

CASES = "valuation_input_cases.json"
REFERENCE = "reference_metadata_documents.json"


def load_list(path: Path) -> list[dict]:
    docs = json.loads(path.read_text(encoding="utf-8"))
    if not isinstance(docs, list) or not all(isinstance(d, dict) for d in docs):
        raise SystemExit(f"{path}: 문서 배열이 아님")
    return docs


def symbols(docs: list[dict]) -> list[str]:
    return [d.get("identity", {}).get("symbol") for d in docs]


def diff_docs(old: list[dict], new: list[dict]) -> list[str]:
    out = []
    if symbols(old) != symbols(new):
        out.append(f"종목 순서 {symbols(old)} → {symbols(new)}")
    for o, n in zip(old, new):
        keys = sorted({k for k in set(o) | set(n) if o.get(k) != n.get(k)})
        if keys:
            out.append(f"{n.get('identity', {}).get('symbol')}: {', '.join(keys)}")
    return out


def main(argv: list[str] | None = None) -> int:
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("--export-dir", required=True)
    p.add_argument("--fixtures", required=True, help="rust/stock-analysis/tests/fixtures")
    p.add_argument("--check", action="store_true")
    args = p.parse_args(argv)
    exp, fx = Path(args.export_dir), Path(args.fixtures)

    normal, invalid = load_list(exp / "normal.json"), load_list(exp / "invalid.json")
    if symbols(normal) != ["VALUE"] or symbols(invalid) != ["FOREIGN", "OVERFLOW", "UNKNOWN_SCOPE"]:
        raise SystemExit(f"내보낸 종목이 예상과 다름: {symbols(normal)} {symbols(invalid)} — 시험이 바뀌었는지 먼저 확인")
    reference = load_list(exp / "reference-metadata.json")

    cur_cases = json.loads((fx / CASES).read_text(encoding="utf-8"))
    cur_ref = json.loads((fx / REFERENCE).read_text(encoding="utf-8"))
    new_cases = {"schema": cur_cases["schema"], "scope": cur_cases["scope"], "documents": normal + invalid}
    new_ref = {"schema": cur_ref["schema"], "producer": cur_ref["producer"], "documents": reference}

    changed = 0
    for name, cur, new in ((CASES, cur_cases, new_cases), (REFERENCE, cur_ref, new_ref)):
        if cur == new:
            print(f"{name}: 같음")
            continue
        changed += 1
        print(f"{name}: 다름")
        for line in diff_docs(cur["documents"], new["documents"]):
            print(f"  {line}")
    if args.check:
        return 1 if changed else 0

    (fx / CASES).write_text(
        json.dumps(new_cases, ensure_ascii=False, separators=(",", ":")), encoding="utf-8", newline="\n"
    )
    (fx / REFERENCE).write_text(
        json.dumps(new_ref, ensure_ascii=False, indent=2) + "\n", encoding="utf-8", newline="\n"
    )
    print("썼음:", fx / CASES, fx / REFERENCE)
    return 0


if __name__ == "__main__":
    sys.exit(main())
