"""DART 공시 severity 분류 (T6/AB-0004)."""
from __future__ import annotations

import pytest
from trade.strategy.signals.fundamentals.dart_disclosure import (
    DartSeverityParams,
    DisclosureRecord,
    assess_recent_disclosures,
    classify_disclosure,
)


def test_audit_rejection_is_most_severe_block():
    c = classify_disclosure("외부감사인의 감사의견 거절")
    assert c.category == "audit_rejection"
    assert c.severity == -100
    assert c.block_entry is True


def test_embezzlement_blocks():
    c = classify_disclosure("전직 임원 횡령·배임 혐의 발생")
    assert c.category == "embezzlement"
    assert c.severity == -95
    assert c.block_entry is True


def test_delisting_blocks():
    assert classify_disclosure("상장폐지 사유 발생").block_entry is True
    assert classify_disclosure("관리종목지정").category == "delisting"


def test_trading_halt_blocks():
    c = classify_disclosure("매매거래정지 안내")
    assert c.category == "trading_halt"
    assert c.severity == -75
    assert c.block_entry is True


def test_rights_issue_warns_not_block():
    c = classify_disclosure("유상증자결정")
    assert c.severity == -40
    assert c.warn is True
    assert c.block_entry is False    # -40 > -70 block threshold


def test_positive_disclosure_not_negative():
    c = classify_disclosure("자기주식취득결정")
    assert c.severity > 0
    assert c.block_entry is False and c.warn is False


def test_neutral_when_no_keyword():
    c = classify_disclosure("정기주주총회 소집 결의")
    assert c.category == "neutral"
    assert c.severity == 0
    assert c.block_entry is False


def test_empty_report_is_neutral():
    assert classify_disclosure("").category == "neutral"
    assert classify_disclosure(None).category == "neutral"  # type: ignore[arg-type]


def test_multi_match_picks_most_negative():
    # contains both 유상증자(-40) and 횡령(-95) → primary = 횡령(more negative).
    c = classify_disclosure("유상증자 및 대표이사 횡령 관련 공시")
    assert c.category == "embezzlement"
    assert c.severity == -95


def test_assess_blocks_on_worst():
    records = [
        DisclosureRecord("정기주주총회 소집"),       # neutral
        DisclosureRecord("자기주식취득결정"),         # positive
        DisclosureRecord("상장폐지 사유 발생"),       # -90 block
    ]
    a = assess_recent_disclosures(records)
    assert a.block_entry is True
    assert a.min_severity == -90
    assert a.n_filings == 3
    assert a.worst is not None and a.worst.category == "delisting"
    assert "delisting" in a.categories


def test_assess_empty_is_not_block():
    a = assess_recent_disclosures([])
    assert a.block_entry is False
    assert a.min_severity == 0
    assert a.n_filings == 0
    assert a.worst is None


def test_assess_all_neutral_no_worst():
    a = assess_recent_disclosures([DisclosureRecord("정기주주총회 소집")])
    assert a.block_entry is False
    assert a.worst is None            # no negative disclosure → worst None


# ---- Codex: polarity reversal + recency ----


def test_trading_halt_LIFTED_not_blocked():
    # "거래정지 해제" (halt LIFTED = good news) must NOT hard-block (the KR-naming hazard).
    c = classify_disclosure("매매거래정지 해제 안내")
    assert c.reversed_polarity is True
    assert c.block_entry is False
    assert c.category == "reversed"


def test_delisting_is_non_reversible_conservative_block():
    # 상폐는 _NON_REVERSIBLE — 표제 역전어("해소")로 중화 금지(Codex 종합감사 MAJOR, fail-OPEN 차단).
    # "상장폐지 사유 해소"는 호재처럼 보이나, 표제 수준으론 "이의신청 취소"(악재)와 구별 불가 →
    # 안전 하드필터는 보수적으로 차단(회복 중인 상폐 후보 1개 건너뛰기 << 진짜 상폐 진입).
    c = classify_disclosure("상장폐지 사유 해소 확인")
    assert c.block_entry is True
    assert c.reversed_polarity is False
    assert c.category == "delisting"


