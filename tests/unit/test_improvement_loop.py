"""V3-native edge-calibration closed loop — hypothesis proposal, multi-cohort probation, record.

All offline: the loop's only network is ``build_signal_paths``'s KRX fetch, injected as a stub. The
existing runner is REUSED (assert ``run_overfitting_analysis`` is the one that runs), not reimplemented.
"""
from __future__ import annotations

import datetime as _dt
import json

import pytest

from stockbot.learning.measurement.reject_tracker.backtest_overfitting_runner import (
    CandidateEntry,
    StrategyConfig,
)
from stockbot.learning.measurement.reject_tracker.improvement_loop import (
    ProbationThresholds,
    adjudicate,
    evaluate_cohort_for_config,
    propose_hypotheses,
    run_improvement_loop,
    split_into_cohorts,
    strict_gated_files,
)
from stockbot.learning.measurement.reject_tracker.tag_verdict import TagReport, TagStat
from stockbot.shared.contracts.daily_bar import DailyBar

# ── synthetic tag_verdict report (the edge signal) ─────────────────────────────────



_TEST_NOW = "2026-12-31T10:00:00+00:00"  # all fixture forward sessions complete

def _tag_report(stats: list[TagStat], overall_rate: float | None = 0.30) -> TagReport:
    return TagReport(
        label="KR_tag_verdict",
        git_shas=("abc1234",),
        candidate_dates=10,
        total_candidates=100,
        known=100,
        unknown=0,
        excluded_incomplete=0,
        overall_hits=30,
        overall_hit_rate=overall_rate,
        per_tag=tuple(stats),
        fdr_method="bhy",
        fdr_level=0.10,
    )


def _sig(tag: str, lift: float) -> TagStat:
    return TagStat(tag=tag, n=20, hits=14, hit_rate=0.7, lift=lift, p_value=0.01, q_value=0.02, significant=True)


def _insig(tag: str, lift: float) -> TagStat:
    return TagStat(tag=tag, n=10, hits=3, hit_rate=0.3, lift=lift, p_value=0.4, q_value=0.6, significant=False)


# ── 1. hypothesis proposal ─────────────────────────────────────────────────────────


def test_propose_hypotheses_from_significant_positive_tags():
    report = _tag_report([_sig("LEAD", 2.5), _sig("MOMO", 1.8), _insig("NOISE", 1.1)])
    grid = propose_hypotheses(report, topk_grid=(1, 3), max_pairs=6)
    names = grid.config_names()
    # structural always present
    assert "all" in names and "topk:1" in names and "topk:3" in names
    # one tag config per SIGNIFICANT positive tag (insignificant NOISE excluded)
    assert "tag:LEAD" in names and "tag:MOMO" in names
    assert "tag:NOISE" not in names
    # one intersection of the two significant tags (canonical sorted order)
    assert "tag2:LEAD+MOMO" in names
    # significant tags + lifts carried forward (best lift first)
    assert grid.significant_tags == ("LEAD", "MOMO")
    assert grid.tag_lift == {"LEAD": 2.5, "MOMO": 1.8}


def test_propose_hypotheses_drops_significant_but_underperforming_tag():
    # significant but lift <= 1.0 = an AVOID signal, never a PROMOTE config.
    under = TagStat(tag="AVOID", n=20, hits=2, hit_rate=0.1, lift=0.33, p_value=0.01, q_value=0.02, significant=True)
    grid = propose_hypotheses(_tag_report([_sig("LEAD", 2.0), under]))
    assert "tag:LEAD" in grid.config_names()
    assert "tag:AVOID" not in grid.config_names()
    assert grid.significant_tags == ("LEAD",)


def test_propose_hypotheses_no_significant_tags_only_structural():
    grid = propose_hypotheses(_tag_report([_insig("X", 1.2), _insig("Y", 0.9)]), topk_grid=(1, 3, 5))
    names = grid.config_names()
    assert names == ("all", "topk:1", "topk:3", "topk:5")  # nothing tag-based
    assert grid.significant_tags == ()


