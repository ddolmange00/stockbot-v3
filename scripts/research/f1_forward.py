"""F1 — D3 거르개 전방 검증(사전등록 `docs/research/2026-10-12-d3-filter-forward/PREREGISTRATION.md`, 리드 97 승인 C4·C5).

    C:\\stock\\venv-dev\\Scripts\\python.exe -X utf8 scripts\\research\\f1_forward.py measure [--from 20261013] [--to YYYYMMDD]
    C:\\stock\\venv-dev\\Scripts\\python.exe -X utf8 scripts\\research\\f1_forward.py parity [--n 500]

* measure (C4) — 주 모집단 U: lake `scan_setup`(KR) 의 `d3_downtrend_support_ladder_t4` 가 READY(bucket 1) ∧ `proximity_ok` ∧ 관측 전용
  아님인 종목-날을 S1 과 같은 모집단(보통주 · T 종가 ≥ 1,000원 · 20세션 거래대금 ≥ 10억)·쿨다운(20세션)으로 거르고, 거르개
  (`dd756 ≤ −0.543` ∨ 최신 연간 영업이익 ≤ 0)와 S1 결과(K20 붕괴·B10 첫 도달)를 같은 함수로 계산한다. 결론 난 사건만 집계하고
  사전등록 §3-3 의 검토 시점(12·24·36개월) 판정을 함께 쓴다. 산출 = `data/research/f1-forward/`.
* parity (C5) — S1 `events_KR.parquet` 의 D3 행 표본을 지금 lake 로 다시 계산해 F06·F18·K20 이 같은지 본다(이 스크립트의 정의 = S1 정의).

거르개 경계와 결과 정의는 사전등록 그대로이고, S1 스크립트(`s1_selection.py`)의 함수를 가져다 쓴다. 매매 경로·러너는 건드리지 않는다.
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
import pyarrow as pa
import pyarrow.dataset as ds
import pyarrow.parquet as pq

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[1]
sys.path.insert(0, str(REPO))
sys.path.insert(0, str(REPO / "python"))

from scripts.research import s1_selection as s1  # noqa: E402

PAIR = "D3_DOWNTREND_SUPPORT_LADDER:T4"
FEAT = "scan_setup__d3_downtrend_support_ladder_t4__"
SCAN_ROOT = REPO / "data/lake/features/features/market=KR/scope=INSTRUMENT/set=scan_setup"
MASTER_ROOT = REPO / "data/lake/canonical/symbol_master/market=KR"
OUT = REPO / "data/research/f1-forward"
DD_THRESHOLD = -0.543  # S1 코호트 Z DEV F06 1분위 경계 −0.5426 (사전등록 §0)
COOLDOWN = 20
START = 20261013
REVIEWS = ((12, 3.0), (24, 2.4), (36, 2.0))  # 사전등록 §3-3


def _commit() -> str:
    """이 스크립트를 마지막으로 바꾼 커밋(작업 트리가 다르면 '+dirty')."""
    import subprocess
    rel = str(Path(__file__).resolve().relative_to(REPO))
    try:
        sha = subprocess.run(["git", "-C", str(REPO), "log", "-1", "--format=%H", "--", rel], capture_output=True,
                             text=True, check=True).stdout.strip()
        dirty = subprocess.run(["git", "-C", str(REPO), "status", "--porcelain", "--", rel], capture_output=True,
                               text=True, check=True).stdout.strip()
        return (sha or "uncommitted") + ("+dirty" if dirty else "")
    except Exception:  # noqa: BLE001
        return "unknown"


def log(msg: str) -> None:
    print(f"{time.strftime('%H:%M:%S')} [peak {s1.peak_ws_gb():.2f} GB] {msg}", flush=True)


def _current(part: Path) -> Path:
    return part / f"gen-{(part / 'CURRENT').read_text().strip()}"


def scan_rows(day_from: int, day_to: int) -> pd.DataFrame:
    """D3 T4 의 (종목 id, as_of) 행 — 같은 날 여러 실행이면 가장 늦은 실행."""
    frames = []
    for part in sorted(SCAN_ROOT.glob("period=*")):
        if not (part / "CURRENT").exists():
            continue
        t = ds.dataset(_current(part), format="parquet").to_table(
            columns=["instrument_id", "ts_ns", "feature_id", "value_raw", "value_scale"])
        df = t.to_pandas()
        df = df[(df["feature_id"] == "scan_setup__as_of") | df["feature_id"].str.startswith(FEAT)]
        frames.append(df)
    if not frames:
        return pd.DataFrame()
    df = pd.concat(frames, ignore_index=True)
    df["v"] = df["value_raw"] / np.power(10.0, df["value_scale"].fillna(0))
    wide = df.pivot_table(index=["instrument_id", "ts_ns"], columns="feature_id", values="v", aggfunc="last")
    wide = wide.reset_index()
    if f"{FEAT}bucket" not in wide:
        return pd.DataFrame()
    wide = wide[wide[f"{FEAT}bucket"].notna()].copy()
    wide["decided"] = wide["scan_setup__as_of"].astype("int64")
    wide = wide[(wide["decided"] >= day_from) & (wide["decided"] <= day_to)]
    wide = wide.sort_values("ts_ns").groupby(["instrument_id", "decided"], as_index=False).tail(1)
    return wide.rename(columns={f"{FEAT}{k}": k for k in ("bucket", "entry", "invalidation", "proximity_ok", "observe_only")})


def tickers(ids: pd.Series) -> pd.Series:
    """심볼 마스터(kis·KRX LISTING)의 종목 id → 6자리 코드(가장 최근 유효 행)."""
    frames = [ds.dataset(_current(p), format="parquet").to_table().to_pandas()
              for p in sorted(MASTER_ROOT.glob("period=*")) if (p / "CURRENT").exists()]
    m = pd.concat(frames, ignore_index=True)
    m = m[(m["provider_id"] == "kis") & (m["namespace"] == "KRX") & (m["record_kind"] == "LISTING")]
    m = m.sort_values("valid_from_ns").groupby("instrument_id").tail(1).set_index("instrument_id")["alias"]
    return ids.map(m)


def lanes_for(syms: list[str]) -> dict[str, s1.Lane]:
    return dict(s1.iter_lanes(sorted(set(syms))))


def latest_annual_op(fa, day: int) -> float:
    """그날 알려진 연간 재무 중 **가장 최근 회계연도**의 영업이익 흑자 1/0(연결 우선, 같은 해 안에서는 가장 늦게 공개된 것) — Rust
    `selection::select_annual` 과 같은 규칙(v1.3). 가장 늦게 공개된 행을 그대로 쓰면 뒤늦게 적재된 옛 연도(예: 2022FY 를 2026-06 에)가
    최신 연도를 덮는다."""
    if fa is None:
        return math.nan
    k = int(np.searchsorted(fa[0], day, side="right"))
    if k <= 0:
        return math.nan
    g = fa[1].iloc[:k]
    g = g[g["fiscal_year"] == g["fiscal_year"].max()]
    if (g["scope_rank"] == 0).any():
        g = g[g["scope_rank"] == 0]
    return float(g.iloc[-1]["F18"])


def flag_of(ln: s1.Lane, t: int, fa) -> tuple[float, float, float]:
    """(dd756, 영업이익 흑자 1/0, 거르개 1/0/NaN). 판정 불가 = NaN — 0 이 아니다."""
    dd = float(ln.feat["F06"][t])
    day = int(ln.days[t])
    op = latest_annual_op(fa, day)
    if np.isfinite(dd) and dd <= DD_THRESHOLD:
        hit = 1.0
    elif np.isfinite(op) and op == 0.0:
        hit = 1.0
    elif np.isfinite(dd) and np.isfinite(op):
        hit = 0.0
    else:
        hit = math.nan
    return dd, op, hit


def evaluate(rows: pd.DataFrame, lanes: dict[str, s1.Lane], fund: dict, last_day: int) -> pd.DataFrame:
    """행마다 거르개·K20·B10(S1 함수)."""
    out = []
    for sym, g in rows.groupby("ticker", sort=True):
        ln = lanes.get(sym)
        if ln is None:
            continue
        days = g["decided"].to_numpy(dtype=np.int64)
        pos = np.searchsorted(ln.days, days)
        ok = (pos < len(ln.days)) & (ln.days[np.minimum(pos, len(ln.days) - 1)] == days)
        g, pos = g[ok], pos[ok]
        if not len(g):
            continue
        ts = pos.astype(np.int64)
        e = g["entry"].to_numpy(dtype=float)
        res = pd.DataFrame({"ticker": sym, "decided": days[ok], "E": e, "X": g["invalidation"].to_numpy(dtype=float)})
        fl = [flag_of(ln, int(t), fund.get(sym)) for t in ts]
        res["dd756"], res["op_pos"], res["d3f_hit"] = [x[0] for x in fl], [x[1] for x in fl], [x[2] for x in fl]
        res["close"] = ln.c[ts]
        res["turn20"] = ln.feat["turn20"][ts]
        b10 = s1.outcomes_vec(ln, ts, last_day)
        res["B10"] = b10["B10"]
        tau = s1.touch_vec(ln, ts, e)
        res["touched"] = tau >= 0
        res["K20"] = None
        if (tau >= 0).any():
            k = s1.collapse_vec(ln, tau[tau >= 0], e[tau >= 0], last_day)
            res.loc[res["touched"].to_numpy(), "K20"] = k["K20"]
            res.loc[res["touched"].to_numpy(), "tau"] = ln.days[tau[tau >= 0]]
        out.append(res)
    return pd.concat(out, ignore_index=True) if out else pd.DataFrame()


def cooldown(df: pd.DataFrame, lanes: dict[str, s1.Lane]) -> pd.DataFrame:
    """S1(c2 `l2_candidates.cooldown`)과 같은 규칙 — 종목별로 마지막에 남긴 후보로부터 20세션 안 재신호를 버린다.

    세션 번호는 시장 세션 축(전 종목 세션의 합집합). 창 시작 전의 D3 는 lake 에 없어 쿨다운이 창 시작에서 새로 시작한다(기록)."""
    axis = np.unique(np.concatenate([ln.days for ln in lanes.values()]))
    idx = {int(d): i for i, d in enumerate(axis)}
    df = df.assign(t=df["decided"].map(idx)).dropna(subset=["t"]).sort_values(["ticker", "t"])
    keep, last_sym, last_t = [], None, -(10**9)
    for sym, t in zip(df["ticker"], df["t"], strict=True):
        if sym != last_sym:
            last_sym, last_t = sym, -(10**9)
        if t - last_t < COOLDOWN:
            keep.append(False)
            continue
        last_t = t
        keep.append(True)
    return df[keep].drop(columns="t")


def delta(ev: pd.DataFrame) -> dict:
    """Δ = 붕괴율(적중) − 붕괴율(비적중), 결정월 클러스터 t(S1 과 같은 영향함수 SE)."""
    r = ev[ev["K20"].isin([s1.COLLAPSED, s1.HELD]) & ev["d3f_hit"].isin([0.0, 1.0])]
    if r.empty or r["d3f_hit"].nunique() < 2:
        return {"resolved_judged": len(r)}
    y = (r["K20"] == s1.COLLAPSED).to_numpy(dtype=float)
    f = (r["d3f_hit"] == 1.0).to_numpy()
    n1, n0 = int(f.sum()), int((~f).sum())
    d = y[f].mean() - y[~f].mean()
    infl = np.where(f, (y - y[f].mean()) / n1, -(y - y[~f].mean()) / n0)
    sums = pd.Series(infl).groupby((r["decided"] // 100).to_numpy()).sum().to_numpy()
    G = len(sums)
    se = math.sqrt((sums ** 2).sum() * G / (G - 1)) if G > 1 else math.nan
    return {"resolved_judged": len(r), "n_hit": n1, "n_clear": n0, "collapse_hit": float(y[f].mean()),
            "collapse_clear": float(y[~f].mean()), "delta": float(d), "t_month": d / se if se and se > 0 else math.nan,
            "months": G}


def review(months_elapsed: float, d: dict) -> str:
    """사전등록 §3-3: 지난 가장 늦은 검토 시점의 판정."""
    passed = [(m, bar) for m, bar in REVIEWS if months_elapsed >= m]
    if not passed:
        return f"BEFORE_{REVIEWS[0][0]}M"
    m, bar = passed[-1]
    dlt, t = d.get("delta", math.nan), d.get("t_month", math.nan)
    if dlt > 0 and t >= bar:
        return f"PASS_{m}M"
    if m == 24 and not dlt > 0:
        return "STOP_24M"
    if m == 36:
        return "FAIL_36M"
    return f"NOT_YET_{m}M"


def measure(day_from: int, day_to: int) -> None:
    OUT.mkdir(parents=True, exist_ok=True)
    raw = scan_rows(day_from, day_to)
    if raw.empty:
        msg = f"lake scan_setup 에 {day_from}~{day_to} D3 T4 행이 없다(설치 릴리스의 scan_setup 생산자가 D3 를 내는지 확인)"
        (OUT / "status.json").write_text(json.dumps({"status": "NO_D3_ROWS", "reason": msg, "from": day_from, "to": day_to},
                                                    ensure_ascii=False, indent=1), encoding="utf-8")
        log(msg)
        return
    raw["ticker"] = tickers(raw["instrument_id"])
    sel = raw[(raw["bucket"] == 1) & (raw["proximity_ok"] == 1) & (raw["observe_only"].fillna(0) == 0)
              & raw["ticker"].fillna("").str.fullmatch(r"[0-9A-Z]{5}0")]
    log(f"scan rows {len(raw):,} · READY∧근접∧보통주 {len(sel):,}")
    lanes = lanes_for(sel["ticker"].tolist())
    last_day = max(int(ln.days[-1]) for ln in lanes.values())
    fund = s1.fundamentals(fill_sources=True)  # v1.4
    ev = evaluate(sel, lanes, fund, last_day)
    ev = ev[(ev["close"] >= s1.MIN_PRICE) & (ev["turn20"] >= s1.MIN_TURNOVER)]
    ev = cooldown(ev, lanes)
    elapsed = (pd.Timestamp(str(last_day)) - pd.Timestamp(str(day_from))).days / 30.4375
    d = delta(ev)
    rep = {"from": day_from, "to": day_to, "last_market_day": last_day, "months_elapsed": round(elapsed, 2),
           "events": len(ev), "touched": int(ev["touched"].sum()),
           "K20": ev["K20"].value_counts(dropna=False).to_dict(), "flag": ev["d3f_hit"].value_counts(dropna=False).to_dict(),
           "delta": d, "review": review(elapsed, d), "script_commit": _commit(),
           "prereg": "docs/research/2026-10-12-d3-filter-forward/PREREGISTRATION.md v1", "peak_ws_gb": s1.peak_ws_gb()}
    pq.write_table(pa.Table.from_pandas(ev.astype({"K20": "string", "B10": "string"}), preserve_index=False),
                   OUT / f"events_KR_{day_from}_{last_day}.parquet")
    (OUT / f"report_{last_day}.json").write_text(json.dumps(rep, indent=1, ensure_ascii=False, default=s1._json),
                                                encoding="utf-8")
    log(json.dumps(rep, ensure_ascii=False, default=s1._json))


def parity(n: int) -> None:
    """C5: S1 D3 행 표본을 이 스크립트의 정의로 다시 계산해 F06·F18·K20 대조."""
    OUT.mkdir(parents=True, exist_ok=True)
    ev = pq.read_table(REPO / "data/research/s1-selection/events_KR.parquet",
                       columns=["pair", "kind", "instrument", "decided", "E", "X", "F06", "F18", "K20", "touched"],
                       filters=[("pair", "=", PAIR), ("kind", "=", "PAIR")]).to_pandas()
    smp = ev.sample(n=min(n, len(ev)), random_state=20261012).rename(columns={"instrument": "ticker", "X": "invalidation",
                                                                            "E": "entry"})
    lanes = lanes_for(smp["ticker"].tolist())
    last_day = max(int(ln.days[-1]) for ln in lanes.values())
    got = evaluate(smp, lanes, s1.fundamentals(), last_day)
    m = smp.merge(got, on=["ticker", "decided"], suffixes=("_s1", ""))
    dd_bad = ~np.isclose(m["F06"].astype(float), m["dd756"].astype(float), atol=1e-5, equal_nan=True)
    op_bad = ~np.isclose(m["F18"].astype(float), m["op_pos"].astype(float), equal_nan=True)
    k_s1 = m["K20_s1"].astype(object).where(m["K20_s1"].notna(), None)
    k_now = m["K20"].astype(object).where(m["K20"].notna(), None)
    k_bad = np.array([a != b for a, b in zip(k_s1, k_now, strict=True)])
    rep = {"sample": len(smp), "matched": len(m), "dd756_mismatch": int(dd_bad.sum()), "op_pos_mismatch": int(op_bad.sum()),
           "K20_mismatch": int(k_bad.sum()), "s1_script": "cca7761e", "script_commit": _commit(),
           "examples": m[dd_bad | op_bad | k_bad].head(10)[["ticker", "decided", "F06", "dd756", "F18", "op_pos", "K20_s1",
                                                            "K20"]].to_dict("records")}
    (OUT / "parity_s1.json").write_text(json.dumps(rep, indent=1, ensure_ascii=False, default=s1._json), encoding="utf-8")
    log(json.dumps({k: v for k, v in rep.items() if k != "examples"}, ensure_ascii=False))
    if rep["examples"]:
        log(json.dumps(rep["examples"][:5], ensure_ascii=False, default=s1._json))


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("cmd", choices=["measure", "parity"])
    ap.add_argument("--from", dest="day_from", type=int, default=START)
    ap.add_argument("--to", dest="day_to", type=int, default=int(time.strftime("%Y%m%d")))
    ap.add_argument("--n", type=int, default=500)
    a = ap.parse_args()
    if a.cmd == "measure":
        measure(a.day_from, a.day_to)
    else:
        parity(a.n)


if __name__ == "__main__":
    main()
