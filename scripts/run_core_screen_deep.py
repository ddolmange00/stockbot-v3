#!/usr/bin/env python3
"""SC-3 — core 스크린 **2층 심화**(DART 정본 재무) + 상위 후보 분석 자동 트리거 (one-shot).

1층(``scripts/run_core_screen.py``)이 전 유니버스를 KIS 마스터의 누적 손익 ×4 로 줄 세운 뒤,
이 스크립트가 **상위 N 만** 공식 OpenDART 재무로 다시 잰다.

1. 최신 1층 스냅샷을 읽어 대상 = **상위 N 와 현 포폴 목표 심볼**을 정한다.
2. 종목마다 DART 분기(또는 사업)보고서 1건 + 직전 사업보고서 1건을 받아 TTM 손익·현금흐름,
   지배주주지분, 연간 자산성장을 만든다(캐시 우선 · 콜 예산 유한).
3. 설계 §KP ② 가중 **1.00 전부**(퀄리티 0.35 GP/A · 밸류 0.35 · 모멘텀 0.20 · 투자 0.10)로 2층
   복합점수를 내고 ``data/observe/core_screen_deep/`` 에 쓴다.
4. 2층 상위 중 **최신 분석이 없는** 종목에 ``ANALYZE_SYMBOL`` job 을 자동 생성한다(하루 상한).
5. forward 리포트를 전량 재생해 2층 컬럼(``score_layer="L2"``)까지 갱신한다.

## 왜 1층 스크립트와 분리했나

``run_core_screen.py`` 는 **네트워크 0 · 자격증명 0** 이 계약이고 테스트가 그것을 잠근다(캐시만
읽는 오프라인 배치). 2층은 DART 키와 네트워크가 필요하므로 같은 진입점에 넣으면 그 계약이 깨진다.
또 2층은 1층 산출물을 입력으로 받으므로 순서가 있는 별도 단계다.

## 실주문 0 · 무주문 능력

주문/잔고/러너 모듈을 import 하지 않는다. ``TraderEnvGuard`` 로 env 정합만 확인하고 실제로 쓰는
자격증명은 ``DART_API_KEY`` 하나다(KIS 호출 0).

실행:
  .venv/bin/python scripts/run_core_screen_deep.py
  .venv/bin/python scripts/run_core_screen_deep.py --top-n 10 --call-cap 60 --no-trigger
"""
from __future__ import annotations

import argparse
import logging
import sys
from dataclasses import replace
from datetime import UTC, datetime
from pathlib import Path
from typing import Any
from zoneinfo import ZoneInfo

import httpx

# httpx 는 요청 라인을 INFO 로 찍는데 OpenDART URL 쿼리스트링에 ``crtfc_key`` 가 그대로 들어간다 —
# 그대로 두면 DART 키가 로그에 남는다(scripts/analyze_stock.py 와 같은 조치).
logging.getLogger("httpx").setLevel(logging.WARNING)

_REPO = Path(__file__).resolve().parent.parent
if str(_REPO) not in sys.path:
    sys.path.insert(0, str(_REPO))

