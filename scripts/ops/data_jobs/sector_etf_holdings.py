#!/usr/bin/env python3
"""섹터 ETF 편입 관측 생산자 — 국장(KIS ETF 구성종목).

    python scripts/ops/data_jobs/sector_etf_holdings.py --market KR [--env-file env/trade.env]

**관측 전용 · 판단 가중 0**: 섹터 소속 정본(국장 KIS 지수업종 · 미장 NASDAQ 스크리너)을 바꾸지 않는다.
지도(`ui.market_map.v1`)의 "같은 섹터 ETF" 연결(`link_kinds.SECTOR_ETF`)만 이 파일을 읽는다.

국장(``--market KR``):

* 펀드 목록 = `config/kr_sector_etfs.json`(TIGER 200 섹터 계열 — 코스피200 을 섹터로 나눈 지수 추종이라
  미장 SPDR 11 펀드와 같은 모양). 코드마다 **이름을 확인**한다: 종목명 사전
  (`state/symbol_dictionary.json` 국장 ETF 행)의 이름에 ``name_contains`` 가 들어 있어야 싣는다. 사전이
  없거나 이름이 다르면 그 펀드는 빼고 ``receipts`` 에 ``NAME_UNVERIFIED`` · ``NAME_MISMATCH`` 로 남긴다.
* 원천 = KIS 시세 TR ``FHKST121600C0`` `/uapi/etfetn/v1/quotations/inquire-component-stock-price`
  (``FID_COND_MRKT_DIV_CODE=J`` · ``FID_INPUT_ISCD=<ETF>`` · ``FID_COND_SCR_DIV_CODE=11216`` — KIS
  open-trading-api `examples_llm/etfetn/inquire_component_stock_price`). ``output2`` 행 = 구성 종목
  (``stck_shrn_iscd`` 코드 · ``hts_kor_isnm`` 이름 · ``etf_cnfg_issu_rlim`` 비중%). 사전의 국장 주식이
  아닌 행(현금·선물 등)은 싣지 않고 수만 센다. ``output1.etf_cnfg_issu_cnt``(구성 종목 수)를 함께 싣는다.
* 계좌 없는 시세 키(`KIS_QUOTE_*`)만 쓴다(`stockbot_io.providers.kis.KisQuoteClient` — 시세 TR 외 거부).
* 출력 = ``<data-root>/state/kr_sector_etf_holdings.json``(`kr_sector_etf_holdings.v1` — 미장 파일과 같은
  `funds[{fund_ticker, fund_name, as_of, holding_count, holdings[{symbol, name, weight_pct}]}]` 모양).
  ``as_of`` = 조회한 KST 날짜(KIS 가 내주는 그 시각의 구성 — 기준일 칸이 응답에 없다).
  전 펀드 실패면 직전 파일을 그대로 둔다(종료 2).

미장(``--market US``, SPDR Select Sector 일간 보유종목을 ssga.com 에서 받던 경로)은 2026-10-18 에 뺐다 —
리드 결정: 약관이 우리 자동 이용을 명시적으로 허락하지 않는 상용 원천은 제거한다(발행처 약관 미확인,
`docs/research/2026-10-18-source-terms-addendum.md` C10). 그 수집기 `spdr_sector_holdings` 와 수집 게이트
``SPDR_SECTOR_HOLDINGS_ENABLED`` 도 함께 빠졌다. 이미 저장된 ``us/state/us_sector_etf_holdings.json`` 은
그대로 두고(삭제는 owner 결정) 지도(`stock-host` atlas)가 남은 파일만 읽는다. 등록된 작업은 원래
``--market KR`` 만 돈다.

권장 일정: 국장 장마감 뒤 18:30 KST(다음 거래일 PDF 가 반영된 뒤).
"""

from __future__ import annotations

import argparse
import sys
from collections.abc import Callable, Mapping
from datetime import UTC, datetime
from pathlib import Path
from typing import Any

sys.path.insert(0, str(Path(__file__).resolve().parent))
import _refdata as rd

