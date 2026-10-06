"""KRX 종목기본정보의 월초 표본 → ``kr_listing_history.v1`` (symbol master 상장폐지·과거 종목 편입의 신원 증거, DAT-17 IN-0086).

``stock-migrate symbols history`` 는 KR 일봉 보드(`backfill_krx_board.py`)의 등장 구간으로 과거 종목의 창을 만든다. 보드에는
단축코드만 있어서, 긴 공백 뒤 같은 코드가 다시 나타나면 같은 증권인지(재상장) 다른 증권인지(코드 재사용) 알 수 없고, 데이터
첫날부터 있던 종목의 실제 상장일과 증권 종류도 모른다. 이 모듈이 그 증거를 모은다:

* 원천 = KRX Open API 종목기본정보 ``sto/stk_isu_base_info``(유가증권) · ``sto/ksq_isu_base_info``(코스닥), 기준일(``basDd``)
  하나에 보드 전체(호출 둘). 공식 서비스 목록: "'10년01월04일 데이터부터 제공" — 기준일의 상장 종목 목록이다(2026-10-04 문서
  확인, **실호출 전**). 칸 = ``ISU_CD``(표준코드 = ISIN) · ``ISU_SRT_CD``(단축코드) · ``ISU_ABBRV``/``ISU_NM``(종목명) ·
  ``LIST_DD``(상장일) · ``SECUGRP_NM``(증권구분: 주권 · 외국주권 · 부동산투자회사 · …) · ``KIND_STKCERT_TP_NM``(주식종류) —
  명세 표기 이름이고 실응답 대조 전이다(`listing_dates.py` 와 같은 상태).
* 표본 = 달마다 첫 거래일(2010-01 ~ 마지막 마감 달) ≈ 200 기준일 × 2 호출. 한 달 안에 상장했다 폐지된 증권은 표본에 없을 수
  있다 — 그 구간은 신원 미상(id 는 보드 등장으로 따로 생긴다, 합치지 않는다).
* 갱신(``ListingHistory.from_document``): 지난 문서를 그대로 되살려 새 기준일만 더한다 — 이미 받은 달을 다시 부르지 않는다.
  가장 이른 표본의 ISIN 집합은 처음 표본이 그 날인 행들이다(정확함), 그 사이 표본별 집합은 되살리지 않는다(쓰는 곳 없음).
* 기준일이 무시되는 응답(가장 이른 표본과 가장 늦은 표본의 ISIN 집합이 같음)은 실패다 — 오늘 목록을 과거 표본으로 쓰면 상장폐지
  종목이 하나도 없는 "이력"이 된다.

문서 = (ISIN, 단축코드) 짝마다 한 행: 이름(마지막 표본) · 보드(본 적 있는 모든 보드) · 상장일(가장 이른 값 — 코스닥 → 유가증권
이전 종목은 이전 보드의 상장일이 남는다) · 증권구분·주식종류(마지막 표본) · 처음·마지막 표본 날짜 · 본 표본 수. 판단 권한 0 —
영구 id 를 만들지 않는다(그것은 master 의 일).
"""

from __future__ import annotations

import hashlib
import json
import time
from collections.abc import Callable, Iterable
from dataclasses import dataclass, field
from datetime import UTC, date, datetime
from typing import Any

import httpx

from ..base import ProviderError, as_text
from .krx_daily import DEFAULT_TIMEOUT_S, ROWS_KEY, fetch_block
from .listing_dates import parse_ymd

SCHEMA = "kr_listing_history.v1"
SOURCE_ID = "krx_openapi:isu_base_info"
#: (엔드포인트, 보드) — 한 기준일 = 호출 둘.
ENDPOINTS: tuple[tuple[str, str], ...] = (
    ("sto/stk_isu_base_info", "KOSPI"),
    ("sto/ksq_isu_base_info", "KOSDAQ"),
)
ISIN_FIELD = "ISU_CD"
SHORT_FIELD = "ISU_SRT_CD"
NAME_FIELDS = ("ISU_ABBRV", "ISU_NM")
LIST_FIELD = "LIST_DD"
GROUP_FIELD = "SECUGRP_NM"
KIND_FIELD = "KIND_STKCERT_TP_NM"


