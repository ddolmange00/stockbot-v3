"""DAT-13 — `events.v1` → `corporate_actions.v1` RAW_EVENT 정규화(`stockbot_io.normalize.corporate_actions`).

입력 payload 는 2026-10-03 lake 에 실제로 커밋된 DART DS005·KIS 해외 권리 행의 모양 그대로다(코나아이 무상증자·STX 감자·
LIG 제3자배정·보령 물적분할·EIX 배당·ET 상장폐지). KSD 는 실호출 전이라 KIS 공식 ``chk_ksdinfo_*`` 의 칸 이름으로 만든
행이다(자본감소 상장일 = ``list_dt``).
"""

from __future__ import annotations

import json
from fractions import Fraction

from stockbot_io.normalize.corporate_actions import (
    CORPORATE_ACTION_COLUMNS,
    corporate_action_row,
    massive_actions,
    parse_count,
    parse_day,
    parse_decimal,
    partition_date,
    raw_actions_from_events,
)

INGESTED = 1_791_010_989_792_942_700


def dart_event(rcept_no: str, kind: str, detail: list | None, *, status: str = "PRESENT", rev: int = 0) -> dict:
    payload = {
        "correction": False,
        "detail": detail,
        "detail_status": status,
        "report": {"rcept_no": rcept_no, "rcept_dt": rcept_no[:8]},
        "type": kind,
        "type_ko": kind,
    }
    return {
        "event_id": f"dart_ds005:{rcept_no}:MAJOR_REPORT:{rev}",
        "instrument_id": "KR-000001077",
        "source_id": "dart_ds005",
        "source_event_id": rcept_no,
        "event_kind": "MAJOR_REPORT",
        "source_event_kind": f"DS005:{kind}",
        "available_at_ns": None,
        "available_date": f"{rcept_no[:4]}-{rcept_no[4:6]}-{rcept_no[6:8]}",
        "availability_policy": "NEXT_SESSION",
        "ingested_at_ns": INGESTED,
        "revision": rev,
        "supersedes": None,
        "payload_json": json.dumps(payload, ensure_ascii=False),
        "quality": "HEALTHY",
    }


def kis_event(source: str, kind_payload: dict, *, instrument: str = "KR-000000001", at: int = INGESTED) -> dict:
    return {
        "event_id": f"{source}:X:{source}:0",
        "instrument_id": instrument,
        "source_id": source,
        "source_event_id": "X",
        "event_kind": "CORPORATE",
        "available_at_ns": at,
        "available_date": None,
        "availability_policy": "EXACT",
        "ingested_at_ns": at,
        "revision": 0,
        "payload_json": json.dumps(kind_payload, ensure_ascii=False),
        "quality": "HEALTHY",
    }


def test_value_parsers_are_exact():
    assert parse_count("14,563,291") == 14_563_291
    assert parse_count("-") is None and parse_count("0.5") is None
    assert parse_day("2026년 10월 30일") == "2026-10-30"
    assert parse_day("20261007") == "2026-10-07"
    assert parse_day("-") is None and parse_day("2026년 02월 30일") is None
    assert parse_decimal("0.24") == Fraction(6, 25)
    assert parse_decimal("0") is None


def test_dart_bonus_issue_uses_the_issuer_counts():
    # 코나아이 20260914000031: 14,563,291 + 7,079,265 (1주당 0.5 — 자기주식 미배정).
    event = dart_event(
        "20260914000031",
        "fricDecsn",
        [
            {
                "bfic_tisstk_ostk": "14,563,291",
                "nstk_ostk_cnt": "7,079,265",
                "nstk_ascnt_ps_ostk": "0.5",
                "nstk_asstd": "2026년 10월 30일",
            }
        ],
    )
    out = raw_actions_from_events([event])
    (row,) = out.rows
    assert tuple(row) == CORPORATE_ACTION_COLUMNS
    assert row["action_kind"] == "BONUS_ISSUE"
    assert (row["ratio_num"], row["ratio_den"]) == (21_642_556, 14_563_291)
    assert row["record_date"] == "2026-10-30" and row["ex_date"] is None
    assert row["available_date"] == "2026-09-14" and row["availability_policy"] == "NEXT_SESSION"
    assert row["available_at_ns"] is None
    assert row["action_id"] == "dart_ds005:20260914000031:e0"
    assert row["action_row_id"] == "dart_ds005:20260914000031:e0:BONUS_ISSUE:r0"
    assert row["source_revision"] == "dart_ds005:20260914000031:MAJOR_REPORT:0"
    assert row["record_kind"] == "RAW_EVENT" and row["factor_price_num"] is None
    # 효력일이 없으면 계약(Rust validate_partition)대로 알게 된 날(접수일)의 해 — 기준일이 아니다(DAT-24c).
    assert partition_date(row) == "2026-09-14"


