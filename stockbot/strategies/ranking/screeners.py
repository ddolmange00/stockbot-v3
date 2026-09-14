"""A-발굴 명명 검색식(named screener) cohort 레이어 — "어떤 신호 조합이면 크게/잘 갈 후보인가".

대표님 비전(A 발굴): HTS 조건검색식처럼 **명시적 복합 검색식**으로 후보를 SELECT한다. 봇 무관
(스캐너-측 측정축) — 어느 검색식이 사후에 강세주를 잘 잡는지 forward edge로 검증(measure-then-weight,
원칙 G). flow-upgrades 참조 구현을 main engine/ 구조에 재구현(2026-07-09).

올바른 형태(원칙 G·measure-first): 탐지기 내부 수치 재유도 금지. 우리가 **이미 emit하는 이진 태그**
(specialist + enrich 통합 `RankedCandidate.engine_votes`)의 명시적 AND/OR 조합만 쓴다. 매칭 후보 =
`SCREENER_*` cohort 태그(family={}·랭킹/진입 무영향) → 부착만 하고 봇은 이것만으론 진입 안 한다.
전적 trade-inert: engine_votes 자유문자열 태그만 추가, 스키마·family 무접촉(quality_reversal_cohort 동형).

**부정 영수증(DK-18 S7(b))**: 검색식이 안 맞았을 때 "어느 조건에서 죽었는가"를 남긴다
(``SCREENER_<NAME>_DIED_AT_<GATE>`` — 검색식당 **첫 사망 게이트 1개**). 종전엔 매칭 태그만 emit 해
0발화 검색식의 병목을 역산으로만 복원할 수 있었다(실측 2026-09-03: 5종 11일 0발화의 실제 병목이
RS 맵 공백이었는데 그 사실이 후보 파일 어디에도 없었다). 게이트는 판정 함수와 **같은 테이블**을
읽는다 — ``matches_*`` 가 게이트 테이블에서 파생되므로 영수증과 판정이 이원화될 수 없다.

look-ahead-safe: 조건 태그가 전부 완료봉/reject-이전 산출물이라 검색식도 look-ahead-safe. 순수·stdlib만.
"""
from __future__ import annotations

import math
from collections.abc import Callable, Iterable
from dataclasses import dataclass, field

from stockbot.market_data.market_context.theme_cluster import (
    THEME_CLUSTER_MEMBER,
    THEME_LEADER_CANDIDATE,
)
from stockbot.markets.kr.signals.limit_up import LIMIT_UP_FAR, LIMIT_UP_MID, LIMIT_UP_NEAR

# 입력 vote 상수는 1차 출처 import(drift 방지·원칙 A).
from stockbot.strategies.signals.enrich.flow import (
    TAG_SHORT_COVER,
    TAG_SUPPLY_ACCEL,
    TAG_SUPPLY_STREAK,
)
from stockbot.strategies.signals.enrich.fundamentals import TAG_FUND_QUALITY_STRONG, TAG_SUE_PREMIUM
from stockbot.strategies.signals.enrich.momentum import TAG_RS_LEADER, TAG_SECTOR_LEADING
from stockbot.strategies.signals.specialists.momentum_pullback import (
    MPL_T1_DETECTED,
    MPL_T2_DETECTED,
    MPL_T3_DETECTED,
)
from stockbot.strategies.signals.specialists.reversal_confirmation import TAG_REVERSAL_CONFIRMED
from stockbot.strategies.signals.specialists.trend_template import (
    TREND_TEMPLATE_NEAR,
    TREND_TEMPLATE_PASS,
)
from stockbot.structure.producers.overhead_supply import (
    OVERHEAD_SUPPLY_CLEAR,
    OVERHEAD_SUPPLY_LIGHT,
)

