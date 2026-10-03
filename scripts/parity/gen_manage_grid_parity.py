"""Generate `rust/stock-position/tests/fixtures/manage_grid_parity.json` from the Python originals.

What it observes (nothing here is hand-computed — memory `rust-python-parity-pitfalls`):

* ``forecast``  — ``stockbot.position.exit_forecast.compute_exit_forecast`` on a seeded grid of
  positions and manage contexts: the lean and every float it returned (axes, biases, scores).
  The LLM interpretation channel (``interpretation_catalyst_severity``) is always ``None`` — the
  Rust port has no such input (AGENTS.md §3) and this is the Python with that input absent.
* ``pyramid``   — ``PositionManager._maybe_pyramid`` (⑥.5): whether an add is proposed, the
  refusal reason it recorded, the add quantity and the raised stop (``stop_manager.pyramid_new_stop``).
* ``lattice``   — ``PositionManager.manage`` on whole ticks, with the manage params set to the
  ``STRATEGY.md`` §7-1 values the Rust lattice carries (BE arm 0.75R; the lean modulation of levers
  and of the TP ladder off — STRATEGY fixes those numbers; re-scenario and remap off — NOT_READY),
  to pin where ⑥.5 sits in the branch order and how the forecast feeds it — including the inputs
  the runner feeds it since 2026-10-04 (the market regime, the ① below-structure streak, the sector
  strength: ``tp1_locked_add_*``, ``reverse_signal_edge_*``).

Every float is written as ``repr`` text; the Rust side parses it with ``str::parse::<f64>`` (correctly
rounded), so a value crosses the boundary bit for bit.

The originals do not live at HEAD: ``PositionManager`` was deleted in STR-25 S3 (``aec59df4``) and the
policy modules after this port. Run this file against the tree of revision ``db8a9920`` (the parent of
``aec59df4``, where every one of them still lived), with the repo venv and an empty state directory so the
legacy-authority fence (``stockbot.shared.legacy_retirement``) finds no Rust marker:

    git archive -o <scratch>/db8a9920.tar db8a9920 stockbot
    tar -xf <scratch>/db8a9920.tar -C <scratch>/tree
    .venv/Scripts/python.exe scripts/parity/gen_manage_grid_parity.py \\
        --tree <scratch>/tree --state-dir <scratch>/empty_state

``--tree`` goes first on ``sys.path`` and ``--state-dir`` becomes ``DATA_STATE_DIR`` before the first
``stockbot`` import. It writes the fixture in place. Pure decisions only: no broker, no network, no
state write.
"""
from __future__ import annotations

import argparse
import json
import os
import random
import sys
from dataclasses import replace
from pathlib import Path


def _load(tree: str, state_dir: str) -> None:
    """Import the originals from ``tree`` (module globals below), fence-free in ``state_dir``."""
    sys.path.insert(0, str(Path(tree).resolve()))
    os.environ["DATA_STATE_DIR"] = str(Path(state_dir).resolve())
    os.environ.pop("STOCKBOT_TRADING_AUTHORITY", None)
    global ExitForecastParams, ForecastLean, compute_exit_forecast
    global ManageContext, ManageParams, Position, PositionState, PositionManager
    import stockbot  # noqa: PLC0415
    from stockbot.position.exit_forecast import (  # noqa: PLC0415
        ExitForecastParams,
        ForecastLean,
        compute_exit_forecast,
    )
    from stockbot.position.models import (  # noqa: PLC0415
        ManageContext,
        ManageParams,
        Position,
        PositionState,
    )
    from stockbot.position.position_manager import PositionManager  # noqa: PLC0415

    origin = Path(stockbot.__file__).resolve()
    if Path(tree).resolve() not in origin.parents:
        raise SystemExit(f"stockbot imported from {origin}, not from --tree {tree}")

REVISION = "db8a9920"
OUT = Path(__file__).resolve().parents[2] / "rust" / "stock-position" / "tests" / "fixtures" / (
    "manage_grid_parity.json"
)


