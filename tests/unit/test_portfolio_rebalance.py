"""KP-3c 리밸런스 제안 생성 테스트 — 순수 함수라 네트워크·파일 접촉 0(tmp_path 불필요).

잠그는 계약(매수와 감축이 **대칭이 아니다**):
  · 매수 = **목표까지**(§KP ⑥ 적립 산식) · 감축 = **15% 초과 시만 10%로**(§KP ③ 승자 강제매도 금지)
  · 밴드만 넘긴 오버웨이트는 제안하지 않고 `over_band_unproposed` 로 열거
  · 신규 현금 매수는 **회전율 캡 면제**(§KP ⑤ 회전율 0 리밸런싱) — 캡은 감축에만
  · 회전율 분자 미상 → 감축 **전부 억제**(fail-closed · 라벨만 UNKNOWN 금지)
  · 캡 잔여가 모자라면 전무가 아니라 **부분 제안**(partial_capped)
  · 자기모순 행은 **그 행만** 격리(plan 전체 예외 금지)
  · 최소 금액 문턱 미만은 억제(소액 재발화 차단)
  · 🔴 **매도 시그니처 lock**: 평단·수익률 순위·미실현 손익을 인자로도 산출 필드로도 받지 않는다
  · 회전율 집계는 조립 진단이 1건이라도 있으면 (None, None) — 조용한 fill 유실 금지
"""
from __future__ import annotations

import inspect
from dataclasses import fields
from datetime import date, timedelta
from types import SimpleNamespace

import pytest

from stockbot.learning.exit_attribution.closed_trade_builder import (
    ClosedTradeBuildResult,
    ClosedTradeDiagnostic,
    ClosedTradeDiagnosticCode,
)
from stockbot.portfolio import portfolio_rebalance as pr
from stockbot.shared.contracts import portfolio_ledger as pl
from stockbot.shared.contracts.trade_journal import (
    ClosedOutcome,
    ClosedTrade,
    EntrySnapshot,
    ExitReason,
    ExitTier,
    Market,
    TradeFill,
    TradeSide,
    TradeStatus,
)

EQUITY = 20_000_000.0
TRADE_DATE = "2026-08-10"        # 월요일 · 월말 창 밖(2026-08 마지막 3평일 = 27·28·31)


# ══════════════════════════════════════════════════════════════════════════════════════
# fixtures — DriftRow 는 compute_drift 산출 형상을 그대로 재현해 만든다
# ══════════════════════════════════════════════════════════════════════════════════════

def _row(
    symbol: str,
    *,
    target_frac: float,
    current_frac: float,
    sleeve: str | None = "CORE",
    equity: float = EQUITY,
    abs_band_pp: float = pl.DEFAULT_DRIFT_ABS_BAND_PP,
    rel_band_frac: float = pl.DEFAULT_DRIFT_REL_BAND_FRAC,
    status: str | None = None,
) -> pl.DriftRow:
    """compute_drift 와 같은 규칙으로 조립(밴드 = min(절대, 목표×상대) · 드리프트 = 현재-목표)."""
    band_pp = min(abs_band_pp, target_frac * 100.0 * rel_band_frac)
    drift_pp = (current_frac - target_frac) * 100.0
    exceeds = abs(drift_pp) > band_pp
    if status is None:
        if target_frac <= 0.0:
            status = pl.DRIFT_UNTARGETED
        elif current_frac <= 0.0:
            status = pl.DRIFT_NOT_HELD
        elif exceeds:
            status = pl.DRIFT_BAND_EXCEEDED
        else:
            status = pl.DRIFT_IN_BAND
    return pl.DriftRow(
        symbol=symbol,
        sleeve=sleeve,
        target_frac=target_frac,
        current_frac=current_frac,
        current_value_krw=current_frac * equity,
        drift_pp=drift_pp,
        band_pp=band_pp,
        status=status,
        exceeds_band=exceeds,
    )


def _plan(rows, **overrides) -> pr.RebalancePlan:
    kwargs = {
        "equity_krw": EQUITY,
        "cash_krw": EQUITY,          # 기본은 현금 넉넉(현금 규칙을 검사하는 테스트만 좁힌다)
        "trade_date": TRADE_DATE,
        "month_sold_frac": 0.0,      # 기본은 캡 여유(캡 규칙을 검사하는 테스트만 좁힌다)
    }
    kwargs.update(overrides)
    return pr.build_rebalance_plan(rows, **kwargs)


def _by_symbol(plan: pr.RebalancePlan) -> dict[str, pr.RebalanceProposal]:
    return {p.symbol: p for p in plan.proposals}


# ══════════════════════════════════════════════════════════════════════════════════════
# 1. 매수 = 목표까지 (§KP ⑥ 적립 산식 — 경계 복귀 아님)
# ══════════════════════════════════════════════════════════════════════════════════════

def test_in_band_row_produces_no_proposal() -> None:
    # 목표 4% · 현재 4.5% → 드리프트 0.5%p < 밴드 1.0%p → 거래하지 않는다.
    plan = _plan([_row("005930", target_frac=0.04, current_frac=0.045)])
    assert plan.proposals == ()
    assert plan.total_buy_notional_krw == 0.0
    assert plan.total_trim_notional_krw == 0.0


def test_underweight_buy_goes_all_the_way_to_target() -> None:
    # §KP ⑥ "(목표비중-현재비중)×자본" — 밴드 경계(3%)가 아니라 목표(4%)까지 산다.
    plan = _plan([_row("000660", target_frac=0.04, current_frac=0.02)])
    proposal = plan.proposals[0]
    assert proposal.action == pr.ACTION_BUY
    assert proposal.reason == pr.REASON_ACCUMULATE_UNDERWEIGHT
    assert proposal.proposed_frac == pytest.approx(0.04)          # 목표 그 자체
    assert proposal.proposed_frac == pytest.approx(proposal.target_frac)
    assert proposal.notional_krw == pytest.approx(0.02 * EQUITY)  # 400,000원
    assert plan.total_buy_notional_krw == pytest.approx(400_000.0)


def test_not_held_target_buys_the_full_target_weight() -> None:
    # 목표는 있는데 보유 0 = 최대 언더웨이트. status 로 걸렀다면 통째로 놓쳤을 행이다.
    plan = _plan([_row("373220", target_frac=0.04, current_frac=0.0)])
    proposal = plan.proposals[0]
    assert proposal.action == pr.ACTION_BUY
    assert proposal.reason == pr.REASON_ACCUMULATE_NOT_HELD
    assert proposal.proposed_frac == pytest.approx(0.04)
    assert proposal.notional_krw == pytest.approx(800_000.0)


def test_band_is_only_a_threshold_not_a_destination() -> None:
    # caller 가 밴드를 넓히면 "발화 여부"만 바뀌고 목적지는 항상 목표다(밴드 재계산·이원화 0).
    narrow = _row("A", target_frac=0.04, current_frac=0.03, rel_band_frac=0.1)   # 밴드 0.4%p → 발화
    wide = _row("B", target_frac=0.04, current_frac=0.03, rel_band_frac=0.9)     # 밴드 3.6%p → 침묵
    assert narrow.exceeds_band is True and wide.exceeds_band is False
    plan = _plan([narrow, wide])
    assert [p.symbol for p in plan.proposals] == ["A"]
    assert plan.proposals[0].proposed_frac == pytest.approx(0.04)


# ══════════════════════════════════════════════════════════════════════════════════════
# 2. 감축 = 승자 트림 전용 (§KP ③ 15% 초과 → 10% · 승자 강제매도 금지)
# ══════════════════════════════════════════════════════════════════════════════════════

def test_over_band_overweight_is_not_proposed_but_is_listed() -> None:
    # 목표 4% · 현재 7% → 밴드(1%p) 초과지만 15% 이하라 팔지 않는다. 숨기지도 않는다.
    plan = _plan([_row("005930", target_frac=0.04, current_frac=0.07)])
    assert plan.proposals == ()
    assert plan.over_band_unproposed == ("005930",)
    assert any("승자 보유" in note for note in plan.notes)
    assert plan.total_trim_notional_krw == 0.0


