"""E2 결과 표 — 사전등록 docs/research/2026-10-11-e2-regime-entry-management/PREREGISTRATION.md 를 구현할 뿐 바꾸지 않는다.

    C:/stock/venv-dev/Scripts/python.exe -I -X utf8 scripts/research/e2_report.py <l2-e1 dir> [<out dir>]

입력(그 폴더 아래): E1 기준 실행 run_M0C8 · run_M0C0 · run_M1C8 · run_M1C0, E2 실행 run_E2d_M0C8((d) 종가 진입) · run_E2e_X0 ·
run_E2e_K10 · run_E2e_X0K10((e) 관리 변형, C0). 출력 = <dir>/report_e2/.

* (a) 국면: KOSPI 완료 일봉에 러너와 같은 라벨러(stockcore.compute_trend_state = rust/stock-data/src/regime.rs:809)를 결정일
  T 까지 420 달력일 창으로 걸어 bull · sideways · bear. E1 M0C8 의 카탈로그 거래를 아키타입 6 × 국면 3 칸으로 나누고 같은 칸·
  같은 결정일의 R0 와 짝 비교. bull − bear 차이는 두 표본 t(칸별 결정월 클러스터 SE 합).
* (d) 종가 진입: 같은 (쌍, 종목, 결정일)의 E2d 행 − E1 M0C8 행(짝 차이), 묶음 3.
* (e) 관리 변형: 같은 candidate_id(64비트 해시 키)의 변형 실행 행 − E1 M0C0 행(짝 차이), 아키타입 6 × 변형 3.
* 실행은 하나씩 읽고 각 부분이 쓰는 행만 남긴다(M0C8 카탈로그 행, M0C0·E2e 카탈로그 자기 행, E2d 전부); E1 의 DSR 월 합은
  읽는 동안 낸다.
* 유망(§5): 개선 ≥ +0.05R ∧ 짝 t ≥ 2 ∧ 연도 양수 ≥ 60 % ∧ 상위 10 비중 < 30 % — (a) 는 bull 칸 순 R > 0 ∧ t ≥ 2.
  VAL 은 유망한 구성만 방향 일치 여부. DSR = E1 166 + E2 39 구성의 월 R 합 위에서.
"""

from __future__ import annotations

import importlib.util
import json
import math
import sys
from pathlib import Path

import numpy as np
import pandas as pd

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[1]
_spec = importlib.util.spec_from_file_location("l2_report", HERE / "l2_report.py")
l2 = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(l2)

ARCHETYPE = {"A": "BREAKOUT", "B": "RETEST", "C": "PULLBACK", "D": "SUPPORT", "E": "REVERSAL", "F": "EVENT"}
REGIMES = ("bull", "sideways", "bear")
WINDOW_DAYS = 420  # regime_basis.rs: compute_trend_state over the basis's 420 calendar days
PROMISING_R = 0.05
# 보고서 머리(e2_meta.json)에 남기는 공개 사항 — 사전등록 §6 기록과 같은 문장.
DISCLOSURES = ["사전 열람(공개, 2026-10-11 약 20:30 KST, c2): e2_report 메모리 점검을 E1(옛 l2_slip.v1 정책 · 규칙 .2 후보) 기준 실행 4개로 돌리다 (a) DEV 칸 6줄이 출력에 찍혔다 — 돌파 bull −0.037 · sideways −0.146 · bear −0.092R, 리테스트 bull −0.120 · sideways −0.224 · bear −0.194R. 의도한 열람이 아니며 사전등록(v1 5852d82b, v1.1)은 그 전에 고정됐고 그 뒤 바꾼 것은 없다. 공식 E2 는 E1′ 위의 실행으로만 판정한다."]
E1_RUNS = ["run_M0C8", "run_M0C0", "run_M1C8", "run_M1C0"]
E2_RUNS = {"run_E2d_M0C8": "d", "run_E2e_X0": "X0", "run_E2e_K10": "K10", "run_E2e_X0K10": "X0K10"}
D_GROUPS = {  # (d): 기준(E1 M0C8) variant · 변형(E2d) variant · 쌍 고르기
    "R0_N1A2": ("N1A2", "CLA2", lambda s: s.str.startswith("R0_") & s.str.contains(":", regex=False)),
    "T3": ("OWN", "CLOSE", lambda s: s.str.endswith(":T3") & ~s.str.startswith("R0_")),
    "T6": ("OWN", "CLOSE", lambda s: s.str.endswith(":T6") & ~s.str.startswith("R0_")),
}


