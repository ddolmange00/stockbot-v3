"""SC-2 core 편입 후보 횡단면 스크린 — 계약·스코어링·경계 테스트(파일 접촉은 전부 tmp_path).

잠그는 계약:
  · **주입 금지**: 스캔 랭킹(candidate_ranker·playbook_score·scan orchestration)이
    이 모듈을 import 하지 않는다 — forward 측정 전 표시 전용이라는 §G 경계의 기계 강제.
  · 산업내(중분류) percentile 이 기본이고, 표본 부족·업종 미부여는 **전시장 basis 로 폴백하되
    행에 그 사실을 각인**한다(같은 숫자의 다른 의미 방지).
  · 결측 축은 그 축만 빠지고 가중이 재정규화된다 — 종목이 통째로 탈락하지 않는다.
  · 등재 게이트는 **family 수**(기본 2) 하나이고, 못 넘긴 종목은 사라지지 않고 사유와 함께
    ``exclusions`` 에 남는다.
  · 12-7 모멘텀은 **날짜 앵커**다: 창 양끝 봉이 허용지연을 넘겨 밀리면 계산을 거부한다(가까운
    아무 봉으로 대체 금지).
  · 스냅샷은 점수 내림차순 정렬·심볼 유일이 계약이고, round-trip(to_dict→from_dict)이 무손실이다.
"""
from __future__ import annotations

import ast
import json
from pathlib import Path

import pytest

from stockbot.shared.contracts import core_screen as cs
from stockbot.shared.contracts.daily_bar import DailyBar
from stockbot.strategies.ranking.core_screen import (
    CoreScreenParams,
    ScreenInput,
    build_core_screen,
    intermediate_momentum,
    median_turnover_krw,
)

_REPO_ROOT = Path(__file__).resolve().parents[2]
NOW = "2026-08-04T05:00:00+00:00"


def _bar(date: str, close: float, *, open_: float | None = None, volume: float = 1000.0) -> DailyBar:
    return DailyBar(
        date=date, open=open_ if open_ is not None else close,
        high=close, low=close, close=close, volume=volume,
    )


def _input(symbol: str, *, sector_code: str = "1011", sector: str = "유통", **kwargs) -> ScreenInput:
    base = {
        "earnings_yield": 0.05,
        "sales_yield": 1.0,
        "book_to_price": 0.8,
        "roe_pct": 10.0,
        "operating_yield": 0.07,
        "momentum_12_7": 0.1,
        "median_turnover_krw": 5e8,
        "close": 10_000.0,
        "close_date": "20260803",
    }
    base.update(kwargs)
    return ScreenInput(
        symbol=symbol, name=f"종목{symbol}", board="KOSPI",
        sector=sector, sector_code=sector_code, market_cap_100m=1_000, **base,
    )


def _universe(count: int, *, sector_code: str = "1011", offset: int = 0, **kwargs):
    """축 값이 종목마다 단조 증가하는 합성 유니버스(순위가 결정적이라 기대값을 쓸 수 있다)."""
    for i in range(count):
        yield _input(
            f"{offset + i:06d}",
            sector_code=sector_code,
            earnings_yield=0.01 * (i + 1),
            sales_yield=0.1 * (i + 1),
            book_to_price=0.1 * (i + 1),
            roe_pct=1.0 * (i + 1),
            operating_yield=0.01 * (i + 1),
            momentum_12_7=0.01 * (i + 1),
            **kwargs,
        )


def _build(inputs, **kwargs) -> cs.CoreScreenSnapshot:
    args = {
        "market": "KR",
        "trading_date": "2026-08-03",
        "generated_at_utc": NOW,
        "price_asof": "20260803",
        "momentum_window": ("20250721", "20251223"),
        "value_asof": "20260804",
        "sector_asof": "20260804",
        "params": None,
    }
    args.update(kwargs)
    return build_core_screen(inputs, **args)


