"""전략 유형별 익절 규칙 비교 — 1.4.0 구조 사다리(L0) 위에 익절 규칙 하나씩.

사전등록: docs/research/2026-10-06-acc-factor-search/PREREGISTRATION.md §9 (c5a1c198).

    python scripts/research/exit_rules_sim.py --market KR
    python scripts/research/exit_rules_sim.py --market US
"""

from __future__ import annotations

import argparse
import math
import sys
import time
from pathlib import Path

import numpy as np
import pandas as pd

sys.path.insert(0, str(Path(__file__).resolve().parent))
import acc_factor_search as afs

HALF_COST = afs.COST / 2
WIDTH_CAP = 0.08
COOLDOWN = 20
CUSHION_ATR = 0.3
BE_FALLBACK_R = 1.5
BE_COST = 0.003
VARIANTS = ("L0", "CLX_FULL3", "CLX_FULL4", "CLX_HALF3", "CLX_TIGHT3", "ONEIL25", "RUN7", "P2R_HALF",
            "P3R_THIRD", "TGT2R")


def log(msg: str) -> None:
    print(f"{time.strftime('%H:%M:%S')} {msg}", flush=True)


def features(p: dict[str, pd.DataFrame]) -> dict[str, np.ndarray]:
    h, lo, c, tv = (p[k] for k in ("high", "low", "close", "turnover"))
    pc = c.shift(1)
    tr = np.fmax(np.fmax((h - lo).to_numpy(), (h - pc).abs().to_numpy()), (lo - pc).abs().to_numpy())
    atr = pd.DataFrame(tr, index=c.index, columns=c.columns).ewm(alpha=1 / 14, adjust=False, min_periods=14).mean()
    f = {
        "atr": atr,
        "ema20": c.ewm(span=20, adjust=False, min_periods=20).mean(),
        "sma20": c.rolling(20, min_periods=18).mean(),
        "sd20": c.rolling(20, min_periods=18).std(),
        "sma50": c.rolling(50, min_periods=45).mean(),
        "sma200": c.rolling(200, min_periods=180).mean(),
        "hi60": h.rolling(60, min_periods=55).max().shift(1),
        "tv20": tv.rolling(20, min_periods=18).mean(),
        "tv50": tv.rolling(50, min_periods=45).mean(),
        "low20": lo.rolling(20, min_periods=18).min(),
    }
    return {k: v.to_numpy(dtype=np.float64) for k, v in f.items()}


def signals(market: str, p, f) -> dict[str, np.ndarray]:
    c = p["close"].to_numpy(dtype=np.float64)
    h = p["high"].to_numpy(dtype=np.float64)
    tv = p["turnover"].to_numpy(dtype=np.float64)
    pc = np.vstack([np.full((1, c.shape[1]), np.nan), c[:-1]])
    ph = np.vstack([np.full((1, c.shape[1]), np.nan), h[:-1]])
    pema = np.vstack([np.full((1, c.shape[1]), np.nan), f["ema20"][:-1]])
    with np.errstate(invalid="ignore"):
        liquid = (c >= afs.MIN_PRICE[market]) & (f["tv20"] >= afs.MIN_TURNOVER[market])
        up = c > pc
        down3 = (~up) & np.vstack([np.zeros((1, c.shape[1]), bool), ~up[:-1]]) & np.vstack(
            [np.zeros((2, c.shape[1]), bool), ~up[:-2]])
        sma50_up = f["sma50"] > np.vstack([np.full((20, c.shape[1]), np.nan), f["sma50"][:-20]])
        out = {
            "BREAKOUT": liquid & (c > f["hi60"]) & (tv >= 1.5 * f["tv50"]) & (c > f["sma50"]) & (c > f["sma200"]),
            "PULLBACK": liquid & (c > f["sma200"]) & sma50_up & (pc < pema) & (c > ph),
            "MEANREV": liquid & (c > f["sma200"]) & down3 & (c < f["sma20"] - 2 * f["sd20"]),
        }
    return out


