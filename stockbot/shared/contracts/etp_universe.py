"""``etp_universe.v1`` — 한 시장의 상장지수상품(ETF·ETN·ETP) 목록 문서 계약.

왜 별도 문서인가: 스캔 유니버스(``us_universe_master.json`` · ``kis_sector_master.json``)는 **보통주만**이다
(개별주 셋업 시스템 — ETP 래퍼 제외가 그 계약). 그런데 symbol master 에는 ETP 도 영구 id 가 있어야 한다 —
N-PORT 펀드→보유 간선·섹터 ETF 흐름 계층·Sampoq/market-trackers 노드가 SPY·QQQ·KODEX 를 가리킨다. 그래서
마스터 대상(이 문서)과 스캔 대상(보통주 문서)을 나눈다: 이 문서는 ``stock-migrate symbols bootstrap`` 만 읽고
(id 발급 + 종류 ``CLASSIFIED`` 기록), 스캔은 읽지 않는다.

모양(Rust ``stock-migrate`` ``symbols.rs`` ``EtpUniverse`` 가 ``deny_unknown_fields`` 로 읽는다 — 칸을 더하면
그쪽도 같이 바꾼다)::

    {"schema_version": "etp_universe.v1", "market": "US"|"KR", "source": str, "source_date": "YYYYMMDD",
     "filter_revision": str, "fetched_at_utc": RFC3339, "counts": {...},
     "symbols": [{"symbol", "name", "exchange", "instrument_class"}]}

``instrument_class`` 는 원천이 말하는 만큼만: KR = KIS 마스터 그룹 ``EF`` → ``ETF`` · ``EN`` → ``ETN``,
그리고 보통주도 상품 래퍼도 아닌 상장 회사형 증권 ``RT`` → ``REIT`` · ``IF`` → ``INFRA_FUND`` · ``DR`` → ``DR`` ·
``FS`` → ``FOREIGN_SHARE`` · ``MF`` → ``INVESTMENT_COMPANY``(2026-10-13 — symbol master 가 그 종류를 밝혀 배포
보고가 따로 셀 수 있게. 문서 이름은 그대로다),
US = NASDAQ 디렉터리 ``ETF = Y`` → ``ETP``(그 칸은 펀드와 노트를 나누지 않는다 — 이름으로 짐작하지 않는다).
``symbols`` 는 심볼 정렬(같은 원천 = 같은 바이트).
"""

from __future__ import annotations

from collections.abc import Iterable, Mapping
from datetime import datetime

SCHEMA = "etp_universe.v1"
#: 시장마다 이 문서에 실을 수 있는 종류(``STOCK`` 은 스캔 유니버스 문서의 몫이다).
MARKET_CLASSES: dict[str, frozenset[str]] = {
    "KR": frozenset({"ETF", "ETN", "REIT", "INFRA_FUND", "DR", "FOREIGN_SHARE", "INVESTMENT_COMPANY"}),
    "US": frozenset({"ETP"}),
}
#: 두 시장 합집합(이전 이름 호환).
CLASSES = frozenset().union(*MARKET_CLASSES.values())


def build_document(
    *,
    market: str,
    source: str,
    source_date: str,
    filter_revision: str,
    fetched_at: datetime,
    counts: Mapping[str, int],
    rows: Iterable[Mapping[str, str]],
) -> dict:
    """``etp_universe.v1`` 문서. 종류가 어휘 밖이거나 같은 심볼이 두 번이면 ValueError(조용히 고르지 않는다)."""
    if market not in ("KR", "US"):
        raise ValueError(f"market {market!r} 은 KR/US 가 아니다")
    if fetched_at.tzinfo is None:
        raise ValueError("fetched_at 은 시간대가 있어야 한다")
    symbols: dict[str, dict[str, str]] = {}
    for row in rows:
        symbol = str(row["symbol"])
        klass = str(row["instrument_class"])
        allowed = MARKET_CLASSES[market]
        if klass not in allowed:
            raise ValueError(f"{symbol}: {market} 종류 {klass!r} 는 {sorted(allowed)} 가 아니다")
        if not symbol or symbol != symbol.strip():
            raise ValueError(f"심볼 {symbol!r} 이 비었거나 공백을 품었다")
        if symbol in symbols:
            raise ValueError(f"{symbol}: 같은 심볼이 두 번")
        symbols[symbol] = {
            "symbol": symbol,
            "name": str(row["name"]),
            "exchange": str(row["exchange"]),
            "instrument_class": klass,
        }
    return {
        "schema_version": SCHEMA,
        "market": market,
        "source": source,
        "source_date": source_date,
        "filter_revision": filter_revision,
        "fetched_at_utc": fetched_at.isoformat(),
        "counts": dict(counts),
        "symbols": [symbols[key] for key in sorted(symbols)],
    }


__all__ = ["CLASSES", "MARKET_CLASSES", "SCHEMA", "build_document"]
