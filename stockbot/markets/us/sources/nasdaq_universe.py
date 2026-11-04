"""US universe from the NASDAQ Symbol Directory files — full-market breadth source (U3b).

Replaces the KIS ranking top-slice (``build_us_universe``, retired) with the exchange-published
listing files:

  nasdaqlisted.txt  Nasdaq-listed securities (Global Select / Global / Capital markets).
  otherlisted.txt   NYSE · NYSE American (AMEX) · NYSE Arca · BATS · IEX securities.

This is the US analogue of the KR full universe (pykrx all-tickers): EVERY listed common stock
enters, filtered ONLY by hard structural flags (Test Issue, ETF, non-common security markers) —
NEVER a count slice. The measured narrowing (price/ADV/quality) happens downstream in us_gates,
exactly the KR pattern (``passes_kr_universe`` predicate + threshold filter, no top-N slice).

Why files, not the KIS ranking: the ranking TR caps at ~100 rows/exchange (turnover top-slice),
which structurally hides the breadth where fresh setups appear. The listing files carry the WHOLE
market and, as a bonus, HARD flags (Test Issue / ETF) that replace the fragile ename fund heuristic
for ETPs and test tickers. NOT a full P-U3-5 closure: concatenated-suffix non-common securities
(Nasdaq 5th-letter warrant …W / preferred …P / unit …U carrying no dot or ``$``) have ETF=N and
leak through _classify_symbol — they rely on the downstream ADV/quality gates and surface as
``bars_missing`` (yfinance returns no data for them). Residual coverage is a counted number, not a
silent gap.

yfinance symbol form: the files use dot notation for class shares (``BRK.A``); Yahoo/yfinance use
a hyphen (``BRK-A``). Units/warrants/rights/preferred (dot-suffix U/W/R, ``$``) have thin or absent
daily data and are excluded rather than converted (heuristic — residual coverage surfaced in counts).

The last line of each file is a ``File Creation Time`` footer (not a security) and is dropped; a
same-day disk cache keyed on that footer date avoids re-hammering nasdaqtrader.com on every scan.
"""
from __future__ import annotations

import logging
import re
import urllib.request
from collections.abc import Callable
from dataclasses import dataclass
from datetime import UTC, datetime
from pathlib import Path

from stockbot.markets.us.sources.kis_us_symbol_master import (
    KisUsSymbolName,
    load_kis_us_symbol_names,
)
from stockbot.shared.contracts import etp_universe
from stockbot.shared.utils.atomic_json import read_json_or_none, write_json

logger = logging.getLogger(__name__)

US_UNIVERSE_MASTER_SCHEMA = "us_universe_master.v1"
US_UNIVERSE_FILTER_REVISION = "common_stock_name_markers.v4"

NASDAQ_LISTED_URL = "https://www.nasdaqtrader.com/dynamic/symdir/nasdaqlisted.txt"
OTHER_LISTED_URL = "https://www.nasdaqtrader.com/dynamic/symdir/otherlisted.txt"

# otherlisted "Exchange" code → venue label (research §A-2 verbatim: A=NYSE MKT/AMEX,
# N=NYSE, P=NYSE Arca, Z=BATS, V=IEX; F=Texas Stock Exchange — ET·SUN·SUNC·USAC·DDS moved their
# primary listing NYSE→TXSE at the 2026-10-05 open, SEC 8-K item 3.01 e.g. ET 0001276187-26-000044).
_OTHER_EXCHANGE = {"A": "AMEX", "N": "NYSE", "P": "ARCA", "Z": "BATS", "V": "IEX", "F": "TXSE"}

# dot-suffix tokens that mark a non-common security (units/warrants/rights/when-issued) — their
# daily history is thin/absent and Yahoo uses different conventions (-UN/-WT), so exclude, don't
# convert. A single trailing letter NOT in this set (BRK.A/BRK.B) is a class share → hyphenate.
_SPECIAL_DOT_SUFFIXES = frozenset({"U", "W", "R", "WS", "WI", "WD", "RT", "UN"})
_NON_COMMON_DESCRIPTOR_RE = re.compile(
    r"\b(?:warrants?|rights?)\b|\bnotes due\b|closed end fund|^units?\.?$",
    re.IGNORECASE,
)

