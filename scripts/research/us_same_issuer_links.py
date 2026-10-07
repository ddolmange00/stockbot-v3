"""DAT-30 ⓓ — 같은 티커가 새 증권 id 로 넘어간 곳마다 봉 연속성 증거와 판정(읽기 전용, 키 없음).

    python -m scripts.research.us_same_issuer_links [--lake data/lake/canonical] \\
        [--cuts data/state/symbol_master/us_lane_cuts.csv] --out <dir>

종목 마스터(커밋된 US 원장)에서 한 티커의 창이 한 id 에서 다른 id 로 넘어가는 곳(전환)마다, 두 id 의 SEC CIK 창을 비교하고
레인(``bars/market=US/tf=D1`` 의 그 티커) 봉으로 연속성을 잰다. 규칙(리드 2026-10-08):

* 범위 = 앞 id 의 마지막 시점(앞 창 끝 전날) ~ 뒤 id 의 시작, 양옆 ``JUMP_SESSIONS`` 봉. 그 안의 이웃 봉 쌍마다 빠진 평일 수와
  종가 비(뒤/앞). 분할·병합(정본 corporate_actions, 두 id 어느 쪽이든 ±3 일)이 설명하는 비는 점프가 아니다.
* 연속 = 빠진 평일 ≤ ``MAX_GAP_SESSIONS`` 이고 종가 비가 모두 [0.8, 1.25] 안.
* 뒤 id 가 앞 id 가 상장돼 있던 동안 다른 티커로 상장돼 있었으면(두 증권이 나란히 거래 — 합병이 대상의 티커를 가져감,
  CVCY→CWBC 2024) 레인이 연속이어도 ``NEW_LIVED``(잇지 않음, 점프면 아래 규칙대로 ``CUT``).
* 두 창이 CIK 를 하나라도 공유하면: 연속 → ``LINK``(뒤 id = 부트스트랩 id 가 앞 id 의 창을 넘겨받는다 — ``stock-migrate symbols
  us-link``) · 점프 → ``CUT``(그 봉 날짜에서 레인을 자른다, 증권은 따로) · 레인 봉 없음 → ``NO_BARS``(아무것도 안 함).
* 공유하지 않으면 사건을 만들지 않는다: 연속 → ``CANDIDATE_LINK``(지주사·재설립 후보 — 리드가 한 건씩 결정, 결정되면
  verdict 를 ``LINK_DECIDED`` 로 고친다) · 점프 → ``CANDIDATE_CUT`` · 공백이 길거나 봉 없음 → ``REUSE``(티커 재사용, 이미
  레인 컷·원장 창이 다룸).

출력: ``<out>/us_same_issuer_links.csv``(전환마다 한 행) · ``<out>/us_lane_cuts.csv``(기존 컷 + ``CUT`` 행, 한 티커는 가장 늦은
컷). 빠진 평일은 미국 휴장일을 세지 않는다(휴장일이 끼면 1 크게 센다 — 보수적).
"""

from __future__ import annotations

import argparse
import csv
import glob
import time
from collections import defaultdict
from datetime import UTC, date, datetime, timedelta
from itertools import pairwise
from pathlib import Path

import numpy as np
import pyarrow.dataset as ds
from scripts.research.us_lane_straddle_evidence import (
    APPROX_MAX,
    APPROX_MIN,
    JUMP_SESSIONS,
    MAX_RATIO,
    MIN_RATIO,
    bars_of,
    splits_of,
)

#: Weekdays without a bar allowed between two neighbouring bars of a continuous lane (lead 2026-10-08).
MAX_GAP_SESSIONS = 4
LISTING_NS = {"NAS", "NYS", "AMS", "ARCA", "BATS", "IEX", "OTC"}
CIK_NS = "SEC_CIK"
FIGI_NS = {"FIGI_SHARE_CLASS", "FIGI_COMPOSITE"}
FIELDS = [
    "ticker",
    "old_id",
    "new_id",
    "shared_cik",
    "old_ciks",
    "new_ciks",
    "old_end",
    "new_start",
    "window_from",
    "window_to",
    "bars",
    "max_gap_sessions",
    "worst_ratio",
    "worst_date",
    "splits",
    "old_after",
    "new_before",
    "verdict",
    "cut_date",
    "reason",
    "evidence_at_ns",
    "override",
]


