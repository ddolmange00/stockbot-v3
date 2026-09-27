#!/usr/bin/env python3
"""과거 1분봉 채움 — 고른 종목의 최근 N 거래일 `M1` 을 KIS 분봉 조회로 받아 lake 에 넣는다.

    <python> scripts/ops/backfill_minute_bars.py --market KR|US --lake-root data/lake/canonical \\
        --state-dir data/state --env-file env/trade.env [--sessions 20] [--to YYYY-MM-DD] \\
        [--symbols A,B] [--top-turnover N] [--watchlist FILE] [--holdings FILE] [--candidates-dir DIR] \\
        [--roster FILE] [--chunk-symbols 50] [--pause-seconds 0.05] [--dry-run] [gc 인자]

왜: lake 에는 분봉이 없다. 장중 수집기(`stock-stream`)는 HOT 구독 종목(웹소켓 용량 안의 몇 종목)의 **1초봉**
(`bars/market=<M>/tf=S1/date=<D>/bucket=<NN>`)만 쓰고, 러너가 그 1초봉에서 만드는 `M1`·`M5`… 는 메모리 안의
파생 lane 이지 lake 에 쓰이지 않는다. 종목분석 분봉 차트·장중 복기에는 후보·보유·관심·거래대금 상위의 과거
분봉이 필요하다 — 이 작업이 KIS 분봉 조회로 채우고, 작은 `--sessions`(1~2)로 장 마감 뒤 매일 돌리면 이어서
쌓는다(1초봉 테이프를 분봉으로 옮기는 두 번째 원천을 만들지 않는다 — 같은 봉을 두 원천이 쓰면 값이 조금만
달라도 `merge_with_committed` 가 충돌로 거부한다).

lake 자리(`stock_domain::lake::bars_period` — 분 단위 timeframe 은 **날 파티션**):
``<lake-root>/bars/market=<M>/tf=M1/date=<YYYY-MM-DD>/``(버킷 없음, 그 시장 현지 거래일). 행 = `bars.v1` 14 열,
`ts_ns` = 봉 **시작**(KR KST · US ET 벽시계), 가격은 행마다의 `price_scale`(KR 0 · US 대개 4),
`turnover` = 그 분 거래대금(KR = 그날 누적 차분 · US = ``eamt``) — 평균가가 봉의 저가~고가 밖이면 없음 +
`DEGRADED`. 날마다 ``coverage:M1:<날>:<원천>:LISTED:<n>:<sha16>``(그날 끝까지 받은 종목) 표지.

종목 고르기(합집합, 순서 = 적힌 순): ``--symbols`` · ``--holdings``(`external_broker_snapshot.json` 의
positions / `manual_positions.json` 의 records, 그 시장 것만) · ``--watchlist``(`watchlist.json` 의 active 기록) ·
``--candidates-dir``(그 시장의 가장 새 ``<M>_*.json`` 후보 파일) · ``--top-turnover N``(lake D1 의 마지막
거래일 거래대금 상위 N, HEALTHY 행). 파일은 읽기만 하고 심볼 칸 말고는 옮기지 않는다.

이어 하기 = lake 자체: 그날 파티션에 그 종목 행이 이미 있으면 부르지 않는다. 받은 날이 끝까지 오지 않았으면
(쪽 상한·호출 실패) 그날은 쓰지 않는다 — 반쪽 하루를 온전한 하루처럼 쓰지 않는다.

호출(2026-09-27 실측): KR = 종목·거래일마다 4콜(``FHKST03010230``, 120행/콜). US = 종목마다 최신부터
거슬러 연장 시간 포함 하루 ≈ 8쪽(``HHDFS76950200``) — 깊이 약 20거래일, 그보다 긴 `--sessions` 는 받을 수
없는 날이 `incomplete` 로 남는다. 한 프로세스의 호출 간격은 `KisQuoteClient`(0.07초)가 지킨다.

잠금 = ``<state-dir>/backfill_minute.<M>.lock``. 로그 = ``<state-dir>/logs/backfill_minute/<M>-<실행일>.log``.
종료코드: 0 = 고른 종목·날을 모두 받았거나 이미 있다 · 2 = provider(처음 연속 실패 = 자격·네트워크) ·
3 = lake · 4 = 남은 종목·날(호출 실패·반쪽 하루·거래 없음) · 1 = 사용법·달력·잠금·자격 파일.
판단 권한 0. 예약 작업을 등록하지 않는다.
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
from pathlib import Path
from typing import Any
from zoneinfo import ZoneInfo

_OPS = Path(__file__).resolve().parent
if str(_OPS) not in sys.path:
    sys.path.insert(0, str(_OPS))

import backfill_us_daily  # noqa: E402  (같은 폴더 — US 명부의 KIS 거래소 표)
import httpx  # noqa: E402
import ingest_daily  # noqa: E402
import stockcore  # noqa: E402
from stockbot_io.jobs import ingest_bars  # noqa: E402
from stockbot_io.manifest import (  # noqa: E402
    JobManifest,
    add_gc_arguments,
    gc_grace_ns_of,
    run_partition_gc,
    write_manifest,
)
from stockbot_io.normalize.bars import BarConflictError, coverage_marker, listed_scope  # noqa: E402
from stockbot_io.providers.base import ProviderError  # noqa: E402
from stockbot_io.providers.kis import (  # noqa: E402
    FORBIDDEN_QUOTE_VARS,
    KisQuoteClient,
    QuoteCredentials,
)
from stockbot_io.providers.kis_minute import (  # noqa: E402
    KR_SOURCE,
    PROVIDER_VERSION,
    TIMEFRAME,
    US_SOURCE,
    KisMinuteHistory,
    MinuteDay,
)

WRITER_ID = "stockbot_io.minute_backfill"
TZ = {"KR": ZoneInfo("Asia/Seoul"), "US": ZoneInfo("America/New_York")}
SOURCE = {"KR": KR_SOURCE, "US": US_SOURCE}
MAX_SESSIONS = 250
EXIT_USAGE = 1
EXIT_OK = ingest_bars.EXIT_OK
EXIT_PROVIDER = ingest_bars.EXIT_PROVIDER
EXIT_LAKE = ingest_bars.EXIT_LAKE
EXIT_PARTIAL = ingest_bars.EXIT_PARTIAL
_SEVERITY = {EXIT_LAKE: 3, EXIT_PROVIDER: 2, EXIT_PARTIAL: 1, EXIT_OK: 0}
ABORT_AFTER_FAILURES = 5


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        prog="scripts/ops/backfill_minute_bars.py",
        description="고른 종목의 최근 N 거래일 1분봉을 lake(tf=M1, 날 파티션)에 채운다(없는 종목·날만)",
    )
    parser.add_argument("--market", required=True, choices=("KR", "US"))
    parser.add_argument("--lake-root", required=True)
    parser.add_argument("--state-dir", required=True)
    parser.add_argument("--env-file", default=None, help="자격 파일(KIS_QUOTE_* 이름만 읽는다)")
    parser.add_argument("--token-cache-dir", default=None, help="KIS 토큰 캐시(생략 = --state-dir)")
    parser.add_argument("--sessions", type=int, default=20, help=f"최근 거래일 수(기본 20, 1..{MAX_SESSIONS})")
    parser.add_argument("--to", default=None, help="마지막 거래일(그 시장 현지, 생략 = 마감된 최근 거래일)")
    parser.add_argument("--settle-minutes", type=int, default=30)
    parser.add_argument("--symbols", default=None, help="쉼표 구분 종목")
    parser.add_argument("--top-turnover", type=int, default=0, help="lake D1 마지막 거래일 거래대금 상위 N")
    parser.add_argument("--watchlist", default=None, help="watchlist.json(active 기록)")
    parser.add_argument(
        "--holdings", action="append", default=[], help="보유 파일(external_broker_snapshot / manual_positions, 반복)"
    )
    parser.add_argument("--candidates-dir", default=None, help="후보 파일 폴더(가장 새 <M>_*.json)")
    parser.add_argument("--roster", default=None, help="US: 명부(기본 <state-dir>/us_universe_master.json)")
    parser.add_argument("--max-symbols", type=int, default=0, help="고른 종목 수 상한(0 = 없음)")
    parser.add_argument("--chunk-symbols", type=int, default=50, help="이만큼 받을 때마다 커밋")
    parser.add_argument("--pause-seconds", type=float, default=0.05, help="종목 사이 쉼")
    parser.add_argument("--dry-run", action="store_true")
    add_gc_arguments(parser)
    return parser


# ── 종목 고르기 ────────────────────────────────────────────────────────────


def _is_symbol(market: str, text: str) -> bool:
    if market == "KR":
        return len(text) == 6 and text.isalnum()
    return bool(text) and len(text) <= 10 and text.replace(".", "").replace("-", "").isalnum() and not text.isdigit()


def _read(path: Path) -> Any:
    return json.loads(path.read_text(encoding="utf-8"))


def watchlist_symbols(path: Path, market: str) -> list[str]:
    doc = _read(path)
    records = doc.get("records") if isinstance(doc, dict) else None
    out: list[str] = []
    for record in (records or {}).values() if isinstance(records, dict) else []:
        if not isinstance(record, dict) or not record.get("active"):
            continue
        symbol = str(record.get("symbol") or "").strip().upper()
        if _is_symbol(market, symbol):
            out.append(symbol)
    return out


def holding_symbols(path: Path, market: str) -> list[str]:
    """`external_broker_snapshot.json` positions · `manual_positions.json` records — 심볼·시장 칸만."""
    doc = _read(path)
    rows: list[Any] = []
    if isinstance(doc, dict):
        if isinstance(doc.get("positions"), list):
            rows = doc["positions"]
        elif isinstance(doc.get("records"), dict):
            rows = list(doc["records"].values())
    out: list[str] = []
    for row in rows:
        if not isinstance(row, dict) or str(row.get("market") or "").upper() != market:
            continue
        symbol = str(row.get("symbol") or "").strip().upper()
        if _is_symbol(market, symbol):
            out.append(symbol)
    return out


def candidate_symbols(folder: Path, market: str) -> tuple[list[str], str | None]:
    files = sorted(folder.glob(f"{market}_*.json"), key=lambda p: p.stat().st_mtime, reverse=True)
    for path in files:
        try:
            doc = _read(path)
        except (OSError, ValueError):
            continue
        items = doc.get("candidates") if isinstance(doc, dict) else None
        if not isinstance(items, list):
            continue
        out = [
            str(item.get("symbol") or "").strip().upper()
            for item in items
            if isinstance(item, dict) and _is_symbol(market, str(item.get("symbol") or "").strip().upper())
        ]
        return out, path.name
    return [], None


def top_turnover(lake_root: Path, market: str, count: int, end: date) -> list[str]:
    """lake D1 에서 `end` 이하 마지막 거래일의 거래대금 상위(HEALTHY). 기준지수 id 는 종목 꼴이 아니라 빠진다."""
    for month_back in range(3):
        anchor = (end.replace(day=1) - timedelta(days=31 * month_back)).replace(day=1)
        partition = ingest_bars.bars_partition(market, "D1", anchor.isoformat())
        if stockcore.lake_current_generation(str(lake_root), ingest_bars.DATASET, partition) is None:
            continue
        rows = stockcore.lake_read_bars(str(lake_root), market, "D1", anchor.isoformat())["rows"]
        limit_ns = int(datetime(end.year, end.month, end.day, 23, 59, tzinfo=TZ[market]).timestamp()) * 10**9
        days = sorted({int(r["ts_ns"]) for r in rows if int(r["ts_ns"]) <= limit_ns})
        if not days:
            continue
        last = days[-1]
        best: dict[str, tuple[int, float]] = {}
        for row in rows:
            if int(row["ts_ns"]) != last or row["quality"] != "HEALTHY" or row["turnover"] is None:
                continue
            symbol = str(row["instrument_id"])
            if not _is_symbol(market, symbol):
                continue
            value = int(row["turnover"]) / 10 ** int(row["price_scale"])
            held = best.get(symbol)
            if held is None or int(row["revision"]) > held[0]:
                best[symbol] = (int(row["revision"]), value)
        return [s for s, _ in sorted(best.items(), key=lambda kv: (-kv[1][1], kv[0]))[:count]]
    return []


def pick_sessions(now_ns: int, market: str, sessions: int, to: str | None, settle_ns: int, calendar) -> list[date]:
    today = datetime.fromtimestamp(now_ns / 1e9, TZ[market]).date()
    end = date.fromisoformat(to) if to else today
    start = end - timedelta(days=sessions * 2 + 30)
    done = [day for day, close_ns in calendar(market, start, end) if close_ns + settle_ns <= now_ns]
    if not done:
        raise ValueError(f"{start}~{end} 에 마감된 거래일이 없다")
    return done[-sessions:]


def held_symbols(lake_root: Path, market: str, day: date) -> set[str]:
    partition = ingest_bars.bars_partition(market, TIMEFRAME, day.isoformat())
    if stockcore.lake_current_generation(str(lake_root), ingest_bars.DATASET, partition) is None:
        return set()
    outcome = stockcore.lake_read_bars(str(lake_root), market, TIMEFRAME, day.isoformat())
    if outcome["quarantined"]:
        raise RuntimeError(f"{partition} 에 격리된 파일이 있다: {outcome['quarantined']}")
    return {str(row["instrument_id"]) for row in outcome["rows"]}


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
    market = args.market
    state_dir = Path(args.state_dir)
    lake_root = Path(args.lake_root)
    started = now_ns()
    run_day = datetime.fromtimestamp(started / 1e9, TZ[market]).date()
    log = ingest_daily._Log(state_dir / "logs" / "backfill_minute" / f"{market}-{run_day.isoformat()}.log", now_ns)
    log(f"[backfill_minute] start market={market} lake={lake_root} sessions={args.sessions} dry_run={args.dry_run}")
    if not 1 <= args.sessions <= MAX_SESSIONS:
        log(f"[backfill_minute] --sessions 는 1..{MAX_SESSIONS} 이다")
        return EXIT_USAGE
    env: dict[str, str] = dict(os.environ if environ is None else environ)
    if args.env_file:
        names = ["KIS_QUOTE_APP_KEY", "KIS_QUOTE_APP_SECRET", "KIS_QUOTE_ENV", "KIS_QUOTE_BASE_URL"]
        try:
            loaded = ingest_daily.read_env_file(Path(args.env_file), [*names, *FORBIDDEN_QUOTE_VARS])
        except OSError as exc:
            log(f"[backfill_minute] 자격 파일을 읽지 못했다({type(exc).__name__}) — {args.env_file}")
            return EXIT_USAGE
        env.update(loaded)
        log(f"[backfill_minute] env-file 에서 가져온 이름: {sorted(loaded)}")
    try:
        window = pick_sessions(
            started, market, args.sessions, args.to, args.settle_minutes * 60 * 1_000_000_000, sessions
        )
    except (ValueError, KeyError, ImportError) as exc:
        log(f"[backfill_minute] 거래일을 정하지 못했다: {type(exc).__name__}: {exc}")
        return EXIT_USAGE
    log(f"[backfill_minute] 창 {window[0]}~{window[-1]} ({len(window)}거래일)")

    # 종목 고르기 — 적힌 순서의 합집합.
    picked: list[str] = []
    sources: dict[str, int] = {}

    def add(label: str, symbols: list[str]) -> None:
        fresh = [s for s in symbols if s not in picked]
        picked.extend(dict.fromkeys(fresh))
        sources[label] = len(fresh)

    try:
        if args.symbols:
            add("symbols", [s.strip().upper() for s in args.symbols.split(",") if s.strip()])
        for path in args.holdings:
            add(f"holdings:{Path(path).name}", holding_symbols(Path(path), market))
        if args.watchlist:
            add("watchlist", watchlist_symbols(Path(args.watchlist), market))
        if args.candidates_dir:
            found, name = candidate_symbols(Path(args.candidates_dir), market)
            add(f"candidates:{name}", found)
        if args.top_turnover > 0:
            add("top_turnover", top_turnover(lake_root, market, args.top_turnover, window[-1]))
    except (OSError, ValueError, RuntimeError) as exc:
        log(f"[backfill_minute] 종목 목록을 읽지 못했다: {type(exc).__name__}: {exc}")
        return EXIT_USAGE
    bad = [s for s in picked if not _is_symbol(market, s)]
    if bad:
        log(f"[backfill_minute] {market} 종목 꼴이 아니다: {bad}")
        return EXIT_USAGE
    if args.max_symbols > 0:
        picked = picked[: args.max_symbols]
    log(f"[backfill_minute] 종목 {len(picked)} {json.dumps(sources, ensure_ascii=False)}")
    if not picked:
        log("[backfill_minute] 고른 종목이 없다 — 할 일 없음")
        return EXIT_OK

    venues: dict[str, str] = {}
    unsupported: list[str] = []
    if market == "US":
        roster_path = Path(args.roster) if args.roster else state_dir / "us_universe_master.json"
        try:
            roster = backfill_us_daily.load_roster(roster_path)
        except (OSError, ValueError) as exc:
            log(f"[backfill_minute] 명부를 읽지 못했다: {exc}")
            return EXIT_USAGE
        venues = dict(roster.members)
        unsupported = [s for s in picked if s not in venues]
        picked = [s for s in picked if s in venues]
        if unsupported:
            log(f"[backfill_minute] KIS 거래소를 정하지 못한 종목(부르지 않음): {unsupported}")

    try:
        held = {day: held_symbols(lake_root, market, day) for day in window}
    except (RuntimeError, ValueError) as exc:
        log(f"[backfill_minute] lake 를 읽지 못했다: {exc}")
        return EXIT_LAKE

    owns_client = client is None
    http_client = client if client is not None else httpx.Client()
    token_dir = Path(args.token_cache_dir) if args.token_cache_dir else state_dir
    try:
        kis = KisQuoteClient(QuoteCredentials.from_env(env), http_client, token_cache_dir=token_dir, sleep=sleep)
    except ProviderError as exc:
        if owns_client:
            http_client.close()
        log(f"[backfill_minute] 자격: {exc}")
        return EXIT_USAGE
    history = KisMinuteHistory(kis, now_ns=now_ns)

    results: list[int] = []
    left: list[str] = []
    incomplete: list[str] = []
    empty: list[str] = []
    failures = 0
    any_success = False
    stop: str | None = None
    #: 날 → (종목 → 결과) — 청크마다 커밋.
    pending: dict[date, dict[str, MinuteDay]] = {}
    pending_symbols = 0
    stats = {"rows": 0, "degraded": 0, "dropped": 0}

    def finish(day: date, **fields: Any) -> int:
        exit_code = int(fields.pop("exit_code"))
        partition = ingest_bars.bars_partition(market, TIMEFRAME, day.isoformat())
        manifest = JobManifest(
            job_id=f"minute-backfill-{market}-{day.isoformat()}-{started}-{uuid.uuid4().hex}",
            provider=SOURCE[market],
            version=PROVIDER_VERSION,
            market=market,
            timeframe=TIMEFRAME,
            date=day.isoformat(),
            lake_root=str(lake_root),
            partition=partition,
            started_at_ns=started,
            finished_at_ns=now_ns(),
            exit_code=exit_code,
            dry_run=bool(args.dry_run),
            id_scheme=ingest_bars.ID_SCHEME_RAW,
            token={"issued": kis.issued_token, "cache_error": kis.cache_error},
            **{"rows": 0, "generation": None, "committed": False, **fields},
        )
        path = write_manifest(lake_root, manifest)
        log(
            f"[backfill_minute] {partition} rows={manifest.rows} generation={manifest.generation}"
            f" committed={manifest.committed} exit={exit_code} manifest={path.name}"
            + (f" — {manifest.error}" if manifest.error else "")
        )
        return exit_code

    def flush() -> bool:
        nonlocal pending, pending_symbols
        ok = True
        try:
            with ingest_daily._run_lock(state_dir / f"backfill_minute.{market}.lock", lambda: now_ns() / 1e9):
                for day in sorted(pending):
                    got = {s: r for s, r in pending[day].items() if r.rows}
                    if not got:
                        continue
                    rows = [row for result in got.values() for row in result.rows]
                    lineage = sorted({line for result in got.values() for line in result.lineage})
                    marker = coverage_marker(TIMEFRAME, day.isoformat(), SOURCE[market], listed_scope(sorted(got)))
                    dropped = [f"{s}: {reason}" for s, r in sorted(got.items()) for reason in r.dropped]
                    common = {
                        "rows": len(rows),
                        "source_revisions": lineage,
                        "degraded_rows": sum(r.degraded for r in got.values()),
                        "skipped": dropped[:200],
                    }
                    if args.dry_run:
                        results.append(finish(day, exit_code=EXIT_OK, **common))
                        continue
                    partition = ingest_bars.bars_partition(market, TIMEFRAME, day.isoformat())
                    try:
                        current = stockcore.lake_current_generation(str(lake_root), ingest_bars.DATASET, partition)
                        snapshot = ingest_bars.snapshot_for_commit(
                            lake_root,
                            market,
                            TIMEFRAME,
                            day.isoformat(),
                            rows,
                            [f"{ingest_bars.ID_SCHEME_MARKER_PREFIX}{ingest_bars.ID_SCHEME_RAW}", *lineage],
                            current,
                            id_scheme=ingest_bars.ID_SCHEME_RAW,
                            extra_markers=[marker],
                        )
                        if snapshot.expected_prev is None:
                            results.append(finish(day, exit_code=EXIT_OK, generation=current, **common))
                            continue
                        summary = stockcore.lake_commit_bars(
                            str(lake_root),
                            market,
                            TIMEFRAME,
                            day.isoformat(),
                            snapshot.rows,
                            writer_id=WRITER_ID,
                            source_revisions=snapshot.source_revisions,
                            expected_prev=snapshot.expected_prev,
                        )
                    except (BarConflictError, ValueError, RuntimeError) as exc:
                        results.append(finish(day, exit_code=EXIT_LAKE, error=f"커밋 거부: {exc}", **common))
                        ok = False
                        break
                    gc_report = (
                        None
                        if args.no_gc
                        else run_partition_gc(
                            lake_root,
                            ingest_bars.DATASET,
                            partition,
                            label="backfill_minute",
                            grace_ns=gc_grace_ns_of(args.gc_grace_hours),
                            now_ns=now_ns(),
                            pin_registry=Path(args.pin_registry) if args.pin_registry else None,
                            pin_evidence=Path(args.pin_evidence) if args.pin_evidence else None,
                            pin_binding_sha256=args.pin_binding_sha256,
                            pin_authority_db=Path(args.pin_authority_db) if args.pin_authority_db else None,
                        )
                    )
                    results.append(
                        finish(
                            day,
                            exit_code=EXIT_OK,
                            generation=int(summary["generation"]),
                            committed=True,
                            carried_pit_rows=snapshot.carried_pit_rows,
                            revised_bars=snapshot.revised,
                            gc=gc_report,
                            **common,
                        )
                    )
        except RuntimeError as exc:  # 잠금
            log(f"[backfill_minute] {exc}")
            results.append(EXIT_USAGE)
            ok = False
        pending = {}
        pending_symbols = 0
        return ok

    try:
        for index, symbol in enumerate(picked):
            todo = [day for day in window if symbol not in held[day]]
            if not todo:
                continue
            if stop is not None:
                left.append(symbol)
                continue
            if index:
                sleep(args.pause_seconds)
            try:
                if market == "KR":
                    got = {}
                    for day in sorted(todo, reverse=True):
                        got[day] = history.kr_day(symbol, day)
                else:
                    got = history.us_days(symbol, venues[symbol], todo)
            except ProviderError as exc:
                failures += 1
                left.append(symbol)
                log(f"[backfill_minute] {symbol} 호출 실패: {exc}")
                if not any_success and failures >= ABORT_AFTER_FAILURES:
                    stop = f"처음 {failures}종목이 모두 호출 실패 — 자격·네트워크"
                continue
            any_success = True
            for day, result in got.items():
                if not result.complete:
                    incomplete.append(f"{symbol}:{day}")
                    continue
                if not result.rows:
                    empty.append(f"{symbol}:{day}")
                    continue
                pending.setdefault(day, {})[symbol] = result
                stats["rows"] += len(result.rows)
                stats["degraded"] += result.degraded
                stats["dropped"] += len(result.dropped)
            pending_symbols += 1
            if pending_symbols >= args.chunk_symbols and not flush():
                stop = stop or "lake"
        if stop != "lake" and pending and not flush():
            stop = stop or "lake"
    finally:
        if owns_client:
            http_client.close()

    if stop is not None and stop != "lake":
        results.append(EXIT_PROVIDER)
        log(f"[backfill_minute] 멈춤 — {stop}")
    if left or incomplete or empty or unsupported:
        results.append(EXIT_PARTIAL)
    worst = max([EXIT_OK, *results], key=lambda code: _SEVERITY.get(code, 3))
    summary = {
        "calls": history.calls,
        **stats,
        "left": left[:10],
        "incomplete": len(incomplete),
        "incomplete_first": incomplete[:5],
        "empty": len(empty),
        "empty_first": empty[:5],
        "unsupported": unsupported,
        "token_issued": kis.issued_token,
    }
    log(f"[backfill_minute] done exit={worst} {json.dumps(summary, ensure_ascii=False)}")
    return int(worst)


if __name__ == "__main__":  # pragma: no cover - 프로세스 진입점
    for stream in (sys.stdout, sys.stderr):
        if hasattr(stream, "reconfigure"):
            stream.reconfigure(errors="backslashreplace")
    raise SystemExit(main())
