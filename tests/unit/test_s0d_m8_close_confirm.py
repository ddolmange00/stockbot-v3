"""S0D M-8 (flow/13) — 레벨 이탈 종가확정 (CloseConfirmParams·ShadowBook.consider_close_confirm_break).

순수 판정(윈도우 시각·break 버퍼) + shadow book-level sweep: 마감 윈도우(15:20+) 이후 스윙 보유의
구조(structure_lo) 이탈을 종가 근사(윈도우 관측가)로 최종 판정 → 전량 청산(CLOSE_CONFIRM_BREAK·FINAL)
+ 대기주문 reap. STR-3 이후 지평별 제외 게이트 없음. structure_lo None = fail-open.
anticipatory(D1)와 병행(먼저 잡으면 무대상).
"""
from __future__ import annotations

import json
from datetime import UTC, datetime, time
from zoneinfo import ZoneInfo

import pytest

from stockbot.app.runtime.shadow_lifecycle import ShadowBook
from stockbot.entry.entry_decider import TriggerIntent
from stockbot.learning.exit_attribution import trade_event_partition_paths
from stockbot.position.close_confirm_break import (
    CloseConfirmParams,
    close_confirm_window_due,
    parse_close_confirm_params,
)
from stockbot.shared.contracts.candidate_schema import (
    CandidateItem,
    EngineFamilyScores,
    KeyLevels,
)
from stockbot.shared.contracts.feed_models import PriceSnapshot
from stockbot.shared.utils.time_utils import market_trading_date

from ._shadow_keys import _has_pend, _has_pos, _pos

_KST = ZoneInfo("Asia/Seoul")


# ----------------------------------------------------------------- 순수 판정
def test_close_confirm_window_boundary():
    p = CloseConfirmParams()
    assert p.window == time(15, 20)
    assert p.break_buffer_pct == 0.5
    assert close_confirm_window_due(datetime(2026, 7, 7, 15, 19, 59, tzinfo=_KST), p) is False
    assert close_confirm_window_due(datetime(2026, 7, 7, 15, 20, 0, tzinfo=_KST), p) is True
    # UTC 입력도 KST 변환(15:20 KST = 06:20 UTC)
    assert close_confirm_window_due(datetime(2026, 7, 7, 6, 20, tzinfo=UTC), p) is True
    assert close_confirm_window_due(datetime(2026, 7, 7, 6, 19, tzinfo=UTC), p) is False


def test_parse_close_confirm_params():
    assert parse_close_confirm_params(None).window == time(15, 20)
    assert parse_close_confirm_params("1525").window == time(15, 25)
    assert parse_close_confirm_params("1525", 0.3).break_buffer_pct == 0.3
    with pytest.raises(ValueError):
        parse_close_confirm_params("1530")  # >= 15:30 (윈도우 상한 초과)
    with pytest.raises(ValueError):
        parse_close_confirm_params("1519")  # < 15:20 (윈도우 하한 미만)
    with pytest.raises(ValueError):
        parse_close_confirm_params("bad")
    with pytest.raises(ValueError):
        parse_close_confirm_params(None, 100.0)  # buffer >= 100


# ----------------------------------------------------------------- shadow sweep
# structure_lo(종가확정 판정 레벨) = structure_stop(진입 인자). current_stop(protective) = scenario_stop.
# 둘을 분리(scenario_stop < structure_stop)해 band(stop < price < structure_lo)에서 M-8 을 검증한다 —
# 그렇지 않으면 manage(stop_hit)가 먼저 청산해 M-8 이 무대상이 된다.
def _cand(symbol: str, playbook: str, *, scenario_stop: float = 66000.0) -> CandidateItem:
    return CandidateItem(
        symbol=symbol, rank=1, context_score=80.0, intraday_potential_score=70.0,
        swing_context_score=60.0, candidate_types=("SWING_MOMENTUM",),
        engine_family_scores=EngineFamilyScores(liquidity=90.0),
        allowed_playbooks=(playbook,),
        key_levels=KeyLevels(orb_high=72000.0, orb_low=70000.0, support=70000.0, resistance=90000.0),
        activation_required=("rvol_confirm",), risk_flags=(), engine_votes=(),
        market_cap_krw=5.0e11,
        scenario_entry=72000.0, scenario_stop=scenario_stop, scenario_target=90000.0,
    )


def _snap(symbol: str, price: float = 72000.0) -> PriceSnapshot:
    return PriceSnapshot(symbol=symbol, ts_iso="2026-07-07T05:00:00+00:00", price=price)


def _book(tmp_path, **kw) -> ShadowBook:
    # 손절폭 게이트 격리(픽스처 scenario_stop 68000 vs entry 72000 = 5.56% > SWING 상한 8%? no → 안전.
    # DAY 상한 3% 는 스윙 픽스처엔 무관하나 진입 안정 위해 넓게).
    return ShadowBook(
        tmp_path, run_id="counterfactual-20260707-m8",
        session_date=market_trading_date("KR", datetime(2026, 7, 7, 5, 0, tzinfo=UTC)), max_stop_pct_swing=0.49,
        **kw,
    )


