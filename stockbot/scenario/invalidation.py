"""무효화(invalidation) 평가 — 진입 대기 후보의 thesis가 깨졌는지 tri-state로 판정.

슬라이스 2(매매 논리 레이어, 2026-06-14 대표님 "후보를 매매 논리로"). 후보 계약의
``invalidation`` 어휘(:data:`INVALIDATION_CONDITIONS`)를 트레이더가 매 틱 평가해 "이
thesis는 무효인가"를 판정한다. **순수·결정론·stateless**(watcher와 동형 계약) — order_loop
틱에서 호출되며(S2-c 배선) snapshot/raw_rvol/regime/now를 받는다. watcher를 stateful로 만들지
않는다(가격기하 책임경계 보존).

설계 결정(2026-06-15, 5-관점 설계 워크플로우 + 대표님 4결정):
- **평가 위치** = order_loop 틱의 별도 순수 함수(watcher 밖). 본 모듈이 그 순수 함수.
- **액션** = 진입 게이트만(S2-d). 보유 포지션 청산 절대 무접촉(PositionManager 단일경로,
  ``EXIT is unconditionally allowed`` 불변식 보존). 본 모듈은 판정만 한다.
- ***_break_close 어휘** = 트레이더에 종가(close)가 없음(PriceSnapshot은 장중가만, 종가
  장중 미확정) → 장중 근사 ``price < level·(1-buffer)``로 평가하고 semantics를
  ``intraday_approx``로 정직 표기(계약이 거짓말 안 하도록). N틱 지속은 stateless 평가기 밖
  (S2-c 배선이 연속 INVALIDATED 카운터로 처리).
- **tri-state honest-skip** = 데이터 부재(트레이더 장중 sector RS feed 없음·rvol 생산자
  없음)는 침묵 false가 아니라 :attr:`InvalidationStatus.SKIPPED`(사유 표면화)로, **절대
  발동하지 않는다**(fail-open per token). 라이브로 평가돼 INVALIDATED인 토큰만 무효를 구동.
- **regime_flip_bearish** = 대표님 "어휘 제외"(소프트게이트 정책 보존, 2026-06-13 커밋
  b1bbb73 kospi_trend_ok 전역 hard 게이트 제거와 정합) → 항상 SKIPPED(excluded_policy).

prior-first: 버퍼/threshold는 이론 prior 보수 기본값으로 두고 shadow 성과로
조정한다(:class:`InvalidationParams`). 본 모듈은 **trade-inert**(랭킹/사이징/주문 무영향)
— S2-c가 OBSERVE_ONLY로 켜서 섀도우 측정하고 S2-d가 진입 veto로 배선한다.
"""
from __future__ import annotations

import logging
import math
from dataclasses import dataclass
from enum import StrEnum
from typing import TYPE_CHECKING

from stockbot.shared.contracts.candidate_schema import KeyLevels

if TYPE_CHECKING:
    from stockbot.shared.contracts.candidate_schema import CandidateItem
    from stockbot.shared.contracts.feed_models import PriceSnapshot

_log = logging.getLogger(__name__)


class InvalidationStatus(StrEnum):
    """한 무효화 토큰의 평가 결과(tri-state)."""

    INVALIDATED = "invalidated"          # 라이브 데이터가 조건 충족 → thesis 무효
    NOT_INVALIDATED = "not_invalidated"  # 라이브 데이터가 조건 미충족
    SKIPPED = "skipped"                  # 평가 불가(데이터 부재/정책 제외) → 절대 발동 안 함


# SKIPPED 사유(reason). 침묵 false 금지(원칙 D) — 운영자가 '평가 못함'과 '무효 아님'을
# 구분하도록 표면화한다. INVALIDATED는 reason에 근거 문자열을 담는다.
REASON_NO_LEVEL = "no_level"                          # support 레벨이 후보 계약에 없음
REASON_NO_TRIGGER_REF = "no_trigger_ref"             # watcher가 해소한 trigger 레벨 미전달
REASON_NO_STRUCTURE_REF = "no_structure_ref"         # 셋업 구조 레벨 미해소(spec/레벨/앵커 부재)
REASON_NO_VWAP = "no_vwap"                            # snapshot.vwap None(라이브 미수신)
REASON_NO_PRICE = "no_price"                          # snapshot.price 비유한(평가 불가)
REASON_RVOL_NO_PRODUCER = "rvol_no_producer"          # raw get_rvol None — footgun 차단(아래 참조)
REASON_SECTOR_UNSUPPORTED = "sector_rs_unsupported"   # 트레이더 장중 sector RS feed 구조적 부재
REASON_EXCLUDED_POLICY = "excluded_by_owner_policy"   # regime_flip_bearish — 대표님 어휘 제외
REASON_HANDLED_UPSTREAM = "handled_upstream_c1"       # time_stop_expired — C1 expires_at가 이미 집행
REASON_UNKNOWN = "unknown_condition"                  # 어휘 밖 토큰(방어, 침묵 무시 금지)
REASON_SETUP_PHASE = "setup_phase_not_applicable"     # DK-18 S3 — 이 셋업 국면에서 정의되지 않는 토큰

