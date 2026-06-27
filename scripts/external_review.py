#!/usr/bin/env python3
"""external_review.py — 시크릿 제외 코드 스냅샷을 외부 무료 OpenAI-호환 LLM에 보내 적대검수.

목적: codex(ChatGPT Pro 쿼터) 없이도 무료 frontier-급 모델로 적대검수를 받되,
KIS 앱키·계좌·토큰 등 *시크릿*은 절대 외부로 내보내지 않는다.

전략 코드(.py) 유출은 대표님 승인(2026-06-27) 하에 감수한다. 막는 것은 *시크릿*뿐.

시크릿 유출 방어 — 이중(주방어=①):
  ① [주방어] 화이트리스트 확장자만 수집(.py/.md/.toml/.ini/.cfg/.txt/.rst). .env/*.key/auth.json·
     shared/candidates/·.run/·.git/·.venv/ 등 *시크릿 저장소 자체*를 경로/이름 단계에서 원천 배제.
     V3 규율상 시크릿은 .env 에만 사는데 그 파일은 애초에 안 보낸다.
  ② [backstop] 전송 직전 각 파일 내용을 *알려진 시크릿 형태*로 스캔 → 1건이라도 걸리면 중단(fail-closed).
     커버: KIS PS-키/JWT 토큰/계좌번호(CANO), Telegram·Discord·AWS·GitHub·Slack·OpenAI·PEM,
     시크릿 변수 리터럴 대입, URL 쿼리의 appkey·appsecret 파라미터. best-effort이며 완벽 보장 아님(신종/난독 형태는
     놓칠 수 있음) — 그래서 주방어는 ①이고, 추가로 스냅샷(/tmp)을 사람이 눈으로 확인 + --dry-run 으로 검증.

백엔드는 env로 주입(코드에 키 박지 않음 = security.md):
  REVIEW_BASE_URL  예: https://runtime.badtheorylabs.com/v1  (OpenAI 호환 /chat/completions)
  REVIEW_API_KEY   해당 무료 서비스에서 발급한 키
  REVIEW_MODEL     예: gpt-5.5 / glm-5.2 / @cf/zai-org/glm-5.2 (백엔드별 모델명)

투명성: 외부로 나가는 내용은 먼저 /tmp/v3_review_snapshot/ 에 복사된다(대표님이 눈으로 확인 가능).
--dry-run 이면 전송 없이 "무엇이 나갈지"만 보여준다(키 없이도 검증 가능).

사용:
  # 변경분(git diff) 검수
  REVIEW_BASE_URL=... REVIEW_API_KEY=... REVIEW_MODEL=gpt-5.5 \
      .venv/bin/python scripts/external_review.py --diff --focus order-path
  # 특정 파일 검수
  .venv/bin/python scripts/external_review.py engine/risk/risk_engine.py --focus order-path
  # 무엇이 나갈지만 확인(전송 안 함)
  .venv/bin/python scripts/external_review.py --diff --dry-run
"""
from __future__ import annotations

import argparse
import json
import os
import re
import shutil
import subprocess
import sys
import urllib.request
from pathlib import Path

PROJECT_ROOT = Path(__file__).resolve().parent.parent
SNAPSHOT_DIR = Path("/tmp/v3_review_snapshot")

# 백엔드 자격은 프로젝트 *밖* env 파일에 둔다(레포 시크릿 제외 규율과 정합·git 미추적).
# os.environ 이 우선, 없으면 이 파일에서 REVIEW_* 를 보충한다.
REVIEW_ENV_FILE = Path(
    os.environ.get("REVIEW_ENV_FILE", str(Path.home() / ".config/stockbot/review.env"))
)


