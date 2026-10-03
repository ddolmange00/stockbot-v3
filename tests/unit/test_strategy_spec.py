"""flow/13 S00 P1 — StrategySpec 1급화: 레지스트리 계약·격리 스위치·전략 스탬프.

가드: ①9개 playbook 전부가 정확히 한 전략에 속함(카탈로그=스키마 드리프트 차단) ②archetype 이
watcher._PLAYBOOK_SPEC 과 일치(트리거 기하와 전략 선언의 발산 차단) ③STRATEGY_DISABLED 오타 =
boot fail-loud ④진입 veto conjunct 가 양 루프 소스에 존재(parity 핀) ⑤shadow 진입이 strategy_id
를 Position·D7·ENTRY_SNAPSHOT provenance 에 스탬프.
"""
from __future__ import annotations

import pytest

from stockbot.entry.watch.watcher import _PLAYBOOK_SPEC
from stockbot.shared.contracts.candidate_schema import (
    PLAYBOOKS,
)
from stockbot.strategies.strategy_spec import (
    STRATEGY_REGISTRY,
    StrategySpec,
    parse_disabled_strategies,
    resolve_strategy,
    select_primary_playbook,
    strategy_disabled,
)

# 로컬 _pos(strategy_id) 는 Position 팩토리 → 이름 충돌 회피로 shadow 헬퍼는 _shadow_pos 로 별칭 import.


# ----------------------------------------------------------------- 레지스트리 계약
def test_registry_covers_every_playbook_exactly_once():
    seen: list[str] = []
    for spec in STRATEGY_REGISTRY:
        seen.extend(spec.playbooks)
    assert sorted(seen) == sorted(PLAYBOOKS)  # 전부 + 중복 0


def test_registry_archetype_matches_watcher_spec():
    # 전략 선언의 archetype 은 watcher 트리거 기하(archetype)와 발산하면 안 된다(드리프트 가드).
    for spec in STRATEGY_REGISTRY:
        for pb in spec.playbooks:
            watcher_archetype = _PLAYBOOK_SPEC[pb][0]
            assert str(watcher_archetype.value).upper() == spec.archetype.lower().upper(), (
                f"{spec.strategy_id}:{pb} archetype {spec.archetype} != watcher {watcher_archetype}"
            )


def test_all_strategies_enabled_by_default():
    # 대표님 2026-07-02: enabled=true 기본(default-off 금지). false 는 격리·수리 중에만.
    assert all(spec.enabled for spec in STRATEGY_REGISTRY)


def test_spec_rejects_unknown_playbook_and_archetype():
    with pytest.raises(ValueError):
        StrategySpec("SX_bad", ("NOT_A_PLAYBOOK",), "BREAKOUT", "breakout_momentum_long",
                     situation="breakout_retest")
    with pytest.raises(ValueError):
        StrategySpec("SX_bad", ("SWING_BREAKOUT",), "SIDEWAYS", "breakout_momentum_long",
                     situation="breakout_retest")


def test_spec_rejects_unknown_situation():
    with pytest.raises(ValueError):
        StrategySpec("SX_bad", ("SWING_BREAKOUT",), "BREAKOUT", "breakout_momentum_long",
                     situation="NOT_A_SITUATION")


def test_resolve_strategy():
    assert resolve_strategy("SWING_BREAKOUT").strategy_id == "S04_swing_breakout"
    assert resolve_strategy("SWING_PULLBACK_BUY").strategy_id == "S03s_pullback_swing"
    assert resolve_strategy("UNKNOWN_PB") is None


