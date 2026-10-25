"""KIS 시장 전체 투자자 순매수 파서 + fetch (SH-8.16 — board_context 수급 축 KIS 1차).

**목적**(owner 2026-07-22 *"그것도 kis로 바꿔"*): 스캔 시장 레짐(board_context)의 투자자 수급
축을 pykrx(``get_market_trading_value_by_date``) 직접호출에서 **KIS 1차**로 뒤집는다. pykrx/MDC
스크래핑은 로그인 의존이라 SH-8.5·SH-8.11 에서 코스닥 지수·레짐을 통째로 결손시켰다. 같은 시각
KIS 는 정상 반환했다. **RD-8.9 이후 이 TR 이 board_context 수급의 유일 소스**다(pykrx 폴백 삭제).

## 실응답 확정 (2026-07-22 · lead 실측 · 추측 0)
TR ``FHPTJ04040000`` · path ``/uapi/domestic-stock/v1/quotations/inquire-investor-daily-by-market``
params(코스피)::

    {"FID_COND_MRKT_DIV_CODE": "U", "FID_INPUT_ISCD": "0001",
     "FID_INPUT_DATE_1": <YYYYMMDD 시작>, "FID_INPUT_ISCD_1": "KSP",
     "FID_INPUT_DATE_2": <YYYYMMDD 끝>,  "FID_INPUT_ISCD_2": "0001"}

코스닥은 ``FID_INPUT_ISCD``=``1001`` · ``FID_INPUT_ISCD_1``=``KSQ`` · ``FID_INPUT_ISCD_2``=``1001``.
응답 ``output`` = 일자별 최대 300행. 필드(실측)::

    stck_bsop_date  일자
    frgn_ntby_qty   외국인 순매수 (부호 有 — 실측 하락일 ``-7214``)
    orgn_ntby_qty   기관 순매수
    prsn_ntby_qty   개인 순매수 (미사용)

⚠️ **단위 = 순매수 수량(천주** — 2026-10-25 전 종목 주식수 합 ÷ 1,000 과 일치, ``investor_flow.UNIT_NOTE``). 구 폴백 소스 pykrx ``get_market_trading_value_by_date`` 는 순매수
**거래대금(원)** 이라 단위가 달랐다(RD-8.9 에서 폴백 삭제 — 이제 board 시계열은 항상 이 단위다).
소비자 계약(``compute_kr_flow_state``·market_regime.py)은
외국인 순매수의 **20일 z-score**(현재값 포함 window)로만 state(foreign_accum/distrib/neutral)를
가르므로 **절대 임계가 없고 시리즈 내 상대크기만** 쓴다 — 한 board 의 시계열을 **한 소스에서만**
채우면 단위가 달라도 state 는 불변이다. 단, raw 보조 metric ``foreign_cum{5,20}_krw`` 는 원이 아니라
천주 단위 주식수를 담는다(라벨과 단위 불일치 — trade-inert provenance 축이라 랭킹·게이트 무영향, 잔여 라벨
결함으로 보고). **한 시계열에 두 소스를 섞으면** 스케일 점프로 z-score 가 오염된다 — 새 소스를
추가하려면 board 단위 전환 계약을 다시 세워야 한다.

## 설계
순수 파서 + thin fetch 래퍼 분리(kis_supply_short_providers 동형) → 무네트워크 테스트.
fail-loud: 필수 필드가 **전 행** 부재 = 스키마 드리프트 → ``KisMarketInvestorFlowParseError``
(조용한 0 강등 금지). 빈 ``output`` = ``[]``(정상 — 휴장 구간 · board_context 는 빈 결과를
``blank_reasons`` 사유로 남기고 kr_flow 축을 omit 한다).
"""
from __future__ import annotations

import math
from typing import Any

from stockbot.shared.kis.client import KisReadOnlyClient
from stockbot.strategies.signals.flow_signals.supply_flow import InvestorFlowDay

INVESTOR_BY_MARKET_TR_ID = "FHPTJ04040000"
INVESTOR_BY_MARKET_PATH = (
    "/uapi/domestic-stock/v1/quotations/inquire-investor-daily-by-market"
)

# board → (FID_INPUT_ISCD, FID_INPUT_ISCD_1, FID_INPUT_ISCD_2). 실측 확정(2026-07-22).
_BOARD_PARAMS: dict[str, tuple[str, str, str]] = {
    "KOSPI": ("0001", "KSP", "0001"),
    "KOSDAQ": ("1001", "KSQ", "1001"),
}
_MARKET_DIV = "U"  # 지수/시장 구분

_KEY_DATE = "stck_bsop_date"
# 순매수 **수량**(천주 · 부호 有) — 모듈 docstring 참조(구 pykrx 폴백은 거래대금·원이었다).
_KEY_FOREIGN_NET = "frgn_ntby_qty"
_KEY_INST_NET = "orgn_ntby_qty"


class KisMarketInvestorFlowParseError(RuntimeError):
    """KIS 시장 투자자 순매수 응답 스키마 깨짐 — output 부재, 필수 필드 전멸 등. fail-loud."""


