"""KIS 호가단위 probe — `engine/shared/utils/kr_tick.py` 표를 라이브 KIS 호가 격자로 확정 (원칙 A).

배경: kr_tick.py의 호가단위 표는 문서(2023-01-25 개편 공지 2 출처)로 검증했으나, **최종 권위는
KIS가 실제로 쓰는 격자**다. 이 probe는 read-only 호가(orderbook) 조회로 종목별 호가 사다리(askp1..10·
bidp1..10)의 **연속 레벨 간격**을 읽어, 그 간격이 `kr_tick_size(가격)`과 일치하는지 실측 대조한다.
주문은 전혀 내지 않는다(read-only). 가격/호가는 공개정보·KIS 키는 미출력.

⚠️ **장중에만 유효**: 장 마감/휴장이면 호가 사다리가 비거나 stale → 평일 09:00~15:20 KST에 실행.

실행: .venv/bin/python -m scripts.probe_kis_tick [SYMBOL ...]
기본 종목: 가격대를 넓게 커버하도록 유동 대형주 몇 종(관측된 실제 가격대로 밴드 자동 판정 — 가격 가정 안 함).
"""
from __future__ import annotations

import sys
from itertools import pairwise

from engine.shared.utils.env_loader import DiscordEnvGuard, load_env
from engine.shared.utils.kr_tick import kr_tick_size
from v3_discord.scanner.datasources.kis_quote_feed import build_quote_client

_ORDERBOOK_PATH = "/uapi/domestic-stock/v1/quotations/inquire-asking-price-exp-ccn"

# 가격대를 넓게 커버할 유동 대형주(밴드는 관측 가격으로 판정 — 종목 가격대 가정 금지, 원칙 A).
_DEFAULT_SYMBOLS = ("005930", "000660", "035720", "005380", "207940")


def _ladder(book: dict, prefix: str) -> list[float]:
    """askp1..10 또는 bidp1..10 → 유효 양수 가격 리스트(파싱 실패/0 제외)."""
    out: list[float] = []
    for i in range(1, 11):
        raw = book.get(f"{prefix}{i}")
        try:
            p = float(raw)
        except (TypeError, ValueError):
            continue
        if p > 0:
            out.append(p)
    return out


def _spacings(levels: list[float]) -> list[int]:
    """연속 레벨 간 절대 간격(정수 원). 정렬 후 인접 차분의 양수만."""
    s = sorted(set(levels))
    return [round(b - a) for a, b in pairwise(s) if b > a]


def _check_symbol(client, tr_book: str, symbol: str) -> bool:
    params = {"FID_COND_MRKT_DIV_CODE": "J", "FID_INPUT_ISCD": symbol}
    payload = client.query(tr_id=tr_book, path=_ORDERBOOK_PATH, params=params)
    rows = payload.get("output1")
    book = rows[0] if isinstance(rows, list) and rows else rows
    if not isinstance(book, dict):
        print(f"[{symbol}] output1 아님(장 마감?): rt_cd={payload.get('rt_cd')} msg={payload.get('msg1')!r}")
        return False

    asks = _ladder(book, "askp")
    bids = _ladder(book, "bidp")
    levels = sorted(set(asks + bids))
    if len(levels) < 2:
        print(f"[{symbol}] 호가 레벨 부족(장 마감/유동성?): asks={asks} bids={bids}")
        return False

    ref_price = asks[0] if asks else bids[0]   # 최우선 호가 = 현재 가격대
    expected = kr_tick_size(ref_price)
    spacings = _spacings(levels)
    # 밴드 경계가 사다리 안에 끼면 간격이 둘로 나뉠 수 있으므로, 각 간격을 그 구간 시작가의 tick과 대조.
    sorted_levels = sorted(set(levels))
    mismatches = []
    for a, b in pairwise(sorted_levels):
        gap = round(b - a)
        exp = kr_tick_size(a)
        if gap != exp and gap > 0:
            mismatches.append((a, b, gap, exp))

    ok = not mismatches
    verdict = "PASS" if ok else "❌MISMATCH"
    print(f"[{symbol}] {verdict} 최우선가≈{ref_price:.0f} 기대tick={expected} 관측간격={spacings}")
    for a, b, gap, exp in mismatches:
        print(f"   ⚠️ {a:.0f}→{b:.0f}: 관측 {gap} ≠ 표 {exp} (kr_tick.py 표 재검 필요)")
    return ok


def main() -> int:
    symbols = sys.argv[1:] or list(_DEFAULT_SYMBOLS)
    settings = load_env("env/discord.env")
    DiscordEnvGuard.check(settings)
    client = build_quote_client(settings)
    tr_book = client.config.tr_ids.orderbook

    print(f"[tick-probe] {len(symbols)}종목 호가 격자 대조 (tr={tr_book}, read-only·장중 전용)")
    results = [_check_symbol(client, tr_book, s) for s in symbols]
    all_ok = all(results) and any(results)
    print(f"[done] {sum(1 for r in results if r)}/{len(symbols)} PASS — "
          f"{'표 확정(라이브 적용 OK)' if all_ok else '⚠️ 불일치/관측불가 → kr_tick.py 재검 또는 장중 재실행'}")
    return 0 if all_ok else 1


if __name__ == "__main__":
    sys.exit(main())
