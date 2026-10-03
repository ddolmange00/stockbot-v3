"""KRX Open API 시장 맥락 provider — 한 거래일의 옵션 일별매매(`drv/opt_bydd_trd`)와 유가증권 일별매매
(`sto/stk_bydd_trd`)로 시장 범위 feature(`MKT:KR`)를 만든다(`plan/DAT.md` DAT-22).

요청 한 번 = 한 거래일(``basDd``), 호출 둘. 호출은 일봉 provider 의 `krx_daily.fetch_block` 을 같이 쓴다(헤더 ``AUTH_KEY``,
응답 = ``{"OutBlock_1": [...]}`` 값은 전부 문자열, 오류 응답에는 ``OutBlock_1`` 이 없고 ``respCode``/``respMsg`` 만 온다).

* 옵션 — 2026-09-24 실호출(2026-09-23 기준 16,724행)로 확인한 행 필드: ``PROD_NM``(상품 — "코스피200 옵션" · "코스피200
  위클리(목) 옵션" · "코스피200 위클리(월) 옵션" · "미니코스피200 옵션" · "코스닥150 …") · ``RGHT_TP_NM``(CALL · PUT) ·
  ``ISU_NM``(KOSPI200 상품은 끝이 "(정규)" · "(야간)" — 야간 거래가 따로 오는 것은 2025-06 부터, "(정규)" 꼬리는
  2023-10-04 까지 실측) · ``ACC_TRDVOL``(거래량, 계약 — 거래 없는 종목은 "0") · ``BAS_DD``. 그 거래일 **정규장** KOSPI200
  옵션(월물 + 위클리 둘 — 미니·코스닥150 제외)의 ``kr_opt_k200_put_volume`` · ``kr_opt_k200_call_volume`` (QTY, 계약)과
  ``kr_opt_k200_put_call`` (RATIO = 풋 ÷ 콜 거래량 — 콜이 0 이면 값 없음). 월물의 정규장 행이 없거나, 목록의 상품이 왔는데
  정규장 행이 하나도 없으면 상품 이름·정규장 표기가 바뀐 것일 수 있으므로 오류다(0 이나 일부 상품만의 비율로 접지
  않는다). 목록 밖의 "코스피200 … 옵션" 상품은 세지 않고 사유만 남긴다. 위클리는 없는 날이 있다(2025-05-02 실측 —
  목요일물 행 없음).
  같은 정규장 행의 미결제약정 ``ACC_OPNINT_QTY``(계약)과 내재변동성 ``IMP_VOLT`` 는 KRX Open API 명세의 필드이고 실호출
  확인 전이다(1.2.0, `plan/DAT.md` DAT-24 · 관측 전용): ``kr_opt_k200_put_oi`` · ``kr_opt_k200_call_oi`` (QTY, 계약 — 정규장 행만
  더한다. 야간 행은 같은 종목의 같은 미결제약정을 한 번 더 싣을 수 있어 넣지 않는다) · ``kr_opt_k200_put_call_oi`` (RATIO) ·
  월물 정규장의 거래량 가중 평균 내재변동성 ``kr_opt_k200m_call_iv_vw`` · ``kr_opt_k200m_put_iv_vw`` (STAT, 원문 단위 그대로 —
  KRX 표기는 % 로 보이나 미확인, ``sample_n`` = 거래가 있고 값이 있는 종목 수). 필드가 한 행에도 없으면 값 없는(MISSING) 행,
  일부 행에만 없으면 있는 행만 더한 DEGRADED 행 + 사유 — 0 으로 메우지 않는다. 거래량 풋/콜의 규칙과 오류 판정은 그대로다.
* 유가증권 — 종목마다 ``MKT_NM``("KOSPI") · ``CMPPREVDD_PRC``(전일 대비, 원). 그 거래일 종가 기준 KOSPI 상승·하락 종목 수
  ``kr_breadth_kospi_adv_close`` · ``kr_breadth_kospi_dec_close`` (QTY — 데스크 시장 폭 표시, 공포·탐욕 산출 2.x 의 폭
  원자료였고 3.0.0 부터는 아래 거래량을 쓴다). 2026-09-23 실측 942행에서 상승 311 · 하락 548 = 같은 날 장 마감 뒤 KIS 업종 현재지수(0001)의
  ``ascn_issu_cnt``·``down_issu_cnt`` 와 같다. 보합은 세는 범위가 KIS 와 달라(KRX 83 · KIS 55) 싣지 않는다. 전일 대비가 비어
  있는 종목("" · "-")은 세지 않고 수를 사유로 남긴다. 같은 종목들의 그날 거래량(``ACC_TRDVOL``, 주)을 상승·하락 쪽으로 더한
  ``kr_breadth_kospi_adv_volume_close`` · ``kr_breadth_kospi_dec_volume_close`` (QTY, 주) — 공포·탐욕 시장 폭의 본뜻(상승·하락
  거래량, 산출 판본 3.0.0). 같은 응답의 종목별 고가·저가·종가·전일 대비는 :func:`board_quotes` 가 52주 신고가·신저가
  산출(`stockbot_io.derive.kr_highs_lows`)에 넘긴다.

``ts_ns`` = 그 거래일 정규장 개장(일봉 라벨 규칙), ``available_at_ns`` = 응답 수신 시각. 빈 응답(휴장·미발행)은 행 없이
사유만 남긴다.

판단 권한 0: 개수·비율만 옮긴다(5거래일 평균·점수화는 `stockbot_io.derive.kr_fear_greed`).
"""

