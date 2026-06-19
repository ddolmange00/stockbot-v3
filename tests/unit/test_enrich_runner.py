"""Golden tests for run_enrichers (U2) — byte-identical to the prior inline if-chain.

Each enrich_* is patched to return a single marker == its toggle name, so the resulting ``votes``
list is exactly the toggle names of the enrichers that ran, IN TABLE ORDER. That lets us assert the
gates (toggle / intraday-cap / provider-presence / news_now / factor-OR) and the order and the
partial-failure semantics precisely.
"""
from __future__ import annotations

from datetime import datetime

import pytest

from v3_discord.scanner.engine_registry import EngineToggleConfig
from v3_discord.scanner.pipeline import enrich_runner
from v3_discord.scanner.pipeline.enrich_runner import (
    ENRICH_RUNNERS,
    EnrichContext,
    run_enrichers,
)

# enrich function name → the toggle name its table row uses (function name ≠ toggle name for several)
_FN_TO_TOGGLE = {
    "enrich_supply_short": "supply_short",
    "enrich_news": "news_velocity",
    "enrich_intraday": "intraday_signals",
    "enrich_obi": "order_book_imbalance",
    "enrich_broker_flow": "broker_flow",
    "enrich_foreign_member": "foreign_member",
    "enrich_sector": "sector_rs",
    "enrich_rs_rating": "rs_rating",
    "enrich_factor_momentum": "factor_momentum",
    "enrich_fundamentals": "fundamentals",
    "enrich_disclosure": "dart_disclosure",
    "enrich_credit_balance": "credit_balance",
}

_TABLE_ORDER = [name for name, _capped, _run in ENRICH_RUNNERS]


def _patch_all(monkeypatch) -> None:
    """Every enrich_* returns [<its toggle name>] (late-bound global lookup → monkeypatchable)."""
    for fn, toggle in _FN_TO_TOGGLE.items():
        monkeypatch.setattr(enrich_runner, fn, (lambda t: lambda *a, **k: [t])(toggle))


def _ctx(**over) -> EnrichContext:
    base = {
        "symbol": "005930", "trading_date": "20260605", "news_now": datetime(2026, 6, 5, 9, 0),
        "intraday_eligible": True, "supply": "P", "short": "P", "news": "P", "intraday": "P",
        "order_book": "P", "broker": "P", "foreign_member": "P", "sector_rs": "P", "rs_rating": "P",
        "residual_momentum": "P", "dynamic_momentum": "P", "fundamentals": "P", "disclosure": "P",
        "credit": "P",
    }
    base.update(over)
    return EnrichContext(**base)


def test_all_enabled_runs_every_enricher_in_table_order(monkeypatch) -> None:
    _patch_all(monkeypatch)
    votes: list = []
    run_enrichers(votes, _ctx(), None)
    assert votes == _TABLE_ORDER  # all 12, in declared order


def test_toggle_disables_named_enrichers(monkeypatch) -> None:
    _patch_all(monkeypatch)
    votes: list = []
    run_enrichers(votes, _ctx(), EngineToggleConfig(disabled=frozenset({"sector_rs", "news_velocity"})))
    assert votes == [n for n in _TABLE_ORDER if n not in {"sector_rs", "news_velocity"}]


def test_intraday_cap_gates_the_intraday_family(monkeypatch) -> None:
    _patch_all(monkeypatch)
    capped = {name for name, capped, _ in ENRICH_RUNNERS if capped}
    assert capped == {"intraday_signals", "order_book_imbalance", "broker_flow", "foreign_member"}
    votes: list = []
    run_enrichers(votes, _ctx(intraday_eligible=False), None)
    assert votes == [n for n in _TABLE_ORDER if n not in capped]


def test_absent_provider_skips_that_enricher_but_supply_short_has_no_gate(monkeypatch) -> None:
    _patch_all(monkeypatch)
    votes: list = []
    run_enrichers(votes, _ctx(sector_rs=None, credit=None), None)
    assert "sector_rs" not in votes and "credit_balance" not in votes
    # supply_short is the ONE branch with no provider-presence gate (enrich_supply_short handles None)
    votes2: list = []
    run_enrichers(votes2, _ctx(supply=None, short=None), None)
    assert "supply_short" in votes2


def test_news_requires_news_now(monkeypatch) -> None:
    _patch_all(monkeypatch)
    votes: list = []
    run_enrichers(votes, _ctx(news_now=None), None)
    assert "news_velocity" not in votes


def test_factor_momentum_or_gate(monkeypatch) -> None:
    _patch_all(monkeypatch)
    votes: list = []
    run_enrichers(votes, _ctx(residual_momentum=None), None)  # dynamic still set → runs
    assert "factor_momentum" in votes
    votes2: list = []
    run_enrichers(votes2, _ctx(residual_momentum=None, dynamic_momentum=None), None)  # both None → skip
    assert "factor_momentum" not in votes2


def test_partial_failure_keeps_votes_accumulated_before_it(monkeypatch) -> None:
    """A raising enricher does NOT lose the votes added before it — run_enrichers extends in place,
    so the caller's soft-enrichment try/except (in run_scan) keeps them (original behavior)."""
    _patch_all(monkeypatch)

    def _boom(*a, **k):
        raise RuntimeError("boom")

    monkeypatch.setattr(enrich_runner, "enrich_intraday", _boom)  # 3rd row
    votes: list = []
    with pytest.raises(RuntimeError):
        run_enrichers(votes, _ctx(), None)
    # supply_short (1st) + news_velocity (2nd) ran before intraday_signals (3rd) → kept
    assert votes == ["supply_short", "news_velocity"]
