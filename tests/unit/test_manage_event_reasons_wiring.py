"""STR-19 배선 테스트 — 생산자(shadow 원장)부터 표면(리더·데스크 슬롯)까지 사유가 끊기지 않는가.

대표님 실측 지적("오늘 tranche 2/3 체결 14건에 사유 0")이 재발하지 않도록, 사다리 leg·청산 이벤트가
**원장에 사유 코드와 숫자를 달고** 나가는지와, 대시보드 리더가 그것을 문장·마커로 내보내는지를
한 경로로 핀한다. 문장은 표면이 만들지 않는다(순수 렌더러 단일 소스).
"""

from __future__ import annotations

import json
from datetime import UTC, datetime
from pathlib import Path

from stockbot.app.runtime.shadow_lifecycle import ShadowBook
from stockbot.learning.exit_attribution import trade_event_partition_paths
from stockbot.position.models import ManageParams, Position, PositionState
from stockbot.position.position_manager import ManageContext, PositionManager
from stockbot.shared.contracts.candidate_schema import (
    CandidateItem,
    EngineFamilyScores,
    KeyLevels,
)
from stockbot.shared.contracts.event_reasons import EventReason
from stockbot.shared.contracts.feed_models import PriceSnapshot
from stockbot.shared.quant.risk_sizer import SizingParams
from stockbot.surface.dashboard.shadow_perf_reader import ShadowPerfReader

_TS = "2026-09-15T01:00:00+00:00"
_NOW = datetime(2026, 9, 15, 1, 0, 0, tzinfo=UTC)
_RUN_ID = "counterfactual-20260915010000-str19"

DESK_HTML = (
    Path(__file__).resolve().parents[2]
    / "stockbot" / "surface" / "dashboard" / "templates" / "desk.html"
)


def _cand(symbol: str = "005930") -> CandidateItem:
    return CandidateItem(
        symbol=symbol, rank=1, context_score=80.0, intraday_potential_score=70.0,
        swing_context_score=60.0, candidate_types=("SWING_BREAKOUT",),
        engine_family_scores=EngineFamilyScores(liquidity=90.0),
        allowed_playbooks=("SWING_PULLBACK_BUY",),
        key_levels=KeyLevels(
            support=72000.0, support_zone_lo=72000.0, support_zone_hi=75000.0,
            resistance=90000.0,
        ),
        activation_required=("level_respect",), risk_flags=(), engine_votes=(),
        market_cap_krw=5.0e11,
        scenario_entry=75000.0, scenario_stop=71000.0, scenario_target=90000.0,
    )


def _snap(price: float, symbol: str = "005930") -> PriceSnapshot:
    return PriceSnapshot(symbol=symbol, ts_iso=_TS, price=price)


def _book(tmp_path: Path) -> ShadowBook:
    return ShadowBook(
        tmp_path, run_id=_RUN_ID, sizing_params=SizingParams(), apply_slippage=False,
        max_stop_pct_swing=0.49, dynamic_placement_enabled=False,
    )


def _events(tmp_path: Path) -> list[dict]:
    out: list[dict] = []
    for path in trade_event_partition_paths(tmp_path):
        out += [
            json.loads(line)
            for line in path.read_text(encoding="utf-8").splitlines()
            if line.strip()
        ]
    return out


def _payloads(tmp_path: Path, event_type: str) -> list[dict]:
    return [e["payload"] for e in _events(tmp_path) if e["event_type"] == event_type]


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


class TestShadowLedgerStampsReasons:
    def test_ladder_legs_carry_their_reason_and_coordinates(self, tmp_path: Path) -> None:
        """사다리 1차/2차 체결이 각각 제 사유와 계획 좌표를 달고 원장에 나간다."""
        book = _book(tmp_path)
        assert book.consider_plan_entry(_cand(), _snap(76_000.0), now=_NOW, atr=2000.0)
        book.consider_plan("005930", _snap(75_000.0), None, now=_NOW)  # leg1
        book.consider_plan("005930", _snap(72_000.0), None, now=_NOW)  # leg2
        fills = _payloads(tmp_path, "FILL")
        assert len(fills) >= 2
        assert fills[0]["reason_code"] == EventReason.LADDER_LEG1_TOUCH.value
        assert fills[1]["reason_code"] == EventReason.LADDER_LEG_PLANNED.value
        leg2_facts = fills[1]["reason_facts"]
        assert leg2_facts["leg"] == 2
        assert leg2_facts["trigger"] == 72_000.0
        assert leg2_facts["qty"] == fills[1]["qty"]

    def test_stop_out_stamps_exit_reason_on_signal_fill_and_close(
        self, tmp_path: Path
    ) -> None:
        book = _book(tmp_path)
        assert book.consider_plan_entry(_cand(), _snap(76_000.0), now=_NOW, atr=2000.0)
        book.consider_plan("005930", _snap(75_000.0), None, now=_NOW)
        stop = book.positions[next(iter(book.positions))].position.current_stop
        book.consider_manage("005930", _snap(stop - 500.0), now=_NOW)

        signal = _payloads(tmp_path, "EXIT_SIGNAL")[-1]
        assert signal["reason_code"] == EventReason.STOP_HIT_PROTECTIVE.value
        assert signal["reason_facts"]["stop"] == stop

        closed = _payloads(tmp_path, "TRADE_CLOSED")[-1]
        assert closed["reason_code"] == EventReason.STOP_HIT_PROTECTIVE.value
        assert closed["reason_facts"]["qty"] == closed["closed_qty"]

        exit_fill = _payloads(tmp_path, "FILL")[-1]
        assert exit_fill["reason_code"] == EventReason.STOP_HIT_PROTECTIVE.value

    def test_breakeven_arm_stamps_why_the_stop_moved(self, tmp_path: Path) -> None:
        book = _book(tmp_path)
        assert book.consider_plan_entry(_cand(), _snap(76_000.0), now=_NOW, atr=2000.0)
        book.consider_plan("005930", _snap(75_000.0), None, now=_NOW)
        pos = book.positions[next(iter(book.positions))].position
        # 본전 무장 문턱(기본 arm_r)을 넘기되 TP1 목표 아래인 가격.
        book.consider_manage(
            "005930", _snap(pos.entry_price + 0.6 * pos.per_share_risk), now=_NOW
        )
        moves = _payloads(tmp_path, "STOP_MOVED")
        assert moves, "본전 무장이 발화하지 않았다(픽스처 전제 확인 필요)"
        assert moves[-1]["reason_code"] == EventReason.STOP_ARMED_BREAKEVEN.value
        assert moves[-1]["reason_facts"]["new_stop"] == moves[-1]["new_stop"]


