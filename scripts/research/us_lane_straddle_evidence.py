"""DAT-30 — `symbols us-history` 보고서의 lane_straddles(한 레인 = 두 증권) 마다 봉 증거(읽기 전용, 키 없음).

    python -m scripts.research.us_lane_straddle_evidence --report <dir>/symbols_us_history_report.v1.json \\
        [--lake data/lake/canonical] [--out <dir>/lane_straddle_evidence.csv]

각 straddle 의 인수인계 지점(앞 보유자 끝 · 뒤 보유자 시작)마다 레인 ``bars/market=US/tf=D1`` 의 그 티커 봉에서:
그 앞 마지막 봉 날짜·뒤 첫 봉 날짜·그 사이 달력일·두 봉의 종가 비(뒤/앞). 공백이 길거나 종가가 크게 뛰면 레인이
정말 두 증권을 이은 것이다(리드가 나눌지 자를지 판단).
"""

from __future__ import annotations

import argparse
import csv
import glob
import json
import re
from datetime import UTC, date, datetime
from itertools import pairwise
from pathlib import Path

import pyarrow.compute as pc
import pyarrow.dataset as ds

SPAN = re.compile(r"(US-\d{9}) \[(\d{4}-\d{2}-\d{2})\.\.(\d{4}-\d{2}-\d{2}|open)\]")


def bars_of(lake: Path, tickers: set[str]) -> dict[str, list[tuple[date, float]]]:
    files: list[str] = []
    for cur in glob.glob(str(lake / "bars" / "market=US" / "tf=D1" / "*" / "CURRENT")):
        gen = Path(cur).read_text().strip()
        files += glob.glob(str(Path(cur).parent / f"gen-{gen}" / "*.parquet"))
    table = ds.dataset(files, format="parquet").to_table(
        columns=["instrument_id", "ts_ns", "close", "price_scale"],
        filter=pc.field("instrument_id").isin(sorted(tickers)),
    )
    out: dict[str, list[tuple[date, float]]] = {}
    for r in table.to_pylist():
        day = datetime.fromtimestamp(r["ts_ns"] / 1e9, UTC).date()
        out.setdefault(r["instrument_id"], []).append((day, r["close"] / 10 ** (r["price_scale"] or 0)))
    for v in out.values():
        v.sort()
    return out


def main(argv: list[str] | None = None) -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--report", required=True)
    ap.add_argument("--lake", default="data/lake/canonical")
    ap.add_argument("--out", default=None)
    args = ap.parse_args(argv)
    report = json.loads(Path(args.report).read_text(encoding="utf-8"))
    straddles = report.get("lane_straddles") or []
    parsed = []
    for line in straddles:
        ticker = line.split(" ", 1)[0]
        spans = sorted((m.group(2), m.group(3), m.group(1)) for m in SPAN.finditer(line))
        parsed.append((ticker, spans))
    bars = bars_of(Path(args.lake), {t for t, _ in parsed}) if parsed else {}
    rows = []
    for ticker, spans in parsed:
        series = bars.get(ticker, [])
        for (_, a_end, a_id), (b_start, _, b_id) in pairwise(spans):
            if a_end == "open":
                continue
            cut = date.fromisoformat(b_start)
            before = [b for b in series if b[0] < cut]
            after = [b for b in series if b[0] >= cut]
            last, first = (before[-1] if before else None), (after[0] if after else None)
            rows.append({
                "ticker": ticker, "earlier": a_id, "earlier_end": a_end, "later": b_id, "later_start": b_start,
                "last_bar_before": last[0].isoformat() if last else "",
                "first_bar_after": first[0].isoformat() if first else "",
                "gap_days": (first[0] - last[0]).days if last and first else "",
                "close_ratio": round(first[1] / last[1], 4) if last and first and last[1] else "",
            })
    out = Path(args.out) if args.out else Path(args.report).with_name("lane_straddle_evidence.csv")
    with out.open("w", encoding="utf-8", newline="") as fh:
        writer = csv.DictWriter(fh, fieldnames=list(rows[0]) if rows else ["ticker"])
        writer.writeheader()
        writer.writerows(rows)
    print(f"{out} · straddles {len(parsed)} · hand-overs {len(rows)}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
