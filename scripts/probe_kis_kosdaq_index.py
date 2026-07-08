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

from engine.discovery.providers.kis_quote_feed import build_quote_client
from engine.market_context.kis_index_records import parse_index_daily_bars
from engine.shared.utils.env_loader import DiscordEnvGuard, load_env

_INDEX_PATH = "/uapi/domestic-stock/v1/quotations/inquire-daily-indexchartprice"


def main() -> int:
    settings = load_env("env/discord.env")
    DiscordEnvGuard.check(settings)
    client = build_quote_client(settings)
    tr = client.config.tr_ids.index_chart
    today = datetime.now().strftime("%Y%m%d")
    start = (datetime.now() - timedelta(days=30)).strftime("%Y%m%d")
    # 0001=KOSPI(참조·~2500). 후보: KOSDAQ는 KIS 관례상 1001로 추정되나 실측으로 확정.
    for label, iscd in [("KOSPI-ref", "0001"), ("cand-1001", "1001"), ("cand-2001", "2001")]:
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
            bars = parse_index_daily_bars(payload)
            latest = bars[-1].close if bars else None
            print(f"iscd={iscd} [{label}] rt_cd={rt} msg={msg!r} latest_close={latest} bars={len(bars)}")
        except Exception as exc:
            print(f"iscd={iscd} [{label}] ERROR {type(exc).__name__}: {exc}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
