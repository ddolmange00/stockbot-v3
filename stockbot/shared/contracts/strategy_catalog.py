"""Strategy catalog — the ONE place a strategy identity is declared (배선 ① 화이트리스트 파생 붕괴).

WHY THIS EXISTS
Before this, the playbook vocabulary lived in parallel hand-maintained whitelists that had to be
edited in lockstep whenever a strategy was added or its producer changed:
  • candidate_schema.PLAYBOOK_ORDER / PLAYBOOKS (deterministic sort contract + vocabulary)
  • candidate_ranker._RANKER_GRANTED_PLAYBOOKS (which playbooks the cross-vote ranker may grant)
A missed edit in any one silently diverges the vocabulary. This module makes the playbook vocabulary
and its producer partition a single DECLARATIVE source: one row per strategy identity, in canonical
PLAYBOOK_ORDER order, each row listing its playbook(s) and WHO produces the entry authority
("engine" = a chart-detector engine stamps it, "ranker" = the post-merge cross-vote gate grants it).
The whitelists above are DERIVED from this catalog (byte-identical to the prior literals).

LAYER
This is a contracts-layer, DATA-ONLY module — it holds NO policy (manage/stop/sizing all live in
stockbot.strategies.strategy_spec). It lives in the base layer (stockbot.shared.contracts), which must not
import stockbot.strategies, so the catalog carries only identity + vocabulary, and strategy_spec draws its
identity vocabulary from here (no duplication). strategy_spec adds the POLICY fields per row.

WHAT IS *NOT* DERIVED HERE (honest scope, 원칙 A/E)
  • engine_registry per-engine ``emits_playbooks``: genuinely per-DETECTOR metadata — 16 distinct
    chart engines all stamp SWING_BREAKOUT. The catalog cannot enumerate engines (one strategy ↔ many
    engines). What IS derived is the cross-check: the engine-emitted playbook VOCABULARY (union) must
    equal the catalog's engine-producer playbooks (= all playbooks minus ranker-granted). The exact
    per-engine wiring stays declared in engine_registry (its own drift guards pin it).
  • strategy_spec._STOP_SOURCES: a VALIDATION whitelist (allowed field names), not a usage set —
    deriving it from usage would be a tautology that kills its fail-loud guard. It stays vocabulary.
  • test_entry_authority_firewall pins: an intentional SAFETY BRAKE (entry-authority grant = a
    deliberate same-commit edit). They stay explicit LITERALS and only ASSERT agreement with the
    catalog — deriving them would make the brake a tautology (grant would always "match").
"""
from __future__ import annotations

from dataclasses import dataclass

__all__ = [
    "STRATEGY_CATALOG",
    "StrategyCatalogRow",
    "derive_engine_producer_playbooks",
    "derive_grant_trigger_map",
    "derive_playbook_order",
    "derive_playbooks",
    "derive_ranker_granted_playbooks",
    "derive_reconstructable_playbooks",
    "derive_unreconstructable_playbooks",
]

# Who grants a playbook's entry authority. "engine" = a chart-detector EngineSpec stamps it on
# detection (allowed_playbooks). "ranker" = the post-merge cross-vote composite gate grants it
# (a per-candidate engine vote cannot see the news/catalyst votes; only the ranker can — S08).
_PRODUCERS = frozenset({"engine", "ranker"})


