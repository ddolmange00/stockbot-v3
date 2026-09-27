"""지분 변동 공시 one-shot — 한 시장의 최근 ``--days`` 일 제출분을 ``ownership_events.v1`` 로.

    python -m stockbot_io.jobs.ingest_ownership --market KR|US --state-dir data/state \\
        [--env-file env/trade.env] [--days 30] [--through YYYY-MM-DD] [--out-dir DIR] \\
        [--universe FILE] [--api-key-env DART_API_KEY] [--user-agent-env SEC_USER_AGENT]

* KR = DART 지분공시 목록 전체(상장사) + 임원·주요주주 소유보고(``elestock``) · 대량보유(``majorstock``)
  세부 (`providers/kr/dart_ownership.py`).
* US = 유니버스(기본 ``universe/us_legacy_chart_series.v1.json``) 종목마다 EDGAR 제출 목록 + Form 4 ·
  13D/13G 세부 (`providers/us/sec_ownership.py`).
* 산출 = ``<out-dir>/<MARKET>.ownership_events.v1.json`` (원자 교체, 기본 ``<state>/ownership_events``).
  세부 캐시 = ``<state>/ownership_events/cache/<MARKET>/<접수번호>.json`` (제출은 바뀌지 않는다).
* 목록 조회가 실패하면 쓰지 않고 종료코드 2 — 이전 산출물이 그대로 남고, 그 ``produced_at_ns`` 가 나이를
  말한다. 일부 종목·회사의 세부만 실패하면 쓰되 그 원천 상태가 ``PARTIAL`` 이고 공시는 ``LIST_ONLY``.
* ``complete_through`` = 원천이 그날 접수를 닫은 뒤(KR DART 18:00 KST + 1시간, US EDGAR 22:00 ET + 1시간)면
  ``--through``, 아니면 그 전날. 그날 목록은 받되 "그날 전부"라고 말하지 않는다.

권장 일정(등록은 운영 — 이 job 은 예약 작업을 만들지 않는다): KR = 장 마감 뒤 19:10 KST 한 번 + 장중
12:10 KST(당일 오전 제출분 표시용) · US = 22:30 ET 한 번(= 11:30 KST 다음 날) + 장 전 08:00 ET.

자격 이름: KR ``DART_API_KEY``(``--api-key-env``), US ``SEC_USER_AGENT``(연락처 문자열 — 비밀이 아니지만
같은 방식으로 이름만). ``--env-file`` 을 주면 그 파일에서 **이 이름만** 읽는다.
"""

from __future__ import annotations

import argparse
import contextlib
import hashlib
import json
import os
import sys
import time
from collections.abc import Callable, Mapping, Sequence
from datetime import date, datetime, timedelta
from pathlib import Path
from typing import Any
from zoneinfo import ZoneInfo

import httpx

from ..ownership import FILE_SUFFIX, document
from ..providers.base import ProviderError
from ..providers.kr.dart_client import DartClient
from ..providers.kr.dart_ownership import fetch_details, kr_events, list_d_filings
from ..providers.us.sec_client import SecClient
from ..providers.us.sec_ownership import sec_symbol, us_events
from ..universe import US_DEFAULT_UNIVERSE, UniverseError, load_universe
from ._state_job import (
    EXIT_OK,
    EXIT_PROVIDER,
    EXIT_USAGE,
    EXIT_WRITE,
    JobLog,
    atomic_write_json,
    read_env_file,
    single_run,
)

JOB = "ingest_ownership"
_TZ = {"KR": ZoneInfo("Asia/Seoul"), "US": ZoneInfo("America/New_York")}
#: 원천이 그날 접수를 닫는 현지 시각 + 여유(시) — 그 뒤에야 그날이 "완전"하다.
_DAY_CLOSED_HOUR = {"KR": 19, "US": 23}


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n", 1)[0])
    parser.add_argument("--market", required=True, choices=["KR", "US"])
    parser.add_argument("--state-dir", default="data/state")
    parser.add_argument("--env-file")
    parser.add_argument("--days", type=int, default=30)
    parser.add_argument("--through", help="창의 마지막 날(현지). 기본 = 실행 시각의 현지 날짜")
    parser.add_argument("--out-dir")
    parser.add_argument("--universe", help="US 유니버스 파일(stockbot_universe.v1)")
    parser.add_argument("--api-key-env", default="DART_API_KEY")
    parser.add_argument("--user-agent-env", default="SEC_USER_AGENT")
    return parser


