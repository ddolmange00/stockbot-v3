"""Tests for ScannerProviderBundle (U1) — the splat is safe and complete by construction."""
from __future__ import annotations

import inspect

from engine.discovery.orchestration.provider_bundle import ScannerProviderBundle
from engine.discovery.orchestration.scan_orchestrator import run_scan
from v3_discord.scan_runner import run_scan_once


def test_as_run_scan_kwargs_maps_each_field_to_its_provider_kwarg() -> None:
    """Distinct sentinels round-trip to the exact ``<field>_provider`` kwarg names."""
    bundle = ScannerProviderBundle(
        supply="SUP", short="SHO", daily_history="DH", status="ST", news="NW",
        intraday="IN", order_book="OB", sector_rs="SR", rs_rating="RR",
        fundamentals="FU", disclosure="DI", credit="CR", broker="BR",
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
        "residual_momentum_provider": "RM",
        "dynamic_momentum_provider": "DM",
        "market_breadth_provider": "MB",
        "board_context_provider": "BC",
    }


def test_unset_providers_resolve_to_none() -> None:
    """An empty bundle splats every provider as None — identical to today's defaulted kwargs (so a
    call site that didn't pass supply/short before still effectively passes None)."""
    kwargs = ScannerProviderBundle().as_run_scan_kwargs()
    assert len(kwargs) == 17
    assert all(v is None for v in kwargs.values())


def test_bundle_kwargs_are_accepted_by_both_call_targets() -> None:
    """The splat must never raise TypeError: every kwarg the bundle emits is a real parameter of
    BOTH run_scan_once and run_scan. And the bundle covers run_scan_once's FULL provider surface
    (nothing dropped). run_scan additionally has foreign_member_provider — intentionally NOT in the
    bundle (never wired in the live path), so the bundle is a SUBSET of run_scan's providers.
    """
    emitted = set(ScannerProviderBundle().as_run_scan_kwargs())
    once_params = set(inspect.signature(run_scan_once).parameters)
    scan_params = set(inspect.signature(run_scan).parameters)

    # splat-safe: no unexpected keyword (would be a TypeError at the call site)
    assert emitted <= once_params, f"not accepted by run_scan_once: {emitted - once_params}"
    assert emitted <= scan_params, f"not accepted by run_scan: {emitted - scan_params}"

    # complete: the bundle == run_scan_once's entire *_provider surface (no provider left un-bundled)
    once_providers = {p for p in once_params if p.endswith("_provider")}
    assert emitted == once_providers, {
        "missing_from_bundle": once_providers - emitted,
        "extra_in_bundle": emitted - once_providers,
    }

    # run_scan has exactly one more provider — foreign_member — by design omitted from the bundle
    scan_providers = {p for p in scan_params if p.endswith("_provider")}
    assert scan_providers - once_providers == {"foreign_member_provider"}
