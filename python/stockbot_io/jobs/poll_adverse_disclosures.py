"""Adverse-disclosure poll for the runner's held and pending instruments (`STRATEGY.md` §7-1 ⑤
"악재공시 즉시 전량청산 … 폴 300초", §9 "DART 공시 화이트리스트(WARM 스캔 + HOT 보유 300s)") → lake
``events`` with the instant **we** first saw each filing. Parse only: no category, no verdict — the
runner's kernel (`stock_strategy::disclosure`) classifies titles.

    python -m stockbot_io.jobs.poll_adverse_disclosures --market KR \\
        --hot-demand C:/stock/state/hot_demand.v1.json --lake-root data/lake/canonical \\
        --symbol-master data/lake/canonical --state-dir data/state [--symbols 005930,000660] [--commit]
    python -m stockbot_io.jobs.poll_adverse_disclosures --market US --hot-demand … --commit

One invocation = one poll (the scheduler repeats it every 300 s); nothing stays resident.

**Targets** = the runner's ``hot_demand.v1`` claims of the market that hold or can take risk —
``OPEN_POSITION``, ``PENDING_ORDER``, ``PENDING_ENTRY`` (a ready candidate whose entry is being
decided), and ``ENTRY_NEAR_CANDIDATE`` or ``STARTER_ENTRY`` (a US candidate whose starter may be
placed before any trigger, SB-47 — a ready ``ENTRY_NEAR_CANDIDATE`` until 2026-10-13) whose scenario
is ready (``priority`` 1) — the same set the VI poll reads — plus ``--symbols``. The documents are read by
the shared reader (``stockbot_io.hot_demand``): a stale document is still followed (dropping the protection
of open positions because the producer went quiet would be the worse error) and the run says so; the
summary's ``hot_demand_as_of`` is the newest document's ``produced_at_ns``.

**US budget** (review F-8, af 2026-10-13): SEC reads one ``submissions`` document per filer, and the
runner's hot demand can name hundreds of scenario-ready candidates (821 US ``ENTRY_NEAR_CANDIDATE``
priority-1 entries, 724 tickers, on 2026-10-13 03:33) — one poll every 300 s then spent the 20,000
daily calls by ~2.5 h and starved the daily universe-wide record (``sec_filings_us``, same ledger). So a
US poll reads every **core** target each run — the claims that hold risk or are being entered,
``--symbols`` and every ``--universe`` member — and of the ready candidates only a rotating slice of
``--us-near-per-run`` (default 40) by the run's 300 s slot: every candidate within
``ceil(n / 40)`` polls, and ``--us-since-days`` overlaps far longer than that, so a filing is late, never
missed. ``near_rotation`` in the summary says which slice.

**US receipts** (SB-54, lead 46 2026-10-13; the runner's 8-K no-news window reads them, c2): a filer
without an 8-K leaves no ``events`` row, so "none" and "not read" looked the same. A filer read whose
response normalised commits one ``sec_fetch_receipts.v1`` row for the one instrument the events
normaliser's own resolve (``SecEventsProvider._resolve``: CIK window, the filer's tickers picking the
class) names at the fetch, and only when every filing of the read landed on that instrument: no
unresolved filing, none resolved elsewhere (a share-class filer the tickers do not split, a reused
ticker) — else a receipt would say "read, no 8-K" for an instrument whose 8-K went nowhere (c2). Its
columns: ``fetched_at_ns`` (the response), ``recent_from_ns`` (the oldest
``acceptanceDateTime`` in ``filings.recent`` — the unit the runner places an 8-K by),
``recent_count``, ``recent_truncated`` (``filings.files`` pages left unread), ``since_date`` and
``source`` (``poll``, or ``backfill`` for a ``--universe``/``--us-since`` run), partitioned by the
fetch's New York day. A filer the read or the normaliser failed for has no receipt: not read. Filings
filed before ``since_date`` are not written to ``events``, so a receipt covers no day before it.

**KR** — DART ``list.json`` for the KST date, filing types ``I`` (거래소공시: 감사의견·횡령/배임·상장폐지·
부도·거래정지·조회공시·단일판매ㆍ공급계약) and ``B`` (주요사항보고: 감자·유상증자·회생·자기주식취득·무상증자 …) —
the ⑤ seven, the A11 five and the catalyst's positives are filed under these two — every page, all companies
(one query per type instead of one per target). Every listed company's filing is kept (lead 6e 2026-10-14: the
runner's ``catalyst_today`` judges held and candidate names beyond the hot set; the call count is the same —
the read was always every page); ``--targets-only`` keeps the targets' alone, as before.

**KR evening filings** (정민님 2026-11-03, the runner's disclosure seeds): a filing published after a day's
last poll (19:00) sits on that date's list, and every later poll reads its own date only — the filing was never
read. A run before 09:00 KST with no ``KR_<day>.prior.json`` marker in ``<state-dir>/disclosure_poll`` also reads
the dates since the last weekday (the previous day; on a Monday the weekend and Friday), once a morning: the
merge keeps every first receipt, so a filing already read keeps its instant and a new one is first seen now. The
marker is written after the events commit; a failed read leaves none, and the next run tries again. No list
receipt is written for those dates (the receipt is the run's own date's).

**KR list receipts** (lead 6e 2026-10-14; the runner's ``catalyst_today`` reads them): a company that filed
nothing leaves no ``events`` row, so "none today" and "not read" looked the same. A read that kept every
listed filing and read every page of every type whole — the rows DART's pages held equal to its own
``total_count``, per type — commits one ``dart_list_receipts.v1`` row after the events (a receipt never says
"read" for filings the lake does not hold): ``list_date``, ``list_types`` (``I,B``), ``pages``,
``rows_read`` = ``total_count``, ``fetched_at_ns`` = the first page's response (the read covers through its
start: a filing published while the pages were read can shift a page boundary), ``completed_at_ns`` = the
last page's, ``source`` ``poll``. A short read, a ``--targets-only`` run or a failed read writes none. It says
nothing about types it did not read (대량보유 ``D``) nor about DART's own publication lag: complete as DART
published it.

* ``source_id = dart_list_poll`` · ``source_event_id = rcept_no`` · ``event_kind = DISCLOSURE_FILED`` ·
  ``source_event_kind = <pblntf_ty>``; payload = the DART row verbatim + ``pblntf_ty``.
* **Preferred shares** (owner 2026-10-06: keep them, link them to the issuer's filings): DART files under
  the common share's code only, so a target preferred (``주권``, share kind ≠ ``보통주``) also gets its
  issuer's filings — the issuer = the unique common share of the same ISIN issuer in the KRX listing
  history (``--listing-history``, default ``<state-dir>/symbol_master/kr_listing_history.json``), the
  rule ``ingest_acc_inputs.issuer_links`` owns. The copy is the same filing on the preferred instrument:
  ``source_event_id = <rcept_no>:<preferred code>`` (the event identity has no instrument, so the plain
  ``rcept_no`` would read as a revision of the issuer's row) and the payload adds ``issuer_link``
  (issuer code, ``krx_isin_issuer_link``, the listing history's revision). No history or no link =
  no copy, said in the run's ``issuer_links`` note.
* ``available_at_ns`` = this poll's receipt, ``EXACT`` — DART states only the receipt **date**
  (``rcept_dt``, kept in the payload); the first poll that saw the row is the earliest instant this
  system knew it, never earlier. A row seen again with the same payload is a re-observation (the
  first receipt stands); a changed row (``rm`` flags) is the next revision.

**US** — SEC ``submissions`` per target CIK (``company_tickers.json`` once a day, cached under the
state dir), forms 8-K/10-K/10-Q/4 accepted in the last ``--us-since-days`` days, through the existing
`providers.us.sec_events` normaliser: ``source_id = sec_edgar``, ``available_at_ns`` = SEC
``acceptanceDateTime`` (EXACT, `STRATEGY.md` §9), replay = first receipt, item codes in
``source_event_kind`` (``8-K:2.02,9.01``), the filer by its CIK window. ``--universe`` adds every member
of a ``stockbot_universe.v1`` file, or of the version valid today in a versions folder
(``data/state/us_universe``, ``stockbot_io.universe.resolve_universe_path`` — a monthly version change needs no
new command line) (the daily universe-wide record — the hot-demand poll alone only ever sees held and pending
names), ``--us-since`` a fixed start date (backfill). One read per filer (share
classes share a CIK) through ``SecClient`` (paced 0.12 s, 429/503 retried); ``filings.recent`` holds the
newest ~1,000 filings, so a heavy filer cut after the start date is counted (``recent_window_short``),
not silently short.

**US 3.01 readings** (lead 6e 2026-10-14; the kernel's "SEC Form 8-K"): an 8-K naming Item 3.01 is either an
exchange's deficiency / delisting notice (block and exit, as 관리종목지정·상장폐지) or a voluntary transfer of the
listing (record only), which the item number cannot tell apart. For each such 8-K the poll reads the filing's
primary document (``SecClient.document``, the same pacing, User-Agent and call ledger) and adds its reading to the
event's payload as ``item_301`` (``providers/us/sec_listing_notice.py``: ``DELISTING`` · ``TRANSFER`` ·
``UNJUDGEABLE``, the decisive phrases, the document and its sha256); ``available_at_ns`` stays the SEC acceptance.
A reading made once is kept by accession (``<state>/disclosure_poll/sec_301_readings.json``) and reused, so a
later failed read never turns it back into a new revision; a failed read without one states ``UNJUDGEABLE`` and why
(the kernel's unjudged 3.01: block, no exit) and the next poll reads again. Each kept reading names its reader's
version (``reader``, ``sec_listing_notice.READER_VERSION``); one of an older reader is read again,
``--reread-per-run`` a poll (``0`` = all, the one-off ``merger_reread_us``), and kept anew only when read — a fixed
reader reaches the filings read before it (INSTALL-20261104b, 2026-11-04). The file is written whenever a reading
changed, not only when one was added; the payload never carries the version.

**US 1.01 readings** (O-30c, 2026-11-04): an 8-K naming Item 1.01 is read the same way and carries ``item_101``
(``MERGER_CASH`` with ``cash_per_share`` and ``agreement_date`` — the company agreed to be acquired for cash a
share — else ``NO_CASH_MERGER`` / ``UNJUDGEABLE``); an 8-K naming 1.02 carries ``item_102`` (``MERGER_TERMINATED``
with the agreement's date, else ``OTHER_TERMINATION``) and one naming 2.01 ``item_201`` (``ACQUIRED`` — the company
was acquired — else ``NOT_ACQUIRED``), each kept under ``<item>:<accession>`` in the same readings file, one
document read for all of a row's items. The kernel marks the instrument "현금 합병 진행 중" and keeps it out of new
entries until a later 8-K ends it: a cash-out 3.01, a 2.01 ``ACQUIRED``, or a 1.02 ``MERGER_TERMINATED`` of the same
agreement date (``stock_strategy::disclosure::cash_merger_pending``); anything it cannot judge keeps the mark.
A one-off re-read of past filings = the same poll over a window (``--us-since``, data job phase
``merger_reread_us``).

**KR tender offers** (O-30e, 2026-11-04): beside the I · B lists the poll reads the day's tender offers (``list.json``
``pblntf_ty=D`` · ``pblntf_detail_ty=D004``, every page; outside the list receipt) and keeps those of the targets whose
name says 공개매수 — the offer, its result report, its withdrawal. A 공개매수신고서 is read once (``document.xml``,
``providers/kr/dart_tender_offer.py``) and carries ``tender_offer`` (``TENDER_CASH`` with ``price_krw`` when the
document states one price a share and names the listed company as the target, else ``UNJUDGEABLE`` and why), kept by
receipt number in ``<state>/disclosure_poll/kr_tender_readings.json``. The runner marks the instrument until the
same company's result report or withdrawal (``stock_strategy::disclosure::cash_merger_pending``).

**Budget** — a call ledger per market and local date (``<state>/disclosure_poll/<M>_<date>.json``):
a poll that would pass ``--daily-cap`` stops before calling (KR default 4,000 of DART's 20,000/day;
US default 20,000 under SEC's 10/s, paced 0.12 s). Credentials by **name** only: ``DART_API_KEY``,
``SEC_USER_AGENT``.

Exit 0 = done (also: no targets), 2 = source/budget failure, 3 = lake failure.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import time
from collections.abc import Callable, Mapping, Sequence
from datetime import UTC, date, datetime, timedelta, timezone
from pathlib import Path
from typing import Any

import httpx
import stockcore

from .. import events_layout
from ..fsio import atomic_write_json, read_json
from ..hot_demand import HotDemandError, iso_ns, read_hot_demand
from ..manifest import add_gc_arguments
from ..normalize.events import canonical_json, event_row
from ..providers.base import ProviderError, RawBatch, RawPayload, RawRequest
from ..providers.kr import dart_tender_offer
from ..providers.kr.dart_client import PAGE_COUNT, DartClient, yyyymmdd
from ..providers.symbols import resolve_many
from ..providers.us import sec_listing_notice
from ..providers.us.sec_client import SUBMISSIONS_URL, SecClient
from ..providers.us.sec_events import NormalizedEvents, SecEventsProvider, filing_records
from ..universe import resolve_universe_path
from ._open_commit import commit_partition
from .ingest_acc_inputs import LINK_SOURCE, issuer_links

KST = timezone(timedelta(hours=9))
SOURCE_KR = "dart_list_poll"
EVENT_KIND = "DISCLOSURE_FILED"
WRITER_ID = "stockbot_io.poll_adverse_disclosures"
KR_TYPES = ("I", "B")
#: KR tender offers (O-30e, module doc "KR tender offers"): the ownership list (``D``) of tender offers alone.
KR_TENDER_TYPE = ("D", "D004")
#: The tender-offer readings kept by receipt number (module doc, "KR tender offers").
TENDER_READINGS_FILE = "kr_tender_readings.json"
# The targets: ``hot_demand.targets_of`` (core claims + ready candidates); the ready candidates outside
# ``hot_demand.core_targets_of`` are the rotating US slice, not the core (module doc).
POLL_PERIOD_NS = 300 * 1_000_000_000
US_NEAR_PER_RUN = 40
EXIT_OK, EXIT_SOURCE, EXIT_LAKE = 0, 2, 3


def near_slice(near: Sequence[str], per_run: int, started_ns: int) -> tuple[list[str], dict[str, int]]:
    """The rotating slice of the sorted ready candidates ``near`` this run reads (module doc, "US budget")."""
    if per_run <= 0 or len(near) <= per_run:
        return list(near), {"near": len(near), "polled": len(near), "slot": 0, "slots": 1}
    slots = -(-len(near) // per_run)
    slot = (started_ns // POLL_PERIOD_NS) % slots
    polled = list(near[slot * per_run : (slot + 1) * per_run])
    return polled, {"near": len(near), "polled": len(polled), "slot": slot, "slots": slots}


class CallLedger:
    """Calls per market and local date; reserve before calling (``reserve`` → False = over the cap)."""

    def __init__(self, path: Path, cap: int) -> None:
        self.path = path
        self.cap = cap
        doc = read_json(path)
        self.calls = int(doc.get("calls", 0)) if isinstance(doc, dict) else 0

    def reserve(self, n: int = 1) -> bool:
        if self.calls + n > self.cap:
            return False
        self.calls += n
        self.path.parent.mkdir(parents=True, exist_ok=True)
        atomic_write_json(self.path, {"calls": self.calls, "cap": self.cap})
        return True


def kr_tender_rows(
    client: DartClient,
    day: date,
    targets: set[str],
    *,
    all_listed: bool,
    ledger: CallLedger,
    readings: dict[str, Any],
    reread: RereadBudget | None = None,
) -> tuple[list[dict[str, Any]], list[str]]:
    """DART tender-offer filings of ``day`` (``pblntf_ty=D`` · ``pblntf_detail_ty=D004``, every page) kept for the
    targets, each 공개매수신고서 with its ``tender_offer`` reading (module doc, "KR tender offers"): a kept reading of
    the receipt number, else the original document read once — kept when read, with its reader's version; one of
    an older reader is read again while ``reread`` allows (a failed read keeps it). → ``(rows, notes)``."""
    kept: list[dict[str, Any]] = []
    notes: list[str] = []
    pblntf_ty, detail_ty = KR_TENDER_TYPE
    page = 1
    while True:
        if not ledger.reserve():
            raise ProviderError(f"DART daily call cap {ledger.cap} reached")
        body, _sha, received = client.get(
            "list.json",
            {
                "bgn_de": yyyymmdd(day),
                "end_de": yyyymmdd(day),
                "pblntf_ty": pblntf_ty,
                "pblntf_detail_ty": detail_ty,
                "page_no": str(page),
                "page_count": str(PAGE_COUNT),
            },
        )
        listed = body.get("list", [])
        for row in listed:
            code = str(row.get("stock_code") or "").strip()
            name = str(row.get("report_nm") or "")
            if not code or not (all_listed or code in targets) or "공개매수" not in name.replace(" ", ""):
                continue
            item = dict(row, pblntf_ty=pblntf_ty, _received_ns=received)
            if dart_tender_offer.is_offer(name):
                rcept_no = str(row.get("rcept_no") or "")
                reading = readings.get(rcept_no)
                if (
                    reading is not None
                    and int(reading.get("reader") or 1) < dart_tender_offer.READER_VERSION
                    and reread is not None
                    and reread.take()
                ):
                    reading = None  # read again below; a failed read restores the kept one
                    stale_kept = readings[rcept_no]
                else:
                    stale_kept = None
                if reading is None:
                    files, sha, why = None, None, None
                    if not ledger.reserve():
                        why = f"DART daily call cap {ledger.cap} reached"
                    else:
                        try:
                            files, sha, _ = client.get_document(rcept_no)
                        except ProviderError as exc:
                            why = str(exc)
                    reading = dart_tender_offer.tender_offer_reading(
                        files, str(row.get("corp_name") or ""), sha256=sha, why=why
                    )
                    if files is not None:
                        reading = readings[rcept_no] = {**reading, "reader": dart_tender_offer.READER_VERSION}
                    elif stale_kept is not None:
                        reading = stale_kept
                item["tender_offer"] = public(reading)
                notes.append(f"{rcept_no}: tender {reading['class']}")
            kept.append(item)
        try:
            total = int(body.get("total_page") or 1)
        except (TypeError, ValueError):
            raise ProviderError("DART list.json: total_page is not an integer") from None
        if page >= total or not listed:
            break
        page += 1
    notes.append(f"D/D004: {page} page(s), {len(kept)} kept")
    return kept, notes


def linked_targets(
    links: Mapping[str, str], targets: set[str], *, all_listed: bool
) -> dict[str, list[str]]:
    """Issuer common share → the target preferreds linked to it (module doc), each list sorted."""
    out: dict[str, list[str]] = {}
    for preferred, issuer in sorted(links.items()):
        if all_listed or preferred in targets:
            out.setdefault(issuer, []).append(preferred)
    return out


def kr_rows(
    client: DartClient,
    day: date,
    targets: set[str],
    *,
    all_listed: bool,
    ledger: CallLedger,
) -> tuple[list[dict[str, Any]], list[str], dict[str, Any] | None]:
    """DART filings of ``day`` (types I, B, every page) kept for the targets → ``(rows, notes, read)``.
    ``targets`` includes the issuers of target preferreds (their filings are copied, `kr_events`).
    ``read`` = what the read covered (``pages``, ``rows_read``, ``total_count``, ``fetched_at_ns``,
    ``completed_at_ns``) when every type's pages held DART's ``total_count`` of rows, else ``None`` (module
    doc, "KR list receipts")."""
    kept: list[dict[str, Any]] = []
    notes: list[str] = []
    pages = rows_read = total_count = 0
    first: int | None = None
    last: int | None = None
    whole = True
    for pblntf_ty in KR_TYPES:
        page = 1
        type_rows = type_total = 0
        while True:
            if not ledger.reserve():
                raise ProviderError(f"DART daily call cap {ledger.cap} reached")
            body, _sha, received = client.get(
                "list.json",
                {
                    "bgn_de": yyyymmdd(day),
                    "end_de": yyyymmdd(day),
                    "pblntf_ty": pblntf_ty,
                    "page_no": str(page),
                    "page_count": str(PAGE_COUNT),
                },
            )
            first = received if first is None else first
            last = received
            pages += 1
            listed = body.get("list", [])
            type_rows += len(listed)
            for row in listed:
                code = str(row.get("stock_code") or "").strip()
                if not code or not (all_listed or code in targets):
                    continue
                kept.append({**row, "pblntf_ty": pblntf_ty, "_received_ns": received})
            try:
                total = int(body.get("total_page") or 1)
                type_total = int(body.get("total_count") or 0)
            except (TypeError, ValueError):
                raise ProviderError("DART list.json: total_page/total_count is not an integer") from None
            if page >= total or not listed:
                break
            page += 1
        notes.append(f"{pblntf_ty}: {page} page(s)")
        if type_rows != type_total:
            whole = False
            notes.append(f"{pblntf_ty}: {type_rows} row(s) of DART's total_count {type_total} — no list receipt")
        rows_read += type_rows
        total_count += type_total
    read = None
    if whole and first is not None and last is not None:
        read = {"pages": pages, "rows_read": rows_read, "total_count": total_count,
                "fetched_at_ns": first, "completed_at_ns": last}
    return kept, notes, read


def prior_days(day: date) -> list[date]:
    """The dates since the last weekday before ``day``, oldest first: the previous day, and on a Monday
    Friday and the weekend (module doc, "KR evening filings")."""
    out: list[date] = []
    prior = day - timedelta(days=1)
    while True:
        out.append(prior)
        if prior.weekday() < 5:
            break
        prior -= timedelta(days=1)
    return sorted(out)


def list_receipt_row(read: Mapping[str, Any], day: date, *, source: str = "poll") -> dict[str, Any]:
    """The ``dart_list_receipts.v1`` row of a whole read of ``day`` (module doc, "KR list receipts"),
    without ``ingested_at_ns`` (the commit sets it)."""
    fetched = int(read["fetched_at_ns"])
    return {
        "receipt_id": f"KR:{day.isoformat()}:{fetched}",
        "market": "KR",
        "list_date": day.isoformat(),
        "list_types": ",".join(KR_TYPES),
        "pages": int(read["pages"]),
        "rows_read": int(read["rows_read"]),
        "total_count": int(read["total_count"]),
        "fetched_at_ns": fetched,
        "completed_at_ns": int(read["completed_at_ns"]),
        "source": source,
        "source_id": SOURCE_KR,
        "available_at_ns": int(read["completed_at_ns"]),
    }


def commit_list_receipt(lake: Path, row: dict[str, Any], args, now_ns) -> dict[str, Any]:
    """The KST day of the fetch's partition: read → union → CAS commit → gc (``_open_commit``)."""
    day = datetime.fromtimestamp(row["fetched_at_ns"] / 1_000_000_000, KST).date().isoformat()
    partition = stockcore.canonical_partition(LIST_RECEIPTS_DATASET, day, market="KR")
    outcome = commit_partition(
        lake, LIST_RECEIPTS_DATASET, partition, [{**row, "ingested_at_ns": now_ns()}],
        writer_id=WRITER_ID, dry_run=args.dry_run, gc_args=args, now_ns=now_ns,
        label="poll_adverse_disclosures",
    )
    return {"partition": partition, "offered": outcome.rows, "added": len(outcome.added),
            "generation": outcome.generation}


