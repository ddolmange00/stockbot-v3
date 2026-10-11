"""E1 결과 표 — `stock-research l2-daily` 의 trades.parquet 들을 사전등록 지표·판정으로 집계한다(수익 계산 없음).

사전등록: docs/research/2026-10-11-discovery-sets-l2/PREREGISTRATION.md §6·§7. 이 스크립트는 그 문서를 구현할 뿐 바꾸지 않는다.
자본 순서 표의 생산 규칙: plan/impl/STR-31-setups.md §5.

    C:/stock/venv-dev/Scripts/python.exe scripts/research/l2_report.py data/research/l2-e1/run_M0C8 data/research/l2-e1/run_M0C0 ... \
        [--priority strategies/capital/setup_priority.v1.json]

* 실행 이름 = manifest 의 관리(fallback_breakeven)·상한(stop_width_cap_ppm) → M0/M1 · C8/C0.
* 구성 = (실행, source, variant). 대조 = 같은 실행의 `R0_<source>`(앵커 연구는 같은 variant, 카탈로그는 N1A2).
* R = 하네스의 r_net_bp / 10⁴. 주표본 = CLOSED + 표시가 있는 CENSORED. `DATA_ENDED`·`SERIES_CUT`(사전등록 v2.3) 은
  스트레스(남은 보유분 전액 손실) 값을 따로 낸다.
* 측정 정책(사전등록 v2.3, 감사 ce3cb708): 슬리피지 = manifest `slip_policy`(없으면 옛 `l2_slip.v1`, 실행 이름 뒤 S1).
  민감도 실행 — T4 터치 체결(`t4_fill` = touch, 뒤 T4T)·대조군 대체 X(`control_x_fallback` = N, 뒤 XF<N>) — 은 표에만 쓰고
  사전등록 구성 수·DSR·통과 판정·자본 순서 표에는 넣지 않는다. 그 값은 기준 실행의 구성 행 옆 열(`*_t4t`·`*_xf`)로도 붙고,
  기준 대조로 통과했지만 XF 대조로는 ② 를 못 넘는 구성은 `edge_fragile`.
* `R_taxdated`(사전등록 v2.3, 보고만): KR 매도 세금을 양도일(체결 + 2세션)의 그때 세율로 바꾼 R. 주 R 은 §5 그대로 KR-CASH-2026-01.
* 모호 진입은 기본(손절 먼저)과 `r_net_bp_alt` 의 범위를 같이 낸다.
* 기대값(STR-31 §5): 실행마다(= (cap_variant, pm) 한 그룹) 카탈로그 쌍의 DEV 거래 ≥ 100 이고 사다리 의존이 아닌 행만 MEASURED.
  τ² = DerSimonian–Laird, μ = 랜덤효과 정밀도 가중 평균, 수축 = μ + τ²/(τ² + SE²)(m − μ). 나머지 행 = μ(MEASURED 행이 없으면 0).
* `--priority` 를 주면 그 표(PREREGISTERED 행)에 측정 행을 덮어 report/setup_priority.v1.json 을 쓴다: 표의 (cap_variant, pm) 이
  실행의 (상한, 매니페스트 pm_axis) 와 같은 쌍만 RESEARCH_L2 가 된다. 순위 = 표 전체에서 값 내림차순, 동점은 prereg_rank.
* 산출물 = <첫 실행 폴더의 부모>/report/ 또는 --out (CSV·Markdown·JSON). 실행마다 Arrow 에서 쓰는 열·거래 행만 읽는다.
"""

from __future__ import annotations

import argparse
import json
import math
from pathlib import Path

import numpy as np
import pandas as pd
import pyarrow as pa
import pyarrow.compute as pc
import pyarrow.parquet as pq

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


SLIP_POLICY = "l2_slip.v2"  # 사전등록 v2.3: 단일가(시가·종가)·지정가 체결 0, 장중 시장성 체결 = 선언 5bp 그대로


