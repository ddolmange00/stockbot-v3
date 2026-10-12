"""A3 bases rule `.6` on real KR charts — how many hits next to rule `.4`/`.5` (E1′ scan), and why the rest are
rejected (lead 46 2026-10-13, after the MacBook pre-check found no A3 double bottom or flat base in the synthetic corpus).

    C:\\stock\\venv-dev\\Scripts\\python.exe -X utf8 -I scripts\\research\\a3v2_measure.py measure [--every 10]
    C:\\stock\\venv-dev\\Scripts\\python.exe -X utf8 -I scripts\\research\\a3v2_measure.py scan --market US [--every 10]
    C:\\stock\\venv-dev\\Scripts\\python.exe -X utf8 -I scripts\\research\\a3v2_measure.py measure --market US [--every 10]
    C:\\stock\\venv-dev\\Scripts\\python.exe -X utf8 -I scripts\\research\\a3v2_measure.py fixture [--per 20]

* **Mirror:** `stock_data::screen::patterns::bases_v2` (branch str32-confirm a068c054) and the trend-template gate of
  `screen::trend_template`, line for line, on the legacy float zigzag `stockbot.structure.swings.detect_swings` (the source
  `screen::pyf::detect_swings` ports). The mirror is only trusted after `fixture` → the Rust golden
  `stock-data/tests/golden_a3_real.rs` agrees case for case (the lead's condition).
* **Window:** the scan judges a session on the lane's last 310 bars through it (`scan_setups::SCAN_WINDOW`); the structure
  = those bars without the judged one, the template = all 310 (252 read), ATR = Wilder 14 over the window.
* **Hit filters** (`setups.rs` `ctx.hit`): hard stop `X − 0.5 ATR > 0`, close not under `X × 0.995`, close not over
  `E × 1.03` (A3's chase cap 300 bp). READY = `(E − close) ≤ 0.5 ATR` and close ≤ `E × 1.03`, or fired (close > E).
* **Sample:** E1′'s own member stock-days (`data/research/l2-e1p/scan/scan_KR_*.members.parquet`, rule `.4`, the A3
  definitions `.5` kept), every `--every`-th session; `.4`/`.5` hits = E1′'s A3 rows on the same stock-days.
* **US** (lead 46 2026-10-13: KR and US both): E1′ has no US scan, so `scan --market US` runs the installed
  `stock-analysis scan-setups` (rule `.5`, recorded in `scan_engine.json`) read-only on every `--every`-th session of the
  last `US_SESSIONS_BACK` into `data/research/a3v2/scan_us/`, at the runner's US universe floor (lead 46: as E1′'s KR
  ₩1bn) — `stock_strategy::us_universe::US_MIN_ADV_USD` $10M over `US_ADV_SESSIONS` 20 (us_universe.rs:49,51), read by
  the scan as its own 20-bar mean close × volume (`scan_setups::turnover20`, not the official traded value) and without
  the universe's $300M market cap (the scan has none; E1′'s KR had no cap either); no price floor (E1′'s scan had none).
  Each chunk's peak working set (the scan's log) is recorded; a chunk over 2 GB stops the run. `measure --market US`
  then reads those members and A3 rows as the KR run reads E1′'s.
* Output `data/research/a3v2/measure.json` (counts, rejection reasons, template pass rate) and, for `fixture`,
  `rust/stock-data/tests/fixtures/a3_real_parity.json`.
"""
from __future__ import annotations

import argparse
import glob
import hashlib
import heapq
import json
import math
import re
import statistics
import subprocess
import sys
import time
import zlib
from collections import Counter
from pathlib import Path

import numpy as np
import pandas as pd
import pyarrow.parquet as pq

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[1]
sys.path.insert(0, str(REPO))
sys.path.insert(0, str(REPO / "python"))

from scripts.research import acc_factor_search as afs  # noqa: E402
from stockbot.structure.swings import SwingParams, detect_swings  # noqa: E402

