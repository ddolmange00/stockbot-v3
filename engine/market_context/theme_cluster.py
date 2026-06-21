"""theme_cluster — cross-symbol theme/event clustering (P8-2, pure / measure-first).

WHAT (대표님 "전쟁→석유/건설" 비전): a single event drives MANY stocks at once. Today V3 has only
PER-SYMBOL news_velocity (news_velocity.py); there is no CROSS-symbol link. This module detects
theme clusters — a keyword shared by >= min_symbols candidates in the same scan — from each
candidate's news keywords.

MEASURE-FIRST (원칙 G + Codex 경고): a theme tag is MORE dangerous than a per-stock tag because it
is cross-symbol AND day-clustered (one event correlates many names on one day, so naive forward
stats over-count). So this module ONLY detects clusters; it attaches NO family_scores and makes NO
ranking/entry change. A theme is a FILE-LEVEL cohort axis (like market_breadth / market_regime —
NOT a per-candidate engine_vote), to be measured with day-cluster-aware stratification BEFORE any
weighting. Promotion is gated on that measurement, never automatic.

PURE: no network, no model, no I/O. Tokenization is deliberately simple (whitespace + punctuation,
stopword + min-length filter) — Korean morphological analysis is a heavier dependency whose value
must itself be measured first; the simple tokenizer is the honest current substrate. Keyword
SOURCE (news titles) is supplied by the caller — NewsArticleRow currently keeps only pub_date, so
wiring a title feed is a separate slice (this module takes pre-extracted keywords so it is testable
and feed-agnostic).
"""
from __future__ import annotations

import re
from collections.abc import Iterable, Mapping
from dataclasses import dataclass, field

__all__ = [
    "DEFAULT_STOPWORDS",
    "ThemeCluster",
    "ThemeClusterParams",
    "detect_theme_clusters",
    "tokenize_title",
]

# Common non-theme Korean/market tokens — a small honest default (domain stopwords), extendable via
# params. NOT a curated theme dictionary (that would be fabricated per 원칙 A); just noise removal.
DEFAULT_STOPWORDS: frozenset[str] = frozenset(
    {
        "주가", "종목", "코스피", "코스닥", "증시", "상승", "하락", "강세", "약세",
        "오늘", "장중", "마감", "전일", "대비", "투자", "시장", "관련", "전망",
        "분석", "speed", "뉴스", "기자", "단독", "속보",
    }
)

# Token = run of Korean/Latin/digit chars; everything else (punctuation, spaces) splits.
_TOKEN_RE = re.compile(r"[0-9A-Za-z가-힣]+")


def _canon(token: str) -> str:
    """Canonical keyword form: lowercase ASCII so 'AI'/'ai' merge; Korean has no casing.

    Applied by BOTH tokenize_title AND detect_theme_clusters so a caller passing externally-extracted
    keywords (not via tokenize_title) still clusters case-consistently (Codex LOW)."""
    return token.lower() if token.isascii() else token


@dataclass(frozen=True)
class ThemeClusterParams:
    min_symbols: int = 2          # a theme needs at least this many distinct symbols
    min_keyword_len: int = 2      # drop 1-char tokens (mostly noise / particles)
    stopwords: frozenset[str] = DEFAULT_STOPWORDS

    def __post_init__(self) -> None:
        if not (isinstance(self.min_symbols, int) and self.min_symbols >= 2):
            raise ValueError(f"min_symbols must be int >= 2, got {self.min_symbols!r}")
        if not (isinstance(self.min_keyword_len, int) and self.min_keyword_len >= 1):
            raise ValueError(f"min_keyword_len must be int >= 1, got {self.min_keyword_len!r}")


@dataclass(frozen=True)
class ThemeCluster:
    """A keyword shared across >= min_symbols candidates in one scan. FILE-LEVEL cohort, not a
    trade signal — measured before any weighting."""

    keyword: str
    symbols: tuple[str, ...]      # sorted, distinct symbols carrying the keyword

    size: int = field(init=False)

    def __post_init__(self) -> None:
        if not self.keyword:
            raise ValueError("ThemeCluster.keyword must be non-empty")
        if len(set(self.symbols)) != len(self.symbols):
            raise ValueError(f"ThemeCluster.symbols must be distinct, got {self.symbols}")
        # A cluster is by definition CROSS-symbol — the value object enforces >= 2 itself (not just
        # the detect() path), since it is part of the public API (Codex LOW).
        if len(self.symbols) < 2:
            raise ValueError(f"ThemeCluster needs >= 2 symbols, got {self.symbols}")
        object.__setattr__(self, "size", len(self.symbols))

    def to_dict(self) -> dict[str, object]:
        return {"keyword": self.keyword, "symbols": list(self.symbols), "size": self.size}


def tokenize_title(title: str, params: ThemeClusterParams | None = None) -> set[str]:
    """Extract candidate theme keywords from a title (lowercased Latin, stopword/min-len filtered).

    Deliberately simple: split on non-alphanumeric runs, drop stopwords and too-short tokens. Korean
    has no token casing; Latin is lowercased so "AI"/"ai" merge. Returns a SET (dedup within title)."""
    p = params or ThemeClusterParams()
    out: set[str] = set()
    for raw in _TOKEN_RE.findall(title or ""):
        tok = _canon(raw)
        if len(tok) < p.min_keyword_len:
            continue
        if tok in p.stopwords:
            continue
        out.add(tok)
    return out


def detect_theme_clusters(
    symbol_keywords: Mapping[str, Iterable[str]],
    params: ThemeClusterParams | None = None,
) -> list[ThemeCluster]:
    """Find keywords shared by >= min_symbols distinct symbols.

    ``symbol_keywords`` maps each candidate symbol to its keyword set (already extracted, e.g. via
    tokenize_title over that symbol's news titles). Returns clusters sorted by size desc then keyword
    — a deterministic order (no fitted scoring; this is a detection substrate, not a ranking).
    Pure: an empty/degenerate input yields []."""
    p = params or ThemeClusterParams()
    # keyword -> set of symbols carrying it
    index: dict[str, set[str]] = {}
    for symbol, kws in symbol_keywords.items():
        if not symbol:
            continue
        for raw_kw in set(kws):  # dedup per symbol
            kw = _canon(raw_kw)  # canonicalize so externally-supplied 'AI'/'ai' merge
            if len(kw) < p.min_keyword_len or kw in p.stopwords:
                continue
            index.setdefault(kw, set()).add(symbol)

    clusters = [
        ThemeCluster(keyword=kw, symbols=tuple(sorted(syms)))
        for kw, syms in index.items()
        if len(syms) >= p.min_symbols
    ]
    clusters.sort(key=lambda c: (-c.size, c.keyword))
    return clusters
