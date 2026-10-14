#!/usr/bin/env python3
"""SC-2 — core(장기 편입) 후보 횡단면 스크린 생성 + forward 측정 갱신 (one-shot·오프라인).

두 가지를 한 번에 한다.

1. **스크린 생성**: 밸류 마스터(``data/state/kis_value_master.json``) + 업종 분류
   (``kis_sector_master.json``) + lake 일봉(``data/lake/canonical`` ``bars/market=KR/tf=D1`` — 2026-10-04 까지는
   per-date JSON 원장 ``market_ohlcv_history/``)을 조립해 그날의 :class:`CoreScreenSnapshot` 을
   분석 lake(``data/lake/analysis`` ``core_screen`` + ``core_screen_rows`` — 2026-10-04 까지는
   ``data/observe/core_screen/KR_<date>.json``)에 쓴다.
2. **forward 갱신**: 지금까지 쌓인 전 스냅샷을 다시 판정해
   ``data/learning/core_screen_forward.json`` 을 통째로 다시 쓴다(파생물이라 부분 상태 없음).

## 네트워크 0 · 자격증명 0

세 소스가 **전부 디스크**다. KIS 마스터 재다운로드(``load_or_build_taxonomy``)나 KRX 호출은 이 스크립트가
하지 않는다 — 원천이 낡았으면 그 as-of 를 그대로 스냅샷에 각인해 화면이 낡음을 보게 한다(신선도를 오늘
날짜로 갈아끼우지 않는다). 채우는 것은 ``symbol_dictionary`` 작업(업종·밸류)과 KRX 보드 일봉 적재(작업
``STOCK Ingest D1 KR morning`` · ``scripts/ops/ingest_daily.py``)의 몫이다.

일봉 = :class:`~stockbot.markets.kr.sources.kr_lake_daily.KrLakeDailyBars` — 종목마다 기업행위 view(원장이
아는 인자로 수정, 설명 못 하는 단절 = cut). 창이 cut 을 가로지르면 그 종목은 그 창에서 빠진다(구 원장 판독의
고정 ±31% 갭 omit 을 대체 — 날짜별 가격제한폭 ±15/±30%, 인자가 있는 분할은 수정되어 남는다).

## 등재일은 항상 "최신 완료 거래일"이다 (look-ahead 차단)

``--as-of`` 같은 소급 옵션을 **의도적으로 두지 않는다**. 밸류 마스터는 시점별 이력이 없는
*현재* 스냅샷이라, 과거 날짜로 스크린을 만들면 그날 알 수 없었던 재무로 순위를 매기게 된다
(look-ahead). 그래서 과거 표본은 만들 수 없고 forward 근거는 **오늘부터 앞으로** 쌓인다 —
정본 point-in-time 재무는 2층(``scripts/run_core_screen_deep.py`` — DART) 몫이고, 그것도 상위 N 에만
적용되므로 이 스크립트의 소급 불가 성질은 그대로다.

실행:
  .venv/bin/python scripts/run_core_screen.py
  .venv/bin/python scripts/run_core_screen.py --top-n 50 --print-top 20
"""
from __future__ import annotations

import argparse
import sys
from datetime import UTC, datetime, timedelta
from pathlib import Path

_REPO = Path(__file__).resolve().parent.parent
if str(_REPO) not in sys.path:
    sys.path.insert(0, str(_REPO))

from stockbot.learning.measurement.core_screen_forward import (  # noqa: E402
    DEFAULT_HORIZONS,
    STATUS_MEASURED,
    rebuild_forward_report,
)
from stockbot.markets.kr.sources.kis_sector_master import (  # noqa: E402
    KisValueSnapshot,
    build_taxonomy,
    load_master_cache,
    load_sector_names_cache,
    load_value_master_cache,
)
from stockbot.markets.kr.sources.kr_lake_daily import KrLakeDailyBars  # noqa: E402
from stockbot.shared.contracts.core_screen import (  # noqa: E402
    CoreScreenRow,
    CoreScreenSnapshot,
    save_core_screen_snapshot,
)
from stockbot.shared.paths import (  # noqa: E402
    DATA_LEARNING_DIR,
    DATA_OBSERVE_DIR,
    DATA_STATE_DIR,
    kis_sector_master_cache_path,
    kis_sector_names_cache_path,
    kis_value_master_cache_path,
)
from stockbot.strategies.ranking.core_screen import (  # noqa: E402
    CoreScreenParams,
    ScreenInput,
    build_core_screen,
    intermediate_momentum,
    median_turnover_krw,
)

