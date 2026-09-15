"""Proof: trader-side grant reconstruction re-derives playbook grants from carried evidence and
dual-runs against the file grant (배선 ②-s2, measurement-only, 거동 불변).

The reconstruction consumes ONLY carried strings (``engine_votes``) — it re-applies no bar-level
gate (tag consumption). These tests pin:
  • per-playbook accuracy: an emit-condition-satisfying vote-tag → the playbook is reconstructed;
    absence → not reconstructed
  • determinism: shuffling engine_votes yields the same reconstruction
  • divergence measurement: a synthetic candidate whose file grant differs from the tags is diverged;
    an agreeing candidate is silent
  • UNRECONSTRUCTABLE honesty: EVENT_CONTINUATION (ranker composite) is never reconstructed and never
    counted as a divergence — it is surfaced on its own axis
The catalog↔emit-code cross-check (named-constant tags) lives in test_strategy_catalog.py.
"""
from __future__ import annotations

from stockbot.shared.contracts.candidate_schema import (
    CandidateItem,
    EngineFamilyScores,
    KeyLevels,
)
from stockbot.shared.contracts.grant_reconstruction import (
    compare_grants,
    reconstruct_grants,
)
from stockbot.shared.contracts.strategy_catalog import (
    derive_grant_trigger_map,
    derive_reconstructable_playbooks,
    derive_unreconstructable_playbooks,
)


def _item(
    *,
    engine_votes: tuple[str, ...] = (),
    allowed_playbooks: tuple[str, ...] = (),
    symbol: str = "000001",
) -> CandidateItem:
    """A minimal valid CandidateItem carrying the fields the reconstruction reads."""
    return CandidateItem(
        symbol=symbol,
        rank=1,
        context_score=50.0,
        intraday_potential_score=50.0,
        swing_context_score=50.0,
        candidate_types=("SWING_BREAKOUT",),
        engine_family_scores=EngineFamilyScores(),
        allowed_playbooks=allowed_playbooks,
        key_levels=KeyLevels(),
        activation_required=(),
        risk_flags=(),
        engine_votes=engine_votes,
    )


# --------------------------------------------------------------------------- #
# Per-playbook accuracy: each reconstructable playbook is granted by ANY of its trigger tags
# --------------------------------------------------------------------------- #
def test_every_reconstructable_playbook_grants_on_each_of_its_trigger_tags() -> None:
    """For every RECONSTRUCTABLE playbook, a candidate carrying ANY single one of its trigger tags
    (and nothing else) reconstructs exactly that playbook."""
    for playbook, tags in derive_grant_trigger_map().items():
        for tag in tags:
            recon = reconstruct_grants(_item(engine_votes=(tag,)))
            assert recon.grants == (playbook,), (
                f"tag {tag!r} should reconstruct {playbook!r}, got {recon.grants}"
            )
            assert recon.unreconstructable == ()


def test_no_trigger_tags_reconstructs_nothing() -> None:
    """A candidate with no grant-trigger tags reconstructs an empty grant set (미충족 → 미부여)."""
    recon = reconstruct_grants(_item(engine_votes=("SOME_MEASUREMENT_TAG", "VCP_STATE_BASE")))
    assert recon.grants == ()
    assert recon.unreconstructable == ()


def test_sym_triangle_detected_alone_does_not_grant_breakout() -> None:
    """SYM_TRIANGLE_DETECTED fires on ALL directions but the playbook grants only on up-break —
    so the DETECTED tag alone must NOT reconstruct SWING_BREAKOUT (faithful to emit code)."""
    recon = reconstruct_grants(_item(engine_votes=("SYM_TRIANGLE_DETECTED",)))
    assert "SWING_BREAKOUT" not in recon.grants
    # the up-break tag DOES grant it
    recon_up = reconstruct_grants(_item(engine_votes=("SYM_TRIANGLE_BREAKOUT_UP",)))
    assert recon_up.grants == ("SWING_BREAKOUT",)


def test_near_breakout_tag_grants_swing_breakout() -> None:
    """_breakout_vote chart patterns grant the playbook on NEAR_BREAKOUT (forming) too, not only
    DETECTED — the reconstruction must honor both (RECTANGLE_NEAR_BREAKOUT grants SWING_BREAKOUT)."""
    recon = reconstruct_grants(_item(engine_votes=("RECTANGLE_NEAR_BREAKOUT",)))
    assert recon.grants == ("SWING_BREAKOUT",)


# --------------------------------------------------------------------------- #
# Determinism: vote order does not change the reconstruction
# --------------------------------------------------------------------------- #
def test_reconstruction_is_order_independent() -> None:
    """Reversing engine_votes yields identical grants (PLAYBOOK_ORDER sort, set membership)."""
    # STR-3: ``INTRADAY_ORB_RANGE`` 는 더 이상 어떤 playbook 도 부여하지 않는 관측 태그다.
    votes = ("MOMENTUM_52W_BREAKOUT_DETECTED", "OVERSOLD_REVERSAL_DETECTED", "INTRADAY_ORB_RANGE")
    fwd = reconstruct_grants(_item(engine_votes=votes))
    rev = reconstruct_grants(_item(engine_votes=tuple(reversed(votes))))
    assert fwd.grants == rev.grants
    # sorted by PLAYBOOK_ORDER: SWING_BREAKOUT < SWING_PULLBACK_BUY
    assert fwd.grants == ("SWING_BREAKOUT", "SWING_PULLBACK_BUY")


