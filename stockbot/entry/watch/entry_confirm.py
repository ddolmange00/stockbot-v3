"""동적 진입 확인 게이트 — 발화 틱 소프트 보류 (S0D Phase 4 X-A: X-1 RVOL·거래대금 · X-3 VI).

would_trigger 산출 후, 실제 제출 前에 "이 틱에 진입을 발화해도 되는가"를 판정한다.
**하드 reject 아닌 소프트 보류**(원칙: soft-gate): 셋업 자체는 유지(무효화는 invalidation/reap
소관)하고 이번 틱 발화만 억제한다 → 후보는 WATCH로 남아 다음 틱 재평가된다.

두 축(research/03 §1-1·§4-3, prior-first 이론값 → shadow 조정):

- **X-1 (돌파 확인, breakout-family 한정)**: breakout 계열 후보가 발화하려면 RVOL ≥
  ``rvol_min``(prior 2.0 = E3 최다 합의) **그리고** 장중 거래대금(price x volume) ≥
  ``turnover_min``(prior = 기존 KR universe 유동성 하한 재사용, 새 상수 발명 금지) 이어야 한다.
  둘 중 하나라도 미달이면 이번 틱 보류. RVOL 자체의 활성화 판정(rvol_confirm 트리밴드)은
  activation이 이미 수행하므로 **중복 게이트가 아니다**: 여기서는 발화 틱에 (a) RVOL 절대
  E3 floor 와 (b) activation 에 없는 **거래대금 병행**(저유동 소형주 단일체결 튐 차단)을 본다.
  ``rvol`` None(생산자 없음)은 fail-open(진입 차단으로 새지 않게 — activation이 이미 0.0을
  unmet 으로 처리해 여기 도달 자체가 rvol 존재를 함의하나, None 방어).

  **X-1 RVOL fail-open 존치 근거 (B-5 lock, 2026-07-17)**: rvol 은 shadow 에 실재 생산자가 있다
  (KisIndicatorFeed 가 자동 조립). 여기서 None 은 "생산자 없음"이 아니라 **transient None**(그 틱의
  baseline fetch 실패 등 일시적 미가용)이다. 이 fail-open 을 **존치**하는 이유 둘: ①**trade-0 방지** —
  일시적 rvol 미가용을 hold 로 승격하면 정상 돌파가 데이터 딸꾹질에 발화를 놓친다(soft-gate 원칙:
  셋업 보존·틱만 억제인데, rvol 미가용은 "돌파 실패" 증거가 아님). ②**강도 bypass 와 층위 분리** —
  C1c 리테스트 강등 bypass(``retest_bypass_*``·W1-C5)는 rvol raw None 이면 **fail-CLOSED**(강등 적용·
  무근거 추격 금지)로, "강한 돌파만 추격 허용"이라는 상위 관문을 fail-safe 방향으로 닫는다. 반면 이
  X-1 floor 는 "정상 발화 허용/보류"라는 하위 관문이라 fail-open 이 안전방향(과보류 회피)이다 — 두
  관문의 fail 방향이 서로 반대인 것은 각 관문의 안전방향이 반대이기 때문이지 모순이 아니다.
  transient None 발생 빈도는 :attr:`EntryConfirmResult.rvol_unavailable` 스탬프로 관측(집계 후
  hold 승격 여부 재론 = B-5 게이트). 지금은 정책 무변경(계측만).

- **X-3 (VI/변동성완화장치, 전 후보)**: ``snapshot.vi_active`` True(단일가 정지 중)면 이번 틱
  진입 발화 보류(신규 시장가 체결 불가). VI **재개 후**에는 ``vi_resume_hold_sec``(prior 60s ≈
  1분봉 1개) 동안 추가 보류(급변 직후 재확인). ``vi_active`` None(필드 부재/비 KR)은 미평가 =
  fail-open. 재개-hold 는 per-symbol 최근 VI 관측 시각을 :class:`ViResumeTracker`가 기록해 계산.

stateful 부분은 :class:`ViResumeTracker` 한 곳으로 격리하고, 판정 함수 :func:`evaluate_entry_confirm`
자체는 tracker 조회 결과(``vi_cleared_recently``)를 입력으로 받는 **순수 함수**다 —
order_loop(라이브 진입)·observe(shadow dry-run)가 **같은 순수 함수 + 같은 env(ENTRY_CONFIRM_*)** 로
판정해 P0 동형(shadow==live). tracker 인스턴스는 프로세스-로컬(각 루프 프로세스가 자기 관측 이력
소유 — 공유 자원 아님·판정 로직은 동일).
"""
from __future__ import annotations