_MARKET = "KR"
# 모멘텀 앵커(t-252)에 여유를 둔 캐시 로드 폭. 필요 거래일 + 이 값만큼 더 올려 두면 유동성 창과
# 앵커 허용지연이 모두 안쪽에 들어온다(전 기간을 다 올리면 메모리만 쓴다 — 실측 260일 ≈ 280MB).
_CALENDAR_MARGIN_DAYS = 10
# 가격 캐시가 재무 마스터보다 이만큼(영업일) 뒤처지면 스크린을 만들지 않는다(F2 신선도 게이트).
# 휴장일을 모르는 오프라인 경로라 **영업일 수**로 세는데, 이는 실제 세션 수의 상한이므로 판정이
# 보수적(=거부 쪽)으로 기운다 — 신선도 게이트에서 안전한 방향이다.
_MAX_PRICE_LAG_SESSIONS = 2


def _load_value_snapshot(state_dir: str) -> KisValueSnapshot | None:
    return load_value_master_cache(kis_value_master_cache_path(state_dir))


def sessions_between(earlier: str, later: str) -> int | None:
    """``(earlier, later]`` 구간의 KRX 거래일 수. 형식 오류/역순 → None.

    달력 = 거래소 달력(`stockbot.shared.calendar_sessions.exchange_sessions` — exchange_calendars XKRX + 실측
    임시휴장, 일봉 적재 `scripts/ops/ingest_daily.py` 와 같은 함수, 오프라인). 2026-10-06: 월~금으로 세던 앞 판은
    대체공휴일(10-05)을 세션으로 쳐서 10-02 가격 · 10-06 밸류 마스터를 2일 뒤처짐으로 거부했다(실제 1세션).
    달력을 읽지 못하면 월~금 수(실제 세션 수의 상한 — 더 자주 거부하는 안전한 쪽)로 센다.
    """
    try:
        start = datetime.strptime(earlier, "%Y%m%d").date()
        end = datetime.strptime(later, "%Y%m%d").date()
    except ValueError:
        return None
    if end < start:
        return None
    first = start + timedelta(days=1)
    if first > end:
        return 0
    try:
        from stockbot.shared.calendar_sessions import exchange_sessions

        return len(exchange_sessions(_MARKET, first, end))
    except (ImportError, KeyError, ValueError):
        days = 0
        cursor = first
        while cursor <= end:
            if cursor.weekday() < 5:
                days += 1
            cursor += timedelta(days=1)
        return days


def _load_taxonomy(state_dir: str):
    """업종 분류를 **캐시에서만** 만든다(마스터 zip 재다운로드 없음 — 오프라인 계약)."""
    markets, fetched_at, asof = load_master_cache(kis_sector_master_cache_path(state_dir))
    if not markets:
        return None
    names, names_fetched_at, _names_asof = load_sector_names_cache(
        kis_sector_names_cache_path(state_dir)
    )
    return build_taxonomy(
        markets, names,
        fetched_at_utc=fetched_at, asof=asof,
        sector_names_fetched_at_utc=names_fetched_at,
    )


def _build_inputs(
    *,
    value_snapshot: KisValueSnapshot,
    taxonomy,
    cache: KrLakeDailyBars,
    calendar: list[str],
    params: CoreScreenParams,
) -> tuple[list[ScreenInput], tuple[str, str]]:
    """밸류 × 업종 × 일봉 캐시 → :class:`ScreenInput` 목록 + 모멘텀 윈도우(시작, 끝).

    유니버스는 **밸류 스냅샷의 행**이다(시총도 밸류도 없는 행은 그 스냅샷이 이미 버렸다). 업종이
    없으면 사유를 달아 전시장 basis 로 흘려보내고, 종목을 버리지 않는다.
    """
    last = len(calendar) - 1
    mom_start = calendar[last - params.momentum_start_days]
    mom_end = calendar[last - params.momentum_end_days]
    start_deadline = calendar[
        last - params.momentum_start_days + params.momentum_anchor_tolerance_days
    ]
    end_floor = calendar[last - params.momentum_end_days - params.momentum_anchor_tolerance_days]
    liq_start = calendar[max(0, last - params.liquidity_window_days + 1)]
    liq_end = calendar[last]

    inputs: list[ScreenInput] = []
    for code, row in value_snapshot.rows.items():
        sector_row = taxonomy.rows.get(code) if taxonomy is not None else None
        reasons = list(row.metrics.blank_reasons)
        sector = sector_row.sector if sector_row is not None else ""
        sector_code = sector_row.sector_code if sector_row is not None else ""
        if sector_row is None:
            reasons.append("sector_row_missing")
        elif sector_row.blank_reason:
            reasons.append(sector_row.blank_reason)

        momentum_bars = cache.history_fetch(mom_start, mom_end, code)
        momentum = intermediate_momentum(
            momentum_bars,
            start_deadline=start_deadline,
            end_floor=end_floor,
            min_bars=params.momentum_min_bars,
        )
        if momentum is None:
            reasons.append(
                "momentum_window_unusable"
                if momentum_bars
                else "momentum_history_missing_or_corporate_action"
            )
        recent = cache.history_fetch(liq_start, liq_end, code)
        turnover = median_turnover_krw(recent, min_bars=params.liquidity_min_bars)
        close = recent[-1].close if recent else None
        close_date = recent[-1].date if recent else ""
        if not recent:
            reasons.append("recent_bars_missing_or_corporate_action")

        inputs.append(
            ScreenInput(
                symbol=code,
                name=row.name,
                board=row.market,
                sector=sector,
                sector_code=sector_code,
                market_cap_100m=row.market_cap_100m,
                earnings_yield=row.metrics.earnings_yield,
                sales_yield=row.metrics.sales_yield,
                book_to_price=row.metrics.book_to_price,
                roe_pct=row.metrics.roe_pct,
                operating_yield=row.metrics.operating_yield,
                momentum_12_7=momentum,
                median_turnover_krw=turnover,
                close=close,
                close_date=close_date,
                fiscal_period_end=row.fiscal_period_end,
                months_accumulated=row.metrics.months_accumulated,
                blank_reasons=tuple(dict.fromkeys(reasons)),  # 순서 보존 중복 제거
            )
        )
    return inputs, (mom_start, mom_end)


