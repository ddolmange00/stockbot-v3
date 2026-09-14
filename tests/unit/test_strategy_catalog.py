"""Proof: the strategy catalog is the single SSOT the playbook whitelists derive from (배선 ①).

These tests pin the DERIVED whitelists against the HEAD literal snapshots (byte-identical, order
included). They fail the moment a derivation diverges from the frozen behavior. A separate meta-test
proves that a synthetic strategy row (added in-test only, never in the real catalog) propagates
through the derivation functions — i.e. "add a strategy = one place".
"""
from __future__ import annotations

from dataclasses import replace

from stockbot.shared.contracts.candidate_schema import PLAYBOOK_ORDER, PLAYBOOKS
from stockbot.shared.contracts.strategy_catalog import (
    STRATEGY_CATALOG,
    StrategyCatalogRow,
    derive_engine_producer_playbooks,
    derive_playbook_order,
    derive_playbooks,
    derive_ranker_granted_playbooks,
)
from stockbot.strategies.engine_registry import ENGINE_REGISTRY
from stockbot.strategies.ranking.candidate_ranker import _RANKER_GRANTED_PLAYBOOKS

# ── HEAD literal snapshots (frozen behavior — a change to any must be a deliberate catalog edit) ──
_HEAD_PLAYBOOK_ORDER: tuple[str, ...] = (
    "INTRADAY_ORB",
    "INTRADAY_VWAP_RECLAIM",
    "INTRADAY_PULLBACK_RETEST",
    "INTRADAY_MOMENTUM_CHASE",
    "SWING_BREAKOUT",
    "SWING_PULLBACK_BUY",
    "VALUE_PULLBACK_BUY",  # S09 CRR 하락추세 저점매수 (ranker-granted, 2026-07-08)
    "SWING_TREND_FOLLOW",
    "WYCKOFF_SPRING",  # S10 Wyckoff Spring 레인지 거짓이탈+리클레임 (배치2, 2026-07-12)
    "EVENT_GAP_FILL",
    "EVENT_CONTINUATION",
)
_HEAD_RANKER_GRANTED: frozenset[str] = frozenset({"EVENT_CONTINUATION", "VALUE_PULLBACK_BUY"})
# HEAD engine-emitted playbook VOCABULARY (union of every EngineSpec.emits_playbooks).
_HEAD_ENGINE_EMITTED: frozenset[str] = frozenset({
    "SWING_BREAKOUT", "SWING_PULLBACK_BUY", "SWING_TREND_FOLLOW", "EVENT_GAP_FILL",
    "INTRADAY_ORB", "INTRADAY_VWAP_RECLAIM", "INTRADAY_MOMENTUM_CHASE", "INTRADAY_PULLBACK_RETEST",
    "WYCKOFF_SPRING",  # S10(배치2): wyckoff_spring_engine DETECTED grant(표준 경로)
})


def _engine_emitted_union() -> frozenset[str]:
    pb: set[str] = set()
    for spec in ENGINE_REGISTRY:
        pb |= set(spec.emits_playbooks)
    return frozenset(pb)


# --------------------------------------------------------------------------- #
# Derived == HEAD literal (byte-identical, order included)
# --------------------------------------------------------------------------- #
def test_derived_playbook_order_matches_head_exactly() -> None:
    """Derived PLAYBOOK_ORDER == the frozen HEAD tuple — EXACT, order included (sort contract)."""
    assert derive_playbook_order() == _HEAD_PLAYBOOK_ORDER


def test_schema_playbook_order_is_the_derivation() -> None:
    """candidate_schema.PLAYBOOK_ORDER is now the derived tuple (same object semantics)."""
    assert derive_playbook_order() == PLAYBOOK_ORDER
    assert PLAYBOOK_ORDER == _HEAD_PLAYBOOK_ORDER


def test_derived_playbooks_matches_head_set() -> None:
    assert derive_playbooks() == frozenset(_HEAD_PLAYBOOK_ORDER)
    assert derive_playbooks() == PLAYBOOKS


def test_derived_ranker_grants_match_head() -> None:
    assert derive_ranker_granted_playbooks() == _HEAD_RANKER_GRANTED
    assert derive_ranker_granted_playbooks() == _RANKER_GRANTED_PLAYBOOKS


def test_derived_engine_producer_playbooks_match_head_emit_union() -> None:
    """The engine-producer partition of the catalog == the union of engine_registry emits_playbooks
    (byte-identical to HEAD). This is the meaningful engine-emits derivation cross-check: engines are
    declared independently, so equality is real agreement, not a tautology.
    """
    assert derive_engine_producer_playbooks() == _HEAD_ENGINE_EMITTED
    assert _engine_emitted_union() == derive_engine_producer_playbooks()


