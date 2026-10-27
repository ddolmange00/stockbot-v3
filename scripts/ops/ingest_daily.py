#!/usr/bin/env python3
"""매일 일봉 적재 진입점 — 한 시장의 마감된 거래일 D1 을 lake 에 넣는다(예약 작업이 부른다).

    .venv/Scripts/python.exe scripts/ops/ingest_daily.py --market KR|US \\
        --lake-root data/lake/canonical --state-dir data/state [--env-file env/trade.env] \\
        [--catch-up 5] [--session-date YYYY-MM-DD] [--settle-minutes 30] [--max-missing N] \\
        [--universe FILE] [--token-cache-dir DIR] [--dry-run] [gc 인자 = ingest_bars 와 같다]

하는 일:

1. 그 시장 달력(`exchange_calendars` XKRX · XNYS)에서 **마감 + `--settle-minutes` 가 지난** 최근
   `--catch-up` 개 거래일을 고른다(`--session-date` 를 주면 그날 하나). 날짜는 그 시장 현지 날짜다
   (KR = Asia/Seoul, US = America/New_York).
2. 날마다 lake 를 읽어 **이미 있는 날은 건너뛴다** — 그날 봉 행이 하나라도 있거나 `coverage:` 표지가
   있으면 있는 날이다(`stock-migrate` 이관분에는 표지가 없어 행으로 판정한다). 있는 날이라도 계보에
   행 없는 `MISSING` 종목이 남아 있거나, US 유니버스 멤버 중 그날 행도 `NO_TRADE` 표지도 없는 종목이
   있으면 그 종목만 다시 받는다(부분 수집·이관분 빈칸 채움). 영구히 받을 수 없는 종목(상장폐지 등)은
   창(5거래일) 동안 매 실행 다시 부르고 결손으로 남는다 — `--max-missing` 또는 유니버스 판본으로 다룬다.
3. 없는 날마다 `stockbot_io.jobs.ingest_bars` 를 같은 프로세스에서 한 번 부른다 — KR = ``--provider krx``
   (보드 전체), US = ``--provider kis_us``(커밋된 유니버스 중 **종목 명부가 같은 거래소로 받는 종목만**,
   `stockbot_io.universe.restrict_to_master`). 그 job 이 멱등이므로 이 스크립트를 몇 번 돌려도 같은 세대가 늘지 않는다.
   US 명부(``--roster``, 기본 ``<state-dir>/us_universe_master.json``)는 아틀라스(07:15)·확정(20:20) 실행이 읽는 같은
   파일이다 — 명부 밖 종목(상장 폐지 WBD·명부 필터 밖 BCAT)이나 거래소 미정 종목(ET·SUN, 2026-10-08)을 이 실행만 쓰면
   애프터마켓 도중의 잠정 봉과 KIS 의 체결 없음 칸을 아무 실행도 다시 보지 않는다. 명부를 읽지 못하면 쓰지 않는다(1).
4. 그 시장 기준지수(`universe/benchmarks.v1.json` — KR ``KOSPI`` · US ``SPY``)는 **창 전체를 매 실행 다시
   받는다**(`stockbot_io.jobs.ingest_benchmarks`, 한 호출 = 100행 한 장; `--no-benchmarks` 로 끈다). 이미 있는
   날이라도 건너뛰지 않는다 — US 의 07:00 KST 실행은 ET 18:00, 애프터마켓 도중이라 그날 SPY 봉이 거래소 단독
   누적값(r0)이고 확정값은 나중 호출에서야 온다(2026-10-07 실측: 10-05 SPY 거래량 25.9M vs 확정 세션 46~62M).
   같은 값 = 재관측(새 세대 없음) · 다른 값 = 같은 원천 정정(revision + 1)이 ingest_benchmarks 의 커밋 규칙이라,
   다시 받는 것만으로 정정이 계보에 남는다. 기준지수의 행·표지는 1·2 의 "있는 날" 판정에 세지 않는다. 게이트가
   읽는 이력의 첫날이 비었으면 창 대신 `--benchmark-history-sessions` 만큼 한 번 받는다(자기 복구).
   KR 지수는 그날 18:30 KST 확정 전의 날을 창에서 뺀다(SB-66, `ingest_benchmarks.index_final_ns`): 15:30 직후
   값은 동시호가 전 잠정값이라 러너의 RS·국면이 읽지 않게 한다. 그날은 18:30 뒤 실행이 받고, 다음 실행들의
   창(다시 받기 = 같은 값 재관측 · 다른 값 revision + 1)이 최근 거래일의 개정을 기록한다.

자격은 환경변수로 받는다. `--env-file` 을 주면 **그 파일만** 읽고 그 시장에 필요한 이름만 가져온다
(기준지수를 받으면 두 시장 모두 KIS 시세 전용 이름 포함,
KR = `--api-key-env`(기본 ``KRX_OPENAPI_KEY``), US = ``KIS_QUOTE_APP_KEY``·``KIS_QUOTE_APP_SECRET``·
``KIS_QUOTE_ENV``·``KIS_QUOTE_BASE_URL`` 과 계좌 가드가 봐야 하는 ``KIS_QUOTE_ACCOUNT_*`` 류). 주문 키
(``KIS_APP_KEY`` 등)는 읽지 않는다. 값은 로그·출력 어디에도 없다.

로그 = ``<state-dir>/logs/ingest_daily/<market>-<실행일>.log``(추가 쓰기, 줄마다 UTC 시각). job 마다의
사실은 ``<lake-root>/../jobs/*.json`` manifest 에 있다.

**아직 안 낸 최신 세션(KR)** — KRX 는 한 세션의 보드를 다음 날 아침에 낸다(2026-10-06 실측: 18:30 은 매번 0행,
다음 날 07:30 도 0행, 08:15 에는 있음). 창의 마지막 세션은 그다음 달력일 09:00(현지)까지 ``--allow-empty`` 로
부르고, 원천이 0행을 주면(심볼 판정 실패·종목 결손이 아니라) 실패가 아니라 "아직 미발행"으로 남긴다(종료코드 5 —
아무것도 쓰지 않았고 다음 실행이 다시 부른다). 그 시각이 지나도 0행이면 지금처럼 2 다(09:20 재시도의 미발행은
조용히 지나가지 않는다).

종료코드: 0 = 모든 날 적재 또는 이미 있음 · 5 = 최신 세션만 아직 미발행(나머지는 0) · 2 = provider 실패 ·
3 = lake 실패·충돌 · 4 = 부분 수집(결손 > `--max-missing`) · 1 = 사용법·달력·잠금·자격 파일 문제. 여러 날이면
가장 무거운 것(3 > 2 > 4 > 5 > 0).

이 스크립트는 예약 작업을 등록하지 않는다(등록 = 운영 승인 대상).
"""

