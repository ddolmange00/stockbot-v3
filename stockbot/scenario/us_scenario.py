"""US shadow entry scenarios v1 (U4) — U3 후보 → 사다리 진입 계획 (limit-only·구조 손절·1R).

철학 바인딩(전역 research §1): **널널한 1차**(구조 파생 얕은 눌림 limit — 완벽점 대기 X) +
**계획된 2차 사다리**(shared ``build_tranche_plan`` — anti-martingale·1R 예산 고정을 구조로 강제) +
구조 손절(전일 저가 - 버퍼) + 비대칭 target(R 배수).

수익성 게이트(DK-18 S4, 2026-09-03 실측 환류): 좌표가 기하학적으로 유효해도 **비용을 못 이기는
계획은 만들지 않는다**. 2026-09-02 PREMARKET 실계획 12건 중 11건이 왕복비용/총리스크(cost/R) 0.3~1.0
이었고 PAA 는 1.02 = "이기고도 지는" 구조였다. 근본은 전일 레인지(R1)가 ATR 대비 비정상적으로 좁은
날(조용한 inside day)의 스톱이 노이즈 폭보다 좁아지는 것이라, ①스톱 거리에 ATR 하한을 두고(수량은
1R 예산이 자동으로 줄인다) ②그래도 남는 cost/R 초과분은 사유와 함께 거부한다(침묵 드롭 금지).

진입 3분기(DK-18 S6-①): 계획은 좌표만 만들지 않고 **밴드**(``band_worst`` = leg1 지정가 =
지불 상한 · ``band_best`` = leg2 지정가 = 계획이 선언한 더 좋은 자리)와 시드 선언(대기 정책·셋업
국면 archetype·무효화 토큰)을 함께 싣는다. 런타임 판정(즉시 / 대기 / 밴드활성 / 무효)은
``us_trade/entry/us_entry_band.py`` 가 소유하고 ``us_shadow_book.on_quote`` 가 소비한다. 밴드 폭에
새 prior 를 두지 않는 이유 = 그 값은 이미 시드가 ``leg2_depth_range`` 로 선언했다.

좌표는 전부 후보의 실측 레벨(prior_high/prior_low·capture_price)에서 파생하고 ``us_tick`` 격자로
정렬한다. 좌표를 만들 수 없으면 사유와 함께 건너뛴다(honest gap — 날조 좌표 금지, KR scenario_gap
_reason 규약 동형). 통화 주의: shared 사이징/저널 필드명의 ``_krw`` 접미는 KR 명명 유산이며 산술은
통화무관 — US 는 전 필드 USD 로 해석한다(us_flow/entry/research.md §2·Market enum 이 도메인 구분).
"""
from __future__ import annotations

import math
from dataclasses import dataclass, replace
from typing import Any

from stockbot.entry.tranche_plan import (
    SizingBinding,
    TranchePlan,
    build_tranche_plan,
    solve_ladder_base,
)
from stockbot.markets.us.us_cost_model import DEFAULT_US_COST, UsCostModel
from stockbot.markets.us.us_tick import round_to_us_tick, us_tick_size
from stockbot.shared.contracts.candidate_schema import CandidateItem
from stockbot.shared.quant.setup_geometry import apply_stop_atr_floor
from stockbot.strategies.us_catalog import (
    US_INVALIDATION_ANCHORS,
    UsStrategySeed,
    match_seed,
)


@dataclass(frozen=True)
class UsShadowSizing:
    """Shadow 사이징 운용 파라미터. risk_per_trade_pct 기본 0.5 = shared SizingParams 와 동일
    문헌 prior(Qullamaggie envelope 0.25~1%).

    ``equity_usd`` = **단일 장부 NAV 의 US 배분분**(STR-2): 러너가 매 틱
    ``capital_accounting.us_sizing_equity_usd(nav_krw, fx)`` = ``nav × 30% ÷ FX`` 로 산출해
    주입한다(`STRATEGY.md` §1 KR:US 7:3). 구 고정 명목자본 env(``US_SHADOW_EQUITY_USD``)는
    자본 칸막이라 삭제됐다 — 기본값 100,000 은 **분모를 주입하지 않는 계획-투영 경로**
    (승인 지문 생산자 ``analysis.us_trader_advisor``)의 자리표시자이고, 그 경로는
    :meth:`identity_fields` 가 equity 를 지문에서 빼기 때문에 값이 판정에 닿지 않는다.
    """

    equity_usd: float = 100_000.0
    risk_per_trade_pct: float = 0.5
    max_position_pct: float = 20.0

    def __post_init__(self) -> None:
        if self.equity_usd <= 0 or self.risk_per_trade_pct <= 0 or self.max_position_pct <= 0:
            raise ValueError("UsShadowSizing fields must be > 0")

    @property
    def risk_budget_usd(self) -> float:
        return self.equity_usd * self.risk_per_trade_pct / 100.0

    def identity_fields(self) -> dict[str, float]:
        """승인 지문(``us_shadow_approval.scenario_revision``)에 들어가는 사이징 축.

        ``equity_usd`` 는 **제외**한다. 지문의 목적은 "어느 후보·분석·전략 리비전에 대해
        승인했는가"를 고정하는 것인데, STR-2 이후 분모는 합산 NAV 함수라 손익·환율만으로 매 틱
        변한다 — 넣어두면 계획 생산자(명목 자리표시자)와 등록 러너(NAV 배분분)의 값이 절대
        일치하지 않아 **전 승인 매니페스트가 상시 identity mismatch** 로 무효가 된다. 리스크
        예산 비율과 명목 상한은 계획 형상을 실제로 바꾸므로 그대로 지문에 남는다.
        """
        return {
            "risk_per_trade_pct": self.risk_per_trade_pct,
            "max_position_pct": self.max_position_pct,
        }


