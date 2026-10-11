"""E1 결과 표 — `stock-research l2-daily` 의 trades.parquet 들을 사전등록 지표·판정으로 집계한다(수익 계산 없음).

사전등록: docs/research/2026-10-11-discovery-sets-l2/PREREGISTRATION.md §6·§7. 이 스크립트는 그 문서를 구현할 뿐 바꾸지 않는다.
자본 순서 표의 생산 규칙: plan/impl/STR-31-setups.md §5.

    C:/stock/venv-dev/Scripts/python.exe scripts/research/l2_report.py data/research/l2-e1/run_M0C8 data/research/l2-e1/run_M0C0 ... \
        [--priority strategies/capital/setup_priority.v1.json]

* 실행 이름 = manifest 의 관리(fallback_breakeven)·상한(stop_width_cap_ppm) → M0/M1 · C8/C0.
* 구성 = (실행, source, variant). 대조 = 같은 실행의 `R0_<source>`(앵커 연구는 같은 variant, 카탈로그는 N1A2).
* R = 하네스의 r_net_bp / 10⁴. 주표본 = CLOSED + 표시가 있는 CENSORED. `DATA_ENDED` 는 스트레스(전액 손실) 값을 따로 낸다.
* 모호 진입은 기본(손절 먼저)과 `r_net_bp_alt` 의 범위를 같이 낸다.
* 기대값(STR-31 §5): 실행마다(= (cap_variant, pm) 한 그룹) 카탈로그 쌍의 DEV 거래 ≥ 100 이고 사다리 의존이 아닌 행만 MEASURED.
  τ² = DerSimonian–Laird, μ = 랜덤효과 정밀도 가중 평균, 수축 = μ + τ²/(τ² + SE²)(m − μ). 나머지 행 = μ(MEASURED 행이 없으면 0).
* `--priority` 를 주면 그 표(PREREGISTERED 행)에 측정 행을 덮어 report/setup_priority.v1.json 을 쓴다: 표의 (cap_variant, pm) 이
  실행의 (상한, 매니페스트 pm_axis) 와 같은 쌍만 RESEARCH_L2 가 된다. 순위 = 표 전체에서 값 내림차순, 동점은 prereg_rank.
* 산출물 = <첫 실행 폴더의 부모>/report/ (CSV·Markdown·JSON).
"""

from __future__ import annotations

import argparse
import json
import math
from pathlib import Path

import numpy as np
import pandas as pd

DEV_START = "2011-01-03"  # 사전등록 §0 — 후보 결정일 하한(l2_candidates.py)
DEV_END = pd.Timestamp("2024-09-30")
VAL_START = "2024-10-01"
SEED = 20261011
BOOT = 10_000
CATALOG_CONTROL_VARIANT = "N1A2"
PASS_T = 2.0
PASS_EDGE_R = 0.10
PASS_YEARS = 0.60
PASS_TOP10 = 0.30
PASS_MIN_N = 100
TIMING_CODE = {"T1": "T1_OPEN_RANGE", "T2": "T2_LINE_CROSS", "T3": "T3_CLOSE_CONFIRM", "T4": "T4_LIMIT_AT_LINE",
               "T5": "T5_SIGNAL_BAR", "T6": "T6_AT_CLOSE"}


PREREGISTERED_PACKAGE = "S04_SWING_BREAKOUT@1.4.0"  # 사전등록 §5: 모든 쌍을 이 패키지의 V4 로 관리


def labels(manifest: dict) -> tuple[str, str, str]:
    """(관리 M0/M1, 상한 C8/C0, 관리 패키지 ID@VERSION)."""
    m = manifest["manage"]
    mgmt = "M0" if m["fallback_breakeven"] else "M1"
    cap = "C0" if m["stop_width_cap_ppm"] is None else f"C{int(m['stop_width_cap_ppm']) // 10_000}"
    return mgmt, cap, "@".join(Path(manifest["request"]["package"]).parts[-3:-1])


def run_label(manifest: dict) -> str:
    """M0C8 처럼 — E2 (e) 변형이면 X0(X 종가 이탈 끔)·K<쿠션 ATR × 10>(패키지 0.5 가 아닐 때)을, 사전등록 패키지가 아닌 패키지로
    관리한 실행(재표지 실행)은 뒤에 그 패키지를 붙인다."""
    mgmt, cap, package = labels(manifest)
    m = manifest["manage"]
    variant = ("X0" if m.get("x_exit") is False else "") + (
        f"K{int(m['hard_stop_cushion_ppm']) // 100_000}" if m.get("hard_stop_cushion_ppm", 500_000) != 500_000 else "")
    return mgmt + cap + variant + ("" if package == PREREGISTERED_PACKAGE else f"|{package}")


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
            # 패키지의 지문 PM 축(af7aee33 부터). 측정 행의 `pm` 키 — 없는 옛 실행은 자본 순서 표에 들어가지 않는다.
            "pm_axis": manifest.get("pm_axis"), "manage": manifest["manage"],
            # 관리에 쓴 패키지(ID@VERSION) — 측정 행의 패키지와 다를 수 있다(E1 은 모든 쌍을 S04 1.4.0 의 V4 로 관리).
            "management_package": labels(manifest)[2], "mgmt": labels(manifest)[0], "cap": labels(manifest)[1],
            # 재표지 실행: 다른 패키지(예 S08 의 pm 축)로 같은 쌍을 다시 관리 — 표에만 쓰고 사전등록 구성 수에 넣지 않는다.
            "relabel": labels(manifest)[2] != PREREGISTERED_PACKAGE,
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


