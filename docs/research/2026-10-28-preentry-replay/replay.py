"""PB-BRK pre-breakout entry replay (lead design 2026-10-28, criteria fixed before results).

Read-only: lake setup_events gen CURRENT (rule scan-setups.2026-10-18.8, the scan's own events) and
canonical D1 bars (CURRENT generation per period). Nothing is written but this script's stdout/CSV
in the scratchpad.

POPULATION: the PB-BRK pairs of the deployed discovery rules (D1_SETUPS_BREAKOUT_V2 = S04: A1 A2 A3x4
A5(T2,T3) A6 A7 A8(T3) A9; D1_SETUPS_EARLY_UPTREND_V1 = S13: E5 T2), candidate shape (bucket READY,
proximity_ok, not observe_only), base under the pivot (fired = False, close < E). One row per event
(the ledger opens an event the first session a setup hits an instrument).

DECISION: after the event session's close (E, X, ATR14 known then). The scenario lives 5 sessions.
OLD arm  = print at E (setups::track's T2 rule: open >= E fills at the open within the 3 % chase cap,
           else the high reaching E fills at E); before the fill a D1 close < X(1-b) or a low <= H
           voids the scenario.
NEW arm  = resting DAY limit at E_pre = E - m*ATR every session of the life; fills at min(open,
           E_pre) when the low reaches it; a D1 close > E before the fill = breakout without the
           pre-entry (no chase; the pair moves to PB-BRK-PB - counted, not simulated); an open at or
           under X is not placed that session (D6); a close < X(1-b) voids.
STOPS    (v2, after run 1 showed the scan's X ~3.6 ATR deep - the live X is the band / FIX-1025 H1
           X, median ~1.5 ATR under the fill on the 1.10.0 lots - the stop model was replaced by a
           live-like proxy before any parameter or ship reading; run 1 is kept as replay_v1_scanx):
           a "support band" = a confirmed D1 swing low (lower than the 2 bars each side, completed
           at or before the event bar, last 120 bars) above the scan's X.
           OLD-stop (H1 proxy): X = the highest such low x(1-b) with E - (X - 0.25 ATR) >= 1 ATR,
           none -> the scan's X; H = X - 0.25 ATR. NEW-stop (item 2): the same rule against the
           scenario's own line, then X = min(that, line - 1.0 ATR). Exits: a low <= H (at min(open,H)),
           a D1 close < X(1 - 50 bp) (at that close). Width cap 20 % of the entry line (no trade over).
METRICS  = per filled lot: entry vs pivot (fill - E)/ATR; stopped within 2 sessions (the fill session
           or the next); MFE5 = max high over the 5 sessions after the fill session - fill, MAE5 = min
           low over the fill session and the 5 after - fill, both /ATR; net5 = exit by the stops else
           the 5th session's close after the fill, minus the round trip (KR 0.33 %, US 0.60 % - the
           ledger's own gross - net). Fill rate = fills / candidates whose life is fully observed.
SPLIT    = m chosen on the CALIBRATION window (events before the evaluation window) by: highest
           median net5 among m with calibration fill rate >= 45 %. EVALUATION = the last 60 sessions
           to the ledger's last event date (2026-10-23).
SHIP     = NEW (pre-entry + new stops) vs OLD (print at E + old stops) on EVALUATION:
           median entry >= 0.5 ATR better AND stop-within-2 rate lower AND fill rate >= 40 %.
RECORDS  = support test (a D1 low within 0.5 ATR over SMA20 or SMA50 with the close back over it,
           within N = 5 sessions up to the event, and the event close >= 1 ATR over that window's
           low), contraction (ATR5 / ATR20 < 1), higher lows (min low of the last 5 > of the 5
           before) - split rows only, never a filter.
"""
import os, sys, math
import numpy as np
import pandas as pd
import pyarrow.parquet as pq
import pyarrow.compute as pc

LAKE = r"C:\Users\ddolm\orca\stockbot-v3\data\lake"
OUT = os.path.dirname(os.path.abspath(__file__))
PAIRS = {
    ("A1_52W_HIGH", "T2_LINE_CROSS"), ("A2_BOX_BREAKOUT", "T2_LINE_CROSS"),
    ("A3_CUP_HANDLE", "T2_LINE_CROSS"), ("A3_VCP", "T2_LINE_CROSS"),
    ("A3_DOUBLE_BOTTOM", "T2_LINE_CROSS"), ("A3_FLAT_BASE", "T2_LINE_CROSS"),
    ("A5_HIGH_TIGHT_FLAG", "T2_LINE_CROSS"), ("A5_HIGH_TIGHT_FLAG", "T3_CLOSE_CONFIRM"),
    ("A6_DONCHIAN_20", "T2_LINE_CROSS"), ("A7_DONCHIAN_55", "T2_LINE_CROSS"),
    ("A8_STAGE2_WEEKLY", "T3_CLOSE_CONFIRM"), ("A9_CONVERGING_LINES", "T2_LINE_CROSS"),
    ("E5_EARLY_UPTREND_BOS", "T2_LINE_CROSS"),
}
LIFE = 5
CUSHION = 0.25
BUF = 0.005
CHASE = 0.03
ROOM = 1.0
CAP = 0.20
COST = {"KR": 0.0033, "US": 0.0060}
EVAL_SESSIONS = 60
MS = [0.25, 0.5, 0.75, 1.0]


