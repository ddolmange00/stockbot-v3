"""SEC EDGAR read-only client + XBRL financial normalization (SU-3).

미장 재무의 **정본** 소스다 — SEC 가 공시받은 XBRL 사실(companyfacts)을 그대로 읽어 KR 의 DART
경로(:mod:`trade.observe.providers.dart_company_fundamentals`)와 **같은 깊이**의 분기/연간
:class:`~trade.shared.contracts.company_analysis.FinancialPeriod` 시계열로 정규화한다.

무키(2026-08-05 실측 200):
  · ``www.sec.gov/files/company_tickers.json``  — 티커→CIK 맵(일 1회 디스크 캐시).
  · ``data.sec.gov/api/xbrl/companyfacts/CIK{10자리}.json`` — 한 회사의 us-gaap/dei 전 개념(1콜).
  · ``data.sec.gov/api/xbrl/companyconcept/CIK{10자리}/{taxo}/{tag}.json`` — 단일 개념(진단용).

UA 필수(회사명+연락처 · SEC 정책). 형식 = ``STOCKBOT research <메일>``. 메일은 코드 리터럴이
아니라 :data:`SEC_CONTACT_EMAIL` 상수(호출부가 설정으로 덮을 수 있음)이며 로그로 출력하지 않는다.
스로틀은 OS 임시경로의 파일 락+마지막 요청 시각을 모든 stockbot 프로세스가 공유해 합산 10 req/s를
지킨다(분석 1건이 1~2콜이라 여유롭지만, 벌크 자식과 워커 본체가 겹쳐도 각자 10 req/s가 되지 않는다).
URL 에 키가 없어
httpx INFO 로깅 음소거는 불요(무키 — 2026-08-05 확인).

경계: **read-only · 주문 무관**. ``us_trade`` → ``trade.shared`` 단방향(계약만 재사용).

실측 계보(2026-08-05 · AAPL CIK 320193 · MSFT 789019):
  · 손익(Revenue/OperatingIncome/NetIncome/GrossProfit)·EPS 는 10-Q 가 **당분기 3개월** 값을
    직접 발행한다(duration ≈ 90일 행). 연간은 duration ≈ 365일(10-K).
  · 현금흐름(OCF)·이자지급·CapEx 는 10-Q 가 **연초 누적**만 발행한다(Q2=6개월·Q3=9개월). 그래서
    같은 사업연도 형제 분기를 **차분**해 3개월로 정정한다(DART ``resolve_quarterly_cash_flow_basis``
    와 동일 규칙 — 이식이 아니라 같은 회계 사실의 US 판). 형제가 없으면 누적인 채로 basis 라벨을 남긴다.
  · 같은 (start,end) 기간이 여러 filing 에 재수록된다(비교표). 값은 **filed 최신** 우선으로 dedup 하고,
    회계연도/분기 라벨은 SEC 의 ``fy``/``fp`` 가 filing 마다 relabel 되므로 신뢰하지 않고 **기간
    종료일 + 회계연말(annual 종료월)** 로 자체 도출한다(relabel 오염 원천 차단).
  · ``NetIncomeLoss`` 는 US GAAP 상 이미 **지배주주 귀속**이다(비지배는 별도 계정) — DART 처럼
    역산하지 않는다.
"""
from __future__ import annotations

import logging
import math
import os
import sqlite3
import tempfile
import threading
import time
import urllib.error
from collections import Counter, OrderedDict
from collections.abc import Callable
from dataclasses import asdict, dataclass, field, replace
from datetime import date, datetime, timedelta
from pathlib import Path

import httpx

from stockbot.markets.us.sources.sec_document_cache import SecDocumentCache, is_immutable_document
from stockbot.shared.contracts.company_analysis import (
    FINANCIAL_METRIC_FIELDS,
    PERIOD_BASIS_ANNUAL,
    PERIOD_BASIS_QUARTER_3M,
    PERIOD_BASIS_YTD,
    PRIOR_YEAR_SAME_DURATION,
    DilutionProxy,
    FinancialFlowReceipt,
    FinancialPeriod,
    RepurchasePeriod,
    StatementScope,
    prior_year_match,
)
from stockbot.shared.utils.atomic_json import (
    JSON_STATE_READ_ERRORS,
    read_json_or_none,
    write_json,
)
from stockbot.shared.utils.file_lock import try_lock_exclusive, unlock

logger = logging.getLogger(__name__)

# UA 연락처(SEC 정책 필수). 리터럴을 요청 조립부에 박지 않고 여기 상수 하나로 둔다 — 호출부가
# 설정으로 덮을 수 있고, 값 자체를 로그로 찍지 않는다(env 비밀 취급 규율과 동형).
SEC_CONTACT_EMAIL = "ddolmange00@gmail.com"
_USER_AGENT = f"STOCKBOT research {SEC_CONTACT_EMAIL}"

_TICKERS_URL = "https://www.sec.gov/files/company_tickers.json"
_COMPANYFACTS_URL = "https://data.sec.gov/api/xbrl/companyfacts/CIK{cik:010d}.json"
_COMPANYCONCEPT_URL = (
    "https://data.sec.gov/api/xbrl/companyconcept/CIK{cik:010d}/{taxonomy}/{tag}.json"
)
_CIK_MAP_SCHEMA = "us_cik_map.v1"
_TIMEOUT_SEC = 60.0
# 10 req/s = 최소 콜 간격 0.1s. 분석 1건은 1~2콜이라 사실상 무영향이지만 SEC 정책을 구조로 지킨다.
_MIN_CALL_INTERVAL_SEC = 0.10
_THROTTLE_SCHEMA = "sec_request_throttle.v1"
# Windows temp는 사용자별이고 POSIX /tmp는 uid suffix로 사용자 간 권한 충돌을 피한다. repo/state
# 루트에 두지 않는 이유 = 분석 워커·벌크 자식·수동 CLI가 서로 다른 상태 루트를 받아도 **SEC라는
# 한 공급자 예산**은 공유해야 하기 때문이다. 파일은 요청 payload/자격증명을 담지 않고 epoch 1개뿐이다.
_THROTTLE_SCOPE = str(os.getuid()) if hasattr(os, "getuid") else "user"
_THROTTLE_ROOT = Path(tempfile.gettempdir()) / f"stockbot-sec-edgar-{_THROTTLE_SCOPE}"
_THROTTLE_LOCK_PATH = _THROTTLE_ROOT / "request-rate.lock"
_THROTTLE_STATE_PATH = _THROTTLE_ROOT / "request-rate.json"

# 기간 길이(일) 분류 밴드. 회계 분기는 13주(91일)이나 4-4-5 달력에서 ±수일 흔들려 여유를 둔다.
_QUARTER_MIN, _QUARTER_MAX = 80, 100        # 당분기 3개월
_HALF_MIN, _HALF_MAX = 165, 200             # 반기 누적(6개월)
_NINE_MIN, _NINE_MAX = 255, 295             # 3분기 누적(9개월)
_ANNUAL_MIN, _ANNUAL_MAX = 350, 385         # 사업연도(52~53주)

# us-gaap 계정 태그 후보(우선순위 — 회사별 태그 이질성 폴백). 값은 실측(AAPL·MSFT) 확정.
_REVENUE_TAGS = (
    "RevenueFromContractWithCustomerExcludingAssessedTax",
    "RevenueFromContractWithCustomerIncludingAssessedTax",
    "Revenues",
    "SalesRevenueNet",
)
_OPERATING_INCOME_TAGS = ("OperatingIncomeLoss",)
_NET_INCOME_TAGS = ("NetIncomeLoss",)
_GROSS_PROFIT_TAGS = ("GrossProfit",)
_OCF_TAGS = (
    "NetCashProvidedByUsedInOperatingActivities",
    "NetCashProvidedByUsedInOperatingActivitiesContinuingOperations",
)
_CAPEX_TAGS = (
    "PaymentsToAcquirePropertyPlantAndEquipment",
    "PaymentsToAcquireProductiveAssets",
)
_EPS_TAGS = (
    "EarningsPerShareDiluted",
    "EarningsPerShareBasicAndDiluted",
    "EarningsPerShareBasic",
)
_ASSETS_TAGS = ("Assets",)
_LIABILITIES_TAGS = ("Liabilities",)
_EQUITY_TAGS = ("StockholdersEquity",)
_CURRENT_ASSETS_TAGS = ("AssetsCurrent",)
_CURRENT_LIABILITIES_TAGS = ("LiabilitiesCurrent",)
_CAPITAL_STOCK_TAGS = ("CommonStockValue",)
_CASH_TAGS = (
    "CashAndCashEquivalentsAtCarryingValue",
    "CashCashEquivalentsRestrictedCashAndRestrictedCashEquivalents",
)
_SHORT_TERM_INVEST_TAGS = ("ShortTermInvestments",)
_SHORT_TERM_DEBT_TAGS = ("ShortTermBorrowings", "DebtCurrent", "LongTermDebtCurrent")
_LONG_TERM_DEBT_TAGS = ("LongTermDebtNoncurrent", "LongTermDebt")
_INTEREST_PAID_TAGS = ("InterestPaidNet", "InterestPaid")
# 주식수(BPS 분모 · SU-4). us-gaap 가중평균 희석주식수(기간값)를 우선하고, 없으면 dei 발행보통주
# (시점값)로 폴백한다. 두 축의 신원(basis)은 값과 함께 실어 화면이 무엇으로 나눴는지 알게 한다.
_DILUTED_SHARES_TAGS = (
    "WeightedAverageNumberOfDilutedSharesOutstanding",
    "WeightedAverageNumberOfShareOutstandingBasicAndDiluted",
)
_DEI_COMMON_SHARES_TAG = "EntityCommonStockSharesOutstanding"
_REPURCHASE_AMOUNT_TAG = "PaymentsForRepurchaseOfCommonStock"
_REPURCHASE_SHARES_TAG = "StockRepurchasedAndRetiredDuringPeriodShares"
_BASIC_SHARES_TAG = "WeightedAverageNumberOfSharesOutstandingBasic"
_ANTIDILUTIVE_TAG = "AntidilutiveSecuritiesExcludedFromComputationOfEarningsPerShareAmount"

