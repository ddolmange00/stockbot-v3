"""SEC FSN 부문 매출 사실(`stockbot_io.providers.us.sec_fsds.segment_facts`, docs/research/2026-10-08-relation-sources.md §2.2).

FSN zip(``sub.txt`` · ``num.txt`` · ``dim.txt``)의 차원 사실 가운데 축 하나인 부문·제품·지역 매출만 원문 그대로 읽고, 같은 제출의
차원 없는 매출(연결 합계)을 붙인다. 축 둘 이상 · 잘린 segments · 관심 밖 축 · 공동 등록인 · 비교 기간은 싣지 않는다. 주소는
2026-10-08 실측한 FSN 경로다.
"""

from __future__ import annotations

import io
import sys
import zipfile
from datetime import date
from pathlib import Path

_REPO = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(_REPO / "python"))

from stockbot_io.providers.open_data import Collected  # noqa: E402
from stockbot_io.providers.us import sec_fsds  # noqa: E402

ADSH = "0000320193-26-000077"
SUB_HEADER = ["adsh", "cik", "name", "form", "period", "fy", "fp", "filed", "accepted", "prevrpt"]
NUM_HEADER = ["adsh", "tag", "version", "ddate", "qtrs", "uom", "dimh", "iprx", "value", "footnote", "footlen", "dimn", "coreg"]
DIM_HEADER = ["dimh", "segments", "segt"]


def tsv(header: list[str], rows: list[list[str]]) -> str:
    return "\n".join(["\t".join(header), *("\t".join(r) for r in rows)]) + "\n"


def fsn_zip() -> zipfile.ZipFile:
    subs = [[ADSH, "320193", "Apple Inc.", "10-K", "20260930", "2026", "FY", "20261030", "2026-10-30 16:30:05.0", "0"]]
    dims = [
        ["aaa1", "ProductOrService=IPhone;", "0"],
        ["aaa2", "ProductOrService=Service;", "0"],
        ["bbb1", "BusinessSegments=Americas;", "0"],
        ["ccc1", "BusinessSegments=Americas;ProductOrService=IPhone;", "0"],
        ["ddd1", "ConsolidationItems=OperatingSegments;", "0"],
        ["eee1", "ProductOrService=VeryLongTruncated", "1"],
    ]
    v = "us-gaap/2026"
    nums = [
        # The consolidated total (no dimension).
        [ADSH, "RevenueFromContractWithCustomerExcludingAssessedTax", v, "20260930", "4", "USD", "0x00000000000000000000000000000000", "1", "416161000000.0000", "", "0", "0", ""],
        [ADSH, "RevenueFromContractWithCustomerExcludingAssessedTax", v, "20260930", "4", "USD", "aaa1", "1", "209586000000.0000", "", "0", "1", ""],
        [ADSH, "RevenueFromContractWithCustomerExcludingAssessedTax", v, "20260930", "4", "USD", "aaa2", "1", "109158000000.0000", "", "0", "1", ""],
        [ADSH, "RevenueFromContractWithCustomerExcludingAssessedTax", v, "20260930", "4", "USD", "bbb1", "1", "178353000000.0000", "", "0", "1", ""],
        # Not kept: two axes · an axis outside segments/products/geography · truncated · comparative · co-registrant · other tag.
        [ADSH, "RevenueFromContractWithCustomerExcludingAssessedTax", v, "20260930", "4", "USD", "ccc1", "1", "90000000000.0000", "", "0", "2", ""],
        [ADSH, "RevenueFromContractWithCustomerExcludingAssessedTax", v, "20260930", "4", "USD", "ddd1", "1", "1.0000", "", "0", "1", ""],
        [ADSH, "RevenueFromContractWithCustomerExcludingAssessedTax", v, "20260930", "4", "USD", "eee1", "1", "1.0000", "", "0", "1", ""],
        [ADSH, "RevenueFromContractWithCustomerExcludingAssessedTax", v, "20250930", "4", "USD", "aaa1", "1", "201183000000.0000", "", "0", "1", ""],
        [ADSH, "RevenueFromContractWithCustomerExcludingAssessedTax", v, "20260930", "4", "USD", "aaa1", "1", "5.0000", "", "0", "1", "AppleSub"],
        [ADSH, "GrossProfit", v, "20260930", "4", "USD", "aaa1", "1", "7.0000", "", "0", "1", ""],
        # An unknown dimension hash is counted, not guessed.
        [ADSH, "RevenueFromContractWithCustomerExcludingAssessedTax", v, "20260930", "4", "USD", "fff9", "1", "1.0000", "", "0", "1", ""],
    ]  # fmt: skip
    buf = io.BytesIO()
    with zipfile.ZipFile(buf, "w") as z:
        z.writestr("sub.txt", tsv(SUB_HEADER, subs))
        z.writestr("num.txt", tsv(NUM_HEADER, nums))
        z.writestr("dim.txt", tsv(DIM_HEADER, dims))
    buf.seek(0)
    return zipfile.ZipFile(buf)


