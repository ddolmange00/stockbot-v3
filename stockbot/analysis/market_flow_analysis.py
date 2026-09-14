"""Completed-session sector price/flow interpretation for the Stock Desk.

The upstream stores deliberately preserve KOSPI/KOSDAQ rows and native units.  This
projection is the single place that aggregates duplicate display labels and joins
them to sector relative strength.  It is deterministic context, never an order or
entry signal.
"""

from __future__ import annotations

import math
import re
from collections import defaultdict
from collections.abc import Mapping, Sequence
from typing import Any

MARKET_FLOW_ANALYSIS_SCHEMA = "market_flow_analysis.v1"


def _finite(value: Any) -> float | None:
    if value is None or isinstance(value, bool):
        return None
    try:
        number = float(value)
    except (TypeError, ValueError):
        return None
    return number if math.isfinite(number) else None


def _sector_key(value: Any) -> str:
    """Normalize punctuation/spacing only; never guess an industry alias."""
    return re.sub(r"[^0-9A-Za-z가-힣]", "", str(value or "")).casefold()


def _compact_money_million(value: float | None) -> str:
    if value is None:
        return "금액 미확인"
    sign = "+" if value > 0 else ""
    if abs(value) >= 1_000_000:
        return f"{sign}{value / 1_000_000:.2f}조원"
    if abs(value) >= 10_000:
        return f"{sign}{value / 100_000:.2f}천억원"
    return f"{sign}{value:,.0f}백만원"


