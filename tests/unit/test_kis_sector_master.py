"""SH-8.15 KIS 마스터 종목→업종 분류 — 파싱·스윕·캐시·오버레이 계약.

⚠️ 픽스처는 **실제 바이트 레이아웃**을 재현한다(한글 = cp949 2바이트 포함, 고정폭 꼬리). 이것이
이 테스트의 존재 이유다: KIS 공식 파서처럼 *디코드된 문자열*에서 자르면 한글 글자수만큼 오프셋이
밀려 조용히 엉뚱한 업종코드를 읽는데(디코드 후 줄 길이가 종목마다 달라진다), 문자열 픽스처로
테스트하면 그 결함이 그대로 통과한다. 2026-07-21 실사고(현실에 없는 KRX 응답을 재현한 mock 이
코스피를 코스닥으로 반환하는 버그를 통과시킴)의 재발 방지다.

기준값은 2026-07-22 원본 다운로드 실측: 005930 삼성전자 → 대 0027 / 중 0013 ·
247540 에코프로비엠 → 대 1009 / 중 1028.
"""
from __future__ import annotations

import io
import json
import zipfile

import pytest

from stockbot.markets.kr.sources.kis_sector_master import (
    KisMasterParseError,
    accumulated_months,
    build_taxonomy,
    build_value_snapshot,
    derive_value_metrics,
    fetch_sector_names,
    load_master_cache,
    load_or_build_taxonomy,
    load_sector_names_cache,
    load_value_master_cache,
    parse_master_mst,
    parse_sector_names,
    save_master_cache,
    save_sector_names_cache,
    save_value_master_cache,
    unzip_master,
)

_TAIL = {"KOSPI": 227, "KOSDAQ": 221}


def _record(market: str, code: str, name: str, group: str, large: str, mid: str, small: str) -> bytes:
    """실제 .mst 한 줄을 바이트로 조립한다(머리 = code[0:9] + 패딩 + 종목명 cp949, 꼬리 = 고정폭)."""
    head = code.encode("ascii").ljust(9, b" ")
    head += b" " * (21 - len(head))            # [9:21] = 표준코드/예비 블록
    head += name.encode("cp949")               # [21:] = 종목명(한글 = 2바이트/글자)
    tail = (
        group.encode("ascii")                  # [0:2]   그룹코드
        + b"1"                                 # [2:3]   시가총액규모
        + large.encode("ascii")                # [3:7]   대분류
        + mid.encode("ascii")                  # [7:11]  중분류
        + small.encode("ascii")                # [11:15] 소분류
    )
    tail = tail.ljust(_TAIL[market], b"0")
    assert len(tail) == _TAIL[market]
    return head + tail


def _kospi_master() -> bytes:
    return b"\n".join([
        _record("KOSPI", "005930", "삼성전자", "ST", "0027", "0013", "0000"),
        _record("KOSPI", "005380", "현대차", "ST", "0027", "0015", "0000"),
        _record("KOSPI", "055550", "신한지주", "ST", "0021", "0008", "0000"),
        _record("KOSPI", "069500", "KODEX 200", "EF", "0000", "0000", "0000"),   # ETF = 제외
        _record("KOSPI", "123456", "스팩1호", "ST", "0000", "0000", "0000"),      # 업종 미부여
        _record("KOSPI", "034730", "SK", "ST", "0027", "0000", "0000"),          # 중분류 없음 → 대분류
    ]) + b"\n"


def _kosdaq_master() -> bytes:
    return b"\n".join([
        _record("KOSDAQ", "247540", "에코프로비엠", "ST", "1009", "1028", "0000"),
        _record("KOSDAQ", "091990", "셀트리온헬스케어", "ST", "1009", "1027", "0000"),
        _record("KOSDAQ", "035900", "JYP Ent.", "ST", "1014", "1030", "0000"),
    ]) + b"\n"


def _zipped(payload: bytes, entry: str) -> bytes:
    buf = io.BytesIO()
    with zipfile.ZipFile(buf, "w") as archive:
        archive.writestr(entry, payload)
    return buf.getvalue()


# ── 파싱 ─────────────────────────────────────────────────────────────────────── #


def test_parse_master_reads_sector_codes_at_byte_offsets():
    """한글 2바이트가 섞여도 실측 기준값과 정확히 일치해야 한다(바이트 슬라이싱 회귀 가드)."""
    rows = parse_master_mst(_kospi_master(), "KOSPI")
    assert rows["005930"].name == "삼성전자"
    assert (rows["005930"].sector_large, rows["005930"].sector_mid) == ("0027", "0013")
    assert (rows["055550"].sector_large, rows["055550"].sector_mid) == ("0021", "0008")

    kosdaq = parse_master_mst(_kosdaq_master(), "KOSDAQ")
    assert kosdaq["247540"].name == "에코프로비엠"
    assert (kosdaq["247540"].sector_large, kosdaq["247540"].sector_mid) == ("1009", "1028")


def test_parse_master_offsets_survive_variable_hangul_width():
    """종목명 길이가 달라도 꼬리 오프셋이 밀리면 안 된다 — 이것이 공식 파서가 틀린 지점이다."""
    raw = b"\n".join([
        _record("KOSPI", "000001", "가", "ST", "0016", "0005", "0000"),
        _record("KOSPI", "000002", "가나다라마바사아자차", "ST", "0017", "0006", "0000"),
    ]) + b"\n"
    rows = parse_master_mst(raw, "KOSPI")
    assert rows["000001"].sector_large == "0016"
    assert rows["000002"].sector_large == "0017"      # 이름이 길어도 동일하게 해석
    assert rows["000002"].name == "가나다라마바사아자차"


def test_parse_master_keeps_only_stock_group():
    rows = parse_master_mst(_kospi_master(), "KOSPI")
    assert "069500" not in rows                       # ETF(EF) 제외
    assert set(rows) == {"005930", "005380", "055550", "123456", "034730"}