def kr_events(
    kept: Sequence[Mapping[str, Any]],
    *,
    symbol_master: str,
    now_ns: int,
    own: set[str] | None = None,
    linked: Mapping[str, Sequence[str]] | None = None,
    link_revision: str | None = None,
) -> tuple[list[dict[str, Any]], list[str]]:
    """Event rows of the kept filings: the filer's own row when its code is in ``own`` (``None`` =
    every kept filing), and a copy on each preferred ``linked`` to the filer (module doc)."""
    linked = linked or {}
    wanted: list[tuple[str, str, Mapping[str, Any]]] = []  # (target code, source_event_id, row)
    for raw in kept:
        code = str(raw["stock_code"]).strip()
        rcept_no = str(raw.get("rcept_no") or "").strip()
        if not rcept_no:
            continue
        if own is None or code in own:
            wanted.append((code, rcept_no, raw))
        for preferred in linked.get(code, ()):
            wanted.append((preferred, f"{rcept_no}:{preferred}", raw))
    pairs = {(code, None) for code, _, _ in wanted}
    ids, unresolved = resolve_many(symbol_master, "KR", pairs, provider="kis", at_ns=now_ns)
    rows: list[dict[str, Any]] = []
    for code, event_id, raw in wanted:
        instrument = ids.get((code, None))
        if instrument is None:
            continue
        payload = {k: v for k, v in raw.items() if k != "_received_ns"}
        filer = str(raw["stock_code"]).strip()
        if code != filer:
            payload["issuer_link"] = {
                "issuer": filer,
                "source": LINK_SOURCE,
                "listing_revision": link_revision,
            }
        rows.append(
            event_row(
                source_id=SOURCE_KR,
                source_event_id=event_id,
                event_kind=EVENT_KIND,
                source_event_kind=str(raw["pblntf_ty"]),
                instrument_id=instrument,
                payload=payload,
                ingested_at_ns=now_ns,
                available_at_ns=int(raw["_received_ns"]),
            )
        )
    return rows, unresolved


