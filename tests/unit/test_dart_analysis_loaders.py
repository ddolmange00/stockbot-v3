from __future__ import annotations

from stockbot.analysis.produce_company_analysis import CompanyAnalysisRequest
from stockbot.markets.kr.analysis.dart_analysis_loaders import (
    build_dart_business_load,
    build_dart_disclosures_load,
    build_dart_fundamentals_load,
    build_dart_identity_load,
)
from stockbot.markets.kr.signals.dart_disclosure import DisclosureRecord
from stockbot.markets.kr.sources.dart_company_fundamentals import (
    DartCompanyProfile,
    DartFinancialAccount,
    DartFinancialReport,
)
from stockbot.shared.contracts.company_analysis import StatementScope
from stockbot.shared.contracts.instrument_evidence import EvidenceHealth


def _request() -> CompanyAnalysisRequest:
    return CompanyAnalysisRequest(
        symbol="005930",
        market="KR",
        fallback_name="삼성전자",
        pit_cutoff="2026-07-30T01:00:00+00:00",
        generator_revision="git:test",
    )


def _profile() -> DartCompanyProfile:
    return DartCompanyProfile(
        corp_name="삼성전자주식회사",
        corp_name_eng="SAMSUNG ELECTRONICS CO.,LTD.",
        stock_name="삼성전자",
        stock_code="005930",
        ceo_name="대표자",
        corp_class="Y",
        corporate_registration_no="1301110006246",
        business_registration_no="1248100998",
        address="경기도 수원시",
        homepage_url="www.samsung.com",
        ir_url="https://www.samsung.com/sec/ir",
        phone_no="031-200-1114",
        fax_no=None,
        industry_code="264",
        established_date="19690113",
        fiscal_month=12,
    )


def _account(account_id: str, amount: float, prior: float | None = None):
    return DartFinancialAccount(
        statement_division="IS",
        statement_name="손익계산서",
        account_id=account_id,
        account_name=account_id,
        account_detail="-",
        current_name="제57기",
        current_amount=amount,
        current_accumulated_amount=None,
        prior_name="제56기",
        prior_amount=prior,
        prior_quarter_name=None,
        prior_quarter_amount=None,
        prior_accumulated_amount=None,
        before_prior_name=None,
        before_prior_amount=None,
        order=1,
    )


def _report() -> DartFinancialReport:
    return DartFinancialReport(
        receipt_no="20260331000123",
        report_code="11011",
        business_year=2025,
        corp_code="00126380",
        statement_scope=StatementScope.CONSOLIDATED,
        currency="KRW",
        accounts=(
            _account("ifrs-full_Revenue", 300_000_000, 280_000_000),
            _account("dart_OperatingIncomeLoss", 30_000_000, 20_000_000),
            _account("ifrs-full_ProfitLoss", 25_000_000, 18_000_000),
        ),
    )


def test_dart_identity_loader_preserves_official_profile_without_registration_numbers() -> None:
    load = build_dart_identity_load(
        _request(), profile=_profile(), corp_code="00126380"
    )

    assert load.evidence.section == "identity"
    assert load.evidence.health is EvidenceHealth.LIVE
    assert load.payload.symbol == "005930"
    assert load.payload.corp_code == "00126380"
    assert load.payload.industry_code == "264"
    assert load.payload.established_date == "1969-01-13"
    assert load.payload.homepage_url == "https://www.samsung.com"
    assert "1248100998" not in str(load.payload.to_dict())
    assert "1301110006246" not in str(load.payload.to_dict())


def test_dart_fundamentals_loader_pins_each_report_revision() -> None:
    load = build_dart_fundamentals_load(
        _request(), reports=(_report(),), unit=1
    )

    assert load.evidence.section == "fundamentals"
    assert load.evidence.health is EvidenceHealth.LIVE
    assert load.payload[0].revenue == 300_000_000
    assert load.payload[0].source_revision in load.evidence.member_revisions
    assert load.evidence.coverage == load.payload[0].coverage


def _quarterly_report() -> DartFinancialReport:
    return DartFinancialReport(
        receipt_no="20251114000456",
        report_code="11014",  # 3Q (9개월 누적)
        business_year=2025,
        corp_code="00126380",
        statement_scope=StatementScope.CONSOLIDATED,
        currency="KRW",
        accounts=(
            _account("ifrs-full_Revenue", 225_000_000, 210_000_000),
            _account("dart_OperatingIncomeLoss", 22_000_000, 15_000_000),
            _account("ifrs-full_ProfitLoss", 18_000_000, 13_000_000),
        ),
    )


