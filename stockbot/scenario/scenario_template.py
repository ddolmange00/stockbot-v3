"""ScenarioTemplate — 스캔/playbook → 시나리오 전투 양식 12가족 (ST1).

현재 설계 계약 = ``flow_V2/strategy/plan.md``.
- 스캔 전략은 늘릴 수 있음 → 새 검색식은 **기존 템플릿에 매핑**.
- 템플릿 12 = 고정 골격(1·2·3차 정책 · 익절 정책 · 게이트 성격).
- 손절 레벨 자체는 StrategySpec.stop_source(+W2-5 stop_structure) / trade_plan.
  resolve_structure_stop_floor (Claude e3a2e5a · W2-5 2026-09-05).
- EntryGateProfile(RR hard) 과 정합: open_upside 가족 = trail 목표 · fixed = nearest.

소비(ST2/ST3):
- ``build_trade_plan`` → target_policy
- ``scenario_intake._resolve_entry2`` → leg2_policy / leg2_range_frac
"""
from __future__ import annotations

from dataclasses import dataclass, replace

from stockbot.shared.contracts.candidate_schema import CANDIDATE_TYPES, PLAYBOOKS
from stockbot.strategies.ranking.screeners import (
    SCREENER_52W_HIGH_LEADER,
    SCREENER_CLOSE_BET_WHIPLASH,
    SCREENER_DAY_SCALP_VOLATILITY,
    SCREENER_EARNINGS_SURPRISE_DRIFT,
    SCREENER_LIMIT_UP_IMMINENT,
    SCREENER_MEGA_MULTIDAY,
    SCREENER_MEGA_MULTIDAY_NEAR,
    SCREENER_MEGA_MULTIDAY_TEMPLATE_NEAR,
    SCREENER_PULLBACK_MOMENTUM_LEADER,
    SCREENER_SECTOR_ROTATION_LEADER,
    SCREENER_SEPA_STAGE2,
    SCREENER_SHORT_SQUEEZE_SETUP,
    SCREENER_SUPPLY_LEADER,
    SCREENER_SWING_QUALITY,
    SCREENER_TAGS,
    SCREENER_THEME_LEADER,
)

# ── 정책 어휘 (하드코딩 산재 금지) ───────────────────────────────────────────
LEG2_OFF = "off"
LEG2_RANGE_MID = "range_mid"
LEG2_STRUCTURE = "structure_2"

LEG3_OFF = "off"
LEG3_STRUCTURE_ONLY = "structure_only"

TARGET_TRAIL = "trail"
TARGET_NEAREST = "nearest_resistance"
TARGET_SESSION = "session_close"
# W2-S1(2026-07-17): situation 이 지배하는 신규 목표 정책. 템플릿엔 직접 등장하지 않고(어휘만 확장)
# situation override(trade_plan.resolve_target_policy)가 공급 — _finish_plan 이 이 값으로 분기.
TARGET_MEASURED_MOVE_CAPPED = "measured_move_capped"  # impulse: measured-move 투영(recent-legx3 캡)
TARGET_OPPOSITE_BAND = "opposite_band"               # mean_revert: 반대 밴드(레인지 상단 저항존)

GATE_OPEN = "open_upside"
GATE_FIXED = "fixed_target"

# W2-3(2026-09-05) 지평-구속 목표 정책: **그 지평에서만 의미가 성립하는** target_policy.
# ``session_close`` = "오늘 장 끝에 정리한다"는 단타 전용 청산 의도라 오버나이트(SWING) 셋업에
# 얹히면 *단타 목표 + 스윙 관리* 라는 모순 좌표가 된다(9/4 KR 실측 3건 — SCREENER_DAY_SCALP_VOLATILITY
# 검색식이 SWING_BREAKOUT 셋업 위에 T08 을 씌운 조합). 나머지 정책(trail/nearest/measured_move/
# opposite_band)은 지평 중립이라 이 집합에 넣지 않는다 — 과적용 금지(§3-K 경계).
HORIZON_BOUND_TARGET_POLICIES: dict[str, str] = {TARGET_SESSION: "DAY"}
# 지평 위반 시 강등 대상(보수 = 고정 최근접 저항). 정책을 지우지 않고 **가장 보수적인 이웃**으로 옮긴다.
HORIZON_COERCED_TARGET_POLICY = TARGET_NEAREST


