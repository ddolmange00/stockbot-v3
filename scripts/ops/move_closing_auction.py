#!/usr/bin/env python3
"""SB-43b — KR closing-auction prints that KIS labelled 15:32, moved from `bars_ext` to the 15:30 regular bar.

    C:/stock/venv-dev/Scripts/python.exe scripts/ops/move_closing_auction.py \\
        --lake-root data/lake/canonical --state-dir data/state \\
        [--from 2026-08-20] [--to 2026-10-12] [--raw-ref-db C:/Users/ddolm/orca/data/bars/kr.sqlite3] \\
        [--dry-run --scratch-root DIR]

Why (2026-10-13, af): KIS ``FHKST03010230`` returns some names' KRX closing-auction print labelled ``153200``
instead of ``153000`` (Creon's 15:30 bar has the same close and volume). `minute_session` filed it as after-market,
so on days fetched after 20:00 it sits in `bars_ext` at 15:32 and the regular session has no closing auction.
Lake check 2026-10-13: 196 such rows over 33 days, all at exactly 15:32, never beside a 15:30 row of the same
instrument-day. The backfill parser now moves the label at fetch (`kis_minute.closing_auction_relabel`); this job
moves what was committed before.

Per instrument-day, for each latest-revision `bars_ext` row of ``kis_domestic_minute_history`` starting within 10
minutes after the 15:30 close (KRX has no other print there):

1. **Regular bar.** When `bars` has no 15:30 row of the instrument-day, a new one with the row's values at 15:30
   (``pit_available_at_ns`` = now; lineage ``auction-relabel:M1:<day>:<instrument>:<label>``). It must close at the
   daily close (Creon ``krx_daily`` for the days it holds, else the lake `D1` row — ``krx_openapi`` or, on days it
   lacks, the other daily source of the same day); otherwise the instrument-day is reported and left alone. A name
   on another price basis (SB-43) disagrees here and is left for `repair_minute_basis.py`, which runs first. When `bars` already has the 15:30 row (a later re-backfill), only
   step 2 runs.
2. **After-market row.** The lake keeps every committed row, so the 15:32 row cannot go; it gets ``revision + 1``
   with ``volume = 0`` and ``turnover = 0`` — no after-market trade happened in that minute — and the lineage marker
   ``auction-moved:M1:<day>:<instrument>:<label>``. Extended and full-day volumes then count the auction once.

Commits go through `ingest_bars.snapshot_for_commit` + `stockcore.lake_commit_bars` (CAS), regular before extended.
``--dry-run`` needs ``--scratch-root``: the touched partitions are copied there and the same commits run against the
copy; then the copy is read back (each moved instrument-day: one 15:30 regular bar at the raw close, the 15:32 row at
volume 0, ``stockcore.bars_minute_volume`` full day = regular + after with the auction once). A second run finds
nothing to do (rows already at volume 0 are skipped).

Exit codes: 0 = done (or nothing to do) · 1 = usage · 3 = lake refused · 5 = a check failed.
Report = ``<state-dir>/logs/move_closing_auction/KR-<utc>[-dry].json``. No scheduling, no keys, no network.
"""

from __future__ import annotations

import argparse
import json
import sqlite3
import sys
import time
from collections import defaultdict
from datetime import UTC, datetime, timedelta
from pathlib import Path
from typing import Any

_OPS = Path(__file__).resolve().parent
if str(_OPS) not in sys.path:
    sys.path.insert(0, str(_OPS))

import pyarrow.parquet as pq  # noqa: E402
import repair_minute_basis as basis  # noqa: E402  (same folder: lake reads, raw references, scratch copy)
import stockcore  # noqa: E402
from stockbot_io.jobs import ingest_bars  # noqa: E402

MARKET = basis.MARKET
TIMEFRAME = basis.TIMEFRAME
TZ = basis.TZ
SOURCE = basis.SOURCE
WRITER_ID = "stockbot_io.closing_auction_move"
RELABEL_MARKER = "auction-relabel"
MOVED_MARKER = "auction-moved"
CLOSE = "153000"
WINDOW = timedelta(minutes=10)
EXIT_OK, EXIT_USAGE, EXIT_LAKE, EXIT_CHECK = 0, 1, 3, 5


def build_parser() -> argparse.ArgumentParser:
    p = argparse.ArgumentParser(
        description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter
    )
    p.add_argument("--lake-root", required=True)
    p.add_argument("--state-dir", required=True)
    p.add_argument("--from", dest="start", default="2026-08-20")
    p.add_argument("--to", dest="end", default=None)
    p.add_argument(
        "--raw-ref-db", default=None, help="Creon sqlite holding krx_daily (raw), opened read only"
    )
    p.add_argument("--dry-run", action="store_true")
    p.add_argument("--scratch-root", default=None)
    p.add_argument("--env-file", default=None, help=argparse.SUPPRESS)
    return p


def log(msg: str) -> None:
    print(f"[move_closing_auction] {msg}", flush=True)


