"""Tests for the read-only live observe loop (v3_trader/runtime/observe_loop.py).

Drives observe_once / run_observe_loop against a MockTransport that serves the real
KIS paper endpoints (token / balance / price / orderbook). The balance fixture is the
live-confirmed 빙그레 (005180) 1-share holding. Invariants under test: the observe pass
submits NO orders, quarantines the manual external position, and dry-runs the real
activation + watcher path on live prices without ordering.
"""
from __future__ import annotations

import json
from pathlib import Path

import httpx
import pytest

from common.contracts.candidate_schema import (
    CandidateItem,
    EngineFamilyScores,
    KeyLevels,
)
from common.utils.env_loader import Settings
from v3_trader.execution.kis_auth import KisAuthError
from v3_trader.execution.kis_order_records import BalanceParseError
from v3_trader.execution.position_ownership import OwnershipStatus
from v3_trader.runtime.live_boot import build_live_runtime
from v3_trader.runtime.observe_loop import (
    build_observe_runtime,
    observe_once,
    run_observe_loop,
)

PAPER_URL = "https://openapivts.koreainvestment.com:29443"
NOW = "2026-05-29T06:00:00+00:00"
ACCT = "12345678"
BINGGRAE = "005180"

_FIXTURES = Path(__file__).resolve().parents[1] / "fixtures" / "kis"

_PRICE = {
    "rt_cd": "0",
    "output": {
        "stck_prpr": "72600", "wghn_avrg_stck_prc": "72500",
        "stck_hgpr": "73000", "stck_lwpr": "72000", "acml_vol": "1000000",
    },
}
_BOOK = {"rt_cd": "0", "output1": {"bidp1": "72500", "askp1": "72600"}}


def _balance_fixture() -> dict:
    return json.loads((_FIXTURES / "inquire_balance_with_holding.json").read_text())


def _candidate(symbol: str = "000660", *, orb_high: float = 72000.0) -> CandidateItem:
    """An INTRADAY_ORB candidate. orb_high below the live price (72600) makes the watcher
    fire IMMEDIATE; above it leaves the watcher in WATCH. rvol_confirm is the only
    activation gate (and has no live producer, so activation stays unmet)."""
    return CandidateItem(
        symbol=symbol, rank=1, context_score=80.0, intraday_potential_score=70.0,
        swing_context_score=60.0, candidate_types=("INTRADAY_MOMENTUM",),
        engine_family_scores=EngineFamilyScores(liquidity=90.0),
        allowed_playbooks=("INTRADAY_ORB",),
        key_levels=KeyLevels(orb_high=orb_high, support=70000.0, resistance=80000.0),
        activation_required=("rvol_confirm",), risk_flags=(), engine_votes=(),
    )


def _settings(tmp_path, **overrides):
    base = {
        "KIS_ENV": "paper", "KIS_BASE_URL": PAPER_URL,
        "KIS_APP_KEY": "k" * 36, "KIS_APP_SECRET": "s" * 180,
        "KIS_ACCOUNT_NO": ACCT, "KIS_ACCOUNT_PD": "01", "ENABLE_TRADING": "false",
        "SHARED_STATE_DIR": str(tmp_path / "state"),
        "SHARED_LOG_DIR": str(tmp_path / "logs"),
    }
    base.update(overrides)
    return Settings({k: v for k, v in base.items() if v is not None}, "test")


def _router(*, balance=None, price=None, book=None, token_status=200):
    balance = balance if balance is not None else _balance_fixture()
    price = price if price is not None else _PRICE
    book = book if book is not None else _BOOK

    def handler(request: httpx.Request) -> httpx.Response:
        path = request.url.path
        if path == "/oauth2/tokenP":
            if token_status != 200:
                return httpx.Response(token_status, json={"msg_cd": "EGW00133"})
            return httpx.Response(200, json={"access_token": "t", "expires_in": 86400})
        if "inquire-balance" in path:
            return httpx.Response(200, json=balance)
        if "inquire-price" in path:
            return httpx.Response(200, json=price)
        if "inquire-asking-price" in path:
            return httpx.Response(200, json=book)
        return httpx.Response(404, json={"rt_cd": "1", "msg_cd": "?"})  # pragma: no cover

    return httpx.MockTransport(handler)


def _runtime(tmp_path, transport, **overrides):
    http = httpx.Client(transport=transport)
    rt = build_live_runtime(
        _settings(tmp_path, **overrides), now_iso=NOW, nonce="ab12", http=http
    )
    return rt, http


