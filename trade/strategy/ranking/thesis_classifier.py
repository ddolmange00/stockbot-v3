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

from collections.abc import Sequence
from dataclasses import dataclass

from trade.shared.contracts.candidate_schema import (
    APPROACH_ROUTE_CONFLICT,
    APPROACH_ROUTES,
    EXPECTED_PATHS,
    INVALIDATION_CONDITIONS,
    SCENARIO_BASES,
    SCENARIO_GAP_REASONS,
    SLEEVES,
    THESIS_TYPES,
    ApproachFacts,
    KeyLevels,
)
from trade.strategy.ranking.approach_router import classify_approach, route_allowed_playbooks
from trade.strategy.strategy_spec import (
    derive_playbook_thesis,
    derive_setup_invalidation,
    select_primary_playbook,
)
from trade.strategy.trade_plan import (
    _SCENARIO_GEOMETRY,  # noqa: F401 — 드리프트 가드 테스트가 이 모듈 경로로 import(re-export)
    build_trade_plan,
)

# primary playbook → thesis_type (1:1 결정론 매핑·base). primary = sleeve-aware(select_primary_playbook·F2).
# R1-③/F9(flow/13 §10, 2026-07-05): 손편집 리터럴을 StrategySpec 레지스트리 파생으로 흡수 —
# 전량 커버는 레지스트리 import 가드(_BY_PLAYBOOK == PLAYBOOKS)에 편승(신규 playbook 침묵 None 폴백
# 근본 해소). votes-override(_derive_thesis_type)가 base 를 최종 thesis 로 바꿀 수 있다(의도 §10.4).
_PLAYBOOK_THESIS: dict[str, str] = derive_playbook_thesis()
# W2-4(2026-09-05): playbook(셋업) → 무효화 조건. 레지스트리 파생 = 손편집 리터럴 0·전량 커버.
_SETUP_INVALIDATION: dict[str, tuple[str, ...]] = derive_setup_invalidation()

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
# ⚠️ **W2-4(2026-09-05) 이후 이 표는 무효화 스탬프의 권위가 아니다.** 후보/시나리오에 실제로 실리는
# 무효화 조건은 **셋업(전략) 선언**(``StrategySpec.invalidation`` → :data:`_SETUP_INVALIDATION`)에서
# 온다. 이 thesis-키 표는 ①어휘 전량 커버 가드(``_validate_thesis_tables``)의 입력 ②종전 스탬프
# 어휘의 역사 기록으로만 남는다.
#
# 왜 바뀌었나(9/4 KR 큐 479 시나리오 실측): 축이 thesis 키였기 때문에 **셋업이 달라도 어휘가 같았다** —
# 361건이 동일한 ``(trigger_level_break_intraday, rvol_collapse)`` 였고, VWAP 리클레임 셋업은 정작
# VWAP 을 보지 않고 flat ``key_levels.support`` 를 봤으며(thesis=oversold_reversion_long), 눌림 셋업은
# 자기가 선언한 지지존 하단이 아니라 그 위의 flat support 를 봤다. "어느 레벨을 보나"는 thesis(왜
# 사는가)가 아니라 셋업(어디서 어떻게 사는가)이 정한다. 값 편집은 위 두 용도만 바꾼다 — 실제 스탬프를
# 바꾸려면 ``strategy_spec`` 의 전략 행을 고쳐야 한다.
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


