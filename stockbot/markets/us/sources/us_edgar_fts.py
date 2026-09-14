"""W4-P1-1 — EDGAR 전문검색(efts)으로 만드는 미장 **8-K 사건유형 축**.

## 무엇을 채우는가

``us_trade/strategy/us_catalog.py`` 의 ``US-S05_EVENT_CONTINUATION`` 시드는 ``EVENT_DRIVEN``
코호트를 사는데, 그 타입의 생성 근거(``us_scout._derive_types``)는 **완료봉 RVOL>=2 ∧ 종가수익률
>=2%** 뿐이다 — 즉 "무슨 사건이었나"는 한 글자도 모른 채 가격·거래량 그림자만 보고 이벤트라고
부른다.  이 모듈은 그 자리에 **발행처가 스스로 분류한 사건유형**(Form 8-K Item 코드)과 **제출
시각**을 얹는다.  코드→라벨·심각도 레지스트리는 이미 있고(``sec_8k_items.SEC_8K_ITEMS`` 32종,
``sec_company_filing``·``us_trader_advisor`` 가 소비) 부족한 것은 **시장 전체를 훑는 생산자**
하나였다.

## 왜 efts 인가 (기존 SEC 스택과의 역할 분담)

  * ``sec_submissions.SecSubmissionsClient`` — **CIK 를 이미 알 때** 그 발행인의 제출 목록을
    1콜로 준다.  ``acceptanceDateTime``(SEC 수리 시각)까지 있어 PIT 정본이다.  다만 "티커를
    모르는 상태에서 오늘 Item 2.02 를 낸 회사가 누구냐"는 물을 수 없다.
  * ``efts.sec.gov/LATEST/search-index`` — **거래일 × 서식**으로 시장 전체를 훑고 ``items``
    배열을 그대로 준다.  대신 ``file_date``(날짜)만 있고 **수리 시각이 없다**.

그래서 둘을 겹친다: efts 가 **발견**(누가·무슨 항목), submissions 가 **정확한 시각**.  시각
해석은 아래 PIT 계약이 소유한다.

## 소스·약관 근거 (2026-09-05 실호출·원문 실독)

  * ``GET https://www.sec.gov/robots.txt`` 200 · 2,736 B — SEC 절은 ``Allow: /Archives/edgar/data``
    와 ``Disallow: /cgi-bin`` 등이며 **efts 는 다른 호스트**다.  ``https://efts.sec.gov/robots.txt``
    는 **HTTP 403**(API 게이트웨이 · robots 미발행)이라 이 호스트에는 크롤 배제 규칙 자체가 없다.
  * 발행처 정책 원문(``/search-filings/edgar-search-assistance/accessing-edgar-data`` 200 ·
    79,786 B 실독): "Anyone can access and download this information **for free** or query it
    through a variety of EDGAR public searches." / "**Current max request rate: 10
    requests/second.**" / "Please **declare your user agent** in request headers".
  * 따라서 이 축은 **회색지대가 아니다** — 기본 ON 이고, 정책이 요구하는 두 가지(UA 선언 · 합산
    10 req/s)를 **기존 SSOT 로** 지킨다: :func:`sec_edgar_client.fetch_sec_document` 는 OS 임시
    경로 파일락으로 **모든 stockbot 프로세스가 하나의 10 req/s 슬롯을 공유**한다(U7-n).  여기서
    별도 전송기를 만들면 그 합산 예산이 깨지므로 이 모듈은 자체 HTTP 를 갖지 않는다.
  * 실호출 확정: ``GET .../search-index?forms=8-K&dateRange=custom&startdt=2026-09-03&
    enddt=2026-09-03&from=0`` **200 · 65,955 B · total 165 · hits 100**(fixture
    ``tests/fixtures/efts_8k_index_2026_09_03.json``).  UA 헤더만으로 200 이며 ``q`` 는 선택이다.

## PIT 계약 (look-ahead 락)

efts 행은 **날짜**뿐이라 그대로 쓰면 "그날 아침에 이미 알았다"고 날조하게 된다.  그래서 모든 행에
``pit_observable_at_utc`` 를 싣고, 판독기는 ``now < pit_observable_at_utc`` 인 행을 **전부
버린다**(:func:`read_8k_events`).  값은 두 갈래다.

  1. :data:`FILED_AT_BASIS_EXACT` — submissions 의 ``acceptanceDateTime``.  정본.
  2. :data:`FILED_AT_BASIS_BOUND` — 해석기가 없을 때의 **보수 상한**.  발행처 명시("EDGAR accepts
     ... each business day ... from 6:00 a.m. to 10:00 p.m., ET")의 **닫는 시각 22:00 ET** 를 쓴다.
     이 값이 상한인 근거: EDGAR 는 마감 뒤 수리분에 **다음 영업일**을 제출일로 부여하므로 언제나
     ``제출일 >= 수리일`` 이고, 따라서 ``제출일 22:00 ET`` 는 그 제출의 실제 수리 시각보다 항상
     같거나 늦다.  그 시각 이후로만 관측 가능하다고 보면 look-ahead 는 구조적으로 불가능하다.
     대가로 ``age_hours`` 가 **과소평가**되므로(사건이 실제보다 젊어 보인다) basis 를 값과 항상
     함께 실어 소비자가 그 사실을 알 수 있게 한다(신선도 날조 금지).

정확 시각 해석은 **요청한 심볼에 한해서만** 수행한다(:func:`refresh_us_8k_event_index` 의
``resolve_symbols``) — 하루 8-K 발행인 전원을 submissions 로 훑는 것은 "download only what you
need" 정책과 어긋난다.

## 분석 단위 · 가중

행은 **심볼별 사실**이지만 방향(상승/하락) 정보가 없다 — Item 2.02 는 "실적을 냈다"이지 "좋았다"가
아니다.  그래서 이 모듈은 점수도 방향도 내지 않고 ``decision_weight = 0.0`` 으로만 나간다.
소비자 배선(S05 시드 판정·후보 enrich)은 별도 슬라이스 소관이며 여기서는 판독기까지만 낸다.

## 알려진 한계 (정직)

  * efts 색인은 실시간이 아니다(전문검색 색인 반영 지연).  장중 즉시성이 필요하면 submissions 가
    정본이다.  이 모듈의 용도는 **전일까지의 사건 지형**이다.
  * 한 제출(accession)이 여러 문서로 색인되므로 문서 행을 accession 단위로 접는다
    (:func:`fold_8k_filings`).  ``document_count`` 는 접기 전 문서 수다.
  * 결과 상한을 넘기면(:data:`MAX_PAGES_PER_DATE`) 그 날짜는 ``TRUNCATED`` 로 각인하고 부분
    수집임을 남긴다 — 조용히 자르지 않는다.
"""
from __future__ import annotations

