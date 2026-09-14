"""ECOS 매크로 축(trade/observe/providers/ecos_macro.py) 계약 테스트 — 네트워크 0.

## fixture 출처 (지어내지 않는다)

``tests/fixtures/ecos_statistic_search.json`` 의 세 payload 는 **공개 sample 키로 직접 관측한 원문**
(2026-08-02 · 대표님 키 미사용)이다.

  · ``base_rate_722Y001_D``  — ``GET ecos.bok.or.kr/api/StatisticSearch/sample/json/kr/1/3/722Y001/
    D/20260701/20260802/0101000`` 응답 그대로(row 3건 · ``ITEM_NAME1="한국은행 기준금리"`` ·
    ``UNIT_NAME="연%"``). 값 2.5 는 그 구간(7/1~7/3)의 실제 관측이며 lead 가 확인한 최신값 2.75 와
    다른 것은 **날짜가 다르기 때문**이지 계열이 다른 것이 아니다(``ITEM_NAME1`` 이 신원을 증명한다).
  · ``error_602_rate_limit`` — 레이트리밋 차단 응답 원문(HTTP 200 + ``RESULT``).
  · ``error_301_row_count``  — sample 키 행수 제한 응답 원문(여러 줄 MESSAGE).

나머지 8지표의 응답은 sample 키가 30분 차단 상태라 이 세션에서 포착하지 못했다. 그래서 **가짜
payload 파일을 만들지 않고**, 위 실응답 row 를 템플릿으로 삼아 TIME/DATA_VALUE 만 바꿔 테스트
안에서 합성한다(합성 행의 ``ITEM_NAME1`` 은 "fixture 합성"이라고 명시해 BOK 실표기인 척하지 않는다).

## 잠그는 계약

  · 실응답 파싱(행 스키마·시간 오름차순·ITEM_NAME1/UNIT_NAME provenance 통과)
  · 오류 봉투(200 + RESULT) 판별 · 레이트리밋 코드 전달 · 비밀스러운 토큰 마스킹
  · 주기/수치/sanity 범위 guard(행째 폐기 · 0 강등 금지)
  · 파생(장단기 스프레드 = 같은 거래일끼리 · CPI 전년동월비 = **월 라벨 정렬**)
  · 다운샘플(균등 간격 + 양끝 보존)
  · 키 미설정 = NOT_CONFIGURED 정직 표기(값 날조 0)
  · 지표별 실패 격리 · ERROR-602 이후 남은 조회 중단(차단 연장 방지)
  · fetch 예외 메시지에 **키가 실리지 않는다**
"""
from __future__ import annotations

import json
from datetime import UTC, date, datetime
from pathlib import Path

import pytest

from stockbot.markets.kr.sources import ecos_macro as em

_FIXTURE = Path(__file__).resolve().parents[1] / "fixtures" / "ecos_statistic_search.json"
_NOW = datetime(2026, 8, 2, 0, 30, tzinfo=UTC)      # KST 2026-08-02 09:30


def _fixtures() -> dict:
    return json.loads(_FIXTURE.read_text(encoding="utf-8"))


def _template_row() -> dict:
    """실응답 row 1건(14개 키 전부) — 합성 payload 의 형상 템플릿."""
    return dict(_fixtures()["base_rate_722Y001_D"]["StatisticSearch"]["row"][0])


def _payload(
    indicator: em.EcosIndicator, points: list[tuple[str, str]], *, unit: str = "지수",
) -> dict:
    """실응답 row 형상 그대로 TIME/DATA_VALUE 만 바꾼 합성 payload."""
    template = _template_row()
    rows = [
        {
            **template,
            "STAT_CODE": indicator.stat_code,
            "ITEM_CODE1": indicator.item_code1,
            "ITEM_CODE2": indicator.item_code2,
            "ITEM_NAME1": f"{indicator.name}(fixture 합성 — BOK 실표기 아님)",
            "UNIT_NAME": unit,
            "TIME": time_token,
            "DATA_VALUE": value,
        }
        for time_token, value in points
    ]
    return {"StatisticSearch": {"list_total_count": len(rows), "row": rows}}


def _indicator(key: str) -> em.EcosIndicator:
    return next(item for item in em.INDICATORS if item.key == key)


# ══════════════════════════════════════════════════════════════════════════════════════
# 1. 실응답 파싱
# ══════════════════════════════════════════════════════════════════════════════════════

