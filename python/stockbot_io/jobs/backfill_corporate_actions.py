"""기업행위 **과거 이력** 백필 → lake `events.v1` (`plan/DAT.md` DAT-13) — 재개 가능 · 호출 예산 원장.

    python -m stockbot_io.jobs.backfill_corporate_actions --source dart_ds005 --from 2023-08-01 [--to 2026-10-03] \\
        --lake-root data/lake/canonical --symbol-master data/lake/canonical \\
        --ledger data/state/ca_backfill/dart_ds005.json [--daily-cap 18000] [--commit]
    python -m stockbot_io.jobs.backfill_corporate_actions --source kis_ksd --from 2023-08-01 \\
        --lake-root data/lake/canonical --symbol-master data/lake/canonical --token-cache-dir data/state \\
        --ledger data/state/ca_backfill/kis_ksd.json [--commit]
    python -m stockbot_io.jobs.backfill_corporate_actions --source massive_ca [--from <오늘-730일>] \\
        --lake-root data/lake/canonical --symbol-master data/lake/canonical \\
        --ledger data/state/ca_backfill/massive_ca.json [--commit]
    python -m stockbot_io.jobs.backfill_corporate_actions --source tiingo_actions [--from 2010-01-04] \\
        [--symbols A,B | --symbols-file F] --lake-root data/lake/canonical --symbol-master data/lake/canonical \\
        --ledger data/state/ca_backfill/tiingo_actions.json [--pause-seconds 75] [--commit]

원천마다 기존 수집기를 그대로 쓰고(같은 provider · 같은 events 행 · 같은 병합 `ingest_kr_events.commit_partition_events`)
기간만 과거로 나눠 돈다. 단위 = 기간 창 하나(``--window-days``):

* ``dart_ds005`` — 90일 창(DART 목록 API 의 회사 미지정 상한)마다 주요사항보고 목록 + **기업행위 8종만**(유상·무상·유무상
  증자 · 감자 · 합병 · 분할 · 분할합병 · 주식교환, `dart_major_reports.CORPORATE_ACTION_ENDPOINTS`)의 세부를 (회사, 종류)마다
  창의 최초접수일 범위로 한 번(세부 API 의 최초접수일 규칙 · 정정 공시면 730일 앞당김 — 일상 수집과 같은 규칙), 그리고
  거래소공시 목록의 주식분할·병합 결정(``--no-split-filings`` 로 끔). 다른 28종의 행은 만들지 않는다(일상 수집이 이미 그
  종류의 최근 행을 갖고 있고, 세부를 부르지 않은 판을 MISSING 사건으로 남기면 정정처럼 보인다).
* ``kis_ksd`` — 예탁원 일정 중 가격 기준 5종(유상증자·무상증자·액면교체·자본감소·합병분할)을 ``F_DT``~``T_DT`` 창(기본
  92일)마다 연속조회 끝까지. 러너와 같은 시세 키라 정규장 창에서는 거부(``--allow-market-hours``).
* ``massive_ca`` — 분할은 기간 전체 한 단위(5000행/쪽), 배당은 92일 창. 무료 = 분당 5회 · 이력 2년 — ``--from`` 기본은
  오늘-730일이고 그보다 이르면 거부(``--beyond-basic-history`` = 유료 계정일 때만).
* ``tiingo_actions`` — **종목 하나 = 단위 하나 = 호출 하나**(Tiingo EOD ``/tiingo/daily/<ticker>/prices`` 의 전 이력, 행의
  ``splitFactor``·``divCash`` → `providers.us.tiingo_actions`). 종목 = ``--symbols``·``--symbols-file`` 또는 기본 US 러너
  유니버스 + 기준지수 SPY(2026-10-04 원가 백필 `backfill_us_history.py` 와 같은 136 — 그 달에 이미 센 고유 종목이라 월 고유
  한도를 더 쓰지 않는다). 무료 = 시간 50(쉼 ``--pause-seconds`` 기본 75초) · 일 1,000(원장 일 상한 기본 950) · 월 고유 종목
  500(한 실행의 종목이 500 을 넘으면 거부 — 달 안의 여러 실행 합계는 호출자가 센다). 404(Tiingo 가 모르는 종목)는 그 단위
  ``FAILED`` — 다음 실행이 한 번 더 부른다.

**원장**(``--ledger``, `stockbot_io.backfill_ledger`): 호출마다 **먼저** UTC 날짜별 사용량을 예약해 파일에 쓴다. 일 상한
(``--daily-cap``, 기본 DART 18,000 = OpenDART 개인 일 20,000 아래 · KSD 2,000 · Massive 7,000 = 5/분 × 1,440분 아래)에
닿으면 그 단위는 끝내지 않고 멈춘다(exit 0, 남은 단위 수 출력) — 다음 실행이 그 단위부터 다시 한다. ``DONE`` 단위는 다시
부르지 않는다. 한 단위에서 호출 실패가 하나라도 있으면 그 단위는 **커밋하지 않고** ``FAILED`` 로 남는다(세부가 빠진
판을 사건으로 남기지 않는다 — ``--accept-partial`` 이면 있는 만큼 커밋하고 DONE).

PIT: 행의 공개 시각은 원천이 준 것 그대로다 — DART = 그 공시의 접수일(과거 날짜), KSD·Massive 분할·Tiingo = **지금 받은 순간**
(과거에 알 수 있었다고 지어내지 않는다; IDEAL_PIT 재생에서 과거 뷰는 이 행을 쓰지 않는다), Massive 배당 = 선언일.

기본 = dry-run(커밋 없음, 단위마다 manifest 를 표준 출력에 — 호출은 실제로 하고 원장에 센다). 종료코드: 0 = 끝까지 또는
예산으로 멈춤 · 1 = 사용법 · 2 = 실패한 단위가 있다(원장에 사유) · 3 = lake 실패. 키는 환경변수 **이름**으로만
(``--api-key-env``: DART_API_KEY · POLYGON_API_KEY · TIINGO_API_KEY, ``KIS_QUOTE_*``). 판단 권한 0.
"""