def day_of(ns: int | None) -> date | None:
    return None if ns is None else datetime.fromtimestamp(ns / 1e9, UTC).date()


def records(lake: Path) -> list[dict]:
    """커밋된 US 원장의 유효 창(대체된 사건 제외, 키마다 최고 revision)."""
    files: list[str] = []
    for cur in glob.glob(str(lake / "symbol_master" / "market=US" / "*" / "CURRENT")):
        gen = Path(cur).read_text().strip()
        files += glob.glob(str(Path(cur).parent / f"gen-{gen}" / "*.parquet"))
    rows = (
        ds.dataset(files, format="parquet")
        .to_table(
            columns=[
                "event_id",
                "revision",
                "instrument_id",
                "provider_id",
                "namespace",
                "alias",
                "valid_from_ns",
                "valid_to_ns",
                "supersedes",
            ],
        )
        .to_pylist()
    )
    gone = {r["supersedes"] for r in rows if r["supersedes"]}
    best: dict[tuple, dict] = {}
    for r in rows:
        if r["event_id"] in gone:
            continue
        key = (r["provider_id"], r["alias"], r["namespace"], r["instrument_id"], r["valid_from_ns"])
        if key not in best or best[key]["revision"] < r["revision"]:
            best[key] = r
    return list(best.values())


def transitions(recs: list[dict]) -> list[dict]:
    """티커마다 창을 시간순으로 이어, id 가 바뀌는 곳(앞 끝 ≤ 뒤 시작)."""
    ciks: dict[str, set[str]] = defaultdict(set)
    by_ticker: dict[str, list[tuple[int, int | None, str]]] = defaultdict(list)
    by_id: dict[str, list[tuple[int, int | None, str]]] = defaultdict(list)
    for r in recs:
        if r["namespace"] == CIK_NS:
            ciks[r["instrument_id"]].add(r["alias"])
        elif r["namespace"] in LISTING_NS and r["provider_id"] == "kis":
            by_ticker[r["alias"]].append((r["valid_from_ns"], r["valid_to_ns"], r["instrument_id"]))
            by_id[r["instrument_id"]].append((r["valid_from_ns"], r["valid_to_ns"], r["alias"]))
    out = []
    for ticker, wins in by_ticker.items():
        # One span per id run: windows of one id that follow each other merge.
        spans: list[list] = []
        for start, end, iid in sorted(wins):
            if spans and spans[-1][2] == iid:
                spans[-1][1] = (
                    None if end is None or spans[-1][1] is None else max(spans[-1][1], end)
                )
            else:
                spans.append([start, end, iid])
        for (_, a_end, a_id), (b_start, _, b_id) in pairwise(spans):
            if a_end is None or a_end > b_start:
                continue
            # The old id still listed after the hand-over (under another ticker) is a live security —
            # a spin-off or a class swap handed the ticker on (CR -> CXT, UA -> UAA), never one to fold.
            after = sorted(
                {
                    f"{alias}@{day_of(start)}"
                    for start, end, alias in by_id[a_id]
                    if alias != ticker and (end is None or end > b_start)
                }
            )
            # The new id listed under another ticker while the old id was listed: two securities traded
            # side by side, so the new one absorbed the old (a merger that took the target's ticker:
            # CVCY took CWBC 2024, HTA took HR) — never one to fold, whatever the CIK rows say.
            old_from = min(start for start, _, _ in by_id[a_id])
            before = sorted(
                {
                    f"{alias}@{day_of(start)}"
                    for start, end, alias in by_id[b_id]
                    if alias != ticker and start < a_end and (end is None or end > old_from)
                }
            )
            out.append(
                {
                    "ticker": ticker,
                    "old_id": a_id,
                    "new_id": b_id,
                    "old_after": after,
                    "new_before": before,
                    "old_end": day_of(a_end),
                    "new_start": day_of(b_start),
                    "old_ciks": sorted(ciks.get(a_id, ())),
                    "new_ciks": sorted(ciks.get(b_id, ())),
                }
            )
    return sorted(out, key=lambda t: (t["ticker"], t["new_start"]))


