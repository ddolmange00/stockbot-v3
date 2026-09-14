#!/usr/bin/env python3
"""DART 지배구조·자본거래 이벤트 API 라이브 probe — 응답 필드 실측(원칙 A).

read-only(공개 DART GET). 목적: `trade/observe/providers/dart_governance_events.py` 파서가 읽을
필드 이름·형식(특히 **rcept_dt 포맷이 API 마다 다르다**)을 추정 없이 실측으로 확정한다.

대상 5축 7 endpoint:
  elestock       임원·주요주주 특정증권등 소유상황보고 (내부자)
  majorstock     주식등의 대량보유상황보고 (5% 룰)
  tsstkAqDecsn   자기주식 취득 결정
  tsstkDpDecsn   자기주식 처분 결정
  cvbdIsDecsn    전환사채(CB) 발행 결정
  bdwtIsDecsn    신주인수권부사채(BW) 발행 결정
  piicDecsn      유상증자 결정

**API 키(crtfc_key)는 절대 출력하지 않는다.** corp_code·보고자·수량은 공개공시 정보라 표본 출력 OK.

실행:
    .venv/bin/python scripts/probe_dart_governance.py                  # 005930(삼성전자)
    .venv/bin/python scripts/probe_dart_governance.py --symbol 000660  # 다른 종목
"""
from __future__ import annotations

import argparse
import logging
import sys
from datetime import date, timedelta
from pathlib import Path

import httpx

# httpx 는 요청 라인을 INFO 로 찍는데 DART URL 의 쿼리스트링에 crtfc_key 가 그대로 들어간다.
# 저장소 로깅 설정이 INFO 싱크를 켜므로 그대로 두면 **API 키가 로그·표준출력에 노출**된다
# (stockbot/surface/telegram/notifier.py 와 동일한 이유·동일한 처방).
logging.getLogger("httpx").setLevel(logging.WARNING)

_REPO = Path(__file__).resolve().parent.parent
if str(_REPO) not in sys.path:
    sys.path.insert(0, str(_REPO))

from stockbot.markets.kr.sources.dart_client import (  # noqa: E402
    _CORPCODE_URL,
    parse_corp_code_zip,
)
from stockbot.shared.utils.env_loader import load_env  # noqa: E402

_BASE = "https://opendart.fss.or.kr/api"
# (endpoint, 기간 파라미터 필요 여부)
_ENDPOINTS: tuple[tuple[str, bool], ...] = (
    ("elestock", False),
    ("majorstock", False),
    ("tsstkAqDecsn", True),
    ("tsstkDpDecsn", True),
    ("cvbdIsDecsn", True),
    ("bdwtIsDecsn", True),
    ("piicDecsn", True),
)


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="DART governance/capital event field probe")
    parser.add_argument("--symbol", default="005930")
    parser.add_argument("--years", type=int, default=3, help="기간 파라미터 조회 창(년)")
    parser.add_argument("--rows", type=int, default=2, help="endpoint 당 출력할 표본 행 수")
    args = parser.parse_args(argv)

    settings = load_env("env/trade.env")
    key = (settings.get("DART_API_KEY") or "").strip()
    print(f"[env] DART_API_KEY: {'present' if key else 'MISSING'}")
    if not key:
        return 1

    end = date.today()
    begin = end - timedelta(days=365 * args.years)
    with httpx.Client(timeout=30.0) as client:
        zip_response = client.get(_CORPCODE_URL, params={"crtfc_key": key})
        corp_map = parse_corp_code_zip(zip_response.content)
        corp_code = corp_map.get(args.symbol)
        print(f"[corpCode] {args.symbol} -> {corp_code} (mappings={len(corp_map)})")
        if not corp_code:
            return 2

        for name, needs_range in _ENDPOINTS:
            params = {"crtfc_key": key, "corp_code": corp_code}
            if needs_range:
                params |= {
                    "bgn_de": begin.strftime("%Y%m%d"),
                    "end_de": end.strftime("%Y%m%d"),
                }
            try:
                response = client.get(f"{_BASE}/{name}.json", params=params)
                payload = response.json()
            except Exception as exc:  # probe 는 원인을 그대로 노출한다
                print(f"\n[{name}] TRANSPORT-ERROR {type(exc).__name__}: {exc}")
                continue
            status = payload.get("status") if isinstance(payload, dict) else None
            message = payload.get("message") if isinstance(payload, dict) else None
            rows = payload.get("list") if isinstance(payload, dict) else None
            count = len(rows) if isinstance(rows, list) else 0
            print(f"\n[{name}] http={response.status_code} status={status} "
                  f"message={message!r} rows={count}")
            if not isinstance(rows, list) or not rows:
                continue
            first = rows[0]
            if isinstance(first, dict):
                print(f"  keys({len(first)}): {sorted(first)}")
            for row in rows[: args.rows]:
                if isinstance(row, dict):
                    print(f"  row: {row}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
