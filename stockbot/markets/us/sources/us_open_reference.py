"""US sector, market cap and listing master from sources whose terms allow the use (T4.12).

Replaces two terms-barred sources of trading inputs (``docs/research/2026-10-18-source-terms-addendum.md``):

* the Nasdaq.com screener (``us_sector_provider``, C6 FORBIDDEN: "any process, whether automated or
  manual, to capture data … from the Service") — the sector and the market cap behind the runner's
  §3-3 grade, the universe gate's 3억 USD floor, the monthly universe build and the atlas;
* the nasdaqtrader.com symbol directory (``nasdaq_universe``, FORBIDDEN beyond "one unaltered
  permanent copy … for personal and non-commercial use") — the listing master
  (``us_universe_master.v1``) the universe build reads its candidates from.

What replaces them, field by field (every value carries its source and its as-of; a value no
allowed source states is unknown with its cause, never a guess):

| field | source | rule |
|---|---|---|
| sector | SEC EDGAR submissions ``sic`` (analysis lake ``sec_filers.v1``, ``stock-filings sec-filings``) | the declared table ``config/us_sic_sector.v1.json`` (:class:`SicTable`) → the atlas sector's ``us_sector`` label verbatim; the filer's latest read knowable at the cutoff |
| industry | the same read's ``sicDescription`` | verbatim — the atlas ``us_industries`` labels are the screener's own and are not reproduced |
| share count | SEC XBRL (analysis lake ``sec_facts.v1``, ``stock-filings sec-facts``): the cover page's ``dei:EntityCommonStockSharesOutstanding`` | :class:`ShareCounts` — the newest cover count dated within :data:`SHARES_MAX_AGE_DAYS`; a filer with none (a multi-class filer's cover count is per class, which ``companyfacts`` drops) falls back to the diluted weighted average the analysis lake already holds, **only** when ``NetIncomeLoss ÷ EarningsPerShareDiluted`` of the same period in ``sec_facts.v1`` agrees within :data:`WAVG_CHECK_TOLERANCE` (the measured 2026-10-18 counts carry 1000× scale defects: NTNX, IOVA, LOAR, GERN) |
| market cap | the count × the KIS daily close (canonical ``bars`` ``tf=D1``, ``kis_overseas_dailyprice``, PIT) | :func:`cap_readings` — the company count × the listing's close of one session (the screener's convention for share classes, measured 2026-10-17: GOOGL 4.27T = GOOG 4.22T × their prices) |
| listing master | KIS public overseas masters (``nas/nys/ams mst.cod``, terms A10) | security type 2 (stock), :func:`non_common_kind` on the KIS English name, a listing whose KIS bars stopped or that nothing else confirms dropped; exchange = the KIS venue file |
| CIK | SEC ``company_tickers.json`` (``us_cik_map.json``) | ``.`` → ``-`` for class shares |

Gaps, by cause (none is filled):

* ``SEC_FILER_NOT_READ`` — the filer's submissions were not read by the cutoff (the sector).
* ``SEC_CIK_UNKNOWN`` — SEC lists no CIK for the ticker.
* ``SIC_NOT_STATED`` / ``SIC_UNMAPPED:<sic>`` — SEC states no code / the table places it nowhere.
* ``SEC_FACTS_NOT_READ`` — ``sec_facts.v1`` holds no read at the cutoff (the dataset absent).
* ``SEC_SHARES_NOT_READ`` / ``SEC_SHARES_STALE:<as_of>`` — no count, or none dated within the window.
* ``SEC_WAVG_UNCHECKED`` / ``SEC_WAVG_INCONSISTENT:<ratio>`` — only a weighted average, which the
  filer's own NI ÷ EPS cannot confirm (no such pair, an EPS under 5 cents) or contradicts.
* ``SPLIT_SUSPECTED:<session>`` — a close-to-close jump of :data:`SPLIT_JUMP_RATIO`× or more after the
  count's date (a split or reverse split the count predates — CXAI ×49 measured; a real move of that
  size is left unknown too).
* ``KIS_CLOSE_MISSING:<session>`` — no knowable KIS close of the session.
* ``MULTI_CLASS_UNIT_UNKNOWN`` — one CIK, several listings whose closes differ more than
  :data:`CLASS_PRICE_RATIO_MAX`× (BRK.A/BRK.B): which class the company count is in is not stated.
* ``ADR_RATIO_UNKNOWN`` — a depositary listing whose shares-per-ADS the KIS name does not state.
* Exchange: the KIS ``ams`` file carries NYSE American, NYSE Arca, Cboe BZX and Texas listings alike
  (measured 2026-10-17: TXSE 7, ARCA 3, BATS 1 of the old master's names sit in it) —
  ``exchange = AMEX`` there, which is what KIS addresses them by (``KIS_EXCD_MAP`` AMEX/TXSE → AMS).
  KIS states no test-issue flag. A closed-end fund or BDC whose KIS name does not say so (ARCC,
  PSEC) is not told from a common stock (the directory's ``Closed End Fund`` descriptor is gone).
* Delisting: the KIS masters keep a delisted name for weeks (measured 2026-10-17: WBD, PSKY, QRVO —
  last KIS bar 10-05/10-06, absent from the directory). The master drops a listing whose bars stopped
  :data:`STALE_SESSIONS` sessions before the latest and one with no bar and no SEC ticker; the
  allowed positive source, KIS rights ``DELIST`` events (``kis_us_rights`` →
  ``corporate_actions``), is keyed by the symbol master's id and is not read here.

No network, no clock: the callers pass the documents and the lake roots; the lake is read through
``CURRENT`` → the manifest it names → the files it lists, column-projected (``stock_lake::layout``).
"""

from __future__ import annotations

import json
import math
import re
from collections import defaultdict
from collections.abc import Iterable, Iterator, Mapping, Sequence
from dataclasses import dataclass, field
from datetime import UTC, date, datetime, timedelta
from pathlib import Path
from typing import Any
from zoneinfo import ZoneInfo

ET = ZoneInfo("America/New_York")
NS = 1_000_000_000

#: The US reference switch as the Python jobs read it (T4.12) — the mirror of stock-host
#: ``derive_reference::US_SECTOR_SOURCE`` / ``US_CAP_SOURCE`` and stock-analysis ``compute::US_CAP_SOURCE``,
#: flipped by the same switch commit: ``"nasdaq"`` = the NASDAQ screener and the nasdaqtrader directory,
#: ``"open"`` = this module's sources. The jobs' ``--us-reference`` / ``--us-master`` default to it.
US_REFERENCE = "nasdaq"


def us_reference_is_open() -> bool:
    return US_REFERENCE == "open"


def us_master_default() -> str:
    """``symbol_dictionary --us-master``'s default under the switch."""
    return "kis" if us_reference_is_open() else "nasdaqtrader"


def identity_source() -> str:
    """The company analysis identity's evidence source under the switch (the reference rows it names)."""
    if us_reference_is_open():
        return "kis_overseas_master+sec_sic_sector+sec_shares_kis_close"
    return "nasdaq_symbol_directory+nasdaq_screener"

#: ``instrument_reference`` source ids this module's rows carry.
SRC_SECTOR = "sec_sic_sector"
SRC_CAP = "sec_shares_kis_close"
#: The analysis lake's SEC weighted-average rows (``analysis_universe.us_collect`` stages them).
WAVG_SOURCES = ("sec_companyfacts_book", "sec_facts_compact")
#: The KIS daily bars' source id (canonical ``bars``).
KIS_DAILY_SOURCE = "kis_overseas_dailyprice"

SIC_TABLE_SCHEMA = "us_sic_sector.v1"
SIC_TABLE_FILE = Path("config") / "us_sic_sector.v1.json"
TAXONOMY_FILE = Path("config") / "atlas_taxonomy.v1.json"

MASTER_SCHEMA = "us_universe_master.v1"
MASTER_SOURCE = "kis_overseas_master"
MASTER_FILTER_REVISION = "kis_common_stock.v1"
ETP_FILTER_REVISION = "kis_security_type_3.v1"

#: A share count dated more than this before the session is not multiplied [U]: a 10-Q cover page
#: lands within 45 days of a quarter's end and a 10-K within 90, so a filer reporting on time is
#: never more than about 182 days behind (a quarter plus the longer lag); 200 leaves a fortnight.
SHARES_MAX_AGE_DAYS = 200
#: A weighted average is used only within this of the filer's NI ÷ diluted EPS of the period [U].
WAVG_CHECK_TOLERANCE = 0.10
#: An EPS under this (USD) is too coarse for the check (a cent of rounding is ≥ 20 %) [U].
WAVG_CHECK_MIN_EPS = 0.05
#: Two listings of one CIK whose closes differ more than this are two units of account [U]
#: (GOOG/GOOGL 1.01×, FOX/FOXA 1.12×, NWS/NWSA 1.09×; BRK.A/BRK.B 1,500×).
CLASS_PRICE_RATIO_MAX = 2.0
#: A close-to-close move of this or more after the count's date is a split the count predates [U].
SPLIT_JUMP_RATIO = 1.8
#: A listing whose KIS bars stopped this many market sessions before the latest is stale [U]
#: (two weeks: a trading halt is shorter, a delisting is permanent).
STALE_SESSIONS = 10
#: Months of daily bars a cap reads (the count's window back from the session).
CAP_BAR_MONTHS = SHARES_MAX_AGE_DAYS // 30 + 2

