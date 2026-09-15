"""S0D Phase 4 X-A: 발화 틱 확인 게이트 (X-1 RVOL·거래대금 · X-3 VI) 단위 테스트.

순수 판정 함수(:func:`evaluate_entry_confirm`) + VI 재개-hold 추적기(:class:`ViResumeTracker`) +
KIS inquire-price VI 필드 파서(:func:`trade.observe.feed.kis_feed._vi_active`)의 분기 테이블을
전수 커버한다(원칙 H). 소프트 게이트 = ``held`` 면 이번 틱 발화만 보류(WATCH 유지), reject 아님.
"""
from __future__ import annotations

from datetime import UTC, datetime, timedelta

import pytest

from stockbot.entry.watch.entry_confirm import (
    BREAKOUT_FAMILY_TYPES,
    EntryConfirmOutcome,
    EntryConfirmParams,
    ViResumeTracker,
    evaluate_entry_confirm,
)
from stockbot.markets.kr.feed.kis_feed import _vi_active
from stockbot.shared.contracts.candidate_schema import (
    CandidateItem,
    EngineFamilyScores,
    KeyLevels,
)
from stockbot.shared.contracts.feed_models import PriceSnapshot

_NOW = datetime(2026, 7, 7, 4, 0, 0, tzinfo=UTC)
_P = EntryConfirmParams()  # prior: rvol_min 2.0, turnover_min 50억, vi_resume_hold 60s


def _cand(*, types=("SWING_BREAKOUT",)) -> CandidateItem:
    return CandidateItem(
        symbol="000660", rank=1, context_score=80.0, intraday_potential_score=70.0,
        swing_context_score=60.0, candidate_types=tuple(types),
        engine_family_scores=EngineFamilyScores(liquidity=90.0),
        allowed_playbooks=("SWING_BREAKOUT",),
        key_levels=KeyLevels(resistance=80000.0, support=70000.0),
        activation_required=("rvol_confirm",), risk_flags=(), engine_votes=(),
    )


def _snap(*, price=72000.0, volume=1_000_000.0, vi_active=None) -> PriceSnapshot:
    return PriceSnapshot(
        symbol="000660", ts_iso="2026-07-07T04:00:00+00:00", price=price,
        volume=volume, vi_active=vi_active,
    )


# --------------------------------------------------------------------------- #
# X-3 VI 필드 파서 (_vi_active)
# --------------------------------------------------------------------------- #
def test_vi_parser_normal_n():
    assert _vi_active({"vi_cls_code": "N", "ovtm_vi_cls_code": "N"}) is False


def test_vi_parser_static_vi_active():
    assert _vi_active({"vi_cls_code": "1", "ovtm_vi_cls_code": "N"}) is True


def test_vi_parser_overtime_vi_active():
    assert _vi_active({"vi_cls_code": "N", "ovtm_vi_cls_code": "2"}) is True


def test_vi_parser_absent_is_none():
    assert _vi_active({}) is None  # 필드 부재 → 미상(fail-open)


def test_vi_parser_empty_string_is_none():
    # 빈 문자열/공백은 '정상 N'으로 날조하지 않고 부재 취급(원칙 A)
    assert _vi_active({"vi_cls_code": "", "ovtm_vi_cls_code": "  "}) is None


def test_vi_parser_lowercase_n_normal():
    assert _vi_active({"vi_cls_code": "n"}) is False


# --------------------------------------------------------------------------- #
# X-3 VI 게이트 (evaluate_entry_confirm)
# --------------------------------------------------------------------------- #
def test_vi_active_holds_all_candidates():
    # breakout 이 아니어도 VI 발동 중이면 보류(전 후보 적용)
    cand = _cand(types=("SWING_PULLBACK",))
    r = evaluate_entry_confirm(
        cand, _snap(vi_active=True), rvol=5.0, vi_cleared_recently=False, params=_P
    )
    assert r.held is True
    assert r.outcome is EntryConfirmOutcome.HOLD_VI_ACTIVE


