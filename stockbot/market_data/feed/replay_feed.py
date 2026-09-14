"""Deterministic replay + null feeds (DataFeedProtocol + IndicatorFeed).

The live loop is wired against two seams -- a price feed (PriceSnapshot) and an
indicator feed (rvol/atr). Neither has a real producer until the Phase 5D KIS
adapter, so two stand-ins live here:

  ReplayFeed         a scripted, deterministic feed used to drive the loop in
                     tests and offline replay. Each symbol carries an ordered
                     list of ReplayTick (snapshot + optional rvol/atr); a single
                     global cursor advances once per loop tick so every per-tick
                     read (snapshot, rvol, atr) sees the SAME observation. A
                     symbol whose script is shorter than the cursor returns None
                     -- the same "transient gap -> no trigger" contract the KIS
                     adapter will honour.

  NullIndicatorFeed  an IndicatorFeed that always returns None. This is the
                     honest live default: with no rvol/atr producer the loop
                     cannot legitimately size an entry, so it produces zero
                     entries rather than fabricating indicator values.

Neither feed does any I/O; ReplayFeed is pure in-memory state.
"""
from __future__ import annotations

from collections.abc import Mapping, Sequence
from dataclasses import dataclass

from stockbot.shared.contracts.feed_models import PriceSnapshot


@dataclass(frozen=True)
class ReplayTick:
    """One scripted observation: a snapshot plus the indicators a feed derives.

    rvol/atr are optional; None reproduces the "no indicator producer" state so a
    script can exercise the honest no-entry path as well as the full entry path.
    """

    snapshot: PriceSnapshot
    rvol: float | None = None
    atr: float | None = None


class ReplayFeed:
    """Scripted price + indicator feed driven by a single advancing cursor.

    Implements both DataFeedProtocol and IndicatorFeed. Call ``advance()`` once at
    the start of each loop tick; it returns False when every symbol's script is
    exhausted so the caller can stop.
    """

    def __init__(self, scripts: Mapping[str, Sequence[ReplayTick]]) -> None:
        self._scripts: dict[str, tuple[ReplayTick, ...]] = {
            symbol: tuple(ticks) for symbol, ticks in scripts.items()
        }
        self._cursor = -1  # advance() moves to 0 before the first read

    def advance(self) -> bool:
        """Step to the next tick. Returns True while any symbol still has data."""
        self._cursor += 1
        return any(self._cursor < len(ticks) for ticks in self._scripts.values())

    @property
    def cursor(self) -> int:
        return self._cursor

    def _current(self, symbol: str) -> ReplayTick | None:
        ticks = self._scripts.get(symbol)
        if ticks is None or not (0 <= self._cursor < len(ticks)):
            return None
        return ticks[self._cursor]

    def get_snapshot(self, symbol: str) -> PriceSnapshot | None:
        tick = self._current(symbol)
        return tick.snapshot if tick is not None else None

    def get_rvol(self, symbol: str, today_volume: float | None = None) -> float | None:
        # Scripted rvol is self-contained; today_volume (a live-loop convenience) is ignored.
        tick = self._current(symbol)
        return tick.rvol if tick is not None else None

    def get_atr(self, symbol: str) -> float | None:
        tick = self._current(symbol)
        return tick.atr if tick is not None else None

    def get_rsi(self, symbol: str) -> float | None:
        # 스크립트 replay 는 RSI 를 모델링하지 않음 → None(exit-forecast 모멘텀 축 중립·honest).
        return None


class NullIndicatorFeed:
    """IndicatorFeed with no producer -- always None (honest no-entry default)."""

    def get_rvol(self, symbol: str, today_volume: float | None = None) -> float | None:
        return None

    def get_atr(self, symbol: str) -> float | None:
        return None

    def get_rsi(self, symbol: str) -> float | None:
        return None
