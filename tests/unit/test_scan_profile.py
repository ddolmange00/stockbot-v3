"""ScanProfile 실행 정책 + capability 게이팅 테스트 (SCAN-2).

정책 테이블 정합·legacy 라벨 매핑·capability fail-loud(미배선 데이터 profile 거부)·
시각→active 정책 위임을 검증. 전부 순수(외부의존 0).
"""
from __future__ import annotations

from datetime import datetime
from zoneinfo import ZoneInfo

import pytest

from stockbot.markets.kr.calendar.market_session import ScanProfile
from stockbot.markets.kr.scan_profile import (
    CAP_DAILY_BARS,
    CAP_DAILY_HISTORY,
    CAP_MINUTE_BARS,
    ScanProfileUnavailable,
    ensure_runnable,
    policy_for,
    resolve_active_policy,
)

_KST = ZoneInfo("Asia/Seoul")
_KRX_DAILY = frozenset({CAP_DAILY_BARS, CAP_DAILY_HISTORY})  # KrxBarProvider가 advertise


def _kst(y, m, d, hh, mm=0) -> datetime:
    return datetime(y, m, d, hh, mm, tzinfo=_KST)


# --------------------------------------------------------------------------- #
# 정책 테이블 정합
# --------------------------------------------------------------------------- #

def test_every_profile_has_a_policy():
    for p in ScanProfile:
        pol = policy_for(p)
        assert pol.profile is p


def test_legacy_scan_mode_mapping():
    # candidate.v1 SCAN_MODES = {PREMARKET, INTRADAY, CLOSE}로 접힘.
    assert policy_for(ScanProfile.PREMARKET_DAILY).legacy_scan_mode == "PREMARKET"
    assert policy_for(ScanProfile.NXT_PRE).legacy_scan_mode == "PREMARKET"
    assert policy_for(ScanProfile.INTRADAY_HOT).legacy_scan_mode == "INTRADAY"
    assert policy_for(ScanProfile.CLOSE_REVIEW).legacy_scan_mode == "CLOSE"
    assert policy_for(ScanProfile.NXT_AFTER).legacy_scan_mode == "CLOSE"
    assert policy_for(ScanProfile.OFF).legacy_scan_mode == ""


def test_close_review_expiry_longer_than_premarket():
    # CLOSE_REVIEW는 애프터마켓 리뷰 윈도우(20:00 KST)까지 커버 → premarket(16:00)보다 길다.
    assert (
        policy_for(ScanProfile.CLOSE_REVIEW).expires_hours_from_open
        > policy_for(ScanProfile.PREMARKET_DAILY).expires_hours_from_open
    )


# --------------------------------------------------------------------------- #
# capability 게이팅
# --------------------------------------------------------------------------- #

def test_daily_profiles_runnable_with_krx_capabilities():
    ensure_runnable(policy_for(ScanProfile.PREMARKET_DAILY), _KRX_DAILY)  # no raise
    ensure_runnable(policy_for(ScanProfile.CLOSE_REVIEW), _KRX_DAILY)     # no raise


def test_intraday_hot_fails_loud_without_minute_bars():
    with pytest.raises(ScanProfileUnavailable) as exc:
        ensure_runnable(policy_for(ScanProfile.INTRADAY_HOT), _KRX_DAILY)
    assert "minute_bars" in str(exc.value)


def test_nxt_profiles_gated_by_runnable_false_not_capability():
    # SCAN-2 foundation: NXT는 capability 미충족이 아니라 signal funnel 미배선(runnable=False)으로
    # 막힌다. 데이터(daily+minute, UN 통합) 능력이 충분히 있어도 거부 — 막는 것은 데이터가 아니라
    # 펀넬이기 때문. fail-loud 메시지에 사유(slice B)가 드러나야 한다(원칙 B).
    full_caps = _KRX_DAILY | frozenset({CAP_MINUTE_BARS})
    for p in (ScanProfile.NXT_PRE, ScanProfile.NXT_AFTER):
        pol = policy_for(p)
        assert pol.runnable is False
        assert pol.not_runnable_reason and "slice B" in pol.not_runnable_reason
        with pytest.raises(ScanProfileUnavailable) as exc:
            ensure_runnable(pol, full_caps)
        # 사유가 메시지로 노출(generic "no live scan" 아님)
        assert "slice B" in str(exc.value)