from stockbot.analysis.analyze_symbol_jobs import AnalyzeSymbolJobStore  # noqa: E402
from stockbot.analysis.company_analysis_store import CompanyAnalysisStore  # noqa: E402
from stockbot.analysis.core_screen_analysis_trigger import (  # noqa: E402
    AnalysisTriggerPolicy,
    plan_analysis_triggers,
    submit_analysis_triggers,
)
from stockbot.learning.measurement.core_screen_forward import (  # noqa: E402
    BASIS_NEXT_OPEN_TO_CLOSE,
    DEFAULT_HORIZONS,
    LAYER_2,
    STATUS_MEASURED,
    rebuild_forward_report,
)
from stockbot.markets.kr.sources.dart_client import load_dart_corp_code_map  # noqa: E402
from stockbot.markets.kr.sources.dart_deep_financials import (  # noqa: E402
    DartDeepFinancialCollector,
    DeepBudgetExhausted,
    DeepFinancials,
)
from stockbot.markets.kr.sources.kr_lake_daily import KrLakeDailyBars  # noqa: E402
from stockbot.shared.contracts.core_screen import (  # noqa: E402
    CORE_SCREEN_PRESENT,
    CoreScreenSnapshot,
    load_latest_core_screen,
    read_core_screen,
)
from stockbot.shared.contracts.core_screen_deep import (  # noqa: E402
    DEEP_AXIS_BOOK_TO_PRICE,
    DEEP_AXIS_EARNINGS_YIELD,
    DEEP_AXIS_GROSS_PROFIT_TO_ASSETS,
    TRIGGER_CREATED,
    CoreScreenDeepFailure,
    CoreScreenDeepSnapshot,
    DeepAnalysisTrigger,
    save_core_screen_deep_snapshot,
)
from stockbot.shared.contracts.portfolio_ledger import load_target_set  # noqa: E402
from stockbot.shared.paths import (  # noqa: E402
    DATA_LEARNING_DIR,
    DATA_LEDGER_DIR,
    DATA_OBSERVE_DIR,
    DATA_STATE_DIR,
)
from stockbot.shared.utils.env_loader import TraderEnvGuard, load_env  # noqa: E402
from stockbot.strategies.ranking.core_screen import (  # noqa: E402
    DeepScreenParams,
    build_deep_screen,
)

_MARKET = "KR"
_KST = ZoneInfo("Asia/Seoul")
# forward 재생용 캘린더 로드 폭(1층 스크립트와 같은 관례 — 최근 창만 올리고 과거는 필요 시 확장).
_CALENDAR_LOOKBACK_DAYS = 300


def _hint_from_layer1(
    fiscal_period_end: str, months_accumulated: int | None
) -> tuple[int | None, int | None]:
    """1층 행의 재무 vintage → (DART 사업연도, 누적 개월) 힌트. 판독 불가면 (None, None).

    이 힌트는 "어느 분기 보고서부터 찾아볼까"의 **출발점일 뿐**이고 값으로 쓰이지 않는다.
    12월 결산이면 ``fiscal_period_end`` 의 연도가 곧 DART ``bsns_year`` 다. 결산월이 다른 회사는
    힌트가 빗나가지만, 수집기가 후보를 순서대로 시도하고 못 찾으면 사유를 남기므로 **틀린 재무를
    쓰지는 않는다**(빗나간 만큼 조회를 한두 번 더 할 뿐이다).
    """
    if len(fiscal_period_end) != 8 or not fiscal_period_end.isdigit():
        return None, None
    if months_accumulated is None:
        return None, None
    return int(fiscal_period_end[:4]), int(months_accumulated)


def _load_layer1(
    observe_dir: str, trading_date: str | None, analysis_root: str | None = None
) -> CoreScreenSnapshot | None:
    if trading_date:
        read = read_core_screen(
            _MARKET, trading_date, observe_dir=observe_dir, analysis_root=analysis_root
        )
    else:
        read = load_latest_core_screen(observe_dir, market=_MARKET, analysis_root=analysis_root)
    if read.status != CORE_SCREEN_PRESENT or read.snapshot is None:
        print(
            f"1층 스크린 스냅샷을 읽을 수 없습니다({read.status}) — "
            ".venv/bin/python scripts/run_core_screen.py 를 먼저 실행합니다. "
            f"{read.error}".rstrip()
        )
        return None
    return read.snapshot


def _portfolio_target_symbols(ledger_dir: str, mode: str) -> tuple[list[str], str]:
    """현 포폴 목표 심볼(2층 대상에 항상 포함). 판독 불가는 **사유를 그대로** 올린다."""
    read = load_target_set(mode=mode, ledger_dir=ledger_dir)
    if read.target_set is None:
        return [], (read.error or "")
    return [target.symbol for target in read.target_set.targets], ""


