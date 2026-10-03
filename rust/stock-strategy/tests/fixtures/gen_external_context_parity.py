"""Regenerate ``external_context_parity.json`` — the decision-feature bundle, its eligibility and
the shrink-only entry/exit decisions that ``stock_strategy::external_context`` must reproduce.

Run from the repository root with the project interpreter:

    .venv/Scripts/python.exe rust/stock-strategy/tests/fixtures/gen_external_context_parity.py

Every value comes from calling the real Python functions; nothing is re-implemented here:

* ``validate_external_context_policy`` — stockbot/analysis/external_context_policy.py
* ``build_decision_feature_bundle`` · ``evaluate_eligibility`` · ``DecisionFeatureBundle.to_dict``
  — stockbot/analysis/decision_feature_bundle.py
* ``decide_external_context_entry`` · ``evaluate_exit_with_external_context`` —
  stockbot/entry/entry_decider.py

The policies are the repository's ``config/external_context_policy.json`` and small test
policies; the evidence rows exercise every acceptance rule (arrival-time PIT cutoff, symbol
mapping, unusable status families, score/confidence ranges, the evidence-id key order) and float
cases where CPython's Neumaier ``sum`` and ``math.sumprod`` differ from naive addition.
Deterministic: re-running on an unchanged ``stockbot/`` rewrites the same bytes.
"""
from __future__ import annotations

import json
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[3]
sys.path.insert(0, str(REPO))

from stockbot.analysis.decision_feature_bundle import (  # noqa: E402
    build_decision_feature_bundle,
    evaluate_eligibility,
)
from stockbot.analysis.external_context_policy import (  # noqa: E402
    validate_external_context_policy,
)
from stockbot.entry.entry_decider import (  # noqa: E402
    decide_external_context_entry,
    evaluate_exit_with_external_context,
)

OUT = HERE / "external_context_parity.json"
CONFIG = json.loads((REPO / "config" / "external_context_policy.json").read_text(encoding="utf-8"))


def policy(authority="SHADOW_DECISION", *, groups=None, min_cov=1.0, calibration=None, **extra):
    out = {
        "schema": "external_context_policy.v1",
        "version": "test.v1",
        "authority": authority,
        "groups": groups or {
            "macro": {"weight": 0.5, "mandatory_for_entry": True},
            "flow": {"weight": 0.5, "mandatory_for_entry": True},
        },
        "min_entry_coverage": min_cov,
        "llm_max_abs_delta": 10.0,
        "calibration": calibration,
    }
    out.update(extra)
    return out


def row(eid, score, *, at="2026-08-20T23:59:00Z", conf=1.0, **extra):
    out = {"evidence_id": eid, "received_at_utc": at, "score": score, "confidence": conf}
    out.update(extra)
    return out


CUTOFF = "2026-08-21T00:00:00Z"