import logging
import math
from dataclasses import dataclass, replace
from datetime import datetime, timedelta
from enum import StrEnum
from typing import TYPE_CHECKING

from stockbot.shared.contracts.candidate_schema import CANDIDATE_TYPES

if TYPE_CHECKING:
    from stockbot.shared.contracts.candidate_schema import CandidateItem
    from stockbot.shared.contracts.feed_models import PriceSnapshot

_log = logging.getLogger(__name__)

# breakout-family candidate_types: X-1(RVOL·거래대금)은 이들에게만 적용된다(눌림/평균회귀는 조용한
# 흡수형이라 RVOL 확장을 요구하지 않음 — activation_policy 의 rvol_confirm 배제와 정합). candidate_types
# 는 primary([0]) 뿐 아니라 union 을 본다(한 심볼이 breakout+다른 형상 복합일 때 breakout 확인 유지).
# ⚠️ 파티션 선언 계약(candidate_schema CANDIDATE_TYPE_ORDER 가드 동형): 두 집합은 CANDIDATE_TYPES 의
# 완전 분할이어야 한다 — 스키마에 신규 타입이 추가되면 import 시점 fail-loud 로 "X-1 적용/미적용"
# 명시 결정을 강제한다(신규 타입이 게이트를 침묵 우회하는 permissive drift 차단).
BREAKOUT_FAMILY_TYPES = frozenset({"SWING_BREAKOUT", "INTRADAY_ORB", "INTRADAY_MOMENTUM", "GAP_FOLLOW"})
NON_BREAKOUT_FAMILY_TYPES = frozenset({"INTRADAY_VWAP", "SWING_PULLBACK", "SWING_TREND", "EVENT_DRIVEN"})
if (BREAKOUT_FAMILY_TYPES | NON_BREAKOUT_FAMILY_TYPES) != CANDIDATE_TYPES or (
    BREAKOUT_FAMILY_TYPES & NON_BREAKOUT_FAMILY_TYPES
):
    raise RuntimeError(
        "BREAKOUT/NON_BREAKOUT family types must exactly partition CANDIDATE_TYPES "
        "(a new candidate_type requires an explicit X-1 gate decision here): "
        f"missing={sorted(CANDIDATE_TYPES - (BREAKOUT_FAMILY_TYPES | NON_BREAKOUT_FAMILY_TYPES))} "
        f"extra={sorted((BREAKOUT_FAMILY_TYPES | NON_BREAKOUT_FAMILY_TYPES) - CANDIDATE_TYPES)} "
        f"overlap={sorted(BREAKOUT_FAMILY_TYPES & NON_BREAKOUT_FAMILY_TYPES)}"
    )


class EntryConfirmOutcome(StrEnum):
    """발화 틱 확인 게이트 결과."""

    PASS = "pass"                          # 이번 틱 발화 허용
    HOLD_RVOL = "hold_rvol_below_min"      # X-1: breakout RVOL < min
    HOLD_TURNOVER = "hold_turnover_below_min"  # X-1: breakout 장중 거래대금 < min
    HOLD_VI_ACTIVE = "hold_vi_active"      # X-3: VI 발동 중(단일가 정지)
    HOLD_VI_RESUME = "hold_vi_resume_hold"  # X-3: VI 재개 후 hold 창 내


