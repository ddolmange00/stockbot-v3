"""DART OpenAPI 클라이언트 — corp_code 매핑 + 공시검색 (T6 부정공시 데이터경로).

DART는 단일 public API(https://opendart.fss.or.kr/api, crtfc_key 인증). V2 dart_api 구조 포팅:
- corpCode.xml ZIP(전 회사 stock_code↔corp_code 매핑) → 1회 다운로드+캐시.
- list.json(공시검색, corp_code+기간) → 최근 공시 표제(report_nm)+접수일(rcept_dt).
공시 표제는 `dart_disclosure.classify_disclosure`(severity 분류)로 부정공시 판정.

순수 파서(stdlib zipfile/ElementTree·외부의존0) + thin fetch(httpx client·get_fn 주입=무네트워크 테스트).
키=discord.env DART_API_KEY(분석키, KIS-scope 아님). 라이브 검증=probe.
"""
from __future__ import annotations

import io
import json
import logging as _logging
import xml.etree.ElementTree as ET
import zipfile
from collections.abc import Callable
from datetime import datetime, timedelta
from pathlib import Path

from stockbot.markets.kr.signals.dart_disclosure import (
    DartSeverityParams,
    DisclosureAssessment,
    DisclosureClassification,
    DisclosureRecord,
    assess_recent_disclosures,
)
from stockbot.markets.kr.sources.dart_structured_risk import load_dart_structured_risk
from stockbot.shared.analysis_lake import cached_json, store_cached_json
from stockbot.shared.utils.logging import get_logger

# DART URL 쿼리스트링에 crtfc_key 가 그대로 들어간다 — httpx 요청 라인 INFO 로깅을 모듈 차원에서
# 음소거(어떤 진입점이 import 해도 커버 · memory feedback-http-client-secret-leak: authed 모듈서 음소거).
_logging.getLogger("httpx").setLevel(_logging.WARNING)

log = get_logger(__name__)

_BASE_URL = "https://opendart.fss.or.kr/api"
_CORPCODE_URL = f"{_BASE_URL}/corpCode.xml"
_LIST_URL = f"{_BASE_URL}/list.json"

# DART list.json status: "000"=정상, "013"=조회 데이터 없음. 그 외는 전부 오류
# (010/011 키오류·020 한도초과·100 부적절값·800 점검·900 미정의). 오류를 "공시 없음"으로
# 중화하면 hard-filter가 fail-OPEN(=토xxx 종목 미차단)이 되므로 오류는 raise→provider None(omit).
_STATUS_OK = "000"
_STATUS_NO_DATA = "013"
_RCEPT_DT_LEN = 8   # YYYYMMDD
_RCEPT_NO_LEN = 14


class DartApiError(Exception):
    """DART API 오류 status(키/한도/서버오류). '데이터 없음'(013)과 구분 — 오류는 omit(None)."""


def _valid_rcept_dt(raw: object) -> str:
    """rcept_dt → 8자리 YYYYMMDD만 통과, 그 외(형식위반/garbage) → "" (불명).

    날짜 불명을 빈 문자열로 명시화 = 하류 recency 게이트가 garbage 날짜를 '최근'으로 오인하지 않게."""
    s = str(raw or "").strip()
    return s if (len(s) == _RCEPT_DT_LEN and s.isdigit()) else ""


def _valid_rcept_no(raw: object) -> str:
    """rcept_no → 공개 DART 14자리 접수번호만 보존, 나머지는 provenance 불명."""
    value = str(raw or "").strip()
    return value if len(value) == _RCEPT_NO_LEN and value.isdigit() else ""


def parse_corp_code_zip(zip_bytes: bytes) -> dict[str, str]:
    """corpCode.xml ZIP → {stock_code(6자리): corp_code(8자리)}. 비상장(stock_code 빈) 제외.

    손상/빈 ZIP → {}(honest, fail-soft). V2 _parse_corp_code_xml 동형(`<list>` 항목).
    DART ZIP은 정확히 CORPCODE.xml 1개 → basename 대소문자 무관 정확매칭(부가 엔트리 오선택 방지)."""
    out: dict[str, str] = {}
    try:
        with zipfile.ZipFile(io.BytesIO(zip_bytes)) as zf:
            names = zf.namelist()
            target = next(
                (n for n in names if n.rsplit("/", 1)[-1].lower() == "corpcode.xml"), None
            )
            if target is None:   # 정확 CORPCODE.xml 부재 → 첫 .xml fallback(여전히 fail-soft)
                target = next((n for n in names if n.lower().endswith(".xml")), None)
            if target is None:
                return out
            xml_data = zf.read(target)
        root = ET.fromstring(xml_data)
    except (zipfile.BadZipFile, ET.ParseError, OSError, KeyError, ValueError):
        return out
    for item in root.findall("list"):
        stock = (item.findtext("stock_code") or "").strip()
        corp = (item.findtext("corp_code") or "").strip()
        if stock and corp:   # stock_code 있는 상장사만(DART stock_code=6자리 ticker, leading-zero 보존)
            out[stock] = corp
    return out