def test_propose_hypotheses_is_bounded():
    many = [_sig(f"T{i}", 3.0 - i * 0.05) for i in range(30)]
    grid = propose_hypotheses(_tag_report(many), max_hypotheses=10, topk_grid=(1, 3), max_pairs=6)
    assert len(grid.configs) <= 10  # bounded — does not explode the trial surface


def test_propose_hypotheses_rejects_bad_bound():
    with pytest.raises(ValueError):
        propose_hypotheses(_tag_report([_sig("A", 2.0)]), max_hypotheses=1)


# ── 2. cohort splitting (independent / disjoint dates) ─────────────────────────────


def test_split_into_cohorts_disjoint_dates():
    entries = [
        CandidateEntry(f"S{i}", d, i, ("A",))
        for d in ("20260601", "20260602", "20260603", "20260604")
        for i in range(2)
    ]
    cohorts = split_into_cohorts(entries, n_cohorts=2)
    assert len(cohorts) == 2
    d0, d1 = set(cohorts[0].dates), set(cohorts[1].dates)
    assert d0.isdisjoint(d1)  # genuinely out-of-sample (no shared date → no shared regime)
    # a whole day stays in one cohort
    for c in cohorts:
        for e in c.entries:
            assert e.entry_date in set(c.dates)


def test_split_into_cohorts_keeps_day_intact():
    # 3 dates, 2 cohorts → block=2 → cohort1=[d1,d2], cohort2=[d3]; no day split across cohorts.
    entries = [CandidateEntry(f"S{j}", d, j, ()) for d in ("20260601", "20260602", "20260603") for j in range(3)]
    cohorts = split_into_cohorts(entries, n_cohorts=2)
    assert [c.dates for c in cohorts] == [("20260601", "20260602"), ("20260603",)]


def test_split_into_cohorts_fewer_dates_than_cohorts():
    entries = [CandidateEntry("S0", "20260601", 1, ())]
    cohorts = split_into_cohorts(entries, n_cohorts=2)
    assert len(cohorts) == 1  # can't form 2 disjoint cohorts from 1 date


# ── injected fetch (no network) — mirrors the runner test's stub ───────────────────


class _FrameStub:
    def __init__(self, rows: list[dict]):
        self._rows = rows
        self.empty = not rows
        self.columns = ["시가", "고가", "저가", "종가", "거래량"]
        self.index = [r["date"] for r in rows]

    def __getitem__(self, col: str):
        return {r["date"]: r[col] for r in self._rows}


def _bar(date: str, o: float, h: float, low: float, c: float, v: float = 100_000_000.0) -> dict:
    # default volume → prior-session turnover ~1e10 KRW (liquid tier): the size-aware cost
    # rebase (audit M7) stays near its liquid floor so label/ordering assertions are stable.
    return {"date": date, "시가": o, "고가": h, "저가": low, "종가": c, "거래량": v}


def _make_fetch(history: dict[str, list[dict]]):
    def fetch_fn(start: str, end: str, ticker: str):
        return _FrameStub([b for b in history.get(ticker, []) if start <= b["date"] <= end])

    return fetch_fn


def _persistent_leader_cohort(dates: list[str], n_symbols: int = 4):
    """Across the given entry dates the LEAD symbol wins big every day (UPPER), laggers lose (LOWER).

    Each entry date is preceded by a flat ~100 reference bar so the prior-session reference is stable.
    Returns (history, entries) with engine_votes tags LEAD / LAG and a structural ALL on every name.
    """
    import random as _r

    rng = _r.Random(7)
    history: dict[str, list[dict]] = {f"S{s}": [] for s in range(n_symbols)}
    entries: list[CandidateEntry] = []
    for d in dates:
        dd = _dt.datetime.strptime(d, "%Y%m%d").date()
        ref = (dd - _dt.timedelta(days=1)).strftime("%Y%m%d")
        for s in range(n_symbols):
            sym = f"S{s}"
            history[sym].append(_bar(ref, 100, 100.5, 99.5, 100.0,
                                     v=100_000_000.0 * (1.0 + rng.uniform(0.0, 0.5))))
            # ↑ turnover jitter → non-degenerate session columns (size-aware costs vary; M7)
            if s == 0:
                hi, lo, cl = 107.0 + rng.uniform(-0.4, 0.4), 99.6, 105.0 + rng.uniform(-0.4, 0.4)
                tag = "LEAD"
            else:
                hi, lo, cl = 100.3, 95.0 + rng.uniform(-0.4, 0.4), 98.0 + rng.uniform(-0.4, 0.4)
                tag = "LAG"
            history[sym].append(_bar(d, 100, hi, lo, cl))
            entries.append(CandidateEntry(sym, d, rank=s + 1, tags=(tag, "ALL")))
    return history, entries


