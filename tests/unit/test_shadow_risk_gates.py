"""P0-1 (flow/13 S00·슬라이스 2.7 잔여) — ShadowBook 진입 리스크 게이트 (order_loop RiskEngine 미러).

daily-loss / cumulative-DD / gross-exposure 가 shadow 진입(IMMEDIATE·ARM)에 적용되는지, 회계
(닫힌 trade D2 net 누적·일자 리셋·D7 영속)가 도는지 검증. 비교 방향 = risk_engine 동일
(daily <= -limit · DD >= limit · gross > limit). legacy(sizer-less·nominal equity 없음) = inert.
"""
from __future__ import annotations

from datetime import UTC, datetime, timedelta

import pytest

from stockbot.app.runtime.shadow_lifecycle import ShadowBook
from stockbot.entry.entry_decider import TriggerIntent
from stockbot.portfolio.capital_accounting import (
    ShadowSideTotals,
    compose_shadow_nav_krw,
)
from stockbot.shared.contracts.candidate_schema import (
    CandidateItem,
    EngineFamilyScores,
    KeyLevels,
)
from stockbot.shared.contracts.feed_models import PriceSnapshot
from stockbot.shared.quant.risk_sizer import SizingParams
from stockbot.shared.utils.time_utils import market_trading_date

from ._shadow_keys import _has_pend, _has_pos, _pend, _pos

_TS = "2026-06-26T01:00:00+00:00"
_NOW = datetime(2026, 6, 26, 1, 0, 0, tzinfo=UTC)
_RUN_ID = "counterfactual-20260626010000-gate"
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
        swing_context_score=60.0, candidate_types=("SWING_BREAKOUT",),
        engine_family_scores=EngineFamilyScores(liquidity=90.0),
        allowed_playbooks=("SWING_BREAKOUT",),
        key_levels=KeyLevels(orb_high=72000.0, support=70000.0, resistance=80000.0),
        activation_required=("rvol_confirm",), risk_flags=risk_flags, engine_votes=(),
        market_cap_krw=market_cap_krw,
        scenario_entry=72000.0, scenario_stop=70000.0, scenario_target=80000.0,
    )


def _snap(symbol: str = "005930", *, price: float = 72000.0) -> PriceSnapshot:
    return PriceSnapshot(symbol=symbol, ts_iso=_TS, price=price)


def _gated_book(tmp_path, **kw) -> ShadowBook:
    """sizer 주입 book — nominal equity 존재 → 게이트 활성. session_date 를 _NOW 의 trading date 로
    고정(미지정 None 이면 첫 rotate 가 today 카운터를 스퓨리어스 리셋 — 프로덕션은 observe 가 항상 주입).

    P0-4: 이 suite 는 daily-loss/DD/gross/heat 게이트를 격리 검증한다. 픽스처(micro tier·atr=1000 →
    stop 3.47%)는 손절폭 상한(DAY 3%)에 걸리므로, 그 게이트를 넓게(0.49) 열어 검사 대상 게이트만
    발화하게 한다(손절폭 게이트 자체는 test_shadow_stop_width.py 가 별도 검증)."""
    kw.setdefault("session_date", market_trading_date("KR", _NOW))
    kw.setdefault("max_stop_pct_swing", 0.49)
    # R1(2026-07-19): 이 파일은 자본-보존 한도의 **enforce 수학**을 검증(차단식·앵커·peak) — 기본
    # 모드는 record(측정 전환·TestCapitalHaltRecordMode 커버)라 여기선 enforce 를 명시 주입.
    kw.setdefault("capital_halt_mode", "enforce")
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
    assert not _has_pos(book, "005930")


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
def test_cumulative_drawdown_at_limit_warns_but_allows_entry(tmp_path):
    """STR-5(`STRATEGY.md` §8): 누적 DD 는 **차단이 아니라 경고** — enforce 북에서도 진입은 통과하고
    would-have-halted 에피소드만 남는다(사이징 0.5× 는 risk_sizer dd 축 소관)."""
    book = _gated_book(tmp_path)
    book._realized_net_total_krw = -0.08 * _EQUITY  # peak(=nominal) 대비 정확히 8% (>= 미러)
    assert _enter(book) is True
    assert _has_pos(book, "005930")
    assert [e["kind"] for e in book.capital_halt_episodes] == ["cumulative_dd"]


def test_cumulative_drawdown_under_limit_allows_entry(tmp_path):
    book = _gated_book(tmp_path)
    book._realized_net_total_krw = -0.08 * _EQUITY + 1.0
    assert _enter(book) is True
    assert book.capital_halt_episodes == []  # 한도 아래 = 경고도 없다


def test_peak_tracks_gains_before_drawdown(tmp_path):
    # 이익 후 하락: peak 이 상승분을 기억해야 DD 가 nominal 이 아니라 peak 기준으로 계산된다.
    book = _gated_book(tmp_path)
    book._peak_equity_krw = _EQUITY + 2_000_000.0  # 22M peak(이익 반영)
    # eq_now = 20M + total = peak * 0.92 → peak 대비 정확히 -8% (nominal 기준이면 +1.2%라 미발화)
    book._realized_net_total_krw = 2_000_000.0 - 0.08 * (_EQUITY + 2_000_000.0)
    assert book.cumulative_drawdown_pct == pytest.approx(8.0)
    assert _enter(book) is True                                   # STR-5: 경고 축(차단 아님)
    assert [e["kind"] for e in book.capital_halt_episodes] == ["cumulative_dd"]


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
    assert armed is True and _has_pend(book, "005930")
    assert _enter(book, symbol="000660") is False


# ----------------------------------------------------------------- portfolio heat (R2-b 미러)
def test_portfolio_heat_over_limit_blocks_entry(tmp_path):
    # 진입 리스크 = 1R = 100k = 0.5% > 예산 0.4%(80k). C3 층 갱신(2026-07-12): allocator(배분)가 예산에
    # 맞춰 **축소 진입**시킨다(차단 아님 — heat 게이트는 backstop·projected 는 예산 엄격 미만 유지).
    book = _gated_book(tmp_path, portfolio_heat_limit_pct=0.4)
    assert _enter(book) is True  # 축소 진입(구 계약 = 차단)
    qty = next(iter(book.positions.values())).position.qty_open
    assert qty < 40  # 풀사이즈(40주=100k R) 미만으로 축소
    assert book._open_risk_committed_krw() < 20_000_000 * 0.4 / 100.0  # projected < 예산(backstop 무발화)


