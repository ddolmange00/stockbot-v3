#!/usr/bin/env python3
"""세션 매물대(`volume_profiles.v1`) 생산 — 정규장 봉에서 종목·세션마다 한 행 (STR-32 §1-1 E2, WP4a).

    C:/stock/venv-dev/Scripts/python.exe scripts/ops/build_session_profiles.py --market KR \\
        --lake-root data/lake/canonical --state-dir data/state --from 2026-08-20 --to 2026-10-12 \\
        [--source lake_m1|creon_kr_5m] [--creon-db C:/Users/ddolm/orca/data/bars/kr.sqlite3] \\
        [--only 005930,000660] [--compare] [--dry-run] [gc 인자]

왜: 레벨 엔진의 매물대 창(마지막 주요 스윙 이후·셋업 베이스·60세션)은 세션 매물대의 합이다. 원봉을 매번 다시 읽지 않고
세션마다 한 번 쌓아 둔다(46 승인 2026-10-13: 모양 (C) = 종목·세션 한 행, `volumes` = List<Int64>, 월 파티션).

원천(``--source``):

* ``lake_m1`` — lake `bars/…/tf=M1/date=<D>` 의 CURRENT 세대(정규장 + 종가 단일가, 분마다 가장 높은 revision).
  `bars_ext`(장후)는 넣지 않는다 — 정민님 결정 2026-10-12 15:1x: 커널 거래량은 정규장만.
* ``creon_kr_5m`` — 크레온 5분봉 보관본(``--creon-db``, 읽기 전용; 2021-07-22~2026-09-01, 원주가·원 정규장 거래량 —
  af 실측 2026-10-12: 종가 100 % KRX 일치). 봉 끝 라벨이라 5분을 당겨 봉 시작으로 둔다. 상장 종목만 있다(상폐 없음 =
  생존 편향) — `source_revision` 에 적는다.

같은 세션에 두 원천이 있으면 M1 이 M5 를 정정하고, 그 반대는 하지 않는다(`merge_volume_profile_rows`).

계산은 Rust 다(`stockcore.volume_profile_session` = `stock_data::structure::volume_profile::session_profile`):
격자 = 그 세션 고가의 호가단위, 봉 거래량을 그 봉의 [저가, 고가] 칸에 정수로 고르게 나눈다.

``--compare`` (KR, 겹침 구간): 같은 종목·세션을 두 원천으로 만들어 합격 조건을 잰다(46 승인) — 총 거래량 ±0.5 %,
POC 같은 칸 ±1, 가치 영역(VA) 겹침 ≥ 90 % (칸 구간의 교집합/합집합). 커밋하지 않는다.

``--dry-run`` = 커밋이 적용할 Rust 행 규칙으로 판정까지(`commit_partition` → `stockcore.lake_validate_rows`),
쓰지는 않는다. 새 휠(`volume_profile_session`·`volume_profiles` 계약)을 쓰므로 그 휠의 PYTHONPATH 로 돌린다.

종료코드: 0 = 완료 · 1 = 사용법·잠금 · 3 = lake 거부 · 5 = 비교 합격 조건 미달. 판단 권한 0. 예약 작업을 등록하지 않는다.
"""

from __future__ import annotations

import argparse
import json
import sqlite3
import sys
import time
from collections import defaultdict
from collections.abc import Callable, Sequence
from datetime import date, datetime, timedelta
from pathlib import Path
from typing import Any
from zoneinfo import ZoneInfo

_OPS = Path(__file__).resolve().parent
if str(_OPS) not in sys.path:
    sys.path.insert(0, str(_OPS))

import ingest_daily  # noqa: E402  (실행 잠금)
import numpy as np  # noqa: E402
import pyarrow as pa  # noqa: E402
import pyarrow.compute as pc  # noqa: E402
import pyarrow.parquet as pq  # noqa: E402
import stockcore  # noqa: E402
from stockbot_io.jobs._open_commit import commit_partition  # noqa: E402
from stockbot_io.manifest import add_gc_arguments  # noqa: E402

DATASET = "volume_profiles"
WRITER_ID = "stockbot_io.session_profiles"
TZ = {"KR": ZoneInfo("Asia/Seoul"), "US": ZoneInfo("America/New_York")}
SOURCES = ("lake_m1", "creon_kr_5m")
#: 크레온 5분봉 보관본의 봉 끝 라벨 → 봉 시작.
CREON_BAR_S = 300
#: KR 정규장(봉 시작 기준): 09:00 ≤ 시작 ≤ 15:30 (15:30 = 종가 단일가 봉).
KR_OPEN = (9, 0)
KR_LAST_START = (15, 30)
#: 합격 조건(46 승인 2026-10-13).
TOTAL_TOL = 0.005
POC_TOL_BINS = 1
VA_OVERLAP_MIN = 0.90
EXIT_OK, EXIT_USAGE, EXIT_LAKE, EXIT_COMPARE = 0, 1, 3, 5


