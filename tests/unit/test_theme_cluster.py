"""Tests for theme_cluster — cross-symbol theme detection (P8-2)."""
from __future__ import annotations

import pytest

from stockbot.market_data.market_context.theme_cluster import (
    THEME_LEADER_TURNOVER_RANK,
    THEME_MIN_CLUSTER_SIZE,
    ThemeCluster,
    ThemeClusterParams,
    assign_theme_membership,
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


# --------------------------------------------------------------------------- #
# assign_theme_membership (A1 리더 판정 v1)
# --------------------------------------------------------------------------- #
def _cluster(kw: str, symbols: tuple[str, ...]) -> ThemeCluster:
    return ThemeCluster(keyword=kw, symbols=symbols)


def test_membership_leader_by_turnover_rank() -> None:
    # 3-symbol cluster; top-2 by turnover = leaders, 3rd = member only.
    cluster = _cluster("방산", ("A", "B", "C"))
    m = assign_theme_membership(
        [cluster], {"A": 100.0, "B": 90.0, "C": 10.0}, rs_leader_symbols=set()
    )
    assert m["A"].is_member and m["A"].is_leader          # rank 1
    assert m["B"].is_member and m["B"].is_leader          # rank 2 (THEME_LEADER_TURNOVER_RANK)
    assert m["C"].is_member and not m["C"].is_leader      # rank 3 → member only
    assert THEME_LEADER_TURNOVER_RANK == 2


def test_membership_leader_by_rs_even_if_low_turnover() -> None:
    # RS_LEADER makes a low-turnover member a leader (donsan 대장주 v1 = turnover rank OR RS).
    cluster = _cluster("원전", ("A", "B", "C"))
    m = assign_theme_membership(
        [cluster], {"A": 100.0, "B": 90.0, "C": 5.0}, rs_leader_symbols={"C"}
    )
    assert m["C"].is_leader                               # RS leader despite lowest turnover


def test_membership_none_turnover_never_leader_by_turnover() -> None:
    # None turnover sorts last → not a turnover leader; still a member; RS can still promote.
    cluster = _cluster("이차전지", ("A", "B", "C"))
    m = assign_theme_membership(
        [cluster], {"A": None, "B": None, "C": 50.0}, rs_leader_symbols=set()
    )
    assert m["C"].is_leader                               # only finite turnover → rank 1
    # A,B (None) fill the remaining top-2 slot deterministically by symbol, but neither outranks C.
    assert m["C"].is_member and m["A"].is_member and m["B"].is_member


def test_membership_leader_in_any_cluster_wins() -> None:
    # symbol in two clusters: leader in one, member in the other → leader overall.
    c1 = _cluster("방산", ("A", "B", "C"))       # A is turnover leader here
    c2 = _cluster("원전", ("A", "X", "Y"))       # A lowest turnover here
    m = assign_theme_membership(
        [c1, c2],
        {"A": 100.0, "B": 90.0, "C": 10.0, "X": 200.0, "Y": 150.0},
        rs_leader_symbols=set(),
    )
    assert m["A"].is_leader                               # leader in c1 sticks across c2


def test_membership_empty_clusters() -> None:
    assert assign_theme_membership([], {}, rs_leader_symbols=set()) == {}


def test_membership_deterministic_turnover_tie_break() -> None:
    # equal turnover → symbol asc tie-break (deterministic top-2).
    cluster = _cluster("테마", ("C", "A", "B"))
    m = assign_theme_membership(
        [cluster], {"A": 50.0, "B": 50.0, "C": 50.0}, rs_leader_symbols=set()
    )
    assert m["A"].is_leader and m["B"].is_leader          # A,B win by symbol order
    assert not m["C"].is_leader


def test_theme_min_cluster_size_constant() -> None:
    # membership 은 캡처된 클러스터 전부에 부여 — size 게이트는 호출부(detect min_symbols)가 담당.
    assert THEME_MIN_CLUSTER_SIZE == 3


def test_all_missing_turnover_cluster_has_no_turnover_leader():
    # 전원 turnover 결측 클러스터: 알파벳 tie-break 가 임의 심볼을 리더로 만들면 안 된다 —
    # 리더 경로는 RS_LEADER 만 남는다(quant-review S3-2 회귀 가드).
    from stockbot.market_data.market_context.theme_cluster import (
        ThemeCluster,
        assign_theme_membership,
    )

    cluster = ThemeCluster(keyword="테마", symbols=("000111", "000222", "000333"))
    memb = assign_theme_membership(
        [cluster], turnover_by_symbol={}, rs_leader_symbols=frozenset({"000333"})
    )
    assert all(m.is_member for m in memb.values())
    assert not memb["000111"].is_leader
    assert not memb["000222"].is_leader
    assert memb["000333"].is_leader  # RS 경로만 유효
