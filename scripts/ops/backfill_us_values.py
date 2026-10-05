#!/usr/bin/env python3
"""미장 세션 공식 거래대금 보충 — 체결이 있는데 공식 거래대금이 없는 일봉의 그 세션 값을 KIS 에서 받아
canonical ``daily_values`` 에 적는다. 봉은 건드리지 않는다.

    <python> scripts/ops/backfill_us_values.py --lake-root data/lake/canonical --state-dir data/state \\
        --env-file env/trade.env [--sessions 25] [--to YYYY-MM-DD] [--roster FILE] [--symbols A,B] \\
        [--max-symbols N] [--pause-seconds 0.1] [--dry-run] [gc 인자 = ingest_daily 와 같다]

왜: `STRATEGY.md` §2 US 유니버스 하한(20세션 평균 **공식** 거래대금 1,000만 USD)과 §6 참여율 ADV 는 세션마다 공식
거래대금을 읽는다. 이관 이력(``kis_us_daily_history`` · ``yfinance_adjusted_history``)의 봉 일부에는 그 값이 없어 그
종목이 NOT_READY 다(2026-10-05 첫 판 111종목). 그 봉은 다른 원천의 사실이라 고치지 않는다 — 그 세션의 값을 옆
데이터셋에 적고, 읽는 쪽(`stock_host::composition::daily_values`)이 봉에 자기 값이 없을 때만 이 값을 쓴다(봉의 값이
이긴다 · 둘 다 있으면 비교해 관측으로 남긴다).

하는 일:

1. 창 = XNYS 마감 + ``--settle-minutes`` 가 지난 최근 ``--sessions`` 거래일(기본 25 = 유니버스 창 20 + 생성기가 물러설
   수 있는 5, 뉴욕 날짜).
2. 대상 = 명부(``us_universe_master.v1``) 종목 가운데 창 안에 체결이 있는데(거래량 > 0) 공식 거래대금이 없는 봉이
   있고, 그 세션 값이 아직 ``daily_values`` 에 없는 종목. 봉 읽기는 Rust 다(`stockcore.bars_daily_panel`). 이미 채운
   세션은 다시 부르지 않는다 — 다시 돌리면 새 대상만 부른다. 명부 밖 이름(기준지수 ETF 등)은 유니버스·참여율이 읽지
   않으므로 대상이 아니다.
3. 종목마다 KIS 해외 기간별시세(``HHDFS76240000``, 원가 ``MODP=0`` — 매일 적재와 같은 TR·원천
   ``kis_overseas_dailyprice``)를 이력 페이저(`providers.kis_benchmark_daily`)로 받는다. KIS 표기(``BRK/B``)로 부르고
   행은 마스터 표기(``BRK.B``)다. 거래소 = 명부 상장소 → KIS 코드(`backfill_us_daily.load_roster`, 추측 없음).
4. 창 안 **모든** 세션의 ``tamt`` 를 행으로 만든다 — 봉에 값이 있는 세션도(읽는 쪽이 둘을 비교한다, 리드 승인
   2026-10-05). ``tamt`` 가 빈 세션은 값이 아니다(쓰지 않는다). 거래량 0·거래대금 0 인 행은 공식 0 으로 적는다
   (가격까지 전부 0 인 날은 페이저가 봉으로 치지 않아 적지 않는다). 거래량 0 인데 거래대금이 있는 행은 모순이라
   쓰지 않고 사유를 남긴다. 읽는 쪽은 0 이하의 값으로 봉을 채우지 않는다.
5. 행 = 티커 키(``id_scheme = TICKER``, ``permanent_id`` 비움 — 9월 세션을 오늘의 마스터로 영구 id 화하지 않는다),
   ``CONSOLIDATED``, 값 = ``tamt`` 의 정확한 십진(봉 행의 틱 → 최소 자릿수 정수, 반올림 없음). occurred = 세션 마감
   (XNYS 달력), available = 그 응답을 받은 시각, ingested = 커밋 잠금을 쥐고 행을 넘기는 시각 — 읽는 쪽은 ingested +
   15분(참조 책과 같은 유예, `daily_values.rs`)부터 읽으므로, 받기에 걸린 시간·잠금 대기가 그 유예를 먹지 않는다.
6. 커밋 = 세션 연도 파티션(``market=US/period=<YYYY>``)마다 `_open_commit.commit_partition` — 읽기 → 병합 → CAS →
   gc. 같은 값 = 재관측(첫 수신 유지), 다른 값 = 다음 revision(``supersedes``), 더 늦게 받은 revision 이 있는데 더
   이른 관측 = 쓰지 않음. 세대 계보 = 기존 계보 + 이번 행을 만든 응답들. 잠금 = ``<state-dir>/backfill_us_values.lock``
   (커밋하는 동안만).
7. 파티션마다 job manifest(``timeframe = daily_values``), 로그 = ``<state-dir>/logs/backfill_us_values/US-<실행일>.log``.

종료코드: 0 = 받을 수 있는 대상을 모두 받았다(정규화 거부·KIS 거래소 없음은 사유로 남는다) · 1 = 사용법·달력·명부·
자격 파일·잠금 · 2 = provider(처음 연속 실패 — 자격·네트워크) · 3 = lake · 4 = 남은 대상(``--max-symbols`` · 종목별
호출 실패).
자격 = ``--env-file`` 의 ``KIS_QUOTE_*`` 만(시세 전용 — 계좌 변수가 있으면 거부). 값은 로그·manifest 에 없다.

판단 권한 0: 관측 사실만 적재한다. 예약 작업을 등록하지 않는다.
"""

