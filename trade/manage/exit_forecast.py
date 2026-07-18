"""다요인 exit-forecast — 얇은 관리 결정면을 소수의 무상관 축으로 넓히는 순수 판정기.

설계 SSOT = ``flow_V2/manage/plan.md`` §4. 문제: 기존 관리는 "가격이 스톱 닿았나 + rvol 낮나 +
악재공시" 단일-축 knife-edge라, 저거래 흔들기(→회복)를 dead-money 와 구분 못 하고 소액 time_stop 으로
샜다(shadow 7건 중 5손). 해법: 진입 thesis 가 *얼마나 살아있나*를 **4 무상관 축의 저울질된 강도**
(연속 forecast)로 판정 — "몇 개 조건 충족(AND)"이 아니라 "증거 종합이 얼마나 강한가".

**축(≤4·상관>0.9 배제·과적합 규율):**
  ①구조   price vs structure_lo·vwap·당일 range     (thesis 코어·최고 가중)
  ②모멘텀 Wilder RSI                                 (독립 신호)
  ③거래량 RVOL dryup/surge                           (참여도·최소 가중·nudge)
  ④레짐   시장 상태 → 가산 bias(승수 아님·아래 근거)  (exit 민감도 조절)

**부호 규약**: 각 축 +면 thesis 살아있음(hold/add), -면 thesis 죽음(exit). 각 축은 [-1,+1] 로 bound
(단일 축이 forecast 를 지배 못 함 = 과적합·knife-edge 방어). 부재 축(None 입력) = 0 기여(honest
degradation). ``regime_state`` None(264봉 미충족/미배선) = bias 0 = 레짐 무시하고 나머지로 작동.

**레짐 = 가산 bias(plan §1-C "곱"에서 교정·lead 재판단 2026-07-13)**: 부호 있는 forecast 에 곱은
비대칭 오류다 — 음수 scorexk=더 청산(정상)이나 양수 scorexk=더 add(약세장서 틀림). 대신 bias 를
더한다: bear bias(-) → eff_score↓ → exit 민감↑ ∧ add 문턱 도달 어려움(양쪽 다 올바른 방향). bull
bias(+) → 여유(덜 청산)·불타기 쉬움. 이게 "약세=exit 민감도↑"의 정확한 구현(plan §1-C 의도 보존).

**min_axes_for_action(2)**: 데이터가 있는 축이 2 미만이면 EXIT/ADD 를 내지 않고 HOLD — 단일-축
knife-edge 를 *구조적으로* 차단(owner 문제의식의 원천 해결). 관측 confidence 없는 청산/불타기 금지.

**red line(이 모듈은 판정만·안전 clamp 아님)**: forecast 는 EXIT/HOLD/ADD *lean*(약세 증거 종합)만
낸다. 실제 청산 수량·add 크기(anti-martingale ≤0.5x·합산 1R·raise-only)는 이 모듈이 아니라
stop_manager/position_manager 의 하드 clamp 가 결정한다(plan §4 "판단 vs clamp 분리"). 롱온리:
음수 forecast = "청산" 신호일 뿐 절대 short 로 뒤집지 않는다(action ≥ FLAT).

**전부 순수**(feed/IO/mutation 0): 입력은 caller-computed ``ManageContext`` 축 + 진입-동결 ``Position``.
임계·가중은 전부 hand-crafted prior(문헌 근거·plan §5 CONFIRMED)·env 노출·shadow-tune 대상(매직넘버
inline 금지). 7건 curve-fit 금지 — replay sim 은 sanity check(2승 불변·흔들기 구제)지 fitting 타깃 아님.
"""
from __future__ import annotations

import math
from dataclasses import dataclass
from enum import StrEnum

from trade.manage.models import ManageContext, Position


class ForecastLean(StrEnum):
    """forecast 가 낸 방향 성향(안전 clamp 前 alpha 판단). position_manager 가 이걸 소비해 소프트
    청산/add-게이트에 반영하되, 하드 안전(stop/giveback/anti-martingale/1R)이 항상 선점한다."""

    EXIT = "exit"    # 약세 증거 종합이 청산 문턱 도달
    HOLD = "hold"    # 한 축이 약해도 다른 축이 받침 → 홀드(흔들기 생존)
    ADD = "add"      # 구조·모멘텀·거래량·레짐이 종합적으로 강함(불탈 자격 — 크기는 clamp 가 결정)


