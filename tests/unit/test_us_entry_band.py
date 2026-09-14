"""DK-18 S6-①: 미장 진입 밴드 순수 판정(us_trade/entry/us_entry_band.py) 단위 테스트.

두 계약을 잠근다:

1. **KR 파리티(드리프트 락)** — ``us_entry_band`` 는 ``trade/entry/band_advance.py`` +
   ``trade/entry/wait_better.py`` 의 이식본이다(us_trade 는 ``trade.entry`` 를 import 할 수 없다 —
   tests/unit/test_us_layer_boundary.py). 테스트는 **양쪽을 다 import** 해 같은 입력에 같은 판정이
   나오는지 전수 격자로 대조한다. KR 이 판정을 바꾸면 여기서 먼저 깨진다.
2. **US 분기표** — 시드 x 상태 x 조건 → 즉시(IMMEDIATE) / 대기(WAIT) / 밴드활성(ENTER_BAND) /
   무효(ABORT). 셀은 ``us_shadow_book`` 이 소비하는 그대로다.
"""
from __future__ import annotations

from typing import ClassVar

import pytest

from stockbot.entry import band_advance as kr_band
from stockbot.entry import us_entry_band as us_band
from stockbot.entry import wait_better as kr_wait


class TestKrBandParity:
    """이식 상수·판정이 KR 원본과 일치한다(값을 여기서 하드코딩하지 않고 KR 을 읽어 대조)."""

    def test_setup_phase_guard_domain_sets_are_verbatim(self):
        assert us_band.UPWARD_TRIGGER_ARCHETYPES == kr_band.UPWARD_TRIGGER_ARCHETYPES
        assert us_band.DOWNWARD_TOUCH_ARCHETYPES == kr_band.DOWNWARD_TOUCH_ARCHETYPES
        assert us_band.UPWARD_TOUCH_STATES == kr_band.UPWARD_TOUCH_STATES
        assert us_band.DOWNWARD_TOUCH_STATES == kr_band.DOWNWARD_TOUCH_STATES
        assert us_band.POST_TOUCH_STATES == kr_band.POST_TOUCH_STATES
        assert us_band.TRIGGER_DIRECTION_TOKENS == kr_band.TRIGGER_DIRECTION_TOKENS
        assert us_band.RECLAIM_TRIGGER_TOKENS == kr_band.RECLAIM_TRIGGER_TOKENS

    def test_band_action_values_are_verbatim(self):
        assert {a.name: a.value for a in us_band.UsBandAction} == {
            a.name: a.value for a in kr_band.BandAction
        }

    def test_wait_signal_vocabulary_is_verbatim(self):
        assert us_band.KNOWN_WB_SIGNALS == kr_wait.KNOWN_WB_SIGNALS
        assert us_band.WB_LEVEL_GAP == kr_wait.WB_LEVEL_GAP
        assert us_band.WB_TIME_MIN == kr_wait.WB_TIME_MIN

    @pytest.mark.parametrize(
        "archetype", [None, "", "breakout", "reclaim", "pullback", "future_unknown"],
    )
    @pytest.mark.parametrize(
        "state", ["WATCH", "APPROACH", "IN_BAND", "TRIGGERED", "RETEST_ARMED", "ABORTED"],
    )
    @pytest.mark.parametrize("first_touch_at", [None, "", "2026-09-03T13:00:00+00:00"])
    def test_setup_phase_guard_matches_kr_on_the_full_grid(
        self, archetype, state, first_touch_at,
    ):
        mine = us_band.evaluate_setup_phase_guard(
            archetype=archetype, current_state=state, first_touch_at=first_touch_at,
        )
        theirs = kr_band.evaluate_setup_phase_guard(
            archetype=archetype, current_state=state, first_touch_at=first_touch_at,
        )
        assert (
            mine.archetype, mine.post_touch, mine.stop_breach_aborts,
            mine.suppressed_conditions, mine.reason,
        ) == (
            theirs.archetype, theirs.post_touch, theirs.stop_breach_aborts,
            theirs.suppressed_conditions, theirs.reason,
        )
        assert us_band.is_post_touch(state, first_touch_at, archetype) == (
            kr_band.is_post_touch(state, first_touch_at, archetype)
        )
        assert us_band.touch_states_for(archetype) == kr_band.touch_states_for(archetype)

    @pytest.mark.parametrize("mark", [None, 0.0, float("nan"), 89.0, 90.0, 95.0, 98.0, 100.0, 105.0])
    @pytest.mark.parametrize(
        "state", ["WATCH", "APPROACH", "IN_BAND", "TRIGGERED", "RETEST_ARMED", "ABORTED"],
    )
    @pytest.mark.parametrize("invalidation_hit", [False, True])
    @pytest.mark.parametrize("force_at_edge", [False, True])
    @pytest.mark.parametrize("archetype", [None, "breakout", "pullback"])
    def test_decide_band_advance_matches_kr_on_the_full_grid(
        self, mark, state, invalidation_hit, force_at_edge, archetype,
    ):
        # 밴드 = plan_stop 90 < best 95 <= worst 100 (US: worst=leg1 · best=leg2)
        coords = {"band_best": 95.0, "band_worst": 100.0, "plan_stop": 90.0}
        us_guard = us_band.evaluate_setup_phase_guard(
            archetype=archetype, current_state=state,
        )
        kr_guard = kr_band.evaluate_setup_phase_guard(
            archetype=archetype, current_state=state,
        )
        features = {us_band.WB_LEVEL_GAP: 1.0 if mark == 98.0 else 0.0}
        mine = us_band.decide_band_advance(
            current_state=state, mark=mark, invalidation_hit=invalidation_hit,
            force_at_edge=force_at_edge, wait_features=features,
            wait_policy=us_band.US_WAIT_LEVEL_GAP_V1, phase_guard=us_guard, **coords,
        )
        theirs = kr_band.decide_band_advance(
            current_state=state, mark=mark, invalidation_hit=invalidation_hit,
            force_at_edge=force_at_edge, wait_features=features,
            wait_policy=kr_wait.WaitBetterPolicy(
                family=kr_wait.FAMILY_DEFAULT,
                signal_ids=(kr_wait.WB_LEVEL_GAP,), weights=(1.0,), thr=0.5,
            ),
            phase_guard=kr_guard, **coords,
        )
        assert (mine[0].value, mine[1]) == (theirs[0].value, theirs[1])

    @pytest.mark.parametrize("mark", [None, 94.0, 95.0, 95.2, 96.0, 100.0])
    @pytest.mark.parametrize("eps", [0.003, 0.02])
    def test_score_level_gap_matches_kr(self, mark, eps):
        assert us_band.score_level_gap(mark, 95.0, eps_frac=eps) == (
            kr_wait.score_level_gap(mark, 95.0, eps_frac=eps)
        )

    @pytest.mark.parametrize("features", [None, {}, {"WB-LEVEL-GAP": 0.4}, {"WB-LEVEL-GAP": 1.0}])
    @pytest.mark.parametrize("enabled", [True, False])
    def test_evaluate_wait_better_matches_kr(self, features, enabled):
        mine = us_band.evaluate_wait_better(
            features,
            us_band.UsWaitPolicy(
                family="X", signal_ids=(us_band.WB_LEVEL_GAP,), weights=(1.0,),
                thr=0.5, enabled=enabled,
            ),
        )
        theirs = kr_wait.evaluate_wait_better(
            features,
            kr_wait.WaitBetterPolicy(
                family="X", signal_ids=(kr_wait.WB_LEVEL_GAP,), weights=(1.0,),
                thr=0.5, enabled=enabled,
            ),
        )
        assert (mine.score, mine.wait_better, mine.loose_fill) == (
            theirs.score, theirs.wait_better, theirs.loose_fill
        )

    def test_us_policy_rejects_unknown_signal_ids_like_kr(self):
        with pytest.raises(ValueError, match="unknown wait signal id"):
            us_band.UsWaitPolicy(
                family="X", signal_ids=("WB-NOT-REAL",), weights=(1.0,), thr=0.5,
            )


