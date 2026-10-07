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
decided), and ``ENTRY_NEAR_CANDIDATE`` whose scenario is ready
(``priority`` 1) — the same set the VI poll reads — plus ``--symbols``. A stale document is still
followed (dropping the protection of open positions because the producer went quiet would be the
worse error) and the run says so.

**KR** — DART ``list.json`` for the KST date, filing types ``I`` (거래소공시: 감사의견·횡령/배임·상장폐지·
부도·거래정지·조회공시) and ``B`` (주요사항보고: 감자·유상증자·회생 …) — the ⑤ seven and the A11 five
are filed under these two — every page, all companies (one query per type instead of one per target);
rows whose ``stock_code`` is a target are kept (``--all-listed`` keeps every listed one).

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
``acceptanceDateTime`` (EXACT, `STRATEGY.md` §9), replay = first receipt.

**Budget** — a call ledger per market and local date (``<state>/disclosure_poll/<M>_<date>.json``):
a poll that would pass ``--daily-cap`` stops before calling (KR default 4,000 of DART's 20,000/day;
US default 20,000 under SEC's 10/s, paced 0.12 s). Credentials by **name** only: ``DART_API_KEY``,
``SEC_USER_AGENT``.

Exit 0 = done (also: no targets), 2 = source/budget failure, 3 = lake failure.
"""

from __future__ import annotations

import argparse
import json
import os
import time
from collections.abc import Callable, Iterable, Mapping, Sequence
from datetime import date, datetime, timedelta, timezone
from pathlib import Path
from typing import Any

import httpx

from .. import events_layout
from ..fsio import atomic_write_json, read_json
from ..manifest import add_gc_arguments
from ..normalize.events import event_row
from ..providers.base import ProviderError, RawRequest
from ..providers.kr.dart_client import PAGE_COUNT, DartClient, yyyymmdd
from ..providers.symbols import resolve_many
from ..providers.us.sec_client import SecClient
from ..providers.us.sec_events import SecEventsProvider
from ._open_commit import commit_partition
from .ingest_acc_inputs import LINK_SOURCE, issuer_links

KST = timezone(timedelta(hours=9))
SOURCE_KR = "dart_list_poll"
EVENT_KIND = "DISCLOSURE_FILED"
WRITER_ID = "stockbot_io.poll_adverse_disclosures"
KR_TYPES = ("I", "B")
TARGET_REASONS = {"OPEN_POSITION", "PENDING_ORDER", "PENDING_ENTRY"}
SCENARIO_READY = 1
HOT_DEMAND_STALE_NS = 120 * 1_000_000_000
EXIT_OK, EXIT_SOURCE, EXIT_LAKE = 0, 2, 3


def targets_of(documents: Iterable[Mapping[str, Any]], market: str) -> list[str]:
    """``hot_demand.v1`` claims that hold or can take risk in ``market`` (module doc), sorted."""
    out: set[str] = set()
    for doc in documents:
        if doc.get("schema") != "hot_demand.v1":
            raise ValueError("not a hot_demand.v1 document")
        for entry in doc.get("entries") or []:
            if entry.get("market") != market:
                continue
            reason = entry.get("reason")
            ready = reason == "ENTRY_NEAR_CANDIDATE" and entry.get("priority") == SCENARIO_READY
            if reason in TARGET_REASONS or ready:
                out.add(str(entry["instrument_id"]))
    return sorted(out)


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
) -> tuple[list[dict[str, Any]], list[str]]:
    """DART filings of ``day`` (types I, B, every page) kept for the targets → ``(rows, notes)``.
    ``targets`` includes the issuers of target preferreds (their filings are copied, `kr_events`)."""
    kept: list[dict[str, Any]] = []
    notes: list[str] = []
    for pblntf_ty in KR_TYPES:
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
                    "page_no": str(page),
                    "page_count": str(PAGE_COUNT),
                },
            )
            for row in body.get("list", []):
                code = str(row.get("stock_code") or "").strip()
                if not code or not (all_listed or code in targets):
                    continue
                kept.append({**row, "pblntf_ty": pblntf_ty, "_received_ns": received})
            try:
                total = int(body.get("total_page") or 1)
            except (TypeError, ValueError):
                raise ProviderError("DART list.json: total_page is not an integer") from None
            if page >= total or not body.get("list"):
                break
            page += 1
        notes.append(f"{pblntf_ty}: {page} page(s)")
    return kept, notes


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
    parser.add_argument("--all-listed", action="store_true", help="KR: keep every listed company's filings")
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
    parser.add_argument("--us-since-days", type=int, default=3)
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
    env = os.environ if environ is None else environ
    started = now_ns()
    summary: dict[str, Any] = {"job": "poll_adverse_disclosures", "market": args.market, "dry_run": args.dry_run}

    def done(code: int, **extra: Any) -> int:
        summary.update(extra)
        print(json.dumps(summary, ensure_ascii=False))
        return code

    documents = []
    for path in args.hot_demand:
        doc = read_json(Path(path))
        if not isinstance(doc, dict):
            return done(EXIT_SOURCE, error=f"hot demand unreadable: {path}")
        if started - int(doc.get("produced_at_ns") or 0) > HOT_DEMAND_STALE_NS:
            summary.setdefault("notes", []).append(f"{path}: stale hot demand — following the last set")
        documents.append(doc)
    try:
        targets = set(targets_of(documents, args.market))
    except (ValueError, KeyError) as exc:
        return done(EXIT_SOURCE, error=str(exc))
    targets |= {s.strip() for s in args.symbols.split(",") if s.strip()}
    summary["targets"] = len(targets)
    if not targets and not args.all_listed:
        return done(EXIT_OK, rows=0)
    lake = Path(args.lake_root)
    try:
        events_layout.require_migrated(lake)
    except (events_layout.LayoutPending, OSError, ValueError) as exc:
        return done(EXIT_LAKE, error=str(exc))
    owned = client is None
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
                kept, notes = kr_rows(
                    dart, day, targets | set(linked), all_listed=args.all_listed, ledger=ledger
                )
            except ProviderError as exc:
                return done(EXIT_SOURCE, error=str(exc), calls_today=ledger.calls)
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
            since = (day - timedelta(days=args.us_since_days)).isoformat()
            rows = []
            missing = sorted(t for t in targets if t.upper() not in ciks)
            previous = os.environ.get(args.user_agent_env)
            os.environ[args.user_agent_env] = agent  # SecEventsProvider reads the name from the process env
            try:
                for ticker in sorted(targets - set(missing)):
                    if not ledger.reserve():
                        summary.setdefault("notes", []).append(f"SEC daily call cap {ledger.cap} reached")
                        break
                    try:
                        provider = SecEventsProvider(
                            http, cik=ciks[ticker.upper()], symbol_master=args.symbol_master,
                            user_agent_env=args.user_agent_env, since=since, now_ns=now_ns,
                        )
                        report = provider.normalize_report(provider.fetch(RawRequest("US", day.isoformat())))
                    except (ProviderError, ValueError) as exc:
                        summary.setdefault("failed", []).append(f"{ticker}: {exc}")
                        continue
                    rows.extend(report.rows)
            finally:
                if previous is None:
                    os.environ.pop(args.user_agent_env, None)
                else:
                    os.environ[args.user_agent_env] = previous
            summary.update(calls_today=ledger.calls, no_cik=missing[:20])
        try:
            partitions = _commit(lake, rows, args, now_ns)
        except (ValueError, RuntimeError, OSError) as exc:
            return done(EXIT_LAKE, error=str(exc), rows=len(rows))
        return done(EXIT_OK, rows=len(rows), partitions=partitions)
    finally:
        if owned:
            http.close()


if __name__ == "__main__":
    raise SystemExit(main())