_CORP_NAME_NOISE = ("주식회사", "(주)", "㈜")


def _normalize_corp_name(raw: str) -> str:
    """DART corp_name 정규화 — 법인 접두/접미("주식회사"·"(주)"·"㈜") 제거 + strip.

    뉴스 관련성 사전은 기사 표기(간명)와 대조되므로 법인 수식이 남으면 startswith 매칭이 깨진다.
    """
    name = raw.strip()
    for tok in _CORP_NAME_NOISE:
        name = name.replace(tok, "")
    return name.strip()


def parse_corp_names_zip(zip_bytes: bytes) -> frozenset[str]:
    """corpCode.xml ZIP → 전 법인명 집합(**비상장 포함**·정규화) — 뉴스 관련성 사전(2026-07-18).

    비상장 자회사 처리의 사전 원천: 확장 토큰이 실존 **법인명**(상장/비상장 무관 — "카카오
    모빌리티")의 시작이면 본체 언급이 아니다. 자회사발 중대 재료(매각·IPO)는 기사가 모회사를
    명시 언급하므로 본체 토큰이 별도 생존(기각의 위음성 노출 좁음). 손상 ZIP → frozenset()
    (fail-soft — parse_corp_code_zip 동형). 2자 미만 이름은 노이즈로 제외.
    """
    names: set[str] = set()
    try:
        with zipfile.ZipFile(io.BytesIO(zip_bytes)) as zf:
            target = next(
                (n for n in zf.namelist() if n.rsplit("/", 1)[-1].lower() == "corpcode.xml"),
                None,
            ) or next((n for n in zf.namelist() if n.lower().endswith(".xml")), None)
            if target is None:
                return frozenset()
            root = ET.fromstring(zf.read(target))
    except (zipfile.BadZipFile, ET.ParseError, OSError, KeyError, ValueError):
        return frozenset()
    for item in root.findall("list"):
        name = _normalize_corp_name(item.findtext("corp_name") or "")
        if len(name) >= 2:
            names.add(name)
    return frozenset(names)


def load_dart_corp_names(
    get_bytes: Callable[[str, dict[str, str]], bytes],
    api_key: str,
    cache_path: Path,
    today_yyyymmdd: str,
) -> frozenset[str]:
    """DART 전 법인명 사전 — 일 캐시(당일 히트 = 0콜·미스 = corpCode 1콜 다운로드 후 캐시).

    실패는 전부 fail-soft(frozenset() — 뉴스 필터는 상장사 사전만으로 폴백). 캐시 파일 =
    {"date": YYYYMMDD, "names": [...]} JSON.
    """
    try:
        if cache_path.exists():
            cached = json.loads(cache_path.read_text(encoding="utf-8"))
            if cached.get("date") == today_yyyymmdd and isinstance(cached.get("names"), list):
                return frozenset(n for n in cached["names"] if isinstance(n, str))
    except (OSError, ValueError):
        pass  # 손상 캐시 → 재다운로드
    try:
        names = parse_corp_names_zip(get_bytes(_CORPCODE_URL, {"crtfc_key": api_key}))
    except Exception as exc:  # fail-soft: 사전 결손이 스캔을 죽이지 않음
        log.warning("dart corp-name dictionary download failed: %s", exc)
        return frozenset()
    if names:
        try:
            cache_path.parent.mkdir(parents=True, exist_ok=True)
            cache_path.write_text(
                json.dumps({"date": today_yyyymmdd, "names": sorted(names)},
                           ensure_ascii=False),
                encoding="utf-8",
            )
        except OSError as exc:
            log.warning("dart corp-name cache write failed: %s", exc)
    return names