from __future__ import annotations

import argparse
import contextlib
import io
import json
import os
import sys
import time
from collections.abc import Callable, Mapping, Sequence
from datetime import UTC, date, datetime, timedelta
from pathlib import Path
from typing import Any
from zoneinfo import ZoneInfo

_REPO = Path(__file__).resolve().parents[2]
_PYTHON = _REPO / "python"
if str(_PYTHON) not in sys.path:
    sys.path.insert(0, str(_PYTHON))

import httpx  # noqa: E402
import stockcore  # noqa: E402
from stockbot_io.jobs import ingest_bars, ingest_benchmarks  # noqa: E402
from stockbot_io.jobs._state_job import read_env_file as _read_env_file  # noqa: E402
from stockbot_io.normalize.bars import (  # noqa: E402
    listed_scope,
    session_open_ns,
)
from stockbot_io.normalize.sessions import exchange_sessions  # noqa: E402
from stockbot_io.providers.kis import FORBIDDEN_QUOTE_VARS  # noqa: E402
from stockbot_io.universe import (  # noqa: E402
    DEFAULT_BENCHMARKS,
    US_DEFAULT_UNIVERSE,
    Benchmark,
    UniverseError,
    load_benchmarks,
    load_board_benchmarks,
    load_reference_indexes,
    load_universe,
    load_us_master_roster,
    restrict_to_master,
)

EXIT_USAGE = 1
#: 최신 세션만 아직 미발행(모듈 문서 "아직 안 낸 최신 세션").
EXIT_UNPUBLISHED = 5
#: 미발행으로 보는 마지막 시각 = 세션 다음 달력일의 이 시각(현지) — 그 뒤의 0행은 실패다.
UNPUBLISHED_UNTIL_HOUR = 9
#: 여러 날의 종료코드를 하나로 — 무거운 순.
_SEVERITY = {
    ingest_bars.EXIT_LAKE: 4,
    ingest_bars.EXIT_PROVIDER: 3,
    ingest_bars.EXIT_PARTIAL: 2,
    EXIT_UNPUBLISHED: 1,
    0: 0,
}

