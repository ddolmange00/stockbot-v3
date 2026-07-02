"""Thesis classifier — 후보의 기술 패턴/플레이북/votes에서 "매매 논리 메타"를 결정론적으로 도출.

슬라이스 1b (2026-06-14 대표님 "후보를 매매 논리로"). 후보는 이미 candidate_types(패턴)·
allowed_playbooks(전술)·engine_votes(신호)·key_levels(레벨)를 갖는다. 이 모듈은 그것들로부터
thesis_type(왜)·style(DAY/SWING)·expected_path(기대 시나리오)·invalidation(무효 조건)·
do_not_chase_above(추격 상한가)를 **결정론적으로** 채운다.

⚠️ 분류이지 점수가 아니다(원칙 G): 출력은 전부 trade-inert 라벨/계약 메타로, 랭킹·사이징에 영향이
없다(스캐너는 여전히 scout_score로만 랭크). 트레이더가 "어떤 규칙을 적용하고 언제 무효화하는지"를
아는 데 쓰인다. honest-None: 매핑이 불명확하면 None(강제 분류·날조 금지, 원칙 A).

초기 규칙이며 섀도우 매매 데이터로 정교화한다(대표님 build-first, 2026-06-14).
"""
from __future__ import annotations

import math
from collections.abc import Sequence
from dataclasses import dataclass

from engine.shared.contracts.candidate_schema import (
    EXPECTED_PATHS,
    INVALIDATION_CONDITIONS,
    SCENARIO_BASES,
    SLEEVES,
    THESIS_TYPES,
    KeyLevels,
)
from engine.shared.utils.kr_tick import round_to_kr_tick

# ── 매매 시나리오 진입 geometry (Action 슬라이스, 2026-06-15) ──────────────────────────────────
# 대표님 "대시보드는 실제 매매 과정을 보여줘야". 진입 geometry는 트레이더 watcher(_PLAYBOOK_SPEC)가
# 실제 트리거하는 그 축과 **동일**해야 "계획 진입가 == 트레이더가 노릴 진입가"가 성립한다(Codex MAJOR-1).
# 프로세스 경계(스캐너↛트레이더 import 금지)라 watcher 스펙을 직접 못 쓴다 → 동일 매핑을 미러하고
# 드리프트 가드 테스트(test가 watcher._PLAYBOOK_SPEC와 EQUAL 강제)로 일관성을 보장한다. snapshot.*
# (라이브 VWAP)는 스캐너에 시세가 없어 제외 → RECLAIM은 정적 key_levels.vwap만(honest 근사).
# 값 = (archetype 라벨[watcher Archetype.value와 동일], 진입 소스 체인[첫 유한 레벨이 진입가]).
_SCENARIO_GEOMETRY: dict[str, tuple[str, tuple[str, ...]]] = {
    "INTRADAY_ORB": ("breakout", ("orb_high",)),
    "SWING_BREAKOUT": ("breakout", ("resistance", "prior_high")),
    "EVENT_CONTINUATION": ("breakout", ("resistance", "prior_high")),
    "INTRADAY_MOMENTUM_CHASE": ("breakout", ("prior_high",)),
    "INTRADAY_VWAP_RECLAIM": ("reclaim", ("key_levels.vwap",)),
    "INTRADAY_PULLBACK_RETEST": ("pullback", ("support",)),
    "SWING_PULLBACK_BUY": ("pullback", ("support",)),
    "SWING_TREND_FOLLOW": ("pullback", ("support",)),
    "EVENT_GAP_FILL": ("pullback", ("premarket_low", "support")),
}
# archetype → scenario_basis(계약 화이트리스트 SCENARIO_BASES). 진입가 산출 성공 시에만 stamp.
_ARCHETYPE_BASIS: dict[str, str] = {
    "breakout": "breakout_level",
    "reclaim": "vwap_reclaim",
    "pullback": "pullback_zone",
}
_K_STOP_ATR = 0.5   # 예상 손절 = 지지 하단 - 0.5 x ATR(섀도우 측정 후 forward 튜닝, 원칙 G·env 토글 금지)