def test_portfolio_heat_under_limit_allows_entry(tmp_path):
    # 0.5% < cap 0.6% → 통과.
    book = _gated_book(tmp_path, portfolio_heat_limit_pct=0.6)
    assert _enter(book) is True


def test_max_positions_block_emits_shadow_deny(tmp_path):
    """SH-4.2b must-fix: max_positions 하드 블록이 deny_ledger(source=shadow·BLOCK)로 흐른다.

    구조제약(heat/max_positions)은 shadow 도 enforce 하되, 그 거절의 반사실은 거절 코호트(SH-5.3)가
    deny_ledger 로 측정한다 — 이 흐름이 SH-4.2b 설계(구조제약 enforce + 반사실 포착)의 전제다.
    _emit_deny 호출이 회귀로 빠지면 블록은 남아도 반사실이 조용히 사라지므로
    (feedback-redesign-mustfix-inheritance) 이 락으로 고정한다."""
    from stockbot.shared.utils.atomic_json import read_jsonl

    book = _gated_book(tmp_path, max_positions=1)
    assert _enter(book, symbol="005930") is True     # 1번째 = cap(1) 채움
    assert _enter(book, symbol="000660") is False     # cap 초과 → 하드 블록
    recs: list[dict] = []
    for p in sorted(tmp_path.rglob("entry_deny-*.jsonl")):
        recs.extend(read_jsonl(p))
    blocks = [
        r for r in recs
        if r.get("source") == "shadow" and r.get("action") == "BLOCK"
        and "open positions" in str(r.get("reason", ""))
    ]
    assert len(blocks) == 1                           # 반사실 1건 포착
    assert blocks[0]["symbol"] == "000660"
    assert blocks[0].get("hard_block")                # 하드블록 사유 실림(반사실 소비자가 구분)


def test_portfolio_heat_accumulates_committed_open_risk(tmp_path):
    # cap 0.9%(180k): 1번째(100k) 전액 → committed 100k 선점 → 2번째는 잔여(80k)로 **축소 진입**
    # (C3 층 갱신 — 합산은 여전히 예산을 넘지 못한다·집계 불변식 동일·집행 = 차단→축소).
    book = _gated_book(tmp_path, portfolio_heat_limit_pct=0.9)
    assert _enter(book, symbol="005930") is True
    assert _enter(book, symbol="000660") is True  # 축소 진입
    q1 = next(sp.position.qty_open for k, sp in book.positions.items() if "005930" in str(k))
    q2 = next(sp.position.qty_open for k, sp in book.positions.items() if "000660" in str(k))
    assert q2 < q1  # 잔여 예산으로 축소
    assert book._open_risk_committed_krw() <= 20_000_000 * 0.9 / 100.0 + 1e-6


def test_portfolio_heat_counts_pending_limit_risk(tmp_path):
    # 무장 resting limit 의 리스크도 committed open-risk 로 집계(gross 와 동일 규약)되어 신규 진입 예산을
    # 선점한다. C3 층 갱신(2026-07-12): 집계 불변식은 동일하나 집행층이 allocator(배분) — 합산이 예산을
    # 넘지 않도록 신규 진입을 **축소**해 들여보낸다(차단은 예산 0 일 때만·heat 게이트는 backstop).
    book = _gated_book(tmp_path, portfolio_heat_limit_pct=0.9)  # 예산 180k = resting 100k + 잔여 80k
    armed = book.consider_entry(
        _cand("005930"), _snap("005930"), would_trigger=True, now=_NOW,
        intent=TriggerIntent.PULLBACK_LIMIT, limit_price=72000.0, atr=1000.0,
    )
    assert armed is True and _has_pend(book, "005930")
    assert _enter(book, symbol="000660") is True  # 잔여 80k 로 축소 진입(풀사이즈 100k 불가)
    q2 = next(sp.position.qty_open for k, sp in book.positions.items() if "000660" in str(k))
    assert q2 < 40  # 풀사이즈(픽스처 40주) 미만 축소 = resting 리스크가 예산을 선점했다는 증거
    assert book._open_risk_committed_krw() <= 20_000_000 * 0.9 / 100.0 + 1e-6  # 합산 <= 예산(불변식)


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


# ----------------------------------------------------------------- low_liquidity 미러 (R4-b-2)
def test_low_liquidity_flag_rejects_immediate_entry(tmp_path):
    book = _gated_book(tmp_path)
    cand = _cand(risk_flags=("low_liquidity",))
    assert book.consider_entry(cand, _snap(), would_trigger=True, now=_NOW, atr=1000.0) is False
    assert not book.positions


def test_low_liquidity_flag_rejects_arm_limit(tmp_path):
    book = _gated_book(tmp_path)
    cand = _cand(risk_flags=("low_liquidity",))
    armed = book.consider_entry(
        cand, _snap(), would_trigger=True, now=_NOW,
        intent=TriggerIntent.PULLBACK_LIMIT, limit_price=72000.0, atr=1000.0,
    )
    assert armed is False and not book.pending_limits and not book.positions


def test_low_liquidity_flag_rejects_plan_entry(tmp_path):
    # 사다리(consider_plan_entry) 경로도 거부. 대상 playbook + support_zone 유효 후보에 low_liquidity 부착.
    book = _gated_book(tmp_path)
    cand = CandidateItem(
        symbol="005930", rank=1, context_score=80.0, intraday_potential_score=70.0,
        swing_context_score=60.0, candidate_types=("SWING_BREAKOUT",),
        engine_family_scores=EngineFamilyScores(liquidity=90.0),
        allowed_playbooks=("SWING_PULLBACK_BUY",),
        key_levels=KeyLevels(
            orb_high=72000.0, support=70000.0, resistance=80000.0,
            support_zone_lo=70000.0, support_zone_hi=71000.0,
        ),
        activation_required=("rvol_confirm",), risk_flags=("low_liquidity",), engine_votes=(),
        market_cap_krw=5.0e11,
        scenario_entry=72000.0, scenario_stop=70000.0, scenario_target=80000.0,
    )
    created = book.consider_plan_entry(cand, _snap(), now=_NOW, atr=1000.0)
    assert created is False and not book.plans and not book.positions


# ----------------------------------------------------------------- unrealized MTM (R4-b-1)
def test_unrealized_drawdown_trips_daily_loss_when_realized_only_would_pass(tmp_path):
    # 보유 포지션이 미실현 -2.1% 로 마킹되면 realized=0 이어도 daily-loss 게이트 발화(realized-only 였으면 통과).
    book = _gated_book(tmp_path)
    assert _enter(book, symbol="005930") is True
    sp = _pos(book, "005930")
    # 미실현 = -2.1% * equity(=-420,000) 가 되도록 last_seen_price 하향(stop-out 없이 순수 mark 상태 설정).
    target_unreal = -0.021 * _EQUITY
    sp.last_seen_price = sp.position.entry_price + target_unreal / sp.position.qty_open
    assert book._realized_net_today_krw == 0.0  # realized-only 였다면 통과했을 상태
    # 두 번째 심볼 진입 시도 → 미실현 가산으로 daily-loss 차단
    assert _enter(book, symbol="000660") is False


