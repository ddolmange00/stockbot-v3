#!/usr/bin/env python3
"""PreToolUse(Bash) hook — 비밀 유출·파괴적 명령 기계 차단 (무인 /goal 안전망).

집행만 한다 — 보안 규칙 SSOT 는 `.claude/rules/security.md` / `aibrain/PROFILE.yaml`.
대표님 "전면 무인 /goal" 결정상, 사람 눈 없는 사이클에서 이 hook 이 유일 방어선이 된다.

계약(공식 Claude Code hooks): stdin=JSON(tool_name/tool_input.command), 차단=stdout
`hookSpecificOutput.permissionDecision="deny"` + exit 0. **fail-open**: 어떤 예외든 allow(통과).
패턴은 비밀 표면만 좁게(오탐 마비 방지) — 일반 grep/Read/pytest 는 건드리지 않는다.
system python3(3.9)에서도 동작하도록 stdlib 만 사용.
"""
from __future__ import annotations

import json
import re
import sys

# 비밀 변수명(env/PROFILE 의 키 표면). 출력(echo/printenv/env|)되면 차단.
_SECRET_VARS = (
    r"KIS_APP_KEY|KIS_APP_SECRET|KIS_ACCOUNT_NO|DISCORD_TOKEN|TELEGRAM_BOT_TOKEN"
    r"|TELEGRAM_CHAT_ID|KRX_ID|KRX_PW|NAVER_CLIENT_ID|NAVER_CLIENT_SECRET"
    r"|DART_API_KEY|BOK_API_KEY"
)
_DUMP = r"cat|bat|less|more|head|tail|nl|tac|xxd|od|strings"
# env/*.env 단, *.example 은 화이트리스트(negative lookahead).
_ENV_SECRET = r"env/[^\s'\";|&]*\.env(?!\.example)"

_RULES = [
    (r"\brm\s+-[a-zA-Z]*r[a-zA-Z]*f|\brm\s+-[a-zA-Z]*f[a-zA-Z]*r",
     "rm -rf 금지(.claude/rules/security.md). 의도한 삭제는 개별 파일만 명시."),
    (r"git\s+reset\s+--hard",
     "git reset --hard 금지(작업 유실). git restore/stash 사용."),
    (r"git\s+clean\s+-[a-zA-Z]*f",
     "git clean -fd 금지(untracked 유실)."),
    (rf"(?:{_DUMP})\s+[^|;&]*{_ENV_SECRET}",
     "env/*.env 비밀 파일 출력 금지(.claude/rules/security.md). .env.example 만 허용."),
    (rf"(?:echo|printf|printenv)\b[^|;&]*(?:{_SECRET_VARS})",
     "KIS/DISCORD/TELEGRAM/KRX/NAVER/DART/BOK 비밀 변수 출력 금지."),
    (rf"\benv\b\s*\|\s*(?:{_DUMP}|grep|rg)",
     "env | <dump> 전체 환경변수 출력 금지(비밀 노출)."),
    (rf"git\s+(?:add|commit)\b[^|;&]*{_ENV_SECRET}",
     "env/*.env 커밋 금지(.gitignore 가 제외해야 함)."),
]


def _deny(reason: str) -> None:
    sys.stdout.write(json.dumps({
        "hookSpecificOutput": {
            "hookEventName": "PreToolUse",
            "permissionDecision": "deny",
            "permissionDecisionReason": reason,
        }
    }))
    sys.exit(0)


def main() -> None:
    try:
        data = json.load(sys.stdin)
    except Exception:
        sys.exit(0)  # fail-open: 파싱 실패 = 통과
    if data.get("tool_name") != "Bash":
        sys.exit(0)
    cmd = (data.get("tool_input") or {}).get("command", "")
    if not isinstance(cmd, str) or not cmd:
        sys.exit(0)
    try:
        for pattern, reason in _RULES:
            if re.search(pattern, cmd):
                _deny(reason)
    except Exception:
        sys.exit(0)  # 정규식 오류 등 = fail-open
    sys.exit(0)


if __name__ == "__main__":
    main()