def archetype_of(source: str) -> str | None:
    """'<SETUP>:<Tn>' 또는 'R0_<SETUP>:<Tn>' → 아키타입. 앵커 연구 집합은 None."""
    pair = source.removeprefix("R0_")
    return ARCHETYPE.get(pair[:1]) if ":" in pair else None


def kospi_regimes(bars_source=None) -> pd.Series:
    """결정일(YYYYMMDD int) → bull/sideways/bear (러너 라벨러, 창 420 달력일, 결정일 봉 포함). `bars_source` = 시험용."""
    sys.path.insert(0, str(REPO))
    from scripts.research import acc_factor_search as afs

    core = afs.stockcore
    if bars_source is None:
        known = pd.Timestamp.now().value
        b = core.bars_view_panel(str(afs.LAKE), "KR", "2009-01-01", str(pd.Timestamp.today().date()),
                                 known_at_ns=known, symbols=["KOSPI"])["bars"]["KOSPI"]
    else:
        b = bars_source
    days = pd.to_datetime(b["days"], format="%Y%m%d")
    bars = [{"ts_ns": int(d.value), "open": round(o * 100), "high": round(h * 100), "low": round(lo * 100),
             "close": round(c * 100), "volume": int(v or 0)}
            for d, o, h, lo, c, v in zip(days, b["open"], b["high"], b["low"], b["close"], b["volume"], strict=True)]
    labels = {}
    start = 0
    for i, day in enumerate(days):
        while days[start] < day - pd.Timedelta(days=WINDOW_DAYS):
            start += 1
        res = core.compute_trend_state(bars[start: i + 1], 2)
        labels[int(day.strftime("%Y%m%d"))] = res["state"] if res else None
    return pd.Series(labels, name="regime")


def traded(t: pd.DataFrame) -> pd.DataFrame:
    return t[(t["status"] == "CLOSED") | ((t["status"] == "CENSORED") & t["R"].notna())]


def paired_diff(base: pd.DataFrame, var: pd.DataFrame, keys: list[str]) -> dict:
    """같은 키의 (변형 R − 기준 R), 결정월 클러스터 t, 월 블록 부트스트랩 CI, 연도 양수 비율, 상위 10 비중."""
    cols = list(dict.fromkeys([*keys, "R", "decided"]))
    m = var[cols].merge(base[[*keys, "R"]], on=keys, suffixes=("_v", "_b"))
    if len(m) < 2:
        return {"pairs": len(m)}
    d = (m["R_v"] - m["R_b"]).to_numpy()
    months = m["decided"].dt.to_period("M").astype(str).to_numpy()
    mean, t, _ = l2.cluster_t(d, months)
    rng = np.random.default_rng(l2.SEED)
    by = pd.Series(d).groupby(months)
    sums, counts = by.sum().to_numpy(), by.size().to_numpy()
    idx = rng.integers(0, len(sums), size=(l2.BOOT, len(sums)))
    boot = sums[idx].sum(axis=1) / counts[idx].sum(axis=1)
    years = pd.Series(d).groupby(m["decided"].dt.year.to_numpy()).mean()
    top = np.sort(d)[-10:].sum() / d.sum() if d.sum() > 0 else math.nan
    return {"pairs": len(m), "diff_R": mean, "diff_t": t, "diff_ci_lo": float(np.percentile(boot, 2.5)),
            "diff_ci_hi": float(np.percentile(boot, 97.5)), "years_pos": float((years > 0).mean()),
            "top10_share": top, "variant_mean_R": float(m["R_v"].mean()), "base_mean_R": float(m["R_b"].mean())}


