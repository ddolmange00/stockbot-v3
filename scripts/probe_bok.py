"""BOK ECOS API key-validity + 시리즈 probe (원칙 A, env 파서 수정 후 키 부활 확인).

read-only. env 파서 루트수정으로 BOK_API_KEY가 정상 파싱되는지 + ECOS가 응답하는지 실측.
키는 미출력. ECOS StatisticTableList(키 유효성) + 기준금리(722Y001) 최근값.

실행: .venv/bin/python -m scripts.probe_bok
"""
from __future__ import annotations

import sys

import httpx

from stockbot.shared.utils.env_loader import load_env

_BASE = "https://ecos.bok.or.kr/api"


def _mask(present: bool) -> str:
    return "present" if present else "MISSING"


def main() -> int:
    settings = load_env("env/discord.env")
    key = settings.get("BOK_API_KEY", "") or ""
    print(f"[env] BOK_API_KEY: {_mask(bool(key))} (len={len(key)})")
    if not key:
        print("BOK_API_KEY 미설정 — probe 불가")
        return 1

    with httpx.Client(timeout=30.0) as client:
        # 1) 키 유효성 — StatisticTableList 1~3건
        url = f"{_BASE}/StatisticTableList/{key}/json/kr/1/3"
        r = client.get(url)
        try:
            payload = r.json()
        except Exception as e:   # probe 분류만
            print(f"[tablelist] http={r.status_code} non-JSON: {type(e).__name__} body[:120]={r.text[:120]!r}")
            return 2
        if "RESULT" in payload:   # ECOS 오류는 {"RESULT": {"CODE","MESSAGE"}}
            print(f"[tablelist] ECOS RESULT(오류): {payload['RESULT']}")
            return 3
        tl = payload.get("StatisticTableList", {})
        print(f"[tablelist] http={r.status_code} list_total_count={tl.get('list_total_count')} "
              f"rows={len(tl.get('row', []))} (키 유효)")

        # 2) 기준금리(722Y001, 0101000) 최근 3개월
        url2 = f"{_BASE}/StatisticSearch/{key}/json/kr/1/3/722Y001/M/202601/202612/0101000"
        r2 = client.get(url2)
        p2 = r2.json()
        if "RESULT" in p2:
            print(f"[baserate] ECOS RESULT: {p2['RESULT']}")
        else:
            ss = p2.get("StatisticSearch", {})
            rows = ss.get("row", [])
            keys = sorted(rows[0].keys()) if rows else []
            print(f"[baserate] rows={len(rows)} first-item keys={keys}")
            for row in rows[:3]:
                print(f"   {row.get('TIME')}  {row.get('ITEM_NAME1')}  value={row.get('DATA_VALUE')} unit={row.get('UNIT_NAME')}")

    print("[done] BOK probe 완료 (read-only, 키 미출력)")
    return 0


if __name__ == "__main__":
    sys.exit(main())
