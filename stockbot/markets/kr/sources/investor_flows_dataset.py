"""종목 분석의 일별 투자자 수급 = 정본 ``investor_flows`` 데이터셋(DAT-29 ②, `plan/DAT.md`).

KIS 를 부르지 않는다 — 정기 수집(18:40, ``scripts/ops/ingest_investor_flows.py``)이 쓴 canonical lake 를
``stockcore.investor_flows_window`` 로 분석 기준 시각(``pit_cutoff``)에 LIVE 로 읽는다(행 = 적재 + 15 분부터 보임).

* 세션 = 분석이 이미 확정한 완료 일봉의 날짜(호출자가 넘긴다) — 정지일은 봉이 없어 묻지 않는다.
* 칸: 행 → 그 값 · ``NO_TRADE``(세션을 덮은 수집이 그 달 이 종목을 추적했는데 행이 없음) → 14군 순매수 0 ·
  모름(``None`` — 적재 전이거나 묻지 않은 수집) → 0 이 아니다. 시계열 = 가장 최근 아는 세션부터 거슬러 끊기지
  않는 구간. 한 군 칸이 비면(원천 빈 칸) 거기서 끊는다.
* 단위: 수량 = 주, 금액 = 원(``KRW`` — 원천 백만원 × 10⁶). ``close``·``volume``·``trade_value`` 는 데이터셋 밖이라
  비운다(분석 일봉은 수정주가라 원 수량 수급과 기준이 섞인다).
"""

from __future__ import annotations

import hashlib
from collections.abc import Callable, Sequence
from pathlib import Path
from typing import Any

from stockbot.shared.contracts.company_analysis import (
    INVESTOR_FLOW_METRIC_FIELDS,
    InvestorFlowRow,
)

SOURCE = "investor_flows"
#: 분석 계약의 14군(데이터셋 15군 중 ``other`` 를 뺀 것) — 계약 필드 이름에서 유도한다.
FLOW_GROUPS: tuple[str, ...] = tuple(
    name.removesuffix("_net_qty")
    for name in INVESTOR_FLOW_METRIC_FIELDS
    if name.endswith("_net_qty")
)

WindowFn = Callable[..., dict[str, Any]]


def stockcore_window() -> WindowFn:
    """설치된 stockcore 의 ``investor_flows_window`` — 없으면(구 wheel) ``RuntimeError``."""
    import stockcore

    window = getattr(stockcore, "investor_flows_window", None)
    if window is None:
        raise RuntimeError("설치된 stockcore 에 investor_flows_window 가 없다(wheel 재설치 필요)")
    return window


def read_series_window(
    lake_root: str | Path,
    symbol: str,
    sessions: Sequence[str],
    cutoff_ns: int,
    *,
    window_fn: WindowFn | None = None,
) -> dict[str, Any]:
    """``sessions``(YYYY-MM-DD 오름차순)의 ``symbol`` 한 종목 LIVE 창."""
    fn = window_fn or stockcore_window()
    return fn(
        str(lake_root),
        list(sessions),
        cutoff_ns,
        tickers=[symbol],
        mode="LIVE",
        groups=list(FLOW_GROUPS),
    )


def _row(session: str, cell: Any) -> InvestorFlowRow | None:
    """칸 하나 → 행(``NO_TRADE`` = 14군 0). 한 군이라도 원천 칸이 비면 ``None``(구간을 끊는다)."""
    if cell == "NO_TRADE":
        return InvestorFlowRow(date=session, **dict.fromkeys(INVESTOR_FLOW_METRIC_FIELDS, 0.0))
    groups = cell["groups"]
    values: dict[str, float] = {}
    for group in FLOW_GROUPS:
        g = groups.get(group) or {}
        qty, value = g.get("net_qty"), g.get("net_value")
        if qty is None or value is None:
            return None
        values[f"{group}_net_qty"] = float(qty)
        values[f"{group}_net_value"] = float(value)
    return InvestorFlowRow(date=session, **values)


def series_rows(
    window: dict[str, Any], symbol: str
) -> tuple[tuple[InvestorFlowRow, ...], str | None]:
    """창 → (가장 최근 아는 세션부터 끊기지 않는 행들, 판본). 아는 세션이 없으면 ``((), None)``.

    판본 = 그 행들의 ``flow_id``(거래 없음은 ``NO_TRADE:<세션>``)를 이은 sha256 앞 24자 — 같은 행이면 같다.
    """
    sessions: list[str] = list(window["sessions"])
    cells = window["cells"].get(symbol) or [None] * len(sessions)
    known = [i for i, cell in enumerate(cells) if cell is not None]
    if not known:
        return (), None
    rows: list[InvestorFlowRow] = []
    ids: list[str] = []
    for i in range(known[-1], -1, -1):
        cell = cells[i]
        if cell is None:
            break
        row = _row(sessions[i], cell)
        if row is None:
            break
        rows.append(row)
        ids.append(f"NO_TRADE:{sessions[i]}" if cell == "NO_TRADE" else str(cell["flow_id"]))
    if not rows:
        return (), None
    rows.reverse()
    ids.reverse()
    digest = hashlib.sha256("|".join(ids).encode()).hexdigest()[:24]
    return tuple(rows), f"{SOURCE}_{digest}"


__all__ = [
    "FLOW_GROUPS",
    "SOURCE",
    "read_series_window",
    "series_rows",
    "stockcore_window",
]