def main(argv: list[str] | None = None) -> int:
    p = argparse.ArgumentParser(description="SC-3 core 스크린 2층 심화 + 분석 자동 트리거")
    p.add_argument("--env-file", default="env/trade.env")
    p.add_argument("--state-dir", default=DATA_STATE_DIR)
    p.add_argument("--observe-dir", default=DATA_OBSERVE_DIR)
    p.add_argument("--learning-dir", default=DATA_LEARNING_DIR)
    p.add_argument("--ledger-dir", default=DATA_LEDGER_DIR)
    p.add_argument("--lake-root", default="data/lake/canonical", help="lake canonical (KR D1)")
    p.add_argument(
        "--analysis-root", default=None,
        help="분석 lake(1층 스크린) — 기본 = 관측 폴더의 형제 lake/analysis",
    )
    p.add_argument("--ledger-mode", default="counterfactual")
    p.add_argument("--trading-date", default=None, help="특정 1층 등재일(기본 = 최신)")
    p.add_argument("--top-n", type=int, default=100, help="2층 대상 = 1층 상위 N")
    p.add_argument("--call-cap", type=int, default=400, help="이 실행의 DART 호출 상한")
    p.add_argument("--print-top", type=int, default=20)
    p.add_argument(
        "--trigger-top-n", type=int, default=AnalysisTriggerPolicy().top_n,
        help="분석 자동 트리거 대상 = 2층 상위 N",
    )
    p.add_argument(
        "--trigger-daily-cap", type=int, default=AnalysisTriggerPolicy().daily_cap,
        help="하루에 자동 생성할 분석 job 상한",
    )
    p.add_argument(
        "--analysis-max-age-days", type=int, default=AnalysisTriggerPolicy().max_analysis_age_days,
        help="이 일수보다 오래된 분석은 다시 건다",
    )
    p.add_argument("--no-trigger", action="store_true", help="분석 job 을 만들지 않는다(수집만)")
    p.add_argument(
        "--skip-forward", action="store_true", help="forward 리포트 재생을 건너뛴다",
    )
    args = p.parse_args(argv)

    if args.top_n < 1 or args.call_cap < 0:
        print("--top-n 은 1 이상, --call-cap 은 0 이상이어야 합니다.")
        return 2

    settings = load_env(args.env_file)
    TraderEnvGuard.check(settings)
    api_key = (settings.get("DART_API_KEY") or "").strip()
    if not api_key:
        print("DART_API_KEY 가 없습니다 — 2층 심화는 공식 OpenDART 재무가 필요합니다.")
        return 1

    layer1 = _load_layer1(args.observe_dir, args.trading_date, args.analysis_root)
    if layer1 is None:
        return 1

    now = datetime.now(UTC)
    targets, target_error = _portfolio_target_symbols(args.ledger_dir, args.ledger_mode)
    layer1_rows = {row.symbol: row for row in layer1.rows}
    requested: list[str] = [row.symbol for row in layer1.rows[: args.top_n]]
    for symbol in targets:
        if symbol not in requested and symbol in layer1_rows:
            requested.append(symbol)

    observe_dir = Path(args.observe_dir)
    cache_dir = observe_dir / "dart_analysis_cache"
    failures: list[CoreScreenDeepFailure] = []
    collected: list[DeepFinancials] = []
    partial = False
    partial_reason = ""

    with httpx.Client(timeout=30.0) as http:
        def get_bytes(url: str, params: dict[str, str]) -> bytes:
            response = http.get(url, params=params)
            response.raise_for_status()
            return response.content

        def get_json(url: str, params: dict[str, str]) -> dict[str, Any]:
            response = http.get(url, params=params)
            response.raise_for_status()
            payload = response.json()
            if not isinstance(payload, dict):
                raise RuntimeError("OpenDART response is not an object")
            return payload

        # 종목→corp_code 매핑의 캐시 키는 **오늘(KST)** 이다. 재무 보고서의 point-in-time
        # 컷오프(``price_asof``)와 다른 축이라 섞으면 안 된다 — 같은 파일을 쓰는 분석 워커
        # (``scripts/analyze_stock.py``)가 오늘 날짜로 키를 잡으므로, 여기서 다른 키를 쓰면 두
        # 프로세스가 번갈아 수MB ZIP 을 재다운로드한다(2026-08-04 실측).
        corp_map = load_dart_corp_code_map(
            get_bytes, api_key, cache_dir / "corp_codes.json",
            now.astimezone(_KST).strftime("%Y%m%d"),
        )
        if not corp_map:
            print("DART 상장사 매핑을 받지 못했습니다 — 2층을 만들지 않습니다(부분 산출 금지).")
            return 1

        collector = DartDeepFinancialCollector(
            api_key=api_key,
            get_json=get_json,
            cache_dir=cache_dir,
            as_of_yyyymmdd=layer1.price_asof,
            call_cap=args.call_cap,
        )
        for index, symbol in enumerate(requested, start=1):
            row = layer1_rows[symbol]
            corp_code = corp_map.get(symbol)
            if corp_code is None:
                failures.append(
                    CoreScreenDeepFailure(
                        symbol=symbol, name=row.name, reasons=("dart_corp_code_missing",)
                    )
                )
                continue
            hint_year, hint_months = _hint_from_layer1(
                row.fiscal_period_end, row.months_accumulated
            )
            try:
                collected.append(
                    collector.collect(
                        symbol, corp_code,
                        hint_fiscal_year=hint_year, hint_months=hint_months,
                    )
                )
            except DeepBudgetExhausted as exc:
                partial = True
                partial_reason = (
                    f"{exc} (진행 {index - 1}/{len(requested)} · 다음 실행이 이어받는다)"
                )
                break
            except (httpx.HTTPError, RuntimeError) as exc:
                failures.append(
                    CoreScreenDeepFailure(
                        symbol=symbol, name=row.name,
                        reasons=(f"collect_failed:{type(exc).__name__}",),
                    )
                )

    if not partial:
        # 정합 확인: 요청했는데 성공도 실패도 아닌 종목이 남으면 그 사실을 실패로 센다 —
        # 커버리지가 실제보다 높아 보이지 않게(정상 경로에서는 비어 있다).
        processed = {item.symbol for item in collected} | {item.symbol for item in failures}
        for symbol in requested:
            if symbol not in processed:
                failures.append(
                    CoreScreenDeepFailure(
                        symbol=symbol, name=layer1_rows[symbol].name, reasons=("not_processed",)
                    )
                )

    snapshot = build_deep_screen(
        layer1,
        collected,
        trading_date=layer1.trading_date,
        generated_at_utc=now.isoformat(),
        requested_symbols=requested,
        budget_calls_used=collector.calls_used,
        budget_call_cap=args.call_cap,
        partial=partial,
        partial_reason=partial_reason,
        params=DeepScreenParams(),
    )
    snapshot = replace(
        snapshot,
        failures=tuple(
            sorted([*snapshot.failures, *failures], key=lambda item: item.symbol)
        ),
    )

    triggers: tuple[DeepAnalysisTrigger, ...] = ()
    if not args.no_trigger:
        policy = AnalysisTriggerPolicy(
            top_n=args.trigger_top_n,
            max_analysis_age_days=args.analysis_max_age_days,
            daily_cap=args.trigger_daily_cap,
        )
        # The current analyses' identities only (a bucket at a time in the lake's reader) — not
        # every document of both markets parsed (memory inventory §2 #1·#2).
        analysis_pit = {
            str(row["symbol"]): str(row["pit_cutoff"])
            for row in CompanyAnalysisStore(args.observe_dir).index(_MARKET)
        }
        job_store = AnalyzeSymbolJobStore(args.state_dir)
        plans = plan_analysis_triggers(
            snapshot.rows,
            analysis_pit_by_symbol=analysis_pit,
            jobs=job_store.load_all().jobs,
            now=now,
            policy=policy,
        )
        triggers = submit_analysis_triggers(
            args.state_dir, plans, now=now, policy=policy
        )
        snapshot = replace(snapshot, triggers=triggers)

    out_path = save_core_screen_deep_snapshot(snapshot, observe_dir=args.observe_dir)
    print(
        f"core screen deep {snapshot.trading_date}: 대상 {len(snapshot.requested_symbols)} · "
        f"등재 {snapshot.ranked_count} · 실패 {len(snapshot.failures)} · "
        f"DART 콜 {snapshot.budget_calls_used}/{snapshot.budget_call_cap} → {out_path}"
    )
    if target_error:
        print(f"  포폴 목표 원장 판독 문제: {target_error}")
    if snapshot.partial:
        print(f"  부분 수집: {snapshot.partial_reason}")
    failure_counts = snapshot.failure_reason_counts()
    if failure_counts:
        print(
            "  실패 사유 상위: "
            + ", ".join(f"{k} {v}" for k, v in list(failure_counts.items())[:6])
        )
    flag_counts = snapshot.flag_counts()
    if flag_counts:
        print("  정본화 태그: " + ", ".join(f"{k} {v}" for k, v in flag_counts.items()))
    if args.print_top > 0:
        _print_top(snapshot, args.print_top)
    if triggers:
        created = [t for t in triggers if t.state == TRIGGER_CREATED]
        print(
            f"분석 자동 트리거: 생성 {len(created)} · 건너뜀 {len(triggers) - len(created)} "
            f"(소비: .venv/bin/python scripts/analyze_stock.py --next-pending)"
        )
        for trigger in triggers:
            print(f"  {trigger.state:<7} {trigger.symbol} {trigger.name[:10]:<12} {trigger.reason}")

    if args.skip_forward:
        print("forward 측정 생략(--skip-forward)")
        return 0

    cache = KrLakeDailyBars(args.lake_root)
    calendar = cache.load_cached_trading_days(limit=_CALENDAR_LOOKBACK_DAYS)
    if not calendar:
        print("lake KR 일봉이 비어 forward 재생을 건너뜁니다(2층 스냅샷은 이미 저장됨).")
        return 0
    rebuild = rebuild_forward_report(
        cache=cache,
        calendar=calendar,
        generated_at_utc=now.isoformat(),
        observe_dir=args.observe_dir,
        analysis_root=args.analysis_root,
        learning_dir=args.learning_dir,
        market=_MARKET,
        horizons=DEFAULT_HORIZONS,
    )
    print(
        f"forward 재생: 등재일 {len(rebuild.report.evaluations)} · 판정 {rebuild.measured_cells} · "
        f"미도래 {rebuild.pending_cells} → {rebuild.path}"
    )
    for evaluation in rebuild.report.evaluations:
        for horizon in evaluation.horizons:
            if horizon.status != STATUS_MEASURED:
                continue
            deep_section = horizon.cross_section(
                BASIS_NEXT_OPEN_TO_CLOSE, score_layer=LAYER_2
            )
            if deep_section is not None and deep_section.rank_ic is not None:
                print(
                    f"  {evaluation.screen_date} +{horizon.horizon_days}d 2층 rank-IC "
                    f"{deep_section.rank_ic:+.4f} (표본 {deep_section.n}/{deep_section.listed})"
                )
    return 0


