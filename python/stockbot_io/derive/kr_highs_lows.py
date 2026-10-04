"""KOSPI 52주 신고가·신저가 종목 수 — 공포·탐욕 '주가 강도'의 본뜻(`plan/DAT.md` DAT-22 잔여 ①, 산출 판본 3.0.0).

한 거래일 D 의 값:

* 보드 = 그날 KRX 유가증권 일별(`sto/stk_bydd_trd`, `providers.kr.krx_market_context.board_quotes`)의 KOSPI 종목 중
  체결이 있고 전일 대비가 있는 종목. 그날 값(고가·저가·종가·전일 대비)은 그 응답 그대로다.
* 이력 = lake `bars`(`market=KR/tf=D1`)의 **D 이전** 52주(D - 364일 ≤ 날 < D) 일봉 — 원천과 무관하게 봉 하나의 가장
  높은 revision. D 당일과 그 뒤의 봉은 읽지 않는다(미래 값 없음). 봉 = 종목·세션 날짜당 하나(`stock_lake::d1_session`,
  DAT-6): 한 세션이 두 라벨로 있으면 규칙이 하나만 남기고, 버린 것은 ``skipped`` 에 수로 남긴다(조용히 버리지 않는다).
* 신고가 = D 고가 > 창 안 고가의 최댓값 · 신저가 = D 저가 < 창 안 저가의 최솟값(같으면 세지 않는다).

행을 쓰는 조건(하나라도 못 미치면 **행 없이** 사유만 남긴다 — 값 없음(MISSING) 행은 첫 수신으로 자리를 잡아 나중의
값을 막으므로 쓰지 않고, 다음 실행이 다시 본다):

1. 창 안의 모든 거래일에 KRX 보드 전체 수집 표지(`coverage:D1:<날>:krx_openapi:ALL`, `scripts/ops/backfill_krx_board.py`
   · `scripts/ops/ingest_daily.py`)가 있다. 거래일 = lake 에 KR 일봉 행(원천 무관 — 이관분·기준지수 포함)이 하나라도 있는 날
   과 이번 실행이 KRX 보드 행을 받은 날의 합 — 적재가 늦은 어제가 창에서 조용히 빠지지 않게.
2. lake 의 첫 거래일이 창 시작 + ``REACH_DAYS`` 안 — 이력이 창을 덮는다.

종목 자격(못 미치면 세지 않고 수만 남긴다 — 행의 ``sample_n`` = 센 종목 수):

* 창 안 봉 수가 창 거래일의 ``MIN_SHARE``(90%) 이상 — 상장 1년 미만·긴 거래정지 종목은 52주 비교가 성립하지 않는다.
* 창 안 이웃한 봉의 종가 비가 KRX 가격제한폭(±30%) 안 — 넘으면 기업행위(분할·병합·무상증자 등)로 가격 기준이 바뀐
  것이다(원가 이력에서 가짜 신저가·신고가가 된다).
* 그날 기준가(종가 - 전일 대비)가 이력의 마지막 종가와 같다 — 다르면 그날 기준가가 조정됐거나(기업행위 효력일) 이력이
  다른 가격 기준이다(이관분 = 수정주가, KRX = 원가: 그 사이에 기업행위가 있던 종목).

잔여(알고 있는 한계): 가격제한폭 안의 작은 기준가 조정(소규모 유상증자 등)이 창 **안쪽**에서 일어난 종목은 거르지
못한다 — 원가 이력에 그 조정만큼의 계단이 남는다. 수정 계수 계층(DAT-13) 전까지의 한계다.

계산(이력 읽기·창 판정·종목 자격·셈·사유 문구)은 Rust `stock_data::kr_derive::highs_lows`
(`stockcore.kr_highs_lows`, STR-25 S6)다 — lake 월 파티션도 Rust 가 직접 읽어 1년치 보드 행이 파이썬 dict 로
오가지 않는다. 여기 남는 것은 거래소 달력(행의 `ts_ns` = 그날 개장)과 `features` 행 표기다.

판단 권한 0: 개수만 만든다(점수화는 `kr_fear_greed`).
"""

from __future__ import annotations

from collections.abc import Mapping
from pathlib import Path

import stockcore