from __future__ import annotations

import argparse
import json
import os
import sys
import time
import uuid
from collections.abc import Callable, Sequence
from datetime import date, datetime, timedelta
from pathlib import Path
from typing import Any

import httpx

from .. import events_layout
from ..backfill_ledger import DONE, FAILED, BackfillLedger, LedgerBudget, LedgerError
from ..manifest import (
    JobManifest,
    add_gc_arguments,
    gc_grace_ns_of,
    run_partition_gc,
    write_manifest,
)
from ..providers.base import CallBudget, ProviderError, RawRequest
from ..providers.kis import KisQuoteClient, QuoteCredentials
from ..providers.kis_observe import ZONES, runner_window
from ..providers.kr import dart_major_reports as dart
from ..providers.kr import kis_ksd_schedule as ksd
from ..providers.kr.dart_client import MAX_LIST_DAYS, DartClient
from ..providers.us import massive_corporate_actions as massive
from ..providers.us import tiingo_actions
from ..providers.us.tiingo_daily import TiingoClient
from ..universe import US_DEFAULT_UNIVERSE, load_benchmarks, load_universe
from .ingest_kr_events import (
    KEY_NAMES,
    KIS_MIN_INTERVAL_S,
    WRITERS,
    commit_partition_events,
    group_by_partition,
)

