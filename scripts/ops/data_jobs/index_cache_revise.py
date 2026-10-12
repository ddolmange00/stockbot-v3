"""One-off repair of the desk's KR index daily caches (lead 97 2026-10-12, owner briefing 14:40).

``data/state/{kospi,kosdaq}_index_history.json`` (``index_history_cache_path``) are a derived cache
of KIS index daily bars (FHKUP03500100). The desk refresh fetched each day's bar at the 15:30
cursor flip (``refresh_desk_market_data._completed_bar_cursor``), when KIS still gave the
pre-closing-auction close. ``refresh_cache`` never fetches a cached date again, so those closes
stuck: KOSPI 2026-10-08 6666.92 against the official 6625.93, 10-07 6816.00 against 6803.90. The
desk's change-plausibility guard (``kis_index_realtime``) then hides the live KOSPI row.

This job reads the window again from two sources and compares them day by day with the cache:

* KIS index daily (the cache's own source), every calendar day of the window;
* KRX OpenAPI index daily (``idx/kospi_dd_trd`` · ``idx/kosdaq_dd_trd``, the exchange's own
  figures, one call per date) on the days KIS gave a bar — when ``KRX_OPENAPI_KEY`` is set. A day
  KRX does not give (not published yet, or failed) is reported, never treated as a disagreement.
  The reference of a day is KRX when KRX has it, else KIS (lead 97: where the two differ, KRX).
* KOSPI also against the lake's ``kis_index_daily`` D1 rows (the runner's benchmark, ingested after
  the close), when pyarrow can read them — reported only.

Modes:

* ``--mode check`` (default): writes nothing. It logs a table date × (cache · KIS · KRX · verdict)
  and saves the report as JSON.
* ``--mode write``: the check, then a backup (``<cache>.<suffix>``, never overwritten) and every
  differing date replaced by its reference bar, marked in ``provenance`` as
  ``<kis|krx>-<tag>``. The file is read back and compared again.

Credentials: ``producer_settings`` reads ``--env-file`` through the existing loader with every
trading name dropped; the KIS client is the account-less quote client, the KRX key goes in a header
only. Nothing is printed from either. It needs keys, so lead 97 runs it as a one-off task.

Exit codes (``_common``): 0 = done · 1 = usage/configuration · 2 = a KIS fetch failed for a date in
the window (nothing written) · 3 = the write or its read-back failed.
"""
from __future__ import annotations

import argparse
import json
import shutil
from collections.abc import Callable
from datetime import UTC, datetime, timedelta, timezone
from pathlib import Path

from _common import (
    EXIT_OK,
    EXIT_PROVIDER,
    EXIT_USAGE,
    EXIT_WRITE,
    JobLog,
    add_common_arguments,
    enter_cwd,
    producer_settings,
    run_job,
)

from stockbot.markets.kr.market_context.krx_index_history import (
    FetchFailed,
    FetchOneResult,
    build_index_fetch_one,
    build_kis_index_fetch_one,
    calendar_dates,
    load_cache,
    load_failures,
    load_provenance,
    save_cache,
)
from stockbot.shared.paths import index_history_cache_path

JOB = "index_cache_revise"
KST = timezone(timedelta(hours=9))
IDX_NAME = {"KOSPI": "코스피", "KOSDAQ": "코스닥"}
#: Two prices closer than this are the same price (both sources give two decimals).
TOLERANCE = 0.005

#: (market, max_date) -> fetch_one of one source.
FetchFactory = Callable[[str, str], Callable[[str], FetchOneResult]]


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    add_common_arguments(parser)
    parser.add_argument("--mode", choices=("check", "write"), default="check")
    parser.add_argument("--markets", default="KOSPI,KOSDAQ", help="comma list of KOSPI, KOSDAQ")
    parser.add_argument("--days", type=int, default=60, help="calendar days back from --until, inclusive")
    parser.add_argument("--until", default=None, help="last date YYYYMMDD (default: today KST)")
    parser.add_argument("--state-dir", default="data/state")
    parser.add_argument("--lake-root", default="data/lake/canonical")
    today = datetime.now(KST).strftime("%Y%m%d")
    parser.add_argument("--tag", default=f"revised-{today}", help="provenance mark: <source>-<tag>")
    parser.add_argument("--backup-suffix", default=f"bak-{today}")
    parser.add_argument("--report-dir", default=None, help="default: <state-dir>/index_cache_revise")
    return parser


def same_bar(left: list[float] | None, right: list[float] | None) -> bool:
    return (
        left is not None
        and right is not None
        and all(abs(a - b) <= TOLERANCE for a, b in zip(left, right, strict=True))
    )