class TestBranchTable:
    """US 분기표 — 상태 x 조건 → 즉시 / 대기 / 밴드활성 / 무효."""

    COORDS: ClassVar[dict[str, float]] = {
        "band_best": 95.0, "band_worst": 100.0, "plan_stop": 90.0,
    }

    def _decide(self, state, mark, *, archetype="pullback", wait_score=0.0, invalidation=False):
        guard = us_band.evaluate_setup_phase_guard(
            archetype=archetype, current_state=state,
        )
        return us_band.decide_band_advance(
            current_state=state, mark=mark, invalidation_hit=invalidation,
            wait_features={us_band.WB_LEVEL_GAP: wait_score},
            wait_policy=us_band.US_WAIT_LEVEL_GAP_V1, phase_guard=guard, **self.COORDS,
        )

    @pytest.mark.parametrize(
        ("state", "mark", "wait_score", "expected_action", "expected_reason"),
        [
            # 등록 직후(WATCH) — 밴드 위 = 판정 없음(지정가는 그대로 놓여 있다)
            ("WATCH", 105.0, 0.0, us_band.UsBandAction.NONE, None),
            # 밴드 접근 → 구간 진입 = 지정가 활성
            ("WATCH", 100.0, 0.0, us_band.UsBandAction.ENTER_BAND, "enter_band"),
            ("WATCH", 96.0, 1.0, us_band.UsBandAction.ENTER_BAND, "enter_band"),
            # 밴드 내 + 개선 여지 충분 = 대기 유지
            ("IN_BAND", 98.0, 1.0, us_band.UsBandAction.NONE, "wait_better"),
            # 밴드 내 + 개선 여지 부족 = 지금 체결
            ("IN_BAND", 98.0, 0.0, us_band.UsBandAction.LOOSE_FILL, "loose_fill"),
            ("IN_BAND", 95.0, 0.49, us_band.UsBandAction.LOOSE_FILL, "loose_fill"),
            # 스톱 관통 = 무효(우선순위 1 — 대기 점수와 무관)
            ("IN_BAND", 90.0, 1.0, us_band.UsBandAction.ABORT, "price_stop"),
            ("WATCH", 89.0, 1.0, us_band.UsBandAction.ABORT, "price_stop"),
        ],
    )
    def test_cells(self, state, mark, wait_score, expected_action, expected_reason):
        action, reason = self._decide(state, mark, wait_score=wait_score)
        assert (action, reason) == (expected_action, expected_reason)

    def test_invalidation_token_beats_everything(self):
        action, reason = self._decide("IN_BAND", 99.0, wait_score=1.0, invalidation=True)
        assert (action, reason) == (us_band.UsBandAction.ABORT, "invalidation")

    def test_force_at_edge_is_off_by_default_for_us(self):
        """US resting limit 계약: 밴드 위로 이탈해도 추격 매수하지 않는다(지정가가 남는다)."""
        assert self._decide("IN_BAND", 101.0)[0] is us_band.UsBandAction.NONE
        # KR 기본(force_at_edge=True)을 명시로 켜면 같은 입력이 FORCE 다 — 인자는 살아 있다.
        guard = us_band.evaluate_setup_phase_guard(
            archetype="pullback", current_state="IN_BAND",
        )
        assert us_band.decide_band_advance(
            current_state="IN_BAND", mark=101.0, force_at_edge=True,
            wait_policy=us_band.US_WAIT_OFF, phase_guard=guard, **self.COORDS,
        ) == (us_band.UsBandAction.FORCE, "force_at_edge")

    @pytest.mark.parametrize("archetype", ["breakout", "reclaim"])
    def test_upward_trigger_pre_touch_stop_breach_is_not_an_abort(self, archetype):
        """상방 트리거 셋업의 pre-touch 스톱 하회 = 정상 대기(KR DK-18 S3 규칙과 동형).

        **US 현행 시드에는 이 셀이 없다**(전 시드가 하방 터치 — us_catalog 가 기하와 어긋난 선언을
        막는다). 미래 ORB/PEAD 시드가 들어올 자리를 KR 과 같은 판정으로 미리 고정해 둔다.
        """
        assert self._decide("WATCH", 89.0, archetype=archetype)[0] is us_band.UsBandAction.NONE
        # 밴드를 경유한 뒤(post-touch = TRIGGERED)에는 archetype 무관하게 손절이다.
        assert self._decide("TRIGGERED", 89.0, archetype=archetype)[0] is us_band.UsBandAction.ABORT

    def test_downward_touch_pre_entry_stop_breach_aborts(self):
        """눌림 셋업(현행 US 시드 전건)의 pre-entry 스톱 하회 = 지지 붕괴 = 셋업 실패."""
        assert self._decide("WATCH", 89.0, archetype="pullback")[0] is us_band.UsBandAction.ABORT
        assert self._decide("IN_BAND", 89.0, archetype="pullback")[0] is us_band.UsBandAction.ABORT