def universe_symbols(doc: Any) -> set[str]:
    """The listing symbols of a ``stockbot_universe.v1`` document's members."""
    members = doc.get("members") if isinstance(doc, Mapping) else None
    if not isinstance(members, list):
        raise ValueError("no members list")
    out = set()
    for member in members:
        symbol = member.get("symbol") if isinstance(member, Mapping) else None
        if not isinstance(symbol, str) or not symbol.strip():
            raise ValueError("a member has no symbol")
        out.add(symbol.strip())
    return out


EPOCH = datetime(1970, 1, 1, tzinfo=UTC)
RECEIPTS_DATASET = "sec_fetch_receipts"
#: The 3.01 readings kept by accession (module doc, "US 3.01 readings").
LISTING_READINGS_FILE = "sec_301_readings.json"


def names_item(source_event_kind: str, item: str) -> bool:
    """Whether an 8-K's ``form:items`` (``8-K:3.01,9.01``) names ``item``."""
    form, _, items = source_event_kind.partition(":")
    return form.startswith("8-K") and item in [part.strip() for part in items.split(",")]


class RereadBudget:
    """How many kept readings of an older reader one run may read again (``0`` = all — the one-off
    ``merger_reread_us``). A reading the readers have since changed (``sec_listing_notice.READER_VERSION``)
    reaches the filings read before it a few a poll, never all in one 300 s run (INSTALL-20261104b root cause A:
    a reading kept by accession was reused forever, so a fixed reader never reached a filing read before)."""

    def __init__(self, limit: int) -> None:
        self.limit = limit
        self.used = 0

    def take(self) -> bool:
        if self.limit and self.used >= self.limit:
            return False
        self.used += 1
        return True


