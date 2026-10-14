"""Registered funds' public holdings of a US stock (SEC Form N-PORT) — the company analysis's
``fund_holdings`` research component.

Read from the canonical lake's ``nport_contributions.v1`` through ``stockcore.nport_stock_holders``
(Rust ``stock_analysis::nport_models::load_stock_holders``): as of the analysis's PIT cutoff, each
fund's latest live report (an amendment replaces its original) against the fund's own previous
report, the stake in the shares outstanding the analysis lake states, the lag and the data sets the
lake lacks parts of. The Rust N-PORT producer (``stock-filings sec-nport``) keeps the lake current;
the legacy SQLite index of one bulk data set (``data/observe/sec_nport``, last built 2026-08-13 from
2026q2 and frozen since — ``scripts/ingest_sec_nport.py`` was manual) is no longer read.
"""
from __future__ import annotations

import json
from datetime import UTC, datetime
from pathlib import Path
from typing import Any

from stockbot.shared.contracts.us_research import (
    UsResearchComponent,
    UsResearchMetric,
    UsResearchRecord,
)

_SOURCE_PAGE = "https://www.sec.gov/data-research/sec-markets-data/form-n-port-data-sets"
_KEY = "fund_holdings"
_LABEL = "등록펀드 공개 보유"
_SOURCE = "SEC Form N-PORT"
_CADENCE = "monthly holdings / quarterly bulk publication"
#: Funds the reader returns (the summary counts every fund); the component keeps ``limit`` of them.
_READ_FUNDS = 100
_STATUS_WORDS = {
    "NEW": "신규", "ADDED": "증가", "CUT": "감소", "UNCHANGED": "유지", "FIRST_SEEN": "첫 보고",
}
_NOTE = (
    "SEC N-PORT 등록 펀드·ETF 의 분기 셋째 달 공개 보유(펀드마다 자기 직전 보고 대비)이며 기관 순매수·매도 "
    "유량이나 전체 기관 보유 원장이 아닙니다."
)


def _exact(value: Any) -> float | None:
    """``{"raw", "scale", "n"}`` (``raw`` a number or an integer string) → its value."""
    if not isinstance(value, dict) or value.get("raw") is None:
        return None
    return int(str(value["raw"])) / (10 ** int(value.get("scale") or 0))


def _measured(value: Any) -> float | None:
    """``{"value": x}`` → x; ``{"missing", "detail"}`` → ``None``."""
    if isinstance(value, dict) and isinstance(value.get("value"), (int, float)):
        return float(value["value"])
    return None


def _iso_ns(ns: int) -> str:
    return datetime.fromtimestamp(ns / 1_000_000_000, tz=UTC).isoformat()


def _component(health: str, *, as_of: str | None = None, revision: str | None = None,
               records: tuple[UsResearchRecord, ...] = (), blank_reason: str | None = None,
               coverage: float | None = None) -> UsResearchComponent:
    return UsResearchComponent(
        key=_KEY, label=_LABEL, source=_SOURCE, cadence=_CADENCE, health=health, as_of=as_of,
        revision=revision, records=records, blank_reason=blank_reason, coverage=coverage,
    )


