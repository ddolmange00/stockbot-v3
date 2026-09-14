"""SC-2 core 스크린 forward 측정 — 판정·PENDING·표본 탈락 계약(파일 접촉은 tmp_path).

잠그는 계약:
  · 지평이 **미도래면 PENDING** 이고 사유가 붙는다 — 부분 표본으로 미리 결론 내지 않는다.
  · 대조군은 **순위 중위**이고 상위군과 겹치지 않는다(하위군을 쓰면 상폐·정지로 표본이 스스로
    사라져 생존편향이 결과가 된다).
  · 기준가격 2종을 **같은 종료일**에 대해 낸다: 등재일 종가(신호) vs 익일 시가(실행 가능).
  · 표본에서 빠진 종목은 **사유별로 세어** 남긴다(조용한 소멸 금지).
  · 판정은 등재일~지평일 범위 밖 가격을 **조회조차 하지 않는다**(look-ahead 잠금 — 조회 인자 감사).
"""
from __future__ import annotations

import json

import pytest

from stockbot.learning.measurement import core_screen_forward as fw
from stockbot.shared.contracts import core_screen as cs
from stockbot.shared.contracts.daily_bar import DailyBar
from stockbot.shared.paths import core_screen_forward_path
from stockbot.strategies.ranking.core_screen import CoreScreenParams, ScreenInput, build_core_screen

NOW = "2026-08-04T05:00:00+00:00"
CALENDAR = [f"2026{7 if d <= 31 else 8:02d}{(d if d <= 31 else d - 31):02d}" for d in range(1, 45)]


def _snapshot(count: int = 30, *, top_n: int = 3, price_asof: str = "20260701"):
    """축이 단조 증가하는 합성 유니버스 → 순위가 결정적인 스냅샷."""
    inputs = [
        ScreenInput(
            symbol=f"{i:06d}", name=f"종목{i}", board="KOSPI", sector="유통", sector_code="1011",
            market_cap_100m=1000,
            earnings_yield=0.01 * (count - i), sales_yield=0.1 * (count - i),
            book_to_price=0.1 * (count - i), roe_pct=1.0 * (count - i),
            operating_yield=0.01 * (count - i), momentum_12_7=0.01 * (count - i),
            median_turnover_krw=5e8, close=10_000.0, close_date=price_asof,
        )
        for i in range(count)
    ]
    return build_core_screen(
        inputs, market="KR", trading_date="2026-07-01", generated_at_utc=NOW,
        price_asof=price_asof, momentum_window=("20250721", "20251223"),
        params=CoreScreenParams(top_n=top_n),
    )


class _Prices:
    """날짜별 종가/시가 테이블 + **조회 인자 감사**(look-ahead 잠금용)."""

    def __init__(self, table: dict[str, dict[str, tuple[float, float]]]):
        self._table = table          # {symbol: {date: (open, close)}}
        self.calls: list[tuple[str, str, str]] = []

    def lookup(self, start: str, end: str, symbol: str):
        """인자 순서는 ``MarketOhlcvCache.history_fetch`` 와 동일해야 한다(주입 계약)."""
        self.calls.append((symbol, start, end))
        rows = self._table.get(symbol)
        if rows is None:
            return ()
        return tuple(
            DailyBar(date=d, open=o, high=max(o, c), low=min(o, c), close=c, volume=1000.0)
            for d, (o, c) in sorted(rows.items())
            if start <= d <= end
        )


def _flat_prices(symbols, *, entry="20260701", moves: dict[str, float] | None = None):
    """등재일 종가 100 → 지평일 종가 100*(1+move). 익일 시가는 종가와 같게(갭 0) 둔다."""
    moves = moves or {}
    table: dict[str, dict[str, tuple[float, float]]] = {}
    for symbol in symbols:
        move = moves.get(symbol, 0.0)
        rows: dict[str, tuple[float, float]] = {}
        for i, date in enumerate(CALENDAR):
            if date < entry:
                continue
            price = 100.0 * (1.0 + move * min(i, 20) / 20.0)
            rows[date] = (price, price)
        table[symbol] = rows
    return table


# ══════════════════════════════════════════════════════════════════════════════════════
# 군 구성
# ══════════════════════════════════════════════════════════════════════════════════════


