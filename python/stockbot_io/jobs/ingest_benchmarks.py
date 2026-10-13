"""one-shot 기준지수 일봉 job — 한 시장 기준지수의 최근 N 거래일(이력 채움·매일 갱신 겸용) 또는 날짜 범위 백필.

    .venv/Scripts/python.exe -m stockbot_io.jobs.ingest_benchmarks --market KR|US --to YYYY-MM-DD \\
        --lake-root data/lake/canonical --token-cache-dir data/state [--history-sessions N] \\
        [--from YYYY-MM-DD] [--source benchmark|krx_openapi] [--env-file env/trade.env] \\
        [--api-key-env KRX_OPENAPI_KEY] [--benchmarks FILE] [--dry-run] [gc 인자]

기준지수 = `universe/benchmarks.v1.json`(KR ``KOSPI`` = KIS 업종 0001, US ``SPY`` = KIS 해외 AMS). 시장 방향
게이트(`BENCHMARK.MA50_MA200`)가 그 `instrument_id` 의 완료 `D1` 봉 200개 이상을, S04 등급의 잔차 모멘텀
(`derive_grade.rs` ``RESIDUAL_MIN_SESSIONS``)이 종목과 날짜를 맞춘 401 거래일을 lake `bars`
(`market=<M>/tf=D1`)에서 읽는다. 기준지수는 맥락이지 유니버스가 아니다 — 이 job 은 그 목록의 종목만 받는다.
``--reference-etf X``(US 관측 ETF, `us_reference_etfs.v1.json`) · ``--reference-index KRIDX<코드>``(국장 섹터 지수,
`kr_sector_indexes.v1.json` — KIS 업종 일자별지수, KOSPI 와 같은 TR·커밋 규칙; 정민님 결정 12, 2026-10-13)는 기준지수
대신 그 목록의 한 lane 을 받는다.

`--to` = 마감된 거래일(그 시장 현지 날짜). 마감 전이면 호출 없이 종료코드 2 — KR 지수는 그날 18:30 KST
(`KR_INDEX_FINAL_HOUR`, SB-66) 전이면 같다: KIS 업종 일별은 15:30 직후 동시호가 전 값을 주고 18:30 뒤에야
공식 종가를 준다(2026-10-08 KOSPI 6666.92 → 확정 6625.93, 10-12 실측). `--history-sessions N`(기본 5,
상한 1,000) = `--to` 이하 최근 N 거래일 — 처음 한 번은 260 정도로 이력을 채우고, 매일은 작은 N 으로 새
거래일과 정정을 받는다. 행은 월 파티션마다 `ingest_bars.snapshot_for_commit` 규칙(누적 스냅샷 · 같은 원천의
다른 값 = revision + 1 · 다른 원천의 다른 값 = 거부 · 새 행·표지 없으면 커밋 안 함)으로 커밋하고, 날짜마다
``coverage:D1:<date>:<source>:LISTED:1:<sha16>`` 표지가 같은 커밋에 들어간다. job manifest 는 커밋한
파티션마다 하나(`ingest_job.v1`).

백필(``--from``) — 거래소 달력의 ``--from``..``--to`` 거래일 전부:

* 원천 = ``--source``. ``benchmark``(기본) = 목록의 원천(KIS, 페이지를 거슬러 받는다 — 상한 1,000 거래일),
  ``krx_openapi`` = KRX Open API 지수 일별시세(KR ``KOSPI`` 만, 거래일마다 한 호출,
  `providers/krx_benchmark_daily.py`). KIS 업종 일별이 닿지 않는 오래된 이력을 채우는 길이다.
* 이미 커밋된 기준지수 봉과 겹치는 날: **같은 원천**의 봉이면 다시 받아 위 규칙(같은 값 = 재관측 · 다른 값 =
  revision + 1)에 맡기고, **다른 원천**의 봉이면 요청하지 않는다(`skipped` 에 남긴다) — 백필은 이력을 채우는
  일이지 두 원천 중 하나를 고르는 일이 아니다. 그래서 같은 명령을 다시 돌려도 새 세대가 없다(멱등).
* 범위의 거래일 하나라도 원천이 주지 않으면 아무것도 커밋하지 않고 종료코드 2 — 기준지수 이력의 구멍은 값으로
  둘 자리가 없다.

세션 표지(모든 모드) — 한 파티션 안에서 한 거래일의 봉은 한 `ts_ns` 를 갖는다. 일봉의 정체는 (종목, 세션
날짜)이고 러너는 라벨과 무관하게 세션 날짜로 읽지만(`lake_daily.rs` "The session, not the label", DAT-6),
한 세션의 라벨을 한 파티션 안에서 하나로 두는 쓰기 규칙은 그대로다. 거래소 달력의 특수 개장일(KR 신년 첫
거래일 10:00 · 수능일 10:00)에 2026-10-03 이전 수집과 이관 이력은 표준 09:00 라벨로 커밋돼 있으므로, 커밋된
세대에 그날 다른 종목의 봉이 있으면 이 job 의 봉도 **그 라벨**을 따른다(`skipped` 에 "세션 표지" 로 남긴다).
그날 봉의 라벨이 갈렸으면(2010~2026-10 실측: 2024-01-02 하나 — 이관 이력 09:00 921종목 · KRX 보드 10:00
2,578종목) 거래소 달력 개장이 그중 하나일 때만 그 라벨로 쓴다: 읽는 쪽 규칙(`stock_lake::d1_session` 3 — 원가
인쇄가 이관 이력을 이긴다)이 남기는 쪽이 거래소 자신의 인쇄이고 그 라벨이 달력 개장이다(리드 결정 2026-10-06).
이력은 다시 쓰지 않는다. 달력 개장이 갈린 라벨에 없으면 거부한다.

종료코드: 0 성공·재관측 · 2 provider(자격·HTTP·응답 형식·0행·마감 전·범위의 거래일 결손) ·
3 lake(충돌·CAS·I/O·세션 표지 불일치). 자격 = `KIS_QUOTE_*`(시세 전용) · KRX 원천이면 ``--api-key-env`` 이름
하나, 환경변수 또는 ``--env-file`` 에서 그 이름만.
"""

