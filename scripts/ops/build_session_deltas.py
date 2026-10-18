#!/usr/bin/env python3
"""세션 거래량 차(`session_deltas.v1`) 생산 — 정규장 봉·초 단위 체결에서 종목·세션·방법마다 한 행 (정민님 결정 2026-10-18,
"차트 CVD 창, 실측 · 근사 둘 다").

    C:/stock/venv-dev/Scripts/python.exe scripts/ops/build_session_deltas.py --market KR \\
        --lake-root data/lake/canonical --state-dir data/state --from 2026-08-20 --to 2026-10-17 \\
        [--source lake_m1|creon_kr_5m|trade_flow] [--creon-db C:/Users/ddolm/orca/data/bars/kr.sqlite3] \\
        [--only 005930,000660] [--dry-run] [gc 인자]
    … --market KR --lake-root data/lake/canonical --state-dir data/state --last-sessions 3   (일일 증분)
    … --market KR --lake-root data/lake/canonical --state-dir data/state --source trade_flow --last-sessions 3

왜: 데스크 차트의 CVD 창(일·주·월봉)은 봉마다 그 기간 세션들의 매수·매도 거래량 차를 쌓는다. 원봉·초 단위 행을 차트가 매번
다시 읽지 않고 세션마다 한 번 쌓아 둔다. 계산은 Rust 다(`stock_data::volume_delta`, 규칙 ``stockcore.VOLUME_DELTA_RULE`` 을
행의 ``rule`` 에 적는다).

일일 증분(``--last-sessions N``): ``--from``/``--to`` 대신 lake M1 에 커밋된 최근 N 세션 — ``lake_m1`` 과 ``trade_flow`` 둘
다 같은 날들이다(실측 행도 그 세션의 M1 거래량과 견주므로 M1 이 있는 날만 쓴다). 분봉 적재 래퍼(``bin/minute-kr-daily.cmd``·
``bin/minute-us.cmd``)가 매물대 다음에 두 원천을 차례로 부른다 — 같은 값은 재관측(쓰지 않음), 입력이 정정됐으면 다음
revision(`merge_session_delta_rows`).

원천(``--source``) → 방법:

* ``lake_m1`` → ``APPROX_BARS``·``M1`` — lake `bars/…/tf=M1/date=<D>` 의 CURRENT 세대(정규장 + 종가 단일가, 분마다 가장
  높은 revision; `build_session_profiles.lake_m1_sessions`). 봉의 극성(TradingView Up/Down Volume: 종가 > 시가 = 매수,
  < = 매도, 같으면 같은 세션 앞 봉 종가와 견줌, 세션 첫 봉이 시가 = 종가면 미분류)으로 거래량에 부호를 단다
  (``stockcore.volume_delta_bars``). 거래량 합이 0 인 종목은 행이 없다(건수만 남긴다).
* ``creon_kr_5m`` → ``APPROX_BARS``·``M5`` (KR) — 크레온 5분봉 보관본(``--creon-db``, 읽기 전용; 봉 시작으로 당긴 정규장 봉,
  `build_session_profiles.creon_symbol_days`). ``source_revision`` = 그 종목의 보관본 표기(상장 종목만·KRX 시간외 종가
  접힘을 적는다). 같은 세션에 M1 이 있으면 M1 이 M5 를 정정하고, 그 반대는 하지 않는다. 메모리: 한 해 보드를 파이썬
  dict 로 쥐지 않는다(매물대 백필 실측 1.2 → 2.1 GB) — 해마다, 버킷 16 개마다 그 버킷의 종목만 계산해 그 파티션 하나를
  커밋하고 버린다.
* ``trade_flow`` → ``MEASURED_FLOW``·``S1`` — 수집기의 초 단위 체결(`trade_flow/market=<M>/tf=S1/date=<D>/bucket=NN` 의
  CURRENT 세대, (종목, 초)마다 가장 높은 revision). 정규장 초만 — KR 현지 [09:00:00, 15:31:00), US [09:30:00, 16:00:00) —
  종목마다 시각순으로 ``stockcore.volume_delta_seconds``. ``side_source`` = 그 초들의 체결 방향 원천 하나(둘 이상이면 그
  종목·세션은 쓰지 않는다), ``bars_volume`` = 같은 세션 lake M1 정규장 봉 거래량 합(M1 이 없는 종목은 쓰지 않는다 — 건수만).
  소켓이 놓친 체결이 있으면 span 이 봉보다 작다: 비율(``(buy+sell+other)/bars_volume``)이 98~102 % 밖이면 DEGRADED
  (:data:`MEASURED_COVERAGE_PPM`, G2-T4 3 — 비율은 행의 두 합으로 읽힌다). ``source_revision`` = 그 종목 버킷의 trade_flow
  세대 + M1 세대 + 일봉 읽기. 종목 표기가 티커 모양이 아니면 (예: KIS 의 ``BRK/B``) 쓰지 않는다 — 번역하지 않는다(건수만).

분봉 합 ↔ 일봉(리드 2026-10-19 ①, `session_daily_check`): lake M1 행(근사 · 실측 둘 다)은 그 세션 정규장 분봉 합을 일봉의
정규장 몫과 견준다 — 같은 기준이면 98 % 바닥, 다른 기준(US)이면 종목 자기 비율, 판정할 수 없으면(일봉 아직 없음 · 장후 분봉
모름 · 기준 미진술 · 이력 부족) HEALTHY 아님. 비율 · 원인은 실행 보고의 ``daily_check`` 칸. 크레온 5분봉 행은 대조하지
않는다(원천 기준 미진술 — 보고에 그 건수, 행은 이미 DEGRADED).

파티션 = 세션 연도 × 종목 버킷(``market=<M>/period=<YYYY>/bucket=<NN>``, 봉과 같은 fnv1a64 버킷 16 개 —
``stockcore.canonical_partition(…, instrument_id=)``): 읽는 쪽은 한 종목을 여러 해 읽는 차트다. 파티션마다
`commit_partition` 으로 커밋한다(dataset ``session_deltas``). available·ingested = 지금(백필은 백필 시점에 알게 된 값).

``--dry-run`` = 커밋이 적용할 Rust 행 규칙으로 판정까지, 쓰지는 않는다. 새 휠(`volume_delta_bars`·`session_deltas` 계약)을
쓰므로 그 휠의 PYTHONPATH 로 돌린다.

종료코드: 0 = 완료 · 1 = 사용법·잠금 · 3 = lake 거부. 판단 권한 0. 예약 작업을 등록하지 않는다.
"""

