"""E2E wiring tests for the Phase 5A-2 TradingLoop orchestrator.

Driven by ReplayFeed (a deterministic price + indicator feed) so a whole tick chain --
feed -> signals -> activation -> watcher -> sizer -> risk -> entry decider -> broker ->
position factory -> position manager -> dashboard -- runs with no I/O beyond tmp_path logs.

Covered:
  - honest no-entry when the indicator feed has no producer (NullIndicatorFeed): zero entries
    by design, candidate surfaces as a REJECT watchlist row, no fabricated position.
  - full entry path when rvol + atr are injected: one managed position is born.
  - GO-FLAT contract: a fill that lands a position past its stop (W2) is sold back at market,
    alerted, and NOT retried.
  - wiring-bug reject (a non-BUY fill) alerts only -- never sells (no inventory).
  - position management across ticks: TP1 partial then stop-out fully closes the position.
  - dashboard.json shape: written atomically and round-trips through DashboardState.parse.
"""
from __future__ import annotations

from dataclasses import replace
from pathlib import Path

from common.contracts.candidate_schema import CandidateItem, EngineFamilyScores, KeyLevels
from common.contracts.dashboard_state import DASHBOARD_STATE_SCHEMA, DashboardState
from common.utils.atomic_json import (
    read_json_or_none,
    read_jsonl,
)
from v3_trader.activation.activation_engine import ActivationEngine
from v3_trader.activation.conditions import build_default_conditions
from v3_trader.activation.defaults import DEFAULT_CORROBORATION_MAP
from v3_trader.activation.rvol_band import RvolBandClassifier
from v3_trader.audit.event_logs import EventLogWriter
from v3_trader.entry.entry_decider import EntryDecider
from v3_trader.execution.paper_broker import (
    PaperBroker,
    PaperBrokerError,
    PaperBrokerParams,
    Side,
)
from v3_trader.feed.models import PriceSnapshot
from v3_trader.feed.replay_feed import NullIndicatorFeed, ReplayFeed, ReplayTick
from v3_trader.loop.orchestrator import TradingLoop
from v3_trader.position.position_manager import PositionManager
from v3_trader.position.risk_sizer import RiskSizer
from v3_trader.risk.risk_engine import RiskEngine
from v3_trader.risk.risk_score_tracker import RiskScoreTracker
from v3_trader.watch.watcher import Watcher

_SYM = "005930"
_RUN = "run-5a2-test"
_DATE = "2026-05-29"
_EQUITY = 10_000_000.0


def _candidate() -> CandidateItem:
    # INTRADAY_ORB breakout off orb_high=100; rvol_confirm is the only activation gate.
    return CandidateItem(
        symbol=_SYM, rank=1, context_score=80.0, intraday_potential_score=70.0,
        swing_context_score=60.0, candidate_types=("INTRADAY_MOMENTUM",),
        engine_family_scores=EngineFamilyScores(liquidity=90.0),
        allowed_playbooks=("INTRADAY_ORB",),
        key_levels=KeyLevels(orb_high=100.0, support=96.0, resistance=110.0),
        activation_required=("rvol_confirm",), risk_flags=(), engine_votes=(),
    )


def _snap(price: float, *, ts: str = "2026-05-29T01:00:00+00:00") -> PriceSnapshot:
    # tight book -> small spread, no spread block; vwap below price -> not over-extended
    return PriceSnapshot(
        symbol=_SYM, ts_iso=ts, price=price,
        bid=price - 0.05, ask=price + 0.05, vwap=price - 1.0,
    )


def _make_loop(
    tmp_path: Path,
    *,
    feed: ReplayFeed,
    indicators=None,
    broker: PaperBroker | None = None,
    candidates=None,
    alert=None,
) -> TradingLoop:
    return TradingLoop(
        feed=feed,
        indicators=indicators if indicators is not None else feed,
        watcher=Watcher(),
        activation=ActivationEngine(
            RvolBandClassifier(tmp_path / "rvol.jsonl"),
            build_default_conditions(),
            DEFAULT_CORROBORATION_MAP,
        ),
        risk_engine=RiskEngine(),
        sizer=RiskSizer(),
        decider=EntryDecider(),
        broker=broker or PaperBroker(PaperBrokerParams()),
        position_manager=PositionManager(),
        event_log=EventLogWriter(tmp_path / "logs"),
        risk_tracker=RiskScoreTracker(tmp_path / "risk.jsonl"),
        candidates=candidates if candidates is not None else (_candidate(),),
        run_id=_RUN,
        trading_date=_DATE,
        initial_equity_krw=_EQUITY,
        alert=alert,
    )