def test_unmarked_position_yields_zero_unrealized_byte_compatible(tmp_path):
    # last_seen_price 부재(진입만·미관측) 포지션은 mark 0 → 게이트 입력이 이전(realized-only)과 동일.
    book = _gated_book(tmp_path)
    assert _enter(book, symbol="005930") is True
    assert _pos(book, "005930").last_seen_price is None
    assert book._unrealized_mark_krw() == 0.0
    # realized 0 · 미실현 0 → 두 번째 진입은 gross 만으로 판정(default cap 100% → 허용)
    assert _enter(book, symbol="000660") is True


def test_unrealized_appreciation_trips_gross_cap_early(tmp_path):
    # 보유분이 상승 마킹되면 gross committed 가 시가평가(last_seen_price)로 커져 cap 조기 발화 —
    # entry_price 고정(이전 회계) 이었다면 통과했을 케이스. cap 30% 로 대비를 명확히.
    book = _gated_book(tmp_path, max_gross_exposure_pct=30.0)
    assert _enter(book, symbol="005930") is True
    sp = _pos(book, "005930")
    entry_notional = sp.position.entry_price * sp.position.qty_open  # ~14.4%
    # 보유분을 +50% 마킹 → 시가평가 committed ~21.6% → 2번째 진입(~14.4%) projected ~36% > 30% 차단.
    sp.last_seen_price = sp.position.entry_price * 1.5
    blocked = book._entry_risk_gate_blocked(entry_notional)
    assert blocked is not None and "gross" in blocked
    # 대조: entry-price 회계(마크 제거)면 committed 14.4% + 14.4% = 28.8% < 30% → 통과했음을 직접 확인.
    sp.last_seen_price = None
    assert book._entry_risk_gate_blocked(entry_notional) is None


# ----------------------------------------------------------------- 회계 통합·영속
def test_losing_close_accrues_realized_into_gate_accounting(tmp_path):
    # 진입 → stop 관통 관측가로 완전청산 → D2 net(음수)이 today/total 에 누적
    book = _gated_book(tmp_path)
    assert _enter(book) is True
    book.consider_manage("005930", _snap(price=69000.0), now=_NOW)  # stop(70000) 하회 → FULL_EXIT
    assert not _has_pos(book, "005930")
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


# ----------------------------------------------------------------- R3-s2 L1: daily-loss anchor
def test_daily_anchor_captures_eq_now_including_realized(tmp_path):
    # 앵커 = 첫 게이트 평가 시점 eq_now(= nominal + realized_total + unrealized) — live tot_evlu_amt 대칭.
    book = _gated_book(tmp_path)
    book._realized_net_total_krw = 10_000_000.0  # 캠페인 이익 → eq_now = 20M + 10M
    assert book._session_anchor_equity_krw is None  # 아직 미동결
    assert _enter(book) is True                     # 첫 게이트 평가 → 앵커 동결
    assert book._session_anchor_equity_krw == pytest.approx(30_000_000.0)  # nominal 아님


def test_daily_anchor_stays_frozen_across_gate_evals(tmp_path):
    # 첫 평가(빈 book) 앵커 = nominal(20M). 이후 eq_now 가 변해도 일손실 분모는 앵커로 고정.
    book = _gated_book(tmp_path)
    assert _enter(book, symbol="005930") is True
    assert book._session_anchor_equity_krw == pytest.approx(_EQUITY)
    book._realized_net_total_krw = 5_000_000.0  # eq_now 는 25M 로 변하지만
    _enter(book, symbol="000660")               # 두 번째 게이트 평가
    assert book._session_anchor_equity_krw == pytest.approx(_EQUITY)  # 앵커 불변


def test_daily_anchor_resets_on_new_trading_day(tmp_path):
    # 새 trading day → _rotate_partition 이 앵커 리셋 → 그 날 첫 평가 eq_now 로 재동결(realized_today 리셋과 동형).
    book = _gated_book(tmp_path)
    assert _enter(book) is True
    assert book._session_anchor_equity_krw == pytest.approx(_EQUITY)
    book._realized_net_total_krw = 3_000_000.0
    now2 = _NOW + timedelta(days=5)
    assert market_trading_date("KR", now2) != market_trading_date("KR", _NOW)
    _enter(book, symbol="000660", now=now2)  # 새 날 첫 평가 → 앵커 = 20M + 3M
    assert book._session_anchor_equity_krw == pytest.approx(23_000_000.0)


def test_daily_anchor_persists_and_restores_same_day(tmp_path):
    # 같은 날 재시작이 일손실 분모를 리셋하지 않게 앵커 D7 영속·복원.
    book = _gated_book(tmp_path)
    assert _enter(book) is True                   # 앵커 동결(빈 book → 20M)
    book._realized_net_total_krw = 4_000_000.0
    book._persist()
    assert book._session_anchor_equity_krw == pytest.approx(_EQUITY)
    restored = _gated_book(tmp_path)              # 같은 log_dir → _restore
    assert restored._session_anchor_equity_krw == pytest.approx(_EQUITY)


def test_daily_anchor_absent_in_old_book_defaults_none(tmp_path):
    # 구 book(anchor 키 부재) → None(다음 게이트 평가에서 재동결·하위호환).
    import json

    book0 = _gated_book(tmp_path)
    assert _enter(book0) is True  # persist 트리거(anchor 키 포함 저장)
    path = book0._book_path
    data = json.loads(path.read_text(encoding="utf-8"))
    data["equity"].pop("session_anchor_equity_krw", None)  # 구 파일 모사
    path.write_text(json.dumps(data), encoding="utf-8")
    restored = _gated_book(tmp_path)
    assert restored._session_anchor_equity_krw is None


