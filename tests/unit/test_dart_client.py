"""DART corp_code + 공시검색 파서/클라이언트 (T6)."""
from __future__ import annotations

import io
import zipfile

import pytest

from stockbot.markets.kr.sources.dart_client import (
    DartApiError,
    DartDisclosureProvider,
    OpenDartServiceError,
    fetch_corp_code_map,
    fetch_disclosure_list,
    load_dart_corp_code_map,
    load_disclosure_list_cached,
    parse_corp_code_zip,
    parse_disclosure_list,
)
from stockbot.shared.analysis_lake import store_cached_json


def _corp_zip(entries, *, name="CORPCODE.xml", extra=None):
    xml = "<result>" + "".join(
        f"<list><corp_code>{c}</corp_code><corp_name>{n}</corp_name>"
        f"<stock_code>{s}</stock_code></list>"
        for c, n, s in entries
    ) + "</result>"
    buf = io.BytesIO()
    with zipfile.ZipFile(buf, "w") as zf:
        if extra:   # 부가 .xml 엔트리(garbage) — 정확매칭이 CORPCODE.xml을 골라야 함
            zf.writestr("README.xml", "<bad><not-corp/></bad>")
        zf.writestr(name, xml.encode("utf-8"))
    return buf.getvalue()


def test_parse_corp_code_zip_maps_listed_only():
    zb = _corp_zip([("00126380", "삼성전자", "005930"),
                    ("00111111", "비상장사", "")])   # blank stock_code → excluded
    m = parse_corp_code_zip(zb)
    assert m == {"005930": "00126380"}


def test_parse_corp_code_bad_zip_is_empty():
    assert parse_corp_code_zip(b"not a zip") == {}
    assert parse_corp_code_zip(b"") == {}


def test_parse_disclosure_list_success():
    payload = {"status": "000", "list": [
        {
            "report_nm": "주요사항보고서(횡령ㆍ배임혐의발생)",
            "rcept_dt": "20260605",
            "rcept_no": "20260605000123",
        },
        {"report_nm": "정기주주총회결과", "rcept_dt": "20260601", "rcept_no": ""},
    ]}
    recs = parse_disclosure_list(payload)
    assert [r.report_nm for r in recs] == ["주요사항보고서(횡령ㆍ배임혐의발생)", "정기주주총회결과"]
    assert recs[0].rcept_dt == "20260605"
    assert recs[0].rcept_no == "20260605000123"
    assert recs[1].rcept_no == ""


def test_parse_disclosure_no_data_status_is_clean_empty():
    # "013" = 조회 데이터 없음 = 이 기간 진짜 공시 없음(clean) → []
    assert parse_disclosure_list({"status": "013", "message": "no data"}) == []
    # status=000 + 빈 list = 유효 clean 응답 → []
    assert parse_disclosure_list({"status": "000", "list": []}) == []


def test_parse_disclosure_error_or_malformed_raises():
    # 오류 status를 'clean'으로 중화하면 hard-filter fail-OPEN → raise(omit으로 올림)
    for bad in ({"status": "800"}, {"status": "020"}, {"status": "010"}, {}, []):
        with pytest.raises(DartApiError):
            parse_disclosure_list(bad)
    # status=000인데 list 부재/비list = malformed success → raise(중화 금지)
    with pytest.raises(DartApiError):
        parse_disclosure_list({"status": "000"})
    with pytest.raises(DartApiError):
        parse_disclosure_list({"status": "000", "list": "nope"})


def test_parse_disclosure_rcept_dt_validated():
    # garbage 날짜 → "" (불명), 정상 8자리만 통과
    payload = {"status": "000", "list": [
        {"report_nm": "상장폐지", "rcept_dt": "2026/06/05"},   # 형식위반 → ""
        {"report_nm": "거래정지", "rcept_dt": "20260605"},      # 정상
        {"report_nm": "유상증자", "rcept_dt": "오늘"},          # garbage → ""
    ]}
    recs = parse_disclosure_list(payload)
    assert [r.rcept_dt for r in recs] == ["", "20260605", ""]


