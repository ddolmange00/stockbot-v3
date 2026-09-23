"""Order-capable live loop — runtime assembly + boot reconcile (Phase 5D-2b-3, S4a).

This is the order-capable sibling of the read-only :mod:`observe_loop`. It is the FIRST
module that can submit orders — so every safety property the design review demanded is
structural here, not aspirational:

  * ENABLE_TRADING is enforced by CONSTRUCTION: :class:`OrderRuntime` holds a
    :class:`KisOrderClient`, whose constructor refuses to exist unless env=="prod" AND
    enable_trading AND confirm_live (CONFIRM_LIVE_TRADING=YES_I_UNDERSTAND) — three gates,
    each raising its own OrderGateError otherwise. An OrderRuntime therefore cannot be built
    in a non-trading process — the gate is the type, not a runtime check.
  * BOOT is fail-CLOSED: ``boot_rehydrate_or_halt`` loads the durable state, reconciles it
    against the live balance via ``build_rehydrate_plan`` (S0), and HALTS the loop before it
    can trade if ANY held inventory is unattributable. A held position is NEVER silently
    ignored — re-adopt / block / quarantine / drop / HALT, every symbol in exactly one bucket.

SCOPE (S4a + S4b + S5 + S6): runtime assembly + boot reconcile (S4a), the per-tick order cycle
(``order_tick``) + supervised driver (``run_order_loop``) (S4b), ENTRY SUBMISSION (S5), and EXIT
+ SYNTHETIC PROTECTION (S6). S5 wired the entry: a would_trigger candidate runs the live decision
path (activation -> watcher -> sizing -> risk -> decide, IDENTICAL to the paper orchestrator) and,
on an ENTER verdict, submits ONE market BUY; the fill lands LATER via reconcile and
``_build_position_on_fill`` turns a BUY with filled shares into a managed Position (W1/W2). C3 S6b
builds on the FIRST partial fill (synthetic stop armed immediately) and GROWS the Position as later
partials land on the same order (``_grow_position``: qty tracks cum, VWAP entry re-derived, stop
never lowered) until it is TERMINAL. While the entry BUY is still working every protective exit is
DEFERRED (a SELL must not coexist with a growing BUY — paper balance truth cannot separate the
later fills from a manual buy) and fires the instant the BUY goes terminal.

S6 wires the EXIT (symmetric, deferred-fill): when the synthetic stop fires (manage -> FULL_EXIT),
``_manage_position`` submits ONE market SELL and ``_apply_exit_fills`` reduces/closes the position
when reconcile observes the balance reduction (the SELL price is sourced into the exit_context from
the tick snapshot — CRITICAL #2). TRAIL/HOLD raise the stop in place. S6b adds PARTIAL_EXIT (TP1/TP2
profit-taking): the partial SELL submits, the stop-raise + state advance apply in place at submit
(raise-only-safe before the partial confirms), and the deferred fill reduces the position to
``qty_at_submit - exit_qty`` (KEEPS managing the remainder). ``_detect_naked`` surfaces held bot
shares with no synthetic stop (CRITICAL alert + block; NO auto-flatten — operator decision), and
``_compute_mtm`` marks daily P&L (realized + unrealized) to the entry RiskEngine + a daily-loss
alert (the kill switch is NOT auto-tripped). The cross-tick ``LoopLedger`` holds the resurrection
guard (a popped position must not rebuild from its stale FILLED BUY), realized P&L, and alert dedup.

SHADOW DEFAULT (2026-06-15): a paper run TRADES BY DEFAULT — build_order_runtime builds the live
:class:`KisIndicatorFeed` automatically when env==paper, so raw_rvol/atr are live, activation can
fire, and paper entries submit (accruing forward data). Entries fall back to a structural 0 only
when the feed is :class:`NullIndicatorFeed` — i.e. ``--no-live-indicators`` (tests/debug) or a
non-paper construction. The order paths are also exercised by tests injecting a stub feed / seeding
positions. A submit that raises KisApiError marks the OSM order UNKNOWN (fail-closed, BLOCKING) —
never assume "still flat" / "fully held" (MAJOR-2).

S7 adds the SUPERVISED ENTRYPOINT: ``main`` (TraderEnvGuard boot guard -> build_live_runtime ->
``run_supervised_order_loop``) and ``run_supervised_order_loop`` itself, which runs
boot_rehydrate_or_halt + run_order_loop UNDER :func:`supervise`. Each in-process restart REBUILDS a
fresh OrderRuntime and RE-BOOTS from durable truth (position_store reconciled against the live
balance), so a crash never carries half-applied in-memory order state forward. OrderLoopHalt is
caught and returned cleanly (a deliberate stop, never a restart-storm). The order sidecar's durable
persistence stays deferred to prod — in paper the balance is the only broker truth (no working-order
inquiry), so a restored sidecar would have no consumer (principle D, deferred not skipped).

Boot reconcile buckets (from the S0 RehydratePlan):
  * re_adopt        -> resume management (synthetic stop re-armed by PositionManager.manage)
  * clamp           -> RE-ADOPT clamped to the live balance so the synthetic stop RE-ARMS on the
                       remaining bot shares, AND BLOCK new entries. (Risk Reviewer MAJOR-1.)
  * surplus         -> NOT re-adopted (anomalous extra shares the bot cannot attribute): BLOCK +
                       surface as NAKED each tick for operator triage. Boot alerts on both.
  * quarantine_ext  -> declared-external (e.g. 빙그레): never auto-managed, never halted on.
  * drop            -> balance flat: the position is gone, discard.
  * halt_unattrib   -> HALT (OrderLoopHalt): unknown held inventory, operator must triage.
"""
from __future__ import annotations

import argparse
import math
import secrets
import sys
import time
from collections.abc import Callable, Iterable, Mapping, Sequence
from dataclasses import dataclass, field, replace
from datetime import datetime
from pathlib import Path

import httpx

from stockbot.analysis.decision_feature_bundle import DecisionFeatureBundle
from stockbot.analysis.external_context_features import load_external_context_bundles
from stockbot.analysis.interpretation_brief import (
    INTERPRETATION_FILENAME,
    compute_morning_sector_caution,
    load_add_caution,
    load_caution_sectors,
    load_severity_map,
)
from stockbot.analysis.us_market_brief import load_us_event_soon
from stockbot.app.runtime import external_context_stamp as ectx
from stockbot.app.runtime.event_window_stamp import event_window_entry_stamp
from stockbot.app.runtime.heartbeat import make_heartbeat_writer, make_progress_pulse, safe_fire
from stockbot.app.runtime.live_boot import (
    LiveRuntime,
    QuoteStack,
    build_live_runtime,
    build_quote_stack,
)
from stockbot.app.runtime.observe_loop import (
    EntryEvalRow,
    ObserveRuntime,
    ScenarioQueueReloader,
    build_observe_runtime,
    build_official_turnover_lookup,
    current_entry_confirm_params,
    intraday_bars_degraded,
    load_activation_params,
    load_entry_confirm_params,
    load_watcher_params,
    make_band_transition_sink,
)
from stockbot.app.runtime.observe_scheduler import (
    ObserveScheduler,
    SchedulerParams,
    Tier,
    candidate_family,
    classify_tier,
    compute_proximity,
    default_jitter,
)
from stockbot.app.runtime.orchestrator import LoopParams
from stockbot.app.runtime.run_mode import RunMode

# 사다리 config·앞당김 침투비율: shadow 와 단일 소스(이원화 0). 값·순수 함수만 재사용 — shadow 의 판정
# 로직(consider_plan_entry/_fill_leg 등)은 import 하지 않는다(live 는 자체 tick 경로로 배선). 모듈 import
# 시 순환 없음(shadow_lifecycle 는 order_loop 를 import 하지 않는다 — 실측 확인).
from stockbot.app.runtime.shadow_lifecycle import (
    _EARLY_PENETRATION_FRAC,
    LadderParams,
    load_ladder_params,
    setup_candidate_map,
)
from stockbot.app.runtime.supervisor import SupervisorParams, SupervisorReport, supervise
from stockbot.app.runtime.transitions import detect_transitions as _detect_transitions
from stockbot.app.runtime.transitions import state_label as _state_label
from stockbot.entry.activation.conditions import ActivationParams
from stockbot.entry.activation.models import ActivationContext
from stockbot.entry.assembly.position_factory import build_position
from stockbot.entry.assembly.signals_assembler import assemble_signals
from stockbot.entry.conviction import (
    ConvictionParams,
    grade_entry,
    load_conviction_params,
)
from stockbot.entry.entry_decider import (
    STARTER_CAPPED_BY,
    TRIGGERING_INTENTS,
    EntryDecider,
    TriggerIntent,
)
from stockbot.entry.loose_entry import (
    LooseEntryParams,
    apply_loose_entry,
    band_pct_map,
    build_loose_tranche_plan,
    load_loose_entry_params,
)
from stockbot.entry.retest import (
    _HOLD_N_DEFAULT as _RETEST_HOLD_N_DEFAULT,
)
from stockbot.entry.retest import (
    _WICK_BODY_RATIO_DEFAULT as _RETEST_WICK_BODY_RATIO_DEFAULT,
)
from stockbot.entry.retest import SEM_BAR_INTEGRITY_DEGRADED, load_retest_knobs
from stockbot.entry.tranche_plan import TranchePlan
from stockbot.entry.watch.entry_confirm import (
    EntryConfirmParams,
    breakout_strength_ok,
    candidate_is_breakout,
    evaluate_entry_confirm,
)
from stockbot.entry.watch.models import Archetype
from stockbot.entry.watch.watcher import (
    WatcherParams,
    WatchResult,
    demote_immediate_for_conviction,
    demote_immediate_for_retest,
)
from stockbot.execution.brokers.broker_order_client import BrokerOrderClient
from stockbot.execution.brokers.kis_holding_view import ExitContext, build_paper_broker_views
from stockbot.execution.brokers.kis_order_client import KisOrderClient, OrderGateError
from stockbot.execution.brokers.shadow_broker import OrderType, PaperFill, Side
from stockbot.execution.order_reconciler import ReconcileFinding
from stockbot.execution.order_sidecar import OrderSidecarRegistry
from stockbot.execution.order_state_machine import OrderRecord, OrderState
from stockbot.execution.position_ownership import OwnershipReport, classify_holdings
from stockbot.learning.deny_ledger import (
    DENY_STAGE_RETEST_CONFIRM,
    DenyLedger,
    build_deny_record,
)
from stockbot.learning.gate_funnel import GateFunnelLedger, record_entry_funnel
from stockbot.learning.trade_journal_sink import TradeJournalSink

# replay_feed is NOT yet promoted to stockbot.shared.kis (R5 후속) — keep the shim.
from stockbot.market_data.feed.replay_feed import NullIndicatorFeed
from stockbot.market_data.market_regime import effective_manage_regime
from stockbot.market_data.sector_rs import SectorRsLookup, normalize_sector_strength
from stockbot.markets.kr.calendar.kr_calendar import KR_MARKET, add_trading_days
from stockbot.markets.kr.calendar.market_session import TradingDayCalendar
from stockbot.markets.kr.cost_model import DEFAULT_KR_COST, realized_net_krw
from stockbot.markets.kr.kr_tick import round_to_kr_tick
from stockbot.markets.kr.market_context.kospi_regime import select_board_regime_state
from stockbot.markets.kr.market_context.kospi_regime_feed import KospiRegimeFeed
from stockbot.markets.kr.market_context.market_context_builder import load_board_flow_state
from stockbot.markets.kr.sources.dart_client import DartDisclosureProvider
from stockbot.markets.kr.sources.kr_earnings_calendar import load_kr_earnings_soon
from stockbot.markets.kr.sources.krx_universe import applied_liquidity_policy
from stockbot.portfolio.capital_accounting import GrossExposure, compute_gross_exposure
from stockbot.position.anticipatory_exit import (
    AnticipatoryParams,
    AnticipatoryState,
    evaluate_anticipatory_exit,
    load_anticipatory_params,
)
from stockbot.position.keys import make_position_key, symbol_of_key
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
    load_manage_params,
)
from stockbot.position.news_invalidation import (
    DEFAULT_NEWS_CHECK_INTERVAL_SEC,
    NewsDisclosureMonitor,
    NewsInvalidationParams,
    evaluate_news_invalidation,
    load_news_invalidation_params,
    positive_catalyst_severity,
)
from stockbot.position.position_manager import PositionManager
from stockbot.position.position_store import (
    LadderTrigger,
    OpenBuyIntent,
    PyramidAddMarker,
    RehydratePlan,
    RuntimeState,
    RuntimeStateStore,
    StateStoreError,
    build_rehydrate_plan,
)
from stockbot.position.stop_manager import pyramid_new_stop
from stockbot.position.time_stop import resolve_trading_days_held
from stockbot.risk.entry_freeze_gate import (
    GateAction,
    GateDecision,
    evaluate_gate,
    union_blocked_symbols,
)
from stockbot.risk.kill_switch import (
    KillSwitch,
    read_active,
    read_pause_active,
    release_at_market_open,
)
from stockbot.risk.kill_switch import (
    resolve_kill_switch_path as _resolve_kill_switch_path,  # 경로 SSOT = risk.kill_switch
)
from stockbot.risk.models import PortfolioState, RiskContext, RiskResult
from stockbot.risk.portfolio_allocator import allocator_cap_for_entry
from stockbot.risk.portfolio_gates import (
    cumulative_drawdown_breached,
    daily_loss_breached,
    gross_exposure_breached,
    portfolio_heat_breached,
    stale_danger_zone,
    unrealized_mark_krw,
)
from stockbot.risk.review_agenda import (
    KIND_CUMULATIVE_DRAWDOWN,
    KIND_DAILY_LOSS,
    ReviewAgendaLedger,
    ReviewAgendaRecord,
)
from stockbot.risk.risk_engine import RiskEngine, RiskParams, load_portfolio_risk_limits
from stockbot.risk.risk_score_tracker import RiskScoreTracker
from stockbot.risk.stale_guard import STALE_ALERT_MINUTES, StaleStage, stale_stage
from stockbot.risk.trading_arm import (
    MAX_ARM_MINUTES,
    TRADING_ARM_FILE,
    arm_for_minutes,
    read_trading_arm,
)
from stockbot.scenario.invalidation import (
    ScenarioVerdict,
    decide_scenario_verdict,
    evaluate_candidate_invalidation,
)
from stockbot.scenario.scenario_matcher import (
    UnsupportedScenarioSetup,
    project_candidate_for_playbook,
)
from stockbot.scenario.scenario_queue import LEG1, LEG2, ScenarioState
from stockbot.scenario.trade_plan import (
    FLOOR_SOURCE_DECLARED,
    build_ladder_plan,
    build_retest_ladder_plan,
    place_dynamic_ladder,
    resolve_plan_stop_floor,
)
from stockbot.shared.contracts.candidate_schema import CandidateItem
from stockbot.shared.contracts.entry_decision_schema import (
    SCHEMA_VERSION as ENTRY_DECISION_SCHEMA_VERSION,
)
from stockbot.shared.contracts.entry_decision_schema import EntryAction, EntryDecision
from stockbot.shared.contracts.feed_models import (
    DEFAULT_MAX_SNAPSHOT_AGE_SEC,
    IndicatorFeed,
    PriceSnapshot,
)
from stockbot.shared.kis.auth import KisAuthError
from stockbot.shared.kis.client import KisReadOnlyClient
from stockbot.shared.kis.holiday_calendar import CompositeTradingDayCalendar, KrTradingCalendar
from stockbot.shared.kis.order_records import AccountCash, Holding, OrderExecutionParseError
from stockbot.shared.kis.transport import KisApiError
from stockbot.shared.paths import (
    DATA_STATE_DIR,
    resolve_observe_dir,
    resolve_state_dir,
)
from stockbot.shared.paths import (
    entry_pause_path as _entry_pause_file,  # B-2: 함수/파라미터 이름 충돌 회피 별칭
)
from stockbot.shared.paths import (
    surface_snapshot_path as _surface_snapshot_file,
)
from stockbot.shared.quant.limit_reaper import ReapParams
from stockbot.shared.quant.risk_sizer import (
    ADV_BASIS_UNAVAILABLE,
    AdvEstimate,
    RiskSizer,
    SizeMultInputs,
    SizeMultParams,
    SizingParams,
    SizingResult,
    average_daily_turnover,
    classify_market_cap_tier,
    final_size_multiplier,
    load_size_mult_params,
    load_sizing_params,
    plan_rr_ratio,
)
from stockbot.shared.utils.env_loader import Settings, TraderEnvGuard, load_env
from stockbot.shared.utils.log_partition import append_dated_jsonl
from stockbot.shared.utils.logging import configure_logging, get_logger
from stockbot.shared.utils.policy_lineage import (
    PolicyLineage,
    current_code_fingerprint,
    resolve_policy_lineage,
)
from stockbot.shared.utils.time_utils import (
    is_expired,
    is_kr_continuous_session,
    is_kr_manage_session,
    market_trading_date,
    parse_iso_or_none,
    utc_now,
    utc_now_iso,
)
from stockbot.strategies.signals.enrich.news import TAG_NEWS_VELOCITY
from stockbot.strategies.strategy_spec import (
    eligible_setup_playbooks,
    parse_disabled_strategies,
    resolve_strategy,
    select_primary_playbook,
    setup_playbook_for_strategy,
    strategy_disabled,
)
from stockbot.structure.level_map import build_structures_below
from stockbot.surface.notify import make_alert_sink
from stockbot.surface.telegram.notifier import BackgroundNotifier, TelegramNotifier

log = get_logger(__name__)

# Entry-decision absent signals (P0-2): with no live sector / MTF producer those RiskContext fields
# are None = "signal absent" — a soft penalty fires only on a REAL adverse reading, never on absence
# (honest-absent; absence-as-penalty was the pre-P0 constant bias). RSI is now wired at entry (I5,
# 2026-07-14: get_rsi producer, order_loop:1511 manage 와 동일) → RSI_OVERBOUGHT soft_code 기록 +
# final_size_multiplier overheat_mult 사이징. The book stays
# conservative where it must (absent/crossed book -> spread_too_wide hard block below).
# Tier is no longer a constant (audit 2026-06-10 M4: "large" 고정이
# 소형주 스톱 과소·수량 ~2배) — it is derived per candidate from the contract's market_cap_krw
# via classify_market_cap_tier; missing cap -> "unknown" -> each consumer's conservative
# fallback (sizer 2.0xATR, activation 30bps/25%).
# absent/crossed book -> spread_too_wide hard block. 단일 출처 = LoopParams.missing_spread_pct
# (orchestrator와 같은 sentinel — 이중정의 드리프트 차단, audit 2026-06-10 MINOR).
_MISSING_SPREAD_PCT = LoopParams.missing_spread_pct
_RISK_SCORE_LOG_NAME = "risk_score_log.jsonl"
_RECONCILE_LOG_NAME = "reconciliation_log.jsonl"
_ALERT_LOG_NAME = "alerts.jsonl"     # durable CRITICAL-alert sink (naked / daily-loss / halt / ...)
# Daily-loss / cumulative-drawdown ALERT thresholds are NOT module constants anymore (P3-1): the
# loop reads them LIVE from the active RiskEngine's params (``rt.risk_engine.params``), so the alert
# the loop EMITS and the breach the entry RiskEngine HARD-BLOCKS on are ALWAYS the same value — even
# when env overrides DAILY_LOSS_LIMIT_PCT / CUMULATIVE_DRAWDOWN_LIMIT_PCT. (Previously a module
# constant froze the *default* at import time and silently desynced from an env-tuned RiskEngine.)
# R2-a: on a daily-loss breach the loop layer AUTO-TRIPS the kill switch when AUTO_KILL_ON_BREACH is
# on (default true) — activate is idempotent + atomic, so the NEXT tick's read_active observes it and
# freezes new entries. STR-5: that auto-trip carries ``auto_release_at`` (next KR trading day's open)
# and releases itself at that instant; a MANUAL trip carries no stamp and holds until
# ``KillSwitch.deactivate``. Exits are never gated by the kill switch (the exit-not-gated invariant
# holds). The assess phase only computes + alerts + feeds the RiskEngine block; the loop layer owns
# the kill-file write.

# Naked-inventory re-alert cadence (S6, Fix C): a held bot position with no synthetic stop is a
# standing safety hazard, so a SINGLE one-shot alert is too quiet — if it is missed (or its durable
# write degraded) the position sits silently unprotected. Re-alert on the FIRST naked tick and then
# every _NAKED_REALERT_TICKS consecutive naked ticks thereafter, until the gap is resolved. Not
# per-tick (that would spam); the counter resets the moment the symbol is no longer naked.
_NAKED_REALERT_TICKS = 10


# 공존 live 슬라이스 A: managed 포지션 정체성 = (symbol, strategy_id) 복합키(shadow ③-a 의 live 미러).
# 오늘은 종목당 1 setup 이므로 복합키 ↔ symbol 이 1:1(``_managed_key_for_symbol`` 이 유일 키 해석)이라
# **거동 byte-identical** — dedup·naked·직렬화는 여전히 symbol 단위(공존 개방은 슬라이스 B). ledger 의
# per-position 관리 상태(anticipatory·seen_trading_dates)도 같은 복합키를 쓴다. in-flight 주문 마커
# (pyramid_add_markers·ladder_leg2_markers)·poll 상태(staleness·last_price)·broker-view(working order·
# external)는 symbol 유지(주문은 심볼당 직렬화·피드는 심볼 단위).
def _position_key(position: Position) -> str:
    """이 Position 의 정체성 복합키. strategy_id 부재(레거시 pre-invariant — 진입 게이트
    [entry_reject_no_strategy]가 신규 None 차단)면 bare symbol(evict 아님·관리 지속·position_store
    ``_identity_key`` 와 동형). managed 삽입·ledger 관리상태 키의 단일 SSOT."""
    return (
        make_position_key(position.symbol, position.strategy_id)
        if position.strategy_id is not None
        else position.symbol
    )


def _managed_key_for_symbol(managed: dict[str, Position], symbol: str) -> str | None:
    """이 symbol 의 유일 managed 복합키(없으면 None). 오늘 종목당 1 setup 이라 유일 — shadow
    ``_pos_key_for_symbol`` 의 live 미러. 조회/삭제 사이트가 symbol 만 아는 곳에서 복합키를 해석."""
    for key in managed:
        if symbol_of_key(key) == symbol:
            return key
    return None


def _open_buy_key_for_symbol(open_buys: dict[str, OpenBuyIntent], symbol: str) -> str | None:
    """이 symbol 의 유일 open_buy 복합키(없으면 None·1 setup 1:1). ledger.open_buys 는 복합키라
    symbol 만 아는 곳(사다리 leg1 resting 판정 등)에서 유일 키 해석."""
    for key in open_buys:
        if symbol_of_key(key) == symbol:
            return key
    return None


@dataclass(frozen=True)
class StaleProtectionParams:
    """The synthetic stop's DATA-GAP backstop (S6+). Reasoned defaults — expose via env and tune.

    The synthetic stop only protects while the loop can PRICE the position each tick. Its worst
    failure is a data gap (feed dies / get_snapshot -> None) while price craters through the stop
    UNOBSERVED — the stop never fires and the position bleeds far past its intended exit. This
    backstop treats sustained blindness NEAR the stop as a stop trigger: a managed position
    unpriced for ``unpriced_grace_sec`` seconds whose LAST seen price was within ``proximity_r`` * R
    ABOVE the stop (the danger zone — a gap-down would breach the stop unseen) is preemptively
    flattened with a market SELL. Conservative by construction: a position far above its stop is
    never touched on a gap (it was not in danger), and a short transient gap (< grace) never
    fires. Set ``enabled=False`` to fall back to alert-only (surfaced as a priced=False gap).
    """

    enabled: bool = True
    # F-6(PLAN §6-1): 판정 축 = **경과 초**(구 ticks=3/data_stale_ticks=12 틱 카운트는 "2~5s 틱"
    # 전제 — 실측 틱 16s~수 분에서 flatten ~50s~수 분·알림 ~3.3분+ 으로 출렁였다). 무가격 위험
    # 노출(가격이 스톱을 뚫는데 못 보는 시간)은 벽시계에 비례하므로 초가 옳은 축이다.
    # unpriced_grace_sec prior 60.0 = 구 의도(연속 ~3회 관측 기회 상실) x 장중 실측 pass p50 16s
    # ≈ 48s → margin 라운드(thinking-margin-of-safety). shadow 관측으로 보정(원칙 G).
    unpriced_grace_sec: float = 60.0   # blind this many SECONDS (+ danger zone) -> protective exit
    proximity_r: float = 0.5  # last seen price within this many R ABOVE the stop = danger zone
    # 알림 임계도 초 — 180.0 = heartbeat 임계와 정렬(3분 데이터 신뢰불가 = 운영자 개입급). unpriced
    # (blind)·priced-but-stale(S2-1 나이) 두 에피소드가 같은 임계를 공유한다("지속 None은 DATA_STALE
    # 에스컬레이션 필수" — far-from-stop 은 알림만, auto-exit 아님).
    stale_alert_sec: float = 180.0
    # F-2(PLAN §6-1): PRICED 스냅샷의 **나이 상한**(초). unpriced 축(blind_since)은 "가격을 못 받은"
    # 상태만 잡아서 *조회는 성공했지만 오래된* 가격을 잡지 못한다(신선으로 스톱 통과).
    # 이 상한을 넘긴 스냅샷은 manage 에서 data_ok=False → data_unreliable_hold(트레일/불타기/TP 금지).
    # **보호 스톱은 이 게이트를 받지 않는다**(F-1 선평가가 앞에 있음 — stale 이어도 스톱 아래면 청산이
    # fail-safe 방향). None = 나이 게이트 off.
    # **기본 120.0 = 차단 on**(2026-07-17 S2-1 완료로 활성 — 선결이었던 나이-stale DATA_STALE
    # 에스컬레이션이 `_note_snapshot_age` 로 섰다: priced-but-stale 이 지속되면 unpriced 와 같은
    # 경보로 표면화되므로 무음 동결이 아니다). prior 120.0 = 실측 pass 4.5~16s(장중)·p90 43s 대비
    # ~3x 여유 — 정상 틱을 stale 로 오인해 트레일을 멈추지 않으면서, 2분 넘게 묵은 가격으로
    # 트레일 상향·불타기·TP 를 하는 "가짜 낙관"은 끊는다. 오탐이어도 해는 HOLD(스톱은 F-1 선평가로
    # 항상 발동)라 비대칭적으로 안전. shadow 관측(ManageEvalRow.snapshot_age_sec 분포)으로 보정
    # (prior-first·원칙 G). env STALE_PROTECTION_MAX_AGE_SEC(<=0 = off). 귀속 = PLAN §6-1 F-2/S2-1.
    max_snapshot_age_sec: float | None = DEFAULT_MAX_SNAPSHOT_AGE_SEC

    def __post_init__(self) -> None:
        # P3-1: env-tunable. grace/alert <=0 이면 즉시 강제청산·경보 폭주, 비유한(nan/inf)이면 비교
        # 침묵 무력화(데이터갭 backstop 이 꺼짐 — 합성스톱 실패모드 가드) → boot fail-loud.
        for _name, _val in (
            ("unpriced_grace_sec", self.unpriced_grace_sec),
            ("stale_alert_sec", self.stale_alert_sec),
        ):
            if not (math.isfinite(_val) and _val > 0):
                raise ValueError(
                    f"StaleProtectionParams.{_name} must be a finite number > 0, got {_val!r}"
                )
        if not (math.isfinite(self.proximity_r) and self.proximity_r > 0):
            raise ValueError(
                f"StaleProtectionParams.proximity_r must be a finite number > 0, got {self.proximity_r!r}"
            )
        # F-2: 나이 상한은 finite > 0(off 는 None). 0/음수 = 모든 스냅샷이 stale → 트레일/TP 상시
        # 정지(무음 무력화), 비유한 = 비교 무력. env-tunable 이라 boot fail-loud(위 3종 동형).
        if self.max_snapshot_age_sec is not None and not (
            math.isfinite(self.max_snapshot_age_sec) and self.max_snapshot_age_sec > 0
        ):
            raise ValueError(
                "StaleProtectionParams.max_snapshot_age_sec must be a finite number > 0 or None, "
                f"got {self.max_snapshot_age_sec!r}"
            )


class OrderLoopHalt(Exception):
    """A fail-closed HALT: the loop must not (begin to) trade.

    Raised when boot reconcile finds held inventory it cannot positively attribute, or
    (later, in the tick) when a condition makes continued trading unsafe. Distinct from a
    crash: the supervisor treats this as a deliberate stop semantics-wise (the caller
    decides), never a silently-restartable fault.
    """


@dataclass(frozen=True)
class OrderRuntime:
    """Order-capable runtime = the read-only :class:`ObserveRuntime` + the order/exec parts.

    Holding ``order_client`` (gated at construction) is what makes this a trading runtime;
    it cannot be assembled unless trading is enabled+paper.
    """

    observe: ObserveRuntime              # read path: client/feed/osm/reconciler/activation/watcher
    order_client: BrokerOrderClient      # the ONLY state-changing broker path (gated at construction)
    sidecar: OrderSidecarRegistry        # per-order ODNO/org_no, qty_at_submit, decision
    position_store: RuntimeStateStore    # durable managed positions + declared_external
    position_manager: PositionManager    # synthetic-stop manage() decider
    indicators: IndicatorFeed            # rvol/atr; live KisIndicatorFeed by default in paper (S5)
    sizer: RiskSizer                     # fixed-risk-budget long sizing (atr-derived stop)
    risk_engine: RiskEngine              # hard-block chain + soft penalties on an entry proposal
    decider: EntryDecider                # (activation+trigger+risk+sizing) -> EntryDecision
    risk_tracker: RiskScoreTracker       # dynamic ENTER_NOW/ENTER_SMALL threshold
    kospi_regime_feed: KospiRegimeFeed | None = None  # KOSPI regime: cohort LABEL only (NOT a gate)
    # 안 B(board별 레짐): KOSDAQ 지수 feed(같은 KospiRegimeFeed 메커니즘·index_iscd 만 다름). KOSDAQ 종목의
    # conviction 소프트 배수를 자기 보드 레짐으로 라우팅. None = 미구성(env 미주입/미확정) → KOSPI 폴백
    # (byte-identical). 추가 API 콜 = 지수 1개/거래일(종목별 아님·day-cached·kospi feed 와 동형).
    kosdaq_regime_feed: KospiRegimeFeed | None = None
    # 슬라이스 A(상황인지 컨텍스트): 종목→섹터 상대 RS 조회. exit_forecast sector_bias 입력.
    # None = 미배선(sector fetch 실패/미가동) → ManageContext.sector_strength None → bias 0(byte-inert).
    # 추가 API 콜 0(스캔이 이미 build 한 SectorRsLookup 재사용·순수 조회). day-cached(전일 RS·W1 후 장중).
    # D-1: 해석 브리핑 파일 경로(LLM severity 소비 — load_severity_map mtime 캐시·None=미배선 inert).
    interpretation_path: Path | None = None
    # R3: 표면 스냅샷 경로(kr_flow_state 직독 — 유효 레짐 3번째 입력·None=미배선 inert).
    surface_snapshot_path: Path | None = None
    sector_rs_lookup: SectorRsLookup | None = None
    # B-1-6①: KR 거래일 캘린더(KIS CTCA0903R + SH-10 B1 XKRX 폴백 합성). 소비처 = ①휴장일
    # session_open 차단(진입) ②SH-10: bars_held 세션 집계 게이트(order_loop 5085 — 유령 거래일 차단)
    # ③KospiRegimeFeed 거래일-인지 stale 판정. live 청산 **제출**은 아직 session 무게이트(SH-10.5
    # 잔여 — 장외 제출은 브로커 거부 fail-loud). None/모름 = 요일-only 동작.
    trading_calendar: TradingDayCalendar | None = None  # SH-10 B1: KIS+XKRX 합성 허용(Protocol)
    # W5-L2: armed-but-denied 진입 원장(EntryAction.BLOCK/REJECT durable 영속). None=미배선(테스트 hand-build
    # rt·record 무접촉·byte-identical). build_order_runtime 이 파티션 log_dir 홈으로 구성. 기록 fail-soft.
    deny_ledger: DenyLedger | None = None
    # SH-3.6 1단계: 진입 게이트 유지율 r 계측 원장(pass 별 stage 집계·관측 전용). None=미배선(테스트
    # hand-build rt·기록 무접촉·byte-identical). deny 원장과 같은 파티션 log_dir 홈. 기록 fail-soft.
    gate_funnel: GateFunnelLedger | None = None
    # STR-5: 회고 의제 원장 — 자본보존 한도가 **경고**로 발화한 사건(누적 DD 8% 경고·일손실 2% 당일
    # 정지)의 durable 기록. deny/gate_funnel 과 같은 파티션 log_dir 홈. None=미배선(테스트 hand-build
    # rt·기록 무접촉). 기록 fail-soft·trade-inert.
    review_agenda: ReviewAgendaLedger | None = None
    # A2 DART 호재 catalyst → conviction 채널 opt-out(env CATALYST_CONVICTION_ENABLED, ManageParams 경유).
    # _tick_protect 이 이 값을 읽어 ManageContext.positive_catalyst_severity 주입 여부 결정(caller-side 게이트).
    # True=기본 ON. False → catalyst None(byte-inert). decider/position_manager 무접촉.
    catalyst_conviction_enabled: bool = True


@dataclass(frozen=True)
class BootResult:
    """The outcome of boot reconcile: what to manage, what to freeze, what to quarantine.

    ``managed`` are the positions the loop resumes (synthetic stops re-armed via manage()).
    ``blocked_symbols`` freeze new entries (clamp/surplus survivors awaiting triage).
    ``quarantined`` are operator-declared external holdings. ``dropped`` were managed but the
    balance is flat. ``declared_external`` is the FULL operator-declared external set loaded from
    the durable store — carried so the loop can PRESERVE it on every per-tick persist (re-saving
    only the bot positions must never drop the operator's declaration). The full
    :class:`RehydratePlan` is carried for logging/alerts.
    """

    managed: dict[str, Position]
    blocked_symbols: frozenset[str]
    quarantined: frozenset[str]
    dropped: frozenset[str]
    plan: RehydratePlan
    recovered: frozenset[str] = frozenset()  # crash-window BUY fills re-adopted with their stop (D)
    open_buys: dict[str, OpenBuyIntent] = field(default_factory=dict)  # surviving in-flight intents (D)
    declared_external: frozenset[str] = frozenset()
    daily_realized_pnl_krw: float = 0.0  # restored durable daily P&L (the loop resets it on a new day)
    realized_pnl_date: str = ""
    peak_equity_krw: float = 0.0  # restored durable cumulative-DD high-water mark (A3)
    session_anchor_equity_krw: float = 0.0  # R3-s2 L1: restored durable daily-loss denominator anchor
    session_anchor_date: str = ""            # the trading date the anchor belongs to (new day re-freezes)
    # M-7 time-stop: restored per-symbol seen-session sets (bars_held survives a restart). Empty for a
    # pre-slice store (backward-compat) -> the loop re-accumulates from the first priced tick.
    seen_trading_dates: dict[str, set[str]] = field(default_factory=dict)
    # M-4 피라미딩(S2): boot 소비 후 잔존한 in-flight add 마커(미체결·same-day) — ledger 로 seed 되어
    # 그 심볼의 ADD 재발화를 차단한다. 회복 grow/만료 해소된 마커는 여기 없음.
    pyramid_add_markers: dict[str, PyramidAddMarker] = field(default_factory=dict)
    # M-4 피라미딩(S3): boot 이 마커+잔고 대조로 크래시-윈도우 add 체결분을 회복 grow 한 심볼(관측성).
    pyramid_recovered: frozenset[str] = frozenset()
    # 사다리 live 배선: boot 이 유효성 대조 후 잔존한 armed leg2 트리거(leg1 position 재입양·INITIAL_RISK).
    # leg1 청산/미보유면 disarm(여기 없음). ledger 로 seed.
    ladder_triggers: dict[str, LadderTrigger] = field(default_factory=dict)
    # 사다리 leg2 in-flight 마커(S2·미해소): boot 소비 후 잔존(미체결·same-day) — leg2 재발화 차단. ledger seed.
    ladder_leg2_markers: dict[str, PyramidAddMarker] = field(default_factory=dict)
    # 사다리 leg2(S3): boot 이 마커+잔고 대조로 크래시-윈도우 leg2 체결분을 회복 grow(rebuild 수학)한 심볼.
    ladder_recovered: frozenset[str] = frozenset()

    def redacted(self) -> dict[str, object]:
        return {
            "managed": sorted(self.managed),
            "blocked_symbols": sorted(self.blocked_symbols),
            "quarantined": sorted(self.quarantined),
            "dropped": sorted(self.dropped),
            "recovered": sorted(self.recovered),
            "open_buys": sorted(self.open_buys),
            "pyramid_add_markers": sorted(self.pyramid_add_markers),
            "pyramid_recovered": sorted(self.pyramid_recovered),
            "ladder_triggers": sorted(self.ladder_triggers),
            "ladder_leg2_markers": sorted(self.ladder_leg2_markers),
            "ladder_recovered": sorted(self.ladder_recovered),
            "declared_external": sorted(self.declared_external),
            "daily_realized_pnl_krw": self.daily_realized_pnl_krw,
            "realized_pnl_date": self.realized_pnl_date,
            "peak_equity_krw": self.peak_equity_krw,
            "session_anchor_equity_krw": self.session_anchor_equity_krw,
            "session_anchor_date": self.session_anchor_date,
            "seen_trading_dates": {s: sorted(d) for s, d in self.seen_trading_dates.items()},
            "plan": self.plan.to_dict(),
        }


def build_order_runtime(
    runtime: LiveRuntime,
    *,
    finding_sink: Callable[[dict[str, object]], None] | None = None,
    sleep_fn: Callable[[float], None] = time.sleep,
    with_depth: bool = True,
    manage_params: ManageParams | None = None,
    sizing_params: SizingParams | None = None,
    activation_params: ActivationParams | None = None,
    indicators: IndicatorFeed | None = None,
    indicators_factory: Callable[[KisReadOnlyClient], IndicatorFeed] | None = None,
    kospi_regime_feed: KospiRegimeFeed | None = None,
    kosdaq_index_iscd: str | None = None,
    risk_params: RiskParams | None = None,
    alert: Callable[[str], None] | None = None,
    quote_stack: QuoteStack | None = None,
    disabled_strategies: frozenset[str] = frozenset(),
    conviction_params: ConvictionParams | None = None,
    loose_entry_params: LooseEntryParams | None = None,
    size_mult_params: SizeMultParams | None = None,
    entry_confirm_params: EntryConfirmParams | None = None,
    watcher_params: WatcherParams | None = None,
    official_turnover_lookup: Callable[[str, str], float] | None = None,
    sector_rs_lookup: SectorRsLookup | None = None,
    interpretation_path: Path | None = None,
    surface_snapshot_path: Path | None = None,
) -> OrderRuntime:
    """Assemble an order-capable runtime from a booted :class:`LiveRuntime`.

    Reuses ``build_observe_runtime`` for the read path (DRY), then adds the order client,
    sidecar registry, durable state store, position manager, and the S5 entry-decision
    collaborators (sizer / risk engine / decider / risk-score tracker). Constructing the
    :class:`KisOrderClient` ENFORCES the trading gate — it raises ``OrderGateError`` unless
    env=="prod" AND enable_trading AND confirm_live — so this LIVE-path function fails loudly
    rather than returning a runtime that silently cannot trade. The shadow runner never calls
    this function (it uses the read-only observe path); only the live runner does.

    LIVE INDICATOR FEED (S4 E2): a live order runtime is env=="prod", so the live
    :class:`KisIndicatorFeed` (rvol/atr) is built automatically when ``runtime.config.env ==
    "prod"`` — no flag — so activation can fire and live entries have real rvol/atr. The branch
    keys on the MAIN (order) ``config.env``, NEVER a P2-6 quote-split config. ``--no-live-indicators``
    opts OUT (tests/debug). An explicit ``indicators`` instance (tests) still wins; an
    ``indicators_factory`` is honoured for back-compat. With ``--no-live-indicators`` (or any
    non-prod construction) the feed stays NullIndicatorFeed and entries are a structural 0.
    """
    from stockbot.shared.legacy_retirement import require_legacy_authority
    require_legacy_authority()
    observe = build_observe_runtime(
        runtime, finding_sink=finding_sink, sleep_fn=sleep_fn, with_depth=with_depth,
        activation_params=activation_params,  # P3-1/P3-2: env-tuned activation gate thresholds
        quote_stack=quote_stack,  # P2-6: snapshot/regime polling on the second quote-only key
        disabled_strategies=disabled_strategies,  # P1(flow/13 S00): 전략 격리 스위치(진입만 veto)
        conviction_params=conviction_params,  # P2: graded conviction(등급→risk_multiplier) env
        loose_entry_params=loose_entry_params,
        size_mult_params=size_mult_params,  # P3: 컨텍스트 소프트 배수 env
        entry_confirm_params=entry_confirm_params,  # S0D X-A: 발화 틱 확인 게이트 env
        watcher_params=watcher_params,  # S0D X-2: watcher chase R:R·상한가 NEAR env
        official_turnover_lookup=official_turnover_lookup,  # L1-2: ADV 분모 공식 거래대금 seam
    )
    # P2-6: the live indicator feed (daily-bar baselines) is quote-type traffic too -> route it
    # through the SAME client the snapshot feed uses (quote client when split, main otherwise).
    quote_or_main_client = observe.quote_client or observe.client
    # B-1-6①: KR 거래일 캘린더 — 휴장일 API(CTCA0903R)는 prod quote 키에서만 작동(paper 메인 키
    # =EGW02006 → 캘린더가 honest-None을 주고 모든 소비자가 기존 동작으로 fallback, probe 실측).
    # 거래일당 1회 lazy fetch라 생성 비용 0. session_open 휴장일 차단 + regime stale 판정에 공급.
    # SH-10 B1: KIS 모름이면 XKRX 로컬 달력 폴백(observe 와 동형 합성 — 평일 공휴일 구멍 봉합).
    from stockbot.app.runtime.idle_policy import xkrx_calendar_or_none
    trading_calendar = CompositeTradingDayCalendar(
        KrTradingCalendar(quote_or_main_client), xkrx_calendar_or_none(),
    )
    # SHADOW DEFAULT: build a live indicator feed when none was injected. An explicit factory
    # (back-compat) wins; otherwise a paper order runtime defaults to KisIndicatorFeed so rvol/atr
    # are live without any flag. Branch on the MAIN config.env only (never the quote-split env).
    # Did WE build a genuinely-live feed in THIS function? Default False; set True only inside the
    # build branch below for a non-Null result. An explicitly INJECTED feed (tests) skips the branch
    # -> stays False; the --no-live-indicators opt-out injects a NullIndicatorFeed via its factory ->
    # non-Null check leaves it False. So a Null feed never triggers a stray KOSPI index read (Codex
    # MINOR-2), and an injected stub never auto-builds a regime feed.
    live_feed_built = False
    if indicators is None:
        if indicators_factory is not None:
            indicators = indicators_factory(quote_or_main_client)
        elif runtime.config.env == "prod":
            # Live order runtime — build the live rvol/atr feed. Lazy import keeps it
            # out of the module's default import graph.
            from stockbot.markets.kr.feed.kis_indicator_feed import KisIndicatorFeed
            # calendar: 위에서 만든 합성 캘린더(KIS 1차 + XKRX 폴백)를 재사용 — RVOL 세션 정규화가
            # 확정 휴장일을 인지한다(DK-7 잔여: 미주입이면 요일-only 라 휴장 평일에 부풀린 RVOL).
            indicators = KisIndicatorFeed(
                quote_or_main_client, alert=alert, calendar=trading_calendar,
            )
        live_feed_built = indicators is not None and not isinstance(indicators, NullIndicatorFeed)
    # KospiRegimeState cohort LABEL (observability axis, NOT a gate after the kospi_trend_ok
    # removal): pair the regime feed with a freshly-built LIVE indicator feed so the
    # BULL/SIDEWAYS/BEAR label can be stamped on ticks/entries for regime-stratified forward-edge
    # measurement. Skipped when a test injected `indicators` directly (no live data to label).
    if kospi_regime_feed is None and live_feed_built:
        # alert wired through (audit 2026-06-10 M3): the feed's transient-failure escalation must
        # reach the operator alert sink. Quote-type read -> quote client when the P2-6 split is
        # active. calendar = 거래일-인지 stale 판정(B-1-6①).
        kospi_regime_feed = KospiRegimeFeed(
            quote_or_main_client, alert=alert, calendar=trading_calendar
        )
    # 안 B(board별 레짐): KOSDAQ 지수 feed — kospi feed 와 동형 조건(live feed 존재)에서 index_iscd 가
    # 확정 주입됐을 때만 구성. 미주입(env 미설정/미확정)이면 None → board 라우팅 KOSPI 폴백(byte-identical).
    # 같은 quote_or_main_client·alert·calendar 공유(kospi feed 와 동일 메커니즘·이원화 0). 지수 1개/거래일.
    kosdaq_regime_feed = (
        KospiRegimeFeed(
            quote_or_main_client, index_iscd=kosdaq_index_iscd,
            alert=alert, calendar=trading_calendar, board="KOSDAQ",
        )
        if (live_feed_built and kosdaq_index_iscd) else None
    )
    # 상황인지 컨텍스트(flow_V2/manage/plan.md): 섹터 상대 RS lookup — kospi_regime_feed 와 동형 조건
    # (live feed 존재·미주입 시)에서 최신 완료 세션 anchor 로 boot 1회 build(전일 RS·day-cached). manage
    # 시점 _tick_protect 가 심볼별 정규화해 exit_forecast sector_bias 축으로 주입(shadow observe 와 단일
    # 소스 규칙). order 루프는 KR 전용(us_flow 는 별도 us_trade). fail-soft(None=sector_bias 0·byte-inert).
    # O-1(2026-07-19): 프로덕션(main)은 env-resolved 경로 2종(interpretation·surface_snapshot)을
    # run_supervised_order_loop 로 명시 주입한다 — env 해석은 resolve_state_dir/resolve_observe_dir
    # 단일 지점(writer·shadow observe main 과 SAME·구 "live 만 상수" 파리티 드리프트의 구조적 봉합).
    # 아래 자가 유도는 경로 미주입 직호출(테스트/디버그) 폴백이며 env 오버라이드를 모른다.
    if interpretation_path is None and live_feed_built:
        interpretation_path = runtime.partition.state_dir.parent / INTERPRETATION_FILENAME
    if surface_snapshot_path is None and live_feed_built:
        from stockbot.shared.paths import DATA_OBSERVE_DIR as _DOD
        surface_snapshot_path = Path(_DOD) / "surface_snapshot.json"
    if sector_rs_lookup is None and live_feed_built:
        from stockbot.app.scan.live_providers import (
            build_sector_rs_lookup_for_session,
        )
        # SH-8.15: 업종 분류는 KIS 마스터 1차. ``settings`` 미주입(LiveRuntime 은 Settings 를
        # 들고 있지 않다) → 한글 업종명 **스윕만** 생략되고 분류 자체는 정상이다(마스터 zip 은
        # 무인증 다운로드). 이름은 observe/scan 루프가 warm 해 둔 일 캐시를 공유해 읽는다.
        # 마스터·밸류·OHLCV 캐시는 이 런타임의 state 디렉터리를 쓴다 — 기본값(CWD 상대
        # ``data/state``)으로 떨어지면 설정된 디렉터리와 split-brain 이 나고, 테스트에선 실
        # 저장소 트리에 쓴다(2026-09-23 실측: 전수 pytest 가 실 kis_*_master.json 을 덮어썼다).
        sector_rs_lookup = build_sector_rs_lookup_for_session(
            utc_now(), "KR", state_dir=runtime.partition.state_dir,
        )
    order_client = KisOrderClient(
        runtime.config, runtime.token_manager, runtime.http, sleep_fn=sleep_fn,
        rate_limiter=runtime.rate_limiter,  # P2-4: SAME limiter as the read client (one per-process throttle)
    )
    return OrderRuntime(
        observe=observe,
        order_client=order_client,
        sidecar=OrderSidecarRegistry(),
        position_store=RuntimeStateStore(runtime.partition.state_dir),
        position_manager=PositionManager(manage_params),
        indicators=indicators or NullIndicatorFeed(),
        sizer=RiskSizer(sizing_params),
        risk_engine=RiskEngine(risk_params),  # RiskParams env 주입(None=기본값)
        decider=EntryDecider(),
        risk_tracker=RiskScoreTracker(runtime.partition.log_dir / _RISK_SCORE_LOG_NAME),
        kospi_regime_feed=kospi_regime_feed,
        kosdaq_regime_feed=kosdaq_regime_feed,
        sector_rs_lookup=sector_rs_lookup,
        interpretation_path=interpretation_path,
        surface_snapshot_path=surface_snapshot_path,
        trading_calendar=trading_calendar,
        # W5-L2: armed-but-denied 진입 원장 — risk_score.jsonl/reconcile 형제 위치(파티션 log_dir)에
        # 일단위 영속(파티션 firewall 승계·mode 별 분리). 기록 fail-soft(진입 평가 무차단).
        deny_ledger=DenyLedger(runtime.partition.log_dir),
        # SH-3.6 1단계: deny 원장의 **분모**를 같은 파티션에 영속(entry_deny 형제). 관측 전용.
        gate_funnel=GateFunnelLedger(runtime.partition.log_dir),
        # STR-5: 경고화된 자본보존 한도의 회고 의제 원장(entry_deny/gate_funnel 형제 위치).
        review_agenda=ReviewAgendaLedger(runtime.partition.log_dir),
        # A2: catalyst 채널 opt-out 을 ManageParams(env CATALYST_CONVICTION_ENABLED)에서 승계 → _tick_protect
        # 이 ctx 주입 여부 게이트. manage_params None(테스트/기본)이면 ManageParams() 기본(True).
        catalyst_conviction_enabled=(manage_params or ManageParams()).catalyst_conviction_enabled,
    )


def _intent_trading_date(intent: OpenBuyIntent) -> str | None:
    """STR-16: open BUY intent 의 제출 KR 거래일(``YYYY-MM-DD``). 파싱 불가 = None(미상)."""
    submitted_at = parse_iso_or_none(intent.created_at_utc)
    return market_trading_date("KR", submitted_at) if submitted_at is not None else None


def _recover_position_from_intent(
    intent: OpenBuyIntent, holding: Holding
) -> Position | None:
    """Rebuild a managed Position for a crash-window BUY fill (D): the broker's recorded purchase
    price (``holding.avg_price``) is the ACTUAL fill, the persisted intent carries the intended
    stop. Mirrors ``build_position`` W1/W2 — per_share_risk recomputed from the REAL fill, a stop
    at/above the fill rejects. Returns None on any rejection (non-finite / stop>=fill /
    construction invariant) so the held shares fall through to BLOCKED and surface as naked, never
    an invalid Position.

    ``qty`` is capped at ``intent.qty`` (Codex shakeout #3): the broker may hold MORE than the bot
    ever ordered (a manual buy mixed into the crash window). Recovering the FULL holding would put
    the bot's stop under shares it never sized — and a stop-fire would SELL them. The capped excess
    stays un-managed and surfaces in-run as a managed-surplus naked finding (loud, operator triage).
    A partial fill (holding < intent) recovers the held qty, as before."""
    fill_price = holding.avg_price
    qty = min(holding.qty, intent.qty)
    stop = intent.stop_loss
    if not math.isfinite(fill_price) or fill_price <= 0 or qty <= 0 or stop >= fill_price:
        return None
    try:
        from stockbot.strategies.strategy_spec import resolve_horizon, resolve_strategy_id

        return Position(
            run_id=intent.run_id,
            symbol=intent.symbol,
            entry_price=fill_price,
            initial_stop=stop,
            per_share_risk=fill_price - stop,
            qty_initial=qty,
            qty_open=qty,
            current_stop=stop,
            high_water_price=fill_price,
            state=PositionState.INITIAL_RISK,
            strategy_id=intent.strategy_id,  # P4: 재입양 포지션도 전략별 manage 유지(S2-2)
            structure_lo=intent.structure_lo,  # S0D-D1: 선제 손절 레벨 보존(crash-window rebuild)
            style_at_entry=(
                resolve_horizon(spec=resolve_strategy_id(intent.strategy_id))
                if intent.strategy_id else None
            ),
            # STR-16: 재입양(크래시 윈도우 복구) 포지션의 진입 거래일 = 그 BUY intent 를 **제출한**
            # 거래일(``created_at_utc`` → KR 거래일). 복구 시점(오늘) 날짜를 쓰면 크래시가 보유 지평을
            # 리셋해 60거래일 상한이 영원히 안 걸린다. 파싱 불가 = None(미상·상한 미발화).
            entry_trading_date=_intent_trading_date(intent),
            orb_low=intent.orb_low,  # P-RS-day-b
            orb_high=intent.orb_high,
            journal_trade_id=intent.order_id,
        )
    except PositionError:
        return None


def boot_rehydrate_or_halt(
    rt: OrderRuntime,
    *,
    holdings: tuple[Holding, ...] | None = None,
    now: datetime | None = None,
) -> BootResult:
    """Reconcile durable state against the live balance at boot. HALTs or returns a plan.

    Fail-closed: a corrupt/wrong-version durable store raises ``StateStoreError`` (never a
    cold-boot mistake), and any held inventory we cannot attribute raises ``OrderLoopHalt``
    — the loop must not start trading while unknown shares sit in the account.

    ``holdings`` may be injected (tests); otherwise the live balance is polled (a
    BalanceParseError on an unusable purchase price propagates — never a fabricated cost
    basis).

    CLAMP RE-PROTECTION (Risk Reviewer MAJOR-1 follow-up): a CLAMP survivor (balance < managed —
    shares sold from under us) is bot-attributable inventory whose REMAINING shares are clearly the
    bot's, so it is RE-ADOPTED clamped to the live balance qty — the synthetic stop re-arms and the
    remainder is protected, never left to bleed. A SURPLUS survivor (balance > managed — extra
    unexplained shares) is the OPPOSITE: more shares than the bot's record, an anomaly we refuse to
    auto-manage (its holding != the position qty would also break the deferred-fill accounting). It
    is NOT re-adopted — it stays blocked and is surfaced as NAKED each tick (bot_owned, no managed
    Position) for operator triage. Both clamp + surplus stay in ``blocked_symbols`` (no new entries)
    and are alerted at boot by ``run_order_loop``.
    """
    from stockbot.shared.legacy_retirement import require_legacy_authority
    require_legacy_authority()
    state = rt.position_store.load()  # StateStoreError on corrupt/wrong-version (fail-loud)
    live_holdings = holdings if holdings is not None else tuple(rt.observe.client.get_balance())
    # Resolve crash-window scale-ins from the exact ODNO row before the position-level rehydrate
    # plan sees a surplus.  If the broker cannot return that row, reconciliation is a no-op and the
    # existing surplus/HALT path remains authoritative.
    _boot_managed = dict(state.positions)
    _boot_ledger = LoopLedger(
        pyramid_add_markers=dict(state.pyramid_add_markers),
        ladder_triggers=dict(state.ladder_triggers),
        ladder_leg2_markers=dict(state.ladder_leg2_markers),
    )
    _reconcile_scale_in_markers(
        _boot_managed, _boot_ledger, live_holdings, client=rt.observe.client,
    )
    _odno_pyramid_recovered = frozenset(
        set(state.pyramid_add_markers) - set(_boot_ledger.pyramid_add_markers)
    )
    _odno_ladder_recovered = frozenset(
        set(state.ladder_leg2_markers) - set(_boot_ledger.ladder_leg2_markers)
    )
    state = replace(
        state,
        positions=dict(_boot_managed),
        pyramid_add_markers=dict(_boot_ledger.pyramid_add_markers),
        ladder_triggers=dict(_boot_ledger.ladder_triggers),
        ladder_leg2_markers=dict(_boot_ledger.ladder_leg2_markers),
    )
    plan = build_rehydrate_plan(state, live_holdings)

    if plan.requires_halt:
        raise OrderLoopHalt(
            f"boot HALT: unattributable held inventory {list(plan.halt_unattributable)} "
            f"— operator must triage before trading"
        )

    # 공존 live 슬라이스 A: managed = (symbol, strategy_id) 복합키. broker 잔고·마커는 symbol 축이라
    # state.positions/open_buys(복합키)를 symbol 로 조회할 인덱스를 구성(오늘 1:1). 재입양 position 은
    # ``_position_key`` 로 복합키 삽입.
    state_pos_by_symbol = {p.symbol: p for p in state.positions.values()}
    state_trigger_by_symbol = {t.symbol: t for t in state.ladder_triggers.values()}
    managed = {_position_key(p): p for p in plan.re_adopt}
    # Re-adopt CLAMP survivors clamped to the live balance (remaining bot shares -> protected). A
    # (n==1) surplus survivor is NOT re-adopted (anomalous extra; surfaced as naked + blocked below).
    # 공존 B F-1(R4): 클램프 배분 — 그 심볼의 durable setup 들을 **저장 순서대로** 잔고 한도 내 재입양
    # (setup 별 min(qty_open, 잔여) — 보유 전량에 스톱 보존·부족분만 절삭). n==1 이면 alloc == balance_qty
    # 로 기존 단일 클램프와 byte-identical. 배분 소진 후 alloc 0 인 setup 은 재입양 안 함(그 몫 소멸).
    for sym, balance_qty in plan.clamp_and_block:
        _remaining = balance_qty
        for _p in state.positions.values():
            if _p.symbol != sym:
                continue
            _alloc = min(_p.qty_open, _remaining)
            if _alloc <= 0:
                continue
            _clamped = replace(_p, qty_open=_alloc)
            managed[_position_key(_clamped)] = _clamped
            _remaining -= _alloc
    # RECOVER crash-window BUY fills (D): a held symbol with a persisted open-BUY intent but no
    # persisted Position is rebuilt from the broker's fill price + the intended stop and re-adopted
    # — the synthetic stop re-arms instead of HALTing. A recovery that cannot form a VALID Position
    # (stop at/above the fill, etc.) falls through to BLOCKED so the shares surface as naked (never
    # a fabricated/invalid Position). Idempotent: the recovered position is persisted next tick and
    # its open-buy intent pruned, so a subsequent boot re-adopts via `re_adopt`, not here again.
    #
    # 공존 B F-1(R2): 심볼에 durable setup 이 공존하면 이 intent 의 체결분 = **잔여**(잔고 - Σ 재입양 qty)
    # 뿐이다 — holding.qty 그대로 쓰면 다른 setup 의 주식까지 이 intent 로 과관리(phantom). 회복 수량 =
    # min(잔여, intent.qty)(_recover_position_from_intent cap), 회복 체결가 = 심볼 혼합 평단에서 재입양
    # setup 들의 기여를 제거한 **유도 체결가**((bq·avg - Σ qty·entry)/잔여 — durable entry 는 OSM fill
    # VWAP=broker 원장 정합). durable 0 이면 잔여==bq·유도가==avg 로 기존 경로와 byte-identical.
    # 유도가 비유한/<=0 또는 잔여<=0 → 회복 거부(fail-safe blocked·날조 금지).
    holding_by_symbol = {h.symbol: h for h in live_holdings}
    # unbuilt intent(포지션 미빌드) = 회복 소스 — built setup 의 미프룬 intent 를 잘못 집지 않게 복합키로
    # 필터(직렬화로 심볼당 최대 1·레거시 오염 시 저장 순 첫 것 = 결정론).
    _unbuilt_intent_by_symbol: dict[str, OpenBuyIntent] = {}
    for _k, _ob in state.open_buys.items():
        if _k not in state.positions and _ob.symbol not in _unbuilt_intent_by_symbol:
            _unbuilt_intent_by_symbol[_ob.symbol] = _ob
    recovered: set[str] = set()
    recover_rejected: set[str] = set()
    for sym in plan.recover_buy_fill:
        _intent = _unbuilt_intent_by_symbol.get(sym)
        _h = holding_by_symbol[sym]
        _already_qty = sum(p.qty_open for p in managed.values() if p.symbol == sym)
        _rem = _h.qty - _already_qty
        if _intent is None or _rem <= 0:
            recover_rejected.add(sym)  # 방어: intent 부재/잔여 없음 — 재고는 naked 기계 소관
            continue
        if _already_qty > 0:
            _derived = (_h.qty * _h.avg_price - sum(
                p.qty_open * p.entry_price for p in managed.values() if p.symbol == sym
            )) / _rem
            if not math.isfinite(_derived) or _derived <= 0:
                recover_rejected.add(sym)  # 유도가 무효 → 날조 금지·fail-safe
                continue
            _h = replace(_h, qty=_rem, avg_price=_derived)
        pos = _recover_position_from_intent(_intent, _h)
        if pos is not None:
            managed[_position_key(pos)] = pos
            recovered.add(sym)
        else:
            recover_rejected.add(sym)
    blocked = (
        frozenset(sym for sym, _ in plan.clamp_and_block)
        | frozenset(sym for sym, _ in plan.surplus_block)
        | frozenset(recover_rejected)
    )
    # M-4 피라미딩 in-flight add 마커 소비(S2/S3 폐쇄 — recover_buy_fill 의 add-side 대칭). 마커 =
    # "add BUY 가 broker 에 제출됐고 grow 가 아직 durable 아님"의 유일 durable 증거. 잔고를 대조해:
    #   B1 grow 이미 durable(count>=expected) → 해소(정상 경로는 grow+해소가 같은 원자 save 라 미도달·
    #      방어적 — boot 은 임의 파일 상태에 강건해야 함)
    #   B2 잔고 == orig+add(크래시-윈도우에 add 전량 체결·plan 은 surplus_block) → **회복 grow**(마커의
    #      add_qty·관측가로 정상 grow 와 동일 수학) → 재입양·차단 해제·마커 해소 (S3 자연 폐쇄)
    #   B3 잔고 == orig(미체결) → same-day: 마커 유지(ADD 재발화 차단 = S2 폐쇄·첫 주문이 VI/지연으로
    #      broker 에 살아있을 수 있음) / 지난 거래일: KR 일반주문 당일유효 → 주문 사망 확정 → 자동 해소
    #   B4 그 외(부분체결 등) → 마커 유지(fail-safe 차단) + 기존 clamp/surplus 기계가 재고 처분(변경 0)
    #   B5 포지션 자체가 durable 에 없음 → 잔고 0 이면 orphan 해소·보유 중이면 유지(halt/naked 기계 불간섭)
    _boot_now = now if now is not None else utc_now()
    _today = market_trading_date("KR", _boot_now)

    # 공존 B: 마커(pyramid/ladder)가 소유한 setup 의 durable 포지션을 복합키로 정확 해석. marker.strategy_id
    # 있으면 (symbol, strategy) 복합키로(같은 종목 2 setup 공존 시 정확 setup), 부재(레거시)면 symbol 유일키
    # 폴백. 재입양(managed·복합키)에 이미 있으면 그것, 없으면 state.positions(값 복합키·pos.symbol/strategy)
    # 에서 찾는다.
    _state_pos_by_key = {_position_key(p): p for p in state.positions.values()}

    def _marker_pos_durable(sym: str, strat: str | None) -> Position | None:
        if strat is not None:
            _k = make_position_key(sym, strat)
            if _k in managed:
                return managed[_k]
            if _k in _state_pos_by_key:
                return _state_pos_by_key[_k]
        return state_pos_by_symbol.get(sym)  # 레거시 폴백(1:1)

    pyramid_recovered: set[str] = set(_odno_pyramid_recovered)
    surviving_markers: dict[str, PyramidAddMarker] = {}
    for sym, marker in state.pyramid_add_markers.items():
        bq = holding_by_symbol[sym].qty if sym in holding_by_symbol else 0
        pos_durable = _marker_pos_durable(sym, marker.strategy_id)
        if pos_durable is None:  # B5
            if bq > 0:
                surviving_markers[sym] = marker  # 재고는 기존 halt/naked 기계 소관 — 마커는 유지만
            continue  # bq == 0: orphan(포지션도 재고도 없음) → 해소
        _target_qty = marker.orig_qty_open + marker.add_qty
        if (
            pos_durable.pyramid_count >= marker.expected_pyramid_count
            and pos_durable.qty_open >= _target_qty
        ):  # B1: count alone is insufficient after a partial fill/reboot
            log.info("pyramid_marker_resolved_grow_durable", extra={"symbol": sym})
            continue
        _delta = bq - pos_durable.qty_open
        if pos_durable.qty_open < bq <= _target_qty and _delta > 0:  # B2 — partial/full fill
            # Balance is position-level: this delta may be a manual/other-setup BUY.  Without an
            # ODNO-keyed execution row, attribution is unknown and automatic grow is forbidden.
            surviving_markers[sym] = marker
            log.critical(
                "pyramid_marker_order_fate_unresolved",
                extra={"symbol": sym, "odno": marker.broker_order_no, "balance_delta": _delta},
            )
            continue
        if bq == marker.orig_qty_open:  # B3 — add 미체결
            if marker.trading_date != _today:
                # KR 일반주문 = 당일 유효. 지난 거래일 마커 + 잔고 미성장 = 첫 add 주문 사망 확정 →
                # 자동 해소(ADD 재발화 허용). same-day 는 주문이 broker 에 살아있을 수 있어 유지.
                log.info(
                    "pyramid_marker_expired_day_order",
                    extra={"symbol": sym, "marker_date": marker.trading_date, "today": _today},
                )
                continue
            log.warning(
                "pyramid_marker_unfilled_blocking_adds",
                extra={"symbol": sym, "add_qty": marker.add_qty,
                       "detail": "same-day in-flight add unresolved — ADD re-fire blocked "
                                 "(auto-clears next trading day; KR day-order expiry)"},
            )
            surviving_markers[sym] = marker
            continue
        # B4 — 부분체결/기타 발산: 마커 유지(차단) + 기존 clamp/surplus fail-safe 가 재고 소유.
        log.warning(
            "pyramid_marker_divergent_balance",
            extra={"symbol": sym, "balance": bq, "orig": marker.orig_qty_open,
                   "add_qty": marker.add_qty},
        )
        surviving_markers[sym] = marker
    # Surviving open-BUY intents carried into the run's ledger (Fix D): an intent whose Position now
    # exists (recovered/re_adopted -> in `managed`) is pruned; the rest SURVIVE — most importantly an
    # in-flight BUY whose fill had not yet reached the balance at this boot poll (symbol not held, so
    # not in recover_buy_fill). Seeding these into the ledger keeps them persisted (not wiped by the
    # first per-tick save), so once the fill appears a LATER restart recovers it via recover_buy_fill
    # instead of HALTing. The narrow window between that fill landing and the next restart still fails
    # SAFE — the held-but-unattributed shares surface as naked (loud), never silently abandoned.
    #
    # C3 S6b PAPER LIMITATION (documented, not a regression): a partial-entry Position is re-adopted
    # here and its intent pruned (sym in managed). If the broker BUY REMAINDER is still live after the
    # restart, the fresh OSM has no order, so the working-BUY exit gate cannot see it: a stop firing
    # could submit a SELL while the remainder fills, which kis_holding_view rejects (fail-LOUD,
    # never silent). Any remainder that fills surfaces as a managed-surplus naked finding (loud). This
    # edge is identical pre-C3 (recover_buy_fill rebuilt a position with the same exposure) and is
    # inherent to paper having NO working-order inquiry; prod's order inquiry closes it. For an
    # attended shakeout (seconds-long market fills) it is effectively unreachable.
    surviving_open_buys = {
        sym: intent for sym, intent in state.open_buys.items() if sym not in managed
    }
    # 사다리 leg2 in-flight 마커 소비(S2/S3 — pyramid marker 와 동형 로직·grow 만 rebuild 수학). 마커 =
    # "leg2 BUY 가 제출됐고 grow 가 아직 durable 아님"의 유일 증거. 잔고 대조:
    #   B2 잔고==orig+add(크래시-윈도우 leg2 전량 체결) → 회복 grow(rebuild 수학·재입양·차단 해제·마커 해소)
    #   B3 잔고==orig(미체결) → same-day: 마커 유지(leg2 재발화 차단) / 지난 거래일: day-order 만료 자동해소
    #   기타: 마커 유지(fail-safe 차단)
    # 공존 B: 사다리 트리거를 복합키로 해석(leg2 마커의 setup 정확 매칭). LadderTrigger 는 값에 symbol·
    # strategy_id 를 담으므로 make_position_key 로 키 재구성(slice A dict 키와 동일 스킴).
    _state_trigger_by_key = {
        make_position_key(t.symbol, t.strategy_id): t for t in state.ladder_triggers.values()
    }

    def _marker_trigger(sym: str, strat: str | None) -> LadderTrigger | None:
        if strat is not None:
            return _state_trigger_by_key.get(make_position_key(sym, strat))
        return state_trigger_by_symbol.get(sym)  # 레거시 폴백(1:1)

    ladder_recovered: set[str] = set()
    surviving_leg2_markers: dict[str, PyramidAddMarker] = {}
    for sym, marker in state.ladder_leg2_markers.items():
        bq = holding_by_symbol[sym].qty if sym in holding_by_symbol else 0
        pos_durable = _marker_pos_durable(sym, marker.strategy_id)
        if pos_durable is None:
            if bq > 0:
                surviving_leg2_markers[sym] = marker  # 재고는 halt/naked 기계 소관 — 마커 유지만
            continue
        trig = _marker_trigger(sym, marker.strategy_id)
        _target_qty = marker.orig_qty_open + marker.add_qty
        _delta = bq - pos_durable.qty_open
        if pos_durable.qty_open < bq <= _target_qty and _delta > 0 and trig is not None:
            surviving_leg2_markers[sym] = marker
            log.critical(
                "ladder_marker_order_fate_unresolved",
                extra={"symbol": sym, "odno": marker.broker_order_no, "balance_delta": _delta},
            )
            continue
        if bq == marker.orig_qty_open:  # B3 — leg2 미체결
            if marker.trading_date != _today:
                log.info(
                    "ladder_leg2_marker_expired_day_order",
                    extra={"symbol": sym, "marker_date": marker.trading_date, "today": _today},
                )
                continue  # KR 일반주문 만료 → leg2 재발화 허용(마커 해소)
            surviving_leg2_markers[sym] = marker  # same-day 유지(차단)
            continue
        surviving_leg2_markers[sym] = marker  # 부분체결/발산 → 유지(fail-safe)
    # armed leg2 트리거 소비: leg1 position 이 재입양(managed·INITIAL_RISK)돼야 leg2 arm 이 유효. 청산/
    # 미보유/상태 진행이면 disarm(drop). 회복 grow 로 leg2 가 이미 체결된 심볼은 트리거도 해소(2-leg 종료).
    # trig_key = 트리거 dict 키(state.ladder_triggers). leg1 position/open_buys 대조는 **symbol 로 유일
    # 해석**(1 setup 1:1 — 복합키 dict 이나 그 심볼의 유일 엔트리). ladder_recovered 는 symbol 집합.
    surviving_open_buy_syms = {intent.symbol for intent in surviving_open_buys.values()}
    surviving_triggers: dict[str, LadderTrigger] = {}
    for trig_key, trig in state.ladder_triggers.items():
        _tsym = trig.symbol
        _resolved = _position_for_setup(managed, _tsym, trig.strategy_id)
        pos = _resolved[1] if _resolved is not None else None
        if _tsym in ladder_recovered:
            # 회복 grow 로 leg2 체결 완료. C4a(감사 S3 해소): 트리거가 leg3 를 보유하면 여기서도
            # rearm(_submit_ladder_leg2 동형 승격) — rearm 이 end-of-tick persist 前 크래시로 미영속
            # 이어도 boot 가 재구성해 leg3 가 침묵 소실되지 않는다. 유효성 게이트 = 회복 position 이
            # INITIAL_RISK(아래 일반 disarm 조건과 동일 — 청산/상태진행이면 rearm 무의미). 2-leg(leg3
            # 없음)는 종전대로 해소(사다리 종료).
            if (
                trig.leg3_price is not None and trig.leg3_qty is not None
                and pos is not None and pos.state is PositionState.INITIAL_RISK
            ):
                surviving_triggers[trig_key] = replace(
                    trig, leg1_price=trig.leg2_price, leg2_price=trig.leg3_price,
                    leg2_qty=trig.leg3_qty, leg3_price=None, leg3_qty=None,
                )
                log.info(
                    "ladder_leg3_rearmed_boot",
                    extra={"symbol": _tsym, "leg3": trig.leg3_price, "leg3_qty": trig.leg3_qty},
                )
            continue
        # leg1 position 이 INITIAL_RISK 로 재입양됐거나(leg2 arm 유효) leg1 이 아직 미체결(open_buys, leg1
        # 체결 후 arm 의미)이면 트리거 유지. 청산/상태진행/미보유면 disarm.
        if pos is not None and pos.state is PositionState.INITIAL_RISK:
            surviving_triggers[trig_key] = trig
        elif _tsym in surviving_open_buy_syms:
            surviving_triggers[trig_key] = trig  # leg1 resting 회복 — leg2 arm 은 leg1 체결 후 의미
        else:
            log.info("ladder_trigger_disarmed_boot", extra={"symbol": trig.symbol})
    return BootResult(
        managed=managed,
        blocked_symbols=blocked,
        quarantined=frozenset(plan.quarantine_external),
        dropped=frozenset(plan.drop),
        recovered=frozenset(recovered),
        open_buys=surviving_open_buys,
        plan=plan,
        declared_external=state.declared_external,
        daily_realized_pnl_krw=state.daily_realized_pnl_krw,
        realized_pnl_date=state.realized_pnl_date,
        peak_equity_krw=state.peak_equity_krw,
        session_anchor_equity_krw=state.session_anchor_equity_krw,
        session_anchor_date=state.session_anchor_date,
        seen_trading_dates=state.seen_trading_dates,  # M-7: restore durable seen-session sets
        pyramid_add_markers=surviving_markers,  # M-4 S2: 잔존 마커 → ledger seed(ADD 재발화 차단)
        pyramid_recovered=frozenset(pyramid_recovered),  # M-4 S3: 회복 grow 관측성
        ladder_triggers=surviving_triggers,  # 사다리: 유효 armed leg2 트리거 → ledger seed
        ladder_leg2_markers=surviving_leg2_markers,  # 사다리 S2: 잔존 leg2 마커(재발화 차단)
        ladder_recovered=frozenset(ladder_recovered) | _odno_ladder_recovered,
    )


# --------------------------- S4b/S6: the per-tick order cycle ---------------------------


@dataclass
class LoopLedger:
    """Mutable cross-tick accounting the loop threads alongside ``managed`` (S6).

    ``managed`` alone is insufficient once exits POP positions: a now-FILLED entry BUY stays
    in ``osm.all_orders()`` forever, so after an exit removes its symbol the deferred-fill
    builder (D') would RESURRECT the position from that stale FILLED BUY. ``built_order_ids``
    is the guard — a BUY order is FULLY processed (built/grown to its terminal cum, or rejected)
    exactly once and never reconsidered (C3 S6b: a partially-filled BUY is built then grown across
    ticks and only joins this set when TERMINAL). ``exited_order_ids``
    is the symmetric guard for SELL exits (realize + pop exactly once). ``realized_pnl_krw``
    accumulates closed-exit P&L for the MTM bridge; ``naked_ticks`` counts CONSECUTIVE naked ticks
    per symbol so the naked-inventory CRITICAL alert re-fires on a cadence (first tick, then every
    _NAKED_REALERT_TICKS) instead of one-shot — a standing unprotected position must stay loud.

    The loop (``run_order_loop``) owns ONE ledger and threads it through every tick. A direct
    ``order_tick`` call with no ledger gets a fresh one (single-tick semantics) — backward
    compatible with the S4b/S5 tests, which never pop and so never need the resurrection guard.
    """

    built_order_ids: set[str] = field(default_factory=set)
    exited_order_ids: set[str] = field(default_factory=set)
    realized_pnl_krw: float = 0.0
    realized_pnl_date: str = ""  # the trading date realized_pnl_krw belongs to (durable daily reset)
    # R3-s2 L1: 일손실 게이트 분모 = "그 날 첫 관측 평가자본" 앵커(장중 재소싱 변동분을 분모로 쓰지 않음).
    # 당일 첫 성공 equity 소싱 시 동결(_tick_sync), 새 날엔 session_anchor_date 불일치로 재동결. durable
    # (RuntimeState 로 persist/restore) → 같은 날 재시작이 분모를 리셋하지 않는다. 0.0/"" = 미동결.
    session_anchor_equity_krw: float = 0.0
    session_anchor_date: str = ""
    # v3-safety F1(2026-07-06): 앵커 provenance — False = 이 프로세스 런이 injected fallback 으로
    # 동결함(첫 틱 live 소싱 실패). 당일 첫 성공 live 소싱이 1회 재동결해 치유. **기본값 True(확정)**:
    # 플래그를 심지 않은 모든 경로(재시작 복원·수동 시딩)가 "재동결 금지"로 수렴 — "그 날 고정"
    # 불변식이 기본이고, 치유 재동결은 fallback 동결 그 시점에 명시적으로 False 를 심은 런에서만
    # 발동한다(잊힌 플래그 = 안전 방향·latent coupling 원천 제거).
    session_anchor_live: bool = True
    naked_ticks: dict[str, int] = field(default_factory=dict)  # consecutive naked ticks per symbol
    daily_loss_alerted: bool = False  # dedup the daily-loss breach alert (alert on transition only)
    gate_inert_alerted: bool = False  # dedup the daily-loss-gate-INERT alert (no live equity) (Fix I)
    equity_stale_alerted: bool = False  # dedup the account-equity-stale alert (live source failed, +ve fallback) (C8)
    # A3 누적 drawdown circuit-breaker. peak_equity_krw = durable high-water mark(boot에서 store로 seed,
    # 매 틱 save로 영속 → 재시작이 drawdown을 리셋하지 않음). cumulative_dd_alerted = breach 알림 dedup
    # (transition only; in-memory라 재시작 후 재breach면 재알림 — daily_loss_alerted와 동일 정책).
    peak_equity_krw: float = 0.0
    cumulative_dd_alerted: bool = False
    # Kill switch vs RESTING LIMIT BUY (deep-review 2026-06-10 MAJOR): the kill switch blocks NEW
    # submissions but cannot un-rest an already-ACKNOWLEDGED L1/L2 pullback LIMIT — it can FILL and
    # acquire NEW exposure AFTER the red button. Auto-cancel needs the L3 cancel path (probe-gated:
    # paper working-order visibility / partial-fill-on-cancel race), so until L3 the loop SURFACES
    # the condition loudly (transition-dedup; re-arms when the kill switch releases).
    kill_resting_buy_alerted: bool = False
    protect_unknown_ticks: dict[str, int] = field(default_factory=dict)  # consecutive UNKNOWN-protective-SELL ticks (Fix E)
    # C3 S6b — partial-entry build+grow. A BUY that PARTIALLY fills builds a Position on its first
    # filled share (synthetic stop armed immediately) and GROWS as later partials land on the SAME
    # order, until the order is TERMINAL. ``entry_order_symbol`` maps such an in-progress BUY to the
    # symbol whose Position it built (resurrection-safe growth ownership — only the building order may
    # grow its Position); ``entry_applied_cum`` is the last cum_filled_qty folded in (idempotency —
    # skip a no-op tick). The order moves to ``built_order_ids`` (done, never reconsider) ONLY when it
    # reaches a TERMINAL state with its final cum applied; while non-terminal it is re-processed each
    # tick to grow. ``exit_deferred_ticks`` counts consecutive ticks a protective exit was DEFERRED
    # because the entry BUY was still working (a SELL must never coexist with a growing BUY — paper
    # balance truth cannot separate a BUY's later fill from a manual buy), so the deferral alerts on a
    # cadence instead of silently waiting.
    entry_order_symbol: dict[str, str] = field(default_factory=dict)
    entry_applied_cum: dict[str, int] = field(default_factory=dict)
    exit_deferred_ticks: dict[str, int] = field(default_factory=dict)
    # Open BUY entry intents (symbol -> intent) submitted-but-not-yet-built into a Position. Durable
    # via the per-tick save so a crash between fill and Position-build can be re-adopted at boot with
    # the intended stop (Fix D). Pruned when the Position is built (symbol in managed) or the order
    # dies unfilled.
    open_buys: dict[str, OpenBuyIntent] = field(default_factory=dict)
    # Per-symbol staleness for the synthetic stop's data-gap backstop (S6+): consecutive
    # unpriced ticks, and the last PRICED price seen. A managed position blind for too long
    # while its last sighting was near its stop is preemptively flattened (_stale_protection).
    staleness: dict[str, int] = field(default_factory=dict)
    # F-6: unpriced 에피소드 **시작 시각** — 판정 축이 초이므로 카운터가 아니라 시각을 영속한다.
    # unpriced 관측 시 setdefault(최초만), priced 관측 시 pop. (staleness 틱 카운터는 로깅/계측용 유지.)
    blind_since: dict[str, datetime] = field(default_factory=dict)
    # S2-1/F-6: **priced-but-stale** 에피소드 시작 시각 — 나이 축 형제(같은 초 판정·같은
    # stale_alert_sec·``alerted_stale`` dedup 공유 — 둘 다 "이 심볼의 데이터를 신뢰할 수 없다").
    age_stale_since: dict[str, datetime] = field(default_factory=dict)
    last_price: dict[str, float] = field(default_factory=dict)
    alerted_stale: set[str] = field(default_factory=set)  # dedup the DATA_STALE prolonged-blindness alert
    # STR-15 §8 시세 stale 단계(5/15/30분): **피드 수준** 마지막 성공 관측 시각. 심볼별 나이
    # (``age_stale_since``·초 단위 합성스톱 backstop)와 다른 거친 축 — "아무 시세도 못 받은 지 몇 분"
    # 이다. **실가격을 받은 틱에만** 전진한다(비영속 — 부팅 직후 첫 시세 전까지 None = 나이 미상 =
    # ``stale_stage(None)`` → ENTRY_FROZEN. 부팅 시각으로 anchor 하면 죽은 피드가 15 분간 FRESH 로
    # 위장했다·safety-audit S3-5).
    feed_fresh_at: datetime | None = None
    #: 30분 운영자 호출 alert 의 에피소드 dedup(신선 복귀 시 재무장).
    feed_stale_alerted: bool = False
    # M-4 피라미딩(S2 폐쇄): in-flight add BUY 멱등 마커(symbol -> marker). ``_submit_pyramid_add`` 가
    # broker 콜 前 기록·**즉시 durable persist**(진입 open_buys 와 달리 lost-marker = fail-OPEN[add 재발화 =
    # 이중 매수]라 end-of-tick persist 로 부족 — 비대칭 명시). balance-confirmed grow 시 해소(같은 end-of-tick
    # 원자 save 로 durable). 마커 존재 = 그 심볼 ADD 재발화 차단(멱등 키). boot 이 잔고 대조로 소비
    # (회복 grow / 차단 / day-order 만료 자동해소) 후 잔존분을 여기로 seed.
    pyramid_add_markers: dict[str, PyramidAddMarker] = field(default_factory=dict)
    # 사다리 live 배선: armed leg2 합성 트리거(symbol -> trigger). leg1 체결(=Position 생성) 후 arm,
    # leg2 체결/무효화 시 해소. broker 에 미리 걸지 않고(동시 복수 지정가 금지 제약) 관측가 터치 시 그 틱
    # MARKET BUY(피라미딩 마커 기계 재사용) + shadow `_rebuild_position_on_leg` 동형 grow. **durable 영속**
    # (RuntimeState round-trip) — 2차 앞당김 추적 상태(min/prev)도 여기 담아 재시작이 침투/상승 카운트를
    # 잃지 않게 한다(shadow ShadowPlan D7 영속과 동형). boot 이 잔고/포지션 대조로 소비(회복 arm / 해소).
    ladder_triggers: dict[str, LadderTrigger] = field(default_factory=dict)
    # 사다리 leg2 in-flight 멱등 마커(S2 폐쇄·PyramidAddMarker 기계 재사용·별도 dict). leg2 MARKET BUY 를
    # broker 에 제출하기 前 즉시-persist(진입 open_buys 와 달리 lost-marker = fail-OPEN[leg2 재발화 = 이중
    # 매수]라 즉시 쓰기 강제). balance-confirmed grow 시 해소. 피라미딩 마커와 **별도 dict** — 사다리 grow 는 rebuild 수학
    # (pyramid stop-raise 아님)이라 boot 회복 경로가 다르다(같은 마커 dict 를 공유하면 회복 grow 가 잘못된
    # 수학을 쓴다). 마커 존재 = 그 심볼 leg2 재발화 차단(멱등 키). boot 이 잔고 대조로 소비(회복 grow / 차단
    # / day-order 만료 자동해소).
    ladder_leg2_markers: dict[str, PyramidAddMarker] = field(default_factory=dict)
    # S0D-D1: 선제 손절 상태(per-symbol·per-tick 전이). ledger 전용(재시작 시 conservative 재축적 —
    # shadow 는 D7 영속이나 live 는 ledger transient·양쪽 안전). 청산 시 정리(prune 경로).
    anticipatory: dict[str, AnticipatoryState] = field(default_factory=dict)
    # M-7 time-stop(live 배선 s1): per-symbol 관측된 서로 다른 KR trading_date 집합. priced manage 틱마다
    # 그 날의 date add → bars_held = len(seen)-1(진입일=bar 0) → ManageContext.bars_held 로 전달(shadow
    # ShadowPosition.seen_trading_dates 와 판정 동형·같은 market_trading_date SSOT). anticipatory 와 달리
    # **durable 영속**(RuntimeState round-trip): shadow D7 과 동형으로 재시작이 세션 카운트를 리셋하지
    # 않는다 — 진입 후 어느 날 관측됐는지의 진실은 durable 기록뿐이라 캘린더 소급 재구축은 look-ahead 위험.
    # 구 state(필드 부재) 복원 = 빈 dict → 첫 priced 틱부터 재축적(honest). 청산 시 정리(prune 경로).
    seen_trading_dates: dict[str, set[str]] = field(default_factory=dict)


@dataclass(frozen=True)
class ManageEvalRow:
    """One managed position's synthetic-stop DRY-RUN for one tick.

    ``order_tick`` runs ``PositionManager.manage`` on a fresh snapshot and RECORDS the
    result; it does NOT mutate the position and does NOT submit the SELL (submission is
    STUBBED until S6). ``would_exit`` marks a PARTIAL/FULL exit the manager asked for — what
    S6 will execute. ``priced`` is False when no usable snapshot was available this tick,
    meaning the synthetic stop could NOT be evaluated — a real protection gap to surface,
    never silently swallowed.
    """

    symbol: str
    action: str               # PositionAction.value
    reason: str
    would_exit: bool          # PARTIAL_EXIT / FULL_EXIT — what S6 would submit
    exit_qty: int
    new_stop_loss: float
    priced: bool
    # F-2(PLAN §6-1): 이 판정이 소비한 가격의 **나이**(초) = now - snapshot.ts_iso. ``priced`` 는
    # "가격을 받았나"만 말할 뿐 "얼마나 묵었나"를 말하지 않아, 3분 된 가격이 신선과 구분되지 않았다.
    # None = 나이 미상(ts_iso 파싱 불가) · now 미주입(구 호출부/단일틱 테스트) · unpriced.
    # **관측 전용** — 판정 반영은 data_ok(나이 게이트)가 이미 했다. shadow 표본으로 상한을 조인다.
    snapshot_age_sec: float | None = None
    # 코어 decider가 생산한 선택/검토 대안 원본. 표면이나 sink에서 재구성하지 않는다.
    evaluated_at_utc: str | None = None
    decision: dict[str, object] | None = None
    # STR-19: 이 판정이 실제 소비한 숫자(``ManageResult.reason_facts`` 그대로). sink 가 원장
    # 이벤트에 각인해 표면이 문장으로 렌더한다 — 여기서 나르지 않으면 sink 가 같은 공식을 다시
    # 계산해야 한다(이원화). 코어 decider 를 거치지 않은 합성 행(stale/anticipatory/news)은 빈 dict.
    reason_facts: Mapping[str, float] = field(default_factory=dict)

    def to_dict(self) -> dict[str, object]:
        return {
            "symbol": self.symbol,
            "action": self.action,
            "reason": self.reason,
            "would_exit": self.would_exit,
            "exit_qty": self.exit_qty,
            "new_stop_loss": self.new_stop_loss,
            "priced": self.priced,
            "snapshot_age_sec": self.snapshot_age_sec,
            "evaluated_at_utc": self.evaluated_at_utc,
            "decision": self.decision,
            "reason_facts": dict(self.reason_facts),
        }


@dataclass(frozen=True)
class FillBuildRow:
    """One deferred-fill -> Position build/grow for one entry BUY order (C3 S6b).

    After the reconcile sweep records a KIS entry fill into the OSM, ``_build_position_on_fill``
    turns a BUY with filled shares (PARTIALLY_FILLED or FILLED) into a managed Position and GROWS
    it as later partials land. ``built`` False means build_position rejected the FIRST fill (W2
    stop-at-or-above-fill, a non-finite price, a construction guard) — the shares are held but
    UNMANAGED and surfaced LOUDLY (go-flat is S6), never silently adopted. ``grown`` True marks a
    later tick that increased an existing Position's qty (and re-derived its VWAP entry) rather than
    a first build; ``qty`` is then the new (cumulative) qty_open and ``fill_price`` the new entry.
    """

    symbol: str
    osm_order_id: str
    built: bool
    qty: int = 0
    fill_price: float = 0.0
    reject: str | None = None
    detail: str = ""
    grown: bool = False

    def to_dict(self) -> dict[str, object]:
        return {
            "symbol": self.symbol,
            "osm_order_id": self.osm_order_id,
            "built": self.built,
            "qty": self.qty,
            "fill_price": self.fill_price,
            "reject": self.reject,
            "detail": self.detail,
            "grown": self.grown,
        }


@dataclass(frozen=True)
class EntrySubmissionRow:
    """What the S5 entry path did for one would_trigger candidate.

    ``submitted`` True means ONE entry BUY reached the broker and was acked (OSM ACKNOWLEDGED
    + sidecar ODNO attached) — a MARKET buy (IMMEDIATE) or a resting LIMIT buy (PULLBACK_LIMIT,
    L1/L2). ``submitted`` False with ``action`` an EntryAction means the decider declined
    (REJECT / BLOCK / WATCH_TRIGGER / ...); with ``action`` ``"no_submit"`` it never reached the
    decider (e.g. a PULLBACK_LIMIT whose watcher price was missing). ``action`` ``"submit_error"``
    means submit_buy raised: the OSM order is UNKNOWN (fail-closed, BLOCKING) and the reconcile
    sweep owns its fate (MAJOR-2: never assume flat).
    """

    symbol: str
    submitted: bool
    action: str                       # EntryAction.value | "no_submit" | "submit_error"
    reason: str
    qty: int = 0
    osm_order_id: str | None = None
    broker_order_no: str | None = None

    def to_dict(self) -> dict[str, object]:
        return {
            "symbol": self.symbol,
            "submitted": self.submitted,
            "action": self.action,
            "reason": self.reason,
            "qty": self.qty,
            "osm_order_id": self.osm_order_id,
            "broker_order_no": self.broker_order_no,
        }


@dataclass(frozen=True)
class ExitSubmissionRow:
    """What the S6 exit path did for one managed position whose synthetic stop fired.

    ``submitted`` True means ONE market SELL reached the broker and was acked (OSM
    ACKNOWLEDGED + sidecar ODNO). The position is NOT mutated here — the SELL fill lands
    LATER via reconcile and ``_apply_exit_fills`` (D'') reduces/closes the Position then
    (deferred-fill, symmetric with the S5 entry BUY). ``action`` ``"submit_error"`` means
    submit_sell raised: the OSM SELL is UNKNOWN (BLOCKING) and reconcile owns its fate — we
    never assume the position is gone OR still fully held (MAJOR-2). ``action`` ``"skip_working"``
    means a SELL was already working on the symbol (no double-exit). ``action``
    ``"defer_working_buy"`` (C3 S6b) means the protective exit was DEFERRED because the entry BUY is
    still working (a SELL must not coexist with a growing BUY) — re-fires once the BUY is terminal.
    Both FULL_EXIT and PARTIAL_EXIT (TP1/TP2, S6b) are executed here.
    """

    symbol: str
    submitted: bool
    action: str                 # "full_exit" | "submit_error" | "skip_working" | "deficit_no_shares" | ...
    reason: str
    qty: int = 0
    osm_order_id: str | None = None
    broker_order_no: str | None = None

    def to_dict(self) -> dict[str, object]:
        return {
            "symbol": self.symbol,
            "submitted": self.submitted,
            "action": self.action,
            "reason": self.reason,
            "qty": self.qty,
            "osm_order_id": self.osm_order_id,
            "broker_order_no": self.broker_order_no,
        }


@dataclass(frozen=True)
class PyramidAddIntent:
    """M-4 피라미딩 ADD 제안(PROTECT F 에서 캡처·ADD 페이즈가 소비). manage() 가 ADD 를 낸 틱에만 생성.

    PROTECT 는 이 틱에 포지션을 변형하지 않는다(ADD 는 in-place 미변경 no-op 자리) — 대신 이 intent 를
    캡처만 하고, ASSESS(daily-loss/DD/session 산출) **뒤** ADD 페이즈가 진입-리스크 게이트를 적용해
    실제 BUY 를 제출한다. ``price`` = 발화 틱 관측가(gross 게이트 notional·제출 참조가). ``add_qty`` =
    decider 결정론 몫(new_stop 재계산은 실체결 잔고 기준 = ``_grow_pyramid_position``·이 값은 게이트/
    제출 수량용). manage() 는 틱당 액션 1개라 ADD 틱엔 경쟁 TRAIL/HOLD 변형이 없다(캡처 안전).
    ``strategy_id`` = 공존 B: ADD 대상 포지션의 setup(복합키 축) — ADD 페이즈가 이 키로 정확한 setup 을
    grow·마커 각인(같은 종목 2 setup 공존 시 어느 setup 에 add 하는지). None = 레거시(pre-invariant)."""

    symbol: str
    add_qty: int
    price: float
    strategy_id: str | None = None


@dataclass(frozen=True)
class PyramidAddSubmissionRow:
    """ADD 페이즈가 한 심볼에 대해 한 일(관측성). ``submitted`` True = 추가 BUY 1건이 브로커에 도달·ack.

    ``action`` = "add"(제출) | "no_submit"(게이트 차단 — reason 에 사유) | "submit_error"(submit_buy
    raise → OSM UNKNOWN·reconcile 소유). 게이트 차단은 shadow ``_apply_pyramid_add`` 의 no-ADD 와 동형
    (daily-loss/DD/gross notional·kill·session·working buy/sell). ADD 는 신규 노출 증가라 EXIT 와 달리
    kill/session 게이트를 받는다(진입과 동급).
    """

    symbol: str
    submitted: bool
    action: str                 # "add" | "no_submit" | "submit_error"
    reason: str
    qty: int = 0
    osm_order_id: str | None = None
    broker_order_no: str | None = None
    org_no: str | None = None

    def to_dict(self) -> dict[str, object]:
        return {
            "symbol": self.symbol,
            "submitted": self.submitted,
            "action": self.action,
            "reason": self.reason,
            "qty": self.qty,
            "osm_order_id": self.osm_order_id,
            "broker_order_no": self.broker_order_no,
            "org_no": self.org_no,
        }


@dataclass(frozen=True)
class LadderLegSubmissionRow:
    """사다리 leg2 페이즈가 한 심볼에 대해 한 일(관측성). leg2 = 루프-관리 합성 트리거(브로커 미리걸기
    금지) → 관측가 터치 시 MARKET BUY 제출(피라미딩 마커 기계 재사용).

    ``action`` = "leg2_fill"(터치·제출) | "leg2_early"(2차 앞당김 제출) | "no_submit"(게이트
    차단 — reason 에 사유) | "submit_error"(submit_buy raise) | "reap"(무효화/거래량소실/plan_stop 관통 →
    leg2 disarm) | "hold"(대기·터치 前). 게이트는 진입-리스크(kill/daily/DD/session/blocked·external/
    working/marker_pending/gross)로 피라미딩 ADD 와 동형(신규 노출 = EXIT 와 달리 게이트 받음)."""

    symbol: str
    submitted: bool
    action: str          # "leg2_fill" | "leg2_early" | "no_submit" | "submit_error" | "reap" | "hold"
    reason: str
    qty: int = 0
    broker_order_no: str | None = None

    def to_dict(self) -> dict[str, object]:
        return {
            "symbol": self.symbol,
            "submitted": self.submitted,
            "action": self.action,
            "reason": self.reason,
            "qty": self.qty,
            "broker_order_no": self.broker_order_no,
        }


@dataclass(frozen=True)
class ExitFillRow:
    """One deferred SELL exit fill APPLIED to a managed position this tick (D'').

    After reconcile records a SELL fill into the OSM, this reduces the Position by the filled
    qty. ``closed`` True means the SELL fully filled -> the Position is popped from ``managed``
    and ``realized_krw`` is the booked P&L ((fill_price - entry_price) * qty). ``closed`` False
    is a PARTIAL fill of a FULL_EXIT order -> ``qty_open`` is reduced and the remainder stays
    managed (synthetic stop still active); realized is booked only on completion.
    """

    symbol: str
    osm_order_id: str
    closed: bool
    filled_qty: int
    fill_price: float
    realized_krw: float = 0.0
    new_qty_open: int = 0

    def to_dict(self) -> dict[str, object]:
        return {
            "symbol": self.symbol,
            "osm_order_id": self.osm_order_id,
            "closed": self.closed,
            "filled_qty": self.filled_qty,
            "fill_price": self.fill_price,
            "realized_krw": self.realized_krw,
            "new_qty_open": self.new_qty_open,
        }


@dataclass(frozen=True)
class NakedFindingRow:
    """One held BOT symbol with NO synthetic-stop coverage (S6 naked detection).

    Synthetic-stop protection = a managed Position whose stop the loop evaluates each tick.
    So "naked" = bot-attributable held shares with NO managed Position AND no working order
    (e.g. a build_position-rejected fill: shares held, no Position). External / quarantined
    holdings are NEVER flagged (the bot does not manage what it did not open). The remedy is
    DETECT + CRITICAL alert + BLOCK new entries on the symbol — NOT auto-flatten (operator
    decision; auto-flatten is a deferred, gated follow-up).
    """

    symbol: str
    qty: int
    detail: str

    def to_dict(self) -> dict[str, object]:
        return {"symbol": self.symbol, "qty": self.qty, "detail": self.detail}


@dataclass(frozen=True)
class OrderTickReport:
    """What ONE ``order_tick`` saw and did.

    Mirrors observe_loop's ObserveReport plus the order-capable additions: the synthetic-stop
    ``manage_evals`` (S6 EXECUTES FULL_EXIT), ``session_open`` (the continuous-session entry
    gate), ``fill_rows`` (deferred entry-fill -> Position construction), and ``submissions``
    (the S5 entry-submission outcomes). S6 adds ``exit_submissions`` (FULL_EXIT market SELLs
    sent this tick), ``exit_fills`` (deferred SELL fills APPLIED to positions this tick),
    ``naked_findings`` (held bot shares with no synthetic stop), and the MTM bridge fields
    (``mtm_*`` / ``daily_pnl_pct`` — realized + unrealized, used by the entry RiskEngine and the
    daily-loss alert). ``orders_submitted`` counts BUYs; ``exits_submitted`` counts SELLs — both
    structurally 0 on live data (NullIndicatorFeed) until the KIS indicator slice.
    """

    run_id: str
    auth_ok: bool
    session_open: bool
    holdings: tuple[Holding, ...]
    ownership: OwnershipReport
    reconcile_findings: tuple[ReconcileFinding, ...]
    blocked_symbols: frozenset[str]
    snapshots: dict[str, PriceSnapshot | None]
    managed_symbols: frozenset[str]
    manage_evals: dict[str, ManageEvalRow]
    gate_decisions: dict[str, GateDecision]
    entry_evals: dict[str, EntryEvalRow]
    fill_rows: tuple[FillBuildRow, ...] = ()
    submissions: dict[str, EntrySubmissionRow] = field(default_factory=dict)
    orders_submitted: int = 0  # BUYs actually sent (structural 0 live until indicator slice)
    exit_submissions: dict[str, ExitSubmissionRow] = field(default_factory=dict)
    exit_fills: tuple[ExitFillRow, ...] = ()
    naked_findings: tuple[NakedFindingRow, ...] = ()
    exits_submitted: int = 0  # SELLs actually sent (structural 0 live until indicator slice)
    # M-4 피라미딩: 이 틱 ADD 페이즈 산출(symbol -> submission). submitted True = 추가 BUY 도달·ack.
    pyramid_add_submissions: dict[str, PyramidAddSubmissionRow] = field(default_factory=dict)
    adds_submitted: int = 0  # 실제 제출된 추가 BUY 수(구조적 0 = manage() ADD 미발화 시)
    # 사다리 leg2 페이즈 산출(symbol -> submission). submitted True = leg2 BUY ACK(체결은 후속 balance).
    ladder_submissions: dict[str, LadderLegSubmissionRow] = field(default_factory=dict)
    ladder_legs_submitted: int = 0  # 실제 제출된 leg2 수(구조적 0 = 사다리 미arm/미터치 시)
    mtm_unrealized_krw: float = 0.0
    mtm_realized_krw: float = 0.0
    daily_pnl_pct: float = 0.0
    daily_loss_breached: bool = False
    # R2-a: 누적 DD breach(cumulative_drawdown_pct >= limit). daily_loss_breached 와 함께 루프층
    # auto-kill 의 트리거로 report 에 노출(대시보드/운영자가 auto-trip 근거를 재구성). default False =
    # 미배선/레거시 report.
    dd_breached: bool = False
    # STR-15 §8 시세 stale 단계(피드 나이 5/15/30분). 관측·운영자 표면용 — 판정은 assess 가 소유하고
    # 여기 실린 값은 그 틱의 결론이다(ENTRY_FROZEN 이상이면 신규 진입·피라미딩이 정지된 틱).
    stale_stage: StaleStage = StaleStage.FRESH
    # C8 점화 preflight: 라이브 equity 소싱 실패(live_equity=None) + 양수 fallback → 신규 진입을
    # EQUITY_SOURCE_STALE로 PAUSE 중. 형제 차단기(daily_loss_breached·cumulative_drawdown_pct)와 동일하게
    # report에 노출해, 한 번만 발화하는 alert를 놓쳐도 대시보드/운영자가 지속 PAUSE 상태를 재구성할 수 있게 한다.
    equity_source_stale: bool = False
    cumulative_drawdown_pct: float = 0.0  # A3: live DD vs durable peak equity HWM (0 = at peak / inert)
    peak_equity_krw: float = 0.0          # A3: durable high-water mark this tick
    deposit_cash_krw: float | None = None  # A4: live 예수금(dnca_tot_amt), None when cash view absent
    gross_exposure_krw: float = 0.0       # RG-M2: committed gross notional (managed + open BUYs)
    gross_exposure_pct: float = 0.0       # RG-M2: gross / equity * 100 (0 when equity unsourced / inert)
    gross_exposure_priced_fully: bool = True  # RG-M2: False = some component priced off a fallback
    kis_calls_in_window: int = 0          # P2-7: THIS process's KIS calls in the last 60s (rate-limit obs.)
    # F-5: 이 틱이 실제로 지출한 KIS 콜(틱 전후 total_calls 차·양 앱키 합산). 구 예산 회계는 후보
    # 스냅샷만 계상해 실 콜의 ~12%만 봤다 — cap 활성/벌크 전환 판단의 실측 축. 스캔 데몬 스레드가
    # 같은 앱키를 공유하므로 동시 스캔 콜이 섞일 수 있음(앱키 총량 관점에선 정직·per-tick 귀속은 근사).
    kis_calls_this_tick: int = 0
    # B-1-4: REQUIRE_TRADING_ARM on + no fresh arm → new entries PAUSED this tick (exits unaffected).
    # Observability so an unattended launchd run that correctly placed no BUYs is visible in the tick log.
    trading_disarmed: bool = False
    # B-1-6①: session_open=False가 "시간외/주말"이 아니라 "KIS 캘린더가 휴장 확정"으로 닫힌 것임을
    # 구분(운영자가 평일 장중인데 진입이 멈춘 이유를 재구성, Codex LOW 관측성 갭).
    holiday_closed: bool = False
    # P5-1 (RG-M3): market-wide KOSPI 3-state regime label (bull/sideways/bear) this tick. None =
    # regime unavailable/unclassified. Observability only — does NOT gate.
    kospi_regime_state: str | None = None

    def redacted(self) -> dict[str, object]:
        """Secret-free summary safe to log (account already hashed in provenance)."""
        return {
            "run_id": self.run_id,
            "auth_ok": self.auth_ok,
            "session_open": self.session_open,
            "holiday_closed": self.holiday_closed,
            "kospi_regime_state": self.kospi_regime_state,
            "trading_disarmed": self.trading_disarmed,
            "kis_calls_in_window": self.kis_calls_in_window,
            "kis_calls_this_tick": self.kis_calls_this_tick,
            "orders_submitted": self.orders_submitted,
            "exits_submitted": self.exits_submitted,
            "holdings": [{"symbol": h.symbol, "qty": h.qty} for h in self.holdings],
            "ownership": self.ownership.to_dict(),
            "managed": sorted(self.managed_symbols),
            "blocked_symbols": sorted(self.blocked_symbols),
            "priced_symbols": sorted(
                s for s, snap in self.snapshots.items() if snap is not None
            ),
            "unpriced_symbols": sorted(
                s for s, snap in self.snapshots.items() if snap is None
            ),
            "manage_evals": {s: r.to_dict() for s, r in self.manage_evals.items()},
            "gate": {s: d.to_dict() for s, d in self.gate_decisions.items()},
            "entry_evals": {s: r.to_dict() for s, r in self.entry_evals.items()},
            "fill_rows": [r.to_dict() for r in self.fill_rows],
            "submissions": {s: r.to_dict() for s, r in self.submissions.items()},
            "exit_submissions": {s: r.to_dict() for s, r in self.exit_submissions.items()},
            "pyramid_add_submissions": {
                s: r.to_dict() for s, r in self.pyramid_add_submissions.items()
            },
            "ladder_submissions": {
                s: r.to_dict() for s, r in self.ladder_submissions.items()
            },
            "exit_fills": [r.to_dict() for r in self.exit_fills],
            "naked_findings": [r.to_dict() for r in self.naked_findings],
            "mtm": {
                "unrealized_krw": self.mtm_unrealized_krw,
                "realized_krw": self.mtm_realized_krw,
                "daily_pnl_pct": self.daily_pnl_pct,
                "daily_loss_breached": self.daily_loss_breached,
                "dd_breached": self.dd_breached,
                "stale_stage": self.stale_stage.value,
                "equity_source_stale": self.equity_source_stale,
                "cumulative_drawdown_pct": self.cumulative_drawdown_pct,
                "peak_equity_krw": self.peak_equity_krw,
                "deposit_cash_krw": self.deposit_cash_krw,
                "gross_exposure_krw": self.gross_exposure_krw,
                "gross_exposure_pct": self.gross_exposure_pct,
                "gross_exposure_priced_fully": self.gross_exposure_priced_fully,
            },
            "reconcile": [f.to_dict() for f in self.reconcile_findings],
        }


def _manage_position(
    runtime: LiveRuntime,
    rt: OrderRuntime,
    managed: dict[str, Position],
    position: Position,
    snapshot: PriceSnapshot,
    *,
    sell_qty_at_submit: int,
    has_working_sell: bool,
    has_working_buy: bool = False,
    bars_held: int | None = None,
    anticipatory_below_streak: int | None = None,
    anticipatory_confirm_polls: int = 3,
    pyramid_adds: dict[str, PyramidAddIntent] | None = None,
    alert: Callable[[str], None] | None = None,
    catalyst_severity: float | None = None,
    sector_strength: float | None = None,
    news_velocity_surge: bool = False,
    news_catalyst_age_sec: float | None = None,
    interpretation_catalyst_severity: float | None = None,
    interpretation_add_caution: bool = False,
    now: datetime | None = None,
    max_snapshot_age_sec: float | None = None,
    age_now_fn: Callable[[], datetime] | None = None,
) -> tuple[ManageEvalRow, ExitSubmissionRow | None]:
    """Run the synthetic stop for ONE managed position on a PRICED tick and ACT on the verdict.

    The S6 successor to S4b's dry-run: it still RECORDS what manage() decided (ManageEvalRow)
    but now EXECUTES the protective branch. ``snapshot`` is guaranteed priced (the caller routes
    unpriced positions to ``_stale_protection`` — the data-gap backstop).

      * FULL_EXIT (stop hit) -> submit ONE market SELL (deferred-fill: the Position is NOT
        mutated here; ``_apply_exit_fills`` reduces/closes it when reconcile observes the fill).
        A SELL already working on the symbol -> skip (no double-exit). EXIT is NEVER gated by
        kill/session — a synthetic stop must be free to fire (entry_gate's EXIT-always-allowed).
      * PARTIAL_EXIT (TP1/TP2, S6b) -> submit a market SELL for the partial exit_qty (working-SELL
        guarded), then apply the stop-raise + state advance IN PLACE ONLY on a CONFIRMED submit (a
        submit that raised -> OSM UNKNOWN, or a deficit with nothing attributable, must NOT retire
        the rung); the deferred fill reduces qty to qty_at_submit - exit_qty and keeps the remainder.
      * HOLD / TRAIL / TIGHTEN_SL -> apply the stop/high-water/state update IN PLACE. These only
        raise the synthetic stop (raise-only, validated by Position.__post_init__) or advance the
        high-water — safe to apply immediately, no broker order. This is the synthetic stop
        actually MOVING; without it a trail would never tighten.

    WORKING-BUY EXIT GATE (C3 S6b): a protective SELL is NOT submitted while the entry BUY is still
    working (``has_working_buy``). Paper balance truth cannot separate the BUY's later fills from a
    manual buy, so a SELL coexisting with a growing BUY breaks the exit-view fill accounting
    (kis_holding_view raises when the holding grows under a working SELL) AND would let the
    position be popped while still being grown. The synthetic stop is still EVALUATED every tick; the
    SELL is DEFERRED ("defer_working_buy") and fires the instant the BUY goes terminal. For a
    PARTIAL_EXIT the stop-raise / state-advance are deferred too, so the position stays INITIAL_RISK
    and keeps growing. The caller re-fires a CRITICAL alert on a cadence while a stop is deferred.
    """
    # M-7 time-stop(live 배선 s1): bars_held = 진입 후 관측된 완료 KR 세션 수(caller 가 seen_trading_dates
    # 로 산출·shadow 와 동형). None = 미배선/구 호출부 → compute_time_stop 이 REASON_NO_HOLDING_DATA HOLD
    # (유령 청산 없음). manage() 는 mfe_r 을 Position(high_water/entry/R)에서 자체 산출.
    # exit-forecast 축(caller-computed·decider 는 소비만·feed/IO 무접촉 red-line). rvol/rsi = 캐시
    # baseline piggyback(today_volume 주입으로 fetch 없음·get_rsi 는 completed-bar RSI). regime = day-cached
    # KOSPI state(board 라우팅은 v2·None=미분류 graceful degrade). vwap/day_high/day_low 는 snapshot 직접.
    # forecast 는 매매 관리의 상시 로직(토글 없음)이라 축을 항상 산출한다 — **단 스톱 히트 틱은 제외**
    # (F-1 선평가, 아래).
    #
    # ── F-2: 스냅샷 나이 ─────────────────────────────────────────────────────────────────────
    # ts_iso 를 처음으로 소비한다(이전엔 생산만 되고 프로덕션 소비자 0 → 3분 묵은 가격이 신선과
    # 구분되지 않았다).
    #
    # ⚠️ 클럭 기준점이 이 게이트의 급소다(safety-audit S1-2 — 첫 구현이 여기서 무력화됐다).
    # ``ts_iso`` 는 **fetch 시각**에 찍히는데(kis_feed: ``ts_iso=utc_now_iso()``) 틱 클럭 ``now`` 는
    # 그 **前**에 캡처된다(order_tick: ``tick_now = now_fn()`` → phase E 에서 fetch). 따라서
    # ``now - ts_iso`` 는 **항상 음수**이고, pass 가 느릴수록(=데이터가 진짜 늙을수록) 더 음수가 되어
    # 더 "신선"해 보인다 — 게이트가 영원히 안 걸린다. 재려는 값은 **fetch → manage 지연**이므로
    # 나이는 반드시 **manage 시점 벽시계**로 잰다. 이 함수는 구조상 fetch 뒤에만 실행되므로
    # 여기서 클럭을 읽는 것 자체가 순서를 보장한다(``now`` 는 bars_held 용 틱 클럭으로만 남는다).
    # ``age_now_fn`` = 테스트 주입점(기본 = 실 벽시계).
    _age_sec = snapshot.age_sec((age_now_fn or utc_now)())
    _stale = (
        max_snapshot_age_sec is not None
        and _age_sec is not None
        and _age_sec > max_snapshot_age_sec
    )
    #
    # ── F-1: 보호 스톱 선평가 ─────────────────────────────────────────────────────────────────
    # manage() 분기 3(``price <= current_stop``)은 price 하나만 읽는다 — 그 앞의 분기 1(state)·
    # 2(data_ok/finite)도 다른 ctx 축을 읽지 않는다. 따라서 스톱 히트가 확정된 틱에서는 축을 채운
    # ctx 와 빈 ctx 의 verdict 가 **동일**하다(결과 동등성 = 선평가의 정당성 근거·테스트로 고정).
    # 그런데 축 산출은 분봉 TTL(90s) 미스 시 ~13콜 페이지네이션(콜당 최악 46.5s)을 손절 판정 **앞에**
    # 동기 블로킹으로 깐다 — 손절이 급한데 트레일 계산용 데이터를 먼저 받아오는 구조였다.
    # → 스톱 히트면 축을 아예 산출하지 않는다(fetch 0).
    #
    # data_ok: 스톱 히트 경로는 True 고정 = **stale 이어도 스톱은 나간다**(fail-safe 방향). 묵은 가격이
    # 스톱 아래면 지금은 더 낮을 가능성이 크므로, 데이터가 늙었다는 이유로 손절을 보류하는 것이
    # strictly 더 나쁘다. 묵은 가격이 체결가를 오염시키지도 않는다(exit_price 는 기록용, 제출은 시장가).
    # 반대로 스톱 위에서는 stale → data_ok=False → data_unreliable_hold: 묵은 가격으로 트레일 상향·
    # 불타기·TP 를 하는 것이 "가짜 낙관"으로 실손실을 만드는 방향이다. **F-1 이 F-2 를 안전하게 만든다**
    # (분기 2 가 3 보다 앞이라, 선평가 없이 data_ok 만 껐으면 stale 일 때 스톱이 안 나갔다).
    _stop_hit_now = (
        position.state is not PositionState.EXITED
        and math.isfinite(snapshot.price)
        and snapshot.price <= position.current_stop
    )
    if _stop_hit_now:
        _ctx = ManageContext(last_price=snapshot.price, data_ok=True)
    else:
        _fc_rvol = rt.indicators.get_rvol(position.symbol, today_volume=snapshot.volume)
        _fc_rsi = rt.indicators.get_rsi(position.symbol)
        _fc_regime: str | None = None
        if rt.kospi_regime_feed is not None:
            _rg = rt.kospi_regime_feed.get_regime()
            if _rg is not None and _rg.state is not None:
                # trend x vol 결합(owner 2026-07-19): manage 주입 직전 유효 레짐 — bull ∧
                # elevated/panic = "sideways"(+여유 중립화·demote-only). cohort 스탬프 무접촉
                # (이 값은 exit_forecast regime 축 전용). vol None = trend 그대로(fail-open).
                # R3: 외인 수급(kr_flow_state) 3번째 입력 — bull ∧ foreign_distrib = sideways
                # (+여유 중립화·단일 레짐 축 정제 = 공선성 이중계상 없음). None = fail-open.
                _fc_regime = effective_manage_regime(
                    _rg.state.value, _rg.volatility_state,
                    load_board_flow_state(rt.surface_snapshot_path, "kospi"),
                )
        # P-RS: 완료 일봉 piggyback → 패턴 재판정(추가 fetch 0). NullIndicatorFeed 는 속성 없으면 inert.
        _pat_snap = None
        _get_bars = getattr(rt.indicators, "get_completed_bars", None)
        if callable(_get_bars):
            _bars = _get_bars(position.symbol)
            if _bars:
                from stockbot.position.pattern_reeval import reeval_patterns
                _pat_snap = reeval_patterns(_bars)
        # A5: 관리 경로 구조 트레일 입력에도 진입 경로(W3-T4a)와 **같은 무결성 seam** 을 건다.
        # 확정 결손(FETCH_FAILED·SERIES_TRUNCATED)이면 값을 버린다 — 절단된 시리즈의 스윙 저는 진짜
        # 저점보다 **높게** 나오고, 구조 트레일은 raise-only 라 그 값이 스톱을 실제 구조 위로 조기
        # 상향시킨다. 값을 안 내면 이번 틱 구조 트레일만 미갱신 = 기존 스톱 유지(EXIT 경로 무접촉).
        # MERGE_GAP·EMPTY_SERIES 는 기록 전용(과차단 금지·T5 계약 동일). observe 파리티.
        _live_swing_low = (
            rt.indicators.get_intraday_swing_low(position.symbol)
            if hasattr(rt.indicators, "get_intraday_swing_low")
            else None
        )
        if _live_swing_low is not None and intraday_bars_degraded(
            rt.indicators, position.symbol
        ):
            log.warning(
                "manage_live_swing_low_withheld_bars_degraded",
                extra={"symbol": position.symbol, "source": "order"},
            )
            _live_swing_low = None
        # STR-16 보유 상한 입력: **시장이 연 거래일** 수. bars_held(봇이 실제로 본 세션)와 다른 축 —
        # 러너가 며칠 못 돌면 bars_held 는 멈추지만 지평은 계속 소모된다. 산식은 shadow 와 단일 소스
        # (``resolve_trading_days_held``). now 미주입(단일틱 테스트)·진입 거래일 미스탬프·캘린더 미상
        # = None = 상한 미발화(honest-absent).
        _tdays_held = resolve_trading_days_held(
            position.entry_trading_date,
            market_trading_date("KR", now) if now is not None else None,
        )
        _ctx = ManageContext(
            last_price=snapshot.price, data_ok=not _stale, bars_held=bars_held,
            trading_days_held=_tdays_held,  # STR-16 보유 상한(거래일)
            rvol=_fc_rvol, rsi=_fc_rsi, regime_state=_fc_regime,
            vwap=snapshot.vwap, day_high=snapshot.day_high, day_low=snapshot.day_low,
            # M-U6: 직전 틱 anticipatory streak → forecast 급감(하드 청산 경로와 병행).
            anticipatory_below_streak=anticipatory_below_streak,
            anticipatory_confirm_polls=anticipatory_confirm_polls,
            # P-RS: 스윙=일봉 패턴 · 단타=day/vwap/ORB/분봉 스윙 당일 축.
            pattern_snapshot=_pat_snap,
            orb_low=position.orb_low,
            orb_high=position.orb_high,
            live_swing_low=_live_swing_low,
            # A2: 이미 폴링된 DART 호재 severity(caller 재사용·decider fetch 0). None=무기여·byte-inert.
            positive_catalyst_severity=catalyst_severity,
            # 슬라이스 A: 섹터 상대 RS 강도(caller 재사용·조회 0콜). None=무기여·byte-inert.
            sector_strength=sector_strength,
            # 슬라이스 C: 뉴스 velocity raw 사실(candidate 기운반·추가 콜 0). 매핑·join 은 decider.
            news_velocity_surge=news_velocity_surge,
            news_catalyst_age_sec=news_catalyst_age_sec,
            # D-1: LLM 해석 severity(caller 조회·decider 매핑 x max·OR=max). None=무기여.
            interpretation_catalyst_severity=interpretation_catalyst_severity,
            # D-2: 불타기 veto 권고(decider _maybe_pyramid 만 소비). False=byte-identical.
            interpretation_add_caution=interpretation_add_caution,
        )
    result = rt.position_manager.manage(position, _ctx)
    would_exit = result.action in (PositionAction.PARTIAL_EXIT, PositionAction.FULL_EXIT)
    eval_row = ManageEvalRow(
        symbol=position.symbol,
        action=result.action.value,
        reason=result.reason,
        would_exit=would_exit,
        exit_qty=result.exit_qty,
        new_stop_loss=result.new_stop_loss,
        priced=True,
        snapshot_age_sec=_age_sec,
        evaluated_at_utc=result.evaluated_at_utc,
        decision=result.to_dict()["decision"],
        reason_facts=result.reason_facts,  # STR-19: decider 숫자 그대로(sink 재계산 0)
    )

    if would_exit and has_working_buy:
        # Entry BUY still working — DEFER the exit (no SELL, no in-place stop-raise/state-advance).
        # The position stays managed + INITIAL_RISK (keeps growing); the SELL fires once the BUY is
        # terminal. Surfaced + cadence-alerted by the caller.
        return eval_row, ExitSubmissionRow(
            symbol=position.symbol, submitted=False, action="defer_working_buy",
            reason=f"{result.reason}: protective exit deferred — entry BUY still working",
            qty=result.exit_qty,
        )

    if result.action is PositionAction.FULL_EXIT:
        if has_working_sell:
            # A protective SELL is already working on this symbol — never place a second.
            return eval_row, ExitSubmissionRow(
                symbol=position.symbol, submitted=False, action="skip_working",
                reason="exit SELL already working on symbol",
            )
        submission = _submit_market_sell(
            runtime, rt, position, sell_qty_at_submit,
            sell_qty=position.qty_open, reason=result.reason, alert=alert,
        )
        return eval_row, submission

    if result.action is PositionAction.PARTIAL_EXIT:
        # S6b — TP1/TP2 profit-taking. Submit a market SELL for the PARTIAL exit_qty (the deferred
        # fill reduces the position to qty_at_submit - filled, not to 0). A SELL already working on
        # the symbol -> skip (one ladder step at a time; no double-sell).
        if has_working_sell:
            return eval_row, ExitSubmissionRow(
                symbol=position.symbol, submitted=False, action="skip_working",
                reason="exit SELL already working on symbol",
            )
        submission = _submit_market_sell(
            runtime, rt, position, sell_qty_at_submit,
            sell_qty=result.exit_qty, reason=result.reason,
            action="partial_exit", alert=alert,
        )
        # THE RUNG (stop-raise to breakeven + state advance, e.g. -> TP1_LOCKED) advances IN PLACE
        # only AFTER a CONFIRMED submit. Together with the partial sale it is ONE atomic transition
        # in position_manager (branch 4/5) meaning "TP1 actually happened". On a submit that did NOT
        # land — submit_error (KIS raised -> OSM SELL UNKNOWN, BLOCKING) or deficit_no_shares —
        # retiring the rung would mark the ladder step done with ZERO shares sold: manage() only
        # re-asks TP1 from INITIAL_RISK, so a never-executed partial would never re-fire (profit leak
        # + breakeven over-protection desynced from reality). Keeping it gated lets the rung re-fire
        # once the UNKNOWN SELL is resolved (operator-driven — the reconciler holds UNKNOWN as
        # AWAITING_RESOLUTION and never auto-clears it; the working-SELL guard blocks a duplicate
        # meanwhile). The original (wider) stop still protects until then (never naked) — mirrors
        # FULL_EXIT, which never mutates before submit.
        #
        # high_water, by contrast, is a PURE observation (max price seen, monotonic) — NOT part of
        # the rung. Advance it on EVERY valid priced tick regardless of submit outcome (parity with
        # HOLD/TRAIL) so a later trail (TP2/RUNNER stop = high_water - k*R) is computed from the true
        # MFE, not a stale low (Codex MAJOR). qty reduction stays deferred to the fill (D'').
        if submission.submitted:
            managed[_position_key(position)] = replace(
                position,
                current_stop=result.new_stop_loss,
                high_water_price=result.new_high_water,
                state=result.new_state,
            )
        else:
            managed[_position_key(position)] = replace(
                position, high_water_price=result.new_high_water,
            )
        return eval_row, submission

    # M-4 피라미딩(add-to-winner, live 배선 P6-4/5). decider 가 ADD 를 제안하면 여기서는 포지션을 변형하지
    # 않고(ADD 는 in-place 미변경 자리 — decider 의 new_stop 은 add 체결을 전제한 값이라 체결 前 적용은
    # 더 큰 포지션용 스탑 오적용) intent 만 캡처한다. 실제 추가 BUY 제출은 ASSESS(daily-loss/DD/session
    # 산출) 뒤 ADD 페이즈가 진입-리스크 게이트를 적용해 수행하고, new_stop 은 실체결 잔고 기준으로
    # ``_grow_pyramid_position`` 이 재계산한다(fill 확인 후에만). EXIT/submit 무접촉이므로 이 캡처 경로엔
    # 라이브 안전 벡터 없음(제출 게이트는 ADD 페이즈). bars_held·high_water 등 다른 필드도 이 틱에
    # 갱신하지 않는다(add 없는 HOLD 동형 — 다음 priced 틱이 재평가). pyramid_adds None(구 호출부/테스트) =
    # 구 no-op(제안 로그만·제출 없음).
    if result.action is PositionAction.ADD:
        if pyramid_adds is None:
            # STR-4: 구 단일 "unwired" 로그를 두 원인으로 분리한다(프로덕션 결함과 테스트 호출을 같은
            # 라벨로 덮어 "배선됐나"를 원장에서 셀 수 없었다). 여기 = ADD 싱크 미배선 호출부
            # (단일틱 테스트·직접 호출) — run_order_loop PROTECT 페이즈는 항상 배선한다.
            log.warning(
                "pyramid_add_sink_unwired",
                extra={
                    "symbol": position.symbol, "add_qty": result.add_qty,
                    "proposed_new_stop": result.new_stop_loss, "reason": result.reason,
                },
            )
        elif result.add_qty >= 1:
            pyramid_adds[position.symbol] = PyramidAddIntent(
                symbol=position.symbol, add_qty=result.add_qty, price=snapshot.price,
                strategy_id=position.strategy_id,  # 공존 B: ADD 대상 setup(복합키 축)
            )
        else:
            # decider 는 max(1, floor(...)) 로 >=1 을 보장한다 — 여기 도달 = 계약 위반(fail-loud 로그).
            log.warning(
                "pyramid_add_qty_below_one",
                extra={
                    "symbol": position.symbol, "add_qty": result.add_qty,
                    "proposed_new_stop": result.new_stop_loss, "reason": result.reason,
                },
            )
        return eval_row, None

    # #20 스타일+전략 승격: style→SWING(EOD 면제) + 동족 스윙 strategy_id(manage 프로파일).
    # P-RS 재시나리오: target/structure 상향 + 선택적 strategy 재매핑(재진입 0).
    if result.action is PositionAction.RESCENARIO:
        new_tgt = result.new_target_at_entry
        new_slo = result.new_structure_lo
        new_sid = result.new_strategy_id
        if new_tgt is not None and position.target_at_entry is not None and new_tgt <= position.target_at_entry:
            new_tgt = None
        if new_slo is not None and position.structure_lo is not None and new_slo <= position.structure_lo:
            new_slo = None
        old_key = _position_key(position)
        if new_sid is not None and new_sid != position.strategy_id:
            cand = make_position_key(position.symbol, new_sid)
            if cand in managed and cand != old_key:
                new_sid = None
        elif new_sid == position.strategy_id:
            new_sid = None
        updated = replace(
            position,
            current_stop=result.new_stop_loss,
            qty_open=result.new_qty_open,
            high_water_price=result.new_high_water,
            state=result.new_state,
            target_at_entry=(
                new_tgt if new_tgt is not None else position.target_at_entry
            ),
            structure_lo=(
                new_slo if new_slo is not None else position.structure_lo
            ),
            strategy_id=(
                new_sid if new_sid is not None else position.strategy_id
            ),
        )
        new_key = _position_key(updated)
        if new_key != old_key:
            managed.pop(old_key, None)
        managed[new_key] = updated
        log.info(
            "live_rescenario",
            extra={
                "symbol": position.symbol,
                "reason": result.reason,
                "new_target_at_entry": new_tgt,
                "new_structure_lo": new_slo,
                "new_strategy_id": new_sid,
            },
        )
        return eval_row, None

    # HOLD / TRAIL / TIGHTEN_SL — apply the synthetic-stop update in place (raise-only safe;
    # new_qty_open == qty_open for a non-exit so no inventory change). Construction re-validates.
    managed[_position_key(position)] = replace(
        position,
        current_stop=result.new_stop_loss,
        qty_open=result.new_qty_open,
        high_water_price=result.new_high_water,
        state=result.new_state,
    )
    return eval_row, None


def _submit_market_sell(
    runtime: LiveRuntime,
    rt: OrderRuntime,
    position: Position,
    qty_at_submit: int,
    *,
    sell_qty: int,
    reason: str,
    action: str = "full_exit",
    alert: Callable[[str], None] | None = None,
) -> ExitSubmissionRow:
    """Register, submit, and ack ONE market SELL reducing a managed position by ``sell_qty``.

    ``sell_qty`` is the SELL order qty: the FULL open position for a ``full_exit`` /
    ``stale_protective_exit``, or the partial ``exit_qty`` for a TP1/TP2 ``partial_exit`` (S6b).
    ``action`` labels WHY the exit fired on the report row (full_exit / stale_protective_exit /
    partial_exit). ``qty_at_submit`` is the bot-attributable HOLDING baseline the exit-view
    reduction (fill detection) is measured against. The position-size bookkeeping uses a SEPARATE
    baseline — the Position's ``qty_open`` at submit — recorded on the sidecar as
    ``position_qty_at_submit`` so ``_apply_exit_fills`` reduces the position correctly even when
    the holding and the position qty diverge (mix); for a partial the position closes to
    (position_qty_at_submit - filled), not to 0.

    Mirrors ``_submit_entry_buy``: OSM register -> submit -> sidecar register_intent (SELL, NO
    EntryDecision) -> order_client.submit_sell -> on ack: OSM acknowledge + sidecar attach_ack.
    The fill lands LATER via reconcile; ``_apply_exit_fills`` reduces/closes the Position then.

    Submit-failure contract (MAJOR-2): a KisApiError does NOT prove the SELL was rejected — KIS
    may have accepted it. We mark the OSM SELL UNKNOWN (BLOCKING) and let reconcile resolve it
    against broker truth; we never assume "still fully held" (would risk re-submitting and
    over-selling) NOR "already flat" (would risk dropping a still-open position).

    KisAuthError is caught HERE too (deep-review #5): it is NOT a KisApiError subclass, so a
    token-expiry force-refresh that FAILS inside the submit transport (transport.py force=True ->
    auth._issue raise) would otherwise escape this guard, propagate past order_tick (no try there
    after the AUTH PROBE), and CRASH the live loop — bypassing the graceful UNKNOWN + reconcile
    flow even though durable state (OSM/sidecar) is already written. Folding it into the SAME
    contract is fails-SAFE: a token-expiry reject is a gateway PRE-acceptance auth refusal (the
    broker never processed the order -> no double-fill), and the force-refresh already failed so
    there was no re-POST (no naked). The AUTH PROBE (order_tick, BEFORE any durable write) keeps
    its own fail-loud propagate — only the post-write submit boundary is made graceful.
    """
    symbol = position.symbol
    qty = sell_qty
    if qty_at_submit < qty:
        # IN-RUN MANAGED DEFICIT (Codex shakeout #5): the bot-attributable holding is SMALLER than
        # the SELL this exit wants. Submitting the full qty would over-sell -> broker REJECT ->
        # ZERO shares protected. Cap to the attributable qty so everything actually held gets
        # protected, and escalate CRITICAL; the position remainder stays managed-but-unheld and
        # re-surfaces every tick (deficit persists) until the operator triages the mix.
        detail = (
            f"MANAGED DEFICIT {symbol}: exit wants SELL {qty} but bot-attributable holding is "
            f"{qty_at_submit} — capping the SELL to protect the held shares (operator: triage "
            f"the position/holding mismatch)"
        )
        log.critical(
            "exit_deficit",
            extra={"symbol": symbol, "want_qty": qty, "attributable": qty_at_submit},
        )
        if alert is not None:
            alert(detail)
        if qty_at_submit <= 0:
            # Nothing attributable to sell (external-classified or zero held) — a SELL here would
            # either reject or sell someone else's shares. Fail loud, submit nothing.
            return ExitSubmissionRow(
                symbol=symbol, submitted=False, action="deficit_no_shares",
                reason=detail, qty=0,
            )
        qty = qty_at_submit
    # run_id + symbol + "exit" + timestamp + nonce (Risk Reviewer MINOR-2: the nonce removes the
    # same-second collision risk; the "exit" infix keeps a SELL id distinct from a same-tick BUY).
    order_id = f"{runtime.run_id}:{symbol}:exit:{utc_now_iso()}:{secrets.token_hex(2)}"

    rt.observe.osm.register(
        order_id=order_id, run_id=runtime.run_id, symbol=symbol,
        side=Side.SELL, order_type=OrderType.MARKET, order_qty=qty,
    )
    rt.observe.osm.submit(order_id)
    rt.sidecar.register_intent(
        order_id=order_id, symbol=symbol, side=Side.SELL,
        qty_at_submit=qty_at_submit, created_at_utc=utc_now_iso(), decision=None,
        # Position-size baseline for _apply_exit_fills: the managed Position's qty_open at
        # submit (FIXED), NOT the holding qty_at_submit. These diverge under mix (manual buy /
        # scale-in / clamp survivor); keying the post-fill size off the position qty makes a
        # full exit POP correctly and lets any leftover holding surface as naked (fail-loud),
        # instead of leaving a phantom remainder managed (fail-open).
        # Deficit-aware (deep-review MAJOR: phantom remainder): when the SELL was qty-capped to
        # the attributable holding, the position-size baseline must be capped TOO — else a capped
        # FULL exit's fill computes qty_open - capped > 0 and a phantom managed remainder (shares
        # that do not exist at the broker) survives the pop, feeding _compute_mtm/daily-loss with
        # nonexistent P&L every tick until restart. min() is inert in all non-deficit flows
        # (attributable >= qty_open there), and under deficit it makes the fill reduce to the
        # bot-attributable truth: full exit -> pop to 0, partial -> remainder = attributable-filled.
        position_qty_at_submit=min(position.qty_open, qty_at_submit),
        # 공존 B: 이 SELL 이 줄이는 정확한 setup 복합키 — ``_apply_exit_fills`` 가 symbol→유일키 resolver 의
        # 1:1 전제 대신 이 키로 귀속(같은 종목 2 setup 공존 시 어느 setup 을 청산하는지 명확). _position_key
        # SSOT(strategy_id 유무로 복합/bare 분기).
        position_key=_position_key(position),
    )

    try:
        ack = rt.order_client.submit_sell(symbol, qty, order_type=OrderType.MARKET)
    except (KisApiError, KisAuthError) as exc:
        rt.observe.osm.mark_unknown(order_id, detail=f"submit_sell raised: {exc}")
        log.critical(
            "exit_submit_failed",
            extra={"symbol": symbol, "order_id": order_id, "qty": qty},
        )
        if alert is not None:
            alert(
                f"submit_sell {symbol} qty={qty} raised ({exc}); OSM marked UNKNOWN + "
                f"BLOCKING — reconcile owns its fate (never assumed flat OR fully held)"
            )
        return ExitSubmissionRow(
            symbol=symbol, submitted=False, action="submit_error",
            reason=str(exc), qty=qty, osm_order_id=order_id,
        )

    rt.observe.osm.acknowledge(order_id)
    rt.sidecar.attach_ack(
        order_id, broker_order_no=ack.order_id, org_no=ack.org_no, ord_time=ack.ord_time,
    )
    log.info(
        "exit_submitted",
        extra={"symbol": symbol, "qty": qty, "order_id": order_id, "odno": ack.order_id,
               "reason": reason},
    )
    return ExitSubmissionRow(
        symbol=symbol, submitted=True, action=action,
        reason=reason, qty=qty, osm_order_id=order_id, broker_order_no=ack.order_id,
    )


def _note_snapshot_age(
    ledger: LoopLedger,
    symbol: str,
    age_sec: float | None,
    params: StaleProtectionParams,
    now: datetime | None = None,
    alert: Callable[[str], None] | None = None,
) -> None:
    """S2-1(PLAN §6-1): priced-but-stale 지속을 DATA_STALE 로 에스컬레이션 — 무음 동결 방지.

    F-2 나이 게이트는 stale 틱에 ``data_unreliable_hold``(트레일·TP·불타기 정지)를 내리는데, priced
    틱은 ``ledger.staleness=0`` 을 리셋하고 기존 DATA_STALE 경보(``_stale_protection``)는 unpriced
    전용이라, 게이트만 켜면 지속 stale 포지션이 **관리도 못 받고 경보도 못 받는** 상태가 된다 —
    ``StaleProtectionParams`` 가 명시한 "never SILENTLY held forever" 위반. 이 헬퍼가 그 구멍을 닫는다:
    나이-stale 에피소드 시작 시각을 기록하고(``age_stale_since``), ``stale_alert_sec`` 경과 시
    1회/에피소드 CRITICAL(F-6: 판정 축 = 경과 초 — 틱 길이 출렁임과 무관).

    ``_stale_protection`` 으로 라우팅하지 **않는** 이유(safety-audit 노트): 그쪽은 "last ≤ stop 이면
    직전 priced 틱에 이미 청산됐을 것"을 가정해 danger-zone 밖을 건너뛰는데, 나이-stale 은 그 가정이
    성립하지 않는다(가격은 계속 오지만 늙었을 뿐). 자동 청산도 하지 않는다 — 스톱 히트는 F-1 선평가가
    stale 여부와 무관하게 이미 처리하므로, 여기 남는 건 "스톱 위에서 관리 정지 중" 상태의 표면화뿐.

    fresh 관측(나이 미상 포함 — 게이트 fail-open 과 정합) → 카운터·경보 재무장. ``alerted_stale``
    dedup 은 unpriced 에피소드와 공유한다(같은 "데이터 신뢰 불가" 사실·심볼당 1회 loud).
    """
    stale = (
        params.max_snapshot_age_sec is not None
        and age_sec is not None
        and age_sec > params.max_snapshot_age_sec
    )
    if not stale:
        ledger.age_stale_since.pop(symbol, None)
        ledger.alerted_stale.discard(symbol)  # fresh -> re-arm (구 priced-무조건-discard 를 승계)
        return
    if now is None:
        return  # 에피소드 시각 추적 불가(구 호출부/단일틱 테스트) — fail-open(경보 없음·게이트는 이미 반영)
    since = ledger.age_stale_since.setdefault(symbol, now)
    elapsed = (now - since).total_seconds()
    if elapsed >= params.stale_alert_sec and symbol not in ledger.alerted_stale:
        ledger.alerted_stale.add(symbol)
        log.critical(
            "data_stale_age",
            extra={"symbol": symbol, "age_sec": age_sec, "stale_for_sec": elapsed},
        )
        if alert is not None:
            alert(
                f"DATA STALE {symbol}: priced but {age_sec:.0f}s old (stale for {elapsed:.0f}s) — "
                f"management (trail/TP/pyramid) is HELD on this position while the protective "
                f"stop stays armed (operator: check feed latency / tick duration)."
            )


def _stale_protection(
    runtime: LiveRuntime,
    rt: OrderRuntime,
    position: Position,
    ledger: LoopLedger,
    params: StaleProtectionParams,
    *,
    sell_qty_at_submit: int,
    has_working_sell: bool,
    has_working_buy: bool = False,
    alert: Callable[[str], None] | None = None,
    now: datetime | None = None,
) -> tuple[ManageEvalRow, ExitSubmissionRow | None]:
    """The synthetic stop's DATA-GAP backstop for ONE unpriced managed position (S6+).

    The position could not be priced this tick, so the synthetic stop could not be checked — a
    protection gap. Normally that is surfaced (priced=False) and we wait for the next good tick.
    But a SUSTAINED gap while the position's last sighting was NEAR its stop is dangerous: a
    gap-down could be breaching the stop right now, unobserved. So when the gap has lasted
    ``params.unpriced_grace_sec`` SECONDS AND the last seen price was within ``proximity_r`` * R
    ABOVE the stop (the danger zone), treat the blindness as a stop trigger and preemptively
    flatten with a market SELL (the order endpoint is independent of the quote feed).

    Conservative gates (any failing -> alert-only, no exit):
      * ``enabled`` False -> never auto-exits (pure alert-only fallback).
      * staleness < ``ticks`` -> a transient one/two-tick gap is tolerated.
      * no last-known price (never seen one) -> cannot assess danger, do not guess.
      * last price NOT in the danger zone (far above the stop, or already <= stop which the
        synthetic stop would have exited on its last priced tick) -> not at risk, leave it.
      * a SELL already working -> the exit is already in flight (no double).
      * a BUY still working (C3 S6b) -> a protective SELL must not coexist with a growing entry
        BUY (paper-view fill accounting); alert-only until the BUY is terminal (DATA_STALE surfaces
        the blindness meanwhile). Unpriced + stale + near-stop + still-filling is a deep corner.

    The fill is sourced like any exit (snapshot in exit_context) — None during the gap diverges
    PRICE_UNAVAILABLE and resolves when the feed recovers, so the position pops cleanly then; the
    SHARES are protected immediately regardless. Always CRITICAL-alerted (never silent).

    A position that does NOT escalate to an exit (far from its stop, or with auto-exit disabled)
    must still not be SILENTLY held blind forever: once the gap reaches ``params.stale_alert_sec``
    a one-shot DATA_STALE alert surfaces it (the feed is down for this symbol) — the operator's cue,
    deduped per symbol and reset by the next priced tick.
    """
    symbol = position.symbol
    stale = ledger.staleness.get(symbol, 0)
    # F-6: 판정 축 = 경과 초. blind_since 는 caller(unpriced 분기)가 setdefault — now 미주입(구
    # 호출부)이나 에피소드 시각 부재면 판정 불가 → alert-only 로 fail-open(프로덕션 order_tick 은
    # now 를 항상 주입). 틱 카운터(stale)는 로깅·reason 표기용으로 유지.
    _since = ledger.blind_since.get(symbol)
    blind_sec = (now - _since).total_seconds() if (now is not None and _since is not None) else None
    last = ledger.last_price.get(symbol)
    # Danger zone: stop < last <= stop + proximity_r*R (stockbot.risk.portfolio_gates.stale_danger_zone).
    # If last <= stop the synthetic stop already fired on that priced tick; if last is far above, a
    # gap is not (yet) threatening the stop.
    danger = stale_danger_zone(
        last, position.current_stop, position.per_share_risk, params.proximity_r
    )
    gap_row = ManageEvalRow(
        symbol=symbol, action=PositionAction.HOLD.value,
        reason=f"unpriced_stale_{stale}", would_exit=False, exit_qty=0,
        new_stop_loss=position.current_stop, priced=False,
    )
    # The danger-zone stale exit would fire EXCEPT for the gates. Separate the working-BUY gate so a
    # danger-zone deferral is SURFACED on the deferred-exit cadence (Codex safety MAJOR), not lost in
    # the generic DATA_STALE alert.
    would_stale_exit = (
        params.enabled and blind_sec is not None
        and blind_sec >= params.unpriced_grace_sec and danger and not has_working_sell
    )
    if would_stale_exit and has_working_buy:
        detail = (
            f"blind {blind_sec:.0f}s ({stale} ticks) near stop (last={last}, "
            f"stop={position.current_stop}) but entry "
            f"BUY still working — stale protective exit DEFERRED (no SELL while a BUY can still fill)"
        )
        log.critical("stale_protective_exit_deferred", extra={"symbol": symbol, "detail": detail})
        return replace(gap_row, reason="stale_protective_exit_deferred"), ExitSubmissionRow(
            symbol=symbol, submitted=False, action="defer_working_buy", reason=detail,
        )
    if not would_stale_exit:
        # Not exiting — but a PERSISTENTLY blind position (near OR far) is surfaced, never silently
        # held: one DATA_STALE alert per blind episode once the gap is long enough.
        if (blind_sec is not None and blind_sec >= params.stale_alert_sec
                and symbol not in ledger.alerted_stale):
            ledger.alerted_stale.add(symbol)
            log.critical(
                "data_stale",
                extra={"symbol": symbol, "blind_sec": blind_sec, "stale_ticks": stale},
            )
            if alert is not None:
                alert(
                    f"DATA STALE {symbol}: no usable price for {blind_sec:.0f}s — the synthetic stop "
                    f"is blind on this held position (operator: check the feed). Not auto-exited "
                    f"(last price {last} not in the danger zone)."
                )
        return gap_row, None

    detail = (
        f"blind {blind_sec:.0f}s ({stale} ticks) near stop (last={last}, "
        f"stop={position.current_stop}, R={position.per_share_risk})"
    )
    log.critical("stale_protective_exit", extra={"symbol": symbol, "detail": detail})
    if alert is not None:
        alert(
            f"STALE PROTECTIVE EXIT {symbol}: {detail} — synthetic stop blind in the danger "
            f"zone, flattening preemptively (data-gap backstop)"
        )
    submission = _submit_market_sell(
        runtime, rt, position, sell_qty_at_submit,
        sell_qty=position.qty_open,
        reason=f"stale_blind_near_stop:{detail}", action="stale_protective_exit", alert=alert,
    )
    return replace(gap_row, reason="stale_protective_exit"), submission


# --------------------------- S5: entry-decision input helpers ---------------------------


def _finite_or_zero(value: float | None) -> float:
    """None / NaN / inf -> 0.0 (honest no-producer). Mirrors the orchestrator helper: a 0
    rvol leaves activation unmet, a 0 atr makes sizing non-sizable — never a fabricated band."""
    if value is None:
        return 0.0
    fv = float(value)
    return fv if math.isfinite(fv) else 0.0


def _finite_pos_or_none(value: float | None) -> float | None:
    """M-2/T-2 스탬프 가드(alpha C2 · shadow ``_open`` 과 byte-동형): finite > 0 만 통과·그 외
    (None/NaN/inf/<=0) = None. 진입 동결 값(atr_at_entry/target_at_entry)을 EntryDecision→Position 으로
    스탬프하기 前에 정규화 → Position.__post_init__(finite>0/None) 을 위반하지 않는다. None 이면 chandelier/
    target-TP1 미평가 = fixed-R/r_multiple 폴백(byte-불변)."""
    if value is None:
        return None
    fv = float(value)
    return fv if (math.isfinite(fv) and fv > 0) else None


def _spread_pct(snapshot: PriceSnapshot) -> float:
    """(ask - bid) / mid * 100. An absent / crossed / non-positive book returns the
    conservative wide ``_MISSING_SPREAD_PCT`` so RiskEngine blocks rather than guesses
    (parity with the paper orchestrator's _spread_pct)."""
    bid, ask = snapshot.bid, snapshot.ask
    if bid is None or ask is None or not math.isfinite(bid) or not math.isfinite(ask):
        return _MISSING_SPREAD_PCT
    if ask < bid:
        return _MISSING_SPREAD_PCT  # crossed book is bad data
    mid = (bid + ask) / 2.0
    if mid <= 0:
        return _MISSING_SPREAD_PCT
    return (ask - bid) / mid * 100.0


# --------------------------- S5: deferred-fill -> Position ---------------------------


def _synthesize_fill(record: OrderRecord, decision: EntryDecision) -> PaperFill:
    """Adapt a deferred KIS entry fill (recorded into the OSM by reconcile) into the
    :class:`PaperFill` that :func:`build_position` consumes.

    A KIS fill arrives via ``osm.record_fill`` (avg_fill_price + cum_filled_qty), not as a
    PaperFill — so this builds the adapter carrying only the fields build_position reads
    (run_id / symbol / side / qty / fill_price). The paper-only cost fields
    (slippage / commission / tax) are 0: KIS bills costs out-of-band and Position ignores them.
    A None avg_fill_price (should never reach here — record_fill enforces > 0) becomes NaN so
    build_position rejects NONFINITE rather than fabricating a price.
    """
    fill_price = (
        float(record.avg_fill_price)
        if record.avg_fill_price is not None
        else float("nan")
    )
    qty = record.cum_filled_qty
    gross = qty * fill_price
    return PaperFill(
        run_id=record.run_id,
        filled_at_utc=utc_now_iso(),
        symbol=record.symbol,
        side=Side.BUY,
        order_type=record.order_type,
        qty=qty,
        requested_price=decision.entry_price,
        fill_price=fill_price,
        slippage_krw=0.0,
        commission_krw=0.0,
        tax_krw=0.0,
        gross_notional_krw=gross,
        net_cash_krw=-gross,
    )


def _grow_position(
    position: Position, record: OrderRecord, decision: EntryDecision
) -> tuple[Position, str]:
    """Grow a managed Position to its entry BUY's new cumulative fill (C3 S6b).

    The entry-side mirror of ``_apply_exit_fills``: the position size tracks the OSM cumulative
    fill (``cum_filled_qty``), recomputed from cum each tick (idempotent), never accumulated.
    Only called while ``position.state`` is INITIAL_RISK (the caller guards this — a position that
    has already taken a TP must never be reset, which would re-arm taken targets and could lower
    the stop). Two paths, both preserving every Position invariant and the raise-only stop rule:

      * HONEST VWAP (normal): re-derive entry_price + per_share_risk from the OSM ``avg_fill_price``
        (the true volume-weighted cost of all fills so far) so realized P&L / MTM (which key off
        entry_price) stay correct. The stop stays the decision's fixed stop; current_stop is NEVER
        lowered (``max``) and high_water is NEVER reset down (``max``).
      * FREEZE FALLBACK: if the new VWAP has been dragged to/at/below the stop (a later fill far
        under the entry), a VWAP rebuild would be born past its own stop (W2 — invalid Position).
        Keep the original entry/R/stop and grow the QUANTITY only. The position is already
        stop-breached so it will flatten the instant the BUY goes terminal (the working-BUY exit
        gate holds until then); freezing keeps a sound MANAGED Position meanwhile, never un-manages.
    """
    cum = record.cum_filled_qty
    stop = decision.stop_loss
    avg = record.avg_fill_price
    if (
        stop is not None
        and avg is not None
        and math.isfinite(avg)
        and math.isfinite(stop)
        and avg > stop
    ):
        try:
            grown = Position(
                run_id=position.run_id,
                symbol=position.symbol,
                entry_price=avg,
                initial_stop=stop,
                per_share_risk=avg - stop,
                qty_initial=cum,
                qty_open=cum,
                current_stop=max(position.current_stop, stop),
                high_water_price=max(position.high_water_price, avg),
                state=position.state,
                strategy_id=position.strategy_id,  # P1: grow 는 전략 라벨 보존
                atr_at_entry=position.atr_at_entry,  # M-2: 진입 시점 ATR 동결값 보존(grow 재계산 금지)
                target_at_entry=position.target_at_entry,  # T-2: 구조 목표가 보존(live=None → byte-불변)
                style_at_entry=position.style_at_entry,  # #20: 승격 상태 보존
                structure_lo=position.structure_lo,
                low_water_price=position.low_water_price,
                orb_low=position.orb_low,
                orb_high=position.orb_high,
                originating_scenario_id=position.originating_scenario_id,
                originating_scenario_revision=position.originating_scenario_revision,
                bar_revision=position.bar_revision,
                journal_trade_id=position.journal_trade_id,
            )
            return grown, f"vwap_grow cum={cum} entry={avg}"
        except PositionError:
            pass  # transient invariant edge -> freeze rather than un-manage the shares
    frozen = replace(position, qty_initial=max(position.qty_initial, cum), qty_open=cum)
    return frozen, f"freeze_grow cum={cum} entry={position.entry_price} (vwap<=stop)"


def _grow_pyramid_position(
    position: Position, add_qty: int, price: float
) -> Position | None:
    """M-4 피라미딩 ADD leg 을 기존 Position 에 흡수(총-1R 고정 스탑 재계산·raise-only).

    ``shadow_lifecycle._apply_pyramid_add`` 와 **수학·판정 동형**(같은 ``pyramid_new_stop`` SSOT). 체결
    모델링도 shadow 와 동일하게 관측가(``price``)를 쓴다 — ⚠️ **paper 브로커 뷰가 POSITION-LEVEL 이라
    scale-in add leg 의 order-level fill 을 분리 불가**(reconciler 가 whole-holding 을 add order 에 귀속 →
    QTY_OVER_ORDER diverge). 그래서 진입 BUY 의 deferred-fill(실체결 avg 재파생)을 add 에는 적용할 수
    없고, shadow 와 동일한 즉시-grow(관측가)로 배선한다(prod order-inquiry / 가상원장 = §7 후속 트랙에서
    실체결 재파생으로 격상). 관측가≈시장가 체결가라 총리스크는 슬리피지만큼만 1R 에서 벗어난다(보수 방향
    가드: new_avg>current_stop 확인·아래).

    총-1R 캡 분모 = ``position.total_1r_krw``(첫 add=원 진입 파생·이후=동결 스칼라 — initial_stop 재앵커
    前 캡처). ``new_stop = pyramid_new_stop(new_avg, total_1r, new_qty, current_stop)``(raise-only). 방어:
    ``price`` 비유한/<=0·``add_qty``<1·``new_avg <= current_stop``(psr<=0 = 트레일 러너가 평단 위로 스탑을
    올린 극단·decider 가드가 이미 차단하나 defense-in-depth)·Position 계약 위반이면 None(포지션 무변경 —
    honest, 원 스탑이 계속 보호). qty_initial 은 원 진입 수량 동결(add 는 qty_added_total 로 추적) →
    불변식 ``qty_open == qty_initial + qty_added_total`` 보존.
    """
    if not math.isfinite(price) or price <= 0 or add_qty < 1:
        return None
    new_qty = position.qty_open + add_qty
    new_avg = (position.entry_price * position.qty_open + price * add_qty) / new_qty
    if new_avg <= position.current_stop:  # psr<=0 → 추가 시 Position 계약 위반(shadow 가드 동형)
        return None
    total_1r = position.total_1r_krw  # 첫 add=원 진입 파생·이후=동결값(initial_stop 재앵커 前 캡처)
    new_stop = pyramid_new_stop(new_avg, total_1r, new_qty, position.current_stop)
    per_share_risk = new_avg - new_stop
    if per_share_risk <= 0:  # 계약 위반(위 가드가 이미 차단) — honest skip(원 스탑 유지)
        return None
    try:
        # ``replace`` 로 shadow ``_apply_pyramid_add`` 와 동형 — 열거하지 않은 필드(risk_cut_done 등)를
        # 보존한다(fresh Position 은 그것들을 default 로 리셋 = 미세 발산). 변경 필드만 명시.
        return replace(
            position,
            entry_price=new_avg,
            initial_stop=new_stop,  # R 앵커 재산출(shadow tranche _rebuild 동형): psr == entry - initial_stop
            per_share_risk=per_share_risk,
            # qty_initial 은 원 진입 수량 동결(add 는 qty_added_total 로 추적) → 불변식 유지.
            qty_open=new_qty,
            current_stop=new_stop,  # raise-only(pyramid_new_stop 이 클램프)
            high_water_price=max(position.high_water_price, price),  # shadow 동형(관측가)
            qty_added_total=position.qty_added_total + add_qty,
            pyramid_count=position.pyramid_count + 1,
            last_add_qty=add_qty,
            # 총-1R 분모 동결(스칼라): 첫 add 에서 위 캡처한 원 진입 파생 total_1r 를 박제(이후 add 는
            # initial_stop 재앵커로 파생 불가 → 이 동결값 재사용). 이미 설정됐으면 보존.
            total_1r_frozen=(
                position.total_1r_frozen if position.total_1r_frozen is not None else total_1r
            ),
        )
    except PositionError:
        return None  # 계약 위반(이론상 위 가드 차단) — 무변경(honest)


def _grow_ladder_position(
    position: Position, leg_qty: int, leg_price: float, plan_stop: float
) -> Position | None:
    """사다리 leg2 체결분을 leg1 Position 에 흡수 — shadow ``_rebuild_position_on_leg`` 와 **수학 동형**.

    ⚠️ **피라미딩 grow 와 다르다**: 피라미딩(``_grow_pyramid_position``)은 전체 스탑을 ``pyramid_new_stop``
    으로 올려 총-1R 을 유지하지만, 사다리는 ``plan_stop`` 이 **계획 시점에 고정**된 공유 스톱이고(모든 leg
    아래·build_tranche_plan 이 총-1R 을 leg 분할로 이미 보장) leg2 체결로 **수량만 성장·평단만 재계산**한다.
    new_qty = qty_open + leg_qty · weighted_entry = (entry*qty + leg_price*leg_qty)/new_qty ·
    per_share_risk = weighted_entry - plan_stop · initial_stop = plan_stop · current_stop =
    max(current, plan_stop)(raise-only·INITIAL_RISK 라 == plan_stop) · qty_initial = qty_open = new_qty ·
    high_water = max(hw, leg_price). shadow ``_rebuild_position_on_leg`` 와 필드별 1:1.

    체결가 = 관측가 ``leg_price``(브로커 resting 아니라 터치-제출 = 편차 정직 표기 대상). 관측가는
    ``leg2_price`` 이하일 때만 이 함수에 도달하므로 계획가보다 우호(또는 같음)이고 plan_stop 보다는 항상
    높다(터치 판정이 plan_stop 도달 前). 방어(honest None → 포지션 무변경·원 스탑 유지): ``leg_price``/
    ``plan_stop`` 비유한·<=0, ``leg_qty``<1, ``weighted_entry <= plan_stop``(psr<=0 = 계약 위반), Position
    계약 위반. qty_added_total/total_1r_frozen 은 건드리지 않는다(피라미딩 축과 분리 — 사다리 성장은
    qty_initial 재산이 SSOT·shadow 와 동형).
    """
    if not math.isfinite(leg_price) or leg_price <= 0 or leg_qty < 1:
        return None
    if not math.isfinite(plan_stop) or plan_stop <= 0:
        return None
    new_qty = position.qty_open + leg_qty
    weighted_entry = (position.entry_price * position.qty_open + leg_price * leg_qty) / new_qty
    per_share_risk = weighted_entry - plan_stop
    if per_share_risk <= 0:  # 계약 위반(이론상 plan_stop<leg2<=weighted) — shadow 가드 동형·무변경
        return None
    try:
        # shadow ``_rebuild_position_on_leg`` 와 동일 필드 집합만 replace(열거 안 한 필드 보존 — fresh
        # Position 은 그것들을 default 로 리셋 = 미세 발산). initial_stop = plan_stop 재앵커(psr == entry -
        # initial_stop 불변식 보존).
        return replace(
            position,
            entry_price=weighted_entry,
            initial_stop=plan_stop,
            per_share_risk=per_share_risk,
            qty_initial=new_qty,
            qty_open=new_qty,
            current_stop=max(position.current_stop, plan_stop),  # raise-only(INITIAL_RISK 라 == plan_stop)
            high_water_price=max(position.high_water_price, leg_price),
        )
    except PositionError:
        return None  # 계약 위반(이론상 위 가드 차단) — 무변경(honest)


def _position_for_setup(
    managed: dict[str, Position], symbol: str, strategy_id: str | None
) -> tuple[str, Position] | None:
    """Resolve a strategy-owned commitment to its one managed Position."""
    if strategy_id is not None:
        key = make_position_key(symbol, strategy_id)
        position = managed.get(key)
        return (key, position) if position is not None else None
    key = _managed_key_for_symbol(managed, symbol)
    return (key, managed[key]) if key is not None else None


def _position_for_marker(
    managed: dict[str, Position], marker: PyramidAddMarker
) -> tuple[str, Position] | None:
    """Resolve an in-flight scale-in marker to its one owning Position."""
    return _position_for_setup(managed, marker.symbol, marker.strategy_id)


def _committed_open_risk_krw(
    managed: dict[str, Position], ledger: LoopLedger
) -> float:
    """Return live portfolio risk including every durable, still-fillable BUY commitment.

    A ladder trigger commits every unfilled rung at plan creation, not when the synthetic trigger
    eventually submits it.  A scale-in marker commits shares whose broker fate is unresolved.  These
    are additive to managed/open-entry risk and therefore must remain in the heat numerator until
    balance truth folds them into the Position or the durable commitment is retired.
    """
    total = sum(p.qty_open * p.per_share_risk for p in managed.values())
    total += sum(
        max(0.0, intent.commit_price - intent.stop_loss) * intent.qty
        for intent in ledger.open_buys.values()
        if intent.commit_price is not None and math.isfinite(intent.commit_price)
    )

    for trig in ledger.ladder_triggers.values():
        resolved = _position_for_setup(managed, trig.symbol, trig.strategy_id)
        position = resolved[1] if resolved is not None else None
        marker = ledger.ladder_leg2_markers.get(trig.symbol)
        if marker is not None and marker.strategy_id != trig.strategy_id:
            marker = None
        applied = (
            max(0, position.qty_open - marker.orig_qty_open)
            if position is not None and marker is not None else 0
        )
        remaining_leg2 = max(0, trig.leg2_qty - applied)
        total += remaining_leg2 * max(0.0, trig.leg2_price - trig.plan_stop)
        if trig.leg3_price is not None and trig.leg3_qty is not None:
            total += trig.leg3_qty * max(0.0, trig.leg3_price - trig.plan_stop)

    for marker in ledger.pyramid_add_markers.values():
        resolved = _position_for_marker(managed, marker)
        if resolved is None:
            continue
        position = resolved[1]
        applied = max(0, position.qty_open - marker.orig_qty_open)
        remaining = max(0, marker.add_qty - applied)
        total += remaining * max(0.0, marker.price - position.current_stop)
    return total


def _finish_ladder_marker(
    ledger: LoopLedger, marker: PyramidAddMarker
) -> None:
    """Retire a filled ladder rung and deterministically re-arm an optional third rung."""
    trig_key = make_position_key(marker.symbol, marker.strategy_id)
    if trig_key not in ledger.ladder_triggers:
        if marker.strategy_id is not None:
            return
        matching = [k for k, t in ledger.ladder_triggers.items() if t.symbol == marker.symbol]
        if len(matching) != 1:
            return
        trig_key = matching[0]
    trig = ledger.ladder_triggers[trig_key]
    if trig.leg3_price is not None and trig.leg3_qty is not None:
        ledger.ladder_triggers[trig_key] = replace(
            trig,
            leg1_price=trig.leg2_price,
            leg2_price=trig.leg3_price,
            leg2_qty=trig.leg3_qty,
            leg3_price=None,
            leg3_qty=None,
        )
    else:
        del ledger.ladder_triggers[trig_key]


def _reconcile_scale_in_markers(
    managed: dict[str, Position], ledger: LoopLedger, holdings: tuple[Holding, ...],
    *, client: KisReadOnlyClient | None = None,
) -> None:
    """Do not attribute position-level balance deltas to a particular scale-in order.

    KIS paper exposes no per-order execution/pending-order authority.  A holding delta may be a
    manual or other-strategy BUY, so growing a marker from balance alone corrupts ownership and can
    arm a stop for the wrong shares.  Markers remain durable and the symbol is quarantined by SYNC
    until an ODNO-keyed order-fate reader is wired.  ``holdings`` is intentionally observed only by
    the ownership/naked checks downstream.
    """
    del holdings
    for kind, markers in (
        ("pyramid", ledger.pyramid_add_markers),
        ("ladder", ledger.ladder_leg2_markers),
    ):
        for symbol, marker in list(markers.items()):
            resolved = _position_for_marker(managed, marker)
            execution = None
            if client is not None and marker.broker_order_no is not None:
                try:
                    execution = client.get_order_execution(
                        marker.broker_order_no, marker.trading_date, marker.symbol
                    )
                except (KisApiError, OrderExecutionParseError) as exc:
                    log.critical(
                        "scale_in_order_fate_query_failed",
                        extra={"symbol": marker.symbol, "kind": kind, "error": str(exc)},
                    )
            if resolved is not None and execution is not None:
                key, position = resolved
                already_applied = max(0, position.qty_open - marker.orig_qty_open)
                base_entry = marker.orig_entry_price
                if base_entry is None:
                    if already_applied > 0:
                        log.critical(
                            "scale_in_legacy_partial_cost_basis_unknown",
                            extra={"symbol": marker.symbol, "kind": kind},
                        )
                        continue
                    base_entry = position.entry_price
                    marker = replace(marker, orig_entry_price=base_entry)
                    markers[symbol] = marker
                if execution.filled_qty > marker.add_qty:
                    log.critical(
                        "scale_in_execution_exceeds_marker",
                        extra={
                            "symbol": marker.symbol,
                            "kind": kind,
                            "filled_qty": execution.filled_qty,
                            "add_qty": marker.add_qty,
                        },
                    )
                    continue
                newly_filled = execution.filled_qty - already_applied
                if newly_filled > 0 and execution.avg_fill_price is not None:
                    prior_add_notional = (
                        position.entry_price * position.qty_open
                        - base_entry * marker.orig_qty_open
                    )
                    incremental_notional = (
                        execution.avg_fill_price * execution.filled_qty - prior_add_notional
                    )
                    incremental_price = incremental_notional / newly_filled
                    if not math.isfinite(incremental_price) or incremental_price <= 0:
                        log.critical(
                            "scale_in_incremental_fill_price_invalid",
                            extra={"symbol": marker.symbol, "kind": kind},
                        )
                        continue
                    if kind == "pyramid":
                        grown = _grow_pyramid_position(
                            position, newly_filled, incremental_price
                        )
                        if grown is not None:
                            grown = replace(
                                grown,
                                pyramid_count=marker.expected_pyramid_count,
                                last_add_qty=grown.qty_open - marker.orig_qty_open,
                            )
                    else:
                        if marker.strategy_id is not None:
                            trig = ledger.ladder_triggers.get(
                                make_position_key(marker.symbol, marker.strategy_id)
                            )
                        else:
                            matching = [
                                t for t in ledger.ladder_triggers.values()
                                if t.symbol == marker.symbol
                            ]
                            trig = matching[0] if len(matching) == 1 else None
                        grown = (
                            _grow_ladder_position(
                                position, newly_filled, incremental_price, trig.plan_stop
                            )
                            if trig is not None else None
                        )
                    if grown is not None:
                        managed[key] = grown
                        position = grown
                applied = max(0, position.qty_open - marker.orig_qty_open)
                if execution.remaining_qty == 0 and applied >= execution.filled_qty:
                    del markers[symbol]
                    if kind == "ladder" and applied > 0:
                        _finish_ladder_marker(ledger, marker)
                    continue
            log.critical(
                "scale_in_order_fate_unresolved",
                extra={
                    "symbol": marker.symbol,
                    "kind": kind,
                    "odno": marker.broker_order_no,
                    "detail": "ODNO-keyed fill authority unavailable; auto-grow prohibited",
                },
            )


def _build_position_on_fill(
    rt: OrderRuntime,
    managed: dict[str, Position],
    ledger: LoopLedger,
    *,
    trading_date: str = "",
    alert: Callable[[str], None] | None = None,
) -> tuple[FillBuildRow, ...]:
    """Build or GROW managed Positions from entry BUY fills (C3 S6b, deferred-fill).

    A KIS entry fill reaches the OSM via reconcile's record_fill, not a PaperFill. After D
    (reconcile), a BUY with ANY filled shares (PARTIALLY_FILLED or FILLED) whose symbol is not yet
    managed becomes a Position on its FIRST filled share — so the synthetic stop arms immediately
    (F runs the same tick), closing the partial-fill protection gap. build_position recomputes R
    from the ACTUAL fill (W1) and rejects a position born at/past its stop (W2). A first-build
    reject means we hold shares we cannot manage — surface LOUDLY (alert) and leave them for
    operator triage (the naked check blocks new entries; auto-flatten deferred).

    GROW (C3 S6b): once built, the SAME order's later partials are folded in via ``_grow_position``
    (qty tracks cum, VWAP entry re-derived) while the position is INITIAL_RISK. The order is tracked
    in ``ledger.entry_order_symbol`` (which symbol it built — growth ownership) + ``entry_applied_cum``
    (last cum folded in — idempotency). It joins ``built_order_ids`` (done, never reconsider) ONLY
    when TERMINAL with its final cum applied; while non-terminal it is re-processed each tick.

    RESURRECTION GUARD: a FILLED/terminal BUY stays in ``osm.all_orders()`` forever, so once an exit
    POPS its symbol this would REBUILD the closed position from the stale fill. The terminal-only
    consume + the ``entry_order_symbol`` ownership check (a tracked order whose symbol is no longer
    managed is consumed, NOT rebuilt) make each BUY fully processed exactly once. A SELL never
    coexists with a still-working BUY (the order_tick exit gate), so a non-terminal order's Position
    cannot be popped mid-grow — the ``position is None`` branch is pure defense in depth.
    """
    rows: list[FillBuildRow] = []
    for record in rt.observe.osm.all_orders():
        if record.side is not Side.BUY:
            continue
        if record.cum_filled_qty <= 0:
            continue  # nothing filled yet (working-unfilled) — no shares to manage
        if record.order_id in ledger.built_order_ids:
            continue  # fully processed (terminal build/grow, orphan, reject) — no resurrection
        terminal = record.is_terminal

        owned_sym = ledger.entry_order_symbol.get(record.order_id)
        if owned_sym is not None:
            # This order already built a Position — GROW it (and finalize when terminal).
            # entry_order_symbol 은 order_id→symbol(주문 소유권)이라 symbol 유지 — managed 는 복합키라
            # symbol 로 유일 키 해석(오늘 1:1).
            _owned_key = _managed_key_for_symbol(managed, owned_sym)
            position = managed[_owned_key] if _owned_key is not None else None
            if position is None:
                # Resurrection guard (defensive): the built Position is gone (popped). Never
                # rebuild a closed position from a stale fill — consume the order and move on.
                ledger.built_order_ids.add(record.order_id)
                ledger.entry_order_symbol.pop(record.order_id, None)
                ledger.entry_applied_cum.pop(record.order_id, None)
                continue
            applied = ledger.entry_applied_cum.get(record.order_id, 0)
            if (
                record.cum_filled_qty != applied
                and position.state is PositionState.INITIAL_RISK
            ):
                sidecar = rt.sidecar.get(record.order_id)
                if sidecar is not None and sidecar.decision is not None:
                    grown, detail = _grow_position(position, record, sidecar.decision)
                    managed[_position_key(grown)] = grown
                    ledger.entry_applied_cum[record.order_id] = record.cum_filled_qty
                    log.info(
                        "fill_grew_position",
                        extra={"symbol": owned_sym, "qty": grown.qty_open,
                               "entry": grown.entry_price, "cum": record.cum_filled_qty},
                    )
                    rows.append(FillBuildRow(
                        symbol=owned_sym, osm_order_id=record.order_id, built=True, grown=True,
                        qty=grown.qty_open, fill_price=grown.entry_price, detail=detail,
                    ))
            if terminal:
                # No more fills will arrive — the build/grow is final. Consume so a later exit that
                # pops the symbol cannot resurrect it from this now-stale terminal fill.
                ledger.built_order_ids.add(record.order_id)
                ledger.entry_order_symbol.pop(record.order_id, None)
                ledger.entry_applied_cum.pop(record.order_id, None)
            continue

        if _managed_key_for_symbol(managed, record.symbol) is not None:
            # Managed by a DIFFERENT order (re-entry / manual mix) — never double-build that
            # Position. Consume this order if terminal so it is not reconsidered forever. dedup 은
            # symbol 단위(직렬화 — 심볼당 1 setup 오늘) 유지: 이미 그 심볼에 어떤 setup 이든 있으면 skip.
            if terminal:
                ledger.built_order_ids.add(record.order_id)
            continue

        sidecar = rt.sidecar.get(record.order_id)
        if sidecar is None or sidecar.decision is None:
            # A filled BUY with no decision is an orphan (wiring bug / external) — never
            # fabricate a Position without its decision; ownership/reconcile own this.
            msg = (
                f"filled BUY {record.order_id} ({record.symbol}) has no sidecar decision; "
                f"cannot build a managed position"
            )
            log.error(
                "fill_without_decision",
                extra={"order_id": record.order_id, "symbol": record.symbol},
            )
            if alert is not None:
                alert(msg)
            ledger.built_order_ids.add(record.order_id)
            rows.append(FillBuildRow(
                symbol=record.symbol, osm_order_id=record.order_id,
                built=False, reject="no_decision", detail=msg,
            ))
            continue
        result = build_position(_synthesize_fill(record, sidecar.decision), sidecar.decision)
        if not result.ok:
            assert result.reject is not None
            msg = (
                f"build_position rejected entry BUY {record.symbol} "
                f"({result.reject.value}: {result.detail}); shares HELD but UNMANAGED — "
                f"operator triage (naked check blocks new entries; auto-flatten deferred)"
            )
            log.critical(
                "fill_build_rejected",
                extra={
                    "order_id": record.order_id, "symbol": record.symbol,
                    "reject": result.reject.value,
                },
            )
            if alert is not None:
                alert(msg)
            ledger.built_order_ids.add(record.order_id)
            rows.append(FillBuildRow(
                symbol=record.symbol, osm_order_id=record.order_id,
                built=False, reject=result.reject.value, detail=result.detail,
            ))
            continue
        position = result.position
        assert position is not None
        # STR-16: 진입 거래일 각인(보유 상한 기준점). ``build_position``(entry/assembly)은 거래일을
        # 모르므로 체결을 적용하는 이 지점이 유일한 스탬프 자리다 — 이 틱의 KR 거래일(= _tick_sync
        # ``trading_date``, 추가 clock read 0). 이후 grow/add 는 replace 로 이 값을 보존한다.
        position = replace(
            position,
            journal_trade_id=record.order_id,
            entry_trading_date=(trading_date or None),
        )
        # 최종 저장 = (symbol, strategy_id) 복합키. order ownership(entry_order_symbol)은 order_id→symbol
        # 이미 정밀하므로 symbol 유지(저장 키만 복합).
        managed[_position_key(position)] = position
        ledger.entry_order_symbol[record.order_id] = record.symbol
        ledger.entry_applied_cum[record.order_id] = record.cum_filled_qty
        log.info(
            "fill_built_position",
            extra={
                "symbol": record.symbol, "qty": position.qty_open,
                "entry": position.entry_price, "stop": position.current_stop,
            },
        )
        rows.append(FillBuildRow(
            symbol=record.symbol, osm_order_id=record.order_id,
            built=True, qty=position.qty_open, fill_price=position.entry_price,
        ))
        if terminal:
            # Filled fully in one observation (the common case) — finalize immediately.
            ledger.built_order_ids.add(record.order_id)
            ledger.entry_order_symbol.pop(record.order_id, None)
            ledger.entry_applied_cum.pop(record.order_id, None)
    return tuple(rows)


# --------------------------- S6: deferred SELL fill -> position reduce/close ---------------------------


def _apply_exit_fills(
    rt: OrderRuntime,
    managed: dict[str, Position],
    ledger: LoopLedger,
    *,
    alert: Callable[[str], None] | None = None,
) -> tuple[ExitFillRow, ...]:
    """Apply SELL fills the reconcile sweep just recorded to their managed positions (D'').

    The deferred-fill mirror of :func:`_build_position_on_fill`, for exits. After reconcile moves a
    working SELL toward FILLED, this reduces the matching Position. The post-fill position size is
    the SELL's ``position_qty_at_submit`` (the managed Position's qty_open at submit, a FIXED
    baseline) minus what the SELL has sold so far (``cum_filled_qty``). This is deliberately keyed
    off the POSITION qty, NOT the holding ``qty_at_submit`` (which the broker-view uses for fill
    detection): the two diverge under mix (manual buy / scale-in / clamp survivor), and keying the
    size off the holding leaves a full exit failing to pop (a phantom managed remainder, fail-OPEN).
    A FULL_EXIT reaches 0 (pop); a TP1/TP2 PARTIAL_EXIT reaches ``position_qty_at_submit -
    exit_qty > 0`` and KEEPS managing (its stop-raise + state advance were applied in place at
    submit by ``_manage_position``). Any holding beyond the position (the divergence) is left to
    surface as naked next tick — fail-loud, never silently kept managed.

      * SELL FILLED (the order itself fully executed) -> realize P&L ((avg_fill - entry) * cum)
        ONCE (``exited_order_ids`` guards re-realize / re-close across a same-symbol re-entry), then
        POP (full exit, new size <= 0) or REDUCE + keep (partial exit, new size > 0).
      * SELL PARTIALLY_FILLED (still working) -> reduce the position to the new size incrementally
        (idempotent: recomputed from cum), realize only on completion.

    A working SELL with no sidecar is a wiring bug (the loop registers one at submit) — surfaced,
    never guessed past. A FILLED SELL with no usable avg_fill_price (should be impossible —
    record_fill enforces > 0) applies the reduction but books 0 realized + alerts, never fabricates.
    A FILLED SELL whose symbol is no longer managed is benign (already applied) — once-only guard.
    """
    rows: list[ExitFillRow] = []
    for record in rt.observe.osm.all_orders():
        if record.side is not Side.SELL:
            continue
        if record.order_id in ledger.exited_order_ids:
            continue  # already fully applied (realize + final reduce/pop happened once)
        if record.state not in (OrderState.FILLED, OrderState.PARTIALLY_FILLED):
            continue  # no fill yet (working / rejected / cancelled handled by reconcile)
        sidecar = rt.sidecar.get(record.order_id)
        # 공존 B: SELL 이 줄이는 정확한 setup 복합키 = sidecar.position_key(제출 시 각인). 이 키로 managed 를
        # 직접 조회해 같은 종목 2 setup 공존 시 어느 setup 을 청산하는지 명확히 귀속(symbol→유일키 resolver 의
        # 1:1 전제 제거). sidecar.position_key 각인(신규 SELL)이면 **그 setup 만** 조작 — managed 에 없으면
        # 그 setup 은 이미 청산됨(benign·다른 setup 을 잘못 줄이지 않음, resolver 폴백 금지·오귀속 차단).
        # sidecar/position_key 부재(구 파일·미배선)만 symbol resolver 폴백(오늘 1:1·byte-identical).
        _exit_key = (
            sidecar.position_key
            if sidecar is not None and sidecar.position_key is not None
            else _managed_key_for_symbol(managed, record.symbol)
        )
        position = managed.get(_exit_key) if _exit_key is not None else None
        if position is None:
            # SELL filled but nothing managed — already applied on an earlier tick. Benign.
            if record.state is OrderState.FILLED:
                ledger.exited_order_ids.add(record.order_id)
            continue
        if sidecar is None:
            # A SELL the loop submitted MUST have a sidecar (the qty_at_submit baseline). Its
            # absence is a wiring bug — surface, never guess the post-fill position size.
            log.critical(
                "exit_fill_no_sidecar",
                extra={"order_id": record.order_id, "symbol": record.symbol},
            )
            if alert is not None:
                alert(
                    f"SELL {record.order_id} ({record.symbol}) has no sidecar; cannot apply its "
                    f"fill (qty_at_submit baseline missing) — operator triage"
                )
            continue
        baseline = sidecar.position_qty_at_submit
        if baseline is None:
            # A SELL the loop submitted MUST carry the position-qty baseline (set in
            # _submit_market_sell). Its absence is a wiring bug — surface, never fall back to
            # the holding qty_at_submit (the very conflation that caused the phantom-remainder
            # fail-open) and never guess the post-fill size.
            log.critical(
                "exit_fill_no_position_baseline",
                extra={"order_id": record.order_id, "symbol": record.symbol},
            )
            if alert is not None:
                alert(
                    f"SELL {record.order_id} ({record.symbol}) has no position_qty_at_submit "
                    f"baseline; cannot apply its fill — operator triage"
                )
            continue
        cum = record.cum_filled_qty
        price = record.avg_fill_price
        # Post-fill position size = the FIXED position qty at submit minus the SELL's CUMULATIVE
        # fill. Measured against the position baseline (not the holding qty_at_submit), so a full
        # exit reaches <= 0 and POPS even when the holding carried extra (un-owned) shares — those
        # surface as naked next tick rather than persisting as a phantom managed remainder.
        new_position_qty = baseline - cum
        if record.state is OrderState.FILLED:  # the SELL order itself fully executed
            if price is not None and math.isfinite(price) and price > 0:
                # R3-s2 L2: book realized NET of KR costs (commission both sides + 증권거래세 sell) via
                # the cost_model SSOT — the SAME formula the shadow book uses (이원화 금지). Partial
                # legs are qty-proportional (``cum``); slippage is internalized in the fill price.
                # Closes the documented "realized ignores fees (small optimism)" gap in the daily gate.
                realized = realized_net_krw(position.entry_price, price, cum, DEFAULT_KR_COST)
            else:
                realized = 0.0
                log.critical(
                    "exit_fill_unpriced",
                    extra={"symbol": record.symbol, "order_id": record.order_id},
                )
                if alert is not None:
                    alert(
                        f"FILLED SELL {record.symbol} has no usable avg_fill_price; applying the "
                        f"reduction (shares gone per broker) but booking 0 realized"
                    )
            ledger.realized_pnl_krw += realized
            ledger.exited_order_ids.add(record.order_id)
            if new_position_qty <= 0:  # FULL exit complete -> pop
                managed.pop(_exit_key, None)
                # The synthetic stop's data-gap backstop counts (_stale_protection) belong to the
                # position that just closed. Clear them on the pop so a same-symbol RE-ENTRY starts its
                # blind-count from 0 and never inherits the closed position's count — a leaked count
                # already past the threshold would trip a spurious protective SELL on the fresh
                # position's first unpriced tick (mirrors the naked_ticks / exit_deferred_ticks /
                # protect_unknown_ticks prunes). ``last_price`` is NOT cleared here: it is ALSO the
                # gross-exposure market-price fallback (_compute_gross_exposure) and must survive while
                # the symbol still carries bot exposure (a full exit can leave residual naked shares,
                # the documented divergence above). It is pruned by bot-relevance in ``order_tick``
                # once the symbol is fully gone — which is also exactly when a re-entry first becomes
                # possible (residual held shares NAKED-block new entries), so no stale price leaks in.
                ledger.staleness.pop(record.symbol, None)
                ledger.blind_since.pop(record.symbol, None)      # F-6: blind 에피소드 종료
                ledger.age_stale_since.pop(record.symbol, None)  # S2-1: 나이-stale 에피소드 종료
                ledger.alerted_stale.discard(record.symbol)
                log.info(
                    "exit_fill_closed",
                    extra={"symbol": record.symbol, "qty": cum,
                           "fill_price": price, "realized_krw": realized},
                )
                rows.append(ExitFillRow(
                    symbol=record.symbol, osm_order_id=record.order_id, closed=True,
                    filled_qty=cum, fill_price=price if price is not None else 0.0,
                    realized_krw=realized, new_qty_open=0,
                ))
            else:  # PARTIAL exit (TP1/TP2) complete -> reduce + keep (stop/state advanced at submit)
                managed[_exit_key] = replace(position, qty_open=new_position_qty)
                log.info(
                    "exit_fill_partial_done",
                    extra={"symbol": record.symbol, "qty": cum, "fill_price": price,
                           "realized_krw": realized, "new_qty": new_position_qty},
                )
                rows.append(ExitFillRow(
                    symbol=record.symbol, osm_order_id=record.order_id, closed=False,
                    filled_qty=cum, fill_price=price if price is not None else 0.0,
                    realized_krw=realized, new_qty_open=new_position_qty,
                ))
        else:  # PARTIALLY_FILLED (SELL still working) -> reduce incrementally, realize on completion
            managed[_exit_key] = replace(position, qty_open=new_position_qty)
            rows.append(ExitFillRow(
                symbol=record.symbol, osm_order_id=record.order_id, closed=False,
                filled_qty=cum, fill_price=price if price is not None else 0.0,
                realized_krw=0.0, new_qty_open=new_position_qty,
            ))
    return tuple(rows)


# --------------------------- S6: naked-inventory detection ---------------------------


def _detect_naked(
    holdings: tuple[Holding, ...],
    external: frozenset[str],
    managed: dict[str, Position],
    working_order_symbols: frozenset[str],
    partial_entry_unbuilt: frozenset[str],
    ledger: LoopLedger,
    *,
    unresolved_symbols: frozenset[str] = frozenset(),
    alert: Callable[[str], None] | None = None,
) -> tuple[NakedFindingRow, ...]:
    """Detect held BOT shares with NO synthetic-stop coverage (S6, detect + alert + block).

    Synthetic-stop protection = a managed Position the loop re-prices each tick. So "naked" is a
    bot-attributable holding with NO synthetic stop on it — either NO managed Position at all (a
    build_position-rejected entry, any reconcile edge that leaves bot shares unmanaged, or a
    PARTIALLY-filled entry BUY whose first build was rejected), OR a managed symbol whose HOLDING
    EXCEEDS its Position's ``qty_open`` with no working order to explain the surplus (C3 S6b: a
    partial-entry remainder that filled after a restart — the fresh OSM has no order to grow the
    re-adopted Position, so the extra shares carry no stop). The remedy here is DETECTION ONLY: a
    CRITICAL alert (re-fired on a cadence via the ledger) + the symbol returned so the caller BLOCKS
    new entries on it. We do NOT auto-flatten (operator decision; a gated auto-flatten is deferred).

    EXTERNAL / quarantined holdings are NEVER naked — the bot must not manage (or sell) what it
    did not open (빙그레 is the standing example). A working order makes a symbol NOT naked ONLY
    when it has no unprotected filled shares: a still-UNFILLED entry BUY (no shares yet), an
    in-flight exit SELL (its Position is still managed), and a still-working entry BUY whose filled
    shares ARE now a managed Position (C3 S6b — built + grown each tick so holding == qty_open) are
    excused; but a build-REJECTED partial entry OR a fate-unresolved (UNKNOWN/FAILED_SAFE) BUY that
    holds shares (passed in ``partial_entry_unbuilt``, not managed) is NOT — its filled shares have
    no synthetic stop and ARE naked even though an order is "working".

    Fix C — the alert re-fires: a standing unprotected position is alerted on its first naked tick
    and then every ``_NAKED_REALERT_TICKS`` consecutive naked ticks, so a missed one-shot alert
    cannot leave it silently exposed. The per-symbol counter resets when the gap is resolved.
    """
    # 공존 live 슬라이스 A: managed 는 복합키·holdings 는 symbol 이라 이 심볼에 걸린 모든 setup 의
    # qty_open 을 **합산**해 broker 잔고와 대조(오늘 1 setup 이라 합산 == 단일 = byte-identical·슬라이스 B
    # 복수 setup 에서도 정확). 합산 0 = 이 심볼에 managed setup 없음(= 구 ``h.symbol in managed`` False).
    managed_qty_by_symbol: dict[str, int] = {}
    for _pos in managed.values():
        managed_qty_by_symbol[_pos.symbol] = managed_qty_by_symbol.get(_pos.symbol, 0) + _pos.qty_open
    rows: list[NakedFindingRow] = []
    naked_this_tick: set[str] = set()
    for h in holdings:
        if h.qty <= 0:
            continue
        if h.symbol in external:
            continue  # external/quarantine — never the bot's to manage or flatten
        _managed_qty = managed_qty_by_symbol.get(h.symbol, 0)
        if _managed_qty > 0:
            # The Position covers qty_open shares. If the HOLDING exceeds that with no working order
            # to explain it (C3 S6b: a partial remainder filled after a restart — no OSM order to
            # grow the re-adopted Position), the SURPLUS shares carry NO synthetic stop -> naked.
            # A still-fillable working order (entry BUY growing, or exit SELL reducing) excuses a
            # transient divergence; a FATE-UNRESOLVED order (UNKNOWN/FAILED_SAFE) does NOT — it can
            # neither grow the Position nor record the fill, so its surplus must surface (Codex
            # safety). The managed qty_open part stays protected either way.
            excess = h.qty - _managed_qty
            excused = h.symbol in working_order_symbols and h.symbol not in unresolved_symbols
            if excess <= 0 or excused:
                continue
            naked_this_tick.add(h.symbol)
            detail = (
                f"managed Position covers {_managed_qty} but {h.qty} held with no "
                "working order — the surplus shares have no synthetic stop (partial remainder?)"
            )
            rows.append(NakedFindingRow(symbol=h.symbol, qty=excess, detail=detail))
            n = ledger.naked_ticks.get(h.symbol, 0) + 1
            ledger.naked_ticks[h.symbol] = n
            if n == 1 or n % _NAKED_REALERT_TICKS == 0:
                log.critical(
                    "naked_inventory_excess",
                    extra={"symbol": h.symbol, "excess": excess, "held": h.qty, "naked_ticks": n},
                )
                if alert is not None:
                    alert(
                        f"NAKED surplus {h.symbol} excess={excess} (held {h.qty}, tick {n}): "
                        f"{detail} — new entries BLOCKED, NO auto-flatten (operator triage)"
                    )
            continue
        if h.symbol in working_order_symbols and h.symbol not in partial_entry_unbuilt:
            continue  # pending (unfilled) entry or in-flight exit — owned, tracked, no loose shares
        naked_this_tick.add(h.symbol)
        if h.symbol in partial_entry_unbuilt:
            detail = (
                "held bot shares with no managed Position (no synthetic stop) despite a working "
                "order — a build-rejected partial entry, or a fate-unresolved (UNKNOWN) BUY holding "
                "shares: a working order does NOT excuse unprotected filled shares"
            )
        else:
            detail = (
                "held bot shares with no managed Position (no synthetic stop) and no working order"
            )
        rows.append(NakedFindingRow(symbol=h.symbol, qty=h.qty, detail=detail))
        n = ledger.naked_ticks.get(h.symbol, 0) + 1
        ledger.naked_ticks[h.symbol] = n
        if n == 1 or n % _NAKED_REALERT_TICKS == 0:
            log.critical(
                "naked_inventory",
                extra={"symbol": h.symbol, "qty": h.qty, "naked_ticks": n},
            )
            if alert is not None:
                alert(
                    f"NAKED inventory {h.symbol} qty={h.qty} (tick {n}): {detail} — new entries "
                    f"BLOCKED, NO auto-flatten (operator triage)"
                )
    # Reset the consecutive-naked counter for any symbol that recovered (no longer naked this
    # tick) so a future re-occurrence re-alerts immediately rather than waiting out a stale count.
    for sym in [s for s in ledger.naked_ticks if s not in naked_this_tick]:
        del ledger.naked_ticks[sym]
    return tuple(rows)


# --------------------------- S6: mark-to-market daily P&L bridge ---------------------------


def _compute_mtm(
    managed: dict[str, Position],
    snapshots: dict[str, PriceSnapshot | None],
    ledger: LoopLedger,
    anchor_equity_krw: float,
    fallback_pnl_pct: float,
    *,
    daily_loss_limit_pct: float,
) -> tuple[float, float, bool]:
    """Mark-to-market daily P&L: realized (closed exits) + unrealized (open positions).

    Returns ``(unrealized_krw, daily_pnl_pct, breached)``. Closing realized-only P&L misses
    open drawdown (the b3 critique); this adds the unrealized leg so the entry RiskEngine and
    the daily-loss alert see the live mark, not just booked losses. Unrealized sums
    ``(price - entry) * qty_open`` over PRICED managed positions (an unpriced position is skipped
    — a transient gap, never a fabricated mark).

    ``daily_pnl_pct`` needs an equity base: R3-s2 L1 makes this the DAY-START ANCHOR
    (``ledger.session_anchor_equity_krw`` — the day's first sourced tot_evlu_amt, frozen) rather
    than the intraday-varying live equity, so the % denominator is a stable start-of-day base
    (shadow-book parity). With ``anchor_equity_krw <= 0`` (not yet frozen / no equity) it cannot be
    computed, so the injected ``fallback_pnl_pct`` is used (structurally inert without an anchor, an
    extra safety). ``breached`` is the daily-loss-limit comparison the caller ALERTS on; the kill
    switch is NOT auto-tripped here.
    """
    # Unpriced (snap None or not finite/>0) -> None mark -> skipped by unrealized_mark_krw (the
    # price>0 filter, has_finite_price, is the live-side adapter; the summation is the shared gate).
    # managed 는 복합키·snapshots 는 bare symbol(피드 단위) → position.symbol 로 스냅 조회.
    unrealized = unrealized_mark_krw(
        (
            snap.price if snap is not None and snap.has_finite_price() else None,
            position.entry_price,
            position.qty_open,
        )
        for position in managed.values()
        for snap in (snapshots.get(position.symbol),)
    )
    mtm_total = ledger.realized_pnl_krw + unrealized
    if anchor_equity_krw > 0:
        daily_pnl_pct = mtm_total / anchor_equity_krw * 100.0
    else:
        daily_pnl_pct = fallback_pnl_pct
    breached = daily_loss_breached(daily_pnl_pct, daily_loss_limit_pct)
    return unrealized, daily_pnl_pct, breached



def _avg_turnover_krw(rt: OrderRuntime, symbol: str) -> AdvEstimate:
    """참여율 상한의 분모 = 그 종목 N일 평균 거래대금(KRW) **+ 그 값의 계보**. 없으면 NaN(정직).

    ATR 과 **같은 완료봉 baseline 캐시**라 추가 KIS 콜 0 이다. feed 가 완료봉 seam 을 안 갖거나
    바가 부족하면 NaN → 사이저/사다리가 clip 을 적용하지 못했다는 사실이 participation_pct=NaN 으로
    남는다(조용한 강등 금지). shadow 의 ``observe_loop._shadow_avg_turnover`` 와 **같은 산출**
    (``average_daily_turnover(get_completed_bars(...))``) — 두 경로 수량 clip 이 같은 값을 쓴다.
    L1-2(2026-09-07): 세션 값은 **공식 체결대금 우선**(runtime seam ``official_turnover_lookup``),
    결손 세션만 종가x거래량 근사 → 계보 official|mixed|proxy 가 값과 함께 스탬프된다.
    """
    get_bars = getattr(rt.indicators, "get_completed_bars", None)
    if not callable(get_bars):
        return AdvEstimate(math.nan, ADV_BASIS_UNAVAILABLE)
    lookup = rt.observe.official_turnover_lookup
    return average_daily_turnover(
        get_bars(symbol) or (),
        official_lookup=(None if lookup is None else (lambda date: lookup(symbol, date))),
    )


# --------------------------- 사다리(2-leg) live 배선 ---------------------------

# shadow 눌림 사다리 대상 playbook 집합(observe_loop._LADDER_PLAYBOOKS 와 동일 SSOT — 두 곳이
# 어긋나면 라우팅 발산). shadow 는 observe_loop 상수를 쓰고 live 는 여기서 같은 값을 핀한다.
_LADDER_PLAYBOOKS = ("SWING_PULLBACK_BUY",)


@dataclass(frozen=True)
class LadderBuild:
    """사다리 leg1 진입 사이징 + leg2 arm 스펙(순수 조립 결과). leg1 = 기존 resting LIMIT 경로로 제출
    (호출부가 RiskEngine 게이트 + decider 로 EntryDecision 조립 = 단일 진입과 동일 게이트 공유·shadow
    ``_finalize_ladder_plan`` 의 stop_width/min_rr/entry_risk 게이트 동형). ``leg1_sizing`` = leg1 계획
    qty/plan_stop 을 담은 SizingResult(사이저 대체 — 사다리 qty 는 build_tranche_plan 분할). ``entry_price``
    = leg1 계획가(정렬됨). ``strategy_id``·``structure_lo``·``daily_atr`` = leg1 EntryDecision 스탬프.
    ``daily_atr`` (alpha C2 · shadow-live 파리티) = 진입 시점 일봉 ATR = leg1 Position 의 M-2 Chandelier 트레일
    앵커(shadow leg1 ``_open`` 이 prov["daily_atr"] 로 스탬프하던 값). ``trigger`` = durable leg2 arm(leg1
    체결 후 관측가 터치 시 제출)."""

    leg1_sizing: SizingResult
    entry_price: float
    strategy_id: str
    structure_lo: float | None
    trigger: LadderTrigger
    daily_atr: float | None = None


def _build_ladder_for_candidate(
    rt: OrderRuntime,
    candidate: CandidateItem,
    *,
    primary_pb: str | None,
    breakout_retest_queue: bool,
    breakout_trigger: float | None,
    atr: float | None,
    account_equity: float,
    trading_date: str,
    run_id: str,
    ladder_params: LadderParams,
    dynamic_placement_enabled: bool,
    open_risk_krw: float = 0.0,
) -> LadderBuild | None:
    """사다리 대상 후보의 2-leg 계획을 조립한다(shadow ``consider_plan_entry``/``consider_breakout_retest_plan``
    의 **좌표·budget·불변식 동형** — 같은 순수 함수 ``build_ladder_plan``/``build_retest_ladder_plan``/
    ``place_dynamic_ladder`` 재사용). 비대상/degenerate/자금부족 → None(호출부는 단일 진입으로 폴백).

    분기(shadow ``_shadow_enter_or_plan`` 미러):
      ① primary ∈ _LADDER_PLAYBOOKS → 눌림 사다리(anchor=zone_hi·legs=[zone_hi, zone_lo]).
      ② breakout_retest_queue ∧ trigger → 리테스트 사다리(anchor=breakout_trigger·legs=[trigger, zone_hi]).
    ①②는 상호배타(같은 후보가 눌림 primary 이면서 breakout_retest_queue 이면 ①이 선행 — shadow 동형).

    budget/equity(shadow 대비 유일 다른 축, parity 정직): shadow 는 고정 nominal(_risk_budget_krw·
    _nominal_equity)을, live 는 **라이브 account_equity + risk_per_trade_pct** 로 1R budget 을 도출한다
    (single-entry 사이징과 동일 소스). risk_multiplier 는 미적용(shadow 사다리도 conviction 배수를 budget 에
    안 넣음 — total_risk_budget_krw=_risk_budget_krw). max_position_pct = sizer 파라미터(shadow 와 동일 소스).

    honest-None: strategy_id 없는 primary(좀비 차단)·zone 좌표 부재·account_equity 비유한/<=0 → None.
    조립·불변식(가격 strict 내림차순·수량 non-increasing·plan_stop<모든 leg·총-1R·notional cap)은
    ``build_tranche_plan`` 이 최종 재검증(placement 를 강제 통과시키지 않는다). leg1 == leg2 tick 붕괴/자금
    부족(단일 leg only)이면 None(2-leg 성립 불가 = 사다리 아님·단일 경로 폴백).
    """
    if not (math.isfinite(account_equity) and account_equity > 0.0):
        return None
    kl = candidate.key_levels
    zone_hi, zone_lo = kl.support_zone_hi, kl.support_zone_lo
    # 1R budget = single-entry 사이징과 동일 소스(risk_per_trade_pct·multiplier 1). shadow _risk_budget_krw 대응.
    risk_budget_krw = account_equity * rt.sizer.params.risk_per_trade_pct / 100.0
    if not (math.isfinite(risk_budget_krw) and risk_budget_krw > 0.0):
        return None
    # C3(owner 승인 2026-07-12): Allocator 배분층 — 사다리 총 budget 도 단일-진입과 같은 어댑터로 cap
    # (한쪽만 배선하면 사다리가 allocator 우회 — 조사 주의점 ③). cap 결과를 build_tranche_plan 의
    # total_risk_budget_krw 로 전달 → 불변식(strict 내림·총-1R·notional cap)은 그 함수가 최종 재검증.
    _alloc_cap = allocator_cap_for_entry(
        symbol=candidate.symbol,
        base_risk_krw=risk_budget_krw,
        base_notional_krw=0.0,  # 사다리 notional 은 build_tranche_plan 의 max_position_pct 가 별도 강제
        equity_krw=account_equity,
        open_risk_krw=open_risk_krw,
        portfolio_risk_budget_pct=rt.risk_engine.params.portfolio_heat_limit_pct,
    )
    if _alloc_cap.cap_risk_krw <= 0.0:
        log.info(
            "c3_allocator_ladder_exhausted",
            extra={"symbol": candidate.symbol, "reasons": list(_alloc_cap.reason_codes)},
        )
        return None  # 예산 소진 = 사다리 미생성(단일 폴백도 같은 cap 으로 0 → 무진입·정합)
    if _alloc_cap.cap_risk_krw < risk_budget_krw - 1e-9:
        log.info(
            "c3_allocator_ladder_cap",
            extra={
                "symbol": candidate.symbol, "budget_before": risk_budget_krw,
                "budget_after": _alloc_cap.cap_risk_krw,
                "reasons": list(_alloc_cap.reason_codes),
            },
        )
        risk_budget_krw = _alloc_cap.cap_risk_krw
    max_position_pct = rt.sizer.params.max_position_pct
    # 참여율 상한(2026-09-07): 사다리 총 notional 도 단일 진입과 **같은 분모/같은 %** 로 clip.
    # 이 인자가 없던 동안 사다리 경로만 상한을 우회했다(S2 감사). NaN = ADV 미가용 → 미적용.
    adv = _avg_turnover_krw(rt, candidate.symbol)
    adv_krw = adv.value_krw
    max_participation_pct = rt.sizer.params.max_participation_pct
    plan_id = f"{run_id}:{candidate.symbol}:ladder"
    created_at = utc_now_iso()

    # ① 눌림 사다리(primary ∈ _LADDER_PLAYBOOKS·zone 유효). anchor = zone_hi(leg1 앵커).
    if primary_pb is not None and primary_pb in _LADDER_PLAYBOOKS:
        if zone_hi is None or zone_lo is None:
            return None
        spec = resolve_strategy(primary_pb)
        if spec is None:  # 등록 playbook 없는 후보 거부(shadow _open 게이트 동형·좀비 차단)
            return None
        placement = (
            place_dynamic_ladder(
                anchor=float(zone_hi),
                structures_below=build_structures_below(kl, anchor=float(zone_hi)),
                atr=atr, impulse=None,
                # W2-S4b: situation 별 leg 분배 prior 배선(resolve_strategy SSOT). 미등록/부재 =
                # default_even byte-identical(resolve_leg_split 폴백). 좌표 무변경(분배는 build_ladder_plan qty).
                situation=spec.situation,
            )
            if dynamic_placement_enabled else None
        )
        tranche = build_ladder_plan(
            plan_id=plan_id, symbol=candidate.symbol, zone_hi=zone_hi, zone_lo=zone_lo,
            daily_atr=atr, structure_buffer_atr=ladder_params.structure_buffer_atr,
            total_risk_budget_krw=risk_budget_krw, account_equity=account_equity,
            created_at_utc=created_at, weights=ladder_params.weights,
            max_position_pct=max_position_pct, placement=placement,
            min_gap_atr=ladder_params.min_gap_atr,
            avg_daily_turnover_krw=adv_krw, max_participation_pct=max_participation_pct,
        )
        if tranche is None:
            return None
        # track_hi/lo·structure_lo = 실제 두 leg 좌표(shadow _finalize_ladder_plan 규약). placement None
        # (구거동)이면 원 좌표(zone_hi/lo). placement 적용 시 실제 leg trigger 가.
        if placement is not None:
            track_hi = tranche.legs[0].trigger_price
            track_lo = tranche.legs[-1].trigger_price
            structure_lo = tranche.legs[-1].trigger_price
        else:
            track_hi, track_lo, structure_lo = float(zone_hi), float(zone_lo), float(zone_lo)
        return _assemble_ladder_build(
            candidate, tranche, spec.strategy_id, structure_lo=structure_lo,
            zone_hi=track_hi, zone_lo=track_lo, placement=placement,
            trading_date=trading_date, run_id=run_id, created_at=created_at,
            daily_atr=atr,  # M-2(alpha C2): leg1 Position Chandelier 앵커
        )

    # ② breakout chase-강등 리테스트 사다리. anchor = breakout_trigger(leg1 앵커).
    if breakout_retest_queue and breakout_trigger is not None:
        if zone_hi is None or zone_lo is None:
            return None
        spec = resolve_strategy(primary_pb) if primary_pb is not None else None
        if spec is None:  # 등록 playbook 없는 후보 거부(shadow 동형)
            return None
        placement = (
            place_dynamic_ladder(
                anchor=float(breakout_trigger),
                structures_below=build_structures_below(kl, anchor=float(breakout_trigger)),
                atr=atr, impulse=None,
                # W2-S4b: situation prior 배선(리테스트 사다리·resolve_strategy SSOT — spec 비-None 검증됨).
                situation=spec.situation,
            )
            if dynamic_placement_enabled else None
        )
        tranche = build_retest_ladder_plan(
            plan_id=plan_id, symbol=candidate.symbol, breakout_trigger=breakout_trigger,
            support_zone_hi=zone_hi, support_zone_lo=zone_lo, daily_atr=atr,
            structure_buffer_atr=ladder_params.structure_buffer_atr,
            total_risk_budget_krw=risk_budget_krw, account_equity=account_equity,
            created_at_utc=created_at, weights=ladder_params.weights,
            max_position_pct=max_position_pct, placement=placement,
            min_gap_atr=ladder_params.min_gap_atr,
            avg_daily_turnover_krw=adv_krw, max_participation_pct=max_participation_pct,
        )
        if tranche is None:
            return None
        if placement is not None:
            track_hi = tranche.legs[0].trigger_price
            track_lo = tranche.legs[-1].trigger_price
            structure_lo = tranche.legs[-1].trigger_price
        else:
            track_hi, track_lo, structure_lo = (
                float(breakout_trigger), float(zone_hi), float(zone_lo),
            )
        return _assemble_ladder_build(
            candidate, tranche, spec.strategy_id, structure_lo=structure_lo,
            zone_hi=track_hi, zone_lo=track_lo, placement=placement,
            trading_date=trading_date, run_id=run_id, created_at=created_at,
            daily_atr=atr,  # M-2(alpha C2): leg1 Position Chandelier 앵커
        )

    return None


def _assemble_ladder_build(
    candidate: CandidateItem,
    tranche: TranchePlan,
    strategy_id: str,
    *,
    structure_lo: float,
    zone_hi: float,
    zone_lo: float,
    placement: object | None,
    trading_date: str,
    run_id: str,
    created_at: str,
    daily_atr: float | None,
) -> LadderBuild | None:
    """조립된 TranchePlan 을 leg1 SizingResult + leg2(+leg3) LadderTrigger 로 변환. 2-leg 미만(단일 leg
    성립)이면 None — 사다리는 정의상 ≥2-leg(shadow build_ladder_plan 이 <1주 tail 을 drop 하면 단일 leg 만
    남을 수 있으나, 그건 사다리가 아니라 단일 진입이므로 단일 경로에 위임 = None). C4a: 3-leg 계획이면
    leg2 = legs[1](중간 rung — 구 legs[-1] 언팩은 3-leg 에서 중간 leg 를 침묵 드랍)·leg3 는 트리거에
    실려 leg2 grow 후 rearm 으로 소비된다. leg1 사이징 = 사다리 계획 qty/plan_stop 을 담은 SizingResult
    (사이저 대체 — 호출부 RiskEngine 게이트+decider 로 EntryDecision 조립·shadow _finalize 게이트 동형)."""
    if len(tranche.legs) < 2:
        return None
    leg1, leg2 = tranche.legs[0], tranche.legs[1]
    leg3 = tranche.legs[2] if len(tranche.legs) >= 3 else None
    # leg1 사이징 = 사다리 계획 qty/plan_stop(사이저 산출 대체). notional/risk 는 leg1 좌표 기준. stop_basis
    # = "structure"(사다리 스톱 = 구조·shadow prov 동형). 호출부가 이 SizingResult 로 RiskEngine 게이트
    # (stop_width/min_rr/gross/heat) + decider 로 EntryDecision(ENTER_LIMIT_PULLBACK)을 조립한다.
    _struct_lo = structure_lo if structure_lo < leg1.trigger_price else None
    leg1_sizing = SizingResult(
        qty=leg1.qty,
        stop_loss=tranche.plan_stop,
        atr_mult_used=0.0,  # 구조 스톱(ATR 배수 미사용)
        per_share_risk=leg1.trigger_price - tranche.plan_stop,
        risk_amount_krw=leg1.qty * (leg1.trigger_price - tranche.plan_stop),
        notional_krw=leg1.qty * leg1.trigger_price,
        # 계획 수량을 줄인 상한을 leg1 사이징에도 승계한다(계획 레코드 = tranche.capped_by 가 SSOT).
        # participation_pct 는 **계획 총 notional** 기준이라 leg1 단독 비율보다 크다 — 그것이 실제로
        # 시장에 얹히는 총량이므로 그 값을 스탬프한다. ADV 미가용이면 NaN(조용한 강등 금지).
        capped_by=tranche.capped_by,
        reason=None,
        stop_basis="structure",
        participation_pct=tranche.participation_pct,
    )
    inval = (
        placement.invalidation_price if placement is not None else None  # type: ignore[attr-defined]
    )
    try:
        trigger = LadderTrigger(
            symbol=candidate.symbol,
            leg1_price=leg1.trigger_price,
            leg2_price=leg2.trigger_price,
            leg2_qty=leg2.qty,
            plan_stop=tranche.plan_stop,
            strategy_id=strategy_id,
            support_level=structure_lo,  # X-4 SUPPORT_LOST reap 기준(shadow structure_lo = leg2 가)
            zone_hi=zone_hi,
            zone_lo=zone_lo,
            trading_date=trading_date,
            run_id=run_id,
            created_at_utc=created_at,
            invalidation_price=inval,
            leg3_price=(leg3.trigger_price if leg3 is not None else None),
            leg3_qty=(leg3.qty if leg3 is not None else None),
        )
    except StateStoreError:
        return None  # 불변식 위반(이론상 build_tranche_plan 이 차단) — honest 폴백
    return LadderBuild(
        leg1_sizing=leg1_sizing, entry_price=leg1.trigger_price,
        strategy_id=strategy_id, structure_lo=_struct_lo, trigger=trigger,
        daily_atr=daily_atr,  # M-2(alpha C2): leg1 Position Chandelier 앵커(shadow leg1 _open 동형)
    )


def _submit_ladder_leg1(
    runtime: LiveRuntime,
    rt: OrderRuntime,
    candidate: CandidateItem,
    build: LadderBuild,
    snapshot: PriceSnapshot,
    *,
    open_symbols: frozenset[str],
    ledger: LoopLedger,
    account_equity: float,
    kill_switch_active: bool,
    daily_pnl_pct: float,
    data_quality_status: str,
    trading_date: str,
    gross_exposure_krw: float,
    open_risk_krw: float,
    equity_source_stale: bool,
    raw_rvol: float,
    alert: Callable[[str], None] | None = None,
    open_setup_keys: frozenset[str] = frozenset(),
    fire_gate: Callable[[str, str | None, str], bool] | None = None,
    fire_playbook: str | None = None,
    regime_state: str | None = None,
) -> EntrySubmissionRow:
    """사다리 leg1 = 기존 resting LIMIT 진입 경로 재사용(단일 심볼 단일 working 주문). RiskEngine 게이트
    (kill/daily/DD/gross/heat/stop_width/min_rr — shadow ``_finalize_ladder_plan`` 게이트 동형)를 leg1 제안
    (entry=leg1 계획가·stop=plan_stop·qty=leg1_qty)에 적용해 통과 시에만 ENTER_LIMIT_PULLBACK 을 제출하고
    leg2 를 durable arm 한다. 차단 시 no_submit(사다리 미생성·arm 안 함). leg1 제출 성공(open_buys 기록)
    시에만 arm — 실패(submit_error)면 arm 안 함(leg1 없이 leg2 무의미).

    ⚠️ decider 재사용 불가(retest leg1 의 watcher trigger 는 QUEUE 라 decider 가 ENTER_LIMIT_PULLBACK 을
    내지 않음) → EntryDecision 을 직접 조립(action=ENTER_LIMIT_PULLBACK·limit=leg1 계획가·stop=plan_stop).
    RiskEngine 게이트는 그대로 재사용(단일 진입과 동일 hard-block 집행). 동시 복수 브로커 지정가 금지 제약
    준수(leg1 만 broker resting·leg2 는 루프-관리 합성 트리거).

    EB residual (Grok 2026-07-15): ``fire_gate`` 는 **risk 통과 후** 호출(단일 BUY 경로 3537 동형).
    risk 전 fire 는 ENTERED orphan(포지션 0)을 남김 — fire-after-risk 정렬.
    """
    symbol = candidate.symbol
    sizing = build.leg1_sizing
    risk = rt.risk_engine.evaluate(
        RiskContext(
            symbol=symbol,
            proposed_price=build.entry_price,
            proposed_stop_loss=sizing.stop_loss,
            proposed_qty=sizing.qty,
            current_spread_pct=_spread_pct(snapshot),
            volume_ratio=raw_rvol,
            candidate_risk_flags=candidate.risk_flags,
            rsi_14=rt.indicators.get_rsi(candidate.symbol),  # I5: 진입 RSI 배선(soft_code 기록)
            is_mtf_aligned=None,
            sector_score=None,
            style=candidate.style,  # P0-4: sleeve 축 — 비시나리오 stop-width 진단용(EB-0 hard 면제)
            proposed_target=candidate.scenario_target,  # T-3: _chk_min_rr(leg1 = 가장 보수 R:R)
            strategy_id=build.strategy_id,  # 공존 B: dedup 복합키 축(leg1 = 이 setup 의 전략)
            scenario_backed=True,  # EB-0: 사다리 = 시나리오 백드 → STOP_TOO_WIDE hard 면제(1R qty)
        ),
        PortfolioState(
            kill_switch_active=kill_switch_active,
            daily_pnl_pct=daily_pnl_pct,
            open_symbols=open_symbols,
            account_equity=account_equity,
            data_quality_status=data_quality_status,
            gross_exposure_krw=gross_exposure_krw,
            open_risk_krw=open_risk_krw,
            equity_source_stale=equity_source_stale,
            open_setup_keys=open_setup_keys,  # 공존 B: (symbol, strategy) dedup 축
        ),
        rr_ratio=None,
    )
    if not risk.allowed:
        # RiskEngine hard-block(kill/daily/DD/gross/heat/stop_width/min_rr) → 사다리 미생성·arm 안 함.
        # fire_gate 미호출 = ENTERED orphan 0 (risk 거절에 원장 마커 없음).
        return EntrySubmissionRow(
            symbol=symbol, submitted=False, action="no_submit",
            reason=f"ladder_risk_block:{risk.hard_block}" if risk.hard_block else "ladder_risk_block",
        )
    # S5-4 entry ledger: risk 통과 후 fire-after-save (단일 진입 경로 3537 동형).
    if fire_gate is not None and not fire_gate(symbol, fire_playbook, LEG1):
        return EntrySubmissionRow(
            symbol=symbol, submitted=False, action="no_submit",
            reason="scenario_refire_blocked",
        )
    rt.risk_tracker.record(symbol, risk.risk_score, trading_date)
    # leg1 EntryDecision 직접 조립(decider 우회 — QUEUE trigger 라 decider 미적용). ENTER_LIMIT_PULLBACK ·
    # limit=leg1 계획가 · stop=plan_stop · qty=leg1_qty. 나머지 필드는 decider._build 미러(SCHEMA/run_id/
    # trading_date/risk 링키지).
    leg1_decision = EntryDecision(
        schema_version=ENTRY_DECISION_SCHEMA_VERSION,
        run_id=runtime.run_id,
        decided_at_utc=utc_now_iso(),
        trading_date=trading_date,
        symbol=symbol,
        action=EntryAction.ENTER_LIMIT_PULLBACK,
        reason="ladder_leg1",
        qty=sizing.qty,
        entry_price=build.entry_price,
        stop_loss=sizing.stop_loss,
        limit_price=build.entry_price,  # leg1 계획가 = resting LIMIT 가(entry_price == 송신가 == 체결상한)
        per_share_risk=sizing.per_share_risk,
        risk_amount_krw=sizing.risk_amount_krw,
        risk_score=risk.risk_score,
        rr_checked=risk.rr_checked,
        hard_block=None,
        strategy_id=build.strategy_id,
        structure_lo=build.structure_lo,
        # M-2/T-2 (alpha C2 · shadow-live 파리티): leg1 Position 의 Chandelier 앵커 + target-앵커 TP1 목표가.
        # shadow leg1 ``_open`` 이 prov["daily_atr"]/scenario_target 로 스탬프하던 값과 동형 소스·가드(finite>0/None).
        atr_at_entry=_finite_pos_or_none(build.daily_atr),
        target_at_entry=_finite_pos_or_none(candidate.scenario_target),
        orb_low=_finite_pos_or_none(candidate.key_levels.orb_low),
        orb_high=_finite_pos_or_none(candidate.key_levels.orb_high),
        # W5-L1b: 결정 시점 board-routed 레짐 carrier(단일 진입 decide 경로와 동형 — leg1 도 저널
        # ENTRY_SNAPSHOT 의 유일 dec 원천이라 여기 스탬프해야 사다리 trade 의 regime 축이 채워진다).
        regime_state=regime_state,
    )
    sub = _submit_entry_buy(runtime, rt, leg1_decision, ledger, alert=alert)
    # open_buys·ladder_triggers 는 (symbol, strategy_id) 복합키. leg1 intent 는 leg1_decision.strategy_id
    # (= build.trigger.strategy_id·non-empty)로 저장됐으므로 동일 복합키로 확인·arm.
    _ladder_key = make_position_key(build.trigger.symbol, build.trigger.strategy_id)
    if _ladder_key in ledger.open_buys:
        # leg1 제출 성공(intent durable) → leg2 arm(leg1 체결 후 관측가 터치 시 _tick_ladder 가 제출).
        ledger.ladder_triggers[_ladder_key] = build.trigger
        log.info(
            "ladder_leg1_submitted_leg2_armed",
            extra={"symbol": symbol, "leg1": build.trigger.leg1_price,
                   "leg2": build.trigger.leg2_price, "leg2_qty": build.trigger.leg2_qty,
                   "plan_stop": build.trigger.plan_stop},
        )
    return sub


# ------------------- DK-8: 외부 컨텍스트 counterfactual 스탬프(관측 전용) -------------------
# 판독기·스탬프 계약 SSOT = :mod:`stockbot.app.runtime.external_context_stamp`(shadow 진입 경로와 공유 —
# order_loop 이 observe_loop 를 import 하므로 반대 방향 재사용은 순환이라 공통 모듈로 분리했다).
# 아래 4개(별칭 2 + 어댑터 2)는 이 루프의 런타임 표면(LiveRuntime)에 맞춘 얇은 배선일 뿐 로직을
# 복제하지 않는다.
#
# ⛔ 행동 변화 0 (절대 계약): 스탬프의 소비 지점은 ①``EntryDecision.entry_meta``
# (→ ENTRY_SNAPSHOT.feature_snapshot·저널) ②deny 원장 ``features`` 두 관측 sink 뿐이고, 액션·수량·
# 가격·리스크 판정 어디에도 들어가지 않는다(잠금 = tests/unit/test_order_loop_external_context.py 의
# 뮤테이션 절: 번들 유무·counterfactual True/False 전 조합에서 action/qty/가격 동일).
_EXTERNAL_CONTEXT_CACHE = ectx.EXTERNAL_CONTEXT_CACHE  # 같은 dict 객체(테스트 격리 훅 = clear())
_decision_bundle_or_none = ectx.decision_bundle_or_none


def _external_context_bundles(state_root: Path) -> dict[str, DecisionFeatureBundle]:
    """durable 번들 문서 → ``{심볼: 번들}``(mtime 캐시). 부재/파손 = ``{}``(스탬프 없음).

    ``load_external_context_bundles`` 를 이 모듈 이름공간에서 넘긴다(판독 이원화 0 + 이 루프 전용
    판독 계측/격리 훅 유지).
    """
    return ectx.external_context_bundles(state_root, load=load_external_context_bundles)


def _external_context_entry_stamp(
    runtime: LiveRuntime, *, symbol: str
) -> dict[str, object] | None:
    """진입 결정 직후의 외부 컨텍스트 counterfactual 스탬프. 번들 없음/실패 = ``None``(honest 결측).

    ``mode``·state_root 는 이 런의 실제 파티션에서 뽑아 그대로 넘긴다 — 권한 판정을 여기서 다시
    만들지 않는다. 어떤 예외도 진입 흐름으로 새지 않는다(공유 헬퍼가 fail-soft).

    ``market`` = 이 루프의 시장 축(KR 주문 경로). 번들 문서는 KR·US 가 섞인 평면 dict 라 축을 넘기지
    않으면 심볼 충돌 시 다른 시장 번들이 근거로 각인된다(safety-auditor S3-3).
    """
    return ectx.external_context_entry_stamp(
        runtime.partition.state_dir.parent,
        mode=runtime.mode.value,
        symbol=symbol,
        market=ectx.MARKET_KR,
        read=_external_context_bundles,  # 모듈 전역 조회(호출 시점 해석 — 계측/격리 훅 유지)
    )


def _event_window_entry_stamp(runtime: LiveRuntime, *, now: datetime) -> dict[str, object] | None:
    """SH-9.2⑥ 이벤트 창 would-block 기록(관측 전용). 계약·판독 SSOT =
    :mod:`trade.infra.runtime.event_window_stamp`(shadow 진입 경로와 공유).

    심볼 인자가 없는 이유 = 이 축은 **DAY_LEVEL** 이다(그 시각 시장 전체에 하나). ``now`` 는 이 틱의
    논리 시각(``_confirm_now`` — 주입 now 우선)을 그대로 넘긴다: 창은 시각 함수라 여기서 벽시계를
    다시 읽으면 같은 틱의 다른 판정들과 딴 시계를 보게 된다.
    """
    return event_window_entry_stamp(
        runtime.partition.state_dir.parent, market=ectx.MARKET_KR, now=now,
    )


# --------------------------- S5: entry submission ---------------------------


def _evaluate_and_submit_entry(
    runtime: LiveRuntime,
    rt: OrderRuntime,
    candidate: CandidateItem,
    snapshot: PriceSnapshot,
    gate_open: bool,
    *,
    open_symbols: frozenset[str],
    ledger: LoopLedger,
    skip_submit: bool,
    account_equity: float,
    kill_switch_active: bool,
    daily_pnl_pct: float,
    data_quality_status: str,
    trading_date: str,
    # 누적 DD(%, 양수). **None = 미상**(equity 미신뢰·peak 부재) — 그때 사이징 dd 곱수는 중립이고
    # (shadow ``ShadowBook.cumulative_drawdown_pct`` 와 같은 규약) 차단기 축만 inert 0.0 으로 읽는다.
    cumulative_drawdown_pct: float | None = None,
    gross_exposure_krw: float = 0.0,
    open_risk_krw: float = 0.0,  # R2-b: committed portfolio open-risk (Σ managed qty_open*per_share_risk)
    equity_source_stale: bool = False,
    alert: Callable[[str], None] | None = None,
    scheduler: ObserveScheduler | None = None,
    now_mono: float | None = None,
    now: datetime | None = None,
    kospi_regime_state: str | None = None,
    kosdaq_regime_state: str | None = None,
    kospi_realized_vol_pct: float | None = None,
    ladder_params: LadderParams | None = None,
    dynamic_placement_enabled: bool = True,
    primary_override: str | None = None,
    record_side_effects: bool = True,
    open_setup_keys: frozenset[str] = frozenset(),
    fire_gate: Callable[[str, str | None, str], bool] | None = None,
    scenario_state_fn: Callable[[str, str | None], ScenarioState | None] | None = None,
) -> tuple[EntryEvalRow, EntrySubmissionRow | None]:
    """Evaluate one candidate's entry on live prices and, on an ENTER verdict, submit ONE BUY.

    The order-loop's entry evaluation — equivalent to observe's ``_dry_run_entry`` EXCEPT
    raw_rvol comes from the live :class:`IndicatorFeed` (not observe's 0.0 constant), so a real
    feed actually drives ``would_trigger``. The decision path that follows mirrors the
    paper orchestrator's (activation -> watcher -> sizing -> risk -> decide) — same stages, same
    per-candidate tier derivation; the live loop additionally forks PULLBACK_LIMIT sizing on the
    LIMIT price and submits a resting LIMIT (the paper orchestrator sizes on the snapshot) — and
    the fill differs — a paper broker fills instantly, here we submit to KIS and the fill lands later via
    reconcile (deferred). SHADOW DEFAULT: in paper raw_rvol/atr are LIVE (KisIndicatorFeed built by
    default), so activation fires and paper entries submit. Only ``--no-live-indicators`` (or a
    non-paper construction) leaves a NullIndicatorFeed at 0 -> a structural 0 orders.

    Returns ``(eval_row, submission)``. ``submission`` is None when the candidate is observe-only
    (not would_trigger) or ``skip_submit`` (already managed OR a working order already on this
    symbol — no double-entry, no concurrent duplicate order). An IMMEDIATE trigger submits a MARKET
    buy; a PULLBACK_LIMIT trigger submits a resting LIMIT buy at its pullback target (L1/L2), sized on
    that limit price (CRITICAL-1). ⚠️ The order loop fills via the balance-poll reconcile (deferred),
    NOT a PaperBroker — in paper a LIMIT surfaces as a balance holding on the next poll (no true
    resting/partial/below-limit/expiry simulation), so real resting/partial-fill behavior (L3) is
    probe-gated and NOT exercised here.

    ``primary_override`` (공존 B 복수 setup): 지정 시 이 후보의 **특정 setup(playbook)**으로 평가·진입한다
    (watcher archetype/trigger·structure_stop·context·disabled·strategy_id 를 이 setup 으로 해석) — observe
    ``_dry_run_entry`` primary_override 미러. None(기본) = sleeve-aware primary(byte-identical).
    ``record_side_effects`` (공존 B): 2차 setup 평가는 VI tracker observe·scheduler.record 를 **재기록하지 않는다**
    (primary 패스가 tick 당 1회 기록 — 이중 기록 방지). primary 패스만 True(기본).
    ``open_setup_keys`` (공존 B): 현재 보유·in-flight 인 (symbol, strategy_id) 복합키 집합 — dedup
    이 (symbol, strategy) 단위로 판정하는 축(RiskContext.strategy_id 와 함께). 빈 집합 = symbol 축 폴백.
    ``fire_gate`` (S5-4 entry ledger): ENTER 확정 후 실제 발주 **직전**에 큐 fire 마커를 커밋
    (fire-after-save)하고 발주 진행 여부(newly_fired)를 돌려주는 게이트. None(기본·모든 기존 테스트) =
    게이트 없음 → 발주 결정 byte-identical. 매핑 없음(secondary/비큐) = True(기존 거동). False = 재발주
    차단/원장 오류로 이 진입 스킵(no_submit). **결정불변**: 정상 경로에선 항상 True → 진입 결정 불변.
    """
    _eligible = eligible_setup_playbooks(candidate)
    _setup_playbook = primary_override or select_primary_playbook(
        _eligible or candidate.allowed_playbooks, style=candidate.style
    )
    if _setup_playbook is not None:
        projected = project_candidate_for_playbook(candidate, _setup_playbook)
        if projected is None:
            raise UnsupportedScenarioSetup(
                f"unsupported scenario setup {candidate.symbol}:{_setup_playbook}"
            )
        candidate = projected
        # A match-set projection has already narrowed the candidate and overlaid this setup's exact
        # scenario coordinates.  Keep Watcher's scenario-first lane active; an override would bypass
        # those coordinates and price the entry from an unrelated flat support/resistance cluster.
        # Explicit overrides remain intact for legacy candidates without a match-set.
        if candidate.scenario_match_set is not None:
            primary_override = None
    symbol = candidate.symbol
    # Today's volume (RVOL numerator) is reused from the snapshot the loop already pulled, so a
    # KisIndicatorFeed makes no duplicate quote call; feeds that don't need it ignore the kwarg.
    # ``raw_rvol_opt`` keeps the get_rvol RAW Optional (None = no producer) for the invalidation
    # evaluator (S2-c, footgun F2: feeding the _finite_or_zero'd 0.0 would misread "no producer"
    # as "volume collapse"). The existing activation/sizing path keeps the 0.0-normalised value
    # UNCHANGED. One get_rvol call, both values derived.
    raw_rvol_opt = rt.indicators.get_rvol(symbol, today_volume=snapshot.volume)
    raw_rvol = _finite_or_zero(raw_rvol_opt)
    # Market regime is NOT a gate (2026-06-15 섀도우 기본거래 전환): no kospi_* signal is injected into
    # activation. The KOSPI regime survives only as the per-tick cohort LABEL (kospi_regime_state,
    # stamped in order_tick), never as an entry condition.
    # Tier from the candidate's stamped market cap (M4) — one derivation, shared by the
    # activation gates and the sizer so both see the same tier this tick.
    tier = classify_market_cap_tier(candidate.market_cap_krw)
    activation = rt.observe.activation.evaluate(
        ActivationContext(
            symbol=symbol,
            candidate_type=candidate.candidate_types[0] if candidate.candidate_types else "",
            activation_required=candidate.activation_required,
            # DK-18 S3: observe _dry_run_entry 와 **같은 값**(RAW Optional). 한쪽만 0.0 으로 강등하면
            # shadow 와 live 의 activation 판정이 갈린다(parity 계약).
            raw_rvol=raw_rvol_opt,
            signals=assemble_signals(candidate, snapshot),
            tier=tier,
        )
    )
    # S0D X-3 2부(flow/13 §5): VI 관측을 tracker 에 기록한 뒤 재개-hold 여부를 산출 — watcher(상방 VI
    # chase 강등)와 entry_confirm(VI-resume 보류)이 **같은 tracker/hold_sec 단일 소스**를 공유(shadow==
    # live·이원화 0). watcher.evaluate 前에 계산해야 vi_recent 를 넘길 수 있어 여기로 끌어올린다.
    # ``_vi_cleared_recently`` = tracker raw(entry_confirm 이 vi_active 를 먼저 보고 판정). watcher 의
    # ``vi_recent`` = **재개 창 한정**(vi_active True 제외 — VI 발동 中엔 entry_confirm 이 이미 보류하므로
    # 기록 intent 를 QUEUE 로 덮지 않음). observe _dry_run_entry 와 동일 계산(parity).
    # 틱 논리 시각 = 주입 now 우선(observe _dry_run_entry 의 `now or utc_now()` 미러 — X-5 점심
    # 억제·VI hold 가 틱 시각과 딴 시계를 보면 안 된다). 구 `utc_now()` 무조건 읽기는 ①run 루프의
    # "틱당 벽시계 1회" 계약 위반 ②주입 now 결정론 훼손(실시각이 점심 창일 때 테스트 40건이
    # 통째로 QUEUE 강등되는 것으로 발견 — 2026-07-18). None 폴백 = 구 직접 호출부 거동 보존.
    _confirm_now = now if now is not None else utc_now()
    # 공존 B: VI 관측 기록은 tick 당 1회(primary 패스만·record_side_effects) — 2차 setup 재평가가 같은 tick 을
    # 이중 기록하면 tracker 상태 오염(observe _dry_run_entry 미러). 2차 패스는 기록된 상태를 읽기만.
    if record_side_effects:
        rt.observe.vi_tracker.observe(symbol, snapshot.vi_active, _confirm_now)
    _vi_cleared_recently = rt.observe.vi_tracker.cleared_recently(
        symbol, _confirm_now, rt.observe.entry_confirm_params.vi_resume_hold_sec
    )
    _vi_recent = _vi_cleared_recently and snapshot.vi_active is not True
    # S0D X-5: ``now`` = 위 VI tracker 와 같은 틱 시각(_confirm_now) — watcher 점심 소프트 억제
    # (breakout-family IMMEDIATE→QUEUE)가 observe _dry_run_entry 와 동일 시각 소스(parity).
    # 공존 B: primary_override 지정 시 그 setup 의 archetype/trigger 로 해석(2차 setup verdict).
    # D-3: 아침 섹터 프라이밍 — observe 와 같은 순수 헬퍼(단일 소스 parity).
    _sector_caution = compute_morning_sector_caution(
        candidate.symbol, now=_confirm_now,
        enabled=rt.observe.watcher_params.morning_sector_caution_enabled,
        caution_sectors=load_caution_sectors(rt.interpretation_path),
        sector_rs_lookup=rt.sector_rs_lookup,
    )
    watch = rt.observe.watcher.evaluate(
        candidate, snapshot, vi_recent=_vi_recent, now=_confirm_now,
        primary_override=primary_override, sector_caution=_sector_caution,
    )
    # P2(flow/13 S00): graded conviction — observe _dry_run_entry 와 같은 순수 함수·같은 입력·같은 진입가
    # 유도(PULLBACK_LIMIT=tick-내림 앵커·그 외=관측가 — 아래 entry_px 결정과 동형이라 값 byte-identical).
    # C1b 게이트(아래) 입력이라 watcher 직후로 끌어올림 — 단일 계산을 decide 스탬프까지 재사용.
    if (watch.intent is TriggerIntent.PULLBACK_LIMIT
            and watch.limit_price is not None and watch.limit_price > 0):
        _grade_px = float(round_to_kr_tick(watch.limit_price, "down"))
    else:
        _grade_px = snapshot.price
    conviction = grade_entry(
        candidate,
        entry_price=_grade_px,
        trigger_level=watch.trigger_ref,
        rvol_band=activation.rvol_band,
        params=rt.observe.conviction_params,
    )
    # C1b(owner 승인 2026-07-12·flow_V2/entry/plan.md): conviction intent 게이트 — 강등-only(격상 금지·새
    # 진입 경로 0). B/C 의 IMMEDIATE(시장가 추격)를 QUEUE(리테스트 대기)로 강등 → 아래 breakout_retest_
    # queue 가 기존 리테스트 사다리(계획 지정가 leg) 경로로 라우팅(지정가/사다리 진입은 등급 무관 허용 —
    # C 사이징 0.5x는 grade risk_multiplier 체인이 기존 담당). observe _dry_run_entry 와 같은 순수 함수
    # (단일 소스 parity). 이후 trigger/triggering/eval_row/decide 전부 강등 후 verdict 를 소비한다.
    _pre_gate_watch = watch
    watch = demote_immediate_for_conviction(watch, conviction.grade)
    _intent_demoted_by = "conviction" if watch is not _pre_gate_watch else None
    if _intent_demoted_by is not None:
        log.info(
            "c1b_conviction_intent_demote",
            extra={
                "symbol": symbol, "grade": conviction.grade, "score": conviction.score,
                "demoted_to": watch.intent.value, "queue_limit": watch.limit_price,
            },
        )
    # W1-C1(flow_V2/entry/plan.md §W1-C1): C1c 리테스트 래치 상태를 emission 강등 게이트로 승격
    # (observe _dry_run_entry parity — 같은 순수 helper·같은 순서). conviction 강등 후(IMMEDIATE 잔존분만
    # 대상): SWINGxBREAKOUT ∧ breakout-family(SA-1) 이 큐에 매핑됐고 리테스트 확증(TRIGGERED) 전이며 강한
    # 돌파(breakout_strength_ok)도 아니면 IMMEDIATE→QUEUE 강등 → 아래 breakout_retest_queue 가 리테스트
    # 사다리(당일 resting-limit)로 라우팅해 **사다리 성립 시 조건부 보존**(geometry 불가·비정렬 클래스
    # [EVENT_DRIVEN 등]는 candidate_is_breakout 정렬로 강등 제외 — 보상 없는 발화 순손실 차단). ``_primary_
    # route`` 는 시나리오 side_map (symbol, primary_playbook) 키와 일치해야 하며(state_for 조회), 아래 사다리
    # 라우팅도 재사용(중복 select 제거·단일 소스). scenario_state_fn None(미배선·기존 테스트) = 무접촉
    # (byte-identical). strength 임계 = entry_confirm_params(observe 단일 소스). trigger/triggering/
    # breakout_retest_queue 전부 강등 **후** 값을 소비한다.
    _primary_route = (
        primary_override if primary_override is not None
        else select_primary_playbook(candidate.allowed_playbooks, style=candidate.style)
    )
    _scn_state = (
        scenario_state_fn(symbol, _primary_route) if scenario_state_fn is not None else None
    )
    # L1-1: 재교정 원장 갱신을 따라가는 임계(mtime 캐시 · 아래 발화 확인과 **같은 인스턴스**·
    # observe 와 같은 헬퍼). 부팅값으로 굳으면 월 경계에서 유니버스와 잣대가 갈린다.
    _confirm_params = current_entry_confirm_params(rt.observe)
    _strength_ok = breakout_strength_ok(
        raw_rvol_opt, snapshot,
        rvol_strong=_confirm_params.retest_bypass_rvol,
        turnover_strong=_confirm_params.retest_bypass_turnover_krw,
    )
    _pre_retest_watch = watch
    watch = demote_immediate_for_retest(
        watch, _scn_state, _strength_ok, style=candidate.style,
        is_breakout_family=candidate_is_breakout(candidate),  # SA-1: 사다리 라우팅 집합과 정렬
    )
    if watch is not _pre_retest_watch:
        _intent_demoted_by = "retest_pending"  # C1c 리테스트 대기 강등 provenance(측정 무결)
        log.info(
            "c1c_retest_intent_demote",
            extra={
                "symbol": symbol, "scenario_state": _scn_state.value if _scn_state else None,
                "demoted_to": watch.intent.value, "queue_limit": watch.limit_price,
            },
        )
    # 최종 WATCH 드롭 지점: observe와 같은 helper·입력·순서(Conviction→C1b→C1c→loose).
    _pre_loose_watch = watch
    watch, _loose_decision = apply_loose_entry(
        watch,
        grade=conviction.grade,
        extension_input=conviction.inputs.get("extension", 0),
        price=snapshot.price,
        has_ladder_structure=bool(
            build_structures_below(
                candidate.key_levels,
                # anchor 와 현재가 중 **낮은 쪽** 아래에 2·3차 rung 이 있어야 한다. 눌림은 손절이
                # 곧 지지라 "현재가 아래"만 보면 지지 자체를 rung 으로 착각해 사다리가 성립하는
                # 것처럼 보이고, 하류 조립에서 실패해 기존 지정가 진입까지 사라진다.
                anchor=min(snapshot.price, watch.trigger_ref)
                if watch.trigger_ref is not None else snapshot.price,
            )
        ),
        band_pct_by_archetype=band_pct_map(rt.observe.watcher_params),
        params=rt.observe.loose_entry_params,
    )
    _entry_meta: dict[str, object] = {"loose_entry": _loose_decision.to_meta()}
    # L1-2/L1-3: 참여율 상한 분모와 그 조정기준 계보(결정 시점 사실) — shadow ``_dry_run_entry`` 와
    # **같은 키·같은 산출**이라 평가행 entry_meta 파리티(shadow==live)가 유지된다. 사이징 결과
    # (participation_pct·capped_by)는 평가행이 아니라 진입 저널·deny 원장에만 실린다(아래).
    _adv = _avg_turnover_krw(rt, symbol)
    _entry_meta["liquidity"] = {
        "avg_daily_turnover_krw": _adv.value_krw,
        "adv_basis": _adv.basis,
        "adv_official_days": _adv.official_days,
        "adv_proxy_days": _adv.proxy_days,
    }
    if _loose_decision.loose:
        _entry_meta["loose_entry"]["original_trigger_intent"] = _pre_loose_watch.intent.value
        _entry_meta["loose_entry"]["original_limit_price"] = _pre_loose_watch.limit_price
    trigger = watch.intent
    # P2-2 adaptive cadence: derive the poll proximity[0,1] + tier from the SAME watcher verdict the
    # entry decision uses (so the recorded tier can never diverge from the levels the watcher fired on),
    # and record it (fetch_ok=True — this candidate WAS polled with a usable price) so the scheduler
    # re-prioritises its next poll. Pure/read-only — it sets HOW OFTEN we snapshot, never IF/WHAT to
    # trade (the order decision below is unchanged). ``rt.observe.watcher_params`` is the exact instance
    # the watcher was built with (build_observe_runtime), so proximity bands match the trigger bands. NOTE:
    # ``tier`` above is the MARKET-CAP tier (sizing); ``poll_tier`` here is the cadence tier — distinct.
    # 공존 B: scheduler.record 도 tick 당 1회(primary 패스만·record_side_effects) — 2차 setup 이 같은 심볼의
    # cadence 를 이중 기록하지 않게(observe _dry_run_entry 미러).
    if scheduler is not None and now_mono is not None and record_side_effects:
        proximity = compute_proximity(watch, snapshot.price, rt.observe.watcher_params)
        poll_tier = classify_tier(proximity, watch.intent, activation.activated)
        scheduler.record(
            symbol, tier=poll_tier, family=candidate_family(candidate),
            proximity=proximity, now=now_mono, fetch_ok=True,
        )
    triggering = trigger in (TriggerIntent.IMMEDIATE, TriggerIntent.PULLBACK_LIMIT)
    # P1(flow/13 S00): 격리 중 전략은 진입만 veto(관리/청산 무게이트) — observe _dry_run_entry 와 동일 conjunct.
    # 공존 B: primary_override 지정 시 그 특정 setup 의 전략이 격리 중인지 확인(2차 setup 은 자기 전략 축).
    if primary_override is not None:
        _ov_spec = resolve_strategy(primary_override)
        _disabled_id = (
            _ov_spec.strategy_id
            if _ov_spec is not None and _ov_spec.strategy_id in rt.observe.disabled_strategies
            else None
        )
    else:
        _disabled_id = strategy_disabled(candidate.allowed_playbooks,  # pin: 소스 문자열 핀(§9.5)
                                         rt.observe.disabled_strategies, style=candidate.style)
    # S0D X-A(flow/13 §5 X-1/X-3): 발화 틱 확인 게이트 — observe _dry_run_entry 와 **같은 순수 함수 +
    # 같은 env**(shadow==live P0 동형; tracker 는 프로세스-로컬). held 면 이번 틱 소프트 보류(would_trigger
    # False → 아래 제출 게이트 미도달 = WATCH 유지). rvol = raw_rvol_opt(RAW Optional·None 방어). raw_rvol 은
    # activation 이 이미 0.0→unmet 처리하므로 여기 도달=rvol 존재 함의(None 은 fail-open). VI 관측/재개-hold 는
    # 위 watcher 前에 이미 기록·산출(_vi_recent) — 같은 tracker 단일 소스(재-observe 금지·이중 기록 방지).
    _confirm = evaluate_entry_confirm(
        candidate, snapshot,
        rvol=raw_rvol_opt,
        vi_cleared_recently=_vi_cleared_recently,
        params=_confirm_params,
    )
    would_trigger = (
        activation.activated and triggering and gate_open and _disabled_id is None
        and not _confirm.held
    )
    # 슬라이스 2-d 무효화 veto (섀도우 실작동): 후보 thesis가 깨졌는지 tri-state 평가한다. would_trigger는
    # 순수 진입조건 정렬로 유지(EntryEvalRow 기록·would_trigger ∧ invalidated = veto counterfactual 측정
    # 표본). 진입 veto는 아래 제출 게이트에서 집행. raw_rvol_opt(get_rvol RAW Optional, None=생산자 없음 —
    # _finite_or_zero 거친 값 아님, footgun F2)와 watcher trigger_ref를 넘긴다. fail-soft(예외→빈 report=
    # invalidated False=진입 허용=fail-open).
    # W2-8: 기준선 소유자 = 이 틱이 평가 중인 셋업(``_setup_playbook`` — 투영·watcher·structure_stop 과
    # 같은 축). 재유도하면 공존 setup 에서 형제 셋업의 구조 레벨로 판정된다(이원화).
    inval = evaluate_candidate_invalidation(
        candidate, snapshot, raw_rvol=raw_rvol_opt, setup_playbook=_setup_playbook,
        trigger_ref=watch.trigger_ref,
    )
    # 사다리 라우팅 신호(observe_loop._dry_run_entry 미러): breakout-family 후보가 X-2 chase-강등으로 QUEUE
    # (리테스트 대기)에 들어간 틱인가. would_trigger=False 여도(QUEUE ∉ triggering) 리테스트 하방 사다리
    # 경로로 라우팅한다. 조건 = precursors(활성·게이트·미격리·미보류) ∧ intent==QUEUE ∧ archetype==BREAKOUT
    # ∧ breakout-family(X-A 파티션 SSOT) ∧ 유한 trigger_ref. shadow observe_loop:1352 와 동일 conjunct.
    _bo_trigger = watch.trigger_ref if (
        watch.trigger_ref is not None and math.isfinite(watch.trigger_ref) and watch.trigger_ref > 0
    ) else None
    breakout_retest_queue = (
        activation.activated and gate_open and _disabled_id is None and not _confirm.held
        and trigger is TriggerIntent.QUEUE
        and watch.archetype is Archetype.BREAKOUT
        and candidate_is_breakout(candidate)
        and _bo_trigger is not None
    )
    # 안 B(board별 레짐): 후보 소속 보드로 kospi/kosdaq 레짐 선택(순수 선택자·아래 사이징 배수와 동일
    # 값 재사용·측정 스탬프). board=KOSDAQ AND kosdaq feed 값 존재 → kosdaq, 그 외 → kospi 폴백(byte-identical).
    _regime_used = select_board_regime_state(
        candidate.board, kospi_state=kospi_regime_state, kosdaq_state=kosdaq_regime_state,
    )
    eval_row = EntryEvalRow(
        symbol=symbol,
        activation_state=activation.state.value,
        activated=activation.activated,
        unmet=activation.unmet,
        trigger_intent=trigger.value,
        limit_price=watch.limit_price,
        gate_allowed=gate_open,
        would_trigger=would_trigger,
        entry_confirm_hold=_confirm.outcome.value if _confirm.held else None,  # S0D X-A
        rvol_unavailable=_confirm.rvol_unavailable,  # B-5: X-1 RVOL transient-None fail-open 계측
        invalidated=inval.invalidated,
        invalidation_fired=inval.fired,
        invalidation_skipped=inval.skipped,
        breakout_retest_queue=breakout_retest_queue,  # 사다리 라우팅(shadow parity)
        breakout_trigger=_bo_trigger if breakout_retest_queue else None,
        regime_state_used=_regime_used,  # 안 B: board-routed 레짐 측정축(단일 kospi 와 병기)
        # C1b: 등급 + 강등 provenance(측정 무결 — observe eval row 와 동일 스탬프. 등급 없이
        # provenance 만 있으면 강등 빈도의 등급 분해가 불가하므로 함께 기록).
        conviction_grade=conviction.grade,
        conviction_score=conviction.score,
        intent_demoted_by=_intent_demoted_by,
        entry_meta=_entry_meta,
    )

    # 사다리(2-leg) 우선 라우팅(shadow ``_shadow_enter_or_plan`` 미러): 눌림/리테스트 대상이면 단일 진입 대신
    # leg1(resting LIMIT) 제출 + leg2 durable arm. skip_submit(이미 관리/working)·invalidated 는 사다리도
    # 금지(단일 진입과 동일). breakout_retest_queue 는 would_trigger=False 여도 사다리 경로(QUEUE = 리테스트
    # 대기). 눌림은 would_trigger ∧ primary ∈ _LADDER_PLAYBOOKS. 사다리 미생성(zone/자금 부족)이면 폴백:
    # 눌림은 아래 단일 경로로, 리테스트는 **단일 진입 안 함**(chase-강등은 리테스트 대기가 유일 진입로 —
    # shadow docstring ② 동형)이라 no_submit 로 조기 반환. sizing 도 사다리 leg1 qty 로(단일 사이징 대체).
    if not skip_submit and not inval.invalidated:
        # 공존 B: primary_override 지정 시 그 setup 의 playbook 으로 사다리 라우팅(2차 setup 이 눌림/리테스트면
        # 자기 setup 사다리). None = sleeve-aware primary(byte-identical). ``_primary_route`` 는 위 W1-C1
        # 강등에서 이미 산출(단일 소스·중복 select 제거).
        _is_pullback_ladder = (
            would_trigger and _primary_route is not None and _primary_route in _LADDER_PLAYBOOKS
        )
        if _is_pullback_ladder or breakout_retest_queue:
            _atr = rt.indicators.get_atr(symbol)
            build = _build_ladder_for_candidate(
                rt, candidate,
                primary_pb=_primary_route,
                breakout_retest_queue=breakout_retest_queue,
                breakout_trigger=_bo_trigger if breakout_retest_queue else None,
                atr=_atr, account_equity=account_equity, trading_date=trading_date,
                run_id=runtime.run_id, ladder_params=ladder_params or LadderParams(),
                dynamic_placement_enabled=dynamic_placement_enabled,
                # C3: allocator 예산 입력(R2-b grow 집계) — 사다리 budget cap(heat 예산 축만).
                open_risk_krw=open_risk_krw,
            )
            if build is not None:
                # S5-4 fire-after-risk: fire_gate 는 _submit_ladder_leg1 내부 risk 통과 후 호출
                # (단일 BUY 3537 동형). risk 전 fire → ENTERED orphan 금지(Grok HIGH residual).
                sub = _submit_ladder_leg1(
                    runtime, rt, candidate, build, snapshot,
                    open_symbols=open_symbols, ledger=ledger, account_equity=account_equity,
                    kill_switch_active=kill_switch_active, daily_pnl_pct=daily_pnl_pct,
                    data_quality_status=data_quality_status, trading_date=trading_date,
                    gross_exposure_krw=gross_exposure_krw, open_risk_krw=open_risk_krw,
                    equity_source_stale=equity_source_stale, raw_rvol=raw_rvol, alert=alert,
                    open_setup_keys=open_setup_keys,  # 공존 B: (symbol, strategy) dedup 축
                    fire_gate=fire_gate,
                    fire_playbook=_primary_route,
                    regime_state=_regime_used,  # W5-L1b: leg1 dec regime carrier(단일 경로 동형)
                )
                return eval_row, sub
            if breakout_retest_queue:
                # 리테스트 사다리 미생성 = 이번 틱 진입 없음(chase-강등을 관측가 즉시진입시키면 X-2 취지
                # 위배 — 단일 진입 금지). 다음 틱 재평가(zone/자금 생기면 그때 생성). 눌림은 아래 단일 폴백.
                return eval_row, EntrySubmissionRow(
                    symbol=symbol, submitted=False, action="no_submit",
                    reason="breakout_retest_no_ladder",
                )

    # Observe-only (not armed/triggered/gated) or already committed (held OR a working order on
    # this symbol) -> evaluate, do not submit. No double-entry, no concurrent duplicate order.
    if not would_trigger or skip_submit:
        return eval_row, None

    # 무효화 veto (S2-d): would_trigger ∧ ¬skip_submit 후보 중 thesis가 깨진 것은 진입만 차단한다. 이 게이트는
    # sizing/risk/decide/submit(아래) 前이라 entry-only — EXIT/청산(섹션 F, 이미 위에서 실행)·합성스톱·naked
    # 가드에 구조적으로 무접촉. 침묵 None 아닌 명시 row(reason=첫 fired 토큰)로 남겨 섀도우 측정이 'veto가 몇
    # 번·어느 토큰으로 막았나'를 본다(원칙 D). fail-open: invalidated False(예외/SKIPPED/데이터부재)면 통과.
    if inval.invalidated:
        return eval_row, EntrySubmissionRow(
            symbol=symbol,
            submitted=False,
            action="no_submit",
            reason=f"invalidated_veto:{inval.fired[0]}" if inval.fired else "invalidated_veto",
        )

    # Entry price for SIZING/RISK/DECIDE (CRITICAL-1): IMMEDIATE sizes on the live price; a resting
    # PULLBACK_LIMIT sizes on its LIMIT (the pullback target it would FILL at), NOT the live price —
    # so the stop is sized below the actual fill and the decider's stop-not-below-entry guard becomes
    # the limit_price > stop_loss naked-block. The sizing/risk/decide block is SHARED; only the final
    # submit forks by action (market vs resting limit).
    if trigger is TriggerIntent.PULLBACK_LIMIT:
        # The watcher sets limit_price for PULLBACK_LIMIT; guard the degenerate case so we never size
        # on a missing/<=0 price (would be a no-trade anyway). Defensive — should not occur.
        if watch.limit_price is None or watch.limit_price <= 0:
            return eval_row, EntrySubmissionRow(
                symbol=symbol, submitted=False, action="no_submit",
                reason="pullback_limit_missing_price",
            )
        # KR 호가단위 정렬을 sizing 前에(Codex MAJOR): 매수 LIMIT을 미리 내림(down)해 sizing·stop·decider
        # 가드(stop<entry)·체결-vs-stop 판정이 모두 wire가 보낼 가격과 동일하게 한다. wire에서만 내리면
        # raw entry로 stop<entry를 통과해도 rounded fill이 stop 아래로 떨어져 naked(체결 주식·stop 거절)가
        # 될 수 있다. wire(_submit)도 동일 down 정렬이라 entry_px == 송신가 == 체결상한.
        entry_px = float(round_to_kr_tick(watch.limit_price, "down"))
        if entry_px <= 0:  # sub-tick(<1원) 비현실 입력 방어 — 정렬 결과 무효면 무진입
            return eval_row, EntrySubmissionRow(
                symbol=symbol, submitted=False, action="no_submit",
                reason="pullback_limit_rounds_to_zero",
            )
        # 정렬된 진입가를 decision/commit/wire 단일 소스로 — OSM·commit_price·송신가가 모두 entry_px와
        # 일치(raw watch.limit_price를 쓰면 OSM/commit은 raw, wire는 rounded라 reconcile 불일치·Codex).
        submit_limit: float | None = entry_px
    else:  # IMMEDIATE
        entry_px = snapshot.price
        submit_limit = watch.limit_price  # breakout IMMEDIATE = None(market·limit 무시)

    # P2 graded conviction: 위 watcher 직후 1회 계산(C1b 게이트 입력) 재사용 — entry_px 와 _grade_px 는
    # 동형 유도(PULLBACK_LIMIT=tick-내림·IMMEDIATE=관측가)라 값 동일(이원화 0). 여기 도달한 IMMEDIATE 는
    # 게이트 통과분(grade A)뿐이다.
    # F2 sleeve-aware primary(§9.2): 한 틱 내 3회 소비(최종배수·구조스톱·strategy_id 스탬프) → 1회 계산 재사용.
    # 공존 B: primary_override 지정 시 그 setup 의 playbook 으로(전략/context/구조스톱을 이 setup 축으로 해석).
    _primary_pb = (
        primary_override if primary_override is not None
        else select_primary_playbook(candidate.allowed_playbooks, style=candidate.style)
    )
    # 공존 B: 이 setup 의 strategy_id(dedup 복합키 축). resolve 실패(미등록)면 None → dedup 이
    # symbol 축 폴백(decision.strategy_id None 은 아래 entry_reject_no_strategy 가 별도 차단).
    _entry_spec = resolve_strategy(_primary_pb) if _primary_pb else None
    _entry_strategy_id = _entry_spec.strategy_id if _entry_spec is not None else None
    # STR-14 단일 최종배수 함수(`STRATEGY.md` §5-3) — 사이징 곱셈은 risk_sizer 한 곳에서만 일어난다.
    # 안 B: 레짐은 위에서 산출한 board-routed 값(_regime_used) 주입(observe _dry_run_entry parity) —
    # eval_row 스탬프와 사이징이 같은 레짐 값을 쓴다(발산 0).
    # I5(2026-07-14): 진입 tick RSI = 과열 사이징 배수(overheat_mult·과매수 진입 축소).
    # rr 축 = 계획 좌표 R:R(사이저 stop 은 사이징 결과라 순환 — 계획 좌표가 사이징 前 유일 소스).
    # dd 축 = 이 틱의 live 누적 DD(%, peak 대비 양수). market_band(§1 KR:US 밴드)·loss_streak(§8 5연패)
    # 은 **생산자 미배선** → None(중립·honest-absent·부재를 벌점으로 날조하지 않는다).
    _entry_rsi = rt.indicators.get_rsi(symbol)
    _size_mult, _size_mult_breakdown = final_size_multiplier(
        SizeMultInputs(
            grade_mult=conviction.risk_multiplier,
            archetype=_entry_spec.archetype if _entry_spec is not None else None,
            regime_state=_regime_used,
            realized_vol_annual_pct=kospi_realized_vol_pct,
            rsi_14=_entry_rsi,
            rr_ratio=plan_rr_ratio(
                candidate.scenario_entry, candidate.scenario_stop, candidate.scenario_target
            ),
            cumulative_drawdown_pct=cumulative_drawdown_pct,
        ),
        params=rt.observe.size_mult_params,
    )
    # S0D-D0(flow/13, 2026-07-03): 전략 stop_source(예: S01=orb_low)가 있으면 구조 스톱 배치.
    # structure 와 support_floor 는 상호배타(사이저 계약) — 구조 경로면 support_floor 미전달.
    # W2-5(2026-09-05): floor SSOT = ``resolve_plan_stop_floor``. 돌파 셋업은 stop_source 가
    # 트리거 레벨 그 자체라 구조가 ATR 배수로 소거되던 것을 베이스 저점으로 대체한다. 입력은 **계획
    # 좌표**(scenario_entry·atr_at_scan)여야 스캐너 표시 stop 과 실행 stop 이 같은 값이 된다(라이브
    # 체결가를 넘기면 같은 시나리오가 두 값을 갖는다 = W2 감사가 지목한 괴리 형상).
    # STR-6 parity: 계획(build_trade_plan)과 **같은 함수·같은 zone 인자**. watcher 가 운반한 존
    # 하단을 zone_floor 로 넘겨야 '존 하단과 선언 구조 중 깊은 쪽' 규칙이 집행부에도 적용된다.
    _structure_stop, _structure_stop_source = resolve_plan_stop_floor(
        resolve_strategy(_primary_pb) if _primary_pb else None,
        candidate.key_levels,
        entry_anchor=candidate.scenario_entry,
        daily_atr=candidate.atr_at_scan,
        zone_floor=watch.support_floor,
    )
    if _structure_stop_source != FLOOR_SOURCE_DECLARED:
        # 대체 구조가 관여한 경우만 남긴다(채택/폴백 사유 전부) — 조용한 폴백 금지(§3-O②).
        log.debug(
            "structure_stop_floor_source",
            extra={
                "symbol": symbol,
                "playbook": _primary_pb,
                "floor": _structure_stop,
                "source": _structure_stop_source,
            },
        )
    # STR-6 측정 2-arm 키: 이 진입의 스톱 floor 가 **어디서 왔나**를 원장(ENTRY_SNAPSHOT.
    # feature_snapshot.entry_meta)에 각인한다. 로그만 남기면 "선언 구조 스톱 vs 존 하단 스톱"의
    # 코호트 net-R 을 사후에 나눠 볼 수 없다(계획 값은 candidate.scenario_stop_floor_source).
    _entry_meta["stop_floor"] = {
        "source": _structure_stop_source,
        "floor": _structure_stop,
        "plan_source": candidate.scenario_stop_floor_source,
    }
    # STR-6 라이브 축 판정(observe_loop._dry_run_entry 와 **같은 계약·같은 입력 소스**). 큐 레코드의
    # ``ScenarioRecord.verdict`` 는 영속 상태만 보는 property 라 "이번 틱에 논지가 깨졌나"를 모른다 —
    # 그 합성은 시세가 있는 두 집행 루프에서만 가능하다. 원장 각인만 하고 액션은 바꾸지 않는다
    # (무효화 veto 는 아래 제출 게이트가 이미 집행). 한쪽 루프에만 각인하면 파리티가 깨진다.
    _verdict, _verdict_reason = decide_scenario_verdict(
        inval,
        reached_zone=watch.intent in TRIGGERING_INTENTS,
        expired=bool(candidate.expires_at) and is_expired(candidate.expires_at, now),
        grade=conviction.grade,
    )
    _entry_meta["scenario_verdict"] = {
        "verdict": _verdict.value,
        "reason": _verdict_reason,
    }
    # M-2/T-2 (alpha C2 · shadow-live 파리티): 진입 시점 일봉 ATR — 사이저 stop 도출과 EntryDecision 스탬프의
    # 단일 소스(shadow ev.atr = obs.indicators.get_atr 와 SAME producer). 한 번 조회해 둘 다에 재사용(발산 0).
    _daily_atr = rt.indicators.get_atr(symbol)
    # 유동성 참여율 상한의 분모(단일 진입·사다리 공용 helper — 두 경로가 같은 값을 쓴다).
    _adv_krw = _adv.value_krw
    def _size_for_entry(entry_px: float) -> SizingResult:
        """이 후보를 ``entry_px`` 기준으로 사이징한다 — 사이저 + 유리체결 리스케일 + allocator cap.

        STR-11 파리티: loose 사다리 조립이 실패하면 원래 resting ``PULLBACK_LIMIT`` 자리로
        되돌려 **그 지정가 기준으로 다시** 사이징해야 한다(shadow 가 ``consider_entry`` 재호출로
        하는 것과 같은 일). 그래서 이 세 단계를 한 함수로 묶는다 — 두 번째 호출에 같은 수학이
        복제되면 두 경로의 사이징이 조용히 갈린다.
        """
        sizing = rt.sizer.size_long(
            entry_price=entry_px,
            atr=_finite_or_zero(_daily_atr),
            account_equity=account_equity,
            tier=tier,
            risk_multiplier=_size_mult,
            # 지지 zone 진입(L1·L2): 존 하단은 이제 ``resolve_plan_stop_floor`` 가 선언 구조와 함께
            # 해석해 ``_structure_stop`` 에 접힌다(계획과 같은 값·같은 0.4 ATR 버퍼). 그 경로가 값을 못
            # 내는 경우에만 watcher 가 운반한 존 하단이 사이저의 zone floor 로 남는다(상호배타 계약).
            support_floor=None if _structure_stop is not None else watch.support_floor,
            structure_stop=_structure_stop,
            # 참여율 clip(수량 축소 · 차단 아님). NaN = ADV 미가용 → 구 동작 그대로.
            avg_daily_turnover_krw=_adv_krw,
        )
        # EB-5/6: 시나리오 band_worst(scenario_entry) 대비 유리 체결 1R 리스케일 파리티(shadow 동일 함수).
        # 상향=유리 fill only · 1R/notional 캡 · heat/naked 경로 무변경(사이징 후 risk_engine 동일).
        if sizing.sizable and candidate.scenario_entry is not None:
            from stockbot.entry.entry_band import apply_favorable_fill_to_sizing

            _new_q, _cap = apply_favorable_fill_to_sizing(
                qty=sizing.qty,
                entry_price=entry_px,
                stop_loss=sizing.stop_loss,
                band_worst=candidate.scenario_entry,
                account_equity=account_equity,
                risk_per_trade_pct=rt.sizer.params.risk_per_trade_pct,
                risk_multiplier=_size_mult,
                max_position_pct=rt.sizer.params.max_position_pct,
                # 사이저와 **같은 참여율 상한**을 리스케일 상한에도 건다(유리 체결 상향이 상한을
                # 넘어서지 못하게 — 두 경로가 한 숫자를 공유).
                avg_daily_turnover_krw=_adv_krw,
                max_participation_pct=rt.sizer.params.max_participation_pct,
            )
            if _new_q != sizing.qty and _new_q >= 1:
                sizing = replace(
                    sizing,
                    qty=_new_q,
                    risk_amount_krw=sizing.per_share_risk * _new_q,
                    notional_krw=entry_px * _new_q,
                    capped_by=_cap or sizing.capped_by,
                )
            elif _new_q < 1:
                sizing = replace(
                    sizing, qty=0, risk_amount_krw=0.0, notional_krw=0.0,
                    capped_by=_cap or "favorable_fill_rescale",
                    reason="risk_budget_below_one_share",
                )
        # C3(owner 승인 2026-07-12·AB-0008): Allocator 배분층 — ranking→Allocator→Risk→Execution(flow/07).
        # 총-R 예산(RiskEngine portfolio_heat_limit_pct 와 같은 6% 단일 소스) x drawdown throttle 의 남은
        # 예산으로 qty 를 **축소**(resize) — RiskEngine heat 는 hard 차단 backstop 으로 존치(Allocator=배분·
        # Risk=차단 층 분리). open_risk_krw = R2-b 동일-틱 grow 집계 재사용(이중계상 0) → 순차 소비가
        # ranked-priority 예산 소진과 등가(allocator_cap_for_entry docstring). 예산 소진 = qty 0(사이저
        # reason 규약) → decide 가 REJECT(신규 차단 경로 아님 — 기존 not-sizable 정확히 동일 경로).
        if sizing.sizable:
            # base = **실현** risk(psr x qty — allocate_portfolio 계약 "사이저가 이미 산정한 사이즈")이지
            # sizing.risk_amount_krw(사이징 **예산** = equity x rpt% x mult·pre-floor)가 아니다 — 예산을
            # 넘기면 notional-cap binding 포지션에서 shadow(실현 base)보다 live 가 과축소되는 파리티 위반
            # (safety-audit S2 FIX-FIRST 2026-07-12·shadow _resolve_stop_qty 와 동일 식).
            _realized_risk = sizing.per_share_risk * sizing.qty
            _alloc_cap = allocator_cap_for_entry(
                symbol=symbol,
                base_risk_krw=_realized_risk,
                base_notional_krw=sizing.notional_krw,
                equity_krw=account_equity,
                open_risk_krw=open_risk_krw,
                    portfolio_risk_budget_pct=rt.risk_engine.params.portfolio_heat_limit_pct,
            )
            if _alloc_cap.cap_risk_krw < _realized_risk - 1e-9:
                _scale = (_alloc_cap.cap_risk_krw / _realized_risk
                          if _realized_risk > 0 else 0.0)
                _new_qty = math.floor(sizing.qty * _scale)
                # margin-of-safety(경계): floor 결과가 cap(=남은 예산)과 정확히 일치하면 RiskEngine heat
                # backstop(>= breach)이 축소 진입을 그대로 차단해 resize 가 무의미해진다 → 1주 더 줄여
                # projected heat 를 예산 **엄격 미만**으로(backstop 무발화 보장·차단 아닌 축소 의미 보존).
                if (_new_qty >= 1 and sizing.per_share_risk > 0
                        and sizing.per_share_risk * _new_qty >= _alloc_cap.cap_risk_krw - 1e-9):
                    _new_qty -= 1
                log.info(
                    "c3_allocator_cap",
                    extra={
                        "symbol": symbol, "qty_before": sizing.qty, "qty_after": _new_qty,
                        "cap_risk_krw": _alloc_cap.cap_risk_krw,
                        "reasons": list(_alloc_cap.reason_codes),
                    },
                )
                if _new_qty < 1:
                    sizing = replace(
                        sizing, qty=0, risk_amount_krw=0.0, notional_krw=0.0,
                        capped_by="allocator_budget", reason="allocator_budget_exhausted",
                    )
                else:
                    sizing = replace(
                        sizing, qty=_new_qty,
                        risk_amount_krw=sizing.per_share_risk * _new_qty,
                        notional_krw=entry_px * _new_qty,
                        capped_by="allocator_budget",
                    )
        return sizing

    sizing = _size_for_entry(entry_px)
    _loose_ladder_trigger: LadderTrigger | None = None
    _loose_plan_target_qty: int | None = None
    _loose_plan: TranchePlan | None = None
    # loose=True면 기존 사이저/allocator가 만든 계획 수량을 기존 TranchePlan에 1·2·3차로 분해한다.
    # 1차만 잘라내고 나머지를 잃지 않는다. 구조 rung/anti-martingale/총 1R 검증 실패 시 부분 진입도
    # 하지 않는다. 실제 주문은 아래 기존 MARKET submit과 기존 LadderTrigger add 경로를 그대로 탄다.
    if sizing.sizable and _loose_decision.loose:
        _loose_plan = build_loose_tranche_plan(
            plan_id=f"{runtime.run_id}:{symbol}:loose",
            symbol=symbol,
            entry_price=entry_px,
            plan_stop=sizing.stop_loss,
            planned_qty=sizing.qty,
            tranche_fraction=_loose_decision.tranche_fraction,
            structures_below=build_structures_below(candidate.key_levels, anchor=entry_px),
            account_equity=account_equity,
            max_position_pct=rt.sizer.params.max_position_pct,
            created_at=now or datetime.now(),
        )
        if _loose_plan is None or _entry_strategy_id is None:
            _fail = "loose_plan_none" if _loose_plan is None else "loose_no_strategy_id"
            # STR-11: 사다리 조립 실패 = 원래 눌림 자리로 **복원**(shadow 파리티·§5-2). 단
            # strategy_id 부재는 복원해도 같은 지점에서 다시 막히므로(전략 미등록) 종전대로 미제출.
            _restore_px = (
                _loose_restore_limit_px(_pre_loose_watch)
                if (_loose_plan is None and _entry_strategy_id is not None)
                else None
            )
            if _restore_px is None:
                return eval_row, EntrySubmissionRow(
                    symbol=symbol, submitted=False, action="no_submit", reason=_fail,
                )
            _loose_plan_target_qty = None
            trigger = TriggerIntent.PULLBACK_LIMIT
            entry_px = _restore_px
            submit_limit = _restore_px
            sizing = _size_for_entry(entry_px)  # 복원된 지정가 기준 재사이징(shadow 재호출 동형)
            _entry_meta["loose_entry"]["restored_to_pullback_limit"] = _fail
            log.info(
                "loose_restore_pullback_limit",
                extra={"symbol": symbol, "reason": _fail, "limit_price": entry_px},
            )
        else:
            _loose_plan_target_qty = _loose_plan.total_qty()
            if len(_loose_plan.legs) >= 2:
                _loose_build = _assemble_ladder_build(
                    candidate,
                    _loose_plan,
                    _entry_strategy_id,
                    structure_lo=_loose_plan.legs[-1].trigger_price,
                    zone_hi=_loose_plan.legs[0].trigger_price,
                    zone_lo=_loose_plan.legs[-1].trigger_price,
                    placement=None,
                    trading_date=trading_date,
                    run_id=runtime.run_id,
                    created_at=_loose_plan.created_at_utc,
                    daily_atr=_daily_atr,
                )
                if _loose_build is None:
                    # STR-11: 조립 실패 → 원래 눌림 자리 복원(§5-2 "자리 안 오면 사다리 대기").
                    _restore_px = _loose_restore_limit_px(_pre_loose_watch)
                    if _restore_px is None:
                        return eval_row, EntrySubmissionRow(
                            symbol=symbol, submitted=False, action="no_submit",
                            reason="loose_ladder_build_none",
                        )
                    _loose_plan = None
                    _loose_plan_target_qty = None
                    trigger = TriggerIntent.PULLBACK_LIMIT
                    entry_px = _restore_px
                    submit_limit = _restore_px
                    sizing = _size_for_entry(entry_px)
                    _entry_meta["loose_entry"]["restored_to_pullback_limit"] = (
                        "loose_ladder_build_none"
                    )
                    log.info(
                        "loose_restore_pullback_limit",
                        extra={"symbol": symbol, "reason": "loose_ladder_build_none",
                               "limit_price": entry_px},
                    )
                else:
                    sizing = replace(_loose_build.leg1_sizing, capped_by=STARTER_CAPPED_BY)
                    _loose_ladder_trigger = _loose_build.trigger
            else:
                leg1 = _loose_plan.legs[0]
                sizing = replace(
                    sizing, qty=leg1.qty,
                    risk_amount_krw=sizing.per_share_risk * leg1.qty,
                    notional_krw=entry_px * leg1.qty,
                    capped_by=STARTER_CAPPED_BY,
                )
    # L1-3(2026-09-07): 유동성 상한 스탬프를 **원장까지** 흘린다. 구 코드는 participation_pct·
    # capped_by 를 로그로만 남겨(risk_sizer_sized) 사후에 "그 세션에 참여율 상한이 몇 번 물었나"를
    # 원장만으로 셀 수 없었다 — 감사 항목(participation_cap_applied)의 입력이 여기서 생긴다.
    # 관측 전용: entry_meta(→ ENTRY_SNAPSHOT.feature_snapshot)·deny features 두 sink 로만 흐르고
    # 액션·수량·가격·리스크 판정에는 들어가지 않는다. 사이징 조정(유리체결 리스케일·allocator·
    # loose 1차)이 모두 끝난 **최종 수량** 기준이다.
    _liquidity_meta: dict[str, object] = {
        **_entry_meta["liquidity"],
        "participation_pct": sizing.participation_pct,
        "capped_by": sizing.capped_by,
        "max_participation_pct": rt.sizer.params.max_participation_pct,
    }
    if sizing.sizable:
        risk = rt.risk_engine.evaluate(
            RiskContext(
                symbol=symbol,
                proposed_price=entry_px,
                proposed_stop_loss=sizing.stop_loss,
                proposed_qty=sizing.qty,
                current_spread_pct=_spread_pct(snapshot),
                volume_ratio=raw_rvol,
                candidate_risk_flags=candidate.risk_flags,
                rsi_14=_entry_rsi,     # I5: 진입 RSI 배선 — RSI_OVERBOUGHT soft_code 기록(측정·관측)
                is_mtf_aligned=None,   # MTF 신호 미배선 — 부재는 페널티 아님(honest-absent)
                sector_score=None,     # sector feed 미배선 — 동일 취지
                style=candidate.style,  # P0-4: sleeve 축 — 비시나리오 stop-width 진단용(EB-0 hard 면제)
                # T-3: candidate persisted scenario_target(재계산 금지·결정론) → _chk_min_rr sleeve R:R.
                # target 부재(트레일 모드)면 게이트 면제(rr_too_low fail-open).
                proposed_target=candidate.scenario_target,
                strategy_id=_entry_strategy_id,  # 공존 B: dedup 복합키 축(이 setup 의 전략)
                scenario_backed=True,  # EB-0: order-path 진입 = 시나리오 권위 → STOP_TOO_WIDE hard 면제
                # loose는 1차 주문과 동시에 2·3차를 약정한 계획이다. stop-width/유동성은 1차 입력을,
                # gross/heat는 shadow와 같은 전체 TranchePlan 합계를 검사한다.
                committed_notional_krw=(
                    _loose_plan.total_notional_krw() if _loose_plan is not None else None
                ),
                committed_risk_krw=(
                    _loose_plan.total_risk_krw() if _loose_plan is not None else None
                ),
            ),
            PortfolioState(
                kill_switch_active=kill_switch_active,
                daily_pnl_pct=daily_pnl_pct,
                # open positions + in-flight commitments (working orders + open-buy intents),
                # GROWN within the tick by the caller as each BUY is submitted — so the
                # dedup·gross hard blocks bound same-tick multi-candidate entries, not just
                # across ticks.
                open_symbols=open_symbols,
                # 공존 B: (symbol, strategy) dedup 복합키 축(caller 가 same-tick 진입마다 GROW).
                open_setup_keys=open_setup_keys,
                account_equity=account_equity,
                data_quality_status=data_quality_status,
                # RG-M2: 이미 커밋된 gross(managed + open BUYs, caller가 same-tick BUY마다 GROW). RiskEngine이
                # 여기에 proposed notional을 더해 max_gross_exposure_pct와 비교 → 누적 과노출 hard-block.
                gross_exposure_krw=gross_exposure_krw,
                # R2-b: 이미 커밋된 포트폴리오 총 open-risk(Σ managed qty_open*per_share_risk, caller 집계).
                # RiskEngine 이 이번 제안의 리스크((entry-stop)*qty)를 더해 portfolio_heat_limit_pct 와 비교.
                open_risk_krw=open_risk_krw,
                # C8 점화 preflight: 라이브 equity 소싱 실패 + 양수 fallback이면 분모 신뢰불가 →
                # EQUITY_SOURCE_STALE로 신규 진입 PAUSE(보유 관리 불변). caller가 equity_stale로 세움.
                equity_source_stale=equity_source_stale,
            ),
            rr_ratio=None,  # rr 산출 미배선 → rr_checked=False 기록만(P2: downsize 없음·차단 없음)
        )
    else:
        risk = RiskResult.passed((), rr_checked=False)

    decision = rt.decider.decide(
        run_id=runtime.run_id,
        trading_date=trading_date,
        symbol=symbol,
        activation=activation,
        trigger=trigger,
        risk=risk,
        sizing=sizing,
        entry_price=entry_px,
        limit_price=submit_limit,
        conviction=conviction,
        strategy_id=_entry_strategy_id,  # 공존 B: 위 _primary_pb(override-aware)에서 1회 파생 재사용
        # S0D-D1: 선제 손절 기준 레벨(진입 동결). 가드(2026-07-05 S02 검수 MAJOR-1): 레벨 >= entry 면
        # 미운반(None) — 사이저 폴백 게이트(risk_sizer structure>=entry -> tier ATR) 미러. 무가드면
        # stale 동결 레벨(예: 스캔시점 vwap > 진입가)이 anticipatory 3폴 즉발 오청산을 만든다.
        structure_lo=(_structure_stop if _structure_stop is not None
                      and _structure_stop < entry_px else None),
        # M-2/T-2 (alpha C2 · shadow-live 파리티): 진입 시점 daily ATR + candidate scenario_target 을 스탬프
        # → build_position 이 Position 으로 운반 → chandelier 트레일·target-앵커 TP1 이 live 도 실평가(shadow
        # ``_open`` 동형 소스·가드: atr = 사이저와 SAME _daily_atr·target = candidate persisted·finite>0 만).
        atr_at_entry=_finite_pos_or_none(_daily_atr),
        target_at_entry=_finite_pos_or_none(candidate.scenario_target),
        orb_low=_finite_pos_or_none(candidate.key_levels.orb_low),
        orb_high=_finite_pos_or_none(candidate.key_levels.orb_high),
        # W5-L1b: 결정 시점 board-routed 레짐(위 eval_row regime_state_used 와 동일 값·단일 산출) —
        # 저널 sink 가 feature_snapshot["market_regime"] 로 스탬프(cohort regime 축·shadow prov 동형).
        regime_state=_regime_used,
    )
    if _loose_decision.loose:
        decision = replace(
            decision,
            entry_meta=_entry_meta,
            plan_target_qty=_loose_plan_target_qty,
        )
    # DK-8: 외부 컨텍스트 counterfactual 스탬프. **decision 은 위에서 이미 확정됐고** 이 값은 관측
    # sink(저널 entry_meta·아래 deny 원장 features)로만 흐른다 — 액션·수량·가격·리스크 무영향.
    # 영속 대상 결정만 스탬프한다: ENTER 계열(저널 ENTRY_SNAPSHOT) + BLOCK/REJECT(deny 원장).
    # WATCH_TRIGGER/QUEUE_PULLBACK 은 대기 상태(영속 대상 아님) → 스탬프 생략.
    _persisted = decision.is_entering or decision.action in (
        EntryAction.BLOCK, EntryAction.REJECT,
    )
    _ectx_stamp = (
        _external_context_entry_stamp(runtime, symbol=symbol) if _persisted else None
    )
    # SH-9.2⑥ 이벤트 창 would-block(관측 전용·행동 변화 0). 외부 컨텍스트 스탬프와 **별 키**다:
    # 번들이 없어도(=external_context 스탬프 None) 창 사실은 남아야 측정의 대조군이 성립한다.
    _event_window_stamp = (
        _event_window_entry_stamp(runtime, now=_confirm_now) if _persisted else None
    )
    _observation_meta = {
        key: value
        for key, value in (
            ("external_context", _ectx_stamp),
            ("event_window", _event_window_stamp),
            # L1-3: 실제 적용된 유동성 상한(관측 전용) → ENTRY_SNAPSHOT feature_snapshot.
            ("liquidity", _liquidity_meta if _persisted else None),
            # STR-14: 최종배수 8축 분해 — "왜 이 크기로 들어갔나"의 사후 측정 입력. **평가행
            # (eval_row.entry_meta)이 아니라 결정 sink 에만** 각인한다: 평가행에 섞으면 shadow
            # 평가행(분해는 EntryEvalRow.context_mults 로 흐른다)과 파리티가 깨진다.
            ("size_multiplier", _size_mult_breakdown if _persisted else None),
        )
        if value is not None
    }
    if _observation_meta and decision.is_entering:
        decision = replace(
            decision,
            entry_meta={**(decision.entry_meta or {}), **_observation_meta},
        )
    if risk.allowed:
        rt.risk_tracker.record(symbol, risk.risk_score, trading_date)

    # W5-L2: armed-but-denied 진입 원장 — would_trigger(=여기 도달=arm) 후보의 BLOCK/REJECT 를 durable
    # 영속(검열 사각 해소). WATCH_TRIGGER/QUEUE_PULLBACK 은 deny 아님(대기 상태) → 기록 제외. situation 은
    # 위 _entry_spec(resolve_strategy SSOT) 재사용. fail-soft(DenyLedger.record 가 예외 삼킴·진입 무차단).
    if rt.deny_ledger is not None and decision.action in (EntryAction.BLOCK, EntryAction.REJECT):
        rt.deny_ledger.record(
            build_deny_record(
                symbol=symbol, trading_date=trading_date, source="order",
                action=decision.action.value, reason=decision.reason,
                hard_block=decision.hard_block, playbook=_primary_pb,
                situation=(_entry_spec.situation if _entry_spec is not None else None),
                would_trigger=True,
                features={
                    "risk_score": decision.risk_score,
                    "activation_state": decision.activation_state,
                    "conviction_grade": decision.conviction_grade,
                    "regime_state": _regime_used,
                    # STR-14: 거절 행에도 최종배수 분해(진입 저널과 같은 구획 이름).
                    "size_multiplier": _size_mult_breakdown,
                    "loose_entry": _entry_meta["loose_entry"],
                    # DK-8: 거절 결정에도 같은 counterfactual 스탬프(None 이면 build_deny_record 가 드롭
                    # — 없는 사실을 빈 dict 로 채우지 않는다).
                    "external_context": _ectx_stamp,
                    # SH-9.2⑥ 이벤트 창 would-block — 같은 드롭 규약(관측 전용).
                    "event_window": _event_window_stamp,
                    # L1-3: 유동성 분모 계보 + 실제 적용된 상한(거부 행에도 남겨야 "참여율 때문에
                    # 못 샀다"가 원장에서 읽힌다 — 진입 저널과 같은 구획 이름).
                    "liquidity": _liquidity_meta,
                },
            )
        )

    if not decision.is_entering:
        return eval_row, EntrySubmissionRow(
            symbol=symbol, submitted=False,
            action=decision.action.value, reason=decision.reason,
        )

    # R1(flow/13 §R): strategy_id 없는 진입 거부 — shadow `_open`(shadow_lifecycle.py
    # shadow_entry_reject_no_strategy)와 동형 미러. strategy_id 부재 포지션은 anticipatory·
    # 전략별 manage 어느 청산 정책도 받지 못해 좀비화(스톱 미도달 시 무한 보유·gross/heat 노출 영구
    # 점유). 현재 writer/schema/registry 게이팅으로 실전 도달 불가하나, 라이브 점화 전 defense-in-depth
    # 집행(RiskEngine·kill_switch·decider 무접촉 — 제출 직전 게이트 1블록).
    if decision.strategy_id is None:
        log.warning(
            "entry_reject_no_strategy",
            extra={
                "symbol": symbol,
                "playbooks": list(candidate.allowed_playbooks or ()),
            },
        )
        return eval_row, EntrySubmissionRow(
            symbol=symbol, submitted=False,
            action=decision.action.value, reason="no_registered_strategy",
        )

    # S5-4 entry ledger (fire-after-save): commit the queue fire marker BEFORE the BUY. newly_fired=
    # False → skip (re-fire block / 원장 오류). None/unmapped → True (기존 거동·결정불변).
    if fire_gate is not None and not fire_gate(symbol, _primary_pb, LEG1):
        return eval_row, EntrySubmissionRow(
            symbol=symbol, submitted=False, action="no_submit",
            reason="scenario_refire_blocked",
        )
    # ENTER_NOW / ENTER_SMALL -> ONE market BUY; ENTER_LIMIT_PULLBACK -> ONE resting LIMIT BUY.
    # _submit_entry_buy derives the order type from decision.action (single submit path).
    sub = _submit_entry_buy(runtime, rt, decision, ledger, alert=alert)
    if sub.submitted and _loose_ladder_trigger is not None:
        _ladder_key = make_position_key(symbol, _loose_ladder_trigger.strategy_id)
        ledger.ladder_triggers[_ladder_key] = _loose_ladder_trigger
    return eval_row, sub


def _submit_entry_buy(
    runtime: LiveRuntime,
    rt: OrderRuntime,
    decision: EntryDecision,
    ledger: LoopLedger,
    *,
    alert: Callable[[str], None] | None = None,
) -> EntrySubmissionRow:
    """Register, submit, and ack ONE entry BUY for an ENTER decision — MARKET or resting LIMIT.

    Order type is derived from the decision: ENTER_LIMIT_PULLBACK (L2) → a resting LIMIT at
    ``decision.limit_price`` (the pullback target); ENTER_NOW / ENTER_SMALL → a MARKET buy. The
    sequence and the load-bearing Fix-D ordering are IDENTICAL for both (single source — no drift
    between the two paths), so only ``order_type`` / ``limit_price`` differ at register + submit.

    Sequence: OSM register (CREATED) -> submit (PENDING_SUBMIT) -> sidecar register_intent
    (carries the EntryDecision for deferred Position construction) -> order_client.submit_buy ->
    on ack: OSM acknowledge (ACKNOWLEDGED) + sidecar attach_ack (ODNO / org_no for
    cancel/replace). The fill itself lands LATER via reconcile (deferred-fill); the build is
    order-type-agnostic (_build_position_on_fill), arming the synthetic stop at
    ``decision.stop_loss`` — which the decider guaranteed is BELOW ``decision.limit_price`` for a
    LIMIT (entry_price == limit_price → the stop-not-below-entry guard), so a limit fill at/below
    that price can never arm a stop above the fill (CRITICAL-1: no naked).

    Submit-failure contract (MAJOR-2): a KisApiError does NOT prove the order was rejected —
    KIS may have accepted it. We mark the OSM order UNKNOWN (BLOCKING: freezes new entries on
    the symbol) and let the reconcile sweep resolve it against broker truth; we never assume
    "still flat", which would risk a naked, unmanaged position.

    KisAuthError is caught HERE too (deep-review #5): it is NOT a KisApiError subclass, so a
    token-expiry force-refresh that FAILS inside the submit transport (transport.py force=True ->
    auth._issue raise) would otherwise escape this guard, propagate past order_tick (no try there
    after the AUTH PROBE), and CRASH the live loop — bypassing the graceful UNKNOWN + reconcile
    flow even though durable state (OSM/sidecar/open_buys) is already written. Folding it into the
    SAME contract is fails-SAFE: a token-expiry reject is a gateway PRE-acceptance auth refusal
    (the broker never processed the order -> no double-fill), and the force-refresh already failed
    so there was no re-POST (no naked). The AUTH PROBE (order_tick, BEFORE any durable write)
    keeps its own fail-loud propagate — only the post-write submit boundary is made graceful.
    """
    symbol = decision.symbol
    qty = decision.qty
    # MARKET vs resting LIMIT is a pure function of the decision's action (the decider only emits
    # ENTER_LIMIT_PULLBACK with a limit_price set, and only for a PULLBACK_LIMIT trigger).
    is_limit = decision.action is EntryAction.ENTER_LIMIT_PULLBACK
    order_type = OrderType.LIMIT if is_limit else OrderType.MARKET
    limit_price = decision.limit_price if is_limit else None
    # Local OSM order_id (NOT the KIS ODNO — that arrives in the ack). run_id + symbol + a submit
    # timestamp + a random nonce: the nonce removes any dependence on ISO-second resolution, so two
    # submits for one symbol in the same second can never collide into an OSM duplicate-id raise
    # (Risk Reviewer MINOR-2). The OSM still rejects a true duplicate id (wiring bug) loudly.
    order_id = f"{runtime.run_id}:{symbol}:{utc_now_iso()}:{secrets.token_hex(2)}"

    rt.observe.osm.register(
        order_id=order_id, run_id=runtime.run_id, symbol=symbol,
        side=Side.BUY, order_type=order_type, order_qty=qty, limit_price=limit_price,
    )
    rt.observe.osm.submit(order_id)
    created = utc_now_iso()
    # 공존 B: open_buys·sidecar 소유 복합키 = (symbol, strategy_id). strategy_id 는 진입 게이트
    # (entry_reject_no_strategy)가 non-None 보장이나 방어적 bare-symbol 폴백(``_identity_key`` 동형).
    _ob_key = (
        make_position_key(symbol, decision.strategy_id)
        if decision.strategy_id is not None
        else symbol
    )
    rt.sidecar.register_intent(
        order_id=order_id, symbol=symbol, side=Side.BUY,
        qty_at_submit=0,  # fresh entry: no pre-existing bot qty (duplicate-guarded upstream)
        created_at_utc=created, decision=decision,
        position_key=_ob_key,  # 공존 B: 소유 setup 복합키(SELL exit·재시작 귀속의 sidecar 축)
    )
    # Durable open-BUY intent (Fix D): recorded BEFORE the broker call so even a submit that RAISES
    # (UNKNOWN — KIS may still have filled it) leaves the intended stop on record. Persisted at this
    # tick's end (run_order_loop save); a crash before the fill is built into a Position lets boot
    # re-adopt the held shares with this stop instead of HALTing. ODNO attached on ack below.
    # RG-M2: record the COMMIT price (the price this BUY fills at — limit for LIMIT, entry for
    # MARKET) so the portfolio gross-exposure aggregate has a deterministic notional for this
    # in-flight/resting BUY regardless of whether a live snapshot is available later (a resting
    # LIMIT can drop out of the candidate scan -> no snapshot -> would otherwise be priced off the
    # stop FLOOR and UNDER-count gross). Both branches are finite > 0 (EntryDecision invariants:
    # stop < entry; LIMIT requires limit_price).
    commit_price = decision.limit_price if is_limit else decision.entry_price
    # open_buys 키 = 위에서 산출한 (symbol, strategy_id) 복합키(_ob_key·sidecar 와 동일 스킴). broker_no
    # 갱신·prune 도 이 키로.
    ledger.open_buys[_ob_key] = OpenBuyIntent(
        order_id=order_id, symbol=symbol, qty=qty, stop_loss=decision.stop_loss,
        run_id=runtime.run_id, created_at_utc=created, broker_order_no=None,
        commit_price=commit_price,
        strategy_id=decision.strategy_id,  # P4: crash-window rebuild 전략 라벨 보존(S2-2)
        structure_lo=decision.structure_lo,  # S0D-D1: 선제 손절 레벨 운반(fill 시 Position 으로)
        orb_low=decision.orb_low,
        orb_high=decision.orb_high,
    )

    try:
        ack = rt.order_client.submit_buy(symbol, qty, order_type=order_type, limit_price=limit_price)
    except (KisApiError, KisAuthError) as exc:
        rt.observe.osm.mark_unknown(order_id, detail=f"submit_buy raised: {exc}")
        log.critical(
            "entry_submit_failed",
            extra={"symbol": symbol, "order_id": order_id, "qty": qty},
        )
        if alert is not None:
            alert(
                f"submit_buy {symbol} qty={qty} raised ({exc}); OSM marked UNKNOWN + "
                f"BLOCKING — reconcile owns its fate (never assumed flat)"
            )
        return EntrySubmissionRow(
            symbol=symbol, submitted=False, action="submit_error",
            reason=str(exc), qty=qty, osm_order_id=order_id,
        )

    rt.observe.osm.acknowledge(order_id)
    rt.sidecar.attach_ack(
        order_id, broker_order_no=ack.order_id, org_no=ack.org_no, ord_time=ack.ord_time,
    )
    ledger.open_buys[_ob_key] = replace(ledger.open_buys[_ob_key], broker_order_no=ack.order_id)
    log.info(
        "entry_submitted",
        extra={"symbol": symbol, "qty": qty, "order_id": order_id, "odno": ack.order_id},
    )
    return EntrySubmissionRow(
        symbol=symbol, submitted=True, action=decision.action.value,
        reason="submitted", qty=qty, osm_order_id=order_id, broker_order_no=ack.order_id,
    )


def _submit_pyramid_add(
    runtime: LiveRuntime,
    rt: OrderRuntime,
    intent: PyramidAddIntent,
    *,
    alert: Callable[[str], None] | None = None,
) -> PyramidAddSubmissionRow:
    """M-4 피라미딩 추가 leg 로 ONE MARKET BUY 를 브로커에 제출한다.

    ACK는 수리만 증명한다. 포지션 grow는 후속 SYNC의 balance delta가 실제 체결 수량을 증명한 뒤
    ``_reconcile_scale_in_markers``가 브로커 평단으로 적용한다.

    ⚠️ **paper reconciler 제약(브로커 reconcile ★최난관)**: paper 브로커 뷰는 POSITION-LEVEL 이라 scale-in
    add BUY 를 OSM 에 등록하면 다음 폴에서 whole-holding(원 포지션 + add)이 이 order(order_qty=add_qty)에
    귀속돼 ``QTY_OVER_ORDER`` diverge → mark_unknown → naked surplus 로 잘못 표면화된다(실측·reconciler
    :226). 진입 BUY 의 deferred-fill(OSM record_fill→_build_position_on_fill) 경로는 order-level 체결
    분리가 필요한데 paper 엔 그 데이터가 없다. 따라서 add BUY 는 OSM/reconcile 에 등록하지 않고 직접
    ``order_client.submit_buy`` 로 제출하며 OSM에는 등록하지 않는다. 대신 broker balance의 수량·평단
    변화를 durable marker와 대조해 부분/전량 체결만 grow한다. 크래시 후에도 boot이 같은 marker/balance
    대조로 회복하며, 모호한 초과수량은 추정하지 않고 차단 상태로 남긴다.

    Submit-failure: KisApiError/KisAuthError → submitted False("submit_error")·포지션 무변·마커 유지.
    OSM 미등록이라 UNKNOWN
    잔여 order 없음(그 자체가 reconciler trap 회피의 귀결).
    """
    symbol = intent.symbol
    qty = intent.add_qty
    try:
        ack = rt.order_client.submit_buy(symbol, qty, order_type=OrderType.MARKET, limit_price=None)
    except (KisApiError, KisAuthError) as exc:
        log.critical(
            "pyramid_add_submit_failed",
            extra={"symbol": symbol, "qty": qty},
        )
        if alert is not None:
            alert(
                f"pyramid add BUY {symbol} qty={qty} raised ({exc}); position NOT grown (no phantom "
                f"stop on unheld shares) — the add is skipped this tick, re-proposed on the next "
                f"new-high tick if still armed"
            )
        return PyramidAddSubmissionRow(
            symbol=symbol, submitted=False, action="submit_error", reason=str(exc), qty=qty,
        )
    log.info(
        "pyramid_add_submitted",
        extra={"symbol": symbol, "qty": qty, "odno": ack.order_id},
    )
    return PyramidAddSubmissionRow(
        symbol=symbol, submitted=True, action="add",
        reason="submitted", qty=qty, broker_order_no=ack.order_id, org_no=ack.org_no,
    )


@dataclass
class EntryPhaseResult:
    """order_tick ENTRY phase(G/H) 산출 — REPORT 조립이 읽는 필드(flow/08 분해 step1)."""

    gate_decisions: dict[str, GateDecision]
    entry_evals: dict[str, EntryEvalRow]
    submissions: dict[str, EntrySubmissionRow]
    gross: GrossExposure
    gross_exposure_pct: float


@dataclass
class AssessPhaseResult:
    """order_tick ASSESS phase(MTM·daily-loss·drawdown·kill-vs-resting·holiday) 산출(flow/08 분해 step2).

    session_open은 holiday 확정 시 False로 재할당되므로 입력이자 출력(ENTRY/REPORT가 읽음).
    """

    mtm_unrealized: float
    mtm_daily_pnl_pct: float
    daily_loss_breached: bool
    # 누적 DD 가 한계 도달(cumulative_drawdown_pct >= limit). STR-5 이후 이 플래그는 **경고·관측
    # 전용**이다: auto-kill 트리거도(일손실 단일) 진입/ADD/leg 게이트도 이 값을 읽지 않는다. 감쇠는
    # 사이저 dd 곱수, 기록은 회고 의제 원장(rt.review_agenda)이 맡는다.
    dd_breached: bool
    equity_stale: bool
    cumulative_drawdown_pct: float
    #: 위 값이 **실측**인가. False = 미상(equity 미신뢰·peak 부재)이고 그때 위 값은 차단기용 inert 0.0
    #: 이다 — 사이징 dd 곱수에는 None 을 넘겨 중립으로 둔다(미상을 "고점"으로 굳히지 않는다).
    cumulative_drawdown_measurable: bool
    holiday_closed: bool
    session_open: bool
    #: STR-15 §8 시세 stale 단계. ENTRY 게이트(data_quality)·피라미딩/사다리 게이트가 소비한다.
    #: 청산은 어떤 단계에서도 막지 않는다(``StaleStage.blocks_exit`` 는 항상 False).
    stale_stage: StaleStage = StaleStage.FRESH


@dataclass
class ProtectPhaseResult:
    """order_tick PROTECT phase(F manage+execute·escalation·prune) 산출 — REPORT가 읽는 필드(flow/08 분해 step3).

    managed(in-place)·ledger 변형은 동일 참조로 지속하므로 반환 불필요. manage_evals/exit_submissions만 REPORT가 읽음.
    """

    manage_evals: dict[str, ManageEvalRow]
    exit_submissions: dict[str, ExitSubmissionRow]
    # M-4 피라미딩: 이 틱 manage() 가 ADD 를 낸 심볼들의 캡처된 intent(symbol -> intent). ADD 페이즈가
    # ASSESS 뒤 게이트 적용해 제출한다(PROTECT 는 캡처만·포지션 무변형).
    pyramid_adds: dict[str, PyramidAddIntent] = field(default_factory=dict)


@dataclass
class SyncPhaseResult:
    """order_tick SYNC phase(auth·balance·ownership·snapshot·reconcile·D'·D''·naked) 산출(flow/08 분해 step4).

    managed/ledger in-place 변형(D' build·D'' apply·prune intents)은 동일 참조로 지속. 16 필드를 order_tick에 재주입.
    account_equity는 live_equity 소싱 시 재할당되므로 입력이자 출력.
    """

    holdings: tuple[Holding, ...]
    held_qty: dict[str, int]
    account_equity: float
    live_equity: float | None
    live_cash: AccountCash | None
    external: frozenset[str]
    ownership: OwnershipReport
    snapshots: dict[str, PriceSnapshot | None]
    findings: tuple[ReconcileFinding, ...]
    fill_rows: tuple[FillBuildRow, ...]
    exit_fills: tuple[ExitFillRow, ...]
    working_order_symbols: frozenset[str]
    working_sell_symbols: frozenset[str]
    working_buy_symbols: frozenset[str]
    naked_findings: tuple[NakedFindingRow, ...]
    blocked: frozenset[str]


def _tick_sync(
    runtime: LiveRuntime,
    rt: OrderRuntime,
    *,
    progress: Callable[[], None] | None = None,
    managed: dict[str, Position],
    ledger: LoopLedger,
    boot_blocked: Iterable[str],
    quarantined: Iterable[str],
    protective_blocked: Iterable[str],
    candidate_symbols: list[str],
    expired_symbols: frozenset[str],
    scheduler: ObserveScheduler | None,
    now_mono: float | None,
    account_equity: float,
    alert: Callable[[str], None] | None,
    trading_date: str,
    journal: TradeJournalSink | None = None,
    now: datetime | None = None,
) -> SyncPhaseResult:
    """SYNC phase (order_tick daily-reset·A auth·B balance·C ownership·E snapshot/poll·D reconcile·
    D' build/grow fill·D'' apply exit·working-sets·naked·prune intents) — verbatim 추출(flow/08
    분해 step4·byte-identity). managed/ledger 동일 참조로 변형 지속. fail-loud(auth/balance 예외 전파).

    ``journal`` (flow/10): D'/D'' 확정 후 TradeEvent(FILL/ENTRY_SNAPSHOT/exit-FILL/TRADE_CLOSED)를
    가산 emit(주문/체결/realized/포지션 경로 무변경·fail-soft). None = standalone/테스트(무emit).
    """
    # DAILY P&L RESET (durable daily-loss gate): the realized P&L is keyed by trading date. A new
    # trading day (the date rolled over mid-run, OR boot restored yesterday's figure) resets it to
    # 0 so the daily-loss limit is genuinely DAILY, not cumulative-since-boot. Within the same day
    # a restart restores it (run_order_loop seeds the ledger from the durable store).
    if ledger.realized_pnl_date != trading_date:
        ledger.realized_pnl_krw = 0.0
        ledger.realized_pnl_date = trading_date

    # A. AUTH PROBE — fail-fast before any balance/quote logic (shared token issuance).
    runtime.token_manager.token()

    # B. BALANCE POLL — propagates BalanceParseError (no silent 0 cost basis) / KisApiError. The
    #    SAME envelope yields the total account equity (output2.tot_evlu_amt). Source it LIVE so the
    #    daily-loss MTM gate + the sizer track the real account; fall back to the injected value when
    #    the summary is absent (tests). Live equity + durable date-keyed realized P&L close MAJOR-2.
    #    A4: the SAME envelope also yields the cash/deposit view (AccountCash) — sourced + observed
    #    (OrderTickReport) as the cash-accounting foundation; it does NOT gate sizing yet (the
    #    capital-pool buying-power cap is the watchlist/scale-in design's job, gated on ord_psbl_cash).
    holdings_list, live_equity, live_cash = rt.observe.client.get_balance_and_equity()
    holdings = tuple(holdings_list)
    if live_equity is not None:
        account_equity = live_equity
    # R3-s2 L1: freeze the day's daily-loss DENOMINATOR anchor at the FIRST positive equity this
    # trading day (tot_evlu_amt when sourced, else the injected fallback). Once frozen the intraday
    # re-sourced equity no longer moves the daily-loss %; a new trading day (date mismatch) re-freezes.
    # This unifies the divergence with the shadow book (which freezes eq_now at its first gate eval).
    # Durable via the per-tick save so a same-day restart keeps the same denominator.
    # v3-safety F2(2026-07-06): isfinite 요구 — inf 주입 앵커가 durable persist→재시작 fail-loud brick
    # 이 되는 운영 함정 차단(equity_trusted 미러). F1: 앵커 provenance 1비트 — injected fallback 으로
    # 동결된 앵커(첫 틱 live 소싱 실패)는 당일 첫 성공 live 소싱에서 1회 재동결(무음 오염 치유·
    # live 로 동결된 앵커는 장중 불변 = 스펙 의미론 유지).
    if account_equity > 0 and math.isfinite(account_equity):
        if ledger.session_anchor_date != trading_date:
            ledger.session_anchor_equity_krw = account_equity
            ledger.session_anchor_date = trading_date
            ledger.session_anchor_live = live_equity is not None
        elif not ledger.session_anchor_live and live_equity is not None:
            ledger.session_anchor_equity_krw = live_equity
            ledger.session_anchor_live = True
    held_qty = {h.symbol: h.qty for h in holdings}

    # Scale-in ACK is not fill truth. Fold pyramid/ladder shares into managed state only after this
    # tick's broker balance proves a positive attributable delta; unresolved markers remain durable.
    _reconcile_scale_in_markers(managed, ledger, holdings, client=rt.observe.client)

    # C. OWNERSHIP — bot-owned = the symbols we manage OR have an order on OR boot froze as a
    #    clamp/surplus survivor. A BUY awaiting its fill is not yet a managed Position but IS ours;
    #    without counting OSM order symbols its holding would misclassify EXTERNAL, the broker-view
    #    would subtract it as someone else's, and the reconcile sweep could never see the fill — a
    #    deferred-fill DEADLOCK. **boot_blocked (clamp/surplus survivors) are likewise bot-owned**:
    #    a position partially sold during a crash is re-read as a held symbol that is NOT in
    #    `managed` (re-protection is deferred); without this union it would classify EXTERNAL and
    #    the naked detector would SUPPRESS it (external is never naked) — silently abandoning real
    #    bot inventory with no synthetic stop (Risk Reviewer MAJOR-1). Counting it bot-owned makes
    #    `_detect_naked` surface it LOUDLY (CRITICAL alert + blocked) instead. The boot-declared
    #    quarantine set is unioned into external so a declared-external symbol stays quarantined.
    #    Durable OPEN-BUY INTENTS are bot-owned too (Codex CRITICAL-1): a BUY submitted then lost
    #    to a crash leaves a fresh-restart OSM with NO record of it, but the durable intent survives
    #    in ledger.open_buys. If its fill lands in the balance AFTER reboot, counting open_buys here
    #    keeps it bot-owned so _detect_naked surfaces it LOUDLY instead of misclassifying EXTERNAL
    #    (which would silently abandon it with no synthetic stop across the crash window).
    orders = rt.observe.osm.all_orders()
    # managed·ledger.open_buys 는 복합키이나 broker holdings/ownership 은 symbol 축이라 symbol 로 환원
    # (오늘 1:1). open_buy_syms 는 mandatory_watch·gross 집계에서도 symbol 로 재사용.
    managed_syms = frozenset(p.symbol for p in managed.values())
    open_buy_syms = frozenset(intent.symbol for intent in ledger.open_buys.values())
    bot_owned = (
        managed_syms
        | frozenset(r.symbol for r in orders)
        | frozenset(s for s in boot_blocked if s and s.strip())
        | open_buy_syms
    )
    ownership = classify_holdings(holdings, bot_owned)
    external = ownership.external_symbols | frozenset(
        s for s in quarantined if s and s.strip()
    )

    # E. SNAPSHOTS — built BEFORE reconcile because the exit-view needs a SELL fill PRICE. managed
    #    + held + candidate + open-BUY intents (dedup, stable). A D'-built position's symbol is in
    #    `held` (a filled BUY shows in the balance), so building here still covers it. open_buys are
    #    included so a resting LIMIT / in-flight BUY that has dropped out of the candidate scan still
    #    gets a live price — its RG-M2 gross contribution is then market-priced, not floored off the
    #    stop (a legacy intent without a durable commit_price would otherwise UNDER-count the gross
    #    cap; Codex /codex-safety + deep-review MAJOR). None = transient gap.
    # P2-2 ADAPTIVE POLL BUDGET. managed / held / open-BUY symbols are the MANDATORY watch — ALWAYS
    # polled (synthetic-stop price, gross-exposure mark, exit-fill price, resting-LIMIT monitor) and
    # NEVER charged to the candidate budget (invariant #1: a saturated candidate set must never starve
    # a protective poll; held is force-polled here, NOT fed to select_due whose `held` arg is itself
    # budget-clipped). Only the CANDIDATE portion is budget-limited by the scheduler; with NO scheduler
    # (tests / uniform) every candidate is polled (back-compat — order_tick's contract is unchanged).
    # Each poll keeps FULL depth (with_depth=True → 2 KIS calls/snapshot) so spread_ok / the RiskEngine
    # spread are never degraded — the budget counts SNAPSHOTS (CANDIDATE_SNAPSHOTS_PER_TICK), not
    # calls (invariant #4). An UNPOLLED candidate simply has no snapshot this tick → the entry loop (H)
    # skips it (it is re-polled on a later tick per its tier cadence); the gate is still evaluated for
    # ALL candidates below (cheap, no fetch) so blocks surface even for unpolled ones.
    mandatory_watch = list(
        dict.fromkeys(
            list(managed_syms) + [h.symbol for h in holdings] + list(open_buy_syms)
        )
    )
    if scheduler is not None and now_mono is not None:
        mandatory_set = set(mandatory_watch)
        # Prune the scheduler to the live NON-EXPIRED candidate set so a dropped/expired symbol's stale
        # tier is forgotten (mirrors observe). Schedulable = non-expired candidates NOT already force-
        # polled (mandatory) — so the budget buys only genuinely-new candidate snapshots (invariant #3:
        # an expired scan cannot enter, so it must not spend a slot). held=() → whole budget to
        # candidates; the mandatory set is unioned back in unconditionally below (invariant #1).
        non_expired_candidates = [s for s in candidate_symbols if s not in expired_symbols]
        scheduler.prune(non_expired_candidates)
        budgetable = [s for s in non_expired_candidates if s not in mandatory_set]
        poll_set: frozenset[str] | None = frozenset(
            scheduler.select_due(now_mono, budgetable, held=())
        )
    else:
        poll_set = None  # uniform / back-compat: poll every candidate
    candidate_watch = (
        candidate_symbols if poll_set is None
        else [s for s in candidate_symbols if s in poll_set]
    )
    watch = list(dict.fromkeys(mandatory_watch + candidate_watch))
    snapshots: dict[str, PriceSnapshot | None] = {}
    for s in watch:
        snapshots[s] = rt.observe.feed.get_snapshot(s)
        if progress is not None:  # F-6: 순차 폴이 틱의 지배 구간 — 진행 심장(스로틀·fail-soft)
            progress()

    # D. RECONCILE — exit_context now SOURCED (S6): for each working SELL, the sidecar's
    #    qty_at_submit + a fill_price taken from THIS tick's snapshot (output2 sourcing deferred).
    #    A None price (transient gap) flows through as PRICE_UNAVAILABLE -> the reconciler DIVERGES
    #    (fail-closed halt on that order) rather than fabricating a sell price (CRITICAL #2). A
    #    working SELL with no sidecar raises in exit_context — a fail-loud wiring tripwire.
    exit_contexts: dict[str, ExitContext] = {}
    for o in orders:
        if o.side is Side.SELL and not o.is_terminal and o.state is not OrderState.CREATED:
            snap = snapshots.get(o.symbol)
            price = snap.price if snap is not None and snap.has_finite_price() else None
            exit_contexts[o.order_id] = rt.sidecar.exit_context(o.order_id, fill_price=price)
    views = build_paper_broker_views(orders, holdings, external, exit_context=exit_contexts)
    findings = rt.observe.reconciler.reconcile_all(views)

    # D'. BUILD/GROW POSITIONS ON ENTRY FILL (C3 S6b) — a BUY with ANY filled shares becomes a
    #     managed Position on its FIRST share (synthetic stop armed by F this tick — closing the
    #     partial-fill naked window to one tick) and GROWS as later partials land on the same order.
    fill_rows = _build_position_on_fill(
        rt, managed, ledger, trading_date=trading_date, alert=alert
    )

    # flow/10: capture the pre-exit position snapshot (frozen dataclasses — cheap dict copy) BEFORE
    # D'' pops closed positions, so the TRADE_CLOSED ClosedOutcome can read the just-closed position's
    # entry_price / current_stop / high_water / per_share_risk. Keeps _apply_exit_fills byte-identical.
    # journal sink 은 symbol-keyed row(fill_rows/exit_fills)로 managed/pre_exit 를 조회하므로 복합키
    # managed 를 symbol-keyed 뷰로 넘긴다(오늘 1:1·sink 무접촉·byte-identical).
    pre_exit_positions = (
        {p.symbol: p for p in managed.values()} if journal is not None else {}
    )

    # D''. APPLY EXIT FILLS — a SELL the sweep just filled reduces/closes its managed Position
    #      (deferred-fill mirror): full fill realizes P&L + pops; a partial reduces qty_open.
    exit_fills = _apply_exit_fills(rt, managed, ledger, alert=alert)

    # flow/10 SINK (가산·fail-soft): D'/D'' 확정 후 TradeEvent emit. 주문/체결/realized/포지션 경로
    # 무변경(이미 산출된 행 + 변형된 managed/osm/sidecar READ-only). emit 실패가 틱을 죽이지 않게 격리.
    if journal is not None and now is not None:
        try:
            journal.observe_sync(
                rt, {p.symbol: p for p in managed.values()},
                fill_rows, exit_fills, pre_exit_positions, now,
            )
        except Exception as exc:  # sink 는 주문 경로를 보호한다(emit 실패 ≠ 틱 중단)
            log.warning("trade_journal_sync_failed", extra={"error": repr(exc)})

    # Working-order sets (re-read AFTER reconcile/D'/D''): a symbol mid-entry or mid-exit is owned
    # and tracked — never naked, never double-ordered. managed 는 복합키라 symbol 집합으로 환원해
    # ``r.symbol in managed`` 류 심볼 대조를 유지(D'/D'' 이후 최신 관리 심볼).
    managed_symbols_now = frozenset(p.symbol for p in managed.values())
    post_orders = rt.observe.osm.all_orders()
    working_order_symbols = frozenset(r.symbol for r in post_orders if not r.is_terminal)
    working_sell_symbols = frozenset(
        r.symbol for r in post_orders if r.side is Side.SELL and not r.is_terminal
    )
    # Fate-unresolved orders (UNKNOWN / FAILED_SAFE_MODE): non-terminal, so in working_order_symbols,
    # but they do NOT legitimately account for held shares (an UNKNOWN BUY can neither grow its
    # Position nor be cancelled). A working order must NOT excuse held shares (no-position OR managed-
    # surplus) when it is one of these (Codex safety) — passed to _detect_naked to override exemptions.
    unresolved_symbols = frozenset(
        r.symbol for r in post_orders
        if r.state in (OrderState.UNKNOWN, OrderState.FAILED_SAFE_MODE)
    )
    # A still-FILLABLE entry BUY (C3 S6b): its protective exits are GATED (a SELL must not coexist
    # with a BUY that can still acquire more shares — paper-view fill accounting). Passed to
    # manage/stale so the synthetic stop is evaluated but its SELL is deferred until the BUY is done.
    # UNKNOWN / FAILED_SAFE_MODE BUYs are EXCLUDED (Codex safety CRITICAL): their fate never
    # self-resolves, so counting them here would defer a stop-breached position's protective SELL
    # FOREVER. An UNKNOWN BUY's held shares are surfaced as naked instead (``unresolved_buy_held``).
    working_buy_symbols = frozenset(
        r.symbol for r in post_orders
        if r.side is Side.BUY and not r.is_terminal
        and r.state not in (OrderState.UNKNOWN, OrderState.FAILED_SAFE_MODE)
    )
    # Scale-in orders intentionally bypass the paper OSM because its position-level broker view
    # cannot attribute their fills.  Their durable markers are nevertheless still-fillable BUYs.
    # Treat them as working so PROTECT never submits an opposite-side SELL concurrently, and block
    # the symbol explicitly until an ODNO-keyed fate source confirms terminal fill/cancel state.
    scale_in_unresolved = frozenset(
        marker.symbol
        for markers in (ledger.pyramid_add_markers, ledger.ladder_leg2_markers)
        for marker in markers.values()
    )
    working_buy_symbols = working_buy_symbols | scale_in_unresolved
    # A partially-filled entry BUY now BUILDS a managed Position on its first share (C3 S6b), so its
    # filled shares carry a synthetic stop and are NOT naked. This set therefore catches only the
    # residual gap: a partial BUY whose FIRST build was REJECTED (W2 — born past its stop) and so is
    # still held with NO managed Position. ``r.symbol not in managed`` excludes the built ones; the
    # "working order -> not naked" pass below must still NOT excuse these rejected filled shares.
    partial_entry_unbuilt = frozenset(
        r.symbol for r in post_orders
        if r.side is Side.BUY and not r.is_terminal and r.cum_filled_qty > 0
        and r.symbol not in managed_symbols_now
    )
    # A fate-unresolved entry BUY (UNKNOWN / FAILED_SAFE_MODE) that nonetheless HOLDS shares (the
    # broker may have filled it despite the submit error) but has NO managed Position (Codex safety
    # CRITICAL). The "working order -> not naked" pass would otherwise exempt it (UNKNOWN is
    # non-terminal), silently stranding real shares with no synthetic stop. Surface them naked.
    unresolved_buy_held = frozenset(
        r.symbol for r in post_orders
        if r.side is Side.BUY
        and r.state in (OrderState.UNKNOWN, OrderState.FAILED_SAFE_MODE)
        and r.symbol not in managed_symbols_now and held_qty.get(r.symbol, 0) > 0
    )

    # NAKED — held bot shares with no managed Position and no working order (synthetic-stop gap).
    #         Detect + CRITICAL alert + BLOCK new entries on the symbol; NO auto-flatten (operator).
    #         A working order does NOT excuse a build-rejected partial (``partial_entry_unbuilt``)
    #         NOR a fate-unresolved BUY holding shares (``unresolved_buy_held``) — both are real gaps.
    naked_findings = _detect_naked(
        holdings, external, managed, working_order_symbols,
        partial_entry_unbuilt | unresolved_buy_held, ledger,
        unresolved_symbols=unresolved_symbols,
        alert=alert,
    )
    naked_blocked = frozenset(r.symbol for r in naked_findings)
    blocked = union_blocked_symbols(
        rt.observe.reconciler.symbols_blocked(), protective_blocked, boot_blocked, naked_blocked,
        scale_in_unresolved,
    )
    if scale_in_unresolved and alert is not None:
        alert(
            "CRITICAL HALT: scale-in order fate is unresolved for "
            f"{sorted(scale_in_unresolved)}; ODNO-keyed fill/cancel confirmation is unavailable, "
            "so auto-grow and opposite-side protective SELL are blocked. Operator reconciliation "
            "is required."
        )

    # PRUNE open-BUY intents (Fix D + C3 S6b): an intent survives a crash while a BUY entry is
    # in-flight. Drop it once the order is TERMINAL — either with a built Position (symbol in managed;
    # the per-tick save persists the Position, so a restart re-adopts via re_adopt, not recovery) or
    # with nothing held (entry died unfilled). KEEP it while the BUY order is still working — even
    # after a Position is built on a PARTIAL fill (C3 S6b): the remainder is still in flight, so the
    # durable intent must survive a crash-window until the order completes. Boot drops a managed
    # symbol's surviving intent (recover only fires for held-but-unbuilt), so keeping it in-run does
    # not leak across restart. Also KEEP a terminal-but-shares-held intent (a W2-rejected fill that
    # boot must still recover as naked, never silently abandon).
    # ledger.open_buys 는 (symbol, strategy_id) 복합키. managed 존재는 symbol 집합으로, held_qty 는
    # intent.symbol 로 대조(둘 다 symbol 축·오늘 1:1). 삭제는 복합키(순회 키)로.
    order_terminal = {r.order_id: r.is_terminal for r in post_orders}
    for key, intent in list(ledger.open_buys.items()):
        order_done = order_terminal.get(intent.order_id, False)
        if order_done and (
            intent.symbol in managed_symbols_now or held_qty.get(intent.symbol, 0) == 0
        ):
            del ledger.open_buys[key]

    return SyncPhaseResult(
        holdings=holdings,
        held_qty=held_qty,
        account_equity=account_equity,
        live_equity=live_equity,
        live_cash=live_cash,
        external=external,
        ownership=ownership,
        snapshots=snapshots,
        findings=findings,
        fill_rows=fill_rows,
        exit_fills=exit_fills,
        working_order_symbols=working_order_symbols,
        working_sell_symbols=working_sell_symbols,
        working_buy_symbols=working_buy_symbols,
        naked_findings=naked_findings,
        blocked=blocked,
    )


def _tick_protect(
    runtime: LiveRuntime,
    rt: OrderRuntime,
    *,
    managed: dict[str, Position],
    external: frozenset[str],
    held_qty: dict[str, int],
    working_sell_symbols: frozenset[str],
    working_buy_symbols: frozenset[str],
    snapshots: dict[str, PriceSnapshot | None],
    ledger: LoopLedger,
    stale_params: StaleProtectionParams,
    alert: Callable[[str], None] | None,
    journal: TradeJournalSink | None = None,
    now: datetime | None = None,
    anticipatory_params: AnticipatoryParams | None = None,
    news_monitor: NewsDisclosureMonitor | None = None,
    news_invalidation_params: NewsInvalidationParams | None = None,
    progress: Callable[[], None] | None = None,
    ordered_symbols: set[str] | None = None,
    candidates_by_symbol: dict[str, CandidateItem] | None = None,
) -> ProtectPhaseResult:
    """PROTECT phase (order_tick F manage+execute·deferred/unknown escalation·last_price/staleness
    prune) — verbatim 추출(flow/08 분해 step3·byte-identity). managed는 _manage_position이 in-place 변형
    (TRAIL/HOLD·PARTIAL_EXIT 시 Position 교체; FULL_EXIT는 deferred SELL 제출만, pop은 다음 틱
    _apply_exit_fills)·ledger 동일 참조로 변형 지속. EXIT는 session/kill 무관(합성스톱 자유).

    ``journal`` (flow/10): manage 확정 후 STOP_MOVED/EXIT_SIGNAL 가산 emit + 제출 청산의 사유 스탬프
    (ClosedOutcome 운반). None = standalone/테스트(무emit).
    """
    # flow/10: snapshot current_stop per managed symbol BEFORE _manage_position raises it, so the
    # STOP_MOVED event can carry prev→new (raise-only). Keeps _manage_position byte-identical.
    # journal sink 은 symbol-keyed 이므로 symbol 로(오늘 1:1). managed 는 복합키.
    pre_manage_stops = (
        {pos.symbol: pos.current_stop for pos in managed.values()}
        if journal is not None else {}
    )
    # F. MANAGE + EXECUTE — run the synthetic stop and ACT. A PRICED position goes through
    #    _manage_position (FULL_EXIT submits a deferred SELL, TRAIL/HOLD raise the stop in place,
    #    PARTIAL_EXIT [S6b] submits a partial SELL + advances stop/state); an UNPRICED position goes through _stale_protection (the
    #    data-gap backstop: preemptively flatten if blind too long while near the stop). The
    #    per-symbol staleness/last-price is tracked in the ledger across ticks. EXIT is NOT
    #    session/kill-gated. The SELL's qty_at_submit baseline is the bot-attributable holding
    #    (held minus any external) so the exit-view reduction is measured against broker truth.
    manage_evals: dict[str, ManageEvalRow] = {}
    exit_submissions: dict[str, ExitSubmissionRow] = {}
    # F-2(공존 직렬화): 틱-공유 주문 심볼 집합 — 이 페이즈의 실제 SELL 제출을 기록해 이후 BUY 페이즈
    # (pyramid/ladder/entry)가 같은 틱 같은 심볼 신규 매수를 보류. None(구 호출부/단독 테스트)=로컬(기록만).
    if ordered_symbols is None:
        ordered_symbols = set()
    # F-3(공존): defer_working_buy 상태의 직접 수집 집합 — 심볼-키 exit_submissions last-writer 와 독립
    # (공존 2 setup 행 상호 덮음으로 deferred CRITICAL escalation 이 유실되지 않게).
    deferred_exit_syms: set[str] = set()
    # M-4 피라미딩: manage() 가 ADD 를 낸 심볼의 intent 캡처(제출은 ADD 페이즈·ASSESS 뒤 게이트 적용).
    pyramid_adds: dict[str, PyramidAddIntent] = {}
    # 공존 B F-1 방어: news_monitor 는 심볼당 stateful interval-gate라 같은 틱 같은 심볼 2번째 check 는
    # None(no_data)을 준다. 공존 setup 순회가 심볼당 여러 번 check 하면 2번째 setup 은 악재 공시를 못 봐
    # 청산 누락(shadow ③-b 검수 F-1 MAJOR 와 동일 기전). → 틱당 심볼당 1회만 폴하고 assessment 를 캐시해
    # 그 심볼의 전 setup 이 **동일 판정**을 소비한다(observe_loop ``_check_news_once`` 미러·None 결과도 캐시).
    _news_cache: dict[str, object] = {}

    def _check_news_once(sym: str) -> object:
        if sym not in _news_cache:
            _news_cache[sym] = news_monitor.check(sym, now)  # type: ignore[union-attr]  # caller 가 non-None 게이트
        return _news_cache[sym]
    # key = (symbol, strategy_id) 복합키(순회·per-position 관리상태 anticipatory/seen_trading_dates).
    # symbol = broker/피드 축(snapshots·held_qty·working·external·last_price·staleness·manage_evals 출력).
    for _iter_key, position in list(managed.items()):
        if progress is not None:  # F-6: manage 도 포지션당 분봉 fetch 로 길어질 수 있다 — 진행 심장
            progress()
        symbol = position.symbol
        # 정체성 키 = ``_position_key`` 단일 SSOT(managed 삽입·per-position 상태 키). 프로덕션에선 dict 키가
        # 이미 canonical 이라 no-op; 비정합(구 파일 복원 skew·테스트 픽스처 symbol-키)은 여기서 canonical
        # 로 재키잉해 자기치유(관리상태·삽입 키 드리프트 원천 차단). _manage_position 도 같은 SSOT 로 삽입.
        key = _position_key(position)
        if _iter_key != key:
            managed.pop(_iter_key, None)
            managed[key] = position
        attributable = 0 if symbol in external else held_qty.get(symbol, 0)
        has_ws = symbol in working_sell_symbols
        has_wb = symbol in working_buy_symbols
        snap = snapshots.get(symbol)
        priced = snap is not None and snap.has_finite_price()
        if priced:
            ledger.last_price[symbol] = snap.price
            ledger.staleness[symbol] = 0
            ledger.blind_since.pop(symbol, None)  # F-6: unpriced 에피소드 종료
            # (구) 여기서 alerted_stale 을 무조건 discard 했다 — S2-1 이후 재무장은 fresh 관측에서만
            # (`_note_snapshot_age`): priced 여도 나이-stale 이면 에피소드가 끝난 게 아니다(경보 dedup 유지).
            # M-7 time-stop(live 배선 s1): 이 priced 관측의 KR trading_date 를 세션 집합에 add → bars_held
            # = 완료 세션 수(진입일=bar 0). shadow_lifecycle 의 finite 브랜치와 동형(같은 market_trading_date
            # SSOT·look-ahead-free: 과거·현재 관측만). now 미주입(구 호출부/단일틱 테스트)이면 bars_held=None
            # → compute_time_stop 이 REASON_NO_HOLDING_DATA HOLD(구 거동 byte-불변). live 는 priced 만 이
            # 브랜치에 오므로(unpriced 는 _stale_protection) shadow 의 non-finite→None 분기는 여기 불필요.
            # SH-10(자정 오청산 수리): 날짜 add 는 실제 개장 세션 관측(거래일 09:00-15:40 KST)에서만 —
            # 닫힌 장 폴링이 달력 자정마다 유령 거래일을 가산해 TIME_STOP 을 조기 발화시키는 것을 차단
            # (shadow 는 관리 패스 전체가 세션 게이트라 동일 규칙이 상위에서 적용된다). 게이트 밖에서는
            # 기존 집합으로만 bars_held 를 산출하고, 집합이 비면 None(HOLD·honest)이다.
            bars_held: int | None = None
            if now is not None:
                # 복합키 = per-setup 세션 집합(공존 시 setup 별 독립 bars_held).
                seen = ledger.seen_trading_dates.setdefault(key, set())
                if is_kr_manage_session(now, calendar=rt.trading_calendar):
                    seen.add(market_trading_date("KR", now))
                bars_held = len(seen) - 1 if seen else None
            # M-U6: manage 前 anticipatory 상태(직전 틱 streak) 를 forecast 입력으로 넘김.
            _ant_prev = ledger.anticipatory.get(key, AnticipatoryState())
            _ant_params = anticipatory_params or AnticipatoryParams()
            # A2: DART 호재 severity 를 forecast catalyst 로 주입. _check_news_once 패스-캐시라 아래 M-6
            # news_invalidation(4483)과 **동일 assessment**·추가 DART 콜 0(monitor 는 심볼당 interval-gate
            # =≤1콜/300s → 폴 순서 앞당겨도 폴 횟수 불변). working SELL/BUY 심볼은 스킵(4483 게이트 정합·
            # 진입/청산 진행 중이라 불타기 무관) → catalyst None. news_monitor/now None → None(무기여).
            _cat_sev = (
                positive_catalyst_severity(_check_news_once(symbol))
                if (rt.catalyst_conviction_enabled and news_monitor is not None
                    and now is not None and not has_ws and not has_wb)
                else None
            )
            # 슬라이스 C: 뉴스 velocity raw 사실 — 같은 catalyst 채널이므로 **동일 caller-side 게이트**
            # (enabled·working SELL/BUY 스킵). candidate 기운반 vote/age 직독(추가 콜 0). 후보 부재
            # (만료 드롭/비스캔 보유) = False/None = 무기여 — 신선도 판정·severity 매핑은 decider 소관.
            _vel_cand = (
                candidates_by_symbol.get(symbol)
                if (candidates_by_symbol is not None and rt.catalyst_conviction_enabled
                    and not has_ws and not has_wb)
                else None
            )
            _vel_surge = (
                _vel_cand is not None and TAG_NEWS_VELOCITY in _vel_cand.engine_votes
            )
            _vel_age = (
                _vel_cand.key_levels.catalyst_age_sec if _vel_cand is not None else None
            )
            # D-1: LLM 해석 severity — 같은 catalyst caller-side 게이트(enabled·working 스킵).
            _interp_sev = (
                load_severity_map(rt.interpretation_path).get(symbol)
                if (rt.interpretation_path is not None and rt.catalyst_conviction_enabled
                    and not has_ws and not has_wb)
                else None
            )
            # R5: 이벤트일(오늘/내일 주요 미 지표 발표 — 결정론 신호)도 같은 불타기 보류 채널에
            # OR 합류(demote-only·게이트 = interpretation_add_veto_enabled 공유·캐시 부재 = False).
            _interp_caution = (
                (load_add_caution(rt.interpretation_path)
                 or load_us_event_soon(rt.interpretation_path.parent)
                 # KR-EC: 보유 심볼 실적 발표 임박(패턴 추정) = 같은 불타기 보류 OR(observe 동형).
                 or load_kr_earnings_soon(rt.interpretation_path.parent, symbol))
                if rt.interpretation_path is not None else False
            )
            # 상황인지 컨텍스트(flow_V2/manage/plan.md): 섹터 상대 RS 강도(±·eff 만·action_ok 불변).
            # catalyst 동형 caller-side 게이트 — working SELL/BUY 심볼은 스킵(진입/청산 진행 중이라
            # margin-tiebreaker 무의미) → None. lookup None/미분류 종목 → None(bias 0·byte-inert). 순수
            # 조회(추가 콜 0·polling 없음·day-cached SectorRsLookup 재사용).
            _sec_str = (
                normalize_sector_strength(rt.sector_rs_lookup.get_sector_rs(symbol))
                if (rt.sector_rs_lookup is not None and not has_ws and not has_wb)
                else None
            )
            eval_row, exit_sub = _manage_position(
                runtime, rt, managed, position, snap,
                sell_qty_at_submit=attributable, has_working_sell=has_ws,
                has_working_buy=has_wb, bars_held=bars_held,
                anticipatory_below_streak=_ant_prev.below_streak,
                anticipatory_confirm_polls=_ant_params.confirm_polls,
                pyramid_adds=pyramid_adds, alert=alert,
                catalyst_severity=_cat_sev, sector_strength=_sec_str,
                news_velocity_surge=_vel_surge, news_catalyst_age_sec=_vel_age,
                interpretation_catalyst_severity=_interp_sev,
                interpretation_add_caution=_interp_caution,
                # F-1/F-2(PLAN §6-1): 틱 클럭 + 나이 상한 주입. now 는 이 phase 가 이미 받는 값이고
                # 상한은 stale_params 소관(unpriced backstop 과 같은 "데이터 신선도" 정책 묶음).
                now=now, max_snapshot_age_sec=stale_params.max_snapshot_age_sec,
            )
            # S2-1: 나이-stale 지속 → DATA_STALE 에스컬레이션(무음 동결 방지). manage 가 방금 잰
            # 나이를 그대로 소비(재측정 0) — fresh 면 카운터·경보 재무장(위 discard 이동분).
            _note_snapshot_age(
                ledger, symbol, eval_row.snapshot_age_sec, stale_params, now=now, alert=alert,
            )
            # S0D-D1: 선제 손절 — manage 가 청산 안 함(exit_sub None=HOLD/TRAIL) ∧ working SELL/BUY 없음
            # ∧ 구조 레벨 있음. band(stop < price < structure_lo)에서 구조 붕괴 확정 시 스톱 前 청산.
            # stop 이미 hit 이면 위 manage 가 FULL_EXIT(exit_sub 있음)라 여기 안 옴(stop_hit 우선).
            if (
                exit_sub is None and not has_ws and not has_wb
                and position.structure_lo is not None
            ):
                # 복합키 = per-setup 선제손절 상태(공존 시 setup 별 독립 streak). rvol 은 피드 축(symbol).
                _ant_state = ledger.anticipatory.get(key, AnticipatoryState())
                _raw_rvol = rt.indicators.get_rvol(symbol, today_volume=snap.volume)
                _should_exit, _new_ant, _ = evaluate_anticipatory_exit(
                    _ant_state, price=snap.price, structure_lo=position.structure_lo,
                    raw_rvol=_raw_rvol, params=_ant_params,
                )
                ledger.anticipatory[key] = _new_ant
                if _should_exit:
                    exit_sub = _submit_market_sell(
                        runtime, rt, position, attributable, sell_qty=position.qty_open,
                        reason="anticipatory_stop", action="full_exit", alert=alert,
                    )
                    eval_row = ManageEvalRow(
                        symbol=symbol, action="full_exit", reason="anticipatory_stop",
                        would_exit=True, exit_qty=position.qty_open,
                        new_stop_loss=position.current_stop, priced=True,
                    )
            # S0D M-6(live 배선 s2): 스톱/선제손절/EOD 가 안 건드린 보유분에 악재 공시 즉시청산 판정.
            # shadow consider_news_invalidation 와 **판정 동형**(같은 순수함수 evaluate_news_invalidation·
            # 같은 monitor.check 간격 게이트). monitor None(DART_API_KEY 부재/미배선) 또는 exit_sub 이미
            # 있음(stop_hit/anticipatory 선점) 또는 working SELL/BUY(이중 SELL 금지·anticipatory 와 동형
            # dedup) 이면 스킵. verdict.invalidated True → 기존 FULL_EXIT deferred SELL(신규 주문 코드 0)·
            # reason="news_invalidation"(exit_reason_map 등록 어휘 → NEWS_INVALIDATION FINAL). unpriced 는
            # priced 분기 밖이라 도달 안 함(집행은 priced 필요) — shadow 의 blind pending 마커는 live 불요
            # (다음 priced 틱이 재폴·재발화). 발화 후 청산 SELL 이 working 이라 재발화는 has_working_sell 로 차단.
            if (
                exit_sub is None and not has_ws and not has_wb
                and news_monitor is not None and now is not None
            ):
                # 공존 B F-1: 패스-레벨 캐시 경유 — 같은 종목 공존 setup 전부가 같은 틱에 동일 assessment 를
                # 소비(key별 직접 check 는 interval-gate 가 2번째부터 None → 2번째 setup 청산 누락).
                _verdict = evaluate_news_invalidation(
                    _check_news_once(symbol),
                    news_invalidation_params or NewsInvalidationParams(),
                )
                if _verdict.invalidated:
                    exit_sub = _submit_market_sell(
                        runtime, rt, position, attributable, sell_qty=position.qty_open,
                        reason="news_invalidation", action="full_exit", alert=alert,
                    )
                    eval_row = ManageEvalRow(
                        symbol=symbol, action="full_exit", reason="news_invalidation",
                        would_exit=True, exit_qty=position.qty_open,
                        new_stop_loss=position.current_stop, priced=True,
                    )
        else:
            ledger.staleness[symbol] = ledger.staleness.get(symbol, 0) + 1
            if now is not None:
                ledger.blind_since.setdefault(symbol, now)  # F-6: 에피소드 시작 시각(최초만)
            eval_row, exit_sub = _stale_protection(
                runtime, rt, position, ledger, stale_params,
                sell_qty_at_submit=attributable, has_working_sell=has_ws,
                has_working_buy=has_wb, alert=alert, now=now,
            )
        # M-4 피라미딩 방어(defense-in-depth): 이 심볼에 청산 SELL 이 이번 틱 발화했으면(anticipatory/news/
        # EOD/stale — manage() ADD 후 후속 블록이 exit 제출) 캡처된 ADD intent 를 취소한다. 청산과 add(성장)
        # 가 같은 틱에 공존하면 SELL 은 옛 qty 로 나가고 add 는 포지션을 키워 회계가 꼬인다. 청산이 우선
        # (악재/구조붕괴로 나가는 판에 불타기 금지). ADD 는 new-high 발화라 anticipatory(구조선 근접)와
        # 가격상 배타이나(관측), news 는 배타 아님 → 명시 취소가 정답(원칙 J latent coupling 제거).
        if exit_sub is not None:
            pyramid_adds.pop(symbol, None)
        manage_evals[symbol] = eval_row
        if exit_sub is not None:
            # F-3(공존): deferred 상태는 심볼-키 exit_submissions 의 last-writer 에 얹지 않고 **직접 집합**
            # 으로 수집 — 공존 2 setup 의 행이 서로 덮어도 escalation 이 유실되지 않는다(defer 행이 다른
            # setup 의 실제출/skip 행에 덮이는 형상).
            if exit_sub.action == "defer_working_buy":
                deferred_exit_syms.add(symbol)
            # F-2(직렬화): 실제 broker SELL 이 나갔거나(submitted) 운명 미상(submit_error=KIS 수리 가능성)
            # 이면 심볼을 틱-공유 주문 집합에 기록 — 이후 BUY 페이즈(pyramid/ladder/entry)가 이 심볼 신규
            # 매수를 보류(심볼당 in-flight 1주문·BUY·SELL 포함). 청산 자체는 이 집합으로 게이트하지 않는다
            # (EXIT-always-allowed·공존 동일-틱 복수 setup 청산[F-1 뉴스]은 승인된 설계).
            if exit_sub.submitted or exit_sub.action == "submit_error":
                ordered_symbols.add(symbol)
            # 심볼-키 관측 행은 실제출 행 우선(submitted 가 non-submitted 에 덮이지 않게 — 관측 정직성.
            # escalation 은 위 직접 집합이 소유하므로 이 preference 는 순수 관측).
            if symbol not in exit_submissions or (
                exit_sub.submitted or not exit_submissions[symbol].submitted
            ):
                exit_submissions[symbol] = exit_sub

    # DEFERRED PROTECTIVE-EXIT ESCALATION (C3 S6b). A synthetic stop fired but its SELL was DEFERRED
    # because the entry BUY is still working (a SELL must not coexist with a growing BUY). The shares
    # ARE held with a stop that wants to fire, so this is a real (if brief) exposure: escalate on a
    # cadence (first tick + every _NAKED_REALERT_TICKS) until the BUY goes terminal and the SELL
    # fires. The per-symbol counter resets when the deferral clears. (A market BUY completes in
    # seconds, so this normally fires once; a stuck partial keeps it loud for operator triage.)
    # F-3(공존): 소스 = 루프 내 **직접 수집 집합**(deferred_exit_syms) — 심볼-키 exit_submissions 파생이
    # 아니다(공존 2 setup 의 행이 서로 덮으면[예: A defer 행이 B skip/실제출 행에 덮임] 파생 집합에서
    # deferred 가 사라져 CRITICAL escalation·exit_deferred_ticks 카운터가 유실되던 결함 폐쇄).
    deferred_exit_symbols = frozenset(deferred_exit_syms)
    for symbol in sorted(deferred_exit_symbols):
        # A stop-breached scale-in must first stop acquiring shares.  Request cancellation once by
        # its durable ODNO/org pair; ACK is still not terminal truth, so the marker remains and the
        # SELL stays blocked until the next ODNO execution query confirms remaining_qty == 0.
        for markers in (ledger.pyramid_add_markers, ledger.ladder_leg2_markers):
            marker = markers.get(symbol)
            if (
                marker is None or marker.cancel_requested
                or marker.broker_order_no is None or marker.org_no is None
            ):
                continue
            try:
                rt.order_client.cancel(marker.broker_order_no, marker.org_no)
            except (KisApiError, KisAuthError) as exc:
                log.critical(
                    "scale_in_cancel_failed",
                    extra={"symbol": symbol, "odno": marker.broker_order_no, "error": str(exc)},
                )
                if alert is not None:
                    alert(
                        f"CRITICAL HALT {symbol}: scale-in cancel failed ({exc}); order fate "
                        "remains unresolved and protective SELL is blocked."
                    )
            else:
                markers[symbol] = replace(marker, cancel_requested=True)
                log.critical(
                    "scale_in_cancel_requested_awaiting_fate",
                    extra={"symbol": symbol, "odno": marker.broker_order_no},
                )
                if alert is not None:
                    alert(
                        f"CRITICAL HALT {symbol}: scale-in cancel accepted; awaiting ODNO-keyed "
                        "terminal fill/cancel confirmation before protective SELL."
                    )
        d = ledger.exit_deferred_ticks.get(symbol, 0) + 1
        ledger.exit_deferred_ticks[symbol] = d
        if d == 1 or d % _NAKED_REALERT_TICKS == 0:
            log.critical("protective_exit_deferred", extra={"symbol": symbol, "ticks": d})
            if alert is not None:
                alert(
                    f"PROTECTIVE EXIT DEFERRED {symbol} (tick {d}): the synthetic stop fired but the "
                    f"entry BUY is still working — a SELL must not coexist with a growing BUY (paper "
                    f"fill accounting). The held shares ARE stop-breached; the SELL fires the instant "
                    f"the BUY is terminal. Operator: a long-stuck partial may need manual triage."
                )
    for symbol in [s for s in ledger.exit_deferred_ticks if s not in deferred_exit_symbols]:
        del ledger.exit_deferred_ticks[symbol]

    # E. UNKNOWN PROTECTIVE-EXIT ESCALATION (re-read AFTER F, which may have just marked a SELL
    #    UNKNOWN). A SELL marked UNKNOWN (its submit raised; MAJOR-2) is the bot's protective exit
    #    whose fate is unresolved: it may never have reached the broker, yet it stays non-terminal so
    #    has_working_sell is True and _manage_position/_stale_protection treat it as in-flight and
    #    will NOT re-fire the synthetic stop. We must NOT auto-resubmit (double-sell risk), but a held
    #    position guarded only by a possibly-phantom exit must not be silently trusted — escalate on a
    #    cadence (first tick + every _NAKED_REALERT_TICKS) until the order resolves (reconcile) or the
    #    position is gone. The counter resets when the symbol is no longer UNKNOWN.
    # F 이후 최신 관리 심볼 집합(D''pop·D'build 반영). symbol-keyed 상태(staleness·last_price·
    # alerted_stale·protect_unknown_ticks·open_buys) prune 는 이 symbol 집합으로, 복합키 상태
    # (anticipatory·seen_trading_dates) prune 는 managed(복합키) 직접 대조.
    managed_symbols_post = frozenset(p.symbol for p in managed.values())
    open_buy_syms_post = frozenset(intent.symbol for intent in ledger.open_buys.values())
    unknown_sell_symbols = frozenset(
        r.symbol for r in rt.observe.osm.all_orders()
        if r.side is Side.SELL and r.state is OrderState.UNKNOWN
    )
    escalate_unknown = unknown_sell_symbols & managed_symbols_post
    for symbol in sorted(escalate_unknown):
        un = ledger.protect_unknown_ticks.get(symbol, 0) + 1
        ledger.protect_unknown_ticks[symbol] = un
        if un == 1 or un % _NAKED_REALERT_TICKS == 0:
            log.critical("protective_exit_unknown", extra={"symbol": symbol, "ticks": un})
            if alert is not None:
                alert(
                    f"PROTECTIVE EXIT UNKNOWN {symbol} (tick {un}): the protective SELL's submit "
                    f"raised; its fate is unresolved (may not have reached the broker). NOT "
                    f"auto-resubmitted (double-sell risk) — reconcile owns it. The synthetic stop "
                    f"cannot re-fire while this SELL is working. Operator triage."
                )
    for symbol in [s for s in ledger.protect_unknown_ticks if s not in escalate_unknown]:
        del ledger.protect_unknown_ticks[symbol]

    # PRUNE the per-symbol market-price cache (``last_price``). Unlike staleness/alerted_stale (single
    # consumer = _stale_protection, cleared on the exit pop), ``last_price`` has TWO consumers: the
    # stale-protection danger check AND the gross-exposure market-value fallback (_compute_gross_exposure,
    # below). So it is a SYMBOL-level cache that must outlive a managed Position whenever the symbol still
    # carries bot exposure — bot-owned held shares (a full exit can leave residual naked shares) or an
    # open BUY commitment — and is dropped only when the symbol is fully gone. Dropping it then keeps a
    # later same-symbol re-entry from inheriting a stale sighting; preserving it while exposure remains
    # keeps the gross cap from under-marking residual naked inventory off a stale/zero broker price.
    priced_relevant = (
        set(managed_symbols_post)
        | {s for s, q in held_qty.items() if q > 0 and s not in external}
        | set(open_buy_syms_post)
    )
    for symbol in [s for s in ledger.last_price if s not in priced_relevant]:
        del ledger.last_price[symbol]

    # The single-consumer stale-protection counts (staleness / alerted_stale) are cleared at the exit
    # pop (the only managed-removal site today). Prune them HERE too as a structural BACKSTOP so the
    # invariant "a stale-protection count exists only for a LIVE managed symbol" is enforced every tick
    # rather than left to every future managed-removal path remembering to clear (deep-review residual
    # risk). Section F above (re)stamps a managed symbol's count, so pruning the non-managed remainder
    # is safe and idempotent — and structurally prevents the spurious-protective-SELL-on-re-entry leak.
    for symbol in [s for s in ledger.staleness if s not in managed_symbols_post]:
        del ledger.staleness[symbol]
    # F-6(검수 latent): blind_since 는 이제 **flatten 을 게이팅**하는 상태라 이 구조적 백스톱에서
    # 빠지면 안 된다 — 향후 어떤 managed-removal 경로가 pop 정리를 잊어도, 재진입 심볼의 첫 unpriced
    # 틱에서 stale 에피소드 시각이 상속돼 60s 유예 없이 보호 SELL 이 오발하는 leak 을 여기서 봉합.
    for symbol in [s for s in ledger.blind_since if s not in managed_symbols_post]:
        del ledger.blind_since[symbol]
    for symbol in [s for s in ledger.age_stale_since if s not in managed_symbols_post]:
        del ledger.age_stale_since[symbol]
    ledger.alerted_stale &= set(managed_symbols_post)
    # S0D-D1: 선제 손절 상태(복합키)도 managed 아닌 키는 prune(청산/재진입 시 stale streak 상속 방지·
    # staleness 동형). anticipatory 는 복합키라 managed(복합키) 직접 대조.
    for pos_key in [k for k in ledger.anticipatory if k not in managed]:
        del ledger.anticipatory[pos_key]
    # M-7 time-stop: 관측 세션 집합(복합키)도 managed 아닌 키는 prune(청산/재진입 시 stale 세션 카운트
    # 상속 방지 — 재진입은 새 trade 라 bars_held 0 부터 재시작). seen 은 복합키라 managed 직접 대조.
    for pos_key in [k for k in ledger.seen_trading_dates if k not in managed]:
        del ledger.seen_trading_dates[pos_key]
    # S0D M-6: 뉴스 공시 폴 앵커도 managed 아닌 심볼은 prune(장기 세션 메모리 누수 방지·재보유 시 즉시
    # 재폴 = 보수 방향). observe_loop 의 news_monitor.prune 배선과 동형(monitor 자체 _last_attempt 상태).
    if news_monitor is not None:
        news_monitor.prune(set(managed_symbols_post))

    # flow/10 SINK (가산·fail-soft): manage 확정 후 STOP_MOVED/EXIT_SIGNAL emit + 청산 사유 스탬프.
    # 주문/체결 경로 무변경(manage_evals/exit_submissions/managed READ-only). 실패가 틱을 죽이지 않게 격리.
    if journal is not None and now is not None:
        try:
            journal.observe_protect(
                rt, {p.symbol: p for p in managed.values()},
                manage_evals, exit_submissions, pre_manage_stops, now,
            )
        except Exception as exc:  # sink 는 주문 경로를 보호한다(emit 실패 ≠ 틱 중단)
            log.warning("trade_journal_protect_failed", extra={"error": repr(exc)})

    return ProtectPhaseResult(
        manage_evals=manage_evals,
        exit_submissions=exit_submissions,
        pyramid_adds=pyramid_adds,
    )


#: STR-15 kill/일손실 발동 시 미체결 BUY 취소의 원장 사유(shadow·US 와 같은 어휘 — 측정이 한 축).
KILL_CANCEL_TRIGGER = "kill_cancel"


def _loose_restore_limit_px(pre_loose_watch: WatchResult) -> float | None:
    """STR-11: loose 승격 前 라우트가 resting ``PULLBACK_LIMIT`` 이었다면 그 **정렬된 지정가**.

    `STRATEGY.md` §5-2 "자리 안 오면 사다리 대기" — loose 스타터 사다리를 조립하지 못했다고 해서
    원래 잡아둔 눌림 자리까지 버릴 이유가 없다. shadow 는 이미 이렇게 복원한다
    (``observe_loop`` → ``consider_entry(intent=PULLBACK_LIMIT, limit_price=original)``);
    live 만 ``no_submit`` 이라 같은 후보가 두 레인에서 다른 운명을 맞았다(파리티 결함).

    None = 복원 불가(원 라우트가 IMMEDIATE 였거나 지정가가 결손/비유한/≤0, 또는 KR 호가 정렬
    결과가 0). 그때는 종전대로 진입하지 않는다 — 없는 자리를 만들어내지 않는다.
    """
    if pre_loose_watch.intent is not TriggerIntent.PULLBACK_LIMIT:
        return None
    raw = pre_loose_watch.limit_price
    if raw is None or not math.isfinite(raw) or raw <= 0:
        return None
    px = float(round_to_kr_tick(raw, "down"))  # 진입 경로와 같은 내림 정렬(송신가 = 사이징가)
    return px if px > 0 else None


def _cancel_resting_buys_on_halt(
    rt: OrderRuntime,
    ledger: LoopLedger,
    *,
    halt_reason: str,
    alert: Callable[[str], None] | None,
) -> None:
    """STR-15: kill/일손실 발동 틱에 **미체결 BUY 전량 취소 요청** + 취소 확인 전 상태 전이 금지.

    `STRATEGY.md` §8 kill 행: "kill·일손실 발동 시 미체결 BUY(resting LIMIT·사다리 leg) 전량 취소,
    취소 확인 전 신규 상태 전이 금지". 세 갈래를 모두 닫는다.

    1. **브로커에 살아있는 BUY**(OSM non-terminal) — ODNO/org_no 로 ``order_client.cancel`` 요청 후
       ``request_cancel`` 로 PENDING_CANCEL 전이. ACK 는 **종결이 아니다**(부분 체결이 취소를 앞지를
       수 있다) — PENDING_CANCEL 은 non-terminal 이라 그 심볼의 working-order 게이트가 계속 살아
       신규 진입이 막히고, 실제 종결은 reconcile 의 ODNO 조회가 확정한다.
    2. **취소할 수 없는 BUY**(sidecar 미부착 = ACK 전 제출 / 취소 API 실패) — ``mark_unknown`` 으로
       운명 미확정 고정. UNKNOWN 은 ``osm.symbols_blocking_new_orders`` 에 들어가 그 심볼의 신규
       진입이 차단된다(= "취소 확인 전 상태 전이 금지"). 되돌리는 것은 reconcile 뿐이다.
    3. **아직 브로커에 없는 사다리 leg2 arm**(``ledger.ladder_triggers``) — 로컬 계획이므로 주문
       취소가 아니라 **회수**(disarm)한다. 남겨두면 다음 틱에 관측가 터치로 MARKET BUY 가 나간다.
    4. **OSM 밖 스케일-인 BUY**(``ledger.pyramid_add_markers``·``ledger.ladder_leg2_markers``) —
       피라미딩 ADD·사다리 leg2 는 OSM 에 등록되지 않고 마커로만 추적된다(``_submit_pyramid_add``
       도크스트링). 1번 순회는 OSM 만 보므로 이 주문들은 halt 에 **취소도 UNKNOWN 고정도 되지
       않았다**(safety-audit S2-3): 상한가 잠김·VI 발동 종목의 MARKET BUY 는 즉시 체결되지 않고
       호가에 남아, 잠김 해제 시 빨간 버튼 **이후에** 노출이 늘어난다. deferred-exit escalation 이
       이미 쓰는 취소 기계(ODNO/org_no → ``cancel`` → ``cancel_requested=True``)를 그대로 재사용한다.

    **EXIT 무접촉**: SELL 은 한 건도 건드리지 않는다(보호 청산은 kill 게이트 밖·불변식).
    **fail-soft**: 취소 실패는 UNKNOWN 고정(마커는 유지) + CRITICAL 이고 예외를 루프로 올리지
    않는다 — 취소 경로의 장애가 보호 청산 틱을 죽이면 안 된다. 포획 범위는 ``Exception`` 전체다:
    좁은 (KisApiError, KisAuthError) 로는 ``OrderGateError``·transport 계열이 빠져나가 그 틱의
    나머지 취소와 보호 청산이 통째로 죽는다.
    멱등: 이미 PENDING_CANCEL/UNKNOWN/FAILED_SAFE 인 주문은 다시 요청하지 않는다(중복 취소 금지).
    """
    cancelled: list[str] = []
    unresolved: list[str] = []
    for rec in sorted(rt.observe.osm.all_orders(), key=lambda r: r.order_id):
        if rec.side is not Side.BUY or rec.is_terminal:
            continue
        if rec.state in (OrderState.PENDING_CANCEL, OrderState.UNKNOWN,
                         OrderState.FAILED_SAFE_MODE):
            continue  # 이미 취소 요청됨 / 이미 운명 미확정 — 재요청하지 않는다(멱등)
        sidecar = rt.sidecar.get(rec.order_id)
        odno = sidecar.broker_order_no if sidecar is not None else None
        org_no = sidecar.org_no if sidecar is not None else None
        if odno is None or org_no is None:
            # ACK 前 제출(브로커 id 부재) — 취소를 말할 수단이 없다. 성공으로 강등하지 않고 UNKNOWN.
            rt.observe.osm.mark_unknown(
                rec.order_id, detail=f"{KILL_CANCEL_TRIGGER}:{halt_reason}:no_broker_ids"
            )
            unresolved.append(rec.symbol)
            log.critical(
                "halt_cancel_no_broker_ids",
                extra={"order_id": rec.order_id, "symbol": rec.symbol, "halt": halt_reason},
            )
            continue
        try:
            rt.order_client.cancel(odno, org_no)
        except Exception as exc:   # OrderGateError·transport 포함 — 한 건 실패가 틱을 죽이지 않는다
            rt.observe.osm.mark_unknown(
                rec.order_id, detail=f"{KILL_CANCEL_TRIGGER}:{halt_reason}:cancel_failed"
            )
            unresolved.append(rec.symbol)
            log.critical(
                "halt_cancel_failed",
                extra={"order_id": rec.order_id, "symbol": rec.symbol, "odno": odno,
                       "halt": halt_reason, "error": str(exc)},
            )
        else:
            rt.observe.osm.request_cancel(
                rec.order_id, detail=f"{KILL_CANCEL_TRIGGER}:{halt_reason}"
            )
            cancelled.append(rec.symbol)
            log.critical(
                "halt_cancel_requested",
                extra={"order_id": rec.order_id, "symbol": rec.symbol, "odno": odno,
                       "halt": halt_reason},
            )
    # 4) OSM 밖 스케일-인 BUY(피라미딩 ADD·사다리 leg2) — 마커로만 추적되는 in-flight 주문.
    for markers in (ledger.pyramid_add_markers, ledger.ladder_leg2_markers):
        for symbol in sorted(markers):
            marker = markers[symbol]
            if marker.cancel_requested:
                continue   # 멱등 — 이미 취소 요청됨(확정은 ODNO 조회 소관)
            if marker.broker_order_no is None or marker.org_no is None:
                # ACK 前 제출 — 취소를 말할 수단이 없다. 마커를 지우면 그 주문이 장부에서 사라지므로
                # **유지**하고(다음 틱 reconcile 이 운명을 확정) 운영자에게 CRITICAL 로 올린다.
                unresolved.append(symbol)
                log.critical(
                    "halt_scale_in_no_broker_ids",
                    extra={"symbol": symbol, "halt": halt_reason},
                )
                continue
            try:
                rt.order_client.cancel(marker.broker_order_no, marker.org_no)
            except Exception as exc:   # OrderGateError·transport 포함
                unresolved.append(symbol)
                log.critical(
                    "halt_scale_in_cancel_failed",
                    extra={"symbol": symbol, "odno": marker.broker_order_no,
                           "halt": halt_reason, "error": str(exc)},
                )
            else:
                markers[symbol] = replace(marker, cancel_requested=True)
                cancelled.append(symbol)
                log.critical(
                    "halt_scale_in_cancel_requested",
                    extra={"symbol": symbol, "odno": marker.broker_order_no,
                           "halt": halt_reason},
                )

    # 3) 로컬 arm(브로커 미제출) 회수 — 주문이 아니므로 취소가 아니라 disarm.
    reaped = sorted({t.symbol for t in ledger.ladder_triggers.values()})
    if reaped:
        ledger.ladder_triggers.clear()
        log.critical(
            "halt_ladder_disarmed",
            extra={"symbols": reaped, "halt": halt_reason, "trigger": KILL_CANCEL_TRIGGER},
        )
    if (cancelled or unresolved or reaped) and not ledger.kill_resting_buy_alerted:
        ledger.kill_resting_buy_alerted = True   # 에피소드당 1회(해소 시 재무장)
        if alert is not None:
            alert(
                f"HALT ({halt_reason}) — STR-15 미체결 BUY 회수: cancel requested "
                f"{sorted(set(cancelled))}, 운명 미확정(UNKNOWN·신규 진입 차단) "
                f"{sorted(set(unresolved))}, 사다리 arm 회수 {reaped}. 취소 ACK 는 종결이 아니므로 "
                f"reconcile 이 ODNO 로 확정할 때까지 해당 심볼의 상태 전이는 보류됩니다. "
                f"보호 청산(SELL)은 계속 동작합니다."
            )


def _tick_assess(
    rt: OrderRuntime,
    *,
    managed: dict[str, Position],
    snapshots: dict[str, PriceSnapshot | None],
    ledger: LoopLedger,
    account_equity: float,
    daily_pnl_pct: float,
    live_equity: float | None,
    kill_switch_active: bool,
    session_open: bool,
    trading_date: str,
    alert: Callable[[str], None] | None,
    now: datetime | None = None,
) -> AssessPhaseResult:
    """ASSESS phase (order_tick MTM/daily-loss/drawdown/kill-resting/stale-stage/holiday)
    (flow/08 분해 step2·byte-identity). ledger 동일 참조로 *_alerted/peak_equity 변형 지속.
    """
    # MTM — mark-to-market daily P&L (realized + unrealized) bridges to the entry RiskEngine and the
    #       daily-loss alert. Computed AFTER F (stops may have moved; exits are deferred so qty is
    #       stable). Breach flags (daily_loss_breached / dd_breached) are returned to the loop layer,
    #       which auto-trips the kill switch when AUTO_KILL_ON_BREACH is on (R2-a). This phase only
    #       computes + alerts + feeds the entry RiskEngine block; it never touches the kill file.
    # R3-s2 L1: the daily-loss % denominator is the frozen day-start anchor, NOT the intraday live
    # equity (account_equity), so it does not drift as the account is re-sourced each tick.
    mtm_unrealized, mtm_daily_pnl_pct, daily_loss_breached = _compute_mtm(
        managed, snapshots, ledger, ledger.session_anchor_equity_krw, daily_pnl_pct,
        daily_loss_limit_pct=rt.risk_engine.params.daily_loss_limit_pct,
    )
    # Risk Reviewer MAJOR-2 is now CLOSED: the equity denominator is sourced LIVE from the balance
    # (output2.tot_evlu_amt, step B) so it tracks the account, and the realized P&L is durable +
    # date-keyed (the store), so a restart no longer zeroes the day's losses. The daily-loss gate is
    # a real circuit-breaker (modulo gross-vs-net cost: realized P&L ignores KR fees/tax, a small
    # documented optimism). The earlier static-equity advisory is removed.
    if daily_loss_breached and not ledger.daily_loss_alerted:
        ledger.daily_loss_alerted = True
        log.critical("daily_loss_breached", extra={"daily_pnl_pct": mtm_daily_pnl_pct})
        if alert is not None:
            alert(
                f"daily loss limit breached: daily_pnl_pct={mtm_daily_pnl_pct:.2f}% <= "
                f"-{rt.risk_engine.params.daily_loss_limit_pct:.2f}% — TODAY's new entries are "
                f"BLOCKED by RiskEngine and resting BUYs are cancelled; the kill switch auto-trips "
                f"when AUTO_KILL_ON_BREACH is on and RELEASES on the next KR trading day (STR-5). "
                f"기존 포지션 관리·보호 청산은 계속됩니다."
            )
        if rt.review_agenda is not None:
            # STR-5: 일손실 = "회고 항목 자동 생성"(§8). 경고 fan-out 과 같은 에피소드 축(재발=새 항목).
            rt.review_agenda.record_once(ReviewAgendaRecord(
                kind=KIND_DAILY_LOSS, source="order",
                value_pct=mtm_daily_pnl_pct,
                limit_pct=-rt.risk_engine.params.daily_loss_limit_pct,
                trading_date=trading_date,
                detail=(
                    f"daily P&L {mtm_daily_pnl_pct:.2f}% <= "
                    f"-{rt.risk_engine.params.daily_loss_limit_pct:.2f}% — entries halted for the day"
                ),
            ))
    elif not daily_loss_breached:
        ledger.daily_loss_alerted = False  # cleared -> a fresh re-breach re-alerts
        if rt.review_agenda is not None:
            rt.review_agenda.clear(KIND_DAILY_LOSS)

    # I. DAILY-LOSS GATE INERT — with no live equity (account_equity <= 0) the daily-loss % cannot
    #    be computed, so _compute_mtm falls back and the breach comparison can never fire: the gate
    #    is silently OFF. That is only dangerous when there IS a loss it would otherwise catch, so
    #    surface it explicitly when equity is unavailable AND the MTM P&L is negative (alert on
    #    transition; cleared when equity returns or P&L is non-negative).
    # R3-s2 L1: the gate is inert when the daily-loss DENOMINATOR (the frozen anchor) is unavailable,
    # not when the intraday live equity is 0 — the anchor is what _compute_mtm divides by.
    gate_inert = ledger.session_anchor_equity_krw <= 0 and (
        ledger.realized_pnl_krw + mtm_unrealized
    ) < 0
    if gate_inert and not ledger.gate_inert_alerted:
        ledger.gate_inert_alerted = True
        log.critical(
            "daily_loss_gate_inert",
            extra={"mtm_total_krw": ledger.realized_pnl_krw + mtm_unrealized},
        )
        if alert is not None:
            alert(
                f"DAILY-LOSS GATE INERT: live account equity unavailable (<=0) while MTM P&L is "
                f"NEGATIVE ({ledger.realized_pnl_krw + mtm_unrealized:.0f} KRW) — the daily-loss "
                f"limit cannot be evaluated and is NOT blocking entries. Operator: restore the "
                f"balance equity feed (output2.tot_evlu_amt)."
            )
    elif not gate_inert:
        ledger.gate_inert_alerted = False

    # C8 (Codex /codex-safety REAL): live equity 소싱이 실패(get_balance_and_equity → live_equity=None)
    #    했는데 sizer·daily-loss 분모로 양수 fallback(account_equity > 0, 예: --account-equity 또는
    #    이전 주입값)을 조용히 쓰는 경로. gate_inert(<=0)와 달리 양수 stale는 침묵 → 실제 equity가
    #    줄어도 daily-loss %는 과소·sizer는 과대. live source 복구 전까지 transition CRITICAL로 표면화.
    #    (paper/live 정상 run은 live_equity가 1억 등 실값을 주므로 None이 아님 → 진짜 소싱실패만 발화.)
    equity_stale = live_equity is None and account_equity > 0
    if equity_stale and not ledger.equity_stale_alerted:
        ledger.equity_stale_alerted = True
        log.critical("account_equity_stale", extra={"fallback_equity_krw": account_equity})
        if alert is not None:
            alert(
                f"ACCOUNT EQUITY STALE: live balance equity (output2.tot_evlu_amt) unavailable — "
                f"sizing & the daily-loss gate are using a STALE/injected fallback "
                f"({account_equity:.0f} KRW). 실제 equity가 다르면 과대/과소 sizing + daily-loss "
                f"분모 오염. Operator: restore the balance equity feed."
            )
    elif not equity_stale:
        ledger.equity_stale_alerted = False

    # A3. CUMULATIVE DRAWDOWN — durable high-water mark (peak account_equity) vs the live equity.
    #     Unlike the daily-loss gate (today's MTM, reset each trading day) this PERSISTS across days,
    #     catching a slow campaign bleed (many small losing days that each stay under the daily limit).
    #     The peak is restored at boot and re-saved every tick, so a restart NEVER resets the drawdown
    #     to 0 (the daily-loss MAJOR-2 lesson applied to the HWM). When the equity is UNTRUSTED — either
    #     account_equity <= 0 (unsourced) OR equity_stale (live source failed while a POSITIVE fallback
    #     is used) — the HWM cannot advance and the % is 0 -> inert, no fabricated mark (the gate_inert /
    #     equity_stale alerts above already surface a missing/stale equity feed). STR-5(`STRATEGY.md`
    #     §8 대표님 "킬라인은 굳이?"): a breach is a WARNING, not a block — it downsizes new entries to
    #     0.5x (final_size_multiplier dd 축), fans out an operator alert, and files a review-agenda
    #     record. The RiskEngine no longer sees this axis and the kill switch is never auto-tripped by
    #     it; existing positions keep being managed. ``math.isfinite`` guards the HWM against a non-finite
    #     injected equity (e.g. ``--account-equity inf``) poisoning the durable peak (Codex /codex-safety
    #     MINOR). Stale-equity residual RESOLVED (Codex /codex-safety MAJOR, this slice): a STALE positive
    #     fallback no longer advances the HWM nor computes the DD against it (see ``equity_trusted`` below)
    #     — otherwise the stale-high peak persisted durably and falsely blocked entries after the live feed
    #     recovered to a lower real value. Remaining residual (NOT a new hole): a new in-tick HWM is
    #     persisted only by the post-tick save, so a crash between the max() here and that save loses ONE
    #     tick's new high — the same compute-in-tick/save-after-tick window as the durable daily P&L; the
    #     error direction is an UNDERSTATED DD (more lenient, never a false block) and self-heals on the
    #     next priced tick. No deposit/withdrawal adjustment (paper = no cash flows; a real account would
    #     distort the HWM and need flow-netting).
    # equity_stale(라이브 소싱 실패 + 양수 fallback)이면 분모를 신뢰할 수 없으므로 — 신규 진입을 막는
    # 바로 그 이유와 동일하게 — HWM 전진/DD 계산에도 그 stale 양수를 쓰지 않는다. 안 그러면 stale 양수가
    # durable peak를 부풀려, live equity가 (더 낮은 실값으로) 복구된 뒤 거짓 CUMULATIVE_DRAWDOWN 차단이
    # durable하게 지속된다(EQUITY_SOURCE_STALE 진입차단의 복구가 self-clearing 안 되는 구멍 — Codex
    # /codex-safety MAJOR). stale면 이 틱 DD는 inert(무날조·account_equity<=0와 동형) — 진입은
    # EQUITY_SOURCE_STALE가 이미 막고, 복구되면 마지막 TRUSTED peak 대비 정상 DD로 자동 재개된다.
    equity_trusted = account_equity > 0 and math.isfinite(account_equity) and not equity_stale
    if equity_trusted:
        ledger.peak_equity_krw = max(ledger.peak_equity_krw, account_equity)
    # 산출 가능성과 값을 분리한다: **미상**(equity 미신뢰·peak 부재)은 "고점에 있다(0%)"가 아니다.
    # 차단기 축은 종전대로 inert 0.0 을 쓰고(진입은 EQUITY_SOURCE_STALE 가 이미 막는다), **사이징
    # dd 곱수 축**에는 None 을 넘겨 중립으로 둔다 — 구 코드는 미상을 0.0 으로 내려보내 shadow
    # (``ShadowBook.cumulative_drawdown_pct`` = 미상 None)와 축이 갈렸고, 원장에서 "고점"과 "미상"이
    # 같은 숫자로 굳었다(원칙 D).
    _dd_measurable = ledger.peak_equity_krw > 0 and equity_trusted
    cumulative_drawdown_pct_opt: float | None = (
        (ledger.peak_equity_krw - account_equity) / ledger.peak_equity_krw * 100.0
        if _dd_measurable
        else None
    )
    cumulative_drawdown_pct = (
        cumulative_drawdown_pct_opt if cumulative_drawdown_pct_opt is not None else 0.0
    )
    dd_breached = cumulative_drawdown_breached(
        cumulative_drawdown_pct, rt.risk_engine.params.cumulative_drawdown_limit_pct
    )  # R3-s1 검수 MINOR: 제3 인라인 사본 소거 — 판정은 portfolio_gates 단일
    if dd_breached and not ledger.cumulative_dd_alerted:
        ledger.cumulative_dd_alerted = True
        log.warning(
            "cumulative_drawdown_warning",
            extra={
                "cumulative_drawdown_pct": cumulative_drawdown_pct,
                "peak_equity_krw": ledger.peak_equity_krw,
                "account_equity_krw": account_equity,
            },
        )
        if alert is not None:
            alert(
                f"CUMULATIVE DRAWDOWN WARNING: drawdown {cumulative_drawdown_pct:.2f}% from peak "
                f"{ledger.peak_equity_krw:.0f} KRW (equity {account_equity:.0f}) >= "
                f"{rt.risk_engine.params.cumulative_drawdown_limit_pct:.2f}% — STR-5: 진입은 "
                f"**차단하지 않습니다**. 신규 진입 사이징이 0.5x 로 줄고 다음 주 회고 의제에 "
                f"자동 등재됩니다(킬스위치 무접촉)."
            )
        if rt.review_agenda is not None:
            # STR-5 §8 "다음 주 회고 강제 의제" — 경고의 유일한 durable 흔적(로그는 retention 대상).
            rt.review_agenda.record_once(ReviewAgendaRecord(
                kind=KIND_CUMULATIVE_DRAWDOWN, source="order",
                value_pct=cumulative_drawdown_pct,
                limit_pct=rt.risk_engine.params.cumulative_drawdown_limit_pct,
                trading_date=trading_date,
                detail=(
                    f"drawdown {cumulative_drawdown_pct:.2f}% from peak "
                    f"{ledger.peak_equity_krw:.0f} KRW — sizing 0.5x, entries NOT blocked"
                ),
            ))
    elif not dd_breached:
        ledger.cumulative_dd_alerted = False  # recovered below limit -> a fresh re-breach re-alerts
        if rt.review_agenda is not None:
            rt.review_agenda.clear(KIND_CUMULATIVE_DRAWDOWN)

    # G-0. KILL / DAILY-LOSS vs RESTING BUYs (STR-15 · codex 계획 감사 S0): the entry gate stops NEW
    #    submissions, but a previously-submitted resting LIMIT BUY (L1/L2 pullback·사다리 leg) is
    #    ALREADY at the broker and can still fill — new exposure after the red button. 구 코드는
    #    "운영자가 HTS 에서 직접 취소하라"는 CRITICAL 만 냈다(무인 방어 공백). 이제 **봇이 전량 취소를
    #    요청**하고, 취소가 확인되기 전에는 그 주문을 운명 미확정으로 잡아둔다(아래 helper).
    if kill_switch_active or daily_loss_breached:
        _cancel_resting_buys_on_halt(
            rt, ledger,
            halt_reason="kill_switch_active" if kill_switch_active else "daily_loss_breached",
            alert=alert,
        )
    else:
        ledger.kill_resting_buy_alerted = False  # 해소 -> 재발동 시 다시 취소·경고

    # G-1. STR-15 §8 시세 stale 단계(5분 경고 / 15분 신규 진입·피라미딩 정지 / 30분 운영자 호출).
    #    축 = **피드 수준**: "아무 종목이든 마지막으로 가격을 받은 뒤 흐른 시간". 심볼별 나이 축
    #    (``_note_snapshot_age``·초 단위)은 개별 포지션 관리를 멈추는 촘촘한 backstop 이고, 이쪽은
    #    "피드가 죽었다"를 잡아 **신규 노출만** 끊는다(청산 무접촉 — StaleStage.blocks_exit=False).
    #    폴링 수요가 없는 틱(snapshots 빈 dict — 보유도 후보도 없음)은 stale 이 아니라 **무관측**이라
    #    판정하지 않는다(부재를 stale 로 날조하지 않음). 임계 SSOT = risk/stale_guard.py.
    feed_stage = StaleStage.FRESH
    if snapshots and now is not None:
        # anchor 전진은 **실제로 가격을 받았을 때만** 한다. 구 코드는 ``feed_fresh_at is None``
        # (= 이 런의 첫 폴링)에도 now 를 심어, 40 분째 죽은 피드로 재기동하면 15 분 동안 FRESH
        # 를 보고했다(safety-audit S3-5 재기동 fail-OPEN 창). 나이를 모르는 상태는 "신선"이 아니라
        # **미상**이고, ``stale_stage(None)`` 이 그것을 ENTRY_FROZEN 으로 받는다(청산 무접촉).
        if any(snap is not None for snap in snapshots.values()):
            ledger.feed_fresh_at = now
        _age_min: float | None = (
            (now - ledger.feed_fresh_at).total_seconds() / 60.0
            if ledger.feed_fresh_at is not None
            else None
        )
        feed_stage = stale_stage(_age_min)
        _age_txt = f"{_age_min:.0f}m" if _age_min is not None else "미상(부팅 후 시세 0건)"
        if feed_stage.needs_operator and not ledger.feed_stale_alerted:
            ledger.feed_stale_alerted = True
            log.critical(
                "quote_feed_stale_operator_call",
                extra={"stale_minutes": _age_min, "stage": feed_stage.value},
            )
            if alert is not None:
                alert(
                    f"QUOTE FEED STALE {_age_txt} (>= {STALE_ALERT_MINUTES}m) — 신규 진입·"
                    f"피라미딩은 이미 정지 상태이고 보호 청산만 계속 동작합니다. 운영자 확인 필요"
                    f"(피드/토큰/네트워크)."
                )
        elif feed_stage is StaleStage.FRESH:
            ledger.feed_stale_alerted = False
        elif feed_stage.warns and not feed_stage.needs_operator:
            log.warning(
                "quote_feed_stale", extra={"stale_minutes": _age_min, "stage": feed_stage.value}
            )

    # B-1-6① 휴장일 인지(진입 전용): is_kr_continuous_session은 요일/시각만 본다 — 공휴일(평일 휴장)에
    # INTRADAY로 오라벨돼 닫힌 시장에 진입 주문을 시도하던 갭. 캘린더가 "휴장 확정(False)"일 때만 닫고,
    # 모름(None — paper 키 미지원/장애)은 기존 동작 유지(날조 금지). ⚠️ 배치가 계약이다(Codex HIGH):
    # 캘린더의 첫 조회는 네트워크 read(거래일당 1회, 이후 메모)라 보호청산 섹션 F **뒤**·진입 게이트 G
    # **직전**에서만 호출한다 — holiday endpoint가 스톨해도 synthetic stop/청산 실행이 지연되지 않는다.
    # session_open 소비처(gate_open·report)는 전부 이 지점 이후라 의미 동일.
    holiday_closed = False
    if (
        session_open
        and rt.trading_calendar is not None
        and rt.trading_calendar.is_open_day(trading_date.replace("-", "")) is False
    ):
        session_open = False
        holiday_closed = True  # 관측: 시간외/주말이 아니라 "캘린더가 휴장 확정"이 닫은 것

    return AssessPhaseResult(
        mtm_unrealized=mtm_unrealized,
        mtm_daily_pnl_pct=mtm_daily_pnl_pct,
        daily_loss_breached=daily_loss_breached,
        dd_breached=dd_breached,  # STR-5: 경고·관측 전용(차단·kill 입력 아님)
        equity_stale=equity_stale,
        cumulative_drawdown_pct=cumulative_drawdown_pct,
        cumulative_drawdown_measurable=_dd_measurable,
        holiday_closed=holiday_closed,
        session_open=session_open,
        stale_stage=feed_stage,
    )


def _tick_entry(
    runtime: LiveRuntime,
    rt: OrderRuntime,
    *,
    now: datetime | None = None,
    candidate_symbols: list[str],
    candidates: Sequence[CandidateItem],
    kill_switch_active: bool,
    entry_paused: bool = False,  # B-2: 운영자 pause — evaluate_gate 별도 사유(operator_entry_pause)
    blocked: frozenset[str],
    external: frozenset[str],
    expired_symbols: frozenset[str],
    snapshots: dict[str, PriceSnapshot | None],
    scheduler: ObserveScheduler | None,
    now_mono: float | None,
    session_open: bool,
    trading_disarmed: bool,
    managed: dict[str, Position],
    working_order_symbols: frozenset[str],
    holdings: tuple[Holding, ...],
    ledger: LoopLedger,
    account_equity: float,
    mtm_daily_pnl_pct: float,
    data_quality_status: str,
    trading_date: str,
    cumulative_drawdown_pct: float,
    #: 위 DD 가 실측인가(False = 미상·위 값은 차단기용 inert 0.0) — 사이징 dd 곱수 중립 판정 축.
    cumulative_drawdown_measurable: bool,
    equity_stale: bool,
    alert: Callable[[str], None] | None,
    kospi_regime_state: str | None = None,
    kosdaq_regime_state: str | None = None,
    kospi_realized_vol_pct: float | None = None,
    ladder_params: LadderParams | None = None,
    dynamic_placement_enabled: bool = True,
    ordered_symbols: set[str] | None = None,
    fire_gate: Callable[[str, str | None, str], bool] | None = None,
    scenario_state_fn: Callable[[str, str | None], ScenarioState | None] | None = None,
) -> EntryPhaseResult:
    """ENTRY phase (order_tick G/H) — verbatim 추출(flow/08 분해 step1·byte-identity).

    G 진입게이트 + H 진입제출(per candidate) + RG-M2 최종 gross 관측. order_tick에서
    동일 참조(managed·ledger) + 로컬을 받아 동작 1bit 불변. 출력은 REPORT가 읽는 5개.

    ``ordered_symbols`` (F-2 공존 직렬화): **틱-공유** 주문 심볼 집합 — 앞 페이즈(protect SELL·pyramid
    ADD·ladder leg2)의 same-tick 제출분을 포함하므로 entry 가 같은 심볼 신규 BUY 를 보류(심볼당
    in-flight 1주문·크로스-페이즈 직렬화). entry 자신의 제출분도 여기 기록. None(구 호출부)=로컬.
    """
    # G. ENTRY GATE — kill / blocked-union (incl. naked) / external AND the continuous-session
    #    window. Entry only: exits above are never gated.
    gate_decisions = {
        s: evaluate_gate(
            action=GateAction.ENTRY,
            symbol=s,
            kill_switch_active=kill_switch_active,
            entry_paused=entry_paused,  # B-2: 운영자 pause(진입만·EXIT 위 페이즈 무접촉)
            blocked_symbols=blocked,
            external_symbols=external,
        )
        for s in candidate_symbols
    }

    # H. ENTRY SUBMISSION (S5) — a would_trigger candidate runs the FULL decision path and submits
    #    ONE market BUY on an ENTER verdict, using the MTM daily P&L (live mark, not a static
    #    inject). SHADOW DEFAULT: in paper raw_rvol/atr are LIVE (KisIndicatorFeed by default) so
    #    entries fire; --no-live-indicators forces a NullIndicatorFeed (0 -> 0 orders). A symbol
    #    already managed OR with a working order is skipped (no double-entry / no concurrent dup).
    #    DEDUP within the tick (Risk Reviewer MINOR-3): the working-order set is read ONCE before
    #    this loop, so two candidate rows for the SAME symbol would both pass skip_submit and
    #    double-submit. Process each symbol at most once per tick (first row wins), independent of
    #    whether the upstream loader already dedups — order_tick must defend itself.
    entry_evals: dict[str, EntryEvalRow] = {}
    submissions: dict[str, EntrySubmissionRow] = {}
    submitted_this_tick: set[str] = set()
    # Open-position commitments for the dedup·gross hard blocks: managed positions + in-flight
    # working orders + durable open-buy intents. GROWS as BUYs are submitted within THIS tick so
    # same-tick candidates see prior submissions (a static frozenset(managed) let every candidate
    # in a tick see the same pre-submission state and all pass dedup·gross).
    # committed_open = RiskEngine open_symbols(_chk_duplicate·gross) — symbol 축(managed 는
    # 복합키라 symbol 추출·ledger.open_buys 도 복합키라 intent.symbol). 의미 무변(원칙 A 계약 유지).
    committed_open: set[str] = (
        {p.symbol for p in managed.values()}
        | set(working_order_symbols)
        | {intent.symbol for intent in ledger.open_buys.values()}
    )
    managed_symbols_entry = {p.symbol for p in managed.values()}
    # 공존 B: dedup 의 (symbol, strategy) 복합키 축 = 관리 setup + in-flight open-BUY setup 복합키.
    # RiskEngine 이 이 집합으로 (symbol, strategy) dedup 을 집행(같은 종목 다른 setup 공존 허용).
    # committed_open(symbol 축) 과 병렬 grow — 같은 틱 제출분으로 성장(managed_key·open_buy_key 는 복합키).
    committed_setup_keys: set[str] = (
        {_position_key(p) for p in managed.values()}
        | set(ledger.open_buys)
    )
    # 공존 B: 이 setup 이 이미 관리 중인가(setup 단위 managed 게이트 — symbol 아닌 복합키). 관리 setup 만
    # 재진입 skip 하고 같은 종목의 다른 setup 은 통과(working_order_symbols 직렬화가 별도로 심볼당 1주문 보장).
    managed_setup_keys_entry = {_position_key(p) for p in managed.values()}
    # 공존 B 직렬화(F-2 틱-공유): 이번 틱에 이미 주문이 나간 심볼 — working_order_symbols(틱-시작 스냅샷)에
    # 없는 same-tick 제출분을 심볼 단위로 차단(심볼당 in-flight 1주문 = 귀속 결정론). caller(order_tick)가
    # 넘기는 공유 집합은 앞 페이즈(protect SELL·pyramid ADD·ladder leg2) 제출분을 포함 — entry 로컬이었던
    # 구판은 크로스-페이즈 제출을 못 봐 2번째 BUY 가 나갈 수 있었다(F-2). 첫 setup 체결 후 다음 틱 재평가.
    symbols_ordered_this_tick: set[str] = (
        ordered_symbols if ordered_symbols is not None else set()
    )
    # R2-b: 이미 커밋된 포트폴리오 총 open-risk = Σ over managed of qty_open*per_share_risk (진입 시 각
    # 포지션이 감수한 -1R 손실의 합). 틱-상수(managed 는 틱 내 성장 안 함 — 체결은 deferred). RiskEngine
    # 이 이번 제안의 리스크를 더해 heat cap 을 집행(_chk_portfolio_heat). R3-s2 L3: in-flight/resting
    # open BUY 도 committed 리스크로 편입 — 리스크 커밋 시점은 체결이 아니라 제출 시점(resting LIMIT 은
    # 언제든 체결 가능). 계획 리스크 = (commit_price - stop_loss) * qty. commit_price 부재(구 레거시
    # intent) = 0 기여(날조 금지·하위호환). shadow 의 committed heat(보유 + resting + plan leg)와 대칭.
    open_risk_krw = _committed_open_risk_krw(managed, ledger)
    expired_skipped: list[str] = []
    for candidate in candidates:
        if candidate.symbol in submitted_this_tick:
            continue  # already evaluated this symbol this tick — no duplicate submission
        submitted_this_tick.add(candidate.symbol)
        # C1 (만료 후보 진입 차단): 만료된 스캔 근거로는 신규 진입을 평가하지 않는다(보유 포지션 관리는
        # 별개로 계속). expired_symbols는 위에서 effective_now 기준 1회 산출한 단일 소스(만료 후보는
        # 폴 예산도 소모하지 않음 — invariant #3). EXPIRED 스캔으로 진입하던 갭(감사 D1-#2) 차단.
        if candidate.symbol in expired_symbols:
            expired_skipped.append(candidate.symbol)
            continue
        # P2-2: an UNPOLLED candidate (budget did not select it this tick) is skipped WITHOUT touching
        # its schedule — `snapshots` simply has no entry for it. It must NOT be recorded as a fetch
        # failure (it was never fetched; that would wrongly back its cadence off). Mirrors observe_once's
        # `sym not in snapshots` guard. With NO scheduler every candidate IS in `snapshots`, so this
        # never fires (uniform back-compat).
        if candidate.symbol not in snapshots:
            continue
        snap = snapshots[candidate.symbol]
        if snap is None or not snap.has_finite_price():
            # POLLED but no usable price (transient gap): record a fetch failure so the scheduler backs
            # its cadence off instead of re-hammering it next tick (invariant #5, observe_loop parity).
            if scheduler is not None and now_mono is not None:
                scheduler.record(
                    candidate.symbol, tier=Tier.COLD, family=candidate_family(candidate),
                    proximity=None, now=now_mono, fetch_ok=False,
                )
            continue  # cannot evaluate an entry without a price
        gate_open = gate_decisions[candidate.symbol].allowed and session_open
        # 공존 B: primary + 2차 setup 을 각각 독립 평가·진입한다(shadow observe/_run_shadow_step 미러·parity).
        #  · primary = select_primary_playbook(sleeve-aware·override=None → 내부에서 동일 파생) — 단일-playbook
        #    ·비스윙 후보는 byte-identical. VI observe·scheduler.record 는 primary 만(record_side_effects=True).
        #  · 2차 = eligible_setup_playbooks(PLAYBOOK_ORDER canonical·결정론 SSOT) 중 primary 제외 — 각
        #    primary_override 로 재평가(record_side_effects=False·이중 기록 방지). entry_evals 는 심볼 키(관측
        #    축)라 primary eval_row 로 기록(대시보드 하위호환).
        _eligible = eligible_setup_playbooks(candidate)
        _primary_pb = select_primary_playbook(
            _eligible or candidate.allowed_playbooks, style=candidate.style
        )
        _secondary_pbs = [pb for pb in _eligible if pb != _primary_pb]
        # (setup_override, record_side_effects): primary(override=None → 내부 select_primary_playbook) 먼저.
        _setups: list[tuple[str | None, bool]] = [(None, True)]
        _setups.extend((pb, False) for pb in _secondary_pbs)
        for setup_pb, _record_se in _setups:
            # B-1-4 trading arm: when disarmed (REQUIRE_TRADING_ARM on + no fresh arm) every candidate is
            # still EVALUATED (entry_evals populated for observability) but submits NOTHING — the same
            # evaluate-don't-submit path the managed/working-order skip uses. Exits/management already ran
            # in section F (never arm-gated). A normal restart re-reads the arm; an expired arm disarms on
            # the next tick.
            # 공존 B: managed 게이트 = **setup 단위**(이 (symbol, strategy) 가 이미 관리 중이면 skip — 같은
            # 종목의 다른 setup 은 통과). working_order 게이트 = **symbol 단위**(직렬화 — 심볼당 in-flight
            # 1주문). symbols_ordered_this_tick = 이번 틱 방금 제출분(working_order_symbols 스냅샷 미포함분).
            # setup 축 playbook = 2차면 setup_pb·primary(override=None)면 _primary_pb(내부 파생과 동일).
            # 그 전략이 미등록/미분류면 setup 복합키 미상 → symbol 단위 managed 폴백(byte-identical).
            _gate_pb = setup_pb if setup_pb is not None else _primary_pb
            _setup_spec = resolve_strategy(_gate_pb) if _gate_pb is not None else None
            _setup_key = (
                make_position_key(candidate.symbol, _setup_spec.strategy_id)
                if _setup_spec is not None else None
            )
            _managed_gate = (
                _setup_key in managed_setup_keys_entry if _setup_key is not None
                else candidate.symbol in managed_symbols_entry
            )
            skip_submit = (
                trading_disarmed
                or _managed_gate
                or candidate.symbol in working_order_symbols
                or candidate.symbol in symbols_ordered_this_tick  # 직렬화: 방금 제출한 심볼
            )
            # RG-M2: committed gross BEFORE this setup (bot-owned held inventory + open BUYs so far).
            # Recomputed each iteration from the authoritative ledger.open_buys, which GROWS as BUYs are
            # submitted within the tick — so the (N+1)th setup's gross cap accounts for the N already
            # committed this tick (the committed_open same-tick GROW pattern, applied to notional).
            # holdings is the tick-start balance (constant within the tick; deferred fills land next
            # tick), so only the open-BUY leg grows here. The proposed setup is NEW
            # (duplicate/skip-guarded) so it is NOT yet held nor in open_buys; the RiskEngine adds its
            # proposed notional.
            # compute_gross_exposure 는 open_buys 키를 symbol 로 써 held vs open-BUY 를 심볼당 MAX 로 dedup
            # 하므로(portfolio gross 규약·이원화 금지) symbol-keyed 뷰를 넘긴다(capital_accounting 무접촉).
            gross_krw = compute_gross_exposure(
                holdings, external,
                {intent.symbol: intent for intent in ledger.open_buys.values()},
                snapshots, ledger.last_price,
            ).gross_krw
            try:
              eval_row, submission = _evaluate_and_submit_entry(
                runtime, rt, candidate, snap, gate_open,
                now=now,
                open_symbols=frozenset(committed_open),
                ledger=ledger,
                skip_submit=skip_submit,
                account_equity=account_equity,
                kill_switch_active=kill_switch_active,
                daily_pnl_pct=mtm_daily_pnl_pct,
                data_quality_status=data_quality_status,
                trading_date=trading_date,
                cumulative_drawdown_pct=(
                    cumulative_drawdown_pct if cumulative_drawdown_measurable else None
                ),
                gross_exposure_krw=gross_krw,
                open_risk_krw=open_risk_krw,  # R2-b committed open-risk — 같은 틱 제출분으로 성장(루프 하단 grow)
                # C8: live equity 소싱 실패(live_equity=None) + 양수 fallback이면 신규 진입 PAUSE. 같은
                # equity_stale가 위 C8 CRITICAL alert도 발화 → alert(가시성) + block(리스크 제거) 단일 소스.
                equity_source_stale=equity_stale,
                alert=alert,
                scheduler=scheduler,  # P2-2: record this polled candidate's tier (fetch_ok=True) for cadence
                now_mono=now_mono,
                kospi_regime_state=kospi_regime_state,  # P3 레짐x전략 배수 입력
                kosdaq_regime_state=kosdaq_regime_state,  # 안 B: board=KOSDAQ 후보 라우팅용
                kospi_realized_vol_pct=kospi_realized_vol_pct,  # P3 vol-targeting 입력
                ladder_params=ladder_params,  # 사다리 배분·버퍼(shadow 와 단일 소스)
                dynamic_placement_enabled=dynamic_placement_enabled,  # 동적 배치 env 스위치
                primary_override=setup_pb,  # 공존 B: 이 setup(playbook)으로 평가·진입(None=primary)
                record_side_effects=_record_se,  # primary 패스만 VI/scheduler 기록
                open_setup_keys=frozenset(committed_setup_keys),  # (symbol, strategy) dedup 축
                fire_gate=fire_gate,  # S5-4 entry ledger(fire-after-save·재발주 차단·None=기존 거동)
                scenario_state_fn=scenario_state_fn,  # W1-C1: 리테스트 emission 강등 리더(None=미배선)
              )
            except UnsupportedScenarioSetup as exc:
                # observe 루프와 같은 규율 — 셋업 projection 불가 후보는 건너뛴다(주문 0·루프 생존).
                log.warning(
                    "candidate_setup_unsupported_skip",
                    extra={"symbol": candidate.symbol, "detail": str(exc)},
                )
                continue
            # entry_evals 는 심볼 키(관측 축 불변) — primary(첫 setup)의 eval_row 만 기록(대시보드 하위호환).
            if _record_se:
                entry_evals[candidate.symbol] = eval_row
            # submissions 도 심볼 키 — 실제 주문이 나간 setup 의 submission 을 우선 기록(no_submit 이 실주문을
            # 덮지 않게: 이미 submitted=True 가 있으면 유지). 공존은 직렬화라 틱당 최대 1 실주문/심볼.
            if submission is not None and (
                candidate.symbol not in submissions
                or (submission.submitted and not submissions[candidate.symbol].submitted)
            ):
                submissions[candidate.symbol] = submission
            # Re-sync the open commitments from the authoritative durable intent ledger: _submit_entry_buy
            # records an open-buy intent BEFORE the broker call, so an ACKed BUY *and* a submit-error /
            # UNKNOWN one both land in ledger.open_buys. Counting from open_buys (not just submission.
            # submitted) means an UNKNOWN BUY is treated as a commitment too — never assumed flat — so the
            # NEXT setup this tick is still bounded by dedup·gross. Monotonic within
            # the tick (fills are deferred to a later reconcile, so open_buys only grows here).
            committed_open |= {intent.symbol for intent in ledger.open_buys.values()}
            # 공존 B: 복합키 축(dedup)도 같은 틱 제출분으로 성장 — open_buys 키가 이미 복합키다.
            committed_setup_keys |= set(ledger.open_buys)
            # 공존 B 직렬화: 이 setup 이 실제 주문을 냈으면(submitted 또는 UNKNOWN submit_error) 심볼을 마킹 →
            # 같은 틱 다음 setup 은 working 게이트로 skip(심볼당 in-flight 1주문·귀속 결정론). ledger.open_buys
            # 에 이 심볼 intent 가 생겼는지로 판정(제출/에러 both durable) — no_submit(게이트 REJECT)은 미마킹.
            if submission is not None and any(
                intent.symbol == candidate.symbol for intent in ledger.open_buys.values()
            ):
                symbols_ordered_this_tick.add(candidate.symbol)
        # 통합검수 F-1(2026-07-06·S2): heat 분자도 같은 틱 제출분으로 성장시킨다 — dedup
        # (committed_open)·gross(매 이터레이션 재계산)와 동형 grow. 이게 없으면 같은 틱의 후보 N개가
        # 전원 "기존 committed + 자기 리스크"만 보고 통과해 heat cap 을 합산 초과(R3-s2 L3 의
        # "커밋 시점 = 제출 시점" 취지와 자기모순·다음 틱 자기치유였던 bounded 갭을 원천 폐쇄).
        open_risk_krw = _committed_open_risk_krw(managed, ledger)

    # Surface stale-scan state: candidates are loaded once at boot and frozen, so they expire as the
    # day runs on. A per-symbol DEBUG line is invisible at INFO and repeats every tick for the same
    # frozen candidates; aggregate once per tick instead so an operator who sees "all candidates
    # expired" knows entries stopped because the scan went stale, not because of a code fault
    # (Codex safety audit MINOR — silent expiry drop).
    if expired_skipped:
        log.info(
            "candidates_expired_skipped",
            extra={"count": len(expired_skipped), "symbols": expired_skipped},
        )

    # SH-3.6 1단계(관측 전용·trade-inert): 이 틱의 진입 단계 유지율 분모를 영속한다. 위 루프가 이미
    # 만든 관측 dict 만 읽고(재평가 0·추가 API 콜 0), 결정·제출이 전부 끝난 뒤 1회 호출된다.
    # 기록 실패는 record_entry_funnel 안에서 삼켜지고 사유만 로거로 남는다(틱 무차단).
    # 축 계약(집계 해석 시 필수): 둘 다 **심볼 키**다 — entry_evals 는 primary setup 만(공존 B 2차 setup 은
    # setup_evals 축이라 여기 없음), submissions 는 진입 평가까지 **도달한** 후보만(미-arm/skip_submit 은
    # submission None 이라 미포함). 즉 entry_gate 의 분모는 "armed 후보", activation/entry_confirm 의
    # 분모는 "이 틱에 평가된 후보"다(서로 다른 분모 — 단계별 r 은 자기 분모로만 읽는다).
    record_entry_funnel(
        rt.gate_funnel,
        evals=entry_evals.values(),
        submissions=submissions.values(),
        trading_date=trading_date,
        source="order",
        run_id=runtime.run_id,
    )

    # RG-M2 OBSERVATION — final committed gross this tick (bot-owned held inventory + surviving open
    # BUYs, after the entry submissions + the open-buy prune above). pct against the live equity
    # (0 when equity unsourced -> inert, no fabricated mark). This is the same computation the
    # entry-loop cap uses, evaluated once more post-submission for the report (Stage A; cap is B).
    gross = compute_gross_exposure(
        holdings, external,
        {intent.symbol: intent for intent in ledger.open_buys.values()},
        snapshots, ledger.last_price,
    )
    gross_exposure_pct = (
        gross.gross_krw / account_equity * 100.0
        if account_equity > 0 and math.isfinite(account_equity)
        else 0.0
    )

    return EntryPhaseResult(
        gate_decisions=gate_decisions,
        entry_evals=entry_evals,
        submissions=submissions,
        gross=gross,
        gross_exposure_pct=gross_exposure_pct,
    )


def _tick_pyramid_add(
    runtime: LiveRuntime,
    rt: OrderRuntime,
    *,
    pyramid_adds: dict[str, PyramidAddIntent],
    managed: dict[str, Position],
    holdings: tuple[Holding, ...],
    external: frozenset[str],
    blocked: frozenset[str],
    snapshots: dict[str, PriceSnapshot | None],
    ledger: LoopLedger,
    kill_switch_active: bool,
    entry_paused: bool = False,  # B+: 운영자 pause — pyramid ADD(노출 증량) 동결(kill 게이트 대칭)
    session_open: bool,
    daily_loss_breached_flag: bool,
    # STR-15 §8: 시세 stale >= 15분 = 신규 노출(진입·피라미딩·사다리 leg) 정지. 청산 무접촉.
    stale_entry_frozen: bool = False,
    account_equity: float,
    working_order_symbols: frozenset[str],
    trading_date: str = "",
    persist_state: Callable[[], None] | None = None,
    alert: Callable[[str], None] | None = None,
    ordered_symbols: set[str] | None = None,
) -> dict[str, PyramidAddSubmissionRow]:
    """M-4 피라미딩 ADD 제출 페이즈 — PROTECT 가 캡처한 ADD intent 에 진입-리스크 게이트를 적용해 제출한다.

    ``ordered_symbols`` (F-2 공존 직렬화): 틱-공유 주문 심볼 집합 — 이 틱에 이미 주문(protect SELL 등)이
    나간 심볼의 ADD 를 보류(확인)하고, 이 페이즈의 실제 add BUY 를 기록해 이후 페이즈(ladder/entry)가
    같은 심볼을 보류한다(심볼당 in-flight 1주문·working_order_symbols 는 틱-시작 스냅샷이라 못 보는
    same-tick 제출분을 이 집합이 메움). None(구 호출부/단독 테스트)=로컬(byte-identical).

    ASSESS(daily-loss/DD/session) **뒤** 실행 — ADD 는 신규 노출 증가라 진입과 동급 게이트를 받는다
    (EXIT-always-allowed 와 반대). 게이트(shadow ``_apply_pyramid_add`` no-ADD 와 동형 + live 구조 게이트):
      * kill_switch_active → no_submit(신규 노출 금지)
      * daily-loss / cumulative-DD breach → no_submit(shadow ``_entry_risk_gate_blocked`` 동형)
      * ¬session_open(휴장/시간외) → no_submit(닫힌 시장 진입 금지)
      * blocked(naked/reconcile/boot) OR external 심볼 → no_submit
      * working SELL/BUY 존재 → no_submit(보호청산 in-flight·이중 add 금지·SELL↔BUY 공존 금지)
      * 해소 안 된 add 마커 존재 → no_submit(멱등 키 — 직전 add 의 운명 미확정 = 이중 add 구조 차단·S2)
      * projected gross(현 committed + add notional) > cap → no_submit(과노출)
      * fill 확정 전 current_stop 기준 추가 위험을 포함한 projected heat >= cap → no_submit
    통과하면 **마커 durable persist 후** ONE MARKET BUY 를 제출(``_submit_pyramid_add``). S2 크래시-윈도우
    폐쇄: 마커는 broker 콜 前 ``persist_state()`` 로 **즉시 durable**(진입 open_buys 는 end-of-tick persist
    로 충분[lost-intent → HALT fail-closed]이나 add 는 lost-marker = fail-OPEN[재발화 = 이중 매수]라 즉시
    쓰기가 강제 — 비대칭 명시). persist 실패(OSError) → 마커 롤백 + no_submit(fail-safe: durable 증거 없이
    브로커 주문 금지). persist_state=None(구 호출부/단일틱 테스트) → 마커는 in-memory 만(멱등 게이트는
    작동·크래시 방어는 run_order_loop 배선에서만 완전). ACK 후에도 마커를 유지하고, 후속 balance
    delta가 부분/전량 체결을 증명할 때만 grow한다. 제출 실패(submit_error)도 마커를 유지해
    never-assumed-flat·재발화 차단을 보존한다. fill 확정 전에는 스탑 상향을 가정하지 않고
    ``add_qty * (price-current_stop)``를 임시 committed heat로 더해 제출 직전 cap을 다시 집행한다.
    """
    submissions: dict[str, PyramidAddSubmissionRow] = {}
    if ordered_symbols is None:
        ordered_symbols = set()  # F-2: 구 호출부/단독 테스트 — 로컬(byte-identical)
    if not pyramid_adds:
        return submissions
    # 현 committed gross(보유 + open BUY intent) — 진입 페이즈와 동일 소스. add notional 을 더해 cap 판정.
    # open_buys 는 복합키라 symbol-keyed 뷰로(capital_accounting 심볼당 MAX dedup 규약).
    base_gross = compute_gross_exposure(
        holdings, external,
        {intent.symbol: intent for intent in ledger.open_buys.values()},
        snapshots, ledger.last_price,
    ).gross_krw
    for symbol in sorted(pyramid_adds):
        intent = pyramid_adds[symbol]
        # 게이트(진입과 동급·EXIT 과 반대). 순서: kill → 일손실 → stale → session → blocked/external
        # → working. 누적 DD 는 **차단 축이 아니다**(STR-5 `STRATEGY.md` §8): 신규 진입도 DD 로 막지
        # 않으므로 ADD/leg 만 막으면 "가진 계획을 완성하지 않고 새 이름으로 회전"을 유도하는 비대칭이
        # 된다(safety-audit). 감쇠는 사이저 dd 곱수 0.5×, 기록은 회고 의제 원장이 맡는다.
        reason: str | None = None
        if kill_switch_active:
            reason = "kill_switch_active"
        elif entry_paused:
            reason = "operator_entry_pause"  # B+: 운영자 pause = ADD 보류(측정에서 kill 과 구분)
        elif daily_loss_breached_flag:
            reason = "daily_loss_breached"
        elif stale_entry_frozen:
            # STR-15 §8: 시세 stale >= 15분 = 신규 진입·**피라미딩** 정지(스탑 신호 부재 상태에서
            # 증량 금지). 청산은 이 게이트를 지나지 않는다.
            reason = "quote_feed_stale"
        elif not session_open:
            reason = "session_closed"
        elif symbol in ledger.pyramid_add_markers:
            reason = "add_marker_pending"
        elif symbol in blocked or symbol in external:
            reason = "symbol_blocked"
        elif symbol in working_order_symbols or symbol in ordered_symbols:
            # F-2: ordered_symbols = same-tick 제출분(protect SELL 등 — 틱-시작 working 스냅샷 미포함).
            reason = "working_order_on_symbol"  # SELL(보호 in-flight) 또는 BUY(이중 add) — 공존 금지
        else:
            add_notional = intent.price * intent.add_qty
            projected_pct = (
                (base_gross + add_notional) / account_equity * 100.0
                if account_equity > 0 and math.isfinite(account_equity)
                and math.isfinite(add_notional)
                else 0.0
            )
            if account_equity > 0 and gross_exposure_breached(
                projected_pct, rt.risk_engine.params.max_gross_exposure_pct
            ):
                reason = f"gross_cap:{projected_pct:.1f}%>{rt.risk_engine.params.max_gross_exposure_pct:.1f}%"
            _owner = _position_for_setup(managed, symbol, intent.strategy_id)
            if reason is None and _owner is not None:
                _position = _owner[1]
                _committed_heat = _committed_open_risk_krw(managed, ledger)
                _proposed_risk = intent.add_qty * max(
                    0.0, intent.price - _position.current_stop
                )
                _heat_pct = (
                    (_committed_heat + _proposed_risk) / account_equity * 100.0
                    if account_equity > 0 and math.isfinite(account_equity) else 0.0
                )
                if account_equity > 0 and portfolio_heat_breached(
                    _heat_pct, rt.risk_engine.params.portfolio_heat_limit_pct
                ):
                    reason = (
                        f"portfolio_heat:{_heat_pct:.2f}%"
                        f">={rt.risk_engine.params.portfolio_heat_limit_pct:.2f}%"
                    )
                    if rt.deny_ledger is not None:
                        rt.deny_ledger.record(build_deny_record(
                            symbol=symbol,
                            trading_date=trading_date,
                            source="order",
                            action="BLOCK",
                            reason=reason,
                            hard_block="PORTFOLIO_HEAT",
                            playbook=intent.strategy_id,
                            would_trigger=True,
                            features={"committed_heat_krw": _committed_heat,
                                      "proposed_risk_krw": _proposed_risk,
                                      "heat_pct": _heat_pct, "scale_in": "pyramid"},
                        ))
        if reason is not None:
            log.info(
                "pyramid_add_gated",
                extra={"symbol": symbol, "reason": reason, "add_qty": intent.add_qty},
            )
            submissions[symbol] = PyramidAddSubmissionRow(
                symbol=symbol, submitted=False, action="no_submit", reason=reason,
                qty=intent.add_qty,
            )
            continue
        # S2 폐쇄: broker 콜 前 durable 멱등 마커. ①기록 ②즉시 persist(실패 → 롤백+no_submit — durable
        # 증거 없이 브로커 주문 금지) ③제출 ④grow 적용 시 해소(end-of-tick 원자 save 가 grown+해소 동반).
        # 공존 B: ADD 대상 setup 복합키 = intent.strategy_id 로 정확 해석(같은 종목 2 setup 공존 시 어느
        # setup 에 add 하는지). strategy_id 부재(레거시)면 symbol 유일키 resolver 폴백(오늘 1:1).
        _add_key = (
            make_position_key(symbol, intent.strategy_id)
            if intent.strategy_id is not None
            and make_position_key(symbol, intent.strategy_id) in managed
            else _managed_key_for_symbol(managed, symbol)
        )
        if _add_key is None:
            continue  # 방어: 이 심볼의 managed 포지션이 사라짐(pop) — add 불가
        position = managed[_add_key]
        # STR-4(`STRATEGY.md` §7-1): **피라미딩 커밋 前 미체결 사다리 leg 전량 회수**. 하단 rung
        # (armed leg2/leg3)의 잔여 리스크와 상단 추가 리스크가 동시에 커밋되면 계획 총 리스크가 1R 을
        # 넘는다(계획 리스크는 포지션당 단일 원장으로 예약). 회수 대상 = 이 add 가 향하는 **그 setup**
        # 의 트리거만(같은 심볼 공존 setup 은 자기 1R 예산을 따로 가진다). disarm 은 아래 멱등 마커와
        # **같은 persist 호출**로 durable 화되므로 "회수 없이 add 만 제출된" 중간 상태가 남지 않는다.
        # 회수 키: intent 의 strategy_id 가 비었으면(레거시 intent) **대상 포지션의** strategy_id 로
        # 좁힌다. 둘 다 None 일 때만 symbol 전체 — 그 경우는 공존 setup 자체가 없다(복합키 미배선).
        # 구 거동은 intent.strategy_id 가 None 이면 같은 심볼의 **타 setup 사다리까지** 회수했다.
        _reap_strategy_id = (
            intent.strategy_id if intent.strategy_id is not None else position.strategy_id
        )
        _reaped_legs = {
            k: t for k, t in ledger.ladder_triggers.items()
            if t.symbol == symbol
            and (_reap_strategy_id is None or t.strategy_id == _reap_strategy_id)
        }
        for _rk in _reaped_legs:
            del ledger.ladder_triggers[_rk]
        if _reaped_legs:
            log.info(
                "pyramid_arm_ladder_leg_reaped",
                extra={
                    "symbol": symbol, "triggers": sorted(_reaped_legs),
                    "strategy_id": _reap_strategy_id, "add_qty": intent.add_qty,
                },
            )
        ledger.pyramid_add_markers[symbol] = PyramidAddMarker(
            symbol=symbol, add_qty=intent.add_qty, price=intent.price,
            expected_pyramid_count=position.pyramid_count + 1,
            orig_qty_open=position.qty_open,
            orig_entry_price=position.entry_price,
            trading_date=trading_date, run_id=runtime.run_id, created_at_utc=utc_now_iso(),
            strategy_id=intent.strategy_id,  # 공존 B: boot 회복 grow 의 setup 복합키 축
        )
        if persist_state is not None:
            try:
                persist_state()
            except OSError as exc:
                del ledger.pyramid_add_markers[symbol]  # durable 실패 → 마커 롤백(미제출이라 안전)
                # 사다리 leg 회수도 같은 롤백 단위다: 브로커 콜이 나가지 않았는데 armed leg 만
                # 사라지면 계획된 하단 rung 이 조용히 증발한다(비원자적 부분 적용).
                ledger.ladder_triggers.update(_reaped_legs)
                log.critical(
                    "pyramid_marker_persist_failed",
                    extra={"symbol": symbol, "error": repr(exc)},
                )
                if alert is not None:
                    alert(
                        f"pyramid add {symbol}: marker persist failed ({exc}) — add SKIPPED this "
                        f"tick (no durable in-flight evidence, no broker order). Check the state disk."
                    )
                submissions[symbol] = PyramidAddSubmissionRow(
                    symbol=symbol, submitted=False, action="no_submit",
                    reason="marker_persist_failed", qty=intent.add_qty,
                )
                continue
        sub = _submit_pyramid_add(runtime, rt, intent, alert=alert)
        submissions[symbol] = sub
        if sub.submitted:
            ledger.pyramid_add_markers[symbol] = replace(
                ledger.pyramid_add_markers[symbol],
                broker_order_no=sub.broker_order_no,
                org_no=sub.org_no,
            )
            if persist_state is not None:
                persist_state()
        # F-2 직렬화: 실제 broker 콜이 나갔으면(체결 확정 submitted 또는 운명 미상 submit_error) 틱-공유
        # 집합에 기록 — 이후 페이즈(ladder/entry)가 같은 틱 이 심볼 신규 매수를 보류(심볼당 in-flight 1).
        if sub.submitted or sub.action == "submit_error":
            ordered_symbols.add(symbol)
        # ACK proves broker acceptance only. Keep the original Position and durable marker unchanged;
        # the next SYNC balance poll applies any attributable fill delta via
        # ``_reconcile_scale_in_markers``. This prevents phantom qty/average/stop mutation when an
        # accepted MARKET order is delayed, partially filled, rejected later, or never filled.
    return submissions


def _tick_ladder(
    runtime: LiveRuntime,
    rt: OrderRuntime,
    *,
    managed: dict[str, Position],
    holdings: tuple[Holding, ...],
    external: frozenset[str],
    blocked: frozenset[str],
    snapshots: dict[str, PriceSnapshot | None],
    ledger: LoopLedger,
    kill_switch_active: bool,
    session_open: bool,
    daily_loss_breached_flag: bool,
    # STR-15 §8: 시세 stale >= 15분 = 신규 노출(진입·피라미딩·사다리 leg) 정지. 청산 무접촉.
    stale_entry_frozen: bool = False,
    account_equity: float,
    working_order_symbols: frozenset[str],
    ladder_params: LadderParams,
    reap_params: ReapParams,
    trading_date: str = "",
    persist_state: Callable[[], None] | None = None,
    alert: Callable[[str], None] | None = None,
    ordered_symbols: set[str] | None = None,
    candidates_by_key: dict[str, CandidateItem] | None = None,
    fire_gate: Callable[[str, str | None, str], bool] | None = None,
    now: datetime | None = None,
) -> dict[str, LadderLegSubmissionRow]:
    """사다리 leg2 합성 트리거 페이즈 — armed leg2 를 관측가 대조로 체결/앞당김/reap 한다(shadow
    ``consider_plan_key`` 의 leg1-filled 이후 부분과 **판정 동형**·같은 순수 primitive 재사용).

    ``ordered_symbols`` (F-2 공존 직렬화): 틱-공유 주문 심볼 집합 — same-tick 제출분(protect SELL·pyramid
    ADD)의 심볼 leg2 를 보류(확인)하고 이 페이즈의 leg2 BUY 를 기록(entry 페이즈가 보류). None=로컬.

    ``candidates_by_key`` (W1-C2·F2): 이번 틱 frozen candidates 의 **(symbol, strategy_id) 복합키**
    →후보 뷰(``setup_candidate_map`` — 공존 setup 이 각자 자기 후보로만 판정되도록 트리거 복합키로
    키잉·symbol first-wins 오주입 차단[grok/codex S2]). 6b) pre-touch 셋업 무효화 게이트의 입력
    (``evaluate_candidate_invalidation`` 함수 SSOT 공유 — trigger_ref 입력은 entry veto 와 상이).
    None(구 호출부/단독 테스트)·키 미존재(스캔 드랍/전략 불일치) = 게이트 skip(fail-open·기존 거동
    byte-identical).

    ASSESS(daily-loss/DD/session) **뒤**·ENTRY 페이즈 前에 실행 — leg2 = 신규 노출 증가라 진입-리스크
    게이트를 받는다(EXIT-always-allowed 와 반대·피라미딩 ADD 동형). 각 armed 심볼(``ledger.ladder_triggers``)
    처리 순서(shadow consider_plan_key 미러):
      1) leg1 position 소멸(전량청산: stop/tp/eod/anticipatory) → leg2 disarm(reap ①).
      2) position state ≠ INITIAL_RISK(TP1 등 stop 상향) → leg2 disarm(reap ②·미체결 leg 소멸).
      2b) arm_breakeven 래칫: current_stop >= leg2 계획가(경계 == 포함) → leg2 disarm
         (stop_ratchet_above_leg2 — 사다리 전제 소멸·shadow consider_plan_key 3b 공동 게이트).
      3) blind(가격 결손) → 보류(no-op·다음 priced 틱).
      4) VOLUME_GONE(rvol < floor) → disarm(shadow X-4·SUPPORT_LOST 는 fill-before-stop 편향으로 leg2
         pending 에 **비적용** — shadow consider_plan_key 와 동일 규약).
      5) leg2 체결(price <= leg2_price·터치): 게이트 통과 시 마커 durable → MARKET BUY → grow(rebuild
         수학) → 트리거 disarm(C4a: leg3 보유 시 rearm — leg3 승격·다음 틱부터 같은 기계가 3차 rung 처리.
         shadow 는 gap-through 시 한 패스에 전 leg 체결하나 live 는 심볼당 틱당 1주문 직렬화[F-2]라 rung 당
         1틱 — 기존 leg1[브로커 LIMIT]/leg2 순차와 동일한 구조적 편차·정직 표기). gap-through
         (price<=plan_stop)도 leg2 를 먼저 체결(shadow fill-through 규약 — invalidation reap 을 체결보다
         선행하면 gap-through 손실 trade 를 cohort 에서 삭제해 상방 편향).
      6) PLAN_INVALIDATED(price <= plan_stop): 체결 평가 후에도 남은 미체결 leg 에만(leg2>plan_stop 이므로
         정상 도달 안 함 — 5)가 이미 체결·defense-in-depth) → disarm. W1-C2(B안): reap 로그에 그 틱의
         무효화 fired 토큰을 스탬프(기록만·fill 억제 0·reason 어휘 불변).
      6b) SETUP_INVALIDATED(W1-C2 A안·**pre-touch 한정**): 여기 도달 = price > leg2_price(5 가 touch 를
         전부 continue) — 대기 중 셋업 thesis 가 확정 INVALIDATED(entry veto 와 같은 SSOT
         evaluate_candidate_invalidation·같은 틱 snap/raw_rvol)면 armed leg2 를 걷는다(reap·트레이더의
         "2차 지정가 걷기" 동형). SKIPPED/uncertain·candidate 부재 = 통과(fail-open). leg1 position·
         스탑 무접촉(non-destructive). 체결(5)·gap-through semantics 무변경 = fill-before-stop 불변식
         보존 — 6)의 "체결 평가 후에도 남은 미체결 leg" 문구와 정합: 이 게이트는 체결 평가가 시작되지
         않은 **터치 전 대기 상태**의 철회다(체결 삭제 아님). 7) early 보다 앞 = 죽은 셋업 조기체결 차단.
      7) 2차 앞당김(전부 AND): p∈(leg2,leg1) ∧ 50% 침투 ∧ 2연속 상승 ∧ rvol>=early_rvol_min → 관측가 조기
         체결(qty_early 재계산·<1주 skip). 추적 상태(min/prev)는 매 priced 틱 갱신(durable).

    S2 크래시-윈도우 폐쇄(피라미딩 마커 기계 재사용·별도 dict ``ladder_leg2_markers``): 게이트 통과 후 broker
    콜 前 마커 durable persist(실패 → 롤백+no_submit). grow 적용 → 마커+트리거 해소(end-of-tick 원자 save).
    submit_error → 마커 유지(never assumed flat·재발화 차단). marker_pending 게이트 = 직전 leg2 운명 미확정 =
    이중 매수 벡터 차단. 사전 계획된 미체결 rung도 committed heat에 포함하고, 제출 직전
    현재 portfolio heat cap을 다시 검사해 경계 도달/초과 시 deny한다.
    """
    submissions: dict[str, LadderLegSubmissionRow] = {}
    if ordered_symbols is None:
        ordered_symbols = set()  # F-2: 구 호출부/단독 테스트 — 로컬(byte-identical)
    if not ledger.ladder_triggers:
        return submissions
    # open_buys 는 복합키라 symbol-keyed 뷰로(compute_gross_exposure 는 키를 symbol 버킷으로 써 held vs
    # open-BUY 를 심볼당 MAX 로 dedup — 복합키 그대로 넘기면 held bare 와 별개 버킷 = 이중계상·v3-safety S2).
    base_gross = compute_gross_exposure(
        holdings, external,
        {intent.symbol: intent for intent in ledger.open_buys.values()},
        snapshots, ledger.last_price,
    ).gross_krw
    # trig_key = ladder_triggers 의 dict 키(복합키·del/replace 용). symbol = trig.symbol(broker/피드 축·
    # snapshots·rvol·submissions·leg2 marker[symbol-keyed]). 공존 B: trig_key 가 곧 이 사다리 setup 의
    # (symbol, strategy) 복합키(slice A) → position 을 그 복합키로 조회(같은 종목 2 setup 공존 시 정확한
    # leg1 position). 키 skew(레거시 strategy None position vs 복합키 트리거)면 symbol 유일키 resolver 폴백
    # (manage 루프 self-heal 철학·byte-identical). ladder_leg2_markers 는 in-flight 주문 마커라 symbol-keyed.
    for trig_key in sorted(ledger.ladder_triggers):
        trig = ledger.ladder_triggers[trig_key]
        symbol = trig.symbol
        _pmkey = trig_key if trig_key in managed else _managed_key_for_symbol(managed, symbol)
        position = managed.get(_pmkey) if _pmkey is not None else None
        # 1) leg1 position 소멸(전량청산) → leg2 disarm(reap ①). leg1 미체결(position 미존재 & open_buys 존재)
        #    은 아래 leg1-still-resting 경로 — 여기선 position 없으면(청산됐거나 leg1 미체결) leg2 진입 근거
        #    없음이므로 disarm. leg1 이 아직 open_buys(미체결 resting) 면 leg2 arm 은 leg1 체결 후 의미이므로
        #    아직 체결 판정 없이 트리거만 유지(다음 틱 leg1 체결 시 position 생김). ⇒ open_buys 존재 시 hold.
        if position is None:
            if _open_buy_key_for_symbol(ledger.open_buys, symbol) is not None:
                submissions[symbol] = LadderLegSubmissionRow(
                    symbol=symbol, submitted=False, action="hold",
                    reason="leg1_resting", qty=trig.leg2_qty,
                )
                continue
            del ledger.ladder_triggers[trig_key]
            submissions[symbol] = LadderLegSubmissionRow(
                symbol=symbol, submitted=False, action="reap",
                reason="leg1_position_gone", qty=trig.leg2_qty,
            )
            continue
        # 2) state ≠ INITIAL_RISK(TP1 등 stop 상향/부분익절) → leg2 disarm(reap ②).
        if position.state is not PositionState.INITIAL_RISK:
            del ledger.ladder_triggers[trig_key]
            submissions[symbol] = LadderLegSubmissionRow(
                symbol=symbol, submitted=False, action="reap",
                reason="state_advanced_tp", qty=trig.leg2_qty,
            )
            continue
        # 2b) arm_breakeven 래칫(v3-safety MAJOR): current_stop 이 leg2 계획가 **이상**(경계 == 포함 —
        #    체결 즉시 스톱 터치 형상)으로 올라오면 leg2 체결은 "즉시 스톱아웃 예정 매수" = 무의미
        #    트레이드 → disarm. 래칫은 state 를 INITIAL_RISK 로 유지한 채 stop 만 올리므로 2)가 못
        #    잡는다. 이게 없으면 하락 틱에서 protect 가 Q1 SELL 을 제출한 **같은 틱**에 leg2 가 체결돼
        #    Q2 가 1틱 미보호(working gate 는 틱 시작 스냅샷이라 못 막음) + shadow(grow→즉시청산)와
        #    순서 역전 발산. shadow consider_plan_key 3b 와 **공동 disarm 게이트**(parity). 가격 무관
        #    조건이라 blind 3) 앞에 배치. durable: ledger 변이는 end-of-tick save 로 영속.
        if position.current_stop >= trig.leg2_price:
            del ledger.ladder_triggers[trig_key]
            log.info(
                "ladder_leg2_reaped",
                extra={"symbol": symbol, "trigger": "stop_ratchet_above_leg2",
                       "current_stop": position.current_stop, "leg2": trig.leg2_price},
            )
            submissions[symbol] = LadderLegSubmissionRow(
                symbol=symbol, submitted=False, action="reap",
                reason="stop_ratchet_above_leg2", qty=trig.leg2_qty,
            )
            continue
        snap = snapshots.get(symbol)
        # 3) blind(가격 결손) → 보류(다음 priced 틱).
        if snap is None or not snap.has_finite_price():
            submissions[symbol] = LadderLegSubmissionRow(
                symbol=symbol, submitted=False, action="hold", reason="blind", qty=trig.leg2_qty,
            )
            continue
        price = snap.price
        raw_rvol = rt.indicators.get_rvol(symbol, today_volume=snap.volume)
        raw_rsi = None
        try:
            raw_rsi = rt.indicators.get_rsi(symbol)
        except Exception:
            raw_rsi = None
        # M-U7: forecast lean (structure from position · axes from snap/indicators).
        _fc = evaluate_ladder_forecast(
            price=price,
            rvol=raw_rvol,
            rsi=raw_rsi,
            vwap=snap.vwap,
            day_high=snap.day_high,
            day_low=snap.day_low,
            position=position,
        )
        _lean = _fc.lean if _fc is not None else None
        _n_ax = _fc.n_axes_present if _fc is not None else 0
        # W1-C2: 셋업 무효화 재판정 — entry veto 와 **함수 SSOT(evaluate_candidate_invalidation)를
        # 공유**하되 trigger_ref 입력은 상이(S3-1 정직화): entry veto=watcher trigger_ref, 여기=leg1
        # 계획가(동적 placement 시 leg1 이 구조 레벨이라 원 돌파 트리거보다 낮을 수 있음 →
        # trigger_level_break 는 under-fire 방향 = fail-open). 같은 틱 스냅샷(snap·raw_rvol 단일 소스)
        # 으로 평가. 소비는 6b(pre-touch reap)·6(B안 로그 스탬프)에 더해 **5(터치 체결)의 verdict
        # 게이트**(STR-19 1단계)다 — 구 규약은 상방 편향(crash-fill 손실 trade 가 cohort 에서
        # 사라짐)을 이유로 터치 체결에 무개입이었으나, 보류는 arm 을 지우지 않아 편향이 삭제가
        # 아니라 지연이 되고 보류 사유가 deny 원장에 남는다. F2(grok/codex S2): 후보 lookup = 이 트리거의 (symbol, strategy_id)
        # 복합키 — 같은 심볼 공존 setup 의 타 후보(무효화 토큰·기하) 오주입 차단. 키 미존재(스캔 드랍/
        # 전략 불일치/미배선 None) = 게이트 skip = fail-open(tri-state honest-skip 정합). trigger_ref:
        # breakout-family 리테스트 사다리는 leg1 == 돌파 트리거(build_retest_ladder_plan
        # leg1=round_to_kr_tick(trigger)·placement 시 구조 레벨) → leg1_price. 그 외(눌림)는 트리거
        # 미영속 → None(honest-skip — 눌림 thesis 는 support/zone/vwap 토큰이 커버).
        _cand = (
            candidates_by_key.get(make_position_key(symbol, trig.strategy_id))
            if candidates_by_key else None
        )
        # W2-8: 기준선 소유자 = **이 트리거가 무장된 셋업**(trig.strategy_id → 복합키를 만든 그
        # playbook). 미투영 후보 뷰에서 primary 를 재유도하면 형제 셋업의 구조 레벨로 armed leg2 를
        # 판정한다(9/4 실측 152/427 불일치 — 067290 2,951.6 vs 레코드 1,246). 미해소 = None =
        # structure_break_intraday 만 honest-skip(다른 토큰은 그대로 평가).
        _inval = (
            evaluate_candidate_invalidation(
                _cand, snap, raw_rvol=raw_rvol,
                setup_playbook=setup_playbook_for_strategy(_cand, trig.strategy_id),
                trigger_ref=trig.leg1_price if candidate_is_breakout(_cand) else None,
            )
            if _cand is not None else None
        )
        # 4) VOLUME_GONE + forecast 게이트 (shadow consider_plan_key 미러).
        if should_reap_volume_gone_forecast(
            rvol=raw_rvol,
            rvol_floor=reap_params.rvol_floor,
            lean=_lean,
            n_axes=_n_ax,
            forecast_gated=reap_params.forecast_gated,
        ).should_reap:
            del ledger.ladder_triggers[trig_key]
            log.info("ladder_leg2_reaped", extra={"symbol": symbol, "trigger": "volume_gone"})
            submissions[symbol] = LadderLegSubmissionRow(
                symbol=symbol, submitted=False, action="reap",
                reason="volume_gone", qty=trig.leg2_qty,
            )
            continue
        _allow_add = should_allow_ladder_leg_add(
            lean=_lean, forecast_gated=reap_params.forecast_gated,
        )
        # 5) leg2 체결(price <= leg2_price·터치·gap-through 포함). M-U7: EXIT lean → hold(보류·취소 아님).
        if price <= trig.leg2_price:
            if not _allow_add:
                submissions[symbol] = LadderLegSubmissionRow(
                    symbol=symbol, submitted=False, action="hold",
                    reason="forecast_exit_block_leg2", qty=trig.leg2_qty,
                )
                continue
            # STR-19 1단계(대표님 2026-09-15): leg 발화는 **그 시점 시나리오 판정이 YES 일 때만**
            # 한다. 계획이 살아 있다는 것과 "지금 이 자리에 더 태워도 되는가"는 다른 질문이고,
            # 논지가 깨진 뒤(WATCH/DISCARD) 계획대로 물타는 것이 사다리가 무너지는 전형이다.
            # **보류이지 취소가 아니다** — arm 은 남고 다음 틱이 같은 기준으로 다시 판정한다.
            # 측정 편향 표기: 구 규약은 "체결을 invalidation 으로 막으면 crash-fill 손실 trade 가
            # cohort 에서 사라져 상방 편향"이라 터치 체결에 무개입이었다. 보류는 그 leg 를 장부에서
            # 지우지 않으므로(다음 틱 재판정) 편향은 **지연**으로 바뀌지만 0 은 아니다 — 보류 사유를
            # deny 원장에 각인해 사후에 그 편차를 셀 수 있게 한다.
            _leg_verdict, _leg_reason = decide_scenario_verdict(
                _inval,
                reached_zone=True,      # 여기 도달 = 계획가 터치
                expired=bool(_cand is not None and _cand.expires_at)
                and is_expired(_cand.expires_at, now),
                grade=None,             # 이 페이즈는 등급을 산출하지 않는다(미상 — 날조 금지)
            )
            if _leg_verdict is not ScenarioVerdict.YES:
                _hold_reason = f"ladder_leg_held_verdict_{_leg_verdict.value}"
                log.warning(
                    "ladder_leg_held_by_verdict",
                    extra={"symbol": symbol, "rung": "leg2", "verdict": _leg_verdict.value,
                           "verdict_reason": _leg_reason, "price": price,
                           "leg_price": trig.leg2_price},
                )
                if rt.deny_ledger is not None:
                    rt.deny_ledger.record(build_deny_record(
                        symbol=symbol,
                        trading_date=trading_date,
                        source="order",
                        action="BLOCK",
                        reason=_hold_reason,
                        playbook=trig.strategy_id,
                        would_trigger=True,
                        features={"ladder_rung": "leg2", "verdict": _leg_verdict.value,
                                  "verdict_reason": _leg_reason,
                                  "invalidation_fired": (
                                      list(_inval.fired) if _inval is not None else []
                                  )},
                    ))
                submissions[symbol] = LadderLegSubmissionRow(
                    symbol=symbol, submitted=False, action="hold",
                    reason=_hold_reason, qty=trig.leg2_qty,
                )
                continue
            row = _submit_ladder_leg2(
                runtime, rt, symbol=symbol, trig=trig, price=price, add_qty=trig.leg2_qty,
                action="leg2_fill", managed=managed, base_gross=base_gross, ledger=ledger,
                kill_switch_active=kill_switch_active, session_open=session_open,
                daily_loss_breached_flag=daily_loss_breached_flag,
                stale_entry_frozen=stale_entry_frozen,
                account_equity=account_equity, blocked=blocked, external=external,
                working_order_symbols=working_order_symbols, trading_date=trading_date,
                persist_state=persist_state, alert=alert,
                trig_key=trig_key, position_key=_pmkey,  # 공존 B: 이 setup 의 확정 복합키(caller 해석)
                ordered_symbols=ordered_symbols,  # F-2: 틱-공유 직렬화 집합(게이트+기록)
                fire_gate=fire_gate,  # SH-8.19b: leg2 큐 방벽(fail-CLOSED·마커에 더한 두 번째 겹)
            )
            submissions[symbol] = row
            continue
        # 6) PLAN_INVALIDATED(price <= plan_stop): leg2>plan_stop 이라 5)가 이미 체결(정상 도달 안 함) —
        #    defense-in-depth(불변식 붕괴 시에만 닿음). disarm. W1-C2(B안): 어느 무효화 토큰이 함께
        #    죽었나를 로그에 스탬프(기록만·reason 어휘 불변·fill 억제 0). F4 정직화: live 는 정상
        #    불변식상 이 분기가 dead(5 가 touch 전량 continue)라 스탬프도 방어심층에서만 유효 —
        #    실효 소비처는 shadow consider_plan_key step 7(EXIT-lean 보류 시 실도달).
        if price <= trig.plan_stop:
            del ledger.ladder_triggers[trig_key]
            log.info(
                "ladder_leg2_reaped",
                extra={"symbol": symbol, "trigger": "plan_invalidated",
                       "invalidation_fired": list(_inval.fired) if _inval is not None else []},
            )
            submissions[symbol] = LadderLegSubmissionRow(
                symbol=symbol, submitted=False, action="reap",
                reason="plan_invalidated", qty=trig.leg2_qty,
            )
            continue
        # 6b) SETUP_INVALIDATED(W1-C2 A안·pre-touch 한정 — 여기 도달 = price > leg2_price > plan_stop):
        #    대기 중 셋업 thesis 확정 사망 → armed leg2 철회(reap). 확정 INVALIDATED 만 발동 —
        #    SKIPPED(데이터 부재/uncertain)·NOT_INVALIDATED·candidate 부재 = 통과(fail-open·현행 유지).
        #    leg1 position·스탑 무접촉(non-destructive). invalidation(구조 사망·영구 reap) > forecast
        #    EXIT lean(soft hold·5 에서 다음 틱 재평가) — 두 판정 입력은 같은 틱 snap/raw_rvol 단일 소스.
        #    F1: EXIT-lean hold 로 터치를 보류한 뒤 가격이 pre-touch 밴드로 **반등**해 여기서 reap 되는
        #    것은 의도된 거동 — hold 시점엔 브로커 주문이 없고(leg2 = 합성 터치-제출·resting 아님) 죽은
        #    셋업의 arm 취소는 트레이더-충실("2차 지정가 걷기").
        if _inval is not None and _inval.invalidated:
            del ledger.ladder_triggers[trig_key]
            log.info(
                "ladder_leg2_reaped",
                extra={"symbol": symbol, "trigger": "setup_invalidated",
                       "invalidation_fired": list(_inval.fired)},
            )
            submissions[symbol] = LadderLegSubmissionRow(
                symbol=symbol, submitted=False, action="reap",
                reason="setup_invalidated", qty=trig.leg2_qty,
            )
            continue
        # 7) 2차 앞당김(전부 AND): p∈(leg2,leg1) ∧ 50% 침투 후 ∧ 2연속 상승 ∧ rvol>=min. 추적 상태 갱신 후 판정.
        up = trig.early_prev_price is not None and price > trig.early_prev_price
        two_up = up and trig.early_prev_up
        new_min = price if (trig.early_min_price is None or price < trig.early_min_price) else trig.early_min_price
        penetration_ok = new_min <= trig.zone_hi - _EARLY_PENETRATION_FRAC * (trig.zone_hi - trig.zone_lo)
        if (
            _allow_add
            and trig.leg1_price > price > trig.leg2_price
            and penetration_ok and two_up
            and raw_rvol is not None and math.isfinite(raw_rvol)
            and raw_rvol >= ladder_params.early_rvol_min
        ):
            # qty_early = min(leg2_qty, floor(remaining_risk/(price-plan_stop))). shadow _fill_leg_early 미러:
            # remaining_risk = leg2 계획 risk(leg2_qty*(leg2_price-plan_stop)). 관측가는 leg2_price 보다
            # 높으므로 psr_early > leg2 계획 psr → qty_early <= leg2_qty(예산 보존·<1주 skip).
            psr_early = price - trig.plan_stop
            remaining_risk = trig.leg2_qty * (trig.leg2_price - trig.plan_stop)
            qty_early = min(trig.leg2_qty, int(remaining_risk // psr_early)) if psr_early > 0 else 0
            if qty_early >= 1:
                row = _submit_ladder_leg2(
                    runtime, rt, symbol=symbol, trig=trig, price=price, add_qty=qty_early,
                    action="leg2_early", managed=managed, base_gross=base_gross, ledger=ledger,
                    kill_switch_active=kill_switch_active, session_open=session_open,
                    daily_loss_breached_flag=daily_loss_breached_flag,
                    stale_entry_frozen=stale_entry_frozen,
                    account_equity=account_equity, blocked=blocked, external=external,
                    working_order_symbols=working_order_symbols, trading_date=trading_date,
                    persist_state=persist_state, alert=alert,
                    trig_key=trig_key, position_key=_pmkey,  # 공존 B: 이 setup 의 확정 복합키(caller 해석)
                    ordered_symbols=ordered_symbols,  # F-2: 틱-공유 직렬화 집합(게이트+기록)
                    fire_gate=fire_gate,  # SH-8.19b: leg2 큐 방벽(fail-CLOSED·마커에 더한 두 번째 겹)
                )
                submissions[symbol] = row
                continue
        # 앞당김 미발화 — 추적 상태만 갱신(durable)하고 leg2 대기 유지.
        ledger.ladder_triggers[trig_key] = replace(
            trig, early_min_price=new_min, early_prev_price=price, early_prev_up=up,
        )
        submissions[symbol] = LadderLegSubmissionRow(
            symbol=symbol, submitted=False, action="hold", reason="awaiting_leg2", qty=trig.leg2_qty,
        )
    return submissions


def _submit_ladder_leg2(
    runtime: LiveRuntime,
    rt: OrderRuntime,
    *,
    symbol: str,
    trig: LadderTrigger,
    price: float,
    add_qty: int,
    action: str,
    managed: dict[str, Position],
    base_gross: float,
    ledger: LoopLedger,
    kill_switch_active: bool,
    session_open: bool,
    daily_loss_breached_flag: bool,
    # STR-15 §8: 시세 stale >= 15분 = 신규 노출(진입·피라미딩·사다리 leg) 정지. 청산 무접촉.
    stale_entry_frozen: bool = False,
    account_equity: float,
    blocked: frozenset[str],
    external: frozenset[str],
    working_order_symbols: frozenset[str],
    trading_date: str,
    persist_state: Callable[[], None] | None,
    alert: Callable[[str], None] | None,
    trig_key: str,
    position_key: str,
    ordered_symbols: set[str] | None = None,
    fire_gate: Callable[[str, str | None, str], bool] | None = None,
) -> LadderLegSubmissionRow:
    """leg2(또는 앞당김) 체결: 진입-리스크 게이트 → 마커 durable → MARKET BUY → grow(rebuild 수학) →
    트리거 disarm(C4a: leg3 보유 트리거는 disarm 대신 **rearm** — leg3 가 leg2 자리로 승격돼 다음 rung
    으로 계속). 피라미딩 ``_tick_pyramid_add`` 와 **동형 게이트·S2 크래시 방어**(marker 기계 재사용).

    공존 B: ``trig_key``(ladder_triggers dict 키)·``position_key``(managed 복합키)는 caller(_tick_ladder)가
    이 사다리 setup 으로 이미 해석한 확정 키 — 같은 종목 2 setup 공존 시 정확한 setup 을 조작.
    ``ordered_symbols`` (F-2) = 틱-공유 직렬화 집합(same-tick 제출분 게이트 + 이 leg2 BUY 기록)."""
    # symbol(param) = broker/피드 축(ladder_leg2_markers·blocked·external·working·submissions). trig_key·
    # position_key 는 caller 가 이 setup 으로 확정한 복합키(공존 B — 같은 종목 2 setup 정확 조작).
    if ordered_symbols is None:
        ordered_symbols = set()  # F-2: 구 호출부/단독 테스트 — 로컬(byte-identical)
    position = managed[position_key]
    # 게이트(진입과 동급·EXIT 과 반대·피라미딩 ADD 동형). 순서: kill → 일손실 → stale → session →
    # blocked/external → working → marker_pending → gross. 누적 DD 는 차단 축이 아니다(STR-5 — 위
    # ``_tick_pyramid_add`` 와 같은 이유·같은 규칙).
    reason: str | None = None
    if kill_switch_active:
        reason = "kill_switch_active"
    elif daily_loss_breached_flag:
        reason = "daily_loss_breached"
    elif stale_entry_frozen:
        reason = "quote_feed_stale"  # STR-15 §8: stale >= 15분 = 사다리 leg(신규 노출) 정지
    elif not session_open:
        reason = "session_closed"
    elif symbol in ledger.ladder_leg2_markers:
        reason = "leg2_marker_pending"
    elif symbol in blocked or symbol in external:
        reason = "symbol_blocked"
    elif symbol in working_order_symbols or symbol in ordered_symbols:
        # F-2: ordered_symbols = same-tick 제출분(protect SELL·pyramid ADD — 틱-시작 working 스냅샷 미포함).
        reason = "working_order_on_symbol"  # SELL(보호 in-flight) 또는 BUY — 공존 금지
    else:
        add_notional = price * add_qty
        projected_pct = (
            (base_gross + add_notional) / account_equity * 100.0
            if account_equity > 0 and math.isfinite(account_equity)
            and math.isfinite(add_notional)
            else 0.0
        )
        if account_equity > 0 and gross_exposure_breached(
            projected_pct, rt.risk_engine.params.max_gross_exposure_pct
        ):
            reason = f"gross_cap:{projected_pct:.1f}%>{rt.risk_engine.params.max_gross_exposure_pct:.1f}%"
        committed_heat = _committed_open_risk_krw(managed, ledger)
        heat_pct = (
            committed_heat / account_equity * 100.0
            if account_equity > 0 and math.isfinite(account_equity) else 0.0
        )
        if reason is None and account_equity > 0 and portfolio_heat_breached(
            heat_pct, rt.risk_engine.params.portfolio_heat_limit_pct
        ):
            reason = (
                f"portfolio_heat:{heat_pct:.2f}%"
                f">={rt.risk_engine.params.portfolio_heat_limit_pct:.2f}%"
            )
            if rt.deny_ledger is not None:
                rt.deny_ledger.record(build_deny_record(
                    symbol=symbol,
                    trading_date=trading_date,
                    source="order",
                    action="BLOCK",
                    reason=reason,
                    hard_block="PORTFOLIO_HEAT",
                    playbook=trig.strategy_id,
                    would_trigger=True,
                    features={"committed_heat_krw": committed_heat, "heat_pct": heat_pct,
                              "ladder_rung": action},
                ))
    # SH-8.19b: 큐 fire 마커를 broker 콜 前 커밋(fire-after-save·leg1 :3570 동형). ladder_leg2_markers
    # (fail-OPEN·마커 유실 시 이중매수)에 더한 **두 번째 방벽(fail-CLOSED)** — record_fire idempotency 가
    # 이미-fired leg2 를 False 로 막고, 큐 원장 오류도 fail-CLOSED(발주 금지)로 처리한다.
    # ⚠️ SH-8.19b (c) persist 순서 대칭(2026-07-22): 큐 fire_gate 호출은 **마커 persist 성공 후**로
    # 옮겼다(아래 marker persist 블록 다음). 구 위치(여기·마커 前)에 두면, fire_gate 가 record_fire 로
    # SUBMITTED_LEG2 를 큐 디스크에 먼저 커밋한 뒤 마커 persist 가 실패하면(:6501) 큐엔 fired 가 영속
    # 인데 broker 주문은 안 나가, 재시도 시 record_fire 멱등 False → **정상 leg2 가 영구 차단**된다
    # (safety 검수 S2). 마커 persist 성공 후에 큐를 커밋하면, 마커 실패 시 큐가 오염되지 않는다.
    if reason is not None:
        log.info("ladder_leg2_gated", extra={"symbol": symbol, "reason": reason, "add_qty": add_qty})
        return LadderLegSubmissionRow(
            symbol=symbol, submitted=False, action="no_submit", reason=reason, qty=add_qty,
        )
    # S2 폐쇄: broker 콜 前 durable 멱등 마커(PyramidAddMarker 재사용·별도 dict). ①기록 ②즉시 persist(실패 →
    # 롤백+no_submit) ③제출 ④grow 적용 시 마커+트리거 해소(end-of-tick 원자 save 가 grown+해소 동반).
    ledger.ladder_leg2_markers[symbol] = PyramidAddMarker(
        symbol=symbol, add_qty=add_qty, price=price,
        expected_pyramid_count=position.pyramid_count + 1,
        orig_qty_open=position.qty_open, trading_date=trading_date,
        orig_entry_price=position.entry_price,
        run_id=runtime.run_id, created_at_utc=utc_now_iso(),
        strategy_id=trig.strategy_id,  # 공존 B: boot 회복 grow 의 setup 복합키 축(leg2 소유 setup)
    )
    if persist_state is not None:
        try:
            persist_state()
        except OSError as exc:
            del ledger.ladder_leg2_markers[symbol]  # durable 실패 → 마커 롤백(미제출이라 안전)
            log.critical("ladder_leg2_marker_persist_failed", extra={"symbol": symbol, "error": repr(exc)})
            if alert is not None:
                alert(
                    f"ladder leg2 {symbol}: marker persist failed ({exc}) — leg2 SKIPPED this tick "
                    f"(no durable in-flight evidence, no broker order). Check the state disk."
                )
            return LadderLegSubmissionRow(
                symbol=symbol, submitted=False, action="no_submit",
                reason="marker_persist_failed", qty=add_qty,
            )
    # SH-8.19b: 큐 fire_gate = ladder_leg2_markers(fail-OPEN·마커 유실 시 이중매수)에 더한 **두 번째
    # 방벽(fail-CLOSED)**. 마커 persist **성공 후**·broker 발주 **전**에 호출한다((c) 순서 대칭 —
    # 마커 성공이 확정된 뒤에만 큐 SUBMITTED_LEG2 를 커밋). record_fire idempotency 가 이미-fired leg2 를
    # newly=False→gate False 로 막고, 큐 원장 오류도 fail-CLOSED. gate 가 막으면(마커가 fail-OPEN 으로
    # 유실됐다가 되살아난 재발화 등) 방금 쓴 마커를 롤백하고 no_submit. None gate(entry_ledger 부재·
    # shadow) → byte-identical. trig.strategy_id 축은 side_map 이 이중 인덱싱(observe_loop 축 주석)이라 HIT.
    if fire_gate is not None and not fire_gate(symbol, trig.strategy_id, LEG2):
        del ledger.ladder_leg2_markers[symbol]  # 큐가 막음 → 방금 쓴 마커 롤백(broker 콜 前·미제출 안전)
        if persist_state is not None:
            # 마커 제거를 디스크에 반영(재시도 시 marker_pending 오판 방지). ⚠️ 마커 persist(위 6499)와
            # **대칭**으로 try/except 가드(SH-8.19b 검수 S3): re-persist 실패해도 broker 콜 前이라
            # fail-safe — 디스크엔 마커 잔존할 수 있으나 다음 틱 marker_pending(6432) 게이트가 막고
            # broker 주문은 안 나갔다(주문 0). 로그만 남기고 no_submit 진행(무한 raise 금지).
            try:
                persist_state()
            except OSError as exc:
                log.critical("ladder_leg2_marker_rollback_persist_failed",
                             extra={"symbol": symbol, "error": repr(exc)})
        log.info("ladder_leg2_gated",
                 extra={"symbol": symbol, "reason": "leg2_refire_blocked", "add_qty": add_qty})
        return LadderLegSubmissionRow(
            symbol=symbol, submitted=False, action="no_submit",
            reason="leg2_refire_blocked", qty=add_qty,
        )
    # leg2 MARKET BUY 제출(피라미딩 ``_submit_pyramid_add`` 와 동일 계약 — OSM 미등록 직접 제출·reconciler
    # trap 회피). intent 어댑터(PyramidAddIntent)로 재사용.
    sub = _submit_pyramid_add(
        runtime, rt, PyramidAddIntent(symbol=symbol, add_qty=add_qty, price=price), alert=alert,
    )
    if sub.submitted:
        ledger.ladder_leg2_markers[symbol] = replace(
            ledger.ladder_leg2_markers[symbol],
            broker_order_no=sub.broker_order_no,
            org_no=sub.org_no,
        )
        if persist_state is not None:
            persist_state()
    # F-2 직렬화: 실제 broker 콜이 나갔으면(체결 확정 또는 운명 미상 submit_error) 틱-공유 집합에 기록 —
    # 이후 entry 페이즈가 같은 틱 이 심볼 신규 매수를 보류(심볼당 in-flight 1주문).
    if sub.submitted or sub.action == "submit_error":
        ordered_symbols.add(symbol)
    if not sub.submitted:
        # submit_error → 마커 유지(never assumed flat·재발화 차단). grow 안 함(계좌 무변 → 포지션 무변).
        return LadderLegSubmissionRow(
            symbol=symbol, submitted=False, action="submit_error", reason=sub.reason, qty=add_qty,
        )
    # ACK is not a fill. The marker and trigger intentionally remain armed/pending while the Position
    # stays unchanged. A later SYNC balance delta grows the Position and only then retires/re-arms the
    # rung. This also makes partial fills monotonic and crash-replayable.
    return LadderLegSubmissionRow(
        symbol=symbol, submitted=True, action=action, reason="submitted", qty=add_qty,
        broker_order_no=sub.broker_order_no,
    )


def order_tick(
    runtime: LiveRuntime,
    rt: OrderRuntime,
    managed: dict[str, Position],
    *,
    candidates: Sequence[CandidateItem] = (),
    kill_switch_active: bool = False,
    entry_paused: bool = False,  # 조작 레이어 B-2: 운영자 진입 일시정지(별도 사유·EXIT 무접촉)
    trading_disarmed: bool = False,  # B-1-4: REQUIRE_TRADING_ARM on + no fresh arm -> entries PAUSED
    boot_blocked: Iterable[str] = (),
    quarantined: Iterable[str] = (),
    protective_blocked: Iterable[str] = (),
    account_equity: float = 0.0,
    daily_pnl_pct: float = 0.0,
    data_quality_status: str = "OK",
    alert: Callable[[str], None] | None = None,
    now: datetime | None = None,
    ledger: LoopLedger | None = None,
    stale_protection: StaleProtectionParams | None = None,
    anticipatory_params: AnticipatoryParams | None = None,
    news_monitor: NewsDisclosureMonitor | None = None,
    news_invalidation_params: NewsInvalidationParams | None = None,
    scheduler: ObserveScheduler | None = None,
    now_mono: float | None = None,
    journal: TradeJournalSink | None = None,
    # M-4 S2: 현 durable 상태(managed+ledger)를 즉시 persist 하는 콜백(run_order_loop 의 end-of-tick save
    # 와 단일 소스 클로저). ADD 페이즈가 broker 콜 前 멱등 마커를 durable 화하는 데 사용. None(구 호출부/
    # 단일틱 테스트) = 마커 in-memory 만(멱등 게이트는 작동·크래시 방어는 run_order_loop 배선에서 완전).
    persist_state: Callable[[], None] | None = None,
    # 사다리 live 배선: 배분·버퍼(shadow 와 단일 소스) + 동적 배치 env 스위치. None/구 호출부 = 기본값
    # (LadderParams()·placement on) — 단, 사다리 라우팅은 leg1 = _LADDER_PLAYBOOKS/breakout QUEUE 후보에만
    # 발화하므로 그 외 후보는 거동 byte-불변(단일 진입 경로 그대로).
    ladder_params: LadderParams | None = None,
    dynamic_placement_enabled: bool = True,
    progress: Callable[[], None] | None = None,  # F-6: 틱-내 진행 심장(스로틀 pulse·미배선 None)
    reap_params: ReapParams | None = None,  # 사다리 leg2 VOLUME_GONE reap 임계(shadow X-4 와 단일 소스)
    entry_ledger: ScenarioQueueReloader | None = None,  # S5-4 큐 진입 원장(fire-after-save·None=미배선)
    # EB-6: EntryBand advance 파리티(observe 와 동일 플래그). False=구 거동(advance_all 만).
    band_advance_enabled: bool = False,
    band_wait_enabled: bool = True,
    # C1c: 리테스트 래치(observe 와 SAME·기본 ON). False=opt-out only.
    retest_latch_enabled: bool = True,
    retest_buffer_pct: float = 0.5,
    retest_tol_pct: float = 0.5,
    retest_hold_n: int = _RETEST_HOLD_N_DEFAULT,
    retest_wick_body_ratio: float = _RETEST_WICK_BODY_RATIO_DEFAULT,
) -> OrderTickReport:
    """Run ONE order-capable tick (A-I). Submits entry BUYs (S5) AND protective exit SELLs (S6).

    The order-capable sibling of observe_loop.observe_once: the read path (auth -> balance ->
    ownership -> snapshot -> reconcile), plus the order-capable steps —
      * (D')  deferred ENTRY-fill -> Position construction (a now-FILLED BUY becomes managed);
      * (D'') deferred EXIT-fill application (a now-FILLED/partial SELL reduces/closes a position);
      * (naked) detect held bot shares with NO synthetic stop -> CRITICAL alert + block (no auto-flatten);
      * (F)  manage each position and EXECUTE the protective branch: a PRICED position runs the
             synthetic stop (FULL_EXIT submits ONE deferred market SELL, TRAIL/HOLD raise the stop
             in place, PARTIAL_EXIT [S6b] submits a partial SELL + advances stop/state); an UNPRICED position runs the DATA-GAP
             backstop (``_stale_protection``: preemptively flatten if blind for ``stale_protection``
             .ticks near the stop — the synthetic stop's failure-mode guard);
      * (MTM) mark-to-market daily P&L (realized + unrealized) -> the entry RiskEngine + daily-loss
             alert (the kill switch is NOT auto-tripped — operator decision);
      * (G/H) the continuous-session entry gate + ENTRY SUBMISSION (S5).

    EXIT is NEVER gated by kill/session (entry_gate's EXIT-always-allowed): a synthetic stop must
    be free to fire. ``orders_submitted`` / ``exits_submitted`` are structurally 0 on live data
    (NullIndicatorFeed -> no entries -> no positions -> no exits) until the KIS indicator slice;
    the order paths are exercised by tests with a stub feed / seeded positions. ``managed`` is
    MUTATED in place (D' adds, D'' / F evolve); ``ledger`` carries the cross-tick accounting
    (resurrection guard, realized P&L, naked-alert dedup) — a fresh one per call if not supplied.

    Fail-fast / fail-loud (same contract as observe_once): a token failure (KisAuthError) at the
    AUTH PROBE (step A, BEFORE any durable write), a balance KisApiError, or an unparseable holding
    (BalanceParseError) propagate. A working SELL whose sidecar is missing would raise in
    exit_context — a fail-loud wiring tripwire. (A KisAuthError raised LATER, inside an order
    submit transport — AFTER durable state is written — is NOT fail-loud: the submit wrappers fold
    it into the graceful UNKNOWN + reconcile contract, deep-review #5.)
    """
    from stockbot.shared.legacy_retirement import require_legacy_authority
    require_legacy_authority()
    ledger = ledger if ledger is not None else LoopLedger()
    stale_params = stale_protection if stale_protection is not None else StaleProtectionParams()
    ant_p = anticipatory_params if anticipatory_params is not None else AnticipatoryParams()
    ladder_p = ladder_params if ladder_params is not None else LadderParams()
    reap_p = reap_params if reap_params is not None else ReapParams()
    effective_now = now if now is not None else utc_now()
    # F-5: 틱 시작 total_calls 스냅샷(양 앱키) — 틱 끝의 차 = 이 틱의 실 KIS 콜.
    _calls_at_start = (
        (runtime.rate_limiter.total_calls if runtime.rate_limiter is not None else 0)
        + (rt.observe.quote_rate_limiter.total_calls
           if rt.observe.quote_rate_limiter is not None else 0)
    )
    candidate_symbols = list(dict.fromkeys(c.symbol for c in candidates))
    # C1 expiry, computed ONCE up front (was only inline in the entry loop): an expired scan cannot
    # produce a new entry, so its symbols must not consume a poll-budget slot either (P2-2 invariant
    # #3 — mirrors observe_loop's per-pass expiry drop). Reused by the adaptive-poll exclusion below
    # AND the entry loop's skip/aggregate-log (single source). Keyed on the FIRST row per symbol (the
    # dedup winner the entry loop evaluates — ``submitted_this_tick`` lets only the first row through),
    # so a symbol with a FRESH first row stays tradeable even if a later duplicate row is expired, and
    # an expired first row blocks it — EXACTLY the pre-P2-2 per-candidate behaviour (Codex MINOR: a
    # naive "any row expired" over-blocked a fresh dedup-winner). effective_now is the injected/wall
    # clock (expires_at is wall time); None expires_at = legacy/test = never expired.
    _first_row: dict[str, CandidateItem] = {}
    for _c in candidates:
        _first_row.setdefault(_c.symbol, _c)
    expired_symbols = frozenset(
        sym for sym, c in _first_row.items()
        if c.expires_at is not None and is_expired(c.expires_at, effective_now)
    )
    session_open = is_kr_continuous_session(effective_now)
    trading_date = market_trading_date("KR", effective_now)
    # D4 날짜파티션: 학습루프 sink 를 이 틱의 trading_date(KST·이미 산출·추가 clock read 0)에 bind →
    # trade_events-<date>.jsonl. cross-midnight 시 자동 회전(닫힌 날짜=immutable·retention 안전). 순수 경로
    # 스왑(I/O 0·raise 0=trading_date 항상 YYYY-MM-DD) — 주문/체결/realized 경로 무변경(가산 관측).
    if journal is not None:
        journal.bind_session_date(trading_date)

    sync_phase = _tick_sync(
        runtime, rt, progress=progress,
        managed=managed, ledger=ledger, boot_blocked=boot_blocked,
        quarantined=quarantined, protective_blocked=protective_blocked,
        candidate_symbols=candidate_symbols, expired_symbols=expired_symbols,
        scheduler=scheduler, now_mono=now_mono, account_equity=account_equity,
        alert=alert, trading_date=trading_date, journal=journal, now=effective_now,
    )
    holdings = sync_phase.holdings
    held_qty = sync_phase.held_qty
    account_equity = sync_phase.account_equity
    live_equity = sync_phase.live_equity
    live_cash = sync_phase.live_cash
    external = sync_phase.external
    ownership = sync_phase.ownership
    snapshots = sync_phase.snapshots
    findings = sync_phase.findings
    fill_rows = sync_phase.fill_rows
    exit_fills = sync_phase.exit_fills
    working_order_symbols = sync_phase.working_order_symbols
    working_sell_symbols = sync_phase.working_sell_symbols
    working_buy_symbols = sync_phase.working_buy_symbols
    naked_findings = sync_phase.naked_findings
    blocked = sync_phase.blocked

    # S5-4 큐 진입 원장 유지(발주 결정 무관 — 큐는 기록·정리 층):
    #  · advance: 이번 틱 스냅샷 가격 재사용(신규 API 콜 0)으로 WATCH/APPROACH TTL 만료 evict + 쿨다운 ·
    #    APPROACH 라벨링(관측 전용). 트리거 판정은 안 한다(would_trigger 권위·fire_gate 소관).
    #  · handoff: 이번 틱 체결로 새로 성립한 포지션(built ∧ ¬grown)의 시나리오를 MANAGED 로 인계(evict).
    # entry_ledger None(기존 호출부/단일틱 테스트) = 완전 무접촉(발주·상태 byte-identical).
    if entry_ledger is not None:
        def _queue_mark(sym: str) -> float | None:
            snap = snapshots.get(sym)
            return snap.price if snap is not None and snap.has_finite_price() else None

        def _wait_ctx(sym: str):
            # EB-7: 이미 모은 스냅샷·indicators 만 사용(추가 KIS 콜 0).
            from stockbot.entry.wait_features import WaitTickContext

            snap = snapshots.get(sym)
            mark = snap.price if snap is not None and snap.has_finite_price() else None
            vol = snap.volume if snap is not None else None
            rvol = atr = None
            try:
                rvol = rt.indicators.get_rvol(sym, vol)
            except Exception:
                rvol = None
            try:
                atr = rt.indicators.get_atr(sym)
            except Exception:
                atr = None
            if snap is None:
                return WaitTickContext(mark=mark, rvol=rvol, atr=atr)
            return WaitTickContext(
                mark=mark, rvol=rvol, atr=atr,
                bid=snap.bid, ask=snap.ask, vwap=snap.vwap,
                day_high=snap.day_high, day_low=snap.day_low,
            )

        def _retest_bars(sym: str):
            # W1-C6(A-3): 확정 분봉 버퍼(swing_low 와 fetch 공유·TTL 캐시). 미지원 feed/실패 = None(세션
            # 스칼라 근사 폴백 — 확정 결손이면 아래 _retest_bars_degraded 가 보류시킨다).
            # advance_retest 가 RETEST_ARMED 심볼만 호출(rate-limit 예산). observe 파리티.
            ind = rt.indicators
            if ind is None or not hasattr(ind, "get_intraday_confirmed_bars"):
                return None
            try:
                return ind.get_intraday_confirmed_bars(sym)
            except Exception:
                return None

        def _retest_bars_degraded(sym: str) -> bool:
            # W3-T4a(observe 파리티): 버퍼 부재가 **확정 결손**(fetch 예외·요청 floor 미도달 절단)이면
            # 세션 스칼라 근사로 리테스트를 확증하지 않는다. 위 _retest_bars 와 **같은 fetch** 의 사유
            # 레코드를 읽을 뿐이라 추가 KIS 콜 0. 무결성 seam 없는 feed = None = 기존 거동 byte-identical.
            ind = rt.indicators
            if ind is None or not hasattr(ind, "get_intraday_bar_integrity"):
                return False
            try:
                integ = ind.get_intraday_bar_integrity(sym)
            except Exception:
                return False
            if integ is None or integ.ok:
                return False
            # 결정 축 원장(entry_deny.v1) — armed 후보를 이 틱에 거절했다는 사실. band_transitions 는 전이
            # 원장이라 "전이가 없었던 보류"를 담을 자리가 없다. fail-soft(record 가 예외 삼킴).
            if rt.deny_ledger is not None:
                feats = dict(integ.as_dict())
                feats["stage"] = DENY_STAGE_RETEST_CONFIRM
                # A2(observe 파리티): ①would_trigger 는 "근사 폴백이었다면 이 틱에 확증됐을까"를 실제로
                # 판정해 싣는다(구판 = 무조건 True → 되돌림이 오지도 않은 틱까지 격발 후보로 계상)
                # ②심볼x사유x거래일 1회만 기록한다 — 결손이 이어지는 매 틱 append 하면 5초 틱 기준
                # 심볼당 하루 최대 ~4.7k 행이 쌓여 사유별 집계가 결손 지속시간을 세게 된다.
                rt.deny_ledger.record_once_per_day(
                    build_deny_record(
                        symbol=sym, trading_date=trading_date, source="order",
                        action="REJECT", reason=SEM_BAR_INTEGRITY_DEGRADED,
                        would_trigger=entry_ledger.retest_approx_would_confirm(
                            sym,
                            mark_fn=_queue_mark,
                            wait_ctx_fn=_wait_ctx,
                            tol_pct=retest_tol_pct,
                            hold_n=retest_hold_n,
                            wick_body_ratio=retest_wick_body_ratio,
                        ),
                        features=feats,
                    )
                )
            return True

        entry_ledger.advance(
            _queue_mark,
            now=effective_now,
            band_advance_enabled=band_advance_enabled,
            band_wait_enabled=band_wait_enabled,
            # wait_ctx: wait 피처 + C1c retest(day_low) + preentry 당일 구조 — 항상 주입.
            wait_ctx_fn=_wait_ctx,
            retest_latch_enabled=retest_latch_enabled,
            retest_buffer_pct=retest_buffer_pct,
            retest_tol_pct=retest_tol_pct,
            retest_bars_fn=_retest_bars,
            retest_bars_degraded_fn=_retest_bars_degraded,
            retest_hold_n=retest_hold_n,
            retest_wick_body_ratio=retest_wick_body_ratio,
        )
        for _fr in fill_rows:
            if _fr.built and not _fr.grown:  # 새 포지션 성립 → 시나리오 관리층 인계
                _transition = entry_ledger.handoff_managed(
                    _fr.symbol, None, now=effective_now
                )
                # STR-16: 보유 거래일 기준점 = **leg1 발주 커밋 거래일**(시나리오 원장 각인). 체결이
                # 발주 다음 거래일에 나면 _build_position_on_fill 이 찍은 체결 거래일은 보유 지평을
                # 리셋한다 — 시나리오 값이 있으면 그것으로 교정하고, 없으면 체결 거래일을 유지한다.
                _entry_td = getattr(_transition, "entry_trading_date", None)
                if _entry_td:
                    _key = _managed_key_for_symbol(managed, _fr.symbol)
                    if _key is not None:
                        managed[_key] = replace(
                            managed[_key], entry_trading_date=str(_entry_td)
                        )

    # F-2(공존 크로스-페이즈 직렬화): 틱-공유 주문 심볼 집합 — 네 제출 페이즈(protect SELL·pyramid ADD·
    # ladder leg2·entry BUY)가 전부 이 집합에 **기록**하고, BUY 3지점(pyramid/ladder/entry)이 **확인**한다.
    # working_order_symbols(틱-시작 스냅샷)가 못 보는 same-tick 제출분을 메워 "심볼당 in-flight 1주문
    # (BUY·SELL 포함)" 불변식을 틱 전체에 집행 — 페이즈-로컬 집합(구판 entry-only)은 protect SELL/pyramid
    # ADD 직후 entry BUY 가 같은 심볼에 나가는 붕괴가 있었다. 청산 자체는 이 집합으로 게이트하지 않는다
    # (EXIT-always-allowed·동일-틱 공존 복수 청산[F-1 뉴스]은 승인된 설계 — 기록만).
    ordered_symbols: set[str] = set()
    protect_phase = _tick_protect(
        runtime, rt, progress=progress,
        managed=managed, external=external, held_qty=held_qty,
        working_sell_symbols=working_sell_symbols, working_buy_symbols=working_buy_symbols,
        snapshots=snapshots, ledger=ledger, stale_params=stale_params, alert=alert,
        journal=journal, now=effective_now, anticipatory_params=ant_p,
        news_monitor=news_monitor, news_invalidation_params=news_invalidation_params,
        ordered_symbols=ordered_symbols,  # F-2: SELL 제출 기록(게이트 아님)
        # 슬라이스 C: 보유 심볼의 스캔 candidate(뉴스 velocity vote/age 직독용). rank 순 첫 후보
        # (reversed 딕컴프 = 뒤에서부터 덮어써 첫[상위 rank] 후보 승·심볼당 1). 만료 후보는
        # 이미 위에서 드롭돼 미포함.
        candidates_by_symbol={
            _c.symbol: _c for _c in reversed(list(candidates))
        },
    )
    manage_evals = protect_phase.manage_evals
    exit_submissions = protect_phase.exit_submissions

    assess_phase = _tick_assess(
        rt,
        managed=managed, snapshots=snapshots, ledger=ledger,
        account_equity=account_equity, daily_pnl_pct=daily_pnl_pct,
        live_equity=live_equity, kill_switch_active=kill_switch_active,
        session_open=session_open, trading_date=trading_date, alert=alert,
        now=effective_now,  # STR-15: 피드 stale 단계(5/15/30분) 판정의 벽시계
    )
    mtm_unrealized = assess_phase.mtm_unrealized
    mtm_daily_pnl_pct = assess_phase.mtm_daily_pnl_pct
    daily_loss_breached = assess_phase.daily_loss_breached
    dd_breached = assess_phase.dd_breached  # STR-5: 경고·관측 전용(report 로 전달)
    equity_stale = assess_phase.equity_stale
    cumulative_drawdown_pct = assess_phase.cumulative_drawdown_pct
    cumulative_drawdown_measurable = assess_phase.cumulative_drawdown_measurable
    holiday_closed = assess_phase.holiday_closed
    session_open = assess_phase.session_open
    # STR-15 §8: 시세 stale 15분 이상이면 **신규 노출만** 끊는다. 진입은 RiskEngine 의 기존
    # DATA_STALE_OR_CORRUPT hard block 을 그대로 재사용하고(data_quality 축 승격), 피라미딩·사다리
    # leg 는 자기 게이트에서 막는다. 청산·보호 스톱은 어느 쪽도 지나지 않는다(EXIT-always-allowed).
    stale_stage_now = assess_phase.stale_stage
    if stale_stage_now.blocks_entry and data_quality_status not in ("STALE", "CORRUPT"):
        data_quality_status = "STALE"

    # M-4 피라미딩 ADD 제출 페이즈 — PROTECT 가 캡처한 ADD intent 에 진입-리스크 게이트(kill/차단기/session/
    # gross notional/working) 를 적용해 추가 BUY 를 제출한다(ASSESS 뒤 = daily-loss/DD/session 확정 후).
    # 제출된 add BUY 의 fill 은 다음 틱 SYNC 의 _build_position_on_fill 이 기존 Position 으로 흡수한다.
    pyramid_add_submissions = _tick_pyramid_add(
        runtime, rt,
        pyramid_adds=protect_phase.pyramid_adds, managed=managed, holdings=holdings,
        external=external, blocked=blocked, snapshots=snapshots, ledger=ledger,
        kill_switch_active=kill_switch_active, entry_paused=entry_paused,
        session_open=session_open,
        daily_loss_breached_flag=daily_loss_breached,
        stale_entry_frozen=stale_stage_now.blocks_pyramiding,  # STR-15 §8 stale >= 15분
        account_equity=account_equity, working_order_symbols=working_order_symbols,
        trading_date=trading_date, persist_state=persist_state, alert=alert,
        ordered_symbols=ordered_symbols,  # F-2: 크로스-페이즈 직렬화(게이트+기록)
    )

    # 사다리 leg2 합성 트리거 페이즈 — armed leg2(leg1 체결 후 arm)를 관측가 대조로 체결/앞당김/reap 한다
    # (ASSESS 뒤·ENTRY 前 = 피라미딩 ADD 와 동일 순서·leg2 는 신규 노출이라 진입-리스크 게이트). 체결된 leg2
    # BUY ACK 후 marker를 유지하고, 다음 틱 SYNC balance delta가 체결을 증명할 때만 grow
    # (피라미딩 add 와 동형·OSM 미등록).
    # S5-4 entry ledger fire gate: bind THIS tick's wall clock so 발주 前 큐 fire 마커를 커밋
    # (fire-after-save). None ledger → None gate → 발주 결정 byte-identical. SH-8.19b: leg2(_tick_ladder)도
    # 이 게이트를 쓰므로 그 호출보다 **위에서** 정의해야 한다(구 위치는 _tick_entry 앞이라 leg2 에서
    # UnboundLocalError 였다).
    _fire_gate: Callable[[str, str | None, str], bool] | None = (
        (lambda sym, pb, leg: entry_ledger.fire_entry(sym, pb, leg, now=effective_now))
        if entry_ledger is not None else None
    )
    ladder_submissions = _tick_ladder(
        runtime, rt,
        managed=managed, holdings=holdings, external=external, blocked=blocked,
        snapshots=snapshots, ledger=ledger, kill_switch_active=kill_switch_active,
        session_open=session_open, daily_loss_breached_flag=daily_loss_breached,
        stale_entry_frozen=stale_stage_now.blocks_pyramiding,
        account_equity=account_equity,
        working_order_symbols=working_order_symbols, ladder_params=ladder_p, reap_params=reap_p,
        trading_date=trading_date, persist_state=persist_state, alert=alert,
        ordered_symbols=ordered_symbols,  # F-2: 크로스-페이즈 직렬화(게이트+기록)
        now=effective_now,  # STR-19: leg verdict 게이트의 TTL 축(이 틱의 결정 클럭)
        # W1-C2 F2: pre-touch 셋업 무효화 게이트 입력 — (symbol, strategy_id) 복합키 맵(공존 setup 이
        # 각자 자기 후보로만 판정·타 후보 오주입 차단). 파생 SSOT = shadow 와 공유 setup_candidate_map.
        candidates_by_key=setup_candidate_map(candidates),
        fire_gate=_fire_gate,  # SH-8.19b: leg2 도 leg1(:3570·:4365) 동형 큐 방벽 — None ledger=기존 거동
    )

    # P5-1 regime label을 ENTRY 前 산출(P2 conviction 등급 입력·day-cached read-only) — REPORT 도 재사용.
    _tick_regime = rt.kospi_regime_feed.get_regime() if rt.kospi_regime_feed is not None else None
    _tick_regime_state = (
        _tick_regime.state.value
        if (_tick_regime is not None and _tick_regime.state is not None) else None
    )
    # 안 B(board별 레짐): KOSDAQ 지수 레짐도 틱-레벨 1회 산출(day-cached·추가 콜 지수 1개/거래일). 후보의
    # board 로 kospi/kosdaq 중 선택(_evaluate_and_maybe_enter). feed=None 이면 None → KOSPI 폴백(byte-identical).
    _tick_kosdaq_regime = (
        rt.kosdaq_regime_feed.get_regime() if rt.kosdaq_regime_feed is not None else None
    )
    _tick_kosdaq_regime_state = (
        _tick_kosdaq_regime.state.value
        if (_tick_kosdaq_regime is not None and _tick_kosdaq_regime.state is not None) else None
    )
    # (_fire_gate 는 위 _tick_ladder 호출 앞에서 이미 정의됨 — SH-8.19b 로 leg2 도 공유하기 위해 상향.)
    # W1-C1: C1c 리테스트 래치 상태 리더(디스크-fresh — 위 advance_all/advance_retest 반영). None ledger →
    # None fn → demote 무접촉(byte-identical). 읽기 전용·발주 미게이트(강등만).
    _scenario_state_fn: Callable[[str, str | None], ScenarioState | None] | None = (
        entry_ledger.state_for if entry_ledger is not None else None
    )
    entry_phase = _tick_entry(
        runtime, rt, now=effective_now,
        candidate_symbols=candidate_symbols, candidates=candidates,
        kill_switch_active=kill_switch_active, entry_paused=entry_paused,
        blocked=blocked, external=external,
        expired_symbols=expired_symbols, snapshots=snapshots, scheduler=scheduler,
        now_mono=now_mono, session_open=session_open, trading_disarmed=trading_disarmed,
        managed=managed, working_order_symbols=working_order_symbols, holdings=holdings,
        ledger=ledger, account_equity=account_equity, mtm_daily_pnl_pct=mtm_daily_pnl_pct,
        data_quality_status=data_quality_status, trading_date=trading_date,
        cumulative_drawdown_pct=cumulative_drawdown_pct,
        cumulative_drawdown_measurable=cumulative_drawdown_measurable,
        equity_stale=equity_stale,
        alert=alert, kospi_regime_state=_tick_regime_state,
        kosdaq_regime_state=_tick_kosdaq_regime_state,  # 안 B: board=KOSDAQ 후보 라우팅용(틱-레벨 1회)
        kospi_realized_vol_pct=(
            _tick_regime.realized_vol_annual_pct if _tick_regime is not None else None
        ),
        ladder_params=ladder_p,
        dynamic_placement_enabled=dynamic_placement_enabled,
        ordered_symbols=ordered_symbols,  # F-2: 크로스-페이즈 직렬화(앞 페이즈 제출분 확인+자기 기록)
        fire_gate=_fire_gate,  # S5-4 entry ledger(fire-after-save·재발주 차단·None=기존 거동)
        scenario_state_fn=_scenario_state_fn,  # W1-C1: 리테스트 emission 강등 리더(None=미배선)
    )
    gate_decisions = entry_phase.gate_decisions
    entry_evals = entry_phase.entry_evals
    submissions = entry_phase.submissions
    gross = entry_phase.gross
    gross_exposure_pct = entry_phase.gross_exposure_pct

    # I. REPORT. P2-7: surface THIS process's rolling KIS call count (last 60s) for rate-limit
    # observability. Sourced from the ONE per-process limiter on the LiveRuntime (live_boot: shared by
    # the read-only + order clients), null-safe (0 when no limiter is wired — e.g. tests). It counts
    # only THIS process's calls (observe + order run as separate processes with separate limiters;
    # within the process the P2-6 quote-split limiter is summed below), and excludes token
    # issuance (rare, own cooldown).
    kis_calls = runtime.rate_limiter.calls_in_window() if runtime.rate_limiter is not None else 0
    if rt.observe.quote_rate_limiter is not None:
        # P2-6 quote-split: the process's true KIS load spans two app keys — sum for observation
        # (throttling stays per-key; only the counter is combined).
        kis_calls += rt.observe.quote_rate_limiter.calls_in_window()
    _calls_at_end = (
        (runtime.rate_limiter.total_calls if runtime.rate_limiter is not None else 0)
        + (rt.observe.quote_rate_limiter.total_calls
           if rt.observe.quote_rate_limiter is not None else 0)
    )
    report = OrderTickReport(
        run_id=runtime.run_id,
        auth_ok=True,
        session_open=session_open,
        holiday_closed=holiday_closed,  # B-1-6①: 캘린더-확정 휴장으로 닫힘(시간외/주말과 구분)
        kospi_regime_state=_tick_regime_state,  # P5-1 label (ENTRY 前 산출 재사용·no gate)
        trading_disarmed=trading_disarmed,  # B-1-4: arm gate state (observability)
        kis_calls_in_window=kis_calls,
        kis_calls_this_tick=_calls_at_end - _calls_at_start,
        holdings=holdings,
        ownership=ownership,
        reconcile_findings=findings,
        blocked_symbols=blocked,
        snapshots=snapshots,
        managed_symbols=frozenset(p.symbol for p in managed.values()),
        manage_evals=manage_evals,
        gate_decisions=gate_decisions,
        entry_evals=entry_evals,
        fill_rows=fill_rows,
        submissions=submissions,
        orders_submitted=sum(1 for r in submissions.values() if r.submitted),
        exit_submissions=exit_submissions,
        pyramid_add_submissions=pyramid_add_submissions,
        adds_submitted=sum(1 for r in pyramid_add_submissions.values() if r.submitted),
        ladder_submissions=ladder_submissions,
        ladder_legs_submitted=sum(1 for r in ladder_submissions.values() if r.submitted),
        exit_fills=exit_fills,
        naked_findings=naked_findings,
        exits_submitted=sum(1 for r in exit_submissions.values() if r.submitted),
        mtm_unrealized_krw=mtm_unrealized,
        mtm_realized_krw=ledger.realized_pnl_krw,
        daily_pnl_pct=mtm_daily_pnl_pct,
        daily_loss_breached=daily_loss_breached,
        dd_breached=dd_breached,  # STR-5: 경고·관측 전용(차단·kill 입력 아님)
        stale_stage=stale_stage_now,  # STR-15 §8 피드 stale 단계(관측성)
        equity_source_stale=equity_stale,  # C8: 지속 PAUSE 관측(형제 차단기와 동일 표면)
        cumulative_drawdown_pct=cumulative_drawdown_pct,
        peak_equity_krw=ledger.peak_equity_krw,
        deposit_cash_krw=live_cash.deposit_cash_krw if live_cash is not None else None,
        gross_exposure_krw=gross.gross_krw,
        gross_exposure_pct=gross_exposure_pct,
        gross_exposure_priced_fully=gross.priced_fully,
    )
    log.info("order_tick", extra={"tick": report.redacted()})
    return report


def run_order_loop(
    runtime: LiveRuntime,
    rt: OrderRuntime,
    boot: BootResult,
    *,
    candidates: Sequence[CandidateItem] = (),
    kill_switch_path: Path | None = None,
    entry_pause_path: Path | None = None,  # B-2: 운영자 진입 pause 파일(kill 형제·매 틱 fail-safe 재읽기)
    require_trading_arm: bool = False,  # B-1-4: opt-in expiring-arm gate (default off = unchanged)
    arm_path: Path | None = None,       # B-1-4: where the trading arm is read (shared state root)
    auto_kill_on_breach: bool = False,  # R2-a: opt-in (main injects env AUTO_KILL_ON_BREACH, default true)
    protective_blocked: Callable[[], Iterable[str]] = tuple,
    account_equity: float = 0.0,
    daily_pnl_pct: float = 0.0,
    data_quality_status: str = "OK",
    alert: Callable[[str], None] | None = None,
    max_ticks: int | None = None,
    max_runtime_sec: float | None = None,
    interval_sec: float = 5.0,
    sleep_fn: Callable[[float], None] = time.sleep,
    now_fn: Callable[[], datetime] = utc_now,
    mono_fn: Callable[[], float] = time.monotonic,
    stale_protection: StaleProtectionParams | None = None,
    anticipatory_params: AnticipatoryParams | None = None,
    news_monitor: NewsDisclosureMonitor | None = None,
    news_invalidation_params: NewsInvalidationParams | None = None,
    ladder_params: LadderParams | None = None,
    dynamic_placement_enabled: bool = True,
    reap_params: ReapParams | None = None,
    candidate_reloader: Callable[[], Sequence[CandidateItem]] | None = None,
    heartbeat: Callable[[int, str], None] | None = None,
    notify_transition: Callable[[str], None] | None = None,
    scheduler: ObserveScheduler | None = None,
    entry_ledger: ScenarioQueueReloader | None = None,  # S5-4 큐 진입 원장(order_tick 로 전달·None=미배선)
    band_advance_enabled: bool = False,  # EB-6 EntryBand advance 파리티
    band_wait_enabled: bool = True,
    retest_latch_enabled: bool = True,
    retest_buffer_pct: float = 0.5,
    retest_tol_pct: float = 0.5,
    retest_hold_n: int = _RETEST_HOLD_N_DEFAULT,
    retest_wick_body_ratio: float = _RETEST_WICK_BODY_RATIO_DEFAULT,
    policy_lineage: PolicyLineage | None = None,
) -> list[OrderTickReport]:
    """Drive ``order_tick`` under the boot plan. ``max_ticks=None`` runs until stopped.

    Designed to run UNDER :func:`supervise` (S7 wires ``main``): a clean return (max_ticks
    reached) is an intentional stop the supervisor does not restart; an exception is a crash
    it does. The kill switch is RE-READ from disk EACH tick (read_active, fail-safe ACTIVE on
    a corrupt file) so an externally-flipped switch is observed mid-run — a long-lived loop
    must never miss an external trip (b3 critique, MAJOR). ``now`` is re-read each tick too so
    the continuous-session gate tracks the wall clock.

    The managed set is seeded from ``boot.managed`` and the boot-frozen blocked / quarantined
    sets pass through every tick. order_tick EVOLVES the managed set in place: deferred entry
    fills become Positions (D'), protective exits close them (D''/F, S6). The :class:`LoopLedger`
    is owned HERE and threaded through every tick — it carries the cross-tick accounting (the
    resurrection guard, accumulated realized P&L, naked-alert dedup) that a single tick cannot
    hold. ``account_equity`` is sourced LIVE each tick from balance output2 (tot_evlu_amt); the
    injected value is only the fallback when that summary is absent. A4: the same poll also sources
    the cash/deposit view (AccountCash) — observed on OrderTickReport, not yet a sizing gate.

    DURABLE PERSISTENCE (S7+): after every tick the current managed positions are persisted to the
    durable store (preserving the operator's ``declared_external``). This is what makes the S7
    re-boot meaningful — without it the store would stay at its boot value and a restart while
    holding a bot position would re-read an EMPTY store and HALT the position as unattributable.
    A persist failure does NOT crash the loop (the synthetic stops must keep running) — it is
    surfaced LOUDLY (critical log + alert) and degrades safely: the prior tick's save is the floor,
    and a sustained failure simply means a restart re-boots from slightly-stale state and reconciles
    against the live balance (HALT/clamp on any drift), never a silent loss. The daily realized P&L
    is persisted WITH its trading date (durable date-keyed daily gate, Risk Reviewer MAJOR-2): a
    same-day restart restores it (the day's losses are no longer forgotten), a new day resets it.
    The remaining half of MAJOR-2 — a LIVE equity denominator (vs the static injected one) — lands
    with the equity-sourcing slice; until then the daily-loss gate stays advisory (warned each run).
    """
    from stockbot.shared.legacy_retirement import require_legacy_authority
    require_legacy_authority()
    managed = dict(boot.managed)
    # S5-4 step4 boot reconcile: ENTERED_* 큐 레코드를 boot 실보유(managed)와 대조 — 일치=handoff(evict),
    # 불일치(fired인데 포지션 없음)=경보+수동검토(재발주 금지). 실포지션 안전(naked/무보호)은 위
    # boot_rehydrate_or_halt 가 이미 담당 — 이건 큐 원장 정리·고아 관측(entry_ledger None=미배선 skip).
    if entry_ledger is not None:
        entry_ledger.reconcile_pending(
            {p.symbol for p in managed.values()},
            submitted_symbols={intent.symbol for intent in boot.open_buys.values()},
            now=now_fn(), alert=alert,
        )
    # Seed the ledger with the durable daily P&L restored at boot. order_tick's first pass resets
    # it iff the trading date has rolled over since it was persisted (a new day -> 0); a same-day
    # restart keeps it, so the daily-loss gate no longer forgets the day's realized losses (MAJOR-2).
    ledger = LoopLedger(
        realized_pnl_krw=boot.daily_realized_pnl_krw,
        realized_pnl_date=boot.realized_pnl_date,
        open_buys=dict(boot.open_buys),  # Fix D: carry surviving in-flight intents across the restart
        peak_equity_krw=boot.peak_equity_krw,  # A3: restore durable cumulative-DD high-water mark
        # R3-s2 L1: restore the durable daily-loss denominator anchor (same-day restart keeps it; a
        # new day re-freezes via the date mismatch in _tick_sync). 0.0/"" seed = not yet frozen.
        # v3-safety F1: session_anchor_live 는 기본 True(확정) — 복원된 앵커는 재동결되지 않는다.
        session_anchor_equity_krw=boot.session_anchor_equity_krw,
        session_anchor_date=boot.session_anchor_date,
        # M-7 time-stop: restore per-symbol seen-session sets so bars_held survives a restart. Copy
        # each set (the ledger mutates it per tick; never alias the frozen boot snapshot).
        seen_trading_dates={s: set(d) for s, d in boot.seen_trading_dates.items()},
        # M-4 S2: boot 이 소비하고 남긴 in-flight add 마커(미체결·same-day) — ADD 재발화 차단 유지.
        pyramid_add_markers=dict(boot.pyramid_add_markers),
        # 사다리: boot 이 유효성 대조 후 남긴 armed leg2 트리거 + 잔존 leg2 in-flight 마커(재발화 차단).
        ladder_triggers=dict(boot.ladder_triggers),
        ladder_leg2_markers=dict(boot.ladder_leg2_markers),
    )

    def _persist_state() -> None:
        """현 durable 상태(managed+ledger)를 원자 저장 — end-of-tick save 와 ADD 페이즈 mid-tick 마커
        persist 의 **단일 소스**(조립 드리프트 0). OSError 는 호출측이 각자 처분(end-of-tick=경고 후
        계속·mid-tick=마커 롤백+add 스킵). managed/ledger 는 클로저 캡처(호출 시점 상태로 조립)."""
        rt.position_store.save(
            RuntimeState(
                positions=dict(managed),
                declared_external=boot.declared_external,
                daily_realized_pnl_krw=ledger.realized_pnl_krw,
                realized_pnl_date=ledger.realized_pnl_date,
                open_buys=dict(ledger.open_buys),
                peak_equity_krw=ledger.peak_equity_krw,  # A3: persist HWM each tick (restart preserves DD)
                # R3-s2 L1: persist the daily-loss denominator anchor + its date each tick.
                session_anchor_equity_krw=ledger.session_anchor_equity_krw,
                session_anchor_date=ledger.session_anchor_date,
                # M-7 time-stop: persist per-symbol seen-session sets each tick (restart preserves
                # bars_held — a same-day/overnight restart no longer resets the stall horizon).
                seen_trading_dates=ledger.seen_trading_dates,
                # M-4 S2: in-flight add 멱등 마커(broker 콜 前 mid-tick persist + end-of-tick 동반).
                pyramid_add_markers=dict(ledger.pyramid_add_markers),
                # 사다리 live 배선: armed leg2 트리거 + leg2 in-flight 마커(broker 콜 前 mid-tick persist
                # + end-of-tick 동반 — 재시작이 arm/앞당김 추적/in-flight 를 잃지 않게).
                ladder_triggers=dict(ledger.ladder_triggers),
                ladder_leg2_markers=dict(ledger.ladder_leg2_markers),
            )
        )
    # flow/10 학습루프 sink: TradeEvent 를 partition.log_dir/trade_events-<date>.jsonl 로 흘린다(alerts.jsonl·
    # risk_score.jsonl 형제 위치). 가산 관측 — 주문/체결/realized 경로 무변경(order_tick 이 fail-soft 호출).
    # D4 날짜파티션: 파티션 date 는 setup 에서 now_fn 을 추가로 읽지 않고(per-tick 1-read 불변식 보존) order_tick
    # 이 매 틱 이미 산출하는 trading_date(KST)로 bind(아래 order_tick:bind_session_date) — cross-midnight 정확.
    journal = TradeJournalSink(runtime.partition.log_dir, policy_lineage=policy_lineage)
    # Surface the boot reconcile outcome ONCE up front (Risk Reviewer MAJOR-1): the supervised
    # entry only logged the LiveRuntime summary, so clamp/surplus survivors — real bot inventory
    # held but NOT managed (re-protection deferred) — were never alerted at boot. They are
    # additionally surfaced as naked every tick now (bot_owned union), but the operator must learn
    # at boot that an unprotected bot position exists and needs triage.
    log.info("order_loop_boot", extra={"boot": boot.redacted()})
    if boot.blocked_symbols and alert is not None:
        alert(
            f"BOOT: clamp/surplus survivors {sorted(boot.blocked_symbols)} are HELD but "
            f"UNPROTECTED (no synthetic stop — re-protection deferred) and BLOCKED from new "
            f"entries. Surfaced as naked each tick. Operator triage."
        )
    if boot.recovered and alert is not None:
        # Fix D: a crash-window BUY fill was re-adopted from its persisted intent with the intended
        # stop (synthetic stop RE-ARMED) instead of HALTing. Tell the operator it happened.
        alert(
            f"BOOT: recovered crash-window BUY fill(s) {sorted(boot.recovered)} from the durable "
            f"open-order intent — Position rebuilt at the broker's fill price with the intended "
            f"stop (synthetic stop re-armed). Verify against the broker."
        )
    if boot.pyramid_recovered and alert is not None:
        # M-4 S3: 크래시-윈도우 pyramid add 체결분을 durable 마커로부터 회복 grow(총-1R 스탑 재계산·
        # 재입양). 실자금 이벤트 — 운영자에게 표면화(위 recovered 의 add-side 대칭).
        alert(
            f"BOOT: recovered crash-window pyramid ADD fill(s) {sorted(boot.pyramid_recovered)} "
            f"from the durable add marker — position grown with the total-1R stop re-anchored. "
            f"Verify against the broker."
        )
    if boot.pyramid_add_markers and alert is not None:
        # M-4 S2: 미해소 in-flight add 마커 — 그 심볼의 ADD 재발화가 차단된 상태(첫 add 주문이 broker 에
        # 살아있을 수 있음). 자동 해소 = 체결 시 다음 boot 회복 grow / 미체결 시 다음 거래일 day-order 만료.
        alert(
            f"BOOT: unresolved pyramid ADD marker(s) {sorted(boot.pyramid_add_markers)} — ADD "
            f"re-fire BLOCKED on these symbols (the first add order may still be live at the "
            f"broker). Auto-resolves: fill → next-boot recovery grow; unfilled → next trading "
            f"day (KR day-order expiry). Operator: verify open orders (HTS)."
        )
    if boot.ladder_recovered and alert is not None:
        # 사다리 S3: 크래시-윈도우 leg2 체결분을 durable 마커로부터 회복 grow(rebuild 수학·재입양).
        alert(
            f"BOOT: recovered crash-window ladder leg2 fill(s) {sorted(boot.ladder_recovered)} "
            f"from the durable leg2 marker — position grown (weighted-avg entry, plan_stop fixed). "
            f"Verify against the broker."
        )
    if boot.ladder_leg2_markers and alert is not None:
        # 사다리 S2: 미해소 leg2 in-flight 마커 — 그 심볼 leg2 재발화 차단(첫 leg2 주문이 broker 에 살아있을
        # 수 있음). 자동 해소 = 체결 시 다음 boot 회복 grow / 미체결 시 다음 거래일 day-order 만료.
        alert(
            f"BOOT: unresolved ladder leg2 marker(s) {sorted(boot.ladder_leg2_markers)} — leg2 "
            f"re-fire BLOCKED on these symbols. Auto-resolves: fill → next-boot recovery grow; "
            f"unfilled → next trading day (KR day-order expiry). Operator: verify open orders (HTS)."
        )
    # ⓑ 점화 preflight (P4): RG-M2 gross-exposure cap은 open-BUY 인텐트 notional을 commit_price(limit/
    # entry, 결정론)로 센다. 배포 이전(pre-RG-M2) durable state에서 살아남은 인텐트는 commit_price가 없어
    # (None/비유한) _compute_gross_exposure가 snap/last/stop_loss FLOOR로 대체 → notional UNDER-count
    # (stop은 entry 아래)이고 그 종목분만큼 gross cap이 헐거워진다. 부팅 1회 표면화(차단 아님 — 진입은
    # 막지 않되 침묵하지 않는다). 조건은 gross 계산의 FLOOR 분기와 동일(commit_price is None or not isfinite).
    # ⚠️ 해소 경로(Codex /codex-safety LOW 정정): 정상 재시작은 이 인텐트를 durable state서 다시 로드하므로
    # "cold boot로 clear"가 아니다 — fresh OSM엔 이 레거시 order_id가 없어 prune 조건(:2473)도 안 맞는다.
    # BUY가 체결되면 boot이 실 entry가로 Position 재입양하며 자연 prune되고, broker서 죽은 주문이면 운영자가
    # reconcile 후 durable intent를 수동 정리해야 한다.
    legacy_open_buys = sorted(
        sym for sym, intent in ledger.open_buys.items()
        if intent.commit_price is None or not math.isfinite(intent.commit_price)
    )
    if legacy_open_buys and alert is not None:
        log.warning("boot_legacy_open_buys_no_commit_price", extra={"symbols": legacy_open_buys})
        alert(
            f"BOOT: open-BUY intent(s) {legacy_open_buys} have NO commit_price (legacy pre-RG-M2 "
            f"durable state) — their gross-exposure notional is a FLOOR (UNDER-counted), so the gross "
            f"cap is looser for them. They PERSIST in durable state until the BUY fills (boot then "
            f"re-adopts a real Position) — a normal restart does NOT clear them. If the order is dead "
            f"at the broker, reconcile against the broker and clear the durable intent manually."
        )
    reports: list[OrderTickReport] = []
    # C1a forward full-reload: when a ``candidate_reloader`` is wired, the candidate set is sourced
    # LIVE from it each tick (the INTRADAY scan refreshes the day's file 4x/day; without this the
    # trader trades the boot snapshot all session). The reloader CACHES the latest loaded list and
    # re-reads only on a file change, so it is cheap and — crucially — a supervised restart recovers
    # the latest set from the cache instead of reverting to the boot ``candidates`` (Codex safety
    # MAJOR). With no reloader (tests) the static ``candidates`` is used. Replacing the set only
    # affects NEW entries (managed positions are independent); a transient load error yields [] which
    # PAUSES entries — fail-safe, self-healing on the next good read.
    active_candidates: Sequence[CandidateItem] = candidates
    # B-1-4: note ONCE at boot that the arm gate is active (so an operator reading the log knows new
    # entries require a fresh arm). Log-only (no telegram) — a disarmed launchd run is the EXPECTED
    # guarded state, not an incident; the per-tick report ``trading_disarmed`` flag carries the actual
    # armed/disarmed state (no extra now_fn read here keeps the wall-clock strictly one read per tick).
    if require_trading_arm:
        log.warning(
            "trading_arm_gate_active",
            extra={"arm_path": str(arm_path) if arm_path else None},
        )
    n = 0
    # F-6: 틱-내 진행 심장 — 순차 KIS 폴/manage 가 틱을 수십 초~수 분으로 늘려도 heartbeat 가
    # 30s 간격으로 뛰어 checker(180s) 오탐을 없앤다(스탬프 = 루프 진행 자체·데몬 스레드 아님).
    _pulse = make_progress_pulse(heartbeat)
    start_mono = mono_fn()  # wall-clock anchor for the optional --max-runtime-sec session stop
    while max_ticks is None or n < max_ticks:
        tick_mono = mono_fn()  # P2-2: monotonic clock for the adaptive poll scheduler (one read/tick)
        if candidate_reloader is not None:
            active_candidates = candidate_reloader()
        kill = read_active(kill_switch_path) if kill_switch_path is not None else False
        # B-2: 운영자 진입 pause — kill 동형 매 틱 재읽기(fail-safe: 손상=paused 보수·미배선=None→False)
        paused = read_pause_active(entry_pause_path) if entry_pause_path is not None else False
        tick_now = now_fn()  # ONE wall-clock read this tick — arm expiry + order_tick.now share it
        # B-1-4 trading arm: re-read EACH tick (like the kill switch) so an operator arming mid-run is
        # observed and an arm EXPIRING mid-session disarms entries on the next tick. Opt-in: with
        # require_trading_arm off the arm is never consulted (disarmed=False → unchanged). Fail-CLOSED:
        # require_arm on but no arm_path (misconfig) → disarmed (block), never fail-open into trading.
        disarmed = require_trading_arm and (
            arm_path is None or not read_trading_arm(arm_path, tick_now)
        )
        # P1-3: snapshot the managed set BEFORE the tick (order_tick evolves it in place) so the
        # post-tick diff can surface discrete state transitions. (qty_open, state) only — observational.
        # managed 는 복합키이나 전이 메시지는 bare symbol(사용자 표시)이라 symbol-keyed 뷰로(오늘 1:1·
        # transitions 모듈 무접촉·byte-identical).
        prev_managed = (
            {p.symbol: (p.qty_open, _state_label(p.state)) for p in managed.values()}
            if notify_transition is not None else None
        )
        reports.append(
            order_tick(
                runtime,
                rt,
                managed,
                candidates=active_candidates,
                kill_switch_active=kill,
                entry_paused=paused,
                trading_disarmed=disarmed,
                boot_blocked=boot.blocked_symbols,
                quarantined=boot.quarantined,
                protective_blocked=protective_blocked(),
                account_equity=account_equity,
                daily_pnl_pct=daily_pnl_pct,
                data_quality_status=data_quality_status,
                alert=alert,
                now=tick_now,
                ledger=ledger,
                stale_protection=stale_protection,
                anticipatory_params=anticipatory_params,  # S0D-D1: 선제 손절 게이트
                news_monitor=news_monitor,  # S0D M-6: 보유 심볼 악재 공시 폴(간격 게이트·None=비활성)
                news_invalidation_params=news_invalidation_params,  # S0D M-6: 악재 즉시청산 판정 게이트
                ladder_params=ladder_params,  # 사다리 배분·버퍼(shadow 와 단일 소스)
                dynamic_placement_enabled=dynamic_placement_enabled,  # 동적 배치 env 스위치
                reap_params=reap_params,  # 사다리 leg2 VOLUME_GONE reap 임계
                scheduler=scheduler,       # P2-2: None → uniform poll (back-compat); set → adaptive budget
                now_mono=tick_mono,
                journal=journal,           # flow/10: 가산 TradeEvent sink(주문 경로 무변경·fail-soft)
                persist_state=_persist_state,  # M-4 S2: ADD 마커 broker 콜 前 durable persist(단일 소스)
                entry_ledger=entry_ledger,  # S5-4 큐 진입 원장(fire-after-save·advance·handoff·None=미배선)
                band_advance_enabled=band_advance_enabled,
                band_wait_enabled=band_wait_enabled,
                retest_latch_enabled=retest_latch_enabled,
                retest_buffer_pct=retest_buffer_pct,
                retest_tol_pct=retest_tol_pct,
                retest_hold_n=retest_hold_n,
                retest_wick_body_ratio=retest_wick_body_ratio,
                progress=lambda n=n: _pulse(n),  # F-6: 진행 심장(틱번호 조기 바인딩·스로틀은 pulse 내부)
            )
        )
        # R2-a AUTO-KILL ON BREACH (F1 무인 방어 공백 폐쇄): a DAILY-LOSS breach this tick trips the
        # GLOBAL kill switch so NEW entries freeze from the NEXT tick (read_active at the top of the
        # loop re-reads the file). KillSwitch.activate is idempotent (a fresh reader that loads ACTIVE
        # returns early — no re-write) and writes atomically to the SAME path read_active reads, so
        # this is the natural round-trip: breach → activate writes → next tick read_active True.
        # Exits are NEVER gated by the kill switch (evaluate_gate EXIT is unconditional), so this only
        # freezes entries — the protective/synthetic-stop SELL keeps running.
        # STR-5(`STRATEGY.md` §8 대표님 "그날만 멈추고 경고음"): ①누적 DD 는 더 이상 트립하지 않는다
        # (경고 + 사이징 0.5× + 회고 의제) ②일손실 트립은 **다음 KR 거래일 개장 시각 자동 해제** —
        # 그 시각(UTC)을 kill 파일에 각인하고 그때부터 스위치가 INACTIVE 를 보고한다. 날짜가 아니라
        # 시각인 이유: 달력일 기준이면 00:00 KST = 전날 11:00 ET 라 같은 kill 파일을 읽는 US 레인이
        # 미국 정규장 한가운데서 풀렸다(safety-audit S3-6). 거래일·시각을 모르면(캘린더 미상) 날조하지
        # 않고 무기한(수동 해제)으로 잠근다. 수동 트립은 종전대로 무기한.
        # Opt-in: default off leaves behaviour unchanged; main injects env AUTO_KILL_ON_BREACH
        # (default true, prior-first — paper onward).
        # The write is fail-soft: a kill-file write error must never crash the trading loop (the
        # RiskEngine already hard-blocks entries on the breach, and the alert already fired in assess).
        if auto_kill_on_breach and kill_switch_path is not None:
            _tick_report = reports[-1]
            _kill_reason: str | None = None
            _kill_release_at: str | None = None
            if _tick_report.daily_loss_breached:
                _kill_reason = f"auto:daily_loss_breach({_tick_report.daily_pnl_pct:.1f}%)"
                # 기준일 = 지금의 KR 캘린더 날짜(틱이 방금 끝난 시점) — 해제는 그 **다음 거래일 개장**.
                _breach_date = market_trading_date("KR")
                _release_day = add_trading_days(KR_MARKET, _breach_date, 1)
                _kill_release_at = (
                    release_at_market_open("KR", _release_day) if _release_day else None
                )
                if _kill_release_at is None:
                    log.warning(
                        "auto_kill_release_time_unknown",
                        extra={"trading_date": _breach_date, "action": "manual_release_only"},
                    )
            if _kill_reason is not None:
                try:
                    KillSwitch(kill_switch_path).activate(
                        _kill_reason, auto_release_at=_kill_release_at
                    )
                except OSError as exc:
                    log.critical("auto_kill_write_failed", extra={"error": repr(exc)})
                    if alert is not None:
                        alert(
                            f"AUTO-KILL WRITE FAILED: {exc} — breach detected ({_kill_reason}) but the "
                            f"kill file could not be written. New entries are STILL blocked by the "
                            f"RiskEngine this run; operator: trip the kill switch manually (HTS/dashboard)."
                        )
        # Persist the post-tick managed set so a restart re-derives the CURRENT positions (not the
        # boot snapshot). declared_external is preserved (re-saving bot positions must never drop
        # the operator's declaration). A persist failure is loud but non-fatal (see docstring).
        # M-4 S2: 조립은 _persist_state 단일 소스(ADD 페이즈 mid-tick 마커 persist 와 드리프트 0).
        try:
            _persist_state()
        except OSError as exc:
            log.critical("position_persist_failed", extra={"error": repr(exc)})
            if alert is not None:
                alert(
                    f"DURABLE PERSIST FAILED: {exc} — managed positions were NOT saved this tick. "
                    f"Loop continues (synthetic stops still run); a restart would re-boot from the "
                    f"last good save + balance reconcile. Operator: check the state disk."
                )
        # P1-3 calm transition push (after the durable save, observational): surface discrete state
        # transitions (진입/청산/부분청산/상태변화) to the operator. A calm tick (no change) is silent.
        # Sender is fail-soft (built fail-soft in main); placed after save so a notification can never
        # precede the durable record of the state it describes.
        if notify_transition is not None and prev_managed is not None:
            # 전이 diff 는 bare symbol 키(prev_managed 동형·메시지 표시용) — symbol-keyed managed 뷰.
            _lines = _detect_transitions(
                prev_managed, {p.symbol: p for p in managed.values()}
            )
            if _lines:
                # Batch all of THIS tick's transitions into ONE push (one enqueue, not one per line).
                # safe_fire: a transition-notify exception must never reach the loop (defense-in-depth).
                safe_fire(notify_transition, "\n".join(_lines), logger=log)
        n += 1
        # P1-2 liveness heartbeat: stamp AFTER the tick's durable save so a fresh stamp means a full
        # tick (poll + manage + persist) completed. safe_fire: the writer is internally fail-soft, but
        # the loop must not DEPEND on that — a heartbeat exception can never crash the tick. The
        # external checker alerts if this goes stale while status is still "running".
        safe_fire(heartbeat, n, "running", logger=log)
        if max_ticks is not None and n >= max_ticks:
            break
        # Deterministic session stop for unattended daily scheduling (mirrors run_observe_loop):
        # exit once the wall-clock budget elapses so the launchd job ends near market close instead
        # of running into the night. Read FRESH here (NOT the start-of-tick ``tick_mono``) so a long
        # tick that itself crosses the budget stops immediately — measuring at tick START would let one
        # EXTRA order-capable tick run past the deadline (Codex MAJOR). Checked AFTER the tick body so
        # at least one tick always runs (n already incremented).
        if max_runtime_sec is not None and (mono_fn() - start_mono) >= max_runtime_sec:
            break
        sleep_fn(interval_sec)
    # Clean exit (max_ticks / max_runtime reached) — stamp "stopped" so the checker knows this was an
    # INTENTIONAL stop, not a hang. A crash skips this (the loop raises out), leaving the last
    # "running" stamp to go stale → the checker alerts. (Never stamp "stopped" in a finally — that
    # would mask a genuine crash as a clean stop.)
    safe_fire(heartbeat, n, "stopped", logger=log)
    return reports


# --------------------------- S7: supervised entrypoint ---------------------------


def _make_alert(
    alert_log: Path, *, notify: Callable[[str], bool] | None = None
) -> Callable[[str], None]:
    """A DURABLE CRITICAL-alert sink: append to ``alerts.jsonl`` AND log at CRITICAL.

    Operationally important alerts (naked inventory, daily-loss breach, submit failures, stale
    protective exits, a supervisor halt) must never live only in volatile memory. A disk error
    on the durable append must not crash the loop — the CRITICAL log line already surfaced the
    alert — so it degrades to a logged write failure, never silently swallowed.

    P1-1: ``notify`` (when given) fans the SAME message out to Telegram (the operator's phone) AFTER
    the durable write — the durable log is the floor, the fan-out the ceiling, so a slow/failing
    notifier can never cost the durable record or crash the loop. Delegates to the single shared
    sink factory (:func:`trade.infra.notify.make_alert_sink`) so the order loop and the
    observe loop share ONE alert-channel implementation; ``logger=log`` keeps the CRITICAL line
    attributed to the order loop (unchanged behavior for callers that pass no notifier).
    """
    return make_alert_sink(durable_log=alert_log, notify=notify, logger=log)


def _resolve_trading_arm_path(settings: Settings) -> Path:
    """B-1-4: the trading-arm file the operator writes (``--arm-minutes``) and the loop reads each
    tick. Like the kill switch it is ONE operator control at the shared state root (not a run
    artifact). ``TRADING_ARM_PATH`` overrides; else DATA_STATE_DIR/trading_arm.json. Absolute so
    the arming process and the loop see the SAME file regardless of cwd (fail-closed=disarmed if not)."""
    override = settings.get("TRADING_ARM_PATH")
    if override:
        return Path(override).resolve()
    state_root = settings.get("DATA_STATE_DIR", DATA_STATE_DIR) or DATA_STATE_DIR
    path = (Path(state_root) / TRADING_ARM_FILE).resolve()
    # Absolute-path warning (mirrors _resolve_kill_switch_path): a relative DATA_STATE_DIR resolves
    # against cwd, so the ARMING process (operator, possibly a different cwd) and the loop could point
    # at DIFFERENT files — the operator arms file A while the loop reads file B (absent → DISARMED).
    # That mis-resolution fails SAFE (disarmed) but silently defeats an intended arm, so warn the
    # operator to set an absolute path (launchd fixes WorkingDirectory, so it is consistent there).
    if not Path(state_root).is_absolute():
        log.warning(
            "trading_arm_relative_state_root",
            extra={
                "state_root": state_root,
                "resolved": str(path),
                "detail": "DATA_STATE_DIR is relative — resolved against cwd; set an absolute path "
                "so the arming process and the order loop share one trading-arm file regardless of cwd",
            },
        )
    return path


def run_supervised_order_loop(
    runtime: LiveRuntime,
    *,
    candidates: Sequence[CandidateItem] = (),
    finding_sink: Callable[[dict[str, object]], None] | None = None,
    kill_switch_path: Path | None = None,
    entry_pause_path: Path | None = None,  # B-2
    require_trading_arm: bool = False,  # B-1-4
    arm_path: Path | None = None,       # B-1-4
    auto_kill_on_breach: bool = False,  # R2-a: main injects env AUTO_KILL_ON_BREACH (default true)
    account_equity: float = 0.0,
    alert: Callable[[str], None] | None = None,
    max_ticks: int | None = None,
    max_runtime_sec: float | None = None,
    interval_sec: float = 5.0,
    sleep_fn: Callable[[float], None] = time.sleep,
    now_fn: Callable[[], datetime] = utc_now,
    supervisor_params: SupervisorParams | None = None,
    supervisor_now_fn: Callable[[], float] = time.monotonic,
    build_runtime: Callable[[], OrderRuntime] | None = None,
    indicators_factory: Callable[[KisReadOnlyClient], IndicatorFeed] | None = None,
    risk_params: RiskParams | None = None,
    manage_params: ManageParams | None = None,
    sizing_params: SizingParams | None = None,
    activation_params: ActivationParams | None = None,
    stale_protection: StaleProtectionParams | None = None,
    anticipatory_params: AnticipatoryParams | None = None,
    news_monitor: NewsDisclosureMonitor | None = None,
    news_invalidation_params: NewsInvalidationParams | None = None,
    ladder_params: LadderParams | None = None,
    dynamic_placement_enabled: bool = True,
    reap_params: ReapParams | None = None,
    candidate_reloader: Callable[[], Sequence[CandidateItem]] | None = None,
    heartbeat: Callable[[int, str], None] | None = None,
    notify_transition: Callable[[str], None] | None = None,
    scheduler: ObserveScheduler | None = None,
    entry_ledger: ScenarioQueueReloader | None = None,  # S5-4 큐 진입 원장(run_order_loop 로 전달·None=미배선)
    band_advance_enabled: bool = False,
    band_wait_enabled: bool = True,
    retest_latch_enabled: bool = True,
    retest_buffer_pct: float = 0.5,
    retest_tol_pct: float = 0.5,
    retest_hold_n: int = _RETEST_HOLD_N_DEFAULT,
    retest_wick_body_ratio: float = _RETEST_WICK_BODY_RATIO_DEFAULT,
    quote_stack: QuoteStack | None = None,
    disabled_strategies: frozenset[str] = frozenset(),
    conviction_params: ConvictionParams | None = None,
    loose_entry_params: LooseEntryParams | None = None,
    size_mult_params: SizeMultParams | None = None,
    kosdaq_index_iscd: str | None = None,
    entry_confirm_params: EntryConfirmParams | None = None,
    watcher_params: WatcherParams | None = None,
    official_turnover_lookup: Callable[[str, str], float] | None = None,  # L1-2: ADV 분모 seam
    interpretation_path: Path | None = None,   # O-1: main 이 env-resolved 경로 주입(미주입 = 팩토리 자가 유도)
    surface_snapshot_path: Path | None = None,  # O-1: SAME env(DATA_OBSERVE_DIR) — writer/shadow 와 단일 해석
    policy_lineage: PolicyLineage | None = None,
) -> SupervisorReport:
    """Boot-reconcile + ``run_order_loop`` UNDER crash-restart supervision (S7).

    Each (re)start REBUILDS a fresh :class:`OrderRuntime` (fresh OSM / sidecar — the prior
    in-memory order state is DISCARDED) and RE-BOOTS from durable truth: ``boot_rehydrate_or_halt``
    re-derives the managed set from the durable ``position_store`` reconciled against the live
    balance. So an in-process restart never carries crashed / half-applied in-memory order state
    forward — the durable state + the broker balance are the source of truth, re-read every
    restart. (In paper the balance is the ONLY broker truth — there is no working-order inquiry —
    so a restored order sidecar would have no consumer; its durable persistence stays deferred to
    prod, principle D, NOT a silent skip.)

    OrderLoopHalt (unattributable held inventory) and StateStoreError (a corrupt / wrong-version
    durable store) are DELIBERATE stops, not crashes: neither self-heals on restart, so we CATCH
    both and return cleanly — supervise then treats them as intentional stops (no restart). Leaving
    them unhandled would make :func:`supervise` restart-storm into the same failure until the
    breaker trips. Any OTHER exception propagates as a genuine crash (backoff-restart, breaker on a
    storm). ``build_runtime`` is injectable for tests; production builds the gated OrderRuntime.

    ``daily_pnl_pct`` is intentionally NOT carried across restarts: the in-memory realized-P&L
    ledger resets on a re-boot, so the daily-loss MTM counts only THIS run's realized P&L (plus
    live unrealized). A durable daily-P&L aggregate is a deferred refinement — surfaced here, not
    hidden — and harmless while equity sourcing keeps the MTM inert (account_equity defaults 0).
    """

    from stockbot.shared.legacy_retirement import require_legacy_authority
    require_legacy_authority()
    def _build() -> OrderRuntime:
        if build_runtime is not None:
            return build_runtime()
        return build_order_runtime(
            runtime, finding_sink=finding_sink, sleep_fn=sleep_fn,
            indicators_factory=indicators_factory,
            risk_params=risk_params,
            manage_params=manage_params,
            sizing_params=sizing_params,
            activation_params=activation_params,
            alert=alert,
            quote_stack=quote_stack,  # P2-6: quote-split survives supervised restarts (rebuilt runtimes reuse it)
            disabled_strategies=disabled_strategies,  # P1: 격리 전략(재기동에도 유지)
            conviction_params=conviction_params,  # P2: 등급 파라미터(재기동에도 유지)
            loose_entry_params=loose_entry_params,
            size_mult_params=size_mult_params,  # P3(재기동에도 유지)
            kosdaq_index_iscd=kosdaq_index_iscd,  # 안 B: KOSDAQ 레짐 지수코드(재기동에도 유지)
            entry_confirm_params=entry_confirm_params,  # S0D X-A(재기동에도 유지)
            watcher_params=watcher_params,  # S0D X-2(재기동에도 유지)
            official_turnover_lookup=official_turnover_lookup,  # L1-2(재기동에도 유지)
            interpretation_path=interpretation_path,  # O-1: env-resolved(재기동에도 유지)
            surface_snapshot_path=surface_snapshot_path,  # O-1: env-resolved(재기동에도 유지)
        )

    def _target() -> None:
        try:
            # _build() is INSIDE the try: constructing the gated KisOrderClient raises
            # OrderGateError when env!=paper or ENABLE_TRADING is off. That is a deliberate
            # config stop (a non-trading env running the order entrypoint), NOT a crash to
            # retry — restarting would just re-raise the same gate error until the breaker
            # trips. Treat it like HALT / StateStoreError: clean return, no restart-storm.
            rt = _build()
            boot = boot_rehydrate_or_halt(rt)
            run_order_loop(
                runtime, rt, boot,
                candidates=candidates,
                kill_switch_path=kill_switch_path,
                entry_pause_path=entry_pause_path,  # B-2
                require_trading_arm=require_trading_arm,
                arm_path=arm_path,
                auto_kill_on_breach=auto_kill_on_breach,  # R2-a
                account_equity=account_equity,
                alert=alert,
                max_ticks=max_ticks,
                max_runtime_sec=max_runtime_sec,
                interval_sec=interval_sec,
                sleep_fn=sleep_fn,
                now_fn=now_fn,
                stale_protection=stale_protection,
                anticipatory_params=anticipatory_params,  # S0D-D1
                news_monitor=news_monitor,  # S0D M-6: 보유 심볼 악재 공시 폴(재기동에도 유지)
                news_invalidation_params=news_invalidation_params,  # S0D M-6: 악재 즉시청산 판정 게이트
                ladder_params=ladder_params,  # 사다리 배분·버퍼(재기동에도 유지)
                dynamic_placement_enabled=dynamic_placement_enabled,  # 동적 배치 env 스위치
                reap_params=reap_params,  # 사다리 leg2 VOLUME_GONE reap 임계
                candidate_reloader=candidate_reloader,
                heartbeat=heartbeat,
                notify_transition=notify_transition,
                scheduler=scheduler,  # P2-2: persistent across supervised restarts (monotonic clock continuous)
                entry_ledger=entry_ledger,  # S5-4 큐 진입 원장(fire-after-save·advance·handoff)
                band_advance_enabled=band_advance_enabled,
                band_wait_enabled=band_wait_enabled,
                retest_latch_enabled=retest_latch_enabled,
                retest_buffer_pct=retest_buffer_pct,
                retest_tol_pct=retest_tol_pct,
                retest_hold_n=retest_hold_n,
                retest_wick_body_ratio=retest_wick_body_ratio,
                policy_lineage=policy_lineage,
            )
        except OrderGateError as exc:
            log.critical("order_gate_closed", extra={"reason": str(exc)})
            if alert is not None:
                alert(
                    f"ORDER GATE CLOSED: {exc} — env is not a trading env (needs KIS_ENV==prod AND "
                    f"ENABLE_TRADING AND CONFIRM_LIVE_TRADING); order loop NOT started. NOT auto-restarted."
                )
            return  # clean return: deliberate config stop, never a restart-storm
        except OrderLoopHalt as exc:
            log.critical("order_loop_halt", extra={"reason": str(exc)})
            if alert is not None:
                alert(
                    f"ORDER LOOP HALT: {exc} — trading not started/continued; operator must "
                    f"triage the unattributable inventory. NOT auto-restarted."
                )
            return  # clean return: a deliberate stop, never a restart-storm
        except StateStoreError as exc:
            # A corrupt / wrong-version durable store will NOT self-heal on restart — restarting
            # into the same load failure would just churn until the breaker trips. Treat it like
            # HALT: a deliberate stop the operator must repair, not a crash to retry.
            log.critical("durable_store_corrupt", extra={"reason": str(exc)})
            if alert is not None:
                alert(
                    f"DURABLE STATE CORRUPT: {exc} — cannot safely re-derive positions; trading "
                    f"NOT started. NOT auto-restarted (a corrupt store does not self-heal) — "
                    f"operator must repair the state file."
                )
            return  # clean return: deliberate stop, never a restart-storm

    return supervise(
        _target, params=supervisor_params,
        now_fn=supervisor_now_fn, sleep_fn=sleep_fn, alert=alert,
    )


def _parse_args(argv: list[str] | None) -> argparse.Namespace:
    parser = argparse.ArgumentParser(
        description="v3_trader order-capable live loop (S7, gated live: KIS_ENV==prod AND "
        "ENABLE_TRADING AND CONFIRM_LIVE_TRADING)"
    )
    parser.add_argument("--env-file", required=True, help="Path to trader env file")
    # F-7: observe(2.0)와 동일 기본 — 실측 틱은 작업량 지배라 sleep 델타는 미미하나, cadence 파라미터가
    # 모드별로 갈리면 파리티 감사가 매번 "잔여 델타"를 달고 다닌다. 단일 기본으로 소거.
    parser.add_argument("--interval", type=float, default=2.0, help="Seconds between ticks")
    parser.add_argument(
        "--max-ticks", type=int, default=None,
        help="Stop after N ticks (default: run until stopped / crash)",
    )
    parser.add_argument(
        "--max-runtime-sec", type=float, default=None,
        help=(
            "Stop after N wall-clock seconds (deterministic session end for unattended daily "
            "scheduling — e.g. 23400 ≈ 6.5h from a 09:00 start). Default: no wall-clock limit."
        ),
    )
    parser.add_argument(
        "--account-equity", type=float, default=0.0,
        help=(
            "Equity base for sizing + the MTM daily-loss/drawdown gates. 0 (default) = LIVE-sourced "
            "from output2.tot_evlu_amt each tick — the operational value for live ignition. A POSITIVE "
            "value is a TEST inject: sizing is OVERWRITTEN by live equity when sourcing succeeds; the "
            "daily-loss DENOMINATOR is a per-day frozen anchor (R3-s2 L1) — an inject-frozen anchor is "
            "re-frozen ONCE by the day's first successful live sourcing (v3-safety F1). If sourcing "
            "fails the inject becomes a STALE fallback that PAUSES new entries (EQUITY_SOURCE_STALE). "
            "Use 0 for live."
        ),
    )
    parser.add_argument("--log-json", action="store_true", help="Force JSON log lines")
    parser.add_argument(
        "--arm-minutes", type=float, default=0.0,
        help=(
            "B-1-4 trading arm: arm NEW entries for N minutes from boot (writes the shared trading-arm "
            "file). ONLY consulted when REQUIRE_TRADING_ARM=true; then entries are PAUSED unless a FRESH "
            "arm exists, so an unattended launchd run (which never passes this) places no BUYs even if "
            "ENABLE_TRADING is left on. Arm one attended session (e.g. 480 ≈ 8h); it EXPIRES afterward. "
            "Exits / kill switch / position management are NEVER arm-gated. 0 (default) = do not arm."
        ),
    )
    parser.add_argument(
        "--no-live-indicators", action="store_true",
        help=(
            "SHADOW DEFAULT opt-OUT (tests/debug). By default a paper run builds the live KIS "
            "indicator feed (rvol/atr) so activation fires and paper entries accrue forward data. "
            "Pass this to force NullIndicatorFeed (rvol/atr 0 -> live entries a structural 0)."
        ),
    )
    return parser.parse_args(argv)


def main(argv: list[str] | None = None) -> None:
    """Boot the gated live runtime and run the ORDER-CAPABLE loop under crash-restart supervision.

    Boot guard runs FIRST (TraderEnvGuard); then build_live_runtime secures the mode partition
    before anything writes (a prod env routes to the LIVE partition, F5). The order client's
    construction (inside build_order_runtime, per restart) RE-ASSERTS the env==prod AND
    ENABLE_TRADING AND CONFIRM_LIVE_TRADING gate, so a non-trading env fails loudly rather than
    running a loop that silently cannot trade.
    """
    from stockbot.shared.legacy_retirement import require_legacy_authority
    require_legacy_authority()
    args = _parse_args(argv)
    settings = load_env(args.env_file)
    try:
        TraderEnvGuard.check(settings)
    except Exception as exc:  # boot guard failure must exit non-zero
        log.critical("Boot guard failed: %s", exc)
        sys.exit(1)
    configure_logging(
        level=settings.get("LOG_LEVEL", "INFO") or "INFO",
        json_output=args.log_json or settings.get_bool("LOG_JSON", True),
    )

    # F5 (S4 S2-1): a real-money prod run must write to a PHYSICALLY disjoint LIVE partition
    # (shared/state/live/), never the paper store — otherwise a live tape could name the same file
    # as a paper one (the V2 dual-ledger 死). Route KIS_ENV=prod → RunMode.LIVE; paper stays PAPER.
    env = (settings.get("KIS_ENV", "") or "").strip().lower()
    run_mode = RunMode.LIVE if env == "prod" else RunMode.PAPER
    runtime = build_live_runtime(
        settings, now_iso=utc_now_iso(), nonce=secrets.token_hex(2), mode=run_mode,
    )
    log.info("order_boot", extra={"boot": runtime.redacted()})

    reconcile_log = runtime.partition.log_dir / _RECONCILE_LOG_NAME
    # P1-1: CRITICAL alerts (naked / daily-loss / drawdown / equity-stale / kill-resting-buy / halt /
    # submit failures …) fan out to Telegram so the operator learns of a hazard WITHOUT watching the
    # dashboard. The fan-out is NON-BLOCKING (BackgroundNotifier: a daemon thread does the POST) — the
    # alert sink is invoked from inside order_tick (a DATA_STALE alert fires BEFORE the stale protective
    # SELL), so a synchronous Telegram POST would delay a protective exit (Codex CRITICAL). The durable
    # alerts.jsonl write still happens synchronously BEFORE the enqueue (the floor). Disabled-gracefully
    # when token/chat_id are unset/placeholder (send() no-op). Token is never logged (httpx logger raised).
    # timeout=4.0 BOUNDS each background POST so it stays under flush()'s 10s exit budget — else a slow
    # terminal alert would still be in-flight when flush() returns and be lost at exit (Codex MAJOR).
    from stockbot.surface.delivery_receipt import make_delivery_receipt_sink

    notifier = BackgroundNotifier(
        TelegramNotifier.from_settings(settings, timeout=4.0),
        receipt=make_delivery_receipt_sink(
            runtime.partition.log_dir / "telegram_delivery_receipts.jsonl"
        ),
    )
    alert = _make_alert(runtime.partition.log_dir / _ALERT_LOG_NAME, notify=notifier.send)

    # ⓐ 점화 preflight (P4): --account-equity는 라이브 잔고(output2.tot_evlu_amt)가 소싱되면 매 틱 그
    # 값으로 덮어쓰이는 TEST inject다. 양수 inject가 라이브에서 의미를 갖는 유일한 경우 = 소싱 실패로 stale
    # fallback이 되는 때인데, 그건 이제 EQUITY_SOURCE_STALE로 신규 진입이 PAUSE된다(ⓒ). 즉 healthy run엔
    # 무의미·소싱실패 run엔 진입차단 trigger일 뿐 → 라이브 점화엔 0(=live-sourced)을 쓰라고 부팅 1회 경고.
    if args.account_equity > 0:
        log.warning("account_equity_injected", extra={"account_equity": args.account_equity})
        alert(
            f"PREFLIGHT: --account-equity {args.account_equity:.0f} is a TEST inject — it is "
            f"OVERWRITTEN by live equity (output2.tot_evlu_amt) when sourcing succeeds, and if "
            f"sourcing fails it is a STALE fallback that PAUSES new entries (EQUITY_SOURCE_STALE). "
            f"Use 0 (the default = live-sourced) for live ignition."
        )

    # B-1-4 trading arm (opt-in 무인 BUY 방어): REQUIRE_TRADING_ARM이 켜져 있으면 신규 진입은 '신선한
    # arm'(미래 만료시각)이 있어야만 제출된다. --arm-minutes N으로 attended 세션 1회 무장하면 N분 뒤
    # 만료 → 다음날 무인 launchd 실행(이 플래그 미전달)은 arm 없음→매수 0(ENABLE_TRADING 방치해도 구조적
    # 차단). exits/kill/관리는 arm 무관. require_arm OFF(기본)면 arm 미참조=기존 동작 불변.
    require_trading_arm = settings.get_bool("REQUIRE_TRADING_ARM", False)
    arm_path = _resolve_trading_arm_path(settings)
    if args.arm_minutes > 0:
        # write_json raises AtomicWriteError (⊂ OSError) on disk-full/permission. Don't let an arm
        # WRITE failure crash main() before the loop boots — that would also abandon management of
        # any EXISTING positions. Degrade SAFELY: alert + proceed; with no arm written the loop runs
        # DISARMED (require_arm on → entries paused, exits/management still run). Fail-closed (deep-
        # review completeness: arm write-failure path).
        try:
            armed_until = arm_for_minutes(arm_path, args.arm_minutes, utc_now())
            log.warning(
                "trading_arm_written",
                extra={"arm_minutes": args.arm_minutes, "armed_until_utc": armed_until.isoformat()},
            )
            alert(
                f"TRADING ARMED for {min(args.arm_minutes, MAX_ARM_MINUTES):.0f} min "
                f"(until {armed_until.isoformat()}). New entries are allowed until then; the arm "
                f"EXPIRES afterward so an unattended run places no BUYs. "
                f"{'REQUIRE_TRADING_ARM is OFF — the arm is not enforced (set it true to gate).' if not require_trading_arm else ''}"
            )
        except OSError as exc:
            log.error("trading_arm_write_failed", extra={"error": str(exc)})
            alert(
                f"TRADING ARM WRITE FAILED ({exc}) — no arm written. The loop proceeds "
                f"{'DISARMED (REQUIRE_TRADING_ARM on → new entries PAUSED; exits/management unaffected)' if require_trading_arm else '(REQUIRE_TRADING_ARM off → unchanged)'}. "
                f"Fix the state dir and re-arm."
            )

    # SHADOW DEFAULT (2026-06-15): a paper run builds the live KIS indicator feed AUTOMATICALLY
    # inside build_order_runtime (env==paper) — no flag — so rvol/atr are live, activation fires,
    # and paper entries accrue forward data. `--no-live-indicators` is the opt-OUT (tests/debug):
    # pass an explicit NullIndicatorFeed factory (wins over the paper default) so rvol/atr are 0 and
    # live entries are a structural 0. Default (factory None) -> the builder's paper-default feed.
    indicators_factory: Callable[[KisReadOnlyClient], IndicatorFeed] | None = None
    if args.no_live_indicators:
        def indicators_factory(client: KisReadOnlyClient) -> IndicatorFeed:
            return NullIndicatorFeed()

        log.warning(
            "live_indicators_disabled",
            extra={"note": "--no-live-indicators: rvol/atr forced to 0 — live entries are a structural 0"},
        )

    # P3-1: RiskParams 전체를 env에서 로드(이전엔 일부만=비대칭 갭). hard-block
    # 임계(spread/daily-loss/drawdown/rr/buffer/gross)·soft 임계·penalty 가중 전부 조정
    # 가능. env 미설정 시 _rp_def(=RiskParams 기본값)로 떨어져 동작 불변(원칙 G: 배선이지 값 변경 아님).
    # __post_init__가 모든 값을 범위검증 → 잘못된 env는 boot에서 fail-loud. daily_loss/drawdown 임계는
    # 루프 alert가 rt.risk_engine.params에서 LIVE로 읽으므로 alert↔block 단일소스(P3-1 desync 해소).
    _rp_def = RiskParams()
    # 포트폴리오 자본보존 4축(daily/DD/gross/heat)은 **공유 로더**가 읽는다 — observe(shadow)·US
    # shadow 등록 게이트가 같은 함수를 쓰므로 단일 장부의 한도가 프로세스마다 갈릴 수 없다.
    _portfolio_limits = load_portfolio_risk_limits(settings)
    risk_params = RiskParams(
        spread_max_pct=settings.get_float("SPREAD_MAX_PCT", _rp_def.spread_max_pct),
        daily_loss_limit_pct=_portfolio_limits.daily_loss_limit_pct,
        cumulative_drawdown_limit_pct=_portfolio_limits.cumulative_drawdown_limit_pct,
        min_rr_ratio=settings.get_float("MIN_RR_RATIO", _rp_def.min_rr_ratio),
        liquidation_buffer_pct=settings.get_float(
            "LIQUIDATION_BUFFER_PCT", _rp_def.liquidation_buffer_pct
        ),
        max_gross_exposure_pct=_portfolio_limits.max_gross_exposure_pct,
        portfolio_heat_limit_pct=_portfolio_limits.portfolio_heat_limit_pct,
        # F-3(PLAN §6-1) 동시 보유 수 캡 — **회귀 복원**. 2026-06-02 must-fix 로 구현했던 env 로드가
        # flow_V2 재설계서 소실돼 MAX_POSITIONS 가 **reader 없는 죽은 env** 였다(grep 실측 0건).
        # 미설정 -> None(off·구 거동). 설정 -> RiskParams 가 int>=1 을 boot fail-loud 검증.
        # observe/shadow 와 SAME env(F-7 파리티).
        max_positions=(
            settings.get_int("MAX_POSITIONS", 0)
            if settings.get("MAX_POSITIONS") is not None else None
        ),
        # S0D Phase0 P0-4: 손절폭 상한(sleeve 별 fraction). observe/shadow 와 SAME env.
        max_stop_pct_swing=settings.get_float("MAX_STOP_PCT_SWING", _rp_def.max_stop_pct_swing),
        # S0D Phase2 T-3: sleeve 최소 R:R(scenario_target 기반). observe/shadow 와 SAME env.
        min_rr_swing=settings.get_float("MIN_RR_SWING", _rp_def.min_rr_swing),
        rsi_overbought=settings.get_float("RSI_OVERBOUGHT", _rp_def.rsi_overbought),
        volume_ratio_min=settings.get_float("VOLUME_RATIO_MIN", _rp_def.volume_ratio_min),
        sector_score_weak=settings.get_float("SECTOR_SCORE_WEAK", _rp_def.sector_score_weak),
        penalty_data_warn=settings.get_float("PENALTY_DATA_WARN", _rp_def.penalty_data_warn),
        penalty_rsi_overbought=settings.get_float(
            "PENALTY_RSI_OVERBOUGHT", _rp_def.penalty_rsi_overbought
        ),
        penalty_mtf_misaligned=settings.get_float(
            "PENALTY_MTF_MISALIGNED", _rp_def.penalty_mtf_misaligned
        ),
        penalty_volume_low=settings.get_float("PENALTY_VOLUME_LOW", _rp_def.penalty_volume_low),
        penalty_sector_weak=settings.get_float("PENALTY_SECTOR_WEAK", _rp_def.penalty_sector_weak),
        penalty_regime_weak=settings.get_float("PENALTY_REGIME_WEAK", _rp_def.penalty_regime_weak),
        penalty_risk_flag=settings.get_float("PENALTY_RISK_FLAG", _rp_def.penalty_risk_flag),
    )
    # P3-1: 나머지 order-path 파라미터도 env 배선(이전엔 build_order_runtime/order_tick에서 default()로
    # 고정). manage(TP/trail R)·sizing(risk%/notional%/atr fallback)·decider(ENTER_SMALL fraction)·
    # stale(데이터갭 backstop). env 미설정 시 각 dataclass 기본값으로 동작 불변. __post_init__가 범위검증
    # → 잘못된 env는 boot fail-loud. SizingParams.atr_mult_by_tier(dict)는 JSON 파싱 필요라 env 미노출
    # (기본 V2 tier 유지) — scalar 임계만 조정 가능.
    # O-7 2단계: ManageParams 28필드 env 파싱 = load_manage_params 단일 지점(observe 와 같은
    # 함수 — 드리프트 표면 제거). RISK_CUT_* 는 로더 의도 제외(live 영속 미배선·§3-J — models.py 참조).
    manage_params = load_manage_params(settings)
    # O-7: SIZING/STOP/사다리 env 파싱 = 공유 로더 단일 지점(observe main 과 같은 함수 — 드리프트 불가).
    sizing_params = load_sizing_params(settings)
    ladder_params = load_ladder_params(settings)
    _retest = load_retest_knobs(settings)
    # 사다리 leg2 reap 임계(observe/shadow 와 SAME env·단일소스). live leg2 는 VOLUME_GONE 만 사용
    # (SUPPORT_LOST 는 fill-before-stop 편향으로 pending leg 비적용 — shadow consider_plan_key 규약).
    reap_params = ReapParams(
        support_lost_buffer_pct=settings.get_float(
            "REAP_SUPPORT_LOST_BUFFER_PCT", ReapParams().support_lost_buffer_pct
        ),
        rvol_floor=settings.get_float("REAP_RVOL_FLOOR", ReapParams().rvol_floor),
    )
    # 사다리 동적 leg 배치 스위치(observe/shadow 와 SAME env·기본 True·prior-first). False = 전 종목 구좌표.
    dynamic_placement_enabled = settings.get_bool("LADDER_DYNAMIC_PLACEMENT", True)
    _stale_def = StaleProtectionParams()
    stale_protection = StaleProtectionParams(
        enabled=settings.get_bool("STALE_PROTECTION_ENABLED", _stale_def.enabled),
        # F-6: 판정 축 = 초 (구 STALE_PROTECTION_TICKS/DATA_STALE_TICKS 틱 축은 폐기 — 틱 길이가
        # 수십 초~수 분으로 출렁여 위험 노출이 부정확했다).
        unpriced_grace_sec=settings.get_float(
            "STALE_PROTECTION_GRACE_SEC", _stale_def.unpriced_grace_sec
        ),
        proximity_r=settings.get_float("STALE_PROTECTION_PROXIMITY_R", _stale_def.proximity_r),
        stale_alert_sec=settings.get_float(
            "STALE_PROTECTION_ALERT_SEC", _stale_def.stale_alert_sec
        ),
        # S2-1/F-2: 스냅샷 나이 상한. <=0 = off(None) — 게이트 자체를 끄는 명시 노브(0 을 "즉시 stale"
        # 로 해석하면 무음 매매동결이라 fail-loud 대신 off 매핑). observe(shadow)가 SAME env 를 읽어
        # ShadowBook 에 주입 = 단일 소스(F-7 파리티·재검수 item5 드리프트 해소).
        max_snapshot_age_sec=(
            None if (_age := settings.get_float(
                "STALE_PROTECTION_MAX_AGE_SEC", _stale_def.max_snapshot_age_sec or 0.0
            )) <= 0 else _age  # off = 명시적 <=0 만. nan/inf 는 통과 → __post_init__ fail-loud(무음 무력화 차단)
        ),
    )
    # P3-1/P3-2: activation 게이트 임계(kospi_trend_min_20d_return_pct 포함)를 observe와 동일 헬퍼로
    # env 로드 → 라이브 진입 게이트와 observe dry-run이 같은 임계를 공유한다(단일소스). 미설정 시 기본값.
    activation_params = load_activation_params(settings)
    # C1a (S4-6c1): source candidates LIVE from the SCENARIO QUEUE reloader (cached, rehydrates only
    # on a scenario_queue.json change) so the supervised loop picks up intraday scan re-enqueues
    # (4x/day) — and recovers the latest active set from the queue across a restart (boot rehydrate) —
    # instead of trading the boot snapshot all session. The reloader's first current() rehydrates the
    # queue (WATCH/APPROACH resume), so no separate boot snapshot is needed.
    state_root = settings.get("DATA_STATE_DIR", DATA_STATE_DIR) or DATA_STATE_DIR
    from stockbot.app.runtime.control_requests import entry_cohort_allows

    candidate_reloader = ScenarioQueueReloader(
        settings,
        cohort_gate=lambda sid, revision, match_set, now: entry_cohort_allows(
            state_root, scenario_id=sid, scenario_revision=revision,
            match_set_id=match_set, now_utc=now.isoformat(),
        ),
        # DK-18 S2-①: 밴드 전이 관측 원장(band_transitions-<date>.jsonl) — observe 러너와 같은 mode
        # 파티션(reconcile_log 형제). 이 sink 가 없으면 paper/live 러너의 밴드 ABORT 는 로그로만 남는다.
        band_transition_sink=make_band_transition_sink(runtime.partition.log_dir),
    )
    # P1-2: per-tick liveness heartbeat at <DATA_STATE_DIR>/heartbeat_order.json (shared root, like
    # kill_switch.json — one external checker covers all loops). The external checker (launchd) alerts
    # if this stays "running" but goes stale = a hung/crashed loop that can't announce its own death.
    heartbeat = make_heartbeat_writer(state_root, "order", env=runtime.config.env)
    policy_lineage = resolve_policy_lineage(
        settings,
        state_root,
        code_fingerprint=current_code_fingerprint(),
        now_iso=utc_now_iso(),
        # L1-4: env 뿐 아니라 **적용 임계**(재교정 하한·참여율 상한)로 코호트를 가른다.
        applied_policy=applied_liquidity_policy(settings),
    )

    # P1-3: calm STATE-TRANSITION pushes (진입/청산/부분청산/상태변화) — INFORMATIONAL, distinct from the
    # CRITICAL alert channel: logs at INFO and pushes to Telegram, never touches alerts.jsonl (those are
    # hazards). Only a discrete transition fires (a calm tick is silent → no trailing-stop spam), policy
    # "전이 즉시만". Disabled-gracefully with the notifier (send() no-op); fail-soft (a notify outage can
    # never crash the loop — the durable position state already persisted before this runs).
    def _notify_transition(message: str) -> None:
        log.info("loop_transition", extra={"transition": message})
        try:
            notifier.send(message)
        except Exception as exc:  # a calm notification must never propagate into the trading loop
            log.error("transition_notify_failed", extra={"error": type(exc).__name__})

    # P2-2 ADAPTIVE POLL BUDGET (AC-4 sibling, order-path). The order loop polls FULL-depth snapshots
    # (with_depth=True → 2 KIS calls/snapshot: price + orderbook for spread_ok), so the universe of
    # candidates x 2 calls saturates the KIS rate limit each tick (~120 calls measured → the P2-4
    # proactive cap stays OFF until this lands). The scheduler caps CANDIDATE snapshots per tick to a
    # tier-prioritised budget; managed / held / open-BUY symbols are force-polled ON TOP, NEVER charged
    # to the budget (order_tick mandatory_watch). Budget unit = SNAPSHOTS (each = 2 calls), so the
    # default 8 ≈ 16 calls/tick (F-7: observe 와 통일·구 12≈24); CANDIDATE_SNAPSHOTS_PER_TICK tunes it once
    # the owner sees live KIS latency. base_tick_sec = --interval (loop cadence granularity; per-symbol
    # cadence emerges from tier + latency). Built ONCE and threaded through the supervised wrapper so it
    # PERSISTS across crash-restarts (the monotonic clock is process-continuous). default_jitter spreads
    # poll timing (thundering-herd avoidance). Full depth per poll = spread safety never degraded.
    scheduler = ObserveScheduler(
        SchedulerParams(
            # F-7: observe 와 SAME env·기본 8 통일(구 12 — 예산이 갈리면 shadow prior 낙관 편향.
            # 신선도 트랙 방향과도 정합: 후보 폴 4개 감축 = 틱 ~8콜 절약. 커버리지는 tier 가 조절).
            # SH-2.5③(2026-07-19): 구 ORDER_CANDIDATE_SNAPSHOTS_PER_TICK fallback 제거
            # (env 전수 0건 owner 확인). 예산 키는 이 공통 키 하나뿐이다.
            calls_per_tick=int(settings.get("CANDIDATE_SNAPSHOTS_PER_TICK") or "8"),
            base_tick_sec=args.interval,
        ),
        jitter=default_jitter,
    )

    # P2-6 quote-split (opt-in via KIS_QUOTE_* env): config errors fail-closed (operator just edited
    # env = the moment to fail loudly); a TOTAL auth failure on the boot probe falls back to the
    # single-key path with a CRITICAL alert — a transient KIS outage must not kill the trading day.
    quote_stack = None
    try:
        quote_stack = build_quote_stack(settings, http=runtime.http, probe_auth=True)
    except KisAuthError as exc:
        log.error("quote_split_auth_failed_fallback_single_key", extra={"error": str(exc)})
        alert(
            "QUOTE-SPLIT auth failed (KIS_QUOTE_* credential) — order loop falls back to the "
            "MAIN app key for this run (single-key polling; rate-limit relief OFF)"
        )
    if quote_stack is not None:
        log.info("quote_split_active", extra={"quote": quote_stack.redacted()})

    # S0D M-6(live 배선 s2): 보유 심볼 악재 공시 즉시청산 — DART provider 를 **order 세션 수명 1회** 생성
    # (observe_loop main 과 동형·SAME env). paper(order_loop)와 shadow(observe_loop)는 restart_bot.sh
    # 상호배타 데몬이라 동시 미가동 — 이 monitor 가 paper 세션의 유일 DART 폴러(중복 폴 0). 보유 심볼당
    # NEWS_CHECK_INTERVAL_SEC(기본 300s) 간격 1콜(간격 게이트 monitor 내부·held-only). DART_API_KEY 는
    # 분석키(KIS-scope 아님) — 부재 시 news_monitor=None → 공시 체크 비활성(발화 0·byte-identical).
    news_monitor: NewsDisclosureMonitor | None = None
    if settings.get_bool("NEWS_INVALIDATION_ENABLED", True):
        _dart_key = settings.get("DART_API_KEY", "") or ""
        if _dart_key:

            def _dart_get_bytes(url: str, params: dict[str, str]) -> bytes:
                return httpx.get(url, params=params, timeout=30.0).content

            def _dart_get_json(url: str, params: dict[str, str]) -> dict:
                return httpx.get(url, params=params, timeout=30.0).json()

            news_monitor = NewsDisclosureMonitor(
                provider=DartDisclosureProvider(
                    _dart_key, get_bytes=_dart_get_bytes, get_json=_dart_get_json
                ),
                # 당일(KST) 윈도우 — 보유 중 "신규" 공시만(과거분은 스캔 disclosure_block 필터 소비).
                kst_date_fn=lambda _now: market_trading_date("KR", _now).replace("-", ""),
                interval_sec=settings.get_float(
                    "NEWS_CHECK_INTERVAL_SEC", DEFAULT_NEWS_CHECK_INTERVAL_SEC
                ),
            )
        else:
            log.info(
                "news_invalidation_disabled",
                extra={"reason": "DART_API_KEY absent — 보유 공시 체크 비활성(관찰은 계속)"},
            )

    report = run_supervised_order_loop(
        runtime,
        candidates=(),
        finding_sink=lambda rec: append_dated_jsonl(reconcile_log, rec),  # D4 날짜파티션(at_utc 자기-라우팅)
        kill_switch_path=_resolve_kill_switch_path(settings),
        # B-2: pause 파일 = kill 형제(공유 state root·절대화 동일 원칙 — resolve_state_dir 해석).
        entry_pause_path=_entry_pause_file(resolve_state_dir(settings)).resolve(),
        require_trading_arm=require_trading_arm,
        arm_path=arm_path,
        # R2-a: 무인 방어 — daily-loss/DD breach 시 킬스위치 자동 트립(다음 틱 진입 동결·해제는 수동).
        # 기본 true(prior-first — shadow 무관·paper 부터 유효). false 로 끄면 breach 는 RiskEngine 진입
        # 차단 + alert 만(구 동작).
        auto_kill_on_breach=settings.get_bool("AUTO_KILL_ON_BREACH", True),
        account_equity=args.account_equity,
        alert=alert,
        max_ticks=args.max_ticks,
        interval_sec=args.interval,
        indicators_factory=indicators_factory,
        risk_params=risk_params,
        manage_params=manage_params,
        sizing_params=sizing_params,
        activation_params=activation_params,
        stale_protection=stale_protection,
        # S0D-D1: 선제 손절 게이트(구조 붕괴 확정 시 스톱 前 청산). O-7: observe 와 같은 공유 로더.
        anticipatory_params=load_anticipatory_params(settings),
        # S0D M-6: 보유 심볼 악재 공시 폴 게이트(위에서 구성 — None=비활성) + 판정 게이트(O-7 공유 로더).
        news_monitor=news_monitor,
        news_invalidation_params=load_news_invalidation_params(settings),
        # 사다리 live 배선: 배분·버퍼(shadow 와 SAME env·단일소스) + 동적 배치 + leg2 reap 임계.
        ladder_params=ladder_params,
        dynamic_placement_enabled=dynamic_placement_enabled,
        reap_params=reap_params,
        candidate_reloader=candidate_reloader.current,
        # S5-4 큐 진입 원장: SAME reloader 인스턴스(candidate_reloader 와 동일 store·side-map) — order_tick
        # 이 fire-after-save·advance·handoff 에 사용. current() 와 원장 상태 단일 소스(이원화 0).
        entry_ledger=candidate_reloader,
        # EB-6/7: EntryBand advance 파리티(observe 와 SAME). WAIT 기본 ON(별도 env 없음·prior-first).
        band_advance_enabled=settings.get_bool("ENTRY_BAND_ADVANCE_ENABLED", True),
        band_wait_enabled=True,
        # C1c: 리테스트 래치 = 매매 루프 기본(observe 와 SAME·default ON·opt-out only).
        # C1c 리테스트 5노브: O-7 공유 로더(RetestKnobs — observe 와 같은 파싱·clamp 단일 지점).
        retest_latch_enabled=_retest.latch_enabled,
        retest_buffer_pct=_retest.buffer_pct,
        retest_tol_pct=_retest.tol_pct,
        retest_hold_n=_retest.hold_n,
        retest_wick_body_ratio=_retest.wick_body_ratio,
        max_runtime_sec=args.max_runtime_sec,
        heartbeat=heartbeat,
        notify_transition=_notify_transition,
        scheduler=scheduler,
        quote_stack=quote_stack,
        # P1(flow/13 S00): 격리 전략 집합 — 미등록 id 는 boot fail-loud.
        disabled_strategies=parse_disabled_strategies(settings.get("STRATEGY_DISABLED")),
        # P2: graded conviction env(observe 와 SAME env·단일 소스).
        conviction_params=load_conviction_params(settings),
        loose_entry_params=load_loose_entry_params(settings),
        # P3: 컨텍스트 소프트 배수 env(vol-target·레짐x전략·클램프).
        size_mult_params=load_size_mult_params(settings),
        # 안 B(board별 레짐): KOSDAQ 지수코드(env) — 미주입/공백이면 None → KOSDAQ feed 미구성 → board
        # 라우팅 KOSPI 폴백(현 거동 byte-identical). ⚠️ KIS KOSDAQ index_iscd 는 probe 미확정(코드 주석
        # _KOSDAQ_ISCD_PRIOR) — 확정 후 env KOSDAQ_INDEX_ISCD 주입 시에만 KOSDAQ 레짐이 실제 라우팅된다.
        kosdaq_index_iscd=(settings.get("KOSDAQ_INDEX_ISCD") or None),
        # S0D X-A: 발화 틱 확인 게이트 env(observe 와 SAME env·단일 소스).
        entry_confirm_params=load_entry_confirm_params(settings),
        # S0D X-2: watcher chase R:R·상한가 NEAR env(observe 와 SAME env·단일 소스).
        watcher_params=load_watcher_params(settings),
        # L1-2: 참여율 상한 분모의 공식 거래대금 seam(observe 와 SAME 팩토리·판독 전용).
        official_turnover_lookup=build_official_turnover_lookup(settings),
        # O-1: LLM 해석·표면 스냅샷 경로 = env-resolved 명시 주입(writer·shadow observe main 과
        # resolve_* 단일 해석 지점 공유 — 구 "live 만 상수 경로" 파리티 드리프트 봉합).
        interpretation_path=resolve_state_dir(settings) / INTERPRETATION_FILENAME,
        surface_snapshot_path=_surface_snapshot_file(resolve_observe_dir(settings)),
        policy_lineage=policy_lineage,
    )
    log.info(
        "order_loop_supervisor_exit",
        extra={
            "runs": report.runs, "crashes": report.crashes,
            "halted": report.halted, "halt_reason": report.halt_reason,
        },
    )
    # P1-1: flush the background Telegram queue before the process exits, so a TERMINAL alert
    # (HALT / order-gate-closed / corrupt-store, enqueued right before this clean return) is delivered
    # rather than lost when the daemon sender thread is killed at exit (Codex MAJOR — async regression).
    # 10s budget > the 4s per-send timeout so an in-flight terminal send completes before exit.
    notifier.flush(timeout=10.0)


if __name__ == "__main__":
    main()
