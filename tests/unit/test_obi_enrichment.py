"""OBI 호가 임밸런스 soft-tag enrichment (T4/AB-0002, measure-then-weight)."""
from __future__ import annotations

from engine.signals.flow_signals.order_book_imbalance import OrderBookSnapshot, compute_obi
from v3_discord.scanner.signal_enrichment import (
    TAG_OBI_ASK_HEAVY,
    TAG_OBI_BID_HEAVY,
    enrich_obi,
    obi_vote,
)


def _bid_heavy():
    return compute_obi(OrderBookSnapshot(bid_sizes=[100, 90, 80, 70, 60],
                                         ask_sizes=[10, 9, 8, 7, 6]))


def _ask_heavy():
    return compute_obi(OrderBookSnapshot(bid_sizes=[10, 9, 8, 7, 6],
                                         ask_sizes=[100, 90, 80, 70, 60]))


def _balanced():
    return compute_obi(OrderBookSnapshot(bid_sizes=[100, 100, 100, 100, 100],
                                         ask_sizes=[100, 100, 100, 100, 100]))


def test_bid_heavy_emits_bid_tag():
    v = obi_vote(_bid_heavy())
    assert v is not None
    assert v.votes == [TAG_OBI_BID_HEAVY]
    assert v.family_scores == {}        # measure-then-weight: 랭킹 무영향
    assert v.risk_flags == []
    assert v.engine_name == "order_book_imbalance"


def test_ask_heavy_emits_ask_tag():
    v = obi_vote(_ask_heavy())
    assert v is not None
    assert v.votes == [TAG_OBI_ASK_HEAVY]


def test_balanced_book_is_none():
    assert obi_vote(_balanced()) is None   # |OBI| < threshold → omit


def test_none_signal_is_none():
    assert obi_vote(None) is None


class _FakeOrderBookProvider:
    def __init__(self, snapshot):
        self._s = snapshot

    def get_order_book(self, symbol):
        return self._s


def test_enrich_with_provider_attaches_bid_tag():
    snap = OrderBookSnapshot(bid_sizes=[100, 90, 80, 70, 60], ask_sizes=[10, 9, 8, 7, 6])
    votes = enrich_obi("005930", order_book_provider=_FakeOrderBookProvider(snap))
    assert len(votes) == 1
    assert votes[0].votes == [TAG_OBI_BID_HEAVY]


def test_enrich_no_provider_is_empty():
    assert enrich_obi("005930") == []


def test_enrich_provider_returns_none_is_empty():
    # 조회/파싱 실패(None snapshot) → omit(honest)
    assert enrich_obi("005930", order_book_provider=_FakeOrderBookProvider(None)) == []


def test_enrich_balanced_snapshot_is_empty():
    # 스냅샷은 있으나 중립(|OBI|<threshold) → omit
    balanced = OrderBookSnapshot(bid_sizes=[100, 100, 100, 100, 100],
                                 ask_sizes=[100, 100, 100, 100, 100])
    assert enrich_obi("005930", order_book_provider=_FakeOrderBookProvider(balanced)) == []