def policy(manifest: dict) -> tuple[str, str, int | None]:
    """(슬리피지 정책, T4 체결 through/touch, 대조군 대체 X 세션 수) — 키가 없는 옛 실행 = v1·through·없음."""
    m = manifest["manage"]
    return m.get("slip_policy", "l2_slip.v1"), m.get("t4_fill", "through"), m.get("control_x_fallback")


def run_label(manifest: dict) -> str:
    """M0C8 처럼 — E2 (e) 변형이면 X0(X 종가 이탈 끔)·K<쿠션 ATR × 10>(패키지 0.5 가 아닐 때)을, 측정 정책이 사전등록 v2.3 과
    다르면 S1(옛 슬리피지)·T4T(T4 터치 체결)·XF<N>(대조군 대체 X)을, 사전등록 패키지가 아닌 패키지로 관리한 실행(재표지
    실행)은 뒤에 그 패키지를 붙인다."""
    mgmt, cap, package = labels(manifest)
    m = manifest["manage"]
    slip, t4, fallback = policy(manifest)
    variant = ("X0" if m.get("x_exit") is False else "") + (
        f"K{int(m['hard_stop_cushion_ppm']) // 100_000}" if m.get("hard_stop_cushion_ppm", 500_000) != 500_000 else "")
    measure = ("" if slip == SLIP_POLICY else "S1" if slip == "l2_slip.v1" else f"S[{slip}]") + (
        "T4T" if t4 == "touch" else "") + ("" if fallback is None else f"XF{int(fallback)}")
    return mgmt + cap + variant + measure + ("" if package == PREREGISTERED_PACKAGE else f"|{package}")


PROVENANCE: dict[str, dict] = {}


def base_label(manifest: dict) -> str:
    """민감도 실행의 기준 실행 이름 — T4 관통·대조 거절로 되돌린 같은 실행."""
    return run_label({**manifest, "manage": {**manifest["manage"], "t4_fill": "through", "control_x_fallback": None}})


# 실행마다 Arrow 에서 보고서가 쓰는 열과 거래 행만 읽는다 — 전체 행을 pandas 로 올리면 실행 하나가 최대 2.6 GiB(10-11 실측,
# E1′ 은 9실행). 거래 행 = CLOSED + 표시가 있는 CENSORED(§6 주표본) — 그 밖의 행은 깔때기 수와 마지막 결정일로만 쓰였다.
COLUMNS = ("decided", "source", "variant", "status", "reason", "r_net_bp", "r_net_bp_alt", "r_gross_bp", "ambiguous_entry",
           "sessions", "adds", "budget_1r", "fill", "qty", "exit_date", "events")
ID_COLUMNS = ("candidate_id", "instrument")  # e2_report 의 짝 키
FUNNEL: list[pd.DataFrame] = []  # (실행, source, variant, period, status, reason) 행 수 — 거르기 전
SCOPE_WARNINGS: list[str] = []
LAST_DECIDED: list[str] = []  # 실행마다 마지막 결정일 — 거르기 전(VAL 창 끝)


def session_calendar(dirs: list[Path]) -> np.ndarray:
    """KR 세션 달력 = 모든 실행의 결정일 ∪ 청산일(행이 수백만이라 세션을 다 덮는다) — 양도일(체결 + 2세션) 계산용."""
    days: set[str] = set()
    for d in dirs:
        names = pq.read_schema(d / "trades.parquet").names
        cols = [c for c in ("decided", "exit_date") if c in names]
        table = pq.read_table(d / "trades.parquet", columns=cols)
        for c in cols:
            days.update(str(v) for v in pc.unique(table[c]).to_pylist() if v)
    return np.array(sorted(days), dtype="datetime64[D]")


FUNNEL_KEYS = ["source", "variant", "period", "status", "reason"]
BATCH_ROWS = 262_144


