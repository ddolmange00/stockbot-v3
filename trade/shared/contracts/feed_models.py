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
from typing import Protocol, runtime_checkable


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

    def has_finite_price(self) -> bool:
        return math.isfinite(self.price) and self.price > 0.0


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