# ── 3. probation gate: per-cohort evidence + multi-cohort persistence ──────────────


def test_evaluate_cohort_requires_best_config_for_dsr():
    # A config that is NOT the cohort best can never clear (DSR is a best-of-N statistic).
    from stockbot.learning.measurement.reject_tracker.backtest_overfitting_runner import (
        run_overfitting_analysis,
    )

    history, entries = _persistent_leader_cohort(["20260602", "20260603", "20260604", "20260605"])
    from stockbot.learning.measurement.reject_tracker.backtest_overfitting_runner import (
        build_signal_paths,
    )

    paths = build_signal_paths(entries, forward_days=1, fetch_fn=_make_fetch(history), now_iso=_TEST_NOW)
    configs = [StrategyConfig("all"), StrategyConfig("tag:LEAD"), StrategyConfig("tag:LAG")]
    report = run_overfitting_analysis(entries, configs, paths, forward_days=1, label="c1", n_partitions=4)
    thr = ProbationThresholds()
    # the LAG config is never the best → cannot clear on DSR.
    ev_lag = evaluate_cohort_for_config("tag:LAG", report, {"LEAD": 2.0}, thr)
    assert ev_lag.clears is False
    assert any("not the cohort best_config" in r for r in ev_lag.reasons)


def test_lucky_oneshot_and_highpbo_not_promoted_but_persistent_is():
    """End-to-end-ish via the run-loop core with a relaxed bar, on a SAME-tag persistent leader.

    A real persistent LEAD wins both cohorts (clears on each) → PROMOTED. A LAG tag (never best,
    always loses) is NOT promoted. Single-cohort-only entries can't reach min_cohorts → not promoted.
    """
    # two independent 4-day windows → 2 disjoint cohorts. 4 SESSIONS per cohort is the DSR
    # structural floor (M5: n_obs = sessions, not signal rows — 2-day cohorts can no longer
    # support DSR at all, which is the honest behavior).
    # NON-ADJACENT dates: the fixture writes a flat reference bar at (date-1), and the fetch
    # stub collapses duplicate dates (dict keyed by date, last wins) — consecutive dates would
    # let a later reference bar OVERWRITE the prior date's outcome bar.
    dates = [
        "20260601", "20260603", "20260605", "20260607",
        "20260615", "20260617", "20260619", "20260621",
    ]
    history, entries = _persistent_leader_cohort(dates)
    report = _tag_report([_sig("LEAD", 2.5)])
    # relaxed bar so the persistent leader can actually clear at tiny T (the STRICT default would,
    # correctly, promote nothing here — proven separately below).
    thr = ProbationThresholds(dsr_promote=0.10, pbo_promote=0.60, min_sharpe=0.0, min_lift=1.0, min_cohorts=2)
    rec = run_improvement_loop(
        entries, report, forward_days=1, thresholds=thr, fetch_fn=_make_fetch(history),
        now_iso=_TEST_NOW,
    )
    assert rec.n_cohorts == 2
    promoted_names = {v.config_name for v in rec.promoted}
    # the persistent leader (tag:LEAD or its topk:1 equivalent) is promoted; LAG never is.
    assert "tag:LAG" not in promoted_names
    assert any(n in promoted_names for n in ("tag:LEAD", "topk:1")), promoted_names
    for v in rec.promoted:
        assert v.n_cohorts_cleared >= 2  # cleared on BOTH independent cohorts (out-of-sample)
        assert "PROMOTED" in v.summary