_UNIT_USD = "USD"
_UNIT_EPS = "USD/shares"
_UNIT_SHARES = "shares"

# 주식수 basis 라벨(계약 _SHARES_BASES 와 동일 문자열이어야 ValuationSnapshot 이 통과한다).
_SHARES_BASIS_DILUTED = "SEC_DILUTED_WAVG"
_SHARES_BASIS_OUTSTANDING = "SEC_COMMON_OUTSTANDING"


@dataclass(frozen=True)
class SecFact:
    """XBRL 사실 1건. ``start=None`` = 시점값(재무상태표), 있으면 기간값(손익·현금흐름)."""

    start: date | None
    end: date
    val: float
    fy: int | None
    fp: str | None
    form: str | None
    filed: str | None
    frame: str | None
    accn: str | None = None
    # 같은 (start,end) 가 처음 접수된 날(그 기간 숫자가 처음 공개된 날 — as-of) 과, 고른 값이 그 첫
    # 접수 값과 다른가(= 뒤 제출·``/A`` 가 값을 고쳤다 — 정정). 비교표 재수록은 값이 같으면 정정이 아니다.
    first_filed: str | None = None
    amended: bool = False
    taxonomy: str | None = None
    concept: str | None = None
    unit: str | None = None

    @property
    def duration_days(self) -> int | None:
        if self.start is None:
            return None
        return (self.end - self.start).days


@dataclass(frozen=True)
class SecCompanyFacts:
    """한 회사의 정규화된 companyfacts — 태그→단위→(filed 최신 dedup) 사실 시계열."""

    cik: int
    entity_name: str
    us_gaap: dict[str, dict[str, tuple[SecFact, ...]]]
    dei: dict[str, dict[str, tuple[SecFact, ...]]]
    #: ``ifrs-full`` facts of an IFRS filer (20-F/40-F) — the same companyfacts payload; read only by
    #: :func:`normalize_sec_financials` with ``include_ifrs=True``.
    ifrs_full: dict[str, dict[str, tuple[SecFact, ...]]] = field(default_factory=dict)


# ── HTTP (주입 가능 · network-free 테스트) ────────────────────────────────────────

FetchFn = Callable[[str], object]


class _SecRequestThrottle:
    """프로세스 경계를 넘는 SEC 요청 시작 간격 직렬화기.

    락을 기다리는 동안에는 네트워크 호출을 시작하지 않는다. 마지막 요청 시각 파일이 존재하지만
    손상됐다면 모른다고 즉시 호출하지 않고 한 간격을 보수적으로 쉰 뒤 복구한다(fail-closed).
    """

    def __init__(
        self,
        lock_path: str | Path,
        state_path: str | Path,
        *,
        interval_sec: float = _MIN_CALL_INTERVAL_SEC,
        clock: Callable[[], float] | None = None,
        sleeper: Callable[[float], None] | None = None,
    ) -> None:
        if not math.isfinite(interval_sec) or interval_sec <= 0:
            raise ValueError("SEC throttle interval_sec must be finite and > 0")
        self._lock_path = Path(lock_path)
        self._state_path = Path(state_path)
        self._interval = float(interval_sec)
        self._clock = clock or time.time
        self._sleep = sleeper or time.sleep
        self._thread_lock = threading.Lock()

    def wait(self) -> None:
        # Threads of this process queue here first: the file lock below serialises processes, but
        # on Windows a thread waiting on it polls every 50 ms, which would leave the 10 req/s slot
        # idle between two of this process's own requests.
        with self._thread_lock:
            self._wait_across_processes()

    def _wait_across_processes(self) -> None:
        self._lock_path.parent.mkdir(parents=True, exist_ok=True)
        with self._lock_path.open("a+b") as handle:
            try_lock_exclusive(handle, nonblocking=False)
            try:
                existed = self._state_path.exists()
                unreadable = False
                try:
                    raw = read_json_or_none(self._state_path)
                except JSON_STATE_READ_ERRORS:
                    raw = None
                    unreadable = existed
                last = None
                if isinstance(raw, dict) and raw.get("schema") == _THROTTLE_SCHEMA:
                    value = raw.get("last_request_epoch")
                    if (
                        not isinstance(value, bool)
                        and isinstance(value, (int, float))
                        and math.isfinite(float(value))
                    ):
                        last = float(value)
                    else:
                        unreadable = True
                elif raw is not None:
                    unreadable = True

                now = self._clock()
                if unreadable:
                    # 마지막 호출 시각을 모르므로 즉시 호출해 burst를 만들지 않는다.
                    self._sleep(self._interval)
                elif last is not None:
                    elapsed = now - last
                    wait = self._interval if elapsed < 0 else self._interval - elapsed
                    if wait > 0:
                        self._sleep(wait)
                stamp = self._clock()
                write_json(
                    self._state_path,
                    {"schema": _THROTTLE_SCHEMA, "last_request_epoch": stamp},
                )
            finally:
                unlock(handle)


_SEC_REQUEST_THROTTLE = _SecRequestThrottle(
    _THROTTLE_LOCK_PATH,
    _THROTTLE_STATE_PATH,
)


_HTTP_LOCK = threading.Lock()
_HTTP: httpx.Client | None = None


def _sec_http() -> httpx.Client:
    """One keep-alive connection pool for every SEC request of this process (thread-safe).

    A fresh connection per request paid a TCP connect + TLS handshake to the US each time
    (measured 2026-09-28 from this desk: 77 connects = 22 s connect + 7.7 s handshake in one
    analysis).
    """
    global _HTTP
    with _HTTP_LOCK:
        if _HTTP is None:
            _HTTP = httpx.Client(
                timeout=_TIMEOUT_SEC,
                follow_redirects=True,
                headers={"User-Agent": _USER_AGENT},
                limits=httpx.Limits(max_connections=8, max_keepalive_connections=8),
            )
        return _HTTP


# EDGAR Archives files are immutable once disseminated (a correction is a new accession), so one
# URL is the same bytes for the life of the process: one analysis asks for a filing from two
# loaders (the 10-K for business and for segments), and a --watch worker may analyse an issuer
# again. Bounded by bytes; a failure is never remembered.
_ARCHIVE_PREFIX = "https://www.sec.gov/Archives/edgar/data/"
_ARCHIVE_CACHE_MAX_BYTES = 64 * 1024 * 1024
_ARCHIVE_CACHE: OrderedDict[str, bytes] = OrderedDict()
_ARCHIVE_INFLIGHT: dict[str, threading.Lock] = {}
_ARCHIVE_LOCK = threading.Lock()
_archive_cache_bytes = 0


def _download(url: str) -> bytes:
    _SEC_REQUEST_THROTTLE.wait()
    try:
        response = _sec_http().get(url)
    except httpx.TransportError as exc:
        # Callers met urllib's errors before (some record the exception type) — keep them.
        raise urllib.error.URLError(f"{type(exc).__name__}: {exc}") from exc
    if response.status_code >= 400:
        raise urllib.error.HTTPError(
            url, response.status_code, response.reason_phrase, response.headers, None,
        )
    return response.content


def _remember(url: str, body: bytes) -> None:
    global _archive_cache_bytes
    if len(body) > _ARCHIVE_CACHE_MAX_BYTES // 4:
        return
    _ARCHIVE_CACHE[url] = body
    _archive_cache_bytes += len(body)
    while _archive_cache_bytes > _ARCHIVE_CACHE_MAX_BYTES and _ARCHIVE_CACHE:
        _old_url, old_body = _ARCHIVE_CACHE.popitem(last=False)
        _archive_cache_bytes -= len(old_body)


_DOCUMENT_CACHE: SecDocumentCache | None = None
_DOCUMENT_CACHE_LOCK = threading.Lock()


def configure_document_cache(path: str | Path | None) -> SecDocumentCache | None:
    """Keep this process' immutable filing documents in the persistent cache at ``path``
    (``None`` = memory only, the default). The one place a process opts in — the on-demand US
    analysis and the disclosure semantics job point it at ``<observe>/sec_documents.sqlite3``.
    A cache that cannot be opened is logged and the process runs without it."""
    global _DOCUMENT_CACHE
    with _DOCUMENT_CACHE_LOCK:
        if _DOCUMENT_CACHE is not None and path is not None and _DOCUMENT_CACHE.path == Path(path):
            return _DOCUMENT_CACHE
        previous, _DOCUMENT_CACHE = _DOCUMENT_CACHE, None
        if previous is not None:
            previous.close()
        if path is not None:
            try:
                _DOCUMENT_CACHE = SecDocumentCache(path)
            except (OSError, sqlite3.Error) as exc:
                logger.warning("sec document cache %s unavailable (%r); memory only", path, exc)
        return _DOCUMENT_CACHE