# ── 부착 cohort 태그(측정축·family={}·랭킹/진입 무영향) ──────────────────────────
SCREENER_SWING_QUALITY = "SCREENER_SWING_QUALITY"  # 우량 스윙 풀백 후보
SCREENER_SEPA_STAGE2 = "SCREENER_SEPA_STAGE2"      # 완전 SEPA-8(Trend Template 7기준 + RS 리더)
SCREENER_MEGA_MULTIDAY = "SCREENER_MEGA_MULTIDAY"  # 며칠 크게 갈 강세(SEPA성숙+베이스돌파+거래량+RS+상방여유+천장비혼잡)
SCREENER_MEGA_MULTIDAY_NEAR = "SCREENER_MEGA_MULTIDAY_NEAR"  # MEGA 상방게이트 완화(LIMIT_UP_NEAR 허용·측정 변종)
SCREENER_MEGA_MULTIDAY_TEMPLATE_NEAR = "SCREENER_MEGA_MULTIDAY_TEMPLATE_NEAR"  # MEGA 추세게이트 완화(TEMPLATE NEAR 허용)
SCREENER_PULLBACK_MOMENTUM_LEADER = "SCREENER_PULLBACK_MOMENTUM_LEADER"  # 급등일-되돌림 눌림 대장주(donsan 3-tier)
# ── 숫자 게이트를 함께 요구하는 검색식(태그 + ScreenerContext) — A1~A3 (측정축·trade-inert) ─────────
# ⚠️day-clustering: THEME 계열 cohort 는 하루 한 이벤트가 여러 종목을 물어(day-cluster 상관 강) forward
# 측정 시 반드시 day-stratified(CMH) 로 해석한다(naive 이항 금지·signal_unit_registry 규율 승계·A1-5).
SCREENER_THEME_LEADER = "SCREENER_THEME_LEADER"          # 뉴스 테마 클러스터 대장주(멤버∧리더∧turnover floor∧NOT 상한임박)
SCREENER_DAY_SCALP_VOLATILITY = "SCREENER_DAY_SCALP_VOLATILITY"  # 단타 변동성(rvol≥2∧turnover floor∧atr%∧강마감)
SCREENER_LIMIT_UP_IMMINENT = "SCREENER_LIMIT_UP_IMMINENT"  # 상한가 임박 daily-proxy(대금급증∧강마감∧천장clear∧상한근접∧시총상한)
SCREENER_CLOSE_BET_WHIPLASH = "SCREENER_CLOSE_BET_WHIPLASH"  # 종가배팅 Whiplash(갭다운시가∧중심선회복∧양봉∧turnover floor)
# ── 배치2(2026-07-12): 커버리지 갭 4축 — 수급·숏스퀴즈·PEAD·신고가/섹터로테이션. 전부 순수 태그-조합
# (입력 태그·per-tag 측정 cohort 기배선 — 검색식 AND-조합만 부재하던 갭). day-clustering ⚠️: 수급/섹터/
# 스퀴즈는 시장 공통 flow 날에 다종목 동시 매칭(THEME 동형) → forward 해석은 day-stratified(CMH).
SCREENER_SUPPLY_LEADER = "SCREENER_SUPPLY_LEADER"            # 수급 주도주(외인/기관 연속 순매수∧리더/가속)
SCREENER_SHORT_SQUEEZE_SETUP = "SCREENER_SHORT_SQUEEZE_SETUP"  # 숏스퀴즈 셋업(숏커버 연료∧가격 강세 확인)
SCREENER_EARNINGS_SURPRISE_DRIFT = "SCREENER_EARNINGS_SURPRISE_DRIFT"  # PEAD(SUE 프리미엄∧추세/리더 방향확인)
SCREENER_52W_HIGH_LEADER = "SCREENER_52W_HIGH_LEADER"        # 52주 신고가 리더(신고가 돌파∧RS∧천장 비혼잡)
SCREENER_SECTOR_ROTATION_LEADER = "SCREENER_SECTOR_ROTATION_LEADER"  # 섹터 로테이션 리더(섹터 주도∧종목 RS 이중확인)

# ── 조건 태그 ──────────────────────────────────────────────────────────────────
# (1) import 가능 상수 없음 = producer가 f-string/리터럴로 emit → 리터럴이되 producer 소스를 핀하는
#     drift-guard(test_screeners)로 고정. STOCK_TREND_UPTREND=adapters/cohort.py f"STOCK_TREND_{state}",
#     LEVEL_CONFLUENCE_n=candidate_ranker._tag_confluence_cohorts(computed prefix), VOLUME_DRYUP·VCP·
#     MOMENTUM_52W·VOLUME_MONEY_SURGE=adapters votes=[리터럴](signal_unit_registry CHART_PATTERN_TAGS/
#     BREAKOUT_VOLUME_TAGS와 동일 값·그 튜플이 adapter 소스 re-parse로 가드되므로 멤버십으로 transitive 핀).
_TREND_UPTREND = "STOCK_TREND_UPTREND"
_CONFLUENCE_PREFIX = "LEVEL_CONFLUENCE_"
_VOLUME_DRYUP = "VOLUME_DRYUP_PULLBACK_DETECTED"
_VCP = "VCP_DETECTED"
_MOMENTUM_52W = "MOMENTUM_52W_BREAKOUT_DETECTED"
_VOLUME_MONEY_SURGE = "VOLUME_MONEY_SURGE_DETECTED"
# close_strength_engine(specialist_runner._close_strength_engine) is_strong_close 태그 = 리터럴(import
# 가능 상수 없음) → LITERAL_GUARDED_TAGS 로 producer 소스 핀(test_screeners drift-guard).
_CLOSE_STRONG = "CLOSE_STRONG"
# (2) import 바인딩(rename 시 값 동반 이동 = 드리프트 구조적 불가, 가드 불필요).
_FUND_STRONG = TAG_FUND_QUALITY_STRONG
_REVERSAL_CONFIRMED = TAG_REVERSAL_CONFIRMED
_RS_LEADER = TAG_RS_LEADER
_TREND_TEMPLATE_PASS = TREND_TEMPLATE_PASS
_TREND_TEMPLATE_NEAR = TREND_TEMPLATE_NEAR
_LIMIT_UP_FAR = LIMIT_UP_FAR
_LIMIT_UP_MID = LIMIT_UP_MID
_LIMIT_UP_NEAR = LIMIT_UP_NEAR
_OVERHEAD_CLEAR = OVERHEAD_SUPPLY_CLEAR
_OVERHEAD_LIGHT = OVERHEAD_SUPPLY_LIGHT
_MPL_T1 = MPL_T1_DETECTED
_MPL_T2 = MPL_T2_DETECTED
_MPL_T3 = MPL_T3_DETECTED
_THEME_CLUSTER_MEMBER = THEME_CLUSTER_MEMBER
_THEME_LEADER_CANDIDATE = THEME_LEADER_CANDIDATE
_SUPPLY_STREAK = TAG_SUPPLY_STREAK
_SUPPLY_ACCEL = TAG_SUPPLY_ACCEL
_SHORT_COVER = TAG_SHORT_COVER
_SUE_PREMIUM = TAG_SUE_PREMIUM
_SECTOR_LEADING = TAG_SECTOR_LEADING

# 단타 변동성 검색식 rvol 바닥 = 고정 2.0(env 아님·contract A2). turnover/atr%/시총 floor 는 env(ScreenerThresholds).
_DAY_SCALP_RVOL_MIN = 2.0

