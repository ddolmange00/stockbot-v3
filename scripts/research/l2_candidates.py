"""E1 후보 파일 — scan-setups 결과와 전조 규칙에서 `l2_candidates.v1` 을 만든다(하네스 `stock-research l2-daily` 입력).

사전등록: docs/research/2026-10-11-discovery-sets-l2/PREREGISTRATION.md (v2, PM 10-11 방향 변경 반영). 이 스크립트는 그 문서를
구현할 뿐 바꾸지 않는다. 수익은 계산하지 않는다(체결·관리·비용은 하네스, Rust).

    C:/stock/venv-dev/Scripts/python.exe scripts/research/l2_candidates.py scan  --market KR   # 설치본 scan-setups, 구간별(읽기 전용)
    C:/stock/venv-dev/Scripts/python.exe scripts/research/l2_candidates.py build --market KR   # 후보 파일 + 요약

* 모집단 = scan-setups members(판정한 lane) 중 보통주(6자 코드 끝 0)·실거래 종가 ≥ 1,000원·20세션 평균 거래대금 ≥ 10억원.
* 카탈로그 = scan-setups 의 (셋업, 타이밍) 쌍마다 그 행의 E·X·타이밍 그대로(변형 없음): T1·T2·T5 → LINE_CROSS(추격 500bp,
  `setups::CHASE_CAP`) · T3 → CLOSE_CONFIRM(T 에 이미 확인이면 T 종가) · T4 → LIMIT_AT_LINE · T6 → AT_CLOSE, 대기 5세션(러너 TTL).
* 앵커 연구 = BASE(러너 두 검출기 T 발화) · C6(급등일 저가 포함) · P1/P2(전조 all1/all2, 오늘 뷰에서 mover_features 정의로
  재계산) × 트리거 3 × 앵커 2~3.
* 같은 집합·같은 종목은 마지막으로 남긴 후보로부터 20세션 안 재신호를 버린다(mover_management_sim 과 같은 규칙).
* 무작위 대조 R0 = 같은 결정일에 집합 후보 수만큼 모집단에서 무작위(seed 20261011): 앵커 연구 집합은 같은 트리거·앵커(A1·A2),
  카탈로그 쌍은 N1·A2(다음 시가·2세션 저가 — 셋업 구조가 없는 종목의 공통 앵커).

산출물 = data/research/l2-e1/ (git 밖).
"""

from __future__ import annotations

import argparse
import hashlib
import json
import re
import subprocess
import sys
import time
from pathlib import Path

import numpy as np
import pandas as pd
import pyarrow as pa
import pyarrow.parquet as pq

REPO = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(REPO))
sys.path.insert(0, str(REPO / "python"))

from scripts.research import acc_factor_search as afs  # noqa: E402

