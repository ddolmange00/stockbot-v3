"""US 시드 레지스트리(us_trade/strategy/us_catalog.py) 단위 테스트 — DK-18 S7 A7 지평 슬리브 축.

계약: ①모든 시드는 지평 슬리브를 **명시 선언**한다(추론 금지·미선언 fail-loud) ②어휘는 shared
``candidate_schema.SLEEVES`` 부분집합이다 ③슬리브 선언 revision 은 geometry 튜닝에는 불변이고
지평 재선언에만 반응한다(성과 리더의 재귀속 감지 기준).
"""
from __future__ import annotations

import dataclasses

import pytest

from stockbot.shared.contracts.candidate_schema import SLEEVES
from stockbot.strategies.us_catalog import (
    US_INVALIDATION_ANCHORS,
    US_LEDGER_SLEEVES,
    US_SEED_SLEEVES,
    US_SLEEVE_BY_STRATEGY_ID,
    US_SLEEVE_DECLARATION_REVISION,
    US_STRATEGY_SEEDS,
    UsStrategySeed,
    match_seed,
    seed_sleeve,
    sleeve_declaration_revision,
    strategy_sleeve_revision,
)


def _seed(strategy_id: str = "US-TEST", **overrides) -> UsStrategySeed:
    kwargs = {
        "strategy_id": strategy_id,
        "playbook": "EVENT_CONTINUATION",
        "match_types": frozenset({"GAP_FOLLOW"}),
        "leg1_offset_range": 0.1,
        "leg2_depth_range": 0.4,
        "stop_buffer_range": 0.2,
        "target_r": 2.0,
        "time_stop_sessions": 2,
        "sleeve": "DAY",
    }
    kwargs.update(overrides)
    return UsStrategySeed(**kwargs)


def test_every_registered_seed_declares_a_horizon_sleeve():
    """시드 4종이 실제로 선언한 지평. 값이 바뀌면(또는 시드가 늘면) 여기서 red 가 난다."""
    assert US_SLEEVE_BY_STRATEGY_ID == {
        "US-S01_GAP_CONTINUATION": "DAY",     # time_stop_sessions=2 · intraday(GAP_FOLLOW) 코호트
        "US-S04_VOLUME_SURGE": "DAY",         # time_stop_sessions=2 · intraday(INTRADAY_MOMENTUM)
        "US-S02_52W_HIGH_PULLBACK": "SWING",  # time_stop_sessions=8 · swing 코호트
        # U-C: 생성 조건이 전부 **완료 일봉 사실**(RVOL_20·완료 종가수익률)이라 당일 사건이 아니다
        # → DAY 선언 금지. time_stop_sessions=4 = S01/S04(2)와 S02(8)의 기하 중간.
        "US-S05_EVENT_CONTINUATION": "SWING",
    }
    # 선언과 실제 지평 필드가 어긋나지 않는지 교차 확인(단타가 8세션을 들고 있으면 red).
    by_id = {seed.strategy_id: seed for seed in US_STRATEGY_SEEDS}
    assert by_id["US-S01_GAP_CONTINUATION"].time_stop_sessions == 2
    assert by_id["US-S04_VOLUME_SURGE"].time_stop_sessions == 2
    assert by_id["US-S02_52W_HIGH_PULLBACK"].time_stop_sessions == 8
    assert by_id["US-S05_EVENT_CONTINUATION"].time_stop_sessions == 4


def test_seed_without_sleeve_declaration_fails_loud():
    """지평 미선언 시드는 만들어지지 않는다(기본값으로 조용히 채우지 않는다)."""
    kwargs = {
        "strategy_id": "US-NO-SLEEVE",
        "playbook": "EVENT_CONTINUATION",
        "match_types": frozenset({"GAP_FOLLOW"}),
        "leg1_offset_range": 0.1,
        "leg2_depth_range": 0.4,
        "stop_buffer_range": 0.2,
        "target_r": 2.0,
        "time_stop_sessions": 2,
    }
    with pytest.raises(TypeError, match="sleeve"):
        UsStrategySeed(**kwargs)


def test_unknown_or_unsupported_sleeve_value_is_rejected():
    """오타(소문자)와 US 미지원 슬리브(CORE)를 모두 거부한다."""
    with pytest.raises(ValueError, match="sleeve 'day'"):
        _seed(sleeve="day")
    # CORE = 장기 모아가기 자본 버킷. 미장에는 코어 체결 장부가 없어 성과가 측정 불가 행으로
    # 흘러가므로 선언 자체를 막는다(성과 리더의 CORE 행 = UNSUPPORTED).
    with pytest.raises(ValueError, match="sleeve 'CORE'"):
        _seed(sleeve="CORE")


