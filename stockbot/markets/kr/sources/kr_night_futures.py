"""KRX 야간선물(KIS ``FHMIF10000000``) 도우미 — 근월물 코드 · 야간세션 창 · 응답 파서.

``scripts/probe_kis_night_futures.py`` 가 쓰는 부분만 남겼다. 이 파일이 들어 있던 야간 시장 축 provider
(``night_market.py`` — 토큰화 perp · 삼성 GDR · 야간 공포탐욕 합성)는 2026-10-18 에 지웠다: 데스크 야간 축은
Rust ``stock-surface desk-collect``(``rust/stock-host/src/desk_collect/night.rs``)가 모으고, GDR · VIX · 환율이
쓰던 Yahoo 는 약관(Terms of Service §4 ⑨)이 자동 수집을 금지한다(리드 결정 2026-10-18 ①).
"""
from __future__ import annotations

import math
from collections.abc import Mapping, Sequence
from dataclasses import dataclass
from datetime import date, datetime, timedelta
from typing import Any

from stockbot.markets.kr.calendar.market_session import KST
from stockbot.shared.kis.order_records import _to_float
from stockbot.shared.utils.logging import get_logger
from stockbot.shared.utils.time_utils import utc_now, utc_now_iso

log = get_logger(__name__)

# ── KRX 야간선물 (KIS) ────────────────────────────────────────────────────────────────
# 정규장과 **같은 TR·같은 종목코드**이고 시장구분코드만 바뀐다: F=정규장 · CM=야간선물 · EU=야간옵션.
NIGHT_FUTURES_TR = "FHMIF10000000"
NIGHT_FUTURES_PATH = "/uapi/domestic-futureoption/v1/quotations/inquire-price"
NIGHT_MARKET_DIV = "CM"      # 야간선물 세션
DAY_MARKET_DIV = "F"         # 정규장 세션(대조·probe 용)
# ⚠️ 야간세션 등락률의 기준가는 **전일 종가가 아니라 기준가(``futs_sdpr``)** 다 — 야간세션은
# 다음 거래일(T+1)에 속하므로 그 거래일의 기준가로 잰다. 응답의 등락 필드를 그대로 싣되
# ``base_price`` 를 같이 실어 소비자가 ``현재가 - 기준가 = 등락`` 을 직접 검산할 수 있게 한다.
# 2026-08-02 실측 검산: 978.40 - 1030.65 = -52.25 = ``futs_prdy_vrss`` · -5.07% = ``futs_prdy_ctrt``.
NIGHT_CHANGE_BASIS = "기준가(futs_sdpr) 대비 — 야간세션은 T+1 거래일 소속이라 전일 종가가 아니다"
DAY_CHANGE_BASIS = "기준가(futs_sdpr) 대비"

# 야간세션 창(KST): 평일 18:00 개시 → 익일 05:00 종료. 금요일 밤 세션은 토요일 05:00 에 끝난다.
NIGHT_SESSION_OPEN_HOUR = 18
NIGHT_SESSION_CLOSE_HOUR = 5
SESSION_OPEN = "OPEN"
SESSION_CLOSED = "CLOSED"

# 코스피200 지수선물 종목코드 = ``A01`` + 연도 끝자리 + 결제월 2자리(예 2026-09월물 = ``A01609``).
# KIS 선물 마스터(``fo_idx_code_mts.mst``) 실측 형식이다 — 포털 예시의 ``101W09``/``101W9000`` 은
# 이 TR 에서 전 필드 공백을 돌려준다(저장소 구 probe 가 "코드 체계 미확정"으로 남긴 원인).
FUTURES_CODE_PREFIX = "A01"
QUARTERLY_MONTHS: tuple[int, ...] = (3, 6, 9, 12)
# 만기 = 결제월 **둘째 목요일**. 그날 15:45(KST)에 근월물이 다음 분기물로 넘어간다.
_EXPIRY_WEEKDAY = 3          # Monday=0 … Thursday=3
_EXPIRY_ORDINAL = 2          # 둘째
_ROLLOVER_HHMM_KST = (15, 45)


def _finite(value: Any) -> float | None:
    """유한 float 이면 그 값, 아니면 None(NaN/inf/비수치가 스냅샷·계산에 새지 않게)."""
    f = _to_float(value)
    if f is None or not math.isfinite(f):
        return None
    return f


# ── 근월물 코드 · 세션 창 ─────────────────────────────────────────────────────────────

def _nth_weekday(year: int, month: int, weekday: int, ordinal: int) -> date:
    """``year-month`` 의 ``ordinal`` 번째 ``weekday``(월=0). 달력 규칙만 — 외부 조회 0."""
    first = date(year, month, 1)
    offset = (weekday - first.weekday()) % 7
    return first + timedelta(days=offset + 7 * (ordinal - 1))