# KospiRegimeState value 미러(trade.observe.market_context.kospi_regime.KospiRegimeState). manage 는
# observe 를 import 하지 않는다(의존 방향·기저 계층 규칙) → value 문자열로만 받는다(ctx.regime_state).
_REGIME_BULL = "bull"
_REGIME_BEAR = "bear"
# (미사용 _REGIME_SIDEWAYS 상수 제거 — safety-audit 2026-07-19 L1: effective_manage_regime 의
# bull→"sideways" 강등은 sideways=0.0(중립)이 bull(+)보다 항상 덜 공격적이라는 전제 위에 서 있다.
# 미래에 sideways 전용 bias 분기를 추가하려면 그 demote-only 계약부터 재검토할 것.)


@dataclass(frozen=True)
class ExitForecastParams:
    """exit-forecast 노브 — 전부 문헌 prior(plan §5)·env 노출·shadow-tune 대상. 매직넘버 inline 금지."""

    # 축 가중(hand-crafted·상관 그룹핑 > 데이터 최적화). 구조 = thesis 코어(최고)·거래량 = nudge(최소).
    w_structure: float = 1.0
    w_momentum: float = 0.7
    w_volume: float = 0.5
    # ①구조 축 성분(각 성분 합 후 [-1,1] clamp)
    vwap_weight: float = 0.5          # price > vwap → +·< vwap → -
    structure_lo_break: float = -1.0  # price < structure_lo(지지 이탈) = 강한 약세
    structure_lo_hold: float = 0.3    # price 가 structure_lo 위 = 약한 강세
    day_range_weight: float = 0.3     # 당일 range 내 위치(상단=강세·하단=약세)
    day_range_hi: float = 0.66        # (price-low)/(high-low) 이 이상 = 상단(강세)
    day_range_lo: float = 0.34        # 이하 = 하단(약세)
    # ②모멘텀 축 — Wilder RSI. strength = clamp((rsi - neutral)/scale, -1, 1). 50=중립·75→+1·25→-1.
    rsi_neutral: float = 50.0
    rsi_scale: float = 25.0
    # ③거래량 축 — dryup(참여 고갈=약세 nudge)·surge(활발=약강세). 방향은 구조 축이 소유(이중계산 회피).
    dryup_floor: float = 0.5          # rvol 이 이 미만 = 거래량 고갈
    dryup_penalty: float = -0.5       # dryup 시 기여(soft — 구조 강세가 덮을 수 있게)
    surge_thr: float = 2.0            # rvol 이 이 이상 = 활발한 참여
    surge_bonus: float = 0.4          # surge 시 기여
    # ④레짐 가산 bias(승수 아님·위 모듈 docstring 근거). bear 를 약간 강하게(비대칭 caution).
    regime_bias_bull: float = 0.4
    regime_bias_bear: float = -0.5
    # 행동 매핑 임계(eff_score = clamp(raw + regime_bias, ±score_clip) 기준). exit_thr < add_thr 불변식.
    exit_thr: float = -0.8
    add_thr: float = 1.2
    score_clip: float = 3.0
    # 관측 confidence 게이트 — 데이터 있는 축 수가 이 미만이면 EXIT/ADD 금지(HOLD). 단일-축 청산 차단.
    min_axes_for_action: int = 2
    # M-U6 thesis-invalidation → forecast 급감 채널(가산 bias ≤ 0 only).
    # anticipatory: streak/confirm 진행률 x weight (풀 확정 시 ~-1.5 → exit 영역).
    thesis_anticipatory_weight: float = 1.5
    # close_confirm 지지 이탈 slam (하드 청산 경로와 병행 — lean/레버 변조용).
    thesis_close_confirm_slam: float = 2.5
    # time dead-money: bars_held/stall 진행률 x weight when mfe < min (time_stop 하드 청산과 병행).
    thesis_time_weight: float = 0.8
    thesis_time_stall_bars: int = 5
    thesis_time_min_mfe_r: float = 0.5
    # A2 DART 호재 catalyst → conviction(ADD lean) 가산 bias(≥0 only). thesis_invalidation_bias(≤0)의
    # 양성 거울 — 당일 호재 공시(자사주+30/공급계약+20/무상증자+10·negation 가드 기적용)가 forecast 를
    # ADD 쪽으로만 밀 수 있다. **절대 EXIT 방향 기여 불가**(≥0 클램프)·**min_axes 우회 불가**(호재 단독
    # ADD 금지 — action_ok 에 미반영, n_axes>=2 유지). severity[0,+30]→[0,1] 정규화 x w_catalyst → cap.
    # prior: scale 30(treasury_acquire max severity)·w 0.4(거래량 축 0.5 이하·confirmation nudge 위상)·
    # cap 0.4. 이론 prior — shadow 보정(원칙 G). 당일 공시만(폴 윈도우 기보장).
    catalyst_severity_scale: float = 30.0
    w_catalyst: float = 0.4
    catalyst_cap: float = 0.4
    # 슬라이스 C(상황인지 컨텍스트 §5-C): 뉴스 velocity surge(NEWS_VELOCITY_SURGE·6층 관련성 필터
    # 정화)를 **같은 catalyst 채널**에 합류 — DART severity 와 OR(=max·동일 [0,scale] 축·이중계상
    # 방지). 입력 = ManageContext.news_velocity_surge(스캔 vote)+news_catalyst_age_sec(스캔시점 기사
    # 나이·초). 신선도 = age ≤ velocity_catalyst_max_age_sec **필수**(age 미상 = 검증 불가 = 무기여 —
    # CatalystConfirm NA 동형 보수측). severity prior 10.0 = DART 최약 tier(무상증자 +10) — 관심 급증은
    # 확정 기업행위보다 약한 촉매. max_age prior 23400 = KR 세션 6.5h(ActivationParams.catalyst_max_
    # age_sec 동일 prior·드리프트 가드 테스트). 0 = 채널 off. ≥0 only·min_axes 불변(catalyst 동일).
    velocity_catalyst_severity: float = 10.0
    velocity_catalyst_max_age_sec: float = 23400.0
    # D-1: LLM 해석 severity[0,1] x max = catalyst 축 합류(OR=max·prior 5 = velocity 열위). 0 = off.
    interpretation_catalyst_max: float = 5.0
    # 슬라이스 A(상황인지 컨텍스트·flow_V2/manage/plan_situational_context.md): 종목이 속한 섹터의
    # **상대 RS 강도**(시장중립 = 섹터수익-시장수익 → regime 직교. 시장 전체 flow 는 공선성으로 배제)를
    # forecast 에 ± 가산 bias 로 — `_regime_bias`(±both) 템플릿 동형: **eff 에만·action_ok 불변·양방향
    # min_axes 게이트**(약섹터가 min_axes 우회 = knife-edge 재도입 금지). 강섹터 = +가산(ADD 여유·단독
    # 불가), 약섹터 = -가산(EXIT 문턱 가까이). 입력 = ManageContext.sector_strength ∈ [-1,1](RS pctile
    # 중앙 0 정규화·None = 무기여). w_sector prior = **grade ⑤ 섹터축 복리 고려 보수적**(regime 0.4~0.5
    # 대비 낮게 — 진입 사이징에 이미 섹터 반영됨). cap = 대칭(±). shadow 보정(원칙 G).
    w_sector: float = 0.3
    sector_cap: float = 0.3

    def __post_init__(self) -> None:
        for _n, _v in (
            ("w_structure", self.w_structure), ("w_momentum", self.w_momentum),
            ("w_volume", self.w_volume),
        ):
            if not (math.isfinite(_v) and _v >= 0):
                raise ValueError(f"ExitForecastParams.{_n} must be a finite number >= 0, got {_v!r}")
        if not (math.isfinite(self.rsi_scale) and self.rsi_scale > 0):
            raise ValueError(
                f"ExitForecastParams.rsi_scale must be a finite number > 0, got {self.rsi_scale!r}"
            )
        if not (math.isfinite(self.score_clip) and self.score_clip > 0):
            raise ValueError(
                f"ExitForecastParams.score_clip must be a finite number > 0, got {self.score_clip!r}"
            )
        if not (math.isfinite(self.exit_thr) and math.isfinite(self.add_thr)
                and self.exit_thr < self.add_thr):
            raise ValueError(
                f"ExitForecastParams: exit_thr ({self.exit_thr}) must be finite and < "
                f"add_thr ({self.add_thr})"
            )
        if type(self.min_axes_for_action) is bool or not isinstance(self.min_axes_for_action, int) \
                or self.min_axes_for_action < 1:
            raise ValueError(
                f"ExitForecastParams.min_axes_for_action must be an int >= 1, "
                f"got {self.min_axes_for_action!r}"
            )
        for _n, _v in (
            ("thesis_anticipatory_weight", self.thesis_anticipatory_weight),
            ("thesis_close_confirm_slam", self.thesis_close_confirm_slam),
            ("thesis_time_weight", self.thesis_time_weight),
        ):
            if not (math.isfinite(_v) and _v >= 0):
                raise ValueError(f"ExitForecastParams.{_n} must be finite >= 0, got {_v!r}")
        if type(self.thesis_time_stall_bars) is bool or not isinstance(
            self.thesis_time_stall_bars, int
        ) or self.thesis_time_stall_bars < 1:
            raise ValueError(
                f"ExitForecastParams.thesis_time_stall_bars must be int >= 1, "
                f"got {self.thesis_time_stall_bars!r}"
            )
        if not (math.isfinite(self.thesis_time_min_mfe_r) and self.thesis_time_min_mfe_r >= 0):
            raise ValueError(
                f"ExitForecastParams.thesis_time_min_mfe_r must be finite >= 0, "
                f"got {self.thesis_time_min_mfe_r!r}"
            )
        # A2 catalyst: scale 는 finite > 0(정규화 분모), w/cap 은 finite >= 0(≥0 only bias — 음수 불가).
        if not (math.isfinite(self.catalyst_severity_scale) and self.catalyst_severity_scale > 0):
            raise ValueError(
                f"ExitForecastParams.catalyst_severity_scale must be finite > 0, "
                f"got {self.catalyst_severity_scale!r}"
            )
        for _n, _v in (("w_catalyst", self.w_catalyst), ("catalyst_cap", self.catalyst_cap)):
            if not (math.isfinite(_v) and _v >= 0):
                raise ValueError(f"ExitForecastParams.{_n} must be finite >= 0, got {_v!r}")
        # 슬라이스 C velocity catalyst: severity 는 finite >= 0(0 = 채널 off), max_age 는 finite > 0.
        if not (math.isfinite(self.velocity_catalyst_severity)
                and self.velocity_catalyst_severity >= 0):
            raise ValueError(
                f"ExitForecastParams.velocity_catalyst_severity must be finite >= 0, "
                f"got {self.velocity_catalyst_severity!r}"
            )
        if not (math.isfinite(self.velocity_catalyst_max_age_sec)
                and self.velocity_catalyst_max_age_sec > 0):
            raise ValueError(
                f"ExitForecastParams.velocity_catalyst_max_age_sec must be finite > 0, "
                f"got {self.velocity_catalyst_max_age_sec!r}"
            )
        if not (math.isfinite(self.interpretation_catalyst_max)
                and self.interpretation_catalyst_max >= 0):
            raise ValueError(
                f"ExitForecastParams.interpretation_catalyst_max must be finite >= 0, "
                f"got {self.interpretation_catalyst_max!r}"
            )
        # 슬라이스 A: w_sector/sector_cap 은 finite >= 0(±양방향이라 값은 비음·부호는 sector_strength 가).
        for _n, _v in (("w_sector", self.w_sector), ("sector_cap", self.sector_cap)):
            if not (math.isfinite(_v) and _v >= 0):
                raise ValueError(f"ExitForecastParams.{_n} must be finite >= 0, got {_v!r}")