def funnel_of(batch: pa.RecordBatch) -> pd.DataFrame:
    decided = batch.column("decided").cast(pa.string())
    period = pc.if_else(pc.less_equal(decided, str(DEV_END.date())), "DEV", "VAL")
    g = pa.table({"source": batch.column("source"), "variant": batch.column("variant"), "period": period,
                  "status": batch.column("status"), "reason": batch.column("reason")}).group_by(FUNNEL_KEYS).aggregate(
        [("status", "count")])
    return g.to_pandas().rename(columns={"status_count": "rows"})[[*FUNNEL_KEYS, "rows"]]


def lean_frame(table: pa.Table, label: str, calendar: np.ndarray, kr_flat: bool, ids: bool) -> pd.DataFrame:
    """거래 행 한 묶음 → R·R_alt·R_stress·R_taxdated 를 붙이고 체결 기록·금액 열을 뗀 프레임."""
    t = table.to_pandas()
    t["run"] = label
    t["R"] = t["r_net_bp"] / 1e4
    t["R_alt"] = t["r_net_bp_alt"].where(t["ambiguous_entry"], t["r_net_bp"]) / 1e4
    t["R_stress"] = t["R"]
    stressed = t["reason"].isin(STRESS_REASONS) & t["events"].notna()
    if stressed.any():
        t.loc[stressed, "R_stress"] = t[stressed].apply(stress_r, axis=1)
    t["R_taxdated"] = kr_tax_dated_r(t, calendar) if kr_flat else np.nan
    if ids and "candidate_id" in t:
        # e2_report (e) 의 짝 키 — 문자열 대신 64비트 해시(행마다 ~85 B 절약, 수백만 개 사이 충돌 확률 ~1e-7)
        t["candidate_key"] = pd.util.hash_array(t["candidate_id"].to_numpy(dtype=object))
    return t.drop(columns=[c for c in ("events", "fill", "qty", "budget_1r", "exit_date", "r_gross_bp", "r_net_bp_alt",
                                       "candidate_id") if c in t])


def read_traded(path: Path, columns: list[str], label: str, convert) -> pd.DataFrame:
    """배치마다 깔때기 수·마지막 결정일을 세고 거래 행만 `convert` 로 줄여 모은다 — 파일 전체도, 체결 기록 문자열 전체도 한꺼번에
    올리지 않는다."""
    frames, funnels, last, schema = [], [], "", None
    for batch in pq.ParquetFile(path).iter_batches(batch_size=BATCH_ROWS, columns=columns):
        schema = batch.schema
        funnels.append(funnel_of(batch))
        last = max(last, str(pc.max(batch.column("decided").cast(pa.string())).as_py() or ""))
        status = batch.column("status")
        kept = batch.filter(pc.or_(pc.equal(status, "CLOSED"),
                                   pc.and_(pc.equal(status, "CENSORED"), pc.is_valid(batch.column("r_net_bp")))))
        if kept.num_rows:
            frames.append(convert(pa.Table.from_batches([kept])))
    f = pd.concat(funnels, ignore_index=True).groupby(FUNNEL_KEYS, as_index=False, dropna=False)["rows"].sum()
    f.insert(0, "run", label)
    FUNNEL.append(f)
    LAST_DECIDED.append(last)
    if not frames:
        schema = schema or pq.read_schema(path)
        return convert(schema.empty_table())
    return frames[0] if len(frames) == 1 else pd.concat(frames, ignore_index=True)