def _validate_thesis_tables(thesis_types: frozenset[str]) -> None:
    """R1-③/F9 §10.2 전량 커버 가드(import 시점 fail-loud). thesis_type-키 3테이블
    (_THESIS_PATH·_THESIS_INVALIDATION·_CHASE_TYPES|_PULLBACK_TYPES)이 THESIS_TYPES 어휘를 전량
    커버하고 chase/pullback 이 서로소인지 강제 — 신규 thesis_type 추가 시 누락이 침묵 폴백
    (path/invalidation .get→기본·chase 오분류) 대신 boot fail-loud. playbook 축(_PLAYBOOK_THESIS)은
    레지스트리 파생이라 별도 커버(strategy_spec import 가드)."""
    if set(_THESIS_PATH) != thesis_types:
        raise ValueError(
            f"_THESIS_PATH does not cover THESIS_TYPES: "
            f"missing={sorted(thesis_types - set(_THESIS_PATH))} "
            f"extra={sorted(set(_THESIS_PATH) - thesis_types)}"
        )
    if set(_THESIS_INVALIDATION) != thesis_types:
        raise ValueError(
            f"_THESIS_INVALIDATION does not cover THESIS_TYPES: "
            f"missing={sorted(thesis_types - set(_THESIS_INVALIDATION))} "
            f"extra={sorted(set(_THESIS_INVALIDATION) - thesis_types)}"
        )
    if thesis_types != (_CHASE_TYPES | _PULLBACK_TYPES):
        raise ValueError(
            f"_CHASE_TYPES|_PULLBACK_TYPES does not cover THESIS_TYPES: "
            f"missing={sorted(thesis_types - (_CHASE_TYPES | _PULLBACK_TYPES))} "
            f"extra={sorted((_CHASE_TYPES | _PULLBACK_TYPES) - thesis_types)}"
        )
    overlap = _CHASE_TYPES & _PULLBACK_TYPES
    if overlap:
        raise ValueError(
            f"_CHASE_TYPES and _PULLBACK_TYPES must be disjoint: overlap={sorted(overlap)}"
        )


_validate_thesis_tables(THESIS_TYPES)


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
    scenario_gap_reason: str | None = None  # SL4·D3-6: 좌표 미산출 사유(SCENARIO_GAP_REASONS·honest-None)
    # W3-5 접근 라우팅 provenance + 재정렬 결과. approach_route ∈ APPROACH_ROUTES(BREAK/HOLD/NEUTRAL/
    # CONFLICT·None=미판정) · allowed_playbooks = 라우팅 재정렬된 진입권한(NEUTRAL/CONFLICT=원 순서·byte-동일).
    approach_route: str | None = None
    allowed_playbooks: tuple[str, ...] = ()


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


def derive_playbook_invalidation(
    playbook: str, engine_votes: Sequence[str] = ()
) -> tuple[str, tuple[str, ...]]:
    """(thesis_type, 무효화 조건) — W2-4 이후 무효화는 **셋업 선언**에서 나온다.

    thesis 는 여전히 votes-override 를 거친 "왜 사는가" 라벨이지만, 무효화 조건은 그 라벨이 아니라
    ``playbook`` 이 부착한 셋업(:func:`~trade.strategy.strategy_spec.derive_setup_invalidation`)이
    소유한다. 미등록 playbook = 빈 tuple — 조건을 지어내지 않는다."""
    thesis_type = _derive_thesis_type(playbook, frozenset(engine_votes))
    invalidation = _SETUP_INVALIDATION.get(playbook, ())
    if thesis_type is None:
        return "unknown", invalidation
    return thesis_type, invalidation


# S09 CRR(2026-07-08): SWING 성향이나 ``SWING_`` prefix 를 안 쓰는 playbook — 오버나이트 스윙 저점매수
# 이지만 이름은 VALUE_PULLBACK_BUY(quality_reversal_cohort.py:20 예약·SWING_PULLBACK_BUY 재사용 금지 =
# reversion.py:22 thesis 역전 회피). prefix 규칙만으로는 DAY 로 오분류되므로 명시 SWING 집합으로 편입.
_SWING_STYLE_PLAYBOOKS = frozenset({"VALUE_PULLBACK_BUY"})


def _is_swing_token(token: str) -> bool:
    """token 이 SWING 성향인가 — ``SWING_`` prefix 또는 명시 SWING playbook 집합(prefix 미사용 스윙)."""
    return token.startswith("SWING_") or token in _SWING_STYLE_PLAYBOOKS


def _derive_style(
    candidate_types: Sequence[str], allowed_playbooks: Sequence[str]
) -> str | None:
    """SWING 성향이 types **또는 playbooks 어디에든** 있으면 SWING(위치 무관 union), INTRADAY/
    EVENT/GAP 성향만 있으면 DAY. 둘 다 없으면 None.

    S05 검수 MAJOR(2026-07-05·실행 재현): 구 시그니처는 raw ``allowed_playbooks[0]`` 만 봤다 —
    SWING 보다 앞 순번(PLAYBOOK_ORDER) playbook 이 새로 emit 될 때마다 확장 스윙 후보(0.5ATR 초과라
    candidate_types 에서 SWING 탈락)의 style 이 DAY 로 플립 → F2 sleeve-aware primary 가드가 style
    채널로 우회되는 latent coupling(§3-J). union 은 emit 집합 확장에 불변."""
    tokens = (*candidate_types, *allowed_playbooks)
    if any(_is_swing_token(t) for t in tokens):
        return "SWING"
    if any(t.startswith(("INTRADAY_", "EVENT_", "GAP_")) for t in tokens):
        return "DAY"
    return None