@dataclass(frozen=True)
class ExitForecast:
    """한 틱의 다요인 exit-forecast 판정(순수·attribution 포함). position_manager 가 lean 을 소비한다."""

    lean: ForecastLean
    score: float           # regime+thesis bias 적용·clamp 후 유효 점수(행동 매핑 기준)
    raw_score: float       # bias 前 가중합(축 기여의 순수 합)
    structure: float       # ①구조 축 기여(가중 前 [-1,1])
    momentum: float        # ②모멘텀 축 기여(가중 前 [-1,1])
    volume: float          # ③거래량 축 기여(가중 前 [-1,1])
    regime_bias: float     # ④레짐 가산 bias
    n_axes_present: int    # 데이터가 있던 축 수(구조/모멘텀/거래량 중·honest confidence)
    thesis_bias: float = 0.0  # M-U6: thesis-invalidation 급감(≤0)
    catalyst_bias: float = 0.0  # A2: DART 호재 catalyst 가산(≥0·ADD 쪽으로만)
    sector_bias: float = 0.0  # 슬라이스 A: 섹터 RS 가산(±·attribution·대시보드 reasoning trace)


def _clamp(v: float, lo: float, hi: float) -> float:
    return max(lo, min(hi, v))


def _structure_axis(
    position: Position, ctx: ManageContext, p: ExitForecastParams,
) -> tuple[float, bool]:
    """①구조 — price vs structure_lo·vwap·당일 range. 반환 (기여[-1,1], 데이터_있음).

    성분 합 후 clamp. 어떤 성분도 없으면 데이터_없음(0, False). structure_lo 이탈 = 강한 약세(지지 붕괴).
    """
    price = ctx.last_price
    parts: list[float] = []
    have = False
    # vwap: 위 = 강세·아래 = 약세
    if ctx.vwap is not None and math.isfinite(ctx.vwap) and ctx.vwap > 0:
        have = True
        parts.append(p.vwap_weight if price > ctx.vwap else -p.vwap_weight)
    # structure_lo(진입 동결 지지 레벨): 이탈 = 강한 약세·위 = 약한 강세
    if position.structure_lo is not None and math.isfinite(position.structure_lo):
        have = True
        parts.append(p.structure_lo_break if price < position.structure_lo else p.structure_lo_hold)
    # 당일 range 내 위치: 상단 = 강세·하단 = 약세
    if (
        ctx.day_high is not None and ctx.day_low is not None
        and math.isfinite(ctx.day_high) and math.isfinite(ctx.day_low)
        and ctx.day_high > ctx.day_low
    ):
        have = True
        pos_in_range = (price - ctx.day_low) / (ctx.day_high - ctx.day_low)
        if pos_in_range >= p.day_range_hi:
            parts.append(p.day_range_weight)
        elif pos_in_range <= p.day_range_lo:
            parts.append(-p.day_range_weight)
    if not have:
        return 0.0, False
    return _clamp(sum(parts), -1.0, 1.0), True