def f(value: float | None) -> str | None:
    """A float as repr text (None stays None)."""
    if value is None:
        return None
    if isinstance(value, bool) or not isinstance(value, (int, float)):
        raise TypeError(value)
    return repr(float(value))


def position(**over) -> Position:
    base = {
        "run_id": "parity", "symbol": "000000", "entry_price": 1500.0, "initial_stop": 1400.0,
        "per_share_risk": 100.0, "qty_initial": 100, "qty_open": 100, "current_stop": 1400.0,
        "high_water_price": 1500.0, "state": PositionState.INITIAL_RISK,
    }
    base.update(over)
    return Position(**base)


# ── forecast ───────────────────────────────────────────────────────────────────────────────────

def forecast_case(pos: Position, ctx: ManageContext) -> dict:
    fc = compute_exit_forecast(pos, ctx, ExitForecastParams())
    return {
        "input": {
            "last_price": f(ctx.last_price),
            "vwap": f(ctx.vwap),
            "structure_lo": f(pos.structure_lo),
            "day_high": f(ctx.day_high),
            "day_low": f(ctx.day_low),
            "rsi": f(ctx.rsi),
            "rvol": f(ctx.rvol),
            "regime": ctx.regime_state,
            "anticipatory_below_streak": ctx.anticipatory_below_streak,
            "anticipatory_confirm_polls": ctx.anticipatory_confirm_polls,
            "bars_held": ctx.bars_held,
            "entry_price": f(pos.entry_price),
            "per_share_risk": f(pos.per_share_risk),
            "high_water": f(pos.high_water_price),
            "positive_catalyst_severity": f(ctx.positive_catalyst_severity),
            "news_velocity_surge": ctx.news_velocity_surge,
            "news_catalyst_age_sec": f(ctx.news_catalyst_age_sec),
            "sector_strength": f(ctx.sector_strength),
        },
        "python": {
            "lean": fc.lean.value,
            "score": f(fc.score),
            "raw_score": f(fc.raw_score),
            "structure": f(fc.structure),
            "momentum": f(fc.momentum),
            "volume": f(fc.volume),
            "regime_bias": f(fc.regime_bias),
            "n_axes_present": fc.n_axes_present,
            "thesis_bias": f(fc.thesis_bias),
            "catalyst_bias": f(fc.catalyst_bias),
            "sector_bias": f(fc.sector_bias),
        },
    }


