"""KIS 호가(orderbook) depth probe — OFI(Order Flow Imbalance) 데이터경로 검증 (원칙 A).

read-only. inquire-asking-price-exp-ccn(FHKST01010200)이 paper에서 L1-10 호가 **가격+잔량**을
실제로 주는지(OFI는 잔량=size 필요) 필드명 실측. KIS 키는 미출력. 종목 가격/호가는 공개정보라 표본 OK.

실행: .venv/bin/python -m scripts.probe_kis_orderbook
"""
from __future__ import annotations

import sys

from engine.shared.utils.env_loader import DiscordEnvGuard, load_env
from v3_discord.scanner.datasources.kis_quote_feed import build_quote_client

_ORDERBOOK_PATH = "/uapi/domestic-stock/v1/quotations/inquire-asking-price-exp-ccn"


def main() -> int:
    settings = load_env("env/discord.env")
    DiscordEnvGuard.check(settings)
    client = build_quote_client(settings)
    tr_book = client.config.tr_ids.orderbook
    symbol = "005930"
    params = {"FID_COND_MRKT_DIV_CODE": "J", "FID_INPUT_ISCD": symbol}
    payload = client.query(tr_id=tr_book, path=_ORDERBOOK_PATH, params=params)

    print(f"[orderbook] tr={tr_book} rt_cd={payload.get('rt_cd')} msg={payload.get('msg1')!r}")
    rows = payload.get("output1")
    book = rows[0] if isinstance(rows, list) and rows else rows
    if not isinstance(book, dict):
        print(f"[orderbook] output1 not a dict: {type(book)}")
        return 2
    keys = sorted(book.keys())
    # depth price levels (bidp1..10 / askp1..10) and residual sizes (bidp_rsqn / askp_rsqn)
    bid_px = [k for k in keys if k.startswith("bidp") and k[4:].isdigit()]
    ask_px = [k for k in keys if k.startswith("askp") and k[4:].isdigit()]
    bid_sz = [k for k in keys if "bidp_rsqn" in k]
    ask_sz = [k for k in keys if "askp_rsqn" in k]
    print(f"[orderbook] total output1 keys: {len(keys)}")
    print(f"[orderbook] bid price levels: {bid_px}")
    print(f"[orderbook] ask price levels: {ask_px}")
    print(f"[orderbook] bid residual-size keys: {bid_sz}")
    print(f"[orderbook] ask residual-size keys: {ask_sz}")
    # sample L1-L3 values (public data)
    for i in (1, 2, 3):
        print(f"   L{i}: bidp{i}={book.get(f'bidp{i}')} bidp_rsqn{i}={book.get(f'bidp_rsqn{i}')} "
              f"askp{i}={book.get(f'askp{i}')} askp_rsqn{i}={book.get(f'askp_rsqn{i}')}")
    # totals (총잔량) if present
    tot = {k: book.get(k) for k in keys if "tot" in k.lower() and "rsqn" in k.lower()}
    print(f"[orderbook] total-residual keys: {tot}")
    print(f"[orderbook] ALL keys: {keys}")
    print("[done] orderbook probe 완료 (read-only, 키 미출력)")
    return 0


if __name__ == "__main__":
    sys.exit(main())
