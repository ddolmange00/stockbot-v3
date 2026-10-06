#!/usr/bin/env python3
"""국장 세션 공식 거래대금 보충 — 체결이 있는데 거래대금이 없는 KR 일봉의 그 세션 값을 KRX 보드(일별매매
``ACC_TRDVAL``)에서 받아 canonical ``daily_values`` 에 적는다. 봉은 건드리지 않는다.

    <python> scripts/ops/backfill_kr_values.py --lake-root data/lake/canonical --state-dir data/state \\
        --env-file env/trade.env [--from YYYY-MM-DD | --sessions 25] [--to YYYY-MM-DD] \\
        [--max-fetch-days N] [--pause-seconds 1.0] [--dry-run] [gc 인자 = ingest_daily 와 같다]

왜(2026-10-06 실측, `plan/DAT.md` DAT-28): KR 일봉 가운데 거래대금이 없는 봉만 있는 (종목, 세션)이 722,079 —
2024-10~2026-08 은 달마다 35~40 %, 마지막 날 2026-09-23. 이관 이력(``kis_daily@membership=*`` 등)이 먼저 그 세션을
쥐고 있어서 `backfill_krx_board.py` 규칙 4 가 KRX 보드 행(거래대금 있음)을 버렸다 — 이관분 = 수정주가, KRX = 원가라
같은 봉으로 겨루면 병합이 거부한다(`bars_ingest/merge.rs` 규칙 4). 거래대금이 없으면 §2 유니버스 하한은 그 종목을
NOT_READY 로 거르고 하한 코호트·스크리너는 말없이 뺀다 — 빠진 쪽이 유동성 큰 종목이다(2026-08-31 상위 100 중 94).
그 봉은 다른 원천의 사실이라 고치지 않는다 — 그 세션의 값을 옆 데이터셋에 적고, 읽는 쪽
(`stock_host::composition::daily_values::filled`)이 봉에 값이 없을 때만 이 값을 쓴다(미장 `backfill_us_values.py` 와
같은 구조, 리드 결정 2026-10-06).

하는 일:

1. 창 = 범위 모드(``--from`` [``--to``]: 그 사이 마감 + ``--settle-minutes`` 가 지난 모든 거래일 — 과거 채움) 또는
   최근 ``--sessions`` 거래일(기본 25 — 매일 실행: 앞으로 생길 빈 세션도 같은 작업이 채운다). 달력 =
   `backfill_krx_board.pick_range` / `pick_sessions`(XKRX).
2. 대상 = 창 안에서 체결이 있는데(거래량 > 0) 거래대금이 없고(``None`` 또는 0 이하) 그 (티커, 세션) 값이 아직
   ``daily_values`` 에 없는 봉. 봉 읽기는 Rust 다(`stockcore.bars_daily_panel`, 달마다 한 번 — 메모리 상한). 티커 =
   6자 영숫자 단축코드만(지수 행은 보드에 없다). 대상이 있는 날만 부른다 — 다시 돌리면 남은 날만(호출 0 이면 끝).
3. 대상 날마다 KRX 보드 둘(``sto/stk_bydd_trd`` · ``sto/ksq_bydd_trd`` — `providers.kr.krx_daily`, 호출 둘)을 받아
   그 provider 의 정규화(``malformed_as_missing``)를 그대로 쓴다: 값 = 그 정규화가 봉으로 친 행의 거래대금. 보드가 봉으로
   치지 않는 종목(무거래 · 시간외만 · 손상)과 거래대금 칸이 빈 행은 값이 아니다(쓰지 않고 사유를 센다). 거래량 0 인데
   거래대금이 있는 행은 모순이라 쓰지 않는다. 대상이 아닌 종목의 값은 쓰지 않는다(러너의 값 책 크기 — 비교 관측이
   필요해지면 넓힌다).
4. 행 = 티커 키(``TICKER``, ``permanent_id`` 비움), basis ``KRX_ONLY``(KRX 체결만 — 넥스트레이드 제외, 봉의 거래량
   기준 어휘와 같은 이름, `stock_domain::canonical::daily_value_basis`), 통화 ``KRW``, 값 = 정확한 십진(봉 틱 → 최소
   자릿수 정수). occurred = 세션 마감(XKRX), available = 그 보드 응답을 받은 시각, ingested = 커밋 잠금을 쥔 시각
   (읽는 쪽은 ingested + 15분부터 읽는다 — `backfill_us_values.py` 5).
5. 커밋 = 세션 연도 파티션(``market=KR/period=<YYYY>``)마다 `_open_commit.commit_partition`(같은 값 = 재관측, 다른
   값 = 다음 revision). 계보 = 그 행을 만든 보드 응답(``krx_openapi:<basDd>:<endpoint>:<sha256>``). 잠금 =
   ``<state-dir>/backfill_kr_values.lock``. 파티션마다 job manifest(``timeframe = daily_values``), 로그 =
   ``<state-dir>/logs/backfill_kr_values/KR-<실행일>.log``.

종료코드: 0 = 대상 날을 모두 불렀다 · 1 = 사용법·달력·자격·잠금 · 2 = provider(연속 실패 — 자격·네트워크) ·
3 = lake · 4 = 남은 날(``--max-fetch-days`` · 날별 호출 실패).
자격 = ``--env-file`` 에서 ``--api-key-env``(기본 ``KRX_OPENAPI_KEY``) 이름 하나만. 값은 로그·manifest 에 없다.

판단 권한 0: 관측 사실만 적재한다. 예약 작업을 등록하지 않는다.
"""