def test_parse_master_rejects_short_record_rather_than_misaligning():
    with pytest.raises(KisMasterParseError):
        parse_master_mst(b"tooshort\n", "KOSPI")


def test_parse_master_rejects_unknown_market():
    with pytest.raises(KisMasterParseError):
        parse_master_mst(_kospi_master(), "NASDAQ")


def test_unzip_master_roundtrip_and_bad_zip():
    assert unzip_master(_zipped(_kospi_master(), "kospi_code.mst")) == _kospi_master()
    with pytest.raises(KisMasterParseError):
        unzip_master(b"not a zip")


# ── 업종명 스윕 ───────────────────────────────────────────────────────────────── #


def test_parse_sector_names_reads_output2():
    payload = {"output2": [
        {"bstp_cls_code": "0027", "hts_kor_isnm": "제조"},
        {"bstp_cls_code": "0013", "hts_kor_isnm": "전기·전자"},
        {"bstp_cls_code": "", "hts_kor_isnm": "빈코드"},        # 결손 → skip
        {"bstp_cls_code": "9999", "hts_kor_isnm": ""},          # 결손 → skip
    ]}
    assert parse_sector_names(payload) == {"0027": "제조", "0013": "전기·전자"}


def test_parse_sector_names_tolerates_missing_output2():
    assert parse_sector_names({}) == {}
    assert parse_sector_names({"output2": "nope"}) == {}


class _SweepClient:
    """MRKT_CLS=K 는 코스피 업종만, Q 는 코스닥 업종만 준다(실측 거동 재현)."""

    def __init__(self, *, fail_on: set[tuple[str, str]] | None = None) -> None:
        self.calls: list[tuple[str, str]] = []
        self._fail_on = fail_on or set()

    def query(self, *, tr_id, path, params):
        key = (params["FID_MRKT_CLS_CODE"], params["FID_BLNG_CLS_CODE"])
        self.calls.append(key)
        if key in self._fail_on:
            raise RuntimeError("EGW00201 rate limited")
        if key == ("K", "0"):
            return {"output2": [{"bstp_cls_code": "0013", "hts_kor_isnm": "전기·전자"},
                                {"bstp_cls_code": "0015", "hts_kor_isnm": "운송장비·부품"},
                                {"bstp_cls_code": "0021", "hts_kor_isnm": "금융"}]}
        if key == ("Q", "4"):
            return {"output2": [{"bstp_cls_code": "1028", "hts_kor_isnm": "전기·전자"}]}
        if key == ("Q", "0"):
            return {"output2": [{"bstp_cls_code": "1030", "hts_kor_isnm": "운송장비·부품"}]}
        return {"output2": []}


def test_fetch_sector_names_merges_kospi_and_kosdaq_legs():
    client = _SweepClient()
    names = fetch_sector_names(client)
    assert names["0013"] == "전기·전자"
    assert names["1028"] == "전기·전자"   # 코스닥은 Q 조합에서만 온다
    assert names["1030"] == "운송장비·부품"


def test_fetch_sector_names_survives_a_failing_leg():
    client = _SweepClient(fail_on={("K", "0")})
    names = fetch_sector_names(client)
    assert "0013" not in names           # 실패한 다리의 수집분은 없고
    assert names["1028"] == "전기·전자"   # 나머지는 살아남는다


# ── 캐시 ─────────────────────────────────────────────────────────────────────── #


def test_master_cache_roundtrip(tmp_path):
    path = tmp_path / "master.json"
    markets = {"KOSPI": parse_master_mst(_kospi_master(), "KOSPI")}
    save_master_cache(path, markets, fetched_at_utc="2026-07-22T00:00:00Z", asof="20260722")
    loaded, fetched_at, asof = load_master_cache(path)
    assert loaded["KOSPI"]["005930"].sector_large == "0027"
    assert (fetched_at, asof) == ("2026-07-22T00:00:00Z", "20260722")


def test_missing_cache_is_empty_not_crash(tmp_path):
    assert load_master_cache(tmp_path / "absent.json") == ({}, "", "")
    assert load_sector_names_cache(tmp_path / "absent.json") == ({}, "", "")


def test_sector_names_cache_roundtrip(tmp_path):
    path = tmp_path / "names.json"
    save_sector_names_cache(path, {"0027": "제조"}, fetched_at_utc="T", asof="20260722")
    assert load_sector_names_cache(path) == ({"0027": "제조"}, "T", "20260722")


# ── 조립 ─────────────────────────────────────────────────────────────────────── #


def _markets():
    return {
        "KOSPI": parse_master_mst(_kospi_master(), "KOSPI"),
        "KOSDAQ": parse_master_mst(_kosdaq_master(), "KOSDAQ"),
    }


_NAMES = {
    "0013": "전기·전자", "0015": "운송장비·부품", "0008": "금융", "0027": "제조",
    "1028": "전기·전자", "1027": "기계·장비", "1030": "운송장비·부품",
}


def test_build_taxonomy_groups_by_mid_sector_not_the_dominant_large_one():
    """RS 축 = 중분류. 대분류로 묶으면 코스피 61%·코스닥 72% 가 한 그룹이 돼 RS 가 0 으로 붕괴한다."""
    tax = build_taxonomy(_markets(), _NAMES, fetched_at_utc="T", asof="20260722")
    assert tax.rows["005930"].sector == "전기·전자"      # 대분류 '제조'(0027) 가 아니다
    assert tax.rows["005380"].sector == "운송장비·부품"
    assert tax.rows["247540"].sector == "전기·전자"      # 코스닥 1009 대분류로 뭉치지 않는다
    assert tax.rows["091990"].sector == "기계·장비"
    assert tax.unresolved_sector_codes == ()


def test_build_taxonomy_falls_back_to_large_when_mid_absent():
    """중분류 미부여 종목만 대분류로 떨어진다(지주·금융 등)."""
    tax = build_taxonomy(_markets(), _NAMES, fetched_at_utc="T", asof="20260722")
    assert tax.rows["034730"].sector == "제조"
    assert tax.rows["034730"].sector_code == "0027"


