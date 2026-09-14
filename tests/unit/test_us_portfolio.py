"""US/USD research portfolio jobs remain isolated and have no execution authority."""
from __future__ import annotations

import json

import pytest

from stockbot.portfolio.us_portfolio import (
    UsExitThesis,
    UsPortfolioError,
    UsPortfolioJobStatus,
    drain_us_portfolio_jobs,
    load_us_portfolio,
    submit_us_portfolio_job,
    us_portfolio_state,
)


def _thesis() -> UsExitThesis:
    return UsExitThesis(
        target_price_usd=245.0,
        target_action="TRIM_HALF",
        thesis_note="earnings acceleration with liquid breakout",
        invalidation_note="guidance cut or daily structure failure",
        review_horizon_days=20,
    )


def test_admission_is_exact_revision_usd_and_orderless(tmp_path):
    state, observe, ledger = tmp_path / "state", tmp_path / "observe", tmp_path / "ledger"
    job = submit_us_portfolio_job(
        state, kind="ADMIT", symbol="AAPL", analysis_revision="us-rev-1",
        exit_thesis=_thesis(),
    )

    processed = drain_us_portfolio_jobs(
        state, observe, ledger,
        analysis_revision_exists=lambda _root, symbol, revision: (
            symbol == "AAPL" and revision == "us-rev-1"
        ),
    )

    assert processed[0].status is UsPortfolioJobStatus.SUCCEEDED
    target = load_us_portfolio(ledger)["targets"][0]
    assert target["market"] == "US" and target["currency"] == "USD"
    assert target["analysis_revision"] == "us-rev-1"
    assert target["exit_thesis"]["target_price_usd"] == 245.0
    state_view = us_portfolio_state(state, ledger)
    assert state_view["execution_authority"] == "NONE"
    assert state_view["order_calls"] == 0
    assert not any("order" in key.lower() for key in target)
    assert json.loads(
        next((state / "portfolio_admission_jobs").glob("*.json")).read_text(encoding="utf-8")
    )["request_id"] == job.request_id


def test_missing_exact_revision_fails_without_creating_target(tmp_path):
    state, observe, ledger = tmp_path / "state", tmp_path / "observe", tmp_path / "ledger"
    submit_us_portfolio_job(
        state, kind="ADMIT", symbol="TSLA", analysis_revision="stale", exit_thesis=_thesis(),
    )

    processed = drain_us_portfolio_jobs(
        state, observe, ledger,
        analysis_revision_exists=lambda _root, _symbol, _revision: False,
    )

    assert processed[0].status is UsPortfolioJobStatus.FAILED
    assert "exact US CompanyAnalysis revision" in (processed[0].detail or "")
    assert load_us_portfolio(ledger)["targets"] == []


def test_us_thesis_rejects_krw_field():
    with pytest.raises(UsPortfolioError, match="unknown fields"):
        UsExitThesis.from_dict({
            "target_price_krw": 100_000,
            "target_action": "EXIT_ALL",
            "thesis_note": "wrong currency",
            "invalidation_note": "wrong currency",
        })


def test_retarget_and_remove_preserve_market_partition(tmp_path):
    state, observe, ledger = tmp_path / "state", tmp_path / "observe", tmp_path / "ledger"

    def exists(_root, _symbol, _revision):
        return True
    submit_us_portfolio_job(
        state, kind="ADMIT", symbol="NVDA", analysis_revision="r1", exit_thesis=_thesis(),
    )
    drain_us_portfolio_jobs(state, observe, ledger, analysis_revision_exists=exists)
    submit_us_portfolio_job(
        state, kind="RETARGET", symbol="NVDA", target_weight_frac=0.03,
        reason_codes=("OWNER_REDUCE",),
    )
    drain_us_portfolio_jobs(state, observe, ledger, analysis_revision_exists=exists)
    assert load_us_portfolio(ledger)["targets"][0]["target_weight_frac"] == 0.03

    submit_us_portfolio_job(
        state, kind="REMOVE", symbol="NVDA", reason_codes=("OWNER_REMOVE",),
    )
    drain_us_portfolio_jobs(state, observe, ledger, analysis_revision_exists=exists)
    assert load_us_portfolio(ledger)["targets"] == []
