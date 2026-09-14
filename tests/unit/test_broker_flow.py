"""거래원 외국계 순매수 우위 시그널 순수 함수 (V2 kr_broker_foreign_top 포팅) — known-value."""
from __future__ import annotations

import math

import pytest

from stockbot.strategies.signals.flow_signals.broker_flow import (
    BrokerFlowParams,
    BrokerMember,
    BrokerMemberSnapshot,
    compute_broker_flow_signal,
)


def test_none_snapshot_is_honest_none():
    sig = compute_broker_flow_signal(None)
    assert sig.foreign_broker_count == 0
    assert sig.foreign_net_qty is None
    assert sig.net_buy_dominant is False
    assert sig.qualifies is False


def test_empty_snapshot_is_honest_none():
    sig = compute_broker_flow_signal(BrokerMemberSnapshot())
    assert sig.foreign_net_qty is None
    assert sig.qualifies is False


def test_glob_aggregates_preferred_for_net():
    # verified glob_* 우선: net=+5000 (외국계 순매수), buy>sell → net_buy_dominant
    snap = BrokerMemberSnapshot(
        members=(
            BrokerMember(name="UBS", buy_qty=3000.0, is_foreign=True),
            BrokerMember(name="모간스탠리", buy_qty=2000.0, is_foreign=True),
        ),
        foreign_net_qty=5000.0,
        foreign_buy_qty=8000.0,
        foreign_sell_qty=3000.0,
    )
    sig = compute_broker_flow_signal(snap)
    assert sig.foreign_broker_count == 2  # 두 외국계 회원사 매수
    assert sig.foreign_net_qty == 5000.0
    assert sig.foreign_buy_qty == 8000.0
    assert sig.foreign_sell_qty == 3000.0
    # ratio = 8000 / max(3000,1) = 2.6667
    assert sig.buy_dominance_ratio == pytest.approx(8000.0 / 3000.0)
    assert sig.net_buy_dominant is True
    assert sig.qualifies is True  # count(2) >= 2 AND net_dominant


def test_count_below_threshold_not_qualifying():
    # 외국계 net buy 우위지만 매수 외국계 회원사 1개 (< default 2) → not qualifies
    snap = BrokerMemberSnapshot(
        members=(BrokerMember(name="UBS", buy_qty=3000.0, is_foreign=True),),
        foreign_net_qty=3000.0,
    )
    sig = compute_broker_flow_signal(snap)
    assert sig.foreign_broker_count == 1
    assert sig.net_buy_dominant is True
    assert sig.qualifies is False


def test_net_sell_not_dominant():
    # count 2 충족하나 net<0 (외국계 순매도) → not net_buy_dominant → not qualifies
    snap = BrokerMemberSnapshot(
        members=(
            BrokerMember(name="UBS", buy_qty=1000.0, is_foreign=True),
            BrokerMember(name="골드만삭스", buy_qty=1000.0, is_foreign=True),
        ),
        foreign_net_qty=-2000.0,
    )
    sig = compute_broker_flow_signal(snap)
    assert sig.foreign_broker_count == 2
    assert sig.net_buy_dominant is False
    assert sig.qualifies is False


def test_members_fallback_when_no_glob():
    # glob 미제공 → members 의 is_foreign buy/sell 합산 (V2 방식)
    snap = BrokerMemberSnapshot(
        members=(
            BrokerMember(name="UBS", buy_qty=3000.0, sell_qty=1000.0, is_foreign=True),
            BrokerMember(name="모간", buy_qty=2000.0, sell_qty=500.0, is_foreign=True),
            BrokerMember(name="국내증권", buy_qty=9000.0, sell_qty=100.0, is_foreign=False),
        ),
    )
    sig = compute_broker_flow_signal(snap)
    # 외국계만: buy=5000, sell=1500, net=3500
    assert sig.foreign_buy_qty == 5000.0
    assert sig.foreign_sell_qty == 1500.0
    assert sig.foreign_net_qty == 3500.0
    assert sig.foreign_broker_count == 2
    assert sig.qualifies is True


