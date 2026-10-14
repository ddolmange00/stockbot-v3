"""LevelMap — 멀티TF confluence 레벨 존 병합기 (S0D Phase1 L-6).

종목 하나의 확정 레벨 스칼라들(주봉/일봉 구조/거래량 프로파일/이평/패턴/피보/intraday)을 하나의
멀티TF 레벨 존 맵으로 병합한다. research/03 §7(confluence 스코어링) 스펙:

  strength = Σ over member levels [ source_weight(=TF 가중) ]  +  diversity_bonus(고유 소스계열 수)

각 소스의 TF 가중치·병합 톨러런스·다양성 보너스는 **문헌 prior**(§7 Step3 권장 초기값)이며 전부
``LevelMapParams`` 로 노출 → 로더 경계(order_loop main)에서 env(LEVELMAP_*) 주입·shadow forward 보정
(prior-first SOP·원칙 G). 하드코딩 단정 아님.

순수·결정론(입력 정렬 후 greedy 클러스터·dict 순서 무관)·look-ahead 무관(입력이 이미 확정 레벨)·
honest(수집 레벨 0개 → 빈 zone 리스트). ``limit_up_price`` 는 zone 이 아니라 hard ceiling 별도 반환
(KR ±30% 하드 천장 — 클램프 의미 보존, limit_up.py 정합). ``prior_close`` 는 정적 VI 상방 트리거가
(prior_close x1.10 = 매매정지 유사벽 — L-7·research/03 E1 §8)를 ``vi_static_up`` 안내 레벨로 별도 반환.

재사용 판단: ``trade.levels.producers.level_confluence.compute_level_confluence`` 는 flat ``Sequence
[float]`` 만 받아 source/weight 메타를 못 실어 나른다(strength = Σ source_weight x diversity 계산 불가).
시그니처가 맞지 않아 동형 클러스터 primitive(첫값+tol greedy·transitive-drift 차단)만 같은 규율로
재현하고, 소스 태그·가중을 함께 운반하는 전용 병합기로 신설한다.

의존 방향: engine/strategy → engine/shared 만(candidate_schema.KeyLevels). 상위 레이어 import 금지.
"""
from __future__ import annotations

import math
from collections.abc import Sequence
from dataclasses import dataclass
from typing import TYPE_CHECKING

from stockbot.shared.contracts.candidate_schema import KeyLevels
from stockbot.structure.cluster import cluster_levels
from stockbot.structure.producers._swings import Swing, detect_swings

if TYPE_CHECKING:  # 타입 전용 — 완료 일봉(.high/.low/.close) 구조 타입(런타임 결합 회피)
    from stockbot.strategies.signals.specialists._util import DailyBarLike

# ── 소스 → TF 가중 prior (research/03 §7 Step3 권장 초기값) ────────────────────────────────────
# 문헌 tf_weight{W:3.0, D:2.0, 60m:1.3, 30m:1.0, 5m:0.7} + source_weight 를 V3 KeyLevels 필드로 사상.
# 주봉 = W(3.0)·일봉 구조/거래량 프로파일 = D(2.0)·이평/패턴 = 동적/투영(1.5)·피보 = 보조(1.0)·
# intraday(전고저/ORB/VWAP) = 당일(1.0). 각 값은 prior 이며 shadow forward 로 어느 소스가 실제
# 반응 예측력이 있는지 측정·보정한다(§7 ④c·원칙 G). 하드코딩 단정 금지.
_DEFAULT_WEIGHT_WEEKLY = 3.0        # LEVELMAP_W_WEEKLY   — 주봉 스윙 지지/저항(§7 W:3.0)
_DEFAULT_WEIGHT_DAILY_STRUCT = 2.0  # LEVELMAP_W_DAILY    — 일봉 구조 지지/저항·confluence zone(§7 D:2.0)
_DEFAULT_WEIGHT_VOLUME = 2.0        # LEVELMAP_W_VOLUME   — 거래량 프로파일(VP POC/VAH/VAL·매물대, 일봉 질량)
_DEFAULT_WEIGHT_MA = 1.5           # LEVELMAP_W_MA       — 이평 지지/저항(동적 레벨·§7 [상충] 단독 아님·가점)
_DEFAULT_WEIGHT_TRENDLINE = 1.5     # LEVELMAP_W_TRENDLINE — 빗각 추세선 지지/저항(대각 동적 레벨·confluence 가점·ma 동급 prior)
_DEFAULT_WEIGHT_PATTERN = 1.5       # LEVELMAP_W_PATTERN  — 패턴 measured-move 목표(투영 레벨)
_DEFAULT_WEIGHT_FIB = 1.0          # LEVELMAP_W_FIB      — 피보나치 되돌림/확장(§7 보조·단독 사용 약함)
_DEFAULT_WEIGHT_INTRADAY = 1.0     # LEVELMAP_W_INTRADAY — 전고저/ORB/VWAP(당일 intraday 레벨)

