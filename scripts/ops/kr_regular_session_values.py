#!/usr/bin/env python3
"""국장 커널 정규장 하루 — KR 일봉마다 커널이 읽을 거래량(정규장만)을 canonical ``regular_session_values`` 에 적는다.

    <python> scripts/ops/kr_regular_session_values.py --lake-root data/lake/canonical --state-dir data/state \\
        [--from YYYY-MM-DD | --sessions 5] [--to YYYY-MM-DD] [--dry-run] [gc 인자 = ingest_daily 와 같다]

왜(정민님 결정 2026-10-12 15:1x, 33 감사): 2026-09-14 부터 KRX 일봉 거래량에 KRX 애프터마켓(16:00~20:00 접속매매)이
들어간다(일봉 ÷ 정규장 분봉 합 중앙값 1.0007 → 1.034). 검색식·셋업 커널은 정규장 거래량만 읽는다 — 일중 RVOL 과 과거
이력과 같은 기준, 같은 날 종가 판정이 저녁 체결을 보지 않게. 규칙은 Rust 다(`stockcore.kr_kernel_day` =
`stock_data::volume_basis::kr_kernel_day`): 09-14 전 = 일봉 그대로(PRE_AFTER_MARKET) · 그 뒤 = 정규장 분봉 합
(REGULAR_MINUTES — 분봉 작성기는 정규장을 끝까지 받은 날만 쓴다) · 분봉이 없으면 일봉 - 장후 분봉(DAILY_LESS_AFTER, 상한)
· 둘 다 없으면 행을 쓰지 않는다(읽는 쪽 = 판정 불가, 일봉도 0 도 아니다).

한 세션에 두 번 쓴다(리드 46 2026-10-12):

* 저녁(``--evening``, `minute-kr-daily.cmd` 가 M1 KR 적재 직후 부른다): 그날 세션 하나를 분봉만으로 —
  REGULAR_MINUTES 행만, ``daily_volume``·``parts_gap`` 비움. 일봉은 다음 날 아침에 적재되므로, 러너가 그 일봉을 받을
  때 정규장 값은 이미 읽힌다(적재 + 120초 유예 → 20:3x).
* 아침(`kr-morning-chain.cmd` 의 D1 적재 바로 뒤, setup_facts 앞): 창 전체를 일봉과 함께 — 저녁 행은 다음
  revision 으로 ``daily_volume``·``parts_gap`` 이 채워지고(거래량 값은 같다), 분봉이 없는 종목은 DAILY_LESS_AFTER,
  09-14 전 날은 PRE_AFTER_MARKET.

하는 일:

1. 창 = 범위 모드(``--from`` [``--to``]) 또는 최근 ``--sessions`` 거래일(기본 5 — 매일 실행: 아침 체인의 D1 적재
   바로 뒤라 전날 세션이 마지막 날이다). 마감 + ``--settle-minutes`` 가 지난 날만. 달력 = `backfill_krx_board`.
   저녁 쓰기는 그 창의 마지막 날 하나다.
2. 일봉 = `stockcore.bars_daily_panel`(달마다 한 번, 지금까지 적재된 것). 분봉 = 날마다 `stockcore.bars_minute_volume`
   (정규장 `bars/…/tf=M1` · 장후 `bars_ext/…/tf=M1`, 모르는 쪽 = None).
3. 행 = 티커 키, ``regular_volume`` = 규칙의 값, ``derivation`` = 규칙의 코드, ``daily_volume`` = 그 일봉,
   ``parts_gap`` = 분봉 둘의 합 - 일봉(둘 다 알 때), 분봉 수, ``rule`` = 규칙 판, ``regular_value`` = NULL(v1 — 커널은
   종가 × 거래량으로 돈을 재서 읽지 않는다). occurred = 세션 마감, available = 만든 시각, ingested = 커밋 잠금을 쥔
   시각(읽는 쪽은 ingested + 120초부터 — 이 데이터셋 고유 유예 `REGULAR_SESSION_ADMISSION_DELAY_NS`, 러너 일봉 탐침
   60초 두 번. `daily_values` 의 15분과 다르다, 리드 46 2026-10-13 C1-5).
4. 커밋 = 세션 연도 파티션(``market=KR/period=<YYYY>``)마다 `_open_commit.commit_partition`(같은 값 = 재관측, 다른
   값 = 다음 revision). 잠금 = ``<state-dir>/kr_regular_session_values.lock``. 로그 =
   ``<state-dir>/logs/kr_regular_session_values/KR-<실행일>.log``.
5. 커밋 지연 = 커밋한 manifest 의 ``committed_at_ns`` - ingested(잠금을 쥔 시각). 유예가 성립하려면 지연 + 탐침 한 번
   < 120초, 즉 지연 ≤ ``COMMIT_LATE_AFTER_NS``(60초)여야 재생이 라이브 러너가 못 읽었을 행을 읽지 않는다. 매 실행
   파티션마다 ``commit_lag_ms`` 를 로그에, 최대값을 ``done`` 요약(``commit_lag_max_ms``)에 남기고, 넘으면
   ``REGULAR_VALUES_COMMIT_LATE:<ms>`` 줄을 쓴다. 종료코드는 바꾸지 않는다 — 행은 커밋됐고 값도 맞다(유예 크기의
   입력이지 쓰기 실패가 아니다). 0 이 아닌 코드는 아침 체인이 그 단계를 실패로 세어 뒤 단계의 실제 실패를 가린다.

종료코드: 0 = 끝(커밋 지연 경보 포함) · 1 = 사용법·달력·잠금 · 3 = lake · 4 = 일부 날의 분봉을 읽지 못함.
키·호출 0(lake 만 읽는다). 판단 권한 0. 예약 작업을 등록하지 않는다(아침 체인 `kr-morning-chain.cmd` 가 부른다).
"""