# ----------------------------------------------------------------- R3 잔여: gross 집계 cross-side pin
def test_gross_aggregation_cross_side_pin_live_equals_shadow(tmp_path):
    """R3(system_flow_map §4-A1) 잔여 pin: gross **집계**는 입력 의미론이 측-고유라 통일하지 않는다
    (판정만 portfolio_gates 공통 — R3-s1). 대신 **동일 경제 상태에서 양측 집계가 같은 KRW**를 내는지
    센티널로 고정 — 한쪽 집계 규약만 바뀌면 여기서 깨진다(발산 감지).

    상태: 보유 1(체결가 P·qty Q·현재가 P) + resting BUY 1(limit L·qty M).
    live = compute_gross_exposure(Holding+OpenBuyIntent) / shadow = book 인라인 집계(게이트 브래킷 관측)."""
    from stockbot.portfolio.capital_accounting import compute_gross_exposure
    from stockbot.position.position_store import OpenBuyIntent
    from stockbot.shared.contracts.feed_models import PriceSnapshot as _PS
    from stockbot.shared.kis.order_records import Holding

    # --- shadow 측: 진입 1 + ARM(resting limit) 1
    book = _gated_book(tmp_path, max_gross_exposure_pct=1000.0)  # 게이트 비간섭으로 상태 구성
    assert _enter(book, symbol="005930") is True
    armed = book.consider_entry(
        _cand("000660"), _snap("000660", price=50000.0), would_trigger=True, now=_NOW,
        intent=TriggerIntent.PULLBACK_LIMIT, limit_price=50000.0, atr=1000.0,
    )
    assert armed is True and _has_pend(book, "000660")
    pos = _pos(book, "005930").position
    pl = _pend(book, "000660")
    expected_committed = pos.entry_price * pos.qty_open + pl.limit_price * pl.qty

    # --- live 측: 동일 경제 상태(보유 = 체결가를 현재가로·resting = 같은 limit/qty)
    live = compute_gross_exposure(
        holdings=(Holding(symbol="005930", qty=pos.qty_open,
                          avg_price=pos.entry_price, current_price=pos.entry_price),),
        external=frozenset(),
        open_buys={"000660": OpenBuyIntent(
            order_id="r:000660:1", symbol="000660", qty=pl.qty, stop_loss=45000.0,
            run_id="r", created_at_utc=_TS, broker_order_no=None, commit_price=pl.limit_price,
        )},
        snapshots={"005930": _PS(symbol="005930", ts_iso=_TS, price=pos.entry_price)},
        last_price={},
    )
    assert live.gross_krw == expected_committed  # live 집계 == shadow book-상태 파생값

    # --- shadow 인라인 집계 브래킷: (committed+0)/eq 가 기대값과 정확히 일치할 때만 flip
    eq = book._nominal_equity
    pct = expected_committed / eq * 100.0
    # 브래킷: 이미 구성된 book 의 캡만 조정해 인라인 집계를 관측(캡을 낮게 시작하면 ARM 구성 자체가 차단됨)
    book._max_gross_exposure_pct = pct - 0.01
    assert book._entry_risk_gate_blocked(0.0) is not None   # committed 가 한계 초과 → 차단
    book._max_gross_exposure_pct = pct + 0.01
    assert book._entry_risk_gate_blocked(0.0) is None       # 한계 미만 → 통과
    # ⇒ shadow 인라인 committed == expected_committed == live gross_krw (3자 일치 pin)


# ----------------------------------------------------------------- C3 allocator 배분층 (owner 승인 2026-07-12)
def test_c3_allocator_caps_second_entry_qty(tmp_path):
    """예산 잔여로 축소 진입(차단 아님): heat 예산 0.7%(140k) — 1번째 100k R 전액, 2번째는 잔여
    40k 로 qty 축소(live order_loop allocator resize 미러). 차단이 아니라 사이즈 다운(비대칭 공격)."""
    book = _gated_book(tmp_path)
    book._portfolio_heat_limit_pct = 0.7  # 예산 = 20M x 0.7% = 140k (base R 100k/entry)
    assert _enter(book, symbol="005930") is True
    q1 = next(sp.position.qty_open for k, sp in book.positions.items() if "005930" in str(k))
    assert _enter(book, symbol="000660") is True  # 축소 진입(거부 아님)
    q2 = next(sp.position.qty_open for k, sp in book.positions.items() if "000660" in str(k))
    assert q2 < q1  # 잔여 예산(~40%)으로 축소
    # 총 committed R 이 예산을 넘지 않는다(open_risk 집계 SSOT 로 검증)
    assert book._open_risk_committed_krw() <= 20_000_000 * 0.7 / 100.0 + 1e-6


def test_deep_drawdown_no_longer_stops_new_entries(tmp_path):
    """STR-5/STR-14: DD 는 **어느 층에서도 차단하지 않는다**.

    구 계약은 두 층이 DD 로 진입을 막았다(8% hard 게이트 + allocator throttle). STR-14 가 dd 감쇠를
    사이저 곱수 하나로 모았고(``portfolio_allocator`` 는 더 이상 DD 를 입력으로 받지 않는다),
    STR-5 가 8% 게이트를 경고로 바꿨다 — 25% DD 에서도 진입은 통과하고 크기만 줄어든다.
    """
    book = _gated_book(tmp_path)
    book._realized_net_total_krw = -0.25 * _EQUITY  # eq_now = peak x 0.75 (25% DD)
    assert book.cumulative_drawdown_pct == pytest.approx(25.0)
    assert _enter(book) is True
    assert _has_pos(book, "005930")


def test_c3_allocator_inert_when_budget_free(tmp_path):
    """open risk 0·DD 0·base(100k) < 예산(1.2M) → passthrough — 기존 사이징 byte-parity(qty 무변)."""
    book = _gated_book(tmp_path)
    assert _enter(book) is True
    qty = next(iter(book.positions.values())).position.qty_open
    assert qty == 40  # 픽스처 기하(_ENTRY_NOTIONAL_PCT 주석)와 동일 — allocator 무개입


# ----------------------------------------------------------------- STR-15 halt cancel
def test_halt_reaps_pending_limits_and_leaves_positions(tmp_path):
    """STR-15(`STRATEGY.md` §8): kill·일손실 발동 시 미체결 진입 전량 회수 — 보유는 무접촉."""
    book = _gated_book(tmp_path)
    armed = book.consider_entry(
        _cand("005930"), _snap("005930"), would_trigger=True, now=_NOW,
        intent=TriggerIntent.PULLBACK_LIMIT, limit_price=72000.0, atr=1000.0,
    )
    assert armed is True and _has_pend(book, "005930")
    assert _enter(book, symbol="000660") is True and _has_pos(book, "000660")

    reaped = book.reap_open_entries_on_halt("kill_switch_active")

    assert [k.split("|")[0] for k in reaped] == ["005930"]
    assert not _has_pend(book, "005930")          # 미체결 resting limit 회수
    assert _has_pos(book, "000660")               # 보유 포지션은 그대로(청산은 kill 밖)
    assert book.halt_cancel_episodes[-1]["trigger"] == "kill_cancel"
    assert book.halt_cancel_episodes[-1]["halt_reason"] == "kill_switch_active"