class TestWaitThreshold:
    """ε 산출 — env 값이 곧 'ATR 배수 임계'가 되고, ATR 이 없으면 대기가 성립하지 않는다."""

    def test_eps_is_scaled_so_that_the_env_value_is_the_effective_atr_threshold(self):
        # gap_atr=0.3 · ATR=5.0 · band_best=100 → 실효 임계 dist = 1.5*eps = 0.3*5/100 = 1.5%
        resolved = us_band.level_gap_eps_frac(band_best=100.0, atr=5.0, gap_atr=0.3)
        assert resolved is not None
        eps, basis = resolved
        assert basis == "atr"
        assert eps == pytest.approx(0.2 * 5.0 / 100.0)
        # 임계 바로 아래/위에서 정책 판정이 갈린다(thr=0.5).
        below = us_band.evaluate_wait_better(
            {us_band.WB_LEVEL_GAP: us_band.score_level_gap(101.4, 100.0, eps_frac=eps)},
            us_band.US_WAIT_LEVEL_GAP_V1,
        )
        above = us_band.evaluate_wait_better(
            {us_band.WB_LEVEL_GAP: us_band.score_level_gap(101.6, 100.0, eps_frac=eps)},
            us_band.US_WAIT_LEVEL_GAP_V1,
        )
        assert not below.wait_better and above.wait_better

    @pytest.mark.parametrize(
        ("band_best", "atr"), [(100.0, None), (100.0, 0.0), (None, 5.0), (0.0, 5.0)],
    )
    def test_missing_atr_disables_waiting_instead_of_falling_back_to_a_price_percent(
        self, band_best, atr,
    ):
        assert us_band.level_gap_eps_frac(band_best=band_best, atr=atr, gap_atr=0.3) is None

    def test_non_positive_gap_atr_is_fail_loud(self):
        with pytest.raises(ValueError, match="gap_atr"):
            us_band.level_gap_eps_frac(band_best=100.0, atr=5.0, gap_atr=0.0)


