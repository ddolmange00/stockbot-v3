"""US-1 미장 횡단면 스크린 — 계약 additive 확장(KR 무회귀) · PIT 게이트 · 등재 규칙 · 주입 금지.

검증 축 네 가지.
  ① **KR 무회귀** — 시장 축 3필드가 붙었어도 KR 행/스냅샷의 생성·직렬화·판독이 이전과 같다
     (KR 행 ``to_dict`` 는 byte-identical, 구 파일에 ``market`` 키가 없어도 읽힌다).
  ② **US 계약** — 축·family 이름표가 시장별로 갈리고 서로의 키를 거부한다.
  ③ **정직성** — filed 가 등재 세션보다 늦은 재무는 쓰지 않고, 결측은 사유와 함께 제외된다.
  ④ **경계** — 이 점수가 미장 스캔·스카우트 랭킹에 주입되지 않는다(import 그래프 잠금).
"""
from __future__ import annotations

import ast
import json
from pathlib import Path

import pytest

from stockbot.markets.us.sources.sec_facts_store import (
    TTM_METHOD_ANNUAL_PLUS_YTD_DIFF,
    UsSecFacts,
)
from stockbot.shared.contracts import core_screen as cs
from stockbot.shared.contracts.daily_bar import DailyBar
from stockbot.strategies.us_core_screen import (
    CORPORATE_ACTION_LOG_RETURN_LIMIT,
    UsCoreScreenParams,
    UsScreenInput,
    build_us_core_screen,
    effective_axis_exposure,
    has_corporate_action_jump,
    intermediate_momentum,
    median_dollar_volume_usd,
    normalize_batch,
    realized_axis_exposure,
    us_axis_values_from_facts,
)

_REPO_ROOT = Path(__file__).resolve().parents[2]
_TRADING_DATE = "2026-08-21"
_PRICE_ASOF = "20260821"
_WINDOW = ("20250820", "20260723")


# ══════════════════════════════════════════════════════════════════════════════════════
# ① KR 무회귀
# ══════════════════════════════════════════════════════════════════════════════════════


def _kr_row(symbol: str, score: float) -> cs.CoreScreenRow:
    return cs.CoreScreenRow(
        symbol=symbol,
        name="종목",
        board="KOSPI",
        sector="반도체",
        sector_code="0131",
        percentile_basis=cs.BASIS_SECTOR,
        sector_group_size=42,
        composite_score=score,
        family_scores=dict.fromkeys(cs.ALL_FAMILIES, 50.0),
        axis_percentiles=dict.fromkeys(cs.ALL_AXES, 50.0),
        axis_values=dict.fromkeys(cs.ALL_AXES, 0.1),
        market_cap_100m=1234,
    )


_KR_ROW_KEYS = {
    "symbol", "name", "board", "sector", "sector_code", "percentile_basis",
    "sector_group_size", "composite_score", "family_scores", "axis_percentiles",
    "axis_values", "market_cap_100m", "median_turnover_krw", "close", "close_date",
    "fiscal_period_end", "months_accumulated", "flags", "blank_reasons",
}


def test_kr_row_serialization_is_unchanged_by_the_us_extension():
    """KR 행 dict 에 시장 축 키가 **새로 끼지 않는다** — 기존 스냅샷 바이트가 그대로다."""
    payload = _kr_row("005930", 88.0).to_dict()
    assert set(payload) == _KR_ROW_KEYS
    assert "market" not in payload and "exchange" not in payload


def test_kr_row_defaults_to_kr_market_and_still_requires_board():
    row = _kr_row("005930", 88.0)
    assert row.market == cs.MARKET_KR and row.exchange == "" and row.market_cap_usd is None
    with pytest.raises(cs.CoreScreenError, match="board"):
        cs.CoreScreenRow(
            symbol="005930", name="n", board="", sector="", sector_code="",
            percentile_basis=cs.BASIS_MARKET, sector_group_size=0, composite_score=1.0,
            family_scores=dict.fromkeys(cs.ALL_FAMILIES, 50.0),
            axis_percentiles=dict.fromkeys(cs.ALL_AXES, 50.0),
            axis_values=dict.fromkeys(cs.ALL_AXES, 0.1),
        )