def test_build_taxonomy_exposes_code_when_name_unresolved():
    """이름을 못 받으면 코드값을 그대로 노출한다 — 지어내지 않고, 그룹핑은 계속 정확하다.

    실제로 이 경로를 타는 것이 코스닥 ``1010``(28종목) 이다 — 업종지수 TR 이 이름을 발행하지 않는다.
    """
    tax = build_taxonomy(_markets(), {"0013": "전기·전자"}, fetched_at_utc="T", asof="20260722")
    assert tax.rows["055550"].sector == "0008"
    assert tax.rows["055550"].blank_reason == "sector_name_unresolved"
    assert "0008" in tax.unresolved_sector_codes


def test_build_taxonomy_marks_unassigned_sector_blank_with_reason():
    """마스터 업종코드 0000 = 업종 미부여. 조용히 '미분류' 섹터로 뭉치지 않는다."""
    tax = build_taxonomy(_markets(), _NAMES, fetched_at_utc="T", asof="20260722")
    assert tax.rows["123456"].sector == ""
    assert tax.rows["123456"].blank_reason == "kis_master_sector_unassigned"


def test_load_or_build_taxonomy_downloads_then_serves_from_cache(tmp_path):
    calls: list[str] = []

    def _get_bytes(url: str) -> bytes:
        calls.append(url)
        entry = "kospi_code.mst" if "kospi" in url else "kosdaq_code.mst"
        payload = _kospi_master() if "kospi" in url else _kosdaq_master()
        return _zipped(payload, entry)

    kwargs = {
        "master_cache_path": tmp_path / "master.json",
        "names_cache_path": tmp_path / "names.json",
        "client": _SweepClient(),
        "get_bytes": _get_bytes,
        "today": "20260722",
    }
    first = load_or_build_taxonomy(**kwargs)
    assert first is not None
    assert first.rows["005930"].sector == "전기·전자"
    assert first.asof == "20260722"
    assert len(calls) == 2

    second = load_or_build_taxonomy(**kwargs)
    assert second is not None
    assert len(calls) == 2                              # 같은 날 재다운로드 금지
    assert second.rows["247540"].sector == "전기·전자"


def test_load_or_build_taxonomy_keeps_last_good_when_download_fails(tmp_path):
    """다운로드가 죽어도 마지막 성공본을 **그 취득 시각 그대로** 쓴다(신선도 날조 금지)."""
    master = tmp_path / "master.json"
    save_master_cache(
        master, {"KOSPI": parse_master_mst(_kospi_master(), "KOSPI")},
        fetched_at_utc="2026-07-21T00:00:00Z", asof="20260721",
    )
    save_sector_names_cache(
        tmp_path / "names.json", {"0013": "전기·전자"}, fetched_at_utc="T", asof="20260721"
    )

    def _boom(url: str) -> bytes:
        raise RuntimeError("network down")

    tax = load_or_build_taxonomy(
        master_cache_path=master, names_cache_path=tmp_path / "names.json",
        client=None, get_bytes=_boom, today="20260722",
    )
    assert tax is not None
    assert tax.rows["005930"].sector == "전기·전자"
    assert tax.asof == "20260721"                       # 오늘 날짜로 갈아끼우지 않는다
    assert tax.fetched_at_utc == "2026-07-21T00:00:00Z"


def test_load_or_build_taxonomy_returns_none_without_cache_or_network(tmp_path):
    def _boom(url: str) -> bytes:
        raise RuntimeError("network down")

    assert load_or_build_taxonomy(
        master_cache_path=tmp_path / "m.json", names_cache_path=tmp_path / "n.json",
        client=None, get_bytes=_boom, today="20260722",
    ) is None


def test_load_or_build_taxonomy_rejects_partial_market_refresh(tmp_path):
    """한 시장만 새로 받히면 두 시장의 as-of 가 어긋난 채 한 cross-section 에 섞인다 → 채택 금지."""
    master = tmp_path / "master.json"
    save_master_cache(
        master,
        {"KOSPI": parse_master_mst(_kospi_master(), "KOSPI"),
         "KOSDAQ": parse_master_mst(_kosdaq_master(), "KOSDAQ")},
        fetched_at_utc="2026-07-21T00:00:00Z", asof="20260721",
    )

    def _half(url: str) -> bytes:
        if "kosdaq" in url:
            raise RuntimeError("kosdaq master 503")
        return _zipped(_kospi_master(), "kospi_code.mst")

    tax = load_or_build_taxonomy(
        master_cache_path=master, names_cache_path=tmp_path / "n.json",
        client=None, get_bytes=_half, today="20260722",
    )
    assert tax is not None
    assert tax.asof == "20260721"                       # 부분 갱신 미채택
    assert "247540" in tax.rows                         # 코스닥이 유실되지 않았다


# ── 밸류 벌크(SC-1②) ─────────────────────────────────────────────────────────── #
#
# 이 절의 기준값은 **2026-08-04 원본 마스터 다운로드 실측**이다. 아래 두 상수는 KIS 가 배포하는
# 공개 마스터 파일에서 그대로 잘라온 실레코드 바이트이며(익명화 불요), 합성 픽스처가 못 잡는
# 것을 잡는다: 시장별 꼬리 길이 차이(227/221)가 앞뒤로 나뉘어 들어가는 구조 — 앞 블록은 5바이트
# 시프트, 뒤 블록은 레코드 끝 기준 동일 — 는 실바이트로만 재현된다.