def build_parser() -> argparse.ArgumentParser:
    p = argparse.ArgumentParser(prog="scripts/ops/build_session_profiles.py", description=__doc__,
                                formatter_class=argparse.RawDescriptionHelpFormatter)  # fmt: skip
    p.add_argument("--market", choices=("KR", "US"), required=True)
    p.add_argument("--lake-root", required=True)
    p.add_argument("--state-dir", required=True)
    p.add_argument("--from", dest="start", required=True)
    p.add_argument("--to", dest="end", required=True)
    p.add_argument("--source", choices=SOURCES, default="lake_m1")
    p.add_argument("--creon-db", default=None)
    p.add_argument("--only", default=None, help="comma-separated tickers")
    p.add_argument("--compare", action="store_true")
    p.add_argument("--dry-run", action="store_true")
    p.add_argument("--env-file", default=None, help=argparse.SUPPRESS)
    add_gc_arguments(p)
    return p


def log(msg: str) -> None:
    print(f"[session_profiles] {msg}", flush=True)


# ── 원천: lake M1 ─────────────────────────────────────────────────────────────


def lake_m1_days(lake_root: Path, market: str, start: str, end: str) -> list[str]:
    folder = lake_root / "bars" / f"market={market}" / "tf=M1"
    if not folder.exists():
        return []
    days = sorted(
        p.name[5:]
        for p in folder.iterdir()
        if p.name.startswith("date=") and (p / "CURRENT").exists()
    )
    return [d for d in days if start <= d <= end]


def lake_m1_sessions(
    lake_root: Path, market: str, day: str, only: set[str] | None
) -> tuple[dict[str, dict[str, Any]], str]:
    """그날 종목 → 봉 열(ts·OHLC·volume·scale), 그리고 원천 표기(세대 포함)."""
    part = lake_root / "bars" / f"market={market}" / "tf=M1" / f"date={day}"
    gen = (part / "CURRENT").read_text().strip()
    cols = [
        "instrument_id",
        "ts_ns",
        "revision",
        "open",
        "high",
        "low",
        "close",
        "volume",
        "price_scale",
    ]
    t = pq.read_table(part / f"gen-{gen}", columns=cols)
    if only:
        t = t.filter(pc.is_in(t["instrument_id"], value_set=pa.array(sorted(only))))
    if t.num_rows == 0:
        return {}, f"bars/market={market}/tf=M1/date={day}@gen-{gen}"
    # the highest revision of each minute: sort, keep the last of each (instrument, ts)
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
    arrays = {c: t[c].to_numpy() for c in cols[1:]}
    out: dict[str, dict[str, Any]] = {}
    for a, b in zip(starts, ends, strict=True):
        scale = set(arrays["price_scale"][a:b].tolist())
        if len(scale) != 1:
            log(f"{day} {inst[a]}: price_scale 가 섞였다 {sorted(scale)} — 건너뜀")
            continue
        out[str(inst[a])] = {
            "ts_ns": arrays["ts_ns"][a:b].tolist(),
            "open": arrays["open"][a:b].tolist(),
            "high": arrays["high"][a:b].tolist(),
            "low": arrays["low"][a:b].tolist(),
            "close": arrays["close"][a:b].tolist(),
            "volume": arrays["volume"][a:b].tolist(),
            "scale": scale.pop(),
        }
    return out, f"bars/market={market}/tf=M1/date={day}@gen-{gen}"


# ── 원천: 크레온 5분봉 ──────────────────────────────────────────────────────────