def parse_disclosure_list(payload: dict) -> list[DisclosureRecord]:
    """list.json 응답 → [DisclosureRecord].

    status 계약(원칙 A): "000"=정상(list 파싱), "013"=조회 데이터 없음(→[] = 진짜 공시 없음=clean),
    그 외/비dict/status 부재 → DartApiError raise(오류를 'clean'으로 중화 금지 = hard-filter fail-OPEN 방지).
    provider/fetch 호출부가 catch→None(omit). rcept_dt는 8자리 YYYYMMDD만 통과(garbage→"")."""
    if not isinstance(payload, dict):
        raise DartApiError("DART payload is not a dict")
    status = payload.get("status")
    if status == _STATUS_NO_DATA:
        return []   # 조회 데이터 없음 = 이 기간 공시 없음(정상, clean)
    if status != _STATUS_OK:
        raise DartApiError(f"DART status={status}")   # 오류 → 불명(omit), 'clean' 아님
    # status=000은 DART 계약상 정상 응답이고 list를 반드시 포함(데이터 없음은 013). 따라서 000인데
    # list 키 부재/비list 타입 = malformed success → 'clean'으로 중화하면 fail-OPEN → raise(omit).
    # (빈 list []는 유효 타입 → 정상 clean으로 통과.)
    items = payload.get("list")
    if not isinstance(items, list):
        raise DartApiError("DART status=000 but 'list' missing/invalid")
    out: list[DisclosureRecord] = []
    for it in items:
        if not isinstance(it, dict):
            continue
        nm = str(it.get("report_nm") or "").strip()
        if nm:
            out.append(DisclosureRecord(
                report_nm=nm,
                rcept_dt=_valid_rcept_dt(it.get("rcept_dt")),
                rcept_no=_valid_rcept_no(it.get("rcept_no")),
            ))
    return out


class OpenDartServiceError(RuntimeError):
    """OpenDART 가 ZIP 대신 오류 응답(``<result><status>…</status><message>…</message></result>``)을 준 것.

    2026-10-08 저녁부터 corpCode.xml 이 ``status 800``(시스템 점검으로 서비스 중지)을 돌려줬는데, 파서가 그것을
    빈 매핑으로 바꿔 KR 종목분석 전체가 "고유번호 없음(LookupError)"으로 실패했다 — 원인을 숨기지 않는다.
    ``desk_reason`` = 데스크·작업 로그에 그대로 쓰는 한 줄."""

    def __init__(self, status: str, message: str) -> None:
        self.status = status
        self.message = message
        self.desk_reason = f"OpenDART 응답 오류(status {status}: {message})"
        super().__init__(self.desk_reason)


def _service_error(body: bytes) -> OpenDartServiceError | None:
    """ZIP 이 아닌 OpenDART 오류 본문(XML 또는 JSON)의 status·message, 아니면 None."""
    text = body[:2000].decode("utf-8", "replace").strip()
    status = message = None
    if text.startswith("<"):
        try:
            root = ET.fromstring(text)
        except ET.ParseError:
            return None
        status = (root.findtext("status") or "").strip() or None
        message = " ".join((root.findtext("message") or "").split())
    elif text.startswith("{"):
        try:
            payload = json.loads(text)
        except ValueError:
            return None
        if isinstance(payload, dict):
            status = str(payload.get("status") or "").strip() or None
            message = " ".join(str(payload.get("message") or "").split())
    if status is None or status == "000":
        return None
    return OpenDartServiceError(status, message or "")


def fetch_corp_code_map(
    get_bytes: Callable[[str, dict[str, str]], bytes], api_key: str
) -> dict[str, str]:
    """corpCode.xml ZIP 다운로드 → {stock_code: corp_code}. get_bytes(url, params)→ZIP bytes 주입.

    ZIP 이 아니고 OpenDART 오류 본문이면 :class:`OpenDartServiceError` (빈 매핑으로 숨기지 않는다)."""
    body = get_bytes(_CORPCODE_URL, {"crtfc_key": api_key})
    if not zipfile.is_zipfile(io.BytesIO(body)):
        error = _service_error(body)
        if error is not None:
            raise error
    return parse_corp_code_zip(body)


# 고유번호(corp_code)는 회사에 붙는 영구 번호라, 오늘 목록을 못 받으면 최근 성공 목록을 쓴다 — 빠지는 것은
# 그 뒤 신규 상장뿐(그 종목은 "고유번호 없음"으로 정직하게 실패). 이보다 오래된 목록은 쓰지 않는다.
CORP_CODE_MAX_STALE_DAYS = 30


