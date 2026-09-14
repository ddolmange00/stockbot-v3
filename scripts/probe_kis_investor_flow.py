"""One-shot probe: FHPTJ04040000 앵커 의미론 수리(DK-1) 실측 확정.

배경: 시장별 투자자매매동향(일별) TR 을 구간(DATE_1=start, DATE_2=end)처럼 호출해
앵커가 과거에 잡혔고, window 필터 후 1행만 남아 ``kr_flow_state`` z-score(20일 창)가
영구 None 이었다(2026-08-16 진단·`market_context_fallback` fingerprint `...:1:kis` 실측).
공식 명세(open-trading-api examples_llm)는 "FID_INPUT_DATE_2 = 입력 날짜1과 동일날짜" —
수리 후(양쪽 end) 60일 창에 다행 시계열이 실제로 오는지 이 probe 로 확정한다.

계좌 없는 quote 클라이언트·읽기전용 board 별 1콜(총 2콜)·주문/상태 무접촉.

실행: .venv/Scripts/python.exe -m scripts.probe_kis_investor_flow
"""
from __future__ import annotations

from datetime import datetime, timedelta

from stockbot.markets.kr.sources.kis_market_investor_flow import fetch_kis_market_investor_flow
from stockbot.markets.kr.sources.kis_quote_feed import build_quote_client
from stockbot.shared.utils.env_loader import TraderEnvGuard, load_env


def main() -> int:
    settings = load_env("env/trade.env")
    TraderEnvGuard.check(settings)
    client = build_quote_client(settings)
    end = datetime.now().strftime("%Y%m%d")
    start = (datetime.now() - timedelta(days=60)).strftime("%Y%m%d")
    for board in ("KOSPI", "KOSDAQ"):
        try:
            days = fetch_kis_market_investor_flow(client, board, start, end)
            first = days[0].date if days else None
            last = days[-1].date if days else None
            print(
                f"{board}: rows={len(days)} range=[{first}..{last}] "
                f"(z-score 20일 창 충족={'YES' if len(days) >= 20 else 'NO'})"
            )
        except Exception as exc:
            print(f"{board}: ERROR {type(exc).__name__}: {exc}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
