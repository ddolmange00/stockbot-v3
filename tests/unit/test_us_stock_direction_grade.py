"""W6-g 미장 종목 상대방향 등급 — 커널 공유 락·계약 동결·look-ahead·CA 가드·USD 비용 함수.

잠그는 계약:
  · **계산은 커널 하나다.** KR(``sdg.r1``)과 US(현행 ``usdg.r2``)가 같은 함수 객체를 돌고, 같은
    입력에 같은 등급·같은 정산을 낸다(이 파일의 파리티 테스트가 두 모듈을 나란히 돌려 비교한다).
  · **revision 이 관측을 가른다.** 원장은 append-only 라 구 ``usdg.r1`` 행이 남고, 정산은 현행
    revision 만 집계하며 구 행은 ``superseded_revision_rows`` 로 수만 낸다(합쳐 세면 유니버스가
    다른 관측이 한 시계열이 되어 NW t 가 위조된다). 구 계약은 **판독 락**으로 유지한다.
  · 계약 dict 는 **전량 동결**이다(피처·정규화·유니버스 임계·2팔 임계·비용 모델·가중 0).
  · 어휘가 세 자리(커널·KR·US)에서 **같은 문자열**이다 — 두 시장의 탈락 표를 나란히 읽기 위해.
  · 커널 forward 측정기는 KR ``measure_symbol_forward`` 의 NEXT_OPEN 팔과 **분기·어휘가 같다**.
  · 피처 창은 관측일까지다 — 관측일 이후 봉을 소스가 갖고 있어도 요청하지 않고 값도 안 바뀐다
    (뮤테이션 잠금 — 바뀌면 look-ahead 다).
  · 조정기준 불연속(|Δlog| >= 0.4)은 **소비자 측 가드**가 창 전체를 무효화한다(US 원장 판독기엔
    가드가 없다는 사실의 대응물).
  · 왕복 비용은 **상수가 아니라 가격의 함수**다(주당 정액 TAF) — 싼 바스켓이 더 비싸다.
  · 소급 멤버십은 ``BACKFILLED_SNAPSHOT`` 으로 각인되고 리포트가 그 수를 그대로 낸다.
  · 산출 payload 와 모듈·커널 문자열 리터럴에 숫자 예보·단정 어휘가 없다(어휘 락).
"""
from __future__ import annotations

import ast
import json
from datetime import date, timedelta
from pathlib import Path

import pytest

from stockbot.learning import direction_grade as kernel
from stockbot.learning import us_stock_direction_grade as usdg
from stockbot.learning.measurement import stock_direction_grade as sdg
from stockbot.learning.measurement.core_screen_forward import measure_symbol_forward
from stockbot.shared.contracts.daily_bar import DailyBar

# ── 합성 거래일 캘린더(연속 달력일 = 이 테스트의 "거래일") ────────────────────────────
CALENDAR: tuple[str, ...] = tuple(
    (date(2026, 1, 1) + timedelta(days=offset)).strftime("%Y%m%d") for offset in range(200)
)


