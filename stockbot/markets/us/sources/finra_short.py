"""FINRA read-only short-interest and Reg SHO daily-volume adapters.

The two sources are deliberately separate:

* consolidated short interest is a semimonthly **position** reported by broker-dealers;
* Reg SHO daily volume is an off-exchange **flow** reported through FINRA facilities.

Neither is total-market exchange volume.  The adapter preserves the original quantities and
dates; the company-analysis producer owns any cross-source ratio that needs an SEC share-count
denominator.  Transports are injectable so unit tests never touch the network.

Short interest comes from FINRA's free settlement-date files (DAT-24d), not the Query API: the
FINRA developer docs make ``Authorization: Bearer`` required on data GET/POST, and the DAT-24c
collector's first real POST to ``consolidatedShortInterest`` came back HTTP 400.  The public
partition list (``api.finra.org/partitions/...``, no credentials) names the settlement dates;
``cdn.finra.org/equity/otcmarket/biweekly/shrt<YYYYMMDD>.csv`` is pipe-delimited with the same
field names as the API.  A date that is listed but not yet posted (403/404) is skipped.
"""
from __future__ import annotations

import csv
import io
import json
import math
import urllib.error
import urllib.request
from collections.abc import Callable
from dataclasses import dataclass
from datetime import date

_SHORT_INTEREST_PARTITIONS_URL = (
    "https://api.finra.org/partitions/group/otcMarket/name/consolidatedShortInterest"
)
_SHORT_INTEREST_FILE_URL = "https://cdn.finra.org/equity/otcmarket/biweekly/shrt{date}.csv"
#: settlement-date files read per client (newest posted first) — the producer uses the latest
#: one at or before its PIT cutoff and that row's own previous quantity / change.
_SHORT_INTEREST_FILES = 2
#: process-wide copy of posted files for the default transport (one ≈ 2.7 MB; a data-jobs run
#: analyses many symbols with a new client each).
_FILE_CACHE: dict[str, str] = {}
_FILE_CACHE_MAX = 4
_REGSHO_URL = "https://cdn.finra.org/equity/regsho/daily/CNMSshvol{date}.txt"
_TIMEOUT_SECONDS = 30.0
_USER_AGENT = "STOCKBOT research finra-short/1.0"

FetchFn = Callable[[str, object | None], str]


@dataclass(frozen=True)
class FinraShortInterestRow:
    settlement_date: str
    symbol: str
    current_short_qty: float
    previous_short_qty: float | None = None
    change_pct: float | None = None
    average_daily_volume: float | None = None
    days_to_cover: float | None = None
    revision_flag: str | None = None


@dataclass(frozen=True)
class FinraRegShoRow:
    trade_date: str
    symbol: str
    short_volume: float
    short_exempt_volume: float
    total_volume: float
    market: str

    @property
    def short_volume_ratio_pct(self) -> float:
        return self.short_volume / self.total_volume * 100.0


def _number(
    value: object, *, positive: bool = False, allow_negative: bool = False
) -> float | None:
    try:
        number = float(value)
    except (TypeError, ValueError):
        return None
    if (
        not math.isfinite(number)
        or (not allow_negative and number < 0)
        or (positive and number <= 0)
    ):
        return None
    return number


def _date(value: object, fmt: str) -> str | None:
    if not isinstance(value, str):
        return None
    try:
        if fmt == "compact":
            parsed = date(int(value[:4]), int(value[4:6]), int(value[6:8]))
            if len(value) != 8 or not value.isdigit():
                return None
        else:
            parsed = date.fromisoformat(value)
    except (ValueError, TypeError):
        return None
    return parsed.isoformat()


def parse_regsho_daily(text: str, *, symbol: str) -> tuple[FinraRegShoRow, ...]:
    """Parse a FINRA consolidated NMS pipe file for one symbol.

    Header and trailer rows are ignored.  From 2026-02-23 volume fields may be fractional,
    so quantities are floats rather than integers.  A non-positive total volume is invalid;
    it is not converted into a zero ratio.
    """
    target = str(symbol or "").strip().upper()
    rows: dict[str, FinraRegShoRow] = {}
    for raw in str(text or "").splitlines():
        parts = raw.strip().split("|")
        if len(parts) != 6 or parts[0] == "Date" or parts[1].upper() != target:
            continue
        trade_date = _date(parts[0], "compact")
        short = _number(parts[2])
        exempt = _number(parts[3])
        total = _number(parts[4], positive=True)
        market = parts[5].strip()
        if trade_date is None or short is None or exempt is None or total is None or not market:
            continue
        rows[trade_date] = FinraRegShoRow(
            trade_date=trade_date,
            symbol=target,
            short_volume=short,
            short_exempt_volume=exempt,
            total_volume=total,
            market=market,
        )
    return tuple(rows[key] for key in sorted(rows))