def test_duplicate_tags_do_not_duplicate_grants() -> None:
    """A tag appearing twice grants the playbook once (set membership, deterministic)."""
    recon = reconstruct_grants(
        _item(engine_votes=("VCP_DETECTED", "VCP_DETECTED", "CUP_HANDLE_DETECTED"))
    )
    assert recon.grants == ("SWING_BREAKOUT",)


# --------------------------------------------------------------------------- #
# Divergence measurement: agreeing → silent, differing → recorded (honest symmetric difference)
# --------------------------------------------------------------------------- #
def test_agreement_when_file_grant_matches_reconstruction() -> None:
    """File grant == tags → agree, no divergence recorded."""
    cmp = compare_grants(
        _item(
            engine_votes=("MOMENTUM_52W_BREAKOUT_DETECTED",),
            allowed_playbooks=("SWING_BREAKOUT",),
        )
    )
    assert cmp.agree
    assert cmp.missing_in_reconstruction == ()
    assert cmp.extra_in_reconstruction == ()


def test_divergence_file_grants_but_reconstruction_does_not() -> None:
    """File carries SWING_BREAKOUT but no trigger tag present → missing_in_reconstruction."""
    cmp = compare_grants(
        _item(engine_votes=("SOME_OTHER_TAG",), allowed_playbooks=("SWING_BREAKOUT",))
    )
    assert not cmp.agree
    assert cmp.missing_in_reconstruction == ("SWING_BREAKOUT",)
    assert cmp.extra_in_reconstruction == ()


def test_divergence_reconstruction_grants_but_file_does_not() -> None:
    """Tag present but file grant empty → extra_in_reconstruction."""
    cmp = compare_grants(
        _item(engine_votes=("MOMENTUM_52W_BREAKOUT_DETECTED",), allowed_playbooks=())
    )
    assert not cmp.agree
    assert cmp.missing_in_reconstruction == ()
    assert cmp.extra_in_reconstruction == ("SWING_BREAKOUT",)


# --------------------------------------------------------------------------- #
# UNRECONSTRUCTABLE honesty: EVENT_CONTINUATION never reconstructed, never a divergence
# --------------------------------------------------------------------------- #
def test_event_continuation_is_unreconstructable() -> None:
    """The ranker-composite playbooks (EVENT_CONTINUATION S08 · VALUE_PULLBACK_BUY S09 CRR) are the
    unreconstructable set and are never reconstructed from a single carried tag."""
    assert derive_unreconstructable_playbooks() == frozenset(
        {"EVENT_CONTINUATION", "VALUE_PULLBACK_BUY"}
    )
    # even carrying the gap tag, it is NOT reconstructed (composite gate, not a single tag)
    recon = reconstruct_grants(_item(engine_votes=("GAP_UP_CONTINUATION_DETECTED",)))
    assert "EVENT_CONTINUATION" not in recon.grants


def test_file_event_continuation_is_surfaced_not_diverged() -> None:
    """A file grant carrying EVENT_CONTINUATION is reported on the unreconstructable axis and is NOT
    counted as a divergence (the reconstruction structurally cannot judge it)."""
    cmp = compare_grants(
        _item(
            engine_votes=("GAP_UP_CONTINUATION_DETECTED", "NEWS_VELOCITY_SURGE"),
            allowed_playbooks=("EVENT_CONTINUATION",),
        )
    )
    assert cmp.agree  # no reconstructable playbook diverged
    assert cmp.missing_in_reconstruction == ()
    assert cmp.extra_in_reconstruction == ()
    assert cmp.unreconstructable == ("EVENT_CONTINUATION",)


def test_reconstructable_diverges_while_unreconstructable_excluded() -> None:
    """Mixed file grant: a reconstructable playbook diverges AND an unreconstructable one is carried —
    the divergence is only the reconstructable one; the composite is surfaced separately."""
    cmp = compare_grants(
        _item(
            engine_votes=("MOMENTUM_52W_BREAKOUT_DETECTED",),
            allowed_playbooks=("SWING_BREAKOUT", "EVENT_CONTINUATION"),
        )
    )
    # SWING_BREAKOUT reconstructs from the tag AND is in the file → agree on it
    assert cmp.agree
    assert cmp.unreconstructable == ("EVENT_CONTINUATION",)


# --------------------------------------------------------------------------- #
# Producer↔reconstructability invariant (V-1 MINOR-3 vocabulary consistency)
# --------------------------------------------------------------------------- #
def test_reconstructable_partition_matches_engine_producer() -> None:
    """RECONSTRUCTABLE == engine-producer playbooks; UNRECONSTRUCTABLE == ranker-producer playbooks
    (single-tag encoding ↔ engine; composite ↔ ranker). Keeps the producer vocabulary consistent
    from the reconstruction perspective."""
    from stockbot.shared.contracts.strategy_catalog import (
        derive_engine_producer_playbooks,
        derive_ranker_granted_playbooks,
    )

    assert derive_reconstructable_playbooks() == derive_engine_producer_playbooks()
    assert derive_unreconstructable_playbooks() == derive_ranker_granted_playbooks()
