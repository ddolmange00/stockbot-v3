"""KR 상장일 원천 → ``symbol_listing_dates.v1`` 문서(symbol master 상장일 revision 의 입력, `plan/DAT.md` DAT-24).

symbol master 는 2026-10-03 유니버스 스냅샷(`kis_sector_master.json`, 상장일 없음)으로 부트스트랩돼 모든 창이 그
스냅샷 순간에 열린다 — 그 전 시각의 공시·봉은 ``UNKNOWN`` 이다(`rust/stock-migrate/src/symbols.rs`). 이 모듈은 실제
상장일을 모아 ``stock-migrate symbols listing-dates`` 가 읽을 문서를 만든다. 문서를 ledger 에 반영(``--apply``)하는 것은
운영자 몫이다(승인 파일).

원천 두 가지(1차 원천 우선):

* ``krx`` — KRX Open API 종목기본정보 ``sto/stk_isu_base_info``(유가증권) · ``sto/ksq_isu_base_info``(코스닥), 기준일
  하나에 보드 전체(호출 2번). 거래소 1차 원천. 칸 = ``ISU_SRT_CD``(단축코드) · ``LIST_DD``(상장일) — **실호출 전**(KRX Open
  API 명세 표기). 서비스별 이용 신청이 필요하다(미신청이면 오류 응답 → 종료코드 2). 이전 상장 이력은 주지 않으므로
  코스닥 → 유가증권 이전 종목의 상장일은 이전일(보수적으로 늦은 날)이다.
* ``kis`` — KIS 주식기본조회 ``CTPF1002R``(종목마다 한 번, ``PRDT_TYPE_CD=300``). 칸 = ``scts_mket_lstg_dt``(유가증권
  상장일) · ``kosdaq_mket_lstg_dt``(코스닥 상장일) · 각 ``…_lstg_abol_dt``(폐지일) — **실호출 전**(KIS 문서 표기). 두
  보드는 master 에서 한 venue(``KRX``)라, 한 보드의 폐지일 뒤 7일 안에 다른 보드 상장이 이어지면(이전 상장) 이어진
  창으로 보고 앞 보드 상장일을 쓴다. 이어지지 않으면 마지막 상장일부터(사이의 공백을 덮지 않는다).

행 = ``{"symbol", "venue": "KRX", "listing_date": "YYYY-MM-DD"}``. 상장일 칸이 없거나 날짜가 아니면 행 없이 ``skipped``
(이유). 판단 권한 0 — 영구 id 를 만들지 않는다(그것은 master 의 일).
"""

from __future__ import annotations

import hashlib
import json
import time
from collections.abc import Callable, Iterable, Mapping
from dataclasses import dataclass, field
from datetime import UTC, date, datetime, timedelta
from typing import Any

import httpx

from ..base import CallBudget, ProviderError, as_text
from ..kis import KisQuoteClient
from .krx_daily import DEFAULT_TIMEOUT_S, ROWS_KEY, fetch_block

SCHEMA = "symbol_listing_dates.v1"
VENUE = "KRX"
KRX_ENDPOINTS = ("sto/stk_isu_base_info", "sto/ksq_isu_base_info")
KRX_SOURCE_ID = "krx_openapi:isu_base_info"
KIS_PATH = "/uapi/domestic-stock/v1/quotations/search-stock-info"
KIS_TR = "CTPF1002R"
KIS_SOURCE_ID = "kis:CTPF1002R"
#: 보드별 (상장일 칸, 폐지일 칸) — 앞의 것부터.
KIS_BOARDS = (
    ("scts_mket_lstg_dt", "scts_mket_lstg_abol_dt"),
    ("kosdaq_mket_lstg_dt", "kosdaq_mket_lstg_abol_dt"),
)
#: 폐지 뒤 이만큼 안에 다른 보드 상장이면 이어진 창(보드 이전).
TRANSFER_GAP = timedelta(days=7)
KRX_SYMBOL_FIELDS = ("ISU_SRT_CD", "ISU_CD")
KRX_DATE_FIELD = "LIST_DD"
DEFAULT_MAX_CALLS = 3_000


