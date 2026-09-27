"""Golden for `stock-analysis` rule parity — the Python modules' own outputs on synthetic inputs.

    <repo-venv python> rust/stock-analysis/tests/fixtures/gen_parity_golden.py

Writes ``parity_golden.json`` beside this file:

* ``metric_evaluations`` — 60 synthetic analysis documents over 4 sectors (ties, zeros, negative
  PER/PBR, missing values, short histories, market caps in two currencies, a sector under the
  minimum sample, a document with no sector) → each document's ``summarize`` observations, the
  annual history series ``evaluate`` reads, and ``evaluate(doc, peers)`` itself.
* ``piotroski`` — 300 random current/prior annual period pairs (missing fields, equal values,
  non-consecutive years, scope/currency/unit mismatches) → ``compute_piotroski_snapshot``.

Rust replays both (`tests/parity_golden.rs`); a rule change on either side fails it.
"""
from __future__ import annotations

import json
import random
import sys
from pathlib import Path

REPO = Path(__file__).resolve().parents[4]
sys.path[:0] = [str(REPO), str(REPO / "python")]

from stockbot.analysis import metric_evaluations as me  # noqa: E402
from stockbot.analysis.build_company_analysis import compute_piotroski_snapshot  # noqa: E402
from stockbot.shared.contracts.company_analysis import FinancialPeriod, StatementScope  # noqa: E402

rng = random.Random(20260927)


def maybe(value, p_none=0.15):
    return None if rng.random() < p_none else value


def pick(choices):
    return choices[rng.randrange(len(choices))]


def annual(year, **fields):
    return {"period": f"{year}FY", "period_type": "ANNUAL", "fiscal_year": year, **fields}


def synthetic_doc(i: int) -> dict:
    sector = pick(["반도체", "화학", "은행", "소형섹터"]) if i % 23 != 0 else None
    if sector == "소형섹터" and i % 3:
        sector = "반도체"
    tie = pick([1.5, 2.0, 2.0, 10.0])
    per = pick([maybe(round(rng.uniform(-5, 60), 2)), tie, 0.0])
    pbr = pick([maybe(round(rng.uniform(-1, 8), 3)), 1.0, 1.0])
    years = sorted(rng.sample(range(2019, 2026), rng.randint(0, 5)))
    periods = []
    for y in years:
        revenue = maybe(float(rng.choice([0, rng.randint(1, 10_000)])))
        periods.append(
            annual(
                y,
                revenue=revenue,
                operating_profit=maybe(float(rng.randint(-500, 2_000))),
                roa_pct=maybe(round(rng.uniform(-10, 20), 1)),
                gross_margin_pct=maybe(round(rng.uniform(0, 60), 2)),
                revenue_yoy_pct=maybe(pick([5.0, 5.0, round(rng.uniform(-30, 40), 2)])),
                debt_ratio_pct=maybe(round(rng.uniform(10, 300), 1)),
                current_ratio_pct=maybe(round(rng.uniform(40, 400), 1)),
                interest_coverage=maybe(round(rng.uniform(-3, 30), 2)),
            )
        )
    # an unsorted duplicate year (first occurrence wins after the stable sort)
    if periods and rng.random() < 0.2:
        dup = dict(periods[-1])
        dup["roa_pct"] = 99.0
        periods.insert(0, dup)
    coverage = pick([9, 9, 8, None])
    piotroski = None if rng.random() < 0.2 else {"f_score": rng.randint(0, 9), "coverage": coverage, "current_period": f"{years[-1] if years else 2025}FY"}
    cap_currency = "market_cap_krw" if i % 7 else "market_cap_usd"
    pit_second = rng.randint(0, 59)
    pit = f"2026-09-2{rng.randint(1, 7)}T0{rng.randint(0, 9)}:00:{pit_second:02d}" + pick([".123456+00:00", "+00:00", "+09:00"])
    return {
        "identity": {"symbol": f"S{i:03d}", "market": "KR", "sector": sector,
                     cap_currency: maybe(float(pick([rng.randint(1, 900) * 1e9, 5e11])))},
        "pit_cutoff": pit,
        "valuation": None if rng.random() < 0.1 else {"per": per, "pbr": pbr, "as_of": pit},
        "financial_periods": periods,
        "piotroski": piotroski,
        "derived_metrics": None if rng.random() < 0.1 else {
            "as_of": pit, "drawdown": {"drawdown_from_close_pct": maybe(round(rng.uniform(0, 70), 2))}},
        "technicals": None if rng.random() < 0.1 else {
            "as_of": pit, "realized_vol_annual_pct": maybe(pick([30.0, round(rng.uniform(5, 90), 3)]))},
    }


