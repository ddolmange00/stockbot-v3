"""thesis_classifier — 매매 논리 메타 결정론 도출 검증 (슬라이스 1b)."""
from __future__ import annotations

import pytest

from stockbot.scenario.thesis_classifier import ThesisMeta, classify_thesis
from stockbot.shared.contracts.candidate_schema import (
    EXPECTED_PATHS,
    INVALIDATION_CONDITIONS,
    THESIS_TYPES,
    KeyLevels,
)


def _classify(types=(), playbooks=(), votes=(), kl=None):
    return classify_thesis(types, playbooks, votes, kl or KeyLevels())


def test_pullback_playbook_maps_full_thesis():
    kl = KeyLevels(support_zone_lo=72000.0, support_zone_hi=72800.0, support_zone_count=3)
    m = _classify(types=("SWING_PULLBACK",), playbooks=("SWING_PULLBACK_BUY",), kl=kl)
    assert isinstance(m, ThesisMeta)
    assert m.thesis_type == "pullback_to_support_long"
    assert m.style == "SWING"
    assert m.expected_path == "pullback_to_support_rebound"
    # W2-4(2026-09-05): 무효화는 thesis 가 아니라 **셋업**이 소유한다. 이 셋업(S03s)의 선언 레벨은
    # ``support_zone_lo`` 이므로 flat support 를 보는 ``support_break_intraday`` 가 아니라 셋업
    # 구조 레벨을 보는 ``structure_break_intraday`` 가 실린다.
    assert "structure_break_intraday" in m.invalidation
    assert "support_break_intraday" not in m.invalidation
    # 눌림형 추격상한 = support_zone_hi x 1.02
    assert m.do_not_chase_above == pytest.approx(72800.0 * 1.02, rel=1e-6)


def test_breakout_playbook_and_chase_cap_off_resistance():
    kl = KeyLevels(resistance=80000.0)
    m = _classify(types=("SWING_BREAKOUT",), playbooks=("SWING_BREAKOUT",), kl=kl)
    assert m.thesis_type == "breakout_momentum_long"
    assert m.expected_path == "breakout_extension"
    assert m.do_not_chase_above == pytest.approx(80000.0 * 1.03, rel=1e-6)  # 돌파형 x1.03


def test_oversold_vote_overrides_playbook():
    m = _classify(playbooks=("SWING_BREAKOUT",), votes=("CONNORS_RSI_OVERSOLD",))
    assert m.thesis_type == "oversold_reversion_long"   # override, breakout 아님
    assert m.expected_path == "oversold_snapback"


def test_supply_vote_when_base_is_event():
    m = _classify(playbooks=("EVENT_CONTINUATION",), votes=("SUPPLY_FOREIGN_INST_STREAK",))
    assert m.thesis_type == "supply_accumulation_long"


def test_sector_leading_pullback_upgrades_to_sector_strength():
    m = _classify(playbooks=("SWING_PULLBACK_BUY",), votes=("SECTOR_LEADING",))
    assert m.thesis_type == "sector_strength_long"
    assert "sector_rs_break" in m.invalidation


def test_known_vocabulary_style_is_swing():
    # STR-3(2026-09-15): 단타 폐기 후 스캐너 어휘는 전부 스윙 지평이다.
    m = _classify(types=("SWING_BREAKOUT",), playbooks=("SWING_BREAKOUT",))
    assert m.style == "SWING"
    assert m.thesis_type == "breakout_momentum_long"


def test_honest_none_on_empty_input():
    m = _classify()
    assert m.thesis_type is None and m.style is None and m.expected_path is None
    assert m.invalidation == () and m.do_not_chase_above is None
    assert m.eligible_sleeves == ()  # 미분류 후보는 어느 sleeve도 라우팅 안 함


