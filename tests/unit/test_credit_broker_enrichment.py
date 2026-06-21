"""신용잔고/거래원 외국계 soft-tag enrichment (V2 포팅, measure-then-weight)."""
from __future__ import annotations

from engine.signals.flow_signals.broker_flow import (
    BrokerMember,
    BrokerMemberSnapshot,
    compute_broker_flow_signal,
)
from engine.signals.flow_signals.credit_balance import (
    CreditBalanceDay,
    compute_credit_balance_signal,
)
from v3_discord.scanner.signal_enrichment import (
    TAG_CREDIT_BALANCE_DROP,
    TAG_FOREIGN_BROKER_NET_BUY,
    broker_flow_vote,
    credit_balance_vote,
    enrich_broker_flow,
    enrich_credit_balance,
)

# ── credit_balance_vote ───────────────────────────────────────────────────


def _credit_drop():
    return compute_credit_balance_signal(
        [CreditBalanceDay("20260604", 100.0), CreditBalanceDay("20260605", 90.0)]
    )


def test_credit_drop_emits_tag():
    v = credit_balance_vote(_credit_drop())
    assert v is not None
    assert v.votes == [TAG_CREDIT_BALANCE_DROP]
    assert v.family_scores == {}  # measure-then-weight: 랭킹 무영향
    assert v.engine_name == "credit_balance"
    assert v.risk_flags == []


def test_credit_no_drop_is_none():
    sig = compute_credit_balance_signal(
        [CreditBalanceDay("20260604", 100.0), CreditBalanceDay("20260605", 99.0)]
    )
    assert credit_balance_vote(sig) is None  # drop 1% < 5%


class _FakeCreditProvider:
    def __init__(self, days):
        self._days = days

    def get_credit_balances(self, symbol, trading_date):
        return self._days


def test_enrich_credit_attaches_tag():
    days = [CreditBalanceDay("20260604", 100.0), CreditBalanceDay("20260605", 90.0)]
    votes = enrich_credit_balance("005930", "2026-06-05", credit_provider=_FakeCreditProvider(days))
    assert len(votes) == 1
    assert votes[0].votes == [TAG_CREDIT_BALANCE_DROP]


def test_enrich_credit_no_provider_is_empty():
    assert enrich_credit_balance("005930", "2026-06-05") == []


def test_enrich_credit_none_series_is_empty():
    assert enrich_credit_balance(
        "005930", "2026-06-05", credit_provider=_FakeCreditProvider(None)
    ) == []


# ── broker_flow_vote ──────────────────────────────────────────────────────


def _broker_dominant():
    snap = BrokerMemberSnapshot(
        members=(
            BrokerMember(name="UBS", buy_qty=3000.0, is_foreign=True),
            BrokerMember(name="모간", buy_qty=2000.0, is_foreign=True),
        ),
        foreign_net_qty=5000.0,
    )
    return compute_broker_flow_signal(snap)


def test_broker_dominant_emits_tag():
    v = broker_flow_vote(_broker_dominant())
    assert v is not None
    assert v.votes == [TAG_FOREIGN_BROKER_NET_BUY]
    assert v.family_scores == {}
    assert v.engine_name == "broker_flow"


def test_broker_not_dominant_is_none():
    snap = BrokerMemberSnapshot(
        members=(BrokerMember(name="UBS", buy_qty=3000.0, is_foreign=True),),
        foreign_net_qty=3000.0,
    )
    assert broker_flow_vote(compute_broker_flow_signal(snap)) is None  # count 1 < 2


class _FakeBrokerProvider:
    def __init__(self, snapshot):
        self._s = snapshot

    def get_broker_snapshot(self, symbol):
        return self._s


def test_enrich_broker_attaches_tag():
    snap = BrokerMemberSnapshot(
        members=(
            BrokerMember(name="UBS", buy_qty=3000.0, is_foreign=True),
            BrokerMember(name="모간", buy_qty=2000.0, is_foreign=True),
        ),
        foreign_net_qty=5000.0,
    )
    votes = enrich_broker_flow("005930", broker_provider=_FakeBrokerProvider(snap))
    assert len(votes) == 1
    assert votes[0].votes == [TAG_FOREIGN_BROKER_NET_BUY]


def test_enrich_broker_no_provider_is_empty():
    assert enrich_broker_flow("005930") == []


def test_enrich_broker_none_snapshot_is_empty():
    assert enrich_broker_flow("005930", broker_provider=_FakeBrokerProvider(None)) == []
