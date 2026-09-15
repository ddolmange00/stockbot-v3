"""LevelMap (trade.levels.level_map) — 멀티TF confluence 병합기 검증 (S0D Phase1 L-6).

순수·결정론(입력 순서 무관)·honest(빈 입력)·클러스터/가중/다양성보너스·hard_ceiling 분리·side 판정.
"""
from __future__ import annotations

import random

from stockbot.shared.contracts.candidate_schema import KeyLevels
from stockbot.structure.level_map import (
    LevelMap,
    LevelMapParams,
    LevelZone,
    RawLevel,
    _collect,
    _zones_from_raws,
    build_level_map,
    nearest_support_zone_below,
    select_pullback_support_zone,
    zone_entry_price,
)


def test_empty_keylevels_yields_empty_map() -> None:
    m = build_level_map(KeyLevels(), price=10000.0, daily_atr=100.0)
    assert m.zones == ()
    assert m.hard_ceiling is None
    assert m.vi_static_up is None


def test_static_vi_up_from_prior_close() -> None:
    # L-7: prior_close x1.10 = 정적 VI 상방 트리거가(zone 아님·hard_ceiling 동류 안내 레벨).
    m = build_level_map(
        KeyLevels(support=9000.0, prior_close=10000.0),
        price=9500.0, daily_atr=100.0,
    )
    assert m.vi_static_up == 11000.0  # 10000 x 1.10
    # prior_close 는 어떤 zone member 도 아님(안내 레벨·병합 무영향).
    all_sources = tuple(s for z in m.zones for s in z.sources)
    assert "prior_close" not in all_sources


def test_static_vi_up_present_even_with_no_zones() -> None:
    # 수집 레벨 0개여도 안내 레벨은 유효 시 유지(hard_ceiling 동형·early-return 경로).
    m = build_level_map(KeyLevels(prior_close=20000.0), price=19000.0, daily_atr=100.0)
    assert m.zones == ()
    assert m.vi_static_up == 22000.0  # 20000 x 1.10


def test_static_vi_up_honest_none_when_prior_close_absent() -> None:
    # prior_close 부재 → honest None(limit_up_price/1.30 역산 금지 — tick-내림 손실로 부정확).
    m = build_level_map(
        KeyLevels(support=9000.0, limit_up_price=13000.0),
        price=10000.0, daily_atr=100.0,
    )
    assert m.vi_static_up is None
    assert m.hard_ceiling == 13000.0  # limit_up 은 정상 유지(독립)


def test_static_vi_up_nonfinite_prior_close_dropped() -> None:
    # 비유한/<=0 prior_close → None(honest·_finite_pos 가드). 0 은 drop.
    m = build_level_map(KeyLevels(prior_close=0.0), price=10000.0, daily_atr=100.0)
    assert m.vi_static_up is None


def test_limit_up_is_hard_ceiling_not_zone() -> None:
    # limit_up_price 는 zone 이 아니라 hard_ceiling 으로 분리 반환(클램프 소비·KR ±30% 천장).
    m = build_level_map(
        KeyLevels(support=9000.0, limit_up_price=13000.0),
        price=10000.0, daily_atr=100.0,
    )
    assert m.hard_ceiling == 13000.0
    # support 만 zone 화(limit_up 은 어떤 zone member 도 아님).
    all_sources = tuple(s for z in m.zones for s in z.sources)
    assert "limit_up_price" not in all_sources
    assert "support" in all_sources


