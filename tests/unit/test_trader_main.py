"""Tests for trade.infra.runtime.main -- the scenario-queue intake boot slice (S4-6c1).

run_once is read-only over the scenario queue and writes only the audit log into tmp_path;
shared/ is never touched. The notifier is disabled (no credentials) so no network is hit.
"""
from __future__ import annotations

from datetime import UTC, datetime

import pytest

from stockbot.app.runtime.main import (
    expected_trading_date,
    parse_markets,
    run_once,
)
from stockbot.scenario.scenario_intake import candidate_to_scenario
from stockbot.scenario.scenario_queue import ScenarioQueueStore
from stockbot.shared.contracts.candidate_schema import (
    CandidateItem,
    EngineFamilyScores,
    KeyLevels,
)
from stockbot.shared.utils.atomic_json import read_jsonl
from stockbot.shared.utils.env_loader import BootGuardError
from stockbot.shared.utils.time_utils import market_trading_date
from stockbot.surface.telegram.notifier import TelegramNotifier

_TODAY = "2026-05-29"
_NOW = datetime(2026, 5, 29, 4, 0, 0, tzinfo=UTC)


def _disabled_notifier() -> TelegramNotifier:
    return TelegramNotifier(None, None)  # no credentials -> disabled, never hits network


def _item(sym: str = "005930") -> CandidateItem:
    # A schema-valid, scenario-holding candidate so candidate_to_scenario yields a record.
    return CandidateItem(
        symbol=sym, rank=1, context_score=80.0, intraday_potential_score=70.0,
        swing_context_score=60.0, candidate_types=("INTRADAY_MOMENTUM",),
        engine_family_scores=EngineFamilyScores(), allowed_playbooks=("INTRADAY_ORB",),
        key_levels=KeyLevels(), activation_required=(), risk_flags=(), engine_votes=(),
        scenario_entry=100.0, scenario_stop=90.0, scenario_target=130.0,
    )


def _seed_queue(store: ScenarioQueueStore, *symbols: str) -> None:
    for sym in symbols:
        rec = candidate_to_scenario(_item(sym))
        assert rec is not None
        store.enqueue(rec, now=_NOW)


# --------------------------------------------------------------------------- #
# parse_markets (seam ① env binding)
# --------------------------------------------------------------------------- #

@pytest.mark.parametrize("raw", [None, "", "   "])
def test_parse_markets_blank_is_none(raw):
    assert parse_markets(raw) is None


def test_parse_markets_single():
    assert parse_markets("KR") == frozenset({"KR"})


def test_parse_markets_lowercase_and_multi():
    assert parse_markets("kr, us") == frozenset({"KR", "US"})


def test_parse_markets_unknown_fails_boot():
    with pytest.raises(BootGuardError, match="unknown markets"):
        parse_markets("KR,XYZ")


# --------------------------------------------------------------------------- #
# expected_trading_date -- market-local date (the KR premarket fix)
# --------------------------------------------------------------------------- #

def test_expected_trading_date_single_market_uses_local_tz():
    # KR-only -> KST date, not UTC
    assert expected_trading_date(frozenset({"KR"})) == market_trading_date("KR")


def test_expected_trading_date_none_falls_back_to_utc(caplog):
    from stockbot.shared.utils.time_utils import trading_date_str
    with caplog.at_level("WARNING"):
        assert expected_trading_date(None) == trading_date_str()
    assert "trading_date_utc_fallback" in caplog.text


def test_expected_trading_date_multi_market_falls_back_to_utc():
    from stockbot.shared.utils.time_utils import trading_date_str
    assert expected_trading_date(frozenset({"KR", "US"})) == trading_date_str()


# --------------------------------------------------------------------------- #
# run_once (scenario-queue intake)
# --------------------------------------------------------------------------- #

def test_run_once_summarizes_queue_and_audit_logs(tmp_path):
    store = ScenarioQueueStore(tmp_path / "scenario_queue.json")
    _seed_queue(store, "005930", "000660")
    log_path = tmp_path / "logs" / "scenario_intake_log.jsonl"

    summary = run_once(
        store=store, notifier=_disabled_notifier(), import_log_path=log_path,
    )

    assert summary.scenarios == 2
    assert sorted(summary.symbols) == ["000660", "005930"]
    records = read_jsonl(log_path)
    assert len(records) == 1
    assert records[0]["scenarios"] == 2
    assert sorted(records[0]["symbols"]) == ["000660", "005930"]


def test_run_once_empty_queue_is_empty_pass(tmp_path):
    store = ScenarioQueueStore(tmp_path / "scenario_queue.json")
    log_path = tmp_path / "logs" / "import.jsonl"
    summary = run_once(
        store=store, notifier=_disabled_notifier(), import_log_path=log_path,
    )
    assert summary.scenarios == 0 and summary.symbols == ()
    assert len(read_jsonl(log_path)) == 1  # an empty pass is still audited


def test_run_once_appends_across_passes(tmp_path):
    store = ScenarioQueueStore(tmp_path / "scenario_queue.json")
    _seed_queue(store, "005930")
    log_path = tmp_path / "logs" / "import.jsonl"
    kw = {"store": store, "notifier": _disabled_notifier(), "import_log_path": log_path}
    run_once(**kw)
    run_once(**kw)
    assert len(read_jsonl(log_path)) == 2  # append-only


def test_run_once_audit_record_is_compact_and_secret_free(tmp_path):
    store = ScenarioQueueStore(tmp_path / "scenario_queue.json")
    _seed_queue(store, "005930")
    summary = run_once(
        store=store, notifier=_disabled_notifier(), import_log_path=tmp_path / "l.jsonl",
    )
    rec = summary.to_dict()
    assert set(rec.keys()) == {"reloaded_at_utc", "scenarios", "symbols"}
