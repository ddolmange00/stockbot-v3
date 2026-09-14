"""Branch-table tests for the Phase 5A-1 loop helpers (PHASES.md hazards W1/W2/W3).

signals_assembler (W3): only finite, genuinely-sourced keys appear; the 4 keys with no live
producer (ma20/fear_index/sector_score/drift_pct) are never fabricated; catalyst_age_sec IS sourced
now (2026-07-06 S08 — static scanner key); vwap is live-only (no stale key_levels fallback); a
crossed/one-sided book yields no spread_bps.

position_factory (W1/W2): R is recomputed from the ACTUAL fill price (not decision.per_share_risk);
a fill at/above the stop is rejected; missing stop / non-finite / non-buy / construction errors all
surface as typed no-trade rejects, never raised. No shared/ I/O.
"""
from __future__ import annotations

import math

from stockbot.entry.assembly.position_factory import (
    PositionBuildReject,
    build_position,
)
from stockbot.entry.assembly.signals_assembler import assemble_signals
from stockbot.execution.brokers.shadow_broker import (
    OrderType,
    PaperBroker,
    PaperBrokerParams,
    PaperFill,
    Side,
)
from stockbot.position.models import PositionState
from stockbot.position.stop_manager import trail_stop
from stockbot.shared.contracts.candidate_schema import CandidateItem, EngineFamilyScores, KeyLevels
from stockbot.shared.contracts.entry_decision_schema import (
    SCHEMA_VERSION,
    EntryAction,
    EntryDecision,
)
from stockbot.shared.contracts.feed_models import PriceSnapshot

_RUN = "run-2026-05-29-001"
_DATE = "2026-05-29"
_SYM = "005930"
_TS = "2026-05-29T01:00:00+00:00"

# deterministic 5bps slippage, no cost -- isolates fill-price geometry
_BROKER = PaperBroker(PaperBrokerParams(slippage_bps=5.0, commission_rate_pct=0.0, tax_rate_pct=0.0))


def _cand(**levels: float | None) -> CandidateItem:
    return CandidateItem(
        symbol=_SYM, rank=1, context_score=80.0, intraday_potential_score=70.0,
        swing_context_score=60.0, candidate_types=("INTRADAY_MOMENTUM",),
        engine_family_scores=EngineFamilyScores(liquidity=90.0),
        allowed_playbooks=("MOMENTUM_CHASE",), key_levels=KeyLevels(**levels),
        activation_required=("rvol_confirm",), risk_flags=(), engine_votes=(),
    )


def _snap(price: float, **kw: float) -> PriceSnapshot:
    return PriceSnapshot(symbol=_SYM, ts_iso=_TS, price=price, **kw)


def _decision(**over) -> EntryDecision:
    base = {
        "schema_version": SCHEMA_VERSION, "run_id": _RUN,
        "decided_at_utc": _TS, "trading_date": _DATE, "symbol": _SYM,
        "action": EntryAction.ENTER_NOW, "reason": "full_size", "qty": 100,
        "entry_price": 70_000.0, "stop_loss": 69_400.0, "limit_price": None,
        "per_share_risk": 600.0, "risk_amount_krw": 60_000.0, "risk_score": 10.0,
        "rr_checked": True, "hard_block": None,
    }
    base.update(over)
    return EntryDecision(**base)


def _fill(**over) -> PaperFill:
    base = {
        "run_id": _RUN, "filled_at_utc": _TS, "symbol": _SYM, "side": Side.BUY,
        "order_type": OrderType.MARKET, "qty": 100, "requested_price": 70_000.0,
        "fill_price": 70_000.0, "slippage_krw": 0.0, "commission_krw": 0.0,
        "tax_krw": 0.0, "gross_notional_krw": 7_000_000.0, "net_cash_krw": -7_000_000.0,
    }
    base.update(over)
    return PaperFill(**base)


# --------------------------------------------------------------------------- #
# signals assembler (W3)
# --------------------------------------------------------------------------- #

