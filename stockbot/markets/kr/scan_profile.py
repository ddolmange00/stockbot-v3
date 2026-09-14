"""ScanProfile 실행 정책 (SCAN-2).

SCAN-1이 `ScanProfile` enum과 시각→profile 분류기(`resolve_scan_profile`)를 깔았으나
**아무도 분기하지 않았다** — `scan_mode`는 라벨일 뿐 스캐너셋은 전 모드 동일했다. 이 모듈이
profile별 실행 정책(어떤 데이터가 필요한가·candidate.v1 스키마 호환 라벨·만료·출력 종류)을
선언하고, **capability 게이팅**으로 "데이터 없는 profile은 fail-loud"를 강제한다(원칙 D:
존재하지 않는 데이터로 가는 dangling 경로 금지).

현재 실행 가능(runnable) profile = PREMARKET_DAILY·CLOSE_REVIEW(KRX 완료 일봉) + INTRADAY_HOT
(KRX 일봉 + KIS UN 분봉, SCAN-6 배선 완료). NXT_PRE/NXT_AFTER는 **데이터는 있으나(UN 통합시세=
KRX+NXT, SCAN-5 probe로 quote/minute 실측 확정) NXT 프리/애프터 세션 신호 펀넬이 미배선**이라
실행 차단된다 — intraday_signals는 정규장 [09:00,15:30)봉만 쓰고 NXT 프리/애프터봉을 드롭하므로
(after-hours 신호는 slice B 신규) NXT는 capability 미충족이 아니라 `runnable=False`로 게이트한다
(`not_runnable_reason`에 사유 명시). ⚠️NXT_PRE는 데이터(08:00-08:50 UN 분봉)조차 미probe라
slice B 활성 전 익일 장전 probe가 추가로 필요하다(원칙 A).

candidate.v1 스키마의 `scan_mode`는 frozenset({PREMARKET,INTRADAY,CLOSE}) 고정이라 5개 profile을
3개 legacy 라벨로 매핑한다(`legacy_scan_mode`). ⚠️이 접기는 **스키마 호환 전용**이다 — 운영
식별(파일명·reject cohort·로그)은 profile을 따로 보존해야 한다(GPT structure 지적). 정체성의 근원
해소: candidate.v1에 optional `scan_profile`(SCAN-2 foundation)을 추가해 파일 안에 producing
profile을 각인한다(NXT_AFTER vs CLOSE_REVIEW 구별 = Track2 cohort 정밀). 현재 실행 가능한 세 profile은
scan_mode(PREMARKET/INTRADAY/CLOSE)가 서로 달라 파일명 충돌이 없다. **파일명을 profile-키로 바꾸는 것은
NXT 활성(slice B)의 precondition으로 미룬다** — 충돌은 NXT가 runnable이 되어야 실재하고(현재 휴면),
파일명을 직접 조합하는 소비자가 다수(scan.py·scripts/run_eod_verdict.py)라 미리 바꾸면 표면이 크다
(휴면 충돌을 미리 풀지 않음 = 원칙 D).

이 모듈은 순수(외부의존 0)다. 시각→profile 분류는 SCAN-1의 `resolve_scan_profile`에 위임한다.
"""
from __future__ import annotations

from dataclasses import dataclass
from datetime import datetime

from stockbot.markets.kr.calendar.market_session import ScanProfile, resolve_scan_profile

# Capability 어휘 — provider가 advertise하는 **데이터** 능력만. profile.required_capabilities가
# 이 집합의 부분집합일 때만 실행 가능. 새 데이터소스 추가 시 여기에 토큰을 더한다. 신호 펀넬
# 구현 여부는 capability가 아니라 policy.runnable로 표현한다(어휘 오염 방지). NXT는 별도 capability가
# 없다: UN 통합시세가 KRX+NXT 분봉을 같은 minute_bars로 공급하므로(SCAN-5 probe) NXT의 데이터
# 요구도 minute_bars다. NXT가 못 도는 이유는 데이터 부재가 아니라 신호 펀넬 미배선 → runnable=False.
CAP_DAILY_BARS = "daily_bars"        # 완료 일봉 universe (KrxBarProvider)
CAP_DAILY_HISTORY = "daily_history"  # 종목별 완료 일봉 시계열 (specialist용)
CAP_MINUTE_BARS = "minute_bars"      # 당일 분봉 (KIS UN 통합, SCAN-6) — KRX+NXT 통합 분봉 포함
CAP_ORDER_BOOK = "order_book"        # 당일 호가 잔량 스냅샷 (KIS 'J', OBI 임밸런스 — intraday 전용)


