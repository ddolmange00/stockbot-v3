"""보유 종목 악재 공시 즉시청산 판정 — DART 신규 공시 결정론 트리거 (flow/13 S0D M-6, 2026-07-07).

**대표님 명시 요구**: "포지션 관리 중 종목 뉴스를 계속 체크" — 보유 중 악재 공시(유상증자/감자/관리종목/
상폐/횡령·배임/거래정지 등)가 나오면 스톱 도달을 기다리지 않고 **즉시 전량 청산**. research
`03_pro_trader_methods_ext.md` [E4] §3-①(한국시장 특화 "즉시 청산감 공시 유형")의 결정론 구현.

**설계(원칙 A — 실코드 어휘 재사용, 새 분류 발명 금지)**: 악재 판정은 **기존 DART 분류
`trade.strategy.signals.fundamentals.dart_disclosure`(classify_disclosure/DisclosureAssessment)를 그대로 재사용**한다.
새 카테고리 체계를 발명하지 않고, 이미 severity·category 로 분류된 `DisclosureAssessment` 을 입력받아
"즉시청산 자격 카테고리"에 매칭될 때만 발화한다. 매칭 어휘 = `_SEVERITY_CATEGORIES` 에 실재하는 카테고리만.

**결정론 트리거만(오탐 위험 차단)**: 청산은 DART **공시 카테고리** 매칭으로만 결정한다. Naver 뉴스
velocity(관심도 급등)는 v1 에서 **트리거로 쓰지 않는다** — 텍스트 감성분류는 오탐(호재 급등을 악재로
오판)이라 실자본을 향한 shadow 충실도를 해친다. velocity 는 관측 라벨로만(후속 배선).

**tri-state honest(anticipatory_exit 패턴 미러)**: 데이터 없음(assessment None)·악재 미매칭은 절대
발동하지 않는다(SKIP/HOLD). 순수 판정 — 부작용 0. 실 청산 집행은 shadow_lifecycle 이 담당(seam 분리).
`NewsDisclosureMonitor` = 폴 간격 게이트 + fail-soft provider 호출(observe 배선용·유일한 부수효과 지점).
"""
from __future__ import annotations

import math
from collections.abc import Callable
from dataclasses import dataclass, field
from datetime import datetime
from typing import Protocol, runtime_checkable

from trade.shared.utils.logging import get_logger
from trade.strategy.signals.fundamentals.dart_disclosure import DisclosureAssessment

log = get_logger(__name__)

# 보유 중 "즉시 전량 청산" 자격 공시 카테고리(research [E4] §3-① 한국시장 특화 ↔ dart_disclosure
# `_SEVERITY_CATEGORIES` 실재 카테고리 매핑). 새 어휘 발명 금지(원칙 A) — 아래는 전부 그 테이블에 존재:
#   audit_rejection(감사의견거절)·embezzlement(횡령·배임)·delisting(상폐/관리종목)·bankruptcy(부도/회생)
#   ·trading_halt(거래정지)  = block 등급(severity ≤ -70)
#   capital_reduction(감자)·rights_issue(유상증자)·dilutive_bond(CB/BW 발행)·unfaithful_disclosure
#     (불성실공시법인 지정)                                       = warn 등급(-40~-50, 희석·오버행·신뢰성)
# iter6(2026-07-14): dilutive_bond·unfaithful_disclosure 키워드를 `_SEVERITY_CATEGORIES` 에 추가(실 DART
#   report_nm 검증)했으므로, 설계 로드맵(구 주석 "키워드 추가 후 이 목록에 편입")대로 여기 편입 —
#   CB/BW 발행 = rights_issue 동류 희석 자본조달(§3-K 동일 클래스), 불성실공시 = 공시 신뢰성 훼손.
# ⚠️ 아직 키워드 없는 5%룰 대량매도 신고, 그리고 방향불명 참고 카테고리(inquiry 조회공시·litigation 소송)는
#   여기 넣지 않는다 — inquiry/litigation 은 방향/규모 불명이라 즉시청산이 승자컷 위험(참고·표시만·미래
#   graded conviction 축 입력). 원칙 A: 없는 어휘로 트리거 만들지 않음.
_DEFAULT_MALAISE_CATEGORIES: frozenset[str] = frozenset(
    {
        "audit_rejection",
        "embezzlement",
        "delisting",
        "bankruptcy",
        "trading_halt",
        "capital_reduction",
        "rights_issue",
        "dilutive_bond",
        "unfaithful_disclosure",
    }
)