def test_do_not_chase_none_when_no_level():
    m = _classify(playbooks=("SWING_BREAKOUT",))  # resistance 없음
    assert m.thesis_type == "breakout_momentum_long"
    assert m.do_not_chase_above is None            # honest: 레벨 없으면 None


# ── eligible_sleeves 라우팅 (Multi-Sleeve Book §4-A, Phase 2-1) ────────────────────────────────
def test_eligible_sleeves_swing_is_swing_only():
    # STR-3: 단타 폐기로 스캐너는 ``("SWING",)`` 또는 빈 tuple 만 낸다(DAY 생산자 0).
    m = _classify(types=("SWING_BREAKOUT",), playbooks=("SWING_BREAKOUT",))
    assert m.eligible_sleeves == ("SWING",)


def test_eligible_sleeves_event_and_gap_are_swing():
    assert _classify(types=("EVENT_DRIVEN",)).eligible_sleeves == ("SWING",)
    assert _classify(types=("GAP_FOLLOW",)).eligible_sleeves == ("SWING",)


def test_eligible_sleeves_never_routes_day_or_core():
    for m in (
        _classify(types=("SWING_BREAKOUT", "SWING_PULLBACK")),
        _classify(playbooks=("EVENT_CONTINUATION", "SWING_BREAKOUT")),
    ):
        assert "DAY" not in m.eligible_sleeves and "CORE" not in m.eligible_sleeves
        assert m.style == "SWING"


def test_eligible_sleeves_primary_playbook_contributes():
    # candidate_types가 비어도 primary playbook 성향이 라우팅에 기여(_derive_style과 동축).
    m = _classify(playbooks=("SWING_PULLBACK_BUY",))
    assert m.eligible_sleeves == ("SWING",)


def test_eligible_sleeves_empty_on_unclassified():
    m = _classify(types=("MYSTERY_TYPE",))
    assert m.eligible_sleeves == ()  # honest: 알 수 없는 prefix는 라우팅 안 함


def test_all_mapped_outputs_in_contract_whitelists():
    # 모든 thesis_type/expected_path/invalidation 출력이 계약 화이트리스트 안(드리프트 0).
    seen_types, seen_paths, seen_inv = set(), set(), set()
    for pb in ("SWING_PULLBACK_BUY", "SWING_BREAKOUT", "SWING_BREAKOUT", "SWING_PULLBACK_BUY",
               "SWING_TREND_FOLLOW", "EVENT_GAP_FILL", "EVENT_CONTINUATION",
               "SWING_PULLBACK_BUY", "SWING_BREAKOUT"):
        m = _classify(playbooks=(pb,))
        if m.thesis_type:
            seen_types.add(m.thesis_type)
        if m.expected_path:
            seen_paths.add(m.expected_path)
        seen_inv.update(m.invalidation)
    # override 경로도 포함
    for v in ("CONNORS_RSI_OVERSOLD", "SUPPLY_FOREIGN_INST_STREAK"):
        m = _classify(playbooks=("EVENT_CONTINUATION",), votes=(v,))
        seen_types.add(m.thesis_type)
    assert seen_types <= THESIS_TYPES
    assert seen_paths <= EXPECTED_PATHS
    assert seen_inv <= INVALIDATION_CONDITIONS
    assert len(seen_types) >= 6   # 실제로 다양한 type을 도출하는지(비공허)


