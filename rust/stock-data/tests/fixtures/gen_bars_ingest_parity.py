"""Regenerate ``bars_ingest_parity.json`` — the bars-ingest verdicts that ``stock_data::bars_ingest``
must reproduce: the snapshot merge (``merge_with_committed``), the lineage markers (``coverage:`` ·
``bar-status:`` · ``LISTED:`` scopes and their parse), the row builder (``bars_row``: price scale and
integer ticks from exact decimals), the commit snapshot plan (``ingest_bars.snapshot_for_commit``)
and the KIS 1-minute bar assembly (``providers/kis_minute.py``: the KR cumulative-turnover chain and
the per-bar checks).

Run from the repository root with the project interpreter:

    .venv/Scripts/python.exe rust/stock-data/tests/fixtures/gen_bars_ingest_parity.py

Every value comes from calling the real Python functions of ``python/stockbot_io/normalize/bars.py``,
``python/stockbot_io/jobs/ingest_bars.py`` and ``python/stockbot_io/providers/kis_minute.py`` (the
minute pager runs against a canned quote client, so its whole collection-and-assembly path is the one
the backfill runs); nothing is re-implemented here. Error cases record the exception class and its
message text, because the messages are what job manifests carry. Decimals and floats are recorded as
text. The snapshot cases commit their "already committed" generation into a temporary lake through
``stockcore.lake_commit_bars`` and record the rows and lineage that lake read back, so the Rust side
plans from the same committed state. Deterministic: re-running on an unchanged tree rewrites the same
bytes.
"""
from __future__ import annotations

import json
import sys
import tempfile
from decimal import Decimal
from pathlib import Path
from typing import Any

ROOT = Path(__file__).resolve().parents[4]
sys.path[:0] = [str(ROOT / "python"), str(ROOT)]

import stockcore  # noqa: E402
from stockbot_io.jobs import ingest_bars as J  # noqa: E402
from stockbot_io.normalize import bars as B  # noqa: E402
from stockbot_io.providers import kis_minute as M  # noqa: E402

OUT = Path(__file__).with_name("bars_ingest_parity.json")


def row(
    instrument: str,
    ts: int,
    o: int,
    h: int,
    l: int,  # noqa: E741
    c: int,
    *,
    scale: int = 0,
    vol: int = 100,
    turn: int | None = None,
    pit: int = 1_000,
    q: str = "HEALTHY",
    src: str = "krx_openapi",
    rev: int = 0,
    market: str = "KR",
) -> dict[str, Any]:
    return dict(zip(B.BARS_COLUMNS, [instrument, market, ts, o, h, l, c, scale, vol, turn, pit, q, src, rev], strict=True))


def encode_row(r: dict[str, Any]) -> Any:
    if set(r) == set(B.BARS_COLUMNS):
        return [r[c] for c in B.BARS_COLUMNS]
    return {"dict": {k: r[k] for k in sorted(r)}}


def error_of(exc: BaseException) -> dict[str, str]:
    return {"type": type(exc).__name__, "message": str(exc)}


# ── merge ────────────────────────────────────────────────────────────────


