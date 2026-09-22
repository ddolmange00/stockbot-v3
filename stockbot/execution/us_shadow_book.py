"""US shadow book v1 (U4) — pending limit·포지션 수명주기·crash-only 영속 (실주문 0).

KR ShadowBook(trade.infra — 경계 밖·재사용 반증 = us_flow/entry/research.md §1)의 **축소 미러**:
U4 목표(진입→관리→청산→net-R 원장)에 필요한 최소 완결 수명주기만 구현한다. 불변식은 KR 과 동일하고
그 강제 지점은 shared 다:

  - anti-martingale·1R = shared ``build_tranche_plan`` 이 legs 를 이미 구조로 강제(여기선 소비만)
  - SL 은 올리기만 = :meth:`UsShadowBook.raise_stop` 이 상향만 허용(하향 시도 = no-op·로그). 관리
    경로의 **모든** 스톱 변경(TP1 본전·pre-TP1 arm·RUNNER 트레일)이 이 한 메서드를 지난다.
  - limit-only 체결 모델 = resting limit 은 ``last <= price`` touch 에서 limit 가격에 체결
    (**낙관 편향 존재** — 폴링 갭·부분체결 무시 = research §5 P-U4-1, 분봉 fill 로 상향 예정)
  - 청산 fill 규약(보수): stop = 관측 last(스톱 관통 시 더 나쁜 실측가) · target/TP1/TP2 = 트리거
    가격(limit sell 은 지정가 **이상** 체결 — 지정가로 보수 기록) · time-stop = 관측 last

진입 3분기(DK-18 S6-① — 즉시 / 대기 / 밴드활성 / 무효). 구 v1 의 진입은 "resting limit 2개 등록"이
전부라 ①"즉시"가 별도 판정이 아니라 **시장가가 지정가 아래일 때 우연히** 일어났고(2026-09-02 진입
체결 6건 중 5건이 MARKETABLE_LIMIT_AT_LAST) ②"대기"라는 상태가 아예 없었으며 ③"무효"는 plan_stop
관통 1축뿐이었다. 이제 ``on_quote`` step 1 이 계획 단위 밴드 상태기계를 돌린다(판정 SSOT =
``us_trade/entry/us_entry_band.py`` · KR ``trade/entry/band_advance.py`` 이식):

  WATCH  --(구간 진입)-->  IN_BAND  --(대기 종료·개선 여지 소진)-->  TRIGGERED(체결)
                             |
                             +--(스톱 관통 · 시드 무효화 토큰)-->  ABORTED(계획 소비·reap)

여기에 사다리 불변식이 하나 붙는다: **2차 이상 rung 은 평단을 낮출 때만 체결한다**. 2026-09-02
JNJ 는 leg1(계획 277.57)·leg2(275.13)이 같은 틱 같은 관측가 274.64 로 동시 체결돼 사다리가 한
점으로 붕괴했다(anti-martingale 사다리가 아니라 2배 시장가 매수). 거부된 rung 은 죽지 않고 pending
으로 남아 가격이 실제 평단 아래로 내려오면 계획대로 체결된다.

관리 판정은 **KR ``stockbot.position.position_manager.PositionManager`` 에 위임**한다(S2-B ①).
구 v1 은 ``_close`` 전량청산 하나뿐이었고, 그 다음 판은 KR 격자를 **값 복사**로 미러했다 — 사본은
두 벌 산술이라 KR 이 prior 를 고칠 때마다 조용히 낡는다. 이제 US 는 **시장 파라미터만** 준다
(``ManageParams`` 주입 — 러너가 ``us_manage_params(load_manage_params(settings))`` 로 조립).
그래서 giveback·역신호 청산·구조 트레일 raise 같은 KR 관리 단이 US 에도 그대로 적용된다.

  1  stop 관통       → 잔량 전량 청산(보호/본전/트레일 사유 분기 · US 체결 규약 = 관측가)
  2  계획 target 도달 → 잔량 전량 청산(**KR 격자에 없는 US 고유 단** — target 은 시나리오가 소유한
                       최종 좌표라 사다리보다 우선한다. 여기서 사다리를 계속 굴리면 계획에 없는
                       규칙을 발명하는 것)
  3  ``PositionManager.manage`` 위임 → 본전 arm · TP1/TP2 사다리 · 러너 트레일 · giveback · 역신호 ·
                       구조 raise. 결정만 KR 이 내고 체결·원장·영속은 이 책이 집행한다.
  4  time-stop(최하위 — 위임이 아무것도 내지 않은 틱에만). **보유 세션** 축이라 KR 의 완료봉 축
                       (``bars_held``)과 다르고, US 분봉 소스가 없어 그 축은 주입하지 않는다.

한 틱 = 한 단(KR position_manager.py:55). 스톱 판정이 항상 먼저라 같은 폴에서 stop 과 상단 좌표가
함께 관통돼도 보호가 이긴다(KR position_manager.py:56-58 동일 관례).

**관리 창(DK-18 S1 — 2026-09-02 PBA 시간외 오청산 수리)**: 이 격자 전체는 **정규장에서만** 돈다
(``on_quote(manage_enabled=...)`` — KR ``is_kr_manage_session``/SH-10 의 US 사본). 시간외 관측은
mark 만 갱신하고 판정은 다음 REGULAR 첫 틱으로 유예한다. 실사고: 19:17 ET 프린트 45.0 이 205주를
STOP_MARKET_EXIT 시켜 net -$788.75(-8.95R) 를 남겼는데 그날 정규장 저가는 48.44 였다 — 실계좌
STOP 주문은 그 시각에 활성이 아니라 그 체결은 존재할 수 없다.

**폴링 해상도 정직성(낙관 편향 금지)**: 이 책은 폴 관측가만 본다 — 폴 사이의 고가/저가는 **관측되지
않는다**. 따라서 ``mfe_price`` 는 진짜 고점의 하한이고, 그것을 쓰는 트레일 스톱은 실제보다 **낮게**
잡힌다(= 더 늦게 청산 = 되돌림을 더 많이 먹음 = 보수 방향). US 스캔이 완료 일봉에서 동결한
ATR14·확정 스윙저가가 있으면 KR 과 같은 max-결합으로 fixed-R·Chandelier·구조 후보를 평가한다.
스탬프가 없는 구 후보/구 포지션은 기존 fixed-R 하나로 폴백한다. KR 의 장중 live swing-low 갱신은
US 분봉 소스가 아직 없어 흉내 내지 않고, US 구조 항은 **진입 시점 확정 일봉 스윙**만 소비한다.

원장: shared TradeEvent 계약으로 emit(콜백 주입 — 책은 I/O 를 모름·저널 라이터는 러너가 배선).
**순서는 persist → emit 이다**(:meth:`UsShadowBook._commit` — safety-auditor S2-1): 변이 메서드는
이벤트를 버퍼에 쌓고, 변이 경계가 닫힐 때 상태를 먼저 영속한 뒤 원장을 낸다. 그래서 크래시가
"원장에만 있는 청산"(재기동 재생 시 원장 수량 > 실제 포지션)을 만들 수 없다.
청산 leg 마다 EXIT_SIGNAL(사유·티어·수량) + FILL 을 남기고 마지막 leg 에서만 TRADE_CLOSED 를 낸다
(KR shadow_lifecycle.py:4407-4470 동형 — 조립기는 ENTRY_SNAPSHOT·TRADE_CLOSED 만 소비하므로
부분청산 leg 은 additive·구 리더 무회귀). 스톱 상향은 STOP_MOVED 로 각인한다.
필드명 ``*_krw`` = KR 명명 유산·값은 USD(Market enum 이 도메인 구분 — research §2).
"""
from __future__ import annotations

import math
import uuid
from collections.abc import Callable, Iterator, Mapping, Sequence
from contextlib import contextmanager
from dataclasses import dataclass, field, replace
from datetime import datetime
from pathlib import Path
from typing import Any

from stockbot.entry.us_entry_band import (
    DEFAULT_US_BAND_WAIT_GAP_ATR,
    INTENT_ABORT,
    INTENT_ENTER_BAND,
    INTENT_IMMEDIATE,
    INTENT_WAIT,
    INTENT_WATCH,
    US_BAND_ABORTED,
    US_BAND_IN_BAND,
    US_BAND_STATES,
    US_BAND_TRIGGERED,
    US_BAND_WATCH,
    US_WAIT_OFF,
    US_WAIT_POLICY_OFF,
    WB_LEVEL_GAP,
    UsBandAction,
    UsBandTransitionRecord,
    UsWaitPolicy,
    decide_band_advance,
    evaluate_setup_phase_guard,
    evaluate_wait_better,
    level_gap_eps_frac,
    score_level_gap,
    wait_policy_by_name,
)
from stockbot.markets.us.calendar.us_session import UsSessionPhase
from stockbot.markets.us.us_cost_model import UsCostModel, realized_costs_usd, realized_net_usd
from stockbot.portfolio.capital_accounting import NAV_BASIS_VERSION
from stockbot.position.models import (
    ManageContext,
    ManageParams,
    ManageResult,
    Position,
    PositionAction,
    PositionState,
)
from stockbot.position.position_manager import PositionManager
from stockbot.risk.portfolio_gates import gross_exposure_breached, portfolio_heat_breached
from stockbot.scenario.us_scenario import (
    UsScenario,
    fill_breaches_stop_atr_floor,
    realized_cost_r,
    realized_stop_atr,
)
from stockbot.shared.contracts.event_reasons import (
    EventReason,
    clean_facts,
    exit_event_reason,
    manage_event_reason,
    reason_stamp,
)
from stockbot.shared.contracts.trade_journal import (
    ClosedOutcome,
    EntrySnapshot,
    ExitReason,
    ExitTier,
    Market,
    RMultipleBasis,
    TradeEvent,
    TradeEventType,
    TradeFill,
    TradeSide,
)
from stockbot.shared.quant.trade_attribution import Excursions, compute_pnl_attribution
from stockbot.shared.utils.atomic_json import read_json_or_none, write_json
from stockbot.shared.utils.logging import get_logger
from stockbot.shared.utils.time_utils import market_trading_date, utc_now_iso
from stockbot.strategies.us_catalog import seed_sleeve, strategy_sleeve_revision

log = get_logger(__name__)

_EXCD_TO_MARKET = {"NAS": Market.NASDAQ, "NYS": Market.NYSE, "AMS": Market.AMEX}
# 체결 모델 revision — 코호트 키다(성과 표본을 어느 체결 규칙이 만들었는지). v3 승격 근거
# (safety-auditor L4): 8cd9a7b0 이 marketable-at-placement leg 의 체결가를 계획가 → 관측가로
# 바꿨는데(seen_above) revision 은 v2 그대로였다. 그러면 같은 v2 안에 "허구 계획가 체결"(구)과
# "관측가 체결"(신)이 섞이고, ``execution_condition`` 만으로는 구 표본의 LIMIT_TOUCH 가 진짜
# 관통이었는지 marketable 오분류였는지 사후에 가를 수 없다 — 표본 경계는 revision 이 긋는다.
_US_FILL_MODEL_REVISION = "us_last_touch_counterfactual.v3"

# 포지션 상태 — KR ``stockbot.position.models.PositionState`` 값 verbatim(영속 문자열·신조어 금지).
US_STATE_INITIAL_RISK = "initial_risk"
US_STATE_TP1_LOCKED = "tp1_locked"
US_STATE_RUNNER = "runner"



# ── 관리 판정 위임(KR ``PositionManager``) ↔ US 원장 어휘 ────────────────────────────
# ``PositionManager.manage`` 가 내는 reason 리터럴 전수를 US 집행 경로에 배정한다. 배정되지 않은
# reason 이 조용히 흘러가면 청산이 사라지거나 엉뚱한 사유로 원장에 박히므로, 전수성은
# ``tests/unit/test_us_shadow_book.py::TestManageDelegation`` 이 ``position_manager.py`` 의 리터럴을
# 직접 읽어 잠근다 — KR 이 새 reason 을 만들면 여기가 먼저 깨진다.

#: 전량청산 reason → (US 원장 사유, 체결 조건 라벨).
#: ``time_stop`` 은 현재 위임 경로로 도달하지 않는다(US 는 ``bars_held`` 를 주입하지 않는다 —
#: 보유 **세션** 축은 어댑터 뒤 폴백이 소유한다). 그래도 등록한다: KR ``exit_reason_map`` 이
#: 미배선 경로의 어휘를 미리 등록해 UNKNOWN 오분류를 막는 것과 같은 규율이다.
_MANAGE_FULL_EXIT_REASONS: dict[str, tuple[ExitReason, str]] = {
    "giveback": (ExitReason.GIVEBACK_EXIT, "MANAGE_MARKET_EXIT"),
    # KR ``exit_reason_map`` 과 **같은 어휘**(REVERSE_SIGNAL FINAL) — 같은 판정기가 낸 같은
    # 청산이 시장별로 다른 사유로 박히면 코호트가 둘로 갈린다.
    "reverse_signal": (ExitReason.REVERSE_SIGNAL, "MANAGE_MARKET_EXIT"),
    "time_stop": (ExitReason.TIME_STOP, "TIME_STOP_MARKET_EXIT"),
    # STR-16 보유 상한(거래일) 초과 — KR ``exit_reason_map`` 과 **같은 어휘**(HOLDING_LIMIT FINAL).
    "holding_limit": (ExitReason.HOLDING_LIMIT, "HOLDING_LIMIT_MARKET_EXIT"),
}

#: 부분청산 reason → (원장 tier, leg 키, 체결 조건 라벨). US 가 집행할 수 있는 부분청산은 TP
#: 사다리 2단뿐이고, 둘 다 resting limit SELL 이라 지정가로 보수 기록한다(:meth:`_partial_exit`).
_MANAGE_PARTIAL_LEGS: dict[str, tuple[ExitTier, str, str]] = {
    "tp1_partial_breakeven_stop": (ExitTier.TP1, "tp1", "TP1_LIMIT_FILL"),
    "tp2_partial_start_trail": (ExitTier.TP2, "tp2", "TP2_LIMIT_FILL"),
}

#: 스톱 관통 — 사유가 "스톱을 올린 주체"로 갈려(:meth:`UsShadowBook._stop_exit_reason`) 정적
#: 값이 없다. 어댑터 **앞단**(격자 1단)이 KR 과 같은 조건(``last <= stop``)으로 먼저 집행하므로
#: 위임 결과로는 도달하지 않지만, 도달해도 같은 분류기로 집행한다.
_MANAGE_STOP_HIT_REASON = "stop_hit"

#: 청산이 아닌 판정 — HOLD 3종 · 스톱 상향(SELL 없음) 3종 · US 에 집행 경로가 없는 제안 3종.
#: 제안 3종은 :func:`us_manage_params` 가 파라미터로 원천 차단하므로 실제로는 생성되지 않는다.
_MANAGE_NON_EXIT_REASONS: frozenset[str] = frozenset({
    "already_exited", "data_unreliable_hold", "hold",
    "breakeven_armed", "structure_lo_raise", "trail_raise",
    "pyramid_add", "pattern_strategy_remap",
})

#: KR 은 청산으로 내지만 US book 에 집행 leg 이 없는 reason. ``partial_risk_cut``(KR M-9)은
#: ``ManageParams.risk_cut_enabled`` 기본 off 이고 US 원장에 "리스크 축소 leg" 계약이 없다 —
#: 도달하면 없는 체결을 TAKE_PROFIT 으로 날조하지 않고 영수증만 남긴다.
_MANAGE_UNEXECUTABLE_REASONS: frozenset[str] = frozenset({"partial_risk_cut"})


def us_manage_params(base: ManageParams) -> ManageParams:
    """US shadow book 이 **집행할 수 있는** 관리 프로파일(주입값 SSOT — 러너·테스트 공용).

    KR 결정 격자를 그대로 쓰되, US book 에 집행 경로가 없는 제안 3종은 파라미터로 원천 차단한다
    (위임 결과가 unsupported 로 떨어지기를 기다리지 않는다):

      - ``pyramid_max_adds=0``          : US book 에 추가 매수 leg 을 체결할 경로가 없다
      - ``rescenario_enabled=False``    : 보유 중 패턴 재판정은 KR 일봉/분봉 스냅샷 계약이다
      - ``strategy_remap_enabled=False``: US 전략 id 는 KR ``strategy_spec`` 레지스트리에 없다

    나머지(giveback·reverse_signal·structure_lo raise·trail_defer·dynamic_tp)는 KR 기본 그대로다 —
    목표가 파리티이고, 입력이 없는 축은 스스로 미발화한다(ManageContext None-계약).
    """
    return replace(
        base,
        pyramid_max_adds=0,
        rescenario_enabled=False,
        strategy_remap_enabled=False,
    )


@dataclass(frozen=True)
class UsEntryRiskGate:
    """단일 장부(KR+US) 등록 게이트 입력 — 러너가 조립해 주입한다(책은 **판정만**).

    분모·노출은 전부 **KRW**다(``portfolio.capital_accounting.compose_shadow_nav_krw`` 산출).
    ``fx_rate`` 는 이 틱의 USD/KRW 로, 계획의 USD notional/risk 를 같은 축으로 올려 비교하는 데만
    쓴다. 임계 2종은 KR 과 **같은 env SSOT**(``risk.risk_engine.load_portfolio_risk_limits``).

    ``RiskEngine.evaluate`` 전 체인을 쓰지 않는 이유: spread·호가·거래량 등 US 섀도우에 생산자가
    없는 입력을 날조해야 하고, 그 날조가 hard-block 판정을 좌우한다. 그래서 포트폴리오 4축 중
    **등록 시점에 의미 있는 2축**(gross·heat)만 계획별로 보고, daily/DD/kill 은 틱 단위로 러너가
    한 번 판정한다(등록 전체 skip).
    """

    nav_krw: float
    committed_gross_krw: float
    committed_open_risk_krw: float
    fx_rate: float
    max_gross_exposure_pct: float
    portfolio_heat_limit_pct: float

    def __post_init__(self) -> None:
        # 분모·환율이 깨진 채로 오면 ``projected > cap`` 이 항상 False 가 되어 캡이 **침묵
        # 무력화**된다(RiskParams.__post_init__ 와 같은 fail-closed 철학). 조립 실패는 등록
        # 보류 사유이지 "캡 없음"이 아니므로 여기서 loud 하게 거부한다.
        if not math.isfinite(self.nav_krw) or self.nav_krw <= 0.0:
            raise ValueError(f"nav_krw must be finite > 0, got {self.nav_krw!r}")
        if not math.isfinite(self.fx_rate) or self.fx_rate <= 0.0:
            raise ValueError(f"fx_rate must be finite > 0, got {self.fx_rate!r}")

    def gross_breached(self, plan_notional_usd: float) -> float | None:
        """이 계획을 더했을 때의 projected gross(%) — cap 초과면 그 값, 아니면 None."""
        projected = (
            self.committed_gross_krw + plan_notional_usd * self.fx_rate
        ) / self.nav_krw * 100.0
        return projected if gross_exposure_breached(projected, self.max_gross_exposure_pct) else None

    def heat_breached(self, plan_risk_usd: float) -> float | None:
        """이 계획을 더했을 때의 projected 총-R heat(%) — cap 도달이면 그 값, 아니면 None."""
        projected = (
            self.committed_open_risk_krw + plan_risk_usd * self.fx_rate
        ) / self.nav_krw * 100.0
        return projected if portfolio_heat_breached(projected, self.portfolio_heat_limit_pct) else None


@dataclass(frozen=True)
class UsFillGateReject:
    """체결 게이트가 **실제 limit touch** 를 거절한 1건(진입 거부 원장의 typed 입력).

    구 코드는 이 사실을 ``UsTickReport.rejects`` 문자열과 러너 stdout 으로만 남겼다 — 로그가
    회전하면 "그날 몇 번 막았나"의 증거가 사라지고, 세션 감사는 문자열을 세는 수밖에 없었다
    (``live_session_audit._us_atr_fill_gate`` 의 구 구현). 사유·수치를 typed 로 돌려주면
    러너가 그대로 ``entry_deny.v1`` 원장(stage=``fill_gate``)에 옮긴다 — 문자열 파싱 0.

    ``metric``/``cap`` = 그 사유의 판정 축과 문턱(rung 불변식은 체결가·평단). 값이 없는 축은
    None 이고 0 으로 강등하지 않는다.
    """

    leg: UsPendingLeg
    reason: str
    fill_price: float
    observed_price: float
    metric: float | None = None
    cap: float | None = None


#: 체결 게이트 거절 사유 어휘(원장 ``reason`` — 로그 토큰과 **같은 문자열**이라 사후 대조가 된다).
FILL_GATE_RUNG_NOT_BELOW_AVERAGE = "fill_rejected_rung_not_below_average"
FILL_GATE_REALIZED_COST_R = "fill_rejected_realized_cost_r"
FILL_GATE_STOP_ATR_FLOOR = "fill_rejected_stop_atr_floor"

EmitFn = Callable[[TradeEvent], Any]
# symbol -> 외부 컨텍스트 counterfactual 스탬프(dict) 또는 None(honest 결측). G7 주입 계약.
ExternalContextStampFn = Callable[[str], dict[str, Any] | None]
# DK-18 S6-①: 밴드 전이 관측 배출 계약(KR ``transition_sink`` 동형 — 배치 1회 호출·trade-inert).
BandTransitionSink = Callable[[Sequence[UsBandTransitionRecord]], Any]
# SH-9.2⑥ US 대칭: 이벤트 창 would-block 스탬프 생산자(무인자 — 창은 심볼이 아니라 **시각** 함수다).
EventWindowStampFn = Callable[[], dict[str, Any] | None]


def _restore_float_or_none(raw: object) -> float | None:
    """유한 수치면 그 값, 아니면 ``None``(= 그 축은 아직 미확정 — 0 으로 강등하지 않는다)."""
    if isinstance(raw, bool) or not isinstance(raw, (int, float)):
        return None
    value = float(raw)
    return value if math.isfinite(value) else None


def _restore_int_or_none(raw: object) -> int | None:
    """정수 사실 복원. 부재·손상·bool 은 **미상(None)** — 0 으로 강등하지 않는다."""
    if isinstance(raw, bool) or not isinstance(raw, int):
        return None
    return raw


def _restore_str_tuple(raw: object) -> tuple[str, ...]:
    """문자열 목록 복원(부재·손상 = 빈 tuple = "소유한 것이 없다"). 빈 소유는 정직한 값이다 —
    소유 목록이 사라진 요청은 어떤 대상도 청산·폐기하지 않고 그 자리에서 완결된다(보수 방향)."""
    if not isinstance(raw, list):
        return ()
    return tuple(str(x) for x in raw if isinstance(x, str) and x)


def _restore_str_or_none(raw: object) -> str | None:
    """비어있지 않은 문자열이면 그 값, 아니면 ``None``."""
    return raw if isinstance(raw, str) and raw else None


def market_from_excd(excd: str | None) -> Market:
    return _EXCD_TO_MARKET.get(str(excd or "").upper(), Market.UNKNOWN)