def _derive_eligible_sleeves(
    candidate_types: Sequence[str], allowed_playbooks: Sequence[str]
) -> tuple[str, ...]:
    """후보가 적격인 sleeve 집합 (Multi-Sleeve Book §4-A). _derive_style의 union 버전 —
    style은 SWING 우선으로 *하나*만 고르지만, sleeve 라우팅은 candidate_types/primary에 나타난
    성향을 **둘 다** 보존(SWING→SWING, INTRADAY_/EVENT_/GAP_*→DAY)해 같은 종목이 day·swing
    모두 적격일 수 있게 한다(공존 §3-b). 결정론·정렬된 tuple(("DAY",)·("SWING",)·("DAY","SWING")).
    둘 다 없으면 빈 tuple(honest — 미분류 후보는 어느 sleeve도 라우팅 안 함)."""
    sleeves: set[str] = set()
    # S05 검수 MAJOR 동반 정직화(2026-07-05): primary 1개가 아니라 allowed_playbooks **전체** union —
    # raw [0] 기준은 CHASE 삽입 시 확장 스윙 후보의 SWING sleeve 적격을 소실시켰다(위치 의존 제거).
    for token in (*candidate_types, *allowed_playbooks):
        if _is_swing_token(token):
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


def derive_scenario(
    primary_playbook: str | None,
    kl: KeyLevels,
    paired_kl: KeyLevels | None = None,
    daily_atr: float | None = None,
    price: float | None = None,
    scan_strategy: str | None = None,
) -> tuple[
    float | None, float | None, float | None, float | None, str | None, str | None
]:
    """진입 전 매매 시나리오(계획 진입/손절/목표/R:R/근거/미산출 사유)를 후보 레벨 + daily ATR로 도출.

    R3-S1(2026-07-03): 진입 기하 계산은 L1 ``trade.strategy.trade_plan.build_trade_plan`` 단일 소스로
    이동했다(불변식 ⑤). 이 함수는 그 TradePlan 을 tuple 반환형으로 **faithful 투영**하는 thin adapter —
    ``prefer_stop_source=False``(D0 full 구조 스톱 미적용). **F2②(2026-07-14)**: 단, build_trade_plan 이
    단타xdaily-scale 후보의 표시 stop 을 진입 TF intraday_swing_low 로 정합(executor 파리티) → 그 코호트만
    scenario_stop 이 종전 daily-scale 값과 다르다(의도된 표시 파리티). 그 외 후보는 byte-identical.

    ``price`` (S0D S3 + SL4): generic 지지-눌림 시나리오 산출용 현재가. SL4(D3-6): archetype 있으나 진입
    레벨 부재 후보도 generic 으로 강등 산출(상위 N 시나리오 보장). setup 경로(archetype+진입 레벨 정상)는
    값 byte-identical(override 규칙 S2 불변).
    ``scan_strategy`` (ST5): SCREENER 템플릿 오버라이드(stale 임계·target_policy 가족 선택).

    반환=(entry, stop, target, rr, basis, gap_reason). gap_reason(SL4·D3-6): 좌표 미산출 시 사유
    (SCENARIO_GAP_REASONS·honest-None — 값은 불변, 6번째 필드만 additive)."""
    plan = build_trade_plan(
        primary_playbook, kl, paired_kl, daily_atr,
        price=price, scan_strategy=scan_strategy,
    )
    return plan.entry_anchor, plan.plan_stop, plan.target, plan.rr, plan.basis, plan.gap_reason