# semantics 라벨(verdict.semantics) — 평가가 '진짜 그것'인지 근사인지 정직 표기.
SEM_INTRADAY_APPROX = "intraday_approx"  # *_break_close를 장중 price로 근사(종가 아님)
SEM_LIVE = "live"                        # 라이브 값 그대로(rvol)
SEM_UNSUPPORTED = "unsupported"          # 데이터 생산자 자체 부재
SEM_EXCLUDED = "excluded_policy"         # 정책상 평가 제외
SEM_UPSTREAM = "handled_upstream"        # 상위 게이트가 이미 집행
SEM_SETUP_PHASE = "setup_phase_scoped"   # 셋업 국면 밖(pre-touch 의 트리거 이탈 등) — 평가 불가

# 평가 어휘 = 계약 SSOT(INVALIDATION_CONDITIONS). *_intraday(정본, S2-a classifier가 스탬프)와
# *_break_close(deprecated 하위호환) 둘 다 동일한 장중 근사 로직으로 평가한다 — 트레이더에 종가가
# 없으므로 어느 스펠링이든 장중 price 기반이고 semantics='intraday_approx'로 정직 표기한다.
# zone_break은 _intraday 변형을 스탬프하지 않으므로(dangling 회피) close만 인정한다.
_SUPPORT_BREAK = frozenset({"support_break_intraday", "support_break_close", "zone_break_close"})
_ZONE_BREAK = frozenset({"zone_break_close"})
_TRIGGER_BREAK = frozenset({"trigger_level_break_intraday", "trigger_level_break_close"})
_VWAP_LOSS = frozenset({"vwap_loss_intraday", "vwap_loss_close"})
# W2-4(2026-09-05): 셋업 자신의 구조 레벨 이탈. 기준선은 flat key_levels 가 아니라 그 셋업이 선언한
# 구조 스톱 레벨(``trade_plan.resolve_structure_stop_floor``)이다 — trigger_ref 가 playbook 별 트리거를
# 요구하는 것과 **같은 이유**(Codex F3: flat merge 레벨로 잘못 무효화하면 셋업 논지를 어긴다).
_STRUCTURE_BREAK = frozenset({"structure_break_intraday"})


@dataclass(frozen=True)
class InvalidationParams:
    """무효화 임계값. 이론 prior 보수 기본값(shadow 성과로 조정, prior-first).

    퍼센트는 'level 아래 이 %를 벗어나야 발동'(whipsaw 가드). ratio는 rvol 배수.
    """

    support_break_buffer_pct: float = 0.5   # 지지 아래 이 %까지는 노이즈
    # W2-4: 셋업 구조 레벨 아래 이 %까지는 노이즈. support 버퍼와 **같은 값에서 출발**한다 —
    # UNMEASURED_PRIOR(구 support_break 와 값이 다르면 그 차이가 곧 미측정 변경이므로 0.5 로 고정).
    # env ``INVALIDATION_STRUCTURE_BREAK_BUFFER_PCT``(load_invalidation_params) · 측정 계약 = 셋업당
    # 청산 20건 이상 축적 후 mae p10 대비 재고(2-arm policy_version 코호트).
    structure_break_buffer_pct: float = 0.5
    trigger_break_buffer_pct: float = 0.5   # 돌파레벨 아래 이 % 복귀 = failed breakout
    vwap_loss_buffer_pct: float = 0.3       # vwap 아래 이 % = 이탈
    rvol_collapse_ratio: float = 0.5        # rvol이 이 배수 미만 = 거래량 붕괴

    def __post_init__(self) -> None:
        # 버퍼는 [0, 100) % — 100% 이상이면 threshold<=0이 되어 양수 가격에선 절대 발동 안 함
        # (무효화를 조용히 비활성화 = 원칙 D 위반, Codex F5).
        for name in (
            "support_break_buffer_pct",
            "structure_break_buffer_pct",
            "trigger_break_buffer_pct",
            "vwap_loss_buffer_pct",
        ):
            v = getattr(self, name)
            if isinstance(v, bool) or not isinstance(v, (int, float)):
                raise ValueError(f"InvalidationParams.{name} must be a number, got {v!r}")
            vf = float(v)
            if not math.isfinite(vf) or not (0.0 <= vf < 100.0):
                raise ValueError(f"InvalidationParams.{name} must be in [0, 100), got {v!r}")
        # rvol 배수는 > 0 — 0이면 genuine collapse(rvol<0 불가)를 절대 못 잡음(조용한 비활성화).
        ratio = self.rvol_collapse_ratio
        if isinstance(ratio, bool) or not isinstance(ratio, (int, float)):
            raise ValueError(f"InvalidationParams.rvol_collapse_ratio must be a number, got {ratio!r}")
        rf = float(ratio)
        if not math.isfinite(rf) or rf <= 0.0:
            raise ValueError(f"InvalidationParams.rvol_collapse_ratio must be finite > 0, got {ratio!r}")


