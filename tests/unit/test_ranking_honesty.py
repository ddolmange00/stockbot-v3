"""Stage-1 정직 측정 모드 regression 가드 (#5 stub-engine 랭킹 오염 근본수정).

핵심 불변식:
1. 미등록 type-routed 엔진은 점수를 날조하지 않고 NOT_IMPLEMENTED + empty family_scores.
2. regime은 NOT_EVALUATED + empty(중립 50 날조 금지).
3. 랭킹은 scout_score(측정 실신호)로만 — family_scores를 바꿔도 순서 불변.
4. risk 미측정 → 가짜 안전성 100 금지(aggregator).
"""
from __future__ import annotations

import pytest

from stockbot.market_data.market_context.theme_cluster import THEME_LEADER_CANDIDATE
from stockbot.shared.contracts.scanner_models import (
    BarData,
    ClassifiedCandidate,
    ScoredCandidate,
    ScoutResult,
    SpecialistVote,
)
from stockbot.shared.contracts.strategy_catalog import derive_grant_trigger_map
from stockbot.strategies.ranking.candidate_ranker import (
    SELECTION_POLICY,
    prioritize_family_balanced_candidates,
    rank,
)
from stockbot.strategies.signals.enrich.flow import TAG_SUPPLY_STREAK
from stockbot.strategies.signals.enrich.fundamentals import (
    TAG_DISCLOSURE_BLOCK_RISK,
    TAG_DISCLOSURE_BUYBACK,
    TAG_DISCLOSURE_CLEAR,
    TAG_FUND_QUALITY_STRONG,
    TAG_FUND_QUALITY_WEAK,
    TAG_SUE_DRIFT,
    TAG_SUE_PREMIUM,
)
from stockbot.strategies.signals.enrich.momentum import TAG_RS_LEADER
from stockbot.strategies.signals.enrich.news import TAG_NEWS_VELOCITY
from stockbot.strategies.signals.route.specialist_runner import run_specialist
from stockbot.strategies.signals.specialists.crr import TAG_CRR_RECLAIM_CONFIRMED
from stockbot.strategies.signals.specialists.htf_support import (
    TAG_SUPPORT_ZONE_BROKEN,
    TAG_SUPPORT_ZONE_HOLD,
    TAG_SUPPORT_ZONE_RECLAIM,
)


def _bar(symbol: str) -> BarData:
    return BarData(
        symbol=symbol, trading_date="2026-06-01", open=100.0, high=101.0, low=99.0,
        close=100.0, volume=1000, market_cap_krw=2e11, avg_volume_20=1000.0,
        atr_14=2.0, rvol=8.0,
    )


def _classified(symbol: str) -> ClassifiedCandidate:
    scout = ScoutResult(symbol=symbol, bar=_bar(symbol), scout_score=50.0,
                        rvol_score=50.0, level_proximity_score=50.0)
    return ClassifiedCandidate(scout=scout, candidate_types=["SWING_BREAKOUT"])


def _scored(symbol: str, scout_score: float, votes: list[SpecialistVote]) -> ScoredCandidate:
    bar = _bar(symbol)
    scout = ScoutResult(symbol=symbol, bar=bar, scout_score=scout_score,
                        rvol_score=scout_score, level_proximity_score=scout_score)
    classified = ClassifiedCandidate(scout=scout, candidate_types=["SWING_BREAKOUT"])
    return ScoredCandidate(classified=classified, specialist_votes=votes)


# --------------------------------------------------------------------------- #
# 1·2. 엔진 honest 출력 (날조 없음)
# --------------------------------------------------------------------------- #

def test_unregistered_engine_not_implemented_no_fabrication():
    vote = run_specialist("swing_breakout_engine", _classified("X"))
    assert vote.family_scores == {}  # 점수 날조 안 함
    assert vote.votes == ["NOT_IMPLEMENTED:swing_breakout_engine"]
    assert vote.allowed_playbooks == []


def test_all_type_routed_phase2_engines_are_not_implemented():
    for name in ["momentum_engine", "orb_engine", "vwap_engine", "gap_engine",
                 "swing_breakout_engine", "swing_pullback_engine", "swing_trend_engine",
                 "event_engine"]:
        vote = run_specialist(name, _classified("X"))
        assert vote.family_scores == {}, f"{name} must not fabricate scores"
        assert vote.votes == [f"NOT_IMPLEMENTED:{name}"]


def test_regime_engine_is_vote_only_soft_not_a_gate():
    # 2026-06-13: 시장 추세(kospi_trend_ok)는 전역 hard gate에서 제거 — regime_engine은
    # vote-only 마커만 emit하고 activation을 달지 않는다(레짐=소프트 가중치+코호트, 차단 아님).
    vote = run_specialist("regime_engine", _classified("X"))
    assert vote.family_scores == {}              # ranking 점수 날조 안 함(측정 전 점수화 금지)
    assert vote.votes == ["KOSPI_REGIME_SOFT_WEIGHT"]
    assert vote.activation_conditions == []      # 게이트 제거(전역 차단 아님)


def test_liquidity_engine_emits_no_fabricated_score():
    vote = run_specialist("liquidity_engine", _classified("X"))
    assert vote.family_scores == {}  # 0-100 변환 magic 제거(universe_filter가 hard gate)
    assert "LIQUIDITY_ASSESSED" in vote.votes


def test_rank_applies_scan7_baseline_activation_for_momentum_with_no_pattern():
    # 패턴 미검출(votes=[]) SWING_BREAKOUT 후보도 ranker가 baseline activation을 붙여
    # rvol_confirm + universal(spread_ok)을 갖는다(SCAN-7 갭 해소, no-op 아님).
    [r] = rank([_scored("M", 70.0, [])])
    assert "rvol_confirm" in r.activation_conditions
    assert "spread_ok" in r.activation_conditions
    assert "kospi_trend_ok" not in r.activation_conditions  # 레짐=소프트, 게이트 아님


# --------------------------------------------------------------------------- #
# 3. 랭킹 = scout_score only (family_scores 무관)
# --------------------------------------------------------------------------- #

def _vote(**family) -> SpecialistVote:
    return SpecialistVote(engine_name="t", family_scores=family, votes=[], key_levels={},
                          activation_conditions=[], risk_flags=[], allowed_playbooks=[])


def test_rank_follows_scout_score_not_family_scores():
    # A: 높은 scout(80) + 낮은 family. B: 낮은 scout(60) + 높은 family.
    a = _scored("A", 80.0, [_vote(volume=10.0, trend=10.0)])
    b = _scored("B", 60.0, [_vote(volume=99.0, trend=99.0, level=99.0, event=99.0)])
    ranked = rank([b, a])  # 입력 순서 무관
    assert [r.scored.classified.scout.symbol for r in ranked] == ["A", "B"]
    assert ranked[0].context_score == 80.0  # context_score = scout_score
    assert ranked[0].rank == 1


def test_changing_family_scores_does_not_reorder():
    """family_scores를 크게 바꿔도 scout_score 순서가 유지(랭킹 오염 차단 회귀가드)."""
    a_lowfam = _scored("A", 70.0, [_vote(volume=1.0)])
    b = _scored("B", 65.0, [_vote(volume=1.0)])
    order1 = [r.scored.classified.scout.symbol for r in rank([a_lowfam, b])]
    # A의 family를 폭증시켜도 scout(70>65)이라 순서 동일해야 함
    a_highfam = _scored("A", 70.0, [_vote(volume=100.0, trend=100.0, level=100.0)])
    order2 = [r.scored.classified.scout.symbol for r in rank([a_highfam, b])]
    assert order1 == order2 == ["A", "B"]


def test_score_fields_all_equal_scout_score():
    r = rank([_scored("A", 55.0, [_vote(volume=99.0)])])[0]
    assert r.context_score == 55.0
    assert r.intraday_potential_score == 55.0
    assert r.swing_context_score == 55.0


def test_selection_policy_identifier_is_reliability_v2():
    assert SELECTION_POLICY == "quality_scout_reliability_v2"


def test_family_balanced_selection_reserves_each_family() -> None:
    # 선별 family 축 = intraday(GAP_FOLLOW)·swing(SWING_*)·event(EVENT_DRIVEN).
    # STR-3(2026-09-15) 이후 장중 family 는 갭 지속 하나다 — 상위 3건을 스윙이 독식해도
    # 균형 선별이 나머지 두 family 의 자리를 확보하는지가 이 테스트의 표적이다.
    candidates = [
        _scored("SW1", 95.0, []),
        _scored("SW2", 90.0, []),
        _scored("SW3", 85.0, []),
        _scored("GAP", 30.0, []),
        _scored("EV", 20.0, []),
    ]
    candidates[3].classified.candidate_types = ["GAP_FOLLOW"]
    candidates[4].classified.candidate_types = ["EVENT_DRIVEN"]
    ranked = rank(candidates)
    prioritized = prioritize_family_balanced_candidates(ranked, top_n=3)
    selected_types = {
        t
        for candidate in prioritized[:3]
        for t in candidate.scored.classified.candidate_types
    }
    assert "SWING_BREAKOUT" in selected_types
    assert "GAP_FOLLOW" in selected_types
    assert "EVENT_DRIVEN" in selected_types
    # 하위호환 표시 필드와 원본 selection rank는 selector가 다시 쓰지 않는다.
    by_symbol_before = {
        r.scored.classified.scout.symbol: (r.rank, r.context_score) for r in ranked
    }
    assert all(
        (r.rank, r.context_score) == by_symbol_before[r.scored.classified.scout.symbol]
        for r in prioritized
    )