import hashlib
import json
import logging
import re
from collections.abc import Callable, Collection, Iterable, Mapping, Sequence
from dataclasses import dataclass, field
from datetime import UTC, date, datetime, time, timedelta
from pathlib import Path
from typing import Any
from urllib.parse import urlencode, urlparse
from zoneinfo import ZoneInfo

from stockbot.markets.us.sources.sec_8k_items import SEC_8K_ITEMS, normalize_8k_item
from stockbot.markets.us.sources.sec_edgar_client import fetch_sec_document
from stockbot.shared.paths import us_8k_event_index_path
from stockbot.shared.utils.atomic_json import JsonStateRead, read_json_state, write_json

log = logging.getLogger(__name__)

US_8K_EVENT_INDEX_SCHEMA = "us_8k_event_index.v1"

EDGAR_FTS_SEARCH_URL = "https://efts.sec.gov/LATEST/search-index"
_HOST_ALLOWLIST = frozenset({"efts.sec.gov"})
#: efts 한 페이지 크기(발행처 기본값 — 우리가 정하는 값이 아니다).
HITS_PER_PAGE = 100
#: 날짜당 페이지 상한.  실측 하루 165 문서라 여유가 크다.  넘기면 TRUNCATED 로 각인한다.
MAX_PAGES_PER_DATE = 30
#: 색인 보존 길이(캘린더일).  S05 시드 지평이 SWING 8세션이라 2주 남짓이면 충분하다.
RETENTION_DAYS = 16
#: 한 회차에 새로 훑을 날짜 수 상한(과거 백필이 콜 폭발을 만들지 않게).
MAX_DATES_PER_REFRESH = 4
#: 응답 크기 상한(문서 100건 실측 65,955 B → 여유 60배).
MAX_RESPONSE_BYTES = 4_000_000

FILED_AT_BASIS_EXACT = "SEC_ACCEPTANCE_EXACT"
FILED_AT_BASIS_BOUND = "FILE_DATE_DISSEMINATION_CLOSE_BOUND"
#: 발행처 명시 접수 마감("6:00 a.m. to 10:00 p.m., ET")의 닫는 시각.  보수 상한의 근거다.
EDGAR_DISSEMINATION_CLOSE_ET = time(22, 0)
_ET = ZoneInfo("America/New_York")

SOURCE_NAME = "SEC EDGAR full-text search (efts)"
SOURCE_ATTRIBUTION = "U.S. Securities and Exchange Commission EDGAR"

_TICKER_GROUP_RE = re.compile(r"\(([^()]*)\)")
_TICKER_TOKEN_RE = re.compile(r"[A-Z][A-Z0-9.\-]{0,9}")