def complete_through(market: str, through: date, now_ns: int) -> date:
    local = datetime.fromtimestamp(now_ns / 1e9, _TZ[market])
    if local.date() > through or local.hour >= _DAY_CLOSED_HOUR[market]:
        return through
    return through - timedelta(days=1)


def _digest(revisions: Sequence[str]) -> str:
    return "sha256:" + hashlib.sha256("\n".join(sorted(revisions)).encode("utf-8")).hexdigest()


class DetailCache:
    """``<dir>/<id>.json`` — 세부 한 건씩. 손상된 파일은 캐시 미스(다시 받는다)."""

    def __init__(self, root: Path) -> None:
        self.root = root

    def _path(self, key: str) -> Path:
        safe = "".join(ch for ch in key if ch.isalnum() or ch in "-_")
        return self.root / f"{safe}.json"

    def get(self, key: str) -> dict[str, Any] | None:
        try:
            value = json.loads(self._path(key).read_text(encoding="utf-8"))
        except (OSError, ValueError):
            return None
        return value if isinstance(value, dict) else None

    def put(self, key: str, value: Mapping[str, Any]) -> None:
        # 캐시 실패는 다음 실행의 재조회일 뿐이다.
        with contextlib.suppress(OSError):
            atomic_write_json(self._path(key), dict(value))


def run_kr(
    args: argparse.Namespace,
    env: Mapping[str, str],
    http: httpx.Client,
    state_dir: Path,
    start: date,
    through: date,
    now_ns: Callable[[], int],
    log: JobLog,
) -> tuple[list[dict[str, Any]], list[dict[str, Any]]]:
    client = DartClient(env.get(args.api_key_env, ""), http, now_ns=now_ns)
    filings, revisions = list_d_filings(client, start, through)
    cache = DetailCache(state_dir / "ownership_events" / "cache" / "KR")
    details, failures = fetch_details(client, filings, cache.get, cache.put)
    events, other = kr_events(filings, details, failures)
    listed = sum(1 for row in events if row["detail_status"] == "LIST_ONLY")
    log(
        f"[{JOB}] KR 지분공시 {len(filings)}건 · 행 {len(events)} (세부 없음 {listed}) · "
        f"다른 지분공시 {other} · 세부 실패 회사 {len(failures)} · DART 호출 {client.calls}"
    )
    done = complete_through("KR", through, now_ns())
    sources = [
        {
            "source_id": "dart_list_D",
            "status": "OK",
            "detail": f"지분공시 {len(filings)}건(임원·주요주주·대량보유 {len(events)} · 그 밖 {other})",
            "complete_from": start.isoformat(),
            "complete_through": done.isoformat(),
            "revision": _digest(revisions),
        },
        {
            "source_id": "dart_elestock_majorstock",
            "status": "PARTIAL" if (failures or listed) else "OK",
            "detail": f"세부 없음 {listed}건 · 세부 실패 회사 {len(failures)}",
            "complete_from": None,
            "complete_through": None,
            "revision": None,
        },
    ]
    return events, sources