def test_route_does_not_emit_stub_type_engines():
    # A4: type-routed Stage-2 엔진(_STAGE2_TYPE_TO_ENGINES)은 전부 미등록 stub이라 route()가
    # 호출하지 않는다 → candidate engine_votes에 NOT_IMPLEMENTED:* 노이즈가 안 실린다(후보 품질).
    # candidate_type 자체는 classifier가 유지(trader activation은 activation_policy 경유).
    from stockbot.strategies.signals.route.engine_router import route

    engines = route(_classified("X"))  # candidate_types=["SWING_BREAKOUT"]
    for stub in ("momentum_engine", "orb_engine", "vwap_engine", "gap_engine",
                 "swing_breakout_engine", "swing_pullback_engine", "swing_trend_engine",
                 "event_engine"):
        assert stub not in engines
    assert "liquidity_engine" in engines and "regime_engine" in engines  # always-run 유지


# --------------------------------------------------------------------------- #
# key_levels 결정론·playbook 짝 (audit 2026-06-10 M1)
# --------------------------------------------------------------------------- #

# SL1b: 진입권한은 어댑터 stamp 가 아니라 vote 태그 재구성(랭커 매트릭스)으로 부여된다 → 합성 vote 는
# 각 playbook 의 대표 grant-trigger 태그를 votes 에 실어야 그 playbook 이 부여된다(어댑터가 DETECTED 시
# 태그+playbook 을 같은 브랜치에서 emit 했던 것과 동형·byte-faithful).
_TAG_FOR_PB: dict[str, str] = {pb: tags[0] for pb, tags in derive_grant_trigger_map().items()}


def _level_vote(name: str, levels: dict, playbooks: list[str]) -> SpecialistVote:
    # 부여를 얻으려면 playbook 의 grant-trigger 태그를 votes 에 싣는다(allowed_playbooks 는 이제 무시됨).
    votes = [_TAG_FOR_PB[pb] for pb in playbooks]
    return SpecialistVote(engine_name=name, family_scores={}, votes=votes, key_levels=levels,
                          activation_conditions=[], risk_flags=[], allowed_playbooks=[])


def test_key_levels_merge_is_conservative_and_order_independent():
    """두 엔진이 같은 키를 다른 값으로 emit: flat 병합은 보수 방향(support=min, resistance=max)
    이고 vote 순서를 뒤집어도 동일(last-writer-wins 비결정론 제거)."""
    a = _level_vote("dryup", {"support": 10500.0, "resistance": 12000.0}, ["SWING_PULLBACK_BUY"])
    b = _level_vote("avwap", {"support": 9800.0, "resistance": 12500.0}, ["SWING_TREND_FOLLOW"])
    [r1] = rank([_scored("X", 70.0, [a, b])])
    [r2] = rank([_scored("X", 70.0, [b, a])])
    for r in (r1, r2):
        assert r.key_levels["support"] == 9800.0      # buy-below -> min (미체결이 안전 방향)
        assert r.key_levels["resistance"] == 12500.0  # break-above -> max (더 높은 벽)
    assert r1.key_levels == r2.key_levels


def test_pocket_pivot_vote_only_candidate_stays_context_only():
    """pocket-only(vote-only) 후보: ranker가 allowed_playbooks 비우고 playbook_levels 없음 →
    트레이더 watcher가 _WATCH_NONE(CONTEXT_ONLY, dangling 진입 계약 제거). 단 POCKET_PIVOT_DETECTED
    vote는 engine_votes로 보존(진입 미배선이어도 forward edge 측정 태그 유지).
    2026-06-11 라이브 음성경로 검증서 적발한 SWING_TREND_FOLLOW↔watcher 불일치 수정의 회귀 가드."""
    pocket = SpecialistVote(
        engine_name="pocket_pivot_engine", family_scores={},
        votes=["POCKET_PIVOT_DETECTED"], key_levels={},
        activation_conditions=[], risk_flags=[], allowed_playbooks=[],
    )
    [r] = rank([_scored("X", 70.0, [pocket])])
    assert r.allowed_playbooks == []                    # 진입 playbook 없음 → CONTEXT_ONLY
    assert "POCKET_PIVOT_DETECTED" in r.engine_votes    # 측정 태그 보존
    assert "SWING_TREND_FOLLOW" not in r.playbook_levels  # dangling paired 레벨 없음
    assert r.key_levels == {}                           # 레벨 날조 없음


def test_playbook_levels_preserve_each_engine_thesis():
    """flat 병합이 섞여도 playbook_levels는 그 playbook을 emit한 vote의 레벨을 그대로 보존
    (M1 본체: 트레이더가 SWING_PULLBACK_BUY 진입가를 dryup thesis의 support로 읽을 수 있다)."""
    a = _level_vote("dryup", {"support": 10500.0}, ["SWING_PULLBACK_BUY"])
    b = _level_vote("avwap", {"support": 9800.0}, ["SWING_TREND_FOLLOW"])
    [r] = rank([_scored("X", 70.0, [a, b])])
    assert r.playbook_levels["SWING_PULLBACK_BUY"]["support"] == 10500.0
    assert r.playbook_levels["SWING_TREND_FOLLOW"]["support"] == 9800.0
    assert r.key_levels["support"] == 9800.0  # flat은 보수 병합(별개 축)


def test_playbook_levels_same_playbook_conflict_merges_conservative():
    """같은 playbook을 둘이 emit하면 짝 안에서도 보수 병합(결정론)."""
    a = _level_vote("e1", {"support": 10500.0}, ["SWING_PULLBACK_BUY"])
    b = _level_vote("e2", {"support": 10200.0}, ["SWING_PULLBACK_BUY"])
    [r] = rank([_scored("X", 70.0, [a, b])])
    assert r.playbook_levels["SWING_PULLBACK_BUY"]["support"] == 10200.0


def test_vote_without_levels_creates_no_playbook_entry():
    v = _level_vote("nolevel", {}, ["SWING_BREAKOUT"])
    [r] = rank([_scored("X", 70.0, [v])])
    assert "SWING_BREAKOUT" not in r.playbook_levels


def test_invalid_level_values_dropped_at_merge_order_independent():
    """deep-review 2026-06-10: NaN은 min/max 인자 순서 의존(결정론 깨짐), 비양수/inf 1개는 writer
    self-validate에서 파일 전체를 죽임 → 병합 ingress에서 양수 유한값만 수용(드랍+로그)."""
    bad = _level_vote("bad", {"support": float("nan"), "resistance": float("inf"),
                              "prior_low": -5.0, "orb_high": 0.0}, ["SWING_PULLBACK_BUY"])
    good = _level_vote("good", {"support": 9800.0, "resistance": 12000.0}, ["SWING_PULLBACK_BUY"])
    [r1] = rank([_scored("X", 70.0, [bad, good])])
    [r2] = rank([_scored("X", 70.0, [good, bad])])
    for r in (r1, r2):
        assert r.key_levels == {"support": 9800.0, "resistance": 12000.0}  # bad 전부 드랍
        assert r.playbook_levels["SWING_PULLBACK_BUY"] == {
            "support": 9800.0, "resistance": 12000.0,
        }
    assert r1.key_levels == r2.key_levels  # NaN-first/NaN-second 동일(순서 무관)


def test_all_invalid_levels_yield_empty_not_poisoned():
    only_bad = _level_vote("bad", {"support": float("nan")}, ["SWING_PULLBACK_BUY"])
    [r] = rank([_scored("X", 70.0, [only_bad])])
    assert r.key_levels == {}  # 빈 dict(honest) — NaN 영속/파일 kill 없음


def test_allowed_playbooks_order_independent_and_watcher_identical():
    """deep-review 2026-06-10 MAJOR(실행 실증): key_levels만 순서무관이고 allowed_playbooks는
    vote 순서 의존이라 watcher primary(=[0])가 흔들려 같은 vote 집합이 PULLBACK_LIMIT(limit=
    10500) vs WATCH(미진입)로 갈렸다. PLAYBOOK_ORDER canonical 정렬로 고정 — end-to-end까지 핀."""
    from stockbot.entry.watch.watcher import Watcher
    from stockbot.shared.contracts.candidate_schema import (
        CandidateItem,
        EngineFamilyScores,
        KeyLevels,
    )
    from stockbot.shared.contracts.feed_models import PriceSnapshot

    a = _level_vote("dryup", {"support": 10500.0, "resistance": 12000.0}, ["SWING_PULLBACK_BUY"])
    b = _level_vote("avwap", {"support": 9800.0, "resistance": 12500.0}, ["SWING_TREND_FOLLOW"])
    [r1] = rank([_scored("X", 70.0, [a, b])])
    [r2] = rank([_scored("X", 70.0, [b, a])])
    assert r1.allowed_playbooks == r2.allowed_playbooks            # 순서까지 동일(canonical)
    assert r1.allowed_playbooks[0] == "SWING_PULLBACK_BUY"          # PLAYBOOK_ORDER상 선행

    def _item(r) -> CandidateItem:
        return CandidateItem(
            symbol="X", rank=1, context_score=70.0, intraday_potential_score=70.0,
            swing_context_score=70.0, candidate_types=("SWING_PULLBACK",),
            engine_family_scores=EngineFamilyScores(),
            allowed_playbooks=tuple(r.allowed_playbooks),
            key_levels=KeyLevels(**r.key_levels),
            activation_required=(), risk_flags=(), engine_votes=(),
            playbook_levels={
                pb: KeyLevels(**lv) for pb, lv in r.playbook_levels.items()
            },
        )

    snap = PriceSnapshot(symbol="X", ts_iso="2026-06-10T01:00:00+00:00", price=10550.0)
    w = Watcher()
    res1, res2 = w.evaluate(_item(r1), snap), w.evaluate(_item(r2), snap)
    assert (res1.intent, res1.limit_price, res1.ref_source) == (
        res2.intent, res2.limit_price, res2.ref_source,
    )  # 진입 의사결정이 vote 순서와 무관


# --------------------------------------------------------------------------- #
# S08 — EVENT_CONTINUATION cross-vote 복합 자격 게이트 (랭커-부여, 2026-07-06)
# --------------------------------------------------------------------------- #

