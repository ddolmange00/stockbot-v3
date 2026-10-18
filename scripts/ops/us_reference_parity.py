#!/usr/bin/env python3
"""T4.12 parity — the allowed US sources (``us_open_reference``) against the terms-barred ones they replace, on the live data. Read-only.

    C:/stock/venv-dev/Scripts/python.exe scripts/ops/us_reference_parity.py --data-root data \\
        --out <state-dir>/logs/us_reference_parity/<utc>.json [--config-root .] [--now <RFC3339>] [--gate]

Nothing under ``--data-root`` is written; every lake read is column-projected through ``CURRENT`` → manifest →
files; before each read Windows free memory must be ≥ 2.5 GB, else the run stops with what it has
(``stopped = LOW_MEMORY``, exit 4).

1. ``master`` — ``state/us_universe_master.json`` (nasdaqtrader directory, filter v4) against the master
   :func:`build_open_master` builds from ``state/symbol_dictionary.json``'s US block (the same KIS master read
   the dictionary job stores) with the liveness rule (KIS bars of the lake, SEC tickers). A listing one side
   has: old side ``KIS_CLASSIFIES_ETP`` · ``ABSENT_FROM_KIS`` · ``NEW_FILTER_DROPS:<kind>`` (``:OLD_KEPT_NONCOMMON``
   when the directory's own name says unit/warrant/…) · ``NEW_LIVENESS_DROPS:<stale|unverified>`` (``:IN_DIRECTORY``
   when the directory still lists it — the rule may be wrong there); new side ``OLD_DIRECTORY_DESCRIPTOR:<kind>``
   (the directory lists it, v4 dropped it by its name — a closed-end fund or BDC the KIS name does not tell) or
   ``ABSENT_FROM_OLD_DIRECTORY``. Exchanges of the shared listings: ``KIS_AMS_VENUE_UNSPLIT`` for
   ARCA/BATS/TXSE/IEX → AMEX, anything else unexplained.
2. ``sector`` — every old master listing: the analysis lake's ``nasdaq_screener`` snapshot sector against the SEC
   SIC sector (``sec_filers.v1`` latest read × ``config/us_sic_sector.v1.json``): same · old blank, new known · new
   unknown by cause · different, grouped by SIC (the table's assignment against the screener's — the reviewer's
   list).
3. ``cap`` — every old master listing: the screener snapshot's cap against the producer's (``sec_facts.v1`` dei
   count, or a checked weighted average, × the KIS close). The KIS session is the one whose closes match the
   screener file's ``lastsale`` (``nasdaq_screener.json`` of the snapshot's date; measured 2026-10-17: the
   10-17 file carries the 10-15 closes); the count is also compared price-free against the screener's implied
   count (``marketCap`` ÷ ``lastsale``). ``diagnostic_unchecked_wavg`` repeats it with the analysis lake's
   weighted averages taken unchecked — what an unguarded fallback would do; not the producer.
5. ``delisting`` (informational, not in the verdict) — P4's delisting evidence before (the Massive inactive list,
   stopped 2026-10-18) and after (SEC Form 25 / 25-NSE / 15-12B / 15-12G of ``sec_filings.v1`` accepted by each
   day's judging instant, and the KIS master's absence) over the latest daily reports' closes.
4. ``universe`` — the latest ``state/us_universe/US_LIQUIDITY_FLOOR@*.json`` version replayed: every candidate of
   its evidence judged again with the producer's cap as of its as-of session, knowable at its ``known_at`` (the
   ADV and the listing verdicts are the evidence's own). Before ``sec_facts.v1`` holds reads from that time the
   replay states the inputs' absence, not the source's quality.

Verdict ``CLEAN`` only when every section passes (thresholds [U], the lead's to confirm):
* master: no unexplained difference, no listing the directory calls a fund or BDC admitted, and the closed-end
  fund signals (``sec_filers`` SIC 6726, ``sec_filings`` fund-only forms — lead D1) read: every exclusion is
  counted by its signal (``closed_end_fund_excluded``);
* sector: the SIC table is ``REVIEWED`` and a sector is known for ≥ :data:`SECTOR_MIN_COVERAGE` of the master;
* cap: ≥ :data:`CAP_MIN_WITHIN` of the listings both sides know are within :data:`CAP_TOLERANCE`, the producer
  unknown for ≤ :data:`CAP_MAX_NEW_UNKNOWN` of those the screener knows;
* universe: membership flips ≤ :data:`UNIVERSE_MAX_FLIPS` of the old members.
``--gate`` exits 0 only when ``CLEAN`` (6 otherwise) — the switch's install step runs it.

Exit: 0 written (or CLEAN with --gate) · 1 usage/input · 4 stopped on low memory · 6 not clean (--gate).
"""

from __future__ import annotations

import argparse
import contextlib
import ctypes
import glob
import json
import os
import statistics
import sys
from collections import Counter, defaultdict
from collections.abc import Callable, Mapping, Sequence
from dataclasses import replace
from datetime import UTC, date, datetime, timedelta
from pathlib import Path
from typing import Any

