"""W2 — watchlist thesis state machine (scanner-side, trade-inert).

Covers the §2.2 transition table + the documented extensions (sticky READY, RETIRED revival),
dedup-by-trading_date, score_history upsert/cap, staleness/prune, deterministic thesis_text,
idempotency (re-scan / lost-update), and the trade-inert + look-ahead invariants.

All store writes (round-trip test) go to tmp_path — never shared/.
"""
from __future__ import annotations

import pytest

from engine.shared.contracts.candidate_schema import CandidateItem, EngineFamilyScores, KeyLevels
from v3_discord.scanner.thesis_store import ThesisRecord, ThesisState, WatchlistStore
from v3_discord.scanner.thesis_tracker import (
    ThesisTrackerConfig,
    build_thesis_text,
    update_thesis_tracking,
)

_MATURE = "PULLBACK_52W_DETECTED"   # a real maturation vote (specialists/adapters.py:377)
_BLOCK = "DISCLOSURE_BLOCK_RISK"    # signal_enrichment.TAG_DISCLOSURE_BLOCK_RISK


def _utc(d: str, hhmm: str = "23:30:00") -> str:
    # tz-aware (premarket KST is UTC the prior evening; only tz-awareness matters for the store gate)
    return f"{d}T{hhmm}+00:00"


def _cand(
    symbol: str = "005930",
    *,
    rank: int = 1,
    ctx: float = 80.0,
    intraday: float = 70.0,
    votes: tuple[str, ...] = (),
    support: float | None = 70000.0,
    ctypes: tuple[str, ...] = ("SWING_PULLBACK",),
) -> CandidateItem:
    return CandidateItem(
        symbol=symbol,
        rank=rank,
        context_score=ctx,
        intraday_potential_score=intraday,
        swing_context_score=ctx,
        candidate_types=ctypes,
        engine_family_scores=EngineFamilyScores(),
        allowed_playbooks=("SWING_PULLBACK_BUY",),
        key_levels=KeyLevels(support=support),
        activation_required=("level_respect",),
        risk_flags=(),
        engine_votes=votes,
    )


def _run(prior, cands, d, *, mode="PREMARKET", profile="", hhmm="23:30:00", config=None):
    return update_thesis_tracking(
        prior, cands, trading_date=d, observed_at_utc=_utc(d, hhmm), scan_mode=mode,
        scan_profile=profile, config=config or ThesisTrackerConfig(),
    )


# --------------------------- (none) → WATCHING ---------------------------


def test_new_symbol_becomes_watching():
    out = _run({}, [_cand("005930", rank=2, votes=(_MATURE,))], "2026-06-04")
    rec = out["005930"]
    assert rec.state is ThesisState.WATCHING        # day 1: not enough days for READY yet
    assert rec.first_seen == "2026-06-04"
    assert rec.first_seen_at_utc == _utc("2026-06-04")
    assert rec.seen_trading_dates == ("2026-06-04",)
    assert rec.days_tracked == 1
    assert len(rec.score_history) == 1
    assert rec.score_history[0].rank == 2
    assert rec.score_history[0].engine_votes_summary == (_MATURE,)


# --------------------------- WATCHING → WATCHING (cross-day carryover) ---------------------------


def test_cross_day_carryover_extends_tracking():
    out = _run({}, [_cand()], "2026-06-04")
    out = _run(out, [_cand()], "2026-06-05")
    rec = out["005930"]
    assert rec.days_tracked == 2
    assert rec.seen_trading_dates == ("2026-06-04", "2026-06-05")
    assert rec.last_seen == "2026-06-05"
    assert rec.first_seen == "2026-06-04"          # never overwritten
    assert len(rec.score_history) == 2


def test_symbol_absent_today_is_carried_over_unchanged_if_not_stale():
    out = _run({}, [_cand("005930"), _cand("000660")], "2026-06-04")
    # next day only 005930 scans; 000660 absent but within stale window → carried, state unchanged
    out2 = _run(out, [_cand("005930")], "2026-06-05")
    assert "000660" in out2
    assert out2["000660"].state is ThesisState.WATCHING
    assert out2["000660"].last_seen == "2026-06-04"


# --------------------------- dedup-by-trading_date (idempotent same-day) ---------------------------


def test_same_day_rescan_does_not_double_count_day():
    out = _run({}, [_cand()], "2026-06-04", mode="PREMARKET")
    out = _run(out, [_cand()], "2026-06-04", mode="PREMARKET")  # identical re-run
    rec = out["005930"]
    assert rec.days_tracked == 1                    # set-derived → idempotent
    assert rec.seen_trading_dates == ("2026-06-04",)
    assert len(rec.score_history) == 1              # upsert by (date,mode) → replaced, not appended