def _gap_shape_vote() -> SpecialistVote:
    # gap_up_continuation_engine 감지 시 emit(vote-only·playbook 없음).
    return SpecialistVote(
        engine_name="gap_up_continuation_engine", family_scores={},
        votes=["GAP_UP_CONTINUATION_DETECTED"], key_levels={},
        activation_conditions=[], risk_flags=[], allowed_playbooks=[],
    )


def _news_vote(*, age: float | None = 3600.0, surge: bool = True,
               flags: list[str] | None = None) -> SpecialistVote:
    votes = ["NEWS_VELOCITY_SURGE"] if surge else []
    key_levels = {"catalyst_age_sec": age} if age is not None else {}
    return SpecialistVote(
        engine_name="news_velocity", family_scores={}, votes=votes, key_levels=key_levels,
        activation_conditions=[], risk_flags=flags or [], allowed_playbooks=[],
    )


def _resistance_vote_bare(val: float = 105.0) -> SpecialistVote:
    return SpecialistVote(
        engine_name="rv", family_scores={}, votes=[], key_levels={"resistance": val},
        activation_conditions=[], risk_flags=[], allowed_playbooks=[],
    )


def _scored_bar_prior_high(symbol: str, prior_high: float, votes: list[SpecialistVote]):
    bar = BarData(
        symbol=symbol, trading_date="2026-06-01", open=100.0, high=101.0, low=99.0,
        close=100.0, volume=1000, market_cap_krw=2e11, avg_volume_20=1000.0,
        atr_14=2.0, rvol=8.0, prior_high=prior_high,
    )
    scout = ScoutResult(symbol=symbol, bar=bar, scout_score=70.0,
                        rvol_score=70.0, level_proximity_score=70.0)
    classified = ClassifiedCandidate(scout=scout, candidate_types=["EVENT_DRIVEN"])
    return ScoredCandidate(classified=classified, specialist_votes=votes)


def test_event_continuation_granted_when_all_conditions_met():
    # 형상 + surge + 신선 catalyst + 돌파 레벨(resistance) + 부정공시 아님 → EVENT_CONTINUATION 부여.
    [r] = rank([_scored("X", 70.0, [_gap_shape_vote(), _news_vote(), _resistance_vote_bare()])])
    assert "EVENT_CONTINUATION" in r.allowed_playbooks
    # activation by_playbook(S08)·available catalyst_age_sec → catalyst_confirm 부활 + rvol_confirm.
    assert "catalyst_confirm" in r.activation_conditions
    assert "rvol_confirm" in r.activation_conditions


def test_event_continuation_level_from_bar_prior_high():
    # resistance vote 없이도 writer 가 백필할 bar.prior_high 로 돌파 레벨 충족 → 부여.
    [r] = rank([_scored_bar_prior_high("X", 106.0, [_gap_shape_vote(), _news_vote()])])
    assert "EVENT_CONTINUATION" in r.allowed_playbooks


def test_no_event_continuation_without_surge():
    [r] = rank([_scored("X", 70.0,
                        [_gap_shape_vote(), _news_vote(surge=False), _resistance_vote_bare()])])
    assert "EVENT_CONTINUATION" not in r.allowed_playbooks


def test_no_event_continuation_without_shape():
    [r] = rank([_scored("X", 70.0, [_news_vote(), _resistance_vote_bare()])])
    assert "EVENT_CONTINUATION" not in r.allowed_playbooks


def test_no_event_continuation_when_catalyst_stale():
    # age(30000s) > 세션 윈도우(23400s) → 미부여(오래된 촉매는 continuation 아님).
    [r] = rank([_scored("X", 70.0,
                        [_gap_shape_vote(), _news_vote(age=30000.0), _resistance_vote_bare()])])
    assert "EVENT_CONTINUATION" not in r.allowed_playbooks


def test_no_event_continuation_without_catalyst_age():
    [r] = rank([_scored("X", 70.0,
                        [_gap_shape_vote(), _news_vote(age=None), _resistance_vote_bare()])])
    assert "EVENT_CONTINUATION" not in r.allowed_playbooks


def test_no_event_continuation_without_breakout_level():
    # 돌파 레벨 부재(resistance/prior_high 없음·bar.prior_high=None) → 미부여.
    [r] = rank([_scored("X", 70.0, [_gap_shape_vote(), _news_vote()])])
    assert "EVENT_CONTINUATION" not in r.allowed_playbooks


def test_no_event_continuation_when_disclosure_block():
    # 부정공시 hard-block → EVENT_CONTINUATION 미부여(shadow_lifecycle 진입 게이트와 정합).
    [r] = rank([_scored("X", 70.0,
                        [_gap_shape_vote(), _news_vote(flags=["disclosure_block"]),
                         _resistance_vote_bare()])])
    assert "EVENT_CONTINUATION" not in r.allowed_playbooks


def test_gap_shape_alone_stays_vote_only():
    # 형상만(뉴스/catalyst 없음) → 기존 vote-only 유지(진입권한 없음)·측정 태그 보존.
    [r] = rank([_scored("X", 70.0, [_gap_shape_vote()])])
    assert r.allowed_playbooks == []
    assert "GAP_UP_CONTINUATION_DETECTED" in r.engine_votes


# --------------------------------------------------------------------------- #
# S09 — CRR VALUE_PULLBACK_BUY cross-vote 자격 게이트 (하락추세 저점매수·falling-knife 방어)
# --------------------------------------------------------------------------- #

def _crr_vote(support: float = 95.0) -> SpecialistVote:
    """crr_engine 이 발화 시 내는 vote(CONTEXT — CRR 형상 확정 + support 레벨, playbook 미부여)."""
    return SpecialistVote(
        engine_name="crr_engine", family_scores={}, votes=[TAG_CRR_RECLAIM_CONFIRMED],
        key_levels={"support": support}, activation_conditions=[], risk_flags=[],
        allowed_playbooks=[],
    )


def _quality_vote(*, strong: bool = True, disclosure: str | None = TAG_DISCLOSURE_CLEAR,
                  rs_leader: bool = True) -> SpecialistVote:
    """질 필터 enrich votes(cross-vote — crr_engine 이 못 보는 fundamentals/disclosure/상대강도)."""
    votes: list[str] = []
    if strong:
        votes.append(TAG_FUND_QUALITY_STRONG)
    else:
        votes.append(TAG_FUND_QUALITY_WEAK)
    if disclosure is not None:
        votes.append(disclosure)
    if rs_leader:
        votes.append(TAG_RS_LEADER)
    return SpecialistVote(
        engine_name="q", family_scores={}, votes=votes, key_levels={},
        activation_conditions=[], risk_flags=[], allowed_playbooks=[],
    )


def test_value_pullback_granted_when_crr_and_quality():
    # CRR 형상(하드 ④) ∧ 질 필터(하드 ⑤: 우량∧disclosure평가∧¬block∧상대강도) → VALUE_PULLBACK_BUY 부여.
    [r] = rank([_scored("X", 70.0, [_crr_vote(), _quality_vote()])])
    assert "VALUE_PULLBACK_BUY" in r.allowed_playbooks
    # activation by_playbook(S09)·level_respect 합류(신호-의존 아님이라 게이팅 무영향).
    assert "level_respect" in r.activation_conditions


def test_no_value_pullback_without_crr_shape():
    # CRR 형상 미확정(하드 ④ 실패 = 단순 지지도달 knife) → 미부여.
    [r] = rank([_scored("X", 70.0, [_quality_vote()])])
    assert "VALUE_PULLBACK_BUY" not in r.allowed_playbooks


def test_no_value_pullback_without_quality():
    # 우량 아님(FUND_QUALITY_WEAK) → 질 필터 ⑤ 실패 → 미부여(falling-knife).
    [r] = rank([_scored("X", 70.0, [_crr_vote(), _quality_vote(strong=False)])])
    assert "VALUE_PULLBACK_BUY" not in r.allowed_playbooks


def test_no_value_pullback_when_disclosure_unevaluated():
    # disclosure 미평가(DART 미배선) → 우량 판정 보류(오염 차단) → 미부여.
    [r] = rank([_scored("X", 70.0, [_crr_vote(), _quality_vote(disclosure=None)])])
    assert "VALUE_PULLBACK_BUY" not in r.allowed_playbooks


def test_no_value_pullback_when_disclosure_block():
    # 차단공시(상폐/횡령/거래정지) → hard-block → 미부여.
    [r] = rank([_scored("X", 70.0,
                        [_crr_vote(), _quality_vote(disclosure=TAG_DISCLOSURE_BLOCK_RISK)])])
    assert "VALUE_PULLBACK_BUY" not in r.allowed_playbooks


def test_no_value_pullback_without_relative_strength():
    # 상대강도 미달(약세 종목 저점매수 = knife) → 미부여.
    [r] = rank([_scored("X", 70.0, [_crr_vote(), _quality_vote(rs_leader=False)])])
    assert "VALUE_PULLBACK_BUY" not in r.allowed_playbooks


def test_crr_alone_stays_vote_only():
    # CRR 형상만(질 필터 votes 없음) → 기존 vote-only 유지(진입권한 없음)·측정 태그 보존.
    [r] = rank([_scored("X", 70.0, [_crr_vote()])])
    assert r.allowed_playbooks == []
    assert TAG_CRR_RECLAIM_CONFIRMED in r.engine_votes


# --------------------------------------------------------------------------- #
# S3 — support confluence cohort 태그 (trade-inert)
# --------------------------------------------------------------------------- #