def load_dart_corp_code_map(
    get_bytes: Callable[[str, dict[str, str]], bytes],
    api_key: str,
    cache_path: str | Path,
    today_yyyymmdd: str,
) -> dict[str, str]:
    """Load the listed-company mapping from a daily cache or fetch it once.

    캐시에서 받아들이는 조건은 **fetch 가 만들어 내는 것과 같아야 한다**: 6자리 종목코드(영숫자) +
    8자리 corp_code. 예전에는 캐시 판독만 ``isdigit()`` 을 요구해, KRX 신 코드체계의 영문 포함
    코드(실측 ``0013V0``·``0017J0``)가 **fetch 직후에는 있고 캐시 히트에서는 사라지는** 비대칭이
    있었다(2026-08-04 SC-3 실측: 같은 스크립트의 커버리지가 96↔97 로 흔들림). 같은 함수가 캐시
    상태에 따라 다른 맵을 돌려주면 그것을 소비하는 산출물이 비결정적이 된다.

    잘못된 날짜·손상 캐시·빈 매핑은 공식 ZIP 재조회를 부르고, 못 쓸 조회 결과는 성공한 하루로 캐시되지
    않는다. 재조회가 OpenDART 오류(점검 status 800·HTTP 302 점검 페이지·네트워크 실패)나 빈 결과면 최근 성공 목록(30일 안)을 쓰고 경고를
    남긴다 — 그것도 없으면 오류는 :class:`OpenDartServiceError` 로 올라가고, 빈 결과는 빈 매핑이다.
    """
    if len(today_yyyymmdd) != 8 or not today_yyyymmdd.isdigit():
        raise ValueError("today_yyyymmdd must be YYYYMMDD")
    cached = cached_json(cache_path)
    held: dict[str, str] = {}
    held_date = ""
    if isinstance(cached, dict):
        raw_mapping = cached.get("mapping")
        if isinstance(raw_mapping, dict):
            held = {
                symbol: corp_code
                for symbol, corp_code in raw_mapping.items()
                if isinstance(symbol, str)
                and len(symbol) == 6
                and symbol.isalnum()
                and isinstance(corp_code, str)
                and len(corp_code) == 8
                and corp_code.isdigit()
            }
            held_date = str(cached.get("date") or "")
    if held and held_date == today_yyyymmdd:
        return held
    try:
        mapping = fetch_corp_code_map(get_bytes, api_key)
    except Exception as exc:
        # OpenDART down for maintenance answers either a status-800 XML (OpenDartServiceError) or,
        # since 2026-10-11 morning, an HTTP 302 to its notice page (the getter's HTTP error); a
        # network failure is the same "no answer today". Only with a usable recent map — otherwise
        # the error goes up as it is.
        if _usable_stale(held, held_date, today_yyyymmdd):
            log.warning(
                "dart_corp_codes_stale",
                extra={
                    "held_date": held_date,
                    "dart_status": getattr(exc, "status", None)
                    or getattr(getattr(exc, "response", None), "status_code", None)
                    or type(exc).__name__,
                    "dart_message": getattr(exc, "message", None) or str(exc).splitlines()[0][:120] if str(exc) else "",
                },
            )
            return held
        raise
    if mapping:
        store_cached_json(cache_path, {"date": today_yyyymmdd, "mapping": mapping})
        return mapping
    if _usable_stale(held, held_date, today_yyyymmdd):
        log.warning("dart_corp_codes_stale", extra={"held_date": held_date, "dart_status": "EMPTY"})
        return held
    return mapping


def _usable_stale(held: dict[str, str], held_date: str, today_yyyymmdd: str) -> bool:
    """최근 성공 목록을 오늘 대신 써도 되는가(:data:`CORP_CODE_MAX_STALE_DAYS` 안, 미래 날짜 아님)."""
    if not held or len(held_date) != 8 or not held_date.isdigit():
        return False
    try:
        age = (
            datetime.strptime(today_yyyymmdd, "%Y%m%d") - datetime.strptime(held_date, "%Y%m%d")
        ).days
    except ValueError:
        return False
    return 0 <= age <= CORP_CODE_MAX_STALE_DAYS


def fetch_disclosure_list(
    get_json: Callable[[str, dict[str, str]], dict],
    api_key: str,
    corp_code: str,
    bgn_de: str,
    end_de: str,
) -> list[DisclosureRecord]:
    """list.json 공시검색(corp_code, 기간 YYYYMMDD) → [DisclosureRecord]. get_json(url,params)→dict 주입."""
    payload = get_json(_LIST_URL, {
        "crtfc_key": api_key, "corp_code": corp_code,
        "bgn_de": bgn_de, "end_de": end_de, "page_count": "100",
    })
    return parse_disclosure_list(payload)