from __future__ import annotations

import argparse
import json
import re
import sqlite3
import sys
import time
from collections import defaultdict
from collections.abc import Callable, Iterable, Sequence
from datetime import date, datetime
from pathlib import Path
from typing import Any

_OPS = Path(__file__).resolve().parent
if str(_OPS) not in sys.path:
    sys.path.insert(0, str(_OPS))

import ingest_daily  # noqa: E402  (실행 잠금)
import numpy as np  # noqa: E402
import pyarrow as pa  # noqa: E402
import pyarrow.compute as pc  # noqa: E402
import stockcore  # noqa: E402
from build_session_profiles import (  # noqa: E402
    TZ,
    FilesOf,
    creon_symbol_days,
    lake_m1_days,
    lake_m1_sessions,
    read_verified,
    row_quality,
    verified_files,
)
from session_daily_check import daily_check_of, unchecked_report  # noqa: E402
from stockbot_io.jobs._open_commit import commit_partition  # noqa: E402
from stockbot_io.manifest import add_gc_arguments  # noqa: E402

DATASET = "session_deltas"
WRITER_ID = "stockbot_io.session_deltas"
SOURCES = ("lake_m1", "creon_kr_5m", "trade_flow")
APPROX, MEASURED = "APPROX_BARS", "MEASURED_FLOW"
#: 봉·초 버킷 수(`stock_domain::lake::INTRADAY_DEFAULT_BUCKETS`) — trade_flow 파티션을 읽을 때만 쓴다.
FLOW_BUCKETS = 16
#: 정규장 초(현지, [시작, 끝)) — KR 15:30 은 종가 단일가 체결.
REGULAR_SECONDS = {"KR": ((9, 0, 0), (15, 31, 0)), "US": ((9, 30, 0), (16, 0, 0))}
#: `stock_domain::canonical::require_ticker` 의 모양.
TICKER_SHAPE = re.compile(r"^[A-Za-z0-9.\-]+$")
#: lake_m1 백필에서 이만큼 행이 모이면 커밋하고 버린다(메모리 상한).
CHUNK_ROWS = 60_000
EXIT_OK, EXIT_USAGE, EXIT_LAKE = 0, 1, 3