from __future__ import annotations

import argparse
import json
import os
import sys
import time
import uuid
from collections.abc import Callable, Iterable, Mapping, Sequence
from dataclasses import dataclass, field
from datetime import date, datetime
from pathlib import Path
from typing import Any
from zoneinfo import ZoneInfo

_OPS = Path(__file__).resolve().parent
if str(_OPS) not in sys.path:
    sys.path.insert(0, str(_OPS))

import backfill_us_daily  # noqa: E402  (같은 폴더 — 명부·창·잠금을 같이 쓴다)
import httpx  # noqa: E402
import ingest_daily  # noqa: E402
import stockcore  # noqa: E402
from stockbot_io.jobs._open_commit import REV_KEY, PartitionOutcome, commit_partition  # noqa: E402
from stockbot_io.manifest import JobManifest, add_gc_arguments, write_manifest  # noqa: E402
from stockbot_io.normalize.bars import QUALITY_HEALTHY, NormalizeError, call_kernel  # noqa: E402
from stockbot_io.providers.base import ProviderError  # noqa: E402
from stockbot_io.providers.kis import (  # noqa: E402
    FORBIDDEN_QUOTE_VARS,
    KisQuoteClient,
    QuoteCredentials,
)
from stockbot_io.providers.kis_benchmark_daily import (  # noqa: E402
    MAX_HISTORY_SESSIONS,
    BenchmarkHistory,
    KisBenchmarkDailyProvider,
)
from stockbot_io.providers.us.kis_daily import PROVIDER_ID, PROVIDER_VERSION  # noqa: E402
from stockbot_io.universe import Benchmark  # noqa: E402

