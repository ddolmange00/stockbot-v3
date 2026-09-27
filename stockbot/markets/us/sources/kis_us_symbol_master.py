"""KIS 공개 해외종목 마스터의 미국 주식 한글명 공급자.

상장 범위 정본은 NASDAQ Symbol Directory다. 이 모듈은 그 범위를 바꾸지 않고 KIS가 공개한
``nas/nys/ams`` 마스터에서 한글명만 보강한다. 파일은 인증이 필요 없는 공개 ZIP이지만 다운로드와
파싱은 네트워크 권한을 가진 분석 워커에서만 수행하고, keyless 대시보드는 결과 JSON만 읽는다.

KIS 공식 예제의 ``pandas.read_table``은 첫 행을 헤더로 소비한다. 원본에는 헤더 행이 없으므로 여기서는
각 줄을 직접 파싱해 첫 종목이 사라지지 않게 한다.
"""
from __future__ import annotations

import io
import urllib.request
import zipfile
from collections.abc import Callable
from dataclasses import dataclass

KIS_US_MASTER_URLS = {
    venue: f"https://new.real.download.dws.co.kr/common/master/{venue}mst.cod.zip"
    for venue in ("nas", "nys", "ams")
}

_VENUE_NAMES = {"nas": "NASDAQ", "nys": "NYSE", "ams": "AMEX"}
_EXPECTED_COLUMNS = 24
_MAX_ARCHIVE_BYTES = 32 * 1024 * 1024
_MAX_MEMBER_BYTES = 64 * 1024 * 1024


class KisUsMasterError(ValueError):
    """공개 마스터가 계약과 달라 안전하게 결합할 수 없을 때 발생한다."""


@dataclass(frozen=True)
class KisUsSymbolName:
    symbol: str
    name_ko: str
    name_en: str
    venue: str
    #: KIS 증권 유형(1 지수 · 2 주식 · 3 ETP · 4 워런트). 사전 작업만 ETP 를 함께 받는다.
    security_type: str = "2"

    def to_dict(self) -> dict[str, str]:
        return {
            "name_ko": self.name_ko,
            "name_en": self.name_en,
            "venue": self.venue,
        }


def _normalize_symbol(raw: str) -> str:
    # KIS는 클래스주를 BRK/A로, NASDAQ/NYSE listing 파일은 BRK.A로 표기한다.
    return str(raw or "").strip().upper().replace("/", ".")


def parse_kis_us_master(
    raw: bytes, *, venue: str, security_types: frozenset[str] = frozenset({"2"})
) -> dict[str, KisUsSymbolName]:
    """CP949 탭 구분 마스터를 파싱한다. 기본은 Security type 2(주식)만 반환한다.

    ``security_types`` 는 종목명 사전(`scripts/ops/data_jobs/symbol_dictionary.py`)이 ETP(3)를
    함께 받을 때만 넓힌다 — 검색 유니버스 마스터(주식만)의 범위는 바뀌지 않는다.
    """
    if venue not in _VENUE_NAMES:
        raise KisUsMasterError(f"unsupported KIS US venue: {venue!r}")
    try:
        text = raw.decode("cp949")
    except UnicodeDecodeError as exc:
        raise KisUsMasterError(f"{venue} master is not valid CP949: {exc}") from exc

    names: dict[str, KisUsSymbolName] = {}
    for line_no, line in enumerate(text.splitlines(), start=1):
        if not line.strip():
            continue
        columns = line.split("\t")
        if len(columns) != _EXPECTED_COLUMNS:
            raise KisUsMasterError(
                f"{venue} master line {line_no} must have {_EXPECTED_COLUMNS} columns; "
                f"got {len(columns)}"
            )
        security_type = columns[8].strip()
        if security_type not in security_types:
            continue
        symbol = _normalize_symbol(columns[4])
        name_ko = columns[6].strip()
        name_en = columns[7].strip()
        if not symbol or not name_ko:
            continue
        names.setdefault(
            symbol,
            KisUsSymbolName(
                symbol=symbol,
                name_ko=name_ko,
                name_en=name_en,
                venue=_VENUE_NAMES[venue],
                security_type=security_type,
            ),
        )
    return names


def _http_get(url: str, *, timeout: float = 20.0) -> bytes:
    request = urllib.request.Request(
        url,
        headers={"User-Agent": "Mozilla/5.0 (stockbot-kis-us-symbol-master)"},
    )
    with urllib.request.urlopen(request, timeout=timeout) as response:  # 고정 KIS 공개 호스트
        declared = response.headers.get("Content-Length")
        if declared and int(declared) > _MAX_ARCHIVE_BYTES:
            raise KisUsMasterError(f"KIS US master archive too large: {declared} bytes")
        payload = response.read(_MAX_ARCHIVE_BYTES + 1)
    if len(payload) > _MAX_ARCHIVE_BYTES:
        raise KisUsMasterError("KIS US master archive exceeds size limit")
    return payload


def _read_expected_member(payload: bytes, *, venue: str) -> bytes:
    expected = f"{venue}mst.cod"
    try:
        with zipfile.ZipFile(io.BytesIO(payload)) as archive:
            # 실파일 중앙 디렉터리는 ``NASMST.COD`` 대문자다. 경로 구성요소가 없는 정확한
            # basename 하나만 case-insensitive로 허용하고 extract는 사용하지 않는다.
            matches = [
                item for item in archive.infolist()
                if "/" not in item.filename
                and "\\" not in item.filename
                and item.filename.casefold() == expected.casefold()
            ]
            if len(matches) != 1:
                raise KisUsMasterError(
                    f"{venue} archive missing unique expected member {expected!r}"
                )
            info = matches[0]
            if info.file_size > _MAX_MEMBER_BYTES:
                raise KisUsMasterError(f"{expected} exceeds uncompressed size limit")
            return archive.read(info)
    except zipfile.BadZipFile as exc:
        raise KisUsMasterError(f"{venue} master is not a valid ZIP archive") from exc


def load_kis_us_symbol_names(
    *,
    http_get: Callable[[str], bytes] = _http_get,
    security_types: frozenset[str] = frozenset({"2"}),
) -> dict[str, KisUsSymbolName]:
    """NASDAQ·NYSE·AMEX 공개 마스터를 내려받아 심볼별 한글명으로 합친다."""
    combined: dict[str, KisUsSymbolName] = {}
    for venue, url in KIS_US_MASTER_URLS.items():
        member = _read_expected_member(http_get(url), venue=venue)
        parsed = parse_kis_us_master(member, venue=venue, security_types=security_types)
        for symbol, item in parsed.items():
            combined.setdefault(symbol, item)
    return combined


__all__ = [
    "KIS_US_MASTER_URLS",
    "KisUsMasterError",
    "KisUsSymbolName",
    "load_kis_us_symbol_names",
    "parse_kis_us_master",
]