@dataclass
class UsPendingLeg:
    """One resting BUY limit (사전 계획 사다리 leg)."""

    plan_id: str
    symbol: str
    strategy_id: str
    playbook: str
    leg_index: int          # 1 = 널널한 1차, 2 = 계획된 2차
    price: float
    qty: int
    plan_stop: float
    target: float
    time_stop_sessions: int
    trading_date: str       # 시나리오 유효 거래일(지나면 reap — 후보 파일 D-day 계약 동형)
    plan_target_qty: int = 0
    plan_total_risk_usd: float = 0.0
    approval_lineage: dict[str, object] = field(default_factory=dict)
    # G7: 등록(=계획 확정) tick 에 동결된 외부 컨텍스트 counterfactual 스탬프. 부재(생산자 미주입·
    # 번들 없음·판독 실패) = None — 빈 dict 를 날조하면 "봤는데 무의미"와 "볼 문서가 없었다"가
    # 구분 불가해진다. 영속 왕복 대상(구 book 파일엔 키가 없고 from_dict 가 기본 None 으로 복원).
    external_context: dict[str, object] | None = None
    # SH-9.2⑥ US 대칭(DK-19): 등록 tick 에 동결한 이벤트 창 would-block 스탬프(관측 전용·가중 0).
    # KR 형제 = ``stockbot.app.runtime.shadow_lifecycle.ShadowBook._event_window_stamp_or_none``
    # → provenance ``entry_meta["event_window"]``. 부재(생산자 미주입·브리핑 캐시 없음·판독 실패)
    # = None 이며 그 경우 ENTRY_SNAPSHOT 에 키 자체가 생기지 않는다(빈 dict 날조 금지 — 위
    # ``external_context`` 와 같은 규약). 영속 왕복 대상(구 book 파일엔 키가 없고 from_dict 가
    # 기본 None 으로 복원). **행동 변화 0**: 이 값은 체결·관리·청산 어느 분기도 읽지 않는다.
    event_window: dict[str, object] | None = None
    atr_at_entry: float | None = None
    swing_low_at_entry: float | None = None
    # SB-4 churn 수리(2026-09-03): 등록 후 관측가가 이 limit **위**에서 프린트된 적이 있는가.
    # False 인 채 touch 되면 이 limit 은 놓일 때부터 marketable(시장가가 이미 limit 아래)이었다는
    # 뜻 — 실체결은 limit 가(위쪽 허구가)가 아니라 관측가로 난다. True 면 위→아래 관통 = 진짜
    # resting touch 라 limit 가 체결이 정직하다. 영속 왕복 대상(구 book 은 False 복원 = 보수 방향).
    seen_above: bool = False
    # 계획 계층(us_scenario)이 각인한 "이 계획이 왜 이 모양인가" 스탬프와 계획 시점 왕복비용/
    # 총리스크. 여기까지 실어야 사후 성과 분석이 "단일 leg 강등"·"ATR 하한으로 넓어진 스톱"·
    # "비용이 R 의 몇 %였나"를 실현 결과와 대조할 수 있다(계산해놓고 버리면 원장에는 결과만 남고
    # 그 결과가 어떤 계획 형태에서 나왔는지가 사라진다). 영속 왕복 대상 — 구 book 파일엔 키가
    # 없고 from_dict 가 기본값(빈 tuple·None)으로 복원한다.
    plan_provenance: tuple[str, ...] = ()
    plan_cost_r: float | None = None
    # 계획이 커밋한 ATR 스톱 하한 배수(0.0 = 미적용 — ATR 결손·게이트 해제·thesis 무효화 시드).
    # 체결 계층이 env 현재값이 아니라 이 **동결값**을 재적용해야 ①계획·체결 게이트가 이원화되지
    # 않고 ②S01 갭 시드의 하한 면제(F5)가 체결 계층에서 조용히 되살아나지 않는다. 영속 왕복
    # 대상 — 구 book 파일엔 키가 없고 from_dict 가 기본 0.0(=미적용)으로 복원한다.
    plan_stop_atr_floor: float = 0.0
    # ── DK-18 S6-① 진입 밴드(즉시/대기/밴드/무효) ──────────────────────────────────
    # 계획 좌표(``UsScenario.band_*``)와 시드 선언을 leg 에 실어 재기동 왕복시킨다. 계획 전 leg 가
    # 같은 값을 들고 가므로(plan 단위 축) 어느 leg 이 먼저 평가돼도 판정이 같다. 구 book 파일은
    # 키가 없어 기본값으로 복원되고, band_* 가 None 이면 밴드 판정이 비활성(구 거동 = 즉시 touch
    # 체결)이라 승계가 정직하다.
    # ``band_worst`` 는 싣지 않는다 — 그 값은 정의상 leg1 지정가(``price``)라 별도 필드로 두면
    # 두 진실이 생긴다(계획 계약상의 선언은 ``UsScenario.band_worst``, 런타임 판정은 leg1.price).
    band_best: float | None = None
    #: 런타임 상태(us_entry_band.US_BAND_STATES). 등록 직후 = WATCH.
    band_state: str = US_BAND_WATCH
    #: 이 계획이 밴드 안에서 "더 좋은 자리"를 기다린 틱 수(상한 = 러너 env).
    band_wait_ticks: int = 0
    wait_policy: str = US_WAIT_POLICY_OFF
    entry_archetype: str = "pullback"
    invalidation_token: str | None = None
    invalidation_level: float | None = None
    invalidation_unsupported: tuple[str, ...] = ()
    trigger_intent: str = "LIMIT_TOUCH"

    def __post_init__(self) -> None:
        # JSON 왕복은 tuple 을 list 로 되돌린다 — 타입을 한 곳에서 정규화해 소비처가 두 표현을
        # 알 필요가 없게 한다("스탬프 없음" 표현도 항상 빈 tuple 하나로 유지).
        if not isinstance(self.plan_provenance, tuple):
            self.plan_provenance = tuple(self.plan_provenance or ())
        if not isinstance(self.invalidation_unsupported, tuple):
            self.invalidation_unsupported = tuple(self.invalidation_unsupported or ())
        if self.band_state not in US_BAND_STATES:
            # 손상/구버전 문자열을 조용히 통과시키면 판정이 상태 기반이라 분기가 통째로 미끄러진다.
            raise ValueError(f"unknown band_state {self.band_state!r}")

    def to_dict(self) -> dict[str, Any]:
        return dict(self.__dict__)

    @classmethod
    def from_dict(cls, d: dict[str, Any]) -> UsPendingLeg:
        return cls(**{k: d[k] for k in cls.__dataclass_fields__ if k in d})


@dataclass
class UsShadowPosition:
    """One open shadow long. stop 은 올리기만(불변식) — plan_stop 이 초기값."""

    trade_id: str
    symbol: str
    strategy_id: str
    playbook: str
    qty: int
    avg_price: float
    stop: float
    initial_stop: float
    target: float
    time_stop_sessions: int
    entry_trading_date: str
    entry_ts: str
    market: str = Market.UNKNOWN.value
    mfe_price: float = 0.0   # 보유 중 최고 관측가(MFE 근사 — 폴링 해상도)
    mae_price: float = 0.0   # 보유 중 최저 관측가
    last_price: float = 0.0            # 마지막 관측가(stale 강제청산의 mark — 날조 아닌 최종 실측)
    last_quote_trading_date: str = ""  # 마지막 관측 거래일(무시세 stale 판정 축 — 검수 F4)
    # 그 mark 를 **어느 세션에서** 봤는가(``UsSessionPhase`` 값 어휘: regular/pre/after/closed).
    # DK-18 S1 후속(codex 교차검수 S1): 장외 폴도 mark 를 갱신·영속하므로(on_quote step 3 유예
    # 분기) 그 값이 다음 REGULAR 틱의 stale 강제청산 **체결가**가 될 수 있었다 — 정규장에 존재한
    # 적 없는 가격이 원장에 들어가는 경로가 관리 격자 말고 하나 더 있었다는 뜻이다. 가격과 세션을
    # 함께 실어야 소비처가 "이 mark 를 체결가로 써도 되는가"를 판정할 수 있다. None = 미확인
    # (구 book 파일·phase 미제공 호출자) → 강제청산 불가(보수).
    last_price_phase: str | None = None
    entry_arrival_price: float | None = None
    entry_arrival_notional: float = 0.0
    entry_filled_qty: int = 0
    # **계획** R(진입 tick 동결 = plan_total_risk_usd / plan_target_qty · 사다리 전량 체결 가정).
    # 관리 좌표와 정산 R 은 이 값이 아니라 :meth:`per_share_risk` (실체결 평단 - 최초 스톱)를 쓴다
    # (quant 감사 A8 — 이중정의 제거). 여기 남는 이유 = ENTRY_SNAPSHOT 의 계획 R 각인과 정산
    # payload 의 예산-단위 병기(계획 대비 실체결 대조축).
    initial_risk_per_share: float | None = None
    target_qty: int | None = None
    approval_lineage: dict[str, object] = field(default_factory=dict)
    # G8 관리 사다리 상태·청산 leg 누적. 전부 additive default 라 구 book 파일(키 부재)은
    # from_dict 가 기본값으로 복원한다 = 재기동 시 "부분익절 이력 없는 INITIAL_RISK 포지션"으로
    # 정직하게 이어받는다(날조 복원 없음).
    state: str = US_STATE_INITIAL_RISK
    closed_qty_sum: int = 0               # 지금까지 청산한 총 수량(부분 + 최종)
    exit_notional_sum: float = 0.0        # 청산 체결가 x 수량 누적 → 최종 exit VWAP
    exit_arrival_notional_sum: float = 0.0  # 청산 관측가(arrival) x 수량 누적 → IS 잔차 센서
    realized_commission_usd_sum: float = 0.0  # leg 단위 계상(양측 수수료)
    realized_sell_fee_usd_sum: float = 0.0    # leg 단위 계상(SEC fee + TAF — cap 이 per-trade)
    realized_net_usd_sum: float = 0.0     # 이 trade 의 net 합(부분익절 포함)
    stop_move_seq: int = 0                # STOP_MOVED event_id 결정론 시퀀스
    # 계획 확정 시 완료 일봉에서 동결한 관리 축. 구 장부는 None으로 복원돼 fixed-R와 동일하다.
    atr_at_entry: float | None = None
    swing_low_at_entry: float | None = None
    runner_swing_low: float | None = None
    # 계획 계층 스탬프의 포지션 승계(UsPendingLeg 동형 주석). 첫 leg 체결 tick 에 동결되며 이후
    # 재계산하지 않는다 — 계획은 진입 전에 확정된 사실이라 보유 중 갱신 대상이 아니다.
    plan_provenance: tuple[str, ...] = ()
    plan_cost_r: float | None = None

    def __post_init__(self) -> None:
        if not isinstance(self.plan_provenance, tuple):
            self.plan_provenance = tuple(self.plan_provenance or ())

    def to_dict(self) -> dict[str, Any]:
        return dict(self.__dict__)

    @classmethod
    def from_dict(cls, d: dict[str, Any]) -> UsShadowPosition:
        return cls(**{k: d[k] for k in cls.__dataclass_fields__ if k in d})

    def per_share_risk(self) -> float:
        """R = 진입가 - 최초 스톱. KR ``Position`` 불변식 verbatim(models.py:397·484-494) —
        사다리 2차가 체결돼 평단이 내려가면 R 도 함께 줄고 TP 좌표가 재계산된다(KR 동형).
        비정상(<=0) 이면 사다리·트레일을 평가하지 않는다(honest no-op)."""
        return self.avg_price - self.initial_stop


@dataclass
class UsTickReport:
    """on_quote 1회의 관측 요약(러너 로그·테스트 판정용)."""

    fills: list[str] = field(default_factory=list)     # "SYM leg1@price" …
    # 청산 leg — 전량("SYM stop@price"·"SYM target@price"·"SYM time_stop@price")과
    # 부분익절("SYM tp1_partial<qty>@price"·"SYM tp2_partial<qty>@price")을 함께 싣는다.
    exits: list[str] = field(default_factory=list)
    # 걷어낸 미체결 leg — 계획 무효화(plan_invalidated)·상태 이탈(tp1_state_exit)·
    # 스톱 래칫(stop_ratchet_above_leg). 사유가 붙은 이유 = 셋은 성격이 다르다(thesis 사망 vs 계획대로 익절).
    reaped: list[str] = field(default_factory=list)
    # 발화하지 **않은** 판정의 사유 영수증(KR PositionManager._reject 동형·safety-auditor S3-10).
    # 축 2종: ①관리 — TP 좌표는 닿았으나 덜 수량이 1주 미만("SYM tp1 exit_qty_below_one")
    # ②진입 — 실현 cost/R 상한 미달로 체결하지 않은 leg("SYM leg1 fill_rejected_realized_cost_r
    # cost_r=… cap=…" · quant 감사 U-1). 조용한 무발화는 "기회가 없었다"와 구분되지 않는다 —
    # 러너 tick 요약이 카운트해 로그에 각인한다.
    rejects: list[str] = field(default_factory=list)
    # 위 ``rejects`` 중 **진입 체결 게이트** 축의 typed 사본(관리 축 영수증은 포함하지 않는다).
    # 러너가 durable ``entry_deny.v1``(stage=``fill_gate``)로 옮긴다 — 문자열은 사람이 읽는
    # tick 요약용이고, 측정·감사가 세는 것은 원장이다(로그 회전에 증거가 사라지던 결함의 수리).
    fill_gate_rejects: list[UsFillGateReject] = field(default_factory=list)
    # 정규장 limit touch가 kill/event hold 때문에 체결되지 않은 실제 armed 기회. 러너가 durable
    # entry_deny 원장으로 옮기며, 시간외 fills_disabled는 이 목록에 넣지 않는다.
    held_entries: list[UsPendingLeg] = field(default_factory=list)
    invalidated_symbols: set[str] = field(default_factory=set)
    # DK-18 S1: 정규장 밖 관측이라 관리 격자를 평가하지 않고 mark 만 갱신한 보유 심볼. 조용한
    # 무평가는 "관리할 것이 없었다"와 구분되지 않으므로 러너가 phase·mark 와 함께 로그로 각인한다.
    manage_deferred: list[str] = field(default_factory=list)
    # DK-18 S6-①: 이 틱에 밴드 상태기계가 낸 전이(즉시/대기/밴드/무효). 러너가 카운트해 요약에
    # 싣고, 전수는 주입된 sink(``us_band_transitions-<date>.jsonl``)가 소유한다.
    band_transitions: list[UsBandTransitionRecord] = field(default_factory=list)
    # "더 좋은 자리"를 기다리느라 이번 틱에 체결하지 **않은** 계획("SYM plan_id wait score=… ticks=…").
    # 조용한 무체결은 "기회가 없었다"와 구분되지 않는다(rejects 와 같은 영수증 규율).
    waits: list[str] = field(default_factory=list)


# 무시세 강제청산 유예 사유(typed — 로그 문자열 파싱 금지). 마지막 mark 가 장외/미확인이라
# 정규장 체결가로 쓸 수 없다는 뜻이며, 포지션은 사라지지 않고 다음 REGULAR 관측이 판정한다.
STALE_CLOSE_DEFERRED_NO_REGULAR_MARK = "stale_close_deferred_no_regular_mark"


@dataclass
class UsStaleCloseReport:
    """``force_close_stale`` 1회 결과 — 닫은 심볼과 **사유 있는 유예** 심볼을 분리해 돌려준다.

    유예를 조용히 삼키면 "stale 이 없었다"와 "stale 인데 쓸 수 있는 정규장 mark 가 없었다"가
    구분되지 않는다(러너가 tick 요약·로그로 각인한다).
    """

    closed: list[str] = field(default_factory=list)
    deferred: list[str] = field(default_factory=list)   # "SYM <reason>"


# ── OWN-9: 자본 기준 전환 정리 청산(대표님 승인 2026-09-16 "전부 청산 승인") ───────────────
#: 정리 청산을 미룬 사유(typed) — 마지막 mark 가 장외/미확인/지난 거래일이라 **오늘 정규장
#: 실시세**가 아니라는 뜻이다. 포지션은 사라지지 않고 다음 REGULAR 틱이 같은 기준으로 판정한다
#: (``force_close_stale`` 의 mark 규율과 동일 — 정규장에 없던 가격으로 청산하지 않는다).
NAV_BASIS_FLATTEN_DEFERRED_NO_FRESH_MARK = "nav_basis_flatten_deferred_no_fresh_regular_mark"
#: 폐기된 계획의 deny 원장 사유 어휘(기존 ``entry_deny.v1`` 재사용 — 새 원장 금지).
NAV_BASIS_FLATTEN_PLAN_DISCARDED = "nav_basis_migration_plan_discarded"
#: 정리 청산 체결가의 **출처**(원장 ``reason_facts.mark_basis``). 유예 상한을 넘겨 마지막 관측가로
#: 닫은 건이 정규장 실시세 청산과 같은 값으로 보이면 안 된다 — 사후 감사가 둘을 갈라야 한다.
NAV_BASIS_MARK_REGULAR_TICK = "regular_tick"
NAV_BASIS_MARK_STALE_LAST_OBSERVED = "stale_last_observed"


@dataclass
class UsNavBasisFlatten:
    """정리 청산 **요청** 상태(영속). 전 종목 청산이 끝날 때까지 재기동을 넘어 살아 있는다.

    왜 요청을 영속하는가: 마이그레이션은 load 시점에 발화하지만 그때의 ``last_price`` 는 세션 밖
    stale 일 수 있어 체결가로 쓸 수 없다(``force_close_stale`` 과 같은 근거). 따라서 "청산해야
    한다"는 사실만 그때 확정해 파일에 남기고, 실제 청산은 **다음 정규장 틱의 실시세**로 한다 —
    그 사이 재기동이 몇 번 일어나도 요청은 유실되지 않는다.

    ``legacy_gross_usd``·``from_basis`` 를 여기 동결하는 이유: 종목별 청산이 여러 틱에 걸치면
    gross 는 매 틱 줄어든다. 원장 사유 사실(``reason_facts``)에 "전환 시점 총 노출"을 실으려면
    **요청 시점 1회** 값이어야 한다(청산 진행 중 값을 쓰면 같은 사건이 종목마다 다른 수치를 갖는다).
    """

    from_basis: str | None          # 구 기준 스탬프(부재 = None, 날조 금지)
    to_basis: str | None            # 전환 후 기준(= NAV_BASIS_VERSION · 손상 복원은 None)
    legacy_gross_usd: float | None  # 요청 시점 gross 노출(보유 + 대기 leg)
    positions_at_request: int | None
    pending_at_request: int | None
    requested_at: str | None        # UTC ISO
    #: 이 요청이 **소유한 대상**(요청 시점 스냅샷). 이후에 등록된 계획·새로 생긴 포지션은 이
    #: 요청의 대상이 아니다 — 소유 범위를 스냅샷으로 고정해야 "정리 청산이 새 기준 계획까지
    #: 먹고 그 plan_id 를 그날 영구 소비한다"는 경로가 구조적으로 불가능해진다(safety S2-1).
    #: 진입 체결 차단도 이 범위로만 좁혀 다른 심볼의 정상 진입을 막지 않는다(safety S2-2).
    symbols_at_request: tuple[str, ...] = ()
    plan_ids_at_request: tuple[str, ...] = ()
    #: 진행 누계(여러 틱에 걸칠 수 있어 요청 안에서 센다 — 완결 에피소드의 분자다). 누계를
    #: ``realized_net_usd_total`` 차분으로 사후 계산하면 그 사이 난 다른 청산(스톱 관통 등)이
    #: 섞이므로, 이 청산 경로가 낸 net 만 여기 더한다. ``None`` = **미상**(손상 복원) — 그때는
    #: 세는 것을 멈춘다(0 부터 다시 세면 없는 사실을 만든다).
    closed_count: int | None = 0
    discarded_count: int | None = 0
    realized_net_usd: float | None = 0.0

    def to_dict(self) -> dict[str, Any]:
        return {
            "from_basis": self.from_basis,
            "to_basis": self.to_basis,
            "legacy_gross_usd": self.legacy_gross_usd,
            "positions_at_request": self.positions_at_request,
            "pending_at_request": self.pending_at_request,
            "requested_at": self.requested_at,
            "symbols_at_request": list(self.symbols_at_request),
            "plan_ids_at_request": list(self.plan_ids_at_request),
            "closed_count": self.closed_count,
            "discarded_count": self.discarded_count,
            "realized_net_usd": self.realized_net_usd,
        }

    @classmethod
    def from_dict(cls, d: Mapping[str, Any]) -> UsNavBasisFlatten:
        """관대 복원 — 수치가 손상돼도 **요청 자체는 살린다**(청산해야 한다는 사실이 본체다).

        손상·부재 필드는 **None(미상)** 으로 남긴다. 0 이나 현재 기준값으로 채우면 "전환 시점
        노출이 0 이었다"·"그때도 이 기준이었다" 같은 없는 사실이 원장·화면에 박힌다(원칙 D).
        :func:`clean_facts` 가 None 키를 버리므로 렌더러는 :data:`MISSING_FACT` 로 보여준다.
        """
        return cls(
            from_basis=_restore_str_or_none(d.get("from_basis")),
            to_basis=_restore_str_or_none(d.get("to_basis")),
            legacy_gross_usd=_restore_float_or_none(d.get("legacy_gross_usd")),
            positions_at_request=_restore_int_or_none(d.get("positions_at_request")),
            pending_at_request=_restore_int_or_none(d.get("pending_at_request")),
            requested_at=_restore_str_or_none(d.get("requested_at")),
            symbols_at_request=_restore_str_tuple(d.get("symbols_at_request")),
            plan_ids_at_request=_restore_str_tuple(d.get("plan_ids_at_request")),
            closed_count=_restore_int_or_none(d.get("closed_count")),
            discarded_count=_restore_int_or_none(d.get("discarded_count")),
            realized_net_usd=_restore_float_or_none(d.get("realized_net_usd")),
        )

    def owns_position(self, symbol: str) -> bool:
        """이 심볼의 **열린 포지션**이 이 요청의 청산 대상인가(요청 시점 스냅샷)."""
        return symbol in self.symbols_at_request

    def owns_plan(self, plan_id: str) -> bool:
        """이 계획이 이 요청의 폐기 대상인가(요청 시점 스냅샷)."""
        return plan_id in self.plan_ids_at_request

    def reason_facts(self) -> dict[str, Any]:
        """원장 각인용 사실(수량·체결가는 청산 leg 이 더한다)."""
        return {
            "from_basis": self.from_basis,
            "to_basis": self.to_basis,
            "legacy_gross_usd": self.legacy_gross_usd,
        }


@dataclass
class UsNavBasisFlattenReport:
    """``flatten_nav_basis`` 1회 결과. 유예·폐기를 조용히 삼키지 않는다(러너가 각인)."""

    closed: list[str] = field(default_factory=list)          # 전량 청산한 심볼
    deferred: list[str] = field(default_factory=list)        # "SYM <reason>"
    discarded: list[UsPendingLeg] = field(default_factory=list)   # 폐기한 대기 leg


