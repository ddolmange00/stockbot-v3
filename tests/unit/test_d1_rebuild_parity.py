"""US D1 재구축 대조 규칙(`stockbot_io.d1_rebuild_parity`, 설계 노트 2026-10-18 §6) — 합성 lane, lake 없음.

고정하는 계약:

* 수익률이 같으면 수준이 상수배 달라도 일치(두 뷰의 소급 기준이 다르다)
* 원장이 되돌리지 못한 Yahoo 배당 = YAHOO_DIVIDEND(통과, 적기만) · 원장에 없는 분할 = LEDGER_GAP(실패, 계수 힌트)
* 한 봉만 다르고 되돌아오면 BAR_VALUE — 허용 수(3) 안이면 통과, 넘으면 실패
* 뷰가 B 에 곱한 자본 계수가 Yahoo 와 맞으면 일치, 틀리면 CAPITAL_FACTOR_MISMATCH · A 에서만 되돌린 원장 배당 잔차 = 통과
* Yahoo 세션을 98 % 미만 덮으면 실패(전환 뒤 빈칸) · 체결 없음은 덮은 것 · 겹친 세션 20 미만 = INSUFFICIENT
* 수준 변화 = 이음매 뒤 첫 원가 봉의 뷰 배수로 전환 뒤 lane 에 맞춰 잰다
"""

from __future__ import annotations

from datetime import date, timedelta

import pytest
from stockbot_io import d1_rebuild_parity as p


def weekdays(n: int, start: date = date(2020, 1, 6)) -> list[str]:
    out: list[str] = []
    day = start
    while len(out) < n:
        if day.weekday() < 5:
            out.append(day.strftime("%Y%m%d"))
        day += timedelta(days=1)
    return out


DAYS = weekdays(60)
RAW = [100.0 + 3 * ((i * 7) % 11) - i * 0.25 for i in range(60)]


def lane(
    days, close, *, source=p.YAHOO_SOURCE, cuts=(), pending=(), turnover=None, volume=None
) -> p.Lane:
    n = len(days)
    return p.Lane(
        days=tuple(days),
        close=tuple(close),
        volume=tuple(volume or [1000.0] * n),
        turnover=tuple(turnover if turnover is not None else [None] * n),
        source=tuple([source] * n if isinstance(source, str) else source),
        cuts=frozenset(cuts),
        pending=frozenset(pending),
    )


def run(
    a_close,
    b_close,
    *,
    a_view=None,
    b_view=None,
    b_days=DAYS,
    a_days=DAYS,
    a_source=p.YAHOO_SOURCE,
    **kw,
):
    a_stored = lane(a_days, a_close, source=a_source)
    b_stored = lane(b_days, b_close, source="kis_overseas_dailyprice", turnover=[5.0] * len(b_days))
    return p.compare_lane(
        "AAA",
        a_view=lane(a_days, a_view or a_close, source=a_source),
        a_stored=a_stored,
        b_view=lane(
            b_days,
            b_view or b_close,
            source="kis_overseas_dailyprice",
            turnover=[5.0] * len(b_days),
        ),
        b_stored=b_stored,
        **kw,
    )


def test_simple_ratio_hints() -> None:
    assert p.simple_ratio(2.0) == (2, 1)
    assert p.simple_ratio(0.1) == (1, 10)
    assert p.simple_ratio(1.5) == (3, 2)
    assert p.simple_ratio(1 / 250) == (1, 250)
    assert p.simple_ratio(1.0) is None
    assert p.simple_ratio(26.5) is None  # 53:2 — 단순비가 아니다


@pytest.mark.parametrize(
    ("s", "m_a", "m_b", "cls"),
    [
        (1.0005, 1.0, 1.0, p.AGREE),
        (0.98, 1.0, 1.0, p.YAHOO_DIVIDEND),
        (0.5, 1.0, 1.0, p.LEDGER_GAP),
        (10.0, 1.0, 1.0, p.LEDGER_GAP),
        (1 / 26.5, 1.0, 1.0, p.DISAGREE),
        (1.02, 1.0, 1.0, p.DISAGREE),  # 원장 행위 없이 B 가 더 오른다 — 설명 없음
        (0.99, 1.01, 1.0, p.DIVIDEND_UNDO_RESIDUE),
        (0.9, 1.0, 0.5, p.CAPITAL_FACTOR_MISMATCH),
    ],
)
def test_classify(s: float, m_a: float, m_b: float, cls: str) -> None:
    assert p.classify(s, m_a, m_b, 0.002) == cls


