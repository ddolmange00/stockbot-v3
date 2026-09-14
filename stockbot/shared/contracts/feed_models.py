"""PriceSnapshot + DataFeedProtocol (seam ③).

A snapshot is one observation of a symbol's live price state. The watcher
consumes it to derive a TriggerIntent. Fields beyond `price` are optional
(`None`) because not every feed/market exposes every field; the watcher guards
each field it reads and falls back to the safe WATCH state when a needed field
is absent or non-finite. This keeps the KR (KIS) and future US (Polygon)
adapters free to populate only what they have.
"""
from __future__ import annotations

import math
from dataclasses import dataclass
from datetime import UTC, datetime
from enum import StrEnum
from typing import Protocol, runtime_checkable

# S2-1/F-2(PLAN §6-1): PRICED 스냅샷 나이 상한(초)의 기본값 — **나이 게이트 단일 소스**.
# 소비자 = order_loop(StaleProtectionParams.max_snapshot_age_sec 기본값) + observe_loop(shadow
# ShadowBook env 폴백). 두 루프는 순환 import 관계(order→observe)라 서로의 파라미터 클래스를 참조할
# 수 없어, 공통 기저이자 나이의 출처(``PriceSnapshot.ts_iso``/``age_sec``)인 여기가 SSOT 다.
# 실제 적용값은 SAME env(STALE_PROTECTION_MAX_AGE_SEC)가 양쪽에 주입(F-7 파리티). prior 120.0 =
# 실측 pass 4.5~16s(장중)·p90 43s 대비 ~3x 여유 — shadow 나이 분포(ManageEvalRow.snapshot_age_sec)로
# 보정(prior-first·원칙 G).
DEFAULT_MAX_SNAPSHOT_AGE_SEC: float = 120.0


@dataclass(frozen=True)
class PriceSnapshot:
    symbol: str
    ts_iso: str  # UTC ISO-8601, provenance of the observation
    price: float
    bid: float | None = None
    ask: float | None = None
    vwap: float | None = None
    day_high: float | None = None
    day_low: float | None = None
    volume: float | None = None
    # S0D X-3 VI(변동성완화장치) 상태: True = 이 심볼이 지금 VI/정적·동적 발동으로 단일가 정지 중
    # (KIS inquire-price ``vi_cls_code``/``ovtm_vi_cls_code``가 'N' 아님). None = 미상(필드 부재/비
    # KR 어댑터) → VI 게이트는 fail-open(미탐지가 진입 차단으로 새지 않게). 단일가 구간엔 시장가 체결이
    # 불가하므로 진입 발화를 이번 틱 보류한다(soft — 셋업은 유지). research/03 §4-3.
    vi_active: bool | None = None
    # SH-4.1a: current-session KRX price-band truth from KIS inquire-price. These are NOT
    # historical KeyLevels: they describe today's executable exchange band. ``None`` means the
    # provider did not supply/parse the field and must never be treated as zero.
    session_upper_limit: float | None = None
    session_lower_limit: float | None = None
    session_reference_price: float | None = None
    # Best-level residual quantities from inquire-asking-price. Zero is a material observation
    # (opposite side absent at the price limit); None is unknown/provider unavailable.
    best_bid_qty: float | None = None
    best_ask_qty: float | None = None

    def has_finite_price(self) -> bool:
        return math.isfinite(self.price) and self.price > 0.0

    def age_sec(self, now: datetime) -> float | None:
        """이 관측이 몇 초나 묵었나 = ``now`` - ``ts_iso``. None = 나이 미상(파싱 불가).

        F-2(PLAN §6-1). ``ts_iso`` 는 오래 생산만 되고 **프로덕션 소비자가 0** 이었다 — 그래서 관리
        루프의 유일한 staleness 축이 "가격을 못 받은 틱 수"(``ledger.staleness``)였고, *조회는
        성공했지만 3분 묵은* 가격은 staleness=0(신선)으로 보호 스톱을 통과했다. 이 메서드가 그
        나이를 처음으로 관측 가능하게 만든다.

        ``now`` 는 **필수**(caller 의 틱 클럭 주입 = 결정론·테스트 가능). 순수 함수라 이 모듈은
        시계 유틸에 의존하지 않는다(stockbot.shared 기저 = 상위 레이어 비의존).

        Fail-safe(time_utils.is_expired 동형): 파싱 불가/타입 이상 → **None**(나이 미상)이지
        예외가 아니다 — 나이를 모른다는 이유로 관리 틱을 죽이면 보호 스톱까지 멈춘다. naive ISO 는
        UTC 로 해석해 aware-vs-naive 비교 TypeError 를 원천 차단한다(양쪽 모두 coerce).
        음수(미래 스탬프·클럭 스큐)도 그대로 반환한다 — 상한 비교(``age > max``)에서 자연히
        "신선" 쪽이라 안전하고, 값을 숨기면 스큐 진단이 불가능해진다.
        """
        try:
            ts = datetime.fromisoformat(self.ts_iso.replace("Z", "+00:00"))
        except (ValueError, TypeError, AttributeError):
            return None
        if ts.tzinfo is None:
            ts = ts.replace(tzinfo=UTC)
        ref = now if now.tzinfo is not None else now.replace(tzinfo=UTC)
        try:
            return (ref - ts).total_seconds()
        except (TypeError, OverflowError):
            return None