def build_parser() -> argparse.ArgumentParser:
    p = argparse.ArgumentParser(prog="scripts/ops/build_session_deltas.py", description=__doc__,
                                formatter_class=argparse.RawDescriptionHelpFormatter)  # fmt: skip
    p.add_argument("--market", choices=("KR", "US"), required=True)
    p.add_argument("--lake-root", required=True)
    p.add_argument("--state-dir", required=True)
    p.add_argument("--from", dest="start", default=None)
    p.add_argument("--to", dest="end", default=None)
    p.add_argument("--last-sessions", type=int, default=None,
                   help="the latest N lake M1 sessions instead of --from/--to (lake_m1, trade_flow)")  # fmt: skip
    p.add_argument("--source", choices=SOURCES, default="lake_m1")
    p.add_argument("--creon-db", default=None)
    p.add_argument("--only", default=None, help="comma-separated tickers")
    p.add_argument("--dry-run", action="store_true")
    p.add_argument("--env-file", default=None, help=argparse.SUPPRESS)
    add_gc_arguments(p)
    return p


def log(msg: str) -> None:
    print(f"[session_deltas] {msg}", flush=True)


# ── 순수 부분(휠 없이 시험한다) ───────────────────────────────────────────────


def regular_window_ns(market: str, day: str) -> tuple[int, int]:
    """그 세션 정규장 초의 [시작, 끝) — 현지 시각을 ns 로."""
    (h0, m0, s0), (h1, m1, s1) = REGULAR_SECONDS[market]
    d = date.fromisoformat(day)
    tz = TZ[market]

    def at(h: int, m: int, s: int) -> int:
        return int(datetime(d.year, d.month, d.day, h, m, s, tzinfo=tz).timestamp()) * 1_000_000_000

    return at(h0, m0, s0), at(h1, m1, s1)


def flow_seconds(table: pa.Table, window: tuple[int, int]) -> dict[str, dict[str, Any]]:
    """trade_flow 행 → 종목 → 초 열(``ts_ns``·``buy``·``sell``·``other``, 시각순)과 ``side_sources`` 집합.

    (종목, 초)마다 가장 높은 revision 하나, 정규장 창 ``window`` 안의 초만."""
    lo, hi = window
    t = table.filter(pc.and_(pc.greater_equal(table["ts_ns"], lo), pc.less(table["ts_ns"], hi)))
    if t.num_rows == 0:
        return {}
    t = t.sort_by(
        [("instrument_id", "ascending"), ("ts_ns", "ascending"), ("revision", "ascending")]
    )
    inst = t["instrument_id"].to_numpy(zero_copy_only=False)
    ts = t["ts_ns"].to_numpy()
    keep = np.append((inst[1:] != inst[:-1]) | (ts[1:] != ts[:-1]), True)
    t = t.filter(pa.array(keep))
    inst = t["instrument_id"].to_numpy(zero_copy_only=False)
    starts = np.flatnonzero(np.append(True, inst[1:] != inst[:-1]))
    ends = np.append(starts[1:], len(inst))
    cols = {
        "ts_ns": t["ts_ns"].to_numpy(),
        "buy": t["buy_volume"].to_numpy(),
        "sell": t["sell_volume"].to_numpy(),
        "other": t["other_volume"].to_numpy(),
    }
    sides = t["side_source"].to_numpy(zero_copy_only=False)
    out: dict[str, dict[str, Any]] = {}
    for a, b in zip(starts, ends, strict=True):
        out[str(inst[a])] = {
            **{k: v[a:b].tolist() for k, v in cols.items()},
            "side_sources": sorted({str(x) for x in sides[a:b]}),
        }
    return out


def group_by_partition(
    rows: Iterable[dict[str, Any]], partition_of: Callable[[dict[str, Any]], str]
) -> dict[str, list[dict[str, Any]]]:
    """행 → 파티션(연도 × 버킷)별 목록. ``partition_of`` = 행의 파티션(생산은 `canonical_partition`)."""
    out: dict[str, list[dict[str, Any]]] = defaultdict(list)
    for row in rows:
        out[partition_of(row)].append(row)
    return out