def coerce_target_policy_to_horizon(
    target_policy: str, horizon: str | None
) -> tuple[str, str | None]:
    """지평-구속 목표 정책을 셋업 지평에 맞춘다 (W2-3 · 순수·결정론).

    반환 = ``(effective_policy, coerced_reason|None)``. ``horizon`` 미상(None)이면 **무변경**
    (지평을 모른다는 이유로 정책을 흔들지 않는다 — honest). 구속 정책이 아니거나 지평이 맞으면 무변경.
    """
    required = HORIZON_BOUND_TARGET_POLICIES.get(target_policy)
    if required is None or horizon is None or horizon == required:
        return target_policy, None
    return (
        HORIZON_COERCED_TARGET_POLICY,
        f"target_policy_{target_policy}_requires_{required}_horizon",
    )


FAMILY_OPEN = "OPEN_UPSIDE"
FAMILY_ORB = "ORB"
FAMILY_CHASE = "CHASE"
FAMILY_RECLAIM = "RECLAIM"
FAMILY_SUPPORT = "FIXED_SUPPORT"
FAMILY_RETEST = "RETEST"
FAMILY_REVERSAL = "REVERSAL"
FAMILY_SCALP = "IMMEDIATE_SCALP"
FAMILY_CLOSE = "IMMEDIATE_CLOSE"
FAMILY_GAP = "GAP"
FAMILY_EVENT = "EVENT"
FAMILY_TREND = "TREND"
FAMILY_DEFAULT = "DEFAULT_CONSERVATIVE"

_LEG2_POLICIES = frozenset({LEG2_OFF, LEG2_RANGE_MID, LEG2_STRUCTURE})
_LEG3_POLICIES = frozenset({LEG3_OFF, LEG3_STRUCTURE_ONLY})
_TARGET_POLICIES = frozenset({
    TARGET_TRAIL, TARGET_NEAREST, TARGET_SESSION,
    TARGET_MEASURED_MOVE_CAPPED, TARGET_OPPOSITE_BAND,
})
_GATE_POLICIES = frozenset({GATE_OPEN, GATE_FIXED})


@dataclass(frozen=True)
class ScenarioTemplate:
    """시나리오 전투 양식 1개(순수·trade-inert). 가격 좌표는 소비자가 산출."""

    template_id: str
    family: str
    leg2_policy: str
    leg3_policy: str
    target_policy: str
    entry_gate_policy: str
    # ⚠️ **권위 아님**(W2-3, 2026-09-05): 지평의 SSOT 는 ``strategy_spec.resolve_horizon``(셋업의
    # ``eod_flatten``)이다. 이 힌트는 "이 가족이 통상 어느 지평에서 쓰인다"는 문서 값이며, SCREENER
    # 오버라이드가 걸리면 실제 셋업 지평과 어긋날 수 있다(9/4 실측 39/479). 어긋남의 처리 규칙 =
    # :func:`coerce_target_policy_to_horizon`(지평-구속 정책만 셋업 지평으로 강제) — playbook 행의
    # 힌트↔셋업 지평 일치는 ``trade_plan`` import-time 가드가 기계 강제한다.
    style_hint: str | None = None  # DAY | SWING | None
    # range_mid 일 때 entry1 아래 깊이 비율(0~1). 클수록 깊은 2차. prior — shadow 보정.
    leg2_range_frac: float = 0.5
    # ST5 SCREENER 오버라이드 — None = 소비자 글로벌 기본 유지.
    chase_cap_pct: float | None = None       # watcher IMMEDIATE 밴드(%, 예: 1.5)
    stale_pct_day: float | None = None       # ST4 단타 임계 fraction override
    stale_pct_swing: float | None = None     # ST4 스윙 임계 fraction override
    limit_up_near_pct: float | None = None   # 상한가 NEAR 강등 임계(% override)

    def __post_init__(self) -> None:
        if not self.template_id.strip():
            raise ValueError("ScenarioTemplate.template_id must be non-empty")
        if self.leg2_policy not in _LEG2_POLICIES:
            raise ValueError(f"leg2_policy unknown: {self.leg2_policy!r}")
        if self.leg3_policy not in _LEG3_POLICIES:
            raise ValueError(f"leg3_policy unknown: {self.leg3_policy!r}")
        if self.target_policy not in _TARGET_POLICIES:
            raise ValueError(f"target_policy unknown: {self.target_policy!r}")
        if self.entry_gate_policy not in _GATE_POLICIES:
            raise ValueError(f"entry_gate_policy unknown: {self.entry_gate_policy!r}")
        if not (0.0 < self.leg2_range_frac < 1.0):
            raise ValueError(f"leg2_range_frac must be in (0,1), got {self.leg2_range_frac}")
        for name, lo, hi in (
            ("chase_cap_pct", 0.0, 50.0),
            ("limit_up_near_pct", 0.0, 30.0),
        ):
            v = getattr(self, name)
            if v is not None and not (lo < float(v) < hi):
                raise ValueError(f"{name} must be in ({lo},{hi}), got {v!r}")
        for name in ("stale_pct_day", "stale_pct_swing"):
            v = getattr(self, name)
            if v is not None and not (0.0 < float(v) < 1.0):
                raise ValueError(f"{name} must be in (0,1), got {v!r}")