_DEFAULT_PARAMS = InvalidationParams()


@dataclass(frozen=True)
class ConditionVerdict:
    """한 무효화 토큰의 판정."""

    condition: str                    # 계약 토큰(예: support_break_close)
    status: InvalidationStatus
    reason: str | None = None         # SKIPPED 사유 또는 INVALIDATED 근거
    semantics: str | None = None      # SEM_* — 평가 정확도 표기

    @property
    def fired(self) -> bool:
        return self.status is InvalidationStatus.INVALIDATED


@dataclass(frozen=True)
class InvalidationReport:
    """후보 전체 무효화 판정(평가가능 토큰의 OR)."""

    verdicts: tuple[ConditionVerdict, ...]

    @property
    def invalidated(self) -> bool:
        """평가가능 토큰 중 하나라도 INVALIDATED면 thesis 무효(OR). SKIPPED는 발동 안 함."""
        return any(v.fired for v in self.verdicts)

    @property
    def fired(self) -> tuple[str, ...]:
        return tuple(v.condition for v in self.verdicts if v.fired)

    @property
    def skipped(self) -> tuple[str, ...]:
        return tuple(
            v.condition for v in self.verdicts if v.status is InvalidationStatus.SKIPPED
        )

    @property
    def evaluated(self) -> tuple[str, ...]:
        """실제 라이브 평가된 토큰(SKIPPED 아님) — '평가 못함 ≠ 무효 아님' 구분용."""
        return tuple(
            v.condition for v in self.verdicts if v.status is not InvalidationStatus.SKIPPED
        )


# ── STR-6(2026-09-15) 사건 기반 시나리오 판정 ────────────────────────────────────────────────────
# 대표님 어휘: 시나리오는 매일 재평가돼 **YES(간다) / WATCH(자리 기다린다) / DISCARD(치운다)** 중
# 하나다. 세 값의 근거는 전부 이미 있는 사실이고 여기서 새 임계를 만들지 않는다:
#   DISCARD = ①논지 무효화 발화(구조 이탈·rvol 붕괴·악재 공시 → :data:`INVALIDATION_CONDITIONS`)
#             ②TTL 만료(거래일 5일·STR-16) ③등급 C 강등  — ``STRATEGY.md`` §4 워치리스트 만료 3사유
#   YES     = 논지 유효 ∧ 자리 도달(큐 상태가 TRIGGERED 이상 = 발주 후보/진입 진행)
#   WATCH   = 논지 유효 ∧ 자리 미도달 → 워치리스트 잔존
# **SKIPPED(평가 불가)는 DISCARD 가 아니다** — 데이터 부재로 시나리오를 지우면 그 종목은 생산자
# 장애가 나는 날마다 조용히 사라진다(원칙 D).
class ScenarioVerdict(StrEnum):
    """시나리오 1건의 일일 재평가 판정(3값)."""

    YES = "YES"          # 자리 도달 — 진입 후보(발주 권위는 risk·decider 소관)
    WATCH = "WATCH"      # 논지 유효·자리 미도달 — 워치리스트 잔존
    DISCARD = "DISCARD"  # 논지 무효 또는 TTL 또는 등급 C 강등 — 목록에서 치움


#: DISCARD 사유 어휘(영속·집계용). 무효화 발화는 **발화 토큰 이름 그대로**를 사유로 쓴다.
VERDICT_REASON_TTL = "ttl_expired"
VERDICT_REASON_GRADE_C = "grade_demoted_c"
VERDICT_REASON_ZONE_REACHED = "zone_reached"
VERDICT_REASON_AWAITING_ZONE = "awaiting_zone"


def decide_scenario_verdict(
    report: InvalidationReport | None,
    *,
    reached_zone: bool,
    expired: bool,
    grade: str | None = None,
) -> tuple[ScenarioVerdict, str]:
    """(무효화 리포트 + 도달 여부 + TTL + 등급) → ``(verdict, reason)`` (순수·결정론).

    우선순위(원칙 H — 계산 전 열거): 무효화 > TTL > 등급 C > 도달 > 대기. 무효화가 TTL 보다 앞인
    이유 = 사후 집계에서 "왜 사라졌나"를 물을 때 **논지가 깨진 것**과 **시간이 다 된 것**은 전혀
    다른 사건이고, 둘이 겹칠 때 더 많은 정보를 담은 쪽이 사유로 남아야 한다.

    ``report=None``(평가 미수행)은 "무효 아님"이 아니라 **무효화 축 미판정**이다 — 그 경우 이 함수는
    TTL·등급·도달만 본다(평가 안 한 것을 통과로 바꾸지 않는다; 호출부가 그 사실을 안다).
    ``grade`` None = 등급 미상 → 등급 사유 미적용(C 로 날조하지 않는다).
    """
    if report is not None and report.invalidated:
        return ScenarioVerdict.DISCARD, report.fired[0]
    if expired:
        return ScenarioVerdict.DISCARD, VERDICT_REASON_TTL
    if grade is not None and grade.strip().upper() == "C":
        return ScenarioVerdict.DISCARD, VERDICT_REASON_GRADE_C
    if reached_zone:
        return ScenarioVerdict.YES, VERDICT_REASON_ZONE_REACHED
    return ScenarioVerdict.WATCH, VERDICT_REASON_AWAITING_ZONE


