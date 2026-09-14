"""W6-b 종목 상대방향 등급 — 사전 등록 계약·look-ahead 잠금·2팔 판정(파일 접촉은 tmp_path).

잠그는 계약:
  · 계약 dict 는 **전량 동결**이다(피처·정규화·유니버스 임계·2팔 임계·비용률·가중 0). 한 필드라도
    움직이면 새 revision 이어야 하므로 이 테스트가 먼저 빨개진다.
  · 등급은 **그 날 횡단면 분위**다(pooled 임계 금지). 다른 날의 분포가 오늘 등급을 바꾸지 않는다.
  · 피처 창은 관측일까지다 — 관측일 **이후 봉을 소스가 갖고 있어도** 요청하지 않고, 값도 바뀌지
    않는다(뮤테이션 잠금 — 바뀌면 look-ahead 다).
  · 되돌아보는 지점은 **거래일 캘린더 날짜**다(심볼 자체 배열 인덱스가 아니다).
  · 진입가는 결정 시각 이후 처음 열리는 세션의 시가다(관측일 자기 시가를 갈아치워도 불변).
  · 비용 후 초과수익 팔은 회전율 x 왕복 비용을 실제로 뺀다(회전 0 이면 net == gross).
  · 표본이 계약 하한(24 관측) 미만이면 두 팔 다 ``UNDETECTABLE_AT_THIS_N`` — 방향을 말하지 않는다.
  · **한 팔만 통과하면 FAIL** 이다(검수 F19 — rank-IC 만으로 승격되던 구멍).
  · 산출 payload 와 모듈 문자열 리터럴에 숫자 예보·단정 어휘가 없다(어휘 락).
"""
from __future__ import annotations

import ast
import json
from datetime import date, timedelta
from pathlib import Path

import pytest

from stockbot.learning.measurement import stock_direction_grade as sdg
from stockbot.learning.measurement.core_screen_forward import STATUS_MEASURED, STATUS_PENDING
from stockbot.shared.contracts.daily_bar import DailyBar

# ── 합성 거래일 캘린더(연속 달력일 = 이 테스트의 "거래일") ────────────────────────────
CALENDAR: tuple[str, ...] = tuple(
    (date(2026, 1, 1) + timedelta(days=offset)).strftime("%Y%m%d") for offset in range(200)
)


def _symbol(index: int) -> str:
    """6자리 숫자 · 끝자리 0(보통주 규약)."""
    return f"{index:05d}0"


class _Prices:
    """history_fetch 계약(start, end, ticker) 을 흉내내는 소스 + **요청 감사**.

    ``requests`` 에 (start, end, ticker) 를 그대로 쌓아 두므로, 창 밖(미래) 봉을 요청했는지
    테스트가 직접 검사할 수 있다(look-ahead 뮤테이션 잠금의 절반).
    """

    def __init__(self) -> None:
        self.bars: dict[str, dict[str, DailyBar]] = {}
        self.omitted: set[str] = set()
        self.requests: list[tuple[str, str, str]] = []

    def put(
        self, symbol: str, trading_date: str, close: float, *, open_: float | None = None
    ) -> None:
        bar = DailyBar(
            date=trading_date,
            open=close if open_ is None else open_,
            high=max(close, close if open_ is None else open_),
            low=min(close, close if open_ is None else open_),
            close=close,
            volume=10_000.0,
        )
        self.bars.setdefault(symbol, {})[trading_date] = bar

    def __call__(self, start: str, end: str, ticker: str) -> tuple[DailyBar, ...]:
        self.requests.append((start, end, ticker))
        if ticker in self.omitted:
            return ()  # 조정기준 혼합/CA 갭 — 판독기가 통째로 비운다
        rows = self.bars.get(ticker, {})
        return tuple(
            bar for day, bar in sorted(rows.items()) if start <= day <= end
        )


def _official(cap: float = 5.0e11, turnover: float = 5.0e9):
    def lookup(_date: str, _symbol: str) -> tuple[float, float]:
        return (turnover, cap)

    return lookup


def _fill_series(
    prices: _Prices,
    symbol: str,
    *,
    dates: tuple[str, ...],
    start_close: float,
    step: float,
) -> None:
    """등차 종가 series(step>0 = 상승 추세). 피처 창을 전부 채운다."""
    for index, day in enumerate(dates):
        prices.put(symbol, day, start_close + step * index)


