#!/usr/bin/env python3
"""PostToolUse hook — .py 편집 후 py_compile 자동검증 (편집 시점 문법오류 포착).

CRYPTO_PROJECT/.claude/hooks/posttooluse_pycheck.py 흡수·STOCKBOT 슬림화(2026-06-27):
CRYPTO 의 safety_invariant_check·md-placement 분기는 STOCKBOT 비해당이라 제거, **순수 py_compile** 만 남김.

PostToolUse 는 block 못 한다(도구 이미 실행됨) → 결과를 `additionalContext` 로 surface 해 lead 에게 알린다.
이는 완료게이트(ruff/pytest)의 *조기 백스톱* — 무거운 ruff/pytest 는 완료 시 lead 가 실행(여기선 안 함).
fail-open(hook 버그가 세션을 방해하지 않게). trade-inert(런타임/주문/리스크 무관).
계약(공식 Claude Code hooks): stdin=JSON(tool_name/tool_input.file_path). system python3 stdlib 만.
Rollback: settings.json 의 PostToolUse 블록 제거 또는 이 파일 삭제(런타임 동작 무변).
"""
from __future__ import annotations

import json
import os
import subprocess
import sys


def _emit(ctx: str) -> None:
    if ctx.strip():
        print(json.dumps({
            "hookSpecificOutput": {
                "hookEventName": "PostToolUse",
                "additionalContext": ctx.strip(),
            }
        }))
    sys.exit(0)


def main() -> None:
    data = json.loads(sys.stdin.read() or "{}")
    if data.get("tool_name") not in ("Edit", "Write", "MultiEdit"):
        sys.exit(0)
    ti = data.get("tool_input", {}) or {}
    fp = ti.get("file_path") or ti.get("filePath") or ""
    if not fp.endswith(".py") or not os.path.isfile(fp):
        sys.exit(0)
    result = subprocess.run(
        [sys.executable, "-m", "py_compile", fp],
        capture_output=True, text=True,
    )
    if result.returncode != 0:
        _emit(f"⚠️ py_compile FAILED — {os.path.basename(fp)}:\n{result.stderr.strip()[:800]}")
    sys.exit(0)


if __name__ == "__main__":
    try:
        main()
    except SystemExit:
        raise
    except Exception as exc:  # never disrupt the session on a hook bug
        print(f"[posttooluse_pycheck] internal error: {exc}", file=sys.stderr)
        sys.exit(0)
