"""E1 결과 표 — `stock-research l2-daily` 의 trades.parquet 들을 사전등록 지표·판정으로 집계한다(수익 계산 없음).

사전등록: docs/research/2026-10-11-discovery-sets-l2/PREREGISTRATION.md §6·§7. 이 스크립트는 그 문서를 구현할 뿐 바꾸지 않는다.

    C:/stock/venv-dev/Scripts/python.exe scripts/research/l2_report.py data/research/l2-e1/run_M0C8 data/research/l2-e1/run_M0C0 ...

* 실행 이름 = manifest 의 관리(fallback_breakeven)·상한(stop_width_cap_ppm) → M0/M1 · C8/C0.
* 구성 = (실행, source, variant). 대조 = 같은 실행의 `R0_<source>`(앵커 연구는 같은 variant, 카탈로그는 N1A2).
* R = 하네스의 r_net_bp / 10⁴. 주표본 = CLOSED + 표시가 있는 CENSORED. `DATA_ENDED` 는 스트레스(전액 손실) 값을 따로 낸다.
* 모호 진입은 기본(손절 먼저)과 `r_net_bp_alt` 의 범위를 같이 낸다.
* 산출물 = <첫 실행 폴더의 부모>/report/ (CSV·Markdown).
"""

from __future__ import annotations

import json
import math
import sys
from pathlib import Path

import numpy as np
import pandas as pd

DEV_END = pd.Timestamp("2024-09-30")
SEED = 20261011
BOOT = 10_000
CATALOG_CONTROL_VARIANT = "N1A2"
PASS_T = 2.0
PASS_EDGE_R = 0.10
PASS_YEARS = 0.60
PASS_TOP10 = 0.30
PASS_MIN_N = 100


def run_label(manifest: dict) -> str:
    m = manifest["manage"]
    mgmt = "M0" if m["fallback_breakeven"] else "M1"
    cap = "C0" if m["stop_width_cap_ppm"] is None else f"C{int(m['stop_width_cap_ppm']) // 10_000}"
    return mgmt + cap


PROVENANCE: dict[str, dict] = {}


def load(dirs: list[Path]) -> pd.DataFrame:
    frames = []
    for d in dirs:
        manifest = json.loads((d / "manifest.json").read_text(encoding="utf-8"))
        t = pd.read_parquet(d / "trades.parquet")
        t["run"] = run_label(manifest)
        PROVENANCE[t["run"].iloc[0]] = {
            "generator": manifest["generator"], "fill_rule": manifest["fill_rule"], "pm_rule": manifest["pm_rule"],
            "precision_tier": manifest["precision_tier"], "price_policy": manifest["price_policy"],
            "candidates_sha256": manifest["candidates_sha256"], "package_hash": manifest["package_hash"],
            "engine_build": manifest["engine_build"], "run_dir": str(d),
        }
        frames.append(t)
    t = pd.concat(frames, ignore_index=True)
    t["decided"] = pd.to_datetime(t["decided"])
    t["period"] = np.where(t["decided"] <= DEV_END, "DEV", "VAL")
    t["month"] = t["decided"].dt.to_period("M").astype(str)
    t["year"] = t["decided"].dt.year
    t["R"] = t["r_net_bp"] / 1e4
    t["R_alt"] = t["r_net_bp_alt"].where(t["ambiguous_entry"], t["r_net_bp"]) / 1e4
    t["control"] = t["source"].str.startswith("R0_")
    return t


def stress_r(row: pd.Series) -> float:
    """`DATA_ENDED`: 남은 보유분을 0 에 판 값(전액 손실) — 체결 기록에서 다시 센다."""
    if row["reason"] != "DATA_ENDED" or not isinstance(row["events"], str):
        return row["R"]
    ev = json.loads(row["events"])
    budget = float(row["budget_1r"])
    cost = float(row["fill"]) * float(row["qty"]) + sum(float(a["price"]) * a["qty"] for a in ev["adds"])
    proceeds = sum(float(e["price"]) * e["qty"] for e in ev["exits"])
    return (proceeds - cost) / budget


def cluster_t(r: np.ndarray, groups: np.ndarray) -> tuple[float, float, int]:
    """평균과 결정월 클러스터 강건 t."""
    n = len(r)
    if n < 2:
        return (float(r.mean()) if n else math.nan, math.nan, 0)
    mean = r.mean()
    dev = pd.Series(r - mean).groupby(groups).sum().to_numpy()
    g = len(dev)
    if g < 2:
        return (mean, math.nan, g)
    se = math.sqrt((dev**2).sum() * g / (g - 1)) / n
    return (mean, mean / se if se > 0 else math.nan, g)


