"""KrxFactorMomentumProvider — live data source for residual + dynamic momentum (V2 port).

Wires the PURE cross-sectional factor math in :mod:`v3_discord.scanner.factor_momentum`
(``compute_residual_momentum_map`` / ``compute_dynamic_momentum_map``) to a live KRX data source.
The math modules are dangling without this adapter; this builds the per-symbol completed-close map
+ the market (KOSPI) index close series ONCE per scan, computes BOTH factor maps, and exposes
``get_residual_momentum(symbol)`` / ``get_dynamic_momentum(symbol)`` lookups (the
ResidualMomentumProvider / DynamicMomentumProvider seams in ``signal_enrichment``).

Mirrors ``KrxRsRatingProvider`` EXACTLY (same data-sourcing decisions):

- **adjusted prices** via ``krx_ohlcv.fetch_ohlcv_history`` (pykrx ``get_market_ohlcv_by_date``,
  adjusted=True = 수정주가) — a split makes a 252-day momentum/beta catastrophically wrong if
  unadjusted. Per-symbol fetch is the cost; accepted (gated to PREMARKET_DAILY).
- **bounded universe**: top-N most-liquid names by turnover (default 500). The factor is a
  CROSS-SECTION among the liquid pool the scanner actually trades — the correct benchmark, and it
  caps the per-symbol fetch count. Same ``fetch_universe`` + ``filter_universe_rows`` path as RS.
- **market-index series for the beta hedge**: the residual-momentum OLS regresses each stock's
  daily returns on the MARKET's daily returns. The market series = the KOSPI index (ticker 1001)
  daily ADJUSTED-equivalent closes via pykrx ``get_index_ohlcv_by_date`` — the SAME pykrx/authed-
  KRX path the bar provider already uses for the trading-day calendar (``krx_bar_provider.
  _default_calendar_fn``), parsed by the existing ``parse_ohlcv_history_frame`` (the index frame
  has the identical 시가/고가/저가/종가/거래량 schema, live-confirmed in pykrx's docstring). This
  is a v3_discord-safe read-only KRX fetch — NOT a v3_trader import (v3_trader sources the index
  via KIS; importing it would violate the process boundary). Dynamic momentum is market-independent
  (per-stock vol scaling) and needs no index.
- **look-ahead gate**: everything is anchored to ``latest_completed_date`` (a COMPLETED session,
  NOT today). History is fetched with ``end=latest_completed`` and each bar is additionally filtered
  to ``DailyBar.date <= latest_completed`` before extracting closes, so a forming/today bar can never
  leak into the trailing windows. The skip-month and vol windows are themselves trailing.
- **fail-soft per symbol**: a failed/empty history fetch for one symbol is skipped (honest); a total
  universe-fetch failure OR a failed index fetch yields empty maps (every lookup None, honest).
- **lazy build-once**: both cross-sections are computed on the FIRST lookup and cached for the
  provider's lifetime (one scan run). Self-sourcing like ``build_sector_rs_provider``.

measure-then-weight (V3 ⑤): this module only produces the factor maps. The funnel votes set
``family_scores={}`` so the factors have ZERO ranking / activation weight until Track2 measures edge.

Pure-ish: depends only on engine/shared/ + scanner siblings + injected fetch callables. No network at
import; all fetches accept injected functions so unit tests run with no I/O. authed KRX session is a
precondition of the live default fetchers (installed once at boot by ``build_live_provider``).
"""
from __future__ import annotations

import math
from collections.abc import Callable
from datetime import datetime, timedelta

from engine.shared.market_data.daily_bar import DailyBar
from engine.shared.utils.logging import get_logger
from v3_discord.scanner.datasources.krx_ohlcv import (
    fetch_ohlcv_history,
    fetch_symbols_concurrent,
    parse_ohlcv_history_frame,
)
from v3_discord.scanner.datasources.krx_universe import (
    UniverseRow,
    fetch_universe,
    filter_universe_rows,
)
from v3_discord.scanner.factor_momentum import (
    DynamicMomentumParams,
    DynamicMomentumSignal,
    ResidualMomentumParams,
    ResidualMomentumSignal,
    compute_dynamic_momentum_map,
    compute_residual_momentum_map,
)

log = get_logger(__name__)

# candidate-schema market → pykrx 서브마켓 (KrxRsRatingProvider와 동형).
_MARKET_MAP: dict[str, tuple[str, ...]] = {
    "KR": ("KOSPI", "KOSDAQ"),
}