_REAL_KOSPI_005930 = (
    b'005930   KR7005930003\xbb\xef\xbc\xba\xc0\xfc\xc0\xda                                '
    b'ST1002700130000 NN5YYY YYNNNNNNN0NNNNNNNY0002395000000100001NNN00NNN000000020Y09000002782549'
    b'200000000010019750611000000005846278000000000778046685000'
    b'12       0 NYY00133873400057232800058828447225000019.1620260331014001837511NNN'
)
_REAL_KOSDAQ_247540 = (
    b'247540   KR7247540008\xbf\xa1\xc4\xda\xc7\xc1\xb7\xce\xba\xf1\xbf\xa5                            '
    b'ST1100910280000 NY Y    N  0  N    Y0000968000000100001NNN00NNN000000040Y09000000064949'
    b'2000000000500201903050000000000978300000000000489554540'
    b'0012       0 NY0000060540000002090000001240012200000000320260331000094699LD2NNN'
)


def test_parse_master_value_fields_from_a_real_kospi_record():
    """실바이트 회귀 pin — 2026-08-04 원본에서 잘라온 005930 레코드."""
    row = parse_master_mst(_REAL_KOSPI_005930, "KOSPI")["005930"]

    assert row.name == "삼성전자"
    assert row.base_price == 239_500                 # 원
    assert row.listed_shares_k == 5_846_278          # 천주 = 58.5억주
    assert row.market_cap_100m == 14_001_837         # 억원 = 1,400조
    assert row.revenue_100m == 1_338_734             # 억원(기준년월까지 누적)
    assert row.operating_profit_100m == 572_328
    assert row.pretax_profit_100m == 588_284
    assert row.roe_pct == 19.16                      # 연율 %
    assert row.fiscal_period_end == "20260331"
    assert row.par_value == 100
    assert row.list_date == "19750611"
    assert row.settle_month == 12
    # 당기순이익 5바이트 필드는 실제값(~472,25X억)을 담지 못한다 → 복원 대신 폐기 + 사유.
    assert row.net_income_100m is None
    assert row.value_blank_reasons == ("net_income_five_digit_overflow",)


def test_parse_master_value_fields_from_a_real_kosdaq_record():
    """KOSDAQ 은 꼬리가 6바이트 짧고 그 차이가 앞뒤로 나뉜다 — 앞 5 시프트·뒤 끝기준 동일."""
    row = parse_master_mst(_REAL_KOSDAQ_247540, "KOSDAQ")["247540"]

    assert row.name == "에코프로비엠"
    assert row.base_price == 96_800                  # 앞 블록(5바이트 시프트가 맞아야 나온다)
    assert row.listed_shares_k == 97_830
    assert row.list_date == "20190305"
    assert row.par_value == 500
    assert row.settle_month == 12
    assert row.market_cap_100m == 94_699             # 뒤 블록(레코드 끝 기준 — 시장 무관)
    assert row.revenue_100m == 6_054
    assert row.operating_profit_100m == 209
    assert row.pretax_profit_100m == 124
    assert row.net_income_100m == 122
    assert row.roe_pct == 3.0                        # KOSDAQ 은 정수 반올림(KOSPI 는 소수 2자리)
    assert row.fiscal_period_end == "20260331"
    assert row.value_blank_reasons == ()


def test_real_records_satisfy_the_market_cap_identity():
    """기준가 x 상장주수 / 1e5 = 시가총액 — 세 필드의 단위(원·천주·억원)를 동시에 고정한다."""
    for raw, market, code in (
        (_REAL_KOSPI_005930, "KOSPI", "005930"),
        (_REAL_KOSDAQ_247540, "KOSDAQ", "247540"),
    ):
        row = parse_master_mst(raw, market)[code]
        calc = row.base_price * row.listed_shares_k / 100_000
        assert abs(calc - row.market_cap_100m) <= row.market_cap_100m * 0.001


def test_parse_master_rejects_a_one_byte_layout_shift():
    """KIS 가 레코드 폭을 바꾸면 꼬리 창이 통째로 밀린다.

    이때 그룹코드 자리부터 어긋나 **모든 행이 '주식 아님'으로 걸러지며 조용히 빈 결과**가 된다 —
    그대로 두면 빈 업종 분류·빈 밸류 스냅샷이 '오늘 신선한 것'으로 저장된다.
    """
    with pytest.raises(KisMasterParseError, match="0 stock rows"):
        parse_master_mst(_REAL_KOSPI_005930 + b"X", "KOSPI")


def test_parse_master_rejects_an_empty_download():
    with pytest.raises(KisMasterParseError, match="0 stock rows"):
        parse_master_mst(b"", "KOSPI")


def _value_spans(market: str) -> dict[str, tuple[int, int]]:
    tail = _TAIL[market]
    shift = {"KOSPI": 0, "KOSDAQ": -5}[market]
    return {
        "base_price": (41 + shift, 50 + shift),
        "par_value": (93 + shift, 105 + shift),
        "list_date": (105 + shift, 113 + shift),
        "listed_shares_k": (113 + shift, 128 + shift),
        "settle_month": (149 + shift, 151 + shift),
        "revenue": (tail - 64, tail - 55),
        "operating_profit": (tail - 55, tail - 46),
        "pretax_profit": (tail - 46, tail - 37),
        "net_income": (tail - 37, tail - 32),
        "roe": (tail - 32, tail - 23),
        "fiscal_period_end": (tail - 23, tail - 15),
        "market_cap": (tail - 15, tail - 6),
    }


def _fmt(value, width: int) -> bytes:
    """KIS 고정폭 표기: 우측정렬 0 패딩, 음수는 선두 '-' 뒤를 0 으로 채운다."""
    if isinstance(value, int):
        text = ("-" + str(-value).rjust(width - 1, "0")) if value < 0 else str(value).rjust(width, "0")
    else:
        text = str(value).rjust(width, "0")
    assert len(text) == width, (value, width, text)
    return text.encode("ascii")


def _with_values(record: bytes, market: str, **fields) -> bytes:
    """합성 레코드의 꼬리에 밸류 필드를 실제 오프셋으로 심는다(파서와 독립적으로 계산한 좌표)."""
    head, tail = record[:-_TAIL[market]], bytearray(record[-_TAIL[market]:])
    spans = _value_spans(market)
    for name, value in fields.items():
        start, end = spans[name]
        tail[start:end] = _fmt(value, end - start)
    return head + bytes(tail)


