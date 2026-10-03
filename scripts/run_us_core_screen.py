#!/usr/bin/env python3
"""US-1 — 미장 횡단면 펀더멘털 스크린 생성 + forward 등록·정산 (one-shot·오프라인).

두 가지를 한 번에 한다.

1. **스크린 생성**: SEC compact 재무 캐시(``data/us/observe/sec_facts/``) + NASDAQ screener 캐시
   (섹터·시총 USD) + lake 미장 일봉(``data/lake/canonical`` ``bars/market=US/tf=D1`` — KIS 원가, 아틀라스
   적재. 2026-10-04 전에는 per-date JSON 원장 ``us_market_ohlcv_history``)을 조립해
   그날의 ``market="US"`` :class:`CoreScreenSnapshot` 을 분석 lake(``data/lake/analysis`` ``core_screen`` +
   ``core_screen_rows``, 파티션 ``market=US`` — 2026-10-04 까지 ``data/us/observe/core_screen/US_<date>.json``)에 쓴다.
2. **forward 등록·정산**: 그 등재일의 예측을 판정 계약과 함께
   ``data/us/learning/us_core_screen_forward.json`` 에 등록하고, 이미 +5/+21/+63 거래일이 도래한
   과거 등재일의 ``NEXT_OPEN_TO_CLOSE`` 를 같은 가격 원장에서 정산한다.

## 네트워크 0 · 자격증명 0

세 소스가 **전부 디스크**다. SEC 수집은 ``core_screen`` 잡의 앞 단계가, screener 캐시는 미장 일 수집 잡
(``scripts/ops/data_jobs/us_market_daily.py``)이, 일봉은 lake 적재(``STOCK Ingest D1 US atlas``)가 채운다.
캐시가 낡았으면 그 as-of 를 스냅샷에 각인해 화면이 낡음을 보게 한다(신선도를 오늘 날짜로 갈아끼우지 않는다).

**가격 기준**: lake 일봉은 거래소 원가(KIS ``MODP=0``)다 — yfinance 조정가였던 옛 원장과 달리 분할은 가격
점프로 남고(모멘텀은 ``has_corporate_action_jump`` 가 창을 버리고, 정산은 큰 수익률을 격리한다) 배당은
시계열에 접히지 않는다. 판독기 = ``stockbot.markets.us.sources.us_lake_daily``.

## 등재일 = 최신 **완료** 세션 (look-ahead 차단)

``--as-of`` 같은 소급 옵션을 의도적으로 두지 않는다. compact 재무 캐시는 시점별 이력이 없는 *현재*
스냅샷이라, 과거 날짜로 스크린을 만들면 그날 알 수 없었던 실적이 섞인다. 행 단위 PIT 게이트
(``period_filed ≤ 등재 세션``)가 미래 공시를 막지만, 소급 생성 자체를 아예 열지 않는 것이 더 강한
보장이다(KR ``run_core_screen.py`` 와 같은 판정).

세션 축은 **거래소 캘린더**(``UsTradingCalendar``)가 소유한다 — 일봉 원장이 아니다. 원장은
2026-08-23 신설이라 축적 중이고, 원장 인덱스로 t-252 를 잡으면 축적 초기에 "252세션 전"이 실제로는
며칠 전을 가리킨다. 캘린더로 창을 고정하고 **원장에 그 날짜가 없으면 모멘텀을 결측으로 둔다**
(있는 봉으로 대체하지 않는다).

실행::

    .venv/bin/python scripts/run_us_core_screen.py
    .venv/bin/python scripts/run_us_core_screen.py --top-n 50 --print-top 20
"""
from __future__ import annotations

import argparse
import json
import sys
from datetime import UTC, datetime, timedelta
from pathlib import Path

_REPO = Path(__file__).resolve().parent.parent
if str(_REPO) not in sys.path:
    sys.path.insert(0, str(_REPO))

