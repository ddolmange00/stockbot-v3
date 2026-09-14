"""관세청 순별 수출입 축(trade/observe/providers/customs_trade.py) 계약 테스트 — 네트워크 0.

## fixture 출처 (지어내지 않는다)

  · ``tests/fixtures/customs_gateway_key_error_observed.xml`` — **fixture_provenance: LIVE**.
    2026-08-02 무인증 probe 실응답 원문(HTTP 403 + ``OpenAPI_ServiceResponse`` 오류 봉투).
    같은 요청을 없는 경로로 보내면 ``NO_OPENAPI_SERVICE_ERROR`` 가 오므로, 이 응답은 "4개 서비스
    경로는 실재하고 키만 없다"는 증거다.
  · ``tests/fixtures/customs_tenday_export_item_live.xml`` — **fixture_provenance: LIVE**.
    2026-08-03 첫 라이브 콜 실응답 원문(202606~202608 · 6 레코드). 실측 확정 형상 =
    ``priodMon``=YYYYMM · ``priodDt``=누적 범위 문자열("01~10"/"01~20"/"01~<말일>") ·
    금액=콤마+선행공백 문자열(천 달러) · 접두사=item.

성공 응답 fixture 가 문서 기반이므로, 이 테스트들은 **필드명이 맞다는 것을 증명하지 않는다**. 증명하는
것은 "문서대로의 응답이 오면 우리가 옳게 읽는가"와 "문서와 달라도 조용히 거짓말하지 않는가"다.

## 잠그는 계약

  · 실관측 게이트웨이 오류 봉투 판별(데이터 아님) · 서비스 부재 코드 구분 · 키 마스킹
  · 봉투 무가정 파싱(다른 봉투·다른 필드 접두사에서도 같은 레코드)
  · ``priodDt`` **두 해석 모두 대응**: 누적/이산 자동 판정 + 경계는 UNDETERMINED + 판정 불일치는 보류
  · 전년비 = **같은 (월, priodDt) 슬롯 매칭**(구간 의미 미확정과 무관하게 성립)
  · 라벨 미확인 슬롯은 라벨을 비우고 순위에서 제외(총계와 국가를 섞지 않는다)
  · 결측/음수/범위 밖 금액은 행째 폐기(0 강등 금지) · 응답 잘림(totalCount) 가시화
  · 키 미설정 = NOT_CONFIGURED 정직 표기(값 날조 0) · 데이터셋별 실패 격리 · 조회 예산
  · fetch 예외·오류 사유에 **키가 실리지 않는다** · 인코딩 키 이중 인코딩 방지
"""
from __future__ import annotations

from datetime import UTC, date, datetime
from pathlib import Path

import pytest

from stockbot.markets.kr.sources import customs_trade as ct

_FIXTURES = Path(__file__).resolve().parents[1] / "fixtures"
_LIVE_TENDAY = _FIXTURES / "customs_tenday_export_item_live.xml"
_GATEWAY_ERROR = _FIXTURES / "customs_gateway_key_error_observed.xml"
_NOW = datetime(2026, 7, 25, 1, 0, tzinfo=UTC)       # KST 2026-07-25 10:00


def _dataset(key: str) -> ct.CustomsDataset:
    return next(item for item in ct.DATASETS if item.key == key)


def _live_tenday_xml() -> str:
    return _LIVE_TENDAY.read_text(encoding="utf-8")


def _items_xml(rows: list[dict[str, object]], *, prefix: str = "item") -> str:
    """문서 필드명 형상 그대로의 합성 응답(테스트가 값·구간만 바꾼다)."""
    blocks = []
    for row in rows:
        amounts = row.get("amounts") or {}
        assert isinstance(amounts, dict)
        fields = "".join(
            f"<{prefix}UsdAmt{code}>{value}</{prefix}UsdAmt{code}>"
            for code, value in amounts.items()
        )
        blocks.append(
            f"<item><priodYear>{row['year']}</priodYear><priodMon>{row['month']}</priodMon>"
            f"<priodDt>{row['slot']}</priodDt>{fields}</item>"
        )
    return (
        '<?xml version="1.0" encoding="UTF-8"?><response>'
        "<header><resultCode>00</resultCode><resultMsg>NORMAL SERVICE.</resultMsg></header>"
        f"<body><items>{''.join(blocks)}</items></body></response>"
    )


