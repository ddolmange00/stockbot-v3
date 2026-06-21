"""KIS 미시구조/수급 TR probe — V2 데이터-probe 스캐너 6종 viability 실측 (원칙 A).

read-only. V2 pipeline/scanners가 쓰던 KIS TR(신용잔고/외국계/거래원/VI)이 paper read-only
키서 작동하는지 rt_cd+필드 실측. 작동분만 이식, 막힌 건 VKOSPI 선례처럼 게이트 확정.
경로·params는 V2 data/providers/kis_api.py서 추출(추정 0). 키 미출력.

실행: .venv/bin/python -m scripts.probe_kis_microstructure
"""
from __future__ import annotations

import sys

from engine.shared.utils.env_loader import DiscordEnvGuard, load_env
from v3_discord.scanner.datasources.kis_quote_feed import build_quote_client

_TICKER = "005930"

# (label, tr_id, path, params) — V2 kis_api.py 추출(daily-credit-balance 1337·frgnmem 1655·
# inquire-member 1569·inquire-vi-status 1815).
_PROBES = [
    ("credit_balance(신용잔고)", "FHPST04760000",
     "/uapi/domestic-stock/v1/quotations/daily-credit-balance",
     {"FID_COND_MRKT_DIV_CODE": "J", "FID_COND_SCR_DIV_CODE": "20476",
      "FID_INPUT_ISCD": _TICKER, "FID_INPUT_DATE_1": ""}),
    ("frgnmem_trend(외국계매수추세)", "FHKST644400C0",
     "/uapi/domestic-stock/v1/quotations/frgnmem-pchs-trend",
     {"FID_COND_MRKT_DIV_CODE": "J", "FID_INPUT_ISCD": _TICKER, "FID_INPUT_ISCD_2": "99999"}),
    ("broker_member(거래원)", "FHKST01010600",
     "/uapi/domestic-stock/v1/quotations/inquire-member",
     {"FID_COND_MRKT_DIV_CODE": "J", "FID_INPUT_ISCD": _TICKER}),
    ("vi_status(VI발동)", "FHPST01390000",
     "/uapi/domestic-stock/v1/quotations/inquire-vi-status",
     {"FID_COND_MRKT_DIV_CODE": "J", "FID_COND_SCR_DIV_CODE": "20139", "FID_MRKT_CLS_CODE": "K",
      "FID_INPUT_ISCD": "0000", "FID_DIV_CLS_CODE": "0", "FID_TRGT_CLS_CODE": "0",
      "FID_TRGT_EXLS_CLS_CODE": "0", "FID_RANK_SORT_CLS_CODE": "0", "FID_INPUT_DATE_1": ""}),
]


def _summarize(payload: dict) -> str:
    rt = payload.get("rt_cd")
    msg = str(payload.get("msg1") or "").strip()
    out_keys: list[str] = []
    for k in ("output", "output1", "output2"):
        v = payload.get(k)
        if isinstance(v, list) and v and isinstance(v[0], dict):
            out_keys = sorted(v[0].keys())[:14]
            return f"rt_cd={rt} msg={msg!r} {k}[0].keys(head)={out_keys}"
        if isinstance(v, dict) and v:
            out_keys = sorted(v.keys())[:14]
            return f"rt_cd={rt} msg={msg!r} {k}.keys(head)={out_keys}"
    return f"rt_cd={rt} msg={msg!r} (no list/dict output rows)"


def main() -> int:
    settings = load_env("env/discord.env")
    DiscordEnvGuard.check(settings)
    client = build_quote_client(settings)
    for label, tr, path, params in _PROBES:
        try:
            payload = client.query(tr_id=tr, path=path, params=params)
            print(f"[{label}] tr={tr} OK → {_summarize(payload)}")
        except Exception as e:   # probe: 분류만, 키 미포함
            print(f"[{label}] tr={tr} FAIL → {type(e).__name__}: {str(e)[:120]}")
    print("[done] microstructure probe 완료 (read-only, 키 미출력)")
    return 0


if __name__ == "__main__":
    sys.exit(main())
