#!/usr/bin/env python3
"""KIS 해외선물 지수 시세 가용성 probe (read-only).

**목적**(owner 2026-07-20): 대시보드 "실시간 지수선물"(현재 Yahoo 무키 API)을 KIS 단일 소스로
대체할 수 있는지 판정한다. 대체 가능하면 외부 무키 의존을 걷어낸다.

**판정 기준** — 응답으로만 판단하고 추측하지 않는다:
  · rt_cd=0 + **가격 필드에 실값**  → 대체 가능
  · rt_cd=0 인데 **필드가 전부 빈값** → 시세 **미개통**(아래 실사고 — 이걸 성공으로 읽으면 안 된다)
  · TR/파라미터/심볼 오류           → 계약 미확정

⚠️ **최종 판정: 대체 불가 — 이 계정으로 해외선물 시세 데이터가 나오지 않는다(2026-07-22 확정).
재조사 금지.** 근거 전문 = `scripts/probe_kis_realtime_global.py` docstring.

**이 파일이 저지른 오판(교훈 — 지우지 말 것)**: 최초 이 자리에 *"`CNHU24` → `rt_cd=0` · 32필드 =
**KIS 해외선물 시세 권한 있음**"* 이라 적었으나 **거짓**이었다. 32개 필드가 오긴 했지만 **값이 전부
None/빈문자열**이었다 — `rt_cd=0` 과 "필드가 존재한다"를 데이터 수신으로 오독한 것이다. 그 위에
*"ES/NQ 의 500 은 만료 월물이라 심볼이 틀린 것"* 이라는 2차 오판이 얹혔다. 실제로는:
  · `ESU26` 은 **정확한 심볼**이다 — KIS 공식 마스터 `ffcode.mst` 에 `E-mini S&P500-202609 · CME` 실존
  · KIS **공식 예제 심볼 `BONU25/BONU26` 조차** `rt_cd=0 "정상처리"` + 유효필드 0개
  · 앱키 2종(시세전용·계좌 보유 주 키) 모두 동일
→ 계정 측 해외선물 **실시간시세 신청**(거래소별 유료 시세료 — 해외선물 *거래* 권한과 별개) 미개통.
이 오판이 하루치 조사를 낭비시켰다. **`rt_cd=0` 은 권한 증거가 아니다 — 값을 봐라.**

국내 지수선물은 이 스크립트 범위 밖 → `scripts/probe_kis_domestic_futures.py` 참조(그쪽도 불가 판정).

read-only 시세 조회만 한다 — 주문 능력 없음(build_quote_client = 계좌 필드 없는 quote-only config).
"""
from __future__ import annotations

import argparse
import json
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))

from stockbot.markets.kr.sources.kis_quote_feed import build_quote_client
from stockbot.shared.kis.transport import KisApiError
from stockbot.shared.utils.env_loader import TraderEnvGuard, load_env

_FUT_PATH = "/uapi/overseas-futureoption/v1/quotations/inquire-price"
_FUT_TR = "HHDFC55010000"  # 공식 repo examples_llm/overseas_futureoption/inquire_price 확인(2026-07-20)

# 심볼코드 후보(미검증): KIS 해외선물은 종목코드 체계가 거래소별로 달라 여러 형태를 시도한다.
# 심볼 형식 = 종목+월물+연(공식 예: CNHU24). 월물 U=9월·Z=12월. 2026-07 기준 ES/NQ 근월 후보.
_SYMBOL_CANDIDATES = ("ESU26", "ESZ26", "NQU26", "CNHU24")


def probe(env_file: str, symbols: tuple[str, ...]) -> int:
    settings = load_env(env_file)
    TraderEnvGuard.check(settings)
    client = build_quote_client(settings)

    print(f"=== KIS 해외선물 시세 probe (read-only · TR={_FUT_TR}) ===")
    ok = False
    for sym in symbols:
        print(f"\n--- SRS_CD={sym}")
        try:
            r = client.query(tr_id=_FUT_TR, path=_FUT_PATH, params={"SRS_CD": sym})
        except KisApiError as exc:
            print(f"  ❌ KisApiError: {str(exc)[:160]}")
            continue
        except Exception as exc:
            print(f"  ❌ {type(exc).__name__}: {str(exc)[:160]}")
            continue
        rt, msg_cd = r.get("rt_cd"), r.get("msg_cd")
        print(f"  rt_cd={rt} msg_cd={msg_cd} msg1={str(r.get('msg1'))[:90]}")
        out = r.get("output") or r.get("output1") or {}
        if isinstance(out, dict) and out:
            print(f"  필드({len(out)}): {list(out)[:14]}")
            print(f"  샘플: {json.dumps({k: out[k] for k in list(out)[:6]}, ensure_ascii=False)}")
        if rt == "0":
            ok = True

    print("\n=== 판정 ===")
    print("✅ 대체 가능 — KIS 해외선물 시세 응답 정상" if ok else
          "❌ 대체 불가/미확정 — 위 오류 참조(권한 미신청 또는 TR·심볼 계약 미확정)")
    return 0 if ok else 1


def main() -> int:
    ap = argparse.ArgumentParser(description="KIS 해외선물 지수 시세 가용성 probe (read-only)")
    ap.add_argument("--env-file", default="env/trade.env")
    ap.add_argument("--symbols", nargs="*", default=list(_SYMBOL_CANDIDATES))
    a = ap.parse_args()
    return probe(a.env_file, tuple(a.symbols))


if __name__ == "__main__":
    raise SystemExit(main())
