"""수동 보유(평단·수량) 입력 → 대응 판정 lane.

저장소(``trade.infra.manual_positions``) · 공용 결정표(``decide_position_review``) ·
대시보드 라우트(``POST /api/position/manual``, ``GET /api/position/manual/review``)를 한 파일에서
계약으로 고정한다. 판정 로직은 Toss lane 과 **같은 함수**를 쓰므로, 여기 테스트가 깨지면 Toss
review 도 같이 깨진다(사본이 없다는 사실 자체가 회귀 가드).
"""
from __future__ import annotations

import json
from datetime import UTC, datetime, timedelta
from decimal import Decimal
from pathlib import Path

import pytest
from fastapi.testclient import TestClient

from stockbot.analysis.review_external_position import (
    _SCENARIO_TERMINAL_STATES,
    PositionReviewDecision,
    decide_position_review,
    read_trend_context,
    review_manual_position,
    suggest_position_plan,
)
from stockbot.portfolio.manual_positions import ManualPosition, ManualPositionStore
from stockbot.shared.paths import manual_positions_path, quote_poll_path, scenario_queue_path
from stockbot.shared.utils.atomic_json import write_json
from stockbot.surface.dashboard.app import create_app, resolve_local_price

_UPDATED_AT = "2026-08-01T09:20:30+09:00"


def _position(**changes) -> ManualPosition:
    values = {
        "symbol": "005930",
        "market": "KR",
        "avg_entry": Decimal("70000"),
        "quantity": Decimal("10"),
        "stop": Decimal("66000"),
        "target": Decimal("82000"),
        "note": "실적 개선 유지",
        "updated_at": _UPDATED_AT,
    }
    values.update(changes)
    return ManualPosition(**values)


# --- 저장소 계약 -------------------------------------------------------------
class TestManualPositionStore:
    def test_round_trip_preserves_decimal_text_and_holds_no_execution_field(self, tmp_path):
        path = tmp_path / "manual_positions.json"
        store = ManualPositionStore(path)
        store.put(_position(avg_entry=Decimal("70000.5")))

        assert store.get("005930") == _position(avg_entry=Decimal("70000.5"))
        raw = path.read_text(encoding="utf-8")
        assert '"avg_entry": "70000.5"' in raw  # float 왕복 없음
        assert '"quantity": "10"' in raw
        for forbidden in ("order", "account", "side", "submit"):
            assert forbidden not in raw.lower()

    def test_capital_context_round_trips_and_old_records_remain_readable(self, tmp_path):
        store = ManualPositionStore(tmp_path / "manual_positions.json")
        capitalized = _position(
            capital_base=Decimal("100000000"), available_cash=Decimal("25000000"),
        )

        store.put(capitalized)
        restored = store.get("005930")
        legacy = ManualPosition.from_dict(_position().to_dict())

        assert restored == capitalized
        assert restored.capital_base == Decimal("100000000")
        assert restored.available_cash == Decimal("25000000")
        assert legacy.capital_base is None and legacy.available_cash is None

    @pytest.mark.parametrize("capital,cash,match", [
        ("1000000", None, "provided together"),
        (None, "0", "provided together"),
        ("1000000", "1000001", "cannot exceed"),
        ("1000000", "-1", "non-negative"),
    ])
    def test_capital_context_rejects_incomplete_or_impossible_values(
        self, capital, cash, match,
    ):
        payload = _position().to_dict()
        payload.update({"capital_base": capital, "available_cash": cash})

        with pytest.raises(ValueError, match=match):
            ManualPosition.from_dict(payload)

    def test_update_replaces_same_symbol_and_delete_is_idempotent(self, tmp_path):
        store = ManualPositionStore(tmp_path / "manual_positions.json")
        store.put(_position())
        store.put(_position(avg_entry=Decimal("71000"), updated_at="2026-08-01T10:00:00+09:00"))

        assert len(store.all()) == 1
        assert store.get("005930").avg_entry == Decimal("71000")
        assert store.remove("005930") is True
        assert store.remove("005930") is False
        assert store.get("005930") is None

    def test_symbol_key_is_normalized_so_case_does_not_fork_the_record(self, tmp_path):
        store = ManualPositionStore(tmp_path / "manual_positions.json")
        store.put(ManualPosition(
            symbol="AAPL", market="US", avg_entry=Decimal("200"), quantity=Decimal("3"),
            stop=None, target=None, note=None, updated_at=_UPDATED_AT,
        ))

        assert store.get("aapl") is not None
        assert len(store.all()) == 1

    @pytest.mark.parametrize(
        ("field", "value", "match"),
        [
            ("avg_entry", "0", "finite and positive"),
            ("avg_entry", "abc", "decimal string"),
            ("quantity", "-2", "finite and positive"),
            ("stop", "0", "finite and positive"),
        ],
    )
    def test_rejects_dishonest_numbers(self, field, value, match):
        payload = {
            "symbol": "005930", "market": "KR", "avg_entry": "70000", "quantity": "10",
            "stop": None, "target": None, "note": None, "updated_at": _UPDATED_AT,
        }
        payload[field] = value

        with pytest.raises(ValueError, match=match):
            ManualPosition.from_dict(payload)

    def test_requires_quantity_and_timezone_aware_timestamp(self):
        with pytest.raises(ValueError, match="quantity is required"):
            ManualPosition.from_dict({"symbol": "005930", "avg_entry": "70000",
                                      "updated_at": _UPDATED_AT})
        with pytest.raises(ValueError, match="must include timezone"):
            ManualPosition.from_dict({"symbol": "005930", "avg_entry": "70000",
                                      "quantity": "10", "updated_at": "2026-08-01T09:20:30"})

    def test_corrupt_file_fails_loud_instead_of_degrading_to_no_holdings(self, tmp_path):
        path = tmp_path / "manual_positions.json"
        store = ManualPositionStore(path)
        store.put(_position())

        path.write_text("{broken", encoding="utf-8")
        with pytest.raises(ValueError):
            store.get("005930")

        raw = {"schema_version": "manual_positions.v0", "records": {}}
        path.write_text(json.dumps(raw), encoding="utf-8")
        with pytest.raises(ValueError, match="unsupported manual position schema"):
            store.all()

    def test_key_symbol_mismatch_fails_closed(self, tmp_path):
        path = tmp_path / "manual_positions.json"
        ManualPositionStore(path).put(_position())
        raw = json.loads(path.read_text(encoding="utf-8"))
        raw["records"]["000660"] = raw["records"].pop("005930")
        path.write_text(json.dumps(raw), encoding="utf-8")

        with pytest.raises(ValueError, match="key does not match symbol"):
            ManualPositionStore(path).all()


