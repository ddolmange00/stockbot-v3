"""S0D Phase 3 조기 슬라이스 — M-3 giveback 청산 + M-7 time-stop 배선 테스트.

R = per_share_risk = entry - initial_stop. Fixture: entry 100.0 / initial_stop 90.0 -> R = 10.
TP1 (+1R) = 110, TP2 (+2R) = 120. giveback arm 1.0R(MFE 필요), frac 0.4. time_stop stall_bars 5 / min_mfe 0.5.

검증 축:
  - giveback: arm 전/후·발동/미발동·분모 가드(high_water<=entry)·비유한 HOLD·상태 무관.
  - precedence: 보호스톱·TP·trail·arm-breakeven 이 giveback/time-stop 을 선점.
  - time-stop: bars_held 미배선(None)=HOLD·발동/미발동(stall_bars 경계)·MFE 게이트·다른 액션 선점.
  - env fail-loud: giveback/time-stop 파라미터 검증.
  - 기존 manage 분기 무회귀(HOLD/TP1/stop 이 새 필드로 안 깨짐).
"""
from __future__ import annotations

import pytest

from stockbot.learning.exit_attribution.exit_reason_map import map_exit_reason
from stockbot.position.models import (
    ManageParams,
)
from stockbot.shared.contracts.trade_journal import ExitReason, ExitTier

# --------------------------------------------------------------------------- #
# M-3 giveback
# --------------------------------------------------------------------------- #















def test_giveback_map_exit_reason():
    cls = map_exit_reason("giveback", 90.0, 90.0)
    assert cls is not None
    assert cls.exit_reason is ExitReason.GIVEBACK_EXIT
    assert cls.exit_tier is ExitTier.FINAL




# --------------------------------------------------------------------------- #
# M-7 time-stop
# --------------------------------------------------------------------------- #















def test_time_stop_map_exit_reason():
    cls = map_exit_reason("time_stop", 90.0, 90.0)
    assert cls is not None
    assert cls.exit_reason is ExitReason.TIME_STOP
    assert cls.exit_tier is ExitTier.FINAL




# --------------------------------------------------------------------------- #
# env fail-loud (ManageParams.__post_init__)
# --------------------------------------------------------------------------- #

@pytest.mark.parametrize("bad", [0.0, -1.0, float("nan"), float("inf")])
def test_giveback_arm_r_fail_loud(bad):
    with pytest.raises(ValueError, match="giveback_arm_r"):
        ManageParams(giveback_arm_r=bad)


@pytest.mark.parametrize("bad", [0.0, 1.0, -0.1, 1.5, float("nan")])
def test_giveback_frac_fail_loud(bad):
    with pytest.raises(ValueError, match="giveback_frac"):
        ManageParams(giveback_frac=bad)


@pytest.mark.parametrize("bad", [0, -1, True])
def test_time_stop_stall_bars_fail_loud(bad):
    with pytest.raises(ValueError, match="time_stop_stall_bars"):
        ManageParams(time_stop_stall_bars=bad)


@pytest.mark.parametrize("bad", [0.0, -0.5, float("nan"), float("inf")])
def test_time_stop_min_mfe_r_fail_loud(bad):
    with pytest.raises(ValueError, match="time_stop_min_mfe_r"):
        ManageParams(time_stop_min_mfe_r=bad)


def test_defaults_pass_and_match_priors():
    p = ManageParams()
    assert p.giveback_arm_r == 1.0
    assert p.giveback_frac == 0.4
    assert p.time_stop_stall_bars == 5
    assert p.time_stop_min_mfe_r == 0.5


# --------------------------------------------------------------------------- #
# regression — 기존 manage 분기 무회귀 (새 필드가 안 깨뜨림)
# --------------------------------------------------------------------------- #







