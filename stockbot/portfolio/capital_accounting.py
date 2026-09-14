"""capital_accounting — 포트폴리오 gross 노출 SSOT (flow/07, order_loop에서 추출).

skeleton CX-3: Allocator 선결 = Risk·Allocator·report 가 공유하는 gross 계산기를 한 곳으로(드리프트 차단).
order_loop._compute_gross_exposure + GrossExposure 를 verbatim 이동(로직 0 변경·byte-identity). RG-M2
하드닝 이력(Codex /codex-safety)이 본문 주석에 박혀 있다 — 그대로 보존. order_loop 은 이 모듈을 import.

의존: Holding(trade.shared.kis.order_records) + OpenBuyIntent(trade.manage.position_store) +
PriceSnapshot(trade.shared.contracts.feed_models) — 전부 engine 타입(단방향). 이 모듈은 order_loop 을 import 하지 않는다(순환 0).
"""

from __future__ import annotations

import math
from dataclasses import dataclass

from stockbot.position.position_store import OpenBuyIntent
from stockbot.shared.contracts.feed_models import PriceSnapshot
from stockbot.shared.kis.order_records import Holding


@dataclass(frozen=True)
class GrossExposure:
    """Aggregate committed portfolio notional (RG-M2). ``gross_krw`` sums the market value of
    managed positions + in-flight/open BUY commitments (deduped per symbol). ``priced_fully`` is
    False when ANY component fell back off a live snapshot price (the sum is then a best-estimate,
    surfaced so an operator/report knows the gross is approximate). Used both for the
    OrderTickReport observation (Stage A) and, GROWN per same-tick BUY, the RiskEngine gross-cap
    (Stage B) — one computation, two consumers (single source)."""

    gross_krw: float
    priced_fully: bool

def compute_gross_exposure(
    holdings: tuple[Holding, ...],
    external: frozenset[str],
    open_buys: dict[str, OpenBuyIntent],
    snapshots: dict[str, PriceSnapshot | None],
    last_price: dict[str, float],
) -> GrossExposure:
    """Aggregate committed gross portfolio exposure (KRW) — RG-M2. Sibling of :func:`_compute_mtm`.

    Counts EVERY bot-owned exposure that ties up capital, not just managed positions:
      1. bot-owned HELD inventory = broker ``holdings`` minus ``external``. The balance is the
         authoritative truth and naturally includes managed positions AND naked / boot-blocked
         (clamp/surplus) holdings that have NO managed Position. Counting only ``managed`` would let
         a new entry on another symbol pile risk on top of an unmanaged held position while the cap
         read the portfolio as empty (Codex /codex-safety CRITICAL — a cap bypass exactly when the
         account is in its most dangerous state).
      2. open / working BUY commitments (resting LIMIT / in-flight MARKET) not yet reflected in the
         balance — each carries ``commit_price`` (the limit / entry it fills at) so its notional is
         deterministic even with no live snapshot.

    Per symbol the notional is the MAX of its held and its open-BUY contribution, so a partial fill
    (some shares held, remainder still working) counts ONCE at the larger (full intended)
    commitment — never double-counted, never under-counted.

    Pricing — market value, with finite fallbacks (never skip, never fabricate):
      - held:    ``qty * snap.price`` (priced) else ``* last_price`` (last seen) else
        ``* current_price`` (broker live ``prpr`` from the same balance) else ``* avg_price``
        (broker purchase-avg cost basis). The broker current price is preferred over the cost basis
        because gross is a MARKET-value cap: a position up since entry has higher exposure than its
        cost (Codex /codex-safety MAJOR — avg-only fallback under-counts an appreciated holding).
      - open BUY: ``qty * commit_price`` (durable commitment — deterministic) else
        snap / last_price / ``stop_loss`` floor (legacy intents persisted before ``commit_price``).
    ``priced_fully`` is False if any component used a non-snapshot, non-commit fallback.

    Returns the gross KRW + ``priced_fully``. The caller derives pct against equity (equity may be
    0 live; pct is then reported 0 and the RiskEngine gross check is inert — no fabricated mark).
    """
    per_symbol: dict[str, float] = {}
    priced_fully = True

    for h in holdings:
        if h.symbol in external:
            continue  # operator-declared / non-bot inventory — not the bot's exposure
        snap = snapshots.get(h.symbol)
        if snap is not None and snap.has_finite_price():
            px = snap.price
        elif h.symbol in last_price and math.isfinite(last_price[h.symbol]):
            px = last_price[h.symbol]  # last PRICED sighting (transient gap this tick)
            priced_fully = False
        elif h.current_price is not None and math.isfinite(h.current_price) and h.current_price > 0:
            px = h.current_price  # broker live price (prpr) — market value, beats cost basis
            priced_fully = False
        else:
            px = h.avg_price  # broker cost basis (parse_balance_holdings guarantees finite >= 0)
            priced_fully = False
        per_symbol[h.symbol] = h.qty * px

    for symbol, intent in open_buys.items():
        if intent.commit_price is not None and math.isfinite(intent.commit_price):
            px = intent.commit_price  # deterministic commitment (limit / entry) — not a fallback
        else:
            snap = snapshots.get(symbol)
            if snap is not None and snap.has_finite_price():
                px = snap.price
            elif symbol in last_price and math.isfinite(last_price[symbol]):
                px = last_price[symbol]
            else:
                px = intent.stop_loss  # legacy floor: pre-RG-M2 intent has no commit price
            priced_fully = False
        notional = intent.qty * px
        # MAX per symbol: a partial-build (held) + still-working BUY (open_buy) of the SAME symbol
        # must count once, at the larger commitment (the full intended position).
        prev = per_symbol.get(symbol)
        if prev is None or notional > prev:
            per_symbol[symbol] = notional

    return GrossExposure(gross_krw=sum(per_symbol.values()), priced_fully=priced_fully)


__all__ = ["GrossExposure", "compute_gross_exposure"]
