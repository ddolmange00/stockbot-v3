"""W2-3/4/5 — 셋업 축(지평·무효화·구조 스톱) 계약 회귀 락.

DK-19 W2 감사(``C:/tmp/w2_scenario_audit/``, 9/4 KR 큐 479 시나리오)가 특정한 구조 결함 3종의
계약 테스트다. 각 절이 "무엇이 아팠나 → 무엇이 이제 참인가"를 1:1로 잠근다.

- **W2-3 지평 1축**: 좌표 6축이 4키에 분산 → 479건 전량 ``style=SWING`` 인데 107건의 실제 셋업은
  단타(TTL 120h) · 검색식이 씌운 단타 목표가 스윙 셋업 위에 얹힘(3건).
- **W2-4 무효화 재키잉**: 무효화 어휘가 thesis 키라 셋업과 무관 — VWAP 리클레임이 VWAP 상실을
  평가하지 않고, 눌림 셋업이 자기 지지존이 아닌 flat support 를 봤다.
- **W2-5 돌파 base_low**: 돌파 셋업의 stop floor 가 진입 앵커와 같은 레벨(resistance)이라 구조가
  ATR 배수 1개로 완전 대체됐다.
"""
from __future__ import annotations

from dataclasses import replace

import pytest
from trade.entry.band_advance import evaluate_setup_phase_guard
from trade.entry.scenario_intake import candidate_to_scenario
from trade.entry.scenario_queue import (
    ScenarioRecord,
    ScenarioState,
    project_candidate_from_scenario_records,
    scenario_phase_guard,
)
from trade.entry.watch.invalidation import (
    REASON_NO_STRUCTURE_REF,
    evaluate_invalidation,
    setup_structure_ref,
)
from trade.entry.watch.models import Archetype
from trade.shared.contracts.candidate_schema import (
    INVALIDATION_CONDITIONS,
    PLAYBOOKS,
    SLEEVES,
    STYLES,
    CandidateItem,
    EngineFamilyScores,
    KeyLevels,
)
from trade.strategy.matrix import (
    SCAN_PLAYBOOK_GRANTED,
    SCAN_PLAYBOOK_MISMATCH,
    SCAN_PLAYBOOK_PROVENANCE,
    SCAN_PLAYBOOK_UNKNOWN,
    classify_scan_playbook,
)
from trade.strategy.ranking.thesis_classifier import derive_playbook_invalidation
from trade.strategy.scenario_template import (
    T01_OPEN_UPSIDE,
    T08_SCALP,
    TARGET_NEAREST,
    TARGET_SESSION,
    coerce_target_policy_to_horizon,
    resolve_scenario_template,
)
from trade.strategy.strategy_spec import (
    HORIZON_DAY,
    HORIZON_SWING,
    STRATEGY_REGISTRY,
    derive_setup_invalidation,
    entry_style_label,
    resolve_horizon,
    resolve_sleeve,
    resolve_stop_source_level,
    resolve_strategy,
    select_primary_playbook,
)
from trade.strategy.trade_plan import (
    BREAKOUT_BASE_MAX_ATR,
    FLOOR_SOURCE_BASE_LOW,
    FLOOR_SOURCE_BASE_LOW_ABSENT,
    FLOOR_SOURCE_BASE_LOW_NO_INPUT,
    FLOOR_SOURCE_BASE_LOW_TOO_DEEP,
    FLOOR_SOURCE_DECLARED,
    breakout_base_max_atr,
    build_trade_plan,
    resolve_structure_stop_floor,
    resolve_target_policy,
)


