#!/usr/bin/env python3
"""EOD 섹터 자금흐름 배치 — 장마감 후 전 유니버스 종목별 투자자 순매수를 업종으로 합산.

KIS 에 섹터-레벨 투자자 TR 이 없어(2026-08-01 공식 repo 실조회), 유일 경로는 종목별 투자자
순매수(``fetch_kis_investor_flow`` = TR FHKST01010900, **무계좌 quote**)를 업종 분류로 합산하는
것이다. 투자자 순매수는 일 단위 지표라 장중 실시간이 불요 — 하루 1회 EOD 배치로 충분하고, 스캔이
회피한 전-유니버스 호출을 오프아워에 몰아서 한다.

read-only: 주문/잔고 능력 0의 quote-only 키(``KIS_QUOTE_*``)만 쓴다. 산출 = ``sector_flow.v1``
snapshot atomic write. launchd plist 활성화·실제 라이브 실행은 대표님 승인 대상(security.md).

- 순수 조립(``build_sector_flow_snapshot``)은 fetch 를 주입받아 오프라인 테스트된다.
- ``--kis-env-file`` 미지정이면 no-op exit 0(라이브 전유니버스 호출을 우발 실행하지 않는다).

수동 1회(승인 후):
  .venv/bin/python scripts/run_eod_sector_flow.py --kis-env-file env/trade.env
"""
from __future__ import annotations

import argparse
import sys
import time
from collections.abc import Callable, Sequence
from datetime import datetime
from pathlib import Path

_REPO = Path(__file__).resolve().parent.parent
if str(_REPO) not in sys.path:
    sys.path.insert(0, str(_REPO))

from stockbot.markets.kr.calendar.market_session import KST as _KST  # noqa: E402
from stockbot.markets.kr.market_context.sector_flow import (  # noqa: E402
    SectorFlowSnapshot,
    aggregate_sector_flow,
)
from stockbot.markets.kr.sources.kis_sector_master import KisSectorTaxonomy  # noqa: E402
from stockbot.shared.paths import sector_flow_snapshot_path  # noqa: E402
from stockbot.shared.utils.atomic_json import write_json  # noqa: E402
from stockbot.shared.utils.file_lock import try_lock_exclusive  # noqa: E402
from stockbot.shared.utils.time_utils import market_trading_date  # noqa: E402
from stockbot.strategies.signals.flow_signals.supply_flow import InvestorFlowDay  # noqa: E402

_MARKET = "KR"


def _row_for_date(days: Sequence[InvestorFlowDay], yyyymmdd: str) -> InvestorFlowDay | None:
    """해당 완성일의 flow 만 고른다(다른 날짜를 오늘로 둔갑시키지 않는다)."""
    for day in days:
        if day.date == yyyymmdd:
            return day
    return None


def build_sector_flow_snapshot(
    *,
    taxonomy: KisSectorTaxonomy,
    fetch_flow: Callable[[str], Sequence[InvestorFlowDay]],
    market: str,
    data_date: str,
    asof: str,
    calls_per_sec: float | None = None,
    sleep: Callable[[float], None] = time.sleep,
    on_error: Callable[[str, Exception], None] | None = None,
) -> SectorFlowSnapshot:
    """유니버스(taxonomy)를 순회하며 종목별 flow 를 취득해 업종 합산 snapshot 을 만든다.

    ``fetch_flow`` 는 종목코드 → 최근 투자자 flow 시퀀스(라이브=KIS, 테스트=fake). 종목별 실패는
    삼키되(``on_error`` 로 관측) 해당 종목만 결측 처리 — 전체 배치를 죽이지 않는다(fail-soft).
    ``calls_per_sec`` 지정 시 호출 간 최소 간격을 둔다(전유니버스 rate-limit 페이싱).
    """
    yyyymmdd = data_date.replace("-", "")
    interval = 1.0 / calls_per_sec if calls_per_sec and calls_per_sec > 0 else 0.0
    flows: dict[str, InvestorFlowDay] = {}
    for code, row in taxonomy.rows.items():
        if not row.sector or row.blank_reason:
            continue  # 업종 미부여 종목은 조회하지 않는다(콜 절약 + 합산 제외 대상)
        try:
            days = fetch_flow(code)
        except Exception as exc:  # 종목 단위 실패는 결측으로 — 전체를 죽이지 않음
            if on_error is not None:
                on_error(code, exc)
            days = ()
        matched = _row_for_date(days, yyyymmdd)
        if matched is not None:
            flows[code] = matched
        if interval:
            sleep(interval)
    return aggregate_sector_flow(
        market=market, data_date=data_date, asof=asof, taxonomy=taxonomy, flows=flows,
    )