def test_parse_corp_code_selects_corpcode_xml_among_entries():
    # 부가 README.xml가 먼저여도 정확 basename(CORPCODE.xml) 선택
    zb = _corp_zip([("00126380", "삼성전자", "005930")], name="corpcode.xml", extra=True)
    assert parse_corp_code_zip(zb) == {"005930": "00126380"}


def test_fetch_corp_code_via_injection():
    zb = _corp_zip([("00126380", "삼성전자", "005930")])
    captured = {}

    def get_bytes(url, params):
        captured["url"], captured["params"] = url, params
        return zb

    m = fetch_corp_code_map(get_bytes, "KEY")
    assert m == {"005930": "00126380"}
    assert "corpCode.xml" in captured["url"]
    assert captured["params"]["crtfc_key"] == "KEY"


def test_disclosure_list_cache_preserves_empty_and_avoids_repeat_call(tmp_path):
    calls = 0

    def get_json(_url, _params):
        nonlocal calls
        calls += 1
        return {"status": "013", "message": "no data"}

    cache = tmp_path / "disclosures.json"
    first = load_disclosure_list_cached(
        get_json, "KEY", "00126380", "20260501", "20260730", cache
    )
    second = load_disclosure_list_cached(
        get_json, "KEY", "00126380", "20260501", "20260730", cache
    )

    assert first == second == []
    assert calls == 1


def test_disclosure_list_cache_refetches_when_request_identity_changes(tmp_path):
    calls = 0

    def get_json(_url, _params):
        nonlocal calls
        calls += 1
        return {"status": "000", "list": [{
            "report_nm": "정기주주총회결과",
            "rcept_dt": "20260729",
            "rcept_no": "20260729000123",
        }]}

    cache = tmp_path / "disclosures.json"
    load_disclosure_list_cached(
        get_json, "KEY", "00126380", "20260501", "20260730", cache
    )
    changed = load_disclosure_list_cached(
        get_json, "KEY", "00126380", "20260502", "20260730", cache
    )

    assert calls == 2
    assert changed[0].rcept_no == "20260729000123"


def test_load_dart_corp_code_map_uses_daily_atomic_cache(tmp_path):
    calls = 0
    payload = _corp_zip([("00126380", "삼성전자", "005930")])

    def get_bytes(_url, _params):
        nonlocal calls
        calls += 1
        return payload

    cache = tmp_path / "corp_codes.json"
    first = load_dart_corp_code_map(get_bytes, "KEY", cache, "20260730")
    second = load_dart_corp_code_map(get_bytes, "KEY", cache, "20260730")

    assert first == second == {"005930": "00126380"}
    assert calls == 1


def test_load_dart_corp_code_map_keeps_alphanumeric_krx_codes_across_the_cache(tmp_path):
    """캐시 히트와 fetch 직후의 매핑이 **같아야** 한다 — 다르면 소비 산출물이 비결정적이 된다.

    실측(2026-08-04): KRX 신 코드체계의 영문 포함 코드(``0013V0``)가 fetch 에는 있고 캐시
    판독에서는 걸러져, 같은 스크립트의 종목 커버리지가 실행마다 흔들렸다.
    """
    calls = 0
    payload = _corp_zip([("00126380", "삼성전자", "005930"), ("00999999", "삼진식품", "0013V0")])

    def get_bytes(_url, _params):
        nonlocal calls
        calls += 1
        return payload

    cache = tmp_path / "corp_codes.json"
    fetched = load_dart_corp_code_map(get_bytes, "KEY", cache, "20260804")
    cached = load_dart_corp_code_map(get_bytes, "KEY", cache, "20260804")

    assert fetched == cached == {"005930": "00126380", "0013V0": "00999999"}
    assert calls == 1


def test_load_dart_corp_code_map_refetches_corrupt_or_wrong_date_cache(tmp_path):
    cache = tmp_path / "corp_codes.json"
    store_cached_json(cache, {"date": "20260729", "mapping": {"bad": "value"}})  # the lake entry
    calls = 0

    def get_bytes(_url, _params):
        nonlocal calls
        calls += 1
        return _corp_zip([("00126380", "삼성전자", "005930")])

    assert load_dart_corp_code_map(get_bytes, "KEY", cache, "20260730") == {
        "005930": "00126380"
    }
    assert calls == 1