@dataclass(frozen=True)
class StrategyCatalogRow:
    """One strategy identity: the playbook(s) it owns and who produces the entry authority.

    ``playbooks`` MUST be in canonical order (they flatten into PLAYBOOK_ORDER). Each playbook is
    owned by exactly one strategy (uniqueness enforced by the import guard below and mirrored by
    strategy_spec._BY_PLAYBOOK).

    ``grant_trigger_tags`` (배선 ②-s2, 2026-07-08 — additive, default ``()``): the set of scanner
    vote-tags whose presence in a candidate's ``engine_votes`` implies this strategy's playbook was
    granted. This is the DECLARATIVE evidence a trader-side reconstruction consumes to re-derive the
    grant WITHOUT re-running any bar-level gate: an ``engine`` producer encodes its full detection
    gate INTO a single presence-tag (the scanner already applied every threshold), so tag-membership
    is a faithful, deterministic proxy for the grant (no threshold re-application = no 이원화). The
    strings are the carried contract (``engine_votes`` is a tuple of plain strings, schema-side) — a
    cross-check test pins the named-constant subset (intraday tags) against the emit code so drift
    fails loud. Each row's tags are sourced 1:1 from the emit site (see per-row cross-ref comment).
    ``()`` (the default) marks a strategy whose grant does NOT reduce to a single carried tag —
    ``ranker`` composite grants (EVENT_CONTINUATION) need a multi-tag + policy-threshold gate, so
    reconstructing them would re-implement the ranker's cross-vote gate (이원화). Those are honestly
    classified UNRECONSTRUCTABLE and excluded from the divergence measurement (원칙 A/E).
    """

    strategy_id: str
    playbooks: tuple[str, ...]
    producer: str  # ∈ _PRODUCERS
    grant_trigger_tags: tuple[str, ...] = ()

    def __post_init__(self) -> None:
        if not self.strategy_id.strip():
            raise ValueError("StrategyCatalogRow.strategy_id must be non-empty")
        if not self.playbooks:
            raise ValueError(f"StrategyCatalogRow {self.strategy_id}: playbooks must be non-empty")
        if self.producer not in _PRODUCERS:
            raise ValueError(
                f"StrategyCatalogRow {self.strategy_id}: producer {self.producer!r} "
                f"not in {sorted(_PRODUCERS)}"
            )
        # A single strategy owns exactly one playbook today (every row below), so a per-row trigger
        # set maps to a single playbook. A multi-playbook row with a shared trigger set would be
        # ambiguous — guard it now (미래 결합 방지, 원칙 J).
        if self.grant_trigger_tags and len(self.playbooks) != 1:
            raise ValueError(
                f"StrategyCatalogRow {self.strategy_id}: grant_trigger_tags requires exactly one "
                f"playbook (got {self.playbooks})"
            )