def _print_top(snapshot: CoreScreenDeepSnapshot, count: int) -> None:
    """상위 표 — **1층 대비 무엇이 바뀌었는지**를 같은 줄에 둔다(신구 병기)."""
    header = (
        f"{'순위':>3} {'종목':<8} {'이름':<12} {'2층':>6} {'1층':>6} {'1층순위':>7} "
        f"{'E/P(1층→TTM)':>20} {'B/P(역산→지배주주)':>22} {'GP/A':>7} {'태그'}"
    )
    print(header)
    print("-" * 120)
    for rank, row in enumerate(snapshot.rows[:count], start=1):
        deep_ep = row.axis_values.get(DEEP_AXIS_EARNINGS_YIELD)
        deep_bp = row.axis_values.get(DEEP_AXIS_BOOK_TO_PRICE)
        gpa = row.axis_values.get(DEEP_AXIS_GROSS_PROFIT_TO_ASSETS)

        def fmt(value: float | None, digits: int = 3) -> str:
            return "—" if value is None else f"{value:.{digits}f}"

        print(
            f"{rank:>3} {row.symbol:<8} {row.name[:6]:<12} "
            f"{row.composite_score:6.1f} "
            f"{(row.layer1_score if row.layer1_score is not None else 0):6.1f} "
            f"{(row.layer1_rank or 0):>7} "
            f"{fmt(row.layer1_earnings_yield):>9}→{fmt(deep_ep):<10} "
            f"{fmt(row.layer1_book_to_price):>10}→{fmt(deep_bp):<10} "
            f"{fmt(gpa):>7} {','.join(row.flags)}"
        )


if __name__ == "__main__":
    raise SystemExit(main())