def _momentum_axis(ctx: ManageContext, p: ExitForecastParams) -> tuple[float, bool]:
    """②모멘텀 — Wilder RSI. strength = clamp((rsi - neutral)/scale, -1, 1). 반환 (기여, 데이터_있음)."""
    if ctx.rsi is None or not math.isfinite(ctx.rsi):
        return 0.0, False
    return _clamp((ctx.rsi - p.rsi_neutral) / p.rsi_scale, -1.0, 1.0), True


def _volume_axis(ctx: ManageContext, p: ExitForecastParams) -> tuple[float, bool]:
    """③거래량 — RVOL dryup(참여 고갈=약세 nudge)/surge(활발=약강세). 방향은 구조가 소유(이중계산 회피).

    dryup 은 soft(구조 강세가 덮을 수 있게 = 저거래 흔들기 생존의 핵심). 정상 대역 = 0(중립).
    """
    if ctx.rvol is None or not math.isfinite(ctx.rvol) or ctx.rvol < 0:
        return 0.0, False
    if ctx.rvol < p.dryup_floor:
        return _clamp(p.dryup_penalty, -1.0, 1.0), True
    if ctx.rvol >= p.surge_thr:
        return _clamp(p.surge_bonus, -1.0, 1.0), True
    return 0.0, True