_MARKETS: dict[str, dict[str, str]] = {
    "KR": {"provider": "krx", "calendar": "XKRX", "tz": "Asia/Seoul"},
    "US": {"provider": "kis_us", "calendar": "XNYS", "tz": "America/New_York"},
}
_KIS_QUOTE_NAMES = (
    "KIS_QUOTE_APP_KEY",
    "KIS_QUOTE_APP_SECRET",
    "KIS_QUOTE_ENV",
    "KIS_QUOTE_BASE_URL",
)
#: 이 시간보다 오래된 잠금은 죽은 실행의 것으로 본다.
_LOCK_STALE_S = 3 * 3_600

#: (market, 달력 시작일, 끝일) → [(거래일, 마감 UTC ns)] 오름차순.
Sessions = Callable[[str, date, date], list[tuple[date, int]]]


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        prog="scripts/ops/ingest_daily.py",
        description="한 시장의 마감된 거래일 D1 을 lake 에 적재한다(없는 날만)",
    )
    parser.add_argument("--market", required=True, choices=sorted(_MARKETS))
    parser.add_argument(
        "--lake-root", required=True, help="canonical lake 루트(data/lake/canonical)"
    )
    parser.add_argument("--state-dir", required=True, help="로그·잠금·(US) 토큰 캐시 자리")
    parser.add_argument(
        "--env-file", default=None, help="자격을 읽을 파일(그 시장에 필요한 이름만 읽는다)"
    )
    parser.add_argument("--api-key-env", default="KRX_OPENAPI_KEY", help="KR: KRX 키 환경변수 이름")
    parser.add_argument(
        "--catch-up", type=int, default=5, help="거슬러 확인할 최근 거래일 수(기본 5)"
    )
    parser.add_argument(
        "--session-date", default=None, help="이 거래일 하나만(YYYY-MM-DD, 현지 날짜)"
    )
    parser.add_argument(
        "--settle-minutes",
        type=int,
        default=30,
        help="마감 뒤 이만큼 지나야 그날을 고른다(기본 30 — 종가 확정·원천 반영 여유)",
    )
    parser.add_argument("--max-missing", type=int, default=0, help="US: 허용 결손 종목 수")
    parser.add_argument("--universe", default=None, help="US: 유니버스 파일(생략 = 커밋된 기본)")
    parser.add_argument(
        "--roster",
        default=None,
        help="US: 종목 명부(us_universe_master.v1, 생략 = <state-dir>/us_universe_master.json) — 유니버스 중 "
        "명부가 같은 거래소로 받는 종목만 쓴다(아틀라스·확정 실행과 같은 목록)",
    )
    parser.add_argument("--token-cache-dir", default=None, help="KIS 토큰 캐시(생략 = --state-dir)")
    parser.add_argument(
        "--benchmarks", default=None, help="기준지수 목록(생략 = 커밋된 기본, KR KOSPI · US SPY)"
    )
    parser.add_argument(
        "--benchmark-history-sessions",
        type=int,
        default=260,
        help="기준지수 이력이 이만큼(거래일) 거슬러 올라가 있지 않으면 그만큼 한 번에 받는다(게이트 200 + 여유; 0 = 끔)",
    )
    parser.add_argument(
        "--no-benchmarks",
        action="store_true",
        help="기준지수 갱신을 건너뛴다(기본은 종목 일봉 뒤에 그 시장 기준지수를 창 크기만큼 받는다)",
    )
    parser.add_argument("--dry-run", action="store_true", help="fetch·검증만, 커밋 없음")
    parser.add_argument("--no-gc", action="store_true")
    parser.add_argument("--gc-grace-hours", type=float, default=None)
    parser.add_argument("--pin-evidence", default=None)
    parser.add_argument("--pin-binding-sha256", default=None)
    parser.add_argument("--pin-authority-db", default=None)
    return parser


# 자격 파일 읽기는 데이터 작업 공통 정본 하나 — 줄 끝 `# 주석`·따옴표 규칙이 여기 사본과 갈라져
# 키에 주석이 붙어 나갔다(2026-10-04 Tiingo, 09-29 DART 와 같은 결함).
read_env_file = _read_env_file


class _Log:
    """줄마다 UTC 시각을 붙여 파일에 추가하고, 같은 줄을 표준 출력에도 낸다."""

    def __init__(self, path: Path, now_ns: Callable[[], int]) -> None:
        path.parent.mkdir(parents=True, exist_ok=True)
        self.path = path
        self._now_ns = now_ns

    def __call__(self, message: str) -> None:
        stamp = datetime.fromtimestamp(self._now_ns() / 1e9, UTC).strftime("%Y-%m-%dT%H:%M:%SZ")
        lines = [f"{stamp} {part}" for part in message.rstrip("\n").splitlines() or [""]]
        with open(self.path, "a", encoding="utf-8") as handle:
            handle.write("\n".join(lines) + "\n")
        print("\n".join(lines))