def _three_slots(year: int, month: int, values: list[float], *, slots=("1", "2", "3")) -> list[dict]:
    return [
        {"year": year, "month": month, "slot": slot, "amounts": {"00": value, "01": value / 2}}
        for slot, value in zip(slots, values, strict=True)
    ]


# ══════════════════════════════════════════════════════════════════════════════════════
# 1. 실관측 오류 봉투 (LIVE fixture)
# ══════════════════════════════════════════════════════════════════════════════════════

def test_observed_gateway_key_error_is_an_error_not_data():
    """키 없는 실응답(403 + 오류 봉투)은 데이터가 아니다 — 코드와 행동지침이 사유에 실린다."""
    parsed = ct.parse_trade_response(
        _GATEWAY_ERROR.read_text(encoding="utf-8"), dataset=_dataset("export_item")
    )

    assert parsed.records == ()
    assert parsed.error_code == "SERVICE_KEY_IS_NOT_REGISTERED_ERROR"
    assert "활용신청" in parsed.error and "reasonCode=30" in parsed.error


def test_missing_service_path_error_is_distinguished_from_a_key_error():
    """없는 경로는 다른 코드로 온다(2026-08-02 대조 probe) — 경로 오타와 키 문제를 섞지 않는다."""
    payload = (
        '<?xml version="1.0" encoding="UTF-8"?><OpenAPI_ServiceResponse><cmmMsgHeader>'
        "<errMsg>NO_OPENAPI_SERVICE_ERROR</errMsg>"
        "<returnAuthMsg>해당 오픈API 서비스가 없거나 폐기됨</returnAuthMsg>"
        "<returnReasonCode>12</returnReasonCode></cmmMsgHeader></OpenAPI_ServiceResponse>"
    )
    parsed = ct.parse_trade_response(payload, dataset=_dataset("export_item"))

    assert parsed.error_code == "NO_OPENAPI_SERVICE_ERROR"
    assert "경로" in parsed.error


def test_result_code_failure_envelope_is_an_error():
    """표준 봉투의 resultCode 실패(00 아님)도 데이터로 읽지 않는다."""
    payload = (
        "<response><header><resultCode>22</resultCode>"
        "<resultMsg>LIMITED NUMBER OF SERVICE REQUESTS EXCEEDS ERROR</resultMsg></header>"
        "<body><items/></body></response>"
    )
    parsed = ct.parse_trade_response(payload, dataset=_dataset("export_item"))

    assert parsed.records == () and parsed.error_code == "22"
    assert "resultCode=22" in parsed.error


def test_secretish_tokens_are_redacted_but_korean_survives():
    """오류 메시지에 요청 URL 이 섞여도 키처럼 보이는 토큰은 마스킹한다(마지막 방어선)."""
    masked = ct.redact_secretish("조회 실패 serviceKey=AbCd1234%2BefGh5678ijKlMnOp 입니다")

    assert "AbCd1234" not in masked and "[REDACTED]" in masked
    assert "조회 실패" in masked and "입니다" in masked


# ══════════════════════════════════════════════════════════════════════════════════════
# 2. 문서 스키마 파싱 · 봉투 무가정
# ══════════════════════════════════════════════════════════════════════════════════════

def test_live_fixture_parses_into_period_records():
    """실응답(LIVE fixture)이 구간 레코드로 나온다 — priodMon=YYYYMM·누적 범위 슬롯·콤마 금액 전부 실형상."""
    parsed = ct.parse_trade_response(_live_tenday_xml(), dataset=_dataset("export_item"))

    assert parsed.error is None and parsed.dropped == 0
    assert [(r.year, r.month, r.slot) for r in parsed.records] == [
        (2026, 6, "01~10"), (2026, 6, "01~20"), (2026, 6, "01~30"),
        (2026, 7, "01~10"), (2026, 7, "01~20"), (2026, 7, "01~31"),
    ]
    latest = ct.latest_record(parsed.records)
    assert latest is not None and latest.amounts["01"] == 41_171_955.0
    # 접두사는 상수가 아니라 응답에서 읽는다(실측 = 국가별 데이터셋도 item 접두사).
    assert parsed.field_prefix == "item"
    assert parsed.total_count == 6