def test_regime_excluded_and_intraday_vocab_stamped():
    """S2-a 회귀: regime_flip_bearish는 어휘 제외(어디에도 스탬프 X), deprecated *_break_close도
    스탬프 안 함 — 트레이더 장중 평가용 *_intraday 정본만 발행한다."""
    seen_inv: set[str] = set()
    for pb in ("SWING_PULLBACK_BUY", "SWING_BREAKOUT", "SWING_BREAKOUT", "SWING_PULLBACK_BUY",
               "SWING_TREND_FOLLOW", "EVENT_GAP_FILL", "EVENT_CONTINUATION",
               "SWING_PULLBACK_BUY", "SWING_BREAKOUT"):
        seen_inv.update(_classify(playbooks=(pb,)).invalidation)
    for v in ("CONNORS_RSI_OVERSOLD", "SUPPLY_FOREIGN_INST_STREAK"):
        seen_inv.update(_classify(playbooks=("EVENT_CONTINUATION",), votes=(v,)).invalidation)
    assert "regime_flip_bearish" not in seen_inv
    assert not any(t.endswith("_break_close") or t == "vwap_loss_close" for t in seen_inv)
    # 정직화된 정본 토큰이 실제로 발행되는지(_close→_intraday 전수 전환 회귀). W2-4 이후
    # ``support_break_intraday`` 는 어느 셋업도 선언하지 않는다(셋업 구조 레벨을 보는
    # ``structure_break_intraday`` 로 대체) — 어휘엔 남아 있고(하위호환 판독) 스탬프만 0 이다.
    assert {
        "structure_break_intraday", "trigger_level_break_intraday", "vwap_loss_intraday",
    } <= seen_inv
    assert "support_break_intraday" not in seen_inv


def test_f2_swing_multi_playbook_primary_is_swing_not_intraday():
    """F2(§9.2·2026-07-05): 006040 실형상 — allowed 목록의 [0] 이 아니라 **첫 SWING_* playbook** 이
    primary 로 선택돼 thesis/scenario 가 스윙 기하로 정합한다(구 raw-[0] 파생의 오분류 해소).

    STR-3(2026-09-15) 이후 지평은 하나뿐이라 style 축은 SWING 단일이고, 이 테스트가 고정하는 것은
    **primary 선택 규칙**(순번이 아니라 SWING_* 우선)이다."""
    kl = KeyLevels(orb_high=79000.0, resistance=80000.0, support=74000.0, prior_high=88000.0)
    m = _classify(
        types=("SWING_BREAKOUT",),
        playbooks=("EVENT_CONTINUATION", "SWING_BREAKOUT"),
        kl=kl,
    )
    assert m.style == "SWING"
    # scenario 진입이 SWING_BREAKOUT 기하(저항 80000)로 나온다 — [0]=EVENT_CONTINUATION 아님.
    assert m.thesis_type == "breakout_momentum_long"
    assert m.scenario_entry == 80000.0  # resistance (SWING_BREAKOUT geometry)
    assert m.eligible_sleeves == ("SWING",)
    # 대조: style 미상(어휘 밖 토큰만) → 라우팅 0(honest).
    m_unknown = _classify(types=("NOT_A_TYPE",), playbooks=(), kl=kl)
    assert m_unknown.style is None
    assert m_unknown.eligible_sleeves == ()


def test_style_union_immune_to_forward_playbook_insertion():
    """S05 검수 MAJOR 회귀(2026-07-05·실행 재현 형상): 확장 스윙 돌파주는 candidate_types 에서
    SWING 탈락(|close-prior_high|>0.5ATR)하는데, SWING 보다 앞 순번(PLAYBOOK_ORDER) playbook
    이 emit 되면 구 raw-[0] style 파생은 다른 지평으로 플립해 F2 가드가 무력화됐다. union 파생은
    emit 집합 확장에 불변이어야 한다(STR-3 이후에도 primary 선택이 순번에 흔들리지 않는다)."""
    kl = KeyLevels(orb_high=79000.0, resistance=80000.0, support=74000.0, prior_high=88000.0)
    m = _classify(
        types=("EVENT_DRIVEN",),                       # SWING_* 타입 부재(확장 돌파주 형상)
        playbooks=("EVENT_CONTINUATION", "SWING_BREAKOUT"),  # 다른 행이 [0] 선점
        kl=kl,
    )
    assert m.style == "SWING"  # union: playbooks 의 SWING_BREAKOUT 이 성향 결정(위치 무관)
    assert m.scenario_entry == 80000.0  # primary=SWING_BREAKOUT 기하([0] 아님)
    assert m.eligible_sleeves == ("SWING",)