# ══════════════════════════════════════════════════════════════════════════════════════
# 경계 — 이 점수는 단타 랭킹에 주입되지 않는다(§G)
# ══════════════════════════════════════════════════════════════════════════════════════


def _imports_of(path: Path) -> set[str]:
    tree = ast.parse(path.read_text(encoding="utf-8"), filename=str(path))
    modules: set[str] = set()
    for node in ast.walk(tree):
        if isinstance(node, ast.Import):
            modules.update(alias.name for alias in node.names)
        elif isinstance(node, ast.ImportFrom) and node.level == 0 and node.module:
            modules.add(node.module)
    return modules


def test_scan_ranking_never_imports_the_core_screen():
    """스캔 펀넬·랭킹이 이 모듈을 소비하면 검증 안 된 신호가 진입 판정에 흘러든다 — red."""
    consumers = [
        _REPO_ROOT / "stockbot" / "strategies" / "ranking" / "candidate_ranker.py",
        _REPO_ROOT / "stockbot" / "strategies" / "ranking" / "playbook_score.py",
        _REPO_ROOT / "stockbot" / "strategies" / "ranking" / "swing_score.py",
        _REPO_ROOT / "stockbot" / "strategies" / "signals" / "enrich" / "__init__.py",
    ]
    offenders = {
        path.name: sorted(m for m in _imports_of(path) if "core_screen" in m)
        for path in consumers
        if path.exists() and any("core_screen" in m for m in _imports_of(path))
    }
    assert not offenders, (
        f"단타 스캔 랭킹이 core 스크린을 import 했다: {offenders} — "
        "SC 트랙 경계(forward 측정 전 표시 전용)를 깬다"
    )


# ══════════════════════════════════════════════════════════════════════════════════════
# 12-7 모멘텀 — 날짜 앵커
# ══════════════════════════════════════════════════════════════════════════════════════


def test_intermediate_momentum_is_the_window_endpoint_ratio():
    bars = [_bar("20250721", 100.0), _bar("20250901", 150.0), _bar("20251223", 120.0)]
    value = intermediate_momentum(
        bars, start_deadline="20250728", end_floor="20251216", min_bars=3
    )
    assert value == pytest.approx(0.2)  # 120/100 - 1 (중간 봉은 앵커가 아니다)


def test_intermediate_momentum_refuses_a_series_that_starts_after_the_anchor():
    """신규 상장 등으로 창 시작이 밀린 종목은 **더 짧은 기간의 수익률**을 내놓지 않는다."""
    bars = [_bar("20250901", 100.0), _bar("20251001", 110.0), _bar("20251223", 120.0)]
    assert intermediate_momentum(
        bars, start_deadline="20250728", end_floor="20251216", min_bars=3
    ) is None


def test_intermediate_momentum_refuses_a_series_that_ends_before_the_anchor():
    """거래정지로 창 끝이 비면(마지막 봉이 허용지연 밖) 계산을 거부한다."""
    bars = [_bar("20250721", 100.0), _bar("20250801", 110.0), _bar("20251101", 120.0)]
    assert intermediate_momentum(
        bars, start_deadline="20250728", end_floor="20251216", min_bars=3
    ) is None


def test_intermediate_momentum_refuses_an_empty_series():
    """corporate action 구간을 캐시가 통째로 비워 보내면(미수정 가격 보호) None 이다."""
    assert intermediate_momentum((), start_deadline="20250728", end_floor="20251216", min_bars=3) is None


def test_median_turnover_uses_the_median_not_the_mean():
    bars = [
        _bar(f"2026080{i}", 100.0, volume=v)
        for i, v in enumerate([1, 1, 1, 1, 10_000], start=1)
    ]
    assert median_turnover_krw(bars, min_bars=5) == pytest.approx(100.0)
    assert median_turnover_krw(bars, min_bars=6) is None


# ══════════════════════════════════════════════════════════════════════════════════════
# 횡단면 — 산업내 basis · 전시장 폴백
# ══════════════════════════════════════════════════════════════════════════════════════