# ── 12 가족 상수 ─────────────────────────────────────────────────────────────
T01_OPEN_UPSIDE = ScenarioTemplate(
    "T01", FAMILY_OPEN, LEG2_RANGE_MID, LEG3_STRUCTURE_ONLY,
    TARGET_TRAIL, GATE_OPEN, style_hint="SWING", leg2_range_frac=0.5,
)
T02_ORB = ScenarioTemplate(
    "T02", FAMILY_ORB, LEG2_RANGE_MID, LEG3_OFF,
    TARGET_TRAIL, GATE_OPEN, style_hint="DAY", leg2_range_frac=0.5,
)
T03_CHASE = ScenarioTemplate(
    "T03", FAMILY_CHASE, LEG2_RANGE_MID, LEG3_OFF,
    TARGET_TRAIL, GATE_OPEN, style_hint="DAY", leg2_range_frac=0.35,  # 얕은 되돌림
)
T04_RECLAIM = ScenarioTemplate(
    "T04", FAMILY_RECLAIM, LEG2_RANGE_MID, LEG3_OFF,
    TARGET_NEAREST, GATE_FIXED, style_hint="DAY", leg2_range_frac=0.45,
)
T05_SUPPORT = ScenarioTemplate(
    "T05", FAMILY_SUPPORT, LEG2_RANGE_MID, LEG3_STRUCTURE_ONLY,
    TARGET_NEAREST, GATE_FIXED, style_hint="SWING", leg2_range_frac=0.5,
)
T06_RETEST = ScenarioTemplate(
    "T06", FAMILY_RETEST, LEG2_RANGE_MID, LEG3_OFF,
    TARGET_NEAREST, GATE_FIXED, style_hint="DAY", leg2_range_frac=0.5,
)
T07_REVERSAL = ScenarioTemplate(
    "T07", FAMILY_REVERSAL, LEG2_RANGE_MID, LEG3_OFF,
    TARGET_NEAREST, GATE_FIXED, style_hint="SWING", leg2_range_frac=0.5,
)
T08_SCALP = ScenarioTemplate(
    "T08", FAMILY_SCALP, LEG2_OFF, LEG3_OFF,
    TARGET_SESSION, GATE_OPEN, style_hint="DAY", leg2_range_frac=0.5,
)
T09_CLOSE_BET = ScenarioTemplate(
    "T09", FAMILY_CLOSE, LEG2_OFF, LEG3_OFF,
    TARGET_SESSION, GATE_FIXED, style_hint="DAY", leg2_range_frac=0.5,
)
T10_GAP = ScenarioTemplate(
    "T10", FAMILY_GAP, LEG2_RANGE_MID, LEG3_OFF,
    TARGET_NEAREST, GATE_FIXED, style_hint="SWING", leg2_range_frac=0.4,
)
T11_EVENT = ScenarioTemplate(
    "T11", FAMILY_EVENT, LEG2_RANGE_MID, LEG3_OFF,
    TARGET_TRAIL, GATE_OPEN, style_hint="SWING", leg2_range_frac=0.5,
)
T12_TREND = ScenarioTemplate(
    "T12", FAMILY_TREND, LEG2_STRUCTURE, LEG3_STRUCTURE_ONLY,
    TARGET_NEAREST, GATE_FIXED, style_hint="SWING", leg2_range_frac=0.5,
)
# 미등록 키 → 보수(nearest + fixed RR + range 2차)
T_DEFAULT = ScenarioTemplate(
    "T00", FAMILY_DEFAULT, LEG2_RANGE_MID, LEG3_OFF,
    TARGET_NEAREST, GATE_FIXED, style_hint=None, leg2_range_frac=0.5,
)

