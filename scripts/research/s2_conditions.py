"""S2 — 셋업 스토리 조건 측정 (사전등록 `docs/research/2026-10-26-setup-stories/PREREGISTRATION.md` v1.0).

    C:\\stock\\venv-dev\\Scripts\\python.exe scripts\\research\\s2_conditions.py

S1 사건표(`data/research/s1-selection/events_KR.parquet`, 읽기 전용) 위에 수급 SM20·수축 CTR·시장 낙폭 KDD 를 붙이고, 사전등록 §4~§6 의
147 시험을 S1 과 같은 짝 edge(`s1_selection.paired_edge`)로 판정해 `data/research/s2-conditions/report/` 에 쓴다.
3분위 경계는 결과를 읽기 전에 DEV R0V 행에서 한 번 정해 `s2_cuts.json` 에 먼저 쓴다. 결과를 보고 상수를 바꾸지 않는다.
"""
from __future__ import annotations

import importlib.util
import json
import math
import sys
import time
from pathlib import Path

import numpy as np
import pandas as pd
import pyarrow as pa
import pyarrow.parquet as pq

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[1]
sys.path.insert(0, str(REPO))

_spec = importlib.util.spec_from_file_location("s1_selection", HERE / "s1_selection.py")
s1 = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(s1)

EVENTS = REPO / "data" / "research" / "s1-selection" / "events_KR.parquet"
FLOWS = REPO / "data" / "lake" / "canonical" / "investor_flows" / "market=KR"
OUT = REPO / "data" / "research" / "s2-conditions"
DEV_END, VAL_FROM = s1.DEV_END, s1.VAL_FROM
MIN_FREE_GB = 1.5  # 시스템 여유 메모리가 이 아래면 멈춘다(러너 가동 중)

COLS = ["kind", "pair", "instrument", "decided", "F17", "B10", "B20", "B10_tclose",
        "F01", "F02", "F03", "F05", "F08", "F10", "F11", "F13", "F14", "F18", "F19", "F21", "F22"]
RESULTS = ("B10", "B20", "B10_tclose")

FAMILY1 = ("A1_52W_HIGH:T2", "A2_BOX_BREAKOUT:T2", "A3_DOUBLE_BOTTOM:T2", "A6_DONCHIAN_20:T2", "A7_DONCHIAN_55:T2",
           "A8_STAGE2_WEEKLY:T3", "A9_CONVERGING_LINES:T2")
FAMILY2 = ("C3_SMA50_FIRST_TOUCH:T4", "B2_FLIP_RETEST:T4", "C2_EMA10_PULLBACK:T4", "C2_EMA21_PULLBACK:T4",
           "C4_SUPPORT_ZONE:T4", "D2_CONFLUENCE_ZONE:T4", "B1_PIVOT_RETEST:T4", "C6_SURGE_PULLBACK:T4",
           "F2_POST_GAP_PULLBACK:T4")
TERCILE_KEYS = ("F05", "CTR", "F11", "SM20", "F01", "F21")


def log(msg: str) -> None:
    import psutil
    free = psutil.virtual_memory().available / 2**30
    print(f"{time.strftime('%H:%M:%S')} [free {free:.1f} GB · peak {s1.peak_ws_gb():.2f} GB] {msg}", flush=True)
    if free < MIN_FREE_GB:
        raise SystemExit(f"system free memory {free:.1f} GB < {MIN_FREE_GB} — stopped (runner protection)")


# ---------------------------------------------------------------- 입력

def read_events() -> pd.DataFrame:
    pf = pq.ParquetFile(EVENTS)
    parts = []
    for i in range(pf.num_row_groups):
        t = pf.read_row_group(i, columns=COLS)
        parts.append(t)
    t = pa.concat_tables(parts)
    del parts
    df = t.to_pandas(strings_to_categorical=True)
    del t
    for c in COLS:
        if df[c].dtype == np.float64:
            df[c] = df[c].astype(np.float32)
    for c in RESULTS:
        df[c] = df[c].astype(object)
    return df


def latest_files(root: Path) -> list[Path]:
    """각 파티션(·bucket)의 CURRENT 가 가리키는 세대의 parquet."""
    out = []
    for cur in root.rglob("CURRENT"):
        gen = cur.read_text().strip()
        out += sorted((cur.parent / f"gen-{gen}").glob("*.parquet"))
    return out