def test_same_day_two_modes_keep_distinct_score_points():
    out = _run({}, [_cand()], "2026-06-04", mode="PREMARKET")
    out = _run(out, [_cand()], "2026-06-04", mode="INTRADAY")
    rec = out["005930"]
    assert rec.days_tracked == 1                    # still one trading day
    assert len(rec.score_history) == 2              # PREMARKET + INTRADAY observations both kept
    assert {p.scan_mode for p in rec.score_history} == {"PREMARKET", "INTRADAY"}


def test_same_day_distinct_profiles_do_not_collapse():
    # M1 선결: NXT_AFTER & CLOSE_REVIEW BOTH fold to scan_mode="CLOSE" — a mode-only upsert key would
    # let one overwrite the other (cohort corruption). The scan_profile key keeps them distinct.
    out = _run({}, [_cand()], "2026-06-04", mode="CLOSE", profile="close_review", hhmm="06:30:00")
    out = _run(out, [_cand()], "2026-06-04", mode="CLOSE", profile="nxt_after", hhmm="11:00:00")
    rec = out["005930"]
    assert rec.days_tracked == 1                                    # still one trading day
    assert len(rec.score_history) == 2                             # both profiles kept, NOT collapsed
    assert {p.scan_profile for p in rec.score_history} == {"close_review", "nxt_after"}


def test_same_profile_rescan_collapses_to_latest():
    # same (date, profile) DOES collapse (idempotent re-scan / intraday_hot 4x) — latest wins.
    out = _run({}, [_cand(rank=5)], "2026-06-04", mode="CLOSE", profile="close_review", hhmm="06:30:00")
    out = _run(out, [_cand(rank=1)], "2026-06-04", mode="CLOSE", profile="close_review", hhmm="07:00:00")
    rec = out["005930"]
    assert len(rec.score_history) == 1
    assert rec.score_history[0].rank == 1


def test_same_day_intraday_rescans_collapse_to_latest():
    # The 4 INTRADAY_HOT scans of a day all carry scan_mode="INTRADAY", so they DELIBERATELY collapse
    # to one point (the latest snapshot) — multi-day depth is prioritized over intraday density.
    out: dict = {}
    for rk in (5, 3, 2, 1):
        out = _run(out, [_cand(rank=rk)], "2026-06-04", mode="INTRADAY")
    rec = out["005930"]
    assert len(rec.score_history) == 1              # collapsed
    assert rec.score_history[0].rank == 1           # latest intraday snapshot wins
    assert rec.days_tracked == 1


# --------------------------- WATCHING → READY (label only) ---------------------------


def test_promotes_to_ready_when_mature_and_enough_days():
    cfg = ThesisTrackerConfig(ready_min_days=3)
    out = _run({}, [_cand(votes=(_MATURE,))], "2026-06-04", config=cfg)
    out = _run(out, [_cand(votes=(_MATURE,))], "2026-06-05", config=cfg)
    assert out["005930"].state is ThesisState.WATCHING        # day 2 still short
    out = _run(out, [_cand(votes=(_MATURE,))], "2026-06-08", config=cfg)
    assert out["005930"].state is ThesisState.READY           # day 3 + maturation tag
    assert out["005930"].days_tracked == 3


def test_enough_days_without_maturation_stays_watching():
    cfg = ThesisTrackerConfig(ready_min_days=2)
    out = _run({}, [_cand(votes=())], "2026-06-04", config=cfg)
    out = _run(out, [_cand(votes=())], "2026-06-05", config=cfg)   # 2 days but NO maturation tag
    assert out["005930"].state is ThesisState.WATCHING


def test_maturation_without_enough_days_stays_watching():
    cfg = ThesisTrackerConfig(ready_min_days=3)
    out = _run({}, [_cand(votes=(_MATURE,))], "2026-06-04", config=cfg)   # mature but day 1
    assert out["005930"].state is ThesisState.WATCHING


def test_ready_is_sticky_without_maturation_next_day():
    cfg = ThesisTrackerConfig(ready_min_days=2)
    out = _run({}, [_cand(votes=(_MATURE,))], "2026-06-04", config=cfg)
    out = _run(out, [_cand(votes=(_MATURE,))], "2026-06-05", config=cfg)
    assert out["005930"].state is ThesisState.READY
    out = _run(out, [_cand(votes=())], "2026-06-08", config=cfg)   # re-seen, no tag
    assert out["005930"].state is ThesisState.READY               # milestone not demoted


# --------------------------- any → RETIRED (block-risk) ---------------------------


def test_block_risk_tag_retires_even_a_ready_thesis():
    cfg = ThesisTrackerConfig(ready_min_days=2)
    out = _run({}, [_cand(votes=(_MATURE,))], "2026-06-04", config=cfg)
    out = _run(out, [_cand(votes=(_MATURE,))], "2026-06-05", config=cfg)
    assert out["005930"].state is ThesisState.READY
    out = _run(out, [_cand(votes=(_MATURE, _BLOCK))], "2026-06-08", config=cfg)
    assert out["005930"].state is ThesisState.RETIRED            # block outranks sticky READY


