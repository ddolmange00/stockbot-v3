"""Strategy-comparison DSR + PBO driver — look-ahead gating + alignment + report (injected feed)."""
from __future__ import annotations

import json

import pytest

from stockbot.learning.backtest import SignalPath
from stockbot.learning.measurement.reject_tracker.backtest_overfitting_runner import (
    CandidateEntry,
    StrategyConfig,
    _forward_window_after,
    build_signal_paths,
    discover_configs,
    load_candidate_entries,
    run_overfitting_analysis,
)
from stockbot.shared.utils.atomic_json import write_json

# ── fake KRX history (no network) ──────────────────────────────────────────────────



_TEST_NOW = "2026-12-31T10:00:00+00:00"  # all fixture forward sessions complete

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


def _bar(date: str, o: float, h: float, low: float, c: float, v: float = 100_000_000.0) -> dict:
    # default volume → prior-session turnover ~1e10 KRW (liquid tier): the size-aware cost
    # rebase (audit M7) stays near its liquid floor so label/ordering assertions are stable.
    return {"date": date, "시가": o, "고가": h, "저가": low, "종가": c, "거래량": v}


def _make_fetch(history: dict[str, list[dict]]):
    """history = {symbol: [bar dicts chronological]} → fetch_fn(start, end, ticker) frame stub
    sliced to [start, end] inclusive (YYYYMMDD string compare)."""

    def fetch_fn(start: str, end: str, ticker: str):
        bars = [b for b in history.get(ticker, []) if start <= b["date"] <= end]
        return _FrameStub(bars)

    return fetch_fn


# ── _forward_window_after (look-ahead gate) ────────────────────────────────────────


def test_forward_window_default_entry_is_entry_session_open():
    """audit 2026-06-10 M6: default entry basis = the entry-date session's OPEN (the first FILLABLE
    price for a premarket decision) — the prior-close basis credited the overnight gap to the
    signal. Forward bars still start at the entry-date session (unseen at premarket)."""
    from stockbot.shared.contracts.daily_bar import DailyBar

    bars = [
        DailyBar("20260601", 100, 101, 99, 98.0, 1000),  # PRIOR session (turnover proxy source)
        DailyBar("20260602", 100, 106, 100, 105.0, 1),   # ENTRY DATE session = forward +0
        DailyBar("20260603", 105, 108, 104, 107.0, 1),   # forward +1
    ]
    win = _forward_window_after(bars, "20260602", forward_days=5)
    assert win is not None
    entry_ref, highs, lows, closes, opens, turnover = win
    assert entry_ref == 100.0                   # entry-date OPEN (fillable, gap excluded)
    assert opens == [100, 105]                  # forward bar OPENS (gap-through stop input)
    assert highs == [106, 108]                  # entry_date session ONWARD (unseen at premarket)
    assert closes == [105.0, 107.0]
    assert lows == [100, 104]
    assert turnover == 98.0 * 1000              # prior close x volume (the liquidity the scan saw)


def test_forward_window_prior_close_basis_kept_for_diagnostics():
    """entry_basis='prior_close' preserves the scan-information basis (tag_verdict's convention)."""
    from stockbot.shared.contracts.daily_bar import DailyBar

    bars = [
        DailyBar("20260601", 100, 101, 99, 98.0, 1),
        DailyBar("20260602", 100, 106, 100, 105.0, 1),
    ]
    win = _forward_window_after(bars, "20260602", forward_days=5, entry_basis="prior_close")
    assert win is not None
    assert win[0] == 98.0                       # PRIOR session close (what the scan saw)


def test_forward_window_none_without_prior_reference():
    from stockbot.shared.contracts.daily_bar import DailyBar

    bars = [  # no bar with date < entry_date → no reference
        DailyBar("20260602", 100, 106, 100, 105.0, 1),
        DailyBar("20260603", 105, 108, 104, 107.0, 1),
    ]
    assert _forward_window_after(bars, "20260602", forward_days=5) is None


def test_forward_window_none_without_forward_bars():
    from stockbot.shared.contracts.daily_bar import DailyBar

    bars = [DailyBar("20260601", 100, 102, 99, 100.0, 1)]  # prior only, no entry-onward forward
    assert _forward_window_after(bars, "20260602", forward_days=5) is None


def test_forward_window_respects_forward_days_cap():
    from stockbot.shared.contracts.daily_bar import DailyBar

    bars = [DailyBar("20260601", 100, 101, 99, 100.0, 1)] + [
        DailyBar(f"2026060{2+i}", 100, 100 + i, 99, 100.0 + i, 1) for i in range(5)
    ]
    win = _forward_window_after(bars, "20260602", forward_days=2)
    _, highs, _, _, _, _ = win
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
    # forward_days=2: the completeness gate requires the FULL horizon to have elapsed —
    # AAA's fixture has exactly 2 forward bars (entry session + 1).
    paths = build_signal_paths(entries, forward_days=2, fetch_fn=_make_fetch(history), now_iso=_TEST_NOW)
    assert set(paths) == {("AAA", "20260602")}      # BBB omitted honestly (no prior reference)
    p = paths[("AAA", "20260602")]
    assert p.entry_price == 100.0                   # entry-date session OPEN (M6 default basis)
    assert p.turnover_krw == 100.0 * 100_000_000.0  # prior close x volume (M7 cost input)
    assert list(p.highs) == [106, 107]              # entry_date session onward


