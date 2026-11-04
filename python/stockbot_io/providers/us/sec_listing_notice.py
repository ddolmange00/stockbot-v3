"""8-K Item 3.01 — the reading of the filing's text (lead 6e 2026-10-14).

Item 3.01 ("Notice of Delisting or Failure to Satisfy a Continued Listing Rule or Standard;
Transfer of Listing") covers news of opposite weight: an exchange's deficiency or delisting notice
(the KR 관리종목지정·상장폐지 — block new risk and exit) and a company's voluntary move of its
listing to another exchange (no bad news — record only). The item number cannot tell them apart, so
the poll reads the filing's primary document and states one of three readings, which the runner
hands the kernel (`stock_strategy::disclosure`, "SEC Form 8-K"):

* ``DELISTING_DEFICIENCY`` — the Item 3.01 text names a deficiency (``not in compliance``,
  ``minimum bid price``, ``hearings panel`` …) — a move to a lower tier to buy time is a deficiency
  too: the kernel's ``delisting`` (block and exit);
* ``DELISTING_CASH_OUT`` — no deficiency and no transfer, a delisting (``Form 25``, ``delist``) on a
  merger, an acquisition or a tender offer that pays the shares out in cash: the kernel's
  ``corporate_action_cash_out`` — new risk blocked and the holding's new legs frozen, never an
  exit: the listing is withdrawn on the close, the broker pays (O-30, 2026-11-04; until then the
  ``delisting_merger`` exit). The cash a share is paid (``cash_per_share``, the text's own figure
  after ``right to receive`` / ``at a price of`` …) is stated beside the reading when the text names
  one figure;
* ``DELISTING_CONVERSION`` — the same, the shares converted into other shares (a stock merger, a
  holding-company merger, an exchange ratio), or a merger whose consideration the text does not
  state as cash: the kernel's ``corporate_action_unfollowed`` — new risk blocked, the holding's
  new legs frozen and the holding shown for the owner, never an automatic exit (the runner cannot
  follow the conversion);
* ``DELISTING`` — any other delisting (a voluntary withdrawal, an exchange's removal without a
  stated deficiency): the kernel's ``delisting``;
* ``TRANSFER`` — no deficiency, and a transfer of the listing or a successor issuer taking it over
  (``Rule 12g-3``, a holding-company reorganisation: the shares keep trading);
* ``UNJUDGEABLE`` — none of these, or the document could not be read: the kernel's unjudged 3.01
  (block new risk, no exit).

The text read is the Item 3.01 section (from its heading to the next item's), else the whole
document; the decisive phrases are stated beside the reading. Pure: fetching is the caller's.
"""

from __future__ import annotations

import hashlib
import html
import re
from typing import Any

DELISTING_DEFICIENCY = "DELISTING_DEFICIENCY"
DELISTING_CASH_OUT = "DELISTING_CASH_OUT"
DELISTING_CONVERSION = "DELISTING_CONVERSION"
DELISTING = "DELISTING"
TRANSFER = "TRANSFER"
UNJUDGEABLE = "UNJUDGEABLE"

#: The readers' version, kept beside each reading the poll keeps (``reader``): a reading kept by an older version is
#: read again (``poll_adverse_disclosures``, budgeted a run) — a reader widened or corrected reaches the filings it
#: read before (INSTALL-20261104b #4/#5, 2026-11-04: every reading was kept by accession forever, so a fix never
#: reached a filing read before it). 2 = the consideration read sentence by sentence (``consideration``).
READER_VERSION = 2

