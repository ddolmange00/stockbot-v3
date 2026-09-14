"""SC-3 2층 심화 — 계약·모집단 규칙·태그·경계 잠금(순수·무네트워크).

잠그는 계약:
  · **percentile 모집단** — 1층에도 있는 축(E/P·S/P·B/P)은 **1층 분포에 삽입**해 재고, 1층에 없는
    축(GP/A·CF/P·자산성장)만 2층 집합 안에서 잰다. 행마다 어느 모집단·몇 표본이었는지 각인.
  · 모멘텀은 1층이 이미 잰 값을 **그대로 승계**한다(같은 계산을 두 번 하지 않는다).
  · 설계 §KP ② 가중을 **1.00 전부** 배분한다(1층 0.90 대비).
  · 태그는 **무엇이 바뀌었나**를 말한다 — TTM 교정·장부가 실측·소수주주 비중·TTM 불가·별도재무·stale.
  · family 부족 종목은 사라지지 않고 사유와 함께 ``failures`` 에 남는다.
  · 2층 점수도 단타 스캔 랭킹에 주입되지 않는다(1층과 같은 §G 경계).
"""
from __future__ import annotations

import ast
import json
from pathlib import Path

import pytest

from stockbot.markets.kr.sources.dart_deep_financials import DeepFinancials
from stockbot.shared.contracts import core_screen_deep as csd
from stockbot.shared.contracts.core_screen import CoreScreenSnapshot
from stockbot.strategies.ranking.core_screen import (
    CoreScreenParams,
    DeepScreenParams,
    ScreenInput,
    build_core_screen,
    build_deep_screen,
    deep_axis_values,
)

_REPO_ROOT = Path(__file__).resolve().parents[2]


def _layer1(count: int = 40) -> CoreScreenSnapshot:
    """변별 가능한 1층 단면 — 같은 산업 40종목(산업내 percentile 성립 조건)."""
    inputs = [
        ScreenInput(
            symbol=f"{i:06d}", name=f"종목{i}", board="KOSPI", sector="유통",
            sector_code="1011", market_cap_100m=1_000,
            earnings_yield=0.01 * (count - i),
            sales_yield=0.10 * (count - i),
            book_to_price=0.05 * (count - i),
            roe_pct=1.0 * (count - i),
            operating_yield=0.01 * (count - i),
            momentum_12_7=0.01 * (count - i),
            median_turnover_krw=5e8, close=10_000.0, close_date="20260803",
            fiscal_period_end="20260331", months_accumulated=3,
        )
        for i in range(count)
    ]
    return build_core_screen(
        inputs, market="KR", trading_date="2026-08-03",
        generated_at_utc="2026-08-04T05:00:00+00:00", price_asof="20260803",
        momentum_window=("20250721", "20251223"),
        value_asof="20260803", sector_asof="20260803",
        params=CoreScreenParams(top_n=10),
    )


def _facts(symbol: str, **overrides) -> DeepFinancials:
    """시총 1,000억(=1e11원) 기준 정본 재무 한 벌. 값은 원 단위다."""
    base = {
        "ttm_revenue": 5e11,
        "ttm_gross_profit": 1e11,
        "ttm_net_income": 2e10,
        "ttm_net_income_controlling": 2e10,
        "ttm_operating_cash_flow": 3e10,
        "total_assets": 4e11,
        "annual_total_assets": 4e11,
        "prior_total_assets": 3.8e11,
        "controlling_equity": 2e11,
        "total_equity": 2e11,
        "statement_scope": "CFS",
        "currency": "KRW",
        "latest_receipt_no": "20260515000001",
        "latest_report_code": "11013",
        "latest_period_label": "제 1 기 1분기말",
        "latest_months_accumulated": 3,
        "annual_receipt_no": "20260320000001",
        "annual_fiscal_year": 2025,
        "ttm_method": "YTD(2026 11013, 3M) + FY2025 - prior YTD(3M)",
        "account_ids": {"ttm_revenue": "ifrs-full_Revenue"},
    }
    base.update(overrides)
    return DeepFinancials(symbol=symbol, corp_code="00000001", **base)