from stockbot.learning.us_core_screen_forward import (  # noqa: E402
    read_us_forward_report,
    register_us_core_screen_forward,
    settle_us_core_screen_forward,
)
from stockbot.markets.us.calendar.us_calendar import UsTradingCalendar  # noqa: E402
from stockbot.markets.us.sources.sec_facts_store import (  # noqa: E402
    load_us_sec_facts,
    receipt_path,
)
from stockbot.markets.us.sources.us_lake_daily import UsLakeDailyBars  # noqa: E402
from stockbot.markets.us.sources.us_sector_provider import (  # noqa: E402
    UsSectorRow,
    parse_screener_rows,
)
from stockbot.markets.us.us_market_clock import latest_completed_session  # noqa: E402
from stockbot.shared.contracts.core_screen import (  # noqa: E402
    EXPOSURE_MOMENTUM,
    EXPOSURE_PRICE_YIELD,
    EXPOSURE_QUALITY_NON_PRICE,
    US_AXIS_BOOK_TO_PRICE,
    US_AXIS_EARNINGS_YIELD,
    US_AXIS_GROSS_PROFIT_TO_ASSETS,
    US_AXIS_OPERATING_CASH_FLOW_TO_ASSETS,
    CoreScreenRow,
    CoreScreenSnapshot,
    save_core_screen_snapshot,
)
from stockbot.shared.paths import (  # noqa: E402
    DATA_STATE_DIR,
    us_universe_master_cache_path,
)
from stockbot.shared.us_paths import (  # noqa: E402
    US_DATA_LEARNING_DIR,
    US_DATA_OBSERVE_DIR,
)
from stockbot.strategies.us_core_screen import (  # noqa: E402
    UsCoreScreenParams,
    UsScreenInput,
    build_us_core_screen,
    has_corporate_action_jump,
    intermediate_momentum,
    median_dollar_volume_usd,
    us_axis_values_from_facts,
)

# 세션 축 조회 폭(달력일). 253 완료 세션을 담으려면 ≈368 거래일치가 필요하고, 주말·공휴일을
# 감안해 여유 있게 520일을 훑는다(순수 규칙 계산이라 비용 무시 가능).
_CALENDAR_LOOKBACK_DAYS = 520


