#!/usr/bin/env python3
"""Expected outputs for ``tests/segment_facts_parity.rs``: what the Python producer makes of each document.

    C:\\stock\\venv-dev\\Scripts\\python.exe -X utf8 -B rust/stock-analysis/tests/fixtures/segment_facts/gen_segment_facts.py

Run from the worktree root (the script puts the root on ``sys.path``; no env file, no network, no data).
For each fixture under ``documents/`` (hand-written in the shapes SEC serves: a Workiva 10-Q, a browser-
serialized 10-K, an HTML 10-K without inline XBRL, a CRLF document, the reason and failure paths) and
for the real SEC documents already in the repository (``tests/unit/fixtures/sec_301/*.htm``,
``rust/stock-analysis/tests/fixtures/customers_us/*.htm``, read from ``git show HEAD:`` so the bytes are
the checkout's), it records:

* the ``HTMLParser(convert_charrefs=True)`` event stream (start tag with ``getpos()`` and attributes, end
  tag, merged text; an exception last) — its sha256 and length;
* ``extract_segment_records(document, filing)``: every ``UsResearchRecord.to_dict()`` as compact JSON
  (``ensure_ascii=False``, no key sorting — the key order is part of the contract), or the class of the
  exception it raised;

and for component cases ``build_segment_component`` over a stub submissions client (a ``None``
document = a fetch that raises), the component's ``to_dict()`` (its sha256, and the dict with each
record replaced by its id); the filing selection
(``parse_sec_filings``); ``decode_inline_number`` and ``date.fromisoformat`` on edge inputs; the event
lists of small markup cases; ``html.unescape`` and ``str.casefold`` on edge inputs. Every record and
component goes through its ``from_dict`` first.

One rule is run as the Rust producer has it, not as the Python wrote it (lead decision 2026-10-18): a
currency unit is a measure in ``{http://www.xbrl.org/2003/iso4217}`` exactly — the Python
``re.fullmatch(r"\\{http://www.xbrl.org/2003/iso4217\\}[A-Z]{3}", …)`` leaves its dots unescaped. The
extractor runs with that pattern escaped (``exact_iso4217``); a document or component whose output the
original pattern changes carries ``divergence`` (a component: ``divergences``) =
``ISO4217_EXACT_NAMESPACE`` with the Python's own output beside it. A second one is applied to the
component: its failure line names each failed document's cause (``원문 수집/해석 실패 1/4건
(<accession> <cause>)`` — the Rust reader's cause, here ``SEC_DOCUMENT_NOT_FETCHED`` for a document
the case does not hold, or ``XBRL_EXTRACT_<class>``); the Python swallowed its fetch errors and stops
at ``건``. Such a component's ``divergences`` hold ``FAILURE_CAUSES`` with the Python's own
``blank_reason``.

Writes ``expected.json`` next to this file.
"""
from __future__ import annotations

import contextlib
import hashlib
import html
import inspect
import json
import re
import subprocess
import sys
from datetime import date
from html.parser import HTMLParser
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[3].parent
sys.path.insert(0, str(ROOT))

import stockbot.markets.us.sources.sec_research as sec_research  # noqa: E402
from stockbot.markets.us.sources.inline_xbrl_numbers import decode_inline_number  # noqa: E402
from stockbot.markets.us.sources.sec_research import (  # noqa: E402
    build_segment_component,
    extract_segment_records,
)
from stockbot.markets.us.sources.sec_submissions import SecFiling, parse_sec_filings  # noqa: E402
from stockbot.shared.contracts.us_research import UsResearchComponent, UsResearchRecord  # noqa: E402

DOCS = "rust/stock-analysis/tests/fixtures/segment_facts/documents"

PY_ISO4217 = r"\{http://www.xbrl.org/2003/iso4217\}[A-Z]{3}"
EXACT_ISO4217 = re.escape("{http://www.xbrl.org/2003/iso4217}") + "[A-Z]{3}"
DIVERGENCE = "ISO4217_EXACT_NAMESPACE"
FAILURE_CAUSES = "FAILURE_CAUSES"
NOT_HELD = "SEC_DOCUMENT_NOT_FETCHED"  # the reader's cause of a document it does not hold
EXTRACT_PREFIX = "XBRL_EXTRACT_"
# The patch must find the pattern it replaces, or it would silently change nothing.
assert PY_ISO4217 in inspect.getsource(sec_research.extract_segment_records)


