"""Regenerate ``wait_better_parity.json`` — the EB-3 WaitBetter verdicts, scalers and family
policies that ``stock_strategy::wait_better`` must reproduce.

Run from the repository root with the project interpreter:

    .venv/Scripts/python.exe rust/stock-strategy/tests/fixtures/gen_wait_better_parity.py

Every value comes from calling the real Python functions of stockbot/entry/wait_better.py
(``evaluate_wait_better``, ``policy_for_family``, ``score_rvol_decay``, ``score_level_gap``,
``score_atr_ext``, ``score_time_min`` and the ``WaitBetterPolicy`` validation); nothing is
re-implemented here. Floats are recorded as ``repr`` text so the Rust side compares bit for bit.
Deterministic: re-running on an unchanged ``stockbot/`` rewrites the same bytes.
"""
from __future__ import annotations

import json
import math
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[3]
sys.path.insert(0, str(REPO))

from stockbot.entry import wait_better as wb  # noqa: E402

OUT = HERE / "wait_better_parity.json"

FAMILIES = ["FIXED_SUPPORT", "RETEST", "OPEN_UPSIDE", "ORB", "RECLAIM", "IMMEDIATE_SCALP",
            "EVENT", "DEFAULT_CONSERVATIVE", "UNKNOWN_FAMILY", "", None]

NAN = {"$float": "nan"}
INF = {"$float": "inf"}

FEATURE_SETS = [
    None,
    {},
    {"WB-LEVEL-GAP": 1.0, "WB-RVOL-DECAY": 1.0, "WB-TIME-MIN": 1.0, "WB-RETEST-TOUCH": 1.0,
     "WB-HOLD-N": 1.0, "WB-ATR-EXT": 1.0, "WB-SPREAD": 1.0},
    {"WB-LEVEL-GAP": 0.3, "WB-RVOL-DECAY": 0.2, "WB-TIME-MIN": 0.1},
    {"WB-LEVEL-GAP": 0.7, "WB-RVOL-DECAY": None, "WB-TIME-MIN": True},
    {"WB-LEVEL-GAP": 1.7, "WB-RVOL-DECAY": -0.4, "WB-HOLD-N": "0.9"},
    {"WB-LEVEL-GAP": NAN, "WB-RVOL-DECAY": INF, "WB-RETEST-TOUCH": 0.45},
    {"WB-RETEST-TOUCH": 0.5, "WB-HOLD-N": 0.5, "WB-LEVEL-GAP": 0.5},
    {"WB-RVOL-DECAY": 0.35 / 0.55, "WB-ATR-EXT": 0.0},
    {"WB-TIME-MIN": 0.5},
    {"WB-TIME-MIN": 0.49999999999999994},
    {"WB-LEVEL-GAP": 0.1, "WB-HOLD-N": 0.2, "WB-RETEST-TOUCH": 0.3, "WB-RVOL-DECAY": 0.6,
     "WB-ATR-EXT": 0.3},
    {"WB-LEVEL-GAP": 3},
]


def decode(value):
    if isinstance(value, dict) and set(value) == {"$float"}:
        return float(value["$float"])
    return value


def features(raw):
    if raw is None:
        return None
    return {k: decode(v) for k, v in raw.items()}


def r(value):
    return None if value is None else repr(value)


def policy_doc(policy):
    return {"family": policy.family, "signal_ids": list(policy.signal_ids),
            "weights": [repr(w) for w in policy.weights], "thr": repr(policy.thr),
            "enabled": policy.enabled}