#: An exchange's continued-listing deficiency or delisting determination.
DEFICIENCY = (
    "not in compliance",
    "noncompliance",
    "non-compliance",
    "deficiency",
    "failure to satisfy",
    "failed to satisfy",
    "does not satisfy",
    "did not satisfy",
    "no longer satisfies",
    "no longer meets",
    "does not meet",
    "did not meet",
    "minimum bid price",
    "bid price requirement",
    "hearings panel",
    "hearing panel",
    "staff determination",
    "delisting determination",
    "regain compliance",
    "stockholders' equity requirement",
    "market value of listed securities requirement",
    "periodic filing requirement",
)
#: A successor issuer taking the listing over (the shares keep trading).
SUCCESSION = ("successor issuer", "rule 12g-3", "holding company reorganization")
#: A voluntary move of the listing to another exchange.
TRANSFER_TERMS = (
    "transfer the listing",
    "transfer its listing",
    "transfer of the listing",
    "transfer of its listing",
    "transfer of listing",
    "transfer its stock exchange listing",
    "transfer the company's listing",
    "transfer of the company's listing",
    "listing transfer",
    "transfer to the nasdaq",
    "transfer to the new york stock exchange",
    "transfer to nyse",
)
#: A delisting without a deficiency (a merger's cash-out, a voluntary withdrawal).
DELIST_TERMS = (
    "form 25",
    "delist",
    "cease trading",
    "ceased trading",
    "will no longer be listed",
    "removal from listing",
    "withdraw from listing",
    "suspend trading",
    "suspension of trading",
)

#: A merger's cause: the shares are cashed out or converted.
MERGER_TERMS = (
    "merger",
    "acquisition",
    "acquired by",
    "tender offer",
    "converted into the right to receive",
    "share exchange",
    "business combination",
    "plan of arrangement",
)

#: The shares paid out in cash.
CASH_TERMS = (
    "in cash",
    "right to receive cash",
    "cash consideration",
    "without interest",
)
#: The shares converted into other shares (the runner cannot follow them).
_CONVERSION = re.compile(
    r"converted (?:automatically )?into (?:the right to receive )?"
    r"(?:one|a|an|\d[\d.,]*|the number of|a number of)(?: (?!per\b|cash\b)\S+){0,3} shares? of"
    r"|exchange ratio"
)

_SCRIPT = re.compile(r"<(script|style)\b.*?</\1\s*>", re.I | re.S)
_TAG = re.compile(r"<[^>]+>")
_SPACE = re.compile(r"\s+")
_ITEM_301 = re.compile(r"item\s*3\.01")
#: The item's own heading (Form 8-K): its words are no reading.
_ITEM_301_TITLE = re.compile(
    r"\.?\s*notice of delisting or failure to satisfy a continued listing rule or standard\s*;?"
    r"\s*transfer of listing\.?"
)
#: The next item's heading — not a reference to one ("set forth in Item 2.01").
_NEXT_ITEM = re.compile(
    r"(?<!in )(?<!under )(?<!to )(?<!and )(?<!of )item\s*(?!3\.01)\d{1,2}\.\d{2}"
)
#: A section shorter than this only points elsewhere ("incorporated herein by reference"): the
#: whole document is read.
MIN_SECTION_CHARS = 300


def document_text(raw: bytes) -> str:
    """The document's words, lower case, one space between: tags and scripts out, entities read."""
    text = raw.decode("utf-8", errors="replace")
    text = _SCRIPT.sub(" ", text)
    text = _TAG.sub(" ", text)
    text = html.unescape(text).replace("’", "'").replace(" ", " ")
    return _SPACE.sub(" ", text).strip().lower()


def item_301_section(text: str) -> str:
    """The Item 3.01 section without its heading: from the first ``Item 3.01`` to the next item's
    heading. The whole text when there is none, or when the section only points elsewhere (shorter
    than [`MIN_SECTION_CHARS`]: a merger's 3.01 refers to its Item 2.01)."""
    found = _ITEM_301.search(text)
    if found is None:
        return _ITEM_301_TITLE.sub(" ", text)
    rest = text[found.end():]
    after = _NEXT_ITEM.search(rest)
    section = _ITEM_301_TITLE.sub(" ", rest[: after.start() if after else len(rest)]).strip()
    if len(section) < MIN_SECTION_CHARS:
        return _ITEM_301_TITLE.sub(" ", text)
    return section


