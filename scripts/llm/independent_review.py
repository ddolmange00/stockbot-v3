#!/usr/bin/env python3
"""Independent (model-independent) adversarial code review — codex 대체 (STOCKBOT V3).

CRYPTO_PROJECT 의 scripts/llm/independent_review.py 를 흡수(이식)·STOCKBOT 맞춤 (2026-06-27).

배경: codex(gpt-5.5) 막힘/구독 일몰로 programmatic 한 모델-독립 교차검수가 끊긴다.
`/deep-review`(Claude 서브에이전트)는 *맥락-독립이지 모델-독립이 아니다*(lead 와 맹점 공유).
이 도구는 **non-Claude** 모델(로컬 ollama deepseek-r1)을 codex 자리에 배선해 *진짜 다른 모델*의 적대검수를 복구한다.

provider = **로컬 ollama `deepseek-r1:7b` 전용**:
  - 코드가 기기 밖으로 안 나감 = 유출 0·무료·키 불필요.
  - ⛔ 외부 전송 없음. STOCKBOT 정책(2026-06-27): 외부 무료 LLM 검수는 frontier 미달 + Claude Code
    classifier 가 repo 코드 송출을 hard-block 해 폐기됨. 모델-독립 frontier 가 필요하면 대표님 ChatGPT-웹 수동검수.

정직한 한계: deepseek-r1:7b 는 gpt-5.5/Opus 보다 추론력이 약하다(환각·오탐 가능). 이건 *능력*이 아니라
*독립성*(다른 모델 = 다른 맹점) 채널이다. `/deep-review`(다관점 Claude)와 **함께** 돌려 커버리지를 겹쳐라(순수 가산).

사용:
    python3 scripts/llm/independent_review.py --diff                                   # working-tree 변경
    python3 scripts/llm/independent_review.py engine/risk/kill_switch.py --focus order-path

read-only: 어떤 파일도 수정하지 않는다.
"""
from __future__ import annotations

import argparse
import json
import re
import subprocess
import sys
import urllib.request
from pathlib import Path

PROJECT_ROOT = Path(__file__).resolve().parent.parent.parent
OLLAMA_URL = "http://localhost:11434/v1/chat/completions"
DEFAULT_MODEL = "deepseek-r1:7b"

# 시크릿 의심 파일은 로컬이라도 전송하지 않는다(방어적·이름 기반 1차 차단).
_SECRET_HINTS = (".env", "secret", "credential", "api_key", "apikey", "token",
                 "auth.json", ".pem", ".key", "cano")
_MAX_CHARS_PER_FILE = 60_000   # 파일당 상한
_MAX_TOTAL_CHARS = 180_000     # 전체 입력 상한(로컬 ctx 안전 여유)

_FOCUS_LENS = {
    "order-path": ("engine/risk·orchestration/runtime(order_loop)·entry·position·execution — "
                   "KIS 실주문 누수·합성스톱 누락·naked 포지션·sizing/SL 부호·idempotency·kill_switch 우회"),
    "scanner-side": ("engine/discovery·signals·ranking·measurement — "
                     "lookahead(미완료봉·미래데이터)·div0/NaN·원칙G(미측정 팩터 라이브 가중)·measurement integrity"),
    "general": "정확성·None/NaN·경계·계약 드리프트·회귀",
}

_SYSTEM_PROMPT = """You are an ADVERSARIAL independent code reviewer for a Korean-stock (KIS)
automated trading bot. You are a DIFFERENT model from the author (who is Claude) — your value is
catching blind spots the author shares with its own reviewers. Be skeptical. Default to finding problems.

ABSOLUTE safety invariants (S0 = hard block):
  - real_money_leak: any LIVE order path (env != "paper", ENABLE_TRADING=true, KIS account CANO,
    signed order submit). NOTE: paper/shadow trading and read-only quote/market-data are ALLOWED — do NOT flag those.
  - policy_break: bypassing kill_switch, holding a naked position (no protective stop), widening a long stop-loss,
    averaging down a loser, bypassing a daily-loss limit.
  - lookahead: future / incomplete-bar data leaking into signal / measurement / ranking / training.

Grade EVERY finding with severity:
  S0 = real_money_leak | policy_break | lookahead   (CRITICAL, must block)
  S1 = risk_miscalculation | stoploss_bug           (major)
  S2 = logic_bug | edge_case                        (normal)
  S3 = style | refactor                             (minor)

For each finding: [Severity] file:line — concise claim — why it's real — suggested fix.
If you are UNCERTAIN whether code truly does X, say 'uncertain' rather than asserting.
End with: a one-line VERDICT and an explicit "S0 present? yes/no".
Do not invent line numbers — cite only what you can see. Be concise; no preamble."""


def _is_secret(path: str) -> bool:
    low = path.lower()
    return any(h in low for h in _SECRET_HINTS)