class UsShadowBook:
    """pending/open/closed 상태 + touch-fill/manage + atomic 영속. I/O 는 경로/emit 주입."""

    def __init__(
        self,
        path: str | Path,
        *,
        manage_params: ManageParams,
        cost_model: UsCostModel | None = None,
        emit: EmitFn | None = None,
        external_context_stamp: ExternalContextStampFn | None = None,
        band_transition_sink: BandTransitionSink | None = None,
        event_window_stamp: EventWindowStampFn | None = None,
    ) -> None:
        from stockbot.shared.legacy_retirement import require_legacy_authority
        require_legacy_authority()
        self._path = Path(path)
        # 관리 판정 SSOT — KR 과 **같은 decider**. 시장 파라미터는 조립 루트가 주입한다(기본값
        # 없음: 조용한 기본이 들어오면 US 가 집행할 수 없는 제안[ADD/승격/재시나리오]이 켜진 채로
        # 돌아 관리 격자가 매 틱 unsupported 를 뱉는다 — :func:`us_manage_params` 로 만든다).
        self._manager = PositionManager(manage_params)
        self._cost = cost_model or UsCostModel()
        self._emit = emit or (lambda event: None)
        # DK-18 S6-①: 밴드 전이 관측 sink(주입점 — 책은 파일 경로를 모른다). KR 파리티 =
        # ``ScenarioQueueStore.advance_band(transition_sink=...)`` / observe_loop
        # ``_record_band_transitions``. 미주입 = inert(전이는 계속 report 로만 돌아간다).
        # 실패는 삼키지 않고 경고로 각인하되 틱을 죽이지 않는다(관측물 fail-soft).
        # G7: 외부 컨텍스트 counterfactual 스탬프 생산자(관측 전용·주입점 — emit 과 같은 관례).
        # us_trade 는 KR 코어(stockbot.app/trade.entry)를 import 할 수 없으므로(tests/unit/
        # test_us_layer_boundary.py) 이 책은 생산자를 **만들지 않고 받기만** 한다. 실제 SSOT =
        # stockbot.app.runtime.external_context_stamp.external_context_entry_stamp 이고,
        # 조립은 두 계층을 다 import 할 수 있는 합성 루트(stockbot/app/runner.py 의 US shadow
        # 스케줄러)가 소유한다. 미주입(기본) = 완전 inert(스탬프 키 자체가 생기지 않음).
        self._external_context_stamp = external_context_stamp
        self._band_transition_sink = band_transition_sink
        # SH-9.2⑥ US 대칭: 이벤트 창 스탬프 생산자(관측 전용·주입점). KR 은 ``observe_loop`` 가
        # ``event_window_entry_stamp(state_root, market=MARKET_KR)`` 를 주입한다 — US 는 러너가
        # ``stockbot.analysis.us_market_brief.us_event_window_stamp`` 를 주입한다(같은 커널
        # ``stockbot.market_data.event_windows`` · market="US"). 미주입 = 완전 inert(키 자체 없음).
        self._event_window_stamp = event_window_stamp
        self.pending: list[UsPendingLeg] = []
        self.positions: dict[str, UsShadowPosition] = {}   # symbol -> position (v1 단일 sleeve)
        self.realized_net_usd_total: float = 0.0
        # ── 단일 장부 게이트 회계(S2-B ②) — 재기동 후에도 daily/DD 가 이어진다 ──────────
        # KR ``shadow_lifecycle`` 의 ``equity`` 블록과 같은 역할이고, 다른 점은 **분모가 합산
        # NAV(KRW)** 라는 것뿐이다: 실현손익은 이 책의 통화(USD)로 누적하고, peak/anchor 는 러너가
        # 넘겨준 KR+US 합산 NAV(KRW)를 그대로 영속한다(환산 시점을 책이 다시 고르지 않는다).
        # None = 당일 실현 **미확인**(구 장부 승계 — :meth:`_roll_equity_day`).
        self.realized_net_usd_today: float | None = 0.0
        self.today_trading_date: str | None = None
        # HWM(누적 DD 분모)은 **구성분 쌍**으로 들고 있는다: 그때의 (KR 자본 KRW, US 자본 USD).
        # KRW 합계 하나만 남기면 관측 시점 환율이 그 값에 굳어, 매매 손익 0 이어도 환율이 내려간
        # 것만으로 DD 가 발화하고 peak 은 내려가지 않아 환율 회복 전까지 풀리지 않는다.
        self.peak_kr_krw: float | None = None
        self.peak_us_usd: float | None = None
        self.session_anchor_nav_krw: float | None = None  # 그 거래일 첫 관측 NAV(일손실 분모)
        self.anchor_trading_date: str | None = None
        # 그 **US 거래일** 첫 판독에서 동결한 KR 당일 실현(KRW). KR 항은 00:00 KST(= 미 정규장
        # 한가운데)에 롤하므로 라이브 판독을 쓰면 같은 세션 안에서 일손실 hold 가 자가 해제된다.
        self.kr_realized_today_krw_at_anchor: float | None = None
        # 자본-보존 축의 관측 에피소드 원장(KR ``ShadowBook.capital_halt_episodes`` 와 같은 어휘·
        # 같은 레코드 모양 ``{kind, value_pct, limit_pct, at}``, 상한 200). 현재 생산자는
        # :meth:`_load` 의 NAV 기준 마이그레이션 1종(``nav_basis_migrated``) — 기준이 바뀌어
        # 앵커·HWM 을 버릴 때 **무성 리셋이 되지 않도록** 그 사실을 파일에 남긴다.
        self.capital_halt_episodes: list[dict[str, Any]] = []
        # OWN-9 자본 기준 전환 정리 청산 요청(영속 · None = 요청 없음). 생산자 =
        # :meth:`_migrate_nav_basis`, 소비자 = :meth:`flatten_nav_basis`(러너 정규장 틱).
        self.nav_basis_flatten: UsNavBasisFlatten | None = None
        # SB-4 churn 수리(2026-09-03): 계획 소비 원장 — plan_id → 소비된 trading_date.
        # "계획 1회 실행"(KR KP-5b 파리티). 소비 경로는 2개다: ①첫 leg 체결(:meth:`on_quote`
        # step 2) ②plan_stop 관통 무효화 reap(step 1 · DK-18 S1). 어느 쪽이든 그 거래일에 같은
        # plan_id 가 재등록·재진입하지 못한다. 실사고(2026-09-02 PAA): 스톱아웃 → ~10초 뒤 같은
        # 계획 재진입이 5회 반복돼 -$754.66 churn — busy(pending+open) 검사만으로는 청산 직후와
        # 무효화 직후가 무방비였다. plan_id 가 날짜 스코프라 다음 거래일 새 계획은 영향 없다.
        self.consumed_plan_ids: dict[str, str] = {}
        # 원장 emit 버퍼 + 변이 경계(emit-after-persist — :meth:`_commit` docstring).
        self._pending_events: list[TradeEvent] = []
        self._txn_depth = 0
        self._dirty = False
        self._load()

    @property
    def path(self) -> Path:
        """영속 파일 경로. 러너의 동일 state-root 파생 컴포넌트 배선에만 사용한다."""
        return self._path

    @property
    def pending_basis_flatten(self) -> bool:
        """자본 기준 전환 정리 청산이 **아직 남아 있는가**(OWN-9).

        러너는 이 값으로 **신규 시나리오 등록 자체를 보류**한다(entry_holds
        ``nav_basis_flatten_pending``) — 등록이 정리 청산보다 앞서 도는 틱에 새 기준 계획이
        등록되고 그 계획이 폐기·영구 소비되던 경로의 수리다(safety S2-1).
        """
        from stockbot.shared.legacy_retirement import require_legacy_authority
        require_legacy_authority()
        return self.nav_basis_flatten is not None

    def _flatten_owns_symbol(self, symbol: str) -> bool:
        """이 심볼에 **정리 청산 대상**(열린 포지션 또는 폐기 예정 계획)이 남아 있는가.

        진입 체결 차단 범위의 단일 판정 지점이다 — 요청이 소유하지 않은 심볼은 여기서 False 라
        정상 체결된다(safety S2-2 전역 차단 제거).
        """
        request = self.nav_basis_flatten
        if request is None:
            return False
        if symbol in self.positions and request.owns_position(symbol):
            return True
        return any(
            p.symbol == symbol and request.owns_plan(p.plan_id) for p in self.pending
        )

    # ── 영속(crash-only — 매 변이 후 호출자는 persist) ─────────────────────────────
    def _load(self) -> None:
        try:
            doc = read_json_or_none(self._path)
        except (OSError, ValueError) as exc:
            # 손상 book = fail-loud 가 아니라 빈 book 재시작? — 아니다: shadow 라도 상태 유실은
            # 측정 오염이므로 살아있는 파일을 덮지 않게 raise(러너가 사람 개입 요구).
            raise RuntimeError(f"us_shadow_book 손상 — 수동 확인 필요: {exc}") from exc
        if doc is None:
            return
        self.pending = [UsPendingLeg.from_dict(d) for d in doc.get("pending", [])]
        self.positions = {
            sym: UsShadowPosition.from_dict(d)
            for sym, d in (doc.get("positions") or {}).items()
        }
        total = doc.get("realized_net_usd_total", 0.0)
        self.realized_net_usd_total = float(total) if isinstance(total, (int, float)) else 0.0
        consumed = doc.get("consumed_plan_ids")
        self.consumed_plan_ids = (
            {str(k): str(v) for k, v in consumed.items()} if isinstance(consumed, dict) else {}
        )
        # 구 book(키 부재) = 0/None 정직 복원(KR shadow_lifecycle 의 equity 복원과 동형 — 날조
        # 금지). peak/anchor 가 None 이면 그 축의 판정은 다음 NAV 관측에서 다시 선다.
        equity = doc.get("equity")
        equity = equity if isinstance(equity, dict) else {}
        self.today_trading_date = _restore_str_or_none(equity.get("today_trading_date"))
        # 날짜를 모르는 장부(equity 블록이 없던 구 파일)의 당일 실현은 **미확인**이다 — 0 으로
        # 복원하면 "오늘 실현 0"이라는 없는 사실이 daily 게이트 분자로 들어간다.
        self.realized_net_usd_today = (
            _restore_float_or_none(equity.get("realized_net_usd_today"))
            if self.today_trading_date is not None
            else None
        )
        episodes = equity.get("capital_halt_episodes")
        self.capital_halt_episodes = (
            [e for e in episodes if isinstance(e, dict)][-200:]
            if isinstance(episodes, list) else []
        )
        self.peak_kr_krw = _restore_float_or_none(equity.get("peak_kr_krw"))
        self.peak_us_usd = _restore_float_or_none(equity.get("peak_us_usd"))
        if self.peak_kr_krw is None or self.peak_us_usd is None:
            # 쌍이 반쪽이면(구 파일의 ``peak_nav_krw`` 단일 KRW 합계 포함) 그 peak 는 **재평가
            # 불가**다 — 어느 환율로 굳었는지 모르는 KRW 값이라 현재 환율로 다시 잴 수 없다.
            # 승계하면 환율 변동분이 영구 드로다운으로 남으므로 버리고, 다음 관측 NAV 에서 HWM 을
            # 다시 세운다(정직 복원 — 그 사이 DD 보호가 한 번 리셋되는 것은 명시된 대가).
            self.peak_kr_krw = self.peak_us_usd = None
        self.session_anchor_nav_krw = _restore_float_or_none(equity.get("session_anchor_nav_krw"))
        self.anchor_trading_date = _restore_str_or_none(equity.get("anchor_trading_date"))
        self.kr_realized_today_krw_at_anchor = _restore_float_or_none(
            equity.get("kr_realized_today_krw_at_anchor")
        )
        # OWN-9: 미완결 정리 청산 요청 승계(재기동 2회째도 남아 있으면 계속 시도한다). 마이그레이션
        # 판정보다 **먼저** 복원해야 한다 — 이미 스탬프가 찍힌 파일(= 마이그레이션 미발화)에서도
        # 지난 요청이 살아 있어야 한다(첫 틱이 장외였거나 일부 종목만 청산된 경우).
        flatten = doc.get("nav_basis_flatten")
        self.nav_basis_flatten = (
            UsNavBasisFlatten.from_dict(flatten) if isinstance(flatten, dict) else None
        )
        self._migrate_nav_basis(_restore_str_or_none(equity.get("nav_basis_version")))

    def _migrate_nav_basis(self, stamped: str | None) -> None:
        """영속된 앵커·HWM 이 **현재 NAV 기준**으로 잰 값인지 확인하고, 아니면 버린다.

        기준 종속 필드 = ``session_anchor_nav_krw``·``anchor_trading_date``·``peak_kr_krw``·
        ``peak_us_usd``·``kr_realized_today_krw_at_anchor`` (전부 "그때의 자본 정의로 잰 KRW/USD
        절대값"). 실현손익 누계·당일 실현·포지션은 기준과 무관한 사실이라 그대로 둔다.

        실사고 재현(2026-09-15 STR-2 전환): 구 기준(US 명목자본 100k USD)으로 굳은 앵커 1.53억이
        남은 채 새 기준(US 명목 없음 → NAV 1,750만원)이 뜨면 **같은 거래일이라 앵커가 롤하지
        않아** 일손실 -88% 가 즉시 산출된다(일손실 정지 + ``AUTO_KILL_ON_BREACH`` 자동 kill,
        peak 재평가로 누적 DD 88% 경고). ``schema_version`` 은 필드 모양만 담고 기준을 담지
        않으므로 이 스탬프가 유일한 판별자다.

        버릴 값이 실제로 있었을 때만 에피소드·경고를 남긴다(첫 가동·빈 장부는 조용히 통과).
        ``None`` 리셋 후 다음 :meth:`observe_nav` 관측이 새 기준으로 재시딩한다 — 그 사이 DD·
        일손실 보호가 한 번 리셋되는 것은 명시된 대가이고, 잘못된 기준으로 즉시 발화하는 것보다
        보수적이다(정지가 아니라 재측정).

        **보유·대기도 함께 정리한다(OWN-9 · 대표님 승인 2026-09-16 "전부 청산 승인")**: 앵커·HWM
        만 재시딩해도 구 기준(명목 100k USD)으로 사이징된 보유가 그대로 남아, 새 분모
        (NAV x 0.30 / FX ≈ $4.6k)의 gross 캡을 통째로 먹어 KR·US 신규 진입이 전면 정지된다. 그래서
        기준이 바뀐 순간의 보유 전량 + 대기 계획 전량에 정리 청산을 **요청**하고
        (:class:`UsNavBasisFlatten` 영속), 실제 청산은 :meth:`flatten_nav_basis` 가 다음 정규장
        틱의 실시세로 집행한다 — 여기서 즉시 닫지 않는 이유는 load 시점 ``last_price`` 가 세션 밖
        프린트일 수 있어 정규장에 존재한 적 없는 가격이 원장에 들어가기 때문이다.
        """
        if stamped == NAV_BASIS_VERSION:
            return
        self._request_nav_basis_flatten(stamped)
        dropped = {
            "session_anchor_nav_krw": self.session_anchor_nav_krw,
            "anchor_trading_date": self.anchor_trading_date,
            "peak_kr_krw": self.peak_kr_krw,
            "peak_us_usd": self.peak_us_usd,
            "kr_realized_today_krw_at_anchor": self.kr_realized_today_krw_at_anchor,
        }
        self.session_anchor_nav_krw = None
        self.anchor_trading_date = None
        self.peak_kr_krw = None
        self.peak_us_usd = None
        self.kr_realized_today_krw_at_anchor = None
        if all(value is None for value in dropped.values()):
            self._dirty = True      # 스탬프만 새로 찍는다(다음 커밋에 영속)
            return
        # 무성 리셋 금지 — 버린 값과 기준을 원장·로그 양쪽에 각인한다.
        self.capital_halt_episodes.append({
            "kind": "nav_basis_migrated",
            "value_pct": 0.0,
            "limit_pct": 0.0,
            "at": utc_now_iso(),
            "from_basis": stamped,
            "to_basis": NAV_BASIS_VERSION,
            "dropped": dropped,
            # OWN-9: 이 전환이 정리 청산까지 요청했는가(보유·대기가 0 이면 False = 요청 없음).
            "flatten_requested": self.nav_basis_flatten is not None,
            "positions": len(self.positions),
            "pending": len(self.pending),
        })
        del self.capital_halt_episodes[:-200]
        self._dirty = True
        log.warning(
            "us_shadow_nav_basis_migrated from=%s to=%s dropped=%s — 앵커·HWM 재시딩",
            stamped, NAV_BASIS_VERSION, dropped,
        )

    def _request_nav_basis_flatten(self, stamped: str | None) -> None:
        """기준 전환 시점의 보유·대기에 정리 청산을 요청한다(OWN-9 — 영속 · 집행은 다음 정규장 틱).

        청산할 것이 하나도 없으면(첫 가동·빈 장부) 요청하지 않는다 — 없는 사건의 완결 에피소드를
        남기지 않기 위해서다. 이미 요청이 살아 있으면(재기동 중 두 번째 전환) **덮지 않는다**:
        먼저 선 요청의 ``legacy_gross_usd`` 가 진짜 구 기준 노출이고, 지금 값은 이미 일부 청산된
        뒤의 잔량일 수 있다.
        """
        if self.nav_basis_flatten is not None or not (self.positions or self.pending):
            return
        self.nav_basis_flatten = UsNavBasisFlatten(
            from_basis=stamped,
            to_basis=NAV_BASIS_VERSION,
            legacy_gross_usd=self.gross_notional_usd(),
            positions_at_request=len(self.positions),
            pending_at_request=len(self.pending),
            requested_at=utc_now_iso(),
            # 소유 범위 동결(safety S2-1/S2-2) — 이후 등록된 계획·새 포지션은 이 요청의 대상이
            # 아니다. 시각 비교가 아니라 식별자 스냅샷을 쓰는 이유: leg 에는 등록 시각 필드가
            # 없고, 있더라도 "그때 있었나"를 식별자로 묻는 것이 파생 없는 1차 사실이다.
            symbols_at_request=tuple(sorted(self.positions)),
            plan_ids_at_request=tuple(sorted({p.plan_id for p in self.pending})),
        )
        self._dirty = True
        log.warning(
            "us_shadow_nav_basis_flatten_requested from=%s to=%s positions=%d pending=%d "
            "gross_usd=%.2f — 다음 정규장 틱 실시세로 전량 정리 청산",
            stamped, NAV_BASIS_VERSION, len(self.positions), len(self.pending),
            self.nav_basis_flatten.legacy_gross_usd,
        )

    def persist(self) -> None:
        from stockbot.shared.legacy_retirement import (
            require_legacy_authority_for_protective_write,
        )
        require_legacy_authority_for_protective_write()
        write_json(
            self._path,
            {
                # v2(2026-08-23) = G7/G8 필드 확장 반영: leg 의 ``external_context`` + 포지션의
                # 관리 사다리 상태 8종(state·closed_qty_sum·exit_notional_sum·
                # exit_arrival_notional_sum·realized_commission_usd_sum·realized_sell_fee_usd_sum·
                # realized_net_usd_sum·stop_move_seq). 판독은 계속 **관대**하다 — ``from_dict`` 가
                # 키 교집합만 취하므로 v1 문서(그 키들이 없는 구 book)는 기본값으로 복원된다
                # (부분익절 이력 없는 INITIAL_RISK 포지션 = 정직한 승계·날조 없음).
                "schema_version": "us_shadow_book.v2",
                "pending": [p.to_dict() for p in self.pending],
                "positions": {sym: p.to_dict() for sym, p in self.positions.items()},
                "realized_net_usd_total": self.realized_net_usd_total,
                # SB-4 churn 수리: 계획 소비 원장(재기동 후에도 같은 계획 재진입 차단 유지).
                "consumed_plan_ids": dict(self.consumed_plan_ids),
                # OWN-9: 미완결 자본 기준 정리 청산 요청(완결 시 None — 키는 남고 값이 사라진다).
                # 재기동을 넘어 살아 있어야 첫 틱이 장외였거나 일부 종목만 닫힌 경우가 이어진다.
                "nav_basis_flatten": (
                    self.nav_basis_flatten.to_dict()
                    if self.nav_basis_flatten is not None else None
                ),
                # S2-B ② 게이트 회계(구 파일엔 없던 additive 블록 — 판독은 관대).
                "equity": {
                    "realized_net_usd_total": self.realized_net_usd_total,
                    "realized_net_usd_today": self.realized_net_usd_today,
                    "today_trading_date": self.today_trading_date,
                    # HWM 은 구성분 쌍으로 영속한다(구 키 ``peak_nav_krw`` 폐기 — 판독 시 버린다).
                    "peak_kr_krw": self.peak_kr_krw,
                    "peak_us_usd": self.peak_us_usd,
                    "session_anchor_nav_krw": self.session_anchor_nav_krw,
                    "anchor_trading_date": self.anchor_trading_date,
                    "kr_realized_today_krw_at_anchor": self.kr_realized_today_krw_at_anchor,
                    # 위 앵커·HWM 이 **어떤 자본 정의로 잰 값인가**. 부재/불일치 복원은
                    # :meth:`_migrate_nav_basis` 가 그 값들을 버리고 재시딩한다.
                    "nav_basis_version": NAV_BASIS_VERSION,
                    "capital_halt_episodes": list(self.capital_halt_episodes),
                },
            },
        )

    # ── 변이 경계: 상태를 durable 로 확정한 **뒤에** 원장을 낸다(emit-after-persist) ─────
    #
    # safety-auditor S2-1(2026-08-23) 재현: 사다리 부분익절이 EXIT_SIGNAL/FILL 을 먼저 emit 하고
    # 영속은 tick 말 1회였다 → 그 사이 크래시면 원장엔 청산 leg 이 남고 book 파일엔 청산 전 수량이
    # 남아, 재기동 후 같은 leg 이 다시 나가 **원장 수량(14주) > 실제 포지션(10주)** 이 된다(성과
    # reader 가 없는 거래를 계상). 여기서 순서를 뒤집어 그 역전을 구조로 막는다:
    #
    #   ① 변이 메서드는 이벤트를 :meth:`_record` 로 버퍼에만 쌓고
    #   ② 경계(:meth:`_transaction`)가 닫힐 때 ``persist()`` 를 먼저 하고
    #   ③ 성공했을 때만 버퍼를 emit 한다(persist 실패 = emit 금지 + 다음 커밋에 재시도).
    #
    # 남는 실패 모양은 "상태는 durable, 원장 일부 누락"뿐이다 — 없는 체결을 원장이 주장하는 쪽보다
    # 항상 보수적이고, 저널 writer 는 event_id 로 idempotent 라 재시도가 중복을 만들지 않는다.
    def _record(self, event: TradeEvent) -> None:
        self._pending_events.append(event)
        self._dirty = True

    @contextmanager
    def _transaction(self) -> Iterator[None]:
        """변이 경계(재진입 안전 — 중첩 호출은 최상위 경계 하나만 커밋한다)."""
        self._txn_depth += 1
        try:
            yield
        finally:
            self._txn_depth -= 1
            if self._txn_depth == 0:
                self._commit()

    def _commit(self) -> None:
        events = self._pending_events
        if not self._dirty and not events:
            return
        self._pending_events = []
        try:
            self.persist()
        except Exception:
            self._pending_events = events + self._pending_events  # 원장 emit 금지 · 다음 틱 재시도
            raise
        self._dirty = False
        try:
            while events:
                self._emit(events[0])
                events.pop(0)
        finally:
            if events:  # emit sink 실패 — 남은 사건은 버퍼에 되돌려 순서를 보존한다
                self._pending_events = events + self._pending_events

    # ── 포트폴리오-레벨 노출 집계(검수 F1 — plan 간 거버너) ─────────────────────────
    def gross_notional_usd(self) -> float:
        """열린 포지션 + 대기 사다리의 잠재 총 노출(계획 전량 체결 가정 — 보수 집계)."""
        open_notional = sum(p.qty * p.avg_price for p in self.positions.values())
        pending_notional = sum(p.qty * p.price for p in self.pending)
        return open_notional + pending_notional

    def aggregate_open_risk_usd(self) -> float:
        """열린 포지션 + 대기 사다리의 총 at-risk(계획 전량 체결 가정) — **KR heat 규약**.

        보유분은 **진입 시점에 동결된** 1R(``per_share_risk`` = 평단 - 최초 스톱)으로 센다. 현재
        스톱(``avg_price - stop``)으로 재면 스톱을 올릴수록 heat 분모가 0 으로 수렴해, 같은
        포트폴리오가 KR 게이트(``shadow_lifecycle._open_risk_committed_krw`` = 진입 동결
        ``per_share_risk``)보다 더 많은 신규 등록을 허용한다 — 단일 장부 한 판정식이 시장마다
        다른 뜻이 되는 자리였다. 대기 leg 은 아직 진입 전이라 계획 스톱 기준 그대로다.
        """
        from stockbot.shared.legacy_retirement import require_legacy_authority
        require_legacy_authority()
        open_risk = sum(
            p.qty * max(0.0, p.per_share_risk()) for p in self.positions.values()
        )
        pending_risk = sum(p.qty * max(0.0, p.price - p.plan_stop) for p in self.pending)
        return open_risk + pending_risk

    # ── G7 외부 컨텍스트 스탬프(관측 전용·fail-soft) ────────────────────────────────
    def _external_context_stamp_or_none(self, symbol: str) -> dict[str, Any] | None:
        """주입된 스탬프 생산자 호출(미주입 = ``None``). 어떤 예외도 등록 흐름으로 새지 않는다.

        스탬프는 관측물이다 — 산출 실패가 계획 등록을 취소하면 그 자체가 거동 변경이므로 fail-soft
        (honest 경고 + 스탬프 생략)로 잠근다. KR 형제 =
        ``trade.infra.runtime.shadow_lifecycle.ShadowBook._external_context_stamp_or_none``.
        """
        if self._external_context_stamp is None:
            return None
        try:
            return self._external_context_stamp(symbol)
        except Exception as exc:  # 관측물 1건이 shadow 계획을 죽이지 않는다
            log.warning(
                "us_shadow_external_context_stamp_failed symbol=%s error=%s",
                symbol, repr(exc)[:200],
            )
            return None

    def _event_window_stamp_or_none(self) -> dict[str, Any] | None:
        """주입된 이벤트 창 스탬프 생산자 호출(미주입 = ``None``). fail-soft 계약은 외부 컨텍스트와
        동일 — 관측물 1건의 산출 실패가 계획 등록을 취소하면 그 자체가 거동 변경이다.
        KR 형제 = ``shadow_lifecycle.ShadowBook._event_window_stamp_or_none``."""
        if self._event_window_stamp is None:
            return None
        try:
            return self._event_window_stamp()
        except Exception as exc:  # 관측물 1건이 shadow 계획을 죽이지 않는다
            log.warning("us_shadow_event_window_stamp_failed error=%s", repr(exc)[:200])
            return None

    # ── 시나리오 등록(중복 방지 + 포트폴리오 거버너) ─────────────────────────────────
    def register_scenarios(
        self,
        scenarios: list[UsScenario],
        *,
        gate: UsEntryRiskGate | None = None,
        approval_lineage_by_symbol: dict[str, dict[str, object]] | None = None,
    ) -> int:
        """새 시나리오의 PENDING legs 등록. skip 사유 = ①같은 심볼 busy(심볼당 한 계획)
        ②이미 소비된 계획 ③**단일 장부 거버너**: 등록 후 합산 gross 노출 / 총-R heat 가 KR 과
        같은 임계를 넘으면 등록하지 않는다.

        거버너 분모는 :class:`UsEntryRiskGate` 가 들고 오는 **KR+US 합산 NAV(KRW)** 이고 임계는
        KR 진입 게이트와 **같은 env SSOT** 다. US 명목자본만 분모로 쓰면 KR 장부가 이미 쓰고 있는
        자본이 보이지 않아 같은 자본을 두 번 배정하게 된다.

        ``gate=None`` = 거버너 inert(호출자가 분모를 조립하지 못한 경우 — 러너는 그때 등록 자체를
        skip 하므로 이 경로는 테스트/도구 전용이다)."""
        from stockbot.shared.legacy_retirement import require_legacy_authority
        require_legacy_authority()
        added = 0
        event_window: dict[str, Any] | None = None
        window_resolved = False
        busy = {p.symbol for p in self.pending} | set(self.positions)
        # 틱 시작 시점의 US 약정(USD) — gate.committed_*_krw 가 이미 담고 있는 값이라 이중계상
        # 하지 않고, 이 루프가 **추가로** 등록한 몫만 projected 에 더한다.
        gate_gross_at_entry = self.gross_notional_usd()
        gate_risk_at_entry = self.aggregate_open_risk_usd()
        for sc in scenarios:
            if sc.symbol in busy:
                continue
            # SB-4 churn 수리: 이미 소비된 계획(첫 leg 체결 또는 plan_stop 관통 무효화 — DK-18 S1)
            # 은 재등록 금지 = "계획 1회 실행". busy 만으로는 청산 직후·무효화 직후 같은 계획이
            # ~10초 만에 재등록·재진입했다(2026-09-02 PAA 5회 churn).
            if sc.plan.plan_id in self.consumed_plan_ids:
                log.info("register skip (plan consumed) %s %s", sc.symbol, sc.plan.plan_id)
                continue
            plan_notional = sum(leg.qty * leg.trigger_price for leg in sc.plan.legs)
            plan_risk = sum(
                leg.qty * (leg.trigger_price - sc.plan.plan_stop) for leg in sc.plan.legs
            )
            if gate is not None:
                # 이 틱에 **이미 등록된** 계획도 분모에 들어가야 한다(한 틱에 N 개를 몰아 등록해
                # 캡을 우회하는 경로 차단). gate 의 committed 값은 틱 시작 시점이므로 이 책이
                # 그 뒤로 늘린 만큼을 여기서 더해 projected 를 만든다.
                added_gross = self.gross_notional_usd() - gate_gross_at_entry
                added_risk = self.aggregate_open_risk_usd() - gate_risk_at_entry
                breached = gate.gross_breached(added_gross + plan_notional)
                if breached is not None:
                    log.info(
                        "register skip (gross cap) %s projected=%.1f%% max=%.1f%%",
                        sc.symbol, breached, gate.max_gross_exposure_pct,
                    )
                    continue
                breached = gate.heat_breached(added_risk + plan_risk)
                if breached is not None:
                    log.info(
                        "register skip (portfolio heat) %s projected=%.2f%% max=%.2f%%",
                        sc.symbol, breached, gate.portfolio_heat_limit_pct,
                    )
                    continue
            # G7 스탬프 동결 지점 = **계획이 확정되는 이 한 곳**(KR ShadowBook._provenance 동형).
            # 사다리 leg 전수가 같은 계획의 같은 결정 tick 값을 들고 가므로 경로별 누락이 구조적으로
            # 불가능하고, 체결 tick 마다 문서를 다시 읽지 않는다(look-ahead-safe · 폴링 비용 0).
            stamp = self._external_context_stamp_or_none(sc.symbol)
            # 이벤트 창도 **같은 동결 지점**을 쓴다(계획 확정 tick 1회 — 창은 시각 함수라 체결
            # tick 에 다시 읽으면 "결정 시각의 창"이 아니라 "체결 시각의 창"이 된다). 외부
            # 컨텍스트와 달리 심볼 인자가 없으므로 이 호출 1회분을 재사용한다: 같은 등록 배치의
            # 계획들은 **같은 결정 시각**을 공유해야 하고(심볼마다 다른 창이 붙으면 그건 판정
            # 시각이 흩어진 것이다), 등록이 0 건인 틱에서는 판독조차 하지 않는다(lazy).
            if not window_resolved:
                event_window = self._event_window_stamp_or_none()
                window_resolved = True
            for leg in sc.plan.legs:
                self.pending.append(
                    UsPendingLeg(
                        plan_id=sc.plan.plan_id,
                        symbol=sc.symbol,
                        strategy_id=sc.strategy_id,
                        playbook=sc.playbook,
                        leg_index=leg.tranche_id,
                        price=leg.trigger_price,
                        qty=leg.qty,
                        plan_stop=sc.plan.plan_stop,
                        target=sc.target,
                        time_stop_sessions=sc.time_stop_sessions,
                        trading_date=sc.trading_date,
                        plan_target_qty=sc.plan.total_qty(),
                        plan_total_risk_usd=sc.plan.total_risk_krw(),
                        approval_lineage=dict(
                            (approval_lineage_by_symbol or {}).get(sc.symbol, {})
                        ),
                        # 빈 dict(rogue 생산자)도 None 으로 정규화 — 영속·emit 양쪽에서
                        # "스탬프 없음" 표현을 하나로 유지한다.
                        external_context=dict(stamp) if stamp else None,
                        # 빈 dict(rogue 생산자) → None 정규화(external_context 와 같은 규약).
                        event_window=dict(event_window) if event_window else None,
                        atr_at_entry=sc.atr_at_entry,
                        swing_low_at_entry=sc.swing_low_at_entry,
                        # 계획 계층 스탬프 전달(계산 후 폐기 금지) — 사다리 전 leg 가 같은 계획의
                        # 같은 값을 들고 가므로 어느 leg 이 먼저 체결돼도 포지션 각인이 동일하다.
                        plan_provenance=tuple(sc.provenance),
                        plan_cost_r=sc.cost_r,
                        plan_stop_atr_floor=sc.stop_atr_floor,
                        # DK-18 S6-①: 밴드 좌표·시드 선언은 **계획 단위**라 leg 전수에 같은 값을
                        # 싣는다(leg 별 파생 0 — 어느 leg 이 먼저 평가돼도 판정이 동일).
                        band_best=sc.band_best,
                        wait_policy=sc.wait_policy,
                        entry_archetype=sc.entry_archetype,
                        invalidation_token=sc.invalidation_token,
                        invalidation_level=sc.invalidation_level,
                        invalidation_unsupported=tuple(sc.invalidation_unsupported),
                        trigger_intent=sc.trigger_intent,
                    )
                )
            busy.add(sc.symbol)
            added += 1
        return added

    # ── 세션 경계 정리: 지난 거래일의 pending 은 reap(후보 D-day 유효 계약) ────────────
    def reap_expired_pending(self, current_trading_date: str) -> list[str]:
        from stockbot.shared.legacy_retirement import require_legacy_authority
        require_legacy_authority()
        reaped = [p.symbol for p in self.pending if p.trading_date != current_trading_date]
        if reaped:
            self.pending = [
                p for p in self.pending if p.trading_date == current_trading_date
            ]
        # 소비 원장도 같은 D-day 계약으로 정리 — plan_id 가 날짜 스코프라 지난 날 항목은 더 이상
        # 등록 후보와 충돌하지 않는다(무한 성장 방지·현재 거래일 항목만 유지).
        stale_consumed = [
            pid for pid, d in self.consumed_plan_ids.items() if d != current_trading_date
        ]
        for pid in stale_consumed:
            del self.consumed_plan_ids[pid]
        if stale_consumed:
            self._dirty = True
        self._roll_equity_day(current_trading_date)
        return sorted(set(reaped))

    def _roll_equity_day(self, current_trading_date: str) -> None:
        """US 거래일이 바뀌면 당일 실현손익과 일손실 앵커를 리셋한다(KR ``_rotate_partition`` 동형).

        여기(세션 경계 정리)에 두는 이유 = 러너가 **매 틱** 부르는 유일한 D-day 경계라 어떤 경로도
        롤을 건너뛸 수 없다. peak(HWM)는 날짜 축이 아니므로 리셋하지 않는다(누적 DD 는 여러 날에
        걸친 자본 손실을 보는 축이다)."""
        if self.today_trading_date == current_trading_date:
            return
        # 구 장부 승계(equity 블록 부재 = 날짜·당일 실현 둘 다 미확인)에서는 0 으로 밀지 않는다:
        # 그 0 은 "오늘 실현 0"을 주장하는데 실제로는 이 프로세스가 오늘 이전 실현을 못 본 것이다.
        # 미확인으로 두면 러너의 ``daily_pnl_pct=None`` 경로가 그날 daily 판정을 skip 한다(0 강등
        # 금지). 다음 거래일 롤부터는 직전 날짜를 아는 상태라 정상 0 으로 시작한다. 파일이 아예
        # 없는 첫 가동(날짜 None · 실현 0.0)은 미확인이 아니라 진짜 0 이므로 그대로 0 을 유지한다.
        rolled_today = (
            None
            if self.today_trading_date is None and self.realized_net_usd_today is None
            else 0.0
        )
        if self.realized_net_usd_today != rolled_today or self.session_anchor_nav_krw is not None:
            self._dirty = True
        self.today_trading_date = current_trading_date
        self.realized_net_usd_today = rolled_today
        self.session_anchor_nav_krw = None   # 새 날 → 다음 NAV 관측이 앵커를 다시 동결
        self.anchor_trading_date = None
        self.kr_realized_today_krw_at_anchor = None   # 새 US 거래일 → KR 당일항도 다시 동결

    def _peak_restated_krw(self, fx_rate: float) -> float | None:
        """HWM 을 **현재 환율로 재평가**한 KRW 값. 구성분이 없으면 ``None``(판정 불가)."""
        if self.peak_kr_krw is None or self.peak_us_usd is None:
            return None
        return self.peak_kr_krw + self.peak_us_usd * fx_rate

    def observe_nav(
        self,
        nav_krw: float,
        *,
        trading_date: str,
        kr_equity_krw: float,
        us_equity_usd: float,
        fx_rate: float,
    ) -> tuple[float | None, float | None]:
        """합산 NAV(KRW) 1회 관측 → ``(일손실 앵커, 현재 환율로 재평가한 peak)``. 영속은 다음 커밋.

        앵커 = 그 거래일 **첫 유효 관측**에서 동결(KR R3-s2 L1 동형 — 장중 손익이 분모를 흔들면
        같은 손실이 시각에 따라 다른 %가 된다). peak = 단조 상승 HWM(KR R4-b 검수 ④ 동형 — 미실현
        고점을 반영해야 give-back 구간에서 live 보다 느슨해지지 않는다).

        peak 은 KRW 합계가 아니라 그때의 **구성분 쌍**(``kr_equity_krw``·``us_equity_usd``)으로
        저장하고, 비교·판정은 둘 다 **판정 시점 환율**로 환산해서 한다. 합계만 남기면 관측 시점
        환율이 그 값에 굳어 매매 손익 0 인데도 환율 하락만으로 누적 DD 가 발화했다(그리고 peak 은
        내려가지 않으므로 환율이 회복될 때까지 US 신규 진입이 잠겼다).

        NAV 가 비유한/<=0 이면 **아무것도 갱신하지 않고** 현재 값을 그대로 돌려준다(날조 금지 —
        판정 불가는 호출측이 ``None`` 으로 읽는다).
        """
        from stockbot.shared.legacy_retirement import require_legacy_authority
        require_legacy_authority()
        peak_restated = self._peak_restated_krw(fx_rate)
        if math.isfinite(nav_krw) and nav_krw > 0.0:
            if self.session_anchor_nav_krw is None:
                self.session_anchor_nav_krw = nav_krw
                self.anchor_trading_date = trading_date
                self._dirty = True
            if peak_restated is None or nav_krw > peak_restated:
                self.peak_kr_krw, self.peak_us_usd = kr_equity_krw, us_equity_usd
                peak_restated = self._peak_restated_krw(fx_rate)
                self._dirty = True
        return self.session_anchor_nav_krw, peak_restated

    def freeze_kr_realized_today(self, kr_realized_today_krw: float | None) -> float | None:
        """그 **US 거래일** 첫 판독값으로 KR 당일 실현을 동결해 돌려준다(이후 불변).

        KR 체결은 미 세션이 열리기 전(09:00~15:30 KST)에 확정되는데 KR 장부의 당일항은 00:00 KST
        (= 미 정규장 한가운데)에 0 으로 롤한다. 라이브 판독을 쓰면 포지션·손익 변화 없이 같은 US
        세션 안에서 일손실 hold 가 스스로 풀린다. 동결 대상은 **확정된 실현손익**뿐이고 KR 미실현은
        계속 라이브로 재판독한다. 롤은 :meth:`_roll_equity_day`(US 거래일 축) 가 소유한다.

        ``None`` 입력(= KR 항 미확인)은 동결하지 않는다 — 없는 사실을 0 으로 굳히지 않는다.
        """
        from stockbot.shared.legacy_retirement import require_legacy_authority
        require_legacy_authority()
        if self.kr_realized_today_krw_at_anchor is None and kr_realized_today_krw is not None:
            self.kr_realized_today_krw_at_anchor = kr_realized_today_krw
            self._dirty = True
        return self.kr_realized_today_krw_at_anchor

    # ── stale 포지션 강제청산(검수 F4 — 거래정지/상폐 심볼이 손실을 영원히 미실현하는
    #    생존편향 sink 차단): N 세션 무시세 → 마지막 실측가로 강제청산·DATA_STALE 태깅 ──────
    def force_close_stale(
        self,
        *,
        current_trading_date: str,
        sessions_since_fn: Callable[[str, str], int],
        max_stale_sessions: int,
        now_iso: str,
    ) -> UsStaleCloseReport:
        """N 세션 무시세 포지션을 **정규장 관측 mark** 로만 강제청산한다.

        체결가 진실성(DK-18 S1 후속·codex 교차검수 S1): 장외 폴도 ``last_price`` 를 갱신·영속
        하므로 마지막 mark 가 시간외 프린트일 수 있다. 그 값으로 청산하면 정규장에 존재한 적
        없는 가격이 원장에 남는다(실사고 형태와 동일 — 관리 격자만 세션으로 막고 이 경로는
        열려 있었다). 따라서 mark 가 정규장 관측이 아니거나(``last_price_phase`` != regular)
        **미확인**(None — 구 book 파일)이면 청산하지 않고 사유와 함께 유예한다: 포지션은
        사라지지 않고 다음 REGULAR 관측이 같은 기준으로 판정한다(생존편향 sink 는 유예 기간
        만큼 늦춰질 뿐 열리지 않으며, 유예는 요약·로그로 보인다).

        ``last_price`` 가 0 인 포지션(진입 후 무관측)의 폴백 ``avg_price`` 는 정규장 체결가다 —
        진입 fill 자체가 REGULAR 에서만 일어나므로(fills ⊂ manage 창) 이 폴백은 규칙과 정합한다.
        """
        from stockbot.shared.legacy_retirement import require_legacy_authority
        require_legacy_authority()
        report = UsStaleCloseReport()
        with self._transaction():   # 강제청산도 원장을 내므로 같은 emit-after-persist 경계
            for pos in list(self.positions.values()):
                anchor = pos.last_quote_trading_date or pos.entry_trading_date
                if sessions_since_fn(anchor, current_trading_date) < max_stale_sessions:
                    continue
                if (
                    pos.last_price > 0
                    and pos.last_price_phase != UsSessionPhase.REGULAR.value
                ):
                    log.warning(
                        "us_shadow %s symbol=%s mark=%.4f phase=%s asof=%s",
                        STALE_CLOSE_DEFERRED_NO_REGULAR_MARK, pos.symbol, pos.last_price,
                        pos.last_price_phase or "unknown",
                        pos.last_quote_trading_date or pos.entry_trading_date,
                    )
                    report.deferred.append(
                        f"{pos.symbol} {STALE_CLOSE_DEFERRED_NO_REGULAR_MARK}"
                    )
                    continue
                mark = pos.last_price if pos.last_price > 0 else pos.avg_price
                self._close(
                    pos,
                    arrival_price=mark,
                    reason=ExitReason.DATA_STALE_FORCED_EXIT,
                    now_iso=now_iso,
                    market_exit=True,
                    execution_condition="STALE_FORCED_MARKET_EXIT",
                )
                report.closed.append(pos.symbol)
        return report

    # ── OWN-9: 자본 기준 전환 정리 청산(대표님 승인 2026-09-16) ─────────────────────────
    def flatten_nav_basis(
        self,
        *,
        current_trading_date: str,
        now_iso: str,
        sessions_since_fn: Callable[[str, str], int],
        max_stale_sessions: int,
    ) -> UsNavBasisFlattenReport:
        """미완결 정리 청산 요청을 **이 틱의 정규장 실시세**로 집행한다(요청 없으면 no-op).

        왜 여기서 집행하나: 요청은 :meth:`_migrate_nav_basis` 가 load 시점에 세우지만, 그 시점
        ``last_price`` 는 세션 밖 프린트일 수 있어 체결가로 쓸 수 없다. 러너가 이 틱의 시세 폴을
        끝낸 **정규장** 구간에서 호출하므로 ``last_price`` 는 방금 갱신된 오늘 정규장 관측가다
        (``force_close_stale`` 이 같은 지점·같은 mark 규율로 도는 것과 동형).

        **대상은 요청 시점 스냅샷이 소유한 것만**(safety S2-1/S2-2): 요청 후에 생긴 포지션·계획은
        새 기준으로 사이징된 것이라 이 청산의 대상이 아니다. 러너가 미완결 동안 등록 자체를
        보류하므로 정상 경로에서는 그런 계획이 생기지 않지만, 생겼다면 폐기는 하되
        ``consumed_plan_ids`` 에 넣지 않는다 — 그 plan_id 를 그날 영구 소비하면 정리 청산이 끝난
        뒤에도 재등록이 막힌다(plan_id = 거래일_심볼_전략 이라 그날치가 통째로 죽는다).

        판정 두 갈래:
          · 대기 계획(pending) = **전량 폐기**. 요청이 소유한 계획만 ``consumed_plan_ids`` 에 넣어
            같은 거래일 재등록을 막고(SB-4 "계획 1회 실행" 계약 그대로), 폐기 leg 을 돌려줘 러너가
            durable deny 원장(``entry_deny.v1``)에 1건씩 각인한다.
          · 보유 포지션 = 종목별 전량 청산. **오늘 정규장 mark** 가 있는 종목이 원칙이고, 없는
            종목은 그 틱에 건너뛰고(사유 각인) 다음 REGULAR 틱이 다시 판정한다.

        **유예 상한**: 유예가 무한이면 거래정지·상폐 종목 하나가 요청을 영구 미완결로 묶어 신규
        진입 보류가 풀리지 않는다. 그래서 ``force_close_stale`` 과 **같은 상한**(러너가 주입하는
        ``US_SHADOW_STALE_SESSIONS``)·**같은 anchor**(마지막 정규장 관측 거래일)를 재사용해, 그만큼
        지나도 fresh mark 가 없으면 마지막 관측가로 청산하고 그 사실을
        ``mark_basis=stale_last_observed`` 로 각인한다(새 수치 발명 0 · 체결가 출처를 숨기지 않는다).

        요청은 소유 대상이 **전부 정리됐을 때만** 해제한다(``nav_basis_flatten_done`` 에피소드 1건 +
        일손실 앵커 재시딩). 따라서 재기동을 몇 번 하든, 첫 틱이 장외였든, 일부 종목의 시세 폴이
        실패했든 남은 종목은 계속 시도된다.
        """
        from stockbot.shared.legacy_retirement import require_legacy_authority
        require_legacy_authority()
        report = UsNavBasisFlattenReport()
        request = self.nav_basis_flatten
        if request is None:
            return report
        with self._transaction():   # 청산 원장 = 같은 emit-after-persist 경계
            if self.pending:
                unowned = 0
                for leg in list(self.pending):
                    if request.owns_plan(leg.plan_id):
                        # 폐기도 "계획 1회 실행"의 소비다 — 원장에 남기지 않으면 같은 계획이 다음
                        # 등록 루프에서 되살아나 구 기준 수량으로 다시 들어온다.
                        self.consumed_plan_ids[leg.plan_id] = current_trading_date
                    else:
                        unowned += 1    # 요청 후 등록분: 폐기만·소비 각인 없음(재등록 가능)
                    report.discarded.append(leg)
                if request.discarded_count is not None:
                    request.discarded_count += len(report.discarded)
                self.pending = []
                self._dirty = True
                log.warning(
                    "us_shadow_nav_basis_flatten_pending_discarded n=%d unowned=%d reason=%s",
                    len(report.discarded), unowned, NAV_BASIS_FLATTEN_PLAN_DISCARDED,
                )
            for pos in list(self.positions.values()):
                if not request.owns_position(pos.symbol):
                    continue    # 요청 후 생긴 포지션 = 새 기준 사이징이라 청산 대상이 아니다
                fresh = (
                    pos.last_price > 0
                    and pos.last_price_phase == UsSessionPhase.REGULAR.value
                    and pos.last_quote_trading_date == current_trading_date
                )
                anchor = pos.last_quote_trading_date or pos.entry_trading_date
                over_ceiling = (
                    sessions_since_fn(anchor, current_trading_date) >= max_stale_sessions
                )
                if not fresh and not over_ceiling:
                    log.warning(
                        "us_shadow %s symbol=%s mark=%.4f phase=%s asof=%s",
                        NAV_BASIS_FLATTEN_DEFERRED_NO_FRESH_MARK, pos.symbol, pos.last_price,
                        pos.last_price_phase or "unknown", anchor,
                    )
                    report.deferred.append(
                        f"{pos.symbol} {NAV_BASIS_FLATTEN_DEFERRED_NO_FRESH_MARK}"
                    )
                    continue
                if fresh:
                    mark, mark_basis = pos.last_price, NAV_BASIS_MARK_REGULAR_TICK
                else:
                    # 상한 초과 폴백 — ``force_close_stale`` 의 폴백과 같은 값 규율(마지막 관측가,
                    # 무관측이면 진입 체결가). 어느 출처였는지는 원장에 남는다(날조 0).
                    mark = pos.last_price if pos.last_price > 0 else pos.avg_price
                    mark_basis = NAV_BASIS_MARK_STALE_LAST_OBSERVED
                    log.warning(
                        "us_shadow_nav_basis_flatten_stale_ceiling symbol=%s mark=%.4f "
                        "phase=%s asof=%s max_stale_sessions=%d",
                        pos.symbol, mark, pos.last_price_phase or "unknown", anchor,
                        max_stale_sessions,
                    )
                net_before = self.realized_net_usd_total
                self._close(
                    pos,
                    arrival_price=mark,
                    reason=ExitReason.NAV_BASIS_MIGRATION,
                    now_iso=now_iso,
                    market_exit=True,
                    execution_condition="NAV_BASIS_MIGRATION_MARKET_EXIT",
                    reason_facts={**request.reason_facts(), "mark_basis": mark_basis},
                )
                if request.closed_count is not None:
                    request.closed_count += 1
                if request.realized_net_usd is not None:
                    request.realized_net_usd += self.realized_net_usd_total - net_before
                report.closed.append(pos.symbol)
            owned_open = [s for s in request.symbols_at_request if s in self.positions]
            owned_pending = [p for p in self.pending if request.owns_plan(p.plan_id)]
            if not owned_open and not owned_pending:
                self.nav_basis_flatten = None
                # 일손실 앵커 재시딩: 전환 실현분은 이 시점 NAV 에 이미 반영됐으므로 앵커를 전환
                # 이전 자본에 굳혀두면 분모가 더 이상 존재하지 않는 자본을 가리킨다. None 리셋 =
                # 다음 :meth:`observe_nav` 가 전환 **이후** 자본으로 다시 동결한다
                # (``_roll_equity_day`` 와 같은 재시딩 규약). HWM 은 단조 상승 축이라 건드리지 않고,
                # 다음 관측이 그 기준으로 재평가한다.
                self.session_anchor_nav_krw = None
                self.anchor_trading_date = None
                self.capital_halt_episodes.append({
                    "kind": "nav_basis_flatten_done",
                    "value_pct": 0.0,
                    "limit_pct": 0.0,
                    "at": now_iso,
                    "from_basis": request.from_basis,
                    "to_basis": request.to_basis,
                    "legacy_gross_usd": request.legacy_gross_usd,
                    "closed_positions": request.closed_count,
                    "discarded_pending": request.discarded_count,
                    "realized_net_usd": request.realized_net_usd,
                    "anchor_reseeded": True,
                })
                del self.capital_halt_episodes[:-200]
                self._dirty = True
                log.warning(
                    "us_shadow_nav_basis_flatten_done closed=%s realized_net_usd=%s "
                    "legacy_gross_usd=%s — 일손실 앵커 재시딩",
                    request.closed_count, request.realized_net_usd, request.legacy_gross_usd,
                )
            # 미완결이면 요청이 그대로 남는다. 진행 누계(closed_count·realized_net_usd)는 청산·폐기가
            # 이미 dirty 로 만든 경계에서 함께 영속되고, 유예만 있었던 틱은 dirty 가 아니므로 파일을
            # 다시 쓰지 않는다(무변경 write 금지).
        return report

    # ── SL 올리기만(불변식의 단일 강제 지점) ─────────────────────────────────────────
    def raise_stop(
        self,
        symbol: str,
        new_stop: float,
        *,
        reason: str | None = None,
        now_iso: str | None = None,
    ) -> bool:
        """스톱 상향 1지점. 하향/동일/비유한 = 거부(no-op·로그) — 손실 회피 목적 스톱 확대는
        아키텍처 red line(architecture.md "포지션 관리 원칙" #1-2)이라 여기 한 곳에서만 막는다.

        관리 경로(TP1 본전·pre-TP1 arm·RUNNER 트레일)가 전부 이 메서드를 지나므로 raise-only 감사는
        이 함수 하나만 보면 된다(KR ``stop_manager.raise_only`` 와 같은 설계).

        ``now_iso`` 를 주면 상향 성공 시 STOP_MOVED 를 원장에 각인한다(KR
        shadow_lifecycle.py:4385-4400 payload 동형). 미제공(외부 수동 호출) = 이벤트 없이 상태만
        변경 — TradeEvent 는 ts 가 필수라 시각 없이 사건을 날조하지 않는다.
        """
        from stockbot.shared.legacy_retirement import require_legacy_authority
        require_legacy_authority()
        pos = self.positions.get(symbol)
        if pos is None or not (math.isfinite(new_stop) and new_stop > 0):
            return False
        if new_stop <= pos.stop:
            log.info("raise_stop rejected (lowering) %s: %.4f <= %.4f", symbol, new_stop, pos.stop)
            return False
        with self._transaction():   # 관리 경로 안에서 호출되면 중첩 = 상위 경계가 커밋한다
            prev_stop = pos.stop
            pos.stop = new_stop
            self._dirty = True
            if now_iso is not None:
                pos.stop_move_seq += 1
                self._record(TradeEvent(
                    event_id=f"{pos.trade_id}:stop:{pos.stop_move_seq}",
                    event_type=TradeEventType.STOP_MOVED,
                    trade_id=pos.trade_id,
                    ts=now_iso,
                    payload={
                        "symbol": symbol,
                        "new_stop": new_stop,
                        "prev_stop": prev_stop,
                        "reason": reason or "raise_stop",
                        "state": pos.state,
                        # STR-19(KR 파리티): 스톱을 왜 올렸나 — 코드 + 좌표. 미매핑 사유
                        # (외부 수동 호출 등)는 키 자체를 넣지 않는다(발명 금지).
                        **reason_stamp(
                            manage_event_reason(reason),
                            {"new_stop": new_stop, "prev_stop": prev_stop},
                        ),
                    },
                ))
        return True

    # ── 핵심 tick: 한 심볼의 관측가로 fill/manage 평가 ─────────────────────────────
    def on_quote(
        self,
        symbol: str,
        last: float,
        *,
        now_iso: str,
        trading_date: str,
        sessions_held_fn: Callable[[str, str], int] | None = None,
        excd: str | None = None,
        fills_enabled: bool = True,
        manage_enabled: bool = True,
        entry_hold_active: bool = False,
        live_swing_low: float | None = None,
        quote_phase: str | None = None,
        max_fill_cost_r: float | None = None,
        band_wait_max_ticks: int = 0,
        band_wait_gap_atr: float = DEFAULT_US_BAND_WAIT_GAP_ATR,
    ) -> UsTickReport:
        """관측가 1건 처리. ``sessions_held_fn(entry_date, today)`` = 보유 세션 수(캘린더 주입 —
        book 은 캘린더를 모름). 미주입 = time-stop 비평가(정직 skip).

        ``fills_enabled`` (검수 S2): 진입 touch-fill 게이트 — 러너가 REGULAR 세션이고 **신규 진입
        보류가 없을 때만** True 를 준다(시간외 관측가로 leg 를 채우면 net-R 낙관 왜곡 / 보류 =
        kill switch·이벤트 임박, us_shadow_runner.run_tick).

        ``manage_enabled`` (DK-18 S1, 2026-09-02 PBA 시간외 오청산 수리): 관리 격자(스톱 체결·
        target·TP 부분익절·본전/트레일 스톱 상향·time-stop)는 **정규장(REGULAR)에서만** 평가한다.
        러너가 ``phase is UsSessionPhase.REGULAR`` 하나로 이 값과 ``fills_enabled`` 를 함께
        파생시킨다(phase 판정 SSOT = ``us_trade.observe.us_market_clock.us_phase`` 1지점).
        근거는 KR SH-10(``is_kr_manage_session``·observe_loop ``_run_shadow_step`` 조기 반환)과
        같다: 실 브로커 STOP 은 정규장에서만 활성이고, 시간외 얇은 프린트로 섀도우 스톱을
        체결시키면 **정규장에 존재한 적 없는 가격**이 원장에 들어간다(실사고: 19:17 ET 프린트
        45.0 으로 205주 STOP_MARKET_EXIT · 그날 정규장 저가 48.44 · net -$788.75 · -8.95R).
        장외 관측을 버리지는 않는다 — 보유 포지션의 mark(``last_price``·``last_price_phase``)는
        갱신하고 심볼을 ``report.manage_deferred`` 로 돌려준다(러너가 phase 와 함께 로그 각인).
        갱신하지 **않는** 것: ①excursion(``mfe_price``/``mae_price``)·구조 트레일 입력 — 정규장 밖
        고점이 트레일 바닥을 올리면 다음 정규장 첫 틱이 **시장에 없던 고점** 때문에 잘린다
        ②``last_quote_trading_date`` — 이것은 무시세 stale 판정의 anchor 라, 장외 폴이 갱신하면
        "관측은 신선한데 판정은 한 번도 없는" 포지션이 영구히 강제청산을 피한다(safety-auditor
        F2). 관리 창이 닫히면 진입 창도 반드시 닫힌다(KR 상위집합 관계) — 아래에서 구조로 강제한다.

        **장외 = 판정 전면 유예**(safety-auditor F1 수리): 관리 격자뿐 아니라 step1(plan_stop 관통
        무효화 reap + 계획 소비 각인)과 step2 의 ``seen_above`` 각인도 정규장에서만 한다. 구 코드는
        이 둘이 세션과 무관해, 시간외 프린트 하나가 ①그날 계획을 사망·소비 처리해 정규장 재진입을
        영구 봉쇄하고(실사고 형태: 19:17 ET $44.98 관통 · 그날 정규장 저가 $48.44 = 관통 없음)
        ②장외 스파이크로 ``seen_above`` 를 켜 다음 정규장 갭다운을 관측가가 아닌 **계획가**로
        체결시켰다(우호 편향). "스톱은 유예하면서 계획 사망과 체결자격은 장외로 확정"하는 비대칭은
        보수화가 아니다. KR 파리티 = ``observe_loop._run_shadow_step`` 의 세션 조기 반환.

        ``quote_phase`` (DK-18 S1 후속) = 이 관측의 세션 라벨(``UsSessionPhase`` 값 — 러너가
        ``manage_enabled`` 를 파생시킨 것과 **같은 phase 1지점**에서 온다). 보유 포지션의
        ``last_price_phase`` 로 함께 영속돼 무시세 강제청산이 "이 mark 를 체결가로 써도 되는가"를
        판정한다(:meth:`force_close_stale`). 미제공이면 관리 창 자체가 정규장 판정이므로
        ``manage_enabled`` 를 그대로 신뢰하되(True → regular), 관리 창 밖 관측은 **미확인**(None)
        으로 남긴다 — 어느 장외 phase 였는지 모르는 mark 를 정규장 체결가로 승격하지 않는다.

        ``max_fill_cost_r`` (quant 감사 U-1) = **체결 시점** 왕복비용/리스크 상한. 계획 게이트
        (``UsPlanGates.max_cost_r``)와 **같은 env 값·같은 항등식**을 쓰며(러너가 한 객체에서
        주입 — 이원화 금지), 계획가가 아니라 실제 체결가로 재평가한다: 갭다운으로 스톱 바로 위
        프린트가 나면 marketable leg 이 계획가 훨씬 아래에서 체결돼 진입-스톱 거리가 무너지고
        실현 cost/R 이 상한의 수 배가 된다("계획은 통과했다"가 "체결도 통과했다"는 아니다).
        미달 leg 은 체결하지 않고 **pending 을 유지**하며(계획 사망이 아니라 지금 이 가격이
        아니라는 판정 — 관통하면 step 1 이 죽인다) 사유 영수증을 남긴다. ``None`` = 게이트 off
        (거버너 cap 규약 동형 — 호출자가 명시해야 살아난다. 러너는 env 로 항상 주입).

        ``band_wait_max_ticks`` / ``band_wait_gap_atr`` (DK-18 S6-①) = 밴드 안 "더 좋은 자리
        대기"의 상한 틱 수와 개선 여지 임계(ATR 배수). **기본 0 = 대기 비활성**이라 명시하지 않는
        호출자는 구 거동(구간 도달 즉시 체결)을 그대로 얻는다 — 거버너 cap 과 같은 관례로,
        진입을 늦추는 기능은 호출자가 켜야 산다. 러너가 env 로 항상 주입한다
        (``US_SHADOW_BAND_WAIT_MAX_TICKS`` · ``US_SHADOW_BAND_WAIT_GAP_ATR``).

        ``entry_hold_active`` 는 정규장 gate hold와 단순 시간외를 구분한다. True이고 limit가 실제
        touch되면 ``held_entries``에 원 계획 leg를 남겨 러너가 armed-but-denied 원장을 쓴다.

        **원자성(S2-1)**: 이 심볼의 변이는 메서드 끝에서 한 번에 확정된다 — 상태를 먼저 영속하고
        그 다음에 원장을 낸다(:meth:`_commit`). 러너의 tick 말 persist 를 기다리지 않으므로 tick
        중간 크래시가 "원장에만 있는 청산"을 남기지 못한다."""
        from stockbot.shared.legacy_retirement import require_legacy_authority
        require_legacy_authority()
        report = UsTickReport()
        if not (math.isfinite(last) and last > 0):
            return report  # 쓰레기 가격에 행동 금지(날조 fill/청산 차단)

        # 진입 게이트는 관리 창의 부분집합이다(KR ``is_kr_continuous_session`` ⊂
        # ``is_kr_manage_session``). 호출자가 manage 만 내리고 fills 를 켜둔 조합으로 시간외
        # 체결이 새지 않게 여기서 종속을 구조로 고정한다.
        # OWN-9: 정리 청산 대상 심볼의 체결만 막는다(EXIT 는 계속 — 보수 방향). 막지 않으면 같은
        # 틱 안에서 대상 leg 이 체결되고(:meth:`flatten_nav_basis` 는 시세 폴 **뒤**에 돈다) 곧바로
        # 정리 청산돼, 없어도 되는 왕복비용 churn 이 원장에 남는다. **전역 차단이 아니다**
        # (safety S2-2): 요청이 소유하지 않은 심볼의 진입은 러너의 등록 보류(entry_holds
        # ``nav_basis_flatten_pending``)가 해제된 뒤 정상 동작한다.
        fills_enabled = (
            fills_enabled and manage_enabled and not self._flatten_owns_symbol(symbol)
        )
        # mark 의 세션 라벨 SSOT — 명시 phase 우선, 미제공이면 관리 창 판정을 따르고 관리 창
        # 밖은 미확인(None). 이 한 줄이 아래 두 갱신 분기가 같은 값을 쓰게 만든다(이원화 금지).
        mark_phase = quote_phase if quote_phase is not None else (
            UsSessionPhase.REGULAR.value if manage_enabled else None
        )

        with self._transaction():
            # 0) 장외(관리 창 밖) = mark 갱신 전용 단일 게이트. 여기서 조기 반환해야 아래 판정
            #    (계획 무효화·seen_above·관리 격자)이 하나도 새지 않는다 — 게이트를 단계마다
            #    반복하면 다음에 추가되는 단계가 조용히 빠진다(KR 조기 반환 파리티).
            if not manage_enabled:
                pos = self.positions.get(symbol)
                if pos is not None:
                    pos.last_price = last
                    pos.last_price_phase = mark_phase
                    self._dirty = True   # 관측 mark 도 영속 대상(재기동 후 판정 근거)
                    report.manage_deferred.append(symbol)
                return report

            # 1) 밴드 상태기계 1-pass(DK-18 S6-①) — 즉시 / 대기 / 밴드 활성 / 무효를 한 지점에서
            #    판정한다. 계획 무효화(스톱 관통·시드 무효화 토큰)도 이 판정의 한 분기라 stop 축이
            #    두 곳에 흩어지지 않는다(판정 SSOT = stockbot/entry/us_entry_band.py).
            band_actions = self._advance_bands(
                symbol, last,
                now_iso=now_iso,
                trading_date=trading_date,
                report=report,
                wait_max_ticks=band_wait_max_ticks,
                wait_gap_atr=band_wait_gap_atr,
            )
            aborted_plan_ids = {
                plan_id for plan_id, (action, _r) in band_actions.items()
                if action is UsBandAction.ABORT
            }
            armed_plan_ids = {
                plan_id for plan_id, (action, _r) in band_actions.items()
                if action in (
                    UsBandAction.ENTER_BAND, UsBandAction.FORCE, UsBandAction.LOOSE_FILL,
                )
            }
            for plan_id in aborted_plan_ids:
                reason = band_actions[plan_id][1] or "invalidation"
                stop_of_plan = next(
                    (q.plan_stop for q in self.pending if q.plan_id == plan_id), float("nan"),
                )
                self.pending = [
                    q for q in self.pending
                    if not (q.plan_id == plan_id and q.symbol == symbol)
                ]
                # DK-18 S1: 무효화 reap 도 "계획 1회 실행"의 소비다. 체결이 없어 소비 원장에
                # 안 들어가면 busy(pending+positions)까지 풀려, 다음 등록 루프(~10초)가 같은
                # plan_id 를 재등록하고 회복 프린트에서 다시 체결된다 — 그 진입은 관통으로
                # 죽은 thesis 를 되살리는 데다, 스톱이 현재가 바로 아래라 계획 R 의 수십분의
                # 1 리스크로 계획 전량 수량이 들어가는 사이징 붕괴다(실 probe: 평단 96.82 /
                # 스톱 96.80 · 204주). 값은 첫 체결 경로와 같은 trading_date 이므로
                # ``reap_expired_pending`` 의 D-day 정리 계약이 그대로 적용된다.
                self.consumed_plan_ids[plan_id] = trading_date
                log.info(
                    "us_shadow plan consumed by invalidation %s %s reason=%s "
                    "plan_stop=%.4f last=%.4f",
                    symbol, plan_id, reason, stop_of_plan, last,
                )
                # 사유를 원장 문자열에 실어 스톱 관통(price_stop)과 시드 무효화 토큰
                # (invalidation)이 사후에 구분된다 — 구 형식 접두 ``plan_invalidated`` 는 유지.
                report.reaped.append(f"{symbol} plan_invalidated:{reason}@{last}")
                report.invalidated_symbols.add(symbol)
                self._dirty = True

            # 2) touch-fill: resting BUY limit — last <= price 면 체결. 체결가 정직화(SB-4 churn
            #    수리 2026-09-03): 등록 후 관측가가 limit **위**에서 프린트된 적이 있는 leg
            #    (seen_above) = 진짜 위→아래 관통 touch → limit 가 체결(P-U4-1 보수 편향 유지).
            #    그런 적이 없는 leg = 놓일 때부터 marketable(시장가가 이미 limit 아래) → 실체결은
            #    관측가로 난다. 구 코드는 이 경우도 limit 가(관측가 위 허구가)로 채워 진입 즉시
            #    가공 손실을 만들고, 허구 평단·허구 MFE 로 본전 스톱이 시장가 위에 서는 결정론
            #    churn 을 만들었다(2026-09-02 PAA 실사고 — 그 가격은 시장에 프린트된 적이 없다).
            #    fills_enabled=False(시간외) 면 진입 평가 전체 skip(검수 S2 — off-session 체결 차단).
            for p in [p for p in self.pending if p.symbol == symbol]:
                if last > p.price and not p.seen_above:
                    p.seen_above = True
                    self._dirty = True
            if not fills_enabled and entry_hold_active:
                # armed 인 계획만 센다(DK-18 S6-①): 밴드가 대기 중인 leg 은 게이트가 열려 있었어도
                # 이 틱에 체결되지 않았으므로 "게이트 때문에 놓친 기회"가 아니다 — 원인을 게이트로
                # 잘못 귀속하면 deny 원장이 진입 보류의 비용을 부풀린다.
                report.held_entries.extend(
                    p for p in self.pending
                    if p.symbol == symbol and last <= p.price and p.plan_id in armed_plan_ids
                )
            for p in [p for p in self.pending if p.symbol == symbol] if fills_enabled else []:
                if last <= p.price:
                    # DK-18 S6-①: 밴드가 무장하지 않은 계획은 체결하지 않는다. 실질 효과는
                    # **대기(WAIT) 하나**다 — 구간 안(``plan_stop < last <= leg1``)이면 밴드는
                    # 항상 무장하므로 구 거동과 동일하고, WAIT 로 판정된 틱만 지정가를 아직
                    # 놓지 않은 것으로 본다(계획 사망이 아니라 "지금은 아니다").
                    if p.plan_id not in armed_plan_ids:
                        continue
                    fill_price = p.price if p.seen_above else last
                    # 사다리 불변식(2026-09-02 JNJ 실사고): 2차 이상 rung 은 **평단을 낮출 때만**
                    # 체결한다. 등록 시점에 시장가가 이미 두 rung 아래면 구 코드는 같은 틱·같은
                    # 관측가로 leg1·leg2 를 동시에 채워(JNJ 11+11주 @ $274.64, 계획가 277.57/
                    # 275.13) 사다리를 한 점으로 붕괴시켰다 — 그건 anti-martingale 사다리가 아니라
                    # 그냥 2배 시장가 매수다. 이 rung 은 죽지 않고 pending 으로 남아, 가격이 실제
                    # 평단 아래로 더 내려오면 그때 계획대로 체결된다(관통하면 step 1 이 죽인다).
                    open_pos = self.positions.get(symbol)
                    if (
                        p.leg_index > 1
                        and open_pos is not None
                        and fill_price >= open_pos.avg_price
                    ):
                        log.info(
                            "us_shadow fill_rejected_rung_not_below_average %s leg%d "
                            "fill=%.4f avg=%.4f",
                            symbol, p.leg_index, fill_price, open_pos.avg_price,
                        )
                        report.rejects.append(
                            f"{symbol} leg{p.leg_index} {FILL_GATE_RUNG_NOT_BELOW_AVERAGE} "
                            f"fill={fill_price:.4f} avg={open_pos.avg_price:.4f}"
                        )
                        report.fill_gate_rejects.append(UsFillGateReject(
                            leg=p, reason=FILL_GATE_RUNG_NOT_BELOW_AVERAGE,
                            fill_price=fill_price, observed_price=last,
                            metric=fill_price, cap=open_pos.avg_price,
                        ))
                        continue
                    # 체결 시점 수익성 재평가(quant 감사 U-1) — 계획가가 아니라 이 체결가로.
                    fill_cost_r = realized_cost_r(fill_price=fill_price, stop=p.plan_stop)
                    if max_fill_cost_r is not None and fill_cost_r > max_fill_cost_r:
                        log.info(
                            "us_shadow fill_rejected_realized_cost_r %s leg%d fill=%.4f "
                            "stop=%.4f cost_r=%.3f cap=%.3f",
                            symbol, p.leg_index, fill_price, p.plan_stop,
                            fill_cost_r, max_fill_cost_r,
                        )
                        report.rejects.append(
                            f"{symbol} leg{p.leg_index} {FILL_GATE_REALIZED_COST_R} "
                            f"cost_r={fill_cost_r:.3f} cap={max_fill_cost_r:.3f}"
                        )
                        report.fill_gate_rejects.append(UsFillGateReject(
                            leg=p, reason=FILL_GATE_REALIZED_COST_R,
                            fill_price=fill_price, observed_price=last,
                            metric=fill_cost_r, cap=max_fill_cost_r,
                        ))
                        continue   # pending 유지 — 계획 소비도 아니고 날조 체결도 아니다
                    # 체결 시점 **ATR** 하한 재적용(W2-2). 위 비용 게이트는 *가격 %* 바닥이라
                    # (cost/R 0.35 ⇔ 스톱거리 >= 1.578%) ATR/가격이 3.16% 를 넘는 종목에서는
                    # ATR 하한이 더 엄격하고, 그 구간의 갭다운 marketable 체결은 비용 게이트를
                    # 그대로 통과한다. 실측(2026-09-02~03 US_PREMARKET 실계획 18건): 8건이 이
                    # 창이 열려 있었고 최악은 스톱 위 0.056 ATR 체결까지 통과했다(JLHL).
                    # 판정 기준은 이 체결 **이후의 평단**이다 — 사다리 2차는 평단을 스톱 쪽으로
                    # 끌어내려 실제 R 을 줄이므로 leg 체결가 단독으로는 참이 아니다
                    # (``UsShadowPosition.per_share_risk`` = 평단 - 최초 스톱 규약 동형).
                    blended_entry = (
                        (open_pos.avg_price * open_pos.qty + fill_price * p.qty)
                        / (open_pos.qty + p.qty)
                        if open_pos is not None
                        else fill_price
                    )
                    if fill_breaches_stop_atr_floor(
                        entry_price=blended_entry, stop=p.plan_stop,
                        atr=p.atr_at_entry, stop_atr_floor=p.plan_stop_atr_floor,
                    ):
                        fill_stop_atr = realized_stop_atr(
                            entry_price=blended_entry, stop=p.plan_stop, atr=p.atr_at_entry,
                        )
                        log.info(
                            "us_shadow fill_rejected_stop_atr_floor %s leg%d entry=%.4f "
                            "stop=%.4f stop_atr=%.3f floor=%.3f",
                            symbol, p.leg_index, blended_entry, p.plan_stop,
                            fill_stop_atr, p.plan_stop_atr_floor,
                        )
                        report.rejects.append(
                            f"{symbol} leg{p.leg_index} {FILL_GATE_STOP_ATR_FLOOR} "
                            f"stop_atr={fill_stop_atr:.3f} floor={p.plan_stop_atr_floor:.3f}"
                        )
                        report.fill_gate_rejects.append(UsFillGateReject(
                            leg=p, reason=FILL_GATE_STOP_ATR_FLOOR,
                            fill_price=blended_entry, observed_price=last,
                            metric=fill_stop_atr, cap=p.plan_stop_atr_floor,
                        ))
                        continue   # pending 유지 — 계획 사망이 아니라 "지금 이 가격이 아니다"
                    self._fill_leg(
                        p, fill_price=fill_price, observed_last=last, now_iso=now_iso,
                        trading_date=trading_date, excd=excd, realized_cost_r=fill_cost_r,
                    )
                    # "계획 1회 실행"(SB-4 churn 수리): 첫 체결 = 계획 소비. 같은 트랜잭션 안이라
                    # 포지션 생성과 원자적으로 영속된다 — 청산 후 재등록·같은 틱 되사기 차단.
                    self.consumed_plan_ids[p.plan_id] = trading_date
                    self.pending.remove(p)
                    report.fills.append(f"{symbol} leg{p.leg_index}@{fill_price}")
                    # 남은 rung 의 밴드 상태를 TRIGGERED 로 승격(전이 원장에도 각인). 이후 틱의
                    # 국면 가드가 post-touch 가 되어 스톱 하회를 archetype 무관 손절로 읽는다.
                    self._mark_plan_triggered(
                        p,
                        reason=band_actions[p.plan_id][1],
                        mark=last, now_iso=now_iso, trading_date=trading_date, report=report,
                    )

            # 3) manage: 오픈 포지션 — KR 우선순위 격자 미러(_manage_open_position docstring).
            #    여기는 정규장 전용 구간이다(장외는 step 0 에서 이미 반환) — 유예된 관통은
            #    사라지지 않고 다음 REGULAR 첫 틱이 **그 시점 관측가**로 평가한다(갭 관통이면
            #    그 가격에 체결 = 실계좌와 같은 정직한 모양).
            pos = self.positions.get(symbol)
            if pos is not None:
                pos.mfe_price = max(pos.mfe_price, last)
                pos.mae_price = min(pos.mae_price or last, last)
                pos.last_price = last
                pos.last_quote_trading_date = trading_date
                pos.last_price_phase = mark_phase
                if (
                    live_swing_low is not None
                    and math.isfinite(live_swing_low)
                    and 0 < live_swing_low < last
                    and (
                        pos.runner_swing_low is None
                        or live_swing_low > pos.runner_swing_low
                    )
                ):
                    # 완료 일봉의 새 higher-low만 승격한다. 하향/현재가 이상 값은 구조 트레일을
                    # 느슨하게 하거나 즉시 스톱아웃시키므로 소비하지 않는다.
                    pos.runner_swing_low = live_swing_low
                self._dirty = True   # 관측 mark 갱신도 stale 판정 축이라 영속 대상이다
                self._manage_open_position(
                    pos, last,
                    now_iso=now_iso,
                    trading_date=trading_date,
                    sessions_held_fn=sessions_held_fn,
                    report=report,
                )
        # 밴드 전이 배출 — 변이 경계(persist→emit) **밖**이다. 관측물이라 상태 확정 이후에
        # 내보내는 것이 정직하고(없는 전이를 원장이 주장하지 못한다), sink 실패는 틱을 죽이지
        # 않는다(KR ``_record_band_transitions`` 의 fail-soft 규약 동형 — 침묵이 아니라 경고).
        if report.band_transitions and self._band_transition_sink is not None:
            try:
                self._band_transition_sink(tuple(report.band_transitions))
            except Exception as exc:
                log.warning(
                    "us_band_transition_sink_failed symbol=%s n=%d error=%s",
                    symbol, len(report.band_transitions), repr(exc)[:200],
                )
        return report

    # ── 진입 밴드 상태기계(DK-18 S6-① — 판정 SSOT = stockbot/entry/us_entry_band.py) ─────
    def _band_coords(
        self, legs: list[UsPendingLeg],
    ) -> tuple[UsPendingLeg, float, float]:
        """계획 1건의 밴드 좌표 — ``(leg1, band_best, band_worst)``.

        ``band_worst`` = leg1 지정가(지불 상한 = 사이징 앵커) — 필드로 복제하지 않고 leg1 에서
        파생한다(두 진실 금지). ``band_best`` = 계획이 선언한 "더 좋은 자리"(= leg2 지정가).
        결측·기하 위반(구 book·단일 leg)은 **점 구간**으로 폴백한다: best == worst 면 개선 여지가
        0 이라 대기 판정이 구조적으로 성립하지 않는다(근거 없는 대기 금지).
        """
        leg1 = min(legs, key=lambda p: p.leg_index)
        worst = float(leg1.price)
        best = leg1.band_best
        if best is None or not math.isfinite(best) or not (0.0 < best <= worst):
            best = worst
        return leg1, float(best), worst

    def _resolve_wait_inputs(
        self,
        leg1: UsPendingLeg,
        *,
        mark: float,
        band_best: float,
        band_worst: float,
        wait_max_ticks: int,
        wait_gap_atr: float,
    ) -> tuple[UsWaitPolicy, dict[str, float | None] | None, str | None]:
        """이 계획의 WAIT 정책·신호 features·ε 산출축.

        대기를 **끄는** 사실 5가지(전부 "기다릴 것이 없다"의 다른 얼굴)는 순수 판정 함수에 US 전용
        분기를 더하지 않고 **정책 선택**으로 표현한다(:data:`US_WAIT_OFF` = KR ``_POLICY_SCALP``
        형상 ``enabled=False`` → 항상 loose fill):

          ① 시드가 대기를 선언하지 않음(``wait_policy=OFF`` — 갭 지속·모멘텀 추격)
          ② 호출자가 대기를 켜지 않음(``wait_max_ticks <= 0``, 기본값 = 구 거동 보존)
          ③ 지정가가 이미 **진짜 resting limit**(``seen_above``) — 체결가가 계획가로 확정이라
             "더 좋은 자리"가 정의되지 않는다(대기해도 얻을 것이 없고 놓칠 것만 있다)
          ④ 대기 예산 소진(``band_wait_ticks >= wait_max_ticks``)
          ⑤ 점 구간(단일 leg·구 book) — 개선 여지 0
          ⑥ 관측가가 이미 ``band_best`` **이하** — 계획이 선언한 최선의 자리를 지났으므로 남은
             개선분이 0 이다. KR ``score_level_gap`` 은 ``abs`` 거리라 이 경우도 "멀다"로 읽는데,
             롱 진입 사다리는 단방향이라 아래쪽 거리는 대기 근거가 아니라 **체결 근거**다.
          ⑦ ATR 결측 — 임계를 종목 노이즈로 정규화할 수 없다(:func:`level_gap_eps_frac`).
        """
        if (
            leg1.wait_policy == US_WAIT_POLICY_OFF
            or wait_max_ticks <= 0
            or leg1.seen_above
            or leg1.band_wait_ticks >= wait_max_ticks
            or not (band_best < band_worst)
            or mark <= band_best
        ):
            return US_WAIT_OFF, None, None
        resolved = level_gap_eps_frac(
            band_best=band_best, atr=leg1.atr_at_entry, gap_atr=wait_gap_atr,
        )
        if resolved is None:
            return US_WAIT_OFF, None, None
        eps, basis = resolved
        return (
            wait_policy_by_name(leg1.wait_policy),
            {WB_LEVEL_GAP: score_level_gap(mark, band_best, eps_frac=eps)},
            basis,
        )

    def _advance_bands(
        self,
        symbol: str,
        last: float,
        *,
        now_iso: str,
        trading_date: str,
        report: UsTickReport,
        wait_max_ticks: int,
        wait_gap_atr: float,
    ) -> dict[str, tuple[UsBandAction, str | None]]:
        """이 심볼의 계획별 밴드 1-pass → ``{plan_id: (action, reason)}``.

        상태·대기 카운터를 leg 전수에 반영하고(영속 대상) 전이를 ``report.band_transitions`` 로
        돌려준다. 순수 판정은 전부 ``us_entry_band`` 소관이고 여기서는 **상태·좌표·기록**만 한다.
        """
        groups: dict[str, list[UsPendingLeg]] = {}
        for p in self.pending:
            if p.symbol == symbol:
                groups.setdefault(p.plan_id, []).append(p)
        actions: dict[str, tuple[UsBandAction, str | None]] = {}
        for plan_id, legs in groups.items():
            leg1, band_best, band_worst = self._band_coords(legs)
            from_state = leg1.band_state
            guard = evaluate_setup_phase_guard(
                archetype=leg1.entry_archetype, current_state=from_state,
            )
            # 시드 무효화 토큰 — 계획 스톱보다 **먼저** 전제를 죽이는 좌표만 등재돼 있다
            # (us_catalog.US_INVALIDATION_ANCHORS). 국면 가드가 억제한 토큰은 발화시키지 않는다.
            fired: tuple[str, ...] = ()
            if (
                leg1.invalidation_token is not None
                and leg1.invalidation_level is not None
                and leg1.invalidation_token not in guard.suppressed_conditions
                and last <= leg1.invalidation_level
            ):
                fired = (leg1.invalidation_token,)
            policy, features, eps_basis = self._resolve_wait_inputs(
                leg1, mark=last, band_best=band_best, band_worst=band_worst,
                wait_max_ticks=wait_max_ticks, wait_gap_atr=wait_gap_atr,
            )
            action, reason = decide_band_advance(
                current_state=from_state,
                mark=last,
                band_best=band_best,
                band_worst=band_worst,
                plan_stop=leg1.plan_stop,
                invalidation_hit=bool(fired),
                wait_features=features,
                wait_policy=policy,
                phase_guard=guard,
            )
            to_state = from_state
            if action is UsBandAction.ABORT:
                to_state = US_BAND_ABORTED
            elif action is UsBandAction.ENTER_BAND:
                # 밴드 진입과 진입 판정을 **같은 틱에** 연속 평가한다(2-pass). KR 큐는 상태만
                # 옮기고 다음 pass 가 판정하지만, US 폴은 10초 주기·심볼당 1콜이라 한 틱을 미루면
                # 구 거동(구간 도달 즉시 체결)이 아무 근거 없이 10초 느려진다 — 지연은 대기
                # 정책이 명시로 결정할 일이지 상태 기계의 부산물이면 안 된다.
                to_state = US_BAND_IN_BAND
                action, reason = decide_band_advance(
                    current_state=US_BAND_IN_BAND,
                    mark=last,
                    band_best=band_best,
                    band_worst=band_worst,
                    plan_stop=leg1.plan_stop,
                    invalidation_hit=False,
                    wait_features=features,
                    wait_policy=policy,
                    phase_guard=evaluate_setup_phase_guard(
                        archetype=leg1.entry_archetype, current_state=US_BAND_IN_BAND,
                    ),
                )
            elif action is UsBandAction.NONE and from_state == US_BAND_TRIGGERED:
                # 이미 체결된 계획의 남은 rung 은 평범한 resting limit 이다 — 밴드의 즉시/대기
                # 판정은 **진입 1회** 결정이고, 그 뒤 사다리를 지키는 것은 밴드가 아니라 사다리
                # 불변식(평단을 낮출 때만 체결)이다. 여기서 무장을 풀면 계획된 2차가 영구 미체결로
                # 죽는다(2026-09-02 PAA leg2 LIMIT_TOUCH 경로가 그 형상이다).
                action, reason = UsBandAction.LOOSE_FILL, "loose_fill"
            wait_res = (
                evaluate_wait_better(features, policy) if features is not None else None
            )
            waited = action is UsBandAction.NONE and reason == "wait_better"
            if waited:
                for leg in legs:
                    leg.band_wait_ticks += 1
                self._dirty = True
                report.waits.append(
                    f"{symbol} {plan_id} wait "
                    f"score={(wait_res.score if wait_res else 0.0):.3f} "
                    f"ticks={leg1.band_wait_ticks}/{wait_max_ticks}"
                )
            if to_state != from_state:
                for leg in legs:
                    leg.band_state = to_state
                self._dirty = True
            intent = self._band_intent(action, reason, seen_above=leg1.seen_above)
            # 기록 조건: 상태가 바뀐 틱 + 대기한 틱. 구간 안에서 무장만 반복하는 틱은 상태·의도가
            # 그대로라 기록하지 않는다 — 원장이 폴 주기만큼 부풀면 ABORT·WAIT 같은 실제 사건이
            # 묻힌다(KR 도 전이가 있을 때만 sink 를 부른다).
            if to_state != from_state or waited:
                report.band_transitions.append(self._band_transition_record(
                    leg1, legs,
                    at_utc=now_iso, trading_date=trading_date,
                    from_state=from_state, to_state=to_state,
                    reason=reason, intent=intent, mark=last,
                    band_best=band_best, band_worst=band_worst,
                    wait_score=(wait_res.score if wait_res else None),
                    wait_eps_basis=eps_basis,
                    fired=fired,
                ))
            actions[plan_id] = (action, reason)
        return actions

    @staticmethod
    def _band_intent(
        action: UsBandAction, reason: str | None, *, seen_above: bool,
    ) -> str:
        """밴드 판정 → owner 어휘(즉시 / 대기 / 밴드활성 / 무효).

        ``LOOSE_FILL``/``FORCE`` 의 체결가는 ``seen_above`` 가 가른다: 위→아래 관통 대기 중이던
        지정가면 계획가 체결(ENTER_BAND), 놓일 때부터 marketable 이었으면 관측가 체결(IMMEDIATE).
        원장 ``execution_condition``(LIMIT_TOUCH vs MARKETABLE_LIMIT_AT_LAST)과 같은 축이다.
        """
        if action is UsBandAction.ABORT:
            return INTENT_ABORT
        if action is UsBandAction.NONE:
            return INTENT_WAIT if reason == "wait_better" else INTENT_WATCH
        if action is UsBandAction.ENTER_BAND:
            return INTENT_ENTER_BAND
        return INTENT_ENTER_BAND if seen_above else INTENT_IMMEDIATE

    def _band_transition_record(
        self,
        leg1: UsPendingLeg,
        legs: list[UsPendingLeg],
        *,
        at_utc: str,
        trading_date: str,
        from_state: str,
        to_state: str,
        reason: str | None,
        intent: str,
        mark: float,
        band_best: float,
        band_worst: float,
        wait_score: float | None,
        wait_eps_basis: str | None,
        fired: tuple[str, ...],
    ) -> UsBandTransitionRecord:
        leg2 = next((p.price for p in legs if p.leg_index > 1), None)
        return UsBandTransitionRecord(
            at_utc=at_utc,
            trading_date=trading_date,
            scenario_id=leg1.plan_id,
            symbol=leg1.symbol,
            playbook=leg1.playbook,
            style=seed_sleeve(leg1.strategy_id),
            archetype=leg1.entry_archetype,
            from_state=from_state,
            to_state=to_state,
            reason=reason,
            intent=intent,
            mark=mark,
            band_best=band_best,
            band_worst=band_worst,
            entry1=leg1.price,
            entry2=leg2,
            stop=leg1.plan_stop,
            target=leg1.target,
            strategy_id=leg1.strategy_id,
            wait_score=wait_score,
            wait_ticks=leg1.band_wait_ticks,
            wait_eps_basis=wait_eps_basis,
            invalidation_tokens=(
                (leg1.invalidation_token,) if leg1.invalidation_token else ()
            ),
            invalidation_fired=fired,
            invalidation_unsupported=tuple(leg1.invalidation_unsupported),
        )

    def _mark_plan_triggered(
        self,
        filled: UsPendingLeg,
        *,
        reason: str | None,
        mark: float,
        now_iso: str,
        trading_date: str,
        report: UsTickReport,
    ) -> None:
        """leg 체결 후 계획 상태를 TRIGGERED 로 승격하고 전이를 각인한다.

        승격의 실질 = 다음 틱부터 국면 가드가 **post-touch** 가 되어 archetype 과 무관하게 계획
        손절·트리거 이탈이 전부 유효해진다(KR 동형). 남은 rung 이 없어도 전이는 남긴다 —
        "체결로 끝난 계획"과 "무효로 끝난 계획"이 원장에서 구분돼야 한다.
        """
        remaining = [
            p for p in self.pending
            if p.plan_id == filled.plan_id and p.symbol == filled.symbol
        ]
        from_state = filled.band_state
        for leg in remaining:
            leg.band_state = US_BAND_TRIGGERED
        if remaining:
            self._dirty = True
        _leg1, band_best, band_worst = self._band_coords([filled, *remaining])
        report.band_transitions.append(self._band_transition_record(
            filled, remaining,
            at_utc=now_iso, trading_date=trading_date,
            from_state=from_state, to_state=US_BAND_TRIGGERED,
            reason=reason,
            intent=self._band_intent(
                UsBandAction.LOOSE_FILL, reason, seen_above=filled.seen_above,
            ),
            mark=mark,
            band_best=band_best, band_worst=band_worst,
            wait_score=None, wait_eps_basis=None, fired=(),
        ))

    # ── 관리 격자(KR position_manager.PositionManager.manage 위임) ────────────────────
    def _manage_open_position(
        self,
        pos: UsShadowPosition,
        last: float,
        *,
        now_iso: str,
        trading_date: str,
        sessions_held_fn: Callable[[str, str], int] | None,
        report: UsTickReport,
    ) -> None:
        """열린 포지션 1건을 관측가 1개로 평가. **한 틱 = 한 단**(KR position_manager.py:55).

        분기 순서(첫 발화에서 종료):

          1. ``last <= stop``   → 잔량 전량 청산(P0 보호 — 항상 최우선)
          2. ``last >= target`` → 잔량 전량 청산(P0.5 계획 최종 좌표·**KR 격자에 없는 US 고유 단**:
                                  target 은 시나리오가 소유한 최종 좌표라 사다리보다 우선한다)
          3. **KR ``PositionManager.manage`` 위임**(:meth:`_delegate_manage`) — 본전 arm·TP1/TP2
             사다리·러너 트레일·giveback·역신호·구조 트레일 등 관리 판정 전부. 결정만 KR 이
             내고 체결·원장·영속은 US 고유 메서드가 집행한다(``_partial_exit``/``_close``/
             ``_finalize``/``raise_stop``). 복사 상수 격자는 폐기됐다 — 두 벌 산술이 드리프트한다.
          4. 위임이 아무것도 내지 않은 틱에만 time-stop 전량 청산(P7 최하위). **축이 KR 과 다르다**:
             US 는 보유 **세션** 수(``sessions_held_fn``)를 쓰고 KR 은 완료 **봉** 수(``bars_held``)를
             쓴다. US 분봉 소스가 없으므로 ``bars_held`` 를 주입하지 않고(KR 브랜치 7 영구 미발화)
             세션 축을 여기 폴백으로 남긴다.

        1·2 가 위임 앞에 남는 이유: 둘 다 US 고유 체결 규약(스톱 = 관측가·target = 지정가)과
        원장 어휘를 쓰고, 2 는 KR 격자에 대응 단 자체가 없다.

        스톱 상향은 **평가 후**에 반영되므로 그 틱은 상향 전 스톱으로 판정된다 — 한 틱이 자기
        스톱을 세우고 동시에 그 스톱에 걸리는 look-ahead 를 차단하는 KR/Chandelier 인과 관례
        (stockbot/shared/quant/chandelier.py)와 동일하다.
        """
        symbol = pos.symbol

        # 1) P0 보호 청산 — 사유는 "스톱을 올린 주체"로 분기(KR exit_reason_map.py:74-85 verbatim).
        if last <= pos.stop:
            self._close(
                pos,
                arrival_price=last,
                reason=self._stop_exit_reason(pos),
                now_iso=now_iso,
                market_exit=True,
                execution_condition="STOP_MARKET_EXIT",
            )
            report.exits.append(f"{symbol} stop@{last}")
            return

        # 2) P0.5 계획 target 도달 — 잔량 전량(시나리오가 소유한 최종 좌표라 사다리보다 우선).
        if last >= pos.target:
            self._close(
                pos,
                arrival_price=last,
                fill_price=pos.target,
                reason=ExitReason.TAKE_PROFIT,
                now_iso=now_iso,
                market_exit=False,
                execution_condition="TARGET_LIMIT_FILL",
            )
            report.exits.append(f"{symbol} target@{pos.target}")
            return

        # 3) 관리 판정 위임(KR PositionManager) — 체결·원장은 아래 집행 메서드가 소유한다.
        #    ``per_share_risk`` 가 비정상(<=0/비유한)이면 ``Position`` 계약(entry > initial_stop)이
        #    성립하지 않으므로 사다리·트레일을 평가하지 않는다(honest no-op — 계획 스톱은 1 단이
        #    계속 보호하고, 보유 세션 축은 아래 폴백이 계속 본다).
        r = pos.per_share_risk()
        if r > 0.0 and math.isfinite(r) and self._delegate_manage(
            pos, last, now_iso=now_iso, report=report,
        ):
            return

        # 4) time-stop(최하위) — 위에서 아무것도 발화하지 않은 틱에만. **보유 세션** 축이라 KR
        #    격자(완료 봉 축)에 대응 단이 없다 → 위임 뒤 폴백으로 남긴다(docstring 4 참조).
        if sessions_held_fn is not None:
            held = sessions_held_fn(pos.entry_trading_date, trading_date)
            if held >= pos.time_stop_sessions:
                self._close(
                    pos,
                    arrival_price=last,
                    reason=ExitReason.TIME_STOP,
                    now_iso=now_iso,
                    market_exit=True,
                    execution_condition="TIME_STOP_MARKET_EXIT",
                )
                report.exits.append(f"{symbol} time_stop@{last}")

    # ── 위임 어댑터: UsShadowPosition ↔ KR Position/ManageResult ─────────────────────
    @staticmethod
    def _manage_snapshot(pos: UsShadowPosition) -> Position:
        """이 틱의 US 포지션을 KR ``Position`` 불변 스냅샷으로 재구성한다(매 틱 재구성).

        사다리 2차 체결이 평단·R 을 바꾸고 부분익절이 수량을 바꾸므로 캐시하지 않는다. US 고유
        필드(``last_price_phase``·``closed_qty_sum``·``consumed_plan_ids`` …)는 KR 계약에 대응이
        없어 이 책이 계속 보유한다 — 스냅샷은 **판정 입력**만 나른다.

        두 좌표만 번역이 필요하다(나머지는 1:1):

          - ``high_water_price = max(mfe_price, avg_price)``: KR 은 high-water 를 **체결가로**
            시딩해 ``high_water >= entry`` 가 계약이고(models.py ``__post_init__``), US 는 SB-4
            수리 이후 **관측 프린트만** MFE 에 넣는다(resting limit 체결가는 관측된 적 없는 값이라
            허구 문턱 돌파를 만들었다). 두 규약의 교집합이 이 max 다: 진입 후 평단 위로 간 적이
            없는 포지션의 MFE 를 0R 로 낮춰 읽을 뿐(음수 R 을 0 으로 클램프) 없는 고점을 만들지
            않는다. KR 의 모든 소비지점이 이미 ``mfe_r = ... if new_high > entry else 0.0`` 이라
            판정 결과도 동일하다.
          - ``low_water_price``: 0.0 = 구 book 파일의 미추적 기본값이라 None(정직 결측)으로 넘긴다.
            측정 전용 필드라 어떤 판정도 소비하지 않는다.

        ``strategy_id=None`` 은 **의도**다: US 전략 id 는 ``us_catalog`` 소속이라 KR
        ``strategy_spec`` 레지스트리에 없고, 그대로 넘기면 ``_params_for`` 가 미등록을 조용히
        글로벌 기본으로 폴백한다. 없는 조인을 시도하지 않고 처음부터 글로벌 프로파일을 쓴다.

        기록해 둘 결과 하나: ``on_quote`` 는 판정 **전에** ``mfe_price`` 를 이번 관측가로 갱신하므로
        이 스냅샷의 high-water 는 항상 현 틱을 포함한다. KR 이 현 틱 포함 MFE 로 판정하는 분기
        (arm·giveback·트레일)는 그래서 동일하지만, **직전** 고점과 비교하는 피라미딩의 "이번 틱이
        신고가" 조건(``price > high_water``)은 구조적으로 거짓이 된다 — US 에서 불타기는 파라미터
        (``pyramid_max_adds=0``)와 이 기하 두 겹으로 도달 불가다.
        """
        return Position(
            run_id=pos.trade_id,
            symbol=pos.symbol,
            entry_price=pos.avg_price,
            initial_stop=pos.initial_stop,
            per_share_risk=pos.per_share_risk(),
            qty_initial=pos.qty + pos.closed_qty_sum,
            qty_open=pos.qty,
            current_stop=pos.stop,
            high_water_price=max(pos.mfe_price, pos.avg_price),
            state=PositionState(pos.state),
            strategy_id=None,
            structure_lo=pos.swing_low_at_entry,
            atr_at_entry=pos.atr_at_entry,
            target_at_entry=pos.target,
            low_water_price=pos.mae_price if pos.mae_price > 0 else None,
        )

    def _delegate_manage(
        self, pos: UsShadowPosition, last: float, *, now_iso: str, report: UsTickReport,
    ) -> bool:
        """KR ``PositionManager.manage`` 1회 → US 집행. 한 단이라도 발화했으면 True(틱 종료).

        ``ManageContext`` 는 US 가 **실제로 들고 있는** 축만 싣는다: 관측가 · ``data_ok=True``
        (쓰레기 가격은 ``on_quote`` 입구가 이미 거른다) · ``live_swing_low``(진입 시점 확정 일봉
        스윙의 래칫 갱신값). ``bars_held=None`` 은 정직 결측이다 — US 분봉 소스가 없어 KR 의 완료봉
        time-stop 을 흉내 내지 않고, 보유 세션 축은 호출부 폴백이 소유한다. 나머지 축(rvol·rsi·
        vwap·레짐·패턴)은 US 파이프라인에 생산자가 없어 None = 무기여다(conviction 축 < 2 → lean
        HOLD → 역신호 청산·트레일 보류·동적 TP 가 구조적으로 미발화).
        """
        try:
            snapshot = self._manage_snapshot(pos)
        except ValueError as exc:
            # ``PositionError``(ValueError 서브클래스) = KR 계약 위반 · 맨 ValueError = 상태 문자열
            # 미인식(``PositionState`` 강제 변환). 둘 다 손상 상태이고, 그 상태로 사다리를 굴리면
            # 스톱/수량 산술이 오염된다. 이 틱은 관리 격자를 평가하지 않고(원장 무변경) 사실을
            # 각인한다 — 조용한 폴백 금지.
            # 보호 스톱(1 단)과 세션 time-stop(4 단)은 이 경로와 무관하게 계속 돈다.
            log.error(
                "us_manage_position_invariant symbol=%s state=%s qty=%s avg=%s stop=%s error=%s",
                pos.symbol, pos.state, pos.qty, pos.avg_price, pos.stop, exc,
            )
            report.rejects.append(f"{pos.symbol} manage_position_invariant")
            return False

        result = self._manager.manage(
            snapshot,
            ManageContext(
                last_price=last,
                data_ok=True,
                bars_held=None,
                live_swing_low=pos.runner_swing_low,
            ),
        )

        # 발화하지 않은 TP 좌표의 영수증(KR ``_reject`` → US tick 요약). "좌표는 닿았는데 덜 수량이
        # 1주 미만"을 조용히 넘기면 "TP 가 왜 발화 안 했나"가 사후에 복원 불가다.
        for alt in result.reviewed_alternatives:
            if alt.rejection_reason == "exit_qty_below_one":
                report.rejects.append(f"{pos.symbol} {alt.decision_key} exit_qty_below_one")

        action = result.action
        if action is PositionAction.HOLD:
            return False
        if action is PositionAction.PARTIAL_EXIT:
            return self._apply_manage_partial(pos, result, last=last, now_iso=now_iso, report=report)
        if action is PositionAction.FULL_EXIT:
            return self._apply_manage_full_exit(
                pos, result, last=last, now_iso=now_iso, report=report,
            )
        if action in (PositionAction.TRAIL, PositionAction.TIGHTEN_SL):
            raised = self.raise_stop(
                pos.symbol, result.new_stop_loss, reason=result.reason, now_iso=now_iso,
            )
            if raised:
                # 스톱이 올라간 **모든** 사유에 적용한다(본전 래칫·구조 raise·트레일 …). 스톱
                # 아래의 지정가 매수는 체결 즉시 스톱아웃이 예정된 주문이라 왕복 비용만 남기며,
                # 그 사실은 스톱이 왜 올랐는지와 무관하다. 본전 래칫만 보던 구 조건은 상태가
                # INITIAL_RISK 를 벗어나지 않는 raise(구조 raise 등)에서 leg 을 남겨 두었다.
                self._reap_pending_under_stop(pos, report)
            return raised
        # ADD / RESCENARIO — US book 에 집행 경로가 없다. us_manage_params 가
        # 파라미터로 원천 차단하므로 여기 도달 = 프로파일 오조립이다(조용히 홀드하지 않는다).
        log.warning(
            "us_manage_action_unsupported symbol=%s action=%s reason=%s",
            pos.symbol, action.value, result.reason,
        )
        report.rejects.append(f"{pos.symbol} manage_action_unsupported:{action.value}")
        return False

    def _apply_manage_partial(
        self, pos: UsShadowPosition, result: ManageResult, *,
        last: float, now_iso: str, report: UsTickReport,
    ) -> bool:
        """PARTIAL_EXIT 집행 — TP 사다리 leg + 상태 전이 + 스톱 래칫 + 미체결 leg reap."""
        leg = _MANAGE_PARTIAL_LEGS.get(result.reason)
        if leg is None or result.exit_price is None or result.exit_qty < 1:
            # 집행 leg 계약이 없는 부분청산(KR M-9 risk-cut 등)이나 좌표 결손. 없는 체결을
            # TAKE_PROFIT 으로 날조하지 않고 사실만 남긴다.
            log.warning(
                "us_manage_partial_unsupported symbol=%s reason=%s qty=%s price=%s",
                pos.symbol, result.reason, result.exit_qty, result.exit_price,
            )
            report.rejects.append(f"{pos.symbol} manage_partial_unsupported:{result.reason}")
            return False
        tier, leg_key, execution_condition = leg
        prev_state = pos.state
        self._partial_exit(
            pos, result.exit_qty,
            trigger_price=result.exit_price, arrival_price=last, now_iso=now_iso,
            tier=tier, leg_key=leg_key,
            execution_condition=execution_condition,
            reason_text=result.reason,
            reason_facts=result.reason_facts,
        )
        report.exits.append(
            f"{pos.symbol} {leg_key}_partial{result.exit_qty}@{result.exit_price}"
        )
        if pos.qty <= 0:
            # 비율이 잔량 전부를 덜어냈다 = 이 leg 이 최종 leg(잔량 0 포지션을 남기지 않는다).
            self._finalize(
                pos, arrival_price=last, now_iso=now_iso,
                reason=ExitReason.TAKE_PROFIT, tier=tier,
            )
            return True
        pos.state = result.new_state.value
        raised = self.raise_stop(
            pos.symbol, result.new_stop_loss, reason=result.reason, now_iso=now_iso,
        )
        if prev_state == US_STATE_INITIAL_RISK and pos.state != US_STATE_INITIAL_RISK:
            # KR reap ②: INITIAL_RISK 이탈 = 미체결 사다리 leg 소멸. 부분익절로 리스크를 덜어낸
            # 뒤 계획 2차를 다시 채우면 anti-martingale 예산이 깨진다.
            self._reap_pending(pos, report, trigger="tp1_state_exit")
        elif raised:
            # 상태가 안 바뀐 부분익절(TP1 이후 TP2 등)은 위 축이 못 잡는다. 스톱 아래의 미체결
            # 지정가는 체결 즉시 스톱아웃이 예정된 매수라 왕복 비용만 남으므로 TRAIL 분기와 같은
            # 규율로 걷는다. 순서(상태 이탈 먼저)는 사유를 하나로 유지하기 위한 것이다 —
            # ``_reap_pending`` 은 그 심볼의 leg 을 전부 걷으므로 뒤 분기는 남은 게 없다.
            self._reap_pending_under_stop(pos, report)
        return True

    def _apply_manage_full_exit(
        self, pos: UsShadowPosition, result: ManageResult, *,
        last: float, now_iso: str, report: UsTickReport,
    ) -> bool:
        """FULL_EXIT 집행 — 잔량 전량 시장가 청산(US 슬리피지 규약) + TRADE_CLOSED."""
        if result.reason == _MANAGE_STOP_HIT_REASON:
            # 어댑터 1 단이 같은 조건으로 이미 집행하므로 도달하지 않는다(defense-in-depth).
            reason = self._stop_exit_reason(pos)
            execution_condition = "STOP_MARKET_EXIT"
            label = "stop"
        else:
            mapped = _MANAGE_FULL_EXIT_REASONS.get(result.reason)
            if mapped is None:
                # 어휘 미등록 청산: 청산 자체를 버리면 원장이 "안 나갔다"고 거짓말하므로 나가되
                # 사유는 날조하지 않는다(KR ``map_exit_reason`` 의 honest UNKNOWN 과 같은 규율).
                log.error(
                    "us_manage_exit_reason_unmapped symbol=%s reason=%s",
                    pos.symbol, result.reason,
                )
                report.rejects.append(
                    f"{pos.symbol} manage_exit_reason_unmapped:{result.reason}"
                )
                reason = ExitReason.UNKNOWN_RECONCILED_EXIT
                execution_condition = "MANAGE_MARKET_EXIT"
            else:
                reason, execution_condition = mapped
            label = result.reason
        self._close(
            pos,
            arrival_price=last,
            reason=reason,
            now_iso=now_iso,
            market_exit=True,
            execution_condition=execution_condition,
        )
        report.exits.append(f"{pos.symbol} {label}@{last}")
        return True

    @staticmethod
    def _stop_exit_reason(pos: UsShadowPosition) -> ExitReason:
        """스톱 관통 사유 분류 — KR ``map_exit_reason`` 사본(``exit_reason_map.map_exit_reason``).

        스톱을 한 번도 올리지 않았으면 보호 스톱. INITIAL_RISK 에서 올린 스톱이 **평단 이상**이면
        pre-TP1 본전 arm(= 진짜 본전 청산) 이라 BREAKEVEN, 평단 아래로 올린 스톱(구조 트레일 등)이
        맞은 것은 손실이므로 TRAILING — KR W2-1 정직화(``exit_reason_map._at_or_above_breakeven``)
        와 같은 규율이다. 그 외(TP1_LOCKED/RUNNER)는 TRAILING.

        R4: 평단 비교는 KR SSOT 와 **같은 부동소수 여유**(``>=`` OR ``isclose`` 1e-9)를 쓴다. 맨
        ``>=`` 만 쓰면 정확히 평단에 선 arm(lock_r=0)이 평단 재계산의 마지막 자리 오차로 탈락해
        같은 청산이 KR 에선 BREAKEVEN, US 에선 TRAILING 으로 갈린다(같은 사건의 두 라벨).
        """
        if math.isclose(pos.stop, pos.initial_stop, rel_tol=1e-9, abs_tol=1e-9):
            return ExitReason.PROTECTIVE_STOP_HIT
        at_or_above_breakeven = pos.stop >= pos.avg_price or math.isclose(
            pos.stop, pos.avg_price, rel_tol=1e-9, abs_tol=1e-9
        )
        if pos.state == US_STATE_INITIAL_RISK and at_or_above_breakeven:
            return ExitReason.BREAKEVEN_STOP_HIT
        return ExitReason.TRAILING_STOP_HIT

    def _reap_pending(
        self, pos: UsShadowPosition, report: UsTickReport, *, trigger: str,
    ) -> None:
        """이 심볼의 미체결 사다리 leg 을 걷는다. **thesis 무효화가 아니다** —
        ``report.invalidated_symbols`` 에는 넣지 않는다(러너가 그걸로 관심종목을 제거하는데,
        계획대로 익절해 사다리를 접은 것을 "무효화"로 기록하면 거짓 사유가 남는다)."""
        remaining = [p for p in self.pending if p.symbol != pos.symbol]
        if len(remaining) != len(self.pending):
            self.pending = remaining
            self._dirty = True
            report.reaped.append(f"{pos.symbol} {trigger}")

    def _reap_pending_under_stop(
        self, pos: UsShadowPosition, report: UsTickReport,
    ) -> None:
        """스톱 래칫이 미체결 leg 을 무의미하게 만들면 그 leg 을 취소(KR shadow_lifecycle.py:2593
        "arm_breakeven 래칫 disarm" 사본). 스톱 이하의 지정가를 채우는 것 = 체결 즉시 스톱아웃이
        예정된 매수라 왕복 비용만 남는다. 본전 arm 은 상태를 INITIAL_RISK 로 둔 채 스톱만 올리므로
        위 ``_reap_pending``(상태 이탈 축)이 못 잡는 경로다."""
        remaining = [
            p for p in self.pending if not (p.symbol == pos.symbol and p.price <= pos.stop)
        ]
        if len(remaining) != len(self.pending):
            self.pending = remaining
            self._dirty = True
            report.reaped.append(f"{pos.symbol} stop_ratchet_above_leg")

    # ── 내부: 체결/청산 + 원장 emit ──────────────────────────────────────────────
    def _fill_provenance(
        self,
        *,
        observed_price: float,
        fill_price: float,
        qty: int,
        now_iso: str,
        execution_side: str,
        execution_condition: str,
        trigger_price: float | None,
        gap_through: bool,
        market_fill: bool,
    ) -> dict[str, object]:
        is_buy = execution_side == "BUY"
        adverse = fill_price - observed_price if is_buy else observed_price - fill_price
        notional = fill_price * qty
        commission = notional * self._cost.commission_rate_pct / 100.0
        sec_fee = 0.0 if is_buy else notional * self._cost.sec_fee_rate_pct / 100.0
        taf = (
            0.0
            if is_buy
            else min(qty * self._cost.taf_per_share_usd, self._cost.taf_cap_per_trade_usd)
        )
        return {
            "fill_model_revision": _US_FILL_MODEL_REVISION,
            "quote_as_of": now_iso,
            "quote_timestamp_basis": "POLL_OBSERVATION_TIME",
            "observed_price_usd": observed_price,
            "bid_usd": None,
            "ask_usd": None,
            "best_bid_qty": None,
            "best_ask_qty": None,
            "requested_qty": qty,
            "filled_qty": qty,
            "unfilled_qty": 0,
            "fill_outcome": "FULL_UNKNOWN_DEPTH",
            "execution_condition": execution_condition,
            "trigger_price_usd": trigger_price,
            "gap_through": gap_through,
            "depth_fidelity": "LAST_ONLY_UNKNOWN_DEPTH",
            "partial_fill_capability": "UNSUPPORTED_NO_L1",
            "latency_assumption_ms": None,
            "latency_basis": "UNMEASURED_POLL_TO_SYNTHETIC_FILL",
            "market_fill": market_fill,
            "adverse_slippage_per_share_usd": adverse,
            "adverse_slippage_total_usd": adverse * qty,
            "commission_rate_pct": self._cost.commission_rate_pct,
            "sec_fee_rate_pct": 0.0 if is_buy else self._cost.sec_fee_rate_pct,
            "taf_per_share_usd": 0.0 if is_buy else self._cost.taf_per_share_usd,
            "modeled_commission_usd": commission,
            "modeled_sec_fee_usd": sec_fee,
            "modeled_taf_usd": taf,
        }

    def _fill_leg(
        self,
        leg: UsPendingLeg,
        *,
        fill_price: float,
        observed_last: float,
        now_iso: str,
        trading_date: str,
        excd: str | None,
        realized_cost_r: float | None = None,
    ) -> None:
        """leg 1건 체결 반영. ``fill_price`` = 호출자가 판정한 정직 체결가(resting touch = limit 가 ·
        marketable = 관측가 — on_quote step 2). MFE/MAE 는 **관측 프린트**로만 시딩한다: 구 코드는
        leg 계획가(시장에 없던 값)를 MFE 로 심어, 2차 체결로 평단이 내려가는 순간 허구 MFE 가 본전
        arm 문턱(0.35R)을 넘겨 스톱이 시장가 위에 서는 결정론 즉사를 만들었다(2026-09-02 PAA)."""
        pos = self.positions.get(leg.symbol)
        if pos is None:
            trade_id = uuid.uuid4().hex[:12]
            target_qty = leg.plan_target_qty if leg.plan_target_qty > 0 else leg.qty
            initial_risk_per_share = (
                leg.plan_total_risk_usd / target_qty
                if leg.plan_total_risk_usd > 0.0 and target_qty > 0
                else fill_price - leg.plan_stop
            )
            pos = UsShadowPosition(
                trade_id=trade_id,
                symbol=leg.symbol,
                strategy_id=leg.strategy_id,
                playbook=leg.playbook,
                qty=leg.qty,
                avg_price=fill_price,
                stop=leg.plan_stop,
                initial_stop=leg.plan_stop,
                target=leg.target,
                time_stop_sessions=leg.time_stop_sessions,
                entry_trading_date=trading_date,
                entry_ts=now_iso,
                market=market_from_excd(excd).value,
                mfe_price=observed_last,
                mae_price=observed_last,
                last_price=observed_last,
                last_quote_trading_date=trading_date,
                # 진입 fill 은 구조적으로 정규장에서만 일어난다(fills ⊂ manage 창) — 그래서 이
                # 최초 mark 는 정규장 관측이고 강제청산 체결가로 쓸 수 있다.
                last_price_phase=UsSessionPhase.REGULAR.value,
                entry_arrival_price=observed_last,
                entry_arrival_notional=observed_last * leg.qty,
                entry_filled_qty=leg.qty,
                initial_risk_per_share=initial_risk_per_share,
                target_qty=target_qty,
                approval_lineage=dict(leg.approval_lineage),
                atr_at_entry=leg.atr_at_entry,
                swing_low_at_entry=leg.swing_low_at_entry,
                runner_swing_low=leg.swing_low_at_entry,
                plan_provenance=tuple(leg.plan_provenance),
                plan_cost_r=leg.plan_cost_r,
            )
            self.positions[leg.symbol] = pos
            snapshot = EntrySnapshot(
                trade_id=trade_id,
                symbol=leg.symbol,
                market=market_from_excd(excd),
                side=TradeSide.LONG,
                entry_decision_ts=now_iso,
                target_qty=target_qty,
                entry_avg_fill_price_krw=fill_price,         # USD (모듈 docstring 통화 규약)
                initial_stop_price_krw=leg.plan_stop,
                initial_risk_per_share_krw=initial_risk_per_share,
                setup_archetype=leg.playbook,
                strategy_id=leg.strategy_id,
                entry_arrival_price_krw=observed_last,
                feature_snapshot={
                    "plan_id": leg.plan_id,
                    "leg_index": leg.leg_index,
                    # 지평(sleeve) revision — **이 전략 1건**의 {strategy_id: sleeve} 지문이라
                    # geometry 변경에도, 다른 시드의 추가·삭제에도 불변이고 **이 전략의 지평이
                    # 재선언될 때만** 바뀐다. 표본에 찍어 두지 않으면 나중에 지평을 다시 선언했을 때
                    # 과거 표본이 조용히 새 선언으로 재귀속된다(성과 비교의 모수가 사후에 바뀌는 것
                    # = 측정 오염). W7(2026-09-05) 이전에는 맵 **전체** 지문
                    # (US_SLEEVE_DECLARATION_REVISION)을 찍었는데, 그러면 시드를 하나 추가하기만
                    # 해도 값이 회전해 성과 리더가 과거 표본 전부를 UNKNOWN 으로 격리했다
                    # (us_catalog.strategy_sleeve_revision docstring — 그 결함의 수리).
                    # 미등록 strategy_id 는 지평 자체가 없으므로 None 을 그대로 싣는다(추정 금지 —
                    # 리더는 strategy_id 미등록을 UNREGISTERED_STRATEGY_ID 로 따로 센다).
                    "sleeve_revision": strategy_sleeve_revision(leg.strategy_id),
                    "llm_selection": dict(leg.approval_lineage),
                    # G7: KR 과 **같은 좌표**로 싣는다 — feature_snapshot["entry_meta"]
                    # ["external_context"](stockbot/app/runtime/shadow_lifecycle.py:1462·5493).
                    # 스탬프 없으면 키 자체를 만들지 않는다(honest 결측·구 레코드 동형).
                    **(
                        {
                            "entry_meta": {
                                **(
                                    {"external_context": dict(leg.external_context)}
                                    if leg.external_context
                                    else {}
                                ),
                                # SH-9.2⑥ US 대칭 — KR 과 **같은 좌표**(entry_meta["event_window"]·
                                # shadow_lifecycle.py:1539). 부재 = 키 없음(honest 결측).
                                **(
                                    {"event_window": dict(leg.event_window)}
                                    if leg.event_window
                                    else {}
                                ),
                                # 계획이 소유한 청산 좌표. 이 둘이 없으면 저널만으로는 북을
                                # 재구성할 수 없다(2026-09-06 정전 복구에서 실증 — 잔여 레그의
                                # target/보유상한을 어디서도 못 읽어 재구성이 불완전했다).
                                # 진입 시점에 이미 확정된 값이라 look-ahead 가 아니다.
                                "plan_target": leg.target,
                                "plan_time_stop_sessions": leg.time_stop_sessions,
                                **(
                                    {"atr_at_entry": leg.atr_at_entry}
                                    if leg.atr_at_entry is not None
                                    else {}
                                ),
                                **(
                                    {"swing_low_at_entry": leg.swing_low_at_entry}
                                    if leg.swing_low_at_entry is not None
                                    else {}
                                ),
                                # 계획 형태·비용의 원장 각인(DK-18 S4 후속). 부재면 키를 만들지
                                # 않는다(구 레코드 동형 honest 결측 — 빈 리스트·0 날조 금지).
                                **(
                                    {"plan_provenance": list(leg.plan_provenance)}
                                    if leg.plan_provenance
                                    else {}
                                ),
                                **(
                                    {"plan_cost_r": leg.plan_cost_r}
                                    if leg.plan_cost_r is not None
                                    else {}
                                ),
                            }
                        }
                        # 계획 좌표(plan_target·plan_time_stop_sessions)는 항상 있으므로
                        # entry_meta 도 항상 생긴다 — 구 조건부는 제거했다(저널이 북을 결정하려면
                        # 이 두 키가 빠질 수 없다). 나머지 키는 계속 부재 = 키 없음이다.
                    ),
                },
            )
            self._record(TradeEvent(
                event_id=f"{trade_id}:entry",
                event_type=TradeEventType.ENTRY_SNAPSHOT,
                trade_id=trade_id,
                ts=now_iso,
                payload=snapshot.to_dict(),
            ))
        else:
            new_qty = pos.qty + leg.qty
            pos.avg_price = (pos.avg_price * pos.qty + fill_price * leg.qty) / new_qty
            pos.qty = new_qty
            pos.entry_arrival_notional += observed_last * leg.qty
            pos.entry_filled_qty += leg.qty
            pos.entry_arrival_price = pos.entry_arrival_notional / pos.entry_filled_qty
        self._record(TradeEvent(
            event_id=f"{pos.trade_id}:fill:leg{leg.leg_index}",
            event_type=TradeEventType.FILL,
            trade_id=pos.trade_id,
            ts=now_iso,
            payload={
                **TradeFill(
                    side=TradeSide.LONG,
                    qty=leg.qty,
                    price_krw=fill_price,
                    ts=now_iso,
                    fill_id=f"{pos.trade_id}:entry:leg{leg.leg_index}",
                    tranche_id=leg.leg_index,
                    # STR-19(KR 파리티): 1차는 진입, 2차 이상은 사전 계획된 눌림 추가.
                    # US 장부엔 앞당김 경로가 없으므로 EARLY 코드는 쓰지 않는다(발명 금지).
                    reason_code=(
                        EventReason.LADDER_LEG1_TOUCH if leg.leg_index <= 1
                        else EventReason.LADDER_LEG_PLANNED
                    ).value,
                    reason_facts=clean_facts({
                        "leg": leg.leg_index, "qty": leg.qty, "price": fill_price,
                        "trigger": leg.price, "stop": pos.stop,
                    }),
                ).to_dict(),
                "symbol": leg.symbol,
                "leg_index": leg.leg_index, "plan_id": leg.plan_id,
                # 실현 cost/R(quant 감사 U-1) — 계획 cost_r(entry_meta)과 대조해 "계획은
                # 통과했는데 체결이 얼마나 나빠졌나"를 사후에 잰다. 부재 = 미평가(구 레코드).
                **({"realized_cost_r": realized_cost_r} if realized_cost_r is not None else {}),
                **self._fill_provenance(
                    observed_price=observed_last,
                    fill_price=fill_price,
                    qty=leg.qty,
                    now_iso=now_iso,
                    execution_side="BUY",
                    # marketable-at-placement(=관측가 체결)과 resting touch(=limit 가 체결)를
                    # provenance 로 구분해 남긴다(사후 fill 모델 감사 축).
                    execution_condition=(
                        "LIMIT_TOUCH" if fill_price == leg.price else "MARKETABLE_LIMIT_AT_LAST"
                    ),
                    trigger_price=leg.price,
                    gap_through=observed_last < leg.price,
                    market_fill=False,
                ),
            },
        ))

    def _book_exit_leg(
        self,
        pos: UsShadowPosition,
        qty: int,
        *,
        exit_price: float,
        arrival_price: float,
        now_iso: str,
        execution_condition: str,
        market_exit: bool,
        trigger_price: float,
        gap_through: bool,
        leg_key: str,
        tier: ExitTier,
        reason: ExitReason,
        reason_text: str,
        reason_facts: Mapping[str, object] | None = None,
    ) -> None:
        """청산 leg 1건(부분·최종 공용): EXIT_SIGNAL + FILL 각인 + 누적 + 수량 차감.

        비용을 **leg 단위**로 계상하는 이유: TAF 는 per-trade cap 이라 분할 매도를 총량 1회로
        근사하면 비용이 과소계상된다(``realized_costs_usd`` docstring 의 명시 규약 — KR 과 다른 점).
        따라서 부분익절이 있는 trade 의 총비용 >= 전량 1회 청산의 비용이며, 이는 보수 방향이다.
        """
        net = realized_net_usd(pos.avg_price, exit_price, qty, self._cost)
        commission, sec_fee, taf = realized_costs_usd(
            pos.avg_price, exit_price, qty, self._cost
        )
        self.realized_net_usd_total += net
        # 당일 실현(일손실 게이트 분자) — 날짜 롤은 :meth:`_roll_equity_day` 가 소유한다.
        # 미확인(구 장부 승계 첫 날)에 더하면 부분합이 전체로 위장되므로 그날은 미확인을 유지한다.
        if self.realized_net_usd_today is not None:
            self.realized_net_usd_today += net
        pos.realized_net_usd_sum += net
        pos.realized_commission_usd_sum += commission
        pos.realized_sell_fee_usd_sum += sec_fee + taf
        pos.closed_qty_sum += qty
        pos.exit_notional_sum += exit_price * qty
        pos.exit_arrival_notional_sum += arrival_price * qty
        pos.qty -= qty

        self._record(TradeEvent(
            event_id=f"{pos.trade_id}:exit-signal:{leg_key}",
            event_type=TradeEventType.EXIT_SIGNAL,
            trade_id=pos.trade_id,
            ts=now_iso,
            payload={
                "symbol": pos.symbol,
                "exit_reason": reason.value,
                "exit_tier": tier.value,
                "exit_qty": qty,
                "remaining_qty": pos.qty,
                "reason": reason_text,
                **reason_stamp(
                    exit_event_reason(reason, tier),
                    {**(reason_facts or {}), "qty": qty, "price": exit_price,
                     "stop": pos.stop},
                ),
            },
        ))
        self._record(TradeEvent(
            event_id=(
                f"{pos.trade_id}:exit-fill"
                if leg_key == "final"
                else f"{pos.trade_id}:exit-fill:{leg_key}"
            ),
            event_type=TradeEventType.FILL,
            trade_id=pos.trade_id,
            ts=now_iso,
            payload={
                **TradeFill(
                    side=TradeSide.LONG,
                    qty=qty,
                    price_krw=exit_price,
                    ts=now_iso,
                    fill_id=(
                        f"{pos.trade_id}:exit"
                        if leg_key == "final"
                        else f"{pos.trade_id}:exit:{leg_key}"
                    ),
                    reason_code=(
                        _code.value
                        if (_code := exit_event_reason(reason, tier)) is not None
                        else None
                    ),
                    reason_facts=clean_facts({
                        **(reason_facts or {}), "qty": qty, "price": exit_price,
                        "stop": pos.stop,
                    }),
                ).to_dict(),
                "symbol": pos.symbol,
                "exit_tier": tier.value,
                **self._fill_provenance(
                    observed_price=arrival_price,
                    fill_price=exit_price,
                    qty=qty,
                    now_iso=now_iso,
                    execution_side="SELL",
                    execution_condition=execution_condition,
                    trigger_price=trigger_price,
                    gap_through=gap_through,
                    market_fill=market_exit,
                ),
            },
        ))

    def _partial_exit(
        self,
        pos: UsShadowPosition,
        qty: int,
        *,
        trigger_price: float,
        arrival_price: float,
        now_iso: str,
        tier: ExitTier,
        leg_key: str,
        execution_condition: str,
        reason_text: str,
        reason_facts: Mapping[str, float] | None = None,
    ) -> None:
        """TP 사다리 부분익절 — resting limit SELL 이므로 **지정가로 보수 기록**한다(관측가는
        지정가 이상이지만 그 초과분을 실현했다고 주장하지 않는다 = target 청산과 같은 규약).
        잔량 리스크는 축소만 된다(수량 감소 + 호출부의 스톱 상향)."""
        self._book_exit_leg(
            pos, qty,
            exit_price=trigger_price,
            arrival_price=arrival_price,
            now_iso=now_iso,
            execution_condition=execution_condition,
            market_exit=False,
            trigger_price=trigger_price,
            gap_through=arrival_price > trigger_price,
            leg_key=leg_key,
            tier=tier,
            reason=ExitReason.TAKE_PROFIT,
            reason_text=reason_text,
            reason_facts=reason_facts,  # STR-19: decider 가 본 목표가·R(재계산 0)
        )

    def _finalize(
        self,
        pos: UsShadowPosition,
        *,
        arrival_price: float,
        now_iso: str,
        reason: ExitReason,
        tier: ExitTier,
        reason_facts: Mapping[str, object] | None = None,
    ) -> None:
        """마지막 leg 이후 TRADE_CLOSED 1회 — 수량·체결가는 **모든 leg 누적**(부분익절 포함).

        KR ``_build_closed_outcome``(shadow_lifecycle.py:5527-5545) 규약 동형: closed_qty =
        누적, exit VWAP = 누적 notional / 누적 수량, net = leg net 합.

        **R 단위(quant 감사 A8/S2, 2026-08-23 — 이중정의 제거)**: 정산 R = ``per_share_risk()`` =
        **실체결 평단 - 최초 스톱**. 즉 관리 사다리(TP1/TP2/트레일 좌표)가 쓰는 R 과 같은 값이다.
        구 코드는 진입 tick 에 동결한 **계획** R(``plan_total_risk_usd / plan_target_qty`` = 사다리
        전량 체결 가정의 blended)을 정산에만 따로 썼다 → leg1 만 체결된 코호트(가격이 2차까지 안
        빠진 **승자** 편향)에서 분모가 작아져 관리가 "1.0R TP" 로 낸 청산이 원장엔 1.25R 로 계상됐다
        (감사 재현: leg1 100x60 · leg2 96x40 · stop 92 → 계획 6.40 vs 실체결 8.0). 두 정의는 계획
        전량 체결 시 항등(Σq(p-s)/Σq)이므로, 항등이 깨지는 경우는 부분체결뿐이고 그때 참인 값은
        **실제로 감수한 리스크**다. 계획 R 은 버리지 않고 payload 에 병기한다(예산 단위 뷰 보존).
        """
        total_qty = pos.closed_qty_sum
        exit_vwap = pos.exit_notional_sum / total_qty if total_qty > 0 else pos.avg_price
        exit_arrival_vwap = (
            pos.exit_arrival_notional_sum / total_qty if total_qty > 0 else arrival_price
        )
        realized_risk = pos.per_share_risk()
        plan_risk = pos.initial_risk_per_share
        plan_risk_usable = (
            plan_risk is not None and math.isfinite(plan_risk) and plan_risk > 0.0
        )
        risk_per_share: float | None
        if realized_risk > 0.0 and math.isfinite(realized_risk):
            risk_per_share = realized_risk
        else:
            # 실체결 R 이 비정상(손상 상태) — 계획 R 로만 정직하게 폴백하고, 그것도 없으면 None
            # (0 을 넣어 R 배수를 날조하지 않는다 · compute_pnl_attribution 은 None 을 받아 realized_r
            #  을 None 으로 낸다).
            risk_per_share = plan_risk if plan_risk_usable else None
            log.error(
                "us_shadow_finalize_realized_risk_invalid symbol=%s avg=%s initial_stop=%s",
                pos.symbol, pos.avg_price, pos.initial_stop,
            )
        # KR ``Position`` 불변식(stockbot/position/models.py:484-497)의 US 대응: 계획대로 **전량** 체결된
        # trade 는 계획 R 과 실체결 R 이 항등이어야 한다. 어긋나면 사이징/영속 손상이므로 각인한다
        # (여기서 raise 하지 않는 이유 = 이 시점엔 청산 leg 이 이미 기록됐고, 예외를 던지면 그 청산이
        #  TRADE_CLOSED 없이 남아 원장이 더 나빠진다 — 정직한 error 로그 + 실체결 R 사용).
        if (
            plan_risk_usable
            and pos.target_qty
            and pos.entry_filled_qty == pos.target_qty
            and not math.isclose(plan_risk, realized_risk, rel_tol=1e-6, abs_tol=1e-6)
        ):
            log.error(
                "us_shadow_risk_definition_mismatch symbol=%s plan_r=%s realized_r=%s "
                "filled=%s target=%s",
                pos.symbol, plan_risk, realized_risk, pos.entry_filled_qty, pos.target_qty,
            )
        pnl = compute_pnl_attribution(
            target_qty=max(pos.target_qty or total_qty, total_qty),
            closed_qty=total_qty,
            entry_avg_fill_price=pos.avg_price,
            exit_avg_fill_price=exit_vwap,
            entry_arrival_price=pos.entry_arrival_price,
            exit_arrival_price=exit_arrival_vwap,
            commission_krw=pos.realized_commission_usd_sum,
            securities_transaction_tax_krw=pos.realized_sell_fee_usd_sum,
            agriculture_surtax_krw=0.0,
            initial_risk_per_share_krw=risk_per_share,
        )
        mfe_move = max(0.0, pos.mfe_price - pos.avg_price)
        mae_move = min(0.0, pos.mae_price - pos.avg_price)
        excursions = Excursions(
            mfe_pct=mfe_move / pos.avg_price * 100.0,
            mae_pct=mae_move / pos.avg_price * 100.0,
            mfe_r=mfe_move / risk_per_share if risk_per_share else None,
            mae_r=mae_move / risk_per_share if risk_per_share else None,
            mfe_bar=-1,
            mae_bar=-1,
        )
        outcome = ClosedOutcome(
            exit_reason=reason,
            exit_tier=tier,
            closed_qty=total_qty,
            exit_decision_ts=now_iso,
            exit_avg_fill_price_krw=exit_vwap,    # USD (통화 규약)
            exit_arrival_price_krw=exit_arrival_vwap,
            final_stop_price_krw=pos.stop,
            excursions=excursions,
            pnl=pnl,
            risk_per_share=risk_per_share,
            planned_risk_per_share=plan_risk if plan_risk_usable else None,
            r_multiple_basis=RMultipleBasis.REALIZED_ENTRY_MINUS_INITIAL_STOP,
            # STR-19(KR 파리티): 청산 사유 코드 + 실집행 총량/VWAP.
            reason_code=(
                _code.value
                if (_code := exit_event_reason(reason, tier)) is not None
                else None
            ),
            reason_facts=clean_facts({
                **(reason_facts or {}),
                "qty": total_qty, "price": exit_vwap, "stop": pos.stop,
            }),
        )
        self._record(TradeEvent(
            event_id=f"{pos.trade_id}:closed",
            event_type=TradeEventType.TRADE_CLOSED,
            trade_id=pos.trade_id,
            ts=now_iso,
            payload={
                **outcome.to_dict(),
                "net_usd": pos.realized_net_usd_sum,
                # R 단위 정직 각인(A8): 무엇으로 나눈 R 인지와, 계획이 가정했던 R 을 함께 남긴다.
                "risk_per_share_usd": risk_per_share,
                "risk_basis": "REALIZED_ENTRY_MINUS_INITIAL_STOP",
                "plan_risk_per_share_usd": plan_risk if plan_risk_usable else None,
                "entry_filled_qty": pos.entry_filled_qty,
                "plan_target_qty": pos.target_qty,
            },
        ))
        # 남은 pending(같은 심볼 2차 등)은 포지션 종결과 함께 reap — 청산된 thesis 에 재진입 금지
        self.pending = [p for p in self.pending if p.symbol != pos.symbol]
        del self.positions[pos.symbol]

    def _close(
        self,
        pos: UsShadowPosition,
        *,
        arrival_price: float,
        reason: ExitReason,
        now_iso: str,
        market_exit: bool,
        execution_condition: str,
        fill_price: float | None = None,
        reason_facts: Mapping[str, object] | None = None,
    ) -> None:
        """잔량 전량 청산(FINAL leg) + TRADE_CLOSED. 부분익절이 선행했으면 그 leg 들이 이미
        누적돼 있으므로 여기서 나가는 TRADE_CLOSED 는 trade 전체를 요약한다.

        ``reason_facts`` (STR-19) = 이 청산 **사유 고유의** 숫자·문자 사실(수량·체결가·스톱은
        아래에서 더한다). EXIT_SIGNAL·exit FILL·TRADE_CLOSED 세 이벤트가 같은 사실을 싣는다 —
        화면이 어느 이벤트를 읽어도 같은 문장이 나와야 한다."""
        exit_price = (
            fill_price
            if fill_price is not None
            else arrival_price * (1.0 - self._cost.slippage_bps / 10_000.0)
            if market_exit
            else arrival_price
        )
        self._book_exit_leg(
            pos, pos.qty,
            exit_price=exit_price,
            arrival_price=arrival_price,
            now_iso=now_iso,
            execution_condition=execution_condition,
            market_exit=market_exit,
            trigger_price=(pos.target if reason is ExitReason.TAKE_PROFIT else pos.stop),
            gap_through=(
                arrival_price < pos.stop
                if reason in {
                    ExitReason.PROTECTIVE_STOP_HIT,
                    ExitReason.BREAKEVEN_STOP_HIT,
                    ExitReason.TRAILING_STOP_HIT,
                }
                else arrival_price > pos.target
                if reason is ExitReason.TAKE_PROFIT
                else False
            ),
            leg_key="final",
            tier=ExitTier.FINAL,
            reason=reason,
            reason_text=execution_condition,
            reason_facts=reason_facts,
        )
        self._finalize(
            pos,
            arrival_price=arrival_price,
            now_iso=now_iso,
            reason=reason,
            tier=ExitTier.FINAL,
            reason_facts=reason_facts,
        )