class _ExactIso4217:
    """``re`` for the extractor, its iso4217 pattern escaped."""

    def __getattr__(self, name):
        return getattr(re, name)

    @staticmethod
    def fullmatch(pattern, string, flags=0):
        return re.fullmatch(EXACT_ISO4217 if pattern == PY_ISO4217 else pattern, string, flags)


@contextlib.contextmanager
def exact_iso4217(on: bool = True):
    held = sec_research.re
    if on:
        sec_research.re = _ExactIso4217()
    try:
        yield
    finally:
        sec_research.re = held


def dumps(value) -> str:
    return json.dumps(value, ensure_ascii=False, separators=(",", ":"))


def filing(cik: int, accession: str, document: str, *, form: str = "10-Q", filed: str = "2026-05-01",
           accepted: str = "2026-05-01T12:00:00+00:00") -> dict:
    return {
        "accession_number": accession, "filed_date": filed, "accepted_at": accepted, "form": form,
        "archive_url": f"https://www.sec.gov/Archives/edgar/data/{cik}/{accession.replace('-', '')}/{document}",
    }


def sec_filing(meta: dict) -> SecFiling:
    return SecFiling(report_date=None, primary_document=meta["archive_url"].rsplit("/", 1)[-1], items=(), **meta)


ACME = 1234567


def acme(n: int, document: str, **kwargs) -> dict:
    return filing(ACME, f"0001234567-26-{n:06d}", document, **kwargs)


FIXTURES = {
    "workiva_10q.htm": filing(320193, "0000320193-26-000073", "aapl-20260627.htm", filed="2026-07-31",
                              accepted="2026-07-31T20:31:05+00:00"),
    "browser_10k.htm": filing(46080, "0000046080-26-000012", "has-20251228.htm", form="10-K", filed="2026-02-25",
                              accepted="2026-02-25T11:02:33+00:00"),
    "scoped_names.htm": acme(1, "acme-20260331.htm"),
    "ambiguous.htm": acme(2, "acme-ambiguous.htm"),
    "wrong_structural.htm": acme(3, "acme-structural.htm"),
    "units.htm": acme(4, "acme-units.htm"),
    "numbers.htm": acme(5, "acme-numbers.htm"),
    "over_cap.htm": acme(6, "acme-20251231.htm", form="10-K", filed="2026-02-20", accepted="2026-02-20T21:30:00+00:00"),
    "plain_10k.htm": acme(7, "acme-plain.htm", form="10-K"),
    "crlf_10q.htm": acme(8, "acme-crlf.htm"),
    "fail_end_after_acceptance.htm": acme(9, "acme-late.htm", filed="2026-08-01", accepted="2026-07-31T22:01:12+00:00"),
    "fail_marked_section.htm": acme(10, "acme-marked.htm"),
    "fail_empty_measure.htm": acme(11, "acme-measure.htm"),
    "fail_short_start.htm": acme(12, "acme-start.htm"),
    "fail_member_scope.htm": acme(13, "acme-scope.htm"),
    "fail_index_error.htm": acme(14, "acme-index.htm"),
    "named_entities.htm": acme(15, "acme-entities.htm"),
    "casefold.htm": acme(16, "acme-casefold.htm"),
}
REAL = sorted(
    [f"tests/unit/fixtures/sec_301/{name}" for name in (
        "deficiency_applied_dna.htm", "deficiency_jupiter.htm", "holdco_blackrock.htm", "merger_faro.htm",
        "merger_tourmaline.htm", "tier_igm.htm", "transfer_lumen.htm", "transfer_walmart.htm")]
    + [f"rust/stock-analysis/tests/fixtures/customers_us/{name}.htm" for name in (
        "AAPL", "HAS", "LITE", "MAT", "PG", "PLUG", "QRVO", "SMCI", "SWKS")]
)
REAL_FILING = filing(320193, "0000320193-26-000099", "real.htm", filed="2026-10-15", accepted="2026-10-15T12:00:00+00:00")