def parse_regsho_daily_all(text: str) -> dict[str, FinraRegShoRow]:
    """FINRA consolidated NMS 파이프 파일 한 날치 → ``{symbol: row}``(전 심볼, 한 번 훑기).

    :func:`parse_regsho_daily` 와 같은 행 검증(6칸 · 날짜 · 음수 아님 · 총량 양수 · 시장 칸)을 쓴다.
    한 파일에 날짜가 둘 이상이면 계약 이탈로 ``ValueError`` — 날짜를 섞어 한 날로 내지 않는다.
    """
    rows: dict[str, FinraRegShoRow] = {}
    dates: set[str] = set()
    for raw in str(text or "").splitlines():
        parts = raw.strip().split("|")
        if len(parts) != 6 or parts[0] == "Date":
            continue
        trade_date = _date(parts[0], "compact")
        symbol = parts[1].strip().upper()
        short = _number(parts[2])
        exempt = _number(parts[3])
        total = _number(parts[4], positive=True)
        market = parts[5].strip()
        if (
            trade_date is None or not symbol or short is None or exempt is None
            or total is None or not market
        ):
            continue
        dates.add(trade_date)
        rows.setdefault(symbol, FinraRegShoRow(
            trade_date=trade_date,
            symbol=symbol,
            short_volume=short,
            short_exempt_volume=exempt,
            total_volume=total,
            market=market,
        ))
    if len(dates) > 1:
        raise ValueError(f"FINRA Reg SHO 파일에 날짜가 여럿이다: {sorted(dates)}")
    return rows


def regsho_daily_url(trading_date: str) -> str:
    """그 날짜(YYYY-MM-DD · YYYYMMDD)의 CNMS 파일 주소."""
    compact = str(trading_date or "").replace("-", "")
    if _date(compact, "compact") is None:
        raise ValueError("trading_date must be YYYY-MM-DD or YYYYMMDD")
    return _REGSHO_URL.format(date=compact)


def parse_consolidated_short_interest(
    text: str, *, symbol: str
) -> tuple[FinraShortInterestRow, ...]:
    """Parse FINRA short interest for one symbol: Query API JSON, a comma CSV, or the public
    pipe-delimited settlement-date file (``shrt<YYYYMMDD>.csv``, same field names)."""
    target = str(symbol or "").strip().upper()
    rows: dict[str, FinraShortInterestRow] = {}
    source = str(text or "").lstrip("\ufeff")
    try:
        decoded = json.loads(source)
    except (json.JSONDecodeError, TypeError):
        header = next((line for line in source.splitlines() if line.strip()), "")
        delimiter = "|" if "|" in header else ","
        records: object = tuple(
            {(k or "").strip(): v for k, v in row.items()}
            for row in csv.DictReader(io.StringIO(source), delimiter=delimiter, quotechar='"')
        )
    else:
        records = decoded
    if not isinstance(records, (list, tuple)):
        return ()
    for raw in records:
        if not isinstance(raw, dict):
            continue
        if str(raw.get("symbolCode") or "").strip().upper() != target:
            continue
        settlement = _date(raw.get("settlementDate"), "iso")
        current = _number(raw.get("currentShortPositionQuantity"))
        if settlement is None or current is None:
            continue
        revision = str(raw.get("revisionFlag") or "").strip() or None
        rows[settlement] = FinraShortInterestRow(
            settlement_date=settlement,
            symbol=target,
            current_short_qty=current,
            previous_short_qty=_number(raw.get("previousShortPositionQuantity")),
            change_pct=_number(raw.get("changePercent"), allow_negative=True),
            average_daily_volume=_number(raw.get("averageDailyVolumeQuantity")),
            days_to_cover=_number(raw.get("daysToCoverQuantity")),
            revision_flag=revision,
        )
    return tuple(rows[key] for key in sorted(rows))