def test_winner_above_trigger_is_trimmed_to_the_cap_not_to_target() -> None:
    # 현재 16% > 트리거 15% → 10%(단일종목 진입 캡)까지만 줄인다. 목표(4%)까지 팔지 않는다.
    plan = _plan(
        [_row("005930", target_frac=0.04, current_frac=0.16)],
        month_sold_frac=0.0,
        turnover_cap_frac=1.0,        # 캡 영향 배제(트림 자체를 본다)
    )
    proposal = plan.proposals[0]
    assert proposal.action == pr.ACTION_TRIM
    assert proposal.reason == pr.REASON_WINNER_TRIM
    assert proposal.proposed_frac == pytest.approx(0.10)
    assert proposal.proposed_frac == pytest.approx(pl.SINGLE_NAME_ENTRY_CAP_FRAC)
    assert proposal.notional_krw == pytest.approx(0.06 * EQUITY)   # 1,200,000원
    assert plan.over_band_unproposed == ()


def test_winner_trim_trigger_is_independent_of_the_band() -> None:
    # 밴드를 아무리 넓게 잡아도 집중 상한은 풀리지 않는다(§③은 밴드 규칙이 아니다).
    row = _row("005930", target_frac=0.10, current_frac=0.16, abs_band_pp=50.0, rel_band_frac=5.0)
    assert row.exceeds_band is False                 # 밴드로는 침묵하는 행
    plan = _plan([row], turnover_cap_frac=1.0)
    assert plan.proposals[0].action == pr.ACTION_TRIM
    assert plan.proposals[0].proposed_frac == pytest.approx(0.10)


def test_exactly_at_trigger_is_not_trimmed() -> None:
    # "15% 초과 시만" — 경계값(정확히 15%)은 승자 보유.
    plan = _plan([_row("005930", target_frac=0.04, current_frac=0.15)], turnover_cap_frac=1.0)
    assert plan.proposals == ()
    assert plan.over_band_unproposed == ("005930",)


def test_trim_target_must_be_below_trigger() -> None:
    with pytest.raises(pr.RebalanceError, match="winner_trim_target_frac"):
        _plan([], winner_trim_target_frac=0.2, winner_trim_trigger_frac=0.15)


# ══════════════════════════════════════════════════════════════════════════════════════
# 3. UNTARGETED 경계
# ══════════════════════════════════════════════════════════════════════════════════════

def test_untargeted_holding_is_listed_but_never_proposed() -> None:
    rows = [
        _row("111111", target_frac=0.0, current_frac=0.18, sleeve=None),   # 단타 잔여(15% 초과)
        _row("005930", target_frac=0.04, current_frac=0.02),
    ]
    plan = _plan(rows)
    assert plan.untargeted_symbols == ("111111",)
    assert [p.symbol for p in plan.proposals] == ["005930"]      # 트림 대상도 아니다
    assert any("목표 없는 보유" in note for note in plan.notes)
    assert any("희석" in note for note in plan.notes)


# ══════════════════════════════════════════════════════════════════════════════════════
# 4. 신규 현금 = 최대 언더웨이트 먼저
# ══════════════════════════════════════════════════════════════════════════════════════

def test_buys_are_ordered_by_largest_underweight_and_cash_suppresses_the_tail() -> None:
    rows = [
        _row("BBB", target_frac=0.04, current_frac=0.02),    # 드리프트 -2.0%p · 400,000원
        _row("CCC", target_frac=0.04, current_frac=0.028),   # 드리프트 -1.2%p · 240,000원
        _row("AAA", target_frac=0.04, current_frac=0.0),     # 드리프트 -4.0%p · 800,000원
    ]
    plan = _plan(rows, cash_krw=1_000_000.0)
    assert [p.symbol for p in plan.proposals] == ["AAA", "BBB", "CCC"]

    proposals = _by_symbol(plan)
    assert proposals["AAA"].suppressed is False
    assert proposals["AAA"].notional_krw == pytest.approx(800_000.0)
    # **부분 적립**(§⑥ "현금 도착 즉시 투입"): 남은 현금 200,000 은 다음 우선순위에 넣는다 —
    # 전부 억제하면 그 현금이 dry powder 로 논다(§① 금지). 원 목적지는 uncapped 에 보존된다.
    assert proposals["BBB"].suppressed is False
    assert proposals["BBB"].partial_capped is True
    assert proposals["BBB"].notional_krw == pytest.approx(200_000.0)
    assert proposals["BBB"].uncapped_proposed_frac == pytest.approx(0.04)
    # CCC 는 현금이 완전히 소진돼 억제 — 작은 제안을 끼워 넣어 우선순위를 흔들지 않는다.
    assert proposals["CCC"].suppress_reason == pr.SUPPRESS_CASH_EXHAUSTED
    assert plan.suppressed_count == 1
    assert plan.total_buy_notional_krw == pytest.approx(1_000_000.0)
    assert plan.actionable == (proposals["AAA"], proposals["BBB"])


def test_partial_accumulation_is_skipped_below_the_cost_threshold() -> None:
    """남은 현금이 최소 문턱보다 작으면 부분 적립을 만들지 않는다(먼지 제안 금지)."""
    rows = [
        _row("AAA", target_frac=0.04, current_frac=0.0),     # 800,000원
        _row("BBB", target_frac=0.04, current_frac=0.02),    # 400,000원
    ]
    plan = _plan(rows, cash_krw=800_000.0 + 50_000.0)        # 잔여 50,000 < 문턱 100,000
    proposals = _by_symbol(plan)
    assert proposals["AAA"].suppressed is False
    assert proposals["BBB"].suppress_reason == pr.SUPPRESS_CASH_EXHAUSTED
    assert plan.total_buy_notional_krw == pytest.approx(800_000.0)


def test_trims_are_independent_of_cash() -> None:
    plan = _plan(
        [_row("005930", target_frac=0.04, current_frac=0.16)],
        cash_krw=0.0, turnover_cap_frac=1.0,
    )
    assert plan.proposals[0].action == pr.ACTION_TRIM
    assert plan.proposals[0].suppressed is False
    assert plan.total_trim_notional_krw == pytest.approx(0.06 * EQUITY)


def test_trims_are_ordered_by_largest_weight_first() -> None:
    rows = [
        _row("SMALL", target_frac=0.04, current_frac=0.155),
        _row("BIG", target_frac=0.04, current_frac=0.30),
    ]
    plan = _plan(rows, turnover_cap_frac=1.0)
    assert [p.symbol for p in plan.proposals] == ["BIG", "SMALL"]


# ══════════════════════════════════════════════════════════════════════════════════════
# 5. 회전율 캡 — 감축 전용 · 신규 현금 면제 · fail-closed · 부분 집행
# ══════════════════════════════════════════════════════════════════════════════════════

def test_new_cash_buys_are_exempt_from_the_turnover_cap() -> None:
    # §KP ⑤ "신규 현금은 최대 언더웨이트 먼저(회전율 0 리밸런싱)" — 이미 캡을 다 쓴 달에도 산다.
    plan = _plan(
        [_row("373220", target_frac=0.04, current_frac=0.0)],
        month_sold_frac=0.99,                       # 매도는 이미 캡을 한참 넘긴 상태
    )
    assert plan.proposals[0].action == pr.ACTION_BUY
    assert plan.proposals[0].suppressed is False
    assert plan.total_buy_notional_krw == pytest.approx(800_000.0)


def test_buy_side_turnover_is_not_an_input_at_all() -> None:
    # 매수 회전율 인자가 시그니처에 없다 = 면제가 코드로 못 박혔다(라벨 아님).
    assert "month_bought_frac" not in inspect.signature(pr.build_rebalance_plan).parameters