def test_yyyymm_priodmon_is_cross_checked_against_priodyear():
    """priodMon=YYYYMM(실형상)은 priodYear 와 일치할 때만 월을 취하고, 불일치는 폐기한다."""
    ok = ct.parse_trade_response(_items_xml([
        {"year": 2026, "month": "202607", "slot": "01~10", "amounts": {"00": 1000.0}},
    ]), dataset=_dataset("export_item"))
    assert [(r.year, r.month) for r in ok.records] == [(2026, 7)]

    mismatch = ct.parse_trade_response(_items_xml([
        {"year": 2025, "month": "202607", "slot": "01~10", "amounts": {"00": 1000.0}},
    ]), dataset=_dataset("export_item"))
    assert mismatch.records == () and mismatch.dropped == 1


def test_parser_does_not_assume_the_response_envelope_or_field_prefix():
    """봉투와 접두사가 달라도 같은 레코드가 나온다 — 형상 변경에 파서가 죽지 않는다."""
    payload = (
        "<result><list>"
        "<trade><priodYear>2026</priodYear><priodMon>07</priodMon><priodDt>2</priodDt>"
        "<cntyUsdAmt01>1234</cntyUsdAmt01><cntyUsdAmt02>5678</cntyUsdAmt02></trade>"
        "</list></result>"
    )
    parsed = ct.parse_trade_response(payload, dataset=_dataset("export_country"))

    assert parsed.error is None and len(parsed.records) == 1
    assert parsed.records[0].amounts == {"01": 1234.0, "02": 5678.0}
    assert parsed.records[0].fields["01"] == "cntyUsdAmt01"
    assert parsed.field_prefix == "cnty"


def test_broken_amounts_are_dropped_not_zeroed():
    """결측('-')·음수·범위 밖 금액은 행째 버린다 — 0 으로 강등하면 화면이 거짓 사실을 말한다."""
    payload = (
        "<response><body><items><item>"
        "<priodYear>2026</priodYear><priodMon>07</priodMon><priodDt>1</priodDt>"
        "<itemUsdAmt00>1000</itemUsdAmt00><itemUsdAmt01>-5</itemUsdAmt01>"
        "<itemUsdAmt02>-</itemUsdAmt02><itemUsdAmt03>9e30</itemUsdAmt03>"
        "</item></items></body></response>"
    )
    parsed = ct.parse_trade_response(payload, dataset=_dataset("export_item"))

    assert parsed.records[0].amounts == {"00": 1000.0}
    assert parsed.dropped == 3


def test_records_without_period_identity_are_dropped():
    """구간 신원(연·월)이 없는 행은 시계열에 실을 수 없다 — 버리고 건수를 남긴다."""
    payload = (
        "<response><body><items>"
        "<item><itemUsdAmt00>1000</itemUsdAmt00></item>"
        "<item><priodYear>2026</priodYear><priodMon>13</priodMon><priodDt>1</priodDt>"
        "<itemUsdAmt00>2000</itemUsdAmt00></item>"
        "</items></body></response>"
    )
    parsed = ct.parse_trade_response(payload, dataset=_dataset("export_item"))

    assert parsed.records == () and parsed.dropped == 2
    assert "관측 0건" in parsed.error


def test_tag_case_drift_hides_neither_the_error_nor_the_records():
    """태그 표기가 흔들려도 오류 봉투와 레코드를 놓치지 않는다(표기 드리프트 = 침묵 실패 경로)."""
    error = (
        "<OpenAPI_ServiceResponse><cmmMsgHeader>"
        "<ERRMSG>SERVICE_KEY_IS_NOT_REGISTERED_ERROR</ERRMSG>"
        "<RETURNREASONCODE>30</RETURNREASONCODE></cmmMsgHeader></OpenAPI_ServiceResponse>"
    )
    parsed_error = ct.parse_trade_response(error, dataset=_dataset("export_item"))
    assert parsed_error.error_code == "SERVICE_KEY_IS_NOT_REGISTERED_ERROR"

    upper = (
        "<response><body><items><item>"
        "<PRIODYEAR>2026</PRIODYEAR><PRIODMON>07</PRIODMON><PRIODDT>1</PRIODDT>"
        "<ITEMUSDAMT01>500</ITEMUSDAMT01></item></items>"
        "<TOTALCOUNT>1</TOTALCOUNT></body></response>"
    )
    parsed = ct.parse_trade_response(upper, dataset=_dataset("export_item"))
    assert parsed.error is None and parsed.total_count == 1
    assert parsed.records[0].amounts == {"01": 500.0}
    # field 는 **관측된 원문 표기** 그대로 남긴다(소문자로 정규화해 실제 태그를 지우지 않는다).
    assert parsed.records[0].fields["01"] == "ITEMUSDAMT01"