def test_same_returns_on_another_level_pass() -> None:
    r = run(RAW, [c * 3.7 for c in RAW])
    assert r.verdict == p.PASS, r.reasons
    assert r.shared == 60 and r.missing == 0 and r.classes == {}
    assert r.turnover_gained == 60  # Yahoo 행엔 거래대금이 없었다


def test_a_yahoo_dividend_is_listed_and_the_level_change_reported() -> None:
    yahoo = [c * (0.98 if i < 30 else 1.0) for i, c in enumerate(RAW)]
    r = run(yahoo, RAW)
    assert r.verdict == p.PASS
    assert r.classes == {p.YAHOO_DIVIDEND: 1}
    assert r.steps[0].day == DAYS[30]
    # 끝(배당 뒤)이 맞으므로 배당 앞 봉은 원가 기준으로 2 % 남짓 올라간다.
    assert r.level_change_all == pytest.approx(1 / 0.98 - 1)


def test_a_split_the_ledger_lacks_fails_with_its_factor() -> None:
    raw = [c * (2.0 if i < 30 else 1.0) for i, c in enumerate(RAW)]  # 2:1 분할, Yahoo 는 조정했다
    r = run(RAW, raw)
    assert r.verdict == p.FAIL
    assert r.classes == {p.LEDGER_GAP: 1}
    assert r.steps[0].hint == (2, 1) and r.steps[0].day == DAYS[30]
    assert r.steps[0].b_prev_stored == raw[29]  # confirm 이 쓰는 원가


def test_a_ledger_factor_on_the_raw_lane_agrees_and_a_wrong_one_fails() -> None:
    raw = [c * (2.0 if i < 30 else 1.0) for i, c in enumerate(RAW)]
    ok = run(RAW, raw, b_view=[c / (2.0 if i < 30 else 1.0) for i, c in enumerate(raw)])
    assert ok.verdict == p.PASS and ok.classes == {}
    wrong = run(RAW, raw, b_view=[c / (3.0 if i < 30 else 1.0) for i, c in enumerate(raw)])
    assert wrong.verdict == p.FAIL and wrong.classes == {p.CAPITAL_FACTOR_MISMATCH: 1}


def test_a_dividend_the_view_undid_from_yahoo_only_is_a_residue() -> None:
    # 뷰가 A 에서 원장 배당을 되돌렸는데(배수 걸음) Yahoo 와 금액이 조금 다르다.
    a_view = [c * (1.005 if i < 30 else 1.0) for i, c in enumerate(RAW)]
    r = run(RAW, RAW, a_view=a_view)
    assert r.verdict == p.PASS and r.classes == {p.DIVIDEND_UNDO_RESIDUE: 1}


def test_isolated_bar_values_within_and_over_the_budget() -> None:
    one = list(RAW)
    one[40] *= 1.03
    r = run(one, RAW)
    assert r.verdict == p.PASS and r.classes == {p.BAR_VALUE: 1} and r.bar_value_sessions == 1
    many = list(RAW)
    for i in (10, 20, 30, 40, 50):
        many[i] *= 1.03
    r = run(many, RAW)
    assert r.verdict == p.FAIL and any(x.startswith("BAR_VALUE:5>3") for x in r.reasons)


def test_coverage_counts_no_trade_and_fails_on_holes() -> None:
    b_days = [d for i, d in enumerate(DAYS) if i not in (11, 12, 13)]
    b_close = [c for i, c in enumerate(RAW) if i not in (11, 12, 13)]
    holes = run(RAW, b_close, b_days=b_days)
    assert holes.missing == 3 and holes.verdict == p.FAIL
    assert any(x.startswith("COVERAGE:") for x in holes.reasons)
    quiet = run(RAW, b_close, b_days=b_days, b_no_trade={DAYS[11], DAYS[12], DAYS[13]})
    assert quiet.no_trade_covered == 3 and quiet.missing == 0 and quiet.verdict == p.PASS


def test_too_few_shared_sessions_is_not_judged() -> None:
    r = run(RAW[:10], RAW[:10], a_days=DAYS[:10], b_days=DAYS[:10])
    assert r.verdict == p.INSUFFICIENT


def test_no_kis_rows_is_not_fetched() -> None:
    r = run(RAW, [], b_days=[])
    assert r.verdict == p.NOT_FETCHED