SOURCES = ("dart_ds005", "kis_ksd", "massive_ca", "tiingo_actions")
MARKETS = {"dart_ds005": "KR", "kis_ksd": "KR", "massive_ca": "US", "tiingo_actions": "US"}
EXIT_OK, EXIT_USAGE, EXIT_PROVIDER, EXIT_LAKE = 0, 1, 2, 3
PROVIDER_VERSIONS = {
    "dart_ds005": dart.PROVIDER_VERSION,
    "kis_ksd": ksd.PROVIDER_VERSION,
    "massive_ca": massive.PROVIDER_VERSION,
    "tiingo_actions": tiingo_actions.PROVIDER_VERSION,
}
#: tiingo_actions = Tiingo 무료 일 1,000 아래.
DEFAULT_DAILY_CAP = {
    "dart_ds005": 18_000,
    "kis_ksd": 2_000,
    "massive_ca": 7_000,
    "tiingo_actions": 950,
}
DEFAULT_WINDOW_DAYS = {
    "dart_ds005": MAX_LIST_DAYS,
    "kis_ksd": 92,
    "massive_ca": 92,
    "tiingo_actions": 1,
}
#: Tiingo 의 이력 시작(lake US D1 의 가장 이른 날 — `backfill_us_history.FIRST_DAY` 와 같다).
TIINGO_FIRST_DAY = date(2010, 1, 4)
#: Tiingo 무료 월 고유 종목 한도 — 한 실행의 종목 수 상한.
TIINGO_MONTHLY_UNIQUE = 500
#: 이 백필이 쓰는 원천의 키 이름(수집 job 의 것 + Tiingo).
BACKFILL_KEY_NAMES = {**KEY_NAMES, "tiingo_actions": ("TIINGO_API_KEY", ("TIINGO_",))}
BACKFILL_WRITERS = {**WRITERS, "tiingo_actions": "stockbot_io.tiingo_actions"}
#: 예탁원 일정 중 가격 기준을 바꾸는 종류(`kis_ksd_schedule.SCHEDULES` 의 경로 끝).
KSD_KINDS = ("paidin-capin", "bonus-issue", "merger-split", "rev-split", "cap-dcrs")
#: 한 실행의 호출 상한 기본값(원장의 일 상한과 별개 — 둘 중 먼저 닿는 쪽에서 멈춘다).
DEFAULT_RUN_CALLS = 1_000_000


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter
    )
    parser.add_argument("--source", required=True, choices=SOURCES)
    parser.add_argument(
        "--from", dest="start", default=None, help="시작 날짜(포함). massive_ca 기본 = 오늘-730일"
    )
    parser.add_argument("--to", dest="end", default=None, help="끝 날짜(포함, 기본 = 오늘 현지)")
    parser.add_argument("--window-days", type=int, default=None)
    parser.add_argument("--lake-root", required=True)
    parser.add_argument("--symbol-master", default=None)
    parser.add_argument("--symbol-provider", default="kis")
    parser.add_argument(
        "--ledger", required=True, help="원장 파일(data/state/ca_backfill/<source>.json)"
    )
    parser.add_argument("--daily-cap", type=int, default=None, help="UTC 하루 호출 상한(원장)")
    parser.add_argument("--max-calls", type=int, default=None, help="이번 실행의 호출 상한")
    parser.add_argument(
        "--max-units", type=int, default=None, help="이번 실행이 처리할 단위 수 상한"
    )
    parser.add_argument("--api-key-env", default=None)
    parser.add_argument("--token-cache-dir", default=None, help="kis_ksd 토큰 캐시(data/state)")
    parser.add_argument("--allow-market-hours", action="store_true")
    parser.add_argument("--no-split-filings", dest="split_filings", action="store_false")
    parser.add_argument("--accept-partial", action="store_true")
    parser.add_argument("--beyond-basic-history", action="store_true")
    parser.add_argument("--symbols", default=None, help="tiingo_actions: 쉼표 구분 종목")
    parser.add_argument(
        "--symbols-file", default=None, help="tiingo_actions: 한 줄에 종목 하나(# 뒤는 주석)"
    )
    parser.add_argument(
        "--pause-seconds",
        type=float,
        default=tiingo_actions.DEFAULT_MIN_INTERVAL_S,
        help="tiingo_actions: 호출 사이 최소 간격(기본 75초 = 시간 50 한도 안)",
    )
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--dry-run", dest="dry_run", action="store_true")
    mode.add_argument("--commit", dest="dry_run", action="store_false")
    parser.set_defaults(dry_run=True, split_filings=True)
    add_gc_arguments(parser)
    return parser


def windows(start: date, end: date, days: int) -> list[tuple[date, date]]:
    out = []
    cursor = start
    while cursor <= end:
        stop = min(end, cursor + timedelta(days=days - 1))
        out.append((cursor, stop))
        cursor = stop + timedelta(days=1)
    return out


