"""portfolio_gates — 결정핵 SSOT 슬라이스 1 (flow/07 §R3, capital_accounting 선례).

live(order_loop/shadow observe)와 RiskEngine 이 각자 손으로 들고 있던 **판정식·계산식**을 한 곳으로
모은 순수함수 모음(byte-identical 이동·로직 0 변경). 이 모듈은 **판정·계산만** 담고, 입력 조립(committed
집계·equity 조립)·부수효과(HWM persist)는 호출측 어댑터에 잔류한다(§R3 원칙). 의존 = stdlib/math 뿐 —
PortfolioState·PriceSnapshot 등 상위 타입을 import 하지 않는다(스칼라 in / bool·float out).

비교 방향은 기존 양측과 동일(daily ``<= -limit`` · DD/heat ``>= limit`` · gross ``>``). 로그 문자열은
호출측에 잔류(이 슬라이스는 판정·수치만 공통화 — 메시지 통일은 범위 밖).
"""

from __future__ import annotations

import math
from collections.abc import Iterable


def unrealized_mark_krw(marks: Iterable[tuple[float | None, float, int]]) -> float:
    """보유 포지션 미실현 mark-to-market(KRW). ``Σ (price - entry) * qty_open`` over PRICED 포지션.

    각 mark = ``(price, entry, qty_open)``. ``price`` 가 None 이거나 비유한(inf/nan)이면 그 포지션은
    이 틱에 mark 불가(과도기 gap) → skip(날조 마크 금지). live ``_compute_mtm`` 내부 합산·shadow
    ``_unrealized_mark_krw`` 가 동일 로직을 각자 들고 있던 것을 이 함수로 단일화. price>0 필터(live
    ``has_finite_price``)는 호출측 어댑터에 잔류 — 여기 도달하는 price 는 이미 어댑터가 걸렀거나
    (live) 관측가 그대로(shadow)다.
    """
    unrealized = 0.0
    for price, entry, qty_open in marks:
        if price is None or not math.isfinite(price):
            continue
        unrealized += (price - entry) * qty_open
    return unrealized


def daily_loss_breached(pnl_pct: float, limit_pct: float) -> bool:
    """일일 손실 한도 위반 판정. ``pnl_pct <= -limit_pct`` (RiskEngine·shadow·_compute_mtm 공통식)."""
    return pnl_pct <= -limit_pct


def cumulative_drawdown_breached(dd_pct: float, limit_pct: float) -> bool:
    """누적 드로다운 한도 위반 판정. ``dd_pct >= limit_pct`` (durable peak 대비·양측 공통식)."""
    return dd_pct >= limit_pct


def gross_exposure_breached(projected_pct: float, max_pct: float) -> bool:
    """포트폴리오 gross 노출 cap 위반 판정. ``projected_pct > max_pct`` (양측 공통식)."""
    return projected_pct > max_pct


def portfolio_heat_breached(projected_pct: float, limit_pct: float) -> bool:
    """포트폴리오 총-R heat cap 위반 판정. ``projected_pct >= limit_pct`` (양측 공통식)."""
    return projected_pct >= limit_pct


def stop_width_breached(
    entry_price: float,
    stop_price: float | None,
    *,
    style: str | None,
    day_cap_frac: float,
    swing_cap_frac: float,
) -> bool:
    """S0D Phase0 P0-4 손절폭 상한 skip 게이트(order_loop RiskEngine·shadow 공통 판정식).

    최종 stop 확정 후 ``stop_pct = (entry - stop) / entry`` 가 sleeve 상한을 초과하면 True(진입 REJECT).
    sleeve 축 = candidate ``style`` (DAY/SWING·candidate_schema.STYLES). ``style`` 미상/기타는 DAY 상한
    (더 타이트 = unknown 이 느슨한 상한을 타면 안 됨·classify_market_cap_tier unknown 폴백 철학과 동형).

    판정 불가(no-op·False): entry <=0/비유한 (분모 불가·upstream _chk_proposal_valid 소관) · stop None
    (upstream _chk_stop_loss 소관) · stop >= entry(무효 stop — _chk_stop_loss 가 먼저 차단·여기선 음수
    stop_pct 로 상한 미달) · stop <=0. 이 게이트는 **손절폭 과대만** 본다(날조 금지·다른 게이트 침범 금지).
    """
    if not math.isfinite(entry_price) or entry_price <= 0.0:
        return False
    if stop_price is None or not math.isfinite(stop_price) or stop_price <= 0.0:
        return False
    if stop_price >= entry_price:
        return False
    cap = swing_cap_frac if style == "SWING" else day_cap_frac
    stop_pct = (entry_price - stop_price) / entry_price
    return stop_pct > cap


