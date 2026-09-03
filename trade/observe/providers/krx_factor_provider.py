"""KrxFactorMomentumProvider — live data source for residual + dynamic momentum (V2 port).

Wires the PURE cross-sectional factor math in :mod:`trade.strategy.signals.factors.factor_momentum`
(``compute_residual_momentum_map`` / ``compute_dynamic_momentum_map``) to a live KRX data source.
The math modules are dangling without this adapter; this builds the per-symbol completed-close map
+ the market (KOSPI) index close series ONCE per scan, computes BOTH factor maps, and exposes
``get_residual_momentum(symbol)`` / ``get_dynamic_momentum(symbol)`` lookups (the
ResidualMomentumProvider / DynamicMomentumProvider seams in ``signal_enrichment``).

Mirrors ``KrxRsRatingProvider`` EXACTLY (same data-sourcing decisions):

- **adjusted prices** via ``krx_ohlcv.fetch_ohlcv_history`` (since DK-18 S8-b the default source is
  the local bar archive's adjusted ``bars`` 1d — no KRX login, no pykrx) — a split makes a 252-day
  momentum/beta catastrophically wrong if unadjusted. In live scans ``build_factor_momentum_provider``
  injects ``MarketOhlcvCache.history_fetch`` instead, so this default only fires when that cache is
  disabled.
- **bounded universe**: top-N most-liquid names by turnover (default 500). The factor is a
  CROSS-SECTION among the liquid pool the scanner actually trades — the correct benchmark, and it
  caps the per-symbol fetch count. Same ``fetch_universe`` + ``filter_universe_rows`` path as RS.
- **market-index series for the beta hedge**: the residual-momentum OLS regresses each stock's
  daily returns on the MARKET's daily returns. The market series = the KOSPI index (ticker 1001)
  daily closes read from the local bar archive's ``index_bars`` (DK-18 S8-b — 구 pykrx
  ``get_index_ohlcv_by_date`` 는 KRX 로그인 전제라 로그인 제거 후 조용히 죽는 경로였다). A fresher
  source (``krx_index_history``: KIS 1차·KRX Open API 폴백·디스크 캐시) can be injected through the
  ``index_fetch`` seam. Dynamic momentum is market-independent (per-stock vol scaling) and needs
  no index.
- **look-ahead gate**: everything is anchored to ``latest_completed_date`` (a COMPLETED session,
  NOT today). History is fetched with ``end=latest_completed`` and each bar is additionally filtered
  to ``DailyBar.date <= latest_completed`` before extracting closes, so a forming/today bar can never
  leak into the trailing windows. The skip-month and vol windows are themselves trailing.
- **fail-soft per symbol**: a failed/empty history fetch for one symbol is skipped (honest); a total
  universe-fetch failure OR a failed index fetch yields empty maps (every lookup None, honest).
- **lazy build-once**: both cross-sections are computed on the FIRST lookup and cached for the
  provider's lifetime (one scan run). Self-sourcing like ``build_sector_rs_provider``.

Role boundary: this module only produces the factor maps. The funnel votes set
``family_scores={}`` so the factors have ZERO ranking / activation weight (wired prior-first later).

Pure-ish: depends only on engine/shared/ + scanner siblings + injected fetch callables. No network at
import; all fetches accept injected functions so unit tests run with no I/O. No default fetcher
needs a KRX session any more (history·index = local archive); the universe fetch has no default and
must be injected by the caller.
"""
from __future__ import annotations

import math
import threading
from collections.abc import Callable
from datetime import datetime, timedelta

from trade.observe.providers.krx_ohlcv import (
    fetch_ohlcv_history,
    fetch_symbols_concurrent,
)
from trade.observe.providers.krx_universe import (
    UniverseRow,
    filter_universe_rows,
)
from trade.shared.contracts.daily_bar import DailyBar
from trade.shared.contracts.instrument_evidence import EvidenceHealth, SourceEvidence
from trade.shared.utils.logging import get_logger
from trade.strategy.signals.factors.factor_momentum import (
    DynamicMomentumParams,
    DynamicMomentumSignal,
    ResidualMomentumParams,
    ResidualMomentumSignal,
    compute_dynamic_momentum_map,
    compute_residual_momentum_map,
)