def futures_expiry_kst(year: int, month: int) -> datetime:
    """분기물 만기 롤오버 시각(KST) = 결제월 둘째 목요일 15:45.

    ⚠️ 공휴일 이월(만기일이 휴장이면 직전 영업일)은 반영하지 않는다 — 이 프로세스에는 KR 휴장
    캘린더가 없다(``idle_policy`` 도 같은 이유로 요일 폴백). 오차는 만기 당일 몇 시간뿐이고
    그때 잘못된 코드로 조회하면 응답이 **빈다**(값을 지어내지 않는다 = 안전한 방향).
    """
    day = _nth_weekday(year, month, _EXPIRY_WEEKDAY, _EXPIRY_ORDINAL)
    return datetime(
        day.year, day.month, day.day, _ROLLOVER_HHMM_KST[0], _ROLLOVER_HHMM_KST[1], tzinfo=KST
    )


@dataclass(frozen=True)
class FuturesContract:
    """근월물 1건. ``yyyymm`` 은 **응답 신원 검증**에 쓴다(코드만으로는 무엇이 왔는지 모른다)."""

    code: str                 # FID_INPUT_ISCD (예 A01609)
    yyyymm: str               # 결제 연월 (예 202609)
    expiry_kst: datetime      # 롤오버 시각(둘째 목요일 15:45 KST)


def near_month_futures_contract(now: datetime) -> FuturesContract:
    """``now`` 시점의 코스피200 지수선물 **근월물**.

    3·6·9·12월물 중 만기(둘째 목요일 15:45 KST)가 아직 지나지 않은 첫 계약. 12월물 만기 후에는
    다음 해 3월물로 넘어간다(연도 끝자리도 함께 바뀐다).

    2026-08-02 KIS 실응답으로 규칙을 검증했다 — ``A01609`` 의 ``futs_last_tr_date`` 가 ``20260910``
    이고 이 함수의 ``expiry_kst`` 도 2026-09-10 이다(``hts_rmnn_dynu=39`` 잔존일수와도 일치).
    """
    if now.tzinfo is None:
        raise ValueError("near_month_futures_contract requires a timezone-aware datetime")
    moment = now.astimezone(KST)
    for year in (moment.year, moment.year + 1):
        for month in QUARTERLY_MONTHS:
            expiry = futures_expiry_kst(year, month)
            if expiry > moment:
                return FuturesContract(
                    code=f"{FUTURES_CODE_PREFIX}{year % 10}{month:02d}",
                    yyyymm=f"{year}{month:02d}",
                    expiry_kst=expiry,
                )
    raise AssertionError("unreachable: quarterly cycle always yields a future expiry")


def near_month_futures_code(now: datetime) -> str:
    """근월물 종목코드만 필요한 호출자를 위한 얇은 래퍼(예 ``A01609``)."""
    return near_month_futures_contract(now).code


def night_session_state(now: datetime) -> str:
    """``now`` 가 KRX 야간세션 창 안인가 — ``OPEN``/``CLOSED``.

    KIS 야간선물 응답에는 **관측 시각 필드가 없다**(2026-08-02 실측 31필드 전수 확인). 세션 밖에서
    조회하면 마지막 세션 종가가 그대로 오므로, 이 판정 없이 조회 시각을 붙이면 22시간 전 값이
    "방금 값"으로 위장된다. → 값과 함께 세션 상태를 실어 나이를 드러낸다.

    ⚠️ 공휴일은 반영하지 않는다(이 프로세스에 KR 휴장 캘린더가 없다 — ``idle_policy`` 와 같은
    요일 폴백 한계). 휴장일 밤에 ``OPEN`` 으로 보이더라도 값 자체는 마지막 세션 종가라 거짓이
    되지 않고, 상태 라벨만 낙관적이다.
    """
    k = now.astimezone(KST)
    if k.hour >= NIGHT_SESSION_OPEN_HOUR and k.weekday() <= 4:      # 월~금 18:00~24:00
        return SESSION_OPEN
    if k.hour < NIGHT_SESSION_CLOSE_HOUR and 1 <= k.weekday() <= 5:  # 화~토 00:00~05:00
        return SESSION_OPEN
    return SESSION_CLOSED


# ── 응답 파서 ───────────────────────────────────────────────────────────────────────

@dataclass(frozen=True)
class NightFuturesQuote:
    """선물 시세 1건. ``change_basis`` 없이 등락률을 내보내지 않는다(기준가가 특수하다).

    ``observed_at_utc`` 는 **우리가 조회한 시각**이지 체결 시각이 아니다(KIS 응답에 시각 필드가
    없다). 값의 나이는 ``session_state`` 가 말한다 — ``CLOSED`` 면 마지막 세션 종가다.
    """

    contract_code: str
    contract_name: str | None      # hts_kor_isnm (예 "F 202609") — 신원 검증에 쓴 값 그대로
    market_div: str
    price: float
    base_price: float | None       # futs_sdpr — 등락의 분모. 소비자가 직접 검산할 수 있게 싣는다
    change: float | None
    change_pct: float | None
    change_basis: str
    last_trade_date: str | None    # futs_last_tr_date (YYYYMMDD)
    session_state: str
    observed_at_utc: str


