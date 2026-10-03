#!/usr/bin/env python3
"""KRX 의존을 KIS 로 대체 가능한지 **역할별 실응답 판정** (read-only).

**목적**(owner 2026-07-22): *"krx가 하고있는거 kis로 대체할수있는거 전부 대체하자 실시간으로
파악가능하게"*. KRX 스크래핑(pykrx/MDC)은 로그인 의존이고 오늘 코스닥 지수를 5거래일 못 줬다.
KIS 는 같은 시각 정상 반환했다. 어디까지 대체 가능한지 **추측이 아니라 응답으로** 확정한다.

**배경 — 메모리에 문서 기반 조사가 있으나 라이브 probe 0 이었다**
(`project-freshness-audit-20260717`: *"KIS 조사 (문서 기반·라이브 probe 0 — 월요일 확정 필요)"*).
이 스크립트가 그 미확정을 닫는다.

**판정 규칙** — 응답으로만 판단한다:
  · rt_cd=0 + 기대 필드에 값 존재 → **대체 가능**
  · rt_cd=0 이나 값 공백/필드 부재  → 계약 미확정(파라미터·코드 재조사)
  · 권한/미신청 오류                → 대체 불가(owner 신청 필요)

⚠️ KIS rate-limit 은 **앱키 단위 프로세스 전역**(EGW00201)이고 가동 중 러너와 공유한다.
각 역할당 **1콜만** 쏜다. read-only 시세 조회 전용(build_quote_client = 계좌 필드 없음·주문 불가).
"""
from __future__ import annotations

import argparse
import sys
from pathlib import Path
from typing import Any

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))

from stockbot.markets.kr.sources.kis_quote_feed import build_quote_client
from stockbot.shared.utils.env_loader import TraderEnvGuard, load_env

# (KRX 역할, 현재 KRX provider, KIS 후보 TR, path, params, 기대 필드)
# 기대 필드 = 그 값이 실제로 채워져야 "대체 가능" 판정. 빈 문자열이면 계약 미확정.
_CASES: tuple[tuple[str, str, str, str, dict[str, str], tuple[str, ...]], ...] = (
    (
        "지수 일봉(regime)", "krx_index_history / krx_board_context",
        "FHKUP03500100", "/uapi/domestic-stock/v1/quotations/inquire-daily-indexchartprice",
        {"FID_COND_MRKT_DIV_CODE": "U", "FID_INPUT_ISCD": "1001",
         "FID_INPUT_DATE_1": "20260714", "FID_INPUT_DATE_2": "20260721",
         "FID_PERIOD_DIV_CODE": "D"},
        ("output2", "bstp_nmix_prpr"),
    ),
    (
        "실시간 지수", "krx_board_context",
        "FHMIF10000000", "/uapi/domestic-futureoption/v1/quotations/inquire-price",
        {"FID_COND_MRKT_DIV_CODE": "F", "FID_INPUT_ISCD": "101W09"},
        ("output2", "bstp_nmix_prpr"),
    ),
    (
        "섹터(업종) 시세", "krx_sector / sector_rs",
        "FHPUP02140000", "/uapi/domestic-stock/v1/quotations/inquire-index-category-price",
        {"FID_COND_MRKT_DIV_CODE": "U", "FID_INPUT_ISCD": "0001",
         "FID_COND_SCR_DIV_CODE": "20214", "FID_MRKT_CLS_CODE": "K",
         "FID_BLNG_CLS_CODE": "0"},
        ("output", "output1"),
    ),
    (
        "등락률 순위(breadth)", "krx_breadth_provider",
        "FHPST01700000", "/uapi/domestic-stock/v1/ranking/fluctuation",
        {"fid_cond_mrkt_div_code": "J", "fid_cond_scr_div_code": "20170",
         "fid_input_iscd": "0000", "fid_rank_sort_cls_code": "0",
         "fid_input_cnt_1": "0", "fid_prc_cls_code": "0", "fid_input_price_1": "",
         "fid_input_price_2": "", "fid_vol_cnt": "", "fid_trgt_cls_code": "0",
         "fid_trgt_exls_cls_code": "0", "fid_div_cls_code": "0", "fid_rsfl_rate1": "",
         "fid_rsfl_rate2": ""},
        ("output",),
    ),
    (
        "거래량 순위(universe)", "krx_universe",
        "FHPST01710000", "/uapi/domestic-stock/v1/quotations/volume-rank",
        {"FID_COND_MRKT_DIV_CODE": "J", "FID_COND_SCR_DIV_CODE": "20171",
         "FID_INPUT_ISCD": "0000", "FID_DIV_CLS_CODE": "0", "FID_BLNG_CLS_CODE": "0",
         "FID_TRGT_CLS_CODE": "111111111", "FID_TRGT_EXLS_CLS_CODE": "000000",
         "FID_INPUT_PRICE_1": "", "FID_INPUT_PRICE_2": "", "FID_VOL_CNT": "",
         "FID_INPUT_DATE_1": ""},
        ("output",),
    ),
    (
        "종목별 투자자(수급)", "kis_supply_short_providers / supply_flow",
        "FHKST01010900", "/uapi/domestic-stock/v1/quotations/inquire-investor",
        {"FID_COND_MRKT_DIV_CODE": "J", "FID_INPUT_ISCD": "005930"},
        ("output",),
    ),
    (
        # ⚠️ 라벨 정정(2026-07-22): 최초 이 케이스를 "공매도 **잔고**"라 적은 것은 **틀렸다**.
        # `daily-short-sale` 은 공매도 **거래**(체결량/거래량 %)이고, KRX `get_shorting_balance_by_date`
        # 는 **잔고**(미상환/상장주식수 %)다 — 이름만 같고 의미가 다르다. `compute_short_signal` 은
        # 비중 급감을 "커버=스퀴즈 연료"로 읽는데, 거래 비중 감소는 커버가 아니라 신규 유입 감소일
        # 뿐이라 잔고는 그대로일 수 있다. 이 TR 을 잔고 seam 에 끼우면 조용한 오염이 된다.
        # KIS 에 공매도 *잔고* TR 이 있는지는 **미확인**(이 probe 는 daily-short-sale 만 쐈다).
        "공매도 거래(≠잔고)", "krx_short_interest 는 잔고 — 대체 아님",
        "FHPST04830000", "/uapi/domestic-stock/v1/quotations/daily-short-sale",
        {"FID_COND_MRKT_DIV_CODE": "J", "FID_INPUT_ISCD": "005930",
         "FID_INPUT_DATE_1": "20260714", "FID_INPUT_DATE_2": "20260721"},
        ("output1", "output2"),
    ),
)


