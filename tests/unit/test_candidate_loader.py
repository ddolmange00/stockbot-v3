"""Tests for engine.activation.candidate_loader.load_report -- the watchlist input boundary.

Covers the C1-C10 branch table in loader.py. Files are written to tmp_path only; shared/
is never touched. _valid() builds a schema-valid candidate.v1 dict via the contract
dataclasses so the tests exercise the loader's business gates, not schema hand-crafting.
"""
from __future__ import annotations

from datetime import UTC, datetime
from pathlib import Path

from engine.activation.candidate_loader import (
    RejectReason,
    SkipReason,
    load_report,
)
from engine.shared.contracts.candidate_schema import (
    SCHEMA_VERSION,
    CandidateFile,
    CandidateItem,
    DataQuality,
    EngineFamilyScores,
    KeyLevels,
)
from engine.shared.utils.atomic_json import write_json
from engine.shared.utils.time_utils import candidate_expires_at

_TODAY = "2026-05-29"
# 결정론 clock — C6 expiry gate를 wall-clock 비의존으로(hermetic). _TODAY 장중 시각이라 fixture의
# expires_at(candidate_expires_at(_TODAY, 999h) = 2026-07-09T15:00Z)이 미래로 유지 → EXPIRED 오탐 차단.
_NOW = datetime(2026, 5, 29, 12, 0, 0, tzinfo=UTC)


def _item(symbol: str = "005930") -> CandidateItem:
    return CandidateItem(
        symbol=symbol, rank=1, context_score=80.0, intraday_potential_score=70.0,
        swing_context_score=60.0, candidate_types=("INTRADAY_MOMENTUM",),
        engine_family_scores=EngineFamilyScores(liquidity=90.0),
        allowed_playbooks=("INTRADAY_ORB",), key_levels=KeyLevels(prior_high=71_000.0),
        activation_required=("rvol_confirm",), risk_flags=(), engine_votes=(),
    )


def _file(
    *, market: str = "KR", trading_date: str = _TODAY, dq_status: str = "OK",
    candidates: tuple | None = None, expires_at: str | None = None,
) -> CandidateFile:
    return CandidateFile(
        schema_version=SCHEMA_VERSION,
        trading_date=trading_date,
        market=market,
        scan_mode="INTRADAY",
        created_at_utc="2026-05-29T00:00:00+00:00",
        expires_at=expires_at or candidate_expires_at(trading_date, 999.0),
        data_quality=DataQuality(status=dq_status, provider="test"),
        candidates=(_item(),) if candidates is None else candidates,
    )


def _write(dir_: Path, cf: CandidateFile, name: str | None = None) -> Path:
    fname = name or f"{cf.market}_{cf.scan_mode}_{cf.trading_date}.json"
    path = dir_ / fname
    write_json(path, cf.to_dict())
    return path


# --------------------------------------------------------------------------- #
# directory-level behavior
# --------------------------------------------------------------------------- #

def test_missing_dir_is_empty_report_not_error(tmp_path):
    r = load_report(tmp_path / "does_not_exist", today=_TODAY, now=_NOW)
    assert r.accepted == () and r.rejected == () and r.skipped == ()


def test_empty_dir_is_empty_report(tmp_path):
    r = load_report(tmp_path, today=_TODAY, now=_NOW)
    assert r.accepted == () and r.rejected == () and r.skipped == ()


# --------------------------------------------------------------------------- #
# C10: happy path
# --------------------------------------------------------------------------- #

def test_valid_file_accepted(tmp_path):
    _write(tmp_path, _file())
    r = load_report(tmp_path, today=_TODAY, now=_NOW)
    assert len(r.accepted) == 1
    assert r.accepted[0].market == "KR"
    assert r.rejected == () and r.skipped == ()


# --------------------------------------------------------------------------- #
# C1: sample fixture skipped
# --------------------------------------------------------------------------- #

def test_sample_prefix_skipped(tmp_path):
    _write(tmp_path, _file(), name="sample_KR_INTRADAY_2026-05-29.json")
    r = load_report(tmp_path, today=_TODAY, now=_NOW)
    assert r.accepted == () and r.rejected == ()
    assert len(r.skipped) == 1
    assert r.skipped[0].reason == SkipReason.SAMPLE_FIXTURE


# --------------------------------------------------------------------------- #
# C2: unreadable JSON
# --------------------------------------------------------------------------- #

def test_unreadable_json_rejected(tmp_path):
    (tmp_path / "KR_INTRADAY_2026-05-29.json").write_text("{not json", encoding="utf-8")
    r = load_report(tmp_path, today=_TODAY, now=_NOW)
    assert len(r.rejected) == 1
    assert r.rejected[0].reason == RejectReason.UNREADABLE_JSON