MARKET = "US"
DATASET = "daily_values"
WRITER_ID = "stockbot_io.us_values_backfill"
TZ = ZoneInfo("America/New_York")
METRIC = "TRADED_VALUE"
SOURCE_METRIC = "tamt"
BASIS = "CONSOLIDATED"
CURRENCY = "USD"
ID_SCHEME = "TICKER"
#: 유니버스 창 20세션 + 생성기가 물러설 수 있는 5세션(`stock_host::us_universe::STEP_BACK_SESSIONS`).
DEFAULT_SESSIONS = 25
EXIT_USAGE = 1
EXIT_OK = backfill_us_daily.EXIT_OK
EXIT_PROVIDER = backfill_us_daily.EXIT_PROVIDER
EXIT_LAKE = backfill_us_daily.EXIT_LAKE
EXIT_PARTIAL = backfill_us_daily.EXIT_PARTIAL
_SEVERITY = {EXIT_LAKE: 3, EXIT_PROVIDER: 2, EXIT_PARTIAL: 1, EXIT_OK: 0}
ABORT_AFTER_FAILURES = backfill_us_daily.ABORT_AFTER_FAILURES


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        prog="scripts/ops/backfill_us_values.py",
        description="체결이 있는데 공식 거래대금이 없는 미장 일봉의 세션 값을 daily_values 에 채운다(봉은 그대로)",
    )
    parser.add_argument(
        "--lake-root", required=True, help="canonical lake 루트(data/lake/canonical)"
    )
    parser.add_argument(
        "--state-dir", required=True, help="로그·잠금·KIS 토큰 캐시 자리(data/state)"
    )
    parser.add_argument("--env-file", default=None, help="자격 파일(KIS_QUOTE_* 이름만 읽는다)")
    parser.add_argument(
        "--roster",
        default=None,
        help="US 명부(us_universe_master.v1, 기본 <state-dir>/us_universe_master.json)",
    )
    parser.add_argument("--symbols", default=None, help="쉼표 구분 — 대상 가운데 이 종목만")
    parser.add_argument(
        "--max-symbols",
        type=int,
        default=0,
        help="이번 실행이 부르는 종목 수 상한(0 = 없음, 나머지는 다음 실행)",
    )
    parser.add_argument(
        "--sessions",
        type=int,
        default=DEFAULT_SESSIONS,
        help=f"창의 최근 거래일 수(기본 {DEFAULT_SESSIONS}, 1..{MAX_HISTORY_SESSIONS})",
    )
    parser.add_argument(
        "--to", default=None, help="마지막 거래일 YYYY-MM-DD(뉴욕, 생략 = 마감된 최근 거래일)"
    )
    parser.add_argument(
        "--settle-minutes", type=int, default=30, help="마감 뒤 이만큼 지난 날만(기본 30)"
    )
    parser.add_argument(
        "--pause-seconds", type=float, default=0.1, help="종목 사이 쉼(초, 기본 0.1)"
    )
    parser.add_argument("--token-cache-dir", default=None, help="KIS 토큰 캐시(생략 = --state-dir)")
    parser.add_argument(
        "--lock-wait-seconds",
        type=float,
        default=900.0,
        help="커밋 잠금을 기다리는 최대 시간(기본 900)",
    )
    parser.add_argument("--dry-run", action="store_true", help="받고 병합까지만, 커밋 없음")
    add_gc_arguments(parser)
    return parser


# ── 값 ────────────────────────────────────────────────────────────────────


def exact_value(ticks: int, scale: int) -> tuple[int, int]:
    """봉 행의 거래대금 틱(``price_scale`` 자릿수) → 같은 수의 최소 자릿수 ``(value_raw, value_scale)``."""
    raw, places = int(ticks), int(scale)
    while places > 0 and raw % 10 == 0:
        raw //= 10
        places -= 1
    return raw, places


def partition_of(day_iso: str) -> str:
    """세션 날짜의 파티션(``market=US/period=<YYYY>``) — 경로 규칙은 Rust 가 가진다."""
    return stockcore.canonical_partition(DATASET, day_iso, market=MARKET)


@dataclass
class Values:
    """받은 것 — 파티션마다 행(``_rev`` = 그 행을 만든 응답의 계보 한 줄)."""

    rows: dict[str, list[dict[str, Any]]] = field(default_factory=dict)
    notes: list[str] = field(default_factory=list)


def value_rows(
    symbol: str,
    history: BenchmarkHistory,
    *,
    closes: Mapping[str, int],
    ingested_at_ns: int,
    values: Values,
) -> set[str]:
    """한 종목의 이력 → 창(``closes`` = 세션 ISO → 마감 ns) 안 세션의 값 행. 행을 만든 세션."""
    made: set[str] = set()
    for row, day in zip(history.rows, sorted(history.lineage), strict=True):
        close_ns = closes.get(day)
        turnover = row["turnover"]
        if close_ns is None or turnover is None:
            continue
        volume = int(row["volume"])
        if volume == 0 and int(turnover) != 0:
            values.notes.append(
                f"{symbol} {day}: 거래량 0 인데 거래대금 {turnover} — 모순이라 쓰지 않음"
            )
            continue
        value_raw, value_scale = exact_value(int(turnover), int(row["price_scale"]))
        revision_line = history.lineage[day]
        available = int(row["pit_available_at_ns"])
        values.rows.setdefault(partition_of(day), []).append(
            {
                "value_id": "",
                "market": MARKET,
                "instrument_id": symbol,
                "id_scheme": ID_SCHEME,
                "permanent_id": None,
                "session_date": day,
                "metric_id": METRIC,
                "source_metric_id": SOURCE_METRIC,
                "value_raw": value_raw,
                "value_scale": value_scale,
                "currency": CURRENCY,
                "basis": BASIS,
                "volume": volume,
                "source_id": PROVIDER_ID,
                "source_revision": revision_line,
                "occurred_at_ns": int(close_ns),
                "available_at_ns": available,
                "ingested_at_ns": max(int(ingested_at_ns), available),
                "quality": QUALITY_HEALTHY,
                "revision": 0,
                "supersedes": None,
                REV_KEY: revision_line,
            }
        )
        made.add(day)
    return made


