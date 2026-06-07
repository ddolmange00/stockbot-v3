"""Strategy-comparison DSR + PBO driver — look-ahead gating + alignment + report (injected feed)."""
from __future__ import annotations

import json

import pytest

from common.utils.atomic_json import write_json
from v3_discord.scanner.reject_tracker.backtest_overfitting_runner import (
    CandidateEntry,
    StrategyConfig,
    _forward_window_after,
    build_signal_paths,
    discover_configs,
    load_candidate_entries,
    run_overfitting_analysis,
)

# ── fake KRX history (no network) ──────────────────────────────────────────────────


class _FrameStub:
    """Minimal pandas-like frame: .empty, .columns, .index, __getitem__ → column dict."""

    def __init__(self, rows: list[dict]):
        # rows = [{"date": "YYYYMMDD", "시가":.., "고가":.., "저가":.., "종가":.., "거래량":..}, ...]
        self._rows = rows
        self.empty = not rows
        self.columns = ["시가", "고가", "저가", "종가", "거래량"]
        self.index = [r["date"] for r in rows]

    def __getitem__(self, col: str):
        return {r["date"]: r[col] for r in self._rows}


def _bar(date: str, o: float, h: float, low: float, c: float, v: float = 1000.0) -> dict:
    return {"date": date, "시가": o, "고가": h, "저가": low, "종가": c, "거래량": v}


def _make_fetch(history: dict[str, list[dict]]):
    """history = {symbol: [bar dicts chronological]} → fetch_fn(start, end, ticker) frame stub
    sliced to [start, end] inclusive (YYYYMMDD string compare)."""

    def fetch_fn(start: str, end: str, ticker: str):
        bars = [b for b in history.get(ticker, []) if start <= b["date"] <= end]
        return _FrameStub(bars)

    return fetch_fn


# ── _forward_window_after (look-ahead gate) ────────────────────────────────────────


def test_forward_window_entry_is_prior_close_forward_includes_entry_session():
    from common.market_data.daily_bar import DailyBar

    bars = [
        DailyBar("20260601", 100, 101, 99, 98.0, 1),    # PRIOR session → reference close 98
        DailyBar("20260602", 100, 106, 100, 105.0, 1),  # ENTRY DATE session = forward +0
        DailyBar("20260603", 105, 108, 104, 107.0, 1),  # forward +1
    ]
    win = _forward_window_after(bars, "20260602", forward_days=5)
    assert win is not None
    ref_close, highs, lows, closes = win
    assert ref_close == 98.0                    # PRIOR session close (the scan saw this)
    assert highs == [106, 108]                  # entry_date session ONWARD (unseen at premarket)
    assert closes == [105.0, 107.0]
    assert lows == [100, 104]


def test_forward_window_none_without_prior_reference():
    from common.market_data.daily_bar import DailyBar

    bars = [  # no bar with date < entry_date → no reference
        DailyBar("20260602", 100, 106, 100, 105.0, 1),
        DailyBar("20260603", 105, 108, 104, 107.0, 1),
    ]
    assert _forward_window_after(bars, "20260602", forward_days=5) is None


def test_forward_window_none_without_forward_bars():
    from common.market_data.daily_bar import DailyBar

    bars = [DailyBar("20260601", 100, 102, 99, 100.0, 1)]  # prior only, no entry-onward forward
    assert _forward_window_after(bars, "20260602", forward_days=5) is None


def test_forward_window_respects_forward_days_cap():
    from common.market_data.daily_bar import DailyBar

    bars = [DailyBar("20260601", 100, 101, 99, 100.0, 1)] + [
        DailyBar(f"2026060{2+i}", 100, 100 + i, 99, 100.0 + i, 1) for i in range(5)
    ]
    win = _forward_window_after(bars, "20260602", forward_days=2)
    _, highs, _, _ = win
    assert len(highs) == 2  # capped at forward_days (entry_date session + 1)


# ── build_signal_paths reuses fetch_ohlcv_history, omits no-forward symbols ─────────