# W1-C1 리테스트 강등 bypass 거래대금 = **적용 유동성 하한의 배수**(고정 100억이 아니다). 하한이
# 월별로 재교정되는데 bypass 만 절대값으로 굳으면 두 임계의 관계(= "발화 floor 의 2배 = 저유동
# 단일체결 배제")가 시장 유동성 변화에 따라 조용히 어긋난다 — 관계를 값이 아니라 **식**으로 둔다.
RETEST_BYPASS_TURNOVER_MULT = 2.0
#: bypass 계산의 하한 바닥 = 고정 유니버스 하한(KR_MIN_TURNOVER_KRW 와 같은 50억; import 순환 회피로 값만 미러).
RETEST_BYPASS_FLOOR_KRW = 5_000_000_000.0
# 재교정 하한에서 파생될 수 있는 필드(오타 = boot fail-loud · 조용한 무배선 금지).
_FLOOR_DERIVABLE_FIELDS = frozenset({"turnover_min", "retest_bypass_turnover_krw"})


@dataclass(frozen=True)
class EntryConfirmParams:
    """발화 확인 게이트 파라미터(prior-first — env 노출, shadow 조정). 전부 finite>0 검증.

    ``liquidity_floor_state_dir``/``liquidity_floor_derived`` (2026-09-07 L1-1): 이 인스턴스의
    거래대금 임계 중 **재교정 원장에서 파생된 필드**와 그 원장의 state 루트다. 부팅 1회 로드만
    하면 월이 바뀐 첫 스캔이 하한을 재산출한 뒤에도 같은 프로세스는 옛 잣대로 발화를 확인한다
    (유니버스는 새 값·발화 게이트는 옛 값 = 이원화 창). 판독 갱신은
    ``observe_loop.current_entry_confirm_params`` 가 원장 mtime 을 보고 수행한다 — env 로 고정한
    필드는 파생 목록에 들어가지 않으므로 운영자 지정값이 계속 이긴다.
    """

    # X-1: E3 최다 합의 = RVOL ≥ 2.0 유효 돌파 확인. shadow forward 로 조정.
    rvol_min: float = 2.0
    # X-1: 장중 거래대금 하한. prior = KR universe 일거래대금 유동성 하한(KR_MIN_TURNOVER_KRW=50억)
    # 재사용(새 상수 발명 금지). ⚠️ 이것은 '일' 유동성 필터값을 '장중 누적' 거래대금에 보수적으로
    # 적용한 것 — 장중 누적은 세션 진행에 따라 커지므로 이 하한은 저유동 소형주 단일체결 튐을 거르는
    # 보수 하한(넉넉히 통과)이지 정밀 시간대 정규화가 아니다. 정밀화는 shadow 데이터-게이트 잔여.
    # 2026-09-06: 라이브 로더(``observe_loop.load_entry_confirm_params``)는 이 자리에 **재교정된**
    # 유니버스 유동성 하한(월별 분위 산출값)을 주입한다 — 유니버스와 발화 게이트가 서로 다른 유동성
    # 잣대를 갖지 않게 하기 위함이다. 아래 기본값은 로더를 안 태우는 호출부(테스트·직접 구성)의
    # prior 이고, 재교정 원장이 없을 때의 폴백값과도 같다.
    turnover_min: float = 5_000_000_000.0
    # X-3: VI 재개 후 진입 보류 창(초). prior 60s ≈ 1분봉 1개(재개 직후 급변 재확인).
    vi_resume_hold_sec: float = 60.0
    # W1-C1 (리테스트 강등 bypass 강도 임계, prior-first): SWINGxBREAKOUT IMMEDIATE 가 C1c 리테스트
    # 확증 전이라도 **강한 돌파**면 강등 없이 추격을 허용한다(강도 게이트 bypass). rvol_min·turnover_min
    # (발화 확인 floor)과 별개 상위 임계 — bypass 는 floor 보다 강한 돌파만 통과시켜야 하므로 더 높다.
    # prior: rvol 3.0(E3 강돌파 배수)·거래대금 = **적용 하한 x RETEST_BYPASS_TURNOVER_MULT**
    # (저유동 단일체결 배제). 아래 기본값은 폴백 하한(50억)에 그 배수를 적용한 값이고, 라이브
    # 로더는 재교정된 하한에 같은 배수를 적용한다(고정 100억 상수 폐기 — 2026-09-07 L1-5).
    # env RETEST_BYPASS_RVOL·RETEST_BYPASS_TURNOVER_KRW 로 노출·shadow forward 조정. rvol 생산자 부재
    # (raw None)면 bypass 불가(fail-CLOSED → 강등 적용) — QUEUE 는 체결 경로가 있어 안전(무근거 추격 금지).
    retest_bypass_rvol: float = 3.0
    retest_bypass_turnover_krw: float = 5_000_000_000.0 * RETEST_BYPASS_TURNOVER_MULT
    # 재교정 원장 재판독용(위 클래스 docstring). 기본 = 재판독 없음(순수 prior·테스트 무영향).
    liquidity_floor_state_dir: str | None = None
    liquidity_floor_derived: frozenset[str] = frozenset()

    def __post_init__(self) -> None:
        for name in (
            "rvol_min", "turnover_min", "vi_resume_hold_sec",
            "retest_bypass_rvol", "retest_bypass_turnover_krw",
        ):
            v = getattr(self, name)
            if not (math.isfinite(v) and v > 0.0):
                raise ValueError(f"{name} must be finite > 0, got {v!r}")
        unknown = self.liquidity_floor_derived - _FLOOR_DERIVABLE_FIELDS
        if unknown:
            raise ValueError(
                f"liquidity_floor_derived must be a subset of {sorted(_FLOOR_DERIVABLE_FIELDS)}, "
                f"got extra {sorted(unknown)}"
            )

    def with_liquidity_floor(self, floor_krw: float) -> EntryConfirmParams:
        """적용 하한이 바뀌었을 때 **파생 필드만** 갈아끼운 사본(env 고정 필드는 보존).

        값이 그대로면 같은 객체를 돌려준다(틱마다 새 dataclass 를 만들지 않는다)."""
        if not (math.isfinite(floor_krw) and floor_krw > 0.0) or not self.liquidity_floor_derived:
            return self
        updates: dict[str, float] = {}
        if "turnover_min" in self.liquidity_floor_derived and self.turnover_min != floor_krw:
            updates["turnover_min"] = floor_krw
        # 재교정 하한이 낮아져도 리테스트 bypass(즉시 추격) 문턱은 고정 유니버스 하한(50억) 아래로
        # 내려가지 않는다 — 하한 완화는 '후보 폭'의 축이지 '추격 공격성'의 축이 아니다(safety S2-1).
        bypass = max(floor_krw, RETEST_BYPASS_FLOOR_KRW) * RETEST_BYPASS_TURNOVER_MULT
        if (
            "retest_bypass_turnover_krw" in self.liquidity_floor_derived
            and self.retest_bypass_turnover_krw != bypass
        ):
            updates["retest_bypass_turnover_krw"] = bypass
        return replace(self, **updates) if updates else self