def test_halt_reap_is_a_noop_when_nothing_is_pending(tmp_path):
    book = _gated_book(tmp_path)
    assert book.reap_open_entries_on_halt("daily_loss_breached") == []
    assert book.halt_cancel_episodes == []         # 무사건 = 무기록


def test_refresh_capital_halt_state_flags_daily_loss_without_an_entry_eval(tmp_path):
    """STR-15(safety-audit S1-2): 진입 평가 없이도 일손실 정지를 판정한다.

    구 코드는 ``_entry_risk_gate_blocked`` 가 불릴 때만 축을 갱신해, 후보 0건 패스(오후 큐 소진)와
    재기동 직후 창에서 ``daily_loss_halted`` 가 False 로 남았다."""
    book = _gated_book(tmp_path)
    book._realized_net_today_krw = -0.03 * _EQUITY
    assert book.daily_loss_halted is False          # 아무도 평가하지 않은 상태
    assert book.refresh_capital_halt_state() is True
    assert book.daily_loss_halted is True
    book._realized_net_today_krw = 0.0              # 해소되면 같은 축이 discard
    assert book.refresh_capital_halt_state() is False


def test_capital_halt_active_persists_and_restores(tmp_path):
    """재기동 직후 첫 재산출 전까지 일손실 정지가 사라지면 그 창에서 resting BUY 가 체결된다."""
    book = _gated_book(tmp_path)
    book._realized_net_today_krw = -0.03 * _EQUITY
    assert book.refresh_capital_halt_state() is True
    book._persist()
    restored = _gated_book(tmp_path)                # 같은 log_dir → _restore
    assert restored.daily_loss_halted is True


def test_capital_halt_active_absent_in_old_book_defaults_empty(tmp_path):
    import json

    book0 = _gated_book(tmp_path)
    book0._persist()
    data = json.loads(book0._book_path.read_text(encoding="utf-8"))
    data["equity"].pop("capital_halt_active", None)  # 구 파일 모사
    book0._book_path.write_text(json.dumps(data), encoding="utf-8")
    assert _gated_book(tmp_path).daily_loss_halted is False


def test_new_trading_day_clears_the_daily_loss_halt(tmp_path):
    """§8 일손실은 **그날만** 멈춘다 — 어제 breach 가 오늘 회수를 끌고 오지 않는다."""
    book = _gated_book(tmp_path)
    book._realized_net_today_krw = -0.03 * _EQUITY
    assert book.refresh_capital_halt_state() is True
    now2 = _NOW + timedelta(days=5)
    assert market_trading_date("KR", now2) != market_trading_date("KR", _NOW)
    book._rotate_partition(now2)
    assert book.daily_loss_halted is False


def _agenda_rows(tmp_path) -> list[dict]:
    import json

    rows: list[dict] = []
    for path in sorted(tmp_path.glob("review_agenda-*.jsonl")):
        rows += [json.loads(line) for line in path.read_text(encoding="utf-8").splitlines() if line]
    return rows


def test_capital_halt_warnings_land_in_the_review_agenda_ledger(tmp_path):
    """STR-5: shadow 레인의 자본보존 경고도 **회고 의제 원장**에 남는다.

    구 코드는 book 내부 배열(``capital_halt_episodes``)에만 쌓아, 회고(§13)가 live 레인과 같은
    원장에서 "그 주에 한도가 몇 번 울렸나"를 셀 수 없었다(``SOURCES`` 에 "shadow" 가 선언만 돼
    있고 생산자가 없었다)."""
    book = _gated_book(tmp_path)
    book._realized_net_today_krw = -0.03 * _EQUITY
    book.refresh_capital_halt_state()                    # enforce 북에서도(= 차단해도) 기록한다
    rows = _agenda_rows(tmp_path)
    assert [r["kind"] for r in rows] == ["daily_loss"]
    assert rows[0]["source"] == "shadow"
    assert rows[0]["value_pct"] < -2.0 and rows[0]["limit_pct"] == -2.0

    book.refresh_capital_halt_state()                    # 같은 breach 재평가 = 무기록(에피소드 dedup)
    assert len(_agenda_rows(tmp_path)) == 1


def test_recovering_to_the_peak_closes_the_drawdown_episode(tmp_path):
    """고점 **회복/경신**도 DD 해소다 — 구 코드는 ``eq_now < peak`` 분기 안에서만 discard 해
    고점을 되찾아도 에피소드가 열린 채 남았고, 재발이 새 에피소드로 기록되지 않았다."""
    book = _gated_book(tmp_path)
    book._realized_net_total_krw = -0.10 * _EQUITY       # peak(20M) 대비 -10% DD
    book.refresh_capital_halt_state()
    assert "cumulative_dd" in book._capital_halt_active

    book._realized_net_total_krw = 0.0                   # 고점 회복(eq_now == peak)
    book.refresh_capital_halt_state()
    assert "cumulative_dd" not in book._capital_halt_active
    # 재발이 **새 에피소드**로 기록된다(원장 축도 같이 놓였다는 증거).
    book._realized_net_total_krw = -0.10 * _EQUITY
    book.refresh_capital_halt_state()
    assert [r["kind"] for r in _agenda_rows(tmp_path)] == [
        "cumulative_drawdown", "cumulative_drawdown",
    ]


def test_record_mode_book_is_not_enforced(tmp_path):
    """record 레인은 회수·차단을 하지 않는다(observe_loop 회수 트리거의 게이트 축)."""
    assert _gated_book(tmp_path, capital_halt_mode="record").capital_halt_enforced is False
    assert _gated_book(tmp_path / "e").capital_halt_enforced is True   # 기본 주입 = enforce


def test_daily_loss_halted_flag_tracks_the_gate(tmp_path):
    """STR-15 회수 트리거 축: enforce 북에서도 '지금 일손실 정지 중'을 물을 수 있어야 한다."""
    book = _gated_book(tmp_path)
    assert book.daily_loss_halted is False
    book._realized_net_today_krw = -0.03 * _EQUITY
    assert _enter(book) is False
    assert book.daily_loss_halted is True


