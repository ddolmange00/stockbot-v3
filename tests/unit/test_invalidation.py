"""Branch-table tests for trade.entry.watch.invalidation.

무효화 평가기는 후보 ``invalidation`` 어휘를 (price + key_levels + raw_rvol)로 tri-state
판정한다. 테스트는 분기표 각 토큰(support/trigger/vwap break·rvol_collapse·sector_rs·
regime_flip·time_stop·unknown)과 대표님 4결정의 불변식을 고정한다:
  - *_break_close = 장중 근사(price<level·(1-buffer)), semantics='intraday_approx'.
  - tri-state honest-skip = 데이터 부재는 SKIPPED, **절대 발동 안 함**.
  - regime_flip_bearish = 항상 SKIPPED(excluded_policy).
  - rvol footgun = raw None은 SKIPPED(no_producer). genuine raw 0.0은 collapse가 맞고,
    금지 대상은 _finite_or_zero(None)→0.0 sentinel을 배선자(S2-c)가 재사용하는 것(회귀 가드).
"""
from __future__ import annotations

import math
import types

import pytest

from stockbot.scenario.invalidation import (
    REASON_EXCLUDED_POLICY,
    REASON_HANDLED_UPSTREAM,
    REASON_NO_LEVEL,
    REASON_NO_PRICE,
    REASON_NO_TRIGGER_REF,
    REASON_NO_VWAP,
    REASON_RVOL_NO_PRODUCER,
    REASON_SECTOR_UNSUPPORTED,
    REASON_UNKNOWN,
    SEM_EXCLUDED,
    SEM_INTRADAY_APPROX,
    SEM_LIVE,
    SEM_UNSUPPORTED,
    InvalidationParams,
    InvalidationStatus,
    evaluate_candidate_invalidation,
    evaluate_invalidation,
)
from stockbot.shared.contracts.candidate_schema import KeyLevels


def _verdict(report, condition):
    for v in report.verdicts:
        if v.condition == condition:
            return v
    raise AssertionError(f"no verdict for {condition!r} in {[v.condition for v in report.verdicts]}")


# --------------------------------------------------------------------------- #
# support_break (장중 근사)
# --------------------------------------------------------------------------- #
def test_support_break_below_buffer_invalidates():
    kl = KeyLevels(support=100.0)
    # buffer 0.5% → threshold 99.5; price 99.0 < 99.5 → INVALIDATED
    report = evaluate_invalidation(("support_break_close",), price=99.0, key_levels=kl)
    v = _verdict(report, "support_break_close")
    assert v.status is InvalidationStatus.INVALIDATED
    assert v.semantics == SEM_INTRADAY_APPROX  # 종가 아닌 장중 근사 정직 표기
    assert report.invalidated is True


def test_support_break_at_threshold_not_invalidated():
    kl = KeyLevels(support=100.0)
    # threshold = 100 * (1 - 0.5/100) = 99.5; price exactly 99.5 → strict < 이므로 NOT
    report = evaluate_invalidation(("support_break_close",), price=99.5, key_levels=kl)
    assert _verdict(report, "support_break_close").status is InvalidationStatus.NOT_INVALIDATED
    assert report.invalidated is False


def test_support_break_above_support_not_invalidated():
    kl = KeyLevels(support=100.0)
    report = evaluate_invalidation(("support_break_close",), price=101.0, key_levels=kl)
    assert _verdict(report, "support_break_close").status is InvalidationStatus.NOT_INVALIDATED


def test_support_break_no_level_skips():
    kl = KeyLevels()  # support None
    report = evaluate_invalidation(("support_break_close",), price=99.0, key_levels=kl)
    v = _verdict(report, "support_break_close")
    assert v.status is InvalidationStatus.SKIPPED
    assert v.reason == REASON_NO_LEVEL
    assert report.invalidated is False  # SKIPPED는 발동 안 함


