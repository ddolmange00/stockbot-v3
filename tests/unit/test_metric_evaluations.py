"""metric_evaluations.v1 — 섹터 동료·자기 이력 대비 판정 규칙(방향 · 표본 부족 · 결측 · 기준 시각)."""

from __future__ import annotations

import math

from stockbot.analysis.metric_evaluations import (
    MIN_SECTOR_SAMPLE,
    RULE_VERSION,
    evaluate,
    summarize,
)


def _doc(symbol: str, *, per: float | None = 10.0, roa: list[float | None] | None = None, sector: str | None = "전기·전자",
         pit: str = "2026-09-20T00:00:00+00:00", cap: float | None = 1e11) -> dict:
    roa = roa if roa is not None else [5.0, 5.0, 5.0]
    periods = [
        {"period": f"{2023 + i}FY", "period_type": "ANNUAL", "fiscal_year": 2023 + i, "roa_pct": v,
         "revenue": 100.0, "operating_profit": 10.0}
        for i, v in enumerate(roa)
    ]
    return {
        "pit_cutoff": pit,
        "identity": {"symbol": symbol, "market": "KR", "sector": sector, "market_cap_krw": cap},
        "valuation": {"as_of": pit, "per": per},
        "financial_periods": periods,
    }


def _metric(block: dict, key: str) -> dict:
    return next(m for m in block["metrics"] if m["metric"] == key)


def _group(n: int, **overrides) -> list[dict]:
    return [_doc(f"P{i:02d}", per=float(10 + i), roa=[1.0, 2.0, float(i)], **overrides) for i in range(n)]


def test_lower_is_favorable_for_per_and_higher_for_roa() -> None:
    peers = _group(10)
    me = _doc("ME", per=5.0, roa=[1.0, 2.0, 50.0])
    block = evaluate(me, [summarize(d) for d in [*peers, me]])
    assert block["rule_version"] == RULE_VERSION
    per = _metric(block, "per")["sector"]
    assert (per["status"], per["position"], per["verdict"], per["sample"], per["rank_high"]) == ("READY", "LOW", "FAVORABLE", 11, 11)
    roa = _metric(block, "roa_pct")
    assert (roa["sector"]["position"], roa["sector"]["verdict"]) == ("HIGH", "FAVORABLE")
    assert (roa["self_history"]["status"], roa["self_history"]["position"], roa["self_history"]["verdict"]) == ("READY", "HIGH", "FAVORABLE")
    cap = _metric(block, "market_cap")["sector"]
    assert cap["verdict"] is None  # 시총은 좋고 나쁨이 없다(NONE)


def test_small_group_is_not_ready_with_reason_never_a_zero_percentile() -> None:
    peers = _group(MIN_SECTOR_SAMPLE - 2)
    me = _doc("ME")
    per = _metric(evaluate(me, [summarize(d) for d in [*peers, me]]), "per")["sector"]
    assert per["status"] == "NOT_READY"
    assert per["percentile"] is None and per["position"] is None and per["verdict"] is None
    assert str(MIN_SECTOR_SAMPLE) in per["blank_reason"]


def test_non_positive_per_is_excluded_and_nan_is_missing() -> None:
    peers = [*_group(10), _doc("NEG", per=-3.0), _doc("NAN", per=math.nan), _doc("INF", per=math.inf)]
    me = _doc("ME", per=-1.0)
    block = evaluate(me, [summarize(d) for d in [*peers, me]])
    assert _metric(block, "per")["sector"]["status"] == "NOT_READY"
    other = evaluate(_doc("P03", per=13.0), [summarize(d) for d in peers])
    assert _metric(other, "per")["sector"]["sample"] == 10  # 음수·NaN·Inf 는 표본에서 빠진다
    nan = evaluate(peers[-2], [summarize(d) for d in peers])
    nan_per = _metric(nan, "per")
    assert nan_per["value"] is None and nan_per["status"] == "NOT_READY" and nan_per["blank_reason"]


def test_unknown_sector_and_short_history_are_not_ready() -> None:
    peers = _group(10)
    me = _doc("ME", sector=None, roa=[3.0, 4.0])
    block = evaluate(me, [summarize(d) for d in [*peers, me]])
    roa = _metric(block, "roa_pct")
    assert roa["sector"]["status"] == "NOT_READY" and "섹터" in roa["sector"]["blank_reason"]
    assert roa["self_history"]["status"] == "NOT_READY" and roa["self_history"]["sample"] == 2


def test_as_of_is_the_latest_input_used() -> None:
    peers = [*_group(9), _doc("LATE", per=11.5, pit="2026-09-25T03:00:00+00:00")]
    me = _doc("ME")
    block = evaluate(me, [summarize(d) for d in [*peers, me]])
    assert block["as_of"] == "2026-09-25T03:00:00Z"
    assert _metric(block, "per")["sector"]["peer_as_of_max"] == "2026-09-25T03:00:00Z"
