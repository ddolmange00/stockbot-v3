"""Per-trade MFE/MAE excursions + entry feature snapshot (pure attribution primitive).

Why V3 needs this (the trade-attribution migration gate): a backtest/forward path tells you the
EXIT outcome (triple_barrier first-touch) but not HOW the trade traveled to get there. The Maximum
Favorable / Adverse Excursion (Sweeney 1996) are the two path statistics that diagnose entry and
stop quality:

  - **MFE** (max favorable excursion) = the best unrealized gain reached during the hold = how much
    a tighter target would have captured. A high-MFE / low-final trade = target left on the table.
  - **MAE** (max adverse excursion) = the worst unrealized drawdown during the hold = how close the
    trade came to the stop. A persistently large |MAE| on winners = the stop is wider than it needs
    to be (or the entry is early).

Both are reported as a signed % of entry AND, when a stop is supplied, R-NORMALIZED (excursion /
initial risk |entry - stop|) — the same R-unit basis V2's ``pop_mfe_mae_full`` used, so an MAE of
-1.0R means "came all the way to the stop". This is the PURE math extracted from V2's stateful
``utils/trade_attribution.py`` MFE/MAE tracker (the JSONL logging / threading / env-flag I/O is an
operational concern that does NOT belong in common/quant — only the excursion formulas do).

Paired with a triple_barrier ``BarrierOutcome`` (the exit) and an entry feature snapshot, one
``TradeAttribution`` record is the per-trade row a later ablation/regression layer consumes ("which
feature configuration produced the good entries"). Pure data + pure math — no fetch, no file, no
clock.

Pure: stdlib only (math), no upward imports (common/ dependency rule). House style: raise on
malformed input (non-finite, length mismatch, non-positive entry), honest semantics on empty path.
"""
from __future__ import annotations

import math
from collections.abc import Mapping, Sequence
from dataclasses import dataclass, field


def _finite(x: float) -> bool:
    return isinstance(x, (int, float)) and not isinstance(x, bool) and math.isfinite(x)


@dataclass(frozen=True)
class Excursions:
    """Path excursion statistics for one trade (long basis), measured over the forward bars.

    All percents are signed (entry-relative): ``mfe_pct`` >= 0, ``mae_pct`` <= 0 by construction
    (the path always includes at least the running extreme since entry). The R-normalized fields are
    None when no usable stop was supplied (|entry - stop| ~ 0 or stop omitted) — never fabricated.
    """

    mfe_pct: float          # best favorable excursion, % of entry (>= 0; entry is the floor)
    mae_pct: float          # worst adverse excursion, % of entry (<= 0; entry is the ceiling)
    mfe_r: float | None     # mfe / |entry - stop| (R units, >= 0); None if no usable stop
    mae_r: float | None     # mae / |entry - stop| (R units, <= 0); None if no usable stop
    mfe_bar: int            # 0-based bar index of the MFE high; -1 if price never rose above entry
    mae_bar: int            # 0-based bar index of the MAE low;  -1 if price never fell below entry

    def to_dict(self) -> dict:
        return {
            "mfe_pct": self.mfe_pct,
            "mae_pct": self.mae_pct,
            "mfe_r": self.mfe_r,
            "mae_r": self.mae_r,
            "mfe_bar": self.mfe_bar,
            "mae_bar": self.mae_bar,
        }