def test_real_ecos_response_parses_with_bok_identity_fields():
    """실조회 원문 → 3관측·시간 오름차순 + 한국은행이 붙인 이름/단위를 그대로 통과시킨다."""
    parsed = em.parse_statistic_search(
        _fixtures()["base_rate_722Y001_D"], indicator=_indicator("base_rate")
    )

    assert parsed.error is None and parsed.dropped == 0
    assert [(p.t, p.v) for p in parsed.points] == [
        ("2026-07-01", 2.5), ("2026-07-02", 2.5), ("2026-07-03", 2.5),
    ]
    # 신원 provenance = 우리 상수가 아니라 응답값(잘못된 계열이면 여기서 드러난다).
    assert parsed.item_name == "한국은행 기준금리"
    assert parsed.unit == "연%"


def test_rate_limit_envelope_is_an_error_not_data():
    """HTTP 200 이어도 RESULT 봉투면 데이터가 아니다 — 코드까지 호출자에게 전달한다."""
    parsed = em.parse_statistic_search(
        _fixtures()["error_602_rate_limit"], indicator=_indicator("base_rate")
    )

    assert parsed.points == () and parsed.error_code == "ERROR-602"
    assert "ERROR-602" in parsed.error and "30분" in parsed.error


def test_multiline_error_message_is_flattened_and_bounded():
    """여러 줄 오류 메시지는 한 줄로 접어 사유에 싣는다(로그·화면이 깨지지 않게)."""
    parsed = em.parse_statistic_search(
        _fixtures()["error_301_row_count"], indicator=_indicator("base_rate")
    )

    assert parsed.error_code == "ERROR-301"
    assert "\n" not in parsed.error and len(parsed.error) <= 200


def test_secretish_tokens_are_redacted_but_korean_survives():
    """오류 메시지에 요청 URL 이 섞여도 키처럼 보이는 토큰은 마스킹한다(마지막 방어선)."""
    masked = em.redact_secretish("조회 실패 key=ABCD1234efgh5678 입니다")

    assert "ABCD1234efgh5678" not in masked
    assert "[REDACTED]" in masked and "조회 실패" in masked
    assert em.redact_secretish("짧은토큰 ab12 유지") == "짧은토큰 ab12 유지"


def test_broken_payloads_never_raise():
    indicator = _indicator("base_rate")
    for payload in (None, {}, [], {"StatisticSearch": {}}, {"StatisticSearch": {"row": []}},
                    {"StatisticSearch": {"row": "nope"}}):
        parsed = em.parse_statistic_search(payload, indicator=indicator)
        assert parsed.points == () and parsed.error


# ══════════════════════════════════════════════════════════════════════════════════════
# 2. guard — 주기·수치·범위
# ══════════════════════════════════════════════════════════════════════════════════════

def test_cycle_mismatch_rows_are_dropped():
    """일별 요청에 월별 TIME(6자리)이 섞이면 그 행을 버린다 — '그날 값'으로 위장시키지 않는다."""
    indicator = _indicator("base_rate")
    payload = _payload(indicator, [("20260731", "2.75"), ("202607", "2.75")], unit="연%")
    parsed = em.parse_statistic_search(payload, indicator=indicator)

    assert [(p.t, p.v) for p in parsed.points] == [("2026-07-31", 2.75)]
    assert parsed.dropped == 1


def test_out_of_range_values_are_dropped_not_downgraded():
    """sanity 범위 밖(= 다른 계열이거나 파싱 파손)은 행째 버리고 건수를 남긴다."""
    indicator = _indicator("usdkrw")
    payload = _payload(
        indicator, [("20260731", "1466.2"), ("20260801", "0.0"), ("20260802", "99999")], unit="원",
    )
    parsed = em.parse_statistic_search(payload, indicator=indicator)

    assert [(p.t, p.v) for p in parsed.points] == [("2026-07-31", 1466.2)]
    assert parsed.dropped == 2


def test_thousand_separators_parse_and_missing_markers_drop():
    """M2 처럼 천단위 구분자가 올 수 있고, 결측 표기('-'·공백)는 0 이 아니라 폐기다."""
    indicator = _indicator("m2")
    payload = _payload(
        indicator,
        [("202605", "3,930,032.5"), ("202606", "-"), ("202607", ""), ("202608", "3940000")],
        unit="십억원",
    )
    parsed = em.parse_statistic_search(payload, indicator=indicator)

    assert [(p.t, p.v) for p in parsed.points] == [("2026-05", 3930032.5), ("2026-08", 3940000.0)]
    assert parsed.dropped == 2


