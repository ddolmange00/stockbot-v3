#!/usr/bin/env python3
"""KR 유동성 하한 재교정 실측 — 월별 거래대금 분포 vs 고정 50억 임계(읽기 전용·네트워크 0).

왜 필요한가: ``krx_universe.KR_MIN_TURNOVER_KRW``(50억)는 **절대값**이라 시장 유동성이 줄면
같은 상대 유동성의 종목이 유니버스에서 조용히 빠진다. 이 스크립트는 그 사실을 실측으로 확인하고
(월별 통과 종목 수·50억이 놓인 분위) **분위 anchor 를 역산**한다 — 코드에 박힌
``KR_LIQUIDITY_FLOOR_QUANTILE`` 의 근거가 여기서 재현된다.

데이터원 = lake KR D1(``data/lake/canonical`` — KRX 보드 봉의 **공식 체결대금 ACC_TRDVAL**)과 분석 lake
``instrument_reference``(그 날짜 기준 최신 **KRX 공식 시총 MKTCAP**, 없으면 밸류 마스터) —
:class:`~stockbot.markets.kr.sources.kr_lake_daily.KrLakeDailyBars`. 라이브 유니버스가 읽는 바로 그 판독기다
(``krx_universe.fetch_kis_universe_rows``). 2026-10-04 까지는 per-date JSON 원장
(``data/state/market_ohlcv_history/KR_YYYYMMDD.json``)이었다. 공식 거래대금이 없는 세션은 근사로
대체하지 않고 제외한 뒤 그 수를 보고한다. 시총 참조 행이 그 날짜 이전에 없으면(참조 수집 시작 전) 시총
적격 코호트가 비고, 그 사실이 표에 그대로 보인다.

이 스크립트는 **원장을 쓰지 않는다**(재교정 원장 writer 는 라이브 스캔의
``refresh_kr_liquidity_floor`` 하나뿐이다). 분위·중앙값 산출은 생산 코드의 함수를 그대로 호출해
측정과 운영이 갈라지지 않게 한다.

사용::

    .venv/Scripts/python.exe scripts/measure_kr_liquidity_floor.py
    .venv/Scripts/python.exe scripts/measure_kr_liquidity_floor.py --since 20260101 --anchor 202601
"""
from __future__ import annotations

import argparse
import bisect
import statistics
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

from stockbot.markets.kr.sources.kr_lake_daily import KrLakeDailyBars
from stockbot.markets.kr.sources.krx_universe import (
    KR_MEASUREMENT_MIN_TURNOVER_KRW,
    KR_MIN_MARKET_CAP_KRW,
    KR_MIN_TURNOVER_KRW,
    compute_liquidity_floor,
    eligible_turnovers,
    quantile_of_sorted,
)

_EOK = 100_000_000.0  # 억원


def _quantile_of_value(sorted_values: list[float], x: float) -> float:
    """오름차순 표본에서 ``x`` 가 놓인 분위(= x 미만 비율). 빈 표본 → NaN."""
    if not sorted_values:
        return float("nan")
    return bisect.bisect_left(sorted_values, x) / len(sorted_values)