# ══════════════════════════════════════════════════════════════════════════════════════
# 1. 사전 등록 계약(전량 동결)
# ══════════════════════════════════════════════════════════════════════════════════════


def test_contract_dict_is_frozen_field_by_field():
    assert sdg.CONTRACT.to_dict() == {
        "revision": "sdg.r1",
        "features": [
            {"name": "mom_63", "lookback_sessions": 63, "weight": -1.0},
            {"name": "mom_21", "lookback_sessions": 21, "weight": -1.0},
            {"name": "rev_5", "lookback_sessions": 5, "weight": -1.0},
        ],
        "winsor_z_limit": 3.0,
        "grade_buckets": 5,
        "size_buckets": 5,
        "min_cross_section": 50,
        "min_market_cap_krw": 30_000_000_000,
        "min_turnover_krw": 1_000_000_000,
        "metric": "rank_ic_spearman",
        "horizon_days": 21,
        "basis": "NEXT_OPEN_TO_CLOSE",
        "observation_unit": "MONTH",
        "min_observations": 24,
        "min_abs_t": 2.0,
        "significance_estimator": "newey_west_bartlett",
        "newey_west_lag": 3,
        "net_excess_bucket": "Q5",
        "net_excess_control": "SAME_DATE_UNIVERSE_EQUAL_WEIGHT",
        "round_trip_cost_pct": 0.33,
        "weight": 0.0,
    }


def test_contract_thresholds_reuse_repository_ssot():
    from stockbot.markets.kr.cost_model import DEFAULT_ROUND_TRIP_PCT
    from stockbot.markets.kr.sources.krx_universe import (
        KR_MEASUREMENT_MIN_MARKET_CAP_KRW,
        KR_MEASUREMENT_MIN_TURNOVER_KRW,
    )

    assert sdg.CONTRACT.min_market_cap_krw == KR_MEASUREMENT_MIN_MARKET_CAP_KRW
    assert sdg.CONTRACT.min_turnover_krw == KR_MEASUREMENT_MIN_TURNOVER_KRW
    assert sdg.CONTRACT.round_trip_cost_pct == DEFAULT_ROUND_TRIP_PCT


def test_contract_rejects_weight_promotion_and_basis_drift():
    with pytest.raises(sdg.StockDirectionGradeError):
        sdg.StockDirectionGradeContract(weight=0.1)
    with pytest.raises(sdg.StockDirectionGradeError):
        sdg.StockDirectionGradeContract(basis="CLOSE_TO_CLOSE")
    with pytest.raises(sdg.StockDirectionGradeError):
        sdg.StockDirectionGradeContract(
            features=(("mom_21", 21, -1.0), ("mom_21", 63, -1.0))
        )
    with pytest.raises(sdg.StockDirectionGradeError):
        sdg.StockDirectionGradeContract(features=(("mom_21", 0, -1.0),))


# ══════════════════════════════════════════════════════════════════════════════════════
# 2. 관측 격자 · 순수 함수
# ══════════════════════════════════════════════════════════════════════════════════════


def test_month_end_grid_takes_closed_months_only():
    calendar = ["20260130", "20260227", "20260302", "20260331", "20260402"]
    assert sdg.month_end_observation_dates(calendar) == ("20260130", "20260227", "20260331")


def test_month_end_grid_rejects_malformed_dates():
    with pytest.raises(sdg.StockDirectionGradeError):
        sdg.month_end_observation_dates(["2026-01-30"])


def test_decision_moment_is_kr_session_complete_in_utc():
    assert sdg.decision_moment_utc("20260731") == "2026-07-31T06:30:00+00:00"


@pytest.mark.parametrize(
    ("symbol", "expected"),
    [("005930", True), ("005935", False), ("00088K", False), ("12345", False), ("abcdef", False)],
)
def test_common_stock_code_rule(symbol: str, expected: bool):
    assert sdg.is_kr_common_stock(symbol) is expected


def test_winsorized_zscores_clip_and_survive_zero_variance():
    values = [0.0] * 20 + [100.0]
    zs = sdg.winsorized_zscores(values, limit=3.0)
    assert max(zs) == pytest.approx(3.0)
    assert sdg.winsorized_zscores([2.0, 2.0, 2.0], limit=3.0) == [0.0, 0.0, 0.0]