def _regime_bias(ctx: ManageContext, p: ExitForecastParams) -> float:
    """④레짐 가산 bias(승수 아님). None/sideways = 0(중립·graceful degrade).

    ⚠️ demote-only 계약(trend x vol 결합의 전제): effective_manage_regime 이 bull ∧ 고변동을
    "sideways" 로 강등해 이 함수에 주입한다 — sideways(0.0)는 bull(regime_bias_bull>0)보다 항상
    덜 공격적이어야 한다. sideways 에 양의 bias 를 주는 분기를 추가하면 그 강등이 위험 *증가*
    방향으로 뒤집힌다(금지 — 추가 전 effective_manage_regime 계약 재검토).
    """
    if ctx.regime_state == _REGIME_BULL:
        return p.regime_bias_bull
    if ctx.regime_state == _REGIME_BEAR:
        return p.regime_bias_bear
    return 0.0  # sideways · None(미분류/미배선) · 미상값 → 중립


def _thesis_invalidation_bias(
    position: Position, ctx: ManageContext, p: ExitForecastParams,
) -> float:
    """M-U6: thesis 붕괴 증거 → forecast 급감(≤0 only). 하드 청산 대체 아님.

    ① anticipatory 이탈 진행률(streak/confirm)
    ② close_confirm 지지 이탈 slam
    ③ time dead-money 진행(bars_held/stall ∧ mfe < min)
    """
    parts: list[float] = []
    streak = ctx.anticipatory_below_streak
    if streak is not None and streak > 0:
        conf = ctx.anticipatory_confirm_polls
        if type(conf) is bool or not isinstance(conf, int) or conf < 1:
            conf = 3
        progress = min(1.0, float(streak) / float(conf))
        parts.append(-p.thesis_anticipatory_weight * progress)
    if ctx.close_confirm_break:
        parts.append(-p.thesis_close_confirm_slam)
    if ctx.bars_held is not None and ctx.bars_held > 0:
        r = position.per_share_risk
        if r > 0 and math.isfinite(ctx.last_price):
            hw = max(position.high_water_price, ctx.last_price)
            mfe_r = (hw - position.entry_price) / r if hw > position.entry_price else 0.0
            if mfe_r < p.thesis_time_min_mfe_r:
                tprog = min(
                    1.0,
                    float(ctx.bars_held) / float(p.thesis_time_stall_bars),
                )
                parts.append(-p.thesis_time_weight * tprog)
    if not parts:
        return 0.0
    return _clamp(sum(parts), -p.score_clip, 0.0)


