#!/usr/bin/env python3
"""env 파일의 **선언된 키가 실제로 파싱되는지** 감사한다 (값은 절대 출력하지 않는다).

**왜 필요한가 — 실사고(2026-07-22 발견, SH-8.13)**: `KOSDAQ_INDEX_ISCD=1001` 이 앞 변수와
**같은 줄에 붙어** 있어 파서가 읽지 못했다. 결과 = `kosdaq_index_iscd=None` → KOSDAQ regime
feed 미구성 → **코스닥 종목이 코스피 레짐으로 판정**. 코드는 정상이었고 env 표기만 깨졌는데,
**아무도 몰랐다** — 조용히 None 이 되면 기능이 통째로 꺼져도 로그 한 줄 안 남는다.

같은 병의 클래스를 잡는다:
  · 한 줄에 `KEY=` 가 2개 이상  → 뒤쪽 키가 앞 값에 먹힘
  · 선언했으나 파싱 결과 None   → 위 원인 또는 따옴표·공백 깨짐
  · 코드가 읽는데 env 에 없음   → 기능이 조용히 꺼짐(참고 출력)

**비밀 안전**: 값은 어떤 경로로도 출력하지 않는다. 키 이름·행번호·존재여부만 낸다.
"""
from __future__ import annotations

import argparse
import re
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))

from stockbot.shared.utils.env_loader import load_env
from stockbot.shared.utils.process_probe import configure_utf8_stdio

# 줄머리 키 = 실제로 파서가 잡아야 하는 선언. 줄 중간 키 = 앞 값에 먹혔거나 URL 쿼리스트링
# 같은 값의 일부일 수 있으므로 **구분해서** 판정한다(구분 없이 세면 거짓 양성이 섞인다).
_HEAD_KEY_RE = re.compile(r"^(?:export\s+)?([A-Z][A-Z0-9_]{2,})=")
_MID_KEY_RE = re.compile(r"\s([A-Z][A-Z0-9_]{2,})=")


def audit(env_path: str) -> int:
    path = Path(env_path)
    if not path.exists():
        print(f"❌ 없음: {env_path}")
        return 1

    parsed = load_env(env_path)
    declared: list[tuple[str, int]] = []      # 줄머리 선언 = 파싱돼야 마땅한 것
    multi: list[tuple[int, str, list[str]]] = []   # (행, 줄머리키, 뒤에 먹힌 키들)

    for lineno, raw in enumerate(path.read_text(encoding="utf-8").splitlines(), 1):
        line = raw.strip()
        if not line or line.startswith("#"):
            continue
        head = _HEAD_KEY_RE.match(line)
        if not head:
            continue
        declared.append((head.group(1), lineno))
        mid = _MID_KEY_RE.findall(line)
        if mid:
            multi.append((lineno, head.group(1), mid))

    print(f"=== env 계약 감사: {env_path} (값 미출력) ===\n")

    bad = False
    if multi:
        bad = True
        print("⚠️ 줄머리 키 뒤에 다른 키가 붙어 있다 — 뒤쪽은 앞 값에 먹혀 파싱되지 않는다:")
        for lineno, head, mid in multi:
            print(f"    {lineno}행: {head}=... 뒤에 {', '.join(mid)} 가 붙음")
        print()

    # 파싱 실패(키 자체가 안 잡힘) 와 의도적 빈값을 구분한다 — 후자는 결함이 아닐 수 있다.
    # Settings 는 subscriptable 이 아니라 .get() 만 쓴다. 미파싱과 빈값을 sentinel 로 구별.
    _MISS = object()
    unparsed = [(k, i) for k, i in declared if parsed.get(k, _MISS) is _MISS]
    empty = [(k, i) for k, i in declared if parsed.get(k, _MISS) == ""]

    if unparsed:
        bad = True
        print("❌ 선언했으나 파서가 키를 못 잡음 — 그 기능은 조용히 꺼져 있다:")
        for k, i in unparsed:
            print(f"    {i}행  {k}")
        print()

    if empty:
        print("[참고] 빈 값으로 선언됨(의도적일 수 있음 — 소비자가 필수로 요구하면 결함):")
        for k, i in empty:
            print(f"    {i}행  {k}")
        print()

    print(f"선언 키 {len(declared)}개 · 미파싱 {len(unparsed)}개 · 빈값 {len(empty)}개 · "
          f"다중선언 행 {len(multi)}개")
    print("\n✅ 이상 없음" if not bad else "\n❌ 위 항목 수리 필요(env 변경은 owner 승인 사항)")
    return 1 if bad else 0


def main() -> int:
    configure_utf8_stdio()
    ap = argparse.ArgumentParser(description="env 선언 키가 실제로 파싱되는지 감사(값 미출력)")
    ap.add_argument("--env-file", default="env/trade.env")
    return audit(ap.parse_args().env_file)


if __name__ == "__main__":
    raise SystemExit(main())