def test_build_signal_paths_injected_fetch():
    history = {
        "AAA": [
            _bar("20260601", 100, 101, 99, 100.0),   # PRIOR session → reference close 100
            _bar("20260602", 100, 106, 100, 105.0),  # entry_date session +6% high → UPPER
            _bar("20260603", 105, 107, 104, 106.0),
        ],
        "BBB": [_bar("20260602", 50, 51, 49, 50.0)],  # no PRIOR session → omitted (no reference)
    }
    entries = [
        CandidateEntry("AAA", "20260602", rank=1, tags=("T1",)),
        CandidateEntry("BBB", "20260602", rank=2, tags=("T2",)),
    ]
    paths = build_signal_paths(entries, forward_days=5, fetch_fn=_make_fetch(history))
    assert set(paths) == {("AAA", "20260602")}      # BBB omitted honestly (no prior reference)
    p = paths[("AAA", "20260602")]
    assert p.entry_price == 100.0                   # PRIOR session close
    assert list(p.highs) == [106, 107]              # entry_date session onward


# ── load_candidate_entries look-ahead gate (premarket only) ────────────────────────


def _write_candidate_file(tmp_path, created_at_utc: str, trading_date: str, cands: list[dict]):
    path = tmp_path / "cand.json"
    write_json(path, {
        "schema_version": "candidate.v1",
        "market": "KR",
        "trading_date": trading_date,
        "created_at_utc": created_at_utc,
        "candidates": cands,
    })
    return str(path)


def test_load_candidate_entries_accepts_premarket(tmp_path):
    # created before 09:00 KST (= 00:00 UTC) on the trading_date → eligible
    path = _write_candidate_file(
        tmp_path, "2026-06-01T23:31:00+00:00", "2026-06-02",
        [{"symbol": "AAA", "rank": 1, "engine_votes": ["T1", "T2"]}],
    )
    entries = load_candidate_entries(path, "KR")
    assert len(entries) == 1
    assert entries[0].symbol == "AAA"
    assert entries[0].entry_date == "20260602"
    assert entries[0].tags == ("T1", "T2")


def test_load_candidate_entries_rejects_intraday(tmp_path):
    # created at 10:00 KST (= 01:00 UTC) on the trading_date → look-ahead unsafe → skipped
    path = _write_candidate_file(
        tmp_path, "2026-06-02T01:00:00+00:00", "2026-06-02",
        [{"symbol": "AAA", "rank": 1, "engine_votes": ["T1"]}],
    )
    assert load_candidate_entries(path, "KR") == []


def test_load_candidate_entries_rejects_early_dated_file(tmp_path):
    # premarket (08:31 KST 2026-06-01) but trading_date is a LATER day (2026-06-02): passes the
    # time-of-day gate, but the entry anchor (last session < entry_date) would be a close that did
    # not exist at file creation → contaminates the measurement. scan_kst != trading_date is unsafe
    # in BOTH directions (Codex 종합감사 MAJOR).
    path = _write_candidate_file(
        tmp_path, "2026-05-31T23:31:00+00:00", "2026-06-02",
        [{"symbol": "AAA", "rank": 1, "engine_votes": ["T1"]}],
    )
    assert load_candidate_entries(path, "KR") == []


def test_load_candidate_entries_skips_bad_date_and_missing_symbol(tmp_path):
    path = _write_candidate_file(
        tmp_path, "2026-06-01T23:31:00+00:00", "not-a-date",
        [{"symbol": "AAA", "rank": 1}],
    )
    assert load_candidate_entries(path, "KR") == []


# ── discover_configs ───────────────────────────────────────────────────────────────


def test_discover_configs_one_per_tag_plus_baseline_and_topk():
    entries = [
        CandidateEntry("AAA", "20260602", 1, ("T1", "T2")),
        CandidateEntry("BBB", "20260602", 2, ("T2", "T3")),
    ]
    configs = discover_configs(entries, topk=3)
    names = {c.name for c in configs}
    assert names == {"all", "topk:3", "tag:T1", "tag:T2", "tag:T3"}