# drift-guard 대상 — import 상수가 없어 producer 소스로 핀해야 하는 exact 리터럴(prefix는 별도 처리).
# import 바인딩은 가드 불필요(위 (2)). _CLOSE_STRONG 는 close_strength_engine(specialist_runner) 소스 핀.
LITERAL_GUARDED_TAGS: tuple[str, ...] = (
    _TREND_UPTREND, _VOLUME_DRYUP, _VCP, _MOMENTUM_52W, _VOLUME_MONEY_SURGE, _CLOSE_STRONG,
)


@dataclass(frozen=True)
class ScreenerThresholds:
    """숫자 게이트 임계값(prior 기본·env 튜닝 대상 — scan_runner 가 주입). trade-inert 측정축 floor 라
    curve-fit 아님 — prior-first: 이론값으로 채우고 shadow forward edge 로 조정(원칙 G). 리터럴 근거 =
    flow_V2/strategy/README.md §1 신뢰도(Grok prior). 미주입 시 이 기본값(=prior)으로 측정."""

    theme_leader_turnover_floor_krw: float = 5e9    # 50억(테마 대장주 유동성 바닥·Grok prior)
    day_scalp_turnover_floor_krw: float = 3e10      # 300억(단타 유동성 실무컷·Grok prior)
    day_scalp_atr_pct_min: float = 0.03             # atr14/close ≥ 3%(변동성 바닥)
    limit_up_imminent_mcap_cap_krw: float = 2e12    # 2조(초대형 상한가 희소 → 상한)
    close_bet_turnover_floor_krw: float = 5e9       # 50억(종가배팅 Whiplash 유니버스 유동성 바닥·systrader79 팁 prior)


@dataclass(frozen=True)
class ScreenerContext:
    """검색식이 태그 외에 참조하는 per-candidate 숫자 특성 + 임계값(candidate_ranker 가 bar 에서 구성).
    turnover/atr_pct None = 산출 불가(honest) → 그 floor 를 요구하는 검색식은 불매칭(날조 금지·원칙 A)."""

    turnover_krw: float | None
    market_cap_krw: float
    rvol: float
    atr_pct: float | None
    # 종가배팅 Whiplash(B3) 입력 — 당일 OHLC + 전일 저가. None/비유한/비양수 = 산출 불가(honest·날조 금지)
    # → Whiplash 검색식만 불매칭. 실배선(candidate_ranker)은 bar 에서 항상 채우며, 순수-태그/구 호출부는
    # 기본 None(추가 필드 미주입 → Whiplash skip = 기존 출력 무변경).
    day_open: float | None = None
    day_high: float | None = None
    day_low: float | None = None
    day_close: float | None = None
    prev_low: float | None = None
    thresholds: ScreenerThresholds = field(default_factory=ScreenerThresholds)


# ── 게이트 분해(판정·부정 영수증 단일 SSOT) ────────────────────────────────────
# 각 검색식은 **이름 붙은 게이트의 순서 있는 AND 목록**이다. ``matches_*`` 는 이 목록에서 파생되고
# (전 게이트 통과 == 매칭), 부정 영수증은 같은 목록의 **첫 실패 게이트**를 읽는다 — 판정과 영수증이
# 구조적으로 같은 소스라 이원화가 불가능하다(원칙 F). 게이트 이름은 조건의 실명이며 vocabulary
# (``SCREENER_DEATH_TAGS``)로 고정된다 — 무한 카디널리티 태그가 아니다(F3 ASOF 사고 회피).
_GatePredicate = Callable[[frozenset[str], ScreenerContext | None], bool]
_Gate = tuple[str, _GatePredicate]


@dataclass(frozen=True)
class ScreenerSpec:
    """(cohort 태그, 순서 있는 게이트 목록, 숫자 컨텍스트 요구 여부)."""

    tag: str
    gates: tuple[_Gate, ...]
    requires_context: bool = False


def _first_failed_gate(
    spec: ScreenerSpec, votes: frozenset[str], ctx: ScreenerContext | None
) -> str | None:
    """첫 실패 게이트 이름(전부 통과 → None). 순수·단락 평가(뒤 게이트는 안 본다)."""
    for name, predicate in spec.gates:
        if not predicate(votes, ctx):
            return name
    return None


def _spec_matches(
    spec: ScreenerSpec, votes: frozenset[str], ctx: ScreenerContext | None
) -> bool:
    """검색식 매칭 = 전 게이트 통과. ``matches_*`` 의 단일 구현."""
    return _first_failed_gate(spec, votes, ctx) is None


def _turnover_gate(floor_of: Callable[[ScreenerThresholds], float]) -> _GatePredicate:
    """거래대금 floor 게이트(컨텍스트 부재/거래대금 None = 불통과 — honest, 날조 금지)."""
    return lambda _v, c: c is not None and _turnover_ok(c.turnover_krw, floor_of(c.thresholds))


# 공유 게이트 — 같은 조건이 여러 검색식에 나오면 **같은 이름**을 써야 사망 분포가 합산 가능하다.
_G_RS_LEADER: _Gate = ("RS_LEADER", lambda v, _c: _RS_LEADER in v)
_G_BASE_BREAKOUT: _Gate = ("BASE_BREAKOUT", lambda v, _c: _VCP in v or _MOMENTUM_52W in v)
_G_VOLUME_SUPPORT: _Gate = (
    "VOLUME_SUPPORT", lambda v, _c: _VOLUME_DRYUP in v or _VOLUME_MONEY_SURGE in v,
)
_G_OVERHEAD_NOT_HEAVY: _Gate = (
    "OVERHEAD_NOT_HEAVY", lambda v, _c: _OVERHEAD_CLEAR in v or _OVERHEAD_LIGHT in v,
)
_G_CLOSE_STRONG: _Gate = ("CLOSE_STRONG", lambda v, _c: _CLOSE_STRONG in v)
_G_TREND_TEMPLATE_PASS: _Gate = (
    "TREND_TEMPLATE_PASS", lambda v, _c: _TREND_TEMPLATE_PASS in v,
)
_G_UPSIDE_ROOM: _Gate = (
    "UPSIDE_ROOM", lambda v, _c: _LIMIT_UP_FAR in v or _LIMIT_UP_MID in v,
)