#: Kept readings of an older reader read again a poll ([`RereadBudget`]); ``--reread-per-run`` overrides.
REREAD_PER_RUN = 25


def stale(item: dict[str, Any] | None) -> bool:
    """Whether a kept reading was made by an older reader (``reader`` absent = before readers were versioned)."""
    return item is not None and int(item.get("reader") or 1) < sec_listing_notice.READER_VERSION


def public(item: dict[str, Any]) -> dict[str, Any]:
    """A kept reading as the payload carries it: without the reader's version (bookkeeping of the readings file),
    so a reading that reads the same as before writes the same payload — a re-observation, never a revision."""
    return {key: value for key, value in item.items() if key != "reader"}


def read_listing_notices(
    rows: list[dict[str, Any]],
    *,
    cik: int,
    fetch: Callable[[int, str, str], bytes],
    ledger: CallLedger,
    readings: dict[str, Any],
    reread: RereadBudget | None = None,
) -> list[str]:
    """Adds the ``item_301`` reading to each 8-K row naming Item 3.01, in place (module doc, "US 3.01
    readings"): a kept reading of the accession, else the primary document read and classified — kept when
    read. A kept reading of an older reader ([`stale`]) is read again while ``reread`` allows — kept anew only
    when the document is read (a failed read keeps the kept reading, never a downgrade). Returns what each one
    read."""
    notes: list[str] = []
    for row in rows:
        if not names_item(str(row.get("source_event_kind") or ""), "3.01"):
            continue
        accession = str(row["source_event_id"])
        payload = json.loads(row["payload_json"])
        document = str(payload.get("primaryDocument") or "")
        item = readings.get(accession)
        if stale(item) and reread is not None and document and reread.take() and ledger.reserve():
            try:
                fresh: bytes | None = fetch(cik, accession, document)
            except ProviderError:
                fresh = None  # a failed re-read keeps the kept reading (never a downgrade)
            if fresh is not None:
                item = readings[accession] = sec_listing_notice.reading(fresh, document)
        if item is None:
            raw, why = None, None
            if not document:
                why = "no primaryDocument in the submissions row"
            elif not ledger.reserve():
                why = f"SEC daily call cap {ledger.cap} reached"
            else:
                try:
                    raw = fetch(cik, accession, document)
                except ProviderError as exc:
                    why = str(exc)
            item = sec_listing_notice.reading(raw, document, why=why)
            if raw is not None:
                readings[accession] = item
        payload["item_301"] = public(item)
        # The lake checks a payload against serde_json's own serialization (non-ASCII as it is): a reading's evidence
        # quoting the filing (“ ”) written ASCII-escaped refused the whole commit (INSTALL-20261104b, 2026-11-04).
        encoded = canonical_json(payload)
        row["payload_json"] = encoded
        row["payload_sha256"] = hashlib.sha256(encoded.encode("utf-8")).hexdigest()
        notes.append(f"{accession}: 3.01 {item['class']}")
    return notes