# ── 대상 ──────────────────────────────────────────────────────────────────


def held_values(lake_root: Path, days: Iterable[str]) -> set[tuple[str, str]]:
    """``daily_values`` 에 이미 있는 ``(티커, 세션 ISO)`` — ``days`` 의 연도 파티션만. 읽지 못하면 ``RuntimeError``."""
    held: set[tuple[str, str]] = set()
    for partition in sorted({partition_of(day) for day in days}):
        current = stockcore.lake_current_generation(str(lake_root), DATASET, partition)
        if current is None:
            continue
        read = stockcore.lake_read_rows(str(lake_root), DATASET, partition)
        if read["quarantined"] or read["generation"] != current:
            raise RuntimeError(
                f"{DATASET}/{partition}: 격리된 파일이 있거나 읽는 사이 generation 이 바뀌었다"
            )
        for row in read["rows"]:
            if row["metric_id"] == METRIC:
                held.add((str(row["instrument_id"]), str(row["session_date"])))
    return held


def targets(
    lake_root: Path,
    window: Sequence[date],
    symbols: Sequence[str],
    held: set[tuple[str, str]],
    known_at_ns: int,
) -> dict[str, list[str]]:
    """종목 → 창 안의 체결이 있는데 공식 거래대금이 없고 아직 값이 없는 세션(ISO, 오름차순)."""
    panel = call_kernel(
        stockcore.bars_daily_panel,
        str(lake_root),
        MARKET,
        window[0].isoformat(),
        window[-1].isoformat(),
        symbols=list(symbols),
        known_at_ns=known_at_ns,
    )
    out: dict[str, list[str]] = {}
    for symbol, bars in panel["bars"].items():
        lacking = []
        for day, volume, turnover in zip(
            bars["days"], bars["volume"], bars["turnover"], strict=True
        ):
            iso = f"{day[:4]}-{day[4:6]}-{day[6:]}"
            if (
                int(volume) > 0
                and (turnover is None or turnover <= 0)
                and (symbol, iso) not in held
            ):
                lacking.append(iso)
        if lacking:
            out[str(symbol)] = sorted(lacking)
    return out


