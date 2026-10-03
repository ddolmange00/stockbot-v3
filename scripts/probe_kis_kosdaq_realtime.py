#!/usr/bin/env python3
"""KOSDAQ **실시간** 지수를 KIS 로 받을 수 있는지 파라미터 후보를 판정한다 (read-only).

**목적**(owner 2026-07-22): *"krx가 하고있는거 kis로 대체할수있는거 전부 대체하자 실시간으로
파악가능하게"*. SH-8.12-C 가 코스피 실시간(`FHMIF10000000`)은 확정했으나 그 응답에 **코스닥이
없었다**. 코스닥 실시간 파라미터를 닫는 것이 이 probe 다.

**왜 후보를 임의로 쏘면 안 되는가 — KIS 의 조용한 거짓 응답**
KIS 는 틀린 파라미터에도 rt_cd=0 으로 **그럴듯한 값**을 반환한 전례가 있다(선물 종목코드를 무엇으로
바꿔도 같은 지수값이 나왔다). 그래서 rt_cd 만 보고 "성공"이라 판정하면 코스피 값을 코스닥이라 믿는
사고가 난다.

**판별법 = 지수 레벨 범위**(2026-07-21 실측 기준):
  · KOSDAQ  종합 ≈ **753** (700~900 대)
  · KOSPI   종합 ≈ **6748** (6000~7000 대)
  · KOSPI200     ≈ 900 대
두 시장의 자릿수가 달라 **값 하나로 진위가 즉시 드러난다.** 700~900 대가 나오면 코스닥 확정,
6000 대가 나오면 그 파라미터는 코스피를 되돌려준 것이므로 **불합격**으로 판정한다.

⚠️ rate-limit 은 앱키 단위 프로세스 전역이고 가동 중 러너와 공유한다 — 후보당 1콜.
"""
from __future__ import annotations

import argparse
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))

from stockbot.markets.kr.sources.kis_quote_feed import build_quote_client
from stockbot.shared.utils.env_loader import TraderEnvGuard, load_env

_SECTOR_TR = "FHPUP02140000"
_SECTOR_PATH = "/uapi/domestic-stock/v1/quotations/inquire-index-category-price"

# (라벨, params) — 코스닥 종합지수를 노리는 후보들. ISCD 1001 = KIS 코드계 코스닥(SH-8.11 실측 확정).
_CANDIDATES: tuple[tuple[str, dict[str, str]], ...] = (
    ("ISCD=1001 · MRKT_CLS=K(코스피와 동일)", {
        "FID_COND_MRKT_DIV_CODE": "U", "FID_INPUT_ISCD": "1001",
        "FID_COND_SCR_DIV_CODE": "20214", "FID_MRKT_CLS_CODE": "K",
        "FID_BLNG_CLS_CODE": "0"}),
    ("ISCD=1001 · MRKT_CLS=Q", {
        "FID_COND_MRKT_DIV_CODE": "U", "FID_INPUT_ISCD": "1001",
        "FID_COND_SCR_DIV_CODE": "20214", "FID_MRKT_CLS_CODE": "Q",
        "FID_BLNG_CLS_CODE": "0"}),
    ("ISCD=1001 · MRKT_CLS 생략", {
        "FID_COND_MRKT_DIV_CODE": "U", "FID_INPUT_ISCD": "1001",
        "FID_COND_SCR_DIV_CODE": "20214", "FID_BLNG_CLS_CODE": "0"}),
)

_KOSDAQ_LO, _KOSDAQ_HI = 500.0, 1500.0     # 코스닥 종합지수가 있을 법한 범위(2026-07: ~753)
_KOSPI_LO = 4000.0                          # 이 이상이면 코스피를 되돌려준 것


def _level(payload: dict) -> tuple[str | None, float | None]:
    """(종목명, 현재지수) — output1/output2 어느 쪽이든 첫 유효행에서 뽑는다."""
    for key in ("output1", "output2", "output"):
        node = payload.get(key)
        rows = node if isinstance(node, list) else ([node] if isinstance(node, dict) else [])
        for row in rows:
            if not isinstance(row, dict):
                continue
            raw = row.get("bstp_nmix_prpr")
            if raw in (None, ""):
                continue
            try:
                return row.get("hts_kor_isnm"), float(raw)
            except (TypeError, ValueError):
                continue
    return None, None


def probe(env_file: str) -> int:
    settings = load_env(env_file)
    TraderEnvGuard.check(settings)
    client = build_quote_client(settings)

    print(f"=== KOSDAQ 실시간 파라미터 판정 (TR={_SECTOR_TR} · 후보당 1콜) ===")
    print(f"판별 기준: {_KOSDAQ_LO:.0f}~{_KOSDAQ_HI:.0f} = 코스닥 / {_KOSPI_LO:.0f}↑ = 코스피(불합격)\n")

    winner: str | None = None
    for label, params in _CANDIDATES:
        print(f"--- {label}")
        try:
            resp = client.query(tr_id=_SECTOR_TR, path=_SECTOR_PATH, params=params)
        except Exception as exc:
            print(f"    오류 {type(exc).__name__}: {str(exc)[:110]}\n")
            continue

        name, level = _level(resp)
        print(f"    rt_cd={resp.get('rt_cd')} 종목명={name} 지수={level}")

        if level is None:
            print("    판정: 미확정 — 지수 필드 없음\n")
        elif _KOSDAQ_LO <= level <= _KOSDAQ_HI:
            print("    판정: ✅ 코스닥 — 값이 코스닥 범위\n")
            winner = winner or label
        elif level >= _KOSPI_LO:
            print("    판정: ❌ 불합격 — 코스피 값을 되돌려줬다(조용한 거짓 응답)\n")
        else:
            print("    판정: ⚠️ 범위 밖 — 수동 확인 필요\n")

    print("=== 결론 ===")
    print(f"✅ 코스닥 실시간 가능: {winner}" if winner else
          "❌ 후보 전부 실패 — 코스닥 실시간은 다른 TR 조사 필요")
    return 0 if winner else 1


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--env-file", default="env/trade.env")
    return probe(ap.parse_args().env_file)


if __name__ == "__main__":
    raise SystemExit(main())
