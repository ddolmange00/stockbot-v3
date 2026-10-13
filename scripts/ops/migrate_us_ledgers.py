#!/usr/bin/env python3
"""One-shot: the two US per-date JSON ledgers → the lake (idempotent, the JSON files are only read).

    <python> scripts/ops/migrate_us_ledgers.py --lake-root data/lake/canonical \\
        --features-root data/lake/features --us-state-dir data/us/state \\
        [--part ohlcv|breadth|all] [--since YYYY-MM] [--until YYYY-MM] [--commit] [--no-gc]

Default is a dry run (counts, nothing written); ``--commit`` writes. Re-running is safe: a month
already migrated adds no row and is not committed again; a breadth row already committed is a
re-observation.

**ohlcv** — ``<us-state>/us_market_ohlcv_history/US_<YYYYMMDD>.json`` (yfinance ``auto_adjust`` bars
of the retired US scan, 2016-09 →) → ``bars/market=US/tf=D1/period=YYYY-MM`` as
``source_id`` = ``yfinance_adjusted_history``. The lake already holds the same fact from the KIS
exchange prints (atlas backfill, ~2024-08 →) and the migrated chart series (``kis_us_daily_history``,
2022-08 →); this adds only what it does not hold, and keeps one price basis per stretch:

* a symbol's ledger bar is written only **before** that symbol's first lake row of any other source
  (``stockcore.bars_first_ts_of_other_sources``) — ledger history in front, the lake's own rows
  after, never interleaved;
* each committed month is a migration generation: its new lineage is exactly one
  ``legacy-chart-series:us_market_ohlcv_history:<YYYY-MM>:<sha16 of the month's ledger files>``
  (plus ``id-scheme:raw`` for a new partition), so the lake's price-basis reader
  (``stock_lake::price_basis::migration_lineage``) classifies these rows as provider-adjusted
  history, as it does the chart series ``stock-migrate`` imported. A month that already holds raw
  rows (the KIS prints ``kis_overseas_dailyprice``, ``tiingo_eod``) is migrated like any other: the
  generation carries those rows unchanged, and the reader counts as migrated only the sources a
  migration generation **introduced** (absent from the generation before it), so they stay raw.

Row: ``ts_ns`` = the session's regular open (XNYS), ``pit_available_at_ns`` = the file's
``fetched_at`` (the instant the adjusted value was received — and its adjustment basis), prices =
the stored float rounded half-even to 1/10,000 USD (``price_scale`` 4, the KIS US scale), volume =
the stored count (a non-integral one is rounded and counted), ``turnover`` = None, ``quality`` =
``DEGRADED`` (no traded value), ``revision`` 0. A row breaking the bar contract after rounding is
left out and counted. Commit = ``ingest_bars.snapshot_for_commit`` (the Rust snapshot plan) +
``stockcore.lake_commit_bars`` per month.

**breadth** — ``<us-state>/us_breadth_daily.json`` (one row per session) → ``features`` ``MKT:US``
``us_breadth_<field>`` at ``feature_version`` 1.0.0 (``stockbot_io.derive.us_breadth.LEDGER_VERSION``;
the lake-panel rows the daily job writes are 2.0.0), ``ts_ns`` = the session open,
``available_at_ns`` = the row's ``computed_at_utc``.

Lake only: no network, no credential. Output = one summary line per month/partition on stdout.
Exit: 0 = done (or nothing to do) · 1 = usage · 3 = the lake refused.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import sys
import time
from collections.abc import Callable, Mapping, Sequence
from dataclasses import dataclass, field
from datetime import UTC, date, datetime
from decimal import ROUND_HALF_EVEN, Decimal
from pathlib import Path
from types import SimpleNamespace
from typing import Any
from zoneinfo import ZoneInfo

_REPO = Path(__file__).resolve().parents[2]
for _path in (_REPO / "python", _REPO):
    if str(_path) not in sys.path:
        sys.path.insert(0, str(_path))

import stockcore  # noqa: E402
from stockbot_io.derive.us_breadth import LEDGER_VERSION, snapshot_rows  # noqa: E402
from stockbot_io.jobs import ingest_bars  # noqa: E402
from stockbot_io.jobs._open_commit import commit_partition  # noqa: E402
from stockbot_io.manifest import gc_grace_ns_of, run_partition_gc  # noqa: E402
from stockbot_io.normalize.bars import (  # noqa: E402
    BarConflictError,
    NormalizeError,
    session_open_ns,
)

MARKET = "US"
TIMEFRAME = "D1"
WRITER_ID = "scripts.ops.migrate_us_ledgers"
MIGRATED_SOURCE = "yfinance_adjusted_history"
LEGACY_PREFIX = "legacy-chart-series:"
LINEAGE_LABEL = "us_market_ohlcv_history"
PRICE_SCALE = 4
TICK = Decimal(1).scaleb(-PRICE_SCALE)
EXIT_OK, EXIT_USAGE, EXIT_LAKE = 0, 1, 3


@dataclass
class MonthPlan:
    month: str
    files: list[Path] = field(default_factory=list)
    rows: list[dict[str, Any]] = field(default_factory=list)
    last_day: str = ""
    counts: dict[str, int] = field(default_factory=dict)

    def count(self, key: str, n: int = 1) -> None:
        self.counts[key] = self.counts.get(key, 0) + n


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(prog="scripts/ops/migrate_us_ledgers.py", description=__doc__.split("\n")[0])
    parser.add_argument("--lake-root", required=True, help="canonical lake root (data/lake/canonical)")
    parser.add_argument("--features-root", default=None, help="features lake root (data/lake/features) — breadth")
    parser.add_argument("--us-state-dir", required=True, help="US state root holding the ledgers (data/us/state)")
    parser.add_argument("--part", choices=("ohlcv", "breadth", "all"), default="all")
    parser.add_argument("--since", default=None, help="first month YYYY-MM (ohlcv)")
    parser.add_argument("--until", default=None, help="last month YYYY-MM (ohlcv)")
    parser.add_argument("--commit", action="store_true", help="write (default = dry run)")
    parser.add_argument("--no-gc", action="store_true", help="skip the partition gc after a commit")
    parser.add_argument("--gc-grace-hours", type=float, default=None)
    return parser


def _ticks(value: float) -> int | None:
    """A stored float → ticks at 1/10,000, half-even on its shortest repr. None = not a price."""
    try:
        quantized = Decimal(repr(float(value))).quantize(TICK, rounding=ROUND_HALF_EVEN)
    except (ValueError, ArithmeticError):
        return None
    if not quantized.is_finite():
        return None
    return int(quantized.scaleb(PRICE_SCALE))


def _fetched_ns(text: object) -> int | None:
    if not isinstance(text, str) or not text:
        return None
    try:
        moment = datetime.fromisoformat(text)
    except ValueError:
        return None
    if moment.tzinfo is None:
        return None
    return int(moment.timestamp()) * 1_000_000_000 + moment.microsecond * 1_000


def _session_day(ts_ns: int) -> str:
    """일봉 라벨의 세션 날짜(뉴욕 ISO)."""
    return (
        datetime.fromtimestamp(int(ts_ns) // 1_000_000_000, ZoneInfo("America/New_York"))
        .date()
        .isoformat()
    )


def ledger_files(ledger_dir: Path) -> dict[str, list[Path]]:
    """``YYYY-MM`` → that month's ledger files, ascending."""
    out: dict[str, list[Path]] = {}
    for path in sorted(ledger_dir.glob("US_*.json")):
        stamp = path.stem.split("_")[-1]
        if len(stamp) != 8 or not stamp.isdigit():
            continue
        out.setdefault(f"{stamp[:4]}-{stamp[4:6]}", []).append(path)
    return out