def test_vi_none_fail_open():
    # vi_active None(필드 부재) → VI 미평가(fail-open) — 다른 조건 충족 시 PASS
    r = evaluate_entry_confirm(
        _cand(), _snap(vi_active=None, volume=1_000_000.0, price=72000.0),
        rvol=5.0, vi_cleared_recently=False, params=_P,
    )
    assert r.held is False


def test_vi_resume_hold_holds():
    r = evaluate_entry_confirm(
        _cand(), _snap(vi_active=False), rvol=5.0, vi_cleared_recently=True, params=_P
    )
    assert r.outcome is EntryConfirmOutcome.HOLD_VI_RESUME


# --------------------------------------------------------------------------- #
# X-1 RVOL·거래대금 (breakout-family 한정)
# --------------------------------------------------------------------------- #
def test_rvol_below_min_holds_breakout():
    r = evaluate_entry_confirm(
        _cand(), _snap(), rvol=1.5, vi_cleared_recently=False, params=_P
    )
    assert r.outcome is EntryConfirmOutcome.HOLD_RVOL


def test_rvol_at_min_passes():
    # rvol == min(2.0)은 통과(strict < 미달만 보류)
    r = evaluate_entry_confirm(
        _cand(), _snap(price=72000.0, volume=1_000_000.0),  # turnover 720억 >= 50억
        rvol=2.0, vi_cleared_recently=False, params=_P,
    )
    assert r.held is False


def test_rvol_none_fail_open():
    # rvol 생산자 없음(None) → RVOL 게이트 fail-open (turnover OK 면 PASS)
    r = evaluate_entry_confirm(
        _cand(), _snap(price=72000.0, volume=1_000_000.0),
        rvol=None, vi_cleared_recently=False, params=_P,
    )
    assert r.held is False


def test_rvol_gate_skipped_for_non_breakout():
    # 눌림/평균회귀(비 breakout)는 RVOL 확장을 요구하지 않음 → 낮은 rvol 도 PASS
    cand = _cand(types=("SWING_PULLBACK",))
    r = evaluate_entry_confirm(
        cand, _snap(), rvol=0.5, vi_cleared_recently=False, params=_P
    )
    assert r.held is False


def test_turnover_below_min_holds_breakout():
    # price 100 x volume 1000 = 10만 < 50억 → 보류
    r = evaluate_entry_confirm(
        _cand(), _snap(price=100.0, volume=1000.0),
        rvol=5.0, vi_cleared_recently=False, params=_P,
    )
    assert r.outcome is EntryConfirmOutcome.HOLD_TURNOVER


def test_turnover_none_fail_open():
    # volume 부재 → 거래대금 미상 → fail-open(진입 차단으로 새지 않게)
    r = evaluate_entry_confirm(
        _cand(), _snap(price=72000.0, volume=None),
        rvol=5.0, vi_cleared_recently=False, params=_P,
    )
    assert r.held is False


# --------------------------------------------------------------------------- #
# B-5: X-1 RVOL transient-None fail-open 계측 (rvol_unavailable 스탬프 — 정책 무변경)
# --------------------------------------------------------------------------- #
def test_rvol_unavailable_stamped_on_breakout_none():
    # breakout-family + rvol None → fail-open PASS 이되 rvol_unavailable=True 로 계측(빈도 관측용).
    r = evaluate_entry_confirm(
        _cand(), _snap(price=72000.0, volume=1_000_000.0),
        rvol=None, vi_cleared_recently=False, params=_P,
    )
    assert r.held is False and r.rvol_unavailable is True


def test_rvol_unavailable_stamped_on_non_finite():
    # 비유한 rvol(nan) 도 X-1 fail-open 대상 → rvol_unavailable=True.
    r = evaluate_entry_confirm(
        _cand(), _snap(price=72000.0, volume=1_000_000.0),
        rvol=float("nan"), vi_cleared_recently=False, params=_P,
    )
    assert r.rvol_unavailable is True