OUT = REPO / "data/research/a3v2"
FIXTURE = REPO / "rust/stock-data/tests/fixtures/a3_real_parity.json"
SCANS = {"KR": REPO / "data/research/l2-e1p/scan", "US": OUT / "scan_us"}
SCAN_EXE = Path(r"C:\stock\bin\stock-analysis.exe")
US_FLOOR = 10_000_000  # stock_strategy::us_universe::US_MIN_ADV_USD (us_universe.rs:49)
PEAK_LIMIT_MIB = 2048
US_SESSIONS_BACK = 2_200
US_CHUNK = 550
WINDOW = 310
BATCH = 200

MAX_BASE_BARS = 325
VCP_MIN, VCP_MAX, VCP_TOL, VCP_FINAL, VCP_FIRST = 2, 6, 0.15, 0.10, 0.75
DRYUP_MAX = 0.85
CUP_MIN_BARS, CUP_MIN_DEPTH, CUP_MAX_DEPTH, CUP_RIM_TOL = 35, 0.12, 0.33, 0.10
HANDLE_MIN_BARS, HANDLE_MAX_DEPTH = 5, 0.15
FLAT_MIN_BARS, FLAT_MAX_DEPTH, PRIOR_ADVANCE, FLAT_QUIET = 25, 0.15, 1.30, 10
DB_MAX_DEPTH, SHAKEOUT_MAX, SMA200, SMA200_SLOPE = 0.33, 0.03, 200, 20
H_ATR, X_BUFFER, CHASE, READY_ATR = 0.5, 0.005, 0.03, 0.5
PAIRS = ("A3_CUP_HANDLE", "A3_VCP", "A3_FLAT_BASE", "A3_DOUBLE_BOTTOM")


class B:
    __slots__ = ("open", "high", "low", "close", "volume")

    def __init__(self, o, h, l, c, v):  # noqa: E741
        self.open, self.high, self.low, self.close, self.volume = o, h, l, c, v


def log(msg: str) -> None:
    print(f"{time.strftime('%H:%M:%S')} {msg}", flush=True)


# ---- the mirror (bases_v2.rs, function for function)

def swings(structure):
    return [(s.idx, s.kind, s.price) for s in detect_swings(structure, SwingParams())]


def max_high(bars):
    return max((b.high for b in bars), default=-math.inf)


def min_low_at(bars, frm):
    best = None
    for i in range(frm, len(bars)):
        if best is None or not (best[0] <= bars[i].low):
            best = (bars[i].low, i)
    return best


def volume_median(bars):
    return statistics.median([b.volume for b in bars]) if bars else math.nan


def dried_up(quiet, base):
    q, b = volume_median(quiet), volume_median(base)
    return b > 0.0 and q / b <= DRYUP_MAX


def base_start(structure, s):
    frm = max(0, len(structure) - MAX_BASE_BARS)
    best = None
    for k, (idx, kind, price) in enumerate(s):
        if kind != "H" or idx < frm:
            continue
        if best is None or price > s[best][2]:
            best = k
    if best is None:
        return None, "no_swing_high_in_reach"
    idx, _, price = s[best]
    if max_high(structure[idx + 1:]) > price:
        return None, "already_above_the_base_start"
    return best, None


def low_before(s, k):
    for idx, kind, price in reversed(s[:k]):
        if kind == "L":
            return price
    return None