def month_lineage(files: Sequence[Path]) -> str:
    """The migration marker of one month — the digest of its files' names and bytes (stable on re-run)."""
    digest = hashlib.sha256()
    for path in files:
        digest.update(path.name.encode("utf-8"))
        digest.update(hashlib.sha256(path.read_bytes()).digest())
    month = files[0].stem.split("_")[-1]
    return f"{LEGACY_PREFIX}{LINEAGE_LABEL}:{month[:4]}-{month[4:6]}:{digest.hexdigest()[:16]}"


def plan_month(month: str, files: Sequence[Path], first_other: Mapping[str, int]) -> MonthPlan:
    """The rows one month adds (before each symbol's first lake row of another source)."""
    plan = MonthPlan(month=month, files=list(files))
    for path in files:
        stamp = path.stem.split("_")[-1]
        day_iso = f"{stamp[:4]}-{stamp[4:6]}-{stamp[6:]}"
        doc = json.loads(path.read_text(encoding="utf-8"))
        bars = doc.get("bars") if isinstance(doc, dict) else None
        pit = _fetched_ns(doc.get("fetched_at")) if isinstance(doc, dict) else None
        if not isinstance(bars, dict) or pit is None:
            plan.count("file_unreadable")
            continue
        try:
            ts = session_open_ns(MARKET, day_iso)
        except NormalizeError:
            plan.count("file_not_a_session")
            continue
        if pit < ts:
            plan.count("file_fetched_before_session")
            continue
        plan.last_day = day_iso
        for symbol, value in bars.items():
            held = first_other.get(symbol)
            # 세션 날짜로 비교한다(라벨 무관 — 일봉의 정체는 종목·세션 날짜, `stock_lake::d1_session`).
            if held is not None and day_iso >= _session_day(held):
                plan.count("lake_has_it")
                continue
            if not isinstance(value, list) or len(value) != 5:
                plan.count("row_malformed")
                continue
            o, h, low, c = (_ticks(v) for v in value[:4])
            try:
                volume_f = float(value[4])
            except (TypeError, ValueError):
                plan.count("row_malformed")
                continue
            if None in (o, h, low, c) or volume_f != volume_f or volume_f < 0:
                plan.count("row_malformed")
                continue
            if min(o, h, low, c) <= 0 or low > min(o, c) or h < max(o, c) or low > h:  # type: ignore[type-var]
                plan.count("row_geometry_after_rounding")
                continue
            volume = int(Decimal(repr(volume_f)).quantize(Decimal(1), rounding=ROUND_HALF_EVEN))
            if volume != volume_f:
                plan.count("volume_rounded")
            plan.rows.append({
                "instrument_id": symbol,
                "market": MARKET,
                "ts_ns": ts,
                "open": o,
                "high": h,
                "low": low,
                "close": c,
                "price_scale": PRICE_SCALE,
                "volume": volume,
                "turnover": None,
                "pit_available_at_ns": pit,
                "quality": "DEGRADED",
                "source_id": MIGRATED_SOURCE,
                "revision": 0,
            })
    plan.count("rows", len(plan.rows))
    return plan