from __future__ import annotations

import argparse
import json
import os
import re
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

import backfill_krx_board  # noqa: E402  (같은 폴더 — 달력 창·재시도 규칙을 같이 쓴다)
import backfill_us_daily  # noqa: E402  (커밋 잠금)
import backfill_us_values  # noqa: E402  (정확한 십진)
import httpx  # noqa: E402
import ingest_daily  # noqa: E402
import stockcore  # noqa: E402
from stockbot_io.jobs._open_commit import REV_KEY, PartitionOutcome, commit_partition  # noqa: E402
from stockbot_io.manifest import JobManifest, add_gc_arguments, write_manifest  # noqa: E402
from stockbot_io.normalize.bars import QUALITY_HEALTHY, NormalizeError, call_kernel  # noqa: E402
from stockbot_io.providers.base import ProviderError, RawBatch, RawRequest, as_text  # noqa: E402
from stockbot_io.providers.kr.krx_daily import (  # noqa: E402
    PROVIDER_ID,
    PROVIDER_VERSION,
    ROWS_KEY,
    KrxDailyProvider,
)

MARKET = "KR"
DATASET = "daily_values"
WRITER_ID = "stockbot_io.kr_values_backfill"
TZ = ZoneInfo("Asia/Seoul")
METRIC = "TRADED_VALUE"
SOURCE_METRIC = "ACC_TRDVAL"
BASIS = "KRX_ONLY"
CURRENCY = "KRW"
ID_SCHEME = "TICKER"
#: 매일 실행의 창 — 유니버스 창 20세션 + 물러설 수 있는 5(미장과 같은 수).
DEFAULT_SESSIONS = 25
TICKER = re.compile(r"^[0-9A-Z]{6}$")
EXIT_USAGE = 1
EXIT_OK = backfill_us_daily.EXIT_OK
EXIT_PROVIDER = backfill_us_daily.EXIT_PROVIDER
EXIT_LAKE = backfill_us_daily.EXIT_LAKE
EXIT_PARTIAL = backfill_us_daily.EXIT_PARTIAL
_SEVERITY = {EXIT_LAKE: 3, EXIT_PROVIDER: 2, EXIT_PARTIAL: 1, EXIT_OK: 0}


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        prog="scripts/ops/backfill_kr_values.py",
        description="체결이 있는데 거래대금이 없는 국장 일봉의 세션 값을 daily_values 에 채운다(봉은 그대로)",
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
        "--from", dest="start", default=None, help="범위 모드 첫 날 YYYY-MM-DD(과거 채움)"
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
        "--max-fetch-days",
        type=int,
        default=0,
        help="이번 실행이 부르는 날 수 상한(0 = 없음, 나머지는 다음 실행 — 날마다 호출 둘)",
    )
    parser.add_argument("--pause-seconds", type=float, default=1.0, help="날 사이 쉼(초, 기본 1.0)")
    parser.add_argument(
        "--lock-wait-seconds",
        type=float,
        default=900.0,
        help="커밋 잠금을 기다리는 최대 시간(기본 900)",
    )
    parser.add_argument("--dry-run", action="store_true", help="받고 병합까지만, 커밋 없음")
    add_gc_arguments(parser)
    return parser