# ── W2-3 지평 1축 ────────────────────────────────────────────────────────────
class TestHorizonAxis:
    def test_horizon_is_eod_flatten_for_every_registered_setup(self) -> None:
        """지평의 1차 출처는 ``eod_flatten`` 하나뿐 — 전 전략 전수."""
        assert STRATEGY_REGISTRY, "registry must not be empty"
        for spec in STRATEGY_REGISTRY:
            expected = HORIZON_DAY if spec.eod_flatten else HORIZON_SWING
            assert resolve_horizon(spec=spec) == expected
            for pb in spec.playbooks:
                assert resolve_horizon(pb) == expected
            assert entry_style_label(spec.strategy_id) == expected

    def test_horizon_domain_is_reused_style_vocabulary(self) -> None:
        """새 enum 0 — 지평 값은 STYLES, 슬리브는 SLEEVES 안에 있다."""
        assert {HORIZON_DAY, HORIZON_SWING} <= STYLES
        assert {resolve_sleeve(HORIZON_DAY), resolve_sleeve(HORIZON_SWING)} <= SLEEVES

    def test_sleeve_never_derives_core(self) -> None:
        """CORE 편입 경로는 원장이지 셋업 지평 파생이 아니다."""
        assert "CORE" in SLEEVES  # 어휘엔 있으나
        for horizon in (HORIZON_DAY, HORIZON_SWING, None, "CORE", "", "day"):
            assert resolve_sleeve(horizon) != "CORE"

    def test_unregistered_playbook_horizon_is_none_not_guessed(self) -> None:
        assert resolve_horizon("NO_SUCH_PLAYBOOK") is None
        assert resolve_horizon(None) is None
        assert resolve_sleeve(None) is None

    def test_intraday_setups_are_day_horizon(self) -> None:
        """9/4 실측 107건의 근본 — 단타 playbook 은 예외 없이 DAY 지평이다."""
        intraday = [pb for pb in PLAYBOOKS if pb.startswith("INTRADAY_")]
        assert intraday
        for pb in intraday:
            assert resolve_horizon(pb) == HORIZON_DAY

    def test_playbook_template_hint_matches_setup_horizon(self) -> None:
        """playbook 행 템플릿 힌트 == 셋업 지평(import-time 가드의 테스트 미러)."""
        for pb in sorted(PLAYBOOKS):
            tmpl = resolve_scenario_template(primary_playbook=pb)
            assert tmpl.style_hint == resolve_horizon(pb), pb


class TestHorizonBoundTargetPolicy:
    def test_session_close_target_is_coerced_off_swing_setups(self) -> None:
        """9/4 3건: SCREENER_DAY_SCALP_VOLATILITY(T08·session_close) x SWING_BREAKOUT 셋업."""
        tmpl = resolve_scenario_template(
            scan_strategy="SCREENER_DAY_SCALP_VOLATILITY",
            primary_playbook="SWING_BREAKOUT",
        )
        assert tmpl.target_policy == TARGET_SESSION  # 검색식이 씌운 단타 목표
        assert resolve_horizon("SWING_BREAKOUT") == HORIZON_SWING
        assert resolve_target_policy(tmpl, "breakout_retest", horizon=HORIZON_SWING) == (
            TARGET_NEAREST
        )

    def test_session_close_target_survives_on_day_setups(self) -> None:
        assert resolve_target_policy(T08_SCALP, "breakout_retest", horizon=HORIZON_DAY) == (
            TARGET_SESSION
        )

    def test_unknown_horizon_does_not_move_policy(self) -> None:
        """지평을 모른다는 이유로 정책을 흔들지 않는다(byte-identical 폴백)."""
        assert resolve_target_policy(T08_SCALP, "breakout_retest") == TARGET_SESSION
        assert coerce_target_policy_to_horizon(TARGET_SESSION, None) == (TARGET_SESSION, None)

    def test_non_horizon_bound_policies_untouched(self) -> None:
        for horizon in (HORIZON_DAY, HORIZON_SWING, None):
            assert coerce_target_policy_to_horizon(
                T01_OPEN_UPSIDE.target_policy, horizon
            ) == (T01_OPEN_UPSIDE.target_policy, None)