def test_unknown_sell_turnover_fails_closed_on_trims() -> None:
    rows = [
        _row("WINNER", target_frac=0.04, current_frac=0.16),
        _row("BUYME", target_frac=0.04, current_frac=0.02),
    ]
    plan = _plan(rows, month_sold_frac=None)
    proposals = _by_symbol(plan)
    assert plan.turnover_cap_status == pr.TURNOVER_CAP_UNKNOWN
    assert proposals["WINNER"].suppress_reason == pr.SUPPRESS_TURNOVER_UNKNOWN   # 팔지 않는다
    assert proposals["BUYME"].suppressed is False                                # 매수는 무관
    assert plan.total_trim_notional_krw == 0.0
    assert any("회전율 하드 캡을 판정할 수 없다" in note for note in plan.notes)


def test_exhausted_sell_cap_suppresses_the_trim() -> None:
    plan = _plan(
        [_row("005930", target_frac=0.04, current_frac=0.16)],
        month_sold_frac=pr.CORE_MONTHLY_TURNOVER_CAP_FRAC,     # 잔여 0
    )
    assert plan.proposals[0].suppress_reason == pr.SUPPRESS_TURNOVER_CAP
    assert plan.turnover_cap_status == pr.TURNOVER_CAP_CAPPED


def test_cap_remainder_produces_a_partial_trim_not_all_or_nothing() -> None:
    # 15.5% → 10% 는 5.5%p 인데 월 캡은 3% — 전무로 막으면 집중이 영원히 안 풀린다.
    plan = _plan([_row("005930", target_frac=0.04, current_frac=0.155)], month_sold_frac=0.0)
    proposal = plan.proposals[0]
    assert proposal.suppressed is False
    assert proposal.partial_capped is True
    assert proposal.uncapped_proposed_frac == pytest.approx(0.10)   # 원래 목적지 보존
    assert proposal.proposed_frac == pytest.approx(0.125)           # 15.5% - 3%
    assert proposal.notional_krw == pytest.approx(0.03 * EQUITY)    # 600,000원
    assert plan.turnover_cap_status == pr.TURNOVER_CAP_CAPPED
    assert plan.total_trim_notional_krw == pytest.approx(600_000.0)


def test_partial_cap_consumes_the_budget_for_later_trims() -> None:
    rows = [
        _row("BIG", target_frac=0.04, current_frac=0.20),      # 10%p 필요 → 3% 만 부분 집행
        _row("SECOND", target_frac=0.04, current_frac=0.16),   # 남은 한도 0 → 억제
    ]
    plan = _plan(rows, month_sold_frac=0.0)
    proposals = _by_symbol(plan)
    assert proposals["BIG"].partial_capped is True
    assert proposals["BIG"].proposed_frac == pytest.approx(0.17)
    assert proposals["SECOND"].suppress_reason == pr.SUPPRESS_TURNOVER_CAP


def test_partial_trim_below_cost_threshold_is_suppressed() -> None:
    # 캡 잔여가 먼지만큼 남았으면 그 먼지를 팔지 않는다(부분 절단 후 문턱 재적용).
    plan = _plan(
        [_row("005930", target_frac=0.04, current_frac=0.16)],
        month_sold_frac=pr.CORE_MONTHLY_TURNOVER_CAP_FRAC - 0.0001,   # 잔여 0.01%p = 2,000원
    )
    proposal = plan.proposals[0]
    assert proposal.partial_capped is True
    assert proposal.suppress_reason == pr.SUPPRESS_BELOW_COST_THRESHOLD


# ══════════════════════════════════════════════════════════════════════════════════════
# 6. 최소 금액 문턱 (비용 대비 먼지 제안 차단)
# ══════════════════════════════════════════════════════════════════════════════════════

def test_default_threshold_suppresses_dust_on_a_small_account() -> None:
    # 자본 100만원: 목표 4% · 현재 2% → 20,000원 제안 = 기본 문턱(100,000) 미만.
    small = 1_000_000.0
    plan = _plan(
        [_row("005930", target_frac=0.04, current_frac=0.02, equity=small)],
        equity_krw=small, cash_krw=small,
    )
    assert plan.min_proposal_notional_krw == pr.MIN_PROPOSAL_NOTIONAL_KRW
    assert plan.proposals[0].suppress_reason == pr.SUPPRESS_BELOW_COST_THRESHOLD
    assert plan.total_buy_notional_krw == 0.0


def test_threshold_is_caller_overridable_and_dust_does_not_eat_cash() -> None:
    rows = [
        _row("DUST", target_frac=0.04, current_frac=0.028),   # 240,000원 → 문턱 미만
        _row("REAL", target_frac=0.04, current_frac=0.0),     # 800,000원
    ]
    # 현금은 800,000 뿐 — 먼지가 예산을 먼저 먹으면 REAL 이 밀려난다(그래서 먼지를 먼저 뺀다).
    plan = _plan(rows, cash_krw=800_000.0, min_proposal_notional_krw=300_000.0)
    proposals = _by_symbol(plan)
    assert proposals["DUST"].suppress_reason == pr.SUPPRESS_BELOW_COST_THRESHOLD
    assert proposals["REAL"].suppressed is False
    assert plan.total_buy_notional_krw == pytest.approx(800_000.0)


def test_cost_constants_match_the_measured_kr_cost_model() -> None:
    # 문턱의 근거로 인용한 편도 비용이 실제 cost_model 과 같은 값인지 잠근다.
    assert round(pr.ONE_WAY_BUY_COST_PCT, 6) == 0.065
    assert round(pr.ONE_WAY_SELL_COST_PCT, 6) == 0.265
    assert pr.ONE_WAY_SELL_COST_PCT > pr.ONE_WAY_BUY_COST_PCT * 3.0    # 매도가 훨씬 비싸다


# ══════════════════════════════════════════════════════════════════════════════════════
# 7. 비거래일 · 월말/분기말 회피
# ══════════════════════════════════════════════════════════════════════════════════════

def test_month_end_window_suppresses_the_whole_plan() -> None:
    # 2026-08 의 마지막 3평일 = 27(목)·28(금)·31(월). 27일은 창 안.
    rows = [
        _row("AAA", target_frac=0.04, current_frac=0.0),
        _row("BBB", target_frac=0.04, current_frac=0.16),
    ]
    plan = _plan(rows, trade_date="2026-08-27")
    assert plan.month_end_suppressed is True
    assert all(p.suppressed for p in plan.proposals)
    assert {p.suppress_reason for p in plan.proposals} == {pr.SUPPRESS_MONTH_END}
    assert plan.actionable == ()
    assert any("월말/분기말 회피 창" in note for note in plan.notes)


def test_day_before_month_end_window_is_not_suppressed() -> None:
    plan = _plan([_row("AAA", target_frac=0.04, current_frac=0.0)], trade_date="2026-08-26")
    assert plan.month_end_suppressed is False
    assert plan.proposals[0].suppressed is False


def test_weekend_trade_date_suppresses_the_whole_plan() -> None:
    # 2026-08-08 = 토요일. 월말 창과 별개의 사유로 전 제안을 보류한다.
    plan = _plan([_row("AAA", target_frac=0.04, current_frac=0.0)], trade_date="2026-08-08")
    assert plan.non_trading_date is True
    assert plan.month_end_suppressed is False
    assert plan.proposals[0].suppress_reason == pr.SUPPRESS_NON_TRADING_DATE
    assert any("거래일이 아니다" in note for note in plan.notes)


def test_weekday_is_not_flagged_as_non_trading() -> None:
    assert pr.is_weekend(date(2026, 8, 10)) is False
    assert _plan([]).non_trading_date is False


def test_month_end_window_covers_quarter_end() -> None:
    # 분기말은 월말의 부분집합이라 별도 창을 두지 않는다 — 2026-09-30(수)이 9월 마지막 평일.
    assert pr.in_month_end_window(date(2026, 9, 30), trading_days=3) is True


def test_month_end_window_skips_weekends() -> None:
    assert pr.last_weekdays_of_month(date(2026, 8, 15), 3) == (
        date(2026, 8, 27), date(2026, 8, 28), date(2026, 8, 31),
    )