def test_build_signal_paths_requires_an_explicit_bar_source():
    """소스를 안 주면 fail-loud — 구 기본값(pykrx + KRX MDC 로그인)은 DK-18 S8-c 에서 삭제했다.

    "인자를 빼먹으면 조용히 네트워크를 탄다"가 이 클래스의 결함이었다: 오프라인이라 믿은 측정이
    자격증명에 의존하고, 계정이 죽으면 측정이 조용히 0건이 된다.
    """
    entries = [CandidateEntry("AAA", "20260602", rank=1, tags=("T1",))]

    with pytest.raises(ValueError, match="bar source is required"):
        build_signal_paths(entries, forward_days=2, now_iso=_TEST_NOW)


def test_build_signal_paths_accepts_the_archive_history_seam():
    """운영 배선 형태 그대로: ``ArchiveBarSource.history_fn`` 시그니처(파싱된 DailyBar 튜플) 주입."""
    from stockbot.shared.contracts.daily_bar import DailyBar

    bars = (
        DailyBar("20260601", open=100.0, high=101.0, low=99.0, close=100.0, volume=100_000_000.0),
        DailyBar("20260602", open=100.0, high=106.0, low=100.0, close=105.0, volume=100_000_000.0),
        DailyBar("20260603", open=105.0, high=107.0, low=104.0, close=106.0, volume=100_000_000.0),
    )
    calls: list[tuple[str, str, str]] = []

    def history_fn(start: str, end: str, ticker: str):
        calls.append((start, end, ticker))
        return tuple(b for b in bars if start <= b.date <= end)

    entries = [CandidateEntry("AAA", "20260602", rank=1, tags=("T1",))]
    paths = build_signal_paths(
        entries, forward_days=2, history_provider=history_fn, now_iso=_TEST_NOW
    )

    assert set(paths) == {("AAA", "20260602")}
    assert list(paths[("AAA", "20260602")].highs) == [106.0, 107.0]
    assert calls and calls[0][2] == "AAA"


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
            history[sym].append(_bar(ref_date, 100, 100.5, 99.5, 100.0,
                                     v=100_000_000.0 * (1.0 + rng.uniform(0.0, 0.5))))
            # ↑ per-signal turnover jitter → size-aware costs differ slightly per signal, so
            # session-sum columns are non-degenerate (M5/M7: barrier returns quantize; a
            # constant column has an undefined Sharpe — realistic costs vary per name).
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
    paths = build_signal_paths(entries, forward_days=1, fetch_fn=_make_fetch(history), now_iso=_TEST_NOW)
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
        paths = build_signal_paths(entries, forward_days=1, fetch_fn=_make_fetch(history), now_iso=_TEST_NOW)
        configs = discover_configs(entries, topk=1)
        report = run_overfitting_analysis(entries, configs, paths, forward_days=1, n_partitions=4)
        if report.pbo is not None and report.pbo["pbo"] is not None:
            pbos.append(report.pbo["pbo"])
    assert pbos, "expected at least some scorable noise cohorts"
    assert sum(pbos) / len(pbos) > 0.0  # noise overfits at least sometimes (vs robust's flat 0)


def test_run_overfitting_analysis_matrix_alignment_pads_unselected():
    # tag-config selects a subset; the TxN matrix pads 0.0 where a config didn't select a signal.
    history, entries = _winner_history(n_days=6, n_symbols=3, leader_idx=0)
    paths = build_signal_paths(entries, forward_days=1, fetch_fn=_make_fetch(history), now_iso=_TEST_NOW)
    configs = [StrategyConfig("all"), StrategyConfig("tag:LEAD"), StrategyConfig("tag:LAG")]
    report = run_overfitting_analysis(entries, configs, paths, forward_days=1, n_partitions=4)
    by_name = {c.name: c for c in report.configs}
    # n_signal_rows = total distinct signals; "all" selects all of them. n_obs = SESSIONS (M5).
    assert by_name["all"].n_signals == report.n_signal_rows
    assert report.n_obs == 6  # 6 distinct entry sessions (periods)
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
    paths = build_signal_paths(entries, forward_days=1, fetch_fn=_make_fetch(history), now_iso=_TEST_NOW)
    configs = discover_configs(entries, topk=1)
    report = run_overfitting_analysis(entries, configs, paths, forward_days=1)
    assert report.n_obs == 1          # both signals share ONE session (M5: periods = sessions)
    assert report.n_signal_rows == 2
    # T=1 session: too small for DSR (needs >=4 sessions) → None
    assert report.deflated_sharpe_ratio is None
    json.dumps(report.to_dict())


# ── rank-IC + purged-CPCV split wiring (information_coefficient + cross_validation) ───