def migrate_ohlcv(args: argparse.Namespace, log: Callable[[str], None]) -> int:
    lake_root = Path(args.lake_root)
    by_month = ledger_files(Path(args.us_state_dir) / "us_market_ohlcv_history")
    months = [m for m in sorted(by_month) if (not args.since or m >= args.since) and (not args.until or m <= args.until)]
    if not months:
        log("[ohlcv] 이관할 원장 파일 없음")
        return EXIT_OK
    # Every US D1 month from the first ledger month to today — the first row of another source can
    # be in any of them.
    first_year, first_month = int(months[0][:4]), int(months[0][5:7])
    today = datetime.now(UTC).date()
    probe: list[str] = []
    year, month = first_year, first_month
    while (year, month) <= (today.year, today.month):
        probe.append(date(year, month, 15).isoformat())
        year, month = (year, month + 1) if month < 12 else (year + 1, 1)
    first_other = stockcore.bars_first_ts_of_other_sources(str(lake_root), MARKET, TIMEFRAME, probe, MIGRATED_SOURCE)
    log(f"[ohlcv] 원장 {sum(len(by_month[m]) for m in months)} 파일 · {len(months)} 개월 · lake 다른 원천 종목 {len(first_other)}")
    total_rows = 0
    worst = EXIT_OK
    for month in months:
        files = by_month[month]
        date_iso = f"{month}-15"
        plan = plan_month(month, files, first_other)
        if not plan.rows:
            log(f"[ohlcv] {month} 넣을 행 없음 {plan.counts}")
            continue
        partition = ingest_bars.bars_partition(MARKET, TIMEFRAME, date_iso)
        current = stockcore.lake_current_generation(str(lake_root), ingest_bars.DATASET, partition)
        marker = month_lineage(files)
        # One Rust call (ingest_bars.commit_snapshot); a dry run plans without writing. A plan with no
        # new row is not written (the old two-step path skipped the commit then too).
        try:
            planned = ingest_bars.commit_snapshot(
                lake_root, MARKET, TIMEFRAME, plan.last_day, plan.rows, [marker], current,
                id_scheme=ingest_bars.ID_SCHEME_RAW, writer_id=WRITER_ID, write=False,
            )
        except (BarConflictError, NormalizeError, RuntimeError, ValueError) as exc:
            log(f"[ohlcv] {month} 스냅샷 거부 — {type(exc).__name__}: {exc}")
            worst = EXIT_LAKE
            break
        added = int(planned.added_rows)
        if added == 0 or planned.expected_prev is None:
            log(f"[ohlcv] {month} 이미 이관됨(새 행 0) generation={current}")
            continue
        if not args.commit:
            log(f"[ohlcv] {month} dry-run 새 행 {added} (generation {current} → 다음) {plan.counts} {marker}")
            total_rows += added
            continue
        try:
            snapshot = ingest_bars.commit_snapshot(
                lake_root, MARKET, TIMEFRAME, plan.last_day, plan.rows, [marker], current,
                id_scheme=ingest_bars.ID_SCHEME_RAW, writer_id=WRITER_ID,
            )
        except (BarConflictError, NormalizeError, RuntimeError, ValueError) as exc:
            log(f"[ohlcv] {month} 커밋 거부 — {type(exc).__name__}: {exc}")
            worst = EXIT_LAKE
            break
        if snapshot.commit is None or int(snapshot.added_rows) != added:
            log(f"[ohlcv] {month} 커밋 거부 — 계획과 커밋이 다르다(새 행 {added} → {snapshot.added_rows})")
            worst = EXIT_LAKE
            break
        summary = snapshot.commit
        total_rows += added
        gc = None
        if not args.no_gc:
            gc = run_partition_gc(
                lake_root, ingest_bars.DATASET, partition, label="migrate_us_ledgers",
                grace_ns=gc_grace_ns_of(args.gc_grace_hours), now_ns=time.time_ns(),
                pin_registry=None, pin_evidence=None, pin_binding_sha256=None, pin_authority_db=None,
            )
        log(f"[ohlcv] {month} 커밋 새 행 {added} generation={summary['generation']} gc={gc} {plan.counts}")
    log(f"[ohlcv] {'커밋' if args.commit else 'dry-run'} 새 행 합계 {total_rows}")
    return worst


