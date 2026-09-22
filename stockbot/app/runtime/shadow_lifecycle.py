"""flow/10 D0 — faithful-shadow 반사실 진입 라이프사이클 (observe_loop 청산경로의 진입 측·D0-S1).

``observe_loop`` (런처 ``MODE=shadow`` · **주문 0**) 가 ``would_trigger`` 한 후보에 대해 **반사실
(counterfactual) 포지션** 을 가짜 호가창 없이 **실관측가** 로 열고, 진입 :class:`TradeEvent`
(ENTRY_SNAPSHOT/FILL) 를 counterfactual 파티션의 ``trade_events.jsonl`` 로 흘린다. 관리·청산(STOP_MOVED/
EXIT_SIGNAL/TRADE_CLOSED) = D0-S2, observe_loop 패스 배선 = D0-S3.

설계 불변식 (flow/10/plan/03 · order-path 인접 · 주문 0):
  - **주문 0**: 이 모듈은 order client/broker 를 일절 보유/호출하지 않는다(반사실 = 실관측가 기록뿐).
  - **counterfactual 파티션 전용**: writer 는 counterfactual log_dir 만 받는다(paper 원장 무접촉 — run_mode
    V2 dual-ledger 死 방화벽). observe 가 COUNTERFACTUAL 파티션으로 부팅(D0-S3)한 뒤 그 log_dir 을 받는다.
  - **결정론**: trade_id/event_id 는 wall-clock/random 없이 (run_id, symbol, seq)·fill 데이터에서 도출.
  - **fail-soft**: emit 실패가 관찰을 죽이지 않는다(per-event try → honest 로그 + skip). 호출부(observe
    패스, D0-S3)도 전체를 try/except 로 감싼다(이중·관찰 보호 우선).
  - **honest-None / 충실한 거울**: D0 는 진입 경로만(관리·청산=S2). ``setup_archetype`` 은 shadow 가 candidate
    를 직접 보유하므로 sleeve-aware primary(F2·구 레코드 [0] fallback)를 **native stamp**(order_loop sink 는
    candidate 부재로 None 이던 것 — faithful-shadow 의 이점). 비용/net = D2 · git_sha policy_version = D5.

trade_id = ``f"{run_id}:{symbol}:{seq}"`` (재진입 = 새 seq = 새 trade_id · in-session 페어링 · cross-restart/
swing 페어링 = D7). 종목당 동시 1 반사실 포지션(order_loop already-managed 게이트 거울).
"""

from __future__ import annotations

import logging
import math
import shutil
import time
from collections.abc import Callable, Iterable, Mapping
from dataclasses import dataclass, field, replace
from datetime import datetime
from pathlib import Path
from typing import ClassVar, cast

from stockbot.entry.entry_decider import TriggerIntent
from stockbot.entry.loose_entry import build_loose_tranche_plan
from stockbot.entry.tranche_plan import (
    TrancheLeg,
    TranchePlan,
    TranchePlanError,
    TrancheStatus,
    TrancheTrigger,
)
from stockbot.entry.watch.entry_confirm import candidate_is_breakout
from stockbot.execution.brokers.shadow_broker import PaperBroker, PaperBrokerParams, Side
from stockbot.learning.deny_ledger import DenyLedger, build_deny_record
from stockbot.learning.exit_attribution import TradeJournalWriter, map_exit_reason
from stockbot.markets.kr.calendar.market_session import TradingDayCalendar
from stockbot.markets.kr.cost_model import (
    DEFAULT_KR_COST,
    KrCostModel,
    realized_costs_krw,
)
from stockbot.markets.kr.kr_tick import round_to_kr_tick
from stockbot.markets.kr.signals.dart_disclosure import DisclosureAssessment
from stockbot.portfolio.capital_accounting import (
    NAV_BASIS_KR_PLUS_US,
    US_SIDE_ABSENT,
    ShadowSideTotals,
    UsSideOverlay,
    us_side_overlay_krw,
    us_side_untrusted_overlay,
)
from stockbot.position.anticipatory_exit import (
    AnticipatoryParams,
    AnticipatoryState,
    evaluate_anticipatory_exit,
)
from stockbot.position.close_confirm_break import (
    CloseConfirmParams,
    close_confirm_window_due,
)
from stockbot.position.keys import (
    make_position_key,
    split_position_key,
    symbol_of_key,
)
from stockbot.position.ladder_forecast_gate import (
    evaluate_ladder_forecast,
    should_allow_ladder_leg_add,
    should_reap_volume_gone_forecast,
)
from stockbot.position.models import (
    ManageContext,
    ManageParams,
    Position,
    PositionAction,
    PositionError,
    PositionState,
)
from stockbot.position.news_invalidation import (
    NewsInvalidationParams,
    evaluate_news_invalidation,
)
from stockbot.position.position_manager import PositionManager
from stockbot.position.stop_manager import pyramid_new_stop
from stockbot.position.time_stop import resolve_trading_days_held
from stockbot.risk.portfolio_allocator import allocator_cap_for_entry
from stockbot.risk.portfolio_gates import (
    cumulative_drawdown_breached,
    daily_loss_breached,
    gross_exposure_breached,
    portfolio_heat_breached,
    risk_flag_blocked,
    rr_too_low,
    stale_danger_zone,
    stop_width_breached,
    symbol_committed_notional_krw,
    symbol_notional_cap_breached,
    unrealized_mark_krw,
)
from stockbot.risk.review_agenda import (
    KIND_CUMULATIVE_DRAWDOWN,
    KIND_DAILY_LOSS,
    ReviewAgendaLedger,
    ReviewAgendaRecord,
)
from stockbot.risk.risk_engine import RiskParams
from stockbot.scenario.invalidation import (
    ScenarioVerdict,
    decide_scenario_verdict,
    evaluate_candidate_invalidation,
)
from stockbot.scenario.trade_plan import (
    LadderPlacement,
    build_ladder_plan,
    build_retest_ladder_plan,
    place_dynamic_ladder,
)
from stockbot.shared.contracts.candidate_schema import CandidateItem, KeyLevels
from stockbot.shared.contracts.event_reasons import (
    EventReason,
    exit_event_reason,
    manage_event_reason,
)
from stockbot.shared.contracts.event_reasons import clean_facts as _clean_facts
from stockbot.shared.contracts.event_reasons import reason_stamp as _reason_stamp
from stockbot.shared.contracts.feed_models import (
    FillFidelity,
    PriceLimitState,
    PriceSnapshot,
    classify_price_limit_state,
    l1_executable_qty,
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
    make_event_id,
)
from stockbot.shared.quant.limit_reaper import (
    ReapParams,
    ReapTrigger,
    decide_stale_timeout,
    decide_support_lost,
)
from stockbot.shared.quant.risk_sizer import (
    RiskSizer,
    SizingParams,
    classify_market_cap_tier,
    load_sizing_params,
)
from stockbot.shared.quant.slippage import DEFAULT_MAX_PARTICIPATION_PCT
from stockbot.shared.quant.trade_attribution import Excursions, compute_pnl_attribution
from stockbot.shared.utils.atomic_json import (
    JSON_STATE_READ_ERRORS,
    read_json_or_none,
    write_json,
)
from stockbot.shared.utils.env_loader import Settings
from stockbot.shared.utils.policy_lineage import PolicyLineage
from stockbot.shared.utils.time_utils import (
    is_expired,
    is_kr_manage_session,
    market_trading_date,
    parse_iso_or_none,
    utc_now,
)
from stockbot.strategies.entry_gate import resolve_entry_gate
from stockbot.strategies.strategy_spec import (
    resolve_strategy,
    select_primary_playbook,
    setup_playbook_for_strategy,
)
from stockbot.structure.level_map import build_structures_below

log = logging.getLogger(__name__)

# 체결 모델 revision. DK-18 S1② 후속(2026-09-03)으로 v2 -> v3 승격: leg 체결가가 "무조건 계획가"에서
# "등록 후 관측된 위->아래 관통이 확인된 leg 만 계획가"로 바뀌었다. 구 표본의 LIMIT_TOUCH 는 검증되지
# 않은 계획가 체결이라 신 표본과 같은 어휘를 쓰지만 의미가 다르다 — 성과 코호트는 이 revision 으로만
# 가른다(execution_condition 으로는 갈리지 않는다).
_SHADOW_FILL_MODEL_REVISION = "kr_l1_counterfactual.v3"
_SHADOW_FILL_LATENCY_BASIS = "UNMEASURED_POLL_TO_SYNTHETIC_FILL"

# D7 durable 페어링: 재시작/overnight 진입의 청산이 trade_id 를 잃어 orphan 되지 않도록, in-memory book 을
# counterfactual 파티션에 영속(boot 복원). 파일명은 trade_events.jsonl 과 같은 파티션(gitignored logs/**).
_BOOK_FILENAME = "shadow_book.json"

#: STR-15 kill/일손실 미체결 진입 회수의 원장 사유 — live(``order_loop.KILL_CANCEL_TRIGGER``)와
#: **같은 어휘**여야 두 레인의 회수 사건을 한 축으로 센다. US shadow 는 이 회수를 하지 않는다:
#: 그쪽은 kill 중에도 leg 을 남겨 "막히지 않았다면 체결됐을 기회"를 deny 원장에 적는 측정 레인이고
#: (``us_shadow_book`` 진입 hold + ``UsEntryDenyLedger``), D-day 경계에서 어차피 회수된다.
HALT_CANCEL_TRIGGER = "kill_cancel"

# F2 슬라이스 ③-a: shadow 포지션 정체성 = (symbol, strategy_id) 복합키. book 3딕셔너리(positions/
# pending_limits/plans)는 이 복합키 문자열로 재키잉된다 — 한 종목이 서로 다른 setup(전략)으로 별개
# 트레이드를 갖는 배관(watcher 복수 순회·공존 개방)의 substrate. 키 primitive(make/split/symbol_of)는
# live(order_loop·position_store)와 공유하는 중립 경량 모듈 ``stockbot.position.keys`` 로 승격(공존 live
# 슬라이스 A) — live 가 shadow 를 import 하지 않게 한다(단방향 의존). ``_symbol_of`` 는 이 모듈의 기존
# 호출부 호환용 로컬 alias(로직 무변). 구분자 '|' 는 KR 6자리 종목코드(숫자)·US 종목(영숫자)·strategy_id
# (``S\d+_\w+``) 어디에도 없어 무충돌.
_symbol_of = symbol_of_key


def _as_int(value: object) -> int:
    """Narrow a JSON-decoded ``object`` to ``int`` for a D7 persisted-field coercion.

    ``int()``/``float()`` on an untyped ``dict[str, object]`` value is exactly the runtime
    narrowing D7 (de)serialization performs — every call site here is inside a Position
    reconstruction whose ``__post_init__`` re-validates the result and whose caller catches
    the failure — the stdlib overloads just don't accept ``object`` statically.
    """
    return int(value)  # type: ignore[call-overload,no-any-return]


def _as_float(value: object) -> float:
    """See ``_as_int``: same runtime-validated narrowing, for ``float`` fields."""
    return float(value)  # type: ignore[arg-type]


def setup_candidate_map(candidates: Iterable[CandidateItem]) -> dict[str, CandidateItem]:
    """W1-C2 F2(grok/codex S2): 사다리 무효화 게이트 입력 후보를 **(symbol, strategy_id) 복합키**로
    키잉한다(first-wins). symbol 단일키 first-wins 는 같은 심볼 공존 setup 에 타 setup 후보(무효화
    토큰·기하)를 오주입해 건강한 arm 오철회/죽은 arm 생존을 만든다. 후보의 setup 축 =
    ``allowed_playbooks``(각 playbook 의 등록 strategy_id) — 트리거/plan 의 ``strategy_id`` 스탬프와
    같은 ``resolve_strategy`` SSOT 이므로 매핑이 구조적으로 일치한다. 미등록 playbook 은 skip(그
    strategy 의 트리거가 애초 존재 불가 — 좀비 차단 게이트와 동형). 소비 = order_tick(live 6b)·
    observe ``_tick_plan``(shadow 7b) — 미스(스캔 드랍/전략 불일치) = 게이트 fail-open."""
    out: dict[str, CandidateItem] = {}
    for c in candidates:
        for pb in c.allowed_playbooks:
            spec = resolve_strategy(pb)
            if spec is not None:
                out.setdefault(make_position_key(c.symbol, spec.strategy_id), c)
    return out


def _restore_composite_key(symbol: str, provenance: dict[str, object]) -> str | None:
    """복원된 pending/plan 의 provenance 에서 (symbol, strategy_id) 복합키를 재구성. strategy 해석은
    ``_open`` 과 **동일 SSOT**(prov["primary_playbook"] 우선·부재 시 allowed_playbooks[0] fallback →
    resolve_strategy)라 leg1 체결 position 의 복합키와 정확 일치. strategy None(구 오염·좀비) = None
    (호출부가 honest skip). import 은 함수 상단이 아닌 모듈-레벨(``resolve_strategy``·이미 import됨)."""
    _pbs = provenance.get("allowed_playbooks") or []
    _primary = provenance.get("primary_playbook") or (str(_pbs[0]) if _pbs else None)  # type: ignore[index]
    _spec = resolve_strategy(str(_primary)) if _primary else None
    if _spec is None:
        return None
    return make_position_key(symbol, _spec.strategy_id)

# 반사실 사이징 기본 R 예산(원). nominal fixed-R = floor(budget / per_share_risk) — risk_sizer 핵심식
# (risk_sizer.py:13)을 equity/tier/cap 없이 재현(shadow 는 실 계좌 자본 없음). cohort 지표는 R-multiple
# 기반(qty-독립·scale-invariant·trade_journal_cohort.py:72)이라 nominal 값은 측정 노브일 뿐 edge 에 무영향.
DEFAULT_SHADOW_RISK_BUDGET_KRW: float = 100_000.0


@dataclass(frozen=True)
class ShadowSizingContext:
    """Mode-independent plan projection context shared by shadow, scan, and re-intake."""

    risk_budget_krw: float
    account_equity: float
    sizing_params: SizingParams


def nominal_equity_for_shadow_budget(
    risk_budget_krw: float, sizing_params: SizingParams
) -> float:
    """Shadow nominal equity SSOT: make its configured 1R budget equal risk-per-trade percent."""
    if not math.isfinite(risk_budget_krw) or risk_budget_krw <= 0.0:
        raise ValueError(f"risk_budget_krw must be finite > 0, got {risk_budget_krw!r}")
    return risk_budget_krw * 100.0 / sizing_params.risk_per_trade_pct


def load_shadow_sizing_context(settings: Settings) -> ShadowSizingContext:
    """Load the exact shadow entry budget/equity sources for trade-inert plan projection."""
    sizing_params = load_sizing_params(settings)
    risk_budget_krw = settings.get_float(
        "SHADOW_RISK_BUDGET_KRW", DEFAULT_SHADOW_RISK_BUDGET_KRW
    )
    return ShadowSizingContext(
        risk_budget_krw=risk_budget_krw,
        account_equity=nominal_equity_for_shadow_budget(risk_budget_krw, sizing_params),
        sizing_params=sizing_params,
    )

# Resting-limit (PULLBACK_LIMIT) stale horizon. A pullback LIMIT that never fills must be reaped so it
# (a) does not occupy a gross/dedup commitment slot forever and (b) — since the book persists (D7) —
# does not survive into the NEXT trading day and fill at a stale anchor (decide_stale_timeout reaps a
# yesterday-armed limit on the first poll today). 23400s = the KR continuous session (09:00-15:20 ~ 6.5h)
# → an intraday pullback gets the whole session, then is reaped by day end. ⚠️ MODEL PARAMETER, not a
# verified KIS resting-limit lifetime (order_loop's true resting/expiry — L3 — is probe-gated/deferred;
# this shadow models the INTENDED resting-limit strategy AHEAD of that wiring). env SHADOW_LIMIT_TIMEOUT_SEC
# tunes it; forward measurement informs the value (원칙 G — measure before trusting).
DEFAULT_SHADOW_LIMIT_TIMEOUT_SEC: float = 23_400.0

# D3(사다리) 기본 배분·앞당김 임계(prior — shadow cohort 조정 대상). qty 배분 = 50/50(비증가 = anti-
# martingale·build_tranche_plan 이 기계 강제). structure_buffer_atr = D0 와 동일 버퍼(plan_stop =
# zone_lo - bufferxATR). early_rvol_min = 2차 앞당김 거래량 게이트(무거래량 반등 앞당김 차단).
# 50/50 = 유일 직접 실증(QuantifiedStrategies averaging-down SPY 1993~: 승률 74→83%·PF 2.0→3.1·
# MDD 23→17%); 60/40 은 실증 부재 → env TRANCHE_SPLIT="60,40" A/B 후보(오버라이드 가능·parse_tranche_split).
DEFAULT_TRANCHE_SPLIT: tuple[float, float] = (50.0, 50.0)
DEFAULT_EARLY_TRANCHE_RVOL_MIN: float = 1.5
DEFAULT_STRUCTURE_BUFFER_ATR: float = 0.4
# owner 2026-07-21 설계⑤: leg1-leg2 최소 간격(ATR 배수) — 미달이면 build_ladder_plan/build_retest_
# ladder_plan 이 사다리를 불성립시켜 단일 진입(전액 예산)으로 폴백한다. trade_plan._LADDER_MIN_GAP_ATR
# 과 같은 prior 값(0.25 = 가장 얕은 leg1 ATR 폴백 배수 k1=0.5 의 절반) — 별도 모듈 상수로 두되(구조
# _K_STOP_ATR/DEFAULT_STRUCTURE_BUFFER_ATR 선례와 동형) env(LADDER_MIN_GAP_ATR)로 실측 보정한다.
DEFAULT_LADDER_MIN_GAP_ATR: float = 0.25
# 2차 앞당김 지지 확인: leg1 체결 후 최저 관측가가 zone 폭의 이 비율 이상 침투했어야(단발 꼬리 앞당김 차단).
_EARLY_PENETRATION_FRAC: float = 0.5

# S01-Q3(flow/13): 진입 provenance 에 gap 여부를 스탬프할 때 재사용하는 기존 candidate_type 토큰
# (candidate_schema.CANDIDATE_TYPES ⊇ "GAP_FOLLOW"). 신규 gap 신호 발명 금지 — 스캐너가 이미 emit 한 태그 재사용.
_GAP_CANDIDATE_TYPE = "GAP_FOLLOW"


def _orb_range_pct(prov: dict[str, object]) -> float | None:
    """5분 오프닝 레인지 폭을 레인지 하단 대비 %로 정규화(S01-Q3·측정 전용·진입 시점 동결·look-ahead-safe).

    스펙 'orb_range_pct = 5분 ORB 폭/시가'. 진입 provenance 엔 당일 시가 필드가 없어(key_levels 는
    orb_high/orb_low/*_15m 만) 5분 레인지 하단(``orb_low`` = 오프닝 레인지 base)을 분모로 쓴다 —
    scan-time key_levels 만 소비하는 순수 기하(진입가 비의존). 레벨 부재/비유한/orb_low<=0/degenerate
    (high<=low) → None(honest·날조 금지·기존 None 규약 동형)."""
    hi = prov.get("orb_high")
    lo = prov.get("orb_low")
    if not (isinstance(hi, (int, float)) and isinstance(lo, (int, float))):
        return None
    if not (math.isfinite(hi) and math.isfinite(lo)) or lo <= 0 or hi <= lo:
        return None
    return (hi - lo) / lo * 100.0


def _vs_orb15(prov: dict[str, object], entry_price: float) -> float | None:
    """진입가의 15분 레인지 대비 위치 (entry-orb_low_15m)/(orb_high_15m-orb_low_15m) (S01-Q3·측정 전용).

    <0 = 레인지 하단 이탈, 0~1 = 레인지 안, >1 = 레인지 상단 돌파. 15m 레벨 부재/비유한/degenerate
    (high<=low, 0분모) → None(honest). 진입가 비유한 → None. clamp 안 함(돌파/이탈 정도가 측정 축)."""
    hi = prov.get("orb_high_15m")
    lo = prov.get("orb_low_15m")
    if not (isinstance(hi, (int, float)) and isinstance(lo, (int, float))):
        return None
    if not (math.isfinite(hi) and math.isfinite(lo) and math.isfinite(entry_price)) or hi <= lo:
        return None
    return (entry_price - lo) / (hi - lo)


@dataclass(frozen=True)
class LadderParams:
    """D3 사다리 배분·앞당김 임계(env 주입·prior). weights = qty 배분(비증가 강제·build_tranche_plan)."""

    weights: tuple[float, ...] = DEFAULT_TRANCHE_SPLIT
    structure_buffer_atr: float = DEFAULT_STRUCTURE_BUFFER_ATR
    early_rvol_min: float = DEFAULT_EARLY_TRANCHE_RVOL_MIN
    # owner 2026-07-21 설계⑤: leg1-leg2 최소 간격(ATR 배수) — build_ladder_plan/build_retest_ladder_plan
    # 로 스레딩(trade_plan._LADDER_MIN_GAP_ATR 와 같은 prior 값).
    min_gap_atr: float = DEFAULT_LADDER_MIN_GAP_ATR

    def __post_init__(self) -> None:
        if len(self.weights) != 2:
            raise ValueError(f"LadderParams.weights must be 2 (1차/2차), got {self.weights!r}")
        if any(not (math.isfinite(w) and w > 0.0) for w in self.weights):
            raise ValueError(f"LadderParams.weights must be finite > 0, got {self.weights!r}")
        if self.weights[0] < self.weights[1]:
            raise ValueError(
                f"LadderParams.weights must be non-increasing (anti-martingale), got {self.weights!r}"
            )
        if not (math.isfinite(self.structure_buffer_atr) and self.structure_buffer_atr > 0.0):
            raise ValueError(
                f"LadderParams.structure_buffer_atr must be finite > 0, got {self.structure_buffer_atr!r}"
            )
        if not (math.isfinite(self.early_rvol_min) and self.early_rvol_min > 0.0):
            raise ValueError(
                f"LadderParams.early_rvol_min must be finite > 0, got {self.early_rvol_min!r}"
            )
        if not (math.isfinite(self.min_gap_atr) and self.min_gap_atr >= 0.0):
            raise ValueError(
                f"LadderParams.min_gap_atr must be finite >= 0, got {self.min_gap_atr!r}"
            )


def parse_tranche_split(raw: str | None) -> tuple[float, float]:
    """env TRANCHE_SPLIT="60,40" → (60.0, 40.0). None/빈값 = 기본 50/50(DEFAULT_TRANCHE_SPLIT). 형식/개수/
    부호 위반은 fail-loud(조용한 무효 배분 차단·boot 에서 잡힘). 비증가(anti-martingale)는
    LadderParams.__post_init__ 이 강제."""
    if raw is None or not raw.strip():
        return DEFAULT_TRANCHE_SPLIT
    parts = [p.strip() for p in raw.split(",") if p.strip()]
    if len(parts) != 2:
        raise ValueError(f"TRANCHE_SPLIT must be 'w1,w2' (2 weights), got {raw!r}")
    try:
        w1, w2 = float(parts[0]), float(parts[1])
    except ValueError as exc:
        raise ValueError(f"TRANCHE_SPLIT weights must be numbers, got {raw!r}") from exc
    return (w1, w2)


@dataclass
class PendingLimit:
    """An armed-but-unfilled counterfactual PULLBACK_LIMIT resting order (not yet a position).

    Mirrors order_loop's resting LIMIT: a PULLBACK_LIMIT trigger does NOT enter at the live price —
    it rests a buy limit at ``limit_price`` (the pullback anchor) and fills only when the observed price
    pulls back to <= that anchor (filled AT the anchor, the canonical limit fill — DD: not the lower
    observed tick, which would be look-back optimism). Sized on ``limit_price`` (per_share_risk =
    limit_price - stop), exactly as order_loop sizes a resting limit (order_loop.py:1987-1992). All
    fields are JSON-serializable; provenance is a dict that may nest one level (``entry_meta`` —
    conviction·llm_selection·external_context 스탬프) so the pending order persists (D7) and survives a
    restart. No trade_id yet — the entry IS the fill, so the trade_id is assigned when it fills.
    """

    symbol: str
    limit_price: float
    stop: float
    per_share_risk: float
    qty: int                    # unfilled remainder
    target_qty: int             # original order quantity (EntrySnapshot target)
    filled_qty: int
    fill_leg_seq: int
    submitted_at: str            # ISO tz-aware — decide_stale_timeout input
    provenance: dict[str, object]  # entry-snapshot provenance frozen at ARM time (look-ahead-safe)

    def __post_init__(self) -> None:
        # Contract re-validation (mirrors Position.__post_init__): a corrupt persisted pending (limit<=stop,
        # qty<=0, non-finite) raises here so _restore's try/except drops it (a malformed limit must not
        # occupy a committed slot until it silently fails at fill). Same invariant the arm guard enforces.
        if not (math.isfinite(self.limit_price) and math.isfinite(self.stop)
                and self.limit_price > self.stop > 0.0):
            raise ValueError(
                f"PendingLimit requires finite limit_price > stop > 0, "
                f"got limit={self.limit_price!r} stop={self.stop!r}"
            )
        if not (math.isfinite(self.per_share_risk) and self.per_share_risk > 0.0):
            raise ValueError(f"PendingLimit per_share_risk must be finite > 0, got {self.per_share_risk!r}")
        if self.qty < 1 or self.target_qty < 1 or self.filled_qty < 0:
            raise ValueError(f"PendingLimit qty must be >= 1, got {self.qty!r}")
        if self.qty + self.filled_qty != self.target_qty:
            raise ValueError("PendingLimit remaining + filled must equal target")


def _restore_opt_float(v: object) -> float | None:
    """복원용 안전 float — 구 book(키 부재)·malformed·비유한·bool = None(날조 0·never raise)."""
    if isinstance(v, bool) or not isinstance(v, (int, float)):
        return None
    f = float(v)
    return f if math.isfinite(f) else None


@dataclass
class ShadowPosition:
    """한 반사실 trade 의 in-memory 상태(진입 → 관리/청산까지 운반).

    ``closed_qty_sum``·``exit_notional_sum`` = 모든 청산 leg(TP1/TP2 부분 + 최종)의 누적 — 완전청산 시
    ClosedOutcome 이 trade 전체(전 leg)의 closed_qty·exit VWAP 을 기록(부분익절 winner ~0R 왜곡 차단·sink 동형).
    """

    position: Position
    trade_id: str
    entry_decision_ts: str  # 진입 패스의 관측 ts(iso, tz-aware) — holding_seconds 산출용
    # 진입 결정시점 관측가. EntrySnapshot과 동일 값을 book에도 보존해 완전청산 시
    # compute_pnl_attribution의 entry-arrival leg를 실제로 계산한다. 구 book은 None.
    entry_arrival_price: float | None = None
    # ENTRY_SNAPSHOT과 ClosedOutcome가 공유하는 거래 생애 고정 1R/주. 사다리는
    # 계획 총위험/목표수량, 단일 진입은 최초 체결가-초기스톱이다.
    initial_risk_per_share: float | None = None
    target_qty: int | None = None
    closed_qty_sum: int = 0
    exit_notional_sum: float = 0.0
    # F1① exit-side arrival(결정시점 관측가) notional 누적 — exit_notional_sum(slipped fill 기준)과 대칭.
    # 완전청산 시 exit_arrival_vwap = exit_arrival_notional_sum / closed_qty_sum → ClosedOutcome.
    # exit_arrival_price_krw(Perold IS 잔차 = fill_vwap - arrival_vwap 측정 센서 켜기). 구 파일(키 부재)
    # 복원 = 0.0 → 이후 leg 부터 재축적(부분 누락 시 vwap 왜곡 방지 게이트는 _build_closed_outcome 참조).
    exit_arrival_notional_sum: float = 0.0
    # 2.6-② stale-protection(order_loop _stale_protection 미러): 연속 blind(가격결손) 틱 수 + 마지막 관측가.
    # priced 틱마다 staleness=0·last_seen_price 갱신. 지속 blind ∧ last 가 stop 근처(danger zone)면 선제 flatten
    # (영구 OPEN·슬롯 누수 해소·청산 trade 기록; 단 DATA_STALE 는 alpha-excluded=order_loop 동형). far-from-stop=held.
    staleness: int = 0
    # F-7(F-6 미러): unpriced 에피소드 **시작 시각**(ISO) — 판정 축 = 경과 초(live blind_since 동형).
    # staleness 틱 카운터는 로깅·관측용 유지. priced 틱이 None 리셋. persist 라운드트립(구 파일 = None).
    blind_since: str | None = None
    last_seen_price: float | None = None
    # SH-2.4: 이 포지션 생애 동안 관측된 **최대 스냅샷 나이(초)**. manage 평가마다 snapshot.age_sec 의
    # running max. 청산 시 ClosedOutcome.max_data_age_seconds 로 영속 → stale 분포 측정 원천(현재 하드코딩
    # None 이던 필드 배선). 나이 미상(ts 파싱 불가)·상한 미배선은 갱신 안 함(fail-open·날조 0). D7 영속.
    max_data_age_sec_seen: float | None = None
    # 2.6-⑤ 결정론 exit leg 시퀀스: exit event_id 를 (trade_id, leg) 로 keying(가격-독립) → ①동일 (qty,price) 두
    # leg 충돌 방지 ②emit-before-persist 크래시 후 재시작 replay 가 같은 leg→같은 id→build_closed_trades dedup
    # (관측가 변동에도 이중계상 0). persist 실패 시 in-memory 증분 유실→재시작 후 replay 가 같은 seq 재생산(결정론).
    exit_leg_seq: int = 0
    # S0D-D1: 선제 손절 상태(연속 이탈 streak·breach 수·직전 below). priced 틱마다 전이. D7 영속(재시작
    # 시 conservative 재축적). structure_lo 는 position.structure_lo(진입 동결).
    anticipatory: AnticipatoryState = field(default_factory=AnticipatoryState)
    # M-7 time-stop: 이 포지션이 관측된 서로 다른 KR trading_date 집합. bars_held = len(seen)-1(진입일
    # =bar 0). look-ahead-free(과거·현재 관측만). ⚠️ "주말/휴일=미관측이라 자연 제외"라는 구 가정은
    # 러너 상시 가동(2026-08-01 앱=봇)에서 깨졌다 — 닫힌 장에도 동결 가격이 finite 로 관측돼 달력
    # 자정마다 유령 거래일이 가산됐다(SH-10 자정 오청산 실사고). 지금은 consider_manage_key 의
    # is_kr_manage_session 게이트(+ 휴장 달력)가 실세션 관측만 add 를 보장한다. D7 영속(재시작 시
    # 세션 카운트 보존). 구 book(필드 부재) 복원 = 빈 set → 첫 priced 틱부터 재축적.
    seen_trading_dates: set[str] = field(default_factory=set)
    # M-6 news-invalidation: 악재 공시 verdict 가 발동했으나 그 패스가 unpriced(가격 결손)라 청산을 집행
    # 못 한 경우의 pending 마커(악재 categories). 다음 priced 패스가 flush(FULL_EXIT). D7 영속(재시작
    # 생존 — 악재는 사라지지 않음). None = pending 없음. 구 book(필드 부재) 복원 = None.
    news_exit_pending: tuple[str, ...] | None = None
    # 슬라이스 D(표시 전용): 마지막 manage 판정이 실소비한 forecast attribution(ManageResult.
    # forecast_trace + 판정 시각). 대시보드 reasoning trace 소스 — 결정 로직 절대 미소비(관측 부산물).
    # D7 영속(재시작 후에도 마지막 사고과정 표시). 구 book(필드 부재) 복원 = None(honest 미표시).
    last_forecast: dict | None = None
    # 하한가 매수잔량 부재로 MARKET SELL 체결을 주장할 수 없을 때의 durable 청산 의도.
    # 원 포지션은 체결 전까지 그대로 유지하고, 거래 가능해진 priced tick 에서만 전이를 적용한다.
    pending_exit: PendingExit | None = None


@dataclass(frozen=True)
class PendingExit:
    """Shadow SELL 체결이 하한가 잠금으로 막힌 동안 보존할 결정론적 관리 전이."""

    reason: str
    exit_qty: int
    new_stop_loss: float
    new_qty_open: int
    new_high_water: float
    new_state: PositionState
    first_blocked_price: float
    created_at: str
    classified_exit_reason: ExitReason | None = None
    classified_exit_tier: ExitTier | None = None
    extra_signal_payload: dict[str, object] | None = None

    def to_dict(self) -> dict[str, object]:
        return {
            "reason": self.reason,
            "exit_qty": self.exit_qty,
            "new_stop_loss": self.new_stop_loss,
            "new_qty_open": self.new_qty_open,
            "new_high_water": self.new_high_water,
            "new_state": self.new_state.value,
            "first_blocked_price": self.first_blocked_price,
            "created_at": self.created_at,
            "classified_exit_reason": (
                self.classified_exit_reason.value
                if self.classified_exit_reason is not None else None
            ),
            "classified_exit_tier": (
                self.classified_exit_tier.value if self.classified_exit_tier is not None else None
            ),
            "extra_signal_payload": self.extra_signal_payload,
        }

    @classmethod
    def from_dict(cls, raw: object) -> PendingExit | None:
        if raw is None:
            return None
        if not isinstance(raw, dict):
            raise ValueError("pending_exit must be an object")
        pending = cls(
            reason=str(raw["reason"]),
            exit_qty=int(raw["exit_qty"]),
            new_stop_loss=float(raw["new_stop_loss"]),
            new_qty_open=int(raw["new_qty_open"]),
            new_high_water=float(raw["new_high_water"]),
            new_state=PositionState(str(raw["new_state"])),
            first_blocked_price=float(raw["first_blocked_price"]),
            created_at=str(raw["created_at"]),
            classified_exit_reason=(
                ExitReason(str(raw["classified_exit_reason"]))
                if raw.get("classified_exit_reason") is not None else None
            ),
            classified_exit_tier=(
                ExitTier(str(raw["classified_exit_tier"]))
                if raw.get("classified_exit_tier") is not None else None
            ),
            extra_signal_payload=(
                dict(raw["extra_signal_payload"])
                if isinstance(raw.get("extra_signal_payload"), dict) else None
            ),
        )
        if pending.exit_qty < 1 or pending.new_qty_open < 0:
            raise ValueError("pending_exit quantities are invalid")
        if not all(math.isfinite(v) and v > 0 for v in (
            pending.new_stop_loss,
            pending.new_high_water,
            pending.first_blocked_price,
        )):
            raise ValueError("pending_exit prices must be finite and positive")
        return pending


@dataclass
class ShadowPlan:
    """D3 진행 중 반사실 사다리(종목당 1). leg1=zone_hi·leg2=zone_lo (둘 다 resting PULLBACK_LIMIT·
    first_is_immediate=False)·plan_stop=zone_lo-bufferxATR. 조립·불변식(내림차순·비증가·plan_stop<모든 leg·1R)은 ``plan``
    (:class:`TranchePlan`)이 기계 강제. plan 이 있으면 그 심볼의 단일 pending 경로(``pending_limits``)는
    비활성(사다리가 자체 leg resting 을 관리). 체결·앞당김·reap 은 ``consider_plan`` 계열이 구동.

    provenance = 계획 생성 시점 동결(look-ahead-safe·ENTRY_SNAPSHOT/D7). trade_id = leg1 체결 시 배정
    (그 전엔 미체결 = None). zone_hi/zone_lo = 앞당김 50% 침투 판정 좌표(정렬 전 원 zone). early-pull
    tracking: min_price_since_leg1(최저 관측가·침투 판정), prev_price(직전 관측가·2연속 상승 판정).
    체결가 진실성 추적: seen_above_by_tranche(leg 별 위->아래 관통 여부 — 아래 필드 주석)."""

    plan: TranchePlan
    provenance: dict[str, object]
    submitted_at: str            # ISO — leg1·leg2 resting stale-reap horizon 기준(둘 다 PULLBACK_LIMIT)
    zone_hi: float
    zone_lo: float
    trade_id: str | None = None  # leg1 체결 시 배정(그 전엔 미체결)
    min_price_since_leg1: float | None = None  # 최저 관측가(50% 침투 게이트)
    prev_price: float | None = None            # 직전 관측가(2연속 상승 게이트)
    prev_up: bool = False                       # 직전 전이가 상승이었나(2연속 판정 누적)
    partial_filled_qty: dict[int, int] = field(default_factory=dict)
    fill_seq_by_tranche: dict[int, int] = field(default_factory=dict)
    # DK-18 S1② 체결가 정직화(2026-09-03 · US SB-4 ``seen_above`` 파리티): tranche_id -> **등록 이후**
    # 관측가가 그 leg 의 trigger **위**에서 프린트된 적이 있는가. **3상태**(F3 수리 2026-09-03):
    #   True      = 위->아래 관통 관측 = 진짜 resting touch -> 계획가(trigger) 체결이 정직하다.
    #   False     = 등록 시 각인된 초기값이고 그 뒤 위 프린트가 없었다 = 놓일 때부터 marketable ->
    #               그 계획가는 시장에 프린트된 적이 없으므로 관측가로 체결한다(``_fill_leg``).
    #   키 부재   = UNKNOWN. 이 플래그 도입 **전**에 등록돼 판정 이력이 없는 구 book 의 in-flight
    #               plan 뿐이다 -> 구 거동(계획가 체결)을 유지한다. 그 leg 들은 실제로 위에서 프린트된
    #               뒤 대기하던 진짜 resting 일 수 있는데 이를 False 로 강등하면 매수자에게 유리한
    #               관측가로 싸게 사서 P&L 을 낙관 편향시킨다(= 보수 방향은 계획가 쪽이다).
    # 새 plan 은 등록 시 전 leg 를 명시 False 로 각인하므로(``_finalize_ladder_plan``) 부재 상태는
    # 컷오버 시점의 in-flight plan 에서만 발생하고 그 plan 이 닫히면 영구 소멸한다.
    seen_above_by_tranche: dict[int, bool] = field(default_factory=dict)

    def __post_init__(self) -> None:
        qty_by_id = {leg.tranche_id: leg.qty for leg in self.plan.legs}
        for tranche_id, qty in self.partial_filled_qty.items():
            if tranche_id not in qty_by_id or qty < 0 or qty > qty_by_id[tranche_id]:
                raise ValueError("ShadowPlan partial fill quantity is invalid")
        if any(tranche_id not in qty_by_id or seq < 0
               for tranche_id, seq in self.fill_seq_by_tranche.items()):
            raise ValueError("ShadowPlan fill sequence is invalid")
        if any(tranche_id not in qty_by_id for tranche_id in self.seen_above_by_tranche):
            raise ValueError("ShadowPlan seen_above tranche id is invalid")


def _setup_playbook_for_plan(candidate: CandidateItem | None, key: str) -> str | None:
    """이 plan 이 무장된 **셋업의 playbook**(복합키의 strategy 축으로 해소).

    W2-8 규약: 무효화 기준선의 소유자는 plan 이 무장된 셋업이다 — 미투영 후보 뷰에서 primary 를
    재유도하면 형제 셋업의 구조 레벨로 armed leg 를 판정한다. 불일치·미해소 = None(honest-skip).
    """
    if candidate is None:
        return None
    return setup_playbook_for_strategy(candidate, split_position_key(key)[1])


def _remaining_leg_qty(sp_plan: ShadowPlan, leg: TrancheLeg) -> int:
    return max(0, leg.qty - sp_plan.partial_filled_qty.get(leg.tranche_id, 0))


def honest_leg_fill(
    sp_plan: ShadowPlan, leg: TrancheLeg, *, observed: float
) -> tuple[float, str]:
    """DK-18 S1② — 이 leg 의 정직 체결가와 체결조건(US SB-4 ``seen_above`` 파리티·순수 함수).

    ``observed`` = 이 틱 관측가(호출부가 유한 보장). 반환 가격 <= ``leg.trigger_price`` 가 불변식이라
    계획 리스크(qty x (trigger - plan_stop))를 넘지 않는다 = anti-martingale·1R 캡은 보수 방향으로만
    움직인다. 가격과 조건 라벨을 **한 판정에서** 함께 내 사후 fill-모델 감사축이 실제 판정과 어긋날 수
    없게 한다(가격 동률일 때 라벨만 어긋나는 이원화 차단). 어휘는 US ``us_shadow_book`` 와 동일 —
    새 어휘를 만들지 않는다.

    - ``LIMIT_TOUCH``: PULLBACK_LIMIT leg 이고 등록 후 관측가가 그 trigger **위**에서 프린트된 적이
      있다(``seen_above_by_tranche`` True) -> 위->아래 관통이므로 trigger 는 실제로 거래된 가격 ->
      계획가 체결.
    - ``LIMIT_TOUCH_ASSUMED``: 그 leg 의 판정 이력 자체가 없다(플래그 도입 전 등록된 구 book 의
      in-flight plan = 키 부재 UNKNOWN). 구 거동인 계획가 체결을 유지하되 **검증된 관통이 아님**을
      어휘로 분리한다 — 관측가로 강등하면 진짜 resting 이던 leg 를 시장가보다 싸게 사서 P&L 을 낙관
      편향시킨다. 성과 코호트에서 검증 표본과 섞이지 않게 라벨이 다르다.
    - ``MARKETABLE_LIMIT_AT_LAST``: IMMEDIATE leg(계획가가 아니라 관측가로 나가는 진입) 또는 등록 시
      False 로 각인된 뒤 위 프린트가 없었던 limit(시장가가 이미 trigger 아래라 그 계획가가 프린트된 적
      없음) -> 관측가 체결.
    """
    if leg.trigger is TrancheTrigger.PULLBACK_LIMIT:
        seen = sp_plan.seen_above_by_tranche.get(leg.tranche_id)  # None = UNKNOWN(구 book)
        if seen:
            return leg.trigger_price, "LIMIT_TOUCH"
        if seen is None:
            return leg.trigger_price, "LIMIT_TOUCH_ASSUMED"
    return min(leg.trigger_price, observed), "MARKETABLE_LIMIT_AT_LAST"


# 저장장애 degraded 임계: book 영속이 연속 이 횟수만큼 실패하면 **신규 노출만** 차단한다(관리·청산은
# 계속 — 포지션 방치가 더 위험). 부팅 probe 실패는 즉시 이 값으로 올린다(아래 __init__ 주석 참조).
_PERSIST_DEGRADED_THRESHOLD = 3
# degraded 복구 재확인 최소 간격(초). 게이트는 관찰 tick(기본 2s)마다·eligible setup 마다
# 평가되므로 매번 _persist() 를 시도하면 장애 지속 시 write 가 폭주한다(5차 검수). 실패한
# 저장을 초당 여러 번 재시도해도 얻는 게 없으므로 간격을 둔다 — 복구 감지가 최대 이만큼
# 늦어지는 대신 I/O 증폭이 사라진다.
_PERSIST_RECHECK_MIN_INTERVAL_SEC = 30.0


def merge_liquidity_stamp(
    prov: dict[str, object],
    liquidity_meta: Mapping[str, object] | None,
    sizing_stamp: Mapping[str, object] | None,
) -> None:
    """진입 provenance 의 ``entry_meta["liquidity"]`` 구획을 채운다(관측 전용·L1-3).

    두 조각을 합친다: ①결정 시점 분모 계보(``liquidity_meta`` = ADV 값·official/mixed/proxy —
    observe 가 산출) ②사이징 결과(``sizing_stamp`` = participation_pct·capped_by). 둘 다 없으면
    아무것도 쓰지 않는다(빈 dict 로 "측정했는데 값이 없다"고 위장하지 않는다). 이 구획은
    ENTRY_SNAPSHOT ``feature_snapshot["entry_meta"]["liquidity"]`` 로만 흐르고 수량·가격·판정에는
    닿지 않는다(order_loop 단일 진입 스탬프와 **같은 키 이름** — 사후 집계가 한 축).
    """
    merged: dict[str, object] = {}
    if liquidity_meta:
        merged.update(dict(liquidity_meta))
    if sizing_stamp:
        merged.update(dict(sizing_stamp))
    if not merged:
        return
    existing = prov.get("entry_meta")
    meta = dict(existing) if isinstance(existing, dict) else {}
    prior = meta.get("liquidity")
    meta["liquidity"] = {**(prior if isinstance(prior, dict) else {}), **merged}
    prov["entry_meta"] = meta


class ShadowBook:
    """would_trigger 후보 → 반사실 포지션 진입 + TradeEvent emit. in-memory 페어링 보유·전 emit fail-soft.

    log_dir = counterfactual 파티션 log_dir(``<root>/counterfactual/``). ``run_id`` = counterfactual-stamped
    (mode_of_run_id == COUNTERFACTUAL). ``risk_budget_krw`` = nominal R 예산(측정 노브).
    """

    def __init__(
        self,
        log_dir: str | Path,
        *,
        run_id: str,
        risk_budget_krw: float = DEFAULT_SHADOW_RISK_BUDGET_KRW,
        manage_params: ManageParams | None = None,
        cost_model: KrCostModel | None = None,
        session_date: str | None = None,
        limit_timeout_sec: float = DEFAULT_SHADOW_LIMIT_TIMEOUT_SEC,
        apply_slippage: bool = False,
        sizing_params: SizingParams | None = None,
        unpriced_grace_sec: float = 60.0,
        stale_proximity_r: float = 0.5,
        daily_loss_limit_pct: float | None = None,
        cumulative_drawdown_limit_pct: float | None = None,
        capital_halt_mode: str = "record",
        max_gross_exposure_pct: float | None = None,
        portfolio_heat_limit_pct: float | None = None,
        max_positions: int | None = None,
        max_snapshot_age_sec: float | None = None,
        age_now_fn: Callable[[], datetime] | None = None,
        max_stop_pct_swing: float | None = None,
        min_rr_swing: float | None = None,
        anticipatory_params: AnticipatoryParams | None = None,
        news_invalidation_params: NewsInvalidationParams | None = None,
        ladder_params: LadderParams | None = None,
        reap_params: ReapParams | None = None,
        breakout_ladder_enabled: bool = True,
        close_confirm_params: CloseConfirmParams | None = None,
        dynamic_placement_enabled: bool = True,
        policy_lineage: PolicyLineage | None = None,
        trading_calendar: TradingDayCalendar | None = None,
        external_context_stamp: Callable[[str], dict[str, object] | None] | None = None,
        event_window_stamp: Callable[[], dict[str, object] | None] | None = None,
    ) -> None:
        from stockbot.shared.legacy_retirement import require_legacy_authority
        require_legacy_authority()
        if not math.isfinite(risk_budget_krw) or risk_budget_krw <= 0:
            raise ValueError(f"risk_budget_krw must be finite > 0, got {risk_budget_krw!r}")
        if not (math.isfinite(limit_timeout_sec) and limit_timeout_sec >= 0.0):
            raise ValueError(f"limit_timeout_sec must be finite >= 0, got {limit_timeout_sec!r}")
        # session_date(KST·D4 날짜파티션): None=legacy 단일 파일(byte-identical), YYYY-MM-DD=날짜파티션.
        # observe main() 이 run 의 KR trading_date 를 주입(D4-S2). 초기값일 뿐 — consider_entry/manage 가 매 패스
        # now(KST)로 회전(order_loop bind 와 동형·cross-midnight 정확). book(shadow_book.json)·페어링 로직 무변경.
        self._log_dir = log_dir
        # STR-5: 자본보존 한도 경고(일손실·누적 DD)를 **회고 의제 원장**에도 남긴다. 구 코드는
        # ``capital_halt_episodes``(book 내부 배열)에만 쌓아, 회고(§13)가 live 레인과 같은 원장에서
        # "그 주에 한도가 몇 번 울렸나"를 셀 수 없었다(``SOURCES`` 에 "shadow" 가 선언만 돼 있고
        # 생산자가 없었다). trade-inert — 기록 실패는 절대 전파하지 않는다.
        self._review_agenda = ReviewAgendaLedger(log_dir)
        self._session_date = session_date
        self._writer = TradeJournalWriter(log_dir, session_date=session_date)
        self._run_id = run_id
        self._policy_lineage = policy_lineage
        # DK-8: 심볼 → 외부 컨텍스트 counterfactual 스탬프(관측 전용 생산자·observe main 이 주입).
        # 이 book 은 스탬프를 **읽지 않는다** — provenance 에 additive 로 실어 ENTRY_SNAPSHOT
        # feature_snapshot["entry_meta"]["external_context"] 로 흘려보낼 뿐이라 진입 여부·수량·가격·
        # 게이트 판정 어디에도 개입하지 않는다(order_loop 스탬프와 같은 14키 SSOT =
        # stockbot.app.runtime.external_context_stamp). None(기본) = 완전 inert.
        self._external_context_stamp = external_context_stamp
        # SH-9.2⑥: 이벤트 창 would-block 기록(관측 전용·observe main 이 주입). 심볼 인자가 없는
        # 이유 = DAY_LEVEL 축이라 그 시각 시장 전체에 하나다. 위 스탬프와 **독립 키**로 실려
        # (provenance entry_meta["event_window"]) 번들이 없는 날에도 창 사실이 남는다. 이 book 은
        # 값을 읽지 않는다 — 진입 여부·수량·가격·게이트 어디에도 개입하지 않는다. None = 완전 inert.
        self._event_window_stamp = event_window_stamp
        # SH-10: 관리·청산 세션 게이트용 휴장 달력(observe main 이 KrTradingCalendar 주입·None=요일-only).
        self._trading_calendar = trading_calendar
        self._risk_budget_krw = float(risk_budget_krw)
        # D2 KR 비용모델: realized_net = gross - commission(양측) - 증권거래세(매도). slippage 미차감
        #   (paper 이중계상 차단·shadow size-aware는 봇-가동 후 원칙G). default = 검증된 2026 요율(DEFAULT_KR_COST).
        self._cost_model = cost_model or DEFAULT_KR_COST
        # faithful mirror: order_loop 과 동일한 PositionManager(stop_hit/tp1/tp2/trail). ⚠️ manage_params
        # 미지정 = ManageParams() default(order_loop env 미설정 시와 동일) — observe 배선(S3)이 order_loop 과
        # 같은 env-tuned params 를 주입해 완전 일치시킨다(현 default = 충실한 baseline).
        self._manager = PositionManager(manage_params)
        # A2 DART 호재 catalyst → conviction 채널 opt-out(env CATALYST_CONVICTION_ENABLED·ManageParams 경유).
        # consider_manage_key 가 이 값을 읽어 ctx.positive_catalyst_severity 주입 여부 게이트(caller-side·decider
        # 무접촉). True=기본 ON(prior-first)·False → catalyst None(byte-inert).
        self._catalyst_conviction_enabled = (manage_params or ManageParams()).catalyst_conviction_enabled
        self._limit_timeout_sec = float(limit_timeout_sec)  # PULLBACK_LIMIT 만료 horizon(모델 파라미터)
        # 실거래 충실 slippage(2.6-③·[[feedback-shadow-faithful-to-live-20260629]]): MARKET 체결(IMMEDIATE 진입·
        # 모든 청산 SELL)은 관측가보다 불리하게 체결(매수↑·매도↓). LIMIT 체결(PULLBACK 앵커)은 slippage 0(내가
        # 가격을 정함). False=관측가 그대로(byte-identical·테스트 격리)·observe main()=True(env). slippage 모델 =
        # half-spread(라이브 bid/ask) + Almgren taker impact; spread 부재 시 cost_model flat fallback. Bouchaud
        # size 항은 ADV 부재로 정직 보류(후보에 ADV stamp 시 활성·forward 캘리브레이션·원칙 G).
        self._apply_slippage = bool(apply_slippage)
        # 합성 체결 SSOT(fill 3원화 해소): 반사실 MARKET 체결가는 PaperBroker(execute 노드) 단일 엔진이 산출한다
        # — shadow 는 자체 slippage/tick 로직을 두지 않고 여기로 위임한다. broker 의 flat slippage_bps 는 이 book 의
        # cost_model 과 동일 rate(파라미터 파생)라 fallback 도 byte-identical. align_tick=apply_slippage: slippage 를
        # 적용할 때만 KR 호가 격자 정렬(apply_slippage=False 면 관측가 그대로·테스트 격리). spread/size 컨텍스트는 매
        # 체결 시 snapshot 에서 뽑아 스칼라로 주입 → broker 는 시장데이터를 직접 보지 않는 순수 매퍼로 유지.
        self._broker = PaperBroker(
            PaperBrokerParams(
                slippage_bps=self._cost_model.slippage_bps,
                commission_rate_pct=self._cost_model.commission_rate_pct,
                tax_rate_pct=self._cost_model.tax_rate_pct,
            ),
            apply_slippage=self._apply_slippage,
            align_tick=self._apply_slippage,
        )
        # 실거래 충실 stop-source(2.6-④): sizing_params 주입 시 order_loop 과 동일한 ATR sizer stop(atr_mult x ATR·
        # support_floor lowering·RiskSizer.size_long)을 쓴다 → cohort R 분모(per_share_risk)가 실거래와 일치
        # (scenario_stop 발산 해소). None=기존 scenario_stop + nominal R 사이징(byte-identical·테스트 격리).
        # cohort 는 R-multiple(qty-불변·scale-invariant)이라 nominal_equity 는 측정 노브일 뿐 — risk_amount =
        # equity*rpt/100 == 현 nominal risk budget 이 되도록 환산(stop 은 equity-무관이라 어차피 충실).
        self._sizer = RiskSizer(sizing_params) if sizing_params is not None else None
        self._nominal_equity = (
            nominal_equity_for_shadow_budget(self._risk_budget_krw, sizing_params)
            if sizing_params is not None else None
        )
        # 2.6-②/F-7 stale-protection(order_loop StaleProtectionParams 미러·F-6 초 축): 가격결손이
        # unpriced_grace_sec **초** 이상 ∧ 마지막 관측가가 stop 근처(danger zone: stop<last<=stop+
        # proximity_r*R)면 선제 flatten(DATA_STALE_FORCED_EXIT)·아니면 held(order_loop 동형).
        # observe main 이 SAME env(STALE_PROTECTION_GRACE_SEC) 주입 = live 와 단일 소스. fail-loud.
        if not (math.isfinite(unpriced_grace_sec) and unpriced_grace_sec > 0):
            raise ValueError(
                f"unpriced_grace_sec must be a finite number > 0, got {unpriced_grace_sec!r}"
            )
        if not (math.isfinite(stale_proximity_r) and stale_proximity_r > 0.0):
            raise ValueError(f"stale_proximity_r must be finite > 0, got {stale_proximity_r!r}")
        self._unpriced_grace_sec = float(unpriced_grace_sec)
        self._stale_proximity_r = float(stale_proximity_r)
        # S0D-D1: 선제 손절 게이트 임계(confirm_polls/rvol_min/enabled). observe main 이 env 주입.
        self._anticipatory_params = anticipatory_params or AnticipatoryParams()
        # S0D M-6: 보유 중 DART 악재공시 즉시청산 게이트(enabled/malaise_categories/require_block_grade).
        # observe main 이 env 주입. provider 호출·폴 간격은 observe 배선측이 관리(book 은 판정·집행만).
        self._news_invalidation_params = news_invalidation_params or NewsInvalidationParams()
        # S0D-D3: 사다리 배분(qty split 50/50·비증가)·앞당김 임계(rvol)·구조 버퍼. observe main 이 env 주입.
        # 사다리는 nominal equity 가 있어야(sizer 주입 경로) 조립된다 — 없으면 inert(legacy sizer-less book).
        self._ladder_params = ladder_params or LadderParams()
        # S0D M-5: breakout chase-강등 QUEUE 후보의 2-leg 리테스트 사다리 스위치(prior-first 기본 True —
        # owner 정책 "계획된 물타기 허용"). False = 격리(비 breakout 눌림 사다리는 무영향) — 부진 시 수리용.
        self._breakout_ladder_enabled = bool(breakout_ladder_enabled)
        # S0D 사다리 동적 배치 스위치(prior-first 기본 True — owner 정책). True = 두 사다리 조립 시
        # place_dynamic_ladder 로 종목별 구조·ATR 조건부 leg 좌표를 산출(placement None 이면 자동 구좌표
        # 폴백 — 진입 기회 상실 0). False = 전 종목 placement=None(완전 구거동). observe main 이 env
        # (LADDER_DYNAMIC_PLACEMENT) 주입. 실배선(거동 변경)은 shadow-only — order_loop 무접촉.
        self._dynamic_placement_enabled = bool(dynamic_placement_enabled)
        # S0D X-4: 대기주문 reap 강화 임계(SUPPORT_LOST 버퍼·VOLUME_GONE rvol floor). None = prior 기본
        # (buffer 0.5%·floor 1.0). observe main 이 env(REAP_*) 주입 — order_loop live reap 사이트와 동일
        # 판정(공유 순수 함수 decide_support_lost/decide_volume_gone). __post_init__ 이 finite 검증.
        self._reap_params = reap_params or ReapParams()
        # S0D M-8: 레벨 이탈 종가확정 게이트(윈도우 시각·break 버퍼). None = prior 기본(15:20·0.5%).
        # observe main 이 env(CLOSE_CONFIRM_WINDOW·CLOSE_BREAK_BUF_PCT) 주입. __post_init__ 이 범위 검증.
        self._close_confirm_params = close_confirm_params or CloseConfirmParams()
        # P0-1(슬라이스 2.7 잔여): order_loop RiskEngine 진입 게이트 미러 — daily-loss / cumulative-DD /
        # gross-exposure. None = RiskParams default(단일 소스). observe main() 이
        # order_loop 과 같은 env(DAILY_LOSS_LIMIT_PCT 등)를 주입 → 게이트 없인 shadow net-R 이 실계좌 대비
        # 낙관 편향(연손실 날에도 무제한 진입). equity(nominal) 미주입(legacy sizer-less)이면 inert.
        _rp = RiskParams()
        # R1(owner 2026-07-19·plan_desk_report §4): 자본-보존 한도(daily/DD)의 shadow 의미 재정의 —
        # "record"(기본) = 발동 없이 **would-have-halted 에피소드만 측정**(관측 무절단·일손실 분포
        # 수집 → live 한도 캘리브레이션 원천), "enforce" = 구 거동(차단). gross/heat/max_positions 는
        # 자본 보존이 아니라 **구조 제약**(북 물리 한계)이라 모드 무관 항상 enforce. 포지션 단위
        # 1R/스탑/anti-martingale 무접촉. env SHADOW_CAPITAL_HALT_MODE.
        if capital_halt_mode not in ("record", "enforce"):
            raise ValueError(
                f"capital_halt_mode must be 'record' or 'enforce', got {capital_halt_mode!r}"
            )
        self._capital_halt_mode = capital_halt_mode
        self._capital_halt_active: set[str] = set()  # 현재 breach 중인 kind(에피소드 dedup·D7 영속)
        self.capital_halt_episodes: list[dict] = []  # would-have-halted 마커(D7 영속·측정 소비)
        # STR-15: kill/일손실 발동 시 회수한 미체결 진입(resting limit·사다리 leg)의 원장 마커
        # (D7 영속·측정 소비). live 는 브로커 취소를 요청하고 shadow 는 즉시 회수하므로, 두 레인이
        # 같은 어휘(``kill_cancel``)로 "그 순간 무엇을 잃었나"를 남긴다. 상한 200(폭주 방지).
        self.halt_cancel_episodes: list[dict] = []
        # 원장 기록 실패 마커(D7 영속·표면 노출). emit 실패 = 그 거래가 측정 기반에서 **영구 소멸**
        # 하므로 로그 1줄로 끝내면 안 된다 — 세고 표면에 띄워야 "표본이 조용히 비었다"를 알 수 있다.
        # 리스트는 진단용 **표본**(상한 200), total 은 **단조 총계** — 캡에 걸려 오래된 항목이
        # drop 돼도 "몇 건 잃었나"가 줄어들면 안 된다(누락률 분자를 캡이 과소계상하는 사고 차단).
        self.journal_emit_failures: list[dict] = []
        self.journal_emit_failure_total: int | None = 0
        # shadow book 자체의 atomic 저장 실패. 표본+단조 총계는 journal_emit_failures 동형이고,
        # consecutive 는 신규 노출만 멈추는 degraded 게이트 입력이다(관리·청산 경로는 무접촉).
        self.book_persist_failures: list[dict] = []
        self.book_persist_failure_total: int = 0
        self.book_persist_consecutive_failures: int = 0
        self._last_persist_recheck_mono: float = -_PERSIST_RECHECK_MIN_INTERVAL_SEC
        self.restore_corruption_total: int = 0
        # 신규 book은 계측 시작점이 명확하므로 TRACKED. 구 book 필드 부재는 restore에서 UNKNOWN,
        # 스키마/파일 손상은 BROKEN으로 강등하고 이후 persist에도 보존한다.
        self.measurement_tracking_status: str = "TRACKED"
        self._daily_loss_limit_pct = (
            _rp.daily_loss_limit_pct if daily_loss_limit_pct is None else float(daily_loss_limit_pct)
        )
        self._cumulative_drawdown_limit_pct = (
            _rp.cumulative_drawdown_limit_pct
            if cumulative_drawdown_limit_pct is None else float(cumulative_drawdown_limit_pct)
        )
        self._max_gross_exposure_pct = (
            _rp.max_gross_exposure_pct
            if max_gross_exposure_pct is None else float(max_gross_exposure_pct)
        )
        # R2-b 미러(RiskEngine._chk_portfolio_heat): 포트폴리오 총-R heat cap. None=RiskParams default
        # (단일 소스). observe main() 이 order_loop 과 SAME env(RISK_PORTFOLIO_HEAT_LIMIT_PCT) 주입.
        self._portfolio_heat_limit_pct = (
            _rp.portfolio_heat_limit_pct
            if portfolio_heat_limit_pct is None else float(portfolio_heat_limit_pct)
        )
        # F-3 미러(RiskEngine._chk_max_positions): 동시 보유 수 캡. observe main() 이 order_loop 과
        # SAME env(MAX_POSITIONS) 주입 — 캡이 live 에만 있으면 shadow 가 달성 불가능한 N 으로 진입해
        # prior 가 낙관 편향된다(F-7). None = off(구 거동·RiskParams 기본과 동일).
        self._max_positions = max_positions
        if self._max_positions is not None and (
            type(self._max_positions) is bool
            or not isinstance(self._max_positions, int)
            or self._max_positions < 1
        ):
            raise ValueError(
                f"max_positions must be an int >= 1 or None, got {self._max_positions!r}"
            )
        # S2-1/F-2 미러(StaleProtectionParams.max_snapshot_age_sec): 스냅샷 나이 상한. observe main()
        # 이 order_loop 과 SAME env(STALE_PROTECTION_MAX_AGE_SEC) 주입 = 단일 소스(F-7 파리티 — 한쪽만
        # 켜지면 shadow prior 가 live 를 예측 못 한다). None = off. ``age_now_fn`` = 나이 클럭 주입점
        # (기본 utc_now = **manage 시점 벽시계**. 틱 클럭 ``now`` 로 재면 ts_iso[fetch 시각]가 항상
        # 미래라 age 음수 = 게이트 영원 inert — live S1-2 와 동일 함정·테스트 주입용).
        if max_snapshot_age_sec is not None and not (
            math.isfinite(max_snapshot_age_sec) and max_snapshot_age_sec > 0
        ):
            raise ValueError(
                f"max_snapshot_age_sec must be a finite number > 0 or None, "
                f"got {max_snapshot_age_sec!r}"
            )
        self._max_snapshot_age_sec = max_snapshot_age_sec
        self._age_now_fn: Callable[[], datetime] = age_now_fn if age_now_fn is not None else utc_now
        # S0D Phase0 P0-4 미러(RiskEngine._chk_stop_width): 손절폭 상한(fraction). None=RiskParams
        # default(단일 소스). observe main() 이 order_loop 과 SAME env(MAX_STOP_PCT_SWING) 주입.
        self._max_stop_pct_swing = (
            _rp.max_stop_pct_swing if max_stop_pct_swing is None else float(max_stop_pct_swing)
        )
        # S0D Phase2 T-3 미러(RiskEngine._chk_min_rr): 최소 R:R. None=RiskParams default(단일
        # 소스). observe main() 이 order_loop 과 SAME env(MIN_RR_SWING) 주입.
        self._min_rr_swing = _rp.min_rr_swing if min_rr_swing is None else float(min_rr_swing)
        for _name, _val in (
            ("daily_loss_limit_pct", self._daily_loss_limit_pct),
            ("cumulative_drawdown_limit_pct", self._cumulative_drawdown_limit_pct),
            ("max_gross_exposure_pct", self._max_gross_exposure_pct),
            ("portfolio_heat_limit_pct", self._portfolio_heat_limit_pct),
        ):
            if not (math.isfinite(_val) and _val > 0):
                raise ValueError(f"{_name} must be finite > 0, got {_val!r}")
        # 손절폭 상한은 (0, 0.5) fraction(RiskParams.__post_init__ 와 동일 규약).
        for _name, _val in (
            ("max_stop_pct_swing", self._max_stop_pct_swing),
        ):
            if not (math.isfinite(_val) and 0.0 < _val < 0.5):
                raise ValueError(f"{_name} must be finite in (0, 0.5), got {_val!r}")
        # T-3 최소 R:R 은 (0, 20)(RiskParams.__post_init__ 와 동일 규약).
        for _name, _val in (
            ("min_rr_swing", self._min_rr_swing),
        ):
            if not (math.isfinite(_val) and 0.0 < _val < 20.0):
                raise ValueError(f"{_name} must be finite in (0, 20), got {_val!r}")
        # book 자본 회계(게이트 분모): 닫힌 trade 의 D2 net 실현손익 누적. R4-b-1: 진입 게이트는 여기에
        # 보유분 미실현 mark(``_unrealized_mark_krw``·PRICED 포지션만)를 더해 판정(live ``_compute_mtm`` 미러) —
        # 이 누적기 자체는 realized-only(realized book), 미실현은 게이트 평가 시점 시가평가. D7 영속(재시작 생존).
        self._realized_net_total_krw = 0.0
        self._realized_net_today_krw = 0.0
        self._realized_today_date: str | None = session_date
        self._peak_equity_krw: float | None = self._nominal_equity
        # R3-s2 L1: 일손실 게이트 분모 = "그 날 첫 게이트 평가 시점 eq_now" 앵커(live 의 첫 소싱 tot_evlu_amt
        # 동결과 대칭). None=미확정(다음 게이트 평가 시 동결). 날 롤오버(_rotate_partition)에 None 리셋.
        # D7 영속(같은 날 재시작 시 분모 유지). realized_today_date 에 종속(별도 date 필드 불요).
        self._session_anchor_equity_krw: float | None = None
        # ── 단일 장부(KR+US)의 US 항 (STR-2) ────────────────────────────────────────
        # 패스 상단이 US 섀도우 장부를 1회 판독해 KRW 로 환산한 오버레이를 주입한다
        # (:meth:`apply_us_side`). KR 항은 이 패스 안에서 계속 변하므로 호출마다 라이브로
        # 재계산하고(한 패스에 N 건을 몰아 넣어 캡을 우회하는 경로 차단), US 항만 얼린다.
        # 미주입 = ``US_SIDE_ABSENT``(전 항 0 · basis KR_ONLY) = 이 변경 전 거동과 동일.
        self._us_side: UsSideOverlay = US_SIDE_ABSENT
        # HWM 의 **US 구성분**(USD). ``_peak_equity_krw`` 는 그 짝인 KR 구성분이고, 판정은 둘 다
        # 판정 시점 환율로 환산해서 한다 — KRW 합계 하나만 남기면 관측 시점 환율이 굳어 매매
        # 손익 0 인데도 환율 변동만으로 누적 DD 가 발화한다(US 측 ``peak_kr_krw``/``peak_us_usd``
        # 쌍과 같은 규약). 구 book 파일(키 부재) = 0.0 = 그 시점 peak 에 US 항이 없었다는 사실.
        self._peak_us_usd: float = 0.0
        # 그 **KR 거래일** 첫 판독에서 동결한 US 당일 실현(USD). US 당일항은 ET 자정
        # (= 13~14시 KST · KR 정규장 한가운데)에 0 으로 롤하므로 라이브 판독을 쓰면 포지션·손익
        # 변화 없이 같은 KR 세션 안에서 일손실 정지가 스스로 풀린다(US 측
        # ``freeze_kr_realized_today`` 의 대칭). 동결 대상은 확정된 실현손익뿐 — US 미실현은
        # 계속 라이브로 재판독한다.
        self._us_realized_today_usd_frozen: float | None = None
        # F2: (symbol, strategy_id) 복합키(``make_position_key``) → 진행 중 반사실 포지션. 완전청산 시 제거.
        # dedup 은 여전히 symbol 단위(``has_symbol``·오늘 종목당 1) — 복합키는 후속 공존 개방의 substrate.
        self.positions: dict[str, ShadowPosition] = {}
        # F2: 복합키 → 무장된(미체결) 반사실 PULLBACK_LIMIT resting 주문. 체결/reap 시 제거.
        self.pending_limits: dict[str, PendingLimit] = {}
        # F2: 복합키 → 진행 중 D3 사다리. plan 이 있으면 그 심볼의 단일 pending 경로 비활성(has_symbol dedup).
        self.plans: dict[str, ShadowPlan] = {}
        self._entry_seq = 0  # 결정론 trade_id 카운터(wall-clock/random 금지)
        self._plan_seq = 0   # 결정론 plan_id 카운터
        # D7: 진행 중 book 영속 경로(counterfactual 파티션). boot 시 복원(swing/재시작 cross-run 페어링).
        self._book_path = Path(log_dir) / _BOOK_FILENAME
        # W5-L2: armed-but-denied 반사실 진입 원장 — counterfactual 파티션 log_dir(order 파티션과 firewall
        # 분리·source="shadow" 로 구분). 기록 fail-soft(진입 평가 무차단·원칙 D).
        self._deny_ledger = DenyLedger(log_dir)
        self._restore()
        # BLOCKER-1: 저장장애 degraded 승계. sidecar 로 streak 를 잇되(_restore 뒤 — book 의 streak
        # 필드는 마지막 *성공* 시점 값이라 항상 0), **sidecar 도 book 과 같은 디렉터리라 디스크/권한
        # 전면 장애에서는 함께 실패**한다(3차 검수 B1). 그래서 승계에만 의존하지 않고 부팅 시
        # **저장 가능성을 직접 확인**한다 — 저장이 안 되는 상태에서 신규 진입을 하면 그 포지션이
        # 영속되지 않아 유령이 되므로, probe 실패는 즉시(3회 대기 없이) degraded 로 본다.
        self._restore_degraded_sidecar()
        self._persist()  # 저장 가능성 probe — 성공하면 streak=0, 실패하면 except 에서 1
        if self.book_persist_consecutive_failures:
            self.book_persist_consecutive_failures = max(
                self.book_persist_consecutive_failures, _PERSIST_DEGRADED_THRESHOLD
            )
            log.critical(
                "shadow_book_persist_unavailable_at_boot",
                extra={"consecutive_failures": self.book_persist_consecutive_failures},
            )

    # ------------------------------------------------------------------ F2 ③-b: 복합키 dedup·순회·해석
    def has_setup(self, symbol: str, strategy_id: str) -> bool:
        """setup-단위 dedup(③-b): 이 (symbol, strategy_id) setup 이 이미 book(포지션·무장 resting·진행
        사다리 어느 하나)에 있나. ③-a 는 symbol 단위였으나(종목당 1) ③-b 는 공존 개방 — 같은 종목이 서로
        다른 strategy setup 으로 별개 포지션을 가질 수 있고, **차단은 같은 (symbol, strategy) 중복만**이다
        (§7 종목 충돌=공존). 복합키가 곧 정체성이므로 key 존재 여부로 판정."""
        from stockbot.shared.legacy_retirement import require_legacy_authority
        require_legacy_authority()
        key = make_position_key(symbol, strategy_id)
        return key in self.positions or key in self.pending_limits or key in self.plans

    def has_symbol(self, symbol: str) -> bool:
        """symbol-단위 존재: 이 종목이 book(포지션·무장 resting·진행 사다리 어느 하나)에 하나라도 있나.
        ③-b 후 dedup 은 setup 단위(``has_setup``)로 이관 — ``has_symbol`` 은 이제 **존재 질의**(observe
        보유 심볼 관리/news prune)에만 쓰인다(dedup 아님). 복합키에서 symbol 축을 추출해 판정."""
        from stockbot.shared.legacy_retirement import require_legacy_authority
        require_legacy_authority()
        return (
            any(_symbol_of(k) == symbol for k in self.positions)
            or any(_symbol_of(k) == symbol for k in self.pending_limits)
            or any(_symbol_of(k) == symbol for k in self.plans)
        )

    def _pos_key_for_symbol(self, symbol: str) -> str | None:
        """이 symbol 의 진행 포지션 복합키(첫 매치). ⚠️ ③-b 공존 후 symbol↔key 는 더는 1:1 이 아니다 —
        **단일 조회가 정당한 곳(테스트 헬퍼·유일성이 보장된 컨텍스트)에서만** 쓴다. 다중 순회(관리·청산·
        reap)는 ``position_keys()`` 로 전 복합키를 돈다(첫 매치 반환 = 나머지 setup 관리 누락 = V-3 숙제)."""
        for key in self.positions:
            if _symbol_of(key) == symbol:
                return key
        return None

    def _pending_key_for_symbol(self, symbol: str) -> str | None:
        """이 symbol 의 무장 resting-limit 복합키(첫 매치·단일 조회 전용·주의: `_pos_key_for_symbol` 동형)."""
        for key in self.pending_limits:
            if _symbol_of(key) == symbol:
                return key
        return None

    def _plan_key_for_symbol(self, symbol: str) -> str | None:
        """이 symbol 의 진행 사다리 복합키(첫 매치·단일 조회 전용·주의: `_pos_key_for_symbol` 동형)."""
        for key in self.plans:
            if _symbol_of(key) == symbol:
                return key
        return None

    # ③-b resolver 다중화: 관리/청산/reap 루프가 첫 매치가 아니라 **전 복합키**를 돈다(공존 setup 각각
    # 독립 관리 — V-3 숙제 해소). observe_loop 이 이 key iterator 로 순회하고 bare symbol(_symbol_of)로
    # 스냅샷/rvol 을 조회한다. 순서 보존(dict 삽입 순 = 결정론).
    def position_keys(self) -> list[str]:
        """진행 포지션의 복합키 전부(공존 포함·순회 축·순서 보존)."""
        return list(self.positions)

    def pending_keys(self) -> list[str]:
        """무장 resting-limit 의 복합키 전부(순회 축)."""
        return list(self.pending_limits)

    def plan_keys(self) -> list[str]:
        """진행 사다리의 복합키 전부(순회 축)."""
        return list(self.plans)

    def open_symbols(self) -> list[str]:
        """진행 포지션의 bare symbol 목록(폴/news-prune 용·중복 제거 — 종목당 1 폴로 충분·복합키 아님)."""
        return list(dict.fromkeys(_symbol_of(k) for k in self.positions))

    def pending_symbols(self) -> list[str]:
        """무장 resting-limit 의 bare symbol 목록(폴 용·중복 제거)."""
        return list(dict.fromkeys(_symbol_of(k) for k in self.pending_limits))

    def plan_symbols(self) -> list[str]:
        """진행 사다리의 bare symbol 목록(폴 용·중복 제거)."""
        return list(dict.fromkeys(_symbol_of(k) for k in self.plans))

    # ------------------------------------------------------------------ 진입
    def _unrealized_mark_krw(self) -> float:
        """R4-b-1: 보유 포지션 미실현 mark-to-market(KRW). sum (last_seen_price - entry_price)*qty_open
        over PRICED 포지션(``last_seen_price`` 부재 = 그 포지션 skip·미관측=0 honest — 날조 마크 금지).
        합산 = ``trade.risk.portfolio_gates.unrealized_mark_krw``(live ``_compute_mtm`` 와 공통 게이트)."""
        return unrealized_mark_krw(
            (sp.last_seen_price, sp.position.entry_price, sp.position.qty_open)
            for sp in self.positions.values()
        )

    def _stop_width_note(
        self, entry_price: float, stop_price: float | None, style: str | None
    ) -> str | None:
        """EB-0 측정 전용: 손절폭 상한 초과 여부 진단 문자열(거절 사유 아님).

        판정식은 ``portfolio_gates.stop_width_breached``(RiskEngine 과 공통). shadow 는 시나리오 백드
        경로이므로 hard REJECT 하지 않는다 — 호출부는 로그만. 넓은 stop → sizer 1R qty↓.
        미초과·판정불가 → None."""
        if stop_width_breached(
            entry_price, stop_price, cap_frac=self._max_stop_pct_swing,
        ):
            # stop_width_breached() only returns True when stop_price is a finite, valid
            # (< entry_price) float — see its docstring's "판정 불가" cases.
            assert stop_price is not None
            cap = self._max_stop_pct_swing
            stop_pct = (entry_price - stop_price) / entry_price
            return f"stop_wide {stop_pct * 100:.2f}% > {cap * 100:.2f}%"
        return None

    def _min_rr_blocked(
        self, entry_price: float, stop_price: float | None,
        target_price: float | None, style: str | None,
        candidate: CandidateItem | None = None,
    ) -> str | None:
        """S0D Phase2 T-3 미러(RiskEngine._chk_min_rr): 최소 R:R 미달 시 진입 REJECT 사유.

        판정식은 order_loop RiskEngine 과 공통(``portfolio_gates.rr_too_low``·단일 소스). target=None
        (트레일 모드)·무효 stop/target · EntryGateProfile.enforce_min_rr=False(돌파 open upside) 는
        면제(fail-open). candidate 로 전략 게이트 해석(미전달/미등록 = 보수 enforce). target 은
        candidate persisted scenario_target 그대로. 미달·판정불가면 None(진입 허용)."""
        gate = resolve_entry_gate(candidate=candidate, style=style)
        if rr_too_low(
            entry_price, stop_price, target_price,
            min_rr=self._min_rr_swing, enforce=gate.enforce_min_rr,
        ):
            # rr_too_low() only returns True when stop_price and target_price are both
            # finite, valid floats (stop < entry < target) — see its docstring's 면제 cases.
            assert stop_price is not None
            assert target_price is not None
            cap = self._min_rr_swing
            rr = (target_price - entry_price) / (entry_price - stop_price)
            return f"rr_too_low {rr:.2f} < {cap:.2f}"
        return None

    def _core_committed_krw(self) -> tuple[float, str | None]:
        """core(장기 적립) 보유가 점유한 자본(원) + 판정 불가 사유. **never raises.**

        core 는 shadow book 밖 전용 원장(``core_fills.jsonl``)에 살지만 **같은 자본**을 쓴다 —
        gross 노출 캡이 그것을 빼고 세면 합산 노출이 캡 위로 샌다(core 50% + 단타 100% = 150%).

        반환 규약(보수화 방향):
          · 파일 부재(도입 전·보유 0) → ``(0.0, None)`` — 기존 거동과 byte-identical.
          · 판독 성공 → ``(취득원가 합, None)``. **평가액이 아니라 취득원가**를 쓰는 이유 = 이 게이트의
            나머지 항(``pending_limits``·미체결 leg)도 약정 금액 기준이고, 마크 조회를 여기서 하면
            관리 틱마다 파일 I/O 가 하나 더 늘기 때문이다. 상승분은 ``eq_now`` 분모에 이미 반영돼
            있어 비율이 그만큼 보수적으로(작게) 나오지 않는다 — 방향은 안전한 쪽이다.
          · 손상·저널 유실 의심 → ``(0.0, 사유)`` — 호출자가 그 틱 신규 진입을 보류한다(fail-closed).
        """
        mode_partition = self._mode_partition()
        if mode_partition is None:
            # log_dir 이 mode 파티션이 아니다(테스트 tmp 디렉토리 등) = **core 원장이 존재할 수 없는
            # 자리**다. "판정 불가"가 아니라 "core 노출 0"이 사실이므로 기존 거동을 그대로 둔다
            # (프로덕션 log_dir 은 언제나 ``resolve_partition`` 산출이라 여기 오지 않는다).
            return 0.0, None
        mode, ledger_dir = mode_partition
        try:
            from stockbot.portfolio.core_rebalance import load_core_book_for_accounting

            read = load_core_book_for_accounting(
                mode=mode, ledger_dir=ledger_dir,
            )
        except Exception as exc:      # 판독기 자체 사고 — 관리 틱을 죽이지 않되 사유는 남긴다
            log.warning("core_exposure_read_failed", extra={"error": repr(exc)[:200]})
            return 0.0, f"core 원장 판독 실패({type(exc).__name__})"
        if read.blocked:
            return 0.0, read.reason or "core 원장 판독 불가"
        if read.book is None:
            return 0.0, None          # 파일 부재 = 첫 체결 전(정상) — core 노출 0 이 사실이다
        return read.book.cost_basis_krw, None

    def _mode_value(self) -> str | None:
        """이 book 이 속한 가장 가까운 파티션 모드. 파티션 바깥이면 None."""
        found = self._mode_partition()
        return found[0] if found is not None else None

    def _mode_partition(self) -> tuple[str, Path] | None:
        """Return ``(mode, ledger_root)`` for direct or nested experimental books.

        운영 book은 ``<ledger>/<mode>``에 직접 살지만 LLM 비교 book은 그 아래
        ``comparison_arms/<arm>``에 격리된다. 가장 가까운 mode 조상을 찾으면 모든 독립 book이 동일한
        core 점유를 각자의 자본 시뮬레이션에 반영하면서도 book/event 원장은 계속 분리된다.
        """
        from stockbot.shared.contracts.core_book import CORE_BOOK_MODES

        path = Path(self._log_dir)
        for node in (path, *path.parents):
            if node.name in CORE_BOOK_MODES:
                return node.name, node.parent
        return None

    def _open_risk_committed_krw(self) -> float:
        """포트폴리오 committed 총-R (R2-b 집계 SSOT — heat gate 와 C3 allocator 미러가 공유).

        STR-2: **단일 장부**라 US 항(오버레이·KRW 환산)을 같은 합에 더한다 — heat 6% 는 계좌
        하나의 예산이고 시장별로 따로 두면 합산 노출이 한도의 두 배까지 열린다.
        """
        return self._open_risk_kr_krw() + self._us_side.open_risk_krw

    def _gross_committed_kr_krw(self) -> float:
        """KR 장부의 committed gross notional(원) — 진입 게이트·단일 장부 조립 공통 소스.

        보유 notional(last_seen_price 우선 시가평가·부재 시 entry 폴백 — live
        ``compute_gross_exposure`` snap→last→avg 폴백 사다리의 근사 미러) + 무장 resting limit
        notional + 사다리 미체결 leg. core(장기 적립) 보유는 별도 원장이라 여기 없고 게이트가
        ``_core_committed_krw`` 로 따로 가산한다.
        """
        committed = sum(
            (sp.last_seen_price
             if sp.last_seen_price is not None and math.isfinite(sp.last_seen_price)
             else sp.position.entry_price) * sp.position.qty_open
            for sp in self.positions.values()
        )
        committed += sum(pl.limit_price * pl.qty for pl in self.pending_limits.values())
        # 사다리 미체결 leg 도 gross 약정(과노출 cap bypass 차단 — 과거 MAJOR). positions 에 이미
        # 잡힌 심볼의 plan 은 그 leg1 notional 을 position 이 담고 있으므로 pending leg(미체결)만 가산.
        committed += sum(
            leg.trigger_price * _remaining_leg_qty(sp_plan, leg)
            for sp_plan in self.plans.values()
            for leg in sp_plan.plan.pending_legs()
        )
        return committed

    def _open_risk_kr_krw(self) -> float:
        """KR 장부의 committed 총-R:
        보유 per_share_risk*qty_open + 무장 resting limit R + 사다리 미체결 leg R."""
        open_risk = sum(
            sp.position.per_share_risk * sp.position.qty_open
            for sp in self.positions.values()
        )
        open_risk += sum(pl.per_share_risk * pl.qty for pl in self.pending_limits.values())
        open_risk += sum(
            (leg.trigger_price - sp_plan.plan.plan_stop) * _remaining_leg_qty(sp_plan, leg)
            for sp_plan in self.plans.values()
            for leg in sp_plan.plan.pending_legs()
        )
        return open_risk

    @property
    def _max_participation_pct(self) -> float:
        """참여율 상한(%) — sizer 주입 시 order_loop 과 **같은 파라미터**(KR_MAX_PARTICIPATION_PCT).
        sizer 미주입(legacy)이면 모듈 기본값을 쓴다(사다리가 상한 없이 서지 않게)."""
        if self._sizer is None:
            return DEFAULT_MAX_PARTICIPATION_PCT
        return self._sizer.params.max_participation_pct

    def _allocator_inputs(self) -> tuple[float, float] | None:
        """C3 allocator 미러 입력(read-only — 게이트와 달리 peak/anchor 무변이): (eq_now, open_risk_krw).
        equity 기반 없음(sizer-less legacy·비유한) → None = allocator inert(게이트 inert 규약 동형·
        날조 금지). 누적 DD 는 배분층 입력이 아니다 — STR-5 이후 DD 는 **차단 축이 아니고**(진입·ADD·
        사다리 leg 어디서도 막지 않는다) 감쇠는 사이저 dd 곱수 하나, 기록은 would-have-halted
        에피소드 하나다(``portfolio_allocator.allocator_cap_for_entry``)."""
        eq_base = self._nominal_equity
        if eq_base is None or not math.isfinite(eq_base) or eq_base <= 0:
            return None
        eq_now = self._single_ledger_equity_krw(eq_base, self._unrealized_mark_krw())
        if not (math.isfinite(eq_now) and eq_now > 0):
            return None
        return eq_now, self._open_risk_committed_krw()

    def _allocator_capped_ladder_budget(self, symbol: str) -> float | None:
        """C3(owner 승인 2026-07-12): 사다리 총 budget 의 allocator cap — live
        ``_build_ladder_for_candidate`` 동형 미러(같은 어댑터·같은 6% heat SSOT).
        None = 예산 소진(사다리 미생성). equity 기반 없음(inert) = 원 budget 그대로(구거동)."""
        budget = self._risk_budget_krw
        _ai = self._allocator_inputs()
        if _ai is None:
            return budget
        eq_now, open_risk = _ai
        cap = allocator_cap_for_entry(
            symbol=symbol, base_risk_krw=budget, base_notional_krw=0.0,
            equity_krw=eq_now, open_risk_krw=open_risk,
            portfolio_risk_budget_pct=self._portfolio_heat_limit_pct,
        )
        if cap.cap_risk_krw <= 0.0:
            log.info(
                "shadow_c3_allocator_ladder_exhausted",
                extra={"symbol": symbol, "reasons": list(cap.reason_codes)},
            )
            return None
        if cap.cap_risk_krw < budget - 1e-9:
            log.info(
                "shadow_c3_allocator_ladder_cap",
                extra={"symbol": symbol, "budget_before": budget,
                       "budget_after": cap.cap_risk_krw, "reasons": list(cap.reason_codes)},
            )
        return min(budget, cap.cap_risk_krw)

    def _capital_halt_note(
        self, kind: str, value_pct: float, limit_pct: float, *, record_only: bool = False
    ) -> str | None:
        """R1: 자본-보존 한도(daily/DD) breach 처리 — enforce = 차단 사유 반환·record = would-have-halted
        에피소드 1회 기록(같은 breach 연속 평가는 dedup) 후 None(차단 없음·관측 계속).

        ``record_only=True`` = **모드와 무관하게 기록만**(STR-5 누적 DD 경고화 — enforce 북에서도
        DD 로는 차단하지 않는다). 일손실은 종전대로 모드를 따른다.

        에피소드 = {kind, value_pct, limit_pct, at}(벽시계 마커 — 측정 타임스탬프이지 결정 클럭 아님).
        상한 200개(폭주 방지·오래된 것부터 drop). 해소는 게이트 본문이 kind discard(재발 = 새 에피소드).
        재시작 시 active set 은 비영속 → breach 지속 중 재시작이면 에피소드 1개 중복 가능(측정 소비자는
        at 간격으로 dedup 가능·보수측 무해).
        """
        _new_episode = kind not in self._capital_halt_active
        if _new_episode:
            # 모드 무관 — enforce 에서 **차단**한 일손실도 §8 이 요구하는 "회고 항목 자동 생성"
            # 대상이다(아래 enforce 조기 반환보다 위에 둔 이유).
            self._record_review_agenda(kind, value_pct, limit_pct)
        # ``_capital_halt_active`` = **지금 breach 중인 kind**(모드 무관). 구 코드는 enforce 에서 이
        # 집합을 채우지 않아 enforce 북이 "지금 일손실 정지 중인가"를 물을 수 없었다 — STR-15 의
        # 미체결 진입 회수(``daily_loss_halted``)가 그 질문을 한다.
        self._capital_halt_active.add(kind)
        if self._capital_halt_mode == "enforce" and not record_only:
            return (
                f"{kind} {value_pct:.2f}% breached limit {limit_pct:.2f}%"
            )
        if _new_episode:
            self.capital_halt_episodes.append({
                "kind": kind,
                "value_pct": round(value_pct, 4),
                "limit_pct": round(limit_pct, 4),
                "at": utc_now().isoformat(),
            })
            del self.capital_halt_episodes[:-200]
            log.warning(
                "capital_halt_would_fire",
                extra={"kind": kind, "value_pct": value_pct, "limit_pct": limit_pct},
            )
        return None

    #: 내부 kind 어휘 → 회고 의제 원장 kind(스키마 SSOT = ``risk.review_agenda``).
    _REVIEW_AGENDA_KINDS: ClassVar[dict[str, str]] = {
        "daily_loss": KIND_DAILY_LOSS,
        "cumulative_dd": KIND_CUMULATIVE_DRAWDOWN,
    }

    def _record_review_agenda(self, kind: str, value_pct: float, limit_pct: float) -> None:
        """자본보존 경고 1건을 회고 의제 원장에 남긴다(shadow 레인·trade-inert·never-raise)."""
        agenda_kind = self._REVIEW_AGENDA_KINDS.get(kind)
        if agenda_kind is None:
            return
        self._review_agenda.record_once(ReviewAgendaRecord(
            kind=agenda_kind,
            source="shadow",
            value_pct=value_pct,
            limit_pct=limit_pct,
            trading_date=self._session_date or "",
            detail=f"shadow capital halt ({self._capital_halt_mode})",
        ))

    def _clear_review_agenda(self, kind: str) -> None:
        """한도 아래로 회복 — 다음 breach 가 새 에피소드가 되게 원장 축을 놓는다."""
        agenda_kind = self._REVIEW_AGENDA_KINDS.get(kind)
        if agenda_kind is not None:
            self._review_agenda.clear(agenda_kind)

    @property
    def daily_loss_halted(self) -> bool:
        """STR-15: **일손실 한도 정지 중**인가(회수 트리거 축).

        갱신 주체 = :meth:`_refresh_capital_halt_axes` — 진입 게이트와 패스 상단 재산출
        (:meth:`refresh_capital_halt_state`)이 둘 다 부른다(해소 시 discard). ``_capital_halt_active``
        는 book 에 영속되므로(D7 ``equity.capital_halt_active``) 재시작 직후에도 마지막 판정이
        유지되고, 다음 패스 재산출이 그것을 확정/해소한다. 누적 DD 는 여기 포함되지 않는다
        (STR-5 경고 축 — 회수 대상이 아니다).
        """
        from stockbot.shared.legacy_retirement import require_legacy_authority
        require_legacy_authority()
        return "daily_loss" in self._capital_halt_active

    @property
    def cumulative_drawdown_pct(self) -> float | None:
        """고점(HWM) 대비 누적 DD(%, 양수 규약) — STR-14 §8 사이징 dd 곱수의 shadow 생산자.

        **순수 판독**(peak HWM 을 올리지 않는다 — 그 상승은 게이트 평가 ``_entry_risk_gate_blocked``
        가 소유한다). 회계는 그 게이트와 같은 축(명목자본 + 닫힌 net 누적 + 보유 미실현 mark).
        equity 미소싱(legacy sizer-less)·peak 미상 = ``None``(중립·부재를 벌점으로 날조하지 않음),
        고점에 있으면 0.0(live ``cumulative_drawdown_pct`` 의 "0 = at peak" 규약과 동형).
        """
        from stockbot.shared.legacy_retirement import require_legacy_authority
        require_legacy_authority()
        eq_base = self._nominal_equity
        if eq_base is None or not math.isfinite(eq_base) or eq_base <= 0:
            return None
        eq_now = self._single_ledger_equity_krw(eq_base, self._unrealized_mark_krw())
        peak = self._peak_restated_krw()
        if peak is None or not math.isfinite(peak) or peak <= 0:
            return None
        if not math.isfinite(eq_now) or eq_now >= peak:
            return 0.0
        return (peak - eq_now) / peak * 100.0

    def _single_ledger_equity_krw(self, eq_base: float, unrealized_krw: float) -> float:
        """단일 장부 자본(KRW) = KR(명목 + 누적 실현 + 미실현) + US 항(오버레이·KRW 환산).

        STR-2: 분모가 시장마다 따로면 같은 자본에 heat·gross·일손실 한도가 두 벌 생긴다. US 항은
        패스 상단 오버레이(미주입 = 0.0)라 US 장부가 없으면 이 변경 전과 같은 값이다.
        """
        return eq_base + self._realized_net_total_krw + unrealized_krw + self._us_side.equity_krw

    def _peak_fx_rate(self) -> float | None:
        """HWM 을 **판정 시점 환율로 재평가**할 때 쓸 환율. ``None`` = 재평가 불가(판정 보류).

        US 구성분이 0 이면 환율이 필요 없다(0 × 무엇이든 0) → 1.0 을 돌려 구 거동을 유지한다.
        US 구성분이 있는데 이 틱에 US 항을 못 읽었거나(장부 부재·신뢰 불가) 환율 없이 만든
        오버레이(기여 0 인 inert 장부 — ``fx_rate is None``)면 peak 를 현재 환율로 다시 잴 수
        없다 — 그때는 ``None`` 이고 DD 판정도 peak 갱신도 하지 않는다(옛 환율로 굳은 값을 현재
        값처럼 쓰지 않는다).
        """
        if self._peak_us_usd == 0.0:
            return 1.0
        if self._us_side.nav_basis != NAV_BASIS_KR_PLUS_US:
            return None
        return self._us_side.fx_rate     # None = 환율 없이 만든 오버레이 → 재평가 불가

    def _peak_restated_krw(self) -> float | None:
        """HWM(KRW) = KR 구성분 + US 구성분 × 판정 시점 환율. 재평가 불가/미확정이면 ``None``."""
        peak_kr = self._peak_equity_krw
        if peak_kr is None:
            return None
        fx = self._peak_fx_rate()
        if fx is None:
            return None
        return peak_kr + self._peak_us_usd * fx

    def freeze_us_realized_today(
        self, us_realized_today_usd: float | None, *, session_settled: bool,
    ) -> float | None:
        """그 **KR 거래일**의 US 당일 실현을 동결해 돌려준다(이후 불변). 미동결이면 입력 그대로.

        US 측 :meth:`UsShadowBook.freeze_kr_realized_today` 의 대칭이고, ``session_settled`` 는
        그쪽 ``_kr_session_settled`` 의 짝이다 — **그 ET 날짜의 정규장이 끝난 뒤**에만 동결한다
        (safety-audit F2).

        정산 가드가 없으면 두 경로로 거짓 동결이 생긴다:
          A. KR 날 롤(00:00 KST = 10:00 ET)에 동결이 풀린 직후 첫 패스가 **US 정규장 1.5시간
             시점의 부분 실현**을 그 KR 날 값으로 굳힌다 → 그날 남은 미 세션의 실현이 KR
             일손실 축에 영영 안 들어온다.
          B. ET 자정~09:30(= 14:00~23:30 KST) 사이 첫 기동이 **아직 열리지도 않은** 그 US
             거래일의 0.0 을 굳힌다 → 지난 밤 손실이 통째로 빠진다.
        정산 전에는 동결하지 않고 **라이브 판독값을 그대로** 쓴다(다음 패스가 다시 읽는다).

        ``None`` 입력(= US 당일 실현 미확인)은 동결하지 않는다 — 없는 사실을 0 으로 굳히지 않는다.
        """
        from stockbot.shared.legacy_retirement import require_legacy_authority
        require_legacy_authority()
        if (
            session_settled
            and self._us_realized_today_usd_frozen is None
            and us_realized_today_usd is not None
        ):
            self._us_realized_today_usd_frozen = us_realized_today_usd
        if self._us_realized_today_usd_frozen is not None:
            return self._us_realized_today_usd_frozen
        return us_realized_today_usd

    def _us_lane_was_observed(self) -> bool:
        """이 book 이 **US 레인이 실재한다는 것을 이미 관측**했는가(영속 축으로 판정).

        동결값·HWM 의 US 구성분은 US 장부를 정상 판독한 적이 있어야만 생긴다. 둘 중 하나라도
        있으면 "US 장부 부재"는 첫 가동이 아니라 **사라진 것**이다(safety-audit F4).
        """
        return self._us_realized_today_usd_frozen is not None or self._peak_us_usd != 0.0

    def apply_us_side(
        self,
        us: ShadowSideTotals | None,
        *,
        fx_rate: float | None,
        now: datetime,
        session_settled: bool,
        untrusted_reason: str | None = None,
    ) -> UsSideOverlay:
        """패스 상단 1회: 단일 장부의 **US 항**을 이 book 에 주입한다(STR-2). 반환 = 적용된 오버레이.

        경우의 수(전부 정직 표기 — 0 강등 금지):
          · ``untrusted_reason`` 있음 = US 장부가 있는데 못 믿음 → 그 틱 신규 진입 보류 사유가 된다
            (``_entry_risk_gate_blocked``). 관리·청산은 무접촉(EXIT-always).
          · ``us is None`` + **US 레인 미관측** = 진짜 부재(첫 가동·US 레인 미가동) → ``KR_ONLY``.
          · ``us is None`` + **US 레인 기관측** = 있던 장부가 사라졌다 → untrusted(F4). 여기서
            ``US_SIDE_ABSENT`` 로 접으면 gross·open risk 가 0 으로 떨어져 **모르는 US 노출 위에**
            KR 신규 진입이 얹히고, 열려 있던 일손실 정지까지 풀린다.
          · ``fx_rate`` 미확보 = 환산 불가 → untrusted(US 러너의 ``fx_stale`` 보류와 같은 규율).
            단 기여가 전 축 0 인 장부(``is_inert``)는 환율이 필요 없으므로 그대로 통과한다(F6).
          · 정상 = USD 합계 × FX 오버레이. 당일 실현은 **US 정규장 정산 후** 첫 값으로 동결한다.

        ``session_settled`` = 그 ET 날짜의 정규장 종료 여부(판정 소유자 = ``observe_loop`` 의 US
        판독 seam). :meth:`freeze_us_realized_today` 참조.
        """
        from stockbot.shared.legacy_retirement import require_legacy_authority
        require_legacy_authority()
        self._rotate_partition(now)   # KR 거래일이 바뀌었으면 동결값부터 푼다
        if untrusted_reason is not None:
            self._us_side = us_side_untrusted_overlay(untrusted_reason)
        elif us is None:
            self._us_side = (
                us_side_untrusted_overlay(
                    "US 장부가 사라졌다 — 이 프로세스가 이미 US 레인을 관측했다"
                )
                if self._us_lane_was_observed()
                else US_SIDE_ABSENT
            )
        else:
            try:
                self._us_side = us_side_overlay_krw(
                    us,
                    fx_rate=fx_rate,
                    realized_today_override=self.freeze_us_realized_today(
                        us.realized_net_today, session_settled=session_settled,
                    ),
                )
            except ValueError as exc:   # 기여가 있는 장부 + 환율 미확보 = 분모 산출 불가
                self._us_side = us_side_untrusted_overlay(
                    f"US 환율 미확보 — 합산 분모 산출 불가({exc})"
                )
        return self._us_side

    def kr_side_totals(self) -> ShadowSideTotals | None:
        """이 book 의 KR 항 라이브 뷰(KRW) — 단일 장부 조립·파리티 대조용.

        ``read_kr_shadow_side``(영속 JSON 판독판)와 **같은 집계 규약**이고 여기가 그 원본이다.
        명목자본은 싣지 않는다(장부의 속성 — :func:`compose_shadow_nav_krw` 의 ``nominal_krw``).
        core 슬리브도 포함하지 않는다(게이트가 ``_core_committed_krw`` 로 따로 가산).
        ``None`` = equity 기반 부재(legacy sizer-less) = 게이트 inert 와 같은 상태.
        """
        from stockbot.shared.legacy_retirement import require_legacy_authority
        require_legacy_authority()
        eq_base = self._nominal_equity
        if eq_base is None or not math.isfinite(eq_base) or eq_base <= 0:
            return None
        return ShadowSideTotals(
            realized_net_total=self._realized_net_total_krw,
            realized_net_today=self._realized_net_today_krw,
            unrealized=self._unrealized_mark_krw(),
            gross=self._gross_committed_kr_krw(),
            open_risk=self._open_risk_kr_krw(),
        )

    def _refresh_capital_halt_axes(self) -> tuple[float | None, str | None]:
        """자본-보존 두 축(일손실·누적DD)을 **재산출**하고 ``_capital_halt_active`` 를 갱신한다.

        반환 ``(eq_now, 일손실 차단 사유 | None)``. ``eq_now is None`` = equity 미소싱
        (legacy sizer-less) → 두 축 inert(날조 금지). 일손실 사유는 enforce 모드에서만 문자열이
        나오고 record 모드는 에피소드만 남기고 None 이다(``_capital_halt_note`` 계약).

        진입 게이트(:meth:`_entry_risk_gate_blocked`)와 패스 상단 재산출
        (:meth:`refresh_capital_halt_state`)이 **같은 한 곳**을 부른다 — 구 코드는 이 계산이
        진입 게이트 본문에만 있어 후보 0건 패스·재기동 직후에 일손실 축이 갱신되지 않았다
        (safety-audit S1-2 fail-OPEN).
        """
        eq_base = self._nominal_equity
        if eq_base is None or not math.isfinite(eq_base) or eq_base <= 0:
            return None, None
        unrealized = self._unrealized_mark_krw()
        # STR-2: 분모·분자 모두 **단일 장부**(KR + US 오버레이). US 항 미주입이면 0 이라 이
        # 변경 전과 같은 값이다.
        eq_now = self._single_ledger_equity_krw(eq_base, unrealized)
        kr_equity_now = eq_base + self._realized_net_total_krw + unrealized
        # R3-s2 L1: 일손실 분모를 "그 날 첫 평가 시점 eq_now" 로 동결(live tot_evlu_amt 앵커 대칭).
        # 첫 평가 때 캡처 → 장중 realized/unrealized 변동이 분모를 흔들지 않음. eq_now<=0/비유한이면
        # 미확정 유지(live 앵커<=0 inert 동형) → daily 판정 스킵(DD 는 아래 계속).
        if self._session_anchor_equity_krw is None and math.isfinite(eq_now) and eq_now > 0:
            self._session_anchor_equity_krw = eq_now
        anchor = self._session_anchor_equity_krw
        daily_block: str | None = None
        # US 당일 손익(KRW·동결 실현 + 라이브 미실현). ``None`` = US 당일 실현 **미확인** →
        # 합산 분자를 만들 수 없으므로 그 틱 daily 판정 자체를 건너뛴다(0 으로 강등하면 "US 손실
        # 없음"이 되고, 해소 discard 까지 해버리면 어제 판정을 근거 없이 지운다).
        us_today = self._us_side.today_pnl_krw
        if (
            anchor is not None and math.isfinite(anchor) and anchor > 0
            and us_today is not None
        ):
            daily_pnl_pct = (
                self._realized_net_today_krw + unrealized + us_today
            ) / anchor * 100.0
            if daily_loss_breached(daily_pnl_pct, self._daily_loss_limit_pct):
                # R1: record 모드 = 에피소드 기록 후 통과(None)·enforce = 차단(구 거동).
                daily_block = self._capital_halt_note(
                    "daily_loss", daily_pnl_pct, -self._daily_loss_limit_pct
                )
            else:
                self._capital_halt_active.discard("daily_loss")  # 해소 → 재발 시 새 에피소드
                self._clear_review_agenda("daily_loss")
        # R4-b 검수 ④(peak-lag 비대칭 해소): live durable peak 은 MTM equity HWM(order_loop.py:895) —
        # peak 이 realized-only 로 lag 하면 미실현 고점 후 give-back 경로에서 DD 과소(live 보다 느슨).
        # → 평가 시 peak 도 MTM HWM 으로 상승(HWM=단조 상승만·D7 영속은 다음 mutation persist).
        # STR-2: peak 는 **구성분 쌍**(KR KRW, US USD)으로 들고 비교는 판정 시점 환율로 한다.
        # 환율 재평가가 불가능한 틱(peak 에 US 항이 있는데 이 틱에 US 를 못 읽음)은 peak 갱신도
        # DD 판정도 하지 않는다 — 옛 환율로 굳은 값을 현재 값처럼 쓰지 않는다.
        peak = self._peak_restated_krw()
        if eq_now > 0 and math.isfinite(eq_now) and (
            self._peak_equity_krw is None
            or (peak is not None and eq_now > peak)
        ):
            self._peak_equity_krw = kr_equity_now
            self._peak_us_usd = self._us_side.equity_usd
            peak = self._peak_restated_krw()
        if peak is not None and math.isfinite(peak) and peak > 0 and eq_now < peak:
            dd_pct = (peak - eq_now) / peak * 100.0
            if cumulative_drawdown_breached(dd_pct, self._cumulative_drawdown_limit_pct):
                # STR-5(`STRATEGY.md` §8 대표님 "킬라인은 굳이?"): 누적 DD 는 **경고 축**이다 —
                # enforce 모드에서도 차단하지 않는다(live RiskEngine 이 이 축을 버린 것과 파리티).
                # 실제 감쇠는 사이저 dd 곱수 0.5×(``cumulative_drawdown_pct`` property 가 생산),
                # 기록은 would-have-halted 에피소드(회고 의제 원료)가 맡는다. 반환값을 버리는 것이
                # 곧 "차단 안 함"이다.
                self._capital_halt_note(
                    "cumulative_dd", dd_pct, self._cumulative_drawdown_limit_pct,
                    record_only=True,
                )
            else:
                self._capital_halt_active.discard("cumulative_dd")
                self._clear_review_agenda("cumulative_dd")
        elif peak is not None and math.isfinite(peak) and peak > 0:
            # eq_now >= peak(고점 회복·경신) = DD 0% — 위 분기는 ``eq_now < peak`` 라 여기를 타지
            # 못했고, 그래서 **고점을 회복해도 DD 에피소드가 열린 채로 남았다**(재발이 새 에피소드로
            # 기록되지 않는 구멍·safety-audit). 회복은 해소의 가장 강한 형태다.
            self._capital_halt_active.discard("cumulative_dd")
            self._clear_review_agenda("cumulative_dd")
        return eq_now, daily_block

    def refresh_capital_halt_state(self) -> bool:
        """STR-15: 패스 상단에서 자본-보존 축을 **진입 평가와 무관하게** 재산출한다(반환 = 일손실 정지).

        구 결함(safety-audit S1-2): 축 갱신이 진입 게이트 본문에서만 일어나 ① 오후에 큐를 소진해
        신규 진입 평가가 없는 패스, ② 재기동 직후 첫 게이트 평가 전 창에서 ``daily_loss_halted`` 가
        False 로 남았다 — `STRATEGY.md` §8 "일손실 발동 시 미체결 BUY 전량 취소"의 트리거가
        fail-OPEN 이었다. 이제 회수 직전 매 패스가 이 판정을 새로 낸다.

        손상 북(BROKEN·persist degraded)은 회계 축을 새로 쓰지 않고 마지막 판정을 유지한다
        (진입 게이트의 조기 반환과 같은 규약 — 미상을 정상으로 강등하지 않는다).
        """
        from stockbot.shared.legacy_retirement import require_legacy_authority
        require_legacy_authority()
        if self.measurement_tracking_status == "BROKEN" or self._still_persist_degraded():
            return self.daily_loss_halted
        self._refresh_capital_halt_axes()
        return self.daily_loss_halted

    @property
    def capital_halt_enforced(self) -> bool:
        """자본-보존 한도가 **집행**(차단·회수) 모드인가. record 레인은 기록만 한다.

        record 모드에서 미체결 진입을 회수하면 반사실 레인이 반쯤 집행돼 진입 유형별로 표본이
        잘린다(safety-audit S1-1: MARKET 진입은 살아남고 PULLBACK_LIMIT 은 전량 회수 →
        `STRATEGY.md` §11 net-R cohort 의 setup 축 n=0). kill 회수는 이 게이트와 무관하다 —
        kill 은 모드와 상관없이 실제 사건이다.
        """
        from stockbot.shared.legacy_retirement import require_legacy_authority
        require_legacy_authority()
        return self._capital_halt_mode == "enforce"

    def _entry_risk_gate_blocked(
        self, entry_notional_krw: float, entry_risk_krw: float = 0.0
    ) -> str | None:
        """P0-1(2.7 잔여): RiskEngine 진입 게이트와 동일 판정 — daily-loss / cumulative-DD / gross / heat.

        판정식은 RiskEngine 과 공통(``trade.risk.portfolio_gates`` — daily ``<= -limit``·DD/heat
        ``>= limit``·gross ``>``). equity 기반이 없으면(legacy sizer-less → ``_nominal_equity=None``) inert —
        live 의 ``account_equity <= 0`` inert 와 동형(날조 금지). R4-b-1 정정: 회계 = 닫힌 trade D2 net
        누적 **+ 보유분 미실현 mark**(``_unrealized_mark_krw`` → ``portfolio_gates.unrealized_mark_krw``,
        live ``_compute_mtm`` 과 공통). 이전엔 realized-only 라 open drawdown 을 놓쳐 live 보다 느슨했으나
        (비대칭), 이제 daily-loss·DD·gross 모두 시가평가 입력.
        gross committed = 보유 notional(last_seen_price 우선 시가평가·부재 시 entry 폴백 — live
        ``compute_gross_exposure`` snap→last→avg 폴백 사다리의 **근사 미러** — shadow 는 broker prpr 부재라
        last_seen→entry 2단) + 무장 resting limit notional(주문 약정).
        """
        # A book that failed schema/row restoration is not an empty account.  Treating BROKEN as a
        # cold start would allow a new position to be opened on top of an unknown durable position.
        # Existing positions (when any were recovered before the fault) remain manageable; only
        # exposure-increasing paths are stopped until an operator repairs/reconciles the book.
        if self.measurement_tracking_status == "BROKEN":
            return "shadow_book_restore_broken"
        if self._still_persist_degraded():
            return (
                "shadow_book_persist_degraded: "
                f"consecutive_failures={self.book_persist_consecutive_failures}"
            )
        # STR-2: US 노출 크기를 **모르는** 상태(장부 손상·환율 미확보)에서는 합산 캡을 판정할 수
        # 없다 → 그 틱 신규 진입 보류(fail-closed). US 장부 부재(미확인)는 여기 오지 않는다 —
        # 그때는 KR_ONLY 로 정직 표기하고 KR 항만으로 판정한다(상시 정지가 되는 경로가 아니다).
        if self._us_side.untrusted_reason is not None:
            return f"us exposure unknown — {self._us_side.untrusted_reason}"
        eq_now, _daily_block = self._refresh_capital_halt_axes()
        if eq_now is None:
            return None
        if _daily_block is not None:
            return _daily_block
        if eq_now > 0 and math.isfinite(entry_notional_krw):
            # STR-2: 단일 장부 gross = KR 약정 + US 약정(오버레이·KRW). US 미주입이면 0.
            committed = self._gross_committed_kr_krw() + self._us_side.gross_krw
            # KP-3d: **core(장기 적립) 보유도 같은 자본을 점유한다**. core 는 별도 원장에 살지만
            # ``eq_now`` 분모는 이미 그 미실현을 담고 있어(자본곡선 규약), core 를 committed 에서
            # 빼면 단타 gross 가 core 몫만큼 과소 계상돼 **합산 노출이 캡을 넘는다**(적대검수 재현:
            # core 50% + 단타 100% = 150%). 이 가산은 **보수화 전용**이다 — committed 가 커지므로
            # 새로 차단되는 경우는 core 보유가 실제로 있을 때뿐이고, core 가 없으면 값이 0 이라
            # 기존 거동과 byte-identical 하다.
            core_value, core_reason = self._core_committed_krw()
            if core_reason is not None:
                # core 노출을 **모르는** 상태(원장 손상·저널 유실 의심)에서는 합산 캡을 판정할 수
                # 없다 → 그 틱 신규 진입 보류(fail-closed). 파일 부재(도입 전·보유 0)는 0 이므로
                # 여기 오지 않는다 — 상시 정지가 되는 경로가 아니다.
                return f"core exposure unknown — {core_reason}"
            committed += core_value
            projected_pct = (committed + entry_notional_krw) / eq_now * 100.0
            if gross_exposure_breached(projected_pct, self._max_gross_exposure_pct):
                return (
                    f"projected gross exposure {projected_pct:.1f}% > max "
                    f"{self._max_gross_exposure_pct:.1f}%"
                )
        # R2-b 미러(RiskEngine._chk_portfolio_heat): 포트폴리오 총-R heat cap. committed open-risk(보유
        # per_share_risk*qty_open + resting limit per_share_risk*qty + 미체결 leg risk) + 신규 entry risk
        # 가 equity*portfolio_heat_limit_pct 를 넘으면 차단. gross 순회(:464-478)와 동형 규약(pending_limits·
        # plan pending legs 포함) — notional 대신 R(=진입가-스톱)로 집계. eq_now(=nominal+realized+미실현)
        # 를 분모로 gross 미러와 정합. entry_risk_krw>=0 이 있어야 활성(legacy caller=0=inert).
        if eq_now > 0 and math.isfinite(entry_risk_krw) and entry_risk_krw > 0:
            open_risk = self._open_risk_committed_krw()
            heat_pct = (open_risk + entry_risk_krw) / eq_now * 100.0
            if portfolio_heat_breached(heat_pct, self._portfolio_heat_limit_pct):
                return (
                    f"projected portfolio heat {heat_pct:.2f}% >= max "
                    f"{self._portfolio_heat_limit_pct:.2f}%"
                )
        # F-3 미러(RiskEngine._chk_max_positions): 동시 보유 수 캡. 카운트 축 = book 의 복합키
        # (symbol, strategy) = live 의 open_setup_keys 와 동일 축(공존 setup 각각 1개로 계수 —
        # 관리·스톱이 독립이라 신선도 비용도 개별이다). 여기 도달한 제안은 dedup 을 이미 통과한
        # 미보유 setup 이므로 len >= cap 이면 차단(= 최대 cap 개까지 보유). None = off.
        if self._max_positions is not None and len(self.positions) >= self._max_positions:
            return (
                f"open positions {len(self.positions)} >= max {self._max_positions}"
            )
        return None

    def _symbol_committed_notional_krw(self, symbol: str) -> float:
        """③-b 종목 합산 노출: 이 symbol 의 book 약정 notional 합(전 setup — 공존 포함).

        보유 포지션(시가평가 last_seen 우선·부재 시 entry 폴백 — ``_entry_risk_gate_blocked`` gross 규약
        동형) + 무장 resting limit(limit_price*qty) + 사다리 미체결 leg(trigger*qty). positions 에 이미
        잡힌 심볼의 plan 은 그 leg1 notional 을 position 이 담으므로 pending leg(미체결)만 가산(gross 이중
        계상 방지·기존 규약과 정합). 순회 = 복합키에서 symbol 축 매칭(공존 setup 전부 합산).

        합산식은 ``portfolio_gates.symbol_committed_notional_krw`` 로 단일화(live 배선 시 같은 소스 호출 —
        데이터 소스 분기 이원화 차단·§R3 pattern). 이 메서드는 shadow book 상태를 그 함수의 두 iterable 로
        조립하는 어댑터: positions → ``(last_seen, entry, qty_open)`` (폴백 순수함수 내부) · limits/plans →
        확정가 ``(price, qty)``. plan 은 leg-합을 하나의 ``(sum, 1)`` 로 넘겨 원 ``total += sum(...)`` 결합
        순서를 그대로 보존한다(부동소수점 byte-identity)."""
        position_marks = [
            (sp.last_seen_price, sp.position.entry_price, sp.position.qty_open)
            for key, sp in self.positions.items()
            if _symbol_of(key) == symbol
        ]
        resting_notionals: list[tuple[float, int]] = [
            (pl.limit_price, pl.qty)
            for key, pl in self.pending_limits.items()
            if _symbol_of(key) == symbol
        ]
        for key, sp_plan in self.plans.items():
            if _symbol_of(key) != symbol:
                continue
            resting_notionals.append(
                (
                    sum(
                        leg.trigger_price * _remaining_leg_qty(sp_plan, leg)
                        for leg in sp_plan.plan.pending_legs()
                    ),
                    1,
                )
            )
        return symbol_committed_notional_krw(position_marks, resting_notionals)

    def _symbol_notional_cap_blocked(
        self, symbol: str, new_leg_notional_krw: float
    ) -> str | None:
        """③-b 종목 합산 노출 cap: 이 symbol 의 기존 약정 notional + 신규 leg notional 이 종목 cap 초과면
        진입 REJECT 사유(§7 "글로벌 종목 합산 cap"). cap = 단일-포지션 notional cap(``max_position_pct``)을
        **종목 합산**에 재적용 — 같은 종목 다수 setup 이 한 이름에 과집중하지 않게(신규 매직넘버 0·기존
        상수 재사용). equity 미주입(legacy sizer-less → sizer=None)이면 inert(cap 판정 불가·honest — live
        account_equity<=0 inert 동형). new_leg_notional 비유한이면 skip(fail-open).

        판정식은 ``portfolio_gates.symbol_notional_cap_breached`` 로 단일화(live 공통 소스). sizer/equity
        미주입 게이트(cap 소스 부재)는 여기 잔류(book 상태 소관·어댑터 역할)·로그 메시지도 잔류(§R3 규약)."""
        if self._sizer is None:
            return None  # equity/cap 소스 부재 → inert(단일 진입 경로 byte-identical)
        eq = self._nominal_equity
        if eq is None or not math.isfinite(eq) or eq <= 0:
            return None
        if not math.isfinite(new_leg_notional_krw):
            return None
        cap_pct = self._sizer.params.max_position_pct
        committed = self._symbol_committed_notional_krw(symbol)
        if symbol_notional_cap_breached(committed, new_leg_notional_krw, eq, cap_pct):
            projected = committed + new_leg_notional_krw
            cap_krw = eq * (cap_pct / 100.0)  # 원 인라인 결합 순서 보존(로그 표시 byte-identity)
            return (
                f"symbol notional {projected:,.0f} > cap {cap_krw:,.0f} "
                f"({cap_pct:.1f}% of equity)"
            )
        return None

    def _accrue_realized(self, outcome: ClosedOutcome) -> None:
        """닫힌 trade 의 D2 net 실현손익을 book 자본 회계에 누적(P0-1 게이트 분모). net 미산출(pnl=None·
        exit VWAP 부재 등)이면 gross 폴백, 그것도 없으면 skip(honest — 날조 0 금지). peak 은 상승만."""
        pnl = outcome.pnl
        if pnl is None:
            return
        val = pnl.realized_net_pnl_krw
        if val is None:
            val = pnl.realized_gross_pnl_krw
        if val is None or not math.isfinite(val):
            return
        self._realized_net_total_krw += val
        self._realized_net_today_krw += val
        if self._nominal_equity is not None and self._peak_equity_krw is not None:
            eq_now = self._nominal_equity + self._realized_net_total_krw
            if eq_now > self._peak_equity_krw:
                self._peak_equity_krw = eq_now

    def _external_context_stamp_or_none(self, symbol: str) -> dict[str, object] | None:
        """주입된 스탬프 생산자 호출(미주입 = ``None``). 어떤 예외도 진입 흐름으로 새지 않는다.

        스탬프는 관측물이다 — 산출 실패가 반사실 진입을 취소하면 그 자체가 거동 변경이므로 fail-soft
        (honest 경고 + 스탬프 생략)로 잠근다. 주입 생산자도 자체 fail-soft 지만, 임의 callable 주입에
        대한 방어를 book 쪽에도 둔다(진입 경로 불변식)."""
        if self._external_context_stamp is None:
            return None
        try:
            return self._external_context_stamp(symbol)
        except Exception as exc:  # 관측물 1건이 반사실 진입을 죽이지 않는다
            log.warning(
                "shadow_external_context_stamp_failed",
                extra={"symbol": symbol, "error": repr(exc)[:200]},
            )
            return None

    def _event_window_stamp_or_none(self) -> dict[str, object] | None:
        """주입된 이벤트 창 스탬프 생산자 호출(미주입 = ``None``). fail-soft 계약은 위와 동일 —
        관측물 산출 실패가 반사실 진입을 취소하면 그 자체가 거동 변경이다."""
        if self._event_window_stamp is None:
            return None
        try:
            return self._event_window_stamp()
        except Exception as exc:  # 관측물 1건이 반사실 진입을 죽이지 않는다
            log.warning("shadow_event_window_stamp_failed", extra={"error": repr(exc)[:200]})
            return None

    def _provenance(
        self,
        candidate: CandidateItem,
        *,
        setup_playbook: str | None = None,
        approval_lineage: Mapping[str, object] | None = None,
    ) -> dict[str, object]:
        """ENTRY_SNAPSHOT cohort provenance(진입 시점 동결·look-ahead-safe). pending 도 ARM 시점에 동결해 D7
        영속 → 체결 시(다음 run 가능) 재구성. CandidateItem 전체 보관/복원(취약·required 필드 다수)을 피한다.

        ``setup_playbook`` (③-b 복수 setup 공존): 지정 시 이 후보의 **특정 setup(playbook)**을 primary 로
        동결(strategy_id 는 이 playbook 에서 파생 = 복합키 축). None(구 caller·단일 진입)이면
        ``select_primary_playbook`` 로 sleeve-aware primary(byte-identical·하위호환).

        DK-8: 외부 컨텍스트 counterfactual 스탬프도 **여기 한 곳**에서 동결한다 — 진입 3경로(즉시 진입·
        PULLBACK ARM·사다리 계획)가 전부 이 함수로 provenance 를 만들므로, 스탬프 지점을 여기 두면
        경로별 누락이 구조적으로 불가능하다(스탬프 = 결정 tick 값 동결 = look-ahead-safe)."""
        primary = (
            setup_playbook if setup_playbook is not None
            else select_primary_playbook(candidate.allowed_playbooks, style=candidate.style)
        )
        selected_scenario = next((
            outcome for outcome in (
                candidate.scenario_match_set.outcomes
                if candidate.scenario_match_set is not None else ()
            )
            if outcome.playbook == primary and outcome.status.value == "SUPPORTED"
        ), None)
        candidate_evidence = candidate.candidate_evidence
        prov: dict[str, object] = {
            "symbol": candidate.symbol,
            "candidate_types": list(candidate.candidate_types),
            "allowed_playbooks": list(candidate.allowed_playbooks),
            # F2 sleeve-aware primary(§9.2)/③-b setup 오버라이드: 진입 시점 동결. 소비 4곳은 이 키 우선,
            # 부재(구 레코드·D7 복원) 시 allowed_playbooks[0] fallback(하위호환). setup_playbook 지정 시
            # 그 특정 setup 이 primary(복수 setup 공존 — 각 setup 독립 strategy_id·복합키).
            "primary_playbook": primary,
            "market_cap_krw": candidate.market_cap_krw,
            "scenario_entry": candidate.scenario_entry,
            "scenario_stop": candidate.scenario_stop,
            "scenario_target": candidate.scenario_target,
            "originating_scenario_id": (
                selected_scenario.scenario_id if selected_scenario is not None else None
            ),
            "originating_scenario_revision": (
                selected_scenario.revision if selected_scenario is not None else None
            ),
            "bar_revision": (
                candidate_evidence.bar_revision
                if selected_scenario is not None and candidate_evidence is not None else None
            ),
            # S01-Q3: ORB 기하 원천(진입 시점 동결·look-ahead-safe). orb_range_pct/vs_orb15 파생 입력.
            "orb_high": candidate.key_levels.orb_high,
            "orb_low": candidate.key_levels.orb_low,
            "orb_high_15m": candidate.key_levels.orb_high_15m,
            "orb_low_15m": candidate.key_levels.orb_low_15m,
            # 통합검수 퀀트-F1(2026-07-06): S08 catalyst 유형/age 진입 시점 동결 — 없으면 S08 plan 이
            # 선언한 소비자("CATALYST_* 유형별 net-R cohort")가 저널에서 유형을 못 본다(4단 계보 단절·
            # F13-j 동형). 스캔 시점 확정값 = look-ahead-safe. 부재 = None(honest).
            "catalyst_type": next(
                (v for v in candidate.engine_votes if v.startswith("CATALYST_")), None
            ),
            "catalyst_age_sec": candidate.key_levels.catalyst_age_sec,
            # Exact Shadow manifest 에서 온 **선택 계보**(LLM 전용 아님). 승인되지 않은 테스트/legacy
            # 호출은 None 이다. 완결성 요건은 출처별로 다르다(DK-18 S5-③④·shadow_approval.reserve):
            # ``cohort=LLM_SELECTED`` 는 모델·프롬프트·fact/plan fingerprint 가, ``DETERMINISTIC_FALLBACK``
            # 은 manifest_id·universe_fingerprint·selection_rule 이 완전할 때만 여기 도달한다
            # (fallback 은 모델과 무관하게 성립하므로 model=None 이 정상이다).
            "llm_selection": dict(approval_lineage) if approval_lineage is not None else None,
        }
        # DK-8: 스탬프 부재(생산자 미주입·번들 없음·판독 실패) = 키 자체를 만들지 않는다 — 빈 dict·
        # 중립값을 날조하면 "외부 컨텍스트를 봤는데 무의미했다"와 "볼 문서가 없었다"가 구분 불가해진다.
        # SH-9.2⑥ 이벤트 창 would-block 도 같은 규약(부재 = 키 없음)으로 **나란히** 싣는다.
        entry_meta = {
            key: value
            for key, value in (
                ("external_context", self._external_context_stamp_or_none(candidate.symbol)),
                ("event_window", self._event_window_stamp_or_none()),
            )
            if value is not None
        }
        if entry_meta:
            prov["entry_meta"] = entry_meta
        return prov

    def _setup_strategy_id(
        self, candidate: CandidateItem, setup_playbook: str | None
    ) -> str | None:
        """③-b: 이 setup 의 strategy_id(dedup·복합키 축). setup_playbook 지정 = 그 playbook 의 strategy,
        None = sleeve-aware primary(단일 진입·하위호환). 미등록 playbook = None(호출부가 그 setup 만 거부)."""
        primary = (
            setup_playbook if setup_playbook is not None
            else select_primary_playbook(candidate.allowed_playbooks, style=candidate.style)
        )
        spec = resolve_strategy(primary) if primary else None
        return spec.strategy_id if spec is not None else None

    def _ladder_leg_verdict(
        self,
        key: str,
        plan: TranchePlan,
        candidate: CandidateItem | None,
        snapshot: PriceSnapshot,
        *,
        raw_rvol: float | None,
        now: datetime,
    ) -> ScenarioVerdict:
        """2차+ leg 발화 시점의 시나리오 판정(STR-19) — live ``_tick_ladder`` 와 **같은 계약**.

        후보를 못 찾으면(스캔 드랍·전략 불일치·직접 호출) 무효화 축을 평가할 수 없다 →
        ``report=None`` 으로 넘겨 TTL·도달만 본다(평가 안 한 것을 통과로 바꾸지 않되, 없는 사실을
        무효화로 날조하지도 않는다 — ``decide_scenario_verdict`` 계약). ``grade`` 는 이 경로가
        산출하지 않으므로 None(미상 — C 로 날조 금지).
        """
        setup_pb = _setup_playbook_for_plan(candidate, key)
        report = (
            evaluate_candidate_invalidation(
                candidate, snapshot, raw_rvol=raw_rvol, setup_playbook=setup_pb,
                trigger_ref=(
                    plan.legs[0].trigger_price if candidate_is_breakout(candidate) else None
                ),
            )
            if candidate is not None and setup_pb is not None else None
        )
        verdict, _reason = decide_scenario_verdict(
            report,
            reached_zone=True,      # 이 지점 도달 = 계획가 터치 평가 중
            expired=bool(
                candidate is not None
                and candidate.expires_at
                and is_expired(candidate.expires_at, now)
            ),
            grade=None,
        )
        return verdict

    def _emit_deny(
        self,
        candidate: CandidateItem,
        setup_playbook: str | None,
        *,
        action: str,
        reason: str,
        hard_block: str | None = None,
        liquidity_meta: Mapping[str, object] | None = None,
    ) -> None:
        """W5-L2: armed-but-denied 반사실 진입(would_trigger 후보의 거절)을 원장에 영속(order path 동형).

        playbook/situation = 이 setup 의 primary + 전략 성격축(resolve_strategy SSOT — _setup_strategy_id 와
        같은 축·이원화 0). fail-soft(DenyLedger.record 가 예외 삼킴). trade-inert(측정 substrate).

        ``liquidity_meta`` (L1-3): 사이징 실패 거부에 유동성 분모 계보(ADV 값·official/mixed/proxy)를
        함께 남긴다 — ``not_sizable: participation_cap_below_one_share`` 가 **어떤 분모** 때문이었는지
        원장만으로 읽히게(order path deny features 의 ``liquidity`` 구획과 같은 이름)."""
        primary = (
            setup_playbook if setup_playbook is not None
            else select_primary_playbook(candidate.allowed_playbooks, style=candidate.style)
        )
        spec = resolve_strategy(primary) if primary else None
        self._deny_ledger.record(
            build_deny_record(
                symbol=candidate.symbol,
                trading_date=self._realized_today_date or "",
                source="shadow",
                action=action,
                reason=reason,
                hard_block=hard_block,
                playbook=primary,
                situation=(spec.situation if spec is not None else None),
                would_trigger=True,
                features=(
                    {"liquidity": dict(liquidity_meta)} if liquidity_meta else None
                ),
            )
        )

    def consider_entry(
        self,
        candidate: CandidateItem,
        snapshot: PriceSnapshot,
        *,
        would_trigger: bool,
        now: datetime,
        intent: TriggerIntent | None = None,
        limit_price: float | None = None,
        atr: float | None = None,
        support_floor: float | None = None,
        risk_multiplier: float = 1.0,
        conviction: dict | None = None,
        structure_stop: float | None = None,
        setup_playbook: str | None = None,
        regime_state: str | None = None,
        approval_lineage: Mapping[str, object] | None = None,
        avg_daily_turnover_krw: float | None = None,
        liquidity_meta: Mapping[str, object] | None = None,
    ) -> bool:
        """would_trigger 한 후보를 반사실 진입. 진입(또는 resting-limit ARM) 성공 시 True.

        ``regime_state`` (W5-L1b): 진입 tick board-routed 레짐(ev.regime_state_used) — provenance 로
        동결돼 ENTRY_SNAPSHOT feature_snapshot["market_regime"] 가 된다(cohort regime 축). None=미기입(honest).

        ``intent``=PULLBACK_LIMIT → 즉시 진입이 아니라 앵커(``limit_price``)에 반사실 resting limit ARM
        (``consider_arm_limit`` 위임·order_loop 미러: 풀백 체결은 ``consider_pending``). 그 외/None=IMMEDIATE
        → 관측가 즉시 진입(기존 동작·하위호환 — ``intent`` 미지정 호출은 IMMEDIATE).

        ``atr``/``support_floor``(2.6-④): sizer 주입 시 order_loop 과 동일한 ATR sizer stop 도출에 사용(IMMEDIATE 는
        support_floor=None=순수 ATR stop). sizer 미주입(기본)이면 무시 → scenario_stop(byte-identical).

        ``setup_playbook`` (③-b 복수 setup 공존): 지정 시 이 후보의 **특정 setup(playbook)**으로 진입한다
        (strategy_id 를 이 playbook 에서 파생 → 복합키 축). dedup 은 그 (symbol, strategy) 중복만 차단하고
        같은 종목의 다른 setup 은 공존시킨다(단, 종목 합산 노출 cap 통과 시). None(구 caller·단일 진입) =
        sleeve-aware primary(byte-identical·하위호환).

        IMMEDIATE 진입 거부(False·honest): not would_trigger / 이 (symbol, strategy) 이미 보유·무장 /
        종목 합산 cap 초과 / cap 만점(committed) / 미등록 setup(strategy None) / 관측가 비유한 / stop 산출
        실패(sizer no_entry 또는 scenario_stop 부재·stop>=price) / qty<1 / Position 계약 위반.
        """
        from stockbot.shared.legacy_retirement import require_legacy_authority
        require_legacy_authority()
        self._rotate_partition(now)  # D4: trade_events 를 이 패스의 KST trading_date 파티션으로 회전
        if would_trigger and intent is TriggerIntent.PULLBACK_LIMIT:
            return self.consider_arm_limit(
                candidate, snapshot, limit_price=limit_price, now=now, atr=atr, support_floor=support_floor,
                avg_daily_turnover_krw=avg_daily_turnover_krw,
                liquidity_meta=liquidity_meta,  # L1-3: 분모 계보 승계(경로별 스탬프 누락 방지)
                risk_multiplier=risk_multiplier, conviction=conviction, structure_stop=structure_stop,
                setup_playbook=setup_playbook, regime_state=regime_state,
            )
        sym = candidate.symbol
        if not would_trigger:
            return False
        # ③-b: 미등록 setup 은 그 setup 만 거부(_open 게이트를 진입 前으로 당겨 committed 헛점유 차단·
        # consider_arm_limit 동형). strategy None = 좀비 차단.
        strat_id = self._setup_strategy_id(candidate, setup_playbook)
        if strat_id is None:
            log.info(
                "shadow_entry_reject_no_strategy",
                extra={"symbol": sym, "setup_playbook": setup_playbook},
            )
            # W5-L2: armed-but-denied 원장(order path entry_reject_no_strategy 동형).
            self._emit_deny(candidate, setup_playbook, action="REJECT", reason="no_registered_strategy")
            return False
        # ③-b dedup: 같은 (symbol, strategy) 중복만 차단(공존 개방 — 다른 setup 은 허용·종목 cap 이 유계).
        # dedup 은 deny 가 아니다(이미 book 보유·중복) → 원장 미기입.
        if self.has_setup(sym, strat_id):
            return False
        # RiskEngine disclosure hard block: 상폐/횡령급 공시 플래그 후보는 live 가 차단하므로
        # shadow 도 진입하지 않는다(충실도 — live 가 안 사는 trade 를 cohort 에 넣지 않음).
        if risk_flag_blocked(candidate.risk_flags, "disclosure_block"):
            self._emit_deny(candidate, setup_playbook, action="BLOCK", reason="disclosure_block",
                            hard_block="disclosure_block")
            return False
        # RiskEngine._chk_liquidity: 저유동 플래그 후보는 live 가 LIQUIDITY_TOO_LOW hard-block →
        # shadow 도 진입 거부(live 가 안 사는 trade 의 cohort 오염 차단).
        if risk_flag_blocked(candidate.risk_flags, "low_liquidity"):
            log.info("shadow_entry_reject_low_liquidity", extra={"symbol": sym})
            self._emit_deny(candidate, setup_playbook, action="BLOCK", reason="liquidity_too_low",
                            hard_block="liquidity_too_low")
            return False
        arrival = snapshot.price
        if not math.isfinite(arrival) or arrival <= 0:
            self._emit_deny(candidate, setup_playbook, action="REJECT", reason="price_not_finite")
            return False
        if self._buy_entry_blocked(snapshot):
            # 상한가 매도잔량 부재에서는 MARKET BUY 즉시체결을 발명하지 않는다. 현 상한가를 BUY LIMIT
            # 상한으로 durable ARM 하면 실제 큐잉과 같은 방향이며, 공급이 나타난 뒤에만 체결된다.
            return self.consider_arm_limit(
                candidate,
                snapshot,
                limit_price=arrival,
                now=now,
                atr=atr,
                support_floor=None,
                risk_multiplier=risk_multiplier,
                conviction=conviction,
                structure_stop=structure_stop,
                setup_playbook=setup_playbook,
                regime_state=regime_state,
                approval_lineage=approval_lineage,
                avg_daily_turnover_krw=avg_daily_turnover_krw,
                liquidity_meta=liquidity_meta,  # L1-3: 분모 계보 승계
            )
        # IMMEDIATE: support_floor=None(순수 ATR stop·order_loop.py:2024). 사이징/stop 은 ARRIVAL(결정가) 기준
        # (order_loop: 결정가에 사이징, 체결은 deferred). MARKET 매수라 관측가↑ 체결 → Position 은 slipped fill 로
        # 재빌드(per_share_risk=fill-stop·Position 계약·order_loop _build_position_on_fill 동형).
        resolved, _size_deny = self._resolve_stop_qty(
            symbol=candidate.symbol,
            decision_price=arrival, atr=atr, market_cap_krw=candidate.market_cap_krw,
            support_floor=None, fallback_stop=candidate.scenario_stop,
            risk_multiplier=risk_multiplier,  # P2: graded conviction 배수(order_loop parity)
            structure_stop=structure_stop,    # S0D-D0: 전략 구조 스톱(order_loop parity)
            avg_daily_turnover_krw=avg_daily_turnover_krw,  # 참여율 상한(order_loop parity)
        )
        if resolved is None:
            # W5-L2: 사이징 실패(qty<1·stop 산출 불가·allocator 예산 소진) = 진입 거부(order path
            # not_sizable 동형). 사유는 사이저가 준 것을 그대로 승계한다(entry_decider 와 같은 형식).
            self._emit_deny(candidate, setup_playbook, action="REJECT", reason=_size_deny,
                            liquidity_meta=liquidity_meta)
            return False
        stop, qty, stop_basis, _liq_stamp = resolved
        # EB-0: stop-width hard REJECT 제거(시나리오 백드). 넓은 stop 은 위 1R 사이징으로 qty↓;
        # qty=0 은 _resolve_stop_qty 가 이미 None. 측정 로그만 잔존.
        sw_note = self._stop_width_note(arrival, stop, candidate.style)
        if sw_note is not None:
            log.info("shadow_entry_stop_wide_sized", extra={"symbol": sym, "note": sw_note})
        # T-3: 최소 R:R(RiskEngine._chk_min_rr 미러·체인 순서 = stop-width 직후). 결정가(arrival)
        # 기준 R:R 이 sleeve 최소 미달이면 REJECT. target=None(트레일)면 면제.
        rr_blocked = self._min_rr_blocked(
            arrival, stop, candidate.scenario_target, candidate.style, candidate=candidate,
        )
        if rr_blocked is not None:
            log.info("shadow_entry_rr_too_low", extra={"symbol": sym, "reason": rr_blocked})
            self._emit_deny(candidate, setup_playbook, action="REJECT", reason=f"rr_too_low:{rr_blocked}")
            return False
        # P0-1: order_loop RiskEngine 진입 게이트 미러(daily-loss/DD/gross/heat). qty 확정 후(gross 는
        # notional·heat 는 R 필요). R2-b: 이번 제안의 리스크 = (arrival-stop)*qty(결정가 기준·live 미러).
        blocked = self._entry_risk_gate_blocked(arrival * qty, (arrival - stop) * qty)
        if blocked is not None:
            log.info("shadow_entry_risk_blocked", extra={"symbol": sym, "reason": blocked})
            # 이 게이트는 live RiskEngine hard-block(daily-loss/DD/gross/heat) 미러 → BLOCK.
            self._emit_deny(candidate, setup_playbook, action="BLOCK", reason=blocked, hard_block=blocked)
            return False
        # ③-b 종목 합산 노출 cap(§7): 이 종목의 기존 setup notional + 신규 leg notional 이 종목 cap 초과면
        # REJECT(공존이 한 이름에 과집중하지 않게). sizer 미주입이면 inert(단일 진입 byte-identical).
        cap_blocked = self._symbol_notional_cap_blocked(sym, arrival * qty)
        if cap_blocked is not None:
            log.info("shadow_entry_symbol_cap", extra={"symbol": sym, "reason": cap_blocked})
            self._emit_deny(candidate, setup_playbook, action="REJECT", reason=f"symbol_cap:{cap_blocked}")
            return False
        # F1②+F2: MARKET BUY 합성 체결가 = arrival↑(불리 slippage·size 항 시도) + KR 호가 정렬. sigma 는 진입
        # 시점 일봉 ATR 로 근사(atr/arrival·bps). ADV 는 candidate 계약 미보유 → adv=None(size 항 폴백·정직 로그).
        _sigma_bps = (
            atr / arrival * 10_000.0
            if (atr is not None and math.isfinite(atr) and atr > 0.0)
            else None
        )
        entry_fill = self._broker.market_fill_price(
            arrival, Side.BUY, spread_bps=self._spread_bps(snapshot),
            notional=arrival * qty, adv=None, sigma_daily_bps=_sigma_bps,
        )
        prov = self._provenance(
            candidate, setup_playbook=setup_playbook, approval_lineage=approval_lineage,
        )
        prov["arrival_price"] = arrival  # F1①: 결정시점 arrival(=관측가) 별도 스레딩 → EntrySnapshot 잔차 센서
        prov["stop_basis"] = stop_basis  # S0D-D0: cohort 측정축(구조 vs ATR)
        # S0D-D1 동결 + 가드(2026-07-05 S02 검수 MAJOR-1·order_loop 미러): 레벨 >= entry 면 미운반 —
        # stale 동결 vwap 가 진입 첫 폴부터 anticipatory breach 를 만드는 즉발 오청산 차단.
        prov["structure_lo"] = (structure_stop if structure_stop is not None
                                and structure_stop < entry_fill else None)
        # M-2 트레일 Chandelier 앵커(flow/13 S0D §4 M-2): 진입 시점 일봉 ATR 동결(_open 이 Position.
        # atr_at_entry 로 스탬프). None/비유한 = 미스탬프 → chandelier 미평가(순수 fixed-R 트레일).
        prov["daily_atr"] = atr
        merge_liquidity_stamp(prov, liquidity_meta, _liq_stamp)  # L1-3
        if conviction is not None:
            prov["conviction"] = dict(conviction)  # P2: 등급 provenance(ENTRY_SNAPSHOT feature 스탬프)
        if isinstance(regime_state, str) and regime_state:
            # W5-L1b: 진입 tick 레짐 동결(look-ahead-safe) → feature_snapshot["market_regime"](cohort 축)
            prov["regime_state_used"] = regime_state
        return self._open(
            prov,
            entry_price=entry_fill,
            stop=stop,
            qty=qty,
            now=now,
            snapshot=snapshot,
            requested_qty=qty,
            execution_condition="MARKET_OBSERVED",
            reason_code=EventReason.ENTRY_IMMEDIATE,
        )

    def consider_loose_plan_entry(
        self,
        candidate: CandidateItem,
        snapshot: PriceSnapshot,
        *,
        now: datetime,
        tranche_fraction: float,
        atr: float | None = None,
        risk_multiplier: float = 1.0,
        conviction: dict | None = None,
        structure_stop: float | None = None,
        setup_playbook: str | None = None,
        regime_state: str | None = None,
        entry_meta: dict[str, object] | None = None,
        approval_lineage: Mapping[str, object] | None = None,
        avg_daily_turnover_krw: float | None = None,
        liquidity_meta: Mapping[str, object] | None = None,
    ) -> bool:
        """Loose IMMEDIATE 1차와 남은 수량을 기존 ShadowPlan에 함께 등록한다."""
        from stockbot.shared.legacy_retirement import require_legacy_authority
        require_legacy_authority()
        self._rotate_partition(now)
        sym = candidate.symbol
        primary = (
            setup_playbook
            if setup_playbook is not None
            else select_primary_playbook(candidate.allowed_playbooks, style=candidate.style)
        ) or ""
        spec = resolve_strategy(primary)
        if spec is None or self.has_setup(sym, spec.strategy_id):
            return False
        if risk_flag_blocked(candidate.risk_flags, "disclosure_block"):
            self._emit_deny(candidate, setup_playbook, action="BLOCK", reason="disclosure_block",
                            hard_block="disclosure_block")
            return False
        if risk_flag_blocked(candidate.risk_flags, "low_liquidity"):
            self._emit_deny(candidate, setup_playbook, action="BLOCK", reason="liquidity_too_low",
                            hard_block="liquidity_too_low")
            return False
        if self._nominal_equity is None or not snapshot.has_finite_price():
            return False
        resolved, _size_deny = self._resolve_stop_qty(
            symbol=sym,
            decision_price=snapshot.price,
            atr=atr,
            market_cap_krw=candidate.market_cap_krw,
            support_floor=None,
            fallback_stop=candidate.scenario_stop,
            risk_multiplier=risk_multiplier,
            structure_stop=structure_stop,
            avg_daily_turnover_krw=avg_daily_turnover_krw,  # 참여율 상한(order_loop parity)
        )
        if resolved is None:
            self._emit_deny(candidate, setup_playbook, action="REJECT", reason=_size_deny,
                            liquidity_meta=liquidity_meta)
            return False
        stop, planned_qty, _stop_basis, _liq_stamp = resolved
        self._plan_seq_next()
        tranche = build_loose_tranche_plan(
            plan_id=f"{self._run_id}:{sym}:plan{self._plan_seq}",
            symbol=sym,
            entry_price=snapshot.price,
            plan_stop=stop,
            planned_qty=planned_qty,
            tranche_fraction=tranche_fraction,
            structures_below=build_structures_below(candidate.key_levels, anchor=snapshot.price),
            account_equity=self._nominal_equity,
            max_position_pct=(self._sizer.params.max_position_pct if self._sizer is not None else 20.0),
            created_at=now,
        )
        if tranche is None:
            return False
        return self._finalize_ladder_plan(
            candidate,
            snapshot,
            tranche,
            primary=primary,
            now=now,
            atr=atr,
            structure_lo=tranche.legs[-1].trigger_price,
            track_hi=tranche.legs[0].trigger_price,
            track_lo=tranche.legs[-1].trigger_price,
            conviction=conviction,
            regime_state=regime_state,
            entry_meta=entry_meta,
            first_is_immediate=True,
            approval_lineage=approval_lineage,
            # L1-3: 계획 총량이 아니라 **1차 사이징**이 받은 상한 스탬프(loose 1차 = 단일 진입).
            liquidity_meta=liquidity_meta,
            sizing_stamp=_liq_stamp,
        )

    def _resolve_stop_qty(
        self,
        *,
        symbol: str,
        decision_price: float,
        atr: float | None,
        market_cap_krw: float | None,
        support_floor: float | None,
        fallback_stop: float | None,
        risk_multiplier: float = 1.0,
        structure_stop: float | None = None,
        avg_daily_turnover_krw: float | None = None,
    ) -> tuple[tuple[float, int, str, dict[str, object]] | None, str]:
        """진입 ``((stop, qty, stop_basis), deny_reason)`` 산출 — 실패 시 첫 원소 None + **사유**. sizer 주입 시 order_loop 과 동일 ATR sizer(``size_long``:
        atr_mult x ATR·구조/support_floor·notional cap) → cohort R 분모(per_share_risk=decision-stop)가
        실거래와 일치. ATR 부재/비유한이면 0 → size_long invalid_inputs → None(no entry·order_loop 동형).
        ``structure_stop``(S0D-D0): 전략 stop_source 레벨 — sizer 에 넘겨 구조 스톱 도출(support_floor 와
        상호배타이므로 structure 있으면 support_floor 미전달·order_loop 동형). sizer 미주입(기본):
        scenario_stop(fallback) + nominal R 사이징(byte-identical·basis="scenario_stop"). None=진입 불가.
        C3(2026-07-12): 산출 qty 에 allocator 예산 cap 적용(order_loop 동형 미러 — 같은 어댑터·같은
        6% heat SSOT·drawdown throttle). 예산 소진 = None(무진입).

        ``deny_reason`` (2026-09-07): 실패 사유를 **버리지 않고** 호출부 원장까지 올린다 —
        order path 의 ``entry_decider`` 가 남기는 ``f"not_sizable: {sizing.reason}"`` 과 같은 형식이라
        (예: ``not_sizable: participation_cap_below_one_share``) shadow deny 원장에서도 "왜 못 샀나"가
        읽힌다. 구 코드는 세 원인(참여율/명목/예산 소진)을 전부 ``"not_sizable"`` 한 단어로 뭉갰다.
        성공 시 ``deny_reason`` 은 빈 문자열.

        ``avg_daily_turnover_krw`` (2026-09-06): 참여율 상한의 분모(N일 평균 거래대금). order_loop 과
        **같은 사이저 인자**라 shadow 수량도 같은 clip 을 받는다 — 여기만 빠지면 저유동 종목의 shadow
        R 분모가 실거래보다 커져 cohort 성과가 낙관 편향된다. None = ADV 미가용(clip 미적용·구 동작)."""
        stop: float | None
        if self._sizer is not None:
            # self._sizer and self._nominal_equity are set together, both gated on
            # `sizing_params is not None` in __init__ — see there.
            assert self._nominal_equity is not None
            atr_val = atr if (atr is not None and math.isfinite(atr)) else 0.0
            sizing = self._sizer.size_long(
                entry_price=decision_price, atr=atr_val, account_equity=self._nominal_equity,
                tier=classify_market_cap_tier(market_cap_krw),
                support_floor=None if structure_stop is not None else support_floor,
                risk_multiplier=risk_multiplier,
                structure_stop=structure_stop,
                # 참여율 상한(order_loop parity): ADV 미가용(None/NaN)이면 clip 미적용 = 구 동작.
                avg_daily_turnover_krw=avg_daily_turnover_krw,
            )
            if not sizing.sizable:
                return None, f"not_sizable: {sizing.reason}"
            stop, qty, basis = sizing.stop_loss, sizing.qty, sizing.stop_basis
            # L1-3: 어떤 상한이 얼마나 물었는지를 결과와 함께 올린다(구 코드는 사이저 로그에만 남아
            # 원장에서 셀 수 없었다). ADV 미가용이면 participation_pct 는 NaN 그대로(0 강등 금지).
            liq_stamp: dict[str, object] = {
                "participation_pct": sizing.participation_pct,
                "capped_by": sizing.capped_by,
                "max_participation_pct": self._sizer.params.max_participation_pct,
            }
        else:
            # legacy(sizer 미주입): scenario_stop + nominal R 사이징.
            stop = fallback_stop
            if (
                stop is None
                or not math.isfinite(decision_price)
                or not math.isfinite(stop)
                or not (decision_price > stop > 0.0)
            ):
                return None, "not_sizable: no_usable_scenario_stop"
            qty = self._size(decision_price - stop, risk_multiplier=risk_multiplier)
            if qty < 1:
                return None, "not_sizable: risk_budget_below_one_share"
            basis = "scenario_stop"
            # legacy(사이저 미주입) = 참여율 상한 자체가 없는 경로 → 적용값 없음(날조 금지).
            liq_stamp = {}
        # C3(owner 승인 2026-07-12): allocator 배분층 미러 — order_loop 단일 진입과 같은 어댑터/수식.
        # equity 기반 없음(_allocator_inputs None) = inert(게이트 inert 동형·구 caller byte-identical).
        _ai = self._allocator_inputs()
        if _ai is not None:
            eq_now, open_risk = _ai
            base_risk = (decision_price - stop) * qty
            if math.isfinite(base_risk) and base_risk > 0:
                cap = allocator_cap_for_entry(
                    symbol=symbol,
                    base_risk_krw=base_risk,
                    base_notional_krw=decision_price * qty,
                    equity_krw=eq_now,
                    open_risk_krw=open_risk,
                    portfolio_risk_budget_pct=self._portfolio_heat_limit_pct,
                )
                if cap.cap_risk_krw < base_risk - 1e-9:
                    new_qty = math.floor(qty * (cap.cap_risk_krw / base_risk))
                    # margin-of-safety(경계·order_loop 동형): floor 가 cap(=남은 예산)과 정확히
                    # 일치하면 heat 게이트(>= breach)가 축소 진입을 차단 → 1주 더 줄여 strictly-below.
                    _psr = decision_price - stop
                    if new_qty >= 1 and _psr > 0 and _psr * new_qty >= cap.cap_risk_krw - 1e-9:
                        new_qty -= 1
                    log.info(
                        "shadow_c3_allocator_cap",
                        extra={"symbol": symbol, "qty_before": qty, "qty_after": new_qty,
                               "reasons": list(cap.reason_codes)},
                    )
                    if new_qty < 1:
                        # 예산 소진 = 무진입(live allocator_budget_exhausted 동형·사유 승계)
                        return None, "not_sizable: allocator_budget_exhausted"
                    qty = new_qty
                    liq_stamp = {**liq_stamp, "capped_by": "allocator_budget"}
        return (stop, qty, basis, liq_stamp), ""

    def _spread_bps(self, snapshot: PriceSnapshot | None) -> float | None:
        """라이브 bid/ask → 스프레드(bps). 양측·비교차(ask>=bid)·양의 mid 일 때만(signals_assembler 동형). 없으면 None."""
        if snapshot is None:
            return None
        bid, ask = snapshot.bid, snapshot.ask
        if bid is None or ask is None or not math.isfinite(bid) or not math.isfinite(ask) or ask < bid:
            return None
        mid = (bid + ask) / 2.0
        return (ask - bid) / mid * 10_000.0 if mid > 0 else None

    def consider_arm_limit(
        self,
        candidate: CandidateItem,
        snapshot: PriceSnapshot,
        *,
        limit_price: float | None,
        now: datetime,
        atr: float | None = None,
        support_floor: float | None = None,
        risk_multiplier: float = 1.0,
        conviction: dict | None = None,
        structure_stop: float | None = None,
        setup_playbook: str | None = None,
        regime_state: str | None = None,
        approval_lineage: Mapping[str, object] | None = None,
        avg_daily_turnover_krw: float | None = None,
        liquidity_meta: Mapping[str, object] | None = None,
    ) -> bool:
        """PULLBACK_LIMIT would_trigger → 앵커(``limit_price``)에 반사실 resting limit ARM(즉시 진입 아님). True=무장.

        ``regime_state`` (W5-L1b): ARM(결정) 시점 board-routed 레짐 — provenance 동결(D7 왕복 보존) →
        체결 시 ENTRY_SNAPSHOT feature_snapshot["market_regime"](look-ahead-safe·체결 tick 아닌 결정 tick 값).

        order_loop 충실 미러(order_loop.py:1899-2024): PULLBACK_LIMIT 은 관측가 진입이 아니라 앵커에 buy LIMIT 을
        rest 하고, **KR 호가단위로 내림(round_to_kr_tick down)한 LIMIT 으로 사이징**(order_loop.py:2004 — 송신가=체결
        상한=sizing 가가 모두 정렬가로 일치)한다. stop 은 sizer 주입 시 order_loop 과 동일 ATR sizer stop(``atr``·
        ``support_floor``[zone 하단 lowering·order_loop.py:2024 PULLBACK 만 운반]), 미주입이면 scenario_stop. 실제
        체결은 가격이 앵커로 풀백(price<=anchor)할 때 ``consider_pending`` 에서 anchor 에 일어난다. 미체결 = stale reap.

        ``setup_playbook`` (③-b): 지정 시 그 특정 setup 으로 무장(strategy_id 파생·복합키 축). dedup 은 그
        (symbol, strategy) 중복만 차단. None(구 caller) = sleeve-aware primary(byte-identical).

        거부(False·honest): limit_price 부재·비유한·<=0 / 호가정렬 결과<=0(sub-tick) / 이 (symbol, strategy)
        이미 보유·무장 / 종목 합산 cap 초과 / cap 만점(committed) / 미등록 setup(strategy None) / stop 산출
        실패(sizer no_entry 또는 scenario_stop 부재·anchor<=stop) / qty<1.
        """
        from stockbot.shared.legacy_retirement import require_legacy_authority
        require_legacy_authority()
        sym = candidate.symbol
        # R2 이월(R1 검수 S3-1): strategy 게이트를 ARM(약정) 시점에 미러 — _open 과 동일한 None 거부.
        # 등록 playbook 없는 setup 이 pending ARM 으로 committed 슬롯을 점유한 뒤 체결(_open)에서야 거부되면
        # 거부 *시점*이 live(제출 시점 거부, R1)와 비대칭이라 committed cap 을 헛점유한다. 여기서 선차단.
        strat_id = self._setup_strategy_id(candidate, setup_playbook)
        if strat_id is None:
            log.info(
                "shadow_arm_reject_no_strategy",
                extra={"symbol": sym, "setup_playbook": setup_playbook},
            )
            # W5-L2b: armed-but-denied 원장(consider_entry no_registered_strategy 동형).
            self._emit_deny(candidate, setup_playbook, action="REJECT", reason="no_registered_strategy")
            return False
        if self.has_setup(sym, strat_id):  # ③-b: (symbol, strategy) 중복만 차단(공존 개방)
            return False  # dedup 은 deny 아님(이미 보유·중복) → 원장 미기입(consider_entry 동형)
        if risk_flag_blocked(candidate.risk_flags, "disclosure_block"):  # consider_entry 와 동일
            self._emit_deny(candidate, setup_playbook, action="BLOCK", reason="disclosure_block",
                            hard_block="disclosure_block")
            return False
        # RiskEngine._chk_liquidity: 저유동 플래그 후보는 ARM(약정) 시점에도 거부 — live 가
        # PULLBACK_LIMIT 제출 前 LIQUIDITY_TOO_LOW hard-block 하는 것과 동형(consider_entry 와 동일).
        if risk_flag_blocked(candidate.risk_flags, "low_liquidity"):
            log.info("shadow_arm_reject_low_liquidity", extra={"symbol": sym})
            self._emit_deny(candidate, setup_playbook, action="BLOCK", reason="liquidity_too_low",
                            hard_block="liquidity_too_low")
            return False
        if limit_price is None or not math.isfinite(limit_price) or limit_price <= 0.0:
            # W5-L2b: 무장 앵커가 비유한/음수 = 진입가 부재(consider_entry price_not_finite 동형).
            self._emit_deny(candidate, setup_playbook, action="REJECT", reason="limit_not_finite")
            return False
        # KR 호가단위 내림(order_loop.py:2004 동형) — 송신가/체결상한/사이징가 단일 정렬가. raw limit 로 사이징하면
        # order_loop 과 entry/per_share_risk 가 미세 발산(이 슬라이스가 없애려는 바로 그 divergence).
        anchor = float(round_to_kr_tick(limit_price, "down"))
        if anchor <= 0.0:  # sub-tick 입력 방어
            self._emit_deny(candidate, setup_playbook, action="REJECT", reason="limit_subtick")
            return False
        # stop/qty 산출(2.6-④): sizer 주입 시 ATR stop(support_floor lowering), 미주입이면 scenario_stop. decision
        # =anchor(order_loop: 정렬 LIMIT 기준 사이징). anchor<=stop 또는 sizer no_entry 면 None → 무장 거부.
        resolved, _size_deny = self._resolve_stop_qty(
            symbol=candidate.symbol,
            decision_price=anchor, atr=atr, market_cap_krw=candidate.market_cap_krw,
            support_floor=support_floor, fallback_stop=candidate.scenario_stop,
            risk_multiplier=risk_multiplier,  # P2: ARM 시점 등급 배수(체결 시 그대로 사용)
            structure_stop=structure_stop,    # S0D-D0: 전략 구조 스톱(order_loop parity)
            avg_daily_turnover_krw=avg_daily_turnover_krw,  # 참여율 상한(order_loop parity)
        )
        if resolved is None:
            # W5-L2b: 사이징 실패(qty<1·stop 산출 불가·예산 소진) = 무장 거부(consider_entry 동형·사유 승계).
            self._emit_deny(candidate, setup_playbook, action="REJECT", reason=_size_deny,
                            liquidity_meta=liquidity_meta)
            return False
        stop, qty, stop_basis, _liq_stamp = resolved
        # EB-0: stop-width hard REJECT 제거(시나리오 백드). 측정 로그만.
        sw_note = self._stop_width_note(anchor, stop, candidate.style)
        if sw_note is not None:
            log.info("shadow_arm_stop_wide_sized", extra={"symbol": sym, "note": sw_note})
        # T-3: 최소 R:R(RiskEngine._chk_min_rr 미러). 앵커(anchor·정렬 LIMIT = 사이징 기준) 기준 R:R.
        rr_blocked = self._min_rr_blocked(
            anchor, stop, candidate.scenario_target, candidate.style, candidate=candidate,
        )
        if rr_blocked is not None:
            log.info("shadow_arm_rr_too_low", extra={"symbol": sym, "reason": rr_blocked})
            self._emit_deny(candidate, setup_playbook, action="REJECT", reason=f"rr_too_low:{rr_blocked}")
            return False
        # P0-1: 진입 게이트는 ARM(약정) 시점에도 적용 — order_loop 이 PULLBACK_LIMIT 제출 전 RiskEngine 을
        # 평가하는 것과 동형(체결(consider_pending)은 이미 낸 주문의 체결이라 재게이트하지 않음·live 동형).
        blocked = self._entry_risk_gate_blocked(anchor * qty, (anchor - stop) * qty)  # R2-b: heat risk
        if blocked is not None:
            log.info("shadow_arm_risk_blocked", extra={"symbol": sym, "reason": blocked})
            # live RiskEngine hard-block(daily-loss/DD/gross/heat) 미러 → BLOCK(consider_entry 동형).
            self._emit_deny(candidate, setup_playbook, action="BLOCK", reason=blocked, hard_block=blocked)
            return False
        # ③-b 종목 합산 노출 cap(consider_entry 동형): 기존 setup notional + 신규 leg > 종목 cap 이면 REJECT.
        cap_blocked = self._symbol_notional_cap_blocked(sym, anchor * qty)
        if cap_blocked is not None:
            log.info("shadow_arm_symbol_cap", extra={"symbol": sym, "reason": cap_blocked})
            self._emit_deny(candidate, setup_playbook, action="REJECT", reason=f"symbol_cap:{cap_blocked}")
            return False
        _prov = {**self._provenance(
                    candidate, setup_playbook=setup_playbook, approval_lineage=approval_lineage,
                 ), "stop_basis": stop_basis,
                 # S0D-D0 측정축 + D1 선제손절 레벨(진입 동결). 동결 가드(F1·2026-07-14 safety-audit·
                 # consider_entry:1072/order_loop:3471 미러): 레벨 >= anchor(LIMIT 진입가) 면 미운반 —
                 # S-U2 intraday_swing_low(눌림 anchor >= structure 가능)가 체결 첫 폴부터 anticipatory
                 # breach 오청산(structure_lo > entry → price < structure_lo 즉발)을 만드는 것 차단.
                 "structure_lo": (structure_stop if structure_stop is not None
                                  and structure_stop < anchor else None),
                 "daily_atr": atr,  # M-2 트레일 Chandelier 앵커(진입 동결·pending D7 왕복 보존)
                 # F1①: ARM 결정시점 관측가 = arrival(체결 anchor 와 별개 — LIMIT 은 anchor<arrival 로 유리 체결 가능
                 # → 잔차 = fill(anchor) - arrival 이 adverse selection 부호 측정). 비유한 관측 = None(honest·날조 금지).
                 "arrival_price": (snapshot.price if snapshot.has_finite_price() else None)}
        merge_liquidity_stamp(_prov, liquidity_meta, _liq_stamp)  # L1-3(ARM 시점 동결)
        if conviction is not None:
            _prov["conviction"] = dict(conviction)
        if isinstance(regime_state, str) and regime_state:
            _prov["regime_state_used"] = regime_state  # W5-L1b: ARM 시점 레짐 동결(cohort regime 축)
        # ③-b: (symbol, strategy_id) 복합키. 체결(consider_pending)·reap 은 pending_keys 순회로 해석.
        # 체결 시 _open 이 같은 (sym, strategy) 로 position 을 열어 committed 불변.
        self.pending_limits[make_position_key(sym, strat_id)] = PendingLimit(
            symbol=sym,
            limit_price=anchor,
            stop=float(stop),
            per_share_risk=anchor - stop,  # 앵커 체결 기준 R 분모(체결 시 _open 이 entry-stop 으로 재계산·일치)
            qty=qty,
            target_qty=qty,
            filled_qty=0,
            fill_leg_seq=0,
            submitted_at=now.isoformat(),
            provenance=_prov,
        )
        self._persist()  # D7: ARM 즉시 durable(미체결 resting limit 도 재시작 생존·다음날 stale-reap)
        return True

    def consider_pending(
        self, symbol: str, snapshot: PriceSnapshot | None, raw_rvol: float | None = None,
        *, now: datetime, session_open: bool = True,
    ) -> None:
        """③-b symbol 어댑터: 이 symbol 의 유일 무장 resting-limit 을 1틱 평가(단일 조회·테스트/단일 setup).
        복수 setup 공존 순회는 observe_loop 이 ``consider_pending_key`` 로 pending_keys 를 돈다."""
        from stockbot.shared.legacy_retirement import require_legacy_authority
        require_legacy_authority()
        key = self._pending_key_for_symbol(symbol)
        if key is None:
            return
        self.consider_pending_key(
            key, snapshot, raw_rvol, now=now, session_open=session_open
        )

    def consider_pending_key(
        self, key: str, snapshot: PriceSnapshot | None, raw_rvol: float | None = None,
        *, now: datetime, session_open: bool = True,
    ) -> None:
        """무장된 resting limit 1건(복합키)을 1틱 평가: stale/volume reap → 체결(풀백) → 보류. order_loop
        resting limit 충실 미러. ``key`` = pending_limits 복합키(③-b 순회 축 — 공존 setup 각각 독립 평가).

        ⚠️ **fill-before-stop, NO price-based support reap**(deep-review MAJOR): buy LIMIT 은 price 가 stop(<limit)
        까지 가려면 **반드시 limit 을 먼저 통과**한다 — 즉 이미 limit 에서 체결됐다(order_loop.py:2099-2111: resting
        LIMIT 은 market<=limit 에 reconcile 체결 + synthetic stop=stop_loss<limit 무장 → gap-down=체결@limit 후
        stop-out 손실). 따라서 price<=stop 을 '취소'로 처리하면 fast-drop/gap-through **손실 trade 를 cohort 에서
        삭제**해 expectancy 를 상방 편향(invariant ④ look-back 낙관). 이 불변식은 **S0D X-4 SUPPORT_LOST(가격
        기반 지지 이탈 취소)에도 동일 적용**된다 — resting BUY LIMIT 의 support 는 anchor 아래라, 그 support 를
        가격이 이탈하면 이미 anchor 에서 체결됐다 → 가격 기반 SUPPORT_LOST 는 단일 resting limit 에 **비적용**(체결
        삭제 편향). SUPPORT_LOST 의 충실 판정 = 종가 확정판(M-8 귀속). decide_support_lost 순수 함수는 존재하나
        여기서는 호출하지 않는다(fill-before-stop 편향 회피).

        reap = stale-timeout(가격 무관) **및 VOLUME_GONE**(rvol 은 priced 스냅샷에서만 산출 → blind 틱엔 미평가·fail-open·미체결 취소·편향 없음, 검수 NIT-1 정밀화). VOLUME_GONE = 셋업 rvol 이
        floor 미만으로 건조(돌파 동력 소실·research/03 E3 §5) → 미체결 취소. ``raw_rvol`` None(생산자 없음) = 미평가
        fail-open(volume_gone 이 '생산자 없음'을 '건조'로 오판하지 않게 — invalidation rvol_collapse footgun 동일).
        체결: 관측가 ``price<=limit_price`` 면 **limit_price(앵커)에 체결**(canonical resting 체결가 — 더 낮은 관측
        틱가로 체결하면 look-back 낙관). ``snapshot`` =None/비유한 price 면 체결은 보류(가격 필요)하되 **가격 무관
        reap(stale·volume)은 평가**(영구 가격결손[상폐] pending 이 슬롯을 영원히 점유하지 않게). submitted_at 손상/미래
        (clock-skew)로 decide_stale_timeout 이 raise 하면 그 pending 은 corrupt 로 간주해 reap(self-heal)."""
        from stockbot.shared.legacy_retirement import require_legacy_authority
        require_legacy_authority()
        self._rotate_partition(now)  # D4: 체결 emit 이 이 패스의 KST trading_date 파티션에 닿게
        pl = self.pending_limits.get(key)
        if pl is None:
            return  # 이번 패스 중 다른 경로가 이미 제거(체결/reap) — no-op
        symbol = _symbol_of(key)  # 측정 payload/로그용 bare symbol(측정 스키마 불변)
        # 1) stale reap (가격 무관). submitted_at 손상/미래(clock-skew)면 decide_stale_timeout 이 ValueError →
        #    그 pending 을 corrupt 로 reap(self-heal: 재시작·매 패스마다 같은 raise 로 shadow step 전체를 막지 않게).
        try:
            stale = decide_stale_timeout(
                submitted_at=datetime.fromisoformat(pl.submitted_at),
                now=now,
                timeout_sec=self._limit_timeout_sec,
            )
            stale_reap = stale.should_reap
            trig: ReapTrigger | str = stale.trigger or ReapTrigger.STALE_TIMEOUT
        except (ValueError, TypeError) as exc:  # 손상 submitted_at / clock-skew(미래 submitted_at)
            stale_reap = True
            trig = f"corrupt_submitted_at:{exc!r}"
        # 1b) VOLUME_GONE reap (S0D X-4·M-U7 forecast 게이트).
        # rvol 건조 단독 취소 금지: EXIT lean(또는 축 부족)일 때만 reap — 흔들기 회복 유지.
        if not stale_reap:
            _fc_lean = None
            _fc_n = 0
            if (
                snapshot is not None
                and snapshot.has_finite_price()
                and self._reap_params.forecast_gated
            ):
                _fc = evaluate_ladder_forecast(
                    price=snapshot.price,
                    rvol=raw_rvol,
                    vwap=snapshot.vwap,
                    day_high=snapshot.day_high,
                    day_low=snapshot.day_low,
                    entry_price=pl.limit_price,
                    stop=pl.stop,
                    structure_lo=pl.stop,
                )
                if _fc is not None:
                    _fc_lean, _fc_n = _fc.lean, _fc.n_axes_present
            vol = should_reap_volume_gone_forecast(
                rvol=raw_rvol,
                rvol_floor=self._reap_params.rvol_floor,
                lean=_fc_lean,
                n_axes=_fc_n,
                forecast_gated=self._reap_params.forecast_gated,
            )
            if vol.should_reap:
                stale_reap, trig = True, vol.trigger or ReapTrigger.VOLUME_GONE
        if stale_reap:
            del self.pending_limits[key]
            log.info("shadow_limit_reaped", extra={"symbol": symbol, "trigger": str(trig)})
            self._persist()
            return
        if (
            session_open
            and snapshot is not None
            and snapshot.has_finite_price()
            and snapshot.price <= pl.limit_price
            and self._buy_entry_blocked(snapshot)
        ):
            self._emit_no_fill_attempt(
                "shadow_entry_no_fill",
                f"{pl.submitted_at}:{key}",
                snapshot=snapshot,
                now=now,
                requested_qty=pl.qty,
                execution_side="BUY",
                execution_condition="UPPER_LIMIT_LOCK_NO_FILL",
                trigger_price=pl.limit_price,
                fill_fidelity=(
                    FillFidelity.LOCKED
                    if snapshot.best_ask_qty is not None else FillFidelity.UNKNOWN_DEPTH
                ),
            )
            return
        # 2) 체결: 관측가가 앵커로 풀백(price<=limit_price). 슬롯은 _open 이 position 으로 전환(committed 불변).
        #    gap-down(price<=stop<limit)도 여기서 체결 — 손실은 다음 틱 consider_manage 의 stop-out 으로 기록(삭제 X).
        #    2.6-①: 체결은 NEW market activity → session_open(연속세션∧비휴장) 일 때만. 닫혀 있으면 보류(reap 은 위에서
        #    이미 평가됨) — order_loop resting limit 도 시장 열렸을 때만 체결(마감auction/휴장 체결 날조 차단).
        if (
            session_open
            and not self._entry_paused  # 운영자 pause = 신규 노출 체결 보류(pending 유지·reap 은 위에서 계속)
            and not self._still_persist_degraded()  # 저장 degraded 면 신규 체결 보류(복구 실측 경유)
            and snapshot is not None
            and snapshot.has_finite_price()
            and snapshot.price <= pl.limit_price
            and not self._buy_entry_blocked(snapshot)
        ):
            requested_qty = pl.qty
            fill_qty, fidelity = l1_executable_qty(
                snapshot, side="BUY", requested_qty=requested_qty,
            )
            if fill_qty < 1:
                self._emit_no_fill_attempt(
                    "shadow_entry_no_fill",
                    f"{pl.submitted_at}:{key}",
                    snapshot=snapshot,
                    now=now,
                    requested_qty=requested_qty,
                    execution_side="BUY",
                    execution_condition="LIMIT_LOCKED_NO_FILL",
                    trigger_price=pl.limit_price,
                    fill_fidelity=fidelity,
                )
                return
            pl.fill_leg_seq += 1
            pl.filled_qty += fill_qty
            pl.qty -= fill_qty
            # LIMIT 체결 = 앵커(slippage 0·내가 가격을 정함). MARKET 진입과 달리 불리 체결 없음.
            # F1③: 체결 경로에서 LIMIT 마킹(복원된 구 pending 도 포착) → EntrySnapshot.limit_fill=True 로
            # slip 0 가정을 명시하고 체결 후 adverse selection 측정(fill vs arrival·후속) 가능화.
            pl.provenance["limit_fill"] = True
            pl.provenance["plan_target_qty"] = pl.target_qty
            if key not in self.positions:
                opened = self._open(
                    pl.provenance, entry_price=pl.limit_price, stop=pl.stop, qty=fill_qty, now=now,
                    fill_fidelity=fidelity, entry_fill_leg=pl.fill_leg_seq,
                    snapshot=snapshot, requested_qty=requested_qty,
                    execution_condition="LIMIT_TOUCH", trigger_price=pl.limit_price,
                    reason_code=EventReason.ENTRY_PULLBACK_LIMIT,
                )
                if not opened:
                    pl.qty += fill_qty
                    pl.filled_qty -= fill_qty
                    pl.fill_leg_seq -= 1
                    self._persist()
                    return
            else:
                self._rebuild_position_on_pending_fill(
                    key, pl.limit_price, fill_qty, now=now,
                    fill_leg_seq=pl.fill_leg_seq, fill_fidelity=fidelity,
                    snapshot=snapshot, requested_qty=requested_qty,
                )
            if pl.qty == 0:
                del self.pending_limits[key]
            self._persist()
            return
        # else: 보류(아직 풀백 안 옴 / 가격 결손) — 다음 priced 패스에서 재평가.

    # ------------------------------------------------------------------ D3: 사다리(TranchePlan)
    def _dynamic_placement(
        self, kl: KeyLevels, *, anchor: float, atr: float | None, situation: str | None = None
    ) -> LadderPlacement | None:
        """S0D 동적 배치: anchor 아래 구조 레벨 + ATR 로 leg 좌표를 종목별 산출(두 사다리 공유 SSOT).

        env off(``_dynamic_placement_enabled`` False) → None(전 종목 구좌표 폴백). on 이면
        ``build_structures_below`` 로 anchor 아래 구조 레벨(멀티TF 전 네임스페이스)을 뽑아
        ``place_dynamic_ladder`` 에 넘긴다. **impulse=None**: 스캔 시점 후보 파일(key_levels)엔 당일
        임펄스 swing hi/lo 필드가 없고 분봉 OHLC 는 PIT 상 접근 불가(shadow book 은 스캔-시점 데이터만)
        → 날조 금지·honest None(원칙 A). 임펄스 부재 시 place_dynamic_ladder 는 되돌림 밴드/invalidation
        을 건너뛰고 구조+ATR 폴백만으로 배치한다(구조 0개면 근거 전무 → None → 구좌표 폴백). 반환 None 은
        조립 함수가 자동 구좌표 폴백(진입 기회 상실 0).

        ``situation`` (W2-S4b): 두 사다리 caller 가 이 setup 의 전략 성격축(resolve_strategy(primary).situation)
        을 전달 → place_dynamic_ladder 가 leg 분배 prior 를 stamp(order_loop parity). None(부재/미등록) =
        default_even byte-identical(좌표 무변경 — 분배는 조립 함수 qty 소관)."""
        if not self._dynamic_placement_enabled:
            return None
        structures_below = build_structures_below(kl, anchor=anchor)
        return place_dynamic_ladder(
            anchor=anchor, structures_below=structures_below, atr=atr, impulse=None,
            situation=situation,
        )

    def consider_plan_entry(
        self,
        candidate: CandidateItem,
        snapshot: PriceSnapshot,
        *,
        now: datetime,
        atr: float | None = None,
        conviction: dict | None = None,
        setup_playbook: str | None = None,
        regime_state: str | None = None,
        approval_lineage: Mapping[str, object] | None = None,
        avg_daily_turnover_krw: float | None = None,
        liquidity_meta: Mapping[str, object] | None = None,
    ) -> bool:
        """눌림(S03d/S03s) 후보에 2-leg 사다리 계획을 생성(leg1=zone_hi·leg2=zone_lo — 둘 다 resting
        PULLBACK_LIMIT·first_is_immediate=False). True=계획 생성(∧ 이 패스 즉시 풀백 체결 평가). 대상
        아님/degenerate/자금부족 → False(호출부는 기존 단일 pending 경로로 폴백). 조립·불변식은
        ``build_ladder_plan``→``build_tranche_plan`` 위임.

        대상: primary == SWING_PULLBACK_BUY ∧ support_zone_lo/hi 유효 ∧
        zone_hi>zone_lo. plan_stop = zone_lo - structure_buffer_atrxATR(D0 동일 버퍼). budget = 1R
        (nominal risk_budget_krw). equity = nominal(sizer 미주입이면 None → 사다리 inert·False).
        ``setup_playbook`` (③-b): 지정 시 그 setup 으로 사다리(복합키 축). None = sleeve-aware primary.
        ``avg_daily_turnover_krw`` (2026-09-07): 참여율 상한 분모 — order_loop 사다리와 **같은 인자**라
        shadow 총 수량도 같은 clip 을 받는다(여기만 빠지면 저유동 종목 cohort 가 낙관 편향). NaN/None =
        ADV 미가용(상한 미적용·구 동작)."""
        from stockbot.shared.legacy_retirement import require_legacy_authority
        require_legacy_authority()
        sym = candidate.symbol
        primary = (
            setup_playbook if setup_playbook is not None
            else select_primary_playbook(candidate.allowed_playbooks, style=candidate.style)
        ) or ""
        if primary != "SWING_PULLBACK_BUY":
            return False
        # 등록 playbook 없는 후보는 거부(R1·strategy_id 부재 좀비 차단 — _open 게이트와 동형).
        _spec = resolve_strategy(primary)
        if _spec is None:
            # W5-L2b: armed-but-denied 원장(consider_entry no_registered_strategy 동형).
            self._emit_deny(candidate, setup_playbook, action="REJECT", reason="no_registered_strategy")
            return False
        # ③-b dedup: 같은 (symbol, strategy) 사다리/포지션 중복만 차단(공존 개방·consider_entry 동형).
        if self.has_setup(sym, _spec.strategy_id):
            return False  # dedup 은 deny 아님 → 원장 미기입(consider_entry 동형)
        if risk_flag_blocked(candidate.risk_flags, "disclosure_block"):  # 진입 게이트와 동일
            self._emit_deny(candidate, setup_playbook, action="BLOCK", reason="disclosure_block",
                            hard_block="disclosure_block")
            return False
        # RiskEngine._chk_liquidity: 저유동 플래그 후보는 사다리 계획 생성 前 거부 — live 가
        # 어떤 leg 도 제출하지 않는 것과 동형(consider_entry/consider_arm_limit 와 동일).
        if risk_flag_blocked(candidate.risk_flags, "low_liquidity"):
            log.info("shadow_plan_reject_low_liquidity", extra={"symbol": sym})
            self._emit_deny(candidate, setup_playbook, action="BLOCK", reason="liquidity_too_low",
                            hard_block="liquidity_too_low")
            return False
        equity = self._nominal_equity  # 사다리 notional cap 용. sizer 미주입(legacy)이면 None → inert.
        if equity is None or not (math.isfinite(equity) and equity > 0):
            return False
        kl = candidate.key_levels
        zone_lo, zone_hi = kl.support_zone_lo, kl.support_zone_hi
        if zone_lo is None or zone_hi is None:
            return False
        self._plan_seq_next()
        plan_id = f"{self._run_id}:{sym}:plan{self._plan_seq}"
        # S0D 동적 배치: anchor = zone_hi(눌림 사다리 leg1 앵커). placement None(env off·구조 부족·
        # degenerate) 이면 build_ladder_plan 이 고정 zone_hi/zone_lo 좌표로 자동 폴백(구거동).
        placement = self._dynamic_placement(
            kl, anchor=float(zone_hi), atr=atr, situation=_spec.situation,  # W2-S4b: 눌림 사다리 situation prior
        )
        # C3: allocator 예산 cap(미러) — 소진이면 사다리 미생성(호출부 기존 False 폴백).
        _ladder_budget = self._allocator_capped_ladder_budget(sym)
        if _ladder_budget is None:
            return False
        tranche = build_ladder_plan(
            plan_id=plan_id, symbol=sym, zone_hi=zone_hi, zone_lo=zone_lo, daily_atr=atr,
            structure_buffer_atr=self._ladder_params.structure_buffer_atr,
            total_risk_budget_krw=_ladder_budget, account_equity=equity,
            created_at_utc=now.isoformat(), weights=self._ladder_params.weights,
            max_position_pct=(self._sizer.params.max_position_pct if self._sizer is not None else 20.0),
            placement=placement, min_gap_atr=self._ladder_params.min_gap_atr,
            # 참여율 상한(order_loop parity): 사다리 총 notional 을 같은 %x ADV 로 clip.
            avg_daily_turnover_krw=avg_daily_turnover_krw,
            max_participation_pct=self._max_participation_pct,
        )
        if tranche is None:  # degenerate zone / 자금 부족 → 단일 경로 폴백(호출부)
            return False
        # 앞당김 50% 침투 판정 좌표(track_hi/lo)·선제손절 기준(structure_lo)은 실제 두 leg 에 정합해야 한다.
        # placement 적용 시 leg = tranche.legs(=round(placement.leg{1,2}))·plan_stop = leg2 - bufferxATR 이므로:
        #   ① track_hi/lo = 실제 leg trigger 가(구좌표 zone_hi/lo 로 침투를 재면 실제 사다리와 어긋남)
        #   ② structure_lo = 실제 leg2 trigger 가(선제손절 band = stop < price < structure_lo 불변식 보존 —
        #      plan_stop = leg2 - buffer 라 structure_lo=leg2 여야 stop<structure_lo. zone_lo 로 두면
        #      plan_stop>structure_lo 로 band 붕괴). placement None(구거동)이면 zone_hi/lo —
        #      coordinate-identical(⚠️ qty 배분은 SPLIT 50/50 전역 적용이라 byte-identical 아님·검수 V-5).
        if placement is not None:
            track_hi = tranche.legs[0].trigger_price
            track_lo = tranche.legs[-1].trigger_price
            structure_lo = tranche.legs[-1].trigger_price
        else:
            track_hi, track_lo, structure_lo = float(zone_hi), float(zone_lo), float(zone_lo)
        return self._finalize_ladder_plan(
            candidate, snapshot, tranche, primary=primary, now=now, atr=atr,
            structure_lo=structure_lo, track_hi=track_hi, track_lo=track_lo,
            conviction=conviction, placement=placement, regime_state=regime_state,
            liquidity_meta=liquidity_meta,  # L1-3: 분모 계보(사이징 스탬프는 계획이 들고 있다)
            approval_lineage=approval_lineage,
        )

    def consider_breakout_retest_plan(
        self,
        candidate: CandidateItem,
        snapshot: PriceSnapshot,
        *,
        now: datetime,
        breakout_trigger: float,
        atr: float | None = None,
        conviction: dict | None = None,
        setup_playbook: str | None = None,
        regime_state: str | None = None,
        approval_lineage: Mapping[str, object] | None = None,
        avg_daily_turnover_krw: float | None = None,
        liquidity_meta: Mapping[str, object] | None = None,
    ) -> bool:
        """M-5: breakout-family 후보가 X-2 chase-강등으로 QUEUE 됐을 때 2-leg 리테스트 하방 사다리 생성.
        leg1=breakout_trigger(돌파선 리테스트가)·leg2=support_zone_hi(지지 존 상단)·plan_stop=support_zone_lo
        - structure_buffer_atrxATR(P0 구조 스톱). True=생성. 대상 아님/degenerate/자금부족/스위치 OFF/게이트
        차단 → False(호출부는 **단일 진입 안 함** — chase-강등은 리테스트 대기가 유일 진입로). 조립·불변식은
        ``build_retest_ladder_plan``→``build_tranche_plan`` 위임(눌림 사다리와 동일 anti-martingale·1R 캡).

        ``setup_playbook`` (③-b): 지정 시 그 setup 으로 사다리(복합키 축). None = sleeve-aware primary.
        게이트는 consider_plan_entry 와 동형(book-full·disclosure·liquidity·strategy·equity·stop-width·min-RR·
        entry-risk)로 _finalize_ladder_plan 이 공유한다(이원화 0). primary playbook 집합만 다르다(breakout).
        ``avg_daily_turnover_krw``: 눌림 사다리와 동일한 참여율 상한 분모(order_loop parity)."""
        from stockbot.shared.legacy_retirement import require_legacy_authority
        require_legacy_authority()
        if not self._breakout_ladder_enabled:
            return False
        # X-A 파티션 SSOT 재검(defense-in-depth — 라우팅 플래그는 호출부 산출이라 여기서도 검증).
        if not candidate_is_breakout(candidate):
            return False
        sym = candidate.symbol
        primary = (
            setup_playbook if setup_playbook is not None
            else select_primary_playbook(candidate.allowed_playbooks, style=candidate.style)
        ) or ""
        _spec = resolve_strategy(primary)
        if _spec is None:  # 등록 playbook 없는 후보 거부(_open 게이트 동형)
            # W5-L2b: armed-but-denied 원장(consider_entry no_registered_strategy 동형).
            self._emit_deny(candidate, setup_playbook, action="REJECT", reason="no_registered_strategy")
            return False
        # ③-b dedup: 같은 (symbol, strategy) 사다리/포지션 중복만 차단(공존 개방·consider_entry 동형).
        if self.has_setup(sym, _spec.strategy_id):
            return False  # dedup 은 deny 아님 → 원장 미기입(consider_entry 동형)
        if risk_flag_blocked(candidate.risk_flags, "disclosure_block"):
            self._emit_deny(candidate, setup_playbook, action="BLOCK", reason="disclosure_block",
                            hard_block="disclosure_block")
            return False
        if risk_flag_blocked(candidate.risk_flags, "low_liquidity"):
            log.info("shadow_retest_plan_reject_low_liquidity", extra={"symbol": sym})
            self._emit_deny(candidate, setup_playbook, action="BLOCK", reason="liquidity_too_low",
                            hard_block="liquidity_too_low")
            return False
        equity = self._nominal_equity
        if equity is None or not (math.isfinite(equity) and equity > 0):
            return False
        kl = candidate.key_levels
        zone_hi, zone_lo = kl.support_zone_hi, kl.support_zone_lo
        if zone_hi is None or zone_lo is None:  # leg2/stop 좌표 부재 → 사다리 불가(단일 QUEUE 유지)
            return False
        self._plan_seq_next()
        plan_id = f"{self._run_id}:{sym}:plan{self._plan_seq}"
        # S0D 동적 배치: anchor = breakout_trigger(리테스트 사다리 leg1 앵커). placement None(env off·구조
        # 부족·degenerate) 이면 build_retest_ladder_plan 이 고정 trigger/zone_hi 좌표로 자동 폴백(구거동).
        placement = self._dynamic_placement(
            kl, anchor=float(breakout_trigger), atr=atr, situation=_spec.situation,  # W2-S4b: 리테스트 situation prior
        )
        # C3: allocator 예산 cap(미러) — 소진이면 사다리 미생성(호출부 기존 False 폴백).
        _ladder_budget = self._allocator_capped_ladder_budget(sym)
        if _ladder_budget is None:
            return False
        tranche = build_retest_ladder_plan(
            plan_id=plan_id, symbol=sym, breakout_trigger=breakout_trigger,
            support_zone_hi=zone_hi, support_zone_lo=zone_lo, daily_atr=atr,
            structure_buffer_atr=self._ladder_params.structure_buffer_atr,
            total_risk_budget_krw=_ladder_budget, account_equity=equity,
            created_at_utc=now.isoformat(), weights=self._ladder_params.weights,
            max_position_pct=(self._sizer.params.max_position_pct if self._sizer is not None else 20.0),
            placement=placement, min_gap_atr=self._ladder_params.min_gap_atr,
            # 참여율 상한(order_loop parity): 사다리 총 notional 을 같은 %x ADV 로 clip.
            avg_daily_turnover_krw=avg_daily_turnover_krw,
            max_participation_pct=self._max_participation_pct,
        )
        if tranche is None:  # degenerate 좌표(trig<=zone_hi 등) / 자금 부족 → 단일 진입 안 함(호출부)
            return False
        # track_hi/lo·structure_lo = 실제 두 leg 좌표(눌림 사다리와 동일 규약). placement None(구거동)이면
        # 리테스트 원 좌표(track_hi=trig·track_lo=zone_hi·structure_lo=zone_lo). placement 적용 시 실제 leg
        # trigger 가(=round(placement.leg{1,2}))·plan_stop = leg2 - buffer 라 structure_lo=leg2(band 불변식 보존).
        if placement is not None:
            track_hi = tranche.legs[0].trigger_price
            track_lo = tranche.legs[-1].trigger_price
            structure_lo = tranche.legs[-1].trigger_price
        else:
            track_hi, track_lo, structure_lo = (
                float(breakout_trigger), float(zone_hi), float(zone_lo),
            )
        return self._finalize_ladder_plan(
            candidate, snapshot, tranche, primary=primary, now=now, atr=atr,
            structure_lo=structure_lo, track_hi=track_hi, track_lo=track_lo,
            conviction=conviction, placement=placement, regime_state=regime_state,
            liquidity_meta=liquidity_meta,  # L1-3: 분모 계보(사이징 스탬프는 계획이 들고 있다)
            approval_lineage=approval_lineage,
        )

    def _finalize_ladder_plan(
        self,
        candidate: CandidateItem,
        snapshot: PriceSnapshot,
        tranche: TranchePlan,
        *,
        primary: str,
        now: datetime,
        atr: float | None,
        structure_lo: float,
        track_hi: float,
        track_lo: float,
        conviction: dict | None,
        placement: LadderPlacement | None = None,
        regime_state: str | None = None,
        entry_meta: dict[str, object] | None = None,
        first_is_immediate: bool = False,
        approval_lineage: Mapping[str, object] | None = None,
        liquidity_meta: Mapping[str, object] | None = None,
        sizing_stamp: Mapping[str, object] | None = None,
    ) -> bool:
        """사다리 계획 공통 마감(눌림·리테스트 공유): stop-width·min-RR·entry-risk 게이트 → provenance →
        ShadowPlan 등록 → 즉시 1틱 평가. 두 사다리는 legs/plan_stop/추적좌표만 다르고 게이트·등록은 동일
        (이원화 0). track_hi/track_lo = ShadowPlan.zone_hi/zone_lo(앞당김 50% 침투 판정 좌표 = 두 leg 원가).

        ``placement`` (S0D 동적 배치, opt-in): None 이면 구좌표(coordinate-identical — qty 배분은
        SPLIT 50/50 전역 적용), 제공되면 아래 provenance
        스탬프로 '동적 배치 vs 구거동' cohort 사후 분리 측정을 가능케 한다(측정축·판정 무기여·additive)."""
        sym = candidate.symbol
        # EB-0: stop-width hard REJECT 제거(시나리오 백드 사다리). 1R 는 tranche 조립 시점 사이징.
        # 측정 로그만.
        sw_note = self._stop_width_note(
            tranche.legs[0].trigger_price, tranche.plan_stop, candidate.style
        )
        if sw_note is not None:
            log.info("shadow_plan_stop_wide_sized", extra={"symbol": sym, "note": sw_note})
        # T-3: 최소 R:R(RiskEngine._chk_min_rr 미러). stop_width 와 동일 basis = leg1(가장 높은 진입 =
        # 가장 보수 R:R) vs plan_stop. target=None(트레일)면 면제.
        rr_blocked = self._min_rr_blocked(
            tranche.legs[0].trigger_price, tranche.plan_stop,
            candidate.scenario_target, candidate.style, candidate=candidate,
        )
        if rr_blocked is not None:
            log.info("shadow_plan_rr_too_low", extra={"symbol": sym, "reason": rr_blocked})
            return False
        # 진입 게이트(P0-1): 계획 총 notional/총-R 로 daily/DD/gross/heat 판정(약정 시점 — order_loop 사다리
        # 제출 前 평가). R2-b: 이번 제안의 리스크 = 계획 총-R(모든 leg 의 qty*(trigger-plan_stop) 합).
        blocked = self._entry_risk_gate_blocked(
            tranche.total_notional_krw(), tranche.total_risk_krw()
        )
        if blocked is not None:
            log.info("shadow_plan_risk_blocked", extra={"symbol": sym, "reason": blocked})
            return False
        # ③-b 종목 합산 노출 cap(consider_entry 동형): 기존 setup notional + 계획 총 notional > 종목 cap 이면
        # REJECT(공존 사다리 과집중 차단). sizer 미주입이면 inert(단일 진입 byte-identical).
        cap_blocked = self._symbol_notional_cap_blocked(sym, tranche.total_notional_krw())
        if cap_blocked is not None:
            log.info("shadow_plan_symbol_cap", extra={"symbol": sym, "reason": cap_blocked})
            return False
        # ③-b: 사다리 primary = 이 setup 의 playbook(``primary``·caller 산출) → provenance 를 그 setup 으로
        # 동결(leg1 체결 _open 이 동일 primary_playbook 로 같은 (sym, strategy) 복합키 position 을 열게).
        prov = self._provenance(
            candidate, setup_playbook=primary, approval_lineage=approval_lineage,
        )
        prov["stop_basis"] = f"structure:{primary}"  # 사다리 스톱 = 구조(support_zone_lo-buffer)
        prov["structure_lo"] = structure_lo           # 선제손절 기준(진입 동결)
        prov["daily_atr"] = atr  # M-2 트레일 Chandelier 앵커(leg1 _open 이 스탬프·plan prov D7 왕복 보존)
        # F1①③: leg1(ENTRY_SNAPSHOT 1회)은 resting PULLBACK_LIMIT 체결 → limit_fill 마킹 + 계획 시점 관측가를
        # arrival 로 동결(체결 anchor 는 leg trigger_price 로 arrival 과 별개·잔차 센서). 비유한 관측 = None(honest).
        prov["limit_fill"] = not first_is_immediate
        prov["arrival_price"] = (snapshot.price if snapshot.has_finite_price() else None)
        prov["plan_total_risk_krw"] = tranche.total_risk_krw()
        # L1-3: 계획이 실제로 받은 상한(사다리는 build_tranche_plan 이 계획 레코드에 스탬프한 값 —
        # 그 값이 저널 ENTRY_SNAPSHOT 까지 흐르지 않던 구멍을 여기서 잇는다). loose 1차처럼 호출부가
        # 단일 사이징 스탬프를 주면 그것이 이긴다(그 경로의 실제 적용값).
        merge_liquidity_stamp(
            prov,
            liquidity_meta,
            sizing_stamp
            or {
                "participation_pct": tranche.participation_pct,
                "capped_by": tranche.capped_by,
                "max_participation_pct": self._max_participation_pct,
            },
        )
        if entry_meta is not None:
            # DK-8: caller 의 entry_meta(loose_entry 등)와 _provenance 가 실은 external_context 스탬프를
            # 합친다 — 덮어쓰면 사다리 진입만 스탬프를 잃는다(경로별 누락). 키는 서로 disjoint 하지만
            # 충돌 시엔 결정 시점에 동결된 prov 값을 보존한다.
            _prov_meta = prov.get("entry_meta")
            prov["entry_meta"] = {
                **dict(entry_meta),
                **(_prov_meta if isinstance(_prov_meta, dict) else {}),
            }
        if conviction is not None:
            prov["conviction"] = dict(conviction)
        if isinstance(regime_state, str) and regime_state:
            # W5-L1b: 계획(결정) 시점 레짐 동결(plan prov D7 왕복 보존 — leg1 체결 tick 아닌 결정 tick 값)
            prov["regime_state_used"] = regime_state
        # S0D 동적 배치 provenance(measurement-only·판정 무기여): cohort 가 '동적 배치 vs 구거동' 을 사후
        # 분리 측정. ladder_placement_applied = placement 실적용 여부(None=구좌표 폴백). leg{1,2}_source =
        # 각 leg 가 구조/ATR 폴백/되돌림 밴드 중 무엇으로 확정됐나. ladder_invalidation_price = 대기 취소가
        # (임펄스 有 시만·현 shadow 는 impulse None → 항상 None — 스코프상 reap/취소 집행 없음·스탬프만).
        prov["ladder_placement_applied"] = placement is not None
        if placement is not None:
            prov["ladder_leg1_source"] = placement.leg1_source
            prov["ladder_leg2_source"] = placement.leg2_source
            prov["ladder_invalidation_price"] = placement.invalidation_price
        # ③-b: (symbol, strategy_id) 복합키. 두 caller 가 이미 resolve_strategy(primary) 비-None 을 검증
        # (좀비 차단) → 여기서 strategy_id 로 키잉. leg1 체결(_open)은 같은 prov(primary_playbook) 로
        # 동일 (sym, strategy) 복합키의 position 을 열어 dedup/gross 이중계상 방지(plan_key ∈ positions).
        _plan_spec = resolve_strategy(primary)
        if _plan_spec is None:  # caller 게이트가 보장(방어적 honest 폴백 — 좀비 사다리 생성 차단)
            log.warning("shadow_plan_no_strategy", extra={"symbol": sym, "primary": str(primary)})
            return False
        plan_key = make_position_key(sym, _plan_spec.strategy_id)
        self.plans[plan_key] = ShadowPlan(
            plan=tranche, provenance=prov, submitted_at=now.isoformat(),
            zone_hi=track_hi, zone_lo=track_lo,
            # DK-18 S1② F3: 등록 시 전 leg 를 **명시 False**(= 아직 위 프린트 관측 0)로 각인한다.
            # 이 각인이 "판정 이력 있음"과 "구 book 의 판정 이력 없음(키 부재 UNKNOWN)"을 가른다.
            seen_above_by_tranche={leg.tranche_id: False for leg in tranche.legs},
        )
        # 등록 자체를 즉시 durable 화한다. 구 코드는 5b) 마킹의 부수효과(_persist)로만 저장돼
        # "등록 틱에 마킹도 체결도 없는" 계획(= placement tick 이 마킹을 멈춘 지금의 정상 경로)이
        # 재기동에서 사라졌다. 사다리 등록은 crash-only 원장에 남아야 하는 사실이다.
        self._persist()
        # leg1·leg2 모두 resting PULLBACK_LIMIT — 이 패스에서도 즉시 pullback 체결 여부를 평가(order_loop
        # 이 제출 즉시 reconcile 하는 것과 동형). ③-b: **방금 등록한 복합키로 직접** 평가(공존 시 symbol
        # resolver 첫 매치가 다른 setup 의 사다리를 잡는 것 차단). 앞당김 추적은 leg1 체결 후부터 의미.
        # ``placement_tick=True``(DK-18 S1② 후속 2026-09-03): 이 스냅샷은 **계획을 만든 바로 그 관측**
        # 이다. 그것을 "주문을 놓은 뒤의 시장 프린트"로 인정하면(seen_above 마킹) 등록 전 정보를 사후
        # 관측처럼 쓰는 look-ahead 가 된다 — 예: 76,000 스냅샷으로 75,000/72,000 을 놓고, 등록 후 첫 실제
        # 관측이 71,500 이어도 두 leg 를 계획가로 체결. 등록 이후 관측만 위 프린트로 인정한다(이 틱의
        # IMMEDIATE/marketable leg 체결은 그대로 관측가 = 거동 불변).
        self.consider_plan_key(
            plan_key, snapshot, None, now=now, session_open=True, candidate=candidate,
            placement_tick=True,
        )
        return True

    def _plan_seq_next(self) -> None:
        self._plan_seq += 1

    def consider_plan(
        self, symbol: str, snapshot: PriceSnapshot | None, raw_rvol: float | None, *, now: datetime,
        session_open: bool = True, candidate: CandidateItem | None = None,
    ) -> None:
        """③-b symbol 어댑터: 이 symbol 의 유일 진행 사다리를 1틱 평가(단일 조회·테스트/단일 setup·
        _finalize_ladder_plan 자기 호출). 공존 순회는 observe_loop 이 ``consider_plan_key`` 로 순회."""
        from stockbot.shared.legacy_retirement import require_legacy_authority
        require_legacy_authority()
        key = self._plan_key_for_symbol(symbol)
        if key is None:
            return
        self.consider_plan_key(
            key, snapshot, raw_rvol, now=now, session_open=session_open, candidate=candidate,
        )

    def consider_plan_key(
        self, key: str, snapshot: PriceSnapshot | None, raw_rvol: float | None, *, now: datetime,
        session_open: bool = True, candidate: CandidateItem | None = None,
        placement_tick: bool = False,
    ) -> None:
        """진행 중 사다리 1건(복합키)을 1틱 평가. leg 는 resting PULLBACK_LIMIT(관측가 풀백 시 체결 —
        체결가는 ``honest_leg_fill``: 위->아래 관통 touch 만 계획가, 놓일 때부터 marketable 이던
        leg 과 IMMEDIATE leg 은 관측가·C4a: 2~3 leg — leg 처리는 pending 순회로 일반화). ``key`` =
        plans 복합키(③-b 순회 축 — 공존 사다리 각각 독립 평가).

        순서(order_loop resting-LIMIT + 반사실 미러·주문 0):
          1) reap ①전량청산(leg1 filled 였는데 positions 소멸) — 사다리 소멸.
          2) 미체결 leg 0(전부 체결) — 사다리 종료(관리는 positions).
          3) reap ②state INITIAL_RISK 이탈(TP1) — 미체결 leg2 소멸.
          4) reap ④stale horizon(미체결 timeout·가격 무관) — 소멸.
          5) blind(가격 결손) — 보류(가격 필요 이후 no-op).
          5b) 체결가 진실성 플래그(seen_above_by_tranche) 갱신 — 관측가가 미체결 leg trigger 위에서
             프린트되면 그 leg 는 진짜 resting 이었음이 확정된다(체결 게이트보다 앞·아래 6 의 입력).
             ``placement_tick=True``(계획 생성 스냅샷의 등록 즉시 평가)면 마킹하지 않는다 = 등록 전
             관측을 사후 프린트로 인정하지 않는다(look-ahead 차단).
          6) NEW activity(체결·앞당김) 는 session_open 시만: leg1 체결(price<=leg1) → 하위 pending leg
             순회 체결(price<=trigger 인 leg 전부·내림차순) → 앞당김(조건 AND). **fill-through: leg 는 각
             지정가로 resting BUY LIMIT 이므로 gap-through(price<=plan_stop) 시 모든 leg 가 체결된다**
             (consider_pending 확립 규약 — invalidation reap 을 체결보다 선행하면 gap-through 손실 trade 를
             cohort 에서 삭제해 expectancy 상방 편향·[[feedback-shadow-faithful-to-live-20260629]]).
             체결 **가격**은 leg 별 판정(위->아래 관통이 확인된 leg = 지정가 · 관통이 없던 leg = 관측가 —
             DK-18 S1②: 시장에 프린트된 적 없는 계획가로 매수하지 않는다).
          7) reap ③PLAN_INVALIDATED(관측가<=plan_stop) — **체결 평가 후에도 남은 미체결 leg 에만** 적용.
             gap-through 로 체결된/재구축된 포지션의 stop-out 은 다음 consider_manage 패스가 기록(손실
             삭제 아님). W1-C2(B안): reap 로그에 그 틱의 무효화 fired 토큰 스탬프(기록만·거동 불변).
          7b) reap ⑤SETUP_INVALIDATED(W1-C2 A안·**pre-touch 한정** — live ``_tick_ladder`` 6b 와 공동
             게이트): 미체결 leg 가 아직 **미터치**(price > 최고가 pending trigger — EXIT-lean 보류로
             터치했으나 미체결인 틱은 제외 = live 5 hold 와 파리티)이고 ``candidate`` thesis 가 확정
             INVALIDATED(entry veto 와 같은 SSOT evaluate_candidate_invalidation)면 미체결 leg 를
             걷는다(leg1 포지션 무접촉). 체결/gap-through(6) 무변경 = fill-before-stop 불변식 보존 —
             이 reap 은 체결 평가가 시작되지 않은 터치 전 대기 상태의 철회다(체결 삭제 아님).
             candidate None(구 호출부/스캔 드랍)·SKIPPED/uncertain = 통과(fail-open·기존 거동).
             F2(grok/codex S2): 이 plan setup(strategy) 불일치 후보도 fail-open(오주입 차단 —
             ``setup_playbook_for_strategy``·배선 선별은 ``setup_candidate_map`` 복합키).

        앞당김(전부 AND·C4a 일반화): leg1 filled ∧ 다음 pending leg 존재 ∧ INITIAL_RISK ∧ p∈(다음 pending,
        최저 FILLED 계획가) ∧ zone 50% 침투 후 ∧ 2연속 상승 ∧ rvol>=early_rvol_min → p 체결(qty 재계산·
        <1주 skip). 2-leg 에선 구 (leg2, leg1) band 와 byte-동형."""
        from stockbot.shared.legacy_retirement import require_legacy_authority
        require_legacy_authority()
        self._rotate_partition(now)
        sp_plan = self.plans.get(key)
        if sp_plan is None:
            return  # 이번 패스 중 다른 경로가 이미 제거 — no-op
        symbol = _symbol_of(key)  # 로그용 bare symbol(측정 스키마 불변)
        plan = sp_plan.plan
        # 1) leg1 체결 후 포지션이 사라졌으면(전량청산: stop/tp/eod/anticipatory) 사다리도 소멸(reap ①).
        if sp_plan.trade_id is not None and key not in self.positions:
            del self.plans[key]
            self._persist()
            return
        # 2) pending leg 0(전부 체결 완료) — 사다리 종료(이후 관리는 positions).
        if not plan.pending_legs():
            del self.plans[key]
            self._persist()
            return
        # 3) state 가 INITIAL_RISK 이탈(TP1 등 stop 상향/부분익절) → 미체결 leg2 소멸(reap ②).
        pos_sp = self.positions.get(key)
        if pos_sp is not None and pos_sp.position.state is not PositionState.INITIAL_RISK:
            self._cancel_pending_legs(key)
            return
        # 3b) arm_breakeven 래칫 disarm(v3-safety MAJOR): current_stop 이 다음 체결 후보 leg(최고가
        #    pending) **이상**(경계 == 포함)으로 올라오면 그 leg 체결은 "즉시 스톱아웃 예정 매수" =
        #    무의미 트레이드 → 미체결 leg 취소. 래칫은 state 를 INITIAL_RISK 로 유지한 채 stop 만
        #    올리므로 3)이 못 잡는다. live `_tick_ladder` 2b(stop_ratchet_above_leg2)와 **공동 disarm
        #    게이트** — 이게 없으면 하락 틱에서 shadow 는 grow→전량 즉시청산(무의미 왕복), live 는
        #    Q1 SELL 후 같은 틱 leg2 체결(Q2 1틱 미보호)로 양쪽 경제 결과가 발산한다. pending 존재는
        #    2)가 보장·prices 내림차순이라 최고가 pending 이상이면 하위 pending 전부 무의미.
        if (
            pos_sp is not None
            and pos_sp.position.current_stop >= plan.pending_legs()[0].trigger_price
        ):
            log.info(
                "shadow_plan_reaped",
                extra={"symbol": symbol, "trigger": "stop_ratchet_above_leg2"},
            )
            self._cancel_pending_legs(key)
            return
        # 4) stale horizon(미체결 leg timeout·가격 무관·submitted_at 기준). 손상/미래 submitted_at → reap.
        try:
            stale = decide_stale_timeout(
                submitted_at=datetime.fromisoformat(sp_plan.submitted_at), now=now,
                timeout_sec=self._limit_timeout_sec,
            )
            stale_reap = stale.should_reap
        except (ValueError, TypeError):
            stale_reap = True
        if stale_reap:
            self._cancel_pending_legs(key)
            return
        # 4b) VOLUME_GONE (S0D X-4·M-U7 forecast). rvol 건조 단독 취소 금지 — EXIT/축부족 시만.
        #    leg1 포지션 structure_lo 축 사용. raw_rvol None → no-reap. SUPPORT_LOST 비적용.
        _plan_fc = None
        if self._reap_params.forecast_gated and pos_sp is not None:
            # 가격 없어도 rvol-only 축 평가 가능하나 structure 는 price 필요 — priced 일 때만 full.
            _px = (
                snapshot.price
                if snapshot is not None and snapshot.has_finite_price()
                else pos_sp.position.entry_price
            )
            _plan_fc = evaluate_ladder_forecast(
                price=_px,
                rvol=raw_rvol,
                vwap=snapshot.vwap if snapshot is not None else None,
                day_high=snapshot.day_high if snapshot is not None else None,
                day_low=snapshot.day_low if snapshot is not None else None,
                position=pos_sp.position,
            )
        elif self._reap_params.forecast_gated and snapshot is not None and snapshot.has_finite_price():
            _plan_fc = evaluate_ladder_forecast(
                price=snapshot.price,
                rvol=raw_rvol,
                vwap=snapshot.vwap,
                day_high=snapshot.day_high,
                day_low=snapshot.day_low,
                entry_price=plan.legs[0].trigger_price,
                stop=plan.plan_stop,
                structure_lo=plan.plan_stop,
            )
        _lean = _plan_fc.lean if _plan_fc is not None else None
        _n_ax = _plan_fc.n_axes_present if _plan_fc is not None else 0
        if should_reap_volume_gone_forecast(
            rvol=raw_rvol,
            rvol_floor=self._reap_params.rvol_floor,
            lean=_lean,
            n_axes=_n_ax,
            forecast_gated=self._reap_params.forecast_gated,
        ).should_reap:
            log.info("shadow_plan_reaped", extra={"symbol": symbol, "trigger": str(ReapTrigger.VOLUME_GONE)})
            self._cancel_pending_legs(key)
            return
        # 5) blind(가격 결손) — 다음 priced 패스(보류).
        if snapshot is None or not snapshot.has_finite_price():
            return
        price = snapshot.price
        # 5b) DK-18 S1② 체결가 진실성 — resting touch 판정 플래그 갱신(US SB-4 ``seen_above`` 파리티).
        #    관측가가 어떤 미체결 leg 의 trigger **위**에서 프린트되면 그 leg 는 그 순간 진짜 resting
        #    limit(시장가 위에 놓인 대기 주문)이었다는 사실이 확정된다 -> 이후 아래로 관통해 터치하면
        #    계획가 체결이 정직하다. 한 번도 위에서 프린트된 적이 없는 leg 는 놓일 때부터 marketable
        #    이라 계획가가 시장에 존재한 적이 없다(``_fill_leg`` 가 관측가로 체결). 체결 게이트(session/
        #    pause/degraded)보다 **앞**에서 갱신한다 — 주문이 시장에 놓여 있었다는 것은 우리 체결 평가
        #    가능 여부와 무관한 사실이고, True 로 새기는 방향은 계획가 체결(구 거동) = 보수 방향이다.
        #    ``placement_tick`` = 이 호출이 **계획을 만든 그 스냅샷**의 등록 즉시 평가다(등록 전 관측) —
        #    그 가격은 주문이 시장에 놓이기 **전**의 프린트라 resting 근거가 될 수 없다. 마킹하지 않고
        #    등록 이후 관측만 인정한다(look-ahead 차단). 이 틱의 체결 자체는 계속 평가한다.
        _seen_changed = False
        for _pending in ([] if placement_tick else plan.pending_legs()):
            if price > _pending.trigger_price and not sp_plan.seen_above_by_tranche.get(
                _pending.tranche_id, False
            ):
                sp_plan.seen_above_by_tranche[_pending.tranche_id] = True
                _seen_changed = True
        if _seen_changed:
            self._persist()  # 플래그 전이는 즉시 durable(재기동이 판정을 잃으면 계획가 날조로 되돌아감)
        # 6) NEW market activity(체결·앞당김) 는 session_open 일 때만(order_loop 진입 게이트 미러). session
        #    닫혀 있으면 체결도 invalidation reap 도 하지 않고 보류(휴장/마감 auction 체결·취소 날조 차단).
        #    운영자 pause 도 동일 보류(신규 노출 동결·계획 유지 — set_entry_paused 커버리지 ②).
        if (
            not session_open
            or self._entry_paused
            or self._still_persist_degraded()
        ):
            return
        # M-U7: EXIT lean 이면 하위 leg(2차+) 체결 보류(가격 터치여도 미체결 유지·취소 아님).
        # leg1 은 시나리오 1차 — 가격-only 유지(계획 첫 진입 차단 금지).
        _allow_add = should_allow_ladder_leg_add(
            lean=_lean, forecast_gated=self._reap_params.forecast_gated,
        )
        leg1 = plan.legs[0]
        # leg1(zone_hi) resting 체결: 관측가가 leg1 로 풀백(price<=leg1) → leg1 가에 체결(_fill_leg → _open ·
        # position 생성). gap-through(price<=하위 leg<=leg1)면 이 패스에서 하위 leg 도 이어서 체결(fill-through 아래).
        if leg1.status is TrancheStatus.PENDING and price <= leg1.trigger_price:
            self._fill_leg(key, leg1.tranche_id, snapshot=snapshot, now=now)
            # leg1 체결 후 앞당김 추적 시작(이 관측가 = leg1 이후 최저·직전가 기준).
            if key in self.plans:
                self.plans[key].min_price_since_leg1 = price
                self.plans[key].prev_price = price
            self._maybe_close_plan(key)
            self._persist()
        # leg1 미체결(price>leg1)이면 leg2/앞당김/invalidation 평가 없음(순서·정상 pullback 진행 보존).
        # _fill_leg 이 sp_plan.plan 을 with_status 로 교체하므로 fresh 상태로 재판정(stale plan 참조 금지).
        sp_plan = self.plans.get(key)
        if sp_plan is None or sp_plan.plan.legs[0].status is TrancheStatus.PENDING:
            return
        # 여기부터 leg1 filled(이 패스 체결 포함)·leg2 여부는 아래에서 판정. 앞당김 추적(최저 관측가·
        # 2연속 상승) — 매 priced 틱 갱신.
        plan = sp_plan.plan
        up = sp_plan.prev_price is not None and price > sp_plan.prev_price
        two_up = up and sp_plan.prev_up
        if sp_plan.min_price_since_leg1 is None or price < sp_plan.min_price_since_leg1:
            sp_plan.min_price_since_leg1 = price
        # 하위 leg 체결(fill-through 일반화 — C4a 3-leg). M-U7: EXIT lean 이면 2차+ 보류.
        # gap-through 도 약세 시 물타기 금지(손실 확대 경로 차단) — 잔여 leg 는 PLAN_INVALIDATED 가 닫음.
        # F4: ``filled_any`` 는 **실제 체결**만 센다. 거부된 leg(가중평단 <= plan_stop)를 "체결"로 세면
        # 아래 7) PLAN_INVALIDATED 를 건너뛰어 그 leg 이 소비도 reap 도 안 된 채 남는다.
        filled_any = False
        # STR-19 1단계(대표님 2026-09-15): 2차+ leg 발화는 **그 시점 판정이 YES 일 때만**.
        # 계획이 살아 있다는 것과 "지금 이 자리에 더 태워도 되는가"는 다른 질문이고, 논지가 깨진
        # 뒤 계획대로 물타는 것이 사다리가 무너지는 전형이다. **보류이지 취소가 아니다** — 계획과
        # 미체결 leg 는 남고 다음 패스가 같은 기준으로 다시 판정한다(live ``_tick_ladder`` 5 미러).
        # leg1 은 시나리오 1차 진입이라 이 게이트 밖이다(``_allow_add`` 와 같은 범위 규약).
        _leg_verdict = self._ladder_leg_verdict(
            key, plan, candidate, snapshot, raw_rvol=raw_rvol, now=now,
        )
        if _allow_add and _leg_verdict is not ScenarioVerdict.YES and plan.pending_legs():
            _hold_reason = f"ladder_leg_held_verdict_{_leg_verdict.value}"
            log.warning(
                "shadow_ladder_leg_held_by_verdict",
                extra={"symbol": symbol, "verdict": _leg_verdict.value, "price": price},
            )
            if candidate is not None:
                self._emit_deny(
                    candidate, _setup_playbook_for_plan(candidate, key),
                    action="BLOCK", reason=_hold_reason,
                )
            _allow_add = False
        if _allow_add:
            for leg in plan.pending_legs():
                if price > leg.trigger_price:
                    break  # 내림차순 — 이후 leg 는 더 낮아 도달 불가
                if self._fill_leg(key, leg.tranche_id, snapshot=snapshot, now=now):
                    filled_any = True
        if filled_any:
            self._maybe_close_plan(key)
            sp_plan.prev_price, sp_plan.prev_up = price, up
            self._persist()
            return
        # 7) PLAN_INVALIDATED(reap ③): 체결 평가 후에도 남은 미체결 leg 에만 적용. 모든 leg trigger>plan_stop
        #    (build_tranche_plan 불변식)이므로 price<=plan_stop 이면 위 fill-through 가 모든 pending leg 을
        #    이미 체결(→return)했다 = 이 가드는 EXIT-lean(_allow_add False·체결 보류) 또는 불변식 붕괴
        #    시에만 닿는 defense-in-depth(잔여 미체결 소멸). W1-C2(B안): 어느 무효화 토큰이 함께 죽었나를
        #    로그에 스탬프(기록만·reap 거동/트리거 어휘 불변·fill 억제 0).
        # W1-C2 F2(grok/codex S2): candidate 는 **이 plan setup(strategy)의 후보**일 때만 게이트/스탬프
        # 입력으로 인정 — 같은 심볼 공존 setup 의 타 후보(무효화 토큰·기하) 오주입 차단. observe 배선은
        # setup_candidate_map 복합키로 이미 선별하나, 직접 호출부도 여기서 방어(불일치 = None = fail-open).
        # W2-8: 같은 순회에서 "이 setup 의 후보인가"와 "그 setup 의 playbook" 을 함께 얻는다 —
        # 무효화 기준선의 소유자가 **plan 이 무장된 셋업**이 되도록(primary 재유도 금지·이원화 0).
        _setup_pb = _setup_playbook_for_plan(candidate, key)
        _setup_cand = candidate if _setup_pb is not None else None
        if price <= plan.plan_stop:
            _fired: list[str] = []
            if _setup_cand is not None:
                _fired = list(evaluate_candidate_invalidation(
                    _setup_cand, snapshot, raw_rvol=raw_rvol, setup_playbook=_setup_pb,
                    trigger_ref=(
                        plan.legs[0].trigger_price
                        if candidate_is_breakout(_setup_cand) else None
                    ),
                ).fired)
            log.info(
                "shadow_plan_reaped",
                extra={"symbol": symbol, "trigger": "plan_invalidated",
                       "invalidation_fired": _fired},
            )
            self._cancel_pending_legs(key)
            return
        # 7b) SETUP_INVALIDATED(reap ⑤·W1-C2 A안·pre-touch 한정): live _tick_ladder 6b 와 공동 게이트 —
        #    entry veto 와 **함수 SSOT(evaluate_candidate_invalidation)를 공유**하되 trigger_ref 입력은
        #    상이(S3-1 정직화): entry veto=watcher trigger_ref, 사다리=leg1 계획가(동적 placement 시
        #    leg1 이 구조 레벨이라 원 돌파 트리거보다 낮을 수 있음 → trigger_level_break 는 under-fire
        #    방향 = fail-open). 같은 틱 스냅샷으로 재평가해, 대기 중(미터치) 셋업 thesis 확정 사망 시
        #    미체결 leg 를 걷는다(leg1 포지션 무접촉 — _cancel_pending_legs 는 plans dict 만 제거).
        #    미터치 가드(price > 최고가 pending trigger): EXIT-lean 보류로 터치했으나 미체결인 틱은
        #    제외(live 5 hold 파리티·체결 삭제 편향 0). F1: touched-but-held 후 가격이 pre-touch 밴드로
        #    반등한 뒤 무효화 reap 되는 것은 **의도된 거동** — hold 시점엔 브로커 주문이 없고(합성
        #    터치-제출 대칭) 죽은 셋업의 arm 취소는 트레이더-충실. trigger_ref = breakout-family
        #    리테스트 사다리의 leg1 — 그 외는 None(honest-skip). early(아래)보다 앞 = 죽은 셋업
        #    조기체결 차단(live 6b→7 순서 파리티).
        _pending_now = plan.pending_legs()
        if (
            _setup_cand is not None
            and _pending_now
            and price > _pending_now[0].trigger_price
        ):
            _inval = evaluate_candidate_invalidation(
                _setup_cand, snapshot, raw_rvol=raw_rvol, setup_playbook=_setup_pb,
                trigger_ref=(
                    plan.legs[0].trigger_price if candidate_is_breakout(_setup_cand) else None
                ),
            )
            if _inval.invalidated:
                log.info(
                    "shadow_plan_reaped",
                    extra={"symbol": symbol, "trigger": "setup_invalidated",
                           "invalidation_fired": list(_inval.fired)},
                )
                self._cancel_pending_legs(key)
                return
        # 앞당김(전부 AND·C4a 일반화): 다음 pending(최고가 pending) leg 를 직전 체결 rung 아래 band 에서
        # 조기 체결 — p∈(다음 pending, 최저 FILLED 계획가) ∧ zone 50% 침투 후 ∧ 2연속 상승 ∧ rvol>=min.
        # 2-leg 에선 (leg2, leg1) = 구거동 byte-동형. FILLED 계획가 기준(조기체결 관측가 아님)이라 band 는
        # 결정론(계획 좌표만 소비). qty_early 재계산·<1주면 skip(pending 유지). 불변식 3종(1R·내림차순·
        # 비증가)은 _fill_leg_early 가 강제.
        pending = plan.pending_legs()
        if pending:
            next_leg = pending[0]
            band_hi = min(
                x.trigger_price for x in plan.legs if x.status is TrancheStatus.FILLED
            )
            if (
                _allow_add
                and band_hi > price > next_leg.trigger_price
                and sp_plan.min_price_since_leg1 is not None
                and sp_plan.min_price_since_leg1 <= sp_plan.zone_hi
                - _EARLY_PENETRATION_FRAC * (sp_plan.zone_hi - sp_plan.zone_lo)
                and two_up
                and raw_rvol is not None
                and math.isfinite(raw_rvol)
                and raw_rvol >= self._ladder_params.early_rvol_min
            ):
                self._fill_leg_early(
                    key, next_leg.tranche_id, price=price, snapshot=snapshot, now=now,
                    rvol=raw_rvol,
                )
                self._maybe_close_plan(key)
        sp_plan.prev_price, sp_plan.prev_up = price, up
        self._persist()

    def _cancel_pending_legs(self, key: str) -> None:
        """사다리 미체결 leg 전부 취소(reap). ``key`` = plan 복합키(F2). leg1 이 이미 체결됐다면 그 포지션은
        positions 에 남아 관리 지속(사다리 dict 만 제거 — 미체결 leg 소멸). leg1 미체결(계획만·이론상 없음)이면 통째 소멸."""
        del self.plans[key]
        self._persist()

    def reap_open_entries_on_halt(self, halt_reason: str) -> list[str]:
        """STR-15: kill/일손실 발동 시 **미체결 진입 전량 회수** — live 의 브로커 취소 요청 미러.

        `STRATEGY.md` §8: "kill·일손실 발동 시 미체결 BUY(resting LIMIT·사다리 leg) 전량 취소".
        shadow 에는 브로커가 없어 ACK 왕복이 없으므로 **즉시** 회수한다(= live 의 취소 확인 완료
        상태와 등가). 회수 대상은 두 갈래뿐이다.

        * ``pending_limits`` — 아직 안 채워진 resting PULLBACK_LIMIT(부분 체결분은 이미
          ``positions`` 로 넘어가 있고 거기는 손대지 않는다).
        * ``plans`` 의 미체결 leg — ``_cancel_pending_legs`` 재사용(leg1 이 체결된 사다리는 포지션만
          남고 계획이 사라진다 = live 의 leg arm 회수와 같은 의미).

        **보유 포지션·청산 경로는 건드리지 않는다**(kill 은 진입만 얼린다). 반환 = 회수한 복합키
        (결정론 정렬). 회수가 0 이면 마커도 남기지 않는다(무사건 기록 금지).
        """
        from stockbot.shared.legacy_retirement import require_legacy_authority
        require_legacy_authority()
        reaped = sorted(set(self.pending_limits) | {
            key for key, sp_plan in self.plans.items() if sp_plan.plan.pending_legs()
        })
        if not reaped:
            return []
        self.pending_limits.clear()
        for key in list(self.plans):
            if self.plans[key].plan.pending_legs():
                self._cancel_pending_legs(key)  # del + persist
        self.halt_cancel_episodes.append({
            "trigger": HALT_CANCEL_TRIGGER,
            "halt_reason": halt_reason,
            "keys": reaped,
            "at": utc_now().isoformat(),
        })
        del self.halt_cancel_episodes[:-200]
        log.critical(
            "shadow_halt_cancel",
            extra={"halt_reason": halt_reason, "keys": reaped,
                   "trigger": HALT_CANCEL_TRIGGER},
        )
        self._persist()
        return reaped

    def _maybe_close_plan(self, key: str) -> None:
        """모든 leg 체결 완료 시 사다리 dict 종료(이후 관리는 positions). ``key`` = plan 복합키(F2)."""
        sp_plan = self.plans.get(key)
        if sp_plan is not None and not sp_plan.plan.pending_legs():
            del self.plans[key]

    def _fill_leg(
        self, key: str, tranche_id: int, *, snapshot: PriceSnapshot, now: datetime,
    ) -> bool:
        """leg 1건 체결. ``key`` = plan 복합키(F2 — plan/position 공유 키). leg1 = _open 으로 position
        생성(trade_id 배정·같은 (sym, strategy) 복합키). leg2 = 기존 position rebuild(가중평균 entry·
        per_share_risk 재산·raise-only stop·같은 trade_id ENTRY FILL).

        체결가(DK-18 S1② 정직화 2026-09-03 · US SB-4 파리티) = ``honest_leg_fill``:
          - resting touch(PULLBACK_LIMIT leg 이 등록 **이후** 관측가 **위**에서 프린트된 적 있음 =
            seen_above True) -> 계획가(trigger_price). 위->아래 관통이라 그 가격은 실제로 거래됐다
            (canonical resting·slippage 0). 판정 이력이 없는 구 book leg(UNKNOWN)도 계획가를 쓰되
            어휘가 다르다(``LIMIT_TOUCH_ASSUMED``).
          - 그 외(IMMEDIATE leg · 등록 후 위 프린트가 없던 leg) -> 관측가. 구 코드는 이 경우도
            계획가로 채워 **시장에 프린트된 적 없는 가격**으로 매수했다(관측가 < 계획가면 진입 즉시
            가공 손실 + 허구 평단/MFE -> 본전 스톱이 시장가 위에 서는 churn · 2026-09-02 US PAA 실사고와
            동일 기하). 갭 관통으로 이어 체결되는 하위 leg 도 leg 별로 같은 판정을 받는다.

        반환 = **이 leg 이 실제로 체결됐는가**. False 인 경우는 셋이고 전부 영수증(FILL_ATTEMPT)을
        남긴다 — 호출부(``consider_plan_key`` 6)가 이 값으로 "체결 있었음" 분기를 판정하므로 체결되지
        않은 leg 이 무효화 reap 을 건너뛰게 만들지 않는다(F4 수리 2026-09-03):
          - L1 호가 실행가능 수량 0 -> ``LIMIT_LOCKED_NO_FILL``(leg pending 유지·구 거동).
          - leg1 진입 거부(Position 계약: 체결가 <= plan_stop) -> ``ENTRY_REJECTED_BELOW_STOP`` 영수증
            뒤 사다리 무산(구 코드는 무성 소멸).
          - 추가 체결 거부(가중평단 <= plan_stop) -> ``LADDER_REBUILD_BELOW_STOP_NO_FILL`` 영수증·
            **leg 은 PENDING·부분수량 그대로 유지**. 구 코드는 status/누적수량을 먼저 새긴 뒤 재조립이
            조기 return 해 "체결도 원장도 없는데 leg 만 소비"되고 ``_maybe_close_plan`` 이 계획까지
            지웠다. 이 거부는 체결가 <= plan_stop 일 때만 성립하므로(모든 leg trigger > plan_stop),
            leg1 이 이미 FILLED 면 같은 틱의 7) PLAN_INVALIDATED 가 미체결 leg 를 걷는다. leg1 이
            부분체결로 아직 PENDING 인 경우는 호출부 6) 이 그 자리에서 반환하므로(leg1 미체결 시
            leg2·무효화 미평가 = 구 규약) 계획은 stale timeout 또는 포지션 청산 reap 까지 남고, 그
            사이 관측가가 계획 스톱 위로 회복하면 잔여 수량은 정상 체결된다.
        """
        sp_plan = self.plans[key]
        plan = sp_plan.plan
        leg = next(x for x in plan.legs if x.tranche_id == tranche_id)
        fill_price, fill_condition = honest_leg_fill(sp_plan, leg, observed=snapshot.price)
        remaining_qty = _remaining_leg_qty(sp_plan, leg)
        fill_qty, fidelity = l1_executable_qty(
            snapshot, side="BUY", requested_qty=remaining_qty,
        )
        if fill_qty < 1:
            self._emit_no_fill_attempt(
                "shadow_plan_no_fill",
                sp_plan.trade_id or plan.plan_id,
                snapshot=snapshot,
                now=now,
                requested_qty=remaining_qty,
                execution_side="BUY",
                execution_condition="LIMIT_LOCKED_NO_FILL",
                trigger_price=leg.trigger_price,
                fill_fidelity=fidelity,
            )
            return False
        fill_seq = sp_plan.fill_seq_by_tranche.get(tranche_id, 0) + 1
        cumulative = sp_plan.partial_filled_qty.get(tranche_id, 0) + fill_qty
        if fill_price <= plan.plan_stop:
            # marketable 체결가가 계획 스톱 이하 = 태어날 때 이미 무효인 계획(등록 시점에 시장이 이미
            # 스톱 아래). 계획가로 채워 즉시 스톱아웃 손실을 날조하지 않고, Position 계약(entry > stop)이
            # 진입을 거부하게 둔다 — 보이지 않게 사라지지 않도록 사유를 남긴다.
            log.info(
                "shadow_plan_marketable_below_stop",
                extra={"symbol": _symbol_of(key), "observed": snapshot.price,
                       "trigger": leg.trigger_price, "plan_stop": plan.plan_stop},
            )
        if sp_plan.trade_id is None:
            # ENTRY_SNAPSHOT.target_qty = 계획 총량(leg1 qty 아님·IMPL_SPEC 확인포인트). SNAPSHOT 은
            # leg1 체결 시 1회(immutable·계획)·실 평단/R 은 Position/ClosedOutcome 이 담당.
            sp_plan.provenance["plan_target_qty"] = plan.total_qty()
            # leg1: 신규 포지션. _open 이 trade_id 배정·ENTRY_SNAPSHOT/FILL emit·book 등록(plan prov 의
            # primary_playbook 으로 동일 (sym, strategy) 복합키 = plan key). key 로 조회해 trade_id 페어링.
            opened = self._open(
                sp_plan.provenance, entry_price=fill_price, stop=plan.plan_stop,
                qty=fill_qty, now=now, fill_fidelity=fidelity,
                entry_fill_leg=tranche_id * 1_000_000 + fill_seq,
                snapshot=snapshot, requested_qty=remaining_qty,
                execution_condition=fill_condition,
                trigger_price=leg.trigger_price,
                # STR-19: 같은 leg1 체결이라도 loose/스타터 경로(`first_is_immediate=True` →
                # prov["limit_fill"]=False, `_finalize_ladder_plan`)와 정규 사다리(둘 다 resting
                # LIMIT)는 대표님이 읽는 사유가 다르다. 판정 축은 이미 계획에 동결된 사실 하나뿐.
                reason_code=(
                    EventReason.STARTER_TRANCHE
                    if sp_plan.provenance.get("limit_fill") is False
                    else EventReason.LADDER_LEG1_TOUCH
                ),
            )
            if opened and key in self.positions:
                sp_plan.trade_id = self.positions[key].trade_id
                self._consume_leg(sp_plan, tranche_id, fill_seq, cumulative, leg.qty)
                return True
            # 진입 거부(Position 계약 위반 = marketable 체결가가 plan_stop 이하) → 사다리 무산.
            # F4b: 무성 소멸 금지 — 왜 계획이 사라졌는지 영수증으로 남긴다(손익·포지션 변화 0).
            self._emit_no_fill_attempt(
                "shadow_plan_entry_rejected",
                plan.plan_id,
                snapshot=snapshot,
                now=now,
                requested_qty=remaining_qty,
                execution_side="BUY",
                execution_condition="ENTRY_REJECTED_BELOW_STOP",
                trigger_price=leg.trigger_price,
                fill_fidelity=fidelity,
            )
            del self.plans[key]
            return False
        # leg2+ 재조립. F4(2026-09-03): 재조립이 계약 위반으로 거부되면 leg 을 **소비하지 않는다** —
        # 구 코드는 status/누적수량을 먼저 새겨 체결도 원장도 없이 leg 이 사라지고(_maybe_close_plan 이
        # 계획까지 삭제) 갭 관통 손실이 장부에서 지워졌다.
        if not self._rebuild_position_on_leg(
            key, fill_price, fill_qty, now=now, tranche_id=tranche_id,
            fill_sequence=fill_seq, fill_fidelity=fidelity,
            snapshot=snapshot, requested_qty=remaining_qty,
            execution_condition=fill_condition,
            trigger_price=leg.trigger_price,
        ):
            self._emit_no_fill_attempt(
                "shadow_plan_rebuild_rejected",
                sp_plan.trade_id,
                snapshot=snapshot,
                now=now,
                requested_qty=remaining_qty,
                execution_side="BUY",
                execution_condition="LADDER_REBUILD_BELOW_STOP_NO_FILL",
                trigger_price=leg.trigger_price,
                fill_fidelity=fidelity,
            )
            return False
        self._consume_leg(sp_plan, tranche_id, fill_seq, cumulative, leg.qty)
        return True

    @staticmethod
    def _consume_leg(
        sp_plan: ShadowPlan, tranche_id: int, fill_seq: int, cumulative: int, leg_qty: int,
    ) -> None:
        """체결이 **확정된 뒤** leg 소비를 새긴다(누적 수량·시퀀스·전량 시 FILLED).

        F4: 이 각인은 포지션 생성/재조립이 성공한 다음에만 일어난다 — 실패 경로에서 leg 이 소비되면
        원장에 없는 체결이 계획에서만 사라져 갭 관통 손실이 삭제된다."""
        sp_plan.fill_seq_by_tranche[tranche_id] = fill_seq
        sp_plan.partial_filled_qty[tranche_id] = cumulative
        if cumulative >= leg_qty:
            sp_plan.plan = sp_plan.plan.with_status(tranche_id, TrancheStatus.FILLED)

    def _fill_leg_early(
        self, key: str, tranche_id: int, *, price: float, snapshot: PriceSnapshot, now: datetime,
        rvol: float | None = None,
    ) -> None:
        """앞당김: pending leg(``tranche_id``)를 계획가가 아닌 관측가 ``price`` 에 조기 체결. ``key`` =
        plan 복합키(F2). qty_early = min(계획 qty, floor(그 leg 계획 리스크 / (p - plan_stop))). <1주면
        skip(pending 유지). 불변식 보존: 예산 = **그 leg 의 계획 리스크**(qty x (계획가 - plan_stop) —
        2-leg 에선 구 "총 1R - leg1 리스크" 와 동치·C4a 일반화) → 총손실 ≤1R·qty_early≤계획 qty(관측가가
        계획가보다 높아 psr 커짐)·price<직전 rung(호출부 band·내림차순)."""
        sp_plan = self.plans[key]
        plan = sp_plan.plan
        pos_sp = self.positions.get(key)
        if pos_sp is None:  # leg1 미체결이면 앞당김 불가(이론상 도달 안 함)
            return
        leg = next(x for x in plan.legs if x.tranche_id == tranche_id)
        per_share_risk_early = price - plan.plan_stop
        if per_share_risk_early <= 0:
            return
        remaining_risk = leg.risk_krw(plan.plan_stop)  # 이 leg 의 계획 리스크 예산(1R 内 분할분)
        qty_early = min(leg.qty, int(remaining_risk // per_share_risk_early))
        if qty_early < 1:
            return  # 잔여예산으로 1주도 못 삼 → 앞당김 무산(leg pending 유지)
        # 관측가 체결(LIMIT 개선 = slippage 0). F4 동형: 재조립이 성공한 **뒤**에 leg 를 조기 체결로
        # 마킹한다(qty 는 축소분·계획 qty 이하). 앞당김가는 plan_stop 위(위 가드)라 재조립 거부는
        # 이론상 없지만, leg 소비와 원장이 갈리는 순서를 두 경로 모두에서 없앤다.
        if self._rebuild_position_on_leg(
            key,
            price,
            qty_early,
            now=now,
            early=True,
            tranche_id=tranche_id,
            snapshot=snapshot,
            requested_qty=leg.qty,
            early_rvol=rvol,  # STR-19: 앞당김을 통과시킨 그 RVOL 을 원장에 그대로(재계산 0)
        ):
            sp_plan.plan = sp_plan.plan.with_status(tranche_id, TrancheStatus.FILLED)

    def _rebuild_position_on_leg(
        self, key: str, leg_price: float, leg_qty: int, *, now: datetime, early: bool = False,
        tranche_id: int | None = None, fill_sequence: int = 1,
        fill_fidelity: FillFidelity | None = None, snapshot: PriceSnapshot | None = None,
        requested_qty: int | None = None, execution_condition: str | None = None,
        trigger_price: float | None = None, early_rvol: float | None = None,
    ) -> bool:
        """추가 leg(2차/3차) 체결 → position rebuild(가중평균 entry·per_share_risk 재산·raise-only stop).
        ``key`` = plan/position 공유 복합키(F2). 같은 trade_id 로 ENTRY FILL emit(추가 leg).
        initial_stop = plan_stop 불변(R 분모는 신규 평단 기준). ``tranche_id`` = 체결된 leg 의 인덱스
        (event id·payload 스탬프 — C4a: 3-leg 에서 중간 leg 를 legs[-1] 로 오기록하지 않기 위한 명시 전달.
        None = 구 호출부 폴백 legs[-1]).

        ``leg_price`` = **실 체결가**(정상 체결은 ``honest_leg_fill`` 판정가·앞당김은 관측가) —
        계획가가 아니다(DK-18 S1②). ``execution_condition``/``trigger_price`` 미전달(앞당김 경로)이면
        구 어휘(LIMIT_EARLY_IMPROVEMENT)와 체결가 자기참조 trigger 를 유지한다.

        반환 = 재조립이 실제로 일어났는가(F4). False = **FILL emit 전에** 거부됨(포지션/계획 소멸 또는
        가중평단 <= plan_stop) → 호출부가 leg 을 소비하지 않고 영수증을 남긴다. 원장에 FILL 을 낸 뒤
        Position 계약이 터지는 경로(아래 ``PositionError``)는 True 다 — 그 체결은 이미 durable 이라
        leg 을 되돌리면 다음 틱에 같은 체결이 두 번 기록된다(잔여 위험으로 보고)."""
        sp = self.positions.get(key)
        sp_plan = self.plans.get(key)
        if sp is None or sp_plan is None:
            return False
        pos = sp.position
        plan_stop = sp_plan.plan.plan_stop
        old_qty, old_entry = pos.qty_open, pos.entry_price
        new_qty = old_qty + leg_qty
        weighted_entry = (old_entry * old_qty + leg_price * leg_qty) / new_qty
        per_share_risk = weighted_entry - plan_stop
        if per_share_risk <= 0:
            # 가중평단이 계획 스톱 이하 = 이 leg 를 사는 순간 이미 스톱 아래 = Position 계약(entry>stop)
            # 위반. 체결을 날조하지 않고 거부하되 **leg 은 소비하지 않는다**(F4) — 호출부가 영수증을
            # 남기고 같은 틱의 PLAN_INVALIDATED reap 이 미체결 leg 를 정상 경로로 걷는다.
            log.warning(
                "shadow_leg_rebuild_skip",
                extra={"symbol": pos.symbol, "reason": "psr<=0",
                       "leg_price": leg_price, "plan_stop": plan_stop,
                       "weighted_entry": weighted_entry},
            )
            return False
        ts = now.isoformat()
        # 추가 leg ENTRY FILL(같은 trade_id·leg 메타) — build_closed_trades 가 fills 누적(진입 VWAP 은
        # Position.entry_price 가 담당·closed_trade_builder 는 첫 SNAPSHOT 채택). 결정론 entry leg id
        # (tranche_id·앞당김이든 정상 체결이든 leg 당 유일 → replay dedup·가격 독립). C4a: 체결 leg 의
        # 실제 tranche_id 를 스탬프(구 legs[-1] 하드코딩은 3-leg 중간 체결을 "3"으로 오기록).
        _leg_id = tranche_id if tranche_id is not None else sp_plan.plan.legs[-1].tranche_id
        self._emit(
            TradeEvent(
                event_id=make_event_id(
                    "shadow_entry_leg_fill", sp.trade_id, f"entryleg:{_leg_id}:{fill_sequence}",
                    leg_qty, None, "",
                ),
                event_type=TradeEventType.FILL,
                trade_id=sp.trade_id,
                ts=ts,
                payload={
                    # leg 정체성 = TradeFill 1급 필드(tranche_id) — M1 #12t: 구 ad-hoc "leg" 키 폐지
                    # (from_dict 가 폐기하던 경로 제거·이제 round-trip). "early" 는 진단 extra 로 유지.
                    **TradeFill(
                        side=TradeSide.LONG, qty=leg_qty, price_krw=leg_price, ts=ts,
                        fill_id=sp.trade_id, tranche_id=_leg_id,
                        # STR-19(오늘 실측 "tranche 2/3 체결 14건에 사유 0" 의 자리): 이 leg 이
                        # 계획 도달 체결인지 앞당김인지와, 그 판정이 소비한 좌표를 각인한다.
                        reason_code=(
                            EventReason.LADDER_LEG_EARLY_RVOL if early
                            else EventReason.LADDER_LEG_PLANNED
                        ).value,
                        reason_facts=_clean_facts({
                            "leg": _leg_id, "qty": leg_qty, "price": leg_price,
                            "stop": plan_stop,
                            "trigger": (
                                trigger_price if trigger_price is not None
                                else next(
                                    (x.trigger_price for x in sp_plan.plan.legs
                                     if x.tranche_id == _leg_id),
                                    None,
                                )
                            ),
                            "rvol": early_rvol,
                            "rvol_min": (
                                self._ladder_params.early_rvol_min if early else None
                            ),
                        }),
                    ).to_dict(),
                    "early": early,
                    **({"fill_fidelity": fill_fidelity.value} if fill_fidelity is not None else {}),
                    **self._fill_measurement(
                        qty=leg_qty,
                        price=leg_price,
                        now=now,
                        side=TradeSide.LONG,
                        snapshot=snapshot,
                        requested_qty=requested_qty,
                        arrival_price=(snapshot.price if snapshot is not None else None),
                        execution_condition=(
                            execution_condition
                            if execution_condition is not None
                            else ("LIMIT_EARLY_IMPROVEMENT" if early else "LIMIT_TOUCH")
                        ),
                        trigger_price=(
                            trigger_price if trigger_price is not None else leg_price
                        ),
                        fill_fidelity=fill_fidelity,
                    ),
                },
            )
        )
        try:
            sp.position = replace(
                pos,
                entry_price=weighted_entry,
                initial_stop=plan_stop,
                per_share_risk=per_share_risk,
                qty_initial=new_qty,
                qty_open=new_qty,
                current_stop=max(pos.current_stop, plan_stop),  # raise-only(INITIAL_RISK 라 == plan_stop)
                # DK-18 S1③ MFE 정직화: 최대유리이탈은 **실제로 프린트된 가격**만 반영한다. 체결가
                # (leg_price)는 이제 관측 프린트이거나 위->아래 관통이 확인된 계획가라 시딩이 정직하다
                # (구 코드는 미프린트 계획가를 여기와 ``_open`` 에서 MFE 로 심어, 2차 체결로 평단이
                # 내려가는 순간 허구 MFE 가 본전 arm 문턱을 넘겨 스톱이 시장가 **위**에 서게 만들었다).
                # 사다리는 내림차순이라 이 max 는 실질 no-op 이고, 방어적으로만 남긴다.
                high_water_price=max(pos.high_water_price, leg_price),
            )
            return True
        except PositionError as exc:  # 계약 위반(이론상 위 가드가 차단) — leg rebuild 보류·경고
            log.warning("shadow_leg_rebuild_failed", extra={"symbol": pos.symbol, "error": repr(exc)})
            return True  # FILL 은 이미 durable — leg 를 되돌리면 같은 체결이 두 번 기록된다

    def _rebuild_position_on_pending_fill(
        self, key: str, price: float, qty: int, *, now: datetime, fill_leg_seq: int,
        fill_fidelity: FillFidelity, snapshot: PriceSnapshot | None = None,
        requested_qty: int | None = None,
    ) -> None:
        """Accumulate a later L1-capped fill of one durable resting limit."""
        sp = self.positions[key]
        pos = sp.position
        new_qty = pos.qty_open + qty
        weighted_entry = (pos.entry_price * pos.qty_open + price * qty) / new_qty
        self._emit_fill(
            "shadow_entry_fill", sp.trade_id, qty, price, now.isoformat(), leg=fill_leg_seq,
            fill_fidelity=fill_fidelity, side=TradeSide.LONG,
            snapshot=snapshot, requested_qty=requested_qty,
            arrival_price=(snapshot.price if snapshot is not None else None),
            execution_condition="LIMIT_TOUCH", trigger_price=price,
            reason_code=EventReason.PENDING_LEG_REFILL,
            reason_facts={"qty": qty, "price": price},
        )
        sp.position = replace(
            pos,
            entry_price=weighted_entry,
            per_share_risk=weighted_entry - pos.initial_stop,
            qty_initial=pos.qty_initial + qty,
            qty_open=new_qty,
            high_water_price=max(pos.high_water_price, price),
        )

    def _apply_pyramid_add(
        self, key: str, add_qty: int, *, price: float, now: datetime,
        catalyst_severity: float | None = None, snapshot: PriceSnapshot | None = None,
        manage_reason_facts: Mapping[str, float] | None = None,
    ) -> None:
        """M-4 피라미딩 추가 leg 을 관측가로 체결 모델링 + Position replace(총-1R 고정 수학·raise-only stop).
        ``key`` = position 복합키(F2·consider_manage 가 해석해 전달).

        A2 관측: ``catalyst_severity`` = 이 add 발화 시점의 DART 호재 severity(있으면 >0·없으면 None) —
        FILL payload 에 기록해 "불타기 with/without 호재" cohort net-R 측정을 가능하게 한다(판정 무영향·관측만).

        진입 리스크 게이트(gross/heat/DD)를 add notional 에도 적용 — 캡 초과면 no-ADD(로그·포지션 무변).
        entry_risk_krw=0 을 전달: 피라미딩은 전체 스탑을 올려 총리스크 ≤ 최초 1R 을 유지하므로 add 가 포트
        폴리오 open-risk 를 증가시키지 않는다(gross notional 만 증가 → notional 로 gross/DD 판정). add leg 은
        FILL(같은 trade_id·pyramid 메타)로 emit(build_closed_trades 가 진입 fills 누적·tranche leg 동형) +
        stop 상향은 STOP_MOVED. 수학은 PositionManager._maybe_pyramid 와 동일 SSOT(pyramid_new_stop) — 여기서
        재구성(decider 는 순수·집행이 실 Position 을 replace)."""
        sp = self.positions.get(key)
        if sp is None:
            return
        pos = sp.position
        add_notional = price * add_qty
        gate = self._entry_risk_gate_blocked(add_notional, 0.0)
        if gate is not None:
            log.info(
                "shadow_pyramid_add_reject",
                extra={"symbol": pos.symbol, "reason": gate, "add_qty": add_qty, "price": price},
            )
            return
        old_qty = pos.qty_open
        new_qty = old_qty + add_qty
        new_avg = (pos.entry_price * old_qty + price * add_qty) / new_qty
        # 총-1R 캡 분모: 첫 추가면 원 진입 파생값(pos.total_1r_krw = qty_initial x (entry - initial_stop)),
        # 이후 추가면 동결값(pos.total_1r_krw = total_1r_frozen). initial_stop 재앵커 前에 캡처해야 정확.
        total_1r = pos.total_1r_krw
        new_stop = pyramid_new_stop(new_avg, total_1r, new_qty, pos.current_stop)
        per_share_risk = new_avg - new_stop
        if per_share_risk <= 0:  # 계약 위반(decider 가드가 이미 차단) — skip(honest)
            log.warning("shadow_pyramid_add_skip", extra={"symbol": pos.symbol, "reason": "psr<=0"})
            return
        # 원자성(S2): **포지션 커밋이 먼저**다. 구 순서는 회수(plans/pending_limits del) → FILL
        # emit → 포지션 replace 였고, replace 가 PositionError 로 실패하면 원장엔 이미 유령 FILL 이
        # 박히고 사다리 계획은 사라진 채 포지션만 옛 상태로 남았다(부분 적용). 커밋 성공 뒤에만
        # 계획 회수·이벤트 emit 을 한다.
        try:
            new_position = replace(
                pos,
                entry_price=new_avg,
                # Position 계약(per_share_risk == entry_price - initial_stop): add 후 R 앵커는 신규 평단·
                # 신규 스탑 기준으로 재산출(tranche _rebuild_position_on_leg 가 initial_stop=plan_stop 로
                # 재앵커하는 것과 동형). TP target(entry+k*R)·trail 이 신규 geometry 를 쓴다. 총-1R 캡
                # 분모는 별도 total_1r_frozen 스칼라(아래·원 진입 파생값 동결)로 유지 — 두 R 개념 분리.
                initial_stop=new_stop,
                per_share_risk=per_share_risk,
                # qty_initial 은 원 진입 수량으로 동결(add 는 qty_added_total 로 추적) → 불변식
                # qty_open == qty_initial + qty_added_total.
                qty_open=new_qty,
                current_stop=new_stop,
                high_water_price=max(pos.high_water_price, price),
                qty_added_total=pos.qty_added_total + add_qty,
                pyramid_count=pos.pyramid_count + 1,
                last_add_qty=add_qty,
                # 총-1R 분모 동결(스칼라): 첫 추가 시 위에서 캡처한 원 진입 파생 total_1r 를 박제(이후 add 는
                # initial_stop 재앵커로 파생 불가하므로 이 동결값을 재사용). 이미 설정됐으면 보존.
                total_1r_frozen=(
                    pos.total_1r_frozen if pos.total_1r_frozen is not None else total_1r
                ),
            )
        except PositionError as exc:  # 계약 위반(이론상 위 가드가 차단) — 보류·경고
            log.warning("shadow_pyramid_add_failed", extra={"symbol": pos.symbol, "error": repr(exc)})
            return
        sp.position = new_position
        # STR-4(`STRATEGY.md` §7-1): **피라미딩 커밋 前 미체결 사다리 leg 전량 회수**(live
        # ``_tick_pyramid_add`` 동형). 하단 rung 잔여 리스크와 상단 추가 리스크를 동시에 커밋하면
        # 계획 총 리스크가 1R 을 넘는다 — 계획 리스크는 포지션당 단일 원장으로 예약한다. 게이트·R
        # 계약을 모두 통과한 뒤(= add 가 실제로 커밋되는 지점)에만 회수한다(무근거 계획 취소 금지).
        _reaped: list[str] = []
        if key in self.plans:
            del self.plans[key]
            _reaped.append("ladder_plan")
        if key in self.pending_limits:
            del self.pending_limits[key]
            _reaped.append("pending_limit")
        if _reaped:
            log.info(
                "shadow_pyramid_arm_leg_reaped",
                extra={"symbol": pos.symbol, "key": key, "reaped": _reaped, "add_qty": add_qty},
            )
        ts = now.isoformat()
        # add leg FILL(같은 trade_id·pyramid 메타). build_closed_trades 가 fills 누적(진입 VWAP 은
        # Position.entry_price·closed_trade_builder 는 첫 SNAPSHOT). 결정론 leg id = pyramid_count(0-based).
        self._emit(
            TradeEvent(
                event_id=make_event_id(
                    "shadow_pyramid_add_fill", sp.trade_id, f"pyramid:{pos.pyramid_count}",
                    add_qty, None, "",
                ),
                event_type=TradeEventType.FILL,
                trade_id=sp.trade_id,
                ts=ts,
                payload={
                    # 불타기 정체성 = TradeFill 1급 필드(is_pyramid·pyramid_count) — M1 #12t: 구 ad-hoc
                    # "pyramid"/"pyramid_count" 키 폐지(이제 round-trip). "new_stop" 은 진단 extra 로 유지.
                    **TradeFill(
                        side=TradeSide.LONG, qty=add_qty, price_krw=price, ts=ts,
                        fill_id=sp.trade_id, is_pyramid=True, pyramid_count=pos.pyramid_count + 1,
                        # STR-19: 불타기 사유 = 신고가·MFE 무장(기본) + 호재 공시 동반 여부.
                        # 숫자는 decider 가 실제로 본 값(ManageResult.reason_facts)만 쓴다.
                        reason_code=(
                            EventReason.PYRAMID_ADD_CATALYST
                            if (catalyst_severity or 0.0) > 0.0
                            else EventReason.PYRAMID_ADD_NEW_HIGH
                        ).value,
                        reason_facts=_clean_facts({
                            **(dict(manage_reason_facts) if manage_reason_facts else {}),
                            "qty": add_qty, "price": price, "new_stop": new_stop,
                            "catalyst_severity": catalyst_severity,
                        }),
                    ).to_dict(),
                    "new_stop": new_stop,
                    # A2 관측: 이 불타기 발화 시점의 DART 호재 severity(없으면 None). "with/without 호재"
                    # 불타기 cohort net-R 측정용(판정 무영향·순수 관측 스탬프).
                    "catalyst_severity": catalyst_severity,
                    **self._fill_measurement(
                        qty=add_qty,
                        price=price,
                        now=now,
                        side=TradeSide.LONG,
                        snapshot=snapshot,
                        requested_qty=add_qty,
                        arrival_price=price,
                        execution_condition="PYRAMID_MARKET_OBSERVED",
                    ),
                },
            )
        )
        if new_stop > pos.current_stop:
            self._emit(
                TradeEvent(
                    event_id=make_event_id(
                        "shadow_pyramid_stop_moved", sp.trade_id, f"pyramid:{pos.pyramid_count}",
                        None, new_stop, "",
                    ),
                    event_type=TradeEventType.STOP_MOVED,
                    trade_id=sp.trade_id,
                    ts=ts,
                    payload={
                        "symbol": pos.symbol, "new_stop": new_stop, "prev_stop": pos.current_stop,
                        "action": PositionAction.ADD.value, "reason": "pyramid_add",
                        "reason_code": EventReason.STOP_RAISED_PYRAMID.value,
                        "reason_facts": _clean_facts(
                            {"new_stop": new_stop, "prev_stop": pos.current_stop}
                        ),
                    },
                )
            )

    def _open(
        self,
        prov: dict[str, object],
        *,
        entry_price: float,
        stop: float,
        qty: int,
        now: datetime,
        fill_fidelity: FillFidelity | None = None,
        entry_fill_leg: int | None = None,
        snapshot: PriceSnapshot | None = None,
        requested_qty: int | None = None,
        execution_condition: str = "ENTRY_OBSERVED",
        trigger_price: float | None = None,
        reason_code: EventReason = EventReason.ENTRY_IMMEDIATE,
    ) -> bool:
        """검증된 진입 파라미터로 반사실 포지션 오픈(IMMEDIATE·PULLBACK_LIMIT 체결 공유): Position 빌드 →
        FILL+ENTRY_SNAPSHOT emit → book 등록 → D7 persist. ``entry_price`` = 실 체결가(IMMEDIATE=slipped 관측가,
        resting PULLBACK_LIMIT touch=앵커, 놓일 때부터 marketable 이던 사다리 leg=관측가 — DK-18 S1②).
        high_water/low_water 도 이 체결가로 시딩되므로 MFE 는 실제 프린트만 반영한다. per_share_risk 는
        **체결가 기준 재계산**(entry_price - stop·Position 계약·order_loop
        _build_position_on_fill 동형: slippage 가 R 분모에 반영). 호출부가 entry_price>stop>0·qty>=1·cap·dedup 보장."""
        sym = str(prov["symbol"])
        per_share_risk = entry_price - stop  # Position 계약: == entry - stop(slipped fill 기준 재계산)
        # P1(flow/13 S00): primary playbook → strategy_id 스탬프(P4 전략별 관리 조인 키). 미등록/부재=None.
        _playbooks = cast("list[object]", prov.get("allowed_playbooks") or [])
        # F2(§9.2): 동결된 sleeve-aware primary 우선 — 부재(구 레코드·D7 복원)면 [0] fallback(하위호환).
        _primary = prov.get("primary_playbook") or (str(_playbooks[0]) if _playbooks else None)
        _strat = resolve_strategy(str(_primary)) if _primary else None
        if _strat is None:
            # shadow book 불변식(0순위·2026-07-03): strategy_id 부재 포지션은 anticipatory·
            # 전략별 manage 어느 관리 정책도 받지 못해 좀비화한다(스톱 미도달 시 무한 보유·gross/heat
            # 노출 영구 점유·setup_archetype 귀속 불가로 cohort 측정 배제).
            # → 등록 playbook 없는 후보는 반사실 진입하지 않는다(would_trigger 였어도 거부).
            log.info(
                "shadow_entry_reject_no_strategy",
                extra={"symbol": sym, "playbooks": [str(p) for p in _playbooks]},
            )
            return False
        _struct_lo = prov.get("structure_lo")  # S0D-D1: 선제 손절 기준 레벨(진입 동결·None=미적용)
        # M-2: 진입 시점 일봉 ATR 동결(Chandelier 트레일 앵커). finite>0 만 스탬프·그 외(None/비유한/<=0)=
        # None → chandelier 미평가(순수 fixed-R 트레일). Position.__post_init__ 이 재검(정직 no-op).
        _atr_raw = prov.get("daily_atr")
        _atr_at_entry = (
            float(_atr_raw)
            if isinstance(_atr_raw, (int, float)) and not isinstance(_atr_raw, bool)
            and math.isfinite(_atr_raw) and _atr_raw > 0
            else None
        )
        # T-2: 진입 시점 candidate scenario_target(진입 위 최근접 저항) 동결 → target-앵커 TP1 소비. finite>0 만
        # 스탬프(그 외 None=신고가 트레일 모드/부재 → r_multiple 폴백). prov 는 D7 왕복 dict 이라 방어적 isinstance
        # (atr_at_entry 동형). 방향(> entry) 검증은 tp1_target_price 소비 시점 가드(체결가 degenerate 정상).
        _tgt_raw = prov.get("scenario_target")
        _target_at_entry = (
            float(_tgt_raw)
            if isinstance(_tgt_raw, (int, float)) and not isinstance(_tgt_raw, bool)
            and math.isfinite(_tgt_raw) and _tgt_raw > 0
            else None
        )

        def _prov_level(key: str) -> float | None:
            raw = prov.get(key)
            if isinstance(raw, (int, float)) and not isinstance(raw, bool) and math.isfinite(raw) and raw > 0:
                return float(raw)
            return None

        _orb_lo_f = _prov_level("orb_low")
        _orb_hi_f = _prov_level("orb_high")
        try:
            from stockbot.strategies.strategy_spec import resolve_horizon

            pos = Position(
                run_id=self._run_id,
                symbol=sym,
                entry_price=entry_price,
                initial_stop=stop,
                per_share_risk=per_share_risk,
                qty_initial=qty,
                qty_open=qty,
                current_stop=stop,
                high_water_price=entry_price,
                low_water_price=entry_price,  # M-excursions: MAE running low init(진입가 = 첫 극값)
                state=PositionState.INITIAL_RISK,
                strategy_id=_strat.strategy_id,  # 불변식: _strat is not None(위 게이트가 None 진입 거부)
                structure_lo=float(_struct_lo) if isinstance(_struct_lo, (int, float)) else None,
                atr_at_entry=_atr_at_entry,  # M-2: Chandelier 트레일 앵커(진입 동결·None=미평가)
                target_at_entry=_target_at_entry,  # T-2: target-앵커 TP1 구조 목표가(진입 동결·None=r_multiple 폴백)
                style_at_entry=resolve_horizon(spec=_strat),
                # STR-16: 진입 거래일 각인(보유 상한 기준점). 체결 시각의 KR 거래일 — leg2·피라미딩은
                # replace 로 이 값을 보존하므로 최초 진입일이 그대로 남는다.
                entry_trading_date=market_trading_date("KR", now),
                orb_low=_orb_lo_f,  # P-RS-day-b: provenance ORB 동결
                orb_high=_orb_hi_f,
                originating_scenario_id=(
                    str(prov["originating_scenario_id"])
                    if prov.get("originating_scenario_id") is not None else None
                ),
                originating_scenario_revision=(
                    str(prov["originating_scenario_revision"])
                    if prov.get("originating_scenario_revision") is not None else None
                ),
                bar_revision=(
                    str(prov["bar_revision"]) if prov.get("bar_revision") is not None else None
                ),
            )
        except PositionError as exc:  # 계약 위반(이론상 위 가드가 차단) — 배치 보호 skip + 경고
            log.warning("shadow_entry_build_skip", extra={"symbol": sym, "error": repr(exc)})
            return False
        self._entry_seq += 1
        trade_id = f"{self._run_id}:{sym}:{self._entry_seq}"
        ts = now.isoformat()
        # 진입 FILL + ENTRY_SNAPSHOT(함께 1회). 반사실 체결가 = entry_price(IMMEDIATE 관측가 / LIMIT 앵커).
        self._emit_fill(
            "shadow_entry_fill", trade_id, qty, entry_price, ts, leg=entry_fill_leg,
            fill_fidelity=fill_fidelity, side=TradeSide.LONG,
            snapshot=snapshot, requested_qty=requested_qty,
            arrival_price=(
                float(_arrival_price_raw)
                if isinstance(_arrival_price_raw := prov.get("arrival_price"), (int, float))
                and not isinstance(_arrival_price_raw, bool)
                else None
            ),
            execution_condition=execution_condition, trigger_price=trigger_price,
            # STR-19 진입 사유(호출부가 경로를 안다 — 즉시/지정가/스타터/사다리 1차).
            reason_code=reason_code,
            reason_facts={
                "qty": qty, "price": entry_price, "stop": stop,
                "trigger": trigger_price,
            },
        )
        snap_ev = self._build_entry_snapshot(prov, pos, trade_id, ts)
        self._emit(
            TradeEvent(
                event_id=make_event_id("shadow_entry_snapshot", trade_id, None, qty, entry_price, ""),
                event_type=TradeEventType.ENTRY_SNAPSHOT,
                trade_id=trade_id,
                ts=ts,
                payload=snap_ev.to_dict(),
            )
        )
        # F2: (symbol, strategy_id) 복합키로 등록. _strat 은 위 게이트가 non-None 보장. plan/pending 체결
        # 경로도 같은 prov(primary_playbook)로 이 _open 을 타므로 동일 복합키 → 사다리 plan_key ∈ positions
        # 불변식(committed 이중계상 방지) 성립.
        self.positions[make_position_key(sym, _strat.strategy_id)] = ShadowPosition(
            position=pos,
            trade_id=trade_id,
            entry_decision_ts=ts,
            entry_arrival_price=snap_ev.entry_arrival_price_krw,
            initial_risk_per_share=snap_ev.initial_risk_per_share_krw,
            target_qty=snap_ev.target_qty,
        )
        self._persist()  # D7: 진입 즉시 durable(재시작/overnight 페어링)
        return True

    def _size(self, per_share_risk: float, *, risk_multiplier: float = 1.0) -> int:
        """nominal fixed-R: floor(budget x mult / per_share_risk). per_share_risk>0 보장(호출부 가드).
        risk_multiplier = graded conviction 배수(P2·sizer 경로의 risk_amount x mult 와 동형)."""
        if per_share_risk <= 0 or not math.isfinite(risk_multiplier) or risk_multiplier <= 0:
            return 0
        return int((self._risk_budget_krw * risk_multiplier) // per_share_risk)

    def _rotate_partition(self, now: datetime) -> None:
        """trade_events 파티션을 이 패스의 KST trading_date 로 회전(D4·order_loop bind 와 동형). 같은 날짜면
        no-op(within-day _seen 보존), 자정 롤 시에만 새 writer(닫힌 날짜=immutable·retention 안전). market_trading_date
        는 항상 YYYY-MM-DD → trade_events_filename fail-loud 미발화·I/O 0(순수 경로 스왑). 페어링은 reader span."""
        date = market_trading_date("KR", now)
        # P0-1: 일손실 게이트의 '오늘' 리셋 — trading date 가 바뀌면 realized_net_today 를 0 으로(회계 자체는
        # total/peak 에 보존). session_date 조건과 분리 비교(복원된 book 의 stale today-date 도 여기서 정정).
        if date != self._realized_today_date:
            self._realized_net_today_krw = 0.0
            self._realized_today_date = date
            self._session_anchor_equity_krw = None  # R3-s2 L1: 새 날 → 앵커 재동결(다음 게이트 평가 시)
            # STR-15: 일손실은 **그날만** 멈춘다(§8) — 날이 바뀌면 정지 상태도 해제하고 다음
            # 재산출이 새 날 기준으로 다시 판정한다(어제 breach 가 오늘 회수를 끌고 오지 않게).
            self._capital_halt_active.discard("daily_loss")
            self._clear_review_agenda("daily_loss")
            # STR-2: US 당일 실현 동결도 KR 거래일 축에서 푼다(다음 판독이 새 날 값을 동결).
            self._us_realized_today_usd_frozen = None
        if date == self._session_date:
            return
        self._session_date = date
        self._writer = TradeJournalWriter(self._log_dir, session_date=date)

    # ------------------------------------------------------------------ D7 durable book (영속·복원)
    @staticmethod
    def _serialize_position(pos: Position) -> dict[str, object]:
        return {
            "run_id": pos.run_id,
            "symbol": pos.symbol,
            "entry_price": pos.entry_price,
            "initial_stop": pos.initial_stop,
            "per_share_risk": pos.per_share_risk,
            "qty_initial": pos.qty_initial,
            "qty_open": pos.qty_open,
            "current_stop": pos.current_stop,
            "high_water_price": pos.high_water_price,
            # W6-S1b(M-excursions): 보유 중 최저가(MAE 산출축) — 대시보드 MAE 실소싱. 구 파일(부재) =
            # deserialize None 폴백(미추적·하위호환·position_store 동형). live position_store 와 파리티.
            "low_water_price": pos.low_water_price,
            "state": pos.state.value,
            "strategy_id": pos.strategy_id,  # P1: 전략별 관리 조인 키(D7 왕복 보존)
            "structure_lo": pos.structure_lo,  # S0D-D1: 선제 손절 기준 레벨(진입 동결 보존)
            # M-4 피라미딩 상태(D7 왕복 보존·구 파일 = 키 부재 → deserialize 폴백 0/None).
            "qty_added_total": pos.qty_added_total,
            "pyramid_count": pos.pyramid_count,
            "last_add_qty": pos.last_add_qty,
            "total_1r_frozen": pos.total_1r_frozen,
            "atr_at_entry": pos.atr_at_entry,  # M-2: 진입 시점 ATR 동결값(D7 왕복 보존·구 파일=None 폴백)
            "risk_cut_done": pos.risk_cut_done,  # M-9: 부분 손절 1회 한정 플래그(D7 왕복 보존·구 파일=False 폴백)
            "target_at_entry": pos.target_at_entry,  # T-2: 진입 시점 구조 목표가(D7 왕복 보존·구 파일=None 폴백)
            "style_at_entry": pos.style_at_entry,  # SWING/ACCUMULATE(지평 태그)
            # STR-16: 진입 거래일(보유 상한 기준점) — 재기동 후에도 보유 지평이 이어진다.
            "entry_trading_date": pos.entry_trading_date,
            "orb_low": pos.orb_low,  # P-RS-day-b
            "orb_high": pos.orb_high,
            "originating_scenario_id": pos.originating_scenario_id,
            "originating_scenario_revision": pos.originating_scenario_revision,
            "bar_revision": pos.bar_revision,
        }

    @staticmethod
    def _deserialize_position(d: dict[str, object]) -> Position:
        """저장된 dict → Position. Position.__post_init__ 이 계약 재검(파손값이면 raise → 호출부가 skip)."""
        return Position(
            run_id=str(d["run_id"]),
            symbol=str(d["symbol"]),
            entry_price=_as_float(d["entry_price"]),
            initial_stop=_as_float(d["initial_stop"]),
            per_share_risk=_as_float(d["per_share_risk"]),
            qty_initial=_as_int(d["qty_initial"]),
            qty_open=_as_int(d["qty_open"]),
            current_stop=_as_float(d["current_stop"]),
            high_water_price=_as_float(d["high_water_price"]),
            # W6-S1b(M-excursions): 구 파일 부재 = None(미추적 = MAE None honest·position_store 동형·하위호환).
            low_water_price=(
                _as_float(d["low_water_price"]) if d.get("low_water_price") is not None else None
            ),
            state=PositionState(str(d["state"])),
            strategy_id=(str(d["strategy_id"]) if d.get("strategy_id") is not None else None),
            structure_lo=(
                _as_float(d["structure_lo"]) if d.get("structure_lo") is not None else None
            ),
            # M-4 피라미딩 상태(구 파일 = 키 부재 → 0/None 폴백 = graceful·비피라미딩 포지션과 동일).
            qty_added_total=_as_int(d.get("qty_added_total") or 0),
            pyramid_count=_as_int(d.get("pyramid_count") or 0),
            last_add_qty=_as_int(d.get("last_add_qty") or 0),
            total_1r_frozen=(
                _as_float(d["total_1r_frozen"]) if d.get("total_1r_frozen") is not None else None
            ),
            # M-2 Chandelier 앵커 ATR(구 파일 = 키 부재 → None 폴백 = graceful·chandelier 미평가).
            atr_at_entry=(
                _as_float(d["atr_at_entry"]) if d.get("atr_at_entry") is not None else None
            ),
            # M-9 부분 손절 1회 한정 플래그(구 파일 = 키 부재 → False 폴백 = graceful·미실행).
            risk_cut_done=bool(d.get("risk_cut_done", False)),
            # T-2 target-앵커 TP1 구조 목표가(구 파일 = 키 부재 → None 폴백 = graceful·r_multiple 폴백).
            target_at_entry=(
                _as_float(d["target_at_entry"]) if d.get("target_at_entry") is not None else None
            ),
            style_at_entry=(
                str(d["style_at_entry"]) if d.get("style_at_entry") is not None else None
            ),
            # STR-16: 구 파일 = 키 부재 → None(미상·보유 상한 미발화. "오늘 진입" 강등 금지).
            entry_trading_date=(
                str(d["entry_trading_date"]) if d.get("entry_trading_date") is not None else None
            ),
            orb_low=(_as_float(d["orb_low"]) if d.get("orb_low") is not None else None),
            orb_high=(_as_float(d["orb_high"]) if d.get("orb_high") is not None else None),
            originating_scenario_id=(
                str(d["originating_scenario_id"])
                if d.get("originating_scenario_id") is not None else None
            ),
            originating_scenario_revision=(
                str(d["originating_scenario_revision"])
                if d.get("originating_scenario_revision") is not None else None
            ),
            bar_revision=(str(d["bar_revision"]) if d.get("bar_revision") is not None else None),
        )

    def _persist(self) -> None:
        """진행 중 book 을 counterfactual 파티션에 atomic 저장. fail-soft(저장 실패가 관찰/반사실을 죽이지 않음)."""
        # S8-H persist boundary: refused after cutover; a transient probe error retries once.
        from stockbot.shared.legacy_retirement import require_legacy_authority_for_protective_write
        require_legacy_authority_for_protective_write()
        try:
            # F2: JSON 키 = (symbol, strategy_id) 복합키(``make_position_key``·dict 키 그대로). version 2 =
            # 복합키 포맷 마커(구 version 1 = symbol-단독 키 — _restore 가 구분자 유무로 하위호환 복원).
            payload = {
                "version": 2,
                "positions": {
                    key: {
                        "position": self._serialize_position(sp.position),
                        "trade_id": sp.trade_id,
                        "entry_decision_ts": sp.entry_decision_ts,
                        "entry_arrival_price": sp.entry_arrival_price,
                        "initial_risk_per_share": sp.initial_risk_per_share,
                        "target_qty": sp.target_qty,
                        "closed_qty_sum": sp.closed_qty_sum,
                        "exit_notional_sum": sp.exit_notional_sum,
                        "exit_arrival_notional_sum": sp.exit_arrival_notional_sum,  # F1① exit arrival 누적(재시작 생존)
                        "staleness": sp.staleness,  # 2.6-② blind 카운터(재시작 생존)
                        "blind_since": sp.blind_since,  # F-7: 에피소드 시각(초 판정 축·재시작 생존)
                        "last_seen_price": sp.last_seen_price,
                        "max_data_age_sec_seen": sp.max_data_age_sec_seen,  # SH-2.4 신선도 running max(재시작 생존)
                        "exit_leg_seq": sp.exit_leg_seq,  # 2.6-⑤ 결정론 leg id 시퀀스
                        "anticipatory": sp.anticipatory.to_dict(),  # S0D-D1 선제손절 상태
                        # M-7: 관측 세션 집합(정렬 list — JSON·결정론). 복원 시 set 재구성.
                        "seen_trading_dates": sorted(sp.seen_trading_dates),
                        # M-6: 악재공시 pending 청산 마커(unpriced 발동분 — 재시작 생존, 다음 priced flush).
                        "news_exit_pending": (
                            list(sp.news_exit_pending) if sp.news_exit_pending is not None else None
                        ),
                        # 슬라이스 D: 마지막 사고과정(표시 전용·재시작 생존).
                        "last_forecast": sp.last_forecast,
                        "pending_exit": (
                            sp.pending_exit.to_dict() if sp.pending_exit is not None else None
                        ),
                    }
                    for key, sp in self.positions.items()
                },
                # 무장된(미체결) resting limit 도 영속 → 재시작/overnight 생존(체결되거나 stale-reap 될 때까지).
                "pending_limits": {
                    key: {
                        "symbol": pl.symbol,
                        "limit_price": pl.limit_price,
                        "stop": pl.stop,
                        "per_share_risk": pl.per_share_risk,
                        "qty": pl.qty,
                        "target_qty": pl.target_qty,
                        "filled_qty": pl.filled_qty,
                        "fill_leg_seq": pl.fill_leg_seq,
                        "submitted_at": pl.submitted_at,
                        "provenance": pl.provenance,
                    }
                    for key, pl in self.pending_limits.items()
                },
                # D3: 진행 중 사다리도 영속 → 재시작/overnight 왕복(미체결 leg·앞당김 추적 보존).
                "plans": {
                    key: {
                        "plan": sp_plan.plan.to_dict(),
                        "provenance": sp_plan.provenance,
                        "submitted_at": sp_plan.submitted_at,
                        "zone_hi": sp_plan.zone_hi,
                        "zone_lo": sp_plan.zone_lo,
                        "trade_id": sp_plan.trade_id,
                        "min_price_since_leg1": sp_plan.min_price_since_leg1,
                        "prev_price": sp_plan.prev_price,
                        "prev_up": sp_plan.prev_up,
                        "partial_filled_qty": {
                            str(k): v for k, v in sp_plan.partial_filled_qty.items()
                        },
                        "fill_seq_by_tranche": {
                            str(k): v for k, v in sp_plan.fill_seq_by_tranche.items()
                        },
                        # DK-18 S1②: 체결가 판정 플래그도 왕복(재기동 후 resting touch 판정 유지).
                        "seen_above_by_tranche": {
                            str(k): bool(v) for k, v in sp_plan.seen_above_by_tranche.items()
                        },
                    }
                    for key, sp_plan in self.plans.items()
                },
                # P0-1: 게이트 회계 영속(재시작 후에도 daily/DD 가 이어짐 — 없으면 재시작=한도 리셋 구멍).
                "equity": {
                    "realized_net_total_krw": self._realized_net_total_krw,
                    "realized_net_today_krw": self._realized_net_today_krw,
                    "realized_today_date": self._realized_today_date,
                    # STR-2: HWM 은 구성분 쌍으로 영속한다(KR KRW · US USD). 합계 하나만 남기면
                    # 관측 시점 환율이 굳어 환율 변동만으로 누적 DD 가 발화한다.
                    "peak_equity_krw": self._peak_equity_krw,
                    "peak_us_usd": self._peak_us_usd,
                    # R3-s2 L1: 같은 날 재시작 시 일손실 분모 유지(다음날은 _rotate_partition 이 None 리셋).
                    "session_anchor_equity_krw": self._session_anchor_equity_krw,
                    # STR-2: 이 KR 거래일의 US 당일 실현 동결값(재시작 후에도 같은 분자 유지).
                    "us_realized_today_usd_frozen": self._us_realized_today_usd_frozen,
                    # R1: would-have-halted 에피소드(측정·D7 영속 — 분포가 live 한도 캘리브레이션 원천).
                    "capital_halt_episodes": self.capital_halt_episodes,
                    # STR-15: 지금 breach 중인 kind. 재기동 직후 첫 재산출 전까지 일손실 정지 상태가
                    # 사라지면 그 창에서 resting BUY 가 체결된다(safety-audit S1-2 반례 B).
                    "capital_halt_active": sorted(self._capital_halt_active),
                    # STR-15: kill/일손실 미체결 진입 회수 마커.
                    "halt_cancel_episodes": self.halt_cancel_episodes,
                    # SH-7.3: 원장 기록 실패(누락 event 축). total 은 캡과 무관한 단조 총계.
                    "journal_emit_failures": self.journal_emit_failures,
                    "journal_emit_failure_total": self.journal_emit_failure_total,
                    "measurement_tracking_status": self.measurement_tracking_status,
                    "book_persist_failures": self.book_persist_failures,
                    "book_persist_failure_total": self.book_persist_failure_total,
                    # 이 payload가 성공하면 연속 실패는 해소된다. 실패하면 파일은 atomic하게 구본 유지하고
                    # except에서 인메모리 streak만 증가한다.
                    "book_persist_consecutive_failures": 0,
                    "restore_corruption_total": self.restore_corruption_total,
                },
            }
            write_json(self._book_path, payload)
            if self.book_persist_consecutive_failures:
                self._clear_degraded_sidecar()  # 정상 복구 → 다음 부팅이 degraded 를 승계하지 않게
            self.book_persist_consecutive_failures = 0
        except Exception as exc:  # 영속 실패는 반사실 흐름으로 새지 않게(다음 변형에서 재시도)
            self.book_persist_failure_total += 1
            self.book_persist_consecutive_failures += 1
            self.book_persist_failures.append({
                "error": repr(exc)[:300],
                "at": utc_now().isoformat(),
            })
            del self.book_persist_failures[:-200]
            log.warning(
                "shadow_book_persist_failed",
                extra={
                    "error": repr(exc),
                    "consecutive_failures": self.book_persist_consecutive_failures,
                },
            )
            self._write_degraded_sidecar()

    # ---------------------------------------------------------------- degraded sidecar (BLOCKER-1)
    # book 저장이 실패하면 book 자체에 streak 를 남길 수 없다(그 write 가 실패한 것). 그래서 구 코드는
    # 재시작 시 **마지막 정상 book 의 streak=0** 을 복원해 **"연속 3회 → 신규 진입 차단"이 프로세스
    # 생존 중에만 유효**했다(2026-07-20 Codex 재검수 BLOCKER-1). 별도 sidecar 에 best-effort 로 남겨
    # 재시작이 degraded 를 승계하게 한다. sidecar write 마저 실패하면(디스크 전면 장애) 로그만 —
    # 그 경우는 어차피 book 도 못 쓰므로 다음 몇 tick 안에 streak 가 다시 임계를 넘는다.
    def _still_persist_degraded(self) -> bool:
        """degraded 면 **저장을 재시도해 복구를 감지**한 뒤 최종 상태를 답한다(True = 여전히 차단).

        4차 검수 BLOCKER: 부팅 probe 1회 실패를 즉시 임계로 올리면서 **해소 경로가 없었다** —
        빈 장부에는 관리·청산발 자연 `_persist()` 가 없어, 일시적 write 실패(네트워크 FS 순간 오류)
        하나로 정상 봇이 재시작 전까지 무기한 오차단됐다. 차단을 판정하는 그 순간 실제로 저장을
        해 보면, 복구됐으면 `_persist()` 내부에서 streak=0 이 되어 차단이 자동 해제된다.
        degraded 일 때만 쓰기 때문에 정상 경로에는 추가 I/O 가 없다.
        """
        if self.book_persist_consecutive_failures < _PERSIST_DEGRADED_THRESHOLD:
            return False
        now = time.monotonic()
        if now - self._last_persist_recheck_mono < _PERSIST_RECHECK_MIN_INTERVAL_SEC:
            return True  # 최근에 재확인했고 여전히 degraded — write 증폭 방지(5차 검수)
        self._last_persist_recheck_mono = now
        self._persist()  # 복구 실측 — 성공하면 streak 0, 실패하면 streak 증가(계속 차단)
        return self.book_persist_consecutive_failures >= _PERSIST_DEGRADED_THRESHOLD

    def _degraded_sidecar_path(self) -> Path:
        return self._book_path.with_name("shadow_book.persist_degraded.json")

    def _write_degraded_sidecar(self) -> None:
        # S8-H persist boundary: refused after cutover; a transient probe error retries once.
        from stockbot.shared.legacy_retirement import require_legacy_authority_for_protective_write
        require_legacy_authority_for_protective_write()
        try:
            write_json(self._degraded_sidecar_path(), {
                "consecutive_failures": self.book_persist_consecutive_failures,
                "failure_total": self.book_persist_failure_total,
                "at": utc_now().isoformat(),
            })
        except Exception as exc:  # sidecar 실패는 관찰을 죽이지 않는다(로그만)
            log.warning("shadow_book_degraded_sidecar_failed", extra={"error": repr(exc)[:200]})

    def _clear_degraded_sidecar(self) -> None:
        """저장 정상 복구 → sidecar 를 streak=0 으로 **덮어쓴다**(삭제 아님).

        unlink 는 실패하면 낡은 streak 가 남아 **정상 부팅을 오차단**한다(3차 검수 HIGH). write 는
        book 저장이 방금 성공한 직후라 같은 디렉터리에서 성공할 개연이 높고, 실패해도 다음 성공에서
        다시 시도된다(streak>0 일 때만 승계하므로 0 갱신이 곧 해소)."""
        # S8-H persist boundary: refused after cutover; a transient probe error retries once.
        from stockbot.shared.legacy_retirement import require_legacy_authority_for_protective_write
        require_legacy_authority_for_protective_write()
        try:
            write_json(self._degraded_sidecar_path(), {
                "consecutive_failures": 0,
                "failure_total": self.book_persist_failure_total,
                "at": utc_now().isoformat(),
            })
        except Exception as exc:
            log.warning("shadow_book_degraded_sidecar_clear_failed", extra={"error": repr(exc)[:200]})

    def _restore_degraded_sidecar(self) -> None:
        """부팅 시 sidecar 를 읽어 저장장애 streak 를 승계(없으면 무동작·손상이면 보수적으로 무시)."""
        try:
            raw = read_json_or_none(self._degraded_sidecar_path())
        except JSON_STATE_READ_ERRORS:
            return
        if not isinstance(raw, dict):
            return
        streak = raw.get("consecutive_failures")
        if isinstance(streak, int) and not isinstance(streak, bool) and streak > 0:
            self.book_persist_consecutive_failures = streak
            log.critical(
                "shadow_book_persist_degraded_restored",
                extra={"consecutive_failures": streak, "at": raw.get("at")},
            )

    def _preserve_corrupt_book(self, *, error: str) -> None:
        """손상 원본을 timestamp sibling으로 보존한 뒤 빈 BROKEN book을 표면용으로 기록한다."""
        stamp = utc_now().strftime("%Y%m%dT%H%M%S%fZ")
        backup = self._book_path.with_name(f"shadow_book.corrupt-{stamp}.json")
        try:
            shutil.copy2(self._book_path, backup)
        except OSError as exc:
            # 백업 실패해도 **손상 사실은 사라지지 않는다** — BROKEN 을 먼저 확정하고 나간다
            # (2026-07-20 Codex 재검수 BLOCKER-3). 구 코드는 여기서 조기 return 해 아래 BROKEN 지정에
            # 도달하지 못했고, 객체 기본값이 TRACKED 라 **손상 원본 백업까지 실패하면 빈 장부가
            # "정상 추적 중"으로 남았다**(fail-safe 방향이 반대). 백업 실패는 권한/디스크 문제라
            # 오히려 더 나쁜 상황이므로 상태는 반드시 BROKEN 이어야 한다.
            self.measurement_tracking_status = "BROKEN"
            log.critical(
                "shadow_book_restore_corrupt_backup_failed",
                extra={"error": error, "backup_error": repr(exc)},
            )
            return
        self.measurement_tracking_status = "BROKEN"
        self.restore_corruption_total = len(list(self._book_path.parent.glob("shadow_book.corrupt-*.json")))
        log.critical(
            "shadow_book_restore_corrupt",
            extra={"error": error, "backup": str(backup)},
        )
        self._persist()

    def _restore(self) -> None:
        """boot 시 영속된 book 복원(swing/재시작 cross-run 페어링). 파일 부재/손상=빈 book(honest·fail-soft).

        복원 포지션은 **저장된 trade_id(이전 run)** 를 유지 → 새 run 에서 청산하면 TRADE_CLOSED 가 그 trade_id
        로 emit → ``build_closed_trades`` 가 ENTRY(이전 run)와 페어링 → CLOSED → cohort 편입(orphan 차단).
        per-position try: 한 종목 파손이 나머지 복원을 막지 않음(원칙 A·honest skip + 경고).
        """
        try:
            raw = read_json_or_none(self._book_path)  # 부재→None
        except JSON_STATE_READ_ERRORS as exc:
            # 손상 JSON 이 던질 수 있는 **전체 집합**(atomic_json SSOT: OSError·ValueError·TypeError·
            # RecursionError). 구 코드는 (ValueError, OSError) 만 잡아 깊게 중첩된 JSON 의
            # RecursionError 가 **escape → ShadowBook 생성 자체가 실패 → observe 부팅 붕괴**했다
            # (2026-07-20 Codex 재검수 BLOCKER-2, 메모리 재현 확인). kill_switch 가 과거 같은 좁은
            # catch 로 낸 사고와 동형이라 그때 만든 SSOT 를 그대로 재사용한다(리터럴 재선언 금지).
            self._preserve_corrupt_book(error=repr(exc))
            return
        if raw is None:
            # ⚠️ read_json_or_none 은 **파일 부재**와 **파일 존재 + 내용이 json `null`** 을 둘 다 None
            # 으로 뭉갠다(FileNotFoundError 만 걸러냄) → None 을 곧장 콜드스타트로 보면 디스크의 `null`
            # 이 경고 없이 포지션을 증발시킨다(적대검수 T4 실증 repro). 공유 primitive 의 계약은
            # 건드리지 않고(다른 소비자 파급) 여기서 **파일 존재로** 두 경우를 가른다.
            if self._book_path.exists():
                log.critical("shadow_book_restore_not_a_dict", extra={"raw_type": "null"})
                self._preserve_corrupt_book(error="not_a_dict:null")
            return  # 파일 부재 = 콜드 스타트(정상 — 경고 대상 아님)
        if not isinstance(raw, dict):
            # 무로그 return 금지: 파일은 있는데 dict 가 아니면(부분 write·잘못된 writer·타입 뒤바뀜)
            # 포지션 전체가 조용히 빈 상태로 부팅된다 = 장중 재시작 시 보유 포지션 통째 증발인데
            # 아무 흔적이 없었다. 손상 JSON 경로(위)와 동일하게 정직 경고를 남긴다.
            log.critical(
                "shadow_book_restore_not_a_dict", extra={"raw_type": type(raw).__name__}
            )
            self._preserve_corrupt_book(error=f"not_a_dict:{type(raw).__name__}")
            return
        version = raw.get("version")
        if not isinstance(version, int) or isinstance(version, bool) or version not in (1, 2):
            self._preserve_corrupt_book(error=f"unsupported_version:{version!r}")
            return
        # Top-level containers and their rows form one state transaction.  A malformed row cannot
        # be skipped independently: that silently changes exposure while preserving a TRACKED
        # equity block, and the constructor's write probe would then make the loss permanent.
        for section_name in ("positions", "pending_limits", "plans"):
            section = raw.get(section_name, {})
            if not isinstance(section, dict):
                self._preserve_corrupt_book(
                    error=f"invalid_section:{section_name}:{type(section).__name__}"
                )
                return
            bad_key = next((key for key in section if not isinstance(key, str)), None)
            if bad_key is not None:
                self._preserve_corrupt_book(
                    error=f"invalid_row_key:{section_name}:{bad_key!r}"
                )
                return
            bad_row = next((key for key, rec in section.items() if not isinstance(rec, dict)), None)
            if bad_row is not None:
                self._preserve_corrupt_book(error=f"invalid_row:{section_name}:{bad_row}")
                return
        _restore_errors: list[str] = []
        # R4-a 검수 S2: evict 는 복원 도중 실행하지 않고 수집만 — 전체 복원 완료 후 일괄(하단 참조).
        _evict_queue: list[tuple[str, ShadowPosition, float]] = []
        positions = raw.get("positions")
        if isinstance(positions, dict):
            for sym, rec in positions.items():
                try:
                    if not isinstance(rec, dict):
                        continue
                    pos = self._deserialize_position(rec["position"])
                    _lsp = rec.get("last_seen_price")
                    if pos.strategy_id is None:
                        # R4-orphan(2026-07-03): 진입 불변식 이전에 stamp 된 레거시/관리불가 포지션(strategy_id
                        # 부재) evict — 복원하면 관리 정책 부재로 좀비화하며 gross/heat 노출만 점유한다.
                        # 과거엔 book 에서만 빼(TRADE_CLOSED 미emit) 이전 run
                        # 의 ENTRY 만 남은 orphan(build_closed_trades 영구 OPEN·대시보드 빈칸)이 됐다 → 이제
                        # 강제 청산 한 종류로 보고 EXIT_SIGNAL+exit FILL+TRADE_CLOSED(EVICTED_NO_STRATEGY)를
                        # emit(orphan 이 오픈 목록에서 빠지고 감사 추적도 이벤트로 남는다). 사유는 alpha-excluded
                        # (ALPHA_EXCLUDED_EXIT_REASONS)라 전략 부재 leg 의 손익이 cohort net-R 을 오염 안 함.
                        _evict_lsp = float(_lsp) if _lsp is not None else None
                        # 체결가 = 복원 시점 가용 최선 관측가(last_seen_price)·부재 시 진입가(날조 금지·source 명기).
                        _evict_price = _evict_lsp if _evict_lsp is not None else pos.entry_price
                        _evict_source = "last_seen_price" if _evict_lsp is not None else "entry_price"
                        _evict_sp = ShadowPosition(
                            position=pos,
                            trade_id=str(rec["trade_id"]),
                            entry_decision_ts=str(rec["entry_decision_ts"]),
                            entry_arrival_price=_restore_opt_float(rec.get("entry_arrival_price")),
                            initial_risk_per_share=_restore_opt_float(
                                rec.get("initial_risk_per_share")
                            ),
                            target_qty=(
                                int(rec["target_qty"]) if rec.get("target_qty") is not None else None
                            ),
                            closed_qty_sum=int(rec.get("closed_qty_sum", 0)),
                            exit_notional_sum=float(rec.get("exit_notional_sum", 0.0)),
                            # F1① 구 파일(키 부재) → 0.0 → 이후 leg 부터 재축적(부분 누락 vwap 게이트=_build_closed_outcome).
                            exit_arrival_notional_sum=float(rec.get("exit_arrival_notional_sum", 0.0)),
                            staleness=int(rec.get("staleness", 0)),
                            blind_since=rec.get("blind_since"),
                            last_seen_price=_evict_lsp,
                            max_data_age_sec_seen=_restore_opt_float(rec.get("max_data_age_sec_seen")),  # SH-2.4
                            exit_leg_seq=int(rec.get("exit_leg_seq", 0)),
                            anticipatory=AnticipatoryState.from_dict(rec.get("anticipatory")),
                        )
                        log.warning(
                            "shadow_book_restore_evict_no_strategy",
                            extra={
                                "symbol": str(sym),
                                "trade_id": _evict_sp.trade_id,
                                "entry_price": pos.entry_price,
                                "qty_open": pos.qty_open,
                                "exit_price": _evict_price,
                                "exit_price_source": _evict_source,  # last_seen_price | entry_price
                            },
                        )
                        # R4-a 검수 S2 정정: 여기(복원 도중)서 _force_full_exit 을 실행하면
                        # ①_accrue_realized 가 아래 equity 복원의 무조건 대입에 덮여 게이트 회계가
                        # 소실되고(재현: 저널 net -23,269 vs 게이트 0.0) ②그 내부 _persist 가
                        # pending/plans/equity 미복원 상태의 부분 book 을 디스크에 써 crash 창을
                        # 만든다 → 수집만 하고 _restore 말미에 일괄 실행.
                        _evict_queue.append((str(sym), _evict_sp, _evict_price))
                        continue
                    # F2 하위호환: 복합키를 **복원된 position(symbol, strategy_id)에서 재구성** — JSON 키가
                    # 신 복합키(version 2)이든 구 symbol-단독 키(version 1)이든 무손실 복원(strategy_id 는
                    # position 필드에 이미 각인, strategy None 은 위 evict). 이로써 구 book 이 신 키잉으로 무손실 승계.
                    _pos_key = make_position_key(pos.symbol, pos.strategy_id)
                    if _pos_key in self.positions:
                        raise ValueError(f"duplicate position identity {_pos_key!r}")
                    self.positions[_pos_key] = ShadowPosition(
                        position=pos,
                        trade_id=str(rec["trade_id"]),
                        entry_decision_ts=str(rec["entry_decision_ts"]),
                        entry_arrival_price=_restore_opt_float(rec.get("entry_arrival_price")),
                        initial_risk_per_share=(
                            _restore_opt_float(rec.get("initial_risk_per_share"))
                            or pos.per_share_risk
                        ),
                        target_qty=(
                            int(rec["target_qty"])
                            if rec.get("target_qty") is not None else pos.qty_initial
                        ),
                        closed_qty_sum=int(rec.get("closed_qty_sum", 0)),
                        exit_notional_sum=float(rec.get("exit_notional_sum", 0.0)),
                        # F1① 구 파일(키 부재) → 0.0 → 이후 leg 부터 재축적(부분 누락 vwap 게이트=_build_closed_outcome).
                        exit_arrival_notional_sum=float(rec.get("exit_arrival_notional_sum", 0.0)),
                        staleness=int(rec.get("staleness", 0)),
                        blind_since=rec.get("blind_since"),
                        last_seen_price=float(_lsp) if _lsp is not None else None,
                        max_data_age_sec_seen=_restore_opt_float(rec.get("max_data_age_sec_seen")),  # SH-2.4
                        exit_leg_seq=int(rec.get("exit_leg_seq", 0)),
                        anticipatory=AnticipatoryState.from_dict(rec.get("anticipatory")),  # D1
                        # M-7: 관측 세션 집합 복원. 구 book(키 부재)=빈 set(재축적). list → set(str) 강제.
                        seen_trading_dates={
                            str(_d) for _d in rec.get("seen_trading_dates", [])
                        },
                        # M-6: 악재공시 pending 청산 마커 복원(재시작 생존). 구 book(키 부재)=None.
                        news_exit_pending=(
                            tuple(str(_c) for _c in rec["news_exit_pending"])
                            if isinstance(rec.get("news_exit_pending"), list)
                            else None
                        ),
                        # 슬라이스 D: 마지막 사고과정 복원(표시 전용·dict 아니면 None honest).
                        last_forecast=(
                            rec["last_forecast"]
                            if isinstance(rec.get("last_forecast"), dict) else None
                        ),
                        pending_exit=PendingExit.from_dict(rec.get("pending_exit")),
                    )
                except (KeyError, ValueError, TypeError, PositionError) as exc:
                    _restore_errors.append(f"position:{sym}:{exc!r}")
                    log.warning(
                        "shadow_book_restore_skip", extra={"symbol": sym, "error": repr(exc)}
                    )
        # 무장된 resting limit 복원(재시작/overnight). 다음 priced 패스의 consider_pending 이 stale-reap(어제
        # 무장분=elapsed 큼) 또는 풀백 체결로 처리. provenance 는 dict 그대로(직렬화 plain). per-symbol skip.
        pending = raw.get("pending_limits")
        if isinstance(pending, dict):
            for sym, rec in pending.items():
                try:
                    if not isinstance(rec, dict):
                        continue
                    prov = rec["provenance"]
                    if not isinstance(prov, dict):
                        raise TypeError("pending provenance must be an object")
                    _pl_sym = str(rec["symbol"])
                    # F2 하위호환: pending 복합키는 provenance 의 동결 primary_playbook 에서 strategy_id
                    # 재구성(ARM 경로가 이 값으로 키잉했던 것과 동형). strategy None(구 오염) = honest skip
                    # (좀비 pending 이 복합키 없이 슬롯 점유하는 것 차단 — ARM 게이트 동형).
                    _pl_key = _restore_composite_key(_pl_sym, prov)
                    if _pl_key is None:
                        raise ValueError(f"pending strategy identity missing for {_pl_sym}")
                    if _pl_key in self.pending_limits:
                        raise ValueError(f"duplicate pending identity {_pl_key!r}")
                    _pl_qty: int = int(rec["qty"])
                    self.pending_limits[_pl_key] = PendingLimit(
                        symbol=_pl_sym,
                        limit_price=float(rec["limit_price"]),
                        stop=float(rec["stop"]),
                        per_share_risk=float(rec["per_share_risk"]),
                        qty=_pl_qty,
                        # mypy dict.get(key, default) with an Any-typed default resolves to
                        # `_VT | None` (typeshed overload quirk) — a pre-typed local avoids it.
                        target_qty=int(rec.get("target_qty", _pl_qty)),
                        filled_qty=int(rec.get("filled_qty", 0)),
                        fill_leg_seq=int(rec.get("fill_leg_seq", 0)),
                        submitted_at=str(rec["submitted_at"]),
                        provenance=dict(prov),
                    )
                except (KeyError, ValueError, TypeError) as exc:
                    _restore_errors.append(f"pending:{sym}:{exc!r}")
                    log.warning(
                        "shadow_book_restore_pending_skip",
                        extra={"symbol": sym, "error": repr(exc)},
                    )
        # D3: 진행 중 사다리 복원(재시작/overnight). TranchePlan.from_dict 이 계약 재검(파손값 → raise →
        # skip). 다음 priced 패스의 consider_plan 이 미체결 leg 를 stale-reap/체결/앞당김으로 처리. 구 book
        # 파일엔 plans 섹션 부재(하위호환·skip). per-symbol skip.
        plans = raw.get("plans")
        if isinstance(plans, dict):
            for sym, rec in plans.items():
                try:
                    if not isinstance(rec, dict):
                        continue
                    prov = rec["provenance"]
                    if not isinstance(prov, dict):
                        raise TypeError("plan provenance must be an object")
                    _mp = rec.get("min_price_since_leg1")
                    _pp = rec.get("prev_price")
                    _tid = rec.get("trade_id")
                    _plan = TranchePlan.from_dict(rec["plan"])
                    # F2 하위호환: plan 복합키는 plan.symbol + provenance primary_playbook strategy_id 에서
                    # 재구성(_finalize_ladder_plan 이 키잉했던 것과 동형·leg1 체결 position 과 공유 키). strategy
                    # None(구 오염) = honest skip(좀비 사다리 차단).
                    _plan_key = _restore_composite_key(_plan.symbol, prov)
                    if _plan_key is None:
                        raise ValueError(f"plan strategy identity missing for {_plan.symbol}")
                    if _plan_key in self.plans:
                        raise ValueError(f"duplicate plan identity {_plan_key!r}")
                    self.plans[_plan_key] = ShadowPlan(
                        plan=_plan,
                        provenance=dict(prov),
                        submitted_at=str(rec["submitted_at"]),
                        zone_hi=float(rec["zone_hi"]),
                        zone_lo=float(rec["zone_lo"]),
                        trade_id=str(_tid) if _tid is not None else None,
                        min_price_since_leg1=float(_mp) if _mp is not None else None,
                        prev_price=float(_pp) if _pp is not None else None,
                        prev_up=bool(rec.get("prev_up", False)),
                        partial_filled_qty={
                            int(k): int(v)
                            for k, v in dict(rec.get("partial_filled_qty", {})).items()
                        },
                        fill_seq_by_tranche={
                            int(k): int(v)
                            for k, v in dict(rec.get("fill_seq_by_tranche", {})).items()
                        },
                        # DK-18 S1②/F3: 구 book 은 이 키가 없다 -> {} 로 복원되고, 이는 전 leg
                        # **UNKNOWN**(판정 이력 없음)이라 ``honest_leg_fill`` 이 구 거동인 계획가
                        # 체결(LIMIT_TOUCH_ASSUMED)을 유지한다. 새 plan 은 등록 시 명시 False 가
                        # 각인돼 있으므로 이 왕복으로 False 가 UNKNOWN 으로 승격되지 않는다.
                        seen_above_by_tranche={
                            int(k): bool(v)
                            for k, v in dict(rec.get("seen_above_by_tranche", {})).items()
                        },
                    )
                except (KeyError, ValueError, TypeError, TranchePlanError) as exc:
                    _restore_errors.append(f"plan:{sym}:{exc!r}")
                    log.warning(
                        "shadow_book_restore_plan_skip",
                        extra={"symbol": sym, "error": repr(exc)},
                    )
        if _restore_errors:
            self.positions.clear()
            self.pending_limits.clear()
            self.plans.clear()
            self._preserve_corrupt_book(error="; ".join(_restore_errors)[:1000])
            return
        # P0-1: 게이트 회계 복원(구 book 파일엔 섹션 부재 → __init__ 초기값 유지 = 하위호환). today 카운터의
        # 날짜가 지났으면 다음 패스 _rotate_partition 이 리셋(여기서 선판정 안 함 — 시계는 now 만 신뢰).
        equity = raw.get("equity")
        if isinstance(equity, dict):
            try:
                _tot = float(equity.get("realized_net_total_krw", 0.0))
                _tod = float(equity.get("realized_net_today_krw", 0.0))
                _pk_raw = equity.get("peak_equity_krw")
                _pk = float(_pk_raw) if _pk_raw is not None else None
                _anchor_raw = equity.get("session_anchor_equity_krw")  # R3-s2 L1(구 book 부재=None)
                _anchor = float(_anchor_raw) if _anchor_raw is not None else None
                # 비유한(NaN/inf) 복원값 = 게이트 무음 무력화(비교 항상 False) → 기본값 유지 + 경고
                # (deep-review r1: shadow-equity-restore-nan 적출·fail-open 차단).
                if not (math.isfinite(_tot) and math.isfinite(_tod)) or (
                    _pk is not None and not math.isfinite(_pk)
                ) or (_anchor is not None and not math.isfinite(_anchor)):
                    raise ValueError(
                        f"non-finite equity fields tot={_tot!r} today={_tod!r} "
                        f"peak={_pk!r} anchor={_anchor!r}"
                    )
                self._realized_net_total_krw = _tot
                self._realized_net_today_krw = _tod
                _td = equity.get("realized_today_date")
                self._realized_today_date = str(_td) if _td is not None else None
                if _pk is not None:
                    self._peak_equity_krw = _pk
                # ── STR-2 승계 규약: KR 측 앵커·HWM 은 **버리지 않는다** ──────────────
                # ``peak_equity_krw``·``session_anchor_equity_krw`` 는 이 변경 전에도 "명목 +
                # KR 실현 + KR 미실현"이었고 지금은 같은 값이 **NAV 의 KR 구성분**으로 읽힌다 —
                # 정의가 바뀌지 않았으므로 승계가 정직하다(US 측은 자기 명목자본 100k USD 가
                # 사라져 기준이 바뀌었고, 그래서 그쪽만 ``_migrate_nav_basis`` 로 재시딩한다).
                # 승계 후 US 손익이 eq_now 에 더해지면 그만큼 DD 가 커지는데 그것은 **실제 손실**
                # 이지 기준 불일치가 아니다.
                # 새 필드 2종의 부재(= 구 book 파일) 시딩:
                #   · ``peak_us_usd``  → 0.0  : 그 peak 가 섰을 때 US 항이 없었다는 사실. peak
                #     재평가(``_peak_restated_krw``)는 0 x 환율 = 0 이라 구 거동과 동일하고,
                #     다음 관측에서 US 항이 들어오면 HWM 이 쌍으로 다시 선다.
                #   · ``us_realized_today_usd_frozen`` → None : 동결 **미확인**(0 이 아니다 —
                #     0 은 "오늘 US 실현 0"이라는 없는 사실이다). 그 KR 거래일 첫 판독이 동결한다.
                _pk_us = equity.get("peak_us_usd")
                self._peak_us_usd = (
                    float(_pk_us)
                    if isinstance(_pk_us, (int, float))
                    and not isinstance(_pk_us, bool)
                    and math.isfinite(float(_pk_us))
                    else 0.0
                )
                _us_tod = equity.get("us_realized_today_usd_frozen")
                self._us_realized_today_usd_frozen = (
                    float(_us_tod)
                    if isinstance(_us_tod, (int, float))
                    and not isinstance(_us_tod, bool)
                    and math.isfinite(float(_us_tod))
                    else None
                )
                self._session_anchor_equity_krw = _anchor
                # R1: would-have-halted 에피소드 복원(구 book 부재 = 빈 리스트·행 단위 방어).
                _eps = equity.get("capital_halt_episodes")
                if isinstance(_eps, list):
                    self.capital_halt_episodes = [e for e in _eps if isinstance(e, dict)][-200:]
                # STR-15: breach 중 kind 복원(구 book 부재 = 빈 집합·행 단위 방어).
                _cha = equity.get("capital_halt_active")
                if isinstance(_cha, list):
                    self._capital_halt_active = {k for k in _cha if isinstance(k, str)}
                # STR-15: kill/일손실 회수 마커 복원(구 book 부재 = 빈 리스트·행 단위 방어).
                _hc = equity.get("halt_cancel_episodes")
                if isinstance(_hc, list):
                    self.halt_cancel_episodes = [e for e in _hc if isinstance(e, dict)][-200:]
                # SH-7.3: 추적 필드의 존재/형태를 3분류. 구 book의 양쪽 부재는 UNKNOWN이며 0이 아니다.
                _has_samples = "journal_emit_failures" in equity
                _has_total = "journal_emit_failure_total" in equity
                _jef = equity.get("journal_emit_failures")
                _jt = equity.get("journal_emit_failure_total")
                _samples_valid = isinstance(_jef, list) and all(isinstance(e, dict) for e in _jef)
                _total_valid = (
                    isinstance(_jt, int) and not isinstance(_jt, bool) and _jt >= 0
                )
                if not _has_samples and not _has_total:
                    self.journal_emit_failure_total = None
                    self.measurement_tracking_status = "UNKNOWN"
                else:
                    self.journal_emit_failures = (
                        [e for e in _jef if isinstance(e, dict)][-200:]
                        if isinstance(_jef, list) else []
                    )
                    _floor = len(self.journal_emit_failures)
                    # `_total_valid` already proved `_jt` is a non-bool int (isinstance checks
                    # above); mypy can't carry that narrowing through the separately-stored flag.
                    self.journal_emit_failure_total = (
                        max(cast(int, _jt), _floor) if _total_valid else _floor
                    )
                    fields_valid = (
                        _has_samples and _has_total and _samples_valid and _total_valid
                        and cast(int, _jt) >= _floor
                    )
                    stored_status = equity.get("measurement_tracking_status")
                    # BROKEN은 손상 사실이므로 고정하지만, UNKNOWN은 구 book에 추적
                    # 필드가 없던 이행 상태다. 필드·단조 총계가 모두 유효한 신규
                    # boot에서는 TRACKED로 개통해야 한다(그렇지 않으면 영구 UNKNOWN).
                    if stored_status == "BROKEN":
                        self.measurement_tracking_status = stored_status
                    else:
                        self.measurement_tracking_status = "TRACKED" if fields_valid else "BROKEN"

                _bpf = equity.get("book_persist_failures")
                if isinstance(_bpf, list):
                    self.book_persist_failures = [e for e in _bpf if isinstance(e, dict)][-200:]
                _bp_total = equity.get("book_persist_failure_total")
                if isinstance(_bp_total, int) and not isinstance(_bp_total, bool) and _bp_total >= 0:
                    self.book_persist_failure_total = max(_bp_total, len(self.book_persist_failures))
                _bp_consecutive = equity.get("book_persist_consecutive_failures")
                if (
                    isinstance(_bp_consecutive, int)
                    and not isinstance(_bp_consecutive, bool)
                    and _bp_consecutive >= 0
                ):
                    self.book_persist_consecutive_failures = _bp_consecutive
                _corrupt_total = equity.get("restore_corruption_total")
                if (
                    isinstance(_corrupt_total, int)
                    and not isinstance(_corrupt_total, bool)
                    and _corrupt_total >= 0
                ):
                    self.restore_corruption_total = _corrupt_total
            except (ValueError, TypeError) as exc:
                self.positions.clear()
                self.pending_limits.clear()
                self.plans.clear()
                log.critical("shadow_book_restore_equity_corrupt", extra={"error": repr(exc)})
                self._preserve_corrupt_book(error=f"equity:{exc!r}")
                return
        else:
            # equity 블록 자체가 없거나 비-dict인 구 book은 계측 이전/손상 구간이다. TRACKED/0으로
            # 발명하면 다음 persist가 그 거짓 확정을 영속하므로 UNKNOWN을 유지한다.
            if "equity" in raw:
                self.positions.clear()
                self.pending_limits.clear()
                self.plans.clear()
                self._preserve_corrupt_book(
                    error=f"invalid_section:equity:{type(equity).__name__}"
                )
                return
            self.measurement_tracking_status = "UNKNOWN"
            self.journal_emit_failure_total = None
        # R4-a 검수 S2: evict 일괄 실행 — 전체 복원(positions·pending·plans·equity) 완료 후라
        # ①accrue 가 복원된 게이트 회계 위에 가산되고 ②_force_full_exit 내부 _persist 가 완전-복원
        # book 을 쓴다. F2: evict 대상은 strategy_id=None 이라 복합키 구성 불가 → **bare symbol 을 임시
        # 키**로 삽입하고 같은 키로 _force_full_exit(key=_ev_sym)·pop(book 잔존 0 불변식). 정상 포지션
        # 복합키와 네임스페이스 충돌 없음(evict 는 즉시 삽입·청산·pop 하는 자기완결 임시 키). now = boot
        # 시각(관측 tick 부재·trade_events writer 는 boot 날짜 파티션 바인딩). snapshot 부재 → slippage
        # flat(blind·강제 evict 는 라이브 호가 없음). finally 로 좀비 잔존 차단(emit 도중 예외가 나도
        # book 에 evict 대상이 남지 않게 = 만석 좀비 재발 방지).
        # SH-10 C2(safety 감사): 이 evict 는 "장외 체결 0" 불변식의 **유일한 의도된 예외**다 —
        # 부팅 시각 무관하게 legacy 고아(전략 미상) 포지션을 합성 체결로 정리한다(EVICTED_NO_STRATEGY
        # = ALPHA_EXCLUDED → 측정 무오염). 장외 재시작이면 장외 합성 체결이 원장에 남지만, 대상이
        # 복원 불가능한 고아뿐이라 허용한다(정상 포지션은 이 경로에 절대 오지 않는다).
        for _ev_sym, _ev_sp, _ev_price in _evict_queue:
            self.positions[_ev_sym] = _ev_sp
            try:
                self._force_full_exit(
                    _ev_sym, _ev_sp, exit_price=_ev_price,
                    reason=ExitReason.EVICTED_NO_STRATEGY, now=utc_now(),
                )
            finally:
                self.positions.pop(_ev_sym, None)

    # ------------------------------------------------------------------ 관리·청산
    def consider_manage(
        self, symbol: str, snapshot: PriceSnapshot, *, now: datetime
    ) -> None:
        """③-b symbol 어댑터: 이 symbol 의 유일 position 을 1틱 관리(단일 조회·테스트/단일 setup).
        공존 순회는 observe_loop 이 ``consider_manage_key`` 로 position_keys 를 돈다(V-3 숙제 해소)."""
        from stockbot.shared.legacy_retirement import require_legacy_authority
        require_legacy_authority()
        key = self._pos_key_for_symbol(symbol)
        if key is None:
            return
        self.consider_manage_key(key, snapshot, now=now)

    def consider_manage_key(
        self, key: str, snapshot: PriceSnapshot, *, now: datetime,
        rvol: float | None = None, rsi: float | None = None, regime_state: str | None = None,
        pattern_snapshot: object | None = None,
        live_swing_low: float | None = None,
        positive_catalyst_severity: float | None = None,
        sector_strength: float | None = None,
        news_velocity_surge: bool = False,
        news_catalyst_age_sec: float | None = None,
        interpretation_catalyst_severity: float | None = None,
        interpretation_add_caution: bool = False,
    ) -> None:
        """한 반사실 포지션(복합키)을 관측가로 1틱 관리·청산. order_loop 과 동일한 PositionManager.manage
        사용. ``key`` = positions 복합키(③-b 순회 축 — 공존 setup 각각 독립 관리·스톱 발화).

        order_loop 은 청산이 deferred(submit SELL → reconcile → ``_apply_exit_fills`` 가 qty 감소·realized)
        지만, 반사실엔 broker/OSM 가 없으므로 manage 결과를 **즉시 관측가로 체결**(``_manage_position`` 의
        stop/state/high 갱신 + ``_apply_exit_fills`` 의 qty 감소·realized 를 한 틱에). 실제도 market SELL 이
        초 단위로 관측가 근처 체결되므로 충실. **반사실 체결가 = 관측가**(``snapshot.price``·시뮬 broker 금지·
        DD-3): manage 의 ``exit_price``(tp_target/stop)는 트리거 레벨일 뿐, 실 체결은 관측가.

        emit(가산): stop 상향 시 STOP_MOVED · 청산(PARTIAL/FULL) 시 EXIT_SIGNAL + exit FILL · 완전청산 시
        TRADE_CLOSED + ClosedOutcome(gross·net/cost=D2). 완전청산 = ``new_qty_open <= 0`` (FULL_EXIT 또는
        PARTIAL 이 잔량을 비운 경우 둘 다 포착).

        SH-10 세션 게이트(2026-08-03 자정 오청산 실사고): 장이 완전히 닫힌 시간(주말·휴장일·야간)에는
        어떤 관리판정·체결·bars_held 집계도 하지 않고 즉시 반환한다. 닫힌 장에서 체결을 만들면
        실계좌가 절대 못 하는 거래를 날조한다(439960·332570 이 달력 자정마다 +1 되는 유령 거래일로
        TIME_STOP 오발화·자정 합성 체결). 게이트 배치의 정확한 사실: 프로덕션 호출자는
        _run_shadow_step(step 전체 조기 반환)이 유일하고, book 레벨 게이트는 **이 메서드에만** 있다
        (bars_held 집계·time_stop 의 유일 경로 = 사고 경로 최후 방어). 다른 consider_*(stale/eod/
        close_confirm/pending/plan/operator 등)는 호출자 게이트만 의지한다 — 새 호출자를 만들면
        관리 창 게이트를 함께 통과시켜라.
        """
        from stockbot.shared.legacy_retirement import require_legacy_authority
        require_legacy_authority()
        if not is_kr_manage_session(now, calendar=self._trading_calendar):
            return
        self._rotate_partition(now)  # D4: trade_events 를 이 패스의 KST trading_date 파티션으로 회전
        sp = self.positions.get(key)
        if sp is None:
            return  # 이번 패스 중 다른 경로가 이미 청산 — no-op
        symbol = _symbol_of(key)  # 측정 payload/로그용 bare symbol(측정 스키마 불변)
        pos = sp.position  # 적용 前 스냅샷(map_exit_reason 은 이 current/initial stop 으로 사유 분류)
        price = snapshot.price
        # M-excursions(2026-07-14): priced tick 의 running low 를 pos 에 반영(measurement-only — manage 판정
        # 무소비). manage 前 1회 갱신이라 청산 outcome[MAE]·계속관리[else replace 가 미지정 필드로 보존] 두
        # 분기가 같은 low_water 를 본다. non-finite 관측은 저가 오염 방지로 스킵(bars_held finite 게이트 동형).
        if snapshot.has_finite_price():
            pos = replace(
                pos,
                low_water_price=(price if pos.low_water_price is None
                                 else min(pos.low_water_price, price)),
            )
        # 2.6-② stale-protection: priced 틱 = blind 카운터 리셋 + 마지막 관측가 갱신(danger-zone 판정·flatten 가격).
        sp.staleness = 0
        sp.blind_since = None  # F-7: unpriced 에피소드 종료(경과가 이어붙지 않음)
        sp.last_seen_price = price
        # M-7 time-stop: 이 priced 관측의 KR trading_date 를 세션 집합에 add → bars_held = 완료 세션 수(진입일
        # =bar 0). SH-10: 위 세션 게이트 통과 후라 이 날짜는 항상 실제 개장 세션의 관측일이다(달력 자정·주말
        # 유령 거래일 가산 불가). non-finite 는 manage 가 어차피 HOLD 라 bars_held=None 전달
        # (compute_time_stop 이 REASON_NO_HOLDING_DATA HOLD). look-ahead-free: 과거·현재 관측만.
        bars_held: int | None = None
        if snapshot.has_finite_price():
            sp.seen_trading_dates.add(market_trading_date("KR", now))
            bars_held = len(sp.seen_trading_dates) - 1
        # STR-16 보유 상한 입력: **시장이 연 거래일** 수(bars_held = "봇이 실제로 본 세션"과 다른 축 —
        # 러너가 며칠 못 돌면 bars_held 는 멈추지만 지평은 계속 소모된다). 산식은 live 와 단일 소스
        # (``resolve_trading_days_held``). 진입 거래일 미스탬프·캘린더 미상 = None = 상한 미발화.
        trading_days_held = resolve_trading_days_held(
            pos.entry_trading_date, market_trading_date("KR", now)
        )
        # exit-forecast 축(caller-computed·decider 는 소비만·feed/IO 무접촉 red-line). vwap/day_high/day_low
        # 는 이 snapshot 에서 직접, rvol/rsi/regime_state 는 caller(observe_loop)가 주입. 전부 None 가능
        # (축 부재 → forecast 중립·byte-inert 폴백).
        # M-U6: thesis 채널 — anticipatory 직전 틱 streak 을 forecast 급감 입력으로(하드 청산 대체 아님).
        _ant_streak = sp.anticipatory.below_streak
        # A2: catalyst 채널 opt-out 게이트(caller-side) — 비활성 시 호재 severity 를 무시(None·byte-inert).
        _cat_sev = positive_catalyst_severity if self._catalyst_conviction_enabled else None
        # 슬라이스 C: velocity raw 사실도 같은 catalyst 채널 게이트(opt-out 시 무기여·byte-inert).
        _vel_surge = news_velocity_surge if self._catalyst_conviction_enabled else False
        _vel_age = news_catalyst_age_sec if self._catalyst_conviction_enabled else None
        _interp_sev = interpretation_catalyst_severity if self._catalyst_conviction_enabled else None
        # F-1/F-2(PLAN §6-1) — live(_manage_position)와 **동일 규칙**(F-7 파리티: 규칙이 갈리면 shadow
        # prior 가 live 를 예측 못 한다). shadow 는 축을 caller 가 이미 산출해 넘기므로 여기서 건너뛸
        # fetch 가 없다 → live 의 "선평가" 대신 data_ok 비대칭만 그대로 이식한다:
        #   · stale + 스톱 아래 -> 청산(fail-safe). manage 분기 2(data_ok)가 3(stop)보다 앞이라 그냥
        #     data_ok=False 로 두면 stale 일 때 스톱이 **안 나가는** 더 나쁜 상태가 된다.
        #   · stale + 스톱 위   -> data_unreliable_hold(묵은 가격으로 트레일 상향/불타기/TP 금지).
        # 상한 None(미배선) 또는 나이 미상(ts_iso 파싱 불가) -> 게이트 미발동(fail-open).
        # 클럭 = self._age_now_fn(기본 벽시계) — 틱 클럭 ``now`` 는 bars_held 전용(live 와 동일 규칙).
        _age_sec = snapshot.age_sec(self._age_now_fn())
        # SH-2.4: 관측된 스냅샷 나이의 running max(청산 시 ClosedOutcome.max_data_age_seconds 로 영속 →
        # stale 분포 측정). 나이 미상(ts 파싱 불가)은 갱신 안 함(날조 0). 상한(_max_snapshot_age_sec)
        # 배선 여부와 무관하게 관측한다 — 상한 off 여도 실제 신선도 분포는 기록돼야 보정 원천이 된다.
        if _age_sec is not None and math.isfinite(_age_sec):
            prev = sp.max_data_age_sec_seen
            sp.max_data_age_sec_seen = _age_sec if prev is None else max(prev, _age_sec)
        _stale = (
            self._max_snapshot_age_sec is not None
            and _age_sec is not None
            and _age_sec > self._max_snapshot_age_sec
        )
        _stop_hit_now = (
            pos.state is not PositionState.EXITED
            and math.isfinite(price)
            and price <= pos.current_stop
        )
        if sp.pending_exit is not None:
            # 체결 전 관측의 MAE/last_seen 은 보존하되 관리 결정을 재평가해 청산 수량·사유를 바꾸지 않는다.
            sp.position = pos
            if self._sell_exit_blocked(snapshot):
                self._emit_no_fill_attempt(
                    "shadow_exit_no_fill",
                    sp.trade_id,
                    snapshot=snapshot,
                    now=now,
                    requested_qty=sp.pending_exit.exit_qty,
                    execution_side="SELL",
                    execution_condition="LOWER_LIMIT_LOCK_NO_FILL",
                    fill_fidelity=(
                        FillFidelity.LOCKED
                        if snapshot.best_bid_qty is not None else FillFidelity.UNKNOWN_DEPTH
                    ),
                )
                self._persist()
                return
            self._execute_pending_exit(key, sp, snapshot=snapshot, now=now)
            return
        result = self._manager.manage(
            pos,
            ManageContext(
                last_price=price,
                data_ok=snapshot.has_finite_price() and (_stop_hit_now or not _stale),
                bars_held=bars_held,
                trading_days_held=trading_days_held,  # STR-16 보유 상한(거래일)
                rvol=rvol, rsi=rsi, regime_state=regime_state,
                vwap=snapshot.vwap, day_high=snapshot.day_high, day_low=snapshot.day_low,
                anticipatory_below_streak=_ant_streak,
                anticipatory_confirm_polls=self._anticipatory_params.confirm_polls,
                pattern_snapshot=pattern_snapshot,
                # P-RS-day-b: Position 동결 ORB + 분봉 swing(caller 주입)
                orb_low=pos.orb_low,
                orb_high=pos.orb_high,
                live_swing_low=live_swing_low,
                # A2: 이미 폴링된 DART 호재 severity(caller 재사용·decider fetch 0·opt-out 게이트 적용). None=무기여.
                positive_catalyst_severity=_cat_sev,
                # 슬라이스 A: 섹터 상대 RS 강도(caller 정규화·decider fetch 0). None=무기여·byte-inert.
                # catalyst 와 달리 enable 게이트 없음 — 크기 게이트는 w_sector(env), None=0 graceful(§2).
                sector_strength=sector_strength,
                # 슬라이스 C: 뉴스 velocity raw 사실(candidate 기운반·caller 추출). 매핑·join 은 decider.
                news_velocity_surge=_vel_surge,
                news_catalyst_age_sec=_vel_age,
                # D-1: LLM 해석 severity(caller 조회·같은 catalyst 게이트). None=무기여.
                interpretation_catalyst_severity=_interp_sev,
                # D-2: 불타기 veto 권고(decider _maybe_pyramid 소비·게이트 = ManageParams).
                interpretation_add_caution=interpretation_add_caution,
            ),
        )
        ts = now.isoformat()
        # 관리 판단 자체를 주문/체결과 독립된 가산 이벤트로 보존한다. 코어의 exact payload를 사용하며
        # shadow 표면에서 탈락 사유를 재구성하지 않는다. event identity는 코어 평가시각까지 포함해
        # 같은 거래의 서로 다른 HOLD 틱이 dedup으로 소실되지 않게 한다.
        self._emit(TradeEvent(
            event_id=make_event_id(
                "shadow_manage_decision", sp.trade_id, result.evaluated_at_utc,
                result.exit_qty, result.new_stop_loss,
                f"{result.action.value}:{result.reason}",
            ),
            event_type=TradeEventType.MANAGE_DECISION,
            trade_id=sp.trade_id,
            ts=result.evaluated_at_utc,
            payload={
                "symbol": symbol,
                "evaluated_at_utc": result.evaluated_at_utc,
                "decision": result.to_dict()["decision"],
                "priced": snapshot.has_finite_price(),
                "snapshot_age_sec": _age_sec,
            },
        ))
        # 슬라이스 D(표시 전용): 이 판정이 실소비한 forecast attribution 을 포지션에 스탬프(대시보드
        # reasoning trace 소스·재계산 0). trace 미산출(전 conviction off) = 기존 값 유지 안 함 — None
        # 으로 정직 갱신(stale 사고과정 표시 방지). 아래 분기들이 포지션을 청산해도 무해(레코드 소멸).
        sp.last_forecast = (
            {**result.forecast_trace, "at": ts} if result.forecast_trace is not None else None
        )

        # 0) M-4 피라미딩(add-to-winner). decider 가 ADD 를 제안하면 add leg 을 관측가로 체결 모델링 + Position
        #    replace(총-1R 고정 수학) + PYRAMID_ADD 이벤트. 진입 리스크 게이트(gross/heat/DD)를 add notional 에도
        #    적용(_entry_risk_gate_blocked·기존 진입 사이트와 동일 소스) — 캡 초과면 no-ADD(로그). ADD 는 EXIT/
        #    청산 경로와 배타(decider 가 stop/giveback/TP/trail 미발화 시에만 제안) → 여기서 처리 후 return.
        if result.action is PositionAction.ADD and result.add_qty >= 1:
            if self._entry_paused:
                # 운영자 pause = 증량(ADD) 보류(set_entry_paused 커버리지 ③) — 관리/청산 판정은 위에서
                # 이미 배타 처리됐으므로(EXIT 미발화 시에만 ADD 제안) 여기 보류는 노출 증가만 막는다.
                log.info("shadow_pyramid_add_paused", extra={"key": key, "add_qty": result.add_qty})
                self._persist()
                return
            self._apply_pyramid_add(
                key,
                result.add_qty,
                price=price,
                now=now,
                catalyst_severity=_cat_sev,
                snapshot=snapshot,
                # STR-19: decider 가 실제 소비한 MFE/무장 문턱을 그대로 원장으로(집행층 재계산 0).
                manage_reason_facts=result.reason_facts,
            )
            self._persist()
            return

        # 0c) P-RS 재시나리오: target/structure 상향 + 선택적 strategy 재매핑(재진입 0).
        if result.action is PositionAction.RESCENARIO:
            new_tgt = result.new_target_at_entry
            new_slo = result.new_structure_lo
            new_sid = result.new_strategy_id
            # raise-only 방어: 하향 제안은 무시(decider 가 이미 상향만 내지만 defense-in-depth).
            if new_tgt is not None and pos.target_at_entry is not None and new_tgt <= pos.target_at_entry:
                new_tgt = None
            if new_slo is not None and pos.structure_lo is not None and new_slo <= pos.structure_lo:
                new_slo = None
            if new_sid is not None and new_sid != pos.strategy_id:
                candidate_key = make_position_key(pos.symbol, new_sid)
                if candidate_key in self.positions and candidate_key != key:
                    new_sid = None  # identity collision → strategy 유지
            elif new_sid == pos.strategy_id:
                new_sid = None
            if new_tgt is None and new_slo is None and new_sid is None:
                pass  # fall through high_water path
            else:
                updated = replace(
                    pos,
                    current_stop=result.new_stop_loss,
                    high_water_price=result.new_high_water,
                    state=result.new_state,
                    target_at_entry=(
                        new_tgt if new_tgt is not None else pos.target_at_entry
                    ),
                    structure_lo=(
                        new_slo if new_slo is not None else pos.structure_lo
                    ),
                    strategy_id=(
                        new_sid if new_sid is not None else pos.strategy_id
                    ),
                )
                sp.position = updated
                new_key = (
                    make_position_key(updated.symbol, updated.strategy_id)
                    if updated.strategy_id is not None
                    else key
                )
                if new_key != key:
                    self.positions.pop(key, None)
                    self.positions[new_key] = sp
                    if key in self.plans:
                        self.plans[new_key] = self.plans.pop(key)
                    if key in self.pending_limits:
                        self.pending_limits[new_key] = self.pending_limits.pop(key)
                log.info(
                    "shadow_rescenario",
                    extra={
                        "symbol": symbol,
                        "reason": result.reason,
                        "new_target_at_entry": new_tgt,
                        "new_structure_lo": new_slo,
                        "new_strategy_id": new_sid,
                        "prev_target": pos.target_at_entry,
                        "prev_structure_lo": pos.structure_lo,
                        "prev_strategy_id": pos.strategy_id,
                    },
                )
                self._persist()
                return

        # 하한가 매수잔량 0(또는 하한가인데 잔량 미상)이면 MARKET SELL 체결을 발명하지 않는다.
        # 결정된 관리 전이는 durable pending 으로 남겨 재시작 뒤에도 동일 수량·사유로 재개한다.
        is_exit = result.action in (PositionAction.PARTIAL_EXIT, PositionAction.FULL_EXIT)
        if is_exit and result.exit_qty >= 1 and self._sell_exit_blocked(snapshot):
            self._emit_no_fill_attempt(
                "shadow_exit_no_fill",
                sp.trade_id,
                snapshot=snapshot,
                now=now,
                requested_qty=result.exit_qty,
                execution_side="SELL",
                execution_condition="LOWER_LIMIT_LOCK_NO_FILL",
                fill_fidelity=(
                    FillFidelity.LOCKED
                    if snapshot.best_bid_qty is not None else FillFidelity.UNKNOWN_DEPTH
                ),
            )
            pending_cls = map_exit_reason(
                result.reason, pos.current_stop, pos.initial_stop, position_state=pos.state,
                entry_price=pos.entry_price,  # W2-1: 평단 아래 스톱은 BREAKEVEN 라벨 자격 없음
            )
            sp.position = pos
            sp.pending_exit = PendingExit(
                reason=result.reason,
                exit_qty=result.exit_qty,
                new_stop_loss=result.new_stop_loss,
                new_qty_open=result.new_qty_open,
                new_high_water=result.new_high_water,
                new_state=result.new_state,
                first_blocked_price=price,
                created_at=ts,
                classified_exit_reason=(
                    pending_cls.exit_reason if pending_cls is not None else None
                ),
                classified_exit_tier=(pending_cls.exit_tier if pending_cls is not None else None),
            )
            self._persist()
            return

        actual_exit_qty = result.exit_qty
        exit_fill_fidelity: FillFidelity | None = None
        effective_new_qty_open = result.new_qty_open
        if is_exit and result.exit_qty >= 1:
            actual_exit_qty, exit_fill_fidelity = l1_executable_qty(
                snapshot, side="SELL", requested_qty=result.exit_qty,
            )
            if actual_exit_qty < result.exit_qty:
                pending_cls = map_exit_reason(
                    result.reason, pos.current_stop, pos.initial_stop, position_state=pos.state,
                    entry_price=pos.entry_price,  # W2-1: 평단 아래 스톱은 BREAKEVEN 라벨 자격 없음
                )
                sp.pending_exit = PendingExit(
                    reason=result.reason,
                    exit_qty=result.exit_qty - actual_exit_qty,
                    new_stop_loss=result.new_stop_loss,
                    new_qty_open=result.new_qty_open,
                    new_high_water=result.new_high_water,
                    new_state=result.new_state,
                    first_blocked_price=price,
                    created_at=ts,
                    classified_exit_reason=(
                        pending_cls.exit_reason if pending_cls is not None else None
                    ),
                    classified_exit_tier=(
                        pending_cls.exit_tier if pending_cls is not None else None
                    ),
                )
            if actual_exit_qty < 1:
                self._emit_no_fill_attempt(
                    "shadow_exit_no_fill",
                    sp.trade_id,
                    snapshot=snapshot,
                    now=now,
                    requested_qty=result.exit_qty,
                    execution_side="SELL",
                    execution_condition="L1_ZERO_NO_FILL",
                    fill_fidelity=exit_fill_fidelity or FillFidelity.UNKNOWN_DEPTH,
                )
                sp.position = pos
                self._persist()
                return
            effective_new_qty_open = pos.qty_open - actual_exit_qty

        # 1) STOP_MOVED: stop 이 실제로 올라간 경우(raise-only·new>prev). TRAIL/TIGHTEN_SL 이산/연속 상향 +
        #    PARTIAL_EXIT(TP1) breakeven 상향 포착. HOLD(new==prev)·stop_hit(상향 아님)은 자연 제외(sink 동형).
        if result.new_stop_loss > pos.current_stop:
            self._emit(
                TradeEvent(
                    event_id=make_event_id(
                        "shadow_stop_moved", sp.trade_id, None, None, result.new_stop_loss, ""
                    ),
                    event_type=TradeEventType.STOP_MOVED,
                    trade_id=sp.trade_id,
                    ts=ts,
                    payload={
                        "symbol": symbol,
                        "new_stop": result.new_stop_loss,
                        "prev_stop": pos.current_stop,
                        "action": result.action.value,
                        "reason": result.reason,
                        # STR-19: 스톱을 **왜** 올렸나(본전 무장·트레일·구조·TP 동반)를 코드로 각인.
                        **_reason_stamp(
                            manage_event_reason(result.reason), result.reason_facts
                        ),
                    },
                )
            )

        # 2) 청산(PARTIAL/FULL): EXIT_SIGNAL + 관측가 exit FILL + leg 누적.
        if is_exit and actual_exit_qty >= 1:
            # 반사실 청산 체결가 = 관측가(arrival)에 MARKET SELL slippage(불리·↓) + KR 호가 정렬(F1②·매도 내림).
            # apply_slippage=False 면 관측가 그대로(byte-identical). manage 의 exit_price(tp/stop)는 트리거 레벨일 뿐 —
            # 실 체결은 관측가. price(관측가) = exit arrival → 잔차(fill - arrival) 센서용 별도 누적.
            fill_price = self._broker.market_fill_price(
                price, Side.SELL, spread_bps=self._spread_bps(snapshot)
            )
            sp.exit_leg_seq += 1  # 2.6-⑤ 결정론 leg id(가격-독립 dedup·replay 안전)
            leg = sp.exit_leg_seq
            cls = map_exit_reason(
                result.reason, pos.current_stop, pos.initial_stop, position_state=pos.state,
                entry_price=pos.entry_price,  # W2-1: 평단 아래 스톱은 BREAKEVEN 라벨 자격 없음
            )
            if cls is not None:
                self._emit(
                    TradeEvent(
                        event_id=make_event_id(
                            "shadow_exit_signal", sp.trade_id, f"exit:{leg}", actual_exit_qty, None, "",
                        ),
                        event_type=TradeEventType.EXIT_SIGNAL,
                        trade_id=sp.trade_id,
                        ts=ts,
                        payload={
                            "symbol": symbol,
                            "exit_reason": cls.exit_reason.value,
                            "exit_tier": cls.exit_tier.value,
                            "exit_qty": actual_exit_qty,
                            "target_exit_qty": result.exit_qty,
                            "reason": result.reason,
                            **_reason_stamp(
                                exit_event_reason(cls.exit_reason, cls.exit_tier),
                                result.reason_facts,
                            ),
                        },
                    )
                )
            self._emit_fill(
                "shadow_exit_fill", sp.trade_id, actual_exit_qty, fill_price, ts, leg=leg,
                fill_fidelity=exit_fill_fidelity,
                snapshot=snapshot, requested_qty=result.exit_qty, arrival_price=price,
                execution_condition="MARKET_EXIT_OBSERVED", execution_side="SELL",
                reason_code=(
                    exit_event_reason(cls.exit_reason, cls.exit_tier) if cls is not None else None
                ),
                reason_facts={**dict(result.reason_facts), "qty": actual_exit_qty,
                              "price": fill_price},
            )
            sp.closed_qty_sum += actual_exit_qty
            sp.exit_notional_sum += fill_price * actual_exit_qty
            sp.exit_arrival_notional_sum += price * actual_exit_qty  # F1①: exit arrival(관측가) 누적(잔차 센서)

        # 3) 포지션 적용. 완전청산이면 TRADE_CLOSED + book 제거, 아니면 new_* 로 재구성(계속 관리).
        if effective_new_qty_open <= 0:
            cls = map_exit_reason(
                result.reason, pos.current_stop, pos.initial_stop, position_state=pos.state,
                entry_price=pos.entry_price,  # W2-1: 평단 아래 스톱은 BREAKEVEN 라벨 자격 없음
            )
            outcome = self._build_closed_outcome(
                pos, sp, now,
                exit_reason=cls.exit_reason if cls is not None else ExitReason.UNKNOWN_RECONCILED_EXIT,
                exit_tier=cls.exit_tier if cls is not None else ExitTier.NONE,
                reason_facts=result.reason_facts,  # STR-19: decider 가 실제 본 숫자(재계산 0)
            )
            self._accrue_realized(outcome)  # P0-1: 게이트 회계(daily/DD)에 net 반영
            self._emit(
                TradeEvent(
                    event_id=make_event_id(
                        "shadow_trade_closed", sp.trade_id, f"close:{sp.exit_leg_seq}",
                        sp.closed_qty_sum, None, "",
                    ),  # 2.6-⑤ 가격-독립·replay 시 같은 leg→같은 id→dedup. SH-10 E2: leg 포함 —
                    # void(CORRECTION) 후 재청산이 옛 id 를 재생성해 영구 OPEN 조립되는 충돌 차단
                    event_type=TradeEventType.TRADE_CLOSED,
                    trade_id=sp.trade_id,
                    ts=ts,
                    payload=outcome.to_dict(),
                )
            )
            del self.positions[key]
            self.pending_limits.pop(key, None)
            self.plans.pop(key, None)
        else:
            # M-9 부분 손절(partial_risk_cut) 1회 한정: 축소 leg 체결 후 risk_cut_done=True 로 재구성 →
            # 다음 틱부터 이 포지션은 재발동 안 함(집행층 책임). 다른 reason 은 risk_cut_done 보존(불변).
            sp.position = replace(
                pos,
                current_stop=result.new_stop_loss,
                qty_open=effective_new_qty_open,
                high_water_price=result.new_high_water,
                state=(pos.state if sp.pending_exit is not None else result.new_state),
                risk_cut_done=(pos.risk_cut_done or result.reason == "partial_risk_cut"),
            )
        self._persist()  # D7: 관리 후 durable(stop/high_water/qty 갱신·완전청산 제거 반영)

    @staticmethod
    def _buy_entry_blocked(snapshot: PriceSnapshot) -> bool:
        """상한가 MARKET/LIMIT BUY가 공급 부재로 체결 불가능한지 판정한다."""
        state = classify_price_limit_state(snapshot)
        if state is PriceLimitState.UPPER_LOCK:
            return True
        upper = snapshot.session_upper_limit
        return (
            state is PriceLimitState.UNKNOWN
            and upper is not None
            and math.isfinite(upper)
            and upper > 0
            and math.isclose(snapshot.price, upper, rel_tol=0.0, abs_tol=1e-9)
        )

    @staticmethod
    def _sell_exit_blocked(snapshot: PriceSnapshot) -> bool:
        """하한가 MARKET SELL 비체결을 판정한다.

        밴드 자체가 없는 legacy/provider snapshot 은 기존 동작을 유지한다. 다만 유효한 하한가가 있고
        현재가가 정확히 하한가라면 bid 잔량이 0 이하이거나 미상인 경우 모두 체결을 주장하지 않는다.
        """
        state = classify_price_limit_state(snapshot)
        if state is PriceLimitState.LOWER_LOCK:
            return True
        lower = snapshot.session_lower_limit
        return (
            state is PriceLimitState.UNKNOWN
            and lower is not None
            and math.isfinite(lower)
            and lower > 0
            and math.isclose(snapshot.price, lower, rel_tol=0.0, abs_tol=1e-9)
        )

    def _execute_pending_exit(
        self,
        key: str,
        sp: ShadowPosition,
        *,
        snapshot: PriceSnapshot,
        now: datetime,
    ) -> None:
        pending = sp.pending_exit
        if pending is None:
            return
        pos = sp.position
        fill_qty, fidelity = l1_executable_qty(
            snapshot, side="SELL", requested_qty=pending.exit_qty,
        )
        if fill_qty < 1:
            self._emit_no_fill_attempt(
                "shadow_deferred_exit_no_fill",
                sp.trade_id,
                snapshot=snapshot,
                now=now,
                requested_qty=pending.exit_qty,
                execution_side="SELL",
                execution_condition="DEFERRED_L1_ZERO_NO_FILL",
                fill_fidelity=fidelity,
            )
            self._persist()
            return
        # SELL recovery 가격이 반등해도 최초 막힌 가격보다 유리한 체결을 소급 발명하지 않는다.
        arrival_price = min(pending.first_blocked_price, snapshot.price)
        fill_price = self._broker.market_fill_price(
            arrival_price, Side.SELL, spread_bps=self._spread_bps(snapshot)
        )
        sp.exit_leg_seq += 1
        leg = sp.exit_leg_seq
        mapped_cls = map_exit_reason(
            pending.reason, pos.current_stop, pos.initial_stop, position_state=pos.state,
            entry_price=pos.entry_price,  # W2-1: 평단 아래 스톱은 BREAKEVEN 라벨 자격 없음
        )
        exit_reason = (
            pending.classified_exit_reason
            if pending.classified_exit_reason is not None
            else (mapped_cls.exit_reason if mapped_cls is not None else None)
        )
        exit_tier = (
            pending.classified_exit_tier
            if pending.classified_exit_tier is not None
            else (mapped_cls.exit_tier if mapped_cls is not None else ExitTier.NONE)
        )
        ts = now.isoformat()
        if pending.new_stop_loss > pos.current_stop:
            self._emit(
                TradeEvent(
                    event_id=make_event_id(
                        "shadow_stop_moved", sp.trade_id, None, None, pending.new_stop_loss, ""
                    ),
                    event_type=TradeEventType.STOP_MOVED,
                    trade_id=sp.trade_id,
                    ts=ts,
                    payload={
                        **(pending.extra_signal_payload or {}),
                        "symbol": pos.symbol,
                        "new_stop": pending.new_stop_loss,
                        "prev_stop": pos.current_stop,
                        "action": (
                            PositionAction.FULL_EXIT.value
                            if pending.new_qty_open <= 0
                            else PositionAction.PARTIAL_EXIT.value
                        ),
                        "reason": pending.reason,
                        **_reason_stamp(manage_event_reason(pending.reason), None),
                    },
                )
            )
        if exit_reason is not None:
            self._emit(
                TradeEvent(
                    event_id=make_event_id(
                        "shadow_exit_signal", sp.trade_id, f"exit:{leg}", pending.exit_qty, None, ""
                    ),
                    event_type=TradeEventType.EXIT_SIGNAL,
                    trade_id=sp.trade_id,
                    ts=ts,
                    payload={
                        "symbol": pos.symbol,
                        "exit_reason": exit_reason.value,
                        "exit_tier": exit_tier.value,
                        "exit_qty": fill_qty,
                        "target_exit_qty": pending.exit_qty,
                        "reason": pending.reason,
                        "deferred_from": pending.created_at,
                        **_reason_stamp(exit_event_reason(exit_reason, exit_tier), None),
                    },
                )
            )
        self._emit_fill(
            "shadow_exit_fill", sp.trade_id, fill_qty, fill_price, ts, leg=leg,
            fill_fidelity=fidelity,
            snapshot=snapshot, requested_qty=pending.exit_qty, arrival_price=arrival_price,
            execution_condition="DEFERRED_MARKET_EXIT", execution_side="SELL",
            reason_code=exit_event_reason(exit_reason, exit_tier),
            reason_facts={"qty": fill_qty, "price": fill_price},
        )
        sp.closed_qty_sum += fill_qty
        sp.exit_notional_sum += fill_price * fill_qty
        sp.exit_arrival_notional_sum += arrival_price * fill_qty
        remaining = pending.exit_qty - fill_qty
        effective_open = pos.qty_open - fill_qty
        if remaining > 0:
            sp.position = replace(pos, qty_open=effective_open)
            sp.pending_exit = replace(pending, exit_qty=remaining)
            self._persist()
            return
        sp.pending_exit = None
        if pending.new_qty_open <= 0 or effective_open <= 0:
            outcome = self._build_closed_outcome(
                pos,
                sp,
                now,
                exit_reason=(
                    exit_reason if exit_reason is not None else ExitReason.UNKNOWN_RECONCILED_EXIT
                ),
                exit_tier=exit_tier,
            )
            self._accrue_realized(outcome)
            self._emit(
                TradeEvent(
                    event_id=make_event_id(
                        "shadow_trade_closed", sp.trade_id, f"close:{sp.exit_leg_seq}",
                        sp.closed_qty_sum, None, ""
                    ),  # SH-10 E2: leg 포함(void 후 재청산 id 충돌 차단·아래 close 사이트와 동형)
                    event_type=TradeEventType.TRADE_CLOSED,
                    trade_id=sp.trade_id,
                    ts=ts,
                    payload=outcome.to_dict(),
                )
            )
            del self.positions[key]
            self.pending_limits.pop(key, None)
            self.plans.pop(key, None)
        else:
            sp.position = replace(
                pos,
                current_stop=pending.new_stop_loss,
                qty_open=effective_open,
                high_water_price=pending.new_high_water,
                state=pending.new_state,
                risk_cut_done=(pos.risk_cut_done or pending.reason == "partial_risk_cut"),
            )
        self._persist()

    def consider_stale(self, symbol: str, *, now: datetime) -> None:
        """③-b symbol 어댑터: 이 symbol 의 유일 position 을 stale 처리(단일 조회·테스트/단일 setup).
        공존 순회는 observe_loop 이 ``consider_stale_key`` 로 position_keys 를 돈다."""
        from stockbot.shared.legacy_retirement import require_legacy_authority
        require_legacy_authority()
        key = self._pos_key_for_symbol(symbol)
        if key is None:
            return
        self.consider_stale_key(key, now=now)

    def consider_stale_key(self, key: str, *, now: datetime) -> None:
        """가격결손(blind) 포지션 1틱 처리(복합키) — order_loop ``_stale_protection`` 충실 미러
        (order_loop.py:1185). ``key`` = positions 복합키(③-b 순회 축 — 공존 setup 각각 독립 stale 판정).

        포지션이 이번 패스에 가격을 못 받았다(blind). 연속 blind 카운트(staleness++). ``stale_ticks`` 이상 지속
        ∧ 마지막 관측가가 **danger zone**(stop < last <= stop + proximity_r * R)이면 선제 flatten(market SELL 거울·
        마지막 관측가에 slippage 차감 청산·DATA_STALE_FORCED_EXIT). 이로써 영구 OPEN(포지션이 닫힘) + gross/heat
        노출 누수가 해소되고, 청산 trade 가 trade_events 에 **기록**된다(build_closed_trades·대시보드 P&L 에 보임).
        ⚠️ 단 DATA_STALE_FORCED_EXIT ∈ ALPHA_EXCLUDED_EXIT_REASONS → **alpha 엣지 cohort 에서는 제외**된다
        (data-gap 강제청산은 strategy alpha 가 아님 — order_loop 동형·정직). danger zone 밖(stop 에서 멀거나 last
        부재)은 held(order_loop 도 alert-only·강제청산 안 함) — far-from-stop blind 의 영구 OPEN 은 order_loop 과 동일.

        priced 틱이 오면 consider_manage 가 staleness=0·last_seen_price 갱신(여기 카운터는 리셋됨)."""
        from stockbot.shared.legacy_retirement import require_legacy_authority
        require_legacy_authority()
        sp = self.positions.get(key)
        if sp is None:
            return  # 이번 패스 중 다른 경로가 이미 청산 — no-op
        sp.staleness += 1
        if sp.blind_since is None:
            sp.blind_since = now.isoformat()  # F-7: 에피소드 시작(최초 blind 관측·live 동형)
        try:
            _since = datetime.fromisoformat(sp.blind_since)
        except (ValueError, TypeError):
            _since = now  # 손상 시각 = 지금부터 재계측(fail-open — 유령 flatten 금지)
            sp.blind_since = now.isoformat()
        blind_sec = (now - _since).total_seconds()
        last = sp.last_seen_price
        # danger zone 판정(stop < last <= stop + proximity_r*R) = order_loop 과 공통
        # (engine.risk.portfolio_gates.stale_danger_zone). 경과 초 래퍼만 측 어댑터 잔류(F-6 미러).
        in_danger = blind_sec >= self._unpriced_grace_sec and stale_danger_zone(
            last,
            sp.position.current_stop,
            sp.position.per_share_risk,
            self._stale_proximity_r,
        )
        if not in_danger:
            self._persist()  # held(또는 아직 미달) — staleness 카운터 영속(재시작 생존)
            return
        # 선제 flatten: 잔량 전부 마지막 관측가에 청산(DATA_STALE_FORCED_EXIT). order_loop 보호 SELL 거울.
        self._rotate_partition(now)
        # in_danger True ⟹ stale_danger_zone() returned True ⟹ last is not None/finite (its guard).
        assert last is not None
        self._force_full_exit(
            key, sp, exit_price=last, reason=ExitReason.DATA_STALE_FORCED_EXIT, now=now,
        )

    # ------------------------------------------------------------- SH-10 S2: 관리 창 전이 인지(blind 재앵커)
    # class-level 기본(None=미관측) — note_manage_window 호출 시 인스턴스 속성으로 전환(기존 __init__ 무수정).
    _manage_window_was_open: bool | None = None

    def note_manage_window(self, is_open: bool, now: datetime) -> None:
        """관리 창(거래일 09:00-15:40) 상태를 매 패스 통지받아 **닫힘→열림 전이**에서 blind 에피소드를
        재앵커한다(SH-10 적대검수 S2 수리). 장외에는 stale 판정이 아예 돌지 않아 ``blind_since`` 가
        동결되는데, 재개장 첫 패스가 그 벽시계 경과(주말 최대 ~65h)를 세션-blind 로 읽으면 관측 0건
        상태에서 직전 세션 종가로 DATA_STALE_FORCED_EXIT 를 날조한다 — 전이 시 에피소드 시작점을
        지금으로 옮겨 **세션 내 경과만** 판정에 들어가게 한다(grace 는 세션 시간 기준으로 보존).
        prev None(재시작 직후)도 전이로 취급 = 재시작 후 fresh grace(보수 방향·D7 blind_since 영속과 정합)."""
        from stockbot.shared.legacy_retirement import require_legacy_authority
        require_legacy_authority()
        prev = self._manage_window_was_open
        self._manage_window_was_open = is_open
        if not is_open or prev is True:
            return
        changed = False
        for sp in self.positions.values():
            if sp.blind_since is not None:
                sp.blind_since = now.isoformat()
                changed = True
        if changed:
            self._persist()

    # ------------------------------------------------------------- 조작 레이어 B+: 운영자 진입 pause(증량 포함)
    # class-level 기본(False) — set_entry_paused 호출 시 인스턴스 속성으로 전환(기존 __init__ 무수정).
    _entry_paused: bool = False

    def set_entry_paused(self, paused: bool) -> None:
        """운영자 진입 일시정지 상태 주입(observe 패스가 매 패스 set — entry_pause.json 리더 소스).

        커버리지(owner 2026-07-19 "싹" 지시 — 위험 증가 방향 전부 동결): ①pending resting-limit
        1차 체결 ②계획 사다리 NEW activity(leg 체결·앞당김) ③pyramid ADD. **EXIT/스톱/트레일/관리
        판정은 무접촉**(evaluate_gate EXIT 불변식과 동형 — pause 는 노출을 늘리는 행위만 막는다).
        보류 = 상태 유지(계획·pending 소멸 없음) — 재개 시 다음 패스부터 정상 평가."""
        from stockbot.shared.legacy_retirement import require_legacy_authority
        require_legacy_authority()
        self._entry_paused = bool(paused)

    # ------------------------------------------------------------------ 조작 레이어 B-4: 운영자 수동 청산
    def consider_operator_exit(
        self, symbol: str, *, now: datetime, reason_note: str = "",
        snapshot: PriceSnapshot | None = None,
    ) -> int:
        """운영자 수동 청산(대시보드 control_requests 마커 → observe 드레인이 호출) — 이 symbol 의
        **모든 공존 setup 포지션**을 전량 청산. 청산 건수 반환(0 = 보유 없음/가격 불능 no-op).

        - reason = ``MANUAL_OVERRIDE`` — 이미 :data:`ALPHA_EXCLUDED_EXIT_REASONS` 소속이라 사람 개입이
          setup edge cohort/net-R 측정을 오염시키지 않는다(taxonomy 원설계 그대로).
        - 가격 = priced ``snapshot`` 우선, 부재 시 ``last_seen_price`` 폴백(stale-flatten 선례 —
          shadow 반사실 체결이고 측정 제외 reason 이라 정직). 둘 다 없으면 그 leg 스킵(날조 금지)
          + 로그 — 운영자는 대시보드 pending 소멸/보유 잔존으로 미집행을 본다(재요청 가능).
        - EXIT_SIGNAL payload 에 ``operator_reason`` 기록(감사 원장 — 마커의 reason 승계)."""
        from stockbot.shared.legacy_retirement import require_legacy_authority
        require_legacy_authority()
        keys = [k for k in list(self.positions.keys()) if _symbol_of(k) == symbol]
        if not keys:
            log.warning("shadow_operator_exit_no_position", extra={"symbol": symbol})
            return 0
        closed = 0
        for key in keys:
            sp = self.positions.get(key)
            if sp is None:
                continue  # 같은 드레인 중 다른 경로가 이미 청산
            px = None
            if snapshot is not None and snapshot.has_finite_price():
                px = snapshot.price
            elif sp.last_seen_price is not None and math.isfinite(sp.last_seen_price):
                px = sp.last_seen_price
            if px is None or px <= 0:
                log.warning("shadow_operator_exit_unpriced_skip",
                            extra={"symbol": symbol, "key": key})
                continue
            self._rotate_partition(now)
            executed = self._force_full_exit(
                key, sp, exit_price=px, reason=ExitReason.MANUAL_OVERRIDE, now=now,
                snapshot=snapshot,
                extra_signal_payload={"operator_reason": reason_note or "operator:manual_exit"},
            )
            if executed:
                closed += 1
                log.warning("shadow_operator_exit_executed",
                            extra={"symbol": symbol, "key": key, "price": px,
                                   "reason_note": reason_note})
            else:
                log.warning("shadow_operator_exit_deferred",
                            extra={"symbol": symbol, "key": key, "price": px,
                                   "reason_note": reason_note})
        return closed

    # ------------------------------------------------------------------ S0D M-8: 레벨 이탈 종가확정
    def consider_close_confirm_break(
        self, now: datetime, snapshots: dict[str, PriceSnapshot | None]
    ) -> None:
        """S0D M-8: 보유 포지션의 구조(지지·``structure_lo``) 이탈을 **세션 마감
        확정가**(윈도우 시점 관측가 = 종가 근사)로 최종 판정 → 이탈 시 전량 청산(CLOSE_CONFIRM_BREAK)
        + 미체결 대기주문(pending/plans)도 같은 종가확정 이탈 시 reap. book-level 시각 sweep —
        윈도우 미도래면 즉시 return(무비용 fast-path).

        **anticipatory(D1)와 병행·선점 관계**: 장중 지속이탈이 먼저 잡으면(anticipatory FULL_EXIT) 여기 도달
        안 함(positions 에서 빠짐) = 자연 순서. 여기는 장중 지속이탈을 못 잡은 케이스의 **최종 구조 판정**
        (research/03 E4 §3-④: 종가 확정 > 장중 터치). STR-3(단타 폐기) 이후 지평은 SWING/ACCUMULATE
        뿐이라 style 제외 게이트가 없다 — 전 보유가 같은 종가확정 판정을 받는다.

        **종가 근사**: 판정가 = 이 윈도우 패스의 관측가(``snapshots[sym].price``·priced 시)로, 없으면
        ``last_seen_price``(직전 priced 관측가) 폴백. 관측가 기반이라 완전 종가 확정은 아니나 마감 윈도우
        (15:20+)가 장중 순간 이탈(VI·스탑헌팅)을 이미 배제한다(이탈 규율 핵심·``(intraday_approx)`` 라벨과
        정직 정합). 판정가 None(관측 이력 無) = 미평가(fail-open). **structure_lo None(구 포지션·구조 스톱
        아닌 전략) = 미평가(fail-open·honest)**. 판정식은 ``decide_support_lost`` 재사용(단일소스·이원화 0) —
        종가확정이라 X-4 에서 defer 된 "장중-터치 편향(fill-before-stop)" 논거가 해소됨(pending/plan reap 도
        여기서 정당). 대기주문 판정가는 fresh 관측가만(last_seen 부재) → priced 없으면 미평가.

        **per-symbol 격리**(Q2/EOD 선례): 한 종목의 청산/reap 예외가 나머지 sweep 을 막지 않게 개별 try."""
        from stockbot.shared.legacy_retirement import require_legacy_authority
        require_legacy_authority()
        if not close_confirm_window_due(now, self._close_confirm_params):
            return
        buf = self._close_confirm_params.break_buffer_pct

        def _close_price(sym: str, sp_last: float | None) -> float | None:
            """종가 근사 = 이 윈도우 패스의 관측가(priced) 우선, 없으면 직전 관측가(last_seen)."""
            snap = snapshots.get(sym)
            if snap is not None and snap.has_finite_price():
                return snap.price
            return sp_last

        # 포지션: structure_lo 有 + 종가확정 이탈 → 강제 완전청산.
        # list()로 스냅(청산이 dict pop). F2: 순회=복합키·book 은 key·snapshots 는 bare symbol. per-symbol 격리.
        for key in list(self.positions):
            sym = _symbol_of(key)
            try:
                sp = self.positions.get(key)
                if sp is None:
                    continue
                close_px = _close_price(sym, sp.last_seen_price)
                decision = decide_support_lost(
                    support_level=sp.position.structure_lo,
                    reference_price=close_px,  # 종가 근사(fresh 관측가 우선·last_seen 폴백)
                    buffer_pct=buf,
                )
                if not decision.should_reap:
                    continue  # 종가확정 이탈 아님(fail-open: structure_lo/price None 도 여기)
                self._rotate_partition(now)
                snap = snapshots.get(sym)
                # decision.should_reap True ⟹ decide_support_lost() validated reference_price
                # (=close_px) is not None/finite/positive (its fail-open guard).
                assert close_px is not None
                # 청산가 = 종가 근사(close_px). priced 면 spread-aware slippage(snap 전달)·아니면 flat.
                # anticipatory 와 동일 강제청산 경로(FINAL leg·alpha_eligible).
                self._force_full_exit(
                    key, sp, exit_price=close_px,
                    reason=ExitReason.CLOSE_CONFIRM_BREAK, now=now,
                    snapshot=(snap if (snap is not None and snap.has_finite_price()) else None),
                    extra_signal_payload={"close_confirm_detail": decision.detail},
                )
            except Exception as exc:  # 한 종목 결함이 나머지 sweep 을 막지 않게(honest 로그)
                log.warning(
                    "shadow_close_confirm_break_failed",
                    extra={"symbol": sym, "error": repr(exc)},
                )

        # 미체결 대기주문(pending): structure_lo(진입 동결·provenance) 종가확정 이탈 → reap(X-4 defer 소비처).
        # 판정가 = fresh 관측가(pending 은 last_seen 이력 無 → priced 없으면 미평가·fail-open).
        # per-symbol 격리.
        reaped = False
        for key in list(self.pending_limits):
            sym = _symbol_of(key)
            try:
                pl = self.pending_limits.get(key)
                if pl is None:
                    continue
                if self._pending_close_confirm_lost(pl.provenance, sym, snapshots, buf):
                    del self.pending_limits[key]
                    reaped = True
                    log.info(
                        "shadow_close_confirm_reap_pending",
                        extra={"symbol": sym, "trigger": ReapTrigger.SUPPORT_LOST.value},
                    )
            except Exception as exc:
                log.warning(
                    "shadow_close_confirm_pending_reap_failed",
                    extra={"symbol": sym, "error": repr(exc)},
                )
        # D3 사다리: 미체결 leg 를 plan_stop 근사인 provenance structure_lo 종가확정 이탈 시 통째 reap
        # (미체결 leg 소멸·leg1 체결 포지션은 위 positions 루프가 담당). per-symbol 격리.
        for key in list(self.plans):
            sym = _symbol_of(key)
            try:
                sp_plan = self.plans.get(key)
                if sp_plan is None:
                    continue
                if self._pending_close_confirm_lost(sp_plan.provenance, sym, snapshots, buf):
                    self._cancel_pending_legs(key)  # del + persist
                    reaped = True
                    log.info(
                        "shadow_close_confirm_reap_plan",
                        extra={"symbol": sym, "trigger": ReapTrigger.SUPPORT_LOST.value},
                    )
            except Exception as exc:
                log.warning(
                    "shadow_close_confirm_plan_reap_failed",
                    extra={"symbol": sym, "error": repr(exc)},
                )
        if reaped:
            self._persist()

    def _pending_close_confirm_lost(
        self,
        provenance: dict[str, object],
        symbol: str,
        snapshots: dict[str, PriceSnapshot | None],
        buf: float,
    ) -> bool:
        """대기주문(pending/plan)의 진입 동결 구조(``provenance["structure_lo"]``)가 종가확정 이탈했나.
        판정가 = fresh 관측가(pending 은 last_seen 이력 無 → priced 없으면 미평가·fail-open). structure_lo
        None/비유한(구 마커) = 미평가(fail-open). decide_support_lost 재사용(포지션과 단일소스)."""
        snap = snapshots.get(symbol)
        if snap is None or not snap.has_finite_price():
            return False  # 미평가(fail-open) — 종가 근사 소스 부재
        raw_lo = provenance.get("structure_lo")
        support_level = float(raw_lo) if isinstance(raw_lo, (int, float)) else None
        return decide_support_lost(
            support_level=support_level, reference_price=snap.price, buffer_pct=buf,
        ).should_reap

    # ------------------------------------------------------------------ S0D-D1: 선제 손절
    def consider_anticipatory(
        self, symbol: str, snapshot: PriceSnapshot, raw_rvol: float | None, *, now: datetime
    ) -> None:
        """③-b symbol 어댑터: 이 symbol 의 유일 position 에 선제 손절 판정(단일 조회·테스트/단일 setup).
        공존 순회는 observe_loop 이 ``consider_anticipatory_key`` 로 position_keys 를 돈다."""
        from stockbot.shared.legacy_retirement import require_legacy_authority
        require_legacy_authority()
        key = self._pos_key_for_symbol(symbol)
        if key is None:
            return
        self.consider_anticipatory_key(key, snapshot, raw_rvol, now=now)

    def consider_anticipatory_key(
        self, key: str, snapshot: PriceSnapshot, raw_rvol: float | None, *, now: datetime
    ) -> None:
        """보유 포지션 1건(복합키)에 선제 손절 판정(구조 붕괴 확정 시 실제 스톱 前 청산). manage(stop_hit)
        이후 호출 — stop 이미 hit 이면 그 틱에 manage 가 청산해 여기 도달 안 함(band = stop < price <
        structure_lo). ``key`` = positions 복합키(③-b 순회 축 — 공존 setup 각각 독립 선제손절 판정).
        structure_lo(진입 동결·position.structure_lo) 없으면 판정기가 HOLD(미적용). EXIT → SESSION 아닌
        ANTICIPATORY_STOP 로 완전청산(alpha_eligible·spread-aware slippage). state 는 매 틱 영속.

        **측정(counterfactual)**: 별도 스탬프 불요 — cohort 가 ANTICIPATORY_STOP net-R vs
        PROTECTIVE_STOP_HIT net-R 를 exit 사유로 분리 집계, saved-R 은 (exit_price - initial_stop)/psr
        로 기존 기록(ENTRY_SNAPSHOT stop + exit FILL)에서 재구성(중복 데이터 0·honest)."""
        from stockbot.shared.legacy_retirement import require_legacy_authority
        require_legacy_authority()
        sp = self.positions.get(key)
        if sp is None:
            return  # 이번 패스 중 다른 경로가 이미 청산 — no-op
        price = snapshot.price
        should_exit, new_state, _reason = evaluate_anticipatory_exit(
            sp.anticipatory,
            price=price,
            structure_lo=sp.position.structure_lo,
            raw_rvol=raw_rvol,
            params=self._anticipatory_params,
        )
        sp.anticipatory = new_state
        if should_exit:
            self._rotate_partition(now)
            self._force_full_exit(
                key, sp, exit_price=price, reason=ExitReason.ANTICIPATORY_STOP,
                now=now, snapshot=snapshot,
            )
        else:
            self._persist()  # streak/breach 카운터 영속(재시작 생존)

    def consider_news_invalidation(
        self,
        symbol: str,
        snapshot: PriceSnapshot | None,
        assessment: DisclosureAssessment | None,
        *,
        now: datetime,
    ) -> None:
        """③-b symbol 어댑터: 이 symbol 의 유일 position 에 악재공시 즉시청산 판정(단일 조회·테스트/단일
        setup). 공존 순회는 observe_loop 이 ``consider_news_invalidation_key`` 로 position_keys 를 돈다.
        (⚠️ F-1: monitor.check 는 심볼당 interval-gate 라 같은 틱 재호출은 None — 공존 setup 에 동일
        assessment 를 주려면 caller 가 **패스당 심볼당 1회 폴 후 캐시를 공유**해야 한다. observe_loop
        _check_news_once 가 그 계약의 집행자·이 어댑터는 단일 setup 경로만 담당.)"""
        from stockbot.shared.legacy_retirement import require_legacy_authority
        require_legacy_authority()
        key = self._pos_key_for_symbol(symbol)
        if key is None:
            return
        self.consider_news_invalidation_key(key, snapshot, assessment, now=now)

    def consider_news_invalidation_key(
        self,
        key: str,
        snapshot: PriceSnapshot | None,
        assessment: DisclosureAssessment | None,
        *,
        now: datetime,
    ) -> None:
        """S0D M-6: 보유 1건(복합키)에 악재 공시 즉시청산 판정(DART 신규 공시 결정론 트리거). manage/
        anticipatory 이후 호출 — 스톱/선제손절이 이미 청산했으면 여기 도달 안 함. ``key`` = positions 복합키
        (③-b 순회 축). ``assessment`` = observe 배선측이 폴 간격 게이팅(NewsDisclosureMonitor)으로 DART 를
        호출해 얻은 결과(None=미폴/폴실패/미매핑 = **절대 발동 안 함** — tri-state honest).

        발동(invalidated) → **NEWS_INVALIDATION** 완전청산(관측가 체결·spread-aware slippage)·
        EXIT_SIGNAL payload 에 악재 news_categories 기록(trade_events). **unpriced 발동**(공시 체크는
        시세 무관이나 청산 집행은 priced 필요) → ``news_exit_pending`` durable 마커만 세우고 다음
        priced 패스가 flush(재시작 생존 — 악재는 사라지지 않음). 미발동 = no-op."""
        from stockbot.shared.legacy_retirement import require_legacy_authority
        require_legacy_authority()
        sp = self.positions.get(key)
        if sp is None:
            return  # 이번 패스 중 다른 경로가 이미 청산 — no-op
        symbol = _symbol_of(key)  # 로그용 bare symbol(측정 스키마 불변)
        verdict = evaluate_news_invalidation(assessment, self._news_invalidation_params)
        if verdict.invalidated and sp.news_exit_pending is None:
            sp.news_exit_pending = verdict.categories
            log.warning(
                "shadow_news_invalidation",
                extra={"symbol": symbol, "reason": verdict.reason_token,
                       "categories": list(verdict.categories)},
            )
        if sp.news_exit_pending is None:
            return  # 발동 없음(clean/no_data/no_malaise/disabled) — no-op
        if snapshot is not None and snapshot.has_finite_price():
            self._rotate_partition(now)
            self._force_full_exit(
                key, sp, exit_price=snapshot.price, reason=ExitReason.NEWS_INVALIDATION,
                now=now, snapshot=snapshot,
                extra_signal_payload={"news_categories": list(sp.news_exit_pending)},
            )
        else:
            self._persist()  # pending 마커 영속(unpriced — 다음 priced 패스 flush·재시작 생존)

    def _force_full_exit(
        self, key: str, sp: ShadowPosition, *, exit_price: float, reason: ExitReason, now: datetime,
        snapshot: PriceSnapshot | None = None,
        extra_signal_payload: dict[str, object] | None = None,
    ) -> bool:
        """잔량 전부를 ``exit_price`` 에 강제 완전청산: EXIT_SIGNAL + exit FILL + TRADE_CLOSED + book 제거(D7).
        ``key`` = position 복합키(F2·호출부가 해석해 전달·evict 경로는 임시 bare-symbol 키). 강제청산(stale
        flatten·EOD) 공용 — PositionManager 결정 없이 합성하는 청산이라 leg 누적 직접 처리.
        ``snapshot``(Q2 검수 S3): priced EOD 청산은 라이브 호가로 spread-aware slippage(stale 는 blind None→flat).
        ``extra_signal_payload``(M-6): EXIT_SIGNAL payload 에만 병합하는 사유별 관측 필드(예: news_categories)
        — 예약 키(symbol/exit_reason/exit_tier/exit_qty/reason)는 덮지 않음(예약 우선)."""
        pos = sp.position
        symbol = pos.symbol  # 측정 필드용 bare symbol(payload "symbol" = 측정 스키마·불변)
        qty = pos.qty_open
        ts = now.isoformat()
        if snapshot is not None and self._sell_exit_blocked(snapshot):
            self._emit_no_fill_attempt(
                "shadow_forced_exit_no_fill",
                sp.trade_id,
                snapshot=snapshot,
                now=now,
                requested_qty=qty,
                execution_side="SELL",
                execution_condition="LOWER_LIMIT_LOCK_NO_FILL",
                fill_fidelity=(
                    FillFidelity.LOCKED
                    if snapshot.best_bid_qty is not None else FillFidelity.UNKNOWN_DEPTH
                ),
            )
            # priced 강제청산(EOD/공시/운영자 포함)도 하한가 매도불능이면 체결을 발명하지 않는다.
            # 사유·감사 payload 를 그대로 영속해 다음 거래가능 tick 의 manage 진입점에서 재개한다.
            sp.pending_exit = PendingExit(
                reason=reason.value,
                exit_qty=qty,
                new_stop_loss=pos.current_stop,
                new_qty_open=0,
                new_high_water=pos.high_water_price,
                new_state=PositionState.EXITED,
                first_blocked_price=exit_price,
                created_at=ts,
                classified_exit_reason=reason,
                classified_exit_tier=ExitTier.NONE,
                extra_signal_payload=dict(extra_signal_payload or {}),
            )
            self._persist()
            return False
        # 2.6-③ 일관성: 강제청산도 MARKET SELL(불리·↓) — order_loop 보호 SELL 도 시장가라 slippage 부담.
        # priced(snapshot 주입)면 spread-aware(half-spread+taker), blind(None)면 flat fallback(cost_model).
        # apply_slippage=False 면 0(byte-identical). manage 청산만 비용 차감하면 net-R 비일관(낙관).
        # F1②: 강제청산 합성 fill 도 KR 호가 정렬(매도 내림). exit_price = 강제청산 관측/기준가 = exit arrival.
        fill_price = self._broker.market_fill_price(
            exit_price, Side.SELL, spread_bps=self._spread_bps(snapshot)
        )
        sp.exit_leg_seq += 1  # 2.6-⑤ 결정론 leg id(가격-독립 dedup·replay 안전)
        leg = sp.exit_leg_seq
        self._emit(
            TradeEvent(
                event_id=make_event_id("shadow_exit_signal", sp.trade_id, f"exit:{leg}", qty, None, ""),
                event_type=TradeEventType.EXIT_SIGNAL,
                trade_id=sp.trade_id,
                ts=ts,
                payload={
                    **(extra_signal_payload or {}),  # M-6: 사유별 관측 필드(예약 키가 아래서 우선)
                    "symbol": symbol, "exit_reason": reason.value, "exit_tier": ExitTier.NONE.value,
                    "exit_qty": qty, "reason": reason.value,
                    **_reason_stamp(
                        exit_event_reason(reason, ExitTier.NONE),
                        {"qty": qty, "price": fill_price},
                    ),
                },
            )
        )
        self._emit_fill(
            "shadow_exit_fill",
            sp.trade_id,
            qty,
            fill_price,
            ts,
            leg=leg,
            snapshot=snapshot,
            requested_qty=qty,
            arrival_price=exit_price,
            execution_condition=(
                "FORCED_EXIT_OBSERVED" if snapshot is not None else "FORCED_EXIT_BLIND"
            ),
            execution_side="SELL",
            reason_code=exit_event_reason(reason, ExitTier.NONE),
            reason_facts={"qty": qty, "price": fill_price},
        )
        sp.closed_qty_sum += qty
        sp.exit_notional_sum += fill_price * qty
        sp.exit_arrival_notional_sum += exit_price * qty  # F1①: exit arrival(기준가) 누적(잔차 센서)
        outcome = self._build_closed_outcome(
            pos, sp, now, exit_reason=reason, exit_tier=ExitTier.NONE,
        )
        self._accrue_realized(outcome)  # P0-1: 게이트 회계(daily/DD)에 net 반영
        self._emit(
            TradeEvent(
                event_id=make_event_id(
                    "shadow_trade_closed", sp.trade_id, f"close:{sp.exit_leg_seq}",
                    sp.closed_qty_sum, None, "",
                ),  # 2.6-⑤ 가격-독립. SH-10 E2: leg 포함(void 후 재청산 id 충돌 차단)
                event_type=TradeEventType.TRADE_CLOSED,
                trade_id=sp.trade_id,
                ts=ts,
                payload=outcome.to_dict(),
            )
        )
        del self.positions[key]
        self.pending_limits.pop(key, None)
        self.plans.pop(key, None)
        self._persist()
        return True

    # ------------------------------------------------------------------ emit (fail-soft)
    def _emit(self, event: TradeEvent) -> None:
        """단일 TradeEvent append. I/O/직렬화 실패가 관찰 패스를 죽이지 않게 per-event 격리(honest 로그).

        실패는 **세서 영속**한다(SH-7.3 안정성 축 "누락 event"). emit 이 실패한 이벤트는 원장에
        영원히 없고, 그 trade 는 ``build_closed_trades`` 페어링에서 조용히 사라진다 — 즉 표본이
        비었는데 아무도 모르는 상태가 된다. 실패한 건 원장이지 book 이 아니므로 마커를 book 에
        (capital_halt_episodes 와 동형으로) 실어 D7 영속 + 표면 노출한다. 로그만 남기면 무계측.
        """
        try:
            self._writer.emit(event)
        except Exception as exc:  # sink 예외는 관찰로 새지 않게(관찰 보호 우선)
            etype = getattr(event, "event_type", None)
            self.journal_emit_failure_total = (self.journal_emit_failure_total or 0) + 1
            self.journal_emit_failures.append({
                "event_type": getattr(etype, "value", None) or str(etype),
                "trade_id": getattr(event, "trade_id", None),
                "error": repr(exc)[:300],   # 스택 아닌 타입·메시지만(원장 비대 방지)
                "at": utc_now().isoformat(),
            })
            del self.journal_emit_failures[:-200]  # 표본만 캡(총계는 위에서 이미 단조 증가)
            log.warning(
                "shadow_journal_emit_failed",
                extra={"event_type": etype, "error": repr(exc)},
            )

    def _fill_measurement(
        self,
        *,
        qty: int,
        price: float,
        now: datetime,
        side: TradeSide,
        execution_side: str = "BUY",
        snapshot: PriceSnapshot | None = None,
        requested_qty: int | None = None,
        arrival_price: float | None = None,
        execution_condition: str = "UNSPECIFIED",
        trigger_price: float | None = None,
        fill_fidelity: FillFidelity | None = None,
    ) -> dict[str, object]:
        """모든 Shadow 체결에 동일한 실행 사실/가정 계보를 붙인다.

        poll→합성 체결 지연은 측정하지 않으므로 0ms로 날조하지 않고 ``None``과 명시 basis를 남긴다.
        L1 잔량 부재의 전량체결 호환 폴백도 ``UNKNOWN_DEPTH``로 구분한다.
        """
        requested = requested_qty if requested_qty is not None and requested_qty >= qty else qty
        unfilled = requested - qty
        observed_price = snapshot.price if snapshot is not None else None
        is_buy = execution_side.upper() == "BUY"
        adverse_per_share = None
        if (
            arrival_price is not None
            and math.isfinite(arrival_price)
            and arrival_price > 0.0
        ):
            adverse_per_share = (
                price - arrival_price if is_buy else arrival_price - price
            )
        gap_through = bool(
            trigger_price is not None
            and observed_price is not None
            and math.isfinite(observed_price)
            and (
                observed_price < trigger_price
                if is_buy else observed_price > trigger_price
            )
        )
        notional = price * qty
        commission = notional * self._cost_model.commission_rate_pct / 100.0
        tax = 0.0 if is_buy else notional * self._cost_model.tax_rate_pct / 100.0
        return {
            "fill_model_revision": _SHADOW_FILL_MODEL_REVISION,
            "quote_as_of": snapshot.ts_iso if snapshot is not None else None,
            "quote_age_seconds": snapshot.age_sec(now) if snapshot is not None else None,
            "observed_price_krw": observed_price,
            "bid_krw": snapshot.bid if snapshot is not None else None,
            "ask_krw": snapshot.ask if snapshot is not None else None,
            "best_bid_qty": snapshot.best_bid_qty if snapshot is not None else None,
            "best_ask_qty": snapshot.best_ask_qty if snapshot is not None else None,
            "requested_qty": requested,
            "filled_qty": qty,
            "unfilled_qty": unfilled,
            "fill_outcome": (
                "NO_FILL" if qty == 0 else ("PARTIAL" if unfilled > 0 else "FULL")
            ),
            "execution_condition": execution_condition,
            "trigger_price_krw": trigger_price,
            "gap_through": gap_through,
            "fill_fidelity": (
                fill_fidelity.value if fill_fidelity is not None else "UNSPECIFIED"
            ),
            "latency_assumption_ms": None,
            "latency_basis": _SHADOW_FILL_LATENCY_BASIS,
            "arrival_price_krw": arrival_price,
            "adverse_slippage_per_share_krw": adverse_per_share,
            "adverse_slippage_total_krw": (
                adverse_per_share * qty if adverse_per_share is not None else None
            ),
            "commission_rate_pct": self._cost_model.commission_rate_pct,
            "tax_rate_pct": self._cost_model.tax_rate_pct if not is_buy else 0.0,
            "modeled_commission_krw": commission,
            "modeled_tax_krw": tax,
        }

    def _emit_no_fill_attempt(
        self,
        source: str,
        trade_id: str,
        *,
        snapshot: PriceSnapshot,
        now: datetime,
        requested_qty: int,
        execution_side: str,
        execution_condition: str,
        trigger_price: float | None = None,
        fill_fidelity: FillFidelity = FillFidelity.LOCKED,
    ) -> None:
        """실행 가능 L1 수량 0을 체결과 분리해 기록한다(손익/포지션 변화 없음)."""
        self._emit(
            TradeEvent(
                event_id=make_event_id(
                    source,
                    trade_id,
                    snapshot.ts_iso,
                    requested_qty,
                    trigger_price,
                    execution_condition,
                ),
                event_type=TradeEventType.FILL_ATTEMPT,
                trade_id=trade_id,
                ts=now.isoformat(),
                payload=self._fill_measurement(
                    qty=0,
                    price=snapshot.price,
                    now=now,
                    side=TradeSide.LONG,
                    execution_side=execution_side,
                    snapshot=snapshot,
                    requested_qty=requested_qty,
                    arrival_price=snapshot.price,
                    execution_condition=execution_condition,
                    trigger_price=trigger_price,
                    fill_fidelity=fill_fidelity,
                ),
            )
        )

    def _emit_fill(
        self, source: str, trade_id: str, qty: int, price: float, ts: str, *, leg: int | None = None,
        fill_fidelity: FillFidelity | None = None, side: TradeSide = TradeSide.LONG,
        snapshot: PriceSnapshot | None = None, requested_qty: int | None = None,
        arrival_price: float | None = None, execution_condition: str = "UNSPECIFIED",
        trigger_price: float | None = None, execution_side: str = "BUY",
        reason_code: EventReason | None = None,
        reason_facts: dict[str, object] | None = None,
    ) -> None:
        """반사실 FILL 1회. ``leg`` None(진입)=event_id 가 (source, trade_id, qty, price)(진입가 고정·멱등).
        ``leg`` 지정(청산·2.6-⑤)=event_id 가 (source, trade_id, fill_id="exit:{leg}", qty)로 **가격-독립** —
        같은 leg 재emit(재시작 replay)은 같은 id→dedup(관측가 변동 무관·이중계상 0), 구별 leg 는 다른 id(충돌 X).
        payload(price_krw)는 둘 다 실 체결가 보존(dedup 키만 가격 제외)."""
        # STR-19: 체결 사유를 1급 필드로 각인(문장은 저장하지 않는다 — 표면이 render_reason 으로
        # 만든다). 미전달(구 호출부)은 None = "사유 미각인" 이 화면에 그대로 보인다(날조 금지).
        fill = TradeFill(
            side=side, qty=qty, price_krw=price, ts=ts, fill_id=trade_id,
            reason_code=reason_code.value if reason_code is not None else None,
            reason_facts=_clean_facts(reason_facts),
        )
        event_id = (
            make_event_id(source, trade_id, None, qty, price, "")
            if leg is None
            else make_event_id(source, trade_id, f"exit:{leg}", qty, None, "")
        )
        self._emit(
            TradeEvent(
                event_id=event_id,
                event_type=TradeEventType.FILL,
                trade_id=trade_id,
                ts=ts,
                payload={
                    **fill.to_dict(),
                    **self._fill_measurement(
                        qty=qty,
                        price=price,
                        # 일부 단위테스트/legacy 이벤트는 비-ISO 토큰 ts를 사용한다. 스냅샷이 없으면
                        # age 계산도 없으므로 결정론적 epoch로 폴백하고 wall clock을 발명하지 않는다.
                        now=parse_iso_or_none(ts) or datetime(1970, 1, 1),
                        side=side,
                        execution_side=execution_side,
                        snapshot=snapshot,
                        requested_qty=requested_qty,
                        arrival_price=arrival_price,
                        execution_condition=execution_condition,
                        trigger_price=trigger_price,
                        fill_fidelity=fill_fidelity,
                    ),
                },
            )
        )

    # ------------------------------------------------------------------ builder (pure)
    def _build_entry_snapshot(
        self, prov: dict[str, object], pos: Position, trade_id: str, ts: str
    ) -> EntrySnapshot:
        """진입 동결 EntrySnapshot. ``prov`` = ``_provenance(candidate)``(IMMEDIATE 진입 시점 / PULLBACK_LIMIT
        ARM 시점에 동결·look-ahead-safe). setup_archetype = sleeve-aware primary(F2·구 레코드 [0] fallback)."""
        playbooks = cast("list[object]", prov.get("allowed_playbooks") or [])
        _archetype_raw = prov.get("primary_playbook") or (playbooks[0] if playbooks else None)
        archetype = str(_archetype_raw) if _archetype_raw is not None else None
        # D3: 사다리 진입이면 target_qty = 계획 총량(leg1 qty 아님·prov["plan_target_qty"]). 단일 진입은
        # pos.qty_initial(= 그 진입 qty). SNAPSHOT 은 계획, 실 평단/R 은 Position/ClosedOutcome(정직).
        _ptq = prov.get("plan_target_qty")
        target_qty = int(_ptq) if isinstance(_ptq, (int, float)) else pos.qty_initial
        _plan_risk = prov.get("plan_total_risk_krw")
        initial_risk_per_share = (
            float(_plan_risk) / target_qty
            if isinstance(_plan_risk, (int, float))
            and not isinstance(_plan_risk, bool)
            and math.isfinite(_plan_risk)
            and _plan_risk > 0.0
            and target_qty > 0
            else pos.per_share_risk
        )
        # F1①: 결정시점 arrival(prov 스레딩 — IMMEDIATE=관측가 / LIMIT=ARM 관측가 / ladder=계획 시 관측가). 부재(구 D7
        # 복원 pending·비유한 관측)=None(honest·fill 로 위장 금지 → 이게 잔차 센서를 구조적 0 으로 만들던 F1 근본). 잔차
        # entry_fill_slippage_krw = fill - arrival(측정 전용·양수=매수 불리 slippage / LIMIT 은 음수=유리 체결 = adverse 측정).
        _arrival_raw = prov.get("arrival_price")
        _arrival = (
            float(_arrival_raw)
            if isinstance(_arrival_raw, (int, float)) and not isinstance(_arrival_raw, bool)
            and math.isfinite(_arrival_raw) and _arrival_raw > 0.0
            else None
        )
        _entry_slip = (pos.entry_price - _arrival) if _arrival is not None else None
        # scan-time provenance(cohort 축) — look-ahead prefix(exit_/realized_/mfe/... ) 미저촉.
        feature_snapshot: dict[str, object] = {
            "run_id": self._run_id,
            "candidate_types": list(cast("list[object]", prov.get("candidate_types") or [])),
            "allowed_playbooks": list(playbooks),
            "strategy_id": pos.strategy_id,  # P1(flow/13 S00): 전략 provenance(레지스트리 조인)
            "conviction": prov.get("conviction"),  # P2: 등급·점수·배수·축 분해(등급별 net-R cohort 입력)
            "stop_basis": prov.get("stop_basis"),  # S0D-D0: 구조 vs ATR 스톱 측정축
            # W2-1(2026-09-05): 스톱 기하를 사후에 재구성 가능하게 하는 두 좌표. 9/4 실체결 감사에서
            # "집행 스톱이 계획 스톱과 왜 다른가"(min-floor = 진입가 - 1.0xATR 인가)와 "구조 트레일이
            # 무엇을 향해 올라갔나"를 원장만으로 판정할 수 없었다(둘 다 prov 에는 있었는데 미투영).
            # daily_atr = 진입 시점 동결 일봉 ATR(사이저 min-floor·Chandelier 앵커와 SAME 값),
            # structure_lo = 진입 동결 구조 좌표(사다리 진입이면 마지막 leg 매수가). 측정 전용.
            "daily_atr": prov.get("daily_atr"),
            "structure_lo": prov.get("structure_lo"),
            "market_cap_krw": prov.get("market_cap_krw"),
            "scenario_entry": prov.get("scenario_entry"),
            "scenario_stop": prov.get("scenario_stop"),
            "scenario_target": prov.get("scenario_target"),
            # S01-Q3(flow/13): ORB 기하 + gap provenance(측정 전용·future v2 RVOL/층화 축·look-ahead-safe).
            # 값 원천 = 진입 시점 동결 key_levels(_provenance) + 반사실 진입가. degenerate/부재 → None(honest).
            "orb_range_pct": _orb_range_pct(prov),
            "vs_orb15": _vs_orb15(prov, pos.entry_price),
            "gap": _GAP_CANDIDATE_TYPE in cast("list[object]", prov.get("candidate_types") or []),
            # F1①: 진입 IS 잔차(fill - arrival)·측정 전용·진입 시점 known(look-ahead 아님·prefix 무저촉).
            "entry_fill_slippage_krw": _entry_slip,
            # F1③: LIMIT 체결 여부(True=resting anchor 체결·slip 0 가정 명시 → adverse selection 측정 축). MARKET=False.
            "limit_fill": bool(prov.get("limit_fill")),
        }
        _llm_selection = prov.get("llm_selection")
        if isinstance(_llm_selection, dict):
            # 선택 출처(cohort=LLM_SELECTED|DETERMINISTIC_FALLBACK)와 그 계보(모델/프롬프트/fact/plan
            # fingerprint 또는 universe_fingerprint/selection_rule), exact manifest 선택 순위를 진입
            # 시점에 동결한다. 매매 판정 입력이 아니라 코호트별 성과 귀속 전용이다.
            feature_snapshot["llm_selection"] = dict(_llm_selection)
        _entry_meta = prov.get("entry_meta")
        if isinstance(_entry_meta, dict):
            feature_snapshot["entry_meta"] = dict(_entry_meta)
        # W5-L1b: 진입 tick board-routed 레짐(regime_state_used·결정/ARM/계획 시점 동결·look-ahead-safe)
        # → cohort regime 축 키(_regime_of 소비). 값 있을 때만 기입(honest — 부재 = 키 생략·구 레코드 동형).
        _regime = prov.get("regime_state_used")
        if isinstance(_regime, str) and _regime:
            feature_snapshot["market_regime"] = _regime
        return EntrySnapshot(
            trade_id=trade_id,
            symbol=pos.symbol,
            market=Market.UNKNOWN,  # KOSPI/KOSDAQ 매핑 미보유 — honest(날조 금지·sink 동형)
            side=TradeSide.LONG,
            entry_decision_ts=ts,
            target_qty=target_qty,  # D3: 계획 총량(사다리) / 단일 진입 qty
            entry_avg_fill_price_krw=pos.entry_price,  # 반사실 체결가(slipped fill·MARKET 불리+tick 정렬 / LIMIT anchor)
            initial_stop_price_krw=pos.initial_stop,
            initial_risk_per_share_krw=initial_risk_per_share,
            setup_archetype=archetype,  # D1 native stamp(shadow 는 candidate 보유)
            strategy_id=pos.strategy_id,  # R1: 정책 조회 키 1급 스탬프(_open 에서 None 진입 이미 거부 — non-None)
            entry_arrival_price_krw=_arrival,  # F1①: 결정시점 arrival(fill 과 분리·잔차 센서 켜기). None=미상(구 D7 복원)
            feature_snapshot=feature_snapshot,
            policy_version=(self._policy_lineage.version if self._policy_lineage is not None else None),
            policy_config_hash=(
                self._policy_lineage.config_hash if self._policy_lineage is not None else None
            ),
            policy_code_fingerprint=(
                self._policy_lineage.code_fingerprint if self._policy_lineage is not None else None
            ),
            policy_trial_id=(
                self._policy_lineage.trial_id if self._policy_lineage is not None else None
            ),
            policy_effective_at=(
                self._policy_lineage.effective_at if self._policy_lineage is not None else None
            ),
        )

    def _build_closed_outcome(
        self, pos: Position, sp: ShadowPosition, now: datetime,
        *, exit_reason: ExitReason, exit_tier: ExitTier,
        reason_facts: Mapping[str, float] | None = None,
    ) -> ClosedOutcome:
        """완전청산 → ClosedOutcome(trade 전체 leg 합산·gross). 산출 불가 항목 None/UNKNOWN(honest·날조 금지).

        ``exit_reason``/``exit_tier`` = 호출부가 분류(consider_manage 는 map_exit_reason, stale-protection 은
        DATA_STALE_FORCED_EXIT). closed_qty·exit VWAP = 모든 leg(TP1/TP2 + 최종) 누적(부분익절 trade 의
        realized_gross 충실). **realized_net/R = D2 비용 차감 후 산출**(slippage 는 체결가 내재). excursions·
        giveback = None(경로 미보존).
        """
        total_qty = sp.closed_qty_sum
        exit_vwap = sp.exit_notional_sum / total_qty if total_qty > 0 else None
        # F1①: exit arrival VWAP(결정시점 관측가 leg 누적) — exit_avg_fill(slipped) 와 대칭 → exit IS 잔차
        # 측정 센서(fill_vwap - arrival_vwap). >0 게이트: 구 D7 파일(누적 키 부재→0.0)에서 복원된 부분청산 trade 는
        # pre-restore leg 의 arrival 이 누락돼 편향될 수 있으나 측정 전용(PnL/게이트 무영향)이라 low-risk·honest None 폴백.
        exit_arrival_vwap = (
            sp.exit_arrival_notional_sum / total_qty
            if total_qty > 0 and sp.exit_arrival_notional_sum > 0.0
            else None
        )
        plan_r_per_share = (
            sp.initial_risk_per_share
            if sp.initial_risk_per_share is not None
            and math.isfinite(sp.initial_risk_per_share)
            and sp.initial_risk_per_share > 0.0
            else pos.per_share_risk
        )
        # U7-i: 정산/관리 R 단위 통일. 사다리 leg 일부만 체결되면 ENTRY_SNAPSHOT의 계획 전량
        # blended R과 실제 Position R(entry VWAP - initial stop)이 달라진다. 승자 쪽에서 주로 leg2가
        # 미체결되므로 계획 R을 정산 분모로 쓰면 expectancy가 상방 편향된다. Position 계약이 실제
        # 체결가 기준 psr>0·finite를 강제하므로 이를 canonical R로 쓰고 계획 R은 outcome에 병기한다.
        realized_r_per_share = pos.per_share_risk

        pnl = None
        if exit_vwap is not None and exit_vwap > 0:
            try:
                # D2: KR 비용 차감 → realized_net/R 산출. commission = 양측 notional * rate,
                #   증권거래세(STT) = 매도 notional * rate(2026 0.20%·농특세 번들). surtax=0.0(번들·이중계상 금지·
                #   compute_pnl_attribution 의 all-cost-non-None 게이트 충족). **slippage 는 별도 차감 안 함 — 이미
                #   체결가(pos.entry_price·exit_vwap)에 내재**(2.6-③ apply_slippage: MARKET 진입↑·청산↓·LIMIT 0).
                #   compute_pnl_attribution 에 slippage 파라미터 없음 → gross 가 slipped 가격에서 도출돼 net 자동 반영
                #   (이중계상 0). apply_slippage=False 면 관측가 그대로(slippage 0).
                # R3-s2 L2: commission/STT 산식을 cost_model SSOT(realized_costs_krw)로 위임 —
                # live realized-net 적립과 동일 함수(이원화 금지). byte-identical(같은 산식·같은 입력).
                commission_krw, stt_krw = realized_costs_krw(
                    pos.entry_price, exit_vwap, total_qty, self._cost_model
                )
                pnl = compute_pnl_attribution(
                    target_qty=max(sp.target_qty or pos.qty_initial, total_qty),
                    closed_qty=total_qty,
                    entry_avg_fill_price=pos.entry_price,
                    exit_avg_fill_price=exit_vwap,
                    entry_arrival_price=sp.entry_arrival_price,
                    exit_arrival_price=exit_arrival_vwap,
                    commission_krw=commission_krw,
                    securities_transaction_tax_krw=stt_krw,
                    agriculture_surtax_krw=0.0,  # 농특세는 tax_rate_pct(0.20)에 번들 → 0(별도 가산 금지)
                    initial_risk_per_share_krw=realized_r_per_share,
                )
            except ValueError as exc:
                log.warning("shadow_pnl_skip", extra={"symbol": pos.symbol, "error": repr(exc)})

        # ① giveback = mfe_r - realized_r ("수익권 갔다가 되돌린 R"). U7-i 이후 R 단위는 정산과
        #   같은 **실체결 평단 - 현재 Position.initial_stop**이다. 사다리 부분체결/피라미딩 후에도
        #   net·gross·MFE·MAE·giveback이 관리 좌표와 같은 분모를 공유한다. 계획/예산 R은
        #   ClosedOutcome.planned_risk_per_share에 별도 보존한다.
        # M-excursions(2026-07-14): low_water 추적 배선 완료 → full Excursions(MFE/MAE) 산출. leg1_psr 을
        # 여기서 1회 계산해 giveback·excursions 가 공유(단위 이원화 0).
        leg1_psr = realized_r_per_share
        mfe_r = (
            max(0.0, (pos.high_water_price - pos.entry_price) / leg1_psr)
            if leg1_psr else None
        )
        giveback_r: float | None = None
        if (
            total_qty > 0 and leg1_psr and mfe_r is not None
            and pnl is not None and pnl.realized_gross_pnl_krw is not None
        ):
            realized_r = pnl.realized_gross_pnl_krw / (leg1_psr * total_qty)
            giveback_r = round(mfe_r - realized_r, 4)
        # full Excursions: MFE(high_water)·MAE(low_water) — owner "승자 반납 vs 죽은 셋업" 진단축.
        # R 필드는 정본 compute_excursions(trade_attribution.py:69-70)와 **동일 클램프** [-2, +10]R 적용
        # (동일 타입 두 생산자 값역 통일·safety-audit L2). ⚠️ shadow 한계 2건(정직 표기):
        #   ① bar-of-extreme 미추적 → mfe_bar/mae_bar=-1(정본 계약 "never rose/fell" 과 의미 오버로드 —
        #      현재 bar 소비자 0이라 무해·pct/r 이 signal·M-book 은 mfe_r/mae_r 소비, safety-audit L1).
        #   ② 재시작 시 구 포지션(low_water=None)은 첫 priced tick 에 **현재가로 재시드**(pre-restart 저가
        #      소실)·강제청산/leg-rebuild tick 저가 미접힘 → MAE 과소평가 가능(safety-audit claim4·L3).
        # low_water None(미추적) 또는 entry<=0 → excursions None(honest).
        _MAE_R_FLOOR, _MFE_R_CAP = -2.0, 10.0  # = trade_attribution 정본 기본 클램프
        excursions: Excursions | None = None
        if pos.low_water_price is not None and pos.entry_price > 0:
            _mae_r = (
                max(_MAE_R_FLOOR, (pos.low_water_price - pos.entry_price) / leg1_psr)
                if leg1_psr else None
            )
            excursions = Excursions(
                mfe_pct=round(max(0.0, (pos.high_water_price - pos.entry_price)
                                  / pos.entry_price * 100.0), 4),
                mae_pct=round(min(0.0, (pos.low_water_price - pos.entry_price)
                                  / pos.entry_price * 100.0), 4),
                mfe_r=None if mfe_r is None else round(min(_MFE_R_CAP, mfe_r), 4),
                mae_r=None if _mae_r is None else round(min(0.0, _mae_r), 4),
                mfe_bar=-1,
                mae_bar=-1,
            )

        return ClosedOutcome(
            exit_reason=exit_reason,
            exit_tier=exit_tier,
            closed_qty=total_qty,
            exit_decision_ts=now.isoformat(),
            exit_arrival_price_krw=exit_arrival_vwap,  # F1①: exit arrival VWAP(잔차 센서·None=미상)
            exit_avg_fill_price_krw=exit_vwap,
            final_stop_price_krw=pos.current_stop,
            holding_seconds=self._holding_seconds(sp.entry_decision_ts, now),
            # SH-2.4: 이 trade 생애 최대 스냅샷 나이(초·정수 반올림). 관측 없었으면 None(honest·미상).
            max_data_age_seconds=(
                None if sp.max_data_age_sec_seen is None
                else round(sp.max_data_age_sec_seen)
            ),
            excursions=excursions,  # M-excursions: MFE/MAE full. None=미추적(신규 포지션은 진입가 init 로
            # 항상 산출·구 포지션은 재시작 첫 tick 재시드까지만 None) — safety-audit claim4 caveat 위 주석.
            giveback_r=giveback_r,  # ① mfe_r - realized_r ("관리 누수" — 진입은 갔는데 관리로 되돌린 R)
            pnl=pnl,
            risk_per_share=realized_r_per_share,
            planned_risk_per_share=plan_r_per_share,
            r_multiple_basis=RMultipleBasis.REALIZED_ENTRY_MINUS_INITIAL_STOP,
            # STR-19: 청산 사유 코드 + 그 판정이 소비한 숫자(표면이 문장으로 렌더). ``exit_reason``
            # 은 코호트 taxonomy 이고 이쪽은 대표님이 읽는 문장의 재료다. 총량·VWAP 은 여기서만
            # 알 수 있으므로 decider facts 위에 덮는다(같은 키는 실집행 값이 진실).
            reason_code=(
                _code.value
                if (_code := exit_event_reason(exit_reason, exit_tier)) is not None
                else None
            ),
            reason_facts=_clean_facts({
                **(dict(reason_facts) if reason_facts else {}),
                "qty": total_qty,
                "price": exit_vwap,
                "stop": pos.current_stop,
            }),
        )

    @staticmethod
    def _holding_seconds(entry_ts: str, now: datetime) -> int | None:
        """진입 결정 ts ↔ 청산 관측 ts 차(초). tz-naive 혼재/시계 역행 시 None(honest·날조 금지)."""
        try:
            entered = datetime.fromisoformat(entry_ts)
        except ValueError:
            return None
        if entered.tzinfo is None or now.tzinfo is None:
            return None
        delta = (now - entered).total_seconds()
        return int(delta) if delta >= 0 else None


__all__ = [
    "DEFAULT_SHADOW_RISK_BUDGET_KRW",
    "DEFAULT_TRANCHE_SPLIT",
    "LadderParams",
    "ShadowBook",
    "ShadowPlan",
    "ShadowPosition",
    "ShadowSizingContext",
    "load_shadow_sizing_context",
    "nominal_equity_for_shadow_budget",
    "parse_tranche_split",
]


def load_ladder_params(settings: Settings) -> LadderParams:
    """TRANCHE_SPLIT·STOP_BUFFER_ATR·EARLY_TRANCHE_RVOL_MIN·LADDER_MIN_GAP_ATR env → LadderParams
    (O-7 공유 로더).

    structure_buffer_atr 는 SizingParams 와 SAME env(STOP_BUFFER_ATR — 단일소스 의도 유지).
    """
    d = LadderParams()
    return LadderParams(
        weights=parse_tranche_split(settings.get("TRANCHE_SPLIT")),
        structure_buffer_atr=settings.get_float("STOP_BUFFER_ATR", d.structure_buffer_atr),
        early_rvol_min=settings.get_float("EARLY_TRANCHE_RVOL_MIN", d.early_rvol_min),
        min_gap_atr=settings.get_float("LADDER_MIN_GAP_ATR", d.min_gap_atr),
    )