class Recorder(HTMLParser):
    def __init__(self) -> None:
        super().__init__(convert_charrefs=True)
        self.events: list[list] = []

    def handle_starttag(self, tag, attrs):
        line, column = self.getpos()
        self.events.append(["start", tag, line, column, [[key, value] for key, value in attrs]])

    def handle_endtag(self, tag):
        self.events.append(["end", tag])

    def handle_data(self, data):
        if self.events and self.events[-1][0] == "data":
            self.events[-1][1] += data
        else:
            self.events.append(["data", data])


def events_of(text: str) -> list[list]:
    parser = Recorder()
    try:
        parser.feed(text)
        parser.close()
    except Exception as exc:  # the extractor fails the document on any of these
        parser.events.append(["raised", type(exc).__name__])
    return parser.events


def stream(text: str) -> dict:
    lines = [dumps(event) for event in events_of(text)]
    return {"events_sha256": hashlib.sha256("\n".join(lines).encode()).hexdigest(), "events": len(lines)}


def extracted(body: bytes, meta: dict, *, exact: bool) -> dict:
    with exact_iso4217(exact):
        try:
            rows = extract_segment_records(body, sec_filing(meta))
        except Exception as exc:
            return {"records": None, "raised": type(exc).__name__}
    for row in rows:
        assert UsResearchRecord.from_dict(row.to_dict()) == row
    return {"records": dumps([row.to_dict() for row in rows]), "raised": None}


def records(body: bytes, meta: dict) -> dict:
    out = extracted(body, meta, exact=True)
    python = extracted(body, meta, exact=False)
    if python != out:
        out["divergence"] = {"rule": DIVERGENCE, "python": python}
    return out


def document_case(path: str, body: bytes, meta: dict) -> dict:
    return {"path": path, "sha256": hashlib.sha256(body).hexdigest(), "filing": meta,
            **stream(body.decode("utf-8", "replace")), **records(body, meta)}


def head_bytes(path: str) -> bytes:
    return subprocess.run(["git", "show", f"HEAD:{path}"], cwd=ROOT, check=True, capture_output=True).stdout


class Submissions:
    def __init__(self, filings: list[SecFiling]) -> None:
        self.filings = filings

    def fetch_filings(self, *_args, **_kwargs):
        return tuple(self.filings)


def component_case(name: str, cik: int, cutoff: str, items: list[tuple[str | None, dict]]) -> dict:
    by_url = {meta["archive_url"]: document for document, meta in items}

    def fetch(url: str) -> bytes:
        document = by_url[url]
        if document is None:
            raise OSError("fixture document not held")
        return (ROOT / DOCS / document).read_bytes()

    def build(exact: bool):
        with exact_iso4217(exact):
            return build_segment_component(Submissions([sec_filing(meta) for _, meta in items]), cik=cik,
                                           pit_cutoff=cutoff, fetch_bytes=fetch)

    built = build(True)
    assert UsResearchComponent.from_dict(built.to_dict()) == built
    whole = built.to_dict()
    python = build(False).to_dict()
    divergences = []
    if python != whole:
        divergences.append({"rule": DIVERGENCE,
                            "python_component_sha256": hashlib.sha256(dumps(python).encode()).hexdigest()})
    # The second intentional divergence: the failure line names each failed document's cause (the
    # reader's — here NOT_HELD — or the extractor's exception class); the Python's stops at `건`.
    causes = []
    for document, meta in items:
        if document is None:
            causes.append(f"{meta['accession_number']} {NOT_HELD}")
            continue
        raised = extracted((ROOT / DOCS / document).read_bytes(), meta, exact=True)["raised"]
        if raised is not None:
            causes.append(f"{meta['accession_number']} {EXTRACT_PREFIX}{raised}")
    if causes:
        line = f"원문 수집/해석 실패 {len(causes)}/{len(items)}건"
        assert whole["blank_reason"].count(line) == 1, whole["blank_reason"]
        divergences.append({"rule": FAILURE_CAUSES, "python_blank_reason": whole["blank_reason"]})
        whole["blank_reason"] = whole["blank_reason"].replace(line, f"{line} ({', '.join(causes)})")
    # The records are the documents' (pinned above); the head keeps the rest readable.
    head = {**whole, "records": [row["record_id"] for row in whole["records"]]}
    return {"name": name, "cik": cik, "pit_cutoff": cutoff,
            "filings": [{"document": None if document is None else f"{DOCS}/{document}", "filing": meta,
                         **({"cause": NOT_HELD} if document is None else {})}
                        for document, meta in items],
            "component_sha256": hashlib.sha256(dumps(whole).encode()).hexdigest(),
            "component_head": dumps(head),
            **({"divergences": divergences} if divergences else {})}


