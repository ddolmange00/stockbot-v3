"""Frozen reference copy of the legacy exit verdict ``gen_disclosure_parity.py`` records.

``stockbot/position/news_invalidation.py`` (the legacy runner's adverse-filing exit) was deleted
in STR-25 (C) on 2026-10-03: its verdict is the Rust ``stock_strategy::disclosure::exit_trigger``
(STR-26), and nothing else read it. The generator still records the legacy verdict beside the
canon one, so the two functions it called are copied here verbatim from the last revision that
had them (``b2689011``) — the parameters, the verdict and nothing else. This is a test
reference, not a code path: nothing outside the generator imports it.
"""
from __future__ import annotations

from dataclasses import dataclass

_DEFAULT_MALAISE_CATEGORIES: frozenset[str] = frozenset(
    {
        "audit_rejection",
        "embezzlement",
        "delisting",
        "bankruptcy",
        "trading_halt",
        "capital_reduction",
        "rights_issue",
        "dilutive_bond",
        "unfaithful_disclosure",
    }
)


@dataclass(frozen=True)
class NewsInvalidationParams:
    enabled: bool = True
    malaise_categories: frozenset[str] = _DEFAULT_MALAISE_CATEGORIES
    require_block_grade: bool = False


@dataclass(frozen=True)
class NewsInvalidationVerdict:
    invalidated: bool
    reason_token: str | None
    categories: tuple[str, ...]


def evaluate_news_invalidation(assessment, params: NewsInvalidationParams) -> NewsInvalidationVerdict:
    if not params.enabled:
        return NewsInvalidationVerdict(False, "disabled", ())
    if assessment is None:
        return NewsInvalidationVerdict(False, "no_data", ())

    evaluated = tuple(assessment.categories)
    matched = tuple(c for c in evaluated if c in params.malaise_categories)
    if not matched:
        return NewsInvalidationVerdict(False, "clean" if not evaluated else "no_malaise", evaluated)
    if params.require_block_grade and not assessment.block_entry:
        return NewsInvalidationVerdict(False, "not_block_grade", evaluated)

    worst_cat = assessment.worst.category if assessment.worst is not None else None
    trigger_cat = worst_cat if (worst_cat in params.malaise_categories) else sorted(matched)[0]
    return NewsInvalidationVerdict(True, f"news_invalidation:{trigger_cat}", evaluated)
