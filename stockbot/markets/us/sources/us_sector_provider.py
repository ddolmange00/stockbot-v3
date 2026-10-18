"""US sector + market-cap provider from the NASDAQ screener download API (U3c sector-RS).

The KR sector RS (``trade/shared/quant/sector_rs.py`` + ``krx_sector.py``) used to get
stock→sector, market cap, and return in ONE pykrx call; since DK-18 S8 that KR path is gone (pykrx/
KRX login removed) and the KR axis is now assembled from TWO local sources — the KIS master
(classification) plus the per-date OHLCV cache (return + official market cap, S9-a). US has no single
source either: the NASDAQ listing files (``nasdaq_universe``) carry NO sector column, and yfinance
``.info`` is ~0.5-1s/ticker (49min+ for the whole universe, Yahoo 429s). The NASDAQ screener
*download* endpoint returns EVERY listed stock's sector + industry + market cap in ONE ~1s JSON
call — so the US axis is the one that still has a working single-call source.

  https://api.nasdaq.com/api/screener/stocks?download=true

Ground truth (probed 2026-07-13): 7000+ rows; sector coverage ~90% (the ~10% blank are warrants /
preferred / units / SPACs — exactly the non-common securities the universe filter already drops);
12 NASDAQ sectors. It is an UNDOCUMENTED endpoint → schema-change / Cloudflare risk is mitigated by
(a) counts surfacing (fetched / with_sector / blank_sector), (b) a fail-loud parse (missing keys →
raise ``UsSectorParseError``), and (c) fail-SOFT use at the call site (a fetch/parse failure leaves
sector RS simply absent = neutral, never blocks a scan — the KR scan_runner fail-soft pattern).

Symbol join: the screener uses a SLASH for class shares (``BRK/A``) while ``nasdaq_universe`` keeps
the listing-file DOT form (``BRK.A``). We normalize ``/``→``.`` so the map key matches
``UsSymbol.symbol`` (dot form). A blank sector is preserved as ``""`` (NOT a pseudo-sector) and is
dropped by the sector-RS member builder — a symbol with no sector gets no sector_rs signal (neutral
omission, scout discipline), never a fabricated bucket (원칙 A).

Taxonomy SSOT: the NASDAQ 12-sector labels are used verbatim as the US sector SSOT — no mixing with
yfinance / GICS taxonomies (differing labels would collide, §3-J). A yfinance-``.info`` gap-fill
fallback, if ever added, MUST map its labels INTO this SSOT before merging.

Yardstick decision (owner, 2026-09-06 — "US섹터는 나스닥 기준으로 가야하나?"): this screener STAYS the
sector-membership SSOT. The alternative on the table was the SPDR Select Sector daily holdings
(``spdr_sector_holdings``), and it loses on coverage: 11 Select Sector funds only span the S&P 500,
so every small/mid cap in the traded universe would be left without a sector, while this screener
covers every listed common stock and already carries sector RS, the sector cap and the screens. SPDR
was kept as a CROSS-CHECK source (mismatch counting on the S&P 500 intersection, decision weight 0)
until its collector was removed (lead 2026-10-18: ssga.com's terms do not explicitly permit our
automated use, source-terms addendum C10; the stored holdings file stays, owner decision). Reopening
the choice needs a source that covers the WHOLE listed universe — not a narrower index-scoped one.

Pure parser (``parse_screener_rows``) + thin fetch wrapper (``load_us_sectors``, http_get / today
injectable for network-free tests) + member builder (``build_us_sector_members``). Same-day disk
cache keyed on the fetch date (the JSON carries no creation stamp, unlike the listing-file footer).
"""
from __future__ import annotations

import json
import logging
import urllib.request
from collections.abc import Callable
from dataclasses import dataclass, field
from pathlib import Path

from stockbot.market_data.sector_rs import SectorMemberReturn

logger = logging.getLogger(__name__)

SCREENER_URL = "https://api.nasdaq.com/api/screener/stocks?tableonly=false&download=true"