def test_level_change_is_measured_against_the_lane_after_the_switch() -> None:
    # A = Yahoo 40 봉 + 원가 KIS 20 봉. 뷰가 원가 봉에 0.5 를 곱했다(그 뒤 원장 분할) → 전환 뒤 lane 의 앵커 = 0.5.
    a_days = DAYS
    a_stored = list(RAW)
    a_view = [c * 0.5 for c in RAW]
    sources = [p.YAHOO_SOURCE] * 40 + ["kis_overseas_dailyprice"] * 20
    b_days = DAYS[:40]
    b_close = RAW[:40]
    r = p.compare_lane(
        "AAA",
        a_view=lane(a_days, a_view, source=sources),
        a_stored=lane(a_days, a_stored, source=sources),
        b_view=lane(b_days, b_close, source="kis_overseas_dailyprice"),
        b_stored=lane(b_days, b_close, source="kis_overseas_dailyprice"),
        window_start=DAYS[30],
    )
    assert r.verdict == p.PASS
    assert r.level_change_all == pytest.approx(0.0, abs=1e-12)
    assert r.seam_day == DAYS[40] and r.seam_raw == pytest.approx(RAW[40] / RAW[39])


def test_summary_is_clean_without_failures() -> None:
    good = run(RAW, RAW)
    bad = run(RAW, [c * (2.0 if i < 30 else 1.0) for i, c in enumerate(RAW)])
    assert p.summarize([good])["clean"] is True
    summary = p.summarize([good, bad])
    assert summary["clean"] is False
    assert summary["verdicts"][p.PASS] == 1 and summary["verdicts"][p.FAIL] == 1
    assert summary["step_classes"] == {p.LEDGER_GAP: 1}
    assert summary["rule"] == p.PARITY_RULE


def test_yahoo_cent_rounding_of_the_raw_price_is_not_a_disagreement() -> None:
    # 실 lake 2026-10-18 TNXP: 원가 0.468 에 Yahoo 300800 = 0.47 × 640000(뒤의 병합 계수).
    raw = [0.4 + ((i * 37) % 23) / 1000 for i in range(60)]
    yahoo = [round(c, 2) * 640_000 for c in raw]
    r = run(yahoo, raw)
    assert r.verdict == p.PASS and r.classes == {}, r.steps[:3]


def test_a_break_the_current_lane_already_marks_is_removed_by_the_switch() -> None:
    # Yahoo 가 조정하지 않은 병합을 뷰가 Yahoo 봉에서 되돌려 A 에 ×100 단절 — 커널이 이미 끊었다. B 는 이어진다.
    a = [c / (100.0 if i < 30 else 1.0) for i, c in enumerate(RAW)]
    a_stored = lane(DAYS, a)
    a_view = p.Lane(
        days=a_stored.days, close=a_stored.close, volume=a_stored.volume, turnover=a_stored.turnover,
        source=a_stored.source, cuts=frozenset({DAYS[30]}),
    )  # fmt: skip
    b = lane(DAYS, RAW, source="kis_overseas_dailyprice")
    r = p.compare_lane("PSHG", a_view=a_view, a_stored=a_stored, b_view=b, b_stored=b)
    assert r.classes == {p.A_BREAK_REMOVED: 1} and r.verdict == p.PASS
    # 같은 계단을 B 도 표시했다면(검증 대기) 그대로 실패다.
    b_marked = p.Lane(days=b.days, close=b.close, volume=b.volume, turnover=b.turnover, source=b.source,
                      pending=frozenset({DAYS[30]}))  # fmt: skip
    r = p.compare_lane("PSHG", a_view=a_view, a_stored=a_stored, b_view=b_marked, b_stored=b)
    assert r.verdict == p.FAIL


def test_bars_today_read_as_no_trade_are_counted_as_gained() -> None:
    # A 에서 빠진 세션(Yahoo 행 거래량이 0 으로 반올림돼 규칙 6 이 뺐다)에 B 는 봉이 있다 — 전환 뒤 독자가 얻는 봉.
    a_days = [d for i, d in enumerate(DAYS) if i != 20]
    a_close = [c for i, c in enumerate(RAW) if i != 20]
    r = run(a_close, RAW, a_days=a_days, b_days=DAYS)
    assert r.verdict == p.PASS and r.gained_bars == 1
    assert r.tol_median == pytest.approx(p.tolerance(RAW[0], RAW[1], RAW[0], RAW[1]), rel=0.2)
    assert p.summarize([r])["pass_gained_bars"] == 1