def _to_float(v: Any) -> float:
    """KIS 문자열 숫자 → float. 빈/비수치 → NaN(0 으로 강등하지 않는다 — 원칙 D)."""
    try:
        return float(str(v).strip())
    except (TypeError, ValueError):
        return math.nan


def _date_of(row: dict[str, Any]) -> str:
    raw = str(row.get(_KEY_DATE) or "").strip()
    digits = "".join(ch for ch in raw if ch.isdigit())
    return digits[:8] if len(digits) >= 8 else ""


def parse_kis_market_investor_flow(payload: Any) -> list[InvestorFlowDay]:
    """KIS inquire-investor-daily-by-market envelope → ``InvestorFlowDay`` 리스트(**날짜 오름차순**).

    ``output`` 컨테이너 부재 = 스키마 드리프트 → ``KisMarketInvestorFlowParseError``. 빈 리스트는
    정상(휴장). 필수 필드(date/foreign/inst)가 **전 행** 부재면 fail-loud(TR·필드명 변경 계약 파손).
    개별 행의 결측·두 net 모두 NaN 인 행은 버린다(0.0 으로 채우면 streak/z-score 를 거짓으로 흔든다).
    KIS 응답 정렬은 소스에 따라 다를 수 있어 마지막에 날짜 오름차순으로 재정렬한다(소비자 계약).
    """
    if not isinstance(payload, dict):
        raise KisMarketInvestorFlowParseError(
            f"KIS envelope is not a dict (got {type(payload).__name__})"
        )
    if "output" not in payload:
        raise KisMarketInvestorFlowParseError(
            f"KIS envelope missing 'output'; got keys {sorted(payload)}"
        )
    raw_rows = payload.get("output")
    if raw_rows is None:
        return []
    if not isinstance(raw_rows, list):
        raise KisMarketInvestorFlowParseError(
            f"KIS 'output' is not a list (got {type(raw_rows).__name__})"
        )
    rows = [r for r in raw_rows if isinstance(r, dict)]
    if rows:
        for key in (_KEY_DATE, _KEY_FOREIGN_NET, _KEY_INST_NET):
            if not any(key in row for row in rows):
                raise KisMarketInvestorFlowParseError(
                    f"KIS output rows missing required field {key!r}; "
                    f"got fields {sorted(rows[0])}"
                )

    out: list[InvestorFlowDay] = []
    for row in rows:
        date = _date_of(row)
        if not date:
            continue
        foreign = _to_float(row.get(_KEY_FOREIGN_NET))
        inst = _to_float(row.get(_KEY_INST_NET))
        if math.isnan(foreign) and math.isnan(inst):
            continue
        out.append(InvestorFlowDay(date=date, foreign_net=foreign, inst_net=inst))
    out.sort(key=lambda d: d.date)
    return out


def fetch_kis_market_investor_flow(
    client: KisReadOnlyClient, board: str, start: str, end: str
) -> list[InvestorFlowDay]:
    """KIS 시장 전체 투자자 순매수 1콜 → ``[start, end]`` 구간 ``InvestorFlowDay``(오름차순).

    board = ``"KOSPI"`` | ``"KOSDAQ"``. start/end = YYYYMMDD. 스캔당 board별 1콜이면 충분하다
    (board_context 가 스캔 생애주기 캐시). 파싱 후 ``[start, end]`` 창으로 자른다(방어적).

    ⚠️ 이 TR(FHPTJ04040000)은 **구간 조회가 아니다** — 공식 명세(open-trading-api examples_llm
    inquire_investor_daily_by_market): ``FID_INPUT_DATE_2`` 는 "입력 날짜1과 **동일날짜** 입력"이고,
    응답은 앵커 날짜에서 **과거 방향** 일별 시계열이다. 과거 실사고(DK-1 2026-08-16 진단):
    DATE_1=start(60일 전)·DATE_2=end 로 구간처럼 보내 앵커가 과거에 잡혔고, window 필터가
    앵커 당일 1행만 남겨 ``kr_flow_state`` z-score(20일 창)가 영구 None 이었다. 그래서 두 날짜
    모두 ``end``(최신 완료 거래일)로 보낸다.
    """
    params = _BOARD_PARAMS.get(board)
    if params is None:
        raise ValueError(f"unknown board {board!r} (expect KOSPI/KOSDAQ)")
    iscd, iscd1, iscd2 = params
    payload = client.query(
        tr_id=INVESTOR_BY_MARKET_TR_ID,
        path=INVESTOR_BY_MARKET_PATH,
        params={
            "FID_COND_MRKT_DIV_CODE": _MARKET_DIV,
            "FID_INPUT_ISCD": iscd,
            "FID_INPUT_DATE_1": end,
            "FID_INPUT_ISCD_1": iscd1,
            "FID_INPUT_DATE_2": end,
            "FID_INPUT_ISCD_2": iscd2,
        },
    )
    return [d for d in parse_kis_market_investor_flow(payload) if start <= d.date <= end]


__all__ = [
    "INVESTOR_BY_MARKET_PATH",
    "INVESTOR_BY_MARKET_TR_ID",
    "KisMarketInvestorFlowParseError",
    "fetch_kis_market_investor_flow",
    "parse_kis_market_investor_flow",
]
