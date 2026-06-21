"""cross_validation — walk-forward + purged/embargoed CPCV split index math (López de Prado)."""
from __future__ import annotations

import math
from itertools import combinations

import pytest

from engine.shared.quant.cross_validation import purged_cpcv_splits, walk_forward_splits

# ──────────────────────────────────────────────────────── walk_forward_splits


def test_walk_forward_tiles_non_overlapping():
    # 10 samples, train 4 / test 2, default step = test_size = 2 → 3 windows tiling [4..10).
    sp = walk_forward_splits(10, train_size=4, test_size=2)
    assert sp == [
        ([0, 1, 2, 3], [4, 5]),
        ([2, 3, 4, 5], [6, 7]),
        ([4, 5, 6, 7], [8, 9]),
    ]


def test_walk_forward_test_always_after_train():
    for train_idx, test_idx in walk_forward_splits(20, train_size=6, test_size=3, step=2):
        assert max(train_idx) < min(test_idx)  # strict no-look-ahead
        assert len(train_idx) == 6
        assert len(test_idx) == 3


def test_walk_forward_rolling_fixed_width_train():
    sp = walk_forward_splits(12, train_size=5, test_size=2, step=2)
    for train_idx, _ in sp:
        assert len(train_idx) == 5  # rolling = fixed-width IS


def test_walk_forward_expanding_grows_train():
    sp = walk_forward_splits(12, train_size=4, test_size=2, step=2, expanding=True)
    # expanding (anchored): train always starts at 0 and grows
    assert sp[0][0] == [0, 1, 2, 3]
    assert sp[1][0] == [0, 1, 2, 3, 4, 5]
    assert sp[2][0] == [0, 1, 2, 3, 4, 5, 6, 7]
    for train_idx, _ in sp:
        assert train_idx[0] == 0


def test_walk_forward_custom_step_overlapping_tests():
    sp = walk_forward_splits(10, train_size=3, test_size=2, step=1)
    # step 1 < test_size 2 → test blocks overlap across windows but each window is internally valid
    starts = [t[0] for _, t in sp]
    assert starts == [3, 4, 5, 6, 7, 8]


def test_walk_forward_empty_when_no_fit():
    assert walk_forward_splits(5, train_size=4, test_size=2) == []  # 4+2 > 5
    assert walk_forward_splits(6, train_size=4, test_size=2) == [([0, 1, 2, 3], [4, 5])]


def test_walk_forward_rejects_bad_input():
    for kwargs in (
        {"train_size": 0, "test_size": 2},
        {"train_size": 4, "test_size": 0},
        {"train_size": 4, "test_size": 2, "step": 0},
    ):
        with pytest.raises(ValueError):
            walk_forward_splits(10, **kwargs)
    with pytest.raises(ValueError):
        walk_forward_splits(0, train_size=1, test_size=1)


# ──────────────────────────────────────────────────────── purged_cpcv_splits


def test_cpcv_count_is_n_choose_k():
    # C(6, 2) = 15 splits.
    sp = purged_cpcv_splits(60, n_blocks=6, k_test=2)
    assert len(sp) == len(list(combinations(range(6), 2))) == 15


def test_cpcv_plain_blocks_partition_all_samples():
    # label_horizon=0, embargo=0 → train + test (union) covers EVERY sample, disjoint.
    sp = purged_cpcv_splits(12, n_blocks=4, k_test=2)
    for train_idx, test_idx in sp:
        assert set(train_idx).isdisjoint(test_idx)
        assert sorted(set(train_idx) | set(test_idx)) == list(range(12))


def test_cpcv_covers_uneven_blocks():
    # 13 samples / 4 blocks → remainder spread over leading blocks; every sample covered.
    sp = purged_cpcv_splits(13, n_blocks=4, k_test=1)
    for train_idx, test_idx in sp:
        assert sorted(set(train_idx) | set(test_idx)) == list(range(13))


def test_cpcv_purge_drops_overlapping_train_labels():
    # 12 samples, 4 blocks of 3: [0-2][3-5][6-8][9-11]. Split test = blocks 1,2 → test [3..8].
    # train blocks 0,3 → raw [0,1,2,9,10,11]. With label_horizon=2 the purge is BIDIRECTIONAL: drop
    # train i iff its label window [i, i+2] overlaps ANY test sample's label window [t, t+2].
    #   i=1 → [1,3] overlaps test 3's [3,5] → drop.   i=2 → [2,4] overlaps test 3's [3,5] → drop.
    #   i=9 → [9,11] overlaps test 8's label [8,10] (test 8's outcome uses data through 10) → drop.
    #   i=10 → [10,12] overlaps test 8's [8,10] at 10 → drop.
    #   i=0 → [0,2] overlaps no test label → keep.    i=11 → [11,13] overlaps no test label → keep.
    # (The earlier one-directional purge kept 9,10 — a real leak: those rows share outcome data with
    #  test sample 8's forward label, understating PBO. audit-2 P1.)
    sp_no = purged_cpcv_splits(12, n_blocks=4, k_test=2, label_horizon=0)
    sp_h2 = purged_cpcv_splits(12, n_blocks=4, k_test=2, label_horizon=2)
    target = [3, 4, 5, 6, 7, 8]
    train_no = next(tr for tr, te in sp_no if te == target)
    train_h2 = next(tr for tr, te in sp_h2 if te == target)
    assert train_no == [0, 1, 2, 9, 10, 11]
    assert train_h2 == [0, 11]  # bidirectional: 1,2 AND 9,10 purged (label-window overlap both sides)