def flow_sm20(instruments: set[str]) -> pd.DataFrame:
    """(instrument, decided) → SM20 의 분자: Σ20 (외국인 + 기관 순매수, 원). 창 = 그 종목 수급 행 20개, 15행 미만 또는 창 > 31 달력일 = 결측."""
    cols = ["instrument_id", "session_date", "foreign_net_value", "institution_net_value", "revision", "source_value_unit"]
    names = sorted(instruments)
    code = {n: i for i, n in enumerate(names)}
    frames = []
    for f in latest_files(FLOWS):
        t = pq.read_table(f, columns=cols).to_pandas()
        t = t[t["instrument_id"].isin(instruments)]
        units = set(t["source_value_unit"].unique())
        if units - {"KRW_MILLION"}:  # 원천 단위가 바뀌면 적재 환산도 다시 봐야 한다
            raise SystemExit(f"unexpected flow unit {units} in {f}")
        frames.append(pd.DataFrame({
            "iid": t["instrument_id"].map(code).astype(np.int32), "session_date": t["session_date"],
            "foreign_net_value": t["foreign_net_value"], "institution_net_value": t["institution_net_value"],
            "revision": t["revision"]}))
    fl = pd.concat(frames, ignore_index=True)
    del frames
    fl = fl.sort_values(["iid", "session_date", "revision"]).drop_duplicates(["iid", "session_date"], keep="last")
    # 저장 값 = 원(`source_value_unit` KRW_MILLION 은 원천의 단위 — 적재 때 원으로 바뀜: 005930 2010-06 외국인 매수 101,037주 = 777.8억)
    fl["net"] = fl["foreign_net_value"].astype("float64") + fl["institution_net_value"].astype("float64")
    fl["day"] = pd.to_datetime(fl["session_date"])
    g = fl.groupby("iid", sort=False)
    fl["sum20"] = g["net"].transform(lambda s: s.rolling(20, min_periods=15).sum())
    fl["span"] = (fl["day"] - g["day"].shift(19)).dt.days
    fl.loc[fl["span"] > 31, "sum20"] = np.nan
    fl["decided"] = fl["day"].dt.strftime("%Y%m%d").astype(np.int64)
    log(f"flows rows {len(fl):,} · instruments {fl['iid'].nunique():,} · "
        f"{fl['decided'].min()}..{fl['decided'].max()}")
    out = fl[["iid", "decided", "sum20"]].copy()
    out["instrument"] = np.asarray(names, dtype=object)[out["iid"].to_numpy()]
    return out.drop(columns="iid")


def kospi_drawdown() -> pd.Series:
    core = s1.afs.stockcore
    b = core.bars_view_panel(str(s1.afs.LAKE), "KR", "2009-01-01", str(pd.Timestamp.today().date()),
                             known_at_ns=s1.KNOWN_AT_NS, symbols=["KOSPI"])["bars"]["KOSPI"]
    c = pd.Series(np.asarray(b["close"], dtype=np.float64), index=[int(d) for d in b["days"]])
    return (c / c.rolling(252, min_periods=252).max() - 1).rename("KDD")


# ---------------------------------------------------------------- 시험

def verdict(dev: dict, val: dict, n_dev: int) -> str:
    e, t = dev.get("edge", 0), dev.get("t", 0)
    if not (isinstance(e, float) and math.isfinite(e)):
        return "UNDECIDED"
    ok1 = e > 0 and t >= 3.2
    ok2 = n_dev >= 100
    ok3 = dev.get("year_pos", 0) >= 0.6
    ok4 = val.get("edge") is not None and np.sign(val.get("edge", 0)) == np.sign(e)
    if ok1 and ok2 and ok3 and ok4:
        return "SELECTS"
    if ok1 and ok2:
        return "DEV_ONLY"
    if e <= 0 and t <= -3.2:
        return "ADVERSE"
    return "UNDECIDED"


def edge_block(p: pd.DataFrame, c: pd.DataFrame) -> dict:
    out = {}
    for col in RESULTS:
        out[col] = s1.paired_edge(p, c, col, True)
    return out