def test_single_source_zone_strength_equals_weight() -> None:
    # 단일 소스(주봉) → strength == tf_weight(diversity 보너스 0: 1계열이라 len-1=0).
    p = LevelMapParams()
    m = build_level_map(
        KeyLevels(weekly_support=9500.0), price=10000.0, daily_atr=100.0, params=p,
    )
    assert len(m.zones) == 1
    z = m.zones[0]
    assert z.strength == p.weight_weekly
    # W3-2: 단일 소스 점 레벨(lo==hi)은 존폭 하한(kxATR=0.25x100=25)으로 center 기준 대칭 밴드화.
    # new lo=9500-12.5, hi=9500+12.5. center(가중 confluence 앵커)는 폭과 독립이라 9500 불변.
    assert z.center == 9500.0
    assert z.lo == 9500.0 - 12.5
    assert z.hi == 9500.0 + 12.5
    assert z.sources == ("weekly_support",)


# ── W3-2 존폭 하한 분기표 (순수 TDD·point degenerate 밴드화) ────────────────────────────────────
def test_zone_width_floor_point_level_expands_to_band() -> None:
    # 분기①: 단일 소스 점 레벨(lo==hi) → kxATR(=0.25x200=50) 밴드로 대칭 확장(center 기준 ±25).
    # center=9500 불변(폭과 독립). geometric midpoint == center(점이라 동일).
    m = build_level_map(KeyLevels(weekly_support=9500.0), price=10000.0, daily_atr=200.0)
    z = m.zones[0]
    assert z.center == 9500.0
    assert z.lo == 9500.0 - 25.0
    assert z.hi == 9500.0 + 25.0


def test_zone_width_floor_already_wide_zone_unchanged() -> None:
    # 분기②: 이미 하한 이상(width=40 >= kxATR=0.25x100=25)인 confluence 존 → lo/hi 불변(단조·과타이트 방지).
    # 9500·9520·9540(tol 50 안) → 한 존 lo=9500,hi=9540(width 40). 확장 미발동.
    m = build_level_map(
        KeyLevels(weekly_support=9500.0, support=9520.0, ma_support=9540.0),
        price=10000.0, daily_atr=100.0,
    )
    z = m.zones[0]
    assert z.lo == 9500.0
    assert z.hi == 9540.0


def test_zone_width_floor_not_applied_when_atr_absent() -> None:
    # 분기③: ATR 부재/<=0 → 하한 0(미적용·honest 점 존 보존 = 기존 거동). lo==hi 유지.
    m = build_level_map(KeyLevels(weekly_support=9500.0), price=10000.0, daily_atr=0.0)
    z = m.zones[0]
    assert z.lo == z.hi == 9500.0


def test_zone_width_floor_after_merge_no_over_merge() -> None:
    # 분기④(병합 상호작용): 하한 확장은 cluster_levels **후** 단계라 재클러스터를 유발하지 않는다.
    # 9500·9600 은 tol(0.5x100=50) 밖(간격 100) → 별도 2존(각 점). 하한(25) 확장 후에도(각 ±12.5 →
    # [9487.5,9512.5]·[9587.5,9612.5]) 겹치지 않고 2존 유지 = 과병합 무. new lo<=old lo·new hi>=old hi(outward).
    m = build_level_map(
        KeyLevels(weekly_support=9500.0, weekly_resistance=9600.0),
        price=10000.0, daily_atr=100.0,
    )
    assert len(m.zones) == 2
    los = sorted(z.lo for z in m.zones)
    his = sorted(z.hi for z in m.zones)
    assert los == [9487.5, 9587.5]
    assert his == [9512.5, 9612.5]


def test_confluence_merge_and_diversity_bonus() -> None:
    # 3개 소스(주봉 3.0 + 일봉 support 2.0 + 이평 1.5)가 tol(0.5*ATR=50) 안에 밀집 → 한 zone.
    # strength = (3.0+2.0+1.5) + diversity_bonus*(3계열-1) = 6.5 + 0.5*2 = 7.5.
    p = LevelMapParams()
    m = build_level_map(
        KeyLevels(weekly_support=9500.0, support=9520.0, ma_support=9540.0),
        price=10000.0, daily_atr=100.0, params=p,
    )
    assert len(m.zones) == 1
    z = m.zones[0]
    assert z.lo == 9500.0
    assert z.hi == 9540.0
    assert z.strength == 7.5
    # center = 가중평균: (9500*3 + 9520*2 + 9540*1.5)/6.5
    expected_center = (9500.0 * 3.0 + 9520.0 * 2.0 + 9540.0 * 1.5) / 6.5
    assert abs(z.center - expected_center) < 1e-9
    assert set(z.sources) == {"weekly_support", "support", "ma_support"}