def creon_sessions(
    con: sqlite3.Connection, first: date, last: date, only: set[str] | None
) -> tuple[dict[str, dict[str, dict[str, Any]]], dict[str, str]]:
    """세션(ISO) → 종목 → 봉 열, 그리고 종목 → 원천 표기. 정규장 시작 09:00~15:30 봉만."""
    tz = TZ["KR"]
    lo = int(datetime(first.year, first.month, first.day, tzinfo=tz).timestamp())
    hi = int(datetime(last.year, last.month, last.day, tzinfo=tz).timestamp()) + 86_400
    symbols = [
        r[0] for r in con.execute("select symbol, fetched_at from coverage where timeframe='5m'")
    ]
    fetched = dict(
        con.execute("select symbol, fetched_at from coverage where timeframe='5m'").fetchall()
    )
    out: dict[str, dict[str, dict[str, Any]]] = defaultdict(dict)
    lineage: dict[str, str] = {}
    for symbol in symbols:
        ticker = symbol[1:] if symbol.startswith("A") else symbol
        if len(ticker) != 6 or (only and ticker not in only):
            continue
        rows = con.execute(
            "select ts, open, high, low, close, volume from bars where symbol=? and timeframe='5m' and ts>? and ts<=? order by ts",
            (symbol, lo, hi),
        ).fetchall()
        if not rows:
            continue
        lineage[ticker] = f"creon:kr.sqlite3:5m:{symbol}:fetched={fetched.get(symbol)}:listed-only"
        for end_s, o, h, low, c, v in rows:
            start = datetime.fromtimestamp(end_s - CREON_BAR_S, tz)
            if not (KR_OPEN <= (start.hour, start.minute) <= KR_LAST_START):
                continue
            day = start.date().isoformat()
            cols = out[day].setdefault(
                ticker,
                {
                    "ts_ns": [],
                    "open": [],
                    "high": [],
                    "low": [],
                    "close": [],
                    "volume": [],
                    "scale": 0,
                },
            )
            cols["ts_ns"].append((end_s - CREON_BAR_S) * 1_000_000_000)
            for key, value in (("open", o), ("high", h), ("low", low), ("close", c), ("volume", v)):
                cols[key].append(int(value))
    return out, lineage


# ── 행 ──────────────────────────────────────────────────────────────────────


def profile_of(market: str, bar_source: str, cols: dict[str, Any]) -> dict[str, Any] | None:
    return stockcore.volume_profile_session(
        market, bar_source, cols["ts_ns"], cols["open"], cols["high"], cols["low"], cols["close"],
        cols["volume"], int(cols["scale"]),
    )  # fmt: skip


def row_of(market: str, ticker: str, day: str, bar_source: str, source_id: str, source_revision: str,
           prof: dict[str, Any], now: int) -> dict[str, Any]:  # fmt: skip
    return {
        "profile_id": "",  # set by the merge (market:ticker:session:r<revision>)
        "market": market,
        "instrument_id": ticker,
        "id_scheme": "TICKER",
        "session_date": day,
        "bar_source": bar_source,
        "price_scale": int(prof["price_scale"]),
        "bin_width": int(prof["bin_width"]),
        "first_bin": int(prof["first_bin"]),
        "volumes": [int(v) for v in prof["volumes"]],
        "total_volume": int(prof["total_volume"]),
        "session_bars": int(prof["session_bars"]),
        "first_bar_ns": int(prof["first_bar_ns"]),
        "last_bar_ns": int(prof["last_bar_ns"]),
        "source_id": source_id,
        "source_revision": source_revision,
        "available_at_ns": now,
        "ingested_at_ns": now,
        "quality": "HEALTHY",
        "revision": 0,
        "supersedes": None,
    }


def compare_one(a: dict[str, Any], b: dict[str, Any]) -> dict[str, Any]:
    """두 원천 매물대의 합격 조건(모듈 문서)."""
    total = abs(a["total_volume"] - b["total_volume"]) / max(b["total_volume"], 1)
    same_grid = a["bin_width"] == b["bin_width"]
    poc = abs(a["poc_bin"] - b["poc_bin"]) if same_grid else None
    lo, hi = max(a["val_bin"], b["val_bin"]), min(a["vah_bin"], b["vah_bin"])
    union = max(a["vah_bin"], b["vah_bin"]) - min(a["val_bin"], b["val_bin"]) + 1
    overlap = (max(0, hi - lo + 1) / union) if same_grid else None
    ok = same_grid and total <= TOTAL_TOL and poc <= POC_TOL_BINS and overlap >= VA_OVERLAP_MIN
    return {"total_diff": round(total, 5), "same_grid": same_grid, "poc_diff_bins": poc,
            "va_overlap": None if overlap is None else round(overlap, 4), "ok": bool(ok)}  # fmt: skip