def test_rvol_available_not_stamped():
    # 정상 rvol → rvol_unavailable=False(가용).
    r = evaluate_entry_confirm(
        _cand(), _snap(price=72000.0, volume=1_000_000.0),
        rvol=3.0, vi_cleared_recently=False, params=_P,
    )
    assert r.rvol_unavailable is False


def test_rvol_unavailable_not_stamped_for_non_breakout():
    # 비 breakout 은 X-1 미적용 → rvol None 이어도 rvol_unavailable=False(계측 대상 아님).
    cand = _cand(types=("SWING_PULLBACK",))
    r = evaluate_entry_confirm(
        cand, _snap(), rvol=None, vi_cleared_recently=False, params=_P,
    )
    assert r.rvol_unavailable is False


def test_rvol_unavailable_independent_of_vi_hold():
    # rvol None 이 VI 보류 틱에도 계측된다(outcome 과 독립 — "이 틱 rvol 미가용" 사실 자체 기록).
    r = evaluate_entry_confirm(
        _cand(), _snap(vi_active=True), rvol=None, vi_cleared_recently=False, params=_P,
    )
    assert r.outcome is EntryConfirmOutcome.HOLD_VI_ACTIVE and r.rvol_unavailable is True


def test_rvol_none_never_yields_hold_rvol():
    # 상호배타 확인: rvol None(unavailable)은 HOLD_RVOL 을 만들지 않는다(fail-open).
    r = evaluate_entry_confirm(
        _cand(), _snap(price=72000.0, volume=1_000_000.0),
        rvol=None, vi_cleared_recently=False, params=_P,
    )
    assert r.outcome is not EntryConfirmOutcome.HOLD_RVOL


def test_all_conditions_met_passes():
    r = evaluate_entry_confirm(
        _cand(), _snap(price=72000.0, volume=1_000_000.0, vi_active=False),
        rvol=3.0, vi_cleared_recently=False, params=_P,
    )
    assert r.held is False
    assert r.outcome is EntryConfirmOutcome.PASS


def test_vi_precedes_rvol():
    # VI 발동은 RVOL 미달보다 먼저 평가(단일가 정지 중엔 확인 무의미)
    r = evaluate_entry_confirm(
        _cand(), _snap(vi_active=True), rvol=1.0, vi_cleared_recently=False, params=_P
    )
    assert r.outcome is EntryConfirmOutcome.HOLD_VI_ACTIVE


# --------------------------------------------------------------------------- #
# ViResumeTracker
# --------------------------------------------------------------------------- #
def test_tracker_records_active_and_holds_within_window():
    t = ViResumeTracker()
    t.observe("000660", True, _NOW)
    # 30s 후: hold 창(60s) 안 → True
    assert t.cleared_recently("000660", _NOW + timedelta(seconds=30), 60.0) is True


def test_tracker_hold_expires_after_window():
    t = ViResumeTracker()
    t.observe("000660", True, _NOW)
    # 61s 후: hold 창 밖 → False
    assert t.cleared_recently("000660", _NOW + timedelta(seconds=61), 60.0) is False


def test_tracker_at_window_boundary_still_held():
    t = ViResumeTracker()
    t.observe("000660", True, _NOW)
    # 정확히 60s: <= 이므로 여전히 hold
    assert t.cleared_recently("000660", _NOW + timedelta(seconds=60), 60.0) is True


def test_tracker_never_seen_vi_not_held():
    t = ViResumeTracker()
    assert t.cleared_recently("000660", _NOW, 60.0) is False


def test_tracker_inactive_does_not_reset_last_active():
    t = ViResumeTracker()
    t.observe("000660", True, _NOW)
    # 이후 False/None 관측은 마지막 활성 시각을 갱신하지 않음(재개-hold 창 보존)
    t.observe("000660", False, _NOW + timedelta(seconds=10))
    t.observe("000660", None, _NOW + timedelta(seconds=20))
    assert t.cleared_recently("000660", _NOW + timedelta(seconds=30), 60.0) is True