def test_far_apart_levels_are_separate_zones() -> None:
    # 간격이 tol(50) 초과면 별도 zone. weekly_support(9500) vs weekly_resistance(11000).
    m = build_level_map(
        KeyLevels(weekly_support=9500.0, weekly_resistance=11000.0),
        price=10000.0, daily_atr=100.0,
    )
    assert len(m.zones) == 2


def test_side_above_below_at() -> None:
    m = build_level_map(
        KeyLevels(
            weekly_support=9000.0,       # below price
            weekly_resistance=11000.0,   # above price
        ),
        price=10000.0, daily_atr=100.0,
    )
    sides = {z.sources[0]: z.side for z in m.zones}
    assert sides["weekly_support"] == "below"
    assert sides["weekly_resistance"] == "above"


def test_side_at_when_zone_straddles_price() -> None:
    # tol 50, support 9980 + resistance 10020 → 한 zone [9980,10020] 가 price 10000 을 걸침 = at.
    m = build_level_map(
        KeyLevels(support=9980.0, resistance=10020.0),
        price=10000.0, daily_atr=100.0,
    )
    assert len(m.zones) == 1
    assert m.zones[0].side == "at"


def test_nearest_support_zone_below_excludes_at_by_default() -> None:
    # owner 2026-07-21 실사고(217590): tol 이 support 를 price 위로 걸치게 만들면 below-only
    # 호출부는 그 존을 잃는다(기존 byte-identical 회귀 방지 — include_at=False 기본값).
    kl = KeyLevels(support=11494.0, ma_support=11494.0, prior_low=11810.0,
                    trendline_support=3020.0)
    zone = nearest_support_zone_below(kl, price=11590.0, daily_atr=1338.0)
    assert zone == (2852.75, 3187.25)  # far below zone — the near "at" zone is excluded


def test_nearest_support_zone_below_include_at_recovers_support_family_zone() -> None:
    # 같은 입력에 include_at=True 를 주면 near 존(현재가를 걸침·지지-계열 소스 보유)이 max(hi)
    # tie-break 로 이긴다 — -72% 단일선 대신 -0.8% 근접 존을 채택(원 결함 해소).
    kl = KeyLevels(support=11494.0, ma_support=11494.0, prior_low=11810.0,
                    trendline_support=3020.0)
    zone = nearest_support_zone_below(kl, price=11590.0, daily_atr=1338.0, include_at=True)
    assert zone == (11484.75, 11819.25)  # 근접 존(-72% 단일선이 아니라 -0.8% 합류 존)


def test_nearest_support_zone_below_include_at_rejects_pure_resistance_zone() -> None:
    # 실사고(2026-07-21 safety-audit): 저항 계열(resistance/prior_high/orb_high)만으로 이뤄진
    # 존이 현재가를 걸치는 것은 "못 뚫은 천장"이지 즉시매수 지지가 아니다 — include_at=True 여도
    # 지지-계열 소스가 없으면 그 존은 채택되지 않는다(honest None — 다른 후보도 below 존이 없음).
    kl = KeyLevels(resistance=100.0, prior_high=100.0, orb_high=100.0)
    zone = nearest_support_zone_below(kl, price=100.0, daily_atr=2.0, include_at=True)
    assert zone is None


def test_zone_entry_price_immediate_when_zone_straddles_price() -> None:
    # owner 2026-07-21 설계①: hi>=price(zone 이 걸침) → 즉시(현재가) 진입, 존 상단 대기 아님.
    assert zone_entry_price(11819.3, price=11590.0) == 11590.0