# Declared in canonical PLAYBOOK_ORDER order (intraday-first → swing → event/gap → continuation last)
# so flattening ``playbooks`` reproduces the legacy PLAYBOOK_ORDER tuple byte-identically. Adding a
# strategy = adding ONE row here (+ its policy row in strategy_spec + the firewall pin if it grants a
# new entry authority) — the vocabulary whitelists then re-derive automatically.
# ── grant_trigger_tags (배선 ②-s2) — 각 tag 는 emit 코드에서 1:1 확정(원칙 A) ────────────────────
# S01 INTRADAY_ORB      = intraday.intraday_vote emit TAG_INTRADAY_ORB_RANGE with playbook (line
#                         ~205: qualified → playbooks.append("INTRADAY_ORB") + votes.append(RANGE)).
# S02 INTRADAY_VWAP_RECLAIM = intraday.intraday_vote emit TAG_INTRADAY_VWAP_RECLAIM with playbook
#                         (vwap.reclaimed → append tag + playbook, line ~218).
# S03d INTRADAY_PULLBACK_RETEST = intraday.intraday_vote emit TAG_INTRADAY_PULLBACK_RETEST with
#                         playbook (near-vwap pullback branch, line ~245).
# S05 INTRADAY_MOMENTUM_CHASE = intraday.intraday_vote emit TAG_INTRADAY_MOMENTUM_CHASE with playbook
#                         (near_high branch, line ~239).
# S04 SWING_BREAKOUT    = the union of every SWING_BREAKOUT-emitting engine's detection tag. Chart
#                         patterns via _breakout_vote emit {tag}_DETECTED OR {tag}_NEAR_BREAKOUT
#                         (both grant, _helpers.py:68-88). vcp/cup_handle emit *_DETECTED on any
#                         detection (chart_patterns.py:46,80). sym_triangle grants ONLY on up-break —
#                         its faithful trigger is SYM_TRIANGLE_BREAKOUT_UP, NOT SYM_TRIANGLE_DETECTED
#                         (that tag also fires on down/neutral where NO playbook is granted,
#                         chart_patterns.py:271-296). momentum/bb/ttm emit *_DETECTED
#                         (breakout_volume.py:136,194,223).
# S03s SWING_PULLBACK_BUY = oversold/volume_dryup/pullback_52w *_DETECTED (breakout_volume.py:46,286,327)
#                         + momentum_pullback T1/T2 (MPL_T1/T2_DETECTED, momentum_pullback.py:40-41 —
#                         급등일-되돌림 얕은 눌림 T1 8~15%·T2 15~30%; 표준 grant 경로, prior-first). T3
#                         (33~55% 통발)은 falling-knife 방어로 grant 제외 — CRR 반전확인 게이트(랭커
#                         cross-vote _tag_value_pullback_buy → VALUE_PULLBACK_BUY) 경유(SL5 후속·D3-7).
# S06 SWING_TREND_FOLLOW  = volume_money_surge VOLUME_MONEY_SURGE_DETECTED (breakout_volume.py:254).
# S07 EVENT_GAP_FILL      = gapdown_reclaim GAPDOWN_RECLAIM_DETECTED (breakout_volume.py:80).
# S08 EVENT_CONTINUATION  = () = UNRECONSTRUCTABLE — ranker cross-vote composite (multi-tag ∧ policy
#                         threshold), not a single carried tag (see docstring).
_SWING_BREAKOUT_TAGS: tuple[str, ...] = (
    # _breakout_vote chart patterns: DETECTED or NEAR_BREAKOUT (both grant the playbook)
    "RECTANGLE_DETECTED", "RECTANGLE_NEAR_BREAKOUT",
    "ASC_TRIANGLE_DETECTED", "ASC_TRIANGLE_NEAR_BREAKOUT",
    "BULL_FLAG_DETECTED", "BULL_FLAG_NEAR_BREAKOUT",
    "FALLING_WEDGE_DETECTED", "FALLING_WEDGE_NEAR_BREAKOUT",
    "DOUBLE_BOTTOM_DETECTED", "DOUBLE_BOTTOM_NEAR_BREAKOUT",
    "BULL_PENNANT_DETECTED", "BULL_PENNANT_NEAR_BREAKOUT",
    "INVERSE_HS_DETECTED", "INVERSE_HS_NEAR_BREAKOUT",
    "TRIPLE_BOTTOM_DETECTED", "TRIPLE_BOTTOM_NEAR_BREAKOUT",
    "ROUNDING_BOTTOM_DETECTED", "ROUNDING_BOTTOM_NEAR_BREAKOUT",
    "ISLAND_BOTTOM_DETECTED", "ISLAND_BOTTOM_NEAR_BREAKOUT",
    # vcp/cup_handle grant on any detection (DETECTED); NEAR_PIVOT is additive, not the grant gate
    "VCP_DETECTED",
    "CUP_HANDLE_DETECTED",
    # sym_triangle grants ONLY on up-break (SYM_TRIANGLE_DETECTED fires on all directions)
    "SYM_TRIANGLE_BREAKOUT_UP",
    # non-pattern breakout engines
    "MOMENTUM_52W_BREAKOUT_DETECTED",
    "BB_SQUEEZE_BREAKOUT_DETECTED",
    "TTM_SQUEEZE_FIRE_DETECTED",
)
STRATEGY_CATALOG: tuple[StrategyCatalogRow, ...] = (
    StrategyCatalogRow("S01_orb", ("INTRADAY_ORB",), "engine",
                       grant_trigger_tags=("INTRADAY_ORB_RANGE",)),
    StrategyCatalogRow("S02_vwap_reclaim", ("INTRADAY_VWAP_RECLAIM",), "engine",
                       grant_trigger_tags=("INTRADAY_VWAP_RECLAIM",)),
    StrategyCatalogRow("S03d_pullback_day", ("INTRADAY_PULLBACK_RETEST",), "engine",
                       grant_trigger_tags=("INTRADAY_PULLBACK_RETEST",)),
    StrategyCatalogRow("S05_momentum_chase", ("INTRADAY_MOMENTUM_CHASE",), "engine",
                       grant_trigger_tags=("INTRADAY_MOMENTUM_CHASE",)),
    StrategyCatalogRow("S04_swing_breakout", ("SWING_BREAKOUT",), "engine",
                       grant_trigger_tags=_SWING_BREAKOUT_TAGS),
    StrategyCatalogRow("S03s_pullback_swing", ("SWING_PULLBACK_BUY",), "engine",
                       grant_trigger_tags=(
                           "OVERSOLD_REVERSAL_DETECTED",
                           "VOLUME_DRYUP_PULLBACK_DETECTED",
                           "PULLBACK_52W_DETECTED",
                           # momentum_pullback T1/T2 급등일-되돌림 눌림(SL5 후속·표준 grant 경로). T3 은
                           # grant 제외(falling-knife 방어·CRR 게이트 경유). 드리프트 가드 = test_strategy_
                           # catalog.test_swing_pullback_trigger_tags_include_mpl_constants(emit 상수 대조).
                           "MPL_T1_DETECTED",
                           "MPL_T2_DETECTED",
                       )),
    # S09 CRR(Climax-Reversal-Reclaim) 하락추세 저점매수 — VALUE_PULLBACK_BUY 는 랭커 cross-vote
    # 복합 게이트(candidate_ranker._tag_value_pullback_buy)가 부여한다: CRR 형상(crr_engine 태그)은
    # 후보별 vote 라 fundamentals/disclosure(질 필터 ⑤)를 못 본다 → S08 동형으로 producer="ranker".
    # grant_trigger_tags=() → UNRECONSTRUCTABLE(복합 게이트·see docstring). SWING_PULLBACK_BUY 재사용
    # 금지(reversion.py:22 — thesis 역전) → 신규 playbook.
    StrategyCatalogRow("S09_crr_dip_buy", ("VALUE_PULLBACK_BUY",), "ranker"),
    StrategyCatalogRow("S06_trend_follow", ("SWING_TREND_FOLLOW",), "engine",
                       grant_trigger_tags=("VOLUME_MONEY_SURGE_DETECTED",)),
    # S10 Wyckoff Spring(배치2 2026-07-12) — 레인지 지지 고거래량 거짓 이탈 + 신속 리클레임(shakeout
    # 트랩·accumulation Phase C). SWING_PULLBACK_BUY 재사용 금지(우상향 눌림 thesis 와 역전 — S09 와
    # 동일 사유·reversion.py:22)·S09 재사용 불가(ranker 복합 producer 파티션 상이) → 신규 engine-
    # producer playbook. grant trigger = wyckoff_spring_engine DETECTED 태그(표준 재구성 경로).
    # 선언 위치 = 스윙 그룹 말미(S06 뒤·event 앞 — PLAYBOOK_ORDER 정렬 계약의 intraday→swing→event 유지).
    StrategyCatalogRow("S10_wyckoff_spring", ("WYCKOFF_SPRING",), "engine",
                       grant_trigger_tags=("WYCKOFF_SPRING_DETECTED",)),
    StrategyCatalogRow("S07_gap_fill", ("EVENT_GAP_FILL",), "engine",
                       grant_trigger_tags=("GAPDOWN_RECLAIM_DETECTED",)),
    # EVENT_CONTINUATION is granted by the ranker cross-vote gate, not a single engine (S08).
    # grant_trigger_tags=() → UNRECONSTRUCTABLE (composite gate, see docstring).
    StrategyCatalogRow("S08_event_continuation", ("EVENT_CONTINUATION",), "ranker"),
)