@contextlib.contextmanager
def _run_lock(path: Path, now_s: Callable[[], float]):
    """한 시장에 실행 하나. 같은 달 파티션에 두 실행이 겹치면 한쪽이 generation 경합으로 진다."""
    path.parent.mkdir(parents=True, exist_ok=True)
    for _ in range(2):
        try:
            fd = os.open(path, os.O_CREAT | os.O_EXCL | os.O_WRONLY)
        except FileExistsError:
            try:
                age = now_s() - path.stat().st_mtime
            except OSError:
                continue
            if age < _LOCK_STALE_S:
                raise RuntimeError(
                    f"다른 실행이 잠금을 쥐고 있다({path}, {int(age)}초 전)"
                ) from None
            # 자기 잠금 파일(이 스크립트가 만든 것)만 치운다 — 죽은 실행의 흔적이다.
            with contextlib.suppress(OSError):
                path.unlink()
            continue
        with os.fdopen(fd, "w", encoding="utf-8") as handle:
            handle.write(json.dumps({"pid": os.getpid(), "at": now_s()}))
        try:
            yield
        finally:
            with contextlib.suppress(OSError):
                path.unlink()
        return
    raise RuntimeError(f"잠금을 잡지 못했다({path})")


@contextlib.contextmanager
def wait_lock(path: Path, now_s: Callable[[], float], wait_s: float, sleep: Callable[[float], None]):
    """:func:`_run_lock` 을 쥘 때까지 `wait_s` 동안 30초 간격으로 다시. 못 쥐면 RuntimeError.

    한 시장 D1 파티션의 쓰기는 이 잠금 하나로 줄 선다 — 이 실행(종목 일봉 · 기준지수), 아틀라스·확정 실행
    (`backfill_us_daily`, 커밋하는 동안만), 관측 ETF·KR 섹터 지수(`data_jobs/reference_etfs` ·
    `kr_sector_indexes`, 커밋 한 번마다). 잠금 없이 같은 달 파티션에 커밋한 쪽이 있으면 다른 쪽의 CAS 가
    "generation conflict … single-writer violation" 으로 진다(2026-10-27 07:30 KST: 07:30 관측 ETF 12개 커밋이
    07:15 아틀라스 c4 와 겹쳐 2,567 종목의 10-26 봉이 20:20 확정 실행까지 비었다)."""
    deadline = now_s() + wait_s
    while True:
        manager = _run_lock(path, now_s)
        try:
            manager.__enter__()
        except RuntimeError:
            if now_s() >= deadline:
                raise
            sleep(30.0)
            continue
        break
    try:
        yield
    finally:
        manager.__exit__(None, None, None)


def _index_evidence(market: str, benchmark: Benchmark | None) -> list[tuple[str, str, str]]:
    """그 시장의 다른 지수(보드 기준지수 · KR 섹터 지수 46) = ``(instrument_id, source, scope)`` — 그 행과
    ``coverage:`` 표지는 종목 일봉의 증거가 아니다(Rust ``scan::day_states``). 섹터 지수 수집이 같은 달
    파티션에 지수마다 표지를 남겨, 2026-10-20 08:15 종목 적재가 종목 봉 없는 10-19 를 "이미 있다"로 건너뛰었다."""
    held = {benchmark.instrument_id} if benchmark is not None else set()
    out: list[tuple[str, str, str]] = []
    indexes = [b for b in load_board_benchmarks(DEFAULT_BENCHMARKS) if b.market == market]
    if market == "KR":
        indexes.extend(load_reference_indexes().values())
    for index in indexes:
        if index.instrument_id in held:
            continue
        held.add(index.instrument_id)
        out.append((index.instrument_id, index.source, listed_scope([index.instrument_id])))
    return out


