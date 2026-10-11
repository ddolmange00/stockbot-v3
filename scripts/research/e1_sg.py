"""E1 사전등록 §7-1 보조 검사 S-G — E1′ 거래를 결정일 T 의 STR-30 규칙 ⓐ·ⓑ 적중/비적중으로 나눈 net R 차이(조작 = §10-10).

    C:/stock/venv-dev/Scripts/python.exe -I -X utf8 scripts/research/e1_sg.py data/research/l2-e1p [--out <dir>]

* 규칙 = scripts/research/acc_factor_search.py 의 technical_factors · fundamental_rows · fundamentals_at · pct_rank · pick(상위 10 %)을
  그대로 부른다. 기준일만 월말이 아니라 결정일 T 마다(2019-07-01 ~ DEV 끝), 모집단도 그 파일의 기준일 모집단 그대로(보통주 lane · T 종가
  ≥ 1,000 · 20세션 거래대금 ≥ 10억 · 252세션 한 세그먼트 · 기술 지표 8개), 오늘 뷰. ⓐ near_high + trend_tpl + cash_quality ·
  ⓑ near_high + earn_yield.
* 메모리: 종목마다 일봉을 한 번 numpy 로 읽어 두고(세션 축 = 모든 종목 날짜의 합집합, read_panel 과 같음), CHUNK 종목씩 그 축에 다시
  맞춰 기술 지표를 계산한 뒤 결정 구간의 모집단 행만 남긴다 — 기술 지표는 열(종목)마다 독립이라 묶음 계산이 전체 계산과 같다.
* 거래 = run_M0C0 의 DEV 거래(대조 제외), 집합 37 = 카탈로그 33쌍(OWN) + 앵커 4집합(N1A2). T 에 모집단 밖이거나 점수가 없으면 미판정.
* 통계 = 적중 − 비적중 평균 R: [1, 적중] 회귀 계수, 결정월 클러스터 CR1 SE, 양측 정규 p, 두 팔 ≥ 30 일 때만 검정, BH-FDR q ≤ 0.10.
* 산출 = <root>/report_sg/ — sg.csv · sg.md · sg_meta.json · rules_KR.parquet(결정 구간의 날짜 × 모집단 종목 규칙 표).
"""

from __future__ import annotations

import argparse
import hashlib
import importlib.util
import json
import math
import subprocess
import sys
import time
from pathlib import Path

import numpy as np
import pandas as pd

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[1]
sys.path.insert(0, str(REPO))
sys.path.insert(0, str(REPO / "python"))

from scripts.research import acc_factor_search as afs  # noqa: E402

_spec = importlib.util.spec_from_file_location("l2_report", HERE / "l2_report.py")
l2 = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(l2)

MARKET = "KR"
FROM = pd.Timestamp("2019-07-01")  # 재무가 있는 구간(사전등록 §7-1)
DEV_END = l2.DEV_END
ANCHOR_SETS = ("BASE", "C6", "P1", "P2")
ANCHOR_VARIANT = "N1A2"
RULES = {"a": ("near_high", "trend_tpl", "cash_quality"), "b": ("near_high", "earn_yield")}
GRADE = 0.10  # acc_factor_search GRADES "top10pct"
MIN_ARM = 30
FDR = 0.10
CHUNK = 400
UNIVERSE_FACTORS = tuple(n for n in afs.T_FACTORS if n != "sector_rs")


def log(msg: str) -> None:
    print(f"{time.strftime('%H:%M:%S')} {msg}", flush=True)


# ---------------------------------------------------------------- rules at every decision session