# ═══════════════════════════════════════════════════════════════════════════════════════
# STR-2: 단일 장부의 **US 항** — KR 진입 게이트가 US 장부를 분모·gross·heat·daily·DD 에 더한다
# (US 등록 게이트가 KR 장부를 읽는 것의 역방향. 같은 입력 → 같은 판정식 = TestSingleLedgerParity)
# ═══════════════════════════════════════════════════════════════════════════════════════
_FX = 1_000.0          # 테스트 환율(USD→KRW) — 계산을 눈으로 검산할 수 있게 1,000 으로 고정


def _us(*, pnl=0.0, today=0.0, gross=0.0, open_risk=0.0, unrealized=0.0):
    """US 항(USD). ``pnl`` = 누적 실현 · ``today`` = 당일 실현(None = 미확인)."""
    return ShadowSideTotals(
        realized_net_total=pnl, realized_net_today=today,
        unrealized=unrealized, gross=gross, open_risk=open_risk,
    )


def _apply_us(book, side, *, fx=_FX, now=_NOW, untrusted=None, settled=True):
    """US 항 주입 1회. ``settled`` = 그 ET 날짜의 정규장 종료 여부(동결 가드 — F2)."""
    return book.apply_us_side(
        side, fx_rate=fx, now=now, session_settled=settled, untrusted_reason=untrusted,
    )