def document_cache() -> SecDocumentCache | None:
    return _DOCUMENT_CACHE


def fetch_sec_document(url: str) -> bytes:
    """UA 필수·합산 10 req/s SEC GET. JSON·XML·모든 프로세스가 같은 슬롯을 공유한다.

    한 filing 폴더 안의 파일(불변)은 프로세스 메모 → 영구 캐시(:func:`configure_document_cache`)
    → SEC 순으로 찾는다. 받은 바이트는 두 캐시에 모두 남는다(실패는 남지 않는다)."""
    if not url.startswith(_ARCHIVE_PREFIX):
        return _download(url)
    with _ARCHIVE_LOCK:
        cached = _ARCHIVE_CACHE.get(url)
        if cached is not None:
            _ARCHIVE_CACHE.move_to_end(url)
            return cached
        gate = _ARCHIVE_INFLIGHT.setdefault(url, threading.Lock())
    with gate:  # a second thread asking for the same document waits for the first one's bytes
        with _ARCHIVE_LOCK:
            cached = _ARCHIVE_CACHE.get(url)
            if cached is not None:
                return cached
        disk = _DOCUMENT_CACHE if is_immutable_document(url) else None
        try:
            body = disk.get(url) if disk is not None else None
            if body is None:
                body = _download(url)
                if disk is not None:
                    disk.put(url, body)
        finally:
            with _ARCHIVE_LOCK:
                _ARCHIVE_INFLIGHT.pop(url, None)
        with _ARCHIVE_LOCK:
            _remember(url, body)
        return body


def _throttled_fetch(url: str) -> object:
    """SEC JSON GET over the process-wide throttled byte transport."""
    import json

    return json.loads(fetch_sec_document(url).decode("utf-8", "replace"))


# ── 파서 (순수) ──────────────────────────────────────────────────────────────────

def _to_date(value: object) -> date | None:
    if not isinstance(value, str):
        return None
    try:
        return date.fromisoformat(value)
    except ValueError:
        return None


def _parse_unit_rows(rows: object, filed_before: date | None = None, *, taxonomy: str | None = None,
                     concept: str | None = None, unit: str | None = None) -> tuple[SecFact, ...]:
    """한 (태그,단위)의 행들을 (start,end) 기준 dedup(**filed 최신 우선**)해 종료일 오름차순 반환.

    ``filed_before`` 를 주면 그날 **전에** 접수된 행만 쓴다(접수일 없는 행은 알 수 없으니 뺀다). 거르기는
    dedup **전**이다 — 뒤에 나온 정정(``/A``)이 기준일 뒤라면 그 기간은 정정 전 값으로 남아야 하고,
    dedup 뒤에 거르면 정정을 버리면서 원래 값까지 사라진다.
    """
    if not isinstance(rows, list):
        return ()
    cutoff = filed_before.isoformat() if filed_before is not None else None
    best: dict[tuple[date | None, date], SecFact] = {}
    first: dict[tuple[date | None, date], tuple[str, float]] = {}
    for row in rows:
        if not isinstance(row, dict):
            continue
        end = _to_date(row.get("end"))
        raw_val = row.get("val")
        if end is None or raw_val is None:
            continue
        try:
            val = float(raw_val)
        except (TypeError, ValueError):
            continue
        if not math.isfinite(val):
            continue
        start = _to_date(row.get("start"))
        filed = row.get("filed") if isinstance(row.get("filed"), str) else ""
        if cutoff is not None and (not filed or filed >= cutoff):
            continue  # 기준일에 아직 몰랐던 사실(또는 언제 알았는지 모르는 사실)
        fact = SecFact(
            start=start,
            end=end,
            val=val,
            fy=row.get("fy") if isinstance(row.get("fy"), int) else None,
            fp=row.get("fp") if isinstance(row.get("fp"), str) else None,
            form=row.get("form") if isinstance(row.get("form"), str) else None,
            filed=filed,
            frame=row.get("frame") if isinstance(row.get("frame"), str) else None,
            accn=row.get("accn") if isinstance(row.get("accn"), str) else None,
            taxonomy=taxonomy, concept=concept, unit=unit,
        )
        key = (start, end)
        prev = best.get(key)
        if prev is None or (fact.filed or "") >= (prev.filed or ""):
            best[key] = fact
        earliest = first.get(key)
        if filed and (earliest is None or filed < earliest[0]):
            first[key] = (filed, val)
    out: list[SecFact] = []
    for key, fact in best.items():
        earliest = first.get(key)
        out.append(
            replace(
                fact,
                first_filed=earliest[0] if earliest is not None else None,
                amended=earliest is not None and earliest[1] != fact.val,
            )
        )
    return tuple(sorted(out, key=lambda f: (f.end, f.start or f.end)))


def _parse_taxonomy(
    node: object, filed_before: date | None = None, *, taxonomy: str | None = None
) -> dict[str, dict[str, tuple[SecFact, ...]]]:
    out: dict[str, dict[str, tuple[SecFact, ...]]] = {}
    if not isinstance(node, dict):
        return out
    for tag, body in node.items():
        if not isinstance(body, dict):
            continue
        units = body.get("units")
        if not isinstance(units, dict):
            continue
        parsed: dict[str, tuple[SecFact, ...]] = {}
        for unit, rows in units.items():
            facts = _parse_unit_rows(rows, filed_before, taxonomy=taxonomy, concept=str(tag), unit=str(unit))
            if facts:
                parsed[str(unit)] = facts
        if parsed:
            out[str(tag)] = parsed
    return out


def _cik_of(value: object) -> int | None:
    """``cik`` = 정수, 또는 숫자만인 문자열. SEC 는 2026-09 현재 신규 등록사 일부에 0 채운 10자리
    문자열(``"0001699031"`` — GRAIL·Gemini·Beta Bionics 실측)을 준다. 정수만 받던 파서가 이 회사들을
    형태 미준수로 버려 재무가 Finnhub 폴백으로 떨어졌다(매출·이익 절대액 공백)."""
    if isinstance(value, bool):
        return None
    if isinstance(value, int):
        return value if value > 0 else None
    if isinstance(value, str) and value.strip().isdigit():
        number = int(value.strip())
        return number if number > 0 else None
    return None


def parse_company_facts(
    payload: object, *, filed_before: date | None = None
) -> SecCompanyFacts | None:
    """``companyfacts`` 응답 → :class:`SecCompanyFacts`. 형태 미준수 → None(fail-soft).

    ``filed_before`` = 이 날짜 **전에** 접수된 사실만(기준 시점에 공개돼 있던 것 — 미래 정보 차단).
    """
    if not isinstance(payload, dict):
        return None
    cik = _cik_of(payload.get("cik"))
    facts = payload.get("facts")
    if cik is None or not isinstance(facts, dict):
        return None
    entity = payload.get("entityName")
    return SecCompanyFacts(
        cik=cik,
        entity_name=str(entity).strip() if isinstance(entity, str) else "",
        us_gaap=_parse_taxonomy(facts.get("us-gaap"), filed_before, taxonomy="us-gaap"),
        dei=_parse_taxonomy(facts.get("dei"), filed_before, taxonomy="dei"),
        ifrs_full=_parse_taxonomy(facts.get("ifrs-full"), filed_before, taxonomy="ifrs-full"),
    )


# ── 정규화 (순수 · DART 깊이 동형) ────────────────────────────────────────────────

def _merged_facts(
    taxonomy: dict[str, dict[str, tuple[SecFact, ...]]],
    candidates: tuple[str, ...],
    unit: str,
) -> tuple[SecFact, ...]:
    """후보 태그들을 (start,end) 키로 병합 — **우선순위 높은 태그가 그 기간을 이긴다**.

    회사별 태그 이질성(구 ``Revenues`` vs 신 ``RevenueFromContract...``) 을 기간 단위로 흡수한다.
    """
    merged: dict[tuple[date | None, date], SecFact] = {}
    for tag in reversed(candidates):  # 낮은 우선순위 먼저 넣고 높은 우선순위로 덮어쓴다
        for fact in taxonomy.get(tag, {}).get(unit, ()):
            merged[(fact.start, fact.end)] = fact
    return tuple(sorted(merged.values(), key=lambda f: f.end))


def _fye_month(*flow_lists: tuple[SecFact, ...]) -> int | None:
    """연간(12개월) 기간 종료월의 최빈값 = 회계연말 월. 회계연도/분기 라벨의 앵커."""
    months = [
        f.end.month
        for facts in flow_lists
        for f in facts
        if (d := f.duration_days) is not None and _ANNUAL_MIN <= d <= _ANNUAL_MAX
    ]
    if not months:
        return None
    return Counter(months).most_common(1)[0][0]


def _fiscal_year(end: date, fye_month: int) -> int:
    """기간 종료일이 속한 회계연도(회계연말 월 기준). 9월 결산: 12월 종료→익년, 6월 종료→당년."""
    return end.year if end.month <= fye_month else end.year + 1