def read_lanes(ids: list[str], end: str) -> tuple[dict[str, tuple[pd.DatetimeIndex, dict[str, np.ndarray]]],
                                                   pd.DatetimeIndex]:
    """종목마다 (날짜, 고가·저가·종가·거래대금 float32, 세그먼트) — afs.read_panel 이 행렬에 넣는 값 그대로."""
    known = time.time_ns()
    lanes: dict[str, tuple[pd.DatetimeIndex, dict[str, np.ndarray]]] = {}
    for at in range(0, len(ids), CHUNK):
        part = ids[at: at + CHUNK]
        panel = afs.stockcore.bars_view_panel(str(afs.LAKE), MARKET, afs.START[MARKET], end, known_at_ns=known,
                                              symbols=part)
        for sym, b in panel["bars"].items():
            idx = pd.to_datetime(b["days"], format="%Y%m%d")
            tv = np.asarray([np.nan if v is None else v for v in b["turnover"]], dtype=np.float64)
            proxy = np.asarray(b["close"], dtype=np.float64) * np.asarray(b["volume"], dtype=np.float64)
            tv = np.where(np.isnan(tv), proxy, tv)  # read_panel: KR 은 결측만 종가 × 거래량
            cut_days = set(b.get("cuts") or [])
            seg = np.cumsum([1 if d in cut_days else 0 for d in b["days"]]).astype(np.int16)
            lanes[sym] = (idx, {"high": np.asarray(b["high"], dtype=np.float32),
                                "low": np.asarray(b["low"], dtype=np.float32),
                                "close": np.asarray(b["close"], dtype=np.float32),
                                "turnover": tv.astype(np.float32), "seg": seg})
        del panel
        log(f"  lanes {MARKET} {min(at + CHUNK, len(ids))}/{len(ids)}")
    days = np.unique(np.concatenate([idx.to_numpy() for idx, _ in lanes.values()])) if lanes else np.array([])
    return lanes, pd.DatetimeIndex(days)


def chunk_panel(lanes: dict, syms: list[str], sessions: pd.DatetimeIndex) -> dict[str, pd.DataFrame]:
    """read_panel 의 행렬 중 이 종목들의 열 — 같은 세션 축, 같은 dtype, 세그먼트는 빈 날을 앞 값으로."""
    out = {}
    have = [s for s in syms if s in lanes]
    for k in ("high", "low", "close", "turnover", "seg"):
        cols = {s: pd.Series(lanes[s][1][k], index=lanes[s][0]) for s in have}
        out[k] = pd.DataFrame(cols).reindex(index=sessions, columns=syms)
    out["seg"] = out["seg"].ffill()
    return out


def population_rows(f: dict[str, pd.DataFrame], close: pd.DataFrame, syms: list[str],
                    sessions: pd.DatetimeIndex) -> pd.DataFrame:
    """결정 구간의 날짜마다 afs.build 의 기준일 모집단 행 — (date, instrument_id, close, near_high, trend_tpl)."""
    pos = np.flatnonzero((sessions >= FROM) & (sessions <= DEV_END))
    c = close.to_numpy()[pos]
    with np.errstate(invalid="ignore"):
        mask = ~np.isnan(c) & (c >= afs.MIN_PRICE[MARKET]) & (f["_adv20"].to_numpy()[pos] >= afs.MIN_TURNOVER[MARKET])
    mask &= f["_ok252"].to_numpy()[pos].astype(bool)
    for name in UNIVERSE_FACTORS:
        mask &= ~np.isnan(f[name].to_numpy(dtype=np.float64)[pos])
    r, k = np.nonzero(mask)
    return pd.DataFrame({
        "date": sessions[pos][r],
        "instrument_id": np.asarray(syms, dtype=object)[k],
        "close": c[r, k].astype(np.float64),
        "near_high": f["near_high"].to_numpy(dtype=np.float64)[pos][r, k],
        "trend_tpl": f["trend_tpl"].to_numpy(dtype=np.float64)[pos][r, k],
    })


