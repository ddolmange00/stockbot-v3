"""HistoricalBarProvider + replay tests (AB-0001 look-ahead-gated historical feed).

Network 0: by_ticker_fn / history_fn / calendar_fn injected (same seams KrxBarProvider uses).
The CRITICAL test is look-ahead exclusion — a deliberately-injected future bar (date >= D) must
NEVER appear in get_universe_bars / get_daily_history / the replayed candidate file for replay date D.

End-to-end: replay over a small multi-date fixture → candidate files with premarket created_at_utc
and trading_date == D → load_candidate_entries ACCEPTS them → run_overfitting_analysis produces a
report (the chain that makes this non-dangling).
"""
from __future__ import annotations

from datetime import datetime
from pathlib import Path

import pytest

from stockbot.app.scan.scan_orchestrator import BarProvider, DailyHistoryProvider
from stockbot.learning.measurement.historical_replay import (
    HistoricalBarProvider,
    _premarket_instant,
    enumerate_trading_dates,
    last_n_trading_dates,
    replay_date,
    replay_dates,
)
from stockbot.learning.measurement.reject_tracker.backtest_overfitting_runner import (
    build_signal_paths,
    discover_configs,
    load_candidate_entries,
    run_overfitting_analysis,
)
from stockbot.markets.kr.sources.krx_ohlcv import OhlcvSnapshotRow
from stockbot.shared.contracts.daily_bar import DailyBar
from stockbot.shared.contracts.scanner_models import BarData
from stockbot.shared.utils.atomic_json import read_json

# A run of consecutive (fictional) trading dates. Treated AS the trading-day calendar by the
# injected calendar_fn — no weekday/holiday math, the calendar IS the source of truth.
_CAL: list[str] = [
    "20260501", "20260504", "20260505", "20260506", "20260507",
    "20260508", "20260511", "20260512", "20260513", "20260514",
    "20260515", "20260518", "20260519", "20260520", "20260521",
    "20260522", "20260525", "20260526", "20260527", "20260528",
    "20260529", "20260601", "20260602", "20260603", "20260604",
    "20260605", "20260608",
]
# A "future" date strictly after every replay date we test — the look-ahead landmine.
_FUTURE = "20260608"
# A unique sentinel PRICE for the future bar: if any future data leaked into the candidate file
# (a key_level, a score derived from it, an RVOL spike), this number would surface in the payload.
_FUTURE_POISON_PRICE = 77_777.0



_TEST_NOW = "2026-12-31T10:00:00+00:00"  # all fixture forward sessions complete

def _row(t: str, px: float, vol: float, cap: float = 5e11) -> OhlcvSnapshotRow:
    return OhlcvSnapshotRow(
        ticker=t, open=px, high=px * 1.02, low=px * 0.98, close=px, volume=vol, market_cap_krw=cap
    )


def _calendar_fn(start: str, end: str) -> list[str]:
    return [d for d in _CAL if start <= d <= end]


def _vol_for(date: str) -> float:
    """Volume that RAMPS UP across the calendar so the latest completed session always sits above
    its trailing-20 average (rvol > 1.5 → survives scout), and the FUTURE date is a giant spike that
    must never leak. Turnover (close 10_000 * vol) clears the 50억 universe floor on every day."""
    if date == _FUTURE:
        return 9_999_999_000.0  # poison spike — a leak would be glaring
    idx = _CAL.index(date)
    return 800_000.0 + idx * 120_000.0  # ramps; latest > trailing-20 avg → rvol > 1.5


def _by_ticker_fn(date: str, market: str) -> dict[str, OhlcvSnapshotRow]:
    """Per-date universe snapshot. AAA passes the funnel (cap 5e11 ≥ 1000억, turnover ≥ 50억). The
    FUTURE-dated snapshot carries a poison spike that must never leak (the guard hard-stops by_ticker
    for date >= as_of, and the cutoff excludes it — belt and suspenders)."""
    if market != "KOSPI":
        return {}
    if date in _CAL:
        px = _FUTURE_POISON_PRICE if date == _FUTURE else 10_000.0
        return {"AAA": _row("AAA", px, _vol_for(date))}
    return {}


