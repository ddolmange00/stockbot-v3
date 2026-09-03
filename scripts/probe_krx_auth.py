#!/usr/bin/env python3
"""KRX MDC 로그인 세션 probe (read-only).

**목적**(2026-07-21 · 2026-09-03 갱신): 스캔이 KRX MDC 데이터(지수 캘린더·시총·수급·공매도)를
못 받는 원인이 ①자격증명 부재 ②로그인 거부(서버 `_error_code` — 예 CD007 잠금·CD010 비밀번호 변경
필요 — 를 예외 메시지에 그대로 싣는다) ③전송/비-JSON(플로우 변경 의심) ④로그인은 되는데 데이터가
안 오는지를 가른다. 계정 상태 오류 뒤에는 backoff 마커(`data/state/krx_auth_lockout.json`)가 써져
창 안의 재호출이 네트워크 시도 없이 즉시 실패한다 — 이 probe 도 그 창을 존중한다(잠금 자가 연장 방지).

배경: 스캔 경로(trade 러너)는 2026-07-21 이후 `authenticate_krx` 를 배선했다. 익명 접근은 MDC
엔드포인트에서 `HTTP 400 LOGOUT` 으로 막히므로(2026-05-31 확인) 로그인 없이는 지수 캘린더 계열이
조용히 죽는다.

⚠️ 비밀 출력 금지(security.md): 자격증명은 **존재 여부(bool)만** 보고하고 값은 어떤 경로로도
출력하지 않는다. pykrx 가 stdout 에 로그인 ID 를 print 하는 것도 authenticate_krx 가 캡처한다.
"""
from __future__ import annotations

import argparse
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))

from trade.observe.providers.krx_session import KrxAuthError, authenticate_krx
from trade.shared.utils.env_loader import load_env


def probe(env_file: str) -> int:
    settings = load_env(env_file)

    # ① 자격증명 존재 여부만(값 미출력)
    has_id = bool(settings.get("KRX_ID"))
    has_pw = bool(settings.get("KRX_PW"))
    print(f"=== KRX MDC 로그인 probe (env={env_file}) ===")
    print(f"[1] 자격증명 존재: KRX_ID={'있음' if has_id else '없음'} · "
          f"KRX_PW={'있음' if has_pw else '없음'}")
    if not (has_id and has_pw):
        print("    → 이 env 파일에 자격증명이 없다. 다른 env 파일에 넣었는지 확인 필요.")
        return 1

    # ② 로그인
    try:
        authenticate_krx(settings)
        print("[2] 로그인: ✅ 성공(세션 설치됨)")
    except KrxAuthError as exc:
        print(f"[2] 로그인: ❌ 실패 — {exc}")
        return 1

    # ③ MDC 데이터 실조회 — 익명으로는 막히는 엔드포인트들
    from pykrx import stock

    checks: list[tuple[str, object]] = []
    try:
        checks.append(("지수명(1001·MDC)", stock.get_index_ticker_name("1001")))
    except Exception as exc:
        checks.append(("지수명(1001·MDC)", f"❌ {type(exc).__name__}: {str(exc)[:60]}"))
    try:
        df = stock.get_index_ohlcv_by_date("20260714", "20260721", "1001")
        checks.append(("지수 일봉(캘린더 소스)", f"{len(df)}행"))
    except Exception as exc:
        checks.append(("지수 일봉(캘린더 소스)", f"❌ {type(exc).__name__}: {str(exc)[:60]}"))
    try:
        df = stock.get_market_ohlcv_by_ticker("20260720", market="KOSPI")
        checks.append(("전종목 OHLCV(유니버스)", f"{len(df)}종목"))
    except Exception as exc:
        checks.append(("전종목 OHLCV(유니버스)", f"❌ {type(exc).__name__}: {str(exc)[:60]}"))

    print("[3] MDC 데이터 조회:")
    ok = True
    for name, result in checks:
        print(f"    · {name}: {result}")
        if isinstance(result, str) and result.startswith("❌"):
            ok = False

    print("\n=== 판정 ===")
    print("✅ KRX 로그인 세션으로 MDC 데이터 정상 — 스캔 경로에 authenticate_krx 를 배선하면 해결"
          if ok else
          "❌ 로그인은 됐으나 데이터 조회 실패 — pykrx 내부 변경 또는 KRX 응답 변화 의심")
    return 0 if ok else 1


def main() -> int:
    ap = argparse.ArgumentParser(description="KRX MDC 로그인 세션 probe (read-only·비밀 미출력)")
    ap.add_argument("--env-file", default="env/trade.env")
    a = ap.parse_args()
    return probe(a.env_file)


if __name__ == "__main__":
    raise SystemExit(main())