def test_legacy_kr_row_without_market_key_still_parses():
    payload = _kr_row("005930", 88.0).to_dict()
    payload.pop("market", None)
    restored = cs.CoreScreenRow.from_dict(payload)
    assert restored.market == cs.MARKET_KR and restored.board == "KOSPI"


def test_unknown_market_is_rejected_not_downgraded_to_kr():
    with pytest.raises(cs.CoreScreenError, match="unknown market"):
        cs.axes_for_market("JP")
    with pytest.raises(cs.CoreScreenError, match="unknown market"):
        cs.families_for_market("JP")


# ══════════════════════════════════════════════════════════════════════════════════════
# ② US 계약
# ══════════════════════════════════════════════════════════════════════════════════════


def _us_input(
    symbol: str,
    *,
    sector: str = "Technology",
    seed: float = 0.0,
    momentum: float | None = 0.2,
    cap: float | None = 1e10,
    dollar_volume: float | None = 20e6,
) -> UsScreenInput:
    return UsScreenInput(
        symbol=symbol,
        name=f"{symbol} Inc",
        exchange="NASDAQ",
        sector=sector,
        market_cap_usd=cap,
        earnings_yield=0.02 + seed,
        book_to_price=0.3 + seed,
        gross_profit_to_assets=0.2 + seed,
        operating_cash_flow_to_assets=0.1 + seed,
        momentum_12_1=momentum,
        median_dollar_volume_usd=dollar_volume,
        close=100.0 + seed,
        close_date=_PRICE_ASOF,
        fiscal_period_end="20260630",
        ttm_available=True,
    )


def _build(inputs, **kwargs):
    return build_us_core_screen(
        inputs,
        trading_date=_TRADING_DATE,
        generated_at_utc="2026-08-23T00:00:00+00:00",
        price_asof=_PRICE_ASOF,
        momentum_window=_WINDOW,
        **kwargs,
    )


def _cross_section(count: int = 40, sector: str = "Technology"):
    return [_us_input(f"S{i:03d}", sector=sector, seed=i * 0.001) for i in range(count)]


def test_us_snapshot_uses_us_axis_and_family_labels():
    snapshot = _build(_cross_section())
    assert snapshot.market == cs.MARKET_US
    row = snapshot.rows[0]
    assert set(row.axis_values) == set(cs.US_ALL_AXES)
    assert set(row.family_scores) == set(cs.US_ALL_FAMILIES)
    # KR 의 프록시 이름표는 미장 행에 없다(두 시장을 한 이름으로 뭉개지 않는다).
    assert cs.FAMILY_QUALITY not in row.family_scores
    assert cs.AXIS_ROE not in row.axis_values
    assert row.exchange == "NASDAQ" and row.board == ""
    assert row.market_cap_usd == pytest.approx(1e10) and row.market_cap_100m is None
    assert row.median_dollar_volume_usd == pytest.approx(20e6)
    assert row.months_accumulated == 12  # TTM


def test_us_snapshot_round_trips_through_json():
    snapshot = _build(_cross_section())
    restored = cs.CoreScreenSnapshot.from_dict(json.loads(json.dumps(snapshot.to_dict())))
    assert restored.to_dict() == snapshot.to_dict()
    assert restored.rows[0].market == cs.MARKET_US


def test_snapshot_rejects_rows_from_another_market():
    us_rows = _build(_cross_section()).rows
    with pytest.raises(cs.CoreScreenError, match="market"):
        cs.CoreScreenSnapshot(
            market=cs.MARKET_KR,
            trading_date=_TRADING_DATE,
            generated_at_utc="2026-08-23T00:00:00+00:00",
            price_asof=_PRICE_ASOF,
            value_asof="",
            sector_asof="",
            momentum_window=_WINDOW,
            weights=dict.fromkeys(cs.ALL_FAMILIES, 0.3),
            missing_design_axes=(),
            universe_count=1,
            top_n=1,
            rows=us_rows[:1],
        )