def _fiscal_quarter(end: date, fye_month: int) -> int:
    """종료월을 가장 가까운 분기 경계로 사상(1..4). 4-4-5 ±1개월 흔들림을 반올림으로 흡수."""
    diff = (fye_month - end.month) % 12  # 0=회계연말(Q4)·3=Q3·6=Q2·9=Q1
    nearest = min((0, 3, 6, 9, 12), key=lambda boundary: abs(boundary - diff))
    return 4 - (nearest % 12) // 3


@dataclass(frozen=True)
class _FlowResolved:
    """한 flow 계정의 분기 3개월 값(+basis) 과 연간 값."""

    quarter: dict[tuple[int, int], float]
    quarter_basis: dict[tuple[int, int], str]
    annual: dict[int, float]
    # 값을 만든 사실들(차분이면 두 누적) — 기간의 공개일·정정 계보(:func:`_period_provenance`).
    quarter_facts: dict[tuple[int, int], tuple[SecFact, ...]] = field(default_factory=dict)
    annual_facts: dict[int, tuple[SecFact, ...]] = field(default_factory=dict)
    quarter_rejections: dict[tuple[int, int], tuple[str, SecFact]] = field(default_factory=dict)
    #: Duration facts that became no value, per reason (:data:`FLOW_SKIP_REASONS`) — never coerced.
    skipped: dict[str, int] = field(default_factory=dict)


#: Why a duration fact of a flow account is not used:
#: ``YTD_END_CONTRADICTS_FISCAL_CALENDAR`` — a 6-month fact whose end is not a fiscal Q2 end (or a
#: 9-month fact not at a Q3 end) under the company's fiscal year-end month. A company that moved its
#: year end (Aurora Cannabis, June → March in 2023) has history anchored on the old month, so its new
#: half-year (Apr-Sep) ends on an old-calendar Q1 end; read as Q1 it was a 182-day "3-month" value.
#: ``DURATION_OUTSIDE_FLOW_BANDS`` — no quarter, half-year, nine-month or annual length.
FLOW_SKIP_REASONS = ("YTD_END_CONTRADICTS_FISCAL_CALENDAR", "DURATION_OUTSIDE_FLOW_BANDS")


def _resolve_flow(facts: tuple[SecFact, ...], fye_month: int, *, additive: bool = True) -> _FlowResolved:
    """flow 계정(손익·현금흐름)을 분기 **3개월** 값으로 정규화한다.

    손익은 3개월을 직접 발행하므로 그 값을 쓰고, 현금흐름처럼 **누적(YTD)만** 있으면 형제 분기와
    차분한다: ``Q3 3개월 = 9M누적 - 6M누적``. 형제가 없으면 누적을 그대로 두고 basis 를 YTD 로 남긴다.
    """
    three_month: dict[tuple[int, int], SecFact] = {}
    ytd: dict[tuple[int, int], SecFact] = {}
    annual: dict[int, SecFact] = {}
    skipped: Counter[str] = Counter()
    for fact in facts:
        d = fact.duration_days
        if d is None:
            continue
        fy = _fiscal_year(fact.end, fye_month)
        if _ANNUAL_MIN <= d <= _ANNUAL_MAX:
            # 같은 회계연도에 여러 12개월 기간(회계연도 vs TTM)이 있으면 종료월이 회계연말인 것을 택한다.
            kept = annual.get(fy)
            if (
                kept is None
                or (fact.end.month == fye_month and kept.end.month != fye_month)
                or (
                    (fact.end.month == fye_month) == (kept.end.month == fye_month)
                    and fact.end > kept.end
                )
            ):
                annual[fy] = fact
        elif _QUARTER_MIN <= d <= _QUARTER_MAX:
            three_month[(fy, _fiscal_quarter(fact.end, fye_month))] = fact
        elif _HALF_MIN <= d <= _HALF_MAX or _NINE_MIN <= d <= _NINE_MAX:
            # A cumulative fact is a fiscal-year-to-date only where its length and its end agree:
            # 6 months ends a Q2, 9 months a Q3. Anything else is another calendar's period.
            quarter_end = _fiscal_quarter(fact.end, fye_month)
            if quarter_end != (2 if d <= _HALF_MAX else 3):
                skipped["YTD_END_CONTRADICTS_FISCAL_CALENDAR"] += 1
                continue
            ytd[(fy, quarter_end)] = fact
        else:
            skipped["DURATION_OUTSIDE_FLOW_BANDS"] += 1
    # 1분기 누적 = 1분기 3개월(항등) — 차분 체인의 기점이 되도록 채워 둔다.
    for (fy, q), fact in three_month.items():
        if q == 1:
            ytd.setdefault((fy, 1), fact)
    quarter: dict[tuple[int, int], float] = {}
    basis: dict[tuple[int, int], str] = {}
    sources: dict[tuple[int, int], tuple[SecFact, ...]] = {}
    rejections: dict[tuple[int, int], tuple[str, SecFact]] = {}
    for key in set(three_month) | set(ytd):
        fy, q = key
        if key in three_month:
            quarter[key] = three_month[key].val
            basis[key] = PERIOD_BASIS_QUARTER_3M
            sources[key] = (three_month[key],)
        elif q == 1 and key in ytd:
            quarter[key] = ytd[key].val
            basis[key] = PERIOD_BASIS_QUARTER_3M
            sources[key] = (ytd[key],)
        elif (additive and q > 1 and key in ytd and (fy, q - 1) in ytd
              and ytd[key].start == ytd[(fy, q - 1)].start
              and ytd[(fy, q - 1)].end < ytd[key].end
              and _QUARTER_MIN <= (ytd[key].end - ytd[(fy, q - 1)].end).days <= _QUARTER_MAX
              and math.isfinite(ytd[key].val - ytd[(fy, q - 1)].val)):
            quarter[key] = ytd[key].val - ytd[(fy, q - 1)].val
            basis[key] = PERIOD_BASIS_QUARTER_3M
            sources[key] = (ytd[key], ytd[(fy, q - 1)])
        elif key in ytd:
            quarter[key] = ytd[key].val
            basis[key] = PERIOD_BASIS_YTD
            sources[key] = (ytd[key],)
            if additive and (prior := ytd.get((fy, q - 1))) is not None:
                reason = ("YTD_START_MISMATCH" if prior.start != ytd[key].start else
                          "YTD_DURATION_MISMATCH" if not _QUARTER_MIN <= (ytd[key].end - prior.end).days <= _QUARTER_MAX
                          else "NONFINITE_ARITHMETIC")
                rejections[key] = (reason, prior)
    return _FlowResolved(
        quarter=quarter,
        quarter_basis=basis,
        annual={fy: fact.val for fy, fact in annual.items()},
        quarter_facts=sources,
        annual_facts={fy: (fact,) for fy, fact in annual.items()},
        quarter_rejections=rejections,
        skipped=dict(skipped),
    )


def _resolve_instant(
    facts: tuple[SecFact, ...], fye_month: int
) -> dict[tuple[int, int], float]:
    """재무상태표(시점값)를 (회계연도, 분기) 키로 사상. 분기 4 = 회계연말 잔액."""
    out: dict[tuple[int, int], float] = {}
    for fact in facts:
        if fact.start is not None and (fact.duration_days or 0) > 5:
            continue  # 기간값은 재무상태표가 아니다
        fy = _fiscal_year(fact.end, fye_month)
        out[(fy, _fiscal_quarter(fact.end, fye_month))] = fact.val
    return out


def _ratio(numerator: float | None, denominator: float | None) -> float | None:
    if (numerator is None or denominator is None or denominator == 0
            or not math.isfinite(numerator) or not math.isfinite(denominator)):
        return None
    value = numerator / denominator * 100.0
    return value if math.isfinite(value) else None


def _yoy(current: float | None, prior: float | None) -> float | None:
    if current is None or prior is None or prior <= 0:
        return None
    return (current - prior) / prior * 100.0


@dataclass(frozen=True)
class _MetricSet:
    """정규화된 계정 전 축(분기 3개월/연간). 각 dict 키 = (fy,q) 분기 · fy 연간."""

    revenue: _FlowResolved
    operating_profit: _FlowResolved
    net_income: _FlowResolved
    gross_profit: _FlowResolved
    ocf: _FlowResolved
    capex: _FlowResolved
    eps: _FlowResolved
    interest_paid: _FlowResolved
    assets: dict[tuple[int, int], float]
    liabilities: dict[tuple[int, int], float]
    equity: dict[tuple[int, int], float]
    current_assets: dict[tuple[int, int], float]
    current_liabilities: dict[tuple[int, int], float]
    capital_stock: dict[tuple[int, int], float]
    cash: dict[tuple[int, int], float]
    short_term_invest: dict[tuple[int, int], float]
    short_term_debt: dict[tuple[int, int], float]
    long_term_debt: dict[tuple[int, int], float]


@dataclass(frozen=True)
class _TagMap:
    """One taxonomy's concept candidates per normalized metric (priority order)."""

    taxonomy: str
    revenue: tuple[str, ...]
    operating_income: tuple[str, ...]
    net_income: tuple[str, ...]
    gross_profit: tuple[str, ...]
    ocf: tuple[str, ...]
    capex: tuple[str, ...]
    eps: tuple[str, ...]
    interest_paid: tuple[str, ...]
    assets: tuple[str, ...]
    liabilities: tuple[str, ...]
    equity: tuple[str, ...]
    current_assets: tuple[str, ...]
    current_liabilities: tuple[str, ...]
    capital_stock: tuple[str, ...]
    cash: tuple[str, ...]
    short_term_invest: tuple[str, ...]
    short_term_debt: tuple[str, ...]
    long_term_debt: tuple[str, ...]

    def facts_of(self, facts: SecCompanyFacts) -> dict[str, dict[str, tuple[SecFact, ...]]]:
        return facts.us_gaap if self.taxonomy == "us-gaap" else facts.ifrs_full