@dataclass(frozen=True)
class EntryConfirmResult:
    """판정 결과. ``held``면 이번 틱 진입 발화 보류(soft)."""

    outcome: EntryConfirmOutcome
    # B-5(계측만): breakout-family 후보의 X-1 RVOL 게이트가 이번 틱 rvol 미가용(None=transient
    # fetch 실패/생산자 부재·비유한)으로 fail-open 통과됐는가. ``held``/발화 판정에는 무영향(fail-open
    # 정책 존치 — 모듈 docstring X-1 lock) — 호출부가 EntryEvalRow.rvol_unavailable 로 스탬프해 평일
    # None 빈도를 기존 관측 채널로 집계한다(빈도 실측 후 hold 승격 여부는 B-5 게이트에서 재론).
    rvol_unavailable: bool = False

    @property
    def held(self) -> bool:
        return self.outcome is not EntryConfirmOutcome.PASS


class ViResumeTracker:
    """per-symbol 최근 VI 발동 관측 시각 기록 → VI 재개 후 hold 창 판정 (X-3, stateful 격리).

    ``observe(symbol, vi_active, now)``를 매 틱 호출하면 VI가 활성인 마지막 시각을 기록한다.
    ``cleared_recently(symbol, now, hold_sec)``는 지금 VI 비활성이지만 마지막 활성 관측이
    ``hold_sec`` 이내면 True(= 재개 직후 hold 창 안). 상태는 프로세스-로컬(order_loop / observe
    각 프로세스가 자기 tracker 소유), 순수 판정 함수와 분리해 테스트 결정성 유지."""

    def __init__(self) -> None:
        self._last_vi_active_at: dict[str, datetime] = {}

    def observe(self, symbol: str, vi_active: bool | None, now: datetime) -> None:
        """VI 활성이면 이 시각을 기록. None/False 는 기록 갱신 안 함(마지막 활성 시각 보존)."""
        if vi_active is True:
            self._last_vi_active_at[symbol] = now

    def cleared_recently(self, symbol: str, now: datetime, hold_sec: float) -> bool:
        """지금 hold 창 안인가 = 마지막 VI 활성 관측이 now 로부터 hold_sec 이내인가.

        opportunistic prune: hold 창을 한참(10x hold_sec) 지난 엔트리는 조회 시점에 제거해
        장기 세션에서 dict 가 무한 성장하지 않게 한다(판정에 무영향 — 어차피 False 대상)."""
        stale_cutoff = timedelta(seconds=hold_sec * 10.0)
        for sym in [s for s, t in self._last_vi_active_at.items() if now - t > stale_cutoff]:
            del self._last_vi_active_at[sym]
        last = self._last_vi_active_at.get(symbol)
        if last is None:
            return False
        return now - last <= timedelta(seconds=hold_sec)


