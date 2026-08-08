"""DART 공시 kind·섹터 우선순위·요약 한 줄 (데스크 표시 정규화)."""
from __future__ import annotations

from trade.strategy.signals.fundamentals.dart_disclosure_enrich import (
    KIND_CAPITAL,
    KIND_CATALYST,
    KIND_EARNINGS,
    KIND_HARD,
    KIND_OWNERSHIP,
    KIND_ROUTINE,
    classify_disclosure_kind,
    enrich_disclosure_title,
    resolve_sector_focus,
    sector_priority_score,
    select_summary_highlights,
    sort_enriched_key,
)


def test_hard_and_capital_kinds_from_real_titles() -> None:
    assert classify_disclosure_kind("주요사항보고서(횡령ㆍ배임혐의발생)") == KIND_HARD
    assert classify_disclosure_kind("주요사항보고서(유상증자결정)") == KIND_CAPITAL
    assert classify_disclosure_kind("주요사항보고서(전환사채권발행결정)") == KIND_CAPITAL
    assert classify_disclosure_kind("주요사항보고서(자기주식처분결정)") == KIND_CAPITAL


def test_routine_ownership_reports_are_routine() -> None:
    assert (
        classify_disclosure_kind("임원ㆍ주요주주특정증권등소유상황보고서")
        == KIND_ROUTINE
    )


def test_catalyst_clinical_and_supply() -> None:
    title = (
        "투자판단관련주요경영사항              "
        "(CTP55(코센틱스 바이오시밀러) 미국 품목허가 신청)"
    )
    assert classify_disclosure_kind(title) == KIND_CATALYST
    enriched = enrich_disclosure_title(title, sector="제약")
    assert enriched.kind == KIND_CATALYST
    assert enriched.action == "APPLY"
    assert "품목허가" in enriched.summary_line or "신청" in enriched.summary_line
    assert "CTP55" in enriched.summary_line

    assert classify_disclosure_kind("단일판매ㆍ공급계약체결") == KIND_CATALYST


def test_earnings_kind() -> None:
    assert (
        classify_disclosure_kind("연결재무제표기준영업(잠정)실적(공정공시)")
        == KIND_EARNINGS
    )
    assert classify_disclosure_kind("결산실적공시예고(안내공시)") == KIND_EARNINGS


def test_periodic_report_titles_are_routine_noise() -> None:
    assert classify_disclosure_kind("분기보고서 (2026.03)") == KIND_ROUTINE
    assert classify_disclosure_kind("사업보고서 (2025.12)") == KIND_ROUTINE


def test_capital_summary_avoids_generic_neutral_label() -> None:
    e = enrich_disclosure_title("주요사항보고서(자기주식처분결정)")
    assert e.kind == KIND_CAPITAL
    assert "일반" not in e.summary_line
    assert "자본" in e.summary_line or "처분" in e.summary_line


def test_ownership_major_holder_not_routine() -> None:
    assert (
        classify_disclosure_kind("주식등의대량보유상황보고서(일반)")
        == KIND_OWNERSHIP
    )


def test_sector_focus_from_kis_labels() -> None:
    assert resolve_sector_focus("제약") == "bio"
    assert resolve_sector_focus("의료·정밀기기") == "bio"
    assert resolve_sector_focus("전기·전자") == "tech"
    assert resolve_sector_focus("기계·장비") == "industrial"
    assert resolve_sector_focus("운송장비·부품") == "industrial"
    assert resolve_sector_focus("금융") == "finance"
    assert resolve_sector_focus("음식료·담배") == "consumer"
    assert resolve_sector_focus(None) == "general"


def test_bio_ranks_catalyst_above_earnings() -> None:
    cat = sector_priority_score(KIND_CATALYST, sector="제약", action="APPLY")
    earn = sector_priority_score(KIND_EARNINGS, sector="제약")
    hard = sector_priority_score(KIND_HARD, sector="제약")
    assert hard > cat > earn


def test_industrial_ranks_catalyst_high_for_supply() -> None:
    cat = sector_priority_score(
        KIND_CATALYST, sector="기계·장비", category="major_contract"
    )
    capital = sector_priority_score(KIND_CAPITAL, sector="기계·장비")
    assert cat > capital


def test_select_summary_highlights_drops_routine_and_limits() -> None:
    titles = [
        "임원ㆍ주요주주특정증권등소유상황보고서",
        "투자판단관련주요경영사항(임상 3상 시험계획 신청)",
        "연결재무제표기준영업(잠정)실적(공정공시)",
        "주요사항보고서(유상증자결정)",
    ]
    rows = [enrich_disclosure_title(t, sector="제약") for t in titles]
    picks = select_summary_highlights(rows, sector="제약", limit=2)
    assert len(picks) == 2
    assert all(p.kind != KIND_ROUTINE for p in picks)
    assert picks[0].kind in {KIND_CAPITAL, KIND_CATALYST, KIND_HARD}


def test_sort_puts_hard_before_routine_even_without_sector() -> None:
    hard = sort_enriched_key(
        kind=KIND_HARD,
        filed_at="2026-07-01T00:00:00+09:00",
        sector=None,
        action=None,
        category="embezzlement",
        receipt_no="1",
    )
    routine = sort_enriched_key(
        kind=KIND_ROUTINE,
        filed_at="2026-07-30T00:00:00+09:00",
        sector=None,
        action=None,
        category="neutral",
        receipt_no="2",
    )
    assert hard < routine  # smaller key sorts first