class TestScanPlaybookConsistency:
    def test_orb_label_on_swing_breakout_setup_is_mismatch(self) -> None:
        """9/4 19건 — 1차 라벨과 부착 셋업의 축이 다르다(판정이지 차단 아님)."""
        assert classify_scan_playbook("INTRADAY_ORB", "SWING_BREAKOUT") == (
            SCAN_PLAYBOOK_MISMATCH
        )

    def test_identity_row_is_granted(self) -> None:
        for pb in sorted(PLAYBOOKS):
            assert classify_scan_playbook(pb, pb) == SCAN_PLAYBOOK_GRANTED

    def test_screener_row_is_provenance_not_mismatch(self) -> None:
        assert classify_scan_playbook("SCREENER_THEME_LEADER", "SWING_BREAKOUT") == (
            SCAN_PLAYBOOK_PROVENANCE
        )

    def test_unknown_inputs_are_honest_unknown(self) -> None:
        assert classify_scan_playbook(None, "SWING_BREAKOUT") == SCAN_PLAYBOOK_UNKNOWN
        assert classify_scan_playbook("NOT_A_ROW", "SWING_BREAKOUT") == SCAN_PLAYBOOK_UNKNOWN
        assert classify_scan_playbook("SWING_BREAKOUT", None) == SCAN_PLAYBOOK_UNKNOWN


@pytest.mark.parametrize(
    ("playbook", "expected"),
    [
        ("INTRADAY_ORB", HORIZON_DAY),
        ("INTRADAY_VWAP_RECLAIM", HORIZON_DAY),
        ("INTRADAY_MOMENTUM_CHASE", HORIZON_DAY),
        ("INTRADAY_PULLBACK_RETEST", HORIZON_DAY),
        ("SWING_BREAKOUT", HORIZON_SWING),
        ("SWING_PULLBACK_BUY", HORIZON_SWING),
        ("SWING_TREND_FOLLOW", HORIZON_SWING),
        ("VALUE_PULLBACK_BUY", HORIZON_SWING),
        ("WYCKOFF_SPRING", HORIZON_SWING),
        ("EVENT_GAP_FILL", HORIZON_SWING),
        ("EVENT_CONTINUATION", HORIZON_SWING),
    ],
)
def test_horizon_table_pinned(playbook: str, expected: str) -> None:
    """전 playbook 지평 표를 값으로 핀(레지스트리 편집이 조용히 TTL 을 바꾸는 것을 차단)."""
    assert resolve_strategy(playbook) is not None
    assert resolve_horizon(playbook) == expected


# ── W2-4 무효화 재키잉 ───────────────────────────────────────────────────────
class TestSetupKeyedInvalidation:
    def test_every_setup_declares_its_own_invalidation(self) -> None:
        table = derive_setup_invalidation()
        assert set(table) == PLAYBOOKS
        for pb, tokens in table.items():
            assert tokens, pb
            assert set(tokens) <= INVALIDATION_CONDITIONS, pb
            assert len(set(tokens)) == len(tokens), pb

    def test_candidate_invalidation_comes_from_setup_not_thesis(self) -> None:
        """9/4 병: thesis 키라 셋업이 달라도 어휘가 같았다 — 이제 셋업이 소유한다."""
        setup = derive_setup_invalidation()
        for pb in sorted(PLAYBOOKS):
            _thesis, tokens = derive_playbook_invalidation(pb)
            assert tokens == setup[pb], pb

    def test_vwap_reclaim_setup_watches_vwap(self) -> None:
        """구 어휘는 리클레임 셋업에 support_break_intraday(flat support)를 물려 VWAP 을 안 봤다."""
        tokens = derive_setup_invalidation()["INTRADAY_VWAP_RECLAIM"]
        assert "vwap_loss_intraday" in tokens
        assert "support_break_intraday" not in tokens

    def test_pullback_setups_use_their_declared_zone_not_flat_support(self) -> None:
        for pb in ("SWING_PULLBACK_BUY", "INTRADAY_PULLBACK_RETEST", "VALUE_PULLBACK_BUY",
                   "WYCKOFF_SPRING"):
            tokens = derive_setup_invalidation()[pb]
            assert "structure_break_intraday" in tokens, pb
            assert "support_break_intraday" not in tokens, pb
            assert resolve_strategy(pb).stop_source == "support_zone_lo", pb

    def test_gap_fill_pullback_no_longer_carries_trigger_break(self) -> None:
        """PULLBACK archetype 에서 trigger_ref=entry1 이라 진입가 아래 = 정상 대기인데 무효화였다."""
        spec = resolve_strategy("EVENT_GAP_FILL")
        assert spec.archetype == "PULLBACK"
        assert "trigger_level_break_intraday" not in spec.invalidation

    def test_structure_break_only_where_the_level_sits_below_the_anchor(self) -> None:
        """구조 기준선이 트리거 레벨과 같으면 이 토큰은 진입 앵커에서 발화한다 → 선언 불가."""
        for spec in STRATEGY_REGISTRY:
            if "structure_break_intraday" not in spec.invalidation:
                continue
            anchored = spec.stop_source in {
                s.rsplit(".", 1)[-1] for s in spec.trigger_chain
            }
            assert not anchored or spec.stop_structure is not None, spec.strategy_id