def rule_table(ids: list[str], end: str) -> pd.DataFrame:
    lanes, sessions = read_lanes(ids, end)
    log(f"{MARKET}: {len(lanes)} lanes, sessions {sessions[0].date()}..{sessions[-1].date()} ({len(sessions)})")
    parts = []
    for at in range(0, len(ids), CHUNK):
        syms = ids[at: at + CHUNK]
        p = chunk_panel(lanes, syms, sessions)
        f = afs.technical_factors(p, {})
        parts.append(population_rows(f, p["close"], syms, sessions))
        del p, f
        log(f"  factors {min(at + CHUNK, len(ids))}/{len(ids)}")
    del lanes
    long = pd.concat(parts, ignore_index=True)
    fund = afs.fundamental_rows(MARKET)
    cq = np.full(len(long), np.nan)
    eps = np.full(len(long), np.nan)
    inst = long["instrument_id"].to_numpy()
    for day, idx in long.groupby("date").indices.items():
        fa = afs.fundamentals_at(fund, pd.Timestamp(day), pd.Index(inst[idx]))
        cq[idx] = fa["cash_quality"].to_numpy(dtype=np.float64)
        eps[idx] = fa["eps_"].to_numpy(dtype=np.float64)
    long["cash_quality"] = cq
    long["earn_yield"] = eps / long["close"].to_numpy()  # afs.build 와 같이 eps ÷ 그날 종가
    for rule, factors in RULES.items():
        score = afs.pct_rank(long, factors)
        long[f"rule_{rule}"] = afs.pick(long, score, GRADE).astype(float).reindex(long.index)
    log(f"rules: {len(long):,} (date, instrument) rows over {long['date'].nunique()} sessions")
    return long


# ---------------------------------------------------------------- the test

def cluster_diff(r: np.ndarray, hit: np.ndarray, groups: np.ndarray) -> tuple[float, float, float]:
    """R 을 [1, 적중] 에 회귀한 적중 계수(= 두 평균의 차), 결정월 클러스터 CR1 SE 의 t, 양측 정규 p."""
    x = np.column_stack([np.ones_like(r), hit])
    inv = np.linalg.inv(x.T @ x)
    beta = inv @ x.T @ r
    e = r - x @ beta
    s = pd.DataFrame(x * e[:, None]).groupby(groups).sum().to_numpy()
    g, n = len(s), len(r)
    if g < 2:
        return float(beta[1]), math.nan, math.nan
    v = inv @ (s.T @ s) @ inv * (g / (g - 1)) * ((n - 1) / (n - 2))
    t = float(beta[1] / math.sqrt(v[1, 1])) if v[1, 1] > 0 else math.nan
    p = math.erfc(abs(t) / math.sqrt(2)) if math.isfinite(t) else math.nan
    return float(beta[1]), t, p


def bh(p: pd.Series) -> pd.Series:
    q = pd.Series(np.nan, index=p.index)
    valid = p.dropna().sort_values()
    m = len(valid)
    if m:
        raw = valid.to_numpy() * m / np.arange(1, m + 1)
        q.loc[valid.index] = np.minimum(np.minimum.accumulate(raw[::-1])[::-1], 1.0)
    return q


def test_table(trades: pd.DataFrame) -> pd.DataFrame:
    rows = []
    for source, g in trades.groupby("source"):
        for rule in RULES:
            col = g[f"rule_{rule}"]
            decided = g[col.notna()]
            hit, miss = decided[decided[f"rule_{rule}"] == 1.0], decided[decided[f"rule_{rule}"] == 0.0]
            row = {"set": source, "kind": "catalog" if ":" in source else "anchor", "rule": rule, "n": len(g),
                   "n_hit": len(hit), "n_miss": len(miss), "n_undecided": int(col.isna().sum()),
                   "hit_share": len(hit) / len(decided) if len(decided) else math.nan,
                   "mean_hit": float(hit["R"].mean()) if len(hit) else math.nan,
                   "mean_miss": float(miss["R"].mean()) if len(miss) else math.nan}
            if len(hit) >= MIN_ARM and len(miss) >= MIN_ARM:
                diff, t, p = cluster_diff(decided["R"].to_numpy(dtype=np.float64),
                                          decided[f"rule_{rule}"].to_numpy(dtype=np.float64),
                                          decided["month"].to_numpy())
                row.update({"diff_R": diff, "t": t, "p": p})
            rows.append(row)
    table = pd.DataFrame(rows)
    for col in ("diff_R", "t", "p"):
        if col not in table:
            table[col] = math.nan
    table["q"] = bh(table["p"])
    table["flag"] = np.where(table["q"] <= FDR, np.where(table["diff_R"] > 0, "UP", "DOWN"), "")
    return table.sort_values(["q", "set", "rule"], na_position="last").reset_index(drop=True)