def is_kr_isin(text: str) -> bool:
    """``KR`` 로 시작하는 12자 영숫자."""
    return len(text) == 12 and text.startswith("KR") and text.isalnum() and text.isascii()


def short_code(row: dict[str, Any]) -> str | None:
    """단축코드 6자(``A005930`` 표기면 앞 ``A`` 를 뗀다)."""
    text = as_text(row.get(SHORT_FIELD))
    if len(text) == 7 and text[0] == "A":
        text = text[1:]
    return text if len(text) == 6 and text.isalnum() and text.isascii() else None


@dataclass
class _Pair:
    isin: str
    symbol: str
    name: str = ""
    boards: set[str] = field(default_factory=set)
    list_date: date | None = None
    group: str | None = None
    kind: str | None = None
    first: date | None = None
    last: date | None = None
    seen: int = 0


@dataclass
class ListingHistory:
    """표본을 모아 문서를 만든다."""

    snapshots: list[date] = field(default_factory=list)
    pairs: dict[tuple[str, str], _Pair] = field(default_factory=dict)
    isins_by_snapshot: dict[date, set[str]] = field(default_factory=dict)
    skipped: list[dict[str, str]] = field(default_factory=list)
    revisions: list[str] = field(default_factory=list)
    fetched_at_ns: int = 0

    @classmethod
    def from_document(cls, doc: Any) -> ListingHistory:
        """``document()`` 가 쓴 문서 → 같은 상태(갱신의 출발점). 문서가 아니면 ``ValueError``."""
        if not isinstance(doc, dict) or doc.get("schema_version") != SCHEMA:
            raise ValueError(f"{SCHEMA} 문서가 아니다")
        out = cls()
        try:
            out.snapshots = [date.fromisoformat(s) for s in doc["snapshots"]]
            for o in doc["observations"]:
                pair = _Pair(
                    o["isin"],
                    o["symbol"],
                    name=o["name"],
                    boards=set(o["boards"]),
                    list_date=date.fromisoformat(o["list_date"]) if o["list_date"] else None,
                    group=o["security_group"],
                    kind=o["share_kind"],
                    first=date.fromisoformat(o["first_snapshot"]),
                    last=date.fromisoformat(o["last_snapshot"]),
                    seen=int(o["snapshots_seen"]),
                )
                out.pairs[(pair.isin, pair.symbol)] = pair
            out.skipped = [{"key": s["key"], "reason": s["reason"]} for s in doc["skipped"]]
            out.revisions = list(doc["source_revisions"])
            out.fetched_at_ns = int(
                datetime.fromisoformat(doc["fetched_at_utc"]).timestamp() * 1_000_000_000
            )
        except (KeyError, TypeError) as exc:
            raise ValueError(f"{SCHEMA} 칸이 형식 밖: {exc!r}") from exc
        if out.snapshots:
            earliest = min(out.snapshots)
            out.isins_by_snapshot[earliest] = {
                p.isin for p in out.pairs.values() if p.first == earliest
            }
        return out

    def skip(self, key: str, reason: str) -> None:
        self.skipped.append({"key": key, "reason": reason})

    def add(self, base: date, board: str, rows: Iterable[dict[str, Any]]) -> int:
        """한 보드·한 기준일의 행. 반환 = 받아들인 행 수."""
        taken = 0
        isins = self.isins_by_snapshot.setdefault(base, set())
        for row in rows:
            isin = as_text(row.get(ISIN_FIELD))
            symbol = short_code(row)
            if not is_kr_isin(isin) or symbol is None:
                self.skip(f"{base}:{board}:{isin or '?'}", "표준코드(ISIN)·단축코드 칸이 형식 밖")
                continue
            pair = self.pairs.setdefault((isin, symbol), _Pair(isin, symbol))
            name = next((as_text(row.get(f)) for f in NAME_FIELDS if as_text(row.get(f))), "")
            if pair.last is None or base >= pair.last:
                pair.name = name or pair.name
                pair.group = as_text(row.get(GROUP_FIELD)) or pair.group
                pair.kind = as_text(row.get(KIND_FIELD)) or pair.kind
            listed = parse_ymd(as_text(row.get(LIST_FIELD)))
            if listed is not None and (pair.list_date is None or listed < pair.list_date):
                pair.list_date = listed
            pair.boards.add(board)
            pair.first = base if pair.first is None or base < pair.first else pair.first
            pair.last = base if pair.last is None or base > pair.last else pair.last
            pair.seen += 1
            isins.add(isin)
            taken += 1
        return taken

    def check(self) -> None:
        """기준일이 무시되는 원천을 이력으로 쓰지 않는다."""
        dated = sorted(self.isins_by_snapshot)
        if (
            len(dated) >= 2
            and self.isins_by_snapshot[dated[0]] == self.isins_by_snapshot[dated[-1]]
        ):
            raise ProviderError(
                f"종목기본정보: {dated[0]} 와 {dated[-1]} 의 ISIN 집합이 같다 — 기준일이 무시되는 응답(오늘 목록)을 "
                "과거 표본으로 쓰지 않는다"
            )

    def document(self, market: str = "KR") -> dict[str, Any]:
        observations = [
            {
                "isin": p.isin,
                "symbol": p.symbol,
                "name": p.name,
                "boards": sorted(p.boards),
                "list_date": p.list_date.isoformat() if p.list_date else None,
                "security_group": p.group,
                "share_kind": p.kind,
                "first_snapshot": p.first.isoformat() if p.first else None,
                "last_snapshot": p.last.isoformat() if p.last else None,
                "snapshots_seen": p.seen,
            }
            for p in sorted(self.pairs.values(), key=lambda p: (p.symbol, p.isin))
        ]
        snapshots = sorted(d.isoformat() for d in self.snapshots)
        digest = hashlib.sha256(
            json.dumps(
                {"s": snapshots, "o": observations}, sort_keys=True, ensure_ascii=False
            ).encode("utf-8")
        ).hexdigest()[:16]
        fetched = datetime.fromtimestamp(self.fetched_at_ns / 1_000_000_000, UTC)
        return {
            "schema_version": SCHEMA,
            "market": market,
            "source_id": SOURCE_ID,
            "source_revision": f"{fetched.date().isoformat()}:{digest}",
            "fetched_at_utc": fetched.isoformat(),
            "snapshots": snapshots,
            "observations": observations,
            "skipped": sorted(self.skipped, key=lambda s: (s["key"], s["reason"])),
            "source_revisions": sorted(set(self.revisions)),
        }


