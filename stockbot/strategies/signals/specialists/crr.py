"""CRR — Climax-Reversal-Reclaim dip-buy detector for DOWNTREND stocks (bear-market 저점매수).

WHY THIS EXISTS
The three existing dip-buy detectors (oversold.py / volume_dryup detect_qs_pullback / pullback_52w)
all HARD-require ``close > MA200`` (a secular uptrend) as their falling-knife filter — so a stock in
a genuine DOWNTREND is structurally excluded from every dip-buy path (오늘 SWING_PULLBACK_BUY 후보 0).
Research verdict: a naive downtrend oversold buy is net-negative (a falling knife), but the COMBINATION
of capitulation-exhaustion + a VOLUME-EXPANSION RECLAIM CLOSE + a quality filter is conditionally
net-positive — you buy the CONFIRMED local reversal moment, not the fresh low. This detector surfaces
that moment for DOWNTREND stocks; it emits a CONTEXT tag only (no playbook — the entry-authority grant
is a ranker cross-vote gate, mirroring S08, because the quality filter (⑤) needs cross-votes a
per-candidate engine cannot see, and reversion.py:22 forbids reusing SWING_PULLBACK_BUY).

TWO HARD GATES (falling-knife defense — never relaxed):
  ④ VOLUME-EXPANSION RECLAIM CLOSE: the latest COMPLETED bar closes back ABOVE a level it had broken
     below (a recent structural swing-low turned resistance), on RVOL ≥ ``reclaim_rvol_min`` (elevated
     volume). Without this the setup is a knife (a low-volume tick up in a downtrend is noise). If this
     gate fails the detector reports the facts but ``is_crr=False`` (analyzable reject — forward tracker
     learns from it). Computed here from bars alone (per-candidate).
  ⑤ QUALITY FILTER (Piotroski ∧ disclosure-evaluated ∧ ¬disclosure_block ∧ relative strength): NOT in
     this detector — it consumes fundamentals/disclosure ENRICH votes that a per-candidate specialist
     cannot see. It is enforced at the ranker cross-vote gate (candidate_ranker._tag_value_pullback_buy),
     exactly like S08's EVENT_CONTINUATION grant. This detector's tag is a NECESSARY-not-sufficient
     precondition; the ranker AND-s it with the quality cohort.

THREE SOFT GATES (env-knob priors — each cited; combined via ``min_soft_signals``):
  ① CLIMAX→DRY-UP: a capitulation-volume wash-out (RVOL ≥ ``climax_rvol_min``) followed by volume
     drying up (recent RVOL < ``dryup_rvol_max``) — sellers exhausted (Connors/Alvarez capitulation;
     reversal_confirmation.py capitulation prior). Reuses ``compute_reversal_signal``.
  ② CONNORS RSI2 EXTREME + UP-CROSS: RSI(2) was deeply oversold (< ``rsi2_oversold``) on the PRIOR bar
     and has crossed UP on the latest bar — the short-term mean-reversion trigger (Connors & Alvarez
     2009 RSI(2) < 10 buy). Reuses ``compute_connors_rsi`` on the trailing window.
  ③ HIGHER-LOW STRUCTURE: the last two CONFIRMED swing-lows are ascending — the downtrend's selling is
     making higher lows (a base is forming, not a straight-line collapse). Reuses ``detect_swings``.

All thresholds live in :class:`CrrParams` (calibration knobs — theory priors cited per field, adjusted
by shadow cohort measurement, prior-first 원칙 G — never fabricated). honest-None for
insufficient/invalid data. Look-ahead safe: every series is trailing-only; the latest COMPLETED bar is
the reclaim bar. All reused detectors are already causal (windowed validity).
"""
from __future__ import annotations

from collections.abc import Sequence
from dataclasses import dataclass, field

from stockbot.market_data.indicators.daily_indicators import avg_volume
from stockbot.strategies.signals.specialists._util import DailyBarLike, bars_finite_valid
from stockbot.strategies.signals.specialists.connors_rsi import (
    ConnorsRsiParams,
    compute_connors_rsi,
)
from stockbot.strategies.signals.specialists.reversal_confirmation import (
    ReversalSignalParams,
    compute_reversal_signal,
)
from stockbot.strategies.signals.specialists.trend_state import (
    TrendState,
    TrendStateParams,
    compute_trend_state,
)
from stockbot.structure.producers._swings import detect_swings

# CONTEXT vote tag (drift-free single source; ranker gate + firewall pin consume it, 원칙 A).
TAG_CRR_RECLAIM_CONFIRMED = "CRR_RECLAIM_CONFIRMED"


