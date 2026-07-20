"""dashboard_state.v1 -- the read-only snapshot contract behind the Phase 4 dashboard.

The dashboard is a pure CONSUMER. It never computes trading state; it renders whatever
the Phase 5 live loop has written. The loop assembles a DashboardState at the end of each
tick and atomically writes it to shared/state/dashboard.json (write_json). The dashboard
reads that one file plus the append-only JSONL event logs (orders / events) -- no DB.

This contract is the seam between producer (loop, Phase 5) and consumer (dashboard, now):
defining it now PINS what state the loop must persist, instead of the dashboard guessing.
Until the loop runs, the file is absent and the reader serves DashboardState.empty()
(loop_running=False), so the dashboard renders an honest "loop not running" rather than
fabricated data.

NOTE: this lives in engine/shared/contracts so the dashboard depends only on common (architecture
dependency rule). State carries no secrets -- it is display data only. position_state /
next_action / decision / watch state are stored as plain strings (the loop's enum .value),
because the dashboard only displays them and must not re-import v3_trader enums.
"""
from __future__ import annotations

import math
from dataclasses import dataclass, field
from typing import Any

DASHBOARD_STATE_SCHEMA = "dashboard_state.v1"


class DashboardStateError(ValueError):
    pass


def _finite_or_none(value: Any) -> float | None:
    """Coerce to a finite float or None. Used for optional numeric display fields so a
    stray NaN/inf from an upstream computation never reaches the template as 'NaN'."""
    if value is None:
        return None
    fv = float(value)
    return fv if math.isfinite(fv) else None


def _int_or_none(value: Any) -> int | None:
    """Coerce to an int or None. Used for optional integer display fields (e.g. capture_volume)."""
    if value is None:
        return None
    try:
        return int(value)
    except (TypeError, ValueError):
        return None


def _str_tuple(value: Any) -> tuple[str, ...]:
    if value is None:
        return ()
    if isinstance(value, str):  # a bare string is a single code, not characters to explode
        return (value,)
    return tuple(str(v) for v in value)


