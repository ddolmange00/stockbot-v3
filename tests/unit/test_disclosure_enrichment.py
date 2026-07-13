"""DART 부정공시 soft-tag enrichment (T6d)."""
from __future__ import annotations

from trade.strategy.signals.enrich import (
    TAG_DISCLOSURE_BLOCK_RISK,
    TAG_DISCLOSURE_CLEAR,
    TAG_DISCLOSURE_WARN_RISK,
    disclosure_vote,
    enrich_disclosure,
)
from trade.strategy.signals.enrich.fundamentals import (
    TAG_DISCLOSURE_BONUS,
    TAG_DISCLOSURE_BUYBACK,
    TAG_DISCLOSURE_CONTRACT,
)
from trade.strategy.signals.fundamentals.dart_disclosure import (
    DisclosureRecord,
    assess_recent_disclosures,
)


def _assess(report_nm: str, as_of: str = "20260605"):
    return assess_recent_disclosures([DisclosureRecord(report_nm, rcept_dt=as_of)], as_of=as_of)


def test_block_disclosure_emits_block_tag():
    v = disclosure_vote(_assess("주요사항보고서(횡령ㆍ배임혐의발생)"))
    assert v is not None
    assert v.votes == [TAG_DISCLOSURE_BLOCK_RISK]
    assert v.family_scores == {}        # soft tag: 랭킹 무영향
    # P0-3: block 등급만 risk_flags 운반(ranker 병합 → RiskEngine DISCLOSURE_RISK hard block)
    assert v.risk_flags == ["disclosure_block"]
    assert v.engine_name == "dart_disclosure"


def test_warn_disclosure_emits_warn_tag():
    v = disclosure_vote(_assess("유상증자결정"))
    assert v is not None
    assert v.votes == [TAG_DISCLOSURE_WARN_RISK]
    assert v.risk_flags == []   # warn 등급은 tag-only(무접촉) — risk_flags 미운반


def test_clear_disclosure_carries_no_risk_flags():
    v = disclosure_vote(_assess("단일판매ㆍ공급계약체결"))
    assert v is not None
    assert v.risk_flags == []


def test_neutral_disclosure_is_clear():
    # deep-review 2026-06-11: 평가됨+부정공시 없음 → DISCLOSURE_CLEAR(provenance), None(미평가) 아님
    assert disclosure_vote(_assess("정기주주총회결과")).votes == [TAG_DISCLOSURE_CLEAR]


# ── I1 호재 태그(best_positive 표면화·평가 evidence 태그는 유지) ─────────────────────
def test_positive_disclosure_emits_contract_tag_plus_clear():
    v = disclosure_vote(_assess("단일판매ㆍ공급계약체결"))
    assert v.votes == [TAG_DISCLOSURE_CLEAR, TAG_DISCLOSURE_CONTRACT]  # 평가 evidence + 호재
    assert v.family_scores == {} and v.risk_flags == []               # measure-then-weight·비차단


def test_buyback_and_bonus_tags():
    assert disclosure_vote(_assess("주요사항보고서(자기주식취득결정)")).votes == [
        TAG_DISCLOSURE_CLEAR, TAG_DISCLOSURE_BUYBACK]
    assert disclosure_vote(_assess("주요사항보고서(무상증자결정)")).votes == [
        TAG_DISCLOSURE_CLEAR, TAG_DISCLOSURE_BONUS]


def test_buyback_termination_no_positive_tag():
    # ★latent 오탐: 신탁 해지(매집 종료)는 호재 태그 미부착.
    assert disclosure_vote(_assess("주요사항보고서(자기주식취득신탁계약해지결정)")).votes == [TAG_DISCLOSURE_CLEAR]


def test_positive_tag_coexists_with_warn():
    # 악재(유증 warn) + 호재(자사주) 동시 → warn 태그 + 호재 태그 병기.
    a = assess_recent_disclosures([
        DisclosureRecord("유상증자결정", "20260605"),
        DisclosureRecord("주요사항보고서(자기주식취득결정)", "20260605"),
    ], as_of="20260605")
    v = disclosure_vote(a)
    assert v.votes == [TAG_DISCLOSURE_WARN_RISK, TAG_DISCLOSURE_BUYBACK]


def test_none_assessment_is_none():
    # assessment None(미평가/데이터 부재) → None(omit) — 평가됨+깨끗(CLEAR)과 구분
    assert disclosure_vote(None) is None


def test_reversed_disclosure_is_clear():
    # "거래정지 해제"(호재)는 중화 → 부정 태그 없음 = 평가됨+깨끗 → CLEAR
    assert disclosure_vote(_assess("매매거래정지 해제 안내")).votes == [TAG_DISCLOSURE_CLEAR]


class _FakeDisclosureProvider:
    def __init__(self, assessment):
        self._a = assessment

    def get_disclosure_risk(self, symbol):
        return self._a


def test_enrich_with_provider_attaches_tag():
    a = _assess("상장폐지 사유 발생")
    votes = enrich_disclosure("005930", disclosure_provider=_FakeDisclosureProvider(a))
    assert len(votes) == 1
    assert votes[0].votes == [TAG_DISCLOSURE_BLOCK_RISK]
    assert votes[0].risk_flags == ["disclosure_block"]


def test_enrich_no_provider_is_empty():
    assert enrich_disclosure("005930") == []


def test_enrich_provider_returns_none_is_empty():
    # 매핑/조회 실패(None) → omit(honest)
    assert enrich_disclosure("005930", disclosure_provider=_FakeDisclosureProvider(None)) == []
