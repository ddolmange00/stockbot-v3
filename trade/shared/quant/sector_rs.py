"""Pure sector relative-strength (RS) signal (SCAN-9, V2 sector_macro F1).

Cross-sectional CONTEXT signal — not a per-stock chart pattern. Given each universe member's
sector, market cap, and N-day return, it computes every sector's cap-weighted N-day return,
subtracts the market's cap-weighted return to get the sector's relative strength (RS), ranks
the sectors, and flags the strongest as LEADING / weakest as LAGGING. A candidate is later
tagged by its OWN sector's RS (signal_enrichment) — "is my sector leading the tape?".

Grounded in sector-rotation momentum (Asness-Moskowitz-Pedersen 2013): leading sectors tend
to keep leading short-term. V3 discipline: SOFT tag only (family_scores empty in the adapter)
— zero ranking weight until the Track2 forward verdict measures whether sector-leadership
membership carries edge. No magic absolute thresholds: leadership is a relative RANK within
the day's cross-section (self-normalizing), with every cut in :class:`SectorRsParams`.

Pure: no I/O. Data sourcing lives in ``krx_sector.py`` — 분류축 = KIS 종목 마스터(로그인·pykrx 0),
수치축(세션 등락률·시총) = per-date 전시장 OHLCV 캐시다(DK-18 S9-a 복원 · 추가 API 콜 0). 라이브
호출부는 ``live_providers.build_sector_rs_provider``(스캔 enrich·섹터 스냅샷)와
``build_sector_rs_lookup_for_session``(observe/order boot 의 exit_forecast sector_bias)이며, US 축
(``us_sector_provider`` + ``us_scan``)도 같은 계산기를 재사용한다. 테스트와 백테는 계속 이 함수를
직접 부른다. 이 모듈은 grouping / cap-weighting / ranking 수학만 소유한다. Honest:
non-finite inputs are skipped, sectors below ``min_members`` are excluded, and when there are
too few qualifying sectors to rank, nothing is flagged LEADING/LAGGING (RS still reported).
"""
from __future__ import annotations

import math
from collections.abc import Sequence
from dataclasses import dataclass


@dataclass(frozen=True)
class SectorRsParams:
    min_members: int = 3              # sectors with fewer qualifying members are dropped (noise)
    min_sectors_for_rank: int = 3     # need at least this many sectors to flag leading/lagging
    leading_quantile: float = 0.33    # strongest ~third of sectors by RS = LEADING
    lagging_quantile: float = 0.33    # weakest ~third = LAGGING

    def __post_init__(self) -> None:
        for name in ("leading_quantile", "lagging_quantile"):
            q = getattr(self, name)
            if not (0.0 < q < 1.0):
                raise ValueError(f"{name} must be in (0, 1), got {q!r}")
        # compute also enforces leading/lagging exclusivity per-rank, but reject configs that
        # would routinely overlap (e.g. 0.6 + 0.6) at the param boundary too.
        if self.leading_quantile + self.lagging_quantile > 1.0:
            raise ValueError("leading_quantile + lagging_quantile must be <= 1.0")


@dataclass(frozen=True)
class SectorMemberReturn:
    """One universe member's sector membership + cap + N-day return (% , e.g. +3.2)."""

    symbol: str
    sector: str
    market_cap_krw: float
    return_pct: float


@dataclass(frozen=True)
class SectorRsSignal:
    sector: str
    cap_weighted_return_pct: float    # the sector's cap-weighted N-day return
    market_return_pct: float          # the whole cross-section's cap-weighted return
    rs_pct: float                     # sector return - market return (relative strength)
    rank: int                         # 1 = strongest RS among ranked sectors
    n_sectors: int                    # number of ranked sectors
    member_count: int
    is_leading: bool
    is_lagging: bool


def _finite(x: float) -> bool:
    return isinstance(x, (int, float)) and math.isfinite(x)


def _cap_weighted_return(members: Sequence[SectorMemberReturn]) -> tuple[float, float] | None:
    """(cap-weighted return %, total mcap) over finite, positive-cap members; None if empty."""
    total_w = 0.0
    acc = 0.0
    for m in members:
        if not _finite(m.market_cap_krw) or m.market_cap_krw <= 0 or not _finite(m.return_pct):
            continue
        total_w += m.market_cap_krw
        acc += m.market_cap_krw * m.return_pct
    if total_w <= 0:
        return None
    return (acc / total_w, total_w)


