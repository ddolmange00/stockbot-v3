#!/usr/bin/env python3
"""PreToolUse(Bash|PowerShell) hook — an agent session never releases a kill or resumes a paused account.

AGENTS.md §2: 킬 해제는 정민님의 명시 승인 사안이다. `stockctl release|resume` (2026-10-11 wk/2a-paper,
read-before-send of the control revision + IMP-60 evidence) is for a person at a terminal; an agent could run it
non-interactively under the owner's Windows account (safety audit of wk/2a-paper, 2026-10-11). This hook denies it
in every Claude session of this project. `stockctl kill|pause` (risk-reducing) and every other verb pass.

Contract: stdin = JSON (tool_name, tool_input.command); deny = stdout hookSpecificOutput.permissionDecision="deny"
+ exit 0; fail-open on errors (stdlib only), like the other guards here.
"""
from __future__ import annotations

import json
import re
import sys

_STOCKCTL = re.compile(r"""^["'&]*(?:[^\s"']*[\\/])?stockctl(?:\.exe)?["']?$""", re.IGNORECASE)
_REFUSED_VERBS = {"release", "resume"}

_REASON = (
    "킬 해제·재개(stockctl release|resume)는 정민님 사안이다(AGENTS.md §2) — 에이전트 세션은 실행하지 않는다. "
    "필요하면 정민님께 상황·근거와 함께 명령을 보여 드리고, 정민님이 터미널에서 직접 실행한다. "
    "stockctl kill|pause(위험을 줄이는 쪽)는 막지 않는다."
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


_ASSIGN = re.compile(r"^[A-Za-z_][A-Za-z0-9_]*=")
_PREFIX = {"&", "call", "exec", "env", "time", "nohup", "start", "cmd", "/c"}


def violation(cmd: str) -> bool:
    """True when a command segment RUNS stockctl (its command position) with a release or resume verb;
    a search or log line that only mentions the words passes."""
    for seg in re.split(r"[;|\n]+|&&|\|\|", cmd):
        toks = seg.strip().split()
        i = 0
        while i < len(toks) and (_ASSIGN.match(toks[i]) or toks[i].lower() in _PREFIX):
            i += 1
        if i < len(toks) and _STOCKCTL.match(toks[i].lstrip("&")):
            rest = [t.strip("\"'").lower() for t in toks[i + 1:]]
            if any(t in _REFUSED_VERBS for t in rest):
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