@dataclass(frozen=True)
class EdgarFtsConfig:
    """수집 파라미터.  ``fetch_json`` 미주입 시 공용 SEC 전송기(합산 10 req/s)를 쓴다."""

    forms: tuple[str, ...] = ("8-K",)
    fetch_json: Callable[[str], object] | None = None
    max_pages_per_date: int = MAX_PAGES_PER_DATE
    max_response_bytes: int = MAX_RESPONSE_BYTES


@dataclass(frozen=True)
class Us8kEvent:
    """판독기가 내는 한 사건(= 한 8-K 제출).  ``event_types`` 가 Item 코드 집합이다."""

    symbol: str
    cik: int
    accession: str
    form: str
    filed_date: str
    event_types: tuple[str, ...]
    event_labels: tuple[str, ...]
    risk_levels: tuple[str, ...]
    filed_at_utc: str
    filed_at_basis: str
    age_hours: float
    unknown_event_types: tuple[str, ...] = ()


# ── URL·파서(순수) ────────────────────────────────────────────────────────────────


def build_search_url(
    trading_date: str, *, forms: Sequence[str] = ("8-K",), start: int = 0
) -> str:
    """efts 질의 URL.  ``q`` 는 붙이지 않는다(서식+날짜 필터만 — 그 날 전량 열람이 목적).

    ``start`` 는 발행처 파라미터 ``from`` 이며 :data:`HITS_PER_PAGE` 배수로만 넘긴다.
    """
    if start < 0:
        raise ValueError("efts start offset must be >= 0")
    if not forms:
        raise ValueError("efts query requires at least one form")
    params = {
        "forms": ",".join(forms),
        "dateRange": "custom",
        "startdt": trading_date,
        "enddt": trading_date,
        "from": str(int(start)),
    }
    return f"{EDGAR_FTS_SEARCH_URL}?{urlencode(params)}"


def parse_ticker_tokens(display_name: object) -> tuple[str, ...]:
    """``"Hewlett Packard Enterprise Co  (HPE, HPE-PC)  (CIK 0001645590)"`` → ``("HPE","HPE-PC")``.

    티커가 없는 발행인(비상장 신탁 등)은 ``(CIK ...)`` 그룹 하나뿐이라 빈 튜플이 나온다 — 그 사실을
    그대로 낸다(가짜 심볼을 만들지 않는다).
    """
    text = str(display_name or "")
    tokens: list[str] = []
    for group in _TICKER_GROUP_RE.findall(text):
        body = group.strip()
        if not body or body.upper().startswith("CIK"):
            continue
        for raw in body.split(","):
            token = raw.strip().upper()
            if _TICKER_TOKEN_RE.fullmatch(token) and token not in tokens:
                tokens.append(token)
    return tuple(tokens)


def _int_or_none(value: object) -> int | None:
    try:
        return int(str(value).strip())
    except (TypeError, ValueError):
        return None


def _iso_date(value: object) -> str | None:
    try:
        return date.fromisoformat(str(value)).isoformat()
    except ValueError:
        return None


def parse_fts_page(payload: object) -> tuple[list[dict[str, Any]], dict[str, Any]]:
    """efts 한 페이지 → ``(문서 행, 통계)``.  통계는 결손 사유별 카운트를 전부 드러낸다."""
    stats: dict[str, Any] = {
        "hit_count": 0,
        "total": None,
        "total_relation": None,
        "dropped_counts": {},
    }
    if not isinstance(payload, Mapping):
        stats["dropped_counts"]["PAYLOAD_NOT_OBJECT"] = 1
        return [], stats
    hits_node = payload.get("hits")
    if not isinstance(hits_node, Mapping):
        stats["dropped_counts"]["NO_HITS_NODE"] = 1
        return [], stats
    total = hits_node.get("total")
    if isinstance(total, Mapping):
        stats["total"] = _int_or_none(total.get("value"))
        stats["total_relation"] = str(total.get("relation") or "") or None
    else:
        stats["total"] = _int_or_none(total)
    hits = hits_node.get("hits")
    hits = hits if isinstance(hits, list) else []
    stats["hit_count"] = len(hits)

    def drop(reason: str) -> None:
        counts = stats["dropped_counts"]
        counts[reason] = int(counts.get(reason, 0)) + 1

    rows: list[dict[str, Any]] = []
    for hit in hits:
        source = hit.get("_source") if isinstance(hit, Mapping) else None
        if not isinstance(source, Mapping):
            drop("NO_SOURCE")
            continue
        accession = str(source.get("adsh") or "").strip()
        filed_date = _iso_date(source.get("file_date"))
        ciks = source.get("ciks")
        cik = _int_or_none(ciks[0]) if isinstance(ciks, list) and ciks else None
        if not accession:
            drop("NO_ACCESSION")
            continue
        if filed_date is None:
            drop("NO_FILE_DATE")
            continue
        if cik is None:
            drop("NO_CIK")
            continue
        names = source.get("display_names")
        names = names if isinstance(names, list) else []
        tickers: list[str] = []
        for name in names:
            for token in parse_ticker_tokens(name):
                if token not in tickers:
                    tickers.append(token)
        raw_items = source.get("items")
        raw_items = raw_items if isinstance(raw_items, list) else []
        items: list[str] = []
        unknown: list[str] = []
        for raw in raw_items:
            code = normalize_8k_item(raw)
            if code is None:
                token = str(raw or "").strip()
                if token and token not in unknown:
                    unknown.append(token)
                continue
            if code not in items:
                items.append(code)
        if not items and not unknown:
            drop("NO_ITEMS")
        root_forms = source.get("root_forms")
        rows.append({
            "accession": accession,
            "cik": cik,
            "filed_date": filed_date,
            "form": str(source.get("form") or "").strip().upper(),
            "root_form": str(
                root_forms[0] if isinstance(root_forms, list) and root_forms else ""
            ).strip().upper(),
            "tickers": tickers,
            "event_types": items,
            "unknown_event_types": unknown,
        })
    return rows, stats