def test_strict_default_bar_promotes_nothing_at_tiny_t():
    # The honest §G default: at tiny T the strict DSR>0.95 bar promotes NOTHING.
    dates = ["20260602", "20260603", "20260609", "20260610"]
    history, entries = _persistent_leader_cohort(dates)
    rec = run_improvement_loop(
        entries, _tag_report([_sig("LEAD", 2.5)]), forward_days=1, fetch_fn=_make_fetch(history),
        now_iso=_TEST_NOW,
    )
    assert rec.promoted == ()
    assert rec.insufficient_evidence is True
    assert "INSUFFICIENT EVIDENCE" in rec.note


# ── 3b. small-T / single-cohort honesty ────────────────────────────────────────────


def test_single_cohort_is_insufficient_evidence():
    # all entries on ONE date → only one cohort possible → can't test out-of-sample → insufficient.
    history, entries = _persistent_leader_cohort(["20260602"])
    rec = run_improvement_loop(
        entries,
        _tag_report([_sig("LEAD", 2.5)]),
        forward_days=1,
        thresholds=ProbationThresholds(dsr_promote=0.10, pbo_promote=0.9, min_cohorts=2),
        fetch_fn=_make_fetch(history),
        now_iso=_TEST_NOW,
    )
    assert rec.n_cohorts == 1
    assert rec.promoted == ()
    assert rec.insufficient_evidence is True
    assert "only 1 cohort" in rec.note or "INSUFFICIENT" in rec.note


# ── 4. promotion record shape + JSON round-trip ────────────────────────────────────


def test_promotion_record_shape_and_json_roundtrip():
    history, entries = _persistent_leader_cohort(["20260602", "20260603", "20260609", "20260610"])
    rec = run_improvement_loop(
        entries,
        _tag_report([_sig("LEAD", 2.5)]),
        forward_days=1,
        thresholds=ProbationThresholds(dsr_promote=0.10, pbo_promote=0.6, min_cohorts=2),
        fetch_fn=_make_fetch(history),
        git_sha="deadbeef",
        now_iso=_TEST_NOW,
    )
    d = rec.to_dict()
    json.dumps(d)  # serializable
    for k in (
        "label", "generated_at_utc", "git_sha", "forward_days", "n_cohorts", "cohort_dates",
        "thresholds", "hypothesis_rationale", "n_configs_tested", "significant_tags",
        "promoted", "not_promoted", "insufficient_evidence", "note", "aibrain_trial_contract_hint",
    ):
        assert k in d
    assert d["git_sha"] == "deadbeef"
    # promoted configs carry an aibrain trial-contract HINT with the required frozen fields.
    if rec.promoted:
        hint = d["aibrain_trial_contract_hint"][0]
        for k in ("trial_id", "start", "sample_floor", "success_metric", "rollback_trigger"):
            assert k in hint
        # trial_id is a safe slug (would pass validate_state._TRIAL_ID_RE)
        import re

        assert re.match(r"\A[A-Za-z0-9._-]+\Z", hint["trial_id"])


def test_record_explains_insufficient_when_nothing_clears():
    history, entries = _persistent_leader_cohort(["20260602", "20260603", "20260609", "20260610"])
    rec = run_improvement_loop(  # strict default → nothing clears
        entries, _tag_report([_sig("LEAD", 2.5)]), forward_days=1, fetch_fn=_make_fetch(history)
    )
    assert rec.insufficient_evidence is True
    assert rec.aibrain_trial_contract_hint == ()  # no hint when nothing promoted
    assert any(v.config_name and not v.promoted for v in rec.not_promoted)


# ── 5. REUSE of the real runner (not a reimplementation) ───────────────────────────


def test_loop_calls_run_overfitting_analysis(monkeypatch):
    # Assert the loop drives the EXISTING run_overfitting_analysis (reuse, not a private copy).
    import stockbot.learning.measurement.reject_tracker.improvement_loop as mod

    calls = {"n": 0}
    real = mod.run_overfitting_analysis

    def _spy(*args, **kwargs):
        calls["n"] += 1
        return real(*args, **kwargs)

    monkeypatch.setattr(mod, "run_overfitting_analysis", _spy)
    history, entries = _persistent_leader_cohort(["20260602", "20260603", "20260609", "20260610"])
    run_improvement_loop(
        entries, _tag_report([_sig("LEAD", 2.5)]), forward_days=1, fetch_fn=_make_fetch(history),
        now_iso=_TEST_NOW,
    )
    assert calls["n"] == 2  # one per independent cohort — the runner is what measures