def summarize(x: pd.DataFrame) -> dict:
    r = x["R"].to_numpy()
    out = {"n": len(r)}
    if not len(r):
        return out
    mean, t, g = cluster_t(r, x["month"].to_numpy())
    wins, losses = r[r > 0], r[r <= 0]
    total = r.sum()
    top10 = np.sort(r)[-10:].sum() / total if total > 0 else math.nan
    years = x.groupby("year")["R"].mean()
    out.update({
        "mean_R": mean, "t_month": t, "se": abs(mean / t) if t and np.isfinite(t) and t != 0 else math.nan,
        "months": g, "median_R": float(np.median(r)),
        "p10_R": float(np.percentile(r, 10)), "p90_R": float(np.percentile(r, 90)),
        "win": float((r > 0).mean()), "payoff": float(wins.mean() / -losses.mean()) if len(wins) and len(losses)
        and losses.mean() < 0 else math.nan,
        "top10_share": top10, "years_pos": float((years > 0).mean()), "years": len(years),
        "mean_R_alt": float(x["R_alt"].mean()), "mean_R_stress": float(x["R_stress"].mean()),
        "t_stress": cluster_t(x["R_stress"].to_numpy(), x["month"].to_numpy())[1],
        "data_ended_share": float((x["reason"] == "DATA_ENDED").mean()),
        "ambiguous": int(x["ambiguous_entry"].sum()),
        "hold_med": float(x["sessions"].median()), "hold_p90": float(x["sessions"].quantile(0.9)),
        "adds_mean": float(x["adds"].mean()),
    })
    return out


def paired(set_rows: pd.DataFrame, ctl_rows: pd.DataFrame, rng: np.random.Generator) -> dict:
    """결정일 짝 차이: 날짜마다 (집합 평균 R − 대조 평균 R), 월 클러스터 t 와 월 블록 부트스트랩."""
    a = set_rows.groupby("decided")["R"].mean()
    b = ctl_rows.groupby("decided")["R"].mean()
    d = (a - b).dropna()
    if len(d) < 2:
        return {"pair_days": len(d)}
    months = d.index.to_period("M").astype(str).to_numpy()
    mean, t, g = cluster_t(d.to_numpy(), months)
    by_month = pd.Series(d.to_numpy()).groupby(months)
    sums = by_month.sum().to_numpy()
    counts = by_month.size().to_numpy()
    idx = rng.integers(0, len(sums), size=(BOOT, len(sums)))
    boot = sums[idx].sum(axis=1) / counts[idx].sum(axis=1)
    return {"pair_days": len(d), "edge_R": mean, "edge_t": t, "edge_ci_lo": float(np.percentile(boot, 2.5)),
            "edge_ci_hi": float(np.percentile(boot, 97.5))}


def dsr(monthly: dict[str, pd.Series]) -> dict[str, float]:
    """Deflated Sharpe(Bailey·López de Prado 2014): 구성별 월 R 합 Sharpe, N = 구성 수, 분산 = 구성 Sharpe 분산."""
    from statistics import NormalDist

    nd = NormalDist()
    sr = {k: (v.mean() / v.std(ddof=1) if len(v) > 2 and v.std(ddof=1) > 0 else math.nan) for k, v in monthly.items()}
    vals = np.array([s for s in sr.values() if np.isfinite(s)])
    n = len(vals)
    if n < 2:
        return {k: math.nan for k in monthly}
    gamma = 0.5772156649
    sr0 = math.sqrt(vals.var(ddof=1)) * ((1 - gamma) * nd.inv_cdf(1 - 1 / n) + gamma * nd.inv_cdf(1 - 1 / (n * math.e)))
    out = {}
    for k, v in monthly.items():
        s = sr[k]
        if not np.isfinite(s):
            out[k] = math.nan
            continue
        x = v.to_numpy()
        skew = float(pd.Series(x).skew())
        kurt = float(pd.Series(x).kurt()) + 3
        denom = 1 - skew * s + (kurt - 1) / 4 * s * s
        out[k] = nd.cdf((s - sr0) * math.sqrt(len(x) - 1) / math.sqrt(denom)) if denom > 0 else math.nan
    return out


def shrink(rows: pd.DataFrame) -> pd.Series:
    """경험적 베이즈 수축: 같은 실행의 구성들 사이 참 평균 분산 τ² = max(0, 평균들의 분산 − SE² 평균),
    수축값 = 전체 평균 + τ²/(τ² + SEᵢ²) × (평균ᵢ − 전체 평균). SE 를 모르면 수축값도 없다."""
    ok = rows["se"].notna() & rows["mean_R"].notna()
    out = pd.Series(math.nan, index=rows.index)
    if ok.sum() < 3:
        return out
    m, se2 = rows.loc[ok, "mean_R"], rows.loc[ok, "se"] ** 2
    grand = float(m.mean())
    tau2 = max(0.0, float(m.var(ddof=1)) - float(se2.mean()))
    out[ok] = grand + tau2 / (tau2 + se2) * (m - grand) if tau2 > 0 else grand
    return out