def test_bucket_labels_are_equal_count_and_tie_deterministic():
    symbols = [_symbol(i) for i in range(10)]
    values = [0.0] * 10  # 전 종목 동률 → (값, 심볼) 순서로 결정론적으로 갈린다
    labels = sdg.bucket_labels(values, symbols, sdg.GRADE_LABELS)
    assert [labels[s] for s in symbols] == [
        "Q1", "Q1", "Q2", "Q2", "Q3", "Q3", "Q4", "Q4", "Q5", "Q5"
    ]
    assert labels == sdg.bucket_labels(values, symbols, sdg.GRADE_LABELS)


def test_newey_west_and_iid_t_are_none_on_degenerate_samples():
    assert sdg.newey_west_t([1.0], lag=3) is None
    assert sdg.newey_west_t([2.0, 2.0, 2.0], lag=3) is None
    assert sdg.iid_t([2.0, 2.0]) is None
    assert sdg.newey_west_t([1.0, -1.0, 1.0, -1.0], lag=0) == pytest.approx(
        sdg.iid_t([1.0, -1.0, 1.0, -1.0]) * (4 / 3) ** -0.5, rel=1e-6
    )


# ══════════════════════════════════════════════════════════════════════════════════════
# 3. 관측 생산(등급 산출)
# ══════════════════════════════════════════════════════════════════════════════════════


def _observation_fixture(
    *, observation_index: int = 80, count: int = 60, extra_future_days: int = 0
) -> tuple[_Prices, list[sdg.UniverseMember], str]:
    prices = _Prices()
    observation_date = CALENDAR[observation_index]
    span = CALENDAR[: observation_index + 1 + extra_future_days]
    universe: list[sdg.UniverseMember] = []
    for i in range(count):
        symbol = _symbol(i)
        universe.append(sdg.UniverseMember(symbol=symbol, board="KOSPI"))
        _fill_series(prices, symbol, dates=span, start_close=1000.0, step=0.1 * (i + 1))
    return prices, universe, observation_date


def test_build_observation_is_deterministic_and_grades_the_whole_cross_section():
    prices, universe, observation_date = _observation_fixture()
    first = sdg.build_observation(
        observation_date,
        calendar=CALENDAR,
        universe=universe,
        price_lookup=prices,
        official_values=_official(),
        membership_as_of=observation_date,
    )
    second = sdg.build_observation(
        observation_date,
        calendar=CALENDAR,
        universe=universe,
        price_lookup=prices,
        official_values=_official(),
        membership_as_of=observation_date,
    )
    assert len(first.rows) == 60
    assert first.fingerprint == second.fingerprint
    assert first.grade_counts() == {"Q1": 12, "Q2": 12, "Q3": 12, "Q4": 12, "Q5": 12}
    assert first.membership_basis == sdg.MEMBERSHIP_PIT
    # 가중이 -1 이라 추세가 가장 강한 종목이 최하위 분위다(역행 prior 를 코드가 실제로 이행).
    strongest = max(first.rows, key=lambda row: row.features["mom_63"])
    assert strongest.grade == "Q1"


def test_grades_are_per_date_quantiles_not_pooled_thresholds():
    """다른 날의 분포가 오늘의 등급을 바꾸지 않는다 — 두 날의 등급 분포가 똑같이 균등하다."""
    counts = []
    for index in (80, 120):
        prices, universe, observation_date = _observation_fixture(observation_index=index)
        observation = sdg.build_observation(
            observation_date,
            calendar=CALENDAR,
            universe=universe,
            price_lookup=prices,
            official_values=_official(),
            membership_as_of=observation_date,
        )
        counts.append(observation.grade_counts())
    assert counts[0] == counts[1] == {"Q1": 12, "Q2": 12, "Q3": 12, "Q4": 12, "Q5": 12}


def test_feature_window_never_requests_bars_after_the_observation_date():
    """look-ahead 뮤테이션 잠금 ① — 소스가 미래 봉을 갖고 있어도 요청 자체를 하지 않는다."""
    prices, universe, observation_date = _observation_fixture(extra_future_days=30)
    sdg.build_observation(
        observation_date,
        calendar=CALENDAR,
        universe=universe,
        price_lookup=prices,
        official_values=_official(),
        membership_as_of=observation_date,
    )
    assert prices.requests, "피처 창 조회가 한 번도 일어나지 않았다"
    assert {end for _start, end, _ticker in prices.requests} == {observation_date}


