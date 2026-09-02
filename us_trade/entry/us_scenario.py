"""US shadow entry scenarios v1 (U4) — U3 후보 → 사다리 진입 계획 (limit-only·구조 손절·1R).

철학 바인딩(전역 research §1): **널널한 1차**(구조 파생 얕은 눌림 limit — 완벽점 대기 X) +
**계획된 2차 사다리**(shared ``build_tranche_plan`` — anti-martingale·1R 예산 고정을 구조로 강제) +
구조 손절(전일 저가 - 버퍼) + 비대칭 target(R 배수).

좌표는 전부 후보의 실측 레벨(prior_high/prior_low·capture_price)에서 파생하고 ``us_tick`` 격자로
정렬한다. 좌표를 만들 수 없으면 사유와 함께 건너뛴다(honest gap — 날조 좌표 금지, KR scenario_gap
_reason 규약 동형). 통화 주의: shared 사이징/저널 필드명의 ``_krw`` 접미는 KR 명명 유산이며 산술은
통화무관 — US 는 전 필드 USD 로 해석한다(us_flow/entry/research.md §2·Market enum 이 도메인 구분).
"""
from __future__ import annotations

import math
from dataclasses import dataclass

from trade.shared.contracts.candidate_schema import CandidateItem
from trade.shared.quant.tranche_plan import TranchePlan, build_tranche_plan
from trade.shared.utils.us_tick import round_to_us_tick

from us_trade.strategy.us_catalog import UsStrategySeed, match_seed


@dataclass(frozen=True)
class UsShadowSizing:
    """Shadow 사이징 운용 파라미터(러너가 env 소싱). risk_per_trade_pct 기본 0.5 = shared
    SizingParams 와 동일 문헌 prior(Qullamaggie envelope 0.25~1%). equity 는 shadow 장부 자본."""

    equity_usd: float = 100_000.0
    risk_per_trade_pct: float = 0.5
    max_position_pct: float = 20.0

    def __post_init__(self) -> None:
        if self.equity_usd <= 0 or self.risk_per_trade_pct <= 0 or self.max_position_pct <= 0:
            raise ValueError("UsShadowSizing fields must be > 0")

    @property
    def risk_budget_usd(self) -> float:
        return self.equity_usd * self.risk_per_trade_pct / 100.0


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
    # 완료 일봉에서 계획 시점에 동결한 관리 축. None은 생산 불가/구 후보이며 기존 fixed-R 관리로
    # 정직하게 폴백한다. fill 뒤 재계산하지 않아 미래 봉이 진입 조건을 소급 변경하지 못한다.
    atr_at_entry: float | None = None
    swing_low_at_entry: float | None = None


@dataclass(frozen=True)
class UsScenarioGap:
    """좌표 미산출 후보의 정직 기록(사유 스탬프 — 침묵 드롭 금지)."""

    symbol: str
    reason: str


def build_us_scenario(
    item: CandidateItem,
    *,
    seed: UsStrategySeed,
    sizing: UsShadowSizing,
    trading_date: str,
    now_iso: str,
) -> UsScenario | UsScenarioGap:
    """한 후보의 진입 geometry 를 시드 규칙으로 산출. 실패 = 사유 있는 gap(날조 금지)."""
    capture = item.capture_price
    levels = item.key_levels
    hi, lo = levels.prior_high, levels.prior_low
    if capture is None or capture <= 0:
        return UsScenarioGap(item.symbol, "no_capture_price")
    if hi is None or lo is None or not (hi > lo > 0):
        return UsScenarioGap(item.symbol, "levels_absent")
    day_range = hi - lo  # 1일 변동성 프록시(후보 계약에 ATR 부재 — 구조 파생·research §5)

    # 라운딩 전에 raw geometry 를 검증한다 — us_tick 은 비양수 가격에 fail-loud 이므로(정확 산술
    # 계약) 병리 입력(레인지 >> 가격 등)은 여기서 정직 gap 으로 걸러져야 한다.
    raw_leg1 = capture - seed.leg1_offset_range * day_range
    raw_leg2 = raw_leg1 - seed.leg2_depth_range * day_range
    # stop 앵커(검수 F5): 시드 전제에 무효화 센서를 결부 — gap 시드는 전일 고가(갭 하단) 기준.
    stop_anchor_level = hi if seed.stop_anchor == "prior_high" else lo
    raw_stop = stop_anchor_level - seed.stop_buffer_range * day_range
    if not (raw_leg1 > raw_leg2 > raw_stop > 0):
        return UsScenarioGap(item.symbol, "geometry_invalid")
    leg1 = round_to_us_tick(raw_leg1, "down")
    leg2 = round_to_us_tick(raw_leg2, "down")
    stop = round_to_us_tick(raw_stop, "down")
    if not (leg1 > leg2 > stop > 0):  # 동일-틱 붕괴(초저가 서브페니 등) 재검
        return UsScenarioGap(item.symbol, "geometry_invalid")

    plan = build_tranche_plan(
        plan_id=f"{trading_date}_{item.symbol}_{seed.strategy_id}",
        symbol=item.symbol,
        ladder_prices=(leg1, leg2),
        plan_stop=stop,
        total_risk_budget_krw=sizing.risk_budget_usd,   # 필드명 KR 유산·값 = USD(모듈 docstring)
        account_equity=sizing.equity_usd,
        created_at_utc=now_iso,
        max_position_pct=sizing.max_position_pct,
        first_is_immediate=False,  # limit-only: 1차도 resting limit(눌림 도달 시 체결) — 추격 금지
    )
    if plan is None:
        return UsScenarioGap(item.symbol, "budget_unfundable")

    target = round_to_us_tick(leg1 + seed.target_r * (leg1 - stop), "nearest")
    atr_at_entry = (
        float(item.atr_at_scan)
        if item.atr_at_scan is not None
        and math.isfinite(item.atr_at_scan)
        and item.atr_at_scan > 0
        else None
    )
    swing_low_at_entry = (
        float(levels.support)
        if levels.support is not None
        and math.isfinite(levels.support)
        and 0 < levels.support < leg1
        else None
    )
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
    )


def build_us_scenarios(
    items: list[CandidateItem] | tuple[CandidateItem, ...],
    *,
    sizing: UsShadowSizing,
    trading_date: str,
    now_iso: str,
    max_scenarios: int,
) -> tuple[list[UsScenario], list[UsScenarioGap]]:
    """후보 리스트(랭킹 순 가정) → 시나리오 상한까지. 무시드 후보 = 매칭 없음 gap(관측)."""
    scenarios: list[UsScenario] = []
    gaps: list[UsScenarioGap] = []
    for item in items:
        seed = match_seed(item.candidate_types)
        if seed is None:  # 무매칭은 cap 소비/보고 대상이 아님(관측 사유 분리)
            gaps.append(UsScenarioGap(item.symbol, "no_seed_match"))
            continue
        if len(scenarios) >= max_scenarios:
            gaps.append(UsScenarioGap(item.symbol, "max_scenarios_cut"))
            continue
        out = build_us_scenario(
            item, seed=seed, sizing=sizing, trading_date=trading_date, now_iso=now_iso
        )
        if isinstance(out, UsScenario):
            scenarios.append(out)
        else:
            gaps.append(out)
    return scenarios, gaps