def delta_row(*, market: str, ticker: str, day: str, method: str, resolution: str, side_source: str,
              delta: dict[str, Any], bars_volume: int, first_ns: int, last_ns: int, rule: str, source_id: str,
              source_revision: str, quality: str, now: int) -> dict[str, Any]:  # fmt: skip
    """한 행(`session_deltas.v1` 열 그대로). ``delta`` = ``volume_delta_bars``·``volume_delta_seconds`` 의 답."""
    return {
        "delta_id": "",  # set by the merge (market:ticker:session:method:r<revision>)
        "market": market,
        "instrument_id": ticker,
        "id_scheme": "TICKER",
        "session_date": day,
        "method": method,
        "resolution": resolution,
        "side_source": side_source,
        "buy_volume": int(delta["buy"]),
        "sell_volume": int(delta["sell"]),
        "other_volume": int(delta["other"]),
        "path_high": int(delta["path_high"]),
        "path_low": int(delta["path_low"]),
        "units": int(delta["units"]),
        "bars_volume": int(bars_volume),
        "first_unit_ns": int(first_ns),
        "last_unit_ns": int(last_ns),
        "rule": rule,
        "source_id": source_id,
        "source_revision": source_revision,
        "available_at_ns": now,
        "ingested_at_ns": now,
        "quality": quality,
        "revision": 0,
        "supersedes": None,
    }


def approx_row(market: str, ticker: str, day: str, resolution: str, source_id: str, source_revision: str,
               cols: dict[str, Any], delta: dict[str, Any], rule: str, now: int,
               daily_ok: bool = True) -> dict[str, Any] | None:  # fmt: skip
    """봉 근사 한 행. 봉 거래량 합이 0 이면 ``None`` (거래 없는 세션은 행이 없다). ``daily_ok`` = 분봉 합 ↔ 일봉 대조가
    HEALTHY 판정(`session_daily_check`, 리드 2026-10-19 ①) — 아니면 DEGRADED."""
    total = int(delta["buy"]) + int(delta["sell"]) + int(delta["other"])
    if total <= 0:
        return None
    quality = row_quality(cols.get("qualities"), folded=source_id == "creon_kr_5m") if daily_ok else "DEGRADED"
    return delta_row(market=market, ticker=ticker, day=day, method=APPROX, resolution=resolution,
                     side_source="BAR_POLARITY", delta=delta, bars_volume=total, first_ns=cols["ts_ns"][0],
                     last_ns=cols["ts_ns"][-1], rule=rule, source_id=source_id,
                     source_revision=source_revision, quality=quality, now=now)  # fmt: skip


#: The measured seconds must cover the session's minute volume within this band to be HEALTHY (ppm of ``bars_volume``) —
#: the desk chart's own "measured" band (98-102 %, [U], `surface_http/analysis/cvd.rs`). The row keeps both sums
#: (``buy + sell + other`` and ``bars_volume``), so the coverage is the row's own (G2-T4 3).
MEASURED_COVERAGE_PPM = (980_000, 1_020_000)


def measured_coverage_ppm(delta: dict[str, Any], bars_volume: int) -> int | None:
    """The seconds' volume as ppm of the session's minute volume; ``None`` without minutes."""
    if bars_volume <= 0:
        return None
    total = int(delta["buy"]) + int(delta["sell"]) + int(delta["other"])
    return total * 1_000_000 // bars_volume