log = get_logger(__name__)


def _anchor_as_of(latest_yyyymmdd: str) -> str:
    """완료 세션 날짜(YYYYMMDD) → KST 자정 ISO 타임스탬프(SourceEvidence 계약 충족용)."""
    return (
        f"{latest_yyyymmdd[:4]}-{latest_yyyymmdd[4:6]}-{latest_yyyymmdd[6:8]}T00:00:00+09:00"
    )

# candidate-schema market → 하위시장 (KrxRsRatingProvider와 동형).
_MARKET_MAP: dict[str, tuple[str, ...]] = {
    "KR": ("KOSPI", "KOSDAQ"),
}

# KOSPI 지수 = 시장 벤치마크(beta hedge). krx_bar_provider._KOSPI_INDEX와 동일 티커.
_KOSPI_INDEX = "1001"

# 지수 아카이브 핸들(프로세스 공용·읽기 전용). 스캔마다 새 provider 가 만들어져도 커넥션은 1벌.
# lock 으로 감싼다: RS/factor build 는 스레드 병렬이라 무락 lazy-init 은 두 핸들을 만들고 하나를
# 유실시킨다(누수). 핸들 자체는 스레드별 sqlite 커넥션을 그 클래스가 소유한다.
_ARCHIVE_INDEX_SOURCE = None
_ARCHIVE_INDEX_LOCK = threading.Lock()

# 지수 spine 이 anchor 보다 몇 세션까지 뒤처져도 되나(prior 1 = 전일 EOD 배치 지연 1세션 허용).
# 이 값을 넘으면 residual 축은 그 구간을 못 본 채 계산된 것이라 evidence 를 STALE 로 강등한다.
_SPINE_MAX_LAG_SESSIONS = 1