# ══════════════════════════════════════════════════════════════════════════════════════
# 저널 리플레이 재구성(2026-09-06 정전 실사고 — 북 3개가 전량 0x00 이 됐는데 되감을 도구가 0)
# ══════════════════════════════════════════════════════════════════════════════════════
#
# 왜 여기(책 안)인가: 되감기는 **체결·비용·상태 규칙의 역함수**다. 도구(scripts/)에 두면 같은
# 산술이 두 곳에 생기고(평단 누적·leg 비용·상태 전이) 규칙이 바뀔 때 한쪽만 낡는다. 그래서
# 계산 본체는 순수 함수로 여기 두고 도구는 파일 입출력만 한다.
#
# **결정성의 경계(정직)**: 원장은 *사건*을 남기고 북은 *틱 관측 상태*도 들고 있다. 아래
# :data:`UNRECOVERABLE_POSITION_FIELDS` 는 저널이 결정하지 못하는 필드와 그 보수 기본값의
# 근거다 — 값을 지어내지 않고, 지어낼 수 없는 것은 이름으로 보고한다.

#: 저널이 결정하지 못하는 포지션 필드 → 보수 기본값의 근거. 전부 **틱 관측**(폴 사이 값)이라
#: 사건이 아니고, 따라서 원장에 있을 수가 없다. 보수 방향의 정의 = ①없는 체결을 만들지 않는다
#: ②차단된 것을 풀지 않는다 ③스톱을 느슨하게 만들지 않는다.
UNRECOVERABLE_POSITION_FIELDS: dict[str, str] = {
    "mfe_price": (
        "최고 관측가는 틱 상태다 — 저널에 남은 관측가의 최대(=참값의 하한)로 복원한다. "
        "낮게 잡히면 트레일 후보가 낮아져 스톱이 늦게 올라갈 뿐, 저널이 확정한 현재 스톱은 "
        "그대로다(느슨해지지 않는다)."
    ),
    "mae_price": (
        "최저 관측가도 틱 상태다 — 저널 관측가의 최소(=참값의 상한)로 복원한다. 정산 excursion "
        "보고에만 쓰이고 어떤 판정도 읽지 않는다."
    ),
    "last_price": "마지막 폴 관측가는 사건이 아니다 — 저널의 마지막 관측가로 복원한다.",
    "last_quote_trading_date": (
        "무시세 stale 판정의 anchor. 저널 마지막 사건의 거래일로 복원한다(실제보다 새로우므로 "
        "강제청산이 늦춰질 뿐 앞당겨지지 않는다)."
    ),
    "last_price_phase": (
        "그 mark 를 어느 세션에서 봤는지는 사건이 아니다 — **None(미확인)** 으로 복원한다. "
        "그러면 ``force_close_stale`` 이 청산하지 않고 유예한다(정규장에 존재한 적 없는 가격으로 "
        "청산하지 않는다 = 보수)."
    ),
    "runner_swing_low": (
        "장중 승격된 구조 스윙은 틱 상태다 — 진입 시 확정 스윙(``swing_low_at_entry``)으로 "
        "되돌린다. 구조 트레일 후보가 낮아질 뿐이고 현재 스톱은 저널값 그대로다."
    ),
}