#: The key a 1.01 reading is kept under beside the 3.01 readings (module doc, "US 1.01 readings").
MERGER_READING_PREFIX = "1.01:"
#: The items a pending cash merger is read from (module doc, "US 1.01 readings"): the payload key and the reader
#: of each — the agreement (1.01), its termination (1.02) and the company's acquisition (2.01).
MERGER_ITEMS: tuple[tuple[str, str, Callable[..., dict[str, Any]]], ...] = (
    ("1.01", "item_101", sec_listing_notice.merger_agreement_reading),
    ("1.02", "item_102", sec_listing_notice.termination_reading),
    ("2.01", "item_201", sec_listing_notice.acquisition_reading),
)


def read_merger_agreements(
    rows: list[dict[str, Any]],
    *,
    cik: int,
    fetch: Callable[[int, str, str], bytes],
    ledger: CallLedger,
    readings: dict[str, Any],
    reread: RereadBudget | None = None,
) -> list[str]:
    """Adds the ``item_101`` · ``item_102`` · ``item_201`` readings to each 8-K row naming Item 1.01 · 1.02 · 2.01,
    in place (module doc, "US 1.01 readings", O-30c): a kept reading of the accession (``<item>:<accession>`` in
    the 3.01 readings file), else the primary document read once for the row — kept when read. Kept readings of
    an older reader ([`stale`]) are read again from the same one document while ``reread`` allows (one budget
    unit a document); a failed read keeps them. Returns what each one read."""
    notes: list[str] = []
    for row in rows:
        kind = str(row.get("source_event_kind") or "")
        wanted = [entry for entry in MERGER_ITEMS if names_item(kind, entry[0])]
        if not wanted:
            continue
        accession = str(row["source_event_id"])
        payload = json.loads(row["payload_json"])
        document = str(payload.get("primaryDocument") or "")
        kept = {item_no: readings.get(f"{item_no}:{accession}") for item_no, _, _ in wanted}
        missing = any(item is None for item in kept.values())
        refresh = (
            any(stale(item) for item in kept.values())
            and reread is not None
            and bool(document)
            and reread.take()
        )
        raw: bytes | None = None
        why: str | None = None
        if missing or refresh:
            if not document:
                why = "no primaryDocument in the submissions row"
            elif not ledger.reserve():
                why = f"SEC daily call cap {ledger.cap} reached"
            else:
                try:
                    raw = fetch(cik, accession, document)
                except ProviderError as exc:
                    why = str(exc)
        for item_no, field, reader in wanted:
            key = f"{item_no}:{accession}"
            item = kept[item_no]
            if item is None or (refresh and stale(item) and raw is not None):
                fresh = reader(raw, document, why=why)
                if raw is not None:
                    readings[key] = fresh
                    item = fresh
                elif item is None:
                    item = fresh
            payload[field] = public(item)
            notes.append(f"{accession}: {item_no} {item['class']}")
        # The lake checks a payload against serde_json's own serialization (non-ASCII as it is): a reading's evidence
        # quoting the filing (“ ”) written ASCII-escaped refused the whole commit (INSTALL-20261104b, 2026-11-04).
        encoded = canonical_json(payload)
        row["payload_json"] = encoded
        row["payload_sha256"] = hashlib.sha256(encoded.encode("utf-8")).hexdigest()
    return notes


LIST_RECEIPTS_DATASET = "dart_list_receipts"


def accepted_ns(text: Any) -> int | None:
    """SEC ``acceptanceDateTime`` (``2026-10-06T16:05:09.000Z``) → ns since the epoch, exactly; ``None``
    when it does not parse."""
    try:
        moment = datetime.fromisoformat(str(text).replace("Z", "+00:00"))
    except ValueError:
        return None
    if moment.tzinfo is None:
        return None
    return (moment - EPOCH) // timedelta(microseconds=1) * 1_000