# KIS 국내 선물 현재가 응답의 가격/등락 필드(KIS 국내선물 계약).
_FUTURES_PRICE_KEYS = ("futs_prpr", "stck_prpr")
_FUTURES_CHANGE_KEYS = ("futs_prdy_vrss", "prdy_vrss")
_FUTURES_CHANGE_PCT_KEYS = ("futs_prdy_ctrt", "prdy_ctrt")
_SIGN_UP = frozenset({"1", "2"})
_SIGN_FLAT = frozenset({"3"})
_SIGN_DOWN = frozenset({"4", "5"})


def _first_finite(row: Mapping[str, Any], keys: Sequence[str]) -> float | None:
    for key in keys:
        value = _finite(row.get(key))
        if value is not None:
            return value
    return None


def _signed(magnitude: float | None, sign_code: str) -> float | None:
    """``prdy_vrss_sign`` 으로 부호를 확정. 미지 코드 → None(그 값 폐기 · 0 강등 금지).

    ``kis_index_realtime._signed`` 와 같은 규약이다 — 원본이 음수를 담든 절대값을 담든 결과가
    같도록 abs 후 부호를 적용한다(하락일 응답 미관측 구간에서도 안전).
    """
    if magnitude is None:
        return None
    m = abs(magnitude)
    if sign_code in _SIGN_UP:
        return m
    if sign_code in _SIGN_DOWN:
        return -m
    if sign_code in _SIGN_FLAT:
        return 0.0
    return None


def parse_kis_night_futures(
    payload: Any,
    *,
    contract: FuturesContract,
    market_div: str = NIGHT_MARKET_DIV,
    now: datetime | None = None,
) -> NightFuturesQuote | None:
    """``FHMIF10000000`` 응답 → 선물 시세 1건. 값이 없거나 **신원이 안 맞으면** ``None``.

    선물 본체는 ``output1`` 이다. 이 TR 은 종목코드가 틀리면 rt_cd=0 을 주면서 ``output1`` 을
    전부 빈 문자열로 돌려준다(2026-07-22 실측) — 그래서 rt_cd 가 아니라 **값의 유무**로 판정한다
    (``rt_cd=0`` 은 진위 증거가 아니다).

    **신원 2중 guard**: 값이 있어도 그것이 *우리가 요청한 계약*이라는 보장은 없다(이 저장소는
    코스닥을 요청하고 코스피를 받은 실사고가 있다). 그래서 ``hts_kor_isnm``(예 ``F 202609``)
    또는 ``futs_last_tr_date``(``20260910``) 중 **하나라도** 요청 결제연월과 일치해야 채택하고,
    둘 다 확인 불가면 값을 버린다.

    ``output2``/``output3`` 는 코스피·KOSPI200 **지수**다. 선물이 비었다고 그 지수로 폴백하면
    지수를 선물이라 부르게 되므로 **절대 폴백하지 않는다**(이 저장소가 겪은 결함).
    """
    if not isinstance(payload, Mapping):
        return None
    body = payload.get("output1")
    if not isinstance(body, Mapping):
        return None
    price = _first_finite(body, _FUTURES_PRICE_KEYS)
    if price is None or price <= 0.0:
        return None
    name = str(body.get("hts_kor_isnm") or "").strip() or None
    last_trade_date = str(body.get("futs_last_tr_date") or "").strip() or None
    identified = (name is not None and contract.yyyymm in name) or (
        last_trade_date is not None and last_trade_date.startswith(contract.yyyymm)
    )
    if not identified:
        log.warning(
            "kis futures identity mismatch: requested %s (%s) but got name=%r last_trade=%r",
            contract.code, contract.yyyymm, name, last_trade_date,
        )
        return None
    sign_code = str(body.get("prdy_vrss_sign", "")).strip()
    return NightFuturesQuote(
        contract_code=contract.code,
        contract_name=name,
        market_div=market_div,
        price=price,
        base_price=_finite(body.get("futs_sdpr")),
        change=_signed(_first_finite(body, _FUTURES_CHANGE_KEYS), sign_code),
        change_pct=_signed(_first_finite(body, _FUTURES_CHANGE_PCT_KEYS), sign_code),
        change_basis=NIGHT_CHANGE_BASIS if market_div == NIGHT_MARKET_DIV else DAY_CHANGE_BASIS,
        last_trade_date=last_trade_date,
        session_state=night_session_state(now if now is not None else utc_now()),
        observed_at_utc=utc_now_iso(),
    )
