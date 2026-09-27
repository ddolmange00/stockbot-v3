"""Semantic producers for the desk: disclosures, news and the release calendar (KR + US).

Each producer follows the ``filing_digest`` / ``public_figure_digest`` discipline:

1. **source** — the original document is fetched only from a declared host allowlist
   (``source_fetch``), cached, and its absence is a stated gap, never a filler;
2. **facts** — deterministic extraction with provenance (``facts``: amounts, dates, parties,
   ratios, shares — each with the evidence unit locator and the character span inside it);
3. **AI digest** — a schema-forced local-LLM digest over the extracted text and facts
   (``digest``): summary, key points citing fact ids, and a direction/risk *explanation*
   labelled ``AI 해석 — 매매 판단 아님``. An unavailable LLM is a gap (``UNAVAILABLE``),
   never a template;
4. **importance** — a declared, versioned rule table (``importance``), never a model guess.

Authority: none. The outputs are display/explanation files under ``data/observe/semantic/``.
Nothing here selects, sizes, enters or orders, reads or writes runtime/execution state, or
imports a fenced legacy decision module (``stockbot.shared.legacy_retirement.FENCED_MODULES``).
"""