def day_states(
    lake_root: Path,
    market: str,
    days: Sequence[date],
    expected: Sequence[str] | None = None,
    benchmark: Benchmark | None = None,
) -> dict[date, tuple[bool, list[str], bool]]:
    """날마다 (종목 일봉이 lake 에 있는가, 다시 받아야 할 종목, 기준지수 봉이 있는가). 파티션(달)마다
    한 번만 읽는다.

    있는 날 = 종목 원천의 `coverage:` 표지가 있거나, 그날 종목 봉 행이 있고 표지 없이 수집한 종목 원천이 없다.
    기준지수의 행과 표지는 세지 않는다 — 기준지수만 들어간 날이 종목 적재를 건너뛰게 하면 안 된다. 그날의
    원천 revision(`<원천>:<날>:<endpoint>:<sha>`)은 계보에 있는데 그 원천의 표지가 없는 날은 부분 적재(한 보드가 0행,
    review E4-1)라 없는 날이다 — 다음 실행이 그날을 통째로 다시 받는다. 원천 revision 없이 행만 있는 날(이관분)은
    있는 날 그대로다. 파티션이 없으면 없는 날이다. 다시 받을 종목 = 행 없이 `MISSING` 표지만 남은 종목, 그리고 `expected`(명시 유니버스, US)를
    주면 그 멤버 중 그날 행도 `NO_TRADE` 표지도 없는 종목 — 이관분(`stock-migrate`)처럼 표지 없이 일부
    종목만 있는 날도 빈 종목을 채운다.

    계산·파티션 판독은 Rust `stock_data::bars_ingest::scan::day_states`(`stockcore.bars_day_states`, CLEAN-4) —
    월 파티션의 행이 파이썬 dict 로 오가지 않는다. 여기 남는 것은 달력(그날 개장 = 일봉 `ts_ns`)뿐이다. 그날의 행은
    **세션 날짜**로 찾는다(라벨 무관 — 일봉의 정체는 종목·세션 날짜, 09:00 이관분도 10:00 개장일의 행이다).
    파이썬 원본과의 동일성 = `rust/stock-data/tests/golden_day_states.rs`.
    """
    bench = (
        (benchmark.instrument_id, benchmark.source, listed_scope([benchmark.instrument_id]))
        if benchmark is not None
        else None
    )
    states = stockcore.bars_day_states(
        str(lake_root),
        market,
        [(day.isoformat(), session_open_ns(market, day.isoformat())) for day in days],
        expected=list(expected) if expected is not None else None,
        benchmark=bench,
        indexes=_index_evidence(market, benchmark),
    )
    return {
        day: (present, list(missing), bench_present)
        for day, (present, missing, bench_present) in zip(days, states, strict=True)
    }


def _candidates(
    market: str,
    now_ns: int,
    *,
    catch_up: int,
    settle_ns: int,
    session_date: str | None,
    sessions: Sessions,
) -> list[date]:
    """마감 + 여유가 지난 거래일, 오름차순."""
    tz = ZoneInfo(_MARKETS[market]["tz"])
    today = datetime.fromtimestamp(now_ns / 1e9, tz).date()
    if session_date is not None:
        wanted = date.fromisoformat(session_date)
        table = sessions(market, wanted, wanted)
        if not table:
            raise ValueError(f"{session_date} 는 {market} 거래일이 아니다")
        ((day, close_ns),) = table
        if close_ns + settle_ns > now_ns:
            raise ValueError(f"{session_date} {market} 정규장 마감 + 여유가 아직 지나지 않았다")
        return [day]
    # 거래일 catch_up 개를 덮는 달력 날짜(연휴를 넉넉히) — 모자라면 오류가 아니라 있는 만큼.
    start = today - timedelta(days=max(14, catch_up * 3))
    done = [
        day for day, close_ns in sessions(market, start, today) if close_ns + settle_ns <= now_ns
    ]
    return done[-catch_up:] if catch_up > 0 else []