def main(argv: list[str] | None = None) -> int:
    p = argparse.ArgumentParser(description="EOD 섹터 자금흐름 배치")
    p.add_argument("--date", default=None, help="대상 거래일 YYYY-MM-DD(미지정=오늘 KST 완성일)")
    p.add_argument(
        "--kis-env-file", default=None,
        help="KIS_QUOTE_* 무계좌 quote env. 미지정=no-op(라이브 전유니버스 호출 우발 실행 방지)",
    )
    p.add_argument("--calls-per-sec", type=float, default=8.0, help="전유니버스 호출 페이싱 상한")
    args = p.parse_args(argv)

    if not args.kis_env_file:
        print("no --kis-env-file — skip(라이브 전유니버스 호출은 승인된 quote env 로만). exit 0")
        return 0

    # 라이브 배선은 승인 실행 지점에서만 import 한다(무env 실행이 여기까지 오지 않음).
    from stockbot.markets.kr.sources.kis_quote_feed import build_quote_client
    from stockbot.markets.kr.sources.kis_sector_master import load_or_build_taxonomy
    from stockbot.markets.kr.sources.kis_supply_short_providers import fetch_kis_investor_flow
    from stockbot.shared.paths import (
        kis_sector_master_cache_path,
        kis_sector_names_cache_path,
        resolve_observe_dir,
        resolve_state_dir,
    )
    from stockbot.shared.utils.env_loader import load_env

    data_date = args.date or market_trading_date(_MARKET)
    asof = datetime.now(_KST).isoformat()
    settings = load_env(args.kis_env_file)
    client = build_quote_client(settings)  # 무계좌 quote(KisQuoteOnlyConfig — 주문/잔고 구조적 불가)
    state_dir = resolve_state_dir(settings)
    state_dir.mkdir(parents=True, exist_ok=True)
    lock_handle = (state_dir / ".sector_flow_refresh.lock").open("a+")
    if not try_lock_exclusive(lock_handle, nonblocking=True):
        lock_handle.close()
        print("sector_flow refresh already running — skip duplicate. exit 0")
        return 0
    taxonomy = load_or_build_taxonomy(
        master_cache_path=kis_sector_master_cache_path(state_dir),
        names_cache_path=kis_sector_names_cache_path(state_dir),
        client=client,
    )
    if taxonomy is None:
        print("sector taxonomy unavailable — skip(분류 없이는 섹터 합산 불가). exit 0")
        return 0

    yyyymmdd = data_date.replace("-", "")

    def fetch_flow(code: str) -> Sequence[InvestorFlowDay]:
        return fetch_kis_investor_flow(client, code, yyyymmdd, yyyymmdd)

    errors: list[str] = []
    snapshot = build_sector_flow_snapshot(
        taxonomy=taxonomy, fetch_flow=fetch_flow, market=_MARKET,
        data_date=data_date, asof=asof, calls_per_sec=args.calls_per_sec,
        on_error=lambda code, exc: errors.append(code),
    )
    if snapshot.covered_count == 0:
        print(
            "sector_flow covered 0 — 기존 last-good 스냅샷 유지(빈 결과로 덮어쓰지 않음).",
            file=sys.stderr,
        )
        return 2
    out_path = sector_flow_snapshot_path(resolve_observe_dir(settings), market=_MARKET)
    write_json(out_path, snapshot.to_dict())
    print(
        f"sector_flow {data_date}: {len(snapshot.sectors)}섹터 · "
        f"covered {snapshot.covered_count}/{snapshot.universe_count} · "
        f"fetch 실패 {len(errors)}종목 → {out_path}"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
