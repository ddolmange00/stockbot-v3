"""Tests for ScannerProviderBundle (U1) — the splat is safe and complete by construction."""
from __future__ import annotations

from stockbot.app.scan.provider_bundle import ScannerProviderBundle


def test_as_run_scan_kwargs_maps_each_field_to_its_provider_kwarg() -> None:
    """Distinct sentinels round-trip to the exact ``<field>_provider`` kwarg names."""
    bundle = ScannerProviderBundle(
        supply="SUP", short="SHO", daily_history="DH", status="ST", news="NW",
        intraday="IN", order_book="OB", sector_rs="SR", rs_rating="RR",
        fundamentals="FU", disclosure="DI", credit="CR", broker="BR",
        foreign_member="FM",
        residual_momentum="RM", dynamic_momentum="DM", market_breadth="MB",
        board_context="BC",
    )
    assert bundle.as_run_scan_kwargs() == {
        "supply_provider": "SUP",
        "short_provider": "SHO",
        "daily_history_provider": "DH",
        "status_provider": "ST",
        "news_provider": "NW",
        "intraday_provider": "IN",
        "order_book_provider": "OB",
        "sector_rs_provider": "SR",
        "rs_rating_provider": "RR",
        "fundamentals_provider": "FU",
        "disclosure_provider": "DI",
        "credit_provider": "CR",
        "broker_provider": "BR",
        "foreign_member_provider": "FM",
        "residual_momentum_provider": "RM",
        "dynamic_momentum_provider": "DM",
        "market_breadth_provider": "MB",
        "board_context_provider": "BC",
    }


def test_unset_providers_resolve_to_none() -> None:
    """An empty bundle splats every provider as None — identical to today's defaulted kwargs (so a
    call site that didn't pass supply/short before still effectively passes None)."""
    kwargs = ScannerProviderBundle().as_run_scan_kwargs()
    assert len(kwargs) == 18
    assert all(v is None for v in kwargs.values())