def load(dirs: list[Path], ids: bool = False, calendar: np.ndarray | None = None) -> pd.DataFrame:
    """실행들의 거래 행(+ R 열들). `calendar` = 양도일 계산용 세션 달력(없으면 이 실행들에서). 큰 묶음은 한 번에 하나씩 부른다."""
    frames = []
    seen: dict[str, Path] = {}
    calendar = session_calendar(dirs) if calendar is None else calendar
    for d in dirs:
        manifest = json.loads((d / "manifest.json").read_text(encoding="utf-8"))
        label = run_label(manifest)
        if label in seen:
            raise SystemExit(f"{d} and {seen[label]} are the same run {label} — pass one")
        seen[label] = d
        if policy(manifest)[1] == "touch" and policy(manifest)[2] is not None:
            raise SystemExit(f"{d}: one sensitivity per run (T4 touch and control fallback together)")
        PROVENANCE[label] = {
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
            # 측정 정책(사전등록 v2.3). 민감도 실행(T4 터치·대조군 대체 X)은 표에만 — 구성 수·DSR·통과·자본 순서 표 밖.
            "slip_policy": policy(manifest)[0], "t4_fill": policy(manifest)[1],
            "control_x_fallback": policy(manifest)[2],
            "sensitivity": policy(manifest)[1] == "touch" or policy(manifest)[2] is not None,
            "base_run": base_label(manifest),
            "market": manifest["request"].get("market"), "fee_schedule": manifest["manage"].get("fee_schedule"),
        }
        prov = PROVENANCE[label]
        kr_flat = prov["market"] == "KR" and prov["fee_schedule"] == KR_FLAT[0]
        names = pq.read_schema(d / "trades.parquet").names
        wanted = [c for c in (*COLUMNS, *(ID_COLUMNS if ids else ())) if c in names]
        frames.append(read_traded(d / "trades.parquet", wanted, label,
                                  lambda table, label=label, kr_flat=kr_flat: lean_frame(table, label, calendar, kr_flat,
                                                                                          ids)))
        pa.default_memory_pool().release_unused()
    t = frames[0] if len(frames) == 1 else pd.concat(frames, ignore_index=True)
    del frames
    t["decided"] = pd.to_datetime(t["decided"])
    # 공유 문자열 두 개를 가리키는 object 열(행마다 새 str 을 만들지 않는다).
    t["period"] = np.array(["DEV", "VAL"], dtype=object)[(t["decided"] > DEV_END).to_numpy().astype(np.intp)]
    t["month"] = (t["decided"].dt.year * 100 + t["decided"].dt.month).astype("int32")  # 결정월 YYYYMM(클러스터 키)
    t["year"] = t["decided"].dt.year
    t["control"] = t["source"].str.startswith("R0_")
    return t


# 사전등록 v2.3(감사 ② ⑤): KR 매도 세금 = 증권거래세 + 코스피의 농어촌특별세 0.15 % — 두 시장 합계가 모든 구간에서 같아 시장 구분이
# 필요 없다. 양도(결제 = 체결 + 2세션)일 기준. 출처(docs/research/2026-10-11-discovery-sets-l2/PREREGISTRATION.md §10):
# 2019-06-03 양도분(5/30 체결) 코스피 0.15→0.10 %·코스닥 0.30→0.25 % · 2021-01-01 0.08 %·0.23 % · 2023/2024/2025-01-01
# 0.05/0.03/0 %·0.20/0.18/0.15 %(2022-12-30 시행령) · 2026-01-01 0.05 %·0.20 %.
KR_SELL_TAX_BEFORE = 0.0030  # 2019-06-02 양도분까지
KR_SELL_TAX = (("2019-06-03", 0.0025), ("2021-01-01", 0.0023), ("2023-01-01", 0.0020), ("2024-01-01", 0.0018),
               ("2025-01-01", 0.0015), ("2026-01-01", 0.0020))
KR_FLAT = ("KR-CASH-2026-01", 0.0020)  # 하네스 주 비용(§5)과 그 세율
SETTLEMENT_SESSIONS = 2


def tax_by_trade_day(calendar: np.ndarray) -> dict[str, float]:
    """체결일 → 그 양도일(체결 + 2세션, 달력 끝 너머는 영업일 +2)의 매도 세율."""
    starts = np.array([d for d, _ in KR_SELL_TAX], dtype="datetime64[D]")
    rates = np.array([KR_SELL_TAX_BEFORE] + [r for _, r in KR_SELL_TAX])
    i = np.arange(len(calendar)) + SETTLEMENT_SESSIONS
    settle = np.where(i < len(calendar), calendar[np.minimum(i, len(calendar) - 1)],
                      np.busday_offset(calendar, SETTLEMENT_SESSIONS, roll="forward"))
    return dict(zip(calendar.astype(str).tolist(), rates[np.searchsorted(starts, settle, side="right")].tolist(),
                    strict=True))