def test_future_bars_do_not_change_the_grades():
    """look-ahead 뮤테이션 잠금 ② — 미래 봉을 통째로 얹어도 지문이 byte-동일하다."""
    base_prices, universe, observation_date = _observation_fixture()
    future_prices, _universe, _date = _observation_fixture(extra_future_days=40)
    base = sdg.build_observation(
        observation_date,
        calendar=CALENDAR,
        universe=universe,
        price_lookup=base_prices,
        official_values=_official(),
        membership_as_of=observation_date,
    )
    mutated = sdg.build_observation(
        observation_date,
        calendar=CALENDAR,
        universe=universe,
        price_lookup=future_prices,
        official_values=_official(),
        membership_as_of=observation_date,
    )
    assert base.fingerprint == mutated.fingerprint


def test_lookback_point_is_a_calendar_date_not_an_array_index():
    """캘린더의 그 날짜 봉이 없으면 **더 먼 과거 봉으로 대체하지 않고** 제외한다."""
    prices, universe, observation_date = _observation_fixture()
    victim = _symbol(0)
    index = CALENDAR.index(observation_date)
    del prices.bars[victim][CALENDAR[index - 21]]
    observation = sdg.build_observation(
        observation_date,
        calendar=CALENDAR,
        universe=universe,
        price_lookup=prices,
        official_values=_official(),
        membership_as_of=observation_date,
    )
    assert victim not in {row.symbol for row in observation.rows}
    assert observation.excluded[sdg.EXCLUDE_NO_LOOKBACK_BAR] == 1


def test_universe_excludes_preferred_shares_and_thin_names_with_reasons():
    prices, universe, observation_date = _observation_fixture()
    preferred = "00000K"
    universe.append(sdg.UniverseMember(symbol=preferred, board="KOSPI"))
    _fill_series(
        prices, preferred, dates=CALENDAR[: CALENDAR.index(observation_date) + 1],
        start_close=1000.0, step=0.5,
    )
    thin = _symbol(0)

    def official(_date: str, symbol: str) -> tuple[float, float]:
        if symbol == thin:
            return (1.0e6, 5.0e11)  # 거래대금 하한 미달
        if symbol == _symbol(1):
            return (5.0e9, float("nan"))  # 시총 결손 — 0 으로 강등하지 않는다
        return (5.0e9, 5.0e11)

    observation = sdg.build_observation(
        observation_date,
        calendar=CALENDAR,
        universe=universe,
        price_lookup=prices,
        official_values=official,
        membership_as_of=observation_date,
    )
    graded = {row.symbol for row in observation.rows}
    assert preferred not in graded
    assert thin not in graded
    assert _symbol(1) not in graded
    assert observation.excluded[sdg.EXCLUDE_NOT_COMMON_STOCK] == 1
    assert observation.excluded[sdg.EXCLUDE_BELOW_UNIVERSE_FLOOR] == 1
    assert observation.excluded[sdg.EXCLUDE_NO_MARKET_CAP] == 1


def test_corporate_action_omitted_series_is_dropped_with_its_own_reason():
    prices, universe, observation_date = _observation_fixture()
    prices.omitted.add(_symbol(3))
    observation = sdg.build_observation(
        observation_date,
        calendar=CALENDAR,
        universe=universe,
        price_lookup=prices,
        official_values=_official(),
        membership_as_of=observation_date,
    )
    assert _symbol(3) not in {row.symbol for row in observation.rows}
    assert observation.excluded["corporate_action_gap_or_no_history"] == 1


def test_thin_cross_section_is_blanked_not_graded():
    prices, universe, observation_date = _observation_fixture(count=20)
    observation = sdg.build_observation(
        observation_date,
        calendar=CALENDAR,
        universe=universe,
        price_lookup=prices,
        official_values=_official(),
        membership_as_of=observation_date,
    )
    assert observation.rows == ()
    assert sdg.BLANK_TOO_FEW_ELIGIBLE in observation.blank_reason


def test_short_calendar_is_blanked_with_its_own_reason():
    prices, universe, _date = _observation_fixture(observation_index=10)
    observation = sdg.build_observation(
        CALENDAR[10],
        calendar=CALENDAR,
        universe=universe,
        price_lookup=prices,
        official_values=_official(),
        membership_as_of=CALENDAR[10],
    )
    assert observation.blank_reason == sdg.BLANK_SHORT_CALENDAR
    assert observation.rows == ()