def main(argv: Sequence[str] | None = None, *, now_ns: Callable[[], int] = time.time_ns) -> int:
    args = build_parser().parse_args(argv)
    market, lake_root, state_dir = args.market, Path(args.lake_root), Path(args.state_dir)
    only = {s.strip() for s in args.only.split(",") if s.strip()} if args.only else None
    if (args.source == "creon_kr_5m" or args.compare) and (market != "KR" or not args.creon_db):
        log("creon_kr_5m 과 --compare 는 KR 과 --creon-db 가 필요하다")
        return EXIT_USAGE
    report: dict[str, Any] = {"market": market, "source": args.source, "from": args.start, "to": args.end,
                              "dry_run": bool(args.dry_run), "compare": bool(args.compare)}  # fmt: skip
    con = (
        sqlite3.connect(f"file:{Path(args.creon_db).as_posix()}?mode=ro", uri=True)
        if args.creon_db
        else None
    )

    if args.compare:
        days = lake_m1_days(lake_root, market, args.start, args.end)
        first, last = date.fromisoformat(days[0]), date.fromisoformat(days[-1])
        creon, _ = creon_sessions(con, first, last, only)
        results, fails = [], []
        for day in days:
            lake, _ = lake_m1_sessions(lake_root, market, day, only)
            for ticker in sorted(set(lake) & set(creon.get(day, {}))):
                a = profile_of(market, "M1", lake[ticker])
                b = profile_of(market, "M5", creon[day][ticker])
                if a is None or b is None:
                    continue
                verdict = compare_one(a, b)
                results.append(verdict)
                if not verdict["ok"] and len(fails) < 50:
                    fails.append({"day": day, "ticker": ticker, **verdict})
        passed = sum(r["ok"] for r in results)
        report["compare_result"] = {"pairs": len(results), "passed": passed,
                                    "share": round(passed / len(results), 4) if results else None, "first_fails": fails}  # fmt: skip
        log(f"compare: {passed}/{len(results)} instrument-days pass")
        return finish(
            state_dir,
            market,
            report,
            EXIT_OK if results and passed == len(results) else EXIT_COMPARE,
        )

    # build rows per month partition
    now = now_ns()
    by_partition: dict[str, list[dict[str, Any]]] = defaultdict(list)
    sessions = 0
    if args.source == "lake_m1":
        for day in lake_m1_days(lake_root, market, args.start, args.end):
            lake, lineage = lake_m1_sessions(lake_root, market, day, only)
            for ticker, cols in lake.items():
                prof = profile_of(market, "M1", cols)
                if prof is None:
                    continue
                part = stockcore.canonical_partition(DATASET, day, market=market)
                by_partition[part].append(
                    row_of(market, ticker, day, "M1", "lake_m1", lineage, prof, now)
                )
                sessions += 1
    else:
        first, last = date.fromisoformat(args.start), date.fromisoformat(args.end)
        month = date(first.year, first.month, 1)
        while month <= last:
            nxt = (month.replace(day=28) + timedelta(days=4)).replace(day=1)
            a, b = max(first, month), min(last, nxt - timedelta(days=1))
            creon, lineage = creon_sessions(con, a, b, only)
            for day, tickers in creon.items():
                for ticker, cols in tickers.items():
                    prof = profile_of(market, "M5", cols)
                    if prof is None:
                        continue
                    part = stockcore.canonical_partition(DATASET, day, market=market)
                    by_partition[part].append(
                        row_of(market, ticker, day, "M5", "creon_kr_5m", lineage[ticker], prof, now)
                    )
                    sessions += 1
            code = commit_all(lake_root, state_dir, market, by_partition, args, now_ns, report)
            by_partition.clear()
            if code != EXIT_OK:
                return finish(state_dir, market, report, code)
            month = nxt
        report["sessions"] = sessions
        return finish(state_dir, market, report, EXIT_OK)
    report["sessions"] = sessions
    code = commit_all(lake_root, state_dir, market, by_partition, args, now_ns, report)
    return finish(state_dir, market, report, code)


def commit_all(lake_root: Path, state_dir: Path, market: str, by_partition: dict[str, list[dict[str, Any]]],
               args: Any, now_ns: Callable[[], int], report: dict[str, Any]) -> int:  # fmt: skip
    commits = report.setdefault("partitions", [])
    try:
        with ingest_daily._run_lock(
            state_dir / f"session_profiles.{market}.lock", lambda: now_ns() / 1e9
        ):
            for part, rows in sorted(by_partition.items()):
                try:
                    outcome = commit_partition(lake_root, DATASET, part, rows, writer_id=WRITER_ID,
                                               dry_run=bool(args.dry_run), gc_args=args, now_ns=now_ns,
                                               label="session_profiles")  # fmt: skip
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


def finish(state_dir: Path, market: str, report: dict[str, Any], code: int) -> int:
    report["exit"] = code
    folder = state_dir / "logs" / "session_profiles"
    folder.mkdir(parents=True, exist_ok=True)
    stamp = datetime.now().strftime("%Y%m%dT%H%M%S")
    path = folder / f"{market}-{stamp}{'-dry' if report.get('dry_run') else ''}.json"
    path.write_text(json.dumps(report, ensure_ascii=False, indent=1), encoding="utf-8")
    log(f"report {path} exit={code}")
    return code


if __name__ == "__main__":
    sys.exit(main())