def test_zone_entry_price_waits_at_zone_top_when_below_price() -> None:
    # 순수 below 존(hi<price)은 기존처럼 존 상단(hi) 리테스트 대기(눌림 매수).
    assert zone_entry_price(3187.3, price=11590.0) == 3187.3


def test_zones_invariant_under_raw_level_shuffle() -> None:
    # F5 강화(검수 지적: 구 테스트는 동일 kl 2회 호출만 = 셔플 미실증). RawLevel 수집 결과를 직접
    # 여러 순열로 셔플해 _zones_from_raws 출력이 **불변**임을 실증(내부 (price,source) 정렬이 입력
    # 순서를 지운다는 계약). 밀집 confluence(9500/9520/9540) + 동가 tie(10500 vp_poc/ma_resistance)
    # + 원거리(11000) 로 클러스터 경계·동가 tie-break·strength 정렬을 전부 순열에 노출.
    kl = KeyLevels(
        weekly_support=9500.0, support=9520.0, ma_support=9540.0,  # 밀집 confluence
        vp_poc=10500.0, ma_resistance=10500.0,                     # 동가(tie-break 노출)
        resistance=11000.0,                                        # 원거리 별 zone
    )
    raws = _collect(kl, LevelMapParams())
    assert len(raws) >= 6  # 수집 자체가 비지 않음(테스트 유효성 가드)
    baseline = _zones_from_raws(
        raws, price=10000.0, daily_atr=100.0, params=LevelMapParams(),
    )
    rng = random.Random(20260707)
    for _ in range(50):
        shuffled = list(raws)
        rng.shuffle(shuffled)
        out = _zones_from_raws(
            shuffled, price=10000.0, daily_atr=100.0, params=LevelMapParams(),
        )
        assert out == baseline  # 순서 무관·zone 목록(sources 순서 포함) 완전 동일
    # 원본 raws 리스트가 변형되지 않았는지도 확인(_zones_from_raws 가 정렬 사본 사용).
    assert [r.source for r in raws] == [r.source for r in _collect(kl, LevelMapParams())]


def test_collect_yields_expected_raw_levels() -> None:
    # _collect 계약 핀: KeyLevels 속성 → RawLevel(price/source/family/weight). finite>0 만 수집.
    p = LevelMapParams()
    raws = _collect(KeyLevels(weekly_support=9500.0, support=0.0, ma_support=9540.0), p)
    by_source = {r.source: r for r in raws}
    assert set(by_source) == {"weekly_support", "ma_support"}  # support=0 은 drop(finite>0)
    assert by_source["weekly_support"] == RawLevel(
        price=9500.0, source="weekly_support", family="weekly", weight=p.weight_weekly, tf="W",
    )
    assert by_source["ma_support"].family == "ma"
    assert by_source["ma_support"].weight == p.weight_ma
    assert by_source["ma_support"].tf == "D"  # P7: 일봉 기반 소스계열 → tf "D"


def test_raw_level_tf_tagging_by_family() -> None:
    # P7 멀티TF 태깅: weekly→"W"·일봉계열→"D"·intraday(vwap/orb/전고저)→"1m".
    p = LevelMapParams()
    raws = _collect(
        KeyLevels(weekly_support=9500.0, ma_support=9600.0, vwap=9700.0, vp_poc=9800.0), p
    )
    by_source = {r.source: r for r in raws}
    assert by_source["weekly_support"].tf == "W"
    assert by_source["ma_support"].tf == "D"
    assert by_source["vp_poc"].tf == "D"      # volume 계열 = 일봉 질량
    assert by_source["vwap"].tf == "1m"       # intraday


