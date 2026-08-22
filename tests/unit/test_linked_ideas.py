from trade.observe.providers.linked_ideas import build_linked_ideas, pair_divergence


def test_disabled_relation_never_reaches_surface() -> None:
    registry = {"schema": "linked_asset_registry.v1", "relations": [{
        "relation_id": "005930-NVDA-SEMI_DEMAND",
        "kr_symbol": "005930",
        "linked_symbol": "NVDA",
        "relation_type": "INDUSTRY_DEMAND_PROXY",
        "evidence_url": None,
        "verified_at": None,
        "status": "DISABLED_NO_PRIMARY_EVIDENCE",
    }]}
    assert build_linked_ideas(registry, series={})["rows"] == []


def test_pair_divergence_uses_only_common_closed_sessions() -> None:
    row = pair_divergence(
        kr=[("20260819", 100), ("20260820", 102)],
        linked=[("20260820", 50), ("20260821", 80)],
    )
    assert row["common_sessions"] == 1
    assert row["zscore"] is None