def merge_cases() -> list[dict[str, Any]]:
    a1 = row("A", 1, 7150, 7200, 7100, 7150, turn=715_000)
    cases: list[tuple[str, list, list]] = [
        ("empty", [], []),
        ("new_only", [], [row("B", 2, 10, 12, 9, 11), row("A", 5, 1, 1, 1, 1), row("A", 1, 3, 4, 2, 3)]),
        ("reobserved_same_values", [a1], [{**a1, "pit_available_at_ns": 2_000}]),
        (
            "reobserved_other_scale",
            [a1],
            [row("A", 1, 71500, 72000, 71000, 71500, scale=1, turn=7_150_000, pit=3_000)],
        ),
        ("reobserved_other_source", [a1], [{**a1, "source_id": "kis_daily", "pit_available_at_ns": 9}]),
        (
            "correction",
            [row("A", 1, 7150, 7200, 7100, 7150)],
            [row("A", 1, 7150, 7200, 7100, 7200, pit=2_000, turn=5, q="DEGRADED")],
        ),
        (
            "correction_decimal_text",
            [
                row("F", 7, 715050, 715100, 715000, 715050, scale=2, turn=5, vol=10),
                row("G", 7, 5, 5, 5, 5, scale=8, turn=0),
                row("H", 7, 12, 13, 11, 12, scale=7, turn=0, vol=1),
                row("I", 7, -5, 1, -5, 1, scale=2, turn=-1, vol=0),
            ],
            [
                row("F", 7, 71505001, 71510000, 71500000, 71505001, scale=4, turn=500, vol=11, pit=1_001),
                row("G", 7, 6, 6, 6, 6, scale=8, turn=0, pit=1_001),
                row("H", 7, 1, 13, 1, 12, scale=7, turn=0, vol=1, pit=1_001),
                row("I", 7, -6, 1, -6, 1, scale=3, turn=None, vol=0, pit=1_001),
            ],
        ),
        (
            "correction_of_latest_revision",
            [row("A", 1, 10, 10, 10, 10), row("A", 1, 11, 11, 11, 11, rev=1, pit=2_000)],
            [row("A", 1, 10, 10, 10, 10, pit=3_000)],
        ),
        (
            "correction_and_new_mixed",
            [row("B", 1, 5, 5, 5, 5), row("A", 2, 7, 7, 7, 7), row("C", 3, 1, 2, 1, 2)],
            [
                row("C", 3, 1, 2, 1, 2, pit=5),
                row("B", 1, 6, 6, 6, 6, pit=1_500),
                row("A", 2, 8, 8, 8, 8, pit=1_500),
                row("A", 1, 9, 9, 9, 9),
                row("A", 3, 9, 9, 9, 9, src="other"),
            ],
        ),
        ("other_source_disagrees", [row("A'B", 1, 10, 10, 10, 10)], [row("A'B", 1, 11, 11, 11, 11, src="kis", pit=5_000)]),
        ("correction_not_later", [row("A", 1, 10, 10, 10, 10, pit=2_000)], [row("A", 1, 11, 11, 11, 11, pit=2_000)]),
        ("correction_earlier", [row("A", 1, 10, 10, 10, 10, pit=2_000)], [row("A", 1, 11, 11, 11, 11, pit=1_999)]),
        ("twice_in_fetch", [], [row("q\"'x", 4, 1, 1, 1, 1), row("q\"'x", 4, 1, 1, 1, 1, rev=1)]),
        ("twice_in_committed", [row("삼성", 4, 1, 1, 1, 1), row("삼성", 4, 2, 2, 2, 2)], []),
        ("twice_in_fetch_tab", [], [row("t\tz\\", 4, 1, 1, 1, 1), row("t\tz\\", 4, 2, 2, 2, 2)]),
        (
            "committed_columns",
            [{**{k: v for k, v in row("A", 1, 1, 1, 1, 1).items() if k != "turnover"}, "x": 1}],
            [],
        ),
        ("fetched_columns", [], [row("A", 1, 1, 1, 1, 1), {k: v for k, v in row("A", 2, 1, 1, 1, 1).items() if k != "quality"}]),
    ]
    out = []
    for name, committed, fetched in cases:
        case: dict[str, Any] = {
            "name": name,
            "committed": [encode_row(r) for r in committed],
            "fetched": [encode_row(r) for r in fetched],
        }
        try:
            merged = B.merge_with_committed(committed, fetched)
        except (B.BarConflictError, B.NormalizeError) as exc:
            case["error"] = error_of(exc)
        else:
            case["merged"] = {
                "rows": [encode_row(r) for r in merged.rows],
                "carried_pit_rows": merged.carried_pit_rows,
                "added_rows": merged.added_rows,
                "revised": merged.revised,
            }
        out.append(case)
    return out


