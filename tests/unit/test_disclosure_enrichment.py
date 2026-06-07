"""DART 부정공시 soft-tag enrichment (T6d, measure-then-weight)."""
from __future__ import annotations

from v3_discord.scanner.dart_disclosure import DisclosureRecord, assess_recent_disclosures
from v3_discord.scanner.signal_enrichment import (
    TAG_DISCLOSURE_BLOCK_RISK,
    TAG_DISCLOSURE_WARN_RISK,
    disclosure_vote,
    enrich_disclosure,
)


def _assess(report_nm: str, as_of: str = "20260605"):
    return assess_recent_disclosures([DisclosureRecord(report_nm, rcept_dt=as_of)], as_of=as_of)


def test_block_disclosure_emits_block_tag():
    v = disclosure_vote(_assess("주요사항보고서(횡령ㆍ배임혐의발생)"))
    assert v is not None
    assert v.votes == [TAG_DISCLOSURE_BLOCK_RISK]
    assert v.family_scores == {}        # measure-then-weight: 랭킹 무영향
    assert v.risk_flags == []
    assert v.engine_name == "dart_disclosure"


def test_warn_disclosure_emits_warn_tag():
    v = disclosure_vote(_assess("유상증자결정"))
    assert v is not None
    assert v.votes == [TAG_DISCLOSURE_WARN_RISK]


def test_neutral_or_positive_disclosure_is_none():
    assert disclosure_vote(_assess("단일판매ㆍ공급계약체결")) is None   # 호재
    assert disclosure_vote(_assess("정기주주총회결과")) is None          # 무매칭 neutral


def test_none_assessment_is_none():
    assert disclosure_vote(None) is None


def test_reversed_disclosure_not_tagged():
    # "거래정지 해제"(호재)는 dart_disclosure가 중화 → 부정 태그 없음
    assert disclosure_vote(_assess("매매거래정지 해제 안내")) is None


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


def test_enrich_no_provider_is_empty():
    assert enrich_disclosure("005930") == []


def test_enrich_provider_returns_none_is_empty():
    # 매핑/조회 실패(None) → omit(honest)
    assert enrich_disclosure("005930", disclosure_provider=_FakeDisclosureProvider(None)) == []