_REPO = Path(__file__).resolve().parents[2]
if str(_REPO) not in sys.path:
    sys.path.insert(0, str(_REPO))

from stockbot.markets.us.sources import us_open_reference as o  # noqa: E402

SCHEMA = "us_reference_parity.v1"
MIN_FREE_GB = 2.5
CAP_TOLERANCE = 0.10  # [U] the count's kind and date
SHARES_TOLERANCE = 0.05  # [U]
SECTOR_MIN_COVERAGE = 0.95  # [U]
CAP_MIN_WITHIN = 0.95  # [U]
CAP_MAX_NEW_UNKNOWN = 0.05  # [U]
UNIVERSE_MAX_FLIPS = 0.01  # [U]
PRICE_MATCH = 0.001  # a close "is" the lastsale within 0.1 %
FLOOR_USD = 300_000_000.0  # stock_strategy::us_universe::US_MIN_MARKET_CAP_USD
ADV_FLOOR_USD = 10_000_000.0  # US_MIN_ADV_USD
SAMPLE = 400  # listed items per cause
OLD_SOURCE = "nasdaq_screener"
_OLD_DIRECTORY_FILES = ("nasdaqlisted.txt", "otherlisted.txt")
_OTHER_EXCHANGE = {"A": "AMEX", "N": "NYSE", "P": "ARCA", "Z": "BATS", "V": "IEX", "F": "TXSE"}
_REF_COLUMNS = (
    "instrument_id", "as_of_date", "source_id", "sector", "industry", "market_cap", "listed_shares",
    "shares_basis", "shares_as_of", "issuer_code", "available_at_ns", "ingested_at_ns", "quality", "revision",
)


class LowMemory(RuntimeError):
    pass


def free_gb() -> float:
    try:
        import psutil

        return psutil.virtual_memory().available / 2**30
    except ImportError:
        pass
    if os.name != "nt":
        return float("inf")

    class _MemStatus(ctypes.Structure):
        _fields_ = [
            ("dwLength", ctypes.c_ulong), ("dwMemoryLoad", ctypes.c_ulong), ("ullTotalPhys", ctypes.c_ulonglong),
            ("ullAvailPhys", ctypes.c_ulonglong), ("ullTotalPageFile", ctypes.c_ulonglong),
            ("ullAvailPageFile", ctypes.c_ulonglong), ("ullTotalVirtual", ctypes.c_ulonglong),
            ("ullAvailVirtual", ctypes.c_ulonglong), ("ullAvailExtendedVirtual", ctypes.c_ulonglong),
        ]

    s = _MemStatus()
    s.dwLength = ctypes.sizeof(_MemStatus)
    ctypes.windll.kernel32.GlobalMemoryStatusEx(ctypes.byref(s))  # type: ignore[attr-defined]
    return s.ullAvailPhys / 2**30


#: The memory check (replaced in tests).
FREE_GB: Callable[[], float] = free_gb


def guard(what: str) -> None:
    free = FREE_GB()
    if free < MIN_FREE_GB:
        raise LowMemory(f"{what}: free memory {free:.2f} GB < {MIN_FREE_GB} GB")


def _json(path: Path) -> Any:
    return json.loads(path.read_text(encoding="utf-8"))


def _ns(text: str) -> int:
    return int(datetime.fromisoformat(text.replace("Z", "+00:00")).timestamp() * o.NS)


def _months(day: date, n: int) -> list[str]:
    out, year, month = [], day.year, day.month
    for _ in range(n):
        out.append(f"{year:04d}-{month:02d}")
        month -= 1
        if month == 0:
            year, month = year - 1, 12
    return out


def reference_rows(analysis_root: Path, day: date, months: int = 3) -> list[dict[str, Any]]:
    """The analysis lake's US ``instrument_reference`` rows of the last ``months`` partitions."""
    rows: list[dict[str, Any]] = []
    for period in _months(day, months):
        guard(f"instrument_reference period={period}")
        table = o.read_partition(analysis_root / "instrument_reference" / "market=US" / f"period={period}", _REF_COLUMNS)
        if table is None:
            continue
        data = table.to_pydict()
        for i in range(table.num_rows):
            rows.append({k: data[k][i] for k in _REF_COLUMNS})
    return rows


def screener_snapshot(rows: list[dict[str, Any]], cutoff_ns: int) -> tuple[str | None, dict[str, dict[str, Any]]]:
    """``derive_reference``'s one snapshot of ``nasdaq_screener``: the newest as-of with a knowable row, each
    instrument's highest revision on it."""
    knowable = [
        r for r in rows
        if r["source_id"] == OLD_SOURCE and r["quality"] in ("HEALTHY", "DEGRADED")
        and int(r["ingested_at_ns"]) + 15 * 60 * o.NS <= cutoff_ns
    ]
    if not knowable:
        return None, {}
    as_of = max(str(r["as_of_date"]) for r in knowable)
    out: dict[str, dict[str, Any]] = {}
    for r in knowable:
        if str(r["as_of_date"]) != as_of:
            continue
        held = out.get(r["instrument_id"])
        if held is None or r["revision"] > held["revision"]:
            out[r["instrument_id"]] = r
    return as_of, out