def test_embezzlement_complaint_withdrawal_still_blocks():
    # "고소 취소"(형사고소 철회)는 횡령·배임 사실을 되돌리지 않는다 → 차단 유지(fail-OPEN 차단).
    c = classify_disclosure("주요사항보고서(횡령ㆍ배임 혐의발생 및 고소 취소)")
    assert c.block_entry is True
    assert c.reversed_polarity is False
    assert c.category == "embezzlement"


def test_delisting_objection_withdrawal_still_blocks():
    # "이의신청 취소"는 상폐 가능성을 오히려 높인다 → 절대 중화 금지.
    c = classify_disclosure("상장폐지 관련 이의신청 취소")
    assert c.block_entry is True
    assert c.reversed_polarity is False


def test_correction_of_genuine_negative_still_blocks():
    # 정정(correction) of a negative is NOT a reversal (Codex 2nd round 2026-06-08):
    # amending an embezzlement/audit-rejection filing does not undo the event. An entry
    # hard-filter must still block. (V2's reactive cancel-on-정정 was an *exit* nuance.)
    c = classify_disclosure("(정정)감사의견 거절")
    assert c.block_entry is True
    assert c.reversed_polarity is False
    assert c.category == "audit_rejection"


def test_correction_of_a_reversal_still_neutralized():
    # A genuine reversal is still neutralized even when filed as a correction, because the
    # actual reversal term ("해제"/"거래재개") — not "정정" — carries the polarity flip.
    c = classify_disclosure("(정정)매매거래정지 해제 안내")
    assert c.reversed_polarity is True
    assert c.block_entry is False


def test_withdrawal_not_blocked():
    c = classify_disclosure("유상증자결정 철회")
    assert c.reversed_polarity is True
    assert c.warn is False


def test_genuine_halt_still_blocks_without_reversal():
    c = classify_disclosure("매매거래정지 발생")
    assert c.block_entry is True
    assert c.reversed_polarity is False


def test_recency_filter_excludes_stale():
    records = [DisclosureRecord("상장폐지 사유 발생", rcept_dt="20260101")]  # ~5 months before as_of
    # within window (default 90d) from a near date → blocks
    assert assess_recent_disclosures(records, as_of="20260115").block_entry is True
    # stale beyond 90d from as_of → excluded → no block
    assert assess_recent_disclosures(records, as_of="20260601").block_entry is False


def test_recency_no_as_of_keeps_all():
    # without as_of, fetcher is assumed to have windowed → all records assessed.
    records = [DisclosureRecord("상장폐지 사유 발생", rcept_dt="20200101")]
    assert assess_recent_disclosures(records).block_entry is True


def test_recency_unparseable_date_kept():
    records = [DisclosureRecord("상장폐지 사유 발생", rcept_dt="")]
    assert assess_recent_disclosures(records, as_of="20260601").block_entry is True


def test_params_validation():
    with pytest.raises(ValueError):
        DartSeverityParams(block_threshold=-40, warn_threshold=-70)  # block must be <= warn
    with pytest.raises(ValueError):
        DartSeverityParams(warn_threshold=10)  # must be <= 0


def test_custom_threshold():
    # stricter block at -50 → rights issue (-40) still not blocked, capital reduction (-50) blocked.
    strict = DartSeverityParams(block_threshold=-50, warn_threshold=-30)
    assert classify_disclosure("감자결정", strict).block_entry is True   # -50 <= -50
    assert classify_disclosure("유상증자", strict).block_entry is False  # -40 > -50


# ── iter6 신규 카테고리 (실 DART report_nm 검증·2026-07 probe) ──────────────────

def test_dilutive_bond_cb_issuance_warns():
    # 실 report_nm: "주요사항보고서(전환사채권발행결정)" — CB 발행=희석/오버행(rights_issue 동류 warn).
    c = classify_disclosure("주요사항보고서(전환사채권발행결정)")
    assert c.category == "dilutive_bond"
    assert c.warn is True and c.block_entry is False


def test_cb_buyback_not_matched_as_dilutive():
    # ⚠️ CB 만기전취득/재매각(=바이백, 비희석)은 "전환사채" 포함해도 dilutive_bond 오탐 금지
    # (실 report_nm: "주요사항보고서(자기전환사채만기전취득결정)"). "발행결정" suffix 한정이라 미매칭.
    c = classify_disclosure("주요사항보고서(자기전환사채만기전취득결정)")
    assert c.category != "dilutive_bond"