def test_loop_uses_shared_history_provider():
    history, entries = _persistent_leader_cohort(
        ["20260602", "20260603", "20260609", "20260610"]
    )
    calls = {"n": 0}

    def history_provider(start: str, end: str, symbol: str):
        calls["n"] += 1
        return tuple(
            DailyBar(
                date=b["date"],
                open=b["시가"],
                high=b["고가"],
                low=b["저가"],
                close=b["종가"],
                volume=b["거래량"],
            )
            for b in history[symbol]
            if start <= b["date"] <= end
        )

    run_improvement_loop(
        entries,
        _tag_report([_sig("LEAD", 2.5)]),
        forward_days=1,
        history_provider=history_provider,
        now_iso=_TEST_NOW,
    )

    assert calls["n"] > 0


def test_probation_thresholds_validation():
    with pytest.raises(ValueError):
        ProbationThresholds(min_cohorts=1)  # probation REQUIRES out-of-sample (>= 2)
    with pytest.raises(ValueError):
        ProbationThresholds(dsr_promote=1.5)
    with pytest.raises(ValueError):
        ProbationThresholds(pbo_promote=2.0)
    with pytest.raises(ValueError):
        ProbationThresholds(min_obs_per_cohort=2)  # DSR needs >= 4 obs


def test_strict_gated_files_drops_loose_gate_files(tmp_path):
    # The tag loader passes a premarket file even if scan_kst_date != trading_date; the backtest
    # loader (strict) rejects it. strict_gated_files must keep ONLY the strict-passing files, so the
    # edge signal and the measurement share one look-ahead-safe population (Codex MAJOR fix).
    from stockbot.shared.utils.atomic_json import write_json

    def _w(name, created, trading_date):
        p = tmp_path / name
        write_json(p, {
            "schema_version": "candidate.v1",
            "market": "KR",
            "trading_date": trading_date,
            "created_at_utc": created,
            "candidates": [{"symbol": "AAA", "rank": 1, "engine_votes": ["T1"]}],
        })
        return str(p)

    # same-day premarket (created 2026-06-01 23:31 UTC = 08:31 KST 06-02, trading_date 06-02) → strict OK
    good = _w("good.json", "2026-06-01T23:31:00+00:00", "2026-06-02")
    # premarket but trading_date is a LATER day → tag loader OK, backtest loader rejects (post-creation
    # entry anchor) → must be dropped.
    early = _w("early.json", "2026-05-31T23:31:00+00:00", "2026-06-02")
    gated = strict_gated_files([good, early], "KR")
    assert gated == [good]  # the early-dated file is excluded from BOTH signal and measurement


def test_adjudicate_requires_min_cohorts_even_if_one_cohort_clears():
    # Build a single fake cohort report where a config "clears" but only 1 cohort exists → not promoted.
    history, entries = _persistent_leader_cohort(["20260602", "20260603"])
    from stockbot.learning.measurement.reject_tracker.backtest_overfitting_runner import (
        build_signal_paths,
        run_overfitting_analysis,
    )

    grid = propose_hypotheses(_tag_report([_sig("LEAD", 2.5)]), topk_grid=(1,))
    paths = build_signal_paths(entries, forward_days=1, fetch_fn=_make_fetch(history), now_iso=_TEST_NOW)
    rep = run_overfitting_analysis(entries, grid.configs, paths, forward_days=1, label="only", n_partitions=4)
    thr = ProbationThresholds(dsr_promote=0.10, pbo_promote=0.9, min_cohorts=2)
    verdicts = adjudicate(grid, [rep], thr)  # only ONE cohort report
    assert all(not v.promoted for v in verdicts)  # 1 < min_cohorts=2 → nothing promotes