# --------------------------------------------------------------------------- #
# C3: schema violation
# --------------------------------------------------------------------------- #

def test_schema_invalid_rejected(tmp_path):
    write_json(tmp_path / "KR_INTRADAY_2026-05-29.json", {"schema_version": "wrong"})
    r = load_report(tmp_path, today=_TODAY, now=_NOW)
    assert len(r.rejected) == 1
    assert r.rejected[0].reason == RejectReason.SCHEMA_INVALID


def test_forbidden_field_rejected_as_schema_invalid(tmp_path):
    raw = _file().to_dict()
    raw["action"] = "buy"  # forbidden directional field
    write_json(tmp_path / "KR_INTRADAY_2026-05-29.json", raw)
    r = load_report(tmp_path, today=_TODAY, now=_NOW)
    assert len(r.rejected) == 1
    assert r.rejected[0].reason == RejectReason.SCHEMA_INVALID


# --------------------------------------------------------------------------- #
# C4: market routing seam
# --------------------------------------------------------------------------- #

def test_other_market_skipped_when_filtered(tmp_path):
    _write(tmp_path, _file(market="US"))
    r = load_report(tmp_path, today=_TODAY, now=_NOW, markets=frozenset({"KR"}))
    assert r.accepted == () and r.rejected == ()
    assert len(r.skipped) == 1
    assert r.skipped[0].reason == SkipReason.OTHER_MARKET


def test_no_market_filter_accepts_any_market(tmp_path):
    _write(tmp_path, _file(market="US"))
    r = load_report(tmp_path, today=_TODAY, now=_NOW, markets=None)
    assert len(r.accepted) == 1


def test_matching_market_accepted(tmp_path):
    _write(tmp_path, _file(market="KR"))
    r = load_report(tmp_path, today=_TODAY, now=_NOW, markets=frozenset({"KR"}))
    assert len(r.accepted) == 1


# --------------------------------------------------------------------------- #
# C5: stale trading date
# --------------------------------------------------------------------------- #

def test_stale_trading_date_rejected(tmp_path):
    _write(tmp_path, _file(trading_date="2026-05-28"))
    r = load_report(tmp_path, today=_TODAY, now=_NOW)
    assert len(r.rejected) == 1
    assert r.rejected[0].reason == RejectReason.STALE_TRADING_DATE
    assert r.rejected[0].market == "KR"


# --------------------------------------------------------------------------- #
# C6: expired
# --------------------------------------------------------------------------- #

def test_expired_rejected(tmp_path):
    _write(tmp_path, _file(expires_at="2000-01-01T00:00:00+00:00"))
    r = load_report(tmp_path, today=_TODAY, now=_NOW)
    assert len(r.rejected) == 1
    assert r.rejected[0].reason == RejectReason.EXPIRED


def test_expiry_uses_wall_clock_when_now_omitted(tmp_path):
    # 프로덕션 기본경로(now 미주입 → is_expired가 wall-clock utc_now) 커버. 2000-01-01은 어떤
    # wall-clock에도 과거라 결정론적으로 EXPIRED → loader의 now=None pass-through 검증(time-bomb 아님).
    _write(tmp_path, _file(expires_at="2000-01-01T00:00:00+00:00"))
    r = load_report(tmp_path, today=_TODAY)  # now 미주입 = 프로덕션 기본경로
    assert len(r.rejected) == 1
    assert r.rejected[0].reason == RejectReason.EXPIRED


# --------------------------------------------------------------------------- #
# C7/C8: data quality
# --------------------------------------------------------------------------- #

def test_corrupt_data_rejected(tmp_path):
    _write(tmp_path, _file(dq_status="CORRUPT"))
    r = load_report(tmp_path, today=_TODAY, now=_NOW)
    assert len(r.rejected) == 1
    assert r.rejected[0].reason == RejectReason.DATA_CORRUPT


def test_stale_data_rejected(tmp_path):
    _write(tmp_path, _file(dq_status="STALE"))
    r = load_report(tmp_path, today=_TODAY, now=_NOW)
    assert len(r.rejected) == 1
    assert r.rejected[0].reason == RejectReason.DATA_STALE


def test_warn_data_still_accepted(tmp_path):
    _write(tmp_path, _file(dq_status="WARN"))
    r = load_report(tmp_path, today=_TODAY, now=_NOW)
    assert len(r.accepted) == 1


# --------------------------------------------------------------------------- #
# C9: empty candidate list
# --------------------------------------------------------------------------- #