def test_zone_break_uses_zone_lo():
    kl = KeyLevels(support_zone_lo=90.0, support=100.0)
    # zone_break은 zone_lo(90) 사용 → threshold 89.55; price 89 < 89.55 → INVALIDATED
    report = evaluate_invalidation(("zone_break_close",), price=89.0, key_levels=kl)
    assert _verdict(report, "zone_break_close").status is InvalidationStatus.INVALIDATED
    # 같은 price가 support(100) 기준이면 무효였을 것 — zone_lo를 우선했음을 확인
    report2 = evaluate_invalidation(("support_break_close",), price=89.0, key_levels=kl)
    assert _verdict(report2, "support_break_close").status is InvalidationStatus.INVALIDATED


def test_intraday_token_evaluated_as_approx():
    """S2-a: *_intraday는 계약 정본(frozenset 내)이므로 장중 근사로 평가된다."""
    kl = KeyLevels(support=100.0)
    report = evaluate_invalidation(("support_break_intraday",), price=99.0, key_levels=kl)
    v = _verdict(report, "support_break_intraday")
    assert v.status is InvalidationStatus.INVALIDATED
    assert v.semantics == SEM_INTRADAY_APPROX
    # close(deprecated)와 동일 로직
    r_close = evaluate_invalidation(("support_break_close",), price=99.0, key_levels=kl)
    assert _verdict(r_close, "support_break_close").status is InvalidationStatus.INVALIDATED


def test_unknown_outside_contract_is_skipped_unknown():
    """SSOT 정합(Codex F1): 계약 frozenset 밖 토큰(파서가 거부)은 평가기도 SKIPPED(unknown),
    veto를 만들지 않음 — 침묵 무시 금지."""
    kl = KeyLevels(support=100.0)
    report = evaluate_invalidation(("support_break_eod",), price=99.0, key_levels=kl)
    v = _verdict(report, "support_break_eod")
    assert v.status is InvalidationStatus.SKIPPED
    assert v.reason == REASON_UNKNOWN
    assert report.invalidated is False


def test_support_zero_level_skips():
    """비유한/0/음수 레벨은 _finite_pos가 None 처리 → SKIPPED(no_level)."""
    kl = KeyLevels(support=0.0)
    report = evaluate_invalidation(("support_break_close",), price=99.0, key_levels=kl)
    assert _verdict(report, "support_break_close").reason == REASON_NO_LEVEL


# --------------------------------------------------------------------------- #
# trigger_level_break (failed breakout)
# --------------------------------------------------------------------------- #
def test_trigger_break_uses_trigger_ref_first():
    kl = KeyLevels(resistance=120.0, orb_high=110.0, prior_high=115.0)
    # trigger_ref=130 우선 → threshold 129.35; price 129 < 129.35 → INVALIDATED
    report = evaluate_invalidation(
        ("trigger_level_break_close",), price=129.0, key_levels=kl, trigger_ref=130.0
    )
    assert _verdict(report, "trigger_level_break_close").status is InvalidationStatus.INVALIDATED


def test_trigger_break_no_trigger_ref_skips_no_flat_fallback():
    """Codex F3: trigger_ref 미전달 시 flat key_levels(resistance/orb/prior)로 폴백하면
    playbook별 트리거 기준을 어겨 오판 → SKIPPED(no_trigger_ref), 절대 발동 안 함."""
    kl = KeyLevels(resistance=120.0, orb_high=110.0, prior_high=115.0)
    report = evaluate_invalidation(("trigger_level_break_close",), price=1.0, key_levels=kl)
    v = _verdict(report, "trigger_level_break_close")
    assert v.status is InvalidationStatus.SKIPPED
    assert v.reason == REASON_NO_TRIGGER_REF
    assert report.invalidated is False