def test_backfilled_membership_is_stamped_not_hidden():
    prices, universe, observation_date = _observation_fixture()
    observation = sdg.build_observation(
        observation_date,
        calendar=CALENDAR,
        universe=universe,
        price_lookup=prices,
        official_values=_official(),
        membership_as_of="20260901",
    )
    assert observation.membership_basis == sdg.MEMBERSHIP_BACKFILLED


# ══════════════════════════════════════════════════════════════════════════════════════
# 4. 등록 원장
# ══════════════════════════════════════════════════════════════════════════════════════


def test_registration_is_append_only_and_idempotent(tmp_path: Path):
    prices, universe, observation_date = _observation_fixture()
    observation = sdg.build_observation(
        observation_date,
        calendar=CALENDAR,
        universe=universe,
        price_lookup=prices,
        official_values=_official(),
        membership_as_of=observation_date,
    )
    ledger = tmp_path / "ledger.jsonl"
    assert sdg.register_observation(
        observation, ledger_path=ledger, registered_at_utc="2026-06-01T00:00:00+00:00"
    )
    assert not sdg.register_observation(
        observation, ledger_path=ledger, registered_at_utc="2026-06-02T00:00:00+00:00"
    )
    assert len(ledger.read_text(encoding="utf-8").strip().splitlines()) == 1
    rows = sdg.load_ledger(ledger, revision=sdg.CONTRACT.revision)
    assert len(rows) == 1 and len(rows[0].rows) == 60
    assert rows[0].contract["horizon_days"] == 21
    assert sdg.load_ledger(ledger, revision="other.revision") == ()


def test_blank_observation_is_not_registered(tmp_path: Path):
    prices, universe, _date = _observation_fixture(count=20)
    observation = sdg.build_observation(
        CALENDAR[80],
        calendar=CALENDAR,
        universe=universe,
        price_lookup=prices,
        official_values=_official(),
        membership_as_of=CALENDAR[80],
    )
    ledger = tmp_path / "ledger.jsonl"
    assert not sdg.register_observation(
        observation, ledger_path=ledger, registered_at_utc="2026-06-01T00:00:00+00:00"
    )
    assert not ledger.exists()


# ══════════════════════════════════════════════════════════════════════════════════════
# 5. 정산(look-ahead·비용)
# ══════════════════════════════════════════════════════════════════════════════════════


def _ledger_row(
    observation_date: str, rows: list[dict], *, contract_overrides: dict | None = None
) -> sdg.LedgerRow:
    contract = dict(sdg.CONTRACT.to_dict())
    contract.update(contract_overrides or {})
    return sdg.LedgerRow(
        observation_date=observation_date,
        decision_at_utc=sdg.decision_moment_utc(observation_date),
        revision=str(contract["revision"]),
        membership_basis=sdg.MEMBERSHIP_PIT,
        contract=contract,
        rows=tuple(rows),
    )


def _row(symbol: str, score: float, grade: str, size: str = "S3") -> dict:
    return {
        "symbol": symbol,
        "score": score,
        "grade": grade,
        "size_bucket": size,
        "market_cap_krw": 5.0e11,
        "turnover_krw": 5.0e9,
        "turnover_source": "krx_official_acc_trdval",
        "features": {"mom_63": 0.0, "mom_21": 0.0, "rev_5": 0.0},
    }


def _settlement_prices(
    observation_date: str, targets: dict[str, float], *, horizon: int = 21
) -> _Prices:
    """관측일/진입일/종료일 3봉만 심는다. 진입 시가 100 → 종료 종가 100*(1+target)."""
    prices = _Prices()
    index = CALENDAR.index(observation_date)
    entry_open_date = CALENDAR[index + 1]
    exit_date = CALENDAR[index + horizon]
    for symbol, target in targets.items():
        # 관측일 종가와 관측일 **시가**는 서로 다르게 둔다 — 진입가로 관측일 시가를 쓰면 값이 달라진다.
        prices.put(symbol, observation_date, 500.0, open_=250.0)
        prices.put(symbol, entry_open_date, 400.0, open_=100.0)
        prices.put(symbol, exit_date, 100.0 * (1.0 + target), open_=100.0 * (1.0 + target))
    return prices


