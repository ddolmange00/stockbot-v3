#!/usr/bin/env python3
"""KRX 보드 전체 일봉 이력 채움(한 번 돌리는 작업) — KOSPI·KOSDAQ 전 종목의 D1 을 최근 N 거래일만큼 lake 에 넣는다.

    <python> scripts/ops/backfill_krx_board.py --lake-root data/lake/canonical --state-dir data/state \\
        --env-file env/trade.env [--sessions 300 | --from YYYY-MM-DD] [--to YYYY-MM-DD] [--pause-seconds 1.0] \\
        [--max-fetch-days N] [--continue-on-error] [--malformed-as-missing] [--probe-holidays] \\
        [--dry-run] [gc 인자 = ingest_daily 와 같다]

과거 이력(DAT-6 · 생존편향 없는 유니버스): ``--from 2010-01-04 --to <첫 보드 표지 전날>`` = 범위 모드 — KRX Open API 일별매매가
주는 첫 날(2010-01-04, 공식 서비스 목록 "'10년01월04일 데이터부터 제공")부터 그 범위의 모든 달력 거래일. 그날 보드에는 그날
상장돼 있던 모든 종목이 실리므로(뒤에 상장폐지된 종목 포함) 이 채움이 생존편향 없는 일봉 이력이다. 날마다 보드 둘 = 호출 둘
(2010-01-04~2024-07-31 = 3,597 거래일 ≈ 7,200 호출). 장기 실행용 선택:

* ``--continue-on-error`` — 재시도 뒤에도 실패한 날은 남기고(표지 없음 → 다음 실행이 다시 부른다) 다음 날로 간다.
  ``CONSECUTIVE_FAIL_LIMIT`` 날 연속 실패하면(자격·서비스 장애) 멈춘다.
* ``--malformed-as-missing`` — 한 종목 행이 손상됐으면(수치 아님 · 가격 일부만 0) 그날 전체를 거부하지 않고 그 종목만
  ``bar-status:…:MISSING`` 표지 + manifest 사유로 남긴다(행을 지어내지 않는다).
* ``--probe-holidays`` — 범위 안의 평일 중 달력이 휴장이라 한 날마다 KOSPI 보드를 한 번 불러, 행이 오면(달력이 놓친 거래일)
  로그에 남기고 종료코드 4. 달력(`exchange_calendars` XKRX + 실측 임시휴장)이 거래일을 빠뜨리면 그날은 아예 부르지 않으므로
  이 대조가 아니면 드러나지 않는다.

왜: 공포·탐욕 주가 강도(52주 신고가·신저가 종목 수, `stockbot_io.derive.kr_highs_lows`)는 그날 보드의 모든 종목에
52주 일봉이 있어야 센다. lake 에는 이관분(`stock-migrate`, 레거시 선택 1,066 종목)만 있고, 매일 적재
(`ingest_daily.py`)는 첫 가동일부터 쌓는다. 이 작업이 그 앞을 채운다.

하는 일:

1. KRX 달력(`exchange_calendars` XKRX, `ingest_daily.exchange_sessions`)에서 마감 + `--settle-minutes` 가 지난 최근
   `--sessions` 거래일을 고른다(`--to` 를 주면 그날까지).
2. 월 파티션마다 lake 를 한 번 읽고, 그달의 거래일 중 **KRX 보드 전체 수집 표지**
   (`coverage:D1:<날>:krx_openapi:ALL`)가 이미 있는 날은 건너뛴다(호출 0) — 다시 돌리면 남은 날만 부른다(이어 하기).
3. 남은 날마다 `providers.kr.krx_daily`(ingest_bars 의 ``krx`` provider — 보드 둘 = 호출 둘)로 받는다. 실패한 호출은
   ``RETRIES`` 번 더(쉼을 늘리며), 날 사이에는 `--pause-seconds` 를 쉰다(요청 속도 제한). `--max-fetch-days` = 이번 실행이
   부르는 날 수 상한(나머지는 다음 실행).
4. **이미 있는 행은 건드리지 않는다**: 그 세션 날짜에 이미 행이 있는 종목(원천·라벨 무관 — 이관분 수정주가 포함, 09:00 으로
   붙은 이관분도 10:00 개장일의 행이다 · `held_by_session`)은 KRX 행을 버리고, 그
   종목의 체결 없음 표지도 쓰지 않는다. 다른 원천의 다른 값을 겨루지 않는다(`merge_with_committed` 규칙 — 겨루면 거부다).
   버린 수와 그중 종가가 KRX 와 다른 수는 manifest `skipped` 에 날마다 남는다(이관분 = 수정주가, KRX = 원가 — 그 사이 기업
   행위가 있던 종목). 남은 종목의 행·체결 없음 표지와 그날 ``coverage:…:ALL`` 표지를 넣는다: 표지가 있는 날의 모든 보드
   종목은 행(이관분 또는 KRX)이 있거나 체결 없음 표지가 있다.
5. 한 달치를 모아 **월 파티션마다 한 번** 커밋한다(`ingest_bars.snapshot_for_commit` — 누적 스냅샷 · CAS · 계보 합집합).
   날마다 커밋하면 달마다 세대가 거래일 수만큼 쌓인다. 호출이 실패하면 그달에 받은 날까지 커밋하고 멈춘다(종료코드 2).

잠금 = 매일 적재와 같은 ``<state-dir>/ingest_daily.KR.lock`` — 같은 달 파티션을 두 실행이 겹쳐 쓰지 않는다.
자격 = `--env-file` 에서 `--api-key-env`(기본 ``KRX_OPENAPI_KEY``) 이름 하나만 읽는다. 값은 로그·manifest 어디에도 없다.
로그 = ``<state-dir>/logs/krx_board_backfill/KR-<실행일>.log``. 파티션마다 job manifest(`<lake>/../jobs/`).

종료코드: 0 = 창의 모든 거래일에 보드 표지가 있다(이번에 채웠거나 이미 있었다) · 2 = provider 실패(멈춤 — 다시 돌리면 이어
한다) · 3 = lake 실패 · 4 = 일부 날이 남았다(`--max-fetch-days` 상한, 또는 달력 거래일인데 KRX 가 0행) · 1 = 사용법·달력·
잠금·자격 파일.

판단 권한 0: 시세 사실만 적재한다. 예약 작업을 등록하지 않는다(한 번 돌리는 작업 — 매일은 `ingest_daily.py`).
"""