def test_every_registered_setup_is_swing_horizon():
    """STR-3(2026-09-15): 단타 4행과 ``eod_flatten`` 필드가 삭제됐다 — 전 셋업이 스윙 지평."""
    from stockbot.strategies.strategy_spec import (
        HORIZON_SWING,
        STRATEGY_REGISTRY,
        resolve_horizon,
    )

    assert {s.strategy_id for s in STRATEGY_REGISTRY} == {
        "S03s_pullback_swing", "S04_swing_breakout", "S06_trend_follow", "S07_gap_fill",
        "S08_event_continuation", "S09_crr_dip_buy", "S10_wyckoff_spring",
    }
    for spec in STRATEGY_REGISTRY:
        assert not hasattr(spec, "eod_flatten")
        assert resolve_horizon(spec=spec) == HORIZON_SWING


# ----------------------------------------------------------------- 격리 스위치
def test_parse_disabled_empty_and_valid():
    assert parse_disabled_strategies(None) == frozenset()
    assert parse_disabled_strategies("") == frozenset()
    assert parse_disabled_strategies(" S06_trend_follow , S07_gap_fill ") == frozenset(
        {"S06_trend_follow", "S07_gap_fill"}
    )


def test_parse_disabled_unknown_id_fails_loud():
    with pytest.raises(ValueError, match="unknown strategy ids"):
        parse_disabled_strategies("S99_typo")


def test_strategy_disabled_primary_only():
    disabled = frozenset({"S04_swing_breakout"})
    assert strategy_disabled(("SWING_BREAKOUT",), disabled, style=None) == "S04_swing_breakout"
    # primary 가 아닌 뒤쪽 playbook 은 판정에 안 쓰임(watcher primary 규약과 동일)
    assert strategy_disabled(
        ("SWING_PULLBACK_BUY", "SWING_BREAKOUT"), disabled, style=None,
    ) is None
    assert strategy_disabled(("SWING_BREAKOUT",), frozenset(), style=None) is None
    assert strategy_disabled((), disabled, style=None) is None


def test_strategy_disabled_style_swing_selects_swing_primary():
    # F2(§9.2): style=SWING 후보는 지평-aware primary(첫 SWING_*)로 격리 판정.
    order = ("EVENT_CONTINUATION", "SWING_BREAKOUT")
    assert strategy_disabled(
        order, frozenset({"S04_swing_breakout"}), style="SWING",
    ) == "S04_swing_breakout"
    # style=SWING 이면 [0]의 전략(S08)은 격리 대상이 아니다(primary 가 SWING_BREAKOUT 이므로)
    assert strategy_disabled(order, frozenset({"S08_event_continuation"}), style="SWING") is None
    # style=None 이면 기존 [0] 규약(byte-identical)
    assert strategy_disabled(
        order, frozenset({"S08_event_continuation"}), style=None,
    ) == "S08_event_continuation"


# ----------------------------------------------------------------- F2 sleeve-aware primary (§9.1/9.3)
def test_select_primary_playbook_branch_table():
    # §9.3 분기표 전 케이스
    assert select_primary_playbook([], style="SWING") is None
    assert select_primary_playbook([], style=None) is None
    # 단일 [X]·style 무관 → X (byte-identical 핀)
    assert select_primary_playbook(["SWING_BREAKOUT"], style="SWING") == "SWING_BREAKOUT"
    assert select_primary_playbook(["SWING_BREAKOUT"], style=None) == "SWING_BREAKOUT"
    assert select_primary_playbook(["SWING_BREAKOUT"], style="SWING") == "SWING_BREAKOUT"
    # style=None·복수 → [0] (현행 동일 핀)
    assert select_primary_playbook(
        ["EVENT_CONTINUATION", "SWING_BREAKOUT"], style=None) == "EVENT_CONTINUATION"
    # style=SWING·[EVENT_CONTINUATION, SWING_BREAKOUT] → 첫 SWING_* = SWING_BREAKOUT
    _sel = select_primary_playbook(["EVENT_CONTINUATION", "SWING_BREAKOUT"], style="SWING")
    assert _sel == "SWING_BREAKOUT"
    assert resolve_strategy(_sel).strategy_id == "S04_swing_breakout"
    # style=SWING·SWING_* 부재 → [0] fallback (honest)
    assert select_primary_playbook(["EVENT_CONTINUATION"], style="SWING") == "EVENT_CONTINUATION"
    # style=SWING·[SWING_PULLBACK_BUY, SWING_PULLBACK_BUY] → SWING_PULLBACK_BUY (리스트 순서 유지)
    assert select_primary_playbook(
        ["SWING_PULLBACK_BUY", "SWING_PULLBACK_BUY"], style="SWING"
    ) == "SWING_PULLBACK_BUY"