# ── F2 fix: held-out propose/measure split ──────────────────────────────────────────
from stockbot.learning.measurement.reject_tracker.improvement_loop import (  # noqa: E402
    split_files_propose_measure,
)
from stockbot.shared.utils.atomic_json import write_json  # noqa: E402


def _write_cand_file(tmp_path, trading_date: str, prev_day_utc: str, n: int):
    """A premarket candidate file for trading_date (created_at = prev-day 23:31 UTC = same-day 08:31
    KST → passes the strict same-day look-ahead gate)."""
    path = tmp_path / f"KR_PREMARKET_{trading_date}.json"
    write_json(path, {
        "schema_version": "candidate.v1", "market": "KR",
        "trading_date": trading_date, "created_at_utc": f"{prev_day_utc}T23:31:00+00:00",
        "candidates": [{"symbol": f"{i:06d}", "rank": i + 1, "engine_votes": ["T1"]}
                       for i in range(n)],
    })
    return str(path)


def test_holdout_split_3_dates_propose_earliest_measure_latest(tmp_path):
    f3 = _write_cand_file(tmp_path, "2026-06-03", "2026-06-02", 3)
    f4 = _write_cand_file(tmp_path, "2026-06-04", "2026-06-03", 3)
    f5 = _write_cand_file(tmp_path, "2026-06-05", "2026-06-04", 3)
    propose, measure = split_files_propose_measure([f5, f3, f4], "KR", min_measure_dates=2)
    assert propose == [f3]                 # earliest reserved for hypothesis seed
    assert set(measure) == {f4, f5}        # latest min_measure_dates held out for DSR
    assert not (set(propose) & set(measure))  # disjoint = no leakage


def test_holdout_split_too_few_dates_falls_back_to_none(tmp_path):
    f3 = _write_cand_file(tmp_path, "2026-06-03", "2026-06-02", 3)
    f4 = _write_cand_file(tmp_path, "2026-06-04", "2026-06-03", 3)
    # 2 distinct dates < 1 propose + 2 measure → cannot hold out → (None, None) → pooled fallback
    assert split_files_propose_measure([f3, f4], "KR", min_measure_dates=2) == (None, None)


def test_pooled_mode_persists_f2_caveat_in_record():
    """Codex F2: a pooled-fallback record must DECLARE it is not bias-controlled (not just log it)."""
    from stockbot.learning.measurement.reject_tracker.improvement_loop import (
        ProbationThresholds,
        build_promotion_record,
    )
    grid = propose_hypotheses(_tag_report([_sig("LEAD", 2.5)]))
    rec = build_promotion_record(
        "KR", grid, cohorts=[], cohort_reports=[], verdicts=[],
        thresholds=ProbationThresholds(), forward_days=5, git_sha=None,
        selection_mode="pooled",
    )
    assert rec.selection_mode == "pooled"
    assert rec.f2_caveat_applies is True
    assert "POOLED" in rec.note
    d = rec.to_dict()
    assert d["selection_mode"] == "pooled" and d["f2_caveat_applies"] is True


def test_heldout_mode_record_is_bias_controlled():
    from stockbot.learning.measurement.reject_tracker.improvement_loop import (
        ProbationThresholds,
        build_promotion_record,
    )
    grid = propose_hypotheses(_tag_report([_sig("LEAD", 2.5)]))
    rec = build_promotion_record(
        "KR", grid, cohorts=[], cohort_reports=[], verdicts=[],
        thresholds=ProbationThresholds(), forward_days=5, git_sha=None,
        selection_mode="held_out",
    )
    assert rec.selection_mode == "held_out"
    assert rec.f2_caveat_applies is False
    assert "POOLED" not in rec.note


def test_build_promotion_record_defaults_to_pooled():
    # audit-2 #5: held_out must be EARNED -- a call WITHOUT selection_mode defaults to the
    # conservative pooled (F2 caveat applies), never an unearned bias-controlled claim.
    from stockbot.learning.measurement.reject_tracker.improvement_loop import (
        ProbationThresholds,
        build_promotion_record,
    )
    grid = propose_hypotheses(_tag_report([_sig("LEAD", 2.5)]))
    rec = build_promotion_record(
        "KR", grid, cohorts=[], cohort_reports=[], verdicts=[],
        thresholds=ProbationThresholds(), forward_days=5, git_sha=None,
    )
    assert rec.selection_mode == "pooled"
    assert rec.f2_caveat_applies is True