class TestDashboardProjection:
    def test_reader_renders_sentences_and_markers(self, tmp_path: Path) -> None:
        book = _book(tmp_path)
        assert book.consider_plan_entry(_cand(), _snap(76_000.0), now=_NOW, atr=2000.0)
        book.consider_plan("005930", _snap(75_000.0), None, now=_NOW)
        book.consider_plan("005930", _snap(72_000.0), None, now=_NOW)

        state = ShadowPerfReader(tmp_path.parent, mode=tmp_path.name).state()
        rows = state["manage_events"]
        assert rows, "관리 이벤트 피드가 비었다"
        ladder = [r for r in rows if r["reason_code"] == EventReason.LADDER_LEG_PLANNED.value]
        assert ladder, "사다리 2차 사유가 표면까지 오지 않았다"
        row = ladder[0]
        assert row["marker"] == "ADD"
        assert row["reason_category"] == "ADD"
        assert "사전 계획된" in row["reason_text"]
        assert row["symbol"] == "005930"
        assert row["price_krw"] == 72_000.0

    def test_reader_is_honest_about_unstamped_legacy_events(self, tmp_path: Path) -> None:
        """구 원장(사유 미각인)은 문장을 지어내지 않고 None 으로 남는다."""
        path = tmp_path / "trade_events.jsonl"
        entry = {
            "event_id": "e1", "event_type": "ENTRY_SNAPSHOT", "trade_id": "t1",
            "ts": _TS,
            "payload": {
                "trade_id": "t1", "symbol": "005930", "market": "KOSPI", "side": "LONG",
                "entry_decision_ts": _TS, "target_qty": 10,
                "entry_avg_fill_price_krw": 10000.0, "initial_stop_price_krw": 9000.0,
                "initial_risk_per_share_krw": 1000.0,
            },
        }
        fill = {
            "event_id": "e2", "event_type": "FILL", "trade_id": "t1", "ts": _TS,
            "payload": {
                "side": "LONG", "qty": 10, "price_krw": 10000.0, "ts": _TS, "fill_id": "t1",
            },
        }
        path.write_text(
            json.dumps(entry) + "\n" + json.dumps(fill) + "\n", encoding="utf-8"
        )
        rows = ShadowPerfReader(tmp_path.parent, mode=tmp_path.name).state()["manage_events"]
        assert len(rows) == 1
        assert rows[0]["reason_code"] is None
        assert rows[0]["reason_text"] is None
        assert rows[0]["marker"] is None


class TestDeskSlot:
    def test_desk_renders_the_reason_feed_and_chart_markers(self) -> None:
        html = DESK_HTML.read_text(encoding="utf-8")
        assert "function pfManageEventsCard(" in html
        assert "pfManageEventsCard(_PERF)" in html          # 포트폴리오 성과 스택에 배선
        assert "perf.manage_events" in html                  # 리더 payload 직독
        assert "function deskEventMarkers(" in html
        # 마커 시간축은 캔들 축 타입(장중 epoch 초 / 일봉 날짜)과 tz 를 같이 받아야 한다.
        assert "markers:deskEventMarkers(code, tcd, tz)" in html
        assert "function eventMarkerTime(" in html
        assert "_lwcCandle.setMarkers(data.markers)" in html  # 기존 캔들 시리즈 위 오버레이
        assert "사유 미각인" in html                          # 빈칸으로 숨기지 않는다
        # 마커 실패를 삼키지 않는다: 콘솔 경고 + 표 각주.
        assert "chart_markers_rejected" in html
        assert "차트 마커 미표시: " in html