def main() -> int:
    policies = {str(f): policy_doc(wb.policy_for_family(f)) for f in FAMILIES}
    evaluations = []
    for family in FAMILIES:
        policy = wb.policy_for_family(family)
        for raw in FEATURE_SETS:
            res = wb.evaluate_wait_better(features(raw), policy)
            evaluations.append({
                "family": family, "features": raw,
                "score": repr(res.score), "wait_better": res.wait_better,
                "loose_fill": res.loose_fill, "thr": repr(res.thr), "family_out": res.family,
                "contributions": [[sid, repr(s), repr(c)] for sid, s, c in res.contributions],
            })
    grid = [None, -1.0, 0.0, 0.5, 0.7, 0.95, 1.0, 1.3, 2.0, 1e-9, math.nan, math.inf]
    rvol = []
    for now in grid:
        for peak in grid:
            for k in (0.7, 0.5, 1.0):
                rvol.append([r(now), r(peak), repr(k), r(wb.score_rvol_decay(now, peak, k=k))])
    gaps = []
    for mark in (None, 0.0, 99.0, 99.7, 99.71, 100.0, 100.3, 100.6, 101.0, 130.0, math.nan):
        for level in (None, 0.0, 100.0, -5.0, math.inf):
            for eps in (0.003, 0.01):
                gaps.append([r(mark), r(level), repr(eps),
                             r(wb.score_level_gap(mark, level, eps_frac=eps))])
    atr = []
    for mark in (None, 100.0, 100.5, 101.0, 99.0, 102.0, math.nan):
        for level in (None, 100.0):
            for a in (None, 0.0, 1.0, 2.0, -1.0):
                for thr in (1.0, 0.5):
                    atr.append([r(mark), r(level), r(a), repr(thr),
                                r(wb.score_atr_ext(mark, level, a, thr_atr=thr))])
    times = []
    for t in (None, -1.0, 0.0, 10.0, 30.0, 30.000001, 45.0, 59.999, 60.0, 61.0, 1e9, math.nan,
              math.inf):
        for t0 in (30.0, 15.5):
            times.append([r(t), repr(t0), r(wb.score_time_min(t, t0_sec=t0))])
    scaler_errors = []
    for name, call in (
        ("rvol_k_zero", lambda: wb.score_rvol_decay(0.5, 1.0, k=0.0)),
        ("rvol_k_high", lambda: wb.score_rvol_decay(0.5, 1.0, k=1.5)),
        ("gap_eps_zero", lambda: wb.score_level_gap(100.0, 100.0, eps_frac=0.0)),
        ("atr_thr_neg", lambda: wb.score_atr_ext(100.0, 100.0, 1.0, thr_atr=-1.0)),
        ("time_t0_zero", lambda: wb.score_time_min(10.0, t0_sec=0.0)),
    ):
        try:
            call()
        except ValueError as exc:
            scaler_errors.append({"name": name, "error": str(exc)})
        else:
            raise SystemExit(f"{name} did not fail")
    policy_errors = []
    for name, kwargs in (
        ("blank_family", dict(family="  ", signal_ids=(), weights=(), thr=0.5)),
        ("length", dict(family="X", signal_ids=("WB-HOLD-N",), weights=(), thr=0.5)),
        ("unknown_signal", dict(family="X", signal_ids=("WB-NOPE",), weights=(1.0,), thr=0.5)),
        ("negative_weight", dict(family="X", signal_ids=("WB-HOLD-N",), weights=(-0.1,), thr=0.5)),
        ("nan_thr", dict(family="X", signal_ids=(), weights=(), thr=math.nan)),
    ):
        try:
            wb.WaitBetterPolicy(**kwargs)
        except ValueError as exc:
            policy_errors.append({"name": name, "error": str(exc)})
        else:
            raise SystemExit(f"{name} did not fail")
    doc = {
        "source": "stockbot/entry/wait_better.py — real calls, CPython " + sys.version.split()[0],
        "known_signals": sorted(wb.KNOWN_WB_SIGNALS),
        "policies": policies,
        "evaluations": evaluations,
        "score_rvol_decay": rvol,
        "score_level_gap": gaps,
        "score_atr_ext": atr,
        "score_time_min": times,
        "scaler_errors": scaler_errors,
        "policy_errors": policy_errors,
    }
    OUT.write_text(json.dumps(doc, ensure_ascii=False, indent=1, sort_keys=True) + "\n",
                   encoding="utf-8", newline="\n")
    print(f"wrote {OUT} ({len(evaluations)} evaluations)")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