BASIS_OUTSTANDING = "SEC_COMMON_OUTSTANDING"
BASIS_WAVG = "SEC_DILUTED_WAVG"

CAUSE_FILER_NOT_READ = "SEC_FILER_NOT_READ"  # stock_analysis::sec_filings::CAUSE_NOT_READ
CAUSE_CIK_UNKNOWN = "SEC_CIK_UNKNOWN"
CAUSE_SIC_NOT_STATED = "SIC_NOT_STATED"
CAUSE_SIC_UNMAPPED = "SIC_UNMAPPED"
CAUSE_FACTS_NOT_READ = "SEC_FACTS_NOT_READ"
CAUSE_SHARES_NOT_READ = "SEC_SHARES_NOT_READ"
CAUSE_SHARES_STALE = "SEC_SHARES_STALE"
CAUSE_WAVG_UNCHECKED = "SEC_WAVG_UNCHECKED"
CAUSE_WAVG_INCONSISTENT = "SEC_WAVG_INCONSISTENT"
CAUSE_SPLIT = "SPLIT_SUSPECTED"
CAUSE_CLOSE_MISSING = "KIS_CLOSE_MISSING"
CAUSE_MULTI_CLASS = "MULTI_CLASS_UNIT_UNKNOWN"
CAUSE_ADR_RATIO = "ADR_RATIO_UNKNOWN"

DEI_SHARES = "EntityCommonStockSharesOutstanding"  # stock_analysis::sec_facts::DEI_SHARES
NI_TAG = "NetIncomeLoss"
EPS_TAGS = ("EarningsPerShareDiluted", "EarningsPerShareBasicAndDiluted")

_KIS_VENUES = {"NASDAQ", "NYSE", "AMEX"}


class OpenReferenceError(ValueError):
    """An input that is not what the contract says (a table, a document, a lake partition)."""


# ── the SIC → sector table ──────────────────────────────────────────────────────────────────


@dataclass(frozen=True)
class SicTable:
    """``config/us_sic_sector.v1.json``: SIC code ranges → atlas sector ids (narrowest wins)."""

    version: str
    review_state: str
    #: ``(from, to, sector id)``, inclusive, by width then start.
    ranges: tuple[tuple[int, int, str], ...]
    #: Atlas sector id → its ``us_sector`` label.
    labels: Mapping[str, str]

    def resolve(self, sic: str | None) -> tuple[str | None, str | None]:
        """``(sector id, None)`` or ``(None, cause)``."""
        text = str(sic or "").strip()
        if not text or text.strip("0") == "":
            return None, CAUSE_SIC_NOT_STATED
        if not text.isdigit() or len(text) > 4:
            return None, f"{CAUSE_SIC_UNMAPPED}:{text}"
        code = int(text)
        for low, high, sector in self.ranges:  # narrowest first
            if low <= code <= high:
                return sector, None
        return None, f"{CAUSE_SIC_UNMAPPED}:{text.zfill(4)}"

    def label(self, sector_id: str) -> str:
        return self.labels[sector_id]


def load_sic_table(path: Path, taxonomy_path: Path) -> SicTable:
    """Read and check the table: the schema, four-digit codes, every sector an atlas id, and ranges
    that either nest or stay apart (a partial overlap or the same range twice would make the
    narrowest range ambiguous) — refused whole otherwise."""
    try:
        doc = json.loads(path.read_text(encoding="utf-8"))
        taxonomy = json.loads(taxonomy_path.read_text(encoding="utf-8"))
    except (OSError, ValueError) as exc:
        raise OpenReferenceError(f"SIC table or taxonomy unreadable: {exc}") from exc
    if not isinstance(doc, dict) or doc.get("schema") != SIC_TABLE_SCHEMA:
        raise OpenReferenceError(f"{path}: schema is not {SIC_TABLE_SCHEMA}")
    labels = {
        str(s["id"]): str(s["us_sector"])
        for s in taxonomy.get("sectors") or []
        if isinstance(s, dict) and s.get("id") and s.get("us_sector")
    }
    if not labels:
        raise OpenReferenceError(f"{taxonomy_path}: no sectors with a us_sector label")
    ranges: list[tuple[int, int, str]] = []
    for item in doc.get("ranges") or []:
        low, high, sector = str(item.get("from", "")), str(item.get("to", "")), str(item.get("sector", ""))
        if not (re.fullmatch(r"\d{4}", low) and re.fullmatch(r"\d{4}", high)) or int(low) > int(high):
            raise OpenReferenceError(f"{path}: range {low}..{high} is not two ordered four-digit codes")
        if sector not in labels:
            raise OpenReferenceError(f"{path}: range {low}..{high} names sector {sector!r}, not an atlas id")
        ranges.append((int(low), int(high), sector))
    if not ranges:
        raise OpenReferenceError(f"{path}: no ranges")
    for i, (a_low, a_high, _) in enumerate(ranges):
        for b_low, b_high, _ in ranges[i + 1:]:
            if (a_low, a_high) == (b_low, b_high):
                raise OpenReferenceError(f"{path}: range {a_low:04d}..{a_high:04d} twice")
            apart = a_high < b_low or b_high < a_low
            nested = (a_low <= b_low and b_high <= a_high) or (b_low <= a_low and a_high <= b_high)
            if not (apart or nested):
                raise OpenReferenceError(
                    f"{path}: ranges {a_low:04d}..{a_high:04d} and {b_low:04d}..{b_high:04d} overlap without nesting"
                )
    ranges.sort(key=lambda r: (r[1] - r[0], r[0]))
    review = doc.get("review") if isinstance(doc.get("review"), dict) else {}
    return SicTable(
        version=str(doc.get("version") or ""),
        review_state=str(review.get("state") or "UNKNOWN"),
        ranges=tuple(ranges),
        labels=labels,
    )


# ── the lake (CURRENT → manifest → files) ───────────────────────────────────────────────────


def partition_files(partition: Path) -> list[Path] | None:
    """The files of a partition's ``CURRENT`` generation, as its manifest lists them; ``None`` when
    the partition has no ``CURRENT`` (never written). A manifest that does not name its
    generation's files is refused."""
    current = partition / "CURRENT"
    if not current.is_file():
        return None
    text = current.read_text(encoding="utf-8").strip()
    if not text.isdigit():
        raise OpenReferenceError(f"{current}: {text!r} is not a generation")
    generation = int(text)
    manifest_path = partition / "_manifests" / f"gen-{generation:010d}.json"
    try:
        manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
    except (OSError, ValueError) as exc:
        raise OpenReferenceError(f"{manifest_path}: {exc}") from exc
    files = manifest.get("files") if isinstance(manifest, dict) else None
    if not isinstance(files, list):
        raise OpenReferenceError(f"{manifest_path}: no files list")
    out = []
    for item in files:
        name = str((item or {}).get("path") or "")
        if not name or "/" in name or "\\" in name or name.startswith("."):
            raise OpenReferenceError(f"{manifest_path}: file entry {name!r}")
        out.append(partition / f"gen-{generation}" / name)
    return out


def read_partition(partition: Path, columns: Sequence[str]) -> Any | None:
    """A partition's current rows, only ``columns`` (a ``pyarrow.Table``), or ``None``."""
    import pyarrow as pa
    import pyarrow.parquet as pq

    files = partition_files(partition)
    if files is None:
        return None
    # File by file: a hive directory name (market=US) read as a column would clash with the
    # file's own market column.
    tables = [pq.ParquetFile(path).read(columns=list(columns)) for path in files]
    if not tables:
        return None
    return pa.concat_tables(tables)


def _buckets(root: Path) -> list[Path]:
    if not root.is_dir():
        return []
    return sorted(p for p in root.iterdir() if p.is_dir() and p.name.startswith("bucket="))


def _pa_strings(values: Sequence[str]) -> Any:
    import pyarrow as pa

    return pa.array(list(values), type=pa.string())


def _day(ns: int) -> date:
    return datetime.fromtimestamp(ns / NS, UTC).astimezone(ET).date()


def _date32(value: Any) -> str | None:
    if value is None:
        return None
    if isinstance(value, (date, datetime)):
        return value.isoformat()[:10]
    return (date(1970, 1, 1) + timedelta(days=int(value))).isoformat()


# ── sector: SEC SIC ─────────────────────────────────────────────────────────────────────────