_SPEC_SWING_QUALITY = ScreenerSpec(SCREENER_SWING_QUALITY, (
    ("TREND_UPTREND", lambda v, _c: _TREND_UPTREND in v),
    ("SUPPORT_CONFLUENCE", lambda v, _c: any(t.startswith(_CONFLUENCE_PREFIX) for t in v)),
    ("VOLUME_DRYUP_PULLBACK", lambda v, _c: _VOLUME_DRYUP in v),
    ("FUND_QUALITY_STRONG", lambda v, _c: _FUND_STRONG in v),
    ("REVERSAL_CONFIRMED", lambda v, _c: _REVERSAL_CONFIRMED in v),
    _G_RS_LEADER,
))
_SPEC_SEPA_STAGE2 = ScreenerSpec(SCREENER_SEPA_STAGE2, (
    _G_TREND_TEMPLATE_PASS,
    _G_RS_LEADER,
))
_SPEC_MEGA_MULTIDAY = ScreenerSpec(SCREENER_MEGA_MULTIDAY, (
    _G_TREND_TEMPLATE_PASS,
    _G_BASE_BREAKOUT, _G_VOLUME_SUPPORT, _G_RS_LEADER, _G_OVERHEAD_NOT_HEAVY,
    _G_UPSIDE_ROOM,
))
_SPEC_MEGA_MULTIDAY_NEAR = ScreenerSpec(SCREENER_MEGA_MULTIDAY_NEAR, (
    _G_TREND_TEMPLATE_PASS,
    _G_BASE_BREAKOUT, _G_VOLUME_SUPPORT, _G_RS_LEADER, _G_OVERHEAD_NOT_HEAVY,
    ("UPSIDE_ROOM_NEAR_OK",
     lambda v, _c: _LIMIT_UP_FAR in v or _LIMIT_UP_MID in v or _LIMIT_UP_NEAR in v),
))
_SPEC_MEGA_MULTIDAY_TEMPLATE_NEAR = ScreenerSpec(SCREENER_MEGA_MULTIDAY_TEMPLATE_NEAR, (
    ("TREND_TEMPLATE_PASS_OR_NEAR",
     lambda v, _c: _TREND_TEMPLATE_PASS in v or _TREND_TEMPLATE_NEAR in v),
    _G_BASE_BREAKOUT, _G_VOLUME_SUPPORT, _G_RS_LEADER, _G_OVERHEAD_NOT_HEAVY,
    _G_UPSIDE_ROOM,
))
_SPEC_PULLBACK_MOMENTUM_LEADER = ScreenerSpec(SCREENER_PULLBACK_MOMENTUM_LEADER, (
    ("PULLBACK_TIER", lambda v, _c: _MPL_T1 in v or _MPL_T2 in v or _MPL_T3 in v),
    ("LEADER_RS_OR_THEME", lambda v, _c: _RS_LEADER in v or _THEME_LEADER_CANDIDATE in v),
))
_SPEC_SUPPLY_LEADER = ScreenerSpec(SCREENER_SUPPLY_LEADER, (
    ("SUPPLY_STREAK", lambda v, _c: _SUPPLY_STREAK in v),
    ("RS_LEADER_OR_SUPPLY_ACCEL", lambda v, _c: _RS_LEADER in v or _SUPPLY_ACCEL in v),
))
_SPEC_SHORT_SQUEEZE_SETUP = ScreenerSpec(SCREENER_SHORT_SQUEEZE_SETUP, (
    ("SHORT_COVER_FUEL", lambda v, _c: _SHORT_COVER in v),
    ("PRICE_IGNITION", lambda v, _c: _CLOSE_STRONG in v or _VOLUME_MONEY_SURGE in v),
))
_SPEC_EARNINGS_SURPRISE_DRIFT = ScreenerSpec(SCREENER_EARNINGS_SURPRISE_DRIFT, (
    ("SUE_PREMIUM", lambda v, _c: _SUE_PREMIUM in v),
    ("DRIFT_DIRECTION", lambda v, _c: _TREND_UPTREND in v or _RS_LEADER in v),
))
_SPEC_52W_HIGH_LEADER = ScreenerSpec(SCREENER_52W_HIGH_LEADER, (
    ("MOMENTUM_52W_BREAKOUT", lambda v, _c: _MOMENTUM_52W in v),
    _G_RS_LEADER,
    _G_OVERHEAD_NOT_HEAVY,
))
_SPEC_SECTOR_ROTATION_LEADER = ScreenerSpec(SCREENER_SECTOR_ROTATION_LEADER, (
    ("SECTOR_LEADING", lambda v, _c: _SECTOR_LEADING in v),
    _G_RS_LEADER,
))
_SPEC_THEME_LEADER = ScreenerSpec(SCREENER_THEME_LEADER, (
    ("THEME_CLUSTER_MEMBER", lambda v, _c: _THEME_CLUSTER_MEMBER in v),
    ("THEME_LEADER_CANDIDATE", lambda v, _c: _THEME_LEADER_CANDIDATE in v),
    ("TURNOVER_FLOOR", _turnover_gate(lambda t: t.theme_leader_turnover_floor_krw)),
    ("NOT_LIMIT_UP_NEAR", lambda v, _c: _LIMIT_UP_NEAR not in v),
), requires_context=True)
_SPEC_DAY_SCALP_VOLATILITY = ScreenerSpec(SCREENER_DAY_SCALP_VOLATILITY, (
    ("RVOL_MIN", lambda _v, c: c is not None and c.rvol >= _DAY_SCALP_RVOL_MIN),
    ("TURNOVER_FLOOR", _turnover_gate(lambda t: t.day_scalp_turnover_floor_krw)),
    ("ATR_PCT_MIN", lambda _v, c: (
        c is not None and c.atr_pct is not None
        and c.atr_pct >= c.thresholds.day_scalp_atr_pct_min
    )),
    _G_CLOSE_STRONG,
), requires_context=True)
_SPEC_LIMIT_UP_IMMINENT = ScreenerSpec(SCREENER_LIMIT_UP_IMMINENT, (
    ("VOLUME_MONEY_SURGE", lambda v, _c: _VOLUME_MONEY_SURGE in v),
    _G_CLOSE_STRONG,
    _G_OVERHEAD_NOT_HEAVY,
    ("LIMIT_UP_PROXIMITY", lambda v, _c: _LIMIT_UP_NEAR in v or _LIMIT_UP_MID in v),
    # mcap 결측/0 = 불통(honest-skip) — 0-for-missing 이 "소형주"로 침묵 통과하는 결합 차단(원칙 J).
    ("MCAP_CAP", lambda _v, c: (
        c is not None and c.market_cap_krw > 0
        and c.market_cap_krw <= c.thresholds.limit_up_imminent_mcap_cap_krw
    )),
), requires_context=True)
_SPEC_CLOSE_BET_WHIPLASH = ScreenerSpec(SCREENER_CLOSE_BET_WHIPLASH, (
    # OHLC/전일저가 결측·비유한·비양수 = 산출 불가(honest-skip) → 이 게이트에서 사망.
    ("OHLC_USABLE", lambda _v, c: _whiplash_ohlc(c) is not None),
    ("GAP_DOWN_OPEN", lambda _v, c: (b := _whiplash_ohlc(c)) is not None and b[0] < b[4]),
    ("MIDPOINT_RECLAIM",
     lambda _v, c: (b := _whiplash_ohlc(c)) is not None and b[3] > (b[1] + b[2]) / 2),
    ("BULL_CANDLE", lambda _v, c: (b := _whiplash_ohlc(c)) is not None and b[3] > b[0]),
    ("TURNOVER_FLOOR", _turnover_gate(lambda t: t.close_bet_turnover_floor_krw)),
), requires_context=True)

