"""관리 규칙 시뮬레이션 — 같은 진입에서 현행 S04 관리(안 A)와 대표님 관리(안 B·B2)를 일봉으로 비교한다.

사전등록: docs/research/2026-10-06-acc-factor-search/PREREGISTRATION.md §8 (23be5a90). 진입 집합은
acc_factor_search.py 의 panel_KR.parquet 에서 같은 점수 규칙으로 뽑는다.

    python scripts/research/acc_management_sim.py --market KR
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
CONFIGS = (
    ("near_high+vol_contract+turnover_surge", ("near_high", "vol_contract", "turnover_surge"), 0.05),
    ("mom_6+trend_tpl+low_vol", ("mom_6", "trend_tpl", "low_vol"), 0.10),
    ("BASELINE:trend_tpl_only", None, None),
)
VARIANTS = {
    "A_current": {"k": 3.0, "tp": True, "time": True},
    "B_owner_k3": {"k": 3.0, "tp": False, "time": False},
    "B2_owner_k2": {"k": 2.0, "tp": False, "time": False},
    # 사후 추가(README "사후 추가" — A·B 결과를 본 뒤): R 배수 대신 일봉 구조로 손절을 올리고 불타기한다.
    "C_struct": {"k": None, "tp": False, "time": False, "struct": True, "be_fallback": None},
    "C2_struct_be15": {"k": None, "tp": False, "time": False, "struct": True, "be_fallback": 1.5},
}
STRUCT_CUSHION_ATR = 0.3


def log(msg: str) -> None:
    print(f"{time.strftime('%H:%M:%S')} {msg}", flush=True)


def atr14(h: pd.DataFrame, lo: pd.DataFrame, c: pd.DataFrame) -> pd.DataFrame:
    pc = c.shift(1).to_numpy(dtype=np.float64)
    hh, ll = h.to_numpy(dtype=np.float64), lo.to_numpy(dtype=np.float64)
    tr = np.fmax(np.fmax(hh - ll, np.abs(hh - pc)), np.abs(ll - pc))
    return pd.DataFrame(tr, index=c.index, columns=c.columns).rolling(14, min_periods=12).mean()


def simulate(o, h, lo, c, seg, atr, e, entry, stop0, R, v) -> dict:
    """One trade from session index e (entry at o[e]). Lists are the name's full series."""
    n = len(c)
    legs = [(1.0, entry)]
    qty = 1.0
    last_leg = 1.0
    realized = 0.0
    cost = HALF_COST * entry
    stop, stop_kind = stop0, "STOP_INITIAL"
    mfe = 0.0
    adds = 0
    struct = v.get("struct", False)
    last_pivot = None
    hl_since_add = False
    swing_ref = entry
    tp1 = tp2 = False
    start_seg = seg[e]
    exit_px = None
    reason = None
    t = e
    last_close = entry
    last_t = e
    while t < n:
        if seg[t] != start_seg and not math.isnan(seg[t]):
            exit_px, reason = last_close, "CUT"
            t = last_t
            break
        ot, ht, lt, ct = o[t], h[t], lo[t], c[t]
        if math.isnan(ct) or math.isnan(lt) or math.isnan(ht):
            t += 1
            continue
        if math.isnan(ot):
            ot = ct
        if t > e and ot <= stop:
            exit_px, reason = ot, stop_kind
            break
        if lt <= stop:
            exit_px, reason = stop, stop_kind
            break
        mfe = max(mfe, ht - entry)
        mr = mfe / R
        if struct:
            if v["be_fallback"] is not None and mr >= v["be_fallback"] and stop < entry:
                stop, stop_kind = entry, "STOP_BREAKEVEN"
            pv = t - 2
            if (pv - 2 >= e and not any(math.isnan(lo[x]) for x in range(pv - 2, t + 1))
                    and lo[pv] < min(lo[pv - 2], lo[pv - 1], lo[pv + 1], lo[pv + 2])):
                if last_pivot is None or lo[pv] > last_pivot:
                    a_prev = atr[t - 1]
                    cand = lo[pv] - STRUCT_CUSHION_ATR * a_prev if not math.isnan(a_prev) else lo[pv]
                    if cand > stop:
                        stop, stop_kind = cand, "STOP_STRUCT"
                    swing_ref = max(h[x] for x in range(e, pv + 1) if not math.isnan(h[x]))
                    hl_since_add = True
                last_pivot = lo[pv]
            avg = sum(q * p_ for q, p_ in legs) / sum(q for q, _ in legs)
            if hl_since_add and adds < 3 and ct > swing_ref and stop >= avg:
                q = last_leg * 0.5
                legs.append((q, ct))
                qty += q
                cost += HALF_COST * q * ct
                last_leg = q
                adds += 1
                hl_since_add = False
            last_close, last_t = ct, t
            t += 1
            continue
        if v["tp"]:
            if not tp1 and mr >= 1.0:
                px = max(ot, entry + R)
                q = qty * 0.25
                realized += q * px
                cost += HALF_COST * q * px
                qty -= q
                tp1 = True
            if not tp2 and mr >= 3.0:
                px = max(ot, entry + 3 * R)
                q = qty * 0.33
                realized += q * px
                cost += HALF_COST * q * px
                qty -= q
                tp2 = True
        while adds < 3 and mr >= adds + 1:
            px = max(ot, entry + (adds + 1) * R)
            q = last_leg * 0.5
            legs.append((q, px))
            qty += q
            cost += HALF_COST * q * px
            last_leg = q
            adds += 1
        if mr >= 0.75 and stop < entry:
            stop, stop_kind = entry, "STOP_BREAKEVEN"
        a_prev = atr[t - 1] if t > 0 else float("nan")
        if mr >= 2.0 and not math.isnan(a_prev):
            trail = entry + mfe - v["k"] * a_prev
            if trail > stop:
                stop, stop_kind = trail, "STOP_TRAIL"
        held = t - e + 1
        last_close, last_t = ct, t
        if v["time"]:
            if held >= 5 and mr < 0.5:
                exit_px, reason = ct, "TIME_STOP"
                break
            if held >= 60:
                exit_px, reason = ct, "HOLDING_LIMIT"
                break
        t += 1
    if exit_px is None:
        exit_px, reason, t = last_close, ("DELISTED_OR_END" if last_t < n - 1 else "OPEN"), last_t
    cost_in = sum(q * p for q, p in legs)
    pnl = realized + qty * exit_px - cost_in
    cost += HALF_COST * qty * exit_px
    return {
        "net_r": (pnl - cost) / R, "mfe_r": mfe / R, "base_exit_r": (exit_px - entry) / R,
        "reason": reason, "held": t - e + 1, "exit_t": t, "adds": adds,
    }


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--market", default="KR", choices=("KR",))
    a = ap.parse_args()
    market = a.market
    df = pd.read_parquet(afs.OUT / f"panel_{market}.parquet")
    df["date"] = pd.to_datetime(df["date"])
    ids = afs.common_filter(market, afs.lake_instruments(market))
    p = afs.read_panel(market, ids, pd.Timestamp.today().strftime("%Y-%m-%d"))
    sessions = p["close"].index
    pos = {d: i for i, d in enumerate(sessions)}
    atr = atr14(p["high"], p["low"], p["close"])
    low20 = p["low"].rolling(20, min_periods=18).min()
    col = {n: j for j, n in enumerate(p["close"].columns)}
    arr = {k: p[k].to_numpy(dtype=np.float64) for k in ("open", "high", "low", "close", "seg")}
    atr_a, low20_a = atr.to_numpy(dtype=np.float64), low20.to_numpy(dtype=np.float64)
    series_cache: dict[int, tuple] = {}

    def series(j: int):
        if j not in series_cache:
            cols = [arr[k][:, j].tolist() for k in ("open", "high", "low", "close", "seg")]
            series_cache[j] = (*cols, atr_a[:, j].tolist())
        return series_cache[j]

    out = []
    for cname, factors, grade in CONFIGS:
        if factors is None:
            sel = df["trend_tpl"] >= 1
            picks = df[sel]
        else:
            score = afs.pct_rank(df, factors)
            picks = df.loc[afs.pick(df, score, grade).pipe(lambda s: s[s].index)]
        skipped = {"no_entry": 0, "too_wide": 0, "below_stop": 0}
        trades = 0
        for _, r in picks.iterrows():
            i, j = pos[r["date"]], col[r["instrument_id"]]
            e = i + 1
            if e >= len(sessions):
                skipped["no_entry"] += 1
                continue
            o, h, lo, c, seg, at = series(j)
            entry = o[e]
            x, a_i = low20_a[i, j], atr_a[i, j]
            if any(math.isnan(v) for v in (entry, x, a_i)) or seg[e] != seg[i]:
                skipped["no_entry"] += 1
                continue
            stop0 = x - 0.5 * a_i
            if entry <= stop0:
                skipped["below_stop"] += 1
                continue
            if (entry - stop0) / entry > WIDTH_CAP:
                skipped["too_wide"] += 1
                continue
            R = entry - stop0
            trades += 1
            for vname, v in VARIANTS.items():
                res = simulate(o, h, lo, c, seg, at, e, entry, stop0, R, v)
                res.update({"config": cname, "variant": vname, "instrument_id": r["instrument_id"], "date": r["date"],
                            "exit_date": sessions[res.pop("exit_t")]})
                out.append(res)
        log(f"{cname}: picks {len(picks)} trades {trades} skipped {skipped}")
    res = pd.DataFrame(out)
    res.to_parquet(afs.OUT / f"mgmt_{market}.parquet", index=False)
    report(res)
    return 0