# KOSPI 지수 = 시장 벤치마크(beta hedge). krx_bar_provider._KOSPI_INDEX와 동일 티커.
_KOSPI_INDEX = "1001"

# Universe fetch callable: (date_yyyymmdd, pykrx_market) -> list[UniverseRow].
UniverseFetch = Callable[[str, str], list[UniverseRow]]
# History fetch callable: (start_yyyymmdd, end_yyyymmdd, ticker) -> tuple[DailyBar, ...].
HistoryFetch = Callable[[str, str, str], tuple[DailyBar, ...]]
# Index fetch callable: (start_yyyymmdd, end_yyyymmdd, index_ticker) -> tuple[DailyBar, ...].
IndexFetch = Callable[[str, str, str], tuple[DailyBar, ...]]


def _submarkets(market: str) -> tuple[str, ...]:
    subs = _MARKET_MAP.get(market)
    if subs is None:
        raise ValueError(
            f"KrxFactorMomentumProvider: unsupported market {market!r} "
            f"(supported: {sorted(_MARKET_MAP)})"
        )
    return subs


def _fetch_index_history(start: str, end: str, index_ticker: str) -> tuple[DailyBar, ...]:
    """KOSPI 지수 일봉 history → tuple[DailyBar] (chronological). authed KRX 세션 선행.

    pykrx get_index_ohlcv_by_date(start, end, ticker)는 종목 history와 동일한
    시가/고가/저가/종가/거래량 스키마(pykrx docstring 라이브 확정) → parse_ohlcv_history_frame 재사용.
    """
    from pykrx import stock

    return parse_ohlcv_history_frame(stock.get_index_ohlcv_by_date(start, end, index_ticker))


