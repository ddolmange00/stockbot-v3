"""KIS 일자지정 분봉 (inquire-time-dailychartprice, FHKST03010230) + 로컬 15분 리샘플.

당일분봉 TR(``FHKST03010200`` — :mod:`trade.observe.market_data.kis_minute_records`)은 **최근
거래일 세션만** 준다(앵커를 내려도 전일로 넘어가지 않는다 — 2026-08-02 M-1 실측). 과거 날짜의
분봉은 이 TR 이 ``FID_INPUT_DATE_1`` 로 일자를 지정해야 나온다.

실측(2026-08-02 03:2x KST · 005930 · read-only 3콜 · 주문 0):

  * ``FID_INPUT_DATE_1`` = 조회 **시작 거래일**. 앵커 이하 행이 120개를 채우는 동안은 응답 날짜가
    요청일 1개다(15:30 앵커 실측). ⚠️ 다만 **필터가 아니다** — 2026-08-02 실가동에서 요청일의
    남은 행이 120개에 못 미치자 KIS 가 **전 거래일 행으로 뒤를 채웠다**. 그래서 페이저가 응답
    날짜를 직접 확인한다(:func:`_fetch_one_date`).
  * 1콜 = **120행** 고정(당일분봉 TR 의 30행보다 4배). NEWEST-FIRST.
  * ``FID_INPUT_HOUR_1`` 을 페이지의 가장 오래된 라벨로 다시 부르면 그 경계행을 **포함**해 다시 준다
    (중복 1행) → 커서는 가장 오래된-1분으로 내린다(중복 0).
  * output2 필드명이 당일분봉 TR 과 **동일**하다(``stck_bsop_date`` · ``stck_cntg_hour`` ·
    ``stck_oprc/hgpr/lwpr`` · close=``stck_prpr`` · ``cntg_vol``) → 파서를 새로 쓰지 않고
    :func:`trade.observe.market_data.kis_minute_records.parse_minute_bars` 를 그대로 쓴다.
  * ``stck_cntg_hour`` = 봉 **시작** 라벨(2026-07-06 auction probe 결론과 정합). 이번 실측이
    독립 재확인: 15:30 앵커 1페이지 = 13:21~15:30 구간의 120행인데, 시작라벨이면 연속체결
    13:21~15:19 = 119행 + 종가단일가 15:30 = 120행으로 정확히 맞고, 종료라벨(13:21~15:20 =
    120행 + 15:30 = 121행)이면 1행 초과한다.

따라서 정규장 하루 = 09:00~15:19 연속 381행 + 15:30 종가단일가 1행 ≈ 382행 → **4콜/거래일**.

15분봉은 KIS 가 직접 주지 않으므로 1분봉을 로컬에서 합성한다(look-ahead 없음 — 아래
:func:`resample_minute_bars` 는 **완료된 구간만** 방출한다).
"""
from __future__ import annotations

import logging
from collections.abc import Callable, Iterable, Sequence
from datetime import datetime, timedelta

from trade.observe.market_data.kis_minute_records import (
    MinuteBar,
    parse_minute_bars,
)

logger = logging.getLogger(__name__)

# TR_ID 는 env 별 사실이라 브로커 설정이 소유한다(``TrIds.daily_minute_chart`` —
# 당일분봉 파서가 ``TrIds.minute_chart`` 를 다루는 방식과 같다). 여기서 리터럴을 다시
# 선언하면 두 SSOT 가 갈라진다.
DAILY_MINUTE_CHART_PATH = "/uapi/domestic-stock/v1/quotations/inquire-time-dailychartprice"
# 1콜 최대 레코드 — 2026-08-02 실측. 페이징 계획(콜 예산)의 근거 상수이지 응답 검증용이 아니다.
DAILY_MINUTE_PAGE_MAX_ROWS = 120
# KRX 정규장 하루 ≈ 382행 → ceil(382/120)=4콜. 경계 여유 1콜.
_DEFAULT_PAGES_PER_DATE = 5
# 종가단일가(15:30) 라벨부터 뒤로 페이징해 개장(09:00)에서 멈춘다.
_DEFAULT_ANCHOR_HHMMSS = "153000"
_DEFAULT_FLOOR_HHMMSS = "090000"


