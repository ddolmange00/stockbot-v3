"""Parity fixture of the KR disclosures section (`stock_analysis::company_kr::disclosures`, T4.1-KR) —
the retired Python's own outputs on fixed inputs.

    C:/stock/venv-dev/Scripts/python.exe -X utf8 rust/stock-analysis/tests/fixtures/company_kr/gen_disclosures_parity.py

Writes ``disclosures_parity.json`` beside this file:

* ``enrich`` — ``enrich_disclosure_title`` of every title (no sector and each sector of ``SECTORS``):
  kind, category, severity, risk level, summary line, action, filing items; ``merger`` marks a title
  the Rust kernel reads with a merger cause (``stock_strategy::disclosure::merger_cause`` — the
  Python has none: the deliberate difference, compared apart).
* ``scores`` — ``sector_priority_score`` and ``sort_enriched_key``'s kind rank per title × sector.
* ``focus`` — ``resolve_sector_focus`` of sector strings.
* ``metrics`` — ``parse_supply_contract_html`` / ``parse_preliminary_earnings_html`` of the three
  ``tests/fixtures/dart_*.html`` documents and synthetic tables: the facts, ``summary_line()``,
  ``filing_tags()``; ``title_wants_*`` of every title.
* ``structured`` — ``latest_periodic_report`` over synthetic list rows, ``_audit_facts`` /
  ``_event_facts`` over synthetic DART rows, the provider-cache key of an audit request.
* ``assembly`` — ``build_dart_disclosures_load`` of 16 filings (documents served by a fake loader,
  no lake, no network; digests none) with a structured load: the facts and the evidence.

FROZEN once the Python KR producer is deleted (T4.1-KR step 5): the modules this imports
(``dart_disclosure_enrich``, ``dart_document_metrics``, ``dart_structured_risk``,
``dart_analysis_loaders``) go with it; the committed JSON is then the reference. To regenerate, run
this file from the revision that wrote it (``git log -- <this file>``).
"""
from __future__ import annotations

import hashlib
import json
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[5]
sys.path.insert(0, str(ROOT))

from stockbot.analysis.produce_company_analysis import CompanyAnalysisRequest  # noqa: E402
from stockbot.markets.kr.analysis import dart_analysis_loaders as loaders  # noqa: E402
from stockbot.markets.kr.signals.dart_disclosure import DisclosureRecord  # noqa: E402
from stockbot.markets.kr.signals.dart_disclosure_enrich import (  # noqa: E402
    KIND_ORDER,
    enrich_disclosure_title,
    resolve_sector_focus,
    sector_priority_score,
)
from stockbot.markets.kr.sources import dart_document_metrics as metrics  # noqa: E402
from stockbot.markets.kr.sources import dart_structured_risk as structured  # noqa: E402

OUT = Path(__file__).with_name("disclosures_parity.json")
HTML = ROOT / "tests" / "fixtures"

SECTORS = (None, "제약", "전기·전자", "건설", "금융", "운수창고", "음식료품", "서비스업", "기계", "IT 서비스")