def test_seed_sleeve_lookup_never_guesses():
    assert seed_sleeve("US-S02_52W_HIGH_PULLBACK") == "SWING"
    assert seed_sleeve("S01") is None          # 구 KR 형식 id(US live 격리 원장 실존) → 추정 금지
    assert seed_sleeve("no_such_strategy") is None
    assert seed_sleeve(None) is None


def test_sleeve_vocabulary_is_a_subset_of_the_shared_contract():
    """어휘 SSOT = candidate_schema.SLEEVES. **시드**가 선언할 수 있는 것은 DAY/SWING 뿐이다."""
    assert US_SEED_SLEEVES <= SLEEVES
    assert {"DAY", "SWING"} == US_SEED_SLEEVES
    assert "CORE" in SLEEVES and "CORE" not in US_SEED_SLEEVES


def test_core_is_a_ledger_sleeve_but_never_a_seed_sleeve():
    """W7: CORE 장부는 생겼지만(원장 축) **시드**는 여전히 CORE 를 선언할 수 없다.

    구 금지 사유("US 에 코어 체결 장부가 없다")는 소멸했다. 금지는 더 강한 사유로 남는다: CORE 는
    시드 경로(후보→시나리오→사다리→스톱→1R)를 하나도 타지 않는 별도 원장이라, 시드가 CORE 를
    선언하면 스톱 기반 시나리오 청산이 성과 리더의 CORE 행으로 흘러들어 그 행이 두 원장에서 값을
    받는다(같은 사실의 출처가 둘).
    """
    assert US_LEDGER_SLEEVES == {"DAY", "SWING", "CORE"} <= SLEEVES
    assert US_SEED_SLEEVES < US_LEDGER_SLEEVES
    with pytest.raises(ValueError, match="sleeve 'CORE'"):
        _seed(sleeve="CORE")


def test_strategy_sleeve_revision_does_not_rotate_when_a_seed_is_added():
    """DK-18 U-C 결함의 재현 → 수리 잠금.

    (결함) 맵 **전체** 지문은 기존 시드의 지평을 하나도 바꾸지 않고 새 시드를 추가하기만 해도
    회전한다 → 성과 리더가 과거 표본 전부를 SLEEVE_REVISION_MISMATCH 로 격리한다(축이 죽는다).
    (수리) 귀속 게이트가 쓰는 값은 **전략 1건**의 지문이라 그 전략의 지평 재선언에만 반응한다.
    """
    added = (*US_STRATEGY_SEEDS, _seed("US-S99_NEW", sleeve="DAY"))

    # 결함의 재현: 맵 전체 지문은 시드 추가만으로 회전한다(그래서 게이트로 쓰지 않는다).
    assert sleeve_declaration_revision(added) != US_SLEEVE_DECLARATION_REVISION

    # 수리: 기존 전략들의 지문은 시드가 늘어도 한 글자도 바뀌지 않는다.
    before = {s.strategy_id: strategy_sleeve_revision(s.strategy_id) for s in US_STRATEGY_SEEDS}
    assert all(v is not None and v.startswith("us-sleeve1-") for v in before.values())
    assert before == {
        s.strategy_id: strategy_sleeve_revision(s.strategy_id) for s in US_STRATEGY_SEEDS
    }
    # 지평이 다른 두 전략은 서로 다른 지문을 갖는다(전략별 격리가 실효한다).
    day = next(s for s in US_STRATEGY_SEEDS if s.sleeve == "DAY")
    swing = next(s for s in US_STRATEGY_SEEDS if s.sleeve == "SWING")
    assert strategy_sleeve_revision(day.strategy_id) != strategy_sleeve_revision(
        swing.strategy_id
    )
    # 미등록·None 은 지문이 없다(추정 금지).
    assert strategy_sleeve_revision("no_such_strategy") is None
    assert strategy_sleeve_revision(None) is None