def run_pair_test(evp: pd.DataFrame, pair: str, cid: str, cond: pd.Series) -> dict:
    """`evp` = 그 쌍의 행만(PAIR·R0V), `cond` = 전체 사건표 색인의 조건."""
    row = {"pair": pair, "cond": cid}
    for name, lo, hi in (("dev", 0, DEV_END), ("val", VAL_FROM, 99999999)):
        span = (evp["decided"] >= lo) & (evp["decided"] <= hi)
        pair_all = evp[span & (evp["kind"] == "PAIR")]
        ctrl = evp[span & (evp["kind"] == "R0V")]
        p = pair_all[cond.loc[pair_all.index].fillna(False).to_numpy(dtype=bool)]
        cc = ctrl[cond.loc[ctrl.index].fillna(False).to_numpy(dtype=bool)]
        row[f"{name}_n"] = s1.rates(p, "B10", True).get("n", 0)
        row[f"{name}_rates"] = s1.rates(p, "B10", True)
        row[f"{name}_vs_random"] = edge_block(p, ctrl)
        row[f"{name}_vs_setup"] = edge_block(p, pair_all)
        row[f"{name}_vs_random_cond"] = edge_block(p, cc)
    row["verdict"] = verdict(row["dev_vs_random"]["B10"], row["val_vs_random"]["B10"], row["dev_n"])
    row["verdict_B20"] = verdict(row["dev_vs_random"]["B20"], row["val_vs_random"]["B20"], row["dev_n"])
    return row


def regime_split(evp: pd.DataFrame, cond: pd.Series) -> list[dict]:
    span = evp["decided"] <= DEV_END
    p = evp[span & (evp["kind"] == "PAIR")]
    p = p[cond.loc[p.index].fillna(False).to_numpy(dtype=bool)]
    c = evp[span & (evp["kind"] == "R0V")]
    rows = []
    for reg in ("bull", "sideways", "bear"):
        rows.append({"split": f"F17={reg}", **s1.paired_edge(p[p["F17"] == reg], c[c["F17"] == reg], "B10", True)})
    dd_p, dd_c = p["KDD"] <= -0.10, c["KDD"] <= -0.10
    rows.append({"split": "KDD<=-10%", **s1.paired_edge(p[dd_p], c[dd_c], "B10", True)})
    rows.append({"split": "KDD>-10%", **s1.paired_edge(p[~dd_p & p["KDD"].notna()], c[~dd_c & c["KDD"].notna()],
                                                       "B10", True)})
    return rows


def run_state_test(base: pd.DataFrame, sid: str, cond: pd.Series) -> dict:
    row = {"cond": sid}
    for name, lo, hi in (("dev", 0, DEV_END), ("val", VAL_FROM, 99999999)):
        b = base[(base["decided"] >= lo) & (base["decided"] <= hi)]
        p = b[cond.loc[b.index].fillna(False).to_numpy(dtype=bool)]
        row[f"{name}_n"] = s1.rates(p, "B10", True).get("n", 0)
        row[f"{name}_rates_B10"] = s1.rates(p, "B10", True)
        row[f"{name}_rates_B20"] = s1.rates(p, "B20", True)
        row[f"{name}_vs_all"] = edge_block(p, b)
    row["verdict"] = verdict(row["dev_vs_all"]["B10"], row["val_vs_all"]["B10"], row["dev_n"])
    row["verdict_B20"] = verdict(row["dev_vs_all"]["B20"], row["val_vs_all"]["B20"], row["dev_n"])
    return row


def _json(o):
    if isinstance(o, (np.integer,)):
        return int(o)
    if isinstance(o, (np.floating,)):
        return float(o)
    if isinstance(o, (np.bool_,)):
        return bool(o)
    return str(o)


