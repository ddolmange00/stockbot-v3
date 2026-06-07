#!/usr/bin/env python3
"""PreToolUse(Bash) hook — 비밀 유출·파괴적 명령·engine 무결성 훼손 기계 차단 (무인 /goal 안전망).

집행만 한다 — 보안 규칙 SSOT 는 `.claude/rules/security.md` / `aibrain/PROFILE.yaml`.
대표님 "전면 무인 /goal" 결정상, 사람 눈 없는 사이클에서 이 hook 이 유일 방어선이 된다.
목표 = **흔한 사고 방지**(완벽한 sandbox 아님 — 모델은 security.md 로 비밀출력 금지가 1차, 이건 백스톱).

계약(공식 Claude Code hooks): stdin=JSON(tool_name/tool_input.command), 차단=stdout
`hookSpecificOutput.permissionDecision="deny"` + exit 0. **fail-open**: 예외는 allow(통과).
system python3(3.9) stdlib 만.
"""
from __future__ import annotations

import json
import re
import shlex
import sys

# 비밀 변수명(env/PROFILE 키 표면).
_SECRET_VARS = (
    r"KIS_APP_KEY|KIS_APP_SECRET|KIS_ACCOUNT_NO|DISCORD_TOKEN|TELEGRAM_BOT_TOKEN"
    r"|TELEGRAM_CHAT_ID|KRX_ID|KRX_PW|NAVER_CLIENT_ID|NAVER_CLIENT_SECRET"
    r"|DART_API_KEY|BOK_API_KEY"
)
# env/*.env (단 *.example 제외) — 비밀 파일 표면.
_ENV_SECRET = r"env/[A-Za-z0-9_./-]*\.env(?!\.example)"
# 비밀 파일 내용을 출력/로드하는 verb (bare python 은 제외 — `--env-file` 정상사용 false-block 방지;
# 인라인 인터프리터(`python -c`)는 아래서 별도 차단).
_LEAK_VERB = (
    r"cat|bat|less|more|head|tail|nl|tac|xxd|od|strings|hexdump|base64|base32|rev"
    r"|grep|egrep|fgrep|rg|ag|ack|sed|awk|cut|sort|uniq|paste|tr|fold|column"
    r"|vi|vim|view|nano|emacs|source|tee|cp|mv|dd"
)


def _deny(reason: str) -> None:
    sys.stdout.write(json.dumps({
        "hookSpecificOutput": {
            "hookEventName": "PreToolUse",
            "permissionDecision": "deny",
            "permissionDecisionReason": reason,
        }
    }))
    sys.exit(0)


def _segments(cmd: str) -> list[str]:
    return re.split(r"[;|&\n]+", cmd)


def _destructive(cmd: str) -> str | None:
    """파괴적 명령을 토큰 기반으로 탐지(플래그 순서/분리/대문자 무관)."""
    for seg in _segments(cmd):
        seg = seg.strip()
        if not seg:
            continue
        try:
            toks = shlex.split(seg)
        except ValueError:
            toks = seg.split()
        if not toks:
            continue
        base = toks[0].rsplit("/", 1)[-1]
        short = "".join(t[1:] for t in toks if re.fullmatch(r"-[A-Za-z]+", t))
        longs = {t for t in toks if t.startswith("--")}
        if base == "rm":
            recursive = "r" in short or "R" in short or "--recursive" in longs
            force = "f" in short or "--force" in longs
            if recursive and force:
                return "rm -rf 류(재귀+강제) 금지(.claude/rules/security.md). 개별 파일만 명시 삭제."
        if base == "git" and len(toks) > 1 and toks[1] == "reset" and "--hard" in toks:
            return "git reset --hard 금지(작업 유실). git restore/stash 사용."
        if base == "git" and len(toks) > 1 and toks[1] == "clean" and (
            "f" in short or "--force" in longs
        ):
            return "git clean -f 금지(untracked 유실)."
        if base == "find" and "-delete" in toks:
            return "find -delete 금지(대량 삭제 위험)."
    return None


def main() -> None:
    try:
        data = json.load(sys.stdin)
    except Exception:
        sys.exit(0)  # fail-open
    if data.get("tool_name") != "Bash":
        sys.exit(0)
    cmd = (data.get("tool_input") or {}).get("command", "")
    if not isinstance(cmd, str) or not cmd:
        sys.exit(0)
    try:
        # 1) 파괴적 명령
        d = _destructive(cmd)
        if d:
            _deny(d)
        # 2) engine 무결성 baseline 재생성 차단(MANIFEST 재생성 = tamper 탐지 무력화)
        if re.search(r"manifest\.py\b[^|;&]*--generate", cmd):
            _deny("manifest.py --generate = engine 무결성 baseline 재생성. owner 승인 경계(T1).")
        # 3) env/*.env 비밀 파일 읽기/로드(verb + 비밀경로 동시)
        if re.search(rf"\b(?:{_LEAK_VERB})\b", cmd) and re.search(_ENV_SECRET, cmd):
            _deny("env/*.env 비밀 파일 출력/복사/로드 금지(.claude/rules/security.md). .env.example 만 허용.")
        # 4) 인라인 인터프리터로 env 비밀 읽기
        if re.search(rf"\b(?:python3?|ruby|node|perl)\b.*-[ce]\b.*{_ENV_SECRET}", cmd) or \
           re.search(r"open\([^)]*env/[^)]*\.env", cmd):
            _deny("인라인 코드로 env 비밀 파일 읽기 금지.")
        # 5) 비밀 변수 출력
        if re.search(rf"(?:echo|printf|printenv|export|declare)\b[^|;&]*(?:{_SECRET_VARS})", cmd):
            _deny("KIS/DISCORD/TELEGRAM/KRX/NAVER/DART/BOK 비밀 변수 출력 금지.")
        # 6) 전체 환경/셸 변수 덤프
        if re.search(r"(?:^|[;|&]\s*)(?:env|printenv|set|export|declare\s+-[A-Za-z]*[px])\s*(?:$|[|;&])", cmd):
            _deny("전체 환경/셸 변수 덤프 금지(비밀 노출 가능).")
        # 7) env/*.env git add/commit
        if re.search(rf"git\s+(?:add|commit)\b[^|;&]*{_ENV_SECRET}", cmd):
            _deny("env/*.env 커밋 금지(.gitignore 가 제외해야 함).")
    except Exception:
        sys.exit(0)  # 정규식/shlex 오류 = fail-open
    sys.exit(0)


if __name__ == "__main__":
    main()
