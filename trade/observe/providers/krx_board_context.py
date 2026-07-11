"""KrxBoardContextProvider — live KOSPI/KOSDAQ index bars + market investor flow (flow/03 input).

Wires real inputs into ``build_market_context``'s board sub-states (trend / volatility / kr_flow) so
the previously dormant builder is driven live. Everything here is a SOFT cohort / provenance axis —
zero ranking weight, no gate (flow/03 §0, trade-inert). Sources (keyless, authed KRX session, same
context ``build_market_context`` is called from):

- **index daily bars**: pykrx ``get_index_ohlcv_by_date(start, end, index_ticker)`` → the same
  시가/고가/저가/종가/거래량 schema as per-stock history → parsed via the shared
  ``parse_ohlcv_history_frame`` into chronological ``DailyBar`` (krx_factor_provider uses the same
  reuse). Index tickers are pykrx's group-prefixed composites: KOSPI=``1001``, KOSDAQ=``2001`` —
  confirmed from pykrx ``IndexTicker`` source (group "1"=KOSPI / "2"=KOSDAQ prepended to base
  "001"; the KOSPI=1001 ticker is also pinned in krx_factor_provider/krx_bar_provider).
- **market investor flow**: pykrx ``get_market_trading_value_by_date(from, to, "KOSPI"/"KOSDAQ",
  on="순매수")`` returns the SAME 외국인합계/기관합계 columns (per pykrx docstring, live example) that
  the existing ``fetch_investor_flow`` (via ``parse_investor_flow_frame``) already parses — reused
  by passing the board name in the ticker position (pykrx routes ``KOSPI``/``KOSDAQ`` to the
  whole-market series).

Discipline (mirrors KrxMarketBreadthProvider):
- **look-ahead gate**: anchored to ``latest_completed_date``; both fetch windows end there and any
  bar/day newer than it is dropped (completed sessions only — no forming bar into the regime math).
- **one call per board per kind**: lazy + cached for the scan's lifetime. The index lookback is the
  MINIMUM the builder consumes: ``compute_trend_state`` needs 264 completed bars and the KOSDAQ
  ``compute_volatility_state`` percentile needs ~281 → ~500 calendar days clears that with a
  long-holiday margin (over-fetch is avoided — it is still ONE call, just a wide date range). Flow
  needs the 20-day z-score window → ~60 calendar days.
- **fail-soft**: any fetch raising / empty → ``None`` for that input (builder leaves the sub-state
  ``None``, honest). A board-context failure NEVER aborts the scan (원칙 G — same as breadth).

Pure-ish: no network at import; the two fetch callables are injectable so unit tests run with no I/O.
An authed KRX session is a precondition of the live default fetchers (installed once at boot by
``build_live_provider``).
"""
from __future__ import annotations

from collections.abc import Callable, Sequence
from datetime import datetime, timedelta

from trade.observe.market_data.daily_bar import DailyBar
from trade.observe.providers.krx_investor_flow import fetch_investor_flow
from trade.observe.providers.krx_ohlcv import parse_ohlcv_history_frame
from trade.shared.utils.logging import get_logger
from trade.strategy.signals.flow_signals.supply_flow import InvestorFlowDay

log = get_logger(__name__)

# pykrx index ticker per board (group-prefixed composite — IndexTicker source: 1xxx KOSPI / 2xxx KOSDAQ).
_INDEX_TICKER: dict[str, str] = {"KOSPI": "1001", "KOSDAQ": "2001"}

# Index lookback = builder's MINIMUM consumed window + holiday margin. trend needs 264 completed bars,
# KOSDAQ vol percentile ~281 → ~500 calendar days (≈ 340 trading days) clears both. One call, wide range.
_INDEX_LOOKBACK_DAYS = 500
# Flow lookback = kr_flow_state's 20-day z-score window + margin (~40 trading days).
_FLOW_LOOKBACK_DAYS = 60

# Index history fetch callable: (start_yyyymmdd, end_yyyymmdd, index_ticker) -> tuple[DailyBar, ...].
IndexFetch = Callable[[str, str, str], tuple[DailyBar, ...]]
# Flow fetch callable: (board, start_yyyymmdd, end_yyyymmdd) -> list[InvestorFlowDay] (ascending).
FlowFetch = Callable[[str, str, str], list[InvestorFlowDay]]


def _default_index_fetch(start: str, end: str, index_ticker: str) -> tuple[DailyBar, ...]:
    """pykrx index daily bars → chronological ``DailyBar`` (authed KRX). Same reuse as krx_factor."""
    from pykrx import stock

    return parse_ohlcv_history_frame(stock.get_index_ohlcv_by_date(start, end, index_ticker))