class TestStructureBreakPhaseScoping:
    @staticmethod
    def _rec(archetype: str, state: ScenarioState) -> ScenarioRecord:
        item = CandidateItem(
            symbol="000001", rank=1,
            context_score=1.0, intraday_potential_score=1.0, swing_context_score=1.0,
            candidate_types=(), engine_family_scores=EngineFamilyScores(),
            allowed_playbooks=(),
            key_levels=KeyLevels(support=90.0, support_zone_lo=80.0, resistance=100.0),
            activation_required=(), risk_flags=(), engine_votes=(),
        )
        rec = ScenarioRecord(
            symbol="000001",
            playbook="SWING_BREAKOUT" if archetype == "breakout" else "SWING_PULLBACK_BUY",
            archetype=Archetype(archetype), entry1=100.0, stop=90.0, candidate_view=item,
        )
        return replace(rec, state=state)

    def test_upward_setup_suppresses_structure_break_pre_touch(self) -> None:
        guard = scenario_phase_guard(self._rec("breakout", ScenarioState.WATCH))
        assert "structure_break_intraday" in guard.suppressed_conditions
        assert "trigger_level_break_intraday" in guard.suppressed_conditions

    def test_post_touch_restores_it(self) -> None:
        guard = scenario_phase_guard(self._rec("breakout", ScenarioState.TRIGGERED))
        assert guard.suppressed_conditions == frozenset()

    def test_pullback_keeps_it_live_pre_touch(self) -> None:
        guard = scenario_phase_guard(self._rec("pullback", ScenarioState.WATCH))
        assert "structure_break_intraday" not in guard.suppressed_conditions

    def test_shared_judge_stays_byte_identical_for_us_parity(self) -> None:
        """공유 판정기는 US 이식본과 전 격자 파리티 락 대상 — KR 전용 토큰을 넣지 않는다."""
        for arch in ("breakout", "reclaim"):
            base = evaluate_setup_phase_guard(archetype=arch, current_state="WATCH")
            assert "structure_break_intraday" not in base.suppressed_conditions

    def test_suppression_is_monotone_never_removes(self) -> None:
        for arch in ("breakout", "pullback"):
            for state in (ScenarioState.WATCH, ScenarioState.IN_BAND, ScenarioState.TRIGGERED):
                rec = self._rec(arch, state)
                base = evaluate_setup_phase_guard(
                    archetype=rec.archetype.value,
                    current_state=rec.state.value,
                    first_touch_at=rec.first_touch_at,
                )
                assert base.suppressed_conditions <= scenario_phase_guard(
                    rec
                ).suppressed_conditions