def vcp(structure, s):
    k0, why = base_start(structure, s)
    if why:
        return None, [why]
    start_at = s[k0][0]
    pairs, k = [], k0
    while k < len(s):
        h_at, kind, h = s[k]
        if kind != "H":
            k += 1
            continue
        nxt = s[k + 1] if k + 1 < len(s) else None
        if nxt is not None and nxt[1] == "L":
            pairs.append((h_at, h, nxt[0], nxt[2]))
            k += 2
        else:
            m = min_low_at(structure, h_at + 1)
            if m is not None:
                pairs.append((h_at, h, m[1], m[0]))
            k += 1
    reasons = []
    depths = [(h - l) / h for (_, h, _, l) in pairs]
    if len(depths) < VCP_MIN:
        reasons.append("too_few_contractions")
    if len(depths) > VCP_MAX:
        reasons.append("too_many_contractions")
    rises = 0
    for a, b in zip(depths, depths[1:]):
        if b > a:
            rises += 1
            if b > a * (1.0 + VCP_TOL):
                reasons.append("a_contraction_widened_past_the_tolerance")
    if rises > 1:
        reasons.append("contractions_not_tightening")
    if len(depths) >= 2 and depths[-1] >= depths[-2]:
        reasons.append("last_two_not_strictly_tightening")
    first = depths[0] if depths else math.inf
    last = depths[-1] if depths else math.inf
    if last > VCP_FINAL:
        reasons.append("final_contraction_not_tight")
    if last > first * VCP_FIRST:
        reasons.append("final_not_shallower_than_first")
    if not pairs:
        return None, reasons
    h_at, h, l_at, l = pairs[-1]
    if not dried_up(structure[h_at:max(l_at, h_at) + 1], structure[start_at:]):
        reasons.append("no_volume_dryup")
    m = min_low_at(structure, l_at + 1)
    if m is not None and m[0] < l:
        reasons.append("undercut_the_last_contraction_low")
    if reasons:
        return None, reasons
    return {"pivot": h, "pivot_at": h_at, "x": l, "x_at": l_at, "start_at": start_at, "depths": depths}, []


def cup(structure, s):
    k0, why = base_start(structure, s)
    if why:
        return None, [why]
    left_at, _, left = s[k0]
    m = min_low_at(structure, left_at + 1)
    if m is None:
        return None, ["no_cup"]
    cup_low, cup_low_at = m
    best = None
    for i in range(cup_low_at + 1, len(structure)):
        if best is None or not (best[0] >= structure[i].high):
            best = (structure[i].high, i)
    if best is None:
        return None, ["no_right_rim"]
    right, right_at = best
    reasons = []
    if right < left * (1.0 - CUP_RIM_TOL):
        reasons.append("right_rim_too_low")
    depth = (left - cup_low) / left
    if right_at - left_at < CUP_MIN_BARS:
        reasons.append("cup_too_short")
    if not (CUP_MIN_DEPTH <= depth <= CUP_MAX_DEPTH):
        reasons.append("cup_depth_out_of_range")
    handle = structure[right_at + 1:]
    m = min_low_at(structure, right_at + 1)
    if m is None:
        reasons.append("handle_too_short")
        return None, reasons
    handle_low, handle_low_at = m
    hd = (right - handle_low) / right
    if len(handle) < HANDLE_MIN_BARS:
        reasons.append("handle_too_short")
    if hd > HANDLE_MAX_DEPTH or hd > depth * 0.5:
        reasons.append("handle_too_deep")
    if handle_low < cup_low + 0.5 * (left - cup_low):
        reasons.append("handle_in_lower_half")
    if not dried_up(handle, structure[left_at:right_at + 1]):
        reasons.append("no_volume_dryup")
    if reasons:
        return None, reasons
    return {"pivot": right, "pivot_at": right_at, "x": handle_low, "x_at": handle_low_at, "start_at": left_at,
            "depths": [depth, hd]}, []