@dataclass
class ListingDates:
    """문서 본문 재료."""

    source_id: str
    rows: dict[str, str] = field(default_factory=dict)
    skipped: list[dict[str, str]] = field(default_factory=list)
    revisions: list[str] = field(default_factory=list)
    fetched_at_ns: int = 0

    def skip(self, symbol: str, reason: str) -> None:
        self.skipped.append({"symbol": symbol, "reason": reason})

    def document(self, market: str = "KR") -> dict[str, Any]:
        rows = [
            {"symbol": symbol, "venue": VENUE, "listing_date": self.rows[symbol]}
            for symbol in sorted(self.rows)
        ]
        digest = hashlib.sha256(
            json.dumps(rows, sort_keys=True, separators=(",", ":")).encode("utf-8")
        ).hexdigest()[:16]
        fetched = datetime.fromtimestamp(self.fetched_at_ns / 1_000_000_000, UTC)
        return {
            "schema_version": SCHEMA,
            "market": market,
            "source_id": self.source_id,
            # 내용 주소 — 같은 상장일 집합은 같은 revision(재반영 event id 가 같아진다).
            "source_revision": f"{fetched.date().isoformat()}:{digest}",
            "fetched_at_utc": fetched.isoformat(),
            "rows": rows,
            "skipped": sorted(self.skipped, key=lambda item: (item["symbol"], item["reason"])),
            "source_revisions": sorted(set(self.revisions)),
        }


def parse_ymd(text: str) -> date | None:
    """``YYYYMMDD`` · ``YYYY-MM-DD`` · ``YYYY/MM/DD`` → 날짜. 빈 칸·``00000000``·형식 밖 = None."""
    digits = text.replace("-", "").replace("/", "").strip()
    if len(digits) != 8 or not digits.isdigit() or digits == "0" * 8:
        return None
    try:
        return datetime.strptime(digits, "%Y%m%d").date()
    except ValueError:
        return None


# ── KRX ────────────────────────────────────────────────────────────────────


def krx_symbol(row: Mapping[str, Any]) -> str | None:
    for name in KRX_SYMBOL_FIELDS:
        text = as_text(row.get(name))
        if len(text) == 6:
            return text
        if len(text) == 7 and text[0] == "A":  # 'A005930' 표기(미확인)
            return text[1:]
    return None


def fetch_krx(
    client: httpx.Client,
    api_key: str,
    bas_dd: str,
    *,
    now_ns: Callable[[], int] = time.time_ns,
    timeout_s: float = DEFAULT_TIMEOUT_S,
) -> ListingDates:
    """두 보드의 종목기본정보(기준일 ``bas_dd`` YYYYMMDD) → 상장일. 0행 = 실패(휴장·미발행·미신청을 빈 결과로 숨기지 않는다)."""
    out = ListingDates(KRX_SOURCE_ID)
    for endpoint in KRX_ENDPOINTS:
        payload = fetch_block(
            client,
            api_key,
            endpoint,
            {"basDd": bas_dd},
            timeout_s=timeout_s,
            now_ns=now_ns,
        )
        out.revisions.append(f"krx_openapi:{bas_dd}:{endpoint}:{payload.sha256}")
        out.fetched_at_ns = max(out.fetched_at_ns, payload.fetched_at_ns)
        for row in payload.body[ROWS_KEY]:
            symbol = krx_symbol(row)
            if symbol is None:
                out.skip(as_text(row.get("ISU_CD")) or "?", f"{endpoint}: 단축코드 칸 없음")
                continue
            listed = parse_ymd(as_text(row.get(KRX_DATE_FIELD)))
            if listed is None:
                out.skip(symbol, f"{endpoint}: {KRX_DATE_FIELD} 가 날짜가 아니다")
                continue
            _put(out, symbol, listed, endpoint)
    if not out.rows:
        raise ProviderError("KRX 종목기본정보: 상장일 행 0 — 기준일·서비스 신청 확인")
    return out


# ── KIS ────────────────────────────────────────────────────────────────────


def kis_listing_date(row: Mapping[str, Any]) -> tuple[date | None, str]:
    """``CTPF1002R`` 한 행 → (KRX 창의 시작일, 사유). 보드 이전(폐지 뒤 7일 안 다른 보드 상장)은 이어 본다."""
    spans: list[tuple[date, date | None]] = []
    for listed_field, abolished_field in KIS_BOARDS:
        listed = parse_ymd(as_text(row.get(listed_field)))
        if listed is not None:
            spans.append((listed, parse_ymd(as_text(row.get(abolished_field)))))
    if not spans:
        return None, "상장일 칸(scts_mket_lstg_dt·kosdaq_mket_lstg_dt)이 비었다"
    spans.sort()
    if spans[-1][1] is not None:
        return None, "모든 보드에 폐지일이 있다 — 지금 상장된 창이 아니다"
    start = spans[-1][0]
    # 마지막(현재) 보드에서 거슬러 — 앞 보드의 폐지일이 다음 상장 직전이면 이어진 창.
    for (listed, abolished), (next_listed, _next_abolished) in zip(
        reversed(spans[:-1]), reversed(spans[1:]), strict=True
    ):
        if abolished is None or not (
            next_listed - TRANSFER_GAP <= abolished <= next_listed + TRANSFER_GAP
        ):
            break
        start = listed
    return start, ""