# ----------------------------------------------------------------- P4 전략별 관리 차등 훅


# ----------------------------------------------------------------- S0D-D0: 구조 스톱 훅
def test_stop_source_validation_and_registry():
    from stockbot.strategies.strategy_spec import resolve_strategy

    # S0D Phase0 P0-1: 전 전략 stop_source 배선 — SWING_BREAKOUT 은 resistance(돌파레벨 재이탈).
    assert resolve_strategy("SWING_BREAKOUT").stop_source == "resistance"
    assert resolve_strategy("SWING_PULLBACK_BUY").stop_source == "support_zone_lo"
    # 전 전략이 stop_source 를 선언(None 폴백 = tier-ATR 22~44% 과대 제거).
    from stockbot.strategies.strategy_spec import STRATEGY_REGISTRY
    assert all(s.stop_source is not None for s in STRATEGY_REGISTRY)
    # 미등록 필드명 = boot fail-loud
    with pytest.raises(ValueError, match="stop_source"):
        StrategySpec("SX", ("SWING_BREAKOUT",), "BREAKOUT", "breakout_momentum_long",
                     situation="breakout_retest", stop_source="not_a_field")


def test_resolve_stop_source_level():
    from stockbot.shared.contracts.candidate_schema import KeyLevels
    from stockbot.strategies.strategy_spec import resolve_stop_source_level, resolve_strategy

    spec = resolve_strategy("SWING_PULLBACK_BUY")  # stop_source=support_zone_lo
    kl = KeyLevels(support_zone_lo=70000.0, support_zone_hi=72000.0, support_zone_count=2)
    assert resolve_stop_source_level(spec, kl) == 70000.0
    # 레벨 부재 → None
    assert resolve_stop_source_level(spec, KeyLevels(support=72000.0)) is None
    # spec None → None
    assert resolve_stop_source_level(None, kl) is None
    # 비유한/<=0 레벨 → None
    assert resolve_stop_source_level(spec, KeyLevels(support_zone_lo=0.0)) is None
    assert resolve_stop_source_level(spec, KeyLevels(support_zone_lo=float("nan"))) is None


# STR-3(2026-09-15): 단타xdaily-scale 후보에 ``intraday_swing_low`` 를 우선하던
# ``intraday_stop_override`` 는 게이트(``eod_flatten``)와 함께 삭제됐다 —
# ``resolve_stop_source_level`` 은 이제 선언된 ``stop_source`` 하나만 읽는다(위 테스트가 그것을 잠근다).