# ── 실행 ──────────────────────────────────────────────────────────────────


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
    run_day = datetime.fromtimestamp(started / 1e9, TZ).date()
    log = ingest_daily._Log(
        state_dir / "logs" / "backfill_us_values" / f"{MARKET}-{run_day.isoformat()}.log", now_ns
    )
    log(
        f"[backfill_us_values] start lake={lake_root} sessions={args.sessions} to={args.to}"
        f" max_symbols={args.max_symbols} dry_run={args.dry_run}"
    )
    if not 1 <= args.sessions <= MAX_HISTORY_SESSIONS:
        log(f"[backfill_us_values] --sessions 는 1..{MAX_HISTORY_SESSIONS} 이다")
        return EXIT_USAGE

    env: dict[str, str] = dict(os.environ if environ is None else environ)
    if args.env_file:
        names = ["KIS_QUOTE_APP_KEY", "KIS_QUOTE_APP_SECRET", "KIS_QUOTE_ENV", "KIS_QUOTE_BASE_URL"]
        try:
            loaded = ingest_daily.read_env_file(
                Path(args.env_file), [*names, *FORBIDDEN_QUOTE_VARS]
            )
        except OSError as exc:
            log(
                f"[backfill_us_values] 자격 파일을 읽지 못했다({type(exc).__name__}) — {args.env_file}"
            )
            return EXIT_USAGE
        env.update(loaded)
        log(f"[backfill_us_values] env-file 에서 가져온 이름: {sorted(loaded)}")

    roster_path = Path(args.roster) if args.roster else state_dir / "us_universe_master.json"
    try:
        roster = backfill_us_daily.load_roster(roster_path)
    except (OSError, ValueError) as exc:
        log(f"[backfill_us_values] 명부를 읽지 못했다: {type(exc).__name__}: {exc}")
        return EXIT_USAGE
    venues = dict(roster.members)
    no_venue = dict(roster.unsupported)

    try:
        window = backfill_us_daily.pick_sessions(
            started,
            sessions=args.sessions,
            to=args.to,
            settle_ns=args.settle_minutes * 60 * 1_000_000_000,
            calendar=sessions,
        )
        closes = {
            day.isoformat(): int(close_ns)
            for day, close_ns in sessions(MARKET, window[0], window[-1])
            if window[0] <= day <= window[-1]
        }
    except (ValueError, KeyError, ImportError) as exc:
        log(f"[backfill_us_values] 거래일을 정하지 못했다: {type(exc).__name__}: {exc}")
        return EXIT_USAGE
    end = window[-1]
    log(f"[backfill_us_values] 창 {window[0]}~{end} ({len(window)}거래일)")

    try:
        held = held_values(lake_root, [day.isoformat() for day in window])
        wanted = targets(lake_root, window, sorted(venues | no_venue), held, started)
    except (RuntimeError, ValueError) as exc:
        log(f"[backfill_us_values] lake 를 읽지 못했다: {type(exc).__name__}: {exc}")
        return EXIT_LAKE
    if args.symbols:
        only = {s.strip().upper() for s in args.symbols.split(",") if s.strip()}
        wanted = {symbol: days for symbol, days in wanted.items() if symbol in only}
    unaddressed = {symbol: no_venue[symbol] for symbol in sorted(wanted) if symbol in no_venue}
    todo = [(symbol, venues[symbol]) for symbol in sorted(wanted) if symbol in venues]
    log(
        f"[backfill_us_values] 이미 값이 있는 세션 {len(held)} · 대상 종목 {len(wanted)}"
        f"(세션 {sum(len(days) for days in wanted.values())}) · KIS 거래소 없음 {len(unaddressed)}"
    )

    owns_client = client is None
    http_client = client if client is not None else httpx.Client()
    token_dir = Path(args.token_cache_dir) if args.token_cache_dir else state_dir
    try:
        kis = KisQuoteClient(
            QuoteCredentials.from_env(env), http_client, token_cache_dir=token_dir, sleep=sleep
        )
    except ProviderError as exc:
        if owns_client:
            http_client.close()
        log(f"[backfill_us_values] 자격: {exc}")
        return EXIT_USAGE

    values = Values()
    budget = args.max_symbols if args.max_symbols > 0 else None
    called = 0
    left: list[str] = []
    failed: dict[str, str] = {}
    rejected: dict[str, str] = {}
    empty: list[str] = []
    stop: str | None = None
    consecutive_failures = 0
    any_success = False
    try:
        for symbol, excd in todo:
            if stop is not None or (budget is not None and called >= budget):
                left.append(symbol)
                continue
            if called:
                sleep(args.pause_seconds)
            called += 1
            provider = KisBenchmarkDailyProvider(
                kis,
                # 이력 페이저는 종목 하나를 받는다 — 기준지수 전용이 아니다(같은 TR·같은 원가 규칙).
                Benchmark(
                    market=MARKET,
                    instrument_id=symbol,
                    source=PROVIDER_ID,
                    kis_index_code=None,
                    kis_excd=excd,
                ),
                now_ns=now_ns,
            )
            try:
                raw = provider.fetch_history(end.isoformat(), len(window))
            except ProviderError as exc:
                consecutive_failures += 1
                failed[symbol] = str(exc)
                if not any_success and consecutive_failures >= ABORT_AFTER_FAILURES:
                    stop = f"처음 {consecutive_failures}종목이 모두 호출 실패(마지막: {exc}) — 자격·네트워크"
                continue
            any_success = True
            consecutive_failures = 0
            try:
                history = provider.normalize_history(raw, len(window))
            except NormalizeError as exc:
                # 같은 응답이면 다시 불러도 같은 거부다 — 사유로 남긴다.
                rejected[symbol] = str(exc)
                continue
            made = value_rows(
                symbol, history, closes=closes, ingested_at_ns=now_ns(), values=values
            )
            if not made:
                empty.append(symbol)
            missing = [day for day in wanted[symbol] if day not in made]
            if missing:
                values.notes.append(f"{symbol}: KIS 이력에 값이 없는 대상 세션 {missing}")
    finally:
        if owns_client:
            http_client.close()

    results: list[int] = []
    if stop is not None:
        results.append(EXIT_PROVIDER)
        log(f"[backfill_us_values] 멈춤 — {stop}")
    for note in values.notes[:30]:
        log(f"[backfill_us_values] {note}")
    if len(values.notes) > 30:
        log(f"[backfill_us_values] … 그 밖의 메모 {len(values.notes) - 30}")

    def finish(partition: str, outcome: PartitionOutcome | None, **fields: Any) -> int:
        exit_code = int(fields.pop("exit_code"))
        days = sorted({row["session_date"] for row in values.rows.get(partition, [])})
        manifest = JobManifest(
            job_id=f"us-values-backfill-{partition.rsplit('=', 1)[-1]}-{started}-{uuid.uuid4().hex}",
            provider=PROVIDER_ID,
            version=PROVIDER_VERSION,
            market=MARKET,
            timeframe=DATASET,
            date=days[-1] if days else end.isoformat(),
            lake_root=str(lake_root),
            partition=partition,
            rows=len(outcome.added) if outcome else 0,
            generation=outcome.generation if outcome else None,
            committed=bool(outcome and outcome.generation is not None),
            dry_run=bool(args.dry_run),
            started_at_ns=started,
            finished_at_ns=now_ns(),
            exit_code=exit_code,
            source_revisions=outcome.revisions if outcome else [],
            skipped=list(outcome.notes) if outcome else [],
            id_scheme="raw",
            missing_symbols=[f"{s}: {r}" for s, r in sorted(failed.items())],
            gc=outcome.gc if outcome else None,
            token={"issued": kis.issued_token, "cache_error": kis.cache_error},
            **fields,
        )
        path = write_manifest(lake_root, manifest)
        log(
            f"[backfill_us_values] {partition} added={manifest.rows} generation={manifest.generation}"
            f" committed={manifest.committed} exit={exit_code} manifest={path.name}"
            + (f" — {manifest.error}" if manifest.error else "")
            + (f" · {'; '.join(manifest.skipped)}" if manifest.skipped else "")
        )
        return exit_code

    if values.rows:
        try:
            with backfill_us_daily._wait_lock(
                state_dir / "backfill_us_values.lock",
                lambda: now_ns() / 1e9,
                args.lock_wait_seconds,
                sleep,
            ):
                # 잠금을 쥔 지금이 적재 시각이다 — 읽는 쪽은 이 시각 + 유예(참조 책과 같은 15분)부터 읽으므로
                # (`daily_values.rs` "Point in time"), 받기에 걸린 시간·잠금 대기가 유예를 먹지 않게 여기서 찍는다.
                staged = now_ns()
                for rows in values.rows.values():
                    for row in rows:
                        row["ingested_at_ns"] = max(staged, int(row["available_at_ns"]))
                for partition in sorted(values.rows):
                    try:
                        outcome = commit_partition(
                            lake_root,
                            DATASET,
                            partition,
                            values.rows[partition],
                            writer_id=WRITER_ID,
                            dry_run=bool(args.dry_run),
                            gc_args=args,
                            now_ns=now_ns,
                            label="backfill_us_values",
                        )
                    except (RuntimeError, ValueError, OSError) as exc:
                        results.append(
                            finish(partition, None, exit_code=EXIT_LAKE, error=f"커밋 거부: {exc}")
                        )
                        break
                    results.append(finish(partition, outcome, exit_code=EXIT_OK))
        except RuntimeError as exc:  # 잠금
            log(f"[backfill_us_values] {exc}")
            results.append(EXIT_USAGE)

    if left or failed:
        results.append(EXIT_PARTIAL)
    worst = max([EXIT_OK, *results], key=lambda code: _SEVERITY.get(code, 3))
    summary_line = {
        "window": [window[0].isoformat(), end.isoformat()],
        "targets": len(wanted),
        "target_sessions": sum(len(days) for days in wanted.values()),
        "called_symbols": called,
        "value_rows": sum(len(rows) for rows in values.rows.values()),
        "empty": len(empty),
        "left": len(left),
        "failed": len(failed),
        "failed_first": sorted(failed.items())[:5],
        "rejected": len(rejected),
        "rejected_first": sorted(rejected.items())[:5],
        "no_kis_venue": sorted(unaddressed)[:20],
        "token_issued": kis.issued_token,
    }
    log(
        f"[backfill_us_values] done exit={worst} {json.dumps(summary_line, ensure_ascii=False)}"
        + (" — 다시 돌리면 남은 대상만 부른다" if left or failed else "")
    )
    return int(worst)


if __name__ == "__main__":  # pragma: no cover - 프로세스 진입점
    for stream in (sys.stdout, sys.stderr):
        if hasattr(stream, "reconfigure"):
            stream.reconfigure(errors="backslashreplace")
    raise SystemExit(main())
