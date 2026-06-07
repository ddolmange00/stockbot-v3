#!/usr/bin/env python3
"""PreToolUse(Edit|Write|MultiEdit) hook — protected_paths APPROVAL 경계 기계 강제.

`aibrain/PROFILE.yaml` protected_paths 를 **동적 read**(하드코딩 금지 — 기존 권위 미러)해,
env/·shared/candidates/·shared/state/·scripts/launchd/·aibrain/engine/ 쓰기를 차단한다.
- `aibrain/engine/` = hard-deny(엔진 T1 불변, 자율수정 절대 금지).
- 그 외 = APPROVAL 필요 deny(주인님 승인 경계). *.example 은 화이트리스트.
무인 /goal 이 보호경계를 사람 눈 없이 넘는 것을 막는 백스톱(agent frontmatter path-scope 미지원 보완).

계약: stdin tool_input.file_path → 차단 시 permissionDecision="deny" + exit 0. **fail-open**.
system python3(3.9) stdlib 만.
"""
from __future__ import annotations

import json
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
PROFILE = ROOT / "aibrain" / "PROFILE.yaml"
_HARD_DENY = "aibrain/engine/"


def _protected_prefixes() -> list[str]:
    """PROFILE.yaml 의 protected_paths 리스트를 파싱(stdlib, yaml 의존 없음)."""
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
                    break  # 다음 top-level 키 → 블록 종료
    except Exception:
        return []
    return out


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
        if p.is_absolute():
            return p.resolve().relative_to(ROOT).as_posix()
        return (ROOT / p).resolve().relative_to(ROOT).as_posix()
    except Exception:
        return file_path.replace("\\", "/")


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
        if rel.endswith(".example"):
            sys.exit(0)  # 템플릿은 허용
        if rel.startswith(_HARD_DENY):
            _deny("aibrain/engine/* 는 불변 엔진(T1). 자율수정 금지 — 개선은 backlog AB-* 제안.")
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
