#!/usr/bin/env python3
"""SB-43 — KR `M1` rows stored on the provider's *adjusted* price basis, put back on the raw basis.

    C:/stock/venv-dev/Scripts/python.exe scripts/ops/repair_minute_basis.py \\
        --lake-root data/lake/canonical --state-dir data/state \\
        [--from 2026-08-20] [--to 2026-10-12] [--raw-ref-db C:/Users/ddolm/orca/data/bars/kr.sqlite3] \\
        [--only 004920,051980] [--dry-run --scratch-root DIR]

Why (2026-10-12, af): KIS ``FHKST03010230`` has no adjusted/raw switch (the official example takes six
parameters; ``FID_PW_DATA_INCU_YN`` = "include past data"). A day fetched after a later split or merge comes
back in prices adjusted *as of the fetch*: 004920 2026-08-21 was committed at 9,240 (KRX raw 924, volume
÷10) by the 2026-10-05 backfill. The lake `D1` of the same names is raw (`krx_openapi`), so `M1` and `D1`
disagree — the runner's RVOL baseline (`regular_sessions`) read 051980's 20-session mean 8.9× too low.
Scope over the 34 KR sessions 2026-08-20..10-12: 14 names, 148 instrument-days (`C:/t/af-wp4a/sb43`).

What it does, per instrument:

1. **Detect.** The last regular `M1` close of each instrument-day (rows of ``kis_domestic_minute_history``)
   against the raw daily close. Raw = Creon ``krx_daily`` (``--raw-ref-db``, verified raw 2026-10-12: 100 %
   close match on two full days) for the days it holds, else the lake `D1` row from ``krx_openapi``. A lake
   `D1` row of another source is a *secondary* reference: it may extend a factor already established on raw
   days, never establish one. A day is off when ``|m1 / ref - 1| > 3 %``.
2. **Factor.** The median ratio over the instrument's off days with a raw reference, snapped to ``n`` or
   ``1/n`` (``n <= 100``: a merge or a split) within 0.2 %. Any other factor (a rights or bonus issue) must
   be seen on at least 3 off days within ±0.5 %; otherwise the name is reported and left alone — an
   isolated miss is the missing-closing-auction pattern (SB-43b). A factor of 1 is no basis change.
   A **basis day** is any day of the name whose ratio is closer to the factor than to 1 (log distance) and
   within 15 % of it: a day both re-based and missing its closing auction still counts. Off days that are
   not basis days are reported.
3. **Restore.** Every row of the instrument on each basis day — regular `bars` and, when present,
   `bars_ext` from the same source: prices ÷ f, volume × f (rounded half to even), turnover kept (price ×
   volume is the traded value on both bases; measured). The instrument is **exact** when every restored
   price and volume is an integer *and* every basis day that has its 15:30 closing auction restores to the
   raw close exactly; its rows keep their quality. Otherwise every row of every basis day is ``DEGRADED``:
   the provider rounds adjusted prices to the adjusted tick (900110 ×5: 5,920 for raw 1,183), so even an
   integer factor need not come back exact.
4. **Check before commit.** A day whose last bar is the 15:30 closing auction: the restored close must equal
   the reference close exactly (exact instrument) or within 0.5 % (DEGRADED). A day without it (SB-43b):
   the restored close must lie inside the reference day's [low, high]. Any miss refuses the whole run.
5. **Commit** through the backfill's own path: `ingest_bars.snapshot_for_commit` (the Rust merge
   `stockcore.bars_snapshot`: a changed value keeps the committed row and appends ``revision + 1``) and
   `stockcore.lake_commit_bars` (CAS on the partition's `CURRENT`). The new rows carry
   ``pit_available_at_ns`` = now: the raw value became knowable at the repair, not at the backfill. One
   lineage marker per instrument-day: ``basis-repair:M1:<day>:<instrument>:<p>/<q>:<EXACT|APPROX>``.
6. **Read back** the new generation: each repaired instrument's last close against the reference again,
   and every other instrument's last bar unchanged.

Reads are columnar (`pyarrow` over the partition's `CURRENT` generation, only the columns and instruments
needed — a KR `M1` day holds up to ~1 M rows); every write goes through the Rust snapshot/commit, which
re-reads the committed generation itself with its own checks. Run it on the development interpreter
(``C:/stock/venv-dev``: it has `pyarrow`, and its `stockcore` wheel is the release's — same sha256 as
``venv-desk`` on 2026-10-13).

``--dry-run`` needs ``--scratch-root``: each touched partition's `CURRENT`, generation directory and
manifest are copied there and the **same commit** runs against the copy, then the copy is read back and
re-checked. Nothing is written under ``--lake-root``. A dry run that stops before the commit would not
exercise the Rust merge (bars are not a canonical dataset, so `lake_validate_rows` does not apply).

Exit codes: 0 = done (or nothing to do) · 1 = usage · 3 = lake refused · 5 = a check failed.
Report = ``<state-dir>/logs/repair_minute_basis/KR-<utc>[-dry].json``. No scheduling, no keys, no network.
"""