def component_of(
    holders: dict[str, Any], *, limit: int = 20, as_of_fallback: str | None = None,
) -> UsResearchComponent:
    """The component of a ``ui.nport_stock_holders.v1`` answer: the ``limit`` largest current
    positions by value, each with its report and filing dates, its change against the fund's own
    previous report and its stake; the lag and the data sets the lake lacks parts of in the note.
    ``as_of_fallback`` (the analysis's cutoff) dates an answer with no current position."""
    lag = str(holders.get("lag") or "")
    gaps = [str(g.get("data_set")) for g in holders.get("coverage_gaps") or [] if isinstance(g, dict)]
    gap_note = (
        f" 기여 원장에 아직 없는 데이터셋 {', '.join(gaps)} — 그 분기 끝 이전 보고일은 그 펀드들이 빠질 수 있음."
        if gaps else ""
    )
    summary = holders.get("summary") or {}
    latest_ns = int(summary.get("latest_available_at_ns") or 0)
    report_dates = summary.get("report_dates")
    held = [fund for fund in holders.get("funds") or [] if isinstance(fund, dict) and fund.get("current")]
    if not held and not report_dates and not holders.get("by_report_month"):
        return _component(
            "OFFLINE",
            blank_reason=f"{lag}{gap_note} (nport_contributions.v1 — stock-filings sec-nport)",
        )
    held.sort(key=lambda fund: -(_exact(fund["current"].get("value_usd")) or 0.0))
    records = []
    for fund in held[:limit]:
        now = fund["current"]
        status = str(fund.get("status") or "")
        metrics = [
            UsResearchMetric("balance", "보고 수량", value, "shares")
            for value in [_exact(now.get("shares"))] if value is not None
        ] + [
            UsResearchMetric("value_usd", "보고 가치", value, "USD")
            for value in [_exact(now.get("value_usd"))] if value is not None
        ] + [
            UsResearchMetric("portfolio_pct", "펀드 내 비중", value * 100, "%")
            for value in [_measured(fund.get("weight_in_fund"))] if value is not None
        ] + [
            UsResearchMetric("stake_pct", "발행주식 대비", value * 100, "%")
            for value in [_measured(fund.get("pct_of_outstanding"))] if value is not None
        ] + [
            UsResearchMetric("shares_change", "직전 보고 대비 수량", value, "shares")
            for value in [_exact(fund.get("shares_change"))] if value is not None
        ] + [
            UsResearchMetric("change", "직전 보고 대비", _STATUS_WORDS.get(status, status)),
            UsResearchMetric("match_basis", "연결 기준", "INSTRUMENT_ID"),
        ] + [
            UsResearchMetric("filed_date", "제출일", str(now["filing_date"]))
            for _ in [0] if now.get("filing_date")
        ] + [
            UsResearchMetric("fund_ticker", "펀드 티커", str(fund["ticker"]))
            for _ in [0] if fund.get("ticker")
        ]
        records.append(UsResearchRecord(
            record_id=f"nport:{now['accession']}:{fund['holder_key']}",
            kind="REGISTERED_FUND_HOLDING",
            title=str(fund.get("holder_name") or fund["holder_key"]),
            period=str(now["report_date"]),
            source_url=_SOURCE_PAGE,
            metrics=tuple(metrics),
            note=f"{_NOTE} {lag}{gap_note}".strip(),
        ))
    latest_report = (report_dates or {}).get("to") or ""
    as_of = _iso_ns(latest_ns) if latest_ns else as_of_fallback
    if as_of is None:
        return _component("OFFLINE", blank_reason=f"{lag}{gap_note}")
    return _component(
        "LIVE",
        as_of=as_of,
        revision=f"nport_contributions:{latest_report}@{latest_ns}",
        records=tuple(records),
        blank_reason=None if records else f"공개된 N-PORT 보고에 이 종목 보유 없음 — {lag}{gap_note}",
        coverage=None if gaps else 1.0,
    )


class NportHoldersClient:
    """``fund_holdings`` from the lakes below ``data_root`` (``lake/canonical`` · ``lake/analysis``)."""

    def __init__(self, canonical_root: Path, analysis_root: Path) -> None:
        self.canonical_root = Path(canonical_root).resolve()
        self.analysis_root = Path(analysis_root).resolve()

    def fetch_component(self, symbol: str, *, pit_cutoff: str, limit: int = 20) -> UsResearchComponent:
        import stockcore

        if not hasattr(stockcore, "nport_stock_holders"):
            raise RuntimeError("설치된 stockcore 에 nport_stock_holders 바인딩이 없음 — rust/stock-py 를 다시 설치해야 한다")
        cutoff = datetime.fromisoformat(pit_cutoff.replace("Z", "+00:00")).astimezone(UTC)
        as_of_ns = int(cutoff.timestamp() * 1_000_000_000)
        ticker = symbol.strip().upper()
        text = stockcore.nport_stock_holders(
            str(self.canonical_root), str(self.analysis_root), ticker, as_of_ns, _READ_FUNDS,
        )
        if text is None:
            return _component(
                "UNSUPPORTED",
                blank_reason=f"미장 심볼 마스터가 {pit_cutoff} 시점의 {ticker} 를 모름 — N-PORT 보유를 연결할 수 없음",
            )
        return component_of(json.loads(text), limit=limit, as_of_fallback=cutoff.isoformat())


__all__ = ["NportHoldersClient", "component_of"]
