#!/usr/bin/env python3
"""KRX 보드 전체 일봉 이력 채움(한 번 돌리는 작업) — KOSPI·KOSDAQ 전 종목의 D1 을 최근 N 거래일만큼 lake 에 넣는다.

    <python> scripts/ops/backfill_krx_board.py --lake-root data/lake/canonical --state-dir data/state \\
        --env-file env/trade.env [--sessions 300] [--to YYYY-MM-DD] [--pause-seconds 1.0] \\
        [--max-fetch-days N] [--dry-run] [gc 인자 = ingest_daily 와 같다]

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
4. **이미 있는 행은 건드리지 않는다**: 그날 이미 행이 있는 종목(원천 무관 — 이관분 수정주가 포함)은 KRX 행을 버리고, 그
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
    BAR_STATUS_NO_TRADE,
    COVERAGE_SCOPE_ALL,
    BarConflictError,
    NormalizeError,
    bar_coverage_of,
    bar_status_marker,
    coverage_marker,
    session_open_ns,
)
from stockbot_io.providers.base import ProviderError, RawRequest, source_revisions  # noqa: E402
from stockbot_io.providers.kr.krx_daily import (  # noqa: E402
    PROVIDER_ID,
    PROVIDER_VERSION,
    KrxDailyProvider,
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
#: 한 날짜 조회가 실패하면 더 시도하는 횟수와 쉼(초, 시도마다 늘린다) — `ingest_market_context` 의 KRX 와 같다.
RETRIES = 2
RETRY_S = 2.0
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
        "--to", default=None, help="마지막 거래일 YYYY-MM-DD(생략 = 마감된 최근 거래일)"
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


def _close_of(row: Mapping[str, Any]) -> Decimal:
    return Decimal(int(row["close"])).scaleb(-int(row["price_scale"]))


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
        f"[krx_board_backfill] start lake={lake_root} sessions={args.sessions} to={args.to}"
        f" pause={args.pause_seconds}s max_fetch_days={args.max_fetch_days} dry_run={args.dry_run}"
    )
    if not 1 <= args.sessions <= MAX_SESSIONS:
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
    try:
        days = pick_sessions(
            started,
            sessions=args.sessions,
            to=args.to,
            settle_ns=args.settle_minutes * 60 * 1_000_000_000,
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
    stop: str | None = None

    def fetch(day: date):
        attempt = 0
        while True:
            try:
                raw = provider.fetch(RawRequest(market=MARKET, date_iso=day.isoformat()))
                return raw, provider.normalize_report(raw)
            except ProviderError:
                attempt += 1
                if attempt > RETRIES:
                    raise
                sleep(RETRY_S * attempt)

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
                    current = stockcore.lake_current_generation(
                        str(lake_root), ingest_bars.DATASET, partition
                    )
                    committed: dict[str, Any] = {
                        "rows": [],
                        "source_revisions": [],
                        "quarantined": [],
                    }
                    if current is not None:
                        committed = stockcore.lake_read_bars(
                            str(lake_root), MARKET, TIMEFRAME, group[0].isoformat()
                        )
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
                held_by_ts: dict[int, dict[str, Mapping[str, Any]]] = {}
                for row in committed["rows"]:
                    slot = held_by_ts.setdefault(int(row["ts_ns"]), {})
                    known = slot.get(str(row["instrument_id"]))
                    if known is None or int(row["revision"]) > int(known["revision"]):
                        slot[str(row["instrument_id"])] = row
                rows: list[dict[str, Any]] = []
                markers: list[str] = []
                revisions: set[str] = {
                    f"{ingest_bars.ID_SCHEME_MARKER_PREFIX}{ingest_bars.ID_SCHEME_RAW}"
                }
                notes: list[str] = []
                no_trade: list[str] = []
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
                        stop = f"{day}: {type(exc).__name__}: {exc}"
                        left_days.append(day.isoformat())
                        continue
                    day_iso = day.isoformat()
                    if not report.rows:
                        empty_days.append(day_iso)
                        notes.append(
                            f"{day_iso}: KRX 0행 — 달력 거래일인데 원천이 비었다(표지 없음, 다음 실행이 다시 본다)"
                        )
                        continue
                    held = held_by_ts.get(session_open_ns(MARKET, day_iso), {})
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
                    degraded += report.degraded_rows
                    markers.append(
                        coverage_marker(TIMEFRAME, day_iso, PROVIDER_ID, COVERAGE_SCOPE_ALL)
                    )
                    markers.extend(
                        bar_status_marker(TIMEFRAME, day_iso, s, BAR_STATUS_NO_TRADE)
                        for s in fresh_no_trade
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
    except RuntimeError as exc:  # 잠금
        log(f"[krx_board_backfill] {exc}")
        return EXIT_USAGE
    finally:
        if owns_client:
            http_client.close()

    if stop is not None and stop != "lake":
        results.append(EXIT_PROVIDER)
        log(f"[krx_board_backfill] 멈춤 — {stop}")
    if left_days or empty_days:
        results.append(EXIT_PARTIAL)
    worst = max([EXIT_OK, *results], key=lambda code: _SEVERITY.get(code, 3))
    summary_line = {
        "fetched_days": fetched_days,
        "left_days": len(left_days),
        "first_left": left_days[:1],
        "empty_days": empty_days,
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