def test_ranking_inert_pure_function():
    # 같은 입력 → 같은 출력(결정론), 입력 객체 무변경(순수).
    types, pbs, votes = ("SWING_PULLBACK",), ("SWING_PULLBACK_BUY",), ("SECTOR_LEADING",)
    kl = KeyLevels(support=70000.0)
    a = classify_thesis(types, pbs, votes, kl)
    b = classify_thesis(types, pbs, votes, kl)
    assert a == b


# ---------------------------------------------------------------------------
# 매매 시나리오(Action 슬라이스, 2026-06-15) — derive_scenario + 드리프트 가드
# ---------------------------------------------------------------------------
from stockbot.scenario.thesis_classifier import (  # noqa: E402
    _SCENARIO_GEOMETRY,
    derive_scenario,
)


def test_scenario_breakout_entry_is_resistance():
    kl = KeyLevels(resistance=80000.0, support=74000.0, prior_high=88000.0)
    e, s, t, rr, b, _fs, g = derive_scenario("SWING_BREAKOUT", kl, daily_atr=2000.0)
    assert e == 80000.0           # 진입 = 저항(돌파 기준가)
    # 손절 = 전략별 stop_source(SWING_BREAKOUT=resistance) 기반. entry==resistance 라 floor==entry →
    # min-floor(1.0*ATR) 적용(safety-audit S2·2026-07-15): stop = entry - 1.0*ATR(2000) = 78000
    # (스캐너가 실행기 risk_sizer >=1.0ATR 보다 타이트해지지 않게 — 파리티). 구 support 폴백[73200] 폐지.
    assert s == 78000.0
    # ST2 ScenarioTemplate T01 open upside: 고정 nearest-TP 금지 → trail (target/rr None).
    assert t is None and rr is None and g == "trail_mode"
    assert b == "breakout_level"


# STR-3(2026-09-15): VWAP 리클레임 셋업(S02)이 삭제돼 "진입 앵커 = VWAP" 기하 회귀 테스트도 함께
# 삭제됐다 — 남은 셋업의 진입 앵커 기하는 아래 pullback/breakout 테스트가 덮는다.


def test_scenario_pullback_entry_is_support():
    kl = KeyLevels(support=30000.0, support_zone_lo=29000.0, resistance=34000.0)
    e, s, t, _rr, b, _fs, _g = derive_scenario("SWING_PULLBACK_BUY", kl, daily_atr=800.0)
    assert e == 30000.0
    # support_zone_lo(29000) - 0.4*800 = 28680 → KR 호가 내림(50틱) = 28650 (P0-2 버퍼 0.5→0.4)
    assert s == 28650.0
    # W3-2: 저항 34000 점 레벨이 존폭 하한(0.25x800=200)으로 밴드화 → lo=34000-100=33900(50틱 정렬 그대로).
    # 목표는 존 하단(보수)이라 34000→33900 하향 = R:R 과대표시 차단(안전). entry/stop/basis 불변.
    assert t == 33900.0
    assert b == "pullback_zone"


def test_scenario_honest_none_without_atr():
    kl = KeyLevels(resistance=80000.0, support=74000.0, prior_high=88000.0)
    e, s, t, rr, _b, _fs, g = derive_scenario("SWING_BREAKOUT", kl, daily_atr=None)
    assert e == 80000.0
    assert t is None and s is None and rr is None  # trail + ATR 부재 손절 불가
    # gap 우선순위: stop 부재 > trail → no_stop_level (trail 은 stop 있을 때)
    assert g == "no_stop_level"


def test_scenario_none_for_unmapped_playbook():
    assert derive_scenario("NOPE", KeyLevels(resistance=1.0)) == (
        None, None, None, None, None, None, "no_setup_no_price"
    )