@dataclass(frozen=True)
class FilerRead:
    """One ``sec_filers.v1`` read, the fields this module uses."""

    cik: int
    read_at_ns: int
    sic: str | None
    sic_description: str | None
    exchanges: tuple[str, ...] = ()
    tickers: tuple[str, ...] = ()


FILER_COLUMNS = ("cik", "read_at_ns", "sic", "sic_description", "exchanges", "tickers")


def latest_filer_reads(analysis_root: Path, cutoff_ns: int) -> dict[int, FilerRead]:
    """Each CIK's latest ``sec_filers`` read with ``read_at_ns <= cutoff_ns`` (the read is the PIT
    instant: before a filer's first read nothing is known of it). Every bucket of
    ``sec_filers/market=US``; an absent dataset is an empty answer (the callers state
    ``SEC_FILER_NOT_READ`` per instrument)."""
    out: dict[int, FilerRead] = {}
    for partition in _buckets(analysis_root / "sec_filers" / "market=US"):
        table = read_partition(partition, FILER_COLUMNS)
        if table is None:
            continue
        rows = table.to_pydict()
        for i, cik in enumerate(rows["cik"]):
            read_at = int(rows["read_at_ns"][i])
            if read_at > cutoff_ns:
                continue
            held = out.get(int(cik))
            if held is not None and held.read_at_ns >= read_at:
                continue
            out[int(cik)] = FilerRead(
                cik=int(cik),
                read_at_ns=read_at,
                sic=rows["sic"][i],
                sic_description=rows["sic_description"][i],
                exchanges=tuple(rows["exchanges"][i] or ()),
                tickers=tuple(rows["tickers"][i] or ()),
            )
    return out


@dataclass(frozen=True)
class SectorReading:
    symbol: str
    cik: int | None
    sector_id: str | None
    sector: str | None
    sic: str | None
    sic_description: str | None
    read_at_ns: int | None
    cause: str | None


def sector_readings(
    symbols: Iterable[str],
    cik_of: Mapping[str, int],
    filers: Mapping[int, FilerRead],
    table: SicTable,
) -> dict[str, SectorReading]:
    """Each symbol's sector from its filer's latest read (module doc); a symbol without one is a
    reading with the cause, never a sector."""
    out: dict[str, SectorReading] = {}
    for symbol in symbols:
        cik = cik_of.get(symbol)
        if cik is None:
            out[symbol] = SectorReading(symbol, None, None, None, None, None, None, CAUSE_CIK_UNKNOWN)
            continue
        read = filers.get(cik)
        if read is None:
            out[symbol] = SectorReading(symbol, cik, None, None, None, None, None, CAUSE_FILER_NOT_READ)
            continue
        sector_id, cause = table.resolve(read.sic)
        out[symbol] = SectorReading(
            symbol=symbol,
            cik=cik,
            sector_id=sector_id,
            sector=table.label(sector_id) if sector_id else None,
            sic=(read.sic or "").strip() or None,
            sic_description=(read.sic_description or "").strip() or None,
            read_at_ns=read.read_at_ns,
            cause=cause,
        )
    return out


# ── prices: KIS daily closes ────────────────────────────────────────────────────────────────


@dataclass(frozen=True)
class Close:
    """One session's KIS close as knowable at a cutoff (the highest revision by then)."""

    session: str  # YYYY-MM-DD, America/New_York
    close: float
    available_at_ns: int
    revision: int


BAR_COLUMNS = ("instrument_id", "ts_ns", "close", "price_scale", "pit_available_at_ns", "quality", "source_id", "revision")


def _months_back(day: date, months: int) -> list[str]:
    out = []
    year, month = day.year, day.month
    for _ in range(months):
        out.append(f"{year:04d}-{month:02d}")
        month -= 1
        if month == 0:
            year, month = year - 1, 12
    return out


class SymbolCloses(Mapping[str, Close]):
    """One symbol's closes in a :class:`ClosePanel`, by session (``YYYY-MM-DD``), ascending."""

    def __init__(self, panel: ClosePanel, start: int, stop: int) -> None:
        self._panel, self._start, self._stop = panel, start, stop

    def _find(self, session: str) -> int | None:
        import numpy as np

        days = self._panel.day[self._start:self._stop]
        target = _ordinal(session)
        i = int(np.searchsorted(days, target))
        return self._start + i if i < len(days) and int(days[i]) == target else None

    def __getitem__(self, session: str) -> Close:
        i = self._find(session)
        if i is None:
            raise KeyError(session)
        return self._panel.close_at(i)

    def __iter__(self) -> Iterator[str]:
        return (_iso_day(int(d)) for d in self._panel.day[self._start:self._stop])

    def __len__(self) -> int:
        return self._stop - self._start

    def last_session(self) -> str | None:
        return _iso_day(int(self._panel.day[self._stop - 1])) if self._stop > self._start else None

    def jump_after(self, since: str, session: str, ratio: float) -> str | None:
        """The first session after ``since`` and through ``session`` whose close moved ``ratio``× or
        more from the previous known close (:func:`split_after`)."""
        import numpy as np

        days = self._panel.day[self._start:self._stop]
        closes = self._panel.close[self._start:self._stop]
        upto = int(np.searchsorted(days, _ordinal(session), side="right"))
        if upto < 2:
            return None
        moves = closes[1:upto] / closes[: upto - 1]
        hit = np.nonzero((days[1:upto] > _ordinal(since)) & ((moves >= ratio) | (moves <= 1.0 / ratio)))[0]
        return _iso_day(int(days[1:upto][hit[0]])) if len(hit) else None


class ClosePanel(Mapping[str, SymbolCloses]):
    """``symbol → session → Close`` in columns (one array per field, rows grouped by symbol, then
    session): 8 months of the US market are ~0.9 M closes, which as Python objects hold ~400 MB
    (measured 2026-10-18)."""

    def __init__(self, symbols: Sequence[str], starts: Any, day: Any, close: Any, available: Any, revision: Any) -> None:
        self.symbols = list(symbols)
        self._index = {symbol: i for i, symbol in enumerate(self.symbols)}
        self.starts, self.day, self.close, self.available, self.revision = starts, day, close, available, revision

    def __getitem__(self, symbol: str) -> SymbolCloses:
        i = self._index[symbol]
        return SymbolCloses(self, int(self.starts[i]), int(self.starts[i + 1]))

    def __iter__(self) -> Iterator[str]:
        return iter(self.symbols)

    def __len__(self) -> int:
        return len(self.symbols)

    def close_at(self, i: int) -> Close:
        return Close(_iso_day(int(self.day[i])), float(self.close[i]), int(self.available[i]), int(self.revision[i]))

    def market_sessions(self) -> list[str]:
        import numpy as np

        if not len(self.day):
            return []
        days, counts = np.unique(self.day, return_counts=True)
        best = int(counts.max())
        return [_iso_day(int(d)) for d, n in zip(days, counts, strict=True) if int(n) * 2 >= best]

    @classmethod
    def build(cls, symbol: Sequence[str], day: Any, close: Any, available: Any, revision: Any) -> ClosePanel:
        """From row arrays: invalid closes dropped, then of each (symbol, session) the highest
        ``(revision, available)``."""
        import numpy as np

        names, code = np.unique(np.asarray(symbol, dtype=object), return_inverse=True)
        return cls.build_coded([str(n) for n in names], code.reshape(-1), day, close, available, revision)

    @classmethod
    def build_coded(
        cls, names: Sequence[str], code: Any, day: Any, close: Any, available: Any, revision: Any
    ) -> ClosePanel:
        """:meth:`build` with the symbols as codes into ``names`` (sorted, unique)."""
        import numpy as np

        code = np.asarray(code, dtype=np.int32)
        day = np.asarray(day, dtype=np.int32)
        close = np.asarray(close, dtype=np.float64)
        available = np.asarray(available, dtype=np.int64)
        revision = np.asarray(revision, dtype=np.int64)
        valid = np.isfinite(close) & (close > 0)
        code, day, close, available, revision = code[valid], day[valid], close[valid], available[valid], revision[valid]
        order = np.lexsort((available, revision, day, code))
        code, day, close, available, revision = code[order], day[order], close[order], available[order], revision[order]
        last = np.ones(len(code), dtype=bool)
        if len(code) > 1:
            last[:-1] = (code[1:] != code[:-1]) | (day[1:] != day[:-1])
        code, day, close, available, revision = code[last], day[last], close[last], available[last], revision[last]
        starts = np.searchsorted(code, np.arange(len(names) + 1))
        return cls(list(names), starts, day, close, available, revision)

    @classmethod
    def from_mapping(cls, closes: Mapping[str, Mapping[str, Close]]) -> ClosePanel:
        rows = [(s, _ordinal(c.session), c.close, c.available_at_ns, c.revision) for s, by in closes.items() for c in by.values()]
        if not rows:
            return cls.build([], [], [], [], [])
        symbol, day, close, available, revision = (list(col) for col in zip(*rows, strict=True))
        return cls.build(symbol, day, close, available, revision)


_EPOCH = date(1970, 1, 1)