def _finite_pos(x: float | None) -> float | None:
    """유한 양수면 그 값, 아니면 None(레벨/가격은 양수만 의미 있음)."""
    if x is None or isinstance(x, bool):
        return None
    try:
        xf = float(x)
    except (TypeError, ValueError):
        return None
    if not math.isfinite(xf) or xf <= 0.0:
        return None
    return xf


def evaluate_invalidation(
    invalidation: tuple[str, ...],
    *,
    price: float | None,
    key_levels: KeyLevels,
    vwap: float | None = None,
    raw_rvol: float | None = None,
    trigger_ref: float | None = None,
    structure_ref: float | None = None,
    params: InvalidationParams = _DEFAULT_PARAMS,
    suppressed_conditions: frozenset[str] | None = None,
) -> InvalidationReport:
    """후보 invalidation 어휘를 매 틱 tri-state 평가한다.

    Args:
        invalidation: 후보 계약의 ``invalidation`` 토큰들(INVALIDATION_CONDITIONS 부분집합).
        price: snapshot.price(장중가). 비유한이면 price-기반 토큰은 SKIPPED(no_price).
        key_levels: 후보 계약 key_levels(support·support_zone_lo·resistance·orb_high·prior_high).
        vwap: snapshot.vwap(라이브, None 가능).
        raw_rvol: ⚠️ ``get_rvol``의 **RAW Optional**(생산자 없으면 None). order_loop의
            ``_finite_or_zero(...)``로 0.0 변환된 값을 넘기지 **말 것** — '생산자 없음'을
            '거래량 붕괴'로 오판하는 footgun(NullIndicatorFeed.get_rvol→None→0.0).
        trigger_ref: watcher가 해소한 돌파/트리거 레벨. trigger_level_break는 **이 값만** 쓴다
            (없으면 SKIPPED — flat key_levels 폴백은 playbook별 트리거 기준을 어겨 제거됨, Codex F3).
        params: 임계값(이론 prior 보수 기본).
        suppressed_conditions: DK-18 S3 셋업 국면 가드(:func:`~trade.entry.band_advance.
            evaluate_setup_phase_guard`)가 "이 국면에서 정의되지 않는다"고 판정한 토큰들. 침묵 드롭이
            아니라 :attr:`InvalidationStatus.SKIPPED`(``setup_phase_not_applicable``)로 사유를
            표면화한다 — 어떤 토큰이 왜 미평가였는지 원장·리포트에서 그대로 읽힌다.

    Returns:
        :class:`InvalidationReport` — 토큰별 verdict + OR 판정. trade-inert(소비는 배선 슬라이스).
    """
    p = _finite_pos(price)
    suppressed = suppressed_conditions or frozenset()
    verdicts = tuple(
        ConditionVerdict(cond, InvalidationStatus.SKIPPED, REASON_SETUP_PHASE, SEM_SETUP_PHASE)
        if cond in suppressed
        else _evaluate_one(
            cond, p, key_levels, vwap, raw_rvol, trigger_ref, structure_ref, params,
        )
        for cond in invalidation
    )
    return InvalidationReport(verdicts=verdicts)