def _varied(symbols) -> list[DeepFinancials]:
    """2층 전용 축(GP/A·CF/P·자산성장)이 **변별 가능**하도록 값을 흩뜨린 한 벌.

    전원이 같은 값이면 ``normalize_batch`` 가 zero-dispersion 으로 판정해 그 축이 통째로 비는데,
    그건 정상 동작이라 fixture 가 그것을 우연히 밟으면 다른 계약을 못 잰다.
    """
    return [
        _facts(
            symbol,
            ttm_gross_profit=1e11 * (1 + index / 10),
            ttm_operating_cash_flow=3e10 * (1 + index / 20),
            annual_total_assets=4e11 * (1 + index / 50),
        )
        for index, symbol in enumerate(symbols)
    ]


def _deep(layer1: CoreScreenSnapshot, facts, **kwargs):
    return build_deep_screen(
        layer1, facts,
        trading_date=layer1.trading_date,
        generated_at_utc="2026-08-04T06:00:00+00:00",
        requested_symbols=[f.symbol for f in facts],
        **kwargs,
    )


# ══════════════════════════════════════════════════════════════════════════════════════
# 모집단 규칙
# ══════════════════════════════════════════════════════════════════════════════════════


def test_layer1_axes_are_measured_against_the_layer1_distribution(tmp_path):
    """상위끼리 비교하면 좋은 종목이 나쁘게 보인다 — 1층 분포에 삽입해야 의미가 산다."""
    layer1 = _layer1()
    top = [row.symbol for row in layer1.rows[:12]]
    snapshot = _deep(layer1, [_facts(s) for s in top])

    row = snapshot.rows[0]
    assert row.axis_basis[csd.DEEP_AXIS_EARNINGS_YIELD] == csd.BASIS_L1_SECTOR
    # 모집단 크기 = 1층 그 산업의 유효 표본(2층 대상 12개가 아니다)
    assert row.axis_population[csd.DEEP_AXIS_EARNINGS_YIELD] == 40
    assert row.axis_basis[csd.DEEP_AXIS_SALES_YIELD] == csd.BASIS_L1_SECTOR
    assert row.axis_basis[csd.DEEP_AXIS_BOOK_TO_PRICE] == csd.BASIS_L1_SECTOR


def test_new_axes_are_measured_within_the_deep_set_with_the_sample_size_recorded(tmp_path):
    layer1 = _layer1()
    top = [row.symbol for row in layer1.rows[:12]]
    facts = [
        _facts(
            symbol,
            ttm_gross_profit=1e11 * (1 + index / 10),
            ttm_operating_cash_flow=3e10 * (1 + index / 20),
            annual_total_assets=4e11 * (1 + index / 50),
        )
        for index, symbol in enumerate(top)
    ]
    snapshot = _deep(layer1, facts)

    row = snapshot.rows[0]
    assert row.axis_basis[csd.DEEP_AXIS_GROSS_PROFIT_TO_ASSETS] == csd.BASIS_L2_SET
    assert row.axis_population[csd.DEEP_AXIS_GROSS_PROFIT_TO_ASSETS] == 12
    assert row.axis_basis[csd.DEEP_AXIS_CASH_FLOW_YIELD] == csd.BASIS_L2_SET
    assert row.axis_basis[csd.DEEP_AXIS_ASSET_GROWTH_INVERSE] == csd.BASIS_L2_SET


def test_deep_set_below_the_minimum_leaves_the_new_axis_empty_with_a_reason(tmp_path):
    layer1 = _layer1()
    top = [row.symbol for row in layer1.rows[:4]]
    snapshot = _deep(layer1, [_facts(s) for s in top])

    row = snapshot.rows[0]
    assert row.axis_percentiles[csd.DEEP_AXIS_GROSS_PROFIT_TO_ASSETS] is None
    assert any("deep_population_too_small" in reason for reason in row.blank_reasons)
    # 밸류·모멘텀은 1층 분포를 쓰므로 여전히 살아 있다(2층 표본 부족과 무관).
    assert row.family_scores[csd.DEEP_FAMILY_VALUE] is not None
    assert row.family_scores[csd.DEEP_FAMILY_MOMENTUM] is not None