def _ordinal(session: str) -> int:
    return (date.fromisoformat(session) - _EPOCH).days


def _iso_day(days: int) -> str:
    return (_EPOCH + timedelta(days=days)).isoformat()


def kis_closes(
    canonical_root: Path,
    cutoff_ns: int,
    *,
    months: int = CAP_BAR_MONTHS,
) -> ClosePanel:
    """The canonical lake's US daily KIS closes of the last ``months`` month partitions ending at the
    cutoff's month: the rows of ``source_id`` :data:`KIS_DAILY_SOURCE` (the routine collector, raw
    prices, ``MODP=0``) of quality HEALTHY or DEGRADED, knowable by ``cutoff_ns``
    (``pit_available_at_ns``), of each session the highest revision then (a bar re-collected after
    the close replaces the intraday one). A bar's session = its label's America/New_York date."""
    import numpy as np
    import pyarrow as pa
    import pyarrow.compute as pc

    base = canonical_root / "bars" / "market=US" / "tf=D1"
    kept = []
    for period in _months_back(_day(cutoff_ns), months):
        table = read_partition(base / f"period={period}", BAR_COLUMNS)
        if table is None:
            continue
        mask = pc.and_(
            pc.less_equal(table["pit_available_at_ns"], cutoff_ns),
            pc.equal(table["source_id"], KIS_DAILY_SOURCE),
        )
        mask = pc.and_(mask, pc.is_in(table["quality"], value_set=_pa_strings(["HEALTHY", "DEGRADED"])))
        kept.append(table.filter(mask).select(["instrument_id", "ts_ns", "close", "price_scale", "pit_available_at_ns", "revision"]))
    if not kept:
        return ClosePanel.build([], [], [], [], [])
    table = pa.concat_tables(kept).combine_chunks()
    del kept
    # The symbols as codes: a sorted dictionary of the ~6,000 names, no per-row Python string.
    names = pc.unique(table["instrument_id"]).sort()
    code = pc.index_in(table["instrument_id"], value_set=names).to_numpy()
    ts = table["ts_ns"].to_numpy()
    labels = np.unique(ts)
    label_day = np.array([(_day(int(t)) - _EPOCH).days for t in labels], dtype=np.int32)
    day = label_day[np.searchsorted(labels, ts)]
    scale = np.power(10.0, table["price_scale"].to_numpy().astype(np.float64))
    close = table["close"].to_numpy().astype(np.float64) / scale
    panel = ClosePanel.build_coded(
        names.to_pylist(), code, day, close, table["pit_available_at_ns"].to_numpy(), table["revision"].to_numpy(),
    )
    del table
    pa.default_memory_pool().release_unused()
    return panel


def _panel(closes: Mapping[str, Mapping[str, Close]] | ClosePanel) -> ClosePanel:
    return closes if isinstance(closes, ClosePanel) else ClosePanel.from_mapping(closes)


def market_sessions(closes: Mapping[str, Mapping[str, Close]] | ClosePanel) -> list[str]:
    """The sessions whose close count is at least half the best-covered session's, ascending (a
    session the collection has not finished is not a market session here — ``us_universe``'s
    as-of rule)."""
    return _panel(closes).market_sessions()


def latest_session(closes: Mapping[str, Mapping[str, Close]] | ClosePanel, *, before: str | None = None) -> str | None:
    """The latest market session (:func:`market_sessions`), optionally before ``before``."""
    sessions = [s for s in market_sessions(closes) if before is None or s < before]
    return sessions[-1] if sessions else None


# ── share counts ────────────────────────────────────────────────────────────────────────────


@dataclass(frozen=True)
class SharesFact:
    """One SEC share count: its kind, its own date and when it was knowable."""

    source_id: str
    value: float
    basis: str | None
    as_of: str | None  # the count's own date (YYYY-MM-DD)
    observed: str  # the filing's or the row's date (YYYY-MM-DD)
    knowable_ns: int


SEC_FACTS_COLUMNS = ("instrument_id", "taxonomy", "tag", "unit", "period_start", "period_end", "value", "filed", "fetched_at_ns")


@dataclass
class ShareCounts:
    """What a cap's count is chosen from (module doc): ``dei`` cover counts, the analysis lake's
    weighted averages, and each instrument's NI ÷ diluted EPS by period end (the longest period
    ending there). ``facts_read`` = ``sec_facts.v1`` had a read by the cutoff."""

    dei: dict[str, list[SharesFact]] = field(default_factory=dict)
    wavg: dict[str, list[SharesFact]] = field(default_factory=dict)
    implied: dict[str, dict[str, float]] = field(default_factory=dict)
    facts_read: bool = False

    def pick(self, symbol: str, session: str) -> tuple[SharesFact | None, str | None]:
        """The count a cap multiplies, or ``(None, cause)``."""
        if not self.facts_read:
            return None, CAUSE_FACTS_NOT_READ
        floor = (date.fromisoformat(session) - timedelta(days=SHARES_MAX_AGE_DAYS)).isoformat()

        def fresh(facts: Sequence[SharesFact]) -> list[SharesFact]:
            return [f for f in facts if f.as_of and floor <= f.as_of <= session]

        dei = fresh(self.dei.get(symbol) or ())
        if dei:
            return max(dei, key=lambda f: (f.as_of, f.observed, f.knowable_ns)), None
        wavg = fresh(f for f in self.wavg.get(symbol) or () if f.basis == BASIS_WAVG)
        if wavg:
            best = max(wavg, key=lambda f: (f.as_of, f.observed, f.knowable_ns))
            implied = (self.implied.get(symbol) or {}).get(best.as_of or "")
            if implied is None:
                return None, CAUSE_WAVG_UNCHECKED
            ratio = best.value / implied
            if abs(ratio - 1.0) > WAVG_CHECK_TOLERANCE:
                return None, f"{CAUSE_WAVG_INCONSISTENT}:{ratio:.4g}"
            return best, None
        stated = [f.as_of for f in (*(self.dei.get(symbol) or ()), *(self.wavg.get(symbol) or ())) if f.as_of]
        if stated:
            return None, f"{CAUSE_SHARES_STALE}:{max(stated)}"
        return None, CAUSE_SHARES_NOT_READ


def sec_facts_counts(analysis_root: Path, cutoff_ns: int, counts: ShareCounts | None = None) -> ShareCounts:
    """Fill ``dei`` and ``implied`` from ``sec_facts.v1`` (``sec_facts/market=US/bucket=NN``): the
    facts fetched by ``cutoff_ns`` and filed by its date. ``facts_read`` is set when any bucket
    holds a fact fetched by then."""
    import pyarrow.compute as pc

    out = counts or ShareCounts()
    cutoff_day = _day(cutoff_ns)
    ni: dict[tuple[str, str, str], tuple[str, float]] = {}
    eps: dict[tuple[str, str, str], tuple[str, float]] = {}
    for partition in _buckets(analysis_root / "sec_facts" / "market=US"):
        table = read_partition(partition, SEC_FACTS_COLUMNS)
        if table is None:
            continue
        table = table.filter(pc.less_equal(table["fetched_at_ns"], cutoff_ns))
        if table.num_rows:
            out.facts_read = True
        wanted = pc.or_(
            pc.and_(pc.equal(table["taxonomy"], "dei"), pc.equal(table["tag"], DEI_SHARES)),
            pc.and_(pc.equal(table["taxonomy"], "us-gaap"), pc.is_in(table["tag"], value_set=_pa_strings([NI_TAG, *EPS_TAGS]))),
        )
        rows = table.filter(wanted).to_pydict()
        for i, symbol in enumerate(rows["instrument_id"]):
            filed = _date32(rows["filed"][i]) or ""
            if filed > cutoff_day.isoformat():
                continue
            value = rows["value"][i]
            if value is None or not math.isfinite(value):
                continue
            end = _date32(rows["period_end"][i]) or ""
            tag, unit = rows["tag"][i], rows["unit"][i]
            if tag == DEI_SHARES:
                if unit != "shares" or value <= 0:
                    continue
                out.dei.setdefault(symbol, []).append(SharesFact(
                    source_id="sec_facts.dei", value=float(value), basis=BASIS_OUTSTANDING, as_of=end,
                    observed=filed, knowable_ns=int(rows["fetched_at_ns"][i]),
                ))
                continue
            key = (symbol, _date32(rows["period_start"][i]) or "", end)
            book = ni if tag == NI_TAG else eps
            if tag != NI_TAG and unit != "USD/shares":
                continue
            if tag == NI_TAG and unit != "USD":
                continue
            held = book.get(key)
            if held is None or filed >= held[0]:
                book[key] = (filed, float(value))
    longest: dict[tuple[str, str], tuple[str, float]] = {}
    for (symbol, start, end), (_, income) in ni.items():
        per_share = eps.get((symbol, start, end))
        if per_share is None or abs(per_share[1]) < WAVG_CHECK_MIN_EPS:
            continue
        implied = income / per_share[1]
        if not (math.isfinite(implied) and implied > 0):
            continue
        held = longest.get((symbol, end))
        if held is None or start < held[0]:  # the longest period ending there (the WAVG pick's)
            longest[(symbol, end)] = (start, implied)
    for (symbol, end), (_, implied) in longest.items():
        out.implied.setdefault(symbol, {})[end] = implied
    return out


