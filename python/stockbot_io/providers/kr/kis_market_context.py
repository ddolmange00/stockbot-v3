"""KIS 국내 시장 맥락 provider — 시장 범위 feature(`MKT:KR`)를 모은다(`plan/DAT.md` DAT-22).

세 묶음(`--set`)이고 묶음마다 부르는 TR 과 시각 규칙이 다르다. TR·필드는 2026-09-24 실호출로
확인한 것만 쓴다(시세 키, `scratchpad` 실측 — 경로·파라미터는 KIS 공식 예제 저장소
`koreainvestment/open-trading-api` `examples_llm` 과 같다):

* ``intraday`` — 업종 현재지수 `FHPUP02100000`(KOSPI 0001 · KOSDAQ 1001)의 상승·하락·보합·상한·하한
  종목 수. 장중 실시간이다. ``ts_ns`` = 응답 수신 시각(응답에 시각 필드가 없다).
* ``daily`` — 업종 일별 `FHPUP02120000`(VKOSPI 0503 · KOSPI 0001 · KOSDAQ 1001)의 종가 100거래일.
  **요청일보다 앞선 거래일만** 쓴다 — 장중 호출의 당일 행은 확정 종가가 아니다(같은 키에 값이 바뀌면
  lake 가 거부한다). VKOSPI 는 KIS 에서 장중 갱신되지 않는다(실측: 09-24 09:55 현재값 = 09-23 종가
  42.98) — 그래서 VKOSPI 는 일봉으로만 싣는다. ``ts_ns`` = 그 거래일 정규장 개장(봉 라벨 규칙과 같다),
  값 = 그날 종가.
* ``preopen`` — 예상체결 지수 `FHKUP11750000` 의 KOSPI(0001)·KOSDAQ(1001) 예상 등락률·예상 상승/보합/
  하락 종목 수. 장전 동시호가(08:30~09:00 KST) 안에서만 행을 만든다 — 장이 열린 뒤 응답에는 장전
  마지막 예상값이 그대로 남아 있어, 지금 시각으로 찍으면 지난 값을 새 관측으로 위장하게 된다.
  ``ts_ns`` = 응답 수신 시각.

판단 권한 0: 임계·해석·합성 점수는 여기서 만들지 않는다(공포·탐욕 합성은 별도 산출 job).
"""

from __future__ import annotations

import time
from collections.abc import Callable
from datetime import UTC, datetime, timedelta, timezone
from typing import Any

from ...normalize.bars import NormalizeError, session_open_ns
from ...normalize.features import NormalizedFeatures, count_of, feature_row, finite_of
from ..base import ProviderError, RawBatch, RawPayload, RawRequest, payload_sha256
from ..kis import KisQuoteClient

PROVIDER_ID = "kis_quote"
PROVIDER_VERSION = "1.0.0"
MARKET = "KR"
SETS = ("intraday", "daily", "preopen")

INDEX_PRICE = ("/uapi/domestic-stock/v1/quotations/inquire-index-price", "FHPUP02100000")
INDEX_DAILY = ("/uapi/domestic-stock/v1/quotations/inquire-index-daily-price", "FHPUP02120000")
EXPECTED_INDEX = ("/uapi/domestic-stock/v1/quotations/exp-total-index", "FHKUP11750000")

#: 시장 폭을 모으는 보드(업종코드 → feature id 안의 이름).
BREADTH_BOARDS = {"0001": "kospi", "1001": "kosdaq"}
#: 일봉(종가)을 모으는 지수(업종코드 → feature id). 값 = 그 거래일 종가 수준.
DAILY_INDICES = {
    "0503": "kr_mkt_vkospi",
    "0001": "kr_mkt_kospi",
    "1001": "kr_mkt_kosdaq",
}
#: 폭 필드 → feature id 꼬리.
BREADTH_FIELDS = {
    "ascn_issu_cnt": "adv",
    "down_issu_cnt": "dec",
    "stnr_issu_cnt": "unch",
    "uplm_issu_cnt": "limit_up",
    "lslm_issu_cnt": "limit_down",
}
EXPECTED_FIELDS = {"ascn_issu_cnt": "adv", "stnr_issu_cnt": "unch", "down_issu_cnt": "dec"}

KST = timezone(timedelta(hours=9))
#: 장전 예상체결 창(KST, 시작 포함 · 끝 제외).
PREOPEN_WINDOW = ((8, 30), (9, 0))