def test_scenario_target_clamped_to_limit_up():
    # 목표가 상한가 위면 상한가로 클램프(KR ±30% 하드 천장). 눌림(nearest) 경로에서 검증 —
    # 돌파(T01 trail)는 고정 TP 미산출이라 클램프 대상 없음.
    kl = KeyLevels(
        support=74000.0, support_zone_lo=73000.0, support_zone_hi=75000.0,
        resistance=200000.0, prior_high=200000.0, limit_up_price=90000.0,
    )
    _e, _s, t, _rr, _b, _fs, _g = derive_scenario("SWING_PULLBACK_BUY", kl, daily_atr=2000.0)
    assert t == 90000.0           # 저항 맵 목표가 상한가 90000으로 클램프


def test_breakout_stop_from_resistance_survives_high_support():
    # owner 2026-07-15: 손절 소스 = resistance(돌파 무효화)라, support 가 진입보다 높은(구 degenerate)
    # 케이스에도 유효 손절을 산출한다(전략별 stop_source 정렬 — 종전엔 support 폴백 → None 이었음).
    # naked 방지 `0<stop<entry` 가드는 여전히 _finish_plan 에 존재(degenerate_entry 등 다른 테스트가 커버).
    kl = KeyLevels(resistance=80000.0, support=85000.0, prior_high=88000.0)
    _e, s, _t, rr, _b, _fs, g = derive_scenario("SWING_BREAKOUT", kl, daily_atr=100.0)
    assert s == 79900.0                      # resistance(80000) - 0.4*ATR(100)
    assert rr is None and g == "trail_mode"  # ST2 open upside trail


def test_scenario_geometry_matches_watcher_playbook_spec():
    """파생 일관성 앵커(R2 2026-07-03 전환): scenario geometry·watcher 스펙은 이제 둘 다 StrategySpec
    레지스트리 파생이라 항등이 구조적으로 보장된다. 이 대조는 파생 로직(snapshot.* 제거 투영·archetype
    소문자화) 회귀 감지용 앵커로 유지한다(구 드리프트 가드 Codex MAJOR-1/MED-1의 후신)."""
    from stockbot.entry.watch.watcher import _PLAYBOOK_SPEC
    assert set(_SCENARIO_GEOMETRY) == set(_PLAYBOOK_SPEC)  # 커버리지 동일
    for pb, (arch, sources) in _PLAYBOOK_SPEC.items():
        sc_arch, sc_sources = _SCENARIO_GEOMETRY[pb]
        assert sc_arch == arch.value, f"{pb}: archetype 불일치 {sc_arch} != {arch.value}"
        # 스캐너는 라이브 snapshot.* 소스를 못 쓰므로 그것만 제외하고 EQUAL이어야 한다.
        expected = tuple(s for s in sources if not s.startswith("snapshot."))
        assert sc_sources == expected, f"{pb}: 소스 체인 불일치 {sc_sources} != {expected}"


def test_classify_thesis_stamps_scenario():
    kl = KeyLevels(resistance=80000.0, support=74000.0, prior_high=88000.0)
    m = classify_thesis(("SWING_BREAKOUT",), ("SWING_BREAKOUT",), (), kl, daily_atr=2000.0)
    assert m.scenario_entry == 80000.0
    assert m.scenario_basis == "breakout_level"
    assert m.scenario_target is None and m.scenario_rr is None
    assert m.scenario_gap_reason == "trail_mode"  # ST2 돌파 open upside


def test_classify_thesis_stamps_gap_reason_when_scenario_absent():
    """SL4 D3-6: 좌표 미산출 시 classify_thesis 가 scenario_gap_reason 을 정직 스탬프(빈칸 무설명 제거).
    playbook 없는 후보(archetype None) + price 미제공 → entry None + gap_reason='no_setup_no_price'."""
    kl = KeyLevels(resistance=80000.0, support=74000.0)
    m = classify_thesis((), (), (), kl, daily_atr=2000.0)  # allowed_playbooks 없음 → primary None
    assert m.scenario_entry is None
    assert m.scenario_gap_reason == "no_setup_no_price"