def build_daily_minute_chart_params(
    symbol: str,
    *,
    date_yyyymmdd: str,
    anchor_hhmmss: str,
    market_div: str = "J",
    include_past: str = "Y",
    include_fake_tick: str = "N",
) -> dict[str, str]:
    """FHKST03010230 요청 파라미터(2026-08-02 실측 키셋).

    ``date_yyyymmdd`` 가 거래일을 고정하고 ``anchor_hhmmss`` 가 그 안의 페이지 앵커다
    (앵커 이하 120행을 NEWEST-FIRST 로 준다). ``market_div='J'`` = KRX 주식.
    """
    if not (isinstance(date_yyyymmdd, str) and len(date_yyyymmdd) == 8 and date_yyyymmdd.isdigit()):
        raise ValueError(f"date_yyyymmdd must be YYYYMMDD, got {date_yyyymmdd!r}")
    return {
        "FID_COND_MRKT_DIV_CODE": market_div,
        "FID_INPUT_ISCD": symbol,
        "FID_INPUT_HOUR_1": anchor_hhmmss,
        "FID_INPUT_DATE_1": date_yyyymmdd,
        "FID_PW_DATA_INCU_YN": include_past,
        "FID_FAKE_TICK_INCU_YN": include_fake_tick,
    }


def _same_day_rows(rows: list, date: str) -> list[dict]:
    return [
        row for row in rows
        if isinstance(row, dict) and str(row.get("stck_bsop_date", "")).strip() == date
    ]


def _oldest_label(rows: list[dict]) -> str | None:
    labels = [
        label for label in (
            str(row.get("stck_cntg_hour", "")).strip() for row in rows
        )
        if len(label) == 6 and label.isdigit()
    ]
    return min(labels) if labels else None


def _fetch_one_date(
    fetch_page: Callable[[str, str], dict],
    date: str,
    *,
    anchor_hhmmss: str,
    stop_at_hhmmss: str,
    max_pages: int,
) -> list[dict]:
    """한 거래일의 raw output2 행들(그 날짜 행만). 페이지 커서 = 그 날짜 가장 오래된 라벨 -1분.

    ⚠️ 이 TR 의 ``FID_INPUT_DATE_1`` 은 **시작점이지 필터가 아니다**(2026-08-02 실가동 발견):
    요청일의 행이 120개를 못 채우면 KIS 가 **전 거래일 행으로 뒤를 채운다**. 그래서
    :func:`trade.observe.market_data.kis_minute_records.fetch_minute_bars` 를 그대로 쓸 수 없다 —
    그 페이저는 날짜를 모르고 시각(HHMMSS)만 보므로 ①전날 행에서 다음 앵커를 뽑아 같은 날의
    중간 구간을 건너뛰고 ②전날 행이 이웃 날짜 요청에서 또 잡혀 **분 단위 거래량이 이중 계상**된다
    (실측: 일봉 대비 +10~26%). 여기서는 요청일 행만 남기고, 페이지에 다른 날짜가 섞이는 순간
    그 날은 소진된 것으로 보고 멈춘다(불필요한 5번째 콜도 함께 사라진다).

    파싱은 하지 않는다 — 호출부가 전 날짜 행을 모아 ``parse_minute_bars`` 로 **한 번에** 파싱해
    정렬·중복제거 규칙의 단일 출처를 유지한다.
    """
    collected: list[dict] = []
    anchor = anchor_hhmmss
    seen_anchors: set[str] = set()
    for _ in range(max_pages):
        if anchor in seen_anchors:
            break  # 커서가 전진하지 않음(방어)
        seen_anchors.add(anchor)
        payload = fetch_page(date, anchor)
        rows = payload.get("output2") if isinstance(payload, dict) else None
        if not isinstance(rows, list) or not rows:
            break
        same_day = _same_day_rows(rows, date)
        if not same_day:
            break  # 요청일 행이 하나도 없다 = 그 날은 끝(뒤는 전 거래일 채움)
        collected.extend(same_day)
        oldest = _oldest_label(same_day)
        if oldest is None:
            logger.warning(
                "kis daily-minute page (%s @ %s) had %d rows but no parseable time; stopping",
                date, anchor, len(same_day),
            )
            break
        if oldest <= stop_at_hhmmss or len(same_day) < len(rows):
            # 개장 시각 도달, 또는 페이지가 이미 날짜 경계를 넘었다(= 더 캘 것이 없다).
            break
        anchor = (
            datetime.strptime(oldest, "%H%M%S") - timedelta(minutes=1)
        ).strftime("%H%M%S")
    return collected