def _history_fn(start: str, end: str, ticker: str) -> tuple[DailyBar, ...]:
    """Per-symbol adjusted history across the WHOLE calendar INCLUDING the future date — so the
    look-ahead guard is genuinely exercised (the raw source offers a future bar; the provider must
    drop it)."""
    bars = []
    for d in _CAL:
        if start <= d <= end:
            px = _FUTURE_POISON_PRICE if d == _FUTURE else 10_000.0
            bars.append(
                DailyBar(date=d, open=px, high=px * 1.02, low=px * 0.98, close=px, volume=_vol_for(d))
            )
    return tuple(bars)


def _make_provider(as_of: str) -> HistoricalBarProvider:
    return HistoricalBarProvider(
        as_of,
        "KR",
        by_ticker_fn=_by_ticker_fn,
        history_fn=_history_fn,
        calendar_fn=_calendar_fn,
        min_history_bars=5,            # small fixture
        min_latest_session_tickers=1,  # tiny test universe
    )


# ── Protocol conformance ──────────────────────────────────────────────────────


def test_provider_satisfies_protocols():
    prov = _make_provider("20260605")
    assert isinstance(prov, BarProvider)         # get_universe_bars + name + capabilities
    assert isinstance(prov, DailyHistoryProvider)  # get_daily_history
    assert prov.name == "krx_historical_replay"
    assert prov.capabilities == frozenset({"daily_bars", "daily_history"})


def test_universe_bars_shape():
    prov = _make_provider("20260605")
    bars = prov.get_universe_bars("KR", "2026-06-05")
    assert "AAA" in bars
    bar = bars["AAA"]
    assert isinstance(bar, BarData)
    assert bar.atr_14 > 0 and bar.avg_volume_20 > 0 and bar.rvol > 0


def test_daily_history_shape():
    prov = _make_provider("20260605")
    hist = prov.get_daily_history("AAA", "2026-06-05")
    assert hist is not None
    assert all(isinstance(b, DailyBar) for b in hist)
    assert list(hist) == sorted(hist, key=lambda b: b.date)  # chronological


def test_invalid_as_of_raises():
    with pytest.raises(ValueError, match="as_of must be YYYYMMDD"):
        HistoricalBarProvider("2026-06-05")  # dashed, not 8 digits


# ── THE CRITICAL TEST: no look-ahead (future bars never leak) ─────────────────


def test_universe_bar_is_as_of_prior_session_not_future():
    """get_universe_bars for replay date D returns the D-1 bar, NEVER D or later."""
    as_of = "20260605"
    prior = "2026-06-04"  # D-1
    prov = _make_provider(as_of)
    bars = prov.get_universe_bars("KR", "2026-06-05")
    assert "AAA" in bars
    # The universe bar's own trading_date is the latest COMPLETED session = D-1, not D, not future.
    assert bars["AAA"].trading_date == prior
    assert prov.latest_completed_date == prior


def test_daily_history_never_includes_bar_on_or_after_D():
    """A future-dated bar offered by the raw history source must be STRIPPED for replay date D."""
    as_of = "20260605"
    prov = _make_provider(as_of)
    hist = prov.get_daily_history("AAA", "2026-06-05")
    assert hist is not None
    assert hist, "history must be non-empty for the fixture"
    # EXISTENTIAL ASSERTION: no bar dated on/after D (20260605) — the prior-session-only invariant.
    assert all(b.date < as_of for b in hist)
    assert hist[-1].date == "20260604"  # last completed session = D-1
    assert _FUTURE not in {b.date for b in hist}


def test_by_ticker_guard_blocks_future_date_snapshot():
    """The by-ticker guard hard-stops any snapshot request for a date >= as_of (cutoff-bug backstop)."""
    from stockbot.learning.measurement.historical_replay import _guard_by_ticker_fn

    guarded = _guard_by_ticker_fn(_by_ticker_fn, "20260605")
    # A future-date request returns an empty universe (no poison row enters).
    assert guarded(_FUTURE, "KOSPI") == {}
    # A past-date request passes through normally.
    assert "AAA" in guarded("20260604", "KOSPI")