# Import-time uniqueness guard (playbook → exactly one strategy). A duplicate playbook across rows
# would make the derived PLAYBOOK_ORDER ambiguous and desync the strategy_spec._BY_PLAYBOOK map.
_seen_playbook: dict[str, str] = {}
for _row in STRATEGY_CATALOG:
    for _pb in _row.playbooks:
        if _pb in _seen_playbook:
            raise ValueError(
                f"playbook {_pb!r} declared in two catalog rows "
                f"({_seen_playbook[_pb]}, {_row.strategy_id})"
            )
        _seen_playbook[_pb] = _row.strategy_id

# Import-time uniqueness guard (grant trigger tag → exactly one playbook). A tag mapping to two
# playbooks would make the trader-side reconstruction ambiguous (which playbook does the tag grant?).
_seen_trigger: dict[str, str] = {}
for _row in STRATEGY_CATALOG:
    for _tag in _row.grant_trigger_tags:
        if _tag in _seen_trigger:
            raise ValueError(
                f"grant_trigger_tag {_tag!r} declared in two catalog rows "
                f"({_seen_trigger[_tag]}, {_row.strategy_id})"
            )
        _seen_trigger[_tag] = _row.strategy_id


def derive_playbook_order() -> tuple[str, ...]:
    """Canonical PLAYBOOK_ORDER = catalog rows' playbooks flattened in declaration order.

    This is the single deterministic-sort contract source (ranker sorts allowed_playbooks by it).
    """
    return tuple(pb for row in STRATEGY_CATALOG for pb in row.playbooks)