# primary playbook → thesis_type (1:1 결정론 매핑). primary = allowed_playbooks[0](PLAYBOOK_ORDER 정렬).
_PLAYBOOK_THESIS: dict[str, str] = {
    "SWING_PULLBACK_BUY": "pullback_to_support_long",
    "INTRADAY_PULLBACK_RETEST": "pullback_to_support_long",
    "SWING_BREAKOUT": "breakout_momentum_long",
    "INTRADAY_ORB": "breakout_momentum_long",
    "INTRADAY_MOMENTUM_CHASE": "breakout_momentum_long",
    "INTRADAY_VWAP_RECLAIM": "oversold_reversion_long",
    "SWING_TREND_FOLLOW": "trend_follow_long",
    "EVENT_GAP_FILL": "gap_continuation_long",
    "EVENT_CONTINUATION": "event_catalyst_long",
}

# 더 구체적 신호가 있으면 primary playbook 도출을 override(우선순위 높은 것부터). votes는 실 태그
# 문자열(signal_enrichment/specialists, verbatim 확인). 빈 dominant 판정은 안 한다(태그 존재로만).
_OVERSOLD_VOTES = frozenset({
    "CONNORS_RSI_OVERSOLD", "CONNORS_RSI_STRONG_OVERSOLD",
    "OVERSOLD_REVERSAL_DETECTED", "TAIL_REVERSION_DETECTED",
})
_SUPPLY_VOTES = frozenset({
    "FOREIGN_BROKER_NET_BUY", "FOREIGN_MEMBER_ACCUMULATION",
    "SUPPLY_FOREIGN_INST_STREAK", "SUPPLY_ACCELERATING",
})

# thesis_type → 기대 시나리오(슬라이스 4 Zone Learning이 forward로 검증).
_THESIS_PATH: dict[str, str] = {
    "pullback_to_support_long": "pullback_to_support_rebound",
    "breakout_momentum_long": "breakout_extension",
    "oversold_reversion_long": "oversold_snapback",
    "sector_strength_long": "breakout_extension",
    "supply_accumulation_long": "breakout_extension",
    "gap_continuation_long": "gap_fill_continue",
    "trend_follow_long": "breakout_extension",
    "range_breakout_long": "range_break_expansion",
    "event_catalyst_long": "breakout_extension",
}

# thesis_type → 무효 조건(트레이더 평가기가 슬라이스 2에서 매 틱 평가). 트레이더에 종가가 없어
# *_intraday(장중 근사)를 정본으로 스탬프한다(S2-a, 대표님 결정 2026-06-15). regime_flip_bearish는
# 어휘 제외(소프트게이트 정책 보존, b1bbb73) → 매핑에서 제거(트레이더는 어차피 SKIP, 종목별 아닌
# 시장 신호라 종목 무효화에 부적합). sector_rs_break·rvol_collapse는 데이터/상태 조건이라 유지
# (트레이더가 sector_rs는 honest-skip·rvol은 라이브 평가).
_THESIS_INVALIDATION: dict[str, tuple[str, ...]] = {
    "pullback_to_support_long": ("support_break_intraday", "sector_rs_break"),
    "breakout_momentum_long": ("trigger_level_break_intraday", "rvol_collapse"),
    "oversold_reversion_long": ("support_break_intraday", "rvol_collapse"),
    "sector_strength_long": ("sector_rs_break", "support_break_intraday"),
    "supply_accumulation_long": ("support_break_intraday",),
    "gap_continuation_long": ("trigger_level_break_intraday", "vwap_loss_intraday"),
    "trend_follow_long": ("vwap_loss_intraday",),
    "range_breakout_long": ("trigger_level_break_intraday", "rvol_collapse"),
    "event_catalyst_long": ("trigger_level_break_intraday",),
}

# 상승 추격형(돌파/추세) vs 눌림형(되돌림 대기). do_not_chase 도출 시 기준 레벨과 버퍼가 다르다.
_CHASE_TYPES = frozenset({
    "breakout_momentum_long", "trend_follow_long", "gap_continuation_long",
    "range_breakout_long", "sector_strength_long", "supply_accumulation_long",
    "event_catalyst_long",
})
_PULLBACK_TYPES = frozenset({"pullback_to_support_long", "oversold_reversion_long"})
_CHASE_BUFFER_PCT = 3.0      # 돌파형: 돌파레벨 위 이 %까지만 추격 허용(그 위는 do_not_chase)
_PULLBACK_BUFFER_PCT = 2.0   # 눌림형: 지지 위 이 %까지만(이미 많이 오르면 추격 금지)