def wavg_from_rows(rows: Iterable[Mapping[str, Any]], cutoff_ns: int) -> dict[str, list[SharesFact]]:
    """``symbol → [SharesFact]`` of the reference rows (the lake's or a staging run's) of
    :data:`WAVG_SOURCES` with a declared kind, knowable by ``cutoff_ns``."""
    out: dict[str, list[SharesFact]] = defaultdict(list)
    for row in rows:
        if row.get("source_id") not in WAVG_SOURCES or not row.get("shares_basis"):
            continue
        value = row.get("listed_shares")
        if not isinstance(value, (int, float)) or isinstance(value, bool) or not math.isfinite(value) or value <= 0:
            continue
        knowable = row.get("available_at_ns")
        knowable = int(knowable) if isinstance(knowable, (int, float)) else int(row.get("ingested_at_ns") or 0)
        if knowable > cutoff_ns:
            continue
        out[str(row["instrument_id"])].append(SharesFact(
            source_id=str(row["source_id"]), value=float(value), basis=str(row["shares_basis"]),
            as_of=_iso(row.get("shares_as_of")), observed=_iso(row.get("as_of_date")) or "", knowable_ns=knowable,
        ))
    return dict(out)


def wavg_from_compact_docs(docs: Iterable[Mapping[str, Any]], cutoff_ns: int) -> dict[str, list[SharesFact]]:
    """``symbol → [SharesFact]`` from the ``us_sec_facts.v1`` documents (``us/observe/sec_facts``),
    whose count states its kind and date (the staged ``sec_facts_compact`` row does not carry
    them), knowable from the document's ``fetched_at_utc``."""
    out: dict[str, list[SharesFact]] = defaultdict(list)
    for doc in docs:
        if not isinstance(doc, Mapping) or doc.get("schema") != "us_sec_facts.v1" or not doc.get("shares_basis"):
            continue
        value = doc.get("shares_outstanding")
        if not isinstance(value, (int, float)) or isinstance(value, bool) or not math.isfinite(value) or value <= 0:
            continue
        try:
            knowable = int(datetime.fromisoformat(str(doc.get("fetched_at_utc"))).timestamp() * NS)
        except ValueError:
            continue
        if knowable > cutoff_ns:
            continue
        out[str(doc.get("symbol") or "").upper()].append(SharesFact(
            source_id="sec_facts_compact", value=float(value), basis=str(doc["shares_basis"]),
            as_of=_iso(doc.get("shares_asof")), observed=_iso(doc.get("refresh_date")) or "", knowable_ns=knowable,
        ))
    return dict(out)


def _iso(value: Any) -> str | None:
    if value is None:
        return None
    if isinstance(value, (date, datetime)):
        return value.isoformat()[:10]
    text = str(value).strip()
    if re.fullmatch(r"\d{8}", text):
        return f"{text[:4]}-{text[4:6]}-{text[6:]}"
    if re.fullmatch(r"\d{4}-\d{2}-\d{2}", text[:10]):
        return text[:10]
    return None


# ── market cap ──────────────────────────────────────────────────────────────────────────────


_ADR_RE = re.compile(r"\bADRS?\b|\bADSS?\b|AMERICAN DEP|\bGDRS?\b|DEPOSITARY RECEIPT", re.IGNORECASE)
_ADR_RATIO_RE = re.compile(
    r"\b(?:EACH|EA)?\s*(?:REPR?|REPRESENTING|REPSTG|RP)\s+(\d+(?:\.\d+)?|ONE|TWO|THREE|FOUR|FIVE|SIX|"
    r"EIGHT|TEN|TWENTY)\b",
    re.IGNORECASE,
)
_NUMBER_WORDS = {"ONE": 1, "TWO": 2, "THREE": 3, "FOUR": 4, "FIVE": 5, "SIX": 6, "EIGHT": 8, "TEN": 10, "TWENTY": 20}


def is_depositary(name: str) -> bool:
    """Whether the KIS English name names a depositary receipt (ADR/ADS/GDR)."""
    return bool(_ADR_RE.search(name or ""))


def adr_ratio(name: str) -> float | None:
    """Underlying shares per depositary share as the KIS name states it ("ADS EACH REP 4 ORD SHS" →
    4.0); ``None`` when it does not (the name is cut at 60 characters)."""
    match = _ADR_RATIO_RE.search(name or "")
    if match is None:
        return None
    raw = match.group(1).upper()
    value = float(_NUMBER_WORDS.get(raw, 0) or raw)
    return value if value > 0 else None


@dataclass(frozen=True)
class CapReading:
    symbol: str
    cik: int | None
    session: str
    market_cap_usd: float | None
    close_usd: float | None
    close_available_at_ns: int | None
    shares: float | None
    shares_basis: str | None
    shares_as_of: str | None
    shares_source: str | None
    shares_knowable_ns: int | None
    depositary_ratio: float | None
    cause: str | None


def split_after(closes: SymbolCloses, since: str, session: str) -> str | None:
    """The first session after ``since`` and through ``session`` whose close moved
    :data:`SPLIT_JUMP_RATIO`× or more from the previous known close, or ``None`` (a split the count
    predates; the check reads the KIS bars the lake holds)."""
    return closes.jump_after(since, session, SPLIT_JUMP_RATIO)


def cap_readings(
    symbols: Iterable[str],
    session: str,
    closes: Mapping[str, Mapping[str, Close]] | ClosePanel,
    counts: ShareCounts,
    *,
    cik_of: Mapping[str, int],
    names: Mapping[str, str],
) -> dict[str, CapReading]:
    """Each symbol's market cap as of ``session`` (module doc): the company count × the listing's
    close; a depositary listing divides the count by its stated ratio; a CIK whose listings'
    closes differ more than :data:`CLASS_PRICE_RATIO_MAX`× is unknown for all of them."""
    wanted = list(symbols)
    panel = _panel(closes)
    series = {s: panel.get(s) for s in wanted}
    session_close = {s: (series[s].get(session) if series[s] is not None else None) for s in wanted}
    by_cik: dict[int, list[str]] = defaultdict(list)
    for symbol in wanted:
        cik = cik_of.get(symbol)
        if cik is not None:
            by_cik[cik].append(symbol)
    split_units: set[int] = set()
    for cik, members in by_cik.items():
        prices = [session_close[m].close for m in members if session_close[m] is not None]  # type: ignore[union-attr]
        if len(prices) >= 2 and max(prices) / min(prices) > CLASS_PRICE_RATIO_MAX:
            split_units.add(cik)
    out: dict[str, CapReading] = {}
    for symbol in wanted:
        cik = cik_of.get(symbol)
        close = session_close[symbol]
        fact, cause = counts.pick(symbol, session)
        ratio = None
        if cause is None and close is None:
            cause = f"{CAUSE_CLOSE_MISSING}:{session}"
        if cause is None and fact is not None and series[symbol] is not None:
            jumped = split_after(series[symbol], fact.as_of or session, session)  # type: ignore[arg-type]
            if jumped is not None:
                cause = f"{CAUSE_SPLIT}:{jumped}"
        if cause is None and cik is not None and cik in split_units:
            cause = CAUSE_MULTI_CLASS
        name = names.get(symbol) or ""
        if cause is None and is_depositary(name):
            ratio = adr_ratio(name)
            if ratio is None:
                cause = CAUSE_ADR_RATIO
        cap = None
        if cause is None and fact is not None and close is not None:
            cap = (fact.value / ratio if ratio else fact.value) * close.close
            if not (math.isfinite(cap) and cap > 0):
                cap, cause = None, f"{CAUSE_SHARES_NOT_READ}:non-finite"
        out[symbol] = CapReading(
            symbol=symbol,
            cik=cik,
            session=session,
            market_cap_usd=cap,
            close_usd=close.close if close else None,
            close_available_at_ns=close.available_at_ns if close else None,
            shares=fact.value if fact else None,
            shares_basis=fact.basis if fact else None,
            shares_as_of=fact.as_of if fact else None,
            shares_source=fact.source_id if fact else None,
            shares_knowable_ns=fact.knowable_ns if fact else None,
            depositary_ratio=ratio,
            cause=cause,
        )
    return out


# ── staging rows (``instrument_reference``) ─────────────────────────────────────────────────