# v4 — listings the exchange names as an instrument other than a company's common equity,
# read off the whole Security Name (otherlisted names carry no `` - `` descriptor). Checked in
# this order; the first kind that matches is the drop reason (``dropped_<kind>``).
# preferred: a preferred stock/unit, or a depositary share for a fractional (1/Nth) interest in
#   one — an ADR ("American Depositary Shares, each representing two common shares") has no
#   fraction and stays. A company whose name merely starts with Preferred (Preferred Bank -
#   Common Stock) is not matched: the word must name the security.
# debt: exchange-traded notes/debentures/bonds ("baby bonds") — a rate or a maturity with the
#   debt word; Tennessee Valley Authority lists only power bonds (it has no common stock).
# structured: trust-preferred and repackaged trust certificates (Capital Trust, CorTS, STRATS,
#   PPLUS, ZONES, corporate-backed trust certificates).
# fund: registered funds — any listing that names itself a Fund (closed-end funds, BDCs called
#   Fund, commodity trusts the ETF flag missed), and the closed-end Trust/Portfolio whose name is
#   an investment strategy (municipal, income, dividend, credit, ...) and not an operating trust
#   (REIT, royalty, bank, ...). Name-based: a closed-end fund named like an operating company
#   (Central Securities Corporation) is not caught.
_NON_COMMON_LISTING_KINDS: tuple[tuple[str, re.Pattern[str]], ...] = (
    (
        "preferred",
        re.compile(
            r"\bpreferred (?:stock|shares?|securities|units?|class)\b|\bpreference shares?\b"
            r"|\bterm preferred\b"
            r"|depositary shares?\b[^-]{0,60}?\b1/[\d,]+(?:th|st|nd|rd)?\s+interest\b"
            r"|\s-\s+depositary shares?\s*$",
            re.IGNORECASE,
        ),
    ),
    (
        "debt",
        re.compile(
            r"\b(?:notes?|debentures?|bonds?)\b.*\bdue\b"
            r"|\d+(?:\.\d+)?\s*%.*\b(?:notes?|debentures?|bonds?)\b"
            r"|\b(?:senior|subordinated) (?:notes?|debentures?)\b|\btennessee valley authority\b",
            re.IGNORECASE,
        ),
    ),
    (
        "structured",
        re.compile(
            r"\bcapital trust\b|\btrust (?:preferred )?securities\b|\bcorts\b|\bstrats\b"
            r"|\bpplus\b|\btrust certificates?\b|\btr certs\b|\bzones\b|\bcorp(?:orate)? backed\b",
            re.IGNORECASE,
        ),
    ),
)
_FUND_NAME_RE = re.compile(r"\bfunds?\b", re.IGNORECASE)
# An ADR of a foreign company's preferred class (Itau, Petrobras PN, Bancolombia) is that
# company's listed equity here, not a US preferred issue: the preferred rule skips ADRs.
_ADR_RE = re.compile(r"american depositary|\bADRs?\b|\bADSs?\b", re.IGNORECASE)
_CEF_VEHICLE_RE = re.compile(r"\b(?:trust|portfolio)\b", re.IGNORECASE)
_CEF_STRATEGY_RE = re.compile(
    r"\b(?:municipals?|income|dividend|credit|floating rate|bond|equity|opportunit\w*|utility"
    r"|infrastructure|natural resources|resources|gold|science and technology|health sciences"
    r"|small[- ]cap|micro[- ]cap|multi[- ]media|tax[- ]free|tax[- ]advantaged|target term"
    r"|term trust|allocation|investment grade|limited duration|enhanced|multi[- ]sector|high yield"
    r"|global|international)\b",
    re.IGNORECASE,
)
_OPERATING_TRUST_RE = re.compile(
    r"\b(?:realty|property|properties|reit|mortgage|bancorp|bancshares|bank|banc|royalty"
    r"|hospitality|real estate|residential|healthcare trust|lodging|industrial|office|storage"
    r"|apartment|homes|land|timber|net lease|financial|acquisition|holdings|technologies"
    r"|therapeutics|energy trust|oil|gas|minerals|digital)\b",
    re.IGNORECASE,
)


@dataclass(frozen=True)
class UsUniverseParams:
    """Universe filter knobs — HARD structural cuts only (not alpha; the liquidity/quality
    gates do the measured narrowing). env-visible so probes can widen/narrow without code."""

    exclude_etf: bool = True            # 개별주 셋업 시스템 — ETP 래퍼 제외 기본
    exclude_test_issues: bool = True    # Test Issue='Y' rows are exchange test tickers