def measured_row(market: str, ticker: str, day: str, seconds: dict[str, Any], delta: dict[str, Any],
                 bars_volume: int, rule: str, source_revision: str, now: int,
                 bar_qualities: Iterable[str] | None = None, daily_ok: bool = True) -> dict[str, Any]:  # fmt: skip
    """초 실측 한 행 — ``seconds["side_sources"]`` 는 하나여야 한다(호출자가 거른다). 품질 = 비교 기준 M1 봉들의 품질,
    그리고 초가 그 봉들의 거래량을 :data:`MEASURED_COVERAGE_PPM` 안으로 덮지 못하면 DEGRADED(G2-T4 3 — 일부만 덮은 세션이
    HEALTHY 로 서지 않게). 덮음 비율은 행의 두 합(초 합 · ``bars_volume``)으로 그대로 읽힌다. ``daily_ok`` = 그 분봉 합 ↔
    일봉 대조(`session_daily_check`) — 분봉 자체가 빠졌으면 초가 분봉을 다 덮어도 DEGRADED."""
    (side,) = seconds["side_sources"]
    coverage = measured_coverage_ppm(delta, bars_volume)
    covered = coverage is not None and MEASURED_COVERAGE_PPM[0] <= coverage <= MEASURED_COVERAGE_PPM[1]
    quality = row_quality(bar_qualities) if covered and daily_ok else "DEGRADED"
    return delta_row(market=market, ticker=ticker, day=day, method=MEASURED, resolution="S1",
                     side_source=side, delta=delta, bars_volume=bars_volume, first_ns=seconds["ts_ns"][0],
                     last_ns=seconds["ts_ns"][-1], rule=rule, source_id="trade_flow",
                     source_revision=source_revision, quality=quality, now=now)  # fmt: skip


def session_days(lake_root: Path, market: str, start: str | None, end: str | None,
                 last_sessions: int | None) -> list[str] | None:  # fmt: skip
    """처리할 lake M1 세션들 — ``--last-sessions N`` 이면 커밋된 최근 N 세션, 아니면 [start, end] 안. 사용법 오류 = ``None``."""
    if last_sessions is not None:
        if start or end or last_sessions < 1:
            return None
        return lake_m1_days(lake_root, market, "0000-00-00", "9999-99-99")[-last_sessions:]
    if not (start and end):
        return None
    return lake_m1_days(lake_root, market, start, end)


# ── 원천: trade_flow ─────────────────────────────────────────────────────────


FLOW_COLUMNS = [
    "instrument_id",
    "ts_ns",
    "revision",
    "buy_volume",
    "sell_volume",
    "other_volume",
    "side_source",
]


def trade_flow_day(
    lake_root: Path, market: str, day: str, only: set[str] | None, files_of: FilesOf | None = None
) -> tuple[dict[str, dict[str, Any]], dict[str, str]]:
    """그날 trade_flow 버킷들의 CURRENT 세대 → 종목 → 초 열(`flow_seconds`), 그리고 종목 → 그 버킷의 원천 표기. 파일은 lake
    리더가 검증한 것만(G2-T4 3)."""
    files_of = files_of or verified_files
    window = regular_window_ns(market, day)
    seconds: dict[str, dict[str, Any]] = {}
    lineage: dict[str, str] = {}
    folder = lake_root / "trade_flow" / f"market={market}" / "tf=S1" / f"date={day}"
    for bucket in range(FLOW_BUCKETS):
        if not (folder / f"bucket={bucket:02}" / "CURRENT").exists():
            continue
        partition = f"market={market}/tf=S1/date={day}/bucket={bucket:02}"
        got = read_verified(lake_root, "trade_flow", partition, FLOW_COLUMNS, files_of)
        if got is None:
            continue
        t, gen = got
        if only:
            t = t.filter(pc.is_in(t["instrument_id"], value_set=pa.array(sorted(only))))
        source = f"trade_flow/market={market}/tf=S1/date={day}/bucket={bucket:02}@gen-{gen}"
        for ticker, cols in flow_seconds(t, window).items():
            seconds[ticker] = cols
            lineage[ticker] = source
    return seconds, lineage


# ── job ─────────────────────────────────────────────────────────────────────


def partition_of(row: dict[str, Any]) -> str:
    return stockcore.canonical_partition(
        DATASET, row["session_date"], market=row["market"], instrument_id=row["instrument_id"]
    )