def test_entry_price_is_the_first_open_after_the_decision_moment():
    observation_date = CALENDAR[80]
    prices = _settlement_prices(observation_date, {_symbol(1): 0.10, _symbol(2): -0.05})
    ledger_row = _ledger_row(
        observation_date,
        [_row(_symbol(1), 1.0, "Q5"), _row(_symbol(2), -1.0, "Q1")],
    )
    settlement, _names = sdg.settle_observation(
        ledger_row,
        calendar=CALENDAR,
        price_lookup=prices,
        previous_top_bucket=None,
        cost_round_trip_pct=0.0,
    )
    assert settlement.status == STATUS_MEASURED
    assert settlement.entry_open_date == CALENDAR[81]
    assert settlement.exit_date == CALENDAR[101]
    # 진입가 = 다음 거래일 시가 100 (관측일 시가 250 을 썼다면 -56%/-58% 가 나온다).
    assert settlement.grade_mean_return["Q5"] == pytest.approx(0.10)
    assert settlement.grade_mean_return["Q1"] == pytest.approx(-0.05)


def test_horizon_not_arrived_stays_pending_even_when_future_bars_exist():
    observation_date = CALENDAR[80]
    prices = _settlement_prices(observation_date, {_symbol(1): 0.10, _symbol(2): -0.05})
    ledger_row = _ledger_row(
        observation_date, [_row(_symbol(1), 1.0, "Q5"), _row(_symbol(2), -1.0, "Q1")]
    )
    short_calendar = CALENDAR[:95]  # 종료일(index 101)이 아직 캘린더에 없다
    settlement, _names = sdg.settle_observation(
        ledger_row,
        calendar=short_calendar,
        price_lookup=prices,
        previous_top_bucket=None,
        cost_round_trip_pct=0.33,
    )
    assert settlement.status == STATUS_PENDING
    assert settlement.pending_reason.startswith(sdg.PENDING_HORIZON_NOT_ARRIVED)
    assert settlement.rank_ic is None


def test_cost_is_charged_on_turnover_only():
    observation_date = CALENDAR[80]
    targets = {_symbol(i): 0.10 for i in range(1, 5)}
    prices = _settlement_prices(observation_date, targets)
    rows = [
        _row(_symbol(1), 2.0, "Q5"),
        _row(_symbol(2), 1.0, "Q4"),
        _row(_symbol(3), -1.0, "Q2"),
        _row(_symbol(4), -2.0, "Q1"),
    ]
    ledger_row = _ledger_row(observation_date, rows)
    fresh, names = sdg.settle_observation(
        ledger_row,
        calendar=CALENDAR,
        price_lookup=prices,
        previous_top_bucket=None,
        cost_round_trip_pct=0.33,
    )
    assert fresh.turnover_fraction == pytest.approx(1.0)
    assert fresh.top_bucket_net == pytest.approx(fresh.top_bucket_gross - 0.0033)
    held, _names = sdg.settle_observation(
        ledger_row,
        calendar=CALENDAR,
        price_lookup=prices,
        previous_top_bucket=names,
        cost_round_trip_pct=0.33,
    )
    assert held.turnover_fraction == pytest.approx(0.0)
    assert held.top_bucket_net == pytest.approx(held.top_bucket_gross)
    assert held.net_excess == pytest.approx(held.top_bucket_net - held.universe_equal_weight)


def test_malformed_ledger_row_is_dropped_not_scored_as_zero():
    """점수 결손을 0(중립)으로 대체하면 없던 사실이 rank-IC 에 들어간다 — 탈락시킨다."""
    observation_date = CALENDAR[80]
    targets = {_symbol(i): 0.01 * i for i in range(1, 5)}
    prices = _settlement_prices(observation_date, targets)
    broken = _row(_symbol(4), 0.0, "Q1")
    broken.pop("score")
    ledger_row = _ledger_row(
        observation_date,
        [
            _row(_symbol(1), 2.0, "Q5"),
            _row(_symbol(2), 1.0, "Q4"),
            _row(_symbol(3), -1.0, "Q2"),
            broken,
        ],
    )
    settlement, _names = sdg.settle_observation(
        ledger_row,
        calendar=CALENDAR,
        price_lookup=prices,
        previous_top_bucket=None,
        cost_round_trip_pct=0.33,
    )
    assert settlement.measured_n == 3
    assert settlement.dropped[sdg.DROP_MALFORMED_LEDGER_ROW] == 1