class ScanProfileError(ValueError):
    """ScanProfile 정책/게이팅 위반(미정의 profile, 알 수 없는 능력 등)."""


class ScanProfileUnavailable(ScanProfileError):
    """요구 capability를 provider가 advertise하지 않음 → 실행 거부(fail-loud).

    빈 스캔을 자동 생산하는 대신 명시적으로 실패시켜, 미배선 데이터 경로가 조용히
    "통과 0건" 파일로 둔갑하는 것을 막는다(원칙 D).
    """


@dataclass(frozen=True)
class ScanProfilePolicy:
    """한 ScanProfile의 실행 정책.

    legacy_scan_mode: candidate.v1 `scan_mode`(writer/스키마)로 찍을 값. 스키마 호환 전용.
    required_capabilities: 이 profile이 실행되려면 provider가 advertise해야 하는 능력.
    output_kind: 소비자/리포트 힌트(watchlist_seed/close_review/intraday_hot/...).
    expires_hours_from_open: candidate 만료 시각(UTC 자정+hours). profile별 상이.
        ⚠️진짜 익일 carryover(CLOSE_REVIEW "내일 주목")는 만료 연장만으로 안 되고
        candidate trading_date를 다음 거래일로 찍고 trader loader가 받아야 한다(cross-process
        결정 필요) → 연기. 현재 CLOSE_REVIEW expiry는 당일 애프터마켓 리뷰 윈도우(20:00 KST)만 커버.
    runnable: False면 ensure_runnable이 거부. 두 가지 이유로 False일 수 있다 — (1) OFF=세션밖/
        비거래일이라 애초에 스캔 없음, (2) NXT_*=세션은 살아있으나 신호 펀넬 미배선(slice B). 둘을
        구별하려고 not_runnable_reason에 사유를 담는다(fail-loud 메시지가 정확하도록, 원칙 B).
    not_runnable_reason: runnable=False일 때만 의미. ensure_runnable이 메시지에 노출.
    """

    profile: ScanProfile
    legacy_scan_mode: str
    required_capabilities: frozenset[str]
    output_kind: str
    expires_hours_from_open: float
    runnable: bool
    not_runnable_reason: str | None = None