def classify_thesis(
    candidate_types: Sequence[str],
    allowed_playbooks: Sequence[str],
    engine_votes: Sequence[str],
    key_levels: KeyLevels,
    daily_atr: float | None = None,
    playbook_levels: dict[str, KeyLevels] | None = None,
    price: float | None = None,
    scan_strategy: str | None = None,
    approach_facts: ApproachFacts | None = None,
) -> ThesisMeta:
    """후보 신호/레벨 → ThesisMeta(결정론·trade-inert·honest-None). 랭킹 무영향(원칙 G).

    ``price`` (S0D S3): playbook 없는(archetype None) 후보의 generic 지지-눌림 시나리오 산출용 현재가.
    playbook 있는 후보는 무시(scenario_* byte-identical·override 규칙 S2).
    ``scan_strategy`` (ST5/ST6): ScenarioTemplate 해석·stale 오버라이드 입력.
    ``approach_facts`` (W3-5): 매물대 접근 성격 라우팅 입력(observe 단일 생산). 미주입/NEUTRAL →
    allowed_playbooks 원 순서(byte-identical)·approach_route 미판정. BREAK/HOLD_LEAN → 진입 family
    재정렬(grant 확대 0)·CONFLICT → evidence_conflict deny(scenario_gap_reason 로 큐 미적재)."""
    votes = frozenset(engine_votes)
    # W3-5 매물대 라우팅: 접근 성격 4분류 → allowed_playbooks 재정렬(선별). observe 가 단일 생산한
    # ApproachFacts + engine_votes(OBI·overhead bucket) 조합 등급만 소비(로컬 재계산 0·이원화 경계).
    # NEUTRAL/CONFLICT = 원 순서 유지(재정렬 무), BREAK/HOLD_LEAN = 돌파/유지 family 우선(그 안에서만).
    approach = classify_approach(approach_facts, votes)
    routed_playbooks = route_allowed_playbooks(tuple(allowed_playbooks), approach.route)
    # F2(§9.2) + S05 검수 MAJOR(2026-07-05): style·sleeves 는 **union 파생**(types+playbooks 전체·
    # 위치 무관 — emit 집합이 확장돼도 스윙 성향이 플립되지 않음) → 그 style 로 sleeve-aware primary 선택.
    # style=SWING 후보는 첫 SWING_* 가 primary → thesis_type·scenario_*·setup_archetype 원천 정합.
    # 재정렬된 routed_playbooks 로 primary/시나리오 도출 → 접근 성격이 primary family 를 이끈다(soft 라우팅).
    style = _derive_style(candidate_types, routed_playbooks)
    primary = select_primary_playbook(routed_playbooks, style=style)

    thesis_type = _derive_thesis_type(primary, votes)
    eligible_sleeves = _derive_eligible_sleeves(candidate_types, routed_playbooks)
    expected_path = _THESIS_PATH.get(thesis_type or "")
    # W2-4: 무효화는 **부착된 셋업**이 소유한다(thesis 키 아님). primary 미해석/미등록 = ()
    # (조건 날조 금지 — 그 후보는 무효화 평가 대상이 아니라 좌표만 갖는다).
    invalidation = _SETUP_INVALIDATION.get(primary or "", ())
    do_not_chase_above = _derive_do_not_chase(thesis_type, key_levels)
    # 시나리오는 진입 geometry(primary playbook → watcher archetype·paired 우선)에서 도출(thesis_type
    # 아님 — Codex MAJOR-1: thesis 의미축 ≠ 진입 실행축). honest-None(레벨/ATR 부재).
    paired_kl = (playbook_levels or {}).get(primary or "")
    sc_entry, sc_stop, sc_target, sc_rr, sc_basis, sc_gap = derive_scenario(
        primary, key_levels, paired_kl, daily_atr,
        price=price, scan_strategy=scan_strategy,
    )
    # W3-5 CONFLICT deny: 돌파·유지 양쪽 강한 증거(coinflip) = 선별 결격. 좌표는 유효(표시 잔존)하나
    # scenario_gap_reason 을 evidence_conflict 로 스탬프 → scenario_intake 가 큐 미적재(진입 대상 제외) +
    # skipped_by_reason 원장 기록(deny 관측·검열 방지). 기존 기하 gap 은 CONFLICT deny 가 우선(강한 결격).
    approach_route = approach.route if approach.route in APPROACH_ROUTES else None
    if approach.route == APPROACH_ROUTE_CONFLICT:
        sc_gap = "evidence_conflict"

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
    if sc_gap is not None and sc_gap not in SCENARIO_GAP_REASONS:
        raise ValueError(f"scenario_gap_reason {sc_gap!r} not in candidate_schema.SCENARIO_GAP_REASONS")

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
        scenario_gap_reason=sc_gap,
        approach_route=approach_route,
        allowed_playbooks=routed_playbooks,
    )