def test_momentum_percentile_is_inherited_from_layer1(tmp_path):
    layer1 = _layer1()
    top = [row.symbol for row in layer1.rows[:12]]
    snapshot = _deep(layer1, [_facts(s) for s in top])
    layer1_rows = {row.symbol: row for row in layer1.rows}

    for row in snapshot.rows:
        source = layer1_rows[row.symbol]
        assert row.axis_basis[csd.DEEP_AXIS_MOMENTUM] == csd.BASIS_L1_REUSED
        assert row.axis_percentiles[csd.DEEP_AXIS_MOMENTUM] == pytest.approx(
            source.axis_percentiles["momentum_12_7"]
        )
        assert row.axis_values[csd.DEEP_AXIS_MOMENTUM] == pytest.approx(
            source.axis_values["momentum_12_7"]
        )


# ══════════════════════════════════════════════════════════════════════════════════════
# 값·가중·태그
# ══════════════════════════════════════════════════════════════════════════════════════


def test_design_weights_cover_the_full_kp_specification(tmp_path):
    layer1 = _layer1()
    snapshot = _deep(layer1, [_facts(row.symbol) for row in layer1.rows[:12]])

    assert snapshot.design_weight_covered == pytest.approx(1.00)
    assert set(snapshot.weights) == set(csd.DEEP_ALL_FAMILIES)


def test_axis_values_use_market_cap_in_won_and_assets_for_quality():
    facts = _facts("000001")
    values, reasons = deep_axis_values(facts, market_cap_100m=1_000)

    assert values[csd.DEEP_AXIS_EARNINGS_YIELD] == pytest.approx(2e10 / 1e11)
    assert values[csd.DEEP_AXIS_SALES_YIELD] == pytest.approx(5e11 / 1e11)
    assert values[csd.DEEP_AXIS_BOOK_TO_PRICE] == pytest.approx(2e11 / 1e11)
    assert values[csd.DEEP_AXIS_CASH_FLOW_YIELD] == pytest.approx(3e10 / 1e11)
    assert values[csd.DEEP_AXIS_GROSS_PROFIT_TO_ASSETS] == pytest.approx(1e11 / 4e11)
    assert values[csd.DEEP_AXIS_ASSET_GROWTH_INVERSE] == pytest.approx(-(4e11 / 3.8e11 - 1))
    assert reasons == []


def test_missing_market_cap_blanks_price_yields_with_a_reason():
    values, reasons = deep_axis_values(_facts("000001"), market_cap_100m=None)

    assert values[csd.DEEP_AXIS_EARNINGS_YIELD] is None
    assert "market_cap_missing" in reasons
    # 가격과 무관한 축은 살아 있어야 한다(전부 죽이면 정보가 사라진다).
    assert values[csd.DEEP_AXIS_GROSS_PROFIT_TO_ASSETS] is not None


def test_annualization_correction_is_flagged_with_both_values(tmp_path):
    """1층 ×4 외삽과 TTM 이 30% 이상 다르면 교정 태그 + 신구 병기."""
    layer1 = _layer1()
    target = layer1.rows[0]
    facts = [_facts(row.symbol) for row in layer1.rows[:12]]
    snapshot = _deep(layer1, facts)
    row = snapshot.row_for(target.symbol)

    assert row is not None
    assert csd.DEEP_FLAG_ANNUALIZATION_CORRECTED in row.flags
    assert row.layer1_earnings_yield == pytest.approx(target.axis_values["earnings_yield"])
    assert row.axis_values[csd.DEEP_AXIS_EARNINGS_YIELD] == pytest.approx(0.2)
    assert csd.DEEP_FLAG_BOOK_VALUE_CANONICAL in row.flags
    assert row.layer1_book_to_price == pytest.approx(target.axis_values["book_to_price"])


