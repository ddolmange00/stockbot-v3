"""signals assembler (PHASES.md hazard W3).

The eight activation conditions read a flat ``signals`` map (ActivationContext.signals); a single
PriceSnapshot does not carry the 12 keys they want. This builds that map by merging what is
genuinely available -- a candidate's static key_levels + a live snapshot -- and OMITTING every key
that has no live producer yet. The conditions map an absent (or non-finite) key to NA, "couldn't
check", never a silent pass, so omission is the honest, safe default; fabricating a value would
manufacture a PASS.

Key sourcing (7 of 12 sourced this slice):
  price          <- snapshot.price                 (live)
  vwap           <- snapshot.vwap                   (live ONLY; see note below)
  spread_bps     <- derived from snapshot.bid/ask   (live; needs both sides + positive mid)
  support        <- candidate.key_levels.support    (static, scanner)
  resistance     <- candidate.key_levels.resistance (static, scanner)
  orb_high       <- candidate.key_levels.orb_high   (static, scanner)
  premarket_high <- candidate.key_levels.premarket_high (static, scanner)

OMITTED -- no live producer until a later Phase 5 slice (-> condition returns NA):
  ma20             needs a moving-average computation over a price history feed
  fear_index       needs a market-regime feed (VKOSPI/VIX)
  catalyst_age_sec needs a news/event timestamp feed
  sector_score     needs sector scoring (the sector-rotation filter is an idea-queue item, unbuilt)
  drift_pct        needs a reference price to measure intraday drift from (optional in pre_range_hold)

vwap note: vwap is sourced LIVE only and is NOT backfilled from key_levels.vwap. vwap_control is a
*live* control gate ("price above the live VWAP, not over-extended"); substituting the scanner's
static reference VWAP could PASS the gate when the live VWAP would FAIL. Better NA than a stale
pass. (Flagged for the Risk/Quant reviewer as a deliberate strictness choice.)
"""
from __future__ import annotations

import math

from common.contracts.candidate_schema import CandidateItem
from v3_trader.activation.kospi_regime import KospiRegime
from v3_trader.feed.models import PriceSnapshot


def _finite(value: float | None) -> float | None:
    """Coerce to a finite float, else None (so the caller omits the key -> condition NA)."""
    if value is None:
        return None
    fv = float(value)
    return fv if math.isfinite(fv) else None


def assemble_signals(candidate: CandidateItem, snapshot: PriceSnapshot) -> dict[str, float]:
    """Flat signals map for ActivationContext from a candidate's key_levels + a live snapshot.

    Only finite, genuinely-sourced keys are included; everything else is omitted (NA at the gate).
    """
    signals: dict[str, float] = {}

    price = _finite(snapshot.price)
    if price is not None:
        signals["price"] = price

    vwap = _finite(snapshot.vwap)  # live only -- no static fallback (see module docstring)
    if vwap is not None:
        signals["vwap"] = vwap

    # spread_bps: live bid/ask only. Require both sides and a non-crossed book with a positive mid;
    # a crossed/one-sided book is bad data -> omit rather than emit a negative/garbage spread.
    bid = _finite(snapshot.bid)
    ask = _finite(snapshot.ask)
    if bid is not None and ask is not None and ask >= bid:
        mid = (bid + ask) / 2.0
        if mid > 0:
            signals["spread_bps"] = (ask - bid) / mid * 10_000.0

    kl = candidate.key_levels
    for key, level in (
        ("support", kl.support),
        ("resistance", kl.resistance),
        ("orb_high", kl.orb_high),
        ("premarket_high", kl.premarket_high),
        # 지지 confluence zone(L3): level_respect가 '존중' 하한을 단일선이 아니라 지지 구간 하단
        # (zone_lo)으로 잡게 한다 — watcher 진입(zone_hi)·sizer stop(zone_lo)과 동일 영역=게이트/진입 정합.
        ("support_zone_lo", kl.support_zone_lo),
        ("support_zone_hi", kl.support_zone_hi),
    ):
        lv = _finite(level)
        if lv is not None:
            signals[key] = lv

    return signals


def kospi_regime_signals(regime: KospiRegime | None) -> dict[str, float]:
    """Market-wide KOSPI regime -> the signal keys kospi_trend_ok reads. None -> {} (omit -> NA).

    The KOSPI regime is identical for every candidate this tick, so the loop computes it ONCE per
    tick (KospiRegimeFeed, cached per trading date) and merges this dict into each candidate's
    per-candidate ``assemble_signals`` map. None (KIS error / too-short history / stale bar /
    holiday-thin feed) omits all three keys, so kospi_trend_ok reports NA rather than a fabricated
    pass. Kept separate from assemble_signals because assemble_signals is per-candidate and pure;
    this is a market-wide overlay the loop applies on top.
    """
    if regime is None:
        return {}
    return {
        "kospi_price": regime.price,
        "kospi_ma20": regime.ma20,
        "kospi_return_20d_pct": regime.return_20d_pct,
    }