def test_empty_and_non_xml_bodies_are_honest_errors():
    for body in ("", "   ", "<not-xml"):
        parsed = ct.parse_trade_response(body, dataset=_dataset("export_item"))
        assert parsed.records == () and parsed.error


# ══════════════════════════════════════════════════════════════════════════════════════
# 3. priodDt 의미 — 두 해석 모두 대응
# ══════════════════════════════════════════════════════════════════════════════════════

def test_cumulative_encoding_is_inferred_from_the_data():
    """1x → 2x → 3x 로 커지고 단조증가면 누적이다(근거 수치를 사유에 남긴다)."""
    parsed = ct.parse_trade_response(_live_tenday_xml(), dataset=_dataset("export_item"))
    verdict, reason = ct.infer_period_semantics(parsed.records)

    assert verdict == ct.SEMANTICS_CUMULATIVE
    assert "배율 중앙값 3.22" in reason and "단조증가 비율 1.00" in reason


def test_discrete_encoding_is_inferred_from_the_data():
    """세 구간이 같은 규모면 이산이다 — 구간 라벨을 누적으로 잘못 읽지 않는다."""
    payload = _items_xml(
        _three_slots(2026, 6, [1_000_000, 1_100_000, 1_200_000])
        + _three_slots(2026, 7, [1_050_000, 1_000_000, 1_150_000])
    )
    parsed = ct.parse_trade_response(payload, dataset=_dataset("export_item"))
    verdict, reason = ct.infer_period_semantics(parsed.records)

    assert verdict == ct.SEMANTICS_DISCRETE and "이산 판정" in reason


def test_semantics_stays_undetermined_between_the_bands():
    """경계 사이(≈2배)는 판정하지 않는다 — 애매한 것을 확정으로 표시하지 않는다."""
    payload = _items_xml(_three_slots(2026, 6, [1_000_000, 1_500_000, 2_000_000]))
    parsed = ct.parse_trade_response(payload, dataset=_dataset("export_item"))
    verdict, reason = ct.infer_period_semantics(parsed.records)

    assert verdict == ct.SEMANTICS_UNDETERMINED and "판정 보류" in reason


def test_semantics_undetermined_without_a_complete_month():
    """완결 월이 없으면 판정 자체를 하지 않는다(표본 부족을 근거로 명시)."""
    payload = _items_xml(_three_slots(2026, 7, [1.0, 2.0, 3.0])[:2])
    parsed = ct.parse_trade_response(payload, dataset=_dataset("export_item"))
    verdict, reason = ct.infer_period_semantics(parsed.records)

    assert verdict == ct.SEMANTICS_UNDETERMINED and "표본 0" in reason


def test_combine_semantics_refuses_to_pick_when_datasets_disagree():
    """데이터셋 판정이 어긋나면 한쪽을 고르지 않는다(조용한 확정 금지)."""
    verdict, reason = ct.combine_semantics(
        [(ct.SEMANTICS_CUMULATIVE, "a"), (ct.SEMANTICS_DISCRETE, "b")]
    )
    assert verdict == ct.SEMANTICS_UNDETERMINED and "불일치" in reason

    agreed, agreed_reason = ct.combine_semantics(
        [(ct.SEMANTICS_CUMULATIVE, "a"), (ct.SEMANTICS_UNDETERMINED, "b")]
    )
    assert agreed == ct.SEMANTICS_CUMULATIVE and agreed_reason == "a"


def test_period_label_never_invents_a_day_range():
    """구간 라벨에 일자 범위를 지어내지 않는다 — 원문 토큰을 보여주고 의미는 판정 결과로 붙인다."""
    assert ct.period_label(2026, 7, "2") == "2026-07 순별 2"
    assert "구간 미표기" in ct.period_label(2026, 7, "")
    assert "누적" in ct.period_note(ct.SEMANTICS_CUMULATIVE)
    assert "개별" in ct.period_note(ct.SEMANTICS_DISCRETE)
    assert "미확정" in ct.period_note(ct.SEMANTICS_UNDETERMINED)


# ══════════════════════════════════════════════════════════════════════════════════════
# 4. 전년동기 대비 — 같은 (월, 구간) 슬롯 매칭
# ══════════════════════════════════════════════════════════════════════════════════════

