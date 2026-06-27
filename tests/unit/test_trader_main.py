"""Tests for v3_trader.main -- the candidate-intake boot slice.

run_once is read-only over a tmp candidates dir and writes only the audit log into tmp_path;
shared/ is never touched. The notifier is disabled (no credentials) so no network is hit.
"""
from __future__ import annotations

import pytest

from engine.orchestration.runtime.main import (
    _import_log_record,
    expected_trading_date,
    parse_markets,
    run_once,
)
from engine.shared.contracts.candidate_schema import (
    SCHEMA_VERSION,
    CandidateFile,
    CandidateItem,
    DataQuality,
    EngineFamilyScores,
    KeyLevels,
)
from engine.shared.utils.atomic_json import read_jsonl, write_json
from engine.shared.utils.env_loader import BootGuardError
from engine.shared.utils.time_utils import market_trading_date
from out_telegram.alerts import TelegramNotifier

_TODAY = "2026-05-29"


def _disabled_notifier() -> TelegramNotifier:
    return TelegramNotifier(None, None)  # no credentials -> disabled, never hits network


def _item(sym: str = "005930") -> CandidateItem:
    return CandidateItem(
        symbol=sym, rank=1, context_score=80.0, intraday_potential_score=70.0,
        swing_context_score=60.0, candidate_types=("INTRADAY_MOMENTUM",),
        engine_family_scores=EngineFamilyScores(), allowed_playbooks=(),
        key_levels=KeyLevels(), activation_required=(), risk_flags=(), engine_votes=(),
    )


def _cf(market: str = "KR") -> CandidateFile:
    return CandidateFile(
        schema_version=SCHEMA_VERSION, trading_date=_TODAY, market=market,
        scan_mode="INTRADAY", created_at_utc="2026-05-29T00:00:00+00:00",
        expires_at="2999-01-01T00:00:00+00:00",
        data_quality=DataQuality(status="OK", provider="test"),
        candidates=(_item(),),
    )


def _write(dir_, cf):
    write_json(dir_ / f"{cf.market}_{cf.scan_mode}_{cf.trading_date}.json", cf.to_dict())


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
    from engine.shared.utils.time_utils import trading_date_str
    with caplog.at_level("WARNING"):
        assert expected_trading_date(None) == trading_date_str()
    assert "trading_date_utc_fallback" in caplog.text


def test_expected_trading_date_multi_market_falls_back_to_utc():
    from engine.shared.utils.time_utils import trading_date_str
    assert expected_trading_date(frozenset({"KR", "US"})) == trading_date_str()


# --------------------------------------------------------------------------- #
# run_once
# --------------------------------------------------------------------------- #

def test_run_once_accepts_and_audit_logs(tmp_path):
    cdir = tmp_path / "candidates"
    cdir.mkdir()
    _write(cdir, _cf("KR"))
    log_path = tmp_path / "logs" / "candidate_import_log.jsonl"

    report = run_once(
        candidates_dir=cdir, markets=frozenset({"KR"}),
        notifier=_disabled_notifier(), import_log_path=log_path, today=_TODAY,
    )

    assert len(report.accepted) == 1
    records = read_jsonl(log_path)
    assert len(records) == 1
    assert records[0]["accepted"][0]["market"] == "KR"
    assert records[0]["accepted"][0]["symbols"] == ["005930"]


def test_run_once_market_filter_skips_other_market(tmp_path):
    cdir = tmp_path / "candidates"
    cdir.mkdir()
    _write(cdir, _cf("US"))
    log_path = tmp_path / "logs" / "import.jsonl"

    report = run_once(
        candidates_dir=cdir, markets=frozenset({"KR"}),
        notifier=_disabled_notifier(), import_log_path=log_path, today=_TODAY,
    )

    assert report.accepted == ()
    assert len(report.skipped) == 1


def test_run_once_missing_dir_is_empty_pass(tmp_path):
    log_path = tmp_path / "logs" / "import.jsonl"
    report = run_once(
        candidates_dir=tmp_path / "nope", markets=None,
        notifier=_disabled_notifier(), import_log_path=log_path, today=_TODAY,
    )
    assert report.accepted == () and report.rejected == () and report.skipped == ()
    assert len(read_jsonl(log_path)) == 1  # an empty pass is still audited


def test_run_once_appends_across_passes(tmp_path):
    cdir = tmp_path / "candidates"
    cdir.mkdir()
    _write(cdir, _cf("KR"))
    log_path = tmp_path / "logs" / "import.jsonl"
    kw = {"candidates_dir": cdir, "markets": None, "notifier": _disabled_notifier(),
          "import_log_path": log_path, "today": _TODAY}
    run_once(**kw)
    run_once(**kw)
    assert len(read_jsonl(log_path)) == 2  # append-only


def test_import_log_record_is_compact_and_secret_free(tmp_path):
    cdir = tmp_path / "candidates"
    cdir.mkdir()
    _write(cdir, _cf("KR"))
    report = run_once(
        candidates_dir=cdir, markets=None, notifier=_disabled_notifier(),
        import_log_path=tmp_path / "l.jsonl", today=_TODAY,
    )
    rec = _import_log_record(report)
    # accepted entries are summaries (no full key_levels/scores payload)
    assert set(rec["accepted"][0].keys()) == {"market", "scan_mode", "trading_date", "n", "symbols"}