def flat(structure, s):
    k0, why = base_start(structure, s)
    if why:
        return None, [why]
    start_at, _, top = s[k0]
    base = structure[start_at:]
    m = min_low_at(structure, start_at)
    if m is None:
        return None, ["no_base"]
    low, low_at = m
    reasons = []
    depth = (top - low) / top
    if len(base) < FLAT_MIN_BARS:
        reasons.append("base_too_short")
    if depth > FLAT_MAX_DEPTH:
        reasons.append("base_too_deep")
    prior = low_before(s, k0)
    if not (prior is not None and prior > 0.0 and top >= PRIOR_ADVANCE * prior):
        reasons.append("no_prior_advance")
    if not dried_up(base[max(0, len(base) - FLAT_QUIET):], base):
        reasons.append("no_volume_dryup")
    if reasons:
        return None, reasons
    return {"pivot": top, "pivot_at": start_at, "x": low, "x_at": low_at, "start_at": start_at, "depths": [depth]}, []


def sma(closes, n):
    if n < 1 or len(closes) < n:
        return None
    return sum(closes[-n:]) / n


def double_bottom(structure, s, judged_closes):
    k0, why = base_start(structure, s)
    if why:
        return None, [why]
    rest = s[k0:]
    if len(rest) != 4 or [r[1] for r in rest] != ["H", "L", "H", "L"]:
        return None, ["not_a_w_after_the_left_high"]
    (h0_at, _, h0), (l1_at, _, l1), (m_at, _, m), (l2_at, _, l2) = rest
    reasons = []
    prior = low_before(s, k0)
    if not (prior is not None and prior > 0.0 and h0 >= PRIOR_ADVANCE * prior):
        reasons.append("no_prior_uptrend")
    bottom = min(l1, l2)
    if (h0 - bottom) / h0 > DB_MAX_DEPTH:
        reasons.append("too_deep")
    if m >= h0:
        reasons.append("middle_peak_not_under_the_left_high")
    shakeout = l2 < l1
    if shakeout and l2 < l1 * (1.0 - SHAKEOUT_MAX):
        reasons.append("second_low_broke_the_first")
    if volume_median(structure[m_at:l2_at + 1]) >= volume_median(structure[h0_at:l1_at + 1]):
        reasons.append("second_low_not_on_lighter_volume")
    now = sma(judged_closes, SMA200)
    then = sma(judged_closes[:len(judged_closes) - SMA200_SLOPE], SMA200) \
        if len(judged_closes) >= SMA200_SLOPE else None
    if now is not None and then is not None and judged_closes:
        if judged_closes[-1] <= now:
            reasons.append("close_not_over_sma200")
        if now < then:
            reasons.append("sma200_falling")
    else:
        reasons.append("sma200_unknown")
    mm = min_low_at(structure, l2_at + 1)
    if mm is not None and mm[0] < l2:
        reasons.append("undercut_the_second_low")
    if reasons:
        return None, reasons
    x, x_at = (l2, l2_at) if l2 < l1 else (l1, l1_at)
    return {"pivot": m, "pivot_at": m_at, "x": x, "x_at": x_at, "start_at": h0_at, "depths": [(h0 - bottom) / h0],
            "shakeout": shakeout}, []


def template_pass(window) -> bool:
    """`screen::trend_template` on the window's last 252 bars, in the scan's price units (the same comparisons)."""
    if len(window) < 252:
        return False
    w = window[-252:]
    c = [b.close for b in w]
    n = 252
    s50, s150, s200 = sum(c[n - 50:]), sum(c[n - 150:]), sum(c[n - 200:])
    prev = n - 22
    s200p = sum(c[prev - 200:prev])
    hi, lo = max(b.high for b in w), min(b.low for b in w)
    if not (lo > 0 and hi > lo):
        return False
    x = c[-1]
    return all([150 * x > s150 and 200 * x > s200, 4 * s150 > 3 * s200, s200 > s200p,
                3 * s50 > s150 and 4 * s50 > s200, 50 * x > s50,
                100 * (x - lo) >= 30 * lo, 100 * (hi - x) <= 25 * hi])


def wilder_atr(window, n=14):
    trs = []
    for i, b in enumerate(window):
        prev = window[i - 1].close if i else b.close
        trs.append(max(b.high - b.low, abs(b.high - prev), abs(b.low - prev)) if i else b.high - b.low)
    if len(trs) < n + 1:
        return math.nan
    a = sum(trs[1:n + 1]) / n
    for t in trs[n + 1:]:
        a = (a * (n - 1) + t) / n
    return a