from __future__ import annotations

import argparse
import json
import os
import sys
import time
import uuid
from collections.abc import Callable, Mapping, Sequence
from datetime import date, datetime, timedelta
from decimal import Decimal
from pathlib import Path
from typing import Any
from zoneinfo import ZoneInfo

_OPS = Path(__file__).resolve().parent
if str(_OPS) not in sys.path:
    sys.path.insert(0, str(_OPS))

import httpx  # noqa: E402
import ingest_daily  # noqa: E402  (같은 폴더 — 잠금·로그·달력·자격 파일 읽기를 같이 쓴다)
import stockcore  # noqa: E402
from stockbot_io.jobs import ingest_bars  # noqa: E402
from stockbot_io.manifest import (  # noqa: E402
    JobManifest,
    add_gc_arguments,
    gc_grace_ns_of,
    run_partition_gc,
    write_manifest,
)
from stockbot_io.normalize.bars import (  # noqa: E402
    BAR_STATUS_MISSING,
    BAR_STATUS_NO_TRADE,
    COVERAGE_SCOPE_ALL,
    BarConflictError,
    NormalizeError,
    bar_coverage_of,
    bar_status_marker,
    coverage_marker,
)
from stockbot_io.providers.base import ProviderError, RawRequest, source_revisions  # noqa: E402
from stockbot_io.providers.kr.krx_daily import (  # noqa: E402
    ENDPOINTS,
    PROVIDER_ID,
    PROVIDER_VERSION,
    ROWS_KEY,
    KrxDailyProvider,
    fetch_block,
)