def judge(
    t: dict, series: list[tuple[date, float]], splits: dict[str, list[date]], evidence_at: int
) -> dict:
    shared = sorted(set(t["old_ciks"]) & set(t["new_ciks"]))
    last_seen = t["old_end"] - timedelta(days=1)
    idx_lo = next((i for i, b in enumerate(series) if b[0] >= last_seen), len(series))
    idx_hi = next((i for i, b in enumerate(series) if b[0] >= t["new_start"]), len(series))
    lo = max(0, idx_lo - JUMP_SESSIONS)
    hi = min(len(series) - 1, idx_hi + JUMP_SESSIONS)
    window = series[lo : hi + 1] if series and lo <= hi else []
    near = [d for iid in (t["old_id"], t["new_id"]) for d in splits.get(iid, [])]
    # Where the switch day is known (a start not on a snapshot's 1st) the [0.8, 1.25] band holds within
    # JUMP_SESSIONS bars of it; elsewhere in the window the switch day is unknown (approx, monthly
    # snapshots) and only a halving/doubling counts — an earnings move is not a hand-over (TEAM 2022-11-04).
    exact = t["new_start"].day != 1
    at = idx_hi - lo
    max_gap, worst = 0, None
    gap_at = None
    for i, ((d0, c0), (d1, c1)) in enumerate(pairwise(window), start=1):
        gap = int(np.busday_count(d0 + timedelta(days=1), d1))
        if gap > max_gap:
            max_gap, gap_at = gap, d1
        low, high = (
            (MIN_RATIO, MAX_RATIO)
            if exact and abs(i - at) <= JUMP_SESSIONS
            else (APPROX_MIN, APPROX_MAX)
        )
        if c0 and not (low <= c1 / c0 <= high) and not any(abs((s - d1).days) <= 3 for s in near):
            dev = abs(c1 / c0 - 1)
            if worst is None or dev > worst[0]:
                worst = (dev, d1, round(c1 / c0, 4))
    # The window must reach both sides: bars before the old id's last day and from the new id's start.
    spans = bool(window) and window[0][0] <= last_seen and window[-1][0] >= t["new_start"]
    continuous = spans and max_gap <= MAX_GAP_SESSIONS and worst is None
    cut_date, reason = "", ""
    if t["old_after"]:
        verdict = "OLD_LIVES"
        reason = (
            f"old id still listed as {' '.join(t['old_after'])}; ticker handed to a new security"
        )
        if spans and not continuous:
            cut_date = (worst[1] if worst else gap_at).isoformat()
    elif t.get("new_before") and continuous:
        verdict = "NEW_LIVED"
        reason = f"new id was listed as {' '.join(t['new_before'])} beside the old one; a merger, not one security"
    elif shared:
        if not spans:
            verdict, reason = "NO_BARS", "lane bars do not cover both sides"
        elif continuous:
            verdict = "LINK"
            reason = f"same CIK {','.join(shared)}; lane continuous {window[0][0]}..{window[-1][0]}"
        else:
            verdict = "CUT"
            cut_date = (worst[1] if worst else gap_at).isoformat()
            reason = f"same CIK {','.join(shared)} but lane breaks at {cut_date} " + (
                f"close x{worst[2]}" if worst else f"{max_gap} sessions missing"
            )
    elif not spans or max_gap > MAX_GAP_SESSIONS:
        verdict, reason = "REUSE", "different CIK; no continuous lane across the hand-over"
    elif worst is None:
        verdict = "CANDIDATE_LINK"
        reason = f"CIK {','.join(t['old_ciks'])} -> {','.join(t['new_ciks'])}; lane continuous (lead decides)"
    else:
        verdict, cut_date = "CANDIDATE_CUT", worst[1].isoformat()
        reason = f"CIK changes and lane jumps at {cut_date} close x{worst[2]} (lead decides)"
    return {
        "ticker": t["ticker"],
        "old_id": t["old_id"],
        "new_id": t["new_id"],
        "shared_cik": ";".join(shared),
        "old_ciks": ";".join(t["old_ciks"]),
        "new_ciks": ";".join(t["new_ciks"]),
        "old_end": t["old_end"].isoformat(),
        "new_start": t["new_start"].isoformat(),
        "window_from": window[0][0].isoformat() if window else "",
        "window_to": window[-1][0].isoformat() if window else "",
        "bars": len(window),
        "max_gap_sessions": max_gap if window else "",
        "worst_ratio": worst[2] if worst else "",
        "worst_date": worst[1].isoformat() if worst else "",
        "splits": ";".join(sorted({d.isoformat() for d in near})),
        "old_after": " ".join(t["old_after"]),
        "new_before": " ".join(t.get("new_before", ())),
        "verdict": verdict,
        "cut_date": cut_date,
        "reason": reason,
        "evidence_at_ns": evidence_at,
        "override": "",
    }


