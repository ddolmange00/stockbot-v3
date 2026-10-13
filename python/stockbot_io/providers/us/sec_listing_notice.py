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
* ``DELISTING_MERGER`` — no deficiency and no transfer, a delisting (``Form 25``, ``delist``) on a
  merger, an acquisition, a tender offer or a share exchange: the holding is cashed out or
  converted — the kernel's ``delisting_merger``, the same exit counted apart from bad news (lead 08
  2026-10-14);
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
DELISTING_MERGER = "DELISTING_MERGER"
DELISTING = "DELISTING"
TRANSFER = "TRANSFER"
UNJUDGEABLE = "UNJUDGEABLE"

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
            return DELISTING_MERGER, (delist + merger)[:5]
        return DELISTING, delist[:5]
    return UNJUDGEABLE, []


def reading(raw: bytes | None, document: str, *, why: str | None = None) -> dict[str, Any]:
    """The ``item_301`` payload entry: the reading, its phrases, the document and its sha256 — or,
    without the document, ``UNJUDGEABLE`` and why. Deterministic for the same bytes (a re-poll is a
    re-observation, never a revision)."""
    if raw is None:
        return {"class": UNJUDGEABLE, "document": document, "why": why or "not read"}
    cls, phrases = classify_listing_notice(raw)
    return {
        "class": cls,
        "evidence": phrases,
        "document": document,
        "document_sha256": hashlib.sha256(raw).hexdigest(),
    }


__all__ = [
    "DELISTING",
    "DELISTING_DEFICIENCY",
    "DELISTING_MERGER",
    "TRANSFER",
    "UNJUDGEABLE",
    "classify_listing_notice",
    "document_text",
    "item_301_section",
    "reading",
]