_DEFAULT_MERGE_ATR = 0.5           # LEVELMAP_MERGE_ATR — 존 병합 톨러런스(§7 Step2 "half an ATR" 합의)
_DEFAULT_DIVERSITY_BONUS = 0.5      # LEVELMAP_DIVERSITY_BONUS — 소스계열 다양성 보너스 계수(§7 Step3 본질)

# W3-2(2026-07-17): 존폭 하한 배수. 단일 소스 레벨은 lo==hi(점 degenerate) — 폭 0 이면 리테스트/스톱
# 앵커가 한 tick 에 걸려 실무상 존이 아니다. 크립토 정수(zone_width=max(hi-lo, kxATR)) 동형으로 최소
# 폭을 ATR 배수로 부여한다. prior 0.25(merge tol 0.5xATR 의 절반 — 확장된 존이 여전히 병합 톨러런스보다
# 좁아 이웃 재병합을 유발하지 않는 값) · shadow forward 로 리테스트 적중률 대비 보정(원칙 G). ATR 부재/
# <=0 → 하한 0(미적용·honest 점 존 보존).
_DEFAULT_ZONE_MIN_WIDTH_ATR = 0.25  # LEVELMAP_ZONE_MIN_WIDTH_ATR — 존폭 하한 = kxATR(점 레벨 밴드화)

# 정적 VI(변동성완화장치) 상방 트리거 배수(L-7·research/03 E1 §8·E3 §4-3). KR 정적 VI = 직전 단일가
# (전일 종가 포함) 대비 ±10% 이탈 시 2분 단일가 → **±10% 지점 = 사실상 하드 S/R 유사 벽**(도달 시 매매
# 정지). E1 = "레벨 맵에 VI 트리거 가격 표시 권장". 상방(+10%)만 산출 — 롱온리 상승 진입/청산 계획의
# 실패 모드(관통 불가 벽) 사전 인지용. 규제 상수(±10%)라 추정 아님(KRX). zone 아닌 hard_ceiling 동류
# 별도 안내 레벨(limit_up_price 선례) → 병합/판정 무영향(trade-inert). 라운드넘버는 [E1] 합의 약함
# ("보조 가점만·관통 빈번") → 미구현(plan L-7 처분).
_STATIC_VI_UP_MULT = 1.10          # prior_close x 1.10 = 정적 VI 상방 트리거가(±10% 상방)


@dataclass(frozen=True)
class LevelMapParams:
    """LevelMap 병합 파라미터(전부 문헌 prior·shadow forward 보정). 매직넘버 0.

    env 배선 판정(S0D 2026-07-07 소비 지점 전수조사): ``build_level_map`` 의 프로덕션 소비자는
    스캐너 경로 단독(``trade_plan._scenario_target`` ← ``thesis_classifier.derive_scenario``(2026-10-14 삭제) ←
    ``candidate_writer``) — 그 프로세스(v3_discord 스캔)는 Settings 미전파(P0 scanner-경로 동일
    결정). 트레이더 경로 소비자 0(ladder 2종은 tranche 위임·level_map 무접촉·prefer_stop_source
    프로덕션 호출 0 = grep 전수) → **LEVELMAP_* env 로더는 dead config 라 미배선**(원칙 D). 이
    default 들이 SSOT 이며 드리프트 가드 테스트가 핀(test_level_map). 트레이더 경로 소비자가
    생기면(P6-4/5 live ladder·prefer_stop_source 채택) 그때 load_watcher_params 동형으로 배선."""

    weight_weekly: float = _DEFAULT_WEIGHT_WEEKLY
    weight_daily_struct: float = _DEFAULT_WEIGHT_DAILY_STRUCT
    weight_volume: float = _DEFAULT_WEIGHT_VOLUME
    weight_ma: float = _DEFAULT_WEIGHT_MA
    weight_trendline: float = _DEFAULT_WEIGHT_TRENDLINE
    weight_pattern: float = _DEFAULT_WEIGHT_PATTERN
    weight_fib: float = _DEFAULT_WEIGHT_FIB
    weight_intraday: float = _DEFAULT_WEIGHT_INTRADAY
    merge_atr_mult: float = _DEFAULT_MERGE_ATR
    # strength += diversity_bonus x (고유 소스계열 수 - 1). 계수 0.5·2계열이면 +0.5, 3계열 +1.0 …
    # (§7 "3소스=strong, 5+=exceptional" 급증 방향. 선형 근사 — 정확한 비선형 곡선은 forward 보정).
    diversity_bonus: float = _DEFAULT_DIVERSITY_BONUS
    # W3-2 존폭 하한 배수(kxATR). 병합 **후** 폭이 이 하한 미만인 존만 대칭 확장(점 degenerate 밴드화).
    zone_min_width_atr: float = _DEFAULT_ZONE_MIN_WIDTH_ATR


@dataclass(frozen=True)
class RawLevel:
    """수집된 원시 레벨 하나 = (가격, 소스명, 소스계열, TF 가중, 타임프레임). 소스계열 = 다양성 카운트 단위."""

    price: float
    source: str
    family: str
    weight: float
    # 멀티TF 1급 속성(P7·owner 2026-07-11 #2). 좌표의 원천 타임프레임 라벨: 주봉="W"·일봉 기반="D"·
    # intraday(전고저/ORB/VWAP)="1m". _collect 이 소스계열별로 태깅한다. **소비 TF 선택은 levels 소관
    # 아님** — strategy 스캔→진입 정합 매트릭스(S3)가 스캔 전략별로 지정. 여기선 정직하게 태깅만 하며
    # 병합/strength/판정에 무영향(trade-inert·default "D" 는 기존 소비자·직렬화 무변경 보장).
    tf: str = "D"