def _fetch_text(url: str, payload: object | None = None) -> str:
    headers = {"User-Agent": _USER_AGENT}
    data = None
    if payload is not None:
        data = json.dumps(payload, separators=(",", ":")).encode("utf-8")
        headers.update({"Content-Type": "application/json", "Accept": "application/json"})
    request = urllib.request.Request(url, data=data, headers=headers)
    with urllib.request.urlopen(request, timeout=_TIMEOUT_SECONDS) as response:
        return response.read().decode("utf-8-sig", "replace")


def settlement_dates(text: str) -> tuple[str, ...]:
    """FINRA public partition list → settlement dates, newest first.  A body without
    ``availablePartitions`` is a contract break (``ValueError``), not "no dates"."""
    body = json.loads(text)
    if not isinstance(body, dict) or not isinstance(body.get("availablePartitions"), list):
        raise ValueError("FINRA partition list has no availablePartitions")
    dates = set()
    for item in body["availablePartitions"]:
        values = item.get("partitions") if isinstance(item, dict) else None
        day = _date(values[0], "iso") if isinstance(values, list) and values else None
        if day is not None:
            dates.add(day)
    return tuple(sorted(dates, reverse=True))


class FinraShortClient:
    """Fixed-host, read-only FINRA client.  It has no account or trading capability."""

    def __init__(
        self, *, fetch_fn: FetchFn | None = None, files: int = _SHORT_INTEREST_FILES
    ) -> None:
        self._fetch = fetch_fn or _fetch_text
        self._shared_cache = fetch_fn is None
        self._files = max(1, int(files))
        self._posted: dict[str, str] | None = None

    def _settlement_file(self, day: str) -> str | None:
        url = _SHORT_INTEREST_FILE_URL.format(date=day.replace("-", ""))
        if self._shared_cache and url in _FILE_CACHE:
            return _FILE_CACHE[url]
        try:
            text = self._fetch(url, None)
        except urllib.error.HTTPError as exc:
            if exc.code in (403, 404):
                return None  # listed, not posted yet
            raise
        if self._shared_cache:
            while len(_FILE_CACHE) >= _FILE_CACHE_MAX:
                _FILE_CACHE.pop(next(iter(_FILE_CACHE)))
            _FILE_CACHE[url] = text
        return text

    def _short_interest_files(self) -> dict[str, str]:
        if self._posted is None:
            posted: dict[str, str] = {}
            for day in settlement_dates(self._fetch(_SHORT_INTEREST_PARTITIONS_URL, None)):
                text = self._settlement_file(day)
                if text is not None:
                    posted[day] = text
                if len(posted) >= self._files:
                    break
            self._posted = posted
        return self._posted

    def fetch_short_interest(self, symbol: str) -> tuple[FinraShortInterestRow, ...]:
        target = str(symbol or "").strip().upper()
        rows: dict[str, FinraShortInterestRow] = {}
        for text in self._short_interest_files().values():
            for row in parse_consolidated_short_interest(text, symbol=target):
                rows[row.settlement_date] = row
        return tuple(rows[key] for key in sorted(rows))

    def fetch_regsho(self, symbol: str, trading_date: str) -> tuple[FinraRegShoRow, ...]:
        compact = str(trading_date or "").replace("-", "")
        if _date(compact, "compact") is None:
            raise ValueError("trading_date must be YYYY-MM-DD or YYYYMMDD")
        return parse_regsho_daily(
            self._fetch(_REGSHO_URL.format(date=compact), None), symbol=symbol
        )

    def fetch_regsho_all(self, trading_date: str) -> dict[str, FinraRegShoRow]:
        """그 날짜 CNMS 파일 전체(전 심볼) — 한 번 받아 한 번 훑는다."""
        return parse_regsho_daily_all(self._fetch(regsho_daily_url(trading_date), None))


__all__ = [
    "FinraRegShoRow",
    "FinraShortClient",
    "FinraShortInterestRow",
    "parse_consolidated_short_interest",
    "parse_regsho_daily",
    "parse_regsho_daily_all",
    "regsho_daily_url",
    "settlement_dates",
]