BUNDLES = [
    ("two_groups", "005930", "KR", CUTOFF,
     {"macro": [row("m1", 0.2)], "flow": [row("f1", 0.4)]},
     policy(calibration={"intercept": -5.0, "slope": 0.1})),
    ("after_cutoff_and_missing_arrival", "005930", "KR", CUTOFF,
     {"flow": [row("future", 0.8, at="2026-08-21T00:00:01Z"),
               {"evidence_id": "x", "score": 0.1, "confidence": 0.5},
               row("ok", -0.3)],
      "macro": [{"event_id": "e9", "collected_at_utc": "2026-08-20T10:00:00+09:00",
                 "score": "0.25", "confidence": 0.75}]},
     policy()),
    ("acceptance_rules", "aapl", "us", "2026-08-21T00:00:00+00:00",
     {"flow": [
         row("sym_other", 0.5, symbol="MSFT"),
         row("sym_mapped", 0.5, symbol="GOOG", mapped_symbols=["msft", " aapl "]),
         row("sym_same", 0.3, symbol=" aapl "),
         row("stale", 0.5, status="stale_cache"),
         row("unavail", 0.5, status="UNAVAILABLE_NO_CREDENTIALS"),
         row("err", 0.5, status="ERROR-TIMEOUT"),
         row("okstatus", -0.25, status="OK", conf=0.5),
         row("range_hi", 1.5),
         row("range_lo", -1.01),
         row("nan", float("nan")),
         row("conf_hi", 0.2, conf=1.2),
         row("conf_zero", 0.2, conf=0.0),
         row("conf_none", 0.2, conf=None),
         {"received_at_utc": "2026-08-20T00:00:00Z", "score": 0.1, "confidence": 1.0},
         {"post_id": "p1", "received_at_utc": "2026-08-20T01:02:03.5Z", "score": 0.6,
          "confidence": 0.3},
         {"relation_id": "r1", "received_at_utc": "2026-08-20T09:00:00", "score": -0.6,
          "confidence": 0.1},
         {"signal_id": "s1", "evidence_id": "  ", "received_at_utc": "2026-08-20",
          "score": True, "confidence": 0.2},
         {"evidence_id": "bad_time", "received_at_utc": "not-a-time", "score": 0.1,
          "confidence": 1.0},
     ]},
     policy(groups={"flow": {"weight": 1.0}}, min_cov=0.5)),
    ("config_policy_mixed", "005930", "KR", CUTOFF,
     {"macro": [row("m1", 0.1, conf=0.7), row("m2", 0.3, conf=0.2)],
      "flow": [row("f1", -0.2, conf=0.9), row("f2", 0.7, conf=0.1), row("f3", 0.05, conf=0.6)],
      "ownership": [row("o1", 0.33, conf=0.33)],
      "public_figures": [row("pf", -1.0, conf=1.0, at="2026-08-20T23:59:59.999999+00:00")]},
     CONFIG),
    ("config_policy_mandatory_missing", "000660", "KR", CUTOFF,
     {"flow": [row("f1", 0.9)], "ownership": [row("o1", 0.9)], "policy": [row("p1", 0.9)],
      "linked_assets": [row("l1", 0.9)], "derivative_positioning": [row("d1", 0.9)],
      "public_figures": [row("pf1", 0.9)]},
     CONFIG),
    ("neumaier_weights", "X", "US", CUTOFF,
     {"a": [row("a", 0.1)], "b": [row("b", 0.2)], "c": [row("c", 0.3)], "d": [row("d", 0.7)]},
     policy(groups={"a": {"weight": 0.1}, "b": {"weight": 0.2}, "c": {"weight": 0.3},
                    "d": {"weight": 0.4, "mandatory_for_entry": True}}, min_cov=0.75,
            calibration={"intercept": 0.3, "slope": -0.07})),
    ("sumprod_confidences", "X", "US", CUTOFF,
     {"g": [row("1", 0.1, conf=0.1), row("2", 0.2, conf=0.2), row("3", 0.3, conf=0.3),
            row("4", 1e-17, conf=1.0), row("5", -0.6, conf=0.7), row("6", 0.123456789, conf=0.9)]},
     policy(groups={"g": {"weight": 3.0}}, min_cov=0.0,
            calibration={"intercept": 1e300, "slope": 1.0})),
    ("calibration_saturates", "X", "KR", CUTOFF,
     {"macro": [row("m", 0.9)], "flow": [row("f", 0.9)]},
     policy("PAPER_DECISION", calibration={"intercept": 0.0, "slope": 1e6})),
    ("calibration_not_numeric", "X", "KR", CUTOFF,
     {"macro": [row("m", 0.9)], "flow": [row("f", 0.9)]},
     policy("LIVE_DECISION", calibration={"intercept": "x", "slope": 1.0})),
    ("nothing_observed", "X", "KR", CUTOFF, {}, policy("OBSERVE_ONLY")),
    ("tiny_values", "X", "KR", "2026-08-21T00:00:00.000001Z",
     {"macro": [row("m", 1e-5, conf=1e-5)], "flow": [row("f", -2.5e-7, conf=0.5)]},
     policy("PAPER_DECISION", min_cov=0.5)),
]

POLICY_ERRORS = [
    ("schema", dict(policy(), schema="external_context_policy.v0")),
    ("authority", policy("ROOT")),
    ("version_blank", dict(policy(), version="  ")),
    ("version_missing", {k: v for k, v in policy().items() if k != "version"}),
    ("groups_empty", dict(policy(), groups={})),
    ("group_not_object", dict(policy(), groups={"a": 1})),
    ("weight_negative", dict(policy(), groups={"a": {"weight": -1}})),
    ("weight_nan", dict(policy(), groups={"a": {"weight": float("nan")}})),
    ("weights_zero", dict(policy(), groups={"a": {"weight": 0}, "b": {"weight": 0.0}})),
    ("min_cov_high", dict(policy(), min_entry_coverage=1.5)),
    ("llm_negative", dict(policy(), llm_max_abs_delta=-1)),
]