def test_control_group_is_the_middle_slice_and_never_overlaps_the_top():
    snapshot = _snapshot(count=30, top_n=5)
    top, control = fw.select_groups(snapshot)
    assert len(top) == 5
    assert len(control) == 5
    assert not set(top) & set(control)
    ranks = {row.symbol: i for i, row in enumerate(snapshot.rows)}
    assert min(ranks[s] for s in control) > max(ranks[s] for s in top)
    assert max(ranks[s] for s in control) < len(snapshot.rows) - 1  # 최하위군이 아니다


def test_control_group_shrinks_rather_than_overlapping_when_ranked_count_is_small():
    snapshot = _snapshot(count=30, top_n=25)
    top, control = fw.select_groups(snapshot)
    assert not set(top) & set(control)


# ══════════════════════════════════════════════════════════════════════════════════════
# PENDING — 미도래
# ══════════════════════════════════════════════════════════════════════════════════════


def test_horizon_not_yet_reached_is_pending_with_a_reason():
    snapshot = _snapshot()
    prices = _Prices(_flat_prices([r.symbol for r in snapshot.rows]))
    calendar = CALENDAR[: CALENDAR.index("20260701") + 3]
    evaluation = fw.evaluate_snapshot(
        snapshot, calendar=calendar, price_lookup=prices.lookup, horizons=(5, 21)
    )
    assert [h.status for h in evaluation.horizons] == [fw.STATUS_PENDING, fw.STATUS_PENDING]
    assert "미도래" in evaluation.horizons[0].pending_reason
    assert evaluation.horizons[0].cells == ()
    assert prices.calls == []  # 미도래 지평은 가격을 조회조차 하지 않는다


def test_entry_date_outside_the_calendar_is_an_honest_blank_not_a_zero():
    snapshot = _snapshot(price_asof="20250101")
    prices = _Prices({})
    evaluation = fw.evaluate_snapshot(
        snapshot, calendar=CALENDAR, price_lookup=prices.lookup, horizons=(5,)
    )
    assert evaluation.horizons == ()
    assert "판정 불가" in evaluation.blank_reason


# ══════════════════════════════════════════════════════════════════════════════════════
# 판정
# ══════════════════════════════════════════════════════════════════════════════════════


def test_measured_horizon_reports_group_stats_and_the_spread():
    snapshot = _snapshot(count=30, top_n=3)
    top, control = fw.select_groups(snapshot)
    moves = {**dict.fromkeys(top, 0.20), **dict.fromkeys(control, 0.05)}
    prices = _Prices(_flat_prices([r.symbol for r in snapshot.rows], moves=moves))
    evaluation = fw.evaluate_snapshot(
        snapshot, calendar=CALENDAR, price_lookup=prices.lookup, horizons=(20,)
    )
    horizon = evaluation.horizons[0]
    assert horizon.status == fw.STATUS_MEASURED
    top_cell = horizon.cell(fw.BASIS_CLOSE_TO_CLOSE, fw.GROUP_TOP)
    control_cell = horizon.cell(fw.BASIS_CLOSE_TO_CLOSE, fw.GROUP_CONTROL)
    assert top_cell.n == 3
    assert top_cell.mean_return == pytest.approx(0.20)
    assert top_cell.median_return == pytest.approx(0.20)
    assert top_cell.hit_rate == pytest.approx(1.0)
    assert control_cell.mean_return == pytest.approx(0.05)
    assert horizon.spreads()[fw.BASIS_CLOSE_TO_CLOSE]["mean"] == pytest.approx(0.15)


def test_next_open_basis_differs_from_close_basis_when_the_next_day_gaps():
    """실행 가능한 진입가(익일 시가)는 갭만큼 신호 수익과 갈린다 — 보수적이라는 보장은 없다."""
    snapshot = _snapshot(count=30, top_n=1)
    top, _control = fw.select_groups(snapshot)
    symbol = top[0]
    table = _flat_prices([r.symbol for r in snapshot.rows])
    gap_day = CALENDAR[CALENDAR.index("20260701") + 1]
    table[symbol][gap_day] = (120.0, 120.0)   # +20% 갭업 시가
    exit_day = CALENDAR[CALENDAR.index("20260701") + 5]
    table[symbol][exit_day] = (110.0, 110.0)
    prices = _Prices(table)
    horizon = fw.evaluate_snapshot(
        snapshot, calendar=CALENDAR, price_lookup=prices.lookup, horizons=(5,)
    ).horizons[0]
    close_cell = horizon.cell(fw.BASIS_CLOSE_TO_CLOSE, fw.GROUP_TOP)
    open_cell = horizon.cell(fw.BASIS_NEXT_OPEN_TO_CLOSE, fw.GROUP_TOP)
    assert close_cell.mean_return == pytest.approx(0.10)     # 110/100
    assert open_cell.mean_return == pytest.approx(110 / 120 - 1)  # 갭업 후 진입 = 손실


