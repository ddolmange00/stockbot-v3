"""One-shot probe: KIS FID_INPUT_ISCD for the KOSDAQ composite index를 실측 확정.

배경: KOSPI 종합 = "0001" 라이브 확정(2026-06-03 probe·config.py:61). board-regime 승격(안 B)은
각 종목을 자기 보드 레짐으로 라우팅하는데, KOSDAQ 레짐 feed는 KIS의 KOSDAQ index_iscd가 필요하다.
pykrx 코드계(KOSPI=1001/KOSDAQ=2001·group-prefix)는 KIS FID 코드계와 **다르다** → 실측 필요.
env `KOSDAQ_INDEX_ISCD` 주입 전 이 probe로 rt_cd=0 + 지수레벨(KOSDAQ ~700-900 vs KOSPI ~2500-3200)
확정. 계좌 없는 quote 클라이언트·읽기전용 index 일봉 조회(주문/상태 무접촉·토큰캐시 공유).

실행: .venv/bin/python -m scripts.probe_kis_kosdaq_index
"""
from __future__ import annotations

from datetime import datetime, timedelta

from stockbot.markets.kr.market_context.kis_index_records import parse_index_daily_bars
from stockbot.markets.kr.market_context.kospi_regime import classify_kospi_state
from stockbot.markets.kr.sources.kis_quote_feed import build_quote_client
from stockbot.shared.utils.env_loader import TraderEnvGuard, load_env

_INDEX_PATH = "/uapi/domestic-stock/v1/quotations/inquire-daily-indexchartprice"


def main() -> int:
    settings = load_env("env/trade.env")
    TraderEnvGuard.check(settings)
    client = build_quote_client(settings)
    tr = client.config.tr_ids.index_chart
    today = datetime.now().strftime("%Y%m%d")
    start = (datetime.now() - timedelta(days=60)).strftime("%Y%m%d")
    # 0001=KOSPI(참조·확정). 1001=KOSDAQ(실측 확정·2026-07-08). 2001=KOSPI200.
    for label, iscd in [("KOSPI-ref", "0001"), ("KOSDAQ", "1001"), ("KOSPI200", "2001")]:
        params = {
            "FID_COND_MRKT_DIV_CODE": "U",
            "FID_INPUT_ISCD": iscd,
            "FID_INPUT_DATE_1": start,
            "FID_INPUT_DATE_2": today,
            "FID_PERIOD_DIV_CODE": "D",
        }
        try:
            payload = client.query(tr_id=tr, path=_INDEX_PATH, params=params)
            rt = payload.get("rt_cd")
            msg = str(payload.get("msg1", "")).strip()
            # 완료봉만(오늘 partial 제외) — feed 와 동일 규약.
            bars = [b for b in parse_index_daily_bars(payload) if b.date < today]
            latest = bars[-1].close if bars else None
            # feed 와 동일 규약: bull/sideways/bear 라벨 = classify_kospi_state(완료 OHLC 봉).
            # 60일 창(~40봉)은 canonical 264봉 미만이라 대개 None(honest) — iscd/지수레벨 확인이 목적.
            state = classify_kospi_state(bars)
            print(
                f"iscd={iscd} [{label}] rt_cd={rt} msg={msg!r} 완료봉={len(bars)} "
                f"최근종가={latest} 레짐={state}"
            )
        except Exception as exc:
            print(f"iscd={iscd} [{label}] ERROR {type(exc).__name__}: {exc}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