def tiingo_symbols(args: argparse.Namespace) -> list[str]:
    """tiingo_actions 의 종목 — ``--symbols`` · ``--symbols-file`` · 기본 = US 러너 유니버스 + 기준지수."""
    if args.symbols or args.symbols_file:
        names: list[str] = []
        if args.symbols:
            names += args.symbols.split(",")
        if args.symbols_file:
            text = Path(args.symbols_file).read_text(encoding="utf-8")
            names += [line.split("#", 1)[0] for line in text.splitlines()]
        return sorted({name.strip().upper() for name in names if name.strip()})
    symbols = set(load_universe(US_DEFAULT_UNIVERSE).symbols())
    benchmark = load_benchmarks().get("US")
    if benchmark is not None:
        symbols.add(benchmark.instrument_id)
    return sorted(symbols)


def plan_units(
    source: str,
    start: date,
    end: date,
    window_days: int,
    symbols: Sequence[str] = (),
) -> list[tuple[str, str, date, date]]:
    """``(단위 id, 종류, 시작, 끝)`` — 원장의 열쇠는 단위 id 다(같은 범위로 다시 돌면 같은 id).

    tiingo_actions 의 ``종류`` 자리는 종목이고, 단위 id 에 끝 날짜를 넣지 않는다(다음 날 다시 돌아도 끝난 종목을 다시 부르지
    않는다 — 호출 = 월 고유 한도)."""
    if source == "tiingo_actions":
        return [(f"tiingo:{symbol}:{start.isoformat()}", symbol, start, end) for symbol in symbols]
    if source == "massive_ca":
        units = [(f"split:{start.isoformat()}~{end.isoformat()}", "split", start, end)]
        units += [
            (f"dividend:{a.isoformat()}~{b.isoformat()}", "dividend", a, b)
            for a, b in windows(start, end, window_days)
        ]
        return units
    tag = "ds005" if source == "dart_ds005" else "ksd"
    return [
        (f"{tag}:{a.isoformat()}~{b.isoformat()}", tag, a, b)
        for a, b in windows(start, end, window_days)
    ]