def _family_cell(row: CoreScreenRow, key: str) -> str:
    value = row.family_scores.get(key)
    return "—" if value is None else f"{value:5.0f}"


def _print_top(snapshot: CoreScreenSnapshot, count: int) -> None:
    header = (
        f"{'순위':>3} {'종목':<8} {'이름':<14} {'업종':<12} {'점수':>6} "
        f"{'밸류':>5} {'퀄리티':>5} {'모멘텀':>5} {'시총(억)':>9} {'거래대금(억)':>10}"
    )
    print(header)
    print("-" * len(header))
    for rank, row in enumerate(snapshot.top(count), start=1):
        turnover = row.median_turnover_krw
        print(
            f"{rank:>3} {row.symbol:<8} {row.name[:7]:<14} {(row.sector or '미분류')[:6]:<12} "
            f"{row.composite_score:6.1f} {_family_cell(row, 'value')} "
            f"{_family_cell(row, 'quality_proxy')} {_family_cell(row, 'momentum')} "
            f"{(row.market_cap_100m if row.market_cap_100m is not None else 0):>9,} "
            f"{(turnover / 1e8 if turnover is not None else 0):>10,.1f}"
        )


def main(argv: list[str] | None = None) -> int:
    p = argparse.ArgumentParser(description="SC-2 core 편입 후보 스크린 + forward 측정")
    p.add_argument("--state-dir", default=DATA_STATE_DIR)
    p.add_argument("--observe-dir", default=DATA_OBSERVE_DIR)
    p.add_argument("--learning-dir", default=DATA_LEARNING_DIR)
    p.add_argument("--lake-root", default="data/lake/canonical", help="lake canonical (KR D1)")
    p.add_argument("--analysis-root", default="data/lake/analysis", help="analysis lake (caps)")
    p.add_argument("--market", default=_MARKET, help="candidate-schema market (기본 KR)")
    p.add_argument("--top-n", type=int, default=CoreScreenParams().top_n)
    p.add_argument("--print-top", type=int, default=20, help="표준출력에 찍을 상위 개수")
    p.add_argument(
        "--control-size", type=int, default=None,
        help="forward 대조군 크기(기본 = top-n). 순위 중위에서 뽑는다",
    )
    p.add_argument(
        "--skip-forward", action="store_true",
        help="스크린만 만들고 forward 리포트는 건드리지 않는다",
    )
    args = p.parse_args(argv)

    params = CoreScreenParams(top_n=args.top_n)
    now = datetime.now(UTC)

    value_snapshot = _load_value_snapshot(args.state_dir)
    if value_snapshot is None:
        print(
            f"밸류 마스터 부재/손상 ({kis_value_master_cache_path(args.state_dir)}) — "
            "스크린 불가. 러너가 KIS 마스터를 한 번 갱신해야 한다."
        )
        return 1
    taxonomy = _load_taxonomy(args.state_dir)
    if taxonomy is None:
        print(
            f"업종 마스터 캐시 부재 ({kis_sector_master_cache_path(args.state_dir)}) — "
            "산업내 percentile 불가. 스크린을 만들지 않는다."
        )
        return 1

    if args.market != _MARKET:
        print(f"이 스크린은 KR 전용이다(--market {args.market!r}) — 미장은 stock-analysis core-screen --market US")
        return 1
    cache = KrLakeDailyBars(args.lake_root, analysis_root=args.analysis_root)
    calendar = cache.load_cached_trading_days(
        limit=params.required_trading_days + _CALENDAR_MARGIN_DAYS
    )
    if len(calendar) < params.required_trading_days:
        print(
            f"lake KR 일봉 거래일 {len(calendar)}일 < 필요 {params.required_trading_days}일 "
            "(12-7 모멘텀 앵커 불가) — KRX 보드 적재(scripts/ops/backfill_krx_board.py · "
            "scripts/ops/ingest_daily.py) 뒤 재실행."
        )
        return 1

    # F2 신선도 게이트 — 재무는 오늘 것인데 가격이 며칠 전이면 두 축의 as-of 가 벌어져 순위가
    # "무엇의 순위"인지 모호해진다. 거부하고 백필을 요구한다(조용히 섞지 않는다).
    lag = sessions_between(calendar[-1], value_snapshot.asof)
    if lag is not None and lag >= _MAX_PRICE_LAG_SESSIONS:
        print(
            f"가격 캐시 마지막 거래일 {calendar[-1]} 이 밸류 마스터 기준일 {value_snapshot.asof} 보다 "
            f"거래일 {lag}일 뒤처졌다(허용 {_MAX_PRICE_LAG_SESSIONS - 1}일) — 스크린을 만들지 않는다. "
            "KRX 보드 일봉 적재(아침 연쇄 kr-morning-chain — KRX 는 다음 날 아침에 낸다) 뒤 재실행."
        )
        return 1

    inputs, momentum_window = _build_inputs(
        value_snapshot=value_snapshot, taxonomy=taxonomy, cache=cache,
        calendar=calendar, params=params,
    )
    price_asof = calendar[-1]
    trading_date = f"{price_asof[:4]}-{price_asof[4:6]}-{price_asof[6:]}"
    snapshot = build_core_screen(
        inputs,
        market=args.market,
        trading_date=trading_date,
        generated_at_utc=now.isoformat(),
        price_asof=price_asof,
        momentum_window=momentum_window,
        value_asof=value_snapshot.asof,
        sector_asof=taxonomy.asof,
        params=params,
    )
    out_path = save_core_screen_snapshot(
        snapshot, observe_dir=args.observe_dir, analysis_root=args.analysis_root
    )
    print(
        f"core screen {snapshot.trading_date}: 유니버스 {snapshot.universe_count} · "
        f"랭킹 {snapshot.ranked_count} · 제외 {len(snapshot.exclusions)} · "
        f"모멘텀창 {momentum_window[0]}~{momentum_window[1]} · "
        f"밸류 asof {snapshot.value_asof} · 업종 asof {snapshot.sector_asof} → {out_path}"
    )
    counts = snapshot.exclusion_reason_counts()
    if counts:
        top_reasons = ", ".join(f"{k} {v}" for k, v in list(counts.items())[:6])
        print(f"  제외 사유 상위: {top_reasons}")
    if args.print_top > 0:
        _print_top(snapshot, args.print_top)

    if args.skip_forward:
        print("forward 측정 생략(--skip-forward)")
        return 0

    rebuild = rebuild_forward_report(
        cache=cache,
        calendar=calendar,
        generated_at_utc=now.isoformat(),
        observe_dir=args.observe_dir,
        analysis_root=args.analysis_root,
        learning_dir=args.learning_dir,
        market=args.market,
        horizons=DEFAULT_HORIZONS,
        control_size=args.control_size,
    )
    report = rebuild.report
    print(
        f"forward 측정: 등재일 {len(report.evaluations)} · 판정 {rebuild.measured_cells} · "
        f"미도래 {rebuild.pending_cells}"
        f"{' · 판독불가 ' + ','.join(rebuild.unreadable) if rebuild.unreadable else ''}"
        f" → {rebuild.path}"
    )
    for evaluation in report.evaluations:
        for horizon in evaluation.horizons:
            if horizon.status != STATUS_MEASURED:
                continue
            spreads = horizon.spreads()
            for basis, spread in spreads.items():
                mean = spread.get("mean")
                print(
                    f"  {evaluation.screen_date} +{horizon.horizon_days}d {basis}: "
                    f"상위-대조 평균 {'—' if mean is None else f'{mean * 100:+.2f}%'}"
                )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
