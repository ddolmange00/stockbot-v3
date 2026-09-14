"""Guard: entry-authority (playbook) surface pin (skeleton §5 / §9 S-E2b, Codex CX-5).

CX-5 finding: `family_scores={}` alone does NOT make a signal trade-inert. A candidate's
ENTRY AUTHORITY flows through OTHER fields the trader consumes — chiefly `allowed_playbooks`
(a watcher acts on the playbook → an entry), and downstream `activation_required` / `risk_flags`.
An engine that stamps a playbook thereby gains entry authority — that grant must never be silent.

The firewall is THREE layers, two of which already exist:
  1. candidate_schema vocabulary whitelist (EXISTS): `PLAYBOOKS`/`ACTIVATION_CONDITIONS`/`RISK_FLAGS`
     frozensets reject any UNKNOWN authority token at parse time — a new signal can't invent one.
  2. engine emits_playbooks ⟺ ENTRY_SETUP (EXISTS: test_engine_registry) — only ENTRY_SETUP role
     stamps a playbook; CONTEXT/COHORT/INFRA cannot.
  3. THIS FILE — pins the DECLARED authority surface so a new signal can't silently acquire
     entry authority by emitting an EXISTING playbook: the playbook vocabulary AND the exact SET of
     authority-emitting engines are pinned (a swap/add/remove fails here), and every emitted playbook
     must be executable by the trader (⊆ watcher spec) and schema-valid (⊆ schema PLAYBOOKS). Adding
     an authority engine or a new entry behavior then fails here = a deliberate change that must
     edit this file in the same commit. The point is not to BLOCK new engines/strategies
     (prior-first welcomes them) — it is to make every entry-authority grant visible in the diff.

SCOPE / RESIDUAL (honest, Codex CX-5 review): this guard pins the engine *registry* authority
surface (`EngineSpec.emits_playbooks`) — the DECLARED contract. Two deeper surfaces are NOT closed
here and remain follow-ups (own guards):
  (i)  actual adapter output: the trader consumes the ranker-merged `SpecialistVote.allowed_playbooks`
       (candidate_ranker.py:89,106), not `spec.emits_playbooks` — an adapter emitting a playbook while
       its spec is empty would slip past. Closing this needs a per-engine actual-output pin.
  (ii) trigger-relevant `key_levels`: a CONTEXT engine (no playbook) can still stamp support/resistance
       that an EXISTING playbook candidate's watcher falls back to (watcher.py:145,172) — it modulates
       trigger geometry without granting a NEW entry. (activation_required/risk_flags additions, by
       contrast, only make a candidate MORE conservative — hard-block conditions — so they don't grant
       authority.)

Single core by design (S6): the engine registry (trade.strategy) and the watcher (trade.entry) now
live in the SAME trade core, so this test only reaches into trade.* — no cross-process import. The
one-way boundary that remains (core ↛ discord surface) is pinned separately in test_process_boundary.
"""
from __future__ import annotations

from stockbot.entry.watch.watcher import _PLAYBOOK_SPEC
from stockbot.shared.contracts.candidate_schema import PLAYBOOKS
from stockbot.shared.contracts.strategy_catalog import (
    derive_engine_producer_playbooks,
    derive_grant_trigger_map,
    derive_ranker_granted_playbooks,
)
from stockbot.strategies.engine_registry import ENGINE_REGISTRY, EngineRole
from stockbot.strategies.ranking.candidate_ranker import _RANKER_GRANTED_PLAYBOOKS