def test_effective_exposure_matches_the_design_intent():
    """US 퀄리티 두 축의 분모가 총자산이라 가격 yield 노출이 KR 1층처럼 부풀지 않는다."""
    exposure = effective_axis_exposure(UsCoreScreenParams().weights)
    assert exposure[cs.EXPOSURE_PRICE_YIELD] == pytest.approx(0.35 / 0.90)
    assert exposure[cs.EXPOSURE_QUALITY_NON_PRICE] == pytest.approx(0.35 / 0.90)
    assert exposure[cs.EXPOSURE_MOMENTUM] == pytest.approx(0.20 / 0.90)
    assert sum(exposure.values()) == pytest.approx(1.0)


def test_design_weight_covered_declares_the_missing_investment_axis():
    snapshot = _build(_cross_section())
    assert snapshot.design_weight_covered == pytest.approx(0.90)
    assert snapshot.missing_design_axes == ("investment_asset_growth_0.10",)


# ══════════════════════════════════════════════════════════════════════════════════════
# ③ 정직성 — PIT · 결측 · basis
# ══════════════════════════════════════════════════════════════════════════════════════


def _facts(**overrides) -> UsSecFacts:
    base = {
        "symbol": "FIX", "cik": 1, "entity_name": "FIX", "currency": "USD",
        "refresh_date": "2026-08-23", "fetched_at_utc": "2026-08-23T00:00:00+00:00",
        "fiscal_period_end": "20260630", "period_filed": "2026-08-05",
        "ttm_method": TTM_METHOD_ANNUAL_PLUS_YTD_DIFF,
        "ttm_revenue": 500.0, "ttm_gross_profit": 200.0, "ttm_net_income": 50.0,
        "ttm_operating_cash_flow": 90.0, "total_assets": 1000.0, "total_equity": 400.0,
    }
    base.update(overrides)
    return UsSecFacts(**base)


def test_pit_gate_drops_financials_filed_after_the_screen_session():
    values, reasons = us_axis_values_from_facts(
        _facts(period_filed="2026-08-24"), market_cap_usd=1e3, trading_date=_TRADING_DATE
    )
    assert all(value is None for value in values.values())
    assert any(r.startswith("financials_filed_after_session:") for r in reasons)


def test_unknown_filed_date_is_treated_as_not_public_yet():
    values, reasons = us_axis_values_from_facts(
        _facts(period_filed=""), market_cap_usd=1e3, trading_date=_TRADING_DATE
    )
    assert all(value is None for value in values.values())
    assert "financials_filed_date_unknown" in reasons


def test_axis_values_use_market_cap_and_assets_as_denominators():
    values, reasons = us_axis_values_from_facts(
        _facts(), market_cap_usd=1000.0, trading_date=_TRADING_DATE
    )
    assert values[cs.US_AXIS_EARNINGS_YIELD] == pytest.approx(0.05)
    assert values[cs.US_AXIS_BOOK_TO_PRICE] == pytest.approx(0.4)
    assert values[cs.US_AXIS_GROSS_PROFIT_TO_ASSETS] == pytest.approx(0.2)
    assert values[cs.US_AXIS_OPERATING_CASH_FLOW_TO_ASSETS] == pytest.approx(0.09)
    assert reasons == []


def test_missing_market_cap_blanks_price_yields_but_keeps_quality():
    values, reasons = us_axis_values_from_facts(
        _facts(), market_cap_usd=None, trading_date=_TRADING_DATE
    )
    assert values[cs.US_AXIS_EARNINGS_YIELD] is None
    assert values[cs.US_AXIS_GROSS_PROFIT_TO_ASSETS] == pytest.approx(0.2)
    assert "market_cap_missing" in reasons


