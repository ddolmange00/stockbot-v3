"""2단 전략 라벨 도출(trade/strategy/labels.py) — 우선순위 분기표 전수 + enum 예약 + 스키마 왕복 + 실배선.

D3-1·D3-3(flow_V2/strategy/README.md §4). 1차 = scan_strategy(SCREENER_* > specialist DETECTED > candidate_type),
2차 = entry_strategy(v0 archetype 근사·SL1b 매트릭스 교체). trade-inert 표시 메타(랭킹/진입 무영향).
"""
from __future__ import annotations

import copy

import pytest

from stockbot.shared.contracts.candidate_schema import (
    SCHEMA_VERSION,
    CandidateSchemaError,
    parse_candidate_file,
)
from stockbot.shared.contracts.scanner_models import SpecialistVote
from stockbot.strategies.labels import (
    ENTRY_STRATEGY_LABELS,
    EntryStrategyLabel,
    derive_entry_strategy_v0,
    derive_scan_strategy,
)
from stockbot.strategies.ranking.candidate_ranker import rank
from stockbot.strategies.ranking.screeners import (
    SCREENER_MEGA_MULTIDAY,
    SCREENER_SEPA_STAGE2,
    SCREENER_SWING_QUALITY,
)
from tests.unit.test_ranking_honesty import _scored

# SWING_QUALITY 6 조건 태그(전부 present = SCREENER_SWING_QUALITY 매칭·test_screeners 와 동일 어휘).
_SWING_QUALITY_6 = [
    "STOCK_TREND_UPTREND",
    "LEVEL_CONFLUENCE_2",
    "VOLUME_DRYUP_PULLBACK_DETECTED",
    "FUND_QUALITY_STRONG",
    "REVERSAL_CANDLE_CONFIRMED",
    "RS_LEADER",
]


# --------------------------------------------------------------------------- #
# 1차 도출 — 우선순위 분기표 전수 (① cohort > ② specialist DETECTED > ③ candidate_type)
# --------------------------------------------------------------------------- #
class TestDeriveScanStrategy:
    def test_single_cohort_is_primary(self):
        # derive 는 태그를 READ 만 한다(cohort 재계산 없음) — cohort 태그를 직접 주입.
        primary, all_s = derive_scan_strategy([SCREENER_SWING_QUALITY], ["SWING_PULLBACK"])
        assert primary == SCREENER_SWING_QUALITY
        # cohort 존재 → coarse candidate_type 은 배제(검색식이 더 명시).
        assert all_s == (SCREENER_SWING_QUALITY,)

    def test_multiple_cohorts_tie_break_by_screener_tags_order(self):
        # MEGA_MULTIDAY 매칭 후보는 SEPA_STAGE2 도 동반(포함관계) → SCREENER_TAGS 순으로 결정론 primary.
        votes = {"TREND_TEMPLATE_PASS", "RS_LEADER", "SCREENER_SEPA_STAGE2", "SCREENER_MEGA_MULTIDAY"}
        # 직접 cohort 태그를 주입(compute 재현 없이 우선순위 로직만 검증). SCREENER_TAGS 순 = SWING_QUALITY,
        # SEPA_STAGE2, MEGA_MULTIDAY … → SEPA 가 MEGA 보다 앞.
        primary, all_s = derive_scan_strategy(votes, ["SWING_TREND"])
        assert primary == SCREENER_SEPA_STAGE2
        assert all_s == (SCREENER_SEPA_STAGE2, SCREENER_MEGA_MULTIDAY)

    def test_cohort_wins_over_specialist_but_both_in_tuple(self):
        # cohort + specialist DETECTED 태그 동시 → primary=cohort, tuple=(cohort, playbook).
        primary, all_s = derive_scan_strategy(
            [SCREENER_SWING_QUALITY, "VCP_DETECTED"], ["SWING_BREAKOUT"]
        )
        assert primary == SCREENER_SWING_QUALITY
        assert all_s == (SCREENER_SWING_QUALITY, "SWING_BREAKOUT")

    def test_specialist_detected_maps_to_playbook_when_no_cohort(self):
        primary, all_s = derive_scan_strategy(["VCP_DETECTED"], ["SWING_BREAKOUT"])
        assert primary == "SWING_BREAKOUT"
        assert all_s == ("SWING_BREAKOUT",)

    def test_multiple_specialist_tags_ordered_by_playbook_order(self):
        # VWAP reclaim(intraday) 은 PLAYBOOK_ORDER 상 SWING_BREAKOUT 보다 앞 → 결정론 primary.
        primary, all_s = derive_scan_strategy(
            ["VCP_DETECTED", "INTRADAY_VWAP_RECLAIM"], ["SWING_BREAKOUT"]
        )
        assert primary == "INTRADAY_VWAP_RECLAIM"
        assert all_s == ("INTRADAY_VWAP_RECLAIM", "SWING_BREAKOUT")

    def test_same_playbook_multiple_tags_dedup_once(self):
        # 두 태그가 같은 playbook(SWING_BREAKOUT)을 grant → tuple 에 1회만.
        primary, all_s = derive_scan_strategy(
            ["VCP_DETECTED", "MOMENTUM_52W_BREAKOUT_DETECTED"], ["SWING_TREND"]
        )
        assert primary == "SWING_BREAKOUT"
        assert all_s == ("SWING_BREAKOUT",)

    def test_unmapped_tag_ignored_falls_to_candidate_type(self):
        primary, all_s = derive_scan_strategy(["SOME_RANDOM_TAG"], ["SWING_PULLBACK"])
        assert primary == "SWING_PULLBACK"
        assert all_s == ("SWING_PULLBACK",)

    def test_candidate_type_fallback_when_no_cohort_or_specialist(self):
        primary, all_s = derive_scan_strategy([], ["INTRADAY_ORB", "SWING_BREAKOUT"])
        assert primary == "INTRADAY_ORB"  # [0]
        assert all_s == ("INTRADAY_ORB",)

    def test_empty_everything_is_none(self):
        assert derive_scan_strategy([], []) == (None, ())

    def test_deterministic_across_iteration_order(self):
        # set 입력 순서 무관 결정론(내부 sorted PLAYBOOK_ORDER 키).
        a = derive_scan_strategy(["INTRADAY_VWAP_RECLAIM", "VCP_DETECTED"], ["SWING_TREND"])
        b = derive_scan_strategy(["VCP_DETECTED", "INTRADAY_VWAP_RECLAIM"], ["SWING_TREND"])
        assert a == b

    def test_input_not_mutated(self):
        votes = ["VCP_DETECTED", "INTRADAY_VWAP_RECLAIM"]
        types = ["SWING_BREAKOUT"]
        votes_copy, types_copy = list(votes), list(types)
        derive_scan_strategy(votes, types)
        assert votes == votes_copy and types == types_copy