def test_month_end_window_can_be_disabled() -> None:
    plan = _plan(
        [_row("AAA", target_frac=0.04, current_frac=0.0)],
        trade_date="2026-08-31",
        month_end_avoid_trading_days=0,
    )
    assert plan.month_end_suppressed is False
    assert plan.proposals[0].suppressed is False


def test_calendar_limit_is_always_stated() -> None:
    plan = _plan([_row("AAA", target_frac=0.04, current_frac=0.0)])
    assert pr.MONTH_END_CALENDAR_NOTE in plan.notes
    assert "휴장일" in pr.MONTH_END_CALENDAR_NOTE


def test_cash_reason_survives_plan_wide_override() -> None:
    # 월말 억제가 더 구체적인 사유(현금 소진)를 덮어쓰지 않는다.
    plan = _plan(
        [_row("AAA", target_frac=0.04, current_frac=0.0)],
        cash_krw=0.0,
        trade_date="2026-08-31",
    )
    assert plan.month_end_suppressed is True
    assert plan.proposals[0].suppress_reason == pr.SUPPRESS_CASH_EXHAUSTED


# ══════════════════════════════════════════════════════════════════════════════════════
# 8. 자기모순 행 격리 (plan 전체 예외 금지 · 반올림 경계)
# ══════════════════════════════════════════════════════════════════════════════════════

def test_one_bad_row_is_isolated_and_the_rest_of_the_plan_survives() -> None:
    # 행 하나만의 결함(목표가 단일종목 캡 초과)은 그 행만 막고 그날 리밸런스를 죽이지 않는다.
    rows = [
        _row("GOOD", target_frac=0.04, current_frac=0.0),
        _row("BAD", target_frac=0.2, current_frac=0.05),
    ]
    plan = _plan(rows)
    proposals = _by_symbol(plan)
    assert plan.inconsistent_rows == ("BAD",)
    assert proposals["BAD"].suppress_reason == pr.SUPPRESS_INCONSISTENT_ROW
    assert proposals["GOOD"].suppressed is False                    # plan 은 살아 있다
    assert any("그 행만 제안 억제" in note for note in plan.notes)


@pytest.mark.parametrize("gap", [0.0, 1e-12, -1e-12])
def test_rounding_boundary_row_is_isolated_not_raised(gap: float) -> None:
    # 드리프트는 "언더웨이트 이탈"이라는데 목표와 현재가 반올림 오차 안에서 같은 행.
    # 예외로 plan 을 죽이지 않고 그 행만 격리한다(양방향 epsilon 대칭).
    row = pl.DriftRow(
        symbol="EDGE", sleeve="CORE", target_frac=0.04, current_frac=0.04 - gap,
        current_value_krw=(0.04 - gap) * EQUITY, drift_pp=-0.000001, band_pp=1.0,
        status=pl.DRIFT_BAND_EXCEEDED, exceeds_band=True,
    )
    plan = _plan([row, _row("GOOD", target_frac=0.04, current_frac=0.0)])
    proposals = _by_symbol(plan)
    assert proposals["EDGE"].suppress_reason == pr.SUPPRESS_INCONSISTENT_ROW
    assert proposals["GOOD"].suppressed is False
    assert plan.inconsistent_rows == ("EDGE",)


def test_target_above_single_name_cap_is_isolated() -> None:
    # 원장이 애초에 막는 목표(> 10%)가 행으로 들어오면 그 행만 격리한다.
    plan = _plan([_row("OVERCAP", target_frac=0.2, current_frac=0.05)])
    assert plan.inconsistent_rows == ("OVERCAP",)
    assert plan.proposals[0].suppress_reason == pr.SUPPRESS_INCONSISTENT_ROW


def test_negative_band_row_is_isolated() -> None:
    row = _row("NEG", target_frac=0.04, current_frac=0.02)
    broken = pl.DriftRow(**{**row.to_dict(), "band_pp": -1.0, "exceeds_band": True})
    plan = _plan([broken])
    assert plan.inconsistent_rows == ("NEG",)
    assert plan.proposals[0].suppress_reason == pr.SUPPRESS_INCONSISTENT_ROW


def test_wrong_equity_suppresses_the_whole_plan_instead_of_raising() -> None:
    # 자본은 plan 단위 입력이라 한 행에서 어긋나면 **모든** 금액이 거짓이다 → 예외 대신 전량 보류.
    rows = [
        _row("A", target_frac=0.04, current_frac=0.02),   # 보유가치가 증거를 준다
        _row("B", target_frac=0.04, current_frac=0.0),    # 미보유 → 증거 없음(탐지 한계)
    ]
    plan = _plan(rows, equity_krw=EQUITY / 2, cash_krw=EQUITY)
    assert plan.inconsistent_rows == ("A",)              # 증거를 준 행만 열거된다
    assert all(p.suppress_reason == pr.SUPPRESS_INCONSISTENT_ROW for p in plan.proposals)
    assert plan.actionable == ()                          # 미보유 행의 제안도 함께 보류
    assert any("모든** 금액이" in note or "모든" in note for note in plan.notes)


def test_all_zero_value_rows_cannot_prove_an_equity_mismatch() -> None:
    # 정직 표기: 미보유(보유가치 0) 행만 있으면 자본이 틀려도 증거가 없다 → 그대로 제안된다.
    plan = _plan([_row("B", target_frac=0.04, current_frac=0.0)], equity_krw=EQUITY / 2)
    assert plan.inconsistent_rows == ()
    assert plan.proposals[0].suppressed is False
    assert plan.proposals[0].notional_krw == pytest.approx(0.04 * EQUITY / 2)


# ══════════════════════════════════════════════════════════════════════════════════════
# 9. 🔴 매도 시그니처 lock (§KP ⑥ — 라벨 차단의 최종 집행)
# ══════════════════════════════════════════════════════════════════════════════════════

_FORBIDDEN_TOKENS = (
    "avg_entry", "avg_price", "entry_price", "cost_basis",
    "pnl", "profit", "unrealized", "realized", "return_rank", "pnl_rank",
)


def test_build_rebalance_plan_signature_has_no_pnl_or_average_entry_inputs() -> None:
    params = set(inspect.signature(pr.build_rebalance_plan).parameters)
    offenders = [p for p in params if any(token in p.lower() for token in _FORBIDDEN_TOKENS)]
    assert offenders == [], f"매도 결정 입력에 금지 계열이 들어왔다: {offenders}"
    assert pl.FORBIDDEN_REMOVE_INPUTS.isdisjoint(params)


def test_proposal_output_carries_no_pnl_or_average_entry_field() -> None:
    names = {f.name for f in fields(pr.RebalanceProposal)}
    offenders = [n for n in names if any(token in n.lower() for token in _FORBIDDEN_TOKENS)]
    assert offenders == [], f"제안 산출에 금지 계열 필드가 있다: {offenders}"
    assert pl.FORBIDDEN_REMOVE_INPUTS.isdisjoint(names)


def test_trim_reason_vocabulary_is_machine_only() -> None:
    assert pr.PROPOSAL_REASONS.isdisjoint(pl.FORBIDDEN_REMOVE_INPUTS)
    rows = [
        _row("AAA", target_frac=0.04, current_frac=0.16),
        _row("BBB", target_frac=0.04, current_frac=0.19),
    ]
    trims = [p for p in _plan(rows, turnover_cap_frac=1.0).proposals if p.action == pr.ACTION_TRIM]
    assert len(trims) == 2
    assert {p.reason for p in trims} == {pr.REASON_WINNER_TRIM}


# ══════════════════════════════════════════════════════════════════════════════════════
# 10. 입력 검증 (호출부 계약 위반만 raise)
# ══════════════════════════════════════════════════════════════════════════════════════

def test_zero_equity_is_rejected() -> None:
    with pytest.raises(pr.RebalanceError):
        _plan([], equity_krw=0.0)


def test_negative_cash_is_rejected() -> None:
    with pytest.raises(pr.RebalanceError):
        _plan([], cash_krw=-1.0)


def test_malformed_trade_date_is_rejected() -> None:
    with pytest.raises(pr.RebalanceError):
        _plan([], trade_date="2026-8-10")