def fold_8k_filings(doc_rows: Iterable[Mapping[str, Any]]) -> list[dict[str, Any]]:
    """문서 행 → **제출(accession) 1행**.  같은 제출의 항목·티커는 합집합으로 접는다.

    efts 는 본문·별첨을 각각 색인하므로 접지 않으면 같은 사건이 여러 번 세어진다.
    """
    folded: dict[str, dict[str, Any]] = {}
    for row in doc_rows:
        accession = str(row.get("accession") or "")
        if not accession:
            continue
        current = folded.get(accession)
        if current is None:
            current = {
                "accession": accession,
                "cik": int(row["cik"]),
                "filed_date": str(row["filed_date"]),
                "form": str(row.get("form") or ""),
                "root_form": str(row.get("root_form") or ""),
                "tickers": [],
                "event_types": [],
                "unknown_event_types": [],
                "document_count": 0,
            }
            folded[accession] = current
        current["document_count"] = int(current["document_count"]) + 1
        for key in ("tickers", "event_types", "unknown_event_types"):
            for token in row.get(key) or []:
                if token not in current[key]:
                    current[key].append(token)
    for entry in folded.values():
        entry["event_types"] = sorted(entry["event_types"])
        entry["unknown_event_types"] = sorted(entry["unknown_event_types"])
        entry["tickers"] = sorted(entry["tickers"])
    return [folded[key] for key in sorted(folded)]


def dissemination_bound_utc(filed_date: str) -> str:
    """제출일 → **보수 관측가능 시각**(그 날 22:00 ET 의 UTC).  발행처 접수시간 명시가 근거다."""
    day = date.fromisoformat(filed_date)
    local = datetime.combine(day, EDGAR_DISSEMINATION_CLOSE_ET, tzinfo=_ET)
    return local.astimezone(UTC).isoformat().replace("+00:00", "Z")


def _zulu(moment: datetime) -> str:
    aware = moment if moment.tzinfo else moment.replace(tzinfo=UTC)
    return aware.astimezone(UTC).isoformat().replace("+00:00", "Z")


def _parse_iso(value: object) -> datetime | None:
    text = str(value or "").strip()
    if not text:
        return None
    try:
        moment = datetime.fromisoformat(text.replace("Z", "+00:00"))
    except ValueError:
        return None
    return moment if moment.tzinfo else moment.replace(tzinfo=UTC)


def normalize_symbol(symbol: object) -> str:
    """후보 파일의 점 표기(``BRK.A``)를 SEC 표기(``BRK-A``)로 맞춘다(``cik_for`` 와 동일 규칙)."""
    return str(symbol or "").strip().upper().replace(".", "-")


def invert_cik_map(cik_map: Mapping[str, Any] | None) -> dict[int, list[str]]:
    """``us_cik_map.json`` 의 ``map``(티커→CIK) → CIK→티커 목록.  결손 항목은 건너뛴다."""
    out: dict[int, list[str]] = {}
    if not isinstance(cik_map, Mapping):
        return out
    for ticker, cik in cik_map.items():
        code = _int_or_none(cik)
        symbol = normalize_symbol(ticker)
        if code is None or not symbol:
            continue
        out.setdefault(code, []).append(symbol)
    for tickers in out.values():
        tickers.sort()
    return out