from __future__ import annotations

import time
from collections.abc import Iterator
from dataclasses import dataclass
from decimal import Decimal
from typing import Any

import httpx

from ...normalize.bars import NormalizeError, decimal_of, session_open_ns
from ...normalize.features import NormalizedFeatures, count_of, feature_row, finite_of
from ..base import ProviderError, RawBatch, RawPayload, RawRequest, as_text
from .krx_daily import ROWS_KEY, fetch_block

PROVIDER_ID = "krx_openapi"
#: 1.1.0 = 상승·하락 거래량 feature 추가(2026-09-27, 기존 feature 의 뜻은 그대로).
#: 1.2.0 = KOSPI200 옵션 미결제약정·월물 내재변동성 feature 추가(2026-10-03 DAT-24, 기존 feature 의 뜻은 그대로).
PROVIDER_VERSION = "1.2.0"
MARKET = "KR"
OPTIONS = "drv/opt_bydd_trd"
STOCKS = "sto/stk_bydd_trd"
#: 한 거래일에 부르는 엔드포인트(순서대로).
ENDPOINTS = (OPTIONS, STOCKS)
DEFAULT_TIMEOUT_S = 30.0
#: KOSPI200 옵션 월물 — 거래일마다 있어야 하는 상품.
MONTHLY = "코스피200 옵션"
#: KOSPI200 옵션 상품(월물 + 위클리 둘). 미니·코스닥150 은 다른 기초자산·계약 단위라 넣지 않는다.
PRODUCTS = frozenset({MONTHLY, "코스피200 위클리(목) 옵션", "코스피200 위클리(월) 옵션"})
REGULAR = "(정규)"
PUT_VOLUME = "kr_opt_k200_put_volume"
CALL_VOLUME = "kr_opt_k200_call_volume"
PUT_CALL = "kr_opt_k200_put_call"
PUT_OI = "kr_opt_k200_put_oi"
CALL_OI = "kr_opt_k200_call_oi"
PUT_CALL_OI = "kr_opt_k200_put_call_oi"
#: 월물 정규장 거래량 가중 평균 내재변동성(옆 → feature id).
IV_VW = {"CALL": "kr_opt_k200m_call_iv_vw", "PUT": "kr_opt_k200m_put_iv_vw"}
OI_FIELD = "ACC_OPNINT_QTY"
IV_FIELD = "IMP_VOLT"
#: 값이 아닌 표기(KRX 는 값 없는 칸을 빈 문자열이나 "-" 로 준다).
BLANKS = frozenset({"", "-"})
ADV_CLOSE = "kr_breadth_kospi_adv_close"
DEC_CLOSE = "kr_breadth_kospi_dec_close"
ADV_VOLUME_CLOSE = "kr_breadth_kospi_adv_volume_close"
DEC_VOLUME_CLOSE = "kr_breadth_kospi_dec_volume_close"
#: 유가증권 일별의 가격 칸(시가·고가·저가·종가) — `krx_daily` 와 같은 필드.
PRICE_FIELDS = ("TDD_OPNPRC", "TDD_HGPRC", "TDD_LWPRC", "TDD_CLSPRC")