def test_nxt_capability_requirements_are_honest_data_needs():
    # capability 어휘는 데이터 능력만 — NXT의 요구도 daily+minute(UN 통합 분봉). 허위 nxt_quote
    # 토큰은 제거됨(SCAN-5 probe로 quote 가용 확정).
    for p in (ScanProfile.NXT_PRE, ScanProfile.NXT_AFTER):
        req = policy_for(p).required_capabilities
        assert req == frozenset({CAP_DAILY_BARS, CAP_MINUTE_BARS})


def test_off_and_nxt_have_distinct_not_runnable_reasons():
    # OFF=세션밖, NXT=펀넬 미배선 — 두 runnable=False 사유가 구별돼야 fail-loud가 정확하다.
    off_reason = policy_for(ScanProfile.OFF).not_runnable_reason
    nxt_reason = policy_for(ScanProfile.NXT_AFTER).not_runnable_reason
    assert off_reason and "closed" in off_reason
    assert nxt_reason and off_reason != nxt_reason


def test_off_profile_not_runnable():
    with pytest.raises(ScanProfileUnavailable) as exc:
        ensure_runnable(policy_for(ScanProfile.OFF), _KRX_DAILY)
    assert "closed" in str(exc.value)


def test_intraday_hot_fails_loud_with_only_minute_bars():
    # SCAN-6 슬라이스4: INTRADAY_HOT은 일봉 universe/scout(daily_bars)에 더해 분봉(minute_bars)
    # 둘 다 필요 — 분봉만으론 부족(daily 누락 fail-loud).
    with pytest.raises(ScanProfileUnavailable) as exc:
        ensure_runnable(policy_for(ScanProfile.INTRADAY_HOT), frozenset({"minute_bars"}))
    assert "daily_bars" in str(exc.value)


def test_intraday_runnable_with_daily_and_minute_bars():
    # KRX(daily_bars/daily_history) + KIS 분봉(minute_bars) 합집합이면 통과(게이트=능력 기반).
    caps = _KRX_DAILY | frozenset({"minute_bars"})
    ensure_runnable(policy_for(ScanProfile.INTRADAY_HOT), caps)  # no raise


# --------------------------------------------------------------------------- #
# 시각 → active 정책 (resolve_scan_profile 위임)
# --------------------------------------------------------------------------- #

def test_resolve_active_policy_premarket_window():
    # 08:50-09:00 PRE_OPEN → PREMARKET_DAILY
    pol = resolve_active_policy(_kst(2026, 6, 5, 8, 55), is_trading_day=True)
    assert pol.profile is ScanProfile.PREMARKET_DAILY


def test_resolve_active_policy_continuous_is_intraday():
    pol = resolve_active_policy(_kst(2026, 6, 5, 11, 0), is_trading_day=True)
    assert pol.profile is ScanProfile.INTRADAY_HOT


def test_resolve_active_policy_post_close_is_close_review():
    pol = resolve_active_policy(_kst(2026, 6, 5, 15, 35), is_trading_day=True)
    assert pol.profile is ScanProfile.CLOSE_REVIEW


def test_resolve_active_policy_non_trading_day_is_off():
    pol = resolve_active_policy(_kst(2026, 6, 5, 11, 0), is_trading_day=False)
    assert pol.profile is ScanProfile.OFF
    assert pol.runnable is False


# --------------------------------------------------------------------------- #
# SCAN-6 슬라이스4 후속: /scan 라이브 refresh용 runnable profile 매핑
# --------------------------------------------------------------------------- #

def test_resolve_runnable_scan_profile_maps_legacy_modes():
    from stockbot.app.scan.scan_runner import resolve_runnable_scan_profile

    assert resolve_runnable_scan_profile("PREMARKET") is ScanProfile.PREMARKET_DAILY
    assert resolve_runnable_scan_profile("CLOSE") is ScanProfile.CLOSE_REVIEW
    # SCAN-6 슬라이스4가 INTRADAY_HOT을 runnable로 만듦 → INTRADAY는 진짜 장중 hot 스캔으로 라우팅
    # (더 이상 CLOSE_REVIEW로 degrade 안 함; KRX 일봉 + KIS UN 분봉).
    assert resolve_runnable_scan_profile("INTRADAY") is ScanProfile.INTRADAY_HOT
