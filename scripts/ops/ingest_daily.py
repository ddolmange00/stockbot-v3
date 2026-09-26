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
   (보드 전체), US = ``--provider kis_us``(커밋된 유니버스). 그 job 이 멱등이므로 이 스크립트를 몇 번
   돌려도 같은 세대가 늘지 않는다.
4. 그 시장 기준지수(`universe/benchmarks.v1.json` — KR ``KOSPI`` · US ``SPY``)의 봉이 창 안 어느 날에
   빠져 있으면 `stockbot_io.jobs.ingest_benchmarks` 로 그날부터 끝 날까지 받는다(`--no-benchmarks` 로
   끈다). 기준지수의 행·표지는 1·2 의 "있는 날" 판정에 세지 않는다. 200 거래일 이력 채움은 이 스크립트가
   아니라 ingest_benchmarks 를 `--history-sessions 260` 으로 한 번 돌린다.

자격은 환경변수로 받는다. `--env-file` 을 주면 **그 파일만** 읽고 그 시장에 필요한 이름만 가져온다
(기준지수를 받으면 두 시장 모두 KIS 시세 전용 이름 포함,
KR = `--api-key-env`(기본 ``KRX_OPENAPI_KEY``), US = ``KIS_QUOTE_APP_KEY``·``KIS_QUOTE_APP_SECRET``·
``KIS_QUOTE_ENV``·``KIS_QUOTE_BASE_URL`` 과 계좌 가드가 봐야 하는 ``KIS_QUOTE_ACCOUNT_*`` 류). 주문 키
(``KIS_APP_KEY`` 등)는 읽지 않는다. 값은 로그·출력 어디에도 없다.