def test_strategy_config_selection():
    cand = {"engine_votes": ["T1", "T2"]}
    assert StrategyConfig("all").selects(cand, 5) is True
    assert StrategyConfig("tag:T1").selects(cand, 5) is True
    assert StrategyConfig("tag:ZZ").selects(cand, 5) is False
    assert StrategyConfig("topk:3").selects(cand, 2) is True
    assert StrategyConfig("topk:3").selects(cand, 4) is False
    with pytest.raises(ValueError):
        StrategyConfig("garbage").selects(cand, 1)


# ── run_overfitting_analysis: alignment + DSR + PBO ────────────────────────────────


def _winner_history(n_days: int, n_symbols: int, leader_idx: int = 0):
    """Build a CONTINUOUS daily series per symbol (so each entry has a PRIOR session reference).

    One candidate entry per (symbol, day). The leader symbol consistently wins big on each
    entry_date session (high > +5% net target, no stop hit → UPPER); laggers consistently lose
    (stop hit → LOWER). The entry reference is the prior session's close — kept near 100 every day
    so the win/loss percentages stay consistent. Small per-day jitter keeps sub-sample Sharpes
    non-degenerate. Returns (history, entries)."""
    import datetime as _dt
    import random as _r

    rng = _r.Random(42)
    history: dict[str, list[dict]] = {sym: [] for sym in (f"S{s}" for s in range(n_symbols))}
    entries: list[CandidateEntry] = []
    # Entry days are the ODD slots; each is preceded by a flat ~100-close reference bar (EVEN slot),
    # so every entry's prior-session reference is ~100 regardless of the entry-day outcome.
    start = _dt.date(2026, 6, 1)
    for day in range(n_days):
        ref_date = (start + _dt.timedelta(days=2 * day)).strftime("%Y%m%d")      # reference, flat
        ent_date = (start + _dt.timedelta(days=2 * day + 1)).strftime("%Y%m%d")  # entry_date outcome
        for s in range(n_symbols):
            sym = f"S{s}"
            history[sym].append(_bar(ref_date, 100, 100.5, 99.5, 100.0))  # flat reference
            if s == leader_idx:
                high = 107.0 + rng.uniform(-0.5, 0.5)   # well past +5% net target
                low = 99.5 + rng.uniform(-0.2, 0.2)     # never trips the -3% stop → UPPER win
                close = 105.0 + rng.uniform(-0.5, 0.5)
            else:
                high = 100.3 + rng.uniform(-0.2, 0.2)   # never reaches target
                low = 95.0 + rng.uniform(-0.5, 0.5)     # trips -3% stop → LOWER loss
                close = 98.0 + rng.uniform(-0.5, 0.5)
            history[sym].append(_bar(ent_date, 100, high, low, close))  # entry_date session bar
            tag = "LEAD" if s == leader_idx else "LAG"
            entries.append(CandidateEntry(sym, ent_date, rank=s + 1, tags=(tag, "ALL")))
    return history, entries


def test_run_overfitting_analysis_robust_leader_pbo_zero():
    # a genuinely robust leader wins IS and OS on every split → PBO == 0 (no overfitting).
    history, entries = _winner_history(n_days=10, n_symbols=4, leader_idx=0)
    paths = build_signal_paths(entries, forward_days=1, fetch_fn=_make_fetch(history))
    configs = discover_configs(entries, topk=1)
    report = run_overfitting_analysis(
        entries, configs, paths, forward_days=1, n_partitions=4,
    )
    # the LEAD-tag config (or its equivalent topk:1) should be the best per-period Sharpe.
    assert report.best_config in ("tag:LEAD", "topk:1")
    assert report.best_sharpe is not None
    # genuinely robust leader generalizes every split → PBO exactly 0.
    assert report.pbo is not None
    assert report.pbo["pbo"] == 0.0
    assert report.pbo["n_combinations"] > 0
    assert report.pbo["n_skipped"] == 0
    # DSR is computed (deflated by N trials); with high trial-Sharpe dispersion it need not clear 0.95.
    assert report.deflated_sharpe_ratio is not None
    assert report.expected_max_sharpe is not None
    # report round-trips to JSON-serializable dict
    json.dumps(report.to_dict())
    assert "SMALL-SAMPLE" in report.caveat