# --------------------------- any → RETIRED (staleness) + prune ---------------------------


def test_stale_symbol_is_retired():
    cfg = ThesisTrackerConfig(stale_days=5)
    out = _run({}, [_cand("005930"), _cand("000660")], "2026-06-04", config=cfg)
    # 11 calendar days later, 000660 still absent → stale → RETIRED
    out = _run(out, [_cand("005930")], "2026-06-15", config=cfg)
    assert out["000660"].state is ThesisState.RETIRED
    assert out["005930"].state is ThesisState.WATCHING          # the one that scanned stays


def test_retired_record_is_pruned_past_retention():
    cfg = ThesisTrackerConfig(stale_days=5, retention_days=30)
    prior = {
        "000660": ThesisRecord(
            symbol="000660", first_seen="2026-06-04", first_seen_at_utc=_utc("2026-06-04"),
            last_seen="2026-06-04", seen_trading_dates=("2026-06-04",),
            state=ThesisState.RETIRED, thesis_text="t",
            score_history=(), last_updated_utc=_utc("2026-06-04"),
        )
    }
    # 36 calendar days after last_seen, still absent → past retention → dropped entirely
    out = _run(prior, [_cand("005930")], "2026-07-10", config=cfg)
    assert "000660" not in out


# --------------------------- RETIRED → revival on re-appearance ---------------------------


def test_retired_symbol_revives_to_watching_when_seen_again():
    prior = {
        "000660": ThesisRecord(
            symbol="000660", first_seen="2026-06-01", first_seen_at_utc=_utc("2026-06-01"),
            last_seen="2026-06-04", seen_trading_dates=("2026-06-01", "2026-06-04"),
            state=ThesisState.RETIRED, thesis_text="stale",
            score_history=(), last_updated_utc=_utc("2026-06-04"),
        )
    }
    out = _run(prior, [_cand("000660")], "2026-06-09")
    rec = out["000660"]
    assert rec.state is ThesisState.WATCHING        # revived (not stuck RETIRED forever)
    assert rec.first_seen == "2026-06-01"           # original anchor preserved for measurement
    assert rec.first_seen_at_utc == _utc("2026-06-01")  # cohort anchor immutable on the revival path
    assert rec.days_tracked == 3                    # 06-01, 06-04, 06-09


def test_retired_does_not_jump_straight_to_ready_on_maturation():
    # cool-down: a RETIRED thesis (e.g. block-risk-impaired) must RE-MATURE via WATCHING — it cannot
    # flash READY the day its block tag rolls off, even if days_tracked & a maturation tag both qualify.
    prior = {
        "000660": ThesisRecord(
            symbol="000660", first_seen="2026-06-01", first_seen_at_utc=_utc("2026-06-01"),
            last_seen="2026-06-04", seen_trading_dates=("2026-06-01", "2026-06-02", "2026-06-04"),
            state=ThesisState.RETIRED, thesis_text="impaired",
            score_history=(), last_updated_utc=_utc("2026-06-04"),
        )
    }
    out = _run(prior, [_cand("000660", votes=(_MATURE,))], "2026-06-09")  # days_tracked=4, matured
    assert out["000660"].state is ThesisState.WATCHING   # re-mature, NOT a one-day RETIRED→READY


def test_score_history_backfill_keeps_newest_in_chronological_order():
    # out-of-order (backfill) inserts must still leave score_history chronological and keep the NEWEST
    # cap points (not the most-recently-appended) — so M1 can read it positionally without re-sorting.
    cfg = ThesisTrackerConfig(ready_min_days=99, stale_days=999, retention_days=1000, max_score_history=3)
    out: dict = {}
    for d in ("2026-06-05", "2026-06-04", "2026-06-01", "2026-06-02", "2026-06-03"):  # NOT ascending
        out = _run(out, [_cand()], d, config=cfg)
    dates = [p.trading_date for p in out["005930"].score_history]
    assert dates == sorted(dates)                                   # always chronological
    assert dates == ["2026-06-03", "2026-06-04", "2026-06-05"]      # newest 3 kept, not first-appended


def test_thesis_text_omits_non_finite_support():
    for bad in (float("nan"), float("inf"), float("-inf")):
        txt = build_thesis_text(_cand(support=bad), days_tracked=1, maturation_present=frozenset())
        assert "support" not in txt and "nan" not in txt and "inf" not in txt