MARKET = "KR"
TIMEFRAME = "D1"
WRITER_ID = "stockbot_io.krx_board_backfill"
EXIT_USAGE = 1
EXIT_OK = ingest_bars.EXIT_OK
EXIT_PROVIDER = ingest_bars.EXIT_PROVIDER
EXIT_LAKE = ingest_bars.EXIT_LAKE
EXIT_PARTIAL = ingest_bars.EXIT_PARTIAL
MAX_SESSIONS = 1_200
#: KRX Open API 일별매매·종목기본정보가 주는 첫 거래일(공식 서비스 목록 2026-10-04 확인).
KRX_HISTORY_START = date(2010, 1, 4)
#: 범위 모드 한 실행의 거래일 상한(2010~ 전체 ≈ 4,100).
MAX_RANGE_SESSIONS = 6_000
#: 한 날짜 조회가 실패하면 더 시도하는 횟수와 쉼(초, 시도마다 늘린다) — `ingest_market_context` 의 KRX 와 같다.
RETRIES = 2
RETRY_S = 2.0
#: ``--continue-on-error`` 에서 이만큼 날이 연달아 실패하면 멈춘다(자격·서비스 장애를 날마다 되풀이하지 않게).
CONSECUTIVE_FAIL_LIMIT = 5
_SEVERITY = {EXIT_LAKE: 3, EXIT_PROVIDER: 2, EXIT_PARTIAL: 1, EXIT_OK: 0}


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        prog="scripts/ops/backfill_krx_board.py",
        description="KRX 보드 전체 일봉을 최근 N 거래일만큼 lake 에 채운다(없는 날만, 이미 있는 행은 그대로)",
    )
    parser.add_argument(
        "--lake-root", required=True, help="canonical lake 루트(data/lake/canonical)"
    )
    parser.add_argument("--state-dir", required=True, help="로그·잠금 자리(data/state)")
    parser.add_argument(
        "--env-file", default=None, help="자격 파일(--api-key-env 이름 하나만 읽는다)"
    )
    parser.add_argument("--api-key-env", default="KRX_OPENAPI_KEY", help="KRX 키 환경변수 이름")
    parser.add_argument(
        "--sessions",
        type=int,
        default=300,
        help=f"채울 최근 거래일 수(기본 300, 1..{MAX_SESSIONS})",
    )
    parser.add_argument(
        "--from",
        dest="start",
        default=None,
        help=f"범위 모드 첫 거래일 YYYY-MM-DD({KRX_HISTORY_START} 이후) — 주면 --sessions 대신 [--from, --to] 의 모든 거래일",
    )
    parser.add_argument(
        "--to", default=None, help="마지막 거래일 YYYY-MM-DD(생략 = 마감된 최근 거래일)"
    )
    parser.add_argument(
        "--continue-on-error",
        action="store_true",
        help=f"실패한 날을 남기고 다음 날로(연속 {CONSECUTIVE_FAIL_LIMIT}날 실패면 멈춤)",
    )
    parser.add_argument(
        "--malformed-as-missing",
        action="store_true",
        help="손상된 종목 행 = 그 종목만 MISSING 표지(그날 전체를 거부하지 않는다)",
    )
    parser.add_argument(
        "--probe-holidays",
        action="store_true",
        help="범위 안 평일 휴장일마다 KOSPI 보드 한 번 — 행이 오면 달력이 놓친 거래일(종료코드 4)",
    )
    parser.add_argument(
        "--settle-minutes", type=int, default=30, help="마감 뒤 이만큼 지난 날만(기본 30)"
    )
    parser.add_argument(
        "--pause-seconds", type=float, default=1.0, help="날 사이 쉼(초, 기본 1.0 — 요청 속도 제한)"
    )
    parser.add_argument(
        "--max-fetch-days", type=int, default=0, help="이번 실행이 부르는 날 수 상한(0 = 없음)"
    )
    parser.add_argument("--dry-run", action="store_true", help="받고 검증만, 커밋 없음")
    add_gc_arguments(parser)
    return parser