def _benchmark_step(
    args: argparse.Namespace,
    benchmark: Benchmark,
    days: Sequence[date],
    states: Mapping[date, tuple[bool, list[str], bool]],
    lake_root: Path,
    state_dir: Path,
    log: Callable[[str], None],
    run: Mapping[str, Any],
    history_short: bool = False,
) -> dict[str, Any]:
    """창 전체(``days``)를 한 번에 다시 받는다 — 빠진 날은 채우고, 있는 날은 재관측(같은 값, 새 세대 없음) 또는
    같은 원천 정정(다른 값, revision + 1)으로 ingest_benchmarks 의 커밋 규칙이 가른다. 이미 있는 날을 건너뛰면
    애프터마켓 도중 받은 US 봉(r0)이 영영 남는다(모듈 문서 4).

    ``history_short`` = 게이트가 읽는 이력의 첫날(``--benchmark-history-sessions`` 거래일 전)에 봉이 없다 —
    그때는 창이 아니라 그 이력 전체를 한 번 받는다(첫 가동·이력 유실 뒤 자기 복구, 멱등).
    """
    lacking = [day for day in days if not states[day][2]]
    step: dict[str, Any] = {"benchmark": benchmark.instrument_id}
    if history_short:
        sessions = max(args.benchmark_history_sessions, len(days))
        log(
            f"[ingest_daily] 기준지수 {benchmark.instrument_id} 이력이 {sessions}거래일에 못 미친다 — 이력 적재"
        )
    else:
        sessions = len(days)
        log(
            f"[ingest_daily] 기준지수 {benchmark.instrument_id} 창 {sessions}거래일 다시 받음"
            f"(빠진 날 {len(lacking)} · 있는 날은 재관측 또는 정정)"
        )
    job_argv = [
        "--market",
        args.market,
        "--to",
        days[-1].isoformat(),
        "--lake-root",
        str(lake_root),
        "--token-cache-dir",
        args.token_cache_dir or str(state_dir),
        "--history-sessions",
        str(sessions),
    ]
    if args.benchmarks:
        job_argv += ["--benchmarks", args.benchmarks]
    if benchmark.board is not None:
        job_argv += ["--board", benchmark.board]
    if args.dry_run:
        job_argv.append("--dry-run")
    if args.no_gc:
        job_argv.append("--no-gc")
    for flag, value in (
        ("--gc-grace-hours", args.gc_grace_hours),
        ("--pin-evidence", args.pin_evidence),
        ("--pin-binding-sha256", args.pin_binding_sha256),
        ("--pin-authority-db", args.pin_authority_db),
    ):
        if value is not None:
            job_argv += [flag, str(value)]
    captured = io.StringIO()
    with contextlib.redirect_stdout(captured), contextlib.redirect_stderr(captured):
        code = ingest_benchmarks.main(job_argv, **run)
    log(captured.getvalue().rstrip() or f"[ingest_benchmarks] exit={code}")
    log(f"[ingest_daily] 기준지수 {benchmark.instrument_id} 최근 {sessions}거래일 exit={code}")
    return {**step, "exit": code, "sessions": sessions}


def _benchmark_history_short(
    args: argparse.Namespace,
    benchmark: Benchmark,
    last: date,
    lake_root: Path,
    sessions: Sessions,
    log: Callable[[str], None],
) -> bool:
    """게이트가 읽는 이력의 첫 거래일(끝 날 포함 N 거래일 전)에 기준지수 봉이 없는가(0 = 검사 끔)."""
    wanted = args.benchmark_history_sessions
    if wanted <= 0:
        return False
    span = sessions(args.market, last - timedelta(days=wanted * 2 + 30), last)
    if len(span) < wanted:
        log(f"[ingest_daily] 달력이 기준지수 이력 {wanted}거래일을 덮지 못한다 — 이력 검사 생략")
        return False
    first = span[-wanted][0]
    return not day_states(lake_root, args.market, [first], None, benchmark)[first][2]


