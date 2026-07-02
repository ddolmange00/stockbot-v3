#!/usr/bin/env python3
"""SessionStart hook — aibrain 부트 컨텍스트 주입 ('매 세션 = 하나의 뇌').

평소 세션(/loop·/goal 아님)도 살아있는 커서를 보게 한다 — stale CLAUDE 의존을 끊고
STATUS 진짜 커서·PITFALLS·미커밋·SSOT drift 를 수백토큰 cap 으로 주입. 행동 지시는 하지
않는다(평소엔 ⛔ 대기와 정합 — 컨텍스트만). read-only · fail-open · exit 0 고정.

계약(공식): stdout `hookSpecificOutput.additionalContext` + exit 0. system python3(3.9) stdlib.
"""
from __future__ import annotations

import contextlib
import json
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
_CAP = 2800  # additionalContext 토큰 폭주 방지(매 세션 비용)


def _read(rel: str, limit: int) -> str:
    try:
        return (ROOT / rel).read_text(encoding="utf-8")[:limit]
    except Exception:
        return ""


def _status_cursor() -> str:
    # 전문을 읽는다 — head 발췌([:9000])는 커서가 자라면 최신 블록을 잘라내고
    # 개시문(stale)만 주입하는 목적-반전이 있었다(2026-07-02 AI-OS 감사 CRITICAL③).
    txt = _read("aibrain/state/STATUS.md", 400_000)
    if not txt:
        return ""
    lines = txt.splitlines()
    start = next((i for i, ln in enumerate(lines) if ln.startswith("현재:")), None)
    if start is None:
        return ""
    body = "\n".join(lines[start:])
    body = re.sub(r"\n이미 완료\(이식\):.*?(?=\n## )", "", body, flags=re.S)
    body = body.strip()
    # tail-anchor: STATUS 커서는 최신 블록이 아래에 append 되므로, 예산 초과 시
    # 머리(현재: 헤더) + 꼬리(최신)를 남기고 가운데(오래된 완료 서술)를 생략한다.
    budget = 1600
    if len(body) <= budget:
        return body
    head, tail = body[:400], body[-(budget - 400):]
    return head + "\n…(중략 — 원문 aibrain/state/STATUS.md)…\n" + tail


def _pitfalls() -> str:
    txt = _read("aibrain/state/PITFALLS.md", 2000)
    if "## 등록된 함정" in txt:
        return txt.split("## 등록된 함정", 1)[1].strip()[:700]
    return ""


def _git() -> str:
    try:
        st = subprocess.run(
            ["git", "status", "--short"], cwd=str(ROOT),
            capture_output=True, text=True, timeout=5, check=False,
        ).stdout.strip()
        lg = subprocess.run(
            ["git", "log", "-1", "--oneline"], cwd=str(ROOT),
            capture_output=True, text=True, timeout=5, check=False,
        ).stdout.strip()
        n = len([x for x in st.splitlines() if x.strip()])
        warn = f"⚠️ 미커밋 {n}건" if n else "clean"
        return f"HEAD {lg}\nworking tree: {warn}"
    except Exception:
        return ""


def _drift() -> str:
    try:
        r = subprocess.run(
            [sys.executable, str(ROOT / "scripts" / "aibrain" / "sync_claude_cursor.py"),
             "--check", "--quiet"],
            cwd=str(ROOT), capture_output=True, text=True, timeout=10, check=False,
        )
        if r.returncode != 0:
            return "⚠️ CLAUDE.md 커서 미러가 STATUS.md 와 표류 — sync_claude_cursor.py 실행 필요"
    except Exception:
        return ""
    return ""


def main() -> None:
    with contextlib.suppress(Exception):
        json.load(sys.stdin)  # consume stdin(미사용)
    blocks = []
    cur = _status_cursor()
    if cur:
        blocks.append("【aibrain 진행 커서 (STATUS.md = 단일 SSOT)】\n" + cur)
    pit = _pitfalls()
    if pit:
        blocks.append("【반복 실수 등록부 (PITFALLS)】\n" + pit)
    git = _git()
    if git:
        blocks.append("【git 상태】\n" + git)
    drift = _drift()
    if drift:
        blocks.append(drift)
    if not blocks:
        sys.exit(0)
    ctx = ("아래는 aibrain 부트 컨텍스트(읽기용 배경, 행동 지시 아님 — /loop·/goal 아니면 ⛔ 대기).\n\n"
           + "\n\n".join(blocks))[:_CAP]
    sys.stdout.write(json.dumps({
        "hookSpecificOutput": {
            "hookEventName": "SessionStart",
            "additionalContext": ctx,
        }
    }))
    sys.exit(0)


if __name__ == "__main__":
    main()