def build_market_flow_analysis(
    sector_rs: Mapping[str, Any] | None,
    sector_flow: Mapping[str, Any] | None,
) -> dict[str, Any]:
    """Join sector return/RS with aggregated KOSPI+KOSDAQ investor flow rows."""
    rs = sector_rs if isinstance(sector_rs, Mapping) else {}
    flow = sector_flow if isinstance(sector_flow, Mapping) else {}
    rs_rows = [row for row in (rs.get("sectors") or []) if isinstance(row, Mapping)]
    flow_rows = [row for row in (flow.get("sectors") or []) if isinstance(row, Mapping)]

    def normalized_date(value: Any) -> str | None:
        raw = str(value or "").strip()
        if re.fullmatch(r"\d{8}", raw):
            return f"{raw[:4]}-{raw[4:6]}-{raw[6:]}"
        return raw if re.fullmatch(r"\d{4}-\d{2}-\d{2}", raw) else None

    price_date = normalized_date(rs.get("ref_date") or rs.get("asof"))
    flow_date = normalized_date(flow.get("data_date"))
    if price_date and flow_date and price_date != flow_date:
        return {
            "schema": MARKET_FLOW_ANALYSIS_SCHEMA,
            "status": "SOURCE_DATE_MISMATCH",
            "data_date": None,
            "price_date": price_date,
            "flow_date": flow_date,
            "source_unit": flow.get("source_unit"),
            "rows": [],
            "highlights": [],
            "headline": None,
            "blank_reason": (
                f"섹터 가격은 {price_date}, 투자자 수급은 {flow_date} 기준이라 "
                "같은 세션의 강세·괴리로 해석하지 않습니다."
            ),
            "authority": "CONTEXT_ONLY",
        }

    aggregates: dict[str, dict[str, Any]] = defaultdict(
        lambda: {
            "foreign_net": 0.0,
            "institution_net": 0.0,
            "total_net": 0.0,
            "source_rows": 0,
            "covered_count": 0,
            "symbol_count": 0,
            "coverage_parts": [],
            "labels": [],
        }
    )
    for row in flow_rows:
        key = _sector_key(row.get("sector"))
        if not key:
            continue
        agg = aggregates[key]
        label = str(row.get("sector") or "").strip()
        if label and label not in agg["labels"]:
            agg["labels"].append(label)
        for field in ("foreign_net", "institution_net", "total_net"):
            value = _finite(row.get(field))
            if value is not None:
                agg[field] += value
        for field in ("covered_count", "symbol_count"):
            value = row.get(field)
            if isinstance(value, int) and not isinstance(value, bool):
                agg[field] += max(0, value)
        coverage = _finite(row.get("coverage"))
        if coverage is not None:
            agg["coverage_parts"].append(coverage)
        agg["source_rows"] += 1

    positive_rank = sorted(
        aggregates,
        key=lambda key: float(aggregates[key]["total_net"]),
        reverse=True,
    )
    flow_rank_by_key = {key: index + 1 for index, key in enumerate(positive_rank)}

    rs_by_key = {_sector_key(row.get("sector")): row for row in rs_rows if _sector_key(row.get("sector"))}
    keys = list(dict.fromkeys([*_sector_key_list(rs_rows), *positive_rank]))
    rows: list[dict[str, Any]] = []
    for key in keys:
        rs_row = rs_by_key.get(key, {})
        agg = aggregates.get(key)
        total_net = float(agg["total_net"]) if agg else None
        is_leading = bool(rs_row.get("is_leading"))
        is_lagging = bool(rs_row.get("is_lagging"))
        flow_rank = flow_rank_by_key.get(key)
        strong_inflow = total_net is not None and total_net > 0 and flow_rank is not None and flow_rank <= 3
        if is_leading and strong_inflow:
            signal = "PRICE_FLOW_CONFIRMATION"
            direction = "강세 확인"
        elif is_leading and total_net is not None and total_net < 0:
            signal = "PRICE_UP_FLOW_DIVERGENCE"
            direction = "가격 강세·수급 이탈"
        elif strong_inflow and not is_leading:
            signal = "EARLY_FLOW_WATCH"
            direction = "선행 수급 관찰"
        elif is_lagging and total_net is not None and total_net > 0:
            signal = "LAGGING_WITH_INFLOW"
            direction = "낙폭·후행 유입 점검"
        else:
            signal = "NEUTRAL"
            direction = "중립"
        sector = str(rs_row.get("sector") or ((agg or {}).get("labels") or [key])[0])
        return_pct = _finite(rs_row.get("cap_weighted_return_pct"))
        interpretation = (
            f"{sector}는 가격 {return_pct:+.2f}%"
            if return_pct is not None else f"{sector}는 가격 등락 미확인"
        )
        if rs_row.get("rank") is not None:
            interpretation += f"(가격 {rs_row.get('rank')}위)"
        if total_net is not None:
            interpretation += f", 외국인+기관 합산 {_compact_money_million(total_net)}"
        interpretation += f"으로 {direction}입니다."
        rows.append({
            "sector": sector,
            "return_pct": return_pct,
            "rs_pct": _finite(rs_row.get("rs_pct")),
            "market_return_pct": _finite(rs_row.get("market_return_pct")),
            "price_rank": rs_row.get("rank"),
            "is_leading": is_leading,
            "is_lagging": is_lagging,
            "foreign_net": float(agg["foreign_net"]) if agg else None,
            "institution_net": float(agg["institution_net"]) if agg else None,
            "total_net": total_net,
            "flow_rank": flow_rank,
            "coverage": (
                (agg["covered_count"] / agg["symbol_count"])
                if agg and agg["symbol_count"]
                else None
            ),
            "source_rows": int(agg["source_rows"]) if agg else 0,
            "signal": signal,
            "direction": direction,
            "interpretation": interpretation,
        })
    rows.sort(
        key=lambda row: (
            0 if row["signal"] == "PRICE_FLOW_CONFIRMATION" else 1,
            int(row["price_rank"]) if isinstance(row["price_rank"], int) else 999,
            -float(row["total_net"] or 0),
        )
    )
    highlights = [row["interpretation"] for row in rows if row["signal"] != "NEUTRAL"][:5]
    return {
        "schema": MARKET_FLOW_ANALYSIS_SCHEMA,
        "status": "OBSERVED" if rows else "EMPTY",
        "data_date": flow_date or price_date,
        "price_date": price_date,
        "flow_date": flow_date,
        "source_unit": flow.get("source_unit"),
        "rows": rows,
        "highlights": highlights,
        "headline": highlights[0] if highlights else None,
        "blank_reason": None if rows else "결합할 섹터 가격·수급 행이 없습니다.",
        "authority": "CONTEXT_ONLY",
    }


def _sector_key_list(rows: Sequence[Mapping[str, Any]]) -> list[str]:
    return [key for row in rows if (key := _sector_key(row.get("sector")))]


__all__ = ["MARKET_FLOW_ANALYSIS_SCHEMA", "build_market_flow_analysis"]