# --------------------------- kospi regime (slice 3) ---------------------------


def test_observe_default_no_kospi_regime(tmp_path):
    """Default observe leaves the regime off (None) — tests/order-loop path unchanged."""
    rt, http = _runtime(tmp_path, _router())
    with http:
        obs = build_observe_runtime(rt)
    assert obs.kospi_regime_feed is None


def test_observe_enable_kospi_regime_creates_feed(tmp_path):
    """observe's main() opts in (order-free -> safe) so the dry-run evaluates kospi_trend_ok."""
    rt, http = _runtime(tmp_path, _router())
    with http:
        obs = build_observe_runtime(rt, enable_kospi_regime=True)
    assert obs.kospi_regime_feed is not None


# --------------------------- observe_once ---------------------------


def test_observe_pass_reads_holding_and_quarantines_external(tmp_path):
    rt, http = _runtime(tmp_path, _router())
    with http:
        obs = build_observe_runtime(rt)
        report = observe_once(rt, obs, candidates=[_candidate()])

    assert report.auth_ok is True
    assert report.orders_submitted == 0
    # the live-confirmed 빙그레 holding parsed
    assert [h.symbol for h in report.holdings] == [BINGGRAE]
    assert report.holdings[0].qty == 1
    assert report.holdings[0].avg_price == pytest.approx(72600.0)
    # no bot orders -> 빙그레 is EXTERNAL and quarantined
    assert report.ownership.external_symbols == frozenset({BINGGRAE})
    classes = {c.symbol: c.status for c in report.ownership.classifications}
    assert classes[BINGGRAE] is OwnershipStatus.EXTERNAL


def test_observe_no_local_orders_reconciles_clean(tmp_path):
    rt, http = _runtime(tmp_path, _router())
    with http:
        obs = build_observe_runtime(rt)
        report = observe_once(rt, obs, candidates=[_candidate()])
    # empty OSM -> no per-order views -> reconciler sweep is benign/empty
    assert report.reconcile_findings == ()
    assert report.blocked_symbols == frozenset()


def test_observe_snapshots_held_and_candidate(tmp_path):
    rt, http = _runtime(tmp_path, _router())
    with http:
        obs = build_observe_runtime(rt)
        report = observe_once(rt, obs, candidates=[_candidate()])
    # both the held symbol and the candidate get a live snapshot
    assert set(report.snapshots) == {BINGGRAE, "000660"}
    snap = report.snapshots[BINGGRAE]
    assert snap is not None and snap.price == pytest.approx(72600.0)
    assert snap.bid == pytest.approx(72500.0) and snap.ask == pytest.approx(72600.0)


def test_observe_gate_allows_clean_candidate(tmp_path):
    rt, http = _runtime(tmp_path, _router())
    with http:
        obs = build_observe_runtime(rt)
        report = observe_once(rt, obs, candidates=[_candidate()])
    decision = report.gate_decisions["000660"]
    assert decision.allowed is True
    assert decision.reasons == ()


def test_observe_gate_blocks_external_candidate(tmp_path):
    # a candidate that is ALSO the manual holding must be blocked (quarantine)
    rt, http = _runtime(tmp_path, _router())
    with http:
        obs = build_observe_runtime(rt)
        report = observe_once(rt, obs, candidates=[_candidate(BINGGRAE)])
    decision = report.gate_decisions[BINGGRAE]
    assert decision.allowed is False
    assert "external_position" in decision.reasons


def test_observe_gate_blocks_on_kill_switch(tmp_path):
    rt, http = _runtime(tmp_path, _router())
    with http:
        obs = build_observe_runtime(rt)
        report = observe_once(
            rt, obs, candidates=[_candidate()], kill_switch_active=True
        )
    decision = report.gate_decisions["000660"]
    assert decision.allowed is False
    assert "kill_switch_active" in decision.reasons


def test_observe_gate_blocks_on_protective_blocked(tmp_path):
    rt, http = _runtime(tmp_path, _router())
    with http:
        obs = build_observe_runtime(rt)
        report = observe_once(
            rt, obs, candidates=[_candidate()], protective_blocked=["000660"]
        )
    decision = report.gate_decisions["000660"]
    assert decision.allowed is False
    assert "symbol_blocked" in decision.reasons
    assert "000660" in report.blocked_symbols


# --------------------------- entry dry-run ---------------------------