@dataclass(frozen=True)
class SystemStatus:
    """The status bar. loop_running distinguishes 'all-green' from 'no producer yet'."""

    loop_running: bool
    kill_switch_active: bool
    kill_switch_reason: str | None
    data_quality: str        # "ok" / "stale" / "corrupt" / "unknown"
    broker_connection: str    # "connected" / "disconnected" / "unknown"
    daily_pnl_krw: float
    updated_at_utc: str | None
    # P2-7: rolling KIS call count (last 60s) of the process that WROTE this state — rate-limit
    # observability. Defaulted so existing writers (paper orchestrator) and offline() stay valid.
    kis_calls_per_min: int = 0
    # R7-D3: safety-governor state — surfaced for the operator on the dashboard / /health. These are
    # OPTIONAL and default None ("없는 값은 None honest"): a producer sets a field ONLY when the loop it
    # runs already computes that value (no re-derivation here). The observe/shadow producer has no
    # position-level MTM at the projection layer, so it leaves them None (honest blank, never a
    # fabricated 0); a governor-aware writer supplies real values. Older dashboard.json without the keys
    # parses to None (backward compatible).
    #   - gross_exposure_pct     : 총 노출 / equity x100 (RiskEngine gross cap 대비)
    #   - portfolio_heat_pct     : 미실현 open-risk 합 / equity x100 (R2-b heat cap 대비)
    #   - cumulative_drawdown_pct: 누적 낙폭 % (peak equity 대비)
    #   - auto_kill_armed        : breach 시 자동 킬스위치 트립 무장 여부(AUTO_KILL_ON_BREACH)
    gross_exposure_pct: float | None = None
    portfolio_heat_pct: float | None = None
    cumulative_drawdown_pct: float | None = None
    auto_kill_armed: bool | None = None

    def to_dict(self) -> dict[str, Any]:
        return {
            "loop_running": self.loop_running,
            "kill_switch_active": self.kill_switch_active,
            "kill_switch_reason": self.kill_switch_reason,
            "data_quality": self.data_quality,
            "broker_connection": self.broker_connection,
            "daily_pnl_krw": self.daily_pnl_krw,
            "updated_at_utc": self.updated_at_utc,
            "kis_calls_per_min": self.kis_calls_per_min,
            "gross_exposure_pct": self.gross_exposure_pct,
            "portfolio_heat_pct": self.portfolio_heat_pct,
            "cumulative_drawdown_pct": self.cumulative_drawdown_pct,
            "auto_kill_armed": self.auto_kill_armed,
        }

    @classmethod
    def from_dict(cls, d: dict[str, Any]) -> SystemStatus:
        _ak = d.get("auto_kill_armed")
        return cls(
            loop_running=bool(d.get("loop_running", False)),
            kill_switch_active=bool(d.get("kill_switch_active", False)),
            kill_switch_reason=d.get("kill_switch_reason"),
            data_quality=str(d.get("data_quality", "unknown")),
            broker_connection=str(d.get("broker_connection", "unknown")),
            daily_pnl_krw=_finite_or_none(d.get("daily_pnl_krw", 0.0)) or 0.0,
            updated_at_utc=d.get("updated_at_utc"),
            kis_calls_per_min=int(d.get("kis_calls_per_min", 0) or 0),
            gross_exposure_pct=_finite_or_none(d.get("gross_exposure_pct")),
            portfolio_heat_pct=_finite_or_none(d.get("portfolio_heat_pct")),
            cumulative_drawdown_pct=_finite_or_none(d.get("cumulative_drawdown_pct")),
            auto_kill_armed=(bool(_ak) if _ak is not None else None),
        )

    @classmethod
    def offline(cls) -> SystemStatus:
        """The status when no producer has written state yet."""
        return cls(
            loop_running=False, kill_switch_active=False, kill_switch_reason=None,
            data_quality="unknown", broker_connection="unknown",
            daily_pnl_krw=0.0, updated_at_utc=None,
        )


@dataclass(frozen=True)
class PositionView:
    """One open position row. R-derived metrics are precomputed by the loop."""

    trade_id: str
    symbol: str
    entry_price: float
    current_price: float | None
    r_now: float | None
    mfe_r: float | None
    mae_r: float | None
    active_sl: float | None
    tp1_done: bool
    position_state: str
    next_action: str
    # D4: 전략 정체성(strategy_id·primary playbook) 노출 — 정책축(strategy_id)을 대시보드에서 보이게 한다.
    # Optional(default None) so older state files / paper paths stay valid(부재=honest blank).
    strategy_id: str | None = None
    playbook: str | None = None

    def to_dict(self) -> dict[str, Any]:
        return {
            "trade_id": self.trade_id,
            "symbol": self.symbol,
            "entry_price": self.entry_price,
            "current_price": self.current_price,
            "r_now": self.r_now,
            "mfe_r": self.mfe_r,
            "mae_r": self.mae_r,
            "active_sl": self.active_sl,
            "tp1_done": self.tp1_done,
            "position_state": self.position_state,
            "next_action": self.next_action,
            "strategy_id": self.strategy_id,
            "playbook": self.playbook,
        }

    @classmethod
    def from_dict(cls, d: dict[str, Any]) -> PositionView:
        return cls(
            trade_id=str(d.get("trade_id", "")),
            symbol=str(d.get("symbol", "")),
            entry_price=_finite_or_none(d.get("entry_price")) or 0.0,
            current_price=_finite_or_none(d.get("current_price")),
            r_now=_finite_or_none(d.get("r_now")),
            mfe_r=_finite_or_none(d.get("mfe_r")),
            mae_r=_finite_or_none(d.get("mae_r")),
            active_sl=_finite_or_none(d.get("active_sl")),
            tp1_done=bool(d.get("tp1_done", False)),
            position_state=str(d.get("position_state", "")),
            next_action=str(d.get("next_action", "")),
            strategy_id=(str(d["strategy_id"]) if d.get("strategy_id") is not None else None),
            playbook=(str(d["playbook"]) if d.get("playbook") is not None else None),
        )