def test_fetch_disclosure_via_injection():
    def get_json(url, params):
        assert params["corp_code"] == "00126380"
        assert params["bgn_de"] == "20260501" and params["end_de"] == "20260605"
        return {"status": "000", "list": [{"report_nm": "상장폐지", "rcept_dt": "20260605"}]}

    recs = fetch_disclosure_list(get_json, "KEY", "00126380", "20260501", "20260605")
    assert recs[0].report_nm == "상장폐지"


def test_provider_blocks_on_negative_disclosure():
    zb = _corp_zip([("00126380", "삼성전자", "005930")])
    prov = DartDisclosureProvider(
        "KEY",
        get_bytes=lambda url, params: zb,
        get_json=lambda url, params: {"status": "000",
                                      "list": [{"report_nm": "상장폐지 사유 발생", "rcept_dt": "20260605"}]},
    )
    a = prov.get_assessment("005930", bgn_de="20260501", end_de="20260605")
    assert a is not None
    assert a.block_entry is True
    assert a.worst is not None and a.worst.category == "delisting"


def test_provider_keeps_latest_annual_audit_opinion_as_state_beyond_title_window():
    zb = _corp_zip([("00126380", "테스트", "005930")])

    def get_json(url, _params):
        if url.endswith("list.json"):
            return {"status": "000", "list": [{
                "report_nm": "사업보고서 (2025.12)",
                "rcept_dt": "20260331",
                "rcept_no": "20260331000123",
            }]}
        if url.endswith("accnutAdtorNmNdAdtOpinion.json"):
            return {"status": "000", "list": [{
                "rcept_no": "20260331000123", "bsns_year": "2025",
                "adtor": "테스트회계법인", "adt_opinion": "의견거절",
            }]}
        raise AssertionError(url)

    assessment = DartDisclosureProvider(
        "KEY", get_bytes=lambda _url, _params: zb, get_json=get_json,
    ).get_assessment("005930", bgn_de="20260514", end_de="20260812")

    assert assessment is not None
    assert assessment.n_filings == 0  # 90일 title feed에서는 stale
    assert assessment.block_entry is True  # 최신 annual audit state는 계속 유효
    assert assessment.worst is not None and assessment.worst.category == "audit_opinion"


def test_provider_unknown_ticker_is_none():
    prov = DartDisclosureProvider(
        "KEY",
        get_bytes=lambda url, params: _corp_zip([("00126380", "삼성전자", "005930")]),
        get_json=lambda url, params: {"status": "000", "list": []},
    )
    assert prov.get_assessment("999999", bgn_de="20260501", end_de="20260605") is None


def test_provider_corp_map_cached():
    calls = {"n": 0}

    def get_bytes(url, params):
        calls["n"] += 1
        return _corp_zip([("00126380", "삼성전자", "005930")])

    prov = DartDisclosureProvider("KEY", get_bytes=get_bytes,
                                  get_json=lambda url, params: {"status": "000", "list": []})
    prov.get_assessment("005930", bgn_de="20260501", end_de="20260605")
    prov.get_assessment("005930", bgn_de="20260501", end_de="20260605")
    assert calls["n"] == 1   # corp_code map fetched once, then cached


def test_provider_fetch_failure_fail_soft():
    def boom(url, params):
        raise RuntimeError("network")

    prov = DartDisclosureProvider("KEY", get_bytes=boom, get_json=boom)
    # corp map download fails → empty map → unknown ticker → None (no crash)
    assert prov.get_assessment("005930", bgn_de="20260501", end_de="20260605") is None