def pick_sessions(
    now_ns: int,
    *,
    sessions: int,
    to: str | None,
    settle_ns: int,
    calendar: ingest_daily.Sessions,
) -> list[date]:
    """마감 + 여유가 지난 최근 `sessions` 거래일(오름차순). `to` 를 주면 그날 이하."""
    today = datetime.fromtimestamp(now_ns / 1e9, ZoneInfo("Asia/Seoul")).date()
    end = date.fromisoformat(to) if to else today
    start = end - timedelta(days=sessions * 2 + 30)
    done = [day for day, close_ns in calendar(MARKET, start, end) if close_ns + settle_ns <= now_ns]
    if len(done) < sessions:
        raise ValueError(f"달력이 {sessions}거래일을 덮지 못한다({start}~{end} 에 {len(done)}일)")
    return done[-sessions:]


def pick_range(
    now_ns: int,
    *,
    start: date,
    to: str | None,
    settle_ns: int,
    calendar: ingest_daily.Sessions,
) -> list[date]:
    """범위 모드: ``[start, to]`` 의 마감 + 여유가 지난 모든 거래일(오름차순)."""
    if start < KRX_HISTORY_START:
        raise ValueError(f"--from {start} 은 KRX 일별매매의 첫 날 {KRX_HISTORY_START} 보다 앞이다")
    today = datetime.fromtimestamp(now_ns / 1e9, ZoneInfo("Asia/Seoul")).date()
    end = date.fromisoformat(to) if to else today
    if end < start:
        raise ValueError(f"--to {end} 가 --from {start} 보다 앞이다")
    done = [day for day, close_ns in calendar(MARKET, start, end) if close_ns + settle_ns <= now_ns]
    if not done:
        raise ValueError(f"{start}~{end} 에 마감된 거래일이 없다")
    if len(done) > MAX_RANGE_SESSIONS:
        raise ValueError(f"{start}~{end} = {len(done)}거래일 > 상한 {MAX_RANGE_SESSIONS}")
    return done


def calendar_holidays(days: Sequence[date], start: date, end: date) -> list[date]:
    """``[start, end]`` 의 평일 중 거래일 목록 ``days`` 에 없는 날 — 달력이 휴장이라 한 평일."""
    sessions = set(days)
    out: list[date] = []
    day = start
    while day <= end:
        if day.weekday() < 5 and day not in sessions:
            out.append(day)
        day += timedelta(days=1)
    return out


def _close_of(row: Mapping[str, Any]) -> Decimal:
    return Decimal(int(row["close"])).scaleb(-int(row["price_scale"]))