class TestStructureBreakEvaluation:
    _KL = KeyLevels(support=90.0, support_zone_lo=80.0, resistance=100.0)

    def test_fires_on_the_setup_level_not_flat_support(self) -> None:
        """기준선 = 넘겨받은 구조 레벨(80). flat support(90)였다면 88 에서도 발화했을 것."""
        rep = evaluate_invalidation(
            ("structure_break_intraday",),
            price=88.0, key_levels=self._KL, structure_ref=80.0,
        )
        assert not rep.invalidated
        rep2 = evaluate_invalidation(
            ("structure_break_intraday",),
            price=79.0, key_levels=self._KL, structure_ref=80.0,
        )
        assert rep2.invalidated and rep2.fired == ("structure_break_intraday",)

    def test_missing_structure_ref_is_honest_skip_not_flat_fallback(self) -> None:
        rep = evaluate_invalidation(
            ("structure_break_intraday",),
            price=10.0, key_levels=self._KL, structure_ref=None,
        )
        assert not rep.invalidated
        assert rep.skipped == ("structure_break_intraday",)
        assert rep.verdicts[0].reason == REASON_NO_STRUCTURE_REF

    def test_setup_structure_ref_resolves_per_setup(self) -> None:
        """ORB 는 레인지 하단, 눌림은 지지존 하단 — 같은 key_levels 로도 값이 갈린다."""
        kl = KeyLevels(
            support=90.0, support_zone_lo=80.0, resistance=100.0,
            orb_high=100.0, orb_low=95.0,
        )
        assert setup_structure_ref(
            "INTRADAY_ORB", kl, entry_anchor=100.0, daily_atr=2.0,
        ) == 95.0
        assert setup_structure_ref(
            "SWING_PULLBACK_BUY", kl, entry_anchor=90.0, daily_atr=2.0,
        ) == 80.0
        assert setup_structure_ref(
            "NO_SUCH_PLAYBOOK", kl, entry_anchor=100.0, daily_atr=2.0,
        ) is None


