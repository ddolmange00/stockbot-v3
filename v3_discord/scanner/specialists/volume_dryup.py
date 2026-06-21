"""Volume Dry-Up Pullback detector — daily-structure specialist (V2 volume_dryup_scanner.py).

A shallow pullback on DECLINING volume in an established uptrend — the classic VCP "last
contraction" / Weinstein Stage-2 re-entry setup (Minervini 2013; Weinstein 1988; O'Neil
CANSLIM): after a strong run, price eases back a little while VOLUME DRIES UP (sellers
exhausted), and the stock holds above its 20-day MA. High dry-up + RSI in a healthy band =
breakout-imminent re-entry.

Ported 1:1 from V2's pure ``detect_volume_dryup`` conditions (the V2 fetch + the 0-10 "strength"
composite are NOT ported — strength was an unmeasured magic-number score; V3 emits a vote-only
soft tag and lets the Track2 forward verdict weight it, measure-then-weight V3 ⑤):

  1. 5-day strength:   chg_5d > +10%             (a strong move is in progress)
  2. volume dry-up:    vrat = today_vol / 20d-avg-vol < 0.7   (selling exhausted)
  3. shallow pullback: 3% <= (5d-high - close)/5d-high*100 <= 8%   (a shallow dip, not a breakdown)
  4. healthy RSI:      50 <= RSI(14) <= 65       (not overheated, not weak)
  5. above MA20:       close > 20d MA            (short-term trend intact)

A VCP volatility-contraction FACT (ATR5/ATR60 ratio) is also reported — not a gate (V2 only used
it for the strength bonus), so it can be calibrated downstream.

Discipline identical to the other A-0 detectors (vcp/momentum/oversold):
  * pure, duck-typed over a completed-daily-bar sequence, no I/O.
  * magic-numbers → :class:`VolumeDryupParams` (defaults = V2 values; recalibratable).
  * honest-None for invalid / insufficient data (never a fabricated pattern); an analyzable
    series that simply isn't a dry-up returns ``is_dryup_pullback=False`` with measured facts.
  * NO look-ahead: every window is trailing and INCLUDES today's completed bar as the reference
    point (the signal is evaluated AS OF the latest completed session) — there is no future bar.
    chg_5d / pullback / dry-up are computed from the completed bars only; the caller supplies
    completed bars (today's forming intraday bar excluded).

Reuses the common Wilder RSI/ATR. NOTE (Codex MAJOR — deliberate V2 deviation, NOT a parity bug):
V2's ``_wilder_rsi_14`` is actually a ROLLING-MEAN RSI (``.rolling(14).mean()``), not a true Wilder
RMA. V3 uses the honest common ``wilder_rsi`` (proper Wilder smoothing) — the SAME deliberate choice
already made for ``connors_rsi.py`` (importing V2's rolling-mean artifact would import a bug). The
RSI-band gate (50-65) can therefore flip vs V2 at the margin; that is acceptable — the common Wilder
RSI is the correct indicator and the band is a recalibratable param, not a magic V2-bit-match.
TR-based ATR (not V2's high-low "simple ATR") so KR gap/limit days are not under-counted (vcp.py rationale).
"""
from __future__ import annotations

from collections.abc import Sequence
from dataclasses import dataclass

from engine.shared.indicators.daily_indicators import wilder_atr, wilder_rsi
from v3_discord.scanner.specialists._util import DailyBarLike, bars_finite_valid, sma


@dataclass(frozen=True)
class VolumeDryupParams:
    """Detector thresholds. Defaults = V2 ``volume_dryup_scanner.py`` (Minervini/Weinstein)."""

    min_bars: int = 22             # V2: needs >= 22 bars (20d avg + 5d window)
    chg_5d_min_pct: float = 10.0   # 5-day return must exceed this (strong move in progress)
    vrat_max: float = 0.7          # today_vol / 20d-avg-vol must be below this (dry-up)
    pullback_min_pct: float = 3.0  # shallow-pullback band lower bound (vs 5-day high)
    pullback_max_pct: float = 8.0  # shallow-pullback band upper bound
    rsi_min: float = 50.0          # healthy RSI band lower bound
    rsi_max: float = 65.0          # healthy RSI band upper bound
    rsi_period: int = 14
    vol_window: int = 20           # baseline volume window (20-day average)
    high_window: int = 5           # 5-day high for the pullback measure
    chg_window: int = 5            # 5-day change window
    ma_window: int = 20            # close must be above this MA
    atr_fast: int = 5              # VCP ATR-contraction fast window (fact only)
    atr_slow: int = 60             # VCP ATR-contraction slow window (fact only)

    def __post_init__(self) -> None:
        if self.min_bars < self.vol_window + 2:
            raise ValueError("min_bars must cover the volume window")
        if not (self.vrat_max > 0.0):
            raise ValueError("vrat_max must be > 0")
        if not (0.0 <= self.pullback_min_pct < self.pullback_max_pct):
            raise ValueError("require 0 <= pullback_min_pct < pullback_max_pct")
        if not (0.0 <= self.rsi_min < self.rsi_max <= 100.0):
            raise ValueError("require 0 <= rsi_min < rsi_max <= 100")
        for w in (self.rsi_period, self.vol_window, self.high_window, self.chg_window,
                  self.ma_window, self.atr_fast, self.atr_slow):
            if w < 1:
                raise ValueError("all windows must be >= 1")


