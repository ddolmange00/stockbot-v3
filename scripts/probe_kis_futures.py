#!/usr/bin/env python3
"""KIS 해외선물 지수 시세 가용성 probe (read-only).

**목적**(owner 2026-07-20): 대시보드 "실시간 지수선물"(현재 Yahoo 무키 API)을 KIS 단일 소스로
대체할 수 있는지 판정한다. 대체 가능하면 외부 무키 의존을 걷어낸다.

**판정 기준** — 응답으로만 판단하고 추측하지 않는다:
  · rt_cd=0 + 가격 필드 존재  → 대체 **가능**(해외선물 서비스 신청됨)
  · 권한/미신청 계열 오류      → 대체 **불가**(owner 가 KIS 에서 해외선물 시세 신청해야 함)
  · TR/파라미터 오류           → 계약 미확정(TR·심볼코드 재조사 필요)

TR·path·심볼코드는 **미검증 후보**다(공식 문서 1차 확인 전). 이 스크립트는 그 미검증을 실응답으로
확정하기 위한 발견 도구이며, 확정 결과는 flow_V2 계층 plan.md 에 기록한다.

read-only 시세 조회만 한다 — 주문 능력 없음(build_quote_client = 계좌 필드 없는 quote-only config).
"""
from __future__ import annotations

import argparse
import json
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))

from trade.observe.orchestration.live_providers import build_quote_client  # noqa: E402
from trade.shared.kis.transport import KisApiError  # noqa: E402
from trade.shared.utils.env_loader import TraderEnvGuard, load_env  # noqa: E402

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
        except Exception as exc:  # noqa: BLE001 — 발견 probe: 어떤 실패든 그대로 보고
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
