#!/usr/bin/env python3
"""KIS 펀더멘털 5종 endpoint paper probe (T6 데이터경로 unblock 도구).

V3의 read-only KIS 스택(engine/shared/kis, 계좌 없는 quote 키)으로 KIS 재무 5종 endpoint를 호출해 **paper
응답의 실제 필드명**을 출력한다. 목적: Piotroski/SUE 순수 모듈(v3_discord/scanner/{piotroski,sue_pead}.py)
이 기대하는 KIS 필드명(thtr_ntin·op_prfi·cptl_ntin_rate·lblt_rate·crnt_rate·cpfn·sale_totl_rate·
sale_account·total_aset)이 **paper에서도 동일한지 실측 검증**(원칙 A — 추정 금지, V2 vwap 사고 방지).

⚠️ read-only(시세성 재무데이터, 계좌·주문 무관). 장중 1회 실행 권장(시장 데이터 가용 시점).
V2 production 검증 TR/경로(data/providers/kis_api.py:1953-1957):
  FHKST66430100 balance-sheet · FHKST66430200 income-statement · FHKST66430300 financial-ratio ·
  FHKST66430400 profit-ratio · FHKST66430600 stability-ratio. params=FID_DIV_CLS_CODE("0"=연간)·
  fid_cond_mrkt_div_code("J")·fid_input_iscd(ticker).

사용: python -m scripts.probe_kis_fundamentals --env-file env/trade.env [--ticker 005930]
출력: endpoint별 output row 수 + 첫 row의 필드명(key) + stac_yymm 목록. 비밀 미출력.
"""
from __future__ import annotations

import argparse

from stockbot.markets.kr.sources.kis_quote_feed import build_quote_client
from stockbot.shared.utils.env_loader import TraderEnvGuard, load_env
from stockbot.shared.utils.logging import configure_logging, get_logger

log = get_logger(__name__)

# (라벨, TR_ID, endpoint 경로) — V2 production 검증값
_FINANCE_ENDPOINTS: tuple[tuple[str, str, str], ...] = (
    ("balance-sheet", "FHKST66430100", "/uapi/domestic-stock/v1/finance/balance-sheet"),
    ("income-statement", "FHKST66430200", "/uapi/domestic-stock/v1/finance/income-statement"),
    ("financial-ratio", "FHKST66430300", "/uapi/domestic-stock/v1/finance/financial-ratio"),
    ("profit-ratio", "FHKST66430400", "/uapi/domestic-stock/v1/finance/profit-ratio"),
    ("stability-ratio", "FHKST66430600", "/uapi/domestic-stock/v1/finance/stability-ratio"),
)

# Piotroski/SUE가 기대하는 KIS 필드(검증 대상): present/absent를 표면화.
_EXPECTED_FIELDS = {
    "income-statement": ["thtr_ntin", "op_prfi", "bsop_prti", "sale_account", "sale_totl_prfi"],
    "balance-sheet": ["total_aset", "cpfn"],
    "profit-ratio": ["cptl_ntin_rate", "sale_totl_rate"],
    "financial-ratio": ["lblt_rate"],
    "stability-ratio": ["crnt_rate", "lblt_rate"],
}


def _rows(envelope: dict) -> list[dict]:
    """KIS 재무 응답 본문 rows(output 또는 output1). 리스트 아니면 []."""
    for key in ("output", "output1"):
        v = envelope.get(key)
        if isinstance(v, list):
            return [r for r in v if isinstance(r, dict)]
    return []


def probe(env_file: str, ticker: str) -> int:
    settings = load_env(env_file)
    TraderEnvGuard.check(settings)  # trade.env KIS_ENV·prod+ENABLE_TRADING 정합
    client = build_quote_client(settings)
    params = {
        "FID_DIV_CLS_CODE": "0",          # 0=연결 연간
        "fid_cond_mrkt_div_code": "J",
        "fid_input_iscd": ticker,
    }
    print(f"=== KIS 펀더 5종 paper probe (ticker={ticker}) ===")
    any_fail = False
    for label, tr_id, path in _FINANCE_ENDPOINTS:
        try:
            env = client.query(tr_id=tr_id, path=path, params=params)
        except Exception as exc:
            print(f"\n[{label}] ({tr_id}) FAIL: {type(exc).__name__}: {exc}")
            any_fail = True
            continue
        rows = _rows(env)
        print(f"\n[{label}] ({tr_id}) rows={len(rows)} rt_cd={env.get('rt_cd')}")
        if not rows:
            print(f"  ⚠️ output rows 0 (msg={env.get('msg1')})")
            any_fail = True
            continue
        keys = sorted(rows[0].keys())
        print(f"  fields({len(keys)}): {', '.join(keys)}")
        print(f"  stac_yymm: {[r.get('stac_yymm') for r in rows[:6]]}")
        expected = _EXPECTED_FIELDS.get(label, [])
        present = [f for f in expected if f in rows[0]]
        missing = [f for f in expected if f not in rows[0]]
        print(f"  expected present: {present}")
        if missing:
            print(f"  ⚠️ expected MISSING (paper 필드명 다를 수 있음 — 원칙 A): {missing}")
    print("\n=== probe 종료 ===")
    print("→ 모든 expected 필드 present면 Piotroski/SUE 데이터 fetch를 그대로 배선.")
    print("→ MISSING 있으면 출력된 실제 필드명으로 snapshot 매핑 수정 후 배선(V2 vwap 사고 방지).")
    return 1 if any_fail else 0


def main(argv: list[str] | None = None) -> int:
    ap = argparse.ArgumentParser(description="KIS 펀더 5종 paper field probe")
    ap.add_argument("--env-file", default="env/trade.env", help="trade.env (KIS 키)")
    ap.add_argument("--ticker", default="005930", help="6자리 KR 종목코드")
    ap.add_argument("--log-json", action="store_true")
    args = ap.parse_args(argv)
    configure_logging(level="INFO", json_output=args.log_json)
    return probe(args.env_file, args.ticker)


if __name__ == "__main__":
    raise SystemExit(main())