def test_confluence_tag_emitted_when_supports_cluster():
    # 세 엔진이 close(100)·atr(2)의 톨러런스(2x0.5=1) 내 buy-below 지지 emit → LEVEL_CONFLUENCE_3.
    # _merge_level이 support를 min으로 병합해도 confluence는 병합 전 개별값(99.0/99.5/99.8)을 본다.
    a = _level_vote("e1", {"support": 99.0}, ["SWING_PULLBACK_BUY"])
    b = _level_vote("e2", {"support": 99.5}, ["SWING_PULLBACK_BUY"])
    c = _level_vote("e3", {"prior_low": 99.8}, ["SWING_PULLBACK_BUY"])
    [r] = rank([_scored("X", 70.0, [a, b, c])])
    assert "LEVEL_CONFLUENCE_3" in r.engine_votes
    # trade-inert: cohort 태그는 랭킹 score 무영향(scout_score 그대로)
    assert r.context_score == 70.0


def test_no_confluence_tag_when_supports_far_apart():
    a = _level_vote("e1", {"support": 99.0}, ["SWING_PULLBACK_BUY"])
    b = _level_vote("e2", {"support": 50.0}, ["SWING_PULLBACK_BUY"])  # 톨러런스 훨씬 초과
    [r] = rank([_scored("X", 70.0, [a, b])])
    assert not any(v.startswith("LEVEL_CONFLUENCE") for v in r.engine_votes)


def test_confluence_tag_order_independent():
    # vote 순서 무관 — 같은 지지 집합이면 같은 confluence 태그(결정론)
    a = _level_vote("e1", {"support": 99.0}, ["SWING_PULLBACK_BUY"])
    b = _level_vote("e2", {"prior_low": 99.6}, ["SWING_PULLBACK_BUY"])
    [r1] = rank([_scored("X", 70.0, [a, b])])
    [r2] = rank([_scored("X", 70.0, [b, a])])
    c1 = [v for v in r1.engine_votes if v.startswith("LEVEL_CONFLUENCE")]
    c2 = [v for v in r2.engine_votes if v.startswith("LEVEL_CONFLUENCE")]
    assert c1 == c2 == ["LEVEL_CONFLUENCE_2"]


def test_confluence_tag_excludes_above_price_clusters():
    # deep-review 2026-06-11: LEVEL_CONFLUENCE는 현재가 '이하'(지지) zone만 — bar.close=100인데
    # support 후보가 전부 현재가 위(110/110.5 = 저항)면 바운스 cohort 아님 → 태그 없음.
    a = _level_vote("e1", {"support": 110.0}, ["SWING_PULLBACK_BUY"])
    b = _level_vote("e2", {"prior_low": 110.5}, ["SWING_PULLBACK_BUY"])
    [r] = rank([_scored("X", 70.0, [a, b])])
    assert not any(v.startswith("LEVEL_CONFLUENCE") for v in r.engine_votes)



# --------------------------------------------------------------------------- #
# S7a — VALUE_PULLBACK 3층 측정 cohort(trade-inert)
# --------------------------------------------------------------------------- #

def _cohort_vote(names: list[str]) -> SpecialistVote:
    return SpecialistVote(engine_name="x", family_scores={}, votes=names, key_levels={},
                          activation_conditions=[], risk_flags=[], allowed_playbooks=[])


def test_value_pullback_cohort_tag_quality_and_reversal():
    # 우량(STRONG+disclosure 평가됨[CLEAR]) + 반전 → VALUE_PULLBACK_COHORT
    v = _cohort_vote(["FUND_QUALITY_STRONG", "DISCLOSURE_CLEAR", "REVERSAL_CANDLE_CONFIRMED"])
    [r] = rank([_scored("X", 70.0, [v])])
    assert "VALUE_PULLBACK_COHORT" in r.engine_votes
    # trade-inert
    assert r.context_score == 70.0


def test_reversal_only_cohort_when_not_quality():
    # 평가됨+비우량(WEAK) + 반전 → REVERSAL_ONLY(control)
    v = _cohort_vote(["FUND_QUALITY_WEAK", "REVERSAL_CANDLE_CONFIRMED"])
    [r] = rank([_scored("X", 70.0, [v])])
    assert "REVERSAL_ONLY" in r.engine_votes
    assert "VALUE_PULLBACK_COHORT" not in r.engine_votes


def test_no_cohort_when_disclosure_unwired():
    # ★MAJOR fix: disclosure 미평가(STRONG+반전이나 CLEAR/WARN/BLOCK 없음) → cohort 보류(누수 차단)
    v = _cohort_vote(["FUND_QUALITY_STRONG", "REVERSAL_CANDLE_CONFIRMED"])
    [r] = rank([_scored("X", 70.0, [v])])
    assert not any(t in r.engine_votes for t in
                   ("VALUE_PULLBACK_COHORT", "QUALITY_DIP_ONLY", "REVERSAL_ONLY"))


# --------------------------------------------------------------------------- #
# S3 지지 confluence ZONE — ranker가 key_levels에 stamp (trade-inert·진입 기하 소비축)
# --------------------------------------------------------------------------- #

def _support_vote(val: float) -> SpecialistVote:
    return SpecialistVote(engine_name="s", family_scores={}, votes=[],
                          key_levels={"support": val}, activation_conditions=[],
                          risk_flags=[], allowed_playbooks=[])


def test_confluence_zone_stamped_into_key_levels():
    # 두 지지 좌표(95.0·95.5, tol=atr_14*0.5=1.0 이내·price=100 이하) → confluence zone(count2)
    # → ranker가 key_levels에 support_zone_lo/hi/count stamp(watcher/sizer 진입 기하 소비축).
    [r] = rank([_scored("Z", 70.0, [_support_vote(95.0), _support_vote(95.5)])])
    assert r.key_levels["support_zone_lo"] == 95.0
    assert r.key_levels["support_zone_hi"] == 95.5
    assert r.key_levels["support_zone_count"] == 2
    assert "LEVEL_CONFLUENCE_2" in r.engine_votes


def test_single_support_no_zone_stamp():
    # 단일 지지(count<2) → zone 미stamp(degenerate 단일선은 zone 부재로 둠·byte-동일).
    [r] = rank([_scored("Z", 70.0, [_support_vote(95.0)])])
    assert "support_zone_lo" not in r.key_levels
    assert "support_zone_hi" not in r.key_levels
    assert "support_zone_count" not in r.key_levels


# --------------------------------------------------------------------------- #
# A-2-6 돌파 저항 confluence ZONE — ranker가 RESISTANCE_CONFLUENCE 태그 + key_levels stamp
# (trade-inert. 차트패턴 16종이 'resistance' 키로 정규화한 돌파 기준 밀집도.)
# --------------------------------------------------------------------------- #

def _resistance_vote(val: float) -> SpecialistVote:
    # 차트패턴 adapter(_breakout_vote)가 전부 'resistance' 키로 정규화 → 그 분포 모사.
    return SpecialistVote(engine_name="rv", family_scores={}, votes=[],
                          key_levels={"resistance": val}, activation_conditions=[],
                          risk_flags=[], allowed_playbooks=[])


def test_resistance_confluence_stamped_when_walls_cluster():
    # 두 돌파 기준(105.0·105.5, tol=atr_14*0.5=1.0 이내·price=100 위) → resistance confluence(count2).
    [r] = rank([_scored("Z", 70.0, [_resistance_vote(105.0), _resistance_vote(105.5)])])
    assert "RESISTANCE_CONFLUENCE_2" in r.engine_votes
    assert r.key_levels["resistance_zone_lo"] == 105.0
    assert r.key_levels["resistance_zone_hi"] == 105.5
    assert r.key_levels["resistance_zone_count"] == 2
    # trade-inert: 랭킹 score 무영향·family 무접촉.
    assert r.context_score == 70.0


def test_resistance_confluence_excludes_below_price():
    # 돌파 기준이 전부 현재가(100) '아래'(95.0/95.5 = 이미 돌파한 지지)면 nearest_resistance 없음 →
    # RESISTANCE_CONFLUENCE 미발화·zone 미stamp(현재가 위 '벽'만 측정).
    [r] = rank([_scored("Z", 70.0, [_resistance_vote(95.0), _resistance_vote(95.5)])])
    assert not any(v.startswith("RESISTANCE_CONFLUENCE") for v in r.engine_votes)
    assert "resistance_zone_lo" not in r.key_levels


def test_single_resistance_no_zone_stamp():
    # 단일 돌파 기준(count<2) → zone 미stamp.
    [r] = rank([_scored("Z", 70.0, [_resistance_vote(105.0)])])
    assert not any(v.startswith("RESISTANCE_CONFLUENCE") for v in r.engine_votes)
    assert "resistance_zone_lo" not in r.key_levels


def test_resistance_and_support_confluence_coexist():
    # 같은 후보가 아래 지지 밀집(95.0/95.5)·위 저항 밀집(105.0/105.5) 동시 → 둘 다 stamp(독립).
    votes = [_support_vote(95.0), _support_vote(95.5),
             _resistance_vote(105.0), _resistance_vote(105.5)]
    [r] = rank([_scored("Z", 70.0, votes)])
    assert "LEVEL_CONFLUENCE_2" in r.engine_votes
    assert "RESISTANCE_CONFLUENCE_2" in r.engine_votes
    assert r.key_levels["support_zone_hi"] == 95.5
    assert r.key_levels["resistance_zone_lo"] == 105.0


# ── S3: day/swing profile score 분리 (drift-guard·flow/04) ───────────────────


def _measurement_vote(vwap_dev: float, orb_vol: float, buy_str: float) -> SpecialistVote:
    return SpecialistVote(
        engine_name="intraday_measurement", family_scores={}, votes=[], key_levels={},
        activation_conditions=[], risk_flags=[], allowed_playbooks=[],
        raw_factors={"vwap_dev_pct": vwap_dev, "orb_vol_ratio": orb_vol, "buy_strength_pct": buy_str},
    )