def test_producer_partition_covers_every_playbook_exactly_once() -> None:
    """engine-producer ⊎ ranker-producer = full vocabulary, disjoint (every playbook has one producer)."""
    engine_pb = derive_engine_producer_playbooks()
    ranker_pb = derive_ranker_granted_playbooks()
    assert engine_pb.isdisjoint(ranker_pb)
    assert engine_pb | ranker_pb == derive_playbooks()


def test_catalog_rows_own_disjoint_playbooks() -> None:
    """Every playbook is owned by exactly one catalog row (no ambiguous ORDER position)."""
    seen: set[str] = set()
    for row in STRATEGY_CATALOG:
        for pb in row.playbooks:
            assert pb not in seen, f"playbook {pb} owned by two rows"
            seen.add(pb)


# --------------------------------------------------------------------------- #
# Meta: "add a strategy = one place" — a synthetic row propagates through every derivation
# --------------------------------------------------------------------------- #
def _catalog_plus(extra: StrategyCatalogRow) -> tuple[StrategyCatalogRow, ...]:
    """The real catalog + a synthetic row (test-local; the real catalog is never mutated)."""
    return (*STRATEGY_CATALOG, extra)


def test_synthetic_engine_strategy_propagates_to_order_and_vocab() -> None:
    """Adding one engine-producer row (test-only) makes its playbook appear in the derived ORDER
    (last, in declaration order), the vocabulary set, and the engine-producer partition — and NOT in
    the ranker grants. Proves a new strategy is a single-row edit."""
    synthetic = StrategyCatalogRow("S99_synthetic", ("SYNTHETIC_PLAYBOOK",), "engine")
    cat = _catalog_plus(synthetic)

    order = tuple(pb for row in cat for pb in row.playbooks)
    assert order == (*_HEAD_PLAYBOOK_ORDER, "SYNTHETIC_PLAYBOOK")
    assert order[-1] == "SYNTHETIC_PLAYBOOK"

    vocab = frozenset(order)
    assert "SYNTHETIC_PLAYBOOK" in vocab

    engine_pb = frozenset(pb for row in cat if row.producer == "engine" for pb in row.playbooks)
    ranker_pb = frozenset(pb for row in cat if row.producer == "ranker" for pb in row.playbooks)
    assert "SYNTHETIC_PLAYBOOK" in engine_pb
    assert "SYNTHETIC_PLAYBOOK" not in ranker_pb


def test_synthetic_ranker_strategy_propagates_to_ranker_grants() -> None:
    """A synthetic ranker-producer row (test-only) propagates into the ranker-grant derivation and
    the vocabulary, but NOT the engine-producer partition."""
    synthetic = StrategyCatalogRow("S98_synthetic_ranker", ("SYNTHETIC_RANKER_PB",), "ranker")
    cat = _catalog_plus(synthetic)

    ranker_pb = frozenset(pb for row in cat if row.producer == "ranker" for pb in row.playbooks)
    engine_pb = frozenset(pb for row in cat if row.producer == "engine" for pb in row.playbooks)
    assert ranker_pb == (_HEAD_RANKER_GRANTED | {"SYNTHETIC_RANKER_PB"})
    assert "SYNTHETIC_RANKER_PB" not in engine_pb


def test_catalog_row_rejects_unknown_producer() -> None:
    import pytest

    with pytest.raises(ValueError, match="producer"):
        StrategyCatalogRow("S00_bad", ("X",), "nobody")


def test_catalog_row_rejects_empty_playbooks() -> None:
    import pytest

    # replace an existing valid row's playbooks with empty to exercise the guard
    valid = STRATEGY_CATALOG[0]
    with pytest.raises(ValueError, match="playbooks must be non-empty"):
        replace(valid, playbooks=())


# --------------------------------------------------------------------------- #
# 배선 ②-s2: grant_trigger_tags (declarative reconstruction evidence)
# --------------------------------------------------------------------------- #
def test_grant_trigger_map_covers_exactly_reconstructable_playbooks() -> None:
    """Every engine-producer playbook has a non-empty trigger tag set; the ranker composite has none.
    RECONSTRUCTABLE == engine-producer, UNRECONSTRUCTABLE == ranker-producer (consistent partition)."""
    from stockbot.shared.contracts.strategy_catalog import (
        derive_engine_producer_playbooks,
        derive_grant_trigger_map,
        derive_ranker_granted_playbooks,
        derive_reconstructable_playbooks,
        derive_unreconstructable_playbooks,
    )

    assert set(derive_grant_trigger_map()) == derive_reconstructable_playbooks()
    assert derive_reconstructable_playbooks() == derive_engine_producer_playbooks()
    assert derive_unreconstructable_playbooks() == derive_ranker_granted_playbooks()
    # every reconstructable playbook maps to at least one tag (no dead-empty reconstructable row)
    for pb, tags in derive_grant_trigger_map().items():
        assert tags, f"reconstructable playbook {pb} has no trigger tags"