# ── markers ──────────────────────────────────────────────────────────────


def marker_cases() -> dict[str, Any]:
    listed = [[], ["B", "A", "A"], ["005930"], ["삼성", "a", "Z"], ["x:y", "x"]]
    statuses = [
        ("D1", "2026-09-01", "005930", "NO_TRADE"),
        ("M1", "2026-09-01", "A:B", "MISSING"),
        ("D1", "2026-09-01", "X", "TRADED"),
        ("D1", "2026-09-01", "X", ""),
    ]
    status_out = []
    for tf, day, instrument, status in statuses:
        item: dict[str, Any] = {"args": [tf, day, instrument, status]}
        try:
            item["marker"] = B.bar_status_marker(tf, day, instrument, status)
        except B.NormalizeError as exc:
            item["error"] = error_of(exc)
        status_out.append(item)
    coverage_lists = [
        [],
        [
            "id-scheme:raw",
            "coverage:D1:2026-09-02:krx_openapi:ALL",
            "coverage:D1:2026-09-01:kis:LISTED:2:abcdef0123456789",
            "coverage:D1:2026-09-01:krx_openapi:ALL",
            "bar-status:D1:2026-09-01:MISSING:005930",
            "bar-status:D1:2026-09-01:NO_TRADE:005930",
            "bar-status:D1:2026-09-01:MISSING:005930",
            "bar-status:D1:2026-09-02:MISSING:A:B",
            "bar-status:D1:2026-09-02:NO_TRADE:Q",
            "bar-status:D1:2026-09-02:MISSING:Q",
            "krx_openapi:2026-09-01:stk_bydd_trd:00ff",
        ],
        ["coverage:D1:2026-09-01:krx"],
        ["coverage:D1::krx:ALL"],
        ["bar-status:D1:2026-09-01:TRADED:X"],
        ["bar-status:D1:2026-09-01:NO_TRADE:"],
        ["bar-status:D1:2026-09-01:NO_TRADE"],
        ["coverage:"],
    ]
    coverage_out = []
    for entries in coverage_lists:
        item = {"entries": entries}
        try:
            parsed = B.bar_coverage_of(entries)
        except B.NormalizeError as exc:
            item["error"] = error_of(exc)
        else:
            item["coverage"] = [[tf, day, [list(s) for s in sources]] for (tf, day), sources in sorted(parsed.coverage.items())]
            item["statuses"] = [[tf, day, instrument, status] for (tf, day, instrument), status in sorted(parsed.statuses.items())]
        coverage_out.append(item)
    return {
        "coverage_marker": [
            {"args": args, "marker": B.coverage_marker(*args)}
            for args in (["D1", "2026-09-01", "krx_openapi", "ALL"], ["M1", "2026-09-01", "kis", B.listed_scope(["A"])])
        ],
        "listed_scope": [{"symbols": s, "scope": B.listed_scope(s)} for s in listed],
        "bar_status_marker": status_out,
        "bar_coverage_of": coverage_out,
    }


# ── bars_row ─────────────────────────────────────────────────────────────