@dataclass(frozen=True)
class UsSymbol:
    """One listed common-stock candidate (pre-quality-gate)."""

    symbol: str          # canonical listing symbol, file form (e.g. "BRK.A")
    yf_symbol: str       # yfinance form (e.g. "BRK-A") — bar fetch key
    exchange: str        # NASDAQ / NYSE / AMEX / ARCA / BATS / IEX / TXSE (OTHER = a code outside the table)
    is_etf: bool
    security_name: str
    exchange_code: str = ""  # otherlisted's own Exchange letter ("" for nasdaqlisted)


@dataclass(frozen=True)
class NasdaqUniverse:
    """Built universe + funnel observability (no silent drops)."""

    symbols: tuple[UsSymbol, ...]
    counts: dict         # raw / dropped_test / dropped_etf / dropped_special / kept (+ per file)


def _http_get(url: str, *, timeout: float = 20.0) -> str:
    req = urllib.request.Request(url, headers={"User-Agent": "Mozilla/5.0 (stockbot-us-scan)"})
    with urllib.request.urlopen(req, timeout=timeout) as resp:  # fixed nasdaqtrader host
        return resp.read().decode("utf-8", "replace")


def _footer_date(text: str) -> str | None:
    """Parse the ``File Creation Time: MMDDYYYYHH:MM`` footer → YYYYMMDD (cache freshness key)."""
    for line in reversed(text.splitlines()):
        if line.startswith("File Creation Time"):
            stamp = line.split(":", 1)[1].split("|", 1)[0].strip()  # "MMDDYYYYHH:MM"
            digits = stamp.replace(":", "")
            if len(digits) >= 8 and digits[:8].isdigit():
                mm, dd, yyyy = digits[0:2], digits[2:4], digits[4:8]
                return f"{yyyy}{mm}{dd}"
    return None


def _read_symbol_file(
    url: str,
    *,
    cache_path: Path | None,
    http_get: Callable[[str], str],
    today_yyyymmdd: str | None,
) -> str:
    """Fetch a symbol file, reusing a same-day disk cache when available."""
    if cache_path is not None and cache_path.exists():
        cached = cache_path.read_text(encoding="utf-8")
        if today_yyyymmdd is not None and _footer_date(cached) == today_yyyymmdd:
            return cached
    text = http_get(url)
    if cache_path is not None:
        cache_path.parent.mkdir(parents=True, exist_ok=True)
        cache_path.write_text(text, encoding="utf-8")
    return text


def _classify_symbol(raw: str) -> str | None:
    """Return the yfinance symbol for a common stock, or None to exclude (preferred/warrant/
    unit/right/when-issued/malformed). Class shares (BRK.A) → hyphen; plain tickers pass through."""
    s = raw.strip().upper()
    if not s or "$" in s or any(c in s for c in ("=", "^", "~", " ", "/")):
        return None  # preferred ($) / when-issued (=) / rights (^) / malformed
    if "." in s:
        head, _, tail = s.rpartition(".")
        if not head or tail in _SPECIAL_DOT_SUFFIXES:
            return None
        return f"{head}-{tail}"  # class share → yfinance hyphen form
    return s


def _is_non_common_security_name(name: str) -> bool:
    """NASDAQ 파일의 ``Security Name`` 설명부로 무분리 비주식 심볼을 제거한다.

    AACIW 같은 붙임문자 warrant/right는 점 구분자가 없어 심볼 문법만으로 보통주와 구분되지
    않는다. 거래소 명칭의 마지막 `` - `` 뒤 설명부가 Warrant/Right/Unit/상장채/폐쇄형펀드인
    경우만 자른다. 회사명 본문에 우연히 같은 단어가 있는 종목은 건드리지 않는다.
    """
    _head, separator, descriptor = str(name or "").rpartition(" - ")
    return bool(separator and _NON_COMMON_DESCRIPTOR_RE.search(descriptor))


