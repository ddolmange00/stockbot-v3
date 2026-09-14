"""Pure indicator math (ATR, average volume) over daily OHLCV bars.

No I/O, no broker/feed coupling — functions accept any bar exposing
high/low/close/volume (structural typing) so they stay testable in isolation and
reusable across every consumer (discord scanner, trader feed, backtest, report).
Promoted to engine/shared/ so a single implementation feeds all callers (one ATR, not two).
"""
from stockbot.market_data.indicators.daily_indicators import (
    avg_volume,
    bollinger_bands,
    simple_moving_average,
    wilder_atr,
    wilder_rsi,
)

__all__ = [
    "avg_volume",
    "bollinger_bands",
    "simple_moving_average",
    "wilder_atr",
    "wilder_rsi",
]