def test_zone_tf_is_longest_member_tf() -> None:
    # 존 TF = 멤버 중 가장 긴 TF. weekly(W)+support(D) 밀집 → zone.tf == "W".
    m = build_level_map(
        KeyLevels(weekly_support=9500.0, support=9520.0),
        price=10000.0, daily_atr=100.0,
    )
    assert len(m.zones) == 1
    assert m.zones[0].tf == "W"


def test_zone_tf_daily_only_and_intraday_only() -> None:
    # 일봉만 → "D". intraday(vwap+orb_low 동가 밀집)만 → "1m".
    md = build_level_map(KeyLevels(support=9500.0), price=10000.0, daily_atr=100.0)
    assert md.zones[0].tf == "D"
    mi = build_level_map(
        KeyLevels(vwap=9500.0, orb_low=9510.0), price=10000.0, daily_atr=100.0
    )
    assert len(mi.zones) == 1
    assert mi.zones[0].tf == "1m"


def test_level_zone_role_zone_id_default_schema() -> None:
    # A3-② 스키마: role default "auto"·zone_id default None(이번 슬라이스 미사용·전이 집행 S3/S5).
    m = build_level_map(KeyLevels(weekly_support=9500.0), price=10000.0, daily_atr=100.0)
    z = m.zones[0]
    assert z.role == "auto"
    assert z.zone_id is None


def test_deterministic_same_inputs_same_map() -> None:
    # 동일 입력 2회 호출 → 동일 LevelMap(순수 함수 계약). (셔플 불변식은 위 전용 테스트가 담당.)
    kl = KeyLevels(
        resistance=11000.0, weekly_support=9500.0, ma_support=9520.0,
        vp_poc=10500.0, fib_resistance=11050.0,
    )
    m1 = build_level_map(kl, price=10000.0, daily_atr=100.0)
    m2 = build_level_map(kl, price=10000.0, daily_atr=100.0)
    assert m1 == m2
    assert isinstance(m1, LevelMap)


def test_zero_atr_merges_only_exact_matches() -> None:
    # daily_atr<=0 → tol 0 → 정확히 같은 값만 병합(과병합 회피·level_confluence 동형).
    # weekly_support 9500 + support 9500(정확 동일) → 한 zone. ma_support 9501 은 별 zone.
    m = build_level_map(
        KeyLevels(weekly_support=9500.0, support=9500.0, ma_support=9501.0),
        price=10000.0, daily_atr=0.0,
    )
    # 9500 클러스터(2 member) + 9501 클러스터(1 member) = 2 zone.
    assert len(m.zones) == 2
    merged = next(z for z in m.zones if z.lo == z.hi == 9500.0)
    assert set(merged.sources) == {"weekly_support", "support"}


def test_nonfinite_levels_are_dropped() -> None:
    # 음수/0/nan 레벨은 수집 제외(finite>0 만·honest). weekly_support 유효만 남음.
    kl = KeyLevels(weekly_support=9500.0, support=0.0, resistance=-1.0)
    m = build_level_map(kl, price=10000.0, daily_atr=100.0)
    assert len(m.zones) == 1
    assert m.zones[0].sources == ("weekly_support",)


def test_strength_descending_order() -> None:
    # zones 는 strength 내림차순. 밀집 confluence zone(강) 이 단일 레벨 zone(약) 보다 앞.
    kl = KeyLevels(
        weekly_support=9500.0, support=9520.0, ma_support=9540.0,  # 밀집 confluence(강)
        weekly_resistance=12000.0,                                  # 단일(약)
    )
    m = build_level_map(kl, price=10000.0, daily_atr=100.0)
    assert len(m.zones) == 2
    assert m.zones[0].strength > m.zones[1].strength
    assert m.zones[0].lo == 9500.0  # confluence zone first


def test_frozen_dataclasses() -> None:
    z = LevelZone(lo=1.0, hi=2.0, center=1.5, strength=3.0, sources=("a",), side="below")
    import dataclasses

    import pytest
    with pytest.raises(dataclasses.FrozenInstanceError):
        z.strength = 99.0  # type: ignore[misc]