from ..normalize.bars import call_kernel, session_open_ns
from ..normalize.features import NormalizedFeatures, feature_row
from ..providers.kr.krx_market_context import BoardQuote

#: 이름·창·자격 상수는 커널(`stock_data::kr_derive::highs_lows`)의 것이다.
_KERNEL = stockcore.kr_highs_lows_constants()
MARKET: str = _KERNEL["market"]
HIGH_ID: str = _KERNEL["high_id"]
LOW_ID: str = _KERNEL["low_id"]
#: 보드 전체를 수집한 원천(`providers.kr.krx_daily.PROVIDER_ID`) — 그 원천의 ALL 표지만 "그날 보드 전체"다.
BOARD_SOURCE: str = _KERNEL["board_source"]
#: 52주 = 364일(D 제외).
WINDOW_DAYS: int = _KERNEL["window_days"]
#: 종목 창 봉 수 ÷ 창 거래일의 하한.
MIN_SHARE: float = _KERNEL["min_share"]
#: KRX 유가증권 가격제한폭(2015-06-15 부터 ±30%).
PRICE_LIMIT: float = _KERNEL["price_limit"]


def _sessions_line(sessions: Mapping[str, object]) -> str | None:
    """52주 이력을 읽으며 세션당 봉 하나 규칙이 버린 것 — 없으면 ``None``. 두 라벨 세션·버린 행·UNKNOWN 세션(원가
    둘이 달라 봉 없음)·커널이 센 두 번째 라벨을 수로 적는다."""
    split = int(sessions.get("split_sessions", 0) or 0)
    kernel = int(sessions.get("history_split_labels", 0) or 0)
    if split == 0 and kernel == 0:
        return None
    unknown = sessions.get("unknown") or []
    days = sorted({str(item.get("day")) for item in unknown if isinstance(item, Mapping)})
    return (
        f"{HIGH_ID}·{LOW_ID} 52주 이력: 한 세션 두 라벨 {split}건 — 세션당 봉 하나"
        f"({sessions.get('rule')}: 이관분 버림 {sessions.get('migrated_dropped', 0)} · "
        f"같은 값 버림 {sessions.get('agreeing_dropped', 0)} · 늦게 안 것 버림 {sessions.get('later_dropped', 0)} · "
        f"행 {sessions.get('rows_dropped', 0)}) · 원가 불일치로 봉 없음 {len(unknown)}"
        + (f"({', '.join(days)})" if days else "")
        + (f" · 커널이 본 두 번째 라벨 {kernel}" if kernel else "")
    )


def derive_rows(
    lake_root: Path, quotes_by_day: Mapping[str, list[BoardQuote]], now_ns: int
) -> NormalizedFeatures:
    """거래일(`YYYY-MM-DD`) → 그날 KOSPI 보드 → 신고가·신저가 행. 행의 ``available_at_ns`` = 지금(산출 시각 — 이력을
    읽은 순간이 값이 알려진 순간이다)."""
    report = NormalizedFeatures()
    events = call_kernel(
        stockcore.kr_highs_lows,
        str(lake_root),
        {
            day: [(q.symbol, str(q.high), str(q.low), str(q.close), str(q.change)) for q in quotes]
            for day, quotes in quotes_by_day.items()
        },
    )
    for event in events:
        if event[0] == "skip":
            report.skipped.append(event[1])
            continue
        if event[0] == "d1_sessions":
            line = _sessions_line(event[1])
            if line:
                report.skipped.append(line)
            continue
        _kind, day_iso, highs, lows, counted, note = event
        at = session_open_ns(MARKET, day_iso)
        for feature_id, value in ((HIGH_ID, highs), (LOW_ID, lows)):
            report.rows.append(
                feature_row(
                    MARKET,
                    feature_id,
                    at,
                    now_ns,
                    kind="QTY",
                    raw=value,
                    scale=0,
                    sample_n=counted,
                )
            )
        if note:
            report.skipped.append(note)
    return report


__all__ = [
    "BOARD_SOURCE",
    "HIGH_ID",
    "LOW_ID",
    "MIN_SHARE",
    "PRICE_LIMIT",
    "WINDOW_DAYS",
    "derive_rows",
]