def test_dropped_symbols_are_counted_by_grade():
    observation_date = CALENDAR[80]
    prices = _settlement_prices(observation_date, {_symbol(1): 0.10, _symbol(2): -0.05})
    prices.omitted.add(_symbol(2))
    ledger_row = _ledger_row(
        observation_date,
        [
            _row(_symbol(1), 1.0, "Q5"),
            _row(_symbol(2), -1.0, "Q1"),
            _row(_symbol(3), 0.0, "Q3"),
        ],
    )
    settlement, _names = sdg.settle_observation(
        ledger_row,
        calendar=CALENDAR,
        price_lookup=prices,
        previous_top_bucket=None,
        cost_round_trip_pct=0.33,
    )
    assert settlement.status == STATUS_PENDING  # 남은 측정 1건 = 횡단면 불가
    assert settlement.dropped_by_grade == {"Q1": 1, "Q3": 1}


# ══════════════════════════════════════════════════════════════════════════════════════
# 6. 2팔 판정
# ══════════════════════════════════════════════════════════════════════════════════════


def _synthetic_report(
    *,
    months: int,
    ladder_step: float,
    top_edge: float = 0.0,
    generated: str = "2026-09-05T00:00:00Z",
) -> sdg.StockDirectionGradeReport:
    """관측 ``months`` 개를 만들어 정산.

    ``ladder_step`` = 등급 한 칸당 수익 차이(rank-IC 팔의 신호) · ``top_edge`` = Q5 만 추가로 버는
    폭(비용 후 초과수익 팔의 신호). 월마다 결정론적 jitter 를 넣어 IC 가 달마다 흔들리게 한다 —
    IC 가 매달 정확히 같으면 분산이 0 이라 t 가 정의되지 않는다(그 자체가 정직한 None 이지만,
    표본 판정을 시험하려면 흔들려야 한다).
    """
    ledger_rows: list[sdg.LedgerRow] = []
    prices = _Prices()
    for month in range(months):
        observation_date = CALENDAR[3 + month * 5]
        index = CALENDAR.index(observation_date)
        entry_open_date, exit_date = CALENDAR[index + 1], CALENDAR[index + 21]
        rows: list[dict] = []
        for bucket, label in enumerate(sdg.GRADE_LABELS):
            for member in range(3):
                symbol = f"{month:02d}{bucket}{member}0"
                jitter = 0.45 * ladder_step * (((month * 7 + bucket * 3 + member) % 5) - 2)
                target = ladder_step * bucket + jitter + (top_edge if label == "Q5" else 0.0)
                rows.append(_row(symbol, float(bucket), label))
                prices.put(symbol, observation_date, 500.0, open_=250.0)
                prices.put(symbol, entry_open_date, 400.0, open_=100.0)
                prices.put(symbol, exit_date, 100.0 * (1.0 + target), open_=100.0)
        ledger_rows.append(_ledger_row(observation_date, rows))
    return sdg.build_report(
        ledger_rows, calendar=CALENDAR, price_lookup=prices, generated_at_utc=generated
    )


def test_small_sample_refuses_to_conclude_in_either_arm():
    report = _synthetic_report(months=12, ladder_step=0.004, top_edge=0.05)
    assert [arm.conclusion for arm in report.arms] == [
        sdg.ARM_UNDETECTABLE,
        sdg.ARM_UNDETECTABLE,
    ]
    assert report.verdict.status == sdg.VERDICT_UNDETECTABLE
    assert report.verdict.observed_observations == 12
    assert report.verdict.required_observations == 24


def test_both_arms_positive_passes():
    report = _synthetic_report(months=26, ladder_step=0.004, top_edge=0.05)
    conclusions = {arm.arm: arm.conclusion for arm in report.arms}
    assert conclusions == {
        sdg.ARM_RANK_IC: sdg.ARM_SIGNIFICANT_POSITIVE,
        sdg.ARM_NET_EXCESS: sdg.ARM_SIGNIFICANT_POSITIVE,
    }
    assert report.verdict.status == sdg.VERDICT_PASS


