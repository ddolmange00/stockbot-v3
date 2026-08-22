from __future__ import annotations

import pytest
from trade.infra.signal_scorecard_store import SignalScorecardStore, wilson95


def test_future_close_cannot_settle_before_target_session(tmp_path) -> None:
    store = SignalScorecardStore(tmp_path / "scorecard.sqlite3")
    store.record_signal(
        signal_id="s1",
        issued_session="20260821",
        direction="LONG",
        reference_price=100.0,
        horizon_sessions=3,
        policy_version="p1",
    )
    store.settle_due_signals({"20260822": 110.0})

    assert store.get("s1")["outcome_status"] == "PENDING"


def test_summary_counts_one_signal_not_partial_fills(tmp_path) -> None:
    path = tmp_path / "scorecard.sqlite3"
    store = SignalScorecardStore(path)
    store.record_signal(
        signal_id="s1",
        issued_session="20260821",
        direction="LONG",
        reference_price=100.0,
        horizon_sessions=1,
        policy_version="p1",
    )
    store.settle_due_signals({"20260822": 101.0})
    store.settle_due_signals({"20260822": 101.0})

    summary = SignalScorecardStore(path).summarize("p1", 1)
    assert summary["n"] == 1
    assert summary["pending_n"] == 0
    assert summary["hit_rate"] == 1.0
    assert summary["wilson95_low"] == wilson95(1, 1)[0]


def test_signal_identity_is_immutable(tmp_path) -> None:
    store = SignalScorecardStore(tmp_path / "scorecard.sqlite3")
    kwargs = {
        "signal_id": "s1",
        "issued_session": "20260821",
        "direction": "LONG",
        "reference_price": 100.0,
        "horizon_sessions": 1,
        "policy_version": "p1",
    }
    store.record_signal(**kwargs)
    store.record_signal(**kwargs)

    with pytest.raises(ValueError, match="immutable signal conflict"):
        store.record_signal(**{**kwargs, "reference_price": 101.0})