# 폴 간격 prior 300s(env NEWS_CHECK_INTERVAL_SEC) — 근거: DART list.json 은 공시 접수 단위 저빈도
# 갱신이고, API 일 한도를 스캔 경로와 같은 키로 공유 + 보유 심볼당 1콜이라 매 관찰 패스(수 초) 폴은
# 한도 낭비. 5분 = "즉시 청산" 반응성(급락 갭 전 이탈)과 rate-limit 보호의 절충(prior — shadow 조정
# 대상). research [E4] §6 "매 관리 폴" 은 사람 트레이더 기준 표현이라 봇 폴 주기(초)에 직역 금지.
DEFAULT_NEWS_CHECK_INTERVAL_SEC: float = 300.0


@dataclass(frozen=True)
class NewsInvalidationParams:
    """악재 공시 즉시청산 게이트(전부 env·prior — shadow 조정 대상)."""

    enabled: bool = True  # env NEWS_INVALIDATION_ENABLED(기본 true — 격리는 env 로만, 원칙 G)
    # 악재 자격 카테고리(dart_disclosure 실재 어휘만). 기본 = _DEFAULT_MALAISE_CATEGORIES.
    malaise_categories: frozenset[str] = _DEFAULT_MALAISE_CATEGORIES
    # True = block 등급(assessment.block_entry, severity ≤ block_threshold=-70)만 즉시청산 —
    #   warn 등급(감자 -50/유증 -40)은 발화 제외(보수 축소 knob, env NEWS_INVALIDATION_BLOCK_GRADE_ONLY).
    # False(기본) = 화이트리스트 매칭 자체가 트리거 — lead 스펙/[E4]가 유증·감자를 "즉시 청산감"으로
    #   명시하므로 등급 무관 발화가 스펙 충실. 철회/해제 공시는 dart_disclosure 의 polarity 역전이
    #   이미 "reversed" 카테고리로 중화(화이트리스트 비매칭 = 발화 안 함).
    require_block_grade: bool = False


@dataclass(frozen=True)
class NewsInvalidationVerdict:
    """악재 공시 즉시청산 판정. invalidated=True 면 caller(shadow_lifecycle)가 FULL_EXIT 집행.

    reason_token: 발동 시 "news_invalidation:<trigger_category>", 미발동 시 사유 토큰
      (disabled/no_data/clean/no_malaise/not_block_grade).
    categories: 평가된 공시의 카테고리 tuple(trade_events 기록용 — 발동/미발동 무관 관측값).
    """

    invalidated: bool
    reason_token: str | None
    categories: tuple[str, ...]


def positive_catalyst_severity(assessment: DisclosureAssessment | None) -> float | None:
    """A2: assessment 의 호재(best_positive) severity 추출 → exit_forecast catalyst 입력(ADD 촉매).

    이미 폴링된 DisclosureAssessment(news_invalidation 이 소비하는 것과 동일 객체)에서 **양성** 공시
    severity 만 뽑아 ManageContext.positive_catalyst_severity 로 넘긴다. 음성 공시(worst)는 여기서
    무시 — evaluate_news_invalidation 이 별경로로 소비. 데이터 부재/호재 없음 → None(무기여·byte-inert).
    추가 DART 콜 0(caller 가 이미 손에 쥔 assessment 재사용)."""
    if assessment is None or assessment.best_positive is None:
        return None
    return float(assessment.best_positive.severity)


def evaluate_news_invalidation(
    assessment: DisclosureAssessment | None,
    params: NewsInvalidationParams,
) -> NewsInvalidationVerdict:
    """보유 종목 최근 공시 판정 → 즉시청산 여부(순수·tri-state honest).

    입력 = `DisclosureAssessment`(기존 dart_disclosure 산출·재사용). 반환 = NewsInvalidationVerdict.

    분기(원칙 H):
      - enabled False              → HOLD("disabled")
      - assessment None(데이터 없음/미폴/폴실패/미매핑) → SKIP("no_data") — **절대 발동 안 함**
      - 평가 categories 비어 있음(공시 0건 또는 전부 neutral) → HOLD("clean")
      - 악재 카테고리(malaise ∩ 평가 categories) 매칭 없음 → HOLD("no_malaise")
      - require_block_grade True ∧ assessment.block_entry False → HOLD("not_block_grade")
      - 그 외(악재 매칭 ∧ 등급 충족) → INVALIDATE("news_invalidation:<trigger_category>")

    trigger_category = assessment.worst.category(가장 부정 공시)가 악재 매칭이면 그것, 아니면 매칭
    카테고리 중 정렬 최상(결정론)."""
    if not params.enabled:
        return NewsInvalidationVerdict(False, "disabled", ())
    if assessment is None:
        return NewsInvalidationVerdict(False, "no_data", ())  # 데이터 부재 → 절대 발동 안 함(honest)

    evaluated = tuple(assessment.categories)
    matched = tuple(c for c in evaluated if c in params.malaise_categories)
    if not matched:
        # 공시 있으나 악재 카테고리 아님(호재/중립/역전 중화) 또는 공시 0건 — categories 는 그대로 보고.
        return NewsInvalidationVerdict(False, "clean" if not evaluated else "no_malaise", evaluated)
    if params.require_block_grade and not assessment.block_entry:
        # 악재 매칭이나 block 등급 미달(감자/유증 warn) — 보수 knob 켜진 경우만 억제.
        return NewsInvalidationVerdict(False, "not_block_grade", evaluated)

    worst_cat = assessment.worst.category if assessment.worst is not None else None
    trigger_cat = worst_cat if (worst_cat in params.malaise_categories) else sorted(matched)[0]
    return NewsInvalidationVerdict(True, f"news_invalidation:{trigger_cat}", evaluated)


