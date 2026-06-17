"""DashboardState producer -- the Phase 4<->5 seam (loop writes, dashboard reads).

Pure mapping from the loop's live state to the read-only ``dashboard_state.v1`` contract.
Every function here is total and side-effect free; the orchestrator owns the tracking
state and the atomic write. Keeping the mapping pure lets it be unit-tested without
constructing a running loop.

R-derived metrics are computed from the position's own per_share_risk (the R unit fixed
at entry from the actual fill -- W1), so a row's r_now/mfe_r/mae_r are honest multiples of
the risk the position was actually born with. A metric with no source (e.g. no live price
yet) maps to None rather than 0.0, so the dashboard renders "—" instead of a fabricated R.
"""
from __future__ import annotations

import math
from dataclasses import dataclass

from common.contracts.candidate_lifecycle import candidate_state_from_entry_action
from common.contracts.dashboard_state import (
    DASHBOARD_STATE_SCHEMA,
    DashboardState,
    PositionView,
    SystemStatus,
    WatchlistView,
)
from v3_trader.position.models import Position, PositionState

# Lifecycle states in which TP1 has already been taken (stop at >= breakeven).
_TP1_DONE_STATES = frozenset({PositionState.TP1_LOCKED, PositionState.RUNNER})

_DATA_QUALITY_MAP = {
    "OK": "ok",
    "WARN": "ok",        # WARN is not a refuse-entry state; show as ok for the operator
    "STALE": "stale",
    "CORRUPT": "corrupt",
}


@dataclass(frozen=True)
class WatchRow:
    """The loop's captured view of one evaluated (non-held) candidate this tick."""

    symbol: str
    state: str                          # activation state value
    score: float                        # candidate.context_score
    decision: str                       # EntryAction value
    missing_confirmations: tuple[str, ...]
    hard_blocks: tuple[str, ...]
    sl: float | None
    spread_pct: float | None


def _r_multiple(price: float | None, entry: float, per_share_risk: float) -> float | None:
    """(price - entry) / R, or None when price is absent or R is non-positive."""
    if price is None or not math.isfinite(price):
        return None
    if per_share_risk <= 0 or not math.isfinite(per_share_risk):
        return None
    return (price - entry) / per_share_risk


def map_data_quality(status: str) -> str:
    return _DATA_QUALITY_MAP.get(status, "unknown")


def build_system_status(
    *,
    kill_switch_active: bool,
    kill_switch_reason: str | None,
    data_quality_raw: str,
    daily_pnl_krw: float,
    generated_at: str,
) -> SystemStatus:
    return SystemStatus(
        loop_running=True,
        kill_switch_active=kill_switch_active,
        kill_switch_reason=kill_switch_reason,
        data_quality=map_data_quality(data_quality_raw),
        broker_connection="connected",  # paper broker is always reachable (in-process)
        daily_pnl_krw=daily_pnl_krw,
        updated_at_utc=generated_at,
    )


def build_position_view(
    position: Position,
    *,
    current_price: float | None,
    low_water: float | None,
    next_action: str,
) -> PositionView:
    entry = position.entry_price
    r = position.per_share_risk
    return PositionView(
        trade_id=position.run_id,
        symbol=position.symbol,
        entry_price=entry,
        current_price=current_price,
        r_now=_r_multiple(current_price, entry, r),
        mfe_r=_r_multiple(position.high_water_price, entry, r),
        mae_r=_r_multiple(low_water, entry, r),
        active_sl=position.current_stop,
        tp1_done=position.state in _TP1_DONE_STATES,
        position_state=position.state.value,
        next_action=next_action,
    )


def build_watchlist_view(row: WatchRow) -> WatchlistView:
    return WatchlistView(
        symbol=row.symbol,
        state=row.state,
        score=row.score,
        decision=row.decision,
        missing_confirmations=tuple(row.missing_confirmations),
        hard_blocks=tuple(row.hard_blocks),
        sl=row.sl,
        tp1=None,   # TP1 target not computed in this slice (no live R:R target producer)
        rr=None,
        spread_pct=row.spread_pct,
        data_age_sec=None,  # no per-snapshot age tracked yet
        candidate_state=candidate_state_from_entry_action(row.decision).value,
    )


def build_dashboard_state(
    *,
    system: SystemStatus,
    positions: tuple[PositionView, ...],
    watchlist: tuple[WatchlistView, ...],
    generated_at: str,
) -> DashboardState:
    return DashboardState(
        schema_version=DASHBOARD_STATE_SCHEMA,
        generated_at_utc=generated_at,
        system=system,
        positions=positions,
        watchlist=watchlist,
    )
