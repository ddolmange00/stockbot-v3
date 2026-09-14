"""W6-e — 시장축 방향 판정 forward 정산기(일 단위 관측) TDD.

검증 축: ①등록 행의 계약(지평·기준 세션·라벨)을 **읽어서** 채점한다(정산기가 지평을 고르지 않는다)
②미도래 지평은 PENDING 이고 부분 표본으로 결론내지 않는다 ③최소 관측(60일) 미만은
INSUFFICIENT_SAMPLE — 방향 주장 0 ④Brier 는 확률 예보가 있을 때만(라벨을 1.0/0.0 으로 캐스팅 금지)
⑤겹치는 창을 독립 표본으로 세지 않는다(independent_windows) ⑥sideways 밴드는 등록 시점까지의
실현변동성에서 나온다(look-ahead 0) ⑦내부지표 IC 는 지표별로 실값인 날만 짝짓는다.
"""
from __future__ import annotations

import math

import pytest

from stockbot.learning.measurement.market_direction_forward import (
    BRIER_NO_PROBABILITY,
    DROP_BASE_CLOSE_MISSING,
    DROP_MALFORMED_ROW,
    PENDING_HORIZON_NOT_ARRIVED,
    VERDICT_INSUFFICIENT_SAMPLE,
    VERDICT_MEASURED,
    MarketDirectionContract,
    build_market_direction_report,
    read_judgment_log,
    realized_sigma_pct,
    settle_judgment_rows,
    summarize_horizon,
)

SESSIONS = [f"2026-01-{d:02d}" for d in range(1, 29)]


def _closes(step: float = 1.0, base: float = 100.0) -> dict[str, float]:
    return {s: base + i * step for i, s in enumerate(SESSIONS)}


def _row(session: str, label: str, horizons=(5,), **extra) -> dict:
    return {
        "judgment_id": f"rj-{session}-{label}",
        "asof_session": session,
        "trading_date": session,
        "trend_state": label,
        "horizons_sessions": list(horizons),
        **extra,
    }


def test_horizon_and_base_session_come_from_the_row():
    outcomes = settle_judgment_rows([_row(SESSIONS[0], "bull", (3,))], _closes())
    assert [o.horizon_sessions for o in outcomes] == [3]
    assert outcomes[0].forward_session == SESSIONS[3]
    assert outcomes[0].hit is True


def test_bear_hit_when_index_falls():
    outcomes = settle_judgment_rows([_row(SESSIONS[0], "bear", (3,))], _closes(step=-1.0))
    assert outcomes[0].hit is True
    assert outcomes[0].forward_return_pct < 0


def test_horizon_not_arrived_is_pending_not_a_miss():
    outcomes = settle_judgment_rows([_row(SESSIONS[-2], "bull", (5,))], _closes())
    assert outcomes[0].status == PENDING_HORIZON_NOT_ARRIVED
    assert outcomes[0].hit is None


def test_unknown_base_session_is_dropped_not_guessed():
    outcomes = settle_judgment_rows([_row("2025-12-31", "bull", (5,))], _closes())
    assert outcomes[0].status == DROP_BASE_CLOSE_MISSING


def test_malformed_row_is_dropped_with_reason():
    outcomes = settle_judgment_rows([{"judgment_id": "x"}], _closes())
    assert outcomes[0].status == DROP_MALFORMED_ROW


def test_sideways_band_comes_from_realized_volatility_before_the_judgment():
    closes = _closes(step=0.0)          # 완전 무변동 → sigma 0 → 밴드 0
    closes = dict(closes)
    outcomes = settle_judgment_rows([_row(SESSIONS[10], "sideways", (3,))], closes)
    outcome = outcomes[0]
    assert outcome.band_pct == 0.0
    # 수익 0, 밴드 0 → |0| < 0 이 아니므로 적중 아님(경계는 엄격 부등호 — 계약 원문 그대로)
    assert outcome.hit is False


def test_realized_sigma_uses_only_prior_closes():
    rising = [100.0 * (1.01 ** i) for i in range(30)]
    sigma = realized_sigma_pct(rising, 60)
    assert sigma is not None and sigma == pytest.approx(0.0, abs=1e-9)
    assert realized_sigma_pct([100.0, 100.0], 60) is None  # 표본 부족 = None(0 아님)


def test_insufficient_sample_makes_no_direction_claim():
    rows = [_row(SESSIONS[i], "bull", (3,)) for i in range(5)]
    outcomes = settle_judgment_rows(rows, _closes())
    verdict = summarize_horizon(outcomes, 3)
    assert verdict.status == VERDICT_INSUFFICIENT_SAMPLE
    assert verdict.observed_days == 5
    assert verdict.hit_rate is not None       # 수치는 내되
    assert verdict.settled == 5


def test_measured_only_when_min_observation_days_reached():
    contract = MarketDirectionContract(min_observation_days=3)
    rows = [_row(SESSIONS[i], "bull", (3,)) for i in range(5)]
    outcomes = settle_judgment_rows(rows, _closes(), contract=contract)
    verdict = summarize_horizon(outcomes, 3, contract=contract)
    assert verdict.status == VERDICT_MEASURED
    assert verdict.hit_rate == 1.0
    assert verdict.base_rate_up == 1.0


