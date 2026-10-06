"""급등 후보의 진입 자리 × 1.4.0 구조 사다리·익절 규칙 시뮬레이션 — "잡기 ≠ 먹기"의 관리 쪽 답.

사전등록: docs/research/2026-10-06-mover-precursors/PREREGISTRATION.md §9 (ab595c04). 관리 = `exit_rules_sim.simulate` 그대로.

    .venv/Scripts/python.exe scripts/research/mover_management_sim.py run     # 거래 원장 → trades_KR.parquet
    .venv/Scripts/python.exe scripts/research/mover_management_sim.py report  # 요약·판정
    .venv/Scripts/python.exe scripts/research/mover_management_sim.py diagnose  # 사후: 오를 종목인가 크게 움직일 종목인가
"""

from __future__ import annotations

import argparse
import json
import math
import sys
import time
from pathlib import Path

import numpy as np
import pandas as pd

sys.path.insert(0, str(Path(__file__).resolve().parent))
import acc_factor_search as afs
import exit_rules_sim as ers
import mover_features as mf

OUT = mf.OUT
COOLDOWN = 20
FILL_WINDOW = 3
DIP_ATR = 1.0
CAP8 = 0.08
FIRST_T = 20110101
HOLDOUT_FROM = 20241001
MIN_TRAIN_TRADES = 200
MIN_T = 2.0


def log(msg: str) -> None:
    print(f"{time.strftime('%H:%M:%S')} {msg}", flush=True)


def rule_features(rule: str) -> set[str]:
    return {p.split("<=")[0].split(">=")[0] for p in rule.split(" & ")}


def entry_sets() -> list[dict]:
    """§9: 모집단마다 검증 배수 순, 고른 것과 특성 2개 이상 공유하면 건너뛰고 3개."""
    out = []
    for pop in ("all", "fresh"):
        t = mf.tag("KR", pop)
        reps = mf.representatives(pd.read_csv(OUT / f"search_{t}.csv")).sort_values(f"v_{mf.PRIMARY}_lift", ascending=False)
        chosen: list[str] = []
        for r in reps.itertuples():
            if all(len(rule_features(r.rule) & rule_features(c)) < 2 for c in chosen):
                chosen.append(r.rule)
            if len(chosen) == 3:
                break
        out += [{"pop": pop, "set": f"{pop}{i + 1}", "rule": rule} for i, rule in enumerate(chosen)]
    return out