@dataclass(frozen=True, slots=True)
class BoardQuote:
    """그 거래일 KOSPI 종목 하나 — KRX 유가증권 일별 원문 값(원, 수정 전 가격)."""

    symbol: str
    high: Decimal
    low: Decimal
    close: Decimal
    #: 전일 대비(원, 부호 포함). 그날 기준가 = 종가 - 전일 대비.
    change: Decimal


class KrxMarketContextProvider:
    """`ProviderAdapter` 구현 — 요청 하나 = 한 거래일."""

    provider_id = PROVIDER_ID
    version = PROVIDER_VERSION

    def __init__(
        self,
        api_key: str,
        client: httpx.Client,
        *,
        timeout_s: float = DEFAULT_TIMEOUT_S,
        now_ns: Any = time.time_ns,
    ) -> None:
        if not api_key:
            raise ProviderError("KRX API 키가 비어 있다")
        self._api_key = api_key
        self._client = client
        self._timeout_s = timeout_s
        self._now_ns = now_ns

    def fetch(self, request: RawRequest) -> RawBatch:
        """그 거래일 옵션·유가증권 일별매매. HTTP·형식 실패는 :class:`ProviderError`."""
        if request.market != MARKET:
            raise ProviderError(
                f"{PROVIDER_ID} 시장 맥락은 {MARKET} 만 다룬다 (요청: {request.market})"
            )
        bas_dd = request.date_iso.replace("-", "")
        if len(bas_dd) != 8 or not bas_dd.isdigit():
            raise ProviderError(f"date 는 YYYY-MM-DD 여야 한다: {request.date_iso}")
        payloads = tuple(
            fetch_block(
                self._client,
                self._api_key,
                endpoint,
                {"basDd": bas_dd},
                timeout_s=self._timeout_s,
                now_ns=self._now_ns,
                label=f"{endpoint}:{bas_dd}",
            )
            for endpoint in ENDPOINTS
        )
        return RawBatch(self.provider_id, self.version, request, payloads)

    def normalize(self, raw: RawBatch) -> list[dict[str, Any]]:
        return self.normalize_report(raw).rows

    def normalize_report(self, raw: RawBatch) -> NormalizedFeatures:
        report = NormalizedFeatures()
        date_iso = raw.request.date_iso
        for payload in raw.payloads:
            endpoint = payload.endpoint.partition(":")[0]
            if not payload.body[ROWS_KEY]:
                report.skipped.append(f"{date_iso}: {endpoint} 0행 — 휴장 또는 미발행")
            elif endpoint == OPTIONS:
                _options(payload, date_iso, report)
            elif endpoint == STOCKS:
                _breadth(payload, date_iso, report)
            else:  # fetch 가 만든 endpoint 만 온다 — 다른 값은 원문 손상이다
                raise NormalizeError(f"모르는 응답: {payload.endpoint}")
        return report


def _rows(payload: RawPayload, date_iso: str) -> list[tuple[str, dict[str, Any]]]:
    """(위치, 행) — 모든 행이 요청한 거래일의 것인지 먼저 본다."""
    bas_dd = date_iso.replace("-", "")
    out = []
    for index, row in enumerate(payload.body[ROWS_KEY]):
        where = f"{payload.endpoint}[{index}]"
        if as_text(row.get("BAS_DD")) != bas_dd:
            raise NormalizeError(
                f"{where}: BAS_DD={row.get('BAS_DD')!r} — 요청일 {bas_dd} 이 아니다"
            )
        out.append((where, row))
    return out