def attach_symbols(
    rows: Iterable[Mapping[str, Any]], cik_to_tickers: Mapping[int, Sequence[str]],
) -> list[dict[str, Any]]:
    """행에 ``symbols`` 를 붙인다 — **CIK 맵이 1순위**, 없으면 efts display_names 티커.

    맵을 앞세우는 이유는 저장소 유니버스의 심볼 표기와 조인해야 하기 때문이고, display_names 를
    버리지 않는 이유는 맵이 하루 뒤처질 수 있기 때문이다.  근거는 ``symbol_source`` 로 남는다.
    """
    out: list[dict[str, Any]] = []
    for row in rows:
        entry = dict(row)
        mapped = list(cik_to_tickers.get(int(entry["cik"]), ()) or ())
        if mapped:
            entry["symbols"] = mapped
            entry["symbol_source"] = "CIK_MAP"
        elif entry.get("tickers"):
            entry["symbols"] = [normalize_symbol(t) for t in entry["tickers"]]
            entry["symbol_source"] = "EFTS_DISPLAY_NAME"
        else:
            entry["symbols"] = []
            entry["symbol_source"] = "UNLISTED_OR_UNMAPPED"
        out.append(entry)
    return out


def stamp_pit(
    rows: Iterable[Mapping[str, Any]],
    accepted_at_by_accession: Mapping[str, str] | None = None,
) -> list[dict[str, Any]]:
    """행에 ``filed_at_utc``/``filed_at_basis``/``pit_observable_at_utc`` 를 붙인다.

    정확 수리시각이 있으면 그것을, 없으면 :func:`dissemination_bound_utc` 보수 상한을 쓴다.
    이미 정본(EXACT)으로 각인된 행은 **강등하지 않는다** — 재스탬프가 정밀도를 되돌리면 안 된다.
    """
    exact = {str(k): str(v) for k, v in (accepted_at_by_accession or {}).items()}
    out: list[dict[str, Any]] = []
    for row in rows:
        entry = dict(row)
        accession = str(entry.get("accession") or "")
        resolved = _parse_iso(exact.get(accession))
        if resolved is None and entry.get("filed_at_basis") == FILED_AT_BASIS_EXACT:
            resolved = _parse_iso(entry.get("filed_at_utc"))
        if resolved is not None:
            entry["filed_at_utc"] = _zulu(resolved)
            entry["filed_at_basis"] = FILED_AT_BASIS_EXACT
        else:
            entry["filed_at_utc"] = dissemination_bound_utc(str(entry["filed_date"]))
            entry["filed_at_basis"] = FILED_AT_BASIS_BOUND
        entry["pit_observable_at_utc"] = entry["filed_at_utc"]
        out.append(entry)
    return out


# ── 수집(네트워크 경계) ──────────────────────────────────────────────────────────


def _check_url(url: str) -> None:
    parsed = urlparse(url)
    if parsed.scheme != "https" or parsed.hostname not in _HOST_ALLOWLIST:
        raise ValueError("edgar fts URL is not allowlisted")


def _default_fetch_json(url: str) -> object:
    """공용 SEC 전송기(UA 선언 + 프로세스 합산 10 req/s 파일락) 위의 JSON GET."""
    _check_url(url)
    body = fetch_sec_document(url)
    if len(body) > MAX_RESPONSE_BYTES:
        raise ValueError("edgar fts response exceeds size cap")
    return json.loads(body.decode("utf-8", "replace"))


def collect_8k_index_for_date(
    trading_date: str, config: EdgarFtsConfig | None = None,
) -> tuple[list[dict[str, Any]], dict[str, Any]]:
    """한 날짜의 8-K 제출 목록 + receipt.  실패는 receipt 사유로 남고 예외로 새지 않는다."""
    cfg = config or EdgarFtsConfig()
    fetch = cfg.fetch_json or _default_fetch_json
    receipt: dict[str, Any] = {
        "source": SOURCE_NAME,
        "filed_date": trading_date,
        "status": "OK",
        "pages": 0,
        "document_count": 0,
        "filing_count": 0,
    }
    docs: list[dict[str, Any]] = []
    digest = hashlib.sha256()
    total: int | None = None
    try:
        for page in range(cfg.max_pages_per_date):
            url = build_search_url(
                trading_date, forms=cfg.forms, start=page * HITS_PER_PAGE
            )
            payload = fetch(url)
            page_rows, stats = parse_fts_page(payload)
            receipt["pages"] = page + 1
            digest.update(repr(sorted(row["accession"] for row in page_rows)).encode())
            if stats.get("total") is not None:
                total = int(stats["total"])
                receipt["total"] = total
                receipt["total_relation"] = stats.get("total_relation")
            if stats.get("dropped_counts"):
                merged = dict(receipt.get("dropped_counts") or {})
                for reason, count in stats["dropped_counts"].items():
                    merged[reason] = int(merged.get(reason, 0)) + int(count)
                receipt["dropped_counts"] = merged
            docs.extend(page_rows)
            if stats["hit_count"] < HITS_PER_PAGE:
                break
            if total is not None and len(docs) >= total:
                break
        else:
            receipt["status"] = "TRUNCATED"
            receipt["reason"] = (
                f"페이지 상한 {cfg.max_pages_per_date} 도달 — {trading_date} 색인이 부분이다."
            )
    except Exception as exc:
        receipt.update({
            "status": "ERROR",
            "error_code": "SOURCE_FETCH_OR_PARSE_ERROR",
            "error_type": type(exc).__name__,
        })
        return [], receipt

    filings = fold_8k_filings(docs)
    receipt["document_count"] = len(docs)
    receipt["filing_count"] = len(filings)
    receipt["raw_sha256"] = digest.hexdigest()
    if not filings and receipt["status"] == "OK":
        receipt["status"] = "PARSED_NONE"
        receipt["reason"] = "NO_8K_FILED_ON_DATE"
    return filings, receipt


