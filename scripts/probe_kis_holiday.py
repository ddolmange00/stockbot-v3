#!/usr/bin/env python3
"""KIS 국내휴장일조회(CTCA0903R) probe — B-1-6① 거래일 캘린더 근본수정의 데이터경로 검증.

목적: trader의 stale 거래일 판정(11캘린더일 근사, kospi_regime_feed)과 is_kr_continuous_session
휴일 무인지의 근본수정에 쓸 KIS 휴장일 API가 **우리 키/env에서 실제로 작동하는지 + 실제 응답
필드명**을 실측한다(원칙 A — KIS 문서값 추정 금지, probe로 확정).

KIS 문서 기준(probe가 검증할 가설):
  TR_ID: CTCA0903R (국내휴장일조회) · GET /uapi/domestic-stock/v1/quotations/chk-holiday
  params: BASS_DT(기준일 YYYYMMDD) · CTX_AREA_NK="" · CTX_AREA_FK=""
  output rows: bass_dt · wday_dvsn_cd · bzdy_yn(영업일) · tr_day_yn(거래일) ·
               opnd_yn(개장일) · sttl_day_yn(결제일)
  ⚠️ 모의(paper) 미지원 가능성 — 실패 응답도 그대로 표면화(그게 이 probe의 답).

⚠️ read-only(계좌·주문 무관, 시장 메타데이터). 주말/장외 실행 가능(휴장일 데이터는 정적).
사용: python -m scripts.probe_kis_holiday --env-file env/trade.env [--base-date 20260613]
출력: env 종류 + rt_cd/msg_cd + row 수 + 첫 rows의 필드명/값. 비밀 미출력.
"""
from __future__ import annotations

import argparse
import json

from stockbot.markets.kr.sources.kis_quote_feed import build_quote_client
from stockbot.shared.utils.env_loader import TraderEnvGuard, load_env
from stockbot.shared.utils.logging import configure_logging, get_logger

log = get_logger(__name__)

_TR_ID = "CTCA0903R"
_PATH = "/uapi/domestic-stock/v1/quotations/chk-holiday"


def _build_client(settings, *, quote_namespace: bool):
    """read-only 클라이언트. quote_namespace=True면 KIS_QUOTE_*(P2-6, 계좌 없는 prod quote 키)로
    빌드(observe와 동일 패턴: KisQuoteOnlyConfig=계좌 필드 자체가 없어 주문 구조적 불가). False면
    trade.env 의 KIS 키(TraderEnvGuard 로 KIS_ENV·prod+ENABLE_TRADING 정합 검증)."""
    if not quote_namespace:
        TraderEnvGuard.check(settings)
        return build_quote_client(settings), settings.get("KIS_ENV")
    import httpx

    from stockbot.app.runtime.live_boot import build_quote_stack
    from stockbot.shared.kis.client import KisReadOnlyClient

    stack = build_quote_stack(settings, http=httpx.Client())
    if stack is None:
        raise SystemExit("KIS_QUOTE_* 미설정 — quote-split 모드 사용 불가")
    return (
        KisReadOnlyClient(stack.config, stack.token_manager, httpx.Client()),
        stack.config.env,
    )


def probe(env_file: str, base_date: str, *, quote_namespace: bool = False) -> int:
    settings = load_env(env_file)
    client, env_label = _build_client(settings, quote_namespace=quote_namespace)
    print(f"env={env_label} base_date={base_date} tr={_TR_ID}")
    try:
        envelope = client.query(
            tr_id=_TR_ID,
            path=_PATH,
            params={"BASS_DT": base_date, "CTX_AREA_NK": "", "CTX_AREA_FK": ""},
        )
    except Exception as exc:  # probe 도구: 실패 모드 자체가 답 — 타입+메시지 표면화(비밀 없음)
        print(f"FAILED: {type(exc).__name__}: {exc}")
        return 1
    rt_cd = envelope.get("rt_cd")
    msg_cd = envelope.get("msg_cd")
    print(f"rt_cd={rt_cd} msg_cd={msg_cd} msg1={envelope.get('msg1')}")
    rows = envelope.get("output")
    if not isinstance(rows, list):
        print(f"output type={type(rows).__name__} (list 아님) — 전체 키: {sorted(envelope)}")
        return 1
    print(f"rows={len(rows)}")
    for r in rows[:7]:
        print(json.dumps(r, ensure_ascii=False))
    if rows:
        print(f"필드명: {sorted(rows[0])}")
    return 0


def main() -> int:
    configure_logging(json_output=False)
    ap = argparse.ArgumentParser()
    ap.add_argument("--env-file", default="env/trade.env")
    ap.add_argument("--base-date", default="20260613")
    ap.add_argument(
        "--quote-namespace", action="store_true",
        help="KIS_QUOTE_*(P2-6 계좌 없는 quote 키)로 빌드 — 모의 미지원 TR의 prod 검증용",
    )
    args = ap.parse_args()
    return probe(args.env_file, args.base_date, quote_namespace=args.quote_namespace)


if __name__ == "__main__":
    raise SystemExit(main())