from __future__ import annotations

import argparse
import os
import sys
import time
from collections.abc import Callable, Mapping, Sequence
from datetime import UTC, date, datetime
from pathlib import Path
from typing import Any
from zoneinfo import ZoneInfo

import httpx
import stockcore

from ..manifest import (
    JobManifest,
    add_gc_arguments,
    gc_grace_ns_of,
    run_partition_gc,
    write_manifest,
)
from ..normalize.bars import BarConflictError, coverage_marker, listed_scope
from ..normalize.sessions import SessionError, exchange_sessions, session_close_on_or_before_ns
from ..providers.base import ProviderError
from ..providers.kis import FORBIDDEN_QUOTE_VARS, KisQuoteClient, QuoteCredentials
from ..providers.kis_benchmark_daily import (
    MAX_HISTORY_SESSIONS,
    PROVIDER_VERSION,
    KisBenchmarkDailyProvider,
)
from ..universe import (
    DEFAULT_BENCHMARKS,
    DEFAULT_REFERENCE_ETFS,
    DEFAULT_REFERENCE_INDEXES,
    UniverseError,
    load_benchmarks,
    load_board_benchmarks,
    load_reference_etfs,
    load_reference_indexes,
)
from ._state_job import read_env_file
from .ingest_bars import (
    DATASET,
    EXIT_LAKE,
    EXIT_OK,
    EXIT_PROVIDER,
    ID_SCHEME_MARKER_PREFIX,
    ID_SCHEME_RAW,
    bars_partition,
    snapshot_for_commit,
)

TIMEFRAME = "D1"
DEFAULT_HISTORY_SESSIONS = 5
WRITER_ID = "stockbot_io.benchmark_daily"
#: KR 지수 일봉이 확정되는 현지 시각(18:30 KST, SB-66 — 모듈 문서). 그 전에는 받지 않는다.
KR_INDEX_FINAL_HOUR = (18, 30)