def sector_reference_rows(
    readings: Mapping[str, SectorReading], *, as_of_date: str, ingested_at_ns: int
) -> list[dict[str, Any]]:
    """``sec_sic_sector`` rows of the readings with a read (``sector`` null when the table places
    the code nowhere — the source classifies it nowhere); ``available_at_ns`` = the read."""
    from stockbot.analysis import universe_inputs as ui

    rows = []
    for reading in readings.values():
        if reading.read_at_ns is None:
            continue
        rows.append(ui.reference_row(
            symbol=reading.symbol, market="US", as_of_date=as_of_date, source_id=SRC_SECTOR,
            values={"sector": reading.sector, "sector_code": reading.sic,
                    "industry": reading.sic_description, "issuer_code": str(reading.cik)},
            ingested_at_ns=ingested_at_ns, available_at_ns=reading.read_at_ns,
        ))
    return rows


def cap_reference_rows(readings: Mapping[str, CapReading], *, ingested_at_ns: int) -> list[dict[str, Any]]:
    """``sec_shares_kis_close`` rows of the known caps, ``as_of_date`` = the close's session,
    ``available_at_ns`` = the later of the close and the count. The row carries no
    ``listed_shares``: readers that take a count from any source (``nport_models::pick_shares``)
    keep reading the SEC rows the count came from."""
    from stockbot.analysis import universe_inputs as ui

    rows = []
    for reading in readings.values():
        if reading.market_cap_usd is None:
            continue
        rows.append(ui.reference_row(
            symbol=reading.symbol, market="US", as_of_date=reading.session, source_id=SRC_CAP,
            values={"market_cap": reading.market_cap_usd, "currency": "USD",
                    "shares_basis": reading.shares_basis, "shares_as_of": reading.shares_as_of},
            ingested_at_ns=ingested_at_ns,
            available_at_ns=max(reading.close_available_at_ns or 0, reading.shares_knowable_ns or 0) or None,
        ))
    return rows


# ── the listing master: KIS overseas masters ────────────────────────────────────────────────


@dataclass(frozen=True)
class KisListing:
    symbol: str  # dot form (BRK.B)
    name_en: str
    name_ko: str
    venue: str  # NASDAQ · NYSE · AMEX (the KIS file)
    security_type: str  # 2 stock · 3 ETP


def kis_listings_from_names(names: Mapping[str, Any]) -> list[KisListing]:
    """From ``kis_us_symbol_master.load_kis_us_symbol_names`` items (``KisUsSymbolName``)."""
    out = []
    for symbol, item in names.items():
        venue = str(getattr(item, "venue", "") or "")
        if venue not in _KIS_VENUES:
            raise OpenReferenceError(f"KIS listing {symbol}: venue {venue!r}")
        out.append(KisListing(
            symbol=str(symbol).strip().upper(),
            name_en=str(getattr(item, "name_en", "") or "").strip(),
            name_ko=str(getattr(item, "name_ko", "") or "").strip(),
            venue=venue,
            security_type=str(getattr(item, "security_type", "2") or "2"),
        ))
    return out


def kis_listings_from_dictionary(doc: Mapping[str, Any]) -> list[KisListing]:
    """From ``symbol_dictionary.v1`` (its US block is the same KIS read: ``[name_ko, name_en, venue,
    STOCK|ETP]``)."""
    us = ((doc.get("markets") or {}).get("US") or {}) if isinstance(doc, Mapping) else {}
    kinds = {"STOCK": "2", "ETP": "3"}
    out = []
    for symbol, row in (us.get("rows") or {}).items():
        if not isinstance(row, list) or len(row) < 4 or row[3] not in kinds or row[2] not in _KIS_VENUES:
            continue
        out.append(KisListing(str(symbol).upper(), str(row[1] or ""), str(row[0] or ""), str(row[2]), kinds[row[3]]))
    return out


# Non-common listings by the KIS English name (upper case, cut at 60 characters). Checked in this
# order; the first kind that matches is the drop reason (``dropped_<kind>``). A depositary receipt
# (an ADR of a foreign company's preferred class, units or series shares) is that company's listed
# equity here, as in ``nasdaq_universe`` v4: only the warrant and when-issued rules read it.
_SUFFIX_UNIT_RE = re.compile(r"\.(?:U|UN|UT)$")
_SUFFIX_WARRANT_RE = re.compile(r"\.(?:W|WS|WT|WI)$")
_SUFFIX_RIGHT_RE = re.compile(r"\.(?:R|RT)$")
#: A NASDAQ five-letter symbol's fifth letter (the exchange's published suffix convention):
#: U units, W warrants, R rights — read only when the four-letter base is listed too.
_NASDAQ_FIFTH = {"U": "unit", "W": "warrant", "R": "right"}
#: Units that are the equity itself: a partnership's or a trust's units.
_EQUITY_UNIT_RE = re.compile(r"\bL\.?P\.?\b|\bPARTNERS\b|PARTNERSHIP|\bLLC\b|\bTRUST UNITS?\b|\bTR UNITS?\b")
_KIND_RES: tuple[tuple[str, re.Pattern[str]], ...] = (
    ("when_issued", re.compile(r"\bWHEN[- ]ISSUED\b|\bW/I\b")),
    ("warrant", re.compile(r"C/WTS?\b|\bWTS?\b|\bWARRANTS?\b|\bWRNTS?\b")),
    ("right", re.compile(r"\bRIGHTS?\b|\bRTS\b|\(S/R\b|\bS/R\s")),
    ("unit", re.compile(
        r"\bUNITS?\s*(?:\(|\d|CONS?\b|CONSIST|CONT\b|REP\b|EXP\b|ECH\b|EACH\b|EA\b|OF\b|ONE\b|CL\b|COM\b)|\bUNITS?\s*$"
        r"|\bUTS?\s*\(|\bCL\s+A\s+ORD(?:\s+SHS?)?\s*&|\bORD\s+SHS?\s*&"
        r"|TANGIBLE EQUITY|\bEQUITY UNITS?\b|CORPORATE UNITS?\b"
    )),
    ("structured", re.compile(
        r"\bSTRATS\b|\bCORTS\b|\bPPLUS\b|TRUST CERTIFICATES?|\bTR CERTS?\b|\bCTFS?\b|CORP(?:ORATE)? BACKED"
        r"|\bCAP(?:ITAL)? SECS?\b|\bTR(?:UST)? PRF\b|\bTRUST PREFERRED\b|\bZONES\b"
    )),
    # A company named for the word (PRF Technologies, Preferred Bank) is not matched: the word
    # must not open the name.
    ("preferred", re.compile(
        r"(?<!^)\b(?:PFD|PRF|PRFD|PREF|PREFS|PREFERRED|PREFERENCE)\b|\bPF\s+STK\b|\bCUM\s+PF\b"
        r"|\bDEP(?:OSITARY)?\s+SH(?:S|ARES?)?\b|\bDP\s+SH\b|\bDEP\s+REP\b|\bNON[- ]?CUM(?:ULATIVE)?\b"
        r"|\bCUM(?:ULATIVE)?\s+(?:RED|PERP|PRF|PFD|CNV|PUTTABLE)|\bPERP(?:ETUAL)?\b|\b1/\d+(?:TH|ST|ND|RD)\b"
    )),
    ("debt", re.compile(
        r"(?:\d(?:\.\d+)?\s*%|\bDUE\b|\d{1,2}/\d{1,2}/\d{2,4}).*\b(?:NOTES?|NTS?|SRN|DEBENTURES?|DEBS?|BDS|BONDS?|MTN)\b"
        r"|\b(?:NOTES?|NTS?|SRN|DEBENTURES?|DEBS?|BDS|BONDS?|MTN)\b.*(?:\d(?:\.\d+)?\s*%|\bDUE\b|\d{1,2}/\d{1,2}/\d{2,4})"
        r"|\bSUB(?:ORDINATED)?\s+(?:NOTES?|NTS?|DEBS?)\b|\bSR\s+(?:NOTES?|NTS?)\b|\bJR\s+SUB\b"
    )),
    ("fixed_income", re.compile(r"\d(?:\.\d+)?\s*%")),
)
_FUND_RE = re.compile(r"\bFUNDS?\b|\bFD\b")

#: A closed-end fund or BDC is not a stock of the universe (lead D1, 2026-10-18): dropped as
#: ``dropped_closed_end_fund`` with the cause ``CLOSED_END_FUND_EXCLUDED:<signal>`` — a KIS name that
#: says FUND (``KIS_NAME_FUND``; KIS's own type 3 already takes most listed funds as ETP), SEC SIC 6726
#: of the filer's latest ``sec_filers`` read (``SIC_6726``), or a filing only a registered closed-end
#: fund or a BDC files, in ``sec_filings`` (``FORM_<form>``: its registration N-2 and the BDC election
#: N-54A, their amendments, a registered fund's N-CSR / N-CSRS shareholder reports and N-CEN census).
CEF_KIND = "closed_end_fund"
CAUSE_CEF = "CLOSED_END_FUND_EXCLUDED"
CEF_SIC = "6726"
CEF_FORMS = ("N-2", "N-2/A", "N-2ASR", "POS 8C", "N-54A", "N-54C", "N-CSR", "N-CSRS", "N-CEN")