# 평가 순서 = 종전 (순수 태그 검색식) → (숫자 게이트 검색식). cohort 출력 순서와 SCREENER_TAGS
# (= derive_scan_strategy tie-break · matrix/scenario_template 드리프트 가드) 순서를 보존한다.
_SPECS: tuple[ScreenerSpec, ...] = (
    _SPEC_SWING_QUALITY,
    _SPEC_SEPA_STAGE2,
    _SPEC_MEGA_MULTIDAY,
    _SPEC_MEGA_MULTIDAY_NEAR,
    _SPEC_MEGA_MULTIDAY_TEMPLATE_NEAR,
    _SPEC_PULLBACK_MOMENTUM_LEADER,
    _SPEC_SUPPLY_LEADER,
    _SPEC_SHORT_SQUEEZE_SETUP,
    _SPEC_EARNINGS_SURPRISE_DRIFT,
    _SPEC_52W_HIGH_LEADER,
    _SPEC_SECTOR_ROTATION_LEADER,
    _SPEC_THEME_LEADER,
    _SPEC_DAY_SCALP_VOLATILITY,
    _SPEC_LIMIT_UP_IMMINENT,
    _SPEC_CLOSE_BET_WHIPLASH,
)


def matches_swing_quality(engine_votes: Iterable[str]) -> bool:
    """통합 engine_votes가 SWING_QUALITY 검색식(6 AND)을 만족하면 True. 순수·부수효과 없음.

    조건: 추세 정배열(STOCK_TREND_UPTREND) ∧ 지지 confluence(LEVEL_CONFLUENCE_*) ∧ 거래량 dry-up
    풀백(VOLUME_DRYUP_PULLBACK_DETECTED) ∧ 펀더 우량(FUND_QUALITY_STRONG) ∧ 반전 확정(=falling-knife
    아님, REVERSAL_CANDLE_CONFIRMED) ∧ 상대강도 리더(RS_LEADER).
    """
    return _spec_matches(_SPEC_SWING_QUALITY, frozenset(engine_votes), None)


def matches_sepa_stage2(engine_votes: Iterable[str]) -> bool:
    """통합 engine_votes가 완전 SEPA-8(Minervini Stage-2)을 만족하면 True. 순수·부수효과 없음.

    Minervini Trend Template 8기준 = 가격/MA/52주 구조 7기준(TREND_TEMPLATE_PASS — trend_template_engine
    producer, 슬라이스2) ∧ RS Rating 리더(#8, RS_LEADER = main RS≥80 — Minervini 원문 ≥70보다 엄격). producer가
    7기준을 판정하고 이 검색식이 RS를 AND해 8기준을 완성한다(관심사 분리: RS는 별도 rs_rating 엔진 축·프리마켓
    top-500 커버리지). SWING_QUALITY와 달리 순수 추세-성숙+상대강도 축(펀더/반전/confluence 무관).
    """
    return _spec_matches(_SPEC_SEPA_STAGE2, frozenset(engine_votes), None)