TEMPLATE_BY_ID: dict[str, ScenarioTemplate] = {
    t.template_id: t
    for t in (
        T01_OPEN_UPSIDE, T02_ORB, T03_CHASE, T04_RECLAIM, T05_SUPPORT, T06_RETEST,
        T07_REVERSAL, T08_SCALP, T09_CLOSE_BET, T10_GAP, T11_EVENT, T12_TREND, T_DEFAULT,
    )
}

# ── 키 → 템플릿 매핑 (playbook 11 + SCREENER 15 + candidate_type 대표) ────────
_PLAYBOOK_TEMPLATE: dict[str, ScenarioTemplate] = {
    "SWING_BREAKOUT": T01_OPEN_UPSIDE,
    "INTRADAY_ORB": T02_ORB,
    "INTRADAY_MOMENTUM_CHASE": T03_CHASE,
    "INTRADAY_VWAP_RECLAIM": T04_RECLAIM,
    "SWING_PULLBACK_BUY": T05_SUPPORT,
    "INTRADAY_PULLBACK_RETEST": T06_RETEST,
    "VALUE_PULLBACK_BUY": T07_REVERSAL,
    "WYCKOFF_SPRING": T07_REVERSAL,
    "SWING_TREND_FOLLOW": T12_TREND,
    "EVENT_GAP_FILL": T10_GAP,
    "EVENT_CONTINUATION": T11_EVENT,
}

# ST5: 동일 가족(T01) 위 SCREENER 성격 오버라이드(chase/stale 타이트닝).
_T01_MEGA_NEAR = replace(
    T01_OPEN_UPSIDE, chase_cap_pct=1.5,  # 상방 임박 — 추격 밴드 타이트(글로벌 3% → 1.5%)
)
_T01_LIMIT_UP = replace(
    T01_OPEN_UPSIDE,
    chase_cap_pct=1.0,
    stale_pct_day=0.03,
    stale_pct_swing=0.05,
    limit_up_near_pct=8.0,  # 상한가 8% 이내면 chase 강등 강화(글로벌 5%보다 넓게 NEAR 판정)
)
_T01_THEME = replace(T01_OPEN_UPSIDE, chase_cap_pct=2.0)  # 테마 동시 급등 — 중간 타이트

_SCREENER_TEMPLATE: dict[str, ScenarioTemplate] = {
    SCREENER_SWING_QUALITY: T05_SUPPORT,
    SCREENER_SEPA_STAGE2: T01_OPEN_UPSIDE,
    SCREENER_MEGA_MULTIDAY: T01_OPEN_UPSIDE,
    SCREENER_MEGA_MULTIDAY_NEAR: _T01_MEGA_NEAR,
    SCREENER_MEGA_MULTIDAY_TEMPLATE_NEAR: _T01_MEGA_NEAR,
    SCREENER_PULLBACK_MOMENTUM_LEADER: T05_SUPPORT,
    SCREENER_THEME_LEADER: _T01_THEME,
    SCREENER_LIMIT_UP_IMMINENT: _T01_LIMIT_UP,
    SCREENER_DAY_SCALP_VOLATILITY: T08_SCALP,
    SCREENER_CLOSE_BET_WHIPLASH: T09_CLOSE_BET,
    SCREENER_SUPPLY_LEADER: T05_SUPPORT,
    SCREENER_SHORT_SQUEEZE_SETUP: T01_OPEN_UPSIDE,
    SCREENER_EARNINGS_SURPRISE_DRIFT: T05_SUPPORT,
    SCREENER_52W_HIGH_LEADER: T01_OPEN_UPSIDE,
    SCREENER_SECTOR_ROTATION_LEADER: T01_OPEN_UPSIDE,
}