def test_corporate_action_symbols_are_counted_not_silently_dropped():
    """캐시가 비운 구간(미수정 분할)은 표본에서 빠지되 **사유가 세어진다**(생존편향 가시화)."""
    snapshot = _snapshot(count=30, top_n=3)
    top, _control = fw.select_groups(snapshot)
    table = _flat_prices([r.symbol for r in snapshot.rows])
    del table[top[0]]  # lookup 이 빈 시퀀스를 돌려주는 종목
    prices = _Prices(table)
    horizon = fw.evaluate_snapshot(
        snapshot, calendar=CALENDAR, price_lookup=prices.lookup, horizons=(5,)
    ).horizons[0]
    cell = horizon.cell(fw.BASIS_CLOSE_TO_CLOSE, fw.GROUP_TOP)
    assert cell.listed == 3
    assert cell.n == 2
    assert cell.dropped[fw.DROP_CORPORATE_ACTION] == 1


def test_missing_exit_bar_is_reported_as_its_own_reason():
    snapshot = _snapshot(count=30, top_n=3)
    top, _control = fw.select_groups(snapshot)
    table = _flat_prices([r.symbol for r in snapshot.rows])
    exit_day = CALENDAR[CALENDAR.index("20260701") + 5]
    del table[top[0]][exit_day]
    prices = _Prices(table)
    horizon = fw.evaluate_snapshot(
        snapshot, calendar=CALENDAR, price_lookup=prices.lookup, horizons=(5,)
    ).horizons[0]
    cell = horizon.cell(fw.BASIS_CLOSE_TO_CLOSE, fw.GROUP_TOP)
    assert cell.dropped[fw.DROP_NO_EXIT_BAR] == 1
    assert cell.n == 2


def test_empty_group_yields_none_stats_not_zero():
    """표본 0 을 '평균 0%'로 위장하지 않는다."""
    snapshot = _snapshot(count=30, top_n=3)
    prices = _Prices({})
    horizon = fw.evaluate_snapshot(
        snapshot, calendar=CALENDAR, price_lookup=prices.lookup, horizons=(5,)
    ).horizons[0]
    cell = horizon.cell(fw.BASIS_CLOSE_TO_CLOSE, fw.GROUP_TOP)
    assert cell.n == 0
    assert cell.mean_return is None and cell.median_return is None and cell.hit_rate is None
    assert horizon.spreads()[fw.BASIS_CLOSE_TO_CLOSE]["mean"] is None


# ══════════════════════════════════════════════════════════════════════════════════════
# look-ahead 잠금
# ══════════════════════════════════════════════════════════════════════════════════════


def test_measurement_never_requests_prices_beyond_the_horizon_date():
    snapshot = _snapshot(count=30, top_n=3)
    prices = _Prices(_flat_prices([r.symbol for r in snapshot.rows]))
    fw.evaluate_snapshot(
        snapshot, calendar=CALENDAR, price_lookup=prices.lookup, horizons=(5, 21)
    )
    entry = snapshot.price_asof
    allowed_exits = {
        CALENDAR[CALENDAR.index(entry) + 5], CALENDAR[CALENDAR.index(entry) + 21]
    }
    assert prices.calls, "가격 조회가 한 번도 없었다면 이 잠금은 무의미하다"
    for _symbol, start, end in prices.calls:
        assert start == entry, "등재일 이전 가격을 조회하면 진입가 기준이 흔들린다"
        assert end in allowed_exits, f"지평일 밖 가격을 조회했다: {end}"


# ══════════════════════════════════════════════════════════════════════════════════════
# 리포트 · 영속
# ══════════════════════════════════════════════════════════════════════════════════════


