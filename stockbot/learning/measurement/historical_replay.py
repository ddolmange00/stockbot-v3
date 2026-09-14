"""HistoricalBarProvider — look-ahead-gated as-of replay feed (AB-0001, T3 backtest substrate).

Runs a **REDUCED scanner funnel** over PAST trading dates so the just-built measurement engine
(``trade.shared.quant`` DSR/PBO/purged-CPCV/rank-IC, consumed by
``reject_tracker.backtest_overfitting_runner``) has enough observations (T) to be informative NOW,
instead of waiting weeks for live accumulation. This is the V2_1 ``HistoricalMarketDataProvider``
pattern (see ``engine/shared/quant/backtest.py`` docstring, which names this as the next AB-0001 slice).

REDUCED FUNNEL — NOT the full live funnel (SB-4 label honesty). ``replay_date`` calls ``run_scan``
with ONLY the daily-bar provider (+ the same provider as ``daily_history_provider``); the live
premarket path additionally injects status / news-velocity / fundamentals / disclosure providers,
none of which exist historically here. Consequence: 수급·공시·펀더·뉴스·거래상태 계열 태그와 필터는
replay 코호트에서 **정의상 0건**이다. DSR/PBO evidence measured on replay cohorts is therefore
evidence about the reduced price/daily-structure funnel, NOT about the full live strategy — the
improvement loop stamps its promotion record with ``cohort_source="historical_replay_reduced_funnel"``
so a consumer can never mistake one for the other.

PRIME DIRECTIVE — NO LOOK-AHEAD (원칙 A/G). When replaying trading date ``D``, the scanner must see
ONLY data that existed at ``D``'s PREMARKET reference time — i.e. completed daily bars with
``date <= D-1`` (the prior completed session). A single future-bar leak silently invalidates the
ENTIRE measurement. We enforce this with TWO INDEPENDENT BARRIERS:

  1. **As-of construction (reuse, not duplicate — 원칙 D).** The look-ahead-correct as-of logic
     already lives in ``KrxBarProvider``: constructed with ``today_yyyymmdd=D`` and a ``now_fn`` that
     returns a PREMARKET instant on ``D`` (08:30 KST, before the 15:30 close), its
     ``latest_completed_session`` excludes ``D`` itself (today not complete) → cutoff = the latest
     trading day STRICTLY BEFORE ``D`` = ``D-1``. So ``get_universe_bars`` yields the ``D-1`` bar with
     indicators computed only from sessions ``<= D-1``, ``get_daily_history`` returns bars
     ``date <= D-1``, and ``latest_completed_date`` == ``D-1``. We do NOT reimplement universe
     assembly / RVOL / ATR / the trading-day calendar — we configure the live provider.
  2. **Data-source guard (defense in depth).** Even if (1) were misconfigured, the injected KRX
     fetch fns are wrapped to STRIP any row whose date is ``>= D`` before the provider ever sees it
     (``_guard_history_fn`` / ``_guard_by_ticker_fn``). A future bar therefore cannot leak even
     through a provider-internal bug — the existential bug class is closed at the boundary too.

The replay's OUTPUT is the EXACT input ``backtest_overfitting_runner.load_candidate_entries`` already
consumes — accepted candidate.v1 files — so the chain is non-dangling. ``load_candidate_entries``
gates on (a) ``created_at_utc`` < 09:00 KST on its own day (premarket) AND (b) the scan's KST date ==
``trading_date``. ``run_scan`` writes the file with ``created_at_utc=utc_now_iso()`` (the REAL wall
clock — wrong for a replay), so after the funnel writes the file we RE-STAMP ``created_at_utc`` to a
deterministic PREMARKET-of-D instant (08:30 KST on D) and ``trading_date`` to D, then re-validate the
schema. That makes every replay file pass the same look-ahead gate the live premarket files do.

v3_discord-only (never imports v3_trader). **데이터 소스 = 로컬 봉 아카이브 단일 경로**
(DK-18 S8-c): 구 라이브 KRX(MDC 로그인 + pykrx) 분기는 계정 폐기와 함께 삭제했다. 세 주입점
(``by_ticker_fn``/``history_fn``/``calendar_fn``)은 그대로이고 ``ArchiveBarSource`` 가 채운다 —
주입 없이 부르면 fail-loud(암묵 네트워크 기본값 금지)라 replay 는 항상 오프라인이다.
"""
from __future__ import annotations