# --- 공용 결정표(두 lane 공유) ------------------------------------------------
class TestDecisionCore:
    def test_hold_reduce_exit_from_operator_levels(self):
        hold = review_manual_position(_position(), current_price=Decimal("72000"))
        reduce = review_manual_position(_position(), current_price=Decimal("82000"))
        exited = review_manual_position(_position(), current_price=Decimal("65000"))

        assert hold.decision is PositionReviewDecision.HOLD
        assert "WITHIN_OPERATOR_LEVELS" in hold.reason_codes
        assert reduce.decision is PositionReviewDecision.REDUCE
        assert "OPERATOR_TARGET_REACHED" in reduce.reason_codes
        assert exited.decision is PositionReviewDecision.EXIT
        assert "OPERATOR_STOP_REACHED" in exited.reason_codes

    def test_r_multiple_and_unrealized_math_are_exact(self):
        review = review_manual_position(_position(), current_price=Decimal("72000"))

        # 1R = 70000 - 66000 = 4000, 이동 = +2000 → 0.5R · 평가손익 = 2000 x 10주
        assert review.r_multiple == Decimal("0.5")
        assert review.unrealized_pnl == Decimal("20000")
        assert review.unrealized_return_pct == Decimal("2.86")
        payload = review.to_dict()
        assert payload["execution_authority"] == "ADVISORY_ONLY"
        assert payload["ownership"] == "MANUAL_LOCAL"
        assert not ({"side", "order_type", "submit", "order_qty"} & payload.keys())

    def test_missing_stop_is_review_not_a_hold_guess(self):
        review = review_manual_position(_position(stop=None), current_price=Decimal("72000"))

        assert review.decision is PositionReviewDecision.REVIEW
        assert "OPERATOR_STOP_MISSING" in review.reason_codes
        assert review.r_multiple is None
        assert "R_MULTIPLE_UNAVAILABLE" in review.counter_evidence

    def test_absent_price_is_review_and_never_substituted_by_entry(self):
        review = review_manual_position(_position(), current_price=None)

        assert review.decision is PositionReviewDecision.REVIEW
        assert "CURRENT_PRICE_UNAVAILABLE" in review.reason_codes
        assert review.current_price is None
        assert review.unrealized_pnl is None and review.unrealized_return_pct is None

    def test_stale_price_marks_counter_evidence_without_erasing_the_decision(self):
        review = review_manual_position(
            _position(), current_price=Decimal("72000"),
            price_as_of="2026-07-31T06:00:00+00:00", price_source="chart_series.last_close",
            price_stale=True,
        )

        assert review.decision is PositionReviewDecision.HOLD  # 판정을 REVIEW 로 강등하지 않는다
        assert "PRICE_STALE" in review.counter_evidence
        assert review.to_dict()["price_stale"] is True
        assert review.to_dict()["price_as_of"] == "2026-07-31T06:00:00+00:00"
        assert review.to_dict()["price_source"] == "chart_series.last_close"

    def test_target_below_breakeven_is_stated_with_the_recovery_math(self):
        """대표님 2026-08-02 실사례: 평단 34,000 · 현재가 21,300 · 목표 22,050.

        목표에 도달해도 -35.15% 인데 판정만 보면 "레벨 안 = HOLD" 라 손실이 보이지 않았다.
        enum 은 그대로 두고, 빠져 있던 **사실**(회복 수학 + counter-evidence)을 함께 낸다.
        """
        review = review_manual_position(
            _position(
                symbol="319400", avg_entry=Decimal("34000"), quantity=Decimal("19"),
                stop=Decimal("20000"), target=Decimal("22050"),
            ),
            current_price=Decimal("21300"),
        )

        assert review.decision is PositionReviewDecision.HOLD  # 판정 enum 불변
        assert "TARGET_BELOW_BREAKEVEN" in review.counter_evidence
        assert review.pnl_at_target_pct == Decimal("-35.15")      # (22050-34000)/34000
        assert review.breakeven_gain_needed_pct == Decimal("59.62")  # (34000-21300)/21300
        assert review.unrealized_return_pct == Decimal("-37.35")
        payload = review.to_dict()
        assert payload["pnl_at_target_pct"] == "-35.15"
        assert payload["breakeven_gain_needed_pct"] == "59.62"

    def test_recovery_math_is_absent_when_it_does_not_apply(self):
        """수익 구간엔 '필요 상승률'이 없고(해당 없음), 목표가 평단 위면 counter 도 붙지 않는다."""
        healthy = review_manual_position(_position(), current_price=Decimal("72000"))

        assert healthy.breakeven_gain_needed_pct is None  # 평단 70,000 위 = 회복 불필요
        assert healthy.pnl_at_target_pct == Decimal("17.14")  # (82000-70000)/70000
        assert "TARGET_BELOW_BREAKEVEN" not in healthy.counter_evidence

        # Toss lane(공용 결정표)도 같은 사실을 낸다 — 사본이 없으므로 정책이 갈라질 수 없다.
        toss = decide_position_review(
            avg_entry=Decimal("34000"), current_price=Decimal("21300"),
            stop=None, target=Decimal("22050"),
        )
        assert "TARGET_BELOW_BREAKEVEN" in toss.counter_evidence

    def test_toss_lane_policy_is_unchanged_by_the_manual_lane_flag(self):
        """require_stop 은 수동 lane 전용 — 기본값(Toss)에서는 stop 부재가 HOLD + counter 그대로."""
        toss = decide_position_review(
            avg_entry=Decimal("70000"), current_price=Decimal("72000"), stop=None, target=None,
        )

        assert toss.decision is PositionReviewDecision.HOLD
        assert "STOP_MISSING" in toss.counter_evidence
        assert "OPERATOR_STOP_MISSING" not in toss.reason_codes


# --- 손절·목표 제안 엔진(운영자 입력 없이 시스템이 산출) -------------------------
def _plan(**changes):
    values = {
        "current_price": Decimal("100000"),
        "avg_entry": Decimal("98000"),
        "key_levels": None,
        "technicals": None,
        "scenarios": (),
    }
    values.update(changes)
    return suggest_position_plan(**values)