class EmptyBoard(ProviderError):
    """한 보드가 0행 — 휴장·미발행·미신청. KRX 는 한 거래일의 종목기본정보를 다음 날 아침에 낸다(2026-10-06 18:30
    실측: 그날 기준일 0행) — 가장 최근 마감일의 0행은 "아직 안 냄"일 수 있다(판단은 호출하는 쪽)."""


def fetch_snapshot(
    history: ListingHistory,
    client: httpx.Client,
    api_key: str,
    base: date,
    *,
    now_ns: Callable[[], int] = time.time_ns,
    timeout_s: float = DEFAULT_TIMEOUT_S,
) -> int:
    """한 기준일의 두 보드. 두 보드를 모두 받아야 표본이다(한쪽만이면 그 날 표본 없음 — 부재로 읽히면 안 된다).
    0행 보드 = 실패(휴장·미발행·미신청을 빈 결과로 숨기지 않는다)."""
    bas_dd = base.strftime("%Y%m%d")
    blocks = []
    for endpoint, board in ENDPOINTS:
        payload = fetch_block(
            client, api_key, endpoint, {"basDd": bas_dd}, timeout_s=timeout_s, now_ns=now_ns
        )
        if not payload.body[ROWS_KEY]:
            raise EmptyBoard(f"{endpoint} {bas_dd}: 0행 — 휴장·미발행·미신청")
        blocks.append((endpoint, board, payload))
    taken = 0
    for endpoint, board, payload in blocks:
        history.revisions.append(f"krx_openapi:{bas_dd}:{endpoint}:{payload.sha256}")
        history.fetched_at_ns = max(history.fetched_at_ns, payload.fetched_at_ns)
        taken += history.add(base, board, payload.body[ROWS_KEY])
    history.snapshots.append(base)
    return taken


__all__ = [
    "ENDPOINTS",
    "SCHEMA",
    "SOURCE_ID",
    "EmptyBoard",
    "ListingHistory",
    "fetch_snapshot",
    "is_kr_isin",
    "short_code",
]