def test_symbols_without_enough_families_are_excluded_with_reasons():
    rows = _cross_section(40)
    orphan = UsScreenInput(
        symbol="ZZZZ", name="Orphan", exchange="NYSE", sector="Technology",
        blank_reasons=("sec_facts_missing",),
    )
    snapshot = _build([*rows, orphan])
    assert "ZZZZ" not in {row.symbol for row in snapshot.rows}
    reasons = {r.symbol: r.reasons for r in snapshot.exclusions}["ZZZZ"]
    assert "sec_facts_missing" in reasons
    assert any(r.startswith("insufficient_families:") for r in reasons)
    assert snapshot.universe_count == 41 and snapshot.ranked_count == 40


def test_small_sector_falls_back_to_market_basis():
    """섹터 표본이 하한 미만이면 산업내 percentile 을 만들지 않고 전시장으로 내려간다."""
    rows = _cross_section(40, sector="Technology")
    rows += [_us_input(f"T{i}", sector="Telecommunications", seed=0.5 + i * 0.01)
             for i in range(3)]
    snapshot = _build(rows)
    by_symbol = {row.symbol: row for row in snapshot.rows}
    assert by_symbol["T0"].percentile_basis == cs.BASIS_MARKET
    assert by_symbol["S000"].percentile_basis == cs.BASIS_SECTOR
    assert by_symbol["S000"].sector_group_size == 40


def test_blank_sector_never_becomes_a_pseudo_industry():
    rows = _cross_section(40)
    rows += [_us_input(f"B{i}", sector="", seed=0.9 + i * 0.01) for i in range(12)]
    snapshot = _build(rows)
    by_symbol = {row.symbol: row for row in snapshot.rows}
    # 빈 섹터 12건은 하한(10)을 넘지만 그룹을 만들지 않는다 — 서로 무관한 종목들이다.
    assert by_symbol["B0"].percentile_basis == cs.BASIS_MARKET
    assert by_symbol["B0"].sector_group_size == 0


def test_normalize_batch_refuses_thin_or_degenerate_cross_sections():
    thin = normalize_batch({f"S{i}": float(i) for i in range(5)}, min_obs=30)
    assert set(thin.values()) == {None}
    flat = normalize_batch({f"S{i}": 1.0 for i in range(40)}, min_obs=30)
    assert set(flat.values()) == {None}
    graded = normalize_batch({f"S{i:03d}": float(i) for i in range(40)}, min_obs=30)
    assert graded["S039"] == pytest.approx(100.0) and graded["S000"] == pytest.approx(0.0)


def test_momentum_only_omits_split_sized_jump_when_caller_enables_diagnostic_guard():
    """가격만으로 기업행동을 단정하지 않되, 명시적 진단 가드는 유지한다.

    재현: 4:1 분할이 창 안에 있으면 100 → 25 로 -75% 점프가 남는다. 가드를 끄면 그 값이 그대로
    모멘텀이 되어 "1년에 -63% 한 종목"이 날조된다.
    """
    split = [
        ("20250820", 100.0), ("20251001", 100.0),
        ("20251002", 25.0),  # 4:1 분할 — 조정기준이 다른 두 파일의 경계
        ("20260723", 37.0),
    ]
    assert has_corporate_action_jump(split) is True
    # 기본: 실제 대형 갭일 수 있으므로 유효 봉을 누락시키지 않는다.
    assert intermediate_momentum(
        split, start_deadline="20250827", end_floor="20260716", min_bars=2,
    ) == pytest.approx(-0.63)
    # 별도 기업행동 증거를 가진 호출자만 진단 가드를 명시적으로 켠다.
    assert intermediate_momentum(
        split, start_deadline="20250827", end_floor="20260716", min_bars=2,
        max_abs_log_return=CORPORATE_ACTION_LOG_RETURN_LIMIT,
    ) is None