# ----------------------------- honest no-entry -----------------------------

def test_no_indicator_producer_yields_zero_entries(tmp_path: Path) -> None:
    # price breaks out (IMMEDIATE), but NullIndicatorFeed -> rvol None -> not activated.
    feed = ReplayFeed({_SYM: (ReplayTick(_snap(101.0)),)})
    loop = _make_loop(tmp_path, feed=feed, indicators=NullIndicatorFeed())

    feed.advance()
    report = loop.tick()

    assert report.entered == []
    assert report.rejected == [_SYM]      # activation not met -> REJECT, not a fabricated entry
    assert loop.positions == {}
    assert loop.realized_pnl_krw == 0.0


# ----------------------------- full entry path -----------------------------

def test_full_entry_path_opens_one_position(tmp_path: Path) -> None:
    feed = ReplayFeed({_SYM: (ReplayTick(_snap(101.0), rvol=3.0, atr=2.0),)})
    loop = _make_loop(tmp_path, feed=feed)

    feed.advance()
    report = loop.tick()

    assert report.entered == [_SYM]
    assert _SYM in loop.positions
    pos = loop.positions[_SYM]
    assert pos.qty_open >= 1
    assert pos.current_stop < pos.entry_price   # long stop below entry
    assert pos.per_share_risk > 0.0
    # entry order was logged
    orders = read_jsonl(tmp_path / "logs" / "paper_order_log.jsonl")
    assert any(o["side"] == Side.BUY.value for o in orders)


# ----------------------------- go-flat contract -----------------------------

class _PastStopBroker(PaperBroker):
    """Fault injection: a BUY that fills AT its stop -> build_position W2 reject."""

    def fill_entry(self, decision):
        f = super().fill_entry(decision)
        return replace(f, fill_price=decision.stop_loss)  # stop >= fill


def test_go_flat_sells_back_unmanageable_fill(tmp_path: Path) -> None:
    feed = ReplayFeed({_SYM: (ReplayTick(_snap(101.0), rvol=3.0, atr=2.0),)})
    alerts: list[str] = []
    loop = _make_loop(tmp_path, feed=feed, broker=_PastStopBroker(), alert=alerts.append)

    feed.advance()
    report = loop.tick()

    assert report.go_flat == [_SYM]
    assert report.entered == []
    assert _SYM not in loop.positions          # nothing left under management
    assert loop.realized_pnl_krw < 0.0          # the round-trip cost a small certain loss
    assert any("GO-FLAT" in m for m in alerts)
    # both legs hit the order log: a BUY then a SELL
    orders = read_jsonl(tmp_path / "logs" / "paper_order_log.jsonl")
    sides = [o["side"] for o in orders]
    assert Side.BUY.value in sides and Side.SELL.value in sides


class _GoFlatSellFailsBroker(_PastStopBroker):
    """Fault injection: build_position rejects (W2) AND the go-flat sell-back raises.

    Exercises the contract that a failed sell never crashes the tick and never lets the
    bought inventory vanish silently -- it must surface a CRITICAL manual-flatten alert.
    """

    def fill_exit(self, *args, **kwargs):
        raise PaperBrokerError("simulated broker reject on go-flat sell")


def test_go_flat_sell_failure_surfaces_unmanaged_inventory(tmp_path: Path) -> None:
    feed = ReplayFeed({_SYM: (ReplayTick(_snap(101.0), rvol=3.0, atr=2.0),)})
    alerts: list[str] = []
    loop = _make_loop(
        tmp_path, feed=feed, broker=_GoFlatSellFailsBroker(), alert=alerts.append
    )

    feed.advance()
    report = loop.tick()  # must not raise

    assert report.go_flat == [_SYM]
    assert _SYM not in loop.positions               # no fabricated managed position
    assert loop.realized_pnl_krw < 0.0              # entry-leg outflow still recorded
    assert any("CRITICAL GO-FLAT FAILED" in m and "UNMANAGED" in m for m in alerts)
    # only the entry BUY hit the log; the sell was rejected, so no second order.
    orders = read_jsonl(tmp_path / "logs" / "paper_order_log.jsonl")
    assert len(orders) == 1
    assert orders[0]["side"] == Side.BUY.value