def run() -> None:
    sets = entry_sets()
    for s in sets:
        log(f"진입 집합 {s['set']}: {s['rule']}")
    feats = pd.read_parquet(OUT / "features_KR.parquet")
    feats = feats[feats["T"] >= FIRST_T].reset_index(drop=True)
    conds = {c["name"]: c for p in ("KR", "KR_fresh")
             for c in json.loads((OUT / f"search_{p}.meta.json").read_text(encoding="utf-8"))["conditions"]}
    ids = sorted(feats["instrument"].unique())
    p = afs.read_panel("KR", ids, pd.Timestamp.today().strftime("%Y-%m-%d"))
    sessions = p["close"].index
    day_idx = {int(d): i for i, d in enumerate(sessions.strftime("%Y%m%d").astype(int))}
    col_idx = {s: j for j, s in enumerate(p["close"].columns)}
    f = ers.features(p)
    arr = {k: p[k].to_numpy(dtype=np.float64) for k in ("open", "high", "low", "close", "seg")}
    lim = np.where(sessions >= mf.KR_LIMIT_30_FROM, 1.30, 1.15)
    del p
    rows = []
    cache: dict[int, tuple] = {}
    for s in sets:
        pop_df = mf.population(feats, s["pop"])
        m = np.logical_and.reduce([mf.mask(pop_df, conds[c]) for c in s["rule"].split(" & ")])
        hits = pop_df.loc[m, ["instrument", "T", "fwd_close5"]].sort_values(["instrument", "T"])
        last: dict[str, int] = {}
        n_sig = 0
        for h in hits.itertuples():
            t, j = day_idx[int(h.T)], col_idx[h.instrument]
            if h.instrument in last and t - last[h.instrument] < COOLDOWN:
                continue
            last[h.instrument] = t
            n_sig += 1
            if j not in cache:
                cols = [arr[x][:, j].tolist() for x in ("open", "high", "low", "close", "seg")]
                cache[j] = (*cols, f["atr"][:, j].tolist(), f["ema20"][:, j].tolist())
            o, hi, lo, c, seg, atr, ema20 = cache[j]
            x, a = f["low20"][t, j], f["atr"][t, j]
            if any(math.isnan(v) for v in (x, a, c[t], hi[t])):
                continue
            stop0 = x - 0.5 * a
            for timing in ("OPEN", "BRK", "DIP"):
                fill = e = None
                for d in range(t + 1, min(t + 1 + FILL_WINDOW, len(sessions))):
                    if seg[d] != seg[t] or math.isnan(o[d]) or math.isnan(c[d - 1]):
                        break
                    if timing == "OPEN":
                        fill, e = o[d], d
                    elif timing == "BRK" and hi[d] > hi[t]:
                        px = max(o[d], hi[t])
                        if px < c[d - 1] * (lim[d] - mf.LIMIT_TOL):
                            fill, e = px, d
                    elif timing == "DIP" and lo[d] <= c[t] - DIP_ATR * a:
                        fill, e = min(o[d], c[t] - DIP_ATR * a), d
                    if fill is not None or timing == "OPEN" or (timing == "BRK" and hi[d] > hi[t]):
                        break
                if fill is None or fill <= stop0:
                    continue
                R = fill - stop0
                for rule in ers.VARIANTS:
                    res = ers.simulate(o, hi, lo, c, seg, atr, ema20, e, fill, stop0, R, rule)
                    res.update({"set": s["set"], "timing": timing, "rule": rule, "T": int(h.T), "instrument": h.instrument,
                                "width": R / fill, "pct": res["net_r"] * R / fill, "hold5": h.fwd_close5 - 1 - afs.COST})
                    rows.append(res)
        log(f"  {s['set']}: 신호 {len(hits):,} → 냉각 뒤 {n_sig:,} · 누적 행 {len(rows):,}")
    out = pd.DataFrame(rows)
    out.to_parquet(OUT / "trades_KR.parquet", index=False, compression="zstd")
    log(f"→ {OUT / 'trades_KR.parquet'} ({len(out):,} 행)")


def summarize(g: pd.DataFrame) -> dict:
    r = g["net_r"].to_numpy()
    sd = r.std(ddof=1) if len(r) > 1 else np.nan
    # 다음 날 시가 5세션 보유 비교는 OPEN 에서만 공정하다 — BRK·DIP 는 T+1..T+3 가격으로 체결을 골라 미래 조건이 섞인다.
    fair = (g["timing"] == "OPEN").all()
    return {"trades": len(r), "exp_r": r.mean(), "t": r.mean() / (sd / math.sqrt(len(r))) if sd and sd > 0 else np.nan,
            "win": (r > 0).mean(), "p90_r": np.quantile(r, 0.9) if len(r) else np.nan, "pct_mean": g["pct"].mean(),
            "hold5_mean": g["hold5"].mean() if fair else np.nan, "held_med": g["held"].median(),
            "width_med": g["width"].median()}


def report() -> None:
    df = pd.read_parquet(OUT / "trades_KR.parquet")
    df["period"] = np.where(df["T"] < HOLDOUT_FROM, "train", "holdout")
    frames = []
    for cap, sub in (("CAP8", df[df["width"] <= CAP8]), ("CAP_NONE", df)):
        for (st, timing, rule, period), g in sub.groupby(["set", "timing", "rule", "period"]):
            frames.append({"set": st, "timing": timing, "cap": cap, "rule": rule, "period": period, **summarize(g)})
    res = pd.DataFrame(frames)
    res.to_csv(OUT / "management_KR.csv", index=False)
    wide = res.pivot_table(index=["set", "timing", "cap", "rule"], columns="period",
                           values=["trades", "exp_r", "t", "win", "pct_mean", "hold5_mean", "held_med"]).reset_index()
    wide.columns = ["_".join(c).strip("_") for c in wide.columns]
    verdict = []
    for st, g in wide.groupby("set"):
        ok = g[(g["trades_train"] >= MIN_TRAIN_TRADES) & (g["t_train"] >= MIN_T)]
        ref = g[(g["timing"] == "OPEN") & (g["cap"] == "CAP8") & (g["rule"] == "L0")]
        row = {"set": st, "n_eligible": len(ok)}
        if len(ref):
            r0 = ref.iloc[0]
            row.update({"ref_train_r": r0["exp_r_train"], "ref_holdout_r": r0.get("exp_r_holdout"),
                        "ref_trades": r0["trades_train"]})
        if len(ok):
            best = ok.sort_values("exp_r_train", ascending=False).iloc[0]
            row.update({"best": f"{best['timing']}/{best['cap']}/{best['rule']}", "best_train_r": best["exp_r_train"],
                        "best_train_t": best["t_train"], "best_trades": best["trades_train"],
                        "best_holdout_r": best.get("exp_r_holdout"), "best_holdout_trades": best.get("trades_holdout"),
                        "best_pct_train": best["pct_mean_train"], "best_pct_holdout": best.get("pct_mean_holdout"),
                        "eats": bool(best.get("exp_r_holdout", np.nan) > 0)})
        verdict.append(row)
    v = pd.DataFrame(verdict)
    v.to_csv(OUT / "management_verdict_KR.csv", index=False)
    pd.set_option("display.width", 250)
    print(v.round(3).to_string(index=False))
    wide.to_csv(OUT / "management_wide_KR.csv", index=False)


