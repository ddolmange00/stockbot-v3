#!/usr/bin/env python3
"""PreToolUse(Edit|Write|MultiEdit) hook — 실거래 위험코드 *도입* 기계 차단(defense-in-depth).

CRYPTO_PROJECT/.claude/hooks/pretooluse_safety_gate.py 흡수·STOCKBOT 맞춤(2026-06-27).
STOCKBOT 실거래는 'env 키 교체 + ENABLE_TRADING 플립'으로만(구조 불변·security.md) — 코드에 실거래
플립/시크릿을 *하드코딩*하면 boot guard(런타임) 앞단에서 막아야 한다. boot guard 는 런타임,
이 hook 은 **코드 도입 시점**(편집 전). 기존 guard_bash_secrets(시크릿 *출력*)·
guard_protected_paths(env/ *편집*)와 다른 레이어 = 시크릿/플립의 *코드 도입*.

DENY(positive-match only):
  * ENABLE_TRADING 에 truthy 리터럴 하드코딩 대입 (현행 실행코드 trade/·us_trade/·scripts/ .py) — 현재 코드는
    전부 os.environ/get_bool env read 이므로 false-positive 0.
  * KIS/DISCORD/TELEGRAM 등 시크릿 변수에 실값 리터럴 대입 (any file·placeholder 제외).

fail-OPEN(hook 버그가 정상작업을 막지 않게). trade-inert. system python3 stdlib 만.
계약: stdin tool_input.{file_path,new_string,content,edits} → 차단 시 permissionDecision="deny" + exit 0.
Rollback: settings.json PreToolUse 에서 이 블록 제거 또는 파일 삭제(런타임 동작 무변).
"""
from __future__ import annotations

import json
import os
import re
import sys

_CODE_SCOPE = ("trade/", "us_trade/", "scripts/")

# ENABLE_TRADING 에 truthy 리터럴 직접 대입(env read 아님). 대문자 env키명을 변수로 박는 경우.
_ENABLE_TRADING_HARDCODE = re.compile(
    r"\bENABLE_TRADING\b\s*=\s*(?:True\b|['\"](?:true|1|yes|on)['\"])", re.IGNORECASE)
# 시크릿 변수에 실값 리터럴 대입.
_SECRET_LITERAL = re.compile(
    r"\b(?:KIS_APP_KEY|KIS_APP_SECRET|KIS_ACCOUNT_NO|DISCORD_TOKEN|TELEGRAM_BOT_TOKEN"
    r"|NAVER_CLIENT_SECRET|DART_API_KEY|BOK_API_KEY|APP_?SECRET|APP_?KEY)\b"
    r"\s*[:=]\s*['\"]([A-Za-z0-9/+_\-]{12,})['\"]", re.IGNORECASE)
_PLACEHOLDER = re.compile(
    r"your|x{3,}|example|placeholder|changeme|dummy|fake|redacted|sample|test", re.IGNORECASE)


def _deny(reason: str) -> None:
    print(json.dumps({
        "hookSpecificOutput": {
            "hookEventName": "PreToolUse",
            "permissionDecision": "deny",
            "permissionDecisionReason": reason,
        }
    }))
    sys.exit(0)


def _rel(fp: str, root: str):
    if not fp:
        return None
    real = os.path.realpath(fp)
    base = os.path.realpath(root) + os.sep
    return real[len(base):].replace(os.sep, "/") if real.startswith(base) else None


def main() -> None:
    data = json.loads(sys.stdin.read() or "{}")
    if data.get("tool_name") not in ("Edit", "Write", "MultiEdit"):
        sys.exit(0)
    ti = data.get("tool_input", {}) or {}
    root = os.environ.get("CLAUDE_PROJECT_DIR") or os.getcwd()
    rel = _rel(ti.get("file_path") or ti.get("filePath") or "", root)
    in_scope = rel is not None and rel.endswith(".py") and rel.startswith(_CODE_SCOPE)

    chunks = []
    for k in ("new_string", "content", "file_text"):
        if ti.get(k):
            chunks.append(str(ti[k]))
    for e in ti.get("edits") or []:
        if isinstance(e, dict) and e.get("new_string"):
            chunks.append(str(e["new_string"]))
    proposed = "\n".join(chunks)
    if not proposed.strip():
        sys.exit(0)

    if in_scope and _ENABLE_TRADING_HARDCODE.search(proposed):
        _deny("Blocked: ENABLE_TRADING 에 truthy 리터럴 하드코딩 금지 — 실거래는 env 플립으로만 "
              "(security.md). 코드는 os.environ/get_bool 로 읽어야 한다.")
    for m in _SECRET_LITERAL.finditer(proposed):
        if not _PLACEHOLDER.search(m.group(1)):
            _deny("Blocked: 시크릿 실값 리터럴 하드코딩 금지 — env(os.environ)로만 읽어라 "
                  "(security.md). 테스트는 dummy/fake/test 값 사용.")
    sys.exit(0)


if __name__ == "__main__":
    try:
        main()
    except SystemExit:
        raise
    except Exception as exc:  # fail-open: never block on a hook bug
        print(f"[guard_live_trading_code] internal error: {exc}", file=sys.stderr)
        sys.exit(0)
