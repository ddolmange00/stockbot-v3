"""Regenerate ``kr_derive_parity.json`` — the two KR market-context derivations that
``stock_data::kr_derive`` must reproduce: the KOSPI 52-week new highs / new lows count
(``python/stockbot_io/derive/kr_highs_lows.py`` ``derive_rows``) and the KOSPI fear & greed index
(``python/stockbot_io/derive/kr_fear_greed.py`` ``derive``).

Run from the repository root with the project interpreter:

    .venv/Scripts/python.exe rust/stock-data/tests/fixtures/gen_kr_derive_parity.py

Every value comes from calling the real Python functions; nothing is re-implemented here. The
highs/lows scenarios commit a synthetic KR ``D1`` history into a temporary lake through
``stockcore.lake_commit_bars`` (so the derivation reads it the way the job does) and record, per
month partition, the rows and lineage the lake read back. The fear & greed scenarios are synthetic
``features`` rows over real XKRX sessions (gaps, late daily inputs, value-less rows, committed
versus incoming duplicates, live intraday rows). Session opens come from the exchange calendar and
are recorded beside each scenario. Floats are recorded as ``repr`` text so the Rust side compares
bit for bit. Deterministic: seeded generators, re-running on an unchanged tree rewrites the same
bytes.
"""
from __future__ import annotations

import json
import random
import sys
import tempfile
from datetime import date
from decimal import Decimal
from pathlib import Path
from typing import Any

ROOT = Path(__file__).resolve().parents[4]
sys.path[:0] = [str(ROOT / "python"), str(ROOT)]

import stockcore  # noqa: E402
from stockbot_io.derive import kr_fear_greed as FG  # noqa: E402
from stockbot_io.derive import kr_highs_lows as HL  # noqa: E402
from stockbot_io.normalize import bars as B  # noqa: E402
from stockbot_io.normalize.sessions import exchange_sessions  # noqa: E402
from stockbot_io.providers.kr.krx_market_context import BoardQuote  # noqa: E402

OUT = Path(__file__).with_name("kr_derive_parity.json")
FEATURE_COLUMNS = (
    "instrument_id",
    "ts_ns",
    "feature_id",
    "feature_version",
    "value_kind",
    "value",
    "value_raw",
    "value_scale",
    "sample_n",
    "confidence",
    "available_at_ns",
    "quality",
)


def fnum(value: Any) -> Any:
    return repr(value) if isinstance(value, float) else value


def encode_feature(row: dict[str, Any]) -> list[Any]:
    return [fnum(row.get(c)) for c in FEATURE_COLUMNS]


def kr_days(start: date, end: date) -> list[date]:
    return [day for day, _close in exchange_sessions("KR", start, end)]


# ── 52-week highs / lows ─────────────────────────────────────────────────


def _bar(code: str, day: date, high: int, low: int, close: int, *, source: str = "krx_openapi", revision: int = 0):
    ts = B.session_open_ns("KR", day.isoformat())
    open_ = min(max(close, low), high)
    return dict(
        zip(
            B.BARS_COLUMNS,
            [code, "KR", ts, open_, high, low, close, 0, 1_000, None, ts + 3_600_000_000_000, "HEALTHY", source, revision],
            strict=True,
        )
    )