def dersimonian_laird(m: np.ndarray, se: np.ndarray) -> tuple[float, float]:
    """랜덤효과 메타분석(DerSimonian–Laird 1986): w = 1/SE², Q = Σw(m − m̄_w)², τ² = max(0, (Q − (k − 1))/(Σw − Σw²/Σw));
    μ = Σ m/(SE² + τ²) ÷ Σ 1/(SE² + τ²) — 랜덤효과 모형에서 각 평균이 μ 에 대해 갖는 정밀도로 가중(τ² = 0 이면 1/SE²)."""
    k = len(m)
    if k == 0:
        return 0.0, 0.0
    if k == 1:
        return float(m[0]), 0.0
    v = se**2
    w = 1.0 / v
    fixed = float((w * m).sum() / w.sum())
    q = float((w * (m - fixed) ** 2).sum())
    c = float(w.sum() - (w**2).sum() / w.sum())
    tau2 = max(0.0, (q - (k - 1)) / c) if c > 0 else 0.0
    w_re = 1.0 / (v + tau2)
    return float((w_re * m).sum() / w_re.sum()), tau2


def catalog_pair(source: str) -> tuple[str, str] | None:
    """카탈로그 구성의 source = '<SETUP>:<Tn>' → (setup, Timing::code()). 앵커 연구·대조는 None."""
    if source.startswith("R0_") or ":" not in source:
        return None
    setup, short = source.split(":", 1)
    return (setup, TIMING_CODE[short]) if short in TIMING_CODE else None


def expectancy(table: pd.DataFrame, ladder: set[tuple[str, str]]) -> pd.DataFrame:
    """STR-31 §5 의 기대값 — 실행(= (cap, pm) 그룹)마다 카탈로그 쌍의 DEV 행. 사다리 의존 쌍은 v1 측정이 자기 기대값이 아니라
    풀링에서 빼고 표시만 한다."""
    keys = [catalog_pair(s) for s in table["source"]]
    cat = table[[k is not None for k in keys]].copy()
    cat["setup"] = [catalog_pair(s)[0] for s in cat["source"]]
    cat["timing"] = [catalog_pair(s)[1] for s in cat["source"]]
    dev = cat[cat["period"] == "DEV"].copy()
    val = cat[cat["period"] == "VAL"].set_index(["run", "source", "variant"])
    dev["ladder_dependent"] = [(s, t) in ladder for s, t in zip(dev["setup"], dev["timing"], strict=True)]
    se_ok = dev["se"].notna() & (dev["se"] > 0) & dev["mean_R"].notna()
    dev["status"] = np.where(dev["ladder_dependent"], "LADDER_UNMEASURABLE_V1",
                             np.where((dev["n"] >= PASS_MIN_N) & se_ok, "MEASURED", "MEASUREMENT_INSUFFICIENT"))
    for col in ("mu", "tau2", "weight", "shrunk_R", "value_R"):
        dev[col] = math.nan
    for _, rows in dev.groupby("run"):
        measured = rows[rows["status"] == "MEASURED"]
        mu, tau2 = dersimonian_laird(measured["mean_R"].to_numpy(), measured["se"].to_numpy())
        if measured.empty:
            mu = 0.0
        dev.loc[rows.index, ["mu", "tau2"]] = [mu, tau2]
        weight = tau2 / (tau2 + measured["se"] ** 2) if tau2 > 0 else measured["se"] * 0.0
        dev.loc[measured.index, "weight"] = weight
        dev.loc[measured.index, "shrunk_R"] = mu + weight * (measured["mean_R"] - mu)
        dev.loc[rows.index, "value_R"] = mu
        dev.loc[measured.index, "value_R"] = dev.loc[measured.index, "shrunk_R"]
    dev["val_n"] = [val["n"].get((r.run, r.source, r.variant), 0) if "n" in val else 0 for r in dev.itertuples()]
    dev["val_mean_R"] = [val["mean_R"].get((r.run, r.source, r.variant), math.nan) if "mean_R" in val else math.nan
                         for r in dev.itertuples()]
    dev["direction_agrees"] = np.where(dev["val_mean_R"].notna() & dev["mean_R"].notna(),
                                       np.sign(dev["val_mean_R"]) == np.sign(dev["mean_R"]), None)
    dev["pm_axis"] = dev["run"].map(lambda run: PROVENANCE.get(run, {}).get("pm_axis"))
    dev["cap_variant"] = dev["run"].map(lambda run: PROVENANCE[run]["cap"])
    dev = dev.sort_values(["run", "value_R"], ascending=[True, False])
    cols = ["run", "cap_variant", "pm_axis", "setup", "timing", "source", "variant", "status", "ladder_dependent", "n",
            "months", "mean_R", "se", "t_month", "dsr", "mu", "tau2", "weight", "shrunk_R", "value_R", "val_n",
            "val_mean_R", "direction_agrees", "pass_dev"]
    return dev[cols]