# ── 일 캐시(워커 슬롯 진입점) ─────────────────────────────────────────────────────


@dataclass
class AcceptanceResolver:
    """``resolve_symbols`` 에 한해 submissions 로 수리 시각을 정확화하는 어댑터.

    ``submissions_client`` 는 :class:`sec_submissions.SecSubmissionsClient` 계약
    (``fetch_filings(cik, pit_cutoff=..., forms=..., limit=...)``)만 요구한다 — 테스트는 같은
    형상의 대역을 넘긴다(네트워크 0).  한 인스턴스 안에서 같은 CIK 는 한 번만 조회한다.
    """

    submissions_client: Any
    forms: tuple[str, ...] = ("8-K",)
    limit: int = 200
    resolved_ciks: set[int] = field(default_factory=set)

    def resolve(self, ciks: Collection[int], *, pit_cutoff: str) -> dict[str, str]:
        out: dict[str, str] = {}
        for cik in sorted({int(c) for c in ciks}):
            if cik in self.resolved_ciks:
                continue
            self.resolved_ciks.add(cik)
            try:
                filings = self.submissions_client.fetch_filings(
                    cik, pit_cutoff=pit_cutoff, forms=self.forms, limit=self.limit
                )
            except Exception as exc:
                log.debug("us_8k acceptance resolve failed CIK%010d: %r", cik, exc)
                continue
            for filing in filings or ():
                accession = str(getattr(filing, "accession_number", "") or "")
                accepted = str(getattr(filing, "accepted_at", "") or "")
                if accession and accepted:
                    out[accession] = accepted
        return out


def _read_cache(state_dir: str | Path) -> dict[str, Any] | None:
    """``None`` = 부재 또는 판독 실패.  손상은 조용히 빈 색인으로 강등하지 않고 경고를 남긴다."""
    raw = read_json_state(us_8k_event_index_path(state_dir))
    if raw is JsonStateRead.MISSING:
        return None
    if raw is JsonStateRead.UNREADABLE or not isinstance(raw, dict):
        log.warning("us_8k_event_index: 색인 판독 실패 — 부재로 취급하고 다시 수집한다")
        return None
    return raw


def _cached_days(cache: Mapping[str, Any] | None) -> dict[str, dict[str, Any]]:
    days = (cache or {}).get("days")
    if not isinstance(days, Mapping):
        return {}
    return {str(k): dict(v) for k, v in days.items() if isinstance(v, Mapping)}


def target_dates(now: datetime, *, lookback_days: int) -> list[str]:
    """훑을 날짜(오늘 ET 기준 과거 ``lookback_days``일, 최신 우선).

    주말·휴장일도 그대로 질의한다 — 결과 0건은 "그날 8-K 가 없다"는 **사실**이고, 캘린더를 여기서
    다시 구현하면 US 거래일 SSOT 가 이원화된다.
    """
    if lookback_days < 1:
        raise ValueError("lookback_days must be >= 1")
    today_et = (now if now.tzinfo else now.replace(tzinfo=UTC)).astimezone(_ET).date()
    return [
        (today_et - timedelta(days=offset)).isoformat() for offset in range(lookback_days)
    ]