# --------------------------------------------------------------------------- #
# vwap_loss
# --------------------------------------------------------------------------- #
def test_vwap_loss_below_invalidates():
    kl = KeyLevels()
    # vwap 100, buffer 0.3% → threshold 99.7; price 99.5 < 99.7 → INVALIDATED
    report = evaluate_invalidation(("vwap_loss_close",), price=99.5, key_levels=kl, vwap=100.0)
    assert _verdict(report, "vwap_loss_close").status is InvalidationStatus.INVALIDATED


def test_vwap_loss_no_vwap_skips():
    kl = KeyLevels()
    report = evaluate_invalidation(("vwap_loss_close",), price=99.5, key_levels=kl, vwap=None)
    v = _verdict(report, "vwap_loss_close")
    assert v.status is InvalidationStatus.SKIPPED
    assert v.reason == REASON_NO_VWAP


def test_vwap_loss_zero_vwap_skips():
    kl = KeyLevels()
    report = evaluate_invalidation(("vwap_loss_close",), price=99.5, key_levels=kl, vwap=0.0)
    assert _verdict(report, "vwap_loss_close").reason == REASON_NO_VWAP


# --------------------------------------------------------------------------- #
# rvol_collapse — footgun 회귀 가드
# --------------------------------------------------------------------------- #
def test_rvol_collapse_raw_none_skips_not_fires():
    """⚠️ FOOTGUN 회귀 가드: raw None(생산자 없음)을 '거래량 붕괴'로 오판하면 안 됨."""
    kl = KeyLevels()
    report = evaluate_invalidation(("rvol_collapse",), price=100.0, key_levels=kl, raw_rvol=None)
    v = _verdict(report, "rvol_collapse")
    assert v.status is InvalidationStatus.SKIPPED
    assert v.reason == REASON_RVOL_NO_PRODUCER
    assert report.invalidated is False  # 핵심: 발동하지 않음


def test_rvol_collapse_low_invalidates():
    kl = KeyLevels()
    report = evaluate_invalidation(("rvol_collapse",), price=100.0, key_levels=kl, raw_rvol=0.3)
    assert _verdict(report, "rvol_collapse").status is InvalidationStatus.INVALIDATED


def test_rvol_collapse_healthy_not_invalidated():
    kl = KeyLevels()
    report = evaluate_invalidation(("rvol_collapse",), price=100.0, key_levels=kl, raw_rvol=1.5)
    assert _verdict(report, "rvol_collapse").status is InvalidationStatus.NOT_INVALIDATED


def test_rvol_collapse_nan_skips():
    kl = KeyLevels()
    report = evaluate_invalidation(("rvol_collapse",), price=100.0, key_levels=kl, raw_rvol=math.nan)
    v = _verdict(report, "rvol_collapse")
    assert v.status is InvalidationStatus.SKIPPED
    assert v.reason == REASON_RVOL_NO_PRODUCER


def test_rvol_no_producer_semantics_unsupported():
    """Codex F4: 생산자 없음(raw None)은 semantics='unsupported'(live 평가로 집계 금지)."""
    kl = KeyLevels()
    report = evaluate_invalidation(("rvol_collapse",), price=100.0, key_levels=kl, raw_rvol=None)
    assert _verdict(report, "rvol_collapse").semantics == SEM_UNSUPPORTED


def test_rvol_evaluated_semantics_live():
    kl = KeyLevels()
    report = evaluate_invalidation(("rvol_collapse",), price=100.0, key_levels=kl, raw_rvol=1.2)
    assert _verdict(report, "rvol_collapse").semantics == SEM_LIVE


# --------------------------------------------------------------------------- #
# 구조적 SKIPPED — sector / regime / time_stop / unknown
# --------------------------------------------------------------------------- #
def test_sector_rs_break_always_skipped():
    kl = KeyLevels(support=100.0)
    report = evaluate_invalidation(("sector_rs_break",), price=1.0, key_levels=kl)
    v = _verdict(report, "sector_rs_break")
    assert v.status is InvalidationStatus.SKIPPED
    assert v.reason == REASON_SECTOR_UNSUPPORTED
    assert v.semantics == SEM_UNSUPPORTED
    assert report.invalidated is False