def test_provider_error_status_is_none_not_clean():
    # DART list.json 오류 status → DartApiError → provider None(omit), 'clean' 아님(fail-OPEN 방지)
    prov = DartDisclosureProvider(
        "KEY",
        get_bytes=lambda url, params: _corp_zip([("00126380", "삼성전자", "005930")]),
        get_json=lambda url, params: {"status": "020", "message": "rate limit"},
    )
    assert prov.get_assessment("005930", bgn_de="20260501", end_de="20260605") is None


def test_provider_corp_map_transient_failure_retries():
    # 일시 실패(빈 ZIP)는 영구 {} 캐시 안 함 → 같은 _ensure_map 호출 내 재시도로 회복
    calls = {"n": 0}

    def get_bytes(url, params):
        calls["n"] += 1
        if calls["n"] == 1:
            return b"corrupt-not-a-zip"   # 1차 실패 → empty(캐시 금지, 루프 계속)
        return _corp_zip([("00126380", "삼성전자", "005930")])

    prov = DartDisclosureProvider(
        "KEY", get_bytes=get_bytes,
        get_json=lambda url, params: {"status": "000",
                                      "list": [{"report_nm": "상장폐지", "rcept_dt": "20260605"}]},
    )
    a1 = prov.get_assessment("005930", bgn_de="20260501", end_de="20260605")
    assert a1 is not None and a1.block_entry is True   # 단일 호출 내 재시도 성공 → 차단 포착
    assert calls["n"] == 2                              # 1차 corrupt + 2차 성공
    # 성공 맵은 캐시 확정 → 다음 종목은 재다운로드 없음
    prov.get_assessment("005930", bgn_de="20260501", end_de="20260605")
    assert calls["n"] == 2


def test_provider_corp_map_permanent_failure_caps_attempts():
    # 영구 outage → 시도 cap(_MAX_MAP_ATTEMPTS)에서 멈춤(종목마다 무한 재다운로드 안 함)
    calls = {"n": 0}

    def get_bytes(url, params):
        calls["n"] += 1
        return b"still-down"

    prov = DartDisclosureProvider("KEY", get_bytes=get_bytes,
                                  get_json=lambda url, params: {"status": "000", "list": []})
    for _ in range(5):
        assert prov.get_assessment("005930", bgn_de="20260501", end_de="20260605") is None
    assert calls["n"] == DartDisclosureProvider._MAX_MAP_ATTEMPTS


# ════════════ 비상장 자회사 사전(2026-07-18) — corp_name 파서·일 캐시 ════════════


def _corp_names_zip_fixture(entries):
    import io
    import zipfile

    xml = "<result>" + "".join(
        f"<list><corp_code>{c}</corp_code><corp_name>{n}</corp_name>"
        f"<stock_code>{s}</stock_code></list>" for c, n, s in entries
    ) + "</result>"
    buf = io.BytesIO()
    with zipfile.ZipFile(buf, "w") as zf:
        zf.writestr("CORPCODE.xml", xml)
    return buf.getvalue()


def test_parse_corp_names_includes_unlisted_and_normalizes():
    from stockbot.markets.kr.sources.dart_client import parse_corp_names_zip

    z = _corp_names_zip_fixture([
        ("00000001", "카카오", "035720"),
        ("00000002", "주식회사 카카오모빌리티", " "),   # 비상장·법인 접두
        ("00000003", "카카오엔터테인먼트(주)", ""),      # 비상장·접미
        ("00000004", "㈜티", ""),                        # 정규화 후 1자 = 노이즈 제외
    ])
    names = parse_corp_names_zip(z)
    assert "카카오" in names and "카카오모빌리티" in names and "카카오엔터테인먼트" in names
    assert "티" not in names


def test_parse_corp_names_bad_zip_fail_soft():
    from stockbot.markets.kr.sources.dart_client import parse_corp_names_zip

    assert parse_corp_names_zip(b"not a zip") == frozenset()