def test_dart_fundamentals_loader_dispatches_annual_and_quarterly_into_one_section() -> None:
    load = build_dart_fundamentals_load(
        _request(), reports=(_report(), _quarterly_report()), unit=1
    )

    by_type = {p.period_type: p for p in load.payload}
    assert by_type["ANNUAL"].period == "2025FY" and by_type["ANNUAL"].fiscal_quarter is None
    assert by_type["QUARTERLY"].period == "2025 3Q"
    assert by_type["QUARTERLY"].fiscal_quarter == 3
    assert by_type["QUARTERLY"].revenue == 225_000_000
    # 두 리포트 모두 evidence 로 pin 된다(provenance 무손실).
    for period in load.payload:
        assert period.source_revision in load.evidence.member_revisions


def test_dart_disclosure_loader_keeps_receipt_and_classified_risk() -> None:
    load = build_dart_disclosures_load(
        _request(),
        records=(
            DisclosureRecord(
                "주요사항보고서(횡령ㆍ배임혐의발생)",
                "20260729",
                "20260729000123",
            ),
            DisclosureRecord("접수번호 없는 구 레코드", "20260728", ""),
        ),
    )

    assert load.evidence.section == "disclosures"
    assert load.evidence.health is EvidenceHealth.LIVE
    assert len(load.payload) == 1
    assert load.payload[0].receipt_no == "20260729000123"
    assert load.payload[0].risk_level == "CRITICAL"
    assert load.payload[0].form_type == "HARD"
    assert load.payload[0].summary_line
    assert load.payload[0].source_url and "rcpNo=20260729000123" in load.payload[0].source_url
    assert any(item.startswith("kind:HARD") for item in load.payload[0].filing_items)
    assert load.payload[0].source_revision in load.evidence.member_revisions


def test_dart_disclosure_loader_attaches_supply_metrics_from_document() -> None:
    from pathlib import Path

    html = (
        Path(__file__).resolve().parents[1]
        / "fixtures"
        / "dart_supply_contract_samsung_display.html"
    ).read_text(encoding="utf-8")

    def get_bytes(url: str, params: dict[str, str]) -> bytes:
        import io
        import zipfile

        assert "document.xml" in url
        buf = io.BytesIO()
        with zipfile.ZipFile(buf, "w") as zf:
            zf.writestr(f"{params['rcept_no']}.xml", html.encode("utf-8"))
        return buf.getvalue()

    load = build_dart_disclosures_load(
        _request(),
        records=(
            DisclosureRecord(
                "단일판매ㆍ공급계약체결",
                "20260625",
                "20260625000001",
            ),
        ),
        dart_get_bytes=get_bytes,
        dart_api_key="test-key",
        document_cache_dir=str(Path("/tmp/dart_disc_metrics_test")),
    )
    fact = load.payload[0]
    assert fact.form_type == "CATALYST"
    assert fact.summary_line and "공급계약" in fact.summary_line
    assert any(t.startswith("amount_krw:4500000000") for t in fact.filing_items)
    assert any(t.startswith("sales_ratio_pct:5.59") for t in fact.filing_items)
    assert fact.document_status == "PARSED"


def test_dart_disclosure_loader_reads_non_metric_document_with_sector_lenses(tmp_path) -> None:
    def get_bytes(_url: str, params: dict[str, str]) -> bytes:
        import io
        import zipfile

        html = """
        <html><body><p>임상시험의 일차 유효성 평가변수 결과를 확인했으며 환자 등록은 계속됩니다.</p>
        <p>회사는 유동성 확보를 위해 전환사채 발행을 결정하였고 특수관계자가 참여합니다.</p></body></html>
        """
        buf = io.BytesIO()
        with zipfile.ZipFile(buf, "w") as archive:
            archive.writestr(f"{params['rcept_no']}.xml", html.encode("utf-8"))
        return buf.getvalue()

    load = build_dart_disclosures_load(
        _request(), sector="제약",
        records=(DisclosureRecord(
            "투자판단관련주요경영사항", "20260730", "20260730000999",
        ),),
        dart_get_bytes=get_bytes, dart_api_key="test-key",
        document_cache_dir=str(tmp_path),
    )
    fact = load.payload[0]

    assert fact.document_status == "PARSED"
    assert any("임상" in lens for lens in fact.analysis_lenses)
    assert {item.category for item in fact.findings} >= {"clinical", "dilution"}
    assert fact.summary_line and fact.findings[0].finding_id in fact.summary_line


def _document_get_bytes(html: str):
    def get_bytes(_url: str, params: dict[str, str]) -> bytes:
        import io
        import zipfile

        buf = io.BytesIO()
        with zipfile.ZipFile(buf, "w") as archive:
            archive.writestr(f"{params['rcept_no']}.xml", html.encode("utf-8"))
        return buf.getvalue()

    return get_bytes