import argparse
from collections.abc import Callable
from dataclasses import dataclass, field
from datetime import UTC, datetime, time, timedelta
from pathlib import Path
from typing import Any

from stockbot.app.scan.scan_orchestrator import ScanReport, run_scan
from stockbot.markets.kr.calendar.market_session import KST
from stockbot.markets.kr.sources.krx_bar_provider import KrxBarProvider, _dash
from stockbot.markets.kr.sources.krx_ohlcv import OhlcvSnapshotRow
from stockbot.shared.contracts.candidate_schema import parse_candidate_file
from stockbot.shared.contracts.daily_bar import DailyBar
from stockbot.shared.contracts.scanner_models import BarData
from stockbot.shared.paths import CANDIDATES_DIRNAME
from stockbot.shared.utils.atomic_json import read_json, write_json
from stockbot.shared.utils.logging import configure_logging, get_logger
from stockbot.shared.utils.provenance import new_run_id

log = get_logger(__name__)

_KST = KST  # canonical tz SSOT(market_session.py) — 리터럴 재선언 금지


class NotATradingDayError(ValueError):
    """A replay was requested for a calendar date that is NOT a KR trading day (weekend/holiday).

    Closed at the public ``replay_date`` boundary (Codex MAJOR): the live-CLI path only ever feeds
    real trading dates (``last_n_trading_dates``), but a direct ``replay_date`` call with a non-trading
    date would stamp a fictional ``trading_date`` that the backtest gate accepts — polluting the
    DSR/PBO sample with an entry date that never had a session (원칙 A/G measurement integrity).
    """

# Premarket reference time-of-day for a replayed trading date D. 08:30 KST is inside the KRX opening
# call auction (08:30-09:00) but BEFORE the 09:00 continuous open and BEFORE the 15:30 close, so:
#   - latest_completed_session(now=08:30 on D) excludes D (today not complete) -> cutoff = D-1, and
#   - load_candidate_entries' gate (created_at_utc < 09:00 KST on its own day) accepts the re-stamp.
_PREMARKET_KST = time(8, 30)


def _premarket_instant(yyyymmdd: str) -> datetime:
    """The deterministic premarket KST instant (08:30) on the YYYYMMDD trading date."""
    d = datetime.strptime(yyyymmdd, "%Y%m%d").date()
    return datetime.combine(d, _PREMARKET_KST, tzinfo=_KST)


def _guard_history_fn(
    inner: Callable[[str, str, str], Any] | None, as_of_yyyymmdd: str
) -> Callable[[str, str, str], tuple[DailyBar, ...]]:
    """Wrap a PARSED-history fetch fn so it NEVER returns a bar ``date >= as_of`` (barrier 2).

    This operates at the ``KrxBarProvider.history_fn`` seam (PARSED ``tuple[DailyBar]``). The source
    is ALWAYS injected — live = ``ArchiveBarSource.history_fn`` (local SQLite), tests = a stub. There
    is no implicit fallback: the old default called pykrx behind an MDC login, so forgetting the seam
    silently turned an "offline replay" into a credentialed network run. We drop every bar dated
    on/after ``as_of``. Defense in depth: the as-of ``KrxBarProvider`` cutoff already excludes ``D``,
    but stripping at the source guarantees a future bar cannot leak even through a provider-internal
    cutoff bug — the look-ahead bug class is closed at the data boundary, not only at the cutoff.
    """
    if inner is None:
        raise ValueError(
            "historical_replay: history_fn is required (pass ArchiveBarSource.seams()) — "
            "the live KRX/pykrx default was removed in DK-18 S8-c"
        )
    fetcher = inner

    def fetch(start: str, end: str, ticker: str) -> tuple[DailyBar, ...]:
        bars = fetcher(start, end, ticker)
        return tuple(b for b in bars if b.date < as_of_yyyymmdd)

    return fetch


