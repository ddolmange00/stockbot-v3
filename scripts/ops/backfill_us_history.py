#!/usr/bin/env python3
"""미장 일봉 **과거 깊이** 채움 — 러너 유니버스(+ 기준지수 SPY)의 D1 을 2010 년부터, 이미 있는 이력의 **앞만** Tiingo 원가로.

    <python> scripts/ops/backfill_us_history.py --lake-root data/lake/canonical --state-dir data/state \\
        --env-file env/trade.env [--from 2010-01-04] [--universe FILE] [--symbols A,B] [--no-benchmark] \\
        [--parity-period YYYY-MM(기본 지난달)] [--allow-unverified] [--pause-seconds 75] [--max-symbols N] [--dry-run] \\
        [gc 인자 = ingest_daily 와 같다]

왜: lake 의 US D1 은 2022-08(이관분 135 종목, 수정주가) · 2024-08(KIS 원가, 명부 ≈6,100 종목)부터다. MEA-15 홀드아웃(DEV /
VALIDATION / FINAL_UNTOUCHED)과 MEA-16 연도별 통계에는 그보다 긴 이력이 필요하다. 무료·약관 허용 원천 비교(2026-10-04):

=================  ==============================  ==========================================================
원천                깊이·비용                         한계
=================  ==============================  ==========================================================
KIS 해외 기간별시세   2010~ 종목당 ≈42 호출(100행/쪽)     지금 상장 종목만(생존편향) · 러너와 같은 시세 키 · 과거 깊이 미실측
Massive 무료        이력 2년, 분당 5                   지금 lake(520 세션)보다 얕다 — 깊이에 쓸모없음
Tiingo 무료         종목당 **1 호출**에 전 이력         시간 50 · 일 1,000 · **월 고유 500 종목** · 개인용 · 상폐 종목도 조회 가능
=================  ==============================  ==========================================================

→ 러너 유니버스 135 + SPY = 136 호출(시간 50 → 쉼 75초, 약 2.8시간, 월 한도의 27 %)로 2010~ 원가 이력. 명부 6,100 전 종목은
무료 한도(월 500)로 불가 — 남은 월 한도(≈360)는 상폐 종목 표본(생존편향 측정)에 쓸 수 있다(`--symbols`).

하는 일:

1. 종목마다 lake 의 **가장 이른 봉**(원천 무관)을 찾는다(월 파티션의 종목 목록·봉 원천 = Rust 스캔 `bars_instruments` ·
   `bars_bar_sources`). Tiingo 행은 그보다 **앞 세션만** 쓴다 — 이관분 수정주가·KIS 원가 이력 사이를 원가로 메우지 않는다(한
   시계열에 기준을 섞지 않는 `backfill_us_daily.py` 규칙의 앞쪽 판). 이음매(원가 → 이관분)는 DAT-13 계층이 계수로 설명한다.
2. **파리티 게이트**(`docs/research/2026-09-19-data-plane/providers-backup.md` §3 "일치율 < 99 % 면 폴백 사용 금지"): 같은 응답의
   `--parity-period` 달부터 이번 달까지의 종가를 lake 의 KIS 원가(`kis_overseas_dailyprice`) 종가와 대조한다. 공유 세션
   ``PARITY_MIN_SHARED`` 이상 · ``PARITY_TOLERANCE`` 안 일치율 ``PARITY_MIN_AGREEMENT`` 이상이어야 그 종목을 쓴다. 공유 세션이 없으면
   미검증 — 쓰지 않는다(`--allow-unverified` 면 쓰고 manifest 에 남긴다). 공유 세션이 있으나 ``PARITY_MIN_SHARED`` 미만이면
   ``parity-insufficient`` — 끝난 것으로 치지 않고 다음 실행이 다시 대조한다(2026-10-04 첫 실행: 러너 종목은 이관 수정주가
   시계열이 09-21 무렵까지 있고 아틀라스 원가 행은 그 뒤에만 있어 9월 공유 세션이 4~9 — 34종목이 "실패"로 끝났었다).
3. 쓴 날마다 ``coverage:D1:<날>:tiingo_eod:LISTED:<n>:<sha16>``(그날 이력이 덮은 종목) · 덮은 범위 안의 거래일에 행이 없으면
   ``bar-status:…:MISSING``. 월 파티션마다 한 커밋(`ingest_bars.snapshot_for_commit` → Rust 커밋 계획 · CAS · 계보 합집합).
   잠금 = ``<state-dir>/ingest_daily.US.lock``(커밋하는 동안).
4. 이어 하기: 커밋이 끝난 종목은 ``<state-dir>/backfill_us_history/progress-<from>.json`` 에 적고 다시 부르지 않는다(월 고유
   종목 한도를 같은 종목에 두 번 쓰지 않는다).

``--replace-migrated`` (F2 C, 리드 2026-10-11): 경계를 lake 의 첫 **다른 공급자의 원가** 봉(``MIGRATED_SOURCES`` = 이관
수정주가와 이 백필 자신의 ``tiingo_eod`` 밖 — 앞 채우기 실행이 쓴 Tiingo 행은 경계가 아니다)으로 — 이관 수정주가만 있는
세션에도 원가 행을 쓴다. 읽기는 `stock_lake::d1_session` 규칙 3(같은 세션의 원가 봉 옆 이관 봉은 버린다)으로
원가를 고른다. 이관 행은 지우지 않는다(행은 다시 쓰지 않는다). yfinance 소급 조정의 극단 크기·반올림된 거래량 0 대신 실제 체결
가격·거래량이 들어오고, 분할·병합은 원장(``tiingo_actions``)이 계수로 설명한다. 진행 기록 = ``progress-<from>-replace-migrated.json``.

원가 기준 = 원천의 ``open``·``high``·``low``·``close``·``volume``(조정값 ``adj*`` 은 버린다 — DAT-13). 거래대금 없음 =
``DEGRADED``. 원천의 분할·배당 표시(``splitFactor``·``divCash``)는 봉에 싣지 않고 manifest 에 센다(DAT-13 US 원천 후보).

자격 = `--env-file` 에서 `--api-key-env`(기본 ``TIINGO_API_KEY``) 이름 하나만 읽는다. 값은 로그·manifest 어디에도 없다.
종료코드: 0 = 지정 종목 모두 끝(쓰거나 · 앞에 채울 것 없음 · 파리티 거부로 결론) · 2 = provider 실패로 멈춤 · 3 = lake 실패 ·
4 = 남은 종목(`--max-symbols` · 종목별 실패) · 1 = 사용법·잠금·자격 파일. 판단 권한 0.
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
from stockbot_io.fsio import atomic_write_json  # noqa: E402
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
    BarConflictError,
    bar_status_marker,
    call_kernel,
    coverage_marker,
    listed_scope,
)
from stockbot_io.providers.base import ProviderError, source_revision  # noqa: E402
from stockbot_io.providers.us import tiingo_daily as tiingo  # noqa: E402
from stockbot_io.universe import US_DEFAULT_UNIVERSE, load_benchmarks, load_universe  # noqa: E402

MARKET = "US"
TIMEFRAME = "D1"
WRITER_ID = "stockbot_io.us_history_backfill"
TZ = ZoneInfo("America/New_York")
FIRST_DAY = date(2010, 1, 4)
KIS_RAW_SOURCE = "kis_overseas_dailyprice"
PROGRESS_SCHEMA = "us_history_backfill_progress.v1"
#: 파리티 — 같은 세션 종가가 이 상대 오차 안이면 일치.
PARITY_TOLERANCE = Decimal("0.005")
#: 일치율 하한(providers-backup §3).
PARITY_MIN_AGREEMENT = Decimal("0.99")
#: 이보다 공유 세션이 적으면 미검증.
PARITY_MIN_SHARED = 10
#: 처음 이만큼 연속으로 종목 호출이 실패하면 자격·한도로 보고 멈춘다.
ABORT_AFTER_FAILURES = 3
EXIT_USAGE = 1
EXIT_OK = ingest_bars.EXIT_OK
EXIT_PROVIDER = ingest_bars.EXIT_PROVIDER
EXIT_LAKE = ingest_bars.EXIT_LAKE
EXIT_PARTIAL = ingest_bars.EXIT_PARTIAL
_SEVERITY = {EXIT_LAKE: 3, EXIT_PROVIDER: 2, EXIT_PARTIAL: 1, EXIT_OK: 0}
#: ``parity-insufficient`` 는 여기 없다 — KIS 원가 세션이 쌓이면 다음 실행이 다시 대조한다.
DONE_STATUSES = ("ok", "nothing-before", "parity-failed", "unverified", "empty")


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        prog="scripts/ops/backfill_us_history.py",
        description="US 러너 유니버스의 D1 을 2010 년부터, 있는 이력의 앞만 Tiingo 원가로 채운다",
    )
    parser.add_argument("--lake-root", required=True)
    parser.add_argument("--state-dir", required=True)
    parser.add_argument("--env-file", default=None)
    parser.add_argument("--api-key-env", default="TIINGO_API_KEY")
    parser.add_argument("--from", dest="start", default=FIRST_DAY.isoformat())
    parser.add_argument(
        "--universe", default=None, help="유니버스 파일(기본 = 커밋된 US 러너 유니버스)"
    )
    parser.add_argument("--symbols", default=None, help="쉼표 구분 — 유니버스 대신 이 종목만")
    parser.add_argument("--no-benchmark", action="store_true", help="기준지수(SPY)를 빼고")
    parser.add_argument(
        "--parity-period",
        default=None,
        help="KIS 원가와 대조를 시작할 달 YYYY-MM — 그 달부터 이번 달까지(기본 = 지난달 — 러너 유니버스의 KIS 원가는 매일 적재가 쌓는 최근 달에 있다)",
    )
    parser.add_argument("--allow-unverified", action="store_true", help="파리티 미검증 종목도 쓴다")
    parser.add_argument(
        "--pause-seconds",
        type=float,
        default=75.0,
        help="종목 사이 쉼(기본 75초 = 시간 50 한도 안)",
    )
    parser.add_argument(
        "--max-symbols", type=int, default=0, help="이번 실행이 부르는 종목 수 상한(0 = 없음)"
    )
    parser.add_argument(
        "--replace-migrated",
        action="store_true",
        help="이관 수정주가만 있는 세션도 원가로 — 경계 = lake 의 첫 **원가** 봉(이관 원천 밖, F2 C)",
    )
    parser.add_argument("--dry-run", action="store_true")
    add_gc_arguments(parser)
    return parser


# ── lake 읽기(Rust 스캔) ────────────────────────────────────────────────────


def committed_months(lake_root: Path) -> list[str]:
    base = lake_root / "bars" / f"market={MARKET}" / f"tf={TIMEFRAME}"
    if not base.is_dir():
        return []
    return sorted(
        entry.name.split("=", 1)[1]
        for entry in base.iterdir()
        if entry.is_dir() and entry.name.startswith("period=") and (entry / "CURRENT").is_file()
    )


def earliest_bars(lake_root: Path, symbols: Iterable[str]) -> dict[str, int]:
    """종목 → lake 의 가장 이른 봉 `ts_ns`(원천 무관). 없으면 키 없음."""
    wanted = set(symbols)
    first_month: dict[str, str] = {}
    for month in committed_months(lake_root):
        if wanted <= set(first_month):
            break
        held = call_kernel(
            stockcore.bars_instruments, str(lake_root), MARKET, TIMEFRAME, f"{month}-01"
        )
        for symbol in held & (wanted - set(first_month)):
            first_month[symbol] = month
    out: dict[str, int] = {}
    for month in sorted(set(first_month.values())):
        sources = call_kernel(
            stockcore.bars_bar_sources, str(lake_root), MARKET, TIMEFRAME, f"{month}-01"
        )
        for (instrument, ts_ns), _source in sources.items():
            if first_month.get(instrument) == month:
                out[instrument] = min(out.get(instrument, ts_ns), int(ts_ns))
    return out


#: 이관된 공급자 수정주가 원천 — `stock_lake::d1_session` 규칙 3 이 같은 세션의 원가 봉 옆이면 버리는 쪽
#: (`migrate_us_ledgers.py` 의 yfinance · `stock-migrate` 차트 시계열).
MIGRATED_SOURCES = frozenset({"yfinance_adjusted_history", "kis_us_daily_history"})


def earliest_raw_bars(lake_root: Path, symbols: Iterable[str]) -> dict[str, int]:
    """종목 → lake 의 가장 이른 **다른 공급자의 원가** 봉 `ts_ns`([`MIGRATED_SOURCES`] 와 이 백필 자신의 원천
    ``tiingo_eod`` 밖). 없으면 키 없음(이관분·Tiingo 분만 있거나 아무것도 없음 — 그러면 Tiingo 의 전 범위를 쓴다).

    이 백필이 앞서 쓴 Tiingo 행(앞 채우기 실행이 이관 이력 앞에 쓴 것)은 경계가 아니다. 그것을 경계로 삼으면 그 뒤의
    이관 구간에 아무것도 쓰지 못한다(게이트 782b9d3b 가 잡은 결함, 2026-10-11). 그 세션을 같은 값으로 다시 내면 병합이
    '이미 같은 행'으로 넘긴다."""
    wanted = set(symbols)
    exempt = MIGRATED_SOURCES | {tiingo.PROVIDER_ID}
    out: dict[str, int] = {}
    for month in committed_months(lake_root):
        if wanted <= set(out):
            break
        sources = call_kernel(
            stockcore.bars_bar_sources, str(lake_root), MARKET, TIMEFRAME, f"{month}-01"
        )
        found: dict[str, int] = {}
        for (instrument, ts_ns), source in sources.items():
            if instrument in wanted and instrument not in out and source not in exempt:
                found[instrument] = min(found.get(instrument, int(ts_ns)), int(ts_ns))
        out.update(found)
    return out


def parity_months(first: str, last: str) -> list[str]:
    """``first`` 달부터 ``last`` 달까지(둘 다 YYYY-MM, 포함)."""
    year, month = (int(x) for x in first.split("-"))
    out: list[str] = []
    while f"{year:04d}-{month:02d}" <= last:
        out.append(f"{year:04d}-{month:02d}")
        year, month = (year + 1, 1) if month == 12 else (year, month + 1)
    return out


def kis_raw_closes(
    lake_root: Path, months: Iterable[str], symbols: Iterable[str]
) -> dict[str, dict[int, Decimal]]:
    """파리티 대조 재료: 그 달들의 KIS 원가 종가(종목 → ts → 종가, 마지막 revision). 커밋 안 된 달은 건너뛴다."""
    wanted = set(symbols)
    committed = set(committed_months(lake_root))
    rows: list = []
    for month in months:
        if month not in committed:
            continue
        outcome = stockcore.lake_read_bars(str(lake_root), MARKET, TIMEFRAME, f"{month}-01")
        if outcome["quarantined"]:
            raise RuntimeError(f"{month}: 격리된 파일 {outcome['quarantined']}")
        rows.extend(outcome["rows"])
    best: dict[tuple[str, int], tuple[int, Decimal]] = {}
    for row in rows:
        if row["source_id"] != KIS_RAW_SOURCE or row["instrument_id"] not in wanted:
            continue
        key = (str(row["instrument_id"]), int(row["ts_ns"]))
        close = Decimal(int(row["close"])).scaleb(-int(row["price_scale"]))
        if key not in best or int(row["revision"]) > best[key][0]:
            best[key] = (int(row["revision"]), close)
    out: dict[str, dict[int, Decimal]] = {}
    for (symbol, ts_ns), (_rev, close) in best.items():
        out.setdefault(symbol, {})[ts_ns] = close
    return out


def parity(history: tiingo.TiingoHistory, kis: Mapping[int, Decimal]) -> tuple[int, int]:
    """(공유 세션, 일치) — Tiingo 원가 종가 vs KIS 원가 종가."""
    shared = agree = 0
    for day, close in history.closes.items():
        theirs = kis.get(int(history.rows[day]["ts_ns"]))
        if theirs is None or theirs <= 0:
            continue
        shared += 1
        agree += abs(close - theirs) / theirs <= PARITY_TOLERANCE
    return shared, agree


# ── 진행 ──────────────────────────────────────────────────────────────────


def progress_path(state_dir: Path, start: date, replace_migrated: bool = False) -> Path:
    # `--replace-migrated` 는 경계가 달라 진행 기록도 따로(앞만 채운 실행의 'nothing-before' 를 끝난 것으로 읽지 않는다).
    suffix = "-replace-migrated" if replace_migrated else ""
    return state_dir / "backfill_us_history" / f"progress-{start.isoformat()}{suffix}.json"


def load_progress(path: Path) -> dict[str, str]:
    try:
        doc = json.loads(path.read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return {}
    if not isinstance(doc, dict) or doc.get("schema") != PROGRESS_SCHEMA:
        return {}
    symbols = doc.get("symbols")
    return {str(k): str(v) for k, v in symbols.items()} if isinstance(symbols, dict) else {}


@dataclass
class Pending:
    """받아서 아직 커밋하지 않은 것 — 파티션마다."""

    rows: dict[str, list[dict[str, Any]]] = field(default_factory=dict)
    markers: dict[str, set[str]] = field(default_factory=dict)
    lineage: dict[str, set[str]] = field(default_factory=dict)
    covered: dict[str, dict[str, set[str]]] = field(default_factory=dict)
    statuses: dict[str, str] = field(default_factory=dict)
    notes: list[str] = field(default_factory=list)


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
        state_dir / "logs" / "backfill_us_history" / f"US-{run_day.isoformat()}.log", now_ns
    )
    log(
        f"[us_history] start lake={lake_root} from={args.start} parity={args.parity_period or '지난달'}"
        f" pause={args.pause_seconds}s max_symbols={args.max_symbols} dry_run={args.dry_run}"
    )
    if not args.api_key_env.startswith("TIINGO_"):
        log("[us_history] --api-key-env 는 TIINGO_ 로 시작해야 한다")
        return EXIT_USAGE
    env: dict[str, str] = dict(os.environ if environ is None else environ)
    if args.env_file:
        try:
            env.update(ingest_daily.read_env_file(Path(args.env_file), [args.api_key_env]))
        except OSError as exc:
            log(f"[us_history] 자격 파일을 읽지 못했다({type(exc).__name__})")
            return EXIT_USAGE
    api_key = env.get(args.api_key_env, "")
    if not api_key:
        log(f"[us_history] 환경변수 {args.api_key_env} 가 비어 있다")
        return EXIT_USAGE
    try:
        start = date.fromisoformat(args.start)
        if start < FIRST_DAY:
            raise ValueError(f"--from 은 {FIRST_DAY} 이후")
        today_ny = datetime.fromtimestamp(started / 1e9, TZ).date()
        if args.parity_period is None:
            last_month = today_ny.replace(day=1) - timedelta(days=1)
            args.parity_period = last_month.strftime("%Y-%m")
        datetime.strptime(args.parity_period, "%Y-%m")
        if args.symbols:
            symbols = sorted({s.strip().upper() for s in args.symbols.split(",") if s.strip()})
        else:
            universe = load_universe(Path(args.universe) if args.universe else US_DEFAULT_UNIVERSE)
            symbols = sorted(universe.symbols())
            benchmark = None if args.no_benchmark else load_benchmarks().get(MARKET)
            if benchmark is not None:
                symbols = sorted({*symbols, benchmark.instrument_id})
        today = datetime.fromtimestamp(started / 1e9, TZ).date()
        calendar = [day for day, close_ns in sessions(MARKET, start, today) if close_ns <= started]
    except (ValueError, OSError, KeyError, ImportError) as exc:
        log(f"[us_history] 사용법·달력: {type(exc).__name__}: {exc}")
        return EXIT_USAGE
    if not calendar:
        log("[us_history] 범위에 마감된 XNYS 거래일이 없다")
        return EXIT_USAGE
    end = calendar[-1]

    progress_file = progress_path(state_dir, start, args.replace_migrated)
    progress = load_progress(progress_file)
    todo = [s for s in symbols if progress.get(s, "").split(":")[0] not in DONE_STATUSES]
    if args.max_symbols > 0:
        left_over = todo[args.max_symbols :]
        todo = todo[: args.max_symbols]
    else:
        left_over = []
    log(
        f"[us_history] 종목 {len(symbols)} · 끝난 {len(symbols) - len(todo) - len(left_over)} · 이번 {len(todo)}"
    )
    try:
        earliest = (
            earliest_raw_bars(lake_root, todo)
            if args.replace_migrated
            else earliest_bars(lake_root, todo)
        )
        kis = kis_raw_closes(
            lake_root, parity_months(args.parity_period, today_ny.strftime("%Y-%m")), todo
        )
    except (RuntimeError, ValueError) as exc:
        log(f"[us_history] lake 를 읽지 못했다: {exc}")
        return EXIT_LAKE

    owns_client = client is None
    http = client if client is not None else httpx.Client()
    pending = Pending()
    failures = 0
    stop: str | None = None
    called = 0
    try:
        provider = tiingo.TiingoClient(api_key, http, now_ns=now_ns)
        for symbol in todo:
            if called:
                sleep(args.pause_seconds)
            called += 1
            try:
                payload = provider.prices(symbol, start, end)
            except ProviderError as exc:
                failures += 1
                pending.notes.append(f"{symbol}: {exc}")
                log(f"[us_history] {symbol}: {exc}")
                if failures >= ABORT_AFTER_FAILURES and not pending.statuses:
                    stop = f"처음 {failures} 종목 연속 실패 — {exc}"
                    break
                continue
            history = tiingo.normalize(symbol, payload, calendar)
            if not history.rows:
                pending.statuses[symbol] = "empty"
                pending.notes.append(f"{symbol}: 행 0(거부 {len(history.rejected)})")
                continue
            shared, agree = parity(history, kis.get(symbol, {}))
            verified = (
                shared >= PARITY_MIN_SHARED and Decimal(agree) >= PARITY_MIN_AGREEMENT * shared
            )
            note = (
                f"{symbol}: Tiingo {len(history.rows)}행 {min(history.rows)}~{max(history.rows)} · 파리티"
                f" {agree}/{shared} · 거부 {len(history.rejected)} · 분할·배당 표시 {len(history.actions)}"
                f" · {tiingo.FLOAT32_ENCODING} 되돌림 {len(history.decoded)}"
            )
            if not verified and not (args.allow_unverified and shared == 0):
                pending.statuses[symbol] = (
                    "unverified"
                    if not shared
                    else "parity-insufficient"
                    if shared < PARITY_MIN_SHARED
                    else "parity-failed"
                )
                pending.notes.append(f"{note} — 쓰지 않음({pending.statuses[symbol]})")
                log(f"[us_history] {pending.notes[-1]}")
                continue
            cutoff = earliest.get(symbol)
            # 앞만 = lake 의 첫 봉 **세션 날짜** 앞(라벨 비교가 아니다 — 일봉의 정체는 종목·세션 날짜, 같은 세션이 다른
            # 라벨로 들어오면 둘째 봉이 된다 · `stock_lake::d1_session`).
            cutoff_day = (
                None
                if cutoff is None
                else datetime.fromtimestamp(cutoff // 1_000_000_000, TZ).date()
            )
            days = sorted(d for d in history.rows if cutoff_day is None or d < cutoff_day)
            if not days:
                pending.statuses[symbol] = "nothing-before"
                pending.notes.append(f"{note} — lake 이력 앞에 채울 날 없음")
                continue
            first, last = days[0], days[-1]
            span = [d for d in calendar if first <= d <= last]
            revision = source_revision(tiingo.PROVIDER_ID, end.isoformat(), payload)
            for day in span:
                partition = ingest_bars.bars_partition(MARKET, TIMEFRAME, day.isoformat())
                pending.covered.setdefault(partition, {}).setdefault(day.isoformat(), set()).add(
                    symbol
                )
                pending.lineage.setdefault(partition, set()).add(revision)
                row = history.rows.get(day)
                if row is None:
                    pending.markers.setdefault(partition, set()).add(
                        bar_status_marker(TIMEFRAME, day.isoformat(), symbol, BAR_STATUS_MISSING)
                    )
                else:
                    pending.rows.setdefault(partition, []).append(row)
            pending.statuses[symbol] = f"ok:{len(days)}"
            bound = "lake 첫 원가 봉 앞" if args.replace_migrated else "lake 첫 봉 앞"
            pending.notes.append(f"{note} — 씀 {first}~{last} {len(days)}행({bound})")
            log(f"[us_history] {pending.notes[-1]}")
    finally:
        if owns_client:
            http.close()

    results: list[int] = []
    committed_all = True
    if not args.dry_run and pending.rows:
        try:
            with ingest_daily._run_lock(
                state_dir / f"ingest_daily.{MARKET}.lock", lambda: now_ns() / 1e9
            ):
                for partition in sorted(pending.rows):
                    code = commit_partition(
                        args, lake_root, partition, pending, started, now_ns, log
                    )
                    results.append(code)
                    if code != EXIT_OK:
                        committed_all = False
                        break
        except RuntimeError as exc:  # 잠금
            log(f"[us_history] {exc}")
            return EXIT_USAGE
    if not args.dry_run and committed_all:
        progress.update(pending.statuses)
        atomic_write_json(
            progress_file,
            {"schema": PROGRESS_SCHEMA, "from": start.isoformat(), "symbols": progress},
        )
    if stop is not None:
        results.append(EXIT_PROVIDER)
        log(f"[us_history] 멈춤 — {stop}")
    unfinished = [s for s in todo if s not in pending.statuses] + left_over
    if unfinished:
        results.append(EXIT_PARTIAL)
    worst = max([EXIT_OK, *results], key=lambda code: _SEVERITY.get(code, 3))
    log(
        f"[us_history] done exit={worst} calls={called} "
        + json.dumps(
            {
                "statuses": dict(sorted(pending.statuses.items())),
                "unfinished": unfinished[:20],
                "partitions": len(pending.rows),
                "rows": sum(len(rows) for rows in pending.rows.values()),
            },
            ensure_ascii=False,
        )
    )
    return int(worst)


def commit_partition(
    args: argparse.Namespace,
    lake_root: Path,
    partition: str,
    pending: Pending,
    started: int,
    now_ns: Callable[[], int],
    log: Callable[[str], None],
) -> int:
    rows = pending.rows[partition]
    days = sorted(pending.covered[partition])
    markers = sorted(
        pending.markers.get(partition, set())
        | {
            coverage_marker(TIMEFRAME, day, tiingo.PROVIDER_ID, listed_scope(sorted(syms)))
            for day, syms in pending.covered[partition].items()
        }
    )
    revisions = sorted(
        pending.lineage[partition]
        | {f"{ingest_bars.ID_SCHEME_MARKER_PREFIX}{ingest_bars.ID_SCHEME_RAW}"}
    )
    fields: dict[str, Any] = {
        "rows": len(rows),
        "source_revisions": revisions,
        "missing_symbols": sorted(
            m.rsplit(":", 1)[-1] for m in pending.markers.get(partition, set())
        ),
        "degraded_rows": len(rows),
        "skipped": pending.notes,
    }

    def finish(exit_code: int, **extra: Any) -> int:
        manifest = JobManifest(
            job_id=f"us-history-{partition.rsplit('=', 1)[-1]}-{started}-{uuid.uuid4().hex}",
            provider=tiingo.PROVIDER_ID,
            version=tiingo.PROVIDER_VERSION,
            market=MARKET,
            timeframe=TIMEFRAME,
            date=days[-1],
            lake_root=str(lake_root),
            partition=partition,
            started_at_ns=started,
            finished_at_ns=now_ns(),
            exit_code=exit_code,
            dry_run=False,
            id_scheme=ingest_bars.ID_SCHEME_RAW,
            **{"generation": None, "committed": False, **fields, **extra},
        )
        path = write_manifest(lake_root, manifest)
        log(
            f"[us_history] {partition} rows={len(rows)} generation={manifest.generation}"
            f" committed={manifest.committed} exit={exit_code} manifest={path}"
            + (f" — {manifest.error}" if manifest.error else "")
        )
        return exit_code

    try:
        current = stockcore.lake_current_generation(str(lake_root), ingest_bars.DATASET, partition)
        snapshot = ingest_bars.snapshot_for_commit(
            lake_root,
            MARKET,
            TIMEFRAME,
            days[-1],
            rows,
            revisions,
            current,
            id_scheme=ingest_bars.ID_SCHEME_RAW,
            extra_markers=markers,
        )
        if snapshot.expected_prev is None:
            return finish(EXIT_OK, generation=current)
        summary = stockcore.lake_commit_bars(
            str(lake_root),
            MARKET,
            TIMEFRAME,
            days[-1],
            snapshot.rows,
            writer_id=WRITER_ID,
            source_revisions=snapshot.source_revisions,
            expected_prev=snapshot.expected_prev,
        )
    except (BarConflictError, ValueError, RuntimeError) as exc:
        return finish(EXIT_LAKE, error=f"커밋 거부: {exc}")
    gc_report = (
        None
        if args.no_gc
        else run_partition_gc(
            lake_root,
            ingest_bars.DATASET,
            partition,
            label="us_history_backfill",
            grace_ns=gc_grace_ns_of(args.gc_grace_hours),
            now_ns=now_ns(),
            pin_registry=Path(args.pin_registry) if args.pin_registry else None,
            pin_evidence=Path(args.pin_evidence) if args.pin_evidence else None,
            pin_binding_sha256=args.pin_binding_sha256,
            pin_authority_db=Path(args.pin_authority_db) if args.pin_authority_db else None,
        )
    )
    return finish(
        EXIT_OK,
        generation=int(summary["generation"]),
        committed=True,
        carried_pit_rows=snapshot.carried_pit_rows,
        revised_bars=snapshot.revised,
        gc=gc_report,
    )


if __name__ == "__main__":  # pragma: no cover - 프로세스 진입점
    for stream in (sys.stdout, sys.stderr):
        if hasattr(stream, "reconfigure"):
            stream.reconfigure(errors="backslashreplace")
    raise SystemExit(main())
