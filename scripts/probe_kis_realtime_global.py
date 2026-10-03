#!/usr/bin/env python3
"""owner 가 요구한 **실시간 축 4건**을 KIS 로 받을 수 있는지 판정한다 (read-only).

**owner 지시(2026-07-22)**: *"이거도 실시간으로 바꿔놔 kis로 해서 하면 되지 않을까? … 코스피
코스닥 야간선물 변동성, 미국지수 변동성, 미국 우량 섹터 (이거도 실시간) 진짜 좀 제대로 실시간으로"*

현재 미장 선물은 **Yahoo 무키 API**(``surface_export._US_FUTURES_SYMBOLS`` = ES=F·NQ=F)에서 온다.

⚠️ **착수 시 전제가 틀렸다(2026-07-22 정정)**: 최초 이 파일은 *"KIS 해외선물 권한은 실증됐다
(`probe_kis_futures.py` — ``CNHU24 rt_cd=0``) · 남은 것은 종목코드 계약"* 이라 적었으나 **둘 다
거짓**이었다. ``rt_cd=0`` 은 권한 증거가 아니었고(같은 호출의 **유효필드가 0개**였다 — 빈 응답을
성공으로 오독), 종목코드도 처음부터 맞았다. 아래 §판정 결과가 결론이다.

**판정 = 값 범위**(rt_cd 만 보면 안 된다):
KIS 는 **틀린 파라미터에도 rt_cd=0 으로 그럴듯한 값**을 준 전례가 있다 — 2026-07-22 코스닥 실사고:
업종 TR 이 ISCD 와 무관하게 ``output2`` 에 코스피를 실어, 코스닥 조회가 코스피 6747.95 를 반환했고
화면에 "코스닥 실시간"으로 코스피가 떴다. 그래서 **각 축의 기대 범위를 미리 못박고** 벗어나면
불합격 처리한다. 기준값은 2026-07-21~22 실측:

  · S&P500 선물   ≈ 7,546      (Yahoo ES=F 실측)
  · 나스닥100 선물 ≈ 29,334     (Yahoo NQ=F 실측)
  · SPY           ≈ 746.70
  · KOSPI200      ≈ 1,073.39   (KIS 실측 — 선물은 지수 근방)

⚠️ rate-limit 은 앱키 단위 **프로세스 전역**이고 가동 중 러너와 공유한다. 후보당 1콜만 쏜다.
read-only 시세 전용(``build_quote_client`` = 계좌 필드 구조적 부재·주문 불가).

════════════════════════════════════════════════════════════════════════════════
## 판정 결과 (2026-07-22 실행 — **재조사 금지**, 아래가 결론이다)

**✅ 가능 — 미국 지수·섹터 실시간**: KIS 해외주식 시세(``HHDFC55010000`` 아님, ``HHDFS00000300``)
  · SPY 748.07 · XLK 180.73 (같은 시각 Yahoo SPY 746.70 과 달라 실시간 반영 확인)
  → 미국 지수(SPY/QQQ/DIA)·우량 섹터(SPDR 11종) 축은 **KIS 로 전면 대체 가능**.

**❌ 불가 — 해외 지수선물(ES·NQ)**: 이 계정으로는 **데이터가 나오지 않는다.**
  아래를 전부 확인한 뒤의 결론이며, 심볼·TR·파라미터·앱키 문제가 **아니다**:
  · 심볼 정확성 = KIS **공식 마스터** ``ffcode.mst`` 대조 — ``ESU26`` 은 실존한다
    (``E-mini S&P500-202609`` · exch=CME). 마스터 원본:
    ``https://new.real.download.dws.co.kr/common/master/ffcode.mst.zip``
  · TR·path·파라미터명 = KIS **공식 예제**(``examples_llm/overseas_futureoption/inquire_price``)와
    완전 일치(``HHDFC55010000`` + ``SRS_CD``).
  · **공식 예제 심볼 ``BONU25/BONU26`` 조차 ``rt_cd=0 "정상처리"`` 인데 유효필드 0개**(빈 응답).
  · 앱키 2종(``KIS_QUOTE_*`` 시세전용 · 주 키[계좌 보유]) **둘 다 동일 결과**.
  · 15+ 심볼(ES·NQ·MES·MNQ·GC·CL·6E·CNH·BON 각각 만기월 24~27) 시도 — 응답은 둘 중 하나뿐:
    수용 심볼 = ``rt_cd=0`` + **빈 데이터** · 비수용 심볼 = ``http 500``.
  → 즉 API 는 붙지만 **시세 데이터 자체를 안 준다** = 계정 측 해외선물 **실시간시세 신청**
    (거래소별 유료 시세료 — 해외선물 *거래* 권한과 별개) 미개통으로 판정. owner 만 해결 가능.
  → 그때까지 미장 선물은 **Yahoo 유지**(``surface_export._US_FUTURES_SYMBOLS``). 억지 전환 금지 —
    바꾸면 화면이 빈칸이 된다.

**❌ 불가 — 국내 지수선물**: ``FHMIF10000000`` + ``101W09`` 는 ``output1``(선물)이 **비어 있고**
  ``output2``=종합 6747.95 · ``output3``=KOSPI200 1073.39 로 **지수만** 준다. 선물 종목코드 계약
  미확정. 다만 owner 요구("장중 실제 지수값·마감 후 마감값 유지")는 **이 지수 값으로 충족된다.**
════════════════════════════════════════════════════════════════════════════════
"""
from __future__ import annotations