def test_sector_group_with_enough_members_uses_the_sector_basis():
    snapshot = _build(_universe(30))
    assert {row.percentile_basis for row in snapshot.rows} == {cs.BASIS_SECTOR}
    assert {row.sector_group_size for row in snapshot.rows} == {30}


def test_small_sector_group_falls_back_to_the_market_basis():
    """산업 표본이 모자라면 전시장에서 재고 **그 사실을 행이 말한다**(숨김 금지)."""
    big = list(_universe(30, sector_code="1011"))
    small = list(_universe(4, sector_code="9999", offset=900_000))
    snapshot = _build([*big, *small])
    by_symbol = {row.symbol: row for row in snapshot.rows}
    for row in small:
        assert by_symbol[row.symbol].percentile_basis == cs.BASIS_MARKET
    for row in big:
        assert by_symbol[row.symbol].percentile_basis == cs.BASIS_SECTOR


def test_unclassified_sector_code_never_forms_a_fake_industry():
    """``0000``(업종 미부여)은 산업이 아니다 — 한 그룹으로 묶으면 무관한 종목이 서로를 재게 된다."""
    classified = list(_universe(30, sector_code="1011"))
    unclassified = list(_universe(30, sector_code="0000", sector="", offset=900_000))
    snapshot = _build([*classified, *unclassified])
    by_symbol = {row.symbol: row for row in snapshot.rows}
    assert {by_symbol[r.symbol].percentile_basis for r in unclassified} == {cs.BASIS_MARKET}
    assert {by_symbol[r.symbol].sector_group_size for r in unclassified} == {0}


# ══════════════════════════════════════════════════════════════════════════════════════
# 결측 — 축만 빠지고 종목은 남는다
# ══════════════════════════════════════════════════════════════════════════════════════


def test_a_missing_axis_drops_only_that_axis_not_the_symbol():
    rows = list(_universe(30))
    rows[0] = ScreenInput(
        **{**rows[0].__dict__, "earnings_yield": None, "blank_reasons": ("net_income_missing",)}
    )
    snapshot = _build(rows)
    row = next(r for r in snapshot.rows if r.symbol == rows[0].symbol)
    assert row.axis_percentiles[cs.AXIS_EARNINGS_YIELD] is None
    assert row.axis_percentiles[cs.AXIS_SALES_YIELD] is not None
    assert row.family_scores[cs.FAMILY_VALUE] is not None  # 남은 두 축으로 재정규화
    assert "net_income_missing" in row.blank_reasons


def test_symbol_below_the_family_gate_is_excluded_with_reasons():
    """family 1개짜리(모멘텀만)는 등재되지 않고 **사유와 함께** 제외 목록에 남는다."""
    rows = list(_universe(30))
    thin = ScreenInput(
        symbol="999999", name="재무결손", board="KOSDAQ", sector="유통", sector_code="1011",
        momentum_12_7=0.5, blank_reasons=("net_income_missing", "roe_missing"),
    )
    snapshot = _build([*rows, thin])
    assert thin.symbol not in {row.symbol for row in snapshot.rows}
    excluded = next(e for e in snapshot.exclusions if e.symbol == thin.symbol)
    assert "insufficient_families:1<2" in excluded.reasons
    assert f"family_missing:{cs.FAMILY_VALUE}" in excluded.reasons
    assert "roe_missing" in excluded.reasons
    assert snapshot.exclusion_reason_counts()["insufficient_families:1<2"] == 1


def test_family_gate_is_configurable_and_admits_when_relaxed():
    rows = list(_universe(30))
    thin = ScreenInput(
        symbol="999999", name="재무결손", board="KOSDAQ", sector="유통", sector_code="1011",
        momentum_12_7=0.5,
    )
    relaxed = _build([*rows, thin], params=CoreScreenParams(min_families=1))
    assert thin.symbol in {row.symbol for row in relaxed.rows}