#: 저널이 결정하지 못하는 **북 수준** 필드 → 보수 기본값의 근거.
UNRECOVERABLE_BOOK_FIELDS: dict[str, str] = {
    "pending": (
        "미체결 사다리 leg 의 등록은 원장 사건이 아니다(체결돼야 FILL 이 남는다) — 빈 목록으로 "
        "복원한다. 그러면 복원 직후 체결이 구조적으로 0 이고, 러너가 그날 후보 파일로 다시 "
        "등록할 때만 계획이 산다(재진입 차단 쪽)."
    ),
    "consumed_plan_ids": (
        "체결로 소비된 plan_id 는 FILL payload 에서 복원된다. **무효화 reap 로 소비된** 계획은 "
        "원장 사건이 없어 복원 불가다 — 그 계획은 복원 후 같은 거래일에 재등록될 수 있다"
        "(유일한 비보수 잔여. 다른 거래일이면 D-day 계약상 무해)."
    ),
}

#: 저널이 이 키들을 싣기 시작한 뒤(DK-19)에만 청산 좌표가 복원된다. 구 레코드는 이 좌표가 없어
#: **포지션을 복원하지 않는다** — target/보유상한을 지어내면 없는 익절이나 없는 time-stop 이
#: 원장에 생긴다(그게 정확히 이 도구가 막으려는 것이다).
REQUIRED_PLAN_COORDINATE_KEYS: tuple[str, ...] = ("plan_target", "plan_time_stop_sessions")


