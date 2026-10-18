"""T1.1 잡주 하드 거르개의 선정력 측정 — 무작위 대비 (`plan/impl/FLOW-1018.md` §1-1 '측정', FINAL-FORM T1.1).

    C:\\stock\\venv-dev\\Scripts\\python.exe scripts\\research\\junk_selection.py report [--panel P] [--events E] [--out O]

S1 하네스(`s1_selection.py`)의 사건표를 그대로 쓴다 — 새 하네스가 아니다:
* 사건 = S1 `events_KR.parquet` 의 PAIR 행(카탈로그 쌍의 발화)과 R0V 행(같은 결정일 · 같은 ATR% 10분위 칸에서 모집단 무작위
  추출 — `s1_selection.draw_r0v`). 결과 열 = S1 의 첫 도달 결과(B10 · BATR · B5 · B20, 붕괴 K20), 점수 = S1 `_score`(UP +1 · DOWN −1 ·
  NONE 0, 스트레스 = ENDED −1).
* J 판정 = `--panel` (instrument, session YYYYMMDD, rule, j1..j8 = 1 성립 · 0 아님 · 결측 = 판정 불가) — `stock-analysis screen-inputs`
  의 `scrin_junk` 를 사건 날짜마다 as-of 로 재생해 모은 패널. 사건마다 결정일 이하의 가장 늦은 세션 행(PIT — 결정일 뒤 판정은 읽지
  않음)을 붙인다. 행이 없거나 여덟 규칙 모두 판정 불가 = UNJUDGED(비교에서 빠지고 수만 센다 — 통과로도 탈락으로도 세지 않음).

측정(사전 고정 — 결과를 보고 바꾸지 않는다):
1. **무작위 모집단 안 대조**(선정력의 정의): R0V 행에서 같은 (결정일, ATR 분위) 칸마다 통과 평균 D − 잡주 평균 D, 결정월 클러스터 t
   (`l2.cluster_t`). 양(+)이면 거르개가 빼는 종목이 같은 날 같은 변동성의 무작위 종목보다 나쁘다 = 거르개가 고른다.
2. **쌍별 개선**: 쌍마다 (통과 PAIR 행 vs R0V 의 결정일 짝 edge) − (전체 PAIR 행 vs R0V edge) — 거르개를 얹었을 때 쌍의 무작위 대비
   edge 가 오르는가. DEV(≤ 2024-09-30) · VAL(2024-10-01 ~) 따로.
3. **규칙별**: 규칙마다 1 과 같은 대조(그 규칙 성립 vs 통과).
4. **덮음**: 연도별 통과 · 잡주 · 판정 불가 비율.

**표본 안(in-sample) 보고**(G2 전략 감사 L8, 리드 10-18): J 문턱(J1 매출 +20 % 면제 · J3 3건/+30 % · J6 2건 · J7 −54.3 % ·
J8 가격)은 이 사건표가 덮는 기간(2021~2026)과 분리된 표본으로 고정·검증된 적이 없어 DEV·VAL 둘 다 표본 안으로 본다 — 이 보고는
효과 크기이지 선정력의 독립 증거가 아니다. 표본 밖 확인 = 문턱 고정 뒤의 Shadow 전방 기록. 보고 파일의 `sample` 칸이 같은 말을 한다.

입력이 없으면 쓰지 않고 끝낸다(종료 2) — 어떤 패널이 없는지 이름을 댄다. `data/` 원본은 읽기만 하고, 산출은 `--out` 아래에만 쓴다.
"""
from __future__ import annotations

