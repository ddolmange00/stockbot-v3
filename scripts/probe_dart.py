"""DART OpenAPI 라이브 probe — corpCode.xml ZIP + list.json 필드명 실측 (원칙 A).

read-only(public DART API GET). 목적: dart_client 파서가 가정한 응답 구조(ZIP 안 CORPCODE.xml의
<list><corp_code/><stock_code/>, list.json의 status/list[].report_nm/rcept_dt)가 실제와 일치하는지
검증. **API 키(crtfc_key)는 절대 출력하지 않는다.** corp_code/report_nm 등은 공개정보라 표본 출력 OK.

실행: .venv/bin/python scripts/probe_dart.py
"""
from __future__ import annotations

import sys
from datetime import date, timedelta

import httpx

from stockbot.markets.kr.sources.dart_client import (
    _CORPCODE_URL,
    _LIST_URL,
    parse_corp_code_zip,
    parse_disclosure_list,
)
from stockbot.shared.utils.env_loader import load_env


def _mask(present: bool) -> str:
    return "present" if present else "MISSING"


def main() -> int:
    settings = load_env("env/trade.env")   # DART_API_KEY = 런타임 scan_runner 와 동일 소스(trade 러너 env)
    key = settings.get("DART_API_KEY", "") or ""
    print(f"[env] DART_API_KEY: {_mask(bool(key))}")
    if not key:
        print("DART_API_KEY 미설정 — probe 불가")
        return 1

    with httpx.Client(timeout=30.0) as client:
        # ── 1) corpCode.xml ZIP ──
        r = client.get(_CORPCODE_URL, params={"crtfc_key": key})
        print(f"[corpCode] http={r.status_code} bytes={len(r.content)}")
        corp_map = parse_corp_code_zip(r.content)
        print(f"[corpCode] parsed listed-company mappings: {len(corp_map)}")
        samsung = corp_map.get("005930")
        print(f"[corpCode] 005930(삼성전자) -> corp_code present: {_mask(bool(samsung))}")
        # 표본 3개(공개정보)
        for tkr in ("005930", "000660", "035720"):
            print(f"           {tkr} -> {corp_map.get(tkr)}")

        if not samsung:
            print("삼성전자 corp_code 미발견 — ZIP 구조 변경 의심(원칙 A 위반 신호)")
            return 2

        # ── 2) list.json 공시검색 (최근 90일) ──
        today = date.today()
        bgn = (today - timedelta(days=90)).strftime("%Y%m%d")
        end = today.strftime("%Y%m%d")
        jr = client.get(_LIST_URL, params={
            "crtfc_key": key, "corp_code": samsung,
            "bgn_de": bgn, "end_de": end, "page_count": "100",
        })
        payload = jr.json()
        status = payload.get("status")
        print(f"[list.json] http={jr.status_code} status={status} message={payload.get('message')!r}")
        keys = sorted((payload.get("list") or [{}])[0].keys()) if payload.get("list") else []
        print(f"[list.json] first-item keys: {keys}")
        print(f"[list.json] has report_nm: {'report_nm' in keys}  has rcept_dt: {'rcept_dt' in keys}")
        try:
            recs = parse_disclosure_list(payload)
            print(f"[list.json] parsed records: {len(recs)}")
            for rec in recs[:5]:
                print(f"           {rec.rcept_dt}  {rec.report_nm[:40]}")
        except Exception as e:   # probe: 분류만, 키 미포함 메시지
            print(f"[list.json] parse raised: {type(e).__name__}: {e}")

    print("[done] DART probe 완료 (read-only, 키 미출력)")
    return 0


if __name__ == "__main__":
    sys.exit(main())