@dataclass
class UsShadowReplayResult:
    """저널 리플레이 1회의 결과(순수 — 파일을 모른다).

    ``positions`` = 복원된 열린 포지션 · ``blocked`` = 복원을 **거부한** trade_id 와 그 사유
    (청산 좌표 결손) · ``unrecoverable`` = 복원은 했으나 보수 기본값으로 채운 필드 목록.
    """

    positions: dict[str, UsShadowPosition] = field(default_factory=dict)
    realized_net_usd_total: float = 0.0
    consumed_plan_ids: dict[str, str] = field(default_factory=dict)
    closed_trade_ids: tuple[str, ...] = ()
    open_trade_ids: tuple[str, ...] = ()
    blocked: dict[str, tuple[str, ...]] = field(default_factory=dict)
    #: 좌표 결손으로 **복원하지 않은** 포지션의 부분 재구성(진단 전용). 사람이 "그때 무엇을 얼마에
    #: 들고 있었나"를 볼 수 있어야 유실 분류가 근거 있는 판정이 된다. ``to_book_doc()`` 은 이것을
    #: 절대 싣지 않는다 — placeholder 좌표(target=0)가 관리 격자에 들어가면 안 된다.
    blocked_positions: dict[str, UsShadowPosition] = field(default_factory=dict)
    unrecoverable: dict[str, tuple[str, ...]] = field(default_factory=dict)
    notes: tuple[str, ...] = ()

    @property
    def complete(self) -> bool:
        """청산 좌표 결손으로 버린 포지션이 없는가(= 이 재구성을 적용해도 되는가)."""
        return not self.blocked

    def to_book_doc(self) -> dict[str, Any]:
        """``UsShadowBook.persist()`` 와 **같은 문서**(v2). pending 은 항상 빈 목록이다."""
        return {
            "schema_version": "us_shadow_book.v2",
            "pending": [],
            "positions": {sym: p.to_dict() for sym, p in self.positions.items()},
            "realized_net_usd_total": self.realized_net_usd_total,
            "consumed_plan_ids": dict(self.consumed_plan_ids),
        }


