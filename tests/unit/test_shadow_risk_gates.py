"""P0-1 (flow/13 S00·슬라이스 2.7 잔여) — ShadowBook 진입 리스크 게이트 (order_loop RiskEngine 미러).

daily-loss / cumulative-DD / gross-exposure 가 shadow 진입(IMMEDIATE·ARM)에 적용되는지, 회계
(닫힌 trade D2 net 누적·일자 리셋·D7 영속)가 도는지 검증. 비교 방향 = risk_engine 동일
(daily <= -limit · DD >= limit · gross > limit). legacy(sizer-less·nominal equity 없음) = inert.
"""
from __future__ import annotations

from datetime import UTC, datetime, timedelta

from engine.entry.entry_decider import TriggerIntent
from engine.orchestration.runtime.shadow_lifecycle import ShadowBook
from engine.risk.risk_sizer import SizingParams
from engine.shared.contracts.candidate_schema import (
    CandidateItem,
    EngineFamilyScores,
    KeyLevels,
)
from engine.shared.contracts.feed_models import PriceSnapshot
from engine.shared.utils.time_utils import market_trading_date

_TS = "2026-06-27T01:00:00+00:00"
_NOW = datetime(2026, 6, 27, 1, 0, 0, tzinfo=UTC)
_RUN_ID = "counterfactual-20260627010000-gate"
# sizing_params 주입 시 nominal_equity = budget(100_000) * 100 / rpt(0.5·P2 prior) = 20_000_000 KRW.
_EQUITY = 20_000_000.0
# micro tier(5e11) atr_mult 2.5 → stop 69500·psr 2500·risk 100k → qty 40(cap 4M 미달)
# → 진입 notional = 40 * 72000 = 2,880,000 KRW = equity 의 14.4%.
_ENTRY_NOTIONAL_PCT = 14.4


def _cand(
    symbol: str = "005930",
    *,
    risk_flags: tuple = (),
    market_cap_krw: float | None = 5.0e11,
) -> CandidateItem:
    return CandidateItem(
        symbol=symbol, rank=1, context_score=80.0, intraday_potential_score=70.0,
        swing_context_score=60.0, candidate_types=("INTRADAY_MOMENTUM",),
        engine_family_scores=EngineFamilyScores(liquidity=90.0),
        allowed_playbooks=("INTRADAY_ORB",),
        key_levels=KeyLevels(orb_high=72000.0, support=70000.0, resistance=80000.0),
        activation_required=("rvol_confirm",), risk_flags=risk_flags, engine_votes=(),
        market_cap_krw=market_cap_krw,
        scenario_entry=72000.0, scenario_stop=70000.0, scenario_target=80000.0,
    )


def _snap(symbol: str = "005930", *, price: float = 72000.0) -> PriceSnapshot:
    return PriceSnapshot(symbol=symbol, ts_iso=_TS, price=price)


def _gated_book(tmp_path, **kw) -> ShadowBook:
    """sizer 주입 book — nominal equity 존재 → 게이트 활성. session_date 를 _NOW 의 trading date 로
    고정(미지정 None 이면 첫 rotate 가 today 카운터를 스퓨리어스 리셋 — 프로덕션은 observe 가 항상 주입)."""
    kw.setdefault("session_date", market_trading_date("KR", _NOW))
    return ShadowBook(tmp_path, run_id=_RUN_ID, sizing_params=SizingParams(), **kw)


def _enter(book: ShadowBook, *, symbol: str = "005930", now: datetime = _NOW) -> bool:
    return book.consider_entry(
        _cand(symbol), _snap(symbol), would_trigger=True, now=now, atr=1000.0,
    )


# ----------------------------------------------------------------- daily loss
def test_daily_loss_at_limit_blocks_entry(tmp_path):
    book = _gated_book(tmp_path)
    book._realized_net_today_krw = -0.02 * _EQUITY  # 정확히 -2.00% (risk_engine <= 미러)
    assert _enter(book) is False
    assert "005930" not in book.positions


def test_daily_loss_under_limit_allows_entry(tmp_path):
    book = _gated_book(tmp_path)
    book._realized_net_today_krw = -0.02 * _EQUITY + 1.0  # -2% 직전
    assert _enter(book) is True


def test_daily_loss_resets_on_new_trading_date(tmp_path):
    book = _gated_book(tmp_path)
    book._realized_net_today_krw = -0.03 * _EQUITY  # 오늘은 차단
    assert _enter(book) is False
    # +7일(같은 요일) → _rotate_partition 이 today 카운터 리셋 → 진입 허용(total=0 → DD 미발화)
    assert _enter(book, now=_NOW + timedelta(days=7)) is True
    assert book._realized_net_today_krw == 0.0


# ----------------------------------------------------------------- cumulative DD
def test_cumulative_drawdown_at_limit_blocks_entry(tmp_path):
    book = _gated_book(tmp_path)
    book._realized_net_total_krw = -0.08 * _EQUITY  # peak(=nominal) 대비 정확히 8% (>= 미러)
    assert _enter(book) is False


def test_cumulative_drawdown_under_limit_allows_entry(tmp_path):
    book = _gated_book(tmp_path)
    book._realized_net_total_krw = -0.08 * _EQUITY + 1.0
    assert _enter(book) is True