# The undocumented endpoint sits behind Cloudflare — a browser-like UA + JSON Accept is required
# (a bare urllib UA gets a 403 challenge page). Fixed host, GET only, no auth.
_HEADERS = {
    "User-Agent": "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36",
    "Accept": "application/json",
}

_REQUIRED_KEYS = ("symbol", "sector", "industry", "marketCap")


class UsSectorScreenerError(RuntimeError):
    """The screener HTTP fetch failed or returned an unusable body (fail-loud; caller fail-soft)."""


class UsSectorParseError(RuntimeError):
    """A screener row is missing a required key — schema drift guard (no silent None, 원칙 A)."""


@dataclass(frozen=True)
class UsSectorRow:
    """One screener row → the fields sector RS needs. ``sector`` may be "" (blank, dropped by the
    member builder). ``market_cap_usd`` is None when the screener cell is empty or non-positive."""

    symbol: str                       # normalized to the listing-file dot form (BRK.A)
    sector: str                       # NASDAQ 12-sector label verbatim, or "" (blank)
    market_cap_usd: float | None
    industry: str


@dataclass(frozen=True)
class UsSectorMap:
    """symbol → UsSectorRow + funnel observability (no silent gaps)."""

    rows: dict[str, UsSectorRow]
    counts: dict = field(default_factory=dict)  # fetched / with_sector / blank_sector / with_cap


def _normalize_symbol(raw: str) -> str:
    """Screener symbol → listing-file dot form so it joins UsSymbol.symbol. Class shares use a
    slash in the screener (BRK/A) but a dot in the listing files (BRK.A)."""
    return raw.strip().upper().replace("/", ".")


def _parse_market_cap(raw: object) -> float | None:
    """Screener marketCap ("37807046104.00" | "" | "0.00") → positive float USD, or None.

    Empty / zero / non-positive / unparseable → None (honest absence — SPACs and blank-check
    shells report "0.00"; they must not enter cap-weighting as a real weight)."""
    if raw is None:
        return None
    s = str(raw).strip().replace(",", "").replace("$", "")
    if not s:
        return None
    try:
        val = float(s)
    except (TypeError, ValueError):
        return None
    return val if val > 0 else None


def parse_screener_rows(rows: list[dict]) -> dict[str, UsSectorRow]:
    """Screener ``data.rows`` list → {normalized_symbol: UsSectorRow}.

    Each row must carry symbol/sector/industry/marketCap keys (missing → UsSectorParseError:
    the endpoint changed shape, fail loud). Blank sector is preserved as "". On a duplicate
    normalized symbol the first row wins (screener is already de-duplicated in practice).
    """
    out: dict[str, UsSectorRow] = {}
    for row in rows:
        missing = [k for k in _REQUIRED_KEYS if k not in row]
        if missing:
            raise UsSectorParseError(
                f"screener row missing key(s) {missing}; got keys {sorted(row)}"
            )
        symbol = _normalize_symbol(str(row["symbol"]))
        if not symbol or symbol in out:
            continue
        out[symbol] = UsSectorRow(
            symbol=symbol,
            sector=str(row["sector"]).strip(),
            market_cap_usd=_parse_market_cap(row["marketCap"]),
            industry=str(row["industry"]).strip(),
        )
    return out


def _http_get(url: str, *, timeout: float = 30.0) -> str:
    req = urllib.request.Request(url, headers=_HEADERS)  # fixed api.nasdaq.com host
    with urllib.request.urlopen(req, timeout=timeout) as resp:
        return resp.read().decode("utf-8", "replace")


