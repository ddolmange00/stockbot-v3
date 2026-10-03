"""Declared measurement semantics shared by the macro collector and explanatory consumers."""
from __future__ import annotations

from dataclasses import dataclass


@dataclass(frozen=True)
class MacroReactionAxis:
    axis: str
    venue: str
    instrument: str
    sign_multiplier: int
    basis: str
    measurement_kind: str = "PRICE_RETURN"
    unit: str = "PERCENT"

    def to_dict(self) -> dict[str, str | int]:
        return {
            "venue": self.venue, "instrument": self.instrument,
            "sign_multiplier": self.sign_multiplier, "basis": self.basis,
            "measurement_kind": self.measurement_kind, "unit": self.unit,
            "bar_interval_seconds": 300,
        }


MACRO_REACTION_AXES = (
    MacroReactionAxis("US2Y", "YAHOO", "ZT=F", -1,
        "ZT=F 2년물 국채선물 가격 %변화 부호반전 — 수익률 방향 프록시(bp 아님)",
        measurement_kind="SIGNED_PRICE_RETURN_PROXY"),
    MacroReactionAxis("DXY", "YAHOO", "DX-Y.NYB", 1, "달러지수 %변화"),
    MacroReactionAxis("NQ", "YAHOO", "NQ=F", 1, "나스닥100 선물 %변화"),
    MacroReactionAxis("BTC", "BINANCE", "BTCUSDT", 1, "Binance USD-M 선물 %변화"),
)

__all__ = ["MACRO_REACTION_AXES", "MacroReactionAxis"]