def bars_row_cases() -> list[dict[str, Any]]:
    specs: list[dict[str, Any]] = [
        {"prices": ["71500", "72000", "71000", "71500"], "turnover": ["int", 123_456_789]},
        {"prices": ["71500.0", "72000", "71000", "71500.00"], "turnover": None},
        {"prices": ["1.5", "1.75", "1.25", "1.5"], "turnover": ["dec", "1234.5678"]},
        {"prices": ["0.0001", "0.0002", "0.0001", "0.0002"], "turnover": ["dec", "12"]},
        {"prices": ["1E+3", "1.20E+3", "9E+2", "1000"], "turnover": ["dec", "1E+5"]},
        {"prices": ["-5", "0", "-5.5", "0"], "turnover": ["int", -1]},
        {"prices": ["1E-20", "1E-20", "1E-20", "1E-20"], "turnover": None},
        {"prices": ["0E-3", "0", "0", "0"], "turnover": ["dec", "0.000"]},
        {"prices": ["123456789.123456", "123456790", "123456789", "123456789.5"], "turnover": ["dec", "99999999999.99"]},
        {"prices": ["NaN", "1", "1", "1"], "turnover": None},
        {"prices": ["1", "Infinity", "1", "1"], "turnover": None},
        {"prices": ["1", "1", "1", "1"], "turnover": ["dec", "-Infinity"]},
        {"prices": ["1", "1", "1", None], "turnover": None},
    ]
    out = []
    for index, spec in enumerate(specs):
        prices = {
            name: Decimal(text)
            for name, text in zip(("open", "high", "low", "close"), spec["prices"], strict=True)
            if text is not None
        }
        turnover_spec = spec["turnover"]
        turnover: Any = None
        if turnover_spec is not None:
            kind, value = turnover_spec
            turnover = value if kind == "int" else Decimal(value)
        kwargs = {
            "instrument_id": f"S{index}",
            "market": "US" if index % 2 else "KR",
            "ts_ns": 1_700_000_000_000_000_000 + index,
            "prices": prices,
            "volume": 1_000 + index,
            "turnover": turnover,
            "pit_available_at_ns": 1_800_000_000_000_000_000,
            "quality": "DEGRADED" if index % 3 == 0 else "HEALTHY",
            "source_id": "kis_overseas_dailyprice",
            "revision": index % 2,
        }
        case: dict[str, Any] = {
            "instrument_id": kwargs["instrument_id"],
            "market": kwargs["market"],
            "ts_ns": kwargs["ts_ns"],
            "prices": spec["prices"],
            "volume": kwargs["volume"],
            "turnover": turnover_spec,
            "pit_available_at_ns": kwargs["pit_available_at_ns"],
            "quality": kwargs["quality"],
            "source_id": kwargs["source_id"],
            "revision": kwargs["revision"],
        }
        try:
            built = B.bars_row(**kwargs)
        except B.NormalizeError as exc:
            case["error"] = error_of(exc)
        else:
            case["row"] = encode_row(built)
        out.append(case)
    return out


# ── snapshot_for_commit ─────────────────────────────────────────────────