def index_final_ns(market: str, day_iso: str) -> int | None:
    """``day_iso`` KR 지수 일봉이 확정되는 시각(ns) — KR 만, US 는 ``None``(이 규칙이 없다)."""
    if market != "KR":
        return None
    day = date.fromisoformat(day_iso)
    hour, minute = KR_INDEX_FINAL_HOUR
    final = datetime(day.year, day.month, day.day, hour, minute, tzinfo=ZoneInfo("Asia/Seoul"))
    return int(final.timestamp()) * 10**9
#: ``--source`` 값.
SOURCE_BENCHMARK = "benchmark"
SOURCE_KRX = "krx_openapi"
DEFAULT_API_KEY_ENV = "KRX_OPENAPI_KEY"
#: KIS 시세 전용 자격 이름(값은 읽기만, 출력 없음).
KIS_QUOTE_NAMES = (
    "KIS_QUOTE_APP_KEY",
    "KIS_QUOTE_APP_SECRET",
    "KIS_QUOTE_ENV",
    "KIS_QUOTE_BASE_URL",
)
_TZ = {"KR": ZoneInfo("Asia/Seoul"), "US": ZoneInfo("America/New_York")}


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        prog="python -m stockbot_io.jobs.ingest_benchmarks",
        description="시장 기준지수 일봉(최근 N 거래일 또는 날짜 범위 백필) → canonical lake bars",
    )
    parser.add_argument("--market", required=True, choices=("KR", "US"))
    parser.add_argument("--to", required=True, help="마감된 거래일 YYYY-MM-DD(그 시장 현지 날짜)")
    parser.add_argument("--lake-root", required=True)
    parser.add_argument(
        "--token-cache-dir", required=True, help="KIS 토큰 캐시(레거시와 같은 파일)"
    )
    parser.add_argument(
        "--history-sessions",
        type=int,
        default=DEFAULT_HISTORY_SESSIONS,
        help=f"--to 이하 최근 거래일 수(기본 {DEFAULT_HISTORY_SESSIONS}, 상한 {MAX_HISTORY_SESSIONS})",
    )
    parser.add_argument(
        "--from",
        dest="backfill_from",
        default=None,
        help="백필: 이 날부터 --to 까지 거래소 달력의 거래일 전부(--history-sessions 대신)",
    )
    parser.add_argument(
        "--source",
        choices=(SOURCE_BENCHMARK, SOURCE_KRX),
        default=SOURCE_BENCHMARK,
        help="원천: benchmark = 목록의 원천(KIS) · krx_openapi = KRX 지수 일별시세(KR KOSPI)",
    )
    parser.add_argument(
        "--api-key-env",
        default=DEFAULT_API_KEY_ENV,
        help=f"KRX 원천의 키 환경변수 이름(기본 {DEFAULT_API_KEY_ENV})",
    )
    parser.add_argument(
        "--env-file",
        default=None,
        help="이 파일에서 원천에 필요한 이름만 읽는다(py-module.cmd 가 넘김)",
    )
    parser.add_argument("--benchmarks", default=None, help="기준지수 목록(생략 = 커밋된 기본)")
    parser.add_argument(
        "--board",
        default=None,
        help="SB-56: 시장 방향 기준지수 대신 이 보드의 기준지수(목록의 board_benchmarks, 예 KOSDAQ)",
    )
    parser.add_argument(
        "--reference-etf",
        default=None,
        help="기준지수 대신 관측 ETF 하나(US, universe/us_reference_etfs.v1.json — QQQ·섹터 SPDR)",
    )
    parser.add_argument("--reference-etfs", default=None, help="관측 ETF 목록(생략 = 커밋된 기본)")
    parser.add_argument(
        "--reference-index",
        default=None,
        help="기준지수 대신 국장 섹터 지수 하나(KR, universe/kr_sector_indexes.v1.json — KRIDX<업종 코드>)",
    )
    parser.add_argument("--reference-indexes", default=None, help="국장 섹터 지수 목록(생략 = 커밋된 기본)")
    parser.add_argument("--dry-run", action="store_true")
    add_gc_arguments(parser)
    return parser