def main(argv: Sequence[str] | None = None, *, now_ns: Callable[[], int] = time.time_ns) -> int:
    args = build_parser().parse_args(argv)
    market, lake_root, state_dir = args.market, Path(args.lake_root), Path(args.state_dir)
    only = {s.strip() for s in args.only.split(",") if s.strip()} if args.only else None
    if args.source == "creon_kr_5m":
        if market != "KR" or not args.creon_db:
            log("creon_kr_5m 은 KR 과 --creon-db 가 필요하다")
            return EXIT_USAGE
        if args.last_sessions is not None or not (args.start and args.end):
            log("creon_kr_5m 은 --from 과 --to 로 쓴다(--last-sessions 없이)")
            return EXIT_USAGE
    else:
        days = session_days(lake_root, market, args.start, args.end, args.last_sessions)
        if days is None:
            log("--from 과 --to, 또는 --last-sessions N(≥1, --from/--to 없이) 이 필요하다")
            return EXIT_USAGE
        if not days:
            log(f"lake M1 {market} 에 그 구간의 커밋된 세션이 없다")
            return EXIT_USAGE
        args.start, args.end = days[0], days[-1]
    report: dict[str, Any] = {"market": market, "source": args.source, "from": args.start, "to": args.end,
                              "dry_run": bool(args.dry_run), "rule": stockcore.VOLUME_DELTA_RULE}  # fmt: skip
    skipped: dict[str, int] = defaultdict(int)
    report["skipped"] = skipped
    rule = stockcore.VOLUME_DELTA_RULE
    now = now_ns()
    rows_written = 0

    if args.source == "creon_kr_5m":
        con = sqlite3.connect(f"file:{Path(args.creon_db).as_posix()}?mode=ro", uri=True)
        tickers = creon_tickers(con, only)
        first, last = date.fromisoformat(args.start), date.fromisoformat(args.end)
        for year in range(first.year, last.year + 1):
            a, b = max(first, date(year, 1, 1)), min(last, date(year, 12, 31))
            # One partition (year × bucket) at a time: only its tickers are read, its rows committed, then dropped.
            groups = group_by_partition(
                (
                    {"session_date": a.isoformat(), "market": market, "instrument_id": t}
                    for t in tickers
                ),
                partition_of,
            )
            for _part, members in sorted(groups.items()):
                rows: list[dict[str, Any]] = []
                for ticker, source, days_ in creon_symbol_days(
                    con, a, b, {m["instrument_id"] for m in members}
                ):
                    for day, cols in days_.items():
                        delta = stockcore.volume_delta_bars(
                            cols["open"], cols["close"], cols["volume"]
                        )
                        row = approx_row(
                            market, ticker, day, "M5", "creon_kr_5m", source, cols, delta, rule, now
                        )
                        if row is None:
                            skipped["no_volume"] += 1
                            continue
                        rows.append(row)
                rows_written += len(rows)
                code = commit_all(lake_root, state_dir, market, group_by_partition(rows, partition_of), args,
                                  now_ns, report)  # fmt: skip
                if code != EXIT_OK:
                    return finish(state_dir, market, report, code, rows_written)
                report["daily_check"] = unchecked_report(rows_written)
        return finish(state_dir, market, report, EXIT_OK, rows_written)

    by_partition: dict[str, list[dict[str, Any]]] = defaultdict(list)
    pending = 0
    # Σ minutes ↔ the daily bar (lead 2026-10-19 ①, `session_daily_check`): a session short of its daily bar is DEGRADED.
    check = daily_check_of(lake_root, market, days, lake_m1_days(lake_root, market, "0000-01-01", days[-1]), now)
    for day in days:
        lake, m1_lineage = lake_m1_sessions(lake_root, market, day, only)
        if lake:
            m1_lineage = f"{m1_lineage} + {check.lineage(day)}"
        if args.source == "lake_m1":
            for ticker, cols in lake.items():
                delta = stockcore.volume_delta_bars(cols["open"], cols["close"], cols["volume"])
                total = int(delta["buy"]) + int(delta["sell"]) + int(delta["other"])
                daily_ok = total <= 0 or check.verdict(day, ticker, total).healthy
                row = approx_row(
                    market, ticker, day, "M1", "lake_m1", m1_lineage, cols, delta, rule, now, daily_ok
                )
                if row is None:
                    skipped["no_volume"] += 1
                    continue
                by_partition[partition_of(row)].append(row)
                pending += 1
        else:
            seconds, flow_lineage = trade_flow_day(lake_root, market, day, only)
            if not seconds:
                skipped["days_without_trade_flow"] += 1
                log(f"{day}: trade_flow 정규장 초가 없다")
            for ticker, cols in seconds.items():
                if not TICKER_SHAPE.match(ticker):
                    skipped["not_a_ticker"] += 1
                    continue
                if len(cols["side_sources"]) != 1:
                    skipped["mixed_side_source"] += 1
                    log(f"{day} {ticker}: side_source 가 섞였다 {cols['side_sources']} — 건너뜀")
                    continue
                bars = lake.get(ticker)
                bars_volume = sum(bars["volume"]) if bars else 0
                if bars_volume <= 0:
                    skipped["no_m1_bars"] += 1
                    continue
                delta = stockcore.volume_delta_seconds(cols["buy"], cols["sell"], cols["other"])
                lineage = f"{flow_lineage[ticker]} + {m1_lineage}"
                row = measured_row(
                    market, ticker, day, cols, delta, bars_volume, rule, lineage, now,
                    bar_qualities=bars.get("qualities") if bars else None,
                    daily_ok=check.verdict(day, ticker, bars_volume).healthy,
                )
                by_partition[partition_of(row)].append(row)
                pending += 1
        if pending >= CHUNK_ROWS:
            rows_written += pending
            code = commit_all(lake_root, state_dir, market, by_partition, args, now_ns, report)
            by_partition.clear()
            pending = 0
            if code != EXIT_OK:
                report["daily_check"] = check.report()
                return finish(state_dir, market, report, code, rows_written)
    rows_written += pending
    report["daily_check"] = check.report()
    code = commit_all(lake_root, state_dir, market, by_partition, args, now_ns, report)
    return finish(state_dir, market, report, code, rows_written)


