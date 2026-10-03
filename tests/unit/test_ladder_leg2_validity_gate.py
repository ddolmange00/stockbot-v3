"""W1-C2 leg2 SetupValidityGate on the shadow book: pre-touch invalidation reap and post-fill reason stamp."""
from __future__ import annotations

import logging
from datetime import UTC, datetime

from stockbot.app.runtime.shadow_lifecycle import ShadowBook
from stockbot.shared.contracts.candidate_schema import (
    CandidateItem,
    EngineFamilyScores,
    KeyLevels,
)
from stockbot.shared.contracts.feed_models import PriceSnapshot
from stockbot.shared.quant.risk_sizer import SizingParams

NOW = "2026-06-26T01:00:00+00:00"
SYM = "005930"
_FRI = datetime(2026, 6, 26, 5, 0, tzinfo=UTC)  # 금요일 14:00 KST — 연속세션
_RUN_ID = "counterfactual-20260626010000-ab12"

# 좌표(기존 사다리 픽스처와 동일): leg1=75000 > leg2=72000 > plan_stop=71200. pre-touch 밴드=(72000,75000).
_LEG1, _LEG2, _PLAN_STOP = 75000.0, 72000.0, 71200.0


# --------------------------------- live 픽스처 (test_live_ladder_wiring 미러·자체 보유) ---------------


def _cand(
    *, invalidation: tuple[str, ...] = (), support: float = _LEG2,
    types: tuple[str, ...] = ("SWING_PULLBACK",),
    playbooks: tuple[str, ...] = ("SWING_PULLBACK_BUY",),
    symbol: str = SYM,
) -> CandidateItem:
    """게이트 입력 후보. support 로 support_break 발동 기하를, types 로 breakout-family 를 제어."""
    return CandidateItem(
        symbol=symbol, rank=1, context_score=80.0, intraday_potential_score=70.0,
        swing_context_score=80.0, candidate_types=types,
        engine_family_scores=EngineFamilyScores(liquidity=90.0),
        allowed_playbooks=playbooks,
        key_levels=KeyLevels(
            support=support, support_zone_lo=_LEG2, support_zone_hi=_LEG1, resistance=90000.0,
        ),
        activation_required=(), risk_flags=(), engine_votes=(),
        invalidation=invalidation,
        market_cap_krw=5.0e11,
        scenario_entry=_LEG1, scenario_stop=_LEG2 - 1000.0, scenario_target=90000.0,
    )


# support=74000 → threshold 74000*(1-0.5%)=73630. pre-touch price 73000 < 73630 → INVALIDATED 확정.
_INVAL_CAND: dict = {"invalidation": ("support_break_intraday",), "support": 74000.0}


# ================================ shadow: consider_plan_key 동형 (S1~S4·B1) ========================


def _shadow_book(tmp_path) -> ShadowBook:
    return ShadowBook(
        tmp_path, run_id=_RUN_ID, sizing_params=SizingParams(), apply_slippage=False, max_stop_pct_swing=0.49, dynamic_placement_enabled=False,
    )


def _snap(price: float) -> PriceSnapshot:
    return PriceSnapshot(symbol=SYM, ts_iso=NOW, price=price)


def _book_with_leg1_filled(tmp_path):
    """사다리 생성(76000·미체결) → leg1 체결(75000). 반환 = (book, plan_key, leg1 체결 후 qty)."""
    book = _shadow_book(tmp_path)
    created = book.consider_plan_entry(_cand(), _snap(76000.0), now=_FRI, atr=2000.0)
    assert created is True
    key = book._plan_key_for_symbol(SYM)
    book.consider_plan_key(key, _snap(_LEG1), 2.0, now=_FRI, candidate=_cand())
    assert key in book.positions  # leg1 filled
    assert book.plans[key].plan.pending_legs()  # leg2 pending
    return book, key, book.positions[key].position.qty_open


def test_s1_shadow_pretouch_invalidated_cancels_pending_leg1_kept(tmp_path):
    """S1: pre-touch(73000 > leg2 72000) + 확정 INVALIDATED → 미체결 leg 철회·leg1 포지션 유지."""
    book, key, q1 = _book_with_leg1_filled(tmp_path)
    book.consider_plan_key(key, _snap(73000.0), 2.0, now=_FRI, candidate=_cand(**_INVAL_CAND))
    assert key not in book.plans  # 미체결 leg 철회
    assert key in book.positions  # leg1 관리 지속(무접촉)
    assert book.positions[key].position.qty_open == q1