def judge(window):
    """`setups.rs` A3 on one 310-bar window: {pair: (hit|None, reasons, ready)} and the template verdict."""
    structure, judged = window[:-1], window[-1]
    s = swings(structure)
    tt = template_pass(window)
    atr = wilder_atr(window)
    out = {}
    fns = {"A3_CUP_HANDLE": lambda: cup(structure, s), "A3_VCP": lambda: vcp(structure, s),
           "A3_FLAT_BASE": lambda: flat(structure, s),
           "A3_DOUBLE_BOTTOM": lambda: double_bottom(structure, s, [b.close for b in window])}
    for pair, fn in fns.items():
        base, reasons = fn()
        if pair != "A3_DOUBLE_BOTTOM" and not tt:
            reasons = reasons + ["trend_template"]
            base = None if base is not None else None
        if base is None:
            out[pair] = (None, reasons, False)
            continue
        e, x, c = base["pivot"], base["x"], judged.close
        if not (x - H_ATR * atr > 0 and x < e) or c < x * (1 - X_BUFFER) or c > e * (1 + CHASE):
            out[pair] = (None, ["hit_filter"], False)
            continue
        ready = ((e - c) <= READY_ATR * atr and c <= e * (1 + CHASE)) or c > e
        out[pair] = (base, [], ready)
    return out, tt


# ---- data

def lanes(ids, market="KR"):
    end = str(pd.Timestamp.today().date())
    known = time.time_ns()  # every lane as known at the run's start (acc_factor_search.read_panel)
    for at in range(0, len(ids), BATCH):
        part = ids[at:at + BATCH]
        panel = afs.stockcore.bars_view_panel(str(afs.LAKE), market, afs.START[market], end, known_at_ns=known,
                                                symbols=part)
        bars = panel["bars"]
        del panel
        for sym in part:
            b = bars.pop(sym, None)
            if b and b["days"]:
                yield sym, b
        log(f"  lanes {min(at + BATCH, len(ids))}/{len(ids)}")


def to_bars(b):
    vol = [0.0 if v is None else float(v) for v in b["volume"]]
    return [B(o, h, lo, c, v) for o, h, lo, c, v in zip(b["open"], b["high"], b["low"], b["close"], vol)]


def e1p(every: int, market: str = "KR"):
    fs = [f for f in sorted(glob.glob(str(SCANS[market] / f"scan_{market}_*.parquet")))
          if not f.endswith(".members.parquet")]
    if not fs:
        raise SystemExit(f"no scan_{market}_*.parquet under {SCANS[market]} (US: run `scan --market US` first)")
    step = every
    if market == "US":
        # The US scan judged only every `every`-th session already.
        scanned = json.loads((SCANS[market] / "scan_engine.json").read_text(encoding="utf-8"))["every"]
        if scanned != every:
            raise SystemExit(f"the US scan sampled every {scanned}th session, not every {every}th")
        step = 1
    mem = pd.concat([pq.read_table(f.replace(".parquet", ".members.parquet"), columns=["as_of", "instrument"]).to_pandas()
                     for f in fs]).drop_duplicates()
    sessions = np.sort(mem["as_of"].unique())[::step]
    mem = mem[mem["as_of"].isin(set(sessions))]
    rows = pd.concat([pq.read_table(f, columns=["as_of", "instrument", "setup", "bucket"]).to_pandas() for f in fs])
    rows = rows[rows["setup"].isin(PAIRS) & rows["as_of"].isin(set(sessions))]
    return mem, rows