def refresh_us_8k_event_index(
    state_dir: str | Path,
    *,
    now: datetime | None = None,
    enabled: bool = True,
    lookback_days: int = 5,
    resolve_symbols: Collection[str] = (),
    cik_map: Mapping[str, Any] | None = None,
    acceptance_resolver: AcceptanceResolver | None = None,
    config: EdgarFtsConfig | None = None,
    force: bool = False,
) -> dict[str, Any]:
    """8-K 사건 색인 갱신.  **절대 raise 하지 않는다**(워커 무중단 계약).

    콜 예산: 이미 수집한 날짜는 다시 부르지 않고(``force`` 제외), 한 회차 신규 날짜는
    :data:`MAX_DATES_PER_REFRESH` 개까지다.  ``resolve_symbols`` 가 비면 submissions 콜은 0 이고
    모든 행이 보수 상한 basis 로 남는다.
    """
    moment = now or datetime.now(UTC)
    if moment.tzinfo is None:
        moment = moment.replace(tzinfo=UTC)
    path = us_8k_event_index_path(state_dir)
    try:
        if not enabled:
            return {
                "status": "DISABLED_BY_CONFIG",
                "filing_count": 0,
                "reason": "CALLER_DISABLED",
                "blank_reason": "8-K 사건 색인 수집이 호출자 설정으로 꺼져 있다.",
            }
        cache = _read_cache(state_dir)
        days = _cached_days(cache)
        wanted = target_dates(moment, lookback_days=lookback_days)
        pending = [d for d in wanted if force or d not in days]
        fetched = pending[:MAX_DATES_PER_REFRESH]
        receipts: list[dict[str, Any]] = []
        cik_to_tickers = invert_cik_map(
            (cik_map or {}).get("map") if isinstance(cik_map, Mapping) else None
        )

        for trading_date in fetched:
            filings, receipt = collect_8k_index_for_date(trading_date, config)
            receipts.append(receipt)
            if receipt["status"] == "ERROR":
                # 실패한 날짜는 **캐시에 넣지 않는다** — 넣으면 다음 회차가 "이미 봤다"고 건너뛰어
                # 실패가 조용히 굳는다(kr_macro_calendar 의 annual cadence 교훈과 동형).
                continue
            days[trading_date] = {
                "filed_date": trading_date,
                "status": receipt["status"],
                "collected_at_utc": _zulu(moment),
                "filing_count": len(filings),
                "document_count": receipt.get("document_count", 0),
                "rows": stamp_pit(attach_symbols(filings, cik_to_tickers)),
            }

        wanted_symbols = {
            normalize_symbol(s) for s in resolve_symbols if str(s or "").strip()
        }
        resolved_count = 0
        if wanted_symbols and acceptance_resolver is not None:
            ciks = {
                int(row["cik"])
                for day in days.values()
                for row in day.get("rows") or []
                if wanted_symbols & set(row.get("symbols") or ())
                and row.get("filed_at_basis") != FILED_AT_BASIS_EXACT
            }
            if ciks:
                exact = acceptance_resolver.resolve(ciks, pit_cutoff=_zulu(moment))
                for day in days.values():
                    day["rows"] = stamp_pit(day.get("rows") or [], exact)
                resolved_count = len(exact)

        keep_from = (
            moment.astimezone(_ET).date() - timedelta(days=RETENTION_DAYS)
        ).isoformat()
        days = {d: body for d, body in days.items() if d >= keep_from}

        errors = sorted(str(r["filed_date"]) for r in receipts if r["status"] == "ERROR")
        truncated = sorted(
            str(r["filed_date"]) for r in receipts if r["status"] == "TRUNCATED"
        )
        filing_count = sum(len(body.get("rows") or []) for body in days.values())
        payload = {
            "schema": US_8K_EVENT_INDEX_SCHEMA,
            "generated_at_utc": _zulu(moment),
            "source": SOURCE_NAME,
            "attribution": SOURCE_ATTRIBUTION,
            "analysis_unit": "SYMBOL_EVENT",
            "decision_weight": 0.0,
            "retention_days": RETENTION_DAYS,
            "days": dict(sorted(days.items())),
            "receipts": receipts,
            "health": {
                "status": "PARTIAL" if errors or truncated else "OK",
                "error_dates": errors,
                "truncated_dates": truncated,
                "date_count": len(days),
            },
        }
        write_json(path, payload)
        return {
            "status": "PARTIAL" if errors or truncated else "OK",
            "filing_count": filing_count,
            "fetched_dates": fetched,
            "skipped_dates": [d for d in wanted if d not in fetched],
            "error_dates": errors,
            "truncated_dates": truncated,
            "acceptance_resolved": resolved_count,
            "last_success_at": _zulu(moment),
        }
    except Exception as exc:  # 워커 무중단 계약 — 전파 금지
        log.warning("us_8k_event_index refresh 실패(fail-soft): %r", exc)
        return {
            "status": "ERROR",
            "filing_count": 0,
            "error_type": type(exc).__name__,
            "blank_reason": "8-K 사건 색인 갱신 실패",
        }


# ── 판독기(소비자) ──────────────────────────────────────────────────────────────


def load_us_8k_event_index(state_dir: str | Path) -> dict[str, Any] | None:
    """durable 색인 판독(부재·손상 = None — 호출자가 사유를 붙인다)."""
    return _read_cache(state_dir)


