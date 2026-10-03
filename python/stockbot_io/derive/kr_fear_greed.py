"""KOSPI 공포·탐욕 — lake 의 시장 범위 feature(`MKT:KR`)로 0(공포)~100(탐욕) 점수를 산출한다
(`plan/DAT.md` DAT-22 · 2026-09-24 대표님 "실시간 공탐지수로 해야지 … 낮동안의 실시간으로도 나오게").

kospi-fear-greed-index.co.kr 은 CNN 과 같은 7지표 이름과 20점 구간만 공개하고, 지표별 원자료와 점수화
방식은 공개하지 않는다(2026-09-24 확인). 그래서 지표마다 우리가 가진 원자료로 값을 만들고 점수화 방식을
여기 한 곳에 고정한다:

======================  ===============================================  =========================
지표                     원자료(우리 feature)                               점수(0 공포 · 100 탐욕)
======================  ===============================================  =========================
모멘텀 momentum          KOSPI ÷ 125거래일 평균 - 1                          250거래일 분포 안 백분위
주가 강도 strength       KOSPI (52주 신고가 - 신저가) ÷ (신고가 + 신저가)       50 × (1 + 값)
                         종목 수(KRX 종가 보드 + lake 일봉 52주 이력,
                         `kr_highs_lows`) — 둘 다 0 이면 값 0
시장 폭 breadth          KOSPI (상승 - 하락) ÷ (상승 + 하락) 종목 거래량        50 × (1 + 값)
                         (KRX 종가 기준 — 전일 대비 부호로 가른 그날 거래량)
풋/콜 put_call           KOSPI200 옵션 정규장 풋 ÷ 콜 거래량(KRX 일별)의       100 - 백분위
                         5거래일 평균
변동성 volatility        VKOSPI ÷ 50거래일 평균 - 1                           100 - 백분위
정크본드 수요 junk_bond   회사채 BBB- 3년 - AA- 3년 금리차(한국은행 ECOS 일별)   100 - 백분위
안전자산 수요 safe_haven  KOSPI 20거래일 수익률 - 국고채10년 ETF 20거래일 수익률  백분위
======================  ===============================================  =========================

* 주가 강도·시장 폭은 판본 3.0.0 부터 본뜻이다(2.x = KOSPI 250거래일 범위 안 위치 · 상승·하락 **종목 수**의 대용).
  두 지표의 원자료는 거래일 종가에만 정해진다(장중 원천 없음 — KIS 장중 폭은 종목 수만 준다) — 그래서 풋/콜·정크본드와
  같이 실시간 지수에는 마지막 거래일의 점수가 들어간다.
* 백분위 = 창(그 시점까지 250거래일, 자기 포함) 안의 중간 순위 — (더 작은 값 수 + 같은 값 수 ÷ 2) ÷ 창
  표본 × 100. 같은 값이 이어지는 구간(평탄한 변동성 등)이 0 이나 100 으로 쏠리지 않게 한다. 실시간은 창
  표본 120 이상이면 점수를 낸다. 일별 행은 다시 쓰지 않으므로 원자료 이력이 창(250거래일)보다 짧으면 쓰지
  않고, 창을 덮는 이력이어도 창 안 표본이 225(90%) 이상일 때만 쓴다 — 짧은 이력의 점수를 영구히 남기지 않으면서,
  원천이 끝내 비운 날 하나가 이후 250거래일의 일별 점수를 막지 않게.
* 입력은 lake 와 같은 규칙으로 읽는다 — 같은 순간의 값이 커밋된 것과 이번 실행 것이 다르면 커밋된 첫 수신이
  이긴다(job 병합이 이번 값을 쓰지 않으므로, 점수도 lake 에 남는 값으로만 만든다). 값 없음(MISSING) 첫 수신도
  자리를 잡는다.
* 주가 강도·시장 폭·풋/콜·정크본드는 하루 한 번 정해지는 값(일별 원자료)이라 실시간 지수에는 마지막 거래일의 점수가
  들어간다 — 그날 원자료가 아직 안 왔으면 한 거래일 앞의 점수까지만(더 오래된 점수는 쓰지 않는다, 쓴 날은 job manifest 에).
* 일별 행은 KOSPI 종가와 따로 오는 일별 원자료(KRX 신고가·신저가·폭·풋/콜, ECOS 금리)를 기다린다 — 그 원천이 앞선 거래일부터
  오고 있는데 이 거래일(풋/콜은 그 5거래일 평균에 드는 날들)의 원자료가 비었고, 그 빈 날이 원천을 다시 받는 창 안이면
  이 거래일의 일별 행은 쓰지 않고 다음 실행이 다시 본다. 창 = krx·ecos job 이 매일 다시 받는 최근 ``RECHECK_SESSIONS``
  거래일 + 하루(발행 전에 돈 실행은 받는 창이 하루 앞선다) = ``WAIT_SESSIONS``. 창을 지나면 있는 지표로 쓴다 — 수집
  job 의 순서나 며칠의 실패가 일별 행의 구성을 바꾸지 않게. 판정은 점수가 아니라 원자료로 한다(원자료가 다 와도 창이
  덜 차 점수가 없는 날은 기다리지 않는다).
* KRX 원자료(신고가·신저가 · 상승·하락 거래량 · 풋/콜)가 **모두** 시작되기 전 거래일(첫 채움 전, 하나라도 lake 에 없으면
  전부)은 일별 행을 쓰지 않는다 — 한 번 쓴 날은 다시 쓰지 않으므로, 채움 전에 쓰면 그 날들이 그 지표 없이 굳는다. 신고가·
  신저가는 52주 이력이 lake bars 에 보드 전체로 있어야 시작된다(`scripts/ops/backfill_krx_board.py`).
* 정크본드 금리차 = 한국은행 ECOS 시장금리 일별(과거를 다시 받는다). 금리차는 소수 6자리로 반올림한다 — 같은
  금리차(예: 10.504-4.702 와 10.491-4.689)가 부동소수 오차로 다른 순위가 되지 않게.
* 지수 = 산출된 지표 점수의 산술 평균, ``sample_n`` = 지표 수. 3개 미만이면 값이 없다(MISSING 행).
  5개 이상 = HEALTHY, 3~4개 = DEGRADED.
* 산출 행의 판본 = ``DERIVED_VERSION``(2.0.0 — 풋/콜·정크본드 추가 · 일별 폭 = KRX 종가 기준 · 일별 창 규칙 ·
  일별 원자료 대기 / 2.1.0 — 정크본드 금리 = ECOS 이력 · 원자료 기준 대기 · KRX 시작 전 날 제외 / 3.0.0 — 주가 강도 =
  52주 신고가·신저가 · 시장 폭 = 상승·하락 거래량 · 둘 다 실시간에는 마지막 거래일 점수 · 일별 행도 빠진 지표를 값 없음
  행으로 쓴다). 판본이 lake 키에 들어가므로 옛 판본 행은 남고 같은 날의 새 판본 행이 따로 쌓인다 — 읽는 쪽은 같은
  순간이면 높은 판본을 쓴다.

행 두 갈래:

* **실시간** ``kr_mkt_fear_greed_kospi`` + 지표별 ``kr_mkt_fear_greed_kospi_<지표>`` — 이번 실행이 받은
  장중 현재값(``*_last``·폭)으로 계산한다. 과거 창 = lake 의 일봉(요청일 이전), 현재 점 = 현재값. ``ts_ns`` =
  KOSPI 현재값을 받은 시각.
* **일별** ``kr_mkt_fear_greed_kospi_daily`` + 지표별 ``kr_mkt_fear_greed_kospi_daily_<지표>`` — 각 거래일 종가로
  계산한 같은 지수. ``ts_ns`` = 그 거래일 개장(일봉 라벨 규칙), 이미 있는 날은 다시 쓰지 않는다. 산출되지 않은 지표도
  같은 ``ts_ns`` 의 값 없음(MISSING) 행으로 쓴다(3.0.0 — 읽는 쪽이 "없음"을 다른 날 값이나 0 으로 채우지 않게). 읽는
  쪽은 지수와 같은 ``ts_ns`` 의 지표 행만 그 지수의 구성으로 본다.

계산(입력 읽기 규칙·지표·백분위·지수·일별 대기·사유 문구)은 Rust `stock_data::kr_derive::fear_greed`
(`stockcore.kr_fear_greed*`, STR-25 S6)다. 여기 남는 것은 거래소 달력(일별 행의 `ts_ns`)과 `features` 행
표기다. 파이썬 원본과 점수가 비트 단위로 같다는 것은 `rust/stock-data/tests/golden_kr_derive.rs`가 고정한다.

판단 권한 0: 매매 임계나 해석은 여기서 만들지 않는다. 점수만 만든다.
"""