def events(market):
    base = fr"{LAKE}\analysis\setup_events\market={market}"
    g = open(base + r"\CURRENT").read().strip()
    t = pq.read_table(fr"{base}\gen-{g}\part-0000.parquet").to_pandas()
    t = t[[(s, tm) in PAIRS for s, tm in zip(t.setup, t.timing)]]
    t = t[(t.bucket == "READY") & t.proximity_ok & ~t.observe_only & ~t.fired]
    sc = 10.0 ** t.price_scale
    t = t.assign(E=t.entry / sc, X=t.invalidation / sc, C=t.close / sc)
    t = t[t.C < t.E]
    return t[["source_code", "event_date", "setup", "timing", "E", "X", "C", "atr"]].reset_index(drop=True)


def bars(market, codes, periods):
    frames = []
    for p in periods:
        base = fr"{LAKE}\canonical\bars\market={market}\tf=D1\period={p}"
        if not os.path.exists(base + r"\CURRENT"):
            continue
        g = open(base + r"\CURRENT").read().strip()
        d = fr"{base}\gen-{g}"
        for f in os.listdir(d):
            if not f.endswith(".parquet"):
                continue
            tb = pq.read_table(fr"{d}\{f}", columns=["instrument_id", "ts_ns", "open", "high", "low", "close", "price_scale", "revision"])
            tb = tb.filter(pc.is_in(tb["instrument_id"], value_set=__import__("pyarrow").array(sorted(codes))))
            frames.append(tb.to_pandas())
    b = pd.concat(frames)
    b = b.sort_values("revision").drop_duplicates(["instrument_id", "ts_ns"], keep="last")
    sc = 10.0 ** b.price_scale
    for c in ["open", "high", "low", "close"]:
        b[c] = b[c] / sc
    b["date"] = pd.to_datetime(b.ts_ns, unit="ns").dt.date
    return b.sort_values(["instrument_id", "date"])[["instrument_id", "date", "open", "high", "low", "close"]]


def records(h, i, atr):
    """Support test / contraction / higher lows at bar i (inclusive), from bars up to i only."""
    c = h.close.values
    lo = h.low.values
    hi = h.high.values
    if i < 55:
        return None, None, None
    s20 = pd.Series(c).rolling(20).mean().values
    s50 = pd.Series(c).rolling(50).mean().values
    touch = False
    for j in range(max(0, i - 4), i + 1):
        for s in (s20[j], s50[j]):
            if not math.isnan(s) and lo[j] <= s + 0.5 * atr and c[j] >= s:
                touch = True
    win_low = lo[max(0, i - 4): i + 1].min()
    support = touch and (c[i] - win_low) >= 1.0 * atr
    tr = np.maximum(hi[1:], c[:-1]) - np.minimum(lo[1:], c[:-1])
    tr = np.concatenate([[hi[0] - lo[0]], tr])
    contraction = tr[i - 4: i + 1].mean() < tr[i - 19: i + 1].mean()
    higher = lo[i - 4: i + 1].min() > lo[i - 9: i - 4].min()
    return support, contraction, higher


def exits(h, k, fill, x, hs, cost):
    """From fill bar k: (stopped_within_2, mfe5, mae5, net5)."""
    n = len(h)
    exit_px, exit_at = None, None
    for j in range(k, min(n, k + 6)):
        o, l, c = h.open.values[j], h.low.values[j], h.close.values[j]
        if j > k and o <= hs:
            exit_px, exit_at = o, j
            break
        if l <= hs:
            exit_px, exit_at = (min(o, hs) if j > k else hs), j
            break
        if c < x * (1 - BUF):
            exit_px, exit_at = c, j
            break
    complete5 = k + 5 < n
    if exit_px is None:
        if not complete5:
            return None
        exit_px, exit_at = h.close.values[k + 5], k + 5
    stopped2 = exit_at is not None and exit_at <= k + 1 and exit_px < fill
    if not complete5:
        mfe = mae = None
    else:
        mfe = h.high.values[k + 1: k + 6].max() - fill
        mae = h.low.values[k: k + 6].min() - fill
    net = exit_px / fill - 1 - cost
    return stopped2, mfe, mae, net


