"""스캔→진입 정합 매트릭스 (trade/strategy/matrix.py) — 행 전수·드리프트 가드·lookup 결정론 +
어댑터 stamp 폐기 후 진입권한 부여 동등성/확대 diff (SL1b · D3-2·D3-3).

핵심 계약:
  · 매트릭스가 전 스캔 전략 어휘(playbook 10 + SCREENER 10 + candidate_type 8)를 커버(누락 시 fallback 침묵).
  · playbook 행 = identity 부여(grant SSOT), SCREENER/candidate_type 행 = 부여 0.
  · 어댑터 stamp 폐기 후 랭커 allowed_playbooks 는 vote 태그 재구성으로 부여 = 종전 어댑터 stamp 와
    **byte-identical**(reconstruction == adapter stamp, per-tag test_grant_reconstruction 박제) → 확대 0.
  · 유일한 의도된 거동 변경 = entry_strategy(2차 라벨) 이 scan-strategy 조건부(trade-inert 표시).
"""
from __future__ import annotations

from trade.shared.contracts.candidate_schema import (
    CANDIDATE_TYPES,
    PLAYBOOK_ORDER,
    PLAYBOOKS,
)
from trade.shared.contracts.scanner_models import (
    BarData,
    ClassifiedCandidate,
    ScoredCandidate,
    ScoutResult,
    SpecialistVote,
)
from trade.shared.contracts.strategy_catalog import (
    derive_engine_producer_playbooks,
    derive_grant_trigger_map,
    derive_ranker_granted_playbooks,
)
from trade.strategy.labels import (
    ENTRY_STRATEGY_LABELS,
    EntryStrategyLabel,
    derive_entry_strategy_v0,
)
from trade.strategy.matrix import (
    LEVEL_TFS,
    SCAN_ENTRY_MATRIX,
    LevelTF,
    granted_playbooks,
    resolve_entry_strategy,
    resolve_row,
)
from trade.strategy.ranking.candidate_ranker import rank
from trade.strategy.ranking.screeners import (
    SCREENER_CLOSE_BET_WHIPLASH,
    SCREENER_DAY_SCALP_VOLATILITY,
    SCREENER_EARNINGS_SURPRISE_DRIFT,
    SCREENER_PULLBACK_MOMENTUM_LEADER,
    SCREENER_SUPPLY_LEADER,
    SCREENER_SWING_QUALITY,
    SCREENER_TAGS,
)
from trade.strategy.strategy_spec import _ARCHETYPES, _STOP_SOURCES

_GRANT_TRIGGER_MAP = derive_grant_trigger_map()
# 각 engine-producer playbook 의 대표 grant-trigger 태그(어댑터가 DETECTED 시 emit).
_TAG_FOR_PB = {pb: tags[0] for pb, tags in _GRANT_TRIGGER_MAP.items()}
# SWING_QUALITY 6조건(test_screeners 어휘) — VOLUME_DRYUP_PULLBACK_DETECTED 가 SWING_PULLBACK_BUY grant.
_SWING_QUALITY_6 = [
    "STOCK_TREND_UPTREND", "LEVEL_CONFLUENCE_2", "VOLUME_DRYUP_PULLBACK_DETECTED",
    "FUND_QUALITY_STRONG", "REVERSAL_CANDLE_CONFIRMED", "RS_LEADER",
]


def _scored(symbol: str, votes: list[str], candidate_types: list[str]) -> ScoredCandidate:
    bar = BarData(symbol=symbol, trading_date="2026-06-01", open=100.0, high=101.0, low=99.0,
                  close=100.0, volume=1000, market_cap_krw=2e11, avg_volume_20=1000.0,
                  atr_14=2.0, rvol=8.0)
    scout = ScoutResult(symbol=symbol, bar=bar, scout_score=50.0,
                        rvol_score=50.0, level_proximity_score=50.0)
    classified = ClassifiedCandidate(scout=scout, candidate_types=candidate_types)
    # SL1b: allowed_playbooks 는 이제 랭커가 무시(태그 재구성으로 부여) — vote 는 태그만 싣는다.
    vote = SpecialistVote(engine_name="t", family_scores={}, votes=votes, key_levels={},
                          activation_conditions=[], risk_flags=[], allowed_playbooks=[])
    return ScoredCandidate(classified=classified, specialist_votes=[vote])


