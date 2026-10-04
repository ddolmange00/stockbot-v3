"""DAT-13 — `events.v1` → `corporate_actions.v1` RAW_EVENT 정규화(`stockbot_io.normalize.corporate_actions`).

입력 payload 는 2026-10-03 lake 에 실제로 커밋된 DART DS005·KIS 해외 권리 행의 모양 그대로다(코나아이 무상증자·STX 감자·
LIG 제3자배정·보령 물적분할·EIX 배당·ET 상장폐지). KSD 행은 2026-10-03 실 lake 에 커밋된 ``kis_ksd`` 행(아톤 액면분할 ·
미래산업 무상증자 · 형지I&C 유상증자 · 인바이오젠 감자 · 국일제지 감자율 1 · 삼양홀딩스 회사분할)의 칸 이름·값 표기 그대로다
(쓰지 않는 칸 일부는 뺐다).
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
    # 예탁원 상장일 칸의 표기(``list_dt``·``list_date``).
    assert parse_day("2023/09/06") == "2023-09-06" and parse_day("2023/02/30") is None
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
    priority = dart_event(
        "20260906000001",
        "piicDecsn",
        [{"bfic_tisstk_ostk": "1,000,000", "nstk_ostk_cnt": "100,000", "ic_mthn": "주주우선공모증자"}],
    )
    public = dart_event("20260907000001", "piicDecsn", [{"bfic_tisstk_ostk": "1,000,000", "nstk_ostk_cnt": "5", "ic_mthn": "일반공모증자"}])
    odd = dart_event("20260908000001", "piicDecsn", [{"bfic_tisstk_ostk": "1,000,000", "nstk_ostk_cnt": "5", "ic_mthn": "기타"}])
    physical = dart_event("20260915000070", "cmpDvDecsn", [{"ex_sm_r": "단순ㆍ물적분할"}])
    personal = dart_event("20260915000071", "cmpDvDecsn", [{"ex_sm_r": "인적분할"}])
    missing = dart_event("20260911000535", "crDecsn", None, status="SUPERSEDED")
    merger = dart_event("20260904000222", "cmpMgDecsn", [{}])
    out = raw_actions_from_events(
        [stx, paid, third_party, holders, priority, public, odd, physical, personal, missing, merger]
    )

    kinds = [(r["action_kind"], r["ratio_num"], r["ratio_den"], r["ex_date"]) for r in out.rows]
    assert kinds == [
        ("CAPITAL_REDUCTION", 1_483_953, 170_546_312, "2026-10-23"),
        ("RIGHTS", 6, 5, None),
        ("RIGHTS", 11, 10, None),
        ("SPINOFF", None, None, None),
    ]
    assert out.rows[0]["record_date"] == "2026-10-06"
    assert out.counts == {"CAPITAL_REDUCTION": 1, "RIGHTS": 2, "SPINOFF": 1}
    # 제3자배정·일반공모 = 권리락 없음 → 행 없음(가격계수 1, 시리즈를 자르지 않는다). 모르는 방식은 따로 센다.
    assert out.skipped["dart_ds005:piicDecsn: 제3자배정·일반공모 — 권리락 없음(가격계수 1, 행 없음 = 시리즈를 자르지 않는다)"] == 2
    assert out.skipped["dart_ds005:piicDecsn: 모르는 증자방식 '기타' — 행 없음"] == 1
    reasons = " | ".join(out.skipped)
    for expected in ("유상감자", "물적분할", "SUPERSEDED", "cmpMgDecsn"):
        assert expected in reasons


def test_dart_bonus_and_rights_issue_makes_two_actions():
    # 피씨엘 20230831000458 [기재정정] 유무상증자결정(실 lake): 유상 11,976,236 + 5,200,000(주주배정후 실권주 일반공모),
    # 무상 17,176,236(= 유상 뒤) + 34,352,472, 신주배정기준일 2023-09-15.
    event = dart_event(
        "20230831000458",
        "pifricDecsn",
        [
            {
                "piic_bfic_tisstk_ostk": "11,976,236",
                "piic_nstk_ostk_cnt": "5,200,000",
                "piic_ic_mthn": "주주배정후 실권주 일반공모",
                "fric_bfic_tisstk_ostk": "17,176,236",
                "fric_nstk_ostk_cnt": "34,352,472",
                "fric_nstk_ascnt_ps_ostk": "2",
                "fric_nstk_asstd": "2023년 09월 15일",
            }
        ],
    )
    out = raw_actions_from_events([event])
    got = [(r["action_id"], r["action_kind"], r["ratio_num"], r["ratio_den"], r["record_date"]) for r in out.rows]
    assert got == [
        ("dart_ds005:20230831000458:e0:piic", "RIGHTS", 4_294_059, 2_994_059, None),  # 17,176,236 / 11,976,236
        ("dart_ds005:20230831000458:e0:fric", "BONUS_ISSUE", 3, 1, "2023-09-15"),
    ]
    assert len({r["action_row_id"] for r in out.rows}) == 2


def test_ksd_rows_read_the_measured_fields():
    """2026-10-03 실 lake ``kis_ksd`` 행 모양 그대로 — 칸의 뜻은 같은 사건의 DART 세부와 짝지어 확정했다(정규화기 모듈 설명)."""
    split = kis_event(  # 아톤 2023: 액면 500 → 100, 변경상장일 2023/09/06
        "kis_ksd",
        {"type": "rev-split", "row": {"inter_af_face_amt": "000000100", "inter_bf_face_amt": "000000500", "isin_name": "아톤", "list_dt": "2023/09/06", "record_date": "20230828", "sht_cd": "158430", "td_stop_dt": "2023/08/25 ~ 2023/09/05"}},
    )
    pending = kis_event(  # 변경상장일이 아직 없는 병합(옴니시스템 2026) — 효력일 없는 행
        "kis_ksd",
        {"type": "rev-split", "row": {"inter_af_face_amt": "000002500", "inter_bf_face_amt": "000000500", "list_dt": "", "record_date": "20260928", "sht_cd": "057540"}},
    )
    bonus = kis_event(  # 미래산업 2023: 증자전 5,089,295 + 신주 25,340,475(DART 와 같은 수), 1주당 500 %
        "kis_ksd",
        {"type": "bonus-issue", "row": {"fix_rate": "500.00", "issue_stk_qty": "25340475", "list_date": "2023/09/04", "record_date": "20230818", "right_dt": "20230817", "sht_cd": "025560", "stk_kind": "01", "tot_issue_stk_qty": "5089295"}},
    )
    rights = kis_event(  # 형지I&C 2025: 확정발행가 1,371원. 신주 수 8,739,402 는 최종 발행 수(배정 28,500,000) → 비율로 안 쓴다.
        "kis_ksd",
        {"type": "paidin-capin", "row": {"disc_rate": "0.00", "fix_price": "1371", "fix_rate": "90.38", "issue_stk_qty": "8739402", "list_date": "2025/06/11", "record_date": "20250416", "right_dt": "20250415", "sht_cd": "011080", "stk_kind": "01", "tot_issue_stk_qty": "31541686"}},
    )
    unpriced = kis_event(  # 삼성바이오로직스 2026: 확정 전 발행가 "0" — 금액 없음. 신주 4.90 % ≥ 1주당 3.93 % → 배정 수(비율 있음)
        "kis_ksd",
        {"type": "paidin-capin", "row": {"fix_price": "0", "fix_rate": "3.93", "issue_stk_qty": "2270000", "record_date": "20261006", "right_dt": "20261002", "sht_cd": "207940", "tot_issue_stk_qty": "46290951"}},
    )
    reduction = kis_event(  # 인바이오젠 2023: 20:1 무상감자, 감자율 0.05(곱하기) — 비율은 DART 가 준다
        "kis_ksd",
        {"type": "cap-dcrs", "row": {"comp_way": "곱하기", "list_dt": "2023/10/23", "record_date": "20230922", "reduce_cap_rate": "0.05", "reduce_cap_type": "무상감자", "sht_cd": "101140", "stk_kind": "보통"}},
    )
    par_only = kis_event(  # 국일제지: 감자율 1(일반 주주 주식수 무변경) → 행 없음
        "kis_ksd",
        {"type": "cap-dcrs", "row": {"comp_way": "곱하기", "list_dt": "2024/02/22", "record_date": "20240108", "reduce_cap_rate": "1.00", "reduce_cap_type": "무상감자", "sht_cd": "078130"}},
    )
    spinoff = kis_event(  # 삼양홀딩스 2025 회사분할 — 존속회사 재상장일, 가치 비율 없음
        "kis_ksd",
        {"type": "merger-split", "row": {"list_dt": "20251124", "merge_rate": "0.96", "merge_type": "회사분할", "record_date": "20251031", "sht_cd": "000070"}},
    )
    absorb = kis_event("kis_ksd", {"type": "merger-split", "row": {"merge_type": "흡수합병", "record_date": "20260930", "sht_cd": "028080"}})
    blank = kis_event("kis_ksd", {"type": "bonus-issue", "row": {"sht_cd": "005930"}})
    meeting = kis_event("kis_ksd", {"type": "sharehld-meet", "row": {}})
    out = raw_actions_from_events(
        [split, pending, bonus, rights, unpriced, reduction, par_only, spinoff, absorb, blank, meeting]
    )
    got = [
        (r["action_kind"], r["ratio_num"], r["ratio_den"], r["ex_date"], r["record_date"], r["cash_amount_raw"], r["currency"])
        for r in out.rows
    ]
    assert got == [
        ("SPLIT", 5, 1, "2023-09-06", "2023-08-28", None, None),
        ("REVERSE_SPLIT", 1, 5, None, "2026-09-28", None, None),
        ("BONUS_ISSUE", 6_085_954, 1_017_859, "2023-08-17", "2023-08-18", None, None),  # 30,429,770 / 5,089,295
        ("RIGHTS", None, None, "2025-04-15", "2025-04-16", 1371, "KRW"),  # 최종 발행 수(0.31 < 0.95) → 비율 없음
        ("RIGHTS", 48_560_951, 46_290_951, "2026-10-02", "2026-10-06", None, None),
        ("CAPITAL_REDUCTION", None, None, "2023-10-23", "2023-09-22", None, None),
        ("SPINOFF", None, None, "2025-11-24", "2025-10-31", None, None),
    ]
    assert out.rows[3]["cash_amount_scale"] == 0
    assert {r["quality"] for r in out.rows} == {"HEALTHY"}
    assert {r["availability_policy"] for r in out.rows} == {"EXACT"}
    assert out.skipped["kis_ksd:cap-dcrs: 감자율 1(일반 주주 주식수 무변경) — 행 없음"] == 1
    assert out.skipped["kis_ksd:paidin-capin: 확정발행가 없음(0) — 발행가 없는 행"] == 1
    assert out.skipped["kis_ksd:rev-split: 변경상장일(list_dt) 아직 없음 — 효력일 없는 행"] == 1
    assert out.skipped["kis_ksd:merger-split:흡수합병: 존속회사 가격 기준 무변경 — 행 없음"] == 1
    assert out.skipped["kis_ksd:bonus-issue: 날짜 칸 없음"] == 1
    assert (
        out.skipped["kis_ksd:paidin-capin: 신주 수가 1주당 배정 % 보다 작다(최종 발행 수로 읽힌다) — 비율 없음"] == 1
    )


def test_ksd_rights_ratio_only_from_an_allocation_count():
    """DAT-13d: 예탁원 유상증자의 신주 수는 배정 수이거나 청약 뒤 최종 발행 수다. 1주당 배정 %(``fix_rate``)와 맞으면
    발행사 단위 비율(증자전 + 신주 : 증자전), 모자라면 비율 없음. 행 모양 = 2026-10-04 실 lake ``kis_ksd`` payload."""
    allocated = kis_event(  # 휴림에이텍 2026: 6,000,000 / 9,988,331 = 60.07 % ↔ 1주당 60.41 % (자기주식 몫만큼 낮다)
        "kis_ksd",
        {"type": "paidin-capin", "row": {"disc_rate": "0.00", "fix_price": "4210", "fix_rate": "60.41", "isin_name": "휴림에이텍", "issue_stk_qty": "6000000", "list_date": "", "record_date": "20261109", "right_dt": "20261106", "sht_cd": "078590", "stk_kind": "01", "sub_term": "2026/12/14 ~ 2026/12/15", "sub_term_ft": "20261214", "tot_issue_stk_qty": "9988331"}},
    )
    no_rate = kis_event(  # 1주당 배정 % 칸이 비면 맞춰 볼 수 없다 → 비율 없음
        "kis_ksd",
        {"type": "paidin-capin", "row": {"fix_price": "4210", "fix_rate": "", "issue_stk_qty": "6000000", "record_date": "20261109", "right_dt": "20261106", "sht_cd": "078590", "tot_issue_stk_qty": "9988331"}},
    )
    out = raw_actions_from_events([allocated, no_rate])
    got = [(r["ratio_num"], r["ratio_den"], r["cash_amount_raw"]) for r in out.rows]
    assert got == [(15_988_331, 9_988_331, 4210), (None, None, 4210)]
    assert out.skipped["kis_ksd:paidin-capin: 증자전·신주 수·1주당 배정 % 중 없는 칸 — 비율 없음"] == 1
    # 경계: 배정 % 의 정확히 0.95 배는 통과, 그 아래는 아니다.
    edge = {"fix_price": "1000", "issue_stk_qty": "95", "record_date": "20121130", "right_dt": "20121129", "sht_cd": "078590", "tot_issue_stk_qty": "1000"}
    at = raw_actions_from_events([kis_event("kis_ksd", {"type": "paidin-capin", "row": {**edge, "fix_rate": "10.00"}})])
    under = raw_actions_from_events([kis_event("kis_ksd", {"type": "paidin-capin", "row": {**edge, "fix_rate": "10.01"}})])
    assert (at.rows[0]["ratio_num"], at.rows[0]["ratio_den"]) == (219, 200)
    assert under.rows[0]["ratio_num"] is None
    # 우선주 행(현대건설1우 2021 실 payload: 우선주 증자전 98,856 에 보통주 신주 955,837)과 맞지 않는 수(배정 %의 2배 초과)는
    # 비율 없음 — 발행가·날짜는 그대로.
    preferred = {"fix_price": "88100", "fix_rate": "1.70", "isin_name": "현대건설1우", "issue_stk_qty": "955837", "record_date": "20210902", "right_dt": "20210901", "sht_cd": "000725", "stk_kind": "02", "tot_issue_stk_qty": "98856"}
    pref = raw_actions_from_events([kis_event("kis_ksd", {"type": "paidin-capin", "row": preferred})])
    alien = raw_actions_from_events([kis_event("kis_ksd", {"type": "paidin-capin", "row": {**preferred, "stk_kind": "01"}})])
    assert pref.rows[0]["ratio_num"] is None and pref.rows[0]["cash_amount_raw"] == 88100
    assert pref.skipped["kis_ksd:paidin-capin: 보통주가 아닌 행(stk_kind) — 비율 없음"] == 1
    assert alien.rows[0]["ratio_num"] is None
    assert alien.skipped["kis_ksd:paidin-capin: 신주 수가 1주당 배정 % 와 맞지 않는다(다른 주식) — 비율 없음"] == 1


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
        kis_event("kis_ksd", {"type": "rev-split", "row": {"inter_bf_face_amt": "500", "inter_af_face_amt": "100", "list_dt": "2026/11/02"}}),
    ]
    assert raw_actions_from_events(events).rows == raw_actions_from_events(list(events)).rows