class TestSingleLedgerUsSide:
    def test_us_side_absent_keeps_the_pre_str2_behaviour(self, tmp_path):
        """US 항 미주입 = 오버레이 전 항 0(KR_ONLY) — 이 변경 전과 같은 판정."""
        book = _gated_book(tmp_path)
        assert book._us_side.nav_basis == "KR_ONLY"
        assert (book._us_side.gross_krw, book._us_side.equity_krw) == (0.0, 0.0)
        assert _enter(book) is True

    def test_us_gross_counts_against_the_same_cap(self, tmp_path):
        """단일 장부 gross = KR 약정 + US 약정. 시장별로 따로 세면 합산이 캡 위로 샌다."""
        book = _gated_book(tmp_path, max_gross_exposure_pct=20.0)
        _apply_us(book, _us(gross=0.10 * _EQUITY / _FX))      # US 가 이미 10% 점유
        # KR 진입 14.4% + US 10% = 24.4% > 20% → 차단(오버레이가 없으면 통과하던 진입)
        assert _enter(book) is False

    def test_us_equity_widens_the_denominator(self, tmp_path):
        """US 손익이 자본을 키우면 같은 gross 의 비율이 낮아진다(분모도 단일 장부)."""
        book = _gated_book(tmp_path, max_gross_exposure_pct=20.0)
        _apply_us(book, _us(pnl=_EQUITY / _FX, gross=0.10 * _EQUITY / _FX))
        # 분모 40M · gross = 2M(US) + 2.88M(KR) = 12.2% < 20% → 통과
        assert _enter(book) is True

    def test_us_open_risk_consumes_the_shared_heat_budget(self, tmp_path):
        """heat 예산은 계좌 하나의 것 — US 가 쓴 만큼 KR 신규 진입의 여유가 줄어든다.

        allocator 는 **축소 전용**이라 먼저 수량을 깎고(C3), 남은 예산이 1주도 안 되면 그때
        게이트가 막는다. 두 단계를 같이 잠근다.
        """
        base = _gated_book(tmp_path, portfolio_heat_limit_pct=1.0)
        assert _enter(base) is True                      # 대조군: KR 단독 0.5% < 1.0%
        full_qty = _pos(base).position.qty_open

        shrunk = _gated_book(tmp_path / "shrink", portfolio_heat_limit_pct=1.0)
        _apply_us(shrunk, _us(open_risk=0.006 * _EQUITY / _FX))
        assert _enter(shrunk) is True
        assert _pos(shrunk).position.qty_open < full_qty

        exhausted = _gated_book(tmp_path / "exhausted", portfolio_heat_limit_pct=1.0)
        _apply_us(exhausted, _us(open_risk=0.0099 * _EQUITY / _FX))
        assert _enter(exhausted) is False

    def test_us_daily_loss_trips_the_kr_entry_halt(self, tmp_path):
        """§8 일손실 2% 는 **계좌 하나**의 한도다 — US 손실만으로도 KR 신규 진입이 멈춘다."""
        book = _gated_book(tmp_path)
        _apply_us(book, _us(today=-0.02 * _EQUITY / _FX))
        assert _enter(book) is False
        assert book.daily_loss_halted is True

    def test_unknown_us_today_skips_the_daily_verdict_instead_of_zeroing_it(self, tmp_path):
        """US 당일 실현 **미확인** = 판정 불가 — 0 으로 강등하면 "US 손실 없음"을 날조한다.

        검증 축은 ``today_pnl_krw is None`` 일 때 daily 경로가 통째로 skip 되는가다(해소
        ``discard`` 까지 하면 어제 판정을 근거 없이 지운다).
        """
        book = _gated_book(tmp_path)
        book._realized_net_today_krw = -0.03 * _EQUITY      # KR 단독으로 이미 한도 초과
        # settled=False = 아직 동결하지 않는다(동결되면 이후 판독은 확정값이라 미확인이 될 수 없다).
        _apply_us(book, _us(today=0.0), settled=False)
        book.refresh_capital_halt_state()
        assert book.daily_loss_halted is True

        # US 당일 실현이 미확인이 되면 합산 분자를 만들 수 없다 → 판정도 해소도 하지 않는다.
        overlay = _apply_us(book, _us(today=None), settled=False)
        assert overlay.today_pnl_krw is None
        book._realized_net_today_krw = 0.0                  # KR 손실을 지워도(해소 조건)
        book.refresh_capital_halt_state()
        assert book.daily_loss_halted is True               # 판정 불가 = 마지막 판정 유지

        # 대조군: US 당일 실현이 다시 확인되면 같은 입력에서 해소된다(공허 방지).
        _apply_us(book, _us(today=0.0), settled=False)
        book.refresh_capital_halt_state()
        assert book.daily_loss_halted is False

    def test_untrusted_us_side_does_not_clear_an_open_daily_halt(self, tmp_path):
        """safety-audit F1: untrusted 오버레이의 당일 손익은 **미확인**(0.0 아님)이다.

        0.0 이면 소비자가 그것을 유효값으로 읽어 합산 daily 를 "한도 미달"로 판정하고 이미 열려
        있던 일손실 정지를 해소해 버린다 — US 노출을 못 믿는 상태가 보호를 **끄는** 방향이 된다.
        """
        book = _gated_book(tmp_path)
        book._realized_net_today_krw = -0.03 * _EQUITY
        _apply_us(book, _us(today=0.0), settled=False)
        book.refresh_capital_halt_state()
        assert book.daily_loss_halted is True

        overlay = _apply_us(book, None, untrusted="corrupt")
        assert overlay.today_pnl_krw is None
        book._realized_net_today_krw = 0.0
        book.refresh_capital_halt_state()
        assert book.daily_loss_halted is True

    def test_untrusted_us_side_holds_new_entries(self, tmp_path):
        """US 노출을 **모르는** 상태(장부 손상)에서는 합산 캡을 판정할 수 없다 → fail-closed."""
        book = _gated_book(tmp_path)
        _apply_us(book, None, untrusted="us_shadow_book 손상")
        assert _enter(book) is False
        assert book._entry_risk_gate_blocked(0.0, 0.0).startswith("us exposure unknown")

    def test_missing_fx_with_a_live_us_book_is_untrusted(self, tmp_path):
        """US 노출은 있는데 환산 불가 = 분모를 만들 수 없다(US 러너의 fx_stale 보류와 같은 규율)."""
        book = _gated_book(tmp_path)
        overlay = _apply_us(book, _us(gross=1.0), fx=None)
        assert overlay.untrusted_reason is not None
        assert _enter(book) is False

    def test_absent_us_book_never_holds_entries(self, tmp_path):
        """장부 부재(미확인)는 보류 사유가 아니다 — US 레인을 안 돌리면 KR 은 그냥 KR_ONLY 다."""
        book = _gated_book(tmp_path)
        overlay = _apply_us(book, None)
        assert overlay.untrusted_reason is None and overlay.nav_basis == "KR_ONLY"
        assert _enter(book) is True

    def test_a_vanished_us_book_is_untrusted_not_absent(self, tmp_path):
        """safety-audit F4: 정상 판독하던 장부가 사라지면 "부재"가 아니라 **신뢰 불가**다.

        ``US_SIDE_ABSENT`` 로 접으면 gross·open risk 가 0 으로 떨어져 모르는 US 노출 위에 KR
        신규 진입이 얹히고, 열려 있던 일손실 정지까지 풀린다.
        """
        book = _gated_book(tmp_path)
        _apply_us(book, _us(today=-0.03 * _EQUITY / _FX, gross=0.10 * _EQUITY / _FX))
        book.refresh_capital_halt_state()
        assert book.daily_loss_halted is True
        assert book._us_side.gross_krw > 0.0

        overlay = _apply_us(book, None)          # 다음 패스에 파일이 사라졌다
        assert overlay.untrusted_reason is not None
        assert overlay.today_pnl_krw is None     # 당일 손익도 미확인 → daily 판정 보류
        assert _enter(book) is False             # gross 0 으로 떨어져 진입이 열리지 않는다
        book.refresh_capital_halt_state()
        assert book.daily_loss_halted is True

    # ── peak = 구성분 쌍(환율 단독 DD 금지) ────────────────────────────────────────
    def test_fx_move_alone_never_creates_a_drawdown(self, tmp_path):
        book = _gated_book(tmp_path)
        _apply_us(book, _us(pnl=5_000.0))
        book.refresh_capital_halt_state()
        assert (book._peak_equity_krw, book._peak_us_usd) == (_EQUITY, 5_000.0)
        _apply_us(book, _us(pnl=5_000.0), fx=_FX * 0.9)   # 환율만 -10%
        assert book.cumulative_drawdown_pct == 0.0

    def test_a_real_us_loss_shows_up_as_ledger_drawdown(self, tmp_path):
        """대조군 — 환율 고정 상태의 US 손실은 단일 장부 DD 로 읽힌다(공허 방지)."""
        book = _gated_book(tmp_path)
        _apply_us(book, _us(pnl=5_000.0))
        book.refresh_capital_halt_state()
        _apply_us(book, _us(pnl=3_000.0))
        peak, nav = _EQUITY + 5_000.0 * _FX, _EQUITY + 3_000.0 * _FX
        assert book.cumulative_drawdown_pct == pytest.approx((peak - nav) / peak * 100.0)

    def test_peak_components_round_trip_through_persist(self, tmp_path):
        book = _gated_book(tmp_path)
        _apply_us(book, _us(pnl=5_000.0))
        book.refresh_capital_halt_state()
        book._persist()
        restored = _gated_book(tmp_path)
        assert (restored._peak_equity_krw, restored._peak_us_usd) == (_EQUITY, 5_000.0)
        # 복원 직후 US 항 미주입 = peak 재평가 불가 → DD 판정을 내지 않는다(옛 환율 재사용 금지).
        assert restored.cumulative_drawdown_pct is None

    def test_old_book_without_the_us_fields_seeds_them_honestly(self, tmp_path):
        """STR-2 승계 규약(S0 2026-09-15): KR 앵커·HWM 은 **버리지 않고**, 새 필드만 시딩한다.

        KR 의 ``peak_equity_krw``·``session_anchor_equity_krw`` 는 이 변경 전에도 "명목 + KR
        실현 + KR 미실현"이었고 지금도 같은 값이 NAV 의 KR 구성분이다 — 정의가 안 바뀌었으니
        승계가 정직하다(US 측은 자기 명목자본이 사라져 기준이 바뀌었고 그래서 그쪽만
        ``UsShadowBook._migrate_nav_basis`` 로 재시딩한다).
        """
        legacy = _gated_book(tmp_path)
        legacy._realized_net_total_krw = 1_000_000.0
        legacy._refresh_capital_halt_axes()       # peak·앵커를 KR 기준으로 세운다
        legacy._persist()
        peak_before = legacy._peak_equity_krw
        anchor_before = legacy._session_anchor_equity_krw
        assert peak_before == _EQUITY + 1_000_000.0 and anchor_before == peak_before

        book = _gated_book(tmp_path)
        # ① 기존 두 축은 그대로 승계(리셋 금지 — 실제 자본곡선이다)
        assert book._peak_equity_krw == peak_before
        assert book._session_anchor_equity_krw == anchor_before
        # ② 새 필드 2종의 시딩: peak 의 US 구성분 = 0.0(그 peak 에 US 항이 없었다는 사실) ·
        #    US 당일 실현 동결 = None(미확인 — 0 은 "오늘 US 실현 0"이라는 없는 사실이다)
        assert book._peak_us_usd == 0.0
        assert book._us_realized_today_usd_frozen is None
        # ③ US 항 미주입이면 peak 재평가가 구 거동과 동일(0 x 환율 = 0) → DD 0
        assert book.cumulative_drawdown_pct == 0.0

    def test_old_book_without_the_us_peak_component_restores_zero(self, tmp_path):
        legacy = ShadowBook(tmp_path, run_id=_RUN_ID)
        legacy._persist()
        book = _gated_book(tmp_path)
        assert book._peak_us_usd == 0.0          # 그 peak 에 US 항이 없었다는 사실
        assert book.cumulative_drawdown_pct == 0.0

    # ── US 당일 실현 동결(ET 자정 롤로 일손실 정지가 자가 해제되지 않게) ────────────
    def test_us_realized_today_is_frozen_for_the_kr_trading_day(self, tmp_path):
        book = _gated_book(tmp_path)
        _apply_us(book, _us(today=-0.03 * _EQUITY / _FX))
        assert _enter(book) is False
        # ET 자정 롤 = US 장부의 당일항이 0 으로 리셋 → 동결이 없으면 hold 가 스스로 풀린다.
        _apply_us(book, _us(today=0.0))
        assert book._us_side.today_pnl_krw == pytest.approx(-0.03 * _EQUITY)
        assert _enter(book, symbol="000660") is False
        # 새 KR 거래일 = 동결 해제(다음 판독이 그 날 값을 다시 동결).
        _apply_us(book, _us(today=0.0), now=_NOW + timedelta(days=7))
        assert book._us_realized_today_usd_frozen == 0.0
        assert book._us_side.today_pnl_krw == 0.0

    def test_intraday_us_realized_is_not_frozen_before_the_session_settles(self, tmp_path):
        """재현 A(F2): KR 날 롤 직후 첫 패스가 **US 정규장 진행 중** 부분 실현을 굳히면 안 된다.

        굳히면 그 KR 날 남은 미 세션의 실현이 일손실 축에 영영 안 들어온다. 정산 전에는 라이브
        판독값을 그대로 쓰고(다음 패스가 다시 읽는다) 동결은 하지 않는다.
        """
        book = _gated_book(tmp_path)
        overlay = _apply_us(book, _us(today=-500.0), settled=False)
        assert book._us_realized_today_usd_frozen is None          # 동결하지 않았다
        assert overlay.today_pnl_krw == pytest.approx(-500.0 * _FX)  # 라이브 값은 그대로 쓴다
        # 같은 KR 날 뒤 패스가 더 커진 실현을 읽으면 그것이 반영된다(굳지 않았다는 증거).
        overlay = _apply_us(book, _us(today=-900.0), settled=False)
        assert overlay.today_pnl_krw == pytest.approx(-900.0 * _FX)
        # 정산 후 첫 판독이 그 KR 날의 값을 동결한다.
        overlay = _apply_us(book, _us(today=-1_200.0), settled=True)
        assert book._us_realized_today_usd_frozen == -1_200.0
        assert _apply_us(book, _us(today=0.0), settled=True).today_pnl_krw == pytest.approx(
            -1_200.0 * _FX
        )

    def test_a_late_boot_before_the_session_opens_does_not_freeze_zero(self, tmp_path):
        """재현 B(F2): ET 자정~개장 사이 첫 기동이 **아직 열리지도 않은** 세션의 0.0 을 굳히면
        지난 밤 손실이 통째로 빠진다. 그 구간은 정산 전이므로 동결하지 않는다."""
        book = _gated_book(tmp_path)
        _apply_us(book, _us(today=0.0), settled=False)
        assert book._us_realized_today_usd_frozen is None
        # 그 뒤 실제 세션이 돌고 정산되면 그때 값이 동결된다.
        _apply_us(book, _us(today=-700.0), settled=True)
        assert book._us_realized_today_usd_frozen == -700.0

    def test_the_frozen_value_survives_a_restart(self, tmp_path):
        book = _gated_book(tmp_path)
        _apply_us(book, _us(today=-1_000.0))
        book._persist()
        restored = _gated_book(tmp_path)
        assert restored._us_realized_today_usd_frozen == -1_000.0