def _replay_sort_key(indexed: tuple[int, TradeEvent]) -> tuple[str, int]:
    """(ts, 원본 순서) — 같은 tick 의 ENTRY_SNAPSHOT→FILL 순서를 저널이 쓴 그대로 보존한다."""
    index, event = indexed
    return (str(event.ts), index)


def _replay_trading_date(ts: str) -> str:
    """사건 시각 → 미 거래일. 러너가 쓰는 것과 **같은 함수**(``market_trading_date("US", now)``)라
    파생이 아니라 동일 계산이다 — 진입 체결은 구조적으로 정규장에서만 나므로 이 값은 그 tick 의
    ``trading_date`` 와 같다. 파싱 실패는 빈 문자열(추정 금지)."""
    try:
        return market_trading_date("US", datetime.fromisoformat(str(ts).replace("Z", "+00:00")))
    except (TypeError, ValueError):
        return ""


def _stop_seq_from_event_id(event_id: str, fallback: int) -> int:
    """``<trade_id>:stop:<n>`` 의 n. 형식이 다르면 fallback(러닝 카운터)."""
    tail = str(event_id).rsplit(":", 1)[-1]
    try:
        return int(tail)
    except ValueError:
        return fallback


def _replay_float_or_none(raw: object) -> float | None:
    if isinstance(raw, bool) or not isinstance(raw, (int, float)):
        return None
    value = float(raw)
    return value if math.isfinite(value) else None