def rr_too_low(
    entry_price: float,
    stop_price: float | None,
    target_price: float | None,
    *,
    style: str | None,
    min_rr_day: float,
    min_rr_swing: float,
) -> bool:
    """S0D Phase2 T-3 최소 R:R skip 게이트(order_loop RiskEngine·shadow 공통 판정식).

    ``rr = (target - entry) / (entry - stop)`` 가 sleeve 최소 R:R 미만이면 True(진입 REJECT). sleeve 축 =
    candidate ``style``(DAY/SWING·candidate_schema.STYLES). ``style`` 미상/기타 = DAY 최소(더 엄격 = unknown
    이 느슨한 3.0 을 타면 안 됨·stop_width_breached 철학 동형).

    면제(no-op·False): target None (**트레일 모드** — 위에 저항 없는 신고가는 R:R 정의 불가·let winners
    run·fail-OPEN 의도) · entry <=0/비유한 (분모 불가·_chk_proposal_valid 소관) · stop None/비유한/>=entry
    (무효 stop — _chk_stop_loss 선행 차단·여기선 음/0 분모) · target 비유한/<=entry (상방 부재·과대표시 소지).
    이 게이트는 **R:R 과소만** 본다(날조 금지·다른 게이트 침범 금지). target 은 재계산 안 함(호출측이 candidate
    persisted scenario_target 을 그대로 전달 — 결정론·시점 혼입 차단).
    """
    if target_price is None:
        return False  # 트레일 모드 = 면제(fail-open·명시)
    if not math.isfinite(entry_price) or entry_price <= 0.0:
        return False
    if stop_price is None or not math.isfinite(stop_price) or stop_price >= entry_price:
        return False
    if not math.isfinite(target_price) or target_price <= entry_price:
        return False
    denom = entry_price - stop_price  # stop < entry 는 위에서 보장 → denom > 0
    cap = min_rr_swing if style == "SWING" else min_rr_day
    rr = (target_price - entry_price) / denom
    return rr < cap


def max_positions_reached(open_count: int, limit: int) -> bool:
    """동시 보유 포지션 수 상한 도달 판정. ``open_count >= limit`` (RiskEngine·shadow 공통식).

    NEW 심볼(재진입은 duplicate 게이트가 선행)에 대해서만 호출측이 평가한다(집계·중복 판정은 어댑터)."""
    return open_count >= limit


def risk_flag_blocked(flags: Iterable[str], flag: str) -> bool:
    """candidate risk_flag hard-block 술어. ``flag in flags`` (disclosure_block·low_liquidity 등)."""
    return flag in flags


def stale_danger_zone(
    last: float | None,
    current_stop: float,
    per_share_risk: float,
    proximity_r: float,
) -> bool:
    """stale-protection danger zone 술어: ``stop < last <= stop + proximity_r * R``.

    마지막 관측가가 stop 바로 위(gap-down 이면 stop 을 못 보고 뚫을 구간)이면 True. last 부재·비유한은
    danger 판정 불가 → False(날조 금지). ``last <= stop`` 은 이미 (관측된) 합성스톱이 발화했을 값이고,
    stop 에서 멀리 위면 아직 위협 아님. staleness 카운트(연속 blind ≥ ticks)는 호출측 어댑터에 잔류.
    """
    if last is None or not math.isfinite(last):
        return False
    return current_stop < last <= current_stop + proximity_r * per_share_risk


def symbol_committed_notional_krw(
    position_marks: Iterable[tuple[float | None, float, int]],
    resting_notionals: Iterable[tuple[float, int]],
) -> float:
    """③-b 종목 합산 노출: 한 심볼의 book 약정 notional 합(shadow·live 공통 계산식).

    두 입력을 나눠 받는다 — 호출측 어댑터가 이 심볼로 필터링해 조립한다(portfolio_gates 규약: 집계 자체가
    아닌 **합산식**만 공통화·상위 타입 import 0):

    - ``position_marks`` = 보유 포지션 시가평가 = ``(last_seen, entry, qty_open)`` 리스트. 각 포지션은
      ``last_seen`` 이 유한하면 그것으로 mark, 부재/비유한이면 ``entry`` 폴백(``_entry_risk_gate_blocked``
      gross 규약·live compute_gross_exposure snap→last→avg 사다리의 shadow 2단 근사와 동형). ``notional
      += px * qty``.
    - ``resting_notionals`` = 확정가 약정 = ``(price, qty)`` 리스트 = 무장 resting limit(limit_price*qty)
      + 사다리 미체결 leg(trigger_price*qty). 폴백 불요(가격이 곧 약정가).

    positions 에 이미 잡힌 심볼의 plan 은 그 leg1 notional 을 position 이 담으므로 pending leg(미체결)만
    가산(gross 이중계상 방지) — 이 dedup 은 호출측이 pending_legs() 만 넘겨 보장한다.
    """
    total = 0.0
    for last_seen, entry, qty in position_marks:
        px = last_seen if last_seen is not None and math.isfinite(last_seen) else entry
        total += px * qty
    for price, qty in resting_notionals:
        total += price * qty
    return total


def symbol_notional_cap_breached(
    committed_krw: float,
    new_leg_notional_krw: float,
    equity_krw: float,
    cap_pct: float,
) -> bool:
    """③-b 종목 합산 노출 cap 위반 판정: ``committed + new_leg > equity * cap_pct/100`` 이면 True(진입 REJECT).

    cap = 단일-포지션 notional cap(``max_position_pct``)을 **종목 합산**에 재적용 — 같은 종목 다수 setup
    이 한 이름에 과집중하지 않게(신규 매직넘버 0·기존 상수 재사용). shadow·live 공통 판정식.

    판정 불가(no-op·False): equity 비유한/<=0 (cap 소스 부재 → inert·honest·live account_equity<=0 동형) ·
    new_leg_notional 비유한(fail-open·상위 sizer 소관). committed 은 위 ``symbol_committed_notional_krw`` 산출
    (유한). 비교 방향은 gross_exposure_breached 와 동일(``>``). cap 결합은 ``equity * (cap_pct/100)`` — 원
    shadow 인라인식(``eq * cap_frac``)과 부동소수점 결합 순서 동일(byte-identity·경계 판정 보존).
    """
    if not math.isfinite(equity_krw) or equity_krw <= 0.0:
        return False
    if not math.isfinite(new_leg_notional_krw):
        return False
    cap_krw = equity_krw * (cap_pct / 100.0)
    projected = committed_krw + new_leg_notional_krw
    return projected > cap_krw