def main(
    argv: Sequence[str] | None = None,
    *,
    client: httpx.Client | None = None,
    environ: dict[str, str] | None = None,
    now_ns: Callable[[], int] = time.time_ns,
    sleep: Callable[[float], None] = time.sleep,
    monotonic: Callable[[], float] = time.monotonic,
) -> int:
    for stream in (sys.stdout, sys.stderr):
        if hasattr(stream, "reconfigure"):
            stream.reconfigure(errors="backslashreplace")
    args = build_parser().parse_args(argv)
    env = os.environ if environ is None else environ
    source = args.source
    market = MARKETS[source]
    lake_root = Path(args.lake_root)

    def usage(message: str) -> int:
        print(f"[backfill_corporate_actions] {message}", file=sys.stderr)
        return EXIT_USAGE

    if lake_root.name != "canonical" or lake_root.parent.name != "lake":
        return usage(f"--lake-root 는 …/lake/canonical 여야 한다: {lake_root}")
    if not args.dry_run and not args.symbol_master:
        return usage("--commit 은 --symbol-master 가 필요하다 — events.v1 은 영구 id 로만 쓴다")
    if source == "kis_ksd" and not args.token_cache_dir:
        return usage("kis_ksd 는 --token-cache-dir 이 필요하다")
    try:
        # 원천을 부르기 전에 — 옛 배치(market/period)가 이관되지 않았으면 새 배치 병합이 틀린다(DAT-24c).
        events_layout.require_migrated(lake_root)
    except (events_layout.LayoutPending, OSError, ValueError) as exc:
        print(f"[backfill_corporate_actions] {exc}", file=sys.stderr)
        return EXIT_LAKE
    key_env = None
    if source in BACKFILL_KEY_NAMES:
        default_name, prefixes = BACKFILL_KEY_NAMES[source]
        key_env = args.api_key_env or default_name
        if not key_env.startswith(prefixes):
            return usage(f"--api-key-env 는 {'·'.join(prefixes)} 로 시작해야 한다")
    started = now_ns()
    today = datetime.fromtimestamp(started / 1_000_000_000, ZONES[market]).date()
    try:
        end = date.fromisoformat(args.end) if args.end else today
        if args.start:
            start = date.fromisoformat(args.start)
        elif source == "massive_ca":
            start = massive.basic_history_start(today)
        elif source == "tiingo_actions":
            start = TIINGO_FIRST_DAY
        else:
            return usage("--from 이 필요하다(lake 일봉 이력의 시작)")
    except ValueError as exc:
        return usage(f"날짜가 YYYY-MM-DD 가 아니다: {exc}")
    if end < start:
        return usage("--to 가 --from 보다 앞이다")
    if (
        source == "massive_ca"
        and start < massive.basic_history_start(today)
        and not args.beyond_basic_history
    ):
        return usage(
            f"Massive Stocks Basic 이력은 2년({massive.basic_history_start(today)} 부터) — 더 이른 --from 은 "
            "유료 계정에서 --beyond-basic-history 로만"
        )
    window_days = args.window_days or DEFAULT_WINDOW_DAYS[source]
    if not 1 <= window_days <= (MAX_LIST_DAYS if source == "dart_ds005" else 400):
        return usage(f"--window-days 범위 밖: {window_days}")
    symbols: list[str] = []
    if source == "tiingo_actions":
        if start < TIINGO_FIRST_DAY:
            return usage(f"tiingo_actions 의 --from 은 {TIINGO_FIRST_DAY} 이후(lake US D1 의 시작)")
        try:
            symbols = tiingo_symbols(args)
        except (OSError, ValueError) as exc:
            return usage(f"종목 목록을 읽지 못했다: {type(exc).__name__}: {exc}")
        if not symbols:
            return usage("tiingo_actions 종목이 없다")
        if len(symbols) > TIINGO_MONTHLY_UNIQUE:
            return usage(
                f"종목 {len(symbols)}개 — Tiingo 무료 월 고유 종목 {TIINGO_MONTHLY_UNIQUE} 을 넘는다(나눠서, 달을 바꿔서)"
            )
        if args.pause_seconds < 0:
            return usage("--pause-seconds 는 0 이상")
    elif args.symbols or args.symbols_file:
        return usage("--symbols · --symbols-file 은 tiingo_actions 만")
    try:
        ledger = BackfillLedger(
            Path(args.ledger),
            source=source,
            daily_cap=args.daily_cap or DEFAULT_DAILY_CAP[source],
            now_ns=now_ns,
        )
    except LedgerError as exc:
        return usage(str(exc))
    budget = LedgerBudget(ledger, args.max_calls or DEFAULT_RUN_CALLS)
    units = plan_units(source, start, end, window_days, symbols)
    pending = ledger.pending([unit for unit, *_ in units])
    print(
        f"[backfill_corporate_actions] {source} {start}~{end} 단위 {len(units)}(남은 {len(pending)}) · "
        f"오늘 호출 {ledger.used_today()}/{ledger.daily_cap}"
    )
    if source == "kis_ksd" and not args.allow_market_hours:
        window = runner_window(started)
        if window is not None:
            print(f"[backfill_corporate_actions] {window}", file=sys.stderr)
            return EXIT_PROVIDER

    owned = client is None
    http_client = client if client is not None else httpx.Client()
    # 원천 클라이언트는 실행 전체에 하나 — 분당 한도·호출 간격이 단위 경계에서 0 으로 돌아가지 않는다.
    try:
        if source == "dart_ds005":
            source_client: Any = DartClient(
                env.get(key_env or "", ""),
                http_client,
                now_ns=now_ns,
                sleep=sleep,
                monotonic=monotonic,
                budget=budget,
            )
        elif source == "kis_ksd":
            source_client = KisQuoteClient(
                QuoteCredentials.from_env(environ),
                http_client,
                token_cache_dir=Path(args.token_cache_dir),
                sleep=sleep,
                min_interval_s=KIS_MIN_INTERVAL_S,
            )
        elif source == "tiingo_actions":
            source_client = tiingo_actions.PacedTiingo(
                TiingoClient(env.get(key_env or "", ""), http_client, now_ns=now_ns),
                budget=budget,
                min_interval_s=args.pause_seconds,
                monotonic=monotonic,
                sleep=sleep,
            )
        else:
            source_client = massive.MassiveClient(
                env.get(key_env or "", ""),
                http_client,
                budget=budget,
                now_ns=now_ns,
                sleep=sleep,
                monotonic=monotonic,
            )
    except ProviderError as exc:
        if owned:
            http_client.close()
        print(f"[backfill_corporate_actions] {exc}", file=sys.stderr)
        return EXIT_PROVIDER
    failed = 0
    processed = 0
    stopped_by_budget = False
    try:
        for unit, kind, unit_start, unit_end in units:
            if ledger.done(unit):
                continue
            if args.max_units is not None and processed >= args.max_units:
                break
            if budget.exhausted:
                stopped_by_budget = True
                break
            processed += 1
            calls_before = budget.used
            failures: list[str] = []
            try:
                if source == "dart_ds005":
                    provider: Any = dart.DartMajorReportsProvider(
                        source_client,
                        symbol_master=args.symbol_master,
                        symbol_provider=args.symbol_provider,
                        days=(unit_end - unit_start).days + 1,
                        budget=CallBudget(DEFAULT_RUN_CALLS),
                        now_ns=now_ns,
                        endpoints=dart.CORPORATE_ACTION_ENDPOINTS,
                        split_filings=args.split_filings,
                    )
                elif source == "kis_ksd":
                    provider = ksd.KsdScheduleProvider(
                        source_client,
                        symbol_master=args.symbol_master,
                        symbol_provider=args.symbol_provider,
                        back_days=(unit_end - unit_start).days,
                        ahead_days=0,
                        budget=budget,
                        now_ns=now_ns,
                        only=KSD_KINDS,
                    )
                elif source == "tiingo_actions":
                    provider = tiingo_actions.TiingoActionsProvider(
                        source_client,
                        symbol=kind,
                        start=unit_start,
                        end=unit_end,
                        symbol_master=args.symbol_master,
                        symbol_provider=args.symbol_provider,
                    )
                else:
                    provider = massive.MassiveCorporateActionsProvider(
                        source_client,
                        symbol_master=args.symbol_master,
                        symbol_provider=args.symbol_provider,
                        start=unit_start,
                        end=unit_end,
                        kinds=(kind,),
                    )
                report = provider.normalize_report(
                    provider.fetch(RawRequest(market, unit_end.isoformat()))
                )
                failures = list(getattr(provider, "failures", []))
            except (ProviderError, ValueError, OverflowError) as exc:
                failures = [f"{type(exc).__name__}: {exc}"]
                report = None
            calls = budget.used - calls_before
            if report is None or (failures and not args.accept_partial):
                ledger.record(unit, FAILED, calls=calls, notes=failures)
                print(
                    f"[backfill_corporate_actions] {unit} FAILED calls={calls} — {' · '.join(failures[:3])}"
                )
                if budget.exhausted:
                    stopped_by_budget = True
                    break
                failed += 1
                continue
            code, generations, added = _commit_unit(
                args, source, market, lake_root, unit, report, failures, started, now_ns
            )
            if code == EXIT_LAKE:
                ledger.record(unit, FAILED, calls=calls, notes=["lake 실패 — 위 오류"])
                return EXIT_LAKE
            if args.dry_run:
                ledger.record(unit, "DRY_RUN", calls=calls, rows=len(report.rows), notes=failures)
            else:
                ledger.record(
                    unit,
                    DONE,
                    calls=calls,
                    rows=len(report.rows),
                    added=added,
                    generations=generations,
                    notes=failures,
                )
    finally:
        if owned:
            http_client.close()
    remaining = len(ledger.pending([unit for unit, *_ in units]))
    reason = " — 일 호출 상한에 닿아 멈춤, 다음 실행이 이어 간다" if stopped_by_budget else ""
    print(
        f"[backfill_corporate_actions] {source} 남은 단위 {remaining}/{len(units)} · 실패 {failed} · "
        f"이번 호출 {budget.used} · 오늘 {ledger.used_today()}/{ledger.daily_cap}{reason}"
    )
    return EXIT_PROVIDER if failed else EXIT_OK