@dataclass
class _SideOpenInterest:
    """한 쪽(CALL·PUT)의 정규장 미결제약정 합 — 값이 있는 행 수와 없는 행 수를 같이 센다."""

    total: int = 0
    counted: int = 0
    blank: int = 0


@dataclass
class _SideIv:
    """한 쪽 월물 정규장의 거래량 × 내재변동성 합(가중 평균 재료)."""

    weighted: Decimal = Decimal(0)
    volume: int = 0
    contracts: int = 0
    blank: int = 0


def _options(payload: RawPayload, date_iso: str, report: NormalizedFeatures) -> None:
    volumes = {"PUT": 0, "CALL": 0}
    oi = {"PUT": _SideOpenInterest(), "CALL": _SideOpenInterest()}
    iv = {"PUT": _SideIv(), "CALL": _SideIv()}
    regular: dict[str, int] = {}
    listed: set[str] = set()
    unknown: set[str] = set()
    for where, row in _rows(payload, date_iso):
        product = as_text(row.get("PROD_NM"))
        if product not in PRODUCTS:
            if product.startswith("코스피200") and product.endswith("옵션"):
                unknown.add(product)
            continue
        listed.add(product)
        if not as_text(row.get("ISU_NM")).endswith(REGULAR):
            continue
        side = as_text(row.get("RGHT_TP_NM"))
        if side not in volumes:
            raise NormalizeError(f"{where}: RGHT_TP_NM={side!r} (CALL·PUT 가 아니다)")
        volume = count_of(row.get("ACC_TRDVOL"), f"{where} ACC_TRDVOL")
        volumes[side] += volume
        regular[product] = regular.get(product, 0) + 1
        _open_interest(row, where, oi[side])
        if product == MONTHLY:
            _implied_vol(row, where, volume, iv[side])
    bare = sorted(listed - set(regular))
    if MONTHLY not in regular or bare:
        raise NormalizeError(
            f"{payload.endpoint}: KOSPI200 정규장 옵션 행 없음(월물 {regular.get(MONTHLY, 0)}행"
            f"{f' · 정규장 행 없는 상품 {bare}' if bare else ''}) — 상품 이름·정규장 표기가 바뀌었을 수 있다"
        )
    for product in sorted(unknown):
        report.skipped.append(
            f"{date_iso}: 목록 밖 KOSPI200 옵션 상품 {product!r} — 풋/콜에 넣지 않음"
        )
    at = session_open_ns(MARKET, date_iso)
    received = payload.fetched_at_ns
    put, call = volumes["PUT"], volumes["CALL"]
    report.rows.append(feature_row(MARKET, PUT_VOLUME, at, received, kind="QTY", raw=put, scale=0))
    report.rows.append(
        feature_row(MARKET, CALL_VOLUME, at, received, kind="QTY", raw=call, scale=0)
    )
    if call:
        report.rows.append(
            feature_row(
                MARKET, PUT_CALL, at, received, kind="RATIO", value=put / call, sample_n=put + call
            )
        )
    else:
        report.rows.append(feature_row(MARKET, PUT_CALL, at, received, kind="RATIO"))
        report.skipped.append(f"{date_iso}: 콜 거래량 0 — 풋/콜 값 없음(MISSING 행)")
    _oi_rows(oi, date_iso, at, received, report)
    _iv_rows(iv, date_iso, at, received, report)


def _open_interest(row: dict[str, Any], where: str, side: _SideOpenInterest) -> None:
    text = as_text(row.get(OI_FIELD))
    if text in BLANKS:
        side.blank += 1
        return
    side.total += count_of(text, f"{where} {OI_FIELD}")
    side.counted += 1