def test_s3_context_score_is_quality_scout_blend():
    """S3(prior-first 배선): context_score = 質(day/swing)·타이밍(scout) equal-weight 결합(각 횡단면 rank
    pct·available-mean). day raw·scout 둘 다 분산·N≥30 → 결합 발동 → context_score가 scout raw와 분리·
    [0,100] rank 스케일·정렬 단조."""
    cands = [_scored(f"S{i:02d}", 40.0 + i, [_measurement_vote(float(i), float(i), float(i))])
             for i in range(35)]
    ranked = rank(cands)
    # 결합 발동 → context_score가 scout raw와 분리(질 반영)·rank pct 스케일. (質이 정렬을 실제로 뒤집는
    # 검증은 s3b4/b5/b7 = scout zero-disp·質 분리 → U>S>D 순서. 여기 sorted-assert는 rank()가 항상
    # context 내림차순이라 tautological이므로 두지 않는다.)
    assert any(r.context_score != round(r.scored.classified.scout.scout_score, 2) for r in ranked)
    assert all(0.0 <= r.context_score <= 100.0 for r in ranked)


def test_s3_day_score_separates_from_scout():
    """S3: intraday raw 30+ 후보 → intraday_potential_score가 scout와 분리(횡단면 mid-rank)."""
    cands = [_scored(f"S{i:02d}", 50.0, [_measurement_vote(float(i), float(i), float(i))])
             for i in range(35)]
    ranked = rank(cands)
    day_scores = [r.intraday_potential_score for r in ranked]
    assert len(set(day_scores)) > 1                    # scout 동일(50)이나 day score는 raw mid-rank로 분리
    assert all(0.0 <= d <= 100.0 for d in day_scores)


def test_s3_swing_score_scout_fallback_no_swing_raw():
    """S3: swing raw(reversion family) 부재 후보 → 가용 family 0 → swing_context_score = scout fallback
    (intraday-only 후보는 connors/pullback raw가 없어 swing family score 없음)."""
    cands = [_scored(f"S{i:02d}", 50.0, [_measurement_vote(float(i), float(i), float(i))])
             for i in range(35)]
    ranked = rank(cands)
    for r in ranked:
        assert r.swing_context_score == round(r.scored.classified.scout.scout_score, 2)


def test_s3_sort_by_blended_context_reflects_quality():
    """S3(prior-first): 정렬 = context_score(質·타이밍 결합). day 質(35-i↓)이 scout(40+i↑)와 역상관 →
    결합 context가 scout raw와 달라 정렬이 scout 단독과 분리·context_score 단조."""
    cands = [_scored(f"S{i:02d}", 40.0 + i, [_measurement_vote(float(35 - i), 0.0, 0.0)])
             for i in range(35)]
    ranked = rank(cands)
    # 質(day)이 결합에 반영 → context_score가 scout raw와 다름(옛 scout-only 정렬 아님). rank()가 context
    # 내림차순을 보장하므로 sorted-assert는 tautological이라 제외 — 質의 정렬 뒤집기 실증은 s3b4/b5/b7.
    assert any(r.context_score != round(r.scored.classified.scout.scout_score, 2) for r in ranked)


def test_s3_below_min_obs_day_score_fallback():
    """S3: 후보 < 30 → normalize_batch None → day score scout fallback(honest)."""
    cands = [_scored(f"S{i}", 50.0, [_measurement_vote(float(i), float(i), float(i))])
             for i in range(10)]
    ranked = rank(cands)
    for r in ranked:
        assert r.intraday_potential_score == round(r.scored.classified.scout.scout_score, 2)


# ── S3b-2: swing reversion band 분리 (connors_rsi·박사토론 §10·drift-guard) ─────


def _swing_meas_vote(connors: float) -> SpecialistVote:
    # swing_measurement_vote(S3b-1) 동형 — connors_rsi raw만 담는 측정 전용 vote(votes=[]).
    return SpecialistVote(
        engine_name="swing_measurement", family_scores={}, votes=[], key_levels={},
        activation_conditions=[], risk_flags=[], allowed_playbooks=[],
        raw_factors={"connors_rsi": connors},
    )


def test_s3b_swing_reversion_band_separates_moderate_oversold():
    """S3b-2: connors_rsi moderate oversold[5,15) → swing_context_score=100(reversion sweet),
    scout(50)와 분리. context_score(정렬)·day score는 불변(connors_rsi ∉ DAY_PROFILE)."""
    cands = [_scored(f"S{i:02d}", 50.0, [_swing_meas_vote(10.0)]) for i in range(35)]
    ranked = rank(cands)
    for r in ranked:
        assert r.swing_context_score == 100.0           # moderate oversold = mean-reversion sweet
        assert r.context_score == 50.0                  # 정렬 키 불변(scout)
        assert r.intraday_potential_score == 50.0       # day = scout fallback(connors ∉ DAY_PROFILE)


def test_s3b_swing_reversion_band_absent_at_extremes():
    """S3b-2(S2 수정 2026-07-10): falling knife(connors<5)·non-oversold(>=15) → reversion band None
    (absent·"반전 셋업 아님") → reversion family 부재 → 다른 swing family도 없으면 swing_context_score =
    scout fallback. 돌파/모멘텀 리더가 "reversion 셋업 아니라서" 강등되지 않음(available-weight 규율)."""
    extreme = [_scored(f"E{i:02d}", 50.0, [_swing_meas_vote(3.0)]) for i in range(18)]
    high = [_scored(f"H{i:02d}", 50.0, [_swing_meas_vote(40.0)]) for i in range(17)]
    ranked = rank(extreme + high)
    for r in ranked:
        assert r.swing_context_score == 50.0            # reversion absent → swing family 전무 → scout fallback
        assert r.context_score == 50.0                  # 質·scout 동일(zero-disp) → scout fallback


def _disclosure_vote(tag: str) -> SpecialistVote:
    """DART 공시 태그 1개를 votes 로 부착(engine_votes 도달 → event family 도출)."""
    return SpecialistVote(
        engine_name="dart_disclosure", family_scores={}, votes=[tag], key_levels={},
        activation_conditions=[], risk_flags=[], allowed_playbooks=[],
    )


def test_disclosure_catalyst_boosts_swing_score():
    """prior-first(2026-07-14): DART 호재 공시(BUYBACK) → event family=100 → swing_context_score=100
    (scout 50 과 분리). 종전 태그 inert(랭킹 미소비) 해소. context_score(정렬)·day score는 불변
    (disclosure_catalyst_ord ∉ DAY_PROFILE·zero-disp 質)."""
    cands = [_scored(f"C{i:02d}", 50.0, [_disclosure_vote(TAG_DISCLOSURE_BUYBACK)]) for i in range(35)]
    ranked = rank(cands)
    for r in ranked:
        assert r.swing_context_score == 100.0           # 호재 촉매 present → event family sweet
        assert r.intraday_potential_score == 50.0       # day = scout fallback(catalyst ∉ DAY_PROFILE)


def test_disclosure_catalyst_absent_no_penalty():
    """호재 태그 부재 → event family absent(available-mean 제외·0 벌점 아님) → swing 다른 family도 없으면
    swing_context_score = scout fallback. 촉매 없는 후보가 event 축으로 강등되지 않음(available-weight 규율)."""
    cands = [_scored(f"N{i:02d}", 50.0, []) for i in range(35)]
    ranked = rank(cands)
    for r in ranked:
        assert r.swing_context_score == 50.0            # event absent → swing family 전무 → scout fallback


def test_news_velocity_boosts_swing_score():
    """prior-first(2026-07-14): 뉴스 velocity 급증 → event family=100 → swing_context_score=100.
    종전 진입권한(EVENT_CONTINUATION grant)만 부여하고 랭킹 미소비였던 것을 event 축으로 소비."""
    cands = [_scored(f"V{i:02d}", 50.0, [_disclosure_vote(TAG_NEWS_VELOCITY)]) for i in range(35)]
    ranked = rank(cands)
    for r in ranked:
        assert r.swing_context_score == 100.0
        assert r.intraday_potential_score == 50.0       # day = scout fallback(∉ DAY_PROFILE)


def test_theme_leader_boosts_swing_score():
    """prior-first(2026-07-14): 테마 대장주 → momentum family theme_leader_ord=100 → swing 반영.
    종전 SCREENER_THEME_LEADER cohort(trade-inert)만이던 것을 랭킹에 소비(강테마 선도주 프리미엄).
    단순 멤버(THEME_CLUSTER_MEMBER)는 미가점 — 리더만."""
    cands = [_scored(f"T{i:02d}", 50.0, [_disclosure_vote(THEME_LEADER_CANDIDATE)]) for i in range(35)]
    ranked = rank(cands)
    for r in ranked:
        assert r.swing_context_score == 100.0           # momentum family(theme_leader 단독) = 100


def test_s3b_connors_does_not_pollute_day_score():
    """S3b-2 축 분리 drift-guard: connors_rsi는 swing family 전용(DAY_PROFILE 미포함) → 같은 후보에
    connors raw를 추가해도 day score(intraday raw mid-rank)는 byte-동일. swing만 band로 분리."""
    intraday_only = [_scored(f"D{i:02d}", 50.0, [_measurement_vote(float(i), float(i), float(i))])
                     for i in range(35)]
    day_before = [r.intraday_potential_score for r in rank(intraday_only)]
    both = [_scored(f"D{i:02d}", 50.0,
                    [_measurement_vote(float(i), float(i), float(i)), _swing_meas_vote(10.0)])
            for i in range(35)]
    ranked_both = rank(both)
    day_after = [r.intraday_potential_score for r in ranked_both]
    assert day_before == day_after                      # connors가 day score 오염 안 함
    assert all(r.swing_context_score == 100.0 for r in ranked_both)  # swing은 band로 분리


# ── S3b-3: reversion family 2-level 합성 (connors + pullback·박사토론 §10/§156) ──


def _swing_raw_vote(**raw: float) -> SpecialistVote:
    # swing measurement vote(연결 무관) — 임의 swing raw factor를 직접 주입(밴드/합성 단위검증).
    return SpecialistVote(
        engine_name="swing_measurement", family_scores={}, votes=[], key_levels={},
        activation_conditions=[], risk_flags=[], allowed_playbooks=[], raw_factors=raw,
    )