def test_duplicate_symbol_rows_are_rejected() -> None:
    rows = [
        _row("005930", target_frac=0.04, current_frac=0.02),
        _row("005930", target_frac=0.04, current_frac=0.03),
    ]
    with pytest.raises(pr.RebalanceError, match="duplicate"):
        _plan(rows)


def test_suppressed_proposal_requires_a_reason() -> None:
    with pytest.raises(pr.RebalanceError):
        pr.RebalanceProposal(
            symbol="005930", sleeve="CORE", action=pr.ACTION_BUY,
            current_frac=0.0, target_frac=0.04, proposed_frac=0.04,
            notional_krw=1.0, reason=pr.REASON_ACCUMULATE_NOT_HELD, suppressed=True,
        )


def test_partial_capped_proposal_must_keep_its_original_destination() -> None:
    with pytest.raises(pr.RebalanceError, match="uncapped_proposed_frac"):
        pr.RebalanceProposal(
            symbol="005930", sleeve="CORE", action=pr.ACTION_TRIM,
            current_frac=0.16, target_frac=0.04, proposed_frac=0.13,
            notional_krw=1.0, reason=pr.REASON_WINNER_TRIM, partial_capped=True,
        )


# ══════════════════════════════════════════════════════════════════════════════════════
# 11. compute_drift 와의 관통
# ══════════════════════════════════════════════════════════════════════════════════════

def _target_set() -> pl.PortfolioTargetSet:
    admission = pl.PortfolioAdmission(
        source="COMPANY_ANALYSIS",
        asof_utc="2026-08-03T02:00:00+00:00",
        analysis_revision="rev-1",
    )
    targets = tuple(
        pl.PortfolioTarget(
            symbol=symbol, sleeve="CORE", target_weight_frac=0.04,
            admission=admission, added_date="2026-08-03",
            reason_codes=("core_accumulation",),
        )
        for symbol in ("000660", "005930", "035420")
    )
    return pl.PortfolioTargetSet(
        revision=1, asof_utc="2026-08-03T02:00:00+00:00", mode="counterfactual", targets=targets,
    )


def test_plan_consumes_real_compute_drift_rows() -> None:
    rows = pl.compute_drift(
        _target_set(),
        {
            "005930": 0.07 * EQUITY,     # 밴드 초과 오버웨이트지만 15% 이하 → 승자 보유
            "000660": 0.02 * EQUITY,     # 언더웨이트 → 목표까지 매수
            "035420": 0.18 * EQUITY,     # 15% 초과 → 10% 로 트림(캡에 부분 절단)
        },
        EQUITY,
    )
    plan = _plan(rows, cash_krw=1_000_000.0, month_sold_frac=0.0)
    proposals = _by_symbol(plan)
    assert plan.over_band_unproposed == ("005930",)
    assert proposals["000660"].action == pr.ACTION_BUY
    assert proposals["000660"].proposed_frac == pytest.approx(0.04)
    assert proposals["000660"].notional_krw == pytest.approx(400_000.0)
    assert proposals["035420"].action == pr.ACTION_TRIM
    assert proposals["035420"].partial_capped is True
    assert proposals["035420"].proposed_frac == pytest.approx(0.15)   # 18% - 3% 캡
    assert proposals["035420"].uncapped_proposed_frac == pytest.approx(0.10)
    assert plan.inconsistent_rows == ()


# ══════════════════════════════════════════════════════════════════════════════════════
# 12. 월간 회전율 집계 (core 체결 원장 · 진단 손실 방어)
# ══════════════════════════════════════════════════════════════════════════════════════

def _entry(trade_id: str, symbol: str, ts: str, *, qty: int, price: float) -> EntrySnapshot:
    return EntrySnapshot(
        trade_id=trade_id,
        symbol=symbol,
        market=Market.KOSPI,
        side=TradeSide.LONG,
        entry_decision_ts=ts,
        target_qty=qty,
        entry_avg_fill_price_krw=price,
        initial_stop_price_krw=price * 0.95,
        initial_risk_per_share_krw=price * 0.05,
        # core 원장 표식 — 이 함수는 core 체결 원장의 trade 를 받는다(shadow 단타 book 아님).
        strategy_id="core_accumulation",
    )


def _fill(qty: int, price: float, ts: str, **kw) -> TradeFill:
    # ⚠️ 진입·청산 fill 이 둘 다 side=LONG 인 것이 실제 저널의 형상이다(shadow_lifecycle._emit_fill).
    return TradeFill(side=TradeSide.LONG, qty=qty, price_krw=price, ts=ts, **kw)


def _core_trade() -> ClosedTrade:
    """진입 10주 + 불타기 5주 → 부분청산 6주 + 최종청산 9주(전부 2026-08)."""
    return ClosedTrade(
        entry=_entry("t1", "005930", "2026-08-05T00:30:00+00:00", qty=10, price=100_000.0),
        status=TradeStatus.CLOSED,
        outcome=ClosedOutcome(
            exit_reason=ExitReason.TAKE_PROFIT,
            exit_tier=ExitTier.FINAL,
            closed_qty=15,
            exit_decision_ts="2026-08-07T05:00:00+00:00",
            # 두 청산 leg 누적 VWAP = (6×120,000 + 9×130,000) / 15
            exit_avg_fill_price_krw=126_000.0,
        ),
        fills=(
            _fill(10, 100_000.0, "2026-08-05T00:30:00+00:00", tranche_id=1),
            _fill(5, 110_000.0, "2026-08-06T01:00:00+00:00", is_pyramid=True, pyramid_count=1),
            _fill(6, 120_000.0, "2026-08-07T02:00:00+00:00"),
            _fill(9, 130_000.0, "2026-08-07T05:00:00+00:00"),
        ),
    )


def _clean_result(*trades: ClosedTrade) -> ClosedTradeBuildResult:
    return ClosedTradeBuildResult(
        trades=tuple(trades), diagnostics=(),
        group_total=len(trades), assembled_trade_total=len(trades), skipped_trade_total=0,
    )


def test_monthly_turnover_splits_entry_and_exit_without_side_field() -> None:
    bought, sold = pr.monthly_turnover_from_closed_trades(
        [_core_trade()], equity_krw=EQUITY, year_month="2026-08",
    )
    # 매수 = 10×100,000 + 5×110,000 = 1,550,000 · 매도 = 15×126,000 = 1,890,000
    assert bought == pytest.approx(1_550_000.0 / EQUITY)
    assert sold == pytest.approx(1_890_000.0 / EQUITY)


def test_monthly_turnover_accepts_the_build_result_directly() -> None:
    bought, sold = pr.monthly_turnover_from_closed_trades(
        _clean_result(_core_trade()), equity_krw=EQUITY, year_month="2026-08",
    )
    assert bought == pytest.approx(0.0775)
    assert sold == pytest.approx(0.0945)


def test_monthly_turnover_is_unknown_when_the_ledger_lost_a_fill() -> None:
    # MALFORMED_FILL 1건 = 그 trade 의 매수 금액이 통째로 빠진 합계 → 캡을 뚫는 방향으로 틀린다.
    result = ClosedTradeBuildResult(
        trades=(_core_trade(),),
        diagnostics=(ClosedTradeDiagnostic(
            ClosedTradeDiagnosticCode.MALFORMED_FILL, "t1", "ev-1", ("FILL",), "bad qty",
        ),),
        group_total=1, assembled_trade_total=1, skipped_trade_total=0,
    )
    assert pr.monthly_turnover_from_closed_trades(
        result, equity_krw=EQUITY, year_month="2026-08",
    ) == (None, None)


def test_monthly_turnover_is_unknown_when_a_trade_group_was_skipped() -> None:
    result = ClosedTradeBuildResult(
        trades=(_core_trade(),), diagnostics=(),
        group_total=2, assembled_trade_total=1, skipped_trade_total=1,
    )
    assert pr.monthly_turnover_from_closed_trades(
        result, equity_krw=EQUITY, year_month="2026-08",
    ) == (None, None)