def swing_lows(h, i):
    lo = h.low.values
    out = []
    for j in range(max(2, i - 120), i - 1):
        if lo[j] < lo[j - 1] and lo[j] < lo[j - 2] and lo[j] < lo[j + 1] and lo[j] < lo[j + 2]:
            out.append(lo[j])
    return out


def h1_x(lows, line, x0, A):
    best = None
    for l in lows:
        x = l * (1 - BUF)
        if x <= x0 or x >= line:
            continue
        if line - (x - CUSHION * A) >= 1.0 * A and (best is None or x > best):
            best = x
    return x0 if best is None else best


def sim(ev, h, idx, arm, m, stop_rule, cost):
    """One event: returns dict or None (life not observed)."""
    E, X0, A = ev.E, ev.X, ev.atr
    if not (A > 0):
        return None
    n = len(h)
    if arm == "OLD":
        line = E
    else:
        line = E - m * A
        if line <= X0:
            return {"status": "NO_PRE_ENTRY"}
    lows = swing_lows(h, idx)
    if stop_rule == "SCANX":
        X = X0
    elif stop_rule == "OLDX":
        # Post-hoc sensitivity (not the ship arm): the old scenario's own X (H1 proxy against E),
        # lowered to give the pre-entry line 1 ATR of room.
        X = min(h1_x(lows, E, X0, A), line - ROOM * A)
    elif stop_rule == "OLD":
        X = h1_x(lows, line, X0, A)
    else:
        X = min(h1_x(lows, line, X0, A), line - ROOM * A)
    H = X - CUSHION * A
    if H <= 0 or (line - H) / line > CAP:
        return {"status": "TOO_WIDE"}
    for d in range(1, LIFE + 1):
        j = idx + d
        if j >= n:
            return None
        o, hi, lo, c = h.open.values[j], h.high.values[j], h.low.values[j], h.close.values[j]
        fill = None
        if arm == "OLD":
            cap = E * (1 + CHASE)
            if o >= E:
                fill = o if o <= cap else None
            elif hi >= E:
                fill = E
        else:
            if o > X:  # D6: not placed on an open at or under X
                if o <= line:
                    fill = o
                elif lo <= line:
                    fill = line
        if fill is not None:
            r = exits(h, j, fill, X, H, cost)
            if r is None:
                return {"status": "FILLED_INCOMPLETE", "fill": fill, "pivot_atr": (fill - E) / A}
            s2, mfe, mae, net = r
            return {"status": "FILLED", "fill": fill, "pivot_atr": (fill - E) / A, "stop2": s2,
                    "mfe5": None if mfe is None else mfe / A, "mae5": None if mae is None else mae / A,
                    "net5": net, "x_room": (fill - X) / A, "day": d}
        if arm == "NEW" and c > E:
            return {"status": "BROKE_OUT_UNFILLED"}
        if c < X * (1 - BUF) or lo <= H:
            return {"status": "VOID"}
    return {"status": "EXPIRED"}


def run(market):
    ev = events(market)
    ev["event_date"] = pd.to_datetime(ev.event_date).dt.date
    periods = sorted({f"{d.year:04d}-{d.month:02d}" for d in pd.date_range("2025-06-01", "2026-10-31", freq="MS")})
    b = bars(market, set(ev.source_code), periods)
    groups = {k: g.reset_index(drop=True) for k, g in b.groupby("instrument_id")}
    sessions = sorted(b.date.unique())
    last = max(ev.event_date)
    eval_start = [s for s in sessions if s <= last][-EVAL_SESSIONS]
    rows = []
    for e in ev.itertuples(index=False):
        h = groups.get(e.source_code)
        if h is None:
            continue
        pos = np.searchsorted(h.date.values, e.event_date)
        if pos >= len(h) or h.date.values[pos] != e.event_date:
            continue
        sup, con, hl = records(h, pos, e.atr)
        win = "EVAL" if e.event_date >= eval_start else "CAL"
        base = {"market": market, "code": e.source_code, "date": e.event_date, "setup": e.setup,
                "timing": e.timing, "win": win, "support": sup, "contraction": con, "higher_lows": hl,
                "dist_atr": (e.E - e.C) / e.atr if e.atr else None, "x_depth_atr": (e.E - e.X) / e.atr if e.atr else None}
        for arm, stop, m in [("OLD", "OLD", 0.0), ("OLD", "NEW", 0.0), ("OLD", "SCANX", 0.0)] + [("NEW", "NEW", m) for m in MS] + [("NEW", "OLD", m) for m in MS] + [("NEW", "OLDX", m) for m in MS]:
            r = sim(e, h, pos, arm, m, stop, COST[market])
            if r is None:
                continue
            rows.append({**base, "arm": arm, "stop": stop, "m": m, **r})
    return pd.DataFrame(rows), eval_start, last