def compute_sector_rs_map(
    members: Sequence[SectorMemberReturn], params: SectorRsParams | None = None
) -> dict[str, SectorRsSignal]:
    """Cross-section of members → {sector: SectorRsSignal}.

    Market return = cap-weighted return over ALL usable members (the **full market** benchmark,
    INCLUDING members of sub-``min_members`` sectors that get no output signal). Each sector's
    RS = its cap-weighted return minus the market return. Sectors are ranked by RS (1 = strongest)
    and the top/bottom quantiles flagged LEADING/LAGGING (mutually exclusive). Empty / degenerate
    input → empty map.

    Note: because the benchmark is the full market but tiny sectors are dropped from the output,
    the cap-weighted RS of the OUTPUT sectors is not exactly zero-sum — intentional (RS is vs the
    whole market, not vs the ranked subset). The constant market subtraction does not affect rank.
    """
    p = params or SectorRsParams()

    market = _cap_weighted_return(members)
    if market is None:
        return {}
    market_return = market[0]

    # group by sector
    by_sector: dict[str, list[SectorMemberReturn]] = {}
    for m in members:
        by_sector.setdefault(m.sector, []).append(m)

    # cap-weighted return per qualifying sector (>= min_members usable members)
    sector_rows: list[tuple[str, float, int]] = []  # (sector, cap_weighted_return, member_count)
    for sector, mem in by_sector.items():
        usable = [
            x for x in mem
            if _finite(x.market_cap_krw) and x.market_cap_krw > 0 and _finite(x.return_pct)
        ]
        if len(usable) < p.min_members:
            continue
        agg = _cap_weighted_return(usable)
        if agg is None:
            continue
        sector_rows.append((sector, agg[0], len(usable)))

    if not sector_rows:
        return {}

    # rank by RS (= sector return - market return), descending (1 = strongest)
    ranked = sorted(sector_rows, key=lambda r: (r[1] - market_return), reverse=True)
    n = len(ranked)
    rankable = n >= p.min_sectors_for_rank
    lead_cut = max(1, round(n * p.leading_quantile)) if rankable else 0
    lag_cut = max(1, round(n * p.lagging_quantile)) if rankable else 0

    out: dict[str, SectorRsSignal] = {}
    for i, (sector, sret, count) in enumerate(ranked):
        rank = i + 1
        is_leading = rankable and rank <= lead_cut
        # mutual exclusivity is guaranteed by `and not is_leading` even under odd quantile
        # configs (a leading-ranked sector is never also lagging).
        is_lagging = rankable and rank > n - lag_cut and not is_leading
        out[sector] = SectorRsSignal(
            sector=sector,
            cap_weighted_return_pct=sret,
            market_return_pct=market_return,
            rs_pct=sret - market_return,
            rank=rank,
            n_sectors=n,
            member_count=count,
            is_leading=is_leading,
            is_lagging=is_lagging,
        )
    return out


class SectorRsLookup:
    """Symbol → its sector's RS signal. Built ONCE per scan from the cross-section (pure, no I/O)
    — implements the ``SectorRsProvider`` seam. Unknown symbol / unranked sector → None."""

    def __init__(
        self, members: Sequence[SectorMemberReturn], params: SectorRsParams | None = None
    ) -> None:
        self._by_symbol = {m.symbol: m.sector for m in members}
        self._map = compute_sector_rs_map(members, params)

    def get_sector_rs(self, symbol: str) -> SectorRsSignal | None:
        sector = self._by_symbol.get(symbol)
        if sector is None:
            return None
        return self._map.get(sector)

    def sector_signals(self) -> list[SectorRsSignal]:
        """The full per-sector RS table this scan computed, RS-rank ascending (1 = strongest).

        Read-only accessor for the surface export: the table was always built (``_map``) and
        then discarded with the provider — persisting it lets the dashboard SHOW what the
        scanner already measured, without the surface recomputing anything.
        """
        return sorted(self._map.values(), key=lambda s: s.rank)


def normalize_sector_strength(signal: SectorRsSignal | None) -> float | None:
    """SectorRsSignal → 섹터 강도 정규화값 ∈ [-1, 1](슬라이스 A·상황인지 컨텍스트).

    rank 기반 선형 정규화: rank 1(최강) → +1 · rank n(최약) → -1 · 중앙 0. exit_forecast 의
    sector_bias 입력(강섹터 +·약섹터 -). rank 기반(rs_pct 절대값 아님)이라 시장중립·스케일
    무관·결정론. n_sectors < min_sectors_for_rank(3·SectorRsParams SSOT) 또는 None/비유한
    → None(무기여·graceful) — is_leading/is_lagging 의 rankable 자격과 동일 하한(safety-audit
    finding A: n=2 에서 "비-leading" 섹터가 풀 ±1 강도를 받는 자격-강도 불일치 봉합·demote-only).

    ``strength = 1 - 2*(rank-1)/(n-1)`` — rank ∈ [1, n] 을 [+1, -1] 로 선형 매핑.
    """
    if signal is None:
        return None
    n = signal.n_sectors
    r = signal.rank
    if (not isinstance(n, int) or not isinstance(r, int)
            or n < SectorRsParams().min_sectors_for_rank or r < 1 or r > n):
        return None
    return 1.0 - 2.0 * (r - 1) / (n - 1)