def _default_flow_fetch(board: str, start: str, end: str) -> list[InvestorFlowDay]:
    """pykrx whole-market investor net purchase (순매수) → ``InvestorFlowDay`` (authed KRX).

    ``fetch_investor_flow`` binds ``get_market_trading_value_by_date`` + ``parse_investor_flow_frame``;
    passing ``board`` (``KOSPI``/``KOSDAQ``) in the ticker position selects the whole-market series.
    """
    return fetch_investor_flow(board, start, end)


class KrxBoardContextProvider:
    """Per-board index bars + market investor flow for ``build_market_context`` (scan-level, cached).

    Implements ``BoardContextProvider``. Each ``get_*`` fetches ONCE per board (lazy) and caches the
    result (including ``None``) for the scan's lifetime. Fetch failure / empty → ``None`` (honest).
    """

    def __init__(
        self,
        latest_completed_date: str,
        *,
        market: str = "KR",
        index_lookback_days: int = _INDEX_LOOKBACK_DAYS,
        flow_lookback_days: int = _FLOW_LOOKBACK_DAYS,
        index_fetch: IndexFetch | None = None,
        flow_fetch: FlowFetch | None = None,
    ) -> None:
        """latest_completed_date = YYYYMMDD of the most recent COMPLETED session (look-ahead anchor)."""
        if not (isinstance(latest_completed_date, str) and len(latest_completed_date) == 8
                and latest_completed_date.isdigit()):
            raise ValueError(
                f"latest_completed_date must be YYYYMMDD, got {latest_completed_date!r}"
            )
        if market != "KR":
            raise ValueError(f"KrxBoardContextProvider: unsupported market {market!r} (supported: KR)")
        self._latest = latest_completed_date
        self._index_lookback = index_lookback_days
        self._flow_lookback = flow_lookback_days
        self._index_fetch: IndexFetch = index_fetch if index_fetch is not None else _default_index_fetch
        self._flow_fetch: FlowFetch = flow_fetch if flow_fetch is not None else _default_flow_fetch
        self._index_cache: dict[str, Sequence[DailyBar] | None] = {}
        self._flow_cache: dict[str, Sequence[InvestorFlowDay] | None] = {}

    def _start(self, lookback_days: int) -> str:
        return (datetime.strptime(self._latest, "%Y%m%d") - timedelta(days=lookback_days)).strftime(
            "%Y%m%d"
        )

    def get_index_bars(self, board: str) -> Sequence[DailyBar] | None:
        if board in self._index_cache:
            return self._index_cache[board]
        result = self._fetch_index(board)
        self._index_cache[board] = result
        return result

    def _fetch_index(self, board: str) -> Sequence[DailyBar] | None:
        ticker = _INDEX_TICKER.get(board)
        if ticker is None:
            log.warning("board_context: unknown board %r — index bars omitted", board)
            return None
        try:
            bars = self._index_fetch(self._start(self._index_lookback), self._latest, ticker)
        except Exception as exc:
            log.warning(
                "board_context: index fetch failed for %s(%s)@%s: %s — trend/vol sub-state omitted",
                board, ticker, self._latest, exc,
            )
            return None
        # Completed sessions only: drop any bar newer than the anchor (clock skew / forming bar).
        completed = tuple(b for b in bars if b.date <= self._latest)
        if not completed:
            log.warning(
                "board_context: no completed index bars for %s@%s — trend/vol sub-state omitted",
                board, self._latest,
            )
            return None
        # 검수 MINOR-1(2026-07-06): 마지막 봉이 anchor 미도달(KRX 당일분 미게시 등)이면 시리즈는
        # 사실상 전일 기준 — soft cohort 축이라 계속 쓰되 stale 을 침묵하지 않는다(가시화).
        # 봉 날짜의 provenance 동봉(구조 해소)은 flow/03 plan 귀속.
        if completed[-1].date != self._latest:
            log.warning(
                "board_context: %s index series is STALE (last bar %s < anchor %s) — "
                "trend/vol reflect the prior session", board, completed[-1].date, self._latest,
            )
        return completed

    def get_investor_flow(self, board: str) -> Sequence[InvestorFlowDay] | None:
        if board in self._flow_cache:
            return self._flow_cache[board]
        result = self._fetch_flow(board)
        self._flow_cache[board] = result
        return result

    def _fetch_flow(self, board: str) -> Sequence[InvestorFlowDay] | None:
        if board not in _INDEX_TICKER:  # same board whitelist as the index side
            log.warning("board_context: unknown board %r — investor flow omitted", board)
            return None
        try:
            days = self._flow_fetch(board, self._start(self._flow_lookback), self._latest)
        except Exception as exc:
            log.warning(
                "board_context: flow fetch failed for %s@%s: %s — kr_flow sub-state omitted",
                board, self._latest, exc,
            )
            return None
        completed = tuple(d for d in days if d.date <= self._latest)
        if not completed:
            log.warning(
                "board_context: no completed flow days for %s@%s — kr_flow sub-state omitted",
                board, self._latest,
            )
            return None
        return completed


__all__ = ["KrxBoardContextProvider"]