def test_dart_reduction_rights_and_spinoff_rules():
    stx = dart_event(
        "20260916000539",
        "crDecsn",
        [
            {
                "bfcr_tisstk_ostk": "170,546,312",
                "atcr_tisstk_ostk": "1,483,953",
                "cr_mth": "보통주 103주당 보통주 1주의 비율로 병합함.",
                "cr_std": "2026년 10월 06일",
                "crsc_nstklstprd": "2026년 10월 23일",
            }
        ],
    )
    paid = dart_event("20260901000001", "crDecsn", [{"bfcr_tisstk_ostk": "10", "atcr_tisstk_ostk": "1", "cr_mth": "유상감자"}])
    third_party = dart_event(
        "20260904000208",
        "piicDecsn",
        [{"bfic_tisstk_ostk": "22,000,000", "nstk_ostk_cnt": "-", "ic_mthn": "제3자배정증자"}],
    )
    holders = dart_event(
        "20260905000001",
        "piicDecsn",
        [{"bfic_tisstk_ostk": "1,000,000", "nstk_ostk_cnt": "200,000", "ic_mthn": "주주배정후 실권주 일반공모"}],
    )
    physical = dart_event("20260915000070", "cmpDvDecsn", [{"ex_sm_r": "단순ㆍ물적분할"}])
    personal = dart_event("20260915000071", "cmpDvDecsn", [{"ex_sm_r": "인적분할"}])
    missing = dart_event("20260911000535", "crDecsn", None, status="SUPERSEDED")
    merger = dart_event("20260904000222", "cmpMgDecsn", [{}])
    out = raw_actions_from_events([stx, paid, third_party, holders, physical, personal, missing, merger])

    kinds = [(r["action_kind"], r["ratio_num"], r["ratio_den"], r["ex_date"]) for r in out.rows]
    assert kinds == [
        ("CAPITAL_REDUCTION", 1_483_953, 170_546_312, "2026-10-23"),
        ("RIGHTS", 6, 5, None),
        ("SPINOFF", None, None, None),
    ]
    assert out.rows[0]["record_date"] == "2026-10-06"
    assert out.counts == {"CAPITAL_REDUCTION": 1, "RIGHTS": 1, "SPINOFF": 1}
    reasons = " | ".join(out.skipped)
    for expected in ("유상감자", "주주배정 아님", "물적분할", "SUPERSEDED", "cmpMgDecsn"):
        assert expected in reasons


def test_ksd_rows_carry_dates_only_and_are_degraded():
    split = kis_event(
        "kis_ksd",
        {"type": "rev-split", "row": {"sht_cd": "005930", "inter_bf_face_amt": "5000", "inter_af_face_amt": "100", "list_dt": "20261102"}},
    )
    bonus = kis_event(
        "kis_ksd",
        {"type": "bonus-issue", "row": {"record_date": "20261030", "right_dt": "20261029", "fix_rate": "0.5"}},
    )
    reduction = kis_event("kis_ksd", {"type": "cap-dcrs", "row": {"record_date": "20261006", "list_dt": "20261023"}})
    blank = kis_event("kis_ksd", {"type": "bonus-issue", "row": {"sht_cd": "005930"}})
    meeting = kis_event("kis_ksd", {"type": "sharehld-meet", "row": {}})
    out = raw_actions_from_events([split, bonus, reduction, blank, meeting])
    got = [(r["action_kind"], r["ratio_num"], r["ratio_den"], r["ex_date"], r["record_date"]) for r in out.rows]
    assert got == [
        ("SPLIT", 50, 1, "2026-11-02", None),
        ("BONUS_ISSUE", None, None, "2026-10-29", "2026-10-30"),
        ("CAPITAL_REDUCTION", None, None, "2026-10-23", "2026-10-06"),
    ]
    assert {r["quality"] for r in out.rows} == {"DEGRADED"}
    assert {r["availability_policy"] for r in out.rows} == {"EXACT"}
    assert sum(out.skipped.values()) == 2