@dataclass(frozen=True)
class VolumeDryupResult:
    is_dryup_pullback: bool
    close: float
    high_5d: float
    chg_5d_pct: float
    vrat: float                 # today_vol / 20d-avg-vol (< vrat_max = dry-up)
    pullback_pct: float         # (5d-high - close)/5d-high*100
    rsi: float
    ma20: float
    atr_contraction_ratio: float  # ATR(fast)/ATR(slow); <1 = contracting (fact, not a gate)
    reasons: tuple[str, ...]    # why is_dryup_pullback is False (calibration aid)


def detect_volume_dryup(
    bars: Sequence[DailyBarLike], params: VolumeDryupParams | None = None
) -> VolumeDryupResult | None:
    """Volume dry-up pullback over COMPLETED daily ``bars`` (chronological, oldest first).

    Returns ``None`` for invalid / insufficient data; otherwise a :class:`VolumeDryupResult`
    whose ``is_dryup_pullback`` is the verdict and whose facts feed downstream calibration.
    """
    p = params or VolumeDryupParams()
    if len(bars) < p.min_bars or not bars_finite_valid(bars):
        return None

    closes = [b.close for b in bars]
    highs = [b.high for b in bars]
    vols = [b.volume for b in bars]

    close = closes[-1]

    # 5-day strength: close vs the close 5 bars ago.
    if len(closes) < p.chg_window + 1:
        return None
    c_ago = closes[-(p.chg_window + 1)]
    if c_ago <= 0:
        return None
    chg_5d = (close / c_ago - 1.0) * 100.0

    # volume dry-up: today's volume vs the trailing 20-day average INCLUDING today (V2 used
    # vols.tail(20).mean() = the most recent 20 bars). avg<=0 → not measurable → None.
    vol_window = vols[-p.vol_window:]
    avg_vol = sum(vol_window) / len(vol_window)
    if avg_vol <= 0:
        return None
    today_vol = vols[-1]
    vrat = today_vol / avg_vol

    # shallow pullback vs the trailing 5-day high (INCLUDING today, V2 highs.tail(5).max()).
    high_5d = max(highs[-p.high_window:])
    if high_5d <= 0:
        return None
    pullback_pct = (high_5d - close) / high_5d * 100.0

    # RSI / MA20 (common Wilder RSI; honest-None on insufficient → treat as not-confirmed).
    rsi = wilder_rsi(closes, p.rsi_period)
    ma20 = sma(closes, p.ma_window)
    if rsi is None or ma20 is None:
        return None

    # VCP ATR-contraction FACT (TR-based, like vcp.py): ATR(fast)/ATR(slow). Not a gate.
    atr_fast = wilder_atr(bars, p.atr_fast)
    atr_slow = wilder_atr(bars, p.atr_slow)
    if atr_fast is not None and atr_slow is not None and atr_slow > 0:
        atr_ratio = atr_fast / atr_slow
    else:
        atr_ratio = -1.0  # unmeasurable → sentinel (kept out of any gating)

    reasons: list[str] = []
    if not (chg_5d > p.chg_5d_min_pct):
        reasons.append("not_strong_5d")
    if not (vrat < p.vrat_max):
        reasons.append("no_volume_dryup")
    if not (p.pullback_min_pct <= pullback_pct <= p.pullback_max_pct):
        reasons.append("pullback_out_of_band")
    if not (p.rsi_min <= rsi <= p.rsi_max):
        reasons.append("rsi_out_of_band")
    if not (close > ma20):
        reasons.append("below_ma20")

    return VolumeDryupResult(
        is_dryup_pullback=not reasons,
        close=close,
        high_5d=high_5d,
        chg_5d_pct=chg_5d,
        vrat=vrat,
        pullback_pct=pullback_pct,
        rsi=rsi,
        ma20=ma20,
        atr_contraction_ratio=atr_ratio,
        reasons=tuple(reasons),
    )


__all__ = ["VolumeDryupParams", "VolumeDryupResult", "detect_volume_dryup"]