@dataclass(frozen=True)
class LevelZone:
    """병합된 레벨 존. 구성 레벨의 lo/hi·가중평균 center·strength·소스 튜플·price 대비 side·타임프레임."""

    lo: float
    hi: float
    center: float
    strength: float
    sources: tuple[str, ...]
    side: str  # "above" | "below" | "at" (현재가 대비 존 위치)
    # 멀티TF 1급(P7): 존을 구성한 멤버 중 **가장 긴 TF**(W>D>1m). 주봉 레벨이 하나라도 섞이면 W-grade
    # 존 — 소비 TF 선택(S3 매트릭스)의 원료. default "D" 는 직접 생성 소비자(기존 테스트) 무변경 보장.
    tf: str = "D"
    # A3-② 역할 반전 스키마(P8 — 스키마·메타만·전이 집행은 S3/S5). role = 존이 현재 지지("support")/
    # 저항("resistance")/미할당("auto") 중 무엇으로 작동 중인지. zone_id = close-confirmed 역할 전이
    # 상태머신(close_confirm_break·M-8)이 존 identity 를 추적할 때 부여할 안정 키. 이번 슬라이스에선
    # **미사용**(default 고정) — level_map 은 매 스캔 stateless rebuild 라 아직 정적 side 만 산출한다.
    role: str = "auto"
    zone_id: str | None = None
    # W3-2 존폭 하한 확장(``zone_min_width_atr``) **적용 전** 병합 경계 = 멤버 레벨의 min/max.
    # ``lo``/``hi`` 는 그 확장 뒤 값이라 degenerate(단일 레벨) 존에서는 **실재하지 않는 좌표**다 —
    # "어느 존이 현재가에 더 가까운가" 같은 **순위** 판단은 실재 레벨로 해야 한다
    # (:func:`select_pullback_support_zone` 이 이 값을 tie-break 키로 쓴다). None = 직접 생성
    # 소비자(패딩 무관·기존 테스트) → 호출부가 ``lo``/``hi`` 로 폴백한다.
    raw_lo: float | None = None
    raw_hi: float | None = None
    # W3-3(2026-07-17): 완료 일봉 history 기반 터치 evidence(생산+스키마 — **소비는 W3-5 라우팅·W3-6
    # spent-level 감쇠가 후속**). base strength 산식은 **불변**(크립토 방식: 02=base 불변·해석은 소비층).
    # ``build_level_map`` 에 ``bars`` 가 주입될 때만 stamp(role/zone_id staged-schema 선례 동형) — bars 미제공
    # (스캐너 scenario 경로: 스칼라 KeyLevels 만·일봉 history 부재)이면 default None(="미측정"·직렬화
    # byte-identical). look-ahead-safe(완료봉만·detect_swings causal). W3-6 역U 피로도(peak~3)는 소비층 몫 —
    # 여기선 카운트 사실만(§3).
    touch_count: int | None = None      # 존 [lo,hi] 를 터치한 완료봉 **이벤트** 수(연속 터치봉 run=1 이벤트)
    age_bars: int | None = None         # 레벨 형성(존 내 최초 확정 스윙, 없으면 최초 터치봉) 후 경과 완료봉 수
    is_first_touch: bool | None = None  # 완료 history 상 미터치(touch_count==0) → 현재가 접근이 최초


@dataclass(frozen=True)
class LevelMap:
    """멀티TF 레벨 존 맵. zones = strength 내림차순(동률 center 오름차순·결정론). hard_ceiling =
    limit_up_price(KR 하드 천장·zone 아님·클램프 소비). vi_static_up = 정적 VI 상방 트리거가
    (prior_close x1.10·zone 아님·매매정지 유사벽 안내). 둘 다 hard_ceiling 동류 별도 안내 레벨 —
    zone 병합/strength/판정에 무영향(trade-inert). 수집 0개면 zones=()·안내 레벨은 유효 시 유지."""

    zones: tuple[LevelZone, ...] = ()
    hard_ceiling: float | None = None
    vi_static_up: float | None = None


@dataclass(frozen=True)
class SupportZoneSelection:
    lo: float
    hi: float
    authority: str


def _finite_pos(x: float | None) -> bool:
    return (
        x is not None
        and isinstance(x, (int, float))
        and not isinstance(x, bool)
        and math.isfinite(x)
        and x > 0
    )


# 소스계열 → 원천 타임프레임(P7 멀티TF 태깅). 주봉 스윙=W·일봉 구조/거래량/이평/패턴/피보=D·
# 전고저/ORB/VWAP 당일 intraday=1m. 존 강도/병합에 무영향(라벨만) — 소비 TF 선택은 S3 매트릭스 소관.
_FAMILY_TF: dict[str, str] = {
    "weekly": "W",
    "daily_struct": "D",
    "volume": "D",
    "ma": "D",
    "trendline": "D",
    "pattern": "D",
    "fib": "D",
    "intraday": "1m",
}

