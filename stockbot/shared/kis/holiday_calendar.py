"""KR 거래일 캘린더 — KIS 국내휴장일조회(CTCA0903R) 기반 (B-1-6① 근본수정).

trader는 그동안 KR 거래일 캘린더가 없어 ①KOSPI regime 피드의 stale 판정이 "11캘린더일" 근사
(연휴 커버용 매직 윈도)였고 ②`is_kr_continuous_session`이 공휴일을 몰랐다(휴장일에 INTRADAY
라벨 → 진입 평가). 이 모듈이 그 근본인 "거래일이 무엇인가"를 KIS 휴장일 API로 공급한다.

probe 실측(scripts/probe_kis_holiday.py, 2026-06-13 — 원칙 A):
  * TR CTCA0903R · GET /uapi/domestic-stock/v1/quotations/chk-holiday
    params: BASS_DT(YYYYMMDD)·CTX_AREA_NK·CTX_AREA_FK → output rows 24개(기준일부터 순방향).
  * 필드: bass_dt·wday_dvsn_cd·bzdy_yn(영업일)·tr_day_yn(거래일)·opnd_yn(개장일)·sttl_day_yn(결제일).
    **개장 여부의 권위 필드 = ``opnd_yn``** — ``tr_day_yn``은 주말에도 "Y"라 부적합(실측 함정).
    검증: 20260613(토) opnd_yn=N · 20260615(월) opnd_yn=Y.
  * ⚠️ 모의(paper) 키는 EGW02006(미지원) — **prod quote 키(P2-6 quote-split)에서만 작동**.
    그래서 모든 답이 honest-None 가능: None = "모름"이며 소비자는 기존 동작으로 fallback 한다
    (KospiRegimeFeed → 11캘린더일 근사, session 라벨 → 요일/시각만). 절대 날조하지 않는다.

설계: 시도는 거래일당 base_date별 1회(실패 포함 메모)로 캡 — paper 키의 영구 EGW02006이 틱마다
재호출되지 않는다. fail-soft: 어떤 실패도 raise 하지 않고 None(이 read는 진입 게이트 경로에 있어
크래시가 보호청산 틱을 죽일 수 있다 — kill_switch/trading_arm과 같은 규율).
"""
from __future__ import annotations

import logging
from collections.abc import Callable
from datetime import datetime, timedelta

from stockbot.shared.utils.time_utils import utc_now

logger = logging.getLogger(__name__)

_HOLIDAY_TR = "CTCA0903R"
_HOLIDAY_PATH = "/uapi/domestic-stock/v1/quotations/chk-holiday"
# probe 실측: 1회 응답 = 기준일부터 24행. 페이지네이션(연속조회)은 우리 용례(스테일 윈도 ≤11일·
# 오늘 개장 여부)에 불필요 — 범위가 윈도를 넘으면 honest-None.
_ROWS_PER_FETCH = 24


def parse_holiday_rows(envelope: dict) -> dict[str, bool]:
    """CTCA0903R 응답 → {YYYYMMDD: 개장일 여부(opnd_yn=="Y")}. tolerant — 비정형 row는 skip.

    순수 파서(IO 없음). rt_cd는 검사하지 않는다 — 페이지 연속(KIOK0500)도 rt_cd=0이고, 비정상
    응답은 output이 리스트가 아니어서 자연히 {}가 된다(빈 결과=모름, 소비자 fallback).
    """
    rows = envelope.get("output")
    if not isinstance(rows, list):
        return {}
    out: dict[str, bool] = {}
    for r in rows:
        if not isinstance(r, dict):
            continue
        d = r.get("bass_dt")
        o = r.get("opnd_yn")
        if isinstance(d, str) and len(d) == 8 and d.isdigit() and isinstance(o, str):
            out[d] = o == "Y"
    return out