@pytest.mark.parametrize("slots", [("1", "2", "3"), ("10", "20", "31")])
def test_yoy_matches_the_same_month_and_slot_under_either_encoding(slots):
    """구간 토큰이 1/2/3 이든 10/20/31 이든 **같은 슬롯끼리** 비교한다 — 의미 미확정과 무관하다."""
    current = ct.parse_trade_response(
        _items_xml(_three_slots(2026, 7, [100.0, 200.0, 300.0], slots=slots)),
        dataset=_dataset("export_item"),
    )
    prior = ct.parse_trade_response(
        _items_xml(_three_slots(2025, 7, [50.0, 160.0, 250.0], slots=slots)),
        dataset=_dataset("export_item"),
    )
    latest = ct.latest_record(current.records)
    assert latest is not None and latest.slot == slots[-1]

    matched = ct.match_prior_year(prior.records, latest)
    assert matched is not None and matched.year == 2025 and matched.slot == slots[-1]

    rows = {
        row.code: row
        for row in ct.build_slot_rows(_dataset("export_item"), latest, matched)
    }
    assert rows["00"].value == 300.0 and rows["00"].prior_value == 250.0
    assert rows["00"].yoy_pct == 20.0


def test_prior_year_with_a_different_slot_is_not_matched():
    """전년의 **다른 구간**을 같은 구간인 척 비교하지 않는다(구간 어긋난 비교 = 거짓 YoY)."""
    prior = ct.parse_trade_response(
        _items_xml(_three_slots(2025, 7, [50.0, 60.0, 70.0], slots=("1", "2", "3"))),
        dataset=_dataset("export_item"),
    )
    target = ct.CustomsRecord(year=2026, month=7, slot="9", amounts={"00": 1.0}, fields={})

    assert ct.match_prior_year(prior.records, target) is None


def test_missing_prior_year_leaves_yoy_blank_with_a_reason():
    """전년 관측이 없으면 값을 만들지 않고 사유를 남긴다(빈칸을 숨기지 않는다)."""
    current = ct.parse_trade_response(_live_tenday_xml(), dataset=_dataset("export_item"))
    observation = ct.build_dataset_observation(
        _dataset("export_item"), current=current, prior=None
    )

    assert observation.status == ct.STATUS_OBSERVED
    assert observation.prior_period_label is None
    row = next(row for row in observation.rows if row.code == "01")
    assert row.value == 41_171_955.0 and row.prior_value is None and row.yoy_pct is None
    assert "전년" in (row.blank_reason or "")
    assert "전년" in (observation.blank_reason or "")


def test_zero_prior_value_does_not_divide_by_zero():
    latest = ct.CustomsRecord(year=2026, month=7, slot="1", amounts={"01": 10.0}, fields={})
    prior = ct.CustomsRecord(year=2025, month=7, slot="1", amounts={"01": 0.0}, fields={})

    row = next(
        item for item in ct.build_slot_rows(_dataset("export_item"), latest, prior)
        if item.code == "01"
    )
    assert row.yoy_pct is None and "0 이하" in (row.blank_reason or "")


# ══════════════════════════════════════════════════════════════════════════════════════
# 5. 슬롯 라벨 정직성 · 순위
# ══════════════════════════════════════════════════════════════════════════════════════

def test_confirmed_slots_rank_and_the_total_is_kept_out_of_the_ranking():
    """총계(00)는 품목 순위에 섞이지 않고, 순위는 확인된 라벨에만 매긴다."""
    current = ct.parse_trade_response(_live_tenday_xml(), dataset=_dataset("export_item"))
    latest = ct.latest_record(current.records)
    rows = ct.build_slot_rows(_dataset("export_item"), latest, None)

    assert rows[0].code == "00" and rows[0].is_total and rows[0].rank is None
    ranked = [row.code for row in rows if row.rank is not None]
    assert ranked[:3] == ["01", "03", "04"]      # 반도체 > 승용차 > 석유제품(2026-07 실측)
    assert all(row.label_status == ct.LABEL_CONFIRMED for row in rows)