# 존 TF 도출 우선순위(가장 긴 TF 채택). 미지 계열은 0(최하 — D 이하로 밀림·현 태깅엔 미발생).
_TF_RANK: dict[str, int] = {"W": 3, "D": 2, "1m": 1}

# owner 2026-07-21 설계① 정교화(안전-감사 실패로 발견): "at" 존(가격을 걸침)을 즉시-진입 지지로
# 인정하려면 그 존에 **지지-계열 소스가 실제로 존재**해야 한다. 저항 계열(resistance/prior_high/
# orb_high/supply_zone/vp_vah 등)만으로 이뤄진 존이 가격을 걸치는 것은 "아직 못 뚫은 천장에 붙어
# 있다"는 뜻이라 즉시매수 근거가 아니다(반대로 below 존은 이미 저항을 완전히 통과했다는 뜻이라
# 저항→지지 전환이 성립 — build_structures_below 기존 주석과 동형 논리, 여기선 "at" 에만 적용).
# 실사고: test fixture(resistance=prior_high=orb_high=vwap=현재가) 를 "at" 존으로 넓혔더니 PULLBACK
# 셋업이 저항 천장에서 즉시매수로 오판(vwap 는 방향 중립이라 이 집합에서 제외 — VWAP 되돌림/지지는
# 실증된 패턴).
_SUPPORT_FAMILY_SOURCES = frozenset({
    "weekly_support", "support", "support_zone_lo", "support_zone_hi",
    "ma_support", "trendline_support", "fib_support", "prior_low", "orb_low", "vp_val",
})


# 수집 사상: KeyLevels 속성명 → (소스계열, 가중 선택자). 소스계열이 diversity 카운트 단위(같은 계열의
# 여러 레벨은 다양성 1로 침) — weekly/daily_struct/volume/ma/pattern/fib/intraday. 각 속성 optional·
# _finite_pos 통과분만 수집(honest 부분 방출). L-6 은 읽기만 — plain support/resistance 를 변경·방출 안 함.
def _collect(kl: KeyLevels, p: LevelMapParams) -> list[RawLevel]:
    # (속성명, 소스계열, 가중) — 순서는 결정론에 무관(최종 정렬은 price 로 한다).
    spec: tuple[tuple[str, str, float], ...] = (
        ("weekly_support", "weekly", p.weight_weekly),
        ("weekly_resistance", "weekly", p.weight_weekly),
        ("support", "daily_struct", p.weight_daily_struct),
        ("resistance", "daily_struct", p.weight_daily_struct),
        ("support_zone_lo", "daily_struct", p.weight_daily_struct),
        ("support_zone_hi", "daily_struct", p.weight_daily_struct),
        ("resistance_zone_lo", "daily_struct", p.weight_daily_struct),
        ("resistance_zone_hi", "daily_struct", p.weight_daily_struct),
        ("vp_poc", "volume", p.weight_volume),
        ("vp_vah", "volume", p.weight_volume),
        ("vp_val", "volume", p.weight_volume),
        ("supply_zone_lo", "volume", p.weight_volume),
        ("supply_zone_hi", "volume", p.weight_volume),
        ("ma_support", "ma", p.weight_ma),
        ("ma_resistance", "ma", p.weight_ma),
        ("trendline_support", "trendline", p.weight_trendline),
        ("trendline_resistance", "trendline", p.weight_trendline),
        ("pattern_target", "pattern", p.weight_pattern),
        ("fib_support", "fib", p.weight_fib),
        ("fib_resistance", "fib", p.weight_fib),
        ("prior_high", "intraday", p.weight_intraday),
        ("prior_low", "intraday", p.weight_intraday),
        ("orb_high", "intraday", p.weight_intraday),
        ("orb_low", "intraday", p.weight_intraday),
        ("vwap", "intraday", p.weight_intraday),
    )
    out: list[RawLevel] = []
    for name, family, weight in spec:
        val = getattr(kl, name, None)
        if _finite_pos(val):
            out.append(RawLevel(
                price=float(val), source=name, family=family, weight=weight,
                tf=_FAMILY_TF.get(family, "D"),
            ))
    return out