def test_unfaithful_disclosure_warns():
    # 실 report_nm: "불성실공시법인지정예고" — 공시 신뢰성 훼손 → warn.
    c = classify_disclosure("불성실공시법인지정예고")
    assert c.category == "unfaithful_disclosure"
    assert c.warn is True and c.block_entry is False


def test_unfaithful_designation_lifted_is_reversed():
    # "불성실공시법인지정 해제"(list 제외=호재) → 역전 중화(가역 카테고리).
    c = classify_disclosure("불성실공시법인지정 해제")
    assert c.reversed_polarity is True and c.warn is False


def test_inquiry_is_reference_not_warn():
    # 실 report_nm: "조회공시요구(현저한시황변동)" — 방향불명 참고(자동 청산 안 함).
    c = classify_disclosure("조회공시요구(현저한시황변동)")
    assert c.category == "inquiry"
    assert c.warn is False and c.block_entry is False


def test_litigation_is_reference():
    # 실 report_nm: "소송등의판결ㆍ결정" — 방향/규모 불명 참고.
    c = classify_disclosure("소송등의판결ㆍ결정")
    assert c.category == "litigation"
    assert c.warn is False and c.block_entry is False


def test_delisting_dominates_injunction_keyword():
    # "가처분"(litigation -30) 과 "상장폐지"(delisting -90) 동시 → 최부정(delisting) 우선·차단 유지.
    c = classify_disclosure("상장폐지결정 등 효력정지 가처분 신청 기각")
    assert c.category == "delisting" and c.block_entry is True


# ── I1 호재(best_positive) + 호재 negation 가드 (실 DART report_nm·2026-07 probe) ──────

def test_treasury_acquire_is_positive_best():
    c = classify_disclosure("주요사항보고서(자기주식취득결정)")
    assert c.category == "treasury_acquire" and c.severity == 30
    a = assess_recent_disclosures([DisclosureRecord("주요사항보고서(자기주식취득결정)", "20260710")], as_of="20260710")
    assert a.best_positive is not None and a.best_positive.category == "treasury_acquire"
    assert a.max_severity == 30 and a.block_entry is False


def test_buyback_trust_start_stays_positive():
    # "자기주식취득신탁계약체결결정"(신탁 체결=매집 시작) → 호재 유지("체결"은 negation 아님).
    c = classify_disclosure("주요사항보고서(자기주식취득신탁계약체결결정)")
    assert c.category == "treasury_acquire" and c.severity == 30


def test_buyback_trust_termination_is_neutralized():
    # ★latent 오탐 해결: "자기주식취득신탁계약해지결정"(신탁 해지=매집 종료)은 +30 아님 → 중화.
    c = classify_disclosure("주요사항보고서(자기주식취득신탁계약해지결정)")
    assert c.reversed_polarity is True and c.severity == 0
    a = assess_recent_disclosures([DisclosureRecord("주요사항보고서(자기주식취득신탁계약해지결정)", "20260710")], as_of="20260710")
    assert a.best_positive is None and a.max_severity == 0


def test_contract_signing_is_positive():
    c = classify_disclosure("단일판매ㆍ공급계약체결")
    assert c.category == "major_contract" and c.severity == 20


def test_contract_termination_is_neutralized():
    # "공급계약 해지"(계약 파기) → 호재 아님.
    c = classify_disclosure("단일판매ㆍ공급계약 해지")
    assert c.reversed_polarity is True and c.severity == 0


def test_best_positive_none_when_only_negative():
    a = assess_recent_disclosures([DisclosureRecord("상장폐지 사유 발생", "20260710")], as_of="20260710")
    assert a.best_positive is None and a.max_severity == 0
    assert a.worst is not None and a.block_entry is True


def test_worst_and_best_both_surface_when_mixed():
    # 악재+호재 동시 보유 → worst(음)·best_positive(양) 둘 다.
    recs = [DisclosureRecord("주요사항보고서(자기주식취득결정)", "20260710"),
            DisclosureRecord("유상증자결정", "20260710")]
    a = assess_recent_disclosures(recs, as_of="20260710")
    assert a.worst is not None and a.worst.category == "rights_issue"
    assert a.best_positive is not None and a.best_positive.category == "treasury_acquire"