# ── 대상 ──────────────────────────────────────────────────────────────────


def partition_of(day_iso: str) -> str:
    """세션 날짜의 파티션(``market=KR/period=<YYYY>``) — 경로 규칙은 Rust 가 가진다."""
    return stockcore.canonical_partition(DATASET, day_iso, market=MARKET)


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
    held: set[tuple[str, str]],
    known_at_ns: int,
) -> dict[str, set[str]]:
    """세션 ISO → 그 세션에 체결이 있는데 거래대금이 없고 아직 값이 없는 티커. 봉은 달마다 한 번 읽는다."""
    wanted = {day.isoformat() for day in window}
    months: dict[tuple[int, int], list[date]] = {}
    for day in window:
        months.setdefault((day.year, day.month), []).append(day)
    out: dict[str, set[str]] = {}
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
            ticker = str(symbol)
            if not TICKER.match(ticker):
                continue
            for day, volume, turnover in zip(
                bars["days"], bars["volume"], bars["turnover"], strict=True
            ):
                iso = f"{day[:4]}-{day[4:6]}-{day[6:]}"
                if (
                    iso in wanted
                    and int(volume) > 0
                    and (turnover is None or turnover <= 0)
                    and (ticker, iso) not in held
                ):
                    out.setdefault(iso, set()).add(ticker)
    return out


# ── 값 ────────────────────────────────────────────────────────────────────


@dataclass
class Values:
    """받은 것 — 파티션마다 행(``_rev`` = 그 행을 만든 응답의 계보 한 줄)과 쓰지 않은 대상의 사유 집계."""

    rows: dict[str, list[dict[str, Any]]] = field(default_factory=dict)
    not_on_board: int = 0
    no_value: int = 0
    contradictions: list[str] = field(default_factory=list)


def board_lineage(raw: RawBatch) -> dict[str, str]:
    """티커 → 그 행이 실린 보드 응답의 계보 한 줄(``krx_openapi:<basDd>:<endpoint>:<sha256>``)."""
    bas_dd = raw.request.date_iso.replace("-", "")
    out: dict[str, str] = {}
    for payload in raw.payloads:
        line = f"{PROVIDER_ID}:{bas_dd}:{payload.endpoint}:{payload.sha256}"
        for row in payload.body[ROWS_KEY]:
            symbol = as_text(row.get("ISU_CD"))
            if symbol:
                out.setdefault(symbol, line)
    return out