def expectancy(table: pd.DataFrame) -> pd.DataFrame:
    """자본 순서 입력의 잠정 판(v0, 계약 문서 STR-31 §5 확정 전): DEV 행만 순서에 쓰고 VAL 은 방향 일치 표지."""
    dev = table[table["period"] == "DEV"].copy()
    val = table[table["period"] == "VAL"].set_index(["run", "source", "variant"])["mean_R"]
    dev["shrunk_R"] = math.nan
    for _, rows in dev.groupby("run"):
        dev.loc[rows.index, "shrunk_R"] = shrink(rows)
    dev["val_mean_R"] = [val.get((r.run, r.source, r.variant), math.nan) for r in dev.itertuples()]
    dev["val_same_sign"] = np.sign(dev["val_mean_R"]) == np.sign(dev["mean_R"])
    dev["status"] = np.where(dev["n"] < PASS_MIN_N, "MEASUREMENT_INSUFFICIENT", "MEASURED")
    dev["source_kind"] = "BACKTEST_L2_DAILY"
    for key in ("generator", "fill_rule", "pm_rule", "precision_tier", "price_policy", "candidates_sha256",
                "package_hash", "engine_build"):
        dev[key] = dev["run"].map(lambda run, k=key: PROVENANCE.get(run, {}).get(k))
    dev["preregistration"] = "docs/research/2026-10-11-discovery-sets-l2/PREREGISTRATION.md"
    dev["window"] = f"DEV ..{DEV_END.date()}"
    dev = dev.sort_values(["run", "shrunk_R"], ascending=[True, False])
    dev["order_in_run"] = dev.groupby("run").cumcount() + 1
    cols = ["run", "source", "variant", "status", "order_in_run", "n", "mean_R", "se", "t_month", "shrunk_R", "dsr",
            "pass_dev", "val_mean_R", "val_same_sign", "source_kind", "window", "precision_tier", "generator",
            "fill_rule", "pm_rule", "price_policy", "package_hash", "candidates_sha256", "preregistration",
            "engine_build"]
    return dev[cols]


def main() -> None:
    dirs = [Path(a) for a in sys.argv[1:]]
    if not dirs:
        raise SystemExit(__doc__)
    t = load(dirs)
    t["R_stress"] = t.apply(stress_r, axis=1)
    out_dir = dirs[0].parent / "report"
    out_dir.mkdir(parents=True, exist_ok=True)
    funnel = (t.groupby(["run", "source", "variant", "period", "status", "reason"]).size()
              .rename("rows").reset_index())
    funnel.to_csv(out_dir / "funnel.csv", index=False)
    traded = t[(t["status"] == "CLOSED") | ((t["status"] == "CENSORED") & t["R"].notna())]
    rng = np.random.default_rng(SEED)
    rows = []
    monthly: dict[str, pd.Series] = {}
    for (run, source, variant), g in traded[~traded["control"]].groupby(["run", "source", "variant"]):
        catalog = ":" in source
        ctl_variant = CATALOG_CONTROL_VARIANT if catalog else variant
        ctl = traded[(traded["run"] == run) & (traded["source"] == f"R0_{source}") & (traded["variant"] == ctl_variant)]
        key = f"{run}|{source}|{variant}"
        for period in ("DEV", "VAL"):
            x = g[g["period"] == period]
            row = {"run": run, "source": source, "variant": variant, "period": period, **summarize(x)}
            row.update(paired(x, ctl[ctl["period"] == period], rng))
            rows.append(row)
            if period == "DEV":
                monthly[key] = x.groupby("month")["R"].sum()
    table = pd.DataFrame(rows)
    deflated = dsr(monthly)
    table["dsr"] = [deflated.get(f"{r.run}|{r.source}|{r.variant}", math.nan) if r.period == "DEV" else math.nan
                    for r in table.itertuples()]
    dev = table["period"] == "DEV"
    table["pass_dev"] = dev & (table["mean_R"] > 0) & (table["t_month"] >= PASS_T) \
        & (table["edge_R"] >= PASS_EDGE_R) & (table["edge_t"] >= PASS_T) & (table["years_pos"] >= PASS_YEARS) \
        & (table["top10_share"] < PASS_TOP10) & (table["n"] >= PASS_MIN_N) \
        & (table["mean_R_stress"] > 0) & (table["t_stress"] >= PASS_T)
    table.to_csv(out_dir / "configs.csv", index=False)
    expectancy(table).to_csv(out_dir / "expectancy.v0.csv", index=False)
    n_configs = int(dev.sum())
    lines = [f"# E1 결과 — 구성 {n_configs}개(DEV 기준), 통과 {int(table['pass_dev'].sum())}개", "",
             "R = 비용 후 거래당 net R. VAL = 2024-10~ (오염, OOS 아님). 통과 = 사전등록 §7 다섯 조건 전부.", ""]
    cols = ["run", "source", "variant", "period", "n", "mean_R", "t_month", "median_R", "win", "payoff",
            "top10_share", "years_pos", "edge_R", "edge_t", "dsr", "pass_dev"]
    show = table.sort_values(["period", "mean_R"], ascending=[True, False])[cols]
    lines.append(show.to_markdown(index=False, floatfmt=".3f"))
    (out_dir / "configs.md").write_text("\n".join(lines), encoding="utf-8")
    print(f"configs {n_configs} | pass {int(table['pass_dev'].sum())} -> {out_dir}")


if __name__ == "__main__":
    main()