def components() -> list[dict]:
    meta = FIXTURES
    cut = "2026-05-02T00:00:00+00:00"
    missing = acme(20, "acme-missing.htm")
    return [
        component_case("four_documents_over_total", ACME, cut, [
            ("numbers.htm", meta["numbers.htm"]), ("over_cap.htm", meta["over_cap.htm"]),
            ("units.htm", meta["units.htm"]), ("scoped_names.htm", meta["scoped_names.htm"])]),
        component_case("one_missing", ACME, cut, [
            ("crlf_10q.htm", meta["crlf_10q.htm"]), (None, missing),
            ("ambiguous.htm", meta["ambiguous.htm"]), ("plain_10k.htm", meta["plain_10k.htm"])]),
        component_case("all_failed", ACME, cut, [
            (None, missing), ("fail_marked_section.htm", meta["fail_marked_section.htm"])]),
        component_case("no_filings", ACME, cut, []),
        component_case("extraction_failures", ACME, "2026-08-02T00:00:00+00:00", [
            ("fail_end_after_acceptance.htm", meta["fail_end_after_acceptance.htm"]),
            ("wrong_structural.htm", meta["wrong_structural.htm"]),
            ("fail_short_start.htm", meta["fail_short_start.htm"])]),
        component_case("apple", 320193, "2026-08-01T00:00:00+00:00", [("workiva_10q.htm", meta["workiva_10q.htm"])]),
        component_case("hasbro", 46080, "2026-03-01T00:00:00+00:00", [("browser_10k.htm", meta["browser_10k.htm"])]),
        component_case("units_and_entities", ACME, cut, [
            ("units.htm", meta["units.htm"]), ("named_entities.htm", meta["named_entities.htm"]),
            ("casefold.htm", meta["casefold.htm"])]),
    ]


def selection() -> dict:
    rows = [
        ("0001234567-26-000030", "10-Q", "2026-08-05", "2026-08-05T20:00:00.000Z", "acme-20260630.htm"),
        ("0001234567-26-000020", "10-Q", "2026-05-01", "2026-05-01T16:05:09.000Z", "acme-20260331.htm"),
        ("0001234567-26-000019", "8-K", "2026-04-28", "2026-04-28T12:00:00.000Z", "acme-8k.htm"),
        ("0001234567-26-000018", "10-K/A", "2026-04-10", "2026-04-10T20:00:00.000Z", "acme-20251231a.htm"),
        ("0001234567-26-000010", "10-K", "2026-02-20", "2026-02-20T21:30:00.000Z", "xslFormX/acme-20251231.htm"),
        ("0001234567-25-000040", "10-q", "2025-11-05", "2025-11-05T21:00:00.000Z", "acme-20250930.htm"),
        ("0001234567-25-000030", "10-Q", "2025-08-06", "", "acme-20250630.htm"),
        ("0001234567-25-000020", "10-Q", "2025-05-07", "2025-05-07T20:15:00.000Z", "acme-20250331.htm"),
        ("0001234567-25-000010", "10-Q/A", "2025-03-01", "2025-03-01T20:00:00.000Z", ""),
    ]
    block = {key: [row[i] for row in rows] for i, key in enumerate(
        ("accessionNumber", "form", "filingDate", "acceptanceDateTime", "primaryDocument"))}
    # `parse_sec_filings` zips every column it reads: a missing one would end the zip at once.
    block["reportDate"] = [""] * len(rows)
    block["items"] = [""] * len(rows)
    cutoff = "2026-05-02T00:00:00+00:00"
    found = parse_sec_filings({"filings": {"recent": block}}, cik=ACME, pit_cutoff=cutoff,
                              forms={"10-K", "10-K/A", "10-Q", "10-Q/A"}, limit=4)
    return {"cik": ACME, "pit_cutoff": cutoff, "block": block, "filings": [
        {key: getattr(item, key) for key in ("accession_number", "filed_date", "accepted_at", "form", "archive_url")}
        for item in found]}