def test_empty_candidates_rejected(tmp_path):
    _write(tmp_path, _file(candidates=()))
    r = load_report(tmp_path, today=_TODAY, now=_NOW)
    assert len(r.rejected) == 1
    assert r.rejected[0].reason == RejectReason.NO_CANDIDATES


# --------------------------------------------------------------------------- #
# mixed directory + provenance
# --------------------------------------------------------------------------- #

def test_mixed_directory_partitions_correctly(tmp_path):
    _write(tmp_path, _file(market="KR"))                      # accept
    _write(tmp_path, _file(market="US"))                      # skip (filtered)
    _write(tmp_path, _file(trading_date="2026-05-28"),
           name="KR_INTRADAY_2026-05-28.json")                # reject stale date
    _write(tmp_path, _file(), name="sample_x.json")           # skip fixture
    r = load_report(tmp_path, today=_TODAY, now=_NOW, markets=frozenset({"KR"}))
    assert len(r.accepted) == 1
    assert len(r.rejected) == 1
    assert len(r.skipped) == 2


def test_report_serializes(tmp_path):
    _write(tmp_path, _file())
    out = load_report(tmp_path, today=_TODAY, now=_NOW).to_dict()
    assert out["accepted"][0]["market"] == "KR"
    assert "loaded_at_utc" in out


# --------------------------------------------------------------------------- #
# 배선 ②-s2: grant reconstruction dual-run (measurement-only, consumption unchanged)
# --------------------------------------------------------------------------- #
def _measured_item(
    *, symbol: str, engine_votes: tuple[str, ...], allowed_playbooks: tuple[str, ...]
) -> CandidateItem:
    return CandidateItem(
        symbol=symbol, rank=1, context_score=80.0, intraday_potential_score=70.0,
        swing_context_score=60.0, candidate_types=("SWING_BREAKOUT",),
        engine_family_scores=EngineFamilyScores(),
        allowed_playbooks=allowed_playbooks, key_levels=KeyLevels(),
        activation_required=(), risk_flags=(), engine_votes=engine_votes,
    )


def test_dual_run_records_divergence_and_leaves_report_unchanged(tmp_path, caplog):
    """A candidate whose FILE grant disagrees with its carried tags is recorded on the dual-run
    measurement stamp — but the LoadReport (consumption) is unaffected (file grant authoritative)."""
    import logging

    # file grants SWING_BREAKOUT but carries no trigger tag → reconstruction diverges (missing)
    diverging = _measured_item(
        symbol="000660", engine_votes=("SOME_MEASUREMENT_TAG",),
        allowed_playbooks=("SWING_BREAKOUT",),
    )
    _write(tmp_path, _file(candidates=(diverging,)))
    with caplog.at_level(logging.INFO):
        report = load_report(tmp_path, today=_TODAY, now=_NOW)
    # consumption unchanged: the file is still accepted with its file grant intact
    assert len(report.accepted) == 1
    assert report.accepted[0].candidates[0].allowed_playbooks == ("SWING_BREAKOUT",)
    stamp = [r for r in caplog.records if r.msg == "grant_reconstruction_dual_run"]
    assert len(stamp) == 1
    assert stamp[0].divergence == 1
    assert stamp[0].agree == 0
    assert stamp[0].divergence_samples[0]["symbol"] == "000660"
    assert stamp[0].divergence_samples[0]["missing_in_reconstruction"] == ["SWING_BREAKOUT"]


def test_dual_run_agreement_records_no_divergence_sample(tmp_path, caplog):
    """A candidate whose file grant matches its carried tags records agree, zero divergence, and no
    divergence sample (silent on agreement)."""
    import logging

    agreeing = _measured_item(
        symbol="005930", engine_votes=("MOMENTUM_52W_BREAKOUT_DETECTED",),
        allowed_playbooks=("SWING_BREAKOUT",),
    )
    _write(tmp_path, _file(candidates=(agreeing,)))
    with caplog.at_level(logging.INFO):
        load_report(tmp_path, today=_TODAY, now=_NOW)
    stamp = [r for r in caplog.records if r.msg == "grant_reconstruction_dual_run"]
    assert len(stamp) == 1
    assert stamp[0].agree == 1
    assert stamp[0].divergence == 0
    assert stamp[0].divergence_samples == []


