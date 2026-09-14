"""C1c RETEST 2-phase — phase-1 순수 판정 (돌파 관측 + 리테스트 확인).

현재 설계 계약 = ``flow_V2/entry/plan.md``. retest 상태와 사건 어휘는 해당 plan의 SH-3 계약을 따른다.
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
from collections.abc import Sequence
from dataclasses import dataclass
from typing import Protocol

from stockbot.shared.quant.limit_reaper import decide_support_lost

# semantics 라벨(provenance) — 리테스트 홀드 확증이 '진짜 확정봉'인지 세션 스칼라 근사인지 정직 표기.
# invalidation.SEM_INTRADAY_APPROX 와 같은 어휘(값 동일)를 공유하되 cross-layer import 없이 로컬 상수로 둔다.
SEM_MINUTE_CONFIRMED = "minute_confirmed"  # 확정 분봉(hold_above_n_bars/rejection_wick) 기반 판정
SEM_INTRADAY_APPROX = "intraday_approx"    # close≈mark·low≈day_low 세션 스칼라 근사(분봉 버퍼 부재 폴백)
# W3-T4a: 분봉 버퍼가 **없는데 그 부재가 확정된 결손**(fetch 실패·요청 floor 미도달 절단)일 때의 판정.
# 이때는 세션 스칼라 근사로 내려가지 않는다 — 근사 폴백은 "분봉 미지원 feed/무거래"를 위한 것이지
# "우리가 못 받은 것"을 덮으라는 계약이 아니다(확증 못 한 리테스트가 확증처럼 소비되던 경로). 판정은
# 항상 **미확증(False)** = 억제 방향이며, 사유는 소비자가 원장에 남긴다.
# 어휘 통합 지점: 결손 사유 자체의 어휘는 feed 층(kis_indicator_feed.INTEGRITY_*)이 임시 소유하고,
# 공용 커널(stockbot/shared/contracts/bar_integrity.py · W3-T2)로 승격될 때 그쪽 code 로 접는다 —
# 여기서 자체 enum 을 만들지 않는다(이원화 금지).
SEM_BAR_INTEGRITY_DEGRADED = "bar_integrity_degraded"

# A-3 prior(문헌/이론·env 조정 대상, prior-first): 확정 N봉 종가 유지 = 리테스트 홀드 확증(n=2).
# lower-wick pin-bar rejection = 하단 윅이 몸통 이상(ratio 1.0) 이면 지지 거부(강한 반전). shadow 로 보정.
_HOLD_N_DEFAULT = 2
_WICK_BODY_RATIO_DEFAULT = 1.0


class RetestBar(Protocol):
    """확정 분봉 1개(OHLC) 구조 타입 — kis_minute_records.MinuteBar 가 만족(duck-typing)."""

    open: float
    high: float
    low: float
    close: float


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


# ── W1-C6 (A-3): 확정 분봉 기반 사건 어휘 ─────────────────────────────────────────
# 세션 스칼라 근사(close≈mark·low≈day_low)를 넘어 **진짜 종가확정 분봉**으로 리테스트 홀드/거부를 판정한다.
# 확정봉만 소비한다(forming/partial 봉은 상류 feed 가 drop — lookahead 방지). honest-None: 버퍼 부재/부족·
# 손상봉·레벨 비유한 → None(= 판정 불가 → 세션 스칼라 근사 폴백 신호, 날조 0).

def _bar_ohlc(bar: RetestBar) -> tuple[float, float, float, float] | None:
    """봉의 (open, high, low, close) 를 유한·양수로 검증해 반환(하나라도 결측/비유한/<=0 → None·honest)."""
    o = _finite_pos(getattr(bar, "open", None))
    h = _finite_pos(getattr(bar, "high", None))
    lo = _finite_pos(getattr(bar, "low", None))
    c = _finite_pos(getattr(bar, "close", None))
    if o is None or h is None or lo is None or c is None or h < lo:
        return None
    return o, h, lo, c


def touched_level(
    bars: Sequence[RetestBar] | None, level: float | None, *, tol_pct: float,
) -> bool:
    """분봉 구간 내 **되돌림 터치** — 어느 봉이든 ``low <= level*(1+tol_pct/100)`` 인가.

    W1-C6 S2(safety-auditor): ``hold_above_n_bars`` 단독 확증은 "돌파 후 고공 유지"만으로 TRIGGERED 를
    만들어 추격을 재도입한다(anti-chase 역행) — 분봉 확증도 폴백 ``retest_confirmed``(touched AND held)와
    동일하게 **터치가 선행**해야 한다. 유한·양수 저가만 판정(손상봉이 터치를 날조하지 않게 — 유효 저가
    0개면 False = 억제 방향·fail-open). ``tol_pct`` ∈ [0,100)(fail-loud·retest_confirmed 동일 계약)."""
    _check_pct("touched_level tol_pct", tol_pct)
    lvl = _finite_pos(level)
    if lvl is None or not bars:
        return False
    threshold = lvl * (1.0 + tol_pct / 100.0)
    for bar in bars:
        lo = _finite_pos(getattr(bar, "low", None))
        if lo is not None and lo <= threshold:
            return True
    return False


def hold_above_n_bars(
    bars: Sequence[RetestBar] | None, level: float | None, n: int,
) -> bool | None:
    """확정 N봉 연속 종가 유지 — 최근 ``n`` 개 확정봉의 종가가 **전부 ``level`` 이상**인가(리테스트 홀드).

    ``bars`` 는 시간오름차순(가장 최근이 마지막)·**확정봉만**(forming 봉은 feed 가 drop). 최근 ``n`` 봉의
    close 가 모두 level 이상이면 True, 하나라도 아래면 False. **honest-None**: bars None/부족(len<n)·
    level None·비유한·<=0·구간 내 손상봉(비유한 close) → None(판정 불가 = 세션 스칼라 근사로 폴백하라는 신호).
    A-3 prior n=2(env ``RETEST_HOLD_BARS``). ⚠️ 홀드 단독은 확증이 아니다 — 소비자(_retest_hold_verdict)가
    ``touched_level`` 과 AND 로 결합해야 함(S2: 터치 없는 확증 = 추격 재도입)."""
    lvl = _finite_pos(level)
    if lvl is None or n < 1 or not bars or len(bars) < n:
        return None
    closes: list[float] = []
    for bar in list(bars)[-n:]:
        c = _finite_pos(getattr(bar, "close", None))
        if c is None:
            return None  # 손상봉 = 판정 불가(날조 금지)
        closes.append(c)
    return all(c >= lvl for c in closes)


def rejection_wick(
    bars: Sequence[RetestBar] | None, level: float | None,
    *, touch_tol_pct: float, min_wick_body_ratio: float,
) -> bool | None:
    """지지 거부 윅(bullish pin-bar) — **최근 확정봉**이 ``level`` 로 되돌아와(하단 윅 터치) 위로 마감했는가.

    조건 셋 다: ①레벨 존 터치(``low <= level*(1+tol)`` = 위에서 되돌아와 접근) ②종가가 레벨 위 유지
    (``close >= level`` = 지지 홀드) ③하단 윅이 몸통 대비 충분히 긺(``lower_wick >= ratio*body``; 몸통≈0
    doji 는 range 대비 절반 이상). lower_wick = ``min(open, close) - low``. A3 역할반전 지지에서 강한 반전 확증
    = ``retest_confirmed`` 의 **보조 확증**(있으면 가점 — 필수 AND 아님). **honest-None**: bars None/빈손·손상봉·
    level 비유한 → None. ``touch_tol_pct`` ∈ [0,100)(fail-loud)·``min_wick_body_ratio`` >= 0(fail-loud)·prior·env."""
    _check_pct("rejection_wick touch_tol_pct", touch_tol_pct)
    if not (math.isfinite(min_wick_body_ratio) and min_wick_body_ratio >= 0.0):
        raise ValueError(f"min_wick_body_ratio must be finite >= 0, got {min_wick_body_ratio!r}")
    lvl = _finite_pos(level)
    if lvl is None or not bars:
        return None
    ohlc = _bar_ohlc(bars[-1])  # 최근 확정봉만
    if ohlc is None:
        return None
    o, h, lo, c = ohlc
    rng = h - lo
    if rng <= 0.0:
        return False  # 무-range 봉 = 윅 판정 불가(거부 아님)
    touched = lo <= lvl * (1.0 + touch_tol_pct / 100.0)
    held = c >= lvl
    lower_wick = min(o, c) - lo
    body = abs(c - o)
    if body > 0.0:
        strong = lower_wick >= min_wick_body_ratio * body
    else:  # doji: 몸통≈0 → range 대비 하단 윅 비중(div-by-zero 회피·긴 아래꼬리=강한 거부)
        strong = lower_wick >= 0.5 * rng
    return touched and held and strong


@dataclass(frozen=True)
class RetestKnobs:
    """C1c 리테스트 래치 env 묶음(O-7) — 양 루프가 개별 kwarg 로 스레딩하는 5노브의 파싱 단일 지점.

    병적 env 값(hold_n<1·ratio<0)은 load 시점 clamp(per-tick fail-loud 소음 방지·safety-audit minor).
    """

    latch_enabled: bool = True
    buffer_pct: float = 0.5
    tol_pct: float = 0.5
    hold_n: int = _HOLD_N_DEFAULT
    wick_body_ratio: float = _WICK_BODY_RATIO_DEFAULT


def load_retest_knobs(settings) -> RetestKnobs:
    """RETEST_* env → RetestKnobs (O-7 SAME-env 공유 로더)."""
    d = RetestKnobs()
    return RetestKnobs(
        latch_enabled=settings.get_bool("RETEST_LATCH_ENABLED", d.latch_enabled),
        buffer_pct=settings.get_float("RETEST_BREAK_BUF_PCT", d.buffer_pct),
        tol_pct=settings.get_float("RETEST_TOL_PCT", d.tol_pct),
        hold_n=max(1, settings.get_int("RETEST_HOLD_BARS", d.hold_n)),
        wick_body_ratio=max(0.0, settings.get_float("RETEST_WICK_BODY_RATIO", d.wick_body_ratio)),
    )
