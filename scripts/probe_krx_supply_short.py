#!/usr/bin/env python3
"""KRX 수급(투자자 순매수)·공매도 잔고 라이브 probe (read-only).

**목적**(2026-07-21): supply/short provider 구현 전에 **파서가 지금도 유효한지** 확인한다.
파서 컬럼은 2026-05-31 authed probe 로 확정됐으나 그 뒤 KRX 응답이 바뀌었을 수 있다(원칙 A —
과거 실측을 현재 사실로 가정하지 않는다). 또한 **as-of 지연**(공시 T+N)을 실측해 신호가
"오늘 데이터인 척" 하지 않도록 실제 최신 날짜를 확인한다.

read-only·비밀 미출력. KRX MDC 는 로그인 세션이 필요하므로 authenticate_krx 를 먼저 호출한다.
"""
from __future__ import annotations

import argparse
import sys
from datetime import timedelta
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))

from trade.observe.providers.krx_investor_flow import fetch_investor_flow  # noqa: E402
from trade.observe.providers.krx_session import KrxAuthError, authenticate_krx  # noqa: E402
from trade.observe.providers.krx_short_interest import fetch_short_balance  # noqa: E402
from trade.shared.market_session import KST as _KST  # noqa: E402
from trade.shared.utils.env_loader import load_env  # noqa: E402


def probe(env_file: str, ticker: str, days: int) -> int:
    from datetime import datetime

    settings = load_env(env_file)
    try:
        authenticate_krx(settings)
    except KrxAuthError as exc:
        print(f"❌ KRX 로그인 실패 — {exc}")
        return 1

    today = datetime.now(_KST)
    todate = today.strftime("%Y%m%d")
    fromdate = (today - timedelta(days=days)).strftime("%Y%m%d")
    print(f"=== KRX 수급·공매도 probe (ticker={ticker}, {fromdate}~{todate}) ===")

    ok = True
    try:
        flows = fetch_investor_flow(ticker, fromdate, todate)
        print(f"[수급] {len(flows)}일치 수신")
        for d in flows[-3:]:
            print(f"    {d}")
        if flows:
            print(f"    → 최신 데이터 날짜 = {getattr(flows[-1], 'date', '?')} (오늘={todate})")
        else:
            ok = False
    except Exception as exc:  # noqa: BLE001 — 발견 probe: 실패를 그대로 보고
        print(f"[수급] ❌ {type(exc).__name__}: {str(exc)[:140]}")
        ok = False

    try:
        shorts = fetch_short_balance(ticker, fromdate, todate)
        print(f"[공매도] {len(shorts)}일치 수신")
        for d in shorts[-3:]:
            print(f"    {d}")
        if shorts:
            print(f"    → 최신 데이터 날짜 = {getattr(shorts[-1], 'date', '?')} (오늘={todate})")
        else:
            ok = False
    except Exception as exc:  # noqa: BLE001
        print(f"[공매도] ❌ {type(exc).__name__}: {str(exc)[:140]}")
        ok = False

    print("\n=== 판정 ===")
    print("✅ 파서 유효 — provider 구현 가능" if ok else
          "❌ 데이터 없음/파서 불일치 — provider 구현 전 재조사 필요")
    return 0 if ok else 1


def main() -> int:
    ap = argparse.ArgumentParser(description="KRX 수급·공매도 라이브 probe (read-only)")
    ap.add_argument("--env-file", default="env/trade.env")
    ap.add_argument("--ticker", default="005930")
    ap.add_argument("--days", type=int, default=20)
    a = ap.parse_args()
    return probe(a.env_file, a.ticker, a.days)


if __name__ == "__main__":
    raise SystemExit(main())