def test_build_promotion_record_rejects_unknown_selection_mode():
    # audit-2 #5: a typo'd mode must fail loud, not be silently treated as bias-controlled.
    from stockbot.learning.measurement.reject_tracker.improvement_loop import (
        ProbationThresholds,
        build_promotion_record,
    )
    grid = propose_hypotheses(_tag_report([_sig("LEAD", 2.5)]))
    with pytest.raises(ValueError):
        build_promotion_record(
            "KR", grid, cohorts=[], cohort_reports=[], verdicts=[],
            thresholds=ProbationThresholds(), forward_days=5, git_sha=None,
            selection_mode="heldout",
        )


def test_replay_cohort_source_stamps_reduced_funnel():
    """SB-4: replay 코호트의 승격 증거는 축소 펀넬(수급·공시·펀더 태그 정의상 0건) 증거다 —
    record 에 cohort_source 영속 + note 에 축소 펀넬 경고가 박혀야 라이브 전략 증거로 오독되지 않는다."""
    from stockbot.learning.measurement.reject_tracker.improvement_loop import (
        ProbationThresholds,
        build_promotion_record,
    )
    grid = propose_hypotheses(_tag_report([_sig("LEAD", 2.5)]))
    rec = build_promotion_record(
        "KR", grid, cohorts=[], cohort_reports=[], verdicts=[],
        thresholds=ProbationThresholds(), forward_days=5, git_sha=None,
        cohort_source="historical_replay_reduced_funnel",
    )
    assert rec.cohort_source == "historical_replay_reduced_funnel"
    assert "REDUCED FUNNEL" in rec.note
    assert rec.to_dict()["cohort_source"] == "historical_replay_reduced_funnel"
    # default = accumulated_files (no unearned replay stamp), unknown value fails loud
    rec2 = build_promotion_record(
        "KR", grid, cohorts=[], cohort_reports=[], verdicts=[],
        thresholds=ProbationThresholds(), forward_days=5, git_sha=None,
    )
    assert rec2.cohort_source == "accumulated_files"
    assert "REDUCED FUNNEL" not in rec2.note
    with pytest.raises(ValueError):
        build_promotion_record(
            "KR", grid, cohorts=[], cohort_reports=[], verdicts=[],
            thresholds=ProbationThresholds(), forward_days=5, git_sha=None,
            cohort_source="replay",
        )


def test_cohort_boundary_embargo_removes_forward_overlap():
    """deep-review 2026-06-10 MAJOR: 인접 cohort는 날짜로는 disjoint지만 forward 윈도우가 경계를
    넘어 한 이벤트가 '독립' probation 둘을 동시 통과시킬 수 있다 → embargo_dates(fd-1)로 다음
    블록 앞 날짜를 드랍."""
    from stockbot.learning.measurement.reject_tracker.improvement_loop import split_into_cohorts

    entries = [
        CandidateEntry("A", d, rank=1, tags=("T",))
        for d in ("20260601", "20260602", "20260603", "20260604", "20260605", "20260608")
    ]
    # embargo 0(종전): cohort1={01,02,03}, cohort2={04,05,08} — 03의 fd=2 윈도우 [03,04]가 04와 겹침
    plain = split_into_cohorts(entries, n_cohorts=2)
    assert plain[1].dates[0] == "20260604"
    # embargo 1(fd=2): cohort2 앞 1날짜 드랍 → 첫 날짜 05 — 03 윈도우 [03,04]와 겹침 없음
    emb = split_into_cohorts(entries, n_cohorts=2, embargo_dates=1)
    assert emb[0].dates == ("20260601", "20260602", "20260603")
    assert emb[1].dates == ("20260605", "20260608")


def test_cohort_embargo_negative_rejected():
    from stockbot.learning.measurement.reject_tracker.improvement_loop import split_into_cohorts

    with pytest.raises(ValueError):
        split_into_cohorts([], n_cohorts=2, embargo_dates=-1)