from __future__ import annotations

import argparse
import json
import math
import shutil
import sqlite3
import statistics
import sys
import time
from collections import defaultdict
from dataclasses import dataclass, field
from datetime import UTC, datetime
from fractions import Fraction
from pathlib import Path
from typing import Any
from zoneinfo import ZoneInfo

_OPS = Path(__file__).resolve().parent
if str(_OPS) not in sys.path:
    sys.path.insert(0, str(_OPS))

import numpy as np  # noqa: E402
import pyarrow as pa  # noqa: E402
import pyarrow.compute as pc  # noqa: E402
import pyarrow.parquet as pq  # noqa: E402
import stockcore  # noqa: E402
from stockbot_io.jobs import ingest_bars  # noqa: E402

MARKET = "KR"
TIMEFRAME = "M1"
TZ = ZoneInfo("Asia/Seoul")
SOURCE = "kis_domestic_minute_history"
RAW_D1_SOURCE = "krx_openapi"
WRITER_ID = "stockbot_io.minute_basis_repair"
MARKER_PREFIX = "basis-repair"
DEGRADED = "DEGRADED"
OFF = 0.03
SNAP_TOL = 0.002
MATCH_TOL = 0.005
APPROX_CLOSE_TOL = 0.005
MIN_PERSISTENT_DAYS = 3
BASIS_BAND = 0.15
KR_CLOSE_LABEL = "15:30"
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
    p.add_argument("--only", default=None, help="comma-separated instruments to restrict to")
    p.add_argument("--dry-run", action="store_true")
    p.add_argument("--scratch-root", default=None)
    # Accepted and ignored so a launcher's trailing --env-file does not break the call; this job reads
    # no environment file and needs no key.
    p.add_argument("--env-file", default=None, help=argparse.SUPPRESS)
    return p


def log(msg: str) -> None:
    print(f"[repair_minute_basis] {msg}", flush=True)


# ── lake reads ────────────────────────────────────────────────────────────────────────────────────


def current_generation(root: Path, dataset: str, partition: str) -> int | None:
    return stockcore.lake_current_generation(str(root), dataset, partition)


def _generation_dir(root: Path, dataset: str, partition: str) -> Path | None:
    gen = current_generation(root, dataset, partition)
    return None if gen is None else root / dataset / partition / f"gen-{gen}"


def m1_days(lake_root: Path, start: str, end: str | None) -> list[str]:
    folder = lake_root / ingest_bars.DATASET / f"market={MARKET}" / f"tf={TIMEFRAME}"
    days = sorted(
        p.name[5:]
        for p in folder.iterdir()
        if p.name.startswith("date=") and (p / "CURRENT").exists()
    )
    return [d for d in days if d >= start and (end is None or d <= end)]


def last_rows(
    root: Path, dataset: str, partition: str, only: set[str] | None
) -> dict[str, tuple[int, int, str, int]]:
    """instrument → (close raw, price_scale, source_id, ts_ns) of its last bar (greatest ts, then revision)."""
    folder = _generation_dir(root, dataset, partition)
    if folder is None:
        return {}
    t = pq.read_table(
        folder, columns=["instrument_id", "ts_ns", "revision", "close", "price_scale", "source_id"]
    )
    if only:
        t = t.filter(pc.is_in(t["instrument_id"], value_set=pa.array(sorted(only))))
    if t.num_rows == 0:
        return {}
    t = t.sort_by(
        [("instrument_id", "ascending"), ("ts_ns", "ascending"), ("revision", "ascending")]
    )
    inst = t["instrument_id"].to_numpy(zero_copy_only=False)
    idx = np.nonzero(np.append(inst[1:] != inst[:-1], True))[0]
    sub = t.take(pa.array(idx))
    return {
        i: (c, s, src, ts)
        for i, c, s, src, ts in zip(
            sub["instrument_id"].to_pylist(),
            sub["close"].to_pylist(),
            sub["price_scale"].to_pylist(),
            sub["source_id"].to_pylist(),
            sub["ts_ns"].to_pylist(),
            strict=False,
        )
    }