def evaluate_candidate_invalidation(
    candidate: CandidateItem,
    snapshot: PriceSnapshot,
    *,
    raw_rvol: float | None,
    setup_playbook: str | None,
    trigger_ref: float | None = None,
    params: InvalidationParams = _DEFAULT_PARAMS,
) -> InvalidationReport:
    """CandidateItem+PriceSnapshot에서 무효화 평가 — fail-soft 래퍼(order_loop·observe 공통 소스).

    order_loop 틱과 observe dry-run이 **동일 코드**로 무효화를 계산하도록 하는 단일 진입점
    (shadow==live 정직성). 예외 시 빈 report(무효화 0)로 fail-soft — 무효화는 관찰/기록 레이어라
    어떤 결함도 order_tick을 죽이면 안 된다(W3 _update_thesis·thesis 전달과 동형, 침묵 아님·로그).

    ``setup_playbook`` (W2-8·**키워드 필수**) = 이 판정을 소유한 셋업. 구 코드는 이 값을 후보에서
    ``select_primary_playbook`` 으로 **재유도**해, 같은 시나리오가 후보 경로와 시나리오 경로에서 서로
    다른 구조 기준선을 갖는 이원화를 만들었다(9/4 사다리 경로 실측 152/427 = 35.6% 불일치 —
    067290 SWING_TREND_FOLLOW 2,951.6 vs 레코드 1,246). 기준선의 주인은 **레코드가 부착한 셋업**
    이므로 호출부가 그 셋업을 명시하고 여기서는 재유도하지 않는다. None(해소 불가) =
    ``structure_break_intraday`` 만 honest-skip(``no_structure_ref``) — 조용한 primary 폴백 금지.

    이 셋업이 소유하는 축은 **셋(어휘·앵커·구조 레벨)** 이다(W2-8 잔여, 2026-09-07):
    ``setup_invalidation_tokens``(무엇을 평가하나) · ``setup_entry_anchor``(어느 앵커로) ·
    ``setup_structure_ref``(어느 구조 레벨을). 셋 다 같은 ``setup_playbook`` 에서 나오므로 한 축만
    셋업이고 다른 축은 primary 인 어긋난 조합이 구조적으로 만들어지지 않는다.

    ⚠️ raw_rvol = ``get_rvol``의 RAW Optional(생산자 없으면 None). order_loop의
    ``_finite_or_zero(...)``로 0.0 변환된 값을 넘기지 말 것(footgun). observe는 라이브 rvol
    생산자가 없으므로 None을 넘긴다(rvol_collapse honest-skip).
    """
    try:
        return evaluate_invalidation(
            # W2-8 잔여: **어휘도 셋업 축**이다. 후보 스칼라 ``invalidation`` 은 per-symbol 투영이
            # 심은 *primary 레코드*의 어휘라, 형제 셋업의 사다리/plan 판정이 그것을 쓰면 남의
            # 어휘로 자기 thesis 를 판정한다(9/4 실측 83/427). 소유자는 하나 —
            # :func:`setup_invalidation_tokens`.
            setup_invalidation_tokens(candidate, setup_playbook),
            price=snapshot.price,
            key_levels=candidate.key_levels,
            vwap=snapshot.vwap,
            raw_rvol=raw_rvol,
            trigger_ref=trigger_ref,
            # W2-8: 시나리오 경로(:func:`evaluate_scenario_invalidation`)와 **같은 함수·같은 축**
            # (셋업 + 그 셋업의 계획 앵커)로 기준선을 낸다 — 재유도 0.
            structure_ref=setup_structure_ref(
                setup_playbook,
                candidate.key_levels,
                entry_anchor=setup_entry_anchor(candidate, setup_playbook),
                # duck-typed 호출부(테스트 fake·부분 뷰)도 죽지 않게 getattr — 부재 필드는 None →
                # structure_ref 미해소 → 해당 토큰만 honest-skip(전체 평가를 날리지 않는다).
                daily_atr=getattr(candidate, "atr_at_scan", None),
            ),
            params=params,
        )
    except Exception:  # fail-soft: 무효화 결함이 order_tick/observe를 죽이면 안 됨(로그·빈 report)
        _log.warning(
            "invalidation eval failed for %s; treating as no-invalidation",
            getattr(candidate, "symbol", "?"),
            exc_info=True,
        )
        return InvalidationReport(verdicts=())


def setup_invalidation_tokens(candidate: object, playbook: str | None) -> tuple[str, ...]:
    """이 셋업이 **선언한** 무효화 어휘(W2-8 잔여) — 시나리오 경로 ``rec.invalidation`` 과 같은 축.

    match-set 후보는 셋업마다 자기 어휘를 갖는다(``ScenarioHypothesis.invalidation`` →
    ``ScenarioRecord.invalidation``, 계획 지문 ``plan_coordinate_fingerprint`` 에도 순서 그대로
    각인). 반면 스칼라 ``candidate.invalidation`` 은 per-symbol 런타임 투영
    (:func:`~trade.entry.scenario_queue.project_candidate_from_scenario_records`)이 심은 **primary
    레코드**의 어휘다 — 사다리/plan 경로는 후보를 좁히지 않고 (symbol, strategy_id) 복합키로
    집어오므로, 그 스칼라를 쓰면 형제 셋업의 어휘로 자기 thesis 를 판정한다. 9/4 실 원장 재현에서
    427쌍 중 **83쌍(19.4%)** 이 그 조합이었다(예: 067290 SWING_TREND_FOLLOW 레코드를
    ``trigger_level_break_intraday``[SWING_BREAKOUT 어휘]로 판정 — 정작 자기 어휘
    ``vwap_loss_intraday`` 는 평가조차 안 됨). 앵커(:func:`setup_entry_anchor`)·구조 레벨
    (:func:`setup_structure_ref`)과 **같은 소유자**로 묶어 축이 갈릴 자리를 없앤다.

    해소 규칙(폴백 아님·honest):

    - 셋업 미지정(``playbook`` falsy) = 소유자 미해소 → 후보 선언 어휘 그대로. 셋업 축 토큰
      (``structure_break_intraday``)은 ``structure_ref`` 미해소로 어차피 honest-skip 된다.
    - match-set 부재(구 후보·테스트 fake) = 셋업별 어휘가 애초 존재하지 않음 → 후보 선언이 유일 출처.
    - match-set 있고 그 셋업이 SUPPORTED = **그 셋업의 어휘**(유일 정답).
    - match-set 있는데 그 셋업이 SUPPORTED 아님 = 이 후보에서 살아있는 thesis 가 아님 → 빈 tuple
      (조용히 primary 어휘로 되돌리지 않는다 — 그것이 이 함수가 고친 병이다).

    후보 선언을 읽는 두 갈래는 ``tuple(candidate.invalidation)`` **그대로**다 — 손상/부재 필드를
    ``or ()`` 로 조용히 빈 값 강등하지 않는다(원칙 D). 예외는 래퍼의 fail-soft 가 로그와 함께 받는다.
    """
    if not playbook:
        return tuple(candidate.invalidation)  # type: ignore[attr-defined]
    match_set = getattr(candidate, "scenario_match_set", None)
    if match_set is None:
        return tuple(candidate.invalidation)  # type: ignore[attr-defined]
    for outcome in getattr(match_set, "outcomes", ()) or ():
        if outcome.playbook == playbook and outcome.status.value == "SUPPORTED":
            return tuple(ref.predicate_id for ref in outcome.invalidation)
    # 살아있는(SUPPORTED) thesis 가 없는 셋업 = 평가할 어휘가 없다. 빈 tuple 은 '안 죽었다'가 아니라
    # '판정 없음'이므로 조용히 넘기지 않고 사실을 남긴다(safety S3-A — typed verdict 승격은 후속).
    _log.warning(
        "invalidation_tokens_empty",
        extra={"symbol": getattr(candidate, "symbol", None), "setup_playbook": playbook},
    )
    return ()


