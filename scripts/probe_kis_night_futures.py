#!/usr/bin/env python3
"""KRX 야간선물(코스피200) 시세 probe — ``FHMIF10000000`` + ``FID_COND_MRKT_DIV_CODE=CM`` (read-only).

**배경**: KRX 자체 야간세션(2025-06-09~, 평일 18:00~익일 05:00 KST)은 정규장과 **같은 종목코드**를
쓰고 시장구분코드만 ``CM``(야간선물)/``EU``(야간옵션)으로 바뀐다. 정규장 조회는 ``F`` 다.

**종목코드**: 저장소 구 probe(`probe_kis_domestic_futures.py`)는 ``101W09`` 형을 시도해 전 필드
공백을 받고 "코드 체계 미확정"으로 남겼다. KIS 선물 마스터(``fo_idx_code_mts.mst``) 실측 결과
권위 코드는 **6자리 ``A01609``** 형이다 — ``A01`` + 연도 끝자리 + 결제월 2자리. 근월물 산출은
:func:`stockbot.markets.kr.sources.kr_night_futures.near_month_futures_code` 가 SSOT 이며(3·6·9·12월물 ·
만기 = 둘째 목요일 · 만기일 15:45 롤오버) 이 스크립트는 그 함수를 그대로 부른다(이원화 금지).

**판정** — 응답으로만 판단한다(추측 금지):
  · rt_cd=0 + ``futs_prpr`` 유효      → 사용 가능(surface_export 의 ``kr_night_live`` 가 소비)
  · rt_cd=0 + output1 전 필드 공백    → 코드/시장구분 불일치 또는 **세션 밖**(야간세션 전후)
  · 권한 계열 오류                    → 해당 시세 신청 필요

⚠️ 모의(paper) 서버는 선물옵션 TR 을 제공하지 않는다 → **quote 전용 prod 앱키**(``KIS_QUOTE_*``
quote-split, 계좌 필드 없음 = 주문 구조적 불가)로만 조회된다. ``build_quote_client`` 가 그
네임스페이스를 1순위로 쓴다.

⚠️ 가동 중 러너와 앱키 rate-limit 을 공유한다(프로세스 전역) — 호출을 최소로 유지한다.
"""
from __future__ import annotations

import argparse
import json
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))

from stockbot.markets.kr.sources.kis_quote_feed import build_quote_client
from stockbot.markets.kr.sources.kr_night_futures import (
    NIGHT_FUTURES_PATH,
    NIGHT_FUTURES_TR,
    FuturesContract,
    near_month_futures_contract,
    night_session_state,
    parse_kis_night_futures,
)
from stockbot.shared.utils.env_loader import TraderEnvGuard, load_env
from stockbot.shared.utils.time_utils import utc_now

# (라벨, FID_COND_MRKT_DIV_CODE) — CM=야간선물 세션, F=정규장 세션(코드 체계 대조용).
_MARKET_CODES: tuple[tuple[str, str], ...] = (
    ("야간선물(CM)", "CM"),
    ("정규장 선물(F)", "F"),
)


def _dump_outputs(payload: dict) -> None:
    for key in ("output1", "output2", "output3"):
        block = payload.get(key)
        if isinstance(block, dict):
            filled = {k: v for k, v in block.items() if v not in (None, "")}
            print(f"    {key}: 필드 {len(block)}개 · 값있음 {len(filled)}개")
            if filled:
                print(f"      {json.dumps(filled, ensure_ascii=False)}")
            else:
                print(f"      전 필드 공백. 필드명: {list(block)}")
        elif block is not None:
            print(f"    {key}: {type(block).__name__}")


def probe(env_file: str, code: str | None, markets: tuple[str, ...]) -> int:
    settings = load_env(env_file)
    TraderEnvGuard.check(settings)
    client = build_quote_client(settings)

    now = utc_now()
    contract = near_month_futures_contract(now)
    if code:
        contract = FuturesContract(code=code, yyyymm=contract.yyyymm, expiry_kst=contract.expiry_kst)
    print(f"기준시각(UTC) {now.isoformat()} · 근월물 {contract.code}({contract.yyyymm}) · "
          f"만기 {contract.expiry_kst.date()} · 야간세션 {night_session_state(now)} · "
          f"quote env={client.config.env}")

    ok = False
    for label, mrkt in _MARKET_CODES:
        if mrkt not in markets:
            continue
        print(f"\n=== {label} · TR={NIGHT_FUTURES_TR} · DIV={mrkt} · ISCD={contract.code} ===")
        try:
            payload = client.query(
                tr_id=NIGHT_FUTURES_TR,
                path=NIGHT_FUTURES_PATH,
                params={"FID_COND_MRKT_DIV_CODE": mrkt, "FID_INPUT_ISCD": contract.code},
            )
        except Exception as exc:
            print(f"  {type(exc).__name__}: {str(exc)[:160]}")
            continue
        print(f"  rt_cd={payload.get('rt_cd')} msg_cd={payload.get('msg_cd')} "
              f"msg1={str(payload.get('msg1'))[:60]}")
        _dump_outputs(payload)
        quote = parse_kis_night_futures(payload, contract=contract, market_div=mrkt, now=now)
        if quote is None:
            print("  → 파서 판정: 사용 가능한 선물 시세 없음(공백 또는 신원 불일치 — 날조 0).")
            continue
        ok = True
        print(f"  → 파서 판정: {quote.contract_code}({quote.contract_name}) 현재가={quote.price} "
              f"기준가={quote.base_price} 등락={quote.change} ({quote.change_pct}%) "
              f"최종거래일={quote.last_trade_date} 세션={quote.session_state}")
        print(f"     검산: {quote.price} - {quote.base_price} = "
              f"{None if quote.base_price is None else round(quote.price - quote.base_price, 4)} "
              f"(응답 등락 {quote.change}) · 기준={quote.change_basis}")

    print("\n=== 판정 ===")
    print("사용 가능 — 위 조합으로 야간선물 시세 조회됨" if ok else
          "미확정/세션 밖 — 유효 가격 없음(야간세션 평일 18:00~05:00 KST 안에서 재확인)")
    return 0 if ok else 1


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--env-file", default="env/trade.env")
    ap.add_argument("--code", default=None, help="종목코드 강제(미지정 = 근월물 자동 산출)")
    ap.add_argument("--markets", nargs="*", default=["CM", "F"],
                    help="시장구분코드 (CM=야간 · F=정규장)")
    a = ap.parse_args()
    return probe(a.env_file, a.code, tuple(a.markets))


if __name__ == "__main__":
    raise SystemExit(main())
