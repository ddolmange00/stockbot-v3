"""F1-ORH — F1(에피소딕 피벗)의 진입을 5분봉으로: A 러너 T1 · B 일봉 근사(하네스 LINE_CROSS) · C 원전 1일차(진단).

사전등록: docs/research/2026-10-12-f1-orh-5m/PREREGISTRATION.md (92762345, 결과 전). 이 스크립트는 그 문서를 구현할 뿐 바꾸지 않는다.

    C:/stock/venv-dev/Scripts/python.exe -I -X utf8 scripts/research/f1_orh.py [--limit N] [--out <dir>]

* 사건 = E1′ 후보 파일의 F1_EPISODIC_PIVOT:T1 행(결정일 T = 갭 당일), 보관본 구간 안.
* 보관본·격자·호가 단위·달력 = scripts/research/kr_intraday_surge.py 의 부품(open_archive · market_calendar · Grid · tick).
  슬롯 0 = 09:05 봉(ORH), 1..5 = 09:10..09:30 봉(T1 창), 75 = 15:20 봉, 77 = 15:30 종가 단일가.
* E·X = 보관본 원가격의 T 고가·저가. 보유 창(T ~ 마지막 필요 세션)에 수정 계수가 바뀌면 사건을 뺀다.
* 비용 = KR-CASH-2026-01(수수료 0.015 % 양측 · 매도세 0.20 %), 슬리피지 l2_slip.v2(단일가·지정가 0 · 장중 시장성 5bp).
* 산출(git 밖) = data/research/f1-orh/ — events.parquet · summary.json · report.md.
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
import pyarrow.compute as pc
import pyarrow.parquet as pq

REPO = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(REPO))
sys.path.insert(0, str(REPO / "python"))

from scripts.research import kr_intraday_surge as ks  # noqa: E402

CANDIDATES = REPO / "data" / "research" / "l2-e1p" / "candidates_KR.parquet"
OUT = REPO / "data" / "research" / "f1-orh"
SOURCE = "F1_EPISODIC_PIVOT:T1"
FIRST_T, LAST_T = 20210723, 20260826  # 보관본 2021-07-22 ~ 2026-09-02(09-01 까지 온전)
TTL = 5  # T+1 .. T+5
CHASE = 0.03  # S08 추격 상한 300bp
SLIP = 0.0005  # l2_slip.v2 장중 시장성 체결
COMM, TAX = 0.00015, 0.0020  # KR-CASH-2026-01
CONFIRM = 0.995  # X 종가 확인(50bp)
ORH_SLOT, WIN_FIRST, WIN_LAST = 0, 1, 5
HORIZONS = (0, 1, 5, 20)
FP_UP, FP_DN, FP_H = 2.0, 1.0, 20  # 먼저 닿기: +2 ATR vs −1 ATR, 20세션
ATR_N, ATR_WARM = 14, 60
SEED, BOOT = 20261012, 10_000
NAN = float("nan")


def log(msg: str) -> None:
    print(f"{time.strftime('%H:%M:%S')} {msg}", flush=True)


def floor_tick(p: float, d: int, board: str) -> float:
    t = ks.tick(p, d, board)
    return math.floor(p / t + 1e-9) * t


def net(entry: float, exit_: float) -> float:
    return (exit_ * (1.0 - COMM - TAX) - entry * (1.0 + COMM)) / (entry * (1.0 + COMM))


def bars_after(g, k: int, s: int):
    """day k 의 슬롯 s 뒤 봉(정규 15:20 까지, 그리고 15:30 단일가) — (슬롯, 단일가 여부)."""
    for j in range(s + 1, ks.REG_LAST + 1):
        if g.ex[k, j]:
            yield j, False
    if g.ex[k, ks.AUCTION]:
        yield ks.AUCTION, True


# ---------------------------------------------------------------- arms (사전등록 §2)

def day_k(g, d: int) -> int:
    hit = np.flatnonzero(g.date == d)
    return int(hit[0]) if hit.size else -1


def arm_a(g, sessions: list[int], e: float, x: float, board: str, regular: set[int]) -> tuple[str, int, int, float]:
    """러너 T1: (상태, 체결일 k, 체결 슬롯, 체결가). 상태 FILLED · EXPIRED · INVALIDATED."""
    for d in sessions:
        k = day_k(g, d)
        if k < 0:
            continue  # 그 세션에 거래 없음 — TTL 은 센다
        if d in regular and g.ex[k, ORH_SLOT]:
            orh = g.H[k, ORH_SLOT]
            limit = floor_tick(e * (1.0 + CHASE), d, board)
            for s in range(WIN_FIRST, WIN_LAST + 1):
                if not g.ex[k, s] or g.H[k, s] < max(e, orh):
                    continue
                first = True
                for j, auction in bars_after(g, k, s):
                    if first:
                        first = False
                        o = g.O[k, j]
                        if o <= limit:
                            return "FILLED", k, j, (o if auction else min(o * (1.0 + SLIP), limit))
                        continue
                    if auction:
                        if g.C[k, j] < limit:
                            return "FILLED", k, j, g.C[k, j]
                    elif g.L[k, j] < limit:
                        return "FILLED", k, j, limit
                break  # 발화한 날 DAY LIMIT 이 안 되면 그날은 끝(다음 세션 창에서 다시)
        if g.dclose[k] < x * CONFIRM:
            return "INVALIDATED", -1, -1, NAN
    return "EXPIRED", -1, -1, NAN


def arm_b(g, sessions: list[int], e: float, x: float, board: str) -> tuple[str, int, int, float]:
    """일봉 근사(하네스 LINE_CROSS, 체결 슬롯 = −1 일봉)."""
    for d in sessions:
        k = day_k(g, d)
        if k < 0:
            continue
        cap = floor_tick(e * (1.0 + CHASE), d, board)
        o, h, lo = g.dopen[k], g.dhigh[k], g.dlow[k]
        if o >= e:
            if o <= cap:
                return "FILLED", k, -1, o  # 시가 단일가
            if lo < cap:
                return "FILLED", k, -1, cap
        elif h >= e:
            return "FILLED", k, -1, min(e * (1.0 + SLIP), cap)
        if g.dclose[k] < x * CONFIRM:
            return "INVALIDATED", -1, -1, NAN
    return "EXPIRED", -1, -1, NAN


def arm_c(g, k_t: int, d_t: int, regular: set[int]) -> tuple[str, int, int, float, float]:
    """원전 1일차(진단): (상태, k, 슬롯, 체결가, 그때까지의 당일 저가)."""
    if d_t not in regular or not g.ex[k_t, ORH_SLOT]:
        return "NO_WINDOW", -1, -1, NAN, NAN
    orh = g.H[k_t, ORH_SLOT]
    for s in range(WIN_FIRST, WIN_LAST + 1):
        if g.ex[k_t, s] and g.H[k_t, s] >= orh:
            px = max(g.O[k_t, s], orh) * (1.0 + SLIP)
            lod = float(np.nanmin(g.L[k_t, : s + 1]))
            return "FILLED", k_t, s, px, lod
    return "NOT_FIRED", -1, -1, NAN, NAN


# ---------------------------------------------------------------- outcomes (사전등록 §3)

def wilder_atr(g, k_t: int) -> float:
    """T 의 Wilder ATR14 — T 이전 ATR_WARM 거래일과 T, 수정 계수로 T 기준 원가격에 맞춘 일봉."""
    lo_k = max(0, k_t - ATR_WARM)
    f_t = g.factor(int(g.date[k_t]))
    tr = []
    prev_c = NAN
    for k in range(lo_k, k_t + 1):
        f = g.factor(int(g.date[k]))
        scale = f / f_t if (np.isfinite(f) and np.isfinite(f_t) and f_t > 0) else 1.0
        h, lo, c = g.dhigh[k] * scale, g.dlow[k] * scale, g.dclose[k] * scale
        if not (np.isfinite(h) and np.isfinite(lo) and np.isfinite(c)):
            continue
        tr.append(h - lo if not np.isfinite(prev_c) else max(h, prev_c) - min(lo, prev_c))
        prev_c = c
    if len(tr) < ATR_N:
        return NAN
    atr = float(np.mean(tr[:ATR_N]))
    for v in tr[ATR_N:]:
        atr = (atr * (ATR_N - 1) + v) / ATR_N
    return atr


def outcomes(g, cal: list[int], cal_idx: dict[int, int], k: int, slot: int, px: float, atr: float) -> dict:
    d = int(g.date[k])
    s0 = cal_idx[d]
    out: dict[str, float] = {}
    for h in HORIZONS:
        if s0 + h >= len(cal):
            out[f"r{h}"] = NAN
            continue
        kh = day_k(g, cal[s0 + h])
        out[f"r{h}"] = net(px, g.dclose[kh]) if kh >= 0 and np.isfinite(g.dclose[kh]) else NAN
    # 먼저 닿기: 체결일은 체결 봉 다음 봉부터(일봉 체결은 그날 일봉 전체 — 순서 모름 → 손실 먼저), 그 뒤는 일봉
    up, dn = px + FP_UP * atr, px - FP_DN * atr
    fp = "NONE"
    if np.isfinite(atr) and atr > 0:
        if slot >= 0:
            path = [(g.H[k, j], g.L[k, j]) for j, _ in bars_after(g, k, slot)]
        else:
            path = [(g.dhigh[k], g.dlow[k])]
        for j in range(1, FP_H + 1):
            if s0 + j >= len(cal):
                break
            kj = day_k(g, cal[s0 + j])
            if kj >= 0:
                path.append((g.dhigh[kj], g.dlow[kj]))
        for h_, l_ in path:
            if l_ <= dn:
                fp = "DOWN"
                break
            if h_ >= up:
                fp = "UP"
                break
    out["first_passage"] = fp
    return out


# ---------------------------------------------------------------- statistics (사전등록 §4)

def cluster_mean(d: np.ndarray, groups: np.ndarray) -> tuple[float, float, float, float, int]:
    """평균, 결정월 클러스터 t, 월 블록 부트스트랩 95 % CI."""
    n = len(d)
    if n < 2:
        return (float(d.mean()) if n else NAN), NAN, NAN, NAN, n
    mean = float(d.mean())
    dev = pd.Series(d - mean).groupby(groups).sum().to_numpy()
    g = len(dev)
    se = math.sqrt((dev ** 2).sum() * g / (g - 1)) / n if g > 1 else NAN
    by = pd.Series(d).groupby(groups)
    sums, counts = by.sum().to_numpy(), by.size().to_numpy()
    rng = np.random.default_rng(SEED)
    idx = rng.integers(0, len(sums), size=(BOOT, len(sums)))
    boot = sums[idx].sum(axis=1) / counts[idx].sum(axis=1)
    return mean, (mean / se if se and se > 0 else NAN), float(np.percentile(boot, 2.5)), float(np.percentile(boot, 97.5)), n


def holm(p: dict[str, float]) -> dict[str, float]:
    items = sorted((v, k) for k, v in p.items() if np.isfinite(v))
    m, out, run = len(items), {k: NAN for k in p}, 0.0
    for i, (v, k) in enumerate(items):
        run = max(run, min(1.0, v * (m - i)))
        out[k] = run
    return out


def summarize(ev: pd.DataFrame) -> dict:
    ev = ev.copy()
    for arm in "ABC":  # 한 갈래에 체결이 하나도 없으면 그 열이 없다
        for col in (f"{arm}_status", *(f"{arm}_r{h}" for h in HORIZONS), f"{arm}_first_passage"):
            if col not in ev:
                ev[col] = np.nan
    s: dict = {"events": len(ev)}
    for arm in "ABC":
        st = ev[f"{arm}_status"].value_counts().to_dict()
        f = ev[ev[f"{arm}_status"] == "FILLED"]
        s[arm] = {"status": st, "filled": len(f),
                  **{f"mean_r{h}": float(f[f"{arm}_r{h}"].mean()) for h in HORIZONS},
                  "first_passage": f[f"{arm}_first_passage"].value_counts(normalize=True).round(3).to_dict()}
    tests = {}
    for name, (a, b) in {"Q1_A_minus_B": ("A", "B"), "Q2_C_minus_A": ("C", "A")}.items():
        both = ev[(ev[f"{a}_status"] == "FILLED") & (ev[f"{b}_status"] == "FILLED")]
        row = {"pairs": len(both)}
        for h in HORIZONS:
            dd = (both[f"{a}_r{h}"] - both[f"{b}_r{h}"]).dropna()
            mean, t, lo, hi, n = cluster_mean(dd.to_numpy(), both.loc[dd.index, "month"].to_numpy())
            row[f"r{h}"] = {"n": n, "mean": mean, "t": t, "ci": [lo, hi]}
        tests[name] = row
    p = {k: (math.erfc(abs(v["r5"]["t"]) / math.sqrt(2)) if np.isfinite(v["r5"]["t"]) else NAN) for k, v in tests.items()}
    for k, q in holm(p).items():
        tests[k]["r5"]["p"] = p[k]
        tests[k]["r5"]["p_holm"] = q
    s["tests"] = tests
    return s


# ---------------------------------------------------------------- run

def load_events(limit: int | None) -> pd.DataFrame:
    t = pq.read_table(CANDIDATES, columns=["source", "decided", "instrument", "entry_line", "x_given"])
    t = t.filter(pc.equal(t["source"], SOURCE)).to_pandas()
    t = t[(t["decided"] >= FIRST_T) & (t["decided"] <= LAST_T)].sort_values(["instrument", "decided"])
    return t.head(limit) if limit else t


def main() -> None:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--limit", type=int, help="앞의 N 사건만(시험용)")
    ap.add_argument("--out", type=Path, default=OUT)
    a = ap.parse_args()
    a.out.mkdir(parents=True, exist_ok=True)
    ev = load_events(a.limit)
    con = ks.open_archive()
    cal, regular = ks.market_calendar(con)
    cal_idx = {d: i for i, d in enumerate(cal)}
    boards = dict(con.execute("select symbol, market from symbols").fetchall())
    has_5m = {r[0] for r in con.execute("select symbol from coverage where timeframe='5m' and rows > 0")}
    log(f"{len(ev)} F1 events, calendar {cal[0]}..{cal[-1]} ({len(cal)}), regular {len(regular)}")
    rows = []
    for code, group in ev.groupby("instrument"):
        sym = f"A{code}"
        board = boards.get(sym)
        base = {"instrument": code}
        if board is None or sym not in has_5m:  # 상폐·합병 등으로 5분봉이 없는 종목(생존 편향의 한 모습, 수 보고)
            why = "NO_SYMBOL" if board is None else "NO_5M_BARS"
            rows += [{**base, "decided": int(d), "excluded": why} for d in group["decided"]]
            continue
        try:
            g = ks.Grid(con, sym, board, cal_idx, cal)
        except Exception as e:  # noqa: BLE001 - an unreadable lane is an excluded event, counted
            rows += [{**base, "decided": int(d), "excluded": f"GRID:{type(e).__name__}"} for d in group["decided"]]
            continue
        for d_t in group["decided"].astype(int):
            row = {**base, "decided": d_t, "board": board, "excluded": ""}
            k_t = day_k(g, d_t)
            s_t = cal_idx.get(d_t, -1)
            if k_t < 0 or s_t < 0 or s_t + TTL + FP_H >= len(cal):
                row["excluded"] = "NO_T_BARS" if k_t < 0 else "WINDOW_PAST_ARCHIVE"
                rows.append(row)
                continue
            last_needed = cal[min(len(cal) - 1, s_t + TTL + FP_H)]
            if g._ca_between(d_t, last_needed):
                row["excluded"] = "CORPORATE_ACTION_IN_WINDOW"
                rows.append(row)
                continue
            e, x = float(g.dhigh[k_t]), float(g.dlow[k_t])
            base_close = g.base[k_t]
            row.update({"E": e, "X": x, "gap_ok": bool(np.isfinite(base_close) and g.dopen[k_t] >= 1.10 * base_close)})
            atr = wilder_atr(g, k_t)
            row["atr"] = atr
            sessions = [cal[s_t + j] for j in range(1, TTL + 1)]
            for arm, res in (("A", arm_a(g, sessions, e, x, board, regular)), ("B", arm_b(g, sessions, e, x, board))):
                status, k, slot, px = res
                row[f"{arm}_status"] = status
                if status == "FILLED":
                    row.update({f"{arm}_date": int(g.date[k]), f"{arm}_slot": slot, f"{arm}_px": px,
                                f"{arm}_vs_E": px / e - 1.0})
                    row.update({f"{arm}_{key}": v for key, v in outcomes(g, cal, cal_idx, k, slot, px, atr).items()})
            status, k, slot, px, lod = arm_c(g, k_t, d_t, regular)
            row["C_status"] = status
            if status == "FILLED":
                row.update({"C_date": d_t, "C_slot": slot, "C_px": px, "C_vs_E": px / e - 1.0, "C_lod": lod})
                row.update({f"C_{key}": v for key, v in outcomes(g, cal, cal_idx, k, slot, px, atr).items()})
            rows.append(row)
    ev_out = pd.DataFrame(rows)
    ev_out["month"] = ev_out["decided"] // 100
    ev_out.to_parquet(a.out / "events.parquet", index=False)
    used = ev_out[ev_out["excluded"] == ""]
    summary = {"preregistration": "docs/research/2026-10-12-f1-orh-5m/PREREGISTRATION.md (92762345)",
               "excluded": ev_out["excluded"].replace("", "USED").value_counts().to_dict(),
               "gap_ok_share": float(used["gap_ok"].mean()) if len(used) else NAN,
               "survivorship": "SURVIVORSHIP_BIASED (archive = names listed on 2026-09-01)", **summarize(used)}
    (a.out / "summary.json").write_text(json.dumps(summary, ensure_ascii=False, indent=1, default=float), encoding="utf-8")
    log(f"F1-ORH: {len(ev_out)} events, used {len(used)} -> {a.out}")


if __name__ == "__main__":
    main()