# The entry-authority surface engines may grant today (a new entry behavior = a deliberate edit).
_PINNED_ENGINE_PLAYBOOKS = frozenset(
    # + INTRADAY_ORB: S01 Q0(2026-07-03) — 5분 오프닝 레인지 진입권한(intraday_signals) 등록.
    # + INTRADAY_VWAP_RECLAIM: S02 — VWAP 리클레임 진입권한(intraday_signals) 등록. 신호는 감지되나
    #   playbook 미승격으로 사멸해 있던 리클레임 진입경로 개방(매수선 미스·되돌림 진입 활성).
    # + INTRADAY_MOMENTUM_CHASE: S05 — 모멘텀 추격 진입권한(intraday_signals) 등록. emit 생산자 0(실후보
    #   0/405)이던 CHASE 를 above_vwap ∧ 세션 신고가 근접 자격으로 개방(진입권한 부여 diff 가시화).
    # + INTRADAY_PULLBACK_RETEST: S03d(2026-07-06) — 눌림 리테스트 진입권한(intraday_signals) 등록.
    #   디텍터 부재(emit 생산자 0 = 전략 사문)이던 S03d 를 above_vwap ∧ 비리클레임 ∧ 고가 밴드 밖 ∧
    #   VWAP 근접(dev≤2%) 자격으로 개방(S03_pullback/plan/02_s03d_detector.md).
    # + WYCKOFF_SPRING: S10(배치2 2026-07-12) — 레인지 지지 거짓 이탈+리클레임(shakeout 트랩) 진입권한.
    #   wyckoff_spring_engine DETECTED 태그가 catalog grant_trigger 로 재구성 부여(표준 grant 경로).
    {"SWING_BREAKOUT", "SWING_PULLBACK_BUY", "SWING_TREND_FOLLOW", "EVENT_GAP_FILL", "INTRADAY_ORB",
     "INTRADAY_VWAP_RECLAIM", "INTRADAY_MOMENTUM_CHASE", "INTRADAY_PULLBACK_RETEST", "WYCKOFF_SPRING"}
)

# The EXACT set of engines that may stamp a playbook (grant entry authority). Pinned as a SET — not
# a count — so a swap/add/remove (granting a new signal entry authority) fails here = deliberate.
_PINNED_AUTHORITY_ENGINES = frozenset({
    "ascending_triangle_engine", "bb_squeeze_engine", "bull_flag_engine", "bull_pennant_engine",
    "cup_handle_engine", "double_bottom_engine", "falling_wedge_engine", "gapdown_reclaim_engine",
    "inverse_head_shoulders_engine", "island_bottom_engine", "momentum_breakout_engine",
    "oversold_reversal_engine", "pullback_52w_engine", "rectangle_breakout_engine",
    "rounding_bottom_engine", "symmetrical_triangle_engine", "triple_bottom_engine",
    "ttm_squeeze_engine", "vcp_engine", "volume_dryup_engine", "volume_money_surge_engine",
    "intraday_signals",  # S01 Q0: ORB 5분 레인지 진입권한(ENRICH 경로·자격 게이트付)
    # + momentum_pullback_engine: SL5 후속(2026-07-11) — 급등일-되돌림 T1/T2 얕은 눌림 진입권한
    #   SWING_PULLBACK_BUY 부여(catalog grant_trigger_tags MPL_T1/T2_DETECTED·표준 grant 경로·prior-first).
    #   sym_triangle 동형(엔진이 여러 태그 emit·일부만 grant): T3 은 grant 제외(CRR 게이트 경유). 엔진은
    #   여전히 T1/T2/T3 측정 cohort 축을 겸한다(signal_unit_registry MPL_TAGS — role 무관·독립 등록).
    "momentum_pullback_engine",
    # + wyckoff_spring_engine: 배치2(2026-07-12) — Wyckoff Spring 진입권한 WYCKOFF_SPRING 부여(S10).
    "wyckoff_spring_engine",
})


def _engine_playbooks() -> frozenset[str]:
    pb: set[str] = set()
    for spec in ENGINE_REGISTRY:
        pb |= set(spec.emits_playbooks)
    return frozenset(pb)


def _authority_engines() -> frozenset[str]:
    return frozenset(spec.name for spec in ENGINE_REGISTRY if spec.emits_playbooks)


def test_engine_playbook_vocabulary_pinned() -> None:
    """The set of playbooks engines can stamp is pinned. A NEW playbook = a new trader entry
    behavior (the watcher must learn to execute it) → must be a deliberate change here, not a
    silent capability gained by a new engine.
    """
    assert _engine_playbooks() == _PINNED_ENGINE_PLAYBOOKS