@runtime_checkable
class DatedDisclosureSource(Protocol):
    """DART 공시 조회 seam(날짜 윈도우 주입형) — 라이브 = DartDisclosureProvider.get_assessment 동형.

    (enrich 쪽 DisclosureProvider Protocol 은 윈도우가 baked-in(`get_disclosure_risk(symbol)`)이라
    재사용 불가 — 보유 중 폴은 "당일" 윈도우를 폴 시점마다 계산해야 해서 날짜 주입형 seam 을 별도 계약.)"""

    def get_assessment(
        self, symbol: str, *, bgn_de: str, end_de: str
    ) -> DisclosureAssessment | None:
        ...


@dataclass
class NewsDisclosureMonitor:
    """보유 심볼 공시 폴 게이트: 심볼당 ``interval_sec`` 간격으로만 DART 조회(rate-limit 보호) + fail-soft.

    ``check(symbol, now)``:
      - 간격 미도래 → None(미폴 — 소비자는 no_data 로 취급, 발화 없음)
      - 도래 → provider.get_assessment(symbol, 당일 KST) 1콜. 예외 → None + 경고 로그(관리 루프
        크래시 절대 금지 — per-symbol fail-soft). **시도 시각은 성공/실패 무관 기록**(죽은 provider 를
        매 패스 재타격하지 않음 — 다음 간격에 재시도 = self-heal).

    ``kst_date_fn`` = now → KST 거래일 "YYYYMMDD"(주입 — 결정론 테스트). 당일 윈도우(bgn==end) = lead
    스펙 "신규 공시" 조회(진입 시점까지의 과거 공시는 스캔의 disclosure_block 필터가 이미 소비 — 이중
    아님). 상태 = in-memory(재시작 시 첫 패스 즉시 폴 — 보수 방향: 놓친 공시를 빨리 재확인)."""

    provider: DatedDisclosureSource
    kst_date_fn: Callable[[datetime], str]  # now → "YYYYMMDD"(KST) — observe 배선이 주입
    interval_sec: float = DEFAULT_NEWS_CHECK_INTERVAL_SEC
    _last_attempt: dict[str, datetime] = field(default_factory=dict)

    def __post_init__(self) -> None:
        if not (math.isfinite(self.interval_sec) and self.interval_sec >= 0.0):
            raise ValueError(f"interval_sec must be finite >= 0, got {self.interval_sec!r}")

    def check(self, symbol: str, now: datetime) -> DisclosureAssessment | None:
        prev = self._last_attempt.get(symbol)
        if prev is not None:
            try:
                elapsed = (now - prev).total_seconds()
            except TypeError:  # naive/aware 혼입(주입 계약 위반) — 보수: 간격 게이트만 무력, 폴 진행
                elapsed = self.interval_sec
            if 0.0 <= elapsed < self.interval_sec:
                return None  # 간격 미도래(시계 역행 elapsed<0 은 재폴 — stale 앵커 고착 방지)
        self._last_attempt[symbol] = now
        try:
            today = self.kst_date_fn(now)
            return self.provider.get_assessment(symbol, bgn_de=today, end_de=today)
        except Exception as exc:  # provider 장애가 관리 패스를 죽이지 않게(fail-soft·다음 간격 재시도)
            log.warning(
                "news_disclosure_poll_failed", extra={"symbol": symbol, "error": repr(exc)}
            )
            return None

    def prune(self, held_symbols: set[str]) -> None:
        """보유 이탈 심볼의 폴 앵커 제거(장기 세션 메모리 누수 방지 — 재보유 시 즉시 폴 = 보수 방향)."""
        for sym in list(self._last_attempt):
            if sym not in held_symbols:
                del self._last_attempt[sym]


def load_news_invalidation_params(settings) -> NewsInvalidationParams:
    """NEWS_INVALIDATION_* env → NewsInvalidationParams (O-7 SAME-env 공유 로더)."""
    d = NewsInvalidationParams()
    return NewsInvalidationParams(
        enabled=settings.get_bool("NEWS_INVALIDATION_ENABLED", d.enabled),
        require_block_grade=settings.get_bool("NEWS_INVALIDATION_BLOCK_GRADE_ONLY", d.require_block_grade),
    )
