"""Golden for `stock-analysis purge-naver` — Python's own document bytes and content ids.

    PYTHONPATH=<repo>;<repo>/python <venv-dev python> -X utf8 rust/stock-analysis/tests/fixtures/news_purge/gen_news_purge_golden.py

Writes ``news_purge_golden.json`` beside this file. Every document is synthetic (no real article,
title or URL): a few ``company_analysis.v1``-shaped documents written exactly as the producer
writes them (``json.dumps(..., ensure_ascii=False, indent=2) + "\\n"``, one of them with the CRLF
line ends of a document imported from an old Windows file), each with its ``analysis_id`` from
``stockbot.analysis.build_company_analysis.content_analysis_id`` — the producer's own function —
and, for the ones in scope, the document the purge must produce: the ``naver_news_search`` items
removed from ``news``, the marker appended to ``missing_capabilities``, ``analysis_id`` recomputed
by the same function, LF text. Rust replays it (`tests/news_purge.rs`): a serializer or id-rule
difference on either side fails it. The values exercise what Python's ``json.dumps`` writes that a
generic serializer would write differently (``1e-05``, ``1e+16``, ``-0.0``, a 30-digit integer,
escapes, U+2028, key order by code point).
"""
from __future__ import annotations

import copy
import hashlib
import json
from pathlib import Path

from stockbot.analysis.build_company_analysis import content_analysis_id

SOURCE = "naver_news_search"
RULE = "NAVER_K1_21D"
AT = "2026-10-18T11:00:00Z"
OUT = Path(__file__).with_name("news_purge_golden.json")


def news_item(symbol: str, n: int, source: str = SOURCE) -> dict:
    title = f"합성 기사 {symbol}-{n} \"테스트\" — 실제 기사 아님"
    url = f"https://example.com/synthetic/{symbol}/{n}"
    published = f"2026-08-0{1 + n % 8}T0{n % 10}:00:00+09:00"
    digest = hashlib.sha256(f"{symbol}\x1f{published}\x1f{title}\x1f{url}".encode()).hexdigest()[:24]
    prefix = "naver_news" if source == SOURCE else "synthetic_wire"
    return {"title": title, "published_at": published, "source": source, "url": url,
            "source_revision": f"{prefix}_{digest}"}


def document(symbol: str, pit: str, news: list[dict], *, revision: str = "company_analysis:synthetic.v1",
             missing: tuple[str, ...] = ("consensus",), bogus_id: bool = False) -> dict:
    naver = [item["source_revision"] for item in news if item["source"] == SOURCE]
    other = [item["source_revision"] for item in news if item["source"] != SOURCE]
    sections = [{"source": SOURCE, "section": "news", "revision": "naver_news_manifest_" + "0" * 24,
                 "member_revisions": naver, "as_of": pit, "health": "LIVE", "coverage": 1.0}]
    if other:
        sections.append({"source": "synthetic_wire", "section": "news", "revision": "synthetic_wire_manifest",
                         "member_revisions": other, "as_of": pit, "health": "LIVE", "coverage": 1.0})
    content = {
        "revision": revision,
        "pit_cutoff": pit,
        "evidence": {"schema_version": "instrument_evidence.v1", "evidence_set_id": f"evidence_{symbol}",
                     "symbol": symbol, "market": "KR", "pit_cutoff": pit, "sections": sections},
        "identity": {"market": "KR", "symbol": symbol, "name": "합성 종목", "sector": None},
        "business_facts": [],
        "financial_periods": [{"period": "2025", "values": {"매출": 1234567890123, "이익률": 0.1}}],
        "disclosures": [],
        "market_snapshot": {
            "tiny": 1e-05, "small": -3.5e-07, "huge": 1e16, "big_float": 1.5e+300, "max": 1.7976931348623157e308,
            "min_sub": 5e-324, "tenth": 0.1, "two": 2.0, "neg_zero": -0.0, "whole": 1000000000000000.0,
            "big_int": 123456789012345678901234567890, "int": 42, "neg_int": -7,
            "t": True, "f": False, "n": None,
        },
        "supply_snapshot": None,
        "short_interest": None,
        "news": news,
        "valuation": {"한글키": {"나": 1, "가": 2, "a": 3, "B": 4, "_": 5, "Z": 6}},
        "technicals": {
            "text": "탭\t줄\n따옴표\"역슬래시\\슬래시/제어\u0001\u001f 이모지📈 U+2028[ ] DEL[\x7f] é",
            "empty_obj": {}, "empty_arr": [], "nested": [[], [{}], [1, [2, [3, []]]], {"k": [{}]}],
        },
        "missing_capabilities": list(missing),
    }
    analysis_id = "analysis_" + "f" * 24 if bogus_id else content_analysis_id(content)
    return {"schema_version": "company_analysis.v1", "analysis_id": analysis_id, **content}


def text_of(doc: dict, crlf: bool = False) -> str:
    text = json.dumps(doc, ensure_ascii=False, indent=2) + "\n"
    return text.replace("\n", "\r\n") if crlf else text


def purged(doc: dict) -> tuple[dict, int]:
    new = copy.deepcopy(doc)
    items = [item for item in doc["news"] if item.get("source") == SOURCE]
    new["news"] = [item for item in doc["news"] if item.get("source") != SOURCE]
    new["missing_capabilities"] = [*doc["missing_capabilities"], f"news_purged:{RULE}:count={len(items)}:at={AT}"]
    body = {k: v for k, v in new.items() if k not in ("schema_version", "analysis_id")}
    new["analysis_id"] = content_analysis_id(body)
    return new, len(items)


def main() -> int:
    a_news = [news_item("900001", n) for n in range(3)] + [news_item("900001", 9, "synthetic_wire")]
    cases = [
        # (name, document, crlf, in scope)
        ("A", document("900001", "2026-08-10T06:30:00+00:00", a_news), False, True),
        # A refill-like child: same instrument and cutoff, written later — the current analysis.
        ("A2", document("900001", "2026-08-10T06:30:00+00:00", a_news,
                        revision="company_analysis:synthetic.v1+technicals_refill"), False, True),
        ("B0", document("900002", "2026-08-20T06:30:00+00:00", [news_item("900002", n) for n in range(2)]), False, True),
        # Stored inside the window: kept as it is.
        ("B", document("900002", "2026-10-10T06:30:00+00:00", [news_item("900002", n) for n in range(4, 6)]), False, False),
        ("C", document("900003", "2026-08-15T06:30:00+00:00", []), False, False),
        ("D", document("900004", "2026-09-01T06:30:00+00:00", [news_item("900004", n) for n in range(5)]), True, True),
        # Its analysis_id is not the content address: refused, never rewritten.
        ("E", document("900005", "2026-08-05T06:30:00+00:00", [news_item("900005", 1)], bogus_id=True), False, True),
    ]
    out = {"schema": "news_purge_golden.v1", "rule": RULE, "source": SOURCE, "at": AT, "docs": []}
    for name, doc, crlf, scope in cases:
        entry = {"name": name, "symbol": doc["identity"]["symbol"], "pit_cutoff": doc["pit_cutoff"],
                 "stored_text": text_of(doc, crlf), "analysis_id": doc["analysis_id"], "in_scope": scope}
        if scope and name != "E":
            new, items = purged(doc)
            entry.update(expected_text=text_of(new), expected_analysis_id=new["analysis_id"], expected_items=items)
        out["docs"].append(entry)
    OUT.write_text(json.dumps(out, ensure_ascii=False, indent=1) + "\n", encoding="utf-8", newline="\n")
    print(f"wrote {OUT} ({len(out['docs'])} documents)")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