def build_structures_below(
    kl: KeyLevels, *, anchor: float | None, params: LevelMapParams | None = None
) -> list[float]:
    """anchor 아래 확정 구조 레벨 가격 리스트(순수·honest·중복 제거·근접부터 정렬).

    S0D 사다리 동적 배치(``trade_plan.place_dynamic_ladder``)의 ``structures_below`` 입력 SSOT. 레벨
    수집을 ``_collect`` 로 **단일 소스** 위임한다(주봉/일봉 구조/거래량 프로파일/이평/패턴/피보/intraday
    전 네임스페이스) — KeyLevels 필드를 두 번째 곳에서 다시 열거하지 않는다(이원화 방지). 저항
    네임스페이스 레벨도 anchor 아래면 채택한다: 가격이 이미 그 위로 올라선 저항 = 되돌림 시 지지로
    작동(place_dynamic_ladder 는 anchor 아래 근접순으로 leg 를 뽑을 뿐 지지/저항 라벨을 구분하지 않는다).

    honest(원칙 A·날조 0): anchor 비유한/<=0 → []. anchor 이상/비유한 레벨은 배제(< anchor·_finite_pos).
    같은 가격의 여러 소스 레벨은 1개로 dedup(같은 leg 후보를 중복 계상하지 않음). place_dynamic_ladder 가
    자체적으로 < anchor 재필터·정렬하므로 여기 정렬은 결정론 편의일 뿐(계약 무관)."""
    a = anchor if _finite_pos(anchor) else None
    if a is None:
        return []
    p = params or LevelMapParams()
    below = {r.price for r in _collect(kl, p) if r.price < a}
    return sorted(below, reverse=True)  # 근접부터(내림차순) — place_dynamic_ladder 정렬과 정합


def _nearest_support_zone(
    kl: KeyLevels, *, price: float, daily_atr: float, params: LevelMapParams | None = None,
    include_at: bool = False,
) -> LevelZone | None:
    """price 아래 **최근접** 레벨 존(순수·honest·셋업 독립).

    ``price`` 유효성은 호출부(:func:`nearest_support_zone_below`·:func:`select_pullback_support_zone`)가
    먼저 검사한다 — 여기선 zones 를 만들고 고르는 일만 한다.

    S0D 구조 시나리오 탈종속(S1)의 generic 지지 SSOT. plain support/resistance(셋업 종속·79% 채움)가
    아니라 ``build_level_map`` 의 멀티TF confluence 병합(주봉/일봉 구조/거래량 프로파일 VP·매물대·이평/
    패턴/피보/intraday·97%+ 채움)에서 price 아래 존들 중 상단(hi)이 price 에 가장 가까운 존을 고른다 —
    되돌림 매수의 '눌림 받을 지지'. 반환 존의 hi = generic 진입 앵커(지지 상단 리테스트)·lo = 스톱 floor
    (지지 하단·트레이더 pullback zone override 와 동형 의미).

    ``include_at`` (owner 2026-07-21 실사고 — 217590 3중 합류 지지가 ATR 병합 톨러런스로 현재가를
    걸쳐 side="at" 이 되자 below-only 필터가 그 존을 버리고 -72% 아래 단일-소스 존을 채택한 결함):
    True 면 side=="at"(존이 현재가를 걸침 — 이미 지지에 붙어있는 눌림의 교과서적 상황) 존도 후보에
    넣는다. "at" 존은 hi>=price 라 below 존(hi<price)보다 항상 hi 가 커 max(hi) tie-break 이 자동으로
    가장 가까운(=at) 존을 우선한다 — 명시 우선순위 분기 불필요. 기본 False = 기존 호출부 byte-identical
    (below-only, 이 함수의 다른 소비자 회귀 방지).

    honest(원칙 A·날조 0): price 비유한/<=0 → None. price 아래 존이 하나도 없음(전량 above·include_at=False
    이면 at 도 제외) → None(지지 부재의 정직 표현 = 호출부는 시나리오 미산출). daily_atr 비유한/<=0 은
    build_level_map 이 tol 0 으로 흡수(정확 동가만 병합) — 여기선 별도 처리 안 함(단일 병합 SSOT 위임)."""
    lmap = build_level_map(kl, price=price, daily_atr=daily_atr, params=params)
    below = [z for z in lmap.zones if z.side == "below"]
    if include_at:
        # 지지-계열 소스가 실제로 존재하는 "at" 존만(순수 저항 계열이 가격을 걸치는 것은 "못 뚫은
        # 천장" — 즉시매수 근거 아님). _SUPPORT_FAMILY_SOURCES 주석 참조.
        below.extend(
            z for z in lmap.zones
            if z.side == "at" and any(s in _SUPPORT_FAMILY_SOURCES for s in z.sources)
        )
    if not below:
        return None
    # price 에 가장 가까운(hi 최대) 지지 존 = 첫 눌림 지지(리테스트 대상). 동률 hi 는 lo 큰 쪽(더 얕은
    # 존·보수적 스톱). zones 는 strength 정렬이라 재선별.
    return max(below, key=lambda z: (z.hi, z.lo))


def nearest_support_zone_below(
    kl: KeyLevels, *, price: float, daily_atr: float, params: LevelMapParams | None = None,
    include_at: bool = False,
) -> tuple[float, float] | None:
    """price 아래 **최근접** 레벨 존의 ``(lo, hi)``. 상세 계약 = :func:`_nearest_support_zone`."""
    if not _finite_pos(price):
        return None
    zone = _nearest_support_zone(
        kl, price=price, daily_atr=daily_atr, params=params, include_at=include_at,
    )
    return None if zone is None else (zone.lo, zone.hi)


