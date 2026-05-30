"""Pure indicator math (ATR, average volume) over daily OHLCV bars.

No I/O, no KIS coupling — functions accept any bar exposing high/low/close/volume
(structural typing) so they stay testable in isolation and reusable across feeds.
"""
from v3_trader.indicators.daily_indicators import avg_volume, wilder_atr

__all__ = ["avg_volume", "wilder_atr"]
