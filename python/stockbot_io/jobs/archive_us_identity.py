"""US 종목 정체성의 일별 원천 보관(DAT-30 P4 의 입력) — 날짜별 폴더, 덮어쓰지 않는다.

    python -m stockbot_io.jobs.archive_us_identity --out data/state/us_identity/archive [--env-file env/trade.env]

원천(그날 그대로의 바이트, gzip):

* nasdaqtrader 종목 디렉터리 ``nasdaqlisted.txt``·``otherlisted.txt`` — 키 없음. 거래소 코드로 그날의 거래소 이전
  (NYSE→Nasdaq 등)을 잡는다. **사본은 하나만**(리드 2026-10-18): 약관
  (https://www.nasdaqtrader.com/Trader.aspx?id=CopyDisclaimMain)이 내용을 "stored for subsequent use … except for one
  temporary copy in a single computer's memory and one unaltered permanent copy … for personal and non-commercial use
  only" 로만 허락한다. 그래서 두 파일은 날짜 폴더가 아니라 ``<out>/nasdaqtrader/`` 에 가장 최근 것 하나만 둔다
  (``nasdaqlisted.txt.gz``·``otherlisted.txt.gz`` = 받은 바이트 그대로의 gzip, ``manifest.json`` = ``nasdaqtrader_latest.v1``:
  ``date_et`` 와 파일별 URL·받은 시각·바이트 수·sha256·``symbols``(종목 줄 수)). 성공한 실행마다 옆에 새 폴더를 다 쓴 뒤
  바꿔 끼운다(옛것을 ``.old`` 로 비키고 새것을 들이고 옛것을 지움 — 들이기가 실패하면 옛것을 되돌린다; 비킨 채 죽은
  실행의 ``.old`` 는 다음 실행이 먼저 되살린다). 날짜 폴더 manifest 에는 두 파일의 메타데이터·종목 수만
  (``kept: "LATEST_ONLY"``) 남는다 — 그것은 우리 관측 사실이지 그들 내용이 아니다. 2026-10-18 이전의 날짜 폴더에 이미
  있는 두 파일 사본은 지우지도 고치지도 않는다(옛 사본 삭제는 대표님 결정). P4 는 날짜 D 의 디렉터리를 D 폴더의 파일
  (옛 보관본) 또는 ``date_et`` 가 D 인 최근 사본에서만 읽는다 — 그다음 날 보관이 사본을 바꾸면 D 의 디렉터리는 더 없다.
* SEC ``company_tickers.json`` — 티커 → CIK. 같은 CIK 에 새 티커가 나타난 날 = 개명 짝짓기(PSKY→SKYD).
  SEC 공정 이용: 연락처 있는 ``User-Agent`` — ``SEC_USER_AGENT`` **이름** 하나만 — 프로세스 환경 먼저, ``--env-file`` 에 그 이름이 있으면
  그것이 덮는다(AGENTS §4, ``ingest_ownership`` 과 같은 규칙). 둘 다 비면 종료 1.

* 우리 유니버스 문서 ``us_universe_master.json``·``us_etp_master.json``(``--state-dir``, 매일 덮어씀) — 부트스트랩이
  읽은 그 필터를 거친 오늘의 상장 목록. P4(``stock-migrate symbols us-daily``)가 부트스트랩과 같은 규칙으로 비교한다.
  로컬 파일 복사(네트워크 없음); 없으면 그 원천만 빠지고 manifest 에 적힌다.

폴더 = ``<out>/date=<미 동부 날짜>/`` 에 원천별 ``<이름>.gz``(nasdaqtrader 두 파일 제외) 와 ``manifest.json``
(``us_identity_archive.v2``: 원천마다 받은 시각·바이트 수·sha256·URL). 그 날짜 폴더에 manifest 가 이미 있으면 아무것도
하지 않는다(종료 0, 최근 사본도 그대로) — 한 날의 보관본은 한 번만 생기고 바뀌지 않는다. 최근 사본을 먼저 바꾸고 날짜
폴더를 나중에 쓴다(날짜 폴더 쓰기가 실패해도 다음 실행이 같은 날을 다시 받아 둘 다 쓴다). 한 원천이 실패하면 아무것도
쓰지 않고 종료 2(다음 실행이 다시 받는다). 종료코드: 0 · 1 사용법·자격 · 2 원천 · 3 쓰기.
"""

from __future__ import annotations

import argparse
import gzip
import hashlib
import json
import os
import shutil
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
#: The nasdaqtrader files: one copy only (their terms), kept in ``<out>/<LATEST>/``, never in a day folder.
DIRECTORY_FILES = ("nasdaqlisted.txt", "otherlisted.txt")
LATEST = "nasdaqtrader"
LATEST_SCHEMA = "nasdaqtrader_latest.v1"
DAY_SCHEMA = "us_identity_archive.v2"