class TestSuggestedPlanEngine:
    def test_structure_stop_is_nearest_support_minus_atr_buffer_and_target_is_nearest_wall(self):
        plan = _plan(
            key_levels={"support": 95000, "support_zone_lo": 90000,
                        "supply_zone_lo": 112000, "resistance": 118000},
            technicals={"atr14": 2000},
        )

        # 지지 후보 95,000 / 90,000 중 가장 가까운 95,000 - 0.4x2,000 = 94,200
        assert plan.method == "STRUCTURE"
        assert plan.stop == Decimal("94200") and plan.stop_basis == "지지선"
        assert plan.stop_source == "스캔 후보 레벨"
        # 저항 후보 112,000 / 118,000 중 가장 가까운 벽(매물대 하단) 앞에서 익절
        assert plan.target == Decimal("112000") and plan.target_basis == "매물대 하단"
        assert plan.rr == Decimal("2.07")  # 12,000 / 5,800
        assert any("0.4×ATR" in note for note in plan.notes)

    def test_levels_outside_the_valid_band_are_ignored_and_atr_takes_over(self):
        """0.85배보다 먼 지지·0.998배보다 가까운 지지는 '지금 이 포지션의 손절'이 아니다."""
        plan = _plan(
            key_levels={"support": 84000, "support_zone_lo": 99900, "resistance": 131000},
            technicals={"atr14": 1000},
        )

        assert plan.method == "ATR_FALLBACK"
        assert plan.stop == Decimal("98000") and plan.stop_source == "ATR 변동성"
        assert plan.target == Decimal("102500")  # 구조 저항도 1.30배 밖 → 2.5xATR
        assert plan.rr == Decimal("1.25")

    def test_atr_target_is_withheld_when_it_does_not_clear_one_r(self):
        plan = _plan(key_levels={"support": 90000}, technicals={"atr14": 1000})

        assert plan.method == "STRUCTURE" and plan.stop == Decimal("89600")
        assert plan.target is None and plan.rr is None
        assert any("1 미만이라 목표를 제안하지 않는다" in note for note in plan.notes)

    def test_structural_target_below_one_r_is_kept_but_flagged(self):
        """실재하는 벽은 RR 이 나빠도 정보다 — 숨기지 않고 RR 을 근거에 적는다."""
        plan = _plan(
            key_levels={"support": 90000, "resistance": 102000}, technicals={"atr14": 1000},
        )

        assert plan.target == Decimal("102000") and plan.rr == Decimal("0.19")
        assert any(note.startswith("RR 0.19") for note in plan.notes)

    def test_no_levels_and_no_atr_is_unavailable_not_an_invented_stop(self):
        plan = _plan(key_levels={}, technicals={"rsi14": 55})

        assert plan.method == "UNAVAILABLE"
        assert plan.stop is None and plan.target is None and plan.rr is None
        assert any("기술 데이터 부족" in note for note in plan.notes)

    def test_absent_price_produces_no_coordinates(self):
        plan = _plan(current_price=None, key_levels={"support": 95000},
                     technicals={"atr14": 2000})

        assert plan.method == "UNAVAILABLE" and plan.stop is None
        assert any("현재가" in note for note in plan.notes)

    def test_unusable_numbers_are_dropped_instead_of_becoming_levels(self):
        plan = _plan(
            key_levels={"support": 0, "support_zone_lo": -5, "weekly_support": "abc",
                        "ma_support": None, "resistance": float("nan")},
            technicals={"atr14": float("inf"), "swing_support": True},
        )

        assert plan.method == "UNAVAILABLE" and plan.stop is None and plan.target is None

    def test_analysis_moving_averages_serve_as_the_structure_source_for_searched_symbols(self):
        """비후보(검색) 종목엔 key_levels 가 없다 — 이평 원값이 같은 개념의 지지/저항 출처다."""
        plan = _plan(
            technicals={"atr14": 1000, "sma20": 96000, "sma60": 92000, "price": 100000},
        )

        assert plan.stop == Decimal("95600")  # 96,000 - 0.4x1,000
        assert plan.stop_basis == "20일 이평 지지"
        assert plan.stop_source == "종목 분석 지표"

    def test_wide_stop_is_reported_as_wide_instead_of_passing_silently(self):
        plan = _plan(technicals={"atr14": 12000})

        assert plan.method == "ATR_FALLBACK" and plan.stop == Decimal("76000")
        assert any("넓다" in note for note in plan.notes)

    def test_kr_tick_grid_alignment_keeps_the_advice_on_valid_prices(self):
        plan = _plan(
            current_price=Decimal("13000"),
            avg_entry=Decimal("13000"),
            technicals={"atr14": 1900.532873537923, "sma60": 12425.166666666666},
        )

        # 13,000원대 호가단위 = 10원. 손절은 내림(더 아래), 목표는 벽 앞(내림).
        assert plan.stop == Decimal("11660") and plan.stop % 10 == 0
        assert plan.target == Decimal("17750") and plan.target % 10 == 0

    def test_scenario_coordinates_win_over_recomputed_structure(self):
        plan = _plan(
            key_levels={"support": 95000, "supply_zone_lo": 112000},
            technicals={"atr14": 2000},
            scenarios=[
                {"scenario_id": "sc-dead", "state": "EXPIRED", "stop": 50000, "playbook": "X"},
                {"scenario_id": "sc-watch", "state": "WATCH", "stop": 93000, "target": 115000,
                 "playbook": "SWING_BREAKOUT", "trading_date": "2026-08-01"},
                {"scenario_id": "sc-live", "state": "TRIGGERED", "stop": 94000, "target": 120000,
                 "playbook": "ORB_BREAKOUT", "trading_date": "2026-08-01"},
            ],
        )

        assert plan.method == "SCENARIO"
        assert plan.stop == Decimal("94000")  # terminal(EXPIRED) 제외 · 포지션에 가장 가까운 상태
        assert plan.stop_source == "봇 시나리오(ORB_BREAKOUT)"
        assert plan.target == Decimal("120000") and plan.rr == Decimal("3.33")
        assert any("2026-08-01" in note for note in plan.notes)

    def test_scenario_without_a_stop_is_not_a_scenario_adoption(self):
        plan = _plan(
            key_levels={"support": 95000}, technicals={"atr14": 2000},
            scenarios=[{"scenario_id": "sc-1", "state": "WATCH", "stop": None, "target": 130000}],
        )

        assert plan.method == "STRUCTURE" and plan.stop == Decimal("94200")

    def test_scenario_target_already_passed_is_refreshed_to_the_next_wall(self):
        """위험은 보수적으로(손절 유지), 이익은 승자를 키운다 — 넘어선 목표는 다음 저항으로."""
        plan = _plan(
            key_levels={"supply_zone_lo": 112000},
            scenarios=[{"scenario_id": "sc-1", "state": "TRIGGERED", "stop": 94000,
                        "target": 96000, "playbook": "ORB"}],
        )

        assert plan.method == "SCENARIO" and plan.stop == Decimal("94000")
        assert plan.target == Decimal("112000") and plan.target_basis == "매물대 하단"
        assert any("다음 저항으로 갱신" in note for note in plan.notes)

    def test_breached_scenario_stop_is_kept_so_the_exit_call_still_fires(self):
        plan = _plan(
            scenarios=[{"scenario_id": "sc-1", "state": "TRIGGERED", "stop": 101000,
                        "playbook": "ORB"}],
        )

        assert plan.stop == Decimal("101000")
        assert any("무효화 구간" in note for note in plan.notes)

    def test_terminal_scenario_states_match_the_queue_contract(self):
        """큐 모듈을 표면이 import 할 수 없어 문자열로 복제했다 — 드리프트를 여기서 잡는다."""
        from stockbot.scenario.scenario_queue import _TERMINAL

        assert {state.value for state in _TERMINAL} == _SCENARIO_TERMINAL_STATES

    def test_loss_at_stop_is_stated_against_the_operator_average(self):
        plan = _plan(avg_entry=Decimal("100000"), key_levels={"support": 90000},
                     technicals={"atr14": 1000})
        protected = _plan(avg_entry=Decimal("80000"), key_levels={"support": 90000},
                          technicals={"atr14": 1000})

        assert any("평단 100,000 대비 -10.40% 손실" in note for note in plan.notes)
        assert any("손실 없이 방어" in note for note in protected.notes)