def _commit_unit(
    args: argparse.Namespace,
    source: str,
    market: str,
    lake_root: Path,
    unit: str,
    report: Any,
    failures: list[str],
    started: int,
    now_ns: Callable[[], int],
) -> tuple[int, dict[str, int], int]:
    """한 단위의 행을 파티션별로 병합·커밋하고 manifest 를 남긴다. ``(종료코드, 파티션→generation, 덧붙인 행)``."""
    skipped = [f"단위 {unit}", *failures, *report.skipped]
    for name in ("unmapped_reports", "split_name_variants"):
        value = getattr(report, name, None)
        if value:
            skipped.append(f"{name}: " + json.dumps(value, ensure_ascii=False, sort_keys=True))
    counts = getattr(report, "counts", None)
    if counts:
        skipped.append("종류별 행 " + json.dumps(counts, ensure_ascii=False, sort_keys=True))
    groups = group_by_partition(report.rows) if report.rows else {}
    generations: dict[str, int] = {}
    added_total = 0
    regresses = dart.regresses if source == "dart_ds005" else None

    def emit(
        code: int,
        written: list[dict[str, Any]],
        partition: str,
        generation=None,
        gc=None,
        error=None,
        notes=(),
    ):
        manifest = JobManifest(
            job_id=f"ca-backfill-{source}-{started}-{uuid.uuid4().hex}",
            provider=source,
            version=f"backfill/{PROVIDER_VERSIONS[source]}",
            market=market,
            timeframe="event",
            date=unit.split(":", 1)[1],
            lake_root=str(lake_root),
            partition=partition,
            rows=len(written),
            generation=generation,
            committed=generation is not None,
            dry_run=args.dry_run,
            started_at_ns=started,
            finished_at_ns=now_ns(),
            exit_code=code,
            source_revisions=list(report.source_revisions),
            degraded_rows=sum(row["quality"] == "DEGRADED" for row in written),
            id_scheme="canonical",
            unresolved_symbols=list(report.unresolved_symbols),
            skipped=[*skipped, *notes],
            gc=gc,
            error=error,
        )
        if args.dry_run:
            print(json.dumps(manifest.to_dict(), ensure_ascii=False, sort_keys=True))
            return code
        try:
            path = write_manifest(lake_root, manifest)
        except OSError:
            print("[backfill_corporate_actions] job manifest write failed", file=sys.stderr)
            return EXIT_LAKE
        print(
            f"[backfill_corporate_actions] {unit} {partition or '-'} rows={len(written)} "
            f"generation={generation} exit={code} manifest={path}"
        )
        if error:
            print(f"[backfill_corporate_actions] {error}", file=sys.stderr)
        return code

    if not groups:
        return emit(EXIT_OK, [], ""), generations, 0
    if args.dry_run:
        for partition, rows in sorted(groups.items()):
            emit(EXIT_OK, rows, partition)
        return EXIT_OK, generations, 0
    for partition, rows in sorted(groups.items()):
        try:
            result = commit_partition_events(
                lake_root,
                partition,
                rows,
                writer_id=BACKFILL_WRITERS[source],
                source_revisions=report.source_revisions,
                regresses=regresses,
            )
        except (ValueError, RuntimeError, OSError) as exc:
            emit(
                EXIT_LAKE,
                [],
                partition,
                error=f"{type(exc).__name__}: {exc} (넣으려던 행 {len(rows)})",
            )
            return EXIT_LAKE, generations, added_total
        gc_report = (
            run_partition_gc(
                lake_root,
                "events",
                partition,
                label="backfill_corporate_actions",
                grace_ns=gc_grace_ns_of(args.gc_grace_hours),
                now_ns=now_ns(),
                pin_registry=Path(args.pin_registry) if args.pin_registry else None,
                pin_evidence=Path(args.pin_evidence) if args.pin_evidence else None,
                pin_binding_sha256=args.pin_binding_sha256,
                pin_authority_db=Path(args.pin_authority_db) if args.pin_authority_db else None,
            )
            if result.added and not args.no_gc
            else None
        )
        if result.generation is not None:
            generations[partition] = result.generation
        added_total += len(result.added)
        code = emit(
            EXIT_OK, result.added, partition, result.generation, gc_report, notes=result.notes
        )
        if code:
            return code, generations, added_total
    return EXIT_OK, generations, added_total


if __name__ == "__main__":
    raise SystemExit(main())