# --------------------------------------------------------------------------- #
# 2차 도출 v0 — archetype 근사 + playbook override + 예약 라벨 미발급
# --------------------------------------------------------------------------- #
class TestDeriveEntryStrategyV0:
    def test_breakout_archetype(self):
        assert derive_entry_strategy_v0(["SWING_BREAKOUT"]) == EntryStrategyLabel.BREAKOUT_WAIT.value

    def test_reclaim_archetype(self):
        assert (
            derive_entry_strategy_v0(["INTRADAY_VWAP_RECLAIM"])
            == EntryStrategyLabel.VWAP_RECLAIM_WAIT.value
        )

    def test_pullback_archetype(self):
        assert derive_entry_strategy_v0(["SWING_PULLBACK_BUY"]) == EntryStrategyLabel.SUPPORT_WAIT.value

    def test_retest_override(self):
        assert (
            derive_entry_strategy_v0(["INTRADAY_PULLBACK_RETEST"])
            == EntryStrategyLabel.RETEST_WAIT.value
        )

    def test_reversal_confirm_override(self):
        assert (
            derive_entry_strategy_v0(["VALUE_PULLBACK_BUY"])
            == EntryStrategyLabel.REVERSAL_CONFIRM_WAIT.value
        )

    def test_primary_is_first_playbook(self):
        # allowed_playbooks[0] = ranker canonical primary. override 우선.
        assert (
            derive_entry_strategy_v0(["INTRADAY_PULLBACK_RETEST", "SWING_BREAKOUT"])
            == EntryStrategyLabel.RETEST_WAIT.value
        )

    def test_empty_is_none(self):
        assert derive_entry_strategy_v0([]) is None

    def test_unregistered_playbook_is_none(self):
        assert derive_entry_strategy_v0(["NOT_A_PLAYBOOK"]) is None

    def test_v0_never_emits_reserved_or_immediate_labels(self):
        from stockbot.shared.contracts.candidate_schema import PLAYBOOK_ORDER

        emitted = {derive_entry_strategy_v0([pb]) for pb in PLAYBOOK_ORDER}
        assert EntryStrategyLabel.IMMEDIATE.value not in emitted
        assert EntryStrategyLabel.TRENDLINE_WAIT.value not in emitted