def _hits(text: str, terms: tuple[str, ...]) -> list[str]:
    return [term for term in terms if term in text]


def classify_listing_notice(raw: bytes) -> tuple[str, list[str]]:
    """``(reading, the decisive phrases)`` of a 3.01 filing's primary document (module doc)."""
    section = item_301_section(document_text(raw))
    deficiency = _hits(section, DEFICIENCY)
    if deficiency:
        return DELISTING_DEFICIENCY, deficiency[:5]
    succession = _hits(section, SUCCESSION)
    if succession:
        return TRANSFER, succession[:5]
    transfer = _hits(section, TRANSFER_TERMS)
    if transfer:
        return TRANSFER, transfer[:5]
    delist = _hits(section, DELIST_TERMS)
    if delist:
        merger = _hits(section, MERGER_TERMS)
        if merger:
            # The consideration is stated in the merger's own item (2.01): read the whole text.
            text = document_text(raw)
            conversion = _CONVERSION.search(text)
            if conversion is not None:
                return DELISTING_CONVERSION, (merger + [conversion.group(0)])[:5]
            cash = _hits(text, CASH_TERMS)
            if cash:
                return DELISTING_CASH_OUT, (merger + cash)[:5]
            return DELISTING_CONVERSION, (merger + ["consideration not stated as cash"])[:5]
        return DELISTING, delist[:5]
    return UNJUDGEABLE, []


#: The legacy figure pattern (the consideration's wording right before the figure), kept as the fallback when no
#: sentence states a consideration of the company's common equity (``consideration``).
_CASH_PER_SHARE = re.compile(
    r"(?:right to receive|at a price of|offer price of|merger consideration of|price per share of)"
    r"[^$]{0,60}\$\s?(\d{1,5}(?:,\d{3})*\.\d{2})\b(?:\s*\(the [^)]{0,40}\))?\s*(?:per share|in cash)"
)
#: Sentences of a lower-cased document ("$0.0001" and "inc." stay whole: a split needs a following letter).
_SENTENCE = re.compile(r"(?<=[.;])\s+(?=[a-z(\"“])")
#: Where a consideration sentence turns from what is paid for (its subject) to what is paid.
_TRIGGER = re.compile(
    r"converted (?:automatically )?into(?: the right to receive)?|right to receive|"
    r"(?:offer|purchase) price of|at a (?:cash )?price of|for a (?:cash )?price of|"
    r"merger consideration of|price per share of"
)
#: Common equity as a subject — a corporation's (common / class a / ordinary / capital) shares or stock, a trust's
#: shares of beneficial interest, a partnership's common units, or the company's shares by name.
_EQUITY = re.compile(
    r"\b(?:common|ordinary|class [a-z]|capital)\b[^.;]{0,40}?\b(?:shares?|stock|units?)\b"
    r"|\bshares? of beneficial interest\b"
    r"|\b(?:shares?|units?|stock) of (?:the )?company\b"
    r"|\bcompany(?:'s)? (?:common |ordinary )?(?:shares?|stock|units?)\b"
)
#: Not the common equity: a preferred share, a warrant, an option, an award, a debt security.
_NOT_COMMON = re.compile(
    r"\bpreferred\b|\bpreference\b|\bwarrants?\b|\boptions?\b|\brestricted\b|\brsus?\b|\bpsus?\b"
    r"|\bperformance\b|\bnotes?\b|\bdebentures?\b|\bdeferred\b|\bphantom\b|\bawards?\b"
)
#: The figure paid a share: the first dollar figure after the trigger, never a total ("$1.2 billion").
_FIGURE = re.compile(r"\$\s?(\d{1,5}(?:,\d{3})*\.\d{2})\b(?!\s*(?:million|billion|thousand))")
#: The registrant as 8-Ks name it — "the company", a partnership's "the partnership", a trust's "the trust" (an
#: acquirer that names its target so reads as acquired: a new-entry block in the acquirer, the safe side).
_COMPANY = re.compile(r"\b(?:company|partnership|trust|registrant)\b")