# ------------------------------------------------------------- R2: 분산 테이블 흡수 — 동결 리터럴 pin
# R2 검수 S3-1: 치환 후 소비 모듈의 테이블은 파생 호출이라 "파생==모듈" 비교는 자기비교(tautology).
# 진짜 회귀 가드 = 치환 이전 HEAD 리터럴을 여기 **동결 복사**해 파생 결과를 pin(값이 바뀌면 여기서 실패).
_FROZEN_WATCHER_SPEC = {
    "SWING_BREAKOUT": ("BREAKOUT", ("resistance", "prior_high")),
    "EVENT_CONTINUATION": ("BREAKOUT", ("resistance", "prior_high")),
    "SWING_PULLBACK_BUY": ("PULLBACK", ("support",)),
    "VALUE_PULLBACK_BUY": ("PULLBACK", ("support",)),  # S09 CRR 하락추세 저점매수
    "WYCKOFF_SPRING": ("PULLBACK", ("support",)),  # S10 배치2 레인지 거짓이탈+리클레임
    "SWING_TREND_FOLLOW": ("PULLBACK", ("support",)),
    # W3-1(2026-07-17): premarket_low de-declared → support-only(라이브 provider 09:00~ 페이지백이라
    # 프리마켓 봉 미fetch = premarket_low 구조적 None·이전 체인은 support 로 폴백해 이미 byte-identical).
    "EVENT_GAP_FILL": ("PULLBACK", ("support",)),
}
_FROZEN_SCENARIO_GEOMETRY = {
    "SWING_BREAKOUT": ("breakout", ("resistance", "prior_high")),
    "EVENT_CONTINUATION": ("breakout", ("resistance", "prior_high")),
    "SWING_PULLBACK_BUY": ("pullback", ("support",)),
    "VALUE_PULLBACK_BUY": ("pullback", ("support",)),  # S09 CRR
    "WYCKOFF_SPRING": ("pullback", ("support",)),  # S10 배치2
    "SWING_TREND_FOLLOW": ("pullback", ("support",)),
    # W3-1(2026-07-17): premarket_low de-declared → support-only(위 _FROZEN_WATCHER_SPEC 사유 동일).
    "EVENT_GAP_FILL": ("pullback", ("support",)),
}
_FROZEN_ACTIVATION_BY_PLAYBOOK = {
    "SWING_BREAKOUT": ("level_respect", "rvol_confirm"),
    "SWING_PULLBACK_BUY": ("level_respect",),
    "VALUE_PULLBACK_BUY": ("level_respect",),  # S09 CRR
    "WYCKOFF_SPRING": ("level_respect",),  # S10 배치2
    "SWING_TREND_FOLLOW": (),
    "EVENT_GAP_FILL": ("vwap_control",),
    "EVENT_CONTINUATION": ("catalyst_confirm", "rvol_confirm"),
}


def test_derive_watcher_spec_equals_frozen_literal():
    from stockbot.entry.watch.watcher import _PLAYBOOK_SPEC
    from stockbot.strategies.strategy_spec import derive_watcher_spec

    assert derive_watcher_spec() == _FROZEN_WATCHER_SPEC
    # 소비 모듈(enum 변환 후)도 동결 리터럴과 정합 — 파생→소비 왕복 anchor
    assert {
        pb: (arch.name, chain) for pb, (arch, chain) in _PLAYBOOK_SPEC.items()
    } == _FROZEN_WATCHER_SPEC


def test_derive_scenario_geometry_equals_frozen_literal():
    from stockbot.scenario.thesis_classifier import _SCENARIO_GEOMETRY
    from stockbot.strategies.strategy_spec import derive_scenario_geometry

    assert derive_scenario_geometry() == _FROZEN_SCENARIO_GEOMETRY
    assert _SCENARIO_GEOMETRY == _FROZEN_SCENARIO_GEOMETRY


def test_derive_activation_by_playbook_equals_frozen_literal():
    from stockbot.entry.activation.activation_policy import DEFAULT_ACTIVATION_POLICY
    from stockbot.strategies.strategy_spec import derive_activation_by_playbook

    assert derive_activation_by_playbook() == _FROZEN_ACTIVATION_BY_PLAYBOOK
    assert DEFAULT_ACTIVATION_POLICY.by_playbook == _FROZEN_ACTIVATION_BY_PLAYBOOK