def zone_entry_price(hi: float, *, price: float) -> float:
    """선택된 지지 존의 진입 앵커(순수·honest — owner 2026-07-21 설계 ①).

    존이 현재가를 걸치면(hi>=price·side="at") 존 상단까지 대기하지 않고 **즉시(현재가) 진입** —
    "현재가가 지지선에 붙어 있다"는 눌림 진입의 교과서적 상황을 대기로 날리지 않는다. 존이 순수
    price 아래(hi<price·side="below")면 기존처럼 존 상단(hi) 리테스트 대기(눌림 매수). watcher 와
    trade_plan 양쪽이 이 단일 함수를 공유해야 좌표 parity 가 유지된다(Codex MAJOR-1 동일 규율)."""
    return price if hi >= price else hi


def select_pullback_support_zone(
    flat_kl: KeyLevels,
    paired_kl: KeyLevels | None,
    *,
    price: float,
    daily_atr: float,
) -> SupportZoneSelection | None:
    """Choose one nearest support zone (below-price, or straddling price) for scanner and watcher.

    The flat level map is the cross-engine multi-TF authority. A playbook-paired map is also
    considered because a thesis-specific level can be absent from the flat projection. The nearest
    zone wins (owner 2026-07-21: a zone that straddles price — ``side="at"`` — is nearer than any
    below-price zone and wins the ``max(hi)`` tie-break automatically; the caller derives the entry
    anchor with :func:`zone_entry_price`, which enters immediately instead of waiting at zone-top when
    the zone straddles price). An exact tie prefers the paired authority. No candidate zone means
    honest ``None``.

    STR-3(2026-09-15) 근본 수리 — **tie-break 은 W3-2 패딩 전 ``hi``(실재 레벨)로 한다.** 종전에는
    패딩 후 ``hi`` 로 비교해, flat ``support`` 하나로 이뤄진 degenerate 존이 +0.125 ATR 만큼 부풀어
    올라 셋업이 **선언한** ``support_zone_lo/hi`` 존을 항상 이겼다(선언 구조가 좌표에서 탈락 → 스톱이
    ``support - 0.525 ATR`` 로 고정 → 1.0 ATR 하한이 항상 구속 = 이름만 구조 스톱). 패딩은 존을
    밴드로 만들기 위한 표시/포함 판정용이지 "어느 구조가 더 가까운가"의 근거가 아니다.
    """
    # (순위 키 = 패딩 전 hi, 채택 값) 쌍. 순위 키만 raw 이고 반환 좌표는 그대로 존 값이다.
    candidates: list[tuple[float, SupportZoneSelection]] = []
    for authority, levels in (("flat", flat_kl), ("paired", paired_kl)):
        if levels is None:
            continue
        explicit_lo = (
            float(levels.support_zone_lo) if _finite_pos(levels.support_zone_lo) else None
        )
        explicit_hi = (
            float(levels.support_zone_hi) if _finite_pos(levels.support_zone_hi) else None
        )
        if (
            explicit_lo is not None
            and explicit_hi is not None
            and explicit_lo <= explicit_hi < price
        ):
            candidates.append((
                explicit_hi,  # 선언 좌표 = 패딩 무관(실재 레벨)
                SupportZoneSelection(explicit_lo, explicit_hi, f"{authority}.explicit"),
            ))
        zone = _nearest_support_zone(
            levels, price=price, daily_atr=daily_atr, include_at=True,
        ) if _finite_pos(price) else None
        if zone is not None:
            candidates.append((
                zone.raw_hi if zone.raw_hi is not None else zone.hi,
                SupportZoneSelection(zone.lo, zone.hi, authority),
            ))
    if not candidates:
        return None
    _rank, best = max(
        candidates,
        key=lambda pair: (
            pair[0],
            pair[1].authority.endswith(".explicit"),
            pair[1].authority.startswith("paired"),
            -pair[1].lo,
        ),
    )
    return best


def _side(lo: float, hi: float, price: float) -> str:
    """존 전체가 price 아래(below)·위(above)·걸침(at). 판정은 존 전체 기준(straddle = at·level_confluence
    동형). price 비유한/<=0 이면 판정 불가 → 'at'(중립·소비측이 side 로 필터하지 않게 보수)."""
    if not _finite_pos(price):
        return "at"
    if hi < price:
        return "below"
    if lo > price:
        return "above"
    return "at"


def _bar_touches_zone(bar: DailyBarLike, lo: float, hi: float) -> bool:
    """봉 [low,high] 가 존 [lo,hi] 와 교차하면 터치(원칙 H 분기표의 카운트 축약).

    분기표 {봉 기하} x {접근 방향} — 카운트에는 모두 터치, 품질(관통/종가/윅)은 **W3-6 소비층 몫**(§3):
      | 봉 기하                         | 접근  | 터치 | 품질(W3-6) |
      | low<lo & high>hi (존 관통)      | 무관  |  Y  | through   |
      | lo<=close<=hi (존 내 종가)      | 무관  |  Y  | close-in  |
      | high>=lo, close<lo (아래서 윅)  | below |  Y  | wick      |
      | low<=hi, close>hi (위서 윅)     | above |  Y  | wick      |
      | high<lo (전량 아래)             | below |  N  | —         |
      | low>hi  (전량 위)               | above |  N  | —         |
    ∴ 터치 ⟺ [low,high]∩[lo,hi] != ∅ ⟺ high>=lo and low<=hi (품질 무관·카운트 사실만). 비유한 봉은
    honest 비터치(원칙 A·날조 0)."""
    hi_b, lo_b = bar.high, bar.low
    if not (math.isfinite(hi_b) and math.isfinite(lo_b)):
        return False
    return hi_b >= lo and lo_b <= hi