def old_directory(universe_dir: Path) -> dict[str, tuple[str, str]]:
    """``symbol → (exchange, Security Name)`` of the current directory copy (read-only, for causes)."""
    out: dict[str, tuple[str, str]] = {}
    for name in _OLD_DIRECTORY_FILES:
        path = universe_dir / name
        if not path.is_file():
            continue
        lines = path.read_text(encoding="utf-8", errors="replace").splitlines()
        for line in lines[1:]:
            if not line or line.startswith("File Creation Time"):
                continue
            cols = line.split("|")
            if len(cols) < 3:
                continue
            exchange = "NASDAQ" if name == "nasdaqlisted.txt" else _OTHER_EXCHANGE.get(cols[2].strip(), "OTHER")
            out.setdefault(cols[0].strip().upper(), (exchange, cols[1].strip()))
    return out


def _descriptor_kind(name: str) -> str | None:
    from stockbot.markets.us.sources import nasdaq_universe as nu

    if nu._is_non_common_security_name(name):
        tail = name.rpartition(" - ")[2].lower()
        for kind in ("warrant", "right", "unit", "closed end fund", "notes"):
            if kind in tail:
                return kind.replace(" ", "_")
        return "special"
    return nu._non_common_listing_kind(name)


def lastsale_prices(screener_file: Mapping[str, Any] | None, as_of: str | None) -> dict[str, float]:
    if not screener_file or not as_of or str(screener_file.get("fetched_date")) != as_of.replace("-", ""):
        return {}
    out = {}
    for row in screener_file.get("rows") or []:
        try:
            price = float(str(row.get("lastsale") or "").replace("$", "").replace(",", ""))
        except ValueError:
            continue
        if price > 0:
            out[str(row.get("symbol") or "").upper().replace("/", ".")] = price
    return out


def match_session(
    closes: Mapping[str, Mapping[str, o.Close]], prices: Mapping[str, float], candidates: Sequence[str]
) -> tuple[str | None, float]:
    """The candidate session whose KIS closes equal the most ``prices`` (within :data:`PRICE_MATCH`), with the
    share of the priced symbols that match."""
    best: tuple[str | None, float] = (None, 0.0)
    if not prices:
        return best
    for session in candidates:
        hits = sum(
            1 for symbol, price in prices.items()
            if (c := (closes.get(symbol) or {}).get(session)) is not None and abs(c.close - price) / price <= PRICE_MATCH
        )
        share = hits / len(prices)
        if share > best[1]:
            best = (session, share)
    return best


# ── sections ─────────────────────────────────────────────────────────────────────────────────