_US_GAAP_TAGS = _TagMap(
    "us-gaap", _REVENUE_TAGS, _OPERATING_INCOME_TAGS, _NET_INCOME_TAGS, _GROSS_PROFIT_TAGS, _OCF_TAGS,
    _CAPEX_TAGS, _EPS_TAGS, _INTEREST_PAID_TAGS, _ASSETS_TAGS, _LIABILITIES_TAGS, _EQUITY_TAGS,
    _CURRENT_ASSETS_TAGS, _CURRENT_LIABILITIES_TAGS, _CAPITAL_STOCK_TAGS, _CASH_TAGS,
    _SHORT_TERM_INVEST_TAGS, _SHORT_TERM_DEBT_TAGS, _LONG_TERM_DEBT_TAGS,
)
#: IFRS Accounting Taxonomy concepts of an IFRS filer (20-F/40-F) — the same concepts DART files
#: (``ifrs-full_Revenue`` …, `dart_company_fundamentals`). Net income and equity = the parent's share
#: first (as us-gaap ``NetIncomeLoss``/``StockholdersEquity``). Interest paid = operating, else
#: financing classification (IAS 7.33). **EPS is not mapped**: an IFRS filer's EPS is per ordinary
#: share and most of these list depositary shares of another ratio (BP 6, SHEL 2, AZN 0.5) that
#: companyfacts does not carry, so a price ÷ EPS would be off by that ratio.
_IFRS_TAGS = _TagMap(
    "ifrs-full",
    revenue=("Revenue", "RevenueFromContractsWithCustomers"),
    operating_income=("ProfitLossFromOperatingActivities",),
    net_income=("ProfitLossAttributableToOwnersOfParent", "ProfitLoss"),
    gross_profit=("GrossProfit",),
    ocf=("CashFlowsFromUsedInOperatingActivities",),
    capex=("PurchaseOfPropertyPlantAndEquipmentClassifiedAsInvestingActivities",
           "PurchaseOfPropertyPlantAndEquipment"),
    eps=(),
    interest_paid=("InterestPaidClassifiedAsOperatingActivities", "InterestPaidClassifiedAsFinancingActivities"),
    assets=("Assets",),
    liabilities=("Liabilities",),
    equity=("EquityAttributableToOwnersOfParent", "Equity"),
    current_assets=("CurrentAssets",),
    current_liabilities=("CurrentLiabilities",),
    capital_stock=("IssuedCapital",),
    cash=("CashAndCashEquivalents",),
    short_term_invest=("ShorttermDepositsNotClassifiedAsCashEquivalents",),
    short_term_debt=("ShorttermBorrowings", "CurrentBorrowingsAndCurrentPortionOfNoncurrentBorrowings"),
    long_term_debt=("NoncurrentPortionOfNoncurrentBorrowings", "LongtermBorrowings"),
)


def _ifrs_currency(facts: SecCompanyFacts) -> str | None:
    """The IFRS filer's reporting currency: the ISO unit most of its annual revenue / profit /
    operating cash flow facts carry (a convenience translation in another unit is the minority)."""
    counts: Counter[str] = Counter()
    for tag in (*_IFRS_TAGS.revenue, *_IFRS_TAGS.net_income, *_IFRS_TAGS.ocf):
        for unit, rows in facts.ifrs_full.get(tag, {}).items():
            if len(unit) == 3 and unit.isalpha() and unit.isupper():
                counts[unit] += sum(
                    1 for row in rows
                    if (d := row.duration_days) is not None and _ANNUAL_MIN <= d <= _ANNUAL_MAX
                )
    if not counts or counts.most_common(1)[0][1] == 0:
        return None
    best = counts.most_common()
    if len(best) > 1 and best[0][1] == best[1][1]:
        return None  # two currencies equally reported: not guessing which one is the books'
    return best[0][0]


def _build_metric_set(
    facts: SecCompanyFacts, fye_month: int, tags: _TagMap = _US_GAAP_TAGS, currency: str = _UNIT_USD,
) -> _MetricSet:
    ug = tags.facts_of(facts)
    money = lambda names: _merged_facts(ug, names, currency)  # noqa: E731
    inst = lambda names: _resolve_instant(money(names), fye_month)  # noqa: E731
    flow = lambda names: _resolve_flow(money(names), fye_month)  # noqa: E731
    return _MetricSet(
        revenue=flow(tags.revenue),
        operating_profit=flow(tags.operating_income),
        net_income=flow(tags.net_income),
        gross_profit=flow(tags.gross_profit),
        ocf=flow(tags.ocf),
        capex=flow(tags.capex),
        # Weighted share denominators change between cumulative periods; EPS is not additive.
        eps=_resolve_flow(_merged_facts(ug, tags.eps, f"{currency}/shares"), fye_month, additive=False),
        interest_paid=flow(tags.interest_paid),
        assets=inst(tags.assets),
        liabilities=inst(tags.liabilities),
        equity=inst(tags.equity),
        current_assets=inst(tags.current_assets),
        current_liabilities=inst(tags.current_liabilities),
        capital_stock=inst(tags.capital_stock),
        cash=inst(tags.cash),
        short_term_invest=inst(tags.short_term_invest),
        short_term_debt=inst(tags.short_term_debt),
        long_term_debt=inst(tags.long_term_debt),
    )


def _net_debt(
    short_debt: float | None,
    long_debt: float | None,
    cash: float | None,
    invest: float | None,
) -> float | None:
    """순차입금 = 차입성 부채 합 - 현금성 자산 합. 어느 한 쪽이 통째로 없으면 None(0 단정 금지 · §D)."""
    debts = [v for v in (short_debt, long_debt) if v is not None]
    cashes = [v for v in (cash, invest) if v is not None]
    if not debts or not cashes:
        return None
    return sum(debts) - sum(cashes)


