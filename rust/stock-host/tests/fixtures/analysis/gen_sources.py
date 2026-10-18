"""Regenerate ``sources/company_analysis/`` — the stored analyses the plan/UI.md
§17 instrument read models read (``ui.instrument_overview.v1``,
``ui.symbol_quick.v1``).

Run from the repository root with the project interpreter:

    .venv/Scripts/python.exe rust/stock-host/tests/fixtures/analysis/gen_sources.py

Reads the two real stored analyses (the analysis lake, ``CompanyAnalysisStore``; once
``data/observe/company_analysis/KR_005930.json``
and ``US_NVDA.json`` (written by the Python analysis worker, public filings,
prices and headlines only — no credential, account or personal data), trims
the long lists so the fixtures stay small, and checks each result with the
producer's own contract (``parse_company_analysis``) before writing it. Writes
only under ``sources/`` next to this script.

Trimming keeps the shapes the models must handle: a DART disclosure with only
a receipt date, one with ``findings`` and an ``llm_digest`` (KR), SEC filings
with findings (US), news, empty and filled evidence sections, the
``summary_line``/``analysis_lenses``/``filing_items`` rule fields the models
must drop.

No real article reaches the fixture (NAVER API terms 2.3/2.4, K1 in
``docs/research/2026-10-18-source-terms-addendum.md``: Naver search results may
be cached 21 days at most and may not be copied or redistributed): the kept
Naver news rows are rewritten by :func:`synthetic_news` — synthetic titles and
``news.example.com`` URLs, each row's published time kept, its
``source_revision`` and the news evidence manifest recomputed by the producer's
rule (``naver_news_<sha256(symbol·published_at·title·url)[:24]>``,
``naver_news_manifest_<sha256(members)[:24]>``) so the pins still hold. The file
is written with LF line ends (``.gitattributes``: the scores fixture pins its
bytes) — after a regeneration ``company_analysis_scores/KR_005930.json``
``analysis.file_sha256`` must be moved to the new bytes.
"""
from __future__ import annotations

import hashlib
import json
import os
from pathlib import Path

from stockbot.shared.contracts.company_analysis import parse_company_analysis

HERE = Path(__file__).resolve().parent
OUT = HERE / "sources" / "company_analysis"
# The data root: this checkout, or (a worktree without data/) the one named by
# STOCKBOT_DATA_ROOT.
REPO = Path(os.environ.get("STOCKBOT_DATA_ROOT") or HERE.parents[4])


def trim(doc: dict) -> dict:
    disclosures = doc["disclosures"]
    # Keep the newest few, and make sure one with a digest and one with
    # findings survive when the file has them.
    keep = disclosures[:4]
    for pick in (
        next((d for d in disclosures if d.get("llm_digest")), None),
        next((d for d in disclosures if d.get("findings")), None),
    ):
        if pick is not None and pick not in keep:
            keep.append(pick)
    doc["disclosures"] = keep
    doc["news"] = doc["news"][:4]
    doc["business_facts"] = doc["business_facts"][:2]
    doc["financial_periods"] = doc["financial_periods"][:4]
    # evidence.sections[].member_revisions stay whole: they pin every kept revision.
    gov = doc.get("governance")
    if gov:
        for key in ("insider_trades", "major_holders", "treasury_events",
                    "repurchase_periods", "dilution_proxies", "dilution_events"):
            if isinstance(gov.get(key), list):
                gov[key] = gov[key][:3]
    research = doc.get("us_research")
    if research and isinstance(research.get("components"), list):
        research["components"] = research["components"][:2]
    return synthetic_news(doc)


def _news_revision(symbol: str, published_at: str, title: str, url: str) -> str:
    digest = hashlib.sha256(
        f"{symbol}\x1f{published_at}\x1f{title}\x1f{url}".encode()
    ).hexdigest()[:24]
    return f"naver_news_{digest}"


def synthetic_news(doc: dict) -> dict:
    """The Naver news rows as synthetic rows with the same shape and times (module doc)."""
    symbol = str((doc.get("identity") or {}).get("symbol") or "")
    renamed: dict[str, str] = {}
    letters = "ABCDEFGHIJKLMNOPQRSTUVWXYZ"
    for index, row in enumerate(doc.get("news") or []):
        if "naver" not in str(row.get("source") or "").lower():
            continue
        tag = letters[index % len(letters)]
        row["title"] = f"합성 기사 제목 {tag} — 테스트 픽스처 {symbol}"
        row["url"] = f"https://news.example.com/kr-{symbol}-{tag.lower()}"
        new = _news_revision(symbol, row["published_at"], row["title"], row["url"])
        renamed[row["source_revision"]] = new
        row["source_revision"] = new
    for section in (doc.get("evidence") or {}).get("sections") or []:
        if section.get("section") != "news" or not renamed:
            continue
        members = [renamed.get(m, m) for m in section.get("member_revisions") or []]
        section["member_revisions"] = members
        manifest = hashlib.sha256("\x1f".join(members).encode()).hexdigest()[:24]
        section["revision"] = f"naver_news_manifest_{manifest}"
    return doc


def main() -> None:
    from stockbot.analysis.company_analysis_store import CompanyAnalysisStore

    OUT.mkdir(parents=True, exist_ok=True)
    store = CompanyAnalysisStore(REPO / "data" / "observe")  # the analysis lake (analysis_deep)
    for name in ("KR_005930", "US_NVDA"):
        market, symbol = name.split("_", 1)
        text = store.load_text(market, symbol)
        if text is None:
            raise SystemExit(f"{name}: no stored analysis in the analysis lake")
        doc = trim(json.loads(text))
        parse_company_analysis(doc)
        (OUT / f"{name}.json").write_bytes(
            (json.dumps(doc, ensure_ascii=False, indent=1) + "\n").encode("utf-8")
        )


if __name__ == "__main__":
    main()
