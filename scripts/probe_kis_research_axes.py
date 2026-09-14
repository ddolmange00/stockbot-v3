#!/usr/bin/env python3
"""종목 리포트 심화 3축(컨센서스·수급 분해·대차)의 KIS 실응답 계약 확정 (read-only).

**목적**(owner 2026-08-01): *"raoni보다 훨씬 디테일하게 종목 정보 최대한 많이"*. 분석 리포트에
컨센서스(목표주가·투자의견)·일별 수급 시계열·공매도/대차 시계열을 얹으려면 **필드명이 필요하다**.
문서 추정으로 파서를 짜면 스키마가 틀렸을 때 조용히 빈 섹션이 되므로, 배선 전에 응답을 찍는다.

**파라미터 출처** = KIS 공식 `koreainvestment/open-trading-api` 저장소의 `examples_llm/`
(TR 별 검증 예제). 각 케이스 주석에 예제 파일 경로를 적어 두었다 — 파라미터 이름·필수값은
그 예제에서 그대로 가져왔고, **응답 필드는 아래 probe 로만 확정한다**(예제는 응답을 담지 않는다).

**판정 규칙** — 응답으로만 판단한다:
  · rt_cd=0 + 기대 컨테이너에 행 존재  → 배선 가능(필드명 확정)
  · rt_cd=0 이나 행 0/필드 공백        → 계약 미확정(파라미터·권한 재조사)
  · 권한/미신청 오류                   → 배선 불가(owner 신청 필요)

⚠️ KIS rate-limit 은 **앱키 단위 프로세스 전역**이고 가동 중 러너와 공유한다. 케이스당 **1콜만**
쏜다(전체 5콜). read-only 시세 조회 전용(build_quote_client = 계좌 필드 없음·주문 불가).
"""
from __future__ import annotations

import argparse
import sys
from datetime import datetime, timedelta
from pathlib import Path
from typing import Any
from zoneinfo import ZoneInfo

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))

from stockbot.markets.kr.sources.kis_quote_feed import build_quote_client
from stockbot.shared.utils.env_loader import TraderEnvGuard, load_env

_KST = ZoneInfo("Asia/Seoul")


def _cases(symbol: str, today: datetime) -> tuple[tuple[str, str, str, dict[str, str], tuple[str, ...]], ...]:
    """(축 이름, TR, path, params, 기대 컨테이너). 날짜는 호출 시각 기준으로 만든다."""
    end = today.strftime("%Y%m%d")
    year_ago = (today - timedelta(days=365)).strftime("%Y%m%d")
    month_ago = (today - timedelta(days=60)).strftime("%Y%m%d")
    return (
        (
            # examples_llm/domestic_stock/invest_opinion/invest_opinion.py
            # (국내주식-188 · FID_COND_SCR_DIV_CODE=16633 고정)
            "컨센서스: 종목 투자의견",
            "FHKST663300C0",
            "/uapi/domestic-stock/v1/quotations/invest-opinion",
            {
                "FID_COND_MRKT_DIV_CODE": "J",
                "FID_COND_SCR_DIV_CODE": "16633",
                "FID_INPUT_ISCD": symbol,
                "FID_INPUT_DATE_1": year_ago,
                "FID_INPUT_DATE_2": end,
            },
            ("output",),
        ),
        (
            # examples_llm/domestic_stock/invest_opbysec/invest_opbysec.py
            # (국내주식-189 · 16634 고정 · FID_DIV_CLS_CODE 0=전체)
            "컨센서스: 증권사별 투자의견",
            "FHKST663400C0",
            "/uapi/domestic-stock/v1/quotations/invest-opbysec",
            {
                "FID_COND_MRKT_DIV_CODE": "J",
                "FID_COND_SCR_DIV_CODE": "16634",
                "FID_INPUT_ISCD": symbol,
                "FID_DIV_CLS_CODE": "0",
                "FID_INPUT_DATE_1": year_ago,
                "FID_INPUT_DATE_2": end,
            },
            ("output",),
        ),
        (
            # examples_llm/domestic_stock/estimate_perform/estimate_perform.py
            # (국내주식-187 · params 는 SHT_CD 하나 · output1~4)
            "컨센서스: 추정실적",
            "HHKST668300C0",
            "/uapi/domestic-stock/v1/quotations/estimate-perform",
            {"SHT_CD": symbol},
            ("output1", "output2", "output3", "output4"),
        ),
        (
            # examples_llm/domestic_stock/investor_trade_by_stock_daily/
            #   investor_trade_by_stock_daily.py (FID_ORG_ADJ_PRC·FID_ETC_CLS_CODE = 공란)
            "수급: 투자자 일별 분해",
            "FHPTJ04160001",
            "/uapi/domestic-stock/v1/quotations/investor-trade-by-stock-daily",
            {
                "FID_COND_MRKT_DIV_CODE": "J",
                "FID_INPUT_ISCD": symbol,
                "FID_INPUT_DATE_1": end,
                "FID_ORG_ADJ_PRC": "",
                "FID_ETC_CLS_CODE": "",
            },
            ("output1", "output2"),
        ),
        (
            # examples_llm/domestic_stock/daily_short_sale/daily_short_sale.py
            # 이미 provider 가 있는 TR(kis_supply_short_providers)이지만, 시계열 영속에 쓸
            # **전체 필드**는 미확정이었다(기존 문서는 4개 필드만 발췌). 여기서 전량 확정한다.
            "공매도: 일별 공매도 거래",
            "FHPST04830000",
            "/uapi/domestic-stock/v1/quotations/daily-short-sale",
            {
                "FID_COND_MRKT_DIV_CODE": "J",
                "FID_INPUT_ISCD": symbol,
                "FID_INPUT_DATE_1": month_ago,
                "FID_INPUT_DATE_2": end,
            },
            ("output2",),
        ),
        (
            # examples_llm/domestic_stock/daily_loan_trans/daily_loan_trans.py
            # (MRKT_DIV_CLS_CODE 3=종목 · 1콜 최대 100건)
            "대차: 일별 대차거래추이",
            "HHPST074500C0",
            "/uapi/domestic-stock/v1/quotations/daily-loan-trans",
            {
                "MRKT_DIV_CLS_CODE": "3",
                "MKSC_SHRN_ISCD": symbol,
                "START_DATE": month_ago,
                "END_DATE": end,
                "CTS": "",
            },
            ("output1", "output2"),
        ),
        (
            # examples_llm/domestic_stock/daily_credit_balance/daily_credit_balance.py
            # (국내주식-058 · FID_COND_SCR_DIV_CODE=20476 고정 · FID_INPUT_DATE_1 = **결제일 기준
            #  조회 기준일**). 기존 provider(kis_credit_provider)는 DATE_1 을 공란으로 보내
            #  "최근 30건"만 받았고, 그 때문에 응답 필드 집합을 잔고율 2개로만 기록해 두었다.
            #  실거래일을 넣어 **융자 잔고금액(whol_loan_rmnd_amt)·대주 3종**의 실존을 확정한다.
            "신용: 일별 신용잔고",
            "FHPST04760000",
            "/uapi/domestic-stock/v1/quotations/daily-credit-balance",
            {
                "FID_COND_MRKT_DIV_CODE": "J",
                "FID_COND_SCR_DIV_CODE": "20476",
                "FID_INPUT_ISCD": symbol,
                "FID_INPUT_DATE_1": end,
            },
            ("output",),
        ),
    )