def test_dart_disclosure_loader_attaches_a_cached_llm_digest(tmp_path) -> None:
    """DK-3: 분석 경로는 **캐시 조회만** 한다 — 같은 원문 지문일 때만 붙는다(LLM 호출 0)."""
    from stockbot.analysis.filing_digest import produce_filing_digest

    html = (
        "<html><body><p>회사는 삼성디스플레이와 공급계약을 체결하였습니다.</p></body></html>"
    )
    record = produce_filing_digest(
        receipt_no="20260730000999",
        document_html=html,
        title="단일판매ㆍ공급계약체결",
        document_cache_dir=tmp_path,
        chat_fn=lambda _model, _messages, _schema: {
            "message": {"content": (
                '{"summary": "삼성디스플레이와 공급계약을 체결했습니다.",'
                ' "keywords": ["공급계약", "삼성디스플레이"]}'
            )},
            "prompt_eval_count": 900,
        },
    )
    assert record["status"] == "PRODUCED"

    load = build_dart_disclosures_load(
        _request(),
        records=(DisclosureRecord(
            "단일판매ㆍ공급계약체결", "20260730", "20260730000999",
        ),),
        dart_get_bytes=_document_get_bytes(html),
        dart_api_key="test-key",
        document_cache_dir=str(tmp_path),
    )
    fact = load.payload[0]

    assert fact.document_status == "PARSED"
    assert fact.llm_digest is not None
    assert fact.llm_digest.keywords == ("공급계약", "삼성디스플레이")
    assert fact.source_revision.endswith(fact.llm_digest.source_doc_fingerprint)
    # 판정 축은 다이제스트와 무관하게 남는다(LLM = Advisor).
    assert fact.deterministic_block_reasons == ()


def test_dart_disclosure_loader_skips_a_digest_made_from_another_document(
    tmp_path,
) -> None:
    from stockbot.analysis.filing_digest import produce_filing_digest

    produce_filing_digest(
        receipt_no="20260730000999",
        document_html="<html><body><p>구 원문 내용입니다.</p></body></html>",
        title="단일판매ㆍ공급계약체결",
        document_cache_dir=tmp_path,
        chat_fn=lambda _model, _messages, _schema: {
            "message": {"content": '{"summary": "구 요약입니다.", "keywords": ["구원문"]}'},
            "prompt_eval_count": 900,
        },
    )
    revised = "<html><body><p>정정된 원문 내용입니다.</p></body></html>"

    load = build_dart_disclosures_load(
        _request(),
        records=(DisclosureRecord(
            "단일판매ㆍ공급계약체결", "20260730", "20260730000999",
        ),),
        dart_get_bytes=_document_get_bytes(revised),
        dart_api_key="test-key",
        document_cache_dir=str(tmp_path),
    )

    assert load.payload[0].document_status == "PARSED"
    assert load.payload[0].llm_digest is None


def _counting_get_bytes(html: str, seen: list[str]):
    """document.xml 요청 receipt 를 기록하는 fetcher(예산 배분 대상 검증용)."""

    def get_bytes(_url: str, params: dict[str, str]) -> bytes:
        import io
        import zipfile

        seen.append(params["rcept_no"])
        buf = io.BytesIO()
        with zipfile.ZipFile(buf, "w") as archive:
            archive.writestr(f"{params['rcept_no']}.xml", html.encode("utf-8"))
        return buf.getvalue()

    return get_bytes


_PLAIN_DOC_HTML = "<html><body><p>원문 본문입니다.</p></body></html>"


def test_dart_disclosure_loader_spends_document_budget_on_risk_not_recency(
    tmp_path,
) -> None:
    """DK-3②: 예산 1건이면 최신 INFO 가 아니라 오래된 CRITICAL 원문을 읽는다."""
    seen: list[str] = []
    load = build_dart_disclosures_load(
        _request(),
        records=(
            DisclosureRecord(
                "임원ㆍ주요주주특정증권등소유상황보고서",  # INFO, 최신
                "20260730",
                "20260730000001",
            ),
            DisclosureRecord(
                "주요사항보고서(횡령ㆍ배임혐의발생)",  # CRITICAL, 오래됨
                "20260610",
                "20260610000002",
            ),
        ),
        dart_get_bytes=_counting_get_bytes(_PLAIN_DOC_HTML, seen),
        dart_api_key="test-key",
        document_cache_dir=str(tmp_path),
        max_document_fetches=1,
    )
    by_receipt = {fact.receipt_no: fact for fact in load.payload}

    assert seen == ["20260610000002"]
    assert by_receipt["20260610000002"].risk_level == "CRITICAL"
    assert by_receipt["20260610000002"].document_status == "PARSED"
    assert by_receipt["20260730000001"].document_status == "NOT_REQUESTED"