def consideration(text: str) -> tuple[set[str], bool, list[str]]:
    """``(figures, the company's own, evidence)`` of a lower-cased document: each sentence whose subject (before
    [`_TRIGGER`]) is common equity and not a preferred share, a warrant, an option, an award or a debt security,
    and that names a dollar figure within 120 characters after the trigger — that figure (a share's, never a par
    value: the par value stands in the subject). ``the company's own`` = one such subject names the company.
    Generic over a corporation's stock, a trust's shares of beneficial interest, a partnership's units, ordinary
    and class shares (INSTALL-20261104b root cause: a phrase list missed LXP's trust shares, and a document-wide
    figure search met the preferred units' $50.00 beside the common $61.20)."""
    figures: set[str] = set()
    own = False
    evidence: list[str] = []
    for sentence in _SENTENCE.split(text):
        if "$" not in sentence:
            continue
        trigger = _TRIGGER.search(sentence)
        if trigger is None:
            continue
        subject = sentence[: trigger.start()][-400:]
        if _EQUITY.search(subject) is None or _NOT_COMMON.search(subject) is not None:
            continue
        window = sentence[trigger.end(): trigger.end() + 120]
        # A par value names the shares received, never what is paid ("par value $0.01 per share", "$0.01 par value").
        paid = [
            m for m in _FIGURE.finditer(window)
            if "par value" not in window[max(0, m.start() - 20): m.end() + 12]
        ]
        if not paid:
            continue
        figures.add(paid[0].group(1).replace(",", ""))
        if _COMPANY.search(subject):
            own = True
        if len(evidence) < 3:
            evidence.append(sentence[max(0, trigger.start() - 80): trigger.end() + 60].strip())
    return figures, own, evidence


def cash_per_share(raw: bytes) -> str | None:
    """The cash a common share is paid as the text states it (``"61.20"``) — from the sentences stating the
    common equity's consideration ([`consideration`]), else the legacy pattern over the whole text; ``None``
    when it names none or more than one figure (an ambiguous text states nothing)."""
    text = document_text(raw)
    figures, _, _ = consideration(text)
    if not figures:
        figures = {m.group(1).replace(",", "") for m in _CASH_PER_SHARE.finditer(text)}
    return figures.pop() if len(figures) == 1 else None


def reading(raw: bytes | None, document: str, *, why: str | None = None) -> dict[str, Any]:
    """The ``item_301`` payload entry: the reading, its phrases, the document and its sha256 — or,
    without the document, ``UNJUDGEABLE`` and why. Deterministic for the same bytes (a re-poll is a
    re-observation, never a revision)."""
    if raw is None:
        return {"class": UNJUDGEABLE, "document": document, "why": why or "not read"}
    cls, phrases = classify_listing_notice(raw)
    out: dict[str, Any] = {
        "class": cls,
        "evidence": phrases,
        "document": document,
        "document_sha256": hashlib.sha256(raw).hexdigest(),
        "reader": READER_VERSION,
    }
    if cls == DELISTING_CASH_OUT and (price := cash_per_share(raw)) is not None:
        out["cash_per_share"] = price
    return out


#: An 8-K Item 1.01 reading (O-30c, 2026-11-04): the registrant agreed to be acquired for cash a share —
#: the text names a merger agreement or a tender offer for the company's own shares and one cash figure a
#: share (``cash_per_share``). LXP's 1.01 of 2026-07-20 (Brookfield/CPP, $61.20 a share in cash) was followed
#: by a breakout entry on 10-27 at $61.16: a share pinned to its deal price has nowhere to go.
MERGER_CASH = "MERGER_CASH"
#: An 8-K Item 1.01 that states no cash merger of the registrant's shares (another agreement, a stock deal,
#: no single figure).
NO_CASH_MERGER = "NO_CASH_MERGER"