def test_report_round_trips_through_disk_and_keeps_pending_visible(tmp_path):
    snapshot = _snapshot()
    prices = _Prices(_flat_prices([r.symbol for r in snapshot.rows]))
    calendar = CALENDAR[: CALENDAR.index("20260701") + 8]
    report = fw.build_forward_report(
        [snapshot], calendar=calendar, price_lookup=prices.lookup,
        generated_at_utc=NOW, horizons=(5, 63),
    )
    path = fw.save_forward_report(report, learning_dir=tmp_path)
    assert path == core_screen_forward_path(tmp_path)
    loaded = fw.read_forward_report(path)
    assert loaded is not None
    assert loaded["schema"] == fw.CORE_SCREEN_FORWARD_SCHEMA
    assert loaded["screen_count"] == 1
    horizons = loaded["evaluations"][0]["horizons"]
    assert [h["status"] for h in horizons] == [fw.STATUS_MEASURED, fw.STATUS_PENDING]
    assert horizons[1]["pending_reason"]


def test_report_reader_rejects_a_foreign_schema(tmp_path):
    path = core_screen_forward_path(tmp_path)
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps({"schema": "something_else"}), encoding="utf-8")
    assert fw.read_forward_report(path) is None


def test_report_reader_returns_none_for_missing_and_corrupt(tmp_path):
    assert fw.read_forward_report(core_screen_forward_path(tmp_path)) is None
    path = core_screen_forward_path(tmp_path)
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text("{not json", encoding="utf-8")
    assert fw.read_forward_report(path) is None


def test_snapshots_are_evaluated_in_screen_date_order(tmp_path):
    first = _snapshot(price_asof="20260701")
    second = build_core_screen(
        [
            ScreenInput(
                symbol=f"{i:06d}", name=f"종목{i}", board="KOSPI", sector="유통",
                sector_code="1011", market_cap_100m=1000,
                earnings_yield=0.01 * i, sales_yield=0.1 * i, book_to_price=0.1 * i,
                roe_pct=1.0 * i, operating_yield=0.01 * i, momentum_12_7=0.01 * i,
            )
            for i in range(30)
        ],
        market="KR", trading_date="2026-07-02", generated_at_utc=NOW,
        price_asof="20260702", momentum_window=("20250721", "20251223"),
        params=CoreScreenParams(top_n=3),
    )
    prices = _Prices(_flat_prices([r.symbol for r in first.rows]))
    report = fw.build_forward_report(
        [second, first], calendar=CALENDAR, price_lookup=prices.lookup,
        generated_at_utc=NOW, horizons=(5,),
    )
    assert [e.screen_date for e in report.evaluations] == ["2026-07-01", "2026-07-02"]


def test_measured_cell_count_reflects_only_measured_horizons():
    snapshot = _snapshot()
    prices = _Prices(_flat_prices([r.symbol for r in snapshot.rows]))
    calendar = CALENDAR[: CALENDAR.index("20260701") + 8]
    report = fw.build_forward_report(
        [snapshot], calendar=calendar, price_lookup=prices.lookup,
        generated_at_utc=NOW, horizons=(5, 21, 63),
    )
    assert report.to_dict()["measured_cell_count"] == 1


def test_snapshot_contract_still_carries_the_symbols_needed_to_rebuild_groups():
    """상위 N 만 저장하면 대조군을 재구성할 수 없다 — 전 종목 행 보관이 계약이다."""
    snapshot = _snapshot(count=30, top_n=3)
    assert snapshot.ranked_count > snapshot.top_n
    restored = cs.CoreScreenSnapshot.from_dict(json.loads(json.dumps(snapshot.to_dict())))
    assert fw.select_groups(restored) == fw.select_groups(snapshot)


# ══════════════════════════════════════════════════════════════════════════════════════
# primary 추정량 — 전 단면 rank-IC · 5분위 (2026-08-04 검수 F16)
# ══════════════════════════════════════════════════════════════════════════════════════


def test_spearman_is_rank_based_and_immune_to_monotone_transforms():
    scores = [1.0, 2.0, 3.0, 4.0, 5.0]
    returns = [0.01, 0.02, 0.03, 0.04, 0.05]
    assert fw.spearman_rank_ic(scores, returns) == pytest.approx(1.0)
    assert fw.spearman_rank_ic(scores, [-r for r in returns]) == pytest.approx(-1.0)
    # 단조 변환(제곱)에 불변 — 점수 크기가 아니라 순서만 본다.
    assert fw.spearman_rank_ic([s**2 for s in scores], returns) == pytest.approx(1.0)