def _sessions(
    cache: KrLakeDailyBars, *, since: str | None, until: str | None, min_market_cap: float
) -> list[tuple[str, list[float], list[float]]]:
    """lake 세션 → ``(날짜, 전종목 거래대금, 시총적격 거래대금)`` 오름차순 리스트."""
    out: list[tuple[str, list[float], list[float]]] = []
    for date in cache.load_cached_trading_days(end_date=until, since=since):
        cross = cache.official_cross_section(date)
        every = sorted(
            turnover for turnover, _cap in cross.values()
            if turnover == turnover and turnover > 0.0  # NaN 제외
        )
        if not every:
            continue  # 공식 거래대금 부재 세션 — 근사로 대체하지 않는다
        out.append((date, every, eligible_turnovers(cross, min_market_cap=min_market_cap)))
    return out


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--lake-root", default="data/lake/canonical", help="lake canonical (KR D1)")
    parser.add_argument("--analysis-root", default="data/lake/analysis", help="분석 lake(시총 참조)")
    parser.add_argument("--since", default="20260101", help="시작 거래일 YYYYMMDD")
    parser.add_argument("--until", default=None, help="끝 거래일 YYYYMMDD(기본 = 최신)")
    parser.add_argument("--anchor", default="202601", help="분위 anchor 월 YYYYMM")
    parser.add_argument("--lookback", type=int, default=20, help="적용 하한 산출 창(거래일)")
    parser.add_argument(
        "--quantiles",
        default="0.10,0.15,0.20,0.25",
        help="상위 유지 비율 후보(쉼표 구분) — 하위 분위 = 1 - 값",
    )
    args = parser.parse_args(argv)

    cache = KrLakeDailyBars(args.lake_root, analysis_root=args.analysis_root)
    sessions = _sessions(
        cache, since=args.since, until=args.until, min_market_cap=KR_MIN_MARKET_CAP_KRW
    )
    if not sessions:
        print("공식 거래대금이 있는 lake 세션이 없습니다 — 측정 불가", file=sys.stderr)
        return 1
    print(
        f"# 표본: {len(sessions)}세션 {sessions[0][0]}~{sessions[-1][0]} · "
        f"소스 {cache.lake_root} · 공식 ACC_TRDVAL 만"
    )

    months: dict[str, list[tuple[str, list[float], list[float]]]] = {}
    for row in sessions:
        months.setdefault(row[0][:6], []).append(row)

    # ① 고정 50억의 월별 실효성 + 그 임계가 놓인 분위
    print()
    print("## ① 고정 50억 임계의 월별 실효(시총적격 코호트 = 공식 MKTCAP >= 1000억)")
    print(
        f"{'월':8}{'세션':>5}{'전종목':>8}{'시총적격':>9}"
        f"{'50억통과':>9}{'통과비율':>9}{'50억분위(적격)':>15}{'50억분위(전종목)':>16}"
    )
    for month in sorted(months):
        rows = months[month]
        every_n = statistics.median([float(len(e)) for _, e, _ in rows])
        cap_n = statistics.median([float(len(c)) for _, _, c in rows])
        passed = statistics.median([float(sum(1 for t in c if t >= KR_MIN_TURNOVER_KRW)) for _, _, c in rows])
        q_cap = statistics.median([_quantile_of_value(c, KR_MIN_TURNOVER_KRW) for _, _, c in rows])
        q_all = statistics.median([_quantile_of_value(e, KR_MIN_TURNOVER_KRW) for _, e, _ in rows])
        share = passed / cap_n * 100.0 if cap_n else float("nan")
        print(
            f"{month:8}{len(rows):5d}{every_n:8.0f}{cap_n:9.0f}"
            f"{passed:9.0f}{share:8.1f}%{q_cap:15.4f}{q_all:16.4f}"
        )

    anchor_rows = months.get(args.anchor)
    if not anchor_rows:
        print(f"anchor 월 {args.anchor} 표본 없음", file=sys.stderr)
        return 1
    anchor_q = statistics.median([_quantile_of_value(c, KR_MIN_TURNOVER_KRW) for _, _, c in anchor_rows])
    print()
    print(
        f"## ② anchor: {args.anchor} 에서 50억이 놓인 분위(적격 코호트 중앙값) = {anchor_q:.4f}"
        f"  → 상위 {100.0 * (1.0 - anchor_q):.1f}% 유지"
    )

    # ③ 후보 분위별 월별 하한값·통과 종목 수(하위 분위 = 1 - 상위유지비율)
    tops = [float(x) for x in args.quantiles.split(",") if x.strip()]
    candidates = [("anchor", anchor_q)] + [(f"top{t:.0%}", 1.0 - t) for t in tops]
    print()
    print("## ③ 분위 후보별 적용 하한(억원)과 월말 세션 통과 종목 수 — lookback "
          f"{args.lookback}세션 · 세션 분위의 중앙값 · 클램프 전(raw)")
    header = f"{'월':8}" + "".join(f"{name + ' 하한/통과':>20}" for name, _ in candidates)
    print(header)
    for month in sorted(months):
        last_idx = sessions.index(months[month][-1])
        window = sessions[max(0, last_idx - args.lookback + 1): last_idx + 1]
        cells = []
        for _name, q in candidates:
            raw = statistics.median([quantile_of_sorted(c, q) for _, _, c in window])
            passed = sum(1 for t in sessions[last_idx][2] if t >= raw)
            cells.append(f"{raw / _EOK:12.1f}억/{passed:5d}")
        print(f"{month:8}" + "".join(f"{c:>20}" for c in cells))

    # ④ 실제 생산 함수(클램프 포함)로 산출한 월별 적용값 — 코드가 낼 값 그대로
    print()
    print(
        f"## ④ 생산 함수 산출값(anchor 분위 {anchor_q:.4f} · 클램프 "
        f"[{KR_MEASUREMENT_MIN_TURNOVER_KRW / _EOK:.0f}억, {KR_MIN_TURNOVER_KRW / _EOK:.0f}억])"
    )
    print(f"{'월':8}{'적용(억)':>11}{'raw(억)':>10}{'basis':>24}{'통과':>7}{'고정50억통과':>13}")
    for month in sorted(months):
        last_idx = sessions.index(months[month][-1])
        window = sessions[max(0, last_idx - args.lookback + 1): last_idx + 1]
        floor = compute_liquidity_floor(
            [(d, c) for d, _e, c in window], now_iso="", quantile=anchor_q,
            lookback_days=args.lookback,
        )
        last_cohort = sessions[last_idx][2]
        passed = sum(1 for t in last_cohort if t >= floor.value_krw)
        fixed = sum(1 for t in last_cohort if t >= KR_MIN_TURNOVER_KRW)
        raw_txt = (
            "-" if floor.raw_quantile_krw != floor.raw_quantile_krw
            else f"{floor.raw_quantile_krw / _EOK:.1f}"
        )
        print(
            f"{month:8}{floor.value_krw / _EOK:11.1f}{raw_txt:>10}{floor.basis:>24}"
            f"{passed:7d}{fixed:13d}"
        )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