def main(
    argv: Sequence[str] | None = None,
    *,
    client: httpx.Client | None = None,
    now_ns: Callable[[], int] = time.time_ns,
    environ: Mapping[str, str] | None = None,
    sessions: Sessions = exchange_sessions,
    sleep: Callable[[float], None] = time.sleep,
) -> int:
    args = build_parser().parse_args(argv)
    spec = _MARKETS[args.market]
    state_dir = Path(args.state_dir)
    lake_root = Path(args.lake_root)
    started = now_ns()
    run_day = datetime.fromtimestamp(started / 1e9, ZoneInfo(spec["tz"])).date()
    log = _Log(
        state_dir / "logs" / "ingest_daily" / f"{args.market}-{run_day.isoformat()}.log", now_ns
    )
    log(f"[ingest_daily] start market={args.market} lake={lake_root} catch_up={args.catch_up}")

    benchmark: Benchmark | None = None
    if not args.no_benchmarks:
        try:
            benchmark = load_benchmarks(
                Path(args.benchmarks) if args.benchmarks else DEFAULT_BENCHMARKS
            ).get(args.market)
        except (OSError, UniverseError) as exc:
            log(f"[ingest_daily] 기준지수 목록을 읽지 못했다: {exc}")
            return EXIT_USAGE

    env: dict[str, str] = dict(os.environ if environ is None else environ)
    if args.env_file:
        names = (
            [args.api_key_env]
            if args.market == "KR"
            else [*_KIS_QUOTE_NAMES, *FORBIDDEN_QUOTE_VARS]
        )
        if benchmark is not None:
            # 기준지수는 KIS 시세 전용 키로 받는다(KR KOSPI 도).
            names = sorted({*names, *_KIS_QUOTE_NAMES, *FORBIDDEN_QUOTE_VARS})
        try:
            loaded = read_env_file(Path(args.env_file), names)
        except OSError as exc:
            log(f"[ingest_daily] 자격 파일을 읽지 못했다({type(exc).__name__}) — {args.env_file}")
            return EXIT_USAGE
        env.update(loaded)
        # 어느 이름을 가져왔는지만 남긴다(값은 남기지 않는다).
        log(f"[ingest_daily] env-file 에서 가져온 이름: {sorted(loaded)}")

    try:
        days = _candidates(
            args.market,
            started,
            catch_up=args.catch_up,
            settle_ns=args.settle_minutes * 60 * 1_000_000_000,
            session_date=args.session_date,
            sessions=sessions,
        )
    except (ValueError, KeyError, ImportError) as exc:
        log(f"[ingest_daily] 거래일을 정하지 못했다: {type(exc).__name__}: {exc}")
        return EXIT_USAGE
    if not days:
        log("[ingest_daily] 마감된 거래일이 창 안에 없다 — 할 일 없음")
        return 0

    expected: tuple[str, ...] | None = None
    if args.market == "US":
        # 유니버스가 명시돼 있으므로 날마다 빈 종목을 셀 수 있다(job 과 같은 파일을 읽는다).
        try:
            universe = load_universe(Path(args.universe) if args.universe else US_DEFAULT_UNIVERSE)
        except (OSError, UniverseError) as exc:
            log(f"[ingest_daily] 유니버스를 읽지 못했다: {exc}")
            return EXIT_USAGE
        roster_path = Path(args.roster) if args.roster else state_dir / "us_universe_master.json"
        try:
            roster = load_us_master_roster(roster_path)
        except (OSError, ValueError) as exc:
            # 명부 없이 유니버스 전부를 쓰면 확정 실행이 다시 보지 않는 종목이 섞인다 — 쓰지 않는다.
            log(f"[ingest_daily] 명부를 읽지 못했다: {type(exc).__name__}: {exc}")
            return EXIT_USAGE
        kept, excluded = restrict_to_master(universe, roster)
        expected = tuple(member.instrument_id for member in kept)
        log(
            f"[ingest_daily] 유니버스 {universe.ref} ({len(universe.members)} 종목) · 명부 {roster_path}"
            f" (source_date={roster.source_date}) 기준 {len(expected)} 종목"
        )
        for instrument, reason in sorted(excluded.items()):
            log(f"[ingest_daily] 뺌 {instrument}: {reason}")
        if not expected:
            log("[ingest_daily] 유니버스와 명부가 겹치는 종목이 없다 — 쓰지 않는다")
            return EXIT_USAGE

    run: dict[str, Any] = {"client": client, "now_ns": now_ns, "environ": env, "sleep": sleep}
    results: list[dict[str, Any]] = []
    try:
        with _run_lock(state_dir / f"ingest_daily.{args.market}.lock", lambda: now_ns() / 1e9):
            try:
                states = day_states(lake_root, args.market, days, expected, benchmark)
            except (RuntimeError, ValueError) as exc:
                log(f"[ingest_daily] lake 를 읽지 못했다: {type(exc).__name__}: {exc}")
                return ingest_bars.EXIT_LAKE
            for day in days:
                present, missing, _bench = states[day]
                if present and not missing:
                    log(f"[ingest_daily] {day} 이미 있다 — 건너뜀")
                    results.append({"date": day.isoformat(), "exit": 0, "skipped": True})
                    continue
                job_argv = [
                    "--provider",
                    spec["provider"],
                    "--market",
                    args.market,
                    "--date",
                    day.isoformat(),
                    "--lake-root",
                    str(lake_root),
                ]
                if args.market == "KR":
                    job_argv += ["--api-key-env", args.api_key_env]
                else:
                    job_argv += [
                        "--token-cache-dir",
                        args.token_cache_dir or str(state_dir),
                        "--max-missing",
                        str(args.max_missing),
                    ]
                    if args.universe:
                        job_argv += ["--universe", args.universe]
                if present and missing:
                    # 부분 수집의 나머지만 — 받은 종목은 다시 부르지 않는다.
                    job_argv += ["--symbols", ",".join(missing)]
                elif expected is not None:
                    # US = 명부와 겹치는 종목만(유니버스 전부가 아니다 — `restrict_to_master`).
                    job_argv += ["--symbols", ",".join(expected)]
                tz = ZoneInfo(spec["tz"])
                until = datetime.combine(
                    day + timedelta(days=1), datetime.min.time(), tz
                ) + timedelta(hours=UNPUBLISHED_UNTIL_HOUR)
                maybe_unpublished = (
                    args.market == "KR"
                    and not present
                    and day == days[-1]
                    and started < int(until.timestamp() * 1e9)
                )
                if maybe_unpublished:
                    job_argv.append("--allow-empty")
                if args.dry_run:
                    job_argv.append("--dry-run")
                if args.no_gc:
                    job_argv.append("--no-gc")
                for flag, value in (
                    ("--gc-grace-hours", args.gc_grace_hours),
                    ("--pin-evidence", args.pin_evidence),
                    ("--pin-binding-sha256", args.pin_binding_sha256),
                    ("--pin-authority-db", args.pin_authority_db),
                ):
                    if value is not None:
                        job_argv += [flag, str(value)]
                captured = io.StringIO()
                with contextlib.redirect_stdout(captured), contextlib.redirect_stderr(captured):
                    code = ingest_bars.main(job_argv, **run)
                log(captured.getvalue().rstrip() or f"[ingest_bars] exit={code}")
                if maybe_unpublished and code == 0 and not args.dry_run:
                    after = day_states(lake_root, args.market, [day], expected, benchmark)
                    if not after[day][0]:
                        log(
                            f"[ingest_daily] {day} 아직 미발행(원천 0행, {until:%m-%d %H:%M} 전) — "
                            "쓴 것 없음, 다음 실행이 다시 부른다"
                        )
                        results.append(
                            {"date": day.isoformat(), "exit": EXIT_UNPUBLISHED, "unpublished": True}
                        )
                        continue
                what = "부분 채움" if present else "적재"
                log(f"[ingest_daily] {day} {what} exit={code}")
                results.append(
                    {"date": day.isoformat(), "exit": code, "refill": missing if present else []}
                )
            if benchmark is not None:
                # SB-66: a KR index day only once its 18:30 KST final close is out.
                now = now_ns()
                final_days = [
                    day
                    for day in days
                    if (ingest_benchmarks.index_final_ns(args.market, day.isoformat()) or 0) <= now
                ]
                if len(final_days) < len(days):
                    log(
                        f"[ingest_daily] 기준지수 {benchmark.instrument_id}: "
                        f"{', '.join(d.isoformat() for d in days if d not in final_days)} "
                        "은 18:30 KST 확정 전 — 이번 실행은 받지 않는다(SB-66)"
                    )
                if final_days:
                    history_short = _benchmark_history_short(
                        args, benchmark, final_days[-1], lake_root, sessions, log
                    )
                    results.append(
                        _benchmark_step(
                            args,
                            benchmark,
                            final_days,
                            states,
                            lake_root,
                            state_dir,
                            log,
                            run,
                            history_short,
                        )
                    )
                # SB-56: each board's own index (KR KOSDAQ) under the same rules — the same
                # 18:30 final-close rule too (SB-66); a board that names the direction benchmark
                # itself (KR KOSPI) was just taken.
                for board in load_board_benchmarks(
                    Path(args.benchmarks) if args.benchmarks else DEFAULT_BENCHMARKS
                ):
                    if (
                        not final_days
                        or board.market != args.market
                        or board.instrument_id == benchmark.instrument_id
                    ):
                        continue
                    board_states = day_states(lake_root, args.market, final_days, expected, board)
                    results.append(
                        _benchmark_step(
                            args,
                            board,
                            final_days,
                            board_states,
                            lake_root,
                            state_dir,
                            log,
                            run,
                            _benchmark_history_short(
                                args, board, final_days[-1], lake_root, sessions, log
                            ),
                        )
                    )
    except RuntimeError as exc:
        log(f"[ingest_daily] {exc}")
        return EXIT_USAGE

    worst = max((result["exit"] for result in results), key=lambda code: _SEVERITY.get(code, 3))
    log(
        f"[ingest_daily] done market={args.market} exit={worst} results={json.dumps(results, ensure_ascii=False)}"
    )
    return int(worst)


if __name__ == "__main__":  # pragma: no cover - 프로세스 진입점
    for stream in (sys.stdout, sys.stderr):
        if hasattr(stream, "reconfigure"):
            stream.reconfigure(errors="backslashreplace")
    raise SystemExit(main())