def fetch_daily_minute_history(
    fetch_page: Callable[[str, str], dict],
    *,
    dates: Sequence[str],
    anchor_hhmmss: str = _DEFAULT_ANCHOR_HHMMSS,
    stop_at_hhmmss: str = _DEFAULT_FLOOR_HHMMSS,
    max_pages_per_date: int = _DEFAULT_PAGES_PER_DATE,
    market: str = "KR",
) -> list[MinuteBar]:
    """지정한 거래일들의 1분봉을 시간순으로 모은다. ``fetch_page(date, anchor) -> raw envelope``.

    수집 순서는 **최신 거래일부터**다. 실패 정책은 일봉 페이저와 같은 규율:

      * 가장 최신 거래일에서 실패하면 전파한다(최근 끝이 비면 그 시계열은 쓸모가 없다).
      * 더 과거 날짜에서 실패하면 경고 후 멈추고, 이미 받은 **최신 쪽 연속 구간**을 돌려준다
        (깊이만 줄고 최근 끝에 구멍이 나지 않는다).

    모든 날짜의 raw 행을 모아 **마지막에 한 번** 파싱한다 — 정렬·타임스탬프 중복제거가
    ``parse_minute_bars`` 한 곳에만 있어야 날짜 경계에서 같은 분이 두 번 세어지지 않는다.

    ``dates`` 는 YYYYMMDD 문자열이며 실제 거래일이어야 한다(휴장일을 넣으면 그 날짜는 0행).
    """
    if max_pages_per_date < 1:
        raise ValueError(f"max_pages_per_date must be >= 1, got {max_pages_per_date}")
    ordered = sorted({str(value).strip() for value in dates}, reverse=True)
    for value in ordered:
        if len(value) != 8 or not value.isdigit():
            raise ValueError(f"dates must be YYYYMMDD, got {value!r}")

    all_rows: list[dict] = []
    for index, date in enumerate(ordered):
        try:
            rows = _fetch_one_date(
                fetch_page, date,
                anchor_hhmmss=anchor_hhmmss,
                stop_at_hhmmss=stop_at_hhmmss,
                max_pages=max_pages_per_date,
            )
        except Exception as exc:
            if index == 0:
                raise
            logger.warning(
                "kis daily-minute history for %s failed: %r; keeping %d rows already fetched "
                "(history shortened, recent end intact)", date, exc, len(all_rows),
            )
            break
        if not rows:
            logger.info("kis daily-minute history for %s returned no rows", date)
            continue
        all_rows.extend(rows)

    return parse_minute_bars({"output2": all_rows}, market=market)


def resample_minute_bars(
    bars: Iterable[MinuteBar],
    *,
    minutes: int,
    now: datetime,
) -> list[MinuteBar]:
    """1분봉 → ``minutes`` 분봉(완료 구간만). 라벨 = 구간 **시작** 시각.

    버킷 = 시(hour) 안에서 ``minutes`` 격자로 내림(15분이면 :00/:15/:30/:45). KIS 1분봉 라벨이
    봉 시작이므로(모듈 docstring 실측) 09:00~09:14 라벨이 09:00 버킷에 들어가고, 종가단일가
    15:30 은 자기 버킷(15:30)에 단독으로 남는다.

    **look-ahead 차단**: ``now`` 시점에 아직 끝나지 않은 버킷(``구간시작 + minutes > now``)은
    방출하지 않는다. 과거 거래일에는 영향이 없고, 당일 장중 분석에서만 진행 중인 마지막 구간이
    빠진다(진행봉을 완성봉으로 위장하지 않는다). 종가단일가 버킷도 같은 규칙을 받으므로 당일
    15:30~15:44 사이 조회에서는 아직 나오지 않는다 — 보수적으로 늦을 뿐 앞서지 않는다.

    OHLCV 규칙: open=첫 봉 open · high=max(high) · low=min(low) · close=마지막 봉 close ·
    volume=Σvolume. 결측 분(무거래)은 애초에 행이 없으므로 그 구간은 존재하는 분들로만 만든다.
    """
    if minutes < 1 or 60 % minutes != 0:
        raise ValueError(f"minutes must divide 60, got {minutes}")
    if now.tzinfo is None or now.utcoffset() is None:
        raise ValueError("now must include timezone")

    buckets: dict[datetime, list[MinuteBar]] = {}
    for bar in sorted(bars, key=lambda item: item.timestamp):
        start = bar.timestamp.replace(
            minute=(bar.timestamp.minute // minutes) * minutes, second=0, microsecond=0
        )
        buckets.setdefault(start, []).append(bar)

    span = timedelta(minutes=minutes)
    resampled: list[MinuteBar] = []
    for start in sorted(buckets):
        if start + span > now:
            continue  # 진행 중 구간 — 완료 전에는 방출하지 않는다
        members = buckets[start]
        resampled.append(MinuteBar(
            timestamp=start,
            open=members[0].open,
            high=max(item.high for item in members),
            low=min(item.low for item in members),
            close=members[-1].close,
            volume=sum(item.volume for item in members),
        ))
    return resampled


__all__ = [
    "DAILY_MINUTE_CHART_PATH",
    "DAILY_MINUTE_PAGE_MAX_ROWS",
    "build_daily_minute_chart_params",
    "fetch_daily_minute_history",
    "resample_minute_bars",
]