def _session_date(market: str, ts_ns: int) -> str:
    """봉 라벨(UTC ns) → 그 시장 현지 날짜."""
    return datetime.fromtimestamp(ts_ns / 1e9, UTC).astimezone(_TZ[market]).date().isoformat()


class _CommittedView:
    """커밋된 월 파티션 하나가 이 job 에 말하는 것 — 기준지수 봉의 원천과, 거래일마다 다른 종목 봉의 라벨."""

    def __init__(self, market: str, instrument_id: str, rows: Sequence[Mapping[str, Any]]) -> None:
        #: 날짜 → 기준지수 봉(최신 revision)의 `source_id`.
        self.held: dict[str, str] = {}
        #: 날짜 → 기준지수 아닌 봉들의 `ts_ns` 집합.
        self.labels: dict[str, set[int]] = {}
        revision: dict[str, int] = {}
        for row in rows:
            day = _session_date(market, int(row["ts_ns"]))
            if row["instrument_id"] == instrument_id:
                if int(row["revision"]) >= revision.get(day, -1):
                    revision[day] = int(row["revision"])
                    self.held[day] = str(row["source_id"])
            else:
                self.labels.setdefault(day, set()).add(int(row["ts_ns"]))


def _committed_view(
    lake_root: Path, market: str, partition: str, date_iso: str, instrument_id: str
) -> _CommittedView:
    """`partition` 의 커밋된 세대(없으면 빈 것). 격리된 파일이 있으면 라벨·보유를 말할 수 없어 오류."""
    if stockcore.lake_current_generation(str(lake_root), DATASET, partition) is None:
        return _CommittedView(market, instrument_id, [])
    outcome = stockcore.lake_read_bars(str(lake_root), market, TIMEFRAME, date_iso)
    if outcome["quarantined"]:
        raise RuntimeError(
            f"{partition} generation {outcome['generation']} 에 격리된 파일이 있다 — 보유·세션 표지를 "
            f"읽을 수 없다: {outcome['quarantined']}"
        )
    return _CommittedView(market, instrument_id, outcome["rows"])


def _session_label(
    view: _CommittedView, market: str, date_iso: str, ts_ns: int
) -> tuple[int, str | None]:
    """그날 이 파티션의 세션 표지(모듈 문서 "세션 표지") — (쓸 라벨, 바꿨으면 그 사유)."""
    labels = view.labels.get(date_iso)
    if not labels:
        return ts_ns, None
    if len(labels) > 1:
        if ts_ns in labels:
            return ts_ns, (
                f"세션 표지: {date_iso} 커밋된 봉 라벨이 {sorted(labels)} 로 갈렸다 — 거래소 달력 개장 {ts_ns}"
                " 로 쓴다(d1_session 이 남기는 거래소 인쇄의 라벨, 이력은 그대로)"
            )
        raise RuntimeError(
            f"{market} {date_iso}: 커밋된 세대의 봉 라벨이 {sorted(labels)} 로 갈리고 거래소 달력 개장 "
            f"{ts_ns} 은 그중에 없다 — 이 거래일의 세션 표지를 정할 수 없다"
        )
    (label,) = labels
    if label == ts_ns:
        return ts_ns, None
    return label, (
        f"세션 표지: {date_iso} 는 거래소 달력 개장 {ts_ns} 이지만 커밋된 세대의 그날 봉이 {label} 로 "
        "라벨돼 있어 그 라벨을 따른다"
    )