def forecast_cases() -> list[dict]:
    cases: list[dict] = []
    # Hand-placed boundaries: an exact EXIT threshold, an exact ADD threshold, the axis gate, the
    # thesis channel opening it alone, the range thirds, the vwap tie, dry-up and surge edges.
    pos = position()
    explicit = [
        ManageContext(last_price=1500.0),
        ManageContext(last_price=1500.0, rsi=50.0),
        ManageContext(last_price=1500.0, rsi=30.0, rvol=0.3),
        ManageContext(last_price=1500.0, vwap=1500.0, rsi=50.0),
        ManageContext(last_price=1501.0, vwap=1500.0, rsi=67.5, rvol=1.0),
        ManageContext(last_price=1501.0, vwap=1500.0, rsi=72.5, rvol=2.0),
        ManageContext(last_price=1460.0, day_high=1560.0, day_low=1460.0, rsi=30.0, rvol=0.5),
        ManageContext(last_price=1526.0, day_high=1560.0, day_low=1460.0, rsi=55.0, rvol=1.99),
        ManageContext(last_price=1494.0, day_high=1560.0, day_low=1460.0, rsi=45.0, rvol=0.49),
        ManageContext(last_price=1500.0, bars_held=5),
        ManageContext(last_price=1500.0, bars_held=3, rsi=50.0),
        ManageContext(last_price=1500.0, anticipatory_below_streak=2, anticipatory_confirm_polls=0),
        ManageContext(last_price=1500.0, anticipatory_below_streak=4, anticipatory_confirm_polls=3),
        ManageContext(last_price=1560.0, vwap=1520.0, rsi=80.0, rvol=2.5, regime_state="bull"),
        ManageContext(last_price=1560.0, vwap=1520.0, rsi=80.0, rvol=2.5, regime_state="bear"),
        ManageContext(last_price=1560.0, vwap=1520.0, rsi=60.0, rvol=1.0,
                      positive_catalyst_severity=30.0),
        ManageContext(last_price=1560.0, vwap=1520.0, rsi=60.0, rvol=1.0, news_velocity_surge=True,
                      news_catalyst_age_sec=23400.0, sector_strength=1.0),
        ManageContext(last_price=1560.0, vwap=1520.0, rsi=60.0, rvol=1.0, news_velocity_surge=True,
                      news_catalyst_age_sec=23400.5, sector_strength=-2.0),
    ]
    for ctx in explicit:
        cases.append(forecast_case(pos, ctx))
    cases.append(forecast_case(position(structure_lo=1450.0), ManageContext(
        last_price=1440.0, vwap=1470.0, rvol=0.2)))
    cases.append(forecast_case(position(structure_lo=1450.0, high_water_price=1580.0),
                               ManageContext(last_price=1450.0, rsi=40.0, bars_held=2)))

    rng = random.Random(20261004)
    regimes = [None, None, "bull", "bear", "sideways", "panic"]
    for _ in range(400):
        hw = 1500.0 + rng.choice([0, 0, 10, 40, 60, 100, 150, 250])
        pos = position(
            high_water_price=hw,
            structure_lo=rng.choice([None, 1420.0, 1450.0, 1480.0, round(rng.uniform(1400, 1600), 1)]),
        )
        last = round(rng.uniform(1380.0, 1700.0), rng.choice([0, 1, 2]))
        lo = round(rng.uniform(1380.0, 1600.0), 0)
        hi = lo + rng.choice([0.0, 1.0, 50.0, 120.0, 300.0])
        has_range = rng.random() < 0.6
        ctx = ManageContext(
            last_price=last,
            vwap=rng.choice([None, None, round(rng.uniform(1400.0, 1650.0), 2), -1.0]),
            day_high=hi if has_range else None,
            day_low=lo if has_range else None,
            rsi=rng.choice([None, round(rng.uniform(0.0, 100.0), 3), 25.0, 75.0, 50.0]),
            rvol=rng.choice([None, round(rng.uniform(0.0, 4.0), 4), 0.5, 2.0, -0.1]),
            regime_state=rng.choice(regimes),
            anticipatory_below_streak=rng.choice([None, None, 0, 1, 2, 3, 5]),
            anticipatory_confirm_polls=rng.choice([3, 3, 2, 0]),
            bars_held=rng.choice([None, 0, 1, 3, 5, 8]),
            positive_catalyst_severity=rng.choice([None, None, 0.0, -5.0, 10.0, 20.0, 30.0, 45.0]),
            news_velocity_surge=rng.random() < 0.3,
            news_catalyst_age_sec=rng.choice([None, 0.0, 1200.0, 23400.0, 30000.0]),
            sector_strength=rng.choice([None, None, round(rng.uniform(-1.5, 1.5), 3), 1.0, -1.0]),
        )
        cases.append(forecast_case(pos, ctx))
    return cases


# ── pyramid ────────────────────────────────────────────────────────────────────────────────────