def _implied_vol(row: dict[str, Any], where: str, volume: int, side: _SideIv) -> None:
    if volume == 0:
        return  # 거래 없는 종목의 이론값은 가중 평균의 재료가 아니다(가중치 0)
    text = as_text(row.get(IV_FIELD))
    if text in BLANKS:
        side.blank += 1
        return
    value = finite_of(text, f"{where} {IV_FIELD}")
    if value <= 0:
        side.blank += 1  # 0 이하 = 산출되지 않은 칸 — 평균에 0 을 섞지 않는다
        return
    side.weighted += value * volume
    side.volume += volume
    side.contracts += 1


def _oi_rows(
    oi: dict[str, _SideOpenInterest],
    date_iso: str,
    at: int,
    received: int,
    report: NormalizedFeatures,
) -> None:
    present: dict[str, int] = {}
    for side, feature_id in (("PUT", PUT_OI), ("CALL", CALL_OI)):
        state = oi[side]
        if not state.counted:
            report.rows.append(feature_row(MARKET, feature_id, at, received, kind="QTY"))
            report.skipped.append(
                f"{date_iso}: {feature_id} — 정규장 {state.blank}행 모두 {OI_FIELD} 없음(MISSING 행)"
            )
            continue
        quality = "DEGRADED" if state.blank else "HEALTHY"
        if state.blank:
            report.skipped.append(
                f"{date_iso}: {feature_id} — {state.blank}행 {OI_FIELD} 없음, 있는 {state.counted}행만 더함(DEGRADED)"
            )
        report.rows.append(
            feature_row(
                MARKET,
                feature_id,
                at,
                received,
                kind="QTY",
                raw=state.total,
                scale=0,
                sample_n=state.counted,
                quality=quality,
            )
        )
        if not state.blank:
            present[side] = state.total
    if "PUT" in present and present.get("CALL"):
        report.rows.append(
            feature_row(
                MARKET,
                PUT_CALL_OI,
                at,
                received,
                kind="RATIO",
                value=present["PUT"] / present["CALL"],
                sample_n=oi["PUT"].counted + oi["CALL"].counted,
            )
        )
    else:
        report.rows.append(feature_row(MARKET, PUT_CALL_OI, at, received, kind="RATIO"))
        report.skipped.append(
            f"{date_iso}: {PUT_CALL_OI} — 풋·콜 미결제약정이 온전하지 않거나 콜 0(MISSING 행)"
        )


def _iv_rows(
    iv: dict[str, _SideIv], date_iso: str, at: int, received: int, report: NormalizedFeatures
) -> None:
    for side, feature_id in IV_VW.items():
        state = iv[side]
        if not state.volume:
            report.rows.append(feature_row(MARKET, feature_id, at, received, kind="STAT"))
            report.skipped.append(
                f"{date_iso}: {feature_id} — 거래가 있고 {IV_FIELD} 가 있는 월물 정규장 종목 0(MISSING 행)"
            )
            continue
        quality = "DEGRADED" if state.blank else "HEALTHY"
        if state.blank:
            report.skipped.append(
                f"{date_iso}: {feature_id} — 거래 있는 {state.blank}종목 {IV_FIELD} 없음, 나머지로 평균(DEGRADED)"
            )
        report.rows.append(
            feature_row(
                MARKET,
                feature_id,
                at,
                received,
                kind="STAT",
                value=float(state.weighted / state.volume),
                sample_n=state.contracts,
                quality=quality,
            )
        )


def _kospi_rows(
    payload: RawPayload, date_iso: str
) -> Iterator[tuple[str, dict[str, Any], Decimal | None]]:
    """(위치, 행, 전일 대비) — KOSPI 가 아닌 행은 원문 손상, 전일 대비가 빈 행("" · "-")은 None."""
    for where, row in _rows(payload, date_iso):
        if as_text(row.get("MKT_NM")) != "KOSPI":
            raise NormalizeError(
                f"{where}: MKT_NM={row.get('MKT_NM')!r} — 유가증권 일별에 KOSPI 가 아닌 행"
            )
        text = as_text(row.get("CMPPREVDD_PRC")).strip()
        change = None if text in ("", "-") else finite_of(text, f"{where} CMPPREVDD_PRC")
        yield where, row, change