def _catalyst_bias(ctx: ManageContext, p: ExitForecastParams) -> float:
    """A2: DART 호재 공시 → forecast 가산 bias(≥0 only). None/비유한/≤0 severity = 0(무기여).

    당일 호재(best_positive.severity∈[0,+30]) → [0,1] 정규화 x w_catalyst → cap. **EXIT 방향 절대
    기여 불가**(≥0 클램프 — eff 를 올리기만) · ADD 쪽으로만. **min_axes 우회 불가**(action_ok 에 미반영
    = 호재 단독으로 ADD 를 열지 못함, n_axes>=2 필수 유지 — thesis EXIT 채널과 대칭 반대). thesis_bias
    (≤0)의 양성 거울."""
    sev = ctx.positive_catalyst_severity
    if sev is None or not math.isfinite(sev) or sev <= 0.0:
        sev = None
    # 슬라이스 C: 뉴스 velocity surge 를 같은 축([0,scale])의 severity 로 매핑해 OR(=max) 합류 —
    # 이중계상 방지(가산 아님). 신선도 필수: 스캔시점 기사 나이(age)가 있고 상한 이내일 때만
    # (age 미상 = 검증 불가 = 무기여·CatalystConfirm NA 동형). severity 0 = 채널 off.
    if p.velocity_catalyst_severity > 0.0 and ctx.news_velocity_surge:
        age = ctx.news_catalyst_age_sec
        if (age is not None and math.isfinite(age)
                and 0.0 <= age <= p.velocity_catalyst_max_age_sec):
            vel = p.velocity_catalyst_severity
            sev = vel if sev is None else max(sev, vel)
    # D-1: LLM 해석 severity(0..1 x max·prior 5 — LLM 신뢰 하위) 도 같은 축 OR=max(천장 불변).
    if p.interpretation_catalyst_max > 0.0:
        iv = ctx.interpretation_catalyst_severity
        if iv is not None and math.isfinite(iv) and 0.0 < iv <= 1.0:
            unit = iv * p.interpretation_catalyst_max
            sev = unit if sev is None else max(sev, unit)
    if sev is None:
        return 0.0
    norm = _clamp(sev / p.catalyst_severity_scale, 0.0, 1.0)
    return _clamp(norm * p.w_catalyst, 0.0, p.catalyst_cap)