def kr_tax_dated_r(t: pd.DataFrame, calendar: np.ndarray) -> pd.Series:
    """한 KR·KR-CASH-2026-01 실행의 거래 행: 매도마다(청산 체결, CENSORED 의 표시가 매도) 세금을 양도일 세율로 바꾼 R.

    표시가 매도 금액 = r_gross_bp × 1R + 매수 금액 − 청산 금액(1bp 반올림 오차 ≤ 1R 의 0.0001 × 세율 차). 체결 기록을 한 번만
    읽으며(목록을 쌓지 않는다) 행마다 차이를 바로 더한다. 열이 없는 옛 파일 = NaN."""
    if not {"events", "r_gross_bp", "exit_date", "fill", "qty", "budget_1r"} <= set(t.columns):
        return pd.Series(np.nan, index=t.index)
    rate = tax_by_trade_day(calendar)

    def rate_of(day: str) -> float:
        if day in rate:
            return rate[day]
        return tax_by_trade_day(np.array([day], dtype="datetime64[D]"))[day]  # 달력 밖(없어야 한다)

    delta = np.zeros(len(t))
    for k, (ev_text, fill, qty, budget, gross, status, last) in enumerate(zip(
            t["events"], t["fill"].astype(float), t["qty"].astype(float), t["budget_1r"].astype(float),
            t["r_gross_bp"].astype(float), t["status"], t["exit_date"], strict=True)):
        if not isinstance(ev_text, str):
            continue
        ev = json.loads(ev_text)
        cost = fill * qty + sum(float(a["price"]) * a["qty"] for a in ev["adds"])
        sold, change = 0.0, 0.0
        for x in ev["exits"]:
            amount = float(x["price"]) * x["qty"]
            sold += amount
            change += (KR_FLAT[1] - rate_of(x["date"])) * amount
        if status == "CENSORED" and isinstance(last, str):
            mark = gross / 1e4 * budget + cost - sold
            if mark > 0:
                change += (KR_FLAT[1] - rate_of(last)) * mark
        delta[k] = change / budget
    out = t["R"] + delta
    return out.where(t["events"].notna() & t["R"].notna())


STRESS_REASONS = ("DATA_ENDED", "SERIES_CUT")  # SERIES_CUT = 사전등록 v2.3(감사 ② ④)


