"""KrxRsRatingProvider — live data source for the IBD RS Rating signal (T4/AB-0002).

Wires the PURE cross-sectional momentum math in :mod:`trade.strategy.signals.factors.rs_rating`
(``compute_rs_ratings``) to a live KRX data source. The math module is dangling without this
adapter; this builds the per-symbol completed-close map ONCE per scan and exposes a
``get_rs_rating(symbol)`` lookup (the ``RsRatingProvider`` seam in ``signal_enrichment``).

Data-sourcing decisions (deliberate, mirror ``build_sector_rs_provider``):

- **adjusted prices** via ``krx_ohlcv.fetch_ohlcv_history`` (since DK-18 S8-b the default source is
  the local bar archive's adjusted ``bars`` 1d — no KRX login, no pykrx). by_ticker snapshots are
  UNADJUSTED — a 액면분할 (split) makes a 252-day momentum ratio catastrophically wrong. In live
  scans ``build_rs_rating_provider`` injected the per-date ledger's ``history_fetch`` instead (retired
  2026-10-04; the lake reader with the same seam is ``kr_lake_daily.KrLakeDailyBars``), so this
  default only fires when no history is injected.
- **bounded universe**: only the top-N most-liquid names by turnover (default 500) are fetched
  and ranked. RS is a CROSS-SECTION among the liquid pool the scanner actually trades — that's
  the correct benchmark, and it caps the per-symbol fetch count. Universe source =
  ``krx_universe.fetch_universe`` (KOSPI+KOSDAQ merged for market="KR", like build_sector_rs).
- **look-ahead gate**: everything is anchored to ``latest_completed_date`` (a COMPLETED session,
  NOT today). History is fetched with ``end=latest_completed`` and additionally each bar is
  defensively filtered to ``DailyBar.date <= latest_completed`` before extracting closes, so a
  forming/today bar can never leak into the 252-day window (look-ahead).
- **fail-soft per symbol**: a failed/empty history fetch for one symbol is skipped (honest, the
  symbol just gets no RS rating) — it never crashes the build. A total universe-fetch failure
  yields an empty map (every ``get_rs_rating`` returns None, honest).
- **lazy build-once**: the cross-section is computed on the FIRST lookup and cached for the
  provider's lifetime (one scan run). Self-sourcing like ``build_sector_rs_provider`` — the
  provider fetches its own data; it is NOT handed the scan's filtered set.

Role boundary: this module only produces the rating map. The funnel vote
(``signal_enrichment.rs_rating_vote``) sets ``family_scores={}`` so RS has ZERO ranking /
activation weight (weighting to be wired prior-first).

Pure-ish: depends only on engine/shared/ + scanner siblings (krx_ohlcv/krx_universe/rs_rating) and the
injected fetch callables. No network at import; all fetches accept injected functions so unit
tests run with no I/O. The default history fetcher needs no session (local archive); the universe
fetch has no default at all and must be injected by the caller.
"""
from __future__ import annotations

import math
from collections.abc import Callable
from datetime import datetime, timedelta

from stockbot.markets.kr.sources.krx_ohlcv import fetch_ohlcv_history, fetch_symbols_concurrent
from stockbot.markets.kr.sources.krx_universe import (
    UniverseRow,
    filter_universe_rows,
)
from stockbot.shared.contracts.daily_bar import DailyBar
from stockbot.shared.contracts.instrument_evidence import EvidenceHealth, SourceEvidence
from stockbot.shared.utils.logging import get_logger
from stockbot.strategies.signals.factors.rs_rating import (
    RsRatingParams,
    RsRatingSignal,
    compute_rs_ratings,
)

log = get_logger(__name__)


def _anchor_as_of(latest_yyyymmdd: str) -> str:
    """완료 세션 날짜(YYYYMMDD) → KST 자정 ISO 타임스탬프(SourceEvidence 계약 충족용)."""
    return (
        f"{latest_yyyymmdd[:4]}-{latest_yyyymmdd[4:6]}-{latest_yyyymmdd[6:8]}T00:00:00+09:00"
    )