class KisMarketContextProvider:
    """`ProviderAdapter` 구현 — 한 묶음(`feature_set`)씩."""

    provider_id = PROVIDER_ID
    version = PROVIDER_VERSION

    def __init__(
        self,
        client: KisQuoteClient,
        *,
        feature_set: str,
        now_ns: Callable[[], int] = time.time_ns,
    ) -> None:
        if feature_set not in SETS:
            raise ProviderError(f"모르는 묶음: {feature_set!r} (가능: {', '.join(SETS)})")
        self._client = client
        self._set = feature_set
        self._now_ns = now_ns

    # ── fetch ──────────────────────────────────────────────────────────────
    def fetch(self, request: RawRequest) -> RawBatch:
        if request.market != MARKET:
            raise ProviderError(
                f"{PROVIDER_ID} 시장 맥락은 {MARKET} 만 다룬다 (요청: {request.market})"
            )
        ymd = request.date_iso.replace("-", "")
        if len(ymd) != 8 or not ymd.isdigit():
            raise ProviderError(f"date 는 YYYY-MM-DD 여야 한다: {request.date_iso}")
        calls: list[tuple[str, str, str, dict[str, str]]] = []
        if self._set == "intraday":
            for code in BREADTH_BOARDS:
                calls.append(
                    (*INDEX_PRICE, code, {"FID_COND_MRKT_DIV_CODE": "U", "FID_INPUT_ISCD": code})
                )
        elif self._set == "daily":
            for code in DAILY_INDICES:
                calls.append(
                    (
                        *INDEX_DAILY,
                        code,
                        {
                            "FID_PERIOD_DIV_CODE": "D",
                            "FID_COND_MRKT_DIV_CODE": "U",
                            "FID_INPUT_ISCD": code,
                            "FID_INPUT_DATE_1": ymd,
                        },
                    )
                )
        else:
            calls.append(
                (
                    *EXPECTED_INDEX,
                    "0000",
                    {
                        "FID_MRKT_CLS_CODE": "0",
                        "FID_COND_MRKT_DIV_CODE": "U",
                        "FID_COND_SCR_DIV_CODE": "11175",
                        "FID_INPUT_ISCD": "0000",
                        "FID_MKOP_CLS_CODE": "1",
                    },
                )
            )
        payloads = []
        for path, tr_id, code, params in calls:
            body = self._client.get(path, tr_id, params)
            payloads.append(
                RawPayload(
                    endpoint=f"{tr_id}:{code}",
                    params=params,
                    body=body,
                    sha256=payload_sha256(body),
                    fetched_at_ns=int(self._now_ns()),
                )
            )
        return RawBatch(self.provider_id, self.version, request, tuple(payloads))

    # ── normalize ──────────────────────────────────────────────────────────
    def normalize(self, raw: RawBatch) -> list[dict[str, Any]]:
        return self.normalize_report(raw).rows

    def normalize_report(self, raw: RawBatch) -> NormalizedFeatures:
        report = NormalizedFeatures()
        for payload in raw.payloads:
            tr_id, _, code = payload.endpoint.partition(":")
            if tr_id == INDEX_PRICE[1]:
                _breadth(payload, BREADTH_BOARDS[code], report)
            elif tr_id == INDEX_DAILY[1]:
                _daily(payload, DAILY_INDICES[code], raw.request.date_iso, report)
            elif tr_id == EXPECTED_INDEX[1]:
                _expected(payload, report)
            else:  # fetch 가 만든 endpoint 만 온다 — 다른 값은 원문 손상이다
                raise NormalizeError(f"모르는 응답: {payload.endpoint}")
        report.rows.sort(key=lambda row: (row["feature_id"], row["ts_ns"]))
        return report


def _output(body: dict[str, Any], key: str, where: str) -> Any:
    if key not in body:
        raise NormalizeError(f"{where}: {key} 없음")
    return body[key]