_ENTRY_NOW = datetime(2026, 7, 7, 5, 0, 0, tzinfo=UTC)   # 14:00 KST — 진입
_WIN_NOW = datetime(2026, 7, 7, 6, 25, 0, tzinfo=UTC)    # 15:25 KST — 종가확정 윈도우 안
_PRE_NOW = datetime(2026, 7, 7, 6, 10, 0, tzinfo=UTC)    # 15:10 KST — 윈도우 전


def _enter(book, symbol, playbook, now=_ENTRY_NOW, structure_stop=68000.0):
    # structure_stop(=structure_lo 종가확정 레벨) 68000 을 명시 주입. current_stop = scenario_stop(66000).
    ok = book.consider_entry(
        _cand(symbol, playbook), _snap(symbol), would_trigger=True, now=now,
        structure_stop=structure_stop,
    )
    return ok


def _closed_events(tmp_path):
    events = []
    for path in trade_event_partition_paths(tmp_path):
        events += [json.loads(line) for line in path.read_text(encoding="utf-8").splitlines() if line.strip()]
    return events


def test_close_confirm_breaks_swing_below_structure(tmp_path):
    book = _book(tmp_path)
    assert _enter(book, "000660", "SWING_BREAKOUT")  # S04 eod_flatten=False·structure_lo=68000
    assert _pos(book, "000660").position.structure_lo == 68000.0
    # 종가 근사(윈도우 관측가) 67000 < 68000*(1-0.005)=67660 → 이탈 확정
    book.consider_close_confirm_break(_WIN_NOW, {"000660": _snap("000660", 67000.0)})
    assert not _has_pos(book, "000660")  # 종가확정 청산됨
    closed = next(e for e in _closed_events(tmp_path) if e["event_type"] == "TRADE_CLOSED")
    assert closed["payload"]["exit_reason"] == "CLOSE_CONFIRM_BREAK"


def test_close_confirm_holds_above_structure(tmp_path):
    book = _book(tmp_path)
    assert _enter(book, "000660", "SWING_BREAKOUT")
    # 68000 이상 마감 → 이탈 아님(hold)
    book.consider_close_confirm_break(_WIN_NOW, {"000660": _snap("000660", 68500.0)})
    assert _has_pos(book, "000660")


def test_close_confirm_buffer_boundary(tmp_path):
    # 버퍼 경계: threshold = 68000*(1-0.005) = 67660. price < threshold 만 이탈(strict <).
    book = _book(tmp_path)
    assert _enter(book, "000660", "SWING_BREAKOUT")
    book.consider_close_confirm_break(_WIN_NOW, {"000660": _snap("000660", 67660.0)})
    assert _has_pos(book, "000660")  # == threshold → 이탈 아님(strict)
    book.consider_close_confirm_break(_WIN_NOW, {"000660": _snap("000660", 67659.0)})
    assert not _has_pos(book, "000660")  # < threshold → 이탈


def test_close_confirm_noop_before_window(tmp_path):
    book = _book(tmp_path)
    assert _enter(book, "000660", "SWING_BREAKOUT")
    # 15:10 — 윈도우 전이라 종가확정 미도래(가격이 이탈이어도 발화 안 함)
    book.consider_close_confirm_break(_PRE_NOW, {"000660": _snap("000660", 67000.0)})
    assert _has_pos(book, "000660")


def test_close_confirm_has_no_horizon_exclusion_after_str3(tmp_path):
    """STR-3(단타 폐기): 구 ``eod_flatten`` style 제외 게이트가 사라져 **전 보유**가 같은 종가확정
    판정을 받는다(구 거동은 단타를 15:19 consider_eod 에 넘기고 여기서 제외했다)."""
    book = _book(tmp_path)
    assert _enter(book, "005930", "SWING_BREAKOUT")
    book.consider_close_confirm_break(_WIN_NOW, {"005930": _snap("005930", 67000.0)})
    assert not _has_pos(book, "005930")  # 제외 없음 → 구조 이탈이면 청산


def test_close_confirm_fail_open_no_structure(tmp_path):
    # structure_lo None(structure_stop >= entry → 미운반·S02 검수 MAJOR-1 가드) = 미평가(fail-open).
    book = _book(tmp_path)
    # structure_stop 을 entry(72000) 위(80000)로 → structure_stop >= entry_fill → structure_lo=None.
    # current_stop 은 scenario_stop(66000)이라 진입은 정상.
    ok = book.consider_entry(
        _cand("000660", "SWING_BREAKOUT"), _snap("000660"), would_trigger=True,
        now=_ENTRY_NOW, structure_stop=80000.0,
    )
    assert ok and _pos(book, "000660").position.structure_lo is None
    book.consider_close_confirm_break(_WIN_NOW, {"000660": _snap("000660", 60000.0)})
    assert _has_pos(book, "000660")  # None → fail-open(미평가·60000 이 stop 66000 아래여도 M-8 무관)