# coarse candidate_type → 대표 템플릿 (derive_scan_strategy ③ fallback)
_CANDIDATE_TYPE_TEMPLATE: dict[str, ScenarioTemplate] = {
    "INTRADAY_ORB": T02_ORB,
    "INTRADAY_VWAP": T04_RECLAIM,
    "INTRADAY_MOMENTUM": T03_CHASE,
    "SWING_BREAKOUT": T01_OPEN_UPSIDE,
    "SWING_PULLBACK": T05_SUPPORT,
    "SWING_TREND": T12_TREND,
    "GAP_FOLLOW": T10_GAP,
    "EVENT_DRIVEN": T11_EVENT,
}

# import-time 전수 커버 (누락 = 침묵 기본값 남발 방지)
_missing_pb = PLAYBOOKS - set(_PLAYBOOK_TEMPLATE)
if _missing_pb:
    raise RuntimeError(f"scenario_template missing playbooks: {sorted(_missing_pb)}")
_missing_scr = set(SCREENER_TAGS) - set(_SCREENER_TEMPLATE)
if _missing_scr:
    raise RuntimeError(f"scenario_template missing SCREENERS: {sorted(_missing_scr)}")
_missing_ct = CANDIDATE_TYPES - set(_CANDIDATE_TYPE_TEMPLATE)
if _missing_ct:
    raise RuntimeError(f"scenario_template missing candidate_types: {sorted(_missing_ct)}")


def resolve_scenario_template(
    *,
    scan_strategy: str | None = None,
    primary_playbook: str | None = None,
) -> ScenarioTemplate:
    """스캔 1차 라벨·primary playbook → ScenarioTemplate (순수·결정론).

    우선순위:
      1. scan_strategy ∈ SCREENER → SCREENER 매핑 (논지 검색식 우선)
      2. scan_strategy ∈ playbook / candidate_type 키
      3. primary_playbook 매핑
      4. T_DEFAULT (보수)

    SCREENER primary + underlay playbook 이 둘 다 있을 때: **템플릿 가족은 SCREENER**,
    좌표 앵커(stop_source·trigger)는 소비자가 playbook/StrategySpec 으로 해석(S5 정합).
    """
    if scan_strategy:
        if scan_strategy in _SCREENER_TEMPLATE:
            return _SCREENER_TEMPLATE[scan_strategy]
        if scan_strategy in _PLAYBOOK_TEMPLATE:
            return _PLAYBOOK_TEMPLATE[scan_strategy]
        if scan_strategy in _CANDIDATE_TYPE_TEMPLATE:
            return _CANDIDATE_TYPE_TEMPLATE[scan_strategy]
    if primary_playbook and primary_playbook in _PLAYBOOK_TEMPLATE:
        return _PLAYBOOK_TEMPLATE[primary_playbook]
    return T_DEFAULT


# ── ST4 stale breakout (가짜 깊은 돌파 대기) ─────────────────────────────────
# 현재가가 돌파 진입 레벨보다 유의미히 위 = 레벨 이미 깨진 뒤 "깊은 대기"로 위장된 좌표.
# prior: 단타 5% · 스윙 10% (현재 계약: flow_V2/strategy/plan.md · shadow 보정).
# 분모 = price (설계 verbatim). price<=entry → 아직 대기/정타 = 스테이블 아님.
STALE_BREAKOUT_PCT_DAY = 0.05
STALE_BREAKOUT_PCT_SWING = 0.10
GAP_STALE_BREAKOUT = "stale_breakout"

