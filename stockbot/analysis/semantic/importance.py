"""Declared importance rules for disclosures, news and calendar items (KR + US).

Importance is a *rule*, not a model guess: every level below comes from a fixed table whose
version travels with the value (``rule_version``) together with the rule that fired (``rule``)
and the producer fields it read (``basis``). Changing a table means bumping its version.

Vocabulary = the desk's existing one: ``CRITICAL`` · ``HIGH`` · ``MEDIUM`` · ``INFO``.

* **Disclosures** — KR re-declares the watchlist feed's own rule over the DART title
  classification (``watchlist_disclosure_feed._importance``: kind + risk level); US maps the SEC
  form and, for 8-K, the canonical Item registry's risk level (``sec_8k_items.SEC_8K_ITEMS``)
  with the same risk→importance mapping the SEC metadata findings use. Parity notes: a periodic
  report (10-Q/10-K) is ``MEDIUM`` like a KR earnings disclosure, a registration/prospectus is
  ``HIGH`` like KR capital raising, ownership forms are ``INFO`` like KR ownership receipts.
* **News** — ``HIGH`` when the title or collected body names an active watchlist instrument,
  ``MEDIUM`` for a policy/macro topic (the KR producer's own topic, or a declared term in the
  title), otherwise ``INFO``.
* **Calendar** — a release tier table by (market, code); a foreign row keeps its schedule
  source's own tier (``importance_raw``); earnings of a covered instrument are ``MEDIUM``.
"""
from __future__ import annotations

import re
from collections.abc import Iterable, Mapping, Sequence
from typing import Any

from stockbot.markets.us.sources.sec_8k_items import item_spec, normalize_8k_item

LEVELS: tuple[str, ...] = ("CRITICAL", "HIGH", "MEDIUM", "INFO")
_RANK = {level: index for index, level in enumerate(reversed(LEVELS))}

DISCLOSURE_IMPORTANCE_VERSION = "disclosure_importance.v1"
NEWS_IMPORTANCE_VERSION = "news_importance.v1"
CALENDAR_IMPORTANCE_VERSION = "calendar_importance.v1"


def _max_level(levels: Iterable[str]) -> str:
    best = "INFO"
    for level in levels:
        if _RANK.get(level, -1) > _RANK[best]:
            best = level
    return best


# ── disclosures ─────────────────────────────────────────────────────────────────

# KR — the feed's rule (``watchlist_disclosure_feed._importance``), declared as data.
KR_KIND_LEVEL: dict[str, str] = {
    "HARD": "CRITICAL",
    "CAPITAL": "HIGH",
    "CATALYST": "MEDIUM",
    "EARNINGS": "MEDIUM",
    "OPS": "MEDIUM",
}
KR_RISK_LEVEL: dict[str, str] = {
    "CRITICAL": "CRITICAL",
    "RISK": "HIGH",
    "CAUTION": "MEDIUM",
}

# US — the SEC Item registry's risk level → importance (as ``sec_company_filing._metadata_findings``).
SEC_RISK_LEVEL: dict[str, str] = {
    "CRITICAL": "CRITICAL",
    "RISK": "HIGH",
    "CAUTION": "MEDIUM",
    "INFO": "INFO",
}
# An 8-K Item absent from the 32-code registry is not downgraded (the registry's own rule).
SEC_UNKNOWN_ITEM_LEVEL = "MEDIUM"
# Item 2.02 (results of operations) is at least MEDIUM — parity with a KR earnings disclosure.
SEC_ITEM_FLOOR: dict[str, str] = {"2.02": "MEDIUM"}
# Forms other than 8-K, matched on the exact form or a declared prefix (first match wins).
SEC_FORM_LEVEL: tuple[tuple[str, str, str], ...] = (
    ("NT 10-K", "HIGH", "late annual report notice"),
    ("NT 10-Q", "HIGH", "late quarterly report notice"),
    ("10-K", "MEDIUM", "annual report"),
    ("10-Q", "MEDIUM", "quarterly report"),
    ("20-F", "MEDIUM", "foreign annual report"),
    ("40-F", "MEDIUM", "foreign annual report"),
    ("6-K", "MEDIUM", "foreign current report"),
    ("S-1", "HIGH", "registration (capital raising)"),
    ("S-3", "HIGH", "shelf registration (capital raising)"),
    ("S-4", "HIGH", "registration (business combination)"),
    ("F-1", "HIGH", "foreign registration"),
    ("F-3", "HIGH", "foreign shelf registration"),
    ("424B", "HIGH", "prospectus (capital raising)"),
    ("SC 13D", "INFO", "beneficial ownership"),
    ("SC 13G", "INFO", "beneficial ownership"),
    ("4", "INFO", "insider transaction"),
    ("3", "INFO", "insider initial statement"),
    ("5", "INFO", "insider annual statement"),
)