# 5개 profile + OFF. legacy 접기: PREMARKET_DAILY/NXT_PRE→PREMARKET, INTRADAY_HOT→INTRADAY,
# CLOSE_REVIEW/NXT_AFTER→CLOSE (candidate.v1 SCAN_MODES 호환).
_POLICIES: dict[ScanProfile, ScanProfilePolicy] = {
    ScanProfile.PREMARKET_DAILY: ScanProfilePolicy(
        profile=ScanProfile.PREMARKET_DAILY,
        legacy_scan_mode="PREMARKET",
        required_capabilities=frozenset({CAP_DAILY_BARS}),
        output_kind="watchlist_seed",
        expires_hours_from_open=7.0,   # 08:50 생성 → 16:00 KST, 당일 정규장 커버
        runnable=True,
    ),
    ScanProfile.CLOSE_REVIEW: ScanProfilePolicy(
        profile=ScanProfile.CLOSE_REVIEW,
        legacy_scan_mode="CLOSE",
        required_capabilities=frozenset({CAP_DAILY_BARS}),
        output_kind="close_review",
        expires_hours_from_open=11.0,  # 15:35 생성 → 20:00 KST, 애프터마켓 리뷰 윈도우 커버
        runnable=True,
    ),
    ScanProfile.INTRADAY_HOT: ScanProfilePolicy(
        profile=ScanProfile.INTRADAY_HOT,
        # SCAN-6 슬라이스4 배선: 일봉 universe/scout(KRX) + 당일 분봉 ORB/VWAP 태그(KIS UN).
        # 두 능력 모두 필요 — daily_bars(scout 입력)는 KrxBarProvider, minute_bars(intraday
        # 신호)는 KIS quote feed가 공급. capability 게이트는 두 provider 능력의 합집합으로 평가.
        legacy_scan_mode="INTRADAY",
        required_capabilities=frozenset({CAP_DAILY_BARS, CAP_MINUTE_BARS}),
        output_kind="intraday_hot",
        expires_hours_from_open=7.0,
        runnable=True,
    ),
    ScanProfile.NXT_PRE: ScanProfilePolicy(
        profile=ScanProfile.NXT_PRE,
        legacy_scan_mode="PREMARKET",
        # 데이터 요구는 정직하게 daily(universe)+minute(NXT 프리 세션 활동). 데이터 부재가 아니라
        # 신호 펀넬 미배선이라 runnable=False로 게이트(아래). ⚠️NXT 프리(08:00-08:50) 분봉은
        # 미probe(원칙 A) — slice B 활성 전 익일 장전 probe 추가 필요.
        required_capabilities=frozenset({CAP_DAILY_BARS, CAP_MINUTE_BARS}),
        output_kind="nxt_pre_activity",
        expires_hours_from_open=7.0,
        runnable=False,
        not_runnable_reason=(
            "NXT pre-market signal funnel unwired (slice B): intraday_signals is "
            "regular-session-only; NXT pre-session minute data is also un-probed (원칙 A)"
        ),
    ),
    ScanProfile.NXT_AFTER: ScanProfilePolicy(
        profile=ScanProfile.NXT_AFTER,
        legacy_scan_mode="CLOSE",
        # 데이터는 확정(SCAN-5 probe: NXT 애프터 NX/UN 분봉 라이브). 막는 것은 after-hours 신호
        # 펀넬 미배선(slice B) → runnable=False.
        required_capabilities=frozenset({CAP_DAILY_BARS, CAP_MINUTE_BARS}),
        output_kind="nxt_after_activity",
        expires_hours_from_open=11.0,
        runnable=False,
        not_runnable_reason=(
            "NXT after-hours signal funnel unwired (slice B): UN minute data is live "
            "(SCAN-5 probe) but intraday_signals drops after-hours bars; after-hours "
            "velocity/move signals are new work"
        ),
    ),
    ScanProfile.OFF: ScanProfilePolicy(
        profile=ScanProfile.OFF,
        legacy_scan_mode="",
        required_capabilities=frozenset(),
        output_kind="off",
        expires_hours_from_open=0.0,
        runnable=False,
        not_runnable_reason="market closed / non-trading day — no live scan for this phase",
    ),
}


def policy_for(profile: ScanProfile) -> ScanProfilePolicy:
    """profile의 실행 정책. 미정의 profile은 fail-loud(누락 = 배선 버그)."""
    try:
        return _POLICIES[profile]
    except KeyError as exc:  # pragma: no cover - enum 추가 시 등록 누락 방지
        raise ScanProfileError(f"no policy registered for profile {profile!r}") from exc


def resolve_active_policy(now: datetime, *, is_trading_day: bool) -> ScanProfilePolicy:
    """현재 시각의 active 실행 정책 (라이브 auto-mode).

    SCAN-1 `resolve_scan_profile`(시각→profile)에 위임 → 정책 조회. 비거래일/세션밖은
    OFF(runnable=False). 스케줄(launchd)은 명시 profile을 쓴다(시각 의존 금지 — 08:30
    스케줄이 NXT_PRE로 잘못 떨어지지 않도록).
    """
    return policy_for(resolve_scan_profile(now, is_trading_day=is_trading_day))


def ensure_runnable(policy: ScanProfilePolicy, available_capabilities: frozenset[str]) -> None:
    """profile이 실행 가능한지 게이트. 불가 시 raise(fail-loud).

    runnable=False(OFF) → ScanProfileUnavailable. required_capabilities ⊄ available →
    ScanProfileUnavailable(어떤 능력이 빠졌고 어느 슬라이스에서 배선되는지 메시지에 명시).
    available_capabilities는 호출자가 provider.capabilities에서 추출해 주입(Protocol 결합 회피).
    """
    if not policy.runnable:
        reason = policy.not_runnable_reason or "no live scan for this phase"
        raise ScanProfileUnavailable(
            f"profile {policy.profile} is not runnable: {reason}"
        )
    missing = policy.required_capabilities - available_capabilities
    if missing:
        raise ScanProfileUnavailable(
            f"profile {policy.profile} requires capabilities {sorted(missing)} not provided "
            f"by the available data source (available: {sorted(available_capabilities)}); "
            f"these are wired in a later slice (minute_bars=SCAN-6)"
        )