def _summarize(payload: dict[str, Any], expect: tuple[str, ...]) -> tuple[bool, str]:
    for key in expect:
        value = payload.get(key)
        if isinstance(value, list) and value:
            return True, f"{key}[{len(value)}행]"
        if isinstance(value, dict) and any(v not in (None, "") for v in value.values()):
            return True, f"{key}(dict)"
    return False, "기대 컨테이너 비어 있음"


def probe(env_file: str, symbol: str, *, only: str | None, asof: str | None) -> int:
    settings = load_env(env_file)
    TraderEnvGuard.check(settings)
    client = build_quote_client(settings, probe_auth=True)
    now = datetime.now(_KST)
    if asof is not None:
        # 휴장일에는 거래일 파라미터를 요구하는 TR 이 조회 실패한다(실측: FHPTJ04160001 이
        # 일요일 날짜에 rt_cd=2 OPSQ2001). 마지막 거래일을 직접 지정해 재확인하기 위한 스위치다.
        now = datetime.strptime(asof, "%Y%m%d").replace(tzinfo=_KST)

    print(f"=== 종목 리포트 심화 3축 KIS 실응답 probe ({symbol}, 케이스당 1콜) ===")
    print(f"    now(KST)={now.isoformat()}\n")
    verdicts: list[tuple[str, str]] = []
    for name, tr, path, params, expect in _cases(symbol, now):
        if only is not None and only not in name and only != tr:
            continue
        print(f"--- {name}")
        print(f"    TR={tr} path={path}")
        print(f"    params={params}")
        try:
            payload: dict[str, Any] = client.query(tr_id=tr, path=path, params=params)
        except Exception as exc:
            print(f"    결과: 오류 {type(exc).__name__}: {str(exc)[:300]}\n")
            verdicts.append((name, "불가/오류"))
            continue
        print(f"    rt_cd={payload.get('rt_cd')} msg={str(payload.get('msg1'))[:60]}")
        print(f"    envelope keys={sorted(payload.keys())}")
        for key, value in payload.items():
            if isinstance(value, list) and value and isinstance(value[0], dict):
                print(f"    --- {key}: {len(value)}행  keys={sorted(value[0])}")
                for index, row in enumerate(value[:3]):
                    print(f"        [{index}] {row}")
            elif isinstance(value, dict) and value:
                print(f"    --- {key} (dict) keys={sorted(value)}")
                print(f"        {value}")
        ok, summary = _summarize(payload, expect)
        print(f"    판정: {'가능' if ok else '미확정'} — {summary}\n")
        verdicts.append((name, "가능" if ok else ("미확정" if payload.get("rt_cd") == "0" else "불가")))

    print("=== 요약 ===")
    for name, verdict in verdicts:
        print(f"  {verdict:8} {name}")
    return 0


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--env-file", default="env/trade.env")
    parser.add_argument("--symbol", default="005930")
    parser.add_argument("--only", help="축 이름 부분일치 또는 TR 로 한 케이스만 호출(1콜)")
    parser.add_argument("--asof", help="YYYYMMDD — 날짜 파라미터 기준일(기본 오늘). 휴장일 회피용")
    args = parser.parse_args()
    return probe(args.env_file, args.symbol, only=args.only, asof=args.asof)


if __name__ == "__main__":
    raise SystemExit(main())