def _noise_history(n_days: int, n_symbols: int, seed: int = 11):
    """Random-walk-ish history: each entry-date session is a coin-flip win/loss, no persistent
    leader. The IS-best config is random → it should NOT generalize OS (PBO meaningfully > 0)."""
    import datetime as _dt
    import random as _r

    rng = _r.Random(seed)
    history: dict[str, list[dict]] = {f"S{s}": [] for s in range(n_symbols)}
    entries: list[CandidateEntry] = []
    start = _dt.date(2026, 6, 1)
    for day in range(n_days):
        ref_date = (start + _dt.timedelta(days=2 * day)).strftime("%Y%m%d")
        ent_date = (start + _dt.timedelta(days=2 * day + 1)).strftime("%Y%m%d")
        for s in range(n_symbols):
            sym = f"S{s}"
            history[sym].append(_bar(ref_date, 100, 100.5, 99.5, 100.0))
            if rng.random() < 0.5:  # coin-flip win
                high, low, close = 107.0 + rng.uniform(-1, 1), 99.0, 105.0 + rng.uniform(-1, 1)
            else:                    # coin-flip loss
                high, low, close = 100.4, 95.0 + rng.uniform(-1, 1), 98.0 + rng.uniform(-1, 1)
            history[sym].append(_bar(ent_date, 100, high, low, close))
            entries.append(CandidateEntry(sym, ent_date, rank=s + 1, tags=(f"TAG{s}", "ALL")))
    return history, entries


def test_run_overfitting_analysis_noise_pbo_nonzero_on_average():
    # No persistent edge → IS-winner is luck → mean PBO across seeds well above the robust 0.
    pbos = []
    for seed in range(12):
        history, entries = _noise_history(n_days=12, n_symbols=4, seed=seed)
        paths = build_signal_paths(entries, forward_days=1, fetch_fn=_make_fetch(history))
        configs = discover_configs(entries, topk=1)
        report = run_overfitting_analysis(entries, configs, paths, forward_days=1, n_partitions=4)
        if report.pbo is not None and report.pbo["pbo"] is not None:
            pbos.append(report.pbo["pbo"])
    assert pbos, "expected at least some scorable noise cohorts"
    assert sum(pbos) / len(pbos) > 0.0  # noise overfits at least sometimes (vs robust's flat 0)


def test_run_overfitting_analysis_matrix_alignment_pads_unselected():
    # tag-config selects a subset; the TxN matrix pads 0.0 where a config didn't select a signal.
    history, entries = _winner_history(n_days=6, n_symbols=3, leader_idx=0)
    paths = build_signal_paths(entries, forward_days=1, fetch_fn=_make_fetch(history))
    configs = [StrategyConfig("all"), StrategyConfig("tag:LEAD"), StrategyConfig("tag:LAG")]
    report = run_overfitting_analysis(entries, configs, paths, forward_days=1, n_partitions=4)
    by_name = {c.name: c for c in report.configs}
    # n_obs = total distinct signals; "all" selects all of them
    assert by_name["all"].n_signals == report.n_obs
    # LEAD selects only the leader (one per day) = n_days
    assert by_name["tag:LEAD"].n_signals == 6
    assert by_name["tag:LAG"].n_signals == 12  # 2 laggers x 6 days


def test_run_overfitting_analysis_handles_tiny_t_without_crash():
    # 2 signals only → too small for DSR (needs >=4 obs); should report Nones, not crash.
    history = {
        "AAA": [  # prior 20260609 → reference; entry 20260610 session
            _bar("20260609", 100, 101, 99, 100.0),
            _bar("20260610", 100, 106, 99, 105.0),
        ],
        "BBB": [
            _bar("20260609", 50, 51, 49, 50.0),
            _bar("20260610", 50, 53, 49, 52.0),
        ],
    }
    entries = [
        CandidateEntry("AAA", "20260610", 1, ("T1",)),
        CandidateEntry("BBB", "20260610", 2, ("T2",)),
    ]
    paths = build_signal_paths(entries, forward_days=1, fetch_fn=_make_fetch(history))
    configs = discover_configs(entries, topk=1)
    report = run_overfitting_analysis(entries, configs, paths, forward_days=1)
    assert report.n_obs == 2
    # T=2 can split into S=2; but DSR needs >=4 obs on the best config → None
    assert report.deflated_sharpe_ratio is None
    json.dumps(report.to_dict())