def non_common_kind(
    symbol: str, name: str, *, venue: str = "", listed: set[str] | frozenset[str] = frozenset()
) -> str | None:
    """The drop reason of a KIS stock listing that is not a company's common equity, or ``None``.
    ``listed`` = every KIS symbol (the NASDAQ fifth-letter rule reads the base's listing)."""
    text = (name or "").upper()
    depositary = is_depositary(text)
    if _SUFFIX_UNIT_RE.search(symbol):
        return "unit"
    if _SUFFIX_WARRANT_RE.search(symbol):
        return "warrant"
    if _SUFFIX_RIGHT_RE.search(symbol):
        return "right"
    if venue == "NASDAQ" and len(symbol) == 5 and symbol.isalpha() and symbol[-1] in _NASDAQ_FIFTH and symbol[:4] in listed:
        return _NASDAQ_FIFTH[symbol[-1]]
    if _FUND_RE.search(text):
        return CEF_KIND
    equity_units = bool(_EQUITY_UNIT_RE.search(text))
    for kind, pattern in _KIND_RES:
        if depositary and kind not in ("warrant", "when_issued"):
            continue
        if kind == "unit" and equity_units:
            continue
        if pattern.search(text):
            return kind
    return None


@dataclass(frozen=True)
class Liveness:
    """What says a KIS listing still trades: its latest KIS daily bar, the market sessions of the
    window read, and the tickers SEC's ``company_tickers`` lists (the ``-`` class spelling)."""

    last_bar: Mapping[str, str]
    sessions: Sequence[str]
    sec_tickers: frozenset[str]

    def verdict(self, symbol: str) -> str | None:
        """``stale`` (bars stopped :data:`STALE_SESSIONS` sessions ago), ``unverified`` (no bar
        in the window, no SEC ticker), or ``None``."""
        last = self.last_bar.get(symbol)
        if last is not None:
            after = sum(1 for s in self.sessions if s > last)
            return "stale" if after >= STALE_SESSIONS else None
        if symbol.replace(".", "-") not in self.sec_tickers and symbol not in self.sec_tickers:
            return "unverified"
        return None


def liveness(closes: Mapping[str, Mapping[str, Close]] | ClosePanel, sec_tickers: Iterable[str]) -> Liveness:
    panel = _panel(closes)
    last = {s: panel[s].last_session() for s in panel}
    return Liveness(
        last_bar={s: d for s, d in last.items() if d is not None},
        sessions=panel.market_sessions(),
        sec_tickers=frozenset(str(t).upper() for t in sec_tickers),
    )


@dataclass
class OpenMaster:
    """The KIS-built master: its document, every drop with the listing it dropped, and each closed-end
    fund's cause (``CLOSED_END_FUND_EXCLUDED:<signal>``)."""

    document: dict[str, Any]
    dropped: dict[str, list[str]] = field(default_factory=dict)
    causes: dict[str, str] = field(default_factory=dict)


@dataclass(frozen=True)
class FundSignals:
    """The SEC signals of a closed-end fund or BDC by CIK (:data:`CEF_SIC`, :data:`CEF_FORMS`), and
    whether each dataset was read at all (unread = the signal is unknown, not absent)."""

    by_cik: Mapping[int, str]
    filers_read: bool
    filings_read: bool

    def of(self, symbols: Iterable[str], cik_of: Mapping[str, int]) -> dict[str, str]:
        out = {}
        for symbol in symbols:
            cik = cik_of.get(symbol)
            if cik is not None and cik in self.by_cik:
                out[symbol] = self.by_cik[cik]
        return out


def fund_signals(analysis_root: Path, cutoff_ns: int) -> FundSignals:
    """Each CIK's closed-end fund / BDC signal knowable at ``cutoff_ns``: SIC 6726 of its latest
    ``sec_filers`` read, else its latest :data:`CEF_FORMS` filing in ``sec_filings``."""
    filers_root = analysis_root / "sec_filers" / "market=US"
    filers_read = any(partition_files(p) for p in _buckets(filers_root))
    by_cik: dict[int, str] = {}
    forms = _latest_forms(analysis_root, CEF_FORMS, cutoff_ns, None)
    for key, filing in (forms or {}).items():
        by_cik[int(key)] = f"FORM_{filing.form}"
    for cik, read in latest_filer_reads(analysis_root, cutoff_ns).items():
        if (read.sic or "").strip() == CEF_SIC:
            by_cik[cik] = f"SIC_{CEF_SIC}"
    return FundSignals(by_cik=by_cik, filers_read=filers_read, filings_read=forms is not None)


def build_open_master(
    listings: Iterable[KisListing],
    *,
    source_date: str,
    fetched_at: datetime,
    cik_map: Mapping[str, int] | None = None,
    live: Liveness | None = None,
    funds: FundSignals | None = None,
) -> OpenMaster:
    """``us_universe_master.v1`` from the KIS masters (same keys as ``nasdaq_universe``'s — the
    readers in Rust refuse unknown keys): security type 2, :func:`non_common_kind` dropped, the
    closed-end funds and BDCs (``funds``' SEC signals, the KIS name — :data:`CAUSE_CEF`), then with
    ``live`` the stale and unverified listings (:class:`Liveness`), each counted; ``counts`` states
    whether the SEC signals were read (``closed_end_fund_sec_filers_read`` /
    ``closed_end_fund_sec_filings_read``, 0 = not — a fund they would name is still in). ``name`` =
    the KIS English name (the directory's ``Security Name`` is not reproduced); the exchange = the
    KIS venue file."""
    counts: dict[str, int] = defaultdict(int)
    dropped: dict[str, list[str]] = defaultdict(list)
    causes: dict[str, str] = {}
    kept: list[KisListing] = []
    seen: set[str] = set()
    items = sorted(listings, key=lambda x: x.symbol)
    listed = frozenset(x.symbol for x in items)
    sec_fund = funds.of(listed, cik_lookup(cik_map or {}, listed)) if funds is not None else {}
    for item in items:
        counts["raw"] += 1
        if item.security_type != "2":
            counts["dropped_etf"] += 1
            continue
        if not item.symbol or item.symbol in seen:
            counts["dropped_duplicate"] += 1
            continue
        kind = non_common_kind(item.symbol, item.name_en, venue=item.venue, listed=listed)
        if kind == CEF_KIND:
            causes[item.symbol] = f"{CAUSE_CEF}:KIS_NAME_FUND"
        elif kind is None and item.symbol in sec_fund:
            kind = CEF_KIND
            causes[item.symbol] = f"{CAUSE_CEF}:{sec_fund[item.symbol]}"
        if kind is None and live is not None:
            kind = live.verdict(item.symbol)
        if kind is not None:
            counts[f"dropped_{kind}"] += 1
            dropped[kind].append(item.symbol)
            continue
        seen.add(item.symbol)
        kept.append(item)
    counts["kept"] = len(kept)
    counts["closed_end_fund_sec_filers_read"] = int(bool(funds and funds.filers_read))
    counts["closed_end_fund_sec_filings_read"] = int(bool(funds and funds.filings_read))
    if cik_map is not None:
        counts["with_cik"] = sum(1 for k in kept if cik_map.get(k.symbol.replace(".", "-")) is not None)
    matched = sum(1 for k in kept if k.name_ko)
    nasdaq = [k for k in kept if k.venue == "NASDAQ"]
    nasdaq_matched = sum(1 for k in nasdaq if k.name_ko)
    document = {
        "schema_version": MASTER_SCHEMA,
        "source": MASTER_SOURCE,
        "source_date": source_date,
        "filter_revision": MASTER_FILTER_REVISION,
        "fetched_at_utc": fetched_at.astimezone(UTC).isoformat(),
        "counts": dict(counts),
        "korean_names": {
            "status": "OBSERVED",
            "source": "kis_public_overseas_symbol_master",
            "matched": matched,
            "unmatched": len(kept) - matched,
            "coverage_pct": round(matched / len(kept) * 100, 2) if kept else 0.0,
            "nasdaq_matched": nasdaq_matched,
            "nasdaq_unmatched": len(nasdaq) - nasdaq_matched,
            "nasdaq_coverage_pct": round(nasdaq_matched / len(nasdaq) * 100, 2) if nasdaq else 0.0,
        },
        "symbols": [
            {"symbol": k.symbol, "name": k.name_en, "name_ko": k.name_ko, "name_en": k.name_en, "exchange": k.venue}
            for k in kept
        ],
    }
    return OpenMaster(document=document, dropped={k: sorted(v) for k, v in dropped.items()}, causes=causes)