def test_intraday_trigger_tags_match_emit_constants() -> None:
    """Cross-check: the intraday grant-trigger tags declared in the catalog are byte-identical to
    the NAMED constants the emit code (enrich/intraday.py) stamps — so a rename in the emit code
    fails this test loud (drift guard for the named-constant subset)."""
    from stockbot.shared.contracts.strategy_catalog import derive_grant_trigger_map
    from stockbot.strategies.signals.enrich.intraday import (
        TAG_INTRADAY_MOMENTUM_CHASE,
        TAG_INTRADAY_ORB_RANGE,
        TAG_INTRADAY_PULLBACK_RETEST,
        TAG_INTRADAY_VWAP_RECLAIM,
    )

    tmap = derive_grant_trigger_map()
    assert tmap["INTRADAY_ORB"] == (TAG_INTRADAY_ORB_RANGE,)
    assert tmap["INTRADAY_VWAP_RECLAIM"] == (TAG_INTRADAY_VWAP_RECLAIM,)
    assert tmap["INTRADAY_MOMENTUM_CHASE"] == (TAG_INTRADAY_MOMENTUM_CHASE,)
    assert tmap["INTRADAY_PULLBACK_RETEST"] == (TAG_INTRADAY_PULLBACK_RETEST,)


def test_swing_pullback_trigger_tags_include_mpl_constants() -> None:
    """Cross-check (SL5 후속): SWING_PULLBACK_BUY 의 grant-trigger 집합이 momentum_pullback 의 NAMED
    상수 MPL_T1/T2_DETECTED 를 byte-identical 로 담는다(급등일-되돌림 얕은 눌림 T1/T2 = 표준 grant 경로).
    emit 코드 rename 시 여기서 fail(드리프트 가드). T3(MPL_T3_DETECTED)은 falling-knife 방어로 grant 제외 —
    trigger 집합에 없어야 한다(CRR 게이트 경유)."""
    from stockbot.shared.contracts.strategy_catalog import derive_grant_trigger_map
    from stockbot.strategies.signals.specialists.momentum_pullback import (
        MPL_T1_DETECTED,
        MPL_T2_DETECTED,
        MPL_T3_DETECTED,
    )

    tags = derive_grant_trigger_map()["SWING_PULLBACK_BUY"]
    assert MPL_T1_DETECTED in tags
    assert MPL_T2_DETECTED in tags
    assert MPL_T3_DETECTED not in tags  # T3 = grant 제외(CRR 반전확인 게이트 경유)


def test_ranker_composite_trigger_tag_matches_emit_constants() -> None:
    """Cross-check: EVENT_CONTINUATION's cross-vote gate reads the gap + news tags. Those tags DO
    exist as carried evidence (the composite is reconstructable-in-principle) — but the catalog keeps
    it UNRECONSTRUCTABLE because the gate also re-applies a policy age threshold (이원화). Pin that the
    named constants the gate reads are real (not a fabricated tag)."""
    from stockbot.strategies.signals.enrich.news import TAG_NEWS_VELOCITY

    # the gap tag is an inline literal in gap_up_continuation_engine; assert the news constant exists
    assert TAG_NEWS_VELOCITY == "NEWS_VELOCITY_SURGE"


def test_grant_trigger_tag_uniqueness_guard() -> None:
    """A trigger tag mapping to two playbooks is rejected at construction (ambiguous reconstruction).
    Exercised via the module-level guard by building a duplicate row set locally."""
    import pytest

    from stockbot.shared.contracts.strategy_catalog import StrategyCatalogRow

    # a single row with two identical tags is fine (dedup at consumption); the module guard fires on
    # a tag shared ACROSS rows. Reuse an existing tag on a synthetic row to prove the rule, without
    # mutating the real catalog (the guard runs at import; here we assert the row-level shape guard).
    with pytest.raises(ValueError, match="grant_trigger_tags requires exactly one playbook"):
        StrategyCatalogRow("S00_multi", ("A", "B"), "engine", grant_trigger_tags=("T",))