# 신뢰 가능한 백엔드 호스트만 허용(트위터발 출처불명 서비스 원천 차단).
#   - localhost/127.0.0.1 : 로컬 ollama(외부 전송 0)
#   - api.cloudflare.com  : Cloudflare Workers AI(공식 인프라·대표님 본인 계정)
# 새 호스트 추가는 신뢰성 판단 후 여기서 명시적으로(원칙: 출처 검증).
ALLOWED_BACKEND_HOSTS = {"localhost", "127.0.0.1", "api.cloudflare.com"}


def _assert_trusted_backend(base_url: str) -> None:
    from urllib.parse import urlparse
    host = (urlparse(base_url).hostname or "").lower()
    if host not in ALLOWED_BACKEND_HOSTS:
        raise SystemExit(
            f"⛔ 신뢰되지 않은 백엔드 호스트 거부: {host!r}\n"
            f"   허용: {sorted(ALLOWED_BACKEND_HOSTS)}\n"
            f"   출처불명 서비스에 코드를 보내지 않습니다(security.md). "
            f"새 호스트는 신뢰성 검증 후 ALLOWED_BACKEND_HOSTS 에 명시 추가하세요."
        )


def _load_env_file() -> None:
    """REVIEW_ENV_FILE 의 KEY=VALUE 를 환경에 보충(이미 설정된 값은 덮지 않음)."""
    if not REVIEW_ENV_FILE.is_file():
        return
    for raw in REVIEW_ENV_FILE.read_text(encoding="utf-8").splitlines():
        line = raw.strip()
        if not line or line.startswith("#") or "=" not in line:
            continue
        key, _, val = line.partition("=")
        key, val = key.strip(), val.strip().strip('"').strip("'")
        if key and key not in os.environ:
            os.environ[key] = val

# ── ① 화이트리스트 확장자(코드/문서/설정만) ──────────────────────────────
ALLOWED_SUFFIXES = {".py", ".md", ".toml", ".ini", ".cfg", ".txt", ".rst"}

# 경로에 이 조각이 있으면 무조건 배제(시크릿·데이터·VCS)
BLOCKED_PATH_PARTS = (
    "/.git/", "/.venv/", "/.run/", "/shared/candidates/",
    "/node_modules/", "/__pycache__/", "/.codex/", "/.claude/",
)
# 파일명 자체가 시크릿/인증이면 배제
BLOCKED_NAMES = {"auth.json", ".env"}
BLOCKED_NAME_RE = re.compile(r"(^\.env)|(\.key$)|(\.pem$)|(secret)|(credential)", re.IGNORECASE)

# ── ② 내용 시크릿 스캔(전송 직전 fail-closed) ───────────────────────────
# 시크릿 변수에 *리터럴 실값*이 대입된 경우를 잡는다(변수명/os.environ 참조는 통과).
# 값 char-class에 '.' ':' 포함(JWT/Discord-점·Telegram-콜론)·따옴표 선택적(언쿼티드)·
# appkey/appsecret(KIS 소문자 무언더스코어, APP_?KEY)도 커버. fail-closed라 과탐=차단(안전측).
SECRET_ASSIGN_RE = re.compile(
    r"""(?ix)
    \b(
        KIS_APP_KEY | KIS_APP_SECRET | KIS_ACCOUNT_NO |
        APP_?SECRET | APP_?KEY | APPKEY | APPSECRET |
        DISCORD_TOKEN | TELEGRAM_BOT_TOKEN | BOT_TOKEN |
        DART_API_KEY | BOK_API_KEY | NAVER_CLIENT_SECRET |
        OPENAI_API_KEY | ANTHROPIC_API_KEY | SECRET_KEY | PASSWORD | PASSWD
    )\b
    \s*[:=]\s*
    ['"]?[A-Za-z0-9_\-+/=.:]{12,}['"]?      # 12+자 실값(따옴표 선택·점/콜론 포함)
    """
)
# 계좌번호 등 *짧은* 숫자 시크릿(CANO/ACCOUNT_NO = 6자리+ 숫자). 길이 하한이 낮아 분리.
SHORT_SECRET_RE = re.compile(
    r"""(?ix)
    \b( CANO | KIS_ACCOUNT_NO | ACCOUNT_NO )\b
    \s*[:=]\s* ['"]?\d{6,}['"]?
    """
)
# 형태 기반 고엔트로피/prefix 토큰(변수명 무관 — 산문·URL·언쿼티드도 잡음).
GENERIC_SECRET_RE = re.compile(
    r"(?x)"
    r"  (sk-[A-Za-z0-9]{20,})"                                  # OpenAI
    r"| (gh[oprsu]_[A-Za-z0-9]{20,})"                           # GitHub
    r"| (xox[baprs]-[A-Za-z0-9-]{10,})"                         # Slack
    r"| (AKIA[0-9A-Z]{16})"                                     # AWS
    r"| (-----BEGIN[ A-Z]+PRIVATE KEY-----)"                    # PEM
    r"| (\bPS[A-Za-z0-9]{30,}\b)"                               # KIS 앱키/시크릿(PS prefix)
    r"| (eyJ[A-Za-z0-9_\-]{6,}\.[A-Za-z0-9_\-]{6,}\.[A-Za-z0-9_\-]{6,})"  # JWT(KIS 토큰 등)
    r"| (\b\d{6,}:[A-Za-z0-9_\-]{30,}\b)"                       # Telegram bot token
    r"| ((?i:app(?:key|secret))\s*[=:]\s*[A-Za-z0-9]{10,})"     # URL/쿼리 appkey=/appsecret=
)