# ── rank-IC + purged-CPCV split wiring (information_coefficient + cross_validation) ───


def test_compute_rank_ic_positive_when_rank_predicts_return():
    from v3_discord.scanner.reject_tracker.backtest_overfitting_runner import (
        CandidateEntry,
        compute_rank_ic,
    )

    # one date, 3 names: rank 1 (best) has the highest net, rank 3 the lowest → IC = +1.0.
    key_meta = {
        ("A", "20260602"): CandidateEntry("A", "20260602", rank=1, tags=()),
        ("B", "20260602"): CandidateEntry("B", "20260602", rank=2, tags=()),
        ("C", "20260602"): CandidateEntry("C", "20260602", rank=3, tags=()),
    }
    signal_net = {
        ("A", "20260602"): 5.0,
        ("B", "20260602"): 2.0,
        ("C", "20260602"): -1.0,
    }
    per_date, ir, mean_ic = compute_rank_ic(key_meta, signal_net)
    assert per_date == [("20260602", pytest.approx(1.0))]
    assert mean_ic == pytest.approx(1.0)
    assert ir is None  # only one date → ICIR undefined (needs >= 2)


def test_compute_rank_ic_negative_when_rank_anticorrelated():
    from v3_discord.scanner.reject_tracker.backtest_overfitting_runner import (
        CandidateEntry,
        compute_rank_ic,
    )

    key_meta = {
        ("A", "20260602"): CandidateEntry("A", "20260602", rank=1, tags=()),
        ("B", "20260602"): CandidateEntry("B", "20260602", rank=2, tags=()),
        ("C", "20260602"): CandidateEntry("C", "20260602", rank=3, tags=()),
    }
    # best rank has WORST return → IC = -1.0 (the ranking is anti-informative).
    signal_net = {
        ("A", "20260602"): -1.0,
        ("B", "20260602"): 2.0,
        ("C", "20260602"): 5.0,
    }
    per_date, _ir, mean_ic = compute_rank_ic(key_meta, signal_net)
    assert per_date[0][1] == pytest.approx(-1.0)
    assert mean_ic == pytest.approx(-1.0)


def test_compute_rank_ic_icir_across_two_dates():
    from v3_discord.scanner.reject_tracker.backtest_overfitting_runner import (
        CandidateEntry,
        compute_rank_ic,
    )

    key_meta = {
        ("A", "20260602"): CandidateEntry("A", "20260602", rank=1, tags=()),
        ("B", "20260602"): CandidateEntry("B", "20260602", rank=2, tags=()),
        ("C", "20260603"): CandidateEntry("C", "20260603", rank=1, tags=()),
        ("D", "20260603"): CandidateEntry("D", "20260603", rank=2, tags=()),
    }
    signal_net = {
        ("A", "20260602"): 3.0, ("B", "20260602"): 1.0,   # IC +1
        ("C", "20260603"): 4.0, ("D", "20260603"): 2.0,   # IC +1
    }
    per_date, ir, mean_ic = compute_rank_ic(key_meta, signal_net)
    assert len(per_date) == 2
    assert mean_ic == pytest.approx(1.0)
    # both ICs identical (1.0) → zero variance → ICIR undefined (honest None).
    assert ir is None


def test_compute_rank_ic_skips_degenerate_cross_section():
    from v3_discord.scanner.reject_tracker.backtest_overfitting_runner import (
        CandidateEntry,
        compute_rank_ic,
    )

    # single-name date → can't form an IC; equal-net date → spearman None. Both skipped.
    key_meta = {
        ("A", "20260602"): CandidateEntry("A", "20260602", rank=1, tags=()),
        ("B", "20260603"): CandidateEntry("B", "20260603", rank=1, tags=()),
        ("C", "20260603"): CandidateEntry("C", "20260603", rank=2, tags=()),
    }
    signal_net = {
        ("A", "20260602"): 3.0,
        ("B", "20260603"): 2.0, ("C", "20260603"): 2.0,  # equal net → undefined IC
    }
    per_date, ir, mean_ic = compute_rank_ic(key_meta, signal_net)
    assert per_date == []
    assert ir is None and mean_ic is None