def stress_r(row: pd.Series) -> float:
    """`DATA_ENDED`·`SERIES_CUT`: 남은 보유분을 0 에 판 값(전액 손실) — 체결 기록에서 다시 센다."""
    if row["reason"] not in STRESS_REASONS or not isinstance(row["events"], str):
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
        "series_cut_share": float((x["reason"] == "SERIES_CUT").mean()),
        "mean_R_taxdated": float(x["R_taxdated"].mean()) if "R_taxdated" in x else math.nan,
        "t_taxdated": cluster_t(x["R_taxdated"].to_numpy(), x["month"].to_numpy())[1]
        if "R_taxdated" in x and x["R_taxdated"].notna().all() else math.nan,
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
                      and PROVENANCE[run]["manage"].get("adds") is True  # KR 의 V4 구조 불타기 그대로
                      and not PROVENANCE[run]["sensitivity"])  # 사전등록 체결 규칙(T4 관통·대조 거절)만
    exp = exp[exp["run"].isin(eligible)]
    group_mu: dict[tuple[str, str], float] = {}
    for run, rows in exp.groupby("run"):
        group = (rows["cap_variant"].iloc[0], PROVENANCE[run]["pm_axis"])
        if group in group_mu:
            raise SystemExit(f"two eligible runs measure the same (cap_variant, pm) {group}: {sorted(exp['run'].unique())} "
                             f"— e.g. an old l2_slip.v1 run (label S1) beside its v2 rerun; pass one")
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
                "harness": {"generator": prov["generator"], "fill_rule": prov["fill_rule"], "pm_rule": prov["pm_rule"],
                            "slip_policy": prov["slip_policy"]},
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
    parser.add_argument("--out", type=Path, help="보고서 폴더(기본 = 첫 실행 폴더의 부모/report)")
    args = parser.parse_args()
    dirs: list[Path] = args.runs
    out_dir = args.out or dirs[0].parent / "report"
    out_dir.mkdir(parents=True, exist_ok=True)
    # 실행을 하나씩(전체 후보 실행 하나가 거래 행 200만 — 한 프레임에 모으지 않는다), 이름 순으로(예전 groupby 순서 =
    # 부트스트랩 난수 순서). 이름 중복은 여기서 막는다.
    named: dict[str, Path] = {}
    for d in dirs:
        label = run_label(json.loads((d / "manifest.json").read_text(encoding="utf-8")))
        if label in named:
            raise SystemExit(f"{d} and {named[label]} are the same run {label} — pass one")
        named[label] = d
    calendar = session_calendar(dirs)
    rng = np.random.default_rng(SEED)
    rows = []
    monthly: dict[str, pd.Series] = {}
    for run in sorted(named):
        traded = load([named[run]], calendar=calendar)  # 거래 행만, R_stress·R_taxdated 포함
        # 사전등록 §4: 카탈로그는 M0 × 상한 2 만 시험 수 N 에 든다 — M1 실행의 카탈로그 행(과 그 대조)은 구성이 아니다.
        catalog_row = traded["source"].str.removeprefix("R0_").str.contains(":", regex=False)
        traded = traded[~(catalog_row & traded["run"].str.startswith("M1"))]
        for (_, source, variant), g in traded[~traded["control"]].groupby(["run", "source", "variant"]):
            catalog = ":" in source
            ctl_variant = CATALOG_CONTROL_VARIANT if catalog else variant
            ctl = traded[(traded["source"] == f"R0_{source}") & (traded["variant"] == ctl_variant)]
            key = f"{run}|{source}|{variant}"
            for period in ("DEV", "VAL"):
                x = g[g["period"] == period]
                row = {"run": run, "source": source, "variant": variant, "period": period, **summarize(x)}
                row.update(paired(x, ctl[ctl["period"] == period], rng))
                rows.append(row)
                if period == "DEV" and not (PROVENANCE[run]["relabel"] or PROVENANCE[run]["sensitivity"]):
                    monthly[key] = x.groupby("month")["R"].sum()
        del traded
    funnel = pd.concat(FUNNEL, ignore_index=True)
    funnel.to_csv(out_dir / "funnel.csv", index=False)
    table = pd.DataFrame(rows)
    table["preregistered"] = [not (PROVENANCE[run]["relabel"] or PROVENANCE[run]["sensitivity"])
                              for run in table["run"]]
    deflated = dsr(monthly)
    table["dsr"] = [deflated.get(f"{r.run}|{r.source}|{r.variant}", math.nan) if r.period == "DEV" else math.nan
                    for r in table.itertuples()]
    dev = (table["period"] == "DEV") & table["preregistered"]
    table["pass_dev"] = dev & (table["mean_R"] > 0) & (table["t_month"] >= PASS_T) \
        & (table["edge_R"] >= PASS_EDGE_R) & (table["edge_t"] >= PASS_T) & (table["years_pos"] >= PASS_YEARS) \
        & (table["top10_share"] < PASS_TOP10) & (table["n"] >= PASS_MIN_N) \
        & (table["mean_R_stress"] > 0) & (table["t_stress"] >= PASS_T)
    # 사전등록 v2.3: 민감도 실행의 값을 기준 실행의 같은 (source, variant, period) 행 옆에 — 판정은 기준 실행으로.
    for run, prov in PROVENANCE.items():
        if not prov["sensitivity"] or not (table["run"] == prov["base_run"]).any():
            continue
        tag = "xf" if prov["control_x_fallback"] is not None else "t4t"
        mine = table[table["run"] == run].set_index(["source", "variant", "period"])
        base = table["run"] == prov["base_run"]
        keys = pd.MultiIndex.from_frame(table.loc[base, ["source", "variant", "period"]])
        for col in ("mean_R", "edge_R", "edge_t"):
            table.loc[base, f"{col}_{tag}"] = mine[col].reindex(keys).to_numpy()
        if tag == "xf":  # 대체는 대조 행에만 — 셋업 행(구성의 mean_R)은 기준 실행과 같아야 한다
            moved = (table.loc[base, "mean_R_xf"] - table.loc[base, "mean_R"]).abs() > 1e-12
            if moved.any():
                SCOPE_WARNINGS.append(f"{run}: setup rows differ from {prov['base_run']} in "
                                      f"{sorted(table.loc[base & moved.reindex(table.index, fill_value=False), 'source'].unique())}")
    if "edge_R_xf" in table:
        # XF 실행이 없는 기준 행(M1 등)은 판정하지 않는다(NaN 비교가 거짓이라 그대로 두면 통과 행이 전부 fragile 이 된다).
        table["edge_fragile"] = table["pass_dev"] & table["edge_R_xf"].notna() & ~(
            (table["edge_R_xf"] >= PASS_EDGE_R) & (table["edge_t_xf"] >= PASS_T))
    table.to_csv(out_dir / "configs.csv", index=False)
    current = json.loads(args.priority.read_text(encoding="utf-8")) if args.priority else None
    ladder = ({(r["setup"], r["timing"]) for r in current["rows"] if r["ladder_dependent"]} if current else set())
    exp = expectancy(table, ladder)
    exp.to_csv(out_dir / "expectancy.csv", index=False)
    if current:
        last = max(LAST_DECIDED)[:10]
        val_end = last if last > str(DEV_END.date()) else None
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
    for warning in SCOPE_WARNINGS:
        print("WARNING", warning)
        lines += [f"**경고(대체 X 범위)**: {warning}", ""]
    sensitivity = sorted(run for run, prov in PROVENANCE.items() if prov["sensitivity"])
    if sensitivity:
        lines += [f"민감도 실행 {sensitivity}(사전등록 v2.3 §10): T4T = T4 지정가를 저가 터치에도 체결(주는 관통만), XF<N> = 카탈로그 "
                  "대조(R0_<셋업>:<타이밍>)의 체결가가 (H, X] 이면 결정일까지 N 세션 최저가로 X 를 다시 잡아 포함(주는 거절) — 표에만 쓰고 "
                  "구성 수·DSR·통과·자본 순서 표에는 넣지 않는다. XF 의 셋업 행은 기준 실행과 같고(대조 행만 다름) 차이는 edge_R 에 나며, "
                  "기준으로 통과했지만 XF 대조로 ② 를 못 넘는 구성은 edge_fragile.", ""]
    slips = sorted({prov["slip_policy"] for prov in PROVENANCE.values()})
    lines += [f"슬리피지 정책 {slips} (사전등록 v2.3 = {SLIP_POLICY}; S1 = 옛 l2_slip.v1).", ""]
    cols = ["run", "source", "variant", "period", "n", "mean_R", "t_month", "median_R", "win", "payoff",
            "top10_share", "years_pos", "edge_R", "edge_t", "dsr", "pass_dev"]
    cols += [c for c in ("mean_R_taxdated", "edge_R_xf", "edge_fragile", "mean_R_t4t", "edge_R_t4t") if c in table]
    show = table.sort_values(["period", "mean_R"], ascending=[True, False])[cols]
    lines.append(show.to_markdown(index=False, floatfmt=".3f"))
    (out_dir / "configs.md").write_text("\n".join(lines), encoding="utf-8")
    print(f"configs {n_configs} | pass {int(table['pass_dev'].sum())} | expectancy rows {len(exp)} -> {out_dir}")


if __name__ == "__main__":
    main()