import argparse
import sys
from pathlib import Path
from typing import Any

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))

from stockbot.markets.kr.sources.kis_quote_feed import build_quote_client
from stockbot.shared.utils.env_loader import TraderEnvGuard, load_env

_OVERSEAS_FUT_TR = "HHDFC55010000"
_OVERSEAS_FUT_PATH = "/uapi/overseas-futureoption/v1/quotations/inquire-price"
_OVERSEAS_STOCK_TR = "HHDFS00000300"
_OVERSEAS_STOCK_PATH = "/uapi/overseas-price/v1/quotations/price"
_DOM_FUT_TR = "FHMIF10000000"
_DOM_FUT_PATH = "/uapi/domestic-futureoption/v1/quotations/inquire-price"

# (축, 라벨, TR, path, params, 기대 하한, 기대 상한)
# 만기월 코드 H=3월 M=6월 U=9월 Z=12월. 2026-07 기준 근월 = U26(9월), 차월 = Z26.
_CASES: tuple[tuple[str, str, str, str, dict[str, str], float, float], ...] = (
    ("미장선물", "ES 근월(U26)", _OVERSEAS_FUT_TR, _OVERSEAS_FUT_PATH, {"SRS_CD": "ESU26"}, 6500, 8500),
    ("미장선물", "ES 차월(Z26)", _OVERSEAS_FUT_TR, _OVERSEAS_FUT_PATH, {"SRS_CD": "ESZ26"}, 6500, 8500),
    ("미장선물", "ES 연속(ES)", _OVERSEAS_FUT_TR, _OVERSEAS_FUT_PATH, {"SRS_CD": "ES"}, 6500, 8500),
    ("미장선물", "NQ 근월(U26)", _OVERSEAS_FUT_TR, _OVERSEAS_FUT_PATH, {"SRS_CD": "NQU26"}, 25000, 33000),
    ("미장선물", "NQ 연속(NQ)", _OVERSEAS_FUT_TR, _OVERSEAS_FUT_PATH, {"SRS_CD": "NQ"}, 25000, 33000),
    ("미장현물", "SPY(ETF)", _OVERSEAS_STOCK_TR, _OVERSEAS_STOCK_PATH,
     {"AUTH": "", "EXCD": "AMS", "SYMB": "SPY"}, 600, 900),
    ("미장섹터", "XLK 기술섹터", _OVERSEAS_STOCK_TR, _OVERSEAS_STOCK_PATH,
     {"AUTH": "", "EXCD": "AMS", "SYMB": "XLK"}, 100, 500),
    ("국내선물", "코스피200 선물(101W09)", _DOM_FUT_TR, _DOM_FUT_PATH,
     {"FID_COND_MRKT_DIV_CODE": "F", "FID_INPUT_ISCD": "101W09"}, 800, 1400),
)

# 가격 후보 필드 — 해외선물/해외주식/국내선물이 서로 다른 이름을 쓴다. 값이 있는 첫 필드를 취한다.
_PRICE_KEYS = ("last", "last_price", "px_last", "ovrs_nmix_prpr", "prpr",
               "stck_prpr", "futs_prpr", "bstp_nmix_prpr")


def _price(payload: dict) -> tuple[float | None, str | None]:
    """(가격, 출처필드) — 어느 컨테이너/필드에 실리는지 단정하지 않고 순회한다."""
    for container in ("output", "output1", "output2", "output3"):
        node = payload.get(container)
        rows = node if isinstance(node, list) else ([node] if isinstance(node, dict) else [])
        for row in rows:
            if not isinstance(row, dict):
                continue
            for key in _PRICE_KEYS:
                raw = row.get(key)
                if raw in (None, ""):
                    continue
                try:
                    return float(raw), f"{container}.{key}"
                except (TypeError, ValueError):
                    continue
    return None, None


def probe(env_file: str) -> int:
    settings = load_env(env_file)
    TraderEnvGuard.check(settings)
    client = build_quote_client(settings)

    print("=== KIS 실시간 축 판정 (후보당 1콜 · 값 범위로 진위 판별) ===\n")
    winners: dict[str, str] = {}
    for axis, label, tr, path, params, lo, hi in _CASES:
        if axis in winners:          # 그 축은 이미 확정 — 콜 낭비 금지
            continue
        print(f"--- [{axis}] {label}")
        try:
            resp: dict[str, Any] = client.query(tr_id=tr, path=path, params=params)
        except Exception as exc:
            print(f"    오류 {type(exc).__name__}: {str(exc)[:90]}\n")
            continue

        price, field = _price(resp)
        print(f"    rt_cd={resp.get('rt_cd')} 가격={price} ({field})")
        if price is None:
            print("    판정: 미확정 — 가격 필드 없음\n")
        elif lo <= price <= hi:
            print(f"    판정: ✅ 사용 가능 (기대 {lo:.0f}~{hi:.0f} 안)\n")
            winners[axis] = f"{label} · {params}"
        else:
            print(f"    판정: ❌ 불합격 — 기대 {lo:.0f}~{hi:.0f} 밖(다른 종목을 준 것)\n")

    print("=== 결론 ===")
    for axis in ("미장선물", "미장현물", "미장섹터", "국내선물"):
        print(f"  {axis:6} {winners.get(axis, '❌ 확정 실패 — 후보 추가 조사 필요')}")
    return 0 if len(winners) == 4 else 1


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--env-file", default="env/trade.env")
    return probe(ap.parse_args().env_file)


if __name__ == "__main__":
    raise SystemExit(main())
