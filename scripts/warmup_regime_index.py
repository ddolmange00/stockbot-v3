"""regime 지수 history warmup — KRX OpenAPI 로 264봉 bulk 백필해 디스크 캐시 채움 (I4·§14).

**out-of-band 운영 도구**: 러너(observe/order) 기동 **전** 1회 실행해 regime 캐시를 warmup 한다 —
런타임 bar_source 는 max_fetch 상한으로 tick 을 안 막지만(콜드=regime None inert), 이 CLI 는
max_fetch=None 으로 bulk(~264봉·수분) 을 채워 regime LABEL 을 즉시 활성화한다. 증분(재실행 시 신규일만).

키(KRX_OPENAPI_KEY)·값은 절대 출력하지 않는다(counts 만). read-only(지수 GET). 캐시=data/state.

실행: .venv/bin/python scripts/warmup_regime_index.py [--market KOSPI|KOSDAQ]
"""
from __future__ import annotations

import argparse
from datetime import UTC, datetime

from stockbot.markets.kr.market_context.krx_index_history import cache_to_bars, load_cache
from stockbot.markets.kr.sources.desk_collectors import build_krx_regime_bar_source
from stockbot.shared.paths import index_history_cache_path
from stockbot.shared.utils.env_loader import load_env
from stockbot.shared.utils.time_utils import market_trading_date

_IDX_NAME = {"KOSPI": "코스피", "KOSDAQ": "코스닥"}


def main(argv: list[str] | None = None) -> int:
    ap = argparse.ArgumentParser(description="regime 지수 history warmup (out-of-band bulk 백필)")
    ap.add_argument("--market", choices=("KOSPI", "KOSDAQ"), default="KOSPI")
    args = ap.parse_args(argv)

    settings = load_env("env/trade.env")   # KRX_OPENAPI_KEY = trade 데이터 키(런타임 observe 러너와 동일 소스)
    cache_path = index_history_cache_path(args.market)
    # max_fetch_per_call=None = bulk(264봉 warmup) — 이 CLI 전용(런타임은 소값).
    src = build_krx_regime_bar_source(
        settings, cache_path=cache_path, market=args.market,
        idx_name=_IDX_NAME[args.market], max_fetch_per_call=None,
        # Bulk warmup also repairs old None markers produced by a truncated KIS response window.
        retry_window_trading_days=400,
    )
    if src is None:
        print(f"[{args.market}] KRX_OPENAPI_KEY 미설정 — warmup 불가(env/trade.env 확인)")
        return 1

    td = market_trading_date("KR", datetime.now(UTC)).replace("-", "")
    src(td)  # bulk 백필 + 캐시 저장(수분)
    bars = cache_to_bars(load_cache(cache_path))
    n = len(bars)
    print(f"[{args.market}] warmup 완료 · 완료봉 {n} · regime LABEL {'활성(>=264)' if n >= 264 else f'미충족({n}<264·재실행/경과 필요)'}")
    print(f"  cache={cache_path}")
    if bars:
        print(f"  span {bars[0].date}..{bars[-1].date}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