def _sector_bias(ctx: ManageContext, p: ExitForecastParams) -> float:
    """슬라이스 A: 종목 섹터의 상대 RS 강도 → forecast 가산 bias(± 양방향·`_regime_bias` 동형).

    입력 = ctx.sector_strength ∈ [-1,1](RS pctile 중앙 0 정규화·강섹터 +1·약섹터 -1). None/비유한 =
    0(무기여·regime None 동형·graceful). **eff 에만 진입·action_ok 미반영**(catalyst 동일 — 섹터 단독
    으로 min_axes 우회 금지·knife-edge 차단). 강섹터 = +가산(ADD 여유), 약섹터 = -가산(EXIT 문턱 가까이).
    시장중립 RS 라 regime_bias 와 직교(시장 전체 flow 배제 — 설계 §2). |bias| ≤ sector_cap.
    """
    ss = ctx.sector_strength
    if ss is None or not math.isfinite(ss):
        return 0.0
    return _clamp(_clamp(ss, -1.0, 1.0) * p.w_sector, -p.sector_cap, p.sector_cap)


def compute_exit_forecast(
    position: Position, ctx: ManageContext, params: ExitForecastParams | None = None,
) -> ExitForecast:
    """(Position 스냅샷 + 축-투입 ManageContext) → ExitForecast. 순수·결정론.

    raw = w_s·구조 + w_m·모멘텀 + w_v·거래량.
    eff = clamp(raw + regime_bias + thesis_bias + catalyst_bias, ±score_clip).
    lean = EXIT/ADD/HOLD. 축 < min_axes 이면 HOLD — **단 thesis_bias < 0 이면
    액션 허용**(thesis 자체가 관측 근거·M-U6). **catalyst_bias(≥0·A2)는 eff 만 올리고 action_ok 는
    바꾸지 않는다** — 호재 단독으로 ADD 를 열지 못함(min_axes 우회 금지·EXIT 절대 불생성). 소프트 청산
    경로 아님(소비자는 레버/게이트).
    """
    p = params or ExitForecastParams()
    s_val, s_have = _structure_axis(position, ctx, p)
    m_val, m_have = _momentum_axis(ctx, p)
    v_val, v_have = _volume_axis(ctx, p)
    n_present = int(s_have) + int(m_have) + int(v_have)

    raw = p.w_structure * s_val + p.w_momentum * m_val + p.w_volume * v_val
    bias = _regime_bias(ctx, p)
    thesis_b = _thesis_invalidation_bias(position, ctx, p)
    catalyst_b = _catalyst_bias(ctx, p)
    sector_b = _sector_bias(ctx, p)  # 슬라이스 A: ± 섹터 RS bias(eff 만·action_ok 불변)
    eff = _clamp(raw + bias + thesis_b + catalyst_b + sector_b, -p.score_clip, p.score_clip)

    # thesis 증거 있으면 축 부족 HOLD 우회(단일 축 knife-edge 가 아니라 thesis 채널). catalyst_b·
    # sector_b 는 여기 미포함 — 촉매/섹터만으로는 축 게이트를 열지 못한다(단독 lean-flip 금지·설계 §2).
    action_ok = n_present >= p.min_axes_for_action or thesis_b < 0.0
    if not action_ok:
        lean = ForecastLean.HOLD
    elif eff <= p.exit_thr:
        lean = ForecastLean.EXIT
    elif eff >= p.add_thr:
        lean = ForecastLean.ADD
    else:
        lean = ForecastLean.HOLD

    return ExitForecast(
        lean=lean, score=eff, raw_score=raw,
        structure=s_val, momentum=m_val, volume=v_val,
        regime_bias=bias, n_axes_present=n_present, thesis_bias=thesis_b,
        catalyst_bias=catalyst_b, sector_bias=sector_b,
    )