class TestTrendContext:
    def test_uptrend_pullback_and_downtrend_labels(self):
        up = read_trend_context({"price": 100, "sma20": 95, "sma60": 90, "rsi14": 75})
        pullback = read_trend_context({"price": 93, "sma20": 95, "sma60": 90, "rsi14": 50})
        down = read_trend_context({"price": 85, "sma20": 95, "sma60": 90, "rsi14": 25})

        assert up["trend_label"] == "20·60일선 위 정배열 — 상승 추세"
        assert up["ma_state"] == "UPTREND_ALIGNED" and up["rsi_label"] == "과열"
        assert up["price_vs_ma20_pct"] == "5.26"
        assert pullback["trend_label"] == "20일선 아래·60일선 위 — 조정 구간"
        assert pullback["ma_state"] == "PULLBACK" and pullback["rsi_label"] == "중립"
        assert down["trend_label"] == "주요 이평 아래 — 하락 추세"
        assert down["ma_state"] == "DOWNTREND" and down["rsi_label"] == "과매도"

    def test_missing_inputs_stay_none_with_a_reason_instead_of_a_guessed_trend(self):
        absent = read_trend_context(None)
        partial = read_trend_context({"price": 100, "rsi14": 55, "as_of": "2026-08-01T00:00:00Z"})

        assert absent["trend_label"] is None and "분석" in absent["blank_reason"]
        assert partial["trend_label"] is None and partial["rsi14"] == "55.0"
        assert partial["as_of"] == "2026-08-01T00:00:00Z"
        assert "이평" in partial["blank_reason"]

    def test_single_moving_average_is_labelled_as_short_term_only(self):
        only20 = read_trend_context({"price": 100, "sma20": 95})

        assert only20["ma_state"] == "SHORT_ONLY_UP"
        assert only20["trend_label"] == "20일선 위 — 단기 상승"


# --- 로컬 시세 해석(무키·스냅샷 직독) ----------------------------------------
def _snapshot(**sections) -> dict:
    doc = {"schema_version": "surface_snapshot.v1", "data_status": "live"}
    doc.update(sections)
    return doc