def test_monthly_turnover_diagnostics_can_be_passed_alongside_a_plain_list() -> None:
    diagnostics = (ClosedTradeDiagnostic(
        ClosedTradeDiagnosticCode.CONFLICTING_EVENT_ID, "t1", "ev-1", ("FILL",), "conflict",
    ),)
    assert pr.monthly_turnover_from_closed_trades(
        [_core_trade()], equity_krw=EQUITY, year_month="2026-08", diagnostics=diagnostics,
    ) == (None, None)


def test_monthly_turnover_rejects_two_sources_of_diagnostics() -> None:
    with pytest.raises(pr.RebalanceError, match="진단의 출처가 둘"):
        pr.monthly_turnover_from_closed_trades(
            _clean_result(_core_trade()), equity_krw=EQUITY, year_month="2026-08",
            skipped_trade_total=1,
        )


def test_monthly_turnover_ignores_trades_from_other_months() -> None:
    bought, sold = pr.monthly_turnover_from_closed_trades(
        [_core_trade()], equity_krw=EQUITY, year_month="2026-07",
    )
    assert (bought, sold) == (0.0, 0.0)


def test_monthly_turnover_denominator_choice_moves_the_verdict() -> None:
    # 분모 규약(월초 자본)이 근사라는 사실을 수치로 고정 — 분모가 10% 크면 회전율은 1/1.1 배.
    _, base = pr.monthly_turnover_from_closed_trades(
        [_core_trade()], equity_krw=EQUITY, year_month="2026-08",
    )
    _, bigger = pr.monthly_turnover_from_closed_trades(
        [_core_trade()], equity_krw=EQUITY * 1.1, year_month="2026-08",
    )
    assert base is not None and bigger is not None
    assert bigger == pytest.approx(base / 1.1, rel=1e-6)


def test_monthly_turnover_open_trade_with_single_fill_counts_as_bought() -> None:
    trade = ClosedTrade(
        entry=_entry("t2", "000660", "2026-08-11T00:30:00+00:00", qty=4, price=50_000.0),
        status=TradeStatus.OPEN,
        fills=(_fill(4, 50_000.0, "2026-08-11T00:30:00+00:00"),),
    )
    bought, sold = pr.monthly_turnover_from_closed_trades(
        [trade], equity_krw=EQUITY, year_month="2026-08",
    )
    assert bought == pytest.approx(200_000.0 / EQUITY)
    assert sold == 0.0


def test_monthly_turnover_open_trade_with_multiple_fills_is_unknown() -> None:
    # 미청산 + fill 2건 = 부분청산이 섞였는지 알 수 없다 → 0 으로 강등하지 않고 미상.
    trade = ClosedTrade(
        entry=_entry("t3", "000660", "2026-08-11T00:30:00+00:00", qty=4, price=50_000.0),
        status=TradeStatus.OPEN,
        fills=(
            _fill(4, 50_000.0, "2026-08-11T00:30:00+00:00"),
            _fill(2, 55_000.0, "2026-08-12T02:00:00+00:00"),
        ),
    )
    assert pr.monthly_turnover_from_closed_trades(
        [trade], equity_krw=EQUITY, year_month="2026-08",
    ) == (None, None)


def test_monthly_turnover_month_straddling_trade_is_unknown() -> None:
    trade = ClosedTrade(
        entry=_entry("t4", "005930", "2026-07-30T00:30:00+00:00", qty=10, price=100_000.0),
        status=TradeStatus.CLOSED,
        outcome=ClosedOutcome(
            exit_reason=ExitReason.TAKE_PROFIT, exit_tier=ExitTier.NONE, closed_qty=10,
            exit_decision_ts="2026-08-03T05:00:00+00:00", exit_avg_fill_price_krw=110_000.0,
        ),
        fills=(
            _fill(10, 100_000.0, "2026-07-30T00:30:00+00:00"),
            _fill(10, 110_000.0, "2026-08-03T05:00:00+00:00"),
        ),
    )
    assert pr.monthly_turnover_from_closed_trades(
        [trade], equity_krw=EQUITY, year_month="2026-08",
    ) == (None, None)
    # 그 달을 건드리지 않는 조회는 오염되지 않는다.
    assert pr.monthly_turnover_from_closed_trades(
        [trade], equity_krw=EQUITY, year_month="2026-06",
    ) == (0.0, 0.0)


def test_monthly_turnover_one_unknown_trade_poisons_the_whole_month() -> None:
    open_multi = ClosedTrade(
        entry=_entry("t5", "000660", "2026-08-11T00:30:00+00:00", qty=4, price=50_000.0),
        status=TradeStatus.OPEN,
        fills=(
            _fill(4, 50_000.0, "2026-08-11T00:30:00+00:00"),
            _fill(2, 55_000.0, "2026-08-12T02:00:00+00:00"),
        ),
    )
    assert pr.monthly_turnover_from_closed_trades(
        [_core_trade(), open_multi], equity_krw=EQUITY, year_month="2026-08",
    ) == (None, None)


def test_monthly_turnover_contradictory_ledger_is_unknown() -> None:
    trade = ClosedTrade(
        entry=_entry("t6", "005930", "2026-08-05T00:30:00+00:00", qty=10, price=100_000.0),
        status=TradeStatus.CLOSED,
        outcome=ClosedOutcome(
            exit_reason=ExitReason.TAKE_PROFIT, exit_tier=ExitTier.NONE, closed_qty=10,
            exit_decision_ts="2026-08-06T05:00:00+00:00", exit_avg_fill_price_krw=130_000.0,
        ),
        fills=(_fill(1, 100_000.0, "2026-08-05T00:30:00+00:00"),),
    )
    assert pr.monthly_turnover_from_closed_trades(
        [trade], equity_krw=EQUITY, year_month="2026-08",
    ) == (None, None)


def test_monthly_turnover_closed_without_outcome_is_unknown() -> None:
    trade = ClosedTrade(
        entry=_entry("t8", "005930", "2026-08-05T00:30:00+00:00", qty=10, price=100_000.0),
        status=TradeStatus.CLOSED,
        outcome=None,
        fills=(_fill(10, 100_000.0, "2026-08-05T00:30:00+00:00"),),
    )
    assert pr.monthly_turnover_from_closed_trades(
        [trade], equity_krw=EQUITY, year_month="2026-08",
    ) == (None, None)


def test_monthly_turnover_missing_exit_price_is_unknown() -> None:
    trade = ClosedTrade(
        entry=_entry("t7", "005930", "2026-08-05T00:30:00+00:00", qty=10, price=100_000.0),
        status=TradeStatus.CLOSED,
        outcome=ClosedOutcome(
            exit_reason=ExitReason.UNKNOWN_RECONCILED_EXIT, exit_tier=ExitTier.NONE, closed_qty=10,
            exit_decision_ts="2026-08-06T05:00:00+00:00", exit_avg_fill_price_krw=None,
        ),
        fills=(_fill(10, 100_000.0, "2026-08-05T00:30:00+00:00"),),
    )
    assert pr.monthly_turnover_from_closed_trades(
        [trade], equity_krw=EQUITY, year_month="2026-08",
    ) == (None, None)


def test_monthly_turnover_rejects_malformed_year_month() -> None:
    with pytest.raises(pr.RebalanceError):
        pr.monthly_turnover_from_closed_trades([], equity_krw=EQUITY, year_month="2026-8")


def test_core_sold_turnover_feeds_the_trim_cap_only() -> None:
    # core 원장 → 매도 회전율만 plan 으로 간다(매수는 §⑤ 면제).
    _, sold = pr.monthly_turnover_from_closed_trades(
        _clean_result(_core_trade()), equity_krw=EQUITY, year_month="2026-08",
    )
    assert sold == pytest.approx(0.0945)          # 이미 3% 캡 초과
    plan = _plan(
        [
            _row("WINNER", target_frac=0.04, current_frac=0.16),
            _row("BUYME", target_frac=0.04, current_frac=0.0),
        ],
        month_sold_frac=sold,
    )
    proposals = _by_symbol(plan)
    assert proposals["WINNER"].suppress_reason == pr.SUPPRESS_TURNOVER_CAP
    assert proposals["BUYME"].suppressed is False
    assert plan.turnover_cap_status == pr.TURNOVER_CAP_CAPPED