import argparse
import importlib.util
import json
import math
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[1]
EVENTS = REPO / "data" / "research" / "s1-selection" / "events_KR.parquet"
PANEL = REPO / "data" / "research" / "junk-panel" / "junk_KR.parquet"
OUT = REPO / "data" / "research" / "junk-selection"
RULES = tuple(f"j{n}" for n in range(1, 9))
# stock_analysis::junk::JUNK_RULE_CODE — 다른 판의 판정은 섞지 않는다.
JUNK_RULE_CODE = 2_026_101_801
OUTCOMES = ("B10", "BATR", "B5", "B20", "K20")
MIN_CELLS = 20
# G2 전략 감사 L8 (리드 10-18): 보고마다 같은 말.
SAMPLE_NOTE = (
    "IN_SAMPLE: J 문턱은 이 사건표 기간과 분리된 표본으로 고정·검증된 적 없음 — DEV·VAL 모두 표본 안, 효과 크기 보고이지 선정력의 독립 증거가 아님. "
    "표본 밖 확인 = 문턱 고정 뒤 Shadow 전방 기록"
)


def missing_input(events: Path, panel: Path) -> str | None:
    """없는 입력의 이름과 만드는 길 — 둘 다 있으면 None."""
    if not panel.exists():
        return (
            f"J 판정 패널 없음: {panel}\n"
            "  필요: 사건 날짜별 scrin_junk 판정 이력 (instrument, session, rule, j1..j8).\n"
            "  만드는 길: stock-analysis screen-inputs 를 사건 결정일마다 as-of 로 재생해 scrin_junk 행을 패널로 모은다(T4 생산 —\n"
            "  scrin_junk 는 10-18 생산기 병합 뒤 아직 실행 이력이 없고, 원천 dart_filings.v1 · sec_facts.v1 · 8-K 백필도 활성화 전).\n"
            "  측정 미실행."
        )
    if not events.exists():
        return (
            f"S1 사건표 없음: {events}\n"
            "  만드는 길: scripts/research/s1_selection.py build (사전등록 2026-10-12-selection-audit v1.1). 측정 미실행."
        )
    return None


def _s1():
    """S1 하네스 모듈(점수 · 짝 edge · 기간 경계를 그대로 쓴다)."""
    spec = importlib.util.spec_from_file_location("s1_selection", HERE / "s1_selection.py")
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


def attach(ev, panel, pd):
    """사건마다 결정일 이하의 가장 늦은 패널 행(PIT)의 J 판정과 상태(PASS · JUNK · UNJUDGED)."""
    panel = panel[panel["rule"] == JUNK_RULE_CODE].copy()
    panel["session"] = panel["session"].astype("int64")
    panel["instrument"] = panel["instrument"].astype(str)
    ev = ev.copy()
    ev["instrument"] = ev["instrument"].astype(str)
    ev["decided"] = ev["decided"].astype("int64")
    ev = ev.sort_values("decided")
    panel = panel.sort_values("session")
    merged = pd.merge_asof(ev, panel[["instrument", "session", *RULES]], left_on="decided", right_on="session",
                           by="instrument", direction="backward")
    flags = merged[list(RULES)]
    judged = flags.notna().sum(axis=1)
    holds = (flags == 1).any(axis=1)
    merged["junk_state"] = "PASS"
    merged.loc[holds, "junk_state"] = "JUNK"
    merged.loc[~holds & (judged == 0), "junk_state"] = "UNJUDGED"
    return merged


def cell_contrast(rows, col, s1, mask_bad, mask_good):
    """같은 (결정일, ATR 분위) 칸마다 통과 평균 D − 나쁜 쪽 평균 D, 결정월 클러스터 t."""
    import numpy as np
    import pandas as pd

    scored = rows.assign(s=s1._score(rows[col], True)).dropna(subset=["s"])
    good = scored[mask_good(scored)].groupby(["decided", "dec"])["s"].mean()
    bad = scored[mask_bad(scored)].groupby(["decided", "dec"])["s"].mean()
    j = pd.concat([good, bad], axis=1, keys=["g", "b"]).dropna()
    if len(j) < MIN_CELLS:
        return {"cells": len(j)}
    d = (j["g"] - j["b"]).to_numpy()
    days = pd.Series(j.index.get_level_values(0).to_numpy())
    mean, t, g = s1.l2.cluster_t(d, s1._month(days))
    return {"edge_pass_minus_junk": float(mean), "t": float(t), "months": int(g), "cells": len(j),
            "n_pass": int(mask_good(scored).sum()), "n_bad": int(mask_bad(scored).sum()),
            "finite": bool(np.isfinite(mean))}