def _read_cached_or_fetch(
    *,
    cache_path: Path | None,
    http_get: Callable[[str], str],
    today_yyyymmdd: str | None,
) -> list[dict]:
    """Return the screener rows, reusing a same-day disk cache when present. The cache stores
    ``{"fetched_date": YYYYMMDD, "rows": [...]}`` (the screener JSON has no creation stamp)."""
    if cache_path is not None and cache_path.exists():
        try:
            cached = json.loads(cache_path.read_text(encoding="utf-8"))
            if (
                today_yyyymmdd is not None
                and isinstance(cached, dict)
                and cached.get("fetched_date") == today_yyyymmdd
                and isinstance(cached.get("rows"), list)
            ):
                return cached["rows"]
        except (json.JSONDecodeError, OSError):
            pass  # corrupt cache → re-fetch (never crash the scan on a bad cache file)

    body = http_get(SCREENER_URL)
    try:
        payload = json.loads(body)
    except json.JSONDecodeError as exc:
        raise UsSectorScreenerError(f"screener returned non-JSON body: {exc}") from exc
    rows = (payload or {}).get("data", {}).get("rows")
    if not isinstance(rows, list):
        raise UsSectorScreenerError(
            "screener JSON missing data.rows list (Cloudflare challenge or schema change?)"
        )
    if cache_path is not None and today_yyyymmdd is not None:
        cache_path.parent.mkdir(parents=True, exist_ok=True)
        cache_path.write_text(
            json.dumps({"fetched_date": today_yyyymmdd, "rows": rows}), encoding="utf-8"
        )
    return rows


def load_us_sectors(
    *,
    cache_dir: Path | None = None,
    http_get: Callable[[str], str] = _http_get,
    today_yyyymmdd: str | None = None,
) -> UsSectorMap:
    """Fetch (or same-day cache-reuse) the screener and build the symbol→sector/cap map.

    Raises UsSectorScreenerError/UsSectorParseError on a hard failure (the caller catches and
    proceeds without sector RS = fail-soft). Counts surface every coverage number (no silent gaps).
    """
    cache_path = (cache_dir / "nasdaq_screener.json") if cache_dir else None
    rows = _read_cached_or_fetch(
        cache_path=cache_path, http_get=http_get, today_yyyymmdd=today_yyyymmdd
    )
    parsed = parse_screener_rows(rows)
    with_sector = sum(1 for r in parsed.values() if r.sector)
    with_cap = sum(1 for r in parsed.values() if r.market_cap_usd is not None)
    counts = {
        "fetched": len(rows),
        "parsed": len(parsed),
        "with_sector": with_sector,
        "blank_sector": len(parsed) - with_sector,
        "with_cap": with_cap,
    }
    logger.info(
        "us_sector_provider: fetched=%d parsed=%d with_sector=%d blank=%d with_cap=%d",
        counts["fetched"], counts["parsed"], with_sector, counts["blank_sector"], with_cap,
    )
    return UsSectorMap(rows=parsed, counts=counts)


def build_us_sector_members(
    sector_map: UsSectorMap,
    return_pct_by_symbol: dict[str, float],
) -> list[SectorMemberReturn]:
    """Assemble the cross-section for ``sector_rs.compute_sector_rs_map`` from the screener sector
    + cap and the scan's per-symbol N-day return. Only symbols with a NON-blank sector AND a
    positive market cap enter (KR ``build_sector_members`` discipline — a blank-sector or
    cap-less name is a neutral omission, never a fabricated sector or weight).

    Note: ``SectorMemberReturn.market_cap_krw`` is a currency-neutral WEIGHT field (its name is a
    KR-era artifact; the cap-weighting math never interprets the currency) — the USD cap goes in
    directly. A currency-neutral rename is a cross-cutting §6 cleanup tracked in plan §U3c.
    """
    members: list[SectorMemberReturn] = []
    for symbol, ret_pct in return_pct_by_symbol.items():
        row = sector_map.rows.get(symbol)
        if row is None or not row.sector or row.market_cap_usd is None:
            continue
        members.append(
            SectorMemberReturn(
                symbol=symbol,
                sector=row.sector,
                market_cap_krw=row.market_cap_usd,  # weight-only field (see docstring)
                return_pct=ret_pct,
            )
        )
    return members