def pyramid_case(pm: PositionManager, pos: Position, price: float, lean: ForecastLean) -> dict:
    p = ManageParams()
    pm._decision_trace = []  # noqa: SLF001 — set by manage() in production; the gate reads it
    pm._fc_trace = None  # noqa: SLF001
    new_high = max(pos.high_water_price, price)
    result = pm._maybe_pyramid(  # noqa: SLF001 — the ⑥.5 decision itself
        pos, price, new_high, pos.per_share_risk, p, lean, ManageContext(last_price=price))
    reason = pm._decision_trace[-1].rejection_reason if result is None else None  # noqa: SLF001
    return {
        "input": {
            "entry": f(pos.entry_price),
            "per_share_risk": f(pos.per_share_risk),
            "current_stop": f(pos.current_stop),
            "qty_open": pos.qty_open,
            "qty_initial": pos.qty_initial,
            "pyramid_count": pos.pyramid_count,
            "last_add_qty": pos.last_add_qty,
            "total_1r": f(pos.total_1r_krw),
            "high_water": f(pos.high_water_price),
            "price": f(price),
            "lean": lean.value,
        },
        "python": {
            "add": result is not None,
            "reason": reason,
            "add_qty": None if result is None else result.add_qty,
            "new_stop": None if result is None else f(result.new_stop_loss),
        },
    }


def pyramid_cases(pm: PositionManager) -> list[dict]:
    cases: list[dict] = []
    add, hold, exit_ = ForecastLean.ADD, ForecastLean.HOLD, ForecastLean.EXIT
    fresh = position(high_water_price=1590.0, current_stop=1500.0,
                     state=PositionState.TP1_LOCKED, qty_open=60)
    for price, lean in [
        (1600.0, add), (1601.0, add), (1590.0, add), (1599.0, add), (1650.0, hold),
        (1650.0, exit_), (1700.0, add), (1620.0, add),
    ]:
        cases.append(pyramid_case(pm, fresh, price, lean))
    # Below the arm: a new high under +1R.
    cases.append(pyramid_case(pm, position(high_water_price=1550.0), 1560.0, add))
    cases.append(pyramid_case(pm, position(high_water_price=1550.0), 1599.0, add))
    # Depth: after one, two and three adds (re-anchored entry/stop, frozen 1R).
    after1 = position(entry_price=1525.0, initial_stop=1430.0, per_share_risk=95.0, qty_initial=100,
                      qty_open=110, current_stop=1430.0, high_water_price=1620.0,
                      state=PositionState.TP1_LOCKED, qty_added_total=50, pyramid_count=1,
                      last_add_qty=50, total_1r_frozen=10000.0)
    cases.append(pyramid_case(pm, after1, 1700.0, add))
    cases.append(pyramid_case(pm, after1, 1640.0, add))
    cases.append(pyramid_case(pm, replace(after1, pyramid_count=2, last_add_qty=25, qty_open=135,
                                          qty_added_total=75), 1700.0, add))
    cases.append(pyramid_case(pm, replace(after1, pyramid_count=3, last_add_qty=12, qty_open=147,
                                          qty_added_total=87), 1800.0, add))
    # The halving floors to zero: Python adds max(1, 0) = 1 share; STRATEGY calls it a violation.
    cases.append(pyramid_case(pm, replace(after1, pyramid_count=2, last_add_qty=1, qty_open=86,
                                          qty_added_total=51), 1700.0, add))
    cases.append(pyramid_case(pm, position(qty_initial=1, qty_open=1, high_water_price=1590.0),
                              1600.0, add))
    # A trailed runner: the stop already above the new average.
    cases.append(pyramid_case(pm, position(high_water_price=1800.0, current_stop=1700.0,
                                           state=PositionState.RUNNER, qty_open=30), 1810.0, add))
    cases.append(pyramid_case(pm, position(high_water_price=1800.0, current_stop=1640.0,
                                           state=PositionState.RUNNER, qty_open=30), 1810.0, add))
    rng = random.Random(4061020)
    for _ in range(150):
        qty_initial = rng.choice([1, 2, 3, 10, 37, 100, 250])
        qty_open = rng.randint(1, qty_initial)
        stop = rng.choice([1400.0, 1450.0, 1500.0, 1550.0, 1600.0, 1650.0])
        hw = rng.choice([1500.0, 1580.0, 1600.0, 1650.0, 1700.0, 1750.0])
        pos = position(qty_initial=qty_initial, qty_open=qty_open, current_stop=stop,
                       high_water_price=hw,
                       state=rng.choice([PositionState.INITIAL_RISK, PositionState.TP1_LOCKED,
                                         PositionState.RUNNER]))
        price = float(rng.randint(1450, 1800))
        cases.append(pyramid_case(pm, pos, price, rng.choice([add, add, hold, exit_])))
    return cases