class KrxFactorMomentumProvider:
    """Symbol → residual & dynamic momentum signals among the top-N most-liquid KR names.

    Implements ResidualMomentumProvider (``get_residual_momentum``) + DynamicMomentumProvider
    (``get_dynamic_momentum``). Builds BOTH cross-sections ONCE on first lookup (lazy) from adjusted
    daily closes ≤ ``latest_completed_date`` (+ the KOSPI index series for the residual beta hedge),
    then caches them for the scan's lifetime. Unknown / insufficient / sub-min-symbols → None.
    """

    def __init__(
        self,
        latest_completed_date: str,
        *,
        top_n: int = 500,
        history_calendar_days: int = 620,
        residual_params: ResidualMomentumParams | None = None,
        dynamic_params: DynamicMomentumParams | None = None,
        market: str = "KR",
        index_ticker: str = _KOSPI_INDEX,
        universe_fetch: UniverseFetch | None = None,
        history_fetch: HistoryFetch | None = None,
        index_fetch: IndexFetch | None = None,
        build_budget_s: float = 180.0,
        max_workers: int = 8,
    ) -> None:
        """latest_completed_date = YYYYMMDD of the most recent COMPLETED session (look-ahead anchor).

        top_n caps the liquid pool (turnover desc). RESIDUAL momentum needs
        lookback(252)+skip(21)+beta_window(126)+2 ≈ 401 trading days of returns; at ~245 KR
        trading days/year that is ~600 calendar days, so history_calendar_days defaults to 620
        (Codex MAJOR: the old 500 ≈ 343 trading days STARVED the residual map — it would compute
        empty live while dynamic momentum, which needs far fewer bars, still worked). market="KR"
        merges KOSPI+KOSDAQ. All fetches injectable for network-free tests (defaults = live pykrx
        adapters; authed KRX session required).
        """
        if not (isinstance(latest_completed_date, str) and len(latest_completed_date) == 8
                and latest_completed_date.isdigit()):
            raise ValueError(
                f"latest_completed_date must be YYYYMMDD, got {latest_completed_date!r}"
            )
        if top_n < 1:
            raise ValueError("top_n must be >= 1")
        if build_budget_s <= 0:
            raise ValueError("build_budget_s must be > 0")
        if max_workers < 1:
            raise ValueError("max_workers must be >= 1")
        self._latest = latest_completed_date
        self._top_n = top_n
        self._history_days = history_calendar_days
        self._build_budget_s = build_budget_s
        self._max_workers = max_workers
        self._residual_params = residual_params or ResidualMomentumParams()
        self._dynamic_params = dynamic_params or DynamicMomentumParams()
        self._submarkets = _submarkets(market)
        self._index_ticker = index_ticker
        self._universe_fetch: UniverseFetch = (
            universe_fetch if universe_fetch is not None else fetch_universe
        )
        self._history_fetch: HistoryFetch = (
            history_fetch if history_fetch is not None else fetch_ohlcv_history
        )
        self._index_fetch: IndexFetch = (
            index_fetch if index_fetch is not None else _fetch_index_history
        )
        self._start = (
            datetime.strptime(latest_completed_date, "%Y%m%d")
            - timedelta(days=history_calendar_days)
        ).strftime("%Y%m%d")
        self._residual_map: dict[str, ResidualMomentumSignal] | None = None
        self._dynamic_map: dict[str, DynamicMomentumSignal] | None = None
        self._built = False

    # ---- public seams ------------------------------------------------------ #

    def get_residual_momentum(self, symbol: str) -> ResidualMomentumSignal | None:
        if not self._built:
            self._build()
        assert self._residual_map is not None
        return self._residual_map.get(symbol)

    def get_dynamic_momentum(self, symbol: str) -> DynamicMomentumSignal | None:
        if not self._built:
            self._build()
        assert self._dynamic_map is not None
        return self._dynamic_map.get(symbol)

    # ---- lazy build -------------------------------------------------------- #

    def _build(self) -> None:
        """top-N liquid universe → per-symbol adjusted completed closes + KOSPI index closes →
        compute residual & dynamic momentum maps. Never raises out of the build (all-None on
        failure, honest). Sets both maps + the built flag.
        """
        self._built = True
        self._residual_map = {}
        self._dynamic_map = {}

        symbols = self._select_top_n_liquid()
        if not symbols:
            return

        # Per-symbol date->close maps (oldest sessions keyed by YYYYMMDD), look-ahead-gated.
        # RS provider와 동일: per-symbol 수정주가 fetch(naver=스레드 안전)를 I/O 병렬로 + wall-clock 예산.
        # 예산 초과 시 두 맵을 빈 채로 두고 omit(honest) → candidate_writer가 안 막힌다(factor는
        # measure-then-weight라 무영향). 개별 hang은 scan_runner requests timeout이 끊는다.
        symbol_to_dated, budget_hit, fetched = fetch_symbols_concurrent(
            symbols, self._completed_closes_by_date,
            max_workers=self._max_workers, budget_s=self._build_budget_s,
        )
        if budget_hit:
            log.warning(
                "factor_build_budget_exceeded",
                extra={"budget_s": self._build_budget_s, "fetched": fetched, "total": len(symbols)},
            )
            return  # _residual_map/_dynamic_map stay {} (set at top) — honest omit

        # dynamic momentum is market-independent (per-stock vol scaling) — uses the stock's own
        # chronological closes; no market alignment needed. Compute even if the index fetch fails.
        symbol_to_closes = {
            sym: [c for _, c in sorted(dated.items())] for sym, dated in symbol_to_dated.items()
        }
        self._dynamic_map = compute_dynamic_momentum_map(symbol_to_closes, self._dynamic_params)

        # residual momentum REGRESSES stock returns on MARKET returns, so the two series MUST be
        # DATE-aligned (V2 uses an index intersection — residual_momentum.py:216). A halt / missing
        # session in one stock would otherwise shift its returns one day vs the index and corrupt
        # beta. We intersect each stock's dates with the index's dates and feed the math closes that
        # share the SAME calendar (Codex MAJOR: positional trailing alignment was a silent bug).
        index_dated = self._index_closes_by_date()
        if index_dated is not None and symbol_to_dated:
            aligned_stock, aligned_market = self._date_align(symbol_to_dated, index_dated)
            self._residual_map = compute_residual_momentum_map(
                aligned_stock, aligned_market, self._residual_params
            )
        log.info(
            "factor_momentum_map_built",
            extra={
                "latest_completed": self._latest,
                "universe_top_n": len(symbols),
                "with_history": len(symbol_to_dated),
                "residual_rated": len(self._residual_map),
                "dynamic_rated": len(self._dynamic_map),
                "index_available": index_dated is not None,
            },
        )

    @staticmethod
    def _date_align(
        symbol_to_dated: dict[str, dict[str, float]], index_dated: dict[str, float]
    ) -> tuple[dict[str, list[float]], list[float]]:
        """Calendar-align every symbol to the KOSPI index date spine → (aligned stock closes,
        market closes), oldest-first over the SAME dates (V2 calendar-intersection, residual
        beta hedge correctness).

        The map math takes ONE market series, so the index's own trading dates are the common
        spine. Each symbol is projected onto that spine: on a date the symbol traded, its close is
        used; on a date it was halted/missing, its last known close is carried forward (a 0-return
        that day, aligned to the index's return) — this keeps stock_return[i] paired with
        market_return[i] on the SAME calendar date (positional trailing alignment did not). A symbol
        with a LEADING gap (no close before the spine starts) cannot be aligned and is dropped
        (honest — never fabricate a leading price). The math's own min-bar/skip/dispersion guards
        then apply to the aligned series.
        """
        index_dates = sorted(index_dated)
        market_closes = [index_dated[d] for d in index_dates]
        aligned: dict[str, list[float]] = {}
        for sym, dated in symbol_to_dated.items():
            closes: list[float] = []
            last: float | None = None
            leading_gap = False
            for d in index_dates:
                if d in dated:
                    last = dated[d]
                if last is None:
                    leading_gap = True  # spine date precedes this symbol's first trade
                    break
                closes.append(last)  # carry-forward on a halted date (0-return vs the index)
            if not leading_gap and len(closes) == len(index_dates):
                aligned[sym] = closes
        return aligned, market_closes

    def _select_top_n_liquid(self) -> list[str]:
        """Fetch universe (KOSPI+KOSDAQ for KR), apply the tradeable-universe filter, sort by
        turnover desc, take top_n tickers. Identical honesty contract to KrxRsRatingProvider:
        a fetch raising OR a submarket returning ZERO rows → [] (empty maps) — never proceed with
        a partial (KOSPI-only) cross-section that would invisibly contaminate the ranking + cohort.
        """
        per_sub: list[list[UniverseRow]] = []
        for sub in self._submarkets:
            try:
                rows = self._universe_fetch(self._latest, sub)
            except Exception as exc:  # network / pykrx / parse — honest empty
                log.warning(
                    "factor_momentum: universe fetch failed for %s@%s: %s — maps empty (all None)",
                    sub, self._latest, exc,
                )
                return []
            if not rows:
                log.warning(
                    "factor_momentum: empty universe for %s@%s — maps empty (partial benchmark "
                    "would contaminate the cross-section)", sub, self._latest,
                )
                return []
            per_sub.append(rows)

        merged: list[UniverseRow] = [r for rows in per_sub for r in rows]
        eligible = filter_universe_rows(merged)
        if not eligible:
            log.warning(
                "factor_momentum: no tradeable-universe rows for %s — maps empty", self._latest
            )
            return []

        def _key(r: UniverseRow) -> tuple[float, str]:
            t = r.turnover_krw
            primary = -t if isinstance(t, (int, float)) and math.isfinite(t) else math.inf
            return (primary, r.ticker)

        eligible.sort(key=_key)
        return [r.ticker for r in eligible[: self._top_n]]

    def _completed_closes_by_date(self, symbol: str) -> dict[str, float] | None:
        """Adjusted completed daily closes for ``symbol`` as a {YYYYMMDD: close} map, ≤ latest.

        Per-symbol fail-soft (KrxRsRatingProvider 동형): fetch raising / empty → None (skipped).
        Defensively filters ``DailyBar.date <= latest_completed`` so a today/forming bar cannot leak
        into the trailing windows. Returned as a date map so the residual hedge can calendar-align
        the stock to the index (the factor math enforces its own min-bar requirements downstream).
        """
        try:
            bars = self._history_fetch(self._start, self._latest, symbol)
        except Exception as exc:
            log.warning("factor_momentum_history_failed", extra={"symbol": symbol, "error": str(exc)})
            return None
        if not bars:
            return None
        dated = {b.date: b.close for b in bars if b.date <= self._latest}
        return dated or None

    def _index_closes_by_date(self) -> dict[str, float] | None:
        """KOSPI index adjusted-equivalent completed closes as a {YYYYMMDD: close} map, ≤ latest.

        A failed/empty index fetch → None (residual momentum omitted for the whole scan; dynamic
        momentum is unaffected — it needs no index). look-ahead-gated to ≤ latest_completed.
        """
        try:
            bars = self._index_fetch(self._start, self._latest, self._index_ticker)
        except Exception as exc:
            log.warning(
                "factor_momentum: index fetch failed (%s) — residual momentum omitted: %s",
                self._index_ticker, exc,
            )
            return None
        if not bars:
            return None
        dated = {b.date: b.close for b in bars if b.date <= self._latest}
        return dated or None


__all__ = ["KrxFactorMomentumProvider"]