@dataclass(frozen=True)
class WatchlistView:
    """One watchlist row. Static candidate facts (score, levels) plus live gating state."""

    symbol: str
    state: str
    score: float
    decision: str
    missing_confirmations: tuple[str, ...]
    hard_blocks: tuple[str, ...]
    sl: float | None
    tp1: float | None
    rr: float | None
    spread_pct: float | None
    data_age_sec: float | None
    # DASH-2: live observation context — the live price, the candidate's support level (예상 지지라인),
    # and the pullback target the watcher would enter at (목표진입가, when a PULLBACK_LIMIT trigger is
    # set; None for a breakout/immediate trigger). Optional (default None) so the paper orchestrator
    # and older state files stay valid — an absent field renders as an honest blank, never fabricated.
    current_price: float | None = None
    support: float | None = None
    target_price: float | None = None
    # DASH-2b: the price/volume captured when the scanner flagged the candidate (포착시점). Lets the
    # panel show "flagged at X, now at Y". Optional (default None) — honest blank when the candidate
    # file predates the field or the producer couldn't stamp it.
    capture_price: float | None = None
    capture_volume: int | None = None
    # AC-5: adaptive-observation tier (hot/warm/cold) — how close this candidate is to its entry zone
    # and therefore how often observe is polling it. Optional (default None) so uniform/paper paths and
    # older state files stay valid; rendered as an honest blank when absent (never fabricated).
    tier: str | None = None
    # Engine-perspective lenses: '엔진 → 주시포인트' strings derived from the candidate's engine_votes
    # (engine/activation/watch/engine_lens.py) — which engine flagged it and what to watch carefully (positive
    # setups first, ⚠️ risk cautions last). Trade-inert (display/measurement only, never gates entry).
    # Optional (default ()) so paper/uniform paths and older state files stay valid (honest blank).
    watch_lens: tuple[str, ...] = ()
    # D4: 후보의 정체성(strategy_id·primary playbook) — 정책축 노출. select_primary_playbook +
    # resolve_strategy 로 생산자가 스탬프(부재/미등록=None honest). Optional(default None)로 하위호환.
    strategy_id: str | None = None
    playbook: str | None = None
    entry_meta: dict[str, object] | None = None
    intent_demoted_by: str | None = None

    def to_dict(self) -> dict[str, Any]:
        return {
            "symbol": self.symbol,
            "state": self.state,
            "score": self.score,
            "decision": self.decision,
            "missing_confirmations": list(self.missing_confirmations),
            "hard_blocks": list(self.hard_blocks),
            "sl": self.sl,
            "tp1": self.tp1,
            "rr": self.rr,
            "spread_pct": self.spread_pct,
            "data_age_sec": self.data_age_sec,
            "current_price": self.current_price,
            "support": self.support,
            "target_price": self.target_price,
            "capture_price": self.capture_price,
            "capture_volume": self.capture_volume,
            "tier": self.tier,
            "watch_lens": list(self.watch_lens),
            "strategy_id": self.strategy_id,
            "playbook": self.playbook,
            "entry_meta": self.entry_meta,
            "intent_demoted_by": self.intent_demoted_by,
        }

    @classmethod
    def from_dict(cls, d: dict[str, Any]) -> WatchlistView:
        return cls(
            symbol=str(d.get("symbol", "")),
            state=str(d.get("state", "")),
            score=_finite_or_none(d.get("score")) or 0.0,
            decision=str(d.get("decision", "")),
            missing_confirmations=_str_tuple(d.get("missing_confirmations")),
            hard_blocks=_str_tuple(d.get("hard_blocks")),
            sl=_finite_or_none(d.get("sl")),
            tp1=_finite_or_none(d.get("tp1")),
            rr=_finite_or_none(d.get("rr")),
            spread_pct=_finite_or_none(d.get("spread_pct")),
            data_age_sec=_finite_or_none(d.get("data_age_sec")),
            current_price=_finite_or_none(d.get("current_price")),
            support=_finite_or_none(d.get("support")),
            target_price=_finite_or_none(d.get("target_price")),
            capture_price=_finite_or_none(d.get("capture_price")),
            capture_volume=_int_or_none(d.get("capture_volume")),
            tier=(str(d.get("tier")) if d.get("tier") is not None else None),
            watch_lens=_str_tuple(d.get("watch_lens")),
            strategy_id=(str(d["strategy_id"]) if d.get("strategy_id") is not None else None),
            playbook=(str(d["playbook"]) if d.get("playbook") is not None else None),
            entry_meta=(dict(d["entry_meta"]) if isinstance(d.get("entry_meta"), dict) else None),
            intent_demoted_by=(
                str(d["intent_demoted_by"])
                if d.get("intent_demoted_by") is not None else None
            ),
        )


