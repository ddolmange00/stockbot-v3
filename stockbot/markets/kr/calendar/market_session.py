"""KRX + NXT market session calendar (SCAN-1).

The scan system needs to know, for any instant, WHICH market phase is live and which scan
profile applies — and which trading session is the latest COMPLETED one (so a post-close scan
can include today's finished bar instead of yesterday's, and a regime feed can tell a real
multi-day holiday from a dead data feed).

Sessions (KST), from the NXT (넥스트레이드, launched 2025-03-04) 12-hour schedule + KRX:
  - NXT pre-market      08:00-08:50
  - KRX call auction     08:30-09:00   (pre-open)
  - continuous matching  KRX 09:00-15:20; NXT main 09:00:30-15:20 (NXT starts 30s later because
                         of KRX's open random-end). The scan phase treats 09:00 as the start of
                         CONTINUOUS — a 30s early INTRADAY label is harmless for a scan (not an order).
  - KRX closing auction  15:20-15:30   (today's KRX daily bar is FINAL only at 15:30)
  - NXT single-price     15:30-15:40   (handoff; folded into CLOSING below)
  - NXT after-market     15:40-20:00
  - KRX after-market     16:00-20:00   (continuous matching, since 2026-09-14 — KRX press release
                         2026-09-09 "주식시장 애프터마켓 개설(9.14)", noti_no 260915744; it replaced the
                         16:00-18:00 single-price after-hours market). Inside NXT_AFTER below: an
                         extended session, never the regular one.

This module is PURE: it classifies a tz-aware instant into a SessionPhase / ScanProfile and
picks the latest completed trading day from a CALLER-SUPPLIED set of trading days. It never
fetches a calendar itself (this base layer has no external deps, no hidden clock) — the scan side
fills trading_days from pykrx index dates, the trader side from KIS index dates. This is the
root fix for is_kr_continuous_session's holiday-blindness: a real trading-day set, injected.
"""
from __future__ import annotations

from collections.abc import Iterable
from datetime import date, datetime
from datetime import time as dtime
from enum import StrEnum
from typing import Protocol
from zoneinfo import ZoneInfo

_KST = ZoneInfo("Asia/Seoul")


class TradingDayCalendar(Protocol):
    """개장일 판정 seam — ``stockbot.shared.kis.holiday_calendar.KrTradingCalendar`` 가 만족한다.

    시각-기반 세션 판정(요일·시각만 보는 함수들)에 휴장일 인식을 옵션으로 주입하기 위한 구조적
    타입. ``is_open_day`` 반환: True=개장 · False=휴장(확정) · None=모름(API 미지원/장애) →
    소비자는 None 을 기존 요일-only 동작으로 fallback 한다(날조 금지, 원칙 A).
    """

    def is_open_day(self, yyyymmdd: str) -> bool | None: ...

# Session boundaries (KST). NXT official + KRX continuous/auction.
_NXT_PRE_OPEN = dtime(8, 0)          # NXT pre-market opens
_PRE_AUCTION = dtime(8, 50)          # NXT pre closes / KRX call-auction tail
_CONTINUOUS_OPEN = dtime(9, 0)       # continuous matching opens
_CONTINUOUS_CLOSE = dtime(15, 20)    # KRX continuous matching ends
_KRX_SESSION_COMPLETE = dtime(15, 30)  # KRX closing auction done -> today's daily bar is final
_NXT_AFTER_OPEN = dtime(15, 40)      # NXT after-market opens
_NXT_AFTER_CLOSE = dtime(20, 0)      # NXT after-market closes