@dataclass(frozen=True)
class ThesisMeta:
    """후보의 매매 논리 메타(전부 trade-inert, 부재 시 None/())."""

    thesis_type: str | None
    style: str | None
    eligible_sleeves: tuple[str, ...]
    expected_path: str | None
    invalidation: tuple[str, ...]
    do_not_chase_above: float | None
    # 매매 시나리오(Action 슬라이스): 진입 전 계획. 전부 trade-inert·honest-None.
    scenario_entry: float | None = None
    scenario_stop: float | None = None
    scenario_target: float | None = None
    scenario_rr: float | None = None
    scenario_basis: str | None = None


def _derive_thesis_type(primary: str | None, votes: frozenset[str]) -> str | None:
    """primary playbook 1:1 매핑 + 구체 신호 override. 불명확하면 None(honest)."""
    base = _PLAYBOOK_THESIS.get(primary or "")
    # override: 과매도 반전 신호가 있으면(되돌림형이 더 정확한 의미) oversold로.
    if votes & _OVERSOLD_VOTES:
        return "oversold_reversion_long"
    # 수급 매집 신호가 있고 base가 돌파/추세가 아니면 supply로(매집 의미가 더 구체).
    if (votes & _SUPPLY_VOTES) and base in (None, "event_catalyst_long"):
        return "supply_accumulation_long"
    # 섹터 주도 + 눌림이면 섹터강세 동조로(대표님 'sector_pullback' 의도의 단일화).
    if "SECTOR_LEADING" in votes and base == "pullback_to_support_long":
        return "sector_strength_long"
    return base


def _derive_style(candidate_types: Sequence[str], primary: str | None) -> str | None:
    """SWING_* 패턴이 있으면 SWING, INTRADAY/EVENT/GAP 성향이면 DAY. 둘 다 없으면 None."""
    if any(t.startswith("SWING_") for t in candidate_types) or (primary or "").startswith("SWING_"):
        return "SWING"
    if (
        any(t.startswith(("INTRADAY_", "EVENT_", "GAP_")) for t in candidate_types)
        or (primary or "").startswith(("INTRADAY_", "EVENT_"))
    ):
        return "DAY"
    return None


def _derive_eligible_sleeves(
    candidate_types: Sequence[str], primary: str | None
) -> tuple[str, ...]:
    """후보가 적격인 sleeve 집합 (Multi-Sleeve Book §4-A). _derive_style의 union 버전 —
    style은 SWING 우선으로 *하나*만 고르지만, sleeve 라우팅은 candidate_types/primary에 나타난
    성향을 **둘 다** 보존(SWING_*→SWING, INTRADAY_/EVENT_/GAP_*→DAY)해 같은 종목이 day·swing
    모두 적격일 수 있게 한다(공존 §3-b). 결정론·정렬된 tuple(("DAY",)·("SWING",)·("DAY","SWING")).
    둘 다 없으면 빈 tuple(honest — 미분류 후보는 어느 sleeve도 라우팅 안 함)."""
    sleeves: set[str] = set()
    for token in (*candidate_types, *( (primary,) if primary else () )):
        if token.startswith("SWING_"):
            sleeves.add("SWING")
        elif token.startswith(("INTRADAY_", "EVENT_", "GAP_")):
            sleeves.add("DAY")
    return tuple(sorted(sleeves))


def _first_finite(*vals: float | None) -> float | None:
    for v in vals:
        if v is not None and v == v and v not in (float("inf"), float("-inf")) and v > 0:
            return v
    return None


def _derive_do_not_chase(thesis_type: str | None, kl: KeyLevels) -> float | None:
    """추격 상한가 = 기준 레벨 x (1 + 버퍼). 레벨이 없으면 None(트레이더 watcher % 캡이 폴백)."""
    if thesis_type in _CHASE_TYPES:
        ref = _first_finite(kl.resistance_zone_hi, kl.resistance, kl.prior_high)
        if ref is not None:
            return round(ref * (1.0 + _CHASE_BUFFER_PCT / 100.0), 4)
    elif thesis_type in _PULLBACK_TYPES:
        ref = _first_finite(kl.support_zone_hi, kl.support, kl.prior_high)
        if ref is not None:
            return round(ref * (1.0 + _PULLBACK_BUFFER_PCT / 100.0), 4)
    return None


def _read_kl_source(source: str, kl: KeyLevels) -> float | None:
    """진입 소스명(watcher 어휘)을 KeyLevels 속성으로 읽는다. 'key_levels.vwap'→kl.vwap, 그 외는
    동명 속성(orb_high/resistance/prior_high/support/premarket_low). snapshot.* 소스는 호출 전 제외됨."""
    name = source.removeprefix("key_levels.")
    return _first_finite(getattr(kl, name, None))