from __future__ import annotations

import argparse
import json
import sys
import time
import uuid
from collections.abc import Callable, Sequence
from datetime import date, datetime
from pathlib import Path
from typing import Any
from zoneinfo import ZoneInfo

_OPS = Path(__file__).resolve().parent
if str(_OPS) not in sys.path:
    sys.path.insert(0, str(_OPS))

import backfill_krx_board  # noqa: E402  (달력 창)
import backfill_us_daily  # noqa: E402  (커밋 잠금)
import ingest_daily  # noqa: E402
import stockcore  # noqa: E402
from stockbot_io.jobs._open_commit import REV_KEY, PartitionOutcome, commit_partition  # noqa: E402
from stockbot_io.manifest import JobManifest, add_gc_arguments, write_manifest  # noqa: E402
from stockbot_io.normalize.bars import QUALITY_HEALTHY, call_kernel  # noqa: E402

MARKET = "KR"
DATASET = "regular_session_values"
SOURCE_ID = "kr_kernel_day"
WRITER_ID = "stockbot_io.kr_regular_session_values"
TZ = ZoneInfo("Asia/Seoul")
CURRENCY = "KRW"
ID_SCHEME = "TICKER"
#: 매일 실행의 창 — 전날 세션 + 늦게 정정된 분봉을 다시 볼 여유.
DEFAULT_SESSIONS = 5
#: 읽는 쪽 유예(Rust `stock_lake::regular_session_values::REGULAR_SESSION_ADMISSION_DELAY_NS` 와 같은 값 — 시험이 고정).
ADMISSION_GRACE_NS = 120_000_000_000
#: 러너 일봉 탐침 간격(유예 = 탐침 두 번).
RUNNER_PROBE_NS = 60_000_000_000
#: 이보다 긴 커밋 지연 = 지연 + 탐침 한 번이 유예를 넘을 수 있다 → ``REGULAR_VALUES_COMMIT_LATE``.
COMMIT_LATE_AFTER_NS = ADMISSION_GRACE_NS - RUNNER_PROBE_NS
LATE_CODE = "REGULAR_VALUES_COMMIT_LATE"
EXIT_USAGE = 1
EXIT_OK = backfill_us_daily.EXIT_OK
EXIT_LAKE = backfill_us_daily.EXIT_LAKE
EXIT_PARTIAL = backfill_us_daily.EXIT_PARTIAL
_SEVERITY = {EXIT_LAKE: 3, EXIT_PARTIAL: 1, EXIT_OK: 0}


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        prog="scripts/ops/kr_regular_session_values.py",
        description="국장 일봉마다 커널이 읽을 정규장 거래량을 regular_session_values 에 적는다",
    )
    parser.add_argument(
        "--lake-root", required=True, help="canonical lake 루트(data/lake/canonical)"
    )
    parser.add_argument("--state-dir", required=True, help="로그·잠금 자리(data/state)")
    parser.add_argument(
        "--from", dest="start", default=None, help="범위 모드 첫 날 YYYY-MM-DD(백필)"
    )
    parser.add_argument(
        "--sessions",
        type=int,
        default=DEFAULT_SESSIONS,
        help=f"범위 모드가 아니면 최근 거래일 수(기본 {DEFAULT_SESSIONS})",
    )
    parser.add_argument(
        "--to", default=None, help="마지막 거래일 YYYY-MM-DD(생략 = 마감된 최근 거래일)"
    )
    parser.add_argument(
        "--settle-minutes", type=int, default=30, help="마감 뒤 이만큼 지난 날만(기본 30)"
    )
    parser.add_argument(
        "--lock-wait-seconds",
        type=float,
        default=900.0,
        help="커밋 잠금을 기다리는 최대 시간(기본 900)",
    )
    parser.add_argument(
        "--evening",
        action="store_true",
        help="저녁 쓰기(M1 적재 직후): 그날 세션 하나를 분봉만으로 — REGULAR_MINUTES 만, daily_volume 은 비움",
    )
    parser.add_argument("--dry-run", action="store_true", help="병합까지만, 커밋 없음")
    # py-module.cmd 가 모든 작업에 --env-file 을 붙인다 — 이 작업은 키를 읽지 않으므로 받아서 버린다
    # (없으면 argparse 가 exit 2 로 거절해 저녁·아침 쓰기가 한 번도 커밋되지 않았다, 리드 a2 10-19).
    parser.add_argument("--env-file", default=None, help=argparse.SUPPRESS)
    add_gc_arguments(parser)
    return parser