def file_sha(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


def main() -> None:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("root", type=Path, help="E1′ 폴더(run_M0C0 가 있는 곳)")
    ap.add_argument("--out", type=Path, help="기본 <root>/report_sg")
    a = ap.parse_args()
    out = a.out or a.root / "report_sg"
    out.mkdir(parents=True, exist_ok=True)
    run = a.root / "run_M0C0"
    manifest = json.loads((run / "manifest.json").read_text(encoding="utf-8"))
    ids = afs.common_filter(MARKET, afs.lake_instruments(MARKET))
    log(f"{MARKET}: {len(ids)} common instruments")
    rules = rule_table(ids, pd.Timestamp.today().strftime("%Y-%m-%d"))
    rules.to_parquet(out / f"rules_{MARKET}.parquet", index=False)

    t = l2.load([run], ids=True)
    t = t[~t["control"] & (t["period"] == "DEV") & (t["decided"] >= FROM)]
    catalog = t["source"].str.contains(":", regex=False)
    t = t[(catalog & (t["variant"] == "OWN")) | (t["source"].isin(ANCHOR_SETS) & (t["variant"] == ANCHOR_VARIANT))]
    m = t.merge(rules[["date", "instrument_id", "rule_a", "rule_b"]], how="left",
                left_on=["decided", "instrument"], right_on=["date", "instrument_id"])
    if len(m) != len(t):
        raise SystemExit(f"rule join changed the trade count {len(t)} -> {len(m)} (duplicate (date, instrument))")
    table = test_table(m)
    table.to_csv(out / "sg.csv", index=False)

    coverage = (m.assign(year=m["decided"].dt.year)
                .groupby("year")[["rule_a", "rule_b"]].agg(lambda s: float(s.notna().mean())).round(3))
    commit = subprocess.run(["git", "-C", str(REPO), "rev-parse", "HEAD"], capture_output=True, text=True).stdout.strip()
    meta = {
        "preregistration": "docs/research/2026-10-11-discovery-sets-l2/PREREGISTRATION.md §7-1 · §10-10",
        "run": str(run), "candidates_sha256": manifest["candidates_sha256"], "engine_build": manifest["engine_build"],
        "slip_policy": manifest["manage"].get("slip_policy"), "decisions": [str(FROM.date()), str(DEV_END.date())],
        "sets": int(table["set"].nunique()), "tests_with_p": int(table["p"].notna().sum()), "fdr": FDR, "min_arm": MIN_ARM,
        "flags": table.loc[table["flag"] != "", ["set", "rule", "flag", "diff_R", "q"]].to_dict("records"),
        "trades": len(m), "rule_rows": len(rules), "sessions": int(rules["date"].nunique()),
        "population_median": float(rules.groupby("date").size().median()),
        "decided_share_by_year": coverage.to_dict(),
        "acc_factor_search_sha256": file_sha(HERE / "acc_factor_search.py"), "repo_head": commit,
        "fundamental_periods_generation": (afs.ANALYSIS / "fundamental_periods" / f"market={MARKET}" / "CURRENT")
        .read_text().strip(),
    }
    (out / "sg_meta.json").write_text(json.dumps(meta, ensure_ascii=False, indent=1, default=str), encoding="utf-8")
    cols = ["set", "rule", "n", "n_hit", "n_miss", "n_undecided", "hit_share", "mean_hit", "mean_miss", "diff_R", "t", "q",
            "flag"]
    lines = [f"# S-G — E1′ M0C0 DEV 거래(결정 {FROM.date()}~{DEV_END.date()}) × STR-30 규칙 ⓐ·ⓑ", "",
             "사전등록 §7-1 · §10-10. diff_R = 적중 − 비적중 평균 net R(결정월 클러스터 t), q = BH-FDR(두 팔 ≥ 30 인 검정만). "
             "UP = 적중 쪽이 높음(q ≤ 0.10, 상향 곱수 측정 후보), DOWN = 보고만(감액 제안 없음).", "",
             table[cols].to_markdown(index=False, floatfmt=".3f")]
    (out / "sg.md").write_text("\n".join(lines), encoding="utf-8")
    log(f"S-G: {len(m):,} trades, {meta['tests_with_p']} tests, flags {len(meta['flags'])} -> {out}")


if __name__ == "__main__":
    main()