def master_section(
    old_doc: Mapping[str, Any], dictionary: Mapping[str, Any], cik_map: Mapping[str, int],
    directory: Mapping[str, tuple[str, str]], live: o.Liveness, now: datetime, funds: o.FundSignals,
) -> dict[str, Any]:
    listings = o.kis_listings_from_dictionary(dictionary)
    kis = {x.symbol: x for x in listings}
    listed = frozenset(kis)
    as_of = str(((dictionary.get("markets") or {}).get("US") or {}).get("as_of") or "").replace("-", "")
    built = o.build_open_master(listings, source_date=as_of, fetched_at=now, cik_map=cik_map, live=live, funds=funds)
    new = {s["symbol"]: s for s in built.document["symbols"]}
    old = {s["symbol"]: s for s in old_doc.get("symbols") or []}
    causes: dict[str, list[dict[str, Any]]] = defaultdict(list)
    for symbol in sorted(set(old) - set(new)):
        item = kis.get(symbol)
        if item is None:
            cause = "ABSENT_FROM_KIS"
        elif item.security_type == "3":
            cause = "KIS_CLASSIFIES_ETP"
        elif symbol in built.causes:  # D1: a closed-end fund or BDC, by its signal
            cause = built.causes[symbol]
        else:
            kind = o.non_common_kind(symbol, item.name_en, venue=item.venue, listed=listed)
            if kind is None:
                cause = f"NEW_LIVENESS_DROPS:{live.verdict(symbol)}" + (":IN_DIRECTORY" if symbol in directory else "")
            else:
                name = old[symbol].get("name") or ""
                old_says = _descriptor_kind(name) or any(
                    w in name.lower() for w in ("unit", "warrant", "right", "notes", "preferred", "depositary"))
                cause = f"NEW_FILTER_DROPS:{kind}" + (":OLD_KEPT_NONCOMMON" if old_says else "")
        causes[f"old_only:{cause}"].append({
            "symbol": symbol, "old_name": old[symbol].get("name"), "kis_name": item.name_en if item else None,
            "last_kis_bar": live.last_bar.get(symbol),
        })
    for symbol in sorted(set(new) - set(old)):
        entry = directory.get(symbol)
        cause = f"OLD_DIRECTORY_DESCRIPTOR:{_descriptor_kind(entry[1]) or 'none'}" if entry else "ABSENT_FROM_OLD_DIRECTORY"
        causes[f"new_only:{cause}"].append({
            "symbol": symbol, "kis_name": new[symbol]["name"], "exchange": new[symbol]["exchange"],
            "sec_cik": cik_map.get(symbol.replace(".", "-")), "directory_name": entry[1] if entry else None,
            "last_kis_bar": live.last_bar.get(symbol),
        })
    exchanges: Counter[str] = Counter()
    unexplained = []
    for symbol in sorted(set(old) & set(new)):
        pair = (old[symbol].get("exchange"), new[symbol]["exchange"])
        if pair[0] == pair[1]:
            continue
        exchanges[f"{pair[0]}->{pair[1]}"] += 1
        if not (pair[1] == "AMEX" and pair[0] in ("ARCA", "BATS", "TXSE", "IEX")):
            unexplained.append({"symbol": symbol, "old": pair[0], "new": pair[1]})
    admitted = sum(
        len(v) for k, v in causes.items()
        if k.startswith("new_only:OLD_DIRECTORY_DESCRIPTOR:") and not k.endswith(":none")
    )
    # D1 (lead 2026-10-18): closed-end funds and BDCs leave the stock universe; the SEC signals must
    # have been read, or a fund they would name is still in.
    fund_blockers = []
    if not funds.filers_read:
        fund_blockers.append(f"{o.CAUSE_CEF} signals: sec_filers.v1 not read (SIC {o.CEF_SIC})")
    if not funds.filings_read:
        fund_blockers.append(f"{o.CAUSE_CEF} signals: sec_filings.v1 not read ({'/'.join(o.CEF_FORMS)})")
    excluded = Counter(cause.split(":", 1)[1] if ":" in cause else cause for cause in built.causes.values())
    return {
        "old": {"source": old_doc.get("source"), "filter_revision": old_doc.get("filter_revision"),
                "source_date": old_doc.get("source_date"), "count": len(old)},
        "new": {"source": built.document["source"], "filter_revision": built.document["filter_revision"],
                "source_date": built.document["source_date"], "count": len(new), "counts": built.document["counts"]},
        "both": len(set(old) & set(new)),
        "differences": {k: {"count": len(v), "items": v[:SAMPLE]} for k, v in sorted(causes.items())},
        "exchange_changes": dict(exchanges),
        "exchange_unexplained": unexplained,
        "unexplained": len(unexplained),
        "descriptor_admitted": admitted,
        "closed_end_fund_excluded": {"count": sum(excluded.values()), "by_signal": dict(excluded.most_common()),
                                     "sec_filers_read": funds.filers_read, "sec_filings_read": funds.filings_read},
        "blockers": fund_blockers + ([f"{admitted} listings the directory names as funds are admitted"] if admitted else []),
        "passes": not unexplained and admitted == 0 and not fund_blockers,
    }


def sector_section(
    symbols: list[str], screener: Mapping[str, Mapping[str, Any]], readings: Mapping[str, o.SectorReading],
    table: o.SicTable, filers_read: int,
) -> dict[str, Any]:
    tally: Counter[str] = Counter()
    unknown: Counter[str] = Counter()
    by_sic: dict[str, Counter[str]] = defaultdict(Counter)
    sic_names: dict[str, str] = {}
    samples: list[dict[str, Any]] = []
    for symbol in symbols:
        old_label = ((screener.get(symbol) or {}).get("sector") or "").strip() or None
        reading = readings[symbol]
        if reading.sector is None:
            tally["new_unknown"] += 1
            unknown[reading.cause or "?"] += 1
        elif old_label is None:
            tally["old_blank_new_known"] += 1
        elif old_label == reading.sector:
            tally["same"] += 1
        else:
            tally["different"] += 1
            by_sic[reading.sic or "?"][f"{old_label}->{reading.sector}"] += 1
            sic_names[reading.sic or "?"] = reading.sic_description or ""
            if len(samples) < SAMPLE:
                samples.append({"symbol": symbol, "sic": reading.sic, "sic_description": reading.sic_description,
                                "old": old_label, "new": reading.sector})
    coverage = (len(symbols) - tally["new_unknown"]) / len(symbols) if symbols else 0.0
    blockers = []
    if table.review_state != "REVIEWED":
        blockers.append(f"SIC table review state {table.review_state}")
    if coverage < SECTOR_MIN_COVERAGE:
        blockers.append(f"sector known for {coverage:.1%} < {SECTOR_MIN_COVERAGE:.0%} "
                        f"({o.CAUSE_FILER_NOT_READ} {unknown.get(o.CAUSE_FILER_NOT_READ, 0)})")
    return {
        "table": {"version": table.version, "review_state": table.review_state, "ranges": len(table.ranges)},
        "filers_read": filers_read,
        "listings": len(symbols),
        "tally": dict(tally),
        "new_unknown_by_cause": dict(unknown.most_common()),
        "coverage": round(coverage, 4),
        "different_by_sic": {
            sic: {"description": sic_names.get(sic), "changes": dict(c)}
            for sic, c in sorted(by_sic.items(), key=lambda kv: -sum(kv[1].values()))
        },
        "different_samples": samples,
        "blockers": blockers,
        "passes": not blockers,
    }