def _breadth(payload: RawPayload, board: str, report: NormalizedFeatures) -> None:
    where = payload.endpoint
    row = _output(payload.body, "output", where)
    if not isinstance(row, dict):
        raise NormalizeError(f"{where}: output 이 객체가 아니다")
    at = payload.fetched_at_ns
    counts = {
        tail: count_of(row.get(name), f"{where} {name}") for name, tail in BREADTH_FIELDS.items()
    }
    for tail, count in counts.items():
        report.rows.append(
            feature_row(
                MARKET, f"kr_breadth_{board}_{tail}", at, at, kind="QTY", raw=count, scale=0
            )
        )
    moving = counts["adv"] + counts["dec"]
    ratio_id = f"kr_breadth_{board}_adv_ratio"
    if moving:
        report.rows.append(
            feature_row(
                MARKET,
                ratio_id,
                at,
                at,
                kind="RATIO",
                value=counts["adv"] / moving,
                sample_n=moving,
            )
        )
    else:
        report.rows.append(feature_row(MARKET, ratio_id, at, at, kind="RATIO"))
        report.skipped.append(f"{ratio_id}: 상승+하락 종목 0 — 비율 없음(MISSING)")


def _daily(
    payload: RawPayload, feature_id: str, request_date: str, report: NormalizedFeatures
) -> None:
    where = payload.endpoint
    rows = _output(payload.body, "output2", where)
    if not isinstance(rows, list):
        raise NormalizeError(f"{where}: output2 가 목록이 아니다")
    cutoff = request_date.replace("-", "")
    seen: set[str] = set()
    kept = 0
    for index, row in enumerate(rows):
        if not isinstance(row, dict):
            raise NormalizeError(f"{where}[{index}]: 행이 객체가 아니다")
        ymd = str(row.get("stck_bsop_date") or "").strip()
        if len(ymd) != 8 or not ymd.isdigit():
            raise NormalizeError(f"{where}[{index}]: stck_bsop_date={ymd!r}")
        if ymd >= cutoff:
            continue  # 요청일(장중일 수 있음)의 행은 확정 종가가 아니다
        if ymd in seen:
            raise NormalizeError(f"{where}[{index}]: {ymd} 가 두 번 왔다")
        seen.add(ymd)
        close = finite_of(row.get("bstp_nmix_prpr"), f"{where}[{index}] bstp_nmix_prpr")
        date_iso = f"{ymd[:4]}-{ymd[4:6]}-{ymd[6:]}"
        report.rows.append(
            feature_row(
                MARKET,
                feature_id,
                session_open_ns(MARKET, date_iso),
                payload.fetched_at_ns,
                kind="STAT",
                value=float(close),
            )
        )
        kept += 1
    if not kept:
        report.skipped.append(f"{feature_id}: 요청일 {request_date} 이전 거래일 행 0")


def _in_preopen(at_ns: int) -> bool:
    local = datetime.fromtimestamp(at_ns / 1_000_000_000, UTC).astimezone(KST)
    minute = (local.hour, local.minute)
    return PREOPEN_WINDOW[0] <= minute < PREOPEN_WINDOW[1]


def _expected(payload: RawPayload, report: NormalizedFeatures) -> None:
    where = payload.endpoint
    at = payload.fetched_at_ns
    if not _in_preopen(at):
        report.skipped.append(
            f"{where}: 장전 예상 창(08:30~09:00 KST) 밖 수신 — 지난 예상값을 지금 관측으로 찍지 않음"
        )
        return
    rows = _output(payload.body, "output2", where)
    if not isinstance(rows, list):
        raise NormalizeError(f"{where}: output2 가 목록이 아니다")
    boards = {
        str(row.get("bstp_cls_code") or "").strip(): row for row in rows if isinstance(row, dict)
    }
    for code, board in BREADTH_BOARDS.items():
        row = boards.get(code)
        if row is None:
            report.skipped.append(f"{where}: 업종 {code}({board}) 행 없음")
            continue
        change = finite_of(row.get("bstp_nmix_prdy_ctrt"), f"{where} {code} bstp_nmix_prdy_ctrt")
        report.rows.append(
            feature_row(
                MARKET,
                f"kr_preopen_{board}_exp_change_pct",
                at,
                at,
                kind="RATIO",
                value=float(change),
            )
        )
        for name, tail in EXPECTED_FIELDS.items():
            count = count_of(row.get(name), f"{where} {code} {name}")
            report.rows.append(
                feature_row(
                    MARKET, f"kr_preopen_{board}_exp_{tail}", at, at, kind="QTY", raw=count, scale=0
                )
            )


__all__ = [
    "BREADTH_BOARDS",
    "DAILY_INDICES",
    "MARKET",
    "PROVIDER_ID",
    "PROVIDER_VERSION",
    "SETS",
    "KisMarketContextProvider",
]
