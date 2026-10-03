"""STR-19 — 관리 decider 가 사유와 그 사유의 숫자를 함께 낸다(집행층은 나르기만 한다).

(구 shadow 원장 → 구 데스크 리더·슬롯 배선 구간은 그 경로와 함께 STR-25 에서 삭제됐다.)
"""

from __future__ import annotations

from stockbot.position.models import ManageParams, Position, PositionState
from stockbot.position.position_manager import ManageContext, PositionManager

_RUN_ID = "counterfactual-20260915010000-str19"


class TestDeciderCarriesFacts:
    """숫자는 decider 가 보고, 집행층은 나르기만 한다(같은 공식 두 번 계산 금지)."""

    @staticmethod
    def _position() -> Position:
        return Position(
            run_id=_RUN_ID, symbol="005930", entry_price=10000.0, initial_stop=9000.0,
            per_share_risk=1000.0, qty_initial=10, qty_open=10, current_stop=9000.0,
            high_water_price=10000.0, state=PositionState.INITIAL_RISK,
            strategy_id="S04_swing_breakout",
        )

    def test_stop_hit_carries_the_level_it_fired_on(self) -> None:
        result = PositionManager(ManageParams()).manage(
            self._position(), ManageContext(last_price=8900.0, data_ok=True)
        )
        assert result.reason == "stop_hit"
        assert result.reason_facts["stop"] == 9000.0
        assert result.reason_facts["price"] == 8900.0

    def test_hold_has_no_invented_numbers(self) -> None:
        result = PositionManager(ManageParams()).manage(
            self._position(), ManageContext(last_price=10050.0, data_ok=True)
        )
        assert result.reason == "hold"
        assert result.reason_facts == {}

    def test_reason_facts_round_trip_through_to_dict(self) -> None:
        result = PositionManager(ManageParams()).manage(
            self._position(), ManageContext(last_price=8900.0, data_ok=True)
        )
        assert result.to_dict()["reason_facts"] == dict(result.reason_facts)