class KrTradingCalendar:
    """KIS 휴장일 API 위의 캘린더 조회. 모든 답은 ``bool | None`` — None = 모름(소비자 fallback).

    클라이언트는 read-only KIS client(또는 quote-split client) — ``query(tr_id, path, params)``
    seam만 사용한다. 시도(성공/실패 무관)는 (trading-date, base_date)당 1회로 메모돼 paper 키의
    영구 미지원(EGW02006)이 호출 폭풍이 되지 않는다(거래일이 바뀌면 재시도 — 일시 장애 자가회복).
    """

    def __init__(
        self,
        client,  # KisReadOnlyClient duck-type: .query(tr_id=, path=, params=) -> dict
        *,
        now_fn: Callable[[], datetime] = utc_now,
    ) -> None:
        self._client = client
        self._now_fn = now_fn
        self._open_by_date: dict[str, bool] = {}   # YYYYMMDD -> 개장 여부(성공 fetch 누적)
        self._attempted: set[str] = set()           # f"{trading_date}:{base_date}" 시도 메모(실패 포함)
        self._fail_logged: set[str] = set()         # 거래일당 1회만 실패 로그(스팸 방지)

    # -- public ------------------------------------------------------------------

    def is_open_day(self, yyyymmdd: str) -> bool | None:
        """해당 날짜가 KRX 개장일인가. None = 모름(API 미지원/장애/비정형 입력)."""
        if not _valid_yyyymmdd(yyyymmdd):
            return None
        if yyyymmdd not in self._open_by_date:
            self._fetch_window(yyyymmdd)
        return self._open_by_date.get(yyyymmdd)

    def open_days_between(self, start_yyyymmdd: str, end_yyyymmdd: str) -> int | None:
        """start와 end **사이(둘 다 제외)** 개장일 수. None = 모름(범위 내 미지의 날짜 존재).

        용례(KOSPI regime stale 판정): 마지막 완료봉 날짜와 오늘 사이에 개장일이 있는데 봉이
        없으면 피드가 stale — 주말/연휴만 끼어 있으면 0이라 fresh.
        """
        if not (_valid_yyyymmdd(start_yyyymmdd) and _valid_yyyymmdd(end_yyyymmdd)):
            return None
        try:
            start = datetime.strptime(start_yyyymmdd, "%Y%m%d")
            end = datetime.strptime(end_yyyymmdd, "%Y%m%d")
        except ValueError:
            return None
        if end <= start:
            return 0  # 빈 구간(같은 날/역순) — 사이 날짜가 없다
        # 범위가 1회 fetch 윈도를 넘으면 어차피 미지 날짜가 생겨 None — 정직하게 미리 반환.
        # 커버리지: 응답 = base(start)부터 24행 = start..start+23. 세야 하는 내부 마지막 날짜 =
        # end-1 ≤ start+23 → (end-start).days-1 ≤ 23 (Codex off-by-one 정정: >24는 25일 span에서
        # 헛 fetch 1회 후 None이었음 — fail-safe였지만 낭비).
        if (end - start).days - 1 > _ROWS_PER_FETCH - 1:
            return None
        self._fetch_window(start_yyyymmdd)  # base=start → start부터 24일 = 구간 전체 커버
        count = 0
        d = start + timedelta(days=1)
        while d < end:
            key = d.strftime("%Y%m%d")
            is_open = self._open_by_date.get(key)
            if is_open is None:
                return None  # 미지 날짜 — 부분 정보로 날조하지 않는다
            if is_open:
                count += 1
            d += timedelta(days=1)
        return count

    # -- internals -----------------------------------------------------------------

    def _trading_date(self) -> str:
        return self._now_fn().strftime("%Y%m%d")

    def _fetch_window(self, base_yyyymmdd: str) -> None:
        """base_date부터의 개장일 윈도(24행)를 1회 fetch해 누적. 실패는 None-결과로 남는다."""
        td = self._trading_date()
        attempt_key = f"{td}:{base_yyyymmdd}"
        if attempt_key in self._attempted:
            return  # 이 거래일에 이미 시도(성공/실패) — 재호출 금지(EGW02006 폭풍 방지)
        self._attempted.add(attempt_key)
        try:
            envelope = self._client.query(
                tr_id=_HOLIDAY_TR,
                path=_HOLIDAY_PATH,
                params={"BASS_DT": base_yyyymmdd, "CTX_AREA_NK": "", "CTX_AREA_FK": ""},
            )
        except Exception as exc:
            # fail-soft(절대 raise 금지): 이 read는 진입 게이트/regime 경로에 있다. KisApiError
            # (EGW02006=모의 미지원 포함)·KisAuthError·transport 전부 → "모름". 거래일당 1회만 로그.
            if td not in self._fail_logged:
                self._fail_logged.add(td)
                logger.warning(
                    "kr trading calendar unavailable (%s) — falling back to "
                    "calendar-day approximations for %s",
                    type(exc).__name__, td,
                )
            return
        self._open_by_date.update(parse_holiday_rows(envelope))


def _valid_yyyymmdd(s: str) -> bool:
    return isinstance(s, str) and len(s) == 8 and s.isdigit()


class CompositeTradingDayCalendar:
    """복수 달력 합성 — 앞선 달력의 **확정 verdict(True/False)** 승, 모름(None)·조회 예외는 다음
    달력으로 폴백. 전부 모름이면 None(소비자의 요일-only fallback 유지).

    SH-10 B1(safety 감사): KIS CTCA0903R 는 paper 키에서 영구 None(EGW02006)이라 "모름=요일 폴백"
    구멍이 평일 공휴일에 그대로 남는다 — 관리 게이트가 공휴일 동결가 위에서 도는 사고 클래스의
    잔재. XKRX 로컬 달력(exchange-calendars·런타임 KRX 호출 0)을 2차로 합성해 그 구멍을 좁힌다.
    정본은 여전히 1차(KIS) — XKRX 는 1차가 모를 때만 발화하고, XKRX 조회 예외(범위 밖 날짜 등)는
    모름으로 강등된다(달력 결함이 관리 게이트를 죽이지 않는다).
    """

    def __init__(self, *calendars: object) -> None:
        self._cals = [c for c in calendars if c is not None]

    def is_open_day(self, yyyymmdd: str) -> bool | None:
        for cal in self._cals:
            try:
                verdict = cal.is_open_day(yyyymmdd)  # type: ignore[attr-defined]
            except Exception:  # 개별 달력 실패 = 모름 → 다음 달력(합성 자체는 절대 raise 안 함)
                verdict = None
            if verdict is not None:
                return bool(verdict)
        return None