def _sec_form_rule(form: str) -> tuple[str, str] | None:
    normalized = form.strip().upper()
    for prefix, level, label in SEC_FORM_LEVEL:
        # Ownership forms "3"/"4"/"5" are exact (with an optional "/A") — "40-F" is not form 4.
        if prefix.isdigit():
            if normalized in {prefix, f"{prefix}/A"}:
                return level, f"SEC_FORM:{prefix} ({label})"
            continue
        if normalized == prefix or normalized.startswith(prefix):
            return level, f"SEC_FORM:{prefix} ({label})"
    return None


def disclosure_importance(row: Mapping[str, Any]) -> dict[str, Any]:
    """The declared importance of one disclosure row (the watchlist feed's row shape).

    KR rows read ``form_type`` (DART title kind) and ``risk_level``; US rows read ``form_type``
    (the SEC form) and ``filing_items`` (8-K Item codes).
    """
    source = str(row.get("source") or "")
    market = str(row.get("market") or "").upper()
    if market == "US" or source.upper().startswith("SEC"):
        form = str(row.get("form_type") or "").strip().upper()
        if form.startswith("8-K"):
            items = [normalize_8k_item(item) or str(item) for item in row.get("filing_items") or []]
            levels: list[str] = []
            fired: list[str] = []
            for code in items:
                spec = item_spec(code)
                if spec is None:
                    levels.append(SEC_UNKNOWN_ITEM_LEVEL)
                    fired.append(f"{code}=unregistered")
                    continue
                level = SEC_RISK_LEVEL.get(spec.risk_level, "INFO")
                floor = SEC_ITEM_FLOOR.get(code)
                if floor is not None:
                    level = _max_level((level, floor))
                levels.append(level)
                fired.append(f"{code}={spec.risk_level}")
            if not items:
                return {
                    "level": SEC_UNKNOWN_ITEM_LEVEL,
                    "rule_version": DISCLOSURE_IMPORTANCE_VERSION,
                    "rule": "SEC_8K_NO_ITEMS",
                    "basis": {"form_type": form, "filing_items": []},
                }
            return {
                "level": _max_level(levels),
                "rule_version": DISCLOSURE_IMPORTANCE_VERSION,
                "rule": "SEC_8K_ITEM_TABLE",
                "basis": {"form_type": form, "filing_items": items, "item_risk": fired},
            }
        matched = _sec_form_rule(form)
        if matched is not None:
            level, rule = matched
            return {
                "level": level,
                "rule_version": DISCLOSURE_IMPORTANCE_VERSION,
                "rule": rule,
                "basis": {"form_type": form},
            }
        return {
            "level": "INFO",
            "rule_version": DISCLOSURE_IMPORTANCE_VERSION,
            "rule": "SEC_FORM:OTHER",
            "basis": {"form_type": form},
        }
    kind = str(row.get("form_type") or "").strip().upper()
    risk = str(row.get("risk_level") or "").strip().upper()
    level = _max_level((KR_KIND_LEVEL.get(kind, "INFO"), KR_RISK_LEVEL.get(risk, "INFO")))
    return {
        "level": level,
        "rule_version": DISCLOSURE_IMPORTANCE_VERSION,
        "rule": "DART_KIND_RISK_TABLE",
        "basis": {"form_type": kind or None, "risk_level": risk or None},
    }


# ── news ────────────────────────────────────────────────────────────────────────