# ── 수익성 게이트 prior (전부 env 튜너블 · shadow 실측 후 조정 대상) ────────────────
# US_SHADOW_MAX_COST_R = 왕복비용/계획총리스크 상한. 0.35 근거(두 목표 배수 병기 — quant 감사
#   U-2: 아래 2R 산식은 S01/S04 기준이고 2026-09-02 실계획 21건은 **전부 S02**였다):
#     · target 2.0R(S01/S04): 손익비 2:1 → 1.65:1.35, 손익분기 승률 33.3% → 45.0%
#     · target 2.5R(S02 — 실계획 21/21): 2.5:1 → 2.15:1.35, 손익분기 승률 28.6% → 38.6%
#   두 경우 모두 상한 0.35 에서 승률 여유가 10~12%p 남는다. 0.5 를 넘으면 2R 목표로는 손익분기
#   승률이 50% 이상이라 방향성 우위가 없는 한 구조적 마이너스다. **측정 후 조정**: shadow 표본이
#   쌓이면 실현 손익비·승률로 재설정한다(현재는 사전 prior 이지 최적값 주장이 아니다).
# 항등식(주의): cost/R = 왕복비용% ÷ 스톱거리%(계획 평단 기준)라 수량과 무관하다. 즉 이 상한은
#   "스톱거리 하한"과 같은 말이고(0.35 ⇔ 스톱거리 ≥ 0.5523/0.35 = 1.58%), 수량을 줄여서는 절대
#   통과할 수 없다. 그래서 미달분은 사이징이 아니라 **거부**로 처리한다.
DEFAULT_US_MAX_COST_R = 0.35
# US_SHADOW_MIN_STOP_ATR = 스톱거리 하한의 ATR 배수(계획 1차 기준). 0.5 근거: 완료 일봉 ATR14 의
#   절반보다 가까운 스톱은 종목의 통상 일중 노이즈 안에 놓여 방향과 무관하게 긁힌다(전일 레인지
#   R1 이 ATR 대비 좁은 조용한 inside day 에서 구조 스톱이 그렇게 된다 — 2026-09-02 PAA 는
#   R1=0.21 vs ATR=0.486 으로 스톱거리가 0.39 ATR 였다). R1 파생 구조 스톱을 **대체하지 않고**
#   하한만 건다(더 넓은 쪽 채택). **측정 후 조정**: 실 shadow 의 스톱 적중 분포로 재설정한다.
#   이 하한은 계획가에서 한 번, **체결가에서 다시** 판정한다(W2-2) — 아래
#   :func:`fill_breaches_stop_atr_floor` 와 ``UsScenario.stop_atr_floor`` 참조.
DEFAULT_US_MIN_STOP_ATR = 0.5
# US_SHADOW_MAX_PER_SECTOR = 한 섹터에서 동시에 만들 계획 수 상한(0 = 해제). 2 근거: 같은 섹터의
#   종목들은 같은 매크로 충격(유가·금리·규제)에 함께 움직이므로 계획 N 개가 사실상 하나의 베팅
#   N 배다 — plan 당 1R 이 정직해도 섹터가 쏠리면 실제 1회 손실이 N R 이 된다(포트폴리오 거버너의
#   gross/aggregate-risk 캡은 *총량*만 보고 이 상관을 못 본다). 2026-09-02 PREMARKET 실측: 21계획
#   중 Energy 10 · Finance 7 = 두 섹터가 81%. 상한 2 는 동시 계획 상한 10(US_SHADOW_MAX_SCENARIOS)
#   대비 한 섹터 노출을 20% 로 묶는 사전 prior 이며 최적값 주장이 아니다(**측정 후 조정**).
DEFAULT_US_MAX_PER_SECTOR = 2
# 실측 각인(2026-09-02 PREMARKET 후보 25건 · sizing 100k/0.5%/20% · 재현 = 후보 파일 + 그날
# nasdaq_screener 스냅샷 read-only 재생). prior 를 조정할 때 이 표가 기준선이다:
#   · 게이트 전부 OFF          : 계획 21 · 단일 leg 9  · cost/R 중앙 0.718 · 최대 5.203
#   · k=0.5 만(비용 게이트 OFF): 계획 21 · 단일 leg 20 (ATR rung 하한이 2차를 대부분 흡수)
#   · 기본 게이트(섹터 캡 OFF) : 계획 7  · 단일 leg 6  · cost/R 중앙 0.249 · 최대 0.338
#                                 사이징 바인딩 = notional cap 6 / risk budget 1
#   · 기본 게이트 + 섹터 캡 2  : 계획 4  · Energy 5→2 (제외 E·SU·SUN — 전부 랭크 하위)
# 읽는 법: 계획 대부분이 1R 예산이 아니라 **명목 상한**에 묶여 있다 = 스톱이 좁아 1R 을 다 쓰면
# 명목이 20% 를 넘는다는 뜻이고, 이는 cost/R 이 높은 것과 같은 뿌리(좁은 스톱)다.