def test_dual_run_event_continuation_counted_unreconstructable_not_divergence(tmp_path, caplog):
    """A file grant carrying EVENT_CONTINUATION is counted on the unreconstructable axis and does NOT
    inflate the divergence count (the reconstruction structurally cannot judge the ranker composite)."""
    import logging

    comp = _measured_item(
        symbol="035720",
        engine_votes=("GAP_UP_CONTINUATION_DETECTED", "NEWS_VELOCITY_SURGE"),
        allowed_playbooks=("EVENT_CONTINUATION",),
    )
    _write(tmp_path, _file(candidates=(comp,)))
    with caplog.at_level(logging.INFO):
        load_report(tmp_path, today=_TODAY, now=_NOW)
    stamp = [r for r in caplog.records if r.msg == "grant_reconstruction_dual_run"]
    assert len(stamp) == 1
    assert stamp[0].unreconstructable == 1
    assert stamp[0].divergence == 0
    assert stamp[0].agree == 1  # no reconstructable playbook diverged


def test_candidate_reloader_detects_change(tmp_path):
    """C1a: CandidateReloader.current() loads once at boot, returns the CACHE while shared/candidates
    is unchanged (cheap — a few stat() calls, no re-load), and re-loads when a scan file is ADDED or
    OVERWRITTEN. The cache makes a supervised restart recover the latest set, never reverting to the
    boot snapshot."""
    import os

    from engine.orchestration.runtime.observe_loop import CandidateReloader
    from engine.shared.utils.env_loader import Settings

    cdir = tmp_path / "cands"
    cdir.mkdir()
    (cdir / "KR_PREMARKET_2026-05-29.json").write_text("{}")
    settings = Settings({"CANDIDATE_INPUT_DIR": str(cdir)}, "test")

    calls: list[int] = []
    reloader = CandidateReloader(settings, load_fn=lambda _s: (calls.append(1) or ["x"]))

    assert reloader.current() == ["x"]  # first call = boot load
    assert len(calls) == 1
    assert reloader.current() == ["x"] and len(calls) == 1  # unchanged -> cache, NO re-load

    # ADD a new scan file -> the signature changes by membership -> re-load
    (cdir / "KR_INTRADAY_2026-05-29.json").write_text("{}")
    assert reloader.current() == ["x"]
    assert len(calls) == 2
    assert reloader.current() == ["x"] and len(calls) == 2  # stable again -> cache

    # OVERWRITE with a distinct mtime -> re-load again
    os.utime(cdir / "KR_INTRADAY_2026-05-29.json", ns=(10**9, 10**9))
    assert reloader.current() == ["x"]
    assert len(calls) == 3


def test_candidate_reloader_same_mtime_size_change_triggers_reload(tmp_path):
    """Codex shakeout #6: an overwrite that lands on the SAME mtime must still flip the signature
    when the byte size differs (mtime granularity edge on coarse filesystems)."""
    import os

    from engine.orchestration.runtime.observe_loop import CandidateReloader
    from engine.shared.utils.env_loader import Settings

    cdir = tmp_path / "cands"
    cdir.mkdir()
    f = cdir / "KR_PREMARKET_2026-05-29.json"
    f.write_text("{}")
    os.utime(f, ns=(10**9, 10**9))  # pin the mtime
    settings = Settings({"CANDIDATE_INPUT_DIR": str(cdir)}, "test")

    calls: list[int] = []
    reloader = CandidateReloader(settings, load_fn=lambda _s: (calls.append(1) or ["x"]))
    assert reloader.current() == ["x"] and len(calls) == 1

    f.write_text('{"items": []}')   # different size...
    os.utime(f, ns=(10**9, 10**9))  # ...but the SAME pinned mtime
    assert reloader.current() == ["x"]
    assert len(calls) == 2          # size component flipped the signature -> re-load


def test_candidate_reloader_raising_load_pauses_then_retries(tmp_path):
    """Codex shakeout #4 (defense-in-depth): a load_fn that RAISES inside the order tick must not
    crash the loop — current() yields [] for that tick (entries PAUSE, fail-safe) WITHOUT consuming
    the signature, so the next poll retries and self-heals."""
    from engine.orchestration.runtime.observe_loop import CandidateReloader
    from engine.shared.utils.env_loader import Settings

    cdir = tmp_path / "cands"
    cdir.mkdir()
    (cdir / "KR_PREMARKET_2026-05-29.json").write_text("{}")
    settings = Settings({"CANDIDATE_INPUT_DIR": str(cdir)}, "test")

    state = {"boom": True}

    def load(_s):
        if state["boom"]:
            raise RuntimeError("unexpected loader bug")
        return ["x"]

    reloader = CandidateReloader(settings, load_fn=load)
    assert reloader.current() == []   # raising load -> PAUSE (no crash)
    state["boom"] = False
    assert reloader.current() == ["x"]  # signature was not consumed -> retried + healed
    assert reloader.current() == ["x"]  # now cached