def test_cpcv_embargo_drops_train_after_test_run():
    # Same split test = blocks 1,2 ([3..8]); the maximal test run ends at exclusive index 9.
    # embargo=2 drops train indices 9,10 (the two right after the run). 11 survives.
    sp = purged_cpcv_splits(12, n_blocks=4, k_test=2, embargo=2)
    target = [3, 4, 5, 6, 7, 8]
    train = next(tr for tr, te in sp if te == target)
    assert train == [0, 1, 2, 11]


def test_cpcv_embargo_per_maximal_run_not_per_block():
    # test = blocks 0,2 ([0-2] and [6-8]) → TWO separate runs. embargo applies after EACH run.
    # run1 ends at 3 → drop [3]; run2 ends at 9 → drop [9]. train blocks 1,3 raw [3,4,5,9,10,11].
    sp = purged_cpcv_splits(12, n_blocks=4, k_test=2, embargo=1)
    target = [0, 1, 2, 6, 7, 8]
    train = next(tr for tr, te in sp if te == target)
    assert train == [4, 5, 10, 11]


def test_cpcv_purge_horizon_zero_is_noop_beyond_blocks():
    sp0 = purged_cpcv_splits(12, n_blocks=4, k_test=2, label_horizon=0, embargo=0)
    # disjoint blocks already → purge removes nothing; train sizes are full non-test blocks.
    for train_idx, test_idx in sp0:
        assert len(train_idx) == 12 - len(test_idx)


def test_cpcv_rejects_bad_params():
    with pytest.raises(ValueError):
        purged_cpcv_splits(12, n_blocks=1, k_test=1)         # n_blocks < 2
    with pytest.raises(ValueError):
        purged_cpcv_splits(12, n_blocks=4, k_test=4)         # k_test == n_blocks
    with pytest.raises(ValueError):
        purged_cpcv_splits(12, n_blocks=4, k_test=0)         # k_test < 1
    with pytest.raises(ValueError):
        purged_cpcv_splits(3, n_blocks=4, k_test=1)          # n_blocks > n_samples
    with pytest.raises(ValueError):
        purged_cpcv_splits(12, n_blocks=4, k_test=1, label_horizon=-1)
    with pytest.raises(ValueError):
        purged_cpcv_splits(12, n_blocks=4, k_test=1, embargo=-1)


def test_cpcv_test_sets_are_block_unions():
    # Each split's test index set must be exactly the union of the chosen blocks' indices.
    n, nb, k = 12, 4, 2
    sp = purged_cpcv_splits(n, n_blocks=nb, k_test=k)
    block = n // nb
    block_idx = {b: set(range(b * block, (b + 1) * block)) for b in range(nb)}
    seen_test_block_sets = set()
    for _train, test in sp:
        # find which blocks this test set equals
        for combo in combinations(range(nb), k):
            if set(test) == set().union(*(block_idx[b] for b in combo)):
                seen_test_block_sets.add(combo)
                break
        else:
            raise AssertionError(f"test set {test} is not a clean block union")
    assert len(seen_test_block_sets) == math.comb(nb, k)


def test_purge_is_bidirectional_no_label_window_overlap():
    # audit-2 P1: purge must drop a train index whose label window [i, i+h] overlaps ANY test
    # index's label window [t, t+h] in BOTH directions. The earlier one-directional form
    # (i <= t <= i+h) missed t < i <= t+h (train sample inside a test forward window) = leakage.
    h = 2
    splits = purged_cpcv_splits(8, n_blocks=4, k_test=2, label_horizon=h)
    for train, test in splits:
        for i in train:
            for t in test:
                assert not (i <= t + h and t <= i + h), f"train {i} leaks vs test {t}"
    # reproduced counterexample: test set {0,1,6,7} — the old one-directional purge kept train 2,3.
    train, _ = next((tr, te) for tr, te in splits if te == [0, 1, 6, 7])
    assert 2 not in train and 3 not in train