def test_momentum_keeps_a_violent_but_explainable_move():
    """실적 서프라이즈성 ±30% 갭은 통과한다 — 가드가 정상 변동을 삼키면 패자·승자가 사라진다."""
    normal = [
        ("20250820", 100.0), ("20251001", 100.0), ("20251002", 72.0), ("20260723", 80.0),
    ]
    assert has_corporate_action_jump(normal) is False
    assert intermediate_momentum(
        normal, start_deadline="20250827", end_floor="20260716", min_bars=2
    ) == pytest.approx(-0.20)


def test_momentum_keeps_a_real_sixty_percent_gap_by_default():
    real_gap = [
        ("20250820", 100.0), ("20251001", 100.0),
        ("20251002", 160.0), ("20260723", 180.0),
    ]
    assert has_corporate_action_jump(real_gap) is True
    assert intermediate_momentum(
        real_gap, start_deadline="20250827", end_floor="20260716", min_bars=2,
    ) == pytest.approx(0.80)


def test_momentum_refuses_when_the_window_anchors_drift():
    series = [("20250820", 100.0), ("20260723", 130.0)]
    assert intermediate_momentum(
        series, start_deadline="20250827", end_floor="20260716", min_bars=2
    ) == pytest.approx(0.30)
    # 시작 앵커가 허용 지연을 넘어 밀리면 계산을 거부한다(가까운 봉으로 대체하지 않는다).
    drifted = [("20251001", 100.0), ("20260723", 130.0)]
    assert intermediate_momentum(
        drifted, start_deadline="20250827", end_floor="20260716", min_bars=2
    ) is None
    # 관측이 최소 봉수에 못 미치면 None.
    assert intermediate_momentum(
        series, start_deadline="20250827", end_floor="20260716", min_bars=180
    ) is None


def test_median_dollar_volume_uses_close_times_volume_and_refuses_thin_history():
    bars = tuple(
        DailyBar(
            date=f"202601{i + 1:02d}", open=float(i + 1), high=float(i + 2),
            low=max(0.5, float(i)), close=float(i + 1), volume=100.0,
        )
        for i in range(5)
    )
    assert median_dollar_volume_usd(bars, min_bars=5) == pytest.approx(300.0)
    assert median_dollar_volume_usd(bars, min_bars=6) is None


def test_thin_us_liquidity_is_a_display_flag_not_a_ranking_input():
    baseline = _cross_section(40)
    before = _build(baseline)
    thin = [
        UsScreenInput(**{
            **vars(row),
            "median_dollar_volume_usd": 5e6 if row.symbol == "S010" else 20e6,
        })
        for row in baseline
    ]
    after = _build(thin)
    before_row = next(row for row in before.rows if row.symbol == "S010")
    after_row = next(row for row in after.rows if row.symbol == "S010")
    assert cs.FLAG_THIN_LIQUIDITY in after_row.flags
    assert after_row.median_dollar_volume_usd == pytest.approx(5e6)
    assert after_row.composite_score == before_row.composite_score
    assert [row.symbol for row in after.rows] == [row.symbol for row in before.rows]


def test_ttm_incomplete_is_flagged_not_silently_ranked():
    rows = _cross_section(40)
    suspect = _us_input("WARN", seed=0.02)
    suspect = UsScreenInput(**{**vars(suspect), "ttm_incomplete": True})
    snapshot = _build([*rows, suspect])
    row = next(r for r in snapshot.rows if r.symbol == "WARN")
    assert cs.FLAG_TTM_INCOMPLETE in row.flags


def test_stale_fiscal_vintage_is_flagged():
    rows = _cross_section(40)
    old = _us_input("OLD", seed=0.03)
    old = UsScreenInput(**{**vars(old), "fiscal_period_end": "20240930"})
    snapshot = _build([*rows, old])
    row = next(r for r in snapshot.rows if r.symbol == "OLD")
    assert cs.FLAG_STALE_FISCAL in row.flags


def test_snapshot_notes_declare_the_untuned_starting_points_and_boundary():
    snapshot = _build(_cross_section())
    joined = " ".join(snapshot.notes)
    assert "미측정 출발점" in joined
    assert "주입 0" in joined
    assert "PIT" in joined