def test_rank_ic_alone_cannot_pass():
    """검수 F19 — rank-IC 만 유의하고 비용 후 초과수익이 없는 구간은 반드시 FAIL 이다."""
    report = _synthetic_report(months=26, ladder_step=0.0002)
    conclusions = {arm.arm: arm.conclusion for arm in report.arms}
    assert conclusions[sdg.ARM_RANK_IC] == sdg.ARM_SIGNIFICANT_POSITIVE
    assert conclusions[sdg.ARM_NET_EXCESS] != sdg.ARM_SIGNIFICANT_POSITIVE
    assert report.verdict.status == sdg.VERDICT_FAIL
    assert sdg.ARM_NET_EXCESS in report.verdict.reason


def test_net_excess_arm_always_reports_tail_risk():
    report = _synthetic_report(months=26, ladder_step=0.004, top_edge=0.05)
    detail = next(arm for arm in report.arms if arm.arm == sdg.ARM_NET_EXCESS).detail
    for key in (
        "net_max_drawdown_pct",
        "net_max_consecutive_negative",
        "net_worst_observation_pct",
        "net_skew",
        "mean_turnover_fraction",
        "round_trip_cost_pct",
    ):
        assert key in detail
    assert detail["control"] == sdg.CONTROL_SAME_DATE_UNIVERSE_EQUAL_WEIGHT


def test_rank_ic_is_reported_per_size_bucket():
    report = _synthetic_report(months=26, ladder_step=0.004, top_edge=0.05)
    detail = next(arm for arm in report.arms if arm.arm == sdg.ARM_RANK_IC).detail
    assert set(detail["by_size_bucket"]) == set(sdg.SIZE_LABELS)


# ══════════════════════════════════════════════════════════════════════════════════════
# 7. 어휘 락 · 가중 0
# ══════════════════════════════════════════════════════════════════════════════════════

FORBIDDEN = ("확률", "probability", "오른다", "오를", "상승할", "하락할", "예보", "적중률")


def _module_string_literals(path: Path) -> list[str]:
    """모듈의 **docstring 이 아닌** 문자열 리터럴 전량(= 발행될 수 있는 어휘)."""
    tree = ast.parse(path.read_text(encoding="utf-8"))
    docstring_nodes: set[int] = set()
    for node in ast.walk(tree):
        if isinstance(node, (ast.Module, ast.ClassDef, ast.FunctionDef, ast.AsyncFunctionDef)):
            body = getattr(node, "body", [])
            if (
                body
                and isinstance(body[0], ast.Expr)
                and isinstance(body[0].value, ast.Constant)
                and isinstance(body[0].value.value, str)
            ):
                docstring_nodes.add(id(body[0].value))
    return [
        node.value
        for node in ast.walk(tree)
        if isinstance(node, ast.Constant)
        and isinstance(node.value, str)
        and id(node) not in docstring_nodes
    ]


def test_module_emits_no_forecast_vocabulary():
    literals = _module_string_literals(Path(sdg.__file__))
    offenders = [
        text for text in literals if any(word in text for word in FORBIDDEN)
    ]
    assert offenders == []


def test_report_payload_carries_grades_only_and_zero_weight():
    report = _synthetic_report(months=26, ladder_step=0.004, top_edge=0.05)
    payload = json.dumps(report.to_dict(), ensure_ascii=False)
    assert [word for word in FORBIDDEN if word in payload] == []
    assert report.to_dict()["contract"]["weight"] == 0.0
    # 리포트는 **집계**만 싣는다(종목 행은 원장 소관) — 표면이 종목별 값을 여기서 퍼가지 못한다.
    assert all("rows" not in observation for observation in report.to_dict()["observations"])


def test_ledger_record_carries_grades_only():
    prices, universe, observation_date = _observation_fixture()
    observation = sdg.build_observation(
        observation_date,
        calendar=CALENDAR,
        universe=universe,
        price_lookup=prices,
        official_values=_official(),
        membership_as_of=observation_date,
    )
    record = observation.to_record(registered_at_utc="2026-06-01T00:00:00+00:00")
    payload = json.dumps(record, ensure_ascii=False)
    assert [word for word in FORBIDDEN if word in payload] == []
    assert {row["grade"] for row in record["rows"]} <= set(sdg.GRADE_LABELS)
    assert {row["size_bucket"] for row in record["rows"]} <= set(sdg.SIZE_LABELS)
    assert record["contract"]["weight"] == 0.0
    assert record["fingerprint"].startswith("sha256:")