def _valued_record(code: str, **fields) -> bytes:
    base = _record("KOSPI", code, "밸류종목", "ST", "0027", "0013", "0000")
    return _with_values(base, "KOSPI", **fields)


def test_zero_and_blank_value_fields_become_none_not_zero():
    """KIS 는 '값 없음'을 0/공백으로 쓴다 — 0 으로 두면 '매출 0원 회사'가 되어 랭킹을 오염시킨다."""
    row = parse_master_mst(_valued_record("000001", market_cap=0, revenue=0, roe=0) + b"\n", "KOSPI")["000001"]

    assert row.market_cap_100m is None
    assert row.revenue_100m is None
    assert row.roe_pct is None
    assert row.fiscal_period_end == ""              # 전부 0 = 미발행(1970-01-01 로 날조 금지)
    assert row.list_date == ""
    assert "roe_missing" in derive_value_metrics(row).blank_reasons


def test_net_income_overflow_is_dropped_but_a_representable_one_is_kept():
    """5바이트 필드는 |값| <= 99,999억만 담는다. 절단본은 폐기, 표현 가능한 값은 그대로 둔다."""
    truncated = parse_master_mst(
        _valued_record("000002", pretax_profit=588_284, net_income=47_225) + b"\n", "KOSPI"
    )["000002"]
    assert truncated.net_income_100m is None
    assert "net_income_five_digit_overflow" in truncated.value_blank_reasons

    # 대조군(실측 034730 SK): 경상이익 10조 초과지만 순이익 99,063 은 필드에 실제로 들어간다.
    intact = parse_master_mst(
        _valued_record("000003", pretax_profit=116_472, net_income=99_063) + b"\n", "KOSPI"
    )["000003"]
    assert intact.net_income_100m == 99_063
    assert intact.value_blank_reasons == ()


def test_roe_sentinel_is_dropped_with_a_reason():
    """실측 sentinel -36100000(17건·자본잠식 종목). 밸류 축에 |ROE| > 1000% 는 없다."""
    row = parse_master_mst(_valued_record("000004", roe=-36_100_000) + b"\n", "KOSPI")["000004"]

    assert row.roe_pct is None
    assert "roe_out_of_range" in row.value_blank_reasons


def _identity_master(count: int, *, break_identity: bool = False) -> bytes:
    lines = []
    for i in range(count):
        mcap = 1_000 + i
        lines.append(_valued_record(
            f"{i:06d}",
            base_price=10_000,
            listed_shares_k=mcap * 10,          # 10,000원 x mcap*10 천주 / 1e5 = mcap 억원
            market_cap=(mcap * 7 if break_identity else mcap),
        ))
    return b"\n".join(lines) + b"\n"


def test_market_cap_identity_guard_passes_on_consistent_records():
    rows = parse_master_mst(_identity_master(60), "KOSPI")
    assert len(rows) == 60


def test_market_cap_identity_guard_fails_loudly_when_the_arithmetic_breaks():
    """오프셋이 밀리면 세 필드가 서로 안 맞는다 — 매 파싱마다 실데이터로 재확인한다."""
    with pytest.raises(KisMasterParseError, match="identity broken"):
        parse_master_mst(_identity_master(60, break_identity=True), "KOSPI")


# ── 밸류 파생 계산 ────────────────────────────────────────────────────────────── #


def test_accumulated_months_uses_the_settle_month_not_a_fixed_quarter():
    assert accumulated_months("20260331", 12) == 3      # 12월 결산 1분기
    assert accumulated_months("20250930", 12) == 9
    assert accumulated_months("20241231", 12) == 12
    assert accumulated_months("20260331", 3) == 12      # 3월 결산사에겐 같은 날짜가 연간이다
    assert accumulated_months("", 12) is None
    assert accumulated_months("20260331", None) is None


def test_derive_value_metrics_annualizes_the_accumulated_period():
    """3개월 누적을 그대로 쓰면 3월 결산 종목보다 4배 싸 보인다 — 12/누적개월로 맞춘 뒤 비율."""
    quarter = parse_master_mst(_valued_record(
        "000010", market_cap=1_000, revenue=100, operating_profit=50, pretax_profit=40,
        net_income=30, roe=10, fiscal_period_end="20260331", settle_month=12,
    ) + b"\n", "KOSPI")["000010"]
    annual = parse_master_mst(_valued_record(
        "000011", market_cap=1_000, revenue=400, operating_profit=200, pretax_profit=160,
        net_income=120, roe=10, fiscal_period_end="20261231", settle_month=12,
    ) + b"\n", "KOSPI")["000011"]

    q, a = derive_value_metrics(quarter), derive_value_metrics(annual)
    assert q.months_accumulated == 3
    assert a.months_accumulated == 12
    assert q.sales_yield == pytest.approx(0.4)         # 100 x 4 / 1,000
    assert q.operating_yield == pytest.approx(0.2)
    assert q.earnings_yield == pytest.approx(0.12)
    assert q.sales_yield == pytest.approx(a.sales_yield)     # 같은 회사면 같은 밸류
    assert q.earnings_yield == pytest.approx(a.earnings_yield)


def test_derive_value_metrics_inverts_equity_from_roe_for_book_to_price():
    row = parse_master_mst(_valued_record(
        "000012", market_cap=1_000, net_income=30, roe=10,
        fiscal_period_end="20260331", settle_month=12,
    ) + b"\n", "KOSPI")["000012"]

    metrics = derive_value_metrics(row)
    assert metrics.equity_100m == pytest.approx(1_200.0)   # 연환산 120억 / 10%
    assert metrics.book_to_price == pytest.approx(1.2)