class TestLocalPriceResolution:
    def test_prefers_fresh_valid_us_after_hours_quote_over_analysis_snapshot(self):
        now = datetime(2026, 8, 12, 0, 34, 10, tzinfo=UTC)
        snapshot = _snapshot(company_analysis={"items": [{
            "symbol": "INHD", "market": "US",
            "full": {"market_snapshot": {
                "price": 5.81, "price_as_of": "2026-08-11T20:00:00+00:00",
            }},
        }]})
        quote_snapshot = {"quotes": {"US_INHD": {
            "symbol": "INHD", "market": "US", "price": 6.22, "valid": True,
            "asof_utc": "2026-08-12T09:34:07+09:00", "age_sec": 3.0,
            "stale": False, "poll_source": "ACTIVE_VIEW", "session": "AFTER",
            "expected_session": "AFTER", "status": "LIVE", "currency": "USD",
            "source": "kis_overseas_session_trade", "regular_close": 6.325,
        }}}

        price = resolve_local_price(
            snapshot, "INHD", market="US", quote_snapshot=quote_snapshot, now=now,
        )

        assert price["value"] == "6.22"
        assert price["source"] == "quote_poll.kis_overseas_session_trade"
        assert price["session"] == "AFTER" and price["stale"] is False

    def test_prefers_verified_nxt_close_over_older_regular_analysis_price(self):
        snapshot = _snapshot(company_analysis={"items": [{
            "symbol": "439090", "market": "KR",
            "full": {"market_snapshot": {
                "price": 19600, "price_as_of": "2026-08-12T06:30:00+00:00",
            }},
        }]})
        quote_snapshot = {"quotes": {"KR_439090": {
            "symbol": "439090", "market": "KR", "price": 18010, "valid": True,
            "asof_utc": "2026-08-12T10:59:00+00:00", "age_sec": 660,
            "stale": False, "poll_source": "HOLDING", "session": "NXT_CLOSE",
            "expected_session": "CLOSED", "status": "CLOSE", "currency": "KRW",
            "source": "kis_inquire_price_unified_krx_nxt", "regular_close": 19600,
            "session_change_pct": -8.1122,
        }}}

        price = resolve_local_price(
            snapshot, "439090", market="KR", quote_snapshot=quote_snapshot,
        )

        assert price["value"] == "18010"
        assert price["session"] == "NXT_CLOSE" and price["status"] == "CLOSE"
        assert price["stale"] is False and price["regular_close"] == 19600

    def test_nxt_no_trade_reference_is_not_hidden_by_an_older_analysis_snapshot(self):
        snapshot = _snapshot(company_analysis={"items": [{
            "symbol": "439090", "market": "KR",
            "full": {"market_snapshot": {
                "price": 19500, "price_as_of": "2026-08-12T06:30:00+00:00",
            }},
        }]})
        quote_snapshot = {"quotes": {"KR_439090": {
            "price": 19600, "valid": True, "stale": True,
            "asof_utc": "2026-08-12T08:00:00+00:00", "age_sec": 2,
            "poll_source": "ACTIVE_VIEW", "session": "NXT_REFERENCE",
            "expected_session": "NXT", "status": "REFERENCE", "currency": "KRW",
            "source": "kis_inquire_price_krx_regular", "regular_close": 19600,
        }}}

        price = resolve_local_price(
            snapshot, "439090", market="KR", quote_snapshot=quote_snapshot,
        )

        assert price["value"] == "19600"
        assert price["session"] == "NXT_REFERENCE" and price["stale"] is True

    def test_invalid_or_wrong_market_quote_is_never_borrowed(self):
        quotes = {"quotes": {
            "US_INHD": {"price": 6.22, "valid": False},
            "KR_INHD": {"price": 9999, "valid": True, "stale": False, "status": "LIVE"},
        }}

        price = resolve_local_price(
            _snapshot(), "INHD", market="US", quote_snapshot=quotes,
        )

        assert price["value"] is None

    def test_prefers_company_analysis_market_snapshot_and_reports_age(self):
        now = datetime(2026, 8, 1, 6, 0, tzinfo=UTC)
        snapshot = _snapshot(company_analysis={"items": [{
            "symbol": "005930", "market": "KR",
            "quick": {"market_snapshot": {"price": 208500.0,
                                          "price_as_of": "2026-08-01T05:55:00+00:00"}},
        }]})

        price = resolve_local_price(snapshot, "005930", now=now)

        assert price["value"] == "208500.0"
        assert price["source"] == "company_analysis.quick.market_snapshot"
        assert price["age_seconds"] == 300.0 and price["stale"] is False

    def test_falls_back_to_chart_series_last_close_and_flags_stale(self):
        now = datetime(2026, 8, 1, 6, 0, tzinfo=UTC)
        snapshot = _snapshot(
            company_analysis={"items": []},
            chart_series={"items": [{
                "symbol": "005930", "market": "KR", "as_of": "2026-07-31T06:00:00+00:00",
                "bars": [{"date": "2026-07-30", "close": 70000.0},
                         {"date": "2026-07-31", "close": 71500.0}],
            }]},
        )

        price = resolve_local_price(snapshot, "005930", now=now)

        assert price["value"] == "71500.0"
        assert price["source"] == "chart_series.last_close"
        assert price["stale"] is True and price["age_seconds"] == 86400.0

    def test_index_only_chart_row_resolves_the_close_from_the_durable_store(self, tmp_path):
        """S13-2: 스냅샷 행에 봉이 없으면 **그 판본을 store 에서 직독**해 같은 값을 낸다.

        본문 이관 뒤에도 가격 폴백의 값·출처·as-of 가 종전과 같아야 한다(형상만 바뀌고 사실은
        그대로). store 가 없으면 이 폴백만 조용히 건너뛰고 다음 순위가 사유와 함께 답한다.
        """
        from stockbot.analysis.build_chart_series import build_chart_series
        from stockbot.analysis.chart_series_store import ChartSeriesStore
        from stockbot.shared.contracts.daily_bar import DailyBar

        series = build_chart_series(
            symbol="005930", market="KR", interval="1d", adjusted=False,
            timezone="Asia/Seoul", session="KRX_REGULAR", source="kis_daily_history",
            as_of="2026-07-31T06:00:00+00:00", gap_count=0,
            bars=(
                DailyBar(
                    date="20260730", open=69000.0, high=70500.0, low=68500.0,
                    close=70000.0, volume=1000.0,
                ),
                DailyBar(
                    date="20260731", open=70000.0, high=72000.0, low=69800.0,
                    close=71500.0, volume=1200.0,
                ),
            ),
        )
        store = ChartSeriesStore(tmp_path)
        store.save(series)
        now = datetime(2026, 8, 1, 6, 0, tzinfo=UTC)
        snapshot = _snapshot(
            company_analysis={"items": []},
            chart_series={"items": [{
                "symbol": "005930", "market": "KR", "interval": "1d",
                "as_of": "2026-07-31T06:00:00+00:00",
                "bar_set_id": series.bar_set_id, "bar_count": 2,
            }]},
        )

        price = resolve_local_price(snapshot, "005930", now=now, chart_store=store)

        assert price["value"] == "71500.0"
        assert price["source"] == "chart_series.last_close"
        assert price["stale"] is True and price["age_seconds"] == 86400.0

        # store 없이 = 인덱스만으로는 값을 지어내지 않는다(사유 있는 blank).
        blind = resolve_local_price(snapshot, "005930", now=now)
        assert blind["value"] is None and blind["blank_reason"]

    def test_unknown_as_of_is_treated_as_stale_not_fresh(self):
        snapshot = _snapshot(company_analysis={"items": [{
            "symbol": "005930", "quick": {"market_snapshot": {"price": 100.0}},
        }]})

        price = resolve_local_price(snapshot, "005930")

        assert price["stale"] is True and price["age_seconds"] is None
        assert price["blank_reason"]

    def test_missing_or_unusable_price_says_why(self):
        offline = resolve_local_price({"data_status": "offline"}, "005930")
        zero = resolve_local_price(_snapshot(company_analysis={"items": [{
            "symbol": "005930", "quick": {"market_snapshot": {"price": 0}},
        }]}), "005930")

        assert offline["value"] is None and "스냅샷" in offline["blank_reason"]
        assert zero["value"] is None and "005930" in zero["blank_reason"]

    def test_other_symbol_or_market_is_never_borrowed(self):
        snapshot = _snapshot(company_analysis={"items": [{
            "symbol": "005930", "market": "US",
            "quick": {"market_snapshot": {"price": 100.0, "price_as_of": "2026-08-01T05:00:00Z"}},
        }]})

        assert resolve_local_price(snapshot, "005930", market="KR")["value"] is None
        assert resolve_local_price(snapshot, "000660", market="US")["value"] is None