def main() -> None:
    rep = OUT / "report"
    rep.mkdir(parents=True, exist_ok=True)
    log("reading events")
    ev = read_events()
    log(f"events {len(ev):,}")

    sm = flow_sm20(set(ev["instrument"].astype(str).unique()))
    ev["instrument"] = ev["instrument"].astype(str)
    ev = ev.merge(sm, on=["instrument", "decided"], how="left")
    del sm
    ev["instrument"] = ev["instrument"].astype("category")
    ev["SM20"] = (ev["sum20"] / (20.0 * np.exp(ev["F22"].astype(np.float64)))).astype(np.float32)
    ev = ev.drop(columns="sum20")
    ev["CTR"] = (ev["F14"] / (ev["F13"] / math.sqrt(252.0))).astype(np.float32)
    kdd = kospi_drawdown()
    ev["KDD"] = ev["decided"].map(kdd).astype(np.float32)
    log(f"joined · SM20 known {ev['SM20'].notna().mean():.3f} · KDD known {ev['KDD'].notna().mean():.3f}")

    # 3분위 경계 — 결과 열을 읽기 전에 DEV R0V 에서 한 번
    r0v_dev = ev[(ev["kind"] == "R0V") & (ev["decided"] <= DEV_END)]
    cuts = {}
    for k in TERCILE_KEYS:
        v = r0v_dev[k].astype(np.float64)
        v = v[np.isfinite(v)]
        cuts[k] = {"q33": float(np.quantile(v, 1 / 3)), "q67": float(np.quantile(v, 2 / 3)), "n": int(len(v))}
    del r0v_dev
    (rep / "s2_cuts.json").write_text(json.dumps(cuts, indent=1), encoding="utf-8")
    log(f"cuts {json.dumps(cuts)}")

    def top(k):
        return ev[k] > cuts[k]["q67"]

    def bottom(k):
        return ev[k] < cuts[k]["q33"]

    trend = (ev["F01"] > 0) & (ev["F02"] > 0) & (ev["F03"] > 0)
    near, tight, surge = top("F05"), bottom("CTR"), top("F11")
    rs, smt = ev["F08"] >= 0.80, top("SM20")
    acc3 = near & tight & surge
    leader = trend & rs & near
    c_fam1 = {"c1_TREND": trend, "c2_NEAR": near, "c3_TIGHT": tight, "c4_SURGE": surge, "c5_RS": rs, "c6_SM": smt,
              "c7_ACC3": acc3, "c8_LEADER": leader, "c9_LEADER_SM": leader & smt, "c10_ACC3_TREND": acc3 & trend}
    up = (ev["F01"] > 0) & (ev["F03"] > 0)
    c_fam2 = {"p1_UP": up, "p2_UP_Q": up & (ev["F18"] == 1) & (ev["F19"] == 1), "p3_UP_DIP": up & (ev["F10"] < 0),
              "p4_UP_COOL": up & ~top("F01"), "p5_UP_SM": up & smt, "p6_UP_RS": up & (ev["F08"] >= 0.70),
              "p7_DOWNTREND": ev["F01"] < 0}
    cheap_q = (ev["F18"] == 1) & (ev["F19"] == 1) & (ev["F05"] <= -0.30) & top("F21")
    c_fam3 = {"s1_CHEAP_Q": cheap_q, "s2_CHEAP_Q_KDD": cheap_q & (ev["KDD"] <= -0.10),
              "s3_CHEAP_Q_BEAR": cheap_q & (ev["F17"] == "bear"), "s4_SM_ONLY": smt,
              "s5_SM_QUIET": smt & (ev["F10"] <= 0), "s6_LEADER_ONLY": leader, "s7_ACC3_ONLY": acc3}

    tests, regimes = [], []
    for fam, pairs, conds in (("F1", FAMILY1, c_fam1), ("F2", FAMILY2, c_fam2)):
        for pair in pairs:
            evp = ev[(ev["pair"] == pair) & ev["kind"].isin(["PAIR", "R0V"])]
            base_row = run_pair_test(evp, pair, "none", pd.Series(True, index=ev.index))
            base_row["family"] = fam
            tests.append(base_row)
            for cid, cond in conds.items():
                r = run_pair_test(evp, pair, cid, cond)
                r["family"] = fam
                tests.append(r)
                regimes.append({"pair": pair, "cond": cid, "splits": regime_split(evp, cond)})
            log(f"{fam} {pair} done")
    (rep / "s2_tests.json").write_text(json.dumps(tests, indent=1, default=_json), encoding="utf-8")
    (rep / "s2_regime.json").write_text(json.dumps(regimes, indent=1, default=_json), encoding="utf-8")

    base = ev[ev["kind"] == "R0V"].drop_duplicates(["instrument", "decided"])
    states = []
    for sid, cond in c_fam3.items():
        r = run_state_test(base, sid, cond)
        r["family"] = "F3"
        states.append(r)
        log(f"F3 {sid} done")
    (rep / "s2_states.json").write_text(json.dumps(states, indent=1, default=_json), encoding="utf-8")
    (OUT / "run.json").write_text(json.dumps({
        "events": str(EVENTS.relative_to(REPO)), "events_sha256": s1.sha256(EVENTS),
        "prereg": "v1.0 2026-10-26", "script_sha256": s1.sha256(Path(__file__)),
        "rows": int(len(ev)), "peak_working_set_gb": s1.peak_ws_gb(),
        "finished": time.strftime("%Y-%m-%dT%H:%M:%S")}, indent=1), encoding="utf-8")
    log(f"report → {rep}")


if __name__ == "__main__":
    main()