def receipt_rows(
    provider: SecEventsProvider,
    body: Mapping[str, Any],
    report: NormalizedEvents,
    tickers: Sequence[str],
    *,
    symbol_master: str,
    fetched_at_ns: int,
    since: str,
    source: str,
) -> tuple[list[dict[str, Any]], str | None]:
    """The ``sec_fetch_receipts.v1`` row of one filer read (module doc, "US receipts") — at most one, for
    the instrument every filing of ``report`` landed on — without ``ingested_at_ns`` (the commit sets
    it); the second item says why there is none."""
    if report.unresolved_rows:
        return [], f"{report.unresolved_rows} filing(s) resolved to no instrument"
    filings = body.get("filings") if isinstance(body, Mapping) else None
    recent = (filings or {}).get("recent") or {}
    count = len(recent.get("accessionNumber") or [])
    accepted = [ns for ns in map(accepted_ns, recent.get("acceptanceDateTime") or []) if ns is not None]
    if count and len(accepted) != count:
        return [], "acceptanceDateTime unreadable for some filings"
    names = body.get("tickers") if isinstance(body, Mapping) else None
    # The events normaliser's own resolve, at the fetch (the filer's tickers, as it reads them).
    instrument_id = provider._resolve(list(names or []), fetched_at_ns, NormalizedEvents())
    if instrument_id is None:
        return [], "no single instrument for the filer at the fetch"
    elsewhere = sorted({row["instrument_id"] for row in report.rows} - {instrument_id})
    if elsewhere:
        return [], f"filings resolved to {'/'.join(elsewhere)}, not {instrument_id}"
    verdicts = stockcore.symbol_resolve(
        symbol_master, "US", sorted(tickers), provider=provider.provider_id, at_ns=fetched_at_ns
    )
    named = [v.get("symbol") for v in verdicts if v.get("instrument_id") == instrument_id]
    ticker = next((str(name) for name in named if name), sorted(tickers)[0])
    return [{
        "receipt_id": f"US:{instrument_id}:{fetched_at_ns}",
        "market": "US",
        "instrument_id": instrument_id,
        "ticker": ticker,
        "cik": int(provider.cik),
        "fetched_at_ns": fetched_at_ns,
        "recent_from_ns": min(accepted) if accepted else None,
        "recent_count": count,
        "recent_truncated": bool((filings or {}).get("files")),
        "since_date": since,
        "source": source,
        "source_id": provider.provider_id,
        "available_at_ns": fetched_at_ns,
    }], None


def commit_receipts(lake: Path, rows: list[dict[str, Any]], args, now_ns) -> list[dict[str, Any]]:
    """Per New York day: read → union → CAS commit → gc (``_open_commit``), every row ingested now."""
    from zoneinfo import ZoneInfo

    new_york = ZoneInfo("America/New_York")
    ingested = now_ns()
    by_partition: dict[str, list[dict[str, Any]]] = {}
    for row in rows:
        day = datetime.fromtimestamp(row["fetched_at_ns"] / 1_000_000_000, new_york).date().isoformat()
        partition = stockcore.canonical_partition(RECEIPTS_DATASET, day, market="US")
        by_partition.setdefault(partition, []).append({**row, "ingested_at_ns": ingested})
    out = []
    for partition, part in sorted(by_partition.items()):
        outcome = commit_partition(
            lake, RECEIPTS_DATASET, partition, part, writer_id=WRITER_ID, dry_run=args.dry_run,
            gc_args=args, now_ns=now_ns, label="poll_adverse_disclosures",
        )
        out.append({"partition": partition, "offered": outcome.rows, "added": len(outcome.added),
                    "generation": outcome.generation})
    return out


def sec_cik(ciks: Mapping[str, int], ticker: str) -> int | None:
    """The filer of a listing symbol in SEC's ticker table — class shares are ``BRK-B`` there,
    ``BRK.B`` in the master and ``BRK/B`` at KIS."""
    upper = ticker.upper()
    for spelling in (upper, upper.replace(".", "-"), upper.replace("/", "-")):
        if spelling in ciks:
            return ciks[spelling]
    return None


def fetch_submissions(
    sec: SecClient, provider: SecEventsProvider, request: RawRequest, now_ns: Callable[[], int]
) -> RawBatch:
    """``SecEventsProvider.fetch`` through the paced, retrying client: same payload, same checks."""
    body, sha = sec.get_json(SUBMISSIONS_URL.format(cik=provider.cik))
    completed = now_ns()
    if not isinstance(body, dict) or str(body.get("cik", "")).lstrip("0") != str(provider.cik):
        raise ProviderError("SEC response CIK does not match request")
    filing_records(body)
    payload = RawPayload(provider.endpoint, {"cik": str(provider.cik)}, body, sha, completed)
    return RawBatch(provider.provider_id, provider.version, request, (payload,))


def recent_misses_since(body: Mapping[str, Any], since: str) -> bool:
    """``filings.recent`` was cut (older pages listed in ``filings.files``) after ``since``: the
    filer's filings between ``since`` and the oldest recent one were not read."""
    filings = body.get("filings")
    if not isinstance(filings, Mapping) or not filings.get("files"):
        return False
    days = [d for d in (filings.get("recent") or {}).get("filingDate") or [] if isinstance(d, str)]
    return bool(days) and min(d[:10] for d in days) > since


def us_cik_map(client: SecClient, cache: Path, today: str) -> dict[str, int]:
    doc = read_json(cache)
    if isinstance(doc, dict) and doc.get("date") == today and isinstance(doc.get("tickers"), dict):
        return {str(k): int(v) for k, v in doc["tickers"].items()}
    tickers, _sha = client.tickers()
    mapping = {ticker: cik for ticker, (cik, _title) in tickers.items()}
    cache.parent.mkdir(parents=True, exist_ok=True)
    atomic_write_json(cache, {"date": today, "tickers": mapping})
    return mapping


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter
    )
    parser.add_argument("--market", required=True, choices=["KR", "US"])
    parser.add_argument("--hot-demand", action="append", default=[], help="hot_demand.v1.json (repeatable)")
    parser.add_argument("--symbols", default="", help="extra targets, comma separated")
    parser.add_argument(
        "--all-listed", action="store_true",
        help="KR: keep every listed company's filings — the default since 2026-10-14 (kept for old command lines)",
    )
    parser.add_argument(
        "--targets-only", action="store_true",
        help="KR: keep the targets' filings alone (no list receipt: the lake would not hold the day's list)",
    )
    parser.add_argument("--lake-root", required=True, help="…/lake/canonical")
    parser.add_argument("--symbol-master", required=True, help="symbol master lake root (canonical)")
    parser.add_argument("--state-dir", required=True, help="call ledger · SEC ticker cache")
    parser.add_argument(
        "--listing-history",
        help="KR preferred → issuer link: the KRX listing history (kr_listing_history.v1). "
        "Default = <state-dir>/symbol_master/kr_listing_history.json",
    )
    parser.add_argument("--api-key-env", default="DART_API_KEY")
    parser.add_argument("--user-agent-env", default="SEC_USER_AGENT")
    parser.add_argument("--daily-cap", type=int, default=None)
    # The runner's 8-K no-news window reaches back to a pullback start weeks ago and needs receipts
    # whose since_date is no later (SB-54, c2): the runner's POLL_HISTORY_DAYS. SEC calls are the same
    # (one submissions read per filer, since only filters it); the re-offered rows are a union.
    parser.add_argument("--us-since-days", type=int, default=100)
    parser.add_argument(
        "--us-near-per-run",
        type=int,
        default=US_NEAR_PER_RUN,
        help="US: ready candidates read per poll, rotating (module doc, 'US budget'); 0 = all",
    )
    parser.add_argument(
        "--us-since",
        help="US: filings on or after this date (YYYY-MM-DD) — a backfill window; overrides --us-since-days",
    )
    parser.add_argument(
        "--universe",
        action="append",
        default=[],
        help="US: every member of this stockbot_universe.v1 file (or of the version valid today in a "
        "versions folder) is a target (repeatable) — the universe-wide filing record, beside the hot-demand poll",
    )
    parser.add_argument(
        "--reread-per-run",
        type=int,
        default=REREAD_PER_RUN,
        help="US: kept readings of an older reader read again this run (0 = all — the one-off merger_reread_us)",
    )
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--dry-run", dest="dry_run", action="store_true")
    mode.add_argument("--commit", dest="dry_run", action="store_false")
    parser.set_defaults(dry_run=True)
    add_gc_arguments(parser)
    return parser