# Universe fetch callable: (date_yyyymmdd, submarket) -> list[UniverseRow].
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
    """KOSPI 지수 일봉 history → tuple[DailyBar] (chronological) — 로컬 봉 아카이브 ``index_bars``.

    **DK-18 S8-b 교체**: 구 구현은 pykrx ``get_index_ohlcv_by_date`` 였고 KRX MDC 로그인 세션을
    전제했다. 그 로그인이 사라진 뒤에는 이 fetch 가 매번 실패해 residual momentum 이 **조용히**
    전 종목 None 이 됐을 것이다(``_index_closes_by_date`` 가 예외를 fail-soft 로 삼킨다) — 그래서
    소스를 네트워크 0 인 아카이브로 옮긴다(U001 12,386봉·1980~ 실측, 620일 창을 충분히 덮는다).

    한계(정직): 아카이브는 EOD 배치라 **당일·전일 최신 봉이 없을 수 있다**. 그 경우 date spine 이
    그만큼 짧아질 뿐 정렬은 유지되지만, residual 은 **그 최근 구간을 못 본 채** 계산된 값이다 —
    그래서 provider 가 spine 끝과 지연 세션 수를 evidence(``revision``)에 각인하고 지연이
    ``spine_max_lag_sessions``(기본 1)를 넘으면 STALE 로 강등한다(S8-e). 더 최신이 필요하면
    ``krx_index_history``(KIS 1차·KRX Open API 폴백·디스크 캐시)의 bar_source 를
    ``KrxFactorMomentumProvider(index_fetch=...)`` 로 주입한다 — 그 seam 은 이미 열려 있다.
    """
    from trade.observe.providers.archive_daily_source import ArchiveDailySource

    global _ARCHIVE_INDEX_SOURCE
    with _ARCHIVE_INDEX_LOCK:
        if _ARCHIVE_INDEX_SOURCE is None:
            _ARCHIVE_INDEX_SOURCE = ArchiveDailySource()
        source = _ARCHIVE_INDEX_SOURCE
    return source.index_history(start, end, index_ticker)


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
        spine_max_lag_sessions: int = _SPINE_MAX_LAG_SESSIONS,
    ) -> None:
        """latest_completed_date = YYYYMMDD of the most recent COMPLETED session (look-ahead anchor).

        top_n caps the liquid pool (turnover desc). RESIDUAL momentum needs
        lookback(252)+skip(21)+beta_window(126)+2 ≈ 401 trading days of returns; at ~245 KR
        trading days/year that is ~600 calendar days, so history_calendar_days defaults to 620
        (Codex MAJOR: the old 500 ≈ 343 trading days STARVED the residual map — it would compute
        empty live while dynamic momentum, which needs far fewer bars, still worked). market="KR"
        merges KOSPI+KOSDAQ. All fetches injectable for network-free tests: history·index 기본값은
        로컬 아카이브(KRX 로그인 0)이고 ``universe_fetch`` 는 **기본값 없음**(미주입 = 빈 맵).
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
        if spine_max_lag_sessions < 0:
            raise ValueError("spine_max_lag_sessions must be >= 0")
        self._spine_max_lag_sessions = spine_max_lag_sessions
        self._latest = latest_completed_date
        self._top_n = top_n
        self._history_days = history_calendar_days
        self._build_budget_s = build_budget_s
        self._max_workers = max_workers
        self._residual_params = residual_params or ResidualMomentumParams()
        self._dynamic_params = dynamic_params or DynamicMomentumParams()
        self._submarkets = _submarkets(market)
        self._index_ticker = index_ticker
        # DK-18 S8-a: self-sourcing 제거(RS provider 동형 — 같은 실사고 클래스). 유니버스는 조립
        # 경계가 주입하고 RS 와 **같은 인스턴스를 공유**한다(스캔당 submarket 1회 fetch).
        self._universe_fetch: UniverseFetch | None = universe_fetch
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
        # 유니버스 결손 사유(조용한 빈 맵 금지 — source_evidence 로 후보 파일까지 전파).
        self._universe_error: str | None = None
        self._universe_size = 0
        # 지수 spine 신선도(build 후에만 값이 있다). ``None`` = 아직/끝내 spine 을 못 얻음.
        self._spine_end: str | None = None
        self._spine_lag_sessions: int | None = None

    # ---- health / evidence ------------------------------------------------- #

    def source_evidence(self) -> SourceEvidence:
        """이 스캔에서 잔차/동적 모멘텀 축이 실제로 살아 있었는지(RS provider 동형).

        **두 축을 분리해 센다**(S8-e·quant S2): 구 구현은 ``rated`` 를 residual 로만 세서, 지수
        spine 이 없어 residual 만 죽은 스캔이 dynamic 이 멀쩡한데도 EMPTY 로 보고됐다.

        **spine 신선도**: residual 은 종목 수익률을 KOSPI 지수 수익률에 회귀하므로 지수 시계열
        (아카이브 ``index_bars``·EOD 배치)이 anchor 보다 뒤처지면 그만큼 **최근 구간이 통째로
        빠진 채** 베타·잔차가 계산된다. 실측(2026-09-03): spine 끝 9/1 vs anchor 9/2 인데 evidence
        의 as_of 는 anchor 라 그 사실이 어디에도 없었다. 이제 spine 끝을 ``revision`` 에 각인하고
        지연이 ``spine_max_lag_sessions`` 를 넘으면 STALE 로 강등한다(계약에 DEGRADED 등급이 없어
        의미가 같은 STALE 을 쓰고 사유는 ``error_code`` 로 구분한다).
        """
        residual_rated = len(self._residual_map) if self._residual_map else 0
        dynamic_rated = len(self._dynamic_map) if self._dynamic_map else 0
        rated = max(residual_rated, dynamic_rated)
        spine_stale = (
            self._spine_lag_sessions is not None
            and self._spine_lag_sessions > self._spine_max_lag_sessions
        )
        error_code = self._universe_error
        if self._universe_error is not None:
            health = EvidenceHealth.BROKEN
        elif not self._built or rated == 0:
            health = EvidenceHealth.EMPTY
        elif spine_stale:
            health = EvidenceHealth.STALE
            error_code = "FACTOR_INDEX_SPINE_STALE"
        else:
            health = EvidenceHealth.LIVE
        reasons: list[str] = []
        if self._universe_error is not None:
            reasons.append(self._universe_error)
        elif rated == 0:
            reasons.append("factor cross-section empty (no rated symbols)")
        if spine_stale:
            reasons.append(
                f"index spine ends {self._spine_end} — {self._spine_lag_sessions} session(s) "
                f"behind anchor {self._latest} (residual momentum misses that window)"
            )
        elif self._built and residual_rated == 0 and dynamic_rated > 0:
            reasons.append("residual axis empty (index spine unavailable); dynamic axis live")
        return SourceEvidence(
            source="factor_momentum",
            revision=(
                f"universe:{self._universe_size}:top{self._top_n}@{self._latest}"
                f":residual{residual_rated}:dynamic{dynamic_rated}"
                f":spine{self._spine_end or 'none'}"
            ),
            # 계약상 as_of 는 타임스탬프여야 하는데 이 축이 아는 사실은 **완료 세션 날짜**
            # 뿐이다 — 없는 시각을 지어내지 않고 그 날짜의 KST 자정으로 정규화한다
            # (정확한 anchor 는 revision 의 @YYYYMMDD 가 그대로 들고 있다).
            as_of=_anchor_as_of(self._latest),
            health=health,
            coverage=(rated / self._universe_size) if self._universe_size else 0.0,
            blank_reason="; ".join(reasons) or None,
            error_code=error_code,
        )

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
        # family={} soft 태그라 무영향). 개별 hang은 scan_runner requests timeout이 끊는다.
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
            self._record_spine_lag(index_dated, symbol_to_dated)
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
                "index_spine_end": self._spine_end,
                "index_spine_lag_sessions": self._spine_lag_sessions,
            },
        )

    def _record_spine_lag(
        self, index_dated: dict[str, float], symbol_to_dated: dict[str, dict[str, float]]
    ) -> None:
        """지수 spine 끝과 그 뒤로 **패널이 실제로 가진 세션 수**(= 지연)를 기록한다.

        캘린더를 새로 부르지 않는다: 종목 패널에 있는 날짜가 곧 그 창의 실거래 세션이므로,
        spine 끝 이후·anchor 이하의 패널 날짜 수가 그대로 "residual 이 놓친 세션 수"다.
        """
        self._spine_end = max(index_dated)
        panel_dates = {
            date
            for dated in symbol_to_dated.values()
            for date in dated
            if self._spine_end < date <= self._latest
        }
        self._spine_lag_sessions = len(panel_dates)
        if self._spine_lag_sessions > self._spine_max_lag_sessions:
            log.warning(
                "factor_index_spine_stale",
                extra={
                    "spine_end": self._spine_end,
                    "anchor": self._latest,
                    "lag_sessions": self._spine_lag_sessions,
                    "max_lag_sessions": self._spine_max_lag_sessions,
                    "detail": (
                        "residual momentum was computed without the most recent session(s) — "
                        "the index source (local archive index_bars) is behind the price panel"
                    ),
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
        if self._universe_fetch is None:
            self._universe_error = "FACTOR_UNIVERSE_NOT_INJECTED"
            log.warning(
                "factor_momentum: universe_fetch not injected — maps empty "
                "(self-sourcing removed, DK-18 S8-a)"
            )
            return []
        per_sub: list[list[UniverseRow]] = []
        for sub in self._submarkets:
            try:
                rows = self._universe_fetch(self._latest, sub)
            except Exception as exc:  # source / parse — honest empty
                self._universe_error = "FACTOR_UNIVERSE_UNAVAILABLE"
                log.warning(
                    "factor_momentum: universe fetch failed for %s@%s: %s — maps empty (all None)",
                    sub, self._latest, exc,
                )
                return []
            if not rows:
                self._universe_error = "FACTOR_UNIVERSE_PARTIAL"
                log.warning(
                    "factor_momentum: empty universe for %s@%s — maps empty (partial benchmark "
                    "would contaminate the cross-section)", sub, self._latest,
                )
                return []
            per_sub.append(rows)

        merged: list[UniverseRow] = [r for rows in per_sub for r in rows]
        eligible = filter_universe_rows(merged)
        self._universe_size = len(eligible)
        if not eligible:
            self._universe_error = "FACTOR_UNIVERSE_NO_ELIGIBLE_ROWS"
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