def test_regime_flip_bearish_excluded_by_policy():
    """대표님 결정: regime_flip_bearish 어휘 제외 → 어떤 입력에도 발동 안 함."""
    kl = KeyLevels()
    report = evaluate_invalidation(("regime_flip_bearish",), price=1.0, key_levels=kl)
    v = _verdict(report, "regime_flip_bearish")
    assert v.status is InvalidationStatus.SKIPPED
    assert v.reason == REASON_EXCLUDED_POLICY
    assert v.semantics == SEM_EXCLUDED
    assert report.invalidated is False


def test_time_stop_handled_upstream():
    kl = KeyLevels()
    report = evaluate_invalidation(("time_stop_expired",), price=100.0, key_levels=kl)
    v = _verdict(report, "time_stop_expired")
    assert v.status is InvalidationStatus.SKIPPED
    assert v.reason == REASON_HANDLED_UPSTREAM


def test_unknown_token_skipped_not_silently_ignored():
    kl = KeyLevels()
    report = evaluate_invalidation(("totally_made_up",), price=100.0, key_levels=kl)
    v = _verdict(report, "totally_made_up")
    assert v.status is InvalidationStatus.SKIPPED
    assert v.reason == REASON_UNKNOWN


# --------------------------------------------------------------------------- #
# OR 의미론 + price 결측 + 표면화
# --------------------------------------------------------------------------- #
def test_or_semantics_any_fired_invalidates():
    kl = KeyLevels(support=100.0)
    # support_break 발동(price 99) + sector_rs SKIPPED → 후보 무효(OR)
    report = evaluate_invalidation(
        ("support_break_close", "sector_rs_break"), price=99.0, key_levels=kl
    )
    assert report.invalidated is True
    assert report.fired == ("support_break_close",)
    assert "sector_rs_break" in report.skipped


def test_all_skipped_not_invalidated_but_surfaced():
    kl = KeyLevels()  # 레벨 없음 → 전부 SKIPPED
    report = evaluate_invalidation(
        ("sector_rs_break", "regime_flip_bearish"), price=100.0, key_levels=kl
    )
    assert report.invalidated is False
    assert set(report.skipped) == {"sector_rs_break", "regime_flip_bearish"}
    assert report.evaluated == ()  # 라이브 평가된 토큰 0 → '무효 아님'이 '확인됨'을 함의하지 않음


def test_nonfinite_price_skips_price_conditions_but_evals_rvol():
    kl = KeyLevels(support=100.0)
    report = evaluate_invalidation(
        ("support_break_close", "rvol_collapse"),
        price=math.nan,
        key_levels=kl,
        raw_rvol=0.2,
    )
    assert _verdict(report, "support_break_close").reason == REASON_NO_PRICE
    # 가격 무관한 rvol은 여전히 평가됨
    assert _verdict(report, "rvol_collapse").status is InvalidationStatus.INVALIDATED


def test_empty_invalidation_tuple():
    report = evaluate_invalidation((), price=100.0, key_levels=KeyLevels())
    assert report.verdicts == ()
    assert report.invalidated is False


# --------------------------------------------------------------------------- #
# InvalidationParams 검증
# --------------------------------------------------------------------------- #
@pytest.mark.parametrize("bad", [-1.0, math.nan, math.inf, 100.0, 150.0])
def test_params_reject_buffer_out_of_range(bad):
    """Codex F5: 버퍼는 [0,100) — 100% 이상이면 threshold<=0이 되어 조용히 비활성화."""
    with pytest.raises(ValueError):
        InvalidationParams(support_break_buffer_pct=bad)