def instrument_rows(
    root: Path, dataset: str, partition: str, instrument: str
) -> list[dict[str, Any]]:
    """The instrument's effective rows in the CURRENT generation: newest revision per bar, by time."""
    folder = _generation_dir(root, dataset, partition)
    if folder is None:
        return []
    t = pq.read_table(folder, filters=[("instrument_id", "=", instrument)])
    latest: dict[int, dict[str, Any]] = {}
    for r in t.to_pylist():
        if r["ts_ns"] not in latest or r["revision"] > latest[r["ts_ns"]]["revision"]:
            latest[r["ts_ns"]] = r
    return [latest[k] for k in sorted(latest)]


def local_day(ts_ns: int) -> str:
    return datetime.fromtimestamp(ts_ns / 1e9, TZ).strftime("%Y-%m-%d")


def lake_d1(
    lake_root: Path, days: list[str]
) -> dict[tuple[str, str], tuple[tuple[float, float, float], str]]:
    """(instrument, day) → ((close, high, low) at unit scale, source) of the newest revision in the lake `D1`."""
    best: dict[tuple[str, str], tuple[tuple[float, float, float], str, int]] = {}
    for period in sorted({d[:7] for d in days}):
        folder = _generation_dir(
            lake_root, ingest_bars.DATASET, ingest_bars.bars_partition(MARKET, "D1", f"{period}-01")
        )
        if folder is None:
            continue
        cols = [
            "instrument_id",
            "ts_ns",
            "close",
            "high",
            "low",
            "price_scale",
            "source_id",
            "revision",
        ]
        t = pq.read_table(folder, columns=cols)
        for i, ts, c, h, lo, s, src, rev in zip(*(t[n].to_pylist() for n in cols), strict=False):
            key = (i, local_day(ts))
            if key not in best or rev >= best[key][2]:
                best[key] = ((c / 10**s, h / 10**s, lo / 10**s), src, rev)
    return {k: (v[0], v[1]) for k, v in best.items()}


def creon_raw(
    con: sqlite3.Connection | None, instrument: str, day: str
) -> tuple[float, float, float] | None:
    if con is None:
        return None
    ts = int(datetime.fromisoformat(day).replace(tzinfo=TZ).timestamp())
    row = con.execute(
        "select close, high, low from krx_daily where symbol=? and ts=?", (instrument, ts)
    ).fetchone()
    return (float(row[0]), float(row[1]), float(row[2])) if row and row[0] else None


# ── arithmetic ────────────────────────────────────────────────────────────────────────────────────


def snap(ratio: float) -> Fraction | None:
    """`n` or `1/n` (n <= 100) within SNAP_TOL — a merge or a split; anything else is not snapped."""
    n = round(ratio) if ratio >= 1 else round(1 / ratio)
    if not 1 <= n <= 100:
        return None
    f = Fraction(n) if ratio >= 1 else Fraction(1, n)
    return f if abs(float(f) - ratio) / ratio <= SNAP_TOL else None


def half_even(x: Fraction) -> int:
    q, r = divmod(x.numerator, x.denominator)
    if 2 * r > x.denominator or (2 * r == x.denominator and q % 2 == 1):
        q += 1
    return q


def restore_row(row: dict[str, Any], f: Fraction, now_ns: int) -> tuple[dict[str, Any], bool]:
    """Raw-basis copy of `row`: prices ÷ f, volume × f, turnover kept. Returns (row, exact)."""
    exact = True
    out = dict(row)
    for k in ("open", "high", "low", "close"):
        v = Fraction(row[k]) / f
        exact &= v.denominator == 1
        out[k] = half_even(v)
    vol = Fraction(row["volume"]) * f
    exact &= vol.denominator == 1
    out["volume"] = half_even(vol)
    out["pit_available_at_ns"] = now_ns
    out["revision"] = 0  # the merge assigns committed revision + 1 to a changed value
    return out, exact


