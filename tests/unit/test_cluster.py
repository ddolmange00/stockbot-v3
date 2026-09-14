"""Tests for the single greedy level-cluster primitive (trade.levels.cluster).

first-value greedy·transitive-drift 차단·key 추출자·빈 입력·입력 무변형. level_map/level_confluence
가 이 한 프리미티브를 공유한다(§9③ 이원화 해소) — 두 소비자 테스트가 거동보존을 별도로 핀."""
from __future__ import annotations

from dataclasses import dataclass

from stockbot.structure.cluster import cluster_levels


def test_empty_input_yields_empty() -> None:
    assert cluster_levels([], 5.0) == []


def test_single_value_one_cluster() -> None:
    assert cluster_levels([100.0], 5.0) == [[100.0]]


def test_adjacent_within_tol_merge() -> None:
    assert cluster_levels([100.0, 103.0, 105.0], 5.0) == [[100.0, 103.0, 105.0]]


def test_gap_over_tol_splits() -> None:
    assert cluster_levels([100.0, 106.0], 5.0) == [[100.0], [106.0]]


def test_transitive_drift_bounded_by_first_value() -> None:
    # 첫값 기준: 100 시작·104(폭4<=5)·108(폭8>5 새 클러스터)·112(폭4). 한 wide zone 아님.
    out = cluster_levels([100.0, 104.0, 108.0, 112.0], 5.0)
    assert out == [[100.0, 104.0], [108.0, 112.0]]
    for c in out:
        assert c[-1] - c[0] <= 5.0 + 1e-9  # 전체 폭 <= tol


def test_zero_tol_only_exact_dups() -> None:
    assert cluster_levels([100.0, 100.0, 101.0], 0.0) == [[100.0, 100.0], [101.0]]


def test_key_extractor_on_objects() -> None:
    @dataclass(frozen=True)
    class _P:
        price: float
        tag: str

    items = [_P(100.0, "a"), _P(102.0, "b"), _P(110.0, "c")]
    out = cluster_levels(items, 5.0, key=lambda p: p.price)
    assert out == [[items[0], items[1]], [items[2]]]


def test_input_not_mutated() -> None:
    src = [100.0, 101.0, 200.0]
    cluster_levels(src, 5.0)
    assert src == [100.0, 101.0, 200.0]