def build_open_etp_master(listings: Iterable[KisListing], *, source_date: str, fetched_at: datetime) -> dict[str, Any]:
    """``etp_universe.v1`` (US) from the KIS masters' security type 3 rows — the class stays
    ``ETP`` (KIS's type does not split funds from notes; no name-based guess)."""
    from stockbot.shared.contracts import etp_universe

    items = sorted((x for x in listings if x.security_type == "3"), key=lambda x: x.symbol)
    return etp_universe.build_document(
        market="US",
        source=MASTER_SOURCE,
        source_date=source_date,
        filter_revision=ETP_FILTER_REVISION,
        fetched_at=fetched_at,
        counts={"raw": len(items), "etp_kept": len(items)},
        rows=({"symbol": x.symbol, "name": x.name_en, "exchange": x.venue, "instrument_class": "ETP"} for x in items),
    )


# ── the screener-shaped day cache (``--us-reference open``) ─────────────────────────────────

#: Beside ``nasdaq_screener.json`` in ``<US observe>/universe``: the day's SEC SIC sectors and caps for the
#: readers of the screener cache (``investor_flow``, ``us_market_daily``) — overwritten each run, never
#: accumulated; the lake rows are the record.
OPEN_CACHE_FILE = "us_open_reference.json"
OPEN_CACHE_SCHEMA = "us_open_reference_cache.v1"


def write_open_cache(
    universe_dir: Path,
    sectors: Mapping[str, SectorReading],
    caps: Mapping[str, CapReading],
    *,
    fetched_date: str,
    session: str | None,
    written_at: datetime,
) -> Path:
    """Write the day cache (``fetched_date`` = ``YYYYMMDD``, the US/Eastern day of the run); every row
    carries its sector and cap or their causes."""
    from stockbot.shared.utils.atomic_json import write_json

    rows = []
    for symbol in sorted(set(sectors) | set(caps)):
        sector, cap = sectors.get(symbol), caps.get(symbol)
        rows.append({
            "symbol": symbol,
            "sector": (sector.sector if sector else None) or "",
            "industry": (sector.sic_description if sector else None) or "",
            "sic": sector.sic if sector else None,
            "sector_cause": sector.cause if sector else CAUSE_FILER_NOT_READ,
            "marketCap": cap.market_cap_usd if cap else None,
            "cap_cause": cap.cause if cap else None,
        })
    path = universe_dir / OPEN_CACHE_FILE
    universe_dir.mkdir(parents=True, exist_ok=True)
    write_json(path, {
        "schema": OPEN_CACHE_SCHEMA, "source": f"{SRC_SECTOR}+{SRC_CAP}", "fetched_date": fetched_date,
        "cap_session": session, "written_at_utc": written_at.astimezone(UTC).isoformat(), "rows": rows,
    })
    return path


def load_open_us_sectors(cache_dir: Path, *, today_yyyymmdd: str | None = None) -> Any:
    """The day cache as ``us_sector_provider.UsSectorMap`` (the screener cache's readers take it unchanged);
    no network. A cache of another day, or none, raises :class:`OpenReferenceError` (a ``ValueError``)."""
    from stockbot.markets.us.sources.us_sector_provider import UsSectorMap, UsSectorRow

    path = cache_dir / OPEN_CACHE_FILE
    try:
        doc = json.loads(path.read_text(encoding="utf-8"))
    except (OSError, ValueError) as exc:
        raise OpenReferenceError(f"{path}: {exc}") from exc
    if not isinstance(doc, dict) or doc.get("schema") != OPEN_CACHE_SCHEMA:
        raise OpenReferenceError(f"{path}: schema is not {OPEN_CACHE_SCHEMA}")
    if today_yyyymmdd is not None and str(doc.get("fetched_date")) != today_yyyymmdd:
        raise OpenReferenceError(f"{path}: the cache is of {doc.get('fetched_date')}, not {today_yyyymmdd}")
    rows = {}
    for row in doc.get("rows") or []:
        cap = row.get("marketCap")
        cap = float(cap) if isinstance(cap, (int, float)) and not isinstance(cap, bool) and cap > 0 else None
        symbol = str(row.get("symbol") or "").upper()
        if symbol:
            rows[symbol] = UsSectorRow(symbol=symbol, sector=str(row.get("sector") or ""), market_cap_usd=cap,
                                       industry=str(row.get("industry") or ""))
    with_sector = sum(1 for r in rows.values() if r.sector)
    counts = {"fetched": len(rows), "parsed": len(rows), "with_sector": with_sector, "blank_sector": len(rows) - with_sector,
              "with_cap": sum(1 for r in rows.values() if r.market_cap_usd is not None), "source": doc.get("source")}
    return UsSectorMap(rows=rows, counts=counts)


# ── delisting evidence (the P4 mirror) ──────────────────────────────────────────────────────

#: ``stock_migrate::us_daily::WITHDRAWAL_FORMS`` — the forms that end a listing.
WITHDRAWAL_FORMS = ("25", "25-NSE", "15-12B", "15-12G")
#: ``stock_migrate::us_daily::WITHDRAWAL_LOOKBACK_DAYS``.
WITHDRAWAL_LOOKBACK_DAYS = 60
FILING_COLUMNS = ("cik", "accession", "form", "filing_date", "accepted_at_ns", "first_seen_ns")


@dataclass(frozen=True)
class Withdrawal:
    form: str
    accession: str
    filed: str  # YYYY-MM-DD
    knowable_ns: int


def sec_withdrawals(analysis_root: Path, judged_at_ns: int, since: date) -> dict[str, Withdrawal] | None:
    """``stock_migrate::us_daily::sec_withdrawals`` in Python (the parity reads what P4 reads): each CIK's
    (10 digits) latest withdrawal filing in ``sec_filings.v1`` accepted (else first seen) by
    ``judged_at_ns`` and filed on or after ``since``; ``None`` when no bucket is committed."""
    return _latest_forms(analysis_root, WITHDRAWAL_FORMS, judged_at_ns, since)


def _latest_forms(
    analysis_root: Path, forms: Sequence[str], judged_at_ns: int, since: date | None
) -> dict[str, Withdrawal] | None:
    """Each CIK's (10 digits) latest filing of ``forms`` in ``sec_filings.v1`` knowable by
    ``judged_at_ns`` (accepted, else first seen) and filed on or after ``since`` (``None`` = any day
    the list holds); ``None`` when no bucket is committed."""
    import pyarrow.compute as pc

    out: dict[str, Withdrawal] = {}
    read_any = False
    for partition in _buckets(analysis_root / "sec_filings" / "market=US"):
        table = read_partition(partition, FILING_COLUMNS)
        if table is None:
            continue
        read_any = True
        rows = table.filter(pc.is_in(table["form"], value_set=_pa_strings(list(forms)))).to_pydict()
        for i, cik in enumerate(rows["cik"]):
            accepted = rows["accepted_at_ns"][i]
            knowable = int(accepted if accepted is not None else rows["first_seen_ns"][i])
            filed = _date32(rows["filing_date"][i]) or ""
            if knowable > judged_at_ns or (since is not None and filed < since.isoformat()):
                continue
            key = f"{int(cik):010d}"
            found = Withdrawal(rows["form"][i], rows["accession"][i], filed, knowable)
            held = out.get(key)
            if held is None or (held.knowable_ns, held.accession) < (knowable, found.accession):
                out[key] = found
    return out if read_any else None


def cik_lookup(cik_map: Mapping[str, Any], symbols: Iterable[str]) -> dict[str, int]:
    """``symbol → CIK`` through SEC's ``company_tickers`` spelling (``BRK-B`` for ``BRK.B``)."""
    out = {}
    for symbol in symbols:
        cik = cik_map.get(symbol.replace(".", "-"))
        if cik is None:
            cik = cik_map.get(symbol)
        if isinstance(cik, int) and not isinstance(cik, bool) and cik > 0:
            out[symbol] = cik
    return out


__all__ = [
    "CAUSE_CEF",
    "OPEN_CACHE_FILE",
    "SRC_CAP",
    "SRC_SECTOR",
    "US_REFERENCE",
    "WITHDRAWAL_FORMS",
    "CapReading",
    "Close",
    "ClosePanel",
    "FilerRead",
    "FundSignals",
    "KisListing",
    "Liveness",
    "OpenMaster",
    "OpenReferenceError",
    "SectorReading",
    "ShareCounts",
    "SharesFact",
    "SicTable",
    "SymbolCloses",
    "Withdrawal",
    "adr_ratio",
    "build_open_etp_master",
    "build_open_master",
    "cap_readings",
    "cap_reference_rows",
    "cik_lookup",
    "fund_signals",
    "identity_source",
    "is_depositary",
    "kis_closes",
    "kis_listings_from_dictionary",
    "kis_listings_from_names",
    "latest_filer_reads",
    "latest_session",
    "liveness",
    "load_open_us_sectors",
    "load_sic_table",
    "market_sessions",
    "non_common_kind",
    "partition_files",
    "read_partition",
    "sec_facts_counts",
    "sec_withdrawals",
    "sector_readings",
    "sector_reference_rows",
    "split_after",
    "us_master_default",
    "us_reference_is_open",
    "wavg_from_compact_docs",
    "wavg_from_rows",
    "write_open_cache",
]