def test_the_fsn_address_is_the_notes_data_sets_path():
    assert sec_fsds.URLS["fsn"].format(period="2026_09") == (
        "https://www.sec.gov/files/dera/data/financial-statement-notes-data-sets/2026_09_notes.zip"
    )


def test_single_axis_segment_revenues_are_kept_as_filed_with_the_consolidated_total():
    out = Collected(sec_fsds.SOURCE_ID, "US")
    archive = fsn_zip()
    subs = sec_fsds.submissions(archive, {320193}, out)
    facts = sec_fsds.segment_facts(archive, subs, out=out)[320193]
    got = {(f.axis, f.member): (f.value_raw, f.value_scale) for f in facts}
    assert got == {
        ("ProductOrService", "IPhone"): (209586000000, 0),
        ("ProductOrService", "Service"): (109158000000, 0),
        ("BusinessSegments", "Americas"): (178353000000, 0),
    }
    first = facts[0]
    assert (first.adsh, first.form, first.fiscal_end, first.fiscal_kind) == (ADSH, "10-K", date(2026, 9, 30), "FY")
    assert first.metric_id == "us-gaap:RevenueFromContractWithCustomerExcludingAssessedTax"
    assert (first.unit, first.currency) == ("USD", "USD")
    assert all(f.total == (416161000000, 0) for f in facts)
    assert first.accepted_ns == subs[ADSH].accepted_ns
    notes = " ".join(out.skipped)
    for label in ("축이 둘 이상인 부문 조합 1건", "부문·제품·지역 밖 축 1건", "segments 가 잘린 차원(segt) 1건",
                  "dim.txt 에 없는 dimh 1건", "공동 등록인 부문 사실 1건"):  # fmt: skip
        assert label in notes, label


def test_the_fsds_segments_column_is_read_the_same_way():
    """FSDS (quarterly) rows carry the segment text inline instead of a dimension hash."""
    out = Collected(sec_fsds.SOURCE_ID, "US")
    subs = [[ADSH, "320193", "Apple Inc.", "10-Q", "20260630", "2026", "Q3", "20260801", "2026-08-01 16:05:12.0", "0"]]
    header = ["adsh", "tag", "version", "coreg", "ddate", "qtrs", "uom", "segments", "value", "footnote"]
    nums = [
        [ADSH, "Revenues", "us-gaap/2025", "", "20260630", "1", "USD", "", "94036000000.0000", ""],
        [ADSH, "Revenues", "us-gaap/2025", "", "20260630", "1", "USD", "BusinessSegments=Services;", "27423000000.0000", ""],
    ]  # fmt: skip
    buf = io.BytesIO()
    with zipfile.ZipFile(buf, "w") as z:
        z.writestr("sub.txt", tsv(SUB_HEADER, subs))
        z.writestr("num.txt", tsv(header, nums))
    buf.seek(0)
    archive = zipfile.ZipFile(buf)
    facts = sec_fsds.segment_facts(archive, sec_fsds.submissions(archive, {320193}, out), out=out)[320193]
    assert [(f.axis, f.member, f.value_raw, f.fiscal_kind, f.total) for f in facts] == [
        ("BusinessSegments", "Services", 27423000000, "Q", (94036000000, 0))
    ]


def test_segment_text_parsing():
    assert sec_fsds.parse_segments("LegalEntity=Xyz;Scenario=Restated;") == [("LegalEntity", "Xyz"), ("Scenario", "Restated")]
    assert sec_fsds.parse_segments("") == []
    assert sec_fsds.parse_segments("NoEquals;") is None