def _stats(values: list[float], tolerance: float) -> dict[str, Any]:
    if not values:
        return {"n": 0}
    ordered = sorted(values)
    return {"n": len(ordered), "median_abs_rel": round(statistics.median(ordered), 4),
            "p90_abs_rel": round(ordered[int(0.9 * (len(ordered) - 1))], 4),
            "within_share": round(sum(1 for v in ordered if v <= tolerance) / len(ordered), 4)}


def cap_comparison(
    symbols: list[str], screener: Mapping[str, Mapping[str, Any]], prices: Mapping[str, float],
    readings: Mapping[str, o.CapReading],
) -> dict[str, Any]:
    tally: Counter[str] = Counter()
    unknown: Counter[str] = Counter()
    by_basis: dict[str, list[float]] = defaultdict(list)
    shares_by_basis: dict[str, list[float]] = defaultdict(list)
    outs: list[dict[str, Any]] = []
    crossings: list[dict[str, Any]] = []
    for symbol in symbols:
        raw = (screener.get(symbol) or {}).get("market_cap")
        old_cap = float(raw) if isinstance(raw, (int, float)) and raw > 0 else None
        reading = readings[symbol]
        new_cap = reading.market_cap_usd
        if old_cap is None:
            tally["old_unknown_new_known" if new_cap is not None else "both_unknown"] += 1
            continue
        if new_cap is None:
            tally["new_unknown"] += 1
            unknown[(reading.cause or "?").split(":")[0]] += 1
            continue
        rel = (new_cap - old_cap) / old_cap
        basis = reading.shares_basis or "?"
        by_basis[basis].append(abs(rel))
        implied = old_cap / prices[symbol] if symbol in prices else None
        count = reading.shares / reading.depositary_ratio if reading.shares and reading.depositary_ratio else reading.shares
        shares_rel = (count - implied) / implied if implied and count else None
        if shares_rel is not None:
            shares_by_basis[basis].append(abs(shares_rel))
        tally["within" if abs(rel) <= CAP_TOLERANCE else "out_of_tolerance"] += 1
        if abs(rel) > CAP_TOLERANCE and len(outs) < SAMPLE:
            outs.append({"symbol": symbol, "old": old_cap, "new": round(new_cap, 2), "rel": round(rel, 4),
                         "shares_rel": round(shares_rel, 4) if shares_rel is not None else None, "basis": basis,
                         "shares_as_of": reading.shares_as_of, "depositary_ratio": reading.depositary_ratio,
                         "close": reading.close_usd, "lastsale": prices.get(symbol)})
        if (old_cap >= FLOOR_USD) != (new_cap >= FLOOR_USD):
            crossings.append({"symbol": symbol, "old": old_cap, "new": round(new_cap, 2), "basis": basis})
    both = tally["within"] + tally["out_of_tolerance"]
    old_known = both + tally["new_unknown"]
    within_share = tally["within"] / both if both else 0.0
    unknown_share = tally["new_unknown"] / old_known if old_known else 1.0
    return {
        "tally": dict(tally),
        "new_unknown_by_cause": dict(unknown.most_common()),
        "by_basis": {k: _stats(v, CAP_TOLERANCE) for k, v in sorted(by_basis.items())},
        "shares_vs_implied_by_basis": {k: _stats(v, SHARES_TOLERANCE) for k, v in sorted(shares_by_basis.items())},
        "out_of_tolerance": sorted(outs, key=lambda x: -abs(x["rel"])),
        "floor_crossings": crossings,
        "within_share": round(within_share, 4),
        "new_unknown_share": round(unknown_share, 4),
        "passes": both > 0 and within_share >= CAP_MIN_WITHIN and unknown_share <= CAP_MAX_NEW_UNKNOWN,
    }


def judge(cap: float | None, adv: float | None) -> str:
    """``stock_strategy::us_universe::us_floors``' order: a known failure first, then unknown, then member."""
    if cap is not None and cap < FLOOR_USD:
        return "BELOW_CAP"
    if adv is not None and adv < ADV_FLOOR_USD:
        return "BELOW_ADV"
    if cap is None or adv is None:
        return "NOT_READY"
    return "MEMBER"


