#!/usr/bin/env python3
"""sync_claude_cursor — CLAUDE.md '현재 단계' 미러를 STATUS.md 커서에서 자동 생성/검증.

SSOT 표류 차단(2026-06-08 인프라 업그레이드 WS1-2):
- 진행 커서·baseline·다음 우선순위의 단일 SSOT = aibrain/state/STATUS.md (AUTHORITY.md 권위).
- CLAUDE.md §1 의 <!-- AIBRAIN-CURSOR:BEGIN/END --> 센티넬 사이를 STATUS '현재:' 블록의
  idempotent 미러로 채운다. 손으로 적던 '현재 단계'가 /goal 자율사이클의 STATUS 전진과
  표류하던 근본원인을 닫는다(세션종료 시 STATUS 만 갱신 → 이 스크립트가 CLAUDE 반영).

★ 설계상 분리(적대검증 반영): sync 로직을 manifest-핀된 validate_state.py 에 넣지 않고
  별도 비핀 스크립트로 둔다. scripts/aibrain/manifest.py:_engine_files() 는
  validate_state.py·manifest.py 만 sha256 핀하므로, 이 신규 파일은 `manifest --verify`
  부트 무결성 게이트를 건드리지 않는다(게이트 무손상). 신규 상태 SSOT 0 — 읽기 대조만 한다:
  ① STATUS↔CLAUDE 미러 일치 ② PLAN §1 최신 완료 슬라이스 ↔ STATUS '현재:' 줄(--check).

사용:
  python3 scripts/aibrain/sync_claude_cursor.py            # CLAUDE 미러를 STATUS 로 갱신(기본=--write)
  python3 scripts/aibrain/sync_claude_cursor.py --check    # 미러≠STATUS 또는 PLAN §1 완료 슬라이스
                                                          # 미반영이면 exit≠0 (CI/세션종료 게이트)
"""
from __future__ import annotations

import argparse
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
STATUS = ROOT / "aibrain" / "state" / "STATUS.md"
CLAUDE = ROOT / "CLAUDE.md"
PLAN = ROOT / "PLAN.md"

_BEGIN = "<!-- AIBRAIN-CURSOR:BEGIN -->"
_END = "<!-- AIBRAIN-CURSOR:END -->"
_AUTONOTE = "<!-- 자동 생성: scripts/aibrain/sync_claude_cursor.py (STATUS.md 미러). 손으로 수정 금지. -->"

# 커서 상한(2026-07-02 AI-OS 감사 CRITICAL②: CLAUDE.md 미러가 STATUS 완료-history 누적으로
# 140KB(94.8%)까지 무한증식 → 매 세션 컨텍스트 폭주). 미러는 매 세션 always-load 라 여기서
# 기계 강제한다. 초과 시 silent truncation 금지(정보 유실 날조) — fail-loud 로 이관을 강제:
# 완료 블록을 CHANGELOG.md 로 이관 후 재실행(GC 계약 재가동).
_CURSOR_CAP_CHARS = 20_000

# PLAN §1 슬라이스 표 행: `| S2-B | 제목 | 내용 | 승인 |`. 완료 표기는 내용 칸의 `**완료 …**`.
_PLAN_SECTION = "## 1. 슬라이스 순서"
_SLICE_ROW_RE = re.compile(r"^\|\s*(S\d+(?:-[A-Za-z0-9]+)?)\s*\|")


def latest_done_slice(plan_text: str) -> str | None:
    """PLAN.md §1 표에서 `**완료 …**` 로 표시된 마지막 슬라이스 ID 를 돌려준다(없으면 None)."""
    lines = plan_text.splitlines()
    start = next((i for i, ln in enumerate(lines) if ln.strip() == _PLAN_SECTION), None)
    if start is None:
        return None
    last: str | None = None
    for ln in lines[start + 1:]:
        if ln.startswith("## "):
            break
        m = _SLICE_ROW_RE.match(ln)
        if m and "**완료" in ln:
            last = m.group(1)
    return last


def check_plan_slice_drift(plan_text: str, status_text: str) -> str | None:
    """PLAN §1 최신 완료 슬라이스가 STATUS '현재:' 줄에 없으면 드리프트 메시지를 돌려준다.

    손기록 2곳(PLAN 표·STATUS 커서) 이중 유지의 실측 드리프트(2026-09-15: PLAN 은 S2-B 완료,
    STATUS 커서는 S2-A 에 머무름)를 기계로 잡는다. PLAN §1·완료행이 없으면 검사를 건너뛴다(fail-soft).
    """
    slice_id = latest_done_slice(plan_text)
    if slice_id is None:
        return None
    now = next((ln for ln in status_text.splitlines() if ln.startswith("현재:")), "")
    if slice_id in now:
        return None
    return (
        f"❌ [plan-cursor-drift] PLAN.md §1 최신 완료 슬라이스 {slice_id} 가 "
        "STATUS.md '현재:' 줄에 없음 — STATUS 커서를 갱신하고 sync_claude_cursor.py 재실행"
    )