def test_kis_us_rights_use_the_stated_announcement_date():
    eix = kis_event(
        "kis_us_rights",
        {"excd": "NYS", "symbol": "EIX", "row": {"anno_dt": "20260928", "ca_title": "현금배당", "div_lock_dt": "20261007", "record_dt": "20261007", "pay_dt": "20261031"}},
        instrument="US-000001803",
    )
    et = kis_event(
        "kis_us_rights",
        {"excd": "NYS", "symbol": "ET", "row": {"anno_dt": "20260928", "ca_title": "상장폐지", "delist_dt": "20261005"}},
        instrument="US-000001926",
    )
    split = kis_event("kis_us_rights", {"row": {"anno_dt": "20260928", "ca_title": "주식분할"}}, instrument="US-000000002")
    out = raw_actions_from_events([eix, et, split])
    dividend, delist = out.rows
    assert dividend["action_kind"] == "DIVIDEND"
    assert (dividend["ex_date"], dividend["record_date"], dividend["pay_date"]) == ("2026-10-07", "2026-10-07", "2026-10-31")
    assert dividend["cash_amount_raw"] is None and dividend["currency"] is None
    assert dividend["available_date"] == "2026-09-28" and dividend["available_at_ns"] is None
    assert dividend["ingested_at_ns"] == INGESTED, "our receipt stays for DELIVERY replay"
    assert delist["action_kind"] == "DELIST" and delist["ex_date"] == "2026-10-05"
    assert any("비율이 없다" in reason for reason in out.skipped)


def test_massive_fixtures_map_splits_and_dividends_exactly():
    splits = [
        {"execution_date": "2020-08-31", "id": "E1", "split_from": 1, "split_to": 4, "ticker": "AAPL"},
        {"execution_date": "2024-05-20", "id": "E2", "split_from": 10, "split_to": 1, "ticker": "FICT"},
        {"execution_date": "2024-05-20", "id": "E3", "split_from": 1, "split_to": 2, "ticker": "NOPE"},
    ]
    dividends = [
        {"cash_amount": 0.24, "currency": "USD", "declaration_date": "2023-08-03", "ex_dividend_date": "2023-08-11", "id": "D1", "pay_date": "2023-08-17", "record_date": "2023-08-14", "ticker": "AAPL"},
        {"cash_amount": 0.1, "currency": "USD", "ex_dividend_date": "2023-08-11", "id": "D2", "ticker": "FICT"},
    ]
    ids = {"AAPL": "US-000000001", "FICT": "US-000000789"}
    out = massive_actions(splits, dividends, resolve=ids.get, fetched_at_ns=INGESTED, source_revision="massive:fixture")
    got = [(r["action_kind"], r["ratio_num"], r["ratio_den"], r["ex_date"], r["cash_amount_raw"], r["cash_amount_scale"]) for r in out.rows]
    assert got == [
        ("SPLIT", 4, 1, "2020-08-31", None, None),
        ("REVERSE_SPLIT", 1, 10, "2024-05-20", None, None),
        ("DIVIDEND", None, None, "2023-08-11", 24, 2),
        ("DIVIDEND", None, None, "2023-08-11", 1, 1),
    ]
    # Splits carry no publication time: receipt. A declared dividend: that day.
    assert out.rows[0]["availability_policy"] == "EXACT"
    assert out.rows[2]["available_date"] == "2023-08-03"
    assert out.rows[3]["availability_policy"] == "EXACT"
    assert any("NOPE" in reason for reason in out.skipped)


def test_row_builder_refuses_two_availabilities():
    try:
        corporate_action_row(
            action_id="a",
            instrument_id="KR-000000001",
            action_kind="SPLIT",
            source_id="s",
            source_revision="r",
            ingested_at_ns=1,
            available_at_ns=1,
            available_date="2026-01-01",
        )
    except ValueError:
        return
    raise AssertionError("both availability forms accepted")


def test_output_is_deterministic():
    events = [
        dart_event("20260914000031", "fricDecsn", [{"bfic_tisstk_ostk": "100", "nstk_ostk_cnt": "50", "nstk_asstd": "2026년 10월 30일"}]),
        kis_event("kis_ksd", {"type": "rev-split", "row": {"inter_bf_face_amt": "500", "inter_af_face_amt": "100", "list_dt": "20261102"}}),
    ]
    assert raw_actions_from_events(events).rows == raw_actions_from_events(list(events)).rows