def setup_entry_anchor(candidate: object, playbook: str | None) -> float | None:
    """이 셋업의 **계획 진입 앵커**(W2-8) — 시나리오 경로의 ``rec.entry1`` 과 같은 좌표.

    match-set 후보는 셋업마다 자기 hypothesis 좌표를 갖고(``ScenarioHypothesis.entry``), 런타임
    투영(:func:`~trade.entry.scenario_queue.project_candidate_from_scenario_records`)이 그 좌표를
    **레코드 ``entry1`` 로 덮어**둔다 — 따라서 이 값이 곧 그 셋업 레코드의 진입 앵커다. 스칼라
    ``candidate.scenario_entry`` 는 *primary* 셋업의 앵커라, 공존 setup 의 사다리/무효화 판정이
    그것을 쓰면 형제 셋업의 앵커로 자기 구조 기준선을 계산하게 된다(= W2-8 이 고친 병).

    match-set 부재(구 후보·테스트 fake)면 스칼라 ``scenario_entry``(그 후보의 유일한 앵커).
    셋업 미지정/미SUPPORTED = None → 호출부에서 ``base_low_no_input`` 선언값 폴백(honest).
    """
    match_set = getattr(candidate, "scenario_match_set", None)
    if match_set is None:
        return _finite_pos(getattr(candidate, "scenario_entry", None))
    if not playbook:
        return None
    for outcome in getattr(match_set, "outcomes", ()) or ():
        if outcome.playbook == playbook and outcome.status.value == "SUPPORTED":
            return _finite_pos(outcome.entry)
    return None


def setup_structure_ref(
    playbook: str | None,
    key_levels: KeyLevels,
    *,
    entry_anchor: float | None,
    daily_atr: float | None,
) -> float | None:
    """``structure_break_intraday`` 의 **유일한** 기준선 = 이 셋업의 구조 스톱 레벨(W2-4).

    값은 ``trade_plan.resolve_structure_stop_floor`` 단일 SSOT — 계획 stop 을 놓는 그 레벨과
    **같은 함수·같은 입력**이라, "무효화가 보는 자리" 와 "스톱이 놓이는 자리" 가 구조적으로 하나다.
    앵커/ATR 은 **계획 좌표**(scenario_entry·atr_at_scan)를 쓴다 — 라이브 체결가를 쓰면 같은
    시나리오가 틱마다 다른 기준선을 갖는다.

    미해소(미등록 playbook·레벨 부재·앵커/ATR 부재) → None → 호출부에서 honest-skip
    (``no_structure_ref``). 조용히 flat support 로 되돌리지 않는다 — 그것이 W2-4 가 고친 병이다.
    """
    if not playbook:
        return None
    # 지역 import: stockbot.scenario.trade_plan 은 stockbot.structure 를 끌어오므로 모듈 로드 비용을
    # 무효화 평가가 실제로 필요할 때로 미룬다(entry→strategy 방향 의존 자체는 기존과 동일).
    from stockbot.scenario.trade_plan import resolve_structure_stop_floor
    from stockbot.strategies.strategy_spec import resolve_strategy

    spec = resolve_strategy(playbook)
    if spec is None:
        return None
    level, _source = resolve_structure_stop_floor(
        spec, key_levels, entry_anchor=entry_anchor, daily_atr=daily_atr,
    )
    return _finite_pos(level)