def ns_at(day: str, hhmmss: str) -> int:
    local = datetime.strptime(f"{day} {hhmmss}", "%Y-%m-%d %H%M%S").replace(tzinfo=TZ)
    return int(local.timestamp()) * 1_000_000_000


def ext_days(lake_root: Path, start: str, end: str | None) -> list[str]:
    folder = lake_root / ingest_bars.EXT_DATASET / f"market={MARKET}" / f"tf={TIMEFRAME}"
    if not folder.exists():
        return []
    days = sorted(
        p.name[5:]
        for p in folder.iterdir()
        if p.name.startswith("date=") and (p / "CURRENT").exists()
    )
    return [d for d in days if d >= start and (end is None or d <= end)]


def late_rows(root: Path, day: str) -> dict[str, dict[str, Any]]:
    """instrument → its latest-revision `bars_ext` row in (close, close + WINDOW) from the minute history."""
    folder = basis._generation_dir(
        root, ingest_bars.EXT_DATASET, ingest_bars.bars_ext_partition(MARKET, TIMEFRAME, day)
    )
    if folder is None:
        return {}
    lo, hi = ns_at(day, CLOSE), ns_at(day, CLOSE) + int(WINDOW.total_seconds()) * 1_000_000_000
    t = pq.read_table(folder, filters=[("ts_ns", ">", lo), ("ts_ns", "<", hi)])
    latest: dict[tuple[str, int], dict[str, Any]] = {}
    for r in t.to_pylist():
        key = (r["instrument_id"], r["ts_ns"])
        if key not in latest or r["revision"] > latest[key]["revision"]:
            latest[key] = r
    out: dict[str, dict[str, Any]] = {}
    for (inst, _), r in sorted(latest.items()):
        if (
            r["source_id"] == SOURCE and inst not in out
        ):  # the first row in the window is the auction
            out[inst] = r
    return out


def regular_close_rows(root: Path, day: str) -> dict[str, dict[str, Any]]:
    """instrument → its latest-revision `bars` row at the close."""
    folder = basis._generation_dir(
        root, ingest_bars.DATASET, ingest_bars.bars_partition(MARKET, TIMEFRAME, day)
    )
    if folder is None:
        return {}
    t = pq.read_table(folder, filters=[("ts_ns", "=", ns_at(day, CLOSE))])
    out: dict[str, dict[str, Any]] = {}
    for r in t.to_pylist():
        if r["instrument_id"] not in out or r["revision"] > out[r["instrument_id"]]["revision"]:
            out[r["instrument_id"]] = r
    return out