def test_wrong_series_is_discarded_by_the_code_identity_guard():
    """기준금리 응답을 국고채 3년으로 받으면 버린다 — 값 범위(2.5 vs 3.8)로는 구분되지 않는다."""
    parsed = em.parse_statistic_search(
        _fixtures()["base_rate_722Y001_D"], indicator=_indicator("treasury_3y")
    )

    assert parsed.points == ()
    assert "신원 불일치" in parsed.error
    assert "722Y001" in parsed.error and "817Y002" in parsed.error   # 요청·응답 코드가 사유에 남는다


def test_item2_mismatch_is_caught_for_two_dimension_series():
    """제조업 BSI 처럼 2차 항목이 있는 계열은 ITEM_CODE2 까지 대조한다."""
    bsi = _indicator("bsi_manufacturing")
    payload = _payload(bsi, [("202607", "80")])
    payload["StatisticSearch"]["row"][0]["ITEM_CODE2"] = "ZZ"

    parsed = em.parse_statistic_search(payload, indicator=bsi)
    assert parsed.points == () and "ITEM_CODE2" in parsed.error


def test_absent_identity_fields_are_not_treated_as_a_mismatch():
    """필드가 없으면 '판정 불가'지 '불일치'가 아니다 — 없는 걸로 정상 데이터를 버리지 않는다."""
    base = _indicator("base_rate")
    payload = _payload(base, [("20260731", "2.75")], unit="연%")
    for row in payload["StatisticSearch"]["row"]:
        row["STAT_CODE"] = None
        row["ITEM_CODE1"] = ""

    parsed = em.parse_statistic_search(payload, indicator=base)
    assert [(p.t, p.v) for p in parsed.points] == [("2026-07-31", 2.75)]
    assert em.identity_mismatch([], base) is None


def test_all_rows_dropped_reports_a_reason_instead_of_empty_success():
    indicator = _indicator("base_rate")
    parsed = em.parse_statistic_search(_payload(indicator, [("202607", "2.75")]), indicator=indicator)

    assert parsed.points == ()
    assert "유효 관측 0건" in parsed.error and parsed.dropped == 1


# ══════════════════════════════════════════════════════════════════════════════════════
# 3. 요청 경로·창
# ══════════════════════════════════════════════════════════════════════════════════════

def test_request_path_matches_the_verified_url_grammar():
    """lead 실검증 문법: ``json/kr/{시작건}/{종료건}/{STAT}/{주기}/{시작}/{끝}/{ITEM1}[/{ITEM2}]``."""
    today = date(2026, 8, 2)

    assert em.request_path(_indicator("base_rate"), today=today) == (
        "json/kr/1/500/722Y001/D/20260605/20260802/0101000"
    )
    # item2 가 있는 지표(제조업 BSI)만 경로가 한 칸 더 길다.
    assert em.request_path(_indicator("bsi_manufacturing"), today=today) == (
        "json/kr/1/500/512Y013/M/202408/202608/C0000/AA"
    )


def test_windows_cover_the_contracted_lookback():
    """일별 30영업일·월별 24개월을 덮는 창(주말·공휴일·미발표 달 여유 포함)."""
    start, end = em.daily_window(date(2026, 8, 2))
    assert end == "20260802"
    assert (date(2026, 8, 2) - date(2026, 6, 5)).days == 58   # 30영업일 + 주말/공휴일 여유
    assert start == "20260605"

    m_start, m_end = em.monthly_window(date(2026, 8, 2))
    assert (m_start, m_end) == ("202408", "202608")           # 25개 슬롯 = 24개월 + 미발표 여유


def test_request_path_never_contains_a_key():
    """경로 층에는 비밀이 없다(키는 fetch 클로저 소관) — 로그·테스트에 그대로 써도 안전."""
    for indicator in em.INDICATORS:
        path = em.request_path(indicator, today=date(2026, 8, 2))
        assert path.startswith("json/kr/1/")
        assert "ecos.bok.or.kr" not in path


# ══════════════════════════════════════════════════════════════════════════════════════
# 4. 파생·다운샘플
# ══════════════════════════════════════════════════════════════════════════════════════

def _points(pairs) -> tuple[em.SeriesPoint, ...]:
    return tuple(em.SeriesPoint(t=t, v=v) for t, v in pairs)