def test_unknown_slots_keep_an_empty_label_and_stay_out_of_the_ranking():
    """미확인 슬롯은 라벨을 **비우고** 순위에서 뺀다 — 총계일 수 있어 국가와 섞지 않는다."""
    payload = _items_xml(
        [{
            "year": 2026, "month": 7, "slot": "1",
            "amounts": {"00": 9_000.0, "01": 3_000.0, "07": 2_000.0},
        }],
        prefix="cnty",
    )
    current = ct.parse_trade_response(payload, dataset=_dataset("export_country"))
    observation = ct.build_dataset_observation(
        _dataset("export_country"), current=current, prior=None
    )
    rows = {row.code: row for row in observation.rows}

    assert rows["01"].label == "중국" and rows["01"].label_status == ct.LABEL_CONFIRMED
    assert rows["01"].rank == 1
    # 07 = 라벨 미확인 슬롯 → 라벨 없음·순위 없음(값은 그대로 보인다).
    assert rows["07"].label is None and rows["07"].label_status == ct.LABEL_UNKNOWN
    assert rows["07"].rank is None and rows["07"].value == 2_000.0
    assert "라벨 미확인" in (rows["07"].blank_reason or "")
    # 국가별 00 = 총계 확정(2026-08-03 실측: 품목별 00 과 값 일치) — 순위에 섞이지 않는다.
    assert rows["00"].label_status == ct.LABEL_CONFIRMED and rows["00"].is_total is True
    assert rows["00"].rank is None
    assert "라벨 미확인 슬롯" in (observation.blank_reason or "")


def test_truncated_response_is_visible_through_total_count():
    """totalCount 가 관측보다 크면 잘림을 사유로 드러낸다(조용히 일부만 그리지 않는다)."""
    payload = (
        '<?xml version="1.0" encoding="UTF-8"?><response><body><items>'
        "<item><priodYear>2026</priodYear><priodMon>07</priodMon><priodDt>1</priodDt>"
        "<itemUsdAmt00>1000</itemUsdAmt00></item>"
        "</items><totalCount>90</totalCount></body></response>"
    )
    current = ct.parse_trade_response(payload, dataset=_dataset("export_item"))
    observation = ct.build_dataset_observation(
        _dataset("export_item"), current=current, prior=None
    )

    assert observation.total_count == 90
    assert "잘림 의심" in (observation.blank_reason or "")


def test_highlights_keep_their_rows_when_a_dataset_is_missing():
    """대상 데이터셋이 없어도 1면 지표 행은 사라지지 않고 사유를 갖는다."""
    highlights = ct.build_highlights((), semantics=ct.SEMANTICS_UNDETERMINED)

    assert [item.key for item in highlights] == [key for key, _, _, _ in ct.HIGHLIGHTS]
    assert all(item.value is None and item.blank_reason for item in highlights)


# ══════════════════════════════════════════════════════════════════════════════════════
# 6. 요청 경로 · 키 취급
# ══════════════════════════════════════════════════════════════════════════════════════

def test_month_window_and_prior_year_shift():
    assert ct.month_window(date(2026, 7, 25), 3) == ("202605", "202607")
    assert ct.shift_yymm("202605", -12) == "202505"
    assert ct.shift_yymm("202601", -1) == "202512"
    assert ct.shift_yymm("bad", -12) is None


def test_request_params_only_send_the_verified_parameters():
    """조사에서 확인된 2개만 보낸다 — 확인 안 된 파라미터를 추측해 붙이지 않는다."""
    assert ct.request_params("202605", "202607") == {
        "strtYymm": "202605", "endYymm": "202607",
    }


def test_normalize_service_key_avoids_double_encoding():
    """인코딩 키를 그대로 쓰면 %252B 가 되어 '등록되지 않은 서비스키' 로 튕긴다 — 한 번만 푼다."""
    assert ct.normalize_service_key("abc%2Bdef%3D") == "abc+def="
    assert ct.normalize_service_key("abc+def=") == "abc+def="
    assert ct.normalize_service_key("  plainkey  ") == "plainkey"