def snapshot_cases(lake: Path) -> list[dict[str, Any]]:
    day1, day2 = "2026-09-01", "2026-09-02"
    ts1, ts2 = B.session_open_ns("KR", day1), B.session_open_ns("KR", day2)
    raw = f"{J.ID_SCHEME_MARKER_PREFIX}{J.ID_SCHEME_RAW}"
    committed_rows = [
        row("005930", ts1, 71000, 72000, 70000, 71500, turn=1_000, pit=ts1 + 10),
        row("000660", ts1, 200000, 201000, 199000, 200500, pit=ts1 + 10),
        row("035420", ts2, 1, 1, 1, 1, pit=ts2 + 5),
    ]
    committed_lineage = [
        raw,
        "krx_openapi:2026-09-01:stk_bydd_trd:aa",
        "coverage:D1:2026-09-01:krx_openapi:ALL",
        "bar-status:D1:2026-09-02:NO_TRADE:111111",
    ]
    summary = stockcore.lake_commit_bars(
        str(lake), "KR", "D1", day1, committed_rows,
        writer_id="gen_bars_ingest_parity", source_revisions=committed_lineage, expected_prev=0,
    )
    current = int(summary["generation"])
    read = stockcore.lake_read_bars(str(lake), "KR", "D1", day1)
    scheme_lake = lake / "canonical_scheme"
    stockcore.lake_commit_bars(
        str(scheme_lake), "KR", "D1", day1, committed_rows[:1],
        writer_id="gen_bars_ingest_parity", source_revisions=["id-scheme:canonical"], expected_prev=0,
    )
    scheme_read = stockcore.lake_read_bars(str(scheme_lake), "KR", "D1", day1)
    fresh = [
        row("005930", ts2, 71500, 73000, 71000, 72500, turn=2_000, pit=ts2 + 20),
        row("111111", ts2, 10, 11, 9, 10, pit=ts2 + 20),
    ]
    rerun_rows = [{**r, "pit_available_at_ns": r["pit_available_at_ns"] + 99} for r in committed_rows if r["ts_ns"] == ts1]
    specs: list[dict[str, Any]] = [
        {
            "name": "first_generation",
            "lake": None,
            "date": day1,
            "rows": committed_rows,
            "revisions": [raw, "krx_openapi:2026-09-01:stk_bydd_trd:aa"],
            "current": None,
            "coverage": "coverage:D1:2026-09-01:krx_openapi:ALL",
            "statuses": {"222222": "MISSING", "111111": "NO_TRADE"},
            "extra_markers": ["coverage:D1:2026-09-01:krx_openapi:ALL", "z-extra"],
        },
        {
            "name": "next_day",
            "lake": "main",
            "date": day2,
            "rows": fresh,
            "revisions": [raw, "krx_openapi:2026-09-02:stk_bydd_trd:bb"],
            "current": current,
            "coverage": "coverage:D1:2026-09-02:krx_openapi:ALL",
            "statuses": {"035420": "MISSING", "111111": "MISSING", "333333": "MISSING", "444444": "NO_TRADE"},
            "extra_markers": [],
        },
        {
            "name": "rerun_idempotent",
            "lake": "main",
            "date": day1,
            "rows": rerun_rows,
            "revisions": [raw, "krx_openapi:2026-09-01:stk_bydd_trd:aa"],
            "current": current,
            "coverage": "coverage:D1:2026-09-01:krx_openapi:ALL",
            "statuses": {},
            "extra_markers": [],
        },
        {
            "name": "rerun_new_response_only",
            "lake": "main",
            "date": day1,
            "rows": rerun_rows,
            "revisions": [raw, "krx_openapi:2026-09-01:stk_bydd_trd:cc"],
            "current": current,
            "coverage": None,
            "statuses": {},
            "extra_markers": [],
        },
        {
            "name": "no_trade_on_traded",
            "lake": "main",
            "date": day1,
            "rows": [],
            "revisions": [raw],
            "current": current,
            "coverage": None,
            "statuses": {"000660": "NO_TRADE", "005930": "NO_TRADE"},
            "extra_markers": [],
        },
        {
            "name": "correction_and_no_trade_turns_traded",
            "lake": "main",
            "date": day2,
            "rows": [row("035420", ts2, 2, 2, 2, 2, pit=ts2 + 50)],
            "revisions": [raw],
            "current": current,
            "coverage": None,
            "statuses": {},
            "extra_markers": ["bar-status:D1:2026-09-02:NO_TRADE:111111"],
        },
        {
            "name": "other_source_conflict",
            "lake": "main",
            "date": day1,
            "rows": [row("005930", ts1, 1, 1, 1, 1, src="kis", pit=ts1 + 999)],
            "revisions": [raw],
            "current": current,
            "coverage": None,
            "statuses": {},
            "extra_markers": [],
        },
        {
            "name": "id_scheme_mismatch",
            "lake": "scheme",
            "date": day1,
            "rows": [],
            "revisions": [],
            "current": 1,
            "coverage": None,
            "statuses": {},
            "extra_markers": [],
        },
        {
            "name": "current_zero",
            "lake": "main",
            "date": day1,
            "rows": [],
            "revisions": [],
            "current": 0,
            "coverage": None,
            "statuses": {},
            "extra_markers": [],
        },
    ]
    roots = {"main": (lake, read), "scheme": (scheme_lake, scheme_read)}
    out = []
    for spec in specs:
        root, read_back = roots.get(spec["lake"], (lake / "never_written", None))
        case: dict[str, Any] = {
            "name": spec["name"],
            "market": "KR",
            "timeframe": "D1",
            "date": spec["date"],
            "day_ts": B.session_open_ns("KR", spec["date"]),
            "rows": [encode_row(r) for r in spec["rows"]],
            "revisions": spec["revisions"],
            "current": spec["current"],
            "id_scheme": J.ID_SCHEME_RAW,
            "coverage": spec["coverage"],
            "statuses": sorted(spec["statuses"].items()),
            "extra_markers": spec["extra_markers"],
            "committed": None
            if read_back is None or spec["current"] is None
            else {
                "generation": read_back["generation"],
                "rows": [encode_row(r) for r in read_back["rows"]],
                "source_revisions": read_back["source_revisions"],
            },
        }
        try:
            snap = J.snapshot_for_commit(
                root,
                "KR",
                "D1",
                spec["date"],
                spec["rows"],
                spec["revisions"],
                spec["current"],
                J.ID_SCHEME_RAW,
                coverage=spec["coverage"],
                statuses=spec["statuses"],
                extra_markers=spec["extra_markers"],
            )
        except (B.BarConflictError, B.NormalizeError, RuntimeError) as exc:
            case["error"] = error_of(exc)
        else:
            case["snapshot"] = {
                "rows": [encode_row(r) for r in snap.rows],
                "source_revisions": snap.source_revisions,
                "carried_pit_rows": snap.carried_pit_rows,
                "added_rows": snap.added_rows,
                "expected_prev": snap.expected_prev,
                "revised": snap.revised,
            }
        out.append(case)
    return out