def test_term_spread_only_subtracts_the_same_trading_day():
    """장단기 스프레드는 같은 거래일끼리만 뺀다 — 날짜가 어긋난 두 값의 차는 스프레드가 아니다."""
    long_points = _points([("2026-07-30", 4.30), ("2026-07-31", 4.257), ("2026-08-01", 4.26)])
    short_points = _points([("2026-07-31", 3.80), ("2026-08-01", 3.79)])

    assert [(p.t, p.v) for p in em.spread_series(long_points, short_points)] == [
        ("2026-07-31", 0.457), ("2026-08-01", 0.47),
    ]
    assert em.spread_series(long_points, ()) == ()


def test_cpi_yoy_aligns_by_month_label_not_by_index():
    """결측월이 있으면 인덱스 -12 는 **다른 달**과 비교한다 — 라벨로 정렬해야 참이다."""
    monthly = [("2025-07", 100.0), ("2025-08", 101.0), ("2025-10", 102.0)]
    monthly += [(f"2025-{m:02d}", 103.0) for m in (11, 12)]
    monthly += [(f"2026-{m:02d}", 104.0 + m) for m in range(1, 9)]
    points = _points(monthly)

    yoy = {p.t: p.v for p in em.yoy_series(points)}
    # 2026-07 은 2025-07(100.0) 대비 = (111/100-1)*100
    assert yoy["2026-07"] == pytest.approx(11.0, abs=1e-6)
    # 2025-09 이 결측이라 2026-09 짝은 애초에 없고, 2026-09 자체도 없다 → 키 부재(0 날조 금지)
    assert "2026-09" not in yoy
    # 12개월 짝이 없는 앞부분은 아예 산출하지 않는다.
    assert "2025-08" not in yoy


def test_yoy_needs_a_full_year_of_history():
    short = _points([(f"2026-{m:02d}", 100.0 + m) for m in range(1, 9)])
    assert em.yoy_series(short) == ()


def test_downsample_keeps_the_window_shape_with_both_ends():
    """꼬리만 자르면 30일 창이 12일 창으로 둔갑한다 — 균등 간격으로 해상도만 낮춘다."""
    dense = _points([(f"2026-07-{d:02d}", float(d)) for d in range(1, 31)])
    kept = em.downsample(dense)

    assert len(kept) == em.SERIES_POINTS
    assert kept[0] == dense[0] and kept[-1] == dense[-1]
    assert [p.t for p in kept] == sorted(p.t for p in kept)
    assert len({p.t for p in kept}) == len(kept)
    assert em.downsample(dense[:8]) == dense[:8]      # 짧은 시리즈는 손대지 않는다


def test_shift_month_label_handles_year_boundaries():
    assert em.shift_month_label("2026-01", -12) == "2025-01"
    assert em.shift_month_label("2026-03", -12) == "2025-03"
    assert em.shift_month_label("2026-12", 1) == "2027-01"
    assert em.shift_month_label("2026-07-01", -12) is None


# ══════════════════════════════════════════════════════════════════════════════════════
# 5. Provider — 키 미설정·실패 격리·레이트리밋
# ══════════════════════════════════════════════════════════════════════════════════════

def test_missing_key_is_not_configured_not_a_fake_zero():
    """키가 없으면 값을 지어내지 않고 사유만 남긴다(대표님이 env 를 넣기 전 상태)."""
    snapshot = em.EcosMacroProvider(fetch=None).snapshot(now=_NOW)

    assert snapshot.status == em.STATUS_NOT_CONFIGURED
    assert snapshot.blank_reason == "BOK_API_KEY 미설정 — env 영속 대기"
    assert len(snapshot.indicators) == len(em.INDICATORS)
    assert all(row.value is None and row.blank_reason for row in snapshot.indicators)
    # 파생도 사라지지 않는다 — 키(term_spread/cpi_yoy)는 남고 사유가 붙는다.
    assert set(snapshot.derived) == {"term_spread", "cpi_yoy"}
    assert all(item.value is None and item.blank_reason for item in snapshot.derived.values())


def _daily_pairs(values: list[float], start_day: int = 1) -> list[tuple[str, str]]:
    return [(f"202607{start_day + i:02d}", str(v)) for i, v in enumerate(values)]


def _fetch_map(mapping: dict[str, dict]) -> tuple:
    """stat_code+item1 → payload 라우팅 fetch 스텁 + 호출 경로 기록."""
    calls: list[str] = []

    def _fetch(path: str):
        calls.append(path)
        for token, payload in mapping.items():
            if token in path:
                return payload
        raise em.EcosFetchError("NoRoute")

    return _fetch, calls