def _reconstruct(votes: list[str]) -> list[str]:
    """어댑터 stamp 가 부여했을 engine-producer playbook (grant_trigger_map · byte-faithful proxy)."""
    vs = set(votes)
    order = {pb: i for i, pb in enumerate(PLAYBOOK_ORDER)}
    grants = [pb for pb, tt in _GRANT_TRIGGER_MAP.items() if any(t in vs for t in tt)]
    return sorted(grants, key=lambda p: order[p])


# --------------------------------------------------------------------------- #
# 매트릭스 구조·어휘 커버 (분기표 전수)
# --------------------------------------------------------------------------- #
def test_every_playbook_has_identity_grant_row() -> None:
    """전 playbook 이 행을 가지며 부여 = identity(그 playbook 자신) — grant SSOT."""
    for pb in PLAYBOOK_ORDER:
        assert pb in SCAN_ENTRY_MATRIX, f"playbook {pb} missing matrix row"
        assert SCAN_ENTRY_MATRIX[pb].granted_playbooks == (pb,)


def test_every_screener_tag_has_row_and_grants_nothing() -> None:
    """전 SCREENER_* cohort 가 행을 가지며 부여 0(provenance — 밑 엔진 태그가 reconstruction 으로 부여)."""
    for tag in SCREENER_TAGS:
        assert tag in SCAN_ENTRY_MATRIX, f"screener {tag} missing matrix row"
        assert SCAN_ENTRY_MATRIX[tag].granted_playbooks == ()


def test_every_candidate_type_has_row() -> None:
    """전 candidate_type 이 행을 가진다(fallback provenance). 동명 충돌 키는 playbook 행이 겸한다."""
    for ct in CANDIDATE_TYPES:
        assert ct in SCAN_ENTRY_MATRIX, f"candidate_type {ct} missing matrix row"
        if ct not in PLAYBOOKS:  # 동명 충돌 키(INTRADAY_ORB·SWING_BREAKOUT) 제외 = 부여 0
            assert SCAN_ENTRY_MATRIX[ct].granted_playbooks == ()


def test_all_row_fields_in_vocabulary() -> None:
    """전 행 필드가 어휘 무결(import 가드 이중 확인·미래 결합 J)."""
    for key, row in SCAN_ENTRY_MATRIX.items():
        assert row.entry_strategy in ENTRY_STRATEGY_LABELS, key
        assert row.level_tf in LEVEL_TFS, key
        assert row.fallback_archetype in _ARCHETYPES, key
        assert row.stop_source is None or row.stop_source in _STOP_SOURCES, key
        assert set(row.granted_playbooks) <= PLAYBOOKS, key
        assert isinstance(row.trigger_intent, str) and row.trigger_intent, key


def test_grant_ssot_matches_catalog_producers() -> None:
    """매트릭스 playbook 행 부여 union == strategy_catalog 전 playbook(엔진+랭커 producer) — 이원화 방지."""
    all_granted = {g for pb in PLAYBOOK_ORDER for g in SCAN_ENTRY_MATRIX[pb].granted_playbooks}
    assert all_granted == PLAYBOOKS
    assert derive_engine_producer_playbooks() | derive_ranker_granted_playbooks() == PLAYBOOKS