from __future__ import annotations

from collections.abc import Iterable
from dataclasses import dataclass
from typing import Any

import stockcore

from ..normalize.bars import call_kernel, session_open_ns
from ..normalize.features import NormalizedFeatures, feature_row

#: 이름·판본·재수집 창은 커널(`stock_data::kr_derive::fear_greed`)의 것을 그대로 쓴다 — 두 언어에 따로 적으면
#: 판본 하나만 올라가 "이미 쓴 날" 판정과 쓰는 행의 판본이 갈라질 수 있다.
_KERNEL = stockcore.kr_fear_greed_constants()
MARKET: str = _KERNEL["market"]
INDEX_ID: str = _KERNEL["index_id"]
DAILY_ID: str = _KERNEL["daily_id"]
#: 산출하는 지표(피처 id 꼬리) — 7지표 순서.
COMPONENTS: tuple[str, ...] = tuple(_KERNEL["components"])
#: 하루 한 번 정해지는 지표 — 실시간 지수에는 마지막 거래일의 점수가 들어간다.
DAILY_ONLY: tuple[str, ...] = tuple(_KERNEL["daily_only"])
#: 그중 창 안 백분위로 점수화하는 지표(나머지 둘은 그날 값만으로 점수가 정해진다).
RANKED_DAILY: tuple[str, ...] = tuple(_KERNEL["ranked_daily"])
#: krx·ecos job 이 매일 다시 받는 최근 거래일 수(`ingest_market_context` 의 기본값).
RECHECK_SESSIONS: int = _KERNEL["recheck_sessions"]
#: 일별 행이 늦는 원자료를 기다리는 최근 거래일 — 재수집 창 + 하루(발행 전에 돈 실행은 받는 창이 하루 앞선다).
WAIT_SESSIONS: int = _KERNEL["wait_sessions"]
#: KOSPI 종가와 따로 오는 일별 원자료의 지표 → (Session 필드, 원천).
LATE_DAILY: dict[str, tuple[str, str]] = {name: tuple(entry) for name, entry in _KERNEL["late_daily"].items()}
#: 산출 행의 판본(1.0.0 = 지표 5개 방식 · 2.0.0 · 2.1.0 · 3.0.0 = 모듈 설명).
DERIVED_VERSION: str = _KERNEL["derived_version"]