def candidate_is_breakout(candidate: CandidateItem) -> bool:
    """True if this candidate's types intersect the breakout-family partition (X-A SSOT).

    Public because M-5 (breakout retest ladder) reuses the SAME family partition —
    'breakout family' must have ONE definition (BREAKOUT_FAMILY_TYPES), never a second.
    """
    return bool(BREAKOUT_FAMILY_TYPES & set(candidate.candidate_types))


def evaluate_entry_confirm(
    candidate: CandidateItem,
    snapshot: PriceSnapshot,
    *,
    rvol: float | None,
    vi_cleared_recently: bool,
    params: EntryConfirmParams,
) -> EntryConfirmResult:
    """발화 틱 확인 게이트 판정(순수 — shadow==live). ``held``면 이번 틱 진입 발화 보류.

    평가 순서(먼저 걸린 사유 반환): X-3 VI-active → X-3 VI-resume-hold → X-1 RVOL → X-1 거래대금.
    VI 를 먼저 보는 이유 = 단일가 정지 중엔 어떤 확인도 무의미(체결 자체 불가). breakout-family가
    아니면 X-1(RVOL·거래대금)은 건너뛴다(VI 만 전 후보 적용).

    ``rvol`` None = 생산자 없음 → X-1 RVOL 은 fail-open(진입 차단으로 새지 않게). ``vi_active`` None
    (필드 부재/비 KR) = X-3 미평가 fail-open. ``vi_cleared_recently``는 :class:`ViResumeTracker`가
    산출한 재개-hold 여부(호출부가 tracker 를 매 틱 observe 한 뒤 조회해 넘긴다)."""
    p = params
    # B-5 계측(정책 무변경): breakout-family 후보인데 이번 틱 rvol 이 사용 불가(None=transient fetch
    # 실패/생산자 부재, 또는 비유한)면 아래 X-1 RVOL 게이트가 fail-open 으로 통과된다. 그 사실을 결과에
    # 스탬프해 기존 관측 채널(EntryEvalRow)로 집계한다 — 이 플래그는 held 판정에 무영향(fail-open 존치·
    # 모듈 docstring X-1 lock). rvol_unavailable=True 는 HOLD_RVOL 과 상호배타(rvol None → 그 분기 미발동).
    rvol_unavailable = candidate_is_breakout(candidate) and not (
        rvol is not None and math.isfinite(rvol)
    )

    # X-3 (전 후보): VI 발동 중이면 이번 틱 보류. None(미상)은 fail-open.
    if snapshot.vi_active is True:
        return EntryConfirmResult(EntryConfirmOutcome.HOLD_VI_ACTIVE, rvol_unavailable=rvol_unavailable)
    if vi_cleared_recently:  # VI 재개 후 hold 창 내(급변 재확인)
        return EntryConfirmResult(EntryConfirmOutcome.HOLD_VI_RESUME, rvol_unavailable=rvol_unavailable)

    # X-1 (breakout-family 한정): RVOL·거래대금 확인.
    if candidate_is_breakout(candidate):
        if rvol is not None and math.isfinite(rvol) and rvol < p.rvol_min:
            return EntryConfirmResult(EntryConfirmOutcome.HOLD_RVOL, rvol_unavailable=rvol_unavailable)
        turnover = _intraday_turnover(snapshot)
        if turnover is not None and turnover < p.turnover_min:
            return EntryConfirmResult(EntryConfirmOutcome.HOLD_TURNOVER, rvol_unavailable=rvol_unavailable)

    return EntryConfirmResult(EntryConfirmOutcome.PASS, rvol_unavailable=rvol_unavailable)