def load_disclosure_list_cached(
    get_json: Callable[[str, dict[str, str]], dict],
    api_key: str,
    corp_code: str,
    bgn_de: str,
    end_de: str,
    cache_path: str | Path,
) -> list[DisclosureRecord]:
    """Cache one exact corp/date disclosure query, including verified empty results."""
    if not isinstance(api_key, str) or not api_key.strip():
        raise ValueError("api_key is required")
    if len(corp_code) != 8 or not corp_code.isdigit():
        raise ValueError("corp_code must be eight digits")
    for value, name in ((bgn_de, "bgn_de"), (end_de, "end_de")):
        if len(value) != 8 or not value.isdigit():
            raise ValueError(f"{name} must be YYYYMMDD")
    if bgn_de > end_de:
        raise ValueError("bgn_de cannot exceed end_de")

    cached = cached_json(cache_path)
    if (
        isinstance(cached, dict)
        and cached.get("corp_code") == corp_code
        and cached.get("bgn_de") == bgn_de
        and cached.get("end_de") == end_de
        and isinstance(cached.get("records"), list)
    ):
        records: list[DisclosureRecord] = []
        valid = True
        for raw in cached["records"]:
            if not isinstance(raw, dict):
                valid = False
                break
            report_name = raw.get("report_nm")
            receipt_date = raw.get("rcept_dt", "")
            receipt_no = raw.get("rcept_no", "")
            if (
                not isinstance(report_name, str)
                or not report_name.strip()
                or not isinstance(receipt_date, str)
                or not isinstance(receipt_no, str)
                or receipt_date not in {"", _valid_rcept_dt(receipt_date)}
                or receipt_no not in {"", _valid_rcept_no(receipt_no)}
            ):
                valid = False
                break
            records.append(DisclosureRecord(
                report_nm=report_name.strip(),
                rcept_dt=receipt_date,
                rcept_no=receipt_no,
            ))
        if valid:
            return records

    records = fetch_disclosure_list(get_json, api_key, corp_code, bgn_de, end_de)
    store_cached_json(cache_path, {
        "corp_code": corp_code,
        "bgn_de": bgn_de,
        "end_de": end_de,
        "records": [
            {
                "report_nm": item.report_nm,
                "rcept_dt": item.rcept_dt,
                "rcept_no": item.rcept_no,
            }
            for item in records
        ],
    })
    return records


