"""Time-series cross-validation splits — walk-forward + purged/embargoed CPCV (López de Prado).

Why V3 needs this (the "백테스트 DSR/PBO" migration gate, sibling of overfitting.py): the PBO
driver (``backtest_overfitting_runner``) already builds a TxN per-period return matrix and runs
CSCV, but CSCV's plain block split has TWO well-known serial-correlation leaks when the labels are
forward-looking (a candidate's net return spans ``forward_days`` bars):

  - **leakage across the train/test boundary** — a train observation whose label window OVERLAPS a
    test block has seen the same future bars the test block is built from. López de Prado's *purge*
    drops those overlapping train labels (Advances in Financial ML, Ch. 7).
  - **serial-correlation leakage right after a test block** — even non-overlapping train labels
    immediately after a test block are correlated with it. LdP's *embargo* drops a small gap of
    train labels following each test block.

This module supplies pure INDEX math (no returns, no fetch) so the same discipline the daily-bar
verdict already enforces by TIME (look-ahead gate) is available by INDEX for any matrix-shaped
backtest:

  - ``walk_forward_splits`` — rolling chronological in-sample → out-of-sample marching windows
    (Pardo 2008 / LdP 2018): an expanding-or-rolling IS block immediately followed by an OOS block,
    stepped forward. Returns (train_idx, test_idx) tuples over sample indices.
  - ``purged_cpcv_splits`` — combinatorially-purged CV: every way of choosing ``k_test`` of
    ``n_blocks`` contiguous blocks as the test set, with the train set PURGED of labels overlapping
    any test block (by ``label_horizon``) and EMBARGOED for ``embargo`` samples after each test
    block. The combinatorial part (vs walk-forward's single forward march) gives many IS/OOS
    recombinations — the split family CSCV/PBO consumes.

Difference from V2's ``utils/cpcv.py`` (faithful port + two correctness fixes, Codex-reviewed):
V2 purged only the train samples in ``[t_start - horizon, t_start)`` BEFORE each test block and only
embargoed AFTER it. That misses a train label that STARTS before a test block but whose horizon
reaches INTO it (the canonical overlap), and it embargoes blindly even across a block the test set
already owns. Here purge removes any train index ``i`` whose label span ``[i, i+horizon]`` intersects
ANY test index, and embargo removes ``embargo`` train indices strictly after each maximal test run —
the LdP Ch.7 definition. With ``label_horizon=0`` and ``embargo=0`` this reduces to plain CSCV
blocks (so it stays compatible with the existing PBO driver).

Pure: stdlib only (math, itertools), no upward imports (engine/shared/ dependency rule). Matches the
multiple_testing.py / overfitting.py house style: raise on bad input, no silent coercion.
"""
from __future__ import annotations

import itertools
from collections.abc import Iterator


def _validate_n_samples(n_samples: int) -> None:
    if not isinstance(n_samples, int) or n_samples < 1:
        raise ValueError(f"n_samples must be int >= 1, got {n_samples!r}")


def walk_forward_splits(
    n_samples: int,
    *,
    train_size: int,
    test_size: int,
    step: int | None = None,
    expanding: bool = False,
) -> list[tuple[list[int], list[int]]]:
    """Rolling chronological IS→OOS marching windows over ``range(n_samples)``.

    Each window is a contiguous train block of ``train_size`` immediately followed by a contiguous
    test block of ``test_size``; the window's start advances by ``step`` (default = ``test_size``,
    non-overlapping test blocks). The test block is ALWAYS strictly after the train block (no
    look-ahead) and the train block ends exactly where the test block begins (no gap — add an embargo
    via ``purged_cpcv_splits`` if a gap is needed).

    expanding=False (default): rolling — train is the ``train_size`` samples ending at the test start
    (fixed-width IS, the Pardo walk-forward). expanding=True: anchored — train is EVERYTHING from
    index 0 up to the test start (growing IS, the LdP anchored variant); ``train_size`` then only sets
    the FIRST window's minimum train length.

    Returns a list of (train_idx, test_idx); empty if the data can't fit even one window. Index math
    only — no returns touched.
    """
    _validate_n_samples(n_samples)
    if not isinstance(train_size, int) or train_size < 1:
        raise ValueError(f"train_size must be int >= 1, got {train_size!r}")
    if not isinstance(test_size, int) or test_size < 1:
        raise ValueError(f"test_size must be int >= 1, got {test_size!r}")
    if step is None:
        step = test_size
    if not isinstance(step, int) or step < 1:
        raise ValueError(f"step must be int >= 1, got {step!r}")

    splits: list[tuple[list[int], list[int]]] = []
    # test block starts at `train_size`, then marches by `step`.
    test_start = train_size
    while test_start + test_size <= n_samples:
        test_idx = list(range(test_start, test_start + test_size))
        if expanding:
            train_idx = list(range(0, test_start))
        else:
            train_idx = list(range(test_start - train_size, test_start))
        splits.append((train_idx, test_idx))
        test_start += step
    return splits


def _contiguous_runs(sorted_blocks: tuple[int, ...]) -> Iterator[tuple[int, int]]:
    """Yield (run_start_block, run_end_block) inclusive for maximal contiguous block runs.

    e.g. (0,1,2,5,6,9) → (0,2),(5,6),(9,9). Embargo applies after each maximal test run, not after
    every individual block (so adjacent test blocks don't embargo each other).
    """
    if not sorted_blocks:
        return
    run_start = prev = sorted_blocks[0]
    for b in sorted_blocks[1:]:
        if b == prev + 1:
            prev = b
            continue
        yield (run_start, prev)
        run_start = prev = b
    yield (run_start, prev)