def test_replayed_candidate_file_carries_no_future_data():
    """End-to-end: the replayed candidate file for D reflects the D-1 close, never the future spike."""
    as_of = "20260605"
    out = Path(_tmp())
    res = replay_date(
        as_of, out, by_ticker_fn=_by_ticker_fn, history_fn=_history_fn, calendar_fn=_calendar_fn,
        provider_kwargs={"min_history_bars": 5, "min_latest_session_tickers": 1},
    )
    assert res.candidate_file is not None
    data = read_json(res.candidate_file)
    assert data["trading_date"] == "2026-06-05"
    # The file's created_at_utc is premarket-of-D (08:30 KST on D), NOT the real wall clock —
    # and the *_utc field is written in UTC representation (SB-4: +09:00 오프셋 표기 금지).
    from datetime import UTC as _UTC
    assert data["created_at_utc"] == _premarket_instant(as_of).astimezone(_UTC).isoformat()
    assert data["created_at_utc"].endswith("+00:00")
    # EXISTENTIAL: the future bar's unique sentinel price must appear NOWHERE in the payload — no
    # key_level, score, or RVOL-derived value can carry data from a bar dated >= D (recursive scan).
    assert not _payload_contains(data, _FUTURE_POISON_PRICE), (
        "future-bar sentinel leaked into candidate payload — LOOK-AHEAD"
    )


def _payload_contains(obj: object, needle: float, *, tol: float = 1e-6) -> bool:
    """Recursively true if any numeric leaf in obj equals (within tol) needle — catches a leaked
    future value surfacing in any key_level / score / nested field of the candidate JSON."""
    if isinstance(obj, dict):
        return any(_payload_contains(v, needle, tol=tol) for v in obj.values())
    if isinstance(obj, (list, tuple)):
        return any(_payload_contains(v, needle, tol=tol) for v in obj)
    if isinstance(obj, bool):
        return False
    if isinstance(obj, (int, float)):
        return abs(float(obj) - needle) <= tol
    return False


def _by_ticker_fn_no_future(date: str, market: str) -> dict[str, OhlcvSnapshotRow]:
    """Same as _by_ticker_fn but the FUTURE date does not exist at all (the raw source never even
    offers a >= D bar). The differential test below replays against this AND the future-polluted
    source and asserts the candidate payload is byte-identical (modulo nondeterministic provenance)."""
    if date == _FUTURE:
        return {}
    return _by_ticker_fn(date, market)


def _history_fn_no_future(start: str, end: str, ticker: str) -> tuple[DailyBar, ...]:
    """Same as _history_fn but with the FUTURE bar removed from the raw source entirely."""
    return tuple(b for b in _history_fn(start, end, ticker) if b.date != _FUTURE)


def _strip_nondeterministic(data: dict) -> dict:
    """Drop the fields that legitimately vary run-to-run (run_id/git_sha/host) so two replays of the
    SAME as-of data compare equal. created_at_utc is deterministic (premarket re-stamp), so it stays."""
    out = dict(data)
    prov = dict(out.get("provenance") or {})
    for k in ("run_id", "git_sha", "host"):
        prov.pop(k, None)
    out["provenance"] = prov
    scan = dict(out.get("scan_run_evidence") or {})
    scan.pop("scan_run_id", None)
    out["scan_run_evidence"] = scan
    candidates = []
    for raw in out.get("candidates") or []:
        candidate = dict(raw)
        evidence = dict(candidate.get("candidate_evidence") or {})
        evidence.pop("candidate_id", None)
        evidence.pop("scan_run_id", None)
        candidate["candidate_evidence"] = evidence
        match_set = dict(candidate.get("scenario_match_set") or {})
        for key in ("candidate_id", "scan_run_id", "match_set_id"):
            match_set.pop(key, None)
        candidate["scenario_match_set"] = match_set
        candidates.append(candidate)
    out["candidates"] = candidates
    return out