# --------------------------------------------------------------------------- #
# 시드값 (research §2 D3-2 — 돌파류=BREAKOUT_WAIT·resistance / SWING_QUALITY=SUPPORT_WAIT·support)
# --------------------------------------------------------------------------- #
_SCREENER_PULLBACK_ROWS = {
    SCREENER_SWING_QUALITY, SCREENER_PULLBACK_MOMENTUM_LEADER,
    # 배치2: 수급 매집·PEAD = 완만 지속 축 → 눌림 대기(SUPPORT_WAIT·PULLBACK·support).
    SCREENER_SUPPLY_LEADER, SCREENER_EARNINGS_SURPRISE_DRIFT,
}
# DAY_SCALP(단타 변동성) = 즉시 진입 성격 → entry_strategy=IMMEDIATE(archetype/stop 은 돌파류와 동형 BREAKOUT·resistance).
_SCREENER_IMMEDIATE_ROWS = {SCREENER_DAY_SCALP_VOLATILITY}
# CLOSE_BET_WHIPLASH(종가배팅) = 즉시 진입(IMMEDIATE)이되 기하는 저점 리클레임 → RECLAIM·support(별도 검증).
_SCREENER_RECLAIM_ROWS = {SCREENER_CLOSE_BET_WHIPLASH}


def test_screener_breakout_rows_are_breakout_wait() -> None:
    for tag in SCREENER_TAGS:
        if (tag in _SCREENER_PULLBACK_ROWS or tag in _SCREENER_IMMEDIATE_ROWS
                or tag in _SCREENER_RECLAIM_ROWS):
            continue  # 눌림류(SUPPORT_WAIT)·즉시돌파류(IMMEDIATE·BREAKOUT)·리클레임류(RECLAIM) — 별도 검증
        row = SCAN_ENTRY_MATRIX[tag]
        assert row.entry_strategy == EntryStrategyLabel.BREAKOUT_WAIT.value
        assert row.fallback_archetype == "BREAKOUT"
        assert row.stop_source == "resistance"


def test_screener_immediate_rows_are_immediate() -> None:
    # DAY_SCALP_VOLATILITY(단타) = IMMEDIATE(실재 라벨·B-1 LOOSE 트랙)·BREAKOUT·resistance(모멘텀 정합).
    for tag in _SCREENER_IMMEDIATE_ROWS:
        row = SCAN_ENTRY_MATRIX[tag]
        assert row.entry_strategy == EntryStrategyLabel.IMMEDIATE.value
        assert row.fallback_archetype == "BREAKOUT"
        assert row.stop_source == "resistance"


def test_screener_reclaim_rows_are_immediate_reclaim() -> None:
    # CLOSE_BET_WHIPLASH(종가배팅) = IMMEDIATE(종가 단일가 매수, 대기 없음)이되 기하는 저점 리클레임 →
    # RECLAIM(S02 vwap 리클레임 동형)·support(되돌린 당일 저점 재이탈 = 논지 무효화).
    for tag in _SCREENER_RECLAIM_ROWS:
        row = SCAN_ENTRY_MATRIX[tag]
        assert row.entry_strategy == EntryStrategyLabel.IMMEDIATE.value
        assert row.fallback_archetype == "RECLAIM"
        assert row.stop_source == "support"


def test_screener_pullback_rows_are_support_wait() -> None:
    # SWING_QUALITY(우량 스윙 풀백) + PULLBACK_MOMENTUM_LEADER(donsan 급등일-되돌림) 둘 다 눌림류 = SUPPORT_WAIT.
    for tag in _SCREENER_PULLBACK_ROWS:
        row = SCAN_ENTRY_MATRIX[tag]
        assert row.entry_strategy == EntryStrategyLabel.SUPPORT_WAIT.value
        assert row.fallback_archetype == "PULLBACK"
        assert row.stop_source == "support"


def test_playbook_rows_match_derive_entry_strategy_v0() -> None:
    """playbook 행의 2차 라벨은 derive_entry_strategy_v0([pb]) 파생 = playbook-primary 후보 불변(byte-identical)."""
    for pb in PLAYBOOK_ORDER:
        assert SCAN_ENTRY_MATRIX[pb].entry_strategy == derive_entry_strategy_v0([pb])


# --------------------------------------------------------------------------- #
# lookup 결정론
# --------------------------------------------------------------------------- #
def test_resolve_entry_strategy_none_and_unknown() -> None:
    assert resolve_entry_strategy(None) is None
    assert resolve_entry_strategy("NOT_A_SCAN_STRATEGY") is None
    assert resolve_row("NOPE") is None
    assert granted_playbooks("NOPE") == ()