def run_us(
    args: argparse.Namespace,
    env: Mapping[str, str],
    http: httpx.Client,
    state_dir: Path,
    start: date,
    through: date,
    now_ns: Callable[[], int],
    log: JobLog,
) -> tuple[list[dict[str, Any]], list[dict[str, Any]]]:
    universe = load_universe(Path(args.universe) if args.universe else US_DEFAULT_UNIVERSE)
    client = SecClient(env.get(args.user_agent_env, ""), http)
    tickers, tickers_sha = client.tickers()
    cache_dir = DetailCache(state_dir / "ownership_events" / "cache" / "US")
    events: list[dict[str, Any]] = []
    revisions = [f"sec:company_tickers:{tickers_sha}"]
    unmapped: list[str] = []
    failed: list[str] = []
    for member in universe.members:
        known = tickers.get(sec_symbol(member.symbol))
        if known is None:
            unmapped.append(member.symbol)
            continue
        cik, title = known
        try:
            rows, sha = us_events(
                client,
                member.instrument_id,
                cik,
                title,
                start.isoformat(),
                through.isoformat(),
                cache_dir.get,
                cache_dir.put,
            )
        except ProviderError as exc:
            failed.append(f"{member.symbol}: {exc}")
            continue
        revisions.append(f"sec:submissions:{cik}:{sha}")
        events.extend(rows)
    listed = sum(1 for row in events if row["detail_status"] == "LIST_ONLY")
    log(
        f"[{JOB}] US 유니버스 {len(universe.members)} · 행 {len(events)} (세부 없음 {listed}) · "
        f"CIK 없음 {len(unmapped)} · 목록 실패 {len(failed)} · SEC 호출 {client.calls}"
    )
    for line in failed[:20]:
        log(f"[{JOB}]   목록 실패 {line}")
    if len(failed) == len(universe.members) and universe.members:
        raise ProviderError("every submissions request failed")
    done = complete_through("US", through, now_ns())
    sources = [
        {
            "source_id": "sec_submissions",
            "status": "PARTIAL" if (failed or unmapped) else "OK",
            "detail": (
                f"유니버스 {universe.ref} {len(universe.members)}종목 · CIK 없음 "
                f"{', '.join(unmapped) or '0'} · 목록 실패 {len(failed)}"
            ),
            "complete_from": start.isoformat(),
            "complete_through": done.isoformat(),
            "revision": _digest(revisions),
        },
        {
            "source_id": "sec_form4_13dg",
            "status": "PARTIAL" if listed else "OK",
            "detail": f"세부 없음 {listed}건",
            "complete_from": None,
            "complete_through": None,
            "revision": None,
        },
    ]
    return events, sources


def main(
    argv: Sequence[str] | None = None,
    *,
    client: httpx.Client | None = None,
    now_ns: Callable[[], int] = time.time_ns,
    environ: Mapping[str, str] | None = None,
) -> int:
    args = build_parser().parse_args(argv)
    state_dir = Path(args.state_dir)
    log = JobLog(state_dir, JOB, now_ns)
    if args.days < 1 or args.days > 366:
        log(f"[{JOB}] --days 는 1..366")
        return EXIT_USAGE
    started = now_ns()
    local_today = datetime.fromtimestamp(started / 1e9, _TZ[args.market]).date()
    try:
        through = date.fromisoformat(args.through) if args.through else local_today
    except ValueError:
        log(f"[{JOB}] --through 가 날짜가 아니다: {args.through!r}")
        return EXIT_USAGE
    start = through - timedelta(days=args.days - 1)
    names = [args.api_key_env] if args.market == "KR" else [args.user_agent_env]
    env: dict[str, str] = dict(os.environ if environ is None else environ)
    if args.env_file:
        try:
            loaded = read_env_file(Path(args.env_file), names)
        except OSError as exc:
            log(f"[{JOB}] 자격 파일을 읽지 못했다({type(exc).__name__}) — {args.env_file}")
            return EXIT_USAGE
        env.update(loaded)
        log(f"[{JOB}] env-file 에서 가져온 이름: {sorted(loaded)}")
    if not env.get(names[0], "").strip():
        log(f"[{JOB}] 자격 이름 {names[0]} 이 비었다")
        return EXIT_USAGE
    out_dir = Path(args.out_dir) if args.out_dir else state_dir / "ownership_events"
    out = out_dir / f"{args.market}{FILE_SUFFIX}"
    with single_run(state_dir, f"{JOB}-{args.market}") as held:
        if not held:
            log(f"[{JOB}] {args.market} 다른 실행이 진행 중 — 건너뜀")
            return EXIT_OK
        owned = client is None
        http = client if client is not None else httpx.Client(follow_redirects=False)
        try:
            runner = run_kr if args.market == "KR" else run_us
            try:
                events, sources = runner(args, env, http, state_dir, start, through, now_ns, log)
            except (ProviderError, UniverseError, ValueError) as exc:
                log(f"[{JOB}] {args.market} 원천 실패 — 이전 산출물 유지: {exc}")
                return EXIT_PROVIDER
        finally:
            if owned:
                http.close()
        doc = document(
            market=args.market,
            produced_at_ns=now_ns(),
            window=(start.isoformat(), through.isoformat()),
            sources=sources,
            events=events,
        )
        try:
            atomic_write_json(out, doc)
        except OSError as exc:
            log(f"[{JOB}] 쓰기 실패 {out}: {type(exc).__name__}")
            return EXIT_WRITE
        log(f"[{JOB}] {args.market} {len(events)}행 → {out}")
        return EXIT_OK


if __name__ == "__main__":
    sys.exit(main())