def compute_mfe_mae(
    entry_price: float,
    highs: Sequence[float],
    lows: Sequence[float],
    *,
    stop_price: float | None = None,
    mae_r_floor: float | None = -2.0,
    mfe_r_cap: float | None = 10.0,
) -> Excursions | None:
    """Per-trade MFE/MAE from the forward bar path (long basis). Pure — no fetch.

    ``highs``/``lows`` are the entry-FORWARD bars (time order, equal length). ENTRY is the baseline
    (V2 parity): the favorable excursion = max(0, highest_high - entry) so MFE >= 0, the adverse
    excursion = min(0, lowest_low - entry) so MAE <= 0. A trade that only fell has MFE = 0 (NOT a
    negative "favorable" excursion); one that only rose has MAE = 0. When the path never beats entry
    on a side, that bar index is -1. Returns None for an empty path (no forward bars — honest, not a
    fabricated 0).

    R-normalization (V2 parity): if ``stop_price`` is given and ``|entry - stop|`` is non-trivial,
    ``mfe_r``/``mae_r`` = excursion / that initial risk. ``mae_r_floor`` / ``mfe_r_cap`` clamp
    outliers (|mae_r| past 2.0 = price blew through 2x the stop distance = data-quality suspect;
    mirror of V2's +/-cap). Pass None for either to disable that clamp.

    Raises (house style — malformed input is a caller bug, fail loud):
      - entry_price not finite > 0;
      - highs/lows unequal length;
      - any high/low non-finite;
      - stop_price supplied but non-finite.
    """
    if not (_finite(entry_price) and entry_price > 0):
        raise ValueError(f"entry_price must be finite > 0, got {entry_price!r}")
    hs = list(highs)
    ls = list(lows)
    if len(hs) != len(ls):
        raise ValueError(f"highs/lows must be equal length, got {len(hs)} and {len(ls)}")
    for name, vals in (("highs", hs), ("lows", ls)):
        for v in vals:
            if not _finite(v):
                raise ValueError(f"{name} must be finite numbers, got {v!r}")
    if stop_price is not None and not _finite(stop_price):
        raise ValueError(f"stop_price must be finite, got {stop_price!r}")
    if not hs:
        return None

    # ENTRY is the baseline (V2 parity, init_tracker seeds max_price=min_price=avg_cost): a
    # FAVORABLE excursion can never be worse than "no move" (MFE >= 0) and an ADVERSE excursion can
    # never be better than "no move" (MAE <= 0). So the favorable extreme = max(entry, highest high)
    # and the adverse extreme = min(entry, lowest low). If the path never beats entry on that side,
    # the excursion is 0 and the bar index is -1 (sentinel: extreme stayed at entry — Sweeney 1996).
    hi_bar = max(range(len(hs)), key=lambda i: hs[i])   # first occurrence of the highest high
    lo_bar = min(range(len(ls)), key=lambda i: ls[i])   # first occurrence of the lowest low
    highest_high = hs[hi_bar]
    lowest_low = ls[lo_bar]

    favorable = max(0.0, highest_high - entry_price)    # >= 0
    adverse = min(0.0, lowest_low - entry_price)        # <= 0
    mfe_bar = hi_bar if highest_high > entry_price else -1
    mae_bar = lo_bar if lowest_low < entry_price else -1

    mfe_pct = favorable / entry_price * 100.0
    mae_pct = adverse / entry_price * 100.0

    mfe_r: float | None = None
    mae_r: float | None = None
    if stop_price is not None:
        denom = abs(entry_price - stop_price)
        if denom > 1e-9:
            mfe_r = favorable / denom
            mae_r = adverse / denom
            if mae_r_floor is not None and mae_r < mae_r_floor:
                mae_r = mae_r_floor
            if mfe_r_cap is not None and mfe_r > mfe_r_cap:
                mfe_r = mfe_r_cap

    return Excursions(
        mfe_pct=mfe_pct,
        mae_pct=mae_pct,
        mfe_r=mfe_r,
        mae_r=mae_r,
        mfe_bar=mfe_bar,
        mae_bar=mae_bar,
    )


@dataclass(frozen=True)
class TradeAttribution:
    """One per-trade attribution row: entry context + path excursions + realized outcome.

    ``features`` is the entry-time feature snapshot (an immutable mapping the caller fills with
    whatever it wants to attribute against — score, rvol_ratio, sector, regime, tag set, …). The
    record is a pure container; the ablation/regression layer that groups rows by feature lives
    above common/quant. ``excursions`` and ``realized_return_pct`` may be None when the path wasn't
    evaluable (no forward bars) / the trade is still open.
    """

    symbol: str
    entry_date: str
    entry_price: float
    excursions: Excursions | None = None
    realized_return_pct: float | None = None
    features: Mapping[str, object] = field(default_factory=dict)

    def to_dict(self) -> dict:
        return {
            "symbol": self.symbol,
            "entry_date": self.entry_date,
            "entry_price": self.entry_price,
            "excursions": self.excursions.to_dict() if self.excursions is not None else None,
            "realized_return_pct": self.realized_return_pct,
            "features": dict(self.features),
        }