@dataclass(frozen=True)
class DashboardState:
    schema_version: str
    generated_at_utc: str | None
    system: SystemStatus
    positions: tuple[PositionView, ...] = ()
    watchlist: tuple[WatchlistView, ...] = field(default_factory=tuple)
    # A human note explaining WHY the watchlist is empty (장중 아님 / 장중인데 0건 / …), so an empty
    # panel reads as "정상 대기" vs "고장" instead of a blank. None when the watchlist has rows or the
    # producer didn't set it (older state files). Display-only — never a trade input.
    watchlist_note: str | None = None

    def __post_init__(self) -> None:
        if self.schema_version != DASHBOARD_STATE_SCHEMA:
            raise DashboardStateError(
                f"schema_version must be {DASHBOARD_STATE_SCHEMA!r}, got {self.schema_version!r}"
            )

    def to_dict(self) -> dict[str, Any]:
        return {
            "schema_version": self.schema_version,
            "generated_at_utc": self.generated_at_utc,
            "system": self.system.to_dict(),
            "positions": [p.to_dict() for p in self.positions],
            "watchlist": [w.to_dict() for w in self.watchlist],
            "watchlist_note": self.watchlist_note,
        }

    @classmethod
    def parse(cls, d: dict[str, Any]) -> DashboardState:
        """Build from a raw dict (read off disk). Raises DashboardStateError on a wrong/
        missing schema_version; tolerates missing optional sections (treated as empty)."""
        version = d.get("schema_version")
        if version != DASHBOARD_STATE_SCHEMA:
            raise DashboardStateError(
                f"schema_version must be {DASHBOARD_STATE_SCHEMA!r}, got {version!r}"
            )
        system_raw = d.get("system")
        system = SystemStatus.from_dict(system_raw) if isinstance(system_raw, dict) else SystemStatus.offline()
        positions = tuple(
            PositionView.from_dict(p) for p in d.get("positions", []) if isinstance(p, dict)
        )
        watchlist = tuple(
            WatchlistView.from_dict(w) for w in d.get("watchlist", []) if isinstance(w, dict)
        )
        note = d.get("watchlist_note")
        return cls(
            schema_version=DASHBOARD_STATE_SCHEMA,
            generated_at_utc=d.get("generated_at_utc"),
            system=system,
            positions=positions,
            watchlist=watchlist,
            watchlist_note=str(note) if note is not None else None,
        )

    @classmethod
    def empty(cls) -> DashboardState:
        """The state served when shared/state/dashboard.json is absent or unreadable --
        the loop has not produced state, so everything is offline/empty (never fabricated)."""
        return cls(
            schema_version=DASHBOARD_STATE_SCHEMA,
            generated_at_utc=None,
            system=SystemStatus.offline(),
            positions=(),
            watchlist=(),
        )