def partition_of(day_iso: str) -> str:
    """세션 날짜의 파티션(``market=KR/period=<YYYY>``) — 경로 규칙은 Rust 가 가진다."""
    return stockcore.canonical_partition(DATASET, day_iso, market=MARKET)


def daily_volumes(
    lake_root: Path, window: Sequence[date], known_at_ns: int
) -> dict[str, dict[str, int]]:
    """세션 ISO → 티커 → 일봉 거래량(지금까지 적재된 봉). 봉은 달마다 한 번 읽는다(메모리 상한)."""
    wanted = {day.isoformat() for day in window}
    months: dict[tuple[int, int], list[date]] = {}
    for day in window:
        months.setdefault((day.year, day.month), []).append(day)
    out: dict[str, dict[str, int]] = {}
    for days in months.values():
        panel = call_kernel(
            stockcore.bars_daily_panel,
            str(lake_root),
            MARKET,
            days[0].isoformat(),
            days[-1].isoformat(),
            known_at_ns=known_at_ns,
        )
        for symbol, bars in panel["bars"].items():
            for day, volume in zip(bars["days"], bars["volume"], strict=True):
                iso = f"{day[:4]}-{day[4:6]}-{day[6:]}"
                if iso in wanted and volume is not None:
                    out.setdefault(iso, {})[str(symbol)] = int(volume)
    return out


def minute_lineage(lake_root: Path, day_iso: str) -> str:
    """그날 분봉 두 파티션의 committed generation — 행의 ``source_revision``·계보 한 줄."""
    parts = []
    for dataset in ("bars", "bars_ext"):
        generation = stockcore.lake_current_generation(
            str(lake_root), dataset, f"market={MARKET}/tf=M1/date={day_iso}"
        )
        parts.append(
            f"{dataset}:M1:{day_iso}:gen-{generation if generation is not None else 'none'}"
        )
    return f"{SOURCE_ID}:" + "|".join(parts)


def day_rows(
    day_iso: str,
    daily: dict[str, int],
    minutes: dict[str, dict[str, Any]],
    *,
    close_ns: int,
    made_ns: int,
    lineage: str,
) -> tuple[list[dict[str, Any]], int]:
    """한 세션의 행(일봉 또는 정규장 분봉이 있는 티커마다)과 규칙이 모른다고 한 티커 수. 일봉이 없는 티커
    (저녁 쓰기 — 일봉은 다음 날 아침 적재)는 ``daily_volume`` 없이 규칙에 넘긴다: 정규장 분봉만이 그날을 말한다."""
    rows: list[dict[str, Any]] = []
    unknown = 0
    tickers = set(daily) | {t for t, part in minutes.items() if part.get("regular") is not None}
    for ticker in sorted(tickers):
        part = minutes.get(ticker) or {}
        regular = part.get("regular")
        after = part.get("after")
        day = stockcore.kr_kernel_day(day_iso, daily.get(ticker), regular, after)
        if day is None:
            unknown += 1
            continue
        derivation = day["derivation"]
        rows.append(
            {
                "row_id": "",
                "market": MARKET,
                "instrument_id": ticker,
                "id_scheme": ID_SCHEME,
                "permanent_id": None,
                "session_date": day_iso,
                "regular_volume": int(day["volume"]),
                "regular_value": None,
                "value_scale": 0,
                "currency": CURRENCY,
                "derivation": derivation,
                "daily_volume": int(daily[ticker]) if ticker in daily else None,
                "parts_gap": day["gap"],
                "regular_minutes": (
                    int(part["regular_minutes"]) if derivation == "REGULAR_MINUTES" else None
                ),
                "extended_minutes": (
                    int(part["extended_minutes"])
                    if derivation != "PRE_AFTER_MARKET" and after is not None
                    else None
                ),
                "rule": day["rule"],
                "source_id": SOURCE_ID,
                "source_revision": lineage,
                "occurred_at_ns": int(close_ns),
                "available_at_ns": int(made_ns),
                "ingested_at_ns": int(made_ns),
                "quality": QUALITY_HEALTHY,
                "revision": 0,
                "supersedes": None,
                REV_KEY: lineage,
            }
        )
    return rows, unknown