def _safe_rel(p: Path) -> str:
    """PROJECT_ROOT 하위면 상대경로, 아니면 이름만(프로젝트 밖에서도 crash 안 함)."""
    try:
        return str(p.relative_to(PROJECT_ROOT))
    except ValueError:
        return p.name


def _is_collectible(p: Path) -> bool:
    # 검수 대상은 V3 프로젝트 내부로 한정(스냅샷·시크릿스캔 경로 일관성·범위 명확).
    if not p.is_relative_to(PROJECT_ROOT):
        return False
    if p.suffix.lower() not in ALLOWED_SUFFIXES:
        return False
    if p.name in BLOCKED_NAMES or BLOCKED_NAME_RE.search(p.name):
        return False
    posix = "/" + p.as_posix().lstrip("/")
    return not any(part in posix for part in BLOCKED_PATH_PARTS)


def _changed_files() -> list[Path]:
    """변경 파일(추적 변경 + untracked 신규). -z 로 한글/특수 파일명 escape 방지."""
    names: list[str] = []
    # 추적 파일의 HEAD 대비 변경(-z = NUL 구분, quotePath 영향 제거).
    tracked = subprocess.run(
        ["git", "-C", str(PROJECT_ROOT), "diff", "HEAD", "--name-only", "-z"],
        capture_output=True, text=True, check=True,
    ).stdout
    names += [n for n in tracked.split("\0") if n]
    # untracked 신규 파일(아직 add 안 한 것) — 안 그러면 신규 .py 가 검수에서 누락.
    others = subprocess.run(
        ["git", "-C", str(PROJECT_ROOT), "ls-files", "--others",
         "--exclude-standard", "-z"],
        capture_output=True, text=True, check=True,
    ).stdout
    names += [n for n in others.split("\0") if n]
    files = [PROJECT_ROOT / n for n in dict.fromkeys(names)]  # 순서보존 dedup
    return [f for f in files if f.exists()]


def _scan_secrets(path: Path, text: str) -> list[str]:
    hits: list[str] = []
    for i, line in enumerate(text.splitlines(), 1):
        if (SECRET_ASSIGN_RE.search(line) or SHORT_SECRET_RE.search(line)
                or GENERIC_SECRET_RE.search(line)):
            # 값은 출력하지 않는다(원칙: 시크릿 비출력). 위치만.
            hits.append(f"{_safe_rel(path)}:{i}")
    return hits