def _financial_period(
    *,
    cik: int,
    fy: int,
    quarter: int | None,
    metrics: _MetricSet,
    currency: str = _UNIT_USD,
) -> FinancialPeriod | None:
    """(fy, quarter[None=연간]) 한 기간을 :class:`FinancialPeriod` 로 조립. 핵심 결측이면 None.
    ``currency`` = 금액 사실의 단위(us-gaap = USD · IFRS 제출자 = 그 보고 통화)."""
    period_type = "ANNUAL" if quarter is None else "QUARTERLY"

    def instant(book: dict[tuple[int, int], float]) -> float | None:
        # 분기 = 그 분기말 잔액 · 연간 = 회계연말(분기 4) 잔액.
        return book.get((fy, quarter if quarter is not None else 4))

    def preceding_instant(book: dict[tuple[int, int], float]) -> float | None:
        # 전기말 잔액(평균자산 분모) = 직전 회계연말(분기 4). DART 규약과 동형.
        return book.get((fy - 1, 4))

    flows = {"revenue": metrics.revenue, "operating_profit": metrics.operating_profit,
             "net_income": metrics.net_income, "gross_profit": metrics.gross_profit,
             "operating_cash_flow": metrics.ocf, "capital_expenditure": metrics.capex,
             "eps": metrics.eps, "interest_paid": metrics.interest_paid}

    def selected_flow(name: str, resolved: _FlowResolved, year: int) -> dict:
        key = (year, quarter)
        sources = (resolved.annual_facts.get(year, ()) if quarter is None
                   else resolved.quarter_facts.get(key, ()))
        declared = (PERIOD_BASIS_ANNUAL if sources else None) if quarter is None else resolved.quarter_basis.get(key)
        value = resolved.annual.get(year) if quarter is None else resolved.quarter.get(key)
        method = ("INPUT_MISSING" if not sources else "DIRECT_ANNUAL" if quarter is None
                  else "YTD_DIFFERENCE" if len(sources) == 2 else "DIRECT_QUARTER"
                  if declared == PERIOD_BASIS_QUARTER_3M else "YTD_UNRESOLVED")
        reason = "INPUT_MISSING" if not sources else "COMPATIBLE_PREDECESSOR_YTD_MISSING" if method == "YTD_UNRESOLVED" else None
        rejected = resolved.quarter_rejections.get(key) if method == "YTD_UNRESOLVED" else None
        if rejected is not None:
            reason = rejected[0]
        if name == "eps" and declared == PERIOD_BASIS_YTD:
            value, method, reason = None, "NON_ADDITIVE_EPS", "EPS_DENOMINATOR_NOT_ADDITIVE"
        inputs = [{key: value.isoformat() if isinstance(value, date) else value
                   for key, value in asdict(source).items()} for source in sources]
        return {"value": value, "basis": declared,
                "start": ((sources[1].end + timedelta(days=1)).isoformat() if len(sources) == 2
                          else sources[0].start.isoformat() if sources else None),
                "end": sources[0].end.isoformat() if sources else None,
                "method": method, "reason": reason, "inputs": inputs,
                "excluded_predecessor": ({key: value.isoformat() if isinstance(value, date) else value
                                          for key, value in asdict(rejected[1]).items()} if rejected else None)}

    # Capture each source independently before FCF, margins or comparative ratios change it.
    source_fields = {name: selected_flow(name, flow, fy) for name, flow in flows.items()}
    prior_fields = {name: selected_flow(name, flows[name], fy - 1)
                    for name in ("revenue", "operating_profit", "net_income")}
    revenue, operating_profit, net_income, gross_profit, ocf, _capex, eps, interest_paid = (
        source_fields[name]["value"] for name in FinancialFlowReceipt.FIELDS)

    def common_basis(names: tuple[str, ...]) -> str:
        bases = {source_fields[name]["basis"] for name in names if source_fields[name]["value"] is not None}
        return next(iter(bases)) if len(bases) == 1 else ""

    def comparable(left: dict, right: dict) -> bool:
        return (left["value"] is not None and right["value"] is not None and left["basis"] is not None
                and all(left[key] == right[key] for key in ("basis", "start", "end")))

    def finite(value: float | None) -> float | None:
        return value if value is not None and math.isfinite(value) else None

    derived = {}

    def derived_pair(name: str, numerator: str, denominator: str, *, ratio: bool) -> float | None:
        top, bottom = source_fields[numerator], source_fields[denominator]
        reason = ("INPUT_MISSING" if top["value"] is None or bottom["value"] is None
                  else "FLOW_DURATION_MISMATCH" if not comparable(top, bottom)
                  else "ZERO_DENOMINATOR" if ratio and bottom["value"] == 0 else None)
        value = None if reason else finite(top["value"] / abs(bottom["value"]) if ratio else top["value"] - abs(bottom["value"]))
        if reason is None and value is None:
            reason = "NONFINITE_ARITHMETIC"
        derived[name] = {"value": value, "reason": reason,
                         "method": "OPERATING_PROFIT_OVER_CASH_INTEREST_PAID_PROXY" if ratio else "OCF_MINUS_ABSOLUTE_CAPEX",
                         "input_fields": [numerator, denominator]}
        return value

    def compatible_yoy(name: str) -> float | None:
        current, prior = source_fields[name], prior_fields[name]
        # The prior year's filed period must be that slot: exact boundaries, or a 52/53-week
        # fiscal calendar's (G9 — NVDA, AAPL fiscal years end on a weekday, not a date).
        matched = prior_year_match(current, prior, FinancialFlowReceipt.RULE)
        reason = ("INPUT_MISSING" if current["value"] is None or prior["value"] is None
                  else "FLOW_BASIS_MISMATCH" if current["basis"] != prior["basis"]
                  else "NON_POSITIVE_DENOMINATOR" if prior["value"] <= 0
                  else "PRIOR_YEAR_DURATION_MISMATCH" if matched is None else None)
        value = None if reason else finite(_yoy(current["value"], prior["value"]))
        if reason is None and value is None:
            reason = "NONFINITE_ARITHMETIC"
        derived[name + "_yoy_pct"] = {"value": value, "reason": reason,
                                      "method": matched or PRIOR_YEAR_SAME_DURATION,
                                      "input_fields": [name, "prior_year_fields/" + name]}
        return value

    assets = instant(metrics.assets)
    liabilities = instant(metrics.liabilities)
    equity = instant(metrics.equity)
    current_assets = instant(metrics.current_assets)
    current_liabilities = instant(metrics.current_liabilities)
    capital_stock = instant(metrics.capital_stock)
    cash = instant(metrics.cash)
    short_term_invest = instant(metrics.short_term_invest)
    short_term_debt = instant(metrics.short_term_debt)
    long_term_debt = instant(metrics.long_term_debt)

    # A shared label is honest only when all present source members agree. Per-field
    # duration receipts remain authoritative when the aggregate label is unverified.
    income_basis = common_basis(("revenue", "operating_profit", "net_income", "gross_profit", "eps"))
    cash_flow_basis = common_basis(("operating_cash_flow", "capital_expenditure", "interest_paid"))
    free_cash_flow = derived_pair("free_cash_flow", "operating_cash_flow", "capital_expenditure", ratio=False)
    average_assets = (
        assets / 2.0 + preceding_instant(metrics.assets) / 2.0
        if assets is not None and preceding_instant(metrics.assets) is not None
        else None
    )
    net_debt = _net_debt(short_term_debt, long_term_debt, cash, short_term_invest)
    # 이자보상배율은 두 축 basis 가 같을 때만(3개월 영업이익 ÷ 9개월 이자 금지 · §D).
    interest_coverage = derived_pair("interest_coverage", "operating_profit", "interest_paid", ratio=True)
    gross_margin = finite(_ratio(gross_profit, revenue)) if comparable(source_fields["gross_profit"], source_fields["revenue"]) else None
    derived["gross_margin_pct"] = {"value": gross_margin,
        "reason": None if gross_margin is not None else "INPUT_MISSING" if gross_profit is None or revenue is None
                  else "FLOW_DURATION_MISMATCH" if not comparable(source_fields["gross_profit"], source_fields["revenue"])
                  else "ZERO_DENOMINATOR" if revenue == 0 else "NONFINITE_ARITHMETIC",
        "method": "SAME_FLOW_DURATION_GROSS_MARGIN", "input_fields": ["gross_profit", "revenue"]}

    values: dict[str, float | None] = {
        "revenue": revenue,
        "operating_profit": operating_profit,
        "net_income": net_income,
        "total_assets": assets,
        "total_liabilities": liabilities,
        "total_equity": equity,
        "capital_stock": capital_stock,
        "operating_cash_flow": ocf,
        "free_cash_flow": free_cash_flow,
        "eps": eps,
        "roa_pct": _ratio(net_income, average_assets),
        "debt_ratio_pct": _ratio(liabilities, equity),
        "current_ratio_pct": _ratio(current_assets, current_liabilities),
        "gross_margin_pct": gross_margin,
        "revenue_yoy_pct": compatible_yoy("revenue"),
        "operating_profit_yoy_pct": compatible_yoy("operating_profit"),
        "net_income_yoy_pct": compatible_yoy("net_income"),
    }
    if all(values[name] is None for name in FINANCIAL_METRIC_FIELDS):
        return None
    coverage = sum(
        values[name] is not None for name in FINANCIAL_METRIC_FIELDS
    ) / len(FINANCIAL_METRIC_FIELDS)
    span = "FY" if quarter is None else f"{quarter}Q"
    fp_label = "FY" if quarter is None else f"Q{quarter}"
    flow_receipt = FinancialFlowReceipt.from_dict({"schema": "financial_flow_receipt.v1",
        "rule_version": FinancialFlowReceipt.RULE, "publication_clock": "SEC_FILED_DATE_NOT_SYSTEM_AVAILABILITY",
        "cik": cik, "fiscal_year": fy, "fiscal_quarter": quarter, "currency": currency, "unit": 1,
        "fields": source_fields, "prior_year_fields": prior_fields, "derived_fields": derived})
    return FinancialPeriod(
        period=f"{fy} {span}",
        period_type=period_type,
        fiscal_year=fy,
        fiscal_quarter=quarter,
        # US 10-K/10-Q(및 20-F/40-F) 는 연결 재무제표다.
        statement_scope=StatementScope.CONSOLIDATED,
        currency=currency,
        unit=1,
        source_revision=f"sec:{cik}:{fy}:{fp_label}"
        + _period_provenance(
            (
                metrics.revenue,
                metrics.operating_profit,
                metrics.net_income,
                metrics.ocf,
            ),
            fy,
            quarter,
        ) + ":flow_v2=" + flow_receipt.sha256,
        coverage=coverage,
        proxy_fields=(),
        income_basis=income_basis,
        cash_flow_basis=cash_flow_basis,
        flow_receipt=flow_receipt,
        cash_and_equivalents=cash,
        short_term_financial_assets=short_term_invest,
        short_term_borrowings=short_term_debt,
        long_term_borrowings=long_term_debt,
        interest_paid=interest_paid,
        interest_coverage=interest_coverage,
        net_debt=net_debt,
        **values,
    )


def _period_provenance(
    flows: tuple[_FlowResolved, ...], fy: int, quarter: int | None
) -> str:
    """기간 계보 꼬리 — ``:filed=<날>`` (그 기간의 매출·영업이익·순이익·영업현금흐름이 **모두** 처음
    공개된 날 = 구성 사실의 첫 접수일 중 가장 늦은 날) + 정정이 있으면 ``:amended=<날>`` (값을 고친 가장
    늦은 접수일). 정정이 들어오면 기간의 ``source_revision`` 이 바뀌어 분석 revision 도 바뀐다 — 같은
    기간의 다른 값을 같은 이름으로 싣지 않는다. 구성 사실이 없으면 빈 꼬리(구 표기 그대로)."""
    facts: list[SecFact] = []
    for flow in flows:
        if quarter is None:
            facts.extend(flow.annual_facts.get(fy, ()))
        else:
            facts.extend(flow.quarter_facts.get((fy, quarter), ()))
    first = [fact.first_filed for fact in facts if fact.first_filed]
    if not first:
        return ""
    tail = f":filed={max(first)}"
    amended = [fact.filed for fact in facts if fact.amended and fact.filed]
    if amended:
        tail += f":amended={max(amended)}"
    return tail