class PriceLimitState(StrEnum):
    """Current-session exchange-band execution state.

    A limit price alone is insufficient to call a lock: the executable opposite-side residual
    quantity must be observed as zero. Missing depth remains UNKNOWN so callers cannot fabricate
    a lock or a fill from absent order-book data.
    """

    TRADABLE = "tradable"
    UPPER_LOCK = "upper_lock"
    LOWER_LOCK = "lower_lock"
    UNKNOWN = "unknown"


class FillFidelity(StrEnum):
    """How much executable-size truth supported a shadow fill."""

    L1_CAPPED = "L1_CAPPED"
    UNKNOWN_DEPTH = "UNKNOWN_DEPTH"
    LOCKED = "LOCKED"


def l1_executable_qty(
    snapshot: PriceSnapshot, *, side: str, requested_qty: int,
) -> tuple[int, FillFidelity]:
    """Return the executable quantity supported by the observed opposite-side L1.

    A known L1 residual is only evidence for that many shares, never for deeper book liquidity.
    Missing depth preserves the historical full-fill model but labels it UNKNOWN_DEPTH so consumers
    cannot mistake that compatibility fallback for measured depth.
    """
    if requested_qty < 1:
        return 0, FillFidelity.UNKNOWN_DEPTH
    raw = snapshot.best_ask_qty if side.upper() == "BUY" else snapshot.best_bid_qty
    if raw is None or not math.isfinite(raw) or raw < 0.0:
        return requested_qty, FillFidelity.UNKNOWN_DEPTH
    qty = min(requested_qty, max(0, math.floor(raw)))
    return qty, (FillFidelity.LOCKED if qty == 0 else FillFidelity.L1_CAPPED)


def classify_price_limit_state(snapshot: PriceSnapshot) -> PriceLimitState:
    """Classify upper/lower lock from current price-band and L1 residual quantity truth."""

    price = snapshot.price
    upper = snapshot.session_upper_limit
    lower = snapshot.session_lower_limit
    reference = snapshot.session_reference_price
    if not all(
        value is not None and math.isfinite(value) and value > 0.0
        for value in (price, upper, lower, reference)
    ):
        return PriceLimitState.UNKNOWN
    assert upper is not None and lower is not None and reference is not None
    if not lower < reference < upper:
        return PriceLimitState.UNKNOWN
    if math.isclose(price, lower, rel_tol=0.0, abs_tol=1e-9):
        bid_qty = snapshot.best_bid_qty
        if bid_qty is None or not math.isfinite(bid_qty):
            return PriceLimitState.UNKNOWN
        return PriceLimitState.LOWER_LOCK if bid_qty <= 0.0 else PriceLimitState.TRADABLE
    if math.isclose(price, upper, rel_tol=0.0, abs_tol=1e-9):
        ask_qty = snapshot.best_ask_qty
        if ask_qty is None or not math.isfinite(ask_qty):
            return PriceLimitState.UNKNOWN
        return PriceLimitState.UPPER_LOCK if ask_qty <= 0.0 else PriceLimitState.TRADABLE
    return PriceLimitState.TRADABLE


@runtime_checkable
class DataFeedProtocol(Protocol):
    """Pull a current snapshot for a symbol, or None if unavailable.

    Implemented by the Phase 5 KIS adapter (KR) and a future Polygon adapter
    (US). Returning None (rather than raising) lets the watch loop treat a
    transient gap as "no trigger this tick" instead of crashing.
    """

    def get_snapshot(self, symbol: str) -> PriceSnapshot | None: ...


@runtime_checkable
class IndicatorFeed(Protocol):
    """Derived indicators a PriceSnapshot cannot carry on its own.

    RVOL (relative volume) needs a typical-volume baseline and ATR needs a price
    history -- neither is observable from a single snapshot, so they live on a
    separate seam. Both are ENTRY GATES: the activation engine needs raw_rvol to
    classify the RVOL band, and the risk sizer needs atr to place the initial
    stop. A symbol with no indicator producer therefore cannot legitimately be
    sized into a position.

    Returning None means "no producer / not computable yet", and the loop maps
    that to the honest no-entry path (activation stays pending, sizing yields
    qty=0) rather than fabricating a value that would manufacture an entry. The
    Phase 5D KIS adapter (volume -> rvol, bars -> atr) is the first real
    implementation; until then the loop runs with a NullIndicatorFeed and
    produces zero entries by design.

    ``get_rvol`` accepts an optional ``today_volume``: the loop already pulls a
    PriceSnapshot (carrying today's accumulated volume) each tick, so it passes
    that in to spare the feed a duplicate quote call. A feed that needs today's
    volume and is given None may source it itself (the KIS adapter does); a feed
    with no producer (NullIndicatorFeed) ignores it.
    """

    def get_rvol(self, symbol: str, today_volume: float | None = None) -> float | None: ...

    def get_atr(self, symbol: str) -> float | None: ...

    # ②모멘텀 축(exit-forecast) — 완료봉 Wilder RSI([0,100]). None = 미산출(바 부족/producer 없음).
    # ENTRY 게이트가 아니라 관리 forecast 소프트 입력 → 부재(None) = 그 축 중립(진입 차단 아님).
    def get_rsi(self, symbol: str) -> float | None: ...