@dataclass(frozen=True)
class CrrParams:
    """CRR thresholds. Defaults are THEORY PRIORS (cited per field), NOT tuned cutoffs — shadow
    cohort measurement adjusts them (prior-first 원칙 G). These frozen fields are the calibration
    knobs (constructor-overridable, homolog of every other detector's *Params)."""

    # ── HARD ④: volume-expansion reclaim close ──────────────────────────────
    reclaim_ref_lookback: int = 20   # window to find the recent swing-low the price broke below
    reclaim_rvol_min: float = 1.5    # reclaim bar volume / 20d avg ≥ this (elevated — else knife).
    #                                  prior = oversold.py capitulation_vrat_min 1.5 (volume-confirm floor).
    avg_vol_window: int = 20         # RVOL denominator baseline (avg_volume default)

    # ── SOFT ①: climax → dry-up ─────────────────────────────────────────────
    climax_rvol_min: float = 2.5     # capitulation wash-out RVOL ≥ this (panic bottom).
    #                                  prior = research "투매 climax RVOL≥2.5" (owner spec soft ①).
    dryup_rvol_max: float = 1.0      # recent (post-climax) RVOL < this = sellers dried up.
    #                                  prior = volume_dryup Minervini VCP final contraction (< avg).
    dryup_lookback: int = 3          # bars over which dry-up is measured (recent completed bars)

    # ── SOFT ②: Connors RSI2 extreme + up-cross ─────────────────────────────
    rsi2_oversold: float = 10.0      # RSI(2) < this on the PRIOR bar = deeply oversold.
    #                                  prior = Connors & Alvarez 2009 RSI(2) < 10 buy trigger.

    # ── SOFT ③: higher-low structure ────────────────────────────────────────
    # (no numeric knob — 2 confirmed ascending swing-lows; detect_swings owns its own params)

    # ── combiner ────────────────────────────────────────────────────────────
    min_soft_signals: int = 2        # ≥ this many of the 3 soft gates must fire (with HARD ④) to
    #                                  confirm. prior = 2/3 majority (conservative — knife defense).

    def __post_init__(self) -> None:
        if self.reclaim_ref_lookback < 2 or self.avg_vol_window < 1 or self.dryup_lookback < 1:
            raise ValueError("reclaim_ref_lookback>=2, avg_vol_window>=1, dryup_lookback>=1")
        if not 0 <= self.min_soft_signals <= 3:
            raise ValueError("min_soft_signals must be in [0, 3]")
        if self.dryup_rvol_max <= 0 or self.climax_rvol_min <= 0 or self.reclaim_rvol_min <= 0:
            raise ValueError("rvol thresholds must be > 0")

    @property
    def min_bars(self) -> int:
        # trend_state needs MA200 (200 bars); connors needs lookback_pr+1 (101). MA200 dominates,
        # plus room for the reclaim/climax windows. Match trend_state's MA200 floor + a small cushion.
        return TrendStateParams().min_bars + self.reclaim_ref_lookback + 1


@dataclass(frozen=True)
class CrrResult:
    is_crr: bool                     # DOWNTREND ∧ HARD④ ∧ (soft_count ≥ min_soft_signals)

    is_downtrend: bool
    # HARD ④ facts
    reclaim_ref: float               # the broken swing-low level being reclaimed (0.0 if none)
    reclaim_confirmed: bool          # closed back above ref on RVOL ≥ min (the hard gate)
    reclaim_rvol: float              # reclaim bar volume / avg
    # SOFT facts (each True = that soft gate fired)
    climax_then_dryup: bool          # ① capitulation RVOL high, then recent RVOL dried up
    rsi2_upcross: bool               # ② RSI(2) was < oversold on prior bar, up-crossed on latest
    higher_low: bool                 # ③ last two confirmed swing-lows ascending
    soft_count: int                  # number of soft gates fired (0..3)

    reasons: list[str] = field(default_factory=list)


def _higher_low(bars: Sequence[DailyBarLike]) -> bool:
    """③ Last two CONFIRMED swing-lows ascending (a base forming, not a straight collapse)."""
    lows = [s.price for s in detect_swings(bars) if s.kind == "L"]
    return len(lows) >= 2 and lows[-1] > lows[-2]


def _climax_then_dryup(bars: Sequence[DailyBarLike], p: CrrParams) -> bool:
    """① capitulation wash-out (RVOL ≥ climax_rvol_min recently) THEN volume dried up (max RVOL over
    the last ``dryup_lookback`` bars < dryup_rvol_max). Both are evaluated on the bars UP TO the
    reclaim bar (``bars[:-1]`` — the reclaim bar itself carries the volume expansion by design, so it
    must not be counted in the dry-up or dilute the capitulation window). Reuses compute_reversal_signal
    for the capitulation fact; dry-up is measured on the pre-reclaim trailing bars vs a PRIOR baseline."""
    pre = bars[:-1]  # exclude the reclaim (latest) bar — it is the volume-expansion bar, not dry-up
    rev = compute_reversal_signal(
        pre,
        ReversalSignalParams(
            avg_vol_window=p.avg_vol_window,
            capitulation_vrat_min=p.climax_rvol_min,
        ),
    )
    if rev is None or not rev.has_capitulation:
        return False
    # dry-up baseline = volume BEFORE the recent dry-up window (exclude it so it is a PRIOR baseline).
    baseline = avg_volume(pre[: -p.dryup_lookback], p.avg_vol_window)
    if baseline is None or baseline <= 0:
        return False
    recent = pre[-p.dryup_lookback :]
    max_recent_rvol = max(b.volume for b in recent) / baseline
    return max_recent_rvol < p.dryup_rvol_max


