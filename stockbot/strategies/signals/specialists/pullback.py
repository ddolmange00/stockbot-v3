"""Pure 52-week-high pullback detector over daily bars (SCAN-8, V2 us_52w_high_pullback).

HIGH-RECALL setup detector: surfaces a Stage-2 uptrend leader that has PULLED BACK a
controlled 5-10% from its 52-week high with RSI recovering into the 50-60 band — the
George-Hwang (2004) "52-week-high momentum" / Minervini SEPA Stage-2 buy-the-dip
archetype. Complements VCP (breakout) with a pullback-entry thesis; distinct from oversold
(which buys deep dips, not shallow retracements near highs).

V2 was US-only; the archetype is market-agnostic, so it is re-cast for KR (matrix A-2-1).
Same contract as the other specialists: pure, duck-typed bars (oldest first), no I/O, all
thresholds in :class:`PullbackParams` (no magic numbers — re-calibrated downstream, §G),
honest-None for invalid/insufficient data, and ``is_pullback_buy=False`` + ``reasons`` for
an analyzable non-pattern. Look-ahead safe: every value is computed AS OF the latest
completed bar (the 52w high / MAs / RSI all end at the latest bar — causal, no future data).

**Deviations from V2 (deliberate)**: (1) RSI uses V3's canonical Wilder-RMA
``wilder_rsi`` rather than V2's SMA-of-gains RSI (one RSI impl across V3 detectors, §D) —
this shifts RSI values, so do not expect V2 parity (re-calibrated by Track2). (2) Price and
market-cap floors are DROPPED — the universe filter enforces those and the detector only
sees bars. family_scores stay EMPTY (adapter): zero ranking weight until measured.
"""
from __future__ import annotations

from collections.abc import Sequence
from dataclasses import dataclass, field

from stockbot.market_data.indicators.daily_indicators import wilder_rsi
from stockbot.strategies.signals.specialists._util import DailyBarLike, bars_finite_valid, sma


@dataclass(frozen=True)
class PullbackParams:
    # 253 = a FULL 52 weeks (252 bars) + the latest bar. Deliberately stricter than V2's 200:
    # a "52-week high pullback" demands a real year of data, not a ~40-week high mislabelled as
    # 52w. Also comfortably covers MA200. (Re-calibrated downstream like every threshold.)
    min_bars: int = 253
    high_lookback: int = 252        # 52-week high window (bars, includes latest)
    # close / 52w-high in [lo, hi] = a pullback near the high. Widened 0.90-0.95 -> 0.88-0.97 to
    # supply more SWING_PULLBACK_BUY candidates (emit-band was too narrow, 6/433). Prior is a
    # George-Hwang 52주고 연속 팩터 파생 값이며 미검증 — shadow cohort 조정 대상.
    pullback_lo: float = 0.88
    pullback_hi: float = 0.97
    rsi_period: int = 14
    rsi_lo: float = 50.0
    rsi_hi: float = 60.0
    ma_fast: int = 50
    ma_slow: int = 200


@dataclass(frozen=True)
class PullbackResult:
    is_pullback_buy: bool

    high_52w: float
    ratio: float                    # close / 52w-high
    rsi: float
    ma_fast_value: float
    ma_slow_value: float
    in_stage2: bool                 # close > MA50 and close > MA200 and MA50 > MA200

    reasons: list[str] = field(default_factory=list)


def detect_52w_high_pullback(
    bars: Sequence[DailyBarLike], params: PullbackParams | None = None
) -> PullbackResult | None:
    """Detect a 52w-high pullback-buy setup over COMPLETED daily ``bars`` (oldest first)."""
    p = params or PullbackParams()
    if len(bars) < p.min_bars or not bars_finite_valid(bars):
        return None

    closes = [b.close for b in bars]
    highs = [b.high for b in bars]
    high_52w = max(highs[-p.high_lookback :])  # causal: includes the latest bar
    rsi = wilder_rsi(closes, p.rsi_period)
    ma_fast = sma(closes, p.ma_fast)
    ma_slow = sma(closes, p.ma_slow)
    if rsi is None or ma_fast is None or ma_slow is None or high_52w <= 0:
        return None

    close = closes[-1]
    ratio = close / high_52w
    in_stage2 = close > ma_fast and close > ma_slow and ma_fast > ma_slow

    reasons: list[str] = []
    if ratio < p.pullback_lo or ratio > p.pullback_hi:
        reasons.append("not_in_pullback_zone")
    if rsi < p.rsi_lo or rsi > p.rsi_hi:
        reasons.append("rsi_out_of_band")
    if not in_stage2:
        reasons.append("not_stage2_uptrend")
    is_pb = not reasons

    return PullbackResult(
        is_pullback_buy=is_pb,
        high_52w=high_52w,
        ratio=ratio,
        rsi=rsi,
        ma_fast_value=ma_fast,
        ma_slow_value=ma_slow,
        in_stage2=in_stage2,
        reasons=reasons,
    )
