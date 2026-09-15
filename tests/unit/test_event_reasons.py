"""STR-19 사유 어휘 계약 테스트 — 어휘 전수 ↔ 실 생산 지점 대조 · 렌더 순수성 · 원장 왕복.

대표님 2026-09-15 지시("모든 포지션관리 이벤트는 그 사유가 기록되어야 해 … LLM 이 아니라 코드로")의
집행 가드다. 세 가지를 잠근다.

1. **발명 금지**: 어휘의 모든 코드에 계열·마커·한국어 템플릿·생산 지점이 있고, 청산 taxonomy
   (``ExitReason``)의 모든 값이 사유 코드로 매핑된다(청산인데 사유가 없는 경로 0).
2. **날조 금지**: 사실이 없는 자리표시자는 ``—`` 로 남는다. 0·빈칸으로 강등하지 않는다.
3. **원장 왕복**: ``reason_code``/``reason_facts`` 가 ``TradeFill``·``ClosedOutcome`` to_dict →
   from_dict 를 무손실 왕복하고, 구 원장(필드 부재)은 None/빈 dict 로 정직하게 복원된다.
"""

from __future__ import annotations

import re
from pathlib import Path

import pytest

from stockbot.learning.exit_attribution.exit_reason_map import map_exit_reason
from stockbot.position.models import PositionState
from stockbot.shared.contracts.event_reasons import (
    MISSING_FACT,
    REASON_SPECS,
    ChartMarker,
    EventReason,
    ReasonCategory,
    clean_facts,
    describe_reason,
    exit_event_reason,
    manage_event_reason,
    reason_stamp,
    render_reason,
)
from stockbot.shared.contracts.trade_journal import (
    ClosedOutcome,
    ExitReason,
    ExitTier,
    TradeFill,
    TradeSide,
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


def _producer_parts(producer: str) -> tuple[Path, list[str]]:
    """생산 지점 문자열 → (파일 경로, 그 파일에서 찾을 식별자 후보)."""
    match = re.match(r"^([\w/]+\.py)(.*)$", producer)
    assert match, f"생산 지점이 파일 경로로 시작하지 않는다: {producer!r}"
    refs = [tok for tok in re.findall(r"[A-Za-z_][A-Za-z0-9_]*", match.group(2)) if len(tok) >= 4]
    return REPO_ROOT / match.group(1), refs


class TestVocabularyCompleteness:
    def test_every_code_has_a_full_spec(self) -> None:
        """코드 하나도 계약(계열·마커·템플릿·생산 지점) 없이 존재하지 않는다."""
        assert set(REASON_SPECS) == set(EventReason)
        for code, spec in REASON_SPECS.items():
            assert spec.code is code
            assert isinstance(spec.category, ReasonCategory)
            assert isinstance(spec.marker, ChartMarker)
            assert spec.template.strip(), f"{code} 템플릿 비어 있음"
            assert "stockbot/" in spec.producer, f"{code} 생산 지점 미기재"

    def test_every_producer_path_exists_and_names_real_code(self) -> None:
        """생산 지점이 **실재하는 파일**이고 그 파일에 지목한 심볼이 있다(문자열 주석이 아니다).

        구 검증은 ``"stockbot/" in producer`` 뿐이라 파일이 삭제·개명돼도 통과했다 — 실제로
        ``consider_anticipatory_exit``(존재하지 않는 함수)가 이 축을 통과해 있었다.
        """
        stale: list[str] = []
        for code, spec in REASON_SPECS.items():
            path, refs = _producer_parts(spec.producer)
            if not path.is_file():
                stale.append(f"{code}: 파일 없음 {path}")
                continue
            source = path.read_text(encoding="utf-8")
            if refs and not any(ref in source for ref in refs):
                stale.append(f"{code}: {path.name} 에 {refs} 없음")
        assert not stale, stale

    def test_every_exit_reason_maps_to_a_code(self) -> None:
        """청산 taxonomy 전수가 사유 코드를 가진다 — "청산했는데 사유 없음" 경로 0."""
        for reason in ExitReason:
            assert exit_event_reason(reason, ExitTier.FINAL) is not None, reason

    def test_take_profit_splits_by_tier(self) -> None:
        assert exit_event_reason(ExitReason.TAKE_PROFIT, ExitTier.TP1) is (
            EventReason.TAKE_PROFIT_TP1
        )
        assert exit_event_reason(ExitReason.TAKE_PROFIT, ExitTier.TP2) is (
            EventReason.TAKE_PROFIT_TP2
        )
        assert exit_event_reason(ExitReason.TAKE_PROFIT, ExitTier.FINAL) is (
            EventReason.TAKE_PROFIT_TARGET
        )

    def test_manage_reason_strings_in_source_are_all_mapped(self) -> None:
        """``position_manager`` 가 실제로 내는 reason 문자열 전수 ↔ 어휘 대조(grep 기반).

        코드가 새 reason 을 내면 이 테스트가 먼저 깨진다 — 사유 없는 이벤트가 원장에 들어가기
        전에 어휘를 갱신하게 만드는 것이 목적이다. 청산 사유는 ``map_exit_reason`` →
        ``exit_event_reason`` 축이라 여기서는 "청산으로 분류되는가"만 본다.
        """
        source = POSITION_MANAGER.read_text(encoding="utf-8")
        literals = set(re.findall(r'reason="([a-z0-9_]+)"', source))
        assert literals, "position_manager 에서 reason 리터럴을 못 찾았다(grep 가정 깨짐)"
        assert literals >= NON_EVENT_MANAGE_REASONS, "무이벤트 사유 목록이 실코드와 어긋났다"
        unmapped: list[str] = []
        for literal in sorted(literals - NON_EVENT_MANAGE_REASONS):
            if manage_event_reason(literal) is not None:
                continue
            classification = map_exit_reason(literal, 100.0, 100.0)
            if classification is not None and exit_event_reason(
                classification.exit_reason, classification.exit_tier
            ) is not None:
                continue
            unmapped.append(literal)
        assert not unmapped, f"사유 어휘에 없는 manage reason: {unmapped}"

    def test_reverse_signal_is_no_longer_unknown(self) -> None:
        """구 결함 재현 가드: 역신호 청산이 UNKNOWN 으로 새면 안 된다."""
        classification = map_exit_reason(
            "reverse_signal", 100.0, 100.0, position_state=PositionState.INITIAL_RISK
        )
        assert classification is not None
        assert classification.exit_reason is ExitReason.REVERSE_SIGNAL
        assert classification.exit_tier is ExitTier.FINAL

    def test_non_event_reasons_get_no_code(self) -> None:
        """무체결·무스톱이동 사유에는 코드를 주지 않는다(생산자 없는 어휘 금지).

        재시나리오(``*_target_raise``·``*_structure_raise``·``pattern_strategy_remap``)는
        ``new_stop=position.current_stop`` 으로 반환해 STOP_MOVED emit 조건
        (``new_stop > prev_stop``)을 만족하지 않는다 — 원장에 남는 사건이 아니다.
        """
        for literal in (
            "vwap_target_raise", "orb_structure_raise", "pattern_strategy_remap",
            "hold", "already_exited", "data_unreliable_hold",
        ):
            assert manage_event_reason(literal) is None

    def test_unknown_reason_is_not_invented(self) -> None:
        assert manage_event_reason("no_such_reason_xyz") is None
        assert manage_event_reason("") is None
        assert manage_event_reason(None) is None


class TestRenderPurity:
    def test_render_is_pure_and_deterministic(self) -> None:
        facts = {"qty": 30, "price": 12500.0, "stop": 11800.0}
        first = render_reason(EventReason.ENTRY_IMMEDIATE, facts)
        second = render_reason(EventReason.ENTRY_IMMEDIATE, dict(facts))
        assert first == second
        assert "30주" in first and "12,500" in first

    def test_missing_fact_renders_as_dash_not_zero(self) -> None:
        text = render_reason(EventReason.LADDER_LEG_EARLY_RVOL, {"leg": 2})
        assert MISSING_FACT in text
        assert "0" not in text.replace("2차", "")  # 부재를 0 으로 강등하지 않는다

    @pytest.mark.parametrize("bad", [float("nan"), float("inf"), True, None])
    def test_non_finite_and_bool_facts_render_as_dash(self, bad: object) -> None:
        text = render_reason(EventReason.STOP_RAISED_TRAIL, {"new_stop": bad})
        assert MISSING_FACT in text

    def test_every_template_renders_with_no_facts(self) -> None:
        """사실 0 으로도 전 템플릿이 예외 없이 렌더된다(KeyError 로 화면이 죽지 않는다)."""
        for code in EventReason:
            text = render_reason(code, {})
            assert isinstance(text, str) and text

    def test_unregistered_code_returns_none(self) -> None:
        assert render_reason("NOT_A_REASON", {}) is None
        assert render_reason(None, {}) is None

    def test_describe_reason_projection(self) -> None:
        payload = describe_reason(
            EventReason.STOP_HIT_PROTECTIVE.value, {"stop": 11800.0, "qty": 30, "price": 11790.0}
        )
        assert payload["reason_code"] == "STOP_HIT_PROTECTIVE"
        assert payload["reason_category"] == ReasonCategory.EXIT.value
        assert payload["marker"] == ChartMarker.SELL.value
        assert "11,800" in payload["reason_text"]

    def test_describe_reason_on_legacy_record_is_honest(self) -> None:
        """구 원장(코드 미각인)은 전 필드 None — 화면이 "사유 미각인"을 그대로 본다."""
        payload = describe_reason(None, {})
        assert payload == {
            "reason_code": None,
            "reason_text": None,
            "reason_category": None,
            "marker": None,
        }


class TestFactHygiene:
    def test_clean_facts_drops_unusable_values(self) -> None:
        cleaned = clean_facts(
            {"a": 1, "b": None, "c": True, "d": float("nan"), "e": "x", "f": 2.5, "g": ""}
        )
        assert cleaned == {"a": 1, "e": "x", "f": 2.5}

    def test_reason_stamp_omits_everything_when_code_unknown(self) -> None:
        assert reason_stamp(None, {"a": 1}) == {}

    def test_reason_stamp_omits_empty_facts_key(self) -> None:
        assert reason_stamp(EventReason.STOP_ARMED_BREAKEVEN, {}) == {
            "reason_code": "STOP_ARMED_BREAKEVEN"
        }


class TestLedgerRoundTrip:
    def test_trade_fill_round_trip_preserves_reason(self) -> None:
        fill = TradeFill(
            side=TradeSide.LONG, qty=12, price_krw=9800.0, ts="2026-09-15T01:00:00+00:00",
            fill_id="t1", tranche_id=2,
            reason_code=EventReason.LADDER_LEG_PLANNED.value,
            reason_facts={"leg": 2, "trigger": 9800.0},
        )
        restored = TradeFill.from_dict(fill.to_dict())
        assert restored.reason_code == EventReason.LADDER_LEG_PLANNED.value
        assert restored.reason_facts == {"leg": 2, "trigger": 9800.0}
        assert restored.tranche_id == 2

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

    def test_closed_outcome_round_trip_preserves_reason(self) -> None:
        outcome = ClosedOutcome(
            exit_reason=ExitReason.TIME_STOP,
            exit_tier=ExitTier.FINAL,
            closed_qty=10,
            reason_code=EventReason.TIME_STOP.value,
            reason_facts={"bars_held": 5.0, "mfe_r": 0.2},
        )
        restored = ClosedOutcome.from_dict(outcome.to_dict())
        assert restored.reason_code == EventReason.TIME_STOP.value
        assert restored.reason_facts == {"bars_held": 5.0, "mfe_r": 0.2}
        text = render_reason(restored.reason_code, restored.reason_facts)
        assert "5봉" in text and "0.2R" in text

    def test_legacy_closed_outcome_has_no_reason(self) -> None:
        legacy = {"exit_reason": "TIME_STOP", "exit_tier": "FINAL", "closed_qty": 3}
        restored = ClosedOutcome.from_dict(legacy)
        assert restored.reason_code is None
        assert restored.reason_facts == {}
        assert describe_reason(restored.reason_code, restored.reason_facts)["reason_text"] is None