def test_engine_playbook_pin_agrees_with_catalog() -> None:
    """배선 ①: the LITERAL engine-emit pin (safety brake — kept explicit, NOT derived) must AGREE
    with the catalog's engine-producer partition. The engine-emitted vocabulary is declared
    independently per detector in engine_registry, so this equality is a real cross-check (a strategy
    added to the catalog as producer=="engine" without a matching engine emit, or vice versa, fails
    here). Deriving the pin instead would make the brake a tautology — so it stays a literal that we
    only ASSERT against the catalog."""
    assert derive_engine_producer_playbooks() == _PINNED_ENGINE_PLAYBOOKS
    assert _engine_playbooks() == derive_engine_producer_playbooks()


def test_entry_setup_emits_reconstructable_from_grant_triggers() -> None:
    """SL1b 어댑터 stamp 폐기 안전 브레이크 (직접 engine_registry↔trigger map 교차): 어댑터가 더는
    ``allowed_playbooks`` 를 stamp 하지 않으므로(intraday_signals 등 — SL1b 2026-07-11) 진입권한 부여는
    랭커가 carried DETECTED 태그에서 스캔→진입 매트릭스로 재구성한다. 따라서 ENTRY_SETUP 엔진이 emit 하는
    **모든** playbook 은 catalog 에 non-empty ``grant_trigger_tags`` 가 있어야 한다 — 없으면 랭커 재구성이
    그 부여를 침묵 소실시킨다(silent grant loss). 새 ENTRY_SETUP 엔진의 playbook 이 trigger 태그 없이
    추가되면 여기서 fail. 기존 ``derive_reconstructable == derive_engine_producer`` 등식(test_grant_
    reconstruction)의 transitive 커버를 engine_registry↔trigger map **직접** assert 로 승격한다."""
    reconstructable = {pb for pb, tags in derive_grant_trigger_map().items() if tags}
    missing = _engine_playbooks() - reconstructable
    assert not missing, (
        f"ENTRY_SETUP-emitted playbooks with no grant_trigger_tags "
        f"(랭커 재구성이 침묵 소실시킴): {sorted(missing)}"
    )


def test_authority_engine_set_is_pinned() -> None:
    """Pin the exact SET of authority-emitting (ENTRY_SETUP) engines so ADDING/SWAPPING one — i.e.
    granting a new signal entry authority — fails here and forces a deliberate, same-commit edit
    of this pin (the grant shows up in the diff instead of slipping in silently).
    A SET (not a count) so add+remove that keeps the size constant is still caught.
    """
    authority = _authority_engines()
    assert authority == _PINNED_AUTHORITY_ENGINES, {
        "added": sorted(authority - _PINNED_AUTHORITY_ENGINES),
        "removed": sorted(_PINNED_AUTHORITY_ENGINES - authority),
    }
    # every authority emitter is ENTRY_SETUP (reinforces the schema-side consistency guard)
    by_name = {s.name: s for s in ENGINE_REGISTRY}
    assert all(by_name[n].role is EngineRole.ENTRY_SETUP for n in authority)


def test_engine_playbooks_executable_by_trader() -> None:
    """Cross-module CX-5 firewall: every playbook an engine grants MUST be one the trader can
    execute (⊆ watcher _PLAYBOOK_SPEC). An engine emitting a playbook the watcher doesn't handle
    would grant DANGLING entry authority (a candidate marked entry-eligible the trader can't act on).
    """
    watcher_playbooks = frozenset(_PLAYBOOK_SPEC)
    leaked = _engine_playbooks() - watcher_playbooks
    assert not leaked, f"engine playbooks the watcher cannot execute: {sorted(leaked)}"


def test_engine_playbooks_valid_in_schema() -> None:
    """Every emitted playbook is a schema-valid token (⊆ candidate_schema PLAYBOOKS) — so a candidate
    file carrying it parses (no engine emits a token the schema would reject)."""
    invalid = _engine_playbooks() - frozenset(PLAYBOOKS)
    assert not invalid, f"engine playbooks not in candidate_schema PLAYBOOKS: {sorted(invalid)}"