def _guard_by_ticker_fn(
    inner: Callable[[str, str], Any] | None, as_of_yyyymmdd: str
) -> Callable[[str, str], dict[str, OhlcvSnapshotRow]]:
    """Wrap a PARSED by-ticker snapshot fetch fn so it is NEVER called for ``date >= as_of`` (barrier 2).

    This operates at the ``KrxBarProvider.by_ticker_fn`` seam (PARSED ``{ticker: OhlcvSnapshotRow}``).
    The source is ALWAYS injected (live = ``ArchiveBarSource.by_ticker_fn``, tests = a stub) — see
    ``_guard_history_fn`` for why the implicit live default is gone. The by-ticker snapshot is a
    SINGLE trading date's universe; ``KrxBarProvider`` only ever calls it for completed sessions
    (dates ``<= D-1``) derived from the index calendar, so a ``>= D`` call would itself be a cutoff
    bug. We hard-stop it: a snapshot request for a date on/after ``as_of`` returns an empty dict (no
    future universe row can enter).
    """
    if inner is None:
        raise ValueError(
            "historical_replay: by_ticker_fn is required (pass ArchiveBarSource.seams()) — "
            "the live KRX/pykrx default was removed in DK-18 S8-c"
        )
    fetcher = inner

    def fetch(date: str, market: str) -> dict[str, OhlcvSnapshotRow]:
        if date >= as_of_yyyymmdd:
            log.warning(
                "historical_replay: by_ticker requested for date %s >= as_of %s — blocked "
                "(look-ahead guard; would be a cutoff bug)",
                date, as_of_yyyymmdd,
            )
            return {}
        return fetcher(date, market)

    return fetch


class HistoricalBarProvider:
    """As-of-D look-ahead-gated ``BarProvider`` + ``DailyHistoryProvider`` (AB-0001).

    A THIN wrapper over a ``KrxBarProvider`` configured for as-of ``D`` PREMARKET: ``today=D`` +
    ``now_fn`` = 08:30 KST on ``D`` (so D's session is "not complete" → cutoff = D-1). The injected
    KRX fetch fns are guarded (barrier 2) to strip any bar ``date >= D``. Implements the same
    Protocols the live ``KrxBarProvider`` does, so ``run_scan`` consumes it unchanged.

    Construction validates ``as_of_yyyymmdd`` (8-digit date) so a malformed replay date fails loud
    rather than silently producing a degenerate as-of view.
    """

    name = "krx_historical_replay"
    # Same capability advertisement as the live KRX provider: completed daily universe + per-symbol
    # daily history. No minute_bars (intraday replay is out of scope — daily funnel only).
    capabilities = frozenset({"daily_bars", "daily_history"})

    def __init__(
        self,
        as_of_yyyymmdd: str,
        market: str = "KR",
        *,
        by_ticker_fn: Callable[[str, str], Any] | None = None,
        history_fn: Callable[[str, str, str], Any] | None = None,
        universe_window: int = 25,
        min_history_bars: int = 21,
        history_lookback_days: int = 420,
        min_latest_session_tickers: int = 500,
        calendar_fn: Callable[[str, str], list[str]] | None = None,
    ) -> None:
        if len(as_of_yyyymmdd) != 8 or not as_of_yyyymmdd.isdigit():
            raise ValueError(
                f"HistoricalBarProvider: as_of must be YYYYMMDD, got {as_of_yyyymmdd!r}"
            )
        self.as_of_yyyymmdd = as_of_yyyymmdd
        self._market = market
        # Barrier 2: strip any bar dated >= D before the provider ever sees it.
        guarded_by_ticker = _guard_by_ticker_fn(by_ticker_fn, as_of_yyyymmdd)
        guarded_history = _guard_history_fn(history_fn, as_of_yyyymmdd)
        # Barrier 1: as-of construction. now_fn = premarket on D -> latest_completed_session excludes
        # D -> cutoff = D-1. We REUSE KrxBarProvider's universe assembly / RVOL / ATR / trading-day
        # calendar entirely (원칙 D); only the now_fn + the data guard differ from the live path.
        self._inner = KrxBarProvider(
            market,
            today_yyyymmdd=as_of_yyyymmdd,
            universe_window=universe_window,
            min_history_bars=min_history_bars,
            history_lookback_days=history_lookback_days,
            min_latest_session_tickers=min_latest_session_tickers,
            sleep_fn=lambda _s: None,  # replay: no live rate-limit throttle on injected fetchers
            by_ticker_fn=guarded_by_ticker,
            history_fn=guarded_history,
            calendar_fn=calendar_fn,
            now_fn=lambda: _premarket_instant(as_of_yyyymmdd),
        )

    def get_universe_bars(self, market: str, trading_date: str) -> dict[str, BarData]:
        """As-of-D universe: each symbol's latest COMPLETED bar (date <= D-1), indicators from
        sessions <= D-1. Delegates to the as-of KrxBarProvider (cutoff = D-1)."""
        return self._inner.get_universe_bars(market, trading_date)

    def get_daily_history(
        self, symbol: str, trading_date: str
    ) -> tuple[DailyBar, ...] | None:
        """As-of-D completed daily history: bars with date <= D-1 (NO bar >= D). Delegates to the
        as-of KrxBarProvider (cutoff = D-1) on top of the date-guarded history fetch."""
        return self._inner.get_daily_history(symbol, trading_date)

    @property
    def latest_completed_date(self) -> str | None:
        """The as-of completed session (YYYY-MM-DD) = D-1 (or None if no completed session). Injected
        into run_scan as expected_bar_date so the funnel's STALE check is anchored at D-1."""
        return self._inner.latest_completed_date