def _commit(lake: Path, rows: list[dict[str, Any]], args, now_ns) -> list[dict[str, Any]]:
    """Per partition: read → merge (first receipt stands) → CAS commit → gc (`_open_commit`)."""
    out = []
    for partition, part in sorted(events_layout.group_by_partition(rows).items()):
        outcome = commit_partition(
            lake, "events", partition, part, writer_id=WRITER_ID, dry_run=args.dry_run,
            gc_args=args, now_ns=now_ns, label="poll_adverse_disclosures",
        )
        out.append({"partition": partition, "offered": outcome.rows, "added": len(outcome.added),
                    "generation": outcome.generation, "notes": outcome.notes})
    return out


def main(
    argv: Sequence[str] | None = None,
    *,
    client: httpx.Client | None = None,
    environ: Mapping[str, str] | None = None,
    now_ns: Callable[[], int] = time.time_ns,
) -> int:
    args = build_parser().parse_args(argv)
    # KR keeps every listed filing unless told otherwise (module doc, "KR list receipts").
    args.all_listed = args.market == "KR" and not args.targets_only
    env = os.environ if environ is None else environ
    started = now_ns()
    summary: dict[str, Any] = {"job": "poll_adverse_disclosures", "market": args.market, "dry_run": args.dry_run}

    def done(code: int, **extra: Any) -> int:
        summary.update(extra)
        print(json.dumps(summary, ensure_ascii=False))
        return code

    try:
        demand = read_hot_demand(args.hot_demand, now_ns=started)
    except HotDemandError as exc:
        return done(EXIT_SOURCE, error=str(exc))
    if demand.notes:
        summary.setdefault("notes", []).extend(demand.notes)
    if demand.sources:
        summary["hot_demand_as_of"] = iso_ns(demand.as_of_ns)
    try:
        targets = set(demand.targets(args.market))
        core = set(demand.core(args.market))
    except (ValueError, KeyError) as exc:
        return done(EXIT_SOURCE, error=str(exc))
    symbols = {s.strip() for s in args.symbols.split(",") if s.strip()}
    targets |= symbols
    core |= symbols
    if args.universe and args.market != "US":
        return done(EXIT_SOURCE, error="--universe is US only")
    for path in args.universe:
        try:
            resolved = resolve_universe_path(path)
            members = universe_symbols(read_json(resolved))
        except ValueError as exc:
            return done(EXIT_SOURCE, error=f"universe unreadable: {path}: {exc}")
        summary.setdefault("universe", []).append(
            {"path": path, "version": resolved.name, "members": len(members)}
        )
        targets |= members
        core |= members
    if args.market == "US":
        polled, rotation = near_slice(sorted(targets - core), args.us_near_per_run, started)
        targets = core | set(polled)
        summary["near_rotation"] = rotation
    summary["targets"] = len(targets)
    if not targets and not args.all_listed:
        return done(EXIT_OK, rows=0)
    lake = Path(args.lake_root)
    try:
        events_layout.require_migrated(lake)
    except (events_layout.LayoutPending, OSError, ValueError) as exc:
        return done(EXIT_LAKE, error=str(exc))
    owned = client is None
    receipt_list: list[dict[str, Any]] = []
    list_receipt: dict[str, Any] | None = None
    prior_marker: Path | None = None
    http = client if client is not None else httpx.Client()
    try:
        if args.market == "KR":
            day = datetime.fromtimestamp(started / 1_000_000_000, KST).date()
            ledger = CallLedger(
                Path(args.state_dir) / "disclosure_poll" / f"KR_{day.isoformat()}.json",
                args.daily_cap or 4_000,
            )
            history = Path(
                args.listing_history
                or Path(args.state_dir) / "symbol_master" / "kr_listing_history.json"
            )
            try:
                links, _unlinked, _base, link_revision = issuer_links(read_json(history), day)
                summary["issuer_links"] = {"history": str(history), "revision": link_revision}
            except (OSError, ValueError) as exc:
                links, link_revision = {}, None
                summary["issuer_links"] = {"history": str(history), "unused": str(exc)}
            linked = linked_targets(links, targets, all_listed=args.all_listed)
            key = env.get(args.api_key_env, "")
            try:
                dart = DartClient(key, http, now_ns=now_ns)
                kept, notes, read = kr_rows(
                    dart, day, targets | set(linked), all_listed=args.all_listed, ledger=ledger
                )
            except ProviderError as exc:
                return done(EXIT_SOURCE, error=str(exc), calls_today=ledger.calls)
            if read is not None and args.all_listed:
                list_receipt = list_receipt_row(read, day)
            # KR tender offers (module doc): the day's 공개매수 filings beside the I · B lists, outside the list receipt.
            tender_path = Path(args.state_dir) / "disclosure_poll" / TENDER_READINGS_FILE
            kept_tender = read_json(tender_path)
            tender_readings: dict[str, Any] = dict(kept_tender) if isinstance(kept_tender, dict) else {}
            tender_before = dict(tender_readings)
            tender_reread = RereadBudget(args.reread_per_run)
            try:
                tender, tender_notes = kr_tender_rows(
                    dart, day, targets | set(linked), all_listed=args.all_listed, ledger=ledger,
                    readings=tender_readings, reread=tender_reread,
                )
                kept.extend(tender)
                notes.extend(tender_notes)
            except ProviderError as exc:
                summary["tender_offers"] = f"not read: {exc}"
            # The evening before (module doc, "KR evening filings"): once a morning, before 09:00.
            marker = Path(args.state_dir) / "disclosure_poll" / f"KR_{day.isoformat()}.prior.json"
            started_kst = datetime.fromtimestamp(started / 1_000_000_000, KST)
            if started_kst.hour < 9 and not marker.exists():
                evening: list[str] = []
                try:
                    for prior in prior_days(day):
                        more, more_notes, _ = kr_rows(
                            dart, prior, targets | set(linked), all_listed=args.all_listed, ledger=ledger
                        )
                        # The tender offers apart (O-30e): their failure never drops the evening's I · B rows —
                        # the protective exits' own source.
                        try:
                            offers, offer_notes = kr_tender_rows(
                                dart, prior, targets | set(linked), all_listed=args.all_listed, ledger=ledger,
                                readings=tender_readings, reread=tender_reread,
                            )
                            more.extend(offers)
                            more_notes.extend(offer_notes)
                        except ProviderError as exc:
                            more_notes.append(f"tender not read: {exc}")
                        kept.extend(more)
                        evening.append(f"{prior.isoformat()}: {len(more)} kept ({'; '.join(more_notes)})")
                    prior_marker = marker
                except ProviderError as exc:
                    evening.append(f"not read: {exc}")
                summary["evening"] = evening
            if tender_readings != tender_before and not args.dry_run:
                tender_path.parent.mkdir(parents=True, exist_ok=True)
                atomic_write_json(tender_path, tender_readings)
            rows, unresolved = kr_events(
                kept,
                symbol_master=args.symbol_master,
                now_ns=now_ns(),
                own=None if args.all_listed else targets,
                linked=linked,
                link_revision=link_revision,
            )
            summary.update(
                pages=notes,
                calls_today=ledger.calls,
                unresolved=unresolved[:20],
                linked_preferred=sum(len(v) for v in linked.values()),
            )
        else:
            from zoneinfo import ZoneInfo

            day = datetime.fromtimestamp(started / 1_000_000_000, ZoneInfo("America/New_York")).date()
            ledger = CallLedger(
                Path(args.state_dir) / "disclosure_poll" / f"US_{day.isoformat()}.json",
                args.daily_cap or 20_000,
            )
            agent = env.get(args.user_agent_env, "")
            try:
                sec = SecClient(agent, http)
                if not ledger.reserve():
                    raise ProviderError(f"SEC daily call cap {ledger.cap} reached")
                ciks = us_cik_map(sec, Path(args.state_dir) / "disclosure_poll" / "sec_tickers.json",
                                  day.isoformat())
            except ProviderError as exc:
                return done(EXIT_SOURCE, error=str(exc))
            since = args.us_since or (day - timedelta(days=args.us_since_days)).isoformat()
            rows = []
            by_cik: dict[int, list[str]] = {}
            missing = []
            for ticker in sorted(targets):
                cik = sec_cik(ciks, ticker)
                if cik is None:
                    missing.append(ticker)
                else:
                    by_cik.setdefault(cik, []).append(ticker)
            kinds: dict[str, int] = {}
            receipt_source = "backfill" if (args.universe or args.us_since) else "poll"
            unresolved_rows = 0
            short_window: list[str] = []
            readings_path = Path(args.state_dir) / "disclosure_poll" / LISTING_READINGS_FILE
            kept = read_json(readings_path)
            readings: dict[str, Any] = dict(kept) if isinstance(kept, dict) else {}
            # Compared whole, not by count: a kept reading replaced (a cash-out re-read that now states the cash a
            # share) changes no count and must still be written, or the next poll writes the old one back.
            readings_before = dict(readings)
            reread = RereadBudget(args.reread_per_run)
            previous = os.environ.get(args.user_agent_env)
            os.environ[args.user_agent_env] = agent  # SecEventsProvider reads the name from the process env
            try:
                # One submissions read per filer (share classes share a CIK), paced and retried by SecClient
                # (SEC fair access: under 10 requests a second, 429/503 honoured).
                for cik, tickers in sorted(by_cik.items()):
                    if not ledger.reserve():
                        summary.setdefault("notes", []).append(f"SEC daily call cap {ledger.cap} reached")
                        break
                    try:
                        provider = SecEventsProvider(
                            http, cik=cik, symbol_master=args.symbol_master,
                            user_agent_env=args.user_agent_env, since=since, now_ns=now_ns,
                        )
                        raw = fetch_submissions(sec, provider, RawRequest("US", day.isoformat()), now_ns)
                        fetched_at_ns = now_ns()
                        report = provider.normalize_report(raw)
                    except (ProviderError, ValueError) as exc:
                        summary.setdefault("failed", []).append(f"{'/'.join(tickers)}: {exc}")
                        continue
                    # SB-54: what this read covered, only for a response that normalised.
                    try:
                        receipts, why = receipt_rows(
                            provider, raw.payloads[0].body, report, tickers,
                            symbol_master=args.symbol_master, fetched_at_ns=fetched_at_ns,
                            since=since, source=receipt_source,
                        )
                    except (RuntimeError, ValueError) as exc:
                        receipts, why = [], str(exc)
                    if why:
                        summary.setdefault("no_receipt", []).append(f"{'/'.join(tickers)}: {why}")
                    receipt_list.extend(receipts)
                    if recent_misses_since(raw.payloads[0].body, since):
                        short_window.append("/".join(tickers))
                    unresolved_rows += report.unresolved_rows
                    # Item 3.01: the filing's text decides delisting or transfer (module doc).
                    listing_notes = read_listing_notices(
                        report.rows, cik=cik, fetch=sec.document, ledger=ledger, readings=readings, reread=reread
                    )
                    if listing_notes:
                        summary.setdefault("item_301", []).extend(listing_notes)
                    # Item 1.01: a cash merger of the company's shares narrows new entries (O-30c).
                    merger_notes = read_merger_agreements(
                        report.rows, cik=cik, fetch=sec.document, ledger=ledger, readings=readings, reread=reread
                    )
                    if merger_notes:
                        summary.setdefault("item_101", []).extend(merger_notes)
                    for row in report.rows:
                        kinds[row["event_kind"]] = kinds.get(row["event_kind"], 0) + 1
                    rows.extend(report.rows)
            finally:
                if previous is None:
                    os.environ.pop(args.user_agent_env, None)
                else:
                    os.environ[args.user_agent_env] = previous
            if readings != readings_before and not args.dry_run:
                readings_path.parent.mkdir(parents=True, exist_ok=True)
                atomic_write_json(readings_path, readings)
            summary.update(
                rereads=reread.used,
                calls_today=ledger.calls,
                since=since,
                filers=len(by_cik),
                event_kinds=kinds,
                unresolved_rows=unresolved_rows,
                no_cik=len(missing),
                no_cik_sample=missing[:20],
                # filings.recent holds the newest ~1,000; older ones sit in filings.files pages this
                # job does not read — those filers' records before the oldest recent one are absent.
                recent_window_short=len(short_window),
                recent_window_short_sample=short_window[:20],
            )
        try:
            partitions = _commit(lake, rows, args, now_ns)
        except (ValueError, RuntimeError, OSError) as exc:
            return done(EXIT_LAKE, error=str(exc), rows=len(rows))
        if args.market == "US" and receipt_list:
            # After the events: a receipt never says "read" for filings the lake does not hold.
            try:
                summary["receipts"] = commit_receipts(lake, receipt_list, args, now_ns)
            except (ValueError, RuntimeError, OSError) as exc:
                return done(EXIT_LAKE, error=f"receipts: {exc}", rows=len(rows), partitions=partitions)
        if args.market == "KR" and list_receipt is not None:
            # After the events, as the US receipts.
            try:
                summary["list_receipt"] = commit_list_receipt(lake, list_receipt, args, now_ns)
            except (ValueError, RuntimeError, OSError) as exc:
                return done(EXIT_LAKE, error=f"list receipt: {exc}", rows=len(rows), partitions=partitions)
        if prior_marker is not None and not args.dry_run:
            # After the events: the evening's filings are in the lake.
            prior_marker.parent.mkdir(parents=True, exist_ok=True)
            atomic_write_json(prior_marker, {"read_at_ns": now_ns()})
        return done(EXIT_OK, rows=len(rows), partitions=partitions)
    finally:
        if owned:
            http.close()


if __name__ == "__main__":
    raise SystemExit(main())