def test_dart_disclosure_loader_prefers_recent_filing_within_the_same_risk_level(
    tmp_path,
) -> None:
    seen: list[str] = []
    build_dart_disclosures_load(
        _request(),
        records=(
            DisclosureRecord(
                "주요사항보고서(횡령ㆍ배임혐의발생)",
                "20260610",
                "20260610000002",
            ),
            DisclosureRecord(
                "주요사항보고서(횡령ㆍ배임혐의발생)",
                "20260722",
                "20260722000003",
            ),
        ),
        dart_get_bytes=_counting_get_bytes(_PLAIN_DOC_HTML, seen),
        dart_api_key="test-key",
        document_cache_dir=str(tmp_path),
        max_document_fetches=1,
    )

    assert seen == ["20260722000003"]


def _budget_records() -> tuple[DisclosureRecord, ...]:
    return (
        DisclosureRecord(
            "임원ㆍ주요주주특정증권등소유상황보고서", "20260730", "20260730000001",
        ),
        DisclosureRecord(
            "주요사항보고서(횡령ㆍ배임혐의발생)", "20260610", "20260610000002",
        ),
        DisclosureRecord(
            "기업설명회(IR)개최(안내공시)", "20260701", "20260701000004",
        ),
    )


def test_dart_disclosure_loader_reads_every_filing_when_budget_exceeds_records(
    tmp_path,
) -> None:
    seen: list[str] = []
    load = build_dart_disclosures_load(
        _request(),
        records=_budget_records(),
        dart_get_bytes=_counting_get_bytes(_PLAIN_DOC_HTML, seen),
        dart_api_key="test-key",
        document_cache_dir=str(tmp_path),
        max_document_fetches=12,
    )

    assert sorted(seen) == [
        "20260610000002", "20260701000004", "20260730000001",
    ]
    assert {fact.document_status for fact in load.payload} == {"PARSED"}


def test_dart_disclosure_loader_keeps_fact_order_independent_of_budget(
    tmp_path,
) -> None:
    """선별은 원문 예산만 바꾼다 — facts 정렬·순서는 예산과 무관하게 같다."""
    orders = []
    for index, budget in enumerate((1, 12)):
        seen: list[str] = []
        load = build_dart_disclosures_load(
            _request(),
            records=_budget_records(),
            dart_get_bytes=_counting_get_bytes(_PLAIN_DOC_HTML, seen),
            dart_api_key="test-key",
            document_cache_dir=str(tmp_path / f"budget_{index}"),
            max_document_fetches=budget,
        )
        orders.append([fact.receipt_no for fact in load.payload])
        assert len(seen) == min(budget, len(_budget_records()))

    assert orders[0] == orders[1]
    assert sorted(orders[0]) == [
        "20260610000002", "20260701000004", "20260730000001",
    ]


def test_dart_disclosure_loader_sorts_bio_catalyst_before_routine() -> None:
    load = build_dart_disclosures_load(
        _request(),
        sector="제약",
        records=(
            DisclosureRecord(
                "임원ㆍ주요주주특정증권등소유상황보고서",
                "20260730",
                "20260730000001",
            ),
            DisclosureRecord(
                "투자판단관련주요경영사항(CTP55 미국 품목허가 신청)",
                "20260710",
                "20260710000002",
            ),
            DisclosureRecord(
                "연결재무제표기준영업(잠정)실적(공정공시)",
                "20260720",
                "20260720000003",
            ),
        ),
    )
    kinds = [item.form_type for item in load.payload]
    assert kinds[0] == "CATALYST"
    assert "ROUTINE" in kinds
    assert kinds.index("CATALYST") < kinds.index("ROUTINE")
    assert kinds.index("CATALYST") < kinds.index("EARNINGS")


def test_dart_disclosure_loader_preserves_verified_empty_result() -> None:
    load = build_dart_disclosures_load(_request(), records=())

    assert load.payload == ()
    assert load.evidence.health is EvidenceHealth.LIVE
    assert load.evidence.coverage == 1.0


def test_dart_business_loader_keeps_each_verbatim_sentence_receipt_pin() -> None:
    load = build_dart_business_load(
        _request(),
        receipt_no="20260331000123",
        sentences=(
            "당사는 반도체 제품을 생산합니다.",
            "해외 생산법인을 통해 제품을 판매합니다.",
        ),
    )

    assert load.evidence.section == "business"
    assert load.evidence.source == "opendart_document"
    assert load.evidence.health is EvidenceHealth.LIVE
    assert [fact.receipt_no for fact in load.payload] == [
        "20260331000123", "20260331000123",
    ]
    assert all(fact.source_revision in load.evidence.member_revisions for fact in load.payload)