# ── trading-day calendar (REUSE KrxBarProvider's KOSPI index calendar — never fabricate dates) ──


def enumerate_trading_dates(
    start_yyyymmdd: str,
    end_yyyymmdd: str,
    *,
    calendar_fn: Callable[[str, str], list[str]] | None = None,
) -> list[str]:
    """Past KR trading dates (YYYYMMDD, ascending) in [start, end], from the KOSPI index calendar.

    ``calendar_fn`` is REQUIRED and live = ``ArchiveBarSource.calendar_fn`` → the archive's
    ``index_bars`` (U001 KOSPI) trading days: weekends and public holidays are intrinsically excluded
    because the index is only computed on open days. We NEVER synthesize a date range with weekday
    math (a fabricated weekend/holiday would become a replay date with no real session → degenerate
    as-of view), and there is no implicit live-KRX default any more (DK-18 S8-c).
    """
    if calendar_fn is None:
        raise ValueError(
            "enumerate_trading_dates: calendar_fn is required (pass "
            "ArchiveBarSource.calendar_fn) — the live KRX/pykrx default was removed in DK-18 S8-c"
        )
    dates = calendar_fn(start_yyyymmdd, end_yyyymmdd)
    return sorted(d for d in dates if start_yyyymmdd <= d <= end_yyyymmdd)


def last_n_trading_dates(
    n: int,
    end_yyyymmdd: str,
    *,
    lookback_days: int = 90,
    calendar_fn: Callable[[str, str], list[str]] | None = None,
) -> list[str]:
    """The last ``n`` trading dates on/before ``end`` (ascending), from the KOSPI index calendar.

    ``lookback_days`` calendar days back is the search window (>> n trading days to cover weekends/
    holidays). Returns up to ``n`` dates (fewer if the window holds fewer). Reuses
    ``enumerate_trading_dates`` (no fabricated dates).
    """
    if n < 1:
        raise ValueError(f"last_n_trading_dates: n must be >= 1, got {n}")
    start = (
        datetime.strptime(end_yyyymmdd, "%Y%m%d").date() - timedelta(days=lookback_days)
    ).strftime("%Y%m%d")
    dates = enumerate_trading_dates(start, end_yyyymmdd, calendar_fn=calendar_fn)
    return dates[-n:]


# ── replay orchestration (funnel over a past date → look-ahead-gated candidate file) ──


@dataclass(frozen=True)
class ReplayResult:
    """One replayed trading date's outcome."""

    trading_date: str           # YYYY-MM-DD (D, the replayed session)
    as_of_yyyymmdd: str         # D (YYYYMMDD)
    latest_completed_date: str | None  # D-1 (YYYY-MM-DD) the scan was anchored at
    candidate_file: Path | None
    candidate_count: int
    universe_count: int
    created_at_utc: str         # the premarket-of-D stamp written into the file