def _us_symbol(index: int) -> str:
    """대문자 알파벳 4자 — 미장 보통주 단일 클래스 규약."""
    letters = "ABCDEFGHIJKLMNOPQRSTUVWXYZ"
    return (
        "S"
        + letters[index // 676 % 26]
        + letters[index // 26 % 26]
        + letters[index % 26]
    )


class _Panel:
    """:class:`UsPricePanel` 을 흉내내며 **요청을 감사**하는 소스(look-ahead 뮤테이션 잠금)."""

    def __init__(self) -> None:
        self.bars: dict[str, dict[str, DailyBar]] = {}
        self.requests: list[tuple[str, str, str]] = []

    def put(
        self, symbol: str, trading_date: str, close: float, *, open_: float | None = None
    ) -> None:
        opened = close if open_ is None else open_
        self.bars[symbol] = self.bars.get(symbol, {})
        self.bars[symbol][trading_date] = DailyBar(
            date=trading_date,
            open=opened,
            high=max(close, opened),
            low=min(close, opened),
            close=close,
            # 거래대금 하한이 1e7 USD 라 저가 fixture 도 자격을 넘도록 크게 둔다.
            volume=10_000_000.0,
        )

    def panel(self) -> usdg.UsPricePanel:
        return usdg.UsPricePanel(
            bars={
                symbol: tuple(bar for _day, bar in sorted(rows.items()))
                for symbol, rows in self.bars.items()
            }
        )

    def factory(self, symbols, start: str, end: str) -> usdg.UsPricePanel:
        self.requests.append((start, end, ",".join(sorted(symbols))[:40]))
        return self.panel()


def _fill_series(
    panel: _Panel, symbol: str, *, dates: tuple[str, ...], start_close: float, step: float
) -> None:
    for index, day in enumerate(dates):
        panel.put(symbol, day, start_close + step * index)


def _observation_fixture(
    *, members: int = 60, observation_index: int = 80, price_level: float = 100.0
) -> tuple[_Panel, tuple[usdg.UsUniverseMember, ...], str, dict[str, float]]:
    """심볼마다 기울기가 다른 등차 series + 시총. 시총은 KR 임계(300억원)도 넘게 잡는다 —
    같은 fixture 로 두 시장을 나란히 돌리는 파리티 테스트가 있기 때문이다."""
    panel = _Panel()
    observation_date = CALENDAR[observation_index]
    window = CALENDAR[: observation_index + 1]
    universe: list[usdg.UsUniverseMember] = []
    caps: dict[str, float] = {}
    for index in range(members):
        symbol = _us_symbol(index)
        universe.append(usdg.UsUniverseMember(symbol=symbol, exchange="NASDAQ"))
        caps[symbol] = 5.0e10 + index * 1.0e9
        _fill_series(
            panel,
            symbol,
            dates=window,
            start_close=price_level,
            step=price_level * 0.0001 * (index + 1),
        )
    return panel, tuple(universe), observation_date, caps


def _extend_for_settlement(
    panel: _Panel,
    symbols,
    observation_date: str,
    *,
    entry_ratio: float = 1.1,
    target: float = 0.10,
) -> None:
    """관측일 이후 진입/종료 봉을 심는다 — 진입 시가 = 관측 종가 x ``entry_ratio``,
    종료 종가 = 진입 시가 x (1+target). 계단은 |log| < 0.4 라 CA 가드에 걸리지 않는다."""
    index = CALENDAR.index(observation_date)
    entry_open_date, exit_date = CALENDAR[index + 1], CALENDAR[index + 21]
    for symbol in symbols:
        close = panel.bars[symbol][observation_date].close
        entry_open = close * entry_ratio
        panel.put(symbol, entry_open_date, entry_open, open_=entry_open)
        for fill in CALENDAR[index + 2: index + 21]:
            panel.put(symbol, fill, entry_open)
        panel.put(symbol, exit_date, entry_open * (1.0 + target), open_=entry_open)


def _build(
    panel: _Panel,
    universe,
    observation_date: str,
    caps: dict[str, float],
    *,
    membership_as_of: str | None = None,
    contract: usdg.UsStockDirectionGradeContract = usdg.CONTRACT,
) -> usdg.UsObservation:
    return usdg.build_us_observation(
        observation_date,
        calendar=CALENDAR,
        universe=universe,
        panel_factory=panel.factory,
        market_cap_usd=caps,
        membership_as_of=observation_date if membership_as_of is None else membership_as_of,
        market_cap_as_of="20260901",
        contract=contract,
    )


# ══════════════════════════════════════════════════════════════════════════════════════
# 1. 커널 공유 락 (KR/US 가 같은 계산을 돈다)
# ══════════════════════════════════════════════════════════════════════════════════════


def test_both_markets_bind_the_same_kernel_objects():
    """두 시장이 **같은 함수 객체**를 쓴다 — 사본이 생기면 여기서 먼저 빨개진다."""
    assert sdg.winsorized_zscores is kernel.winsorized_zscores
    assert sdg.bucket_labels is kernel.bucket_labels
    assert sdg.newey_west_t is kernel.newey_west_t
    assert sdg.month_end_observation_dates is kernel.month_end_observation_dates
    assert usdg.month_end_observation_dates is kernel.month_end_observation_dates
    assert sdg.ObservationSettlement is kernel.ObservationSettlement
    assert usdg.ObservationSettlement is kernel.ObservationSettlement
    assert sdg.ArmResult is kernel.ArmResult is usdg.ArmResult
    assert sdg.StockDirectionGradeError is kernel.DirectionGradeError
    assert usdg.UsStockDirectionGradeError is kernel.DirectionGradeError
    assert issubclass(sdg.StockDirectionGradeContract, kernel.DirectionGradeContract)
    assert issubclass(usdg.UsStockDirectionGradeContract, kernel.DirectionGradeContract)


def test_shared_prior_is_identical_across_markets():
    """미장 계약은 KR 축을 **그대로 옮긴 prior** 다(미장 데이터를 보고 고른 것이 아니다)."""
    kr, us = sdg.CONTRACT, usdg.CONTRACT
    assert us.features == kr.features
    assert (us.winsor_z_limit, us.grade_buckets, us.size_buckets) == (
        kr.winsor_z_limit,
        kr.grade_buckets,
        kr.size_buckets,
    )
    assert (us.min_cross_section, us.horizon_days, us.basis) == (
        kr.min_cross_section,
        kr.horizon_days,
        kr.basis,
    )
    assert (us.observation_unit, us.min_observations, us.min_abs_t, us.newey_west_lag) == (
        kr.observation_unit,
        kr.min_observations,
        kr.min_abs_t,
        kr.newey_west_lag,
    )
    assert (us.net_excess_bucket, us.net_excess_control) == (
        kr.net_excess_bucket,
        kr.net_excess_control,
    )
    assert us.revision != kr.revision  # 시장별 축이라 revision 은 갈린다


def test_same_inputs_give_the_same_grades_in_both_markets():
    """같은 가격·같은 시총이면 KR/US 가 **같은 등급 배정**을 낸다(계산 이원화 0 의 값 증명)."""
    panel, universe, observation_date, caps = _observation_fixture()
    us_observation = _build(panel, universe, observation_date, caps)

    # 같은 series 를 KR 심볼 규약(6자리 숫자·끝자리 0)으로 옮겨 심는다.
    mapping = {member.symbol: f"{index:05d}0" for index, member in enumerate(universe)}
    kr_bars = {
        mapping[symbol]: rows for symbol, rows in panel.bars.items() if symbol in mapping
    }

    def kr_lookup(start: str, end: str, ticker: str) -> tuple[DailyBar, ...]:
        rows = kr_bars.get(ticker, {})
        return tuple(bar for day, bar in sorted(rows.items()) if start <= day <= end)

    def kr_values(_date: str, symbol: str) -> tuple[float, float]:
        source = next(key for key, value in mapping.items() if value == symbol)
        return 1.0e9, caps[source]

    kr_observation = sdg.build_observation(
        observation_date,
        calendar=CALENDAR,
        universe=tuple(sdg.UniverseMember(symbol=code) for code in mapping.values()),
        price_lookup=kr_lookup,
        official_values=kr_values,
        membership_as_of=observation_date,
    )
    assert len(kr_observation.rows) == len(us_observation.rows) == len(universe)
    kr_by_symbol = {row.symbol: row for row in kr_observation.rows}
    for row in us_observation.rows:
        twin = kr_by_symbol[mapping[row.symbol]]
        assert (row.grade, row.size_bucket) == (twin.grade, twin.size_bucket)
        assert row.score == pytest.approx(twin.score, abs=1e-12)


def test_vocabulary_is_one_string_across_kernel_and_both_markets():
    """어휘 분기 락 — 커널과 두 시장 모듈이 같은 문자열을 쓴다(사본이 갈리면 실패)."""
    from stockbot.learning import us_core_screen_forward as us_forward
    from stockbot.learning.measurement import core_screen_forward as kr_forward

    assert kernel.BASIS_NEXT_OPEN_TO_CLOSE == kr_forward.BASIS_NEXT_OPEN_TO_CLOSE
    assert kernel.BASIS_NEXT_OPEN_TO_CLOSE == us_forward.BASIS_NEXT_OPEN_TO_CLOSE
    assert (kernel.STATUS_MEASURED, kernel.STATUS_PENDING) == (
        kr_forward.STATUS_MEASURED,
        kr_forward.STATUS_PENDING,
    )
    assert (kernel.STATUS_MEASURED, kernel.STATUS_PENDING) == (
        us_forward.STATUS_MEASURED,
        us_forward.STATUS_PENDING,
    )
    assert kernel.DROP_CORPORATE_ACTION == kr_forward.DROP_CORPORATE_ACTION
    assert kernel.DROP_BAD_PRICE == kr_forward.DROP_BAD_PRICE
    assert kernel.DROP_NO_ENTRY_BAR == kr_forward.DROP_NO_ENTRY_BAR
    assert kernel.DROP_NO_EXIT_BAR == kr_forward.DROP_NO_EXIT_BAR
    assert kernel.DROP_NO_NEXT_OPEN == kr_forward.DROP_NO_NEXT_OPEN


@pytest.mark.parametrize(
    "series, expected_reason",
    [
        ((), kernel.DROP_CORPORATE_ACTION),
        ((("20260101", 100.0, 100.0),), kernel.DROP_NO_EXIT_BAR),
        ((("20260103", 100.0, 100.0),), kernel.DROP_NO_ENTRY_BAR),
        (
            (("20260101", 100.0, 100.0), ("20260103", 110.0, 110.0)),
            f"{kernel.BASIS_NEXT_OPEN_TO_CLOSE}:{kernel.DROP_NO_NEXT_OPEN}",
        ),
        (
            (
                ("20260101", 0.0, 0.0),
                ("20260102", 100.0, 100.0),
                ("20260103", 110.0, 110.0),
            ),
            kernel.DROP_BAD_PRICE,
        ),
    ],
)
def test_kernel_forward_measure_matches_the_kr_primitive(series, expected_reason):
    """커널 측정기 == KR ``measure_symbol_forward`` 의 NEXT_OPEN 팔(분기·어휘·값 전부)."""
    bars = tuple(
        DailyBar(date=day, open=o, high=max(o, c), low=min(o, c), close=c, volume=1.0)
        for day, o, c in series
    )
    value, reasons = kernel.measure_forward_next_open_to_close(
        bars, entry_date="20260101", next_date="20260102", exit_date="20260103"
    )
    assert value is None
    assert reasons == (expected_reason,)

    twin = measure_symbol_forward(
        "X",
        entry_date="20260101",
        next_date="20260102",
        exit_date="20260103",
        price_lookup=lambda _s, _e, _t: bars,
    )
    assert twin.returns.get(kernel.BASIS_NEXT_OPEN_TO_CLOSE) is None
    assert expected_reason in twin.reasons


def test_kernel_forward_measure_matches_the_kr_primitive_on_a_measured_case():
    bars = tuple(
        DailyBar(date=day, open=o, high=max(o, c), low=min(o, c), close=c, volume=1.0)
        for day, o, c in (
            ("20260101", 90.0, 100.0),
            ("20260102", 105.0, 108.0),
            ("20260103", 110.0, 126.0),
        )
    )
    value, reasons = kernel.measure_forward_next_open_to_close(
        bars, entry_date="20260101", next_date="20260102", exit_date="20260103"
    )
    twin = measure_symbol_forward(
        "X",
        entry_date="20260101",
        next_date="20260102",
        exit_date="20260103",
        price_lookup=lambda _s, _e, _t: bars,
    )
    assert reasons == ()
    assert value == pytest.approx(twin.returns[kernel.BASIS_NEXT_OPEN_TO_CLOSE])
    assert value == pytest.approx(126.0 / 105.0 - 1.0)


# ══════════════════════════════════════════════════════════════════════════════════════
# 2. 계약 동결
# ══════════════════════════════════════════════════════════════════════════════════════


def test_contract_dict_is_frozen_field_by_field():
    assert usdg.CONTRACT.to_dict() == {
        "revision": "usdg.r2",
        "features": [
            {"name": "mom_63", "lookback_sessions": 63, "weight": -1.0},
            {"name": "mom_21", "lookback_sessions": 21, "weight": -1.0},
            {"name": "rev_5", "lookback_sessions": 5, "weight": -1.0},
        ],
        "winsor_z_limit": 3.0,
        "grade_buckets": 5,
        "size_buckets": 5,
        "min_cross_section": 50,
        "min_market_cap_usd": 300_000_000.0,
        "min_turnover_usd": 10_000_000.0,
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
        "round_trip_cost_model": "stockbot.markets.us.us_cost_model.UsCostModel",
        "round_trip_cost_price_basis": "TOP_BUCKET_MEDIAN_ENTRY_OPEN",
        "round_trip_cost_market_entry": True,
        "round_trip_cost_market_exit": True,
        "commission_rate_pct": 0.25,
        "sec_fee_rate_pct": 0.00206,
        "taf_per_share_usd": 0.000195,
        "slippage_bps": 5.0,
        "weight": 0.0,
    }


def test_r1_stays_readable_and_differs_from_r2_in_exactly_one_axis():
    """구 ``usdg.r1`` 은 **판독 락**이다 — 원장에 남은 r1 관측을 재구성할 수 있어야 하고, r2 와
    다른 것은 시총 하한 하나여야 한다(다른 축이 같이 움직였으면 두 revision 은 비교 불가다)."""
    r1 = usdg.UsStockDirectionGradeContract(
        revision="usdg.r1", min_market_cap_usd=usdg.US_MEASUREMENT_MIN_MARKET_CAP_USD_R1
    )
    r1_dict, r2_dict = r1.to_dict(), usdg.CONTRACT.to_dict()
    assert r1_dict["revision"] == "usdg.r1"
    assert r1_dict["min_market_cap_usd"] == 0.0
    assert r2_dict["revision"] == "usdg.r2"
    assert r2_dict["min_market_cap_usd"] == 300_000_000.0
    assert r1_dict.keys() == r2_dict.keys()
    assert {
        key for key in r1_dict if r1_dict[key] != r2_dict[key]
    } == {"revision", "min_market_cap_usd"}


def test_a_revision_label_cannot_carry_a_different_universe_floor():
    """같은 revision 라벨로 다른 임계를 쓰면 원장 행이 거짓말을 한다 — 생성 시점에 막는다."""
    with pytest.raises(usdg.UsStockDirectionGradeError):
        usdg.UsStockDirectionGradeContract(revision="usdg.r1")          # r1 라벨 + r2 임계
    with pytest.raises(usdg.UsStockDirectionGradeError):
        usdg.UsStockDirectionGradeContract(min_market_cap_usd=0.0)      # r2 라벨 + r1 임계
    with pytest.raises(usdg.UsStockDirectionGradeError):
        usdg.UsStockDirectionGradeContract(min_turnover_usd=5.0e6)      # r2 라벨 + 다른 거래대금
    assert usdg.FROZEN_UNIVERSE_FLOORS["usdg.r2"] == (300_000_000.0, 10_000_000.0)
    # 등재되지 않은 라벨(테스트 전용)은 잠그지 않는다 — 실제 원장 라벨만 대상이다.
    assert usdg.UsStockDirectionGradeContract(
        revision="usdg.test", min_market_cap_usd=1.0
    ).min_market_cap_usd == 1.0


def test_ledger_terms_rebuild_carries_the_row_revision_not_the_current_label():
    """구 r1 행으로 만든 계약 객체는 **자기가 r1 이라고 말한다**(재구성물의 라벨 위조 금지)."""
    r1 = usdg.UsStockDirectionGradeContract(
        revision="usdg.r1", min_market_cap_usd=usdg.US_MEASUREMENT_MIN_MARKET_CAP_USD_R1
    )
    rebuilt = usdg.contract_from_ledger_terms(r1.to_dict())
    assert rebuilt.revision == "usdg.r1"
    assert rebuilt.min_market_cap_usd == 0.0
    assert rebuilt.cost_terms() == r1.cost_terms()


def test_contract_rates_come_from_the_us_cost_ssot():
    from stockbot.markets.us.us_cost_model import DEFAULT_US_COST

    assert usdg.CONTRACT.cost_model == DEFAULT_US_COST


def test_contract_rejects_weight_promotion_and_axis_drift():
    with pytest.raises(usdg.UsStockDirectionGradeError):
        usdg.UsStockDirectionGradeContract(weight=0.1)
    with pytest.raises(usdg.UsStockDirectionGradeError):
        usdg.UsStockDirectionGradeContract(basis="CLOSE_TO_CLOSE")
    with pytest.raises(usdg.UsStockDirectionGradeError):
        usdg.UsStockDirectionGradeContract(cost_price_basis="MEAN_ENTRY_OPEN")
    with pytest.raises(usdg.UsStockDirectionGradeError):
        usdg.UsStockDirectionGradeContract(min_turnover_usd=-1.0)
    with pytest.raises(usdg.UsStockDirectionGradeError):
        usdg.UsStockDirectionGradeContract(features=(("mom_21", 21, -1.0), ("mom_21", 63, -1.0)))


def test_ledger_contract_without_the_frozen_cost_axis_is_fail_loud():
    """구 스키마 행을 **현재 요율로 조용히 정산하지 않는다**(사후 선택 차단)."""
    terms = dict(usdg.CONTRACT.to_dict())
    del terms["taf_per_share_usd"]
    with pytest.raises(usdg.UsStockDirectionGradeError):
        usdg.contract_from_ledger_terms(terms)


def test_ledger_contract_rebuild_reproduces_the_frozen_rates():
    rebuilt = usdg.contract_from_ledger_terms(usdg.CONTRACT.to_dict())
    assert rebuilt.cost_terms() == usdg.CONTRACT.cost_terms()


# ══════════════════════════════════════════════════════════════════════════════════════
# 3. 멤버십 · 유니버스
# ══════════════════════════════════════════════════════════════════════════════════════


@pytest.mark.parametrize(
    "symbol, expected",
    [("AAPL", True), ("A", True), ("BRK.A", False), ("BRK-A", False), ("", False),
     ("aapl", False), ("SPY1", False)],
)
def test_class_shares_and_non_common_symbols_are_excluded(symbol: str, expected: bool):
    assert usdg.is_us_common_stock(symbol) is expected


def test_class_shares_are_dropped_with_their_own_reason():
    panel, universe, observation_date, caps = _observation_fixture()
    window = CALENDAR[: CALENDAR.index(observation_date) + 1]
    _fill_series(panel, "BRK.A", dates=window, start_close=100.0, step=0.5)
    caps["BRK.A"] = 9.0e11
    observation = _build(
        panel, (*universe, usdg.UsUniverseMember(symbol="BRK.A")), observation_date, caps
    )
    assert observation.excluded[usdg.EXCLUDE_NOT_COMMON_STOCK] == 1
    assert all(row.symbol != "BRK.A" for row in observation.rows)


def test_thin_turnover_and_missing_cap_drop_with_distinct_reasons():
    panel, universe, observation_date, caps = _observation_fixture()
    window = CALENDAR[: CALENDAR.index(observation_date) + 1]
    thin, capless = _us_symbol(900), _us_symbol(901)
    for symbol in (thin, capless):
        for day in window:
            panel.put(symbol, day, 100.0)
    # thin: 종가x거래량이 하한 미만이 되도록 거래량을 낮춘다.
    panel.bars[thin][observation_date] = DailyBar(
        date=observation_date, open=100.0, high=100.0, low=100.0, close=100.0, volume=1.0
    )
    caps[thin] = 5.0e9
    observation = _build(
        panel,
        (
            *universe,
            usdg.UsUniverseMember(symbol=thin),
            usdg.UsUniverseMember(symbol=capless),
        ),
        observation_date,
        caps,
    )
    assert observation.excluded[usdg.EXCLUDE_BELOW_UNIVERSE_FLOOR] == 1
    assert observation.excluded[usdg.EXCLUDE_NO_MARKET_CAP] == 1
    assert {thin, capless}.isdisjoint({row.symbol for row in observation.rows})


def test_micro_cap_drops_under_r2_but_was_in_universe_under_r1():
    """``usdg.r2`` 의 시총 하한 3e8 이 실제로 유니버스를 자르는가 — r1 계약으로 같은 입력을
    돌리면 그 종목이 그대로 들어온다(하한이 값을 하고 있다는 증명 · owner 결정의 실효 확인)."""
    panel, universe, observation_date, caps = _observation_fixture()
    window = CALENDAR[: CALENDAR.index(observation_date) + 1]
    micro, small = _us_symbol(910), _us_symbol(911)
    for symbol in (micro, small):
        _fill_series(panel, symbol, dates=window, start_close=100.0, step=0.2)
    caps[micro] = 2.5e8          # 하한 바로 아래(마이크로캡)
    caps[small] = 3.5e8          # 하한 바로 위(스몰캡 — 범위는 넓게 유지한다)
    members = (
        *universe,
        usdg.UsUniverseMember(symbol=micro),
        usdg.UsUniverseMember(symbol=small),
    )
    r2 = _build(panel, members, observation_date, caps)
    r1 = _build(
        panel,
        members,
        observation_date,
        caps,
        contract=usdg.UsStockDirectionGradeContract(
            revision="usdg.r1", min_market_cap_usd=usdg.US_MEASUREMENT_MIN_MARKET_CAP_USD_R1
        ),
    )
    r2_symbols = {row.symbol for row in r2.rows}
    r1_symbols = {row.symbol for row in r1.rows}
    assert micro not in r2_symbols and small in r2_symbols
    assert {micro, small} <= r1_symbols
    assert len(r1.rows) - len(r2.rows) == 1
    assert r2.excluded[usdg.EXCLUDE_BELOW_UNIVERSE_FLOOR] == 1
    assert usdg.EXCLUDE_BELOW_UNIVERSE_FLOOR not in r1.excluded
    # 시총이 **없는** 종목은 두 계약 모두에서 같은 사유로 빠진다(하한과 결측은 다른 사실이다).
    assert usdg.EXCLUDE_NO_MARKET_CAP not in r2.excluded


def test_backfilled_membership_is_stamped_not_hidden():
    panel, universe, observation_date, caps = _observation_fixture()
    observation = _build(panel, universe, observation_date, caps, membership_as_of="20260905")
    assert observation.membership_basis == usdg.MEMBERSHIP_BACKFILLED
    record = observation.to_record(registered_at_utc="2026-09-06T00:00:00+00:00")
    assert record["membership_basis"] == usdg.MEMBERSHIP_BACKFILLED
    assert record["market_cap_source"] == usdg.MARKET_CAP_SOURCE_SCREENER_SNAPSHOT
    assert record["market"] == "US"

    pit = _build(panel, universe, observation_date, caps)
    assert pit.membership_basis == usdg.MEMBERSHIP_PIT


def test_turnover_lineage_is_the_bar_approximation_not_official_consideration():
    panel, universe, observation_date, caps = _observation_fixture()
    observation = _build(panel, universe, observation_date, caps)
    assert {row.turnover_source for row in observation.rows} == {usdg.TURNOVER_SOURCE_US_BAR}


# ══════════════════════════════════════════════════════════════════════════════════════
# 4. look-ahead 잠금
# ══════════════════════════════════════════════════════════════════════════════════════


def test_decision_moment_is_us_regular_close_in_utc():
    """16:00 ET 정규장 종료 = 그날 일봉 확정. DST 를 고정 offset 으로 굳히지 않는다."""
    # 2026-07-31 16:00 EDT(UTC-4) = 20:00Z · 2026-01-30 16:00 EST(UTC-5) = 21:00Z
    assert usdg.decision_moment_utc("20260731") == "2026-07-31T20:00:00+00:00"
    assert usdg.decision_moment_utc("20260130") == "2026-01-30T21:00:00+00:00"
    # KR 자매는 15:30 KST = 06:30Z — 한 규약을 두 시장에 쓰면 진입일이 통째로 밀린다.
    assert sdg.decision_moment_utc("20260731") == "2026-07-31T06:30:00+00:00"


def test_feature_window_never_reaches_past_the_observation_date():
    panel, universe, observation_date, caps = _observation_fixture()
    _build(panel, universe, observation_date, caps)
    index = CALENDAR.index(observation_date)
    expected_start = CALENDAR[index - usdg.CONTRACT.max_lookback]
    assert panel.requests, "패널 생산자가 호출되지 않았다 — 감사 자체가 무효"
    for start, end, _symbols in panel.requests:
        assert start == expected_start
        assert end == observation_date


def test_future_bars_do_not_change_the_grades():
    """뮤테이션 잠금 — 관측일 **이후** 봉을 심어도 등급 지문이 byte-동일해야 한다."""
    panel, universe, observation_date, caps = _observation_fixture()
    before = _build(panel, universe, observation_date, caps).fingerprint
    index = CALENDAR.index(observation_date)
    for member in universe:
        for future in CALENDAR[index + 1: index + 30]:
            panel.put(member.symbol, future, 9_999.0)
    after = _build(panel, universe, observation_date, caps).fingerprint
    assert before == after


def test_entry_price_is_the_first_open_after_the_us_close():
    """진입가 = 결정(16:00 ET) 이후 처음 열리는 세션의 **시가**. 관측 종가로 재면 값이 달라진다."""
    panel, universe, observation_date, caps = _observation_fixture()
    observation = _build(panel, universe, observation_date, caps)
    index = CALENDAR.index(observation_date)
    _extend_for_settlement(panel, [member.symbol for member in universe], observation_date)
    settlement, _names = usdg.settle_us_observation(
        _ledger_row(observation),
        calendar=CALENDAR,
        panel=panel.panel(),
        previous_top_bucket=None,
        contract=usdg.CONTRACT,
    )
    assert settlement.status == kernel.STATUS_MEASURED
    assert settlement.entry_open_date == CALENDAR[index + 1]
    assert settlement.exit_date == CALENDAR[index + 21]
    # 진입 시가 = 관측 종가 x 1.1 · 종료 종가 = 진입 시가 x 1.1 -> +10%.
    # 관측 종가를 진입가로 썼다면 +21% 가 나온다(그 값이 아님을 함께 잠근다).
    assert settlement.grade_mean_return["Q5"] == pytest.approx(0.10)
    assert settlement.universe_equal_weight == pytest.approx(0.10)


def _ledger_row(observation: usdg.UsObservation) -> usdg.UsLedgerRow:
    record = observation.to_record(registered_at_utc="2026-09-06T00:00:00+00:00")
    return usdg.UsLedgerRow(
        observation_date=record["observation_date"],
        decision_at_utc=record["decision_at_utc"],
        revision=record["revision"],
        membership_basis=record["membership_basis"],
        contract=record["contract"],
        rows=tuple(record["rows"]),
    )


def test_horizon_not_arrived_stays_pending():
    panel, universe, observation_date, caps = _observation_fixture(observation_index=185)
    observation = _build(panel, universe, observation_date, caps)
    settlement, _names = usdg.settle_us_observation(
        _ledger_row(observation),
        calendar=CALENDAR,
        panel=panel.panel(),
        previous_top_bucket=None,
        contract=usdg.CONTRACT,
    )
    assert settlement.status == kernel.STATUS_PENDING
    assert kernel.PENDING_HORIZON_NOT_ARRIVED in settlement.pending_reason


# ══════════════════════════════════════════════════════════════════════════════════════
# 5. 조정기준(CA) 가드 — 소비자 측
# ══════════════════════════════════════════════════════════════════════════════════════


def test_corporate_action_jump_voids_the_whole_window():
    from stockbot.strategies.us_core_screen import CORPORATE_ACTION_LOG_RETURN_LIMIT

    panel = _Panel()
    for day, close in (("20260101", 100.0), ("20260102", 100.0), ("20260103", 40.0)):
        panel.put("SPLT", day, close)
    for day, close in (("20260101", 100.0), ("20260102", 100.0), ("20260103", 95.0)):
        panel.put("CALM", day, close)
    live = panel.panel()
    assert live.lookup("20260101", "20260103", "SPLT") == ()
    assert len(live.lookup("20260101", "20260103", "CALM")) == 3
    # 창을 점프 이전으로 좁히면 살아난다(부분 구간을 살리는 것이 아니라 창 자체가 다르다).
    assert len(live.lookup("20260101", "20260102", "SPLT")) == 2
    assert CORPORATE_ACTION_LOG_RETURN_LIMIT == 0.4


def test_corporate_action_symbols_drop_with_the_shared_reason():
    panel, universe, observation_date, caps = _observation_fixture()
    index = CALENDAR.index(observation_date)
    # 관측일 하루 전에 -60% 계단을 넣어 창을 무효화한다.
    victim = universe[0].symbol
    panel.put(victim, CALENDAR[index - 1], 1.0)
    observation = _build(panel, universe, observation_date, caps)
    assert observation.excluded[kernel.DROP_CORPORATE_ACTION] == 1
    assert all(row.symbol != victim for row in observation.rows)


def test_ca_guard_reaches_the_settlement_path_too():
    panel, universe, observation_date, caps = _observation_fixture()
    observation = _build(panel, universe, observation_date, caps)
    index = CALENDAR.index(observation_date)
    _extend_for_settlement(panel, [member.symbol for member in universe], observation_date)
    victim = observation.rows[0].symbol
    panel.put(victim, CALENDAR[index + 10], 1.0)  # 정산 창 안의 -99% 계단
    settlement, _names = usdg.settle_us_observation(
        _ledger_row(observation),
        calendar=CALENDAR,
        panel=panel.panel(),
        previous_top_bucket=None,
        contract=usdg.CONTRACT,
    )
    assert settlement.dropped[kernel.DROP_CORPORATE_ACTION] == 1
    assert settlement.measured_n == len(observation.rows) - 1


# ══════════════════════════════════════════════════════════════════════════════════════
# 6. USD 비용은 상수가 아니라 가격의 함수다
# ══════════════════════════════════════════════════════════════════════════════════════


def test_round_trip_cost_rises_as_the_basket_gets_cheaper():
    """주당 정액 TAF — 싼 바스켓의 왕복 비용(%)이 **더 크다**(KR 상수와 다른 지점)."""
    cheap = usdg.CONTRACT.round_trip_cost_pct(2.0)
    rich = usdg.CONTRACT.round_trip_cost_pct(300.0)
    assert cheap > rich
    assert rich == pytest.approx(0.25 * 2 + 0.00206 + 0.000195 / 300.0 * 100.0 + 0.05 * 2)


def _settle_at_price_level(level: float):
    """(정산, 상위 분위 진입 시가 중앙값) — 비용 대표가 규약을 테스트가 직접 재현한다."""
    import statistics

    panel, universe, observation_date, caps = _observation_fixture(price_level=level)
    observation = _build(panel, universe, observation_date, caps)
    _extend_for_settlement(panel, [member.symbol for member in universe], observation_date)
    live = panel.panel()
    settlement, _names = usdg.settle_us_observation(
        _ledger_row(observation),
        calendar=CALENDAR,
        panel=live,
        previous_top_bucket=None,
        contract=usdg.CONTRACT,
    )
    entry_open_date = CALENDAR[CALENDAR.index(observation_date) + 1]
    top = sorted(row.symbol for row in observation.rows if row.grade == "Q5")
    median_open = statistics.median(
        [live.open_price(entry_open_date, symbol) for symbol in top]
    )
    return settlement, median_open


def test_settlement_records_the_price_dependent_cost_it_actually_used():
    """비용이 **상수였다면** 싼 바스켓과 비싼 바스켓의 값이 같아야 한다 — 다르다는 것이 계약이다."""
    cheap, cheap_open = _settle_at_price_level(4.0)
    rich, _rich_open = _settle_at_price_level(400.0)
    assert cheap.status == rich.status == kernel.STATUS_MEASURED
    assert cheap.round_trip_cost_pct > rich.round_trip_cost_pct
    assert cheap.turnover_fraction == 1.0  # 첫 관측 = 전량 신규 매수
    assert cheap.top_bucket_net == pytest.approx(
        cheap.top_bucket_gross - cheap.round_trip_cost_pct / 100.0
    )
    # 대표가 = 상위 분위 진입 시가 중앙값. 그 값으로 계산한 요율과 일치해야 한다.
    assert cheap.round_trip_cost_pct == pytest.approx(
        usdg.CONTRACT.round_trip_cost_pct(cheap_open), rel=1e-9
    )


def test_us_report_carries_the_realized_cost_but_the_kr_report_does_not():
    """비용이 관측마다 다른 시장만 정산 행에 비용을 싣는다(형태 계약)."""
    settlement = kernel.ObservationSettlement(
        observation_date="20260731",
        status=kernel.STATUS_MEASURED,
        membership_basis=kernel.MEMBERSHIP_BACKFILLED,
        round_trip_cost_pct=0.6,
    )
    assert "round_trip_cost_pct" in settlement.to_dict(include_cost=True)
    assert "round_trip_cost_pct" not in settlement.to_dict()


# ══════════════════════════════════════════════════════════════════════════════════════
# 7. 원장 · 2팔 판정 · 어휘 락
# ══════════════════════════════════════════════════════════════════════════════════════


def test_registration_is_append_only_and_idempotent(tmp_path: Path):
    panel, universe, observation_date, caps = _observation_fixture()
    observation = _build(panel, universe, observation_date, caps)
    ledger = tmp_path / "us_grade.jsonl"
    assert usdg.register_observation(
        observation, ledger_path=ledger, registered_at_utc="2026-09-06T00:00:00+00:00"
    )
    assert not usdg.register_observation(
        observation, ledger_path=ledger, registered_at_utc="2026-09-07T00:00:00+00:00"
    )
    rows = usdg.load_ledger(ledger, revision=usdg.CONTRACT.revision)
    assert len(rows) == 1
    assert rows[0].observation_date == observation_date
    assert usdg.registered_observation_dates(ledger, revision="other") == set()


def test_blank_observation_is_not_registered(tmp_path: Path):
    panel, universe, _observation_date, caps = _observation_fixture()
    early = CALENDAR[10]  # 피처 창 미충족
    observation = _build(panel, universe, early, caps)
    assert observation.blank_reason == kernel.BLANK_SHORT_CALENDAR
    ledger = tmp_path / "us_grade.jsonl"
    assert not usdg.register_observation(
        observation, ledger_path=ledger, registered_at_utc="2026-09-06T00:00:00+00:00"
    )
    assert not ledger.exists()


def _synthetic_ledger(
    *,
    months: int,
    ladder_step: float,
    top_edge: float = 0.0,
    contract: usdg.UsStockDirectionGradeContract = usdg.CONTRACT,
    symbol_offset: int = 0,
    panel: _Panel | None = None,
) -> tuple[list[usdg.UsLedgerRow], _Panel]:
    """관측 ``months`` 개의 원장 행 + 그 행들이 정산 때 읽을 패널.

    ``contract`` 와 ``symbol_offset`` 은 **revision 분리** 테스트용이다 — 같은 관측일에 서로 다른
    revision 행이 공존하는 실제 원장(append-only)을 그대로 재현한다.
    """
    panel = panel or _Panel()
    ledger_rows: list[usdg.UsLedgerRow] = []
    for month in range(months):
        observation_date = CALENDAR[3 + month * 5]
        index = CALENDAR.index(observation_date)
        entry_open_date, exit_date = CALENDAR[index + 1], CALENDAR[index + 21]
        rows: list[dict] = []
        for bucket, label in enumerate(kernel.GRADE_LABELS):
            for member in range(3):
                symbol = f"{_us_symbol(symbol_offset + month * 20 + bucket * 3 + member)}"
                jitter = 0.45 * ladder_step * (((month * 7 + bucket * 3 + member) % 5) - 2)
                target = ladder_step * bucket + jitter + (top_edge if label == "Q5" else 0.0)
                rows.append(
                    {
                        "symbol": symbol,
                        "score": float(bucket),
                        "grade": label,
                        "size_bucket": "S3",
                        "market_cap_usd": 5.0e9,
                        "turnover_usd": 5.0e7,
                        "turnover_source": usdg.TURNOVER_SOURCE_US_BAR,
                        "features": {"mom_63": 0.0, "mom_21": 0.0, "rev_5": 0.0},
                    }
                )
                # 계단이 |log| < 0.4 이어야 CA 가드에 걸리지 않는다(진짜 소비자 경로를 탄다).
                panel.put(symbol, observation_date, 100.0, open_=90.0)
                panel.put(symbol, entry_open_date, 110.0, open_=110.0)
                panel.put(symbol, exit_date, 110.0 * (1.0 + target), open_=110.0)
        ledger_rows.append(
            usdg.UsLedgerRow(
                observation_date=observation_date,
                decision_at_utc=usdg.decision_moment_utc(observation_date),
                revision=contract.revision,
                membership_basis=kernel.MEMBERSHIP_BACKFILLED,
                contract=contract.to_dict(),
                rows=tuple(rows),
            )
        )
    return ledger_rows, panel


def _synthetic_report(
    *, months: int, ladder_step: float, top_edge: float = 0.0
) -> usdg.UsStockDirectionGradeReport:
    """관측 ``months`` 개를 만들어 정산(KR 자매 테스트와 같은 합성 규약)."""
    ledger_rows, panel = _synthetic_ledger(
        months=months, ladder_step=ladder_step, top_edge=top_edge
    )
    live = panel.panel()
    return usdg.build_us_report(
        ledger_rows,
        calendar=CALENDAR,
        panel_for=lambda _row, _start, _end: live,
        generated_at_utc="2026-09-06T00:00:00Z",
    )


_R1 = usdg.UsStockDirectionGradeContract(
    revision="usdg.r1", min_market_cap_usd=usdg.US_MEASUREMENT_MIN_MARKET_CAP_USD_R1
)


def _mixed_revision_reports(
    *, months: int = 26
) -> tuple[usdg.UsStockDirectionGradeReport, usdg.UsStockDirectionGradeReport,
           usdg.UsStockDirectionGradeReport]:
    """같은 관측일에 r1·r2 행이 공존하는 원장 → (r2 단독, r1 단독, 섞인 원장의 r2 리포트).

    두 revision 은 사다리 방향을 반대로 둔다 — 합쳐 세면 2팔 수치가 **반드시** 달라지므로
    "섞였는지"가 값으로 드러난다(수치가 우연히 같아 통과하는 일이 없다).
    """
    r2_rows, panel = _synthetic_ledger(months=months, ladder_step=0.004, top_edge=0.05)
    r1_rows, panel = _synthetic_ledger(
        months=months, ladder_step=-0.004, top_edge=-0.05,
        contract=_R1, symbol_offset=4000, panel=panel,
    )
    live = panel.panel()

    def build(rows, contract):
        return usdg.build_us_report(
            rows,
            calendar=CALENDAR,
            panel_for=lambda _row, _start, _end: live,
            generated_at_utc="2026-09-06T00:00:00Z",
            contract=contract,
        )

    return (
        build(r2_rows, usdg.CONTRACT),
        build(r1_rows, _R1),
        build([*r1_rows, *r2_rows], usdg.CONTRACT),
    )


def test_report_settles_only_the_current_revision_and_counts_the_superseded():
    """원장은 append-only 라 r1 관측이 남는다 — 정산은 **현행 revision 만** 집계하고 구 행은
    수만 낸다. 합쳐 세면 유니버스가 다른 관측이 한 시계열이 되어 NW t 가 위조된다."""
    pure_r2, pure_r1, mixed = _mixed_revision_reports()
    assert (mixed.ledger_rows, mixed.superseded_revision_rows) == (26, 26)
    assert (pure_r2.ledger_rows, pure_r2.superseded_revision_rows) == (26, 0)
    # 섞인 원장의 산출 = r2 단독 산출과 **완전히 같다**(팔·판정·정산행 전부).
    assert mixed.to_dict()["arms"] == pure_r2.to_dict()["arms"]
    assert mixed.verdict.to_dict() == pure_r2.verdict.to_dict()
    assert [s.observation_date for s in mixed.settlements] == [
        s.observation_date for s in pure_r2.settlements
    ]
    assert mixed.to_dict()["measured_observations"] == 26
    # 반대 사다리인 r1 은 다른 결론을 낸다 — 그래서 위 항등식이 "섞이지 않았음"의 증거가 된다.
    assert [arm.conclusion for arm in pure_r1.arms] != [arm.conclusion for arm in pure_r2.arms]
    assert pure_r1.verdict.status != pure_r2.verdict.status


def test_the_same_ledger_settles_to_each_revision_when_asked_for_it():
    """구 revision 을 **판독**할 수 있어야 한다 — 같은 파일에서 r1 계약으로 정산하면 r1 표본이
    나오고 r2 행이 superseded 로 세어진다(대칭). 구 관측을 지워서 문제를 없애지 않는다."""
    _pure_r2, pure_r1, _mixed = _mixed_revision_reports()
    r2_rows, panel = _synthetic_ledger(months=26, ladder_step=0.004, top_edge=0.05)
    r1_rows, panel = _synthetic_ledger(
        months=26, ladder_step=-0.004, top_edge=-0.05,
        contract=_R1, symbol_offset=4000, panel=panel,
    )
    live = panel.panel()
    mixed_as_r1 = usdg.build_us_report(
        [*r1_rows, *r2_rows],
        calendar=CALENDAR,
        panel_for=lambda _row, _start, _end: live,
        generated_at_utc="2026-09-06T00:00:00Z",
        contract=_R1,
    )
    assert (mixed_as_r1.ledger_rows, mixed_as_r1.superseded_revision_rows) == (26, 26)
    assert mixed_as_r1.to_dict()["arms"] == pure_r1.to_dict()["arms"]
    assert mixed_as_r1.to_dict()["contract"]["revision"] == "usdg.r1"
    assert mixed_as_r1.to_dict()["contract"]["min_market_cap_usd"] == 0.0


def test_unreadable_or_unlabelled_ledger_rows_are_counted_not_silently_dropped(tmp_path: Path):
    """revision 이 없는(손상) 행도 **superseded 로 세어진다** — 조용히 사라지면 표본 수가 왜
    N 인지 리포트만 보고 설명되지 않는다."""
    ledger = tmp_path / "us_grade.jsonl"
    rows, panel = _synthetic_ledger(months=3, ladder_step=0.004)
    live = panel.panel()
    records = [
        {
            "schema": usdg.US_STOCK_DIRECTION_GRADE_SCHEMA,
            "revision": row.revision,
            "observation_date": row.observation_date,
            "decision_at_utc": row.decision_at_utc,
            "membership_basis": row.membership_basis,
            "contract": dict(row.contract),
            "rows": [dict(item) for item in row.rows],
        }
        for row in rows
    ]
    # revision 키가 빠진 행(구 스키마·부분 기록) 1건.
    records.append(
        {
            "schema": usdg.US_STOCK_DIRECTION_GRADE_SCHEMA,
            "observation_date": "20260101",
            "contract": usdg.CONTRACT.to_dict(),
            "rows": [],
        }
    )
    ledger.write_text(
        "".join(json.dumps(record, ensure_ascii=False) + "\n" for record in records),
        encoding="utf-8",
    )
    loaded = usdg.load_ledger(ledger)
    assert len(loaded) == 4
    report = usdg.build_us_report(
        loaded,
        calendar=CALENDAR,
        panel_for=lambda _row, _start, _end: live,
        generated_at_utc="2026-09-06T00:00:00Z",
    )
    assert (report.ledger_rows, report.superseded_revision_rows) == (3, 1)
    assert report.to_dict()["superseded_revision_rows"] == 1


def test_registration_keeps_both_revisions_for_the_same_observation_date(tmp_path: Path):
    """같은 관측일이라도 revision 이 다르면 **둘 다 남는다**(재등록 차단은 revision 안에서만)."""
    panel, universe, observation_date, caps = _observation_fixture()
    ledger = tmp_path / "us_grade.jsonl"
    r1_observation = _build(panel, universe, observation_date, caps, contract=_R1)
    r2_observation = _build(panel, universe, observation_date, caps)
    stamp = "2026-09-06T00:00:00+00:00"
    assert usdg.register_observation(r1_observation, ledger_path=ledger, registered_at_utc=stamp)
    assert usdg.register_observation(r2_observation, ledger_path=ledger, registered_at_utc=stamp)
    assert not usdg.register_observation(r2_observation, ledger_path=ledger, registered_at_utc=stamp)
    assert usdg.registered_observation_dates(ledger, revision="usdg.r1") == {observation_date}
    assert usdg.registered_observation_dates(ledger, revision="usdg.r2") == {observation_date}
    assert [row.revision for row in usdg.load_ledger(ledger)] == ["usdg.r1", "usdg.r2"]


def test_small_sample_refuses_to_conclude_in_either_arm():
    report = _synthetic_report(months=12, ladder_step=0.004, top_edge=0.05)
    assert [arm.conclusion for arm in report.arms] == [
        kernel.ARM_UNDETECTABLE,
        kernel.ARM_UNDETECTABLE,
    ]
    assert report.verdict.status == kernel.VERDICT_UNDETECTABLE


def test_both_arms_positive_passes_and_backfill_is_counted():
    report = _synthetic_report(months=26, ladder_step=0.004, top_edge=0.05)
    assert {arm.arm: arm.conclusion for arm in report.arms} == {
        kernel.ARM_RANK_IC: kernel.ARM_SIGNIFICANT_POSITIVE,
        kernel.ARM_NET_EXCESS: kernel.ARM_SIGNIFICANT_POSITIVE,
    }
    assert report.verdict.status == kernel.VERDICT_PASS
    payload = report.to_dict()
    assert payload["backfilled_observations"] == payload["measured_observations"] == 26
    assert payload["verdict"]["backfilled_observations"] == 26


def test_rank_ic_alone_cannot_pass():
    report = _synthetic_report(months=26, ladder_step=0.0002)
    conclusions = {arm.arm: arm.conclusion for arm in report.arms}
    assert conclusions[kernel.ARM_RANK_IC] == kernel.ARM_SIGNIFICANT_POSITIVE
    assert conclusions[kernel.ARM_NET_EXCESS] != kernel.ARM_SIGNIFICANT_POSITIVE
    assert report.verdict.status == kernel.VERDICT_FAIL


def test_net_excess_arm_always_reports_tail_risk_and_the_cost_axis():
    report = _synthetic_report(months=26, ladder_step=0.004, top_edge=0.05)
    detail = next(arm for arm in report.arms if arm.arm == kernel.ARM_NET_EXCESS).detail
    for key in (
        "net_max_drawdown_pct",
        "net_max_consecutive_negative",
        "net_worst_observation_pct",
        "net_skew",
        "mean_turnover_fraction",
        "round_trip_cost_model",
        "round_trip_cost_price_basis",
        "taf_per_share_usd",
    ):
        assert key in detail
    assert detail["control"] == kernel.CONTROL_SAME_DATE_UNIVERSE_EQUAL_WEIGHT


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


@pytest.mark.parametrize("module", [usdg, kernel])
def test_modules_emit_no_forecast_vocabulary(module):
    literals = _module_string_literals(Path(module.__file__))
    assert [text for text in literals if any(word in text for word in FORBIDDEN)] == []


def test_report_and_ledger_payloads_carry_grades_only_and_zero_weight():
    report = _synthetic_report(months=26, ladder_step=0.004, top_edge=0.05)
    payload = json.dumps(report.to_dict(), ensure_ascii=False)
    assert [word for word in FORBIDDEN if word in payload] == []
    assert report.to_dict()["contract"]["weight"] == 0.0
    assert all("rows" not in observation for observation in report.to_dict()["observations"])
    assert all(
        "round_trip_cost_pct" in observation
        for observation in report.to_dict()["observations"]
    )

    panel, universe, observation_date, caps = _observation_fixture()
    record = _build(panel, universe, observation_date, caps).to_record(
        registered_at_utc="2026-09-06T00:00:00+00:00"
    )
    assert [word for word in FORBIDDEN if word in json.dumps(record, ensure_ascii=False)] == []
    assert {row["grade"] for row in record["rows"]} <= set(kernel.GRADE_LABELS)
    assert {row["size_bucket"] for row in record["rows"]} <= set(kernel.SIZE_LABELS)
    assert record["contract"]["weight"] == 0.0
    assert record["fingerprint"].startswith("sha256:")


# ══════════════════════════════════════════════════════════════════════════════════════
# 8. 디스크 판독기(멤버십·시총)
# ══════════════════════════════════════════════════════════════════════════════════════


def test_membership_and_cap_readers_are_honest_about_absence(tmp_path: Path):
    assert usdg.load_us_membership(tmp_path / "missing.json") == ((), "")
    assert usdg.load_us_market_caps(tmp_path / "missing.json") == ({}, "")

    master = tmp_path / "us_universe_master.json"
    master.write_text(
        json.dumps(
            {
                "schema_version": "us_universe_master.v1",
                "source_date": "20260905",
                "symbols": [
                    {"symbol": "AAPL", "exchange": "NASDAQ"},
                    {"symbol": "brk.a", "exchange": "NYSE"},
                    {"symbol": "", "exchange": "NYSE"},
                ],
            }
        ),
        encoding="utf-8",
    )
    members, as_of = usdg.load_us_membership(master)
    assert [member.symbol for member in members] == ["AAPL", "BRK.A"]
    assert as_of == "20260905"

    screener = tmp_path / "nasdaq_screener.json"
    screener.write_text(
        json.dumps(
            {
                "fetched_date": "20260905",
                "rows": [
                    {"symbol": "AAPL", "name": "A", "marketCap": "1000.00",
                     "industry": "x", "sector": "Technology"},
                    {"symbol": "SPAC", "name": "S", "marketCap": "0.00",
                     "industry": "", "sector": ""},
                ],
            }
        ),
        encoding="utf-8",
    )
    caps, cap_as_of = usdg.load_us_market_caps(screener)
    assert caps == {"AAPL": 1000.0}  # 0.00 은 없는 시총이지 0 이 아니다
    assert cap_as_of == "20260905"


def test_ledger_symbol_count_is_measured_not_a_default_zero():
    """원장이 그 날 실제로 갖고 있던 유니버스 심볼 수 — 0 을 기본값으로 흘리지 않는다."""
    panel, universe, observation_date, caps = _observation_fixture()
    # 유니버스에는 있지만 원장에 봉이 없는 심볼(상장 전/결측)을 하나 섞는다.
    absent = usdg.UsUniverseMember(symbol=_us_symbol(999))
    record = _build(panel, (*universe, absent), observation_date, caps).to_record(
        registered_at_utc="2026-09-06T00:00:00+00:00"
    )
    assert record["universe"]["master_rows"] == len(universe) + 1
    assert record["universe"]["ledger_symbol_count"] == len(universe)


def test_net_excess_arm_reports_the_cost_it_actually_subtracted():
    """계약 요율만으로 비용을 추정하지 못하게 **실현 왕복 비용 평균**을 함께 낸다."""
    report = _synthetic_report(months=26, ladder_step=0.004, top_edge=0.05)
    detail = next(arm for arm in report.arms if arm.arm == kernel.ARM_NET_EXCESS).detail
    realized = detail["mean_realized_round_trip_cost_pct"]
    assert realized is not None
    # 합성 fixture 의 진입 시가는 110 달러 — 그 가격의 요율과 일치해야 한다.
    assert realized == pytest.approx(usdg.CONTRACT.round_trip_cost_pct(110.0), abs=5e-7)