def test_overlapping_windows_are_not_counted_as_independent():
    rows = [_row(SESSIONS[i], "bull", (5,)) for i in range(10)]
    verdict = summarize_horizon(settle_judgment_rows(rows, _closes()), 5)
    assert verdict.observed_days == 10
    assert verdict.independent_windows == 2      # 10일 / 5세션 창


def test_same_session_registered_twice_is_one_observation():
    rows = [_row(SESSIONS[0], "bull", (3,)), _row(SESSIONS[0], "bull", (3,))]
    rows[1]["judgment_id"] = "rj-second"
    verdict = summarize_horizon(settle_judgment_rows(rows, _closes()), 3)
    assert verdict.settled == 2
    assert verdict.observed_days == 1


def test_brier_is_none_without_probability_forecast():
    verdict = summarize_horizon(settle_judgment_rows([_row(SESSIONS[0], "bull", (3,))], _closes()), 3)
    assert verdict.brier is None
    assert verdict.brier_blank_reason == BRIER_NO_PROBABILITY


def test_brier_scored_when_probability_is_registered():
    rows = [_row(SESSIONS[0], "bull", (3,), direction_probability=0.75)]
    verdict = summarize_horizon(settle_judgment_rows(rows, _closes()), 3)
    assert verdict.brier == pytest.approx(0.0625)
    assert verdict.brier_blank_reason is None


def test_internals_ic_pairs_only_days_with_a_real_value():
    rows = [_row(SESSIONS[i], "bull", (1,)) for i in range(6)]
    outcomes = settle_judgment_rows(rows, _closes())
    internals = {
        SESSIONS[0]: {"KOSPI_above_ma200_pct": 10.0},
        SESSIONS[1]: {"KOSPI_above_ma200_pct": 20.0},
        SESSIONS[2]: {"KOSPI_above_ma200_pct": None},   # 결측은 0 으로 채우지 않는다
        SESSIONS[3]: {"KOSPI_above_ma200_pct": 30.0},
    }
    verdict = summarize_horizon(outcomes, 1, internals=internals)
    # 결측일(SESSIONS[2])을 뺀 3 쌍만으로 계산돼야 한다 — 0 으로 채웠다면 값이 달라진다.
    from stockbot.learning.information_coefficient import spearman_ic

    forwards = [
        o.forward_return_pct
        for o in outcomes
        if o.status == "settled" and o.asof_session in (SESSIONS[0], SESSIONS[1], SESSIONS[3])
    ]
    expected = spearman_ic([10.0, 20.0, 30.0], forwards)
    assert verdict.internals_ic["KOSPI_above_ma200_pct"] == expected
    with_zero_fill = spearman_ic([10.0, 20.0, 0.0, 30.0], [
        o.forward_return_pct for o in outcomes
        if o.status == "settled" and o.asof_session in SESSIONS[:4]
    ])
    assert verdict.internals_ic["KOSPI_above_ma200_pct"] != with_zero_fill


def test_internals_ic_is_measured_when_both_axes_vary():
    closes = dict(zip(SESSIONS, [100.0, 101.0, 99.0, 104.0, 98.0, 110.0] + [100.0] * 22, strict=True))
    rows = [_row(SESSIONS[i], "bull", (1,)) for i in range(5)]
    outcomes = settle_judgment_rows(rows, closes)
    internals = {SESSIONS[i]: {"m": float(i)} for i in range(5)}
    ic = summarize_horizon(outcomes, 1, internals=internals).internals_ic["m"]
    assert ic is not None and -1.0 <= ic <= 1.0


def test_empty_inputs_are_blank_with_reason():
    empty = build_market_direction_report([], _closes(), generated_at_utc="t")
    assert empty.blank_reason and empty.horizons == []
    no_index = build_market_direction_report([_row(SESSIONS[0], "bull")], {}, generated_at_utc="t")
    assert no_index.blank_reason and no_index.horizons == []


def test_read_judgment_log_skips_broken_lines(tmp_path):
    path = tmp_path / "judgment_log.jsonl"
    path.write_text('{"judgment_id": "a"}\nnot-json\n\n{"judgment_id": "b"}\n', encoding="utf-8")
    rows = read_judgment_log(path)
    assert [r["judgment_id"] for r in rows] == ["a", "b"]
    assert read_judgment_log(tmp_path / "absent.jsonl") == []


def test_report_is_json_serializable():
    import json

    report = build_market_direction_report(
        [_row(SESSIONS[0], "bull", (3,))], _closes(), generated_at_utc="t"
    )
    payload = json.loads(json.dumps(report.to_dict()))
    assert payload["contract"]["observation_unit"] == "DAY"
    assert payload["overlap_caveat"]
    assert not any(
        isinstance(v, float) and math.isnan(v)
        for horizon in payload["horizons"]
        for v in horizon.values()
        if isinstance(v, float)
    )
