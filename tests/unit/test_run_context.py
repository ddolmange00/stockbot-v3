"""Tests for run provenance context (v3_trader/runtime/run_context.py)."""
from __future__ import annotations

import pytest

from engine.orchestration.runtime.run_context import (
    RunContextError,
    RunSource,
    account_fingerprint,
    build_run_context,
)
from engine.orchestration.runtime.run_mode import RunMode, RunModeError, make_run_id

RID = make_run_id(RunMode.PAPER, "20260529T060000Z", "ab12")
ACCT = "12345678"


def _ctx(**kw):
    base = {"run_id": RID, "broker": "kis_paper", "account_no": ACCT,
            "market": "KR", "source": RunSource.ORCHESTRATOR}
    base.update(kw)
    return build_run_context(**base)


def test_build_ok_and_to_dict():
    ctx = _ctx()
    assert ctx.mode is RunMode.PAPER          # derived from run_id, not passed
    assert ctx.broker == "kis_paper"
    assert ctx.market == "KR"
    assert ctx.source is RunSource.ORCHESTRATOR
    d = ctx.to_dict()
    assert d["run_id"] == RID
    assert d["mode"] == "paper"
    assert d["source"] == "orchestrator"
    assert d["account_hash"] == account_fingerprint(ACCT)


def test_account_never_stored_raw():
    ctx = _ctx()
    assert ACCT not in ctx.account_hash
    assert ACCT not in str(ctx.to_dict())
    assert len(ctx.account_hash) == 12


def test_fingerprint_stable_and_distinct():
    assert account_fingerprint(ACCT) == account_fingerprint(ACCT)
    assert account_fingerprint(ACCT) != account_fingerprint("87654321")


def test_fingerprint_rejects_blank():
    with pytest.raises(RunContextError):
        account_fingerprint("   ")


def test_mode_derived_from_run_id():
    cf_rid = make_run_id(RunMode.COUNTERFACTUAL, "20260529T060000Z", "x9")
    ctx = _ctx(run_id=cf_rid, source=RunSource.COUNTERFACTUAL)
    assert ctx.mode is RunMode.COUNTERFACTUAL


def test_unstamped_run_id_rejected():
    with pytest.raises(RunModeError):  # from mode_of_run_id
        _ctx(run_id="bare-id")


def test_unknown_broker_rejected():
    with pytest.raises(RunContextError):
        _ctx(broker="kis_prod")  # Phase 6, not allowed in 5D


def test_unknown_market_rejected():
    with pytest.raises(RunContextError):
        _ctx(market="JP")


def test_source_must_be_enum():
    with pytest.raises(RunContextError):
        _ctx(source="orchestrator")  # raw string, not RunSource


def test_with_source_preserves_run_identity():
    ctx = _ctx()
    exit_ctx = ctx.with_source(RunSource.EXIT_MANAGER)
    assert exit_ctx.source is RunSource.EXIT_MANAGER
    assert exit_ctx.run_id == ctx.run_id
    assert exit_ctx.account_hash == ctx.account_hash
    assert exit_ctx.mode is ctx.mode