class _SellFillBroker(PaperBroker):
    """Fault injection: fill_entry returns a SELL -> build_position NOT_A_BUY_FILL."""

    def fill_entry(self, decision):
        return replace(super().fill_entry(decision), side=Side.SELL)


def test_wiring_bug_reject_alerts_without_selling(tmp_path: Path) -> None:
    feed = ReplayFeed({_SYM: (ReplayTick(_snap(101.0), rvol=3.0, atr=2.0),)})
    alerts: list[str] = []
    loop = _make_loop(tmp_path, feed=feed, broker=_SellFillBroker(), alert=alerts.append)

    feed.advance()
    report = loop.tick()

    assert report.wiring_bugs == [_SYM]
    assert report.go_flat == []                 # no inventory assumed -> never sell
    assert _SYM not in loop.positions
    assert any("wiring bug" in m for m in alerts)
    # only the (fault-injected) entry fill is logged -- a go-flat would add a 2nd order.
    orders = read_jsonl(tmp_path / "logs" / "paper_order_log.jsonl")
    assert len(orders) == 1


# ----------------------- position management across ticks -----------------------

def test_position_managed_tp1_then_stop_out(tmp_path: Path) -> None:
    # t0 enter @101; t1 rip to 200 -> TP1 partial; t2 collapse to 50 -> stop-out full exit.
    feed = ReplayFeed({_SYM: (
        ReplayTick(_snap(101.0), rvol=3.0, atr=2.0),
        ReplayTick(_snap(200.0)),
        ReplayTick(_snap(50.0)),
    )})
    loop = _make_loop(tmp_path, feed=feed)

    feed.advance()
    r0 = loop.tick()
    assert r0.entered == [_SYM]
    qty_after_entry = loop.positions[_SYM].qty_open

    feed.advance()
    r1 = loop.tick()
    assert _SYM in r1.exits
    pos = loop.positions[_SYM]
    assert pos.qty_open < qty_after_entry       # partial taken
    assert pos.state.value == "tp1_locked"

    feed.advance()
    r2 = loop.tick()
    assert _SYM in r2.exits
    assert _SYM not in loop.positions           # stop-out closed the remainder


# ------------------------------- dashboard -------------------------------

def test_dashboard_json_round_trips_with_open_position(tmp_path: Path) -> None:
    feed = ReplayFeed({_SYM: (ReplayTick(_snap(101.0), rvol=3.0, atr=2.0),)})
    loop = _make_loop(tmp_path, feed=feed)
    feed.advance()
    loop.tick()

    state_dir = tmp_path / "state"
    state_dir.mkdir()
    loop.write_dashboard(state_dir)

    raw = read_json_or_none(state_dir / "dashboard.json")
    assert raw is not None
    state = DashboardState.parse(raw)
    assert state.schema_version == DASHBOARD_STATE_SCHEMA
    assert state.system.loop_running is True
    assert state.system.broker_connection == "connected"
    assert len(state.positions) == 1
    pv = state.positions[0]
    assert pv.symbol == _SYM
    assert pv.position_state == "initial_risk"
    assert pv.r_now is not None                 # current price present -> R computed
    assert state.watchlist == ()                # the only candidate is now held


def test_dashboard_watchlist_row_when_no_entry(tmp_path: Path) -> None:
    feed = ReplayFeed({_SYM: (ReplayTick(_snap(101.0)),)})
    loop = _make_loop(tmp_path, feed=feed, indicators=NullIndicatorFeed())
    feed.advance()
    loop.tick()

    state = loop.dashboard_state()
    assert state.positions == ()
    assert len(state.watchlist) == 1
    wl = state.watchlist[0]
    assert wl.symbol == _SYM
    assert wl.decision == "REJECT"