def build_history(lake: Path, days: list[date], *, uncovered: set[date] = frozenset(), first: date | None = None):
    """Commit a synthetic KR board history; return the per-partition read-back."""
    rng = random.Random(20261003)
    by_month: dict[str, list[dict[str, Any]]] = {}
    lineage: dict[str, set[str]] = {}
    paths: dict[str, int] = {}
    for code, base in (("000010", 10_000), ("000020", 50_000), ("000030", 7_000), ("000050", 3_000),
                       ("000060", 20_000), ("000080", 900), ("000090", 15_000)):
        paths[code] = base
    for day in days:
        if first is not None and day < first:
            continue
        month = day.replace(day=1).isoformat()
        rows = by_month.setdefault(month, [])
        marks = lineage.setdefault(month, {"id-scheme:raw"})
        marks.add(f"krx_openapi:{day.isoformat()}:stk_bydd_trd:{day.toordinal():x}")
        if day not in uncovered:
            marks.add(B.coverage_marker("D1", day.isoformat(), "krx_openapi", B.COVERAGE_SCOPE_ALL))
        rows.append(_bar("KOSPI", day, 2600, 2500, 2550, source="kis_index"))
        for code in sorted(paths):
            if code == "000040" or (code == "000090" and day < date(2026, 6, 1)):
                continue
            close = paths[code]
            step = rng.randint(-3, 3) * max(1, close // 200)
            if code == "000050" and day == date(2026, 3, 3):
                step = close // 2  # a +50% jump (a corporate action on raw prices)
            close = max(100, close + step)
            paths[code] = close
            high = close + rng.randint(0, 3) * max(1, close // 400)
            low = max(1, close - rng.randint(0, 3) * max(1, close // 400))
            rows.append(_bar(code, day, high, low, close))
            if code == "000080" and day.day % 7 == 0:
                rows.append(_bar(code, day, high + 50, low, close, revision=1))
        if day.day == 15:
            rows.append(_bar("000070", day, 500, 400, 450, source="kis_us_daily_history"))
    read: dict[str, Any] = {}
    for month in sorted(by_month):
        stockcore.lake_commit_bars(
            str(lake), "KR", "D1", month, by_month[month],
            writer_id="gen_kr_derive_parity", source_revisions=sorted(lineage[month]), expected_prev=0,
        )
        back = stockcore.lake_read_bars(str(lake), "KR", "D1", month)
        read[month] = {
            "generation": back["generation"],
            "rows": [[r[c] for c in B.BARS_COLUMNS] for r in back["rows"]],
            "source_revisions": back["source_revisions"],
        }
    return read, paths


def quotes_for(day: date, last: dict[str, int]) -> list[BoardQuote]:
    def quote(code: str, high: int, low: int, close: int, base: int | None = None) -> BoardQuote:
        base = close if base is None else base
        return BoardQuote(code, Decimal(high), Decimal(low), Decimal(close), Decimal(close - base))

    return [
        quote("000010", 10**7, 1, last["000010"], last["000010"]),
        quote("000020", last["000020"], 1, last["000020"], last["000020"]),
        quote("000030", last["000030"], last["000030"], last["000030"], last["000030"]),
        quote("000040", 100, 90, 95),
        quote("000050", last["000050"], last["000050"], last["000050"], last["000050"]),
        quote("000060", last["000060"], last["000060"], last["000060"] + 7, last["000060"] + 5),
        quote("000070", 500, 400, 450, 450),
        quote("000080", 2, 1, last["000080"], last["000080"]),
        BoardQuote("000090", Decimal("16000.5"), Decimal("1"), Decimal("15000"), Decimal("0.0")),
    ]


def highs_lows_scenarios(tmp: Path) -> list[dict[str, Any]]:
    days = kr_days(date(2025, 8, 1), date(2026, 9, 29))
    out = []
    for name, kwargs in (
        ("covered", {}),
        ("uncovered_day", {"uncovered": {date(2026, 2, 10)}}),
        ("short_reach", {"first": date(2025, 10, 1)}),
    ):
        lake = tmp / f"hl_{name}"
        read, last = build_history(lake, days, **kwargs)
        quotes_by_day = {
            "2026-09-22": [],
            "2026-09-23": quotes_for(date(2026, 9, 23), last),
            "2026-09-29": quotes_for(date(2026, 9, 29), last),
            "2026-09-30": quotes_for(date(2026, 9, 30), last),
        }
        now_ns = 1_790_000_000_000_000_000
        report = HL.derive_rows(lake, quotes_by_day, now_ns)
        out.append(
            {
                "name": name,
                "partitions": read,
                "quotes_by_day": {
                    day: [[q.symbol, str(q.high), str(q.low), str(q.close), str(q.change)] for q in quotes]
                    for day, quotes in quotes_by_day.items()
                },
                "now_ns": now_ns,
                "session_open": {day: B.session_open_ns("KR", day) for day, quotes in quotes_by_day.items() if quotes},
                "rows": [encode_feature(r) for r in report.rows],
                "skipped": report.skipped,
            }
        )
    return out


# ── fear & greed ─────────────────────────────────────────────────────────


def _frow(feature_id: str, ts: int, *, value: float | None = None, raw: int | None = None, scale: int | None = None,
          quality: str | None = None, version: str = "1.0.0", instrument: str = "MKT:KR") -> dict[str, Any]:
    present = value is not None or raw is not None
    return {
        "instrument_id": instrument,
        "ts_ns": ts,
        "feature_id": feature_id,
        "feature_version": version,
        "value_kind": "STAT" if raw is None else "QTY",
        "value": value,
        "value_raw": raw,
        "value_scale": scale,
        "sample_n": 1 if present else None,
        "confidence": None,
        "available_at_ns": ts + 1,
        "quality": quality or ("HEALTHY" if present else "MISSING"),
    }


def fear_greed_inputs(seed: int, days: list[date], *, krx_from: int, pcr_from: int, late_tail: int,
                      gap_rate: float) -> tuple[list[dict[str, Any]], dict[str, int]]:
    rng = random.Random(seed)
    rows: list[dict[str, Any]] = []
    opens = {}
    kospi, vk, etf = 2500.0, 18.0, 100.0
    n = len(days)
    for i, day in enumerate(days):
        ts = B.session_open_ns("KR", day.isoformat())
        opens[day.isoformat()] = ts
        kospi *= 1 + rng.gauss(0, 0.01)
        vk = max(8.0, vk * (1 + rng.gauss(0, 0.05)))
        etf *= 1 + rng.gauss(0, 0.003)
        late = i >= n - late_tail

        def gap() -> bool:
            return rng.random() < gap_rate

        if not gap():
            if i % 5 == 0:
                rows.append(_frow("kr_mkt_kospi", ts, raw=round(kospi * 100), scale=2, version="1.0.0"))
            else:
                rows.append(_frow("kr_mkt_kospi", ts, value=round(kospi, 2)))
        if not gap():
            rows.append(_frow("kr_mkt_vkospi", ts, value=round(vk, 2)))
        if i % 37 == 0:
            rows.append(_frow("kr_mkt_vkospi", ts, quality="MISSING"))
        if not gap():
            rows.append(_frow("kr_mkt_ktb10y_etf", ts, raw=round(etf * 10), scale=1))
        if not gap() and not (late and i % 2 == 0):
            adv, dec = rng.randint(0, 10**9), rng.randint(0, 10**9)
            if i % 41 == 0:
                adv = dec = 0
            rows.append(_frow("kr_breadth_kospi_adv_volume_close", ts, raw=adv, scale=0))
            rows.append(_frow("kr_breadth_kospi_dec_volume_close", ts, raw=dec, scale=0))
        if i >= krx_from and not gap() and not late:
            highs, lows = rng.randint(0, 80), rng.randint(0, 80)
            if i % 13 == 0:
                highs = lows = 0
            rows.append(_frow("kr_breadth_kospi_high52w_close", ts, raw=highs, scale=0))
            rows.append(_frow("kr_breadth_kospi_low52w_close", ts, raw=lows, scale=0))
        if i >= pcr_from and not gap() and not (late and i % 3 == 0):
            rows.append(_frow("kr_opt_k200_put_call", ts, value=round(rng.uniform(0.5, 1.5), 4)))
        if not gap() and not (late and i == n - 1):
            aa = round(rng.uniform(3.0, 5.0), 3)
            rows.append(_frow("kr_rate_corp_aa_3y", ts, value=aa))
            rows.append(_frow("kr_rate_corp_bbb_3y", ts, value=round(aa + rng.uniform(5.5, 6.5), 3)))
        if i % 97 == 3:
            rows.append(_frow(FG.DAILY_ID, ts, value=50.0, version=FG.DERIVED_VERSION))
        if i % 89 == 5:
            rows.append(_frow(FG.DAILY_ID, ts, value=40.0, version="2.1.0"))
        if i % 53 == 0:
            rows.append(_frow("kr_mkt_kospi", ts, value=1.0, instrument="MKT:US"))
    return rows, opens


def live_rows(day: date, *, kospi: bool = True, vkospi: bool = True, etf: bool = True) -> list[dict[str, Any]]:
    base = B.session_open_ns("KR", day.isoformat())
    out = []
    for minute, k, v, e in ((5, 2550.5, 17.9, 101.2), (65, 2561.25, 17.5, 101.1), (35, 2549.0, 18.2, 101.3)):
        ts = base + minute * 60 * 1_000_000_000
        if kospi:
            out.append(_frow("kr_mkt_kospi_last", ts, value=k))
        if vkospi:
            out.append(_frow("kr_mkt_vkospi_last", ts, value=v))
        if etf:
            out.append(_frow("kr_mkt_ktb10y_etf_last", ts, raw=round(e * 100), scale=2))
    out.append(_frow("kr_mkt_kospi_last", base + 99 * 60 * 1_000_000_000, quality="MISSING"))
    return out


def fear_greed_scenarios() -> list[dict[str, Any]]:
    all_days = kr_days(date(2024, 5, 1), date(2026, 9, 30))
    history = all_days[:-1]
    today = all_days[-1]
    scenarios = []
    specs = [
        ("full_with_live", 1, history, {"krx_from": 60, "pcr_from": 10, "late_tail": 3, "gap_rate": 0.02}, {}),
        ("krx_not_started", 2, history[-420:], {"krx_from": 10**9, "pcr_from": 200, "late_tail": 0, "gap_rate": 0.01}, {"vkospi": False}),
        ("short_history", 3, history[-150:], {"krx_from": 20, "pcr_from": 0, "late_tail": 2, "gap_rate": 0.0}, {"etf": False}),
        ("no_live", 4, history[-400:], {"krx_from": 100, "pcr_from": 50, "late_tail": 8, "gap_rate": 0.05}, None),
        ("live_without_kospi", 5, history[-300:], {"krx_from": 0, "pcr_from": 0, "late_tail": 1, "gap_rate": 0.0}, {"kospi": False}),
    ]
    for name, seed, days, kw, live_kw in specs:
        rows, opens = fear_greed_inputs(seed, days, **kw)
        split = max(0, len(rows) - 60)
        committed, incoming = rows[:split], rows[split:]
        # Same instant, different value: the committed (first-received) one wins.
        dup = dict(committed[-1])
        if dup["value"] is not None:
            dup["value"] = dup["value"] + 1.0
        incoming.insert(0, dup)
        if live_kw is not None:
            incoming.extend(live_rows(today, **live_kw))
        opens[today.isoformat()] = B.session_open_ns("KR", today.isoformat())
        now_ns = 1_790_100_000_000_000_000
        report = FG.derive(committed, incoming, now_ns)
        scenarios.append(
            {
                "name": name,
                "committed": [encode_feature(r) for r in committed],
                "incoming": [encode_feature(r) for r in incoming],
                "now_ns": now_ns,
                "session_open": dict(sorted(opens.items())),
                "rows": [encode_feature(r) for r in report.rows],
                "skipped": report.skipped,
            }
        )
    return scenarios


def main() -> int:
    with tempfile.TemporaryDirectory(prefix="gen_kr_derive_") as tmp:
        document = {
            "highs_lows": highs_lows_scenarios(Path(tmp)),
            "fear_greed": fear_greed_scenarios(),
        }
    OUT.write_text(json.dumps(document, ensure_ascii=False, sort_keys=True, separators=(",", ":")) + "\n",
                   encoding="utf-8", newline="\n")
    print(f"wrote {OUT}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
