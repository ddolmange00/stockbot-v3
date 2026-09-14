"""KIS 09:00 첫봉 동시호가 물량 probe — S01 plan lock 해소 (원칙 A·1회성 read-only).

질문 2개(flow/13_strategies/S01_orb/research/01_kr_specifics.md Q5):
  Q-a. 08:30~09:00 동시호가 누적 체결량이 분봉 계열에 포함되는가(= 첫봉 귀속)?
       판정: Σ(분봉 volume, 09:00~anchor) vs inquire-price acml_vol(누적거래량) 대조.
       합≈누적(오차 <2%) → 동시호가 물량이 분봉 안에 있음(사실상 첫봉). 큰 결손 → 미할당.
  Q-b. `stck_cntg_hour` 는 봉 시작 시각인가 종료 시각인가?
       판정: 첫 봉 라벨(090000=시작 vs 090100=종료) + 최신 봉 라벨 vs 현재 시각.

주문 없음(read-only)·키 미출력. 장중(평일 09:05~15:20 KST) 실행 전제.

실행: .venv/bin/python -m scripts.probe_kis_auction_firstbar [SYMBOL ...]
"""
from __future__ import annotations

import statistics
import sys
from datetime import datetime

from stockbot.markets.kr.sources.kis_quote_feed import (
    build_quote_client,
    fetch_intraday_minute_bars,
)
from stockbot.shared.utils.env_loader import TraderEnvGuard, load_env

_PRICE_PATH = "/uapi/domestic-stock/v1/quotations/inquire-price"
_DEFAULT_SYMBOLS = ("005930", "000660", "035720")
from stockbot.markets.kr.calendar.market_session import (  # noqa: E402
    KST as _KST,
)


def _acml_vol(client, symbol: str) -> float | None:
    """inquire-price 누적거래량(acml_vol). 실패 시 None(판정 불가로 정직 표기)."""
    payload = client.query(
        tr_id=client.config.tr_ids.price,
        path=_PRICE_PATH,
        params={"FID_COND_MRKT_DIV_CODE": "J", "FID_INPUT_ISCD": symbol},
    )
    out = payload.get("output") if isinstance(payload, dict) else None
    if not isinstance(out, dict):
        return None
    try:
        v = float(out.get("acml_vol"))
    except (TypeError, ValueError):
        return None
    return v if v > 0 else None


def _probe_symbol(client, symbol: str, anchor_hhmmss: str, market_div: str) -> bool:
    # max_pages=2: 09:0x 앵커에서 60봉이면 오늘 개장 커버 충분. stop_at 플로어는 time-of-day
    # 기준이라 전 거래일 오후(>090000)로 넘어가면 다시 뚫린다(실측 07-06: J 가 금요일 전장까지
    # 391봉 페이지). 페이지 상한 + 아래 당일 날짜 필터가 이중 방어.
    bars = fetch_intraday_minute_bars(
        client, symbol, anchor_hhmmss=anchor_hhmmss, stop_at_hhmmss="090000",
        market_div=market_div, max_pages=2,
    )
    # ①당일 봉만(과거일 혼입 차단) ②KRX 09:00 동시호가 판정은 09:00 이상 봉만
    # (UN 통합 계열엔 NXT 프리마켓 08:00~ 봉이 섞인다 — 라벨 기준 절단은 명시 가정).
    today = datetime.now(_KST).date()
    bars = [
        b for b in bars
        if b.timestamp.date() == today and b.timestamp.strftime("%H%M%S") >= "090000"
    ]
    if not bars:
        print(f"[{symbol}/{market_div}] 분봉 0건(장전/휴장?) — 판정 불가")
        return False

    first = bars[0]
    rest_vols = [b.volume for b in bars[1:] if b.volume is not None and b.volume > 0]
    med_rest = statistics.median(rest_vols) if rest_vols else None
    ratio = (first.volume / med_rest) if (first.volume and med_rest) else None

    minute_sum = sum(b.volume for b in bars if b.volume is not None)
    acml = _acml_vol(client, symbol)
    # 분봉 anchor 이후 체결분은 acml 에 더 들어있을 수 있으므로 acml >= minute_sum 이 정상.
    # 결손율 = (acml - Σ분봉)/acml. 동시호가 물량(통상 일량의 수% 이상)이 빠졌다면 크게 양수.
    deficit_pct = ((acml - minute_sum) / acml * 100.0) if acml else None

    first_label = first.timestamp.strftime("%H%M%S")
    last_label = bars[-1].timestamp.strftime("%H%M%S")
    now_kst = datetime.now(_KST).strftime("%H%M%S")

    print(f"[{symbol}/{market_div}] bars={len(bars)} 첫봉라벨={first_label} "
          f"마지막봉라벨={last_label} (now={now_kst})")
    print(f"   첫봉 vol={first.volume:,.0f}  이후 중앙값={med_rest:,.0f}" if med_rest else
          f"   첫봉 vol={first.volume}  이후 표본 부족")
    if ratio is not None:
        print(f"   첫봉/중앙값 배율={ratio:.1f}x")
    if deficit_pct is not None:
        print(f"   Σ분봉={minute_sum:,.0f} vs acml_vol={acml:,.0f} → 결손율={deficit_pct:.2f}%")
    else:
        print(f"   Σ분봉={minute_sum:,.0f} vs acml_vol=미확인 → 결손 판정 불가")
    return True


def main() -> int:
    symbols = sys.argv[1:] or list(_DEFAULT_SYMBOLS)
    settings = load_env("env/trade.env")
    TraderEnvGuard.check(settings)
    client = build_quote_client(settings)
    anchor = datetime.now(_KST).strftime("%H%M") + "00"

    print(f"[auction-probe] {len(symbols)}종목 — 분봉 09:00~{anchor} + acml_vol 대조 (read-only)")
    ok = []
    for market_div in ("J", "UN"):
        print(f"── market_div={market_div} ({'KRX-only(acml_vol 과 동일 분모)' if market_div == 'J' else 'KRX+NXT 통합(프리마켓 혼입 관찰용)'})")
        ok += [_probe_symbol(client, s, anchor, market_div) for s in symbols]
    return 0 if all(ok) and any(ok) else 1


if __name__ == "__main__":
    sys.exit(main())