def derive_playbooks() -> frozenset[str]:
    """The playbook vocabulary (schema whitelist) = frozenset of the canonical order."""
    return frozenset(derive_playbook_order())


def derive_ranker_granted_playbooks() -> frozenset[str]:
    """Playbooks whose entry authority is granted by the ranker cross-vote gate (producer=="ranker")."""
    return frozenset(
        pb for row in STRATEGY_CATALOG if row.producer == "ranker" for pb in row.playbooks
    )


def derive_engine_producer_playbooks() -> frozenset[str]:
    """Playbooks stamped by chart-detector engines (producer=="engine").

    The union of engine_registry ``emits_playbooks`` MUST equal this (a cross-check pinned by
    test_entry_authority_firewall) — engines declare per-detector wiring independently, so this is a
    real agreement check, not a tautology.
    """
    return frozenset(
        pb for row in STRATEGY_CATALOG if row.producer == "engine" for pb in row.playbooks
    )


def derive_grant_trigger_map() -> dict[str, tuple[str, ...]]:
    """playbook → its grant-trigger tag tuple, for every RECONSTRUCTABLE strategy (배선 ②-s2).

    Only rows with a non-empty ``grant_trigger_tags`` are included (the ranker-composite
    EVENT_CONTINUATION has ``()`` and is excluded — see ``derive_unreconstructable_playbooks``). A
    trader-side reconstruction grants the playbook iff ANY of its trigger tags is present in the
    candidate's ``engine_votes``. Keys are in canonical PLAYBOOK_ORDER (declaration order).
    """
    return {
        row.playbooks[0]: row.grant_trigger_tags
        for row in STRATEGY_CATALOG
        if row.grant_trigger_tags
    }


def derive_reconstructable_playbooks() -> frozenset[str]:
    """Playbooks whose grant reduces to a single carried tag set (trader-side reconstructable)."""
    return frozenset(
        row.playbooks[0] for row in STRATEGY_CATALOG if row.grant_trigger_tags
    )


def derive_unreconstructable_playbooks() -> frozenset[str]:
    """Playbooks whose grant does NOT reduce to a carried tag set (UNRECONSTRUCTABLE, 원칙 A/E).

    These are the ranker-composite grants (EVENT_CONTINUATION): re-deriving them trader-side would
    re-implement the ranker's cross-vote + policy-threshold gate (이원화). They are honestly excluded
    from the divergence measurement rather than reconstructed with a fabricated approximation.
    """
    return derive_playbooks() - derive_reconstructable_playbooks()