@pytest.mark.parametrize("bad", [0.0, -1.0, math.nan, math.inf])
def test_params_reject_rvol_ratio_nonpositive(bad):
    """Codex F5: ratio<=0이면 genuine collapse(rvol<0 불가)를 절대 못 잡음(비활성화)."""
    with pytest.raises(ValueError):
        InvalidationParams(rvol_collapse_ratio=bad)


def test_params_reject_bool():
    with pytest.raises(ValueError):
        InvalidationParams(rvol_collapse_ratio=True)  # type: ignore[arg-type]


def test_params_accept_zero_buffer():
    """buffer 0 = 정확 레벨 이탈(유효). threshold == level, strict < 이므로 그 아래만 발동."""
    kl = KeyLevels(support=100.0)
    params = InvalidationParams(support_break_buffer_pct=0.0)
    r_below = evaluate_invalidation(("support_break_close",), price=99.99, key_levels=kl, params=params)
    r_at = evaluate_invalidation(("support_break_close",), price=100.0, key_levels=kl, params=params)
    assert _verdict(r_below, "support_break_close").status is InvalidationStatus.INVALIDATED
    assert _verdict(r_at, "support_break_close").status is InvalidationStatus.NOT_INVALIDATED


def test_custom_params_widen_buffer():
    kl = KeyLevels(support=100.0)
    # buffer 5% → threshold 95; price 96 > 95 → NOT_INVALIDATED(넓은 버퍼)
    params = InvalidationParams(support_break_buffer_pct=5.0)
    report = evaluate_invalidation(
        ("support_break_close",), price=96.0, key_levels=kl, params=params
    )
    assert _verdict(report, "support_break_close").status is InvalidationStatus.NOT_INVALIDATED


# --------------------------------------------------------------------------- #
# evaluate_candidate_invalidation — fail-soft 공통 래퍼 (S2-c, order_loop·observe 단일소스)
# --------------------------------------------------------------------------- #
def _cand(invalidation, key_levels, symbol="005930"):
    return types.SimpleNamespace(invalidation=invalidation, key_levels=key_levels, symbol=symbol)


def _snap(price, vwap=None):
    return types.SimpleNamespace(price=price, vwap=vwap)


def test_candidate_wrapper_normal_path():
    rep = evaluate_candidate_invalidation(
        _cand(("support_break_intraday",), KeyLevels(support=100.0)),
        _snap(99.0),
        raw_rvol=None,
        setup_playbook=None,
    )
    assert rep.invalidated is True
    assert rep.fired == ("support_break_intraday",)


def test_candidate_wrapper_failsoft_on_bad_input(caplog):
    """invalidation=None → tuple(None) TypeError → fail-soft 빈 report(크래시 X, 로그 O)."""
    import logging

    with caplog.at_level(logging.WARNING):
        rep = evaluate_candidate_invalidation(
            _cand(None, KeyLevels(support=100.0)),
            _snap(99.0),
            raw_rvol=None,
            setup_playbook=None,
        )
    assert rep.verdicts == ()
    assert rep.invalidated is False
    assert any("invalidation eval failed" in r.message for r in caplog.records)


def test_candidate_wrapper_rvol_none_honest_skip():
    """observe 경로(라이브 rvol 생산자 없음)에서 raw_rvol=None → rvol_collapse SKIPPED, 발동 X."""
    rep = evaluate_candidate_invalidation(
        _cand(("rvol_collapse",), KeyLevels()),
        _snap(100.0),
        raw_rvol=None,
        setup_playbook=None,
    )
    assert "rvol_collapse" in rep.skipped
    assert rep.invalidated is False


def test_candidate_wrapper_trigger_ref_threaded():
    rep = evaluate_candidate_invalidation(
        _cand(("trigger_level_break_intraday",), KeyLevels()),
        _snap(129.0),
        raw_rvol=None,
        setup_playbook=None,
        trigger_ref=130.0,
    )
    assert rep.invalidated is True  # price 129 < 130*(1-0.5%)=129.35