def scenario_trigger_ref(rec: object) -> float | None:
    """ScenarioRecord 의 **트리거 좌표**(``trigger_level_break_*`` 의 유일한 기준선).

    DK-18 S3: 구 코드는 이 값을 :func:`evaluate_scenario_invalidation` 안의 침묵 폴백으로 두어
    "큐가 trigger_ref 를 안 넘긴다"는 오독을 낳았다. 좌표의 주인이 레코드이므로 해소 규칙을 이름
    있는 함수로 올린다.

    규칙 = ``entry1``. 시나리오 레코드의 ``entry1`` 은 "1차 마지노선" = 진입가가 걸린 레벨 그 자체이며
    (돌파면 뚫어야 할 레벨, 눌림이면 받쳐야 할 레벨), 2026-09-03 실 큐 128건 전부 ``entry1_best ==
    entry1`` 인 점 구간이고 ``zone_hi`` 는 전건 None 이다 — 실재 인스턴스 0인 zone 규칙을 날조하지
    않는다. zone 좌표를 쓰는 셋업이 실제로 생기면 그때 이 함수 한 곳만 확장한다.
    """
    return getattr(rec, "entry1", None)


def evaluate_scenario_invalidation(
    rec: object,
    *,
    price: float | None,
    vwap: float | None = None,
    raw_rvol: float | None = None,
    trigger_ref: float | None = None,
    params: InvalidationParams = _DEFAULT_PARAMS,
    suppressed_conditions: frozenset[str] | None = None,
) -> InvalidationReport:
    """EB-4: ScenarioRecord → InvalidationReport (band ABORT 입력).

    ``rec.invalidation`` 토큰 + ``rec.candidate_view.key_levels`` 를
    :func:`evaluate_invalidation` 단일 소스로 평가(candidate 경로와 이원화 0).
    fail-soft: 예외 → 빈 report(무효화 0). price_stop 기하(mark≤stop)는 band_advance 가
    별도 HARD 로 처리(여기 토큰 OR 와 보완).

    ``trigger_ref`` 미지정 = :func:`scenario_trigger_ref` 해소(레코드 좌표).
    ``suppressed_conditions`` = DK-18 S3 셋업 국면 가드 결과(호출부가 :func:`~trade.entry.
    band_advance.evaluate_setup_phase_guard` 로 산출) — pre-touch 의 ``trigger_level_break_*`` 처럼
    이 국면에서 정의되지 않는 토큰을 SKIPPED 로 표면화한다.
    """
    try:
        inv = tuple(getattr(rec, "invalidation", ()) or ())
        cv = getattr(rec, "candidate_view", None)
        if cv is None:
            return InvalidationReport(verdicts=())
        kl = getattr(cv, "key_levels", None)
        if kl is None:
            kl = KeyLevels()
        tr = trigger_ref if trigger_ref is not None else scenario_trigger_ref(rec)
        return evaluate_invalidation(
            inv,
            price=price,
            key_levels=kl,
            vwap=vwap,
            raw_rvol=raw_rvol,
            trigger_ref=tr,
            # W2-4: 구조 기준선은 **레코드가 부착한 셋업**(rec.playbook)이 소유한다. 앵커/ATR 도
            # 계획 좌표(record entry1 = scenario_entry · candidate_view.atr_at_scan).
            structure_ref=setup_structure_ref(
                getattr(rec, "playbook", None),
                kl,
                entry_anchor=getattr(rec, "entry1", None),
                daily_atr=getattr(cv, "atr_at_scan", None),
            ),
            params=params,
            suppressed_conditions=suppressed_conditions,
        )
    except Exception:
        _log.warning(
            "scenario invalidation eval failed for %s; treating as no-invalidation",
            getattr(rec, "symbol", "?"),
            exc_info=True,
        )
        return InvalidationReport(verdicts=())