@dataclass(frozen=True)
class PnlAttribution:
    """6(8)-way implementation-shortfall decomposition of one closed trade (KRW, long basis).

    A PURE container — the decomposition math lives in ``compute_pnl_attribution`` (slice 3). Every
    field is ``None`` by default = "not computable" (honest, never a fabricated 0; a real 0 is a real
    0). The PARENT identity (Perold 1988) is ``implementation_shortfall = paper_gross - realized_net``;
    it must equal the SUM of the children (drift + fill-quality + missed-opportunity + commission +
    STT + surtax + temp-impact + perm-impact). ``entry_slippage_krw`` / ``exit_slippage_krw`` are the
    RAW per-leg slippage for logging/diagnosis ONLY — they are NOT summed into IS (that would double
    count: raw = drift + fill-quality-residual + impact, and those three are the summed children).
    """

    paper_gross_pnl_krw: float | None = None          # s*Q*(a_x - a_e), no cost/slippage ideal
    realized_gross_pnl_krw: float | None = None       # s*q*(f_x - f_e), real fills, pre-cost
    realized_net_pnl_krw: float | None = None         # gross - commission - stt - surtax
    realized_r_multiple: float | None = None          # net / (R*qty), Van Tharp expectancy input
    implementation_shortfall_krw: float | None = None  # PARENT = paper_gross - realized_net
    # IS children (summed) ---------------------------------------------------------------------
    arrival_drift_slippage_krw: float | None = None   # 1a: market drifted entry->fill
    fill_quality_residual_krw: float | None = None    # 1b: residual after drift+impact (Perold)
    missed_opportunity_cost_krw: float | None = None   # 3: s*(Q-q)*(a_x-a_e), can be negative
    commission_krw: float | None = None               # 4: both legs
    securities_transaction_tax_krw: float | None = None  # 5a: sell-side STT
    agriculture_surtax_krw: float | None = None       # 5b: sell-side 농특세 (None until split)
    temporary_market_impact_krw: float | None = None  # 6a: recovers post-trade
    permanent_market_impact_krw: float | None = None  # 6b: does not recover
    # RAW per-leg slippage (logging only — NOT summed into IS) -----------------------------------
    entry_slippage_krw: float | None = None           # s*q*(f_e - a_e)
    exit_slippage_krw: float | None = None            # -s*q*(f_x - a_x)

    def to_dict(self) -> dict:
        return {
            "paper_gross_pnl_krw": self.paper_gross_pnl_krw,
            "realized_gross_pnl_krw": self.realized_gross_pnl_krw,
            "realized_net_pnl_krw": self.realized_net_pnl_krw,
            "realized_r_multiple": self.realized_r_multiple,
            "implementation_shortfall_krw": self.implementation_shortfall_krw,
            "arrival_drift_slippage_krw": self.arrival_drift_slippage_krw,
            "fill_quality_residual_krw": self.fill_quality_residual_krw,
            "missed_opportunity_cost_krw": self.missed_opportunity_cost_krw,
            "commission_krw": self.commission_krw,
            "securities_transaction_tax_krw": self.securities_transaction_tax_krw,
            "agriculture_surtax_krw": self.agriculture_surtax_krw,
            "temporary_market_impact_krw": self.temporary_market_impact_krw,
            "permanent_market_impact_krw": self.permanent_market_impact_krw,
            "entry_slippage_krw": self.entry_slippage_krw,
            "exit_slippage_krw": self.exit_slippage_krw,
        }


__all__ = ["Excursions", "PnlAttribution", "TradeAttribution", "compute_mfe_mae"]