def test_fetch_passes_the_key_as_a_parameter_and_returns_error_bodies(monkeypatch):
    """키는 파라미터로만 나가고, 403 이어도 **오류 봉투 본문**을 돌려준다(사유가 사라지지 않게)."""
    import httpx

    seen: dict[str, object] = {}

    class _Response:
        def __init__(self, status: int, text: str) -> None:
            self.status_code = status
            self.text = text

        def raise_for_status(self) -> None:
            raise RuntimeError("should not be reached for xml bodies")

    class _Client:
        def __init__(self, **kwargs) -> None:
            seen["timeout"] = kwargs.get("timeout")

        def __enter__(self):
            return self

        def __exit__(self, *_exc) -> None:
            return None

        def get(self, url, params=None):
            seen["url"] = url
            seen["params"] = dict(params or {})
            return _Response(403, _GATEWAY_ERROR.read_text(encoding="utf-8"))

    monkeypatch.setattr(httpx, "Client", _Client)
    fetch = ct.build_customs_fetch("secret%2Bkey")
    body = fetch("prlstMmUtPrviExpAcrs/getPrlstMmUtPrviExpAcrs", {"strtYymm": "202601"})

    assert "SERVICE_KEY_IS_NOT_REGISTERED_ERROR" in body
    assert "secret" not in str(seen["url"])                    # URL 에 키가 없다
    assert seen["params"]["serviceKey"] == "secret+key"        # 디코딩 형태로 한 번만 인코딩된다
    assert seen["params"]["strtYymm"] == "202601"


def test_fetch_error_never_carries_the_url_or_the_key(monkeypatch):
    """전송 예외 메시지에는 요청 URL(=키)이 들어 있다 — 클래스명만 남기고 버린다."""
    import httpx

    class _Boom:
        def __init__(self, **_kwargs) -> None:
            pass

        def __enter__(self):
            return self

        def __exit__(self, *_exc) -> None:
            return None

        def get(self, url, params=None):
            raise RuntimeError(f"connect failed for {url}?serviceKey=SUPERSECRETKEY123456")

    monkeypatch.setattr(httpx, "Client", _Boom)
    fetch = ct.build_customs_fetch("SUPERSECRETKEY123456")

    with pytest.raises(ct.CustomsFetchError) as excinfo:
        fetch("prlstMmUtPrviExpAcrs/getPrlstMmUtPrviExpAcrs", {})

    detail = str(excinfo.value)
    assert "SUPERSECRETKEY123456" not in detail and "apis.data.go.kr" not in detail
    assert "RuntimeError" in detail


# ══════════════════════════════════════════════════════════════════════════════════════
# 7. Provider — 키 미설정·실패 격리·예산
# ══════════════════════════════════════════════════════════════════════════════════════

def test_provider_without_a_key_is_not_configured_and_invents_nothing():
    """키가 없으면 네트워크 0 · 값 날조 0 — 행과 사유는 남는다."""
    snapshot = ct.CustomsTradeProvider(fetch=None).snapshot(now=_NOW)

    assert snapshot.status == ct.STATUS_NOT_CONFIGURED
    assert snapshot.blank_reason == ct.NOT_CONFIGURED_REASON
    assert len(snapshot.datasets) == len(ct.DATASETS)
    assert all(item.status == ct.STATUS_EMPTY for item in snapshot.datasets)
    assert all(item.blank_reason == ct.NOT_CONFIGURED_REASON for item in snapshot.datasets)
    # 헤드라인 행은 키가 없어도 사라지지 않는다(빈 패널 위장 금지).
    assert snapshot.headline is not None and snapshot.headline.value is None
    assert snapshot.headline.blank_reason
    assert snapshot.period_semantics == ct.SEMANTICS_UNDETERMINED


def test_provider_requests_current_and_prior_year_windows():
    """당해 창 + 전년 같은 창 2콜/데이터셋. 창은 최근 3개월이다."""
    calls: list[tuple[str, dict[str, str]]] = []
    doc = _live_tenday_xml()
    # 전년 응답 합성: priodYear 와 priodMon(YYYYMM — 실형상) 둘 다 전년으로(교차검증 가드 통과).
    prior_doc = doc.replace("<priodYear>2026</priodYear>", "<priodYear>2025</priodYear>").replace(
        "<priodMon>2026", "<priodMon>2025"
    )

    def _fetch(path, params):
        calls.append((path, dict(params)))
        return prior_doc if params["strtYymm"].startswith("2025") else doc

    provider = ct.CustomsTradeProvider(fetch=_fetch, datasets=ct.DATASETS[:1])
    snapshot = provider.snapshot(now=_NOW)

    assert [params for _, params in calls] == [
        {"strtYymm": "202605", "endYymm": "202607"},
        {"strtYymm": "202505", "endYymm": "202507"},
    ]
    assert calls[0][0] == "prlstMmUtPrviExpAcrs/getPrlstMmUtPrviExpAcrs"
    assert snapshot.status == ct.STATUS_OBSERVED
    observation = snapshot.datasets[0]
    assert observation.period_label == "2026-07 순별 01~31"
    assert observation.prior_period_label == "2025-07 순별 01~31"
    assert snapshot.headline is not None
    assert snapshot.headline.label == "반도체" and snapshot.headline.yoy_pct == 0.0