def test_minority_heavy_and_ttm_unavailable_and_separate_statement_flags(tmp_path):
    layer1 = _layer1()
    symbols = [row.symbol for row in layer1.rows[:12]]
    facts = [_facts(s) for s in symbols[3:]]
    facts.append(_facts(symbols[0], ttm_net_income_controlling=2e9))       # 지배주주 몫 10%
    facts.append(_facts(symbols[1], ttm_method="", statement_scope="OFS"))  # TTM 불가 + 별도
    facts.append(_facts(symbols[2], latest_receipt_no="20240101000001"))    # 오래된 공시
    snapshot = _deep(layer1, facts)

    assert csd.DEEP_FLAG_MINORITY_HEAVY in snapshot.row_for(symbols[0]).flags
    second = snapshot.row_for(symbols[1])
    assert csd.DEEP_FLAG_TTM_UNAVAILABLE in second.flags
    assert csd.DEEP_FLAG_SEPARATE_STATEMENT in second.flags
    assert csd.DEEP_FLAG_STALE_FISCAL in snapshot.row_for(symbols[2]).flags


def test_rows_are_sorted_and_layer1_identity_is_preserved(tmp_path):
    layer1 = _layer1()
    symbols = [row.symbol for row in layer1.rows[:12]]
    # 1층 1위 종목의 정본 이익을 크게 낮춰 순위가 실제로 뒤집히는지 본다.
    facts = [
        _facts(s, ttm_net_income_controlling=1e8, ttm_gross_profit=1e9)
        if s == symbols[0] else _facts(s)
        for s in symbols
    ]
    snapshot = _deep(layer1, facts)

    scores = [row.composite_score for row in snapshot.rows]
    assert scores == sorted(scores, reverse=True)
    dropped = snapshot.row_for(symbols[0])
    assert dropped.layer1_rank == 1
    assert dropped.composite_score < snapshot.rows[0].composite_score


def test_symbols_missing_from_layer1_and_family_poor_rows_become_failures(tmp_path):
    layer1 = _layer1()
    facts = [
        _facts("999999"),                              # 1층에 없는 종목
        _facts(
            layer1.rows[0].symbol,
            ttm_revenue=None, ttm_gross_profit=None, ttm_net_income=None,
            ttm_net_income_controlling=None, ttm_operating_cash_flow=None,
            controlling_equity=None, annual_total_assets=None, prior_total_assets=None,
        ),
    ]
    snapshot = _deep(layer1, facts)

    failed = {failure.symbol: failure.reasons for failure in snapshot.failures}
    assert "not_ranked_in_layer1_snapshot" in failed["999999"]
    assert any("insufficient_families" in r for r in failed[layer1.rows[0].symbol])
    assert snapshot.ranked_count == 0


# ══════════════════════════════════════════════════════════════════════════════════════
# 계약 · 영속
# ══════════════════════════════════════════════════════════════════════════════════════


def test_snapshot_round_trip_preserves_every_field(tmp_path):
    layer1 = _layer1()
    snapshot = _deep(
        layer1, _varied([row.symbol for row in layer1.rows[:12]]),
        budget_calls_used=30, budget_call_cap=100,
    )
    path = csd.save_core_screen_deep_snapshot(snapshot, observe_dir=tmp_path)
    read = csd.read_core_screen_deep_snapshot(path)

    assert read.present
    assert read.snapshot.to_dict() == snapshot.to_dict()
    # 파일은 소수 2자리로 쓴다(사람이 읽는 근거 문서) — 순서는 보존되고 값은 반올림 오차 안이다.
    assert [r.symbol for r in read.snapshot.rows] == [r.symbol for r in snapshot.rows]
    for symbol, score in snapshot.score_by_symbol().items():
        assert read.snapshot.score_by_symbol()[symbol] == pytest.approx(score, abs=0.005)


def test_missing_and_corrupt_are_distinguished(tmp_path):
    missing = csd.load_core_screen_deep(tmp_path, market="KR")
    assert missing.status == csd.DEEP_MISSING and missing.snapshot is None

    target = tmp_path / "core_screen_deep" / "KR_2026-08-03.json"
    target.parent.mkdir(parents=True, exist_ok=True)
    target.write_text("{broken", encoding="utf-8")
    corrupt = csd.load_core_screen_deep(tmp_path, market="KR")
    assert corrupt.status == csd.DEEP_UNREADABLE and corrupt.error