def _prior_flow(
    resolved: _FlowResolved, fy: int, quarter: int | None
) -> float | None:
    """전년 동기(분기) 또는 전년(연간) 값 — YoY 비교 대상."""
    if quarter is None:
        return resolved.annual.get(fy - 1)
    return resolved.quarter.get((fy - 1, quarter))


@dataclass(frozen=True)
class SecBookValueInputs:
    """BPS 분자·분모 = 최신 재무상태표 자기자본 + 최신 주식수(SU-4).

    ``equity`` = ``StockholdersEquity`` 의 **가장 최근 기간 잔액**(연간에 갇히지 않고 최신 분기 BS 를
    쓴다). ``shares``/``shares_basis`` = dei 유통 보통주(``EntityCommonStockSharesOutstanding``,
    자기주식 제외 — ``SEC_COMMON_OUTSTANDING``) 우선, 없으면 us-gaap 가중평균 희석주식수
    (``SEC_DILUTED_WAVG``). BPS·시가총액·공매도 비율의 분모는 그 시점의 유통주식수다(리드 6e 2026-10-14
    G4: 희석 가중평균은 기간 평균에 희석 증권까지 더한 수라 잔액을 나누는 분모가 아니다). 두 as-of 를
    함께 실어 시점 정직성을 보존한다.
    """

    equity: float
    equity_end: date
    shares: float
    shares_basis: str
    shares_end: date


def _latest_instant(facts: tuple[SecFact, ...]) -> SecFact | None:
    """시점값(재무상태표) 중 종료일이 가장 최근인 사실. 기간값은 배제."""
    instants = [f for f in facts if f.start is None or (f.duration_days or 0) <= 5]
    if not instants:
        return None
    return max(instants, key=lambda f: f.end)


def _latest_shares(facts: SecCompanyFacts) -> tuple[float, str, date] | None:
    """최신 주식수 = dei 유통 보통주(시점 최신, 자기주식 제외) 우선 · us-gaap 희석 가중평균(기간 최신) 폴백."""
    dei_rows = facts.dei.get(_DEI_COMMON_SHARES_TAG, {}).get(_UNIT_SHARES, ())
    if dei_rows:
        best = max(dei_rows, key=lambda f: f.end)
        if math.isfinite(best.val) and best.val > 0:
            return best.val, _SHARES_BASIS_OUTSTANDING, best.end
    for tag in _DILUTED_SHARES_TAGS:
        rows = facts.us_gaap.get(tag, {}).get(_UNIT_SHARES, ())
        if rows:
            best = max(rows, key=lambda f: (f.end, f.duration_days or 0))
            if math.isfinite(best.val) and best.val > 0:
                return best.val, _SHARES_BASIS_DILUTED, best.end
    return None


def latest_book_value_inputs(facts: SecCompanyFacts) -> SecBookValueInputs | None:
    """BPS 산출 입력(최신 자기자본 + 최신 주식수). 어느 한 축이 없으면 None(지어내지 않음 · §D)."""
    equity_fact = _latest_instant(_merged_facts(facts.us_gaap, _EQUITY_TAGS, _UNIT_USD))
    if equity_fact is None or not (math.isfinite(equity_fact.val) and equity_fact.val > 0):
        return None
    shares = _latest_shares(facts)
    if shares is None:
        return None
    share_val, basis, share_end = shares
    return SecBookValueInputs(
        equity=equity_fact.val,
        equity_end=equity_fact.end,
        shares=share_val,
        shares_basis=basis,
        shares_end=share_end,
    )


def normalize_sec_capital_observations(
    facts: SecCompanyFacts, *, limit: int = 8
) -> tuple[tuple[RepurchasePeriod, ...], tuple[DilutionProxy, ...]]:
    """Extract actual repurchase aggregates and an EPS-denominator dilution proxy.

    Periods remain exactly as filed (quarter, YTD or annual); cumulative rows are never relabelled
    as a standalone quarter. Rows without accession/filed provenance are skipped, and so is a
    negative repurchase amount or share count: both concepts are outflow magnitudes, a negative
    filed value contradicts the concept (a sign error or a net reversal) and is not turned into a
    repurchase. Before 2026-10-04 such a row raised the contract error and took the whole governance
    section down with it ("governance provider failed": GWW, BPOP amount · ET, CNI, CNO shares).
    """
    amounts = facts.us_gaap.get(_REPURCHASE_AMOUNT_TAG, {}).get(_UNIT_USD, ())
    shares = facts.us_gaap.get(_REPURCHASE_SHARES_TAG, {}).get(_UNIT_SHARES, ())
    amount_by_period = {(row.start, row.end): row for row in amounts if row.start is not None and row.val >= 0}
    shares_by_period = {(row.start, row.end): row for row in shares if row.start is not None and row.val >= 0}
    repurchases: list[RepurchasePeriod] = []
    for key in sorted(set(amount_by_period) | set(shares_by_period), reverse=True):
        amount_row = amount_by_period.get(key)
        shares_row = shares_by_period.get(key)
        source = max(
            (row for row in (amount_row, shares_row) if row is not None),
            key=lambda row: row.filed or "",
        )
        if source.filed is None or source.accn is None or key[0] is None:
            continue
        repurchases.append(RepurchasePeriod(
            period_start=key[0].isoformat(), period_end=key[1].isoformat(),
            filed_date=source.filed, accession_number=source.accn,
            amount=amount_row.val if amount_row is not None else None,
            shares=shares_row.val if shares_row is not None else None,
            currency=_UNIT_USD,
            amount_tag=_REPURCHASE_AMOUNT_TAG if amount_row is not None else None,
            shares_tag=_REPURCHASE_SHARES_TAG if shares_row is not None else None,
        ))

    basic = facts.us_gaap.get(_BASIC_SHARES_TAG, {}).get(_UNIT_SHARES, ())
    diluted = _merged_facts(facts.us_gaap, _DILUTED_SHARES_TAGS, _UNIT_SHARES)
    anti = facts.us_gaap.get(_ANTIDILUTIVE_TAG, {}).get(_UNIT_SHARES, ())
    basic_by_period = {(row.start, row.end): row for row in basic if row.start is not None}
    diluted_by_period = {(row.start, row.end): row for row in diluted if row.start is not None}
    anti_by_period = {(row.start, row.end): row for row in anti if row.start is not None}
    proxies: list[DilutionProxy] = []
    for key in sorted(set(basic_by_period) & set(diluted_by_period), reverse=True):
        basic_row = basic_by_period[key]
        diluted_row = diluted_by_period[key]
        if (
            basic_row.val <= 0 or diluted_row.val < basic_row.val
            or diluted_row.filed is None or diluted_row.accn is None or key[0] is None
        ):
            continue
        incremental = diluted_row.val - basic_row.val
        proxies.append(DilutionProxy(
            period_start=key[0].isoformat(), period_end=key[1].isoformat(),
            filed_date=diluted_row.filed, accession_number=diluted_row.accn,
            basic_weighted_average_shares=basic_row.val,
            diluted_weighted_average_shares=diluted_row.val,
            incremental_dilutive_shares=incremental,
            dilution_pct=incremental / basic_row.val * 100.0,
            antidilutive_excluded_shares=(
                anti_by_period[key].val if key in anti_by_period else None
            ),
        ))
    # Companyfacts repeats older comparative periods in newer filings. The shared governance
    # contract orders event rows by filing date, so period-end ordering alone becomes invalid
    # as soon as a later 10-Q refiles the prior-year comparison.
    repurchases.sort(
        key=lambda row: (row.filed_date, row.period_end, row.period_start), reverse=True
    )
    proxies.sort(
        key=lambda row: (row.filed_date, row.period_end, row.period_start), reverse=True
    )
    return tuple(repurchases[:limit]), tuple(proxies[:limit])


def normalize_sec_financials(
    facts: SecCompanyFacts,
    *,
    max_quarters: int = 8,
    max_annuals: int = 3,
    include_ifrs: bool = False,
) -> tuple[FinancialPeriod, ...]:
    """companyfacts → 분기(최대 8기)+연간(최대 3기) :class:`FinancialPeriod` 시계열(최신순).

    DART 경로와 **같은 깊이**: 매출총이익률·ROA·부채비율·유동비율·YoY·FCF·순차입금·이자보상배율까지
    파생하고, 현금흐름의 누적/3개월 basis 를 각 period 에 각인한다. 산출 불가 지표는 지어내지 않고
    None(coverage 에 반영). 재무를 만들 수 없으면 빈 튜플(호출부가 UNSUPPORTED 영수증으로 처리).

    ``include_ifrs``: us-gaap 연간 사실이 없는 회사(20-F/40-F IFRS 제출자)는 같은 companyfacts 의
    ``ifrs-full`` 사실로 같은 규칙의 기간을 만든다 — 금액 단위 = 그 회사의 보고 통화(:func:`_ifrs_currency`,
    USD 로 환산하지 않는다), EPS 는 매핑하지 않는다(:data:`_IFRS_TAGS`). 2026-10-04 실측: 1단 분석의 미장
    보통주 5,621 중 909 가 "companyfacts 는 있는데 정규화 가능한 기간 없음"이었고 그 상당수가 IFRS 제출자다.
    기본값 False = 종전과 같다(러너 입력 compact 사실 ``sec_facts_store`` 는 USD 만 다룬다).
    """
    return normalize_sec_financials_counted(
        facts, max_quarters=max_quarters, max_annuals=max_annuals, include_ifrs=include_ifrs,
    )[0]