def test_provider_skips_the_prior_call_when_the_current_window_is_empty():
    """이번 구간이 없으면 전년 조회는 낭비다 — 콜을 아끼고 사유만 남긴다."""
    calls: list[str] = []

    def _fetch(path, params):
        calls.append(params["strtYymm"])
        return _GATEWAY_ERROR.read_text(encoding="utf-8")

    provider = ct.CustomsTradeProvider(fetch=_fetch, datasets=ct.DATASETS[:1])
    snapshot = provider.snapshot(now=_NOW)

    assert calls == ["202605"]
    assert snapshot.status == ct.STATUS_EMPTY
    assert "SERVICE_KEY_IS_NOT_REGISTERED_ERROR" in snapshot.datasets[0].blank_reason
    assert snapshot.blank_reason and "전 데이터셋 결손" in snapshot.blank_reason


def test_provider_isolates_a_broken_dataset():
    """한 데이터셋이 터져도 나머지는 산다(축별 실패 격리)."""
    doc = _live_tenday_xml()

    def _fetch(path, params):
        if path.startswith("cnty"):
            raise ct.CustomsFetchError("ConnectTimeout")
        return doc

    provider = ct.CustomsTradeProvider(fetch=_fetch, datasets=ct.DATASETS[:2])
    snapshot = provider.snapshot(now=_NOW)

    by_key = {item.key: item for item in snapshot.datasets}
    assert by_key["export_item"].status == ct.STATUS_OBSERVED
    assert by_key["export_country"].status == ct.STATUS_EMPTY
    assert "ConnectTimeout" in by_key["export_country"].blank_reason
    assert snapshot.status == ct.STATUS_OBSERVED


def test_provider_stops_remaining_datasets_when_the_budget_is_spent():
    """예산 초과 시 남은 데이터셋은 조회 자체를 접고 사유를 남긴다(표면 스냅샷 지연 방지)."""
    # clock 호출 순서 = 시작 1회 + 데이터셋마다 1회. 두 번째 데이터셋 판정에서 예산을 넘긴다.
    ticks = {"n": 0}

    def _clock() -> float:
        ticks["n"] += 1
        return 0.0 if ticks["n"] <= 2 else 99.0

    calls: list[str] = []

    def _fetch(path, params):
        calls.append(path)
        return _live_tenday_xml()

    provider = ct.CustomsTradeProvider(fetch=_fetch, budget_sec=10.0, clock=_clock)
    snapshot = provider.snapshot(now=_NOW)

    assert len(calls) == 2                       # 첫 데이터셋의 당해+전년만
    skipped = [item for item in snapshot.datasets if "조회 예산" in (item.blank_reason or "")]
    assert len(skipped) == len(ct.DATASETS) - 1


def test_provider_survives_a_fetch_that_raises_an_unexpected_type():
    """계약 밖 예외도 그 축 안에서 죽는다 — 스냅샷 전체를 끌어내리지 않는다."""
    def _fetch(path, params):
        raise ValueError("unexpected")

    snapshot = ct.CustomsTradeProvider(fetch=_fetch, datasets=ct.DATASETS[:1]).snapshot(now=_NOW)

    assert snapshot.status == ct.STATUS_EMPTY
    assert "ValueError" in snapshot.datasets[0].blank_reason


def test_dataset_paths_match_the_probe_verified_endpoints():
    """2026-08-02 무인증 probe 로 실재를 확인한 4경로 그대로(오타 회귀 잠금)."""
    assert [dataset.path for dataset in ct.DATASETS] == [
        "prlstMmUtPrviExpAcrs/getPrlstMmUtPrviExpAcrs",
        "cntyMmUtPrviExpAcrs/getCntyMmUtPrviExpAcrs",
        "prlstMmUtPrviImpAcrs/getPrlstMmUtPrviImpAcrs",
        "cntyMmUtPrviImpAcrs/getCntyMmUtPrviImpAcrs",
    ]
    assert ct.CUSTOMS_BASE_URL == "https://apis.data.go.kr/1220000"