로그 = ``<state-dir>/logs/ingest_daily/<market>-<실행일>.log``(추가 쓰기, 줄마다 UTC 시각). job 마다의
사실은 ``<lake-root>/../jobs/*.json`` manifest 에 있다.

종료코드: 0 = 모든 날 적재 또는 이미 있음 · 2 = provider 실패(미발행 0행 포함 — 나중에 다시) · 3 = lake
실패·충돌 · 4 = 부분 수집(결손 > `--max-missing`) · 1 = 사용법·달력·잠금·자격 파일 문제. 여러 날이면 가장
무거운 것(3 > 2 > 4 > 0).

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
from stockbot_io.normalize.bars import (  # noqa: E402
    BAR_STATUS_MISSING,
    BAR_STATUS_NO_TRADE,
    bar_coverage_of,
    listed_scope,
    session_open_ns,
)
from stockbot_io.providers.kis import FORBIDDEN_QUOTE_VARS  # noqa: E402
from stockbot_io.universe import (  # noqa: E402
    DEFAULT_BENCHMARKS,
    US_DEFAULT_UNIVERSE,
    Benchmark,
    UniverseError,
    load_benchmarks,
    load_universe,
)

EXIT_USAGE = 1
#: 여러 날의 종료코드를 하나로 — 무거운 순.
_SEVERITY = {
    ingest_bars.EXIT_LAKE: 3,
    ingest_bars.EXIT_PROVIDER: 2,
    ingest_bars.EXIT_PARTIAL: 1,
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


def exchange_sessions(market: str, start: date, end: date) -> list[tuple[date, int]]:
    """`exchange_calendars` 의 거래일과 그날 마감(조기폐장 포함). 달력 범위 밖이면 오류."""
    import exchange_calendars as xc

    calendar = xc.get_calendar(_MARKETS[market]["calendar"])
    out: list[tuple[date, int]] = []
    for session in calendar.sessions_in_range(start.isoformat(), end.isoformat()):
        close = calendar.session_close(session)
        out.append((session.date(), int(close.value)))
    return out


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


def read_env_file(path: Path, names: Sequence[str]) -> dict[str, str]:
    """`KEY=VALUE` 줄에서 `names` 에 있는 이름만. 따옴표 한 겹은 벗긴다. 값은 돌려주기만 한다."""
    wanted = set(names)
    found: dict[str, str] = {}
    for line in path.read_text(encoding="utf-8-sig").splitlines():
        text = line.strip()
        if not text or text.startswith("#") or "=" not in text:
            continue
        if text.startswith("export "):
            text = text[len("export ") :].lstrip()
        key, _, value = text.partition("=")
        key = key.strip()
        if key not in wanted:
            continue
        value = value.strip()
        if len(value) >= 2 and value[0] == value[-1] and value[0] in "'\"":
            value = value[1:-1]
        found[key] = value
    return found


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


def day_states(
    lake_root: Path,
    market: str,
    days: Sequence[date],
    expected: Sequence[str] | None = None,
    benchmark: Benchmark | None = None,
) -> dict[date, tuple[bool, list[str], bool]]:
    """날마다 (종목 일봉이 lake 에 있는가, 다시 받아야 할 종목, 기준지수 봉이 있는가). 파티션(달)마다
    한 번만 읽는다.

    있는 날 = 그날 종목 봉 행이 하나라도 있거나 종목 원천의 `coverage:` 표지가 있다. 기준지수의 행과
    표지는 세지 않는다 — 기준지수만 들어간 날이 종목 적재를 건너뛰게 하면 안 된다. 파티션이 없으면 없는
    날이다. 다시 받을 종목 = 행 없이 `MISSING` 표지만 남은 종목, 그리고 `expected`(명시 유니버스, US)를
    주면 그 멤버 중 그날 행도 `NO_TRADE` 표지도 없는 종목 — 이관분(`stock-migrate`)처럼 표지 없이 일부
    종목만 있는 날도 빈 종목을 채운다.
    """
    bench_id = benchmark.instrument_id if benchmark is not None else None
    bench_cover = (
        (benchmark.source, listed_scope([benchmark.instrument_id]))
        if benchmark is not None
        else None
    )
    states: dict[date, tuple[bool, list[str], bool]] = {}
    by_partition: dict[str, list[date]] = {}
    for day in days:
        by_partition.setdefault(
            ingest_bars.bars_partition(market, "D1", day.isoformat()), []
        ).append(day)
    for partition, group in by_partition.items():
        if (
            stockcore.lake_current_generation(str(lake_root), ingest_bars.DATASET, partition)
            is None
        ):
            states.update({day: (False, [], False) for day in group})
            continue
        outcome = stockcore.lake_read_bars(str(lake_root), market, "D1", group[0].isoformat())
        coverage = bar_coverage_of(outcome["source_revisions"])
        traded_by_ts: dict[int, set[str]] = {}
        for row in outcome["rows"]:
            traded_by_ts.setdefault(int(row["ts_ns"]), set()).add(str(row["instrument_id"]))
        for day in group:
            date_iso = day.isoformat()
            traded = set(traded_by_ts.get(session_open_ns(market, date_iso), set()))
            bench_present = bench_id is not None and bench_id in traded
            traded.discard(bench_id)  # type: ignore[arg-type]
            stock_cover = [
                entry
                for entry in coverage.coverage.get(("D1", date_iso), [])
                if entry != bench_cover
            ]
            present = bool(traded) or bool(stock_cover)
            missing = sorted(
                instrument
                for (tf, day_iso, instrument), status in coverage.statuses.items()
                if tf == "D1"
                and day_iso == date_iso
                and status == BAR_STATUS_MISSING
                and instrument not in traded
            )
            if expected is not None and present:
                no_trade = {
                    instrument
                    for (tf, day_iso, instrument), status in coverage.statuses.items()
                    if tf == "D1" and day_iso == date_iso and status == BAR_STATUS_NO_TRADE
                }
                missing = sorted(set(missing) | (set(expected) - traded - no_trade))
            states[day] = (present, missing, bench_present)
    return states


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
    """창 안에서 기준지수 봉이 빠진 가장 오래된 날부터 끝 날까지를 한 번에 받는다(이미 다 있으면 호출 0).

    ``history_short`` = 게이트가 읽는 이력의 첫날(``--benchmark-history-sessions`` 거래일 전)에 봉이 없다 —
    그때는 창이 아니라 그 이력 전체를 한 번 받는다(첫 가동·이력 유실 뒤 자기 복구, 멱등).
    """
    lacking = [index for index, day in enumerate(days) if not states[day][2]]
    step: dict[str, Any] = {"benchmark": benchmark.instrument_id}
    if history_short:
        sessions = args.benchmark_history_sessions
        log(f"[ingest_daily] 기준지수 {benchmark.instrument_id} 이력이 {sessions}거래일에 못 미친다 — 이력 적재")
    elif not lacking:
        log(f"[ingest_daily] 기준지수 {benchmark.instrument_id} 창 안 모든 날 있다 — 건너뜀")
        return {**step, "exit": 0, "skipped": True}
    else:
        sessions = len(days) - lacking[0]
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
        expected = tuple(member.instrument_id for member in universe.members)
        log(f"[ingest_daily] 유니버스 {universe.ref} ({len(expected)} 종목)")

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
                what = "부분 채움" if present else "적재"
                log(f"[ingest_daily] {day} {what} exit={code}")
                results.append(
                    {"date": day.isoformat(), "exit": code, "refill": missing if present else []}
                )
            if benchmark is not None:
                history_short = _benchmark_history_short(
                    args, benchmark, days[-1], lake_root, sessions, log
                )
                results.append(
                    _benchmark_step(
                        args, benchmark, days, states, lake_root, state_dir, log, run, history_short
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
