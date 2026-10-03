"""Order-book imbalance (OBI) pure signal + live provider parse (T4/AB-0002, "OFI" gate).

네트워크 0: compute_obi는 순수, provider는 fake KIS 클라이언트(query) 주입. probe-verified
필드명(bidp_rsqn{i}/askp_rsqn{i}, output1[0] dict, 값=STRING)으로만 parse 검증.
"""
from __future__ import annotations

import pytest

from stockbot.strategies.signals.flow_signals.order_book_imbalance import (
    ObiParams,
    OrderBookSnapshot,
    compute_obi,
)

# --------------------------------------------------------------------------- #
# compute_obi (pure)
# --------------------------------------------------------------------------- #

def test_bid_heavy_positive_tag():
    snap = OrderBookSnapshot(bid_sizes=[100, 90, 80, 70, 60], ask_sizes=[10, 9, 8, 7, 6])
    sig = compute_obi(snap)
    assert sig is not None
    assert sig.obi > 0
    assert sig.is_bid_heavy is True
    assert sig.is_ask_heavy is False


def test_ask_heavy_negative_tag():
    snap = OrderBookSnapshot(bid_sizes=[10, 9, 8, 7, 6], ask_sizes=[100, 90, 80, 70, 60])
    sig = compute_obi(snap)
    assert sig is not None
    assert sig.obi < 0
    assert sig.is_ask_heavy is True
    assert sig.is_bid_heavy is False


def test_balanced_book_below_threshold_neither_heavy():
    snap = OrderBookSnapshot(bid_sizes=[100, 100, 100, 100, 100],
                             ask_sizes=[100, 100, 100, 100, 100])
    sig = compute_obi(snap)
    assert sig is not None
    assert sig.obi == 0.0
    assert sig.is_bid_heavy is False
    assert sig.is_ask_heavy is False  # vote() turns this into None (omit)


def test_k_level_summation_correctness_known_values():
    """top-K=5만 합산: L6의 거대 잔량은 무시돼야 한다(부분 합 날조 금지의 역 — 정확히 K개만)."""
    snap = OrderBookSnapshot(bid_sizes=[1, 2, 3, 4, 5, 9999], ask_sizes=[5, 4, 3, 2, 1, 9999])
    sig = compute_obi(snap, ObiParams(levels=5))
    assert sig is not None
    assert sig.bid_depth == 15.0   # 1+2+3+4+5 (L6=9999 ignored)
    assert sig.ask_depth == 15.0
    assert sig.levels_used == 5
    assert sig.obi == 0.0


def test_k_param_changes_summation():
    snap = OrderBookSnapshot(bid_sizes=[10, 0, 0], ask_sizes=[0, 0, 0])
    # K=1: only L1 → bid 10 / ask 0 → obi = +1
    s1 = compute_obi(snap, ObiParams(levels=1))
    assert s1 is not None and s1.obi == 1.0 and s1.bid_depth == 10.0
    # K=3: still only L1 has volume → same totals, obi +1
    s3 = compute_obi(snap, ObiParams(levels=3))
    assert s3 is not None and s3.bid_depth == 10.0 and s3.ask_depth == 0.0 and s3.obi == 1.0


def test_threshold_param_gates_tag():
    snap = OrderBookSnapshot(bid_sizes=[60, 50, 40, 30, 20], ask_sizes=[40, 30, 20, 10, 5])
    sig_default = compute_obi(snap)            # threshold 0.3
    assert sig_default is not None
    # raise the threshold above the actual obi → neither heavy
    sig_strict = compute_obi(snap, ObiParams(obi_threshold=0.99))
    assert sig_strict is not None
    assert sig_strict.is_bid_heavy is False and sig_strict.is_ask_heavy is False


def test_fewer_than_k_levels_is_none():
    snap = OrderBookSnapshot(bid_sizes=[1, 2, 3], ask_sizes=[1, 2, 3])  # only 3 < K=5
    assert compute_obi(snap) is None


def test_zero_total_size_is_none():
    snap = OrderBookSnapshot(bid_sizes=[0, 0, 0, 0, 0], ask_sizes=[0, 0, 0, 0, 0])
    assert compute_obi(snap) is None  # 분모 0 → OBI 미정의


def test_non_finite_size_is_none():
    nan = float("nan")
    snap = OrderBookSnapshot(bid_sizes=[1, 2, 3, 4, nan], ask_sizes=[1, 2, 3, 4, 5])
    assert compute_obi(snap) is None
    inf = float("inf")
    snap_inf = OrderBookSnapshot(bid_sizes=[1, 2, 3, 4, inf], ask_sizes=[1, 2, 3, 4, 5])
    assert compute_obi(snap_inf) is None


def test_negative_size_is_none():
    snap = OrderBookSnapshot(bid_sizes=[1, 2, 3, 4, -5], ask_sizes=[1, 2, 3, 4, 5])
    assert compute_obi(snap) is None


def test_bool_size_rejected():
    """bool은 int 서브타입 — 잔량으로 들어오면 손상으로 보고 None(타입 위생)."""
    snap = OrderBookSnapshot(bid_sizes=[1, 2, 3, 4, True], ask_sizes=[1, 2, 3, 4, 5])
    assert compute_obi(snap) is None


def test_params_validation():
    with pytest.raises(ValueError):
        ObiParams(levels=0)
    with pytest.raises(ValueError):
        ObiParams(levels=11)
    with pytest.raises(ValueError):
        ObiParams(obi_threshold=0.0)
    with pytest.raises(ValueError):
        ObiParams(obi_threshold=1.0)