def simulate(o, h, lo, c, seg, atr, ema20, e, entry, stop0, R, rule):
    """C2 (1.4.0 ladder) plus one profit-taking rule. Lists are one name's series."""
    n = len(c)
    legs = [(1.0, entry)]
    qty = 1.0
    last_leg = 1.0
    realized = 0.0
    cost = HALF_COST * entry
    stop, kind = stop0, "STOP_INITIAL"
    mfe = 0.0
    adds = 0
    last_pivot = None
    hl_since_add = False
    swing_ref = entry
    done = set()
    start_seg = seg[e]
    exit_px = reason = None
    last_close, last_t = entry, e
    closes: list[float] = []
    t = e

    def sell(frac: float, px: float) -> None:
        nonlocal qty, realized, cost
        q = qty * frac
        realized += q * px
        cost += HALF_COST * q * px
        qty -= q

    while t < n:
        if seg[t] != start_seg and not math.isnan(seg[t]):
            exit_px, reason, t = last_close, "CUT", last_t
            break
        ot, ht, lt, ct = o[t], h[t], lo[t], c[t]
        if math.isnan(ct) or math.isnan(lt) or math.isnan(ht):
            t += 1
            continue
        if math.isnan(ot):
            ot = ct
        if t > e and ot <= stop:
            exit_px, reason = ot, kind
            break
        if lt <= stop:
            exit_px, reason = stop, kind
            break
        mfe = max(mfe, ht - entry)
        mr = mfe / R
        # intraday targets (R levels)
        if rule == "TGT2R" and ht >= entry + 2 * R:
            exit_px, reason = max(ot, entry + 2 * R), "TARGET"
            break
        if rule == "P2R_HALF" and "p" not in done and ht >= entry + 2 * R:
            sell(0.5, max(ot, entry + 2 * R))
            done.add("p")
        if rule == "P3R_THIRD" and "p" not in done and ht >= entry + 3 * R:
            sell(1 / 3, max(ot, entry + 3 * R))
            done.add("p")
        # C2 ladder
        if mr >= BE_FALLBACK_R and stop < entry * (1 + BE_COST):
            stop, kind = entry * (1 + BE_COST), "STOP_BREAKEVEN"
        pv = t - 2
        if (pv - 2 >= e and not any(math.isnan(lo[x]) for x in range(pv - 2, t + 1))
                and lo[pv] < min(lo[pv - 2], lo[pv - 1], lo[pv + 1], lo[pv + 2])):
            if last_pivot is None or lo[pv] > last_pivot:
                a_prev = atr[t - 1]
                cand = lo[pv] - CUSHION_ATR * a_prev if not math.isnan(a_prev) else lo[pv]
                if cand > stop and cand < ct:
                    stop, kind = cand, "STOP_STRUCT"
                swing_ref = max(h[x] for x in range(e, pv + 1) if not math.isnan(h[x]))
                hl_since_add = True
            last_pivot = lo[pv]
        avg = sum(q * p_ for q, p_ in legs) / sum(q for q, _ in legs)
        if hl_since_add and adds < 3 and ct > swing_ref and stop >= avg and qty > 0:
            ok = not (math.isnan(ema20[t]) or math.isnan(atr[t])) and ct <= ema20[t] + 3 * atr[t]
            if ok:
                q = last_leg * 0.5
                legs.append((q, ct))
                qty += q
                cost += HALF_COST * q * ct
                last_leg = q
                adds += 1
            hl_since_add = False
        # close-based rules
        closes.append(ct)
        held = t - e + 1
        line_ema, line_atr = ema20[t], atr[t]
        known = not (math.isnan(line_ema) or math.isnan(line_atr))
        hot3 = known and ct > line_ema + 3 * line_atr
        hot4 = known and ct > line_ema + 4 * line_atr
        if rule == "CLX_FULL3" and hot3:
            exit_px, reason = ct, "CLIMAX"
            break
        if rule == "CLX_FULL4" and hot4:
            exit_px, reason = ct, "CLIMAX"
            break
        if rule == "CLX_HALF3" and "c" not in done and hot3:
            sell(0.5, ct)
            done.add("c")
            if lt > stop:
                stop, kind = lt, "STOP_CLIMAX"
        if rule == "CLX_TIGHT3" and hot3 and lt > stop:
            stop, kind = lt, "STOP_CLIMAX"
        if rule == "ONEIL25" and held <= 15 and ct >= entry * 1.25:
            exit_px, reason = ct, "ONEIL25"
            break
        if rule == "RUN7" and len(closes) >= 9 and ct >= entry * 1.15:
            ups = sum(closes[i] > closes[i - 1] for i in range(len(closes) - 8, len(closes)))
            if ups >= 7:
                exit_px, reason = ct, "RUN7"
                break
        last_close, last_t = ct, t
        t += 1
    if exit_px is None:
        exit_px, reason, t = last_close, ("DELISTED_OR_END" if last_t < n - 1 else "OPEN"), last_t
    cost_in = sum(q * p_ for q, p_ in legs)
    held_qty_total = sum(q for q, _ in legs)
    # realized already includes partial sells; the rest leaves at exit_px
    pnl = realized + qty * exit_px - cost_in
    cost += HALF_COST * qty * exit_px
    del held_qty_total
    return {"net_r": (pnl - cost) / R, "mfe_r": mfe / R, "reason": reason, "held": t - e + 1, "adds": adds}


