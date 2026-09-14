"""스캔 profile 해석 — 시각/legacy 모드 → 실행 가능한 ScanProfile (순수 로직·네트워크/로깅 0).

scan_runner 에서 분리(W5-I2, 2026-07-17·거동보존). 라이브 provider 조립도, 스캔 실행도 하지 않는
순수 매핑 계층: `/scan` refresh(runner)·수동 CLI 가 "지금 무슨 profile 을 돌릴 수 있나"를 이 모듈로
판정한다. 성분 100% trade/*(discord 라이브러리 의존 0 — 코어 귀속).
"""
from __future__ import annotations

from collections.abc import Callable
from datetime import datetime

from stockbot.markets.kr.calendar.market_session import KR_CONTINUOUS_OPEN, ScanProfile
from stockbot.markets.kr.calendar.market_session import KST as _KST  # O-6: 리터럴 재선언 금지(SSOT)
from stockbot.shared.utils.time_utils import is_kr_continuous_session, utc_now


def _holiday_downgraded_profile(
    profile: ScanProfile,
    trading_date: str,
    is_open_day: Callable[[str], bool | None] | None,
) -> ScanProfile:
    """F 등록부 항목 'F13-f': INTRADAY_HOT을 **확정 휴장일**(is_open_day==False)에는 CLOSE_REVIEW로 강등.

    is_open_day is None(캘린더 미가용 — paper 키 EGW02006/API 장애) 또는 True/None 반환(개장/모름)이면
    요청 profile을 그대로 유지(honest fallback, 날조 없음). INTRADAY_HOT 외 profile은 강등하지 않는다
    (일봉 profile은 이미 최신 완료세션에 앵커).
    """
    if profile is not ScanProfile.INTRADAY_HOT or is_open_day is None:
        return profile
    if is_open_day(trading_date.replace("-", "")) is False:
        return ScanProfile.CLOSE_REVIEW
    return profile


def current_scan_mode(now: datetime | None = None) -> str:
    """현재(또는 주어진 tz-aware) 시각 기준 스캔 모드.

    KRX 연속매매(09:00-15:20 KST)=INTRADAY, 개장 전(평일 09:00 이전)=PREMARKET, 그 외
    (장마감 후·주말)=CLOSE. INTRADAY는 INTRADAY_HOT(KRX 일봉 + KIS UN 분봉)으로 라우팅된다
    (SCAN-6 슬라이스4, 분봉 차별화 배선 완료). naive datetime은 is_kr_continuous_session이 raise.

    ⚠️ is_kr_continuous_session은 공휴일 미인식(time_utils 명시). 따라서 공휴일 09:00-15:20에
    mode=None refresh는 INTRADAY로 떨어지고(KIS 분봉 비어 intraday 태그 omit·일봉은 직전
    완료봉) KR_INTRADAY_<holiday>.json이 생산될 수 있다 — 거래일 캘린더 근본수정(PHASES,
    별도 deferred) 전까지 남는 알려진 한계. 실해는 on-demand 수동 refresh로 제한적.
    """
    if is_kr_continuous_session(now):
        return "INTRADAY"
    base = now if now is not None else utc_now()
    kst = base.astimezone(_KST)
    if kst.weekday() >= 5:  # 주말 = 직전 거래일 마감 조사
        return "CLOSE"
    return "PREMARKET" if kst.time() < KR_CONTINUOUS_OPEN else "CLOSE"


# legacy /scan mode(또는 시각) → 현재 실행 가능한 ScanProfile. SCAN-6 슬라이스4가 INTRADAY_HOT을
# runnable로 만든 뒤(KRX 일봉 + KIS UN 분봉) 이 매핑이 갱신됐다 — INTRADAY는 더 이상 CLOSE_REVIEW로
# degrade하지 않고 진짜 장중 hot 스캔(INTRADAY_HOT)을 돌린다(이전 SCAN-2b degrade가 남긴 loose end,
# Codex SCAN-2 NXT slice A 검수서 적발). ⚠️동작 변경 함의: on-demand /scan refresh가 INTRADAY로
# 떨어지면 execute_live_scan이 KIS 분봉 provider(build_live_intraday_provider)를 조립한다 —
# (1) trade.env KIS 앱키 필수(부재 시 build_quote_client가 KisConfigError로 fail-loud, 빈 스캔
# 날조 대신 정직 실패; trade.env엔 KIS 키 주입됨) (2) scout 통과분 분봉 fetch로 일봉
# 전용 경로보다 느림(rate-limit cap intraday_top_n으로 ~분 단위; Discord defer 15분 윈도우 내·
# _refresh_lock 직렬화). PREMARKET/CLOSE는 KRX 일봉만이라 무영향.
_LEGACY_MODE_TO_RUNNABLE_PROFILE: dict[str, ScanProfile] = {
    "PREMARKET": ScanProfile.PREMARKET_DAILY,
    "CLOSE": ScanProfile.CLOSE_REVIEW,
    "INTRADAY": ScanProfile.INTRADAY_HOT,  # SCAN-6 슬라이스4: KRX 일봉 + KIS UN 분봉
}


def resolve_runnable_scan_profile(
    mode: str | None = None, now: datetime | None = None
) -> ScanProfile:
    """/scan 라이브 refresh가 쓸 실행 가능한 ScanProfile.

    explicit mode(legacy 라벨) 우선, 없으면 시각 기준(current_scan_mode). 현재 runnable한
    profile만 반환: PREMARKET→PREMARKET_DAILY, CLOSE→CLOSE_REVIEW(둘 다 KRX 일봉),
    INTRADAY→INTRADAY_HOT(KRX 일봉 + KIS UN 분봉, SCAN-6 슬라이스4). INTRADAY_HOT은 분봉
    provider 조립이 필요하므로 KIS 키 의존·rate-limit이 on-demand 경로에 생긴다(매핑 주석 참조).
    """
    resolved = mode or current_scan_mode(now)
    return _LEGACY_MODE_TO_RUNNABLE_PROFILE.get(resolved, ScanProfile.CLOSE_REVIEW)