def test_one_broken_indicator_does_not_kill_the_section():
    """한 지표의 조회 실패가 나머지 8축을 죽이지 않는다(축별 격리)."""
    three = _indicator("treasury_3y")
    ten = _indicator("treasury_10y")
    fetch, calls = _fetch_map({
        "010200000": _payload(three, _daily_pairs([3.79, 3.80]), unit="연%"),
        "010210000": _payload(ten, _daily_pairs([4.25, 4.257]), unit="연%"),
    })
    snapshot = em.EcosMacroProvider(fetch=fetch).snapshot(now=_NOW)
    rows = {row.key: row for row in snapshot.indicators}

    assert snapshot.status == em.STATUS_OBSERVED
    assert rows["treasury_3y"].value == 3.8 and rows["treasury_10y"].value == 4.257
    assert rows["base_rate"].value is None and "조회 실패" in rows["base_rate"].blank_reason
    assert len(calls) == len(em.INDICATORS)          # 실패해도 나머지 축을 계속 조회한다
    # 살아남은 두 축으로 파생은 그대로 계산된다.
    assert snapshot.derived["term_spread"].value == pytest.approx(0.457)
    assert snapshot.derived["cpi_yoy"].value is None and snapshot.derived["cpi_yoy"].blank_reason


def test_rate_limit_stops_the_remaining_calls():
    """ERROR-602 를 만나면 남은 지표 조회를 중단한다 — 계속 부르면 30분 차단이 연장될 뿐이다."""
    limited = _fixtures()["error_602_rate_limit"]
    calls: list[str] = []

    def _fetch(path: str):
        calls.append(path)
        return limited

    snapshot = em.EcosMacroProvider(fetch=_fetch).snapshot(now=_NOW)

    assert len(calls) == 1                                   # 첫 축에서 멈춘다
    assert snapshot.status == em.STATUS_EMPTY and snapshot.blank_reason
    assert all("ERROR-602" in (row.blank_reason or "") for row in snapshot.indicators)
    assert "중단" in snapshot.indicators[-1].blank_reason


def test_wall_clock_budget_stops_the_axis_instead_of_delaying_the_whole_snapshot():
    """표면 export 는 단일 스레드다 — 느린 ECOS 가 스냅샷 전체를 붙잡지 않게 예산에서 끊는다."""
    base = _indicator("base_rate")
    ticks = iter([0.0, 0.0, 30.0] + [30.0] * 40)      # 두 번째 축 판정 시점에 이미 예산 초과
    calls: list[str] = []

    def _fetch(path: str):
        calls.append(path)
        return _payload(base, _daily_pairs([2.75]), unit="연%")

    snapshot = em.EcosMacroProvider(
        fetch=_fetch, budget_sec=20.0, clock=lambda: next(ticks)
    ).snapshot(now=_NOW)

    assert len(calls) == 1                            # 예산 초과 후 조회를 접는다
    rows = {row.key: row for row in snapshot.indicators}
    assert rows["base_rate"].value == 2.75            # 예산 안에 끝난 축은 살아 있다
    assert "조회 예산" in rows["treasury_3y"].blank_reason
    assert "다음 갱신에서 재시도" in rows["leading_index"].blank_reason


def test_observed_snapshot_carries_value_prev_change_and_provenance():
    """지표 행 = 값·직전·변화·단위·이름·관측일이 한 묶음(숫자만 내보내면 정체를 모른다)."""
    usdkrw = _indicator("usdkrw")
    fetch, _calls = _fetch_map({
        "0000001": _payload(usdkrw, _daily_pairs([1450.0, 1466.2]), unit="원"),
    })
    row = {r.key: r for r in em.EcosMacroProvider(fetch=fetch).snapshot(now=_NOW).indicators}["usdkrw"]

    assert (row.value, row.prev, row.change) == (1466.2, 1450.0, 16.2)
    assert row.change_pct == pytest.approx(1.117, abs=1e-3)
    assert (row.asof, row.prev_asof) == ("2026-07-02", "2026-07-01")
    assert row.unit == "원" and "원/달러" in row.item_name
    assert row.freq == em.FREQ_DAILY and row.n_observations == 2