def _dig(resp: dict, keys: tuple[str, ...]) -> tuple[bool, str]:
    """기대 필드에 실제 값이 있는지. (값있음, 요약문자열)."""
    for k in keys:
        v = resp.get(k)
        if isinstance(v, list) and v:
            first = v[0] if isinstance(v[0], dict) else {}
            nz = {kk: vv for kk, vv in first.items() if vv not in (None, "")}
            if nz:
                sample = ", ".join(f"{kk}={vv}" for kk, vv in list(nz.items())[:3])
                return True, f"{k}[{len(v)}행] {sample}"
        elif isinstance(v, dict) and v:
            nz = {kk: vv for kk, vv in v.items() if vv not in (None, "")}
            if nz:
                sample = ", ".join(f"{kk}={vv}" for kk, vv in list(nz.items())[:3])
                return True, f"{k} {sample}"
    return False, "기대 필드 공백"


# 필드명 실측 대상(SH-8.12 그룹 A) — 대체 provider 를 짜려면 rt_cd 뿐 아니라 **필드명**이 필요하다.
# `--fields` 모드는 이 역할들만 1콜씩 쏘고 응답 행의 **전체 키·값**을 찍는다(추측 금지·원칙 A).
_FIELD_DUMP_ROLES: tuple[str, ...] = ("종목별 투자자(수급)", "공매도 잔고")


def dump_fields(env_file: str, roles: tuple[str, ...] = _FIELD_DUMP_ROLES) -> int:
    """지정 역할의 응답 **전체 필드명+샘플값**을 출력(역할당 1콜). provider 구현용 계약 확정."""
    settings = load_env(env_file)
    TraderEnvGuard.check(settings)
    client = build_quote_client(settings)

    for role, current, tr, path, params, _expect in _CASES:
        if role not in roles:
            continue
        print(f"=== {role}  (현재: {current})")
        print(f"    TR={tr} path={path}")
        print(f"    params={params}")
        try:
            r: dict[str, Any] = client.query(tr_id=tr, path=path, params=params)
        except Exception as exc:
            print(f"    오류 {type(exc).__name__}: {str(exc)[:200]}\n")
            continue
        print(f"    rt_cd={r.get('rt_cd')} msg={str(r.get('msg1'))[:60]}")
        print(f"    envelope keys={sorted(r.keys())}")
        for key, val in r.items():
            if isinstance(val, list) and val and isinstance(val[0], dict):
                print(f"    --- {key}: {len(val)}행")
                for i, row in enumerate(val[:3]):
                    print(f"        [{i}] {row}")
            elif isinstance(val, dict) and val:
                print(f"    --- {key} (dict): {val}")
        print()
    return 0


def probe(env_file: str) -> int:
    settings = load_env(env_file)
    TraderEnvGuard.check(settings)
    client = build_quote_client(settings)

    print("=== KRX → KIS 대체 가능성 판정 (역할당 1콜) ===\n")
    verdicts: list[tuple[str, str]] = []
    for role, current, tr, path, params, expect in _CASES:
        print(f"--- {role}")
        print(f"    현재: {current}   후보 TR: {tr}")
        try:
            r: dict[str, Any] = client.query(tr_id=tr, path=path, params=params)
        except Exception as exc:
            print(f"    결과: 오류 {type(exc).__name__}: {str(exc)[:100]}\n")
            verdicts.append((role, "불가/오류"))
            continue
        rt = r.get("rt_cd")
        ok, summary = _dig(r, expect)
        print(f"    rt_cd={rt} msg={str(r.get('msg1'))[:40]}")
        print(f"    {'가능' if ok else '미확정'}: {summary}\n")
        verdicts.append((role, "가능" if ok else ("미확정" if rt == "0" else "불가")))

    print("=== 요약 ===")
    for role, v in verdicts:
        print(f"  {v:6} {role}")
    return 0


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--env-file", default="env/trade.env")
    ap.add_argument(
        "--fields",
        action="store_true",
        help="수급·공매도 역할의 응답 전체 필드명/샘플값 덤프(역할당 1콜) — provider 계약 확정용",
    )
    args = ap.parse_args()
    return dump_fields(args.env_file) if args.fields else probe(args.env_file)


if __name__ == "__main__":
    raise SystemExit(main())