def matches_mega_multiday(engine_votes: Iterable[str]) -> bool:
    """통합 engine_votes가 MEGA_MULTIDAY 검색식을 만족하면 True. 순수·부수효과 없음.

    "며칠에 걸쳐 크게 갈 강세" = SEPA Stage-2 성숙(TREND_TEMPLATE_PASS) AND MEGA 공통 4게이트(BASE_BREAKOUT·
    VOLUME_SUPPORT·RS_LEADER·OVERHEAD_NOT_HEAVY — 세 변종이 같은 이름의 게이트를 공유한다)
    AND 상방 여유(상한가까지 FAR/MID = NEAR 제외). 내부 OR는 중복/등가 신호 완화(단일 AND면 과소발화·recall
    손실)·바깥 AND는 강세 성숙+상방 여력을 동시 요구. SWING_QUALITY보다 엄격(추세 완성 TREND_TEMPLATE_PASS=7/7
    요구). MEGA_MULTIDAY 매칭 후보는 SEPA_STAGE2도 동반 매칭(포함관계·측정 축 겹침 정상). 두 완화 변종
    (_NEAR·_TEMPLATE_NEAR)의 부분집합. measure-then-weight(원칙 G): 부착만·봇은 이것만으론 진입 안 함.
    """
    return _spec_matches(_SPEC_MEGA_MULTIDAY, frozenset(engine_votes), None)


def matches_mega_multiday_near(engine_votes: Iterable[str]) -> bool:
    """MEGA_MULTIDAY 상방 게이트 완화 변종 — LIMIT_UP_NEAR도 허용. 순수·부수효과 없음.

    MEGA_MULTIDAY와 동일하되 상방 여유 게이트가 (FAR 또는 MID 또는 NEAR): 상한가 임박(NEAR)은 momentum/exhaustion
    양면이라 대박형엔 near-limit 러너도 포함될 수 있다(limit_up producer 주석). MEGA_MULTIDAY ⊂ 이 변종(상방
    게이트 상위집합). 별도 cohort로 등록해 "엄격(NEAR 제외) vs 완화(NEAR 포함)" 중 어느 쪽이 그날 강세주를 더
    잘 잡나 forward edge로 측정(measure-first). 현 MEGA_MULTIDAY 판정은 무변경.
    """
    return _spec_matches(_SPEC_MEGA_MULTIDAY_NEAR, frozenset(engine_votes), None)


def matches_mega_multiday_template_near(engine_votes: Iterable[str]) -> bool:
    """MEGA_MULTIDAY 추세 게이트 완화 변종 — TREND_TEMPLATE_NEAR도 허용. 순수·부수효과 없음.

    MEGA_MULTIDAY와 동일하되 추세 게이트가 (TREND_TEMPLATE_PASS 또는 NEAR): 7기준 근접(NEAR=near_min~6 충족)도
    포함해 추세 완성 요구를 완화한다. MEGA_MULTIDAY ⊂ 이 변종(추세 게이트 상위집합). 별도 cohort로 등록해
    "완성(PASS만) vs 근접 포함(PASS 또는 NEAR)" 중 어느 쪽이 recall↑하며 forward edge를 유지하나 측정(measure-first).
    현 MEGA_MULTIDAY 판정은 무변경.
    """
    return _spec_matches(_SPEC_MEGA_MULTIDAY_TEMPLATE_NEAR, frozenset(engine_votes), None)


def matches_pullback_momentum_leader(engine_votes: Iterable[str]) -> bool:
    """통합 engine_votes가 PULLBACK_MOMENTUM_LEADER(donsan 급등일-되돌림 눌림 대장주)를 만족하면 True.

    급등일-되돌림 눌림 tier (MPL_T1/MPL_T2/MPL_T3 중 하나 — momentum_pullback 디텍터) ∧ 대장주 게이트
    (RS_LEADER OR THEME_LEADER_CANDIDATE — A1-3 v1). 대장주 = 전체 횡단면 상대강도 상위(RS_LEADER) **또는**
    뉴스 테마 클러스터의 대장주(THEME_LEADER_CANDIDATE·scan_orchestrator 배선) — donsan "테마/섹터 대장주만"
    을 이 두 축으로 근사. 확장 방향(RS-only ⊂ RSORtheme)이라 종전 매칭 집합은 부분집합으로 보존(축소 0).
    tier(얕은/깊은 되돌림)는 구별 없이 매칭 — 진입 대기 방식(T1/T2 지지 대기 vs T3 반전확인)은 스캔→진입
    매트릭스가 조건부 결정. measure-then-weight(원칙 G): 부착만·봇은 이것만으론 진입 안 함.
    """
    return _spec_matches(_SPEC_PULLBACK_MOMENTUM_LEADER, frozenset(engine_votes), None)


def _turnover_ok(turnover: float | None, floor: float) -> bool:
    """거래대금 floor 통과. None(산출 불가) = 불통과(honest — floor 요구 검색식은 매칭 안 됨)."""
    return turnover is not None and turnover >= floor


def _whiplash_ohlc(
    ctx: ScreenerContext | None,
) -> tuple[float, float, float, float, float] | None:
    """Whiplash 입력 정규화 → ``(open, high, low, close, prev_low)`` 또는 None(산출 불가).

    결측·비유한·비양수는 전부 None = honest-skip(날조 금지). 기하 게이트 3종이 이 한 함수를 읽어
    "값이 없어서 죽었나(OHLC_USABLE) vs 조건이 안 맞아서 죽었나"가 영수증에서 갈린다.
    """
    if ctx is None:
        return None
    o, h, lo, c, pl = ctx.day_open, ctx.day_high, ctx.day_low, ctx.day_close, ctx.prev_low
    if o is None or h is None or lo is None or c is None or pl is None:
        return None
    if not (
        math.isfinite(o) and math.isfinite(h) and math.isfinite(lo)
        and math.isfinite(c) and math.isfinite(pl) and min(o, h, lo, c, pl) > 0
    ):
        return None
    return (o, h, lo, c, pl)