def test_ranking_is_deterministic_for_the_same_inputs():
    rows = _cross_section(40)
    first = _build(rows)
    second = _build(list(reversed(rows)))
    assert [r.symbol for r in first.rows] == [r.symbol for r in second.rows]


def test_duplicate_symbols_fail_loud():
    rows = _cross_section(40)
    with pytest.raises(ValueError, match="duplicate symbols"):
        _build([*rows, rows[0]])


# ══════════════════════════════════════════════════════════════════════════════════════
# ③-b 실현 노출 · basis 정직화 · B/P as-of (2026-08-23 quant 감사 A3·A4·A14)
# ══════════════════════════════════════════════════════════════════════════════════════


def test_realized_exposure_tells_the_truth_when_momentum_is_absent():
    """A4 — 설계 노출(22.2%)만 실으면 모멘텀 0% 인 단면을 화면이 22% 로 읽는다."""
    rows = [
        UsScreenInput(**{**vars(row), "momentum_12_1": None})
        for row in _cross_section(40)
    ]
    snapshot = _build(rows)

    assert snapshot.effective_axis_exposure[cs.EXPOSURE_MOMENTUM] == pytest.approx(0.20 / 0.90)
    assert snapshot.realized_axis_exposure[cs.EXPOSURE_MOMENTUM] == 0.0
    assert snapshot.realized_axis_exposure[cs.EXPOSURE_PRICE_YIELD] == pytest.approx(0.5)
    assert snapshot.realized_axis_exposure[cs.EXPOSURE_QUALITY_NON_PRICE] == pytest.approx(0.5)
    assert sum(snapshot.realized_axis_exposure.values()) == pytest.approx(1.0)
    assert snapshot.family_row_counts == {"value": 40, "quality": 40, "momentum": 0}
    # 임계 초과 결측은 notes 에 **강제** 각인된다(조용한 왜곡 금지).
    assert any("모멘텀 축 결측률 100.0%" in note for note in snapshot.notes)


def test_realized_exposure_matches_the_design_when_every_axis_is_present():
    # 기본 픽스처는 모멘텀이 전원 동률(=변별 불가 → percentile None)이라 실현 노출이 0 이다.
    # 여기서는 모멘텀을 실제로 분산시켜 "전 축 생존" 단면을 만든다.
    rows = [
        UsScreenInput(**{**vars(row), "momentum_12_1": 0.1 + index * 0.01})
        for index, row in enumerate(_cross_section(40))
    ]
    snapshot = _build(rows)
    assert snapshot.family_row_counts == {"value": 40, "quality": 40, "momentum": 40}
    assert snapshot.realized_axis_exposure == pytest.approx(
        dict(snapshot.effective_axis_exposure)
    )
    assert not any("모멘텀 축 결측률" in note for note in snapshot.notes)


def test_realized_exposure_of_an_empty_cross_section_is_zero_not_the_design_value():
    assert realized_axis_exposure({}, UsCoreScreenParams().weights, []) == dict.fromkeys(
        cs.ALL_EXPOSURES, 0.0
    )


def test_partial_axis_fallback_is_not_reported_as_pure_sector_basis():
    """A14 — 축 하나만 전시장으로 폴백해도 그 행은 "산업내에서 쟀다"가 아니다."""
    rows = _cross_section(40)
    # 이 섹터 전원의 OCF/A 를 동률로 만들면 그 축만 섹터 분포가 변별 불가 → 전시장 폴백.
    rows = [
        UsScreenInput(**{**vars(row), "operating_cash_flow_to_assets": 0.1})
        for row in rows
    ]
    rows += [
        _us_input(f"O{i}", sector="Energy", seed=0.4 + i * 0.01) for i in range(30)
    ]
    snapshot = _build(rows)
    by_symbol = {row.symbol: row for row in snapshot.rows}

    row = by_symbol["S000"]
    assert row.percentile_basis == cs.BASIS_SECTOR_WITH_MARKET_FALLBACK
    assert any(
        r.startswith("axis_market_fallback:") for r in row.blank_reasons
    )
    # 폴백이 없는 섹터의 행은 그대로 SECTOR 다(무차별 강등 금지).
    assert by_symbol["O0"].percentile_basis == cs.BASIS_SECTOR