def test_spearman_returns_none_for_degenerate_or_tiny_samples():
    assert fw.spearman_rank_ic([1.0, 2.0], [0.1, 0.2]) is None      # n<3
    assert fw.spearman_rank_ic([1.0, 1.0, 1.0], [0.1, 0.2, 0.3]) is None  # 전부 동률


def test_cross_section_ic_uses_every_ranked_symbol_not_just_two_groups():
    """전 단면 IC 는 등재 전 종목을 쓴다 — 2군 셀(상위/대조 각 3종)보다 표본이 훨씬 크다."""
    snapshot = _snapshot(count=30, top_n=3)
    # 점수 순서대로 수익이 단조 증가하도록(= IC 1.0) 가격을 만든다.
    ranks = {row.symbol: i for i, row in enumerate(snapshot.rows)}
    moves = {s: (len(ranks) - i) * 0.01 for s, i in ranks.items()}
    prices = _Prices(_flat_prices([r.symbol for r in snapshot.rows], moves=moves))
    horizon = fw.evaluate_snapshot(
        snapshot, calendar=CALENDAR, price_lookup=prices.lookup, horizons=(20,)
    ).horizons[0]

    section = horizon.cross_section(fw.BASIS_CLOSE_TO_CLOSE)
    assert section is not None
    assert section.n == 30 and section.listed == 30
    assert section.rank_ic == pytest.approx(1.0)
    assert [q.rank for q in section.quintiles] == [1, 2, 3, 4, 5]
    assert section.quintiles[0].mean_return > section.quintiles[-1].mean_return
    assert section.spread_mean == pytest.approx(
        section.quintiles[0].mean_return - section.quintiles[-1].mean_return
    )
    top_cell = horizon.cell(fw.BASIS_CLOSE_TO_CLOSE, fw.GROUP_TOP)
    assert top_cell.n == 3  # 2군은 참고로 유지


def test_cross_section_reports_negative_ic_honestly():
    snapshot = _snapshot(count=30, top_n=3)
    ranks = {row.symbol: i for i, row in enumerate(snapshot.rows)}
    moves = {s: i * 0.01 for s, i in ranks.items()}  # 점수 낮을수록 더 오름
    prices = _Prices(_flat_prices([r.symbol for r in snapshot.rows], moves=moves))
    section = fw.evaluate_snapshot(
        snapshot, calendar=CALENDAR, price_lookup=prices.lookup, horizons=(20,)
    ).horizons[0].cross_section(fw.BASIS_CLOSE_TO_CLOSE)

    assert section.rank_ic == pytest.approx(-1.0)
    assert section.spread_mean < 0


# ══════════════════════════════════════════════════════════════════════════════════════
# 표본 자격 · 분산 · 탈락 방향 (F19 · F14 · F20)
# ══════════════════════════════════════════════════════════════════════════════════════


def test_groups_exclude_rows_without_an_entry_day_bar():
    """등재일 봉이 없는 행으로 군을 채우면 첫날부터 판정 불가로 표본이 조용히 준다(F19)."""
    snapshot = _snapshot(count=30, top_n=3)
    rows = list(snapshot.rows)
    stripped = [
        cs.CoreScreenRow(**{**row.__dict__, "close": None, "close_date": ""})
        for row in rows[:2]
    ]
    patched = cs.CoreScreenSnapshot(
        **{**snapshot.__dict__, "rows": (*stripped, *rows[2:])}
    )
    eligible, ineligible = fw.eligible_rows(patched)

    assert ineligible == 2
    top, _control = fw.select_groups(patched)
    assert rows[0].symbol not in top and rows[1].symbol not in top
    assert len(top) == 3 and all(s in {r.symbol for r in eligible} for s in top)


def test_cells_carry_dispersion_and_tails():
    snapshot = _snapshot(count=30, top_n=3)
    top, _control = fw.select_groups(snapshot)
    moves = dict(zip(top, [0.30, 0.10, -0.10], strict=True))
    prices = _Prices(_flat_prices([r.symbol for r in snapshot.rows], moves=moves))
    cell = fw.evaluate_snapshot(
        snapshot, calendar=CALENDAR, price_lookup=prices.lookup, horizons=(20,)
    ).horizons[0].cell(fw.BASIS_CLOSE_TO_CLOSE, fw.GROUP_TOP)

    assert cell.sd_return is not None and cell.sd_return > 0
    assert cell.p10_return is not None and cell.p90_return is not None
    assert cell.p10_return <= cell.median_return <= cell.p90_return
    assert cell.median_return == pytest.approx(0.10)   # 평균(0.10)과 달리 꼬리에 안 끌린다