def summarize(df, label):
    out = []
    for (arm, stop, m), g in df.groupby(["arm", "stop", "m"]):
        cand = g[g.status.isin(["FILLED", "FILLED_INCOMPLETE", "VOID", "EXPIRED", "BROKE_OUT_UNFILLED", "NO_PRE_ENTRY", "TOO_WIDE"])]
        filled = g[g.status.isin(["FILLED", "FILLED_INCOMPLETE"])]
        done = g[g.status == "FILLED"]
        out.append({
            "set": label, "arm": arm, "stop": stop, "m": m, "candidates": len(cand), "fills": len(filled),
            "fill_rate": len(filled) / len(cand) if len(cand) else float("nan"),
            "broke_out_unfilled": (g.status == "BROKE_OUT_UNFILLED").mean(),
            "no_pre_entry": (g.status == "NO_PRE_ENTRY").mean(),
            "median_entry_vs_pivot_atr": filled.pivot_atr.median(),
            "stop2_rate": done.stop2.map(lambda v: float(v in (True, "True"))).mean(), "n_done": len(done),
            "entry_vs_pivot_mean": filled.pivot_atr.mean(),
            "mfe5_med": done.mfe5.median(), "mae5_med": done.mae5.median(),
            "net5_mean": done.net5.mean(), "net5_med": done.net5.median(),
            "x_room_med": done.x_room.median(),
        })
    return pd.DataFrame(out)


if __name__ == "__main__":
    pd.set_option("display.width", 260)
    pd.set_option("display.max_columns", 30)
    allr = []
    for mk in ["KR", "US"]:
        df, eval_start, last = run(mk)
        print(mk, "eval window", eval_start, "..", last, "rows", len(df))
        allr.append(df)
    df = pd.concat(allr)
    df.to_csv(os.path.join(OUT, "replay_rows.csv"), index=False)
    cal = summarize(df[df.win == "CAL"], "CAL")
    print(cal.to_string())
    ok = cal[(cal.arm == "NEW") & (cal.stop == "NEW") & (cal.fill_rate >= 0.45)]
    m_star = ok.sort_values("net5_med", ascending=False).m.iloc[0] if len(ok) else None
    print("CHOSEN m (calibration rule):", m_star)
    ev = df[df.win == "EVAL"]
    print(summarize(ev, "EVAL").to_string())
    for mk in ["KR", "US"]:
        print(mk)
        print(summarize(ev[ev.market == mk], f"EVAL-{mk}").to_string())
    # Records split (never a filter): support test / contraction / higher lows, eval, chosen m.
    for col in ["support", "contraction", "higher_lows"]:
        for val in [True, False]:
            sub = ev[(ev[col] == val) & (((ev.arm == "NEW") & (ev.m == m_star) & (ev.stop == "NEW")) | ((ev.arm == "OLD") & (ev.stop == "OLD")))]
            print(col, val)
            print(summarize(sub, f"EVAL-{col}={val}")[["arm", "stop", "m", "candidates", "fills", "fill_rate", "stop2_rate", "n_done", "mfe5_med", "mae5_med", "net5_mean", "net5_med"]].to_string())
    # Opportunity cost: the OLD arm's result on the events the NEW arm left (broke out unfilled).
    new = ev[(ev.arm == "NEW") & (ev.m == m_star) & (ev.stop == "NEW")]
    old = ev[(ev.arm == "OLD") & (ev.stop == "OLD")]
    left = new[new.status == "BROKE_OUT_UNFILLED"][["market", "code", "date", "setup"]]
    j = old.merge(left, on=["market", "code", "date", "setup"])
    jd = j[j.status == "FILLED"]
    print("broke-out-unfilled events:", len(left), "OLD filled & done on them:", len(jd), "OLD net5 mean/med:", jd.net5.mean(), jd.net5.median(), "stop2:", jd.stop2.mean())
    print("per setup (EVAL, NEW m*, NEW stop vs OLD/OLD):")
    for setup, g in ev.groupby("setup"):
        a = summarize(g[(g.arm == "NEW") & (g.m == m_star) & (g.stop == "NEW")], setup)
        b = summarize(g[(g.arm == "OLD") & (g.stop == "OLD")], setup)
        print(pd.concat([a, b])[["set", "arm", "candidates", "fills", "fill_rate", "stop2_rate", "net5_mean", "net5_med"]].to_string(header=False))