def extract_cursor(status_text: str) -> str:
    """STATUS.md 에서 CLAUDE 미러에 실을 커서 블록을 추출한다.

    '현재:' 단락 + '## backlog 요약' 표 + '## 다음 시드' + '## 승인 대기' 를 싣되,
    history 성격의 '이미 완료(이식):' 나열 블록은 미러에서 제외(커서는 '지금/다음'만).
    파싱이 STATUS 포맷 변경에 fail-soft(매칭 실패 시 해당 블록 그대로 유지 = 날조 아님).
    """
    lines = status_text.splitlines()
    start = None
    for i, line in enumerate(lines):
        if line.startswith("현재:"):
            start = i
            break
    if start is None:
        raise SystemExit("❌ STATUS.md 에 '현재:' 커서 라인이 없음 — 동기화 불가")
    body = "\n".join(lines[start:])
    # history 블록('이미 완료(이식):' ~ 다음 '## ' 헤더 직전)을 미러에서 제거.
    body = re.sub(r"\n이미 완료\(이식\):.*?(?=\n## )", "", body, flags=re.S)
    body = body.strip()
    if len(body) > _CURSOR_CAP_CHARS:
        raise SystemExit(
            f"❌ [cursor-cap] STATUS.md '현재:' 커서 {len(body):,}자 > 상한 {_CURSOR_CAP_CHARS:,}자 — "
            "완료 블록을 CHANGELOG.md 로 이관(커서는 지금/다음만) 후 재실행"
        )
    return body


def render_block(cursor_text: str) -> str:
    return f"{_BEGIN}\n{_AUTONOTE}\n\n{cursor_text}\n{_END}"


def _splice(claude_text: str, new_block: str) -> str:
    if _BEGIN not in claude_text or _END not in claude_text:
        raise SystemExit(
            "❌ CLAUDE.md 에 AIBRAIN-CURSOR 센티넬이 없음 — §1 슬림화(WS1-1) 선행 필요"
        )
    pre = claude_text.split(_BEGIN, 1)[0]
    post = claude_text.split(_END, 1)[1]
    return pre + new_block + post


def current_block(claude_text: str) -> str | None:
    if _BEGIN not in claude_text or _END not in claude_text:
        return None
    inner = claude_text.split(_BEGIN, 1)[1].split(_END, 1)[0]
    return (_BEGIN + inner + _END).strip()


def main(argv: list[str] | None = None) -> int:
    ap = argparse.ArgumentParser(description="CLAUDE.md 커서 미러를 STATUS.md 에서 동기화/검증")
    ap.add_argument("--check", action="store_true",
                    help="미러≠STATUS 또는 PLAN §1 완료 슬라이스 미반영이면 exit 1 (드리프트 게이트)")
    ap.add_argument("--quiet", action="store_true")
    args = ap.parse_args(argv)

    status_text = STATUS.read_text(encoding="utf-8")
    claude_text = CLAUDE.read_text(encoding="utf-8")
    # Direct-reference mode keeps STATUS as the only cursor source.
    # Retain the existing PLAN/STATUS consistency check; do not recreate a mirror.
    if "<!-- aibrain:status-direct -->" in claude_text:
        if "@AGENTS.md" not in claude_text or "aibrain/state/STATUS.md" not in claude_text:
            print("ERROR: direct instruction/cursor references are missing")
            return 1
        drift = check_plan_slice_drift(PLAN.read_text(encoding="utf-8") if PLAN.exists() else "", status_text)
        if drift:
            print(drift)
            return 1
        if not args.quiet:
            print("STATUS direct-reference mode; no CLAUDE mirror is written")
        return 0

    new_block = render_block(extract_cursor(status_text))

    if args.check:
        cur = current_block(claude_text)
        if cur is None:
            print("❌ [cursor-drift] CLAUDE.md 센티넬 부재 — sync_claude_cursor.py 선행")
            return 1
        if cur != new_block.strip():
            print("❌ [cursor-drift] CLAUDE.md 미러가 STATUS.md 와 불일치 → sync_claude_cursor.py 실행")
            return 1
        drift = check_plan_slice_drift(PLAN.read_text(encoding="utf-8") if PLAN.exists() else "", status_text)
        if drift:
            print(drift)
            return 1
        if not args.quiet:
            print("✅ CLAUDE.md 커서 미러가 STATUS.md 와 일치")
        return 0

    updated = _splice(claude_text, new_block)
    if updated == claude_text:
        if not args.quiet:
            print("✅ CLAUDE.md 커서 미러 변경 없음(이미 최신)")
        return 0
    CLAUDE.write_text(updated, encoding="utf-8")
    if not args.quiet:
        print("✅ CLAUDE.md 커서 미러를 STATUS.md 로 갱신")
    return 0


if __name__ == "__main__":
    # Windows cp949 콘솔에서 ✅/❌ 출력이 UnicodeEncodeError 로 죽어 "성공한 쓰기"가 실패로
    # 보고되는 것을 막는다(GPT-AUTO-CHECK-0010 tooling note). 지원하지 않는 스트림이면 무시.
    for stream in (sys.stdout, sys.stderr):
        reconfigure = getattr(stream, "reconfigure", None)
        if callable(reconfigure):
            reconfigure(encoding="utf-8", errors="replace")
    sys.exit(main())