def held_by_session(held_by_ts: Mapping[Any, Mapping[str, Any]]) -> dict[str, dict[str, Any]]:
    """`bars_held_bars` 의 ``{ts_ns: {종목: 봉}}`` → ``{세션 날짜(KST ISO): {종목: 봉}}``.

    일봉의 정체는 (종목, 세션 날짜)다 — 라벨(``ts_ns``)이 아니다. 이관분은 모든 KR 세션을 09:00 으로, 달력은 늦게 연 날
    (연초 첫 거래일 10:00)을 10:00 으로 붙이므로, 라벨로 찾으면 이미 있는 세션을 없다고 읽고 둘째 봉을 쓴다(2024-01-02 ·
    912 종목, `stock_lake::d1_session`). 한 세션이 두 라벨로 있으면 먼저 읽은 쪽을 둔다(있다는 사실만 쓴다)."""
    out: dict[str, dict[str, Any]] = {}
    seoul = ZoneInfo("Asia/Seoul")
    for ts, slot in held_by_ts.items():
        day = datetime.fromtimestamp(int(ts) // 1_000_000_000, seoul).date().isoformat()
        merged = out.setdefault(day, {})
        for instrument, bar in slot.items():
            merged.setdefault(str(instrument), bar)
    return out


def main(
    argv: Sequence[str] | None = None,
    *,
    client: httpx.Client | None = None,
    now_ns: Callable[[], int] = time.time_ns,
    environ: Mapping[str, str] | None = None,
    sessions: ingest_daily.Sessions = ingest_daily.exchange_sessions,
    sleep: Callable[[float], None] = time.sleep,
) -> int:
    args = build_parser().parse_args(argv)
    state_dir = Path(args.state_dir)
    lake_root = Path(args.lake_root)
    started = now_ns()
    run_day = datetime.fromtimestamp(started / 1e9, ZoneInfo("Asia/Seoul")).date()
    log = ingest_daily._Log(
        state_dir / "logs" / "krx_board_backfill" / f"{MARKET}-{run_day.isoformat()}.log", now_ns
    )
    log(
        f"[krx_board_backfill] start lake={lake_root} sessions={args.sessions} from={args.start}"
        f" to={args.to} pause={args.pause_seconds}s max_fetch_days={args.max_fetch_days}"
        f" continue_on_error={args.continue_on_error} malformed_as_missing={args.malformed_as_missing}"
        f" probe_holidays={args.probe_holidays} dry_run={args.dry_run}"
    )
    if args.start is None and not 1 <= args.sessions <= MAX_SESSIONS:
        log(f"[krx_board_backfill] --sessions 는 1..{MAX_SESSIONS} 이다")
        return EXIT_USAGE
    if not args.api_key_env.startswith("KRX_"):
        # 다른 비밀(KIS 앱 시크릿 등)을 KRX 로 보내지 않게.
        log("[krx_board_backfill] --api-key-env 는 KRX_ 로 시작해야 한다")
        return EXIT_USAGE
    env: dict[str, str] = dict(os.environ if environ is None else environ)
    if args.env_file:
        try:
            loaded = ingest_daily.read_env_file(Path(args.env_file), [args.api_key_env])
        except OSError as exc:
            log(
                f"[krx_board_backfill] 자격 파일을 읽지 못했다({type(exc).__name__}) — {args.env_file}"
            )
            return EXIT_USAGE
        env.update(loaded)
        log(f"[krx_board_backfill] env-file 에서 가져온 이름: {sorted(loaded)}")
    api_key = env.get(args.api_key_env, "")
    if not api_key:
        log(
            f"[krx_board_backfill] 환경변수 {args.api_key_env} 가 비어 있다 — 키는 env 이름으로만 받는다"
        )
        return EXIT_USAGE
    settle_ns = args.settle_minutes * 60 * 1_000_000_000
    try:
        if args.start is not None:
            days = pick_range(
                started,
                start=date.fromisoformat(args.start),
                to=args.to,
                settle_ns=settle_ns,
                calendar=sessions,
            )
        else:
            days = pick_sessions(
                started,
                sessions=args.sessions,
                to=args.to,
                settle_ns=settle_ns,
                calendar=sessions,
            )
    except (ValueError, KeyError, ImportError) as exc:
        log(f"[krx_board_backfill] 거래일을 정하지 못했다: {type(exc).__name__}: {exc}")
        return EXIT_USAGE
    log(f"[krx_board_backfill] 창 {days[0]}~{days[-1]} ({len(days)}거래일)")

    by_partition: dict[str, list[date]] = {}
    for day in days:
        by_partition.setdefault(
            ingest_bars.bars_partition(MARKET, TIMEFRAME, day.isoformat()), []
        ).append(day)

    owns_client = client is None
    http_client = client if client is not None else httpx.Client()
    provider = KrxDailyProvider(api_key, http_client, now_ns=now_ns)
    results: list[int] = []
    budget = args.max_fetch_days if args.max_fetch_days > 0 else None
    fetched_days = 0
    left_days: list[str] = []
    empty_days: list[str] = []
    failed_days: list[str] = []
    consecutive_failures = 0
    stop: str | None = None

    def fetch(day: date):
        attempt = 0
        while True:
            try:
                raw = provider.fetch(RawRequest(market=MARKET, date_iso=day.isoformat()))
                return raw, provider.normalize_report(
                    raw, malformed_as_missing=args.malformed_as_missing
                )
            except ProviderError:
                attempt += 1
                if attempt > RETRIES:
                    raise
                sleep(RETRY_S * attempt)

    missed_sessions: list[str] = []
    probed: list[int] = [0]

    def probe_holidays(window: list[date]) -> list[str]:
        """달력이 휴장이라 한 평일마다 KOSPI 보드 한 번. 그날 날짜의 행이 오면 달력이 놓친 거래일이다."""
        found: list[str] = []
        for day in calendar_holidays(window, window[0], window[-1]):
            bas_dd = day.strftime("%Y%m%d")
            if probed[0] or fetched_days:
                sleep(args.pause_seconds)
            probed[0] += 1
            try:
                payload = fetch_block(
                    http_client,
                    api_key,
                    ENDPOINTS[0],
                    {"basDd": bas_dd},
                    timeout_s=30.0,
                    now_ns=now_ns,
                )
            except ProviderError as exc:
                found.append(f"{day}: 조회 실패 — {exc}(휴장 확인 못 함)")
                continue
            rows = [r for r in payload.body[ROWS_KEY] if str(r.get("BAS_DD", "")).strip() == bas_dd]
            if rows:
                found.append(
                    f"{day}: 달력은 휴장인데 KOSPI 보드 {len(rows)}행 — 달력이 놓친 거래일(수집 안 함)"
                )
        for line in found:
            log(f"[krx_board_backfill] 휴장 대조 {line}")
        log(f"[krx_board_backfill] 휴장 대조 평일 {probed[0]}일 · 어긋남 {len(found)}")
        return found

    def finish(partition: str, group: list[date], **fields: Any) -> int:
        exit_code = int(fields.pop("exit_code"))
        manifest = JobManifest(
            job_id=f"krx-board-backfill-{MARKET}-{partition.rsplit('=', 1)[-1]}-{started}-{uuid.uuid4().hex}",
            provider=PROVIDER_ID,
            version=PROVIDER_VERSION,
            market=MARKET,
            timeframe=TIMEFRAME,
            date=group[-1].isoformat(),
            lake_root=str(lake_root),
            partition=partition,
            started_at_ns=started,
            finished_at_ns=now_ns(),
            exit_code=exit_code,
            dry_run=bool(args.dry_run),
            id_scheme=ingest_bars.ID_SCHEME_RAW,
            **{"rows": 0, "generation": None, "committed": False, **fields},
        )
        path = write_manifest(lake_root, manifest)
        log(
            f"[krx_board_backfill] {partition} rows={manifest.rows} generation={manifest.generation}"
            f" committed={manifest.committed} exit={exit_code} manifest={path}"
            + (f" — {manifest.error}" if manifest.error else "")
        )
        return exit_code

    try:
        with ingest_daily._run_lock(
            state_dir / f"ingest_daily.{MARKET}.lock", lambda: now_ns() / 1e9
        ):
            for partition in sorted(by_partition):
                group = by_partition[partition]
                if stop is not None:
                    left_days.extend(day.isoformat() for day in group)
                    continue
                try:
                    # 파티션 판독·봉별 최고 revision 은 Rust(`stockcore.bars_held_bars`, CLEAN-4) — 한 달치 보드
                    # 행이 파이썬 dict 로 오가지 않는다.
                    committed = stockcore.bars_held_bars(
                        str(lake_root), MARKET, TIMEFRAME, group[0].isoformat()
                    ) or {"generation": None, "source_revisions": [], "quarantined": [], "held": {}}
                    current = committed["generation"]
                    if committed["quarantined"]:
                        raise RuntimeError(f"격리된 파일이 있다: {committed['quarantined']}")
                    coverage = bar_coverage_of(committed["source_revisions"])
                except (RuntimeError, ValueError) as exc:
                    results.append(
                        finish(
                            partition,
                            group,
                            exit_code=EXIT_LAKE,
                            error=f"lake 를 읽지 못했다: {exc}",
                        )
                    )
                    stop = "lake"
                    left_days.extend(day.isoformat() for day in group)
                    continue
                todo = [
                    day
                    for day in group
                    if (PROVIDER_ID, COVERAGE_SCOPE_ALL)
                    not in coverage.coverage.get((TIMEFRAME, day.isoformat()), [])
                ]
                if not todo:
                    log(f"[krx_board_backfill] {partition} 모든 날 보드 표지 있음 — 건너뜀(호출 0)")
                    continue
                held_by_day = held_by_session(committed["held"])
                rows: list[dict[str, Any]] = []
                markers: list[str] = []
                revisions: set[str] = {
                    f"{ingest_bars.ID_SCHEME_MARKER_PREFIX}{ingest_bars.ID_SCHEME_RAW}"
                }
                notes: list[str] = []
                no_trade: list[str] = []
                missing: list[str] = []
                degraded = 0
                taken: list[date] = []
                for day in todo:
                    if stop is not None or (budget is not None and fetched_days >= budget):
                        left_days.append(day.isoformat())
                        continue
                    if fetched_days:
                        sleep(args.pause_seconds)
                    fetched_days += 1
                    try:
                        raw, report = fetch(day)
                    except (ProviderError, NormalizeError) as exc:
                        failure = f"{day}: {type(exc).__name__}: {exc}"
                        left_days.append(day.isoformat())
                        if not args.continue_on_error:
                            stop = failure
                            continue
                        # 그날만 남기고(표지 없음 → 다음 실행이 다시 부른다) 다음 날로. 연달아 실패하면 원천·자격
                        # 장애이므로 멈춘다 — 남은 날마다 호출을 태우지 않는다.
                        consecutive_failures += 1
                        failed_days.append(failure)
                        notes.append(f"{failure} — 남김(다음 실행이 다시 부른다)")
                        log(f"[krx_board_backfill] {notes[-1]}")
                        if consecutive_failures >= CONSECUTIVE_FAIL_LIMIT:
                            stop = f"{consecutive_failures}날 연속 실패 — 마지막 {failure}"
                        continue
                    consecutive_failures = 0
                    day_iso = day.isoformat()
                    if not report.rows:
                        empty_days.append(day_iso)
                        notes.append(
                            f"{day_iso}: KRX 0행 — 달력 거래일인데 원천이 비었다(표지 없음, 다음 실행이 다시 본다)"
                        )
                        continue
                    held = held_by_day.get(day_iso, {})
                    kept_held = differs = 0
                    for row in report.rows:
                        known = held.get(str(row["instrument_id"]))
                        if known is None:
                            rows.append(row)
                            continue
                        kept_held += 1
                        differs += _close_of(known) != _close_of(row)
                    fresh_no_trade = [s for s in report.no_trade_symbols if s not in held]
                    held_no_trade = len(report.no_trade_symbols) - len(fresh_no_trade)
                    no_trade.extend(f"{day_iso}:{s}" for s in fresh_no_trade)
                    # 손상된 행(`--malformed-as-missing`) — 이미 행이 있는 종목은 새 사실이 아니다.
                    fresh_missing = sorted(s for s in report.missing if s not in held)
                    missing.extend(f"{day_iso}:{s}: {report.missing[s]}" for s in fresh_missing)
                    degraded += report.degraded_rows
                    markers.append(
                        coverage_marker(TIMEFRAME, day_iso, PROVIDER_ID, COVERAGE_SCOPE_ALL)
                    )
                    markers.extend(
                        bar_status_marker(TIMEFRAME, day_iso, s, BAR_STATUS_NO_TRADE)
                        for s in fresh_no_trade
                    )
                    markers.extend(
                        bar_status_marker(TIMEFRAME, day_iso, s, BAR_STATUS_MISSING)
                        for s in fresh_missing
                    )
                    revisions.update(source_revisions(raw))
                    held_note = (
                        f" · 이미 있던 종목 {kept_held + held_no_trade}개는 그대로(그중 종가가 KRX 와 다른"
                        f" {differs}개 · KRX 체결 없음 {held_no_trade}개)"
                        if kept_held + held_no_trade
                        else ""
                    )
                    notes.append(
                        f"{day_iso}: 보드 {len(report.rows)}행{held_note} · 새 행 {len(report.rows) - kept_held}"
                        f" · 체결 없음 표지 {len(fresh_no_trade)}"
                        + (f" · 손상 행 = 결손 표지 {len(fresh_missing)}" if fresh_missing else "")
                    )
                    taken.append(day)
                    log(f"[krx_board_backfill] {notes[-1]}")
                if not taken:
                    if notes:
                        results.append(
                            finish(
                                partition, group, exit_code=EXIT_PARTIAL, skipped=notes, error=stop
                            )
                        )
                    continue
                common: dict[str, Any] = {
                    "rows": len(rows),
                    "source_revisions": sorted(revisions),
                    "no_trade_symbols": no_trade,
                    "missing_symbols": missing,
                    "degraded_rows": degraded,
                    "skipped": notes,
                }
                if args.dry_run:
                    results.append(finish(partition, taken, exit_code=EXIT_OK, **common))
                    continue
                try:
                    snapshot = ingest_bars.snapshot_for_commit(
                        lake_root,
                        MARKET,
                        TIMEFRAME,
                        taken[-1].isoformat(),
                        rows,
                        sorted(revisions),
                        current,
                        id_scheme=ingest_bars.ID_SCHEME_RAW,
                        extra_markers=markers,
                    )
                    if snapshot.expected_prev is None:
                        results.append(
                            finish(
                                partition, taken, exit_code=EXIT_OK, generation=current, **common
                            )
                        )
                        continue
                    summary = stockcore.lake_commit_bars(
                        str(lake_root),
                        MARKET,
                        TIMEFRAME,
                        taken[-1].isoformat(),
                        snapshot.rows,
                        writer_id=WRITER_ID,
                        source_revisions=snapshot.source_revisions,
                        expected_prev=snapshot.expected_prev,
                    )
                except (BarConflictError, ValueError, RuntimeError) as exc:
                    results.append(
                        finish(
                            partition,
                            taken,
                            exit_code=EXIT_LAKE,
                            error=f"커밋 거부: {exc}",
                            **common,
                        )
                    )
                    stop = stop or "lake"
                    continue
                gc_report = (
                    None
                    if args.no_gc
                    else run_partition_gc(
                        lake_root,
                        ingest_bars.DATASET,
                        partition,
                        label="krx_board_backfill",
                        grace_ns=gc_grace_ns_of(args.gc_grace_hours),
                        now_ns=now_ns(),
                        pin_registry=Path(args.pin_registry) if args.pin_registry else None,
                        pin_evidence=Path(args.pin_evidence) if args.pin_evidence else None,
                        pin_binding_sha256=args.pin_binding_sha256,
                        pin_authority_db=Path(args.pin_authority_db)
                        if args.pin_authority_db
                        else None,
                    )
                )
                results.append(
                    finish(
                        partition,
                        taken,
                        exit_code=EXIT_OK,
                        generation=int(summary["generation"]),
                        committed=True,
                        carried_pit_rows=snapshot.carried_pit_rows,
                        revised_bars=snapshot.revised,
                        gc=gc_report,
                        **common,
                    )
                )
            if args.probe_holidays and stop is None:
                missed_sessions.extend(probe_holidays(days))
    except RuntimeError as exc:  # 잠금
        log(f"[krx_board_backfill] {exc}")
        return EXIT_USAGE
    finally:
        if owns_client:
            http_client.close()

    if stop is not None and stop != "lake":
        results.append(EXIT_PROVIDER)
        log(f"[krx_board_backfill] 멈춤 — {stop}")
    if left_days or empty_days or missed_sessions:
        results.append(EXIT_PARTIAL)
    worst = max([EXIT_OK, *results], key=lambda code: _SEVERITY.get(code, 3))
    summary_line = {
        "fetched_days": fetched_days,
        "calls_before_retries": fetched_days * len(ENDPOINTS) + probed[0],
        "left_days": len(left_days),
        "first_left": left_days[:1],
        "failed_days": failed_days[:20],
        "empty_days": empty_days,
        "holidays_probed": probed[0],
        "calendar_mismatches": missed_sessions,
    }
    log(
        f"[krx_board_backfill] done exit={worst} {json.dumps(summary_line, ensure_ascii=False)}"
        + (" — 다시 돌리면 남은 날만 부른다" if left_days or empty_days else "")
    )
    return int(worst)


if __name__ == "__main__":  # pragma: no cover - 프로세스 진입점
    for stream in (sys.stdout, sys.stderr):
        if hasattr(stream, "reconfigure"):
            stream.reconfigure(errors="backslashreplace")
    raise SystemExit(main())