def test_swing_quality_reliability_rewards_multi_family_confirmation():
    """표시 swing=100은 유지하되 랭킹 확신은 독립 family coverage에 비례해야 한다."""
    single = [
        _scored(f"S{i:02d}", 50.0, [_swing_raw_vote(connors_rsi=10.0)])
        for i in range(18)
    ]
    confirming_tags = (
        TAG_SUPPORT_ZONE_RECLAIM,
        TAG_FUND_QUALITY_STRONG,
        TAG_SUPPLY_STREAK,
        TAG_DISCLOSURE_BUYBACK,
    )
    multi = [
        _scored(
            f"M{i:02d}",
            50.0,
            [_swing_raw_vote(connors_rsi=10.0), *[_disclosure_vote(t) for t in confirming_tags]],
        )
        for i in range(17)
    ]
    ranked = rank(single + multi)
    by_symbol = {r.scored.classified.scout.symbol: r for r in ranked}
    assert all(r.swing_context_score == 100.0 for r in ranked)
    assert min(by_symbol[f"M{i:02d}"].context_score for i in range(17)) > max(
        by_symbol[f"S{i:02d}"].context_score for i in range(18)
    )


def test_s3b3_pullback_band_separates_in_zone():
    """S3b-3: pullback_ratio in [0.90,0.95] → reversion family=100(눌림 sweet)·scout(50) 분리.
    경계 0.95는 closed(detect_52w_high_pullback `ratio<=hi` 계약) → hi_inclusive로 100."""
    cands = [_scored(f"P{i:02d}", 50.0, [_swing_raw_vote(pullback_ratio=0.92)]) for i in range(18)]
    cands += [_scored(f"Q{i:02d}", 50.0, [_swing_raw_vote(pullback_ratio=0.95)]) for i in range(17)]
    for r in rank(cands):
        assert r.swing_context_score == 100.0           # in-zone(0.95 포함) = sweet
        assert r.context_score == 50.0                  # 정렬 불변


def test_s3b3_pullback_band_absent_out_of_zone():
    """S3b-3(S2 수정): pullback_ratio < 0.90(깊은 낙폭) 또는 > 0.95(고점 근접) → reversion band None
    (absent) → swing family 부재 → scout fallback(0 강등 아님)."""
    deep = [_scored(f"D{i:02d}", 50.0, [_swing_raw_vote(pullback_ratio=0.80)]) for i in range(18)]
    near = [_scored(f"N{i:02d}", 50.0, [_swing_raw_vote(pullback_ratio=0.99)]) for i in range(17)]
    for r in rank(deep + near):
        assert r.swing_context_score == 50.0            # reversion absent → scout fallback


def test_s3b3_reversion_family_within_mean_combines_connors_and_pullback():
    """S3b-3(S2 수정): connors와 pullback은 같은 reversion family → family 내 available-mean.
    connors sweet(band 100) + pullback out(band None·absent) → available-mean(100)=100(absent 제외·
    끌어내리지 않음)."""
    cands = [_scored(f"C{i:02d}", 50.0, [_swing_raw_vote(connors_rsi=10.0, pullback_ratio=0.80)])
             for i in range(35)]
    for r in rank(cands):
        assert r.swing_context_score == 100.0           # within-family available-mean(100·pullback absent 제외)
        assert r.context_score == 50.0


def test_s3b3_single_factor_no_coverage_regression():
    """S3b-3 회귀가드: family에 2 factor가 있어도 단일-factor 후보는 fallback되지 않는다(flat
    coverage 0.60 게이트가 단일을 떨어뜨리던 버그를 family available-mean이 제거). connors-only=100."""
    only_connors = [_scored(f"K{i:02d}", 50.0, [_swing_raw_vote(connors_rsi=10.0)]) for i in range(35)]
    for r in rank(only_connors):
        assert r.swing_context_score == 100.0           # 단일 connors여도 reversion family score 보존
    only_pullback = [_scored(f"U{i:02d}", 50.0, [_swing_raw_vote(pullback_ratio=0.92)])
                     for i in range(35)]
    for r in rank(only_pullback):
        assert r.swing_context_score == 100.0           # 단일 pullback도 보존


# ── S3b-4: trend_quality family (equal-step ordinal·§169) ────────────────────


def test_s3b4_trend_quality_ordinal_separates():
    """S3b-4: trend_state_ord 0/1/2 → trend_quality family 0/50/100(UPTREND>SIDEWAYS>DOWNTREND).
    scout 동일(50)→zero-disp→scout rank None → context_score = 質(swing) rank 단독(prior-first 배선) →
    質이 정렬 결정(UPTREND 상위·DOWNTREND 하위). DOWNTREND=0이되 후보 제거 아님(여전히 ranked)."""
    up = [_scored(f"U{i:02d}", 50.0, [_swing_raw_vote(trend_state_ord=2.0)]) for i in range(12)]
    side = [_scored(f"S{i:02d}", 50.0, [_swing_raw_vote(trend_state_ord=1.0)]) for i in range(12)]
    down = [_scored(f"D{i:02d}", 50.0, [_swing_raw_vote(trend_state_ord=0.0)]) for i in range(11)]
    by = {r.scored.classified.scout.symbol: r for r in rank(up + side + down)}
    assert by["U00"].swing_context_score == 100.0       # UPTREND
    assert by["S00"].swing_context_score == 50.0        # SIDEWAYS
    assert by["D00"].swing_context_score == 0.0         # DOWNTREND (제거 아님·점수만 0)
    # prior-first: 質(추세 성숙)이 정렬에 반영 — UPTREND cohort가 DOWNTREND보다 context_score 상위.
    assert by["U00"].context_score > by["S00"].context_score > by["D00"].context_score


def test_s3b4_reversion_and_trend_families_average():
    """S3b-4 family 간 평균: connors sweet(reversion 100) + DOWNTREND(trend_quality 0) →
    mean(100, 0)=50(reversion·trend_quality는 별 family·§156 available-family mean)."""
    cands = [_scored(f"C{i:02d}", 50.0, [_swing_raw_vote(connors_rsi=10.0, trend_state_ord=0.0)])
             for i in range(35)]
    for r in rank(cands):
        assert r.swing_context_score == 50.0
        assert r.context_score == 50.0


def test_s3b4_trend_quality_does_not_pollute_day():
    """S3b-4 축 분리 drift-guard: trend_state_ord ∉ DAY_PROFILE → day score byte-동일."""
    intraday_only = [_scored(f"D{i:02d}", 50.0, [_measurement_vote(float(i), float(i), float(i))])
                     for i in range(35)]
    day_before = [r.intraday_potential_score for r in rank(intraday_only)]
    both = [_scored(f"D{i:02d}", 50.0,
                    [_measurement_vote(float(i), float(i), float(i)),
                     _swing_raw_vote(trend_state_ord=2.0)])
            for i in range(35)]
    ranked_both = rank(both)
    assert day_before == [r.intraday_potential_score for r in ranked_both]
    assert all(r.swing_context_score == 100.0 for r in ranked_both)  # UPTREND → trend_quality 100


# ── S3b-5: support_structure family (SUPPORT_ZONE 태그 → equal-step ordinal·§169) ──


def _support_tag_vote(tag: str) -> SpecialistVote:
    # SUPPORT_ZONE_* cohort 태그를 votes로 emit(htf_support·_tag_value_cohorts 경로 모사 → engine_votes 도달).
    return SpecialistVote(engine_name="s", family_scores={}, votes=[tag], key_levels={},
                          activation_conditions=[], risk_flags=[], allowed_playbooks=[])


def test_s3b5_support_structure_ordinal_separates():
    """S3b-5: SUPPORT_ZONE_{BROKEN,HOLD,RECLAIM} → support_structure 0/50/100(equal-step·§169).
    RECLAIM(반전 진입)>HOLD(사수)>BROKEN(무효화). scout 동일→context_score=質 rank 단독(prior-first) →
    質이 정렬 결정. BROKEN=0이되 후보 제거 아님(점수만 0)."""
    recl = [_scored(f"R{i:02d}", 50.0, [_support_tag_vote(TAG_SUPPORT_ZONE_RECLAIM)]) for i in range(12)]
    hold = [_scored(f"H{i:02d}", 50.0, [_support_tag_vote(TAG_SUPPORT_ZONE_HOLD)]) for i in range(12)]
    brok = [_scored(f"B{i:02d}", 50.0, [_support_tag_vote(TAG_SUPPORT_ZONE_BROKEN)]) for i in range(11)]
    by = {r.scored.classified.scout.symbol: r for r in rank(recl + hold + brok)}
    assert by["R00"].swing_context_score == 100.0       # RECLAIM
    assert by["H00"].swing_context_score == 50.0        # HOLD
    assert by["B00"].swing_context_score == 0.0         # BROKEN (제거 아님·점수만 0)
    # prior-first: 質(지지 구조)이 정렬 반영 — RECLAIM cohort가 BROKEN보다 context_score 상위.
    assert by["R00"].context_score > by["H00"].context_score > by["B00"].context_score


def test_s3b5_support_and_reversion_family_average():
    """S3b-5 family 간 평균: connors sweet(reversion 100) + SUPPORT_ZONE_BROKEN(support 0) →
    mean(100, 0)=50(reversion·support_structure 별 family·§156 available-family mean)."""
    cands = [_scored(f"C{i:02d}", 50.0,
                     [_swing_raw_vote(connors_rsi=10.0), _support_tag_vote(TAG_SUPPORT_ZONE_BROKEN)])
             for i in range(35)]
    for r in rank(cands):
        assert r.swing_context_score == 50.0
        assert r.context_score == 50.0


