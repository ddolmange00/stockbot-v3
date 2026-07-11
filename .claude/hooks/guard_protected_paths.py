#!/usr/bin/env python3
"""PreToolUse(Edit|Write|MultiEdit) hook — protected_paths APPROVAL 경계 기계 강제.

`aibrain/PROFILE.yaml` protected_paths 를 **동적 read**(하드코딩 금지 — 기존 권위 미러)해 차단.
PROFILE 파싱 실패해도 보호가 사라지지 않게 **하드코딩 fallback**을 둔다(fail-closed-ish).
무인 /goal 이 보호경계를 사람 눈 없이 넘는 것을 막는 백스톱(Bash 쓰기는 guard_bash_secrets 가 보완).

★ 보안 강제기(이 hook·settings.json·검증 스크립트) 자기약화 차단은 이 Edit-hook 이 아니라
  CI 테스트(test_aibrain_state.py: guard 핵심 deny 패턴 + drift 게이트)가 맡는다 — Edit-hook 자기보호는
  self-lock(개발 마찰) + Bash 우회 가능(반쪽)이라, 커밋 게이트(=/goal 사이클 chokepoint)가 더 견고.

계약: stdin tool_input.file_path → 차단 시 permissionDecision="deny" + exit 0. **fail-open**(예외).
system python3(3.9) stdlib 만.
"""
from __future__ import annotations

import json
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
PROFILE = ROOT / "aibrain" / "PROFILE.yaml"
_HARD_DENY = "aibrain/engine/"  # 불변 엔진 T1 — 절대 쓰기 금지
# PROFILE 파싱 실패/표류 시 fallback(보호 전소 방지). PROFILE 가 SSOT, 이건 안전망 복제.
_FALLBACK_PROTECTED = ("env/", "data/state/", "data/observe/candidates/", "scripts/launchd/", "aibrain/engine/")


def _protected_prefixes() -> list[str]:
    out: list[str] = []
    try:
        in_block = False
        for line in PROFILE.read_text(encoding="utf-8").splitlines():
            stripped = line.strip()
            if stripped.startswith("protected_paths:"):
                in_block = True
                continue
            if in_block:
                if stripped.startswith("- "):
                    p = stripped[2:].split("#", 1)[0].strip().strip("'\"")
                    if p:
                        out.append(p)
                elif line and not line[0].isspace():
                    break
    except Exception:
        return list(_FALLBACK_PROTECTED)
    return out or list(_FALLBACK_PROTECTED)


def _deny(reason: str) -> None:
    sys.stdout.write(json.dumps({
        "hookSpecificOutput": {
            "hookEventName": "PreToolUse",
            "permissionDecision": "deny",
            "permissionDecisionReason": reason,
        }
    }))
    sys.exit(0)


def _rel(file_path: str) -> str:
    try:
        p = Path(file_path)
        p = p if p.is_absolute() else (ROOT / p)
        return p.resolve().relative_to(ROOT).as_posix()
    except Exception:
        return file_path.replace("\\", "/").lstrip("./")


def main() -> None:
    try:
        data = json.load(sys.stdin)
    except Exception:
        sys.exit(0)
    if data.get("tool_name") not in ("Edit", "Write", "MultiEdit"):
        sys.exit(0)
    fp = (data.get("tool_input") or {}).get("file_path", "")
    if not isinstance(fp, str) or not fp:
        sys.exit(0)
    try:
        rel = _rel(fp)
        # ① hard-deny(engine) — .example 화이트리스트보다 먼저(엔진엔 예외 없음).
        if rel.startswith(_HARD_DENY):
            _deny("aibrain/engine/* 는 불변 엔진(T1). 자율수정 금지 — 개선은 backlog AB-* 제안.")
        # ② env/ 템플릿(*.example)만 화이트리스트.
        if rel.startswith("env/") and rel.endswith(".example"):
            sys.exit(0)
        # ③ protected_paths(PROFILE 동적 + fallback).
        for prefix in _protected_prefixes():
            if rel.startswith(prefix):
                _deny(
                    f"protected_path '{prefix}' 쓰기 = 주인님 승인(APPROVAL) 경계"
                    f"(aibrain/PROFILE.yaml). 우회 말고 승인 절차로."
                )
    except Exception:
        sys.exit(0)  # fail-open
    sys.exit(0)


if __name__ == "__main__":
    main()