def _check(name: str, body: bytes) -> None:
    if name.endswith(".txt"):
        if not body.startswith(b"Symbol|" if name == "nasdaqlisted.txt" else b"ACT Symbol|") or DIRECTORY_TRAILER not in body[-200:]:
            raise ValueError(f"{name}: not a whole nasdaqtrader directory file")
    else:
        doc = json.loads(body)
        if not isinstance(doc, dict) or not doc:
            raise ValueError(f"{name}: not a ticker map")


def _symbol_lines(body: bytes) -> int:
    """Symbol lines of a directory file, counted as P4 reads them (``us_daily.rs`` ``directories``):
    the header and the ``File Creation Time`` trailer skipped, a line counts when its first ``|`` field is not blank."""
    lines = body.decode("utf-8").split("\n")
    if lines and lines[-1] == "":
        lines.pop()
    count = 0
    for line in lines[1:]:
        line = line.removesuffix("\r")
        if line.startswith("File Creation Time"):
            continue
        if line.split("|", 1)[0].strip():
            count += 1
    return count


def _swap_in(tmp: Path, latest: Path, old: Path) -> None:
    """``tmp`` becomes ``latest``. os.replace cannot land on an existing directory (Windows; non-empty on POSIX),
    so the old copy steps aside first and comes back when the new one cannot go in."""
    had = latest.exists()
    if had:
        os.replace(latest, old)
    try:
        os.replace(tmp, latest)
    except OSError:
        if had:
            os.replace(old, latest)
        raise
    if had:
        shutil.rmtree(old)


def _replace_latest(out: Path, day: str, files: dict[str, tuple[bytes, str, int, int]]) -> None:
    """Writes the day's nasdaqtrader files as the one kept copy, replacing the previous one."""
    latest, tmp, old = out / LATEST, out / f"{LATEST}.tmp", out / f"{LATEST}.old"
    if old.exists():
        if latest.exists():
            shutil.rmtree(old)  # a run died after the new copy went in: the old one is extra
        else:
            os.replace(old, latest)  # a run died with the old copy aside: it is the only copy
    if tmp.exists():
        shutil.rmtree(tmp)
    try:
        tmp.mkdir(parents=True)
        manifest: dict = {"schema": LATEST_SCHEMA, "date_et": day, "files": []}
        for name, (body, url, received, symbols) in files.items():
            (tmp / f"{name}.gz").write_bytes(gzip.compress(body, mtime=0))
            manifest["files"].append({
                "name": name, "url": url, "received_at_ns": received, "bytes": len(body),
                "sha256": hashlib.sha256(body).hexdigest(), "symbols": symbols,
            })
        (tmp / "manifest.json").write_text(json.dumps(manifest, ensure_ascii=False, indent=1), encoding="utf-8")
        _swap_in(tmp, latest, old)
    except OSError:
        shutil.rmtree(tmp, ignore_errors=True)
        raise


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
    symbols: dict[str, int] = {}
    for name, url, sec in SOURCES:
        headers = {"User-Agent": ua, "Accept-Encoding": "gzip, deflate"} if sec else {"User-Agent": "stockbot-v3 archive"}
        try:
            resp = client.get(url, headers=headers)
            resp.raise_for_status()
            body = resp.content
            _check(name, body)
            if name in DIRECTORY_FILES:
                symbols[name] = _symbol_lines(body)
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
    # The kept copy first: a day folder must never name (LATEST_ONLY) a copy that is not the day's.
    try:
        _replace_latest(Path(args.out), day, {n: (*got[n], symbols[n]) for n in DIRECTORY_FILES})
    except OSError as exc:
        log(f"최근 nasdaqtrader 사본 쓰기 실패 {exc} — 날짜 폴더 안 씀 exit=3")
        return 3
    tmp = folder.with_name(folder.name + ".tmp")
    try:
        tmp.mkdir(parents=True, exist_ok=True)
        manifest = {"schema": DAY_SCHEMA, "date_et": day, "sources": [], "missing": missing}
        for name, (body, url, received) in got.items():
            entry = {
                "name": name, "url": url, "received_at_ns": received, "bytes": len(body),
                "sha256": hashlib.sha256(body).hexdigest(),
            }
            if name in DIRECTORY_FILES:
                entry |= {"symbols": symbols[name], "kept": "LATEST_ONLY"}
            else:
                (tmp / f"{name}.gz").write_bytes(gzip.compress(body, mtime=0))
            manifest["sources"].append(entry)
        (tmp / "manifest.json").write_text(json.dumps(manifest, ensure_ascii=False, indent=1), encoding="utf-8")
        os.replace(tmp, folder)
    except OSError as exc:
        log(f"쓰기 실패 {exc} exit=3")
        return 3
    log(f"{day} 보관 {[(s['name'], s['bytes']) for s in manifest['sources']]} → {folder} (+ {LATEST}/ 최근 사본) exit=0")
    return 0


if __name__ == "__main__":
    sys.exit(main())
