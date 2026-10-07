"""DAT-30 — `symbols us-history` 보고서의 lane_straddles(한 레인 = 두 증권) 마다 봉 증거(읽기 전용, 키 없음).

    python -m scripts.research.us_lane_straddle_evidence --report <dir>/symbols_us_history_report.v1.json \\
        [--lake data/lake/canonical] [--out <dir>/lane_straddle_evidence.csv]

각 straddle 의 인수인계 지점(앞 보유자 끝 · 뒤 보유자 시작)마다 레인 ``bars/market=US/tf=D1`` 의 그 티커 봉에서:
그 앞 마지막 봉 날짜·뒤 첫 봉 날짜·그 사이 달력일·두 봉의 종가 비(뒤/앞). 공백이 길거나 종가가 크게 뛰면 레인이
정말 두 증권을 이은 것이다.

판정(리드 2026-10-07): 공백 ≤ 10 일이고 종가 비가 [0.8, 1.25] 안이면 연속(현재 보유자의 과거 — 자르지 않음). 밖이면
그 레인 종목(뒤 보유자)의 기업행위 분할·병합이 인수인계 ±3 일 안에 있을 때만 설명된 것으로 본다. 인수인계 날짜에선
연속이어도 그 ±3 세션 안에 설명되지 않는 점프가 있으면 이벤트 날짜가 어긋난 것 — 점프 날짜에서 자르고 둘 다 적는다
(SAFE: 이벤트 03-29, 합병 종결·점프 03-31). 설명되지 않으면 **자름** —
``<out-dir>/us_lane_cuts.csv``(``ticker,valid_from,reason``): 그 레인의 ``valid_from`` 이전 봉은 지금 보유자에게 해석하지
않는다(봉은 고치지 않는다 — 읽는 쪽 규칙, ``stock-analysis --lane-cuts``).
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


MAX_GAP_DAYS = 10
#: A bar jump this many sessions either side of a continuous hand-over moves the cut to the jump.
JUMP_SESSIONS = 3
#: Near an approx (snapshot) date only a halving/doubling in one session counts.
APPROX_MIN, APPROX_MAX = 0.5, 2.0
MIN_RATIO, MAX_RATIO = 0.8, 1.25


def splits_of(lake: Path, instruments: set[str]) -> dict[str, list[date]]:
    """종목 → 분할·병합 효력일(정본 corporate_actions)."""
    files: list[str] = []
    for cur in glob.glob(str(lake / "corporate_actions" / "market=US" / "**" / "CURRENT"), recursive=True):
        gen = Path(cur).read_text().strip()
        files += glob.glob(str(Path(cur).parent / f"gen-{gen}" / "*.parquet"))
    out: dict[str, list[date]] = {}
    if not files or not instruments:
        return out
    table = ds.dataset(files, format="parquet").to_table(
        columns=["instrument_id", "action_kind", "ex_date"],
        filter=pc.field("instrument_id").isin(sorted(instruments)),
    )
    for r in table.to_pylist():
        if r["action_kind"] in ("SPLIT", "REVERSE_SPLIT", "STOCK_SPLIT") and r["ex_date"]:
            out.setdefault(r["instrument_id"], []).append(date.fromisoformat(str(r["ex_date"])))
    return out


def main(argv: list[str] | None = None) -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--report", required=True)
    ap.add_argument("--lake", default="data/lake/canonical")
    ap.add_argument("--out", default=None)
    ap.add_argument("--cuts", default=None, help="자를 레인 CSV(기본 = 보고서 옆 us_lane_cuts.csv)")
    ap.add_argument("--sources", default=None, help="자른 이유에 덧붙일 근거 CSV(ticker,source) — 공시 번호 등")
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
    splits = splits_of(Path(args.lake), {r["later"] for r in rows})
    sources: dict[str, str] = {}
    if args.sources:
        with Path(args.sources).open(encoding="utf-8", newline="") as fh:
            sources = {row["ticker"]: row["source"] for row in csv.DictReader(fh)}
    cuts: dict[str, tuple[str, str]] = {}

    def split_near(instrument: str, day: date) -> bool:
        return any(abs((d - day).days) <= 3 for d in splits.get(instrument, []))

    for r in rows:
        gap, ratio = r["gap_days"], r["close_ratio"]
        if gap == "" or ratio == "":
            continue
        at = date.fromisoformat(r["later_start"])
        cut_day, reason = None, None
        if not (gap <= MAX_GAP_DAYS and MIN_RATIO <= ratio <= MAX_RATIO):
            if not split_near(r["later"], at):
                cut_day = r["later_start"]
                reason = f"gap {gap}d close x{ratio} {r['earlier']}->{r['later']}"
        else:
            # Continuous at the event date — but a jump within JUMP_SESSIONS sessions of it means
            # the event date is off and the hand-over is the jump (lead 2026-10-07: SAFE). A start on
            # the 1st is a monthly snapshot's approx date, not an event date: there only an extreme
            # one-session jump (beyond [APPROX_MIN, APPROX_MAX] — halving/doubling) counts, so
            # ordinary small-cap volatility near a snapshot never cuts a lane.
            approx = at.day == 1
            low, high = (APPROX_MIN, APPROX_MAX) if approx else (MIN_RATIO, MAX_RATIO)
            series = bars.get(r["ticker"], [])
            idx = next((i for i, b in enumerate(series) if b[0] >= at), None)
            if idx is not None:
                lo, hi = max(1, idx - JUMP_SESSIONS), min(len(series) - 1, idx + JUMP_SESSIONS)
                worst = None
                for i in range(lo, hi + 1):
                    prev, cur = series[i - 1][1], series[i][1]
                    if prev and not (low <= cur / prev <= high):
                        dev = abs(cur / prev - 1)
                        if worst is None or dev > worst[0]:
                            worst = (dev, series[i][0], round(cur / prev, 4))
                if worst and worst[1] != at and not split_near(r["later"], worst[1]):
                    cut_day = worst[1].isoformat()
                    reason = (
                        f"{'approx ' if approx else ''}event {r['later_start']} vs bar jump {cut_day} x{worst[2]} "
                        f"{r['earlier']}->{r['later']}"
                    )
        if cut_day is None:
            continue
        if r["ticker"] in sources:
            reason = f"{reason}; {sources[r['ticker']]}"
        # The latest unexplained hand-over of a lane wins (bars before it are not the holder's).
        if r["ticker"] not in cuts or cuts[r["ticker"]][0] < cut_day:
            cuts[r["ticker"]] = (cut_day, reason)
    cut_path = Path(args.cuts) if args.cuts else Path(args.report).with_name("us_lane_cuts.csv")
    with cut_path.open("w", encoding="utf-8", newline="") as fh:
        w = csv.writer(fh)
        w.writerow(["ticker", "valid_from", "reason"])
        for ticker in sorted(cuts):
            w.writerow([ticker, *cuts[ticker]])
    print(f"{out} · straddles {len(parsed)} · hand-overs {len(rows)} · cut {len(cuts)} → {cut_path}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