def replay_journal(
    events: Sequence[TradeEvent],
    *,
    cost_model: UsCostModel | None = None,
) -> UsShadowReplayResult:
    """``trade_events-*.jsonl`` 의 TradeEvent 열 → 그 시점 :class:`UsShadowBook` 상태(순수·무IO).

    비용·평단·상태 전이는 **책의 변이 경로와 같은 산술을 같은 순서로** 다시 적용한다
    (``realized_net_usd``/``realized_costs_usd`` · 증분 평단 갱신) — 근사가 아니라 재적용이라
    ``to_book_doc()`` 가 ``persist()`` 문서와 필드 단위로 일치한다(잠금 = 왕복 테스트
    ``tests/unit/test_us_shadow_book.py::TestJournalReplay``). 일치하지 않는 것은
    :data:`UNRECOVERABLE_POSITION_FIELDS`/:data:`UNRECOVERABLE_BOOK_FIELDS` 에 열거된
    **틱 관측**뿐이고, 그 목록은 결과 객체가 그대로 돌려준다.
    """
    cost = cost_model or UsCostModel()
    result = UsShadowReplayResult()
    notes: list[str] = []
    observed: dict[str, list[float]] = {}          # trade_id -> 관측가(하한/상한 산출)
    last_event_ts: dict[str, str] = {}
    closed: list[str] = []
    missing_coords: dict[str, tuple[str, ...]] = {}
    by_trade: dict[str, UsShadowPosition] = {}     # trade_id -> position(심볼 키는 마지막에)

    for _index, event in sorted(enumerate(events), key=_replay_sort_key):
        payload = event.payload if isinstance(event.payload, dict) else {}
        trade_id = str(event.trade_id)
        last_event_ts[trade_id] = str(event.ts)

        if event.event_type is TradeEventType.ENTRY_SNAPSHOT:
            feature = payload.get("feature_snapshot")
            feature = feature if isinstance(feature, dict) else {}
            meta = feature.get("entry_meta")
            meta = meta if isinstance(meta, dict) else {}
            # 청산 좌표 결손은 **여기서 버리지 않는다**: 이미 종결된 거래는 좌표 없이도 완전히
            # 되감기고(청산 사건이 전부 원장에 있다) 그 net 은 북 총계에 들어가야 한다. 좌표가
            # 필요한 것은 "계속 열려 있을 포지션"뿐이라, 판정은 마지막에 한다(아래 blocked).
            missing = tuple(k for k in REQUIRED_PLAN_COORDINATE_KEYS if meta.get(k) is None)
            if missing:
                missing_coords[trade_id] = missing
            lineage = feature.get("llm_selection")
            by_trade[trade_id] = UsShadowPosition(
                trade_id=trade_id,
                symbol=str(payload.get("symbol") or ""),
                strategy_id=str(payload.get("strategy_id") or ""),
                playbook=str(payload.get("setup_archetype") or ""),
                qty=0,
                avg_price=0.0,
                stop=float(payload.get("initial_stop_price_krw") or 0.0),
                initial_stop=float(payload.get("initial_stop_price_krw") or 0.0),
                # 결손이면 placeholder 를 넣되 그 포지션은 아래에서 **버려진다**(열린 채로
                # 내보내면 지어낸 좌표가 관리 격자에 들어간다).
                target=_replay_float_or_none(meta.get("plan_target")) or 0.0,
                time_stop_sessions=(
                    int(meta["plan_time_stop_sessions"])
                    if isinstance(meta.get("plan_time_stop_sessions"), int)
                    and not isinstance(meta.get("plan_time_stop_sessions"), bool)
                    else 0
                ),
                entry_trading_date=_replay_trading_date(payload.get("entry_decision_ts") or ""),
                entry_ts=str(payload.get("entry_decision_ts") or event.ts),
                market=str(payload.get("market") or Market.UNKNOWN.value),
                initial_risk_per_share=_replay_float_or_none(
                    payload.get("initial_risk_per_share_krw")
                ),
                target_qty=(
                    int(payload["target_qty"])
                    if isinstance(payload.get("target_qty"), int)
                    and not isinstance(payload.get("target_qty"), bool)
                    else None
                ),
                approval_lineage=dict(lineage) if isinstance(lineage, dict) else {},
                atr_at_entry=_replay_float_or_none(meta.get("atr_at_entry")),
                swing_low_at_entry=_replay_float_or_none(meta.get("swing_low_at_entry")),
                runner_swing_low=_replay_float_or_none(meta.get("swing_low_at_entry")),
                plan_provenance=tuple(meta.get("plan_provenance") or ()),
                plan_cost_r=_replay_float_or_none(meta.get("plan_cost_r")),
            )
            result.unrecoverable[trade_id] = tuple(UNRECOVERABLE_POSITION_FIELDS)
            continue

        pos = by_trade.get(trade_id)
        if pos is None:
            if trade_id not in closed:
                notes.append(f"ORPHAN_EVENT: {event.event_type.value} trade_id={trade_id}")
            continue

        if event.event_type is TradeEventType.FILL and payload.get("exit_tier") is None:
            qty = int(payload.get("qty") or 0)
            price = float(payload.get("price_krw") or 0.0)
            arrival = float(payload.get("observed_price_usd") or price)
            if qty <= 0:
                notes.append(f"ENTRY_FILL_QTY_INVALID: {trade_id}")
                continue
            if pos.entry_filled_qty == 0:
                pos.avg_price = price
                pos.qty = qty
                pos.entry_arrival_notional = arrival * qty
                pos.entry_filled_qty = qty
                pos.entry_arrival_price = arrival
            else:
                new_qty = pos.qty + qty
                pos.avg_price = (pos.avg_price * pos.qty + price * qty) / new_qty
                pos.qty = new_qty
                pos.entry_arrival_notional += arrival * qty
                pos.entry_filled_qty += qty
                pos.entry_arrival_price = pos.entry_arrival_notional / pos.entry_filled_qty
            plan_id = payload.get("plan_id")
            if isinstance(plan_id, str) and plan_id:
                result.consumed_plan_ids.setdefault(plan_id, _replay_trading_date(event.ts))
            observed.setdefault(trade_id, []).append(arrival)
            continue

        if event.event_type is TradeEventType.FILL:   # 청산 leg
            qty = int(payload.get("qty") or 0)
            exit_price = float(payload.get("price_krw") or 0.0)
            arrival = float(payload.get("observed_price_usd") or exit_price)
            if qty <= 0:
                notes.append(f"EXIT_FILL_QTY_INVALID: {trade_id}")
                continue
            net = realized_net_usd(pos.avg_price, exit_price, qty, cost)
            commission, sec_fee, taf = realized_costs_usd(pos.avg_price, exit_price, qty, cost)
            result.realized_net_usd_total += net
            pos.realized_net_usd_sum += net
            pos.realized_commission_usd_sum += commission
            pos.realized_sell_fee_usd_sum += sec_fee + taf
            pos.closed_qty_sum += qty
            pos.exit_notional_sum += exit_price * qty
            pos.exit_arrival_notional_sum += arrival * qty
            pos.qty -= qty
            tier = str(payload.get("exit_tier") or "")
            if pos.qty > 0 and tier == ExitTier.TP1.value:
                pos.state = US_STATE_TP1_LOCKED
            elif pos.qty > 0 and tier == ExitTier.TP2.value:
                pos.state = US_STATE_RUNNER
            observed.setdefault(trade_id, []).append(arrival)
            continue

        if event.event_type is TradeEventType.STOP_MOVED:
            new_stop = payload.get("new_stop")
            if isinstance(new_stop, (int, float)) and math.isfinite(float(new_stop)):
                pos.stop = float(new_stop)
            pos.stop_move_seq = _stop_seq_from_event_id(event.event_id, pos.stop_move_seq + 1)
            continue

        if event.event_type is TradeEventType.TRADE_CLOSED:
            closed.append(trade_id)
            by_trade.pop(trade_id, None)
            result.unrecoverable.pop(trade_id, None)
            continue

    for trade_id, pos in by_trade.items():
        marks = observed.get(trade_id) or [pos.avg_price]
        pos.mfe_price = max([*marks, pos.avg_price])
        pos.mae_price = min([*marks, pos.avg_price])
        pos.last_price = marks[-1]
        pos.last_quote_trading_date = _replay_trading_date(last_event_ts.get(trade_id, ""))
        pos.last_price_phase = None    # 미확인 — 강제청산 유예(보수)
        if trade_id in missing_coords:
            # 열린 채 남았는데 계획 청산 좌표가 원장에 없다 — 지어내면 없는 익절이나 없는
            # time-stop 이 생긴다. 복원하지 않고 이름으로 보고한다(LOST_TO_CRASH 판정 입력).
            result.blocked[trade_id] = missing_coords[trade_id]
            result.blocked_positions[trade_id] = pos
            result.unrecoverable.pop(trade_id, None)
            continue
        if pos.qty <= 0:
            # 청산 leg 합이 진입 합과 같은데 TRADE_CLOSED 가 없는 모양(크래시 중간 상태) —
            # 열린 포지션으로 되살리면 수량 0 짜리 유령이 생긴다.
            notes.append(f"ZERO_QTY_OPEN_TRADE_DROPPED: {trade_id}")
            result.unrecoverable.pop(trade_id, None)
            continue
        result.positions[pos.symbol] = pos
    result.open_trade_ids = tuple(sorted(p.trade_id for p in result.positions.values()))
    result.closed_trade_ids = tuple(closed)
    result.notes = tuple(notes)
    return result