def test_derive_value_metrics_drops_book_when_income_and_roe_signs_disagree():
    row = parse_master_mst(_valued_record(
        "000013", market_cap=1_000, net_income=-30, roe=10,
        fiscal_period_end="20260331", settle_month=12,
    ) + b"\n", "KOSPI")["000013"]

    metrics = derive_value_metrics(row)
    assert metrics.equity_100m is None
    assert metrics.book_to_price is None
    assert "equity_inversion_nonpositive" in metrics.blank_reasons
    assert metrics.earnings_yield == pytest.approx(-0.12)  # 적자 자체는 부호 그대로 유지


def test_derive_value_metrics_keeps_a_loss_making_book_when_both_signs_are_negative():
    """적자 + 마이너스 ROE = 자기자본은 양수다(실측 051910 LG화학 패턴)."""
    row = parse_master_mst(_valued_record(
        "000014", market_cap=1_000, net_income=-30, roe=-10,
        fiscal_period_end="20260331", settle_month=12,
    ) + b"\n", "KOSPI")["000014"]

    metrics = derive_value_metrics(row)
    assert metrics.equity_100m == pytest.approx(1_200.0)
    assert metrics.book_to_price == pytest.approx(1.2)


def test_derive_value_metrics_refuses_to_compute_without_the_accumulation_period():
    """기준년월/결산월이 없으면 연환산 계수를 모른다 — 3개월치를 연간인 척 섞지 않는다."""
    row = parse_master_mst(_valued_record(
        "000015", market_cap=1_000, revenue=100, fiscal_period_end="00000000",
    ) + b"\n", "KOSPI")["000015"]

    metrics = derive_value_metrics(row)
    assert metrics.sales_yield is None
    assert "fiscal_period_unknown" in metrics.blank_reasons


def test_derive_value_metrics_reports_the_real_kospi_record():
    row = parse_master_mst(_REAL_KOSPI_005930, "KOSPI")["005930"]
    metrics = derive_value_metrics(row)

    assert metrics.months_accumulated == 3
    assert metrics.sales_yield == pytest.approx(1_338_734 * 4 / 14_001_837)
    assert metrics.operating_yield == pytest.approx(572_328 * 4 / 14_001_837)
    assert metrics.roe_pct == 19.16
    # 순이익이 절단본이라 E/P·B/P 는 만들지 않는다 — 10배 틀린 값보다 빈칸+사유가 낫다.
    assert metrics.earnings_yield is None
    assert metrics.book_to_price is None
    # 사유는 한 필드에 하나 — '값이 없다'와 '값을 못 믿는다'가 겹쳐 쌓이지 않는다.
    assert metrics.blank_reasons == ("net_income_five_digit_overflow",)


# ── 밸류 스냅샷 영속·refresh 합류 ─────────────────────────────────────────────── #


def _value_master(market: str = "KOSPI") -> bytes:
    return b"\n".join([
        _with_values(
            _record(market, "005930", "삼성전자", "ST", "0027", "0013", "0000"), market,
            base_price=10_000, listed_shares_k=10_000, market_cap=1_000,
            revenue=100, operating_profit=50, pretax_profit=40, net_income=30, roe=10,
            fiscal_period_end="20260331", settle_month=12, list_date="19750611", par_value=100,
        ),
        _record(market, "123456", "스팩1호", "ST", "0000", "0000", "0000"),   # 밸류 축 전무
    ]) + b"\n"


def test_value_snapshot_roundtrip_preserves_metrics_and_reasons(tmp_path):
    path = tmp_path / "value.json"
    markets = {"KOSPI": parse_master_mst(_value_master(), "KOSPI")}
    snapshot = build_value_snapshot(markets, fetched_at_utc="2026-08-04T00:00:00Z", asof="20260804")
    save_value_master_cache(path, snapshot)

    loaded = load_value_master_cache(path)
    assert loaded is not None
    assert (loaded.fetched_at_utc, loaded.asof) == ("2026-08-04T00:00:00Z", "20260804")
    row = loaded.rows["005930"]
    assert (row.name, row.market) == ("삼성전자", "KOSPI")
    assert row.market_cap_100m == 1_000
    assert row.fiscal_period_end == "20260331"
    assert row.metrics.months_accumulated == 3
    assert row.metrics.sales_yield == pytest.approx(0.4)
    assert row.metrics.book_to_price == pytest.approx(1.2)
    assert row.metrics.roe_pct == 10.0
    assert row.settle_month == 12


def test_value_cache_written_before_the_settle_month_still_reads(tmp_path):
    """결산월을 싣기 전의 캐시(필드 하나 적은 행) — 행은 그대로, 결산월만 None."""
    path = tmp_path / "value.json"
    snapshot = build_value_snapshot(
        {"KOSPI": parse_master_mst(_value_master(), "KOSPI")},
        fetched_at_utc="2026-08-04T00:00:00Z", asof="20260804",
    )
    save_value_master_cache(path, snapshot)
    envelope = json.loads(path.read_text(encoding="utf-8"))
    envelope["rows"] = {code: raw[:-1] for code, raw in envelope["rows"].items()}
    path.write_text(json.dumps(envelope), encoding="utf-8")

    loaded = load_value_master_cache(path)
    assert loaded is not None
    assert loaded.rows["005930"].settle_month is None
    assert loaded.rows["005930"].market_cap_100m == 1_000


def test_value_snapshot_omits_rows_without_any_value_axis(tmp_path):
    """시총도 비율도 없는 행(스팩류)은 빈 껍데기로 저장하지 않는다."""
    snapshot = build_value_snapshot(
        {"KOSPI": parse_master_mst(_value_master(), "KOSPI")},
        fetched_at_utc="T", asof="20260804",
    )
    assert set(snapshot.rows) == {"005930"}
    assert len(snapshot) == 1