def test_book_to_price_carries_its_equity_asof_and_flags_a_newer_balance_sheet():
    """A3 — 손익 앵커보다 새 자기자본으로 만든 B/P 는 값 유지 + 의심 표시."""
    rows = _cross_section(40)
    mixed = _us_input("MIX", seed=0.05)
    mixed = UsScreenInput(**{
        **vars(mixed),
        "fiscal_period_end": "20251231",     # 손익 앵커 = FY2025
        "total_equity_asof": "20260630",     # 자본 = 2026 Q2 재무상태표
        "shares_asof": "20260630",
    })
    snapshot = _build([*rows, mixed])
    row = next(r for r in snapshot.rows if r.symbol == "MIX")

    assert row.total_equity_asof == "20260630" and row.shares_asof == "20260630"
    assert cs.FLAG_BP_EQUITY_NEWER in row.flags
    assert row.axis_values[cs.US_AXIS_BOOK_TO_PRICE] is not None   # 값은 지우지 않는다
    assert row.to_dict()["total_equity_asof"] == "20260630"
    # 앵커와 같은 시점이면 태그가 붙지 않는다.
    assert cs.FLAG_BP_EQUITY_NEWER not in snapshot.rows[0].flags or snapshot.rows[0].symbol == "MIX"


def test_kr_rows_never_gain_the_balance_asof_keys():
    """KR 스냅샷 바이트 불변 — additive 필드는 값이 있을 때만 실린다."""
    assert set(_kr_row("005930", 88.0).to_dict()) == _KR_ROW_KEYS


# ══════════════════════════════════════════════════════════════════════════════════════
# ④ 경계 — 스크린 점수는 스캔·스카우트에 주입되지 않는다
# ══════════════════════════════════════════════════════════════════════════════════════


def _imported_modules(path: Path) -> set[str]:
    tree = ast.parse(path.read_text(encoding="utf-8"), filename=str(path))
    mods: set[str] = set()
    for node in ast.walk(tree):
        if isinstance(node, ast.Import):
            mods.update(alias.name for alias in node.names)
        elif isinstance(node, ast.ImportFrom) and node.module:
            mods.add(node.module)
            mods.update(f"{node.module}.{alias.name}" for alias in node.names)
    return mods


@pytest.mark.parametrize(
    "relative",
    [
        "stockbot/strategies/us_scan.py",
        "stockbot/strategies/us_scout.py",
        "stockbot/strategies/us_candidate_writer.py",
        "stockbot/app/us_scan_runner.py",
    ],
)
def test_scan_path_never_imports_the_core_screen(relative: str):
    """forward edge 측정 전 주입 금지(§G) — 진입·후보 경로가 이 모듈을 몰라야 한다."""
    mods = _imported_modules(_REPO_ROOT / relative)
    assert not any(m.startswith("stockbot.strategies.us_core_screen") for m in mods), relative


def test_core_screen_module_is_pure_and_order_free():
    """producer 는 순수 함수층이다 — 주문·리스크·집행 경로도, 네트워크·쓰기 능력도 없다."""
    mods = _imported_modules(_REPO_ROOT / "stockbot/strategies/us_core_screen.py")
    forbidden_prefixes = (
        "stockbot.execution", "stockbot.risk", "stockbot.entry", "stockbot.position",
        "stockbot.app", "urllib", "httpx", "requests",
        "stockbot.shared.utils.atomic_json",
    )
    offenders = [
        m for m in mods if any(m == p or m.startswith(p + ".") for p in forbidden_prefixes)
    ]
    assert not offenders, offenders