def test_future_bar_changes_nothing_differential():
    """STRONGEST look-ahead proof (Codex): replaying with a future-polluted source vs. a source that
    has NO future bar must yield an IDENTICAL candidate payload (modulo run_id/git_sha/host). This
    catches not only the raw sentinel but ANY derived leak (a future high/low/rvol/score reaching a
    key_level), which an exact-sentinel scan alone could miss."""
    as_of = "20260605"
    pkw = {"min_history_bars": 5, "min_latest_session_tickers": 1}

    polluted = replay_date(
        as_of, Path(_tmp()), by_ticker_fn=_by_ticker_fn, history_fn=_history_fn,
        calendar_fn=_calendar_fn, provider_kwargs=pkw,
    )
    clean = replay_date(
        as_of, Path(_tmp()), by_ticker_fn=_by_ticker_fn_no_future, history_fn=_history_fn_no_future,
        calendar_fn=_calendar_fn, provider_kwargs=pkw,
    )
    assert polluted.candidate_file is not None and clean.candidate_file is not None
    pd = _strip_nondeterministic(read_json(polluted.candidate_file))
    cd = _strip_nondeterministic(read_json(clean.candidate_file))
    assert pd["scan_run_evidence"]["pit_cutoff"] == _premarket_instant(as_of).isoformat()
    # If a single future bar leaked into the polluted run, SOME field would differ. Identity proves
    # the as-of view is truly D-1-only regardless of what the raw source offered beyond D.
    assert pd == cd, "future bar altered the candidate payload — LOOK-AHEAD leak"
    # And the polluted run did produce a real candidate (the test isn't vacuously comparing empties).
    assert pd["candidates"], "fixture must produce at least one candidate"


def test_replay_date_rejects_non_trading_day():
    """A direct replay_date for a non-calendar (weekend/holiday) date fails loud — no fictional
    trading_date enters the sample (Codex MAJOR; closed at the public boundary)."""
    from stockbot.learning.measurement.historical_replay import NotATradingDayError

    out = Path(_tmp())
    with pytest.raises(NotATradingDayError, match="not a KR trading day"):
        replay_date(
            "20260606",  # a Saturday — NOT in _CAL
            out, by_ticker_fn=_by_ticker_fn, history_fn=_history_fn, calendar_fn=_calendar_fn,
            provider_kwargs={"min_history_bars": 5, "min_latest_session_tickers": 1},
        )


def test_replay_refuses_prod_candidates_dir():
    """Leak guard (SB-4 MAJOR): a replay must never write into a dir named ``candidates`` (the
    production candidates dirname the trade runner / scenario queue globs) — a replayed file
    re-stamped to premarket passes the live look-ahead gate, so one mistyped output_dir would feed
    replay candidates into the live shadow queue. Both entry points fail loud BEFORE any write
    (replay_dates guards before its per-date fail-soft loop, so the refusal is one error, not N
    swallowed warnings)."""
    prod_like = Path(_tmp()) / "candidates"
    with pytest.raises(ValueError, match="leak guard"):
        replay_date(
            "20260605", prod_like, by_ticker_fn=_by_ticker_fn, history_fn=_history_fn,
            calendar_fn=_calendar_fn,
            provider_kwargs={"min_history_bars": 5, "min_latest_session_tickers": 1},
        )
    with pytest.raises(ValueError, match="leak guard"):
        replay_dates(
            ["20260604", "20260605"], prod_like, by_ticker_fn=_by_ticker_fn,
            history_fn=_history_fn, calendar_fn=_calendar_fn,
        )
    assert not prod_like.exists()  # refused before mkdir — nothing was created


# ── calendar correctness (no weekends/holidays fabricated) ────────────────────


def test_enumerate_trading_dates_only_calendar_days():
    dates = enumerate_trading_dates("20260501", "20260608", calendar_fn=_calendar_fn)
    assert dates == _CAL  # exactly the injected trading days, ascending, no fabricated dates


def test_last_n_trading_dates():
    dates = last_n_trading_dates(3, "20260605", lookback_days=60, calendar_fn=_calendar_fn)
    assert dates == ["20260603", "20260604", "20260605"]


def test_last_n_rejects_nonpositive():
    with pytest.raises(ValueError, match="n must be >= 1"):
        last_n_trading_dates(0, "20260605", calendar_fn=_calendar_fn)


