"""FnGuide FnSpace paid aggregate consensus adapter.

Official contract: ``/Api/Consensus1Api`` with daily items E610100 (opinion score),
E612500 (adjusted target), E610500/E610560 (participating broker counts).  The API is
aggregate-only, so this adapter never fabricates per-broker opinions.
"""
from __future__ import annotations

from collections.abc import Callable
from dataclasses import dataclass
from typing import Any

import httpx

_URL = "https://www.fnspace.com/Api/Consensus1Api"
_ITEMS = "E610100,E612500,E610500,E610560"

FetchFn = Callable[[str, dict[str, str]], dict[str, Any]]


class FnSpaceConsensusError(RuntimeError):
    """The paid API failed or returned a response outside its published contract."""


@dataclass(frozen=True)
class FnSpaceConsensusPoint:
    date: str
    opinion_score: float | None
    target_price_krw: float | None
    opinion_firm_count: int | None
    target_firm_count: int | None


def _number(value: object) -> float | None:
    if value is None or value == "":
        return None
    if isinstance(value, bool):
        return None
    try:
        return float(value)
    except (TypeError, ValueError):
        return None


def _count(value: object) -> int | None:
    number = _number(value)
    if number is None or number < 0 or not number.is_integer():
        return None
    return int(number)


def parse_fnspace_consensus(raw: object) -> tuple[FnSpaceConsensusPoint, ...]:
    if not isinstance(raw, dict):
        raise FnSpaceConsensusError("FnSpace response must be an object")
    if str(raw.get("success", "")).lower() != "true":
        code = str(raw.get("errcd") or "unknown")
        message = str(raw.get("errmsg") or "request failed")
        raise FnSpaceConsensusError(f"FnSpace error {code}: {message}"[:240])
    dataset = raw.get("dataset")
    if not isinstance(dataset, list):
        raise FnSpaceConsensusError("FnSpace dataset must be an array")
    rows: list[FnSpaceConsensusPoint] = []
    for company in dataset:
        if not isinstance(company, dict) or not isinstance(company.get("DATA"), list):
            continue
        for item in company["DATA"]:
            if not isinstance(item, dict):
                continue
            date = str(item.get("DT") or "").strip()
            if len(date) == 8 and date.isdigit():
                date = f"{date[:4]}-{date[4:6]}-{date[6:]}"
            if len(date) != 10:
                continue
            target = _number(item.get("E612500"))
            rows.append(FnSpaceConsensusPoint(
                date=date,
                opinion_score=_number(item.get("E610100")),
                target_price_krw=target if target is not None and target > 0 else None,
                opinion_firm_count=_count(item.get("E610500")),
                target_firm_count=_count(item.get("E610560")),
            ))
    return tuple(sorted(rows, key=lambda item: item.date, reverse=True))


def fetch_fnspace_consensus(
    symbol: str,
    start_yyyymmdd: str,
    end_yyyymmdd: str,
    *,
    api_key: str,
    fetch_fn: FetchFn | None = None,
) -> tuple[FnSpaceConsensusPoint, ...]:
    params = {
        "key": api_key,
        "format": "json",
        "code": f"A{symbol}",
        "item": _ITEMS,
        "frdate": start_yyyymmdd,
        "todate": end_yyyymmdd,
    }
    if fetch_fn is None:
        try:
            response = httpx.get(_URL, params=params, timeout=15.0)
            response.raise_for_status()
            raw = response.json()
        except Exception as exc:
            raise FnSpaceConsensusError(f"FnSpace request failed: {type(exc).__name__}") from exc
    else:
        raw = fetch_fn(_URL, params)
    return parse_fnspace_consensus(raw)


__all__ = [
    "FnSpaceConsensusError", "FnSpaceConsensusPoint", "fetch_fnspace_consensus",
    "parse_fnspace_consensus",
]