def read_8k_events(
    state_dir: str | Path,
    symbol: str,
    *,
    now: datetime | None = None,
    max_age_hours: float | None = None,
    payload: Mapping[str, Any] | None = None,
) -> tuple[Us8kEvent, ...]:
    """한 심볼의 **관측가능한** 8-K 사건(최신 우선).

    look-ahead 락: ``pit_observable_at_utc`` 가 ``now`` 보다 미래인 행은 버린다.  즉 아직
    공개되지 않았을 수 있는 제출은 어떤 소비자에게도 보이지 않는다.
    """
    moment = now or datetime.now(UTC)
    if moment.tzinfo is None:
        moment = moment.replace(tzinfo=UTC)
    cache = payload if payload is not None else _read_cache(state_dir)
    wanted = normalize_symbol(symbol)
    if not isinstance(cache, Mapping) or not wanted:
        return ()
    days = cache.get("days")
    if not isinstance(days, Mapping):
        return ()
    events: list[Us8kEvent] = []
    for body in days.values():
        if not isinstance(body, Mapping):
            continue
        for row in body.get("rows") or []:
            if not isinstance(row, Mapping) or wanted not in set(row.get("symbols") or ()):
                continue
            observable = _parse_iso(row.get("pit_observable_at_utc"))
            if observable is None or observable > moment:
                continue
            age_hours = (moment - observable).total_seconds() / 3600.0
            if max_age_hours is not None and age_hours > max_age_hours:
                continue
            codes = tuple(str(c) for c in row.get("event_types") or ())
            events.append(Us8kEvent(
                symbol=wanted,
                cik=int(row["cik"]),
                accession=str(row.get("accession") or ""),
                form=str(row.get("form") or ""),
                filed_date=str(row.get("filed_date") or ""),
                event_types=codes,
                event_labels=tuple(
                    SEC_8K_ITEMS[code].label for code in codes if code in SEC_8K_ITEMS
                ),
                risk_levels=tuple(
                    SEC_8K_ITEMS[code].risk_level for code in codes if code in SEC_8K_ITEMS
                ),
                filed_at_utc=str(row.get("filed_at_utc") or ""),
                filed_at_basis=str(row.get("filed_at_basis") or ""),
                age_hours=round(age_hours, 3),
                unknown_event_types=tuple(
                    str(c) for c in row.get("unknown_event_types") or ()
                ),
            ))
    events.sort(key=lambda e: (e.filed_at_utc, e.accession), reverse=True)
    return tuple(events)


def project_events_for_facts(
    events: Sequence[Us8kEvent], *, blank_reason: str | None = None,
) -> dict[str, Any]:
    """후보 enrich·사실 시트용 소축 투영.  **가중 0 · 방향 정보 없음**을 계약으로 각인한다."""
    if not events:
        return {
            "status": "NO_EVENT",
            "blank_reason": blank_reason or "관측가능한 8-K 제출이 없다.",
            "event_count": 0,
            "analysis_unit": "SYMBOL_EVENT",
            "decision_weight": 0.0,
        }
    latest = events[0]
    return {
        "status": "OK",
        "event_types": list(latest.event_types),
        "event_labels": list(latest.event_labels),
        "age_hours": latest.age_hours,
        "filed_at_utc": latest.filed_at_utc,
        "filed_at_basis": latest.filed_at_basis,
        "risk_levels": list(latest.risk_levels),
        "event_count": len(events),
        "note": (
            "발행처 자기분류 사건유형이며 방향 정보가 없다(Item 2.02 = 실적을 냈다이지 "
            "좋았다가 아니다). 가중 0 — 진입·사이징에 쓰지 않는다."
        ),
        "analysis_unit": "SYMBOL_EVENT",
        "decision_weight": 0.0,
    }


__all__ = [
    "EDGAR_DISSEMINATION_CLOSE_ET",
    "EDGAR_FTS_SEARCH_URL",
    "FILED_AT_BASIS_BOUND",
    "FILED_AT_BASIS_EXACT",
    "HITS_PER_PAGE",
    "MAX_DATES_PER_REFRESH",
    "MAX_PAGES_PER_DATE",
    "MAX_RESPONSE_BYTES",
    "RETENTION_DAYS",
    "SOURCE_ATTRIBUTION",
    "SOURCE_NAME",
    "US_8K_EVENT_INDEX_SCHEMA",
    "AcceptanceResolver",
    "EdgarFtsConfig",
    "Us8kEvent",
    "attach_symbols",
    "build_search_url",
    "collect_8k_index_for_date",
    "dissemination_bound_utc",
    "fold_8k_filings",
    "invert_cik_map",
    "load_us_8k_event_index",
    "normalize_symbol",
    "parse_fts_page",
    "parse_ticker_tokens",
    "project_events_for_facts",
    "read_8k_events",
    "refresh_us_8k_event_index",
    "stamp_pit",
    "target_dates",
]