def test_buy_qty_zero_not_counted():
    # is_foreign 이지만 buy_qty=0 (매도측만) → count 미포함 (V2 buy_qty>0 게이트)
    snap = BrokerMemberSnapshot(
        members=(
            BrokerMember(name="UBS", buy_qty=3000.0, is_foreign=True),
            BrokerMember(name="모간", sell_qty=2000.0, is_foreign=True),  # 매도측만
        ),
        foreign_net_qty=1000.0,
    )
    sig = compute_broker_flow_signal(snap)
    assert sig.foreign_broker_count == 1  # 매수 외국계 1개만
    assert sig.qualifies is False  # count 1 < 2


def test_ratio_divzero_guard():
    # foreign_sell=0 → max(0,1)=1 분모 가드 (division by zero 없음)
    snap = BrokerMemberSnapshot(
        members=(
            BrokerMember(name="UBS", buy_qty=3000.0, is_foreign=True),
            BrokerMember(name="모간", buy_qty=2000.0, is_foreign=True),
        ),
        foreign_buy_qty=5000.0,
        foreign_sell_qty=0.0,
        foreign_net_qty=5000.0,
    )
    sig = compute_broker_flow_signal(snap)
    assert sig.buy_dominance_ratio == pytest.approx(5000.0)  # 5000 / max(0,1)


def test_non_finite_glob_falls_back_to_members():
    # glob net 비유한 → 무시. buy/sell 도 비유한 → members 합산 경로
    snap = BrokerMemberSnapshot(
        members=(
            BrokerMember(name="UBS", buy_qty=3000.0, sell_qty=0.0, is_foreign=True),
            BrokerMember(name="모간", buy_qty=2000.0, sell_qty=0.0, is_foreign=True),
        ),
        foreign_net_qty=math.nan,
        foreign_buy_qty=math.nan,
        foreign_sell_qty=math.nan,
    )
    sig = compute_broker_flow_signal(snap)
    assert sig.foreign_net_qty == 5000.0
    assert sig.qualifies is True


def test_glob_net_inconsistent_with_buy_sell_drops_net():
    # field-drift 가드: glob_ntby_qty=+5000 인데 buy-sell=8000-9000=-1000 (모순, |5000-(-1000)|>1)
    # → net None 처리(자기모순 net-buy 태그 금지). qualifies False.
    snap = BrokerMemberSnapshot(
        members=(
            BrokerMember(name="UBS", buy_qty=3000.0, is_foreign=True),
            BrokerMember(name="모간", buy_qty=2000.0, is_foreign=True),
        ),
        foreign_net_qty=5000.0,
        foreign_buy_qty=8000.0,
        foreign_sell_qty=9000.0,
    )
    sig = compute_broker_flow_signal(snap)
    assert sig.foreign_net_qty is None
    assert sig.net_buy_dominant is False
    assert sig.qualifies is False


def test_glob_net_consistent_within_tolerance_kept():
    # net=5000, buy-sell=8000-3000=5000 (일치) → net 유지, qualifies.
    snap = BrokerMemberSnapshot(
        members=(
            BrokerMember(name="UBS", buy_qty=3000.0, is_foreign=True),
            BrokerMember(name="모간", buy_qty=2000.0, is_foreign=True),
        ),
        foreign_net_qty=5000.0,
        foreign_buy_qty=8000.0,
        foreign_sell_qty=3000.0,
    )
    sig = compute_broker_flow_signal(snap)
    assert sig.foreign_net_qty == 5000.0
    assert sig.qualifies is True


def test_params_validation():
    with pytest.raises(ValueError):
        BrokerFlowParams(min_foreign_count=0)


def test_custom_count_threshold():
    p = BrokerFlowParams(min_foreign_count=3)
    snap = BrokerMemberSnapshot(
        members=(
            BrokerMember(name="UBS", buy_qty=3000.0, is_foreign=True),
            BrokerMember(name="모간", buy_qty=2000.0, is_foreign=True),
        ),
        foreign_net_qty=5000.0,
    )
    sig = compute_broker_flow_signal(snap, p)
    assert sig.foreign_broker_count == 2
    assert sig.qualifies is False  # 2 < 3