class TestSingleLedgerParity:
    """같은 (KR 장부, US 장부, FX) 입력에서 KR 게이트와 US 등록 게이트가 **같은 수**를 본다.

    US 등록 게이트는 ``compose_shadow_nav_krw`` 가 낸 뷰를 쓰고, KR 게이트는 자기 라이브 회계에
    오버레이를 더한다. 두 경로의 nav·gross·open_risk·daily·DD 가 어긋나면 같은 자본에 판정식이
    둘 생긴다(STR-2 가 없애려는 바로 그 상태).
    """

    def test_kr_gate_and_compose_agree_on_every_axis(self, tmp_path):
        book = _gated_book(tmp_path, max_gross_exposure_pct=100.0)
        assert _enter(book) is True                  # KR 포지션 1건(gross·open risk 생성)
        book._realized_net_total_krw = 500_000.0
        book._realized_net_today_krw = -200_000.0
        us = _us(pnl=4_000.0, today=-1_500.0, gross=30_000.0, open_risk=500.0, unrealized=250.0)
        _apply_us(book, us)

        view = compose_shadow_nav_krw(
            nominal_krw=_EQUITY, kr=book.kr_side_totals(), us=us,
            fx_rate=_FX, fx_as_of=None,
            us_realized_today_override=book._us_realized_today_usd_frozen,
        )
        unrealized = book._unrealized_mark_krw()
        assert view.nav_basis == "KR_PLUS_US"
        assert view.nav_krw == pytest.approx(
            book._single_ledger_equity_krw(_EQUITY, unrealized)
        )
        assert view.gross_krw == pytest.approx(
            book._gross_committed_kr_krw() + book._us_side.gross_krw
        )
        assert view.open_risk_krw == pytest.approx(book._open_risk_committed_krw())
        assert view.today_pnl_krw == pytest.approx(
            book._realized_net_today_krw + unrealized + book._us_side.today_pnl_krw
        )
        book.refresh_capital_halt_state()
        peak = book._peak_restated_krw()
        assert view.drawdown_pct(peak) == pytest.approx(book.cumulative_drawdown_pct)

    def test_parity_holds_when_the_us_side_is_absent(self, tmp_path):
        book = _gated_book(tmp_path, max_gross_exposure_pct=100.0)
        assert _enter(book) is True
        _apply_us(book, None)
        view = compose_shadow_nav_krw(
            nominal_krw=_EQUITY, kr=book.kr_side_totals(), us=None,
            fx_rate=_FX, fx_as_of=None,
        )
        assert view.nav_basis == "KR_ONLY"
        assert view.nav_krw == pytest.approx(
            book._single_ledger_equity_krw(_EQUITY, book._unrealized_mark_krw())
        )
        assert view.gross_krw == pytest.approx(book._gross_committed_kr_krw())
        assert view.open_risk_krw == pytest.approx(book._open_risk_committed_krw())