JOB = "sector_etf_holdings"
KR_SCHEMA = "kr_sector_etf_holdings.v1"
ETF_COMPONENT_TR = "FHKST121600C0"
ETF_COMPONENT_PATH = "/uapi/etfetn/v1/quotations/inquire-component-stock-price"
DEFAULT_CONFIG = rd.REPO / "config" / "kr_sector_etfs.json"


def _squash(text: str) -> str:
    return "".join(str(text).split()).upper()


def _number(value: Any) -> float | None:
    try:
        number = float(str(value).replace(",", "").strip())
    except (TypeError, ValueError):
        return None
    return number if number == number and abs(number) != float("inf") else None


def parse_components(
    payload: Mapping[str, Any], stock_codes: Mapping[str, str]
) -> tuple[list[dict[str, Any]], int, int | None]:
    """KIS ETF 구성종목 응답 → (국장 주식 구성 행, 뺀 행 수, 선언 구성 종목 수).

    ``output2`` 가 없으면 계약 이탈(KeyError). 행 이름은 사전 이름이 있으면 사전 것(한 사전 규칙),
    비중은 원값(%). 같은 코드가 두 번이면 첫 행.
    """
    rows = payload.get("output2")
    if not isinstance(rows, list):
        raise KeyError("output2 가 배열이 아님(ETF 구성종목 응답 계약 이탈)")
    head = payload.get("output1")
    head = head[0] if isinstance(head, list) and head else head
    declared = None
    if isinstance(head, Mapping):
        count = _number(head.get("etf_cnfg_issu_cnt"))
        declared = int(count) if count is not None else None
    holdings: list[dict[str, Any]] = []
    seen: set[str] = set()
    excluded = 0
    for row in rows:
        if not isinstance(row, Mapping):
            excluded += 1
            continue
        code = str(row.get("stck_shrn_iscd") or "").strip()
        if code not in stock_codes or code in seen:
            excluded += 1
            continue
        seen.add(code)
        holdings.append({
            "symbol": code,
            "name": stock_codes[code] or str(row.get("hts_kor_isnm") or "").strip() or None,
            "weight_pct": _number(row.get("etf_cnfg_issu_rlim")),
        })
    return holdings, excluded, declared


def _dictionary_kr(data_root: Path) -> tuple[dict[str, str], dict[str, str], str | None]:
    """(국장 주식 코드 → 이름, ETF 코드 → 이름, 사유). 사전이 없으면 빈 두 개 + 사유."""
    doc = rd.read_json(data_root / "state" / "symbol_dictionary.json")
    block = (doc.get("markets") or {}).get("KR") if isinstance(doc, dict) else None
    rows = block.get("rows") if isinstance(block, dict) else None
    if not isinstance(rows, dict) or not rows:
        return {}, {}, "종목명 사전(state/symbol_dictionary.json) 국장 블록 없음 — symbol_dictionary 작업 먼저"
    stocks = {code: str(row[0] or "") for code, row in rows.items() if isinstance(row, list) and len(row) >= 4 and row[3] == "STOCK"}
    etfs = {code: str(row[0] or "") for code, row in rows.items() if isinstance(row, list) and len(row) >= 4 and row[3] == "ETF"}
    return stocks, etfs, None