# ══════════════════════════════════════════════════════════════════════════════════════
# 가중 — 설계 §KP ② 대비 반영률이 파일에 실린다
# ══════════════════════════════════════════════════════════════════════════════════════


def test_snapshot_records_the_design_weight_it_actually_covered():
    snapshot = _build(_universe(30))
    assert snapshot.design_weight_covered == pytest.approx(0.90)
    assert snapshot.missing_design_axes  # 투자(자산성장) 축 부재를 각인
    assert any("GP/A" in note for note in snapshot.notes)


def test_snapshot_flags_financials_newer_than_the_price_asof():
    """재무 스냅샷이 가격 기준일보다 늦으면 그 사실이 파일에 각인된다(forward 해석의 전제)."""
    later = _build(_universe(30))  # value_asof 20260804 > price_asof 20260803
    assert any("재무 as-of" in note for note in later.notes)

    same = build_core_screen(
        _universe(30), market="KR", trading_date="2026-08-03", generated_at_utc=NOW,
        price_asof="20260803", momentum_window=("20250721", "20251223"),
        value_asof="20260803", sector_asof="20260803",
    )
    assert not any("재무 as-of" in note for note in same.notes)


def test_composite_is_the_available_weight_renormalized_mean():
    """한 family 가 통째로 비어도 남은 가중으로 재정규화한다(0 으로 채우지 않는다)."""
    rows = [
        ScreenInput(
            **{**row.__dict__, "momentum_12_7": None}
        )
        for row in _universe(30)
    ]
    snapshot = _build(rows)
    row = snapshot.rows[0]
    value, quality = row.family_scores[cs.FAMILY_VALUE], row.family_scores[cs.FAMILY_QUALITY]
    assert row.family_scores[cs.FAMILY_MOMENTUM] is None
    expected = (0.35 * value + 0.35 * quality) / 0.70
    assert row.composite_score == pytest.approx(expected)


def test_rows_are_sorted_by_score_then_symbol_for_determinism():
    snapshot = _build(_universe(30))
    scores = [row.composite_score for row in snapshot.rows]
    assert scores == sorted(scores, reverse=True)
    again = _build(_universe(30))
    assert [r.symbol for r in again.rows] == [r.symbol for r in snapshot.rows]


def test_duplicate_symbols_are_rejected_rather_than_silently_overwritten():
    rows = list(_universe(30))
    with pytest.raises(ValueError, match="duplicate"):
        _build([*rows, rows[0]])


# ══════════════════════════════════════════════════════════════════════════════════════
# 계약 — round-trip · 정렬 · 영속
# ══════════════════════════════════════════════════════════════════════════════════════


def test_snapshot_round_trip_is_lossless():
    snapshot = _build(_universe(30))
    restored = cs.CoreScreenSnapshot.from_dict(json.loads(json.dumps(snapshot.to_dict())))
    assert restored.trading_date == snapshot.trading_date
    assert restored.ranked_count == snapshot.ranked_count
    assert [r.symbol for r in restored.rows] == [r.symbol for r in snapshot.rows]
    assert restored.rows[0].axis_values == snapshot.rows[0].axis_values
    assert restored.exclusions == snapshot.exclusions


def test_contract_rejects_unsorted_rows():
    snapshot = _build(_universe(30))
    with pytest.raises(cs.CoreScreenError, match="sorted"):
        cs.CoreScreenSnapshot(
            market=snapshot.market, trading_date=snapshot.trading_date,
            generated_at_utc=NOW, price_asof="20260803", value_asof="", sector_asof="",
            momentum_window=snapshot.momentum_window, weights=snapshot.weights,
            missing_design_axes=(), universe_count=2, top_n=2,
            rows=tuple(reversed(snapshot.rows)),
        )


