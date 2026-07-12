"""US scan universe v1 — two-axis KIS union across NAS/NYS/AMS (U3).

Axes (both live-measured 2026-07-12, research §5-F):

  PRIMARY  거래대금순위(HHDFS76320010): top ~100 by dollar turnover per exchange —
           rank-ordered liquidity, exactly the funnel's deep-scan priority.
  FILTER   조건검색(HHDFS76410000): server-side price/mcap/turnover filters — but the
           server caps the answer at ~100 rows ordered PRICE-DESC, so this axis only
           SUPPLEMENTS (it carries market cap, which the ranking TR lacks) and can
           never be the liquidity source.

V2 heritage: the mcap penny cut ($300M) rides the 조건검색 axis server-side; for
ranking-axis rows without mcap the downstream ADV gate (us_gates) is the durable
illiquidity cut — same intent (manipulable-penny exclusion), measured axis. Union →
dedupe by symbol (keep the row with mcap when turnover ties — more information) →
turnover DESC (V2 lesson: an alphabetical/price cut is a silent size bias) → target cut.
Wide net by design (research §1); every truncation/empty axis is surfaced.
"""
from __future__ import annotations

import logging
from dataclasses import dataclass

from trade.shared.kis.client import KisReadOnlyClient

from us_trade.observe.providers.kis_us_quote_feed import US_EXCHANGE_CODES
from us_trade.observe.providers.kis_us_screener import (
    UsScreenFilters,
    UsScreenRow,
    fetch_us_screen,
    fetch_us_trade_pbmn,
    is_probable_fund,
)

logger = logging.getLogger(__name__)


@dataclass(frozen=True)
class UsUniverseParams:
    """Universe knobs. Defaults live in the runner (env-sourced) — this type only
    validates. All monetary values are USD."""

    min_price_usd: float
    min_market_cap_usd: float
    min_turnover_usd: float
    target_size: int
    # 개별주 셋업 시스템: 펀드/ETP 래퍼 제외가 기본(연구 §1 — SGOV 저변동 왕관 실측).
    # 판별은 ename 토큰 휴리스틱(kis_us_screener.is_probable_fund) — 잔여 커버리지 latent.
    exclude_funds: bool = True

    def __post_init__(self) -> None:
        if self.min_price_usd <= 0:
            raise ValueError(f"min_price_usd must be > 0, got {self.min_price_usd}")
        if self.min_market_cap_usd < 0 or self.min_turnover_usd < 0:
            raise ValueError("market-cap/turnover floors must be >= 0")
        if self.target_size <= 0:
            raise ValueError(f"target_size must be > 0, got {self.target_size}")


@dataclass(frozen=True)
class UsUniverse:
    """Built universe + funnel observability facts (no silent caps)."""

    rows: tuple[UsScreenRow, ...]          # turnover DESC, deduped, cut to target
    per_exchange_counts: dict              # "pbmn:EXCD"/"screen:EXCD" -> rows returned
    truncated_exchanges: tuple[str, ...]   # screen axes where crec < trec (server cut)
    empty_exchanges: tuple[str, ...]       # pbmn axes that answered nothing
    funds_excluded: int = 0                # pbmn rows dropped by the fund/ETP heuristic


def build_us_universe(
    client: KisReadOnlyClient,
    params: UsUniverseParams,
    *,
    exchanges: tuple[str, ...] = US_EXCHANGE_CODES,
) -> UsUniverse:
    """Two-axis union per exchange, deduped, turnover-desc cut.

    The pbmn (liquidity) axis is authoritative for "is the market answering at all" —
    an exchange with an empty pbmn page lands in ``empty_exchanges``. The 조건검색 axis
    is a supplement; its server truncation (price-desc top ~100) is expected and is
    reported via ``truncated_exchanges``. All-empty = honest empty universe.
    """
    filters = UsScreenFilters(
        min_price_usd=params.min_price_usd,
        min_market_cap_usd=params.min_market_cap_usd or None,
        min_turnover_usd=params.min_turnover_usd or None,
    )
    best: dict[str, UsScreenRow] = {}
    counts: dict[str, int] = {}
    truncated: list[str] = []
    empty: list[str] = []

    def _merge(row: UsScreenRow) -> None:
        held = best.get(row.symbol)
        if held is None or row.turnover_usd > held.turnover_usd:
            # keep the previously-seen mcap if the winning row lacks it (two axes,
            # one symbol — turnover authority + mcap information are combinable facts)
            if held is not None and row.market_cap_usd is None and held.market_cap_usd is not None:
                row = UsScreenRow(
                    symbol=row.symbol, excd=row.excd, last=row.last, rate=row.rate,
                    tvol=row.tvol, turnover_usd=row.turnover_usd,
                    market_cap_usd=held.market_cap_usd, rank=row.rank,
                )
            best[row.symbol] = row
        elif held is not None and held.market_cap_usd is None and row.market_cap_usd is not None:
            best[row.symbol] = UsScreenRow(
                symbol=held.symbol, excd=held.excd, last=held.last, rate=held.rate,
                tvol=held.tvol, turnover_usd=held.turnover_usd,
                market_cap_usd=row.market_cap_usd, rank=held.rank,
            )

    funds_excluded = 0
    fund_symbols: set[str] = set()
    for excd in exchanges:
        pbmn = fetch_us_trade_pbmn(client, excd, min_price_usd=params.min_price_usd)
        counts[f"pbmn:{excd}"] = len(pbmn.rows)
        if not pbmn.rows:
            empty.append(excd)
        for row in pbmn.rows:
            if row.turnover_usd < params.min_turnover_usd:
                continue
            if params.exclude_funds and is_probable_fund(row.ename):
                funds_excluded += 1
                fund_symbols.add(row.symbol)
                continue
            _merge(row)
        screen = fetch_us_screen(client, excd, filters)
        counts[f"screen:{excd}"] = len(screen.rows)
        if screen.truncated:
            truncated.append(excd)
        for row in screen.rows:
            # 조건검색 rows carry no ename — a fund identified on the pbmn axis must not
            # re-enter through here (funds absent from BOTH axes' overlap = latent §6).
            if row.symbol in fund_symbols:
                continue
            _merge(row)
    if funds_excluded:
        logger.info("us_universe fund/ETP heuristic excluded %d rows", funds_excluded)

    ordered = sorted(best.values(), key=lambda r: (-r.turnover_usd, r.symbol))
    cut = tuple(ordered[: params.target_size])
    if len(ordered) > params.target_size:
        logger.info(
            "us_universe cut %d -> %d (turnover-desc, target_size)",
            len(ordered), params.target_size,
        )
    return UsUniverse(
        rows=cut,
        per_exchange_counts=counts,
        truncated_exchanges=tuple(truncated),
        empty_exchanges=tuple(empty),
        funds_excluded=funds_excluded,
    )
