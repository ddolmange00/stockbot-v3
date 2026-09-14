"""verdict — forward window/eod → Verdict (Phase 1-B P0).

순수 판정. 임계값은 VerdictParams로 주입(매직넘버 금지).
verdict_source 우선순위: minute(시간버킷) > eod(보조) > UNKNOWN.
'놓침'은 forward 어느 윈도우든 missed 임계 도달이면 MISSED(기회는 한 번이면 충분).
"""
from __future__ import annotations

from stockbot.learning.measurement.reject_tracker.models import (
    ForwardWindow,
    RejectVerdict,
    Verdict,
    VerdictParams,
    VerdictSource,
)


def _decisive_excursion(windows: tuple[ForwardWindow, ...]) -> tuple[float, float] | None:
    """봉이 있는 윈도우들에서 (최대 upside, 최저 drawdown) 추출.

    봉 있는 윈도우가 하나도 없으면 None(분봉 부재 → minute 판정 불가).
    """
    populated = [w for w in windows if w.bar_count > 0]
    if not populated:
        return None
    max_up = max(w.max_upside_pct for w in populated)
    min_dd = min(w.max_drawdown_pct for w in populated)
    return (max_up, min_dd)


def decisive_upside(v: RejectVerdict) -> float | None:
    """판정 근거가 된 상승률(%) — 봉 있는 윈도우 max, 없으면 eod, 둘 다 없으면 None.

    baseline/report가 accept/reject 무관하게 'hit(기회 발생)'을 일관 판정하는 데 사용.
    """
    excursion = _decisive_excursion(v.windows)
    if excursion is not None:
        return excursion[0]
    return v.eod_max_upside_pct


def _classify(up: float, dd: float, params: VerdictParams, cost_pct: float | None = None) -> Verdict:
    if params.is_missed(up, cost_pct=cost_pct):  # net-of-cost — size-aware(cost_pct 주입) or flat
        return Verdict.MISSED_OPPORTUNITY
    # GOOD_REJECT은 의도적으로 GROSS 기준(비용 무관): "안 올랐고 떨어졌다"는 판정이라 왕복비용이
    # 의미 없다(잡았어야 할 upside가 아니라 안 잡길 잘한 downside). MISSED만 net = 잡았을 때 net
    # 으로 충분했나. 둘 사이 NEUTRAL band는 비용만큼 살짝 넓어짐(정직: 5.1% gross는 net 미달).
    if up <= params.good_upside_pct and dd <= params.good_drawdown_pct:
        return Verdict.GOOD_REJECT
    return Verdict.NEUTRAL


def judge(
    symbol: str,
    reject_time: str,
    windows: tuple[ForwardWindow, ...],
    params: VerdictParams,
    *,
    eod: tuple[float, float] | None = None,
    minute_available: bool = True,
    cost_pct: float | None = None,
) -> RejectVerdict:
    """forward 데이터 → RejectVerdict.

    minute_available=False (분봉 probe 실패/미배선) → degraded: eod만 또는 UNKNOWN.
    minute 데이터가 있으면 시간버킷 우선, 없으면 eod 보조, 둘 다 없으면 UNKNOWN.

    ``cost_pct`` = 이 종목의 size-aware 왕복비용(호출자가 ``params.round_trip_for(turnover)``로
    산출). MISSED 판정(net-of-cost)에 쓰이고 RejectVerdict.cost_pct에 각인돼 did_hit이 동일 값 사용.
    None이면 flat round_trip_cost_pct fallback. UNKNOWN verdict에도 각인(무해 — did_hit이 None 반환).
    """
    eod_up = eod[0] if eod is not None else None
    eod_dd = eod[1] if eod is not None else None

    if minute_available:
        excursion = _decisive_excursion(windows)
        if excursion is not None:
            up, dd = excursion
            return RejectVerdict(
                symbol=symbol,
                reject_time=reject_time,
                verdict=_classify(up, dd, params, cost_pct),
                verdict_source=VerdictSource.MINUTE,
                windows=windows,
                eod_max_upside_pct=eod_up,
                eod_max_drawdown_pct=eod_dd,
                cost_pct=cost_pct,
            )

    # 분봉 부재 → degraded. eod 있으면 보조 verdict, 없으면 UNKNOWN.
    if eod is not None:
        return RejectVerdict(
            symbol=symbol,
            reject_time=reject_time,
            verdict=_classify(eod_up, eod_dd, params, cost_pct),
            verdict_source=VerdictSource.EOD if minute_available else VerdictSource.DEGRADED,
            windows=windows,
            eod_max_upside_pct=eod_up,
            eod_max_drawdown_pct=eod_dd,
            cost_pct=cost_pct,
        )

    # 데이터 전무(분봉도 eod도 없음) → UNKNOWN. 판정 근거가 없으므로 source=DEGRADED.
    return RejectVerdict(
        symbol=symbol,
        reject_time=reject_time,
        verdict=Verdict.UNKNOWN,
        verdict_source=VerdictSource.DEGRADED,
        windows=windows,
        eod_max_upside_pct=eod_up,
        eod_max_drawdown_pct=eod_dd,
        cost_pct=cost_pct,
    )
