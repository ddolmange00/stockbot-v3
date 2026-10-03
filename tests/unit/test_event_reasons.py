"""STR-19 사유 계약 테스트 — 청산 사유 매핑과 원장 왕복.

대표님 2026-09-15 지시("모든 포지션관리 이벤트는 그 사유가 기록되어야 해 … LLM 이 아니라 코드로")의
집행 가드 중 살아 있는 모듈의 몫을 잠근다(사유 어휘·렌더 모듈 ``shared/contracts/event_reasons.py`` 는
그 유일한 소비자인 구 데스크와 함께 STR-25 에서 삭제됐다).

1. 반전 신호 청산은 UNKNOWN 이 아니다(``map_exit_reason``).
2. **원장 왕복**: ``reason_code``/``reason_facts`` 가 ``TradeFill`` to_dict → from_dict 를 무손실
   왕복하고, 구 원장(필드 부재)은 None/빈 dict 로 정직하게 복원된다.
"""

from __future__ import annotations

from pathlib import Path

from stockbot.learning.exit_attribution.exit_reason_map import map_exit_reason
from stockbot.position.models import PositionState
from stockbot.shared.contracts.trade_journal import (
    ExitReason,
    ExitTier,
    TradeFill,
)

REPO_ROOT = Path(__file__).resolve().parents[2]
POSITION_MANAGER = REPO_ROOT / "stockbot" / "position" / "position_manager.py"

#: ``position_manager`` 가 내지만 **원장 이벤트를 만들지 않는** reason 리터럴.
#: :func:`manage_event_reason` 호출 지점은 전부 ``STOP_MOVED`` emit 앞이고 그 emit 은
#: ``new_stop > prev_stop`` 일 때만 난다 — 아래 사유들은 전부 스톱을 그대로 두고 반환하므로
#: 도달하지 않는다(HOLD 3종 · 재시나리오 3형). 어휘에 코드를 주면 생산자 없는 사유가 생긴다.
NON_EVENT_MANAGE_REASONS = frozenset({
    "hold", "already_exited", "data_unreliable_hold", "pattern_strategy_remap",
})


class TestVocabularyCompleteness:

    def test_reverse_signal_is_no_longer_unknown(self) -> None:
        """구 결함 재현 가드: 역신호 청산이 UNKNOWN 으로 새면 안 된다."""
        classification = map_exit_reason(
            "reverse_signal", 100.0, 100.0, position_state=PositionState.INITIAL_RISK
        )
        assert classification is not None
        assert classification.exit_reason is ExitReason.REVERSE_SIGNAL
        assert classification.exit_tier is ExitTier.FINAL


class TestLedgerRoundTrip:

    def test_legacy_fill_without_reason_is_none(self) -> None:
        legacy = {
            "side": "LONG", "qty": 5, "price_krw": 100.0,
            "ts": "2026-09-01T00:00:00+00:00", "fill_id": "old",
        }
        restored = TradeFill.from_dict(legacy)
        assert restored.reason_code is None
        assert restored.reason_facts == {}
        # 구 payload 는 byte-identical 로 다시 나간다(비-default 키 미각인).
        assert "reason_code" not in restored.to_dict()
        assert "reason_facts" not in restored.to_dict()

    def test_fill_reason_facts_reject_bool_and_non_finite(self) -> None:
        raw = {
            "side": "LONG", "qty": 5, "price_krw": 100.0, "ts": "t", "fill_id": "x",
            "reason_code": "GIVEBACK",
            "reason_facts": {"ok": 1.5, "flag": True, "bad": float("inf"), "nested": {"a": 1}},
        }
        restored = TradeFill.from_dict(raw)
        assert restored.reason_facts == {"ok": 1.5}