#: A merger agreement or a tender offer.
AGREEMENT_TERMS = (
    "agreement and plan of merger",
    "merger agreement",
    "tender offer",
    "plan of arrangement",
    "arrangement agreement",
)
#: The registrant's own shares as the acquired ones (an acquirer's 1.01 names the target's shares instead).
COMPANY_SHARE_TERMS = (
    "common stock of the company",
    "company common stock",
    "shares of the company",
    "the company's common stock",
    "company shares",
    # The fallback only (``merger_agreement_reading``): the consideration sentences decide first, generic over a
    # trust's shares, a partnership's units, ordinary and class shares.
    "company common share",
    "common share of beneficial interest",
    "common shares of beneficial interest",
)


#: The date a merger agreement is dated as of ("agreement and plan of merger, dated as of may 5, 2025") — what a
#: later 1.02 must name to end that agreement (O-30c, lead 11-04: a termination of another contract ends nothing).
_AGREEMENT_DATE = re.compile(
    r"(?:agreement and plan of merger|merger agreement|transaction agreement|arrangement agreement)"
    r"[^.]{0,80}?dated as of (january|february|march|april|may|june|july|august|september|october|november|"
    r"december) (\d{1,2}), (\d{4})"
)
_MONTHS = ("january", "february", "march", "april", "may", "june", "july", "august", "september", "october",
           "november", "december")


def agreement_date(raw: bytes) -> str | None:
    """The date the text's merger agreement is dated as of (``"2025-05-05"``), or ``None`` when it names none
    or more than one."""
    dates = {
        f"{int(m.group(3)):04d}-{_MONTHS.index(m.group(1)) + 1:02d}-{int(m.group(2)):02d}"
        for m in _AGREEMENT_DATE.finditer(document_text(raw))
    }
    return dates.pop() if len(dates) == 1 else None


#: An 8-K Item 2.01 reading (O-30c): the registrant was acquired — merger sub merged with and into the company,
#: the company the surviving subsidiary of the parent. Only this ends a pending cash merger; the company completing
#: an acquisition of its own ends nothing.
ACQUIRED = "ACQUIRED"
NOT_ACQUIRED = "NOT_ACQUIRED"
ACQUIRED_TERMS = (
    "merged with and into the company",
    "with and into the company",
    "the company surviving the merger as",
    "the company became a wholly owned subsidiary",
    "the company became an indirect wholly owned subsidiary",
    "the company became a direct wholly owned subsidiary",
    "the company continuing as the surviving corporation",
)
#: An 8-K Item 1.02 reading (O-30c): a merger agreement terminated (with the date it was dated as of, when the
#: text names one) — the pending cash merger of that date ends; any other termination ends nothing.
MERGER_TERMINATED = "MERGER_TERMINATED"
OTHER_TERMINATION = "OTHER_TERMINATION"
#: The merger agreement itself terminated — never a credit facility ended "in connection with" it.
_MERGER_TERMINATED = re.compile(
    r"terminat\w*\s+(?:of\s+)?(?:the\s+)?(?:agreement and plan of merger|merger agreement)"
    r"|(?:agreement and plan of merger|merger agreement)[^.]{0,80}?(?:was|has been|is|were)\s+terminated"
)


def acquisition_reading(raw: bytes | None, document: str, *, why: str | None = None) -> dict[str, Any]:
    """The ``item_201`` payload entry (O-30c): ``ACQUIRED`` when the text states the company was acquired, else
    ``NOT_ACQUIRED``; without the document ``UNJUDGEABLE`` and why."""
    if raw is None:
        return {"class": UNJUDGEABLE, "document": document, "why": why or "not read"}
    hits = _hits(document_text(raw), ACQUIRED_TERMS)
    return {
        "class": ACQUIRED if hits else NOT_ACQUIRED,
        "evidence": hits[:5],
        "document": document,
        "document_sha256": hashlib.sha256(raw).hexdigest(),
        "reader": READER_VERSION,
    }