def test_declaration_revision_is_blind_to_geometry_but_tracks_horizon():
    """A7 핵심 계약: 선언 revision 은 **지평이 재선언될 때만** 바뀐다.

    시드 전 필드 해시(us_shadow_approval.strategy_revision)를 귀속 게이트로 쓰면 stop 버퍼 하나만
    조정해도 과거 표본이 통째로 UNKNOWN 이 된다 — 실제로 DK-18 S4 의 필드 추가가 시드 3종의
    strategy_revision 을 전부 바꿨다. 아래는 그 두 값이 서로 다른 것에 반응함을 고정한다.
    """
    from stockbot.app.us_shadow_approval import strategy_revision

    tweaked = tuple(
        dataclasses.replace(seed, stop_buffer_range=seed.stop_buffer_range + 0.01)
        for seed in US_STRATEGY_SEEDS
    )
    # geometry 만 바뀌면: 시드 해시는 전부 달라지지만 선언 revision 은 그대로다.
    assert all(
        strategy_revision(a) != strategy_revision(b)
        for a, b in zip(US_STRATEGY_SEEDS, tweaked, strict=True)
    )
    assert sleeve_declaration_revision(tweaked) == US_SLEEVE_DECLARATION_REVISION

    # 지평을 재선언하면 선언 revision 이 바뀐다(성과 리더가 과거 표본을 UNKNOWN 으로 격리하는 신호).
    redeclared = tuple(
        dataclasses.replace(seed, sleeve="SWING") if seed.strategy_id == "US-S01_GAP_CONTINUATION"
        else seed
        for seed in US_STRATEGY_SEEDS
    )
    assert sleeve_declaration_revision(redeclared) != US_SLEEVE_DECLARATION_REVISION


def test_declaration_revision_is_order_independent_and_prefixed():
    """정렬 키 해시라 레지스트리 나열 순서(우선순위)가 바뀌어도 값이 흔들리지 않는다."""
    assert US_SLEEVE_DECLARATION_REVISION.startswith("us-sleeve-")
    assert sleeve_declaration_revision(tuple(reversed(US_STRATEGY_SEEDS))) == (
        US_SLEEVE_DECLARATION_REVISION
    )


# ── DK-18 S6-① 진입 3분기 선언(즉시 / 대기 / 무효) ────────────────────────────────────