def _intraday_turnover(snapshot: PriceSnapshot) -> float | None:
    """장중 누적 거래대금 **근사** = 현재가 x acml_vol (PriceSnapshot 은 누적거래대금 필드를 나르지
    않음 — 현재가 근사라 실제 누적대금 대비 장중 가격경로만큼 오차; 소형주 단일체결 튐을 거르는
    보수 하한 용도로 충분). 둘 중 하나라도 부재/비유한이면 None(fail-open — 거래대금 미상이 진입
    차단으로 새지 않게)."""
    price = snapshot.price
    vol = snapshot.volume
    if vol is None or not math.isfinite(vol) or vol < 0.0:
        return None
    if not (math.isfinite(price) and price > 0.0):
        return None
    turnover = price * vol
    return turnover if math.isfinite(turnover) else None


def breakout_strength_ok(
    rvol: float | None,
    snapshot: PriceSnapshot,
    *,
    rvol_strong: float,
    turnover_strong: float,
) -> bool:
    """W1-C1: 강한 돌파 판정 — RVOL·장중 거래대금이 **둘 다** 강할 때만 True(리테스트 강등 bypass).

    ``demote_immediate_for_retest`` 가 소비: True 면 IMMEDIATE 유지(강한 돌파는 리테스트 대기 없이
    추격 허용), False 면 QUEUE 강등(리테스트 대기). **fail-CLOSED**: rvol None(생산자 부재)/비유한/
    미달 → False(bypass 불가·강등 적용) — QUEUE 는 체결 경로(리테스트 사다리)가 있어 안전하고, 근거
    없는 시장가 추격을 금지하는 쪽이 보수적이다(evaluate_entry_confirm 의 rvol None fail-OPEN 과
    방향이 반대인 이유 = 저기는 발화 floor, 여기는 상위 bypass — bypass 는 강도 *증명* 을 요구).
    거래대금은 X-1 과 동일 근사(``_intraday_turnover`` — 단일 소스, 새 신호 발명 0); None 도 False.
    """
    if rvol is None or not math.isfinite(rvol) or rvol < rvol_strong:
        return False
    turnover = _intraday_turnover(snapshot)
    return turnover is not None and turnover >= turnover_strong