def test_unknown_axis_key_is_rejected_instead_of_silently_dropped(tmp_path):
    layer1 = _layer1()
    snapshot = _deep(layer1, [_facts(row.symbol) for row in layer1.rows[:12]])
    payload = snapshot.to_dict()
    payload["rows"][0]["axis_values"]["typo_axis"] = 1.0

    with pytest.raises(csd.CoreScreenDeepError):
        csd.CoreScreenDeepSnapshot.from_dict(payload)


def test_partial_snapshot_must_carry_a_reason():
    with pytest.raises(csd.CoreScreenDeepError):
        csd.CoreScreenDeepSnapshot(
            market="KR", trading_date="2026-08-03",
            generated_at_utc="2026-08-04T06:00:00+00:00", price_asof="20260803",
            layer1_trading_date="2026-08-03",
            weights=dict.fromkeys(csd.DEEP_ALL_FAMILIES, 0.25),
            partial=True,
        )


def test_deep_scores_by_date_indexes_every_snapshot(tmp_path):
    layer1 = _layer1()
    snapshot = _deep(layer1, _varied([row.symbol for row in layer1.rows[:12]]))
    csd.save_core_screen_deep_snapshot(snapshot, observe_dir=tmp_path)

    scores = csd.load_deep_scores_by_date(tmp_path, market="KR")

    assert set(scores) == {"2026-08-03"}
    assert set(scores["2026-08-03"]) == set(snapshot.score_by_symbol())
    for symbol, score in snapshot.score_by_symbol().items():
        assert scores["2026-08-03"][symbol] == pytest.approx(score, abs=0.005)


def test_written_snapshot_is_json_with_provenance(tmp_path):
    layer1 = _layer1()
    snapshot = _deep(layer1, [_facts(row.symbol) for row in layer1.rows[:12]])
    path = csd.save_core_screen_deep_snapshot(snapshot, observe_dir=tmp_path)

    payload = json.loads(path.read_text(encoding="utf-8"))
    provenance = payload["rows"][0]["provenance"]
    assert provenance["ttm_method"].startswith("YTD(")
    assert provenance["statement_scope"] == "CFS"
    assert provenance["annual_fiscal_year"] == 2025


# ══════════════════════════════════════════════════════════════════════════════════════
# 경계 — 2층 점수도 단타 랭킹에 주입되지 않는다(§G)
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


def test_scan_ranking_never_imports_the_deep_screen():
    consumers = [
        _REPO_ROOT / "stockbot" / "strategies" / "ranking" / "candidate_ranker.py",
        _REPO_ROOT / "stockbot" / "strategies" / "ranking" / "family_score_aggregator.py",
        _REPO_ROOT / "stockbot" / "strategies" / "ranking" / "swing_score.py",
        _REPO_ROOT / "stockbot" / "strategies" / "signals" / "enrich" / "__init__.py",
    ]
    offenders = {
        path.name: sorted(m for m in _imports_of(path) if "core_screen" in m)
        for path in consumers
        if path.exists() and any("core_screen" in m for m in _imports_of(path))
    }
    assert not offenders, f"단타 스캔 랭킹이 core 스크린(1층/2층)을 import 했다: {offenders}"


def test_deep_collector_and_trigger_never_import_the_order_path():
    for relative in (
        Path("stockbot") / "markets" / "kr" / "sources" / "dart_deep_financials.py",
        Path("stockbot") / "analysis" / "core_screen_analysis_trigger.py",
        Path("scripts") / "run_core_screen_deep.py",
    ):
        modules = _imports_of(_REPO_ROOT / relative)
        forbidden = [
            m for m in modules
            if m.startswith((
                "stockbot.execution", "stockbot.risk", "stockbot.app.runtime", "stockbot.app.runner",
                "stockbot.app.scan.scan_runner",
            ))
        ]
        assert not forbidden, f"{relative} 가 주문 경로를 import 했다: {forbidden}"


def test_deep_params_reject_incoherent_weights():
    with pytest.raises(ValueError):
        DeepScreenParams(weights={csd.DEEP_FAMILY_VALUE: 1.0})
    with pytest.raises(ValueError):
        DeepScreenParams(min_families=0)