# ── KIS 1-minute assembly ───────────────────────────────────────────────


class _CannedKis:
    """`KisQuoteClient.get` stand-in: hands out the next canned body."""

    def __init__(self, bodies: list[dict[str, Any]]) -> None:
        self._bodies = list(bodies)

    def get(self, path: str, tr: str, params: dict[str, str]) -> dict[str, Any]:
        return self._bodies.pop(0) if self._bodies else {"output2": []}


def _clock(start: int):
    state = {"t": start}

    def now() -> int:
        state["t"] += 1_000
        return state["t"]

    return now


def _kr_row(ymd: str, hms: str, o: str, h: str, l: str, c: str, vol: str, acml: str | None) -> dict[str, Any]:  # noqa: E741
    out = {
        "stck_bsop_date": ymd,
        "stck_cntg_hour": hms,
        "stck_oprc": o,
        "stck_hgpr": h,
        "stck_lwpr": l,
        "stck_prpr": c,
        "cntg_vol": vol,
    }
    if acml is not None:
        out["acml_tr_pbmn"] = acml
    return out


def minute_cases() -> list[dict[str, Any]]:
    from datetime import date

    ymd = "20260901"
    kr_rows = [
        _kr_row(ymd, "153000", "71,500", "71,500", "71,500", "71,500", "1000", "1,000,000,000"),
        _kr_row(ymd, "151900", "71400", "71500", "71300", "71500", "100", "928,500,000"),
        _kr_row(ymd, "151800", "71400", "71400", "71400", "71400", "0", "921,360,000"),
        _kr_row(ymd, "151700", "71300", "71400", "71300", "71400", "100", "921,360,000"),
        _kr_row(ymd, "151600", "abc", "71400", "71300", "71400", "100", "914,220,000"),
        _kr_row(ymd, "151500", "71300", "71400", "71300", "71300", "50", "907,080,000"),
        _kr_row(ymd, "151400", "71300", "71200", "71300", "71300", "10", "903,515,000"),
        _kr_row(ymd, "151300", "0", "71300", "0", "71300", "10", "902,800,000"),
        _kr_row(ymd, "151200", "71300", "71300", "71300", "71300", "10", ""),
        _kr_row(ymd, "151100", "71300", "71300", "71300", "71300", "10", "902,000,000.50"),
        _kr_row(ymd, "151000", "71300", "71300", "71300", "71300", "10", "901,287,000.5"),
        _kr_row(ymd, "150900", "71300.5", "71301", "71300", "71300.25", "2", "900,000,000"),
        _kr_row(ymd, "150800", "71300", "71300", "71300", "71300", "1.5", "899,800,000"),
        _kr_row(ymd, "150700", "71300", "71300", "71300", "71300", "", "899,700,000"),
        _kr_row(ymd, "150600", "71300", "71300", "71300", "71300", "-3", "899,600,000"),
        _kr_row(ymd, "150500", "71300", "71300", "71300", "71300", "3", None),
        _kr_row(ymd, "150400", "71300", "71300", "71300", "71300", "3", "1"),
        _kr_row(ymd, "090000", "70000", "70100", "69900", "70000", "3", "210,000"),
        _kr_row("20260831", "153000", "1", "1", "1", "1", "1", "1"),
    ]
    us_rows = []
    for ymd_us, hms, o, h, l, c, evol, eamt in [  # noqa: E741
        ("20260901", "155900", "230.10", "230.20", "230.00", "230.15", "1000", "230100.5"),
        ("20260901", "160000", "230.15", "230.20", "230.10", "230.12", "500", "115000"),
        ("20260901", "093000", "229.5000", "229.9", "229.4", "229.8", "900", ""),
        ("20260901", "093100", "229.8", "229.7", "229.6", "229.65", "10", "2296.5"),
        ("20260901", "093200", "229.8", "229.9", "229.6", "229.65", "10", "5000"),
        ("20260901", "093300", "229.8", "229.9", "229.6", "229.65", "0", "0"),
        ("20260901", "093400", "229.8", "229.9", "229.6", "229.65", "10", "x"),
        ("20260901", "092900", "229", "229", "229", "229", "10", "2290"),
        ("20260831", "155900", "228", "228", "228", "228", "10", "2280"),
    ]:
        us_rows.append({"xymd": ymd_us, "xhms": hms, "open": o, "high": h, "low": l, "last": c, "evol": evol, "eamt": eamt})
    cases = []
    kis = _CannedKis([{"output2": kr_rows}])
    history = M.KisMinuteHistory(kis, now_ns=_clock(1_800_000_000_000_000_000))  # type: ignore[arg-type]
    day = history.kr_day("005930", date(2026, 9, 1))
    cases.append(
        {
            "name": "kr_day",
            "market": "KR",
            "symbol": "005930",
            "day": "2026-09-01",
            "pages": [kr_rows],
            "result": _minute_result(day),
        }
    )
    kis = _CannedKis([{"output2": us_rows}])
    history = M.KisMinuteHistory(kis, now_ns=_clock(1_900_000_000_000_000_000))  # type: ignore[arg-type]
    days = history.us_days("AAPL", "NAS", [date(2026, 9, 1)])
    cases.append(
        {
            "name": "us_days",
            "market": "US",
            "symbol": "AAPL",
            "day": "2026-09-01",
            "pages": [us_rows],
            "result": _minute_result(days[date(2026, 9, 1)]),
        }
    )
    return cases


def _minute_result(day: Any) -> dict[str, Any]:
    return {
        "complete": day.complete,
        "rows": [encode_row(r) for r in day.rows],
        "dropped": day.dropped,
        "degraded": day.degraded,
        "lineage": day.lineage,
    }


def main() -> int:
    with tempfile.TemporaryDirectory(prefix="gen_bars_ingest_") as tmp:
        document = {
            "merge": merge_cases(),
            "markers": marker_cases(),
            "bars_row": bars_row_cases(),
            "snapshot": snapshot_cases(Path(tmp)),
            "minute": minute_cases(),
        }
    OUT.write_text(json.dumps(document, ensure_ascii=False, indent=1, sort_keys=True) + "\n", encoding="utf-8", newline="\n")
    print(f"wrote {OUT}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