@dataclass(frozen=True)
class ReplaySummary:
    """A replay run over a date range."""

    results: tuple[ReplayResult, ...]
    candidate_files: tuple[Path, ...] = field(default_factory=tuple)


def _restamp_premarket(path: Path, as_of_yyyymmdd: str) -> str:
    """Re-stamp a just-written candidate file's ``created_at_utc`` to PREMARKET-of-D (08:30 KST on D).

    ``run_scan``/``write_candidate_file`` stamps ``created_at_utc=utc_now_iso()`` (the real wall
    clock), which would FAIL ``load_candidate_entries``' look-ahead gate for a replayed date. We
    rewrite it to the deterministic premarket instant on D (the price/time the as-of scan represents),
    then re-validate via ``parse_candidate_file`` (so a malformed re-stamp fails loud, not silently).
    ``trading_date`` is already D (run_scan was called with trading_date=D-dashed), so the gate's
    "scan KST date == trading_date" holds. Returns the stamped ``created_at_utc``.

    표기 = **UTC**(SB-4 티켓): 필드명이 ``*_utc`` 인데 +09:00 오프셋을 쓰면 소비자가 오프셋을
    안 읽는 순간 9시간이 틀어진다. 같은 순간을 ``astimezone(UTC)`` 로 정규화한다 — 게이트
    (``_is_premarket_eod_eligible``)는 tz-aware 를 KST 로 변환해 판정하므로 결과 불변.
    """
    data = read_json(path)
    created = _premarket_instant(as_of_yyyymmdd).astimezone(UTC).isoformat()
    data["created_at_utc"] = created
    parse_candidate_file(data)  # re-validate the look-ahead-safe stamp (fail loud on corruption)
    write_json(path, data)
    return created


def _assert_not_prod_candidates_dir(output_dir: Path) -> None:
    """Fail-closed leak guard (SB-4 MAJOR, sibling = ``scan_orchestration.run_measurement_scan_once``).

    A replay must NEVER write into the production candidates dir (``data/observe/candidates``): the
    trade runner / scenario queue / surface export glob that dir, and a replayed file re-stamped to
    premarket-of-D passes the same look-ahead gate live files do — one mistyped ``output_dir`` would
    feed REPLAYED candidates straight into the live shadow queue. Same dir-NAME contract as the
    sibling guard; the name is the ``trade.shared.paths.CANDIDATES_DIRNAME`` SSOT.
    """
    if output_dir.name == CANDIDATES_DIRNAME or output_dir.resolve().name == CANDIDATES_DIRNAME:
        raise ValueError(
            "replay output_dir must NOT be the production candidates dir "
            f"(leak guard — replayed files would enter the live shadow queue): got {output_dir}"
        )