def main(
    argv: Sequence[str] | None = None,
    *,
    client: httpx.Client | None = None,
    now_ns: Callable[[], int] = time.time_ns,
    environ: Mapping[str, str] | None = None,
    sleep: Callable[[float], None] = time.sleep,
) -> int:
    args = build_parser().parse_args(argv)
    env: dict[str, str] = dict(os.environ if environ is None else environ)
    started = now_ns()
    lake_root = Path(args.lake_root)
    try:
        if args.reference_etf:
            if args.market != "US" or args.benchmarks or args.reference_index:
                raise UniverseError(
                    "--reference-etf 는 --market US 이고 --benchmarks 와 함께 쓰지 않는다"
                )
            benchmark = load_reference_etfs(
                Path(args.reference_etfs) if args.reference_etfs else DEFAULT_REFERENCE_ETFS
            )[args.reference_etf]
        elif args.reference_index:
            if args.market != "KR" or args.benchmarks or args.board or args.source == SOURCE_KRX:
                raise UniverseError(
                    "--reference-index 는 --market KR 이고 --benchmarks · --board · --source krx_openapi"
                    " 와 함께 쓰지 않는다"
                )
            benchmark = load_reference_indexes(
                Path(args.reference_indexes) if args.reference_indexes else DEFAULT_REFERENCE_INDEXES
            )[args.reference_index]
        elif args.board:
            matched = [
                held
                for held in load_board_benchmarks(
                    Path(args.benchmarks) if args.benchmarks else DEFAULT_BENCHMARKS
                )
                if held.market == args.market and held.board == args.board
            ]
            if not matched:
                raise KeyError(f"{args.market} {args.board} 보드 기준지수가 목록에 없다")
            benchmark = matched[0]
        else:
            benchmark = load_benchmarks(
                Path(args.benchmarks) if args.benchmarks else DEFAULT_BENCHMARKS
            )[args.market]
    except (OSError, UniverseError, KeyError) as exc:
        print(f"[ingest_benchmarks] 기준지수 목록: {type(exc).__name__}: {exc}", file=sys.stderr)
        return EXIT_PROVIDER
    try:
        to_partition = bars_partition(args.market, TIMEFRAME, args.to)
    except ValueError as exc:
        print(f"[ingest_benchmarks] --to {args.to}: {exc}", file=sys.stderr)
        return EXIT_PROVIDER
    krx = args.source == SOURCE_KRX
    source_id = "krx_openapi" if krx else benchmark.source
    provider_version = PROVIDER_VERSION
    if krx:
        from ..providers.krx_benchmark_daily import PROVIDER_VERSION as KRX_VERSION

        provider_version = KRX_VERSION
    token: dict[str, Any] | None = None

    def finish(
        *,
        exit_code: int,
        partition: str,
        date_iso: str,
        rows: int = 0,
        generation: int | None = None,
        committed: bool = False,
        source_revisions: list[str] | None = None,
        carried: int = 0,
        revised: list[str] | None = None,
        skipped: list[str] | None = None,
        gc: dict[str, Any] | None = None,
        error: str | None = None,
    ) -> int:
        job_id = (
            f"benchmark-{args.market}-{benchmark.instrument_id}-{date_iso}-{started}-{os.getpid()}"
        )
        manifest = JobManifest(
            job_id=job_id,
            provider=f"benchmark:{source_id}",
            version=provider_version,
            market=args.market,
            timeframe=TIMEFRAME,
            date=date_iso,
            lake_root=str(lake_root),
            partition=partition,
            rows=rows,
            generation=generation,
            committed=committed,
            dry_run=bool(args.dry_run),
            started_at_ns=started,
            finished_at_ns=now_ns(),
            exit_code=exit_code,
            source_revisions=source_revisions or [],
            carried_pit_rows=carried,
            id_scheme=ID_SCHEME_RAW,
            revised_bars=revised or [],
            skipped=skipped or [],
            gc=gc,
            token=token,
            error=error,
        )
        path = write_manifest(lake_root, manifest)
        stream = sys.stdout if exit_code == EXIT_OK else sys.stderr
        print(
            f"[ingest_benchmarks] {benchmark.instrument_id} {partition} rows={rows} "
            f"generation={generation} committed={committed} exit={exit_code} manifest={path}",
            file=stream,
        )
        if error:
            print(f"[ingest_benchmarks] {error}", file=sys.stderr)
        return exit_code

    def fail(code: int, error: str) -> int:
        return finish(exit_code=code, partition=to_partition, date_iso=args.to, error=error)

    if krx:
        from ..providers.krx_benchmark_daily import KRX_INDEX

        if args.market != "KR" or benchmark.instrument_id not in KRX_INDEX:
            return fail(
                EXIT_PROVIDER, f"--source {SOURCE_KRX} 는 KR {'·'.join(KRX_INDEX)} 만 받는다"
            )
    if args.env_file:
        names = [args.api_key_env] if krx else [*KIS_QUOTE_NAMES, *FORBIDDEN_QUOTE_VARS]
        try:
            env.update(read_env_file(Path(args.env_file), names))
        except OSError as exc:
            return fail(EXIT_PROVIDER, f"--env-file 을 읽지 못했다({type(exc).__name__})")
    backfill = args.backfill_from is not None
    if not backfill and not 1 <= args.history_sessions <= MAX_HISTORY_SESSIONS:
        return fail(EXIT_PROVIDER, f"--history-sessions 는 1..{MAX_HISTORY_SESSIONS} 이다")
    try:
        close_ns = session_close_on_or_before_ns(args.market, args.to)
    except ValueError as exc:
        return fail(EXIT_PROVIDER, f"session calendar: {exc}")
    if started < close_ns:
        return fail(
            EXIT_PROVIDER,
            f"{args.to} {args.market} 정규장이 아직 끝나지 않았다 — 확정되지 않은 일봉은 받지 않는다",
        )
    final_ns = index_final_ns(args.market, args.to)
    if final_ns is not None and started < final_ns:
        return fail(
            EXIT_PROVIDER,
            f"{args.to} KR 지수 일봉은 18:30 KST 에 확정된다 — 잠정값은 받지 않는다(SB-66)",
        )

    # 커밋된 월 파티션(보유·세션 표지) — 파티션마다 한 번 읽는다.
    views: dict[str, _CommittedView] = {}

    def view_of(partition: str, date_iso: str) -> _CommittedView:
        if partition not in views:
            views[partition] = _committed_view(
                lake_root, args.market, partition, date_iso, benchmark.instrument_id
            )
        return views[partition]

    skipped: list[str] = []
    try:
        if backfill:
            first = date.fromisoformat(args.backfill_from)
            last = date.fromisoformat(args.to)
            if first > last:
                return fail(
                    EXIT_PROVIDER, f"--from {args.backfill_from} 이 --to {args.to} 보다 늦다"
                )
            sessions = [day for day, _close in exchange_sessions(args.market, first, last)]
        elif krx:
            last = date.fromisoformat(args.to)
            window = [
                day
                for day, _close in exchange_sessions(
                    args.market, date(last.year - 5, last.month, 1), last
                )
            ]
            sessions = window[-args.history_sessions :]
        else:
            sessions = []
    except (SessionError, ValueError) as exc:
        return fail(EXIT_PROVIDER, f"session calendar: {exc}")
    if backfill and not sessions:
        return fail(EXIT_PROVIDER, f"{args.backfill_from}..{args.to} 에 거래일이 없다")

    # 백필: 다른 원천이 이미 커밋한 날은 요청하지 않는다(모듈 문서 "백필").
    targets: list[date] = list(sessions)
    if backfill:
        try:
            targets = []
            other: list[str] = []
            for day in sessions:
                iso = day.isoformat()
                held = view_of(bars_partition(args.market, TIMEFRAME, iso), iso).held.get(iso)
                if held is None or held == source_id:
                    targets.append(day)
                else:
                    other.append(f"{iso}({held})")
        except (ValueError, RuntimeError) as exc:
            return fail(EXIT_LAKE, f"lake 읽기 거부: {exc}")
        if other:
            skipped.append(
                f"다른 원천이 커밋한 거래일 {len(other)}개는 요청하지 않음: {other[0]}..{other[-1]}"
            )
        if not targets:
            return finish(
                exit_code=EXIT_OK,
                partition=to_partition,
                date_iso=args.to,
                skipped=[*skipped, "범위의 모든 거래일을 다른 원천이 이미 커밋했다 — 호출 0"],
            )

    owns_client = client is None
    http_client = client if client is not None else httpx.Client()
    try:
        # (날짜, 행, 계보 한 줄), 날짜 순.
        entries: list[tuple[str, dict[str, Any], str]] = []
        skipped_zero: list[str] = []
        if krx:
            from ..providers.krx_benchmark_daily import KrxBenchmarkDailyProvider

            try:
                krx_provider = KrxBenchmarkDailyProvider(
                    env.get(args.api_key_env, ""), http_client, benchmark, now_ns=now_ns
                )
                fetched = krx_provider.normalize(krx_provider.fetch_sessions(targets))
            except (ProviderError, ValueError) as exc:
                return fail(EXIT_PROVIDER, f"{type(exc).__name__}: {exc}")
            for row in fetched.rows:
                iso = _session_date(args.market, int(row["ts_ns"]))
                entries.append((iso, row, fetched.lineage[iso]))
        else:
            try:
                kis = KisQuoteClient(
                    QuoteCredentials.from_env(env),
                    http_client,
                    token_cache_dir=Path(args.token_cache_dir),
                    sleep=sleep,
                )
            except ProviderError as exc:
                return fail(EXIT_PROVIDER, f"ProviderError: {exc}")
            provider = KisBenchmarkDailyProvider(kis, benchmark, now_ns=now_ns)
            count = args.history_sessions
            if backfill:
                count = sum(1 for day in sessions if day >= targets[0])
                if count > MAX_HISTORY_SESSIONS:
                    return fail(
                        EXIT_PROVIDER,
                        f"{targets[0]}..{args.to} = {count} 거래일 — KIS 한 실행 상한 "
                        f"{MAX_HISTORY_SESSIONS} 을 넘는다(--to 를 나눠 돌리거나 KR 은 --source {SOURCE_KRX})",
                    )
            try:
                raw = provider.fetch_history(args.to, count)
                history = provider.normalize_history(raw, count)
            except (ProviderError, ValueError) as exc:
                token = {"issued": kis.issued_token, "cache_error": kis.cache_error}
                return fail(EXIT_PROVIDER, f"{type(exc).__name__}: {exc}")
            token = {"issued": kis.issued_token, "cache_error": kis.cache_error}
            wanted = {day.isoformat() for day in targets} if backfill else None
            for row, date_iso in zip(history.rows, sorted(history.lineage), strict=True):
                if wanted is None or date_iso in wanted:
                    entries.append((date_iso, row, history.lineage[date_iso]))
            skipped_zero = [
                f"휴장일 채움(전부 0) 건너뜀: {day}" for day in history.skipped_zero_days
            ]
        if not entries:
            return fail(EXIT_PROVIDER, f"{benchmark.instrument_id} {args.to} 이하 행 0개")
        if backfill:
            received = {iso for iso, _row, _line in entries}
            missing = [day.isoformat() for day in targets if day.isoformat() not in received]
            if missing:
                return fail(
                    EXIT_PROVIDER,
                    f"원천 {source_id} 가 범위의 거래일 {len(missing)}개를 주지 않았다"
                    f"({missing[0]}..{missing[-1]}) — 기준지수 이력에 구멍을 두지 않는다, 커밋 0"
                    + (f"(KR 은 --source {SOURCE_KRX})" if not krx and args.market == "KR" else ""),
                )

        scope = listed_scope([benchmark.instrument_id])
        id_marker = f"{ID_SCHEME_MARKER_PREFIX}{ID_SCHEME_RAW}"
        by_partition: dict[str, list[dict[str, Any]]] = {}
        dates: dict[str, list[str]] = {}
        lines: dict[str, list[str]] = {}
        relabelled: dict[str, list[str]] = {}
        try:
            for date_iso, row, line in entries:
                partition = bars_partition(args.market, TIMEFRAME, date_iso)
                label, why = _session_label(
                    view_of(partition, date_iso), args.market, date_iso, int(row["ts_ns"])
                )
                if why is not None:
                    row = {**row, "ts_ns": label}
                    relabelled.setdefault(partition, []).append(why)
                by_partition.setdefault(partition, []).append(row)
                dates.setdefault(partition, []).append(date_iso)
                lines.setdefault(partition, []).append(line)
        except (ValueError, RuntimeError) as exc:
            return fail(EXIT_LAKE, f"lake 읽기 거부: {exc}")

        worst = EXIT_OK
        for partition in sorted(by_partition):
            rows = by_partition[partition]
            days = dates[partition]
            notes = [*skipped, *relabelled.get(partition, []), *skipped_zero]
            lineage = sorted({id_marker, *lines[partition]})
            markers = [coverage_marker(TIMEFRAME, day, source_id, scope) for day in days]
            common: dict[str, Any] = {
                "partition": partition,
                "date_iso": days[-1],
                "rows": len(rows),
                "source_revisions": lineage,
            }
            if args.dry_run:
                finish(exit_code=EXIT_OK, skipped=notes, **common)
                continue
            try:
                current = stockcore.lake_current_generation(str(lake_root), DATASET, partition)
                snapshot = snapshot_for_commit(
                    lake_root,
                    args.market,
                    TIMEFRAME,
                    days[-1],
                    rows,
                    lineage,
                    current,
                    id_scheme=ID_SCHEME_RAW,
                    extra_markers=markers,
                )
            except BarConflictError as exc:
                worst = EXIT_LAKE
                finish(exit_code=EXIT_LAKE, error=f"커밋된 세대와 충돌: {exc}", **common)
                continue
            except (ValueError, RuntimeError) as exc:
                worst = EXIT_LAKE
                finish(exit_code=EXIT_LAKE, error=f"lake 거부: {exc}", **common)
                continue
            # `CURRENT - 1` = 새 행·새 표지가 없고 응답 계보도 이미 세대에 있다(ingest_bars 멱등 규칙). 그 경로는 이
            # job 이 방금 쓴 세대를 다시 쓰는 재시도에만 같은 generation 을 돌려준다 — 그 사이 다른 writer(종목 일봉·
            # 아틀라스)가 같은 달 파티션에 커밋했으면 CAS 충돌(종료 3)이다. 기준지수 창은 매 실행 다시 받으므로
            # (`scripts/ops/ingest_daily.py` 4) 같은 응답을 다시 받는 일이 흔하다 — 쓸 것이 없으니 재관측으로 끝낸다.
            reobserved = snapshot.expected_prev is None or (
                current is not None and snapshot.expected_prev == current - 1
            )
            if reobserved:
                finish(
                    exit_code=EXIT_OK,
                    generation=current,
                    carried=snapshot.carried_pit_rows,
                    skipped=["재관측: 새 행·새 표지가 없다 — 커밋하지 않는다", *notes],
                    **common,
                )
                continue
            try:
                summary = stockcore.lake_commit_bars(
                    str(lake_root),
                    args.market,
                    TIMEFRAME,
                    days[-1],
                    snapshot.rows,
                    writer_id=WRITER_ID,
                    source_revisions=snapshot.source_revisions,
                    expected_prev=snapshot.expected_prev,
                )
            except (ValueError, RuntimeError) as exc:
                worst = EXIT_LAKE
                finish(exit_code=EXIT_LAKE, error=f"lake 거부: {exc}", **common)
                continue
            gc_report = (
                None
                if args.no_gc
                else run_partition_gc(
                    lake_root,
                    DATASET,
                    partition,
                    label="ingest_benchmarks",
                    grace_ns=gc_grace_ns_of(args.gc_grace_hours),
                    now_ns=now_ns(),
                    pin_registry=Path(args.pin_registry) if args.pin_registry else None,
                    pin_evidence=Path(args.pin_evidence) if args.pin_evidence else None,
                    pin_binding_sha256=args.pin_binding_sha256,
                    pin_authority_db=Path(args.pin_authority_db) if args.pin_authority_db else None,
                )
            )
            finish(
                exit_code=EXIT_OK,
                generation=int(summary["generation"]),
                committed=True,
                carried=snapshot.carried_pit_rows,
                revised=snapshot.revised,
                skipped=notes,
                gc=gc_report,
                **common,
            )
        return worst
    finally:
        if owns_client:
            http_client.close()


if __name__ == "__main__":  # pragma: no cover - 프로세스 진입점
    raise SystemExit(main())