def fetch_kis(
    client: KisQuoteClient,
    symbols: Iterable[str],
    *,
    budget: CallBudget,
    now_ns: Callable[[], int] = time.time_ns,
) -> ListingDates:
    out = ListingDates(KIS_SOURCE_ID)
    failures = 0
    for symbol in symbols:
        if not budget.take():
            out.skip(symbol, f"호출 예산 {budget.limit}회 소진 — 이후 종목 미조회")
            break
        try:
            body = client.get(KIS_PATH, KIS_TR, {"PRDT_TYPE_CD": "300", "PDNO": symbol})
        except ProviderError as exc:
            failures += 1
            out.skip(symbol, f"조회 실패 — {exc}")
            if failures >= 5 and not out.rows:
                raise ProviderError(f"{KIS_TR}: 처음 {failures}종목 연속 실패 — {exc}") from exc
            continue
        received = int(now_ns())
        out.fetched_at_ns = max(out.fetched_at_ns, received)
        sha = hashlib.sha256(
            json.dumps(body, sort_keys=True, ensure_ascii=False).encode("utf-8")
        ).hexdigest()
        out.revisions.append(f"kis:{KIS_TR}:{symbol}:{sha[:16]}")
        block = body.get("output")
        row = block[0] if isinstance(block, list) and block else block
        if not isinstance(row, Mapping) or not row:
            out.skip(symbol, "응답 output 이 비었다")
            continue
        listed, reason = kis_listing_date(row)
        if listed is None:
            out.skip(symbol, reason)
            continue
        _put(out, symbol, listed, KIS_TR)
    if not out.rows:
        raise ProviderError(f"{KIS_TR}: 상장일 행 0")
    return out


def _put(out: ListingDates, symbol: str, listed: date, where: str) -> None:
    previous = out.rows.get(symbol)
    if previous is not None and previous != listed.isoformat():
        # 두 응답이 다른 날을 말하면 고르지 않는다.
        del out.rows[symbol]
        out.skip(symbol, f"{where}: 상장일이 응답마다 다르다({previous} · {listed.isoformat()})")
        return
    out.rows[symbol] = listed.isoformat()


#: 부트스트랩이 KRX venue 로 읽은 보드 이름(`stock_symbol::Venue::from_universe_code` 의 KRX 표기).
KRX_BOARDS = frozenset({"KRX", "KOSPI", "KOSDAQ", "KONEX"})


def universe_symbols(document: Mapping[str, Any]) -> list[str]:
    """``kis_sector_master.json`` 의 KRX 보드 보통주(``ST``) 단축코드 — 부트스트랩이 id 를 준 집합과 같은 규칙."""
    symbols: set[str] = set()
    for board, codes in (document.get("markets") or {}).items():
        if board.strip().upper() not in KRX_BOARDS:
            continue
        for code, columns in codes.items():
            if isinstance(columns, list) and len(columns) > 1 and columns[1] == "ST":
                symbols.add(code)
    return sorted(symbols)


#: The KIS master kinds the runner's KR universe holds — every KRX board share the D1 lake carries
#: (ETF·ETN are not in it). kr_status covers all of them: the STOCK-only targets left 46 traded names
#: (22 REIT · 3 infrastructure/investment funds · 10 KDR · 11 foreign shares) without a designation
#: reading, so the universe gate and A16 never decided them (readiness follow-up ②, lead 2026-10-11;
#: a 2026-10-11 dry-run returned all five status fields for each kind).
KR_STATUS_KINDS = ("STOCK", "REIT", "INFRA_FUND", "FUND", "FS", "DR")


def status_symbols(
    dictionary: Mapping[str, Any], kinds: tuple[str, ...] = KR_STATUS_KINDS
) -> list[str]:
    """``symbol_dictionary.json`` (``symbol_dictionary.v1``) KR rows of ``kinds`` on a KRX board — kr_status's
    targets beyond the ordinary shares of :func:`universe_symbols`. A dictionary whose KR section is not
    ``OK`` gives nothing (the caller reports it; it never guesses a list)."""
    market = (dictionary.get("markets") or {}).get("KR") or {}
    if market.get("status") != "OK":
        return []
    symbols: set[str] = set()
    for code, columns in (market.get("rows") or {}).items():
        if not isinstance(columns, list) or len(columns) < 4:
            continue
        board, kind = str(columns[2] or "").strip().upper(), columns[3]
        if board in KRX_BOARDS and kind in kinds:
            symbols.add(code)
    return sorted(symbols)


__all__ = [
    "DEFAULT_MAX_CALLS",
    "KIS_SOURCE_ID",
    "KIS_TR",
    "KRX_ENDPOINTS",
    "KRX_SOURCE_ID",
    "KR_STATUS_KINDS",
    "SCHEMA",
    "ListingDates",
    "fetch_kis",
    "fetch_krx",
    "kis_listing_date",
    "parse_ymd",
    "status_symbols",
    "universe_symbols",
]