# provenance 스탬프 어휘(계획이 왜 이 모양인지의 정직 기록 — 라벨이지 판단이 아니다).
PROV_LEG2_INFEASIBLE_SINGLE_LEG = "LEG2_INFEASIBLE_SINGLE_LEG"
PROV_LEG2_WITHIN_ATR_FLOOR_SINGLE_LEG = "LEG2_WITHIN_ATR_FLOOR_SINGLE_LEG"
PROV_STOP_WIDENED_TO_ATR_FLOOR = "STOP_WIDENED_TO_ATR_FLOOR"
# 섹터 캡이 켜져 있는데 후보에 섹터 라벨이 없어 캡을 적용하지 못한 계획(구 후보 파일·스크리너
# 미수록·공란 셀). 캡 통과가 아니라 **캡 미적용**이라는 사실을 계획에 각인한다 — 조용히 통과시키면
# 사후에 "이 계획은 섹터 캡을 통과했다"로 오독된다.
PROV_SECTOR_UNKNOWN_CAP_NOT_APPLIED = "SECTOR_UNKNOWN_CAP_NOT_APPLIED"
PROV_SIZED_BY = {
    SizingBinding.RISK_BUDGET: "SIZED_BY_RISK_BUDGET",
    SizingBinding.NOTIONAL_CAP: "SIZED_BY_NOTIONAL_CAP",
    SizingBinding.BOTH: "SIZED_BY_RISK_BUDGET_AND_NOTIONAL_CAP",
}


@dataclass(frozen=True)
class UsPlanGates:
    """계획 생성 수익성 게이트(DK-18 S4). 값은 prior — 러너가 env 로 덮는다.

    ``max_cost_r``   : env ``US_SHADOW_MAX_COST_R``      (기본 0.35 · ``inf`` = 게이트 해제)
    ``min_stop_atr`` : env ``US_SHADOW_MIN_STOP_ATR``     (기본 0.5 · 0 = 하한 없음)
    ``max_per_sector``: env ``US_SHADOW_MAX_PER_SECTOR``  (기본 2 · 0 = 캡 해제)
    """

    max_cost_r: float = DEFAULT_US_MAX_COST_R
    min_stop_atr: float = DEFAULT_US_MIN_STOP_ATR
    max_per_sector: int = DEFAULT_US_MAX_PER_SECTOR

    def __post_init__(self) -> None:
        if math.isnan(self.max_cost_r) or self.max_cost_r <= 0.0:
            raise ValueError(f"max_cost_r must be > 0 (inf=off), got {self.max_cost_r!r}")
        if not (math.isfinite(self.min_stop_atr) and self.min_stop_atr >= 0.0):
            raise ValueError(f"min_stop_atr must be finite >= 0, got {self.min_stop_atr!r}")
        if self.max_per_sector < 0:
            raise ValueError(f"max_per_sector must be >= 0 (0=off), got {self.max_per_sector!r}")

    @classmethod
    def from_settings(cls, settings: Any) -> UsPlanGates:
        """``Settings``(또는 ``get(key)`` 를 갖는 매핑)에서 env 오버라이드를 읽는다.

        빈 문자열은 미설정과 동일(러너 ``env_float`` 규약 동형), 비수치는 fail-loud.
        """
        def _f(key: str, default: float) -> float:
            raw = settings.get(key)
            if raw is None or str(raw).strip() == "":
                return default
            try:
                return float(str(raw).strip())
            except ValueError as exc:
                raise ValueError(f"{key} must be numeric") from exc

        def _i(key: str, default: int) -> int:
            """정수 knob — 소수 입력은 fail-loud(0.5개 계획은 의미가 없다)."""
            raw = settings.get(key)
            if raw is None or str(raw).strip() == "":
                return default
            try:
                return int(str(raw).strip())
            except ValueError as exc:
                raise ValueError(f"{key} must be an integer") from exc

        return cls(
            max_cost_r=_f("US_SHADOW_MAX_COST_R", DEFAULT_US_MAX_COST_R),
            min_stop_atr=_f("US_SHADOW_MIN_STOP_ATR", DEFAULT_US_MIN_STOP_ATR),
            max_per_sector=_i("US_SHADOW_MAX_PER_SECTOR", DEFAULT_US_MAX_PER_SECTOR),
        )


DEFAULT_US_PLAN_GATES = UsPlanGates()
# 게이트 없는 좌표만 필요한 호출자(book 수명주기 단위 테스트 등)의 명시 우회 — 프로덕션 경로는
# 기본값(DEFAULT_US_PLAN_GATES)을 쓴다.
US_PLAN_GATES_OFF = UsPlanGates(max_cost_r=math.inf, min_stop_atr=0.0, max_per_sector=0)