def test_load_value_master_cache_is_none_when_absent_or_empty(tmp_path):
    assert load_value_master_cache(tmp_path / "absent.json") is None
    save_value_master_cache(
        tmp_path / "empty.json",
        build_value_snapshot({}, fetched_at_utc="T", asof="20260804"),
    )
    assert load_value_master_cache(tmp_path / "empty.json") is None


def test_master_cache_rows_declare_that_value_fields_are_not_stored(tmp_path):
    """업종 캐시에서 복원한 행의 밸류가 빈 이유를 각인한다 — 조용한 결측이 랭킹에 흘러들지 않게."""
    path = tmp_path / "master.json"
    save_master_cache(
        path, {"KOSPI": parse_master_mst(_value_master(), "KOSPI")},
        fetched_at_utc="T", asof="20260804",
    )
    loaded, _fetched_at, _asof = load_master_cache(path)
    row = loaded["KOSPI"]["005930"]

    assert row.sector_mid == "0013"                  # 업종 축은 캐시로 온전히 복원된다
    assert row.market_cap_100m is None
    assert row.value_blank_reasons == ("master_cache_value_fields_not_stored",)
    assert "master_cache_value_fields_not_stored" in derive_value_metrics(row).blank_reasons


def _value_download(calls: list[str]):
    def _get_bytes(url: str) -> bytes:
        calls.append(url)
        market = "KOSPI" if "kospi" in url else "KOSDAQ"
        entry = "kospi_code.mst" if market == "KOSPI" else "kosdaq_code.mst"
        return _zipped(_value_master(market), entry)
    return _get_bytes


def test_one_download_fills_both_the_sector_and_value_snapshots(tmp_path):
    """같은 zip 한 번으로 업종+밸류 — 밸류 때문에 다시 받지 않는다(2회 다운로드 금지)."""
    calls: list[str] = []
    kwargs = {
        "master_cache_path": tmp_path / "master.json",
        "names_cache_path": tmp_path / "names.json",
        "value_cache_path": tmp_path / "value.json",
        "client": None,
        "get_bytes": _value_download(calls),
        "today": "20260804",
    }
    taxonomy = load_or_build_taxonomy(**kwargs)

    assert taxonomy is not None and taxonomy.asof == "20260804"
    assert len(calls) == 2                            # KOSPI + KOSDAQ 각 1회뿐
    value = load_value_master_cache(tmp_path / "value.json")
    assert value is not None
    assert value.asof == "20260804"
    assert value.rows["005930"].metrics.sales_yield == pytest.approx(0.4)

    load_or_build_taxonomy(**kwargs)
    assert len(calls) == 2                            # 같은 날 재다운로드 금지


def test_stale_value_snapshot_refreshes_even_when_the_sector_cache_is_fresh(tmp_path):
    """업종 캐시는 밸류 원시 필드를 담지 않는다 — 밸류가 stale 이면 마스터를 다시 받아야 한다."""
    master = tmp_path / "master.json"
    save_master_cache(
        master,
        {"KOSPI": parse_master_mst(_value_master("KOSPI"), "KOSPI"),
         "KOSDAQ": parse_master_mst(_value_master("KOSDAQ"), "KOSDAQ")},
        fetched_at_utc="2026-08-04T00:00:00Z", asof="20260804",
    )
    calls: list[str] = []

    taxonomy = load_or_build_taxonomy(
        master_cache_path=master, names_cache_path=tmp_path / "names.json",
        value_cache_path=tmp_path / "value.json", client=None,
        get_bytes=_value_download(calls), today="20260804",
    )

    assert taxonomy is not None
    assert len(calls) == 2                            # 밸류가 없어서 다시 받았다
    value = load_value_master_cache(tmp_path / "value.json")
    assert value is not None and value.asof == "20260804"


def test_value_snapshot_is_not_written_from_a_partial_market_refresh(tmp_path):
    """한 시장만 새 것이면 밸류도 채택 금지 — as-of 어긋난 cross-section 이 랭킹에 섞이지 않게."""
    master = tmp_path / "master.json"
    save_master_cache(
        master,
        {"KOSPI": parse_master_mst(_value_master("KOSPI"), "KOSPI"),
         "KOSDAQ": parse_master_mst(_value_master("KOSDAQ"), "KOSDAQ")},
        fetched_at_utc="2026-08-03T00:00:00Z", asof="20260803",
    )

    def _half(url: str) -> bytes:
        if "kosdaq" in url:
            raise RuntimeError("kosdaq master 503")
        return _zipped(_value_master("KOSPI"), "kospi_code.mst")

    taxonomy = load_or_build_taxonomy(
        master_cache_path=master, names_cache_path=tmp_path / "n.json",
        value_cache_path=tmp_path / "value.json", client=None,
        get_bytes=_half, today="20260804",
    )

    assert taxonomy is not None and taxonomy.asof == "20260803"
    assert load_value_master_cache(tmp_path / "value.json") is None


# ── 상장지수상품 마스터(symbol master 의 ETF·ETN 입력) ──────────────────────────── #


def test_kr_etp_master_is_the_ef_en_rows_the_stock_cache_leaves_out(tmp_path):
    """ETF(EF)·ETN(EN)은 별도 문서로 — 주식(ST) 캐시 계약은 그대로, 두 문서는 겹치지 않는다."""
    import json
    from datetime import UTC, datetime

    from stockbot.markets.kr.sources.kis_sector_master import MASTER_URLS, refresh_kr_etp_master

    etn = _record("KOSPI", "Q500023", "신한 콩 선물 ETN(H)", "EN", "0000", "0000", "0000")
    kospi = _kospi_master() + etn + b"\n"
    zips = {
        MASTER_URLS["KOSPI"]: _zipped(kospi, "kospi_code.mst"),
        MASTER_URLS["KOSDAQ"]: _zipped(_kosdaq_master(), "kosdaq_code.mst"),
    }
    path = tmp_path / "kr_etp_master.json"
    now = datetime(2026, 10, 3, 22, 40, tzinfo=UTC)
    document = refresh_kr_etp_master(path, asof="20261004", now=now, get_bytes=zips.__getitem__)

    assert json.loads(path.read_text(encoding="utf-8")) == document
    assert document["schema_version"] == "etp_universe.v1"
    assert document["market"] == "KR"
    assert document["source_date"] == "20261004"
    assert document["fetched_at_utc"] == "2026-10-03T22:40:00+00:00"
    assert document["symbols"] == [
        {"symbol": "069500", "name": "KODEX 200", "exchange": "KOSPI", "instrument_class": "ETF"},
        {
            "symbol": "Q500023",
            "name": "신한 콩 선물 ETN(H)",
            "exchange": "KOSPI",
            "instrument_class": "ETN",
        },
    ]
    assert document["counts"]["group_ST"] == 8
    assert document["counts"]["kept"] == 2
    # 스캔·업종 캐시는 여전히 주식만 — 같은 zip 에서 ETF·ETN 을 읽지 않는다.
    stocks = parse_master_mst(kospi, "KOSPI")
    assert not {row["symbol"] for row in document["symbols"]} & set(stocks)


