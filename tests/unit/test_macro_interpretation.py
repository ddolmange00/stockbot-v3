from __future__ import annotations

from trade.observe.providers.macro_interpretation import interpret_macro_release


def test_cpi_cooler_than_consensus_requires_cross_asset_confirmation() -> None:
    out = interpret_macro_release(
        {
            "event_id": "US:BLS:CORE_CPI_MOM:2026-07",
            "kind": "CORE_CPI_MOM",
            "actual": 0.2,
            "survey_consensus": 0.3,
            "previous_initial": 0.3,
            "previous_revised": 0.3,
            "unit": "% MoM",
        },
        {"US2Y": -7.0, "DXY": -0.35, "NQ": 0.8, "BTC": 1.1},
    )

    assert out["surprise"] == -0.1
    assert out["confirmation"] == "CONFIRMED_RISK_ON"
    assert "근원" in out["summary"]
    assert out["policy_version"] == "macro-interpretation.v1"


def test_missing_consensus_yields_no_surprise_claim() -> None:
    out = interpret_macro_release({"event_id": "e1", "kind": "CPI", "actual": 2.7}, {})

    assert out["surprise"] is None
    assert out["confirmation"] == "UNOBSERVED"
    assert "예상" not in out["summary"]


def test_conflicting_reaction_is_not_called_confirmed() -> None:
    out = interpret_macro_release(
        {"event_id": "e1", "kind": "CORE_CPI_MOM", "actual": 0.2,
         "survey_consensus": 0.3},
        {"US2Y": 6.0, "DXY": -0.4, "NQ": 0.8},
    )

    assert out["confirmation"] == "MIXED_REACTION"
    assert out["counter_case"]