def test_s2_shadow_touch_is_held_when_the_verdict_is_not_yes(tmp_path):
    """S2(STR-19 1단계): 터치(72000) + invalidated 형상 → **보류**(체결 안 함·철회도 아님).

    live ``_tick_ladder`` 5 의 verdict 게이트와 같은 계약이다 — 계획·미체결 leg 는 남고 다음
    패스가 다시 판정한다(보류이지 취소가 아니다)."""
    book, key, q1 = _book_with_leg1_filled(tmp_path)
    book.consider_plan_key(key, _snap(_LEG2), 2.0, now=_FRI, candidate=_cand(**_INVAL_CAND))
    assert key in book.positions
    assert book.positions[key].position.qty_open == q1   # grow 없음 = 미체결
    assert key in book.plans and book.plans[key].plan.pending_legs()   # 계획 유지(보류)


def test_s2_prime_shadow_touch_fills_when_the_thesis_is_intact(tmp_path):
    """대조군(공허 방지): 같은 터치라도 논지가 살아 있으면 체결한다."""
    book, key, q1 = _book_with_leg1_filled(tmp_path)
    book.consider_plan_key(key, _snap(_LEG2), 2.0, now=_FRI, candidate=_cand())
    assert book.positions[key].position.qty_open > q1  # grow = 체결


def test_s3_shadow_candidate_none_gate_inert(tmp_path):
    """S3: candidate None(구 호출부/스캔 드랍) → 게이트 무접촉(pending 유지 = 기존 거동)."""
    book, key, _ = _book_with_leg1_filled(tmp_path)
    book.consider_plan_key(key, _snap(73000.0), 2.0, now=_FRI)
    assert key in book.plans  # 유지


def test_s4_shadow_pretouch_pass_not_invalidated(tmp_path):
    """S4: NOT_INVALIDATED(support=72000·threshold 71640<73000) → 통과(pending 유지)."""
    book, key, _ = _book_with_leg1_filled(tmp_path)
    book.consider_plan_key(
        key, _snap(73000.0), 2.0, now=_FRI,
        candidate=_cand(invalidation=("support_break_intraday",), support=_LEG2),
    )
    assert key in book.plans


def test_b1_shadow_plan_invalidated_reap_stamps_fired_tokens(tmp_path, monkeypatch, caplog):
    """B1: EXIT-lean 보류로 fill 억제된 채 price<=plan_stop → 기존 plan_invalidated reap 이
    invalidation fired 토큰을 로그에 스탬프(reason 어휘·reap 거동 불변·기록만)."""
    import stockbot.app.runtime.shadow_lifecycle as sl
    book, key, q1 = _book_with_leg1_filled(tmp_path)
    # 강제 EXIT-lean(체결 보류) — 게이트 대상 분기(step 7)를 결정론적으로 도달시킨다(상태 검증은 실 store).
    monkeypatch.setattr(sl, "should_allow_ladder_leg_add", lambda **kw: False)
    with caplog.at_level(logging.INFO, logger=sl.log.name):
        book.consider_plan_key(
            key, _snap(71000.0), 2.0, now=_FRI, candidate=_cand(**_INVAL_CAND),
        )
    assert key not in book.plans  # 기존 reap 거동 불변
    assert key in book.positions  # leg1 유지
    assert book.positions[key].position.qty_open == q1
    recs = [
        rec for rec in caplog.records
        if rec.message == "shadow_plan_reaped"
        and getattr(rec, "trigger", None) == "plan_invalidated"
    ]
    assert recs, "plan_invalidated reap 로그 부재"
    assert "support_break_intraday" in getattr(recs[-1], "invalidation_fired", [])


# ================================ F2: 복합키 후보 매핑 (grok/codex S2) =============================


def test_f2c_shadow_mismatched_candidate_fail_open(tmp_path):
    """F2(shadow 방어심층): plan setup(S03s)과 불일치하는 breakout 후보(발동 기하)를 직접 주입해도
    _candidate_matches_setup 이 걸러 fail-open(pending 유지)."""
    book, key, _ = _book_with_leg1_filled(tmp_path)  # plan strategy = S03s_pullback_swing
    mismatched = _cand(
        invalidation=("support_break_intraday",), support=74000.0,
        types=("SWING_BREAKOUT",), playbooks=("SWING_BREAKOUT",),
    )
    book.consider_plan_key(key, _snap(73000.0), 2.0, now=_FRI, candidate=mismatched)
    assert key in book.plans  # 오주입 차단 → 게이트 미발동(기존 거동)