def test_s3b5_support_tag_read_is_trade_inert():
    """S3b-5 trade-inert: support 태그는 READ만 — engine_votes에 그대로 보존·정렬 키(scout) 불변.
    §169 중복 금지(compute_support_zone_state 재호출 없이 기존 태그 도출)."""
    [r] = rank([_scored("X", 70.0, [_support_tag_vote(TAG_SUPPORT_ZONE_RECLAIM)])])
    assert "SUPPORT_ZONE_RECLAIM" in r.engine_votes      # 태그 보존(소실/중복 없음)
    assert r.context_score == 70.0                       # 정렬 키 불변
    assert r.swing_context_score == 100.0                # support_structure 분리


# ── S3b-6: value_quality family (piotroski/SUE coarse 태그 → 2-level ordinal·§171) ──


def test_s3b6_value_quality_coarse_separates():
    """S3b-6: FUND_QUALITY_STRONG/SUE_PREMIUM=100·WEAK/DRIFT=0(coarse binary·중간 f-score는 absent).
    같은 value_quality family라 두 sub-signal available-mean(STRONG+DRIFT=mean(100,0)=50)."""
    sp = rank([_scored("A", 50.0, [_cohort_vote([TAG_FUND_QUALITY_STRONG, TAG_SUE_PREMIUM])])])[0]
    assert sp.swing_context_score == 100.0               # mean(100,100)
    sd = rank([_scored("B", 50.0, [_cohort_vote([TAG_FUND_QUALITY_STRONG, TAG_SUE_DRIFT])])])[0]
    assert sd.swing_context_score == 50.0                # within-family mean(100,0)
    wk = rank([_scored("C", 50.0, [_cohort_vote([TAG_FUND_QUALITY_WEAK])])])[0]
    assert wk.swing_context_score == 0.0
    assert all(r.context_score == 50.0 for r in (sp, sd, wk))  # 정렬 불변


def test_s3b6_value_quality_separate_family_from_reversion():
    """S3b-6 family 간 평균: connors sweet(reversion 100) + WEAK fundamentals(value_quality 0) →
    mean(100, 0)=50(reversion·value_quality 별 family·§156 available-family mean)."""
    cands = [_scored(f"V{i:02d}", 50.0,
                     [_swing_raw_vote(connors_rsi=10.0), _cohort_vote([TAG_FUND_QUALITY_WEAK])])
             for i in range(35)]
    for r in rank(cands):
        assert r.swing_context_score == 50.0
        assert r.context_score == 50.0


def test_s3b6_no_fundamental_tag_value_quality_absent():
    """S3b-6: fundamentals 태그 부재(provider 미배선/중간 f-score) → value_quality family 부재 →
    swing은 다른 family로만(여기선 전무 → scout fallback). 0으로 끌어내리지 않음(absence≠0)."""
    cands = [_scored(f"N{i:02d}", 50.0, [_measurement_vote(float(i), float(i), float(i))])
             for i in range(35)]
    for r in rank(cands):
        assert r.swing_context_score == round(r.scored.classified.scout.scout_score, 2)  # fallback


# ── S3b-7: momentum family (rs_rating affine·BYPASS normalize·§167) ──────────


def test_s3b7_momentum_affine_separates():
    """S3b-7: rs_rating(1-99) → momentum family affine 0/50/100. scout 동일→context_score=質 rank 단독
    (prior-first) → 質이 정렬 결정(고 RS 상위)."""
    hi = [_scored(f"H{i:02d}", 50.0, [_swing_raw_vote(rs_rating=99.0)]) for i in range(12)]
    mid = [_scored(f"M{i:02d}", 50.0, [_swing_raw_vote(rs_rating=50.0)]) for i in range(12)]
    lo = [_scored(f"L{i:02d}", 50.0, [_swing_raw_vote(rs_rating=1.0)]) for i in range(11)]
    by = {r.scored.classified.scout.symbol: r for r in rank(hi + mid + lo)}
    assert by["H00"].swing_context_score == 100.0       # rating 99
    assert by["M00"].swing_context_score == 50.0        # rating 50 (mid-pack도 momentum 점수)
    assert by["L00"].swing_context_score == 0.0         # rating 1
    # prior-first: 質(상대강도)이 정렬 반영 — 고 RS cohort가 저 RS보다 context_score 상위.
    assert by["H00"].context_score > by["M00"].context_score > by["L00"].context_score


def test_s3b7_momentum_bypasses_normalize_with_small_n():
    """S3b-7 BYPASS drift-guard(owner #2): rs_rating은 이미 provider universe percentile이라 affine만
    적용(normalize_batch N>=30 게이트 미적용) → N=2여도 분리(scout fallback 아님·survivor-rank 아님)."""
    rs = rank([_scored("A", 50.0, [_swing_raw_vote(rs_rating=99.0)]),
               _scored("B", 50.0, [_swing_raw_vote(rs_rating=1.0)])])
    by = {r.scored.classified.scout.symbol: r for r in rs}
    assert by["A"].swing_context_score == 100.0         # N=2여도 affine(normalize라면 N<30→fallback 50)
    assert by["B"].swing_context_score == 0.0


def test_s3b7_momentum_separate_family_average():
    """S3b-7 family 간 평균: rating 99(momentum 100) + DOWNTREND(trend_quality 0) → mean(100,0)=50."""
    cands = [_scored(f"C{i:02d}", 50.0, [_swing_raw_vote(rs_rating=99.0, trend_state_ord=0.0)])
             for i in range(35)]
    for r in rank(cands):
        assert r.swing_context_score == 50.0
        assert r.context_score == 50.0


def test_s3b7_momentum_does_not_pollute_day():
    """S3b-7 축 분리: rs_rating ∉ DAY_PROFILE → day score byte-동일."""
    intraday_only = [_scored(f"D{i:02d}", 50.0, [_measurement_vote(float(i), float(i), float(i))])
                     for i in range(35)]
    day_before = [r.intraday_potential_score for r in rank(intraday_only)]
    both = [_scored(f"D{i:02d}", 50.0,
                    [_measurement_vote(float(i), float(i), float(i)), _swing_raw_vote(rs_rating=99.0)])
            for i in range(35)]
    ranked_both = rank(both)
    assert day_before == [r.intraday_potential_score for r in ranked_both]
    assert all(r.swing_context_score == 100.0 for r in ranked_both)  # rating 99 → momentum 100


# ── 전부 주입(owner 2026-07-12): flow family 신설 + momentum 확장(residual/dynamic/sector) ──


def _tagged_vote(*tags: str) -> SpecialistVote:
    """태그만 나르는 vote(flow enrich 동형) — ranker 태그→ordinal 도출 경로 검증용."""
    return SpecialistVote(
        engine_name="flow_enrich", family_scores={}, votes=list(tags), key_levels={},
        activation_conditions=[], risk_flags=[], allowed_playbooks=[],
    )


def test_flow_family_supply_tags_lift_swing_score():
    """수급 태그(streak+accel) → flow family=100 → swing_context_score 100(scout 50 분리).
    day 축은 무오염(flow ordinal ∉ DAY_PROFILE → intraday = scout fallback)."""
    cands = [
        _scored(f"F{i:02d}", 50.0,
                [_tagged_vote("SUPPLY_FOREIGN_INST_STREAK", "SUPPLY_ACCELERATING")])
        for i in range(35)
    ]
    for r in rank(cands):
        assert r.swing_context_score == 100.0   # flow family (100+100)/2
        assert r.intraday_potential_score == 50.0  # day 오염 없음
        assert r.context_score == 50.0             # zero-disp → scout fallback(정렬 불변)


def test_flow_family_bidirectional_short_and_member():
    """양방향 쌍: 숏커버/외국계 매집=100 vs 공매도급증/분산=0 — flow family 가 방향을 분리."""
    good = [_scored(f"G{i:02d}", 50.0,
                    [_tagged_vote("SHORT_COVER_CANDIDATE", "FOREIGN_MEMBER_ACCUMULATION")])
            for i in range(18)]
    bad = [_scored(f"B{i:02d}", 50.0,
                   [_tagged_vote("SHORT_SURGE_RISK", "FOREIGN_MEMBER_DISTRIBUTION")])
           for i in range(17)]
    ranked = {r.scored.classified.scout.symbol: r for r in rank(good + bad)}
    assert all(ranked[f"G{i:02d}"].swing_context_score == 100.0 for i in range(18))
    assert all(ranked[f"B{i:02d}"].swing_context_score == 0.0 for i in range(17))


def test_flow_tags_absent_no_penalty():
    """flow 태그 부재 = family absent(0 벌점 아님) — 다른 swing family 없으면 scout fallback 유지."""
    cands = [_scored(f"N{i:02d}", 50.0, []) for i in range(35)]
    for r in rank(cands):
        assert r.swing_context_score == 50.0


def test_momentum_family_blends_rs_and_residual():
    """momentum family available-mean: rs_rating 99(→100) + residual 1(→0) = 50 —
    단일 rating 독주가 아니라 다각 모멘텀 합성."""
    cands = [
        _scored(f"M{i:02d}", 50.0,
                [_swing_raw_vote(rs_rating=99.0, residual_mom_rating=1.0)])
        for i in range(35)
    ]
    for r in rank(cands):
        assert r.swing_context_score == 50.0


def test_momentum_family_sector_pctile_passthrough():
    """sector_rs_pctile(0-100·이미 섹터 universe percentile) = pass-through(재rank 금지) —
    dynamic rating 과 함께 momentum family available-mean."""
    cands = [
        _scored(f"K{i:02d}", 50.0,
                [_swing_raw_vote(sector_rs_pctile=100.0, dynamic_mom_rating=99.0)])
        for i in range(35)
    ]
    for r in rank(cands):
        assert r.swing_context_score == 100.0  # (100 + 100)/2