ENTRY_MODES = ["live", "paper", " Shadow ", "observe"]


def jsonable(value):
    """Floats that JSON cannot carry (NaN) become the string 'nan' in inputs only."""
    if isinstance(value, float) and value != value:
        return {"$float": "nan"}
    if isinstance(value, dict):
        return {k: jsonable(v) for k, v in value.items()}
    if isinstance(value, (list, tuple)):
        return [jsonable(v) for v in value]
    return value


def main() -> int:
    cases = []
    for name, symbol, market, cutoff, sources, pol in BUNDLES:
        bundle = build_decision_feature_bundle(
            symbol=symbol, market=market, pit_cutoff=cutoff, sources=sources, policy=pol
        )
        eligibility = evaluate_eligibility(bundle)
        entries = []
        for mode in ENTRY_MODES:
            for invalidated in (False, True):
                for expected in (None, {"symbol": bundle.symbol.lower(), "market": bundle.market,
                                        "bundle_id": bundle.bundle_id},
                                 {"symbol": "OTHER"}, {"bundle_id": "dfb_other"}):
                    exp = expected or {}
                    decision = decide_external_context_entry(
                        bundle, mode=mode, invalidated=invalidated,
                        expected_symbol=exp.get("symbol"), expected_market=exp.get("market"),
                        expected_bundle_id=exp.get("bundle_id"),
                    )
                    exits = [
                        list(evaluate_exit_with_external_context(decision, protective_exit=p).reason_codes)
                        for p in (True, False)
                    ]
                    entries.append({
                        "mode": mode, "invalidated": invalidated, "expected": expected,
                        "allowed": decision.allowed, "applied_to_entry": decision.applied_to_entry,
                        "counterfactual_allowed": decision.counterfactual_allowed,
                        "size_multiplier": repr(decision.size_multiplier),
                        "reason_codes": list(decision.reason_codes),
                        "exit_reasons": exits,
                    })
        cases.append({
            "name": name,
            "input": {"symbol": symbol, "market": market, "pit_cutoff": cutoff,
                      "sources": jsonable(sources), "policy": jsonable(pol)},
            "bundle_json": json.dumps(bundle.to_dict(), ensure_ascii=False, sort_keys=True,
                                      separators=(",", ":")),
            "bundle_id": bundle.bundle_id,
            "eligibility": {
                "scan": eligibility.scan, "analysis": eligibility.analysis,
                "rank": eligibility.rank, "watchlist": eligibility.watchlist,
                "entry": eligibility.entry, "reason_codes": list(eligibility.reason_codes),
            },
            "entries": entries,
        })
    errors = []
    for name, pol in POLICY_ERRORS:
        try:
            validate_external_context_policy(pol)
        except (ValueError, TypeError, KeyError) as exc:
            errors.append({"name": name, "policy": jsonable(pol), "error": str(exc)})
        else:
            raise SystemExit(f"policy case {name} did not fail")
    bad_inputs = []
    for name, symbol, cutoff in (("blank_symbol", "  ", CUTOFF), ("bad_cutoff", "X", "yesterday")):
        try:
            build_decision_feature_bundle(symbol=symbol, market="KR", pit_cutoff=cutoff,
                                          sources={}, policy=policy())
        except ValueError as exc:
            bad_inputs.append({"name": name, "symbol": symbol, "pit_cutoff": cutoff,
                               "error": str(exc)})
    doc = {
        "source": "stockbot/analysis/decision_feature_bundle.py, external_context_policy.py, "
                  "stockbot/entry/entry_decider.py (decide_external_context_entry, "
                  "evaluate_exit_with_external_context) — real calls, CPython "
                  + sys.version.split()[0],
        "cases": cases,
        "policy_errors": errors,
        "input_errors": bad_inputs,
    }
    OUT.write_text(json.dumps(doc, ensure_ascii=False, indent=1, sort_keys=True) + "\n",
                   encoding="utf-8", newline="\n")
    print(f"wrote {OUT} ({len(cases)} bundles, {len(errors)} policy errors)")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