def test_contract_rejects_an_unknown_axis_key():
    snapshot = _build(_universe(30))
    payload = snapshot.to_dict()
    payload["rows"][0]["axis_percentiles"]["made_up_axis"] = 50.0
    with pytest.raises(cs.CoreScreenError, match="unknown keys"):
        cs.CoreScreenSnapshot.from_dict(payload)


def test_contract_rejects_a_percentile_outside_the_range():
    snapshot = _build(_universe(30))
    payload = snapshot.to_dict()
    payload["rows"][0]["family_scores"][cs.FAMILY_VALUE] = 140.0
    with pytest.raises(cs.CoreScreenError, match=r"\[0, 100\]"):
        cs.CoreScreenSnapshot.from_dict(payload)


def test_save_and_load_latest_round_trips_through_the_lake(tmp_path):
    """2026-10-04(CLEAN-5): 스냅샷은 분석 lake(core_screen + core_screen_rows)에 산다 — 판독 문서 = to_dict()."""
    snapshot = _build(_universe(30))
    where = cs.save_core_screen_snapshot(snapshot, observe_dir=tmp_path)
    assert where == cs.core_screen_locator(
        cs.core_screen_lake_root(tmp_path), "KR", "2026-08-03"
    )
    read = cs.load_latest_core_screen(tmp_path)
    assert read.status == cs.CORE_SCREEN_PRESENT
    assert read.snapshot is not None
    assert read.snapshot.to_dict() == snapshot.to_dict()
    assert cs.core_screen_dates(tmp_path, market="KR") == ["2026-08-03"]


def test_missing_and_half_written_screens_are_distinguished(tmp_path):
    import shutil

    missing = cs.load_latest_core_screen(tmp_path)
    assert missing.status == cs.CORE_SCREEN_MISSING
    assert missing.snapshot is None

    cs.save_core_screen_snapshot(_build(_universe(30)), observe_dir=tmp_path)
    # 머리는 있는데 랭킹 행 파티션이 없다 = 둘째 커밋이 안 된 스크린 — 빈 스크린으로 읽지 않는다.
    rows = cs.core_screen_lake_root(tmp_path) / "core_screen_rows" / "market=KR" / "date=2026-08-03"
    shutil.rmtree(rows)
    corrupt = cs.load_latest_core_screen(tmp_path)
    assert corrupt.status == cs.CORE_SCREEN_UNREADABLE
    assert "판독 불가" in corrupt.error


def test_contract_violation_reads_as_unreadable_not_empty(tmp_path):
    """계약을 어긴 스크린을 '빈 스크린'으로 강등하면 화면이 '후보 없음'이라고 거짓말한다."""
    import stockcore

    payload = _build(_universe(30)).to_dict()
    payload["rows"][0]["family_scores"][cs.FAMILY_VALUE] = 140.0  # lake 는 모양만 본다
    stockcore.core_screen_put(str(cs.core_screen_lake_root(tmp_path)), json.dumps(payload))
    read = cs.load_latest_core_screen(tmp_path)
    assert read.status == cs.CORE_SCREEN_UNREADABLE
    assert "계약 위반" in read.error


# ══════════════════════════════════════════════════════════════════════════════════════
# 실효 노출 · vintage · 표시 태그 (2026-08-04 검수 F7/F8/F21/F25/F28 수리)
# ══════════════════════════════════════════════════════════════════════════════════════


def test_effective_exposure_exposes_the_price_yield_concentration():
    """family 가중 39/39/22 가 실제로는 가격yield 58% 라는 사실을 스냅샷이 스스로 말한다."""
    from stockbot.strategies.ranking.core_screen import effective_axis_exposure

    exposure = effective_axis_exposure(CoreScreenParams().weights)

    assert exposure[cs.EXPOSURE_PRICE_YIELD] == pytest.approx(0.5833, abs=1e-3)
    assert exposure[cs.EXPOSURE_QUALITY_NON_PRICE] == pytest.approx(0.1944, abs=1e-3)
    assert exposure[cs.EXPOSURE_MOMENTUM] == pytest.approx(0.2222, abs=1e-3)
    assert sum(exposure.values()) == pytest.approx(1.0)