OUT = REPO / "data" / "research" / "l2-e1"
SCAN_EXE = Path(r"C:\stock\bin\stock-analysis.exe")
PREREG = "docs/research/2026-10-11-discovery-sets-l2/PREREGISTRATION.md"
SEED = 20261011
COOLDOWN = 20
WINDOW = 5  # 미체결 시나리오 TTL 5거래일(STRATEGY §4) — 카탈로그 대기
CATALOG_CHASE_BP = 500  # setups::CHASE_CAP
MIN_TURNOVER = {"KR": 1.0e9}
MIN_PRICE = {"KR": 1000.0}
FIRST_DECISION = {"KR": 20110103}
CHUNK = 500
SESSIONS_BACK = 4_000
# 전조 규칙(사전등록 §3, mover_management_sim.entry_sets() 의 all1·all2 그대로)
PRECURSORS = {
    "P1": (("dd_h60", "<=", -0.3387), ("ma60r", ">=", 0.1306)),
    "P2": (("dd_h20", "<=", -0.2372), ("ma20r", ">=", 0.06328)),
}
TRIGGERS = (("N1", "NEXT_OPEN", 1), ("PH", "PRIOR_HIGH_STOP", 3), ("RV", "REVERSAL_CLOSE", 3))
ANCHORS = (("A1", "LAST_N_LOW", 1), ("A2", "LAST_N_LOW", 2))
TIMING_TRIGGER = {
    "T1_OPEN_RANGE": ("LINE_CROSS", CATALOG_CHASE_BP),
    "T2_LINE_CROSS": ("LINE_CROSS", CATALOG_CHASE_BP),
    "T5_SIGNAL_BAR": ("LINE_CROSS", CATALOG_CHASE_BP),
    "T3_CLOSE_CONFIRM": ("CLOSE_CONFIRM", None),
    "T4_LIMIT_AT_LINE": ("LIMIT_AT_LINE", None),
    "T6_AT_CLOSE": ("AT_CLOSE", None),
}
EPOCH = pd.Timestamp("1970-01-01")
SCHEMA = pa.schema([
    ("candidate_id", pa.string()), ("instrument", pa.string()), ("decided", pa.int32()), ("source", pa.string()),
    ("variant", pa.string()), ("trigger", pa.string()), ("window", pa.int32()), ("entry_line", pa.float64()),
    ("x_rule", pa.string()), ("x_from", pa.int32()), ("x_to", pa.int32()), ("x_given", pa.float64()),
    ("x_sessions", pa.int32()), ("chase_bp", pa.int32()), ("fired", pa.bool_()),
])


def log(msg: str) -> None:
    print(f"{time.strftime('%H:%M:%S')} {msg}", flush=True)