def test_close_confirm_fail_open_unpriced_position(tmp_path):
    # 윈도우 패스가 unpriced 인데 last_seen 없음 → 종가 근사 소스 부재 → 미평가(fail-open).
    book = _book(tmp_path)
    assert _enter(book, "000660", "SWING_BREAKOUT")
    book.consider_close_confirm_break(_WIN_NOW, {"000660": None})
    assert _has_pos(book, "000660")  # 종가 근사 없음 → hold


def test_close_confirm_uses_last_seen_when_unpriced(tmp_path):
    # unpriced 이나 직전 priced 관측(last_seen)이 이탈이면 그 값으로 종가확정(폴백).
    book = _book(tmp_path)
    assert _enter(book, "000660", "SWING_BREAKOUT")
    # 직전 priced manage 로 last_seen_price 갱신(이탈가 67000 — stop 아님·structure_lo 밴드)
    book.consider_manage("000660", _snap("000660", 67000.0), now=_ENTRY_NOW)
    assert _has_pos(book, "000660")  # stop=structure_stop-buffer 아래라 manage 는 hold
    assert _pos(book, "000660").last_seen_price == 67000.0
    book.consider_close_confirm_break(_WIN_NOW, {"000660": None})  # unpriced → last_seen 폴백
    assert not _has_pos(book, "000660")  # 폴백 종가 근사로 이탈 확정


def test_close_confirm_reaps_swing_pending(tmp_path):
    # 미체결 스윙 대기주문(structure_lo provenance 이탈) → reap. structure_stop 68000 명시.
    book = _book(tmp_path)
    armed = book.consider_entry(
        _cand("000660", "SWING_PULLBACK_BUY"), _snap("000660"), would_trigger=True,
        now=_ENTRY_NOW, intent=TriggerIntent.PULLBACK_LIMIT, limit_price=71000.0,
        structure_stop=68000.0,
    )
    assert armed and _has_pend(book, "000660")
    book.consider_close_confirm_break(_WIN_NOW, {"000660": _snap("000660", 67000.0)})
    assert not _has_pend(book, "000660")  # 종가확정 이탈 → reaped


def test_close_confirm_pending_fail_open_unpriced(tmp_path):
    # 대기주문은 last_seen 이력 無 → priced 없으면 미평가(fail-open, 유지).
    book = _book(tmp_path)
    armed = book.consider_entry(
        _cand("000660", "SWING_PULLBACK_BUY"), _snap("000660"), would_trigger=True,
        now=_ENTRY_NOW, intent=TriggerIntent.PULLBACK_LIMIT, limit_price=71000.0,
        structure_stop=68000.0,
    )
    assert armed and _has_pend(book, "000660")
    book.consider_close_confirm_break(_WIN_NOW, {"000660": None})
    assert _has_pend(book, "000660")  # priced 없음 → 유지


def test_close_confirm_parallel_with_anticipatory(tmp_path):
    # 병행 무간섭: anticipatory 가 먼저 청산했으면 M-8 은 무대상(positions 에서 빠짐 = no-op).
    # 여기선 anticipatory 미발화(1틱)라 M-8 이 종가확정 청산 — 둘이 같은 structure_lo 축·충돌 없음.
    from stockbot.position.anticipatory_exit import AnticipatoryParams
    book = _book(tmp_path, anticipatory_params=AnticipatoryParams(confirm_polls=3, rvol_min=1.5))
    assert _enter(book, "000660", "SWING_BREAKOUT")
    # anticipatory 1틱(streak=1 < 3) → HOLD. 그 후 M-8 윈도우에서 종가확정 청산.
    book.consider_anticipatory("000660", _snap("000660", 67000.0), 2.0, now=_ENTRY_NOW)
    assert _has_pos(book, "000660")  # anticipatory streak 미달 → 유지
    book.consider_close_confirm_break(_WIN_NOW, {"000660": _snap("000660", 67000.0)})
    assert not _has_pos(book, "000660")  # M-8 종가확정 청산


def test_close_confirm_env_disabled_via_window(tmp_path):
    # 윈도우를 15:29 로 밀면 15:25 패스는 미도래(운영 노브 검증).
    book = _book(tmp_path, close_confirm_params=CloseConfirmParams(window=time(15, 29)))
    assert _enter(book, "000660", "SWING_BREAKOUT")
    book.consider_close_confirm_break(_WIN_NOW, {"000660": _snap("000660", 67000.0)})
    assert _has_pos(book, "000660")  # 15:25 < 15:29 → 미도래