# ── 아카이브 단일 소스 (DK-18 S8-c) ───────────────────────────────────────────
#
# 구 코드는 seam 을 안 주면 조용히 라이브 KRX(pykrx + MDC 로그인)로 떨어졌다. MDC 계정 폐기 후
# 그 기본값은 "오프라인 재생"이라는 계약을 거짓말로 만들 뿐이라 삭제했고, 아래 세 테스트가
# **암묵 네트워크 기본값이 되살아나지 않는지**를 잠근다.


def test_replay_requires_an_injected_calendar_source():
    with pytest.raises(ValueError, match="calendar_fn is required"):
        replay_date("20260605", Path(_tmp()), by_ticker_fn=_by_ticker_fn, history_fn=_history_fn)


def test_enumerate_trading_dates_requires_a_calendar_source():
    with pytest.raises(ValueError, match="calendar_fn is required"):
        enumerate_trading_dates("20260501", "20260608")


def test_guard_fns_require_an_injected_bar_source():
    from stockbot.learning.measurement.historical_replay import (
        _guard_by_ticker_fn,
        _guard_history_fn,
    )

    with pytest.raises(ValueError, match="history_fn is required"):
        _guard_history_fn(None, "20260605")
    with pytest.raises(ValueError, match="by_ticker_fn is required"):
        _guard_by_ticker_fn(None, "20260605")


class _FakeArchiveQuery:
    """marketdata.query.MarketQuery 의 읽기 계약만 흉내내는 무DB 스텁(네트워크 0)."""

    def __init__(self, calendar: list[str], universe: dict[str, float]) -> None:
        self._calendar = calendar
        self._universe = universe
        self.closed = False

    @staticmethod
    def _ts(yyyymmdd: str) -> int:
        from zoneinfo import ZoneInfo

        return int(
            datetime.strptime(yyyymmdd, "%Y%m%d")
            .replace(tzinfo=ZoneInfo("Asia/Seoul"))
            .timestamp()
        )

    @staticmethod
    def _date(ts: int) -> str:
        from zoneinfo import ZoneInfo

        return datetime.fromtimestamp(ts, ZoneInfo("Asia/Seoul")).strftime("%Y%m%d")

    def trading_days(self, start_ts: int, end_ts: int, *, code: str = "U001") -> list[int]:
        return [self._ts(d) for d in self._calendar if start_ts <= self._ts(d) <= end_ts]

    def cross_section(self, ts: int, *, market=None, instrument="ST", tradable_only=True):
        if self._date(ts) not in self._calendar or market != "KOSPI":
            return []
        return [
            {
                "symbol": "A" + t, "open": px, "high": px * 1.02, "low": px * 0.98,
                "close": px, "volume": 3_000_000.0, "tradable": 1, "source": "krx",
                "market_cap": 5e11, "turnover": px * 3_000_000.0,
            }
            for t, px in self._universe.items()
        ]

    def bars(self, symbol: str, timeframe: str, *, start_ts=None, end_ts=None, **_kw):
        px = self._universe.get(symbol.removeprefix("A"))
        if px is None:
            return []

        class _Bar:
            def __init__(self, ts, px):
                self.ts, self.open, self.high = ts, px, px * 1.02
                self.low, self.close, self.volume = px * 0.98, px, 3_000_000.0

        return [
            _Bar(self._ts(d), px)
            for d in self._calendar
            if (start_ts is None or self._ts(d) >= start_ts)
            and (end_ts is None or self._ts(d) < end_ts)
        ]

    def close(self) -> None:
        self.closed = True