def test_dropped_symbols_report_their_last_observed_direction():
    """지평일 봉이 없어 빠진 종목의 **직전 방향**을 남긴다 — 탈락 편향의 유일한 단서(F20)."""
    snapshot = _snapshot(count=30, top_n=3)
    top, _control = fw.select_groups(snapshot)
    table = _flat_prices([r.symbol for r in snapshot.rows], moves=dict.fromkeys(top, -0.50))
    exit_day = CALENDAR[CALENDAR.index("20260701") + 5]
    for date in [d for d in table[top[0]] if d >= exit_day]:
        del table[top[0]][date]
    prices = _Prices(table)
    cell = fw.evaluate_snapshot(
        snapshot, calendar=CALENDAR, price_lookup=prices.lookup, horizons=(5,)
    ).horizons[0].cell(fw.BASIS_CLOSE_TO_CLOSE, fw.GROUP_TOP)

    assert cell.dropped[fw.DROP_NO_EXIT_BAR] == 1
    assert cell.dropped_partial_n == 1
    assert cell.dropped_partial_mean is not None and cell.dropped_partial_mean < 0


def test_evaluation_records_the_cross_section_size_and_ineligible_count():
    snapshot = _snapshot(count=30, top_n=3)
    prices = _Prices(_flat_prices([r.symbol for r in snapshot.rows]))
    evaluation = fw.evaluate_snapshot(
        snapshot, calendar=CALENDAR, price_lookup=prices.lookup, horizons=(5,)
    )

    assert evaluation.cross_section_size == 30
    assert evaluation.ineligible_count == 0
    assert evaluation.to_dict()["cross_section_size"] == 30


# ══════════════════════════════════════════════════════════════════════════════════════
# SC-3 — 2층 점수 컬럼(secondary · 판정 계약의 primary 는 계속 1층 하나)
# ══════════════════════════════════════════════════════════════════════════════════════


def test_deep_scores_add_a_second_layer_cross_section_without_touching_the_primary():
    """같은 forward 수익을 2층 점수로 다시 정렬해 IC 를 하나 더 낸다 — 1층 컬럼은 그대로다."""
    snapshot = _snapshot(count=30, top_n=3)
    symbols = [row.symbol for row in snapshot.rows]
    # 1층 상위일수록 덜 오르게 만들어 두 층의 IC 부호가 갈리는지 본다.
    moves = {symbol: 0.01 * index for index, symbol in enumerate(symbols)}
    prices = _Prices(_flat_prices(symbols, moves=moves))
    # 2층은 상위 10만 대상이고 점수를 1층의 **역순**으로 준다.
    deep = {symbol: float(index) for index, symbol in enumerate(symbols[:10])}

    evaluation = fw.evaluate_snapshot(
        snapshot, calendar=CALENDAR, price_lookup=prices.lookup, horizons=(5,),
        deep_scores=deep,
    )
    horizon = evaluation.horizons[0]
    layer1 = horizon.cross_section(fw.BASIS_NEXT_OPEN_TO_CLOSE)
    layer2 = horizon.cross_section(fw.BASIS_NEXT_OPEN_TO_CLOSE, score_layer=fw.LAYER_2)

    assert layer1 is not None and layer1.score_layer == fw.LAYER_1
    assert layer1.listed == 30
    assert layer2 is not None and layer2.listed == 10   # 범위 제한 표본
    assert layer1.rank_ic is not None and layer2.rank_ic is not None
    assert layer1.rank_ic < 0 < layer2.rank_ic          # 부호가 반대여야 한다(역순 점수)
    assert evaluation.deep_cross_section_size == 10
    assert evaluation.to_dict()["deep_cross_section_size"] == 10