def plan_cost_r(plan: TranchePlan, *, cost: UsCostModel = DEFAULT_US_COST) -> float:
    """계획 왕복비용 ÷ 계획 총리스크 (단일 SSOT — 게이트와 보고가 같은 산식을 쓴다).

    비용은 계획 평단(``weighted_entry``)에서 평가한 왕복 %를 계획 총명목에 적용한다(1차 근사 —
    ``UsCostModel.round_trip_pct`` 규약: TAF cap 무시 = 보수적). 분모는 계획 총리스크(= 각 leg
    수량 x (leg 가격 - 공유 스톱))이며 이것이 계획이 커밋한 1R 이다.
    """
    entry = plan.weighted_entry()
    round_trip_usd = cost.round_trip_pct(price=entry) / 100.0 * plan.total_notional_krw()
    return round_trip_usd / plan.total_risk_krw()


def realized_cost_r(
    *, fill_price: float, stop: float, cost: UsCostModel = DEFAULT_US_COST,
) -> float:
    """**체결 시점** 왕복비용 ÷ 리스크 — :func:`plan_cost_r` 과 같은 항등식의 leg 단위 형태.

    ``plan_cost_r`` = 왕복% x 총명목 ÷ 총리스크이고, 단일 leg 에서는 수량이 약분돼
    ``왕복% x 체결가 ÷ (체결가 - 스톱)`` 이 된다(수량 무관 — 산식 사본이 아니라 같은 식이다).

    필요한 이유(quant 감사 U-1): 계획 게이트는 **계획가** 기준이라, marketable leg 이 계획가보다
    훨씬 아래에서 체결되면(갭다운 → 스톱 바로 위 프린트) 실제 진입-스톱 거리가 무너져 실현
    cost/R 이 상한의 수 배가 된다. 계획이 통과했다는 사실은 체결이 통과했다는 뜻이 아니다.

    스톱 이하 체결(거리 <= 0)은 ``inf`` — 리스크 0 으로 나누지 않고 "무한히 나쁨"으로 낸다.
    """
    distance = fill_price - stop
    if not (math.isfinite(distance) and distance > 0):
        return math.inf
    return cost.round_trip_pct(price=fill_price) / 100.0 * fill_price / distance


def realized_stop_atr(
    *, entry_price: float, stop: float, atr: float | None,
) -> float | None:
    """**체결 시점** 스톱거리 ÷ ATR — 계획 하한(``min_stop_atr``)과 같은 축의 실현 형태.

    ``entry_price`` 는 이 체결 **이후의 평단**이다(사다리 2차는 평단을 끌어내리므로 leg 체결가가
    아니라 blended 값이 참인 리스크 폭이다 — ``UsShadowPosition.per_share_risk`` 규약 동형).

    ATR 부재/비정상은 ``None`` = **판정 불가**(0 을 날조하지 않는다 — 계획 계층이 ``atr_at_scan``
    결손 때 하한을 아예 적용하지 않는 것과 같은 정직 규약). 스톱 이하 체결은 ``0.0`` = 남은 여유
    0 이며, 이것은 ``realized_cost_r`` 이 같은 상황을 ``inf``(무한히 나쁨)로 내는 것과 같은 사실의
    반대 방향 표현이다.
    """
    if atr is None or not (math.isfinite(atr) and atr > 0.0):
        return None
    distance = entry_price - stop
    if not math.isfinite(distance):
        return None
    return max(distance, 0.0) / atr


def fill_breaches_stop_atr_floor(
    *, entry_price: float, stop: float, atr: float | None, stop_atr_floor: float,
) -> bool:
    """체결 평단 기준 스톱거리가 **그 계획이 커밋한** ATR 하한 미만인가(W2-2).

    필요한 이유(실측 확정): 체결 시점 게이트는 ``realized_cost_r`` 하나뿐인데 그것은 **비용 대비**
    하한이라 ``거리 >= 왕복%/cap x 가격`` 이라는 *가격 %* 바닥으로 환산된다(기본값에서 1.578%).
    ATR 하한은 *변동성* 바닥(``0.5 x ATR``)이라 축이 다르고, ``ATR/가격 > 3.16%`` 인 종목에서는
    ATR 쪽이 더 엄격하다 — 그 구간에서는 갭다운 marketable 체결이 스톱 바로 위에 붙어도 비용
    게이트를 통과한다. 2026-09-02~03 실계획 18건 중 **8건**이 이 창이 열려 있었다(probe: MMED·
    EIX·FRVO·CRK·DELL·GTLB·JLHL·GPRO — 전부 ATR/가격 4.2~25%).

    ``stop_atr_floor`` 는 env 현재값이 아니라 :attr:`UsScenario.stop_atr_floor` = **계획이 확정될
    때 동결한 배수**다(0 = 미적용 계획: ATR 결손·게이트 해제·thesis 무효화 시드[S01 갭]). 계획과
    체결이 서로 다른 하한을 쓰면 게이트가 이원화되고, 시드 예외(F5)가 체결 계층에서 조용히
    되살아난다.

    **격자 잔차 1틱 허용**(quant 감사 U-4 와 같은 사실): 계획은 하한을 raw 좌표에 적용한 뒤 leg
    가격과 스톱을 각각 독립으로 ``us_tick`` 내림하므로, 계획가 그대로의 정직한 resting touch
    체결도 거리가 최대 1틱 짧게 측정된다(실측: 2026-09-02 PAA 계획은 0.494 ATR). 그 잔차를 빼지
    않으면 이 게이트는 **계획 자신의 지정가 체결을 거부**한다.
    """
    if not (math.isfinite(stop_atr_floor) and stop_atr_floor > 0.0):
        return False        # 하한을 걸지 않은 계획 — 체결 계층이 새 하한을 만들어내지 않는다
    if atr is None or not (math.isfinite(atr) and atr > 0.0):
        return False        # 판정 불가 = 미적용(계획 계층 동형)
    if not (math.isfinite(entry_price) and entry_price > 0.0):
        return False        # 가격 손상은 이 게이트의 소관이 아니다(us_tick 은 fail-loud)
    required = stop_atr_floor * atr - us_tick_size(entry_price)
    if required <= 0.0:
        return False        # 하한이 한 틱보다 좁다 = 격자가 이미 상한이라 판정이 무의미
    return (entry_price - stop) < required


