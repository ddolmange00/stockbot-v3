#!/usr/bin/env python3
"""PreToolUse(Bash|PowerShell) hook — 저장소 안 Python 인터프리터 실행 차단.

정민님 2026-10-11 결정(AGENTS.md §5): 개발 Python = 저장소 밖 `C:\\stock\\venv-dev\\Scripts\\python.exe`.
이유: 러너의 컷오버 가드(`rust/stock-host/src/cutover.rs` `role_of`)는 이미지가 저장소(legacy_root) 아래인
인터프리터를 구 매매 데몬으로 센다 — 서빙 중 15초 표본마다 다시 세어, 개발 세션이 저장소 `.venv` 로 pytest 를
돌리는 동안 runtime·execd 가 READY 를 잃고 신규 진입이 막힌다(부팅 순간이면 부팅 거부). 가드는 그대로 두고
인터프리터를 저장소 밖으로 옮긴다.

차단: 명령 조각의 실행 위치(첫 토큰, 환경 변수 대입·`&`·`call`·`exec` 뒤)에 저장소 `.venv` 의
python/pythonw/pytest/py 가 오는 경우, `uv run`(프로젝트 `.venv` 를 쓴다). 검색·출력처럼 경로 문자열만
언급하는 명령(grep/rg/cat 등)은 통과한다.

계약: stdin=JSON(tool_name, tool_input.command), 차단 = stdout hookSpecificOutput.permissionDecision="deny"
+ exit 0. fail-open(예외는 통과). stdlib 만.
"""
from __future__ import annotations

import json
import re
import sys

_VENV_EXE = re.compile(
    r"""^["']?(?:[A-Za-z]:)?[^\s"']*?(?:^|[\\/])\.venv[\\/](?:Scripts|bin)[\\/]"""
    r"""(?:python|pythonw|python3|pytest|py)(?:\.exe)?["']?$""",
    re.IGNORECASE,
)
_ASSIGN = re.compile(r"^[A-Za-z_][A-Za-z0-9_]*=")
_PREFIX = {"&", "call", "exec", "env", "time", "nohup", "start", "cmd", "/c"}

_REASON = (
    "정민님 2026-10-11 결정(AGENTS.md §5): 개발 Python 은 저장소 밖 "
    r"C:\stock\venv-dev\Scripts\python.exe 를 쓴다(예: C:/stock/venv-dev/Scripts/python.exe -m pytest ...). "
    "저장소 .venv 의 인터프리터는 러너 컷오버 가드가 구 매매 데몬으로 세어 Shadow 의 신규 진입을 막는다."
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


def _in_this_repo(token: str) -> bool:
    """A relative venv path runs this checkout's (or a worktree's) venv; an absolute one counts only when it is
    this repository's — another project's venv is outside the runner's legacy root."""
    path = token.strip("\"'")
    absolute = bool(re.match(r"^(?:[A-Za-z]:|/)", path))
    return (not absolute) or ("stockbot-v3" in path.replace("\\", "/").lower())


def _segments(cmd: str) -> list[str]:
    return [s for s in re.split(r"[;|&\n(){}]+|&&|\|\|", cmd) if s.strip()]


def violation(cmd: str) -> bool:
    """True when some command segment would start a repo-venv interpreter (or `uv run`)."""
    # `&` is the PowerShell call operator as well as a separator; split on the separators above
    # but keep a leading call operator visible by also scanning `& <exe>` forms directly.
    for match in re.finditer(r"(?:^|[;\n|]|&&|\|\|)\s*&\s*(\S+)", cmd):
        if _VENV_EXE.match(match.group(1)) and _in_this_repo(match.group(1)):
            return True
    for seg in _segments(cmd):
        toks = seg.strip().split()
        i = 0
        while i < len(toks) and (_ASSIGN.match(toks[i]) or toks[i].lower() in _PREFIX):
            i += 1
        if i >= len(toks):
            continue
        head = toks[i]
        if _VENV_EXE.match(head) and _in_this_repo(head):
            return True
        if head.lower() in {"uv", "uv.exe"} and i + 1 < len(toks) and toks[i + 1].lower() == "run":
            return True
    return False


def main() -> None:
    try:
        payload = json.load(sys.stdin)
    except Exception:
        sys.exit(0)  # fail-open
    if payload.get("tool_name") not in {"Bash", "PowerShell"}:
        sys.exit(0)
    cmd = (payload.get("tool_input") or {}).get("command") or ""
    try:
        if violation(cmd):
            _deny(_REASON)
    except Exception:
        sys.exit(0)  # fail-open
    sys.exit(0)


if __name__ == "__main__":
    main()