def _non_common_listing_kind(name: str) -> str | None:
    """The v4 kind of a non-common listing by its whole Security Name, or None for a common
    equity candidate (see ``_NON_COMMON_LISTING_KINDS``)."""
    text = str(name or "")
    if _FUND_NAME_RE.search(text):
        return "fund"
    for kind, pattern in _NON_COMMON_LISTING_KINDS:
        if kind == "preferred" and _ADR_RE.search(text):
            continue
        if pattern.search(text):
            return kind
    if (
        _CEF_VEHICLE_RE.search(text)
        and _CEF_STRATEGY_RE.search(text)
        and not _OPERATING_TRUST_RE.search(text)
    ):
        return "fund"
    return None


def _parse_file(
    text: str,
    *,
    symbol_idx: int,
    name_idx: int,
    test_idx: int,
    etf_idx: int,
    params: UsUniverseParams,
    exchange_of: Callable[[list[str]], str],
    counts: dict,
    code_of: Callable[[list[str]], str] = lambda _cols: "",
) -> list[UsSymbol]:
    out: list[UsSymbol] = []
    lines = text.splitlines()
    for line in lines[1:]:  # drop header
        if not line or line.startswith("File Creation Time"):
            continue  # drop footer / blanks
        cols = line.split("|")
        if len(cols) <= max(symbol_idx, name_idx, test_idx, etf_idx):
            counts["dropped_special"] = counts.get("dropped_special", 0) + 1
            continue
        counts["raw"] = counts.get("raw", 0) + 1
        if params.exclude_test_issues and cols[test_idx].strip().upper() == "Y":
            counts["dropped_test"] = counts.get("dropped_test", 0) + 1
            continue
        is_etf = cols[etf_idx].strip().upper() == "Y"
        if params.exclude_etf and is_etf:
            counts["dropped_etf"] = counts.get("dropped_etf", 0) + 1
            continue
        if _is_non_common_security_name(cols[name_idx].strip()):
            counts["dropped_special"] = counts.get("dropped_special", 0) + 1
            continue
        kind = _non_common_listing_kind(cols[name_idx].strip())
        if kind is not None:
            counts[f"dropped_{kind}"] = counts.get(f"dropped_{kind}", 0) + 1
            continue
        raw_symbol = cols[symbol_idx].strip()
        yf_symbol = _classify_symbol(raw_symbol)
        if yf_symbol is None:
            counts["dropped_special"] = counts.get("dropped_special", 0) + 1
            continue
        out.append(
            UsSymbol(
                symbol=raw_symbol.upper(),
                yf_symbol=yf_symbol,
                exchange=exchange_of(cols),
                is_etf=is_etf,
                security_name=cols[name_idx].strip(),
                exchange_code=code_of(cols),
            )
        )
    return out


def load_nasdaq_universe(
    params: UsUniverseParams,
    *,
    cache_dir: Path | None = None,
    http_get: Callable[[str], str] = _http_get,
    today_yyyymmdd: str | None = None,
) -> NasdaqUniverse:
    """Download (or cache-reuse) the two listing files and build the filtered common-stock
    universe. Dedupe by yf_symbol across files (a cross-listed symbol appears once — keep the
    first, which is Nasdaq-primary). Counts surface every drop reason (no silent caps)."""
    nasdaq_cache = (cache_dir / "nasdaqlisted.txt") if cache_dir else None
    other_cache = (cache_dir / "otherlisted.txt") if cache_dir else None

    nasdaq_text = _read_symbol_file(
        NASDAQ_LISTED_URL, cache_path=nasdaq_cache, http_get=http_get, today_yyyymmdd=today_yyyymmdd
    )
    other_text = _read_symbol_file(
        OTHER_LISTED_URL, cache_path=other_cache, http_get=http_get, today_yyyymmdd=today_yyyymmdd
    )

    counts: dict = {}
    # nasdaqlisted: Symbol|Security Name|Market Category|Test Issue|Financial Status|Round Lot|ETF|NextShares
    nasdaq_syms = _parse_file(
        nasdaq_text, symbol_idx=0, name_idx=1, test_idx=3, etf_idx=6, params=params,
        exchange_of=lambda _cols: "NASDAQ", counts=counts,
    )
    # otherlisted: ACT Symbol|Security Name|Exchange|CQS Symbol|ETF|Round Lot|Test Issue|NASDAQ Symbol
    other_syms = _parse_file(
        other_text, symbol_idx=0, name_idx=1, test_idx=6, etf_idx=4, params=params,
        exchange_of=lambda cols: _OTHER_EXCHANGE.get(cols[2].strip().upper(), "OTHER"),
        counts=counts,
        code_of=lambda cols: cols[2].strip().upper(),
    )

    seen: set[str] = set()
    deduped: list[UsSymbol] = []
    for sym in (*nasdaq_syms, *other_syms):
        if sym.yf_symbol in seen:
            continue
        seen.add(sym.yf_symbol)
        deduped.append(sym)

    counts["kept"] = len(deduped)
    logger.info(
        "nasdaq_universe: raw=%d kept=%d (test=%d etf=%d special=%d)",
        counts.get("raw", 0), counts["kept"], counts.get("dropped_test", 0),
        counts.get("dropped_etf", 0), counts.get("dropped_special", 0),
    )
    return NasdaqUniverse(symbols=tuple(deduped), counts=counts)