class TestSignalsAssembler:
    def test_sources_the_seven_available_keys(self):
        cand = _cand(support=68_000.0, resistance=72_000.0, orb_high=71_000.0, premarket_high=70_500.0)
        snap = _snap(70_100.0, bid=70_090.0, ask=70_110.0, vwap=69_900.0)
        sig = assemble_signals(cand, snap)
        assert sig["price"] == 70_100.0
        assert sig["vwap"] == 69_900.0
        assert sig["support"] == 68_000.0
        assert sig["resistance"] == 72_000.0
        assert sig["orb_high"] == 71_000.0
        assert sig["premarket_high"] == 70_500.0
        # spread = (ask-bid)/mid*1e4 = 20/70100*1e4 ~= 2.853 bps
        assert math.isclose(sig["spread_bps"], 20.0 / 70_100.0 * 10_000.0, rel_tol=1e-9)

    def test_never_fabricates_sourceless_keys(self):
        cand = _cand(support=68_000.0, resistance=72_000.0)
        snap = _snap(70_100.0, bid=70_090.0, ask=70_110.0, vwap=69_900.0)
        sig = assemble_signals(cand, snap)
        for absent in ("ma20", "fear_index", "sector_score", "drift_pct"):
            assert absent not in sig
        # catalyst_age_sec NOT provided on this candidate -> still omitted (no fabrication).
        assert "catalyst_age_sec" not in sig

    def test_sources_catalyst_age_sec_when_present(self):
        # 2026-07-06 S08: catalyst_age_sec is a static scanner key (news_velocity enrich) → sourced.
        cand = _cand(support=68_000.0, catalyst_age_sec=3600.0)
        snap = _snap(70_100.0, bid=70_090.0, ask=70_110.0)
        sig = assemble_signals(cand, snap)
        assert sig["catalyst_age_sec"] == 3600.0

    def test_sources_catalyst_age_sec_zero(self):
        # age 0(스캔 순간 기사)도 valid — finite >= 0 → 소싱(catalyst_confirm age 0 → PASS).
        cand = _cand(catalyst_age_sec=0.0)
        sig = assemble_signals(cand, _snap(70_100.0))
        assert sig["catalyst_age_sec"] == 0.0

    def test_vwap_is_live_only_no_static_fallback(self):
        # candidate carries a reference vwap but the live snapshot has none -> vwap omitted (NA gate)
        cand = _cand(vwap=69_000.0)
        snap = _snap(70_100.0, bid=70_090.0, ask=70_110.0)  # no vwap
        sig = assemble_signals(cand, snap)
        assert "vwap" not in sig

    def test_crossed_book_yields_no_spread(self):
        cand = _cand()
        sig = assemble_signals(cand, _snap(70_100.0, bid=70_110.0, ask=70_090.0))  # ask < bid
        assert "spread_bps" not in sig

    def test_one_sided_book_yields_no_spread(self):
        cand = _cand()
        sig = assemble_signals(cand, _snap(70_100.0, bid=70_090.0))  # ask missing
        assert "spread_bps" not in sig

    def test_nonfinite_price_is_omitted(self):
        cand = _cand(support=68_000.0)
        sig = assemble_signals(cand, _snap(float("nan")))
        assert "price" not in sig
        assert sig["support"] == 68_000.0  # other keys still sourced

    def test_absent_key_levels_are_omitted(self):
        cand = _cand(support=68_000.0)  # resistance/orb_high/premarket_high are None
        sig = assemble_signals(cand, _snap(70_100.0))
        assert sig["support"] == 68_000.0
        for absent in ("resistance", "orb_high", "premarket_high"):
            assert absent not in sig


# --------------------------------------------------------------------------- #
# position factory: W1 (recompute R from fill)
# --------------------------------------------------------------------------- #

class TestPositionFactoryW1:
    def test_market_slip_up_recomputes_r_from_fill(self):
        # decision.per_share_risk = 600 (70000-69400); market buy slips UP to ~70035
        decision = _decision()
        fill = _BROKER.fill_entry(decision)
        assert fill.fill_price > decision.entry_price  # slipped up
        res = build_position(fill, decision)
        assert res.ok
        pos = res.position
        assert pos.entry_price == fill.fill_price                       # W1: entry = actual fill
        assert math.isclose(pos.per_share_risk, fill.fill_price - 69_400.0)  # W1: R from fill, not 600
        assert pos.per_share_risk != decision.per_share_risk
        assert pos.initial_stop == 69_400.0
        assert pos.current_stop == 69_400.0
        assert pos.high_water_price == fill.fill_price
        assert pos.qty_initial == 100 and pos.qty_open == 100
        assert pos.state == PositionState.INITIAL_RISK

    def test_pullback_fill_below_entry_shrinks_r(self):
        # limit pullback fills at 69_500 (below entry 70000, above stop 69400) -> R = 100
        decision = _decision(action=EntryAction.ENTER_LIMIT_PULLBACK, limit_price=69_500.0)
        fill = _BROKER.fill_entry(decision)
        assert fill.fill_price == 69_500.0  # limit, no slippage
        res = build_position(fill, decision)
        assert res.ok
        assert math.isclose(res.position.per_share_risk, 100.0)
        assert res.position.entry_price == 69_500.0