def test_daily_series_is_trimmed_to_the_contracted_window():
    """요청 구간이 넉넉해도 표시 창은 계약(30영업일)대로 자른다."""
    base = _indicator("base_rate")
    pairs = [(f"202606{d:02d}", "2.5") for d in range(1, 31)] + _daily_pairs([2.75] * 5)
    fetch, _calls = _fetch_map({"0101000": _payload(base, pairs, unit="연%")})
    row = {r.key: r for r in em.EcosMacroProvider(fetch=fetch).snapshot(now=_NOW).indicators}["base_rate"]

    assert row.n_observations == em.DAILY_POINTS
    assert len(row.series) == em.SERIES_POINTS
    assert row.asof == "2026-07-05"                 # 마지막 관측은 남는다
    assert row.series[0].t == "2026-06-06"          # 30개 창 밖(6/1~6/5)은 잘렸다


def test_cpi_yoy_is_computed_from_the_index_not_fetched_separately():
    """CPI 전년동월비는 총지수에서 자체 계산한다(ECOS 전년비 계열을 따로 부르지 않는다)."""
    cpi = _indicator("cpi")
    pairs = [(f"2025{m:02d}", str(round(115.0 + 0.2 * m, 2))) for m in range(1, 13)]
    pairs += [(f"2026{m:02d}", str(round(118.0 + 0.24 * m, 2))) for m in range(1, 9)]
    fetch, calls = _fetch_map({"901Y009": _payload(cpi, pairs, unit="2020=100")})
    snapshot = em.EcosMacroProvider(fetch=fetch).snapshot(now=_NOW)

    assert sum(1 for path in calls if "901Y009" in path) == 1   # 지수 1콜로 끝난다
    yoy = snapshot.derived["cpi_yoy"]
    assert yoy.unit == "%" and yoy.asof == "2026-08"
    expected = (round(118.0 + 0.24 * 8, 2) / round(115.0 + 0.2 * 8, 2) - 1.0) * 100.0
    assert yoy.value == pytest.approx(round(expected, 3), abs=1e-3)
    assert yoy.n_observations == 8 and len(yoy.series) == 8


def test_provider_never_raises_when_the_fetch_explodes():
    def _boom(_path: str):
        raise RuntimeError("network down")

    snapshot = em.EcosMacroProvider(fetch=_boom).snapshot(now=_NOW)

    assert snapshot.status == em.STATUS_EMPTY
    assert all("조회 실패" in (row.blank_reason or "") for row in snapshot.indicators)


# ══════════════════════════════════════════════════════════════════════════════════════
# 6. 키 유출 차단
# ══════════════════════════════════════════════════════════════════════════════════════

def test_fetch_errors_never_leak_the_key(monkeypatch):
    """httpx 예외 메시지에는 요청 URL(=키)이 그대로 들어 있다 — 그 메시지를 버리는지 잠근다."""
    import httpx

    secret = "SECRETKEY1234567890"

    class _ExplodingClient:
        def __init__(self, *_a, **_kw) -> None: ...
        def __enter__(self):
            return self
        def __exit__(self, *_exc) -> bool:
            return False
        def get(self, url: str):
            raise httpx.ConnectError(f"connection failed for {url}")

    monkeypatch.setattr(httpx, "Client", _ExplodingClient)
    fetch = em.build_ecos_fetch(secret)

    with pytest.raises(em.EcosFetchError) as excinfo:
        fetch("json/kr/1/500/722Y001/D/20260605/20260802/0101000")

    message = str(excinfo.value)
    assert secret not in message and "ecos.bok.or.kr" not in message
    assert "ConnectError" in message
    assert excinfo.value.__cause__ is None            # 예외 체인으로도 URL 이 새지 않는다


def test_provider_surfaces_fetch_failure_without_the_key(monkeypatch):
    """provider 사유 문자열에도 키가 남지 않는다(표면 blank_reason 이 그대로 화면에 뜬다)."""
    import httpx

    secret = "SECRETKEY1234567890"

    class _ExplodingClient:
        def __init__(self, *_a, **_kw) -> None: ...
        def __enter__(self):
            return self
        def __exit__(self, *_exc) -> bool:
            return False
        def get(self, url: str):
            raise httpx.ConnectError(f"connection failed for {url}")

    monkeypatch.setattr(httpx, "Client", _ExplodingClient)
    snapshot = em.EcosMacroProvider(fetch=em.build_ecos_fetch(secret)).snapshot(now=_NOW)

    assert all(secret not in (row.blank_reason or "") for row in snapshot.indicators)
    assert all("ConnectError" in (row.blank_reason or "") for row in snapshot.indicators)