# NOTE: the authority CONTROL is the pinned set above — this file intentionally does not gate on
# any per-engine status flag. Whatever calibration state an engine is in (prior-first: theory prior
# → shadow-adjusted), granting it entry authority is always an explicit edit of this pin.


# --------------------------------------------------------------------------- #
# RANKER-GRANTED authority (SCOPE (i) closure, S08 2026-07-06)
# --------------------------------------------------------------------------- #
# EVENT_CONTINUATION is granted NOT by any single engine's emits_playbooks but by the ranker's
# cross-vote composite gate (candidate_ranker._tag_event_continuation) — the shape detector is a
# per-candidate vote and cannot see the news-surge/catalyst votes, so only the post-merge ranker can
# grant it. The per-engine firewall above therefore cannot cover it. This pins that SECOND authority
# surface: a change to what the ranker may grant fails here = a deliberate same-commit edit (the
# grant shows in the diff, exactly like the engine pin).
# + VALUE_PULLBACK_BUY: S09 CRR(Climax-Reversal-Reclaim, 2026-07-08) — 하락추세 저점매수 진입권한.
#   CRR 형상(crr_engine 태그)은 후보별 vote 라 fundamentals/disclosure(질 필터)를 못 봐 랭커 cross-vote
#   게이트(candidate_ranker._tag_value_pullback_buy)가 부여(S08 동형). SWING_PULLBACK_BUY 재사용 금지
#   (reversion.py:22 thesis 역전) → 신규 playbook.
_PINNED_RANKER_PLAYBOOKS = frozenset({"EVENT_CONTINUATION", "VALUE_PULLBACK_BUY"})


def test_ranker_granted_playbooks_pinned() -> None:
    """Pin the SET of playbooks the ranker may grant via a cross-vote composite gate."""
    assert _RANKER_GRANTED_PLAYBOOKS == _PINNED_RANKER_PLAYBOOKS


def test_ranker_pin_agrees_with_catalog() -> None:
    """배선 ①: the LITERAL ranker-grant pin (safety brake — kept explicit) must AGREE with the
    catalog's ranker-producer partition. The pin stays a literal (deriving it would make the
    same-commit-edit brake a tautology); we only assert it matches the catalog SSOT."""
    assert derive_ranker_granted_playbooks() == _PINNED_RANKER_PLAYBOOKS


def test_ranker_granted_playbooks_executable_by_trader() -> None:
    """Every ranker-granted playbook MUST be executable by the trader (⊆ watcher _PLAYBOOK_SPEC) —
    else the grant is dangling entry authority (candidate marked entry-eligible the trader can't act on).
    """
    leaked = _RANKER_GRANTED_PLAYBOOKS - frozenset(_PLAYBOOK_SPEC)
    assert not leaked, f"ranker playbooks the watcher cannot execute: {sorted(leaked)}"


def test_ranker_granted_playbooks_valid_in_schema() -> None:
    """Every ranker-granted playbook is a schema-valid token (⊆ candidate_schema PLAYBOOKS)."""
    invalid = _RANKER_GRANTED_PLAYBOOKS - frozenset(PLAYBOOKS)
    assert not invalid, f"ranker playbooks not in candidate_schema PLAYBOOKS: {sorted(invalid)}"


def test_ranker_grant_helper_enforces_pin_membership() -> None:
    """검수 MINOR-2(2026-07-06): 랭커-부여의 유일 출구 `_grant_ranker_playbook` 이 핀 멤버십을
    집행한다 — 미등록 playbook 부여 시도 = fail-loud(핀 편집 없는 부여 표면 확장 차단)."""
    import pytest as _pytest

    from stockbot.strategies.ranking.candidate_ranker import _grant_ranker_playbook

    granted: list[str] = []
    _grant_ranker_playbook(granted, "EVENT_CONTINUATION")
    assert granted == ["EVENT_CONTINUATION"]
    with _pytest.raises(ValueError, match="not in _RANKER_GRANTED_PLAYBOOKS"):
        _grant_ranker_playbook([], "SWING_BREAKOUT")