def test_compute_rank_ic_positive_when_rank_predicts_return():
    from stockbot.learning.measurement.reject_tracker.backtest_overfitting_runner import (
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
    from stockbot.learning.measurement.reject_tracker.backtest_overfitting_runner import (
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
    from stockbot.learning.measurement.reject_tracker.backtest_overfitting_runner import (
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
    from stockbot.learning.measurement.reject_tracker.backtest_overfitting_runner import (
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

    from stockbot.learning.measurement.reject_tracker.backtest_overfitting_runner import (
        purged_pbo_splits,
    )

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
    from stockbot.learning.measurement.reject_tracker.backtest_overfitting_runner import (
        purged_pbo_splits,
    )

    dates = ["20260601"] * 12
    with pytest.raises(ValueError):
        purged_pbo_splits(dates, n_partitions=3, forward_days=2)   # odd partitions
    with pytest.raises(ValueError):
        purged_pbo_splits(["20260601"] * 2, n_partitions=4, forward_days=2)  # too few rows
    with pytest.raises(ValueError):
        purged_pbo_splits(dates, n_partitions=4, forward_days=0)   # forward_days < 1


def test_compute_purged_pbo_runs_over_splits():
    from stockbot.learning.measurement.reject_tracker.backtest_overfitting_runner import (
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
    from stockbot.learning.measurement.reject_tracker.backtest_overfitting_runner import (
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


# ── Multi-horizon edge measurement (run_multi_horizon_analysis) ─────────────────────


def _multibar_history(n_days: int, n_symbols: int, touch_bar: int, max_bar: int, leader_idx=0):
    """Multi-FORWARD-bar history where the LEADER's +5% target is touched only at ``touch_bar``
    (0-based forward index). Each entry-date session is followed by ``max_bar`` forward sessions so
    every horizon up to ``max_bar+1`` has bars to truncate. Laggers never touch (drift flat).

    The leader carries a horizon-DEPENDENT edge: horizons <= touch_bar see no UPPER (VERTICAL near
    flat), horizons > touch_bar see the UPPER win. Returns (history, entries)."""
    import datetime as _dt
    import random as _r

    rng = _r.Random(7)
    history: dict[str, list[dict]] = {f"S{s}": [] for s in range(n_symbols)}
    entries: list[CandidateEntry] = []
    start = _dt.date(2026, 1, 1)
    # day blocks spaced so a reference bar + (max_bar+1) forward bars never overlap the next entry.
    span = max_bar + 3
    for day in range(n_days):
        base = start + _dt.timedelta(days=span * day)
        ref_date = base.strftime("%Y%m%d")
        ent_date = (base + _dt.timedelta(days=1)).strftime("%Y%m%d")
        for s in range(n_symbols):
            sym = f"S{s}"
            history[sym].append(_bar(ref_date, 100, 100.5, 99.5, 100.0,
                                     v=100_000_000.0 * (1.0 + rng.uniform(0.0, 0.5))))
            # ↑ per-signal turnover jitter → size-aware costs differ slightly per signal, so
            # session-sum columns are non-degenerate (M5/M7: barrier returns quantize; a
            # constant column has an undefined Sharpe — realistic costs vary per name).
            for k in range(max_bar + 1):  # forward bars (entry_date session = k 0, then onward)
                d = (base + _dt.timedelta(days=1 + k)).strftime("%Y%m%d")
                if s == leader_idx and k == touch_bar:
                    high = 107.0 + rng.uniform(-0.3, 0.3)   # +5% net target hit at touch_bar
                    low = 99.5
                    close = 105.0 + rng.uniform(-0.3, 0.3)
                else:
                    high = 100.4 + rng.uniform(-0.2, 0.2)   # never reaches target
                    low = 99.0 + rng.uniform(-0.2, 0.2)     # never trips the -3% stop
                    close = 100.0 + rng.uniform(-0.2, 0.2)
                history[sym].append(_bar(d, 100, high, low, close))
            tag = "LEAD" if s == leader_idx else "LAG"
            entries.append(CandidateEntry(sym, ent_date, rank=s + 1, tags=(tag, "ALL")))
    return history, entries


def test_multi_horizon_finds_horizon_dependent_edge():
    from stockbot.learning.measurement.reject_tracker.backtest_overfitting_runner import (
        run_multi_horizon_analysis,
    )

    # leader touches +5% only at forward bar index 2 (= 3rd forward session). So horizon 1 sees no
    # win (VERTICAL flat), horizon 3+ sees UPPER. The per-horizon grid must reflect that.
    history, entries = _multibar_history(n_days=8, n_symbols=3, touch_bar=2, max_bar=9)
    paths = build_signal_paths(entries, forward_days=10, fetch_fn=_make_fetch(history), now_iso=_TEST_NOW)
    configs = discover_configs(entries, topk=1)
    rep = run_multi_horizon_analysis(entries, configs, paths, horizons=[1, 3, 5, 10])

    assert rep.horizons == (1, 3, 5, 10)
    cells = {(g.horizon, g.config_name): g for g in rep.grid}
    # LEAD config: avg net at horizon 1 must be < horizon 3 (the edge appears only at hold>=3).
    lead_h1 = cells[(1, "tag:LEAD")].avg_net_return_pct
    lead_h3 = cells[(3, "tag:LEAD")].avg_net_return_pct
    assert lead_h1 is not None and lead_h3 is not None
    assert lead_h3 > lead_h1          # the +5% win only materializes by horizon 3
    assert lead_h1 < 1.0              # ~flat at horizon 1 (no touch)
    # net of SIZE-AWARE cost (M7): cost from the leader path's prior-session turnover proxy
    from stockbot.learning.measurement.reject_tracker.models import VerdictParams

    lead_key = next(k for k in sorted(paths) if k[0] == "S0")
    cost_pct = VerdictParams().round_trip_for(paths[lead_key].turnover_krw)
    assert lead_h3 == pytest.approx(5.0 - cost_pct, abs=0.05)  # net UPPER by horizon 3
    # report round-trips to JSON
    json.dumps(rep.to_dict())
    assert "N·H" in rep.caveat


def test_multi_horizon_global_benchmark_uses_n_times_h_trials_no_understatement():
    # THE multiple-testing honesty test. The global benchmark MUST be expected_max_sharpe over the
    # FULL N·H grid (configs x horizons), not N — understating the trials would lower the benchmark
    # and manufacture false significance. We verify the reported global_expected_max_sharpe equals
    # expected_max_sharpe(global_n_trials, global_sharpe_variance) with global_n_trials == N·H.
    from stockbot.learning.measurement.reject_tracker.backtest_overfitting_runner import (
        run_multi_horizon_analysis,
    )
    from stockbot.learning.overfitting import expected_max_sharpe

    history, entries = _multibar_history(n_days=10, n_symbols=4, touch_bar=0, max_bar=9)
    paths = build_signal_paths(entries, forward_days=10, fetch_fn=_make_fetch(history), now_iso=_TEST_NOW)
    configs = discover_configs(entries, topk=1)
    rep = run_multi_horizon_analysis(entries, configs, paths, horizons=[1, 2, 3, 5, 10])

    assert rep.global_n_trials == len(configs) * 5  # N·H, NOT N
    # the benchmark the best Sharpe is deflated against was computed with N·H trials (no understatement)
    assert rep.global_expected_max_sharpe == pytest.approx(
        expected_max_sharpe(rep.global_n_trials, rep.global_sharpe_variance)
    )


def test_multi_horizon_more_horizons_deflate_no_easier():
    # Adding horizons can only RAISE the expected-max benchmark for a comparable trial dispersion →
    # the global DSR with more horizons is never EASIER to clear than with fewer (no free
    # significance from searching extra holding periods).
    from stockbot.learning.measurement.reject_tracker.backtest_overfitting_runner import (
        run_multi_horizon_analysis,
    )

    history, entries = _multibar_history(n_days=10, n_symbols=4, touch_bar=0, max_bar=9)
    paths = build_signal_paths(entries, forward_days=10, fetch_fn=_make_fetch(history), now_iso=_TEST_NOW)
    configs = discover_configs(entries, topk=1)
    rep_few = run_multi_horizon_analysis(entries, configs, paths, horizons=[1, 2])
    rep_many = run_multi_horizon_analysis(entries, configs, paths, horizons=[1, 2, 3, 5, 10])

    # identical bar-0-touch construction → same global best Sharpe; only the trial count grows.
    assert rep_few.global_best_sharpe == pytest.approx(rep_many.global_best_sharpe)
    assert rep_many.global_n_trials > rep_few.global_n_trials
    # more trials → higher benchmark → DSR not larger (deflation is genuinely harder, not easier).
    assert rep_many.global_expected_max_sharpe >= rep_few.global_expected_max_sharpe
    assert rep_many.global_deflated_sharpe_ratio is not None
    assert rep_few.global_deflated_sharpe_ratio is not None
    assert rep_many.global_deflated_sharpe_ratio <= rep_few.global_deflated_sharpe_ratio + 1e-12


def test_multi_horizon_n_trials_is_configs_times_horizons():
    from stockbot.learning.measurement.reject_tracker.backtest_overfitting_runner import (
        run_multi_horizon_analysis,
    )

    history, entries = _multibar_history(n_days=6, n_symbols=3, touch_bar=1, max_bar=5)
    paths = build_signal_paths(entries, forward_days=6, fetch_fn=_make_fetch(history), now_iso=_TEST_NOW)
    configs = discover_configs(entries, topk=1)
    rep = run_multi_horizon_analysis(entries, configs, paths, horizons=[1, 3, 5])
    # global_n_trials must be exactly N (configs) x H (horizons) — the full searched grid.
    assert rep.global_n_trials == len(configs) * 3
    # grid has one cell per (config, horizon)
    assert len(rep.grid) == len(configs) * 3
    # one ConfigBestHorizon per config
    assert len(rep.config_best_horizons) == len(configs)


def test_multi_horizon_only_global_winner_can_be_determined():
    # The global N·H DSR certifies ONE cell (the global best config+horizon). It must NOT bless every
    # config's own positive best horizon (that would silently certify noise-max picks — Codex MAJOR).
    # INVARIANT (holds regardless of whether the DSR clears 0.95): at most one config is determined,
    # and if any is, it is the global winner at the global certified horizon.
    from stockbot.learning.measurement.reject_tracker.backtest_overfitting_runner import (
        run_multi_horizon_analysis,
    )

    history, entries = _multibar_history(n_days=20, n_symbols=4, touch_bar=2, max_bar=9)
    paths = build_signal_paths(entries, forward_days=10, fetch_fn=_make_fetch(history), now_iso=_TEST_NOW)
    configs = discover_configs(entries, topk=1)
    rep = run_multi_horizon_analysis(entries, configs, paths, horizons=[1, 3, 5, 10])

    determined = [c for c in rep.config_best_horizons if c.determined]
    assert len(determined) <= 1  # the global DSR certifies a single cell, never the whole grid
    if determined:
        won = determined[0]
        assert won.config_name == rep.global_best_config
        assert won.best_horizon == rep.global_best_horizon  # only the certified horizon
        assert rep.global_dsr_significant
    # every NON-winner config still REPORTS its per-horizon Sharpes (measured, just not certified)
    for c in rep.config_best_horizons:
        assert len(c.per_horizon_sharpe) == len(rep.horizons)
        if not c.determined:
            assert c.best_horizon is None and "UNDETERMINED" in c.reason


def test_multi_horizon_small_t_best_horizon_undetermined():
    from stockbot.learning.measurement.reject_tracker.backtest_overfitting_runner import (
        run_multi_horizon_analysis,
    )

    # Only 2 signals (T=2 < 4) → DSR cannot be supported → every config's best horizon UNDETERMINED.
    entries = [
        CandidateEntry("A", "20260102", rank=1, tags=("T",)),
        CandidateEntry("B", "20260102", rank=2, tags=()),
    ]
    paths = {
        ("A", "20260102"): SignalPath(100.0, [102, 106, 107], [99, 99, 99], [101, 105, 106]),
        ("B", "20260102"): SignalPath(100.0, [101, 101, 101], [98, 98, 98], [99, 99, 99]),
    }
    rep = run_multi_horizon_analysis(
        entries, [StrategyConfig("all"), StrategyConfig("tag:T")], paths, horizons=[1, 2, 3]
    )
    assert rep.n_obs == 1  # both signals share ONE session (M5: periods = sessions)
    for cbh in rep.config_best_horizons:
        assert cbh.determined is False
        assert cbh.best_horizon is None
        assert "UNDETERMINED" in cbh.reason


def test_multi_horizon_horizon_h_column_equals_single_horizon_run():
    # DEFAULT-UNCHANGED PARITY: a config's per-period Sharpe at horizon h from the multi-horizon
    # grid must EQUAL run_overfitting_analysis(forward_days=h)'s Sharpe for that config on the SAME
    # paths (no second labeling convention; the multi-horizon path is purely additive).
    from stockbot.learning.measurement.reject_tracker.backtest_overfitting_runner import (
        run_multi_horizon_analysis,
    )

    history, entries = _multibar_history(n_days=8, n_symbols=3, touch_bar=2, max_bar=9)
    paths = build_signal_paths(entries, forward_days=10, fetch_fn=_make_fetch(history), now_iso=_TEST_NOW)
    configs = discover_configs(entries, topk=1)
    mh = run_multi_horizon_analysis(entries, configs, paths, horizons=[1, 3, 5])
    grid = {(g.horizon, g.config_name): g.sharpe for g in mh.grid}
    for h in (1, 3, 5):
        single = run_overfitting_analysis(entries, configs, paths, forward_days=h)
        for c in single.configs:
            mh_sharpe = grid[(h, c.name)]
            if c.sharpe is None or mh_sharpe is None:
                assert c.sharpe is None and mh_sharpe is None
            else:
                assert mh_sharpe == pytest.approx(c.sharpe)


def test_run_overfitting_analysis_default_unchanged_regression():
    # The multi-horizon work is ADDITIVE: run_overfitting_analysis with no horizons must be
    # byte-identical to its prior behavior. Pin the full to_dict() output as the regression anchor.
    history, entries = _winner_history(n_days=8, n_symbols=3, leader_idx=0)
    paths = build_signal_paths(entries, forward_days=1, fetch_fn=_make_fetch(history), now_iso=_TEST_NOW)
    configs = discover_configs(entries, topk=1)
    a = run_overfitting_analysis(entries, configs, paths, forward_days=1, n_partitions=4).to_dict()
    b = run_overfitting_analysis(entries, configs, paths, forward_days=1, n_partitions=4).to_dict()
    assert a == b  # deterministic
    # the report carries NO multi-horizon keys (the additive path didn't leak into the default one)
    assert "horizons" not in a
    assert "global_deflated_sharpe_ratio" not in a
    assert set(a) == {
        "label", "n_configs", "n_obs", "n_signal_rows", "cost_flat_fallback_count",
        "excluded_incomplete_count",
        "forward_days", "configs", "best_config", "best_sharpe",
        "sharpe_variance", "expected_max_sharpe", "deflated_sharpe_ratio", "dsr_significant",
        "pbo", "purged_pbo", "rank_ic_per_date", "rank_icir", "rank_ic_mean", "caveat",
        "candidate_dates",
        "per_signal",  # SB-6(6d8a1f5c): 신호별 분해 — 매트릭스 net 의 표시 투영, 재계산 아님
    }


def test_purged_pbo_splits_purges_train_inside_test_label_window():
    # audit-2 P1: 4 rows on 4 consecutive sessions, 2 partitions, forward_days=3 (label_span=2),
    # embargo off. test block 0 = sessions {0,1}; train block 1 = sessions {2,3}. Train session 2's
    # label [2,4] overlaps test session 1's label [1,3] -> leak. The old one-directional purge
    # (ts-span <= s <= ts) kept sessions 2,3; the bidirectional purge drops them.
    from stockbot.learning.measurement.reject_tracker.backtest_overfitting_runner import (
        purged_pbo_splits,
    )

    dates = ["20260101", "20260102", "20260103", "20260104"]
    splits = purged_pbo_splits(dates, n_partitions=2, forward_days=3, embargo_sessions=0)
    train, _test = next((tr, te) for tr, te in splits if te == [0, 1])
    assert train == []  # both train sessions leak into a test label window -> fully purged


# ── audit 2026-06-10 M5/M6/M7 substance pins ─────────────────────────────────────────


def test_thin_name_pays_more_cost_than_liquid_name():
    """M7: the same gross move nets LESS on a thin name (size-aware cost from the prior-session
    turnover proxy) — the flat-cost basis treated both identically (optimistic on thin names)."""
    thin_vol, liquid_vol = 50_000.0, 100_000_000.0  # turnover 5e6 vs 1e10 KRW
    history = {
        "THIN": [
            _bar("20260601", 100, 100.5, 99.5, 100.0, v=thin_vol),
            _bar("20260602", 100, 107.0, 99.6, 105.0),
        ],
        "LIQ": [
            _bar("20260601", 100, 100.5, 99.5, 100.0, v=liquid_vol),
            _bar("20260602", 100, 107.0, 99.6, 105.0),
        ],
    }
    entries = [
        CandidateEntry("THIN", "20260602", rank=1, tags=("T",)),
        CandidateEntry("LIQ", "20260602", rank=2, tags=("T",)),
    ]
    paths = build_signal_paths(entries, forward_days=1, fetch_fn=_make_fetch(history), now_iso=_TEST_NOW)
    configs = [StrategyConfig("all"), StrategyConfig("tag:T")]
    report = run_overfitting_analysis(entries, configs, paths, forward_days=1)
    # both hit the +5% barrier (same gross); the session sum < 2x the liquid-only net because the
    # thin leg paid a strictly larger size-aware round trip.
    from stockbot.learning.measurement.reject_tracker.models import VerdictParams

    vp = VerdictParams()
    thin_cost = vp.round_trip_for(paths[("THIN", "20260602")].turnover_krw)
    liq_cost = vp.round_trip_for(paths[("LIQ", "20260602")].turnover_krw)
    assert thin_cost > liq_cost
    by_name = {c.name: c for c in report.configs}
    expected_session_sum = (5.0 - thin_cost) + (5.0 - liq_cost)
    assert by_name["all"].avg_net_return_pct == pytest.approx(expected_session_sum / 2)
    assert report.cost_flat_fallback_count == 0  # both turnovers known


def test_unknown_turnover_counts_flat_fallback():
    """M7 transparency: a path with no turnover uses the conservative thin floor AND is counted."""
    entries = [CandidateEntry("A", "20260102", rank=1, tags=("T",))]
    paths = {("A", "20260102"): SignalPath(100.0, [107.0], [99.6], [105.0])}  # turnover_krw=None
    report = run_overfitting_analysis(
        entries, [StrategyConfig("all"), StrategyConfig("tag:T")], paths, forward_days=1
    )
    assert report.cost_flat_fallback_count == 1


def test_entry_open_basis_excludes_overnight_gap():
    """M6: a +4% overnight gap-up must NOT be credited to the signal. Prior-close basis sees
    high 107 as +7% (UPPER hit); open basis enters at 104 → +5% barrier needs 109.2 → no touch."""
    history = {
        "GAP": [
            _bar("20260601", 100, 100.5, 99.5, 100.0),   # prior close 100
            _bar("20260602", 104, 107.0, 103.5, 106.0),  # gaps +4% at the open, high 107
        ],
    }
    entries = [CandidateEntry("GAP", "20260602", rank=1, tags=("T",))]
    open_paths = build_signal_paths(entries, forward_days=1, fetch_fn=_make_fetch(history), now_iso=_TEST_NOW)
    pc_paths = build_signal_paths(
        entries, forward_days=1, fetch_fn=_make_fetch(history), entry_basis="prior_close",
        now_iso=_TEST_NOW,
    )
    assert open_paths[("GAP", "20260602")].entry_price == 104.0
    assert pc_paths[("GAP", "20260602")].entry_price == 100.0
    configs = [StrategyConfig("all"), StrategyConfig("tag:T")]
    rep_open = run_overfitting_analysis(entries, configs, open_paths, forward_days=1)
    rep_pc = run_overfitting_analysis(entries, configs, pc_paths, forward_days=1)
    by_open = {c.name: c for c in rep_open.configs}
    by_pc = {c.name: c for c in rep_pc.configs}
    # prior-close basis credits the gap (+5% barrier touched: 100 -> 107 high); open basis does not
    # (104 -> needs 109.2). The gap-tag inflation is exactly the difference.
    assert by_pc["all"].avg_net_return_pct > 4.0
    assert by_open["all"].avg_net_return_pct < 4.0


def test_same_day_signals_are_one_session_period():
    """M5: N same-day signals form ONE matrix period (session), not N — DSR's n_obs cannot be
    inflated by fanning out more names on the same day."""
    history = {
        f"S{i}": [
            _bar("20260601", 100, 100.5, 99.5, 100.0),
            _bar("20260602", 100, 107.0, 99.6, 105.0),
        ]
        for i in range(8)
    }
    entries = [CandidateEntry(f"S{i}", "20260602", rank=i + 1, tags=("T",)) for i in range(8)]
    paths = build_signal_paths(entries, forward_days=1, fetch_fn=_make_fetch(history), now_iso=_TEST_NOW)
    report = run_overfitting_analysis(
        entries, [StrategyConfig("all"), StrategyConfig("tag:T")], paths, forward_days=1
    )
    assert report.n_signal_rows == 8
    assert report.n_obs == 1                       # ONE session — 8 simultaneous positions
    assert report.deflated_sharpe_ratio is None    # 1 session can never support DSR


# ── forward-completeness gate (deep-review 2026-06-10 MAJOR: premature-VERTICAL guard) ──


def test_incomplete_horizon_excluded_and_surfaced():
    """A signal whose full forward_days horizon has NOT elapsed must not enter the matrix —
    re-running later must never CHANGE an already-reported label (reproducible evidence)."""
    history = {
        "AAA": [
            _bar("20260601", 100, 101, 99, 100.0),   # prior
            _bar("20260602", 100, 101, 99, 100.5),   # entry session = forward +0
            _bar("20260603", 100, 101, 99, 100.7),   # forward +1 (only 2 of 5 bars exist)
        ],
    }
    entries = [CandidateEntry("AAA", "20260602", rank=1, tags=("T",))]
    stats: dict[str, int] = {}
    paths = build_signal_paths(
        entries, forward_days=5, fetch_fn=_make_fetch(history), now_iso=_TEST_NOW, stats=stats,
    )
    assert paths == {}                       # horizon not elapsed -> no premature VERTICAL
    assert stats["excluded_incomplete"] == 1  # surfaced, never silently dropped


def test_last_forward_session_must_be_closed():
    """Full bar count but the LAST forward session is TODAY before the 15:30 KST close (a partial
    bar) -> excluded; after the close -> included. The label must not depend on run time."""
    history = {
        "AAA": [
            _bar("20260601", 100, 101, 99, 100.0),
            _bar("20260602", 100, 101, 99, 100.5),
            _bar("20260603", 100, 101, 99, 100.7),
        ],
    }
    entries = [CandidateEntry("AAA", "20260602", rank=1, tags=("T",))]
    # 2026-06-03 14:00 KST = 05:00 UTC — last forward session (0603) still open.
    before_close = build_signal_paths(
        entries, forward_days=2, fetch_fn=_make_fetch(history),
        now_iso="2026-06-03T05:00:00+00:00",
    )
    assert before_close == {}
    # 2026-06-03 16:00 KST = 07:00 UTC — session closed, label final.
    after_close = build_signal_paths(
        entries, forward_days=2, fetch_fn=_make_fetch(history),
        now_iso="2026-06-03T07:00:00+00:00",
    )
    assert set(after_close) == {("AAA", "20260602")}


def test_excluded_incomplete_count_rides_report():
    history, entries = _winner_history(n_days=8, n_symbols=3, leader_idx=0)
    paths = build_signal_paths(entries, forward_days=1, fetch_fn=_make_fetch(history), now_iso=_TEST_NOW)
    configs = discover_configs(entries, topk=1)
    rep = run_overfitting_analysis(
        entries, configs, paths, forward_days=1, excluded_incomplete_count=7,
    )
    assert rep.to_dict()["excluded_incomplete_count"] == 7


# ── per-horizon DSR deflates by the FULL config count (deep-review MAJOR) ──────────────


def test_per_horizon_dsr_n_trials_is_full_config_count():
    """A degenerate config (all-flat column -> undefined Sharpe) must still COUNT as a trial —
    valued-only counting conditions N on observed results = under-deflation."""
    from stockbot.learning.measurement.reject_tracker.backtest_overfitting_runner import (
        StrategyConfig,
        run_multi_horizon_analysis,
    )

    history, entries = _multibar_history(n_days=8, n_symbols=3, touch_bar=2, max_bar=9)
    paths = build_signal_paths(entries, forward_days=10, fetch_fn=_make_fetch(history), now_iso=_TEST_NOW)
    configs = [
        StrategyConfig("all"),
        StrategyConfig("tag:LEAD"),
        StrategyConfig("tag:NEVER_MATCHES"),  # selects nothing -> degenerate column everywhere
    ]
    rep = run_multi_horizon_analysis(entries, configs, paths, horizons=[1, 3])
    for d in rep.per_horizon_dsr:
        assert d.n_trials == len(configs)  # full N, even with a degenerate config
    # transparency fields ride the multi-horizon report too (M7 동형)
    out = rep.to_dict()
    assert "cost_flat_fallback_count" in out
    assert "excluded_incomplete_count" in out


def test_single_horizon_dsr_n_trials_is_full_config_count():
    """deep-review 2026-06-10 MAJOR(coverage, mutation 실증): 단일-호라이즌 n_trials=len(configs)
    full-N 컨벤션이 어느 테스트에도 핀 안 됨 — :n_trials를 valued-only로 mutate해도 전 스위트
    green이었다. degenerate config(아무것도 선택 안 함=Sharpe None) 포함 시 expected_max_sharpe가
    full-N으로 계산됨을 identity로 고정(improvement_loop 승격 게이트가 소비하는 바로 그 경로)."""
    from stockbot.learning.measurement.reject_tracker.backtest_overfitting_runner import (
        StrategyConfig,
    )
    from stockbot.learning.overfitting import expected_max_sharpe

    history, entries = _winner_history(n_days=8, n_symbols=3, leader_idx=0)
    paths = build_signal_paths(entries, forward_days=1, fetch_fn=_make_fetch(history), now_iso=_TEST_NOW)
    configs = [
        StrategyConfig("all"),
        StrategyConfig("tag:LEAD"),
        StrategyConfig("tag:NONEXISTENT"),  # selects nothing -> all-flat column -> Sharpe None
    ]
    rep = run_overfitting_analysis(entries, configs, paths, forward_days=1)
    valued = [c for c in rep.configs if c.sharpe is not None]
    assert len(valued) < len(configs)  # degenerate config가 정말 존재(픽스처 전제)
    assert rep.sharpe_variance is not None and rep.expected_max_sharpe is not None
    # identity: full-N(3)으로 차감 — valued-only(2)였다면 더 낮은 benchmark = 과소차감
    assert rep.expected_max_sharpe == pytest.approx(
        expected_max_sharpe(len(configs), rep.sharpe_variance)
    )
    assert rep.expected_max_sharpe > expected_max_sharpe(len(valued), rep.sharpe_variance)


def test_dust_turnover_cost_clamped_at_minus_100():
    """deep-review MINOR: dust-turnover prior가 sqrt-impact 비용을 폭발시켜 불가능한 sub-(-100)%
    수익률을 만들면 Sharpe 분산 오염 — 롱 손실 하한 -100% 클램프(비용은 보수 방향이라 클램프만)."""
    from stockbot.learning.backtest import SignalPath
    from stockbot.learning.measurement.reject_tracker.backtest_overfitting_runner import (
        StrategyConfig,
    )

    paths = {
        ("X", "20260602"): SignalPath(
            entry_price=100.0, highs=[101.0], lows=[99.0], closes=[100.0],
            turnover_krw=1_000.0,  # 1천원 거래대금 → participation 폭발 → 비용 수백%
        ),
    }
    entries = [CandidateEntry("X", "20260602", rank=1, tags=("T",))]
    rep = run_overfitting_analysis(entries, [StrategyConfig("all")], paths, forward_days=1)
    [cfg] = rep.configs
    assert cfg.avg_net_return_pct is not None
    assert cfg.avg_net_return_pct >= -100.0  # 불가능 수익률 차단


def test_none_forward_excluded_from_descriptive_stats():
    """deep-review MINOR: NONE forward(평가불가) 신호가 descriptive avg/win_rate에 0.0 '거래'로
    들어가면 flat 거래 날조 — 세션 컬럼 padding(M5)은 유지하되 descriptive는 평가가능만."""
    import math as _math

    from stockbot.learning.backtest import SignalPath
    from stockbot.learning.measurement.reject_tracker.backtest_overfitting_runner import (
        StrategyConfig,
    )

    nan = float("nan")
    paths = {
        # 평가가능: UPPER +5
        ("A", "20260602"): SignalPath(100.0, [106.0], [100.0], [105.0], turnover_krw=1e11),
        # NONE: 전부 비유한 봉 → label NONE, evaluable False
        ("B", "20260602"): SignalPath(100.0, [nan], [nan], [nan], turnover_krw=1e11),
    }
    entries = [
        CandidateEntry("A", "20260602", rank=1, tags=("T",)),
        CandidateEntry("B", "20260602", rank=2, tags=("T",)),
    ]
    rep = run_overfitting_analysis(entries, [StrategyConfig("all")], paths, forward_days=1)
    [cfg] = rep.configs
    assert cfg.n_signals == 2                      # 선택 수는 그대로(관측 표면)
    assert cfg.avg_net_return_pct is not None
    assert cfg.avg_net_return_pct > 3.0            # NONE 0.0이 평균을 희석하지 않음(±비용)
    assert _math.isclose(cfg.win_rate, 1.0)        # 평가가능 1건 중 1승 — 0.0 패 날조 없음


def test_empty_spread_tiers_rejected():
    from stockbot.learning.measurement.reject_tracker.models import VerdictParams

    with pytest.raises(ValueError, match="spread_tiers_bps"):
        VerdictParams(spread_tiers_bps=())