def test_scenario_entry_paired_level_wins_over_flat():
    """Codex MAJOR-1: watcher처럼 playbook_levels[primary](paired)가 flat key_levels보다 우선."""
    flat = KeyLevels(resistance=80000.0, support=74000.0)
    paired = KeyLevels(resistance=81000.0)  # paired thesis 정밀 레벨
    e, *_ = derive_scenario("SWING_BREAKOUT", flat, paired, daily_atr=2000.0)
    assert e == 81000.0   # paired 우선(flat 80000 아님)


def test_scenario_pullback_zone_override_anchors_zone_hi():
    """Codex MAJOR-1: FLAT support가 지지 zone 안이면 진입 앵커=zone_hi·stop floor=zone_lo(watcher 미러)."""
    kl = KeyLevels(support=30000.0, support_zone_lo=29500.0, support_zone_hi=30500.0, resistance=34000.0)
    e, s, _t, _rr, _b, _fs, _g = derive_scenario("SWING_PULLBACK_BUY", kl, None, daily_atr=400.0)
    assert e == 30500.0   # zone_hi (단일 support 30000 아님)
    assert s == 29300.0   # floor=zone_lo(29500) - 0.5*400 = 29300


def test_scenario_pullback_no_override_when_support_outside_zone():
    # support가 zone 밖이면 override 안 함(다른 클러스터 — watcher와 동일 가드).
    kl = KeyLevels(support=30000.0, support_zone_lo=40000.0, support_zone_hi=41000.0, resistance=44000.0)
    e, *_ = derive_scenario("SWING_PULLBACK_BUY", kl, None, daily_atr=400.0)
    assert e == 30000.0   # 단일 support verbatim(zone 무관)


def test_scenario_target_picks_nearest_above_entry():
    """Codex MAJOR-2: 순서가 아니라 entry 위 최솟값(가까운 저항) — R:R 과대표시 차단."""
    # pullback: entry=support=50000, target candidates=(resistance 55000, resistance_zone_lo 52000)
    #           → nearest=52000
    kl = KeyLevels(support=50000.0, support_zone_lo=47000.0, resistance=55000.0,
                   resistance_zone_lo=52000.0)
    _e, _s, t, _rr, _b, _fs, _g = derive_scenario("SWING_PULLBACK_BUY", kl, None, daily_atr=1000.0)
    # W3-2: 최근접 저항 52000(resistance_zone_lo) 점 레벨이 존폭 하한(0.25x1000=250)으로 밴드화 →
    # lo=52000-125=51875 → tick-down 51800. 여전히 55000(더 먼 저항)보다 가까운 존이 target = 과대 R:R 차단
    # 계약 유지(보수 방향). de-generate 점을 밴드 하단으로 잡아 목표를 하향(안전)한 것이 W3-2 의도.
    assert t == 51800.0   # 가까운 저항(55000 아님)·존 하단 밴드화로 52000→51800 보수


def test_thesis_tables_cover_thesis_types_fail_loud():
    """R1-③/F9 §10.2: thesis_type-키 3테이블 전량 커버 가드가 신규 thesis_type 누락을 import 시점
    fail-loud 하는가 — 가짜 어휘를 THESIS_TYPES 에 얹으면 3테이블 미커버로 ValueError."""
    from stockbot.scenario.thesis_classifier import _validate_thesis_tables

    # 현행(실제 THESIS_TYPES)은 통과
    _validate_thesis_tables(THESIS_TYPES)
    # 가짜 thesis_type 추가 → 3테이블 어디에도 없어 fail-loud
    with pytest.raises(ValueError, match="does not cover THESIS_TYPES"):
        _validate_thesis_tables(THESIS_TYPES | {"fake_thesis_long"})