def report(events: Path, panel_path: Path, out: Path) -> int:
    why = missing_input(events, panel_path)
    if why:
        print(why, file=sys.stderr)
        return 2
    import pandas as pd
    import pyarrow.parquet as pq

    s1 = _s1()
    ev = pq.read_table(events).to_pandas()
    for c_ in s1.RESULT_COLS:
        if c_ in ev:
            ev[c_] = ev[c_].astype(object)
    ev = attach(ev, pq.read_table(panel_path).to_pandas(), pd)
    ctrl = ev[ev["kind"] == "R0V"]
    pairs = ev[ev["kind"] == "PAIR"]
    result: dict = {
        "rule": JUNK_RULE_CODE,
        "events": str(events),
        "panel": str(panel_path),
        # G2 전략 감사 L8: 문턱이 이 기간과 분리된 표본으로 검증된 적 없음 — DEV·VAL 모두 표본 안.
        "sample": SAMPLE_NOTE,
    }
    # 4. 덮음
    cover = ev.assign(year=ev["decided"] // 10000).groupby(["year", "junk_state"]).size().unstack(fill_value=0)
    result["coverage"] = {int(y): {k: int(v) for k, v in row.items()} for y, row in cover.iterrows()}
    # 1. 무작위 모집단 안 대조
    for name, sub in (("dev", ctrl[ctrl["decided"] <= s1.DEV_END]), ("val", ctrl[ctrl["decided"] >= s1.VAL_FROM])):
        for col in OUTCOMES:
            if col in sub:
                result[f"{name}_{col}_r0v_pass_vs_junk"] = cell_contrast(
                    sub, col, s1, lambda r: r["junk_state"] == "JUNK", lambda r: r["junk_state"] == "PASS")
    # 3. 규칙별(DEV, B10)
    dev_ctrl = ctrl[ctrl["decided"] <= s1.DEV_END]
    for rule in RULES:
        result[f"dev_B10_{rule}"] = cell_contrast(
            dev_ctrl, "B10", s1, lambda r, rule=rule: r[rule] == 1, lambda r: r["junk_state"] == "PASS")
    # 2. 쌍별 개선
    per_pair = []
    for pair in sorted(pairs["pair"].dropna().unique()):
        row = {"pair": str(pair)}
        for name, lo, hi in (("dev", -math.inf, s1.DEV_END), ("val", s1.VAL_FROM, math.inf)):
            p = pairs[(pairs["pair"] == pair) & (pairs["decided"] >= lo) & (pairs["decided"] <= hi)]
            cv = ctrl[(ctrl["pair"] == pair) & (ctrl["decided"] >= lo) & (ctrl["decided"] <= hi)]
            whole = s1.paired_edge(p, cv, "B10", True)
            kept = s1.paired_edge(p[p["junk_state"] == "PASS"], cv, "B10", True)
            row[f"{name}_edge_all"] = whole
            row[f"{name}_edge_pass"] = kept
            if "edge" in whole and "edge" in kept:
                row[f"{name}_lift"] = kept["edge"] - whole["edge"]
            row[f"{name}_removed"] = int((p["junk_state"] == "JUNK").sum())
        per_pair.append(row)
    result["pairs"] = per_pair
    out.mkdir(parents=True, exist_ok=True)
    target = out / "junk_selection_KR.json"
    target.write_text(json.dumps(result, indent=1, ensure_ascii=False, default=str), encoding="utf-8")
    print(f"report → {target}")
    print(SAMPLE_NOTE)
    return 0


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    sub = ap.add_subparsers(dest="cmd", required=True)
    rp = sub.add_parser("report")
    rp.add_argument("--events", type=Path, default=EVENTS)
    rp.add_argument("--panel", type=Path, default=PANEL)
    rp.add_argument("--out", type=Path, default=OUT)
    args = ap.parse_args()
    return report(args.events, args.panel, args.out)


if __name__ == "__main__":
    sys.exit(main())