def test_resolve_is_deterministic() -> None:
    for _ in range(3):
        assert resolve_entry_strategy("SWING_BREAKOUT") == EntryStrategyLabel.BREAKOUT_WAIT.value
        assert granted_playbooks("SWING_BREAKOUT") == ("SWING_BREAKOUT",)
        assert granted_playbooks(SCREENER_SWING_QUALITY) == ()


def test_level_tf_intraday_vs_daily() -> None:
    assert SCAN_ENTRY_MATRIX["INTRADAY_ORB"].level_tf == LevelTF.INTRADAY.value
    assert SCAN_ENTRY_MATRIX["SWING_BREAKOUT"].level_tf == LevelTF.DAILY.value


# --------------------------------------------------------------------------- #
# ③ 교체 동등성/확대 diff — 어댑터 stamp 폐기 후 부여가 종전과 byte-identical (확대 0)
# --------------------------------------------------------------------------- #
def test_engine_grant_is_byte_identical_to_reconstruction() -> None:
    """단일/복수 engine 태그 후보의 랭커 allowed_playbooks == 어댑터 stamp 가 부여했을 것(reconstruction)."""
    cases = [
        (["MOMENTUM_52W_BREAKOUT_DETECTED"], ["INTRADAY_MOMENTUM"]),
        (["VCP_DETECTED", "OVERSOLD_REVERSAL_DETECTED"], ["SWING_BREAKOUT"]),
        (["VOLUME_MONEY_SURGE_DETECTED"], ["SWING_TREND"]),
        (["GAPDOWN_RECLAIM_DETECTED"], ["GAP_FOLLOW"]),
        (["SYM_TRIANGLE_BREAKOUT_UP"], ["SWING_BREAKOUT"]),
        (["SYM_TRIANGLE_DETECTED"], ["SWING_BREAKOUT"]),  # DETECTED 단독은 미부여(방향 중립)
    ]
    for votes, ctypes in cases:
        [r] = rank([_scored("X", votes, ctypes)])
        assert r.allowed_playbooks == _reconstruct(votes), (
            f"votes={votes}: {r.allowed_playbooks} != {_reconstruct(votes)}")


def test_no_grant_expansion_from_screener_or_candidate_type() -> None:
    """SCREENER/candidate_type provenance 는 진입권한을 확대하지 않는다 — 부여는 오직 engine 태그 재구성.
    (owner STOP §7: 부여 대량 변경 방지 — 확대 0 이 verbatim 승계의 증명)."""
    # SCREENER 매칭(6조건)이나 부여는 밑 엔진 태그(VOLUME_DRYUP_PULLBACK_DETECTED→SWING_PULLBACK_BUY)만.
    [r] = rank([_scored("Q", list(_SWING_QUALITY_6), ["SWING_PULLBACK"])])
    assert r.scan_strategy == SCREENER_SWING_QUALITY          # 1차 = cohort
    assert r.allowed_playbooks == ["SWING_PULLBACK_BUY"]      # 밑 엔진 태그만 부여(SCREENER 추가 부여 0)
    # grant-트리거 아닌 태그만 → 부여 0(candidate_type fallback 이 부여로 새지 않음)
    [r2] = rank([_scored("V", ["SOME_MEASUREMENT_TAG"], ["SWING_BREAKOUT"])])
    assert r2.allowed_playbooks == []                        # candidate_type SWING_BREAKOUT 이 부여 안 함