# candidate-schema market → 하위시장 (krx_bar_provider._MARKET_MAP와 동형: KR = 전체 국장).
_MARKET_MAP: dict[str, tuple[str, ...]] = {
    "KR": ("KOSPI", "KOSDAQ"),
}

# Universe fetch callable: (date_yyyymmdd, submarket) -> list[UniverseRow].
UniverseFetch = Callable[[str, str], list[UniverseRow]]
# History fetch callable: (start_yyyymmdd, end_yyyymmdd, ticker) -> tuple[DailyBar, ...].
HistoryFetch = Callable[[str, str, str], tuple[DailyBar, ...]]


def _submarkets(market: str) -> tuple[str, ...]:
    subs = _MARKET_MAP.get(market)
    if subs is None:
        raise ValueError(
            f"KrxRsRatingProvider: unsupported market {market!r} (supported: {sorted(_MARKET_MAP)})"
        )
    return subs


class KrxRsRatingProvider:
    """Symbol → its IBD RS Rating (1-99) among the top-N most-liquid KR names.

    Implements the ``RsRatingProvider`` seam (``get_rs_rating``). Builds the cross-section ONCE
    on first lookup (lazy) from adjusted daily closes ≤ ``latest_completed_date``, then caches it
    for the scan's lifetime. Unknown symbol / insufficient history / sub-min-symbols pool → None.
    """

    def __init__(
        self,
        latest_completed_date: str,
        *,
        top_n: int = 500,
        history_calendar_days: int = 400,
        params: RsRatingParams | None = None,
        market: str = "KR",
        universe_fetch: UniverseFetch | None = None,
        history_fetch: HistoryFetch | None = None,
        build_budget_s: float = 180.0,
        max_workers: int = 8,
    ) -> None:
        """latest_completed_date = YYYYMMDD of the most recent COMPLETED session (look-ahead anchor).

        top_n caps the liquid pool (turnover desc). history_calendar_days back from the anchor
        must cover ≥ q4_lb (252) trading days — 400 calendar days ≈ 275 trading days, safe margin.
        market="KR" merges KOSPI+KOSDAQ submarkets (the cross-section the scanner trades).
        universe_fetch/history_fetch are injectable for network-free tests. ``history_fetch`` 의
        기본값은 ``krx_ohlcv.fetch_ohlcv_history``(로컬 아카이브 수정주가·KRX 로그인 0)이고,
        ``universe_fetch`` 는 **기본값이 없다** — 주입되지 않으면 빈 맵이다(아래 `_select_top_n_liquid`).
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
        self._params = params or RsRatingParams()
        self._submarkets = _submarkets(market)
        # DK-18 S8-a(2026-09-03): **self-sourcing 제거**. 구 기본값은 ``krx_universe.fetch_universe``
        # (pykrx KRX MDC)라 provider 가 스캐너와 별개로 유니버스를 *두 번째로* 조달했고, 그 fetch 가
        # 조용히 실패하면(실측 2026-09-02T21:50Z 프리마켓: 컬럼 부재 ValueError) RS 맵이 통째로 비면서
        # log.warning 만 남았다 — 후보 파일에는 흔적이 0 이었다. 이제 조립 경계가 유니버스 콜러블을
        # 주입하고(스캔당 submarket 1회 · RS/factor 가 같은 인스턴스를 공유), 미주입은 fabricated
        # pool 대신 RS_UNIVERSE_NOT_INJECTED health 로 남는다.
        self._universe_fetch: UniverseFetch | None = universe_fetch
        self._history_fetch: HistoryFetch = (
            history_fetch if history_fetch is not None else fetch_ohlcv_history
        )
        self._start = (
            datetime.strptime(latest_completed_date, "%Y%m%d")
            - timedelta(days=history_calendar_days)
        ).strftime("%Y%m%d")
        self._map: dict[str, RsRatingSignal] | None = None  # lazy, cached for provider lifetime
        # 유니버스 결손 사유(조용한 빈 맵 금지 — source_evidence 로 후보 파일까지 전파).
        self._universe_error: str | None = None
        self._universe_size = 0

    # ---- health / evidence ------------------------------------------------- #

    def source_evidence(self) -> SourceEvidence:
        """이 스캔에서 RS 축이 실제로 살아 있었는지 — 후보 파일 evidence 로 나간다.

        구 거동은 유니버스 fetch 실패 → 빈 맵 → 전 종목 None 이었고 **파일에 아무 흔적이 없었다**
        (실사고: 11일 중 9일 RS_LEADER/RS_LAGGARD 동시 0 → RS 를 필수 게이트로 쓰는 검색식 5종이
        전멸했는데 원인이 후보 파일에서 안 보였다). 이제 사유가 파일에 남는다.
        """
        rated = len(self._map) if self._map is not None else 0
        if self._universe_error is not None:
            health = EvidenceHealth.BROKEN
        elif self._map is None or rated == 0:
            health = EvidenceHealth.EMPTY
        else:
            health = EvidenceHealth.LIVE
        return SourceEvidence(
            source="rs_rating",
            revision=f"universe:{self._universe_size}:top{self._top_n}@{self._latest}",
            # 계약상 as_of 는 타임스탬프여야 하는데 이 축이 아는 사실은 **완료 세션 날짜**
            # 뿐이다 — 없는 시각을 지어내지 않고 그 날짜의 KST 자정으로 정규화한다
            # (정확한 anchor 는 revision 의 @YYYYMMDD 가 그대로 들고 있다).
            as_of=_anchor_as_of(self._latest),
            health=health,
            coverage=(rated / self._universe_size) if self._universe_size else 0.0,
            blank_reason=(
                None if health is EvidenceHealth.LIVE
                else (self._universe_error or "RS cross-section empty (no rated symbols)")
            ),
            error_code=self._universe_error,
        )

    # ---- public seam ------------------------------------------------------- #

    def get_rs_rating(self, symbol: str) -> RsRatingSignal | None:
        """RS Rating for ``symbol`` (1-99), or None if not in the liquid pool / no rating.

        Triggers the lazy one-time build on first call; subsequent calls hit the cache.
        """
        if self._map is None:
            self._map = self._build_map()
        return self._map.get(symbol)

    # ---- lazy build -------------------------------------------------------- #

    def _build_map(self) -> dict[str, RsRatingSignal]:
        """top-N liquid universe → per-symbol adjusted completed closes → compute_rs_ratings.

        Universe fetch failure (any submarket) → empty map (all None, honest). Per-symbol history
        failure/empty/insufficient → that symbol skipped (honest). Never raises out of the build.
        """
        symbols = self._select_top_n_liquid()
        if not symbols:
            return {}

        # per-symbol 수정주가 fetch(naver 경유 = 호출당 세션 = 스레드 안전)를 I/O 병렬로 수행 →
        # 순차(500종목 x ~1s = 약 10분)를 크게 단축. wall-clock 예산으로 상한(느린/flaky KRX에도 스캔이
        # candidate_writer까지 도달). 개별 hang은 scan_runner의 requests timeout이 끊는다.
        symbol_to_closes, budget_hit, fetched = fetch_symbols_concurrent(
            symbols, self._completed_closes,
            max_workers=self._max_workers, budget_s=self._build_budget_s,
        )
        if budget_hit:
            # 부분 cross-section(유동성 prefix만)은 의도한 top-N 벤치마크와 다른 편향된 RS를 만든다.
            # RS 태그는 Track2/tag_verdict의 forward 측정 신호이므로, "full top-N RS"와 "partial RS"가
            # 섞이면 측정이 오염된다(Codex 검수). budget hit = 이 스캔은 RS omit(빈 맵, honest) — 후보는
            # 정상 생성(RS는 family={} soft 태그라 랭킹 무영향)되고, 다음 정상 스캔에 다시 측정된다.
            log.warning(
                "rs_rating_build_budget_exceeded",
                extra={
                    "budget_s": self._build_budget_s,
                    "fetched": fetched,
                    "total": len(symbols),
                    "skipped": len(symbols) - fetched,
                    "result": "empty_map",
                },
            )
            return {}

        out = compute_rs_ratings(symbol_to_closes, self._params)
        log.info(
            "rs_rating_map_built",
            extra={
                "latest_completed": self._latest,
                "universe_top_n": len(symbols),
                "fetched": fetched,
                "budget_hit": budget_hit,
                "with_history": len(symbol_to_closes),
                "rated": len(out),
            },
        )
        return out

    def _select_top_n_liquid(self) -> list[str]:
        """Fetch universe (KOSPI+KOSDAQ for KR), apply the tradeable-universe filter, sort by
        turnover_krw desc, take top_n tickers.

        Honesty (mirrors build_sector_rs_provider's full-benchmark requirement): RS is a
        cross-section, so a PARTIAL benchmark contaminates the ranking AND the Track2 cohort
        invisibly. A fetch raising OR a submarket returning ZERO rows → [] (empty map, all None) —
        never proceed with KOSPI-only when KOSDAQ silently came back empty.

        The pool is the SCANNER-TRADEABLE liquid set: rows are passed through
        ``filter_universe_rows`` (the single-source KR predicate: market-cap/turnover) before
        ranking, so penny / sub-cap / illiquid names cannot enter the RS benchmark and displace the
        real cross-section the scanner actually trades.
        """
        if self._universe_fetch is None:
            self._universe_error = "RS_UNIVERSE_NOT_INJECTED"
            log.warning(
                "rs_rating: universe_fetch not injected — RS map empty "
                "(self-sourcing removed, DK-18 S8-a)"
            )
            return []
        per_sub: list[list[UniverseRow]] = []
        for sub in self._submarkets:
            try:
                rows = self._universe_fetch(self._latest, sub)
            except Exception as exc:  # source / parse — honest empty (no fabricated pool)
                self._universe_error = "RS_UNIVERSE_UNAVAILABLE"
                log.warning(
                    "rs_rating: universe fetch failed for %s@%s: %s — RS map empty (all None)",
                    sub, self._latest, exc,
                )
                return []
            if not rows:
                # A submarket returning zero rows without raising would silently shrink the
                # cross-section benchmark (KOSPI+KOSDAQ → KOSPI-only) — refuse (data-honest).
                self._universe_error = "RS_UNIVERSE_PARTIAL"
                log.warning(
                    "rs_rating: empty universe for %s@%s — RS map empty (partial benchmark would "
                    "contaminate the cross-section)", sub, self._latest,
                )
                return []
            per_sub.append(rows)

        merged: list[UniverseRow] = [r for rows in per_sub for r in rows]
        eligible = filter_universe_rows(merged)  # scanner-tradeable predicate (single source)
        self._universe_size = len(eligible)
        if not eligible:
            self._universe_error = "RS_UNIVERSE_NO_ELIGIBLE_ROWS"
            log.warning(
                "rs_rating: no tradeable-universe rows for %s — RS map empty", self._latest
            )
            return []

        # Sort by turnover desc with a deterministic ticker tie-break; non-finite turnover (NaN or
        # inf parse artifacts) sinks to the bottom so it can never rank into the top-N spuriously.
        def _key(r: UniverseRow) -> tuple[float, str]:
            t = r.turnover_krw
            primary = -t if isinstance(t, (int, float)) and math.isfinite(t) else math.inf
            return (primary, r.ticker)  # primary asc (= turnover desc); ticker tie-break asc

        eligible.sort(key=_key)
        return [r.ticker for r in eligible[: self._top_n]]

    def _completed_closes(self, symbol: str) -> list[float] | None:
        """Adjusted completed daily closes (oldest-first) for ``symbol``, ≤ latest_completed.

        Per-symbol fail-soft: a fetch raising / empty history → None (symbol skipped, honest).
        Defensively filters ``DailyBar.date <= latest_completed`` so a today/forming bar cannot
        leak into the 252-day window (look-ahead gate, belt-and-suspenders to end=latest).
        compute_weighted_return enforces the ≥252-bar requirement, so short series → no rating.
        """
        try:
            bars = self._history_fetch(self._start, self._latest, symbol)
        except Exception as exc:  # one symbol's failure must not crash the build
            log.warning("rs_rating_history_failed", extra={"symbol": symbol, "error": str(exc)})
            return None
        if not bars:
            return None
        # parse_ohlcv_history_frame already sorts oldest-first; re-filter to completed sessions.
        closes = [b.close for b in bars if b.date <= self._latest]
        return closes or None


__all__ = ["KrxRsRatingProvider"]