def universe_section(
    version: Mapping[str, Any] | None, evidence: list[dict[str, Any]] | None,
    readings: Mapping[str, o.CapReading] | None, facts_read: bool,
) -> dict[str, Any]:
    if version is None or evidence is None or readings is None:
        return {"status": "NOT_RUN", "cause": "no universe version with evidence", "passes": False}
    flips: dict[str, list[dict[str, Any]]] = defaultdict(list)
    old_members = new_members = 0
    for row in evidence:
        symbol, old = row["instrument_id"], row["verdict"]
        if old in ("UNSUPPORTED_EXCHANGE", "NOT_COMMON"):
            continue
        reading = readings.get(symbol)
        new = judge(reading.market_cap_usd if reading else None, row.get("adv20_usd"))
        old_members += old == "MEMBER"
        new_members += new == "MEMBER"
        if old != new:
            flips[f"{old}->{new}"].append({
                "symbol": symbol, "old_cap": row.get("market_cap_usd"),
                "new_cap": round(reading.market_cap_usd, 2) if reading and reading.market_cap_usd else None,
                "cause": reading.cause if reading else "NO_READING", "basis": reading.shares_basis if reading else None,
                "adv20_usd": row.get("adv20_usd"),
            })
    member_flips = sum(len(v) for k, v in flips.items() if k.startswith("MEMBER->") or k.endswith("->MEMBER"))
    share = member_flips / old_members if old_members else 1.0
    return {
        "version": version.get("version"), "as_of": version.get("as_of"), "known_at": version.get("known_at"),
        "rule": version.get("rule"), "old_members": old_members, "new_members": new_members,
        "member_flips": member_flips, "member_flip_share": round(share, 4),
        "flips": {k: {"count": len(v), "items": v[:SAMPLE]} for k, v in sorted(flips.items())},
        "availability": None if facts_read else (
            f"{o.CAUSE_FACTS_NOT_READ}: sec_facts.v1 held no read at known_at — the replay states the inputs' "
            "absence at that instant, not the source's quality"),
        "passes": facts_read and share <= UNIVERSE_MAX_FLIPS,
    }


def _sec_tickers(folder: Path) -> dict[str, str]:
    """An archive day's SEC ``company_tickers`` as P4 reads it: ledger ticker (``.``) → CIK (10 digits)."""
    import gzip

    path = folder / "company_tickers.json.gz"
    if not path.is_file():
        return {}
    doc = json.loads(gzip.decompress(path.read_bytes()))
    return {str(r["ticker"]).replace("-", "."): f"{int(r['cik_str']):010d}"
            for r in doc.values() if isinstance(r, dict) and r.get("ticker") and isinstance(r.get("cik_str"), int)}


def _judged_at(folder: Path) -> int | None:
    """The day's judging instant as P4 takes it: the archive manifest's newest receipt."""
    try:
        manifest = _json(folder / "manifest.json")
    except (OSError, ValueError):
        return None
    received = [int(s["received_at_ns"]) for s in manifest.get("sources") or [] if isinstance(s, dict) and s.get("received_at_ns")]
    return max(received) if received else None


def delisting_section(state: Path, analysis: Path, dictionary: Mapping[str, Any], days: int = 10) -> dict[str, Any]:
    """P4's delisting evidence before (the Massive inactive list, stopped 2026-10-18) and after (SEC withdrawal
    filings of ``sec_filings.v1`` accepted by each day's judging instant; the KIS master's absence) over the
    latest ``days`` daily reports. The KIS read is today's — for past days it is not the day's (P4 would not use
    it; it is shown as what the master says now)."""
    from stockbot.markets.us.sources.us_open_reference import kis_listings_from_dictionary

    reports = sorted((state / "symbol_master" / "us_daily").glob("*.json"))[-days:]
    archive = state / "us_identity" / "archive"
    us = ((dictionary.get("markets") or {}).get("US") or {}) if isinstance(dictionary, Mapping) else {}
    kis_now = {x.symbol.replace("/", ".").replace("-", ".") for x in kis_listings_from_dictionary(dictionary)}
    out_days = []
    totals: Counter[str] = Counter()
    sec_read = None
    for path in reports:
        report = _json(path)
        day = str(report.get("date"))
        folder = archive / f"date={day}"
        judged = _judged_at(folder)
        tickers = {**_sec_tickers(folder)}
        previous = sorted(p for p in archive.glob("date=*") if p.name < f"date={day}")
        if previous:
            tickers = {**_sec_tickers(previous[-1]), **tickers}
        guard(f"sec_filings for {day}")
        found = o.sec_withdrawals(analysis, judged, date.fromisoformat(day) - timedelta(days=o.WITHDRAWAL_LOOKBACK_DAYS)) if judged else None
        sec_read = sec_read or found is not None
        closes = [i for i in report.get("items") or [] if i.get("closes_window")]
        rows = []
        for item in closes:
            ticker = str(item.get("ticker"))
            basis = str(item.get("basis"))
            massive = basis == "MASSIVE" or "massive:" in str(item.get("evidence") or "")
            cik = tickers.get(ticker)
            filing = (found or {}).get(cik) if cik else None
            after_sec = "SEC_FILING" if filing else "SEC_FILINGS_NOT_READ" if found is None else "NO_SEC_FILING"
            after_kis = "LISTED" if ticker in kis_now else "ABSENT"
            totals[f"before:{basis}"] += 1
            if massive:
                totals[f"massive_closes_after_sec:{after_sec}"] += 1
                totals[f"massive_closes_kis_now:{after_kis}"] += 1
            rows.append({"ticker": ticker, "kind": item.get("kind"), "basis_before": basis, "evidence_before": item.get("evidence"),
                         "cik": cik, "sec_filing": filing.__dict__ if filing else None,
                         "after_sec": after_sec, "after_kis_now": after_kis})
        out_days.append({"date": day, "judged_at_ns": judged, "inactive_source": report.get("inactive_source"),
                         "sec_filings_read": found is not None, "withdrawal_ciks": len(found or {}), "closes": rows,
                         "pending_absence": len(report.get("pending_absence") or [])})
    lists = sorted((state / "us_identity" / "lists").glob("date=*"))
    return {
        "before": {"source": "Massive inactive list (lists/date=<D>/inactive.parquet), stopped 2026-10-18",
                   "list_days": [p.name.split("=", 1)[1] for p in lists][-days:]},
        "after": {"sec": "sec_filings.v1 " + ("read" if sec_read else "absent — SEC_FILINGS_NOT_READ (the stock-filings sec-filings backfill has not run)"),
                  "forms": list(o.WITHDRAWAL_FORMS), "lookback_days": o.WITHDRAWAL_LOOKBACK_DAYS,
                  "kis": {"fetched_at_utc": us.get("fetched_at_utc"), "listed": len(kis_now),
                          "note": "today's KIS read: P4 uses a read only for its own day (36 h); for the past days below it is what the master says now"}},
        "totals": dict(sorted(totals.items())),
        "days": out_days,
    }