def test_tracker_prunes_stale_entries():
    # hold 창을 한참(>10x hold_sec) 지난 엔트리는 조회 시점에 제거(무한 성장 차단) — 판정 무영향
    t = ViResumeTracker()
    t.observe("000660", True, _NOW)
    t.observe("005930", True, _NOW)
    # 601s 후(> 60x10=600s): 000660 조회 → 두 stale 엔트리 모두 prune
    assert t.cleared_recently("000660", _NOW + timedelta(seconds=601), 60.0) is False
    assert t._last_vi_active_at == {}
    # 창 내(30s) 엔트리는 prune 대상 아님
    t.observe("000660", True, _NOW)
    assert t.cleared_recently("000660", _NOW + timedelta(seconds=30), 60.0) is True
    assert "000660" in t._last_vi_active_at


# --------------------------------------------------------------------------- #
# Params 검증
# --------------------------------------------------------------------------- #
@pytest.mark.parametrize("kwargs", [
    {"rvol_min": 0.0}, {"rvol_min": float("nan")},
    {"turnover_min": -1.0}, {"vi_resume_hold_sec": float("inf")},
])
def test_params_reject_non_positive_or_non_finite(kwargs):
    with pytest.raises(ValueError):
        EntryConfirmParams(**kwargs)


def test_breakout_family_membership():
    # X-1 은 이 집합의 candidate_type 에만 적용
    assert "SWING_BREAKOUT" in BREAKOUT_FAMILY_TYPES
    assert "SWING_BREAKOUT" in BREAKOUT_FAMILY_TYPES
    assert "SWING_PULLBACK" not in BREAKOUT_FAMILY_TYPES


def test_family_partition_covers_all_candidate_types():
    """파티션 가드(permissive drift 차단): ①오타/스키마 밖 타입 없음(subset) ②breakout + non-breakout
    == CANDIDATE_TYPES 완전 분할 — 스키마에 신규 타입이 추가되면 여기(및 모듈 import 가드)가 깨져
    'X-1 적용/미적용' 명시 결정을 강제한다."""
    from stockbot.entry.watch.entry_confirm import NON_BREAKOUT_FAMILY_TYPES
    from stockbot.shared.contracts.candidate_schema import CANDIDATE_TYPES

    assert BREAKOUT_FAMILY_TYPES <= CANDIDATE_TYPES          # 오타 차단
    assert NON_BREAKOUT_FAMILY_TYPES <= CANDIDATE_TYPES
    assert not (BREAKOUT_FAMILY_TYPES & NON_BREAKOUT_FAMILY_TYPES)  # 겹침 없음
    assert (BREAKOUT_FAMILY_TYPES | NON_BREAKOUT_FAMILY_TYPES) == CANDIDATE_TYPES  # 완전 분할


# --------------------------------------------------------------------------- #
# Drift guard: shadow(observe)==live(order_loop) 는 같은 순수 함수를 호출해야 P0 동형
# --------------------------------------------------------------------------- #
def test_both_loops_call_shared_evaluate_entry_confirm():
    """order_loop(_evaluate_and_submit_entry)와 observe(_dry_run_entry)가 둘 다 공유
    evaluate_entry_confirm 을 호출해야 shadow==live 판정이 갈리지 않는다. 한쪽이 로직을 포크하면
    (예: 인라인 재구현) 이 가드가 CI 에서 잡는다."""
    import inspect

    from stockbot.app.runtime import observe_loop, order_loop

    obs_src = inspect.getsource(observe_loop._dry_run_entry)
    ord_src = inspect.getsource(order_loop._evaluate_and_submit_entry)
    assert "evaluate_entry_confirm(" in obs_src
    assert "evaluate_entry_confirm(" in ord_src
    # 둘 다 ObserveRuntime 의 params(같은 env 로드)+프로세스-로컬 tracker 를 경유한다(인라인 상수 포크 차단)
    assert "entry_confirm_params" in obs_src and "vi_tracker" in obs_src
    assert "entry_confirm_params" in ord_src and "vi_tracker" in ord_src
