"""SEC fails-to-deliver balances — the company analysis's ``us_research.fails_to_deliver`` component and
the ticker → CUSIP link its 13F section uses.

Read from the analysis lake's ``sec_ftd_balances.v1`` through ``stockcore.sec_ftd_symbol`` (Rust
``stock_analysis::sec_ftd::symbol_balances``): the half-month files available by the analysis cutoff
(each file's ``Last-Modified``, else its receipt) and, in them, the settlements before the cutoff's UTC day
(the legacy index refused its whole generation when it was built after the cutoff and read every row of one
built before). The Rust producer ``stock-filings sec-ftd`` keeps the lake current; the legacy SQLite index
(``data/observe/sec_ftd``, last file ``cnsfails202608b`` read by hand on 2026-09-16 with
``scripts/ingest_sec_ftd.py``) is no longer read.
"""
from __future__ import annotations

import json
from dataclasses import dataclass
from datetime import UTC, datetime
from pathlib import Path
from typing import Any

from stockbot.markets.us.sources.sec_13f import cutoff_ns
from stockbot.shared.contracts.us_research import (
    UsResearchComponent,
    UsResearchMetric,
    UsResearchRecord,
)

_SOURCE_PAGE = "https://www.sec.gov/data-research/sec-markets-data/fails-deliver-data"
#: The look-back of the ticker → CUSIP link, and the balances a component lists.
_LOOKBACK_DAYS = 365
_LIMIT = 24
_MEMO = 16


@dataclass(frozen=True)
class SecFtdCusip:
    """The CUSIP the SEC fails-to-deliver file printed beside a ticker (its latest row before the
    cutoff) — a symbol-specific CUSIP source that needs no 13D/G filing."""

    cusip: str
    settlement_date: str
    #: The lake read's revision (``sec_ftd:<digest>`` of the visible half-month files).
    generation: str
    #: Other CUSIPs the same ticker carried inside the look-back (a reverse split or a holding-company
    #: reorganisation issues a new CUSIP; the latest row is the security trading under the ticker).
    earlier_cusips: tuple[str, ...] = ()


def _price(value: Any) -> float | None:
    if not isinstance(value, dict) or value.get("raw") is None:
        return None
    return int(value["raw"]) / (10 ** int(value.get("scale") or 0))


class SecFtdCacheClient:
    """Fails-to-deliver balances from the analysis lake ``analysis_root`` (``…/lake/analysis``)."""

    def __init__(self, analysis_root: Path) -> None:
        self.analysis_root = Path(analysis_root).resolve()
        self._memo: dict[tuple[str, str, int, int], dict[str, Any]] = {}

    def _read(self, symbol: str, pit_cutoff: str, lookback_days: int, limit: int) -> dict[str, Any]:
        key = (symbol.strip().upper(), pit_cutoff, int(lookback_days), int(limit))
        if key in self._memo:
            return self._memo[key]
        import stockcore

        if not hasattr(stockcore, "sec_ftd_symbol"):
            raise RuntimeError(
                "설치된 stockcore 에 sec_ftd_symbol 바인딩이 없음 — rust/stock-py 를 다시 설치해야 한다"
            )
        text = stockcore.sec_ftd_symbol(
            str(self.analysis_root), key[0], cutoff_ns(pit_cutoff), key[2], key[3],
        )
        if text is None:
            raise FileNotFoundError(
                "SEC FTD: 이 시점까지 공개된 반월 파일이 lake 에 없음 (sec_ftd_balances.v1 — stock-filings sec-ftd)"
            )
        answer = json.loads(text)
        if len(self._memo) >= _MEMO:
            self._memo.pop(next(iter(self._memo)))
        self._memo[key] = answer
        return answer

    def cusip_for(
        self, symbol: str, *, pit_cutoff: str, lookback_days: int = _LOOKBACK_DAYS
    ) -> SecFtdCusip | None:
        """The ticker's CUSIP from its latest FTD row settled before the cutoff (within
        ``lookback_days``), or ``None`` when the ticker has no row there."""
        answer = self._read(symbol, pit_cutoff, lookback_days, _LIMIT)
        link = answer.get("cusip")
        if not isinstance(link, dict) or not link.get("cusip"):
            return None
        return SecFtdCusip(
            cusip=str(link["cusip"]), settlement_date=str(link.get("settlement_date") or ""),
            generation=str(answer.get("revision") or ""),
            earlier_cusips=tuple(str(c) for c in link.get("earlier_cusips") or ()),
        )

    def fetch_component(self, symbol: str, *, pit_cutoff: str, limit: int = _LIMIT) -> UsResearchComponent:
        answer = self._read(symbol, pit_cutoff, _LOOKBACK_DAYS, limit)
        ticker = symbol.strip().upper()
        records = []
        for row in answer.get("rows") or ():
            if not isinstance(row, dict):
                continue
            settlement, cusip = str(row.get("settlement_date")), str(row.get("cusip"))
            price = _price(row.get("price"))
            records.append(UsResearchRecord(
                record_id=f"ftd:{ticker}:{settlement}:{cusip}", kind="FTD_BALANCE",
                title=f"{ticker} 미결제 인도 잔고", period=settlement,
                source_url=_SOURCE_PAGE,
                metrics=tuple(metric for metric in (
                    UsResearchMetric("quantity", "미결제 수량", int(row.get("quantity") or 0), "shares"),
                    UsResearchMetric("price", "전일 종가", price, "USD") if price is not None else None,
                    UsResearchMetric("cusip", "CUSIP", cusip),
                ) if metric is not None),
                note="SEC/NSCC 일별 누적 잔고이며 신규 실패량·공매도 원인·불법 공매 증거가 아닙니다.",
            ))
        as_of_ns = int(answer.get("as_of_ns") or 0)
        return UsResearchComponent(
            key="fails_to_deliver", label="인도 실패 잔고", source="SEC Fails-to-Deliver",
            cadence="semi-monthly publication / daily balances", health="LIVE",
            as_of=datetime.fromtimestamp(as_of_ns / 1_000_000_000, tz=UTC).isoformat(),
            revision=str(answer.get("revision") or ""),
            records=tuple(records),
            blank_reason=(
                None if records
                else f"해당 심볼의 최근 FTD 행이 없습니다(최신 반월 {answer.get('latest_half')})."
            ),
            coverage=1.0 if records else 0.0,
        )


__all__ = ["SecFtdCacheClient", "SecFtdCusip"]