def main(argv: list[str] | None = None) -> int:
    args = build_parser().parse_args(argv)
    if args.dry_run and not args.scratch_root:
        log("--dry-run needs --scratch-root (the dry run commits into a copy)")
        return EXIT_USAGE
    lake_root = Path(args.lake_root)
    state_dir = Path(args.state_dir)
    con = (
        sqlite3.connect(f"file:{Path(args.raw_ref_db).as_posix()}?mode=ro", uri=True)
        if args.raw_ref_db
        else None
    )
    report: dict[str, Any] = {
        "started_at_ns": time.time_ns(),
        "dry_run": args.dry_run,
        "lake_root": str(lake_root),
    }
    days = ext_days(lake_root, args.start, args.end)
    d1 = basis.lake_d1(lake_root, days) if days else {}
    now = time.time_ns()

    regular_new: dict[str, list[dict[str, Any]]] = defaultdict(list)
    ext_new: dict[str, list[dict[str, Any]]] = defaultdict(list)
    markers_regular: dict[str, list[str]] = defaultdict(list)
    markers_ext: dict[str, list[str]] = defaultdict(list)
    moved: list[dict[str, Any]] = []
    skipped: list[str] = []
    for day in days:
        late = late_rows(lake_root, day)
        if not late:
            continue
        have_close = regular_close_rows(lake_root, day)
        for inst, row in sorted(late.items()):
            if row["volume"] == 0:
                continue  # already moved
            label = datetime.fromtimestamp(row["ts_ns"] / 1e9, TZ).strftime("%H%M%S")
            raw = basis.creon_raw(con, inst, day)
            ref_source = "creon_krx_daily" if raw else None
            sec = d1.get((inst, day))
            if raw is None and sec:
                # krx_openapi is raw; another lake D1 source is the secondary reference (same day, same close)
                raw, ref_source = sec[0], sec[1]
            close = row["close"] / 10 ** row["price_scale"]
            if inst not in have_close:
                if raw is None:
                    skipped.append(f"{inst} {day} {label}: no daily close to check against")
                    continue
                if close != raw[0]:
                    skipped.append(
                        f"{inst} {day} {label}: close {close} ≠ daily close {raw[0]} ({ref_source})"
                    )
                    continue
                regular_new[day].append(
                    dict(row, ts_ns=ns_at(day, CLOSE), pit_available_at_ns=now, revision=0)
                )
                markers_regular[day].append(f"{RELABEL_MARKER}:{TIMEFRAME}:{day}:{inst}:{label}")
            ext_new[day].append(
                dict(row, volume=0, turnover=0, pit_available_at_ns=now, revision=0)
            )
            markers_ext[day].append(f"{MOVED_MARKER}:{TIMEFRAME}:{day}:{inst}:{label}")
            moved.append({"day": day, "instrument": inst, "label": label, "volume": row["volume"],
                          "close": close, "regular_written": inst not in have_close})  # fmt: skip
    report["moved"] = moved
    report["skipped"] = skipped
    log(
        f"days {len(days)} · to move {len(moved)} ({sum(m['regular_written'] for m in moved)} new 15:30 bars) · skipped {len(skipped)}"
    )
    for s in skipped[:10]:
        log(f"  skipped: {s}")
    if not moved:
        return finish(state_dir, report, EXIT_OK)

    target = Path(args.scratch_root) if args.dry_run else lake_root
    results = []
    for day in sorted(set(regular_new) | set(ext_new)):
        for extended, rows, markers in (
            (False, regular_new[day], markers_regular[day]),
            (True, ext_new[day], markers_ext[day]),
        ):
            if not rows:
                continue
            dataset = ingest_bars.EXT_DATASET if extended else ingest_bars.DATASET
            partition = (
                ingest_bars.bars_ext_partition if extended else ingest_bars.bars_partition
            )(MARKET, TIMEFRAME, day)
            if args.dry_run:
                basis.copy_partition(lake_root, target, dataset, partition)
            try:
                current = basis.current_generation(target, dataset, partition)
                snapshot = ingest_bars.snapshot_for_commit(
                    target, MARKET, TIMEFRAME, day, rows,
                    [f"{ingest_bars.ID_SCHEME_MARKER_PREFIX}{ingest_bars.ID_SCHEME_RAW}"], current,
                    id_scheme=ingest_bars.ID_SCHEME_RAW, extra_markers=markers, extended=extended,
                )  # fmt: skip
                if snapshot.expected_prev is None:
                    results.append(
                        {"day": day, "extended": extended, "committed": False, "why": "nothing new"}
                    )
                    continue
                summary = stockcore.lake_commit_bars(
                    str(target), MARKET, TIMEFRAME, day, snapshot.rows, writer_id=WRITER_ID,
                    source_revisions=snapshot.source_revisions, expected_prev=snapshot.expected_prev, extended=extended,
                )  # fmt: skip
            except (ValueError, RuntimeError) as exc:
                results.append(
                    {"day": day, "extended": extended, "committed": False, "error": str(exc)}
                )
                report["commits"] = results
                log(f"{day} ext={extended}: commit refused: {exc}")
                return finish(state_dir, report, EXIT_LAKE)
            results.append({"day": day, "extended": extended, "committed": True, "prev": current,
                            "generation": int(summary["generation"]), "revised": len(snapshot.revised)})  # fmt: skip
            log(
                f"{day} ext={extended}: generation {current} -> {summary['generation']}, rows {len(rows)}"
            )
    report["commits"] = results

    # read back
    post: list[str] = []
    by_day: dict[str, list[dict[str, Any]]] = defaultdict(list)
    for m in moved:
        by_day[m["day"]].append(m)
    for day, items in sorted(by_day.items()):
        closes = regular_close_rows(target, day)
        late = late_rows(target, day)
        volume = stockcore.bars_minute_volume(str(target), MARKET, day)
        for m in items:
            inst = m["instrument"]
            reg = closes.get(inst)
            if reg is None or reg["close"] / 10 ** reg["price_scale"] != m["close"]:
                post.append(f"{inst} {day}: no 15:30 regular bar at {m['close']}")
            if late.get(inst, {}).get("volume") != 0:
                post.append(f"{inst} {day}: the {m['label']} row is not at volume 0")
            v = volume.get(inst, {})
            if v.get("full_day") is not None and v["full_day"] != v["regular"] + v["extended"]:
                post.append(f"{inst} {day}: full day {v['full_day']} ≠ regular + extended")
    report["post_check"] = post or "ok"
    log(f"read-back check: {'ok' if not post else post[:5]}")
    return finish(state_dir, report, EXIT_CHECK if post else EXIT_OK)


def finish(state_dir: Path, report: dict[str, Any], code: int) -> int:
    report["exit"] = code
    folder = state_dir / "logs" / "move_closing_auction"
    folder.mkdir(parents=True, exist_ok=True)
    stamp = datetime.now(UTC).strftime("%Y%m%dT%H%M%SZ")
    path = folder / f"{MARKET}-{stamp}{'-dry' if report.get('dry_run') else ''}.json"
    path.write_text(json.dumps(report, ensure_ascii=False, indent=1), encoding="utf-8")
    log(f"report {path} exit={code}")
    return code


if __name__ == "__main__":
    sys.exit(main())