def _touch_evidence(
    lo: float, hi: float, bars: Sequence[DailyBarLike], swings: Sequence[Swing], n: int
) -> tuple[int, int | None, bool]:
    """완료봉 history 대비 존 [lo,hi] 의 (touch_count, age_bars, is_first_touch)(순수·look-ahead-safe).

    - touch_count = 존을 터치한 완료봉 **이벤트** 수. 연속 터치봉 run 은 1 이벤트(가격이 존을 떠났다
      다시 오는 것이 새 터치) — §4 "3터치" vs "다회 터치" 구분이 이벤트 단위임을 반영.
    - age_bars = 레벨 형성 후 경과 완료봉. 형성 앵커 = 존 내 **최초 확정 스윙**(detect_swings 재사용·causal),
      없으면 최초 터치봉 폴백. 앵커/터치 모두 없으면 None(미형성의 정직 표현).
    - is_first_touch = 완료 history 상 미터치(touch_count==0) → 현재가 접근이 최초(§1 "현재가 접근이 최초인지").
      1회 이상 터치된 존은 재접근이 최초가 아님 → False. base strength 무영향(카운트 사실만)."""
    count = 0
    first_touch_idx: int | None = None
    prev = False
    for i in range(n):
        touched = _bar_touches_zone(bars[i], lo, hi)
        if touched and not prev:
            count += 1
            if first_touch_idx is None:
                first_touch_idx = i
        prev = touched
    # 형성 앵커 = 존 내 최초 확정 스윙(swings 는 detect_swings 시간순 → idx 오름차순). 클러스터 후 존 폭
    # [lo,hi] 안에 극점이 든 스윙만 이 레벨을 형성/시험한 것으로 계상(재발명 금지·_swings 재사용).
    formation_idx: int | None = None
    for s in swings:
        if lo <= s.price <= hi:
            formation_idx = s.idx
            break
    anchor = formation_idx if formation_idx is not None else first_touch_idx
    age = (n - 1 - anchor) if anchor is not None else None
    return count, age, count == 0


def build_level_map(
    kl: KeyLevels,
    *,
    price: float,
    daily_atr: float,
    params: LevelMapParams | None = None,
    bars: Sequence[DailyBarLike] | None = None,
) -> LevelMap:
    """확정 레벨 스칼라들 → 멀티TF confluence 존 맵(순수·결정론·honest).

    수집(``_collect``): 주봉/일봉 구조/거래량 프로파일/이평/패턴/피보/intraday 각 KeyLevels 속성을
    소스계열·TF 가중과 함께 수집(finite>0 만). 병합: price 정렬 후 greedy 클러스터(간격 <= merge_atr_mult
    x daily_atr·첫값 기준 transitive-drift 차단). 존 strength = Σ member weight + diversity_bonus x
    (고유 소스계열 수 - 1). center = 가중평균(Σ pricexweight / Σ weight). side = 현재가 대비 존 위치.

    ``daily_atr`` 비유한/<=0 → tol 0(정확히 같은 값만 병합·과병합 회피·level_confluence 동형).
    수집 0개 → zones=()(honest 빈 맵). ``limit_up_price`` 는 zone 아닌 hard_ceiling 으로, ``prior_close``
    는 정적 VI 상방 트리거가(x1.10)로 zone 아닌 ``vi_static_up`` 으로 분리 반환(둘 다 병합/판정 무영향).

    ``bars`` (W3-3·optional·완료 일봉 history): 주어지면 각 존에 터치 evidence(touch_count·age_bars·
    is_first_touch)를 stamp(_touch_evidence·detect_swings 재사용·look-ahead-safe). 미제공(default)이면
    evidence 는 None(="미측정") — 기존 스캐너 scenario 경로(스칼라 KeyLevels 만)는 byte-identical. base
    strength/center/side/병합은 bars 유무와 **무관**(evidence 는 부착 메타·소비는 W3-5/6).
    """
    p = params or LevelMapParams()
    raws = _collect(kl, p)
    hard_ceiling = float(kl.limit_up_price) if _finite_pos(kl.limit_up_price) else None
    # 정적 VI 상방 트리거가(L-7): prior_close x1.10. prior_close 부재/비유한 → honest None(역산 금지 —
    # limit_up_price/1.30 역산은 tick-내림 손실로 worst ~4틱 오차·49% tick-mismatch, probe 실측 판정).
    vi_static_up = (
        float(kl.prior_close) * _STATIC_VI_UP_MULT if _finite_pos(kl.prior_close) else None
    )
    if not raws:
        return LevelMap(zones=(), hard_ceiling=hard_ceiling, vi_static_up=vi_static_up)

    zones = _zones_from_raws(raws, price=price, daily_atr=daily_atr, params=p, bars=bars)
    return LevelMap(zones=zones, hard_ceiling=hard_ceiling, vi_static_up=vi_static_up)


