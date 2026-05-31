"""수급/공매도 keyless 신호 → SpecialistVote 태그 (Phase 1-B 펀넬 통합).

검증: 긍정 신호만 태그, family_scores 비움(랭킹 무영향=V3 ⑤ 측정 후 가중),
provider 미주입 omit(data-honest).
"""
from __future__ import annotations

from v3_discord.scanner.short_interest import ShortBalanceDay, ShortSignal
from v3_discord.scanner.signal_enrichment import (
    TAG_SHORT_COVER,
    TAG_SHORT_SURGE,
    TAG_SUPPLY_ACCEL,
    TAG_SUPPLY_STREAK,
    enrich_supply_short,
    short_interest_vote,
    supply_flow_vote,
)
from v3_discord.scanner.supply_flow import InvestorFlowDay, SupplyFlowSignal

# === supply_flow_vote ===

def test_supply_vote_qualifies_tags_streak_no_family_score():
    sig = SupplyFlowSignal(
        combined_streak=3, foreign_streak=3, inst_streak=3,
        combined_net_latest=200.0, accelerating=False, qualifies=True,
    )
    v = supply_flow_vote(sig)
    assert v is not None
    assert v.engine_name == "supply_flow"
    assert TAG_SUPPLY_STREAK in v.votes
    assert TAG_SUPPLY_ACCEL not in v.votes
    assert v.family_scores == {}  # 랭킹 무영향(측정 후 가중)


def test_supply_vote_accelerating_adds_tag():
    sig = SupplyFlowSignal(
        combined_streak=3, foreign_streak=3, inst_streak=3,
        combined_net_latest=200.0, accelerating=True, qualifies=True,
    )
    v = supply_flow_vote(sig)
    assert set(v.votes) == {TAG_SUPPLY_STREAK, TAG_SUPPLY_ACCEL}


def test_supply_vote_no_signal_returns_none():
    """qualifies False·accelerating None → 태그 omit(data-honest)."""
    sig = SupplyFlowSignal(
        combined_streak=1, foreign_streak=1, inst_streak=0,
        combined_net_latest=None, accelerating=None, qualifies=False,
    )
    assert supply_flow_vote(sig) is None


# === short_interest_vote ===

def test_short_vote_cover_tags_no_family_score():
    sig = ShortSignal(
        current_ratio_pct=6.0, prior_ratio_pct=10.0, rel_change=-0.4,
        cover_drop=0.4, cover_meets=True, surge_risk=False, latest_balance_qty=600.0,
    )
    v = short_interest_vote(sig)
    assert v is not None
    assert v.engine_name == "short_interest"
    assert TAG_SHORT_COVER in v.votes
    assert TAG_SHORT_SURGE not in v.votes
    assert v.family_scores == {}


def test_short_vote_surge_tag():
    sig = ShortSignal(
        current_ratio_pct=12.0, prior_ratio_pct=8.0, rel_change=0.5,
        cover_drop=-0.5, cover_meets=False, surge_risk=True, latest_balance_qty=1200.0,
    )
    v = short_interest_vote(sig)
    assert v.votes == [TAG_SHORT_SURGE]


def test_short_vote_no_signal_returns_none():
    sig = ShortSignal(
        current_ratio_pct=None, prior_ratio_pct=None, rel_change=None,
        cover_drop=None, cover_meets=False, surge_risk=False, latest_balance_qty=None,
    )
    assert short_interest_vote(sig) is None


# === enrich_supply_short (seam) ===

class _FakeSupply:
    def __init__(self, flows):
        self._flows = flows

    def get_investor_flows(self, symbol, trading_date):
        return self._flows


class _FakeShort:
    def __init__(self, days):
        self._days = days

    def get_short_balances(self, symbol, trading_date):
        return self._days


def test_enrich_no_providers_is_empty():
    """provider 미주입 → 빈(data-honest, 신호 omit)."""
    assert enrich_supply_short("005930", "2026-06-01") == []


def test_enrich_supply_provider_yields_streak_tag():
    flows = [
        InvestorFlowDay(date="20260529", foreign_net=100.0, inst_net=100.0),
        InvestorFlowDay(date="20260530", foreign_net=100.0, inst_net=100.0),
        InvestorFlowDay(date="20260601", foreign_net=100.0, inst_net=100.0),
    ]
    votes = enrich_supply_short(
        "005930", "2026-06-01", supply_provider=_FakeSupply(flows),
    )
    assert len(votes) == 1
    assert TAG_SUPPLY_STREAK in votes[0].votes


def test_enrich_both_providers_combine():
    flows = [
        InvestorFlowDay(date="20260529", foreign_net=100.0, inst_net=100.0),
        InvestorFlowDay(date="20260530", foreign_net=100.0, inst_net=100.0),
        InvestorFlowDay(date="20260601", foreign_net=100.0, inst_net=100.0),
    ]
    days = [
        ShortBalanceDay(date="20260529", short_ratio_pct=10.0, balance_qty=1000.0),
        ShortBalanceDay(date="20260601", short_ratio_pct=6.0, balance_qty=600.0),
    ]
    votes = enrich_supply_short(
        "005930", "2026-06-01",
        supply_provider=_FakeSupply(flows), short_provider=_FakeShort(days),
    )
    engines = {v.engine_name for v in votes}
    assert engines == {"supply_flow", "short_interest"}


def test_enrich_weak_signal_omits_vote():
    """streak 짧음 → supply vote 없음(provider 있어도 신호 없으면 omit)."""
    flows = [InvestorFlowDay(date="20260601", foreign_net=-50.0, inst_net=100.0)]  # 외인 매도
    votes = enrich_supply_short(
        "005930", "2026-06-01", supply_provider=_FakeSupply(flows),
    )
    assert votes == []