def test_peak_tracks_gains_before_drawdown(tmp_path):
    # 이익 후 하락: peak 이 상승분을 기억해야 DD 가 nominal 이 아니라 peak 기준으로 계산된다.
    book = _gated_book(tmp_path)
    book._peak_equity_krw = _EQUITY + 2_000_000.0  # 22M peak(이익 반영)
    # eq_now = 20M + total = peak * 0.92 → peak 대비 정확히 -8% (nominal 기준이면 +1.2%라 미발화)
    book._realized_net_total_krw = 2_000_000.0 - 0.08 * (_EQUITY + 2_000_000.0)
    assert _enter(book) is False


# ----------------------------------------------------------------- gross exposure
def test_gross_exposure_over_limit_blocks_entry(tmp_path):
    # 진입 notional 14.4% > cap 10% → 차단 (projected = committed 0 + proposed)
    book = _gated_book(tmp_path, max_gross_exposure_pct=10.0)
    assert _enter(book) is False


def test_gross_exposure_under_limit_allows_then_accumulates(tmp_path):
    # cap 20%: 1번째(14.4%) 허용 → committed 2.88M → 2번째 projected 28.8% > 20% 차단
    book = _gated_book(tmp_path, max_gross_exposure_pct=20.0)
    assert _enter(book, symbol="005930") is True
    assert _enter(book, symbol="000660") is False


def test_gross_counts_pending_limits_as_committed(tmp_path):
    # 무장 resting limit 도 gross 약정(order_loop open-BUY GROW 미러): ARM 후 신규 진입이 합산 차단
    book = _gated_book(tmp_path, max_gross_exposure_pct=20.0)
    armed = book.consider_entry(
        _cand("005930"), _snap("005930"), would_trigger=True, now=_NOW,
        intent=TriggerIntent.PULLBACK_LIMIT, limit_price=72000.0, atr=1000.0,
    )
    assert armed is True and "005930" in book.pending_limits
    assert _enter(book, symbol="000660") is False


def test_arm_limit_also_gated(tmp_path):
    # ARM(약정) 시점에도 게이트 적용 — order_loop 이 제출 전 RiskEngine 평가하는 것과 동형
    book = _gated_book(tmp_path)
    book._realized_net_today_krw = -0.03 * _EQUITY
    armed = book.consider_entry(
        _cand(), _snap(), would_trigger=True, now=_NOW,
        intent=TriggerIntent.PULLBACK_LIMIT, limit_price=72000.0, atr=1000.0,
    )
    assert armed is False and not book.pending_limits


# ----------------------------------------------------------------- legacy inert
def test_legacy_book_without_equity_is_inert(tmp_path):
    # sizer 미주입 = nominal equity 없음 → 게이트 inert(live account_equity<=0 inert 동형·날조 금지)
    book = ShadowBook(tmp_path, run_id=_RUN_ID)
    book._realized_net_today_krw = -1.0e9
    assert book.consider_entry(_cand(), _snap(), would_trigger=True, now=_NOW) is True


# ----------------------------------------------------------------- disclosure 미러
def test_disclosure_block_flag_rejects_entry_and_arm(tmp_path):
    book = _gated_book(tmp_path)
    cand = _cand(risk_flags=("disclosure_block",))
    assert book.consider_entry(cand, _snap(), would_trigger=True, now=_NOW, atr=1000.0) is False
    armed = book.consider_entry(
        cand, _snap(), would_trigger=True, now=_NOW,
        intent=TriggerIntent.PULLBACK_LIMIT, limit_price=72000.0, atr=1000.0,
    )
    assert armed is False and not book.pending_limits and not book.positions


# ----------------------------------------------------------------- 회계 통합·영속
def test_losing_close_accrues_realized_into_gate_accounting(tmp_path):
    # 진입 → stop 관통 관측가로 완전청산 → D2 net(음수)이 today/total 에 누적
    book = _gated_book(tmp_path)
    assert _enter(book) is True
    book.consider_manage("005930", _snap(price=69000.0), now=_NOW)  # stop(70000) 하회 → FULL_EXIT
    assert "005930" not in book.positions
    assert book._realized_net_today_krw < 0.0
    assert book._realized_net_today_krw == book._realized_net_total_krw


def test_equity_accounting_persists_and_restores(tmp_path):
    book = _gated_book(tmp_path)
    assert _enter(book) is True
    book.consider_manage("005930", _snap(price=69000.0), now=_NOW)  # 청산이 _persist 트리거
    total = book._realized_net_total_krw
    assert total < 0.0
    restored = _gated_book(tmp_path)  # 같은 log_dir → _restore
    assert restored._realized_net_total_krw == total
    assert restored._realized_net_today_krw == total
    assert restored._peak_equity_krw == _EQUITY  # 손실만 → peak = nominal 유지


def test_restore_without_equity_section_defaults_to_zero(tmp_path):
    # 구 book 파일(equity 섹션 부재) 하위호환: 초기값 유지
    legacy = ShadowBook(tmp_path, run_id=_RUN_ID)
    legacy._persist()
    book = _gated_book(tmp_path)
    assert book._realized_net_total_krw == 0.0
    assert book._peak_equity_krw == _EQUITY