@dataclass(frozen=True)
class UsScenario:
    """One planned shadow entry — ladder plan + stop/target/time-stop (전부 사전 계획)."""

    symbol: str
    strategy_id: str
    playbook: str
    plan: TranchePlan            # shared — legs(가격 내림·수량 비증가)·plan_stop 단일 공유
    target: float                # leg1 기준 target_r 배수 (사전 계획 1차 목표)
    time_stop_sessions: int
    trading_date: str            # 후보 파일의 trading_date (시나리오 유효일)
    # 완료 일봉에서 계획 시점에 동결한 변동성 축. 관리(Chandelier)와 **계획**(스톱거리 하한·rung
    # 노이즈 컷, DK-18 S4) 양쪽이 이 한 값을 쓴다. None은 생산 불가/구 후보이며 기존 fixed-R 관리와
    # 하한 미적용으로 정직하게 폴백한다. fill 뒤 재계산하지 않아 미래 봉이 진입 조건을 소급 변경
    # 하지 못한다.
    atr_at_entry: float | None = None
    swing_low_at_entry: float | None = None
    # 계획이 왜 이 모양인지(단일 leg 강등·ATR 하한 적용·수량을 실제로 결정한 예산)의 정직 스탬프.
    # additive-optional — 소비처는 필드 단위로 읽는다(us_shadow_book.register_scenarios 동형).
    provenance: tuple[str, ...] = ()
    cost_r: float | None = None  # 계획 시점 왕복비용/총리스크(게이트 판정에 쓴 실제 값)
    # 이 계획이 **실제로 커밋한** ATR 스톱 하한 배수(0.0 = 미적용). ``gates.min_stop_atr`` 을 그대로
    # 복사하지 않는 이유 = 하한은 세 조건이 모두 참일 때만 산다(ATR 존재 ∧ 게이트 > 0 ∧ 시드가
    # 스톱을 thesis 무효화로 쓰지 않음). 체결 계층(``fill_breaches_stop_atr_floor``)이 env 현재값이
    # 아니라 이 동결값을 재적용해야 ①계획·체결 게이트 이원화가 없고 ②S01 갭 시드의 하한 면제(F5)가
    # 체결 계층에서 되살아나지 않는다. 계획 확정 tick 에 동결 = look-ahead-safe.
    stop_atr_floor: float = 0.0
    # ── DK-18 S6-① 진입 밴드 좌표(즉시/대기/밴드/무효 판정 입력) ─────────────────────
    # ``band_worst`` = leg1 지정가(지불 상한 = 사이징 앵커) · ``band_best`` = leg2 지정가(계획이
    # 스스로 선언한 "더 좋은 자리"). 단일 leg 계획은 둘이 같은 **점 구간**이라 개선 여지가 0 =
    # 대기 근거가 0 이다. 새 prior 를 만들지 않고 이미 선언된 사다리 좌표를 그대로 쓴다
    # (판정 SSOT = stockbot/entry/us_entry_band.py). None = 구 시나리오(밴드 판정 비활성).
    band_best: float | None = None
    band_worst: float | None = None
    # 계획 시점의 진입 의도 — 어휘는 체결 원장의 ``execution_condition`` 재사용(신조어 0).
    # capture 보다 지정가가 아래면 resting touch 대기(LIMIT_TOUCH), 같거나 위면 등록 즉시
    # marketable(MARKETABLE_LIMIT_AT_LAST). 런타임 상태는 ``UsPendingLeg.band_state`` 가 갖는다.
    trigger_intent: str = "LIMIT_TOUCH"
    wait_policy: str = "OFF"              # 시드 선언(us_entry_band.US_WAIT_POLICIES)
    entry_archetype: str = "pullback"     # 시드 선언(셋업 국면 가드 축)
    # 계획 스톱보다 **먼저** 전제를 죽이는 좌표. 토큰과 레벨은 항상 쌍으로 존재하거나 둘 다 없다.
    invalidation_token: str | None = None
    invalidation_level: float | None = None
    # 시드 전제에는 있으나 데이터가 없어 평가 못 하는 무효화 축(정직 gap — 원장에 각인).
    invalidation_unsupported: tuple[str, ...] = ()


@dataclass(frozen=True)
class UsScenarioGap:
    """좌표 미산출 후보의 정직 기록(사유 스탬프 — 침묵 드롭 금지).

    ``reason`` 은 집계 키다(러너가 ``{reason: count}`` 로 센다) — 수치를 섞지 않는다.
    수치는 ``detail`` 로 분리해 개별 사유를 잃지 않게 한다.
    """

    symbol: str
    reason: str
    detail: str | None = None


