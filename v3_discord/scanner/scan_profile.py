"""ScanProfile 실행 정책 (SCAN-2).

SCAN-1이 `ScanProfile` enum과 시각→profile 분류기(`resolve_scan_profile`)를 깔았으나
**아무도 분기하지 않았다** — `scan_mode`는 라벨일 뿐 스캐너셋은 전 모드 동일했다. 이 모듈이
profile별 실행 정책(어떤 데이터가 필요한가·candidate.v1 스키마 호환 라벨·만료·출력 종류)을
선언하고, **capability 게이팅**으로 "데이터 없는 profile은 fail-loud"를 강제한다(원칙 D:
존재하지 않는 데이터로 가는 dangling 경로 금지).

현재 가용 데이터 = KRX 완료 일봉(KrxBarProvider)뿐. 따라서 PREMARKET_DAILY·CLOSE_REVIEW만
실제 실행되고, INTRADAY_HOT(분봉=SCAN-6)·NXT_PRE/NXT_AFTER(KIS NXT 시세=SCAN-4/5)는
required_capabilities 미충족 → `ScanProfileUnavailable`로 거부된다(빈 스캔 날조 안 함).

candidate.v1 스키마의 `scan_mode`는 frozenset({PREMARKET,INTRADAY,CLOSE}) 고정이라 5개 profile을
3개 legacy 라벨로 매핑한다(`legacy_scan_mode`). ⚠️이 접기는 **스키마 호환 전용**이다 — 운영
식별(파일명·reject cohort·로그)은 profile을 따로 보존해야 한다(GPT structure 지적). 현재는
실행 가능한 두 profile이 PREMARKET≠CLOSE로 구별되어 파일명 충돌이 없다. NXT profile이 배선되면
(SCAN-4/5) NXT_PRE↔PREMARKET_DAILY(둘 다 PREMARKET)·NXT_AFTER↔CLOSE_REVIEW(둘 다 CLOSE)
파일명 충돌이 생기므로, 그때 candidate 스키마에 profile 필드를 추가하거나 파일명에 profile을
넣는다(미배선 profile의 충돌을 미리 해결하지 않음 = 원칙 D 동형).

이 모듈은 순수(외부의존 0)다. 시각→profile 분류는 SCAN-1의 `resolve_scan_profile`에 위임한다.
"""
from __future__ import annotations

from dataclasses import dataclass
from datetime import datetime

from common.market_data.market_session import ScanProfile, resolve_scan_profile

# Capability 어휘 — provider가 advertise하는 데이터 능력. profile.required_capabilities가
# 이 집합의 부분집합일 때만 실행 가능. 새 데이터소스 추가 시 여기에 토큰을 더한다.
CAP_DAILY_BARS = "daily_bars"        # 완료 일봉 universe (KrxBarProvider)
CAP_DAILY_HISTORY = "daily_history"  # 종목별 완료 일봉 시계열 (specialist용)
CAP_MINUTE_BARS = "minute_bars"      # 분봉 (SCAN-6, 미배선)
CAP_NXT_QUOTE = "nxt_quote"          # KIS NXT 실시간 체결/호가 (SCAN-4/5, 미배선)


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
    runnable: OFF(비거래일/세션밖)는 False — 스캔 자체를 돌리지 않음.
    """

    profile: ScanProfile
    legacy_scan_mode: str
    required_capabilities: frozenset[str]
    output_kind: str
    expires_hours_from_open: float
    runnable: bool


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
        required_capabilities=frozenset({CAP_NXT_QUOTE}),    # SCAN-4/5 전 미충족 → 거부
        output_kind="nxt_pre_activity",
        expires_hours_from_open=7.0,
        runnable=True,
    ),
    ScanProfile.NXT_AFTER: ScanProfilePolicy(
        profile=ScanProfile.NXT_AFTER,
        legacy_scan_mode="CLOSE",
        required_capabilities=frozenset({CAP_NXT_QUOTE}),    # SCAN-4/5 전 미충족 → 거부
        output_kind="nxt_after_activity",
        expires_hours_from_open=11.0,
        runnable=True,
    ),
    ScanProfile.OFF: ScanProfilePolicy(
        profile=ScanProfile.OFF,
        legacy_scan_mode="",
        required_capabilities=frozenset(),
        output_kind="off",
        expires_hours_from_open=0.0,
        runnable=False,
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
        raise ScanProfileUnavailable(
            f"profile {policy.profile} is not runnable (no live scan for this phase)"
        )
    missing = policy.required_capabilities - available_capabilities
    if missing:
        raise ScanProfileUnavailable(
            f"profile {policy.profile} requires capabilities {sorted(missing)} not provided "
            f"by the available data source (available: {sorted(available_capabilities)}); "
            f"these are wired in a later slice (minute_bars=SCAN-6, nxt_quote=SCAN-4/5)"
        )