# KR producer topics (Rust ``desk_collect::kr_market_news::KR_MARKET_NEWS_TOPICS``) that are policy/macro.
NEWS_POLICY_TOPICS = frozenset({"FED", "RATES", "FX", "TRADE", "OIL"})
# Declared title terms for a policy/macro headline (both markets; lower-cased match).
NEWS_POLICY_TERMS: tuple[str, ...] = (
    "fomc", "federal reserve", "fed", "powell", "rate cut", "rate hike", "interest rate",
    "inflation", "cpi", "pce", "payrolls", "jobs report", "unemployment rate", "tariff",
    "treasury yield", "bond yield", "recession", "gdp",
    "연준", "금리", "기준금리", "금통위", "한은", "환율", "원달러", "관세", "물가", "소비자물가",
    "고용", "국채", "유가", "무역수지",
)
_ASCII_TERM = re.compile(r"^[a-z0-9 .]+$")


def _term_hit(text: str, term: str) -> bool:
    if _ASCII_TERM.match(term):
        return re.search(rf"(?<![a-z0-9]){re.escape(term)}(?![a-z0-9])", text) is not None
    return term in text


def watch_mentions(
    text: str, watch: Sequence[Mapping[str, str]],
) -> list[dict[str, str]]:
    """Watchlist instruments named in ``text``: by company name (≥ 2 chars, exact substring),
    or a US ticker only in an explicit form (``$NVDA`` · ``(NASDAQ: NVDA)`` · ``(NYSE: X)``).
    A bare ticker is never matched — ``ON``/``A``/``T`` are ordinary words."""
    found: list[dict[str, str]] = []
    lowered = text.lower()
    for item in watch:
        symbol = str(item.get("symbol") or "").strip().upper()
        market = str(item.get("market") or "").strip().upper()
        name = str(item.get("name") or "").strip()
        hit = False
        if (len(name) >= 2 and name != symbol and name.lower() in lowered) or (market == "US" and symbol and re.search(
            rf"(?:\${re.escape(symbol)}\b|\((?:NASDAQ|NYSE|NYSE American|AMEX)\s*:\s*{re.escape(symbol)}\))",
            text,
        )):
            hit = True
        if hit and symbol:
            found.append({"symbol": symbol, "market": market or "KR", "name": name or symbol})
    return found


def news_importance(
    *,
    title: str,
    body: str | None,
    topic: str | None,
    watch: Sequence[Mapping[str, str]],
) -> dict[str, Any]:
    """The declared importance of one news article (``body`` = the collected article text)."""
    text = f"{title}\n{body or ''}"
    mentions = watch_mentions(text, watch)
    if mentions:
        return {
            "level": "HIGH",
            "rule_version": NEWS_IMPORTANCE_VERSION,
            "rule": "WATCHLIST_MENTION",
            "basis": {
                "matched": mentions,
                "searched": "TITLE+BODY" if body else "TITLE",
            },
        }
    producer_topic = (topic or "").strip().upper() or None
    if producer_topic in NEWS_POLICY_TOPICS:
        return {
            "level": "MEDIUM",
            "rule_version": NEWS_IMPORTANCE_VERSION,
            "rule": "POLICY_TOPIC",
            "basis": {"producer_topic": producer_topic},
        }
    lowered = title.lower()
    terms = [term for term in NEWS_POLICY_TERMS if _term_hit(lowered, term)]
    if terms:
        return {
            "level": "MEDIUM",
            "rule_version": NEWS_IMPORTANCE_VERSION,
            "rule": "POLICY_TERM_IN_TITLE",
            "basis": {"terms": terms[:4], "producer_topic": producer_topic},
        }
    return {
        "level": "INFO",
        "rule_version": NEWS_IMPORTANCE_VERSION,
        "rule": "DEFAULT",
        "basis": {"producer_topic": producer_topic},
    }


# ── calendar ────────────────────────────────────────────────────────────────────

