#!/usr/bin/env python3
"""record_cycle — 사이클 RECORD 기계화 (backlog 상태전이 + JOURNAL 증거 + STATUS 재생성).

LOOP ⑥ RECORD 의 '다음 세션이 이어받게' 를 산문/git 에만 의존하지 않고 헬퍼로. engine/LOOP.md
불변 → 이 헬퍼를 PROFILE.yaml(record_helper)·CHECKS.md(RECORD)에서 가리킨다(엔진 무수정).

done-evidence 계약(validate_state.py, AB-0006 attestation)을 **정확히** 충족시킨다:
- status=done(비 docs-only) → evidence_links 의 JOURNAL 저널이 item_id + 'verified' +
  clean pytest summary(`[1-9]\\d* passed` ∧ 같은 라인 무 failed/error)를 담아야 한다.
이 스크립트가 그 저널을 생성하고 frontmatter(status/updated_at/evidence_links)를 갱신한 뒤
`validate_state.py --fix-status` 로 STATUS 표를 재생성한다.

★ META_LOG(events.jsonl)는 건드리지 않는다 — 그건 거버넌스 원장(T1 변경·loosening, 승인/리뷰어
hash-chain)이라 routine 사이클 done 이 들어갈 곳이 아니다(중복/오염 방지). META_LOG 는 수동.
★ MANIFEST 핀 대상 아님(scripts/aibrain/{validate_state,manifest}.py 만 핀) → boot 게이트 무손상.

사용:
  python3 scripts/aibrain/record_cycle.py --item AB-0006 --pytest "1779 passed" --commit 1f4fa43 \\
      --summary "자가강제 강화 a/c/d"
  python3 scripts/aibrain/record_cycle.py --item AB-0005 --status in-progress   # 단순 상태전이
  python3 scripts/aibrain/record_cycle.py --item AB-0007 --status done --docs-only --summary "..."
"""
from __future__ import annotations

import argparse
import re
import subprocess
import sys
from datetime import datetime
from pathlib import Path
from zoneinfo import ZoneInfo

ROOT = Path(__file__).resolve().parents[2]
BACKLOG = ROOT / "aibrain" / "state" / "backlog"
JOURNAL = ROOT / "aibrain" / "state" / "JOURNAL"
VALIDATE = ROOT / "scripts" / "aibrain" / "validate_state.py"
_KST = ZoneInfo("Asia/Seoul")
VALID_STATUS = {"backlog", "designing", "in-progress", "awaiting-approval", "done", "rejected", "deferred"}
_PASS_RE = re.compile(r"\b[1-9]\d*\s+passed\b")
_FAIL_RE = re.compile(r"\b\d+\s+(failed|error)")


def _today() -> str:
    return datetime.now(_KST).strftime("%Y-%m-%d")


def _fm_set(text: str, key: str, value: str) -> str:
    """첫 frontmatter(---...---) 블록의 `key:` 라인을 치환(없으면 변경 없음)."""
    parts = text.split("---", 2)
    if len(parts) < 3:
        raise SystemExit("❌ frontmatter(--- ... ---) 없음")
    fm = parts[1]
    pat = re.compile(rf"(?m)^({re.escape(key)}:\s*).*$")
    if not pat.search(fm):
        raise SystemExit(f"❌ frontmatter 에 '{key}:' 키 없음")
    fm = pat.sub(rf"\g<1>{value}", fm, count=1)
    return parts[0] + "---" + fm + "---" + parts[2]


def _fm_get_list(text: str, key: str) -> list[str]:
    m = re.search(rf"(?m)^{re.escape(key)}:\s*\[(.*?)\]\s*$", text.split("---", 2)[1])
    if not m or not m.group(1).strip():
        return []
    return [x.strip().strip("'\"") for x in m.group(1).split(",") if x.strip()]


def main(argv: list[str] | None = None) -> int:
    ap = argparse.ArgumentParser(description="aibrain 사이클 RECORD 헬퍼")
    ap.add_argument("--item", required=True, help="AB-XXXX")
    ap.add_argument("--status", default="done", choices=sorted(VALID_STATUS))
    ap.add_argument("--pytest", default=None, help="clean pytest summary 라인 텍스트(예: '1779 passed')")
    ap.add_argument("--commit", default=None, help="증거 커밋 sha(선택)")
    ap.add_argument("--summary", default="", help="이번 사이클 한 줄 요약")
    ap.add_argument("--docs-only", action="store_true", help="문서/비코드 done(pytest attestation 면제)")
    args = ap.parse_args(argv)

    item = BACKLOG / f"{args.item}.md"
    if not item.exists():
        print(f"❌ backlog item 없음: {item}")
        return 1
    text = item.read_text(encoding="utf-8")
    today = _today()
    evidence_rel = None

    if args.status == "done" and not args.docs_only:
        # 코드검증 done → clean pytest attestation 필수(validate_state AB-0006 계약).
        if not args.pytest or not (_PASS_RE.search(args.pytest) and not _FAIL_RE.search(args.pytest)):
            print("❌ status=done(코드검증)에는 --pytest 에 clean summary('N passed', 무 failed/error) 필요")
            return 1
        JOURNAL.mkdir(parents=True, exist_ok=True)
        jpath = JOURNAL / f"{today}_{args.item}.md"
        commit_line = f"- commit: {args.commit}\n" if args.commit else ""
        jpath.write_text(
            f"# {args.item} — cycle RECORD ({today})\n\n"
            f"- item: {args.item}\n"
            f"- status: done · **verified**\n"
            f"- checks: {args.pytest}\n"
            f"{commit_line}"
            f"- summary: {args.summary}\n",
            encoding="utf-8",
        )
        evidence_rel = jpath.relative_to(ROOT).as_posix()  # 'aibrain/state/JOURNAL/...'

    # frontmatter 갱신
    text = _fm_set(text, "status", args.status)
    text = _fm_set(text, "updated_at", today)
    if evidence_rel:
        links = _fm_get_list(text, "evidence_links")
        if evidence_rel not in links:
            links.append(evidence_rel)
        text = _fm_set(text, "evidence_links", "[" + ", ".join(links) + "]")
    item.write_text(text, encoding="utf-8")

    # STATUS 표 재생성 + 불변식 재검증(green 강제)
    fix = subprocess.run(
        [sys.executable, str(VALIDATE), "--fix-status", "--quiet"],
        cwd=str(ROOT), capture_output=True, text=True, check=False,
    )
    sys.stdout.write(fix.stdout)
    if fix.returncode != 0:
        sys.stderr.write(fix.stderr)
        print(f"❌ record 후 validate_state 위반 — {args.item} 상태/증거 재확인")
        return 1
    print(f"✅ {args.item} → {args.status}"
          + (f" (evidence: {evidence_rel})" if evidence_rel else "")
          + " · STATUS 재생성 완료")
    return 0


if __name__ == "__main__":
    sys.exit(main())