def sha256(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as f:
        for block in iter(lambda: f.read(1 << 20), b""):
            h.update(block)
    return h.hexdigest()


def ymd_of_d32(d32: pd.Series) -> pd.Series:
    return (EPOCH + pd.to_timedelta(d32.astype("int64"), unit="D")).dt.strftime("%Y%m%d").astype("int32")


# ---------------------------------------------------------------- scan

def scan(market: str) -> None:
    """설치본 scan-setups 를 오프셋 구간마다 한 번씩(전경, 짧은 단위). 뒤 단절로 고르지 않게 `--horizon 0`."""
    out = OUT / "scan"
    out.mkdir(parents=True, exist_ok=True)
    lake_root = REPO / "data"
    for k, lo in enumerate(range(0, SESSIONS_BACK, CHUNK)):
        target = out / f"scan_{market}_{k:02d}.parquet"
        if target.exists():
            log(f"  skip {target.name} (있음)")
            continue
        hi = min(lo + CHUNK, SESSIONS_BACK)
        # 읽는 달 = 이 구간의 가장 오래된 결정일 + 판정 창 310봉(+여유)까지 — 20.5세션/월로 넉넉히.
        months = min(240, (hi + 330) // 20 + 2)
        cmd = [str(SCAN_EXE), "scan-setups", "--market", market, "--data-root", str(lake_root),
               "--out", str(target), "--offsets", ",".join(str(o) for o in range(lo, hi)), "--horizon", "0",
               "--months", str(months), "--min-turnover", str(int(MIN_TURNOVER[market])),
               "--floors", str(int(MIN_TURNOVER[market])), "--threads", "2"]
        t = time.time()
        log(f"scan {market} chunk {k} offsets {lo}..{hi - 1}")
        done = subprocess.run(cmd, capture_output=True, text=True, encoding="utf-8", errors="replace", check=False)
        (out / f"scan_{market}_{k:02d}.log").write_text(done.stdout + done.stderr, encoding="utf-8")
        if done.returncode != 0:
            raise SystemExit(f"scan-setups chunk {k} exit {done.returncode}: {done.stderr[-2000:]}")
        log(f"  done {time.time() - t:.0f}s")


# ---------------------------------------------------------------- build

def load_scan(market: str, keyed: pd.MultiIndex | None = None) -> tuple[pd.DataFrame, pd.DataFrame, list[str]]:
    rows, members, files = [], [], []
    for path in sorted((OUT / "scan").glob(f"scan_{market}_*.parquet")):
        if path.name.endswith(".members.parquet"):
            continue
        mpath = path.with_suffix(".members.parquet")
        r = pq.read_table(path, columns=["as_of", "instrument", "setup", "timing", "fired", "entry",
                                          "invalidation"]).to_pandas()
        r["setup"] = r["setup"].astype("category")
        r["timing"] = r["timing"].astype("category")
        rows.append(r)
        members.append(pq.read_table(mpath, columns=["as_of", "instrument", "turnover20", "close_raw",
                                                     "baseline"]).to_pandas())
        files += [str(path.relative_to(REPO)), str(mpath.relative_to(REPO))]
    if not members:
        raise SystemExit("scan 결과 없음 — 먼저 scan")
    m = pd.concat(members, ignore_index=True).drop_duplicates(["as_of", "instrument"])
    r = pd.concat(rows, ignore_index=True).drop_duplicates(["as_of", "instrument", "setup", "timing"])
    return r, m, files


def population(m: pd.DataFrame, market: str) -> pd.DataFrame:
    common = m["instrument"].map(lambda i: bool(re.fullmatch(r"[0-9A-Z]{5}0", i)))
    keep = common & (m["close_raw"] >= MIN_PRICE[market]) & (m["turnover20"] >= MIN_TURNOVER[market])
    p = m[keep].copy()
    p["decided"] = ymd_of_d32(p["as_of"])
    return p[p["decided"] >= FIRST_DECISION[market]]


def precursor_hits(market: str, pop: pd.DataFrame) -> dict[str, pd.DataFrame]:
    """오늘 뷰에서 dd_h20/60·ma20r/60r (mover_features 정의 그대로) → 규칙 적중(모집단 안)."""
    ids = sorted(pop["instrument"].unique())
    p = afs.read_panel(market, ids, str(pd.Timestamp.today().date()))
    c, h, seg = p["close"], p["high"], p["seg"]

    def ok(n: int) -> pd.DataFrame:
        return seg.eq(seg.shift(n))

    def mean(x: pd.DataFrame, n: int) -> pd.DataFrame:
        return x.rolling(n, min_periods=int(n * 0.9)).mean().where(ok(n - 1))

    feat = {
        "dd_h20": (c / h.rolling(20, min_periods=18).max() - 1).where(ok(19)),
        "dd_h60": (c / h.rolling(60, min_periods=54).max() - 1).where(ok(59)),
        "ma20r": c / mean(c, 20) - 1,
        "ma60r": c / mean(c, 60) - 1,
    }
    keyed = pd.MultiIndex.from_frame(pop[["decided", "instrument"]])
    out = {}
    for name, conds in PRECURSORS.items():
        hit = None
        for col, op, thr in conds:
            x = feat[col]
            cond = (x <= thr) if op == "<=" else (x >= thr)
            hit = cond if hit is None else (hit & cond)
        stacked = hit.stack()
        df = stacked[stacked].reset_index()
        df.columns = ["session", "instrument", "hit"]
        df["decided"] = df["session"].dt.strftime("%Y%m%d").astype("int32")
        df = df[pd.MultiIndex.from_frame(df[["decided", "instrument"]]).isin(keyed)]
        out[name] = df[["decided", "instrument"]].reset_index(drop=True)
        log(f"  {name}: {len(out[name]):,} 종목-세션 적중(모집단 안)")
    return out


def cooldown(df: pd.DataFrame, index_of: dict[int, int]) -> pd.DataFrame:
    """마지막으로 남긴 후보로부터 COOLDOWN 세션 안 재신호를 버린다(종목별, 결정일 순)."""
    t_all = df["decided"].map(index_of)
    df = df[t_all.notna()].copy()
    df["t"] = t_all[t_all.notna()].astype(np.int64)
    df = df.sort_values(["instrument", "t"]).reset_index(drop=True)
    t = df["t"].to_numpy()
    inst = df["instrument"].to_numpy()
    keep = np.zeros(len(df), dtype=bool)
    last_inst, last_t = None, -(10**9)
    for i in range(len(df)):
        if inst[i] != last_inst:
            last_inst, last_t = inst[i], -(10**9)
        if t[i] - last_t < COOLDOWN:
            continue
        last_t = t[i]
        keep[i] = True
    return df[keep].drop(columns="t").sort_values(["decided", "instrument"]).reset_index(drop=True)


def anchor_rows(df: pd.DataFrame, anchors: tuple, source: str) -> list[dict]:
    out = []
    surge = df["surge_low"].to_numpy() if "surge_low" in df else np.full(len(df), np.nan)
    for inst, d, s in zip(df["instrument"], df["decided"], surge, strict=True):
        for tcode, trigger, window in TRIGGERS:
            for acode, rule, n in anchors:
                if acode == "A3":
                    if not np.isfinite(s):
                        continue
                    x = {"x_rule": "GIVEN", "x_given": float(s), "x_sessions": None}
                else:
                    x = {"x_rule": rule, "x_given": None, "x_sessions": n}
                variant = f"{tcode}{acode}"
                out.append({"candidate_id": f"{source}|{variant}|{inst}|{int(d)}", "instrument": inst,
                            "decided": int(d), "source": source, "variant": variant, "trigger": trigger,
                            "window": window, "entry_line": None, "x_from": None, "x_to": None,
                            "chase_bp": None, "fired": None, **x})
    return out


def control_rows(kept: pd.DataFrame, pool: dict[int, np.ndarray], name: str, anchors: tuple,
                 triggers: tuple) -> tuple[list[dict], int]:
    rng = np.random.Generator(np.random.PCG64([SEED, sum(map(ord, name))]))
    draws = []
    for d, k in kept.groupby("decided").size().sort_index().items():
        cand = pool.get(int(d))
        if cand is None or len(cand) == 0:
            continue
        pick = rng.choice(cand, size=min(int(k), len(cand)), replace=False)
        draws += [(int(d), str(i)) for i in sorted(pick)]
    source = f"R0_{name}"
    out = []
    for d, inst in draws:
        for tcode, trigger, window in triggers:
            for acode, rule, n in anchors:
                variant = f"{tcode}{acode}"
                out.append({"candidate_id": f"{source}|{variant}|{inst}|{d}", "instrument": inst, "decided": d,
                            "source": source, "variant": variant, "trigger": trigger, "window": window,
                            "entry_line": None, "x_rule": rule, "x_from": None, "x_to": None, "x_given": None,
                            "x_sessions": n, "chase_bp": None, "fired": None})
    return out, len(draws)


def build(market: str) -> None:
    r, m, files = load_scan(market)
    pop = population(m, market)
    sessions = sorted(pop["decided"].unique())
    index_of = {int(d): i for i, d in enumerate(sessions)}
    log(f"모집단 {len(pop):,} 종목-세션 · 결정일 {sessions[0]}~{sessions[-1]} ({len(sessions):,})")
    keyed = pd.MultiIndex.from_frame(pop[["decided", "instrument"]])
    r["decided"] = ymd_of_d32(r["as_of"])
    r = r[pd.MultiIndex.from_frame(r[["decided", "instrument"]]).isin(keyed)]
    pool = {int(d): g["instrument"].to_numpy() for d, g in pop.groupby("decided")}
    rows: list[dict] = []
    summary: dict = {"catalog": {}, "anchor_study": {}, "controls": {}}

    # 카탈로그: (셋업, 타이밍) 쌍마다 그 행 그대로
    for (setup, timing), g in r.groupby(["setup", "timing"], observed=True):
        if timing not in TIMING_TRIGGER:
            continue
        trigger, chase = TIMING_TRIGGER[str(timing)]
        pair = f"{setup}:{str(timing)[:2]}"
        kept = cooldown(g[["decided", "instrument", "entry", "invalidation", "fired"]], index_of)
        for inst, d, e, x, fired in zip(kept["instrument"], kept["decided"], kept["entry"], kept["invalidation"],
                                        kept["fired"], strict=True):
            rows.append({"candidate_id": f"{pair}|OWN|{inst}|{int(d)}", "instrument": inst, "decided": int(d),
                         "source": pair, "variant": "OWN", "trigger": trigger, "window": WINDOW,
                         "entry_line": float(e), "x_rule": "GIVEN", "x_from": None, "x_to": None,
                         "x_given": float(x), "x_sessions": None, "chase_bp": chase, "fired": bool(fired)})
        ctl, n_ctl = control_rows(kept, pool, pair, (ANCHORS[1],), (TRIGGERS[0],))
        rows += ctl
        summary["catalog"][pair] = {"raw": int(len(g)), "kept": int(len(kept)), "trigger": trigger,
                                    "chase_bp": chase}
        summary["controls"][f"R0_{pair}"] = n_ctl
        log(f"  {pair}: {len(g):,} → {len(kept):,} (대조 {n_ctl:,})")

    # 앵커 연구: BASE · C6 · P1 · P2
    study: dict[str, pd.DataFrame] = {"BASE": pop.loc[pop["baseline"], ["decided", "instrument"]]}
    c6 = r[r["setup"] == "C6_SURGE_PULLBACK"][["decided", "instrument", "invalidation"]]
    study["C6"] = c6.rename(columns={"invalidation": "surge_low"}).drop_duplicates(["decided", "instrument"])
    study.update(precursor_hits(market, pop))
    for name, df in study.items():
        kept = cooldown(df, index_of)
        anchors = ANCHORS + ((("A3", "GIVEN", None),) if name == "C6" else ())
        rows += anchor_rows(kept, anchors, name)
        ctl, n_ctl = control_rows(kept, pool, name, ANCHORS, TRIGGERS)
        rows += ctl
        summary["anchor_study"][name] = {"raw": int(len(df)), "kept": int(len(kept)),
                                         "variants": len(TRIGGERS) * len(anchors)}
        summary["controls"][f"R0_{name}"] = n_ctl
        log(f"  {name}: {len(df):,} → {len(kept):,} (대조 {n_ctl:,})")

    table = pa.Table.from_pylist(rows, schema=SCHEMA)
    target = OUT / f"candidates_{market}.parquet"
    pq.write_table(table, target, compression="zstd")
    head = subprocess.run(["git", "-C", str(REPO), "rev-parse", "HEAD"], capture_output=True, text=True,
                          check=False).stdout.strip()
    summary.update({
        "schema": "l2_candidates.v1", "market": market, "rows": table.num_rows, "seed": SEED,
        "cooldown": COOLDOWN, "catalog_window": WINDOW, "catalog_chase_bp": CATALOG_CHASE_BP,
        "population": {"min_turnover20": MIN_TURNOVER[market], "min_close_raw": MIN_PRICE[market],
                       "common": "[0-9A-Z]{5}0", "first_decision": FIRST_DECISION[market],
                       "member_sessions": len(sessions), "first": int(sessions[0]), "last": int(sessions[-1])},
        "inputs": {f: sha256(REPO / f) for f in files},
        "preregistration": PREREG, "repo_head": head,
        "output": str(target.relative_to(REPO)), "output_sha256": sha256(target),
    })
    (OUT / f"candidates_{market}.summary.json").write_text(json.dumps(summary, ensure_ascii=False, indent=1),
                                                         encoding="utf-8")
    log(f"후보 {table.num_rows:,}행 → {target} sha256 {summary['output_sha256'][:16]}")


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("command", choices=("scan", "build"))
    ap.add_argument("--market", default="KR", choices=("KR",))
    a = ap.parse_args()
    OUT.mkdir(parents=True, exist_ok=True)
    {"scan": scan, "build": build}[a.command](a.market)


if __name__ == "__main__":
    main()