@dataclass
class DayObs:
    day: str
    m1_close: float
    last_label: str
    #: (close, high, low) at unit scale, and where it came from
    raw: tuple[float, float, float] | None
    raw_source: str | None
    secondary: tuple[float, float, float] | None
    secondary_source: str | None

    @property
    def ref(self) -> tuple[float, float, float] | None:
        return self.raw or self.secondary

    @property
    def has_auction(self) -> bool:
        return self.last_label >= KR_CLOSE_LABEL

    def ratio(self, trusted_only: bool) -> float | None:
        ref = self.raw if trusted_only else self.ref
        return self.m1_close / ref[0] if ref else None

    def accepts(self, close: float, exact: bool) -> bool:
        """The pre-commit / read-back check of a restored last close (module doc, step 4)."""
        ref = self.ref
        if ref is None:
            return False
        if self.has_auction:
            return close == ref[0] if exact else abs(close / ref[0] - 1) <= APPROX_CLOSE_TOL
        return ref[2] <= close <= ref[1]


@dataclass
class Plan:
    instrument: str
    factor: Fraction | None
    days: list[str] = field(default_factory=list)
    skipped: str | None = None
    exact_days: set[str] = field(default_factory=set)


def copy_partition(lake_root: Path, scratch: Path, dataset: str, partition: str) -> None:
    src = lake_root / dataset / partition
    dst = scratch / dataset / partition
    if dst.exists():
        return
    gen = (src / "CURRENT").read_text().strip()
    (dst / "_manifests").mkdir(parents=True, exist_ok=True)
    shutil.copy2(src / "CURRENT", dst / "CURRENT")
    shutil.copytree(src / f"gen-{gen}", dst / f"gen-{gen}")
    manifest = src / "_manifests" / f"gen-{int(gen):010d}.json"
    shutil.copy2(manifest, dst / "_manifests" / manifest.name)


# ── job ───────────────────────────────────────────────────────────────────────────────────────────


