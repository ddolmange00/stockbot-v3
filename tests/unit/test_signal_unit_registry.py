"""PER_STOCK tag registry (signal_unit_registry) — drift guard + invariant.

이 레지스트리는 multi-tag stratified edge 측정 family의 SSOT. day-stratified 측정은 PER_STOCK 태그만
유효(DAY_LEVEL breadth/regime은 within-day contrast 없음). 이 테스트가 family 무결성 + DAY_LEVEL 미포함을 고정.
"""
from __future__ import annotations

from v3_discord.scanner.reject_tracker import signal_unit_registry as reg


def test_per_stock_tags_unique_nonempty_strings():
    tags = reg.PER_STOCK_TAGS
    assert len(tags) == len(set(tags))                         # no duplicates
    assert all(isinstance(t, str) and t.strip() for t in tags)  # non-empty strings


def test_family_groups_partition_per_stock_tags():
    # every PER_STOCK tag has exactly one family; families are disjoint and cover the set.
    grouped = (
        reg.MOMENTUM_TAGS + reg.FLOW_TAGS + reg.FUNDAMENTAL_TAGS
        + reg.NEWS_TAGS + reg.INTRADAY_MICRO_TAGS
    )
    assert set(grouped) == set(reg.PER_STOCK_TAGS)
    assert len(grouped) == len(reg.PER_STOCK_TAGS)             # disjoint (no tag in two families)
    for tag in reg.PER_STOCK_TAGS:
        assert reg.TAG_FAMILY[tag] in {
            "momentum", "flow", "fundamental", "news", "intraday_micro"
        }


def test_family_of_known_and_unknown():
    assert reg.family_of(reg.PER_STOCK_TAGS[0]) == reg.TAG_FAMILY[reg.PER_STOCK_TAGS[0]]
    assert reg.family_of("NOT_A_REAL_TAG") == "unregistered"


def test_tags_are_the_real_sourced_constants():
    # 원칙 A: the registry holds the producing modules' actual constants, not re-typed literals.
    from v3_discord.scanner.signal_enrichment.flow import TAG_FOREIGN_BROKER_NET_BUY
    from v3_discord.scanner.signal_enrichment.fundamentals import TAG_FUND_QUALITY_STRONG
    from v3_discord.scanner.signal_enrichment.momentum import TAG_RS_LEADER

    assert TAG_RS_LEADER in reg.PER_STOCK_TAGS and reg.TAG_FAMILY[TAG_RS_LEADER] == "momentum"
    assert TAG_FOREIGN_BROKER_NET_BUY in reg.PER_STOCK_TAGS
    assert reg.TAG_FAMILY[TAG_FOREIGN_BROKER_NET_BUY] == "flow"
    assert TAG_FUND_QUALITY_STRONG in reg.PER_STOCK_TAGS


def test_day_level_signals_excluded_invariant():
    # market breadth / regime are DAY_LEVEL / FILE_LEVEL — must NOT be in the per-stock measurement family
    # (their value is identical on every candidate that day → no within-day contrast). breadth.py keeps
    # them out of engine_votes deliberately; this guards against a future regression re-adding them here.
    for forbidden in (
        "MARKET_BREADTH", "BREADTH_HEALTH", "MARKET_REGIME", "REGIME_RISK_ON", "REGIME_RISK_OFF",
    ):
        assert forbidden not in reg.PER_STOCK_TAGS


def test_expected_family_counts():
    # locks the current curated family sizes (signal_enrichment): momentum 8, flow 8, fundamental 7,
    # news 1, intraday_micro 7 = 31. A change here is intentional curation, not silent drift.
    assert len(reg.MOMENTUM_TAGS) == 8
    assert len(reg.FLOW_TAGS) == 8
    assert len(reg.FUNDAMENTAL_TAGS) == 7
    assert len(reg.NEWS_TAGS) == 1
    assert len(reg.INTRADAY_MICRO_TAGS) == 7
    assert len(reg.PER_STOCK_TAGS) == 31