class TestEntryStrategyLabelVocabulary:
    def test_reserved_trendline_in_enum(self):
        assert EntryStrategyLabel.TRENDLINE_WAIT.value == "TRENDLINE_WAIT"

    def test_vocabulary_frozenset_covers_all_members(self):
        assert {label.value for label in EntryStrategyLabel} == ENTRY_STRATEGY_LABELS
        assert len(ENTRY_STRATEGY_LABELS) == 7


# --------------------------------------------------------------------------- #
# 스키마 — 신 필드 직렬화 왕복 + 구 파일(필드 부재) 하위호환 로드
# --------------------------------------------------------------------------- #
_SAMPLE: dict = {
    "schema_version": SCHEMA_VERSION,
    "trading_date": "2026-05-29",
    "market": "KR",
    "scan_mode": "PREMARKET",
    "created_at_utc": "2026-05-29T08:30:00+00:00",
    "expires_at": "2026-05-29T20:00:00+00:00",
    "data_quality": {"status": "OK", "provider": "test", "stale_symbols": []},
    "candidates": [
        {
            "symbol": "005930",
            "rank": 1,
            "context_score": 70.0,
            "intraday_potential_score": 70.0,
            "swing_context_score": 70.0,
            "candidate_types": ["SWING_BREAKOUT"],
            "engine_family_scores": {},
            "allowed_playbooks": ["SWING_BREAKOUT"],
            "key_levels": {},
            "activation_required": [],
            "risk_flags": [],
            "engine_votes": [],
        }
    ],
}


def _sample() -> dict:
    return copy.deepcopy(_SAMPLE)


class TestSchemaLabelFields:
    def test_old_file_absent_labels_default_and_byte_identical(self):
        # 구파일(라벨 키 없음) → scan_strategy None·scan_strategies ()·entry_strategy None.
        cf = parse_candidate_file(_sample())
        item = cf.candidates[0]
        assert item.scan_strategy is None
        assert item.scan_strategies == ()
        assert item.entry_strategy is None
        # to_dict 에 라벨 키 미출현(byte-동일).
        d = item.to_dict()
        assert "scan_strategy" not in d
        assert "scan_strategies" not in d
        assert "entry_strategy" not in d

    def test_roundtrip_with_labels(self):
        raw = _sample()
        raw["candidates"][0]["scan_strategy"] = SCREENER_SWING_QUALITY
        raw["candidates"][0]["scan_strategies"] = [SCREENER_SWING_QUALITY, "SWING_BREAKOUT"]
        raw["candidates"][0]["entry_strategy"] = EntryStrategyLabel.BREAKOUT_WAIT.value
        cf = parse_candidate_file(raw)
        item = cf.candidates[0]
        assert item.scan_strategy == SCREENER_SWING_QUALITY
        assert item.scan_strategies == (SCREENER_SWING_QUALITY, "SWING_BREAKOUT")
        assert item.entry_strategy == "BREAKOUT_WAIT"
        # 왕복 to_dict → parse 동일.
        reparsed = parse_candidate_file(cf.to_dict()).candidates[0]
        assert reparsed.scan_strategy == item.scan_strategy
        assert reparsed.scan_strategies == item.scan_strategies
        assert reparsed.entry_strategy == item.entry_strategy

    def test_invalid_scan_strategy_type_fail_loud(self):
        raw = _sample()
        raw["candidates"][0]["scan_strategy"] = 123
        with pytest.raises(CandidateSchemaError):
            parse_candidate_file(raw)

    def test_invalid_scan_strategies_not_list_fail_loud(self):
        raw = _sample()
        raw["candidates"][0]["scan_strategies"] = "SWING_BREAKOUT"
        with pytest.raises(CandidateSchemaError):
            parse_candidate_file(raw)

    def test_invalid_scan_strategies_non_string_member_fail_loud(self):
        raw = _sample()
        raw["candidates"][0]["scan_strategies"] = ["SWING_BREAKOUT", 7]
        with pytest.raises(CandidateSchemaError):
            parse_candidate_file(raw)

    def test_invalid_entry_strategy_type_fail_loud(self):
        raw = _sample()
        raw["candidates"][0]["entry_strategy"] = ["BREAKOUT_WAIT"]
        with pytest.raises(CandidateSchemaError):
            parse_candidate_file(raw)