def latest_version(universe_dir: Path) -> tuple[dict[str, Any] | None, list[dict[str, Any]] | None]:
    versions = sorted(universe_dir.glob("US_LIQUIDITY_FLOOR@*.json"))
    if not versions:
        return None, None
    doc = _json(versions[-1])
    stem = versions[-1].name[: -len(".json")]
    evidence = sorted(universe_dir.glob(f"{stem}.*.evidence.parquet"))
    if not evidence:
        return doc, None
    import pyarrow.parquet as pq

    guard("universe evidence")
    table = pq.ParquetFile(evidence[-1]).read(columns=["instrument_id", "verdict", "adv20_usd", "market_cap_usd"])
    data = table.to_pydict()
    return doc, [{k: data[k][i] for k in data} for i in range(table.num_rows)]


def compact_docs(sec_facts_dir: Path) -> list[dict[str, Any]]:
    docs = []
    for path in glob.glob(str(sec_facts_dir / "*.json")):
        if os.path.basename(path).startswith("_"):
            continue
        try:
            docs.append(_json(Path(path)))
        except (OSError, ValueError):
            continue
    return docs


# ── run ──────────────────────────────────────────────────────────────────────────────────────


def run(data_root: Path, config_root: Path, now: datetime) -> dict[str, Any]:
    state = data_root / "state"
    analysis = data_root / "lake" / "analysis"
    canonical = data_root / "lake" / "canonical"
    universe_dir = data_root / "us" / "observe" / "universe"
    now_ns = int(now.timestamp() * o.NS)
    report: dict[str, Any] = {
        "schema": SCHEMA, "generated_at_utc": now.astimezone(UTC).isoformat(), "data_root": str(data_root),
        "thresholds": {
            "cap_tolerance": CAP_TOLERANCE, "shares_tolerance": SHARES_TOLERANCE,
            "sector_min_coverage": SECTOR_MIN_COVERAGE, "cap_min_within": CAP_MIN_WITHIN,
            "cap_max_new_unknown": CAP_MAX_NEW_UNKNOWN, "universe_max_flips": UNIVERSE_MAX_FLIPS,
            "shares_max_age_days": o.SHARES_MAX_AGE_DAYS, "wavg_check_tolerance": o.WAVG_CHECK_TOLERANCE,
            "class_price_ratio_max": o.CLASS_PRICE_RATIO_MAX, "split_jump_ratio": o.SPLIT_JUMP_RATIO,
            "stale_sessions": o.STALE_SESSIONS, "min_free_gb": MIN_FREE_GB,
        },
        "stopped": None,
    }
    try:
        old_doc = _json(state / "us_universe_master.json")
        dictionary = _json(state / "symbol_dictionary.json")
        cik_map = {str(k).upper(): int(v) for k, v in (_json(state / "us_cik_map.json").get("map") or {}).items()
                   if isinstance(v, int)}
        table = o.load_sic_table(config_root / o.SIC_TABLE_FILE, config_root / o.TAXONOMY_FILE)
        symbols = sorted({s["symbol"] for s in old_doc.get("symbols") or []})
        names = {x.symbol: x.name_en for x in o.kis_listings_from_dictionary(dictionary)}

        guard("canonical bars")
        closes = o.kis_closes(canonical, now_ns)
        live = o.liveness(closes, cik_map)
        guard("sec_filers / sec_filings for the closed-end fund signals")
        funds = o.fund_signals(analysis, now_ns)
        report["master"] = master_section(old_doc, dictionary, cik_map, old_directory(universe_dir), live, now, funds)

        guard("sec_filers")
        filers = o.latest_filer_reads(analysis, now_ns)
        cik_of = o.cik_lookup(cik_map, symbols)
        rows = reference_rows(analysis, now.astimezone(o.ET).date())
        screener_as_of, screener = screener_snapshot(rows, now_ns)
        report["sector"] = sector_section(symbols, screener, o.sector_readings(symbols, cik_of, filers, table), table, len(filers))
        report["sector"]["screener_as_of"] = screener_as_of

        guard("sec_facts")
        counts = o.sec_facts_counts(analysis, now_ns)
        guard("SEC compact documents")
        wavg = o.wavg_from_rows(rows, now_ns)
        for symbol, facts in o.wavg_from_compact_docs(compact_docs(data_root / "us" / "observe" / "sec_facts"), now_ns).items():
            wavg.setdefault(symbol, []).extend(facts)
        counts.wavg = wavg
        screener_file = None
        with contextlib.suppress(OSError, ValueError):
            screener_file = _json(universe_dir / "nasdaq_screener.json")
        prices = lastsale_prices(screener_file, screener_as_of)
        sessions = o.market_sessions(closes)
        candidates = [s for s in sessions if screener_as_of is None or s <= screener_as_of][-5:]
        session, share = match_session(closes, prices, candidates)
        session = session or (candidates[-1] if candidates else "")
        cap = {
            "screener_as_of": screener_as_of, "session": session, "session_match_share": round(share, 4),
            "tolerance": CAP_TOLERANCE, "shares_tolerance": SHARES_TOLERANCE,
            "facts_read": counts.facts_read, "dei_instruments": len(counts.dei),
            **cap_comparison(symbols, screener, prices, o.cap_readings(symbols, session, closes, counts, cik_of=cik_of, names=names)),
        }
        unchecked = replace(counts, facts_read=True, implied={s: {f.as_of: f.value for f in v if f.as_of} for s, v in wavg.items()})
        cap["diagnostic_unchecked_wavg"] = cap_comparison(
            symbols, screener, prices, o.cap_readings(symbols, session, closes, unchecked, cik_of=cik_of, names=names))
        cap["diagnostic_unchecked_wavg"]["note"] = (
            "the analysis lake's weighted averages taken without the NI/EPS check (each one 'confirms' itself) — what an "
            "unguarded fallback would publish; not the producer")
        cap["diagnostic_unchecked_wavg"].pop("passes")
        report["cap"] = cap

        version, evidence = latest_version(state / "us_universe")
        replay, facts_then = None, False
        if version is not None and evidence is not None:
            known_at = _ns(str(version["known_at"]))
            guard("canonical bars at the version's known_at")
            v_closes = o.kis_closes(canonical, known_at)
            v_counts = o.sec_facts_counts(analysis, known_at)
            v_counts.wavg = o.wavg_from_rows(rows, known_at)
            facts_then = v_counts.facts_read
            candidates_v = [r["instrument_id"] for r in evidence]
            replay = o.cap_readings(candidates_v, str(version["as_of"]), v_closes, v_counts,
                                    cik_of=o.cik_lookup(cik_map, candidates_v), names=names)
        report["universe"] = universe_section(version, evidence, replay, facts_then)
        # Informational (P4 is not behind the reference switch): Massive stopped 2026-10-18.
        report["delisting"] = delisting_section(state, analysis, dictionary)
    except LowMemory as exc:
        report["stopped"] = f"LOW_MEMORY: {exc}"
    names_ = ("master", "sector", "cap", "universe")
    sections = [report.get(k) for k in names_]
    clean = report["stopped"] is None and all(isinstance(s, dict) and s.get("passes") for s in sections)
    report["verdict"] = "CLEAN" if clean else "NOT_CLEAN"
    report["failing_sections"] = [k for k, s in zip(names_, sections, strict=True) if not (isinstance(s, dict) and s.get("passes"))]
    return report