def test_default_params_drift_guard() -> None:
    """S0D 2026-07-07 env 배선 판정 핀 — build_level_map/_scenario_target 소비자는 스캐너 경로
    단독(Settings 미전파)이라 LEVELMAP_*/TARGET_MIN_DIST_ATR env 로더는 dead config 로 미배선.
    따라서 이 default 들이 값의 SSOT — 바꾸면 스캐너 산출(scenario_target·존 병합)이 조용히
    변한다. 의식적 변경만 통과하도록 문헌 prior 값을 핀(P0 _K_STOP_ATR 가드 동형).
    """
    from stockbot.scenario.trade_plan import _K_TARGET_MIN_DIST_ATR

    p = LevelMapParams()
    assert p.weight_weekly == 3.0          # research/03 §7 W:3.0
    assert p.weight_daily_struct == 2.0    # §7 D:2.0
    assert p.weight_volume == 2.0
    assert p.weight_ma == 1.5
    assert p.weight_pattern == 1.5
    assert p.weight_fib == 1.0
    assert p.weight_intraday == 1.0
    assert p.merge_atr_mult == 0.5         # §7 Step2 "half an ATR"
    assert p.diversity_bonus == 0.5        # §7 Step3
    assert p.zone_min_width_atr == 0.25    # W3-2 존폭 하한 kxATR(점 레벨 밴드화)
    assert _K_TARGET_MIN_DIST_ATR == 0.25  # T-1 진입앵커 자기참조 배제 eps


# ── STR-3 근본 수리: C4 tie-break 은 W3-2 패딩 **전** hi 로 한다 ──────────────────────────────
def test_pullback_zone_tiebreak_uses_prepadding_hi_not_the_widened_band() -> None:
    """선언된 ``support_zone_lo/hi`` 존이 flat ``support`` 패딩 존에 지지 않는다.

    형상: flat ``support``=95,000 하나로 이뤄진 degenerate 존은 W3-2 존폭 하한(0.25xATR)으로
    [94,875, 95,125] 로 **부풀고**, 그 패딩 후 ``hi``(95,125)가 선언 존의 ``hi``(95,000)보다 커서
    ``max(hi)`` tie-break 을 항상 이겼다 — 셋업이 선언한 구조(존 하단 94,000)가 좌표에서 탈락하고
    스톱이 ``support - 0.525 ATR`` 로 고정되던 근본(STRATEGY §4 가 STR-6 으로 지목한 형상).
    수리 후 tie-break 키는 패딩 전 hi(= 실재 레벨)라 선언 존이 이긴다.
    """
    atr = 1_000.0
    kl = KeyLevels(
        support=95_000.0,            # degenerate 단일 레벨 → 패딩 대상
        support_zone_hi=95_000.0,    # 선언 존 상단(= 같은 레벨)
        support_zone_lo=94_000.0,    # 선언 존 하단 = 눌림 논지가 죽는 자리
        resistance=100_000.0,
    )
    zone = select_pullback_support_zone(kl, None, price=95_200.0, daily_atr=atr)
    assert zone is not None
    assert zone.lo == 94_000.0, "선언 존 하단이 floor 로 살아야 한다(패딩 존에 밀리지 않음)"
    assert zone.hi == 95_000.0     # 패딩으로 부푼 95,125 가 아니다
    assert zone.authority.endswith(".explicit")
    # 패딩 자체는 보존된다(표시·포함 판정용) — 맵 존은 여전히 부푼 밴드이고, 그 부푼 hi(95,125)가
    # 선언 존을 이기던 것이 구 결함이었다.
    padded = [z for z in build_level_map(kl, price=95_200.0, daily_atr=atr).zones
              if "support" in z.sources]
    assert padded
    assert padded[0].hi == 95_125.0
    assert padded[0].raw_hi == 95_000.0
    assert padded[0].hi > padded[0].raw_hi