def lake_closes(lake_root: Path, name: str, dates: list[str]) -> dict[str, float] | None:
    """The lake's latest-revision D1 close of ``name`` per KST date, or None when unreadable."""
    try:
        import pyarrow.compute as pc
        import pyarrow.parquet as pq
    except ImportError:
        return None
    out: dict[str, tuple[float, int]] = {}
    for period in sorted({f"{d[:4]}-{d[4:6]}" for d in dates}):
        base = lake_root / "bars" / "market=KR" / "tf=D1" / f"period={period}"
        current = base / "CURRENT"
        if not current.is_file():
            continue
        generation = current.read_text(encoding="utf-8").strip()
        for part in sorted((base / f"gen-{generation}").glob("*.parquet")):
            table = pq.read_table(part)
            for row in table.filter(pc.equal(table["instrument_id"], name)).to_pylist():
                day = datetime.fromtimestamp(row["ts_ns"] / 1e9, KST).strftime("%Y%m%d")
                close = row["close"] / 10 ** row["price_scale"]
                if day not in out or row["revision"] > out[day][1]:
                    out[day] = (close, row["revision"])
    return {d: v[0] for d, v in out.items()}


def _close(bar) -> float | None:
    return bar[3] if isinstance(bar, list) else None


def compare(
    cache: dict[str, list[float] | None],
    kis: dict[str, FetchOneResult],
    krx: dict[str, FetchOneResult] | None,
    lake: dict[str, float] | None,
) -> dict:
    """The day-by-day verdicts of one market (pure). ``krx`` None = no KRX key."""
    rows, differing, failed, kis_absent = [], [], [], []
    krx_missing, kis_krx_disagree, lake_disagrees = [], [], []
    for day, kis_bar in sorted(kis.items()):
        cached = cache.get(day)
        if isinstance(kis_bar, FetchFailed):
            failed.append({"date": day, "reason": kis_bar.reason})
            continue
        if kis_bar is None:
            if cached is not None:
                kis_absent.append({"date": day, "cached": cached})
            continue
        krx_bar = krx.get(day) if krx is not None else None
        if isinstance(krx_bar, FetchFailed) or (krx is not None and krx_bar is None):
            krx_missing.append({"date": day, "reason": krx_bar.reason if isinstance(krx_bar, FetchFailed) else "absent"})
            krx_bar = None
        if krx_bar is not None and not same_bar(kis_bar, krx_bar):
            kis_krx_disagree.append({"date": day, "kis": kis_bar, "krx": krx_bar})
        source, reference = ("krx", krx_bar) if krx_bar is not None else ("kis", kis_bar)
        if lake is not None and day in lake and abs(lake[day] - reference[3]) > TOLERANCE:
            lake_disagrees.append({"date": day, "reference": reference[3], "lake_close": lake[day]})
        verdict = "same" if same_bar(cached, reference) else ("missing" if cached is None else "differs")
        rows.append({"date": day, "cache": _close(cached), "kis": kis_bar[3], "krx": _close(krx_bar),
                     "lake": lake.get(day) if lake else None, "source": source, "verdict": verdict})
        if verdict != "same":
            differing.append({"date": day, "cached": cached, "reference": reference, "source": source})
    return {
        "rows": rows,
        "differing": differing,
        "failed": failed,
        "kis_absent_but_cached": kis_absent,
        "krx_checked": krx is not None,
        "krx_missing": krx_missing,
        "kis_krx_disagree": kis_krx_disagree,
        "lake_checked": lake is not None,
        "lake_disagrees": lake_disagrees,
    }


def table_lines(market: str, verdict: dict) -> list[str]:
    """The report's date × (cache · KIS · KRX · difference) table, as markdown lines."""
    lines = [f"{market} | date | cache | KIS | KRX | cache − reference | verdict",
             "---|---|---|---|---|---|---"]
    for row in verdict["rows"]:
        reference = row["krx"] if row["source"] == "krx" else row["kis"]
        delta = "" if row["cache"] is None else f"{row['cache'] - reference:+.2f}"
        lines.append(f"{market} | {row['date']} | {row['cache']} | {row['kis']} | {row['krx']} | {delta} | "
                     f"{row['verdict']}{'' if row['verdict'] == 'same' else ' (' + row['source'] + ')'}")
    return lines


def apply_revision(path: Path, idx_name: str, differing: list[dict], *, tag: str, backup: Path) -> None:
    """Back the file up, replace the differing dates, mark them, read it back (raises on mismatch)."""
    if not backup.exists():
        shutil.copy2(path, backup)
    cache = load_cache(path)
    provenance = load_provenance(path)
    failures = load_failures(path)
    for entry in differing:
        cache[entry["date"]] = list(entry["reference"])
        provenance[entry["date"]] = f"{entry['source']}-{tag}"
        failures.pop(entry["date"], None)
    save_cache(path, cache, idx_name=idx_name, failures=failures, provenance=provenance)
    again = load_cache(path)
    wrong = [e["date"] for e in differing if not same_bar(again.get(e["date"]), e["reference"])]
    if wrong:
        raise OSError(f"read-back differs for {wrong}")


def kis_factory(settings) -> FetchFactory | None:
    from stockbot.markets.kr.sources.desk_collectors import build_shared_quote_client_or_none

    client = build_shared_quote_client_or_none(settings)
    if client is None:
        return None
    return lambda market, max_date: build_kis_index_fetch_one(client, market=market, max_date=max_date)