TITLES = (
    "주요사항보고서(횡령ㆍ배임혐의발생)",
    "횡령ㆍ배임혐의발생",
    "주요사항보고서(유상증자결정)",
    "[기재정정]주요사항보고서(유상증자결정)",
    "주요사항보고서(전환사채권발행결정)",
    "주요사항보고서(신주인수권부사채권발행결정)",
    "주요사항보고서(자기주식처분결정)",
    "주요사항보고서(자기주식취득결정)",
    "자기주식취득결정",
    "주요사항보고서(감자결정)",
    "주요사항보고서(무상증자결정)",
    "임원ㆍ주요주주특정증권등소유상황보고서",
    "임원·주요주주특정증권등소유상황보고서",
    "주식등의대량보유상황보고서(일반)",
    "주식등의대량보유상황보고서(약식)",
    "최대주주변경",
    "최대주주등소유주식변동신고서",
    "공개매수신고서",
    "단일판매ㆍ공급계약체결",
    "단일판매ㆍ공급계약체결(자율공시)",
    "[기재정정]단일판매ㆍ공급계약체결",
    "단일판매ㆍ공급계약해지",
    "투자판단관련주요경영사항(임상시험계획 승인)",
    "투자판단관련주요경영사항(품목허가 신청)",
    "투자판단관련주요경영사항(기술이전 계약 체결)",
    "투자판단관련주요경영사항(임상시험 자진취하)",
    "투자판단관련주요경영사항(공동개발 계약 조기종료)",
    "투자판단관련주요경영사항(2026.03)",
    "기타경영사항(특허권취득)",
    "연결재무제표기준영업(잠정)실적(공정공시)",
    "영업(잠정)실적(공정공시)",
    "[기재정정]연결재무제표기준영업(잠정)실적(공정공시)",
    "결산실적공시예고(안내공시)",
    "매출액또는손익구조30%(대규모법인은15%)이상변경",
    "분기보고서 (2026.03)",
    "반기보고서 (2026.06)",
    "사업보고서 (2025.12)",
    "[기재정정]사업보고서 (2025.12)",
    "감사보고서제출",
    "기업설명회(IR)개최(안내공시)",
    "타인에대한채무보증결정",
    "특수관계인에대한금전대여",
    "신규시설투자등",
    "유형자산취득결정",
    "생산중단",
    "풍문또는보도에대한해명(미확정)",
    "조회공시요구(현저한시황변동)",
    "소송등의제기ㆍ신청(일정금액이상의청구)",
    "주권매매거래정지",
    "주권매매거래정지해제",
    "관리종목지정(상장폐지 사유 발생)",
    "상장폐지결정",
    "회생절차개시신청",
    "부도발생",
    "감사의견거절",
    "불성실공시법인지정",
    "증권신고서(지분증권)",
    "[발행조건확정]증권신고서(지분증권)",
    "투자설명서",
    "합병등종료보고서(합병)",
    "주요사항보고서(회사합병결정)",
    "상장폐지(합병)",
    "주권매매거래정지(합병)",
    "현금ㆍ현물배당결정",
    "주식소각결정",
    "증권예탁증권(DR)발행결정",
    "장래사업ㆍ경영계획(공정공시)",
    "",
    "   ",
)

MERGER_TERMS = ("합병", "주식교환", "주식이전", "공개매수")


def enriched_dict(title: str, sector: str | None) -> dict:
    e = enrich_disclosure_title(title, sector=sector)
    return {
        "kind": e.kind,
        "category": e.category,
        "severity": e.severity,
        "risk_level": e.risk_level,
        "summary_line": e.summary_line,
        "action": e.action,
        "action_label": e.action_label,
        "filing_items": list(e.filing_items),
        "kind_label": e.kind_label,
        "category_label": e.category_label,
        "why_for_sector": e.why_for_sector,
    }


def facts_dict(facts) -> dict | None:
    if facts is None:
        return None
    out = {key: getattr(facts, key) for key in facts.__dataclass_fields__}
    out["summary_line"] = facts.summary_line()
    out["filing_tags"] = list(facts.filing_tags())
    return out


SYNTHETIC_TABLES = {
    "supply_minimal": (
        "<html><body><p>단일판매ㆍ공급계약 체결</p><table>"
        "<tr><td><span>계약금액 총액(원)</span></td><td><span class=\"xforms_input\">1,234,567,890</span></td></tr>"
        "<tr><td><span>최근 매출액(원)</span></td><td><span class=\"xforms_input\">-</span></td></tr>"
        "<tr><td><span>매출액 대비(%)</span></td><td><span class=\"xforms_input\">(3.25)</span></td></tr>"
        "<tr><td><span>3. 계약상대방</span></td><td><span class=\"xforms_input\">미해당</span></td></tr>"
        "<tr><td><span>계약기간</span></td><td><span>시작일</span></td><td><span class=\"xforms_input\">2026-01-02</span></td>"
        "<td><span>종료일</span></td><td><span class=\"xforms_input\">2027-12-31</span></td></tr>"
        "</table><p>상기 계약금액은 USD 1,000,000 을 환율 1,234.56 원으로 환산</p></body></html>"
    ),
    "supply_none": "<html><body><p>공급계약</p><table><tr><td><span>비고</span></td></tr></table></body></html>",
    "earnings_short": (
        "<html><body><p>영업(잠정)실적 (단위 : 백만원, %)</p><table>"
        "<tr><td><span>매출액</span></td><td><span>당해실적</span></td>"
        "<td><span class=\"xforms_input\">12,345.5</span></td><td><span class=\"xforms_input\">10,000</span></td>"
        "<td><span class=\"xforms_input\">23.46</span></td></tr>"
        "<tr><td><span>영업이익</span></td><td><span>당해실적</span></td>"
        "<td><span class=\"xforms_input\">(1,200)</span></td></tr>"
        "</table></body></html>"
    ),
    "earnings_none": "<html><body><p>잠정</p><p>매출액</p></body></html>",
}