DECIDABLE = {"LINK_DECIDED", "CUT"}


def apply_decisions(rows: list[dict], path: Path) -> list[dict]:
    """리드의 건별 결정을 증거 행에 얹는다: ``LINK_DECIDED``(교차 CIK 잇기) · ``CUT``(점프 날짜에서 레인 자름).
    결정이 가리키는 행이 없거나 두 번이면 오류 — 결정이 말없이 빠지지 않게."""
    by_key = {(r["ticker"], r["old_id"], r["new_id"]): r for r in rows}
    seen: set[tuple[str, str, str]] = set()
    with path.open(encoding="utf-8", newline="") as fh:
        for d in csv.DictReader(fh):
            key = (d["ticker"], d["old_id"], d["new_id"])
            if key not in by_key or key in seen or d["verdict"] not in DECIDABLE:
                raise SystemExit(
                    f"decision {key} {d['verdict']}: no such row, twice, or not decidable"
                )
            seen.add(key)
            r = by_key[key]
            if d["verdict"] == "CUT":
                if not r["worst_date"]:
                    raise SystemExit(f"decision {key}: CUT without a jump date in the evidence")
                r["cut_date"] = r["worst_date"]
            r["verdict"] = d["verdict"]
            r["reason"] = f"{r['reason']}; lead decision: {d['note']}"
            r["override"] = d.get("override") or ""
    return rows


def merged_cuts(existing: Path | None, rows: list[dict]) -> dict[str, tuple[str, str]]:
    cuts: dict[str, tuple[str, str]] = {}
    if existing and existing.is_file():
        with existing.open(encoding="utf-8", newline="") as fh:
            for row in csv.DictReader(fh):
                cuts[row["ticker"]] = (row["valid_from"], row.get("reason") or "")
    for r in rows:
        if r["verdict"] != "CUT":
            continue
        new = (r["cut_date"], f"{r['reason']} {r['old_id']}->{r['new_id']}")
        # The latest cut of a lane wins (bars before it are not the holder's).
        if r["ticker"] not in cuts or cuts[r["ticker"]][0] < new[0]:
            cuts[r["ticker"]] = new
    return cuts


def main(argv: list[str] | None = None) -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--lake", default="data/lake/canonical")
    ap.add_argument(
        "--cuts", default="data/state/symbol_master/us_lane_cuts.csv", help="지금 배치된 레인 컷"
    )
    ap.add_argument("--out", required=True)
    ap.add_argument(
        "--decisions",
        default=None,
        help="리드 결정 CSV(ticker,old_id,new_id,verdict,note[,override]) — 해당 행의 verdict 를 바꾼다",
    )
    args = ap.parse_args(argv)
    lake, out = Path(args.lake), Path(args.out)
    evidence_at = time.time_ns()
    trans = transitions(records(lake))
    bars = bars_of(lake, {t["ticker"] for t in trans}) if trans else {}
    splits = splits_of(lake, {i for t in trans for i in (t["old_id"], t["new_id"])})
    rows = [judge(t, bars.get(t["ticker"], []), splits, evidence_at) for t in trans]
    if args.decisions:
        rows = apply_decisions(rows, Path(args.decisions))
    out.mkdir(parents=True, exist_ok=True)
    with (out / "us_same_issuer_links.csv").open("w", encoding="utf-8", newline="") as fh:
        w = csv.DictWriter(fh, fieldnames=FIELDS)
        w.writeheader()
        w.writerows(rows)
    cuts = merged_cuts(Path(args.cuts) if args.cuts else None, rows)
    with (out / "us_lane_cuts.csv").open("w", encoding="utf-8", newline="") as fh:
        w = csv.writer(fh)
        w.writerow(["ticker", "valid_from", "reason"])
        for ticker in sorted(cuts):
            w.writerow([ticker, *cuts[ticker]])
    counts: dict[str, int] = defaultdict(int)
    for r in rows:
        counts[r["verdict"]] += 1
    print(
        f"transitions {len(rows)} · "
        + " · ".join(f"{k} {v}" for k, v in sorted(counts.items()))
        + f" · cuts {len(cuts)} → {out}"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