NAMESPACES = {
    "ixt": "http://www.xbrl.org/inlineXBRL/transformation/2020-02-12",
    "ixt22": "http://www.xbrl.org/inlineXBRL/transformation/2022-02-16",
    "ixt15": "http://www.xbrl.org/inlineXBRL/transformation/2015-02-26",
}
DECODE = [
    ("1.234,56", "3", "-", "ixt:num-comma-decimal", False), ("1,234.56", "0", "", "", False),
    ("1.234,56", "0", "", "ixt:num-dot-decimal", False), ("1", "0", "", "custom:guess", False),
    ("0", "0", "", "", True), ("1", "9999", "", "", False), ("1", "-9999", "", "", False),
    ("1", "0", "+", "", False), ("1", "", "", "", False), ("1,234.56", "0", "", "ixt15:numdotdecimal", False),
    ("1,23.56", "0", "", "ixt15:numdotdecimal", False), ("1.234,56", "0", "", "ixt15:numcommadecimal", False),
    (",5", "0", "", "ixt15:numcommadecimal", False), (".5", "0", "", "ixt22:num-dot-decimal", False),
    (",5", "0", "", "ixt22:num-comma-decimal", False), ("1,2.3", "0", "", "ixt22:num-dot-decimal", False),
    ("1\t234.5\n6", "0", "", "ixt22:num-dot-decimal", False), ("-0", "0", "", "", False),
    ("0", "0", "-", "", False), ("-0", "0", "-", "", False), ("+5", "0", "", "", False), (".5", "0", "", "", False),
    ("5.", "0", "", "", False), ("1234567890123456789012345678951", "0", "", "", False),
    ("99999999999999999999999999995", "-10", "", "", False), ("1 234 567", "0", "", "ixt:num-dot-decimal", False),
    ("1\u00a0234", "2", "", "ixt22:num-dot-decimal", False), ("12 345,6", "0", "", "ixt15:numcommadecimal", False),
    ("  42  ", "0", "", "", False), ("4e5", "0", "", "", False), ("1.5", "300", "", "", False),
    ("1.5", "-320", "", "", False), ("1.5", "-330", "", "", False), ("0.0001", "-4", "", "", False),
    ("7", "0", "", "IXT:num-dot-decimal", False), ("7", "0", "", "numdotdecimal", False),
]
DATES = ["2025-09-27", "20250927", "20250927xy", "2025W396", "2025-W39", "2025W39", "2025-W39-6", "2025-W53",
         "2026-W53", "2025-0927xx", "+025-09-27", "2025-9-27x", "0000-01-01", "2025-02-29", "2024-02-29",
         "2025-13-01", "2025-09-27 ", "2025-W00-1", "2025-W01-8", "2025-W39-", "", "2025"]