def refresh_us_universe_master(
    master_path: Path,
    *,
    cache_dir: Path | None = None,
    params: UsUniverseParams | None = None,
    http_get: Callable[[str], str] = _http_get,
    today_yyyymmdd: str | None = None,
    now: datetime | None = None,
    korean_name_loader: Callable[[], dict[str, KisUsSymbolName | dict[str, str]]] = (
        load_kis_us_symbol_names
    ),
) -> dict:
    """Write the search-facing US universe master (symbol/name/exchange) and return it.

    Why a normalized master instead of letting the reader parse the listing files: the Desk
    (``dashboard/``) is a KEYLESS, network-free projection that must not import ``us_trade``
    (``dashboard/us_shadow_perf_reader.py`` boundary note) and must never block a search request
    on a nasdaqtrader.com download. So the producer/consumer split copies the KR pattern exactly
    — the scanner writes ``kis_sector_master.json`` and ``dashboard.universe_reader`` reads it.

    Same-day no-op: when the master already carries today's ``source_date`` it is returned from
    disk untouched (0 downloads). The listing-file cache under ``cache_dir`` is the same one the
    US scan uses, so a scan and this refresh share one download per day.
    """
    stamp = now.astimezone(UTC) if now is not None else datetime.now(UTC)
    existing = read_json_or_none(master_path)
    if (
        isinstance(existing, dict)
        and existing.get("schema_version") == US_UNIVERSE_MASTER_SCHEMA
        and today_yyyymmdd is not None
        and existing.get("source_date") == today_yyyymmdd
        and isinstance(existing.get("symbols"), list)
        and isinstance(existing.get("korean_names"), dict)
        and existing.get("filter_revision") == US_UNIVERSE_FILTER_REVISION
    ):
        return existing

    universe = load_nasdaq_universe(
        params or UsUniverseParams(),
        cache_dir=cache_dir,
        http_get=http_get,
        today_yyyymmdd=today_yyyymmdd,
    )
    korean_names = korean_name_loader()

    # O-29 (2026-11-04): a directory Exchange letter outside the table is OTHER, which the
    # universe build refuses (UNSUPPORTED_EXCHANGE). 10-29..11-01 the masters said OTHER for the
    # nine TXSE names (IBOC, TCBI, ET, SUN ...) — TXSE on 10-28 and again on 11-03, the code here
    # unchanged — and the 11-01 monthly build dropped them for November. A symbol whose letter
    # is outside the table keeps the venue the previous master knew for it (a listing does not
    # move overnight); each such row is listed with its letter (`exchange_carried`), and a symbol
    # no master knew stays OTHER with its letter (`exchange_code`).
    known_venues = frozenset(_OTHER_EXCHANGE.values()) | {"NASDAQ"}
    prior_venue: dict[str, str] = {}
    if isinstance(existing, dict):
        for row in existing.get("symbols") or []:
            if isinstance(row, dict) and row.get("exchange") in known_venues:
                prior_venue[str(row.get("symbol"))] = str(row["exchange"])
    exchange_carried: list[dict[str, str]] = []

    def _exchange_fields(item: UsSymbol) -> dict[str, str]:
        if item.exchange != "OTHER":
            return {"exchange": item.exchange}
        carried = prior_venue.get(item.symbol)
        if carried is not None:
            exchange_carried.append(
                {"symbol": item.symbol, "exchange_code": item.exchange_code, "exchange": carried}
            )
            return {"exchange": carried}
        return {"exchange": "OTHER", "exchange_code": item.exchange_code}

    def _name_fields(symbol: str) -> dict[str, str]:
        item = korean_names.get(symbol)
        if isinstance(item, KisUsSymbolName):
            return {"name_ko": item.name_ko, "name_en": item.name_en}
        if isinstance(item, dict):
            return {
                "name_ko": str(item.get("name_ko") or "").strip(),
                "name_en": str(item.get("name_en") or "").strip(),
            }
        return {"name_ko": "", "name_en": ""}

    matched = sum(1 for item in universe.symbols if item.symbol in korean_names)
    nasdaq_total = sum(1 for item in universe.symbols if item.exchange == "NASDAQ")
    nasdaq_matched = sum(
        1 for item in universe.symbols
        if item.exchange == "NASDAQ" and item.symbol in korean_names
    )
    document = {
        "schema_version": US_UNIVERSE_MASTER_SCHEMA,
        "source": "nasdaqtrader_symbol_directory",
        "source_date": today_yyyymmdd,
        "filter_revision": US_UNIVERSE_FILTER_REVISION,
        "fetched_at_utc": stamp.isoformat(),
        "counts": universe.counts,
        "korean_names": {
            "status": "OBSERVED",
            "source": "kis_public_overseas_symbol_master",
            "matched": matched,
            "unmatched": len(universe.symbols) - matched,
            "coverage_pct": round(matched / len(universe.symbols) * 100, 2)
            if universe.symbols else 0.0,
            "nasdaq_matched": nasdaq_matched,
            "nasdaq_unmatched": nasdaq_total - nasdaq_matched,
            "nasdaq_coverage_pct": round(nasdaq_matched / nasdaq_total * 100, 2)
            if nasdaq_total else 0.0,
        },
        "symbols": [
            {
                "symbol": item.symbol,
                "name": item.security_name,
                **_name_fields(item.symbol),
                **_exchange_fields(item),
            }
            for item in universe.symbols
        ],
    }
    if exchange_carried:
        document["exchange_carried"] = exchange_carried
        logger.warning(
            "nasdaq_universe: %d symbols with an Exchange letter outside the table kept the "
            "previous master's venue: %s",
            len(exchange_carried),
            ", ".join(f"{row['symbol']}({row['exchange_code']}→{row['exchange']})" for row in exchange_carried),
        )
    write_json(master_path, document)
    return document