def commit_lag_ns(outcome: PartitionOutcome | None, staged_ns: int | None) -> int | None:
    """커밋한 manifest 의 ``committed_at_ns`` - 행에 찍은 ingested(잠금을 쥔 시각). 커밋이 없으면 None(0 이 아니다)."""
    if outcome is None or outcome.committed_at_ns is None or staged_ns is None:
        return None
    return int(outcome.committed_at_ns) - int(staged_ns)


def main(
    argv: Sequence[str] | None = None,
    *,
    now_ns: Callable[[], int] = time.time_ns,
    sessions: ingest_daily.Sessions = ingest_daily.exchange_sessions,
    sleep: Callable[[float], None] = time.sleep,
) -> int:
    args = build_parser().parse_args(argv)
    state_dir = Path(args.state_dir)
    lake_root = Path(args.lake_root)
    started = now_ns()
    run_day = datetime.fromtimestamp(started / 1e9, TZ).date()
    log = ingest_daily._Log(
        state_dir / "logs" / "kr_regular_session_values" / f"{MARKET}-{run_day.isoformat()}.log",
        now_ns,
    )
    log(
        f"[kr_regular_session_values] start lake={lake_root} from={args.start} sessions={args.sessions}"
        f" to={args.to} dry_run={args.dry_run}"
    )
    if args.start is None and not 1 <= args.sessions <= backfill_krx_board.MAX_SESSIONS:
        log(f"[kr_regular_session_values] --sessions 는 1..{backfill_krx_board.MAX_SESSIONS} 이다")
        return EXIT_USAGE
    settle_ns = args.settle_minutes * 60 * 1_000_000_000
    try:
        if args.start is not None:
            window = backfill_krx_board.pick_range(
                started,
                start=date.fromisoformat(args.start),
                to=args.to,
                settle_ns=settle_ns,
                calendar=sessions,
            )
        else:
            window = backfill_krx_board.pick_sessions(
                started, sessions=args.sessions, to=args.to, settle_ns=settle_ns, calendar=sessions
            )
        closes = {
            day.isoformat(): int(close_ns)
            for day, close_ns in sessions(MARKET, window[0], window[-1])
            if window[0] <= day <= window[-1]
        }
    except (ValueError, KeyError, ImportError, IndexError) as exc:
        log(f"[kr_regular_session_values] 거래일을 정하지 못했다: {type(exc).__name__}: {exc}")
        return EXIT_USAGE
    log(f"[kr_regular_session_values] 창 {window[0]}~{window[-1]} ({len(window)}거래일)")

    if args.evening:
        # The evening write: the last session only, from its minutes alone — its daily bar lands the next
        # morning, and the morning write restates these days with it.
        window = window[-1:]
        daily: dict[str, dict[str, int]] = {}
        log(f"[kr_regular_session_values] 저녁 쓰기 — {window[0]} 분봉만(일봉 없음)")
    else:
        try:
            daily = daily_volumes(lake_root, window, started)
        except (RuntimeError, ValueError) as exc:
            log(f"[kr_regular_session_values] 일봉을 읽지 못했다: {type(exc).__name__}: {exc}")
            return EXIT_LAKE

    by_partition: dict[str, list[dict[str, Any]]] = {}
    counts: dict[str, dict[str, int]] = {}
    failed: dict[str, str] = {}
    for day in window:
        day_iso = day.isoformat()
        bars = daily.get(day_iso, {})
        if not bars and not args.evening:
            failed[day_iso] = "그날 일봉이 없다(적재 전)"
            continue
        try:
            # Every day reads its minutes; the rule (Rust) decides whether a date uses them.
            minutes = stockcore.bars_minute_volume(str(lake_root), MARKET, day_iso)
            lineage = minute_lineage(lake_root, day_iso)
        except (RuntimeError, ValueError, OSError) as exc:
            failed[day_iso] = f"분봉을 읽지 못했다: {exc}"
            continue
        rows, unknown = day_rows(
            day_iso, bars, minutes, close_ns=closes[day_iso], made_ns=now_ns(), lineage=lineage
        )
        by_partition.setdefault(partition_of(day_iso), []).extend(rows)
        tally = counts.setdefault(day_iso, {"unknown": unknown})
        for row in rows:
            tally[row["derivation"]] = tally.get(row["derivation"], 0) + 1
        log(f"[kr_regular_session_values] {day_iso}: {json.dumps(tally, ensure_ascii=False)}")

    results: list[int] = []
    written = 0
    #: 파티션 → 커밋 지연(ms, committed_at - ingested). 커밋하지 않은 파티션(dry-run · 추가 0 · 거부)은 None.
    lags_ms: dict[str, int | None] = {}
    late: list[str] = []
    for partition in sorted(by_partition):
        rows = by_partition[partition]
        outcome: PartitionOutcome | None = None
        error = None
        staged: int | None = None
        try:
            with backfill_us_daily._wait_lock(
                state_dir / "kr_regular_session_values.lock",
                lambda: now_ns() / 1e9,
                args.lock_wait_seconds,
                sleep,
            ):
                # 잠금을 쥔 지금이 적재 시각이다(읽는 쪽 유예를 대기가 먹지 않게).
                staged = now_ns()
                for row in rows:
                    row["ingested_at_ns"] = max(staged, int(row["available_at_ns"]))
                try:
                    outcome = commit_partition(
                        lake_root,
                        DATASET,
                        partition,
                        rows,
                        writer_id=WRITER_ID,
                        dry_run=bool(args.dry_run),
                        gc_args=args,
                        now_ns=now_ns,
                        label="kr_regular_session_values",
                    )
                    written += len(outcome.added)
                    exit_code = EXIT_OK
                except (RuntimeError, ValueError, OSError) as exc:
                    error = f"커밋 거부: {exc}"
                    exit_code = EXIT_LAKE
        except RuntimeError as exc:  # 잠금
            log(f"[kr_regular_session_values] {exc}")
            lags_ms[partition] = None
            results.append(EXIT_USAGE)
            continue
        lag_ns = commit_lag_ns(outcome, staged)
        lags_ms[partition] = None if lag_ns is None else lag_ns // 1_000_000
        days = sorted({row["session_date"] for row in rows})
        manifest = JobManifest(
            job_id=f"kr-regular-session-values-{partition.rsplit('=', 1)[-1]}-{started}-{uuid.uuid4().hex}",
            provider=SOURCE_ID,
            version=str(rows[0]["rule"]) if rows else "",
            market=MARKET,
            timeframe=DATASET,
            date=days[-1] if days else window[-1].isoformat(),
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
            missing_symbols=[f"{d}: {r}" for d, r in sorted(failed.items())],
            gc=outcome.gc if outcome else None,
            error=error,
        )
        path = write_manifest(lake_root, manifest)
        log(
            f"[kr_regular_session_values] {partition} added={manifest.rows} generation={manifest.generation}"
            f" committed={manifest.committed} exit={exit_code} manifest={path.name}"
            f" commit_lag_ms={lags_ms[partition]}" + (f" — {error}" if error else "")
        )
        if lag_ns is not None and lag_ns > COMMIT_LATE_AFTER_NS:
            late.append(partition)
            log(
                f"[kr_regular_session_values] {LATE_CODE}:{lag_ns // 1_000_000} {partition}"
                f" — committed_at - ingested > {COMMIT_LATE_AFTER_NS // 1_000_000} ms"
                f" (유예 {ADMISSION_GRACE_NS // 1_000_000} ms - 탐침 {RUNNER_PROBE_NS // 1_000_000} ms):"
                " 재생이 라이브 러너보다 먼저 읽을 수 있다"
            )
        results.append(exit_code)
    if failed:
        results.append(EXIT_PARTIAL)
        for day_iso, reason in sorted(failed.items())[:10]:
            log(f"[kr_regular_session_values] {day_iso}: {reason}")
    worst = max([EXIT_OK, *results], key=lambda code: _SEVERITY.get(code, 3))
    log(
        "[kr_regular_session_values] done "
        + json.dumps(
            {
                "window": [window[0].isoformat(), window[-1].isoformat()],
                "rows_added": written,
                "days": counts,
                "failed_days": len(failed),
                "commit_lag_ms": lags_ms,
                "commit_lag_max_ms": max(
                    (lag for lag in lags_ms.values() if lag is not None), default=None
                ),
                "commit_late": late,
                "exit": worst,
            },
            ensure_ascii=False,
        )
    )
    return worst


if __name__ == "__main__":
    raise SystemExit(main())