def _load_universe(path: Path) -> list[tuple[str, str, str]]:
    """SU-1 유니버스 마스터 → [(symbol, name, exchange)] 정렬. 부재/손상은 빈 목록."""
    try:
        raw = json.loads(path.read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return []
    rows = raw.get("symbols") if isinstance(raw, dict) else None
    if not isinstance(rows, list):
        return []
    out: dict[str, tuple[str, str, str]] = {}
    for row in rows:
        if not isinstance(row, dict):
            continue
        symbol = str(row.get("symbol") or "").strip().upper()
        if not symbol:
            continue
        out[symbol] = (
            symbol,
            str(row.get("name") or ""),
            str(row.get("exchange") or ""),
        )
    return [out[key] for key in sorted(out)]


def _load_screener(path: Path) -> tuple[dict[str, UsSectorRow], str]:
    """NASDAQ screener 디스크 캐시 → (symbol→row, fetched_date YYYYMMDD). 네트워크 0."""
    raw = json.loads(path.read_text(encoding="utf-8"))
    if not isinstance(raw, dict) or not isinstance(raw.get("rows"), list):
        raise ValueError(f"screener 캐시 형태 미준수: {path}")
    fetched = str(raw.get("fetched_date") or "")
    return parse_screener_rows(raw["rows"]), fetched


def _value_asof(observe_dir: str | Path) -> str:
    """SEC 수집 영수증의 refresh_date(YYYY-MM-DD) → YYYYMMDD. 영수증 부재면 빈 문자열."""
    try:
        raw = json.loads(receipt_path(observe_dir).read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return ""
    stamp = str(raw.get("refresh_date") or "") if isinstance(raw, dict) else ""
    return stamp.replace("-", "")


def _family_cell(row: CoreScreenRow, key: str) -> str:
    value = row.family_scores.get(key)
    return "—" if value is None else f"{value:5.0f}"


def _print_top(snapshot: CoreScreenSnapshot, count: int) -> None:
    header = (
        f"{'#':>3} {'symbol':<8} {'exch':<7} {'sector':<24} {'score':>6} "
        f"{'value':>6} {'quality':>7} {'mom':>5} {'cap($M)':>12}"
    )
    print(header)
    print("-" * len(header))
    for rank, row in enumerate(snapshot.top(count), start=1):
        cap = row.market_cap_usd
        print(
            f"{rank:>3} {row.symbol:<8} {row.exchange:<7} {(row.sector or '—')[:24]:<24} "
            f"{row.composite_score:6.1f} {_family_cell(row, 'value')} "
            f"{_family_cell(row, 'quality')} {_family_cell(row, 'momentum')} "
            f"{(cap / 1e6 if cap else 0):>12,.0f}"
        )


def main(argv: list[str] | None = None) -> int:
    p = argparse.ArgumentParser(
        description="US-1 미장 횡단면 펀더멘털 스크린 + forward 등록·정산"
    )
    p.add_argument("--state-dir", default=DATA_STATE_DIR, help="SU-1 유니버스 마스터가 있는 자리")
    p.add_argument(
        "--lake-root", default=str(_REPO / "data" / "lake" / "canonical"),
        help="lake canonical 루트(미장 일봉 bars/market=US/tf=D1)",
    )
    p.add_argument(
        "--analysis-root", default=str(_REPO / "data" / "lake" / "analysis"),
        help="분석 lake 루트(core 스크린 core_screen · core_screen_rows)",
    )
    p.add_argument("--observe-dir", default=US_DATA_OBSERVE_DIR)
    p.add_argument("--learning-dir", default=US_DATA_LEARNING_DIR)
    p.add_argument("--universe-path", default=None)
    p.add_argument("--screener-path", default=None)
    p.add_argument("--top-n", type=int, default=UsCoreScreenParams().top_n)
    p.add_argument("--print-top", type=int, default=20)
    p.add_argument(
        "--skip-forward", action="store_true", help="스크린만 만들고 등록부는 건드리지 않는다"
    )
    args = p.parse_args(argv)

    params = UsCoreScreenParams(top_n=args.top_n)
    now = datetime.now(UTC)

    universe_path = (
        Path(args.universe_path)
        if args.universe_path
        else us_universe_master_cache_path(args.state_dir)
    )
    universe = _load_universe(universe_path)
    if not universe:
        print(
            f"US 유니버스 마스터 부재/손상({universe_path}) — 분석 워커의 일 1회 갱신 뒤 재실행."
        )
        return 1

    screener_path = (
        Path(args.screener_path)
        if args.screener_path
        else Path(args.observe_dir) / "universe" / "nasdaq_screener.json"
    )
    if not screener_path.exists():
        print(
            f"NASDAQ screener 캐시 부재({screener_path}) — 섹터·시총 없이는 산업내 percentile 을 "
            "만들 수 없다. 미장 스캔이 한 번 돌아야 한다."
        )
        return 1
    try:
        sector_rows, sector_asof = _load_screener(screener_path)
    except (OSError, ValueError) as exc:
        print(f"NASDAQ screener 캐시 판독 실패({screener_path}): {exc}")
        return 1

    calendar = UsTradingCalendar()
    latest = latest_completed_session(now, calendar)
    if latest is None:
        print("최신 완료 미장 세션을 판정할 수 없다 — 캘린더 확인 필요.")
        return 1
    sessions = calendar.trading_days_between(
        latest - timedelta(days=_CALENDAR_LOOKBACK_DAYS), latest
    )
    if len(sessions) < params.required_trading_days:
        print(
            f"거래소 캘린더 세션 {len(sessions)} < 필요 {params.required_trading_days} — "
            "조회 폭 확대 필요."
        )
        return 1
    last = len(sessions) - 1
    fmt = "%Y%m%d"
    mom_start = sessions[last - params.momentum_start_days].strftime(fmt)
    mom_end = sessions[last - params.momentum_end_days].strftime(fmt)
    start_deadline = sessions[
        last - params.momentum_start_days + params.momentum_anchor_tolerance_days
    ].strftime(fmt)
    end_floor = sessions[
        last - params.momentum_end_days - params.momentum_anchor_tolerance_days
    ].strftime(fmt)
    liquidity_start = sessions[last - params.liquidity_window_days + 1].strftime(fmt)
    price_asof = latest.strftime(fmt)
    trading_date = latest.isoformat()

    # 단면 기준 = 유니버스 크기(그날 그만큼의 절반도 봉이 없으면 시장 단면이 아니다 — 옛 원장의 floor).
    store = UsLakeDailyBars(
        args.lake_root, calendar=calendar, reference_symbols=len(universe), today=latest
    )
    ledger_days = store.load_cached_trading_days(since=mom_start, end_date=price_asof)
    symbols = [row[0] for row in universe]
    # 모멘텀·최근가·유동성을 한 번의 날짜 파일 순회로 읽는다. 전 유니버스 × 날짜 파일을
    # 지표마다 다시 열면 같은 원장을 세 번 읽게 되고, 세 판독 사이에 파일 집합이 달라질 여지도 있다.
    bar_series = (
        store.bar_series(symbols, start=mom_start, end=price_asof) if ledger_days else {}
    )
    value_asof = _value_asof(args.observe_dir)

    inputs: list[UsScreenInput] = []
    facts_found = 0
    liquidity_found = 0
    corporate_action_suspect = 0
    for symbol, name, exchange in universe:
        reasons: list[str] = []
        facts = load_us_sec_facts(symbol, observe_dir=args.observe_dir)
        if facts is not None:
            facts_found += 1
        sector_row = sector_rows.get(symbol)
        if sector_row is None:
            reasons.append("screener_row_missing")
        elif not sector_row.sector:
            reasons.append("sector_blank")
        market_cap = sector_row.market_cap_usd if sector_row is not None else None
        axis_values, axis_reasons = us_axis_values_from_facts(
            facts, market_cap_usd=market_cap, trading_date=trading_date
        )
        reasons.extend(axis_reasons)

        symbol_bars = bar_series.get(symbol, ())
        series = tuple(
            (bar.date, bar.close) for bar in symbol_bars if bar.date <= mom_end
        )
        momentum = intermediate_momentum(
            series,
            start_deadline=start_deadline,
            end_floor=end_floor,
            min_bars=params.momentum_min_bars,
        )
        if momentum is None:
            if series and has_corporate_action_jump(series):
                # 조정기준 불연속(분할 의심) — 창을 통째로 버린다. "계산 불가"와 다른 사실이므로
                # 사유를 나눠 센다(감사 A1: 이 구분이 없으면 분할 종목이 결측에 섞여 사라진다).
                corporate_action_suspect += 1
                reasons.append("corporate_action_suspect")
            else:
                reasons.append(
                    "momentum_window_unusable" if series else "momentum_history_missing"
                )
        liquidity_bars = tuple(
            bar for bar in symbol_bars if bar.date >= liquidity_start
        )
        dollar_volume = median_dollar_volume_usd(
            liquidity_bars, min_bars=params.liquidity_min_bars
        )
        if dollar_volume is None:
            reasons.append(
                "liquidity_window_unusable" if liquidity_bars else "liquidity_history_missing"
            )
        else:
            liquidity_found += 1
        latest_bar = next(
            (bar for bar in reversed(symbol_bars) if bar.date == price_asof), None
        )
        used_financials = any(value is not None for value in axis_values.values())

        inputs.append(
            UsScreenInput(
                symbol=symbol,
                name=name,
                exchange=exchange,
                sector=sector_row.sector if sector_row is not None else "",
                market_cap_usd=market_cap,
                earnings_yield=axis_values[US_AXIS_EARNINGS_YIELD],
                book_to_price=axis_values[US_AXIS_BOOK_TO_PRICE],
                gross_profit_to_assets=axis_values[US_AXIS_GROSS_PROFIT_TO_ASSETS],
                operating_cash_flow_to_assets=axis_values[
                    US_AXIS_OPERATING_CASH_FLOW_TO_ASSETS
                ],
                momentum_12_1=momentum,
                median_dollar_volume_usd=dollar_volume,
                close=latest_bar.close if latest_bar is not None else None,
                close_date=latest_bar.date if latest_bar is not None else "",
                fiscal_period_end=(
                    facts.fiscal_period_end if facts is not None and used_financials else ""
                ),
                # 재무상태표 as-of — 손익 앵커와 다른 시점일 수 있고 B/P 는 이쪽 자본으로 만들어진다.
                total_equity_asof=(
                    facts.total_equity_asof if facts is not None and used_financials else ""
                ),
                shares_asof=(
                    facts.shares_asof if facts is not None and used_financials else ""
                ),
                ttm_available=used_financials,
                ttm_incomplete=bool(
                    facts is not None and used_financials and facts.newer_quarter_available
                ),
                blank_reasons=tuple(dict.fromkeys(reasons)),
            )
        )

    snapshot = build_us_core_screen(
        inputs,
        trading_date=trading_date,
        generated_at_utc=now.isoformat(),
        price_asof=price_asof,
        momentum_window=(mom_start, mom_end),
        value_asof=value_asof,
        sector_asof=sector_asof,
        params=params,
    )
    out_path = save_core_screen_snapshot(snapshot, analysis_root=args.analysis_root)
    print(
        f"us core screen {snapshot.trading_date}: 유니버스 {snapshot.universe_count} · "
        f"재무보유 {facts_found} · 랭킹 {snapshot.ranked_count} · "
        f"제외 {len(snapshot.exclusions)} · 모멘텀창 {mom_start}~{mom_end} · "
        f"유동성 {liquidity_found}종목({liquidity_start}~{price_asof}) · "
        f"가격원장 {len(ledger_days)}세션 · 재무 asof {value_asof or '—'} · "
        f"섹터 asof {sector_asof or '—'} → {out_path}"
    )
    if len(ledger_days) < params.required_trading_days:
        print(
            f"  주의: 가격 원장 {len(ledger_days)}세션 < 필요 {params.required_trading_days} — "
            "모멘텀 축은 축적 전까지 전량 결측이다(밸류·퀄리티만으로 등재)."
        )
    if corporate_action_suspect:
        print(
            f"  모멘텀 omit(corporate_action_suspect) {corporate_action_suspect}종 — 창 안에 "
            "조정기준 불연속 의심 점프(인접 세션 로그수익 |Δ| ≥ 0.4)."
        )
    realized = snapshot.realized_axis_exposure
    if realized:
        families = dict(sorted(snapshot.family_row_counts.items()))
        print(
            f"  실현 노출: 가격yield {realized[EXPOSURE_PRICE_YIELD] * 100:.1f}% · "
            f"퀄리티 {realized[EXPOSURE_QUALITY_NON_PRICE] * 100:.1f}% · "
            f"모멘텀 {realized[EXPOSURE_MOMENTUM] * 100:.1f}% "
            f"(설계 38.9/38.9/22.2) · family 등재 {families}"
        )
    counts = snapshot.exclusion_reason_counts()
    if counts:
        top_reasons = ", ".join(f"{k} {v}" for k, v in list(counts.items())[:6])
        print(f"  제외 사유 상위: {top_reasons}")
    if args.print_top > 0 and snapshot.rows:
        _print_top(snapshot, args.print_top)

    if args.skip_forward:
        print("forward 등록 생략(--skip-forward)")
        return 0
    forward_path = register_us_core_screen_forward(
        snapshot,
        learning_dir=args.learning_dir,
        snapshot_file=out_path,
        generated_at_utc=now.isoformat(),
    )
    forward_report = read_us_forward_report(forward_path)
    registered_asofs = [
        str(item.get("price_asof"))
        for item in (forward_report or {}).get("registrations", [])
        if isinstance(item, dict)
        and isinstance(item.get("price_asof"), str)
        and len(item["price_asof"]) == 8
        and item["price_asof"].isdigit()
    ]
    if not registered_asofs:
        print(f"forward 등록부에 유효한 price_asof가 없다: {forward_path}")
        return 1
    settlement_calendar = [
        day.strftime(fmt)
        for day in calendar.trading_days_between(
            datetime.strptime(min(registered_asofs), fmt).date(), latest
        )
    ]
    settlement_days = store.load_cached_trading_days(
        since=min(registered_asofs), end_date=price_asof
    )
    settled = settle_us_core_screen_forward(
        learning_dir=args.learning_dir,
        observe_dir=args.observe_dir,
        analysis_root=args.analysis_root,
        calendar=settlement_calendar,
        available_dates=settlement_days,
        price_lookup=store.bar_series,
        generated_at_utc=now.isoformat(),
    )
    print(
        f"forward 등록: 등재일 {snapshot.trading_date} · 상위 {snapshot.top_n} 예측 "
        f"(primary +21거래일 NEXT_OPEN rank-IC) · 정산 {settled.measured_cell_count}셀 · "
        f"대기 {settled.pending_cell_count}셀 → {forward_path}"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