# ══════════════════════════════════════════════════════════════════════════════════════
# 13. provenance passthrough
# ══════════════════════════════════════════════════════════════════════════════════════

def test_mark_provenance_is_echoed_without_validation() -> None:
    plan = _plan(
        [_row("AAA", target_frac=0.04, current_frac=0.0)],
        mark_asof="2026-08-10T05:59:00+00:00",
        unmarked_position_count=2,
    )
    assert plan.mark_asof == "2026-08-10T05:59:00+00:00"
    assert plan.unmarked_position_count == 2
    assert any("시가 미확보 보유 2건" in note for note in plan.notes)
    assert plan.proposals[0].suppressed is False      # 판정에는 쓰지 않는다


def test_mark_provenance_defaults_to_absent() -> None:
    plan = _plan([_row("AAA", target_frac=0.04, current_frac=0.0)])
    assert plan.mark_asof is None
    assert plan.unmarked_position_count is None
    assert not any("시가 미확보" in note for note in plan.notes)


# ══════════════════════════════════════════════════════════════════════════════════════
# 14. 재평가 due (신호군별 시계)
# ══════════════════════════════════════════════════════════════════════════════════════

_TODAY = date(2026, 8, 4)


def _due_by_signal(mapping) -> dict[str, pr.ReviewDue]:
    return {row.signal: row for row in pr.review_due(
        last_reviewed_by_signal=mapping, today=_TODAY.isoformat(),
    )}


def test_review_due_horizons_are_per_signal_group() -> None:
    assert pr.REVIEW_HORIZON_DAYS == {"momentum": 30, "quality": 182, "value": 365}
    rows = pr.review_due(last_reviewed_by_signal={}, today=_TODAY.isoformat())
    assert [row.signal for row in rows] == ["momentum", "quality", "value"]


@pytest.mark.parametrize("signal,horizon", sorted(pr.REVIEW_HORIZON_DAYS.items()))
def test_review_due_fires_exactly_at_the_horizon(signal: str, horizon: int) -> None:
    at_horizon = _due_by_signal({signal: (_TODAY - timedelta(days=horizon)).isoformat()})[signal]
    assert at_horizon.due is True
    assert at_horizon.days_since == horizon
    assert at_horizon.reason == pr.REVIEW_ELAPSED

    inside = _due_by_signal({signal: (_TODAY - timedelta(days=horizon - 1)).isoformat()})[signal]
    assert inside.due is False
    assert inside.reason == pr.REVIEW_WITHIN


def test_review_due_never_reviewed_is_due() -> None:
    rows = _due_by_signal({"momentum": None})
    assert rows["momentum"].due is True
    assert rows["momentum"].reason == pr.REVIEW_NEVER
    assert rows["momentum"].days_since is None
    # 키가 아예 없는 신호군도 "한 번도 안 봤다"로 읽는다(최근에 봤다로 강등 금지).
    assert rows["value"].reason == pr.REVIEW_NEVER
    assert rows["value"].due is True


def test_review_due_future_timestamp_is_flagged_not_silently_fresh() -> None:
    row = _due_by_signal({"quality": (_TODAY + timedelta(days=5)).isoformat()})["quality"]
    assert row.due is True
    assert row.reason == pr.REVIEW_FUTURE
    assert row.days_since == -5


def test_review_due_rejects_unknown_signal_key() -> None:
    with pytest.raises(pr.RebalanceError, match="unknown signals"):
        _due_by_signal({"momenutm": "2026-08-01"})


def test_review_due_rejects_malformed_dates() -> None:
    with pytest.raises(pr.RebalanceError):
        _due_by_signal({"value": "2026/08/01"})
    with pytest.raises(pr.RebalanceError):
        pr.review_due(last_reviewed_by_signal={}, today="20260804")


# ══════════════════════════════════════════════════════════════════════════════════════
# 15. 투영(to_dict)·집행 계약 — 데스크 소비는 KP-3d 이지만 형상은 여기서 고정한다
# ══════════════════════════════════════════════════════════════════════════════════════

def test_plan_to_dict_round_trips_the_honest_fields() -> None:
    plan = _plan(
        [
            _row("AAA", target_frac=0.04, current_frac=0.0),
            _row("WINNER", target_frac=0.04, current_frac=0.16),
            _row("OVERBAND", target_frac=0.04, current_frac=0.07),
        ],
        cash_krw=0.0,
        month_sold_frac=None,
        mark_asof="2026-08-10T05:59:00+00:00",
    )
    payload = plan.to_dict()
    assert payload["turnover_cap_status"] == pr.TURNOVER_CAP_UNKNOWN
    assert payload["month_sold_frac"] is None
    assert payload["over_band_unproposed"] == ["OVERBAND"]
    assert payload["mark_asof"] == "2026-08-10T05:59:00+00:00"
    assert payload["min_proposal_notional_krw"] == pr.MIN_PROPOSAL_NOTIONAL_KRW
    by_symbol = {p["symbol"]: p for p in payload["proposals"]}
    assert by_symbol["AAA"]["suppress_reason"] == pr.SUPPRESS_CASH_EXHAUSTED
    assert by_symbol["AAA"]["suppress_text"] == pr.SUPPRESS_REASON_TEXT[pr.SUPPRESS_CASH_EXHAUSTED]
    assert by_symbol["WINNER"]["suppress_reason"] == pr.SUPPRESS_TURNOVER_UNKNOWN
    assert payload["notes"]


def test_actionable_is_the_only_executable_list() -> None:
    plan = _plan(
        [
            _row("BUYME", target_frac=0.04, current_frac=0.0),
            _row("WINNER", target_frac=0.04, current_frac=0.16),
        ],
        month_sold_frac=None,          # 감축은 fail-closed 로 보류
    )
    assert len(plan.proposals) == 2
    assert [p.symbol for p in plan.actionable] == ["BUYME"]
    assert plan.suppressed_count == 1


# ══════════════════════════════════════════════════════════════════════════════════════
# 노출 거버너 (§KP ⑦ — KP-3d 가 소비)
# ══════════════════════════════════════════════════════════════════════════════════════

def test_governor_is_one_at_the_equity_peak() -> None:
    gov = pr.exposure_governor(
        equity_krw=EQUITY, peak_equity_krw=EQUITY, index_close=100.0, index_sma=90.0
    )
    assert gov.multiplier == 1.0
    assert gov.status == pr.GOVERNOR_OK
    assert gov.unknown_axes == () and gov.partial is False


def test_governor_falls_linearly_to_zero_at_the_floor() -> None:
    peak = 20_000_000.0
    half = pr.exposure_governor(
        equity_krw=peak * 0.90, peak_equity_krw=peak, index_close=100.0, index_sma=90.0
    )
    assert half.multiplier == pytest.approx(0.5)
    assert half.status == pr.GOVERNOR_REDUCED

    floor = pr.exposure_governor(
        equity_krw=peak * pr.GOVERNOR_EQUITY_FLOOR_FRAC, peak_equity_krw=peak,
        index_close=100.0, index_sma=90.0,
    )
    assert floor.multiplier == 0.0
    assert floor.status == pr.GOVERNOR_SUPPRESSED

    below = pr.exposure_governor(
        equity_krw=peak * 0.5, peak_equity_krw=peak, index_close=100.0, index_sma=90.0
    )
    assert below.multiplier == 0.0          # 음수로 내려가지 않는다


def test_governor_clips_at_one_on_a_new_high() -> None:
    """신고점에서 배수가 1 을 넘지 않는다 — 거버너는 노출을 **키우는** 장치가 아니다(레버리지 1.0 고정)."""
    gov = pr.exposure_governor(
        equity_krw=30_000_000.0, peak_equity_krw=20_000_000.0,
        index_close=100.0, index_sma=90.0,
    )
    assert gov.multiplier == 1.0