class TestTransitionRecordContract:
    def _record(self, **overrides):
        kwargs = {
            "at_utc": "2026-09-02T17:48:39.529765+00:00",
            "trading_date": "2026-09-02",
            "scenario_id": "2026-09-02_JNJ_US-S02_52W_HIGH_PULLBACK",
            "symbol": "JNJ",
            "playbook": "SWING_PULLBACK_BUY",
            "style": "SWING",
            "archetype": "pullback",
            "from_state": us_band.US_BAND_WATCH,
            "to_state": us_band.US_BAND_IN_BAND,
            "reason": "enter_band",
            "intent": us_band.INTENT_IMMEDIATE,
            "mark": 274.64,
            "band_best": 275.13,
            "band_worst": 277.57,
            "entry1": 277.57,
            "entry2": 275.13,
            "stop": 265.55,
            "target": 295.0,
            "strategy_id": "US-S02_52W_HIGH_PULLBACK",
            "wait_score": None,
            "wait_ticks": 0,
            "wait_eps_basis": None,
            "invalidation_tokens": (),
            "invalidation_fired": (),
            "invalidation_unsupported": ("trend_structure_break",),
        }
        kwargs.update(overrides)
        return us_band.UsBandTransitionRecord(**kwargs)

    def test_to_dict_carries_the_kr_field_names_and_us_axes(self):
        row = self._record().to_dict()
        assert row["schema_version"] == "us_band_transition.v1"
        # KR band_transitions 와 같은 이름의 축(사후 대조 가능성)
        for key in (
            "at_utc", "trading_date", "scenario_id", "symbol", "playbook", "style",
            "archetype", "from_state", "to_state", "reason", "mark", "band_best",
            "band_worst", "entry1", "entry1_best", "entry2", "stop", "target",
            "invalidation_tokens", "invalidation_fired",
        ):
            assert key in row, key
        # US 고유 축
        assert row["intent"] == us_band.INTENT_IMMEDIATE
        assert row["market"] == "US"
        assert row["invalidation_unsupported"] == ["trend_structure_break"]
        # US leg1 은 점 지정가라 band best 는 leg2 가 준다(entry1_best 는 항상 None).
        assert row["entry1_best"] is None and row["entry2"] == 275.13

    def test_unknown_intent_or_state_is_fail_loud(self):
        with pytest.raises(ValueError, match="unknown band intent"):
            self._record(intent="MAYBE")
        with pytest.raises(ValueError, match="unknown band state"):
            self._record(to_state="SOMEWHERE")


def test_wait_policy_by_name_defaults_to_off_for_unknown_names():
    assert us_band.wait_policy_by_name("LEVEL_GAP_V1") is us_band.US_WAIT_LEVEL_GAP_V1
    assert us_band.wait_policy_by_name("OFF") is us_band.US_WAIT_OFF
    assert us_band.wait_policy_by_name(None) is us_band.US_WAIT_OFF
    assert us_band.wait_policy_by_name("NOT_A_POLICY") is us_band.US_WAIT_OFF