# --------------------------------------------------------------------------- #
# position factory: W2 + rejects
# --------------------------------------------------------------------------- #

class TestPositionFactoryRejects:
    def test_w2_fill_at_or_below_stop_is_rejected(self):
        # pullback limit set BELOW the pre-computed stop -> born past its stop
        decision = _decision(action=EntryAction.ENTER_LIMIT_PULLBACK, limit_price=69_300.0)
        fill = _BROKER.fill_entry(decision)
        assert fill.fill_price == 69_300.0 < 69_400.0
        res = build_position(fill, decision)
        assert not res.ok
        assert res.reject == PositionBuildReject.STOP_AT_OR_ABOVE_FILL

    def test_w2_fill_exactly_at_stop_is_rejected(self):
        decision = _decision(action=EntryAction.ENTER_LIMIT_PULLBACK, limit_price=69_400.0)
        fill = _BROKER.fill_entry(decision)
        res = build_position(fill, decision)
        assert not res.ok and res.reject == PositionBuildReject.STOP_AT_OR_ABOVE_FILL

    def test_missing_stop_loss_is_rejected(self):
        # ENTER_* always carry a stop (entry schema enforces it), so the guard defends against a
        # non-entering, stopless decision reaching the factory -- WATCH_TRIGGER legitimately has none.
        stopless = _decision(action=EntryAction.WATCH_TRIGGER, qty=0, stop_loss=None, reason="watch")
        res = build_position(_fill(), stopless)
        assert not res.ok and res.reject == PositionBuildReject.MISSING_STOP_LOSS

    def test_nonfinite_fill_price_is_rejected(self):
        res = build_position(_fill(fill_price=float("nan")), _decision())
        assert not res.ok and res.reject == PositionBuildReject.NONFINITE_INPUT

    def test_sell_fill_is_rejected(self):
        res = build_position(_fill(side=Side.SELL), _decision())
        assert not res.ok and res.reject == PositionBuildReject.NOT_A_BUY_FILL

    def test_construction_error_is_caught_not_raised(self):
        # qty=0 violates Position(qty_initial>=1); the guard must surface it, not crash (R-1)
        res = build_position(_fill(qty=0), _decision())
        assert not res.ok and res.reject == PositionBuildReject.CONSTRUCTION_ERROR


# --------------------------------------------------------------------------- #
# position factory: M-2/T-2 stamp propagation (alpha C2 · shadow-live parity)
# --------------------------------------------------------------------------- #

class TestPositionFactoryStamps:
    def test_atr_target_propagate_to_position(self):
        # live decision now stamps atr_at_entry/target_at_entry; the factory must hand them to the
        # Position (so the shared manage layer evaluates chandelier trail + target-anchor TP1 on live).
        decision = _decision(atr_at_entry=1_000.0, target_at_entry=80_000.0)
        res = build_position(_fill(), decision)
        assert res.ok
        assert res.position.atr_at_entry == 1_000.0
        assert res.position.target_at_entry == 80_000.0

    def test_absent_stamps_yield_none_positions_byte_parity(self):
        # decision without the stamps (default None) -> Position carries None -> fixed-R / r_multiple
        # fallback, byte-identical to the pre-parity behavior (no fabricated anchor).
        res = build_position(_fill(), _decision())
        assert res.ok
        assert res.position.atr_at_entry is None
        assert res.position.target_at_entry is None

    def test_stamped_atr_trail_never_below_fixed_r(self):
        # Safety property of the parity wiring: the atr_at_entry carried onto the Position, fed into the
        # runner trail with a chandelier mult, can only move the stop the SAME or TIGHTER than the pure
        # fixed-R trail — never looser (max-combine + raise_only). Confirms the live wiring cannot lower
        # a stop (raise-only invariant), the red line for this change.
        res = build_position(_fill(), _decision(atr_at_entry=1_000.0))
        pos = res.position
        high_water = pos.entry_price + 5_000.0  # ran up 5k above entry
        fixed = trail_stop(pos.current_stop, high_water, pos.per_share_risk, 1.0)
        combined = trail_stop(
            pos.current_stop, high_water, pos.per_share_risk, 1.0,
            atr_entry=pos.atr_at_entry, chandelier_mult=3.0,
        )
        assert combined >= fixed  # chandelier only tightens (raises) or matches — never looser
        assert combined >= pos.current_stop  # raise-only: never below the current stop
