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
operational concern that does NOT belong in engine/shared/quant — only the excursion formulas do).

Paired with a triple_barrier ``BarrierOutcome`` (the exit) and an entry feature snapshot, one
``TradeAttribution`` record is the per-trade row a later ablation/regression layer consumes ("which
feature configuration produced the good entries"). Pure data + pure math — no fetch, no file, no
clock.

Pure: stdlib only (math), no upward imports (engine/shared/ dependency rule). House style: raise on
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
    above engine/shared/quant. ``excursions`` and ``realized_return_pct`` may be None when the path wasn't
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
    RAW per-leg slippage for logging/diagnosis. TWO decomposition modes decide whether they are an
    IS child or logging-only:
      (b) IMPACT-SPLIT (needs calibration: unimpacted mid + Y/kappa): IS = drift + fill-quality +
          temp-impact + perm-impact + missed + commission + STT + surtax. Here raw slippage is
          logging ONLY (summing it too = double-count, since raw = drift + fill-quality + impact).
      (a) IMPACT-UNSPLIT (current — no calibration): drift/fill-quality/temp/perm stay None and the
          RAW slippage total (entry+exit) REPRESENTS that unsplit bundle, so the identity is
          IS = (entry_slippage + exit_slippage) + missed + commission + STT + surtax.
    ``compute_pnl_attribution`` fills mode (a). Invariant: never both raw AND split children non-None
    (that is the double-count trap).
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
    # RAW per-leg slippage. Mode (b): logging only (do NOT sum into IS). Mode (a): the raw total IS
    # the unsplit IS child bundle — see class docstring (Codex MINOR: avoid stale "logging only") ---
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


@dataclass(frozen=True)
class TradeEfficiency:
    """Chande-style trade efficiency + edge-ratio + giveback (per-trade, long basis).

    All derived purely from one ``Excursions`` + entry/exit price (+ optional realized_r). Diagnoses
    entry/exit quality and stop/target tuning — MEASUREMENT ONLY, never an auto-applied weight
    (원칙 G). ``None`` = not computable (zero excursion range / zero denominator / missing R), never a
    fabricated value. Formulas follow Chande "Beyond Technical Analysis" §1.7 conventions; the exact
    book formulas are web-unverified (research §7) — re-confirm at the live-measurement wiring slice.

    Definitions (favorable = mfe, adverse = mae as price moves from entry; range = favorable - adverse):
      entry_efficiency = favorable / range          (1 = entry at the trade low)
      exit_efficiency  = (realized_move - adverse) / range   (1 = exit at the trade high)
      total_efficiency = realized_move / range
      etd_pct          = (favorable - realized_move) / entry * 100   (giveback off the high, % of entry)
      capture_ratio    = realized_move / favorable   (fraction of the MFE actually realized)
      edge_ratio       = mfe_pct / |mae_pct|         (per-trade E-ratio; ATR normalization cancels)
      giveback_r       = mfe_r - realized_r          (R-unit pullback from the peak)
    """

    entry_efficiency: float | None
    exit_efficiency: float | None
    total_efficiency: float | None
    etd_pct: float | None
    capture_ratio: float | None
    edge_ratio: float | None
    giveback_r: float | None

    def to_dict(self) -> dict:
        return {
            "entry_efficiency": self.entry_efficiency,
            "exit_efficiency": self.exit_efficiency,
            "total_efficiency": self.total_efficiency,
            "etd_pct": self.etd_pct,
            "capture_ratio": self.capture_ratio,
            "edge_ratio": self.edge_ratio,
            "giveback_r": self.giveback_r,
        }


def compute_trade_efficiency(
    excursions: Excursions,
    *,
    entry_price: float,
    exit_price: float,
    realized_r: float | None = None,
) -> TradeEfficiency:
    """Per-trade efficiency from one ``Excursions`` + entry/exit price. Pure. Raises on malformed
    numeric input (caller bug); returns None *fields* for genuinely non-computable ratios."""
    if not (_finite(entry_price) and entry_price > 0):
        raise ValueError(f"entry_price must be finite > 0, got {entry_price!r}")
    if not _finite(exit_price):
        raise ValueError(f"exit_price must be finite, got {exit_price!r}")
    # Excursions sign invariants (compute_mfe_mae guarantees mfe>=0, mae<=0; a directly-built or
    # round-tripped Excursions could violate them, or carry inf/nan, and yield bogus/inf/nan
    # efficiency — fail loud, Codex MAJOR). realized_r is a caller input → finite-checked like prices.
    if not (_finite(excursions.mfe_pct) and excursions.mfe_pct >= 0):
        raise ValueError(f"excursions.mfe_pct must be finite >= 0, got {excursions.mfe_pct!r}")
    if not (_finite(excursions.mae_pct) and excursions.mae_pct <= 0):
        raise ValueError(f"excursions.mae_pct must be finite <= 0, got {excursions.mae_pct!r}")
    if excursions.mfe_r is not None and not (_finite(excursions.mfe_r) and excursions.mfe_r >= 0):
        raise ValueError(f"excursions.mfe_r must be finite >= 0 or None, got {excursions.mfe_r!r}")
    if excursions.mae_r is not None and not (_finite(excursions.mae_r) and excursions.mae_r <= 0):
        raise ValueError(f"excursions.mae_r must be finite <= 0 or None, got {excursions.mae_r!r}")
    if realized_r is not None and not _finite(realized_r):
        raise ValueError(f"realized_r must be finite or None, got {realized_r!r}")
    eps = 1e-9
    favorable = excursions.mfe_pct / 100.0 * entry_price   # >= 0
    adverse = excursions.mae_pct / 100.0 * entry_price     # <= 0
    rng = favorable - adverse                              # >= 0
    realized_move = exit_price - entry_price
    if rng > eps:
        entry_eff: float | None = favorable / rng
        exit_eff: float | None = (realized_move - adverse) / rng
        total_eff: float | None = realized_move / rng
    else:
        entry_eff = exit_eff = total_eff = None
    etd_pct = (favorable - realized_move) / entry_price * 100.0
    capture = realized_move / favorable if favorable > eps else None
    edge_ratio = (
        excursions.mfe_pct / abs(excursions.mae_pct) if abs(excursions.mae_pct) > eps else None
    )
    giveback_r = (
        excursions.mfe_r - realized_r
        if excursions.mfe_r is not None and realized_r is not None
        else None
    )
    return TradeEfficiency(
        entry_efficiency=entry_eff,
        exit_efficiency=exit_eff,
        total_efficiency=total_eff,
        etd_pct=etd_pct,
        capture_ratio=capture,
        edge_ratio=edge_ratio,
        giveback_r=giveback_r,
    )


def _opt_cost(v: float | None, name: str) -> float | None:
    if v is None:
        return None
    if not (_finite(v) and v >= 0):
        raise ValueError(f"{name} must be finite >= 0 or None, got {v!r}")
    return float(v)


def compute_pnl_attribution(
    *,
    target_qty: int,
    closed_qty: int,
    entry_avg_fill_price: float,
    exit_avg_fill_price: float,
    entry_arrival_price: float | None = None,
    exit_arrival_price: float | None = None,
    commission_krw: float | None = None,
    securities_transaction_tax_krw: float | None = None,
    agriculture_surtax_krw: float | None = None,
    initial_risk_per_share_krw: float | None = None,
) -> PnlAttribution:
    """6-way implementation-shortfall decomposition (mode a: impact-unsplit). Pure, long basis.

    Fills the measurable children; drift/fill-quality/temp/perm market-impact stay None (need
    calibration — unimpacted mid + Y/kappa, research §2.5). The RAW slippage total then represents
    that unsplit bundle, so the PARENT identity holds EXACTLY (verified algebraically and by test):
        IS = paper_gross - realized_net
           = (entry_slippage + exit_slippage) + missed_opportunity + commission + STT + surtax.

    Arrival prices (a_e/a_x) are optional: when absent, paper_gross / missed_opportunity / that leg's
    slippage / IS are None (not computable — honest, not fabricated). Costs absent => realized_net /
    realized_r / IS None (an incomplete net is not a real net). A real 0 cost is a real 0.

    Raises (house style) on non-finite/negative qty or non-finite/non-positive fill prices.
    """
    if not (isinstance(target_qty, int) and not isinstance(target_qty, bool) and target_qty >= 0):
        raise ValueError(f"target_qty must be a non-negative int, got {target_qty!r}")
    if not (isinstance(closed_qty, int) and not isinstance(closed_qty, bool) and closed_qty >= 0):
        raise ValueError(f"closed_qty must be a non-negative int, got {closed_qty!r}")
    if closed_qty > target_qty:
        raise ValueError(f"closed_qty ({closed_qty}) cannot exceed target_qty ({target_qty})")
    for nm, px in (("entry_avg_fill_price", entry_avg_fill_price), ("exit_avg_fill_price", exit_avg_fill_price)):
        if not (_finite(px) and px > 0):
            raise ValueError(f"{nm} must be finite > 0, got {px!r}")
    for nm, px in (("entry_arrival_price", entry_arrival_price), ("exit_arrival_price", exit_arrival_price)):
        if px is not None and not (_finite(px) and px > 0):
            raise ValueError(f"{nm} must be finite > 0 or None, got {px!r}")
    if initial_risk_per_share_krw is not None and not (_finite(initial_risk_per_share_krw) and initial_risk_per_share_krw > 0):
        raise ValueError(f"initial_risk_per_share_krw must be finite > 0 or None, got {initial_risk_per_share_krw!r}")

    s = 1.0  # long-only
    commission = _opt_cost(commission_krw, "commission_krw")
    stt = _opt_cost(securities_transaction_tax_krw, "securities_transaction_tax_krw")
    surtax = _opt_cost(agriculture_surtax_krw, "agriculture_surtax_krw")

    realized_gross = s * closed_qty * (exit_avg_fill_price - entry_avg_fill_price)
    costs = (commission, stt, surtax)
    realized_net = (
        realized_gross - sum(c for c in costs if c is not None)
        if all(c is not None for c in costs)
        else None
    )

    if entry_arrival_price is not None and exit_arrival_price is not None:
        paper_gross: float | None = s * target_qty * (exit_arrival_price - entry_arrival_price)
        missed: float | None = s * (target_qty - closed_qty) * (exit_arrival_price - entry_arrival_price)
    else:
        paper_gross = None
        missed = None
    entry_slip = (
        s * closed_qty * (entry_avg_fill_price - entry_arrival_price)
        if entry_arrival_price is not None
        else None
    )
    exit_slip = (
        -s * closed_qty * (exit_avg_fill_price - exit_arrival_price)
        if exit_arrival_price is not None
        else None
    )
    impl_shortfall = (
        paper_gross - realized_net if paper_gross is not None and realized_net is not None else None
    )
    realized_r = (
        realized_net / (initial_risk_per_share_krw * closed_qty)
        if realized_net is not None and initial_risk_per_share_krw is not None and closed_qty > 0
        else None
    )

    return PnlAttribution(
        paper_gross_pnl_krw=paper_gross,
        realized_gross_pnl_krw=realized_gross,
        realized_net_pnl_krw=realized_net,
        realized_r_multiple=realized_r,
        implementation_shortfall_krw=impl_shortfall,
        arrival_drift_slippage_krw=None,   # mode (a): unsplit — needs calibration
        fill_quality_residual_krw=None,
        missed_opportunity_cost_krw=missed,
        commission_krw=commission,
        securities_transaction_tax_krw=stt,
        agriculture_surtax_krw=surtax,
        temporary_market_impact_krw=None,
        permanent_market_impact_krw=None,
        entry_slippage_krw=entry_slip,
        exit_slippage_krw=exit_slip,
    )


__all__ = [
    "Excursions",
    "PnlAttribution",
    "TradeAttribution",
    "TradeEfficiency",
    "compute_mfe_mae",
    "compute_pnl_attribution",
    "compute_trade_efficiency",
]