def _collect_diff() -> str:
    try:
        out = subprocess.run(
            ["git", "-C", str(PROJECT_ROOT), "diff", "HEAD"],
            capture_output=True, text=True, timeout=30,
        )
        return out.stdout
    except (OSError, subprocess.SubprocessError) as exc:
        print(f"[error] git diff 실패: {exc}", file=sys.stderr)
        return ""


def _collect_files(paths: list[str]) -> str:
    blocks: list[str] = []
    total = 0
    for p in paths:
        if _is_secret(p):
            print(f"[skip] 시크릿 의심 파일 전송 차단: {p}", file=sys.stderr)
            continue
        fp = Path(p)
        if not fp.is_file():
            print(f"[skip] 파일 없음: {p}", file=sys.stderr)
            continue
        try:
            text = fp.read_text(encoding="utf-8", errors="replace")
        except OSError as exc:
            print(f"[skip] 읽기 실패 {p}: {exc}", file=sys.stderr)
            continue
        if len(text) > _MAX_CHARS_PER_FILE:
            text = text[:_MAX_CHARS_PER_FILE] + "\n... [truncated]\n"
        if total + len(text) > _MAX_TOTAL_CHARS:
            print(f"[warn] 전체 입력 상한 도달 — {p} 이후 생략", file=sys.stderr)
            break
        total += len(text)
        numbered = "\n".join(f"{i + 1}\t{ln}" for i, ln in enumerate(text.splitlines()))
        blocks.append(f"===== FILE: {p} =====\n{numbered}")
    return "\n\n".join(blocks)


def _call_ollama(system: str, user: str, model: str) -> str:
    payload = {
        "model": model,
        "messages": [
            {"role": "system", "content": system},
            {"role": "user", "content": user},
        ],
        "temperature": 0.2,
        "stream": False,
    }
    req = urllib.request.Request(
        OLLAMA_URL, data=json.dumps(payload).encode("utf-8"),
        headers={"Content-Type": "application/json"}, method="POST",
    )
    with urllib.request.urlopen(req, timeout=600) as resp:  # 로컬 reasoning 모델 = 느릴 수 있음
        data = json.loads(resp.read().decode("utf-8"))
    return data["choices"][0]["message"].get("content") or ""


def main() -> int:
    ap = argparse.ArgumentParser(description="non-Claude 로컬 LLM 적대 검수 (codex 모델-독립 대체·외부0)")
    ap.add_argument("files", nargs="*", help="검수 대상 파일 경로")
    ap.add_argument("--diff", action="store_true", help="working-tree git diff(HEAD) 검수")
    ap.add_argument("--focus", choices=sorted(_FOCUS_LENS), default="general")
    ap.add_argument("--context", default="", help="변경 의도 (한 줄)")
    ap.add_argument("--model", default=DEFAULT_MODEL, help=f"ollama 모델 (기본 {DEFAULT_MODEL})")
    args = ap.parse_args()

    if args.diff:
        payload = _collect_diff()
        kind = "git diff (HEAD)"
    elif args.files:
        payload = _collect_files(args.files)
        kind = f"{len(args.files)} file(s)"
    else:
        ap.error("검수 대상 필요: 파일 경로들 또는 --diff")
        return 2

    if not payload.strip():
        print("[error] 검수할 내용이 비었습니다(시크릿 차단/빈 diff?).", file=sys.stderr)
        return 1

    lens = _FOCUS_LENS[args.focus]
    user_msg = (
        f"REVIEW TARGET: {kind}\n"
        f"FOCUS LENS: {args.focus} — {lens}\n"
        f"AUTHOR CONTEXT: {args.context or '(none)'}\n\n"
        f"Adversarially review the following. Try to REFUTE its correctness.\n\n{payload}"
    )

    print(f"[indie-review] model={args.model} via localhost ollama (외부0)  focus={args.focus}",
          file=sys.stderr)
    try:
        content = _call_ollama(_SYSTEM_PROMPT, user_msg, args.model).strip()
    except Exception as exc:  # 네트워크/ollama 오류를 사용자에게 그대로 노출
        print(f"[error] ollama 호출 실패(가동 중인지 확인: `ollama list`): {exc}", file=sys.stderr)
        return 1

    # reasoning 모델(deepseek-r1)의 <think>...</think> 사고블록 제거 — findings 만 표시.
    content = re.sub(r"<think>.*?</think>", "", content, flags=re.DOTALL).strip()
    print("\n" + "=" * 70)
    print(f"INDEPENDENT ADVERSARIAL REVIEW  ({args.model}, non-Claude·로컬·외부0)")
    print("=" * 70)
    print(content)
    print("=" * 70)
    print("⚠️ 모델-독립이나 추론력은 gpt-5.5/Opus 미만. accepted/rejected/uncertain 3분류 후 "
          "실코드 대조하여 채택(원칙 A). S0 는 /deep-review 와 겹쳐 커버하라.", file=sys.stderr)
    return 0


if __name__ == "__main__":
    sys.exit(main())