def test_purged_pbo_splits_session_aware_purge():
    from math import comb

    from v3_discord.scanner.reject_tracker.backtest_overfitting_runner import purged_pbo_splits

    # 12 rows over 4 distinct sessions, 3 rows per session (multi-symbol days). 4 partitions of 3
    # rows each → each partition == one session. forward_days=2 → label span = 1 session.
    row_dates = (
        ["20260601"] * 3 + ["20260602"] * 3 + ["20260603"] * 3 + ["20260604"] * 3
    )
    splits = purged_pbo_splits(row_dates, n_partitions=4, forward_days=2, embargo_sessions=1)
    assert len(splits) == comb(4, 2)  # k_test = 2 → C(4,2)=6
    session_of = {d: i for i, d in enumerate(sorted(set(row_dates)))}
    for train_idx, test_idx in splits:
        assert set(train_idx).isdisjoint(test_idx)
        test_sessions = {session_of[row_dates[i]] for i in test_idx}
        for i in train_idx:
            s = session_of[row_dates[i]]
            # no train row whose 2-session label [s, s+1] overlaps a test session (look-ahead),
            assert not any(ts - 1 <= s <= ts for ts in test_sessions)
            # and no train row inside the 1-session embargo after the last test session.
            assert s != max(test_sessions) + 1


def test_purged_pbo_splits_rejects_bad_params():
    from v3_discord.scanner.reject_tracker.backtest_overfitting_runner import purged_pbo_splits

    dates = ["20260601"] * 12
    with pytest.raises(ValueError):
        purged_pbo_splits(dates, n_partitions=3, forward_days=2)   # odd partitions
    with pytest.raises(ValueError):
        purged_pbo_splits(["20260601"] * 2, n_partitions=4, forward_days=2)  # too few rows
    with pytest.raises(ValueError):
        purged_pbo_splits(dates, n_partitions=4, forward_days=0)   # forward_days < 1


def test_compute_purged_pbo_runs_over_splits():
    from v3_discord.scanner.reject_tracker.backtest_overfitting_runner import (
        compute_purged_pbo,
        purged_pbo_splits,
    )

    # 8 rows / 2 configs, two sessions. Build a small noisy matrix; just assert the consumer runs
    # and returns a well-formed dict (numbers are uninformative at tiny T — that's the point).
    matrix = [
        [0.5, -0.2], [0.3, 0.1], [-0.4, 0.6], [0.2, -0.1],
        [0.1, 0.3], [-0.3, 0.2], [0.4, -0.5], [0.0, 0.1],
    ]
    row_dates = ["20260601"] * 4 + ["20260602"] * 4
    splits = purged_pbo_splits(row_dates, n_partitions=4, forward_days=1, embargo_sessions=0)
    out = compute_purged_pbo(matrix, splits)
    assert out is not None
    assert set(out) == {"pbo", "n_combinations", "n_skipped", "logit_mean"}
    if out["pbo"] is not None:
        assert 0.0 <= out["pbo"] <= 1.0


def test_report_to_dict_has_ic_and_purged_pbo_fields():
    from common.quant.backtest import SignalPath
    from v3_discord.scanner.reject_tracker.backtest_overfitting_runner import (
        CandidateEntry,
        run_overfitting_analysis,
    )

    entries = [
        CandidateEntry("A", "20260602", rank=1, tags=("T",)),
        CandidateEntry("B", "20260602", rank=2, tags=()),
    ]
    paths = {
        ("A", "20260602"): SignalPath(100.0, [106], [104], [105]),
        ("B", "20260602"): SignalPath(100.0, [101], [98], [99]),
    }
    report = run_overfitting_analysis(
        entries, [StrategyConfig("all"), StrategyConfig("tag:T")], paths, forward_days=2
    )
    d = report.to_dict()
    for k in ("rank_ic_per_date", "rank_icir", "rank_ic_mean", "purged_pbo"):
        assert k in d