# SH-3.1a 도달성(owner 2026-07-21 "30만원까지 떨어지길 기다렸다 60만원에 판다는 시나리오는 비현실적 —
# 저 정도면 워치리스트"): 아래-대기 진입(눌림/지지/generic)이 현재가에서 시나리오 수명 내 도달 불가한
# 깊이 = "폭락 대기"로 위장된 좌표(011070 실사고: 현재가 592k·entry 340k). stale_breakout 의 자매
# 게이트(그쪽은 돌파가 이미 달린 위장, 이쪽은 지지가 닿지 않을 위장). 지평 = ATR/세션 x TTL 세션
# (적응형 — 고정 % 금지). 세션당 1.5 ATR = 관대한 이론 prior — 일중 range ≈ 1 ATR 에 세션 간 갭
# 성분(트루레인지의 갭 항)과 과차단 회피 마진을 더한 값. 목적은 절대 병리(실사고 12+ ATR 깊이)의
# 차단이지 경계(5~7 ATR) 대기의 검열이 아니다. 세션 수 = scenario_queue style TTL(단타 1일·스윙
# 5일) 미러 · 값은 shadow forward 보정 대상.
REACH_ATR_PER_SESSION = 1.5
REACH_SESSIONS_DAY = 1.0
REACH_SESSIONS_SWING = 5.0
# 가격 대비 절대 상한(ATR 지평과 min 결합): 급등주는 ATR 이 10~21%(2026-07-21 당일 후보 실측:
# 039030 14%·126340 21%)로 부풀어 ATR-지평만으론 -55% 대기도 통과한다. 그 깊이는 ATR 상 "도달
# 가능"해도 도달하는 순간 지지 논지가 파괴된 폭락(무효화 사유)이라 눌림 시나리오가 아니다.
# 0.30 = KR 가격제한폭(하한가 -30%/일)과 정합하는 보수 prior — 그보다 깊은 대기는 워치리스트 소관.
REACH_MAX_FRACTION_OF_PRICE = 0.30
GAP_ENTRY_UNREACHABLE = "entry_unreachable"


def stale_breakout_excess(
    price: float | None, entry: float | None,
) -> float | None:
    """``(price - entry) / price`` — 양수일 때만(price>entry). 비유한/≤0 → None."""
    if price is None or entry is None:
        return None
    try:
        p = float(price)
        e = float(entry)
    except (TypeError, ValueError):
        return None
    if not (p == p and e == e) or p <= 0.0 or e <= 0.0:
        return None
    if p <= e:
        return None
    return (p - e) / p


def is_stale_breakout(
    price: float | None,
    entry: float | None,
    *,
    eod_flatten: bool,
    day_pct: float = STALE_BREAKOUT_PCT_DAY,
    swing_pct: float = STALE_BREAKOUT_PCT_SWING,
    template: ScenarioTemplate | None = None,
) -> bool:
    """돌파 진입 레벨이 현재가 대비 임계 초과로 이미 아래에 있으면 True (ST4).

    ``eod_flatten=True``(단타) → day_pct, 아니면 swing_pct.
    ``template`` ST5 override: stale_pct_day / stale_pct_swing 이 있으면 기본 임계 대체.
    price/entry 부재·비유한 → False(판정 불능 = 폐기 안 함·fail-open).
    """
    excess = stale_breakout_excess(price, entry)
    if excess is None:
        return False
    if template is not None:
        if eod_flatten and template.stale_pct_day is not None:
            day_pct = float(template.stale_pct_day)
        if not eod_flatten and template.stale_pct_swing is not None:
            swing_pct = float(template.stale_pct_swing)
    thr = day_pct if eod_flatten else swing_pct
    if not (0.0 < thr < 1.0):
        return False
    return excess > thr


def chase_cap_pct_for(
    template: ScenarioTemplate,
    *,
    default_chase: float,
    default_reclaim: float,
    is_reclaim: bool,
) -> float:
    """ST5: 템플릿 chase_cap_pct 오버라이드 또는 글로벌 기본(reclaim/breakout)."""
    if template.chase_cap_pct is not None:
        return float(template.chase_cap_pct)
    return float(default_reclaim if is_reclaim else default_chase)