def termination_reading(raw: bytes | None, document: str, *, why: str | None = None) -> dict[str, Any]:
    """The ``item_102`` payload entry (O-30c): ``MERGER_TERMINATED`` with ``agreement_date`` when the text
    terminates a merger agreement (and names its date), else ``OTHER_TERMINATION``; without the document
    ``UNJUDGEABLE`` and why."""
    if raw is None:
        return {"class": UNJUDGEABLE, "document": document, "why": why or "not read"}
    found = _MERGER_TERMINATED.search(document_text(raw))
    terminated = found is not None
    out: dict[str, Any] = {
        "class": MERGER_TERMINATED if terminated else OTHER_TERMINATION,
        "evidence": [found.group(0)] if found else [],
        "document": document,
        "document_sha256": hashlib.sha256(raw).hexdigest(),
        "reader": READER_VERSION,
    }
    if terminated and (dated := agreement_date(raw)) is not None:
        out["agreement_date"] = dated
    return out


def merger_agreement_reading(raw: bytes | None, document: str, *, why: str | None = None) -> dict[str, Any]:
    """The ``item_101`` payload entry of an 8-K naming Item 1.01 (O-30c): ``MERGER_CASH`` with the cash a
    share is paid, the decisive phrases, the document and its sha256 — when the text names a merger
    agreement or a tender offer and one cash figure a common share of the company's own ([`consideration`]:
    a sentence whose subject is the company's common equity; a document stating no such sentence falls back
    to [`COMPANY_SHARE_TERMS`] anywhere and the legacy figure); else ``NO_CASH_MERGER``; without the
    document ``UNJUDGEABLE`` and why. Deterministic for the same bytes and reader."""
    if raw is None:
        return {"class": UNJUDGEABLE, "document": document, "why": why or "not read"}
    text = document_text(raw)
    agreement = _hits(text, AGREEMENT_TERMS)
    figures, own, stated = consideration(text)
    if figures:
        # The consideration sentences decide: an acquirer's 1.01 states the target's shares, never the company's.
        company = ["the company's common equity"] if own else []
        price = figures.pop() if own and len(figures) == 1 else None
    else:
        company = _hits(text, COMPANY_SHARE_TERMS)
        legacy = {m.group(1).replace(",", "") for m in _CASH_PER_SHARE.finditer(text)}
        price = legacy.pop() if company and len(legacy) == 1 else None
    if not agreement:
        price = None
    out: dict[str, Any] = {
        "class": MERGER_CASH if price is not None else NO_CASH_MERGER,
        "evidence": (agreement + company + stated)[:5],
        "document": document,
        "document_sha256": hashlib.sha256(raw).hexdigest(),
        "reader": READER_VERSION,
    }
    if price is not None:
        out["cash_per_share"] = price
        if (dated := agreement_date(raw)) is not None:
            out["agreement_date"] = dated
    return out


__all__ = [
    "ACQUIRED",
    "MERGER_TERMINATED",
    "NOT_ACQUIRED",
    "OTHER_TERMINATION",
    "DELISTING",
    "DELISTING_DEFICIENCY",
    "DELISTING_CASH_OUT",
    "DELISTING_CONVERSION",
    "MERGER_CASH",
    "NO_CASH_MERGER",
    "TRANSFER",
    "UNJUDGEABLE",
    "READER_VERSION",
    "cash_per_share",
    "consideration",
    "acquisition_reading",
    "agreement_date",
    "classify_listing_notice",
    "document_text",
    "item_301_section",
    "merger_agreement_reading",
    "reading",
    "termination_reading",
]