def test_archive_seams_drive_the_replay_with_zero_network():
    """ArchiveBarSource 의 3-seam 주입만으로 replay 가 완주한다(fake MarketQuery = 무DB·무네트워크).

    이것이 S8-c 의 실제 배선 계약이다 — CLI 는 이 seam 묶음을 그대로 ``replay_dates`` 에 펼친다.
    """
    from stockbot.learning.measurement.archive_bar_source import ArchiveBarSource

    query = _FakeArchiveQuery(_CAL, {"AAA": 10_000.0, "BBB": 20_000.0})
    src = ArchiveBarSource(query=query)

    assert set(src.seams()) == {"by_ticker_fn", "history_fn", "calendar_fn"}
    assert src.as_of() == _CAL[-1]
    prov = src.provenance()
    assert prov["bars_source"] == "local_archive_sqlite"
    assert prov["archive_as_of"] == _CAL[-1]

    res = replay_date(
        "20260605", Path(_tmp()),
        provider_kwargs={"min_history_bars": 5, "min_latest_session_tickers": 1},
        **src.seams(),
    )

    assert res.trading_date == "2026-06-05"
    assert res.universe_count >= 1
    src.close()
    assert query.closed is True


# ── END-TO-END: replay → candidate files → load_candidate_entries → overfitting report ──


class _FrameStub:
    """Minimal pandas-like frame (mirrors the backtest runner's test stub) for the frame-level
    fetch_ohlcv_history seam: .empty / .columns / .index / __getitem__ → column dict."""

    def __init__(self, rows: list[dict]):
        self._rows = rows
        self.empty = not rows
        self.columns = ["시가", "고가", "저가", "종가", "거래량"]
        self.index = [r["date"] for r in rows]

    def __getitem__(self, col: str):
        return {r["date"]: r[col] for r in self._rows}


def _forward_frame_fetch(start: str, end: str, ticker: str) -> _FrameStub:
    """Frame-level forward-price fetcher for build_signal_paths (it calls fetch_ohlcv_history with
    this raw fetch_fn, which then PARSES the frame). An UP path so the forward signals are evaluable;
    weekday bars across [start, end] (the runner is calendar-agnostic — weekday coverage suffices)."""
    base = datetime.strptime(start, "%Y%m%d").date()
    end_d = datetime.strptime(end, "%Y%m%d").date()
    rows: list[dict] = []
    px = 10_000.0
    for ordinal in range(base.toordinal(), end_d.toordinal() + 1):
        cur = datetime.fromordinal(ordinal).date()
        if cur.weekday() < 5:
            d = cur.strftime("%Y%m%d")
            rows.append({"date": d, "시가": px, "고가": px * 1.06, "저가": px * 0.99, "종가": px * 1.03, "거래량": 50_000.0})
            px *= 1.01
    return _FrameStub(rows)


def test_end_to_end_replay_feeds_overfitting_runner():
    out = Path(_tmp())
    # Replay 3 consecutive as-of dates → 3 candidate files (each gated to its own D-1).
    dates = ["20260603", "20260604", "20260605"]
    summary = replay_dates(
        dates, out, by_ticker_fn=_by_ticker_fn, history_fn=_history_fn, calendar_fn=_calendar_fn,
        provider_kwargs={"min_history_bars": 5, "min_latest_session_tickers": 1},
    )
    assert len(summary.candidate_files) == 3

    # Each file passes load_candidate_entries' look-ahead gate (premarket created_at + scan==D).
    entries = []
    for f in summary.candidate_files:
        loaded = load_candidate_entries(str(f), "KR")
        assert loaded, f"{f} produced no look-ahead-gated entries"
        # entry_date == the replayed D (dash-stripped); the gate would have dropped any mismatch.
        for e in loaded:
            assert e.entry_date in set(dates)
        entries.extend(loaded)
    assert entries

    # The backtest runner consumes those entries unchanged → a report (chain is non-dangling).
    configs = discover_configs(entries, topk=2)
    paths = build_signal_paths(entries, forward_days=3, fetch_fn=_forward_frame_fetch, now_iso=_TEST_NOW)
    assert paths, "forward signal paths must build from injected forward history"
    report = run_overfitting_analysis(entries, configs, paths, forward_days=3)
    assert report.n_obs >= 1
    assert report.n_configs == len(configs)
    d = report.to_dict()
    assert "deflated_sharpe_ratio" in d and "pbo" in d and "caveat" in d


# tmp dir helper (avoid importing pytest tmp_path into module-scope helpers)
def _tmp() -> str:
    import tempfile

    return tempfile.mkdtemp(prefix="replay_test_")