# --- 대시보드 라우트 ---------------------------------------------------------
@pytest.fixture
def dirs(tmp_path):
    state_dir = tmp_path / "state"
    log_dir = tmp_path / "logs"
    state_dir.mkdir()
    log_dir.mkdir()
    return state_dir, log_dir


@pytest.fixture
def snapshot_path(tmp_path):
    return tmp_path / "observe" / "surface_snapshot.json"


@pytest.fixture
def client(dirs, snapshot_path, tmp_path):
    state_dir, log_dir = dirs
    return TestClient(create_app(
        state_dir, log_dir,
        candidates_dir=tmp_path / "candidates",
        surface_snapshot_path=snapshot_path,
    ))


def _write_price_snapshot(
    snapshot_path: Path,
    *,
    price: float,
    as_of: str,
    technicals: dict | None = None,
    key_levels: dict | None = None,
) -> None:
    """표면 스냅샷 1건 — 가격(analysis market_snapshot) + 제안 엔진 입력(technicals·key_levels)."""
    item: dict = {
        "symbol": "005930", "market": "KR",
        "quick": {"market_snapshot": {"price": price, "price_as_of": as_of}},
    }
    if technicals is not None:
        item["full"] = {"technicals": technicals}
    doc: dict = {
        "schema_version": "surface_snapshot.v1",
        "generated_at_utc": "2026-08-01T06:00:00+00:00",
        "company_analysis": {"status": "VALID", "count": 1, "items": [item]},
    }
    if key_levels is not None:
        doc["candidates"] = {"count": 1, "items": [
            {"symbol": "005930", "rank": 1, "key_levels": key_levels},
        ]}
    write_json(snapshot_path, doc)