def ymd(decided: pd.Series) -> pd.Series:
    return decided.dt.year * 10_000 + decided.dt.month * 100 + decided.dt.day


def e1_monthly(t: pd.DataFrame) -> dict[str, pd.Series]:
    """E1 의 166 구성의 DEV 월 R 합 — l2_report 와 같은 규칙(M1 의 카탈로그 행·재표지 실행 제외)."""
    x = t[t["run_dir"].isin(E1_RUNS) & ~t["control"] & (t["period"] == "DEV")]
    catalog = x["source"].str.contains(":", regex=False)
    x = x[~(catalog & x["run_dir"].str.startswith("run_M1"))]
    return {f"e1|{r}|{s}|{v}": g.groupby("month")["R"].sum()
            for (r, s, v), g in x.groupby(["run_dir", "source", "variant"])}


def main() -> None:
    root = Path(sys.argv[1])
    out = Path(sys.argv[2]) if len(sys.argv) > 2 else root / "report_e2"
    out.mkdir(parents=True, exist_ok=True)
    present = [root / n for n in [*E1_RUNS, *E2_RUNS] if (root / n).exists()]
    calendar = l2.session_calendar(present)
    monthly: dict[str, pd.Series] = {}
    keep: dict[str, pd.DataFrame] = {}
    for d in present:
        # one run at a time, keyed by its folder: E2's runs share E1's management labels (M0C8, M0C0)
        x = traded(l2.load([d], ids=True, calendar=calendar))
        x["run_dir"] = d.name
        x["archetype"] = x["source"].map(archetype_of)
        if d.name in E1_RUNS:
            monthly.update(e1_monthly(x))
        catalog = x["archetype"].notna()
        if d.name == "run_M0C8":  # (a) 와 (d) 기준: 카탈로그 행(대조 포함)
            keep[d.name] = x[catalog]
        elif d.name == "run_E2d_M0C8":
            keep[d.name] = x
        elif d.name in ("run_M0C0", *E2_RUNS):  # (e) 기준·변형: 카탈로그 자기 행
            keep[d.name] = x[catalog & ~x["control"]]
        del x
    # E1′ 과 E2 는 같은 측정 정책(사전등록 v2.3)이어야 짝비교가 된다.
    slips = {prov["slip_policy"] for prov in l2.PROVENANCE.values()}
    if len(slips) != 1:
        raise SystemExit(f"runs measured under different slip policies {sorted(slips)}")
    empty = next(iter(keep.values())).iloc[0:0]
    rows: list[dict] = []
    e1_count = len(monthly)

    # (a) 국면 — E1 M0C8 카탈로그 거래
    m0c8 = keep.get("run_M0C8", empty).copy()
    m0c8["regime"] = ymd(m0c8["decided"]).map(kospi_regimes())
    for period in ("DEV", "VAL"):
        p = m0c8[(m0c8["period"] == period) & m0c8["archetype"].notna()]
        for arch in ARCHETYPE.values():
            for regime in REGIMES:
                cell = p[(p["archetype"] == arch) & (p["regime"] == regime)]
                own, ctl = cell[~cell["control"]], cell[cell["control"]]
                row = {"part": "a", "config": f"{arch}|{regime}", "period": period, **l2.summarize(own)}
                row.update(l2.paired(own, ctl, np.random.default_rng(l2.SEED)))
                rows.append(row)
                if period == "DEV" and len(own):
                    monthly[f"a|{arch}|{regime}"] = own.groupby("month")["R"].sum()

    # (d) 종가 진입 — 같은 (쌍, 종목, 결정일)
    e2d = keep.get("run_E2d_M0C8", empty)
    for name, (base_variant, var_variant, pick) in D_GROUPS.items():
        b = m0c8[pick(m0c8["source"]) & (m0c8["variant"] == base_variant)]
        v = e2d[pick(e2d["source"]) & (e2d["variant"] == var_variant)]
        for period in ("DEV", "VAL"):
            rows.append({"part": "d", "config": f"{name}|close", "period": period,
                         **paired_diff(b[b["period"] == period], v[v["period"] == period],
                                       ["source", "instrument", "decided"])})
        if len(v):
            monthly[f"d|{name}|close"] = v[v["period"] == "DEV"].groupby("month")["R"].sum()

    # (e) 관리 변형 — 같은 candidate_id, 기준 = E1 M0C0 (카탈로그 자기 행)
    m0c0 = keep.get("run_M0C0", empty)
    for run_dir, name in E2_RUNS.items():
        if name == "d":
            continue
        e = keep.get(run_dir, empty)
        for arch in ARCHETYPE.values():
            for period in ("DEV", "VAL"):
                rows.append({"part": "e", "config": f"{arch}|{name}", "period": period,
                             **paired_diff(m0c0[(m0c0["archetype"] == arch) & (m0c0["period"] == period)],
                                           e[(e["archetype"] == arch) & (e["period"] == period)], ["candidate_key"])})
            if len(e):
                monthly[f"e|{arch}|{name}"] = e[(e["archetype"] == arch) & (e["period"] == "DEV")].groupby(
                    "month")["R"].sum()

    table = pd.DataFrame(rows)
    for col in ("mean_R", "t_month", "se", "diff_R", "diff_t", "years_pos", "top10_share"):
        if col not in table:  # 한 부분의 실행이 아직 없으면(예: E2 실행 전) 그 열이 통째로 빠진다
            table[col] = math.nan
    deflated = l2.dsr(monthly)  # E1 166 + E2 칸 전부의 Sharpe 분산 위에서
    table["dsr"] = [deflated.get(f"{r.part}|{r.config}", math.nan) if r.period == "DEV" else math.nan
                    for r in table.itertuples()]
    dev = table["period"] == "DEV"
    a_ok = (table["part"] == "a") & table["config"].str.endswith("|bull") & (table["mean_R"] > 0) & (
        table["t_month"] >= l2.PASS_T)
    de_ok = table["part"].isin(["d", "e"]) & (table["diff_R"] >= PROMISING_R) & (table["diff_t"] >= l2.PASS_T) & (
        table["years_pos"] >= l2.PASS_YEARS) & (table["top10_share"] < l2.PASS_TOP10)
    table["promising"] = dev & (a_ok | de_ok)
    # bull − bear (a): 두 표본, 칸별 SE 합
    for period in ("DEV", "VAL"):
        for arch in ARCHETYPE.values():
            bull = table[(table["part"] == "a") & (table["config"] == f"{arch}|bull") & (table["period"] == period)]
            bear = table[(table["part"] == "a") & (table["config"] == f"{arch}|bear") & (table["period"] == period)]
            if len(bull) and len(bear) and "se" in table:
                diff = float(bull["mean_R"].iloc[0] - bear["mean_R"].iloc[0])
                se = math.hypot(float(bull["se"].iloc[0]), float(bear["se"].iloc[0]))
                rows_idx = bull.index[0]
                table.loc[rows_idx, "bull_minus_bear"] = diff
                table.loc[rows_idx, "bull_minus_bear_t"] = diff / se if se and math.isfinite(se) else math.nan
    table.to_csv(out / "e2_configs.csv", index=False)
    e2_count = len(monthly) - e1_count
    meta = {"preregistration": "docs/research/2026-10-11-e2-regime-entry-management/PREREGISTRATION.md",
            "disclosures": DISCLOSURES,
            "e1_configs_in_dsr": e1_count, "e2_configs_in_dsr": e2_count,
            "promising": table.loc[table["promising"], ["part", "config"]].to_dict("records"),
            "runs": sorted(d.name for d in present)}
    (out / "e2_meta.json").write_text(json.dumps(meta, ensure_ascii=False, indent=1), encoding="utf-8")
    print(f"E2 rows {len(table)} | DSR over E1 {e1_count} + E2 {e2_count} | promising "
          f"{int(table['promising'].sum())} -> {out}")


if __name__ == "__main__":
    main()