def replay_date(
    as_of_yyyymmdd: str,
    output_dir: str | Path,
    *,
    market: str = "KR",
    scan_mode: str = "PREMARKET",
    top_n: int = 10,
    by_ticker_fn: Callable[[str, str], Any] | None = None,
    history_fn: Callable[[str, str, str], Any] | None = None,
    calendar_fn: Callable[[str, str], list[str]] | None = None,
    require_trading_day: bool = True,
    provider_kwargs: dict[str, Any] | None = None,
) -> ReplayResult:
    """Replay the scanner funnel AS-OF a single past trading date D → a look-ahead-gated candidate file.

    Builds a ``HistoricalBarProvider`` for D (cutoff = D-1, future bars stripped), runs ``run_scan``
    with ``trading_date=D`` and ``expected_bar_date=D-1`` (so STALE is anchored at the as-of session),
    then RE-STAMPS ``created_at_utc`` to premarket-of-D so ``load_candidate_entries`` accepts it. No
    ``now_iso``/``reject_sink`` is passed — the replay produces ACCEPTED candidates (the backtest
    runner's input); reject-cohort replay is a separate concern (Track2 over-filter, not DSR/PBO).

    ``require_trading_day`` (default True, Codex MAJOR): D must be a real KR trading day per the KOSPI
    index calendar — otherwise ``NotATradingDayError`` (a weekend/holiday D would produce a candidate
    file with a fictional ``trading_date`` that the backtest gate accepts, contaminating the sample).
    The boundary is closed here rather than relying on the CLI feeding only calendar dates.
    """
    output_dir = Path(output_dir)
    _assert_not_prod_candidates_dir(output_dir)
    output_dir.mkdir(parents=True, exist_ok=True)
    if calendar_fn is None:
        # KrxBarProvider 는 calendar_fn=None 이면 라이브 KRX 지수 캘린더로 떨어진다. 봉만
        # 아카이브고 캘린더만 네트워크인 반쪽 오프라인이 생기지 않도록 여기서 막는다.
        raise ValueError(
            "replay_date: calendar_fn is required (pass ArchiveBarSource.seams()) — "
            "the live KRX/pykrx calendar default was removed in DK-18 S8-c"
        )
    if require_trading_day and as_of_yyyymmdd not in enumerate_trading_dates(
        as_of_yyyymmdd, as_of_yyyymmdd, calendar_fn=calendar_fn
    ):
        raise NotATradingDayError(
            f"replay date {as_of_yyyymmdd} is not a KR trading day (weekend/holiday) — "
            f"refusing to stamp a fictional trading_date (use a calendar date or set "
            f"require_trading_day=False to override)"
        )
    pkw = provider_kwargs or {}
    provider = HistoricalBarProvider(
        as_of_yyyymmdd,
        market,
        by_ticker_fn=by_ticker_fn,
        history_fn=history_fn,
        calendar_fn=calendar_fn,
        **pkw,
    )
    trading_date = _dash(as_of_yyyymmdd)  # D as YYYY-MM-DD (run_scan's trading_date)
    replay_cutoff = _premarket_instant(as_of_yyyymmdd).isoformat()
    report: ScanReport = run_scan(
        provider,
        market,
        scan_mode,
        trading_date,
        output_dir,
        top_n=top_n,
        run_id=new_run_id(),
        # Candidate/scan evidence was added after the original replay implementation.  It must use
        # the historical PIT instant, never the machine's current wall clock.
        now_iso=replay_cutoff,
        # Anchor the funnel's data-quality STALE check at the as-of completed session (D-1), exactly
        # as the live premarket path does (scan_runner passes provider.latest_completed_date).
        expected_bar_date=provider.latest_completed_date,
        # Daily-structure specialists (VCP/oversold/gapdown) see history <= D-1 via the SAME provider.
        daily_history_provider=provider,
    )
    created = ""
    if report.path is not None:
        created = _restamp_premarket(report.path, as_of_yyyymmdd)
    return ReplayResult(
        trading_date=trading_date,
        as_of_yyyymmdd=as_of_yyyymmdd,
        latest_completed_date=provider.latest_completed_date,
        candidate_file=report.path,
        candidate_count=report.candidate_count,
        universe_count=report.universe_count,
        created_at_utc=created,
    )


def replay_dates(
    dates_yyyymmdd: list[str],
    output_dir: str | Path,
    *,
    market: str = "KR",
    scan_mode: str = "PREMARKET",
    top_n: int = 10,
    by_ticker_fn: Callable[[str, str], Any] | None = None,
    history_fn: Callable[[str, str, str], Any] | None = None,
    calendar_fn: Callable[[str, str], list[str]] | None = None,
    provider_kwargs: dict[str, Any] | None = None,
) -> ReplaySummary:
    """Replay the funnel as-of each date in ``dates_yyyymmdd`` (a cohort of candidate files).

    Each date is independent (its own as-of provider). A single date's failure is logged and skipped
    (fail-soft per date — one bad session must not abort the whole cohort), so the runner still emits
    every other date's file. Returns the per-date results + the written candidate file paths (the
    EXACT input ``backtest_overfitting_runner.load_candidate_entries`` consumes).
    """
    # Guard BEFORE the loop too: the per-date fail-soft below swallows exceptions, which would turn
    # the leak guard's ValueError into N logged warnings instead of one loud refusal.
    _assert_not_prod_candidates_dir(Path(output_dir))
    results: list[ReplayResult] = []
    files: list[Path] = []
    for d in sorted(set(dates_yyyymmdd)):
        try:
            res = replay_date(
                d, output_dir, market=market, scan_mode=scan_mode, top_n=top_n,
                by_ticker_fn=by_ticker_fn, history_fn=history_fn, calendar_fn=calendar_fn,
                provider_kwargs=provider_kwargs,
            )
        except Exception as exc:  # fail-soft per date — one bad session must not kill the cohort
            log.warning("historical_replay: date %s failed: %s", d, exc)
            continue
        results.append(res)
        if res.candidate_file is not None:
            files.append(res.candidate_file)
        log.info(
            "replay_date_done",
            extra={
                "trading_date": res.trading_date,
                "universe": res.universe_count,
                "candidates": res.candidate_count,
                "candidate_file": str(res.candidate_file) if res.candidate_file else None,
            },
        )
    return ReplaySummary(results=tuple(results), candidate_files=tuple(files))