class DartDisclosureProvider:
    """ticker → 최근 공시 부정성 판정(DisclosureAssessment). corp_code 맵 1회 캐시(전 회사).

    get_bytes/get_json 주입(httpx 바인딩=라이브, fixture=테스트). 매핑/조회 실패 → None(fail-soft).

    **수명 계약(M-6 갱신 2026-07-07)**: provider는 **시간-유한(bounded) run 단위**로 생성·폐기.
    ①scan-run(build_*_provider 패턴) ②observe 세션(M-6 news-invalidation: NewsDisclosureMonitor 가
    세션당 1회 생성 — corp_code 맵[수MB ZIP]은 세션 캐시가 목적에 부합, 폴마다 재생성=300s 마다
    재다운로드 낭비라 세션 수명으로 완화). bounded retry/cap 은 그 한 run/세션 내에서만 유효 — cap
    소진 후 {} 고정은 '이번 run 에서 DART 죽음'을 의미하고, 다음 run(scan)/재기동(observe 는
    --max-runtime-sec·일일 재기동으로 시간-유한)은 fresh provider 로 재시작. **무기한 상주 재사용은
    여전히 금지**(cap 소진이 영구화 — 계약의 원 우려). cap 소진 시 get_assessment→None(no_data) =
    M-6 소비자 발화 0(오청산 방향 아님·단 그 세션 공시 감시 침묵 degrade — 로그로만 표면)."""

    # 빈/실패 corp_map은 영구 캐시 금지(Codex MAJOR): 일시 다운로드 실패 한 번이 provider 수명 내내
    # DART를 조용히 죽이는 것 방지. 유효 DART corp_map은 상장사 수천 개 → empty=실패로 취급, 재시도.
    # 단 영구 outage에 종목마다 수MB ZIP 재다운로드하지 않도록 시도 횟수 cap(소진 후 {} 고정).
    _MAX_MAP_ATTEMPTS = 3

    def __init__(
        self,
        api_key: str,
        get_bytes: Callable[[str, dict[str, str]], bytes],
        get_json: Callable[[str, dict[str, str]], dict],
        *,
        params: DartSeverityParams | None = None,
        cache_dir: str | Path | None = None,
        history_lookback_days: int = 450,
    ) -> None:
        self._key = api_key
        self._get_bytes = get_bytes
        self._get_json = get_json
        self._params = params or DartSeverityParams()
        self._cache_dir = Path(cache_dir) if cache_dir is not None else None
        if history_lookback_days < self._params.max_age_days:
            raise ValueError("history_lookback_days cannot be shorter than max_age_days")
        self._history_lookback_days = int(history_lookback_days)
        self._corp_map: dict[str, str] | None = None   # 비어있지 않은 성공 맵만 캐시
        self._map_attempts = 0

    def corp_code_map(self) -> dict[str, str]:
        """종목→corp_code 맵(이 provider 가 이미 받아 둔 것, 시도 소진이면 {}). S12-e 거버넌스 레인이
        같은 맵을 공유하려고 쓰는 공개 접근자 — 별도 맵을 두면 두 축이 다른 날 매핑을 쓴다."""
        return self._ensure_map()

    def _ensure_map(self) -> dict[str, str]:
        if self._corp_map is not None:   # 성공(non-empty) 또는 시도소진({}) 고정
            return self._corp_map
        while self._map_attempts < self._MAX_MAP_ATTEMPTS:
            self._map_attempts += 1
            try:
                m = fetch_corp_code_map(self._get_bytes, self._key)
            except Exception:
                m = {}   # fail-soft: 네트워크/파싱 실패
            if m:                     # 유효 맵 → 캐시 확정
                self._corp_map = m
                return m
        self._corp_map = {}           # 시도 소진 → {} 고정(더는 재다운로드 안 함)
        # M-6: 침묵 degrade 표면화 — 이 run/세션의 DART 가 죽었음(전 심볼 get_assessment→None).
        log.warning(
            "dart_corp_map_unavailable",
            extra={"attempts": self._map_attempts,
                   "note": "corp_code map download failed — DART assessments omitted this run"},
        )
        return self._corp_map

    def get_assessment(self, symbol: str, *, bgn_de: str, end_de: str) -> DisclosureAssessment | None:
        corp = self._ensure_map().get(symbol)
        if not corp:
            return None   # 매핑 실패/비상장 → omit(honest)
        try:
            history_begin = (
                datetime.strptime(end_de, "%Y%m%d").date()
                - timedelta(days=self._history_lookback_days)
            ).strftime("%Y%m%d")
            query_begin = min(bgn_de, history_begin)
            if self._cache_dir is None:
                recs = fetch_disclosure_list(
                    self._get_json, self._key, corp, query_begin, end_de
                )
            else:
                recs = load_disclosure_list_cached(
                    self._get_json, self._key, corp, query_begin, end_de,
                    self._cache_dir / f"disclosures_{corp}_{query_begin}_{end_de}.json",
                )
        except Exception:
            return None   # 조회 실패 → fail-soft
        base = assess_recent_disclosures(recs, self._params, as_of=end_de)
        structured = load_dart_structured_risk(
            self._get_json,
            self._key,
            corp,
            recs,
            begin=bgn_de,
            as_of=end_de,
            include_events=False,
            cache_dir=self._cache_dir,
        )
        classifications = [
            DisclosureClassification(
                category=fact.category,
                severity=fact.severity,
                matched_keyword=fact.endpoint,
                block_entry=fact.block_entry,
                warn=fact.severity <= self._params.warn_threshold,
            )
            for fact in structured.facts
            if fact.severity < 0
        ]
        candidates = [item for item in (base.worst, *classifications) if item is not None]
        worst = min(candidates, key=lambda item: item.severity) if candidates else None
        return DisclosureAssessment(
            block_entry=bool(worst and worst.block_entry),
            min_severity=worst.severity if worst is not None else 0,
            n_filings=base.n_filings,
            worst=worst,
            categories=sorted({*base.categories, *(item.category for item in classifications)}),
            best_positive=base.best_positive,
            max_severity=base.max_severity,
            evaluation_status=structured.evaluation_status,
            structured_sources=tuple(
                f"{endpoint}:{status}" for endpoint, status in structured.source_statuses
            ),
            structured_errors=structured.errors,
        )
