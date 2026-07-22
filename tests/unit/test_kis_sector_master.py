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
import zipfile

import pytest
from trade.observe.providers.kis_sector_master import (
    KisMasterParseError,
    build_taxonomy,
    fetch_sector_names,
    load_master_cache,
    load_or_build_taxonomy,
    load_sector_names_cache,
    parse_master_mst,
    parse_sector_names,
    save_master_cache,
    save_sector_names_cache,
    unzip_master,
)
from trade.observe.providers.krx_sector import SectorClassRow, apply_kis_sector_taxonomy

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


# ── 오버레이(소비자 계약) ─────────────────────────────────────────────────────── #


def _krx_rows() -> dict[str, SectorClassRow]:
    return {
        "005930": SectorClassRow(sector="전기전자", return_pct=1.5, market_cap_krw=5e14, name="삼성전자"),
        "123456": SectorClassRow(sector="기타", return_pct=0.1, market_cap_krw=1e10, name="스팩1호"),
        "999999": SectorClassRow(sector="서비스업", return_pct=-0.3, market_cap_krw=2e11, name="신규상장"),
    }


def _taxonomy():
    return build_taxonomy(
        _markets(), _NAMES, fetched_at_utc="T", asof="20260722"
    )


def test_overlay_replaces_sector_but_never_the_numeric_axis():
    rows, stats = apply_kis_sector_taxonomy(_krx_rows(), _taxonomy())
    assert rows["005930"].sector == "전기·전자"           # KIS 1차
    assert rows["005930"].return_pct == 1.5              # 수치 축 불변
    assert rows["005930"].market_cap_krw == 5e14
    assert stats.from_kis == 1


def test_overlay_falls_back_to_krx_for_symbols_absent_from_master():
    rows, stats = apply_kis_sector_taxonomy(_krx_rows(), _taxonomy())
    assert rows["999999"].sector == "서비스업"           # 마스터 미수록 → KRX 유지
    assert stats.krx_fallback_missing == 1


def test_overlay_keeps_krx_sector_when_kis_leaves_it_unassigned():
    rows, stats = apply_kis_sector_taxonomy(_krx_rows(), _taxonomy())
    assert rows["123456"].sector == "기타"
    assert stats.kis_unassigned_krx_kept == 1


def test_overlay_reports_unclassified_instead_of_inventing_a_sector():
    krx = {"123456": SectorClassRow(sector="", return_pct=0.1, market_cap_krw=1e10, name="")}
    rows, stats = apply_kis_sector_taxonomy(krx, _taxonomy())
    assert rows["123456"].sector == ""
    assert stats.unclassified == 1


def test_overlay_is_identity_when_taxonomy_is_none():
    """마스터 확보 실패 = 구 KRX 단독 거동(회귀 0)."""
    original = _krx_rows()
    rows, stats = apply_kis_sector_taxonomy(original, None)
    assert rows == original
    assert stats.from_kis == 0


def test_overlay_fills_missing_name_from_master():
    krx = {"005930": SectorClassRow(sector="전기전자", return_pct=1.0, market_cap_krw=1e14, name="")}
    rows, _ = apply_kis_sector_taxonomy(krx, _taxonomy())
    assert rows["005930"].name == "삼성전자"


def test_overlay_uses_sector_code_when_name_unresolved():
    tax = build_taxonomy(_markets(), {}, fetched_at_utc="T", asof="20260722")
    krx = {"005930": SectorClassRow(sector="전기전자", return_pct=1.0, market_cap_krw=1e14, name="")}
    rows, stats = apply_kis_sector_taxonomy(krx, tax)
    assert rows["005930"].sector == "0013"
    assert stats.kis_code_only == 1