def _rsi2_upcross(bars: Sequence[DailyBarLike], p: CrrParams) -> bool:
    """② RSI(2) was deeply oversold on the PRIOR completed bar and has crossed UP on the latest bar.
    Reuses compute_connors_rsi (its .rsi field = RSI(rsi_period=2)); compares latest vs prior window."""
    cp = ConnorsRsiParams()
    latest = compute_connors_rsi(bars, cp)
    prior = compute_connors_rsi(bars[:-1], cp)
    if latest is None or prior is None:
        return False
    return prior.rsi < p.rsi2_oversold and latest.rsi > prior.rsi


def _reclaim(bars: Sequence[DailyBarLike], p: CrrParams) -> tuple[float, bool, float]:
    """HARD ④: (reclaim_ref, confirmed, rvol). The reclaim reference = the lowest swing-low over the
    prior ``reclaim_ref_lookback`` window (a level the downtrend had broken below). Confirmed when the
    latest bar closes ABOVE that ref while the PRIOR bar closed below it (a genuine cross back up), on
    RVOL ≥ reclaim_rvol_min. Returns (ref, False, rvol) when no clean reclaim (analyzable reject)."""
    latest, prior = bars[-1], bars[-2]
    # reference = lowest swing-low formed BEFORE the latest bar (exclude the latest reclaim bar so the
    # ref is a PRIOR structural level, not the reclaim bar's own low).
    ref_window = bars[-(p.reclaim_ref_lookback + 1) : -1]
    lows = [s.price for s in detect_swings(ref_window) if s.kind == "L"]
    reclaim_ref = min(lows) if lows else 0.0

    # RVOL denominator = PRIOR trailing avg (exclude the reclaim bar itself so a real volume
    # expansion is measured against a clean prior baseline, not one inflated by the reclaim bar —
    # oversold.py / reversal_confirmation.py exclude the recent bar for the same reason).
    baseline = avg_volume(bars[:-1], p.avg_vol_window)
    rvol = latest.volume / baseline if baseline and baseline > 0 else 0.0
    if reclaim_ref <= 0.0:
        return 0.0, False, rvol
    confirmed = (
        prior.close < reclaim_ref
        and latest.close > reclaim_ref
        and rvol >= p.reclaim_rvol_min
    )
    return reclaim_ref, confirmed, rvol


def detect_crr(bars: Sequence[DailyBarLike], params: CrrParams | None = None) -> CrrResult | None:
    """Detect a CRR (Climax-Reversal-Reclaim) dip-buy setup over COMPLETED daily ``bars`` (oldest
    first). Returns ``None`` for invalid/insufficient data; otherwise a :class:`CrrResult` whose
    ``is_crr`` is the verdict. Only DOWNTREND stocks qualify (the uptrend dip-buy paths already cover
    UPTREND). ``is_crr`` requires the HARD reclaim gate ④ AND ≥ ``min_soft_signals`` soft gates —
    quality gate ⑤ is AND-ed downstream at the ranker (see module docstring)."""
    p = params or CrrParams()
    if len(bars) < p.min_bars or not bars_finite_valid(bars):
        return None

    trend = compute_trend_state(
        bars, TrendStateParams(ma_fast=50, ma_slow=200, min_bars=200)
    )
    if trend is None:
        return None
    is_downtrend = trend.state is TrendState.DOWNTREND

    reclaim_ref, reclaim_confirmed, reclaim_rvol = _reclaim(bars, p)
    climax_then_dryup = _climax_then_dryup(bars, p)
    rsi2_upcross = _rsi2_upcross(bars, p)
    higher_low = _higher_low(bars)
    soft_count = int(climax_then_dryup) + int(rsi2_upcross) + int(higher_low)

    reasons: list[str] = []
    if not is_downtrend:
        # CRR is the DOWNTREND dip-buy path; UPTREND dips are covered by oversold/qs/52w (no overlap).
        reasons.append("not_downtrend")
    if not reclaim_confirmed:
        reasons.append("no_volume_reclaim")  # HARD ④ — the falling-knife defense
    if soft_count < p.min_soft_signals:
        reasons.append("insufficient_soft_signals")

    is_crr = is_downtrend and reclaim_confirmed and soft_count >= p.min_soft_signals

    return CrrResult(
        is_crr=is_crr,
        is_downtrend=is_downtrend,
        reclaim_ref=reclaim_ref,
        reclaim_confirmed=reclaim_confirmed,
        reclaim_rvol=reclaim_rvol,
        climax_then_dryup=climax_then_dryup,
        rsi2_upcross=rsi2_upcross,
        higher_low=higher_low,
        soft_count=soft_count,
        reasons=reasons,
    )


__all__ = [
    "TAG_CRR_RECLAIM_CONFIRMED",
    "CrrParams",
    "CrrResult",
    "detect_crr",
]