# ------------------------------------------------------------- R1-③ F9: thesis 매핑 파생 흡수 (동결 pin)
# 치환 이전 HEAD `_PLAYBOOK_THESIS`(thesis_classifier.py:34-44) 리터럴 동결 복사 — 파생 결과를 pin
# (값이 바뀌면 여기서 실패). 소비 모듈 dict 는 치환 후 파생 호출이라 FROZEN 과 왕복 anchor 비교.
_FROZEN_PLAYBOOK_THESIS = {
    "SWING_PULLBACK_BUY": "pullback_to_support_long",
    "VALUE_PULLBACK_BUY": "oversold_reversion_long",  # S09 CRR (반전 논지 — reversion.py:22 정합)
    "WYCKOFF_SPRING": "oversold_reversion_long",  # S10 배치2 (레인지 저점 반전 — S09 동일 계열)
    "SWING_BREAKOUT": "breakout_momentum_long",
    "SWING_TREND_FOLLOW": "trend_follow_long",
    "EVENT_GAP_FILL": "gap_continuation_long",
    "EVENT_CONTINUATION": "event_catalyst_long",
}


def test_derive_playbook_thesis_equals_frozen_literal():
    from stockbot.scenario.thesis_classifier import _PLAYBOOK_THESIS
    from stockbot.strategies.strategy_spec import derive_playbook_thesis

    assert derive_playbook_thesis() == _FROZEN_PLAYBOOK_THESIS
    # 소비 모듈(파생 치환 후) 왕복 anchor — 자기비교(tautology) 아닌 동결 리터럴 대조
    assert _PLAYBOOK_THESIS == _FROZEN_PLAYBOOK_THESIS


# ----------------------------------------------------------------- S04 manage prior (R1-② 첫 실값, 2026-07-05)
def test_s04_manage_override_registered():
    # 근거 = flow/13_strategies/S04_swing_breakout/research/01_manage_priors.md (값은 미검증 prior —
    # shadow cohort 조정 대상·원칙 G). 이 핀 = "레지스트리 선언이 곧 전략 SSOT" 동결.
    spec = resolve_strategy("SWING_BREAKOUT")
    assert spec.strategy_id == "S04_swing_breakout"
    # manage = **선언한 필드만** 담은 dict(기본값 대조로 선언 여부를 추론하지 않는다).
    assert dict(spec.manage) == {
        "tp1_r": 1.0, "tp1_fraction": 0.25, "tp2_r": 3.0, "tp2_fraction": 0.33, "trail_r": 2.0,
    }
    # 등급 배수는 글로벌 유지(연구: 등급차 확대 실증 없음·레짐 감쇠는 ContextMult 별도 체인)
    assert spec.grade_risk_mult is None
    # byte-identical 핀: manage 실값 = S03s·S04·S06·S07·S09·S10(6개) — others 1(S08)은 글로벌 관리
    # (None). S08 = 유형 분기 미확정이라 의도적 무주입(사문 방지·plan 참조).
    from stockbot.strategies.strategy_spec import resolve_strategy_id as _rid
    others = [s for s in STRATEGY_REGISTRY
              if s.strategy_id not in ("S04_swing_breakout", "S03s_pullback_swing",
                                       "S06_trend_follow", "S07_gap_fill", "S09_crr_dip_buy",
                                       "S10_wyckoff_spring")]
    assert len(others) == 1
    assert all(s.manage is None for s in others)
    assert _rid("S08_event_continuation").manage is None




def test_spec_grade_risk_mult_validation_fail_loud():
    # 잠재 결함 폐쇄(2026-07-05 내부조사): override 는 ConvictionParams 의 A>=B>=C 단조 검증 밖이었음.
    import pytest

    with pytest.raises(ValueError, match="monotonic"):
        StrategySpec("S98_t", ("SWING_BREAKOUT",), "BREAKOUT", "breakout_momentum_long",
                     situation="breakout_retest", grade_risk_mult={"A": 0.5, "B": 1.0})
    with pytest.raises(ValueError, match="keys"):
        StrategySpec("S98_t", ("SWING_BREAKOUT",), "BREAKOUT", "breakout_momentum_long",
                     situation="breakout_retest", grade_risk_mult={"D": 1.0})
    with pytest.raises(ValueError, match="finite"):
        StrategySpec("S98_t", ("SWING_BREAKOUT",), "BREAKOUT", "breakout_momentum_long",
                     situation="breakout_retest", grade_risk_mult={"A": 0.0})
    # 부분 dict(명시 키끼리 단조 충족)는 합법 — 나머지 등급은 공통 폴백(conviction 계약)
    ok = StrategySpec("S98_t", ("SWING_BREAKOUT",), "BREAKOUT", "breakout_momentum_long",
                      situation="breakout_retest", grade_risk_mult={"A": 2.0, "C": 0.4})
    assert ok.grade_risk_mult == {"A": 2.0, "C": 0.4}