@dataclass(frozen=True)
class Session:
    """한 거래일(또는 지금 이 순간)의 입력."""

    day: str
    kospi: float | None
    vkospi: float | None
    etf: float | None
    #: (상승 - 하락) ÷ (상승 + 하락) — KOSPI 종목 거래량(그날 종가 기준).
    breadth: float | None
    #: KOSPI200 옵션 풋 ÷ 콜 거래량(그날).
    pcr: float | None = None
    #: 회사채 BBB- 3년 금리 빼기 AA- 3년 금리(%p, 그날).
    credit: float | None = None
    #: (52주 신고가 - 신저가) ÷ (신고가 + 신저가) — KOSPI 종목 수(그날 종가 기준, 둘 다 0 이면 0).
    strength: float | None = None


def component_scores(
    sessions: list[Session], *, daily: bool = False
) -> list[dict[str, float | None]]:
    """세션 순서(오래된 것부터)대로 지표 점수. 각 점의 창은 그 점까지다(미래 값을 쓰지 않는다).
    ``daily`` = 일별 행 규칙(이력이 창을 덮고 창 안 표본 225 이상), 아니면 실시간(창 안 표본 120 이상)."""
    scores = stockcore.kr_fear_greed_scores(
        [(s.day, s.kospi, s.vkospi, s.etf, s.breadth, s.pcr, s.credit, s.strength) for s in sessions],
        daily,
    )
    return [dict(zip(COMPONENTS, row, strict=True)) for row in scores]


def index_of(scores: dict[str, float | None]) -> tuple[float | None, int]:
    """(지수, 지표 수). 지표가 3개 미만이면 지수는 None."""
    return stockcore.kr_fear_greed_index(list(scores.values()))


def derive(
    committed: Iterable[dict[str, Any]],
    incoming: Iterable[dict[str, Any]],
    now_ns: int,
) -> NormalizedFeatures:
    """커밋된 행 + 이번 실행의 행 → 공포·탐욕 행(실시간 · 아직 없는 일별).

    ``committed`` 를 먼저 읽으므로 같은 순간의 값이 둘이면 커밋된 첫 수신이 쓰인다.
    """
    rows, skipped = call_kernel(
        stockcore.kr_fear_greed,
        list(committed),
        list(incoming),
        lambda day: session_open_ns(MARKET, day),
    )
    report = NormalizedFeatures(skipped=list(skipped))
    for feature_id, ts_ns, value, sample_n, quality in rows:
        report.rows.append(
            feature_row(
                MARKET,
                feature_id,
                ts_ns,
                now_ns,
                kind="STAT",
                value=value,
                sample_n=sample_n,
                quality=quality,
                version=DERIVED_VERSION,
            )
        )
    return report


__all__ = [
    "COMPONENTS",
    "DAILY_ID",
    "DAILY_ONLY",
    "DERIVED_VERSION",
    "INDEX_ID",
    "LATE_DAILY",
    "RANKED_DAILY",
    "RECHECK_SESSIONS",
    "WAIT_SESSIONS",
    "Session",
    "component_scores",
    "derive",
    "index_of",
]