def finite(x: object) -> object:
    """JSON 값: NaN·inf → null, numpy 수 → Python 수."""
    if x is None:
        return None
    if isinstance(x, (bool, np.bool_)):
        return bool(x)
    if isinstance(x, (int, np.integer)):
        return int(x)
    if isinstance(x, (float, np.floating)):
        return float(x) if math.isfinite(float(x)) else None
    return x


def priority(exp: pd.DataFrame, current: dict, val_end: str) -> dict:
    """자본 순서 표(STR-31 §5): `current`(PREREGISTERED 표)에 측정 행을 덮고 표 전체 순위를 다시 매긴다."""
    table = json.loads(json.dumps(current))
    # Only a run managed exactly as the package declares (M0) measures the package's `pm`: M1 switches stage 1′
    # off, which the manifest's pm_axis (the compiled package's) does not show.
    eligible = sorted(run for run in exp["run"].unique()
                      if PROVENANCE[run]["mgmt"] == "M0" and PROVENANCE[run].get("pm_axis")
                      and PROVENANCE[run]["manage"].get("adds") is True)  # KR 의 V4 구조 불타기 그대로
    exp = exp[exp["run"].isin(eligible)]
    group_mu: dict[tuple[str, str], float] = {}
    for run, rows in exp.groupby("run"):
        group = (rows["cap_variant"].iloc[0], PROVENANCE[run]["pm_axis"])
        if group in group_mu:
            raise SystemExit(f"two eligible runs measure the same (cap_variant, pm) {group}")
        group_mu[group] = float(rows["mu"].iloc[0])
    measured_rows = 0
    for row in table["rows"]:
        group = (row["cap_variant"], row["pm"])
        hit = exp[(exp["setup"] == row["setup"]) & (exp["timing"] == row["timing"])
                  & (exp["cap_variant"] == row["cap_variant"]) & (exp["pm_axis"] == row["pm"])]
        mu = group_mu.get(group, 0.0)
        value = mu
        if not hit.empty and not row["ladder_dependent"]:
            e = hit.iloc[0]
            prov = PROVENANCE[e["run"]]
            row["source"] = "RESEARCH_L2"
            row["status"] = e["status"]
            if e["status"] == "MEASURED":
                value = float(e["shrunk_R"])
                measured_rows += 1
            row["measurement"] = {
                "harness": {"generator": prov["generator"], "fill_rule": prov["fill_rule"], "pm_rule": prov["pm_rule"]},
                "precision": prov["precision_tier"],
                "candidate_file_sha256": prov["candidates_sha256"],
                "prereg_commit": table["prereg"]["commit"],
                "price_policy": prov["price_policy"],
                "dev_window": [DEV_START, str(DEV_END.date())],
                "val_window": [VAL_START, val_end],
                "dev": {"n_trades": finite(e["n"]), "n_clusters": finite(e["months"]), "mean_net_r": finite(e["mean_R"]),
                        "cluster_se": finite(e["se"]), "dsr": finite(e["dsr"])},
                "shrinkage": {"grand_mean": finite(e["mu"]), "tau2": finite(e["tau2"]), "weight": finite(e["weight"]),
                              "shrunk_mean_net_r": finite(e["shrunk_R"])},
                "val": {"n_trades": finite(e["val_n"]), "mean_net_r": finite(e["val_mean_R"]),
                        "direction_agrees": finite(e["direction_agrees"])},
                "management_package": prov["management_package"],
                "management_package_hash": prov["package_hash"], "engine_build": prov["engine_build"],
            }
        row["value_ppm"] = round(value * 1e6)
    ordered = sorted(table["rows"], key=lambda r: (-r["value_ppm"], r["prereg_rank"]))
    for rank, row in enumerate(ordered, start=1):
        row["rank"] = rank
    table["rows"] = sorted(table["rows"], key=lambda r: r["rank"])
    table["as_of"] = str(pd.Timestamp.now(tz="Asia/Seoul").date())
    table["notes"] = [n for n in table["notes"] if not n.startswith("RESEARCH_L2 rows:")] + [
        f"RESEARCH_L2 rows: E1 harness runs {eligible} (package management, M0); {measured_rows} MEASURED "
        f"(DEV n ≥ {PASS_MIN_N}); "
        "a (cap_variant, pm) group with no MEASURED row keeps μ = 0."]
    return table


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("runs", nargs="+", type=Path)
    parser.add_argument("--priority", type=Path, help="strategies/capital/setup_priority.v1.json (PREREGISTERED)")
    args = parser.parse_args()
    dirs: list[Path] = args.runs
    t = load(dirs)
    t["R_stress"] = t.apply(stress_r, axis=1)
    out_dir = dirs[0].parent / "report"
    out_dir.mkdir(parents=True, exist_ok=True)
    funnel = (t.groupby(["run", "source", "variant", "period", "status", "reason"]).size()
              .rename("rows").reset_index())
    funnel.to_csv(out_dir / "funnel.csv", index=False)
    traded = t[(t["status"] == "CLOSED") | ((t["status"] == "CENSORED") & t["R"].notna())]
    # 사전등록 §4: 카탈로그는 M0 × 상한 2 만 시험 수 N 에 든다 — M1 실행의 카탈로그 행(과 그 대조)은 구성이 아니다.
    catalog_row = traded["source"].str.removeprefix("R0_").str.contains(":", regex=False)
    traded = traded[~(catalog_row & traded["run"].str.startswith("M1"))]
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
            if period == "DEV" and not PROVENANCE[run]["relabel"]:
                monthly[key] = x.groupby("month")["R"].sum()
    table = pd.DataFrame(rows)
    table["preregistered"] = [not PROVENANCE[run]["relabel"] for run in table["run"]]
    deflated = dsr(monthly)
    table["dsr"] = [deflated.get(f"{r.run}|{r.source}|{r.variant}", math.nan) if r.period == "DEV" else math.nan
                    for r in table.itertuples()]
    dev = (table["period"] == "DEV") & table["preregistered"]
    table["pass_dev"] = dev & (table["mean_R"] > 0) & (table["t_month"] >= PASS_T) \
        & (table["edge_R"] >= PASS_EDGE_R) & (table["edge_t"] >= PASS_T) & (table["years_pos"] >= PASS_YEARS) \
        & (table["top10_share"] < PASS_TOP10) & (table["n"] >= PASS_MIN_N) \
        & (table["mean_R_stress"] > 0) & (table["t_stress"] >= PASS_T)
    table.to_csv(out_dir / "configs.csv", index=False)
    current = json.loads(args.priority.read_text(encoding="utf-8")) if args.priority else None
    ladder = ({(r["setup"], r["timing"]) for r in current["rows"] if r["ladder_dependent"]} if current else set())
    exp = expectancy(table, ladder)
    exp.to_csv(out_dir / "expectancy.csv", index=False)
    if current:
        val_end = str(t.loc[t["period"] == "VAL", "decided"].max().date()) if (t["period"] == "VAL").any() else None
        out = priority(exp, current, val_end)
        (out_dir / "setup_priority.v1.json").write_text(json.dumps(out, ensure_ascii=False, indent=2) + "\n",
                                                         encoding="utf-8", newline="\n")
    n_configs = int(dev.sum())
    lines = [f"# E1 결과 — 구성 {n_configs}개(DEV 기준), 통과 {int(table['pass_dev'].sum())}개", "",
             "R = 비용 후 거래당 net R. VAL = 2024-10~ (오염, OOS 아님). 통과 = 사전등록 §7 여섯 조건 전부.", ""]
    relabel = sorted(run for run, prov in PROVENANCE.items() if prov["relabel"])
    if relabel:
        lines += [f"재표지 실행 {relabel}: 같은 쌍을 다른 패키지(자기 pm 축)로 다시 관리한 실행 — 자본 순서 표의 그 패키지 행에만 쓰고 "
                  "사전등록 구성 수·DSR·통과 판정에는 넣지 않는다(BAR_ONLY 는 ① 선제손절을 시뮬레이션하지 않아 거래는 같다).", ""]
    cols = ["run", "source", "variant", "period", "n", "mean_R", "t_month", "median_R", "win", "payoff",
            "top10_share", "years_pos", "edge_R", "edge_t", "dsr", "pass_dev"]
    show = table.sort_values(["period", "mean_R"], ascending=[True, False])[cols]
    lines.append(show.to_markdown(index=False, floatfmt=".3f"))
    (out_dir / "configs.md").write_text("\n".join(lines), encoding="utf-8")
    print(f"configs {n_configs} | pass {int(table['pass_dev'].sum())} | expectancy rows {len(exp)} -> {out_dir}")


if __name__ == "__main__":
    main()