class TestManualPositionRoutes:
    def test_save_then_review_returns_decision_price_receipt_and_holding(
        self, client, dirs, snapshot_path
    ):
        state_dir, _ = dirs
        _write_price_snapshot(
            snapshot_path, price=72000.0, as_of=datetime.now(UTC).isoformat(),
        )

        saved = client.post("/api/position/manual", json={
            "symbol": "005930", "avg_entry": "70000", "quantity": 10,
            "stop": "66000", "target": "82000", "note": "실적 개선",
        })
        review = client.get("/api/position/manual/review?symbol=005930")

        assert saved.status_code == 200 and saved.json()["action"] == "SAVED"
        assert saved.json()["holding"]["avg_entry"] == "70000"
        stored = json.loads(manual_positions_path(state_dir).read_text(encoding="utf-8"))
        assert stored["schema_version"] == "manual_positions.v1"
        assert stored["records"]["005930"]["quantity"] == "10"

        body = review.json()
        assert review.status_code == 200 and body["ok"] is True and body["lane"] == "MANUAL_LOCAL"
        assert body["review"]["decision"] == "HOLD"
        assert body["review"]["r_multiple"] == "0.5"
        # 스냅샷 가격이 JSON float(72000.0)이라 소수 자릿수까지 그대로 보존된다(무손실 표기).
        assert body["review"]["unrealized_pnl"] == "20000.0"
        assert body["review"]["execution_authority"] == "ADVISORY_ONLY"
        assert body["price"]["source"] == "company_analysis.quick.market_snapshot"
        assert body["price"]["stale"] is False and body["price"]["value"] == "72000.0"
        assert body["holding"]["note"] == "실적 개선"

    def test_us_position_is_persisted_as_us_instead_of_being_forced_to_kr(self, client):
        saved = client.post("/api/position/manual", json={
            "symbol": "AAPL", "market": "US", "avg_entry": "210.50", "quantity": "4",
            "capital_base": "50000", "available_cash": "12000",
        })

        assert saved.status_code == 200
        assert saved.json()["holding"]["market"] == "US"
        assert saved.json()["holding"]["capital_base"] == "50000"
        assert saved.json()["holding"]["available_cash"] == "12000"

    def test_invalid_capital_context_is_explained_in_korean(self, client):
        response = client.post("/api/position/manual", json={
            "symbol": "INHD", "market": "US", "avg_entry": "3.50", "quantity": "20",
            "capital_base": "1000", "available_cash": "2000",
        })

        assert response.status_code == 400
        assert response.json()["error_code"] == "CAPITAL_CONTEXT_INVALID"
        assert "현금을 포함한 현재 총 운용자산" in response.json()["error"]

    def test_us_manual_review_consumes_the_durable_after_hours_quote(self, client, dirs):
        state_dir, _ = dirs
        now = datetime.now(UTC)
        write_json(quote_poll_path(state_dir), {
            "schema_version": "quote_poll.v1",
            "generated_at_utc": now.isoformat(),
            "quotes": {"US_INHD": {
                "symbol": "INHD", "market": "US", "price": 6.22,
                "prev_close": 5.81, "change_pct": -6.18, "currency": "USD",
                "asof_utc": now.isoformat(), "session": "AFTER",
                "expected_session": "AFTER", "status": "LIVE",
                "source": "kis_overseas_session_trade", "poll_source": "ACTIVE_VIEW",
                "regular_close": 6.325,
            }},
            "failures": {}, "session": {}, "poll": {},
        })
        client.post("/api/position/manual", json={
            "symbol": "INHD", "market": "US", "avg_entry": "3.50", "quantity": "20",
        })

        response = client.get("/api/position/manual/review?symbol=INHD")
        body = response.json()

        assert response.status_code == 200
        assert body["price"]["value"] == "6.22"
        assert body["price"]["session"] == "AFTER"
        assert body["review"]["current_price"] == "6.22"

    def test_stop_and_target_are_computed_from_snapshot_data_not_asked_of_the_operator(
        self, client, snapshot_path
    ):
        """평단·수량만 입력 → 봇이 분석 지표(이평·ATR)로 손절·목표를 산출하고 근거를 함께 반환한다."""
        now = datetime.now(UTC).isoformat()
        _write_price_snapshot(snapshot_path, price=100000.0, as_of=now, technicals={
            "as_of": now, "price": 100000.0, "atr14": 2000.0,
            "sma20": 96000.0, "sma60": 92000.0, "rsi14": 55.0,
        })
        client.post("/api/position/manual", json={
            "symbol": "005930", "avg_entry": "98000", "quantity": "10",
        })

        body = client.get("/api/position/manual/review?symbol=005930").json()

        assert body["review"]["decision"] == "HOLD"
        assert "OPERATOR_STOP_MISSING" not in body["review"]["reason_codes"]
        assert body["holding"]["stop"] is None and body["holding"]["target"] is None
        assert body["review"]["stop"] == "95200"      # 20일 이평 96,000 - 0.4xATR(2,000)
        assert body["review"]["target"] == "105000"   # 구조 저항 부재 → 2.5xATR
        assert body["review"]["stop_authority"] == "SYSTEM"
        assert body["review"]["target_authority"] == "SYSTEM"
        plan = body["plan"]
        assert plan["method"] == "STRUCTURE"
        assert plan["stop_basis"] == "20일 이평 지지"
        assert plan["stop_source"] == "종목 분석 지표"
        assert plan["rr"] == "1.04" and plan["notes"]
        assert set(plan) == {
            "stop", "stop_source", "stop_basis", "target", "target_source", "target_basis",
            "method", "rr", "notes",
        }  # 조언 계약 고정 — 주문/수량/자동실행 필드 없음
        trend = body["trend"]
        assert trend["trend_label"] == "20·60일선 위 정배열 — 상승 추세"
        assert trend["rsi_label"] == "중립" and trend["as_of"] == now

    def test_scan_candidate_key_levels_feed_the_suggestion(self, client, snapshot_path):
        now = datetime.now(UTC).isoformat()
        _write_price_snapshot(
            snapshot_path, price=100000.0, as_of=now,
            technicals={"as_of": now, "price": 100000.0, "atr14": 1000.0},
            key_levels={"support": 97000.0, "supply_zone_lo": 108000.0, "prior_low": 88000.0},
        )
        client.post("/api/position/manual", json={
            "symbol": "005930", "avg_entry": "98000", "quantity": "10",
        })

        plan = client.get("/api/position/manual/review?symbol=005930").json()["plan"]

        assert plan["stop"] == "96600" and plan["stop_basis"] == "지지선"
        assert plan["target"] == "108000" and plan["target_basis"] == "매물대 하단"
        assert plan["stop_source"] == "스캔 후보 레벨" and plan["rr"] == "2.35"

    def test_suggested_stop_can_call_an_exit_without_any_operator_level(
        self, client, dirs, snapshot_path
    ):
        state_dir, _ = dirs
        now = datetime.now(UTC).isoformat()
        _write_price_snapshot(snapshot_path, price=100000.0, as_of=now,
                              technicals={"as_of": now, "price": 100000.0, "atr14": 2000.0})
        write_json(scenario_queue_path(state_dir), {"version": 1, "cooldowns": {}, "records": [
            {"symbol": "005930", "scenario_id": "sc-1", "playbook": "ORB_BREAKOUT",
             "state": "TRIGGERED", "stop": 101000.0, "target": 130000.0,
             "trading_date": "2026-08-01"},
        ]})
        client.post("/api/position/manual", json={
            "symbol": "005930", "avg_entry": "98000", "quantity": "10",
        })

        body = client.get("/api/position/manual/review?symbol=005930").json()

        assert body["review"]["decision"] == "EXIT"
        assert "OPERATOR_STOP_REACHED" in body["review"]["reason_codes"]
        assert body["review"]["stop"] == "101000" and body["plan"]["method"] == "SCENARIO"
        assert body["scenario_reference"]["adopted"] is True

    def test_operator_override_beats_the_suggestion_and_says_so(self, client, snapshot_path):
        now = datetime.now(UTC).isoformat()
        _write_price_snapshot(snapshot_path, price=100000.0, as_of=now, technicals={
            "as_of": now, "price": 100000.0, "atr14": 2000.0,
            "sma20": 96000.0, "sma60": 92000.0,
        })
        client.post("/api/position/manual", json={
            "symbol": "005930", "avg_entry": "98000", "quantity": "10", "stop": "80000",
        })

        body = client.get("/api/position/manual/review?symbol=005930").json()

        assert body["review"]["stop"] == "80000"          # 입력값이 판정 권위
        assert body["review"]["stop_authority"] == "OPERATOR"
        assert body["review"]["target_authority"] == "SYSTEM"
        assert body["plan"]["stop"] == "95200"            # 제안값은 비교용으로 그대로 보존
        assert any("직접 지정" in note for note in body["plan"]["notes"])
        assert body["review"]["decision"] == "HOLD"

    def test_review_of_unknown_symbol_is_404_not_a_fabricated_decision(self, client):
        r = client.get("/api/position/manual/review?symbol=005930")

        assert r.status_code == 404
        assert r.json() == {"ok": False, "error": "NO_MANUAL_POSITION", "symbol": "005930"}

    def test_scenario_queue_coordinates_are_adopted_so_the_operator_types_no_stop(
        self, client, dirs, snapshot_path
    ):
        """평단·수량만 입력해도 봇 시나리오 좌표로 판정한다(구 거동: stop 없음 → REVIEW).

        저장된 레코드는 그대로 비어 있고(원장 오염 없음), 채택 사실은 plan/scenario_reference 가 말한다.
        """
        state_dir, _ = dirs
        _write_price_snapshot(
            snapshot_path, price=72000.0, as_of=datetime.now(UTC).isoformat(),
        )
        write_json(scenario_queue_path(state_dir), {"version": 1, "cooldowns": {}, "records": [
            {"symbol": "005930", "scenario_id": "sc-1", "playbook": "SWING_BREAKOUT",
             "state": "WATCH", "entry1": 71000.0, "entry2": 69000.0, "stop": 65000.0,
             "target": 80000.0, "trading_date": "2026-08-01", "expires_at": None},
            {"symbol": "000660", "scenario_id": "sc-2", "stop": 1.0},
        ]})
        client.post("/api/position/manual", json={
            "symbol": "005930", "avg_entry": "70000", "quantity": "10",
        })

        body = client.get("/api/position/manual/review?symbol=005930").json()

        assert body["review"]["decision"] == "HOLD"
        assert "OPERATOR_STOP_MISSING" not in body["review"]["reason_codes"]
        assert body["review"]["stop"] == "65000" and body["review"]["target"] == "80000"
        assert body["review"]["stop_authority"] == "SYSTEM"
        assert body["holding"]["stop"] is None  # 저장 레코드는 운영자가 넣은 그대로(비어 있음)
        assert body["plan"]["method"] == "SCENARIO"
        assert body["plan"]["stop_source"] == "봇 시나리오(SWING_BREAKOUT)"
        reference = body["scenario_reference"]
        assert reference["adopted"] is True
        assert [row["scenario_id"] for row in reference["rows"]] == ["sc-1"]
        assert reference["rows"][0]["stop"] == 65000.0

    def test_review_without_local_price_is_honest_review_not_blank(self, client):
        client.post("/api/position/manual", json={
            "symbol": "005930", "avg_entry": "70000", "quantity": "10", "stop": "66000",
        })

        body = client.get("/api/position/manual/review?symbol=005930").json()

        assert body["review"]["decision"] == "REVIEW"
        assert "CURRENT_PRICE_UNAVAILABLE" in body["review"]["reason_codes"]
        assert body["price"]["value"] is None and body["price"]["blank_reason"]
        assert body["scenario_reference"]["blank_reason"] == "시나리오 큐 없음(스캔 미실행)."

    def test_stale_price_keeps_the_decision_and_reports_the_age(self, client, snapshot_path):
        stale_as_of = (datetime.now(UTC) - timedelta(days=1)).isoformat()
        _write_price_snapshot(snapshot_path, price=72000.0, as_of=stale_as_of)
        client.post("/api/position/manual", json={
            "symbol": "005930", "avg_entry": "70000", "quantity": "10",
            "stop": "66000", "target": "82000",
        })

        body = client.get("/api/position/manual/review?symbol=005930").json()

        assert body["review"]["decision"] == "HOLD"
        assert "PRICE_STALE" in body["review"]["counter_evidence"]
        assert body["price"]["stale"] is True
        assert body["price"]["age_seconds"] > 86000
        assert body["price"]["stale_after_seconds"] == 900

    def test_delete_flag_and_empty_values_both_remove_the_record(self, client):
        payload = {"symbol": "005930", "avg_entry": "70000", "quantity": "10"}
        client.post("/api/position/manual", json=payload)
        by_flag = client.post("/api/position/manual", json={"symbol": "005930", "delete": True})
        client.post("/api/position/manual", json=payload)
        by_blank = client.post("/api/position/manual", json={
            "symbol": "005930", "avg_entry": "", "quantity": None,
        })

        assert by_flag.status_code == 200 and by_flag.json() == {
            "ok": True, "action": "DELETED", "symbol": "005930",
            "removed": True, "holding": None,
        }
        assert by_blank.json()["action"] == "DELETED" and by_blank.json()["removed"] is True
        assert client.get("/api/position/manual/review?symbol=005930").status_code == 404

    def test_partial_payload_never_silently_deletes_the_holding(self, client):
        """손절만 고치려는 입력(평단·수량 없음)은 삭제로 해석하지 않고 거절한다 — 기록 유실 차단."""
        client.post("/api/position/manual", json={
            "symbol": "005930", "avg_entry": "70000", "quantity": "10",
        })

        r = client.post("/api/position/manual", json={"symbol": "005930", "stop": "66000"})

        assert r.status_code == 400 and "부분 갱신" in r.json()["error"]
        stored = client.get("/api/position/manual/review?symbol=005930").json()
        assert stored["holding"]["avg_entry"] == "70000"  # 원본 보존

    @pytest.mark.parametrize("body", [
        {"avg_entry": "70000", "quantity": "10"},
        {"symbol": "005930", "avg_entry": "0", "quantity": "10"},
        {"symbol": "005930", "avg_entry": "abc", "quantity": "10"},
        {"symbol": "005930", "avg_entry": "70000", "quantity": "10", "market": "MARS"},
        {"symbol": "../etc/passwd", "avg_entry": "70000", "quantity": "10"},
    ])
    def test_invalid_input_is_rejected_with_a_reason(self, client, body):
        r = client.post("/api/position/manual", json=body)

        assert r.status_code == 400
        assert r.json()["ok"] is False and r.json()["error"]

    def test_review_requires_symbol(self, client):
        assert client.get("/api/position/manual/review").status_code == 400

    def test_corrupt_manual_ledger_is_reported_not_swallowed(self, client, dirs):
        state_dir, _ = dirs
        client.post("/api/position/manual", json={
            "symbol": "005930", "avg_entry": "70000", "quantity": "10",
        })
        manual_positions_path(state_dir).write_text("{broken", encoding="utf-8")

        r = client.get("/api/position/manual/review?symbol=005930")

        assert r.status_code == 500
        assert "수동 보유 원장 손상" in r.json()["error"]

    def test_route_holds_no_order_capability(self, client):
        """이 lane 은 파일 하나만 쓴다 — 주문/취소 라우트는 존재하지 않는다(405)."""
        assert client.post("/api/position/manual/order").status_code == 404
        assert client.get("/api/position/manual").status_code == 405


class TestProfitLockedStop:
    """손절선 ≥ 평단 = 이익 잠금 — R_MULTIPLE_UNAVAILABLE 대신 사실을 말한다."""

    def test_stop_at_or_above_entry_reports_profit_locked_not_unavailable(self):
        review = review_manual_position(
            _position(stop=Decimal("70500"), avg_entry=Decimal("70000")),
            current_price=Decimal("72000"),
        )
        assert review.r_multiple is None  # 1R 위험(평단-손절)이 0 이하 — R 정의 불가는 그대로 정직
        assert "STOP_ABOVE_ENTRY_PROFIT_LOCKED" in review.counter_evidence
        assert "R_MULTIPLE_UNAVAILABLE" not in review.counter_evidence

    def test_missing_stop_still_reports_unavailable(self):
        review = review_manual_position(_position(stop=None), current_price=Decimal("72000"))
        assert "R_MULTIPLE_UNAVAILABLE" in review.counter_evidence
        assert "STOP_ABOVE_ENTRY_PROFIT_LOCKED" not in review.counter_evidence
