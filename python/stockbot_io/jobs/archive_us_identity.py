"""US 종목 정체성의 일별 원천 보관(DAT-30 P4 의 입력) — 날짜별 폴더, 덮어쓰지 않는다.

    python -m stockbot_io.jobs.archive_us_identity --out data/state/us_identity/archive [--env-file env/trade.env]

원천(그날 그대로의 바이트, gzip):

* nasdaqtrader 종목 디렉터리 ``nasdaqlisted.txt``·``otherlisted.txt`` — 키 없음. 거래소 코드가 날마다 남아 거래소 이전
  (NYSE→Nasdaq 등)을 그 날로 잡는다.
* SEC ``company_tickers.json`` — 티커 → CIK. 같은 CIK 에 새 티커가 나타난 날 = 개명 짝짓기(PSKY→SKYD).
  SEC 공정 이용: 연락처 있는 ``User-Agent`` — ``SEC_USER_AGENT`` **이름** 하나만 — 프로세스 환경 먼저, ``--env-file`` 에 그 이름이 있으면
  그것이 덮는다(AGENTS §4, ``ingest_ownership`` 과 같은 규칙). 둘 다 비면 종료 1.

* 우리 유니버스 문서 ``us_universe_master.json``·``us_etp_master.json``(``--state-dir``, 매일 덮어씀) — 부트스트랩이
  읽은 그 필터를 거친 오늘의 상장 목록. P4(``stock-migrate symbols us-daily``)가 부트스트랩과 같은 규칙으로 비교한다.
  로컬 파일 복사(네트워크 없음); 없으면 그 원천만 빠지고 manifest 에 적힌다.

폴더 = ``<out>/date=<미 동부 날짜>/`` 에 원천별 ``<이름>.gz`` 와 ``manifest.json``(받은 시각·바이트 수·sha256·URL).
그 날짜 폴더에 manifest 가 이미 있으면 아무것도 하지 않는다(종료 0) — 한 날의 보관본은 한 번만 생기고 바뀌지 않는다.
한 원천이 실패하면 아무것도 쓰지 않고 종료 2(다음 실행이 다시 받는다). 종료코드: 0 · 1 사용법·자격 · 2 원천 · 3 쓰기.
"""

from __future__ import annotations

import argparse
import gzip
import hashlib
import json
import os
import sys
import time
from collections.abc import Callable, Mapping
from datetime import UTC, datetime
from pathlib import Path
from zoneinfo import ZoneInfo

import httpx

from ._state_job import named_value, single_run

JOB = "archive_us_identity"
ET = ZoneInfo("America/New_York")
SOURCES: tuple[tuple[str, str, bool], ...] = (
    ("nasdaqlisted.txt", "https://www.nasdaqtrader.com/dynamic/symdir/nasdaqlisted.txt", False),
    ("otherlisted.txt", "https://www.nasdaqtrader.com/dynamic/symdir/otherlisted.txt", False),
    ("company_tickers.json", "https://www.sec.gov/files/company_tickers.json", True),
)
#: Our filtered universe documents (the bootstrap's inputs), copied from the state dir.
LOCAL_DOCS = ("us_universe_master.json", "us_etp_master.json")
#: The directory files end with a "File Creation Time" trailer; a body without it was cut.
DIRECTORY_TRAILER = b"File Creation Time"


def _check(name: str, body: bytes) -> None:
    if name.endswith(".txt"):
        if not body.startswith(b"Symbol|" if name == "nasdaqlisted.txt" else b"ACT Symbol|") or DIRECTORY_TRAILER not in body[-200:]:
            raise ValueError(f"{name}: not a whole nasdaqtrader directory file")
    else:
        doc = json.loads(body)
        if not isinstance(doc, dict) or not doc:
            raise ValueError(f"{name}: not a ticker map")


def main(
    argv: list[str] | None = None,
    *,
    http: httpx.Client | None = None,
    now: Callable[[], datetime] = lambda: datetime.now(UTC),
    environ: Mapping[str, str] | None = None,
) -> int:
    ap = argparse.ArgumentParser(prog=JOB)
    ap.add_argument("--out", required=True)
    ap.add_argument("--env-file", default=None)
    ap.add_argument("--ua-env", default="SEC_USER_AGENT")
    ap.add_argument("--state-dir", default=None, help="유니버스 문서가 있는 state(기본 = --out 의 두 단계 위)")
    args = ap.parse_args(argv)

    def log(msg: str) -> None:
        print(f"{datetime.now(UTC).isoformat(timespec='seconds')} [{JOB}] {msg}", flush=True)

    env_file = Path(args.env_file) if args.env_file else None
    if env_file is not None and not env_file.is_file():
        log(f"env 파일 없음: {env_file}")
        return 1
    ua = named_value(args.ua_env, env_file, environ)
    if "@" not in ua:
        log(f"연락처 있는 {args.ua_env} 가 환경에도 {env_file or '(env 파일 없음)'} 에도 없다(SEC 공정 이용)")
        return 1
    with single_run(Path(args.out), JOB) as mine:
        if not mine:
            log("다른 실행이 아직 돌고 있다 — 건너뜀 exit=5")
            return 5
        return _archive(args, ua, http, now, log)


def _archive(args, ua, http, now, log) -> int:
    at = now()
    day = at.astimezone(ET).date().isoformat()
    folder = Path(args.out) / f"date={day}"
    if (folder / "manifest.json").is_file():
        log(f"{day} 보관본이 이미 있다 — 그대로 둔다 exit=0")
        return 0
    client = http or httpx.Client(timeout=60.0, follow_redirects=True)
    got: dict[str, tuple[bytes, str, int]] = {}
    for name, url, sec in SOURCES:
        headers = {"User-Agent": ua, "Accept-Encoding": "gzip, deflate"} if sec else {"User-Agent": "stockbot-v3 archive"}
        try:
            resp = client.get(url, headers=headers)
            resp.raise_for_status()
            body = resp.content
            _check(name, body)
        except (httpx.HTTPError, ValueError) as exc:
            log(f"{name}: {type(exc).__name__}: {str(exc)[:160]} — 아무것도 쓰지 않음 exit=2")
            return 2
        got[name] = (body, url, time.time_ns())
    state = Path(args.state_dir) if args.state_dir else Path(args.out).parents[1]
    missing: list[str] = []
    for name in LOCAL_DOCS:
        path = state / name
        try:
            body = path.read_bytes()
            json.loads(body)
        except (OSError, ValueError) as exc:
            missing.append(f"{name}: {type(exc).__name__}")
            continue
        got[name] = (body, f"file:{path.as_posix()}", time.time_ns())
    tmp = folder.with_name(folder.name + ".tmp")
    try:
        tmp.mkdir(parents=True, exist_ok=True)
        manifest = {"schema": "us_identity_archive.v1", "date_et": day, "sources": [], "missing": missing}
        for name, (body, url, received) in got.items():
            (tmp / f"{name}.gz").write_bytes(gzip.compress(body, mtime=0))
            manifest["sources"].append({
                "name": name, "url": url, "received_at_ns": received, "bytes": len(body),
                "sha256": hashlib.sha256(body).hexdigest(),
            })
        (tmp / "manifest.json").write_text(json.dumps(manifest, ensure_ascii=False, indent=1), encoding="utf-8")
        os.replace(tmp, folder)
    except OSError as exc:
        log(f"쓰기 실패 {exc} exit=3")
        return 3
    log(f"{day} 보관 {[(s['name'], s['bytes']) for s in manifest['sources']]} → {folder} exit=0")
    return 0


if __name__ == "__main__":
    sys.exit(main())
