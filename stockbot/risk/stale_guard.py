"""STR-15 시세 stale 단계 보호 — `STRATEGY.md` §8 "시세 stale" 행의 단일 판정식.

    stale ≥ 5분 → 경고 · ≥ 15분 → 신규 진입·피라미딩 정지 · ≥ 30분 → 운영자 호출

**왜 단계인가**: 한 임계로 "정지"만 두면 짧은 피드 딸꾹질에 매매가 죽거나(너무 낮음), 30분째
눈을 감고 피라미딩을 하거나(너무 높음) 둘 중 하나가 된다. §8 은 그래서 경고·정지·호출 3단을
규정한다. 이 모듈은 그 임계와 **각 단계가 무엇을 막는가**를 1소스로 못박는다 — 임계가 호출부마다
재선언되면(예전 사고 형상) live/shadow 가 조용히 다른 값으로 갈린다.

**불변식**: 어느 단계도 **청산을 막지 않는다**(:attr:`StaleStage.blocks_exit` 는 항상 False).
보호 스톱은 시세가 늙었다는 이유로 유예되지 않는다 — 데이터 부재는 리스크를 줄이는 방향으로만
쓴다(`.claude/rules/principles.md` D · `_SHARED_DOCTRINE` §6 "EXIT 안전 경로를 ENTRY 게이트로
막지 않는다").

**축 구분**: 이것은 **피드 수준**(마지막으로 어떤 시세든 받은 뒤 흐른 시간)의 거친 축이다.
심볼별 스냅샷 나이로 개별 포지션 관리를 멈추는 촘촘한 축은 별개이며
``app.runtime.order_loop.StaleProtectionParams``(초 단위·합성 스톱 backstop)가 소유한다. 두 축은
겹치지 않는다 — 여기서 막는 것은 **신규 노출**뿐이다.

임계는 env 키를 만들지 않는다(`STRATEGY.md` §8 의 값이 곧 상수). 바꾸려면 전략 개정 절차를 탄다.
"""
from __future__ import annotations

import math
from enum import Enum

#: §8 값. 분 단위 — 벽시계 나이이지 틱 수가 아니다(틱 길이는 16초~수 분으로 출렁인다).
STALE_WARN_MINUTES = 5
STALE_ENTRY_FREEZE_MINUTES = 15
STALE_ALERT_MINUTES = 30


class StaleStage(Enum):
    """시세 피드 나이 단계. 순서는 심각도 오름차순."""

    FRESH = "FRESH"
    WARN = "WARN"
    ENTRY_FROZEN = "ENTRY_FROZEN"
    OPERATOR_ALERT = "OPERATOR_ALERT"

    @property
    def warns(self) -> bool:
        """≥ 5분 — 경고(로그·표면). 차단은 아니다."""
        return self is not StaleStage.FRESH

    @property
    def blocks_entry(self) -> bool:
        """≥ 15분 — 신규 진입 정지."""
        return self in (StaleStage.ENTRY_FROZEN, StaleStage.OPERATOR_ALERT)

    @property
    def blocks_pyramiding(self) -> bool:
        """≥ 15분 — 피라미딩(증량·사다리 leg) 정지. 진입과 같은 임계(둘 다 신규 노출)."""
        return self.blocks_entry

    @property
    def blocks_exit(self) -> bool:
        """**항상 False.** 시세가 늙어도 보호 청산은 막지 않는다(불변식)."""
        return False

    @property
    def needs_operator(self) -> bool:
        """≥ 30분 — 운영자 호출(alert fan-out)."""
        return self is StaleStage.OPERATOR_ALERT


def stale_stage(age_minutes: float | None) -> StaleStage:
    """피드 나이(분) → 단계. **미상(None/비유한/음수) = ENTRY_FROZEN**(fail-safe).

    나이를 모르는 것은 "신선"이 아니다 — 부재를 정상으로 강등하면 죽은 피드 위에서 진입한다.
    호출부는 "폴링 수요 자체가 없었다"(관측할 대상이 없음)와 "관측했는데 나이를 모른다"를 구분해
    전자에는 0.0 을, 후자에는 None 을 넘긴다.
    """
    if age_minutes is None or not math.isfinite(age_minutes) or age_minutes < 0:
        return StaleStage.ENTRY_FROZEN
    if age_minutes >= STALE_ALERT_MINUTES:
        return StaleStage.OPERATOR_ALERT
    if age_minutes >= STALE_ENTRY_FREEZE_MINUTES:
        return StaleStage.ENTRY_FROZEN
    if age_minutes >= STALE_WARN_MINUTES:
        return StaleStage.WARN
    return StaleStage.FRESH


__all__ = [
    "STALE_ALERT_MINUTES",
    "STALE_ENTRY_FREEZE_MINUTES",
    "STALE_WARN_MINUTES",
    "StaleStage",
    "stale_stage",
]