# ── Canonical KR session-time SSOT (audit 2026-06-10 MINOR: 세션시각이 7곳에 리터럴로 분산돼
# 있었다 — 거래시간 규정 변경 시 일부만 고쳐지는 드리프트 경로). 다른 모듈은 이 공개 상수를
# import한다(리터럴 재선언 금지). KST 기준; tz 결합은 각 소비처 책임. ──
KR_CONTINUOUS_OPEN = _CONTINUOUS_OPEN        # 09:00 접속매매 시작(정규장 진입 윈도우 시작)
KR_CONTINUOUS_CLOSE = _CONTINUOUS_CLOSE      # 15:20 접속매매 종료
KR_SESSION_COMPLETE = _KRX_SESSION_COMPLETE  # 15:30 마감 동시호가 완료 = 당일 일봉 확정
# 관리·청산 관측 윈도우 종점(SH-10 자정 오청산 수리 2026-08-03): **이 시스템이 집행 대상으로 삼는**
# 세션(정규장 = 접속매매 + 마감 동시호가)의 끝. 15:30 마감 print + 10분 관측 마진(폴링 지연으로 마감
# print 를 15:30 직후 틱이 소비) = 15:40. ⚠️ 15:40 이후에도 시장 print 자체는 존재한다(NXT 애프터마켓
# 15:40-20:00·KRX 애프터마켓 16:00-20:00 접속매매 — 2026-09-14~, 그 전 KRX 시간외 단일가
# 16:00-18:00) — 게이트의 근거는 "가격 동결"이 아니라 "정규장만 거래한다"는 운용 정책이다: 정규장 밖 print 위에 shadow 체결을 만들면 실계좌 운용이 하지 않을 거래를
# 날조한다. 시간외 거래 도입 시 이 상수 재사용 금지(별도 세션 술어 신설 — _NXT_AFTER_OPEN 과 값
# 일치는 경계 우연이지 의미 결합이 아니다).
KR_MANAGE_SESSION_END = dtime(15, 40)

# S0D X-5 점심 모멘텀 소진 윈도우(research/03 E3 §4-2 강 합의: 11:30-13:00 모멘텀 페이드·저유동).
# 신규 진입 소프트 억제의 시각 경계 SSOT — 소비처(watcher lunch 강등)가 이 상수를 import 한다
# (tz 코드 재선언 금지·위 세션시각 SSOT 동형). prior 11:30/13:00, env 로 조정(LUNCH_SUPPRESS_*).
# D-3 아침 섹터 프라이밍 창(개장 첫 30분 = 갭 소화·최고 변동 구간 — 문헌 prior·shadow-tune 대상).
KR_MORNING_PRIME_START = dtime(9, 0)
KR_MORNING_PRIME_END = dtime(9, 30)
KR_LUNCH_SUPPRESS_START = dtime(11, 30)
KR_LUNCH_SUPPRESS_END = dtime(13, 0)


def is_in_kr_window(now: datetime, start: dtime, end: dtime) -> bool:
    """``now`` 의 KST 시각이 [start, end) 구간(당일 내 반개구간)에 드는가 — 순수·tz-aware 필수.

    S0D X-5 점심 소프트 억제 등 '당일 시각 윈도우' 판정의 단일 SSOT(각 소비처가 KST 변환을
    재구현하지 않게 공개). ``start <= t < end`` (start 포함·end 배제, 세션 경계 규약 동형).
    ``now`` naive → ValueError(_to_kst 규약 상속·시각 날조 금지). start >= end → 빈 구간(False).
    """
    if start >= end:
        return False
    t = _to_kst(now).time()
    return start <= t < end


# KR 거래소 타임존 SSOT — 소비처가 ``ZoneInfo("Asia/Seoul")`` 을 리터럴로 재선언하지 않도록 공개
# (리터럴 재선언 = 표기 드리프트 경로, 위 세션시각 SSOT와 동형). ``MARKET_TIMEZONES["KR"]`` 와
# 동일 값(둘 다 "Asia/Seoul").
KST = _KST


class SessionPhase(StrEnum):
    """Where the market is right now (scan-relevant phases)."""

    NXT_PRE = "nxt_pre"          # 08:00-08:50 NXT pre-market live
    PRE_OPEN = "pre_open"        # 08:50-09:00 KRX call auction, open imminent
    CONTINUOUS = "continuous"    # 09:00-15:20 KRX continuous (NXT main from 09:00:30)
    CLOSING = "closing"          # 15:20-15:40 KRX closing auction (15:20-15:30) + NXT single-price (15:30-15:40); KRX bar final at 15:30
    NXT_AFTER = "nxt_after"      # 15:40-20:00 NXT after-market (+ KRX after-market 16:00-20:00, 2026-09-14~)
    CLOSED = "closed"            # outside any session / non-trading day