def test_snapshot_records_exposure_and_the_bp_identity_note():
    snapshot = _build(_universe(30))

    assert snapshot.effective_axis_exposure[cs.EXPOSURE_PRICE_YIELD] == pytest.approx(
        0.5833, abs=1e-3
    )
    assert any("B/P ≡ E/P" in note for note in snapshot.notes)
    assert any("실효 노출" in note for note in snapshot.notes)


def test_annualization_tail_is_tagged_not_dropped():
    """1분기 실적 ×4 로 PER<3 이 된 행은 지우지 않고 태그만 단다(값은 그대로 랭킹에 남는다)."""
    rows = list(_universe(30))
    rows[0] = ScreenInput(
        **{**rows[0].__dict__, "earnings_yield": 0.9, "months_accumulated": 3,
           "fiscal_period_end": "20260331"}
    )
    snapshot = _build(rows, price_asof="20260430")
    row = next(r for r in snapshot.rows if r.symbol == rows[0].symbol)

    assert cs.FLAG_ANNUALIZATION_TAIL in row.flags
    assert row.axis_values[cs.AXIS_EARNINGS_YIELD] == pytest.approx(0.9)  # 값은 보존


def test_annual_results_are_not_tagged_as_annualization_tail():
    rows = list(_universe(30))
    rows[0] = ScreenInput(
        **{**rows[0].__dict__, "earnings_yield": 0.9, "months_accumulated": 12,
           "fiscal_period_end": "20251231"}
    )
    snapshot = _build(rows, price_asof="20260430")
    row = next(r for r in snapshot.rows if r.symbol == rows[0].symbol)

    assert cs.FLAG_ANNUALIZATION_TAIL not in row.flags


def test_consolidated_scale_and_thin_liquidity_and_stale_vintage_are_tagged():
    rows = list(_universe(30))
    rows[0] = ScreenInput(
        **{**rows[0].__dict__, "sales_yield": 9.0, "median_turnover_krw": 3e7,
           "fiscal_period_end": "20241231"}
    )
    snapshot = _build(rows, price_asof="20260803")
    row = next(r for r in snapshot.rows if r.symbol == rows[0].symbol)

    assert cs.FLAG_CONSOLIDATED_SCALE in row.flags
    assert cs.FLAG_THIN_LIQUIDITY in row.flags
    assert cs.FLAG_STALE_FISCAL in row.flags


def test_flags_survive_the_round_trip_and_reject_unknown_values():
    rows = list(_universe(30))
    rows[0] = ScreenInput(**{**rows[0].__dict__, "median_turnover_krw": 3e7})
    snapshot = _build(rows)
    payload = json.loads(json.dumps(snapshot.to_dict()))
    restored = cs.CoreScreenSnapshot.from_dict(payload)
    assert any(cs.FLAG_THIN_LIQUIDITY in r.flags for r in restored.rows)

    payload["rows"][0]["flags"] = ["made_up_flag"]
    with pytest.raises(cs.CoreScreenError, match="unknown flags"):
        cs.CoreScreenSnapshot.from_dict(payload)


def test_fiscal_vintage_counts_summarise_the_cross_section():
    rows = list(_universe(30))
    for i in range(30):
        rows[i] = ScreenInput(
            **{**rows[i].__dict__,
               "fiscal_period_end": "20260331" if i < 24 else "20251231",
               "months_accumulated": 3 if i < 24 else 12}
        )
    snapshot = _build(rows)

    assert snapshot.fiscal_vintage_counts == {"2026Q1": 24, "2025FY": 6}


