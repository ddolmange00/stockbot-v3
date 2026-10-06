"""DAT-30 오프라인 대조(읽기 전용, 키 없음) — Massive 전체 목록 원본 vs 우리 US 종목 마스터·D1 레인.

    python -m scripts.research.us_identity_compare --lists data/research/us-identity-probe/lists-<UTC>.parquet

묻는 것:
1. 마스터(부트스트랩 10-02, 상장 11,932행)의 (티커) 가 Massive 현재 목록에 있는가 — cik·composite_figi 채움률.
2. D1 레인(``bars/market=US/tf=D1``, 현재 세대)에 나온 적 있는 티커 중 마스터에 없는 것(= 과거 상폐·개명 후보)이
   Massive 상폐 목록에 몇이나 있는가(``delisted_utc``), 그 상폐일이 레인의 마지막 봉과 맞는가.
3. 같은 composite_figi / share_class_figi 에 티커가 둘 이상(개명 후보), 같은 티커가 둘 이상의 정체(재사용) — 건수·예.
표기: Massive 클래스 주식 표기 ``BRK.B`` 를 그대로 비교한다(우리 마스터·레인도 점 표기 — `kis_symbols`).
"""

from __future__ import annotations

import argparse
import collections
import glob
import json
from datetime import UTC, datetime
from pathlib import Path

import pyarrow.parquet as pq


def current_files(dataset_dir: Path) -> list[str]:
    files: list[str] = []
    for cur in glob.glob(str(dataset_dir / "**" / "CURRENT"), recursive=True):
        gen = Path(cur).read_text().strip()
        files += glob.glob(str(Path(cur).parent / f"gen-{gen}" / "*.parquet"))
    return files


def main(argv: list[str] | None = None) -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--lists", required=True)
    ap.add_argument("--lake", default="data/lake/canonical")
    ap.add_argument("--out", default=None, help="JSON 보고(기본 = lists 옆 compare-<UTC>.json)")
    args = ap.parse_args(argv)
    lake = Path(args.lake)
    lists = pq.read_table(args.lists).to_pylist()
    active = [r for r in lists if r.get("active")]
    inactive = [r for r in lists if not r.get("active")]
    act_by_ticker = {r["ticker"]: r for r in active}
    inact_by_ticker: dict[str, list[dict]] = collections.defaultdict(list)
    for r in inactive:
        inact_by_ticker[r["ticker"]].append(r)

    master = pq.read_table(current_files(lake / "symbol_master" / "market=US")[0]).to_pylist()
    listings = [r for r in master if r["record_kind"] == "LISTING"]
    m_tickers = {r["alias"] for r in listings}
    in_act = [t for t in m_tickers if t in act_by_ticker]
    report: dict = {"run_at": datetime.now(UTC).isoformat(), "lists": args.lists,
                    "massive": {"active": len(active), "inactive": len(inactive)}}
    report["master_vs_active"] = {
        "master_listings": len(m_tickers),
        "found_active": len(in_act),
        "found_only_inactive": sum(1 for t in m_tickers if t not in act_by_ticker and t in inact_by_ticker),
        "missing": sorted(t for t in m_tickers if t not in act_by_ticker and t not in inact_by_ticker)[:40],
        "missing_count": sum(1 for t in m_tickers if t not in act_by_ticker and t not in inact_by_ticker),
        "cik_filled": sum(1 for t in in_act if act_by_ticker[t].get("cik")),
        "figi_filled": sum(1 for t in in_act if act_by_ticker[t].get("composite_figi")),
    }

    # D1 lane: every ticker ever, first/last bar.
    first: dict[str, int] = {}
    last: dict[str, int] = {}
    for f in current_files(lake / "bars" / "market=US" / "tf=D1"):
        t = pq.read_table(f, columns=["instrument_id", "ts_ns"])
        g = t.group_by("instrument_id").aggregate([("ts_ns", "min"), ("ts_ns", "max")])
        for iid, lo, hi in zip(g["instrument_id"].to_pylist(), g["ts_ns_min"].to_pylist(),
                               g["ts_ns_max"].to_pylist(), strict=True):
            first[iid] = min(first.get(iid, lo), lo)
            last[iid] = max(last.get(iid, hi), hi)
    lane = set(first)
    gone = sorted(lane - m_tickers)
    day = lambda ns: datetime.fromtimestamp(ns / 1e9, UTC).date().isoformat()  # noqa: E731
    matched = []
    for t in gone:
        rows = inact_by_ticker.get(t) or []
        if rows:
            dl = max((r.get("delisted_utc") or "") for r in rows)[:10] or None
            matched.append({"ticker": t, "last_bar": day(last[t]), "delisted": dl, "identities": len(rows)})
    gap = [m for m in matched if m["delisted"] and abs(
        (datetime.fromisoformat(m["delisted"]) - datetime.fromisoformat(m["last_bar"])).days) > 7]
    report["lane_vs_master"] = {
        "lane_tickers": len(lane),
        "lane_in_master": len(lane & m_tickers),
        "lane_not_in_master": len(gone),
        "of_which_in_massive_inactive": len(matched),
        "of_which_active_now": sum(1 for t in gone if t in act_by_ticker),
        "unexplained": sorted(t for t in gone if t not in act_by_ticker and t not in inact_by_ticker)[:40],
        "unexplained_count": sum(1 for t in gone if t not in act_by_ticker and t not in inact_by_ticker),
        "delisted_vs_last_bar_gap_gt7d": len(gap),
        "gap_examples": gap[:10],
        "reused_ticker_examples": [m for m in matched if m["identities"] > 1][:10],
    }

    # Renames and reuse across both lists.
    by_figi: dict[str, set[str]] = collections.defaultdict(set)
    by_ticker_id: dict[str, set[str]] = collections.defaultdict(set)
    for r in lists:
        ident = r.get("share_class_figi") or r.get("composite_figi")
        if ident:
            by_figi[ident].add(r["ticker"])
            by_ticker_id[r["ticker"]].add(ident)
    renamed = {k: sorted(v) for k, v in by_figi.items() if len(v) > 1}
    reused = {k: sorted(v) for k, v in by_ticker_id.items() if len(v) > 1}
    report["identity"] = {
        "with_figi": len(by_figi),
        "figi_with_several_tickers": len(renamed),
        "examples": dict(list(renamed.items())[:10]),
        "ticker_with_several_identities": len(reused),
        "reuse_examples": dict(list(reused.items())[:10]),
        "inactive_delisted_filled": sum(1 for r in inactive if r.get("delisted_utc")),
        "inactive_figi_filled": sum(1 for r in inactive if r.get("composite_figi")),
        "inactive_cik_filled": sum(1 for r in inactive if r.get("cik")),
        "delisted_by_year": dict(sorted(collections.Counter(
            (r.get("delisted_utc") or "none")[:4] for r in inactive).items())),
    }
    out = Path(args.out) if args.out else Path(args.lists).with_name(
        f"compare-{datetime.now(UTC).strftime('%Y%m%dT%H%M%SZ')}.json")
    out.write_text(json.dumps(report, ensure_ascii=False, indent=1), encoding="utf-8")
    print(json.dumps(report, ensure_ascii=False, indent=1)[:6000])
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