def report(res: pd.DataFrame) -> None:
    res["period"] = np.where(res["date"] < afs.HOLDOUT_FROM, "train", "holdout")
    rows = []
    for (cfg, var, per), g in res.groupby(["config", "variant", "period"]):
        closed = g[g["reason"] != "OPEN"]
        wins, losses = g.loc[g["net_r"] > 0, "net_r"], g.loc[g["net_r"] <= 0, "net_r"]
        eq = g.sort_values("exit_date")["net_r"].cumsum()
        rows.append({
            "config": cfg, "variant": var, "period": per, "trades": len(g), "open": int((g["reason"] == "OPEN").sum()),
            "exp_r": g["net_r"].mean(), "median_r": g["net_r"].median(), "win": (g["net_r"] > 0).mean(),
            "pf": wins.sum() / -losses.sum() if losses.sum() < 0 else np.nan,
            "p90_r": g["net_r"].quantile(0.9), "giveback_r": (closed["mfe_r"] - closed["base_exit_r"]).median(),
            "held_med": g["held"].median(), "held_p90": g["held"].quantile(0.9),
            "maxdd_r": (eq.cummax() - eq).max(), "adds_avg": g["adds"].mean(),
        })
    t = pd.DataFrame(rows)
    with pd.option_context("display.width", 250, "display.max_columns", 30, "display.float_format", "{:.3f}".format):
        print(t.to_string(index=False))
        mix = res.groupby(["config", "variant", "period"])["reason"].value_counts(normalize=True).unstack(fill_value=0)
        print(mix.to_string())
    t.to_csv(afs.OUT / "mgmt_KR_summary.csv", index=False)


if __name__ == "__main__":
    raise SystemExit(main())