def build_us_scenario(
    item: CandidateItem,
    *,
    seed: UsStrategySeed,
    sizing: UsShadowSizing,
    trading_date: str,
    now_iso: str,
    gates: UsPlanGates = DEFAULT_US_PLAN_GATES,
) -> UsScenario | UsScenarioGap:
    """한 후보의 진입 geometry 를 시드 규칙으로 산출. 실패 = 사유 있는 gap(날조 금지)."""
    capture = item.capture_price
    levels = item.key_levels
    hi, lo = levels.prior_high, levels.prior_low
    if capture is None or capture <= 0:
        return UsScenarioGap(item.symbol, "no_capture_price")
    if hi is None or lo is None or not (hi > lo > 0):
        return UsScenarioGap(item.symbol, "levels_absent")
    day_range = hi - lo  # 1일 변동성 프록시(구조 파생·research §5). ATR 은 아래 하한 축으로 병용.

    atr_at_entry = (
        float(item.atr_at_scan)
        if item.atr_at_scan is not None
        and math.isfinite(item.atr_at_scan)
        and item.atr_at_scan > 0
        else None
    )

    # 라운딩 전에 raw geometry 를 검증한다 — us_tick 은 비양수 가격에 fail-loud 이므로(정확 산술
    # 계약) 병리 입력(레인지 >> 가격 등)은 여기서 정직 gap 으로 걸러져야 한다.
    raw_leg1 = capture - seed.leg1_offset_range * day_range
    raw_leg2 = raw_leg1 - seed.leg2_depth_range * day_range
    # stop 앵커(검수 F5): 시드 전제에 무효화 센서를 결부 — gap 시드는 전일 고가(갭 하단) 기준.
    stop_anchor_level = hi if seed.stop_anchor == "prior_high" else lo
    raw_stop = stop_anchor_level - seed.stop_buffer_range * day_range
    if not (raw_leg1 > raw_leg2 > 0):
        return UsScenarioGap(item.symbol, "geometry_invalid")

    # ATR 스톱 하한 — 계획 1차 기준. 스톱을 **넓히기만** 하며 수량은 shared 사이징이 1R 예산 안에서
    # 자동으로 줄인다(원칙 "SL 폭이 넓어지면 수량 줄임"). 시드가 스톱을 **thesis 무효화**로 쓰는
    # 경우(S01 갭 유지 전제)는 적용하지 않는다 — 그 스톱은 노이즈 버퍼가 아니라 "전제 사망" 좌표라,
    # 노이즈를 이유로 아래로 옮기면 이미 죽은 전제의 가격대를 사게 된다(F5 와 정면 충돌).
    # 이 계획에 실제로 적용되는 하한을 **한 곳에서** 확정한다 — 스톱 확대·rung 판정·체결 계층
    # (``UsScenario.stop_atr_floor`` → ``fill_breaches_stop_atr_floor``)이 전부 이 값을 공유한다.
    stop_atr_floor = (
        gates.min_stop_atr
        if atr_at_entry is not None
        and gates.min_stop_atr > 0.0
        and not seed.stop_is_thesis_invalidation  # 갭 시드는 ATR 축을 아예 쓰지 않는다(위 주석)
        else 0.0
    )
    # W2-7(2026-09-06): 하한 규칙 자체는 시장 무관이라 공용 커널이 소유한다
    # (``stockbot.shared.quant.setup_geometry`` — KR ``trade_plan._finish_plan``·사이저와 **한 구현**).
    # 연산 순서까지 같아 좌표는 byte-identical 이다. rung 판정(``leg2 - stop < floor_distance``)도
    # 같은 거리 값을 재사용한다(두 번 곱하면 두 값이 갈릴 수 있다).
    floored = apply_stop_atr_floor(
        entry=raw_leg1, stop=raw_stop, atr=atr_at_entry, min_stop_atr=stop_atr_floor,
    )
    floor_distance = floored.floor_distance
    raw_stop = floored.stop
    stop_widened = floored.widened
    if not (raw_leg1 > raw_stop > 0):
        # 하한 적용이 스톱을 0 이하로 밀면(초저가 x 고 ATR) 계획이 성립하지 않는다 — 구조 스톱을
        # 되살리는 조용한 폴백 대신 사유를 남긴다.
        return UsScenarioGap(
            item.symbol,
            "atr_stop_invalid" if stop_widened else "geometry_invalid",
            detail=f"leg1={raw_leg1:.4f} stop={raw_stop:.4f}",
        )

    leg1 = round_to_us_tick(raw_leg1, "down")
    leg2 = round_to_us_tick(raw_leg2, "down")
    stop = round_to_us_tick(raw_stop, "down")
    if not (leg1 > stop > 0):  # 동일-틱 붕괴(초저가 서브페니 등) 재검
        return UsScenarioGap(item.symbol, "geometry_invalid")

    # 2차 rung 판정 — 두 사유로 1차 단일 leg 로 강등한다(계획 전체 폐기 대신·정직 라벨).
    #  ① leg2 <= stop: 종가가 전일 저가 근처인 눌림 좌표 = 2026-09-02 후보 21건 중 9건의 실제
    #     탈락 사유였다. 계획을 버리면 "눌림에서 산다"는 시드가 정작 눌린 종목에서 계획을 못 만든다.
    #  ② leg2 - stop < k*ATR: 스톱에서 노이즈 폭 안에 붙은 rung. 스톱 위지만 체결되는 순간 1틱
    #     흔들림에 잘리는 자리이고, **평단을 스톱 쪽으로 끌어내려 계획 R 을 희석**한다(실측: BNY 는
    #     stop 을 ATR 하한까지 넓히자 죽어 있던 leg2 가 되살아나 cost/R 이 0.718 → 1.066 으로 오히려
    #     악화됐다). 하한은 rung 단위로 걸어야 계획 평단 기준 스톱거리가 k*ATR 을 실질 보장한다 —
    #     **정확히는 "1틱 이내 결손 허용"이다**(quant 감사 U-4): leg 가격과 스톱을 각각 독립으로
    #     us_tick 격자에 내림하므로 두 라운딩 잔차가 반대로 겹치면 거리가 최대 1틱(>=$1 종목에서
    #     $0.01) 짧아질 수 있다(실측 4건 0.485~0.496 ATR = 0.5 대비 최대 3% 결손). 격자 자체가
    #     시장 제약이라 이 잔차는 제거 대상이 아니라 명시 대상이다.
    # 갭 시드(stop = thesis 무효화)는 두 강등 모두 금지 — 사다리가 앵커 아래로 내려간 좌표는
    # 시나리오 자체가 미성립이다(F5 구조 차단).
    provenance: list[str] = []
    leg2_below_stop = not (leg1 > leg2 > stop)
    leg2_inside_floor = not leg2_below_stop and (leg2 - stop) < floor_distance
    if not (leg2_below_stop or leg2_inside_floor):
        ladder = (leg1, leg2)
    elif seed.stop_is_thesis_invalidation:
        return UsScenarioGap(
            item.symbol, "geometry_invalid", detail=f"leg2={leg2:.4f} stop={stop:.4f}",
        )
    else:
        ladder = (leg1,)
        provenance.append(
            PROV_LEG2_INFEASIBLE_SINGLE_LEG if leg2_below_stop
            else PROV_LEG2_WITHIN_ATR_FLOOR_SINGLE_LEG
        )
    if stop_widened:
        provenance.append(PROV_STOP_WIDENED_TO_ATR_FLOOR)

    plan = build_tranche_plan(
        plan_id=f"{trading_date}_{item.symbol}_{seed.strategy_id}",
        symbol=item.symbol,
        ladder_prices=ladder,
        plan_stop=stop,
        total_risk_budget_krw=sizing.risk_budget_usd,   # 필드명 KR 유산·값 = USD(모듈 docstring)
        account_equity=sizing.equity_usd,
        created_at_utc=now_iso,
        max_position_pct=sizing.max_position_pct,
        first_is_immediate=False,  # limit-only: 1차도 resting limit(눌림 도달 시 체결) — 추격 금지
    )
    if plan is None:
        return UsScenarioGap(item.symbol, "budget_unfundable")

    # 수량을 실제로 결정한 예산을 각인한다. NOTIONAL_CAP = 계획이 1R 을 다 쓰지 못했다는 뜻
    # (스톱이 좁아 1R 이 명목 상한을 넘는 포지션을 요구) — 게이트가 아니라 관측 축이다.
    solved = solve_ladder_base(
        ladder_prices=ladder,
        plan_stop=stop,
        total_risk_budget_krw=sizing.risk_budget_usd,
        account_equity=sizing.equity_usd,
        max_position_pct=sizing.max_position_pct,
    )
    if solved is not None:
        provenance.append(PROV_SIZED_BY[solved.binding])

    # 비용 게이트 — 수량과 무관한 축(항등식은 위 상수 주석)이라 사이징으로 구제되지 않는다.
    cost_r = plan_cost_r(plan)
    if cost_r > gates.max_cost_r:
        entry = plan.weighted_entry()
        return UsScenarioGap(
            item.symbol,
            "cost_r_above_cap",
            detail=(
                f"cost_r={cost_r:.3f} cap={gates.max_cost_r:.3f} "
                f"stop_dist_pct={(entry - plan.plan_stop) / entry * 100.0:.3f} "
                f"risk_usd={plan.total_risk_krw():.2f}"
            ),
        )

    target = round_to_us_tick(leg1 + seed.target_r * (leg1 - stop), "nearest")
    swing_low_at_entry = (
        float(levels.support)
        if levels.support is not None
        and math.isfinite(levels.support)
        and 0 < levels.support < leg1
        else None
    )
    # DK-18 S6-① 밴드 좌표 — 사다리에서 파생(새 prior 0). 단일 leg = 점 구간(best == worst).
    band_worst = ladder[0]
    band_best = ladder[1] if len(ladder) > 1 else ladder[0]
    # 무효화 좌표: 시드가 선언한 토큰의 앵커 레벨을 후보 key_levels 에서 해소한다. 앵커가 계획
    # 스톱 이하면 토큰은 스톱보다 늦게 발화해 아무것도 앞당기지 못하므로 싣지 않는다(중복 축을
    # 원장에 남기면 "무효화 토큰이 발화했다"가 실제로는 스톱 관통과 같은 사건이 된다).
    invalidation_token: str | None = None
    invalidation_level: float | None = None
    unsupported = list(seed.invalidation_unsupported)
    if seed.invalidation_token is not None:
        anchor_name = US_INVALIDATION_ANCHORS[seed.invalidation_token]
        raw_level = getattr(levels, anchor_name, None)
        if (
            raw_level is not None
            and math.isfinite(raw_level)
            and stop < float(raw_level) < leg1
        ):
            invalidation_token = seed.invalidation_token
            invalidation_level = round_to_us_tick(float(raw_level), "down")
        else:
            # 앵커가 없거나 [stop, leg1] 밖 = 이 계획에서는 그 토큰을 쓸 수 없다. 조용히 빼면
            # "무효화 축이 없는 시드"로 보이므로 미지원 목록으로 이관해 사실을 남긴다.
            unsupported.append(seed.invalidation_token)
    return UsScenario(
        symbol=item.symbol,
        strategy_id=seed.strategy_id,
        playbook=seed.playbook,
        plan=plan,
        target=target,
        time_stop_sessions=seed.time_stop_sessions,
        trading_date=trading_date,
        atr_at_entry=atr_at_entry,
        swing_low_at_entry=swing_low_at_entry,
        provenance=tuple(provenance),
        cost_r=cost_r,
        stop_atr_floor=stop_atr_floor,
        band_best=band_best,
        band_worst=band_worst,
        trigger_intent=(
            "MARKETABLE_LIMIT_AT_LAST" if leg1 >= capture else "LIMIT_TOUCH"
        ),
        wait_policy=seed.wait_policy,
        entry_archetype=seed.entry_archetype,
        invalidation_token=invalidation_token,
        invalidation_level=invalidation_level,
        invalidation_unsupported=tuple(unsupported),
    )