def scan_us(every: int) -> None:
    """The installed scan-setups (read-only) on every `every`-th US session, in chunks of `US_CHUNK` sessions."""
    out = SCANS["US"]
    out.mkdir(parents=True, exist_ok=True)
    rules = sorted({m.decode() for m in re.findall(rb"scan-setups\.2026-\d\d-\d\d\.\d+", SCAN_EXE.read_bytes())})
    digest = hashlib.sha256(SCAN_EXE.read_bytes()).hexdigest()
    engine = {"path": str(SCAN_EXE), "sha256": digest, "setup_rule": rules, "every": every, "floor": US_FLOOR,
              "sessions_back": US_SESSIONS_BACK}
    old = out / "scan_engine.json"
    if old.exists():
        engine["peaks_mib"] = json.loads(old.read_text(encoding="utf-8")).get("peaks_mib", {})
    (out / "scan_engine.json").write_text(json.dumps(engine, indent=1), encoding="utf-8")
    log(f"scan US: {SCAN_EXE} {rules} sha256 {digest[:12]}")
    for k, lo in enumerate(range(0, US_SESSIONS_BACK, US_CHUNK)):
        target = out / f"scan_US_{k:02d}.parquet"
        if target.exists():
            log(f"  skip {target.name} (exists)")
            continue
        hi = min(lo + US_CHUNK, US_SESSIONS_BACK)
        months = min(240, (hi + 330) // 20 + 2)  # l2_candidates.scan: the oldest decision + the 310-bar window
        cmd = [str(SCAN_EXE), "scan-setups", "--market", "US", "--data-root", str(REPO / "data"),
               "--out", str(target), "--offsets", ",".join(str(o) for o in range(lo, hi, every)), "--horizon", "0",
               "--months", str(months), "--min-turnover", str(US_FLOOR), "--floors", str(US_FLOOR), "--threads", "2"]
        t = time.time()
        log(f"scan US chunk {k} offsets {lo}..{hi - 1} every {every}, months {months}")
        done = subprocess.run(cmd, capture_output=True, text=True, encoding="utf-8", errors="replace", check=False)
        (out / f"scan_US_{k:02d}.log").write_text(done.stdout + done.stderr, encoding="utf-8")
        if done.returncode != 0:
            raise SystemExit(f"scan-setups chunk {k} exit {done.returncode}: {done.stderr[-2000:]}")
        peak = re.findall(r"peak working set ([0-9.]+) MiB", done.stdout + done.stderr)
        peak_mib = float(peak[-1]) if peak else None
        engine.setdefault("peaks_mib", {})[target.name] = peak_mib
        (out / "scan_engine.json").write_text(json.dumps(engine, indent=1), encoding="utf-8")
        log(f"  done {time.time() - t:.0f}s, peak working set {peak_mib} MiB")
        if peak_mib is None or peak_mib > PEAK_LIMIT_MIB:
            raise SystemExit(f"chunk {k} peak {peak_mib} MiB (limit {PEAK_LIMIT_MIB}): stopped before the next chunk")


def measure(every: int, market: str = "KR") -> None:
    OUT.mkdir(parents=True, exist_ok=True)
    mem, old = e1p(every, market)
    log(f"sample: {mem['as_of'].nunique()} sessions, {len(mem):,} stock-days; .4/.5 A3 rows {len(old):,}")
    want = mem.groupby("instrument")["as_of"].apply(set).to_dict()
    hits, ready, reasons, tt_n, judged = Counter(), Counter(), {p: Counter() for p in PAIRS}, 0, 0
    for sym, b in lanes(sorted(want), market):
        days = np.asarray([int(d) for d in b["days"]])
        epoch = (pd.to_datetime(days.astype(str)) - pd.Timestamp("1970-01-01")).days.to_numpy()
        pos = {int(e): i for i, e in enumerate(epoch)}
        bars = to_bars(b)
        for as_of in want[sym]:
            t = pos.get(int(as_of))
            if t is None or t + 1 < WINDOW:
                continue
            out, tt = judge(bars[t + 1 - WINDOW:t + 1])
            judged += 1
            tt_n += tt
            for pair, (base, why, rd) in out.items():
                if base is not None:
                    hits[pair] += 1
                    ready[pair] += rd
                for r in why:
                    reasons[pair][r] += 1
    old_hits = old.groupby("setup").size().to_dict()
    old_ready = old[old["bucket"] == "READY"].groupby("setup").size().to_dict()
    rep = {"market": market, "sample_sessions": int(mem["as_of"].nunique()), "stock_days_judged": judged,
           "template_pass": tt_n, "pairs": {}}
    for p in PAIRS:
        rep["pairs"][p] = {"old_hits": int(old_hits.get(p, 0)), "old_ready": int(old_ready.get(p, 0)),
                           "new_hits": hits[p], "new_ready": ready[p],
                           "change_hits": (hits[p] / old_hits[p] - 1) if old_hits.get(p) else None,
                           "rejections": dict(reasons[p].most_common(12))}
    name = f"measure_every{every}.json" if market == "KR" else f"measure_{market}_every{every}.json"
    (OUT / name).write_text(json.dumps(rep, ensure_ascii=False, indent=1), encoding="utf-8")
    log(json.dumps({p: {k: v for k, v in rep["pairs"][p].items() if k != "rejections"} for p in PAIRS}))


# ---- the parity fixture (lead 46 2026-10-13: the mirror is read only after the Rust golden agrees)

PRICE_DECIMALS = 4
REJECTS_PER_REASON = 4


def raw_bases(window):
    """Each base as `bases_v2` states it on the structure (no template gate, no hit filter), and the template."""
    structure = window[:-1]
    s = swings(structure)
    out = {"A3_CUP_HANDLE": cup(structure, s), "A3_VCP": vcp(structure, s), "A3_FLAT_BASE": flat(structure, s),
           "A3_DOUBLE_BOTTOM": double_bottom(structure, s, [b.close for b in window])}
    return out, template_pass(window)


def stated(base, reasons, pair):
    if base is None:
        return {"err": sorted(reasons)}
    ok = {"pivot": base["pivot"], "pivot_at": base["pivot_at"], "invalidation": base["x"],
          "invalidation_at": base["x_at"], "start_at": base["start_at"], "depths": base["depths"]}
    if pair == "A3_DOUBLE_BOTTOM":
        ok["shakeout"] = bool(base["shakeout"])
    return {"ok": ok}


def fixture(every: int, per: int) -> None:
    """`per` stock-days with each base and, spread over its rejection reasons, `per // 2` without — chosen by a
    hash of (instrument, session), so the same lake gives the same cases. Prices at four decimals (the lane is
    adjusted; the Rust side builds its bars at that scale), the expectations judged on the stored values."""
    mem, _ = e1p(every)
    want = mem.groupby("instrument")["as_of"].apply(set).to_dict()
    log(f"fixture: {mem['as_of'].nunique()} sessions, {len(mem):,} stock-days")
    hits = {p: [] for p in PAIRS}
    rejects: dict[tuple[str, str], list] = {}

    def keep(heap, cap, item):
        if len(heap) < cap:
            heapq.heappush(heap, item)
        elif item[0] > heap[0][0]:
            heapq.heapreplace(heap, item)

    for sym, b in lanes(sorted(want)):
        days = np.asarray([int(d) for d in b["days"]])
        epoch = (pd.to_datetime(days.astype(str)) - pd.Timestamp("1970-01-01")).days.to_numpy()
        pos = {int(e): i for i, e in enumerate(epoch)}
        vol = [0 if v is None else int(v) for v in b["volume"]]
        rows = [(round(o, PRICE_DECIMALS), round(h, PRICE_DECIMALS), round(lo, PRICE_DECIMALS),
                 round(c, PRICE_DECIMALS), v) for o, h, lo, c, v in zip(b["open"], b["high"], b["low"], b["close"], vol)]
        for as_of in want[sym]:
            t = pos.get(int(as_of))
            if t is None or t + 1 < WINDOW:
                continue
            window_rows = rows[t + 1 - WINDOW:t + 1]
            window = [B(o, h, lo, c, float(v)) for o, h, lo, c, v in window_rows]
            out, _ = raw_bases(window)
            # Smallest hashes kept: a heap of the negated hash.
            key = -zlib.crc32(f"{sym}:{int(as_of)}".encode())
            case = (key, sym, int(as_of), window_rows)
            for pair, (base, reasons) in out.items():
                if base is not None:
                    keep(hits[pair], per, case)
                elif reasons:
                    keep(rejects.setdefault((pair, reasons[0]), []), REJECTS_PER_REASON, case)
    chosen: dict[tuple[str, int], dict] = {}

    def take(case, why):
        _, sym, as_of, window_rows = case
        held = chosen.setdefault((sym, as_of), {"rows": window_rows, "selected_for": []})
        held["selected_for"].append(why)

    for pair in PAIRS:
        for case in sorted(hits[pair], reverse=True):
            take(case, f"{pair}:base")
        reasons = sorted((r for (p, r) in rejects if p == pair), key=lambda r: -len(rejects[(pair, r)]))
        queues = {r: sorted(rejects[(pair, r)], reverse=True) for r in reasons}
        taken = 0
        while taken < per // 2 and any(queues.values()):
            for r in reasons:
                if queues[r] and taken < per // 2:
                    take(queues[r].pop(0), f"{pair}:rejected:{r}")
                    taken += 1
    cases = []
    for (sym, as_of), held in sorted(chosen.items()):
        window = [B(o, h, lo, c, float(v)) for o, h, lo, c, v in held["rows"]]
        out, tt = raw_bases(window)
        cases.append({
            "instrument": sym,
            "as_of": str(as_of),
            "selected_for": held["selected_for"],
            "bars": [list(r) for r in held["rows"]],
            "template": tt,
            "bases": {pair: stated(base, reasons, pair) for pair, (base, reasons) in out.items()},
        })
    doc = {
        "what": "A3 bases rule scan-setups.2026-10-13.6 (bases_v2) and the trend template, as the measurement's "
                "Python mirror states them (scripts/research/a3v2_measure.py fixture)",
        "sample": f"E1' member stock-days (KR), every {every}th session; {per} with each base, {per // 2} without "
                  "per base spread over its rejection reasons; chosen by crc32(instrument:session)",
        "window": WINDOW,
        "price_decimals": PRICE_DECIMALS,
        "bars": "[open, high, low, close, volume], oldest first; the last bar is the judged one",
        "cases": cases,
    }
    FIXTURE.parent.mkdir(parents=True, exist_ok=True)
    FIXTURE.write_text(json.dumps(doc, ensure_ascii=False, separators=(",", ":")), encoding="utf-8")
    by = Counter(w.split(":")[0] + ":" + w.split(":")[1] for c in cases for w in c["selected_for"])
    log(f"fixture: {len(cases)} cases, {FIXTURE.stat().st_size:,} bytes -> {FIXTURE}")
    log(json.dumps(dict(sorted(by.items()))))


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("cmd", choices=["measure", "fixture", "scan"])
    ap.add_argument("--market", choices=["KR", "US"], default="KR")
    ap.add_argument("--every", type=int, default=10)
    ap.add_argument("--per", type=int, default=20)
    a = ap.parse_args()
    if a.cmd == "fixture":
        if a.market != "KR":
            raise SystemExit("the parity fixture is KR (the definitions are market-free)")
        fixture(a.every, a.per)
    elif a.cmd == "scan":
        if a.market != "US":
            raise SystemExit("KR reads E1' scan (data/research/l2-e1p/scan)")
        scan_us(a.every)
    else:
        measure(a.every, a.market)


if __name__ == "__main__":
    main()