def matches_theme_leader(engine_votes: Iterable[str], ctx: ScreenerContext) -> bool:
    """뉴스 테마 클러스터 대장주 검색식(A1-2). 순수·부수효과 없음.

    THEME_CLUSTER_MEMBER ∧ THEME_LEADER_CANDIDATE(멤버∧리더 — scan_orchestrator 배선) ∧ 당일 거래대금
    ≥ turnover floor(유동성 바닥) ∧ NOT LIMIT_UP_NEAR(상한가 임박 과열 추격을 분리 측정 — Grok prior).
    리더 판정(클러스터 내 turnover rank ≤2 OR RS_LEADER)은 상류 assign_theme_membership 이 THEME_LEADER_
    CANDIDATE 태그로 이미 확정, 여기선 절대 turnover floor 만 추가 게이트한다.
    """
    return _spec_matches(_SPEC_THEME_LEADER, frozenset(engine_votes), ctx)


def matches_day_scalp_volatility(engine_votes: Iterable[str], ctx: ScreenerContext) -> bool:
    """단타 변동성 검색식 daily-proxy(A2·screener_design.md:47). 순수·부수효과 없음.

    rvol ≥ 2.0(고정) ∧ 당일 거래대금 ≥ turnover floor(단타 유동성 바닥) ∧ atr14/close ≥ atr% 바닥(변동성
    상위) ∧ CLOSE_STRONG(강한 마감 = close_strength_engine 태그). intraday 완성(체결강도·분봉 rvol·전일고
    돌파)은 B2 트랙 — 이 단계는 일봉 proxy 로 "그날 크게 움직인 유동 변동성주" cohort 를 측정.
    """
    return _spec_matches(_SPEC_DAY_SCALP_VOLATILITY, frozenset(engine_votes), ctx)


def matches_limit_up_imminent(engine_votes: Iterable[str], ctx: ScreenerContext) -> bool:
    """상한가 임박 검색식 daily-proxy(A3·screener_design.md:46). 순수·부수효과 없음.

    VOLUME_MONEY_SURGE(대금 급증) ∧ CLOSE_STRONG(강한 마감) ∧ 천장 비혼잡(OVERHEAD_SUPPLY CLEAR/LIGHT =
    HEAVY 제외) ∧ (LIMIT_UP_NEAR OR LIMIT_UP_MID — 상한가 근접) ∧ 시총 ≤ cap(초대형 상한가 희소 → 상한).
    intraday 완성(체결강도 raw·OBI·분봉 rvol·전일고 돌파)은 B2 트랙 — 이 단계는 일봉 proxy cohort 측정.
    """
    return _spec_matches(_SPEC_LIMIT_UP_IMMINENT, frozenset(engine_votes), ctx)


def matches_close_bet_whiplash(engine_votes: Iterable[str], ctx: ScreenerContext) -> bool:
    """종가배팅 Whiplash 검색식 daily-proxy(B3·측정축·trade-inert). 순수·부수효과 없음.

    Whiplash 3조건(systrader79 블로그 prior — 단일출처·정직 표기) + turnover floor(유니버스 유동성):
    ① 당일 시가 < 전일 저가(갭다운/약세 오픈) ② 당일 종가 > (당일 고가+저가)/2(중심선 상회 회복)
    ③ 양봉(종가 > 시가) ④ 당일 거래대금 ≥ turnover floor. 매칭 후보는 종가 단일가에 사서 익일 시가에
    청산하는 overnight cohort(JFE 2019 Lou-Polk-Skouras overnight premium 문헌) — v0 = 태그만(집행
    배선 없음·종가 단일가 진입은 후속·평일 probe 게이트). ``engine_votes`` 는 태그 조합을 안 쓰는 순수
    OHLC 검색식이라 미참조(_NUMERIC_SCREENERS 시그니처 정합용). OHLC/전일저가 결측·비유한·비양수 = honest-
    skip(불매칭·날조 금지). overnight(close→next open) 수익 분해 측정 = 후속(기존 per-tag forward 가 커버).
    """
    return _spec_matches(_SPEC_CLOSE_BET_WHIPLASH, frozenset(engine_votes), ctx)


def matches_supply_leader(engine_votes: Iterable[str]) -> bool:
    """수급 주도주 검색식(배치2). 순수·부수효과 없음.

    SUPPLY_FOREIGN_INST_STREAK(외인/기관 연속 순매수 성립 — supply_flow 엔진 qualifies) ∧
    (RS_LEADER OR SUPPLY_ACCELERATING — 횡단면 리더이거나 수급이 가속 중). 노리는 현상 = 기관/외인
    매집이 진행 중인 리더(수급이 가격을 선행하는 KR 시장 구조·flow_cohort per-tag 측정과 동축의 명시
    SELECT). 유동성 floor 는 상류 hard filter(LiquidityFilter)가 담당 — 검색식 자체 floor 없음(v1·
    THEME 와 달리 flash-name 노이즈 아닌 잔존 유니버스 대상). measure-then-weight: 부착만.
    """
    return _spec_matches(_SPEC_SUPPLY_LEADER, frozenset(engine_votes), None)


def matches_short_squeeze_setup(engine_votes: Iterable[str]) -> bool:
    """숏스퀴즈 셋업 검색식(배치2). 순수·부수효과 없음.

    SHORT_COVER_CANDIDATE(공매도/대차 감소 = 숏커버 연료 — short_interest 엔진) ∧ (CLOSE_STRONG OR
    VOLUME_MONEY_SURGE — 가격/대금 강세 확인). 연료(숏 포지션 청산 압력)만으론 방향이 없다 — 강세
    트리거가 붙어야 스퀴즈 후보(연료∧점화 2축 AND). 노리는 현상 = 숏커버 강제 매수 유입의 비대칭 상방.
    """
    return _spec_matches(_SPEC_SHORT_SQUEEZE_SETUP, frozenset(engine_votes), None)