def krx_factory(settings) -> FetchFactory | None:
    key = settings.get("KRX_OPENAPI_KEY", "") or ""
    if not key:
        return None
    import httpx

    def get_json(url: str, params: dict[str, str], headers: dict[str, str]) -> dict:
        return httpx.get(url, params=params, headers=headers, timeout=30.0).json()

    return lambda market, _max_date: build_index_fetch_one(get_json, key, market=market, idx_name=IDX_NAME[market])


def main(
    argv: list[str] | None = None,
    *,
    factory: FetchFactory | None = None,
    krx: FetchFactory | None = None,
) -> int:
    """``factory``/``krx`` replace the KIS/KRX fetches (tests); with ``factory`` given and ``krx``
    not, KRX is not read."""
    args = build_parser().parse_args(argv)
    enter_cwd(args.cwd)
    state_dir = Path(args.state_dir)
    markets = [m.strip().upper() for m in args.markets.split(",") if m.strip()]
    until = args.until or datetime.now(KST).strftime("%Y%m%d")

    def body(log: JobLog) -> int:
        if any(m not in IDX_NAME for m in markets) or args.days < 1:
            log(f"[{JOB}] usage: markets {markets} days {args.days}")
            return EXIT_USAGE
        kis_fetch, krx_fetch = factory, krx
        if kis_fetch is None:
            settings, why = producer_settings(args.env_file)
            if why:
                log(f"[{JOB}] credential file: {why}")
                return EXIT_USAGE
            kis_fetch = kis_factory(settings)
            if kis_fetch is None:
                log(f"[{JOB}] no KIS quote credential in {args.env_file} (names only checked)")
                return EXIT_USAGE
            krx_fetch = krx_factory(settings)
            if krx_fetch is None:
                log(f"[{JOB}] KRX_OPENAPI_KEY not set - KRX column left out")
        dates = calendar_dates(until, args.days - 1)
        report: dict = {"job": JOB, "mode": args.mode, "until": until, "days": args.days,
                        "generated_at": datetime.now(UTC).isoformat(), "markets": {}}
        any_failed = False
        for market in markets:
            path = index_history_cache_path(market, state_dir)
            if not Path(path).is_file():
                log(f"[{JOB}] {market}: no cache at {path}")
                return EXIT_USAGE
            kis_one = kis_fetch(market, until)
            kis = {day: kis_one(day) for day in dates}
            krx_days = None
            if krx_fetch is not None:
                krx_one = krx_fetch(market, until)
                krx_days = {day: krx_one(day) for day, bar in kis.items() if isinstance(bar, list)}
            verdict = compare(load_cache(path), kis, krx_days,
                              lake_closes(Path(args.lake_root), market, dates))
            verdict["cache"] = str(path)
            report["markets"][market] = verdict
            any_failed |= bool(verdict["failed"])
            log(f"[{JOB}] {market}: {len(verdict['differing'])} differing, {len(verdict['failed'])} KIS failed, "
                f"KRX {'read' if verdict['krx_checked'] else 'not read'} "
                f"({len(verdict['krx_missing'])} missing, {len(verdict['kis_krx_disagree'])} disagree with KIS), "
                f"lake {'read' if verdict['lake_checked'] else 'unreadable'} "
                f"({len(verdict['lake_disagrees'])} disagree), "
                f"{len(verdict['kis_absent_but_cached'])} cached but absent at KIS")
            for line in table_lines(market, verdict):
                log(f"[{JOB}]   {line}")
            for entry in verdict["failed"]:
                log(f"[{JOB}]   {market} {entry['date']} KIS fetch failed: {entry['reason']}")
        report_dir = Path(args.report_dir) if args.report_dir else state_dir / JOB
        report_dir.mkdir(parents=True, exist_ok=True)
        report_path = report_dir / f"{args.mode}-{datetime.now(UTC).strftime('%Y%m%dT%H%M%SZ')}.json"
        report_path.write_text(json.dumps(report, ensure_ascii=False, indent=1), encoding="utf-8")
        log(f"[{JOB}] report {report_path}")
        if any_failed:
            log(f"[{JOB}] a KIS fetch failed - nothing written")
            return EXIT_PROVIDER
        if args.mode == "check":
            return EXIT_OK
        for market, verdict in report["markets"].items():
            if not verdict["differing"]:
                continue
            path = Path(verdict["cache"])
            backup = path.with_name(f"{path.name}.{args.backup_suffix}")
            try:
                apply_revision(path, IDX_NAME[market], verdict["differing"], tag=args.tag, backup=backup)
            except OSError as exc:
                log(f"[{JOB}] {market}: write failed - {exc}")
                return EXIT_WRITE
            log(f"[{JOB}] {market}: {len(verdict['differing'])} dates replaced (<source>-{args.tag}), backup {backup}")
        return EXIT_OK

    return run_job(JOB, state_dir, body)


if __name__ == "__main__":
    raise SystemExit(main())