def _evaluate_one(
    cond: str,
    p: float | None,
    kl: KeyLevels,
    vwap: float | None,
    raw_rvol: float | None,
    trigger_ref: float | None,
    structure_ref: float | None,
    params: InvalidationParams,
) -> ConditionVerdict:
    if cond in _STRUCTURE_BREAK:
        # W2-4: 셋업이 선언한 구조 레벨만 본다(flat key_levels 폴백 금지 — 셋업마다 죽는 자리가 다르다).
        # 미해소 = honest-skip(구 support 레벨로 되돌리면 그것이 곧 재발이다).
        return _eval_level_break(
            cond, p, _finite_pos(structure_ref), params.structure_break_buffer_pct,
            no_level_reason=REASON_NO_STRUCTURE_REF,
        )
    if cond in _SUPPORT_BREAK:
        level = _support_level(cond, kl)
        return _eval_level_break(cond, p, level, params.support_break_buffer_pct)
    if cond in _TRIGGER_BREAK:
        # 트리거 레벨 = watcher가 해소한 trigger_ref만. flat key_levels 폴백 금지 — playbook별
        # 트리거 기준이 달라(ORB=orb_high만·momentum=prior_high만, watcher _PLAYBOOK_SPEC)
        # flat merge 레벨로 잘못 무효화할 수 있음(Codex F3). 미전달이면 honest-skip.
        return _eval_level_break(
            cond, p, _finite_pos(trigger_ref), params.trigger_break_buffer_pct,
            no_level_reason=REASON_NO_TRIGGER_REF,
        )
    if cond in _VWAP_LOSS:
        return _eval_level_break(
            cond, p, _finite_pos(vwap), params.vwap_loss_buffer_pct, no_level_reason=REASON_NO_VWAP
        )
    if cond == "rvol_collapse":
        return _eval_rvol(cond, raw_rvol, params.rvol_collapse_ratio)
    if cond == "sector_rs_break":
        # 트레이더에 장중 sector RS feed 구조적 부재(order_loop sector_score=50.0 placeholder).
        return ConditionVerdict(cond, InvalidationStatus.SKIPPED, REASON_SECTOR_UNSUPPORTED, SEM_UNSUPPORTED)
    if cond == "regime_flip_bearish":
        # 대표님 결정(2026-06-15): 어휘 제외 — 소프트게이트 정책(kospi_trend_ok 강등) 보존.
        return ConditionVerdict(cond, InvalidationStatus.SKIPPED, REASON_EXCLUDED_POLICY, SEM_EXCLUDED)
    if cond == "time_stop_expired":
        # C1 expires_at 게이트(order_loop)가 만료 후보 진입을 이미 차단 → 이중 집행 안 함.
        return ConditionVerdict(cond, InvalidationStatus.SKIPPED, REASON_HANDLED_UPSTREAM, SEM_UPSTREAM)
    return ConditionVerdict(cond, InvalidationStatus.SKIPPED, REASON_UNKNOWN, None)


def _support_level(cond: str, kl: KeyLevels) -> float | None:
    """zone_break은 zone_lo 우선, support_break은 단일 support 우선(상호 폴백)."""
    support = _finite_pos(kl.support)
    zone_lo = _finite_pos(kl.support_zone_lo)
    if cond in _ZONE_BREAK:
        return zone_lo if zone_lo is not None else support
    return support if support is not None else zone_lo


def _eval_level_break(
    cond: str,
    p: float | None,
    level: float | None,
    buffer_pct: float,
    *,
    no_level_reason: str = REASON_NO_LEVEL,
) -> ConditionVerdict:
    """price < level·(1-buffer)면 INVALIDATED(장중 근사). 레벨/가격 부재면 SKIPPED."""
    if level is None:
        return ConditionVerdict(cond, InvalidationStatus.SKIPPED, no_level_reason, SEM_INTRADAY_APPROX)
    if p is None:
        return ConditionVerdict(cond, InvalidationStatus.SKIPPED, REASON_NO_PRICE, SEM_INTRADAY_APPROX)
    threshold = level * (1.0 - buffer_pct / 100.0)
    if p < threshold:
        return ConditionVerdict(
            cond,
            InvalidationStatus.INVALIDATED,
            f"price={p:.4g} < {threshold:.4g} (level={level:.4g}, buffer={buffer_pct}%)",
            SEM_INTRADAY_APPROX,
        )
    return ConditionVerdict(cond, InvalidationStatus.NOT_INVALIDATED, None, SEM_INTRADAY_APPROX)


def _eval_rvol(cond: str, raw_rvol: float | None, ratio: float) -> ConditionVerdict:
    """rvol < ratio면 거래량 붕괴(INVALIDATED). ⚠️ raw None은 '생산자 없음' → SKIPPED(footgun)."""
    if raw_rvol is None or isinstance(raw_rvol, bool):
        # FOOTGUN 차단: NullIndicatorFeed.get_rvol→None을 _finite_or_zero가 0.0으로 바꾸면
        # '거래량 붕괴'로 오판해 상시 발동 → 해당 archetype 진입 전멸. raw None은 미평가.
        # semantics=unsupported(생산자 없음을 live 평가로 집계하지 않음, Codex F4).
        return ConditionVerdict(cond, InvalidationStatus.SKIPPED, REASON_RVOL_NO_PRODUCER, SEM_UNSUPPORTED)
    try:
        r = float(raw_rvol)
    except (TypeError, ValueError):
        return ConditionVerdict(cond, InvalidationStatus.SKIPPED, REASON_RVOL_NO_PRODUCER, SEM_UNSUPPORTED)
    if not math.isfinite(r) or r < 0.0:
        return ConditionVerdict(cond, InvalidationStatus.SKIPPED, REASON_RVOL_NO_PRODUCER, SEM_UNSUPPORTED)
    if r < ratio:
        return ConditionVerdict(
            cond, InvalidationStatus.INVALIDATED, f"rvol={r:.4g} < {ratio}", SEM_LIVE
        )
    return ConditionVerdict(cond, InvalidationStatus.NOT_INVALIDATED, None, SEM_LIVE)