def collect(targets: list[Path]) -> tuple[list[Path], list[str]]:
    """수집 대상 확정 + 시크릿 스캔. (보낼 파일, 시크릿 적발위치)."""
    collectible, secret_hits = [], []
    for p in targets:
        rp = p.resolve()
        if not _is_collectible(rp):
            print(f"  skip (비대상): {p}")
            continue
        try:
            text = rp.read_text(encoding="utf-8", errors="replace")
        except OSError as e:
            print(f"  skip (읽기실패 {e}): {p}")
            continue
        secret_hits += _scan_secrets(rp, text)
        collectible.append(rp)
    return collectible, secret_hits


def make_snapshot(files: list[Path]) -> None:
    if SNAPSHOT_DIR.exists():
        shutil.rmtree(SNAPSHOT_DIR)
    for f in files:
        # _is_collectible 통과분만 들어오므로 프로젝트 내부 보장(상대경로 안전).
        dst = SNAPSHOT_DIR / f.relative_to(PROJECT_ROOT)
        dst.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(f, dst)


def build_prompt(files: list[Path], focus: str) -> str:
    lens = {
        "order-path": (
            "이것은 실거래 주문경로/리스크/킬스위치 코드다. 최상 강도로 적대 검수하라. "
            "돈을 잃는 경로(부분체결·재시작·동시성·합성스톱 누락·naked 주문·SL 확대·"
            "fail-open)를 집요하게 찾아라."
        ),
        "scanner": (
            "이것은 스캐너/신호/측정 코드다. look-ahead bias·미측정 팩터 가중·"
            "measurement-integrity·계약 위반·표본하한·div-by-zero/NaN을 찾아라."
        ),
        "general": "버그·계약위반·엣지케이스·회귀위험을 적대적으로 찾아라.",
    }.get(focus, "버그·계약위반·엣지케이스를 적대적으로 찾아라.")

    parts = [
        "너는 독립 2차 모델 적대 검수자다. 저자의 self-assessment를 신뢰하지 말고, "
        "'이 코드는 틀렸다'고 가정하고 결함을 찾아라.",
        lens,
        "각 finding은 ①구체 재현(입력·시퀀스) ②심각도(CRITICAL/MAJOR/MINOR) ③파일:라인 "
        "④수정 방향을 포함하라. 재현 못 내면 UNPROVEN으로 표시하고 MINOR 이하로 낮춰라. "
        "확실한 것이 없으면 솔직히 '치명 결함 없음'이라고 말하라(없는 버그 발명 금지).",
        "\n=== 검수 대상 코드 ===",
    ]
    for f in files:
        body = f.read_text(encoding="utf-8", errors="replace")
        parts.append(f"\n----- FILE: {_safe_rel(f)} -----\n{body}")
    return "\n".join(parts)


def call_llm(prompt: str, base_url: str, api_key: str, model: str) -> str:
    url = base_url.rstrip("/") + "/chat/completions"
    payload = {
        "model": model,
        "messages": [
            {"role": "system", "content": "You are an adversarial senior code reviewer. "
             "Reply in Korean. Be concrete and skeptical."},
            {"role": "user", "content": prompt},
        ],
        "temperature": 0.2,
        "stream": False,
    }
    req = urllib.request.Request(
        url,
        data=json.dumps(payload).encode("utf-8"),
        headers={"Content-Type": "application/json",
                 "Authorization": f"Bearer {api_key}"},
        method="POST",
    )
    with urllib.request.urlopen(req, timeout=300) as resp:
        data = json.loads(resp.read().decode("utf-8"))
    return data["choices"][0]["message"]["content"]