def test_grant_diff_ratio_over_representative_batch() -> None:
    """대표 배치 전수 — 랭커 부여 vs reconstruction 동일 비율(확대/축소 0). §7 STOP(>30% 변경) 방어."""
    batch = [
        (["MOMENTUM_52W_BREAKOUT_DETECTED"], ["INTRADAY_MOMENTUM"]),
        (["VCP_DETECTED"], ["SWING_BREAKOUT"]),
        (["CUP_HANDLE_DETECTED"], ["SWING_BREAKOUT"]),
        (["OVERSOLD_REVERSAL_DETECTED"], ["SWING_PULLBACK"]),
        (["PULLBACK_52W_DETECTED"], ["SWING_PULLBACK"]),
        (["VOLUME_MONEY_SURGE_DETECTED"], ["SWING_TREND"]),
        (["GAPDOWN_RECLAIM_DETECTED"], ["GAP_FOLLOW"]),
        (["RECTANGLE_NEAR_BREAKOUT"], ["SWING_BREAKOUT"]),
        (list(_SWING_QUALITY_6), ["SWING_PULLBACK"]),
        (["STUB_ONLY"], ["INTRADAY_MOMENTUM"]),
        (["POCKET_PIVOT_DETECTED"], ["SWING_TREND"]),      # vote-only 엔진(부여 0) — 확대 없음 증명
        (["GAP_UP_CONTINUATION_DETECTED"], ["EVENT_DRIVEN"]),  # 형상만(cross-vote 자격 미충족) → 부여 0
    ]
    total = len(batch)
    identical = 0
    expansions: list[tuple] = []
    for votes, ctypes in batch:
        [r] = rank([_scored("X", votes, ctypes)])
        expected = _reconstruct(votes)
        if r.allowed_playbooks == expected:
            identical += 1
        else:
            expansions.append((votes, r.allowed_playbooks, expected))
    assert not expansions, f"unintended grant diff: {expansions}"
    assert identical == total                     # 100% 동일 = verbatim 승계(확대 0·§7 STOP 여유)


def test_entry_strategy_label_is_scan_conditional() -> None:
    """유일한 의도된 거동 변경 = 2차 라벨이 primary 스캔 전략 조건부(trade-inert 표시). SCREENER cohort 후보는
    밑 playbook 이 무엇이든 cohort 행의 라벨을 받는다(owner '일률 적용 금지'의 조건부 배선)."""
    # SWING_QUALITY cohort(밑 태그 = SWING_PULLBACK_BUY grant) → 라벨은 cohort 행 SUPPORT_WAIT.
    [r] = rank([_scored("Q", list(_SWING_QUALITY_6), ["SWING_PULLBACK"])])
    assert r.entry_strategy == EntryStrategyLabel.SUPPORT_WAIT.value
    # 순수 돌파 태그(SCREENER 없음) → primary = SWING_BREAKOUT playbook → BREAKOUT_WAIT.
    [rb] = rank([_scored("B", ["MOMENTUM_52W_BREAKOUT_DETECTED"], ["SWING_BREAKOUT"])])
    assert rb.scan_strategy == "SWING_BREAKOUT"
    assert rb.entry_strategy == EntryStrategyLabel.BREAKOUT_WAIT.value


def test_playbook_levels_pair_with_reconstructed_grant() -> None:
    """playbook_levels 짝은 부여된 playbook 과 그 vote 의 레벨을 결정론적으로 짝짓는다(어댑터 stamp 폐기 후에도)."""
    bar = BarData(symbol="X", trading_date="2026-06-01", open=100.0, high=101.0, low=99.0,
                  close=100.0, volume=1000, market_cap_krw=2e11, avg_volume_20=1000.0,
                  atr_14=2.0, rvol=8.0)
    scout = ScoutResult(symbol="X", bar=bar, scout_score=70.0, rvol_score=70.0,
                        level_proximity_score=70.0)
    classified = ClassifiedCandidate(scout=scout, candidate_types=["SWING_PULLBACK"])
    v = SpecialistVote(engine_name="momentum_breakout_engine", family_scores={},
                       votes=["MOMENTUM_52W_BREAKOUT_DETECTED"], key_levels={"resistance": 205.0},
                       activation_conditions=[], risk_flags=[], allowed_playbooks=[])
    [r] = rank([ScoredCandidate(classified=classified, specialist_votes=[v])])
    assert r.playbook_levels["SWING_BREAKOUT"]["resistance"] == 205.0