def main(argv: list[str] | None = None, *, now: datetime | None = None) -> int:
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("--data-root", required=True)
    p.add_argument("--out", required=True, help="report file (outside the lake; parent created)")
    p.add_argument("--config-root", default=str(_REPO), help="the tree whose config/ holds the SIC table")
    p.add_argument("--now", default=None, help="RFC 3339 cutoff (default: the clock)")
    p.add_argument("--gate", action="store_true", help="exit 0 only when CLEAN")
    args = p.parse_args(argv)
    moment = now or (datetime.fromisoformat(args.now.replace("Z", "+00:00")) if args.now else datetime.now(UTC))
    data_root = Path(args.data_root)
    if not (data_root / "state").is_dir():
        print(f"no state dir under {data_root}", file=sys.stderr)
        return 1
    out = Path(args.out).resolve()
    if (data_root / "lake").resolve() in out.parents:
        print("--out must be outside the lake", file=sys.stderr)
        return 1
    try:
        report = run(data_root, Path(args.config_root), moment)
    except (o.OpenReferenceError, OSError, ValueError, KeyError) as exc:
        print(f"input: {type(exc).__name__}: {exc}", file=sys.stderr)
        return 1
    out.parent.mkdir(parents=True, exist_ok=True)
    tmp = out.with_name(out.name + ".tmp")
    tmp.write_text(json.dumps(report, ensure_ascii=False, indent=1, default=str), encoding="utf-8")
    os.replace(tmp, out)
    print(f"{report['verdict']} failing={report['failing_sections']} stopped={report['stopped']} → {out}")
    if report["stopped"]:
        return 4
    if args.gate and report["verdict"] != "CLEAN":
        return 6
    return 0


if __name__ == "__main__":
    sys.exit(main())