UNESCAPE = [
    "&amp;&amp &AMP; &ampx &amp;x", "&notit; &notin; &not &noti", "&copy2026 &copy; &COPY", "&mdash;&rsquo;&ldquo;&nbsp;",
    "&NotEqualTilde; &NegativeThickSpace; &atilde; &Ccaron; &shcy; &lrm;", "&#65;&#x41;&#X41&#65x", "&#0; &#13; &#128; &#129; &#150;",
    "&#1; &#11; &#127; &#xfdd0; &#xFFFE; &#x1FFFF;", "&#xD800; &#xDFFF; &#1114111; &#1114112; &#99999999999999999999;",
    "&#; &#x; &#xg; & ; &<b &&amp; &;", "&abcdefghijklmnopqrstuvwxyzabcdefghij;", "&\u00e9t\u00e9; &caf\u00e9", "R&D AT&T S&P 500",
    "&lt&gt&quot&apos;&apos", "&ThickSpace;&nbsp&nbspx", "&\r\n&\tx", "&frac12;&frac34&sup2;&micro",
]
CASEFOLD = [
    "XBRLI:Context", "\u017fcale", "Stra\u00dfe", "\ufb06", "\u0130nstant", "\u0131", "\u212aelvin", "\u03a3\u03c2\u03c3",
    "\u1e9e", "\u0149", "\u13f8", "\uab70", "\u00b5", "\u0345", "\ufb00\ufb01\ufb02\ufb03\ufb04", "Gro\u00dfales",
]
HTML = [
    "<A Href='x&amp;y' b=c d>t\u00e9<br/>\n  <I x=\"1\">&#160;</I >",
    "<script>a<b></script ><!-- <x> --><![CDATA[<y>]]><p>z",
    "<x a= \"b c>", "<x a==\"b>", "<x a=\"b>t", "<a href=x/>q</a>", "<p\n class='c'\n>x</p\n>",
    "a < b <1 </ x> </>", "<![bogus[ x ]]>", "<p a='1'b=\"2\"c>t", "<?xml version='1.0'?><!DOCTYPE html><p>x",
    "<!-- open", "<p>a &amp b &lt;c&gt; &#x41;&#65 &nbsp;</p>", "<style>x</style ><p>after",
    "<script>never closed <p>", "<p/x>t", "<x =y>", "<x a='b' / >", "</x y='>'>z", "<!x>w<p>",
    "<![if !supportLists]>\u00b7<![endif]>w", "<![endif]->x", "<p>a\r\nb<q>",
    "<p title='R&amp;D &copy &ampx'>&notit; &#1;x&#150;</p>", "<x a=&lt;b c=\"&#x41;\">&NegativeThickSpace;",
    "<P \u017fcale=3 CLASS=a>t</P>", "<xbrli:\u017ftartDate>1</xbrli:\u017ftartDate>",
]


def main() -> None:
    documents = []
    for name, meta in FIXTURES.items():
        path = f"{DOCS}/{name}"
        documents.append({"name": name, **document_case(path, (ROOT / path).read_bytes(), meta)})
    real = [{"name": path.rsplit("/", 1)[-1], **document_case(path, head_bytes(path), REAL_FILING)} for path in REAL]
    decode = []
    for raw, scale, sign, format_name, nil in DECODE:
        value, reason = decode_inline_number(raw, scale=scale, sign=sign, format_name=format_name,
                                             namespaces=NAMESPACES, nil=nil)
        decode.append({"raw": raw, "scale": scale, "sign": sign, "format": format_name, "nil": nil,
                       "value": None if value is None else repr(value), "reason": reason})
    dates = []
    for text in DATES:
        try:
            parsed: str | None = date.fromisoformat(text).isoformat()
        except ValueError:
            parsed = None
        dates.append({"text": text, "date": parsed})
    out = {
        "generator": "gen_segment_facts.py", "python": sys.version.split()[0],
        "documents": documents, "real_documents": real, "components": components(), "selection": selection(),
        "decode_namespaces": NAMESPACES, "decode": decode, "dates": dates,
        "html": [{"text": text, "events": [dumps(event) for event in events_of(text)]} for text in HTML],
        "unescape": [{"text": text, "out": html.unescape(text)} for text in UNESCAPE],
        "casefold": [{"text": text, "out": text.casefold(), "lower": text.lower()} for text in CASEFOLD],
    }
    (HERE / "expected.json").write_text(json.dumps(out, ensure_ascii=False, indent=1) + "\n", encoding="utf-8", newline="\n")
    print(f"documents {len(documents)} real {len(real)} components {len(out['components'])}")


if __name__ == "__main__":
    main()