def test_entry_dry_run_evaluates_activation_and_watcher(tmp_path):
    rt, http = _runtime(tmp_path, _router())
    with http:
        obs = build_observe_runtime(rt)
        # orb_high below the live price -> the watcher fires IMMEDIATE on real data
        report = observe_once(rt, obs, candidates=[_candidate(orb_high=72000.0)])
    row = report.entry_evals["000660"]
    assert row.trigger_intent == "immediate"            # watcher fired on live price
    assert row.activated is False                       # no live rvol producer -> not activated
    assert "rvol_confirm" in row.unmet                  # the honest blocker surfaces
    assert row.gate_allowed is True
    assert row.would_trigger is False                   # precursors NOT all aligned (activation)


def test_entry_dry_run_watch_when_price_below_trigger(tmp_path):
    rt, http = _runtime(tmp_path, _router())
    with http:
        obs = build_observe_runtime(rt)
        # orb_high above the live price (72600) -> watcher stays in WATCH
        report = observe_once(rt, obs, candidates=[_candidate(orb_high=73000.0)])
    assert report.entry_evals["000660"].trigger_intent == "watch"


def test_entry_dry_run_skipped_when_no_snapshot(tmp_path):
    # price endpoint returns an empty output -> feed yields no snapshot -> dry-run skipped
    rt, http = _runtime(tmp_path, _router(price={"rt_cd": "0", "output": {}}))
    with http:
        obs = build_observe_runtime(rt)
        report = observe_once(rt, obs, candidates=[_candidate()])
    assert report.snapshots["000660"] is None
    assert "000660" not in report.entry_evals


def test_entry_dry_run_in_redacted_summary(tmp_path):
    rt, http = _runtime(tmp_path, _router())
    with http:
        obs = build_observe_runtime(rt)
        report = observe_once(rt, obs, candidates=[_candidate()])
    red = report.redacted()
    assert "entry_evals" in red
    assert "000660" in red["entry_evals"]


# --------------------------- fail-fast / fail-loud ---------------------------


def test_observe_auth_failure_is_fail_fast(tmp_path):
    rt, http = _runtime(tmp_path, _router(token_status=500))
    with http, pytest.raises(KisAuthError):
        obs = build_observe_runtime(rt)
        observe_once(rt, obs, candidates=[_candidate()])


def test_observe_unparseable_balance_is_fail_loud(tmp_path):
    bad = _balance_fixture()
    bad["output1"][0]["pchs_avg_pric"] = "-nan"  # undefined avg -> must not default to 0
    rt, http = _runtime(tmp_path, _router(balance=bad))
    with http, pytest.raises(BalanceParseError):
        obs = build_observe_runtime(rt)
        observe_once(rt, obs, candidates=[_candidate()])


# --------------------------- structural / loop ---------------------------


def test_observe_runtime_has_no_order_path(tmp_path):
    rt, http = _runtime(tmp_path, _router())
    with http:
        obs = build_observe_runtime(rt)
    # the read-only client must expose no state-changing order methods (structural 0-order)
    for forbidden in ("submit_buy", "submit_sell", "cancel", "replace", "order_cash"):
        assert not hasattr(obs.client, forbidden)


def test_observe_redacted_has_no_secret(tmp_path):
    rt, http = _runtime(tmp_path, _router())
    with http:
        obs = build_observe_runtime(rt)
        report = observe_once(rt, obs, candidates=[_candidate()])
    blob = str(report.redacted())
    assert rt.config.app_key not in blob
    assert rt.config.app_secret not in blob
    assert ACCT not in blob
    assert rt.run_id in blob


def test_run_observe_loop_bounded_passes(tmp_path):
    rt, http = _runtime(tmp_path, _router())
    sleeps: list[float] = []
    with http:
        obs = build_observe_runtime(rt)
        reports = run_observe_loop(
            rt, obs, candidates=[_candidate()],
            max_passes=2, interval_sec=3.0, sleep_fn=sleeps.append,
        )
    assert len(reports) == 2
    assert all(r.orders_submitted == 0 for r in reports)
    # sleeps between passes only (not after the last)
    assert sleeps == [3.0]


def test_run_observe_loop_rereads_kill_switch(tmp_path):
    rt, http = _runtime(tmp_path, _router())
    flips = iter([False, True])
    with http:
        obs = build_observe_runtime(rt)
        reports = run_observe_loop(
            rt, obs, candidates=[_candidate()],
            kill_switch_active=lambda: next(flips),
            max_passes=2, sleep_fn=lambda _s: None,
        )
    assert reports[0].gate_decisions["000660"].allowed is True
    assert reports[1].gate_decisions["000660"].allowed is False
