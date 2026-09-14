"""외국계 회원사 순매수 추세 — frgnmem-pchs-trend 순수 신호 (V2 _foreign_accompany 포팅)."""
from __future__ import annotations

import pytest

from stockbot.strategies.signals.flow_signals.foreign_member_trend import (
    ForeignMemberSample,
    ForeignMemberTrendParams,
    compute_foreign_member_trend,
)


def _s(icdc: float, cum: float | None = None, t: str = "090000") -> ForeignMemberSample:
    return ForeignMemberSample(time=t, foreign_net_icdc=icdc, cumulative_net_qty=cum)


def test_accumulating_when_recent_icdc_positive_and_cumulative_positive():
    samples = [_s(100, 500), _s(80, 400), _s(60, 300), _s(40, 200), _s(20, 100)]
    sig = compute_foreign_member_trend(samples)
    assert sig is not None
    assert sig.icdc_sum == pytest.approx(300.0)
    assert sig.predominance == 1.0
    assert sig.accumulating is True
    assert sig.distributing is False


def test_distributing_when_recent_icdc_negative_and_cumulative_negative():
    samples = [_s(-100, -500), _s(-80, -400), _s(-60, -300), _s(-40, -200)]
    sig = compute_foreign_member_trend(samples)
    assert sig is not None
    assert sig.distributing is True
    assert sig.accumulating is False


def test_none_when_too_few_samples():
    assert compute_foreign_member_trend([_s(100, 500), _s(80, 400)]) is None  # 2 < min_samples 3
    assert compute_foreign_member_trend([]) is None
    assert compute_foreign_member_trend(None) is None


def test_no_tag_when_sign_not_predominant():
    # 2 pos, 2 neg, 1 zero -> predominance max(2,2)/5 = 0.4 < 0.6 -> neither tag.
    samples = [_s(100, 50), _s(-90, 50), _s(80, 50), _s(-70, 50), _s(0, 50)]
    sig = compute_foreign_member_trend(samples)
    assert sig is not None
    assert sig.accumulating is False and sig.distributing is False


def test_cumulative_direction_mismatch_blocks_accumulation():
    # recent icdc all positive but the day's cumulative is NEGATIVE -> not accumulating
    # (자기모순 회피: 증감 추세와 당일 누적 방향 불일치).
    samples = [_s(100, -999), _s(80, -999), _s(60, -999)]
    sig = compute_foreign_member_trend(samples)
    assert sig is not None
    assert sig.accumulating is False and sig.distributing is False


def test_cumulative_none_does_not_block():
    # cumulative missing (None) -> direction agreement not required; icdc trend alone qualifies.
    samples = [_s(100, None), _s(80, None), _s(60, None)]
    sig = compute_foreign_member_trend(samples)
    assert sig is not None
    assert sig.accumulating is True


def test_recent_n_window_limits_samples():
    # recent_n=3 -> only the 3 newest count; older opposite-sign samples ignored.
    samples = [_s(100, 300), _s(80, 300), _s(60, 300), _s(-500, 300), _s(-500, 300)]
    sig = compute_foreign_member_trend(
        samples, ForeignMemberTrendParams(recent_n=3, min_samples=3)
    )
    assert sig is not None
    assert sig.n_samples == 3
    assert sig.icdc_sum == pytest.approx(240.0)
    assert sig.accumulating is True


def test_nonfinite_icdc_treated_as_zero():
    # a NaN delta must not silently flip the sum; it's treated as 0 (conservative).
    samples = [_s(float("nan"), 300), _s(80, 300), _s(60, 300)]
    sig = compute_foreign_member_trend(samples)
    assert sig is not None
    assert sig.icdc_sum == pytest.approx(140.0)


def test_params_validation():
    with pytest.raises(ValueError):
        ForeignMemberTrendParams(recent_n=0)
    with pytest.raises(ValueError):
        ForeignMemberTrendParams(recent_n=3, min_samples=5)
    with pytest.raises(ValueError):
        ForeignMemberTrendParams(min_predominance=0.4)