class ScanProfile(StrEnum):
    """Which scan to run for a phase (SCAN-2 attaches provider/specialist/output policy)."""

    PREMARKET_DAILY = "premarket_daily"  # prior-day daily funnel -> intraday watchlist seed
    NXT_PRE = "nxt_pre"                  # NXT pre-market live activity
    INTRADAY_HOT = "intraday_hot"        # real-time hot names (minute ORB/VWAP/volume/news)
    CLOSE_REVIEW = "close_review"        # today's strength + next-day attention carryover
    NXT_AFTER = "nxt_after"              # NXT after-market activity + next-day interest
    OFF = "off"                          # no live scan (closed / non-trading day)


def _to_kst(now: datetime) -> datetime:
    if now.tzinfo is None:
        raise ValueError("market_session requires a timezone-aware datetime")
    return now.astimezone(_KST)


def session_phase(now: datetime, *, is_trading_day: bool) -> SessionPhase:
    """Classify a tz-aware instant into a SessionPhase. Non-trading day/weekend -> CLOSED.

    ``is_trading_day`` is the caller's verdict for the KST date of ``now`` (from the injected
    trading-day set) — this module does not know the holiday calendar on its own.
    """
    k = _to_kst(now)
    if not is_trading_day:
        return SessionPhase.CLOSED
    t = k.time()
    if _NXT_PRE_OPEN <= t < _PRE_AUCTION:
        return SessionPhase.NXT_PRE
    if _PRE_AUCTION <= t < _CONTINUOUS_OPEN:
        return SessionPhase.PRE_OPEN
    if _CONTINUOUS_OPEN <= t < _CONTINUOUS_CLOSE:
        return SessionPhase.CONTINUOUS
    if _CONTINUOUS_CLOSE <= t < _NXT_AFTER_OPEN:
        return SessionPhase.CLOSING
    if _NXT_AFTER_OPEN <= t < _NXT_AFTER_CLOSE:
        return SessionPhase.NXT_AFTER
    return SessionPhase.CLOSED


_PHASE_TO_PROFILE: dict[SessionPhase, ScanProfile] = {
    SessionPhase.NXT_PRE: ScanProfile.NXT_PRE,
    SessionPhase.PRE_OPEN: ScanProfile.PREMARKET_DAILY,
    SessionPhase.CONTINUOUS: ScanProfile.INTRADAY_HOT,
    SessionPhase.CLOSING: ScanProfile.CLOSE_REVIEW,
    SessionPhase.NXT_AFTER: ScanProfile.NXT_AFTER,
    SessionPhase.CLOSED: ScanProfile.OFF,
}


def resolve_scan_profile(now: datetime, *, is_trading_day: bool) -> ScanProfile:
    """The default scan profile for ``now`` (the live /scan auto-mode). Scheduled launchd
    runs pass an explicit profile instead; this is the time-of-day default."""
    return _PHASE_TO_PROFILE[session_phase(now, is_trading_day=is_trading_day)]


def latest_completed_session(now: datetime, trading_days: Iterable[date]) -> date | None:
    """The most recent COMPLETED trading day at ``now``, from the injected ``trading_days``.

    Today counts as completed only once the KRX closing auction is done (>= 15:30 KST) AND
    today is in ``trading_days``; otherwise the latest trading day strictly before today.
    None if no eligible day. This is what a post-close scan uses to decide "include today's
    final bar" vs "yesterday" — replacing KrxBarProvider's blanket ``d < today`` exclusion.
    """
    k = _to_kst(now)
    today = k.date()
    today_complete = k.time() >= _KRX_SESSION_COMPLETE
    eligible = [d for d in trading_days if d < today or (d == today and today_complete)]
    return max(eligible) if eligible else None