# --------------------------------------------------------------------------- #
# 5. 후보 결정론 등급 A/B/C (DK-18 S7(b)) — 표시·측정 전용, 랭킹 무영향
# --------------------------------------------------------------------------- #
import stockbot.shared.quant.candidate_grade as kernel_grade  # noqa: E402
import stockbot.strategies.ranking.candidate_ranker as cr  # noqa: E402
from stockbot.shared.contracts.candidate_schema import (  # noqa: E402
    GRADE_BASIS_UNMEASURED_PRIOR,
    CandidateGrade,
    GradeMeasurementContract,
)
from stockbot.shared.quant.candidate_grade import (  # noqa: E402
    GRADE_AXES,
    GRADE_AXIS_CANDIDATE_TYPES,
    GRADE_AXIS_LEADERSHIP,
    GRADE_AXIS_PLAYBOOK_SCORE,
    GRADE_AXIS_SCREENER_HIT,
    GRADE_AXIS_SUPPORT_CONFLUENCE,
)
from stockbot.strategies.ranking.candidate_ranker import compute_candidate_grade  # noqa: E402
from stockbot.strategies.ranking.screeners import SCREENER_SEPA_STAGE2  # noqa: E402
from stockbot.strategies.signals.enrich.momentum import TAG_COUNTER_TREND_LEADER  # noqa: E402

_RATED = frozenset({"rs_rating"})


def test_grade_axes_vocabulary_is_closed():
    """산출되는 축 이름은 전부 GRADE_AXES 안이어야 한다(자유문자열 드리프트 차단)."""
    for kw in ({"support_zone_count": 3}, {"support_zone_count": None}):
        for keys in (_RATED, frozenset()):
            g = compute_candidate_grade(
                [SCREENER_SEPA_STAGE2, TAG_RS_LEADER], ["A", "B", "C"],
                raw_factor_keys=keys, playbook_score=None, **kw,
            )
            assert set(g.axes_hit) | set(g.axes_missing) <= set(GRADE_AXES)
            assert not set(g.axes_hit) & set(g.axes_missing)   # 한 축이 양쪽에 못 든다


def test_grade_three_way_split_by_axis_count():
    a = compute_candidate_grade(
        [SCREENER_SEPA_STAGE2, TAG_RS_LEADER], ["A", "B", "C"],
        support_zone_count=3, raw_factor_keys=_RATED, playbook_score=100.0,
    )
    assert a.grade == "A" and len(a.axes_hit) == 5 and a.axes_missing == ()
    b = compute_candidate_grade(
        [SCREENER_SEPA_STAGE2], ["A", "B", "C"], support_zone_count=1, raw_factor_keys=_RATED,
        playbook_score=None,
    )
    assert b.grade == "B"
    assert set(b.axes_hit) == {GRADE_AXIS_SCREENER_HIT, GRADE_AXIS_CANDIDATE_TYPES}
    c = compute_candidate_grade(
        [], ["A"], support_zone_count=0, raw_factor_keys=_RATED, playbook_score=None,
    )
    assert c.grade == "C" and c.axes_hit == ()
    assert c.basis == GRADE_BASIS_UNMEASURED_PRIOR


def test_grade_missing_axis_is_excluded_not_scored_zero():
    """결측 축은 axes_missing 으로 남고 hit 로도 0점으로도 세지 않는다(원칙 D)."""
    g = compute_candidate_grade(
        [SCREENER_SEPA_STAGE2], ["A", "B", "C"],
        support_zone_count=None,        # 지지 zone 자체 부재 = 못 쟀다
        raw_factor_keys=frozenset(),    # 횡단면 rating 부재(오늘의 RS 공백) = 못 쟀다
        playbook_score=None,            # 채점 가능한 playbook 부재 = 못 쟀다(STR-17)
    )
    assert g.grade == "B"
    assert set(g.axes_missing) == {
        GRADE_AXIS_SUPPORT_CONFLUENCE, GRADE_AXIS_LEADERSHIP, GRADE_AXIS_PLAYBOOK_SCORE,
    }
    assert GRADE_AXIS_SUPPORT_CONFLUENCE not in g.axes_hit
    # count=1 은 "측정된 낮은 밀집"이라 결측이 아니다 — 둘을 구분한다.
    g1 = compute_candidate_grade(
        [SCREENER_SEPA_STAGE2], ["A", "B", "C"], support_zone_count=1,
        raw_factor_keys=frozenset(), playbook_score=None,
    )
    assert GRADE_AXIS_SUPPORT_CONFLUENCE not in g1.axes_missing
    assert GRADE_AXIS_SUPPORT_CONFLUENCE not in g1.axes_hit


def test_leadership_axis_counts_counter_trend_leader():
    """역행 강도 리더도 리더십 축을 채운다(RS 단독 축이 아니다)."""
    g = compute_candidate_grade(
        [TAG_COUNTER_TREND_LEADER], ["A"], support_zone_count=0,
        raw_factor_keys=frozenset({"residual_mom_rating"}), playbook_score=None,
    )
    assert GRADE_AXIS_LEADERSHIP in g.axes_hit
    # rating 은 있는데 리더가 아니면 결측이 아니라 **미적중**이다.
    g2 = compute_candidate_grade(
        [], ["A"], support_zone_count=0, raw_factor_keys=frozenset({"residual_mom_rating"}),
        playbook_score=None,
    )
    assert GRADE_AXIS_LEADERSHIP not in g2.axes_hit
    assert GRADE_AXIS_LEADERSHIP not in g2.axes_missing


def test_grade_cutoffs_are_env_tunable_and_cannot_invert(monkeypatch):
    monkeypatch.setenv("CANDIDATE_GRADE_A_MIN_AXES", "2")
    g = compute_candidate_grade(
        [SCREENER_SEPA_STAGE2], ["A", "B", "C"], support_zone_count=0, raw_factor_keys=_RATED,
        playbook_score=None,
    )
    assert g.grade == "A"                       # 컷 완화 → 2축이 A
    monkeypatch.setenv("CANDIDATE_GRADE_A_MIN_AXES", "3")
    monkeypatch.setenv("CANDIDATE_GRADE_B_MIN_AXES", "9")   # B 컷 > A 컷 = 등급 역전 시도
    assert kernel_grade.grade_cutoffs() == (3, 3)        # 구조적으로 봉쇄
    # 설정했는데 무효면 **fail-loud** — 조용히 prior 로 되돌리면 "재교정했다고 믿는 컷"과
    # "실제로 쓰인 컷"이 갈린다(표기 ≠ 상태).
    for bad in ("0", "-1", "x"):
        monkeypatch.setenv("CANDIDATE_GRADE_A_MIN_AXES", bad)
        with pytest.raises(ValueError, match="CANDIDATE_GRADE_A_MIN_AXES"):
            kernel_grade.grade_cutoffs()
    monkeypatch.setenv("CANDIDATE_GRADE_A_MIN_AXES", "")  # 빈 값 = 미설정 = prior
    assert kernel_grade.grade_cutoffs()[0] == 3


def test_measurement_contract_is_frozen_into_the_candidate():
    """등급마다 사전 등록 판정 계약이 같이 실린다(사후 지표 갈아타기 차단)."""
    g = compute_candidate_grade(
        [], ["A"], support_zone_count=0, raw_factor_keys=_RATED, playbook_score=None,
    )
    mc = g.measurement_contract
    assert (mc.metric, mc.horizon_days, mc.basis) == ("rank_ic_spearman", 21, "NEXT_OPEN_TO_CLOSE")
    assert (mc.observation_unit, mc.min_observations, mc.min_abs_t) == ("MONTH", 12, 2.0)
    assert g.to_dict()["measurement_contract"] == mc.to_dict()


def test_candidate_grade_does_not_affect_ranking():
    """뮤테이션 락: 등급 산출기를 바꿔도 rank/scores/allowed_playbooks 가 byte-identical."""
    def _fields(ranked):
        return [
            (
                r.scored.classified.scout.symbol, r.rank, r.context_score,
                r.intraday_potential_score, r.swing_context_score,
                tuple(r.allowed_playbooks), tuple(r.engine_votes),
                tuple(sorted(r.key_levels.items())), tuple(r.activation_conditions),
                r.scan_strategy, r.scan_strategies, r.entry_strategy,
            )
            for r in ranked
        ]

    def _batch():
        vote = SpecialistVote(
            engine_name="t", family_scores={}, votes=[TAG_RS_LEADER, TAG_SUPPLY_STREAK],
            key_levels={"support": 95.0}, activation_conditions=[], risk_flags=[],
            allowed_playbooks=[],
        )
        return [_scored(f"S{i}", 50.0 + i, [vote]) for i in range(6)]

    before = rank(_batch())
    baseline = _fields(before)
    assert {r.candidate_grade.grade for r in before} <= {"A", "B", "C"}

    real = cr.compute_candidate_grade
    try:
        cr.compute_candidate_grade = lambda *a, **k: CandidateGrade(
            grade="A", axes_hit=("MUTATED",), axes_missing=("MUTATED",),
            basis=GRADE_BASIS_UNMEASURED_PRIOR,
            measurement_contract=GradeMeasurementContract(horizon_days=999),
        )
        after = rank(_batch())
    finally:
        cr.compute_candidate_grade = real
    assert _fields(after) == baseline
    assert all(r.candidate_grade.grade == "A" for r in after)   # 뮤테이션이 실제로 먹었다


def test_grade_is_stamped_through_the_ranker():
    vote = SpecialistVote(
        engine_name="t", family_scores={}, votes=[TAG_RS_LEADER],
        key_levels={}, activation_conditions=[], risk_flags=[], allowed_playbooks=[],
    )
    [r] = rank([_scored("X", 70.0, [vote])])
    g = r.candidate_grade
    assert g is not None and g.grade in {"A", "B", "C"}
    # RS rating raw 가 없는 후보 = 리더십 축 결측(오늘 실제 상태와 같은 모양).
    assert GRADE_AXIS_LEADERSHIP in g.axes_missing