def purged_cpcv_splits(
    n_samples: int,
    *,
    n_blocks: int,
    k_test: int,
    label_horizon: int = 0,
    embargo: int = 0,
) -> list[tuple[list[int], list[int]]]:
    """Combinatorially-purged, embargoed CV splits (López de Prado, Advances in Financial ML Ch.7).

    Split ``range(n_samples)`` into ``n_blocks`` contiguous, near-equal blocks (the first
    ``n_samples % n_blocks`` blocks get one extra sample so EVERY sample is covered — no tail is
    silently dropped). For every combination of ``k_test`` blocks chosen as the TEST set
    (C(n_blocks, k_test) splits), the TRAIN set is the remaining blocks' samples with:

      - **purge**: drop any train index ``i`` whose label window ``[i, i + label_horizon]``
        OVERLAPS the label window ``[t, t + label_horizon]`` of ANY test index ``t`` — i.e. the
        bidirectional condition ``i <= t + label_horizon and t <= i + label_horizon``. This removes
        BOTH a test index inside the train forward window AND a train index inside a test forward
        window (the latter is also leakage). ``label_horizon`` is the label's reach BEYOND its own
        bar (an INCLUSIVE span of ``label_horizon`` extra indices), so a label occupying ``L`` bars
        ``[i, i+L-1]`` is passed as ``label_horizon = L - 1`` (NOT ``L`` — that would over-purge one
        index; Codex). ``label_horizon=0`` = a single-bar label → purge removes nothing beyond the
        natural block disjointness.
      - **embargo**: after each maximal contiguous run of test blocks, drop the next ``embargo``
        train indices (serial-correlation gap). Embargo never removes test indices, only train.

    Returns a list of (train_idx, test_idx), each sorted ascending. Pure index math.

    Bounds (raise, never silently coerce — house style):
      - ``n_blocks`` in [2, n_samples] (need >= 2 blocks and at most one block per sample);
      - ``k_test`` in [1, n_blocks-1] (at least one train and one test block);
      - ``label_horizon`` >= 0; ``embargo`` >= 0.
    A combination whose purge+embargo empties the train set is still returned (train_idx=[]) — the
    consumer decides whether an empty-train split is usable (overfitting.py skips degenerate splits),
    rather than this layer hiding it.
    """
    _validate_n_samples(n_samples)
    if not isinstance(n_blocks, int) or not (2 <= n_blocks <= n_samples):
        raise ValueError(f"n_blocks must be int in [2, n_samples={n_samples}], got {n_blocks!r}")
    if not isinstance(k_test, int) or not (1 <= k_test <= n_blocks - 1):
        raise ValueError(f"k_test must be int in [1, n_blocks-1={n_blocks - 1}], got {k_test!r}")
    if not isinstance(label_horizon, int) or label_horizon < 0:
        raise ValueError(f"label_horizon must be int >= 0, got {label_horizon!r}")
    if not isinstance(embargo, int) or embargo < 0:
        raise ValueError(f"embargo must be int >= 0, got {embargo!r}")

    # Contiguous, near-equal blocks covering EVERY sample (remainder spread over leading blocks).
    base = n_samples // n_blocks
    rem = n_samples % n_blocks
    bounds: list[tuple[int, int]] = []  # [start, end) per block
    start = 0
    for b in range(n_blocks):
        size = base + (1 if b < rem else 0)
        bounds.append((start, start + size))
        start += size

    splits: list[tuple[list[int], list[int]]] = []
    for test_blocks in itertools.combinations(range(n_blocks), k_test):
        test_set: set[int] = set()
        for tb in test_blocks:
            s, e = bounds[tb]
            test_set.update(range(s, e))

        train_blocks = [b for b in range(n_blocks) if b not in test_blocks]
        train_raw: list[int] = []
        for ib in train_blocks:
            s, e = bounds[ib]
            train_raw.extend(range(s, e))

        # Purge: drop train i whose label window [i, i+label_horizon] OVERLAPS any test sample's
        # own label window [t, t+label_horizon]. Two windows [a, a+h] and [b, b+h] overlap iff
        # a <= b+h AND b <= a+h (bidirectional interval overlap, LdP Ch.7). The earlier
        # one-directional form (i <= t <= i+h) only caught a TEST index landing inside the TRAIN
        # forward window; it MISSED t < i <= t+h (a train sample landing inside a TEST sample's
        # forward label window), which is label leakage that understated PBO. label_horizon is
        # small for V3 forward windows, so the O(|train|*|test|) scan is fine.
        if label_horizon > 0 and test_set:
            kept: list[int] = []
            for i in train_raw:
                if any((i <= t + label_horizon) and (t <= i + label_horizon) for t in test_set):
                    continue
                kept.append(i)
            train_raw = kept

        # Embargo: drop the `embargo` train indices strictly after each maximal contiguous test run.
        if embargo > 0:
            embargoed: set[int] = set()
            for _run_start, run_end_block in _contiguous_runs(test_blocks):
                run_end = bounds[run_end_block][1]  # exclusive end index of the run's last block
                embargoed.update(range(run_end, min(n_samples, run_end + embargo)))
            if embargoed:
                train_raw = [i for i in train_raw if i not in embargoed]

        splits.append((sorted(train_raw), sorted(test_set)))
    return splits


__all__ = ["purged_cpcv_splits", "walk_forward_splits"]