def run_kr(
    data_root: Path,
    config_path: Path,
    client_get: Callable[[str, str, Mapping[str, str]], Mapping[str, Any]] | None,
    now: datetime,
    log: Callable[[str], None],
) -> int:
    config = rd.read_json(config_path)
    funds_cfg = config.get("funds") if isinstance(config, dict) else None
    if not isinstance(funds_cfg, list) or not funds_cfg:
        log(f"펀드 목록을 읽지 못했다: {config_path}")
        return rd.EXIT_USAGE
    stocks, etfs, reason = _dictionary_kr(data_root)
    if reason:
        log(reason)
        return rd.EXIT_USAGE
    if client_get is None:
        log("시세 키 없음 — KIS ETF 구성종목을 부를 수 없다")
        return rd.EXIT_SOURCE
    kst_date = rd.local_date("KR", now)
    funds: list[dict[str, Any]] = []
    receipts: list[dict[str, Any]] = []
    for item in funds_cfg:
        code = str(item.get("code") or "").strip()
        expected = str(item.get("name_contains") or "")
        master_name = etfs.get(code)
        if master_name is None:
            receipts.append({"fund_ticker": code, "status": "NAME_UNVERIFIED", "reason": "사전 국장 ETF 행에 이 코드 없음"})
            continue
        if _squash(expected) not in _squash(master_name):
            receipts.append({"fund_ticker": code, "status": "NAME_MISMATCH", "reason": f"사전 이름 '{master_name}' 에 '{expected}' 없음"})
            continue
        try:
            payload = client_get(
                ETF_COMPONENT_PATH,
                ETF_COMPONENT_TR,
                {"FID_COND_MRKT_DIV_CODE": "J", "FID_INPUT_ISCD": code, "FID_COND_SCR_DIV_CODE": "11216"},
            )
            holdings, excluded, declared = parse_components(payload, stocks)
        except Exception as exc:
            receipts.append({"fund_ticker": code, "status": "ERROR", "reason": f"{type(exc).__name__}: {str(exc)[:160]}"})
            continue
        if not holdings:
            receipts.append({"fund_ticker": code, "status": "EMPTY", "reason": f"국장 주식 구성 행 0(뺀 행 {excluded})"})
            continue
        funds.append({
            "fund_ticker": code,
            "fund_name": master_name,
            "sector_label": item.get("sector"),
            "as_of": kst_date,
            "holding_count": len(holdings),
            "declared_count": declared,
            "excluded_rows": excluded,
            "holdings": holdings,
        })
        receipts.append({"fund_ticker": code, "status": "OK", "reason": None})
    errors = [r["fund_ticker"] for r in receipts if r["status"] != "OK"]
    path = data_root / "state" / "kr_sector_etf_holdings.json"
    if not funds:
        log(f"전 펀드 실패 — 직전 파일 유지 {receipts}")
        return rd.EXIT_SOURCE
    payload = {
        "schema": KR_SCHEMA,
        "kst_date": kst_date,
        "generated_at_utc": rd.utc_iso(now),
        "source": f"KIS ETF 구성종목시세({ETF_COMPONENT_TR})",
        "family": config.get("family"),
        "role": "OBSERVATION_ONLY_NOT_SECTOR_SSOT",
        "decision_weight": 0.0,
        "analysis_unit": "DAY_LEVEL",
        "funds": sorted(funds, key=lambda f: f["fund_ticker"]),
        "receipts": receipts,
        "health": {"status": "PARTIAL" if errors else "OK", "fund_count": len(funds), "failed": errors},
    }
    try:
        rd.write_json(path, payload)
    except Exception as exc:
        log(f"쓰기 실패 {path}: {type(exc).__name__}")
        return rd.EXIT_WRITE
    log(f"done → {path} 펀드 {len(funds)} · 실패 {errors}")
    return rd.EXIT_PARTIAL if errors else rd.EXIT_OK


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(description="섹터 ETF 편입 관측(국장 KIS)")
    parser.add_argument("--market", required=True, choices=("KR",))
    parser.add_argument("--data-root", default=str(rd.default_data_root()))
    parser.add_argument("--env-file", default=None)
    parser.add_argument("--config", default=str(DEFAULT_CONFIG))
    return parser


def main(
    argv: list[str] | None = None,
    *,
    client_get: Callable[[str, str, Mapping[str, str]], Mapping[str, Any]] | None = None,
    now: datetime | None = None,
) -> int:
    args = build_parser().parse_args(argv)
    data_root = Path(args.data_root)
    moment = now or datetime.now(UTC)
    log = rd.JobLog(data_root, JOB, args.market, moment)
    log(f"start market={args.market}")
    if client_get is None:
        try:
            client = rd.build_quote_client(rd.quote_environ(args.env_file, log), data_root)
            client_get = client.get
        except Exception as exc:
            log(f"시세 클라이언트를 만들지 못했다({type(exc).__name__}: {exc})")
    return run_kr(data_root, Path(args.config), client_get, moment, log)


if __name__ == "__main__":
    raise SystemExit(main())