def creon_tickers(con: sqlite3.Connection, only: set[str] | None) -> list[str]:
    """보관본의 5분봉 종목(`creon_symbol_days` 와 같은 표기: ``A`` 를 뗀 6 자리)."""
    out = []
    for (symbol,) in con.execute("select symbol from coverage where timeframe='5m'"):
        ticker = symbol[1:] if symbol.startswith("A") else symbol
        if len(ticker) == 6 and (not only or ticker in only):
            out.append(ticker)
    return sorted(set(out))


def commit_all(lake_root: Path, state_dir: Path, market: str, by_partition: dict[str, list[dict[str, Any]]],
               args: Any, now_ns: Callable[[], int], report: dict[str, Any]) -> int:  # fmt: skip
    commits = report.setdefault("partitions", [])
    try:
        with ingest_daily._run_lock(
            state_dir / f"session_deltas.{market}.lock", lambda: now_ns() / 1e9
        ):
            for part, rows in sorted(by_partition.items()):
                try:
                    outcome = commit_partition(lake_root, DATASET, part, rows, writer_id=WRITER_ID,
                                               dry_run=bool(args.dry_run), gc_args=args, now_ns=now_ns,
                                               label="session_deltas")  # fmt: skip
                except (RuntimeError, ValueError, OSError) as exc:
                    commits.append({"partition": part, "rows": len(rows), "error": str(exc)})
                    log(f"{part}: 거부 — {exc}")
                    return EXIT_LAKE
                commits.append({"partition": part, "rows": len(rows), "added": len(outcome.added),
                                "generation": outcome.generation, "notes": outcome.notes})  # fmt: skip
                log(
                    f"{part}: rows {len(rows)} added {len(outcome.added)} generation {outcome.generation} {outcome.notes}"
                )
    except RuntimeError as exc:  # 잠금
        log(str(exc))
        return EXIT_USAGE
    return EXIT_OK


def finish(state_dir: Path, market: str, report: dict[str, Any], code: int, rows: int) -> int:
    report["rows"] = rows
    report["skipped"] = dict(report.get("skipped", {}))
    report["exit"] = code
    if report["skipped"]:
        log(f"건너뜀 {report['skipped']}")
    folder = state_dir / "logs" / "session_deltas"
    folder.mkdir(parents=True, exist_ok=True)
    stamp = datetime.now().strftime("%Y%m%dT%H%M%S")
    path = (
        folder
        / f"{market}-{report['source']}-{stamp}{'-dry' if report.get('dry_run') else ''}.json"
    )
    path.write_text(json.dumps(report, ensure_ascii=False, indent=1), encoding="utf-8")
    log(f"report {path} exit={code}")
    return code


if __name__ == "__main__":
    sys.exit(main())