# --------------------------------------------------------------------------- #
# 실배선 — ranker 가 라벨을 채우고 점수/정렬은 불변(trade-inert)
# --------------------------------------------------------------------------- #
def _vote(votes: list[str], allowed_playbooks: list[str]) -> SpecialistVote:
    return SpecialistVote(
        engine_name="t", family_scores={}, votes=votes, key_levels={},
        activation_conditions=[], risk_flags=[], allowed_playbooks=allowed_playbooks,
    )


class TestRankerLabelWiring:
    def test_vote_only_candidate_fills_candidate_type_fallback(self):
        # cohort/specialist grant 태그·playbook 없음 → scan_strategy=candidate_types[0]("INTRADAY_MOMENTUM"·
        # _scored 고정). SL1b: 2차 라벨은 매트릭스가 candidate_type coarse 행으로도 resolve(종전 v0 는 None) —
        # INTRADAY_MOMENTUM = 모멘텀 추격(BREAKOUT) → BREAKOUT_WAIT(scan-strategy 조건부·부여 0).
        [r] = rank([_scored("X", 70.0, [_vote(["STUB"], [])])])
        assert r.scan_strategy == "INTRADAY_MOMENTUM"
        assert r.scan_strategies == ("INTRADAY_MOMENTUM",)
        assert r.entry_strategy == EntryStrategyLabel.BREAKOUT_WAIT.value
        assert r.allowed_playbooks == []  # candidate_type fallback 은 부여 0(reconstruction 전용)

    def test_cohort_candidate_primary_is_screener(self):
        [r] = rank([_scored("X", 70.0, [_vote(list(_SWING_QUALITY_6), [])])])
        assert r.scan_strategy == SCREENER_SWING_QUALITY

    def test_playbook_primary_fills_entry_strategy_from_tag(self):
        # SL1b: 진입권한은 grant-trigger 태그 재구성(어댑터 stamp 폐기)으로 부여 → primary 스캔 전략이
        # playbook(SWING_BREAKOUT)이면 매트릭스가 그 playbook 행의 2차 라벨(BREAKOUT_WAIT)을 resolve.
        [r] = rank([_scored("X", 70.0, [_vote(["MOMENTUM_52W_BREAKOUT_DETECTED"], [])])])
        assert r.allowed_playbooks == ["SWING_BREAKOUT"]  # 태그 재구성 부여(byte-identical)
        assert r.scan_strategy == "SWING_BREAKOUT"
        assert r.entry_strategy == EntryStrategyLabel.BREAKOUT_WAIT.value

    def test_labels_are_trade_inert_separate_from_votes(self):
        # 라벨은 별도 필드(표시·매트릭스 키 전용) — 점수/votes 채널을 오염시키지 않는다.
        [r] = rank([_scored("X", 70.0, [_vote(list(_SWING_QUALITY_6), ["SWING_BREAKOUT"])])])
        # SL1b: primary 스캔 전략 = SCREENER_SWING_QUALITY(cohort 우선) → 매트릭스가 그 행의 2차 라벨
        # SUPPORT_WAIT 을 resolve(scan-strategy 조건부·종전 v0 는 allowed_playbooks[0] 기반이라 BREAKOUT_WAIT).
        assert r.entry_strategy == EntryStrategyLabel.SUPPORT_WAIT.value
        assert r.entry_strategy not in r.engine_votes
        # cohort 태그(=1차 라벨)는 측정축이라 votes 에도 독립적으로 존재(이중 목적: 측정 + provenance).
        assert r.scan_strategy == SCREENER_SWING_QUALITY
        assert SCREENER_SWING_QUALITY in r.engine_votes
        # 점수 3필드는 pipeline 이 산출(라벨 무관·유한).
        import math

        for v in (r.context_score, r.intraday_potential_score, r.swing_context_score):
            assert math.isfinite(v)

    def test_sort_order_unaffected_by_labels(self):
        # 두 후보(scout desc) 정렬은 라벨과 무관.
        ranked = rank([
            _scored("LOW", 40.0, [_vote(["STUB"], [])]),
            _scored("HIGH", 90.0, [_vote(list(_SWING_QUALITY_6), ["SWING_BREAKOUT"])]),
        ])
        assert [r.scored.classified.scout.symbol for r in ranked] == ["HIGH", "LOW"]
        assert ranked[0].rank == 1 and ranked[1].rank == 2