def test_kr_etp_master_carries_the_rt_if_dr_fs_mf_groups_as_classes(tmp_path):
    """리츠 RT·인프라펀드 IF·예탁증권 DR·외국주 FS·투자회사 MF 는 종류로 실린다(리드 46 2026-10-13 — 기록,
    게이트 아님). 그 밖의 그룹(수익증권 BC·인수권 SW)은 싣지 않고 센다. 스캔 캐시는 여전히 ST 만."""
    from datetime import UTC, datetime

    from stockbot.markets.kr.sources.kis_sector_master import (
        KR_ETP_FILTER_REVISION,
        MASTER_URLS,
        refresh_kr_etp_master,
    )

    def rec(market: str, code: str, name: str, group: str) -> bytes:
        return _record(market, code, name, group, "0000", "0000", "0000") + b"\n"

    kospi = (
        _kospi_master()
        + rec("KOSPI", "293940", "신한알파리츠", "RT")
        + rec("KOSPI", "088980", "맥쿼리인프라", "IF")
        + rec("KOSPI", "950210", "프레스티지바이오파마", "DR")
        + rec("KOSPI", "900140", "엘브이엠씨홀딩스", "FS")
        + rec("KOSPI", "094800", "맵스리얼티", "MF")
        + rec("KOSPI", "F70100034", "어떤 수익증권", "BC")
        + rec("KOSPI", "J0036221D", "어떤 신주인수권", "SW")
    )
    kosdaq = _kosdaq_master() + rec("KOSDAQ", "900110", "딥커머스", "FS")
    zips = {
        MASTER_URLS["KOSPI"]: _zipped(kospi, "kospi_code.mst"),
        MASTER_URLS["KOSDAQ"]: _zipped(kosdaq, "kosdaq_code.mst"),
    }
    document = refresh_kr_etp_master(
        tmp_path / "kr_etp_master.json",
        asof="20261014",
        now=datetime(2026, 10, 13, 22, 40, tzinfo=UTC),
        get_bytes=zips.__getitem__,
    )

    assert document["filter_revision"] == KR_ETP_FILTER_REVISION
    assert [(r["symbol"], r["exchange"], r["instrument_class"]) for r in document["symbols"]] == [
        ("069500", "KOSPI", "ETF"),
        ("088980", "KOSPI", "INFRA_FUND"),
        ("094800", "KOSPI", "INVESTMENT_COMPANY"),
        ("293940", "KOSPI", "REIT"),
        ("900110", "KOSDAQ", "FOREIGN_SHARE"),
        ("900140", "KOSPI", "FOREIGN_SHARE"),
        ("950210", "KOSPI", "DR"),
    ]
    counts = document["counts"]
    assert (counts["group_BC"], counts["group_SW"], counts["group_FS"]) == (1, 1, 2)
    assert counts["kept_FOREIGN_SHARE"] == 2 and counts["kept"] == 7
    stocks = parse_master_mst(kospi, "KOSPI")
    assert not {row["symbol"] for row in document["symbols"]} & set(stocks)


def test_the_etp_document_contract_keeps_each_market_to_its_own_classes():
    """KR 문서에 US 종류(ETP)·US 문서에 KR 종류(REIT)는 거부 — 조용히 고르지 않는다."""
    from datetime import UTC, datetime

    from stockbot.shared.contracts import etp_universe

    def build(market: str, klass: str) -> dict:
        return etp_universe.build_document(
            market=market,
            source="s",
            source_date="20261014",
            filter_revision="f",
            fetched_at=datetime(2026, 10, 13, tzinfo=UTC),
            counts={},
            rows=[{"symbol": "X1", "name": "x", "exchange": "KOSPI", "instrument_class": klass}],
        )

    assert build("KR", "REIT")["symbols"][0]["instrument_class"] == "REIT"
    with pytest.raises(ValueError):
        build("KR", "ETP")
    with pytest.raises(ValueError):
        build("US", "REIT")
    with pytest.raises(ValueError):
        build("KR", "STOCK")


def test_kr_etp_master_refuses_an_empty_product_list(tmp_path):
    """EF·EN 이 하나도 없으면(빈 응답·레이아웃 이동) 빈 목록을 오늘 것으로 쓰지 않는다."""
    from datetime import UTC, datetime

    from stockbot.markets.kr.sources.kis_sector_master import MASTER_URLS, refresh_kr_etp_master

    only_stocks = {MASTER_URLS["KOSDAQ"]: _zipped(_kosdaq_master(), "kosdaq_code.mst")}
    with pytest.raises(KisMasterParseError):
        refresh_kr_etp_master(
            tmp_path / "kr_etp_master.json",
            asof="20261004",
            now=datetime(2026, 10, 3, tzinfo=UTC),
            get_bytes=only_stocks.__getitem__,
            markets=("KOSDAQ",),
        )
    assert not (tmp_path / "kr_etp_master.json").exists()