def test_load_dart_corp_names_daily_cache(tmp_path):
    from stockbot.markets.kr.sources.dart_client import load_dart_corp_names

    calls = {"n": 0}

    def get_bytes(url, params):
        calls["n"] += 1
        return _corp_names_zip_fixture([("00000001", "카카오모빌리티", "")])

    cache = tmp_path / "names.json"
    n1 = load_dart_corp_names(get_bytes, "k", cache, "20260718")
    n2 = load_dart_corp_names(get_bytes, "k", cache, "20260718")  # 당일 캐시 히트 = 0콜
    assert n1 == n2 == frozenset({"카카오모빌리티"})
    assert calls["n"] == 1
    n3 = load_dart_corp_names(get_bytes, "k", cache, "20260719")  # 날짜 변경 = 재다운로드
    assert calls["n"] == 2 and n3


_MAINTENANCE = (
    '<?xml version="1.0" encoding="UTF-8" standalone="yes"?><result><status>800</status>'
    "<message>시스템 점검으로 인한  서비스가 중지 중입니다.</message></result>"
).encode()


def test_fetch_corp_code_map_raises_the_opendart_error_body_not_an_empty_map():
    """2026-10-08~: corpCode.xml 이 ZIP 대신 status 800 XML 을 줬고, 빈 매핑으로 숨겨져 KR 종목분석이 전부
    "고유번호 없음(LookupError)" 으로 실패했다 — 오류 본문은 그 status·message 로 올라가야 한다."""
    with pytest.raises(OpenDartServiceError) as info:
        fetch_corp_code_map(lambda _u, _p: _MAINTENANCE, "KEY")
    assert info.value.status == "800"
    assert "점검" in info.value.desk_reason
    # A body that is neither a ZIP nor an OpenDART result stays the honest empty map.
    assert fetch_corp_code_map(lambda _u, _p: b"not a zip", "KEY") == {}


def test_load_dart_corp_code_map_uses_the_last_good_map_while_opendart_is_down(tmp_path):
    cache = tmp_path / "corp_codes.json"
    store_cached_json(cache, {"date": "20261008", "mapping": {"005930": "00126380"}})
    got = load_dart_corp_code_map(lambda _u, _p: _MAINTENANCE, "KEY", cache, "20261011")
    assert got == {"005930": "00126380"}
    # The stale map is not re-stamped as today's: the next call fetches again.
    calls = 0

    def ok(_u, _p):
        nonlocal calls
        calls += 1
        return _corp_zip([("00126380", "삼성전자", "005930"), ("00164779", "SK하이닉스", "000660")])

    fresh = load_dart_corp_code_map(ok, "KEY", cache, "20261011")
    assert calls == 1 and fresh == {"005930": "00126380", "000660": "00164779"}


def test_load_dart_corp_code_map_does_not_use_a_map_older_than_30_days(tmp_path):
    cache = tmp_path / "corp_codes.json"
    store_cached_json(cache, {"date": "20260901", "mapping": {"005930": "00126380"}})
    with pytest.raises(OpenDartServiceError):
        load_dart_corp_code_map(lambda _u, _p: _MAINTENANCE, "KEY", cache, "20261011")
    # No cache at all: the error is raised, never an empty map in its place.
    with pytest.raises(OpenDartServiceError):
        load_dart_corp_code_map(lambda _u, _p: _MAINTENANCE, "KEY", tmp_path / "none.json", "20261011")


def test_load_dart_corp_code_map_survives_an_http_error_with_a_recent_map(tmp_path):
    """2026-10-11 morning: corpCode.xml answers HTTP 302 (maintenance page) — the getter raises its HTTP
    error, not an OpenDART body. A recent map still serves; without one the HTTP error goes up as is."""

    class Redirected(Exception):
        def __init__(self) -> None:
            super().__init__("Redirect response '302 Found' for url 'https://opendart.fss.or.kr/api/corpCode.xml'")
            self.response = type("R", (), {"status_code": 302})()

    def redirected(_u, _p):
        raise Redirected()

    cache = tmp_path / "corp_codes.json"
    store_cached_json(cache, {"date": "20261008", "mapping": {"005930": "00126380"}})
    assert load_dart_corp_code_map(redirected, "KEY", cache, "20261011") == {"005930": "00126380"}
    with pytest.raises(Redirected):
        load_dart_corp_code_map(redirected, "KEY", tmp_path / "none.json", "20261011")