# ── lattice ────────────────────────────────────────────────────────────────────────────────────

LATTICE_PARAMS = dict(
    arm_r=0.75,
    winner_conviction_modulated=False,
    dynamic_tp_enabled=False,
    rescenario_enabled=False,
    strategy_remap_enabled=False,
    interpretation_add_veto_enabled=False,
)


def lattice_case(pm: PositionManager, name: str, pos: Position, ctx: ManageContext) -> dict:
    r = pm.manage(pos, ctx)
    fc = compute_exit_forecast(pos, ctx, ExitForecastParams())
    return {
        "name": name,
        "input": {
            "state": pos.state.value,
            "entry": f(pos.entry_price),
            "initial_stop": f(pos.initial_stop),
            "current_stop": f(pos.current_stop),
            "qty_initial": pos.qty_initial,
            "qty_open": pos.qty_open,
            "high_water": f(pos.high_water_price),
            "structure_lo": f(pos.structure_lo),
            "last_price": f(ctx.last_price),
            "vwap": f(ctx.vwap),
            "rsi": f(ctx.rsi),
            "rvol": f(ctx.rvol),
            "bars_held": ctx.bars_held,
            "regime": ctx.regime_state,
            "anticipatory_below_streak": ctx.anticipatory_below_streak,
            "sector_strength": f(ctx.sector_strength),
        },
        "python": {
            "action": r.action.value,
            "reason": r.reason,
            "exit_qty": r.exit_qty,
            "add_qty": r.add_qty,
            "new_stop": f(r.new_stop_loss),
            "lean": fc.lean.value,
            "n_axes": fc.n_axes_present,
        },
    }