def normalize_sec_financials_counted(
    facts: SecCompanyFacts,
    *,
    max_quarters: int = 8,
    max_annuals: int = 3,
    include_ifrs: bool = False,
) -> tuple[tuple[FinancialPeriod, ...], Counter[str]]:
    """:func:`normalize_sec_financials` and how many duration facts of its flow accounts were not
    used, per reason (:data:`FLOW_SKIP_REASONS` — one count per account and fact)."""
    tags, currency = _US_GAAP_TAGS, _UNIT_USD
    fye_month = _fye_month(
        _merged_facts(facts.us_gaap, _NET_INCOME_TAGS, _UNIT_USD),
        _merged_facts(facts.us_gaap, _REVENUE_TAGS, _UNIT_USD),
        _merged_facts(facts.us_gaap, _OCF_TAGS, _UNIT_USD),
    )
    if fye_month is None and include_ifrs and facts.ifrs_full:
        ifrs_currency = _ifrs_currency(facts)
        if ifrs_currency is not None:
            tags, currency = _IFRS_TAGS, ifrs_currency
            fye_month = _fye_month(
                _merged_facts(facts.ifrs_full, _IFRS_TAGS.net_income, currency),
                _merged_facts(facts.ifrs_full, _IFRS_TAGS.revenue, currency),
                _merged_facts(facts.ifrs_full, _IFRS_TAGS.ocf, currency),
            )
    if fye_month is None:
        return (), Counter()
    metrics = _build_metric_set(facts, fye_month, tags, currency)
    skipped: Counter[str] = Counter()
    for resolved in (metrics.revenue, metrics.operating_profit, metrics.net_income, metrics.gross_profit,
                     metrics.ocf, metrics.capex, metrics.eps, metrics.interest_paid):
        skipped.update(resolved.skipped)

    # 연간 후보 = 매출/순이익 연간이 있는 회계연도(최신순).
    annual_years = sorted(
        set(metrics.revenue.annual) | set(metrics.net_income.annual),
        reverse=True,
    )[:max_annuals]
    # 분기 후보 = 손익 3개월이 잡힌 (fy,q) 중 실제 분기(1..3 · Q4 는 10-Q 미제출)만, 최신순.
    quarter_keys = sorted(
        {
            key
            for key in (
                set(metrics.revenue.quarter) | set(metrics.net_income.quarter)
            )
            if 1 <= key[1] <= 3
        },
        key=lambda key: (key[0], key[1]),
        reverse=True,
    )[:max_quarters]

    periods: list[FinancialPeriod] = []
    for fy in annual_years:
        period = _financial_period(cik=facts.cik, fy=fy, quarter=None, metrics=metrics, currency=currency)
        if period is not None:
            periods.append(period)
    for fy, quarter in quarter_keys:
        period = _financial_period(
            cik=facts.cik, fy=fy, quarter=quarter, metrics=metrics, currency=currency
        )
        if period is not None:
            periods.append(period)
    return tuple(periods), skipped


def sec_financial_period_end(
    facts: SecCompanyFacts, *, fiscal_year: int, fiscal_quarter: int | None,
) -> date | None:
    """Resolve the filing end date with the same fiscal calendar used by financial normalization."""
    anchors = (
        _merged_facts(facts.us_gaap, _REVENUE_TAGS, _UNIT_USD),
        _merged_facts(facts.us_gaap, _NET_INCOME_TAGS, _UNIT_USD),
        _merged_facts(facts.us_gaap, _OCF_TAGS, _UNIT_USD),
    )
    fye_month = _fye_month(*anchors)
    if fye_month is None:
        return None
    candidates: list[SecFact] = []
    for rows in anchors:
        for row in rows:
            duration = row.duration_days
            if duration is None or _fiscal_year(row.end, fye_month) != fiscal_year:
                continue
            if fiscal_quarter is None:
                if _ANNUAL_MIN <= duration <= _ANNUAL_MAX and row.end.month == fye_month:
                    candidates.append(row)
            elif (
                _QUARTER_MIN <= duration <= _QUARTER_MAX
                and _fiscal_quarter(row.end, fye_month) == fiscal_quarter
            ):
                candidates.append(row)
    return max((row.end for row in candidates), default=None)


# ── 클라이언트 (티커→CIK 캐시 · companyfacts) ─────────────────────────────────────

class SecEdgarClient:
    """read-only SEC EDGAR — 티커→CIK(일 캐시) + companyfacts(1콜). 주문 능력 0(무키·데이터 전용)."""

    def __init__(
        self,
        *,
        cik_map_path: str | Path,
        contact: str = SEC_CONTACT_EMAIL,
        fetch_fn: FetchFn | None = None,
        now: datetime | None = None,
    ) -> None:
        if not contact or not contact.strip():
            raise ValueError("SecEdgarClient: contact must be non-empty (SEC UA policy)")
        self._cik_map_path = Path(cik_map_path)
        self._user_agent = f"STOCKBOT research {contact.strip()}"
        self._fetch: FetchFn = fetch_fn if fetch_fn is not None else _throttled_fetch
        self._now = now
        self._cik_map: dict[str, int] | None = None
        # 한 분석의 loader 들이 동시에 부른다 — 첫 호출만 맵을 읽고(필요하면 받고) 나머지는 기다린다.
        self._cik_lock = threading.Lock()

    def _today(self) -> str:
        stamp = self._now if self._now is not None else datetime.now()
        return stamp.strftime("%Y%m%d")

    def _load_cik_map(self) -> dict[str, int]:
        if self._cik_map is not None:
            return self._cik_map
        with self._cik_lock:
            if self._cik_map is not None:
                return self._cik_map
            return self._load_cik_map_locked()

    def _load_cik_map_locked(self) -> dict[str, int]:
        today = self._today()
        cached = read_json_or_none(self._cik_map_path)
        if (
            isinstance(cached, dict)
            and cached.get("schema_version") == _CIK_MAP_SCHEMA
            and cached.get("source_date") == today
            and isinstance(cached.get("map"), dict)
        ):
            self._cik_map = {
                str(ticker): int(cik)
                for ticker, cik in cached["map"].items()
                if isinstance(cik, int)
            }
            return self._cik_map
        payload = self._fetch(_TICKERS_URL)
        mapping = _parse_ticker_map(payload)
        if mapping:
            write_json(
                self._cik_map_path,
                {
                    "schema_version": _CIK_MAP_SCHEMA,
                    "source": "sec_company_tickers",
                    "source_date": today,
                    "map": mapping,
                },
            )
        self._cik_map = mapping
        return mapping

    def cik_for(self, ticker: str) -> int | None:
        """티커 → CIK(int). ``BRK.A``/``BRK-A`` 는 SEC 맵의 ``BRK-B`` 형태(점 없음)로 정규화해 조회."""
        normalized = str(ticker or "").strip().upper().replace(".", "-")
        return self._load_cik_map().get(normalized)

    def fetch_companyfacts(
        self, cik: int, *, filed_before: date | None = None
    ) -> SecCompanyFacts | None:
        """companyfacts 1콜(us-gaap/dei 전 개념). 실패/형태 미준수 → None(fail-soft).

        ``filed_before`` = 그날 전에 접수된 사실만(:func:`parse_company_facts`)."""
        try:
            payload = self._fetch(_COMPANYFACTS_URL.format(cik=cik))
        except Exception as exc:
            logger.warning("sec companyfacts fetch failed for CIK%010d: %r", cik, exc)
            return None
        return parse_company_facts(payload, filed_before=filed_before)

    def fetch_companyconcept(
        self, cik: int, tag: str, *, taxonomy: str = "us-gaap"
    ) -> dict[str, tuple[SecFact, ...]] | None:
        """단일 개념(진단·probe용) → 단위→사실. 실패 → None."""
        try:
            payload = self._fetch(
                _COMPANYCONCEPT_URL.format(cik=cik, taxonomy=taxonomy, tag=tag)
            )
        except Exception as exc:
            logger.warning("sec companyconcept fetch failed (%s): %r", tag, exc)
            return None
        if not isinstance(payload, dict):
            return None
        units = payload.get("units")
        if not isinstance(units, dict):
            return None
        return {
            str(unit): _parse_unit_rows(rows, taxonomy=taxonomy, concept=tag, unit=str(unit)) for unit, rows in units.items()
        }


def _parse_ticker_map(payload: object) -> dict[str, int]:
    """``company_tickers.json``(index→{cik_str,ticker,title}) → {ticker: cik}. 손상 행 skip."""
    if not isinstance(payload, dict):
        return {}
    out: dict[str, int] = {}
    for row in payload.values():
        if not isinstance(row, dict):
            continue
        ticker = row.get("ticker")
        cik = row.get("cik_str")
        if isinstance(ticker, str) and isinstance(cik, int):
            out[ticker.strip().upper()] = cik
    return out


__all__ = [
    "FLOW_SKIP_REASONS",
    "SEC_CONTACT_EMAIL",
    "SecBookValueInputs",
    "SecCompanyFacts",
    "SecEdgarClient",
    "SecFact",
    "configure_document_cache",
    "document_cache",
    "fetch_sec_document",
    "latest_book_value_inputs",
    "normalize_sec_capital_observations",
    "normalize_sec_financials",
    "normalize_sec_financials_counted",
    "parse_company_facts",
    "sec_financial_period_end",
]