# ── W2-5 돌파 base_low 구조 스톱 ─────────────────────────────────────────────
class TestBreakoutBaseLowStop:
    # 돌파 앵커 100 · 베이스(멀티TF confluence 지지) 92~95 · ATR 2.0.
    _KL = KeyLevels(
        resistance=100.0, prior_high=100.0,
        support=95.0, support_zone_lo=92.0, support_zone_hi=95.0,
    )

    def test_declared_stop_source_collapses_onto_the_entry_anchor(self) -> None:
        """전 상태 재현: 돌파 셋업의 선언 레벨은 진입 앵커 그 자체다(구조 정보량 0)."""
        spec = resolve_strategy("SWING_BREAKOUT")
        assert resolve_stop_source_level(spec, self._KL) == 100.0

    def test_base_low_floor_is_below_the_anchor(self) -> None:
        spec = resolve_strategy("SWING_BREAKOUT")
        floor, source = resolve_structure_stop_floor(
            spec, self._KL, entry_anchor=100.0, daily_atr=2.0,
        )
        assert source == FLOOR_SOURCE_BASE_LOW
        assert floor is not None and floor < 100.0

    def test_atr_floor_only_widens_never_tightens(self) -> None:
        """ATR 하한은 넓히기만 한다 — 구조가 더 깊으면 구조가 이긴다."""
        spec = resolve_strategy("SWING_BREAKOUT")
        floor, _ = resolve_structure_stop_floor(
            spec, self._KL, entry_anchor=100.0, daily_atr=2.0,
        )
        plan = build_trade_plan("SWING_BREAKOUT", self._KL, None, 2.0, price=100.0)
        assert plan.plan_stop is not None and floor is not None
        assert plan.plan_stop <= min(floor - 0.4 * 2.0, 100.0 - 1.0 * 2.0) + 1e-6

    def test_floor_above_the_rounded_anchor_still_gets_the_atr_floor(self) -> None:
        """9/4 실측 76/264(28.8%)의 근본: 진입 앵커는 호가 격자로 라운딩되는데 stop_source 레벨은
        원값이라 **floor 가 앵커보다 반 틱 위**가 되고, 종전 코드는 그 경우 ATR 하한을 통째로
        건너뛰어 스톱이 0.32~0.99 ATR 로 좁아졌다(p10 0.40 ATR). 하한은 넓히기만 하므로 이 분기를
        면제할 이유가 없다."""
        kl = KeyLevels(resistance=100.4, prior_high=100.4)  # 앵커는 100 으로 내림 → floor > entry
        floor, source = resolve_structure_stop_floor(
            resolve_strategy("SWING_BREAKOUT"), kl, entry_anchor=100.0, daily_atr=2.0,
        )
        assert source == FLOOR_SOURCE_BASE_LOW_ABSENT and floor == 100.4 > 100.0
        plan = build_trade_plan("SWING_BREAKOUT", kl, None, 2.0, price=100.0)
        assert plan.entry_anchor == 100.0 and plan.plan_stop is not None
        # 구 거동 = floor-0.4ATR = 99.6 → tick-down 99(0.5 ATR). 하한 적용 = 100-1.0ATR = 98.
        assert plan.plan_stop == 98.0

    def test_stop_no_longer_degenerates_to_zero_distance(self) -> None:
        """base_low 가 잡히는 정상 경로에서도 하한이 유지되는지(구조가 얕을 때 ATR 이 이긴다)."""
        kl = KeyLevels(resistance=100.6, prior_high=100.0, support=99.9)
        plan = build_trade_plan("INTRADAY_MOMENTUM_CHASE", kl, None, 2.0, price=100.0)
        assert plan.entry_anchor is not None and plan.plan_stop is not None
        assert (plan.entry_anchor - plan.plan_stop) >= 0.5 * 2.0 - 1e-6

    def test_base_too_deep_falls_back_with_a_named_reason(self) -> None:
        """베이스가 상한보다 깊으면 그것은 베이스가 아니다 — 조용히 쓰지 않고 사유를 남긴다."""
        deep = KeyLevels(
            resistance=100.0, prior_high=100.0,
            support=20.0, support_zone_lo=19.0, support_zone_hi=20.0,
        )
        spec = resolve_strategy("SWING_BREAKOUT")
        floor, source = resolve_structure_stop_floor(
            spec, deep, entry_anchor=100.0, daily_atr=2.0,
        )
        assert source == FLOOR_SOURCE_BASE_LOW_TOO_DEEP
        assert floor == 100.0

    def test_missing_inputs_fall_back_with_a_named_reason(self) -> None:
        spec = resolve_strategy("SWING_BREAKOUT")
        assert resolve_structure_stop_floor(spec, self._KL)[1] == FLOOR_SOURCE_BASE_LOW_NO_INPUT
        assert resolve_structure_stop_floor(
            spec, self._KL, entry_anchor=100.0, daily_atr=0.0,
        )[1] == FLOOR_SOURCE_BASE_LOW_NO_INPUT

    def test_non_declaring_setups_keep_the_declared_source(self) -> None:
        """S01/눌림 계열은 이미 앵커 아래 구조를 갖고 있다 — 무변경(byte-identical)."""
        kl = KeyLevels(
            orb_high=100.0, orb_low=95.0, support=95.0,
            support_zone_lo=92.0, support_zone_hi=95.0,
        )
        for pb in ("INTRADAY_ORB", "SWING_PULLBACK_BUY", "SWING_TREND_FOLLOW"):
            spec = resolve_strategy(pb)
            assert spec.stop_structure is None
            floor, source = resolve_structure_stop_floor(
                spec, kl, entry_anchor=100.0, daily_atr=2.0,
            )
            assert source == FLOOR_SOURCE_DECLARED
            assert floor == resolve_stop_source_level(spec, kl)

    def test_env_knob_moves_the_depth_cap(self, monkeypatch) -> None:
        monkeypatch.setenv("BREAKOUT_BASE_MAX_ATR", "0.5")
        spec = resolve_strategy("SWING_BREAKOUT")
        _floor, source = resolve_structure_stop_floor(
            spec, self._KL, entry_anchor=100.0, daily_atr=2.0,
        )
        assert source == FLOOR_SOURCE_BASE_LOW_TOO_DEEP
        monkeypatch.setenv("BREAKOUT_BASE_MAX_ATR", "not-a-number")
        assert breakout_base_max_atr() == BREAKOUT_BASE_MAX_ATR