def migrate_breadth(args: argparse.Namespace, log: Callable[[str], None]) -> int:
    if not args.features_root:
        log("[breadth] --features-root 가 없다")
        return EXIT_USAGE
    path = Path(args.us_state_dir) / "us_breadth_daily.json"
    if not path.is_file():
        log(f"[breadth] {path} 없음 — 이관할 것 없음")
        return EXIT_OK
    doc = json.loads(path.read_text(encoding="utf-8"))
    sessions = doc.get("sessions") if isinstance(doc, dict) else None
    if not isinstance(sessions, dict):
        log(f"[breadth] {path} 형식이 아니다(sessions 없음)")
        return EXIT_USAGE
    groups: dict[str, list[dict[str, Any]]] = {}
    notes: list[str] = []
    for key, record in sorted(sessions.items()):
        if not isinstance(record, dict):
            notes.append(f"{key}: 행이 객체가 아님")
            continue
        computed = _fetched_ns(record.get("computed_at_utc"))
        day_iso = f"{key[:4]}-{key[4:6]}-{key[6:8]}"
        try:
            ts = session_open_ns(MARKET, day_iso)
        except NormalizeError as exc:
            notes.append(f"{key}: {exc}")
            continue
        if computed is None or computed < ts:
            notes.append(f"{key}: computed_at_utc 가 없거나 세션 전 — 쓰지 않음")
            continue
        report = snapshot_rows({**record, "session": key}, ts_ns=ts, available_at_ns=computed, version=LEDGER_VERSION)
        notes.extend(report.skipped)
        for row in report.rows:
            groups.setdefault(stockcore.market_features_partition(MARKET, row["ts_ns"]), []).append(row)
    gc_args = SimpleNamespace(
        no_gc=args.no_gc, gc_grace_hours=args.gc_grace_hours, pin_registry=None, pin_evidence=None,
        pin_binding_sha256=None, pin_authority_db=None,
    )
    worst = EXIT_OK
    for partition, rows in sorted(groups.items()):
        try:
            outcome = commit_partition(
                Path(args.features_root), "features", partition, rows, writer_id=WRITER_ID,
                dry_run=not args.commit, gc_args=gc_args,
                now_ns=time.time_ns, label="migrate_us_ledgers",
            )
        except (RuntimeError, ValueError, OSError) as exc:
            log(f"[breadth] {partition} 거부 — {type(exc).__name__}: {exc}")
            worst = EXIT_LAKE
            break
        log(
            f"[breadth] {partition} {'커밋' if args.commit else 'dry-run'} 새 행 {len(outcome.added)}/{len(rows)}"
            f" generation={outcome.generation} {outcome.notes[:3]}"
        )
    for note in notes[:10]:
        log(f"[breadth]   {note}")
    if len(notes) > 10:
        log(f"[breadth]   … {len(notes) - 10} more")
    return worst


def main(argv: Sequence[str] | None = None, *, log: Callable[[str], None] = print) -> int:
    args = build_parser().parse_args(argv)
    code = EXIT_OK
    if args.part in ("ohlcv", "all"):
        code = max(code, migrate_ohlcv(args, log))
    if args.part in ("breadth", "all") and code != EXIT_LAKE:
        code = max(code, migrate_breadth(args, log))
    return code


if __name__ == "__main__":
    raise SystemExit(main())