def main(argv: list[str] | None = None) -> int:
    args = build_parser().parse_args(argv)
    if args.dry_run and not args.scratch_root:
        log("--dry-run needs --scratch-root (the dry run commits into a copy)")
        return EXIT_USAGE
    lake_root = Path(args.lake_root)
    state_dir = Path(args.state_dir)
    only = {s.strip() for s in args.only.split(",") if s.strip()} if args.only else None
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

    days = m1_days(lake_root, args.start, args.end)
    if not days:
        log("no M1 days in range")
        return finish(state_dir, report, EXIT_OK)
    log(f"days {days[0]}..{days[-1]} ({len(days)}) dry_run={args.dry_run}")
    d1 = lake_d1(lake_root, days)

    # 1. detect
    seen: dict[str, list[DayObs]] = defaultdict(list)
    before_last: dict[str, dict[str, tuple[int, int, str, int]]] = {}
    for day in days:
        last = last_rows(
            lake_root, ingest_bars.DATASET, ingest_bars.bars_partition(MARKET, TIMEFRAME, day), only
        )
        before_last[day] = last
        for inst, (close, scale, source, ts) in last.items():
            if source != SOURCE:
                continue
            raw = creon_raw(con, inst, day)
            raw_source = "creon_krx_daily" if raw else None
            sec = d1.get((inst, day))
            if raw is None and sec and sec[1] == RAW_D1_SOURCE:
                raw, raw_source = sec[0], sec[1]
            label = datetime.fromtimestamp(ts / 1e9, TZ).strftime("%H:%M")
            seen[inst].append(
                DayObs(
                    day,
                    close / 10**scale,
                    label,
                    raw,
                    raw_source,
                    sec[0] if sec else None,
                    sec[1] if sec else None,
                )
            )
    obs: dict[str, list[DayObs]] = {}
    for inst, items in seen.items():
        off = [o for o in items if (r := o.ratio(False)) is not None and abs(r - 1) > OFF]
        if off:
            obs[inst] = off

    # 2. factor
    plans: list[Plan] = []
    for inst, items in sorted(obs.items()):
        trusted = [o.ratio(trusted_only=True) for o in items if o.raw]
        if not trusted:
            plans.append(Plan(inst, None, skipped="no raw reference on any off day"))
            continue
        med = statistics.median(trusted)
        f = snap(med)
        if f is None:
            persistent = [o for o in items if abs((o.ratio(False) or 0.0) / med - 1) <= MATCH_TOL]
            if len(persistent) < MIN_PERSISTENT_DAYS:
                plans.append(
                    Plan(inst, None, skipped=f"ratio {med:.4f} neither snaps nor persists")
                )
                continue
            f = Fraction(med).limit_denominator(1_000_000)
        if f == 1:
            plans.append(Plan(inst, None, skipped=f"factor 1 (median {med:.4f}) — no basis change"))
            continue
        target = math.log(float(f))
        basis = []
        for o in seen[inst]:
            r = o.ratio(False)
            if r is None:
                continue
            d = abs(math.log(r) - target)
            if d < abs(math.log(r)) and d <= math.log(1 + BASIS_BAND):
                basis.append(o)
        odd = sorted({o.day for o in items} - {o.day for o in basis})
        note = f"off days not on the basis: {odd}" if odd else None
        plans.append(Plan(inst, f, days=sorted(o.day for o in basis), skipped=note))

    # 3. restore + 4. check
    now = time.time_ns()
    commits: dict[tuple[str, bool], list[dict[str, Any]]] = defaultdict(list)
    markers: dict[tuple[str, bool], list[str]] = defaultdict(list)
    failures: list[str] = []
    for plan in plans:
        if plan.factor is None:
            continue
        f = plan.factor
        regular: dict[str, list[dict[str, Any]]] = {}
        extended: dict[str, list[dict[str, Any]]] = {}
        exact = True
        for day in plan.days:
            rows = instrument_rows(
                lake_root,
                ingest_bars.DATASET,
                ingest_bars.bars_partition(MARKET, TIMEFRAME, day),
                plan.instrument,
            )
            restored = [restore_row(r, f, now) for r in rows]
            exact &= all(e for _, e in restored)
            regular[day] = [r for r, _ in restored]
            o = next(o for o in seen[plan.instrument] if o.day == day)
            got = regular[day][-1]["close"] / 10 ** regular[day][-1]["price_scale"]
            if o.has_auction and got != o.ref[0]:
                exact = False
            ext_part = ingest_bars.bars_ext_partition(MARKET, TIMEFRAME, day)
            ext_rows = [
                r
                for r in instrument_rows(
                    lake_root, ingest_bars.EXT_DATASET, ext_part, plan.instrument
                )
                if r["source_id"] == SOURCE
            ]
            extended[day] = [restore_row(r, f, now)[0] for r in ext_rows]
        tag = "EXACT" if exact else "APPROX"
        for day in plan.days:
            if exact:
                plan.exact_days.add(day)
            else:
                for r in regular[day] + extended[day]:
                    r["quality"] = DEGRADED
            o = next(o for o in seen[plan.instrument] if o.day == day)
            got = regular[day][-1]["close"] / 10 ** regular[day][-1]["price_scale"]
            if not o.accepts(got, exact):
                failures.append(
                    f"{plan.instrument} {day}: restored close {got} vs ref {o.ref} ({tag}, last bar {o.last_label})"
                )
            marker = f"{MARKER_PREFIX}:{TIMEFRAME}:{day}:{plan.instrument}:{f.numerator}/{f.denominator}:{tag}"
            commits[(day, False)].extend(regular[day])
            markers[(day, False)].append(marker)
            if extended[day]:
                commits[(day, True)].extend(extended[day])
                markers[(day, True)].append(marker)

    report["plans"] = [
        {
            "instrument": p.instrument,
            "factor": f"{p.factor.numerator}/{p.factor.denominator}" if p.factor else None,
            "days": p.days,
            "exact_days": sorted(p.exact_days),
            "skipped": p.skipped,
        }
        for p in plans
    ]
    report["failures"] = failures
    repaired = [p for p in plans if p.factor is not None]
    log(f"plans: {len(repaired)} to repair, {len(plans) - len(repaired)} left alone")
    for p in plans:
        log(
            f"  {p.instrument}: factor {p.factor} days {len(p.days)} exact {len(p.exact_days)} note={p.skipped}"
        )
    if failures:
        log(f"pre-commit check failed ({len(failures)}): {failures[:5]}")
        return finish(state_dir, report, EXIT_CHECK)
    if not commits:
        log("nothing to repair")
        return finish(state_dir, report, EXIT_OK)

    # 5. commit (into the scratch copy on a dry run)
    target = Path(args.scratch_root) if args.dry_run else lake_root
    results = []
    for (day, extended), rows in sorted(commits.items()):
        dataset = ingest_bars.EXT_DATASET if extended else ingest_bars.DATASET
        partition = (ingest_bars.bars_ext_partition if extended else ingest_bars.bars_partition)(
            MARKET, TIMEFRAME, day
        )
        if args.dry_run:
            copy_partition(lake_root, target, dataset, partition)
        try:
            current = current_generation(target, dataset, partition)
            snapshot = ingest_bars.snapshot_for_commit(
                target,
                MARKET,
                TIMEFRAME,
                day,
                rows,
                [f"{ingest_bars.ID_SCHEME_MARKER_PREFIX}{ingest_bars.ID_SCHEME_RAW}"],
                current,
                id_scheme=ingest_bars.ID_SCHEME_RAW,
                extra_markers=markers[(day, extended)],
                extended=extended,
            )
            if snapshot.expected_prev is None:
                results.append(
                    {"day": day, "extended": extended, "committed": False, "why": "nothing new"}
                )
                continue
            summary = stockcore.lake_commit_bars(
                str(target),
                MARKET,
                TIMEFRAME,
                day,
                snapshot.rows,
                writer_id=WRITER_ID,
                source_revisions=snapshot.source_revisions,
                expected_prev=snapshot.expected_prev,
                extended=extended,
            )
        except (ValueError, RuntimeError) as exc:
            results.append(
                {"day": day, "extended": extended, "committed": False, "error": str(exc)}
            )
            report["commits"] = results
            log(f"{day} ext={extended}: commit refused: {exc}")
            return finish(state_dir, report, EXIT_LAKE)
        results.append(
            {
                "day": day,
                "extended": extended,
                "committed": True,
                "prev": current,
                "generation": int(summary["generation"]),
                "revised": len(snapshot.revised),
                "added_rows": snapshot.added_rows,
            }
        )
        log(
            f"{day} ext={extended}: generation {current} -> {summary['generation']}, revised {len(snapshot.revised)}"
        )
    report["commits"] = results

    # 6. read back
    post: list[str] = []
    for (day, extended), rows in sorted(commits.items()):
        if extended:
            continue
        after = last_rows(
            target, ingest_bars.DATASET, ingest_bars.bars_partition(MARKET, TIMEFRAME, day), only
        )
        touched = {r["instrument_id"] for r in rows}
        for inst in sorted(touched):
            close, scale, _, _ = after[inst]
            o = next(o for o in seen[inst] if o.day == day)
            got = close / 10**scale
            exact = day in next(p for p in plans if p.instrument == inst).exact_days
            if not o.accepts(got, exact):
                post.append(f"{inst} {day}: read-back close {got} vs ref {o.ref}")
        before = before_last[day]
        changed = sorted(i for i in before if i not in touched and after.get(i) != before[i])
        if changed:
            post.append(f"{day}: untouched instruments changed: {changed[:10]}")
    report["post_check"] = post or "ok"
    log(f"read-back check: {'ok' if not post else post[:5]}")
    return finish(state_dir, report, EXIT_CHECK if post else EXIT_OK)


def finish(state_dir: Path, report: dict[str, Any], code: int) -> int:
    report["exit"] = code
    folder = state_dir / "logs" / "repair_minute_basis"
    folder.mkdir(parents=True, exist_ok=True)
    stamp = datetime.now(UTC).strftime("%Y%m%dT%H%M%SZ")
    path = folder / f"{MARKET}-{stamp}{'-dry' if report.get('dry_run') else ''}.json"
    path.write_text(json.dumps(report, ensure_ascii=False, indent=1), encoding="utf-8")
    log(f"report {path} exit={code}")
    return code


if __name__ == "__main__":
    sys.exit(main())