class TestIntakeStampsTheHorizonAxis:
    """소비자 배선(§3-O): SSOT 를 만든 것으로 끝내지 않고 **레코드에 실제로 실리는지** 잠근다."""

    @staticmethod
    def _item(playbook: str, style: str | None) -> CandidateItem:
        return CandidateItem(
            symbol="000001", rank=1,
            context_score=1.0, intraday_potential_score=1.0, swing_context_score=1.0,
            candidate_types=(), engine_family_scores=EngineFamilyScores(),
            allowed_playbooks=(playbook,),
            key_levels=KeyLevels(
                support=90.0, resistance=100.0,
                support_zone_lo=88.0, support_zone_hi=90.0, support_zone_count=2,
            ),
            activation_required=(), risk_flags=(), engine_votes=(),
            style=style, scenario_entry=100.0, scenario_stop=90.0,
            scan_strategy="INTRADAY_ORB",
        )

    def test_record_style_and_sleeve_follow_the_setup_not_the_candidate(self) -> None:
        rec = candidate_to_scenario(self._item("INTRADAY_ORB", "SWING"))
        assert rec is not None
        assert rec.style == HORIZON_DAY and rec.sleeve == "DAY"
        swing = candidate_to_scenario(self._item("SWING_BREAKOUT", "DAY"))
        assert swing is not None
        assert swing.style == HORIZON_SWING and swing.sleeve == "SWING"

    def test_record_carries_the_scan_playbook_provenance(self) -> None:
        rec = candidate_to_scenario(self._item("SWING_BREAKOUT", "SWING"))
        assert rec is not None
        assert rec.scan_playbook_match == SCAN_PLAYBOOK_MISMATCH  # scan=ORB · setup=SWING_BREAKOUT

    def test_record_invalidation_comes_from_the_setup_table(self) -> None:
        rec = candidate_to_scenario(self._item("INTRADAY_ORB", "SWING"))
        assert rec is not None
        assert rec.invalidation == derive_setup_invalidation()["INTRADAY_ORB"]

    def test_projection_does_not_push_the_horizon_back_onto_the_candidate(self) -> None:
        """후보 ``style`` 은 런타임 primary 재유도 키다 — 지평을 덮으면 side_map 조회가 빗나간다."""
        item = self._item("INTRADAY_ORB", "SWING")
        rec = candidate_to_scenario(item)
        assert rec is not None and rec.style == HORIZON_DAY
        projected = project_candidate_from_scenario_records(rec, [rec])
        assert projected.style == "SWING"
        assert select_primary_playbook(
            projected.allowed_playbooks, style=projected.style,
        ) == rec.playbook

    def test_round_trip_is_backward_compatible(self) -> None:
        rec = candidate_to_scenario(self._item("SWING_BREAKOUT", "SWING"))
        assert rec is not None
        d = rec.to_dict()
        assert d["sleeve"] == "SWING" and "scan_playbook_match" in d
        assert ScenarioRecord.from_dict(d).sleeve == "SWING"
        legacy = {k: v for k, v in d.items() if k not in ("sleeve", "scan_playbook_match")}
        old = ScenarioRecord.from_dict(legacy)
        assert old.sleeve is None and old.scan_playbook_match is None