class TestEntryBranchDeclarations:
    def test_every_seed_declares_its_setup_phase_archetype_and_wait_policy(self):
        """선언 실물. 값이 바뀌면(또는 시드가 늘면) 여기서 red 가 난다."""
        assert {
            seed.strategy_id: (seed.entry_archetype, seed.wait_policy)
            for seed in US_STRATEGY_SEEDS
        } == {
            # 갭 지속: 하방 터치(leg1 = capture - 0.1*R1) · 더 깊은 눌림은 전제가 죽는 방향 = 대기 X
            "US-S01_GAP_CONTINUATION": ("pullback", "OFF"),
            # 모멘텀 추격: 하방 터치 · playbook 이 CHASE 라 지연이 전제와 충돌 = 대기 X
            "US-S04_VOLUME_SURGE": ("pullback", "OFF"),
            # 52주 고점 눌림: 하방 터치 · 더 깊은 눌림이 곧 셋업 = 대기 O(유일)
            "US-S02_52W_HIGH_PULLBACK": ("pullback", "LEVEL_GAP_V1"),
            # 이벤트 지속: 하방 터치 · 더 깊은 눌림 = 이벤트 소멸 방향 = 대기 X(S01/S04 와 같은 뿌리)
            "US-S05_EVENT_CONTINUATION": ("pullback", "OFF"),
        }

    def test_no_current_seed_is_an_upward_trigger_setup(self):
        """현행 geometry(leg1 = capture - offset*R1 · offset >= 0)는 하방 터치만 표현한다.

        이 사실이 곧 "US 는 pre-entry 스톱 하회를 전건 무효로 본다"의 근거다 — 상방 트리거
        (돌파·되찾기)의 pre-touch 면제 셀은 KR 파리티로 보존만 하고 프로덕션 도달점이 없다.
        """
        for seed in US_STRATEGY_SEEDS:
            assert seed.leg1_offset_range >= 0.0
            assert seed.entry_archetype == "pullback"

    def test_declaring_an_upward_trigger_against_the_geometry_fails_loud(self):
        """선언만 바꿔 pre-entry 무효화를 조용히 끄는 경로를 막는다."""
        with pytest.raises(ValueError, match="지정가가 관측가"):
            _seed(entry_archetype="breakout")
        with pytest.raises(ValueError, match="지정가가 관측가"):
            _seed(entry_archetype="reclaim")

    def test_unknown_archetype_or_wait_policy_is_rejected(self):
        with pytest.raises(ValueError, match="unknown entry_archetype"):
            _seed(entry_archetype="dip")
        with pytest.raises(ValueError, match="unknown wait_policy"):
            _seed(wait_policy="WAIT_A_BIT")

    def test_invalidation_tokens_must_be_registered_with_a_real_candidate_level(self):
        from stockbot.shared.contracts.candidate_schema import KeyLevels

        with pytest.raises(ValueError, match="unknown invalidation_token"):
            _seed(invalidation_token="vibes_lost")
        # 등재 토큰의 앵커는 후보 계약에 실재하는 필드여야 한다(판정 불가 토큰 금지).
        assert US_INVALIDATION_ANCHORS == {"gap_fill": "prior_high"}
        for anchor in US_INVALIDATION_ANCHORS.values():
            assert anchor in KeyLevels.__dataclass_fields__

    def test_seeds_without_a_usable_sensor_declare_the_gap(self):
        """평가할 수 없는 무효화 축은 침묵 누락이 아니라 미지원 선언으로 남긴다."""
        by_id = {seed.strategy_id: seed for seed in US_STRATEGY_SEEDS}
        assert by_id["US-S01_GAP_CONTINUATION"].invalidation_token == "gap_fill"
        assert by_id["US-S04_VOLUME_SURGE"].invalidation_unsupported == (
            "volume_surge_collapse",
        )
        assert by_id["US-S02_52W_HIGH_PULLBACK"].invalidation_unsupported == (
            "trend_structure_break",
        )
        # U-C: 이벤트 지속의 진짜 무효화 = 거래량 급증 소멸인데 shadow 폴은 가격 1축이라 평가 불가.
        # S04 와 **같은 결손**이므로 같은 이름을 쓴다(같은 gap 에 두 어휘 = 집계 분열).
        assert by_id["US-S05_EVENT_CONTINUATION"].invalidation_unsupported == (
            "volume_surge_collapse",
        )
        # 등재 토큰(gap_fill)을 선언하지 않았다 — 의미(완료 이벤트봉 고가 하회 = 사려는 눌림 그 자체)와
        # 기하(prior_high >= capture > leg1 이라 us_scenario 의 stop < level < leg1 조건 전건 불충족)
        # 양쪽에서 쓸 수 없는 토큰이라 날조 대신 미선언으로 둔다.
        assert by_id["US-S05_EVENT_CONTINUATION"].invalidation_token is None


# ── DK-18 U-C: EVENT_DRIVEN 시드 신설 ────────────────────────────────────────────────