def diagnose() -> None:
    """사후 분석(사전등록 밖): 진입 집합이 '오를 종목'을 고르나 '크게 움직일 종목'을 고르나 — T 종가 대비 5세션 안
    고가 ≥ +30 %·저가 ≤ -20/-30 % 확률과 5세션 종가 수익률을 모집단과 비교."""
    feats = pd.read_parquet(OUT / "features_KR.parquet")
    feats = feats[feats["T"] >= FIRST_T].reset_index(drop=True)
    p = afs.read_panel("KR", sorted(feats["instrument"].unique()), pd.Timestamp.today().strftime("%Y-%m-%d"))
    c, h, lo, seg = p["close"], p["high"], p["low"], p["seg"]
    ok = seg.eq(seg.shift(-5))
    fwd = {"up5": h[::-1].rolling(5, min_periods=5).max()[::-1].shift(-1) / c,
           "dn5": lo[::-1].rolling(5, min_periods=5).min()[::-1].shift(-1) / c, "cl5": c.shift(-5) / c}
    days = c.index.strftime("%Y%m%d").astype(int)
    long = pd.DataFrame({"instrument": np.repeat(np.asarray(c.columns, dtype=object)[None, :], len(days), 0).ravel(),
                         "T": np.repeat(days.values, c.shape[1]),
                         **{k: v.where(ok).to_numpy(np.float32).ravel() for k, v in fwd.items()}})
    del p, c, h, lo, seg
    feats = feats.merge(long, on=["instrument", "T"], how="left")
    conds = {cc["name"]: cc for t in ("KR", "KR_fresh")
             for cc in json.loads((OUT / f"search_{t}.meta.json").read_text(encoding="utf-8"))["conditions"]}
    rows = []
    for pop in ("all", "fresh"):
        d = mf.population(feats, pop)
        base = {"up30": (d.up5 >= 1.3).mean(), "dn20": (d.dn5 <= 0.8).mean(), "dn30": (d.dn5 <= 0.7).mean()}
        for s in [s for s in entry_sets() if s["pop"] == pop]:
            g = d[np.logical_and.reduce([mf.mask(d, conds[x]) for x in s["rule"].split(" & ")])]
            row = {"set": s["set"], "n": len(g)}
            for k, (col, thr, op) in {"up30": ("up5", 1.3, ">="), "dn20": ("dn5", 0.8, "<="), "dn30": ("dn5", 0.7, "<=")}.items():
                pk = (g[col] >= thr).mean() if op == ">=" else (g[col] <= thr).mean()
                row.update({f"P_{k}": pk, f"lift_{k}": pk / base[k]})
            row.update({"cl5_mean": g.cl5.mean() - 1, "cl5_median": g.cl5.median() - 1, "pop_cl5_mean": d.cl5.mean() - 1})
            rows.append(row)
    r = pd.DataFrame(rows)
    r.to_csv(OUT / "updown_KR.csv", index=False)
    pd.set_option("display.width", 250)
    print(r.round(4).to_string(index=False))


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("step", choices=("run", "report", "diagnose"))
    a = ap.parse_args()
    {"run": run, "report": report, "diagnose": diagnose}[a.step]()
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