def resolve_scenario_trigger(
    primary_playbook: str | None, flat_kl: KeyLevels, paired_kl: KeyLevels | None
) -> tuple[float | None, str | None, float | None]:
    """진입 앵커를 트레이더 watcher(_resolve_trigger + _support_zone_override)와 **동일하게** 도출
    (Codex MAJOR-1). 반환=(entry, archetype, support_floor). 프로세스 경계라 watcher를 import 못 해
    로직을 미러하고 드리프트 가드 테스트로 일관성을 강제한다.

    ① 소스 체인 per-source로 paired(playbook_levels[primary]) > flat 우선(watcher.py:172, M1 audit).
    ② PULLBACK이고 FLAT support 앵커가 지지 zone 안이면(zone_lo<=trigger<=zone_hi) 앵커를 zone_hi로,
       stop floor를 zone_lo로 전환(watcher._pullback zone override). 그 외엔 단일선 verbatim.
    snapshot.* 라이브 소스는 _SCENARIO_GEOMETRY에서 이미 제외(스캐너는 시세 없음)."""
    geo = _SCENARIO_GEOMETRY.get(primary_playbook or "")
    if geo is None:
        return None, None, None
    archetype, sources = geo
    trigger: float | None = None
    ref_source = "none"
    for src in sources:
        if paired_kl is not None:
            lvl = _read_kl_source(src, paired_kl)
            if lvl is not None:
                trigger, ref_source = lvl, f"paired.{src}"
                break
        lvl = _read_kl_source(src, flat_kl)
        if lvl is not None:
            trigger, ref_source = lvl, src
            break
    if trigger is None:
        return None, archetype, None
    # PULLBACK zone override (watcher 미러): FLAT support 앵커가 지지 zone 안일 때만.
    if archetype == "pullback" and ref_source == "support":
        lo = _first_finite(flat_kl.support_zone_lo)
        hi = _first_finite(flat_kl.support_zone_hi)
        if lo is not None and hi is not None and lo <= trigger <= hi:
            return hi, archetype, lo  # 앵커=zone_hi, stop floor=zone_lo
    return trigger, archetype, None


def _scenario_target(archetype: str, kl: KeyLevels, entry: float) -> float | None:
    """1차 목표가 = entry 위 **가장 가까운**(min) 구조 저항(돌파형=저항밴드 상단/매물대 하단/전고, 눌림·
    리클레임형=직전 저항). 상한가(limit_up_price) 위는 도달 불가 → 클램프. 호가 정렬(보수적 down).
    entry 이하면 None(상방 부재). Codex MAJOR-2: 순서가 아니라 entry 초과 최솟값(R:R 과대표시 차단)."""
    if archetype == "breakout":
        cands = (kl.resistance_zone_hi, kl.supply_zone_lo, kl.prior_high)
    else:  # pullback / reclaim — 진입 위 저항이 목표
        cands = (kl.resistance, kl.resistance_zone_lo)
    above = [t for t in (_first_finite(c) for c in cands) if t is not None and t > entry]
    if not above:
        return None
    target = min(above)  # entry 위 가장 가까운 저항(과대 R:R 차단)
    cap = _first_finite(kl.limit_up_price)  # 상한가 위 목표는 날조(KR ±30% 하드 천장)
    if cap is not None and target > cap:
        target = cap
    target = float(round_to_kr_tick(target, "down"))  # 호가 정렬(보수적 — 도달 가능 목표)
    return target if target > entry else None


