"""Tests for theme_cluster — cross-symbol theme detection (P8-2, measure-first)."""
from __future__ import annotations

import pytest

from engine.market_context.theme_cluster import (
    ThemeCluster,
    ThemeClusterParams,
    detect_theme_clusters,
    tokenize_title,
)


# --------------------------------------------------------------------------- #
# tokenize_title
# --------------------------------------------------------------------------- #
def test_tokenize_splits_and_filters() -> None:
    toks = tokenize_title("방산 수주 확대, 원전 수출 기대 (속보)")
    assert "방산" in toks
    assert "원전" in toks
    assert "속보" not in toks  # stopword


def test_tokenize_drops_short_tokens() -> None:
    toks = tokenize_title("A 방산 B")
    assert "방산" in toks
    assert "a" not in toks  # 1-char dropped (min_keyword_len 2)


def test_tokenize_lowercases_latin() -> None:
    assert "ai" in tokenize_title("AI 반도체 기대")


def test_tokenize_empty() -> None:
    assert tokenize_title("") == set()
    assert tokenize_title("!!! ,,,") == set()


# --------------------------------------------------------------------------- #
# ThemeCluster invariants
# --------------------------------------------------------------------------- #
def test_cluster_size_derived() -> None:
    c = ThemeCluster(keyword="방산", symbols=("012450", "064350"))
    assert c.size == 2


def test_cluster_rejects_duplicate_symbols() -> None:
    with pytest.raises(ValueError):
        ThemeCluster(keyword="x", symbols=("A", "A"))


def test_cluster_rejects_empty_keyword() -> None:
    with pytest.raises(ValueError):
        ThemeCluster(keyword="", symbols=("A", "B"))


def test_cluster_rejects_single_symbol() -> None:
    # a cluster is cross-symbol by definition (>= 2)
    with pytest.raises(ValueError):
        ThemeCluster(keyword="방산", symbols=("A",))
    with pytest.raises(ValueError):
        ThemeCluster(keyword="방산", symbols=())


def test_detect_canonicalizes_ascii_case() -> None:
    # externally-supplied 'AI'/'ai' (not via tokenize_title) must still merge into one cluster
    sk = {"A": {"AI"}, "B": {"ai"}}
    clusters = detect_theme_clusters(sk)
    assert len(clusters) == 1
    assert clusters[0].keyword == "ai"
    assert clusters[0].size == 2


# --------------------------------------------------------------------------- #
# detect_theme_clusters
# --------------------------------------------------------------------------- #
def test_detect_shared_keyword() -> None:
    sk = {
        "012450": {"방산", "수주"},
        "064350": {"방산", "철도"},
        "005930": {"반도체"},
    }
    clusters = detect_theme_clusters(sk)
    kws = {c.keyword for c in clusters}
    assert "방산" in kws  # shared by 2 symbols
    assert "반도체" not in kws  # only 1 symbol
    bangsan = next(c for c in clusters if c.keyword == "방산")
    assert set(bangsan.symbols) == {"012450", "064350"}


def test_detect_requires_min_symbols() -> None:
    sk = {"A": {"테마"}, "B": {"다른"}}  # no shared keyword
    assert detect_theme_clusters(sk) == []


def test_detect_min_symbols_param() -> None:
    sk = {"A": {"테마"}, "B": {"테마"}, "C": {"테마"}}
    clusters = detect_theme_clusters(sk, ThemeClusterParams(min_symbols=3))
    assert len(clusters) == 1
    assert clusters[0].size == 3


def test_detect_sorted_by_size_desc() -> None:
    sk = {
        "A": {"big", "small"},
        "B": {"big", "small"},
        "C": {"big"},
    }
    clusters = detect_theme_clusters(sk)
    # "big" (3 symbols) before "small" (2 symbols)
    assert clusters[0].keyword == "big"
    assert clusters[0].size == 3
    assert clusters[1].keyword == "small"


def test_detect_filters_stopwords() -> None:
    sk = {"A": {"코스피", "방산"}, "B": {"코스피", "방산"}}
    clusters = detect_theme_clusters(sk)
    kws = {c.keyword for c in clusters}
    assert "방산" in kws
    assert "코스피" not in kws  # stopword filtered even if shared


def test_detect_empty_input() -> None:
    assert detect_theme_clusters({}) == []


def test_detect_ignores_empty_symbol() -> None:
    sk = {"": {"테마"}, "A": {"테마"}, "B": {"테마"}}
    clusters = detect_theme_clusters(sk)
    # empty symbol dropped; only A,B count
    assert clusters[0].size == 2
    assert "" not in clusters[0].symbols


def test_params_validation() -> None:
    with pytest.raises(ValueError):
        ThemeClusterParams(min_symbols=1)  # a theme needs >= 2


def test_end_to_end_from_titles() -> None:
    # realistic: tokenize each symbol's titles, then cluster
    symbol_titles = {
        "012450": ["한화에어로 방산 수주 급증", "방산 수출 호조"],
        "064350": ["현대로템 방산 부문 강세"],
        "005930": ["삼성전자 반도체 실적"],
    }
    sk = {sym: set().union(*(tokenize_title(t) for t in titles))
          for sym, titles in symbol_titles.items()}
    clusters = detect_theme_clusters(sk)
    assert any(c.keyword == "방산" and c.size == 2 for c in clusters)