def lattice_cases() -> list[dict]:
    pm = PositionManager(ManageParams(**LATTICE_PARAMS))
    strong = dict(vwap=1500.0, rsi=80.0, rvol=2.5)   # structure +0.5, momentum +1, volume +0.4
    weak = dict(vwap=1700.0, rsi=20.0, rvol=0.3)     # every axis against
    tp1 = dict(state=PositionState.TP1_LOCKED, qty_open=60, current_stop=1500.0)
    runner = dict(state=PositionState.RUNNER, qty_open=30, current_stop=1500.0)
    cases = [
        # ⑥.5 in TP1_LOCKED: a strong new high under TP2 adds half the original 100.
        ("tp1_locked_add", position(high_water_price=1620.0, **tp1),
         ManageContext(last_price=1650.0, **strong)),
        # Same tick on a HOLD lean: nothing.
        ("tp1_locked_hold_lean", position(high_water_price=1620.0, **tp1),
         ManageContext(last_price=1650.0, vwap=1500.0, rsi=55.0, rvol=1.0)),
        # Not a new high: nothing.
        ("tp1_locked_no_new_high", position(high_water_price=1660.0, **tp1),
         ManageContext(last_price=1650.0, **strong)),
        # TP2 reached first: ⑤ preempts ⑥.5.
        ("tp1_locked_tp2_first", position(high_water_price=1690.0, **tp1),
         ManageContext(last_price=1700.0, **strong)),
        # RUNNER: the trail raise preempts an add on a HOLD lean...
        ("runner_trail_first", position(high_water_price=1800.0, **runner),
         ManageContext(last_price=1810.0, vwap=1700.0, rsi=55.0, rvol=1.0)),
        # ...and an ADD lean defers the raise outside the danger band, so the add fires.
        ("runner_defer_then_add", position(high_water_price=1800.0, **runner),
         ManageContext(last_price=1810.0, vwap=1700.0, rsi=80.0, rvol=2.5)),
        # INITIAL_RISK at +1R: TP1 fires, never the add.
        ("initial_tp1_first", position(high_water_price=1590.0),
         ManageContext(last_price=1600.0, **strong)),
        # ③.42: an EXIT lean on a loser under its structure.
        ("reverse_signal", position(structure_lo=1450.0, high_water_price=1520.0),
         ManageContext(last_price=1440.0, **weak)),
        # Giveback before the add.
        ("giveback_first", position(high_water_price=1700.0, **tp1),
         ManageContext(last_price=1610.0, **strong)),
        # The runner's forecast inputs (2026-10-04 `wk/forecast-inputs`): the market regime, the
        # sector strength and the ① below-structure streak move the lean the lattice reads.
        # ⑥.5: the strong add above (raw 1.4) stays an add in a bull market...
        ("tp1_locked_add_bull", position(high_water_price=1620.0, **tp1),
         ManageContext(last_price=1650.0, regime_state="bull", **strong)),
        # ...and the bear bias (−0.5 → 0.9) takes the ADD lean away: no add.
        ("tp1_locked_add_bear", position(high_water_price=1620.0, **tp1),
         ManageContext(last_price=1650.0, regime_state="bear", **strong)),
        # A lagging sector (−0.3 → 1.1) does the same.
        ("tp1_locked_add_lagging_sector", position(high_water_price=1620.0, **tp1),
         ManageContext(last_price=1650.0, sector_strength=-1.0, **strong)),
        # ③.42 on the edge: above VWAP (+0.5) under the structure (−1.0), RSI 40 (−0.28), RVOL 1.0:
        # raw −0.78, a HOLD lean on its own...
        ("reverse_signal_edge_hold", position(structure_lo=1450.0, high_water_price=1520.0),
         ManageContext(last_price=1440.0, vwap=1430.0, rsi=40.0, rvol=1.0)),
        # ...an EXIT lean in a bear market (−1.28): the reverse signal fires...
        ("reverse_signal_edge_bear", position(structure_lo=1450.0, high_water_price=1520.0),
         ManageContext(last_price=1440.0, vwap=1430.0, rsi=40.0, rvol=1.0, regime_state="bear")),
        # ...and after three closes under the structure (thesis −1.5) without a regime.
        ("reverse_signal_edge_streak", position(structure_lo=1450.0, high_water_price=1520.0),
         ManageContext(last_price=1440.0, vwap=1430.0, rsi=40.0, rvol=1.0,
                       anticipatory_below_streak=3)),
        # A bull market (+0.4 → −0.38) keeps it a HOLD.
        ("reverse_signal_edge_bull", position(structure_lo=1450.0, high_water_price=1520.0),
         ManageContext(last_price=1440.0, vwap=1430.0, rsi=40.0, rvol=1.0, regime_state="bull")),
    ]
    return [lattice_case(pm, name, pos, ctx) for name, pos, ctx in cases]


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--tree", required=True, help="the stockbot tree of revision db8a9920")
    parser.add_argument("--state-dir", required=True, help="an empty DATA_STATE_DIR")
    args = parser.parse_args()
    _load(args.tree, args.state_dir)
    pm = PositionManager(ManageParams())
    payload = {
        "generator": "scripts/parity/gen_manage_grid_parity.py",
        "revision": REVISION,
        "python": sys.version.split()[0],
        "forecast": forecast_cases(),
        "pyramid": pyramid_cases(pm),
        "lattice": lattice_cases(),
    }
    text = json.dumps(payload, ensure_ascii=False, indent=1, sort_keys=True) + "\n"
    OUT.write_text(text, encoding="utf-8", newline="\n")
    print(f"wrote {OUT} ({len(payload['forecast'])} forecast, {len(payload['pyramid'])} pyramid, "
          f"{len(payload['lattice'])} lattice)", file=sys.stderr)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