def derive_scenario(
    primary_playbook: str | None,
    kl: KeyLevels,
    paired_kl: KeyLevels | None = None,
    daily_atr: float | None = None,
) -> tuple[float | None, float | None, float | None, float | None, str | None]:
    """진입 전 매매 시나리오(계획 진입/손절/목표/R:R/근거)를 후보 레벨 + daily ATR로 결정론 도출.

    진입 geometry는 watcher와 동일 resolver(resolve_scenario_trigger: paired 우선·zone override)라
    '계획 진입가 == 트레이더가 노릴 진입가'. trade-inert·look-ahead-safe(레벨=ranker 산출·ATR=완료봉)·
    honest-None(레벨/ATR 부재·degenerate는 날조 대신 None). 반환=(entry, stop, target, rr, basis)."""
    entry_raw, archetype, support_floor = resolve_scenario_trigger(primary_playbook, kl, paired_kl)
    if entry_raw is None or archetype is None:
        return None, None, None, None, None  # 진입 앵커 부재 → 전 시나리오 None(연쇄)
    entry = float(round_to_kr_tick(entry_raw, "nearest"))
    basis = _ARCHETYPE_BASIS[archetype]

    # 손절 = 지지 하단 - K x ATR(매수 손절은 보수적으로 내림). watcher zone override의 support_floor
    # (=zone_lo)를 우선, 없으면 nearest 구조 지지. 레벨/ATR 부재·entry 이상이면 None.
    floor = support_floor if support_floor is not None else _first_finite(kl.support_zone_lo, kl.support)
    stop: float | None = None
    if floor is not None and daily_atr is not None and math.isfinite(daily_atr) and daily_atr > 0:
        raw_stop = floor - _K_STOP_ATR * daily_atr
        # 저가주+큰 ATR 이면 후보가 <=0 — round_to_kr_tick 는 양수만 받으므로 사전 가드(honest None,
        # 한 후보의 degenerate 가 파일 전체 write 를 죽이지 않게 — S01 Q0 에서 노출된 잠재 결함).
        if raw_stop > 0.0:
            stop_candidate = float(round_to_kr_tick(raw_stop, "down"))
            if 0.0 < stop_candidate < entry:
                stop = stop_candidate

    target = _scenario_target(archetype, kl, entry)

    rr: float | None = None
    if stop is not None and target is not None and entry > stop and target > entry:
        rr = round((target - entry) / (entry - stop), 2)

    return entry, stop, target, rr, basis


def classify_thesis(
    candidate_types: Sequence[str],
    allowed_playbooks: Sequence[str],
    engine_votes: Sequence[str],
    key_levels: KeyLevels,
    daily_atr: float | None = None,
    playbook_levels: dict[str, KeyLevels] | None = None,
) -> ThesisMeta:
    """후보 신호/레벨 → ThesisMeta(결정론·trade-inert·honest-None). 랭킹 무영향(원칙 G)."""
    primary = allowed_playbooks[0] if allowed_playbooks else None
    votes = frozenset(engine_votes)

    thesis_type = _derive_thesis_type(primary, votes)
    style = _derive_style(candidate_types, primary)
    eligible_sleeves = _derive_eligible_sleeves(candidate_types, primary)
    expected_path = _THESIS_PATH.get(thesis_type or "")
    invalidation = _THESIS_INVALIDATION.get(thesis_type or "", ())
    do_not_chase_above = _derive_do_not_chase(thesis_type, key_levels)
    # 시나리오는 진입 geometry(primary playbook → watcher archetype·paired 우선)에서 도출(thesis_type
    # 아님 — Codex MAJOR-1: thesis 의미축 ≠ 진입 실행축). honest-None(레벨/ATR 부재).
    paired_kl = (playbook_levels or {}).get(primary or "")
    sc_entry, sc_stop, sc_target, sc_rr, sc_basis = derive_scenario(
        primary, key_levels, paired_kl, daily_atr
    )

    # SSOT 정합 가드(원칙 A): 매핑 테이블이 계약 화이트리스트를 벗어나면 fail-loud(드리프트 차단).
    if thesis_type is not None and thesis_type not in THESIS_TYPES:
        raise ValueError(f"thesis_type {thesis_type!r} not in candidate_schema.THESIS_TYPES")
    for sv in eligible_sleeves:
        if sv not in SLEEVES:
            raise ValueError(f"eligible_sleeve {sv!r} not in candidate_schema.SLEEVES")
    if expected_path is not None and expected_path not in EXPECTED_PATHS:
        raise ValueError(f"expected_path {expected_path!r} not in candidate_schema.EXPECTED_PATHS")
    for iv in invalidation:
        if iv not in INVALIDATION_CONDITIONS:
            raise ValueError(f"invalidation {iv!r} not in candidate_schema.INVALIDATION_CONDITIONS")
    if sc_basis is not None and sc_basis not in SCENARIO_BASES:
        raise ValueError(f"scenario_basis {sc_basis!r} not in candidate_schema.SCENARIO_BASES")

    return ThesisMeta(
        thesis_type=thesis_type,
        style=style,
        eligible_sleeves=eligible_sleeves,
        expected_path=expected_path,
        invalidation=invalidation,
        do_not_chase_above=do_not_chase_above,
        scenario_entry=sc_entry,
        scenario_stop=sc_stop,
        scenario_target=sc_target,
        scenario_rr=sc_rr,
        scenario_basis=sc_basis,
    )