def test_core_screen_never_imports_the_order_path():
    """스크린은 표시 산출물이라 주문·리스크·러너를 구조적으로 만지지 않는다."""
    modules = _imports_of(_REPO_ROOT / "stockbot" / "strategies" / "ranking" / "core_screen.py")
    forbidden = [
        m for m in modules
        if m.startswith(("stockbot.execution", "stockbot.risk", "stockbot.app.runtime", "stockbot.app.runner"))
    ]
    assert not forbidden, f"core 스크린이 주문 경로를 import 했다: {forbidden}"


# ══════════════════════════════════════════════════════════════════════════════════════
# 시장 축(US-1 additive) — KR 무회귀 + 미장 문서는 Rust 생산자(`stock-analysis core-screen`)가 쓴다
# (2026-10-14 옛 미장 스크린 테스트에서 계약 몫만 옮겨 왔다; 미장 스크린 규칙의 값은
# `rust/stock-analysis/tests/us_core_screen_parity.rs` 가 골든으로 잠근다)
# ══════════════════════════════════════════════════════════════════════════════════════

_US_GOLDEN = _REPO_ROOT / "rust" / "stock-analysis" / "tests" / "fixtures" / "us_core_screen_parity.json"


def _kr_extension_row(symbol: str, score: float) -> cs.CoreScreenRow:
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
    """KR 행 dict 에 시장 축·재무상태표 as-of 키가 새로 끼지 않는다 — 기존 스냅샷 바이트가 그대로다."""
    payload = _kr_extension_row("005930", 88.0).to_dict()
    assert set(payload) == _KR_ROW_KEYS
    assert "market" not in payload and "exchange" not in payload


def test_kr_row_defaults_to_kr_market_and_still_requires_board():
    row = _kr_extension_row("005930", 88.0)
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
    payload = _kr_extension_row("005930", 88.0).to_dict()
    payload.pop("market", None)
    restored = cs.CoreScreenRow.from_dict(payload)
    assert restored.market == cs.MARKET_KR and restored.board == "KOSPI"


def test_unknown_market_is_rejected_not_downgraded_to_kr():
    with pytest.raises(cs.CoreScreenError, match="unknown market"):
        cs.axes_for_market("JP")
    with pytest.raises(cs.CoreScreenError, match="unknown market"):
        cs.families_for_market("JP")


def _us_documents() -> list[str]:
    golden = json.loads(_US_GOLDEN.read_text(encoding="utf-8"))
    return [run["document"] for run in golden["runs"]]


def test_the_rust_us_document_reads_through_the_contract_byte_for_byte():
    """Rust 생산자 문서(= 이관 전 Python 텍스트 골든)를 계약이 읽고 같은 텍스트로 다시 쓴다 — 판독자는 바뀐 것이 없다."""
    for text in _us_documents():
        snapshot = cs.CoreScreenSnapshot.from_dict(json.loads(text))
        assert json.dumps(snapshot.to_dict(), ensure_ascii=False) == text
        assert snapshot.market == cs.MARKET_US
        row = snapshot.rows[0]
        assert set(row.axis_values) == set(cs.US_ALL_AXES)
        assert set(row.family_scores) == set(cs.US_ALL_FAMILIES)
        assert row.exchange and row.board == "" and row.market_cap_100m is None
        assert snapshot.missing_design_axes == ("investment_asset_growth_0.10",)
        assert snapshot.design_weight_covered == pytest.approx(0.90)


def test_snapshot_rejects_rows_from_another_market():
    us_rows = cs.CoreScreenSnapshot.from_dict(json.loads(_us_documents()[0])).rows
    with pytest.raises(cs.CoreScreenError, match="market"):
        cs.CoreScreenSnapshot(
            market=cs.MARKET_KR,
            trading_date="2026-08-21",
            generated_at_utc="2026-08-23T00:00:00+00:00",
            price_asof="20260821",
            value_asof="",
            sector_asof="",
            momentum_window=("20250820", "20260723"),
            weights=dict.fromkeys(cs.ALL_FAMILIES, 0.3),
            missing_design_axes=(),
            universe_count=1,
            top_n=1,
            rows=us_rows[:1],
        )