def _zones_from_raws(
    raws: list[RawLevel],
    *,
    price: float,
    daily_atr: float,
    params: LevelMapParams,
    bars: Sequence[DailyBarLike] | None = None,
) -> tuple[LevelZone, ...]:
    """수집된 RawLevel 리스트 → strength 내림차순 존 튜플(순수·입력 순서 무관·결정론).

    입력 ``raws`` 순서에 **불변**: 내부에서 (price, source) 로 안정 정렬한 뒤 greedy 클러스터하므로
    호출측이 어떤 순서로 넘겨도(수집 사상 dict 순서·셔플 무관) 동일 출력. build_level_map 병합 단계의
    순수 추출(F5 셔플 테스트가 이 계약을 직접 실증 — 셔플된 raws → 동일 zones)."""
    # 결정론: price 정렬(동가는 소스명으로 안정 tie-break — dict/입력 순서 무관). 원본 불변(정렬 사본).
    ordered = sorted(raws, key=lambda r: (r.price, r.source))
    tol = daily_atr * params.merge_atr_mult if _finite_pos(daily_atr) else 0.0

    # greedy 클러스터: 첫값(최저)+tol 이내 = stockbot.structure.cluster SSOT 위임(level_confluence 와 동일
    # 프리미티브·transitive-drift 차단 — §9③ 이원화 해소). price 로 클러스터 키를 준다.
    clusters = cluster_levels(ordered, tol, key=lambda r: r.price)

    zones: list[LevelZone] = []
    # 존폭 하한(W3-2): 병합(cluster_levels) **후** 단계라 확장이 재클러스터를 유발하지 않는다(과병합 무).
    # ATR 부재/<=0 → 하한 0(미적용·honest 점 존 보존 = 기존 거동).
    min_width = daily_atr * params.zone_min_width_atr if _finite_pos(daily_atr) else 0.0
    # W3-3 터치 evidence: bars 제공 시 존별 stamp. detect_swings 는 history 1패스로 **한 번만** 계산해
    # 존 루프 밖에서 재사용(성능 §5 — O(n)+존당 O(n)·존 수 소수). 미제공/빈 history → 미측정(None).
    stamp = bars is not None and len(bars) > 0
    swings: Sequence[Swing] = detect_swings(bars) if stamp else ()
    n_bars = len(bars) if stamp else 0
    for c in clusters:
        prices = [m.price for m in c]
        lo, hi = prices[0], prices[-1]  # 정렬됨(첫=최저·끝=최고)
        wsum = math.fsum(m.weight for m in c)
        center = math.fsum(m.price * m.weight for m in c) / wsum if wsum > 0 else lo
        # 폭이 하한 미만이면 geometric midpoint 대칭 **outward** 확장(new lo<=lo·new hi>=hi — 스톱 floor 를
        # 올리거나 저항 ceiling 을 내리지 않음). 이미 하한 이상인 존은 불변(단조 확장·과타이트 방지). center
        # (가중 confluence 앵커)는 폭과 독립이라 불변. 하한(kxATR=0.25xATR) < merge tol(0.5xATR)이라
        # 확장된 존이 여전히 병합 톨러런스보다 좁아 이웃 재병합을 유발하지 않는다.
        raw_lo, raw_hi = lo, hi
        if min_width > hi - lo:
            mid = (lo + hi) / 2.0
            half = min_width / 2.0
            lo, hi = mid - half, mid + half
        families = {m.family for m in c}
        diversity = params.diversity_bonus * (len(families) - 1)
        strength = wsum + diversity
        sources = tuple(m.source for m in c)  # 정렬 순서(price·source) 유지 = 결정론
        # 존 TF = 멤버 중 가장 긴 TF(W>D>1m). 결정론(랭크 맵 고정)·strength/side 무영향(라벨만).
        tf = max((m.tf for m in c), key=lambda t: _TF_RANK.get(t, 0))
        # W3-3: 최종 존 폭[lo,hi](클러스터+W3-2 확장 후)을 기준으로 터치 evidence 계산("클러스터 후 존
        # 기준"·§1). bars 미제공 → (None,None,None). base strength/center/side 무영향(부착 메타).
        if bars is not None and n_bars > 0:
            touch_count, age_bars, is_first_touch = _touch_evidence(
                lo, hi, bars, swings, n_bars
            )
        else:
            touch_count, age_bars, is_first_touch = None, None, None
        zones.append(
            LevelZone(
                lo=lo, hi=hi, center=center, strength=strength,
                sources=sources, side=_side(lo, hi, price), tf=tf,
                touch_count=touch_count, age_bars=age_bars, is_first_touch=is_first_touch,
                raw_lo=raw_lo, raw_hi=raw_hi,
            )
        )

    # strength 내림차순·동률은 center 오름차순(결정론·level_confluence 정렬 규약 동형).
    zones.sort(key=lambda z: (-z.strength, z.center))
    return tuple(zones)