class TestEventDrivenSeedPriority:
    """S05 는 사장돼 있던 EVENT_DRIVEN 레인을 받되, S02 의 매칭을 **한 건도** 빼앗지 않는다."""

    def test_event_driven_now_matches_a_shadow_eligible_seed(self):
        """신설 전에는 이 타입이 어느 시드에도 걸리지 않아 계획 전환이 구조적으로 0 이었다."""
        seed = match_seed(["EVENT_DRIVEN"])
        assert seed is not None
        assert seed.strategy_id == "US-S05_EVENT_CONTINUATION"
        assert seed.authority == "SHADOW_ELIGIBLE"
        assert seed.match_types == frozenset({"EVENT_DRIVEN"})

    def test_overlapping_candidates_keep_their_incumbent_seed(self):
        """겹치는 후보의 우선순위 = 레지스트리 순서(첫 매칭). S05 는 **마지막**이라 전건 무변경.

        1차 출처 = ``match_seed`` 의 첫-매칭 규칙 + ``US_STRATEGY_SEEDS`` 나열 순서. 이 순서가
        곧 계약이라, S05 를 앞으로 옮기면 EVENT_DRIVEN 을 겸한 스윙/갭 후보(2026-09-01~04 실후보
        15건)의 계획이 통째로 다른 시드로 갈아타 과거 표본과 비교 불가가 된다.
        """
        assert match_seed(["EVENT_DRIVEN", "SWING_TREND"]).strategy_id == (
            "US-S02_52W_HIGH_PULLBACK"
        )
        assert match_seed(["EVENT_DRIVEN", "SWING_BREAKOUT"]).strategy_id == (
            "US-S02_52W_HIGH_PULLBACK"
        )
        assert match_seed(["EVENT_DRIVEN", "GAP_FOLLOW"]).strategy_id == (
            "US-S01_GAP_CONTINUATION"
        )
        assert match_seed(["EVENT_DRIVEN", "INTRADAY_MOMENTUM"]).strategy_id == (
            "US-S04_VOLUME_SURGE"
        )

    def test_s05_is_registered_after_s02(self):
        """순서 자체를 박제한다 — 위 우선순위 단언이 통과하는 *이유*가 이 배치다."""
        order = [seed.strategy_id for seed in US_STRATEGY_SEEDS]
        assert order == [
            "US-S01_GAP_CONTINUATION",
            "US-S04_VOLUME_SURGE",
            "US-S02_52W_HIGH_PULLBACK",
            "US-S05_EVENT_CONTINUATION",
        ]

    def test_geometry_is_derived_from_the_incumbent_swing_seed(self):
        """모든 수치가 기존 선언에서 파생됐는지 — 자의 상수가 끼어들면 red."""
        by_id = {seed.strategy_id: seed for seed in US_STRATEGY_SEEDS}
        s05 = by_id["US-S05_EVENT_CONTINUATION"]
        s02 = by_id["US-S02_52W_HIGH_PULLBACK"]
        s04 = by_id["US-S04_VOLUME_SURGE"]
        s01 = by_id["US-S01_GAP_CONTINUATION"]
        # 1차는 S02 보다 얕고, 값 자체는 기존 선언 어휘(S04)에서 가져온 것이다.
        assert s05.leg1_offset_range == s04.leg1_offset_range == 0.15
        assert s05.leg1_offset_range < s02.leg1_offset_range
        # 사다리 깊이·스톱 버퍼는 지평의 함수 = 같은 SWING 슬리브인 S02 값 그대로.
        assert s05.leg2_depth_range == s02.leg2_depth_range
        assert s05.stop_buffer_range == s02.stop_buffer_range
        assert s05.stop_anchor == s02.stop_anchor == "prior_low"
        # 목표 배수는 이벤트 계열 선언값, 보유 지평은 기존 두 값의 기하 중간(sqrt(2*8)=4).
        assert s05.target_r == s01.target_r == s04.target_r == 2.0
        assert s05.time_stop_sessions == 4 == round((s01.time_stop_sessions * s02.time_stop_sessions) ** 0.5)
        assert s01.time_stop_sessions < s05.time_stop_sessions < s02.time_stop_sessions
        # 스톱은 노이즈 버퍼(S02 동형) — thesis 무효화가 아니라서 ATR 하한·단일 leg 강등이 살아 있다.
        assert s05.stop_is_thesis_invalidation is s02.stop_is_thesis_invalidation is False

    def test_playbook_reuses_the_shared_vocabulary(self):
        """신조어 0 — S01 과 같은 playbook 을 쓰되 귀속 키는 strategy_id 라 축이 섞이지 않는다."""
        from stockbot.shared.contracts.candidate_schema import PLAYBOOKS

        by_id = {seed.strategy_id: seed for seed in US_STRATEGY_SEEDS}
        assert by_id["US-S05_EVENT_CONTINUATION"].playbook == "EVENT_CONTINUATION"
        assert by_id["US-S05_EVENT_CONTINUATION"].playbook in PLAYBOOKS
        assert US_SLEEVE_BY_STRATEGY_ID["US-S05_EVENT_CONTINUATION"] == "SWING"

    def test_every_scanner_emitted_candidate_type_now_reaches_a_seed(self):
        """사장 레인 재발 방지: 스캐너가 실제로 붙이는 타입 전부가 시드에 도달하는가.

        ``us_scout._derive_types`` 가 emit 하는 타입 집합(SWING_TREND·SWING_BREAKOUT·EVENT_DRIVEN)
        과 ``us_intraday`` 의 두 타입이 대상이다. 하나라도 어느 시드에도 안 걸리면 그 코호트는
        스캔 슬롯만 먹고 계획으로 전환되지 않는다(= S05 신설 전 EVENT_DRIVEN 이 겪던 상태).
        """
        emitted = {
            "SWING_TREND", "SWING_BREAKOUT", "EVENT_DRIVEN",
            "GAP_FOLLOW", "INTRADAY_MOMENTUM",
        }
        unmatched = {t for t in emitted if match_seed([t]) is None}
        assert unmatched == set(), unmatched