US_ETP_FILTER_REVISION = "nasdaqtrader_etf_flag.v1"


def refresh_us_etp_master(
    master_path: Path,
    *,
    cache_dir: Path | None = None,
    http_get: Callable[[str], str] = _http_get,
    today_yyyymmdd: str | None = None,
    now: datetime | None = None,
) -> dict:
    """Write the US exchange-traded-product master (``etp_universe.v1``) and return it.

    The symbol master needs ids for products too (SEC N-PORT fund→holding edges, the sector-ETF
    flow layer, Sampoq / market-trackers nodes name SPY · QQQ · IVV), but the scan universe is
    common stock by contract — so products go to this separate document, which only
    ``stock-migrate symbols bootstrap`` reads (id + ``CLASSIFIED`` record) and no scan does.

    Same listing files, same parse and the same structural cuts as the stock universe (test issues,
    special-security descriptors, dot/``$`` suffixes), with the ETF cut inverted: ``ETF = Y`` rows
    only. The directory's ``ETF`` column does not split funds from notes, so every row is class
    ``ETP`` — no name-based guess. Shares the stock master's same-day file cache (no extra download).
    """
    stamp = now.astimezone(UTC) if now is not None else datetime.now(UTC)
    universe = load_nasdaq_universe(
        UsUniverseParams(exclude_etf=False),
        cache_dir=cache_dir,
        http_get=http_get,
        today_yyyymmdd=today_yyyymmdd,
    )
    products = [item for item in universe.symbols if item.is_etf]
    counts = {**universe.counts, "etp_kept": len(products)}
    document = etp_universe.build_document(
        market="US",
        source="nasdaqtrader_symbol_directory",
        source_date=today_yyyymmdd or stamp.strftime("%Y%m%d"),
        filter_revision=US_ETP_FILTER_REVISION,
        fetched_at=stamp,
        counts=counts,
        rows=(
            {
                "symbol": item.symbol,
                "name": item.security_name,
                "exchange": item.exchange,
                "instrument_class": "ETP",
            }
            for item in products
        ),
    )
    write_json(master_path, document)
    return document