def observation_json(obs: me.Observation) -> dict:
    return {"value": obs.value, "reason": obs.reason, "as_of": obs.as_of, "period": obs.period, "unit": obs.unit}


docs = [synthetic_doc(i) for i in range(60)]
peers = [me.summarize(doc) for doc in docs]
cases = []
for doc, peer in zip(docs, peers, strict=True):
    histories = {}
    annual_periods = me._annual_periods(doc)
    for spec in me.METRICS:
        if spec.history is None:
            continue
        series = []
        for period in annual_periods:
            value = spec.history(period)
            if value is not None:
                label = period.get("period") if isinstance(period.get("period"), str) else str(period["fiscal_year"])
                series.append([label, value])
        histories[spec.key] = series
    expected = me.evaluate(doc, peers)
    expected.pop("rules")
    expected.pop("digest")
    cases.append({
        "symbol": peer.symbol,
        "sector": peer.sector,
        "pit_cutoff": peer.pit_cutoff,
        "observations": {k: observation_json(v) for k, v in peer.observations.items()},
        "histories": histories,
        "expected": expected,
    })


def random_period(year, scope, currency, unit):
    def f(lo, hi):
        return maybe(round(rng.uniform(lo, hi), 2), 0.12)

    return FinancialPeriod(
        period=f"{year}FY", period_type="ANNUAL", fiscal_year=year, fiscal_quarter=None,
        statement_scope=scope, currency=currency, unit=unit, source_revision=f"rev:{year}:{rng.randint(0, 9999)}",
        coverage=1.0, proxy_fields=(),
        revenue=f(0, 1000), operating_profit=f(-100, 200), net_income=pick([f(-100, 200), 0.0]),
        total_assets=pick([f(1, 2000), 0.0]), capital_stock=pick([f(1, 50), 10.0]),
        operating_cash_flow=f(-100, 300), roa_pct=pick([f(-10, 20), 5.0]), debt_ratio_pct=f(10, 300),
        current_ratio_pct=pick([f(30, 400), 100.0]), gross_margin_pct=f(0, 60),
    )


piotroski = []
for _ in range(300):
    year = rng.randint(2020, 2025)
    scope = StatementScope.CONSOLIDATED
    cur = random_period(year, scope, "KRW", 1)
    prior_year = year - (1 if rng.random() < 0.85 else 2)
    prior = random_period(prior_year, pick([scope, scope, StatementScope.SEPARATE]), pick(["KRW", "KRW", "USD"]), pick([1, 1, 1000]))
    periods = [cur, prior] if rng.random() < 0.9 else [cur]
    snapshot, reason = compute_piotroski_snapshot(tuple(periods))

    def fields(p):
        return {"period": p.period, "fiscal_year": p.fiscal_year, "scope": p.statement_scope.value, "currency": p.currency,
                "unit": p.unit, "net_income": p.net_income, "operating_profit": p.operating_profit,
                "cfo": p.operating_cash_flow, "roa_pct": p.roa_pct, "debt_ratio": p.debt_ratio_pct,
                "current_ratio": p.current_ratio_pct, "capital_stock": p.capital_stock,
                "gross_margin": p.gross_margin_pct, "sales": p.revenue, "total_assets": p.total_assets,
                "source_revision": p.source_revision}

    piotroski.append({
        "periods": [fields(p) for p in periods],
        "expected": None if snapshot is None else {
            "f_score": snapshot.f_score, "coverage": snapshot.coverage, "current_period": snapshot.current_period,
            "prior_period": snapshot.prior_period, "cfo_proxy_used": snapshot.cfo_proxy_used,
            "components": [list(c) for c in snapshot.components], "missing": list(snapshot.missing_components),
            "fundamentals_revision": snapshot.fundamentals_revision,
        },
        "blank_reason": reason,
    })

out = Path(__file__).with_name("parity_golden.json")
document = {"rule_version": me.RULE_VERSION, "metric_evaluations": cases, "piotroski": piotroski}
out.write_text(
    json.dumps(document, separators=(",", ":"), ensure_ascii=False, sort_keys=True) + "\n",
    encoding="utf-8",
)
print(f"wrote {out} ({len(cases)} evaluations, {len(piotroski)} piotroski)")