def main() -> int:
    enrich = []
    for title in TITLES:
        merger = any(term in title for term in MERGER_TERMS)
        for sector in SECTORS:
            row = enriched_dict(title, sector)
            enrich.append({
                "title": title,
                "sector": sector,
                "merger": merger and row["category"] in {"delisting", "trading_halt"},
                **row,
            })
    scores = []
    for item in enrich:
        action = item["action"]
        scores.append({
            "title": item["title"],
            "sector": item["sector"],
            "score": sector_priority_score(
                item["kind"], sector=item["sector"], action=action, category=item["category"],
            ),
            "kind_rank": KIND_ORDER.index(item["kind"]) if item["kind"] in KIND_ORDER else 50,
        })
    focus = {
        str(s): resolve_sector_focus(s)
        for s in (*SECTORS, "의료정밀", "바이오", "통신업", "철강금속", "전기가스업", "보험", "유통업",
                  "섬유의복", "운송장비", "종이목재", " 전기 전자 ", "")
    }
    docs = {
        name: (HTML / f"{name}.html").read_text(encoding="utf-8")
        for name in ("dart_prelim_earnings_samsung", "dart_supply_contract_drgem",
                     "dart_supply_contract_samsung_display")
    }
    docs.update(SYNTHETIC_TABLES)
    parsed = {
        name: {
            "supply": facts_dict(metrics.parse_supply_contract_html(html)),
            "earnings": facts_dict(metrics.parse_preliminary_earnings_html(html)),
        }
        for name, html in docs.items()
    }
    wants = {
        title: {
            "supply": metrics.title_wants_supply_metrics(title),
            "earnings": metrics.title_wants_earnings_metrics(title),
        }
        for title in TITLES
    }

    # Structured: the periodic report, the audit and event rows, the cache key.
    records = [
        DisclosureRecord("반기보고서 (2026.06)", "20260814", "20260814000111"),
        DisclosureRecord("사업보고서 (2025.12)", "20260310", "20260310000784"),
        DisclosureRecord("[기재정정]사업보고서 (2025.12)", "20260402", "20260402000555"),
        DisclosureRecord("분기보고서 (2026.09)", "20261114", "20261114000999"),
        DisclosureRecord("사업보고서 (2024.12)", "20250311", "20250311000321"),
    ]
    periodic = {}
    for as_of in ("20260901", "20260401", "20260310", "20250101", "20261231"):
        annual = tuple(
            r for r in records
            if (m := structured._PERIODIC_RE.search(r.report_nm)) and m.group("kind") == "사업"
        )
        ref = structured.latest_periodic_report(annual, as_of=as_of) or \
            structured.latest_periodic_report(records, as_of=as_of)
        periodic[as_of] = None if ref is None else {
            "receipt_no": ref.receipt_no, "filed_date": ref.filed_date,
            "business_year": ref.business_year, "report_code": ref.report_code,
            "report_name": ref.report_name,
        }
    # The audit's report: the latest annual one (load_dart_structured_risk's rule).
    report = structured.latest_periodic_report(
        tuple(r for r in records if r.report_nm.lstrip("[기재정정]").startswith("사업")),
        as_of="20260901",
    )
    assert report is not None and report.business_year == "2025"
    audit_rows = [
        {"bsns_year": "2025", "rcept_no": "20260402000555", "adtor": "삼정회계법인",
         "adt_opinion": "적정", "emphs_matter": "  해당사항 없음 ", "core_adt_matter": "수익인식"},
        {"bsns_year": "2025", "rcept_no": "", "adtor": "한영", "adt_opinion": "한정",
         "adt_reprt_spcmnt_matter": "x" * 300},
        {"bsns_year": "2025", "adt_opinion": "의견 거절"},
        {"bsns_year": "2025", "rcept_no": "20260402000555", "adt_opinion": "부적정"},
        {"bsns_year": "2025", "rcept_no": "20260402000555", "adt_opinion": ""},
        {"bsns_year": "2024", "rcept_no": "20250311000321", "adt_opinion": "적정"},
        {"rcept_no": "20261001000001", "adt_opinion": "적정"},
    ]
    as_of = "20260901"
    audit = [fact.__dict__ | {"filing_items": list(fact.filing_items)}
             for fact in structured._audit_facts(audit_rows, report, as_of=as_of)]
    event_rows = {
        "dfOcr": [{"rcept_no": "20260810000123", "df_cn": "원리금 미지급", "df_amt": "1,000,000,000",
                   "df_bnk": "국민은행", "dfd": "2026년 08월 09일", "df_rs": "유동성 부족"},
                  {"rcept_no": "20260101000001", "df_cn": "창 밖"}],
        "ctrcvsBgrq": [{"rcept_no": "20260820000456"}],
        "bsnSp": [{"rcept_no": "20260825000789", "bsnsp_rm": "제조", "bsnsp_amt": "50,000",
                   "sl_vs": "12.5", "bsnsp_cn": "  매출  감소  ", "bsnsp_rs": "행정처분",
                   "ft_ctp": "-", "bsnspd": "2026-08-25"}],
        "dsRsOcr": [{"rcept_no": "bad", "ds_rs": "x"}],
    }
    events = {
        endpoint: [fact.__dict__ | {"filing_items": list(fact.filing_items)}
                   for fact in structured._event_facts(endpoint, rows, begin="20260603", as_of=as_of)]
        for endpoint, rows in event_rows.items()
    }
    request = {str(k): str(v) for k, v in sorted(
        {"corp_code": "00126380", "bsns_year": "2025", "reprt_code": "11011"}.items())}
    endpoint = structured.AUDIT_OPINION_ENDPOINT
    digest = hashlib.sha256(f"{endpoint}|{request}".encode()).hexdigest()[:24]
    cache_key = f"structured_{endpoint}_{digest}"

    # The assembly: 16 filings, documents by receipt, a structured load.
    filings = [
        ("20260801000001", "20260801", "단일판매ㆍ공급계약체결", "dart_supply_contract_samsung_display"),
        ("20260802000002", "20260802", "연결재무제표기준영업(잠정)실적(공정공시)", "dart_prelim_earnings_samsung"),
        ("20260803000003", "20260803", "주요사항보고서(유상증자결정)", "generic"),
        ("20260804000004", "20260804", "임원ㆍ주요주주특정증권등소유상황보고서", "generic"),
        ("20260805000005", "20260805", "주식등의대량보유상황보고서(일반)", "generic"),
        ("20260806000006", "20260806", "투자판단관련주요경영사항(임상시험계획 승인)", "generic"),
        ("20260807000007", "20260807", "주요사항보고서(자기주식취득결정)", "empty"),
        ("20260808000008", "20260808", "분기보고서 (2026.06)", "generic"),
        ("20260809000009", "20260809", "타인에대한채무보증결정", "generic"),
        ("20260810000010", "20260810", "주권매매거래정지", "generic"),
        ("20260811000011", "20260811", "조회공시요구(현저한시황변동)", "generic"),
        ("20260812000012", "20260812", "단일판매ㆍ공급계약체결(자율공시)", "dart_supply_contract_drgem"),
        ("20260813000013", "20260813", "기업설명회(IR)개최(안내공시)", "generic"),
        ("20260814000014", "20260814", "[기재정정]주요사항보고서(전환사채권발행결정)", "generic"),
        ("20260815000015", "20260815", "결산실적공시예고(안내공시)", "generic"),
        ("2026081600001", "20260816", "잘못된 접수번호", "generic"),
    ]
    generic = (
        "<html><body><h2>1. 개요</h2><p>회사는 운영자금 조달을 위하여 유상증자를 결정하였으며 신주는 "
        "보통주 1,000,000주이다.</p><table><tr><td>발행가액</td><td>10,000원</td></tr></table>"
        "<p>당사는 계속기업으로서의 존속능력에 대한 불확실성이 존재하지 않는다고 판단한다.</p></body></html>"
    )
    served = {}
    for receipt, _, _, doc in filings:
        served[receipt] = "" if doc == "empty" else generic if doc == "generic" else docs[doc]
    fetched: list[str] = []

    def fake_load(_get, _key, receipt_no, _path):
        fetched.append(receipt_no)
        return served[receipt_no]

    loaders.load_document_html_cached = fake_load
    loaders.load_filing_digest = lambda *_a, **_k: None
    structured_load = structured.DartStructuredRiskLoad(
        facts=(
            structured.DartStructuredRiskFact(
                endpoint="dfOcr", receipt_no="20260810000010", filed_date="20260810",
                category="default_occurrence", title="채무불이행 발생", risk_level="CRITICAL",
                severity=-95, block_entry=True, summary="내용: 원리금 미지급 / 금액: 1,000",
                filing_items=("structured_endpoint:dfOcr", "deterministic_block:default_occurrence"),
            ),
            structured.DartStructuredRiskFact(
                endpoint=endpoint, receipt_no="20260310000784", filed_date="20260310",
                category="audit_opinion", title="사업보고서 (2025.12) 감사의견", risk_level="INFO",
                severity=0, block_entry=False, summary="감사의견: 적정 / 감사인: 삼정회계법인",
                filing_items=(f"structured_endpoint:{endpoint}", "audit_opinion:적정"),
            ),
        ),
        source_statuses=((endpoint, "OK"), ("dfOcr", "OK"), ("ctrcvsBgrq", "NO_DATA"),
                         ("bsnSp", "ERROR"), ("dsRsOcr", "NO_DATA")),
        errors=("bsnSp:DartStructuredApiError:bsnSp: DART status=020",),
    )
    assembly = {}
    for sector in (None, "전기·전자", "제약"):
        fetched.clear()
        load = loaders.build_dart_disclosures_load(
            CompanyAnalysisRequest(
                symbol="005930", market="KR", fallback_name="삼성전자",
                pit_cutoff="2026-08-20T07:21:03.123456+00:00", generator_revision="parity",
            ),
            records=tuple(DisclosureRecord(title, day, receipt) for receipt, day, title, _ in filings),
            sector=sector,
            dart_get_bytes=lambda *_a: b"",
            dart_api_key="parity",
            document_cache_dir=str(OUT.parent),
            structured=structured_load,
        )
        evidence = load.evidence
        assembly[str(sector)] = {
            "facts": [fact.to_dict() for fact in load.payload],
            "fetched": sorted(fetched),
            "evidence": {
                "source": evidence.source, "revision": evidence.revision,
                "member_revisions": list(evidence.member_revisions),
                "coverage": evidence.coverage, "blank_reason": evidence.blank_reason,
            },
        }
    # The originals chosen over every title (merger causes among them): the Python's budget rule.
    selection_records = [
        DisclosureRecord(title, f"202608{(i % 28) + 1:02d}", f"202608{(i % 28) + 1:02d}{i:06d}")
        for i, title in enumerate(TITLES)
    ]
    ranked = sorted(
        ((r, enrich_disclosure_title(r.report_nm)) for r in selection_records
         if len(r.rcept_no) == 14 and r.rcept_no.isdigit()),
        key=lambda item: (loaders._RISK_RANK.get(item[1].risk_level, 0), item[0].rcept_dt,
                          item[0].rcept_no),
        reverse=True,
    )
    selection = {
        "records": [r.__dict__ for r in selection_records],
        "chosen": sorted(item[0].rcept_no for item in ranked[:12]),
    }
    out = {
        "titles": list(TITLES),
        "selection": selection,
        "sectors": [str(s) for s in SECTORS],
        "enrich": enrich,
        "scores": scores,
        "focus": focus,
        "metrics": {"parsed": parsed, "wants": wants,
                    "synthetic": SYNTHETIC_TABLES},
        "structured": {
            "records": [r.__dict__ for r in records],
            "periodic": periodic,
            "audit_rows": audit_rows,
            "audit": audit,
            "event_rows": event_rows,
            "events": events,
            "cache_request": request,
            "cache_key": cache_key,
        },
        "assembly": {
            "filings": [list(f) for f in filings],
            "generic": generic,
            "structured_facts": [f.__dict__ | {"filing_items": list(f.filing_items)}
                                 for f in structured_load.facts],
            "statuses": [list(s) for s in structured_load.source_statuses],
            "errors": list(structured_load.errors),
            "by_sector": assembly,
        },
    }
    OUT.write_text(json.dumps(out, ensure_ascii=False, indent=1, sort_keys=False) + "\n",
                   encoding="utf-8")
    print(f"wrote {OUT} ({len(enrich)} enrich rows)")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