# Release tier table: (market, code) → level. US codes = the econ calendar's `name`
# (``us_market_brief``: NFP · CPI · CORE_CPI · PPI · GDP · PCE); KR codes = the MODS schedule's
# `kind` (CPI · EMPLOYMENT · INDUSTRIAL_ACTIVITY).
RELEASE_TIERS: dict[tuple[str, str], str] = {
    ("US", "FOMC"): "CRITICAL",
    ("US", "NFP"): "HIGH",
    ("US", "CPI"): "HIGH",
    ("US", "CORE_CPI"): "HIGH",
    ("US", "PCE"): "HIGH",
    ("US", "GDP"): "HIGH",
    ("US", "PPI"): "MEDIUM",
    ("KR", "BOK_RATE"): "CRITICAL",
    ("KR", "CPI"): "HIGH",
    ("KR", "EXPORTS"): "HIGH",
    ("KR", "EMPLOYMENT"): "MEDIUM",
    ("KR", "INDUSTRIAL_ACTIVITY"): "MEDIUM",
}
RELEASE_DEFAULT_LEVEL = "INFO"
# The foreign schedule source's own three-level tier.
FOREIGN_RAW_LEVEL: dict[str, str] = {"high": "HIGH", "medium": "MEDIUM", "low": "INFO"}
EARNINGS_LEVEL = "MEDIUM"


def calendar_importance(*, market: str, kind: str, code: str | None,
                        importance_raw: object = None) -> dict[str, Any]:
    """The declared importance of one calendar row (``kind`` = MACRO | EARNINGS)."""
    market = market.upper()
    if kind == "EARNINGS":
        return {
            "level": EARNINGS_LEVEL,
            "rule_version": CALENDAR_IMPORTANCE_VERSION,
            "rule": "EARNINGS_COVERED_INSTRUMENT",
            "basis": {"market": market, "code": code},
        }
    if market not in {"KR", "US"}:
        raw = str(importance_raw or "").strip().lower()
        level = FOREIGN_RAW_LEVEL.get(raw)
        if level is None:
            return {
                "level": None,
                "rule_version": CALENDAR_IMPORTANCE_VERSION,
                "rule": "FOREIGN_SOURCE_TIER",
                "basis": {"importance_raw": importance_raw},
                "blank_reason": "해외 일정 원천이 등급을 주지 않음",
            }
        return {
            "level": level,
            "rule_version": CALENDAR_IMPORTANCE_VERSION,
            "rule": "FOREIGN_SOURCE_TIER",
            "basis": {"importance_raw": importance_raw},
        }
    key = (market, str(code or "").strip().upper())
    level = RELEASE_TIERS.get(key)
    return {
        "level": level or RELEASE_DEFAULT_LEVEL,
        "rule_version": CALENDAR_IMPORTANCE_VERSION,
        "rule": "RELEASE_TIER_TABLE" if level else "RELEASE_TIER_DEFAULT",
        "basis": {"market": market, "code": key[1] or None},
    }


def rule_tables() -> dict[str, Any]:
    """Every table above as data — published beside the values so the desk can show the rule."""
    return {
        DISCLOSURE_IMPORTANCE_VERSION: {
            "kr_kind": KR_KIND_LEVEL,
            "kr_risk": KR_RISK_LEVEL,
            "sec_8k_item_risk": SEC_RISK_LEVEL,
            "sec_8k_unknown_item": SEC_UNKNOWN_ITEM_LEVEL,
            "sec_8k_item_floor": SEC_ITEM_FLOOR,
            "sec_forms": [
                {"form": form, "level": level, "label": label}
                for form, level, label in SEC_FORM_LEVEL
            ],
            "default": "INFO",
        },
        NEWS_IMPORTANCE_VERSION: {
            "watchlist_mention": "HIGH",
            "policy_topics": sorted(NEWS_POLICY_TOPICS),
            "policy_terms": list(NEWS_POLICY_TERMS),
            "policy": "MEDIUM",
            "default": "INFO",
        },
        CALENDAR_IMPORTANCE_VERSION: {
            "release_tiers": [
                {"market": market, "code": code, "level": level}
                for (market, code), level in sorted(RELEASE_TIERS.items())
            ],
            "release_default": RELEASE_DEFAULT_LEVEL,
            "foreign_source_tier": FOREIGN_RAW_LEVEL,
            "earnings": EARNINGS_LEVEL,
        },
    }


__all__ = [
    "CALENDAR_IMPORTANCE_VERSION",
    "DISCLOSURE_IMPORTANCE_VERSION",
    "LEVELS",
    "NEWS_IMPORTANCE_VERSION",
    "calendar_importance",
    "disclosure_importance",
    "news_importance",
    "rule_tables",
    "watch_mentions",
]