def matches_earnings_surprise_drift(engine_votes: Iterable[str]) -> bool:
    """어닝 서프라이즈 드리프트(PEAD) 검색식(배치2). 순수·부수효과 없음.

    SUE_EARNINGS_PREMIUM(표준화 어닝 서프라이즈 프리미엄 — fundamentals 엔진) ∧ (STOCK_TREND_UPTREND
    OR RS_LEADER — 드리프트 방향 확인). 노리는 현상 = post-earnings announcement drift(발표 후 수 주
    상방 지속 — 고전 알파·Bernard-Thomas 계열 문헌). 서프라이즈 단독은 하락 중 종목도 잡으므로 추세/
    상대강도 방향 확인을 AND(드리프트는 기존 방향의 지속이지 반전이 아님).
    """
    return _spec_matches(_SPEC_EARNINGS_SURPRISE_DRIFT, frozenset(engine_votes), None)


def matches_52w_high_leader(engine_votes: Iterable[str]) -> bool:
    """52주 신고가 리더 검색식(배치2). 순수·부수효과 없음.

    MOMENTUM_52W_BREAKOUT_DETECTED(52주 신고가 돌파 — momentum 엔진) ∧ RS_LEADER ∧ 천장 비혼잡
    (OVERHEAD CLEAR/LIGHT — 신고가 위 매물대 부재 = 저항 진공). MEGA_MULTIDAY 와의 차이 = 추세템플릿·
    거래량 게이트 없는 **신고가 단독 축**(MEGA ⊂ 이 검색식과 부분 겹침 정상 — 어느 조합이 forward
    edge 를 더 잘 잡나 분리 측정). 노리는 현상 = 신고가 돌파 후 오버행 없는 가격 진공 지속.
    """
    return _spec_matches(_SPEC_52W_HIGH_LEADER, frozenset(engine_votes), None)


def matches_sector_rotation_leader(engine_votes: Iterable[str]) -> bool:
    """섹터 로테이션 리더 검색식(배치2). 순수·부수효과 없음.

    SECTOR_LEADING(종목이 속한 섹터가 시장 대비 주도 — sector_rs 엔진) ∧ RS_LEADER(종목 자체도 횡단면
    리더). 노리는 현상 = 로테이션 수혜 이중확인(주도 섹터 x 그 안의 주도 종목 — 섹터 모멘텀과 종목
    모멘텀의 교집합이 단독 축보다 지속성 높다는 상대강도 문헌 계열). 단독 태그는 per-tag cohort 가
    이미 측정 — 이 검색식은 교집합의 추가 edge 를 분리 측정한다.
    """
    return _spec_matches(_SPEC_SECTOR_ROTATION_LEADER, frozenset(engine_votes), None)


# 등록(signal_unit_registry)·drift-guard용 — 부착 가능한 모든 검색식 cohort 태그(순수 + 숫자게이트).
# 순서 = _SPECS 순서(순수 태그 11종 → 숫자 게이트 4종) = 종전과 동일.
SCREENER_TAGS: tuple[str, ...] = tuple(spec.tag for spec in _SPECS)

# ── 부정 영수증 vocabulary ─────────────────────────────────────────────────────
SCREENER_DEATH_INFIX = "_DIED_AT_"


def screener_death_tag(screener_tag: str, gate_name: str) -> str:
    """``SCREENER_<NAME>_DIED_AT_<GATE>`` 조립(태그 문자열 SSOT — 리터럴 재작성 금지)."""
    return f"{screener_tag}{SCREENER_DEATH_INFIX}{gate_name}"


# 발행 가능한 부정 영수증 태그 전량(검색식 x 게이트). **유한 고정 vocabulary** 라 무한 카디널리티
# 태그(F3 ASOF 사고)가 아니다 — signal_unit_registry 등록·측정 대상으로 쓸 수 있다.
SCREENER_DEATH_TAGS: tuple[str, ...] = tuple(
    screener_death_tag(spec.tag, name) for spec in _SPECS for name, _ in spec.gates
)


def compute_screener_cohorts(
    votes: Iterable[str],
    *,
    context: ScreenerContext | None = None,
    death_receipts: bool = False,
) -> list[str]:
    """통합 engine_votes에 매칭되는 검색식의 cohort 태그 리스트(없으면 []). 순수·부수효과 없음.

    호출부(candidate_ranker._build_ranked)가 ``votes.extend`` 로 부착. family 무주입·trade-inert —
    forward edge 측정으로 "어느 검색식이 강세주를 잘 잡나" 사후 검증(measure-then-weight, 원칙 G).
    ``context`` 주입 시(랭커 경로) 숫자 게이트 검색식(A1~A3)도 평가; 미주입(순수 태그 테스트/구 호출부)
    이면 숫자 게이트 검색식은 skip(숫자 없이 floor 판정 불가·honest) → 기존 순수 태그 출력 무변경.

    ``death_receipts=True``(랭커 경로) 면 **미매칭 검색식마다 첫 사망 게이트 태그 1개**를 뒤에 덧붙인다
    (검색식당 최대 1개 = 상한 ``len(SCREENER_TAGS)``). 기본 False 인 이유는 이 함수가 "매칭 cohort 목록"
    계약으로 여러 곳에서 읽히기 때문 — 영수증은 opt-in 관측 채널이고, 매칭 태그 목록·순서는 어느
    모드에서도 동일하다(영수증은 항상 그 뒤에 온다).
    """
    vs = frozenset(votes)
    evaluated = [
        (spec, _first_failed_gate(spec, vs, context))
        for spec in _SPECS
        if context is not None or not spec.requires_context
    ]
    tags = [spec.tag for spec, failed in evaluated if failed is None]
    if death_receipts:
        tags.extend(
            screener_death_tag(spec.tag, failed)
            for spec, failed in evaluated
            if failed is not None
        )
    return tags