def test_thesis_passes_through_retired_before_prune_when_retention_equals_stale():
    # retention == stale is validator-permitted; the record must still be observed RETIRED for at
    # least one scan before it is pruned (RETIRED is the M1 measurement cohort state).
    cfg = ThesisTrackerConfig(stale_days=5, retention_days=5)
    out = _run({}, [_cand("005930"), _cand("000660")], "2026-06-04", config=cfg)
    out = _run(out, [_cand("005930")], "2026-06-10", config=cfg)   # 000660 delta 6 > stale
    assert out["000660"].state is ThesisState.RETIRED              # retired, NOT pruned this scan
    out = _run(out, [_cand("005930")], "2026-06-11", config=cfg)   # delta 7, already RETIRED
    assert "000660" not in out                                     # now pruned


# --------------------------- idempotency (byte-identical) ---------------------------


def test_rerun_is_byte_identical():
    cands = [_cand("005930", votes=(_MATURE,)), _cand("000660")]
    out1 = _run({}, cands, "2026-06-04")
    out2 = _run(out1, cands, "2026-06-04")          # identical scan re-applied
    assert {k: v.to_dict() for k, v in out1.items()} == {k: v.to_dict() for k, v in out2.items()}


# --------------------------- thesis_text (deterministic, honest-None) ---------------------------


def test_thesis_text_full():
    c = _cand(ctypes=("SWING_PULLBACK",), support=70000.0)
    txt = build_thesis_text(c, days_tracked=3, maturation_present=frozenset({_MATURE}))
    assert txt == "SWING_PULLBACK; support 70000; PULLBACK_52W_DETECTED; tracked 3d"


def test_thesis_text_omits_absent_support():
    c = _cand(support=None)
    txt = build_thesis_text(c, days_tracked=1, maturation_present=frozenset())
    assert "support" not in txt
    assert txt.endswith("tracked 1d")


def test_thesis_text_high_priced_won_no_scientific_notation():
    c = _cand(support=1234567.0)                     # KR names routinely trade >= 1,000,000 won
    txt = build_thesis_text(c, days_tracked=1, maturation_present=frozenset())
    assert "support 1234567" in txt                  # exact won, not 1.23457e+06 (precision loss)
    assert "e+" not in txt


def test_thesis_text_is_deterministic_for_multiple_tags():
    c = _cand()
    tags = frozenset({"TTM_SQUEEZE_FIRE_DETECTED", "PULLBACK_52W_DETECTED"})
    a = build_thesis_text(c, 2, tags)
    b = build_thesis_text(c, 2, tags)
    assert a == b                                    # sorted set → stable rendering
    assert "PULLBACK_52W_DETECTED+TTM_SQUEEZE_FIRE_DETECTED" in a


# --------------------------- look-ahead anchor / trade-inert ---------------------------


def test_first_seen_at_utc_anchor_is_immutable():
    out = _run({}, [_cand()], "2026-06-04")
    out = _run(out, [_cand()], "2026-06-05")
    rec = out["005930"]
    assert rec.first_seen_at_utc == _utc("2026-06-04")   # anchor frozen at first observation
    assert rec.last_updated_utc == _utc("2026-06-05")    # bookkeeping moves forward


def test_candidates_are_not_mutated():
    cands = [_cand("005930", votes=(_MATURE,))]
    before = cands[0].to_dict()
    _run({}, cands, "2026-06-04")
    assert cands[0].to_dict() == before              # trade-inert: input untouched


def test_score_history_trimmed_to_cap():
    cfg = ThesisTrackerConfig(ready_min_days=99, stale_days=999, retention_days=999, max_score_history=3)
    out = {}
    for d in ("2026-06-01", "2026-06-02", "2026-06-03", "2026-06-04", "2026-06-05"):
        out = _run(out, [_cand()], d, config=cfg)
    rec = out["005930"]
    assert len(rec.score_history) == 3                       # capped
    assert [p.trading_date for p in rec.score_history] == ["2026-06-03", "2026-06-04", "2026-06-05"]
    assert rec.days_tracked == 5                             # seen_trading_dates NOT capped


# --------------------------- config validation ---------------------------


def test_retention_below_stale_rejected():
    with pytest.raises(ValueError):
        ThesisTrackerConfig(stale_days=10, retention_days=5)


def test_bad_ready_min_days_rejected():
    with pytest.raises(ValueError):
        ThesisTrackerConfig(ready_min_days=0)


def test_empty_maturation_tags_rejected():
    # an empty maturation set silently makes WATCHING→READY unreachable → reject as a footgun
    with pytest.raises(ValueError):
        ThesisTrackerConfig(maturation_tags=frozenset())


# --------------------------- store round-trip of tracker output ---------------------------


def test_tracker_output_survives_store_round_trip(tmp_path):
    out = _run({}, [_cand("005930", votes=(_MATURE,)), _cand("000660")], "2026-06-04")
    store = WatchlistStore(tmp_path)
    store.save(out)
    assert store.load() == out