def _breadth(payload: RawPayload, date_iso: str, report: NormalizedFeatures) -> None:
    adv = dec = blank = adv_volume = dec_volume = 0
    for where, row, change in _kospi_rows(payload, date_iso):
        if change is None:
            blank += 1
            continue
        if change > 0:
            adv += 1
            adv_volume += count_of(row.get("ACC_TRDVOL"), f"{where} ACC_TRDVOL")
        elif change < 0:
            dec += 1
            dec_volume += count_of(row.get("ACC_TRDVOL"), f"{where} ACC_TRDVOL")
    if blank:
        report.skipped.append(f"{date_iso}: 전일 대비가 빈 종목 {blank}개 — 상승·하락에 넣지 않음")
    at = session_open_ns(MARKET, date_iso)
    received = payload.fetched_at_ns
    for feature_id, count in (
        (ADV_CLOSE, adv),
        (DEC_CLOSE, dec),
        (ADV_VOLUME_CLOSE, adv_volume),
        (DEC_VOLUME_CLOSE, dec_volume),
    ):
        report.rows.append(
            feature_row(MARKET, feature_id, at, received, kind="QTY", raw=count, scale=0)
        )


def board_quotes(raw: RawBatch) -> list[BoardQuote]:
    """그 거래일 KOSPI 보드의 종목별 고가·저가·종가·전일 대비(`sto/stk_bydd_trd` 응답). 체결이 없는 종목(가격 모두 0 —
    `krx_daily` 와 같은 판정)과 전일 대비가 빈 종목은 빠진다: 그날 52주 비교의 대상이 아니다. 가격 일부만 0 이하이면 원문
    손상이라 오류. 빈 응답(휴장·미발행)이면 빈 목록."""
    date_iso = raw.request.date_iso
    out: list[BoardQuote] = []
    for payload in raw.payloads:
        if payload.endpoint.partition(":")[0] != STOCKS:
            continue
        for where, row, change in _kospi_rows(payload, date_iso):
            symbol = as_text(row.get("ISU_CD"))
            if not symbol:
                raise NormalizeError(f"{where}: ISU_CD 가 비어 있다")
            prices = [
                decimal_of(as_text(row.get(name)), f"{where} ({symbol}) {name}")
                for name in PRICE_FIELDS
            ]
            if all(price == 0 for price in prices):
                continue
            # 정규장 체결이 없는 날(거래정지·시간외만): 시가·고가·저가 0 + 종가 칸에 기준가 — krx_daily 와
            # 같은 판정(2026-09-27 백필 실측)으로 그날 비교 대상이 아니다.
            if all(price == 0 for price in prices[:3]) and prices[3] > 0:
                continue
            if any(price <= 0 for price in prices):
                raise NormalizeError(f"{where} ({symbol}): 가격 일부만 0 이하 — 손상된 원문")
            if change is None:
                continue
            _open, high, low, close = prices
            out.append(BoardQuote(symbol, high, low, close, change))
    return out


__all__ = [
    "ADV_CLOSE",
    "ADV_VOLUME_CLOSE",
    "CALL_OI",
    "CALL_VOLUME",
    "DEC_CLOSE",
    "DEC_VOLUME_CLOSE",
    "ENDPOINTS",
    "IV_VW",
    "MONTHLY",
    "OPTIONS",
    "PRICE_FIELDS",
    "PRODUCTS",
    "PROVIDER_ID",
    "PROVIDER_VERSION",
    "PUT_CALL",
    "PUT_CALL_OI",
    "PUT_OI",
    "PUT_VOLUME",
    "STOCKS",
    "BoardQuote",
    "KrxMarketContextProvider",
    "board_quotes",
]