def main() -> int:
    ap = argparse.ArgumentParser(description="시크릿 제외 외부 무료 LLM 적대검수")
    ap.add_argument("files", nargs="*", help="검수할 파일(없으면 --diff 권장)")
    ap.add_argument("--diff", action="store_true", help="git diff(HEAD) 변경파일 검수")
    ap.add_argument("--focus", default="general",
                    choices=["order-path", "scanner", "general"])
    ap.add_argument("--dry-run", action="store_true",
                    help="전송하지 않고 무엇이 나갈지·시크릿 스캔만")
    ap.add_argument("--max-bytes", type=int, default=400_000,
                    help="전송 본문 상한(초과 시 중단)")
    args = ap.parse_args()

    targets: list[Path] = [Path(f) for f in args.files]
    if args.diff:
        targets += _changed_files()
    if not targets:
        print("검수 대상 없음. 파일을 인자로 주거나 --diff 를 쓰세요.", file=sys.stderr)
        return 2

    print(f"[1/4] 대상 {len(targets)}개 수집·시크릿 스캔 …")
    files, secret_hits = collect(targets)

    if secret_hits:
        print("\n⛔ 시크릿 의심 패턴 적발 — 전송 중단(fail-closed):", file=sys.stderr)
        for h in secret_hits:
            print(f"    {h}", file=sys.stderr)
        print("해당 위치를 확인/마스킹 후 다시 실행하세요.", file=sys.stderr)
        return 3
    if not files:
        print("수집된 화이트리스트 파일이 없습니다(.py/.md 등).", file=sys.stderr)
        return 2

    print(f"[2/4] 스냅샷 생성: {SNAPSHOT_DIR}  (나가는 내용 = 이 폴더가 전부)")
    make_snapshot(files)
    for f in files:
        print(f"    + {_safe_rel(f)}")

    prompt = build_prompt(files, args.focus)
    nbytes = len(prompt.encode("utf-8"))
    print(f"[3/4] 프롬프트 {nbytes:,} bytes (focus={args.focus})")
    if nbytes > args.max_bytes:
        print(f"⛔ 본문이 상한({args.max_bytes:,})을 초과. 파일 수를 줄이세요.", file=sys.stderr)
        return 4

    if args.dry_run:
        print("[4/4] --dry-run: 전송하지 않음. 시크릿 스캔 통과, 위 파일만 나갈 예정.")
        return 0

    _load_env_file()
    base_url = os.environ.get("REVIEW_BASE_URL")
    api_key = os.environ.get("REVIEW_API_KEY")
    model = os.environ.get("REVIEW_MODEL")
    missing = [k for k, v in
               {"REVIEW_BASE_URL": base_url, "REVIEW_API_KEY": api_key,
                "REVIEW_MODEL": model}.items() if not v]
    if missing:
        print(f"⛔ 백엔드 자격 미설정: {', '.join(missing)}", file=sys.stderr)
        print(f"   {REVIEW_ENV_FILE} 에 3줄 저장(신뢰 호스트만 — {sorted(ALLOWED_BACKEND_HOSTS)}):",
              file=sys.stderr)
        print("   [Cloudflare] REVIEW_BASE_URL=https://api.cloudflare.com/client/v4/accounts/<ID>/ai/v1",
              file=sys.stderr)
        print("                REVIEW_MODEL=@cf/zai-org/glm-5.2", file=sys.stderr)
        print("   [로컬 ollama] REVIEW_BASE_URL=http://localhost:11434/v1  REVIEW_MODEL=qwen2.5-coder:7b",
              file=sys.stderr)
        print("   REVIEW_API_KEY=<발급키>", file=sys.stderr)
        return 5

    _assert_trusted_backend(base_url)  # 출처불명 백엔드면 여기서 중단
    print(f"[4/4] 전송 → {base_url}  model={model}")
    try:
        review = call_llm(prompt, base_url, api_key, model)
    except Exception as e:  # 네트워크/백엔드 오류를 사용자에게 그대로 노출
        print(f"⛔ 검수 호출 실패: {e}", file=sys.stderr)
        return 6

    print("\n" + "=" * 70 + "\n적대검수 결과\n" + "=" * 70)
    print(review)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
