"""F-2 snapshot-age gate in the shadow book: a stale quote never trails but a breached stop still exits."""
from __future__ import annotations

from datetime import UTC, datetime

from stockbot.shared.contracts.feed_models import PriceSnapshot

# ════════════════════ F-1 보호 스톱 선평가 ════════════════════


# ════════════════════ F-2 스냅샷 나이 게이트 ════════════════════


# ════════════════════ 프로덕션 배선 (게이트가 실제로 켜지나) ════════════════════


# ════════════════════ shadow 파리티 (F-7: 규칙이 갈리면 prior 가 live 를 예측 못 한다) ════════════════════

_SH_NOW = datetime(2026, 6, 26, 1, 0, 0, tzinfo=UTC)
_SH_FRESH = "2026-06-26T00:59:58+00:00"   # 2s 전
_SH_STALE = "2026-06-26T00:55:00+00:00"   # 300s 전
_SH_SYM = "005930"
_SH_PB = "SWING_BREAKOUT"
_SH_STRAT = "S04_swing_breakout"
_SH_STOP = 70000.0


def _sh_snap(price: float, ts_iso: str) -> PriceSnapshot:
    return PriceSnapshot(symbol=_SH_SYM, ts_iso=ts_iso, price=price)


def _sh_book(tmp_path, *, max_snapshot_age_sec: float | None = 120.0):
    """진입가 72000 · scenario_stop 70000 인 반사실 포지션 1건.

    나이 정책은 이제 **book 생성자**가 소유(consider_manage_key per-call 파라미터 제거 = 켜는 지점
    단일화·재검수 item5). age_now_fn 주입 = 벽시계 결정론(_SH_NOW 로 고정).
    """
    from stockbot.app.runtime.shadow_lifecycle import ShadowBook, make_position_key
    from stockbot.shared.contracts.candidate_schema import (
        CandidateItem,
        EngineFamilyScores,
        KeyLevels,
    )

    book = ShadowBook(
        tmp_path, run_id="counterfactual-20260626010000-ab12",
        max_snapshot_age_sec=max_snapshot_age_sec, age_now_fn=lambda: _SH_NOW,
    )
    cand = CandidateItem(
        symbol=_SH_SYM, rank=1, context_score=80.0, intraday_potential_score=70.0,
        swing_context_score=60.0, candidate_types=("SWING_BREAKOUT",),
        engine_family_scores=EngineFamilyScores(liquidity=90.0),
        allowed_playbooks=(_SH_PB,),
        # STR-3: 돌파 트리거는 S04 trigger_chain 2순위(prior_high). ``resistance`` 는 그 셋업의
        # stop_source 라 값이 있으면 사이저가 구조 스톱으로 전환돼 스톱 기하가 갈린다.
        key_levels=KeyLevels(prior_high=72000.0, support=70000.0),
        activation_required=("rvol_confirm",), risk_flags=(), engine_votes=(),
        market_cap_krw=5.0e11, style=None,
        scenario_entry=72000.0, scenario_stop=_SH_STOP, scenario_target=80000.0,
    )
    assert book.consider_entry(
        cand, _sh_snap(72000.0, _SH_FRESH), would_trigger=True, now=_SH_NOW,
        setup_playbook=_SH_PB,
    ) is True
    return book, make_position_key(_SH_SYM, _SH_STRAT)


def test_shadow_stale_below_stop_still_exits(tmp_path):
    """shadow 도 live 와 동일: stale + 스톱 아래 -> 청산(fail-safe)."""
    book, key = _sh_book(tmp_path)
    book.consider_manage_key(key, _sh_snap(69000.0, _SH_STALE), now=_SH_NOW)
    assert key not in book.positions, "stale 이라는 이유로 손절이 보류됐다(가장 나쁜 실패모드)"


def test_shadow_stale_above_stop_does_not_trail(tmp_path):
    """shadow 도 live 와 동일: stale + 스톱 위 -> data_unreliable_hold.

    분기 2 는 new_high 를 갱신하지 않으므로(분기 3+ 는 max(high, price)) high_water 가 관측축이다.
    """
    book, key = _sh_book(tmp_path)
    book.consider_manage_key(key, _sh_snap(78000.0, _SH_STALE), now=_SH_NOW)
    assert book.positions[key].position.high_water_price < 78000.0


def test_shadow_fresh_above_stop_still_trails(tmp_path):
    """회귀 가드: 신선하면 기존대로 high_water 갱신(게이트가 정상 관리를 죽이지 않는다)."""
    book, key = _sh_book(tmp_path)
    book.consider_manage_key(key, _sh_snap(78000.0, _SH_FRESH), now=_SH_NOW)
    assert book.positions[key].position.high_water_price >= 78000.0


def test_shadow_unwired_book_gate_off(tmp_path):
    """미배선 book(상한 None) -> 게이트 off = 구 거동 보존."""
    book, key = _sh_book(tmp_path, max_snapshot_age_sec=None)
    book.consider_manage_key(key, _sh_snap(78000.0, _SH_STALE), now=_SH_NOW)
    assert book.positions[key].position.high_water_price >= 78000.0


# ════════════════════ S2-1 나이-stale DATA_STALE 에스컬레이션 (무음 동결 방지) ════════════════════


# ════════════ F-6(PLAN §6-1): stale 임계 = 틱 카운트 → 경과 초 (위험 노출을 벽시계로 bound) ════════════
#
# 구 StaleProtectionParams(ticks=3, data_stale_ticks=12)는 "2~5s 틱" 전제 — 실측 틱은 16s~수 분이라
# 선제 flatten 이 ~50s~수 분, 알림이 ~3.3분+ 으로 출렁였다. 무가격 위험 노출(가격이 스톱을 뚫는데
# 못 보는 시간)은 벽시계에 비례하므로 판정 축을 초로 교체한다:
#   unpriced_grace_sec(60.0 prior = 구 의도 "연속 3회 관측 기회 상실" x 장중 실측 pass p50 16s ≈ 48s
#   → margin 라운드) · stale_alert_sec(180.0 = heartbeat 임계 정렬 — 3분 데이터 신뢰불가 = 운영자 개입급).


# ════════════ F-7: shadow-live 파리티 — cadence·신선도 규칙 단일 소스 ════════════
#
# 규칙이 두 모드에서 갈리면 shadow 성과가 live 를 예측하지 못한다(prior 보정 입력 오염 = 진행형
# 손해로 판정된 항목). 이 테스트들은 "같은 env 키·같은 기본값"을 소스 레벨에서 잠근다.
# (잔여·스코프 아웃: shadow 즉시체결 vs live deferred-fill 1틱 — 체결 모델링 재설계 = 별도 슬라이스.)


def test_f7_shadow_book_rejects_bad_grace(tmp_path):
    import pytest as _pytest

    from stockbot.app.runtime.shadow_lifecycle import ShadowBook

    with _pytest.raises(ValueError):
        ShadowBook(tmp_path, run_id="counterfactual-20260626010000-ab12", unpriced_grace_sec=0.0)