def value_rows(
    day_iso: str,
    raw: RawBatch,
    bars: Sequence[Mapping[str, Any]],
    wanted: set[str],
    *,
    close_ns: int,
    ingested_at_ns: int,
    values: Values,
) -> set[str]:
    """한 날의 보드 봉(정규화 결과) → 대상 티커의 값 행. 행을 만든 티커."""
    lineage = board_lineage(raw)
    by_symbol = {str(bar["instrument_id"]): bar for bar in bars}
    made: set[str] = set()
    for ticker in sorted(wanted):
        bar = by_symbol.get(ticker)
        if bar is None:
            values.not_on_board += 1
            continue
        turnover = bar["turnover"]
        if turnover is None:
            values.no_value += 1
            continue
        volume = int(bar["volume"])
        if volume == 0 and int(turnover) != 0:
            values.contradictions.append(f"{ticker} {day_iso}: 거래량 0 인데 거래대금 {turnover}")
            continue
        value_raw, value_scale = backfill_us_values.exact_value(
            int(turnover), int(bar["price_scale"])
        )
        available = int(bar["pit_available_at_ns"])
        line = lineage[ticker]
        values.rows.setdefault(partition_of(day_iso), []).append(
            {
                "value_id": "",
                "market": MARKET,
                "instrument_id": ticker,
                "id_scheme": ID_SCHEME,
                "permanent_id": None,
                "session_date": day_iso,
                "metric_id": METRIC,
                "source_metric_id": SOURCE_METRIC,
                "value_raw": value_raw,
                "value_scale": value_scale,
                "currency": CURRENCY,
                "basis": BASIS,
                "volume": volume,
                "source_id": PROVIDER_ID,
                "source_revision": line,
                "occurred_at_ns": int(close_ns),
                "available_at_ns": available,
                "ingested_at_ns": max(int(ingested_at_ns), available),
                "quality": QUALITY_HEALTHY,
                "revision": 0,
                "supersedes": None,
                REV_KEY: line,
            }
        )
        made.add(ticker)
    return made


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
        state_dir / "logs" / "backfill_kr_values" / f"{MARKET}-{run_day.isoformat()}.log", now_ns
    )
    log(
        f"[backfill_kr_values] start lake={lake_root} from={args.start} sessions={args.sessions}"
        f" to={args.to} max_fetch_days={args.max_fetch_days} dry_run={args.dry_run}"
    )
    if args.start is None and not 1 <= args.sessions <= backfill_krx_board.MAX_SESSIONS:
        log(f"[backfill_kr_values] --sessions 는 1..{backfill_krx_board.MAX_SESSIONS} 이다")
        return EXIT_USAGE
    if not args.api_key_env.startswith("KRX_"):
        # 다른 비밀(KIS 앱 시크릿 등)을 KRX 로 보내지 않게.
        log("[backfill_kr_values] --api-key-env 는 KRX_ 로 시작해야 한다")
        return EXIT_USAGE
    env: dict[str, str] = dict(os.environ if environ is None else environ)
    if args.env_file:
        try:
            loaded = ingest_daily.read_env_file(Path(args.env_file), [args.api_key_env])
        except OSError as exc:
            log(
                f"[backfill_kr_values] 자격 파일을 읽지 못했다({type(exc).__name__}) — {args.env_file}"
            )
            return EXIT_USAGE
        env.update(loaded)
        log(f"[backfill_kr_values] env-file 에서 가져온 이름: {sorted(loaded)}")
    api_key = env.get(args.api_key_env, "")
    if not api_key:
        log(f"[backfill_kr_values] 환경변수 {args.api_key_env} 가 비어 있다")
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
    except (ValueError, KeyError, ImportError) as exc:
        log(f"[backfill_kr_values] 거래일을 정하지 못했다: {type(exc).__name__}: {exc}")
        return EXIT_USAGE
    log(f"[backfill_kr_values] 창 {window[0]}~{window[-1]} ({len(window)}거래일)")

    try:
        held = held_values(lake_root, [day.isoformat() for day in window])
        wanted = targets(lake_root, window, held, started)
    except (RuntimeError, ValueError) as exc:
        log(f"[backfill_kr_values] lake 를 읽지 못했다: {type(exc).__name__}: {exc}")
        return EXIT_LAKE
    todo = sorted(wanted)
    log(
        f"[backfill_kr_values] 이미 값이 있는 (티커, 세션) {len(held)} · 대상 날 {len(todo)}"
        f" · 대상 (티커, 세션) {sum(len(t) for t in wanted.values())} · 예상 호출 {2 * len(todo)}"
    )

    owns_client = client is None
    http_client = client if client is not None else httpx.Client()
    provider = KrxDailyProvider(api_key, http_client, now_ns=now_ns)
    values = Values()
    budget = args.max_fetch_days if args.max_fetch_days > 0 else None
    fetched = 0
    left: list[str] = []
    failed: dict[str, str] = {}
    rejected: dict[str, str] = {}
    stop: str | None = None
    consecutive_failures = 0

    def fetch(day_iso: str) -> RawBatch:
        attempt = 0
        while True:
            try:
                return provider.fetch(RawRequest(market=MARKET, date_iso=day_iso))
            except ProviderError:
                attempt += 1
                if attempt > backfill_krx_board.RETRIES:
                    raise
                sleep(backfill_krx_board.RETRY_S * attempt)

    results: list[int] = []
    committed_rows = 0
    lake_failed = False

    def finish(
        partition: str, rows: list[dict[str, Any]], outcome: PartitionOutcome | None, **fields: Any
    ) -> int:
        exit_code = int(fields.pop("exit_code"))
        days = sorted({row["session_date"] for row in rows})
        manifest = JobManifest(
            job_id=f"kr-values-backfill-{partition.rsplit('=', 1)[-1]}-{started}-{uuid.uuid4().hex}",
            provider=PROVIDER_ID,
            version=PROVIDER_VERSION,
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
            **fields,
        )
        path = write_manifest(lake_root, manifest)
        log(
            f"[backfill_kr_values] {partition} added={manifest.rows} generation={manifest.generation}"
            f" committed={manifest.committed} exit={exit_code} manifest={path.name}"
            + (f" — {manifest.error}" if manifest.error else "")
        )
        return exit_code

    def flush(partition: str) -> None:
        """한 연도 파티션의 행을 커밋하고 손에서 놓는다 — 창이 그 해를 지나면 바로(메모리 = 한 해치, 중간에
        멈춰도 끝난 해는 남는다)."""
        nonlocal committed_rows, lake_failed
        rows = values.rows.pop(partition, [])
        if not rows:
            return
        try:
            with backfill_us_daily._wait_lock(
                state_dir / "backfill_kr_values.lock",
                lambda: now_ns() / 1e9,
                args.lock_wait_seconds,
                sleep,
            ):
                # 잠금을 쥔 지금이 적재 시각이다(`backfill_us_values.py` 5 — 읽는 쪽 유예를 받기·대기가 먹지 않게).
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
                        label="backfill_kr_values",
                    )
                except (RuntimeError, ValueError, OSError) as exc:
                    results.append(
                        finish(
                            partition, rows, None, exit_code=EXIT_LAKE, error=f"커밋 거부: {exc}"
                        )
                    )
                    lake_failed = True
                    return
                committed_rows += len(rows)
                results.append(finish(partition, rows, outcome, exit_code=EXIT_OK))
        except RuntimeError as exc:  # 잠금
            log(f"[backfill_kr_values] {exc}")
            results.append(EXIT_USAGE)
            lake_failed = True

    try:
        for day_iso in todo:
            for done in [part for part in values.rows if part != partition_of(day_iso)]:
                flush(done)
            if lake_failed and stop is None:
                stop = "커밋 실패 — 더 부르지 않는다"
            if stop is not None or (budget is not None and fetched >= budget):
                left.append(day_iso)
                continue
            if fetched:
                sleep(args.pause_seconds)
            fetched += 1
            try:
                raw = fetch(day_iso)
            except ProviderError as exc:
                consecutive_failures += 1
                failed[day_iso] = str(exc)
                if consecutive_failures >= backfill_krx_board.CONSECUTIVE_FAIL_LIMIT:
                    stop = f"{consecutive_failures}날 연속 호출 실패(마지막: {exc}) — 자격·네트워크"
                continue
            consecutive_failures = 0
            try:
                report = provider.normalize_report(raw, malformed_as_missing=True)
            except NormalizeError as exc:
                # 응답 자체의 결함(다른 거래일 · 같은 종목 두 번) — 다시 불러도 같다, 사유로 남긴다.
                rejected[day_iso] = str(exc)
                continue
            value_rows(
                day_iso,
                raw,
                report.rows,
                wanted[day_iso],
                close_ns=closes[day_iso],
                ingested_at_ns=now_ns(),
                values=values,
            )
    finally:
        if owns_client:
            http_client.close()
    for partition in sorted(values.rows):
        if not lake_failed:
            flush(partition)

    if stop is not None and not lake_failed:
        results.append(EXIT_PROVIDER)
    if stop is not None:
        log(f"[backfill_kr_values] 멈춤 — {stop}")
    for note in values.contradictions[:30]:
        log(f"[backfill_kr_values] 모순이라 쓰지 않음: {note}")

    if left or failed:
        results.append(EXIT_PARTIAL)
    worst = max([EXIT_OK, *results], key=lambda code: _SEVERITY.get(code, 3))
    summary_line = {
        "window": [window[0].isoformat(), window[-1].isoformat()],
        "target_days": len(todo),
        "target_pairs": sum(len(t) for t in wanted.values()),
        "fetched_days": fetched,
        "calls": 2 * fetched,
        "value_rows": committed_rows,
        "not_on_board": values.not_on_board,
        "board_without_value": values.no_value,
        "contradictions": len(values.contradictions),
        "left_days": len(left),
        "failed_days": len(failed),
        "failed_first": sorted(failed.items())[:5],
        "rejected_days": len(rejected),
        "rejected_first": sorted(rejected.items())[:5],
    }
    log(
        f"[backfill_kr_values] done exit={worst} {json.dumps(summary_line, ensure_ascii=False)}"
        + (" — 다시 돌리면 남은 날만 부른다" if left or failed else "")
    )
    return int(worst)


if __name__ == "__main__":  # pragma: no cover - 프로세스 진입점
    for stream in (sys.stdout, sys.stderr):
        if hasattr(stream, "reconfigure"):
            stream.reconfigure(errors="backslashreplace")
    raise SystemExit(main())