def run(market: str) -> pd.DataFrame:
    ids = afs.common_filter(market, afs.lake_instruments(market))
    p = afs.read_panel(market, ids, pd.Timestamp.today().strftime("%Y-%m-%d"))
    sessions = p["close"].index
    f = features(p)
    sig = signals(market, p, f)
    arr = {k: p[k].to_numpy(dtype=np.float64) for k in ("open", "high", "low", "close", "seg")}
    first = afs.FIRST_FORMATION[market]
    rows = []
    cache: dict[int, tuple] = {}
    for kind, mask in sig.items():
        mask = mask.copy()
        mask[sessions < first] = False
        ts, js = np.nonzero(mask)
        order = np.lexsort((ts, js))
        last_sig: dict[int, int] = {}
        taken = skipped = 0
        for k in order:
            t, j = int(ts[k]), int(js[k])
            if j in last_sig and t - last_sig[j] < COOLDOWN:
                continue
            last_sig[j] = t
            e = t + 1
            if e >= len(sessions):
                continue
            if j not in cache:
                cols = [arr[x][:, j].tolist() for x in ("open", "high", "low", "close", "seg")]
                cache[j] = (*cols, f["atr"][:, j].tolist(), f["ema20"][:, j].tolist())
            o, h, lo, c, seg, atr, ema20 = cache[j]
            entry, x, a = o[e], f["low20"][t, j], f["atr"][t, j]
            if any(math.isnan(v) for v in (entry, x, a)) or seg[e] != seg[t]:
                skipped += 1
                continue
            stop0 = x - 0.5 * a
            if entry <= stop0 or (entry - stop0) / entry > WIDTH_CAP:
                skipped += 1
                continue
            R = entry - stop0
            taken += 1
            for rule in VARIANTS:
                res = simulate(o, h, lo, c, seg, atr, ema20, e, entry, stop0, R, rule)
                res.update({"kind": kind, "rule": rule, "date": sessions[t], "j": j})
                rows.append(res)
        log(f"{market} {kind}: trades {taken} skipped {skipped}")
    out = pd.DataFrame(rows)
    out["market"] = market
    return out


def report(df: pd.DataFrame) -> pd.DataFrame:
    df["period"] = np.where(df["date"] < afs.HOLDOUT_FROM, "train", "holdout")
    base = df[df["rule"] == "L0"].set_index(["kind", "date", "j"])["net_r"]
    rows = []
    for (kind, rule, period), g in df.groupby(["kind", "rule", "period"]):
        b = base.reindex(pd.MultiIndex.from_frame(g[["kind", "date", "j"]])).to_numpy()
        diff = g["net_r"].to_numpy() - b
        sd = diff.std(ddof=1)
        rows.append({
            "kind": kind, "rule": rule, "period": period, "trades": len(g), "exp_r": g["net_r"].mean(),
            "diff_vs_L0": diff.mean(), "t_diff": diff.mean() / (sd / math.sqrt(len(diff))) if sd > 0 else 0.0,
            "win": (g["net_r"] > 0).mean(), "p90_r": g["net_r"].quantile(0.9), "held_med": g["held"].median(),
        })
    return pd.DataFrame(rows)


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--market", choices=("KR", "US"), required=True)
    a = ap.parse_args()
    df = run(a.market)
    df.to_parquet(afs.OUT / f"exit_rules_{a.market}.parquet", index=False)
    rep = report(df)
    rep.to_csv(afs.OUT / f"exit_rules_{a.market}_summary.csv", index=False)
    with pd.option_context("display.width", 250, "display.max_rows", 200, "display.float_format", "{:.3f}".format):
        for period in ("train", "holdout"):
            print(f"== {a.market} {period}")
            print(rep[rep["period"] == period].drop(columns="period").to_string(index=False))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