# ── CLI ──────────────────────────────────────────────────────────────────────


def _parse_args(argv: list[str] | None = None) -> argparse.Namespace:
    p = argparse.ArgumentParser(
        description="AB-0001 look-ahead-gated historical replay: run the scanner funnel over the "
        "last N past trading dates and emit a cohort of candidate files for the backtest/"
        "overfitting runner to measure."
    )
    p.add_argument(
        "--bars-archive", required=True,
        help="로컬 봉 아카이브(SQLite) 경로 — 봉·유니버스·거래일 캘린더의 단일 소스. "
             "오프라인·고속이고, 2010년 이후는 상장폐지 종목까지 포함해 생존편향이 없다.",
    )
    p.add_argument("--market", default="KR")
    p.add_argument(
        "--last-n-days", type=int, default=20,
        help="replay the last N trading dates on/before --end-date (default 20)",
    )
    p.add_argument(
        "--end-date", default=None,
        help="YYYYMMDD; last replay date (default = today KST). Each date D is scanned AS-OF its own "
        "premarket (cutoff D-1) — no future bar leaks.",
    )
    p.add_argument(
        "--output-dir", required=True,
        help="directory for the replayed candidate files (the backtest runner's --candidates-file)",
    )
    p.add_argument("--top-n", type=int, default=10)
    p.add_argument("--scan-mode", default="PREMARKET", help="candidate.v1 scan_mode label")
    p.add_argument("--log-json", action="store_true")
    return p.parse_args(argv)


def main(argv: list[str] | None = None) -> int:
    args = _parse_args(argv)
    configure_logging(level="INFO", json_output=args.log_json)

    # 데이터 소스 = 로컬 봉 아카이브 하나. KRX MDC 로그인 경로는 DK-18 S8-c 에서 삭제했다 —
    # 쓰지도 않을 자격증명을 요구하는 분기를 남기면 "오프라인 재생"이라는 말이 거짓이 된다.
    from stockbot.learning.measurement.archive_bar_source import ArchiveBarSource

    source = ArchiveBarSource(args.bars_archive)
    seams: dict[str, Any] = source.seams()
    log.info("replay source = archive", extra=source.provenance())

    end = args.end_date or datetime.now(_KST).strftime("%Y%m%d")
    if len(end) != 8 or not end.isdigit():
        log.error("invalid --end-date %r (want YYYYMMDD)", end)
        return 1
    dates = last_n_trading_dates(args.last_n_days, end, calendar_fn=seams.get("calendar_fn"))
    if not dates:
        log.error("no past trading dates resolved for last %d on/before %s", args.last_n_days, end)
        return 1
    log.info(
        "historical_replay starting",
        extra={"n_dates": len(dates), "first": dates[0], "last": dates[-1]},
    )
    try:
        summary = replay_dates(
            dates, args.output_dir, market=args.market, scan_mode=args.scan_mode,
            top_n=args.top_n, **seams,
        )
    finally:
        source.close()
    total = sum(r.candidate_count for r in summary.results)
    log.info(
        "historical_replay done",
        extra={
            "dates_replayed": len(summary.results),
            "candidate_files": len(summary.candidate_files),
            "total_candidates": total,
        },
    )
    return 0 if summary.candidate_files else 1


if __name__ == "__main__":
    raise SystemExit(main())