def test_spec_manage_tp_ladder_cross_validation():
    import pytest

    with pytest.raises(ValueError, match="tp2_r"):
        StrategySpec(
            "S98_t", ("SWING_BREAKOUT",), "BREAKOUT", "breakout_momentum_long",
            situation="breakout_retest",
            manage={"tp1_r": 2.0, "tp1_fraction": 0.4, "tp2_r": 2.0,
                    "tp2_fraction": 0.5, "trail_r": 1.0},
        )
    # 미선언 필드는 **기본값**으로 채워 교차 제약을 판정한다(tp2 기본 2.0 <= 선언 tp1 2.5).
    with pytest.raises(ValueError, match="tp2_r"):
        StrategySpec(
            "S98_t", ("SWING_BREAKOUT",), "BREAKOUT", "breakout_momentum_long",
            situation="breakout_retest", manage={"tp1_r": 2.5},
        )
    # 오타 키는 침묵 무효가 아니라 boot fail-loud.
    with pytest.raises(ValueError, match="unknown ManageParams fields"):
        StrategySpec(
            "S98_t", ("SWING_BREAKOUT",), "BREAKOUT", "breakout_momentum_long",
            situation="breakout_retest", manage={"tp1_rr": 1.0},
        )


# STR-3(2026-09-15): S02_vwap_reclaim·S05_momentum_chase prior 테스트는 그 전략 행과 함께 삭제됐다.




# ----------------------------------------------------------------- S06 manage/stop_source prior
def test_s06_prior_runner_preserving_interpolated():
    from stockbot.shared.contracts.candidate_schema import KeyLevels
    from stockbot.strategies.strategy_spec import resolve_stop_source_level

    spec = resolve_strategy("SWING_TREND_FOLLOW")
    assert spec.strategy_id == "S06_trend_follow"
    assert dict(spec.manage) == {
        "tp1_r": 1.0, "tp1_fraction": 0.25, "tp2_r": 2.5, "tp2_fraction": 0.4, "trail_r": 1.5,
    }
    # S0D Phase0 P0-1: stop_source="support"(surge_low). 2026-07-05 '~0.4ATR 초근접' 자가반증은
    # Phase0 의 STOP_MIN_ATR floor(최소거리 1.0*ATR 보장)로 해소 → support 배선 채택.
    assert spec.stop_source == "support"
    assert resolve_stop_source_level(spec, KeyLevels(support=9_500.0)) == 9_500.0
    assert spec.grade_risk_mult is None


# ----------------------------------------------------------------- S07 manage prior (R1-②, 2026-07-05)
def test_s07_prior_thin_half_scale():
    """지속형 갭 회복(gap_continuation) — 표본 0이라 얇은 차등만(tp1 절반 익절). 근거 =
    flow/13_strategies/S07_gap_fill/research/01_manage_priors.md (미검증 prior — shadow 조정)."""
    spec = resolve_strategy("EVENT_GAP_FILL")
    assert spec.strategy_id == "S07_gap_fill"
    assert dict(spec.manage) == {
        "tp1_r": 1.0, "tp1_fraction": 0.5, "tp2_r": 2.0, "tp2_fraction": 0.5, "trail_r": 1.0,
    }
    # S0D Phase0 P0-1: stop_source="support"(premarket_low 미생산 → trigger 실질 폴백 support = stop).
    assert spec.stop_source == "support"
    assert spec.grade_risk_mult is None
