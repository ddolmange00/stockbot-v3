"""C1c RETEST 2-phase — phase-1 순수 판정 (돌파 관측 + 리테스트 확인).

설계 SSOT = [design_C1.md §C1c](../../flow_V2/entry/design_C1.md). prior = 02_external_ideas.md **A3**
(TradingView BigBeluga "High Volume Pivot S/R Zones": 가격이 존을 **종가로 돌파하면 저항↔지지 역할
자동 반전** — breakout→리테스트 사다리와 결합). 병목 근거 = M-harness(진입/스탑 품질이 최대 레버)·E2 추격 회피.

**2-phase 모델**: BROKE(``break_observed`` — 저항 위 종가 돌파) → RETEST_ARMED → RETEST_CONFIRMED
(``retest_confirmed`` — 반전된 지지로 되돌아와 홀드) → ENTER. 추격(IMMEDIATE) 대신 리테스트 = 더 타이트
진입·더 나은 R:R.

**버퍼 계약 = decide_support_lost 미러(이원화 회피·§7-8③)**: 이탈 판정 ``close < level*(1-buf/100)``
(`limit_reaper.decide_support_lost`·M-8 close_confirm 소비)의 **UP 방향** 버전이 ``break_observed``
(``close > level*(1+buf/100)``). 같은 [0,100) 버퍼 계약·honest-fail(None/비유한/<=0 → False, 돌파 날조 금지).

**phase-1 은 trade-inert**: 이 순수 predicate 를 소비하는 래치 상태(``ScenarioState.RETEST_ARMED``)·
shadow 큐 배선은 **C1c-1b**(entry-evaluation 권위 dual-loop·order-path 인접·flag-gated·safety-auditor).
여기서는 순수 함수만 — 값은 env·shadow 조정(prior-first·매직넘버 금지).
"""
from __future__ import annotations

import math

from trade.shared.quant.limit_reaper import decide_support_lost


def _finite_pos(x: float | None) -> float | None:
    """유한·양수면 float, 아니면 None(honest — 가비지 피드가 돌파/리테스트를 날조하지 않게)."""
    if x is None or not isinstance(x, (int, float)) or isinstance(x, bool):
        return None
    v = float(x)
    return v if math.isfinite(v) and v > 0.0 else None


def _check_pct(name: str, pct: float) -> None:
    """버퍼/톨러런스 계약 [0, 100) — decide_support_lost 동형(>=100 => 임계 무의미 => boot fail-loud)."""
    if not (math.isfinite(pct) and 0.0 <= pct < 100.0):
        raise ValueError(f"{name} must be in [0, 100), got {pct!r}")


def break_observed(
    *, resistance_level: float | None, reference_close: float | None, buffer_pct: float,
) -> bool:
    """돌파 관측(phase-1 BROKE) — 종가가 저항 레벨을 **버퍼 이상 위로** 마감했는가.

    ``close > resistance_level * (1 + buffer_pct/100)``. decide_support_lost(이탈=DOWN)의 UP 미러 —
    같은 버퍼 계약. A3 prior: 종가 돌파 시 저항이 지지로 역할 반전(그 반전 지지가 리테스트 대상 레벨).
    레벨/종가 None·비유한·<=0 → **False**(fail-open — 돌파 날조 금지). buffer_pct ∈ [0,100)(fail-loud)."""
    _check_pct("break_observed buffer_pct", buffer_pct)
    level = _finite_pos(resistance_level)
    close = _finite_pos(reference_close)
    if level is None or close is None:
        return False
    return close > level * (1.0 + buffer_pct / 100.0)


def retest_confirmed(
    *, broken_level: float | None, bar_low: float | None, reference_close: float | None,
    tol_pct: float,
) -> bool:
    """리테스트 확인(phase-1 RETEST_CONFIRMED) — 반전된 지지(``broken_level``)로 되돌아와 **홀드/바운스**.

    조건 둘 다: ①바 저가가 레벨 근처까지 되돌림(``bar_low <= broken_level*(1+tol_pct/100)`` = 위에서
    레벨을 터치·접근) ②종가가 레벨 **위** 유지(``close >= broken_level`` = 지지 홀드·바운스). 되돌아오지
    않았거나(고공행진) 레벨 아래 마감(지지 실패)이면 미확인. 레벨/저가/종가 None·비유한·<=0 → **False**
    (fail-open). tol_pct ∈ [0,100)(fail-loud). broken_level = break_observed 가 반전시킨 그 저항(=지지)."""
    _check_pct("retest_confirmed tol_pct", tol_pct)
    level = _finite_pos(broken_level)
    low = _finite_pos(bar_low)
    close = _finite_pos(reference_close)
    if level is None or low is None or close is None:
        return False
    touched = low <= level * (1.0 + tol_pct / 100.0)
    held = close >= level
    return touched and held


def break_failed(
    *, broken_level: float | None, reference_close: float | None, buffer_pct: float,
) -> bool:
    """돌파 무효화(phase-1 RETEST_ARMED→ABORTED) — 종가가 반전 지지를 **버퍼 이상 아래로** 마감(A-4).

    ``close < broken_level*(1-buffer_pct/100)`` = ``break_observed``(UP)의 DOWN 미러. 임계 산식을 새로
    쓰지 않고 :func:`limit_reaper.decide_support_lost`(M-8 이탈 판정 SSOT)를 **직접 재사용**한다 — 두 곳이
    같은 [0,100) 버퍼 계약을 공유해 이원화를 원천 차단(§7-8③). ``broken_level`` = ``break_observed`` 가
    반전시킨 저항(=지지). RETEST_ARMED 래치에서 이 판정이 참이면 돌파가 확증적으로 무효화된 것이라 래치를
    ABORTED terminal 로 강등한다(억제-단조: 래치 죽음 = 발화 감소만·상향 경로 0). 레벨/종가 None·비유한·
    <=0 → **False**(fail-open — 무효화 날조 금지). buffer_pct ∈ [0,100)(fail-loud·decide_support_lost 위임).
    """
    return decide_support_lost(
        support_level=broken_level,
        reference_price=reference_close,
        buffer_pct=buffer_pct,
    ).should_reap