def test_without_deep_scores_no_second_layer_column_is_fabricated():
    snapshot = _snapshot(count=30, top_n=3)
    prices = _Prices(_flat_prices([r.symbol for r in snapshot.rows]))

    horizon = fw.evaluate_snapshot(
        snapshot, calendar=CALENDAR, price_lookup=prices.lookup, horizons=(5,)
    ).horizons[0]

    assert horizon.cross_section(fw.BASIS_NEXT_OPEN_TO_CLOSE, score_layer=fw.LAYER_2) is None
    assert {s.score_layer for s in horizon.cross_sections} == {fw.LAYER_1}


def test_deep_scores_for_symbols_outside_the_screen_are_ignored():
    """2층에 있으나 등재일 봉이 없어 1층 표본에서 빠진 종목은 2층 컬럼에도 들어가지 않는다."""
    snapshot = _snapshot(count=30, top_n=3)
    symbols = [row.symbol for row in snapshot.rows]
    prices = _Prices(_flat_prices(symbols))

    horizon = fw.evaluate_snapshot(
        snapshot, calendar=CALENDAR, price_lookup=prices.lookup, horizons=(5,),
        deep_scores={**dict.fromkeys(symbols[:5], 1.0), "999999": 99.0},
    ).horizons[0]

    assert horizon.cross_section(fw.BASIS_NEXT_OPEN_TO_CLOSE, score_layer=fw.LAYER_2).listed == 5


def test_rebuild_reads_both_layers_from_disk_and_writes_one_report(tmp_path):
    """두 producer 가 같은 재생 함수를 쓴다 — 복붙하면 한쪽만 고쳐져 2층 컬럼이 조용히 빠진다."""
    from stockbot.shared.contracts.core_screen_deep import (
        DEEP_ALL_AXES,
        DEEP_ALL_FAMILIES,
        CoreScreenDeepRow,
        CoreScreenDeepSnapshot,
        save_core_screen_deep_snapshot,
    )

    snapshot = _snapshot(count=30, top_n=3)
    cs.save_core_screen_snapshot(snapshot, observe_dir=tmp_path / "observe")
    symbols = [row.symbol for row in snapshot.rows[:10]]
    deep = CoreScreenDeepSnapshot(
        market="KR", trading_date=snapshot.trading_date, generated_at_utc=NOW,
        price_asof=snapshot.price_asof, layer1_trading_date=snapshot.trading_date,
        weights=dict.fromkeys(DEEP_ALL_FAMILIES, 0.25),
        requested_symbols=tuple(symbols),
        rows=tuple(
            CoreScreenDeepRow(
                symbol=symbol, name=symbol, board="KOSPI", sector="유통", sector_code="1011",
                composite_score=float(90 - index),
                family_scores=dict.fromkeys(DEEP_ALL_FAMILIES, 50.0),
                axis_percentiles=dict.fromkeys(DEEP_ALL_AXES, 50.0),
                axis_values=dict.fromkeys(DEEP_ALL_AXES, 0.1),
                axis_basis=dict.fromkeys(DEEP_ALL_AXES, ""),
                axis_population=dict.fromkeys(DEEP_ALL_AXES, 0),
            )
            for index, symbol in enumerate(symbols)
        ),
    )
    save_core_screen_deep_snapshot(deep, observe_dir=tmp_path / "observe")

    prices = _Prices(_flat_prices([row.symbol for row in snapshot.rows]))

    class _Cache:
        def load_cached_trading_days(self, **_kwargs):
            return CALENDAR

        def history_fetch(self, start, end, ticker):
            return prices.lookup(start, end, ticker)

    rebuild = fw.rebuild_forward_report(
        cache=_Cache(), calendar=CALENDAR, generated_at_utc=NOW,
        observe_dir=tmp_path / "observe", learning_dir=tmp_path / "learning",
        horizons=(5,),
    )

    assert rebuild.path == core_screen_forward_path(tmp_path / "learning")
    assert rebuild.unreadable == ()
    horizon = rebuild.report.evaluations[0].horizons[0]
    assert horizon.cross_section(fw.BASIS_NEXT_OPEN_TO_CLOSE, score_layer=fw.LAYER_2) is not None
    payload = json.loads(rebuild.path.read_text(encoding="utf-8"))
    layers = {
        section["score_layer"]
        for evaluation in payload["evaluations"]
        for h in evaluation["horizons"]
        for section in h["cross_sections"]
    }
    assert layers == {fw.LAYER_1, fw.LAYER_2}