def test_governor_below_the_trend_reduces_but_does_not_zero() -> None:
    gov = pr.exposure_governor(
        equity_krw=EQUITY, peak_equity_krw=EQUITY, index_close=80.0, index_sma=100.0
    )
    assert gov.multiplier == pytest.approx(pr.GOVERNOR_BELOW_TREND_MULTIPLIER)
    assert gov.multiplier > 0.0             # Faber = 축소이지 제로가 아니다
    assert gov.status == pr.GOVERNOR_REDUCED


def test_governor_takes_the_more_conservative_axis_not_the_product() -> None:
    """두 축은 같은 위험을 다른 창으로 본 것이라 곱하면 같은 위험을 두 번 센다 → min."""
    peak = 20_000_000.0
    gov = pr.exposure_governor(
        equity_krw=peak * 0.90, peak_equity_krw=peak, index_close=80.0, index_sma=100.0
    )
    assert gov.multiplier == pytest.approx(0.5)     # min(0.5, 0.5) — 곱(0.25)이 아니다


@pytest.mark.parametrize("kwargs,axis", [
    ({"equity_krw": None, "peak_equity_krw": 1.0}, pr.GOVERNOR_AXIS_DRAWDOWN),
    ({"equity_krw": 1.0, "peak_equity_krw": 0.0}, pr.GOVERNOR_AXIS_DRAWDOWN),
    ({"equity_krw": 1.0, "peak_equity_krw": 1.0, "index_close": None}, pr.GOVERNOR_AXIS_TREND),
    ({"equity_krw": 1.0, "peak_equity_krw": 1.0, "index_close": 1.0, "index_sma": None},
     pr.GOVERNOR_AXIS_TREND),
])
def test_governor_names_unknown_axes_instead_of_faking_a_verdict(kwargs, axis) -> None:
    gov = pr.exposure_governor(**kwargs)
    assert axis in gov.unknown_axes
    assert gov.partial is True
    # 사유가 비어 있으면 화면이 "왜 판정 못 했나"를 말할 수 없다(침묵 금지).
    expect = "자본 낙폭 축" if axis == pr.GOVERNOR_AXIS_DRAWDOWN else "지수 추세 축"
    assert any(expect in reason and "판정 불가" in reason for reason in gov.reasons)


def test_governor_with_no_readable_axis_is_fail_closed() -> None:
    """🔴 전 축 미상 = **fail-closed**(배수 0·신규 매수 억제).

    아무 축도 못 봤는데 정상 노출로 두면 데이터 결손 한 번이 곧 "사도 좋다"가 되고 낙폭 통제
    장치가 무력화된다. 일부 축만 미상인 경우는 남은 축으로 판정한다(위 테스트).
    """
    gov = pr.exposure_governor(equity_krw=None, peak_equity_krw=None)
    assert gov.multiplier == 0.0
    assert gov.status == pr.GOVERNOR_SUPPRESSED
    assert gov.scale(1_000_000.0) == 0.0            # 매수 억제까지 관통
    assert set(gov.unknown_axes) == {pr.GOVERNOR_AXIS_DRAWDOWN, pr.GOVERNOR_AXIS_TREND}
    assert gov.partial is True
    assert gov.to_dict()["unknown_axes"] == list(gov.unknown_axes)
    assert any("둘 다" in reason for reason in gov.reasons)


def test_governor_with_one_known_axis_still_judges_on_it() -> None:
    """한 축이라도 살아 있으면 그 축으로 판정한다 — 미상 때문에 남은 축을 버리지 않는다."""
    gov = pr.exposure_governor(
        equity_krw=EQUITY, peak_equity_krw=EQUITY, index_close=None, index_sma=None
    )
    assert gov.multiplier == 1.0 and gov.status == pr.GOVERNOR_OK
    assert gov.unknown_axes == (pr.GOVERNOR_AXIS_TREND,)


def test_governor_scale_applies_the_multiplier_and_rejects_bad_input() -> None:
    gov = pr.exposure_governor(
        equity_krw=18_000_000.0, peak_equity_krw=20_000_000.0,
        index_close=100.0, index_sma=90.0,
    )
    assert gov.scale(1_000_000.0) == pytest.approx(500_000.0)
    with pytest.raises(pr.RebalanceError):
        gov.scale(-1.0)


def test_governor_dict_states_that_sell_down_was_rejected_by_owner() -> None:
    """sell-down 은 미구현 대기가 아니라 owner 판정(2026-08-04)으로 기각·종결됐다 —
    산출물의 서술이 "대기"로 읽히면 거짓이 되므로 확정 문구를 잠근다."""
    payload = pr.exposure_governor(equity_krw=1.0, peak_equity_krw=1.0).to_dict()
    assert payload["sell_down_pending"] == pr.GOVERNOR_SELL_DOWN_PENDING
    assert "기각" in payload["sell_down_pending"]
    assert "매수 스로틀 전용" in payload["sell_down_pending"]
    assert "미구현" not in payload["sell_down_pending"]


@pytest.mark.parametrize("kwargs", [
    {"equity_floor_frac": 1.0},
    {"equity_floor_frac": -0.1},
    {"below_trend_multiplier": 1.5},
    {"below_trend_multiplier": -0.1},
])
def test_governor_rejects_out_of_range_parameters(kwargs) -> None:
    with pytest.raises(pr.RebalanceError):
        pr.exposure_governor(equity_krw=1.0, peak_equity_krw=1.0, **kwargs)


def test_trailing_average_needs_the_full_window() -> None:
    assert pr.trailing_average([1.0] * 199, 200) is None       # 짧은 창으로 대체하지 않는다
    assert pr.trailing_average([1.0] * 200, 200) == pytest.approx(1.0)
    assert pr.trailing_average([*([0.0] * 200), *([2.0] * 200)], 200) == pytest.approx(2.0)
    with pytest.raises(pr.RebalanceError):
        pr.trailing_average([1.0], 0)


def test_governor_signature_holds_no_forbidden_sell_input() -> None:
    """🔴 매도 입력 하드 차단(§KP ⑥)은 거버너에도 적용된다 — 평단·pnl 순위를 인자로 받지 않는다."""
    params = set(inspect.signature(pr.exposure_governor).parameters)
    assert not (params & pr.FORBIDDEN_REMOVE_INPUTS)
    assert not any("avg_entry" in p or "pnl" in p or "unrealized" in p for p in params)


# ══════════════════════════════════════════════════════════════════════════════════════
# 13. ACCUMULATE 재평가 스케줄 (STR-10 · §7-2)
# ══════════════════════════════════════════════════════════════════════════════════════

class _Target:
    def __init__(self, symbol, added, horizon=None):
        self.symbol = symbol
        self.added_date = added
        self.exit_thesis = None if horizon is None else SimpleNamespace(
            review_horizon_days=horizon
        )


def test_accumulate_review_defaults_to_90_days_and_12_months() -> None:
    row = pr.accumulate_review_schedule(
        [_Target("005930", "2026-01-01")], today="2026-09-15",
    )[0]
    assert (row.horizon_days, row.next_review_at, row.hard_review_at) == (
        90, "2026-04-01", "2027-01-01",
    )
    assert (row.due, row.hard_due) == (True, False)


def test_exit_thesis_horizon_overrides_the_default() -> None:
    row = pr.accumulate_review_schedule(
        [_Target("005930", "2026-09-01", horizon=30)], today="2026-09-15",
    )[0]
    assert (row.horizon_days, row.next_review_at, row.due) == (30, "2026-10-01", False)
    assert row.days_until_review == 16


def test_unreadable_added_date_is_skipped_not_dated_today() -> None:
    """편입일을 못 읽으면 기한을 지어내지 않는다(오늘로 찍으면 매주 만료로 뜬다)."""
    assert pr.accumulate_review_schedule(
        [_Target("005930", "not-a-date"), _Target("000660", None)], today="2026-09-15",
    ) == ()