def build_us_scenarios(
    items: list[CandidateItem] | tuple[CandidateItem, ...],
    *,
    sizing: UsShadowSizing,
    trading_date: str,
    now_iso: str,
    max_scenarios: int,
    gates: UsPlanGates = DEFAULT_US_PLAN_GATES,
) -> tuple[list[UsScenario], list[UsScenarioGap]]:
    """후보 리스트(랭킹 순 가정) → 시나리오 상한까지. 무시드 후보 = 매칭 없음 gap(관측).

    섹터 집중도 캡(``gates.max_per_sector``)은 이 **횡단면** 함수가 소유한다 — 개별 계획
    (``build_us_scenario``)은 자기 좌표만 알아서 "이미 같은 섹터를 몇 개 만들었나"를 판정할 수
    없다. 후보가 랭킹 순이므로 앞에서부터 채우면 초과분은 자동으로 **랭크 낮은 쪽**이 제외되고,
    카운트는 실제로 **성립한 계획**만 센다(거부된 후보가 섹터 슬롯을 먹지 않는다).
    """
    scenarios: list[UsScenario] = []
    gaps: list[UsScenarioGap] = []
    sector_counts: dict[str, int] = {}
    for item in items:
        seed = match_seed(item.candidate_types)
        if seed is None:  # 무매칭은 cap 소비/보고 대상이 아님(관측 사유 분리)
            gaps.append(UsScenarioGap(item.symbol, "no_seed_match"))
            continue
        if len(scenarios) >= max_scenarios:
            gaps.append(UsScenarioGap(item.symbol, "max_scenarios_cut"))
            continue
        out = build_us_scenario(
            item, seed=seed, sizing=sizing, trading_date=trading_date, now_iso=now_iso,
            gates=gates,
        )
        if not isinstance(out, UsScenario):
            gaps.append(out)
            continue
        # 섹터 캡은 **성립한 계획**에만 적용한다(사유 귀속 정확성): 좌표·비용 게이트에 걸린
        # 후보를 캡으로 먼저 자르면 그 후보의 진짜 탈락 사유(cost_r_above_cap 등)가 사라지고
        # sector_cap 건수만 부풀어 "무엇이 바인딩했나"가 흐려진다. 슬롯도 같은 규칙으로 센다.
        # 섹터 라벨 부재(구 후보 파일·스크리너 미수록·공란)는 캡 대상이 아니다 — 모르는 섹터를
        # 하나의 버킷("")으로 묶으면 무관한 종목들이 서로의 슬롯을 잡아먹는다. 대신 캡을 적용하지
        # **못했다는 사실**을 계획 provenance 에 각인한다.
        sector = item.sector
        if gates.max_per_sector > 0 and sector is None:
            scenarios.append(replace(
                out, provenance=(*out.provenance, PROV_SECTOR_UNKNOWN_CAP_NOT_APPLIED),
            ))
            continue
        if sector is not None and gates.max_per_sector > 0:
            planned = sector_counts.get(sector, 0)
            if planned >= gates.max_per_sector:
                gaps.append(UsScenarioGap(
                    item.symbol,
                    "sector_cap",
                    detail=f"sector={sector} planned={planned} cap={gates.max_per_sector}",
                ))
                continue
        if sector is not None:
            sector_counts[sector] = sector_counts.get(sector, 0) + 1
        scenarios.append(out)
    return scenarios, gaps
