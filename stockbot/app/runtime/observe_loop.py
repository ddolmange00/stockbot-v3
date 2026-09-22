"""Read-only live observe loop (Phase 5D-2b-3 / b3-②).

This is the FIRST end-to-end wiring of the live KIS paper runtime — and it submits
NO orders. Its job is to exercise the b2 pure tracking layer (run_context provenance,
position ownership, paper broker-view inference, the entry gate) against the REAL KIS
paper account, so the seams are proven live before b3-③ sends the first autonomous order.

Structural no-order guarantee: this module imports NO order client. The only KIS client
it constructs is :class:`KisReadOnlyClient`, which has no order path by construction
(5D-1). There is therefore no code path here that can submit/cancel/replace — ``orders_submitted``
is a literal 0, not a runtime tally.

One observe pass (``observe_once``):

  1. AUTH PROBE (fail-fast): issue the KIS token up front so bad credentials fail the
     pass immediately with a clear KisAuthError, before any balance/quote logic.
  2. BALANCE POLL: read holdings. A holding with an unusable purchase price raises
     BalanceParseError (fail-loud, never a fabricated 0 cost basis) — propagated here.
  3. OWNERSHIP: classify each holding bot-owned vs external. With no bot orders yet the
     manual 빙그레 position classifies EXTERNAL and is quarantined from the gate.
  4. RECONCILE: infer per-order broker views from the balance (paper has no per-order
     broker state) and sweep them through the reconciler — the live exercise of the 5C-1
     seam. With no local orders this is benign/empty, which is the honest current state.
  5. SNAPSHOTS: pull a live PriceSnapshot for every held + candidate symbol (None = a
     transient gap, never fabricated).
  6. GATE: evaluate the NEW-ENTRY gate for each candidate (kill switch / blocked union /
     external quarantine). Observe only — the decision is logged, never acted on.

Pure-of-network only where it can be: ``observe_once`` takes already-constructed,
injectable collaborators (client/feed/osm/reconciler) so tests drive it with a
MockTransport. The fail-fast errors propagate by design — an observe pass that cannot
authenticate or cannot trust the balance must surface loudly, not press on.
"""

from __future__ import annotations

import argparse
import json
import math
import os
import secrets
import sys
import time
from collections.abc import Callable, Iterable, Mapping, Sequence
from dataclasses import dataclass, field, replace
from datetime import UTC, datetime
from datetime import time as dtime
from functools import partial
from pathlib import Path
from typing import TYPE_CHECKING, cast

if TYPE_CHECKING:
    # Type-only: the real import stays lazy (function-local, see call sites) so these names
    # never enter the module's runtime import graph.
    from stockbot.entry.retest import RetestBar
    from stockbot.entry.wait_features import WaitTickContext
    from stockbot.learning.gate_funnel import _EvalLike
    from stockbot.markets.kr.feed.kis_indicator_feed import IntradayBarIntegrity

import httpx

from stockbot.analysis.interpretation_brief import (
    INTERPRETATION_FILENAME,
    compute_morning_sector_caution,
    load_add_caution,
    load_caution_sectors,
    load_severity_map,
)
from stockbot.analysis.us_market_brief import load_us_event_soon
from stockbot.app.runtime.candidate_state import (
    RuntimeCandidateState,
    derive_runtime_candidate_state,
)
from stockbot.app.runtime.event_window_stamp import event_window_entry_stamp
from stockbot.app.runtime.external_context_stamp import (
    MARKET_KR,
    external_context_entry_stamp,
)
from stockbot.app.runtime.heartbeat import make_heartbeat_writer, make_progress_pulse, safe_fire
from stockbot.app.runtime.idle_policy import (
    DEFAULT_IDLE_TICK_SEC,
    IdleModeLogger,
    IdlePlan,
    load_idle_policy,
    load_idle_tick_sec,
)
from stockbot.app.runtime.live_boot import (
    LiveRuntime,
    QuoteStack,
    build_live_runtime,
    build_quote_stack,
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
from stockbot.app.runtime.run_mode import RunMode
from stockbot.app.runtime.shadow_approval import (
    ShadowApprovalGate,
    ShadowComparisonGate,
    ShadowEntryApprovalGate,
    shadow_identity_for_candidate,
)
from stockbot.app.runtime.shadow_lifecycle import (
    DEFAULT_SHADOW_LIMIT_TIMEOUT_SEC,
    ShadowBook,
    load_ladder_params,
    load_shadow_sizing_context,
    setup_candidate_map,
)
from stockbot.app.runtime.transitions import detect_transitions, state_label
from stockbot.entry.activation.activation_engine import ActivationEngine
from stockbot.entry.activation.conditions import ActivationParams, build_default_conditions
from stockbot.entry.activation.defaults import DEFAULT_CORROBORATION_MAP
from stockbot.entry.activation.models import ActivationContext
from stockbot.entry.activation.rvol_band import RvolBandClassifier
from stockbot.entry.assembly.signals_assembler import assemble_signals
from stockbot.entry.conviction import (
    ConvictionParams,
    grade_entry,
    load_conviction_params,
)
from stockbot.entry.entry_decider import TRIGGERING_INTENTS, TriggerIntent
from stockbot.entry.loose_entry import (
    LooseEntryParams,
    apply_loose_entry,
    band_pct_map,
    load_loose_entry_params,
)
from stockbot.entry.retest import (
    _HOLD_N_DEFAULT as _RETEST_HOLD_N_DEFAULT,
)
from stockbot.entry.retest import (
    _WICK_BODY_RATIO_DEFAULT as _RETEST_WICK_BODY_RATIO_DEFAULT,
)
from stockbot.entry.retest import SEM_BAR_INTEGRITY_DEGRADED, load_retest_knobs
from stockbot.entry.watch.engine_lens import lens_labels
from stockbot.entry.watch.entry_confirm import (
    RETEST_BYPASS_TURNOVER_MULT,
    EntryConfirmParams,
    ViResumeTracker,
    breakout_strength_ok,
    candidate_is_breakout,
    evaluate_entry_confirm,
)
from stockbot.entry.watch.models import Archetype
from stockbot.entry.watch.watcher import (
    Watcher,
    WatcherParams,
    demote_immediate_for_conviction,
    demote_immediate_for_retest,
)
from stockbot.execution.brokers.kis_holding_view import build_paper_broker_views
from stockbot.execution.order_reconciler import ReconcileFinding, ReconcileOutcome, Reconciler
from stockbot.execution.order_state_machine import TERMINAL_STATES, OrderStateMachine
from stockbot.execution.position_ownership import OwnershipReport, classify_holdings
from stockbot.learning.deny_ledger import (
    DENY_STAGE_RESCUE_STOP,
    DENY_STAGE_RETEST_CONFIRM,
    DenyLedger,
    build_deny_record,
)
from stockbot.learning.gate_funnel import GateFunnelLedger, record_entry_funnel
from stockbot.learning.measurement.observation_history import (
    ObservationHistoryStore,
    update_observation_day,
)
from stockbot.market_data.feed.replay_feed import NullIndicatorFeed
from stockbot.market_data.market_regime import effective_manage_regime
from stockbot.market_data.sector_rs import SectorRsLookup, normalize_sector_strength
from stockbot.markets.kr.calendar.market_session import TradingDayCalendar

# kis_feed / replay_feed are NOT yet promoted to stockbot.shared.kis (R5 후속) — keep the shim.
from stockbot.markets.kr.feed.kis_feed import KisDataFeed
from stockbot.markets.kr.kr_tick import round_to_kr_tick
from stockbot.markets.kr.market_context.kospi_regime import select_board_regime_state
from stockbot.markets.kr.market_context.kospi_regime_feed import KospiRegimeFeed
from stockbot.markets.kr.market_context.market_context_builder import load_board_flow_state
from stockbot.markets.kr.signals.dart_disclosure import DisclosureAssessment
from stockbot.markets.kr.sources.dart_client import DartDisclosureProvider
from stockbot.markets.kr.sources.kr_earnings_calendar import load_kr_earnings_soon
from stockbot.markets.kr.sources.krx_universe import (
    KR_MIN_TURNOVER_KRW,
    applied_liquidity_policy,
    load_kr_liquidity_floor,
    read_liquidity_floor_ledger_cached,
)
from stockbot.markets.kr.sources.night_market import usdkrw_quote
from stockbot.markets.us.calendar.us_calendar import UsTradingCalendar
from stockbot.markets.us.calendar.us_session import ET, US_AFTER_CLOSE, UsSessionPhase
from stockbot.markets.us.us_market_clock import us_phase
from stockbot.portfolio.capital_accounting import (
    ShadowSideTotals,
    UsSideUntrusted,
    read_us_shadow_side,
)
from stockbot.position.anticipatory_exit import load_anticipatory_params
from stockbot.position.close_confirm_break import (
    CloseConfirmParams,
    parse_close_confirm_params,
)
from stockbot.position.keys import split_position_key
from stockbot.position.models import load_manage_params
from stockbot.position.news_invalidation import (
    DEFAULT_NEWS_CHECK_INTERVAL_SEC,
    NewsDisclosureMonitor,
    load_news_invalidation_params,
    positive_catalyst_severity,
)
from stockbot.risk.entry_freeze_gate import (
    GateAction,
    GateDecision,
    evaluate_gate,
    union_blocked_symbols,
)
from stockbot.risk.kill_switch import read_active, read_pause_active
from stockbot.risk.risk_engine import RiskParams, load_portfolio_risk_limits
from stockbot.scenario.invalidation import (
    decide_scenario_verdict,
    evaluate_candidate_invalidation,
)
from stockbot.scenario.scenario_intake import rescue_scenarioless_candidates
from stockbot.scenario.scenario_matcher import (
    UnsupportedScenarioSetup,
    project_candidate_for_playbook,
)

# A2: 원장에 실을 반사실("근사였다면 확증됐을까")은 큐의 판정 술어(_retest_hold_verdict)를
# 그대로 호출한다 — 같은 규칙을 호출부에서 재구현하면 원장과 실제 전진이 어긋난다(호출만·큐 무변경).
from stockbot.scenario.scenario_queue import (
    LEG1,
    BandTransitionRecord,
    ScenarioQueueStore,
    ScenarioRecord,
    ScenarioState,
    ScenarioStateError,
    ScenarioStoreError,
    ScenarioTransition,
    _retest_hold_verdict,
    project_candidate_from_scenario_records,
)
from stockbot.scenario.trade_plan import FLOOR_SOURCE_DECLARED, resolve_plan_stop_floor
from stockbot.scenario.watchlist import (
    CURATION_WRITE_LOCK,
    WatchlistCurationStore,
    removal_reason_for_scenario_abort,
    set_action_state,
)
from stockbot.shared.contracts.candidate_schema import CandidateItem
from stockbot.shared.contracts.dashboard_state import (
    DASHBOARD_STATE_SCHEMA,
    DashboardState,
    SystemStatus,
    WatchlistView,
)
from stockbot.shared.contracts.feed_models import (
    DEFAULT_MAX_SNAPSHOT_AGE_SEC,
    DataFeedProtocol,
    IndicatorFeed,
    PriceSnapshot,
)
from stockbot.shared.contracts.shadow_comparison import (
    SHADOW_COMPARISON_ARMS,
    ShadowComparisonArm,
)
from stockbot.shared.contracts.watchlist import WATCHLIST_ACTION_MONITOR
from stockbot.shared.kis.auth import KisAuthError
from stockbot.shared.kis.client import KisApiError, KisReadOnlyClient
from stockbot.shared.kis.config import KisConfig
from stockbot.shared.kis.holiday_calendar import CompositeTradingDayCalendar, KrTradingCalendar
from stockbot.shared.kis.order_records import BalanceParseError, Holding
from stockbot.shared.kis.rate_limiter import KisRateLimiter
from stockbot.shared.paths import (
    DATA_STATE_DIR,
    band_transition_log_path,
    control_requests_dir,
    entry_pause_path,
    marks_path,
    resolve_observe_dir,
    resolve_state_dir,
    scenario_queue_path,
    shadow_comparison_book_dir,
    watch_marks_path,
    watchlist_path,
)
from stockbot.shared.paths import (
    surface_snapshot_path as _surface_snapshot_file,
)
from stockbot.shared.quant.limit_reaper import ReapParams
from stockbot.shared.quant.risk_sizer import (
    ADV_BASIS_UNAVAILABLE,
    AdvEstimate,
    SizeMultInputs,
    SizeMultParams,
    average_daily_turnover,
    classify_market_cap_tier,
    final_size_multiplier,
    load_size_mult_params,
    plan_rr_ratio,
)
from stockbot.shared.us_paths import US_DATA_STATE_DIR, US_SHADOW_BOOK_FILENAME
from stockbot.shared.utils.atomic_json import write_json
from stockbot.shared.utils.env_loader import Settings, TraderEnvGuard, load_env
from stockbot.shared.utils.log_partition import append_dated_jsonl, dated_partition_path
from stockbot.shared.utils.logging import configure_logging, get_logger
from stockbot.shared.utils.policy_lineage import current_code_fingerprint, resolve_policy_lineage
from stockbot.shared.utils.time_utils import (
    is_expired,
    is_kr_continuous_session,
    is_kr_manage_session,
    market_trading_date,
    utc_now,
    utc_now_iso,
)
from stockbot.strategies.signals.enrich.news import TAG_NEWS_VELOCITY
from stockbot.strategies.strategy_spec import (
    eligible_setup_playbooks,
    parse_disabled_strategies,
    resolve_strategy,
    select_primary_playbook,
    strategy_disabled,
)
from stockbot.structure.level_map import build_structures_below
from stockbot.surface.notify import make_alert_sink
from stockbot.surface.surface_requests import consume_requests
from stockbot.surface.telegram.notifier import BackgroundNotifier, TelegramNotifier

# Entry dry-run constants (mirror the loop's neutral stand-ins). RVOL comes from the live
# indicator feed and is passed to activation as the RAW Optional (DK-18 S3): None/<=0 means
# "not measurable" (no producer, or pre-open where today's volume is 0) and resolves to
# RvolBand.UNKNOWN → soft, never a fabricated band and never a WEAK verdict on an unmeasured
# quantity. Tier mirrors the live loop's M4 derivation (classify_market_cap_tier from the candidate's
# stamped market cap) so the dry-run predicts the same activation gates the loop would apply.
_RVOL_BAND_LOG_NAME = "rvol_band_log.jsonl"
# W7-2: 워치리스트 강등의 CURATION_WRITE_LOCK 대기 상한(초). 강등은 best-effort — order 틱(공유
# reloader.advance)이 스캔 스레드의 full-curation(load→loop→save) 락에 하드 블록되면 안 된다.
# timeout 실패 = skip + warning(심볼 명시 — 누락은 영구 소실이라 관측 필수).
_WATCHLIST_DEMOTE_LOCK_TIMEOUT_S = 1.0
# Single source of watcher params: the SAME instance configures the observe Watcher AND the adaptive
# proximity calc, so the tier the scheduler records can never silently diverge from the levels the
# watcher actually fired on (AC-4). compute_proximity is pure/read-only — it only decides HOW OFTEN to
# snapshot a candidate, never IF/WHAT to trade (principle G).
_WATCHER_PARAMS = WatcherParams()

log = get_logger(__name__)


_UNSUPPORTED_SETUP_LOGGED: set[str] = set()


def _log_unsupported_setup_once(symbol: str, detail: str) -> None:
    """같은 후보를 틱마다 경고하면 로그가 잠긴다 — 심볼당 1회 WARNING, 이후는 DEBUG."""
    if symbol in _UNSUPPORTED_SETUP_LOGGED:
        log.debug("candidate_setup_unsupported_skip", extra={"symbol": symbol})
        return
    _UNSUPPORTED_SETUP_LOGGED.add(symbol)
    log.warning("candidate_setup_unsupported_skip", extra={"symbol": symbol, "detail": detail})


def _finite_pos_or_none(value: float | None) -> float | None:
    """float value if finite > 0 else None (honest — never fabricate a level from NaN/inf/<=0)."""
    if value is None:
        return None
    fv = float(value)
    return fv if (math.isfinite(fv) and fv > 0.0) else None


_RECONCILE_LOG_NAME = "reconciliation_log.jsonl"
# P1-1/P1-5: observe's durable critical-alert sink (same basename as the order loop's; both append
# to their partition's alerts.jsonl — JSONL appends interleave safely). Carries the AC-7 reload-health
# alert + any future observe-side critical, mirrored to Telegram via make_alert_sink.
_ALERT_LOG_NAME = "alerts.jsonl"


class AuthFailSoftQuoteClient:
    """Quote-split 전용 래퍼: quote 키의 ``KisAuthError``를 ``KisApiError``로 강등한다 (P2-6, Codex CRITICAL).

    근거: quote 키는 보호 경로(잔고/주문/reconcile=주 키)에 **비필수**다. 그런데 transport의
    토큰 재발급은 ``query()`` 안에서 일어나고, 세 quote 소비자(KisDataFeed / KospiRegimeFeed /
    KisIndicatorFeed)는 전부 ``KisApiError``만 fail-soft 처리한다 — quote 키가 장중에 인증
    사망(secret 폐기·권한 차단)하면 ``KisAuthError``가 order_tick의 스냅샷 sweep까지 전파돼
    supervisor crash-restart-storm → halt → **합성스톱 보호 루프 정지**가 된다(주문 루프 전체가
    선택 기능 때문에 죽는 역전). 이 래퍼가 KisAuthError를 KisApiError로 바꿔 기존 per-symbol
    fail-soft에 태우면: 스냅샷 None(신규진입 0) + stale-protection이 보유 보호 = 안전 방향 강등.

    주(paper) 키의 fail-loud 계약(AUTH PROBE·balance 전파)은 이 래퍼를 통과하지 않으므로 불변.
    계좌 메서드는 의도적으로 위임하지 않는다(quote config에 계좌가 없어 어차피 구조적 불가).
    """

    def __init__(self, inner: KisReadOnlyClient) -> None:
        self._inner = inner

    @property
    def config(self) -> KisConfig:  # feeds read .config.tr_ids
        return self._inner.config

    def query(self, *, tr_id: str, path: str, params: dict[str, str]) -> dict:
        try:
            return self._inner.query(tr_id=tr_id, path=path, params=params)
        except KisAuthError as exc:
            log.error("quote_key_auth_failed_degraded", extra={"path": path})
            raise KisApiError(f"quote-key auth failed (degraded fail-soft): {exc}") from exc


def _as_read_client(candidate: AuthFailSoftQuoteClient | KisReadOnlyClient) -> KisReadOnlyClient:
    """Narrow the quote/main client union to ``KisReadOnlyClient`` for feed constructors.

    ``AuthFailSoftQuoteClient`` duck-types ``KisReadOnlyClient``'s read seam (``.config``/
    ``.query()`` — see its docstring) by composition, not inheritance; every quote-capable
    feed below (``KisDataFeed``/``KospiRegimeFeed``/``KisIndicatorFeed``/``KrTradingCalendar``)
    only calls that seam, so the substitution is safe at runtime even though the two classes
    are nominally unrelated.
    """
    return cast(KisReadOnlyClient, candidate)


@dataclass(frozen=True)
class ObserveRuntime:
    """The read-only collaborators assembled from a :class:`LiveRuntime`. No order path."""

    client: KisReadOnlyClient
    feed: DataFeedProtocol
    osm: OrderStateMachine
    reconciler: Reconciler
    activation: ActivationEngine
    watcher: Watcher
    # D0-S4: live rvol producer for the entry dry-run (faithful would_trigger parity with the order
    # loop). Default NullIndicatorFeed = no producer (rvol→None→activation unmet), so tests / the
    # pre-S4 path stay byte-identical; observe main() opts into a live KisIndicatorFeed.
    indicators: IndicatorFeed = field(default_factory=NullIndicatorFeed)
    kospi_regime_feed: KospiRegimeFeed | None = (
        None  # market-wide KOSPI regime (kospi_trend_ok dry-run)
    )
    # 안 B(board별 레짐): KOSDAQ 지수(index_iscd)로 같은 KospiRegimeFeed 메커니즘을 돌린 2번째 인스턴스.
    # KOSDAQ 종목의 conviction 소프트 배수를 자기 보드 레짐으로 라우팅(select_board_regime_state). None =
    # 미구성(KOSDAQ_INDEX_ISCD env 미주입/미확정) → board 라우팅이 KOSPI 로 폴백 = 현 거동 byte-identical.
    # 추가 API 콜 = 지수 1개/거래일(종목별 아님·day-cached, kospi feed 와 동형).
    kosdaq_regime_feed: KospiRegimeFeed | None = None
    # 상황인지 컨텍스트(flow_V2/manage/plan.md): 섹터 상대 RS 조회(전일 RS day-cached·스캔이 build 한 것
    # 재사용). manage 시점 caller(_run_shadow_step)가 심볼별 정규화해 ctx.sector_strength 주입 —
    # order_loop 의 OrderRuntime.sector_rs_lookup 와 단일 소스 규칙(shadow==live 파리티). None = 미배선
    # (섹터 분류 부재/비분류 종목) → sector_bias 0·byte-inert.
    sector_rs_lookup: SectorRsLookup | None = None
    # D-1: 해석 브리핑 경로(LLM severity — load_severity_map mtime 캐시·None=미배선 inert).
    interpretation_path: Path | None = None
    # R3: 표면 스냅샷 경로(kr_flow_state 직독 — 유효 레짐 3번째 입력·None=미배선 inert).
    surface_snapshot_path: Path | None = None
    # 2.6-① shadow session/holiday gate: order_loop 은 entry 를 session_open(KR 연속세션 ∧ 거래일 캘린더)으로
    # hard-block(order_loop.py:835,2847-2854). shadow 도 동일하게 게이트해야 마감auction/공휴일에 order_loop 이
    # 하지 않을 진입을 cohort 에 날조하지 않는다. None=time-only(휴장 캘린더 미적용·fail-soft); main() 이 주입.
    trading_calendar: TradingDayCalendar | None = None  # SH-10 B1: KIS+XKRX 합성 허용(Protocol)
    # P2-6 quote-split: when a second quote-only credential is wired, the snapshot feed runs on
    # quote_client and quote_rate_limiter counts its calls (the main runtime.rate_limiter then
    # only sees account-path calls). None = single-key mode (feed shares the main client/limiter).
    # quote_client is account-less by construction (KisQuoteOnlyConfig has no account field) and
    # auth-fail-soft wrapped (AuthFailSoftQuoteClient) — duck-types KisReadOnlyClient's read seam.
    quote_client: AuthFailSoftQuoteClient | None = None
    quote_rate_limiter: KisRateLimiter | None = None
    # P1(flow/13 S00): 격리 중 전략 id 집합(env STRATEGY_DISABLED·parse_disabled_strategies 가 boot
    # 검증). 진입 would_trigger 만 veto — 보유 관리/청산은 무게이트. 기본 빈 집합 = 전 전략 enabled.
    disabled_strategies: frozenset[str] = frozenset()
    # P2(flow/13 S00): graded conviction 등급 임계·배수(env·prior). order_loop 과 단일 소스.
    conviction_params: ConvictionParams = field(default_factory=ConvictionParams)
    # 기본 매매 경로인 loose entry의 캘리브레이션 값(on/off 스위치 없음).
    loose_entry_params: LooseEntryParams = field(default_factory=LooseEntryParams)
    # P3: 컨텍스트 소프트 배수(vol-target x 레짐x전략·클램프) — order_loop 과 단일 소스.
    size_mult_params: SizeMultParams = field(default_factory=SizeMultParams)
    # M-6(flow/13 S0D): 보유(shadow) 심볼 악재 공시 폴 게이트(DART provider + 심볼당 간격). None =
    # 비활성(DART_API_KEY 부재/NEWS_INVALIDATION_ENABLED=0) — 공시 체크 없이 관찰(발화 0·byte-identical).
    news_monitor: NewsDisclosureMonitor | None = None
    # S0D X-A(flow/13 §5): 발화 틱 확인 게이트 파라미터 + VI 재개-hold 추적기. shadow==live P0 동형의
    # 근거 = **같은 순수 함수(evaluate_entry_confirm) + 같은 env(ENTRY_CONFIRM_*)**. tracker 인스턴스는
    # 프로세스-로컬 — order_loop 프로세스는 build_observe_runtime 재사용으로 이 인스턴스를 그대로 쓰고,
    # 별도 observe(shadow) 프로세스는 자기 인스턴스 소유(공유 자원 아님·판정 로직 동일).
    # 소프트 게이트 — held 면 이번 틱 진입 발화만 보류(WATCH 유지), reject/청산 무접촉.
    entry_confirm_params: EntryConfirmParams = field(default_factory=EntryConfirmParams)
    vi_tracker: ViResumeTracker = field(default_factory=ViResumeTracker)
    # L1-2(2026-09-07): 참여율 상한 분모의 **공식 거래대금** 조회 seam — ``(symbol, YYYYMMDD) ->
    # ACC_TRDVAL(KRW)``. per-date 캐시 원장 판독(네트워크 0·KIS 콜 0). None = 미배선 → 분모는
    # 종가x거래량 근사(구 동작·계보 proxy 로 각인). order_loop 도 같은 seam 을 쓴다(파리티).
    official_turnover_lookup: Callable[[str, str], float] | None = None
    # S0D X-2(flow/13 §5): watcher 트리거-존 파라미터(env WATCHER_*·prior). 이 인스턴스는 위 ``watcher``
    # 를 build 한 것과 **동일**해야 한다(proximity tier 가 watcher 트리거 밴드와 발산 불가) → observe·
    # order_loop 의 proximity 산출이 module 상수가 아닌 이 필드를 SSOT 로 읽는다. 기본 = module 기본 prior.
    watcher_params: WatcherParams = field(default_factory=WatcherParams)


@dataclass(frozen=True)
class ShadowComparisonRuntime:
    """One independently-capitalized comparison book and its exact arm approval gate."""

    arm: ShadowComparisonArm
    book: ShadowBook
    approval_gate: ShadowEntryApprovalGate


@dataclass(frozen=True)
class EntryEvalRow:
    """One candidate's no-order entry dry-run on live prices.

    Runs the real activation + watcher path so we can verify, before any autonomous order,
    that the live snapshot actually drives the decision precursors — the watcher firing on
    real key-level crosses (the V2 vwap-field-name class of bug would surface here as a
    watcher that never triggers). ``would_trigger`` means all precursors aligned (activated
    AND a fillable trigger AND the gate open); it is NOT a claim an order was or would be
    placed — sizing/risk are not run here (no live RVOL/ATR producer yet).
    """

    symbol: str
    activation_state: str
    activated: bool
    unmet: tuple[str, ...]  # conditions blocking activation (incl. rvol_confirm)
    trigger_intent: str
    limit_price: float | None
    gate_allowed: bool
    would_trigger: bool
    # AC-4: adaptive cadence telemetry — proximity[0,1] to the entry zone and the resulting poll tier
    # (hot/warm/cold). Optional (default None) so callers/tests that build a row directly stay valid;
    # set by the dry-run when proximity is computed. Display + scheduling only — never an order input.
    proximity: float | None = None
    tier: str | None = None
    # Regime-soft (paper-only): conditions that FAILed but were configured non-blocking, so the
    # candidate activated anyway (e.g. kospi_trend_ok in a down market). Recorded for honesty —
    # an entry that fired despite a soft regime miss is surfaced, not hidden. Default () = strict.
    soft_unmet: tuple[str, ...] = ()
    # 슬라이스 2-c (무효화 OBSERVE_ONLY): 후보 thesis가 깨졌는지의 tri-state 기록. ``invalidated``는
    # 평가가능 토큰 중 하나라도 발동했는가(OR), ``fired``=발동 토큰, ``skipped``=평가 불가(데이터
    # 부재/정책 제외) 토큰. ⚠️ OBSERVE_ONLY — would_trigger/진입 결정에 **영향 없음**(섀도우 측정·
    # 진입 veto 배선은 S2-d). default(False/()) = 하위호환(직접 생성 caller/test 무변경).
    invalidated: bool = False
    invalidation_fired: tuple[str, ...] = ()
    invalidation_skipped: tuple[str, ...] = ()
    # P2(flow/13 S00): graded conviction 판정(측정 스탬프 + shadow 사이징 입력). None=미산출(구 row).
    conviction_grade: str | None = None
    conviction_score: int | None = None
    conviction_mult: float | None = None  # 최종 사이징 배수(grade x vol x regime 체인·클램프 후)
    conviction_inputs: dict[str, int] | None = None
    context_mults: dict[str, float] | None = None  # P3 분해(vol/regime/final — 조정 근거)
    # 슬라이스 2.6-④ shadow stop-source: 진입 시점 ATR + 지지 zone 하단(support_floor). ShadowBook 이 이걸로
    # order_loop 과 동일한 ATR sizer stop(scenario_stop 아님)을 도출 → cohort R 분모 일치. Optional(default None)
    # = 하위호환(직접 생성 caller/test 무변경; sizer 미주입 ShadowBook 은 무시). OBSERVE_ONLY 텔레메트리.
    atr: float | None = None
    support_floor: float | None = None
    # 2026-09-06 참여율 상한의 분모: 그 종목 20일 평균 거래대금(ADV). ShadowBook 이 사이저에 넘겨
    # order_loop 과 **같은 수량 clip** 을 받는다(여기만 비면 저유동 종목의 shadow 수량이 실거래보다
    # 커져 cohort R 이 낙관 편향). None/NaN = 생산자 부재·바 부족(clip 미적용·구 동작). OBSERVE 스탬프.
    avg_daily_turnover_krw: float | None = None
    # S0D-D0(flow/13, 2026-07-03): 전략 stop_source 로 해석한 구조 스톱 기준 레벨(예 orb_low). ShadowBook
    # 이 이걸로 구조 스톱을 도출(order_loop 과 parity — 같은 순수 함수·같은 candidate). None=미적용
    # (기존 tier ATR / support_floor 경로). Optional·하위호환.
    structure_stop: float | None = None
    # S0D X-A(flow/13 §5 X-1/X-3): 발화 틱 확인 게이트가 이번 틱 발화를 보류한 사유(EntryConfirmOutcome
    # 값; PASS=None=발화 허용). would_trigger 가 True 여도 이 값이 non-None 이면 이번 틱 진입은 소프트
    # 보류됨(셋업은 WATCH 유지). None = 미평가/PASS. OBSERVE 텔레메트리 + shadow 진입 게이팅 근거.
    entry_confirm_hold: str | None = None
    # B-5(계측만, 2026-07-17): 이번 틱 breakout-family 후보의 X-1 RVOL 게이트가 rvol 미가용(None=transient
    # fetch 실패/생산자 부재·비유한)으로 fail-open 통과됐는가. 진입 결정 무영향(fail-open 존치) — 평일
    # transient None 빈도를 관측해 hold 승격 여부 재론(entry_confirm.py X-1 lock·B-5 게이트). False=가용/비 breakout.
    rvol_unavailable: bool = False
    # S0D M-5(breakout retest ladder): breakout-family 후보가 X-2 chase-강등으로 QUEUE(리테스트 대기)에
    # 들어간 틱인가. would_trigger=False 여도(QUEUE ∉ triggering) shadow 는 이 후보를 리테스트 하방
    # 사다리 경로로 라우팅한다(_shadow_enter_or_plan). breakout_trigger = 돌파선(= leg1 리테스트가).
    # False/None = 기존 거동(비 breakout·즉시진입·눌림)이라 무영향. OBSERVE 텔레메트리 + shadow 라우팅.
    breakout_retest_queue: bool = False
    breakout_trigger: float | None = None
    # 안 B(board별 레짐 측정축): 이 후보의 사이징에 실제 쓰인 board-routed 레짐 상태(bull/sideways/bear
    # 또는 None). 리포트-레벨 단일 kospi_regime_state(ObserveReport/OrderTickReport) 와 **병기**되는
    # 별 축 — shadow 가 "단일 KOSPI 레짐 vs 보드별 레짐"의 cohort net-R 을 비교(안 B 측정 근거). None =
    # 레짐 미가용/KOSPI 폴백 결과 None. OBSERVE 텔레메트리(진입 결정 무영향 — 소프트 사이징 축).
    regime_state_used: str | None = None
    # C1b(owner 승인 2026-07-12): trigger_intent 가 conviction 게이트로 강등된 틱의 provenance.
    # "conviction" = B/C 등급 IMMEDIATE→QUEUE(또는 앵커 부재 WATCH) 강등. None = 무강등(자연 intent —
    # watcher chase-demote 는 watcher 내부라 이 축 아님). forward 측정(강등 빈도·intent 분포 diff)이
    # chase-demote/자연 QUEUE 와 혼동하지 않게 별도 스탬프(측정 무결). OBSERVE 텔레메트리.
    intent_demoted_by: str | None = None
    entry_meta: dict[str, object] | None = None

    def to_dict(self) -> dict[str, object]:
        return {
            "symbol": self.symbol,
            "activation_state": self.activation_state,
            "activated": self.activated,
            "unmet": list(self.unmet),
            "trigger_intent": self.trigger_intent,
            "limit_price": self.limit_price,
            "gate_allowed": self.gate_allowed,
            "would_trigger": self.would_trigger,
            "proximity": self.proximity,
            "tier": self.tier,
            "soft_unmet": list(self.soft_unmet),
            "invalidated": self.invalidated,
            "invalidation_fired": list(self.invalidation_fired),
            "invalidation_skipped": list(self.invalidation_skipped),
            "structure_stop": self.structure_stop,  # S0D-D0 telemetry(FINDING-2)
            "entry_confirm_hold": self.entry_confirm_hold,  # S0D X-A: 발화 틱 보류 사유
            "rvol_unavailable": self.rvol_unavailable,  # B-5: X-1 RVOL transient-None fail-open 계측
            "breakout_retest_queue": self.breakout_retest_queue,  # S0D M-5
            "breakout_trigger": self.breakout_trigger,  # S0D M-5: 돌파선(leg1)
            "regime_state_used": self.regime_state_used,  # 안 B: board-routed 레짐 측정축
            "intent_demoted_by": self.intent_demoted_by,  # C1b: conviction 강등 provenance
            "entry_meta": self.entry_meta,
        }


@dataclass(frozen=True)
class ObserveReport:
    """What one observe pass saw. Pure observability — strictly read-only, 0 orders."""

    run_id: str
    auth_ok: bool
    holdings: tuple[Holding, ...]
    ownership: OwnershipReport
    reconcile_findings: tuple[ReconcileFinding, ...]
    blocked_symbols: frozenset[str]
    snapshots: dict[str, PriceSnapshot | None]
    gate_decisions: dict[str, GateDecision]
    entry_evals: dict[str, EntryEvalRow]
    orders_submitted: int = 0  # structural: this module has no order client
    kis_calls_in_window: int = 0  # P2-7: THIS process's KIS calls in the last 60s (rate-limit obs.)
    # F-5: 이 pass 가 실제 지출한 KIS 콜(전후 total_calls 차·양 앱키 합산·order kis_calls_this_tick 미러).
    kis_calls_this_pass: int = 0
    # P5-1 (RG-M3): market-wide KOSPI 3-state regime label (bull/sideways/bear) this pass. None =
    # regime unavailable/unclassified. Observability only — NOT a gate.
    kospi_regime_state: str | None = None
    # 2.6-⑥: kill switch 의 권위값(observe_once 입력). 대시보드가 gate_decisions reasons 를 스캔해 역산하던 것은
    # 후보 0건이면 빈 dict → any()=False → kill ON 인데 OFF 로 거짓표시(deep-review MINOR). 직접 저장해 해소.
    kill_switch_active: bool = False
    oldest_snapshot_at_utc: str | None = None
    reconcile_blocking_count: int | None = None
    reconcile_divergence_count: int | None = None
    outstanding_orders: int | None = None
    # 관리 신선도 관측(2026-09-15): pass 실소요 초 · 관리 단계가 실제로 소비하는 스냅샷의 최대 나이(초,
    # 재신선화 직후 측정) · 그 재신선화가 성공한 심볼 수. 셋을 같이 봐야 "pass 가 길어서 관리가 stale"
    # 인지 "피드가 죽어서 stale" 인지 구분된다. 관리 단계 없는 패스 = 0/None.
    pass_seconds: float | None = None
    manage_snapshot_age_max_sec: float | None = None
    n_refetched_for_manage: int = 0

    def redacted(self) -> dict[str, object]:
        """Secret-free summary safe to log (account is already hashed in provenance)."""
        return {
            "run_id": self.run_id,
            "auth_ok": self.auth_ok,
            "orders_submitted": self.orders_submitted,
            "kis_calls_in_window": self.kis_calls_in_window,
            "kis_calls_this_pass": self.kis_calls_this_pass,
            "kospi_regime_state": self.kospi_regime_state,
            "holdings": [{"symbol": h.symbol, "qty": h.qty} for h in self.holdings],
            "ownership": self.ownership.to_dict(),
            "blocked_symbols": sorted(self.blocked_symbols),
            "priced_symbols": sorted(s for s, snap in self.snapshots.items() if snap is not None),
            "unpriced_symbols": sorted(s for s, snap in self.snapshots.items() if snap is None),
            "gate": {s: d.to_dict() for s, d in self.gate_decisions.items()},
            "entry_evals": {s: r.to_dict() for s, r in self.entry_evals.items()},
            "reconcile": [f.to_dict() for f in self.reconcile_findings],
            "oldest_snapshot_at_utc": self.oldest_snapshot_at_utc,
            "reconcile_blocking_count": self.reconcile_blocking_count,
            "reconcile_divergence_count": self.reconcile_divergence_count,
            "outstanding_orders": self.outstanding_orders,
            "pass_seconds": self.pass_seconds,
            "manage_snapshot_age_max_sec": self.manage_snapshot_age_max_sec,
            "n_refetched_for_manage": self.n_refetched_for_manage,
        }


@dataclass(frozen=True)
class ObservePassView:
    """What ``run_observe_loop`` hands the dashboard sink each pass (AC-4 show-all bridge).

    Under adaptive scheduling a pass polls only a budget-bounded subset, so two reports are exposed:

    - ``fresh``  — THIS pass's REAL observation (the polled subset only). The truthful accounting
      input: observation_history must count actual polls, never cached repaints (else ``passes`` and
      reason counts inflate for symbols that weren't re-read this pass).
    - ``merged`` — the show-all projection (cached + fresh) for the flicker-free panel: every observed
      candidate, freshly-polled ones updated, the rest holding their last value.
    - ``age_by_symbol`` — seconds since each candidate's last fresh poll (0.0 = polled this pass), so
      the panel can show staleness honestly.
    - ``candidates`` — the ACTIVE candidate set this pass (after live reload + expiry filter, AC-6), so
      the sink projects the dashboard against the same candidates the pass actually observed (an expired
      / dropped candidate is absent here, hence absent from the panel and observation_history).
    - ``scenario_marks`` — 이번 패스에 폴링된 **시나리오 감시 심볼**의 라이브 가격({symbol: price}).
      감시 심볼은 후보 예산 밖 항상-폴 그룹이라(2026-07-20 감시 실효 수정) candidate view 에 없다 —
      marks 영속이 이 맵을 병합해야 표면 시나리오 행의 current_price 가 살아있는다.

    Under uniform (non-adaptive) polling ``fresh is merged`` and ``age_by_symbol`` is empty (every
    candidate is polled every pass, so nothing is stale)."""

    fresh: ObserveReport
    merged: ObserveReport
    age_by_symbol: dict[str, float]
    candidates: tuple[CandidateItem, ...] = ()
    # P1-5 (AC-7): the candidate reload for THIS pass failed (fail-soft []) — so an empty watchlist is
    # "고장 의심", not "정상 0건". Threaded to the dashboard note so the panel distinguishes them.
    load_failed: bool = False
    scenario_marks: dict[str, float] = field(default_factory=dict)


class _ShowAllCache:
    """Per-candidate last-observation cache for the flicker-free 'show-all' dashboard (AC-4).

    Adaptive scheduling polls only ``calls_per_tick`` candidates per pass, so projecting a single
    pass's ``entry_evals`` would make the panel flicker (a different handful of rows each pass). This
    cache holds each candidate's LAST successful eval + snapshot + last-seen monotonic time, so the
    dashboard shows EVERY observed candidate: freshly-polled ones update, the rest keep their last
    value tagged with a last-seen age (staleness is surfaced, never fabricated — principle D).
    """

    def __init__(self) -> None:
        self._evals: dict[str, EntryEvalRow] = {}
        self._snaps: dict[str, PriceSnapshot | None] = {}
        self._last_seen_mono: dict[str, float] = {}

    def update(self, report: ObserveReport, now_mono: float) -> None:
        """Absorb this pass's freshly-evaluated candidates (entry_evals = the polled+priced subset)."""
        for sym, ev in report.entry_evals.items():
            self._evals[sym] = ev
            self._snaps[sym] = report.snapshots.get(sym)
            self._last_seen_mono[sym] = now_mono

    def prune(self, live_symbols: Iterable[str]) -> None:
        """Drop symbols no longer in the candidate set (stop showing a dropped candidate)."""
        live = set(live_symbols)
        self._evals = {s: e for s, e in self._evals.items() if s in live}
        self._snaps = {s: v for s, v in self._snaps.items() if s in live}
        self._last_seen_mono = {s: v for s, v in self._last_seen_mono.items() if s in live}

    def merged_report(
        self, fresh: ObserveReport, candidate_symbols: Sequence[str]
    ) -> ObserveReport:
        """A report whose entry_evals/snapshots span ALL observed candidates (cached + this pass).

        ``gate_decisions``/holdings/ownership/reconcile stay the FRESH pass's — those are recomputed
        every pass for ALL candidates (cheap, no fetch), so a kill switch / new block reacts
        immediately even on a row whose price is cached-stale."""
        evals = {s: self._evals[s] for s in candidate_symbols if s in self._evals}
        snaps: dict[str, PriceSnapshot | None] = {
            s: self._snaps[s] for s in candidate_symbols if s in self._snaps
        }
        # Overlay only USABLE fresh snapshots — a polled-but-unpriced candidate (fresh value None) keeps
        # its last-good cached snapshot rather than blanking it, so the merged row stays coherent (the
        # cached eval + its cached price from the same poll) and its advancing last-seen age already
        # signals the staleness (deep-review MINOR: snaps.update(fresh.snapshots) overwrote a good cached
        # price with a fresh None, pairing a stale eval with a blank price).
        snaps.update({s: v for s, v in fresh.snapshots.items() if v is not None})
        return replace(fresh, entry_evals=evals, snapshots=snaps)

    def age_by_symbol(self, now_mono: float, candidate_symbols: Sequence[str]) -> dict[str, float]:
        return {
            s: max(0.0, now_mono - self._last_seen_mono[s])
            for s in candidate_symbols
            if s in self._last_seen_mono
        }


def load_activation_params(settings: Settings) -> ActivationParams:
    """env(``ACTIVATION_*``)에서 ActivationParams의 scalar 임계를 로드한다(P3-1/P3-2). dict(tier 테이블)·
    frozenset(breakout types)은 JSON 파싱이 필요해 env 미노출 = 기본 V2 값 유지. env 미설정 시 전부
    기본값이라 게이트 동작 불변(원칙 G: 배선이지 값 변경 아님). __post_init__가 범위검증 → boot fail-loud.
    observe(dry-run)와 order_loop(라이브 진입) 양쪽이 호출해 같은 게이트 임계를 공유한다."""
    d = ActivationParams()
    return ActivationParams(
        spread_reject_bps_fallback=settings.get_float(
            "ACTIVATION_SPREAD_REJECT_BPS_FALLBACK", d.spread_reject_bps_fallback
        ),
        vwap_overext_cap_pct_fallback=settings.get_float(
            "ACTIVATION_VWAP_OVEREXT_CAP_PCT_FALLBACK", d.vwap_overext_cap_pct_fallback
        ),
        sector_pass_score=settings.get_float("ACTIVATION_SECTOR_PASS_SCORE", d.sector_pass_score),
        # NOTE(2026-06-15): regime gate removed — ACTIVATION_REGIME_FEAR_* /
        # ACTIVATION_KOSPI_TREND_MIN_20D_RETURN_PCT are no longer ActivationParams fields.
        level_support_tol_pct=settings.get_float(
            "ACTIVATION_LEVEL_SUPPORT_TOL_PCT", d.level_support_tol_pct
        ),
        level_breakout_buffer_pct=settings.get_float(
            "ACTIVATION_LEVEL_BREAKOUT_BUFFER_PCT", d.level_breakout_buffer_pct
        ),
        orb_tol_pct=settings.get_float("ACTIVATION_ORB_TOL_PCT", d.orb_tol_pct),
        pre_range_pmh_tol_pct=settings.get_float(
            "ACTIVATION_PRE_RANGE_PMH_TOL_PCT", d.pre_range_pmh_tol_pct
        ),
        pre_range_drift_cap_pct=settings.get_float(
            "ACTIVATION_PRE_RANGE_DRIFT_CAP_PCT", d.pre_range_drift_cap_pct
        ),
        catalyst_max_age_sec=settings.get_float(
            "ACTIVATION_CATALYST_MAX_AGE_SEC", d.catalyst_max_age_sec
        ),
    )


def _get_env_time(settings: Settings, key: str, default: dtime) -> dtime:
    """env 의 ``HH:MM``(ISO time) 문자열 → ``datetime.time``. 미설정 = default(prior). 파싱 실패는
    boot fail-loud(ValueError — 오타 시각이 조용히 default 로 무력화되는 footgun 차단. env_loader
    규약대로 값은 echo 하지 않는다)."""
    raw = settings.get(key)
    if raw is None:
        return default
    try:
        return dtime.fromisoformat(raw.strip())
    except ValueError as exc:
        raise ValueError(f"{key} must be an ISO time like '11:30'") from exc


def load_watcher_params(settings: Settings) -> WatcherParams:
    """env(``WATCHER_*``·``LUNCH_SUPPRESS_*``)에서 watcher 트리거-존 파라미터를 로드한다(S0D X-2/X-5,
    prior-first). 기존 4필드(chase_cap/wait_buffer/reclaim/pullback_band)는 V2 prior 유지(env 미설정=
    verbatim 기본), X-2 2필드: ``WATCHER_CHASE_MIN_RR``(prior 2.0)·``WATCHER_LIMIT_UP_NEAR_PCT``(prior
    5.0), X-5 3필드: ``LUNCH_SUPPRESS_ENABLED``(prior true)·``LUNCH_SUPPRESS_START``/``END``(prior
    11:30/13:00 KST — market_session SSOT). __post_init__ 가 finite>0·창 비어있음 검증 → boot
    fail-loud. observe·order_loop 양쪽이 이 단일 인스턴스를 watcher build + proximity 에 공유
    (tier proximity 가 watcher 트리거 밴드와 발산 불가)."""
    d = WatcherParams()
    return WatcherParams(
        chase_cap_pct=settings.get_float("WATCHER_CHASE_CAP_PCT", d.chase_cap_pct),
        wait_buffer_pct=settings.get_float("WATCHER_WAIT_BUFFER_PCT", d.wait_buffer_pct),
        reclaim_chase_cap_pct=settings.get_float(
            "WATCHER_RECLAIM_CHASE_CAP_PCT", d.reclaim_chase_cap_pct
        ),
        pullback_band_pct=settings.get_float("WATCHER_PULLBACK_BAND_PCT", d.pullback_band_pct),
        chase_min_rr=settings.get_float("WATCHER_CHASE_MIN_RR", d.chase_min_rr),
        limit_up_near_pct=settings.get_float("WATCHER_LIMIT_UP_NEAR_PCT", d.limit_up_near_pct),
        lunch_suppress_enabled=settings.get_bool(
            "LUNCH_SUPPRESS_ENABLED", d.lunch_suppress_enabled
        ),
        lunch_start=_get_env_time(settings, "LUNCH_SUPPRESS_START", d.lunch_start),
        lunch_end=_get_env_time(settings, "LUNCH_SUPPRESS_END", d.lunch_end),
        # 슬라이스 B: 후행섹터 chase 강등(soft·강등 only·prior true — shadow 관측 판정).
        sector_chase_demote_enabled=settings.get_bool(
            "SECTOR_CHASE_DEMOTE_ENABLED", d.sector_chase_demote_enabled
        ),
        # D-3: 아침 섹터 프라이밍 게이트(양 루프 SAME env — caller 가 창·힌트·섹터 계산).
        morning_sector_caution_enabled=settings.get_bool(
            "MORNING_SECTOR_CAUTION_ENABLED", d.morning_sector_caution_enabled
        ),
        # R2: chase 밴드 ATR 정규화(양 루프 SAME env — base prior x clamp(atr/ref, min, max)).
        atr_chase_norm_enabled=settings.get_bool(
            "ATR_CHASE_NORM_ENABLED", d.atr_chase_norm_enabled
        ),
        atr_chase_ref_pct=settings.get_float("ATR_CHASE_REF_PCT", d.atr_chase_ref_pct),
        atr_chase_scale_min=settings.get_float("ATR_CHASE_SCALE_MIN", d.atr_chase_scale_min),
        atr_chase_scale_max=settings.get_float("ATR_CHASE_SCALE_MAX", d.atr_chase_scale_max),
    )


def load_entry_confirm_params(settings: Settings) -> EntryConfirmParams:
    """env(``ENTRY_CONFIRM_*``)에서 발화 틱 확인 게이트 임계를 로드한다(S0D X-A, prior-first). env
    미설정 = 이론 prior 기본값(rvol_min 2.0·vi_resume_hold 60s). __post_init__ 가 finite>0 검증 →
    boot fail-loud. observe(shadow dry-run)와 order_loop(라이브 진입) 양쪽이 호출해 같은 임계를
    공유(P0 동형).

    ``turnover_min``(X-1 장중 거래대금 하한)의 기본값은 **유니버스 유동성 하한과 같은 값**이다 —
    prior 자체가 "KR universe 일거래대금 하한 재사용"이므로(entry_confirm 모듈 X-1 절), 그 하한이
    월별로 재교정되는데 여기만 50억으로 굳으면 두 게이트가 서로 다른 유동성 잣대를 갖는다(이원화).
    판독은 유니버스 로더와 **같은 원장**(``load_kr_liquidity_floor``)이고, env
    ``ENTRY_CONFIRM_TURNOVER_MIN`` 을 주면 그 값이 이긴다."""
    from stockbot.shared.paths import resolve_state_dir

    d = EntryConfirmParams()
    _liquidity_floor = load_kr_liquidity_floor(settings)
    _bypass_default = _liquidity_floor.value_krw * RETEST_BYPASS_TURNOVER_MULT
    _derived = {
        name
        for name, env_key in (
            ("turnover_min", "ENTRY_CONFIRM_TURNOVER_MIN"),
            ("retest_bypass_turnover_krw", "RETEST_BYPASS_TURNOVER_KRW"),
        )
        if not (settings.get(env_key, "") or "").strip()
    }
    return EntryConfirmParams(
        rvol_min=settings.get_float("ENTRY_CONFIRM_RVOL_MIN", d.rvol_min),
        turnover_min=settings.get_float(
            "ENTRY_CONFIRM_TURNOVER_MIN", _liquidity_floor.value_krw
        ),
        vi_resume_hold_sec=settings.get_float(
            "ENTRY_CONFIRM_VI_RESUME_HOLD_SEC", d.vi_resume_hold_sec
        ),
        # W1-C1: 리테스트 강등 bypass 강도 임계(prior-first — shadow forward 조정).
        retest_bypass_rvol=settings.get_float("RETEST_BYPASS_RVOL", d.retest_bypass_rvol),
        # 2026-09-07 L1-5: 고정 100억이 아니라 **적용 하한 x 배수**(관계를 식으로 고정).
        retest_bypass_turnover_krw=settings.get_float(
            "RETEST_BYPASS_TURNOVER_KRW", _bypass_default
        ),
        # L1-1: env 로 고정하지 않은 임계만 원장 갱신을 따라간다(운영자 지정값은 계속 이긴다).
        liquidity_floor_state_dir=str(resolve_state_dir(settings)),
        liquidity_floor_derived=frozenset(_derived),
    )


def build_official_turnover_lookup(settings: Settings) -> Callable[[str, str], float]:
    """``(symbol, YYYYMMDD) -> 공식 거래대금(ACC_TRDVAL, KRW)`` — per-date 캐시 원장 판독 seam.

    참여율 상한의 분모(ADV)를 **공식 체결대금**으로 세우기 위한 조회기다(L1-2). 종가x거래량
    재계산은 액면분할·병합 창에서 조정기준이 뒤섞이면 배수만큼 틀어지는데, 공식값은 그 세션에
    실제로 오간 금액이라 조정기준과 무관하다. 판독 전용(fetch 0·네트워크 0)이고 날짜별 맵은
    캐시 인스턴스가 프로세스 메모리에 1회만 적재한다. 결손(구 v1 파일·미캐시 날짜·미수록 종목)
    은 NaN → 그 세션만 근사 폴백(계보 ``mixed``).
    """
    from stockbot.markets.kr.sources.krx_ohlcv_cache import MarketOhlcvCache
    from stockbot.shared.paths import market_ohlcv_cache_dir, resolve_state_dir

    cache = MarketOhlcvCache(
        market_ohlcv_cache_dir(resolve_state_dir(settings)), ("KR",), prefix="KR"
    )

    def _lookup(symbol: str, date: str) -> float:
        turnover, _cap = cache.official_values(date, symbol)
        return turnover

    return _lookup


def current_entry_confirm_params(obs: ObserveRuntime) -> EntryConfirmParams:
    """이 틱에 적용할 발화 확인 임계 — 재교정 원장을 **mtime 캐시**로 재판독한 사본.

    부팅 1회 로드만 하면 월 경계에서 유니버스(새 값)와 발화 게이트(옛 값)가 서로 다른 유동성
    잣대를 갖는 창이 생긴다(L1-1 감사). 원장이 바뀌지 않았으면 파일 stat 1회로 끝나고 같은
    객체를 돌려준다 — 판정 함수는 그대로 순수하고, order_loop 도 이 **한 헬퍼**를 쓴다(이원화 0).
    원장 부재/손상이면 로더와 같은 규약으로 고정 하한을 쓴다(조용한 완화 없음).
    """
    params = obs.entry_confirm_params
    if params.liquidity_floor_state_dir is None or not params.liquidity_floor_derived:
        return params
    floor = read_liquidity_floor_ledger_cached(params.liquidity_floor_state_dir)
    return params.with_liquidity_floor(
        floor.value_krw if floor is not None else KR_MIN_TURNOVER_KRW
    )


def build_observe_runtime(
    runtime: LiveRuntime,
    *,
    finding_sink: Callable[[dict[str, object]], None] | None = None,
    sleep_fn: Callable[[float], None] = time.sleep,
    with_depth: bool = True,
    enable_kospi_regime: bool = False,
    kosdaq_index_iscd: str | None = None,
    enable_live_indicators: bool = False,
    activation_params: ActivationParams | None = None,
    quote_stack: QuoteStack | None = None,
    indicators: IndicatorFeed | None = None,
    enable_holiday_calendar: bool = False,
    disabled_strategies: frozenset[str] = frozenset(),
    conviction_params: ConvictionParams | None = None,
    loose_entry_params: LooseEntryParams | None = None,
    size_mult_params: SizeMultParams | None = None,
    news_monitor: NewsDisclosureMonitor | None = None,
    entry_confirm_params: EntryConfirmParams | None = None,
    watcher_params: WatcherParams | None = None,
    official_turnover_lookup: Callable[[str, str], float] | None = None,
    kospi_regime_feed: KospiRegimeFeed | None = None,
    kosdaq_regime_feed: KospiRegimeFeed | None = None,
    sector_rs_lookup: SectorRsLookup | None = None,
    interpretation_path: Path | None = None,
    surface_snapshot_path: Path | None = None,
) -> ObserveRuntime:
    """Assemble the read-only collaborators from a booted :class:`LiveRuntime`.

    The client + feed share the runtime's token manager and httpx client (single token
    issuance). A fresh OrderStateMachine is created empty: b3-② tracks no orders, but the
    reconciler still sweeps it so the seam is exercised against live balance data.

    ``quote_stack`` (P2-6, optional): a SECOND quote-only credential. When given, the
    snapshot feed and the KOSPI regime feed run on a client built from it (own token,
    own rate limiter) so heavy quote polling stops drawing on the main app key's
    rate-limit; balance/holdings/reconcile stay on the main client (the quote config is
    account-less by construction, so this split can only move read-only traffic). None
    keeps today's single-key behaviour byte-identical.

    Market regime is NOT a gate (2026-06-15 섀도우 기본거래 전환): the regime activation condition
    and its paper-only softening mechanism were removed. ``enable_kospi_regime`` still wires the
    KospiRegimeFeed, but only to surface the BULL/SIDEWAYS/BEAR cohort LABEL (measurement axis),
    never to gate an entry.
    """
    from stockbot.shared.legacy_retirement import require_legacy_authority
    require_legacy_authority()
    client = KisReadOnlyClient(
        runtime.config,
        runtime.token_manager,
        runtime.http,
        sleep_fn=sleep_fn,
        rate_limiter=runtime.rate_limiter,  # P2-4: shared per-process KIS throttle/counter
    )
    # P2-6 quote-split: snapshot polling (the call-volume bulk) runs on the second quote-only
    # credential when configured; the main client keeps account-path calls (balance/reconcile).
    quote_client: AuthFailSoftQuoteClient | None = None
    if quote_stack is not None:
        quote_client = AuthFailSoftQuoteClient(
            KisReadOnlyClient(
                # KisQuoteOnlyConfig is account-less by design (P2-6); KisReadOnlyClient/
                # KisTransport only read app_key/app_secret/base_url off `config` for query(),
                # never the account fields, so this cast is a safe structural narrowing.
                cast(KisConfig, quote_stack.config),
                quote_stack.token_manager,
                runtime.http,
                sleep_fn=sleep_fn,
                rate_limiter=quote_stack.rate_limiter,  # per-app-key throttle: must NOT share the main one
            )
        )
    feed = KisDataFeed(_as_read_client(quote_client or client), with_depth=with_depth)
    osm = OrderStateMachine()
    reconciler = Reconciler(osm, finding_sink=finding_sink)
    # Entry dry-run collaborators (pure). The rvol band classifier only READS its log to
    # derive thresholds (classify(), not record()), so the dry-run writes nothing here; an
    # empty/short log simply yields the fallback thresholds.
    activation = ActivationEngine(
        RvolBandClassifier(runtime.partition.log_dir / _RVOL_BAND_LOG_NAME),
        build_default_conditions(activation_params),
        DEFAULT_CORROBORATION_MAP,
    )
    # S0D X-2: env-loaded watcher params (or module default). The SAME instance builds the watcher
    # AND is stored on the runtime for proximity → tier proximity can't diverge from the watcher.
    watcher_params = watcher_params or _WATCHER_PARAMS
    watcher = Watcher(watcher_params)
    # KOSPI regime is read-only (index daily fetch) and order-free. Opt-in: the loop's main() enables
    # it to surface the BULL/SIDEWAYS/BEAR cohort LABEL (observability axis, NOT a gate); tests and
    # the order-loop wire their own. KOSPI index daily fetch is a quote-type read -> quote client when
    # split (1콜/거래일, tiny but keeps the main key purely account-path).
    # I4b-2c(§14): 주입된 regime feed(KRX 백필 소스·main 조립) 우선 — 없으면 기존 KIS 지수 소스로 빌드
    # (byte-identical). 주입 경로는 264봉 KRX 백필로 regime LABEL 활성(KIS ~100봉 inert 해소).
    kospi_regime_feed = (
        kospi_regime_feed
        if kospi_regime_feed is not None
        else (KospiRegimeFeed(_as_read_client(quote_client or client)) if enable_kospi_regime else None)
    )
    # 안 B(board별 레짐): KOSDAQ 지수 feed — 주입 우선, 없으면 기존 KIS(canonical trend_state·S3-SL2)를 KOSDAQ
    # index_iscd 로 돌린 2번째 인스턴스. 미주입+미빌드=None → board 라우팅 KOSPI 폴백·byte-identical. day-cached.
    kosdaq_regime_feed = (
        kosdaq_regime_feed
        if kosdaq_regime_feed is not None
        else (
            KospiRegimeFeed(
                _as_read_client(quote_client or client), index_iscd=kosdaq_index_iscd, board="KOSDAQ"
            )
            if (enable_kospi_regime and kosdaq_index_iscd)
            else None
        )
    )
    # 2.6-① shadow session/holiday gate: 거래일 캘린더(KIS CTCA0903R·거래일당 1회 lazy fetch·day-cached) —
    # order_loop 과 동일(order_loop.py:380). observe main() opt-in. None=time-only 게이트(휴장 캘린더 미적용).
    # SH-10 B1: KIS 가 모름(paper 키 EGW02006 영구 None)일 때 XKRX 로컬 달력으로 폴백하는 합성 —
    # 평일 공휴일에 관리 게이트가 동결가 위에서 도는 잔여 구멍 봉합(정본은 여전히 KIS 1차).
    # 구성 순서: 아래 지표 피드가 이 캘린더를 **주입받아야** RVOL 세션 정규화가 휴장을 인지하므로
    # (DK-7 잔여) 피드 조립보다 먼저 만든다.
    if enable_holiday_calendar:
        from stockbot.app.runtime.idle_policy import xkrx_calendar_or_none

        trading_calendar = CompositeTradingDayCalendar(
            KrTradingCalendar(quote_client or client),
            xkrx_calendar_or_none(),
        )
    else:
        trading_calendar = None
    # D0-S4: live rvol producer for the dry-run so observe's would_trigger matches the order loop.
    # Injected feed (tests) wins; else opt-in builds a live feed on the quote client (rvol = live
    # volume / day-cached KIS daily-bar baseline, 1 daily fetch / symbol / day — the snapshot's volume
    # is passed in so no extra price call). Default = NullIndicatorFeed (no producer → rvol None →
    # activation unmet → byte-identical to pre-S4).
    # 2026-07-17 owner prod 조회전용 전환(KIS_ENV=prod·ENABLE_TRADING=false) — 지표 피드는 quote
    # 클라이언트(rate 격리) 사용이라 main env 와 무관. 구 `env == "paper"` 게이트는 shadow=paper 세계
    # 가정의 잔재(f986348)로, prod 전환 시 피드가 NullIndicatorFeed 로 떨어져 rvol·intraday_swing_low·
    # W7-1b rescue 패스가 전부 무력화되던 결함 → env 체크 제거(order_loop 은 3f4c02b 에서 prod 빌드 기배선).
    if indicators is None:
        if enable_live_indicators:
            # Lazy import keeps the live feed out of the module's default import graph (order_loop seam).
            from stockbot.markets.kr.feed.kis_indicator_feed import KisIndicatorFeed

            # quote 미구성(quote_client=None) 시 피드가 main 키(client)로 폴백 — read-only 시세 호출이나
            # main 키의 rate 예산을 공유한다(quote-split 격리 없음). 현 prod env 는 KIS_QUOTE_* 구성됨(격리
            # 정상); 미구성 prod 가동 시 지표 fetch 가 main rate 를 소비한다는 점만 명시(W7 item7·코드 무변경).
            # calendar: 위 합성 캘린더 재사용(미구성이면 None = 요일-only, 기존 거동 그대로).
            indicators = KisIndicatorFeed(_as_read_client(quote_client or client), calendar=trading_calendar)
        else:
            indicators = NullIndicatorFeed()
    return ObserveRuntime(
        client=client,
        feed=feed,
        osm=osm,
        reconciler=reconciler,
        activation=activation,
        watcher=watcher,
        indicators=indicators,
        kospi_regime_feed=kospi_regime_feed,
        kosdaq_regime_feed=kosdaq_regime_feed,
        sector_rs_lookup=sector_rs_lookup,
        interpretation_path=interpretation_path,
        surface_snapshot_path=surface_snapshot_path,
        quote_client=quote_client,
        quote_rate_limiter=quote_stack.rate_limiter if quote_stack is not None else None,
        disabled_strategies=disabled_strategies,
        conviction_params=conviction_params or ConvictionParams(),
        loose_entry_params=loose_entry_params or LooseEntryParams(),
        size_mult_params=size_mult_params or SizeMultParams(),
        trading_calendar=trading_calendar,
        news_monitor=news_monitor,  # M-6: 보유 심볼 악재 공시 폴 게이트(None=비활성)
        entry_confirm_params=entry_confirm_params or EntryConfirmParams(),  # S0D X-A
        official_turnover_lookup=official_turnover_lookup,  # L1-2: ADV 분모 공식 거래대금 seam
        watcher_params=watcher_params,  # S0D X-2: proximity SSOT(= watcher build 인스턴스)
    )


class WatchSweeper:
    """워치리스트 저주기 스윕 + 관심 승격 (owner 2026-07-19 — "한 시간에 쓱 훑고, 볼만하면 집중 관찰").

    감시 자원 3단 구조의 가운데 층: 실시간(시나리오·포지션 = 기존 티어) ▸ **스윕(워치 전체 =
    interval_min 에 한 바퀴 로테이션·기본 60분)** ▸ 승격(스윕에서 |등락| ≥ promote_move_pct 관측된
    심볼 = 매 패스 집중 폴 + 알림 1회/일). 진입 편입은 여전히 스캔 펀널(좌표 검증)만 — 이 클래스는
    **관측·마크·알림**까지만(trade-inert·주문 무접촉). 등락 기준 = watch_marks.json 의 EOD 종가
    (큐레이션 훅 산출 — 사이클당 1회 재로드·부재 심볼은 판정 불가 = 승격 안 함·날조 0).

    콜 비용: n_watch/interval(83종·60분 = 시간당 83콜, 초당 0.02콜) + 승격 심볼당 패스마다 1콜.
    스윕 결과는 :meth:`marks` 로 노출 — dashboard marks.json 병합 → 표면 current_price 가 장중
    live 로 표시(EOD 폴백 대체). 캐시는 프로세스 메모리(재시작 소실 = EOD 폴백 무해).
    """

    _PROMOTED_CAP = 10  # 승격 동시 상한(과승격 = 스윕이 HOT 대역폭을 잠식하는 것 방지)

    def __init__(
        self,
        *,
        state_dir: str | Path | None = None,
        interval_min: float = 60.0,
        promote_move_pct: float = 3.0,
        alert: Callable[[str], None] | None = None,
        session_gate: Callable[[datetime], bool] | None = None,
    ) -> None:
        self._store = WatchlistCurationStore(watchlist_path(state_dir))
        self._marks_path = watch_marks_path()  # EOD 종가(등락 기준) — 큐레이션 훅이 유지
        self._interval_sec = max(60.0, interval_min * 60.0)
        self._promote_pct = promote_move_pct
        self._alert = alert
        self._session_gate = session_gate or (lambda now: is_kr_continuous_session(now))
        self._queue: list[str] = []  # 이번 사이클 잔여 로테이션 큐
        self._eod_close: dict[str, float] = {}
        self._cycle_date: str | None = None  # 승격·알림의 일 단위 리셋 축
        self._last_emit: datetime | None = None
        # 진도 기반 로테이션(2026-07-22 SH-8.20③ 수리): 사이클 시작 시각·원래 크기·방출 누계.
        # 구 방식(int(elapsed/step))은 패스 주기(≈20s)가 step(=interval/n≈38s)보다 짧으면 절반 이상
        # 패스가 0종목을 내, 한 바퀴가 설계 60분 대신 실측 321분(5.3시간)까지 밀렸다.
        self._cycle_start: datetime | None = None
        self._cycle_size: int = 0
        self._cycle_emitted: int = 0
        self._promoted: dict[str, str] = {}  # symbol -> 승격 시각 ISO(당일 유지)
        self._alerted: set[str] = set()  # 알림 1회/심볼/일
        self._cache: dict[str, dict[str, object]] = {}  # symbol -> {price, at}

    def _reload_cycle(self, now: datetime) -> None:
        """사이클 시작: 스토어 active 심볼 재로드 + EOD 종가 재로드 + 날짜 바뀌면 승격/알림 리셋."""
        try:
            records = self._store.load()
            self._queue = sorted(s for s, r in records.items() if r.active)
        except (
            Exception
        ):  # 스토어 일시 손상이 관측 패스를 죽이지 않게(fail-soft·다음 사이클 재시도)
            log.warning("watch_sweep_store_load_failed")
            self._queue = []
        raw = read_json_or_none_safe(self._marks_path)
        marks = raw.get("marks") if isinstance(raw, dict) else None
        self._eod_close = {
            s: float(m["close"])
            for s, m in (marks or {}).items()
            if isinstance(m, dict) and isinstance(m.get("close"), (int, float)) and m["close"] > 0
        }
        today = market_trading_date("KR")
        if today != self._cycle_date:
            self._cycle_date = today
            self._promoted.clear()
            self._alerted.clear()
        # 새 사이클의 진도 기준: 시작 시각·크기 고정, 방출 누계 리셋(진도 기반 방출의 앵커).
        self._cycle_start = now
        self._cycle_size = len(self._queue)
        self._cycle_emitted = 0

    def due_symbols(self, now: datetime) -> list[str]:
        """이번 패스에 폴할 워치 심볼: 로테이션 due 분량 + 승격 심볼(매 패스). 장외 = 빈 리스트."""
        if not self._session_gate(now):
            return []
        if not self._queue:
            self._reload_cycle(now)
            self._last_emit = now
            if not self._queue:
                return sorted(self._promoted)
        # 진도 기반 방출(SH-8.20③): "경과 시간 비율 곱하기 사이클 크기" 만큼 이번 사이클에 이미 방출됐어야
        # 하고, 그 목표에 못 미친 만큼을 이번 패스에 낸다. 구 방식(int(elapsed/step))은 패스 주기가
        # step 보다 짧으면 매 패스 0을 내 진도가 밀렸다 — 이 방식은 패스 주기·k=0 반복과 무관하게
        # interval_min 안에 큐를 완주한다. 버스트 캡(패스당 상한)은 유지해 지연 후 몰아치기·콜 폭증을 막되,
        # 진도를 따라잡을 만큼은 허용한다(캡 = 사이클 크기를 interval 동안 고르게 편 값의 3배 여유).
        anchor = self._cycle_start or now
        elapsed = max(0.0, (now - anchor).total_seconds())
        frac = min(1.0, elapsed / self._interval_sec) if self._interval_sec > 0 else 1.0
        target = math.ceil(self._cycle_size * frac)  # 지금까지 방출됐어야 할 누계
        want = max(0, target - self._cycle_emitted)
        burst_cap = max(3, math.ceil(self._cycle_size / max(1, self._interval_sec / 20.0)) * 3)
        k = min(want, burst_cap, len(self._queue))
        out = [self._queue.pop(0) for _ in range(k)]
        self._cycle_emitted += len(out)
        if out:
            self._last_emit = now
        return list(dict.fromkeys(out + sorted(self._promoted)))

    def observe(
        self, snapshots: Mapping[str, PriceSnapshot | None], polled: Iterable[str], now: datetime
    ) -> None:
        """폴 결과 반영: 마크 캐시 갱신 + 승격 판정(EOD 종가 대비 |등락| ≥ 임계) + 알림 1회/일."""
        for sym in polled:
            snap = snapshots.get(sym)
            if snap is None or not snap.has_finite_price():
                continue
            self._cache[sym] = {"price": float(snap.price), "at": now.isoformat()}
            base = self._eod_close.get(sym)
            if not base:
                continue  # 기준가 없음 = 판정 불가(날조 금지)
            chg = (snap.price - base) / base * 100.0
            if abs(chg) >= self._promote_pct and sym not in self._promoted:
                if len(self._promoted) >= self._PROMOTED_CAP:
                    continue  # 상한 — 초과분은 다음 사이클 재평가(로그만)
                self._promoted[sym] = now.isoformat()
                log.info("watch_sweep_promoted", extra={"symbol": sym, "chg_pct": round(chg, 2)})
                if self._alert is not None and sym not in self._alerted:
                    self._alerted.add(sym)
                    self._alert(
                        f"👁 워치 급변: {sym} {chg:+.1f}% (전일 종가 대비) — 집중 관찰 편입. "
                        f"진입 여부는 다음 스캔이 평가."
                    )

    def marks(self) -> dict[str, dict[str, object]]:
        """스윕 라이브 마크(symbol→{price,at}) — dashboard marks.json 병합용(후보 마크가 우선)."""
        return dict(self._cache)


# ── 단일 장부(KR+US)의 US 항 판독 seam (STR-2) ───────────────────────────────────────
#: 반환 = ``(US 합계 USD | None, USD/KRW | None, 신뢰불가 사유 | None, US 세션 정산 여부)``.
#: KR 게이트는 이 넷을 ``ShadowBook.apply_us_side`` 로 넘겨 오버레이를 만든다(환산·동결은 book).
UsSideRead = tuple["ShadowSideTotals | None", float | None, str | None, bool]
UsSideSource = Callable[[datetime], UsSideRead]


def us_session_settled(now: datetime, calendar: UsTradingCalendar) -> bool:
    """그 **ET 날짜의 정규장이 끝났는가** — US 당일 실현을 동결해도 되는 시각인가(STR-2 F2).

    US 측 ``us_shadow_runner._kr_session_settled`` 의 짝이다(그쪽은 KR 정규장 진행 여부를 본다).
    거래일이면 정규장 종료(16:00 ET · 조기폐장일 13:00) 이후만 참이고, ET 자정~개장 구간은
    **아직 그 거래일의 실현이 확정되지 않은 시각**이므로 거짓이다 — 여기서 참을 주면 아직
    열리지도 않은 세션의 0.0 이 그 KR 거래일 값으로 굳는다. 비거래일은 더 확정될 실현이 없으므로
    참이다(직전 확정값).
    """
    et_now = now.astimezone(ET)
    verdict = calendar.is_open_day(et_now.strftime("%Y%m%d"))
    is_trading_day = et_now.weekday() < 5 if verdict is None else verdict
    if not is_trading_day:
        return True
    phase = us_phase(now, calendar)
    # AFTER(폐장~20:00) 이거나 그 뒤 같은 날 CLOSED(20:00~자정) = 정규장 종료 후.
    return phase is UsSessionPhase.AFTER or et_now.time() >= US_AFTER_CLOSE


def make_us_side_source(
    settings: Settings,
    *,
    fx_quote: Callable[[datetime], tuple[float | None, str | None]] = usdkrw_quote,
    calendar: UsTradingCalendar | None = None,
) -> UsSideSource:
    """US 섀도우 장부 + 환율 판독기(합성 루트 조립). US 러너의 KR 항 판독과 **대칭**이다
    (``us_shadow_runner._kr_shadow_book_path`` + 같은 ``usdkrw_quote`` 캐시).

    환율은 **환산할 것이 있을 때만** 조회한다 — 장부 부재이거나 기여가 전 축 0 인 장부
    (``ShadowSideTotals.is_inert``)면 어떤 환율을 곱해도 결과가 같으므로 외부 조회를 건너뛴다
    (safety-audit F6: US 레인을 안 돌리는 설치가 매 KR 패스마다 Yahoo 를 때리지 않게).
    """
    book_path = Path(
        settings.get("US_DATA_STATE_DIR", US_DATA_STATE_DIR) or US_DATA_STATE_DIR
    ) / US_SHADOW_BOOK_FILENAME
    us_calendar = calendar if calendar is not None else UsTradingCalendar()

    def _read(now: datetime) -> UsSideRead:
        settled = us_session_settled(now, us_calendar)
        try:
            us = read_us_shadow_side(book_path, today_us=market_trading_date("US", now))
        except UsSideUntrusted as exc:
            # 장부가 있는데 못 믿는다 = 모르는 US 노출. 사유를 그대로 올려 게이트가 보류한다.
            log.warning("us_side_untrusted", extra={"error": str(exc)[:200]})
            return None, None, str(exc), settled
        if us is None:
            return None, None, None, settled   # 장부 부재 = US 항 미확인(book 이 등급 판정)
        if us.is_inert():
            return us, None, None, settled     # 환산 불요(전 축 0) — 환율 조회 생략
        rate, _as_of = fx_quote(now)
        return us, rate, None, settled

    return _read


def read_json_or_none_safe(path: Path) -> dict | None:
    """read_json_or_none 의 총체 fail-soft 판(깨진 JSON 도 None — 스윕 보조용·관측 경로 전용)."""
    try:
        from stockbot.shared.utils.atomic_json import read_json_or_none

        return read_json_or_none(path)
    except (OSError, ValueError):
        return None


def observe_once(
    runtime: LiveRuntime,
    obs: ObserveRuntime,
    *,
    candidates: Sequence[CandidateItem] = (),
    kill_switch_active: bool = False,
    entry_paused: bool = False,  # 조작 레이어 B-2: 운영자 진입 일시정지(kill 과 별도 사유·EXIT 무접촉)
    protective_blocked: Iterable[str] = (),
    bot_owned_symbols: Iterable[str] = (),
    poll_symbols: Iterable[str] | None = None,
    watch_sweeper: WatchSweeper
    | None = None,  # 워치 스윕 — due 심볼 폴 편입 + 관측 반영(trade-inert)
    scheduler: ObserveScheduler | None = None,
    now_mono: float | None = None,
    shadow_book: ShadowBook | None = None,
    shadow_comparison_books: Sequence[ShadowComparisonRuntime] = (),
    now: datetime | None = None,
    notify_transition: Callable[[str], None] | None = None,
    entry_ledger: ScenarioQueueReloader | None = None,
    shadow_approval_gate: ShadowApprovalGate | None = None,
    us_side_source: UsSideSource | None = None,
    band_advance_enabled: bool = False,
    band_wait_enabled: bool = True,
    retest_latch_enabled: bool = True,
    retest_buffer_pct: float = 0.5,
    retest_tol_pct: float = 0.5,
    retest_hold_n: int = _RETEST_HOLD_N_DEFAULT,
    retest_wick_body_ratio: float = _RETEST_WICK_BODY_RATIO_DEFAULT,
    progress: Callable[[], None] | None = None,
) -> ObserveReport:
    """Run ONE read-only observe pass. Submits no orders.

    ``shadow_book`` (D0 faithful-shadow): when set, after the read-only report is built this pass
    drives a COUNTERFACTUAL position lifecycle (would_trigger → 반사실 진입 → 관리/청산 at observed
    prices) and journals it to the counterfactual partition. ZERO orders (no order client involved) —
    purely additive: the shadow symbols are force-polled (so a held shadow position keeps a price even
    if it drops from the candidate set), and the shadow step is fail-soft (a shadow error never kills
    the observe pass). ``shadow_book is None`` = byte-identical to the pre-shadow read-only pass.

    Fail-fast / fail-loud by design: a token-issuance failure (KisAuthError), a KIS API
    error on the balance read (KisApiError), or an unparseable holding (BalanceParseError)
    propagate — an observe pass that cannot authenticate or cannot trust the balance must
    surface loudly rather than press on with fabricated state.

    Adaptive cadence (AC-4): ``poll_symbols`` restricts which CANDIDATE snapshots are fetched this
    pass (held symbols are ALWAYS polled — synthetic-stop / external monitoring). ``None`` = poll every
    candidate (the uniform default / back-compat). When a ``scheduler`` + ``now_mono`` are supplied the
    pass records each polled candidate's tier so the scheduler can re-prioritise its next poll; a
    polled candidate with no usable price is recorded as a fetch failure (cadence backs off). The gate
    is still evaluated for ALL candidates (cheap, no fetch) so blocks surface even for unpolled ones.

    Manage freshness: the snapshot poll above is the pass's dominant span (hundreds of symbols,
    sequential), so held + counterfactual symbols are **re-fetched right before** the shadow manage
    step — otherwise management always reads a snapshot older than the staleness ceiling and every
    tick degrades to ``data_unreliable_hold``. A failed re-fetch keeps the previous snapshot (honest
    ageing, never a fabricated fresh timestamp). ``shadow_book is None`` = no manage step = no
    re-fetch (zero extra calls).
    """
    from stockbot.shared.legacy_retirement import require_legacy_authority
    require_legacy_authority()
    candidate_symbols = list(dict.fromkeys(c.symbol for c in candidates))
    comparison_books = tuple(shadow_comparison_books)
    comparison_arms = [item.arm for item in comparison_books]
    if len(set(comparison_arms)) != len(comparison_arms):
        raise ValueError("duplicate shadow comparison arm")
    poll_set = None if poll_symbols is None else set(poll_symbols)
    # 이 pass 가 실제로 얼마나 걸렸나(초) — 관리 스냅샷 나이 결함(2026-09-15)의 원인 축이라 report 에
    # 싣는다. monotonic = 클럭 점프 무관.
    _pass_started_mono = time.monotonic()
    # F-5: pass 시작 total_calls 스냅샷(양 앱키) — pass 끝의 차 = 이 pass 의 실 KIS 콜.
    _calls_at_start = (
        runtime.rate_limiter.total_calls if runtime.rate_limiter is not None else 0
    ) + (obs.quote_rate_limiter.total_calls if obs.quote_rate_limiter is not None else 0)

    # 1. AUTH PROBE — fail-fast before any balance/quote logic. Shares the token manager
    #    the client's transport uses, so this is the single real issuance for the pass.
    runtime.token_manager.token()

    # 2. BALANCE POLL — propagates BalanceParseError (no silent 0 cost basis) / KisApiError.
    holdings = tuple(obs.client.get_balance())

    # 3. OWNERSHIP — anything not positively bot-owned is external/quarantined (fail-safe).
    ownership = classify_holdings(holdings, bot_owned_symbols)

    # 4. RECONCILE — infer per-order broker views from the balance, sweep through 5C-1.
    orders = obs.osm.all_orders()
    views = build_paper_broker_views(orders, holdings, ownership.external_symbols)
    findings = obs.reconciler.reconcile_all(views)
    blocked = union_blocked_symbols(obs.reconciler.symbols_blocked(), protective_blocked)

    # 5. SNAPSHOTS — held are ALWAYS polled; candidates are polled in full (poll_set None) or limited
    #    to the scheduler-selected subset (adaptive). Dedup, stable order. None = transient gap.
    held_symbols = [h.symbol for h in holdings]
    # D0: open counterfactual-shadow positions are ALWAYS polled too (like held) so a shadow position
    # keeps a fresh price for management even if its candidate drops from the scan/poll budget. Affects
    # ONLY the quote-poll list — ownership/reconcile/gate use holdings/candidates (untouched). None →
    # empty → byte-identical.
    # Open shadow positions AND armed-but-unfilled resting limits AND in-flight ladders are force-polled
    # (a pending PULLBACK_LIMIT / ladder leg needs a fresh price each tick to detect its pullback fill /
    # stale-reap, like a held position needs one to manage). Bounded by gross/heat commitments
    # (positions + pending + ladders).
    # B+ 운영자 pause 를 shadow book 에 주입(매 패스) — pending 1차 체결·사다리 NEW activity·
    # pyramid ADD 의 신규 노출 동결(EXIT/관리 무접촉 — set_entry_paused 도크스트링 커버리지).
    _shared_news_cache: dict[str, DisclosureAssessment | None] = {}
    if shadow_book is not None:
        shadow_book.set_entry_paused(entry_paused)
        # STR-2: 자본-보존 축을 재산출하기 **전에** 단일 장부의 US 항을 이 패스 값으로 갱신한다
        # (분모·gross·open risk·일손익이 전부 그 위에서 계산된다). 판독은 패스당 1회이고, KR 항은
        # 패스 안에서 계속 변하므로 게이트가 호출마다 라이브로 다시 센다. 미주입(us_side_source=
        # None)이면 US 항은 ``US_SIDE_ABSENT`` 로 남아 KR 항만으로 판정한다(KR_ONLY 정직 표기).
        if us_side_source is not None:
            _us_now = now or utc_now()
            _us_totals, _us_fx, _us_untrusted, _us_settled = us_side_source(_us_now)
            shadow_book.apply_us_side(
                _us_totals,
                fx_rate=_us_fx,
                now=_us_now,
                session_settled=_us_settled,
                untrusted_reason=_us_untrusted,
            )
            # safety-audit F7: **비교 arm 에도 같은 US 항**을 주입한다(판독·FX 조회는 위 1회).
            # US 노출은 arm 별 사실이 아니라 두 arm 과 운영 book 이 공유하는 외부 사실이다 —
            # arm 만 KR_ONLY 로 두면 같은 후보가 arm 마다 다른 분모·다른 heat 로 평가돼 cohort
            # 비교(어느 선별이 나았나)가 성립하지 않는다. 아래 :1950 의 arm 격리 규약("각
            # book/gate 가 자기 원장·claim·자본 한도를 소유")과 충돌하지 않는다: 그 규약은 한
            # arm 의 **자기 실현손익·claim** 이 다른 arm 을 막지 못하게 하는 것이고, 각 arm 은
            # 여기서도 자기 동결값·HWM 구성분으로 오버레이를 따로 만든다.
            for comparison in comparison_books:
                comparison.book.apply_us_side(
                    _us_totals,
                    fx_rate=_us_fx,
                    now=_us_now,
                    session_settled=_us_settled,
                    untrusted_reason=_us_untrusted,
                )
        # STR-15: 회수 판정 **직전**에 자본-보존 축을 매 패스 재산출한다. 구 코드는 진입 게이트가
        # 불릴 때만 갱신돼 후보 0건 패스·재기동 직후 창에서 일손실 정지를 아무도 보지 못했다
        # (safety-audit S1-2). 반환값은 아래 분기가 property 로 다시 읽는다(단일 축).
        _daily_loss_halted = shadow_book.refresh_capital_halt_state()
        if kill_switch_active:
            # STR-15(`STRATEGY.md` §8): kill 발동 시 미체결 진입(resting limit·사다리 미체결 leg)을
            # **전량 회수**한다 — live 가 브로커에 취소를 요청하는 것과 같은 사건을 반사실 레인에
            # 미러(원장 사유 ``kill_cancel``). 보유 포지션·청산은 무접촉(kill 은 진입만 얼린다).
            # 매 패스 호출해도 회수할 것이 없으면 no-op(마커도 남기지 않는다).
            shadow_book.reap_open_entries_on_halt("kill_switch_active")
        elif _daily_loss_halted and shadow_book.capital_halt_enforced:
            # 일손실 한도 정지도 같은 계약(§8 kill 행은 "kill·일손실 발동 시"라고 둘을 묶는다).
            # 단 **enforce 모드에서만** 회수한다 — record 레인(기본)이 회수하면 진입은 막지 않으면서
            # resting limit 만 지워 반사실 표본이 진입 유형별로 잘린다(safety-audit S1-1).
            shadow_book.reap_open_entries_on_halt("daily_loss_breached")
    for comparison in comparison_books:
        comparison.book.set_entry_paused(entry_paused)
    # F2: ShadowBook 3딕셔너리가 (symbol, strategy_id) 복합키로 재키잉됐으므로 poll 축(feed 는 bare
    # symbol 로 조회)은 symbol-iterator 로 추출(list(dict)=복합키가 아님).
    shadow_symbols: list[str] = []
    for book in ([shadow_book] if shadow_book is not None else []) + [
        comparison.book for comparison in comparison_books
    ]:
        shadow_symbols.extend(book.open_symbols() + book.pending_symbols() + book.plan_symbols())
    # 워치 스윕 due(로테이션 + 승격 심볼) — 후보/보유와 dedup 되어 스냅샷 1회(콜 증가 = 스윕분만).
    sweep_due = (
        list(watch_sweeper.due_symbols(now or utc_now())) if watch_sweeper is not None else []
    )
    # 감시 실효(2026-07-20): 시나리오 큐 감시 심볼은 후보 파일 로테이션과 무관하게 **항상** 폴링한다
    # (D0 shadow-position 동형). 후보는 일 단위로 갈리지만 스윙 시나리오는 수일 생존 — 후보에서
    # 빠졌다고 감시를 끊으면 "감시 중" 표시가 거짓이 된다(트리거 평가·승격·현재가 전부 정지).
    scenario_watch = entry_ledger.watching_symbols() if entry_ledger is not None else []
    if poll_set is None:
        watch = held_symbols + shadow_symbols + scenario_watch + candidate_symbols + sweep_due
    else:
        watch = (
            held_symbols
            + shadow_symbols
            + scenario_watch
            + [s for s in candidate_symbols if s in poll_set]
            + sweep_due
        )
    watch = list(dict.fromkeys(watch))
    snapshots: dict[str, PriceSnapshot | None] = {}
    for s in watch:
        snapshots[s] = obs.feed.get_snapshot(s)
        if progress is not None:  # F-6: 순차 폴이 pass 의 지배 구간 — 진행 심장(스로틀·fail-soft)
            progress()
    if watch_sweeper is not None and sweep_due:
        # 스윕 관측 반영: 마크 캐시 + 승격 판정 + 알림(1회/일). 실패해도 패스는 계속(fail-soft).
        try:
            watch_sweeper.observe(snapshots, sweep_due, now or utc_now())
        except Exception as exc:
            log.warning("watch_sweep_observe_failed", extra={"error": repr(exc)})

    # 6. GATE — observe only. The decision is recorded, never acted on (no order client).
    gate_decisions = {
        s: evaluate_gate(
            action=GateAction.ENTRY,
            symbol=s,
            kill_switch_active=kill_switch_active,
            entry_paused=entry_paused,  # B-2: 운영자 pause — 별도 사유(operator_entry_pause)로 기록
            blocked_symbols=blocked,
            external_symbols=ownership.external_symbols,
        )
        for s in candidate_symbols
    }

    # 7. ENTRY DRY-RUN — run the real activation + watcher on live prices (no order). Only candidates
    #    polled this pass have a snapshot (``sym in snapshots``); the rest keep their schedule + cache
    #    untouched. A polled candidate with no usable price (transient gap) cannot be evaluated, and is
    #    recorded as a fetch failure so the scheduler backs its cadence off instead of re-hammering it.
    entry_evals: dict[str, EntryEvalRow] = {}
    # ③-b 복수 setup: 후보당 **2차 setup**(primary 외 eligible setup)의 (playbook, EntryEvalRow) 목록.
    # report 축(entry_evals·측정 스키마)은 primary 만 담아 byte-identical — 공존 진입은 shadow-only 이 별
    # 축을 소비(_run_shadow_step). 대부분 후보는 setup 1개 = 빈 목록(무비용).
    setup_evals: dict[str, list[tuple[str, EntryEvalRow]]] = {}
    # P5-1: market-wide KOSPI regime state for the pass (cache hit per trading date). ENTRY 평가 前
    # 산출(P2 conviction 레짐 축 입력) — report 도 재사용. read-only label, no gate effect.
    _regime = obs.kospi_regime_feed.get_regime() if obs.kospi_regime_feed is not None else None
    kospi_state = (
        _regime.state.value if (_regime is not None and _regime.state is not None) else None
    )
    # trend x vol 결합(owner 2026-07-19): shadow manage(decider regime 축) 주입 전용 유효 레짐 —
    # bull ∧ elevated/panic = "sideways". cohort 스탬프·P3 배수는 순수 trend(kospi_state) 유지
    # (측정축 오염 금지·P3 적용은 별도 정책 판단). live _manage_position 과 동일 규칙(파리티).
    kospi_manage_state = effective_manage_regime(
        kospi_state,
        _regime.volatility_state if _regime is not None else None,
        load_board_flow_state(obs.surface_snapshot_path, "kospi"),  # R3: 외인 수급(fail-open)
    )
    # 안 B(board별 레짐): KOSDAQ 지수 레짐도 pass-level 1회 산출(day-cached·추가 콜 지수 1개/거래일). 후보의
    # board 로 kospi/kosdaq 중 선택(select_board_regime_state). feed=None 이면 None → KOSPI 폴백(byte-identical).
    _kosdaq_regime = (
        obs.kosdaq_regime_feed.get_regime() if obs.kosdaq_regime_feed is not None else None
    )
    kosdaq_state = (
        _kosdaq_regime.state.value
        if (_kosdaq_regime is not None and _kosdaq_regime.state is not None)
        else None
    )
    # W1-C1 파리티(#5 불변식): 시나리오 큐 advance 를 진입 dry-run **앞**에서 돌린다(order_loop 과 동일 순서
    # = advance→평가). 확증 틱에 advance_retest 가 WATCH→RETEST_ARMED→TRIGGERED 를 먼저 전진시켜야 아래
    # state_for 리더가 order_loop 과 같은 상태를 읽는다. 구판(평가→advance)에선 observe 가 RETEST_ARMED 를
    # 읽어 QUEUE 강등하는데 order 는 advance 후 TRIGGERED 를 읽어 IMMEDIATE 유지 → 같은 틱 shadow≠live 판정
    # 이 갈렸다(충실도 파괴). 큐는 기록·정리 층(발주 결정 무관·신규 API 콜 0 = 이 패스 스냅샷 재사용).
    # entry_ledger None(테스트/one-shot) = 무접촉. ``_now_s`` 는 advance·shadow fire_gate·handoff 가 공유하는
    # 단일 타임스탬프(order_loop ``effective_now`` 동형).
    _now_s = now or utc_now()
    # W1-C1: C1c 리테스트 래치 상태 리더(order_loop parity) — entry_ledger 미배선이면 None(무접촉).
    _scn_state_fn = entry_ledger.state_for if entry_ledger is not None else None
    if entry_ledger is not None:

        def _queue_mark(sym: str) -> float | None:
            snap = snapshots.get(sym)
            return snap.price if snap is not None and snap.has_finite_price() else None

        def _wait_ctx(sym: str) -> WaitTickContext:
            from stockbot.entry.wait_features import WaitTickContext

            snap = snapshots.get(sym)
            mark = snap.price if snap is not None and snap.has_finite_price() else None
            vol = snap.volume if snap is not None else None
            rvol = atr = None
            try:
                rvol = obs.indicators.get_rvol(sym, vol)
            except Exception:
                rvol = None
            try:
                atr = obs.indicators.get_atr(sym)
            except Exception:
                atr = None
            if snap is None:
                return WaitTickContext(mark=mark, rvol=rvol, atr=atr)
            return WaitTickContext(
                mark=mark,
                rvol=rvol,
                atr=atr,
                bid=snap.bid,
                ask=snap.ask,
                vwap=snap.vwap,
                day_high=snap.day_high,
                day_low=snap.day_low,
            )

        def _retest_bars(sym: str) -> Sequence[RetestBar] | None:
            # W1-C6(A-3): 확정 분봉 버퍼(swing_low 와 fetch 공유·TTL 캐시). 지원 안 하는 feed/실패 = None
            # (세션 스칼라 근사 폴백 — 단 그 부재가 확정 결손이면 _retest_bars_degraded 가 보류시킨다).
            # advance_retest 가 RETEST_ARMED 심볼만 호출(rate-limit 예산).
            ind = obs.indicators
            get_bars = getattr(ind, "get_intraday_confirmed_bars", None)
            if ind is None or get_bars is None:
                return None
            try:
                return cast("Sequence[RetestBar] | None", get_bars(sym))
            except Exception:
                return None

        # W3-T4a: 분봉 버퍼 부재의 **사유**(IntradayBarIntegrity). 위 버퍼 조회와 **같은 fetch** 를 설명하는
        # 레코드를 읽을 뿐이라 추가 KIS 콜 0. 무결성 seam 이 없는 feed(NullIndicatorFeed·테스트 stub)면 None
        # = 판정 근거 없음 = 기존 거동 byte-identical(과차단 금지).
        def _bar_integrity(sym: str) -> IntradayBarIntegrity | None:
            return intraday_bar_integrity(obs.indicators, sym)

        # 원장은 **실제 거절이 생긴 틱에만** 만든다(무사건 틱 I/O 0 — 대부분의 틱이 여기다).
        _deny_sink: list[DenyLedger | None] = [None]

        def _deny_bar_integrity(
            sym: str, integ: IntradayBarIntegrity | None, *, stage: str, would_trigger: bool
        ) -> None:
            """분봉 무결성 결손으로 보류한 사실을 entry_deny.v1 원장에 남긴다(fail-soft·주문 무접촉).

            원장 선택 근거: 이 사건은 "armed 후보를 결정 시점에 거절했다"는 **결정 축**이라
            ``entry_deny.v1`` 가 자리다. band_transitions 는 상태 **전이** 원장이라 전이가 없는 이 보류를
            담을 자리가 없다(전이 0건인 것이 이 수정의 요지다)."""
            if _deny_sink[0] is None:
                try:
                    _deny_sink[0] = DenyLedger(runtime.partition.log_dir)
                except Exception:
                    log.warning("bar_integrity_deny_ledger_unavailable", exc_info=True)
                    return
            sink = _deny_sink[0]
            if sink is None:
                return
            feats = dict(integ.as_dict()) if integ is not None else {}
            feats["stage"] = stage
            # A2: 심볼x사유x거래일 1회만. 이 보류는 결손이 이어지는 **매 틱** 재평가되므로 그대로
            # append 하면 5초 틱 기준 심볼당 하루 최대 ~4.7k 행이 쌓이고, 사유별 집계가 사건 수가
            # 아니라 결손 지속시간을 세게 된다(중복 억제는 sink 앞단 = deny_ledger 소유).
            sink.record_once_per_day(
                build_deny_record(
                    symbol=sym,
                    trading_date=market_trading_date("KR", _now_s),
                    source="shadow",
                    action="REJECT",
                    reason=SEM_BAR_INTEGRITY_DEGRADED,
                    would_trigger=would_trigger,
                    features=feats,
                )
            )

        def _retest_bars_degraded(sym: str) -> bool:
            # advance_retest 는 **버퍼가 비었고 RETEST_ARMED 일 때만** 이걸 부른다 = 근사 폴백 직전.
            # 확정 결손이면 근사 확증을 보류하고(전이 0) 사유를 원장에 남긴다.
            integ = _bar_integrity(sym)
            if integ is None or integ.ok:
                return False
            # A2: would_trigger 는 "근사 폴백이었다면 이 틱에 확증됐을까"를 실제로 판정해 싣는다
            # (구판 = 무조건 True → 되돌림이 오지도 않은 틱까지 격발 후보로 계상).
            _deny_bar_integrity(
                sym, integ, stage=DENY_STAGE_RETEST_CONFIRM,
                would_trigger=entry_ledger.retest_approx_would_confirm(
                    sym,
                    mark_fn=_queue_mark,
                    wait_ctx_fn=_wait_ctx,
                    tol_pct=retest_tol_pct,
                    hold_n=retest_hold_n,
                    wick_body_ratio=retest_wick_body_ratio,
                ),
            )
            return True

        entry_ledger.advance(
            _queue_mark,
            now=_now_s,
            band_advance_enabled=band_advance_enabled,
            band_wait_enabled=band_wait_enabled,
            # wait_ctx 는 wait 피처뿐 아니라 preentry day 구조·C1c retest(day_low) 도 소비.
            wait_ctx_fn=_wait_ctx,
            retest_latch_enabled=retest_latch_enabled,
            retest_buffer_pct=retest_buffer_pct,
            retest_tol_pct=retest_tol_pct,
            retest_bars_fn=_retest_bars,
            retest_bars_degraded_fn=_retest_bars_degraded,
            retest_hold_n=retest_hold_n,
            retest_wick_body_ratio=retest_wick_body_ratio,
        )

        # W7-1b: 장중 stop 재산출 rescue 패스(cadence-gated). scenario-less 후보(no_stop_level 등)를
        # fresh 진입 TF 구조(get_intraday_swing_low)+확정가(get_intraday_confirmed_bars 최신 close)로
        # 재산출→멱등 enqueue. feed(obs.indicators) 부재/미지원 = 패스 전체 no-op(불필요 파일 read 회피).
        _rescue_ind = obs.indicators
        if _rescue_ind is not None and hasattr(_rescue_ind, "get_intraday_confirmed_bars"):

            def _rescue_swing(sym: str) -> float | None:
                get_swing_low = getattr(_rescue_ind, "get_intraday_swing_low", None)
                if get_swing_low is None:
                    return None
                try:
                    lo = cast("float | None", get_swing_low(sym))
                except Exception:
                    return None
                # W3-T4a: **그 fetch 의** 무결성을 뒤에 묻는다(추가 콜 0). 확정 결손(예외·절단)이면 값을
                # 버린다 — 절단된 시리즈의 스윙 저는 진짜 저점보다 높게 나와 스톱을 실제 구조 위로 당기고,
                # 그 좌표가 rescue 로 큐에 재적재된다. 값을 안 내면 rescue_scenarioless_candidate 가
                # rescue_failed 로 정직하게 건너뛴다(기존 스톱 무접촉·SL 하향 0).
                # rescue 는 심볼당 swing→price 순서라 원장 기록은 여기 한 곳만(중복 행 방지).
                integ = _bar_integrity(sym)
                if integ is not None and not integ.ok:
                    _deny_bar_integrity(
                        sym, integ, stage=DENY_STAGE_RESCUE_STOP, would_trigger=False,
                    )
                    return None
                return lo

            def _rescue_price(sym: str) -> float | None:
                # 확정 분봉 버퍼의 최신 close = look-ahead-safe fresh 현재가(forming 봉 제외·swing_low 와
                # fetch/TTL 캐시 공유 = 추가 KIS 콜 0). swing_low 와 별개 fetch 경로 신설 금지.
                try:
                    bars = _rescue_ind.get_intraday_confirmed_bars(sym)
                except Exception:
                    return None
                # W3-T4a: 같은 fetch 의 확정 결손이면 가격도 버린다(_rescue_swing 이 이미 원장에 남김).
                integ = _bar_integrity(sym)
                if integ is not None and not integ.ok:
                    return None
                if not bars:
                    return None
                close = getattr(bars[-1], "close", None)
                if not isinstance(close, (int, float)) or isinstance(close, bool):
                    return None
                c = float(close)
                return c if (math.isfinite(c) and c > 0.0) else None

            entry_ledger.rescue_scenarioless(
                _rescue_swing,
                _rescue_price,
                now=_now_s,
                trading_date=market_trading_date("KR", _now_s),
            )
    # STR-14 §8: 신규 진입 사이징 dd 곱수의 shadow 생산자 — 패스당 1회 산출(순수·상태 무변경).
    # shadow book 미배선(관측 전용 패스) = None → 곱수 중립(honest-absent).
    _shadow_dd_pct = shadow_book.cumulative_drawdown_pct if shadow_book is not None else None
    for candidate in candidates:
        sym = candidate.symbol
        if sym not in snapshots:
            continue  # not polled this pass (adaptive) — leave its schedule/cache as-is
        snap = snapshots[sym]
        if snap is None or not snap.has_finite_price():
            if scheduler is not None and now_mono is not None:
                scheduler.record(
                    sym,
                    tier=Tier.COLD,
                    family=candidate_family(candidate),
                    proximity=None,
                    now=now_mono,
                    fetch_ok=False,
                )
            continue
        _kos_vol = _regime.realized_vol_annual_pct if _regime is not None else None
        try:
            entry_evals[sym] = _dry_run_entry(
                obs,
                candidate,
                snap,
                gate_decisions[sym].allowed,
                scheduler=scheduler,
                now_mono=now_mono,
                kospi_regime_state=kospi_state,  # P3 레짐x전략 배수 입력(pass-level 1회 산출)
                kosdaq_regime_state=kosdaq_state,  # 안 B: board=KOSDAQ 후보 라우팅용(pass-level 1회 산출)
                kospi_realized_vol_pct=_kos_vol,
                cumulative_drawdown_pct=_shadow_dd_pct,  # STR-14 §8 dd 곱수(shadow 장부 산출)
                now=now or utc_now(),  # S0D X-A: VI 재개-hold 타이밍(wall-clock)
                scenario_state_fn=_scn_state_fn,  # W1-C1: 리테스트 emission 강등 리더
            )
        except UnsupportedScenarioSetup as exc:
            # 한 후보의 셋업 불일치는 그 후보를 건너뛸 사유이지 루프를 죽일 사유가 아니다
            # (2026-09-08 22:0x crash-loop 실사고 — 발원지는 rescue 의 REJECTED 셋업 재적재).
            _log_unsupported_setup_once(sym, str(exc))
            continue
        # ③-b: 이 후보의 **2차 setup**(primary 외 eligible)들을 primary_override 로 재평가 → 공존 진입 축.
        # side-effect(VI observe·scheduler.record) 재기록 안 함(record_side_effects=False·이중 기록 방지).
        _eligible = _eligible_setup_playbooks(candidate)
        _primary_pb = select_primary_playbook(
            _eligible or candidate.allowed_playbooks, style=candidate.style
        )
        _secondary = [pb for pb in _eligible if pb != _primary_pb]
        if _secondary:
            setup_evals[sym] = [
                (
                    pb,
                    _dry_run_entry(
                        obs,
                        candidate,
                        snap,
                        gate_decisions[sym].allowed,
                        scheduler=scheduler,
                        now_mono=now_mono,
                        kospi_regime_state=kospi_state,
                        kosdaq_regime_state=kosdaq_state,
                        kospi_realized_vol_pct=_kos_vol,
                        cumulative_drawdown_pct=_shadow_dd_pct,
                        now=now or utc_now(),
                        primary_override=pb,
                        record_side_effects=False,
                        scenario_state_fn=_scn_state_fn,  # W1-C1: 2차 setup 도 same 리더(미매핑→None)
                    ),
                )
                for pb in _secondary
            ]

    # 관리 직전 재신선화(2026-09-15 실측 P0 수리). 위 5단계 폴은 보유·반사실 심볼을 **맨 앞**에서 한 번
    # 조회한 뒤 후보·시나리오 감시까지 수백 종목을 순차 조회한다(실측 pass 당 558~593 콜). 그런데 그
    # 스냅샷의 소비자인 관리 단계(_run_shadow_step)는 pass 의 **끝**이라, 관리가 보는 나이가 항상
    # 상한(DEFAULT_MAX_SNAPSHOT_AGE_SEC 120s)을 넘어 매 틱 data_unreliable_hold 로 죽었다(러너 로그
    # 2026-09-15: position_action 565건 전부 hold/data_unreliable_hold · max_data_age_sec_seen 517~521s).
    # 그래서 관리가 소비하는 심볼만 여기서 다시 조회해 "조회 → 관리" 간격을 초 단위로 만든다.
    #   · 대상 = 보유 + 반사실 포지션/미체결/계획(= 위에서 force-poll 하는 집합. 총위험 한도로 종목 수가
    #     묶여 있어 추가 콜은 그 수 x (시세 + 호가)).
    #   · 후보·시나리오 감시는 재조회하지 않는다 — 진입 판정은 위에서 자기 스냅샷으로 이미 끝났다.
    #   · 재조회 실패(None)는 **덮어쓰지 않는다** — 기존 스냅샷이 남아 나이가 정직하게 늙고 stale 게이트가
    #     제대로 발동한다(가짜 신선도 0).
    #   · 관리 단계가 없는 패스(shadow book 미배선 = 순수 관측)는 무접촉 = 콜 0.
    # 임계·data_ok 계약·스톱 관통 예외는 손대지 않는다(안전 방향 불변).
    n_refetched_for_manage = 0
    manage_snapshot_age_max_sec: float | None = None
    if shadow_book is not None or comparison_books:
        manage_symbols = [
            s for s in dict.fromkeys(held_symbols + shadow_symbols) if s in snapshots
        ]
        for s in manage_symbols:
            refreshed = obs.feed.get_snapshot(s)
            if refreshed is not None:
                snapshots[s] = refreshed
                n_refetched_for_manage += 1
            if progress is not None:  # F-6: 재조회도 진행 심장에 박동을 남긴다(무응답 오판 방지)
                progress()
        _age_at = utc_now()  # 관리가 쓰는 클럭과 동일(ShadowBook age_now_fn 기본 = 벽시계)
        for s in manage_symbols:
            snap = snapshots.get(s)
            if snap is None:
                continue
            age = snap.age_sec(_age_at)
            if age is None or not math.isfinite(age):
                continue  # 나이 미상은 날조하지 않는다
            manage_snapshot_age_max_sec = (
                age if manage_snapshot_age_max_sec is None else max(manage_snapshot_age_max_sec, age)
            )

    # P2-7: THIS process's rolling KIS call count (last 60s) from the per-process limiter (null-safe:
    # 0 when no limiter — tests). Surfaced on the report + the dashboard SystemStatus for rate-limit
    # observability; counts only this process's calls (cross-process total is P2-6).
    # P2-7 counter: sum BOTH limiters when the quote-split is active (the process's true KIS
    # load spans two app keys; per-key throttling stays separate, only the observation sums).
    kis_calls = runtime.rate_limiter.calls_in_window() if runtime.rate_limiter is not None else 0
    if obs.quote_rate_limiter is not None:
        kis_calls += obs.quote_rate_limiter.calls_in_window()
    _calls_at_end = (
        runtime.rate_limiter.total_calls if runtime.rate_limiter is not None else 0
    ) + (obs.quote_rate_limiter.total_calls if obs.quote_rate_limiter is not None else 0)
    snapshot_times: list[datetime] = []
    snapshots_complete = bool(snapshots)
    for snapshot in snapshots.values():
        if snapshot is None or not snapshot.has_finite_price():
            snapshots_complete = False
            break
        try:
            stamped = datetime.fromisoformat(snapshot.ts_iso.replace("Z", "+00:00"))
        except (AttributeError, TypeError, ValueError):
            snapshots_complete = False
            break
        snapshot_times.append(
            stamped.replace(tzinfo=UTC) if stamped.tzinfo is None else stamped.astimezone(UTC)
        )
    oldest_snapshot_at = (
        min(snapshot_times).isoformat() if snapshots_complete and snapshot_times else None
    )
    reconcile_blocking = len(obs.reconciler.symbols_blocked())
    reconcile_diverged = sum(finding.outcome is ReconcileOutcome.DIVERGED for finding in findings)
    outstanding_orders = sum(order.state not in TERMINAL_STATES for order in orders)
    report = ObserveReport(
        run_id=runtime.run_id,
        auth_ok=True,
        holdings=holdings,
        ownership=ownership,
        reconcile_findings=findings,
        blocked_symbols=blocked,
        snapshots=snapshots,
        gate_decisions=gate_decisions,
        entry_evals=entry_evals,
        kis_calls_in_window=kis_calls,
        kis_calls_this_pass=_calls_at_end - _calls_at_start,
        kospi_regime_state=kospi_state,
        kill_switch_active=kill_switch_active,  # 2.6-⑥: 권위값 저장(대시보드 0-후보 거짓표시 차단)
        oldest_snapshot_at_utc=oldest_snapshot_at,
        reconcile_blocking_count=reconcile_blocking,
        reconcile_divergence_count=reconcile_diverged,
        outstanding_orders=outstanding_orders,
        pass_seconds=time.monotonic() - _pass_started_mono,
        manage_snapshot_age_max_sec=manage_snapshot_age_max_sec,
        n_refetched_for_manage=n_refetched_for_manage,
    )
    log.info("observe_pass", extra={"observe": report.redacted()})

    # SH-3.6 1단계(관측 전용·trade-inert): 이 pass 의 진입 단계 유지율 분모를 영속한다. entry_deny.v1 은
    # armed-but-denied(분자)만 담아 r 을 낼 수 없다(plan.md SH-3.6). 위에서 이미 만든 EntryEvalRow 만
    # 읽고(재평가 0·추가 API 콜 0), report 확정 뒤 1회 호출된다. 관측 pass 에는 주문 경로가 없으므로
    # entry_gate stage 는 싣지 않는다(submissions=None — 없는 사실을 0 으로 날조하지 않는다).
    # 원장은 **후보가 실제로 평가된 pass 에만** 만든다(무후보 pass I/O 0 — 대부분의 pass 가 여기다).
    if entry_evals:
        try:
            _funnel_sink = GateFunnelLedger(runtime.partition.log_dir)
        except Exception:  # 계측 sink 구성 실패가 관측 pass 를 깨지 않는다(사유는 남긴다)
            log.warning("gate_funnel_ledger_unavailable", exc_info=True)
        else:
            record_entry_funnel(
                _funnel_sink,
                # gate_funnel._EvalLike declares its members as plain (settable) Protocol
                # attributes; EntryEvalRow is a frozen dataclass (read-only), which mypy treats
                # as structurally incompatible even though record_entry_funnel only reads these
                # fields (never assigns through the Protocol reference). Safe narrowing cast.
                evals=cast("Iterable[_EvalLike]", entry_evals.values()),
                submissions=None,
                trading_date=market_trading_date("KR", _now_s),
                source="observe",
                run_id=runtime.run_id,
            )

    # D0 faithful-shadow: drive the counterfactual lifecycle off THIS pass's verdicts (would_trigger +
    # observed prices). Fail-soft — a shadow error must never degrade the read-only observation (which
    # is the actual product of this loop). ZERO orders. Additive: report above is already final.
    if shadow_book is not None:
        # S5-4 entry ledger (shadow, live order_tick 과 대칭·발주 결정 무관 — 큐는 기록·정리 층):
        #  · advance: 진입 dry-run **앞**에서 이미 실행(W1-C1 파리티 — 위 참조·이 패스 스냅샷 재사용).
        #  · fire_gate: 반사실 진입 前 큐 fire 마커 커밋(fire-after-save)·재발주 차단(_run_shadow_step 로 전달).
        #  · handoff: 이번 패스 새로 성립한 반사실 포지션의 시나리오를 MANAGED 로 인계(evict).
        # entry_ledger None(테스트/one-shot) = 완전 무접촉(반사실 진입 byte-identical). ``_now_s`` = advance 와
        # 공유하는 단일 타임스탬프(위에서 산출).
        _fire_gate: Callable[[str, str | None, str], bool] | None = None
        _pre_shadow_syms: frozenset[str] = frozenset()
        if entry_ledger is not None:

            def _fire_gate(sym: str, pb: str | None, leg: str) -> bool:
                return entry_ledger.fire_entry(sym, pb, leg, now=_now_s)

            _pre_shadow_syms = frozenset(
                sp.position.symbol for sp in shadow_book.positions.values()
            )
        # R7-D1: snapshot the shadow position set BEFORE the step (the step evolves it in place) so the
        # post-step diff can surface discrete transitions (진입/청산/부분청산/상태변화) to Telegram, the
        # SAME faithful mirror the order loop does around order_tick. (qty_open, state) only — the diff is
        # OBSERVATIONAL (never mutates the book). ShadowPosition wraps a Position (``.position``), so this
        # reuses the shared ``detect_transitions``/``state_label`` — no duplicate logic, no [SHADOW] policy
        # divergence. None when no notifier is wired (tests / one-shot) → zero added work.
        # F2: transition 스냅샷은 bare symbol 로 키잉(shared detect_transitions 는 order_loop 과 공유·
        # 메시지 텍스트가 symbol → 복합키 노출 방지·거동 byte-identical). 종목당 1 포지션이라 충돌 없음.
        prev_shadow = (
            {
                sp.position.symbol: (sp.position.qty_open, state_label(sp.position.state))
                for sp in shadow_book.positions.values()
            }
            if notify_transition is not None
            else None
        )
        try:
            _run_shadow_step(
                shadow_book,
                candidates,
                entry_evals,
                snapshots,
                _now_s,
                session_open=_shadow_session_open(obs, _now_s),
                # SH-10(자정 오청산 수리): 관리·청산·체결은 거래소에 print 가 존재하는 창(거래일
                # 09:00-15:40 KST)에서만. 닫힌 장 = 동결 가격 = 새 사실 없음 — step 전체 skip.
                manage_session_open=_shadow_manage_session_open(obs, _now_s),
                indicators=obs.indicators,  # S0D-D1: 보유 심볼 rvol 산출(선제 손절 거래량 게이트)
                news_monitor=obs.news_monitor,  # S0D M-6: 보유 심볼 악재 공시 폴(간격 게이트·fail-soft)
                sector_rs_lookup=obs.sector_rs_lookup,  # 슬라이스 A: 섹터 RS margin-tiebreaker(day-cached·None=inert)
                interpretation_path=obs.interpretation_path,  # D-1: LLM 해석 severity(mtime 캐시·None=inert)
                setup_evals=setup_evals,  # ③-b: 후보당 2차 setup(공존 진입 축·shadow-only)
                fire_gate=_fire_gate,  # S5-4 entry ledger(fire-after-save·재발주 차단·None=기존 거동)
                approval_gate=shadow_approval_gate,
                regime_state=kospi_manage_state,  # exit-forecast ④레짐 축(trend x vol 유효 레짐·None=미분류 graceful)
                news_cache=_shared_news_cache,
                prune_news_monitor=not comparison_books,
            )
        except Exception as exc:  # 관찰 보호 우선 — shadow 예외는 패스를 죽이지 않는다
            log.warning("shadow_step_failed", extra={"error": repr(exc)})
        # R7-D1 calm transition push (after the step, observational): a shadow FILL/exit/scale-out/state
        # change is surfaced to the operator with a [SHADOW] prefix (added by the notify closure). A calm
        # pass (no change) is silent. safe_fire: a notify exception can NEVER reach the observe pass
        # (defense-in-depth; the notify closure is already fail-soft) — the counterfactual step already ran.
        if notify_transition is not None and prev_shadow is not None:
            _lines = detect_transitions(
                prev_shadow,
                {sp.position.symbol: sp.position for sp in shadow_book.positions.values()},
            )
            if _lines:
                safe_fire(notify_transition, "\n".join(_lines), logger=log)
        # S5-4 handoff: 이번 패스에 새로 성립한 반사실 포지션의 시나리오를 MANAGED 로 인계(evict). ARM(resting)
        # 은 아직 포지션이 아니므로(positions 미등장) 미인계 — 체결로 포지션이 등장한 패스에서만 인계.
        if entry_ledger is not None:
            for sp in shadow_book.positions.values():
                if sp.position.symbol not in _pre_shadow_syms:
                    from stockbot.analysis.nominate_candidate import mark_evaluation_entered

                    try:
                        mark_evaluation_entered(
                            entry_ledger.state_dir,
                            scenario_id=sp.position.originating_scenario_id,
                            scenario_revision=sp.position.originating_scenario_revision,
                            bar_revision=sp.position.bar_revision,
                            position_id=sp.trade_id,
                            at=_now_s.isoformat(),
                        )
                    except (OSError, ValueError):
                        log.warning("scenario_evaluation_entered_sync_failed", exc_info=True)
                    _transition = entry_ledger.handoff_managed(
                        sp.position.symbol, None, now=_now_s
                    )
                    # STR-16: 보유 거래일 기준점은 **leg1 발주 커밋 거래일**(시나리오 원장 각인)이다.
                    # ``_open`` 은 체결 시각으로 각인해 두었으므로 시나리오 값이 있으면 그것으로
                    # 교정한다(없으면 체결 거래일 유지 — 날조 0).
                    _entry_td = getattr(_transition, "entry_trading_date", None)
                    if _entry_td:
                        sp.position = replace(sp.position, entry_trading_date=str(_entry_td))
            # ⚠️ SH-8.18 잔여(2026-07-22 · owner 지적 "shadow 인데 왜 미체결이 평생 남냐"): shadow 는
            # 브로커 체결 통보가 없어 SUBMITTED_LEG1 을 ENTERED 로 넘길 주체가 없다. handoff(위)는 실
            # **포지션**이 등장한 종목만 evict 하고, ``_advance``(TTL/APPROACH)는 SUBMITTED 를 아예 안
            # 건드린다(scenario_queue.py). 그래서 백킹 shadow 가 reap 으로 사라진 SUBMITTED 마커(261520:
            # 플랜 arm→leg1 마커→가격 이탈로 미체결→플랜 reap→shadow 부재)는 **영구 좀비**로 큐에 남아
            # 화면 "진입 후"에 미체결로 뜬다. 구 코드는 이 정리를 **부팅 시 1회**(main reconcile_pending)만
            # 했다 = per-pass 갭. 여기서 매 패스 부팅과 **동일 프리미티브**로 재대조한다:
            #   · real=shadow_book.open_symbols(실 반사실 포지션) → handoff 대상(위에서 이미 evict).
            #   · submitted=pending+plan(발주/계획 살아있음) → **void 안 함**(체결/거절 미발명·계약 유지).
            #     방금 arm-fire 된 정상 SUBMITTED 는 plan 에 살아있어 이 집합으로 보호된다(false-void 0).
            #   · 셋 다 부재(백킹 소멸) → ``void_orphan_entry``(ABORTED·재발주 쿨다운) = 좀비 원천 제거.
            # alert=None: per-pass 는 조용히 정리(부팅 alert 폭탄 방지 — void 되면 큐에서 빠져 재발 0).
            entry_ledger.reconcile_pending(
                frozenset(shadow_book.open_symbols()),
                submitted_symbols=frozenset(
                    shadow_book.pending_symbols() + shadow_book.plan_symbols()
                ),
                now=_now_s,
                alert=None,
            )
    # LLM 비교 arm은 같은 candidates/evals/snapshots/시각을 소비하되 운영 큐 fire/handoff와 알림에는
    # 절대 참여하지 않는다. 각 book/gate가 자기 원장·claim·자본 한도를 소유하므로 한 arm의 자본 고갈이나
    # 재시작 상태가 다른 arm 및 운영 selected book을 차단할 수 없다.
    for comparison in comparison_books:
        try:
            _run_shadow_step(
                comparison.book,
                candidates,
                entry_evals,
                snapshots,
                _now_s,
                session_open=_shadow_session_open(obs, _now_s),
                manage_session_open=_shadow_manage_session_open(obs, _now_s),
                indicators=obs.indicators,
                news_monitor=obs.news_monitor,
                sector_rs_lookup=obs.sector_rs_lookup,
                interpretation_path=obs.interpretation_path,
                setup_evals=setup_evals,
                fire_gate=None,
                approval_gate=comparison.approval_gate,
                regime_state=kospi_manage_state,
                news_cache=_shared_news_cache,
                prune_news_monitor=False,
            )
        except Exception as exc:
            log.warning(
                "shadow_comparison_step_failed",
                extra={"arm": comparison.arm.value, "error": repr(exc)},
            )
    if comparison_books and obs.news_monitor is not None:
        all_books = ([shadow_book] if shadow_book is not None else []) + [
            comparison.book for comparison in comparison_books
        ]
        obs.news_monitor.prune({symbol for book in all_books for symbol in book.open_symbols()})
    return report


# ── KP-3d: 포트폴리오 목표·core 보유 심볼의 라이브 마크 ─────────────────────────────────
# ``marks.json`` 의 유일 writer 는 이 루프이고, 그 심볼 집합은 여태 **스캔이 본 것**(후보·워치·시나리오)
# 뿐이었다. 포폴 목표는 종목분석 화면에서 편입되므로 스캔 후보가 아닐 수 있고, 그러면 core 적립
# 집행기가 매일 ``no_live_mark`` 로 전멸한다(배선이 살아 있는데 아무 일도 일어나지 않는 상태 —
# 프로덕션 영구 무동작). 그래서 이 루프가 그 심볼들도 폴링해 마크맵에 싣는다.
#
# 폴 주기를 따로 두는 이유: 목표는 최대 25종목이고 패스는 초 단위라 매 패스 폴링은 read rate-limit 을
# 불필요하게 태운다. 60초 = 마크 신선도 임계(``MARK_STALE_AFTER_SECONDS`` 300s)의 1/5 이라 집행기가
# 보는 마크는 항상 신선하다. ``at`` 스탬프는 **실제 폴 시각**이므로 나이 판정이 정직하다(캐시를
# 매 패스 새 시각으로 갈아치우지 않는다).
_PORTFOLIO_MARK_POLL_SEC = 60.0
_portfolio_mark_cache: dict[str, tuple[float, dict[str, dict[str, object]]]] = {}


def clear_portfolio_mark_cache() -> None:
    """포폴 마크 폴 캐시 비우기(테스트가 폴 주기를 건너뛰고 재폴링할 때)."""
    _portfolio_mark_cache.clear()


def portfolio_marks(
    obs: ObserveRuntime,
    *,
    ledger_dir: Path,
    mode: str,
    now_iso: str,
    poll_sec: float = _PORTFOLIO_MARK_POLL_SEC,
) -> dict[str, dict[str, object]]:
    """포폴 목표 + core/satellite 보유 심볼의 라이브 마크(``{symbol: {price, at}}``). **never raises.**

    원장 판독(두 JSON 직독)이나 폴링이 실패하면 그 심볼만 빠지고 나머지로 진행한다 — 마크맵 write
    자체를 죽이면 표면 현재가가 통째로 사라진다(기존 fail-soft 규약 유지).
    """
    key = f"{ledger_dir}|{mode}"
    cached = _portfolio_mark_cache.get(key)
    elapsed = time.monotonic() - cached[0] if cached is not None else None
    if cached is not None and elapsed is not None and elapsed < poll_sec:
        return dict(cached[1])
    try:
        from stockbot.portfolio.core_rebalance import held_and_target_symbols

        symbols = held_and_target_symbols(mode=mode, ledger_dir=ledger_dir)
    except Exception as exc:  # 원장 판독 실패 = 기존 집합으로 진행(사유는 남긴다)
        log.warning("portfolio_marks_symbols_failed", extra={"error": repr(exc)[:160]})
        return dict(cached[1]) if cached is not None else {}
    out: dict[str, dict[str, object]] = {}
    for symbol in symbols:
        try:
            snap = obs.feed.get_snapshot(symbol)
        except Exception as exc:  # 심볼 독립 fail-soft(한 종목 장애가 나머지를 막지 않는다)
            log.debug(
                "portfolio_mark_poll_failed", extra={"symbol": symbol, "error": repr(exc)[:120]}
            )
            continue
        price = getattr(snap, "price", None) if snap is not None else None
        if (
            isinstance(price, (int, float))
            and not isinstance(price, bool)
            and math.isfinite(float(price))
            and float(price) > 0.0
        ):
            out[symbol] = {"price": float(price), "at": now_iso}
    _portfolio_mark_cache[key] = (time.monotonic(), out)
    if len(_portfolio_mark_cache) > 4:  # tmp 디렉토리가 쌓여도 무한 성장 없음
        for stale in [k for k in _portfolio_mark_cache if k != key][:-1]:
            _portfolio_mark_cache.pop(stale, None)
    return dict(out)


def _kr_calendar_not_closed(obs: ObserveRuntime, now: datetime) -> bool:
    """거래일 캘린더가 '휴장 확정(False)'이 아닌가. 미주입/모름(None)/조회 예외 = 열림으로 fail-soft
    (order_loop holiday_closed=False 동형 — 관찰을 죽이지 않음). 시각 창 판정은 호출자 몫."""
    if obs.trading_calendar is None:
        return True
    try:
        return (
            obs.trading_calendar.is_open_day(market_trading_date("KR", now).replace("-", ""))
            is not False
        )
    except (
        Exception
    ) as exc:  # 캘린더 조회 실패 = 휴장 미확정 → 열림(fail-soft·time gate 는 이미 통과)
        log.warning("shadow_calendar_check_failed", extra={"error": repr(exc)})
        return True


def _shadow_session_open(obs: ObserveRuntime, now: datetime) -> bool:
    """2.6-① shadow entry/fill 게이트 = order_loop 의 session_open 미러: KR 연속세션(09:00-15:20 KST·평일) ∧
    거래일 캘린더 비휴장. 캘린더 미주입/조회불가(None)면 time-only(fail-soft)."""
    return is_kr_continuous_session(now) and _kr_calendar_not_closed(obs, now)


def _shadow_manage_session_open(obs: ObserveRuntime, now: datetime) -> bool:
    """SH-10 관리·청산 게이트: 거래소에 체결(print)이 존재할 수 있는 창(거래일 09:00-15:40 KST) ∧
    거래일 캘린더 비휴장. 진입 게이트(_shadow_session_open)의 상위집합 — 이 게이트가 닫히면 진입
    게이트도 반드시 닫혀 있어, _run_shadow_step 조기 반환이 진입 의미론을 바꾸지 않는다."""
    return is_kr_manage_session(now) and _kr_calendar_not_closed(obs, now)


def _drain_operator_exits(
    control_requests: Path, shadow_book: ShadowBook, obs: ObserveRuntime, now: datetime
) -> None:
    """운영자 manual_exit 마커 드레인(세션 창 안에서만 호출 — SH-10). 집행가 = **집행 시점의 신선
    관측가**: 드레인이 패스 폴링 루프보다 앞이라 last_seen 폴백은 직전 세션 종가일 수 있다(장외에
    쌓인 마커를 재개장 첫 패스가 금요일가로 체결 = 갭 무시 — 적대검수 S2). 수동 청산은 드물어 심볼당
    quote 1콜이 예산에 무의미. 폴 실패 = None → consider_operator_exit 의 last_seen 폴백(정직 로그·
    가격 전무면 leg 스킵 = 날조 금지 계약 그대로)."""

    def _handle_control(payload: dict, *, _now: datetime = now) -> None:
        # _now 기본값 바인딩 = B023(루프 변수 늦은 바인딩) 차단 — 이 패스의 시각으로 고정.
        if payload.get("action") != "manual_exit":
            log.warning(
                "control_request_unknown_action", extra={"action": str(payload.get("action"))}
            )
            return
        sym = str(payload.get("symbol") or "").strip()
        if not sym:
            return
        snap = None
        try:
            snap = obs.feed.get_snapshot(sym)
        except Exception as exc:  # 폴 실패 = 폴백 경로(fail-soft) — 드레인 자체는 죽지 않는다
            log.warning(
                "operator_exit_fresh_poll_failed", extra={"symbol": sym, "error": repr(exc)[:120]}
            )
        shadow_book.consider_operator_exit(
            sym,
            now=_now,
            reason_note=str(payload.get("reason") or ""),
            snapshot=snap,
        )

    consume_requests(control_requests, _handle_control)


def _symbol_of_key(key: str) -> str:
    """③-b: book 복합키(symbol|strategy_id)에서 bare symbol 을 추출(snapshot/rvol/DART 조회 축·feed 는
    종목 단위). split_position_key 재사용(단일 소스·이원화 0)."""
    return split_position_key(key)[0]


# ③-b 복수 setup 순회 = strategy_spec 승격 함수(observe/live 공통 SSOT). 기존 호출·테스트 경로 보존을
# 위해 여기서 module-level alias 로 재노출(byte-identical·재구현 아님).
_eligible_setup_playbooks = eligible_setup_playbooks


def _run_shadow_step(
    shadow_book: ShadowBook,
    candidates: Sequence[CandidateItem],
    entry_evals: dict[str, EntryEvalRow],
    snapshots: dict[str, PriceSnapshot | None],
    now: datetime,
    *,
    session_open: bool = True,
    manage_session_open: bool = True,
    indicators: IndicatorFeed | None = None,
    news_monitor: NewsDisclosureMonitor | None = None,
    sector_rs_lookup: SectorRsLookup | None = None,
    interpretation_path: Path | None = None,
    setup_evals: dict[str, list[tuple[str, EntryEvalRow]]] | None = None,
    fire_gate: Callable[[str, str | None, str], bool] | None = None,
    approval_gate: ShadowEntryApprovalGate | None = None,
    regime_state: str | None = None,
    news_cache: dict[str, DisclosureAssessment | None] | None = None,
    prune_news_monitor: bool = True,
) -> None:
    """One counterfactual-shadow tick: manage held shadow positions, then open new would_trigger ones.

    Order mirrors order_loop (PROTECT-before-ENTRY): manage/exit existing positions first, then entries
    — so a position that fully exits this pass can be re-opened the same pass if it re-triggers. Entry
    gate = ``would_trigger ∧ ¬invalidated`` (faithful mirror of order_loop's invalidation veto: observe
    records would_trigger WITHOUT the invalidation veto, so a candidate can be would_trigger ∧ invalidated
    = the INVALIDATED label = order_loop would NOT enter). Only symbols with a finite price this pass are
    acted on (a poll gap holds — manage resumes next priced pass).

    ``session_open`` (2.6-① faithful mirror of order_loop's entry gate ``allowed AND session_open``,
    order_loop.py:835): NEW market activity (entries/arms + a resting-limit FILL) only happens during the
    KR continuous session on a non-holiday — outside that, order_loop places/fills nothing, so neither
    does the shadow (else it fabricates closing-auction/holiday trades the real account would never take).

    ``manage_session_open`` (SH-10, 2026-08-03 자정 오청산 수리): 관리·청산·stale-reap 을 포함한 이
    step 전체는 거래소에 체결이 존재할 수 있는 창(거래일 09:00-15:40 KST)에서만 돈다. 구 doctrine
    ("보호 경로는 session 무관")은 완전히 닫힌 장에는 성립하지 않는다 — 닫힌 장의 관측가는 직전
    세션 종가의 동결값이라 보호할 새 사실 자체가 없고, 그 위에서 관리판정이 돌면 ①달력 자정마다
    유령 거래일이 bars_held 에 가산되고(439960·332570 자정 TIME_STOP 실사고) ②실계좌가 절대 못 하는
    합성 체결이 만들어진다. 세션 내에서는 종전과 동일하게 보호 경로를 시각으로 게이트하지 않는다."""
    # SH-10 S2: 창 상태를 book 에 통지 — 닫힘→열림 전이에서 blind 에피소드 재앵커(주말 벽시계
    # 경과가 세션-blind 로 오독돼 재개장 첫 패스에 stale-flatten 을 날조하는 것 차단).
    shadow_book.note_manage_window(manage_session_open, now)
    if not manage_session_open:
        return

    # Per-symbol isolation (flow/10/plan/03 §5.4 contract): each symbol's lifecycle call is wrapped so a
    # single poisoned record (clock-skew submitted_at, malformed restore) can NEVER abort the whole shadow
    # step — without it one bad symbol silently disables ALL new shadow entries every pass (and survives
    # restart). The outer observe_once try/except remains a second layer (deep-review MAJOR).
    def _guard(symbol: str, fn: Callable[[], object]) -> None:
        try:
            fn()
        except (
            Exception
        ) as exc:  # 한 종목 결함이 나머지 종목/단계를 막지 않게(관찰 보호·honest 로그)
            log.warning("shadow_symbol_failed", extra={"symbol": symbol, "error": repr(exc)})

    # 0.5) S0D M-8 레벨 이탈 종가확정: 마감 윈도우(15:20+) 이후 보유의 구조(structure_lo) 이탈을
    #    종가 근사(윈도우 관측가)로 최종 판정 → 전량 청산 + 대기주문 reap — anticipatory(장중 지속이탈)와
    #    병행(먼저 잡으면 무대상). book-level 시각 sweep(윈도우 미도래면 무비용 return).
    _guard("__close_confirm__", lambda: shadow_book.consider_close_confirm_break(now, snapshots))
    # 0.7) D3 사다리(진행 중 plan)의 leg 체결·앞당김·reap — R4-a-3(R3-f1): manage **前**에 처리한다.
    #    live 순서 충실: resting BUY LIMIT 은 하락 경로에서 스톱보다 먼저 체결된다(모든 leg trigger>plan_stop
    #    불변식). 한 틱 full gap-through(leg1 체결 후 leg2·plan_stop 밴드 관통) 시 이 순서가 leg2 를 먼저
    #    체결(FILL 저널)시키고 gap-through 로 진입한 포지션의 stop-out 은 아래 manage 가 **같은 패스**에서
    #    기록(q1+q2 총손실 ≤1R). 역순(manage 먼저)이면 leg2 fill 前 stop-out·plan reap → leg2 몫 손실
    #    과소([[feedback-shadow-faithful-to-live-20260629]]). consider_plan 내부 fill→reap 순서(R3)는 불변.
    #    plan 심볼은 후보 아닐 수 있어 force-poll(fresh price) — pending 과 동형. raw_rvol = 앞당김 게이트.
    # ③-b resolver 다중화: 관리/청산/reap 루프는 bare symbol resolver(첫 매치)가 아니라 **복합키 전부**를
    # 돈다(공존 setup 각각 독립 관리·V-3 숙제 해소 — 첫 매치만 잡으면 나머지 setup 관리 누락 = 스톱 불발).
    # 스냅샷/rvol 은 bare symbol(_symbol_of)로 조회(feed 는 종목 단위·같은 종목 setup 은 같은 가격 공유).
    # W1-C2 F2: 사다리 pre-touch 셋업 무효화 게이트 입력 — 이번 패스 candidates 의 (symbol,
    # strategy_id) **복합키**→후보 뷰(setup_candidate_map — order_tick 과 파생 SSOT 공유). plan key 가
    # 곧 복합키라 공존 setup 이 각자 자기 후보로만 판정된다(symbol first-wins 오주입 차단·grok/codex
    # S2). 키 미존재(스캔 드랍/전략 불일치) → candidate None = 게이트 skip(fail-open·기존 거동).
    _plan_cand_by_key = setup_candidate_map(candidates)

    def _tick_plan(key: str, snap: PriceSnapshot | None) -> None:
        sym = _symbol_of_key(key)
        rvol = (
            indicators.get_rvol(sym, today_volume=snap.volume)
            if (indicators is not None and snap is not None and snap.has_finite_price())
            else None
        )
        shadow_book.consider_plan_key(
            key,
            snap,
            rvol,
            now=now,
            session_open=session_open,
            candidate=_plan_cand_by_key.get(key),
        )

    for key in shadow_book.plan_keys():
        _guard(key, partial(_tick_plan, key, snapshots.get(_symbol_of_key(key))))
    # 1) manage/exit (protect first) — plan_keys/position_keys 는 순회 시작 시 스냅한 list(dict) 라 이번 패스
    #    중 청산 pop 이 순회를 깨지 않는다(consider_*_key 가 pop 후 재조회는 get→None no-op).
    #    Priced → manage(stop/exit). Blind(가격결손) → consider_stale(2.6-② stale-protection). 둘 다
    #    관리 창(거래일 09:00-15:40) 안에서만 돈다(SH-10 — 이 함수 최상단 manage_session_open 조기
    #    반환. 세션 **내**에서는 시각 게이트 없음 = 보호 경로 불변식 유지).
    # ③-b F-1(v3-safety MAJOR 수정): news_monitor.check 는 **심볼당 stateful interval-gate**(_last_attempt)
    # 라 같은 틱에 setup(key)별로 재호출하면 첫 호출이 앵커를 갱신해 2번째 호출부터 elapsed=0 < interval →
    # None(no_data) — 공존 setup 이 악재 종목을 계속 보유한다(첫 순회 setup 만 청산·최대 다음 interval 까지
    # 생존). → **관측 패스당 심볼당 정확 1회** 폴하고 결과를 캐시해, 그 심볼의 모든 공존 key 가 같은 틱에
    # 동일 assessment 를 소비한다. interval-gate 의미론(심볼 단위 폴 간격)은 monitor 가 그대로 보존 —
    # 폴 횟수 = 심볼당 패스당 최대 1회(③-b 이전 종목당-1-포지션과 동일·추가 API 콜 0).
    _news_cache = news_cache if news_cache is not None else {}
    # 슬라이스 C: 보유 심볼 → 이번 패스 candidate(뉴스 velocity vote/age 직독용). reversed = 첫
    # (상위 rank) 후보 승(심볼당 1·order_tick 동형). 만료 후보는 observe_once 가 이미 드롭.
    _cand_by_symbol: dict[str, CandidateItem] = {_c.symbol: _c for _c in reversed(list(candidates))}

    def _check_news_once(sym: str) -> DisclosureAssessment | None:
        """이 관측 패스에서 sym 의 DART assessment 를 1회만 폴(이후 캐시 반환 — None 결과도 캐시)."""
        if sym not in _news_cache:
            _news_cache[sym] = news_monitor.check(sym, now)  # type: ignore[union-attr]  # caller 가 non-None 게이트
        return _news_cache[sym]

    def _manage_then_anticipatory(key: str, snap: PriceSnapshot) -> None:
        sym = _symbol_of_key(key)
        # exit-forecast 축(rvol/rsi)을 manage 前 산출해 decider 에 주입. rvol 은 원래 anticipatory 用으로만
        # manage 後 계산했으나(같은 get_rvol 1콜) 순서만 앞당김 = 추가 API 0. rsi = _Baseline piggyback
        # (get_rvol 이 이미 build 한 same baseline·추가 fetch 0). regime_state 는 pass-level(closure 캡처·
        # KOSPI 폴백·board 라우팅은 v2). None 가능.
        # safety-auditor F1: 라이브(_manage_position)는 forecast OFF 시 feed 접근을 enabled 게이트 뒤로
        # 두지만(보호 SELL latency), shadow 는 게이트하지 않는다 — counterfactual 이라 보호경로 latency 가
        # 무의미하고, rvol 은 아래 anticipatory 가 어차피 매틱 계산하며 rsi 는 그 baseline free piggyback.
        rvol = (
            indicators.get_rvol(sym, today_volume=snap.volume) if indicators is not None else None
        )
        rsi = indicators.get_rsi(sym) if indicators is not None else None
        # P-RS: 완료 일봉 piggyback → 패턴 재판정 스냅샷(추가 KIS 0). bars 없거나 feed 무면 None=inert.
        _pat_snap = None
        if indicators is not None and hasattr(indicators, "get_completed_bars"):
            _bars = indicators.get_completed_bars(sym)
            if _bars:
                from stockbot.position.pattern_reeval import reeval_patterns

                _pat_snap = reeval_patterns(_bars)
        # P-RS-day-b: 분봉 스윙 저(TTL 캐시·fail-soft). 미구현 feed → None.
        # A5: 진입 경로(W3-T4a)와 **같은 seam** 을 관리 경로에도 건다. 확정 결손(FETCH_FAILED·
        # SERIES_TRUNCATED)이면 값을 버린다 — 절단된 시리즈의 스윙 저는 진짜 저점보다 **높게** 나오고,
        # 구조 트레일은 raise-only 라 그 값이 스톱을 실제 구조 위로 조기 상향시킨다(SL 하향은 원래
        # 불가하니 위험은 이 한 방향뿐). 값을 안 내면 구조 트레일만 이번 틱 미갱신 = 기존 스톱 유지.
        # MERGE_GAP·EMPTY_SERIES 는 기록 전용(과차단 금지·T5 계약 동일).
        _swing_lo = None
        if indicators is not None and hasattr(indicators, "get_intraday_swing_low"):
            _swing_lo = indicators.get_intraday_swing_low(sym)
            if _swing_lo is not None and intraday_bars_degraded(indicators, sym):
                log.warning(
                    "manage_live_swing_low_withheld_bars_degraded",
                    extra={"symbol": sym, "source": "shadow"},
                )
                _swing_lo = None
        # A2: DART 호재 severity 를 forecast catalyst 로 주입. _check_news_once 패스-캐시라 아래 M-6
        # news_invalidation(1309)과 **동일 assessment**·추가 DART 콜 0(monitor 는 심볼당 interval-gate).
        # 폴 순서상 manage 前 캐시를 채워도 폴 횟수 불변(캐시 hit) — 이 심볼은 지금 관리 중인 보유분이라
        # 폴 자격 이미 충족. news_monitor None(분석키 부재) → None(무기여·byte-inert).
        _cat_sev = (
            positive_catalyst_severity(_check_news_once(sym)) if news_monitor is not None else None
        )
        # 슬라이스 A: 섹터 상대 RS margin-tiebreaker(day-cached lookup·추가 콜 0). shadow 는 broker/OSM
        # 가 없어 working SELL/BUY 개념이 없다(즉시 관측가 체결) → order_loop 의 has_ws/has_wb 스킵과
        # 무관하게 항상 주입 = live 파리티(둘 다 "관리 중 심볼에 섹터 bias 주입"). lookup None → None(inert).
        _sec_str = (
            normalize_sector_strength(sector_rs_lookup.get_sector_rs(sym))
            if sector_rs_lookup is not None
            else None
        )
        # 슬라이스 C: 뉴스 velocity raw 사실 — 보유 심볼의 candidate(이번 패스 기운반) 직독(추가 콜 0).
        # 후보 부재(만료 드롭·비스캔 보유) = False/None = 무기여. 신선도·매핑·DART join 은 decider.
        _vel_cand = _cand_by_symbol.get(sym)
        _vel_surge = _vel_cand is not None and TAG_NEWS_VELOCITY in _vel_cand.engine_votes
        _vel_age = _vel_cand.key_levels.catalyst_age_sec if _vel_cand is not None else None
        # D-1: LLM 해석 severity(보유 심볼·mtime 캐시 파일 조회 — decider 매핑 x max·OR=max).
        _interp_sev = (
            load_severity_map(interpretation_path).get(sym)
            if interpretation_path is not None
            else None
        )
        # R5: 이벤트일(주요 미 지표 발표 임박) OR 합류 — order caller 동형(demote-only).
        _interp_caution = (
            (
                load_add_caution(interpretation_path)
                or load_us_event_soon(interpretation_path.parent)
                # KR-EC: 보유 심볼 실적 발표 임박(패턴 추정) = 같은 불타기 보류 OR(demote-only·부재 False).
                or load_kr_earnings_soon(interpretation_path.parent, sym)
            )
            if interpretation_path is not None
            else False
        )
        shadow_book.consider_manage_key(
            key,
            snap,
            now=now,
            rvol=rvol,
            rsi=rsi,
            regime_state=regime_state,
            pattern_snapshot=_pat_snap,
            live_swing_low=_swing_lo,
            positive_catalyst_severity=_cat_sev,
            sector_strength=_sec_str,
            news_velocity_surge=_vel_surge,
            news_catalyst_age_sec=_vel_age,
            interpretation_catalyst_severity=_interp_sev,
            interpretation_add_caution=_interp_caution,
        )
        # S0D-D1: manage(stop_hit) 후 이 포지션이 여전히 살아있으면 선제 손절 판정(band: stop<price<structure_lo).
        # key not in positions 면 청산됨 → no-op.
        shadow_book.consider_anticipatory_key(key, snap, rvol, now=now)
        # S0D M-6: 스톱/선제손절이 안 건드린 보유분에 악재 공시 즉시청산 판정. monitor 가 심볼당
        # NEWS_CHECK_INTERVAL_SEC 간격으로만 DART 폴(미도래/실패 → None = no_data, 발화 없음·fail-soft).
        # has_symbol 게이트: 이 포지션이 위 manage/anticipatory 로 청산됐고 같은 종목 잔여 setup 도 없으면
        # DART 폴 자체를 skip(불필요 폴 방지·prior 거동 동형). assessment 는 패스-레벨 캐시(_check_news_once)
        # 경유 — 같은 종목 공존 setup 전부가 같은 틱에 **동일 판정**을 소비(F-1: key별 직접 check 호출은
        # interval-gate 가 2번째부터 None 을 줘 공존 setup 청산 누락).
        if news_monitor is not None and shadow_book.has_symbol(sym):
            shadow_book.consider_news_invalidation_key(key, snap, _check_news_once(sym), now=now)

    for key in shadow_book.position_keys():
        snap = snapshots.get(_symbol_of_key(key))
        if snap is not None and snap.has_finite_price():
            _guard(key, partial(_manage_then_anticipatory, key, snap))
        else:
            _guard(key, partial(shadow_book.consider_stale_key, key, now=now))
            # M-6: 공시 체크는 시세와 무관(blind 틱에도 폴 가능). 발동해도 청산 집행은 priced 필요 —
            # verdict 는 news_exit_pending(durable)으로 유지돼 다음 priced 패스가 flush. stale-flatten
            # 이 이 패스에 청산했으면(positions 에서 빠짐) has_symbol 게이트로 폴 skip(prior 거동 동형).
            # F-1: 여기도 패스-레벨 캐시 경유(공존 blind setup 전부 동일 assessment).
            if news_monitor is not None and shadow_book.has_symbol(_symbol_of_key(key)):
                # named def (not lambda default) so `_check_news_once` stays LAZY — evaluated
                # inside `_guard`'s try, not at this call site — preserving per-symbol isolation
                # (a poisoned DART poll for one key must not escape `_guard`'s except).
                def _stale_news_check(key: str = key) -> None:
                    shadow_book.consider_news_invalidation_key(
                        key, None, _check_news_once(_symbol_of_key(key)), now=now
                    )

                _guard(key, _stale_news_check)
    # M-6: 보유 이탈 심볼의 폴 앵커 정리(장기 세션 메모리 누수 방지·bare symbol 집합).
    if news_monitor is not None and prune_news_monitor:
        news_monitor.prune(set(shadow_book.open_symbols()))

    # 2) pending resting-limit fills/reaps (order_loop resting-LIMIT mirror) — evaluate BEFORE new arms so
    #    a pullback that fills this pass frees no slot for a new arm mid-pass (committed count is stable).
    #    Always call (even on a None/gap snapshot): the stale-timeout reap is price-INDEPENDENT, so a
    #    perpetually-unpriceable pending (delisting mid-life) still gets reaped instead of leaking a slot.
    #    S0D X-4: raw_rvol(라이브 producer) 전달 — VOLUME_GONE reap 게이트. ③-b: pending_keys 복합키 순회.
    def _tick_pending(key: str, snap: PriceSnapshot | None) -> None:
        sym = _symbol_of_key(key)
        rvol = (
            indicators.get_rvol(sym, today_volume=snap.volume)
            if (indicators is not None and snap is not None and snap.has_finite_price())
            else None
        )
        shadow_book.consider_pending_key(key, snap, rvol, now=now, session_open=session_open)

    for key in shadow_book.pending_keys():
        _guard(key, partial(_tick_pending, key, snapshots.get(_symbol_of_key(key))))
    # 3) entries/arms on would_trigger (and not invalidated — order_loop veto mirror). Session-gated: no
    #    new market activity outside the continuous session / on a holiday (order_loop entry gate mirror).
    #    D3: eligible 눌림(S03d/S03s zone 유효) 후보는 2-leg 사다리 우선(consider_plan_entry True → 단일
    #    경로 skip). 그 외 IMMEDIATE → observed price; PULLBACK_LIMIT → resting limit at the anchor.
    # ③-b 복수 setup 공존: 후보당 primary + 2차 setup(setup_evals)을 각각 독립 게이트/진입/각인한다. 순서는
    #    setup_evals 가 PLAYBOOK_ORDER canonical(불변식 ① 결정론)로 빌드됨. 각 setup 은 자기 EntryEvalRow·
    #    자기 setup_playbook 으로 라우팅(shadow book 이 (symbol, strategy) 복합키로 공존 등록·종목 cap 유계).
    _setup_evals = setup_evals or {}
    for candidate in candidates if session_open else ():
        sym = candidate.symbol
        snap = snapshots.get(sym)
        if snap is None or not snap.has_finite_price():
            continue
        _eligible = _eligible_setup_playbooks(candidate)
        _primary_pb = select_primary_playbook(
            _eligible or candidate.allowed_playbooks, style=candidate.style
        )
        # primary setup(entry_evals) + 2차 setup(setup_evals) — 각 (playbook, ev) 를 독립 라우팅.
        _setups: list[tuple[str | None, EntryEvalRow]] = []
        _pev = entry_evals.get(sym)
        if _pev is not None:
            _setups.append((_primary_pb, _pev))
        _setups.extend((pb, sev) for pb, sev in _setup_evals.get(sym, ()))
        for setup_pb, ev in _setups:
            # M-5: breakout-family chase-강등 QUEUE 후보(would_trigger=False)도 리테스트 사다리 경로로 라우팅.
            # would_trigger 후보(즉시진입/눌림)는 기존대로. 두 경로 다 invalidated veto 는 동일 적용(order_loop
            # 미러 — 무효화된 후보는 진입/사다리 어느 쪽도 금지). 각 setup 독립 판정(2차 setup 만 거부돼도
            # primary 는 무영향·역도 성립).
            if ev.invalidated or not (ev.would_trigger or ev.breakout_retest_queue):
                continue
            _guard(
                sym,
                partial(
                    _shadow_enter_or_plan,
                    shadow_book,
                    candidate,
                    snap,
                    ev,
                    now,
                    setup_playbook=setup_pb,
                    fire_gate=fire_gate,
                    approval_gate=approval_gate,
                ),
            )


_LADDER_PLAYBOOKS = ("SWING_PULLBACK_BUY",)


def _shadow_enter_or_plan(
    shadow_book: ShadowBook,
    candidate: CandidateItem,
    snap: PriceSnapshot,
    ev: EntryEvalRow,
    now: datetime,
    *,
    setup_playbook: str | None = None,
    fire_gate: Callable[[str, str | None, str], bool] | None = None,
    approval_gate: ShadowEntryApprovalGate | None = None,
) -> None:
    """D3/M-5: 사다리 우선 → 안 되면 단일 진입 폴백. 세 경로(콜사이트가 IMPL_SPEC 분기표를 강제):
      ① 눌림(_LADDER_PLAYBOOKS·zone 유효) → 2-leg 눌림 사다리(consider_plan_entry). 생성되면 단일 skip.
      ② M-5 breakout chase-강등 QUEUE(ev.breakout_retest_queue) → 2-leg 리테스트 사다리
         (consider_breakout_retest_plan). 생성되면 단일 skip. **생성 실패해도 단일 진입은 안 함** —
         chase-강등 후보를 관측가(=chase 가격)에 즉시진입시키는 것은 X-2 취지에 정면 위배(리테스트 대기가
         유일 진입로). 사다리 미생성 = 이번 틱 진입 없음(다음 틱 재평가·zone/자금 생기면 그때 생성).
      ③ 그 외(would_trigger IMMEDIATE/PULLBACK) → 기존 단일 consider_entry(불변).

    ``setup_playbook`` (③-b): 이 진입이 어느 setup(playbook)인가 — shadow book 이 복합키 축(strategy_id)으로
    쓴다. None(primary·구 caller)이면 shadow book 이 sleeve-aware primary 로 해석(byte-identical). 2차 setup
    은 그 특정 playbook 을 전달(공존 등록).

    ``fire_gate`` (S5-4 entry ledger): **shadow 는 fire-after-fill**. 반사실 진입/사다리/리테스트 계획
    *성공 후*에만 큐 fire 마커를 커밋한다. live order_loop 은 발주 전 fire-after-save 를 유지(브로커
    이중발주 방지). None=게이트 없음(기존 테스트 byte-identical). False=원장 커밋 실패(경고만 —
    포지션/플랜은 이미 book 에 있음·재시작 생존).

    이전(fire-before) residual: STOP_TOO_WIDE/min_rr/사이징 거절 후에도 ENTERED 마커만 남아 매 부팅
    orphan CRITICAL 이 났다(2026-07-15 실측 6건·전부 swing stop 11~30% > max_stop 8%)."""
    _eligible = _eligible_setup_playbooks(candidate)
    _route_pb = setup_playbook or select_primary_playbook(
        _eligible or candidate.allowed_playbooks, style=candidate.style
    )
    if _route_pb is None:
        return
    projected = project_candidate_for_playbook(candidate, _route_pb)
    if projected is None:
        log.warning(
            "shadow_scenario_projection_rejected",
            extra={"symbol": candidate.symbol, "playbook": _route_pb},
        )
        return
    candidate = projected
    setup_playbook = _route_pb
    # 이 setup 의 전략 spec — 아래 strategy_id 스탬프 축(_dry_run_entry 의 _primary_pb 와 동일 SSOT).
    _route_spec = resolve_strategy(_route_pb) if _route_pb else None
    conviction = (
        {
            "grade": ev.conviction_grade,
            "score": ev.conviction_score,
            "risk_multiplier": ev.conviction_mult,
            "inputs": ev.conviction_inputs,
            # STR-14 최종배수 8축 분해(+raw/final) — 진입 원장 provenance 로 각인(측정 소비).
            **(ev.context_mults or {}),
        }
        if ev.conviction_grade is not None
        else None
    )

    reservation = None
    if approval_gate is not None:
        try:
            identity = shadow_identity_for_candidate(candidate, _route_pb)
            reservation = approval_gate.reserve(identity, now=now)
        except Exception as exc:
            log.warning(
                "shadow_approval_identity_failed",
                extra={"symbol": candidate.symbol, "playbook": _route_pb, "error": str(exc)[:200]},
            )
            return
        if reservation is None:
            log.info(
                "shadow_entry_not_approved",
                extra={"symbol": candidate.symbol, "playbook": _route_pb},
            )
            return
        if getattr(reservation, "already_committed", False):
            # Manifest membership is a one-shot scenario authorization. Returning a committed claim is
            # useful for restart dedup when the book still contains the setup, but must never authorize a
            # second trade after that setup closed while the source candidate/manifest is still visible.
            log.info(
                "shadow_entry_already_committed",
                extra={"symbol": candidate.symbol, "playbook": _route_pb},
            )
            return
    approval_lineage = (
        getattr(reservation, "selection_lineage", None) if reservation is not None else None
    )

    def _commit_fire_after_fill() -> None:
        """포지션/플랜 성립 후 큐 마커 커밋. 실패해도 book 은 유지(고아 마커 반대 방향)."""
        if fire_gate is None:
            return
        if not fire_gate(candidate.symbol, _route_pb, LEG1):
            log.warning(
                "shadow_fire_after_fill_not_committed",
                extra={"symbol": candidate.symbol, "playbook": _route_pb},
            )

    established = False
    # L1-3: 결정 시점 유동성 분모 계보(ev.entry_meta 에 observe 가 스탬프) → 진입 provenance 로
    # 승계. ShadowBook 이 사이징 결과(participation_pct·capped_by)를 같은 구획에 덧쓴다.
    _liquidity_meta = (ev.entry_meta or {}).get("liquidity")
    if not isinstance(_liquidity_meta, dict):
        _liquidity_meta = None
    try:
        if str(_route_pb) in _LADDER_PLAYBOOKS:
            established = shadow_book.consider_plan_entry(
                candidate,
                snap,
                now=now,
                atr=ev.atr,
                conviction=conviction,
                setup_playbook=setup_playbook,
                regime_state=ev.regime_state_used,
                approval_lineage=approval_lineage,
                # 참여율 상한 분모(order_loop 사다리와 같은 산출) — 사다리 총 수량 clip.
                avg_daily_turnover_krw=ev.avg_daily_turnover_krw,
                liquidity_meta=_liquidity_meta,  # L1-3: 분모 계보 스탬프
            )
        if not established:
            if ev.breakout_retest_queue and ev.breakout_trigger is not None:
                established = shadow_book.consider_breakout_retest_plan(
                    candidate,
                    snap,
                    now=now,
                    atr=ev.atr,
                    breakout_trigger=ev.breakout_trigger,
                    conviction=conviction,
                    setup_playbook=setup_playbook,
                    regime_state=ev.regime_state_used,
                    approval_lineage=approval_lineage,
                    # 참여율 상한 분모(눌림 사다리와 동일 축).
                    avg_daily_turnover_krw=ev.avg_daily_turnover_krw,
                    liquidity_meta=_liquidity_meta,  # L1-3: 분모 계보 스탬프
                )
            else:
                # entry_meta values are `object` statically (dict[str, object]); "loose_entry"
                # is always a dict when present (observe/order_loop producer contract) — narrow
                # for the .get() reads below (no isinstance check existed before this either).
                _loose_meta = cast(
                    "dict[str, object]", (ev.entry_meta or {}).get("loose_entry") or {}
                )
                if bool(_loose_meta.get("loose")):
                    # STR-4 코호트 키 파리티: live 는 이 경로를 ``EntryDecision.reason =
                    # starter_tranche:{grade}`` 로 라벨한다(entry_decider). shadow 는 같은 사건에
                    # 라벨이 없어 두 레인의 스타터 코호트를 같은 키로 셀 수 없었다 — 원장(entry_meta)
                    # 에 같은 문자열을 각인한다(판정 무영향·관측 스탬프).
                    _starter_meta = {
                        **(ev.entry_meta or {}),
                        "entry_reason": (
                            f"starter_tranche:{ev.conviction_grade}"
                            if ev.conviction_grade is not None else "starter_tranche"
                        ),
                    }
                    established = shadow_book.consider_loose_plan_entry(
                        candidate,
                        snap,
                        now=now,
                        tranche_fraction=float(
                            cast(
                                "float | str",
                                _loose_meta.get("tranche_fraction", 1.0),
                            )
                        ),
                        atr=ev.atr,
                        avg_daily_turnover_krw=ev.avg_daily_turnover_krw,
                        risk_multiplier=(
                            ev.conviction_mult if ev.conviction_mult is not None else 1.0
                        ),
                        conviction=conviction,
                        structure_stop=ev.structure_stop,
                        setup_playbook=setup_playbook,
                        regime_state=ev.regime_state_used,
                        entry_meta=_starter_meta,
                        approval_lineage=approval_lineage,
                        liquidity_meta=_liquidity_meta,  # L1-3: 분모 계보 스탬프
                    )
                    if not established:
                        _original_raw = _loose_meta.get("original_trigger_intent")
                        _original_limit = _loose_meta.get("original_limit_price")
                        if (
                            _original_raw == TriggerIntent.PULLBACK_LIMIT.value
                            and isinstance(_original_limit, (int, float))
                            and math.isfinite(float(_original_limit))
                            and float(_original_limit) > 0
                        ):
                            established = shadow_book.consider_entry(
                                candidate,
                                snap,
                                would_trigger=True,
                                now=now,
                                intent=TriggerIntent.PULLBACK_LIMIT,
                                limit_price=float(_original_limit),
                                atr=ev.atr,
                                avg_daily_turnover_krw=ev.avg_daily_turnover_krw,
                                support_floor=ev.support_floor,
                                structure_stop=ev.structure_stop,
                                risk_multiplier=(
                                    ev.conviction_mult if ev.conviction_mult is not None else 1.0
                                ),
                                conviction=conviction,
                                setup_playbook=setup_playbook,
                                regime_state=ev.regime_state_used,
                                approval_lineage=approval_lineage,
                                liquidity_meta=_liquidity_meta,  # L1-3
                            )
                else:
                    established = shadow_book.consider_entry(
                        candidate,
                        snap,
                        would_trigger=True,
                        now=now,
                        intent=TriggerIntent(ev.trigger_intent),
                        limit_price=ev.limit_price,
                        atr=ev.atr,
                        avg_daily_turnover_krw=ev.avg_daily_turnover_krw,
                        support_floor=ev.support_floor,
                        structure_stop=ev.structure_stop,
                        risk_multiplier=(
                            ev.conviction_mult if ev.conviction_mult is not None else 1.0
                        ),
                        conviction=conviction,
                        setup_playbook=setup_playbook,
                        regime_state=ev.regime_state_used,
                        approval_lineage=approval_lineage,
                        liquidity_meta=_liquidity_meta,  # L1-3
                    )
        if established:
            _commit_fire_after_fill()
    finally:
        if approval_gate is not None and reservation is not None:
            # A lifecycle method may persist the book and then raise from a later journal/sidecar
            # write.  Never release the symbol claim when the exact setup is already visible in the
            # book; that would let a sibling scenario create a second exposure after a partial error.
            if _route_spec is not None:
                established = established or shadow_book.has_setup(
                    candidate.symbol, _route_spec.strategy_id
                )
            approval_gate.finalize(reservation, established=established)


def _dry_run_entry(
    obs: ObserveRuntime,
    candidate: CandidateItem,
    snapshot: PriceSnapshot,
    gate_allowed: bool,
    *,
    scheduler: ObserveScheduler | None = None,
    now_mono: float | None = None,
    kospi_regime_state: str | None = None,
    kosdaq_regime_state: str | None = None,
    kospi_realized_vol_pct: float | None = None,
    cumulative_drawdown_pct: float | None = None,
    now: datetime | None = None,
    primary_override: str | None = None,
    record_side_effects: bool = True,
    scenario_state_fn: Callable[[str, str | None], ScenarioState | None] | None = None,
) -> EntryEvalRow:
    """Evaluate the activation + watcher precursors for one candidate on a live snapshot.

    D0-S4: raw_rvol comes from the live indicator feed (``obs.indicators``) — the SAME producer the
    order loop uses (KisIndicatorFeed in paper) — so observe's would_trigger now MATCHES what the order
    loop would do (rvol_confirm can actually be met). DK-18 S3: activation·invalidation 은 둘 다 RAW
    Optional 을 받는다 — 생산자 부재/개장 전(거래량 0)은 ``RvolBand.UNKNOWN`` → soft 로 정직 표기되고,
    0.0 으로 강등돼 WEAK 로 오판되지 않는다. Still no sizing/order (read-only). The
    watcher intent IS live and meaningful (real price vs the candidate's key levels).

    AC-4: also derives the adaptive-poll proximity[0,1] + tier from the SAME watcher verdict, and (when
    a scheduler + now_mono are supplied) records them so the scheduler re-schedules this candidate's
    next poll. Pure/read-only — proximity/tier set HOW OFTEN we snapshot, never IF/WHAT to trade.

    ``primary_override`` (F2 ③-b shadow 복수 setup): 지정 시 watcher/structure_stop/context/disabled 를 이
    특정 setup(playbook)으로 평가한다(2차 setup의 별도 verdict). None(기본)=primary 경로(report 축·byte-identical).
    ``record_side_effects`` (③-b): 2차 setup 평가는 VI tracker observe·scheduler.record 를 **재기록하지 않는다**
    (primary 패스가 이미 tick 당 1회 기록 — 이중 기록 방지). primary 패스만 True(기본).
    """
    _eligible = _eligible_setup_playbooks(candidate)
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
        # A modern projection is already a one-playbook candidate whose scalar scenario fields
        # belong to this exact setup.  Let Watcher's scenario-first path consume that contract;
        # passing an override here would deliberately bypass it and fall back to the flat level map.
        # Legacy candidates have no match-set, so an explicitly requested secondary setup keeps the
        # old override behavior while the ordinary primary path remains ``None``/byte-identical.
        if candidate.scenario_match_set is not None:
            primary_override = None
    primary_type = candidate.candidate_types[0] if candidate.candidate_types else ""
    # rvol from the live feed (mirror order_loop): ONE get_rvol call. The snapshot's volume is passed
    # so no extra inquire-price (the daily-bar baseline is day-cached). DK-18 S3: activation·
    # invalidation 이 **같은 RAW Optional** 을 소비한다(None/0 = 측정 불가 → UNKNOWN·SKIPPED).
    raw_rvol_opt = obs.indicators.get_rvol(candidate.symbol, today_volume=snapshot.volume)
    # Market regime is NOT a gate (2026-06-15): no kospi_* signal is injected into activation —
    # the KOSPI regime survives only as the cohort LABEL on the pass report (kospi_regime_state).
    activation = obs.activation.evaluate(
        ActivationContext(
            symbol=candidate.symbol,
            candidate_type=primary_type,
            activation_required=candidate.activation_required,
            # DK-18 S3: RAW Optional 그대로(0.0 강등 금지) — None/0 = 측정 불가이지 '약함'이 아니다.
            raw_rvol=raw_rvol_opt,
            signals=assemble_signals(candidate, snapshot),
            tier=classify_market_cap_tier(candidate.market_cap_krw),
        )
    )
    # S0D X-3 2부(flow/13 §5): VI 관측 기록 후 재개-hold 산출 — watcher(상방 VI chase 강등)와
    # entry_confirm(VI-resume 보류)이 같은 tracker/hold_sec 단일 소스 공유(order_loop parity). watcher
    # 前에 계산해 넘긴다(재-observe 금지·이중 기록 방지). ``_vi_cleared_recently`` = tracker raw(entry_confirm
    # 은 vi_active 를 먼저 보고 그 다음 이 값으로 HOLD_VI_RESUME 판정). watcher 의 ``vi_recent`` 는 **재개
    # 창 한정**(vi_active True 는 제외) — VI 발동 中엔 entry_confirm 이 이미 전 틱 보류하므로 watcher 강등이
    # 기록 intent 를 QUEUE 로 덮을 필요 없음(IMMEDIATE 기록 보존). 재개 후 창에서만 상방 chase 강등.
    _now = now or utc_now()
    # ③-b: VI 관측 기록은 tick 당 1회(primary 패스만) — 2차 setup 재평가가 같은 tick 을 이중 기록하면
    # tracker 상태가 오염된다. 2차 패스(record_side_effects=False)는 이미 기록된 상태를 읽기만.
    if record_side_effects:
        obs.vi_tracker.observe(candidate.symbol, snapshot.vi_active, _now)
    _vi_cleared_recently = obs.vi_tracker.cleared_recently(
        candidate.symbol, _now, obs.entry_confirm_params.vi_resume_hold_sec
    )
    _vi_recent = _vi_cleared_recently and snapshot.vi_active is not True
    # S0D X-5: ``now`` = 위 VI tracker 와 같은 틱 시각(_now) — watcher 점심 소프트 억제
    # (breakout-family IMMEDIATE→QUEUE)가 order_loop 과 동일 시각 소스(parity).
    # ③-b: primary_override 지정 시 이 특정 setup 으로 archetype/trigger 해석(2차 setup verdict).
    # D-3: 아침 섹터 프라이밍(약세 힌트 섹터 ∧ 개장 첫 창) — 순수 헬퍼(양 루프 단일 소스).
    _sector_caution = compute_morning_sector_caution(
        candidate.symbol,
        now=_now,
        enabled=obs.watcher_params.morning_sector_caution_enabled,
        caution_sectors=load_caution_sectors(obs.interpretation_path),
        sector_rs_lookup=obs.sector_rs_lookup,
    )
    watch = obs.watcher.evaluate(
        candidate,
        snapshot,
        vi_recent=_vi_recent,
        now=_now,
        primary_override=primary_override,
        sector_caution=_sector_caution,
    )
    # 슬라이스 2-d 무효화: order_loop과 동일 코드(evaluate_candidate_invalidation)로 후보 thesis 무효 여부를
    # tri-state 평가해 EntryEvalRow에 기록 + _observe_decision이 INVALIDATED 라벨로 표면화한다. raw_rvol_opt
    # (RAW Optional·None=생산자 없음 — order_loop과 동일하게 rvol_collapse veto 입력. 0.0-normalised 값을
    # 넘기면 "생산자 없음"을 "거래량 붕괴"로 오독 F2 → RAW Optional 전달).
    # W2-8: 기준선 소유자 = 이 패스가 평가 중인 셋업(``_setup_playbook``) — order_loop 과 같은 축.
    inval = evaluate_candidate_invalidation(
        candidate,
        snapshot,
        raw_rvol=raw_rvol_opt,
        setup_playbook=_setup_playbook,
        trigger_ref=watch.trigger_ref,
    )
    # P2(flow/13 S00): graded conviction — order_loop 과 같은 순수 함수·같은 입력(단일 소스 parity).
    # 진입가 = order_loop entry_px 결정과 동형(PULLBACK_LIMIT=tick-내림 앵커·그 외=관측가).
    if (
        watch.intent is TriggerIntent.PULLBACK_LIMIT
        and watch.limit_price is not None
        and watch.limit_price > 0
    ):
        _grade_px = float(round_to_kr_tick(watch.limit_price, "down"))
    else:
        _grade_px = snapshot.price
    conviction = grade_entry(
        candidate,
        entry_price=_grade_px,
        trigger_level=watch.trigger_ref,
        rvol_band=activation.rvol_band,
        params=obs.conviction_params,
    )
    # C1b(owner 승인 2026-07-12·flow_V2/entry/plan.md): conviction intent 게이트 — 강등-only. B/C 의
    # IMMEDIATE(시장가 추격)를 QUEUE(리테스트 대기)로 강등 → 아래 _breakout_retest_queue 가 기존 리테스트
    # 사다리(계획 지정가 leg) 경로로 라우팅(지정가/사다리 진입은 등급 무관 허용). order_loop 과 같은 순수
    # 함수(단일 소스 parity). triggering 은 게이트 **후** 산출(강등 반영 — QUEUE ∉ triggering).
    _pre_gate_watch = watch
    watch = demote_immediate_for_conviction(watch, conviction.grade)
    _intent_demoted_by = "conviction" if watch is not _pre_gate_watch else None
    if _intent_demoted_by is not None:
        log.info(
            "c1b_conviction_intent_demote",
            extra={
                "symbol": candidate.symbol,
                "grade": conviction.grade,
                "score": conviction.score,
                "demoted_to": watch.intent.value,
                "queue_limit": watch.limit_price,
            },
        )
    # C1c(리테스트 좌표·stop_source)·W1-C1(emission 강등)이 공유하는 primary playbook 키. 시나리오 큐
    # side_map 이 (symbol, primary_playbook) 로 키잉되므로 state_for 조회 키와 일치해야 한다(hoist =
    # 아래 _structure_stop 재사용·중복 select 제거). ③-b: primary_override 지정 시 그 setup 축.
    _primary_pb = (
        primary_override
        if primary_override is not None
        else select_primary_playbook(candidate.allowed_playbooks, style=candidate.style)
    )
    # W1-C1(flow_V2/entry/plan.md §W1-C1): C1c 리테스트 래치 상태를 emission 강등 게이트로 승격
    # (order_loop parity — 같은 순수 helper·같은 순서). conviction 강등 후(IMMEDIATE 잔존분만 대상):
    # SWINGxBREAKOUT ∧ breakout-family(SA-1) 후보가 큐에 매핑됐고 리테스트 확증(TRIGGERED) 전이며 강한
    # 돌파(breakout_strength_ok)도 아니면 IMMEDIATE→QUEUE 강등 → 아래 _breakout_retest_queue 가 리테스트
    # 사다리로 라우팅해 **사다리 성립 시 조건부 보존**(geometry 불가·비정렬 클래스[EVENT_DRIVEN 등]는
    # candidate_is_breakout 정렬로 강등 제외 — 보상 없는 발화 순손실 차단). scenario_state_fn None(미배선)
    # = 무접촉(byte-identical). strength 임계 = entry_confirm_params(order_loop 과 단일 소스). triggering 은
    # 강등 **후** 산출(QUEUE ∉ triggering).
    _scn_state = (
        scenario_state_fn(candidate.symbol, _primary_pb) if scenario_state_fn is not None else None
    )
    # L1-1: 재교정 원장 갱신을 따라가는 임계(mtime 캐시 · 아래 발화 확인과 **같은 인스턴스**).
    _confirm_params = current_entry_confirm_params(obs)
    _strength_ok = breakout_strength_ok(
        raw_rvol_opt,
        snapshot,
        rvol_strong=_confirm_params.retest_bypass_rvol,
        turnover_strong=_confirm_params.retest_bypass_turnover_krw,
    )
    _pre_retest_watch = watch
    watch = demote_immediate_for_retest(
        watch,
        _scn_state,
        _strength_ok,
        style=candidate.style,
        is_breakout_family=candidate_is_breakout(candidate),  # SA-1: 사다리 라우팅 집합과 정렬
    )
    if watch is not _pre_retest_watch:
        _intent_demoted_by = "retest_pending"  # C1c 리테스트 대기 강등 provenance(측정 무결)
    # 최종 WATCH 드롭 지점: live와 같은 helper·입력·순서(Conviction→C1b→C1c→loose).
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
                if watch.trigger_ref is not None
                else snapshot.price,
            )
        ),
        band_pct_by_archetype=band_pct_map(obs.watcher_params),
        params=obs.loose_entry_params,
    )
    # Typed handle onto the same dict stored in _entry_meta["loose_entry"] (identity preserved)
    # so the in-place updates below don't need to subscript through `object`-typed dict values.
    _loose_entry_meta: dict[str, object] = _loose_decision.to_meta()
    _entry_meta: dict[str, object] = {"loose_entry": _loose_entry_meta}
    # L1-2/L1-3(2026-09-07): 참여율 상한의 분모와 그 **조정기준 계보**를 결정 시점에 한 번 산출해
    # ①사이징(ShadowBook) ②진입 스탬프(ENTRY_SNAPSHOT feature_snapshot.entry_meta.liquidity)가
    # 같은 값을 쓴다. 사이징 결과(participation_pct·capped_by)는 ShadowBook 이 이 자리에 덧쓴다.
    _adv = _shadow_avg_turnover(
        obs.indicators, candidate.symbol, obs.official_turnover_lookup
    )
    _entry_meta["liquidity"] = {
        "avg_daily_turnover_krw": _adv.value_krw,
        "adv_basis": _adv.basis,
        "adv_official_days": _adv.official_days,
        "adv_proxy_days": _adv.proxy_days,
    }
    if _loose_decision.loose:
        # Preserve the exact watcher route that loose promoted.  Shadow may be unable to assemble
        # the multi-leg plan after sizing/tick rounding; in that case it must restore only this
        # pre-existing fillable route, never invent a new intent.
        _loose_entry_meta["original_trigger_intent"] = _pre_loose_watch.intent.value
        _loose_entry_meta["original_limit_price"] = _pre_loose_watch.limit_price
    triggering = watch.intent in TRIGGERING_INTENTS
    # STR-6 라이브 축 판정(`decide_scenario_verdict` 의 프로덕션 소비 지점): 큐 레코드의
    # ``ScenarioRecord.verdict`` 는 **영속된 상태**만 보는 property 라 "이번 틱에 논지가 깨졌나"를
    # 모른다 — 그 합성은 시세가 있는 여기서만 가능하다. 판정은 원장(ENTRY_SNAPSHOT.feature_snapshot.
    # entry_meta)에 각인만 하고 액션을 바꾸지 않는다(무효화 veto 는 기존 게이트가 이미 집행).
    _verdict, _verdict_reason = decide_scenario_verdict(
        inval,
        reached_zone=triggering,
        expired=candidate.expires_at is not None and is_expired(candidate.expires_at, _now),
        grade=conviction.grade,
    )
    _entry_meta["scenario_verdict"] = {
        "verdict": _verdict.value,
        "reason": _verdict_reason,
    }
    # S0D-D0: 구조 스톱 기준 레벨(전략 stop_source·order_loop parity — 같은 순수 함수·candidate).
    # ③-b: primary_override 지정 시 그 setup 의 전략으로 stop_source 해석(2차 setup 은 자기 전략 stop).
    # W2-5(2026-09-05): floor SSOT = ``resolve_plan_stop_floor``. 돌파 셋업은 stop_source 가
    # 트리거 레벨 그 자체라 구조가 ATR 배수로 소거되던 것을 베이스 저점으로 대체한다. 입력은 **계획
    # 좌표**(scenario_entry·atr_at_scan)여야 스캐너 표시 stop 과 실행 stop 이 같은 값이 된다(라이브
    # 체결가를 넘기면 같은 시나리오가 두 값을 갖는다 = W2 감사가 지목한 괴리 형상).
    # STR-6 parity: 계획(build_trade_plan)이 쓰는 함수와 **같은 함수·같은 zone 인자**여야 한다 —
    # watcher 가 운반한 존 하단(watch.support_floor)을 zone_floor 로 넘기지 않으면 계획은 '존 하단과
    # 선언 구조 중 깊은 쪽'을, 집행부는 선언 구조만 보게 되어 같은 시나리오가 두 stop/R/수량을 갖는다.
    _primary_spec = resolve_strategy(_primary_pb) if _primary_pb else None
    _structure_stop, _structure_stop_source = resolve_plan_stop_floor(
        _primary_spec,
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
                "symbol": candidate.symbol,
                "playbook": _primary_pb,
                "floor": _structure_stop,
                "source": _structure_stop_source,
            },
        )
    # STR-6 측정 2-arm 키(order_loop 과 **같은 키·같은 산출** — entry_meta 파리티).
    _entry_meta["stop_floor"] = {
        "source": _structure_stop_source,
        "floor": _structure_stop,
        "plan_source": candidate.scenario_stop_floor_source,
    }
    # 안 B(board별 레짐): 후보의 소속 보드로 kospi/kosdaq 레짐을 선택(순수 선택자·conviction 은 board 무지).
    # board=KOSDAQ AND kosdaq feed 값 존재 → kosdaq, 그 외(KOSPI·None·미상·kosdaq 미가용) → kospi 폴백
    # (byte-identical). 이 라우팅 값이 사이징이 실제 쓰는 레짐 축이자 측정 스탬프(regime_state_used).
    _regime_used = select_board_regime_state(
        candidate.board,
        kospi_state=kospi_regime_state,
        kosdaq_state=kosdaq_regime_state,
    )
    # STR-14 단일 최종배수 함수(order_loop parity — 같은 순수 함수·같은 입력 소스). 레짐은
    # board-routed 값 주입. RSI 과열 축·rr 축·dd 축은 order_loop 이 이미 소비하던 것을 shadow 에도
    # 맞춘다(구 shadow 는 셋 다 미전달 = 사이징 parity 갭 — 같은 baseline piggyback producer·추가 fetch 0).
    # market_band(§1)·loss_streak(§8)은 생산자 미배선 → None(중립·honest-absent).
    _size_mult, _size_mult_breakdown = final_size_multiplier(
        SizeMultInputs(
            grade_mult=conviction.risk_multiplier,
            archetype=_primary_spec.archetype if _primary_spec is not None else None,
            regime_state=_regime_used,
            realized_vol_annual_pct=kospi_realized_vol_pct,
            rsi_14=obs.indicators.get_rsi(candidate.symbol),
            rr_ratio=plan_rr_ratio(
                candidate.scenario_entry, candidate.scenario_stop, candidate.scenario_target
            ),
            cumulative_drawdown_pct=cumulative_drawdown_pct,
        ),
        params=obs.size_mult_params,
    )
    # P1(flow/13 S00): 격리 중 전략의 후보는 진입만 veto(would_trigger=False) — 평가/기록은 그대로
    # (측정 가시성 유지), 보유 관리/청산 무게이트. order_loop would_trigger 와 동일 conjunct(parity).
    # ③-b: primary_override 지정 시 그 특정 setup 의 전략이 격리 중인지 확인(2차 setup 은 자기 전략 축).
    if primary_override is not None:
        _ov_spec = resolve_strategy(primary_override)
        disabled_id = (
            _ov_spec.strategy_id
            if _ov_spec is not None and _ov_spec.strategy_id in obs.disabled_strategies
            else None
        )
    else:
        disabled_id = strategy_disabled(candidate.allowed_playbooks, obs.disabled_strategies,
                                        style=candidate.style)  # pin: 소스 문자열 핀(§9.5)
    if disabled_id is not None:
        log.debug(
            "entry_vetoed_strategy_disabled",
            extra={"symbol": candidate.symbol, "strategy_id": disabled_id},
        )
    # S0D X-A(flow/13 §5 X-1/X-3): 발화 틱 확인 게이트(order_loop parity — 같은 순수 함수·같은 tracker/params).
    # VI 관측/재개-hold 는 위 watcher 前에 이미 기록·산출(_vi_cleared_recently=tracker raw) — 같은 tracker
    # 단일 소스(재-observe 금지). held 면 이번 틱 발화 보류(would_trigger False).
    _confirm = evaluate_entry_confirm(
        candidate,
        snapshot,
        rvol=raw_rvol_opt,
        vi_cleared_recently=_vi_cleared_recently,
        params=_confirm_params,
    )
    # Adaptive cadence (observe-only): proximity to the entry zone + tier (hot/warm/cold) from the SAME
    # watcher verdict the activation used. Recorded (fetch_ok=True) so the scheduler re-prioritises.
    proximity = compute_proximity(watch, snapshot.price, obs.watcher_params)
    tier = classify_tier(proximity, watch.intent, activation.activated)
    # ③-b: 스케줄러 record 는 tick 당 1회(primary 패스만) — 2차 setup 재평가가 같은 tick 을 이중 기록하면
    # cadence 가 오염된다. primary 패스만 기록(record_side_effects True).
    if scheduler is not None and now_mono is not None and record_side_effects:
        scheduler.record(
            candidate.symbol,
            tier=tier,
            family=candidate_family(candidate),
            proximity=proximity,
            now=now_mono,
            fetch_ok=True,
        )
    # S0D M-5(breakout retest ladder): breakout-family 후보가 X-2 chase-강등으로 QUEUE 된 틱을 표면화.
    # 조건 = would_trigger 의 precursors(활성·게이트·미격리·미보류) ∧ intent==QUEUE ∧ **archetype==BREAKOUT**
    # ∧ breakout-family(X-A 파티션 SSOT) ∧ 유한 trigger_ref. would_trigger 자체는 False(QUEUE ∉ triggering)
    # 이나, 이 후보는 "돌파했지만 chase 라 즉시진입 금지 → 리테스트 대기"이므로 shadow 는 하방 사다리 경로로
    # 라우팅(E3 §2-3·§4-3). archetype 체크가 필수인 이유: PULLBACK 의 QUEUE(chase 존 대기)·RECLAIM 은 리테스트
    # 사다리 대상이 아님 — candidate_types 만 보면 breakout 타입을 겸한 눌림 QUEUE 가 오라우팅된다(latent).
    # 비 breakout·IMMEDIATE·PULLBACK 는 False → 기존 거동 무영향.
    _bo_trigger = _finite_pos_or_none(watch.trigger_ref)
    _breakout_retest_queue = (
        activation.activated
        and gate_allowed
        and disabled_id is None
        and not _confirm.held
        and watch.intent is TriggerIntent.QUEUE
        and watch.archetype is Archetype.BREAKOUT
        and candidate_is_breakout(candidate)
        and _bo_trigger is not None
    )
    return EntryEvalRow(
        symbol=candidate.symbol,
        activation_state=activation.state.value,
        activated=activation.activated,
        unmet=activation.unmet,
        trigger_intent=watch.intent.value,
        limit_price=watch.limit_price,
        gate_allowed=gate_allowed,
        would_trigger=(
            activation.activated
            and triggering
            and gate_allowed
            and disabled_id is None
            and not _confirm.held
        ),
        breakout_retest_queue=_breakout_retest_queue,
        breakout_trigger=_bo_trigger if _breakout_retest_queue else None,
        entry_confirm_hold=_confirm.outcome.value if _confirm.held else None,
        rvol_unavailable=_confirm.rvol_unavailable,  # B-5: X-1 RVOL transient-None fail-open 계측
        proximity=proximity,
        tier=tier.value,
        soft_unmet=activation.soft_unmet,
        conviction_grade=conviction.grade,
        conviction_score=conviction.score,
        conviction_mult=_size_mult,  # 사이징이 실제 쓰는 최종 배수(8축 체인·클램프 후)
        conviction_inputs=conviction.inputs,
        context_mults=_size_mult_breakdown,
        invalidated=inval.invalidated,
        invalidation_fired=inval.fired,
        invalidation_skipped=inval.skipped,
        # 2.6-④: ATR(order_loop sizer 와 동일 producer obs.indicators) + 지지 zone 하단(watcher). ShadowBook
        # (sizer 주입 시)이 scenario_stop 대신 order_loop 과 동일한 ATR sizer stop 도출 → cohort R 분모 일치.
        atr=obs.indicators.get_atr(candidate.symbol),
        # 참여율 상한 분모 — ATR 과 **같은 완료봉 baseline**(추가 조회 0). seam 없는 feed·바 부족은 NaN.
        # 값·계보는 위 _adv 단일 산출(entry_meta.liquidity 스탬프와 같은 숫자).
        avg_daily_turnover_krw=_adv.value_krw,
        support_floor=watch.support_floor,
        structure_stop=_structure_stop,  # S0D-D0: ShadowBook 이 구조 스톱 도출(order_loop parity)
        regime_state_used=_regime_used,  # 안 B: board-routed 레짐 측정축(단일 kospi 와 병기)
        intent_demoted_by=_intent_demoted_by,  # C1b: conviction 강등 provenance(측정 무결)
        entry_meta=_entry_meta,
    )


def _shadow_avg_turnover(
    indicators: object,
    symbol: str,
    official_lookup: Callable[[str, str], float] | None = None,
) -> AdvEstimate:
    """참여율 상한 분모(N일 평균 거래대금 + 계보) — 완료봉 seam 이 있는 feed 에서만. 없으면 NaN(정직).

    order_loop 의 같은 산출(``average_daily_turnover(get_completed_bars(...))``)과 **한 함수**를
    공유해 shadow/live 수량 clip 이 같은 값을 쓴다. NullIndicatorFeed 처럼 seam 이 없으면 NaN 이고
    사이저는 clip 을 적용하지 않는다(값을 지어내지 않는다). ``official_lookup`` 주어지면 각 세션
    값은 공식 체결대금 우선(L1-2 · 결손 세션만 종가x거래량 근사).
    """
    getter = getattr(indicators, "get_completed_bars", None)
    if not callable(getter):
        return AdvEstimate(math.nan, ADV_BASIS_UNAVAILABLE)
    return average_daily_turnover(
        getter(symbol) or (),
        official_lookup=(
            None if official_lookup is None else (lambda date: official_lookup(symbol, date))
        ),
    )


def _observe_spread_pct(snap: PriceSnapshot | None) -> float | None:
    """(ask - bid) / mid * 100 from a snapshot, or None when the book is absent/crossed."""
    if snap is None:
        return None
    bid, ask = snap.bid, snap.ask
    if bid is None or ask is None or not math.isfinite(bid) or not math.isfinite(ask):
        return None
    if ask < bid:
        return None  # crossed book = bad data, don't fabricate a spread
    mid = (bid + ask) / 2.0
    return (ask - bid) / mid * 100.0 if mid > 0 else None


def _observe_decision(ev: EntryEvalRow, gate_allowed: bool) -> str:
    """A human-readable judgment for one candidate this pass (read-only — NEVER an order).

    BLOCKED       — a hard gate (kill / blocked / external) refuses entry.
    INVALIDATED   — precursors aligned (would_trigger) BUT the thesis is invalidated (지지/돌파/vwap
                    이탈 등) → the order loop VETOES this entry (S2-d). Distinguishes vetoed from
                    watching so the panel honestly shows '준비됐지만 thesis 깨져 안 삼'.
    READY_ENTER   — every precursor aligned (activated ∧ fillable trigger ∧ gate open) AND not
                    invalidated; the order loop WOULD submit here. Observe does not.
    WATCH:<intent>— activated and the watcher is tracking a trigger/pullback level (목표진입가 관찰).
    OBSERVING     — not yet activated (precursors unmet); pure observation.
    """
    state = derive_runtime_candidate_state(
        gate_allowed=gate_allowed,
        would_trigger=ev.would_trigger,
        invalidated=ev.invalidated,
        activated=ev.activated,
    )
    # Map the canonical runtime_candidate_state → this panel's existing human strings, BYTE-IDENTICAL
    # to the prior inline logic (pinned by test_candidate_state). The reducer is now the single source
    # of the lifecycle state; this function is its presentation layer. (expired/RETIRED is never
    # passed here — observe drops expired candidates before eval — so it cannot change these strings.)
    if state is RuntimeCandidateState.BLOCKED:
        return "BLOCKED"
    if state is RuntimeCandidateState.INVALIDATED:
        return "INVALIDATED"
    if state is RuntimeCandidateState.ENTRY_ELIGIBLE:
        return "READY_ENTER"
    if state is RuntimeCandidateState.ARMED:
        return f"WATCH:{ev.trigger_intent}"
    return "OBSERVING"


def _empty_watchlist_note(
    generated_at: str, *, has_candidates: bool, load_failed: bool = False
) -> str:
    """A human reason WHY the live watchlist is empty, so the panel reads '정상 대기' vs '고장'.

    Distinguishes the operationally-different cases an empty panel would otherwise blur: outside the
    KR continuous session (장전/마감 후 — normal idle) vs in-session (장중 — needs a look). The
    ``has_candidates`` flag separates 'no candidates loaded at all' (no scan / all expired at boot)
    from 'candidates exist but none evaluated this pass' (transient price gaps).

    P1-5 (AC-7): ``load_failed`` (the candidate reload raised this pass → fail-soft []) overrides —
    an empty watchlist there is NOT '정상 0건' but a broken scan read, so the panel says '고장 의심'
    instead of falsely reassuring '정상 대기'."""
    if load_failed and not has_candidates:
        return (
            "⚠️ 후보 로드 실패(스캔 파일 읽기 오류) — 관찰 0건은 '정상 대기'가 아니라 고장 의심. "
            "스캔 파이프라인/디스크 상태 확인(observe는 진입 PAUSE·다음 정상 읽기에 자동 복구)."
        )
    try:
        in_session = is_kr_continuous_session(datetime.fromisoformat(generated_at))
    except (ValueError, TypeError):
        in_session = False
    if not has_candidates:
        if in_session:
            return (
                "장중인데 관찰 후보 0건 — 스캔 후보가 아직 없거나 전부 만료/거부됨(스캔 상태 확인). "
                "observe는 정상 가동 중(주문 0)."
            )
        return (
            "장중 아님(장전/마감 후) — 관찰 후보 대기. observe는 정상 가동 중이며 다음 장중"
            "(평일 09:00~15:20)에 유효 후보로 채워집니다."
        )
    # Candidates loaded but none produced a row this pass (e.g. transient unpriced snapshots).
    return "관찰 후보는 있으나 이번 패스에서 평가 0건 — 일시적 시세 공백일 수 있음(다음 패스 갱신)."


def build_observe_dashboard_state(
    report: ObserveReport,
    candidates: Sequence[CandidateItem],
    *,
    generated_at: str,
    age_by_symbol: Mapping[str, float] | None = None,
    load_failed: bool = False,
) -> DashboardState:
    """Project ONE read-only observe pass into the dashboard's DashboardState contract.

    Bridges the gap that left the dashboard's '트레이딩 루프 실시간' panel blank: observe_once
    already produces the per-candidate judgment (activation/watcher/gate), but it was only LOGGED.
    This maps it onto the existing WatchlistView so the live panel shows, per candidate: the
    activation state, a decision (READY_ENTER / WATCH / OBSERVING / BLOCKED), the unmet
    confirmations (왜 진입 안 되는지), and any hard gate blocks. No orders, no positions (observe is
    read-only — positions are the order loop's domain). Action 슬라이스(2026-06-15): sl/tp1/rr/목표진입은
    대시보드가 계산하지 않는다 — 스캐너가 후보에 박은 매매 시나리오(scenario_*)를 read-only 투영(빈칸=
    시나리오 산출 불가 honest, 원칙 D). ⚠️봇은 trailing 청산이라 '구조 기준' 참조(고정 TP 아님).
    """
    by_symbol = {c.symbol: c for c in candidates}
    watchlist: list[WatchlistView] = []
    for symbol, ev in report.entry_evals.items():
        gate = report.gate_decisions.get(symbol)
        gate_allowed = gate.allowed if gate is not None else True
        cand = by_symbol.get(symbol)
        snap = report.snapshots.get(symbol)
        # DASH-2 observation context: live price, the candidate's support level (예상 지지라인), and
        # the pullback target the watcher would fill at (목표진입가; None for a breakout/immediate
        # trigger). All honest blanks (None) when unavailable — never fabricated (principle D).
        current_price = snap.price if snap is not None and snap.has_finite_price() else None
        support = (
            cand.key_levels.support if cand is not None and cand.key_levels is not None else None
        )
        # Action 슬라이스(2026-06-15 대표님 "대시보드는 실제 매매 과정을 보여줘야"): 손절/익절/R:R/계획
        # 진입가는 대시보드가 계산하지 않는다 — 스캐너가 후보에 박은 매매 시나리오(scenario_*)를 read-only
        # 투영한다. 빈칸 = '시나리오 산출 불가'(honest, 진입 불가 아님). cand None → 전부 None.
        sl = cand.scenario_stop if cand is not None else None
        tp1 = cand.scenario_target if cand is not None else None
        rr = cand.scenario_rr if cand is not None else None
        # 목표진입가 = 스캐너 계획 진입가(scenario_entry, watcher와 동일 geometry); 부재 시 watcher 라이브
        # 풀백 목표(ev.limit_price)로 폴백. 돌파/리클레임/풀백 모든 후보에서 채워짐(빈칸 해소 핵심).
        planned_entry = cand.scenario_entry if cand is not None else None
        # D4: 정책축 스탬프 — primary playbook + strategy_id(미등록 playbook=None honest). 진입 게이트가
        # 쓰는 것과 동일 순수 함수(select_primary_playbook·resolve_strategy)로 표시 라벨을 유도(trade-inert).
        _pb = (
            select_primary_playbook(cand.allowed_playbooks, style=cand.style)
            if cand is not None
            else None
        )
        _spec = resolve_strategy(_pb) if _pb else None
        watchlist.append(
            WatchlistView(
                symbol=symbol,
                state=ev.activation_state,
                score=cand.context_score if cand is not None else 0.0,
                decision=_observe_decision(ev, gate_allowed),
                missing_confirmations=ev.unmet,
                hard_blocks=gate.reasons if (gate is not None and not gate.allowed) else (),
                sl=sl,
                tp1=tp1,
                rr=rr,  # DASH-3: 셋업 손절/익절/R:R(레벨 기준, triggering일 때 — honest blank)
                spread_pct=_observe_spread_pct(snap),
                # AC-4: seconds since this candidate's last fresh poll (None when not provided / uniform
                # polling = always fresh). Lets the panel flag a cached-stale row honestly.
                data_age_sec=age_by_symbol.get(symbol) if age_by_symbol is not None else None,
                current_price=current_price,
                support=support,
                # 계획 진입가(스캐너 시나리오) 우선, 없으면 watcher 라이브 풀백 목표.
                target_price=(planned_entry if planned_entry is not None else ev.limit_price),
                capture_price=cand.capture_price if cand is not None else None,
                capture_volume=cand.capture_volume if cand is not None else None,
                tier=ev.tier,  # AC-5: adaptive poll tier (hot/warm/cold), honest blank when absent
                # Engine-perspective lenses: which engine flagged this candidate + what to watch
                # carefully, from the curated engine_votes map. Trade-inert (display/measurement
                # only — never gates entry). Empty () when the candidate is absent or carries no
                # actionable vote (all diagnostics) — an honest blank, never fabricated.
                watch_lens=lens_labels(cand.engine_votes) if cand is not None else (),
                strategy_id=(_spec.strategy_id if _spec is not None else None),  # D4: 정책축
                playbook=_pb,
                entry_meta=ev.entry_meta,
                intent_demoted_by=ev.intent_demoted_by,
            )
        )
    # 2.6-⑥: kill state 는 report 의 권위값(observe_once 입력)을 직접 읽는다. 이전엔 gate_decisions reasons 를
    # 스캔(any())해 역산했는데 후보 0건이면 빈 dict → False → kill ON 인데 OFF 거짓표시(장전/마감후/전부만료/
    # 전부미가격 = 정확히 운영자가 kill 상태를 알아야 할 때)였다(deep-review MINOR).
    system = SystemStatus(
        loop_running=True,  # an observe pass IS running — unblanks the panel (template gate)
        kill_switch_active=report.kill_switch_active,
        kill_switch_reason=None,
        data_quality="ok" if report.auth_ok else "unknown",
        broker_connection="connected" if report.auth_ok else "disconnected",
        daily_pnl_krw=0.0,  # observe has no realized/MTM P&L (no positions)
        updated_at_utc=generated_at,
        kis_calls_per_min=report.kis_calls_in_window,  # P2-7: observe process's KIS load (last 60s)
    )
    # Explain an empty watchlist so the panel reads "정상 대기" vs "고장" (장중 아님 / 장중인데 0건 / …).
    note = (
        _empty_watchlist_note(
            generated_at, has_candidates=bool(candidates), load_failed=load_failed
        )
        if not watchlist
        else None
    )
    return DashboardState(
        schema_version=DASHBOARD_STATE_SCHEMA,
        generated_at_utc=generated_at,
        system=system,
        positions=(),  # read-only observe: no managed positions (order loop's domain)
        watchlist=tuple(watchlist),
        watchlist_note=note,
    )


# P1-5 (AC-7): consecutive failed candidate-reloads before escalating to a Telegram health alert.
# A single transient read self-heals (fail-soft [] + retry next pass), so one failure is NOT alerted;
# sustained failure (the broken-scan / unreadable-dir case) is. Conservative small default.
_RELOAD_FAILURE_ALERT_THRESHOLD = 3

# P1-6 (2026-06-13 라이브 실측): observe 패스의 KIS read 실패(일시 네트워크 ConnectError→KisApiError·
# 토큰 블립 KisAuthError·일시 파싱 BalanceParseError)가 read-only observe를 fail-loud 종료시켜 launchd
# 재기동 없이 그날 데이터를 잃던 갭. observe는 주문 0이라 패스를 건너뛰어도 보호청산을 놓치지 않으므로,
# transient는 그 패스만 skip+재시도(self-heal), 지속 실패(>= threshold 연속)만 Telegram 에스컬레이션.
_PASS_FAILURE_ALERT_THRESHOLD = 3

# 절전(off-session idle) 중 heartbeat 스탬프 슬라이스(초). 절전 tick(기본 120s)을 통째로 자면
# heartbeat 나이가 표면 liveness 임계(surface_export._HEARTBEAT_ALIVE_MAX_AGE_SEC = 90s)와 체커
# 임계(heartbeat_check 180s)를 넘겨 "봇 응답 없음" **오탐**이 난다. 그래서 절전 대기를 이 길이로
# 쪼개고 사이마다 heartbeat 만 찍는다 — KIS 콜·판정·파일 파싱은 여전히 0(진짜 절전).
# 활성 국면의 base tick(≈2s)은 이 값보다 짧아 슬라이스가 1회로 떨어진다(현행 sleep 호출 패턴 불변).
_IDLE_HEARTBEAT_SLICE_SEC = 30.0


def _sleep_between_passes(
    total_sec: float,
    *,
    sleep_fn: Callable[[float], None],
    heartbeat: Callable[[int, str], None] | None,
    tick: int,
    slice_sec: float | None,
) -> None:
    """패스 사이 대기. ``slice_sec`` 이 None(절전 미배선)이면 기존과 동일한 단일 ``sleep_fn`` 호출이고,
    주어지면 그 길이로 쪼개 슬라이스마다 heartbeat 를 찍는다(절전 tick 의 liveness 오탐 차단)."""
    remaining = float(total_sec)
    if slice_sec is None or remaining <= slice_sec:
        sleep_fn(remaining)
        return
    while remaining > 0.0:
        chunk = min(remaining, slice_sec)
        sleep_fn(chunk)
        remaining -= chunk
        if remaining > 0.0:
            safe_fire(heartbeat, tick, "running", logger=log)


def run_observe_loop(
    runtime: LiveRuntime,
    obs: ObserveRuntime,
    *,
    candidates: Sequence[CandidateItem] = (),
    kill_switch_active: Callable[[], bool] = lambda: False,
    entry_paused: Callable[[], bool] = lambda: False,  # B-2: 매 패스 재읽기(kill 동형)
    control_requests: Path
    | None = None,  # B-4: 운영자 조작 마커 디렉토리(manual_exit 드레인·미배선=None)
    watch_sweeper: WatchSweeper
    | None = None,  # 워치 스윕+승격(owner 2026-07-19·미배선=None=무접촉)
    protective_blocked: Callable[[], Iterable[str]] = tuple,
    bot_owned_symbols: Callable[[], Iterable[str]] = tuple,
    max_passes: int | None = None,
    interval_sec: float = 5.0,
    sleep_fn: Callable[[float], None] = time.sleep,
    dashboard_sink: Callable[[ObservePassView], None] | None = None,
    scheduler: ObserveScheduler | None = None,
    mono_fn: Callable[[], float] = time.monotonic,
    max_runtime_sec: float | None = None,
    candidate_reloader: Callable[[], Sequence[CandidateItem]] | None = None,
    now_fn: Callable[[], datetime] = utc_now,
    alert: Callable[[str], None] | None = None,
    reloader_failed: Callable[[], bool] | None = None,
    heartbeat: Callable[[int, str], None] | None = None,
    availability_sink: Callable[[ObserveReport, datetime], None] | None = None,
    shadow_book: ShadowBook | None = None,
    shadow_comparison_books: Sequence[ShadowComparisonRuntime] = (),
    notify_transition: Callable[[str], None] | None = None,
    entry_ledger: ScenarioQueueReloader
    | None = None,  # S5-4 큐 진입 원장(observe_once 로 전달·None=미배선)
    shadow_approval_gate: ShadowApprovalGate | None = None,
    us_side_source: UsSideSource | None = None,
    band_advance_enabled: bool = False,
    band_wait_enabled: bool = True,
    retest_latch_enabled: bool = True,
    retest_buffer_pct: float = 0.5,
    retest_tol_pct: float = 0.5,
    retest_hold_n: int = _RETEST_HOLD_N_DEFAULT,
    retest_wick_body_ratio: float = _RETEST_WICK_BODY_RATIO_DEFAULT,
    idle_plan_fn: Callable[[datetime], IdlePlan] | None = None,
    idle_tick_sec: float = DEFAULT_IDLE_TICK_SEC,
) -> list[ObserveReport]:
    """Drive ``observe_once`` repeatedly (read-only). ``max_passes=None`` runs until interrupted.

    The kill-switch / blocked / bot-owned inputs are CALLABLES re-read each pass so a kill
    switch flipped mid-run is observed on the next pass. Submits no orders on any pass.

    Scheduling (AC-4):
    - ``scheduler is None`` (default): UNIFORM — every candidate is polled every pass, ``interval_sec``
      between passes. Back-compat behaviour.
    - ``scheduler`` set: ADAPTIVE — ``interval_sec`` is the base tick (loop cadence granularity); each
      pass ``select_due`` picks a budget-bounded CANDIDATE subset (due/HOT-first; current holdings are
      force-polled by ``observe_once`` on top, never via the budget), and the ``_ShowAllCache`` lets the
      dashboard still show all OBSERVED candidates (cached + fresh) without flicker — a brand-new
      candidate not yet polled (budget) has no row until its first successful poll, then fills in.

    Candidate sourcing (AC-6): each pass sources its candidate set fresh —
    - ``candidate_reloader`` (when set, mirrors the order loop's C1a) is called every pass so an
      intraday rescan that re-enqueues the scenario queue is picked up live, instead of the loop being
      pinned to the boot snapshot for the whole session. With no reloader the static ``candidates`` is
      used (tests / one-shot). The reloader MUST be fail-soft (it is called unguarded each pass, as in
      the order loop) — the production ``ScenarioQueueReloader.current`` returns ``[]`` on a read
      error, which simply observes only holdings that pass and self-heals next pass.
    - expired candidates are dropped each pass (``expires_at`` past ``now_fn()``, mirrors the order
      loop's per-tick ``is_expired`` skip), so an expired scan is no longer polled / scheduled /
      dashboarded / accumulated into observation_history. (A record from earlier passes — when the
      candidate was still valid — correctly remains in the day's history; expiry only stops further
      accumulation.) ``now_fn`` is the wall clock (``expires_at`` is wall time), distinct from the
      scheduler's monotonic ``mono_fn``; injectable for deterministic tests. It governs the EXPIRY
      FILTER only — the dashboard / observation_history sink stamps its own ``utc_now`` for record
      timestamps and the trading-date day-file (in production both are ``utc_now``, so consistent; a
      test injecting ``now_fn`` determinizes which candidates are dropped, not the record timestamps).

    ``dashboard_sink`` (when set) receives an :class:`ObservePassView` each pass — main() wires it to
    write the merged show-all DashboardState (dashboard.json) and accumulate the FRESH pass into
    observation_history (injected so the loop stays I/O-free and testable).

    ``max_runtime_sec`` (when set) stops the loop once that many wall-clock seconds elapse (measured on
    ``mono_fn``), bounding a launchd run deterministically regardless of per-pass KIS latency — safer
    than ``max_passes`` whose wall-clock length swings with how long each poll batch takes.

    세션 인지 절전(owner 2026-08-01): ``idle_plan_fn`` 이 주입되면 **패스 사이 간격만** 국면에 따라
    바뀐다 — KR 세션 창이면 ``interval_sec`` 그대로, 닫혀 있으면 ``idle_tick_sec``(다음 세션 경계까지
    단축). 패스 자체의 로직(진입 게이트·리스크·kill/pause 재읽기·EXIT·관리 판정)은 **한 줄도 바뀌지
    않는다** — 시세가 고정된 장외에 같은 판정을 9초마다 반복하던 것을 주기로만 줄이는 것이라
    kill/pause/청산 마커 반응성은 절전 tick 안에서 그대로 보장된다. ``None`` = 현행 케이던스
    (byte-identical).
    """
    from stockbot.shared.legacy_retirement import require_legacy_authority
    require_legacy_authority()
    reports: list[ObserveReport] = []
    cache = _ShowAllCache()
    start_mono = mono_fn()
    n = 0
    consecutive_load_failures = (
        0  # P1-5 (AC-7): sustained candidate-reload-failure escalation counter
    )
    consecutive_pass_failures = (
        0  # P1-6: sustained observe-pass(KIS read)-failure escalation counter
    )
    idle_logger = IdleModeLogger("observe", log)  # 절전 진입/해제 1줄씩(매 tick 로깅 금지)
    # P1-6 (Codex LOW): 루프 ENTRY에서 liveness heartbeat 1회 — 첫 패스에서(per-pass stamp 전) 크래시해도
    # "running" stamp가 남아 stale→체커 경보로 검출(first-pass 사각 폐쇄). None heartbeat는 safe_fire no-op.
    safe_fire(heartbeat, 0, "running", logger=log)
    # F-6: pass-내 진행 심장 — 순차 KIS 폴이 pass 를 수십 초~수 분으로 늘려도 30s 간격 스탬프.
    _pulse = make_progress_pulse(heartbeat)
    while max_passes is None or n < max_passes:
        tick_mono = mono_fn()
        if max_runtime_sec is not None and (tick_mono - start_mono) >= max_runtime_sec:
            break
        # Source candidates FRESH each pass (AC-6): live reload (intraday rescans) + drop expired, so
        # the loop tracks the CURRENT tradeable set, never a frozen boot snapshot. Recomputing the
        # symbol set each pass also prunes a dropped candidate from the cache next pass (Codex MAJOR: a
        # one-time snapshot let a dropped candidate linger in the merged view with a default-open gate).
        source = candidate_reloader() if candidate_reloader is not None else candidates
        # P1-5 (AC-7): a failed candidate reload returns [] (fail-soft) — distinguish it from a
        # genuinely-empty scan so 6.5h of 0-count accumulation cannot masquerade as "정상 0건" (a
        # silent measurement-data loss). On SUSTAINED failure (>= threshold consecutive passes) alert
        # ONCE (episode-dedup via the == check, mirrors the order loop's transition-dedup) and flag
        # the dashboard note "고장 의심". A good read resets the counter (re-arms for a future episode).
        load_failed = reloader_failed() if reloader_failed is not None else False
        if load_failed:
            consecutive_load_failures += 1
            if consecutive_load_failures == _RELOAD_FAILURE_ALERT_THRESHOLD and alert is not None:
                alert(
                    f"관찰 후보 로드 {consecutive_load_failures}회 연속 실패 — 스캔 파이프라인/디스크 "
                    f"읽기 고장 의심(observe 0건 누적·진입 PAUSE). 측정 데이터 손실 위험 — 스캔 상태 확인."
                )
        else:
            consecutive_load_failures = 0
        wall_now = now_fn()
        # ── B-4 운영자 조작 마커 드레인(manual_exit) — 매 패스·fail-soft(consume_requests 는 절대
        #    raise 안 함·poison-loop 방지 best-effort-once). 집행 = shadow_book 반사실 청산
        #    (MANUAL_OVERRIDE — 알파 코호트 제외라 측정 무오염). 발주 경로 무접촉(shadow 전용·
        #    live order_loop 드레인은 별도 잔여 — 현재 라이브 잠김).
        # SH-10: 장외(주말·휴장·야간)에는 드레인 자체를 미룬다 — 마커를 소비하지 않고 남긴다
        # (표면에는 pending_control_requests 로 계속 보임). 장외 즉시 집행은 동결 가격 합성 체결 = 날조.
        if (
            control_requests is not None
            and shadow_book is not None
            and _shadow_manage_session_open(obs, wall_now)
        ):
            _drain_operator_exits(control_requests, shadow_book, obs, wall_now)
        active_candidates = tuple(
            c for c in source if c.expires_at is None or not is_expired(c.expires_at, wall_now)
        )
        candidate_symbols = [c.symbol for c in active_candidates]
        if scheduler is None:
            poll_symbols: list[str] | None = None
            now_mono: float | None = None
        else:
            now_mono = tick_mono
            scheduler.prune(
                candidate_symbols
            )  # held aren't scheduler entries (only candidates are)
            # held=() — the whole calls_per_tick budget goes to CANDIDATES. observe_once force-polls the
            # current holdings on top regardless, so feeding held into select_due would only steal
            # candidate slots (deep-review MAJOR: N external holdings could starve candidate polling).
            poll_symbols = scheduler.select_due(now_mono, candidate_symbols, held=())
        # P1-6: observe는 read-only(주문 0)이라 단일 패스의 KIS read 실패로 그날 전체를 죽일 이유가 없다
        # — fail-loud 계약은 '신뢰 못 할 데이터로 행동'을 막는 것인데 observe는 행동(주문/보호청산)을 하지
        # 않는다. transient(ConnectError→KisApiError·토큰 블립 KisAuthError·일시 BalanceParseError)는 그
        # 패스만 skip하고 다음 패스 재시도(self-heal), 지속 실패(>= threshold 연속)만 Telegram 에스컬레이션
        # (silent 데이터 손실 차단). **프로그래밍 버그(다른 예외)는 잡지 않고 전파**→크래시→heartbeat stale
        # →체커 경보로 진짜 결함을 표면화(fail-loud 계약은 코드결함에 대해 유지).
        try:
            report = observe_once(
                runtime,
                obs,
                candidates=active_candidates,
                kill_switch_active=kill_switch_active(),
                entry_paused=entry_paused(),
                protective_blocked=protective_blocked(),
                bot_owned_symbols=bot_owned_symbols(),
                poll_symbols=poll_symbols,
                watch_sweeper=watch_sweeper,  # 워치 스윕(1h 로테이션+승격 — None=무접촉)
                scheduler=scheduler,
                now_mono=now_mono,
                shadow_book=shadow_book,
                shadow_comparison_books=shadow_comparison_books,
                now=wall_now,
                notify_transition=notify_transition,  # R7-D1: shadow FILL/exit/전이 → [SHADOW] Telegram push
                entry_ledger=entry_ledger,  # S5-4 큐 진입 원장(fire-after-save·advance·handoff·None=미배선)
                shadow_approval_gate=shadow_approval_gate,
                us_side_source=us_side_source,   # STR-2: 단일 장부 US 항(미주입=KR_ONLY)
                band_advance_enabled=band_advance_enabled,
                band_wait_enabled=band_wait_enabled,
                retest_latch_enabled=retest_latch_enabled,
                retest_buffer_pct=retest_buffer_pct,
                retest_tol_pct=retest_tol_pct,
                retest_hold_n=retest_hold_n,
                retest_wick_body_ratio=retest_wick_body_ratio,
                progress=partial(_pulse, n),  # F-6: 진행 심장(틱번호 조기 바인딩)
            )
        except (KisApiError, KisAuthError, BalanceParseError) as exc:
            consecutive_pass_failures += 1
            log.warning(
                "observe_pass_failed",
                extra={
                    "error": type(exc).__name__,
                    "detail": str(exc)[:200],
                    "consecutive": consecutive_pass_failures,
                },
            )
            if consecutive_pass_failures == _PASS_FAILURE_ALERT_THRESHOLD and alert is not None:
                alert(
                    f"관찰 패스 {consecutive_pass_failures}회 연속 실패({type(exc).__name__}) — KIS read "
                    f"순단/인증/파싱 장애 의심(observe 데이터 누적 중단). 네트워크·장·KIS 상태 확인."
                )
        else:
            consecutive_pass_failures = 0
            if availability_sink is not None:
                safe_fire(availability_sink, report, now_fn(), logger=log)
            reports.append(report)
            if dashboard_sink is not None:
                # 감시 실효 후속(2026-07-20): 항상-폴된 시나리오 감시 심볼의 이번 패스 가격을 marks 로
                # 넘긴다(candidate view 밖이라 이 맵 없이는 표면 현재가가 영원히 blank).
                _scn_syms = (
                    set(entry_ledger.watching_symbols()) if entry_ledger is not None else set()
                )
                scenario_marks = {
                    sym: snap.price
                    for sym in _scn_syms
                    if (snap := report.snapshots.get(sym)) is not None and math.isfinite(snap.price)
                }
                if scheduler is None:
                    view = ObservePassView(
                        fresh=report,
                        merged=report,
                        age_by_symbol={},
                        candidates=active_candidates,
                        load_failed=load_failed,
                        scenario_marks=scenario_marks,
                    )
                else:
                    cache.update(report, now_mono)  # type: ignore[arg-type]  # now_mono is float here
                    cache.prune(candidate_symbols)
                    view = ObservePassView(
                        fresh=report,
                        merged=cache.merged_report(report, candidate_symbols),
                        age_by_symbol=cache.age_by_symbol(now_mono, candidate_symbols),  # type: ignore[arg-type]
                        candidates=active_candidates,
                        load_failed=load_failed,
                        scenario_marks=scenario_marks,
                    )
                dashboard_sink(view)
        n += 1
        # P1-2 liveness heartbeat: 패스 성공·실패 무관하게 stamp(루프는 살아있음 — transient 실패 패스가
        # hung으로 오인돼 거짓 경보 나지 않게). safe_fire라 heartbeat 예외도 패스를 죽이지 않는다.
        safe_fire(heartbeat, n, "running", logger=log)
        if max_passes is not None and n >= max_passes:
            break
        wait_sec = interval_sec
        if idle_plan_fn is not None:
            try:
                plan = idle_plan_fn(now_fn())
                wait_sec = plan.wait_seconds(active=interval_sec, idle=idle_tick_sec)
                idle_logger.observe(plan, tick_seconds=wait_sec)
            except Exception as exc:  # 절전 판정 실패가 관측 루프를 죽이면 본말전도 —
                # 활성 케이던스로 폴백(안전 방향: 더 자주 본다)하고 사유를 남긴다(조용한 폴백 금지).
                wait_sec = interval_sec
                log.warning("idle_plan_failed", extra={"error": repr(exc)})
        _sleep_between_passes(
            wait_sec,
            sleep_fn=sleep_fn,
            heartbeat=heartbeat,
            tick=n,
            # 절전 배선이 없으면 슬라이스도 없다(대기 호출 패턴 byte-identical).
            slice_sec=_IDLE_HEARTBEAT_SLICE_SEC if idle_plan_fn is not None else None,
        )
    # Clean exit (max_passes / max_runtime) — stamp "stopped" so the checker treats it as intentional
    # (a crash skips this, leaving "running" to go stale → alert). Never in a finally (would mask a crash).
    safe_fire(heartbeat, n, "stopped", logger=log)
    return reports


# ------------------------------- entrypoint -------------------------------


def make_band_transition_sink(
    base_dir: str | Path,
) -> Callable[[Sequence[BandTransitionRecord]], None]:
    """DK-18 S2-①: band 전이 관측 레코드를 append-only 원장에 쓰는 sink 를 만든다.

    ``base_dir`` = 이미 해소된 mode 파티션 log_dir(order=data/ledger/<mode>·shadow=counterfactual —
    entry_deny.jsonl 형제) 또는 리플레이 run 디렉토리. 파일명·일자 파티션 규약은
    ``band_transition_log_path`` + ``dated_partition_path``(record 의 at_utc 자기-라우팅) 단일 SSOT 다.

    **패스당 1 open**: 한 ``advance_band`` 패스의 전이는 전부 같은 ``at_utc`` = 같은 날짜 파티션이라
    경로별로 묶어 한 번만 연다. 레코드마다 ``append_dated_jsonl`` 을 부르면 호출당 mkdir+open+close 라
    실측 104건 = 137ms(Windows) 로 틱을 물어뜯는다 — 2026-09-03 프리마켓의 104건 일괄 ABORT 가 정확히
    그 규모다. 직렬화 정책(ensure_ascii=False·allow_nan=False)은 ``append_jsonl`` 과 동일하게 맞춘다
    (한 줄 = 완결 JSON object 라는 JSONL 계약 공유).

    fail-soft: 원장 write 실패·직렬화 불가 행은 warning 만 남기고 삼킨다(관측이 큐 전진·진입 평가를
    막지 않는다). 큐가 전이 0건이면 sink 자체가 호출되지 않아 무전이 틱의 I/O 는 0이다.
    """
    base_log = band_transition_log_path(base_dir)

    def _sink(rows: Sequence[BandTransitionRecord]) -> None:
        by_path: dict[Path, list[str]] = {}
        for row in rows:
            record = row.to_dict()
            try:
                line = json.dumps(record, ensure_ascii=False, allow_nan=False)
            except ValueError:  # 비유한 값이 새 필드로 들어온 경우 — 그 행만 버리고 나머지는 보존
                log.warning(
                    "band_transition_row_unserializable",
                    extra={"scenario_id": row.scenario_id, "symbol": row.symbol},
                )
                continue
            by_path.setdefault(dated_partition_path(base_log, row.at_utc), []).append(line)
        for path, lines in by_path.items():
            try:
                path.parent.mkdir(parents=True, exist_ok=True)
                with path.open("a", encoding="utf-8") as fh:
                    fh.writelines(f"{line}\n" for line in lines)
            except OSError:
                log.warning(
                    "band_transition_log_write_failed",
                    extra={"n": len(lines), "path": str(path)},
                    exc_info=True,
                )

    return _sink


def intraday_bar_integrity(indicators: object | None, symbol: str) -> IntradayBarIntegrity | None:
    """feed 의 **마지막 분봉 fetch** 무결성 레코드(``IntradayBarIntegrity``) 또는 None.

    seam 이 없는 feed(NullIndicatorFeed·구 stub)·조회 실패 = None = **판정 근거 없음**(기존 거동 유지·
    과차단 금지). 추가 KIS 콜 0 — 이미 끝난 fetch 를 설명하는 레코드를 읽을 뿐이다."""
    get_integrity = getattr(indicators, "get_intraday_bar_integrity", None)
    if indicators is None or get_integrity is None:
        return None
    try:
        return cast("IntradayBarIntegrity | None", get_integrity(symbol))
    except Exception:
        return None


def intraday_bars_degraded(indicators: object | None, symbol: str) -> bool:
    """분봉 버퍼가 **확정 결손**인가(FETCH_FAILED·SERIES_TRUNCATED = ``integrity.ok`` False).

    MERGE_GAP·EMPTY_SERIES 는 기록 전용이라 여기서 True 가 되지 않는다(W3-T4a·T5 계약 동일) — KR 세션
    내부 결번은 정상 종목에도 흔해 차단하면 과차단이다."""
    integ = intraday_bar_integrity(indicators, symbol)
    return integ is not None and not integ.ok


def retest_scalar_bar(
    symbol: str,
    *,
    mark_fn: Callable[[str], float | None],
    wait_ctx_fn: Callable[[str], object | None] | None,
) -> tuple[float, float] | None:
    """C1c 리테스트의 **세션 스칼라 근사 bar** ``(close, low)`` — M-8 close-window 미러.

    close≈mark, low≈day_low(세션 저). low 결측 = 0.0 → ``retest_confirmed`` 가 honest-False(날조 금지·
    ``_finite_pos`` 거부). close 를 못 구하면 None(전진 없음).

    ``advance``(실제 판정)와 ``retest_approx_would_confirm``(원장에 실을 반사실)이 **같은 함수**를 쓴다 —
    두 자리가 각자 근사를 재구현하면 원장의 ``would_trigger`` 가 실제 판정과 어긋난다."""
    close: float | None = None
    try:
        close = mark_fn(symbol)
    except Exception:
        close = None
    low: float | None = None
    if wait_ctx_fn is not None:
        try:
            ctx_raw = wait_ctx_fn(symbol)
        except Exception:
            ctx_raw = None
        if ctx_raw is not None:
            raw_lo = getattr(ctx_raw, "day_low", None)
            if raw_lo is not None:
                try:
                    low = float(raw_lo)
                except (TypeError, ValueError):
                    low = None
            if close is None:
                raw_mk = getattr(ctx_raw, "mark", None)
                if raw_mk is not None:
                    try:
                        close = float(raw_mk)
                    except (TypeError, ValueError):
                        close = None
    if close is None:
        return None
    return (float(close), float(low) if low is not None else 0.0)


class ScenarioQueueReloader:
    """Source the live candidate set from the SCENARIO QUEUE (S4-6c1 cutover — replaces the
    shared/candidates file boundary + ``CandidateReloader``).

    The trader/observe loop no longer reads candidate.v1 files. The scanner enqueues scenario
    records (each carrying an opaque ``candidate_view``) into ``data/state/scenario_queue.json``;
    ``current()`` rehydrates that queue and returns ``[record.to_candidate_view()]`` for every
    PRE-POSITION record (WATCH/APPROACH/TRIGGERED via ``records_watching`` — fired_legs empty) — the
    SAME ``CandidateItem`` the tick used to receive from a file, so entry evaluation is byte-faithful
    (게이트 약화 0). Only scenario-HOLDING candidates are in the queue
    (scenario-less candidates were honest-skipped at intake = 진입 대상 제외, MASTER §2-B), so the
    queue is the entry SSOT; the export file still lists all candidates for the dashboard/discord.

    Boot rehydrate (item 5): the FIRST ``current()`` loads active records off disk, so WATCH/APPROACH
    scenarios resume across a supervised restart (the cache-recovery role the old reloader had). The
    per-tick expiry drop (loop filter on ``candidate_view.expires_at``) is preserved because intake
    stamps the file expiry onto each embedded view. In-position (ENTERED_*) reconcile is a S5 concern
    routed through ``records_pending_reconcile`` (NOT this reloader) — so even once record_fire is
    wired, a crash-recovered ENTERED_* record is never re-fed here as a fresh entry candidate
    (F1 double-fire guard); the boot HALT/clamp of REAL positions is a separate, untouched path.

    Change detection mirrors the old reloader's mtime/size signature, now over the single
    ``scenario_queue.json`` (the scanner writes it atomically with a fresh mtime per enqueue). A
    read that raises (whole-file corrupt = :class:`ScenarioStoreError`) yields ``[]`` (entries PAUSE,
    fail-SAFE) and flags ``last_load_failed`` WITHOUT consuming the signature, so the next poll
    retries and self-heals; per-record corruption is isolated (evicted) inside the store, not raised.
    """

    def __init__(
        self,
        settings: Settings,
        *,
        store: ScenarioQueueStore | None = None,
        records_fn: Callable[[], list[ScenarioRecord]] | None = None,
        watchlist_store: WatchlistCurationStore | None = None,
        cohort_gate: Callable[[str, str | None, str | None, datetime], bool] | None = None,
        band_transition_sink: Callable[[Sequence[BandTransitionRecord]], None] | None = None,
    ) -> None:
        self._store = store or ScenarioQueueStore(scenario_queue_path(resolve_state_dir(settings)))
        # DK-18 S2-①: band 전이 관측 원장 sink(mode 파티션 log_dir 를 아는 main 이 주입).
        # 미주입이면 원장 write 0이고 구조화 로그만 남는다 — 리로더는 파티션 모드를 스스로 정하지
        # 않는다(sentinel 소유권 firewall 을 관측 코드가 건드리면 안 된다).
        self._band_transition_sink = band_transition_sink
        # W7-1b: 장중 stop 재산출 rescue 패스 설정(prior-first opt-out — 기본 ON). cadence(interval)로
        # feed fetch 예산 제한, TOP_N cap 으로 심볼 수 bound. observe_dir = candidate 파일 위치(스캔 산출).
        # 프로덕션·대다수 테스트는 Settings(typed env API) 주입 — raw dict 를 넘기는 일부 테스트(.get-only
        # duck-type)는 rescue env 를 기본값으로 폴백(dict 호환 보존).
        if hasattr(settings, "get_bool"):
            self._rescue_enabled = settings.get_bool("RESCUE_ENABLED", True)
            self._rescue_interval_sec = settings.get_float("RESCUE_INTERVAL_SEC", 180.0)
            self._rescue_top_n = settings.get_int("RESCUE_TOP_N", 15)
        else:
            self._rescue_enabled, self._rescue_interval_sec, self._rescue_top_n = True, 180.0, 15
        # 최초 scan·5분 re-intake와 동일한 shadow nominal 1R SSOT. rescue는 표시/측정용 plan만
        # 스탬프하며 실제 live qty는 order_loop의 balance equity 기반 RiskSizer가 계속 결정한다.
        sizing_settings = (
            settings
            if hasattr(settings, "get_float")
            else Settings(dict(settings), source="scenario-reloader-compat")
        )
        self._plan_sizing = load_shadow_sizing_context(sizing_settings)
        # DK-18 S10-a: 밴드 진입 구간(상방 트리거 chase cap)을 watcher 와 **같은 env 값**으로 산출한다.
        # 두 루프가 이미 load_watcher_params(settings) 로 watcher 를 짓는 것과 같은 소스 — 리로더가
        # 자기 상수를 갖지 않게 하려고 여기서 한 번 읽어 advance_band 에 넘긴다.
        self._watcher_params = load_watcher_params(sizing_settings)
        self._rescue_observe_dir = resolve_observe_dir(
            settings
        )  # O-1: 빈문자 split-brain 봉합(SSOT 해석)
        self._last_rescue_at: datetime | None = None  # cadence 앵커(None = 부팅 1회 즉시)
        # W7-2: 시나리오 무효화(ABORTED) 시 해당 심볼을 워치리스트에서 자동 강등하는 큐레이션 스토어.
        # 기본 경로 = scenario_queue 와 같은 state dir(scan_orchestrator 가 쓰는 watchlist.json SSOT).
        # advance() 가 ABORTED 전이를 만들면 무효화 계열만 remove — fail-soft(스토어 손상이 틱을 안 죽임).
        self._watchlist_store = watchlist_store or WatchlistCurationStore(
            watchlist_path(resolve_state_dir(settings))
        )
        # F1 (S4 Grok MAJOR-2): source ONLY pre-position records (records_watching =
        # WATCH/APPROACH/TRIGGERED — fired_legs empty). A crash-recovered ENTERED_* record must
        # never be re-fed as a fresh entry candidate (double-fire); in-position reconcile is a
        # separate path (records_pending_reconcile), not the reloader's job.
        self._records_fn = records_fn or self._store.records_watching
        self._path = self._store.path
        self._signature: tuple[int, int] | None = None
        self._cache: list[CandidateItem] = []
        self._loaded = False
        # P1-5 (AC-7): most-recent load-attempt-raised flag — lets a consumer tell a genuinely-empty
        # queue ("정상 0건") from a broken read ("[]" masking a failure). Escalate only on SUSTAINED
        # failure (one transient read self-heals).
        self._last_load_failed = False
        # F6-3: per-record corrupt evictions in the most recent reload — a wholesale-eviction read
        # returns [] (looks empty), so this count is surfaced separately as a health signal.
        self._last_evicted = 0
        # D3 (S5-4): (symbol, primary_playbook) → scenario_id side-map, rebuilt on each reload
        # alongside the candidate_view cache (candidate_view stays opaque · 재파생 0). The entry
        # consumer uses it to route a fired entry to its queue record (mark_triggered → record_fire).
        # ``record.playbook`` IS the primary (scenario_intake sets playbook=select_primary_playbook),
        # so the consumer's ``select_primary_playbook(candidate…)`` key hits the primary record; a
        # SECONDARY setup (a different playbook) misses → unmapped → 기존 거동 유지 + debug 로그 (D3).
        self._side_map: dict[tuple[str, str], str] = {}
        self._identity_map: dict[tuple[str, str], tuple[str, str | None, str | None]] = {}
        self._cohort_gate = cohort_gate
        # EB-7: WaitBetter 세션 상태(rvol_peak·band_entered_at). 재시작 리셋 = 정직 fail-open.
        self._wait_feature_state: dict[str, object] = {}
        # W1-C1 SA-2: state_for 틱-스코프 memoize — (symbol, playbook)→state 전체 스냅샷을 틱당 1회
        # store.state_map() read 로 상환한다(후보·setup 마다 전체 큐 JSON 재read+parse 제거). freshness
        # 계약(advance 후 스냅샷) 유지 = 큐를 **쓰는** 모든 리더 메서드(advance/fire_entry/handoff_managed/
        # void_orphan_entry)가 이 캐시를 무효화(None)한다 → 다음 state_for 가 최신 store 를 1회 재로드.
        # None = 미로드(첫 state_for 가 lazy 로드). read 오류 시 state_for 가 fail-open(None) 유지.
        self._state_map_cache: dict[tuple[str, str], ScenarioState] | None = None
        # A2: RETEST_ARMED 레코드의 symbol→역할반전 레벨(entry1) 틱-스코프 memoize. 분봉 무결성 결손
        # 원장이 실을 반사실(``retest_approx_would_confirm``)에서만 쓰므로 **결손 틱에만** lazy 로드된다
        # (건강한 틱 I/O 0). 무효화는 state_map 캐시와 같은 지점 = 같은 freshness 계약.
        self._retest_level_cache: dict[str, float] | None = None

    @property
    def state_dir(self) -> Path:
        """State root shared by scenario queue and scenario evaluation ledger."""
        return self._store.path.parent

    def watching_symbols(self) -> list[str]:
        """시세 폴링 합류용 심볼 = **terminal 이 아닌 모든 시나리오**(pre-position + 제출 + 체결).

        2026-07-20 실사고: watch 집합이 held+shadow+오늘후보+sweep 뿐이라, 스윙 시나리오(수일 생존)가
        다음날 후보 파일에서 빠지면 시세 폴링 0 → 트리거 평가 0 → 승격 불가인데 화면은 "감시 중" 표시.

        2026-07-22 실사고(같은 병의 SUBMITTED 판): 폴링 소스가 ``_records_fn``(= ``records_watching`` =
        pre-position only)이라, 종목이 ``SUBMITTED_LEG1`` 이 되는 순간 폴링에서 빠져 **시세 갱신 정지
        → shadow 체결 판정 불가 → SUBMITTED 영구 고착(좀비)**, 화면엔 "진입 후"인데 현재가 빈칸
        (002020/261520/012690 실증). 폴링은 리로더(pre-position)와 다른 관심사다 — 제출·체결된
        레코드도 살아있는 한 시세를 받아야 트리거·관리·현재가가 산다. 그래서 폴링은 store 의
        ``symbols_live_for_polling``(non-terminal 전체)을 **직결**로 쓴다. 리로더 경로(``current`` →
        ``_records_fn`` = records_watching)는 그대로 두어 재진입 double-fire 방지를 유지한다.
        실패는 빈 리스트(fail-soft — 폴링 합류 실패가 관찰 패스를 죽이면 본말전도)."""
        try:
            return self._store.symbols_live_for_polling()
        except Exception:
            return []

    def _current_signature(self) -> tuple[int, int] | None:
        try:
            st = self._path.stat()
            return (st.st_mtime_ns, st.st_size)
        except OSError:
            return None  # missing/unreadable -> treat as "changed" so the next good read re-loads

    def current(self) -> list[CandidateItem]:
        """Current candidate set: rehydrate only when the queue file changed, else return the cache.

        Cheap on the no-change path (one ``stat()``). The FIRST call loads (boot rehydrate). Always
        returns a list (never None). Defense-in-depth: this runs INSIDE the tick, so a raising read
        yields ``[]`` for THIS tick (entries PAUSE, fail-safe; managed positions unaffected) WITHOUT
        consuming the signature or clobbering the cache, and the next poll retries.
        """
        sig = self._current_signature()
        if not self._loaded or sig != self._signature:
            try:
                records = self._records_fn()
            except Exception:
                log.warning("scenario_queue_reload_failed", exc_info=True)
                self._last_load_failed = True  # P1-5: flag for the health consumer
                return []  # pause entries this tick; signature untouched -> retried next poll
            # A match-set candidate may legitimately own several playbook records.  The entry
            # consumer evaluates candidates per symbol, so feed it exactly one view: the newest
            # PIT revision.  This prevents an expired/older first row from masking a fresh
            # pullback or spring sibling while preserving all records in the fire-routing map.
            newest_by_symbol: dict[str, tuple[tuple[float, str, str], ScenarioRecord]] = {}
            for record in records:
                evidence = record.candidate_view.candidate_evidence
                cutoff = None if evidence is None else evidence.pit_cutoff
                try:
                    cutoff_dt = (
                        datetime.fromisoformat(cutoff.replace("Z", "+00:00"))
                        if cutoff is not None else None
                    )
                    cutoff_ts = cutoff_dt.timestamp() if cutoff_dt is not None else float("-inf")
                except (TypeError, ValueError, OSError):
                    cutoff_ts = float("-inf")
                key = (
                    cutoff_ts,
                    "" if evidence is None else evidence.candidate_id,
                    record.scenario_id,
                )
                current = newest_by_symbol.get(record.symbol)
                if current is None or key > current[0]:
                    newest_by_symbol[record.symbol] = (key, record)
            # Dict insertion order retains the queue's symbol ordering (and therefore its
            # established downstream priority); only the value for a repeated symbol changes.
            projected: list[CandidateItem] = []
            for _key, primary_record in newest_by_symbol.values():
                evidence = primary_record.candidate_view.candidate_evidence
                candidate_id = None if evidence is None else evidence.candidate_id
                siblings = [
                    record for record in records
                    if record.symbol == primary_record.symbol
                    and record.match_set_id == primary_record.match_set_id
                    and (
                        candidate_id is None
                        or (record.candidate_view.candidate_evidence is not None
                        and record.candidate_view.candidate_evidence.candidate_id == candidate_id)
                    )
                ]
                projected.append(
                    project_candidate_from_scenario_records(primary_record, siblings)
                )
            self._cache = projected
            # D3: rebuild the (symbol, primary_playbook) → scenario_id side-map.
            # ⚠️ SH-8.19: side_map is the fire-routing lookup (leg1 AND leg2 idempotency via
            # scenario_id_for → fire_entry → record_fire). It must include SUBMITTED_LEG1 so a leg2
            # attempt still maps to its queue record and hits record_fire's idempotency; sourcing it
            # from `records` (= records_watching, pre-position only) dropped SUBMITTED_LEG1, letting
            # leg2 bypass the queue guard (fail-OPEN order_loop marker was the only barrier). The
            # candidate_view (_cache, re-injection) stays pre-position only above — the two roles are
            # physically split so widening fire-routing never re-injects a fired record as a new entry.
            # Keep-first on a (symbol, playbook) collision + debug log (never silently dropped).
            # ⚠️ SH-8.19b 축 이중 인덱싱(2026-07-22): fire 라우팅 호출부가 두 축을 쓴다 — leg1 은
            # **playbook**(fire_playbook/_primary_pb, order_loop.py:3570·4365), leg2 는 **strategy_id**
            # (trig.strategy_id, :6481). 두 문자열은 레지스트리 전체에서 서로소다(예 SWING_BREAKOUT vs
            # S04_swing_breakout · strategy_id==playbook 인 spec 0건). side_map 을 playbook 키로만 빌드하면 leg2
            # 조회가 항상 miss → fire_entry 가 "큐 무관"으로 return True → leg2 큐 idempotency 완전 no-op
            # (SH-8.19b safety 검수가 적발). 그래서 각 record 를 **(symbol,playbook)과 (symbol,strategy_id)
            # 두 키로** 등록해 어느 축으로 와도 같은 scenario_id 로 해석한다(서로소라 충돌 0·leg2 호출부
            # 무변경). strategy_id = resolve_strategy(playbook).strategy_id.
            side_map: dict[tuple[str, str], str] = {}
            identity_map: dict[tuple[str, str], tuple[str, str | None, str | None]] = {}
            for r in self._store.records_fireable():
                spec = resolve_strategy(r.playbook) if r.playbook else None
                axes = [r.playbook] + ([spec.strategy_id] if spec is not None else [])
                for axis in axes:
                    side_key = (r.symbol, axis)
                    if side_key in side_map:
                        log.debug(
                            "scenario_side_map_dup",
                            extra={
                                "symbol": r.symbol,
                                "axis": axis,
                                "kept": side_map[side_key],
                                "dropped": r.scenario_id,
                            },
                        )
                        continue
                    side_map[side_key] = r.scenario_id
                    identity_map[side_key] = (
                        r.scenario_id,
                        r.scenario_revision,
                        r.match_set_id,
                    )
            self._side_map = side_map
            self._identity_map = identity_map
            self._signature = sig
            self._loaded = True
            self._last_load_failed = False  # P1-5: a good load clears the failure flag (re-arms)
            # F6-3: surface per-record corrupt evictions so an all-evicted (looks-empty) reload is
            # visible as a health signal, not silent "정상 0건".
            self._last_evicted = getattr(self._store, "last_read_evicted", lambda: 0)()
            if self._last_evicted:
                log.warning(
                    "scenario_queue_records_evicted",
                    extra={"evicted": self._last_evicted, "kept": len(self._cache)},
                )
            log.info("scenario_queue_reloaded", extra={"count": len(self._cache)})
        return self._cache

    def last_load_failed(self) -> bool:
        """P1-5 (AC-7): True iff the most recent ``current()`` reload attempt raised (fail-soft [])."""
        return self._last_load_failed

    def last_evicted(self) -> int:
        """F6-3: per-record corrupt evictions in the most recent reload (0 = clean). A wholesale
        eviction returns an empty candidate list, so this distinguishes it from an empty queue."""
        return self._last_evicted

    def scenario_id_for(self, symbol: str, playbook: str | None) -> str | None:
        """D3: scenario_id of the PRE-POSITION queue record for ``(symbol, primary_playbook)``, or
        None when unmapped (secondary setup / not queue-sourced / different playbook). The entry
        consumer routes ``mark_triggered → record_fire`` to this id; None → 기존 거동 유지(큐 무관)."""
        if playbook is None:
            return None
        return self._side_map.get((symbol, playbook))

    def state_for(self, symbol: str, playbook: str | None) -> ScenarioState | None:
        """W1-C1: C1c 리테스트 래치 상태 리더 — ``(symbol, primary_playbook)`` 활성 레코드의 현재 상태.

        ``demote_immediate_for_retest`` 가 소비 — RETEST 확증(TRIGGERED) 전 IMMEDIATE chase 를 QUEUE 로
        강등한다(발주 미게이트·부수효과 0). SA-2: **틱-스코프 memoize** — 틱당 1회 ``store.state_map()``
        (한 번의 디스크 read+parse)로 전체 (symbol, playbook)→state 스냅샷을 캐시하고 이후 조회는 캐시에서
        답한다(후보·setup 반복 read 제거). freshness 는 store 를 쓰는 리더 메서드가 캐시를 무효화해 보존 =
        같은 틱에 먼저 돈 ``advance``(advance_retest WATCH→RETEST_ARMED→TRIGGERED 전진)·handoff·fire 가 캐시를
        비워, 첫 state_for 가 **post-advance** 스냅샷을 재로드한다. playbook None / 미매핑 / read 오류 →
        None(permissive 폴백 = 현행 IMMEDIATE 보존). read 오류를 fail-CLOSED 하지 않는 이유 = 이 게이트는
        발주가 아니라 emission **강도** 강등이고, 전면 corrupt 면 ``current()`` 가 이미 진입을 PAUSE([]) 함."""
        if playbook is None:
            return None
        try:
            if self._state_map_cache is None:
                self._state_map_cache = self._store.state_map()
            return self._state_map_cache.get((symbol, playbook))
        except (ScenarioStoreError, OSError):
            log.debug(
                "scenario_state_for_failed",
                extra={"symbol": symbol, "playbook": playbook},
                exc_info=True,
            )
            return None

    def _invalidate_state_cache(self) -> None:
        """SA-2: 큐 write 후 틱-스코프 ``state_for`` 캐시 무효화 — 다음 조회가 최신 store 를 1회 재로드해
        freshness(advance/handoff/fire 후 스냅샷) 계약을 보존한다(write 하는 모든 리더 메서드가 호출)."""
        self._state_map_cache = None
        self._retest_level_cache = None

    def _retest_armed_level(self, symbol: str) -> float | None:
        """RETEST_ARMED 레코드의 역할반전 레벨(``entry1``). 미매핑/read 오류 = None(반사실 미판정).

        read-only — 큐를 쓰지 않는다. ``advance_retest`` 가 큐 guard 를 쥔 채 호출하는 콜백에서 불리므로
        **guard 를 잡는 store 메서드를 쓰면 안 된다**(같은 프로세스 두 번째 핸들 = Windows byte-range
        경합). ``active_records`` 는 guard 없는 순수 read 라 안전하고, 디스크 스냅샷은 이 시점에 아직
        pre-advance 상태라 RETEST_ARMED 가 그대로 있다."""
        if self._retest_level_cache is None:
            levels: dict[str, float] = {}
            try:
                for rec in self._store.active_records():
                    if rec.state is not ScenarioState.RETEST_ARMED or rec.entry1 is None:
                        continue
                    try:
                        levels[rec.symbol] = float(rec.entry1)
                    except (TypeError, ValueError):
                        continue
            except (ScenarioStoreError, OSError):
                log.debug("scenario_retest_level_read_failed", exc_info=True)
            self._retest_level_cache = levels
        return self._retest_level_cache.get(symbol)

    def retest_approx_would_confirm(
        self,
        symbol: str,
        *,
        mark_fn: Callable[[str], float | None],
        wait_ctx_fn: Callable[[str], object | None] | None,
        tol_pct: float,
        hold_n: int = _RETEST_HOLD_N_DEFAULT,
        wick_body_ratio: float = _RETEST_WICK_BODY_RATIO_DEFAULT,
    ) -> bool:
        """A2 정직화: **이 틱에 근사 폴백을 썼다면 리테스트가 확증(TRIGGERED)됐을까** — 반사실 판정.

        분봉 무결성 결손으로 확증을 보류할 때 원장의 ``would_trigger`` 에 실을 값이다. 구판은 이 자리에
        무조건 True 를 실어, 되돌림 자체가 없던 틱(근사였어도 확증 불가)까지 "격발할 뻔했다"로 세게 만들었다.

        판정은 큐의 SSOT 술어(``_retest_hold_verdict``)를 **그대로 호출**한다 — bars=None·
        bars_degraded=False 로 부르면 정확히 "근사 폴백 갈래"의 답이 나온다(같은 규칙 재구현 금지).
        레벨/가격을 못 구하면 False(모르는 것을 격발로 날조하지 않는다)."""
        level = self._retest_armed_level(symbol)
        if level is None:
            return False
        bar = retest_scalar_bar(symbol, mark_fn=mark_fn, wait_ctx_fn=wait_ctx_fn)
        if bar is None:
            return False
        close, low = bar
        try:
            confirmed, _ = _retest_hold_verdict(
                level, close, low, None,
                tol_pct=tol_pct, hold_n=hold_n, wick_body_ratio=wick_body_ratio,
                bars_degraded=False,
            )
        except Exception:  # 반사실 판정 실패가 보류/원장 경로를 절대 막지 않는다
            log.debug("retest_approx_verdict_failed", extra={"symbol": symbol}, exc_info=True)
            return False
        return bool(confirmed)

    def fire_entry(self, symbol: str, playbook: str | None, leg: str, *, now: datetime) -> bool:
        """S5-4 entry-ledger gate — 큐가 진입을 *결정*하지 않고 *기록·재발주 차단*만 하는 층.

        진입 확정(would_trigger·risk 통과) 후 실제 발주 **직전**에 호출한다. 매핑된 시나리오면
        ``mark_triggered → record_fire`` 로 체결 마커를 발주 前에 디스크에 커밋(fire-after-save)하고
        러너가 발주해도 되는지(``newly_fired``)를 돌려준다. 반환 계약:
          - **True = 발주 진행**: 미매핑(secondary setup / 비큐 소스 — 기존 거동 유지) OR 최초 fire.
          - **False = 발주 스킵**: 이미 fire 된 leg(재발주 차단) OR 큐 원장 오류(fail-CLOSED — 원장이
            clean first-fire 를 확증 못하면 double-fire 방지가 결정불변보다 우선; 정상 경로엔 무영향).
        """
        sid = self.scenario_id_for(symbol, playbook)
        if sid is None:
            log.debug("scenario_entry_unmapped", extra={"symbol": symbol, "playbook": playbook})
            return self._cohort_gate is None  # exact ARM 채택 시 unmapped/secondary는 fail-closed
        identity = self._identity_map.get((symbol, playbook)) if playbook is not None else None
        if self._cohort_gate is not None and (
            identity is None or not self._cohort_gate(*identity, now)
        ):
            log.warning(
                "scenario_entry_not_in_armed_cohort",
                extra={"symbol": symbol, "scenario_id": sid, "leg": leg},
            )
            return False
        try:
            # ⚠️ SH-8.19b(2026-07-22): leg 별로 fire 前 상태가 다르다. leg1 은 pre-position 이라
            # ``mark_triggered`` 로 TRIGGERED 를 만든 뒤 ``record_fire(LEG1)``(record_fire 가 TRIGGERED
            # 요구·R4 zone 도달 전 발주 금지). **leg2 는 이미 SUBMITTED_LEG1**(leg1 발화로 TRIGGERED 를
            # 지나 제출됨)이라 ``record_fire(LEG2)`` 가 SUBMITTED_LEG1 을 출발로 받는다 — 여기서
            # ``mark_triggered`` 를 부르면 SUBMITTED_LEG1→TRIGGERED **불법 전이**(전이표)로 ScenarioStateError
            # → 모든 정상 leg2 가 차단된다. 그래서 leg2 는 mark_triggered 를 건너뛰고 record_fire 로 직행한다.
            # 멱등 방어(이미 fired 된 leg → newly=False)는 record_fire 첫 줄이라 mark_triggered 와 무관하게
            # 작동한다. side_map 확대(records_fireable · SH-8.19)로 SUBMITTED_LEG1 sid 가 이제 해석된다.
            if leg == LEG1:
                self._store.mark_triggered(sid, at=now.isoformat())
            _, newly = self._store.record_fire(sid, leg, now=now)
            self._invalidate_state_cache()  # SA-2: fire 로 상태 전이 → 캐시 무효화(freshness)
        except (ScenarioStateError, ScenarioStoreError, KeyError, OSError) as exc:
            log.error(
                "scenario_fire_gate_error",
                extra={"symbol": symbol, "scenario_id": sid, "error": str(exc)[:200]},
            )
            return False  # fail-closed: 원장 불확실 → 발주 금지(double-fire 방지)
        if not newly:
            log.warning(
                "scenario_refire_blocked",
                extra={"symbol": symbol, "scenario_id": sid, "leg": leg},
            )
        return newly

    def handoff_managed(
        self, symbol: str, playbook: str | None, *, now: datetime
    ) -> ScenarioTransition | None:
        """S5-4 step3: 체결로 포지션이 성립하면 그 시나리오를 관리층에 인계(MANAGED terminal evict).

        pre-position 이 아닌 **SUBMITTED_\\*/legacy ENTERED_\\*** 레코드에서 (symbol, playbook) 로
        찾아 handoff 한다 — fire 후 side_map(pre-position)엔 없으므로 별도 조회. 매핑 없음/이미 evict·
        실패(오류/불법 상태) = ``None`` + 로그(포지션 관리엔 무영향 — 큐 정리층).

        **STR-16 반환값**: 성공 시 :class:`ScenarioTransition` 을 돌려준다 — 그 안의
        ``entry_trading_date``(leg1 발주 커밋 시점 각인)가 보유 거래일 수의 권위 기준점이고, 호출부가
        체결 시각으로 각인해 둔 포지션 값을 이 값으로 교정한다(발주일 ≠ 체결일이면 구 값은 보유
        지평을 리셋한다). 값이 없으면 호출부는 기존 체결 거래일을 유지한다.
        """
        sid = self._entered_scenario_id_for(symbol, playbook)
        if sid is None:
            return None  # 매핑 없음(큐 무관 진입 / 이미 handoff)
        try:
            transition = self._store.handoff_to_manage(sid, now=now)
            self._invalidate_state_cache()  # SA-2: evict 로 상태 변경 → 캐시 무효화(freshness)
        except (ScenarioStateError, ScenarioStoreError, KeyError, OSError) as exc:
            log.warning(
                "scenario_handoff_error",
                extra={"symbol": symbol, "scenario_id": sid, "error": str(exc)[:200]},
            )
            return None
        return transition

    def _entered_scenario_id_for(self, symbol: str, playbook: str | None) -> str | None:
        """SUBMITTED/legacy ENTERED 중 (symbol, playbook) 매칭 scenario_id. 이름은 하위호환."""
        for r in self._store.records_pending_reconcile():
            if r.symbol == symbol and (playbook is None or r.playbook == playbook):
                return r.scenario_id
        return None

    def pending_reconcile_records(self) -> list[ScenarioRecord]:
        """S5-4 boot: 제출 후 레코드 — 실포지션/working 주문 대조 대기."""
        return self._store.records_pending_reconcile()

    def void_orphan_entry(
        self,
        symbol: str,
        playbook: str | None,
        *,
        now: datetime,
        reason: str = "orphan_no_position",
    ) -> bool:
        """SUBMITTED/legacy ENTERED 고아 마커를 ABORTED 로 정리. 매핑 없음/실패=False."""
        sid = self._entered_scenario_id_for(symbol, playbook)
        if sid is None:
            return False
        try:
            self._store.void_orphan_entry(sid, now=now, reason=reason)
            self._invalidate_state_cache()  # SA-2: ABORTED 정리로 상태 변경 → 캐시 무효화(freshness)
        except (ScenarioStateError, ScenarioStoreError, KeyError, OSError) as exc:
            log.warning(
                "scenario_void_orphan_error",
                extra={"symbol": symbol, "scenario_id": sid, "error": str(exc)[:200]},
            )
            return False
        return True

    def reconcile_pending(
        self,
        real_symbols: frozenset[str] | set[str],
        *,
        submitted_symbols: frozenset[str] | set[str] = frozenset(),
        now: datetime,
        alert: Callable[[str], None] | None = None,
    ) -> tuple[int, int]:
        """S5-4 boot: SUBMITTED/legacy ENTERED 레코드를 실보유·working 주문과 대조.
          · 일치(실포지션 존재) → ``handoff_to_manage`` (MANAGED terminal evict) — 정상 인계.
          · submitted 일치 → 미체결 상태 유지(체결/거절을 발명하지 않음).
          · 둘 다 불일치 → 경보 1회 + ``void_orphan_entry``(ABORTED 정리).
        실포지션 안전(무보호/naked)은 order boot 의 ``boot_rehydrate_or_halt`` 가 이미 담당한다. 이 메서드는
        **큐 원장** 정리·고아 표면화 전용. ``(handed_off, orphaned)`` 반환."""
        handed = orphaned = 0
        for rec in self._store.records_pending_reconcile():
            if rec.symbol in real_symbols:
                if self.handoff_managed(rec.symbol, rec.playbook, now=now) is not None:
                    handed += 1
            elif rec.symbol in submitted_symbols:
                continue  # durable working order: neither fill nor orphan is proven yet
            else:
                orphaned += 1
                log.error(
                    "scenario_pending_orphan",
                    extra={
                        "symbol": rec.symbol,
                        "scenario_id": rec.scenario_id,
                        "playbook": rec.playbook,
                    },
                )
                if alert is not None:
                    alert(
                        f"큐 시나리오 {rec.scenario_id}({rec.symbol}) 체결 마커 존재하나 대응 포지션 "
                        f"없음 — fire-after-save residual 로 ABORTED 정리(재발주 쿨다운)."
                    )
                # 포지션 부재 확인된 고아만 void — 영구 ENTERED 잔류·매 재시작 CRITICAL 스팸 차단.
                self.void_orphan_entry(
                    rec.symbol,
                    rec.playbook,
                    now=now,
                    reason="orphan_no_position",
                )
        return handed, orphaned

    def rescue_scenarioless(
        self,
        swing_low_fn: Callable[[str], float | None],
        confirmed_price_fn: Callable[[str], float | None],
        *,
        now: datetime,
        trading_date: str,
    ) -> None:
        """W7-1b: 장중 stop 재산출 rescue 패스(cadence-gated·fail-soft·주문 0·R4).

        scenario-less 후보(no_stop_level·stale_breakout·no_support_zone)를 fresh 분봉 구조로 재산출해
        멱등 enqueue 한다(``rescue_scenarioless_candidates`` 위임). ``RESCUE_ENABLED=false`` opt-out ·
        ``RESCUE_INTERVAL_SEC`` cadence(기본 180s·feed TTL 90s 정렬) 미도달이면 skip(feed fetch 예산 절약).
        예외는 삼키고 로그만(스캔·observe 틱 절대 무차단). 큐 write 발생 시 ``state_for`` 캐시 무효화."""
        if not self._rescue_enabled:
            return
        if (
            self._last_rescue_at is not None
            and (now - self._last_rescue_at).total_seconds() < self._rescue_interval_sec
        ):
            return
        self._last_rescue_at = now
        try:
            summary = rescue_scenarioless_candidates(
                self._store,
                swing_low_fn=swing_low_fn,
                confirmed_price_fn=confirmed_price_fn,
                now=now,
                trading_date=trading_date,
                observe_dir=self._rescue_observe_dir,
                top_n=self._rescue_top_n,
                risk_budget_krw=self._plan_sizing.risk_budget_krw,
                account_equity=self._plan_sizing.account_equity,
            )
        except Exception:
            log.warning("scenario_rescue_pass_failed", exc_info=True)
            return
        if summary.get("enqueued_new") or summary.get("updated"):
            self._invalidate_state_cache()  # 큐 write → 다음 state_for 가 최신 스냅샷 재로드
            log.info("scenario_rescue_pass", extra=summary)

    def advance(
        self,
        mark_fn: Callable[[str], float | None],
        *,
        now: datetime,
        band_advance_enabled: bool = False,
        band_wait_enabled: bool = True,
        wait_ctx_fn: Callable[[str], object | None] | None = None,
        retest_latch_enabled: bool = True,
        retest_buffer_pct: float = 0.5,
        retest_tol_pct: float = 0.5,
        retest_bars_fn: Callable[[str], Sequence[RetestBar] | None] | None = None,
        retest_bars_degraded_fn: Callable[[str], bool] | None = None,
        retest_hold_n: int = _RETEST_HOLD_N_DEFAULT,
        retest_wick_body_ratio: float = _RETEST_WICK_BODY_RATIO_DEFAULT,
        rvol_decay_k: float = 0.7,
        time_t0_sec: float = 30.0,
    ) -> None:
        """S5-4 step1 + EB-6/7 band 파리티 + C1c 리테스트 래치(시스템 기본 ON).

        ``advance_all``: WATCH/APPROACH TTL evict + APPROACH 라벨(발주 0·트리거 0).
        ``band_advance_enabled``: EB-2/4 ``advance_band`` — observe·order 동일 플래그.
        ``band_wait_enabled``: EB-3/7 WaitBetter 점수 경로.
        ``wait_ctx_fn(symbol)`` → ``WaitTickContext`` (rvol/atr/bid/ask/day_low). None 이면 피처 결측=0.
        ``retest_latch_enabled``: C1c ``advance_retest`` — **기본 True**(EntryBand 와 동일·매매 루프 기본 경로).
          끄려면 env ``RETEST_LATCH_ENABLED=false`` 만(opt-out). swing 돌파만.
        ``retest_bars_fn(symbol)`` → 확정 분봉 버퍼(W1-C6/A-3): 주면 RETEST_ARMED 홀드 판정을 확정봉 기반으로
          강화(``minute_confirmed``), None(배선 미주입)이면 세션 스칼라 근사 폴백 = byte-identical.
        ``retest_bars_degraded_fn(symbol)`` → 그 버퍼 부재가 **확정 결손**(fetch 실패·절단)인가(W3-T4a):
          True 면 근사 폴백 대신 미확증 보류(전이 0). 미주입/False = byte-identical.
        corrupt/IO = fail-soft(로그·스킵).
        """
        # SA-2: 틱 freshness 앵커 — advance 가 상태를 전진시키므로 이전 틱의 state_for 캐시를 무효화한다
        # (진입 dry-run 이 소비하는 첫 state_for 가 이 advance **후** 스냅샷을 재로드). 큐 write 전 무효화라
        # 예외(fail-soft skip)로 부분 write 돼도 다음 조회가 최신 store 를 읽는다.
        self._invalidate_state_cache()
        # W7-2: 이 pass 가 만든 전이 전체를 수집해 워치리스트 강등에 소비(ABORTED 필터는 demote 안에서 —
        # finally 처리라 band_advance off early-return 에도 retest/preentry abort 반영). advance_all 은
        # ABORTED 를 생산하지 않음(EXPIRED 만·D1/D2)이라 수집 대상 아님.
        _transitions: list[ScenarioTransition] = []
        try:
            _transitions.extend(self._store.advance_all(mark_fn, now=now))
            # P-RS-3 pre-entry: 당일 구조(day/vwap)로 WATCH 좌표 재작성/ABORT(발주 0).
            # 스윙 일봉 패턴은 scan re-enqueue 가 주 경로 — 여기선 wait_ctx 가용 스칼라만.
            try:
                from stockbot.position.intraday_reeval import reeval_intraday_structure

                def _preentry_snap(rec: ScenarioRecord, mark: float) -> object | None:
                    # pre-entry 틱 재작성 = 당일 구조만(일봉 패턴 갱신은 스캔 re-enqueue 주 경로).
                    ctx_raw = None
                    if wait_ctx_fn is not None:
                        try:
                            ctx_raw = wait_ctx_fn(rec.symbol)
                        except Exception:
                            ctx_raw = None
                    day_lo = day_hi = vwap = None
                    if ctx_raw is not None:
                        day_lo = getattr(ctx_raw, "day_low", None)
                        day_hi = getattr(ctx_raw, "day_high", None)
                        vwap = getattr(ctx_raw, "vwap", None)
                    return reeval_intraday_structure(
                        last_price=mark,
                        entry=rec.entry1,
                        day_low=day_lo,
                        day_high=day_hi,
                        vwap=vwap,
                    )

                _transitions.extend(
                    self._store.rewrite_preentry_pass(
                        mark_fn,
                        _preentry_snap,
                        now=now,
                        enabled=True,
                        # DK-18 S3-6: pre-entry ABORT 도 밴드 전이와 **같은 원장·같은 형상**으로
                        # 태운다 — 이 패스가 밴드 패스보다 앞이라 여기서 ABORT 된 레코드는 밴드
                        # 원장에 도달하지 않는다(9/3 ABORT 103건 중 48건이 이 경로였다).
                        transition_sink=self._record_band_transitions,
                    )
                )
            except Exception:
                log.warning("scenario_preentry_rewrite_pass_failed", exc_info=True)
            # C1c-1b-ii: 리테스트 래치(flag-off=byte-compat). band_advance 와 독립(early-return 전).
            if retest_latch_enabled:

                def _retest_bar(sym: str) -> tuple[float, float] | None:
                    return retest_scalar_bar(sym, mark_fn=mark_fn, wait_ctx_fn=wait_ctx_fn)

                try:
                    trans = self._store.advance_retest(
                        _retest_bar,
                        buffer_pct=retest_buffer_pct,
                        tol_pct=retest_tol_pct,
                        now=now,
                        bars_fn=retest_bars_fn,
                        bars_degraded_fn=retest_bars_degraded_fn,
                        hold_n=retest_hold_n,
                        wick_body_ratio=retest_wick_body_ratio,
                    )
                    if trans:
                        _transitions.extend(trans)
                        log.info(
                            "scenario_retest_latch",
                            extra={
                                "n": len(trans),
                                "transitions": [
                                    {
                                        "symbol": t.symbol,
                                        "from": t.from_state.value,
                                        "to": t.to_state.value,
                                    }
                                    for t in trans[:8]
                                ],
                            },
                        )
                except Exception:
                    log.warning("scenario_retest_latch_failed", exc_info=True)
            if not band_advance_enabled:
                return
            wait_features_fn = None
            if band_wait_enabled:
                from stockbot.entry.wait_features import (
                    WaitFeatureState,
                    WaitTickContext,
                    build_wait_features,
                )
                from stockbot.scenario.scenario_queue import scenario_entry_zone

                def wait_features_fn(rec: ScenarioRecord) -> dict | None:
                    ctx_raw = None
                    if wait_ctx_fn is not None:
                        try:
                            ctx_raw = wait_ctx_fn(rec.symbol)
                        except Exception:
                            ctx_raw = None
                    mark = None
                    try:
                        mark = mark_fn(rec.symbol)
                    except Exception:
                        mark = None
                    if isinstance(ctx_raw, WaitTickContext):
                        ctx = ctx_raw
                        if ctx.mark is None and mark is not None:
                            ctx = WaitTickContext(
                                mark=mark,
                                rvol=ctx.rvol,
                                atr=ctx.atr,
                                bid=ctx.bid,
                                ask=ctx.ask,
                                vwap=ctx.vwap,
                                day_high=ctx.day_high,
                                day_low=ctx.day_low,
                            )
                    else:
                        ctx = WaitTickContext(mark=mark)
                    # S10-a: WAIT 피처의 "구간 안" 판정도 밴드 전이와 **같은 구간**을 봐야 한다
                    # (구 mark_in_entry_zone 은 하방 터치 기하라 돌파에서 레벨 아래를 구간 안으로 셌다).
                    _zone = scenario_entry_zone(rec, watcher_params=self._watcher_params)
                    in_zone = _zone is not None and _zone.contains(ctx.mark)
                    prev = self._wait_feature_state.get(rec.scenario_id)
                    if prev is not None and not isinstance(prev, WaitFeatureState):
                        prev = None
                    feats, new_st = build_wait_features(
                        rec,
                        ctx,
                        now=now,
                        state=prev,
                        rvol_decay_k=rvol_decay_k,
                        time_t0_sec=time_t0_sec,
                        in_entry_zone=in_zone,
                    )
                    self._wait_feature_state[rec.scenario_id] = new_st
                    return feats

            _transitions.extend(
                self._store.advance_band(
                    mark_fn,
                    now=now,
                    use_scenario_invalidation=True,
                    use_entry_gate_profile=True,
                    wait_enabled=band_wait_enabled,
                    wait_features_fn=wait_features_fn,
                    transition_sink=self._record_band_transitions,
                    watcher_params=self._watcher_params,
                )
            )
            # 종료된 시나리오 상태 청소(메모리 누수 방지)
            if band_wait_enabled and self._wait_feature_state:
                live_ids = {r.scenario_id for r in self._store.active_records()}
                stale = [k for k in self._wait_feature_state if k not in live_ids]
                for k in stale:
                    del self._wait_feature_state[k]
        except (ScenarioStoreError, OSError) as exc:
            log.warning("scenario_advance_failed", extra={"error": str(exc)[:200]})
        finally:
            if _transitions:
                from stockbot.analysis.nominate_candidate import apply_scenario_queue_transitions

                try:
                    apply_scenario_queue_transitions(self.state_dir, _transitions)
                except (OSError, ValueError):
                    log.warning("scenario_evaluation_transition_sync_failed", exc_info=True)
            # W7-2: 무효화된 셋업의 심볼을 워치리스트에서 강등(fail-soft). early-return(band off)·
            # 예외 경로에서도 이번 pass 의 retest/preentry abort 를 반영하도록 finally 에서 처리한다.
            self._demote_watchlist_on_abort(_transitions, now=now)

    def _record_band_transitions(self, rows: Sequence[BandTransitionRecord]) -> None:
        """DK-18 S2-①: band 전이 관측 배출 — 구조화 로그 1줄 + append-only 원장(sink 주입 시).

        2026-09-03 프리마켓 실사고: 첫 밴드 패스에서 104건이 ABORT 되고 24h 쿨다운이 찍혔는데 그
        사실이 로그·원장 어디에도 없어 ``scenario_enqueue_cooldown_skip`` 이라는 간접 증상으로만
        보였다(사유는 후보 파일 좌표 역산으로 추정해야 했다). 로그 어휘는 ``scenario_retest_latch``
        형상을 그대로 승계하고(symbol/from/to) 밴드 고유 축(reason/mark)을 더한다 — 표본은 앞 8건만
        로그에 싣고 **전수는 원장이 소유**한다(로그 truncation 이 관측 손실이 되지 않게).

        큐(``advance_band``)가 전이가 있을 때만 호출하므로 무전이 틱의 로그·I/O 는 0이다.
        """
        if not rows:
            return
        log.info(
            "scenario_band_transition",
            extra={
                "n": len(rows),
                "transitions": [
                    {
                        "symbol": r.symbol,
                        "from": r.from_state,
                        "to": r.to_state,
                        "reason": r.reason,
                        "mark": r.mark,
                    }
                    for r in rows[:8]
                ],
            },
        )
        if self._band_transition_sink is None:
            return
        try:
            self._band_transition_sink(rows)
        except Exception:  # sink 계약 위반도 틱을 죽이지 않는다(관측 fail-soft)
            log.warning("band_transition_sink_failed", exc_info=True)

    def _demote_watchlist_on_abort(
        self, transitions: Sequence[ScenarioTransition], *, now: datetime
    ) -> None:
        """ABORTED setup → keep the stock, demote its action to general monitoring.

        ``removal_reason_for_scenario_abort`` 가 setup invalidation으로 판정한 전이만 처리합니다.
        실패한 돌파/리테스트 가설과 회사·종목의 관찰 가치는 다른 수명주기이므로 등록 출처나
        core 분류와 무관하게 active 상태를 보존하고 ``MONITOR``로 되돌립니다. 종목 제거는 기존
        block-risk, stale, operator 경로가 계속 소유합니다. 대상 0이면 워치 파일 I/O도 0입니다.

        fail-soft(원칙 D·scan_orchestrator 큐레이션 훅 동형): 워치 스토어 손상/락 실패가 advance 틱을
        절대 죽이지 않게 삼킨다. load→변형→save 전체를 CURATION_WRITE_LOCK 으로 직렬화(intake·스캔
        스레드와의 lost-update 방지)하되, 강등은 best-effort 라 **timeout acquire** — order 틱(공유
        reloader.advance)이 스캔 스레드의 full-curation 락에 하드 블록되지 않게 실패 시 skip+warning
        (강등 누락은 다음 abort 틱이 없어 영구 소실 → warning 에 심볼 명시로 관측 가능).
        """
        demotions: list[tuple[str, str]] = []
        for tr in transitions:
            if tr.to_state is not ScenarioState.ABORTED:
                continue
            reason = removal_reason_for_scenario_abort(tr.reason)
            if reason is not None:
                demotions.append((tr.symbol, reason))
        if not demotions:
            return
        if not CURATION_WRITE_LOCK.acquire(timeout=_WATCHLIST_DEMOTE_LOCK_TIMEOUT_S):
            log.warning(
                "watchlist_scenario_demote_lock_timeout",
                extra={
                    "timeout_s": _WATCHLIST_DEMOTE_LOCK_TIMEOUT_S,
                    "symbols": [s for s, _ in demotions][:8],
                },
            )
            return
        try:
            records = self._watchlist_store.load()
            changed = False
            for symbol, _reason in demotions:
                rec = records.get(symbol)
                if rec is None or not rec.active:
                    continue
                # reason은 분기 권위/로그용이며, 제거 사유로 기록하지 않는다. 실패한 것은
                # setup 하나이지 종목 등록 자체가 아니다.
                records = set_action_state(records, symbol, WATCHLIST_ACTION_MONITOR)
                changed = True
            if changed:
                self._watchlist_store.save(records)
        except Exception as exc:  # 워치 강등은 파생 층 — advance 틱을 절대 중단시키지 않음
            log.warning(
                "watchlist_scenario_demote_failed",
                extra={
                    "error_type": type(exc).__name__,
                    "error": str(exc)[:200],
                    "symbols": [s for s, _ in demotions][:8],
                },
            )
        finally:
            CURATION_WRITE_LOCK.release()


def _parse_args(argv: list[str] | None) -> argparse.Namespace:
    parser = argparse.ArgumentParser(
        description="v3_trader read-only observe loop (b3-②, submits no orders)"
    )
    parser.add_argument("--env-file", required=True, help="Path to trader env file")
    parser.add_argument(
        "--interval", type=float, default=2.0,
        help="Base tick: seconds between adaptive scheduling cycles (per-candidate poll cadence is "
        "derived from tier, not this). ~2s honours the HOT tier.",
    )
    parser.add_argument(
        "--max-passes",
        type=int,
        default=None,
        help="Stop after N scheduling cycles (default: run until interrupted / --max-runtime-sec)",
    )
    parser.add_argument(
        "--max-runtime-sec",
        type=float,
        default=None,
        help="Stop after this many wall-clock seconds — bounds a launchd run deterministically "
        "regardless of KIS latency (e.g. 23400 = 6.5h for a 09:00-15:30 session).",
    )
    parser.add_argument("--log-json", action="store_true", help="Force JSON log lines")
    return parser.parse_args(argv)


def main(argv: list[str] | None = None) -> None:
    """Boot the live paper runtime and run the read-only observe loop. No orders.

    Boot guard runs FIRST (TraderEnvGuard), then build_live_runtime secures the mode
    partition before anything writes. The token is probed on the first pass (fail-fast).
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

    # D0: observe is the no-order SHADOW runner → boot under the COUNTERFACTUAL partition so its
    # faithful-shadow trade_events land in <root>/counterfactual/, physically disjoint from the order
    # loop's paper ledger (run_mode V2 dual-mode-ledger 死 firewall). config stays the same paper
    # read-only credential (mode only changes the run_id stamp + the write partition).
    runtime = build_live_runtime(
        settings,
        now_iso=utc_now_iso(),
        nonce=secrets.token_hex(2),
        mode=RunMode.COUNTERFACTUAL,
    )
    log.info("observe_boot", extra={"boot": runtime.redacted()})

    reconcile_log = runtime.partition.log_dir / _RECONCILE_LOG_NAME
    # P1-1/P1-5: observe's critical-alert sink → durable alerts.jsonl + NON-BLOCKING Telegram fan-out
    # (BackgroundNotifier daemon thread; the loop never blocks on network). Disabled-gracefully without
    # token/chat_id (no-op). Carries the AC-7 reload-health alert. timeout=4.0 bounds each background
    # POST under flush()'s 10s exit budget (a slow final send must finish before exit, not be lost).
    from stockbot.surface.delivery_receipt import make_delivery_receipt_sink

    notifier = BackgroundNotifier(
        TelegramNotifier.from_settings(settings, timeout=4.0),
        receipt=make_delivery_receipt_sink(
            runtime.partition.log_dir / "telegram_delivery_receipts.jsonl"
        ),
    )
    alert = make_alert_sink(
        durable_log=runtime.partition.log_dir / _ALERT_LOG_NAME,
        notify=notifier.send,
        logger=log,
    )
    # P2-6 quote-split (opt-in via KIS_QUOTE_* env): config errors fail-closed (operator just
    # edited env = the moment to fail loudly), but a TOTAL auth failure on the probe falls back
    # to single-key mode with a CRITICAL alert — a transient KIS outage must not kill the whole
    # observation day; the split silently OFF is observable (boot log + P2-7 counter).
    quote_stack = None
    try:
        quote_stack = build_quote_stack(settings, http=runtime.http, probe_auth=True)
    except KisAuthError as exc:
        log.error("quote_split_auth_failed_fallback_single_key", extra={"error": str(exc)})
        alert(
            "QUOTE-SPLIT auth failed (KIS_QUOTE_* credential) — observe falls back to the "
            "MAIN app key for this run (single-key polling; rate-limit relief OFF)"
        )
    if quote_stack is not None:
        log.info("quote_split_active", extra={"quote": quote_stack.redacted()})
    # S0D M-6: 보유(shadow) 심볼 악재 공시 즉시청산 — DART provider 를 **observe 세션 수명 1회** 생성.
    # dart_client 수명 계약(scan-run 단위) 완화 근거: ①corp_code 맵(수MB ZIP)은 세션 캐시가 목적에 부합
    # (폴마다 재생성 = 300s 마다 재다운로드) ②계약의 우려(_MAX_MAP_ATTEMPTS cap 소진 영구화)는 observe
    # 세션이 시간-유한(--max-runtime-sec/일일 재기동)이라 "한 세션 내 소진"으로 bounded — scan-run 과
    # 같은 의미론(윈도우만 김) ③cap 소진 시 get_assessment→None→no_data(발화 0) = 오청산 방향 아님.
    # DART_API_KEY 는 분석키(KIS-scope 아님 — security.md: discord/trader 어느 프로세스든 허용) —
    # 부재 시 공시 체크 비활성(honest log·관찰은 계속).
    news_monitor: NewsDisclosureMonitor | None = None
    if settings.get_bool("NEWS_INVALIDATION_ENABLED", True):
        _dart_key = settings.get("DART_API_KEY", "") or ""
        if _dart_key:

            def _dart_get_bytes(url: str, params: dict[str, str]) -> bytes:
                return httpx.get(url, params=params, timeout=30.0).content

            def _dart_get_json(url: str, params: dict[str, str]) -> dict:
                # httpx.Response.json() is typed Any (library boundary) — DartGetJson only
                # needs a JSON-object shape (Mapping[str, Any]), which a DART list endpoint
                # always returns.
                return cast("dict", httpx.get(url, params=params, timeout=30.0).json())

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
    # I4b-2c(§14): regime 소스를 KRX OpenAPI 264봉 백필로 승격(KIS ~100봉 → LABEL inert 해소). 키
    # (KRX_OPENAPI_KEY) 부재/warmup 미실행 → (None, None) → build_observe_runtime 이 기존 KIS 소스로
    # 폴백(fail-soft·회귀0). max_fetch 소값이라 콜드 캐시서도 tick 무블록(regime None=inert). 정책급→shadow.
    from stockbot.app.scan.live_providers import (
        build_krx_regime_feeds,
        build_sector_rs_lookup_for_session,
    )

    _krx_kospi_regime, _krx_kosdaq_regime = build_krx_regime_feeds(
        settings,
        kosdaq_index_iscd=(settings.get("KOSDAQ_INDEX_ISCD") or None),
    )
    # 상황인지 컨텍스트(flow_V2/manage/plan.md): 섹터 상대 RS lookup 을 최신 완료 세션 anchor 로 boot
    # 1회 build(전일 RS·day-cached). manage 시점 caller 가 심볼별 정규화해 exit_forecast sector_bias
    # 축으로 주입 → 애매한 결정 경계(손절 애매·불타기 여유)에서만 tiebuffer. fail-soft(None=inert).
    _sector_rs_lookup = build_sector_rs_lookup_for_session(
        utc_now(),
        settings.get("MARKET", "KR") or "KR",
        settings=settings,  # SH-8.15: 업종 분류 KIS 1차(마스터) — 이름 스윕용 quote client 조립
    )
    obs = build_observe_runtime(
        runtime,
        finding_sink=lambda rec: append_dated_jsonl(
            reconcile_log, rec
        ),  # D4 날짜파티션(at_utc 자기-라우팅)
        enable_kospi_regime=True,  # surfaces the BULL/SIDEWAYS/BEAR cohort LABEL (observability, not a gate)
        kospi_regime_feed=_krx_kospi_regime,  # I4b-2c: KRX 백필 소스(None=KIS 폴백)
        kosdaq_regime_feed=_krx_kosdaq_regime,
        sector_rs_lookup=_sector_rs_lookup,  # 슬라이스 A: 섹터 RS margin-tiebuffer(None=inert)
        # D-1: 해석 브리핑 경로(state root — 러너 _InterpretationScheduler 가 쓰는 파일).
        interpretation_path=(resolve_state_dir(settings) / INTERPRETATION_FILENAME),
        # R3: 표면 스냅샷(kr_flow_state 직독) — export 데몬이 쓰는 실파일. O-1: env 해석 =
        # resolve_observe_dir 단일 지점(writer·live order main 과 SAME — 리터럴 재해석 금지).
        surface_snapshot_path=_surface_snapshot_file(resolve_observe_dir(settings)),
        # 안 B(board별 레짐): KOSDAQ 지수코드(env) — 미주입/공백이면 None → KOSDAQ feed 미구성 → board
        # 라우팅이 KOSPI 폴백(현 거동 byte-identical). ⚠️ KIS KOSDAQ index_iscd 는 probe 미확정(코드 주석
        # _KOSDAQ_ISCD_PRIOR) — 확정 후 env KOSDAQ_INDEX_ISCD 로 주입해야 KOSDAQ 레짐이 실제 라우팅된다.
        kosdaq_index_iscd=(settings.get("KOSDAQ_INDEX_ISCD") or None),
        enable_live_indicators=True,  # D0-S4: live rvol → would_trigger parity with the order loop
        # (so faithful-shadow actually fires entries). rvol on the quote client; 1 daily fetch/symbol/day.
        with_depth=True,  # 슬라이스 2 호가 배선: FULL depth (price + orderbook = 2 KIS calls/snapshot) so
        # snapshot.bid/ask are live → spread_bps is derived → the universal spread_ok gate ACTUALLY
        # evaluates (was permanently NA → would_trigger 영구 False → 진입 0). This brings observe to
        # order_loop parity (order_loop already polls with_depth=True). The doubled call volume is
        # managed: (a) shadow mode runs observe ALONE (order_loop is OFF — restart_bot.sh MODE=shadow), so
        # no cross-process rate-limit contention; (b) quote-split (KIS_QUOTE_* → quote_stack) moves the
        # polling off the main key; (c) the scheduler budget is in SNAPSHOTS (each now = 2 calls), default
        # 8 → ~16 candidate calls/tick < order_loop's ~24, and the force-poll set is bounded by the
        # gross/heat commitment caps on ShadowBook (a fully-committed book can't grow the poll set without
        # limit). The
        # SEQUENTIAL per-call network latency is the actual pacing — each get_snapshot blocks — so the
        # only effect of doubling is a longer wall-clock cadence per tick (the inherent "2배" cost), not
        # an API-error storm; the per-key rate limiter is a REACTIVE backstop (proactive cap OFF by
        # default), not the primary throttle. An orderbook fetch gap leaves bid/ask None → spread_ok NA →
        # honest no-entry (fail-closed, never a fabricated spread).
        activation_params=load_activation_params(settings),
        quote_stack=quote_stack,
        enable_holiday_calendar=True,  # 2.6-① shadow entry/fill 을 거래일 캘린더로 게이트(휴장일 진입 날조 차단)
        # P1(flow/13 S00): 격리 전략 집합 — 미등록 id 는 boot fail-loud(오타=조용한 no-op 차단).
        disabled_strategies=parse_disabled_strategies(settings.get("STRATEGY_DISABLED")),
        # P2: graded conviction env(등급 임계·배수) — order_loop 과 SAME env(단일 소스).
        conviction_params=load_conviction_params(settings),
        loose_entry_params=load_loose_entry_params(settings),
        # P3: 컨텍스트 소프트 배수 env.
        size_mult_params=load_size_mult_params(settings),
        # S0D M-6: 보유 심볼 악재 공시 폴 게이트(위에서 구성 — None=비활성).
        news_monitor=news_monitor,
        # S0D X-A: 발화 틱 확인 게이트 env(order_loop 과 SAME env·단일 소스).
        entry_confirm_params=load_entry_confirm_params(settings),
        # S0D X-2: watcher chase R:R·상한가 NEAR env(order_loop 과 SAME env·단일 소스).
        watcher_params=load_watcher_params(settings),
        # L1-2: 참여율 상한 분모의 공식 거래대금 seam(order_loop 과 SAME 팩토리·판독 전용).
        official_turnover_lookup=build_official_turnover_lookup(settings),
    )

    # AC-4 adaptive poll scheduler (held across passes). The budget is max CANDIDATE *snapshots* per
    # cycle (current holdings are ALWAYS polled on top, so total snapshots = budget + #holdings — in
    # observe that is ~0-1); per-candidate cadence emerges from tier + KIS latency. Env unit = SNAPSHOTS
    # (each = 2 KIS calls now that with_depth=True), mirroring the order loop's
    # order loop과 같은 env 키를 쓴다.
    # F-7: 후보 폴 예산 = order_loop 과 SAME env(CANDIDATE_SNAPSHOTS_PER_TICK 단일 키·기본 8
    # 통일) — 예산이 갈리면(구 observe 8 vs order 12) live 틱이 구조적으로 더 길어 shadow 관측이
    # live 대비 신선 = prior 낙관 편향.
    # SH-2.5③(2026-07-19): 구 모드별 키(OBSERVE_CANDIDATE_SNAPSHOTS_PER_TICK·OBSERVE_CALLS_PER_TICK·
    # ORDER_CANDIDATE_SNAPSHOTS_PER_TICK) fallback 제거 — env/*.env 전수 0건을 owner 확인 후 삭제.
    # 예산 키는 이 공통 키 하나뿐이다(모드별 키가 살아 있으면 파리티가 조용히 깨진다).
    snapshots_per_tick = settings.get("CANDIDATE_SNAPSHOTS_PER_TICK") or "8"
    scheduler = ObserveScheduler(
        SchedulerParams(
            calls_per_tick=int(snapshots_per_tick),
            base_tick_sec=args.interval,
        ),
        jitter=default_jitter,
    )

    # AC-6: source candidates LIVE through the day (mirrors the order loop's C1a). The trader boots
    # once but the INTRADAY scan re-enqueues the scenario queue ~4x/session; a one-shot boot load
    # would pin observe to the 09:00 snapshot for 6.5h (ignoring rescans, observing expired scans) and
    # contaminate observation_history / the RG-M1 substrate. The reloader rehydrates the queue only on
    # a file change (cheap stat() otherwise) and run_observe_loop drops expired candidates each pass.
    state_root = settings.get("DATA_STATE_DIR", DATA_STATE_DIR) or DATA_STATE_DIR
    # DK-18 S2-①: band 전이 관측 원장을 이 러너의 mode 파티션(shadow=counterfactual)에 배선한다 —
    # reconcile_log 와 같은 파티션 log_dir 형제. 전이가 있을 때만 write(무전이 틱 I/O 0).
    candidate_reloader = ScenarioQueueReloader(
        settings,
        band_transition_sink=make_band_transition_sink(runtime.partition.log_dir),
    )
    shadow_approval_gate = ShadowApprovalGate(state_root)
    # Bridge the observation to the dashboard: project each pass into DashboardState and write the
    # ROOT DATA_STATE_DIR/dashboard.json (NOT the mode partition — the dashboard reads the root, same
    # as the orchestrator's write_dashboard). This lights up the live '트레이딩 루프 실시간' panel with
    # the per-candidate judgment/state/blocks instead of leaving it blank (the data was log-only).
    dashboard_path = Path(state_root) / "dashboard.json"
    # 2.6-⑥ kill-switch 파일(order_loop 과 동일 경로·구성). 매 패스 read_active(fail-safe) 로 재읽기 — 같은
    # 파일을 order_loop/discord/operator 가 공유. observe(shadow)도 kill 을 관측해 대시보드 표시 + 진입 게이트 반영.
    _kill_switch_path = (Path(state_root) / "kill_switch.json").resolve()
    # P1-2: per-pass liveness heartbeat at <DATA_STATE_DIR>/heartbeat_observe.json (shared root).
    availability_root = runtime.partition.log_dir
    heartbeat = make_heartbeat_writer(
        state_root,
        "observe",
        env=runtime.config.env,
        availability_root=availability_root,
    )
    from stockbot.app.runtime.availability import (
        AvailabilityInputs,
        write_availability_inputs,
    )

    def _write_availability(report: ObserveReport, completed_at: datetime) -> None:
        from stockbot.app.runtime.runtime_manifest import (
            DESIRED_RUNNING,
            read_runtime_manifest,
        )

        active_manifest = read_runtime_manifest(state_root)
        if (
            active_manifest is None
            or active_manifest.pid != os.getpid()
            or active_manifest.desired_state != DESIRED_RUNNING
        ):
            return
        write_availability_inputs(
            availability_root,
            "observe",
            AvailabilityInputs(
                latest_data_at_utc=report.oldest_snapshot_at_utc,
                reconcile_completed_at_utc=completed_at.astimezone(UTC).isoformat(),
                reconcile_blocking_count=report.reconcile_blocking_count,
                reconcile_divergence_count=report.reconcile_divergence_count,
                order_attempts=report.orders_submitted,
                outstanding_orders=report.outstanding_orders,
                order_rtt_ms=(),
                order_telemetry_complete=(
                    report.orders_submitted == 0 and report.outstanding_orders is not None
                ),
                order_rtt_limit_ms=settings.get_float("ORDER_RTT_LIMIT_MS", 5_000.0),
            ),
            boot_id=active_manifest.boot_id,
        )

    # DASH-4: accumulate per-candidate '왜 진입 안 됐나' per trading day under
    # <state_root>/observation_history/<date>.json. Disk is the accumulator (load→update→save each
    # pass) so a restart resumes the day; multiple days build the time series the operator wants and
    # the cohort axis RG-M1 will read once enough days accrue.
    obs_history = ObservationHistoryStore(state_root)

    # 워치 스윕(owner 2026-07-19): 1h 로테이션 + |등락|≥임계 승격. env 노브 — 0 = off(무접촉).
    _sweep_interval = settings.get_float("WATCH_SWEEP_INTERVAL_MIN", 60.0)
    watch_sweeper = (
        WatchSweeper(
            state_dir=state_root,
            interval_min=_sweep_interval,
            promote_move_pct=settings.get_float("WATCH_PROMOTE_MOVE_PCT", 3.0),
            alert=alert,
        )
        if _sweep_interval > 0
        else None
    )

    def _write_dashboard(view: ObservePassView) -> None:
        now = utc_now_iso()
        # Project against the pass's ACTIVE candidate set (view.candidates = post reload+expiry, AC-6),
        # so an expired/dropped candidate is gone from the panel and history, not a stale carry-over.
        # Dashboard: the MERGED show-all projection (cached + fresh) so the panel shows every candidate
        # without flicker, tagged with tier + last-seen age (AC-4/AC-5).
        merged_state = build_observe_dashboard_state(
            view.merged,
            view.candidates,
            generated_at=now,
            age_by_symbol=view.age_by_symbol,
            load_failed=view.load_failed,  # P1-5: empty + load_failed → '고장 의심' note (not '정상 0건')
        )
        write_json(dashboard_path, merged_state.to_dict())
        # 라이브 시세 마크맵 영속(symbol→{price,at}) — surface_export 가 읽어 시나리오/워치리스트 행에
        # current_price 조인(대시보드 무키라 표면이 라이브 시세를 직접 못 조회 → 생산자가 스냅샷에 실어줌).
        # merged_state.watchlist 의 유한 current_price 만 기록(부재=정직한 blank). fail-soft: 마크맵 write
        # 실패가 매매 틱을 죽이지 않게 격리(stockbot/surface/dashboard/heartbeat 와 동일 원칙).
        try:
            # 워치 스윕 마크 병합(장중 저주기 관측) — 후보/감시 마크가 더 신선하므로 나중에 덮게 병합.
            marks = dict(watch_sweeper.marks()) if watch_sweeper is not None else {}
            # KP-3d: 포폴 목표·core 보유 심볼(스캔 후보가 아닐 수 있다) — 이 union 이 없으면 core
            # 적립 집행이 매일 no_live_mark 로 전멸한다. 아래 후보/시나리오 마크가 더 신선하므로
            # **먼저** 병합해 겹치면 그쪽이 덮게 둔다(60초 폴 캐시 · portfolio_marks 참조).
            marks.update(
                portfolio_marks(
                    obs,
                    ledger_dir=runtime.partition.log_dir.parent,
                    mode=runtime.partition.mode.value,
                    now_iso=now,
                )
            )
            # 시나리오 감시 마크(항상-폴) — 후보 마크보다 먼저 병합(겹치면 후보 최신값이 덮음).
            marks.update(
                {sym: {"price": float(px), "at": now} for sym, px in view.scenario_marks.items()}
            )
            marks.update(
                {
                    wv.symbol: {"price": float(wv.current_price), "at": now}
                    for wv in merged_state.watchlist
                    if wv.current_price is not None and math.isfinite(wv.current_price)
                }
            )
            write_json(
                marks_path(state_root), {"version": 1, "generated_at_utc": now, "marks": marks}
            )
        except Exception as exc:
            log.debug("marks_write_failed", extra={"error": repr(exc)})
        # observation_history: accumulate ONLY the FRESH candidates this pass — the priced + dry-run-
        # evaluated polls (a price-less fetch gap has no decision to record, so it is honestly not
        # counted). Never cached repaints, so 'passes' / reason counts never inflate for symbols not
        # re-read this cycle.
        fresh_state = build_observe_dashboard_state(
            view.fresh,
            view.candidates,
            generated_at=now,
        )
        trading_date = market_trading_date("KR")
        day = update_observation_day(
            obs_history.load(trading_date),
            fresh_state.watchlist,
            trading_date=trading_date,
            now_utc=now,
        )
        obs_history.save(trading_date, day)

    # D0 faithful-shadow book: drives the counterfactual entry→manage→exit lifecycle off each pass's
    # would_trigger verdicts at observed prices and journals TradeEvents to the counterfactual
    # partition. ZERO orders. manage params mirror the order loop's env-tuned ManageParams (same
    # stop_hit/tp1/tp2/trail behaviour); the nominal R budget is a measurement knob (cohort metrics are
    # R-multiple / scale-invariant). Env-tunable; defaults = order-loop default behaviour.
    # O-7 2단계: 공통 28필드 = load_manage_params(order 와 같은 함수). M-9 RISK_CUT_* 3노브만
    # shadow 전용 오버레이 — live 는 risk_cut_done 영속 미배선이라 env 승계 금지(§3-J·기본 OFF·
    # owner 가 shadow A/B 로 켜는 노브. live 배선 = PLAN Phase L risk_cut_done 항목 귀속).
    _mp_shared = load_manage_params(settings)
    shadow_manage_params = replace(
        _mp_shared,
        risk_cut_enabled=settings.get_bool("RISK_CUT_ENABLED", _mp_shared.risk_cut_enabled),
        risk_cut_trigger_frac=settings.get_float(
            "RISK_CUT_TRIGGER_FRAC", _mp_shared.risk_cut_trigger_frac
        ),
        risk_cut_frac=settings.get_float("RISK_CUT_FRAC", _mp_shared.risk_cut_frac),
    )
    # 2.6-④ stop-source parity: order_loop 과 동일한 SizingParams(SIZING_* env) 로 ATR sizer stop 도출(order_loop.py:
    # 3941-3949 동일 빌드) → shadow 의 per_share_risk(cohort R 분모)가 실거래와 일치(scenario_stop 발산 해소).
    # O-7: SIZING/STOP env 파싱 = 공유 로더 단일 지점(order main 과 같은 함수 — 드리프트 불가).
    shadow_sizing = load_shadow_sizing_context(settings)
    shadow_sizing_params = shadow_sizing.sizing_params
    # 포트폴리오 자본보존 4축(daily/DD/gross/heat) env 판독 — order_loop·US shadow 와 같은 SSOT 로더.
    _portfolio_limits = load_portfolio_risk_limits(settings)
    _retest = load_retest_knobs(settings)
    policy_lineage = resolve_policy_lineage(
        settings,
        state_root,
        code_fingerprint=current_code_fingerprint(),
        now_iso=utc_now_iso(),
        # L1-4: env 뿐 아니라 **적용 임계**(재교정 하한·참여율 상한)로 코호트를 가른다.
        applied_policy=applied_liquidity_policy(settings),
    )

    # DK-8: 외부 컨텍스트 counterfactual 스탬프 생산자(관측 전용). order_loop 진입 결정과 **같은 헬퍼**
    # (stockbot.app.runtime.external_context_stamp — 스탬프 키 SSOT)로 만들어 shadow 진입 provenance 에
    # additive 로 싣는다: prov → ENTRY_SNAPSHOT feature_snapshot["entry_meta"]["external_context"].
    # 오늘 실제 진입을 만드는 경로가 이 shadow 경로라, 이 배선이 없으면 counterfactual 근거가 진입
    # 1건 단위로 남지 않는다. mode = 이 런의 실제 파티션 모드(counterfactual — 새 문자열 발명 없음)라
    # decide_external_context_entry 는 applied_to_entry=False(관측)만 낸다. 번들 문서 부재/파손 =
    # None(스탬프 생략·honest 결측). 진입 여부·수량·가격 무영향.
    def _shadow_external_context_stamp(symbol: str) -> dict[str, object] | None:
        # market = 이 루프의 시장 축(KR shadow). 번들 문서는 KR·US 평면 dict 라 축을 넘겨야
        # 심볼 충돌 시 다른 시장 번들이 근거로 각인되지 않는다(safety-auditor S3-3).
        return external_context_entry_stamp(
            state_root, mode=runtime.mode.value, symbol=symbol, market=MARKET_KR,
        )

    # SH-9.2⑥: 이벤트 창 would-block 기록(관측 전용·order 진입 경로와 **같은 헬퍼**). 심볼 인자가
    # 없는 이유 = DAY_LEVEL 축이라 그 시각 시장 전체에 하나다. 시각은 스탬프 생산자가 호출 시점
    # 벽시계를 읽는다(book 의 provenance 조립에는 tick now 가 안 내려온다) — 창은 시간 단위라
    # 틱 내 밀리초 오차는 판정을 바꾸지 않는다. 원장 부재/판독 실패도 사유를 실은 스탬프로 남는다.
    def _shadow_event_window_stamp() -> dict[str, object] | None:
        return event_window_entry_stamp(state_root, market=MARKET_KR)

    def _new_shadow_book(log_dir: Path, run_id: str) -> ShadowBook:
        """Build every experimental book from the same risk/manage/fill policy contract."""
        return ShadowBook(
            log_dir,  # <root>/counterfactual/ — disjoint from paper (firewall)
            run_id=run_id,
            risk_budget_krw=shadow_sizing.risk_budget_krw,
            # SH-10: 관리·청산 세션 게이트의 휴장 달력 — obs 의 entry 게이트와 같은 KrTradingCalendar 를
            # 공유(휴장 판정 이원화 금지). observe_loop 호출자 게이트와 2겹 방어.
            trading_calendar=obs.trading_calendar,
            # R1(owner 2026-07-19): 자본-보존 한도(daily/DD) = record 기본(would-have-halted 측정만·관측
            # 무절단). enforce 로 되돌리려면 env SHADOW_CAPITAL_HALT_MODE=enforce.
            capital_halt_mode=(settings.get("SHADOW_CAPITAL_HALT_MODE", "record") or "record")
            .strip()
            .lower(),
            manage_params=shadow_manage_params,
            # D4 날짜파티션: counterfactual trade_events 를 trade_events-<date>.jsonl 로(닫힌 날짜 immutable).
            # session_date = run 의 KR trading_date(_write_dashboard 의 market_trading_date("KR") 와 동일 소스).
            session_date=market_trading_date("KR"),
            # PULLBACK_LIMIT resting-limit stale horizon (MODEL parameter — not a verified KIS lifetime;
            # order_loop's true resting/expiry L3 is probe-gated). Reaps an unfilled limit by session end so
            # it neither occupies a gross/dedup slot forever nor survives (D7) into the next day to fill at a
            # stale anchor.
            limit_timeout_sec=settings.get_float(
                "SHADOW_LIMIT_TIMEOUT_SEC", DEFAULT_SHADOW_LIMIT_TIMEOUT_SEC
            ),
            # 실거래 충실 slippage(2.6-③): MARKET 체결(IMMEDIATE 진입·청산 SELL)을 관측가보다 불리하게 — net-R 이
            # 실거래를 예측해야 소액 실계좌 전환 결정이 건전(원칙 G). 기본 ON(SHADOW_APPLY_SLIPPAGE=0 으로 OFF 가능).
            apply_slippage=settings.get_bool("SHADOW_APPLY_SLIPPAGE", True),
            # 2.6-④ stop-source: order_loop 과 동일 ATR sizer stop(scenario_stop 아님) → cohort R 분모 일치.
            sizing_params=shadow_sizing_params,
            # P0-1(2.7 잔여): order_loop 진입 게이트 미러 — SAME env + RiskParams default 로
            # daily-loss/cumulative-DD/gross/heat 를 shadow 진입에도 적용(net-R 낙관 편향 제거·
            # faithful-shadow). 4축 env 판독 SSOT = ``load_portfolio_risk_limits``(US shadow 등록
            # 게이트가 같은 함수를 쓴다 — 단일 장부의 한도가 시장별로 갈리지 않게).
            daily_loss_limit_pct=_portfolio_limits.daily_loss_limit_pct,
            cumulative_drawdown_limit_pct=_portfolio_limits.cumulative_drawdown_limit_pct,
            max_gross_exposure_pct=_portfolio_limits.max_gross_exposure_pct,
            portfolio_heat_limit_pct=_portfolio_limits.portfolio_heat_limit_pct,
            # F-3(PLAN §6-1) 동시 보유 수 캡 미러 — order_loop 과 SAME env(MAX_POSITIONS·F-7 파리티).
            # 미설정 -> None(off·구 거동). 설정 -> RiskParams 가 int>=1 을 boot fail-loud 검증.
            max_positions=(
                settings.get_int("MAX_POSITIONS", 0)
                if settings.get("MAX_POSITIONS") is not None
                else None
            ),
            # S2-1/F-2 미러 — order_loop 과 SAME env(STALE_PROTECTION_MAX_AGE_SEC) = 나이 게이트 단일
            # 소스(F-7 파리티·재검수 item5 드리프트 해소). <=0 = off(None) — live 와 동일 매핑.
            # 기본 = DEFAULT_MAX_SNAPSHOT_AGE_SEC(120.0·차단 on — order_loop 과 같은 상수. 순환 import
            # 로 StaleProtectionParams 를 직접 참조할 수 없어 공통 기저 상수가 SSOT).
            max_snapshot_age_sec=(
                None
                if (
                    _age := settings.get_float(
                        "STALE_PROTECTION_MAX_AGE_SEC",
                        DEFAULT_MAX_SNAPSHOT_AGE_SEC,
                    )
                )
                <= 0
                else _age  # off = 명시적 <=0 만. nan/inf 통과 → ShadowBook 검증 fail-loud(live 동형)
            ),
            # F-7: unpriced flatten 유예 — order_loop 과 SAME env(STALE_PROTECTION_GRACE_SEC·F-6 초 축).
            unpriced_grace_sec=settings.get_float("STALE_PROTECTION_GRACE_SEC", 60.0),
            # S0D Phase0 P0-4: 손절폭 상한 미러 — order_loop 과 SAME env(MAX_STOP_PCT_SWING).
            max_stop_pct_swing=settings.get_float(
                "MAX_STOP_PCT_SWING", RiskParams().max_stop_pct_swing
            ),
            # S0D Phase2 T-3: 최소 R:R 미러 — order_loop 과 SAME env(MIN_RR_SWING).
            min_rr_swing=settings.get_float("MIN_RR_SWING", RiskParams().min_rr_swing),
            # S0D-D1: 선제 손절 게이트(구조 붕괴 확정 시 스톱 前 청산). order_loop 과 SAME env.
            anticipatory_params=load_anticipatory_params(settings),  # O-7 공유 로더
            # S0D M-6: 보유 중 악재 공시 즉시청산 게이트(폴 자체는 news_monitor 가 간격 제어). 기본 =
            # 화이트리스트 매칭 발화(warn 등급 유증/감자 포함 — [E4] 스펙); BLOCK_GRADE_ONLY=1 이면 block
            # 등급(상폐/횡령/감사거절/부도/거래정지)만으로 보수 축소.
            news_invalidation_params=load_news_invalidation_params(settings),  # O-7 공유 로더
            # S0D-D3/P0-2: 사다리 배분(TRANCHE_SPLIT 50/50·비증가)·앞당김 rvol·구조 버퍼(STOP_BUFFER_ATR
            # SAME env — sizing 과 단일소스). 사다리는 sizing_params 주입(=nominal equity) 시만 조립됨.
            ladder_params=load_ladder_params(
                settings
            ),  # O-7 공유 로더(STOP_BUFFER_ATR = sizing 과 SAME env)
            # S0D X-4: 대기주문 reap 강화 임계(prior-first·env). VOLUME_GONE floor·SUPPORT_LOST 버퍼
            # (primitive·M-8 종가판 귀속). __post_init__ finite 검증 → boot fail-loud.
            reap_params=ReapParams(
                support_lost_buffer_pct=settings.get_float(
                    "REAP_SUPPORT_LOST_BUFFER_PCT", ReapParams().support_lost_buffer_pct
                ),
                rvol_floor=settings.get_float("REAP_RVOL_FLOOR", ReapParams().rvol_floor),
            ),
            # S0D M-5: breakout chase-강등 QUEUE 후보의 2-leg 리테스트 사다리 스위치. 기본 True(prior-first·
            # owner 정책 "계획된 물타기 허용"). False = 격리(비 breakout 눌림 사다리는 무영향).
            breakout_ladder_enabled=settings.get_bool("BREAKOUT_LADDER_ENABLED", True),
            # S0D M-8: 레벨 이탈 종가확정 게이트(윈도우 15:20·break 버퍼 0.5% prior). CLOSE_CONFIRM_WINDOW(HHMM)·
            # CLOSE_BREAK_BUF_PCT env. parse 가 형식/범위 검증(boot fail-loud). 스윙 보유의 구조 이탈을 마감
            # 확정가로 판정 → 전량 청산(anticipatory 병행). buffer=prior 유지(env 미설정 시 CloseConfirmParams 기본).
            close_confirm_params=parse_close_confirm_params(
                settings.get("CLOSE_CONFIRM_WINDOW"),
                settings.get_float("CLOSE_BREAK_BUF_PCT", CloseConfirmParams().break_buffer_pct),
            ),
            # S0D 사다리 동적 leg 배치 스위치. 기본 True(prior-first·owner 정책 "계획된 물타기 허용" — 종목별
            # 구조·ATR 조건부 leg 좌표). False = 전 종목 구좌표(완전 구거동). placement None 이면 자동 구좌표 폴백
            # 이라 부진 시 격리(진입 기회 상실 0). shadow-only(order_loop 무접촉).
            dynamic_placement_enabled=settings.get_bool("LADDER_DYNAMIC_PLACEMENT", True),
            policy_lineage=policy_lineage,
            # DK-8: 관측 전용 스탬프 생산자(위 closure). book 은 이 값을 판정에 쓰지 않는다.
            external_context_stamp=_shadow_external_context_stamp,
            event_window_stamp=_shadow_event_window_stamp,
        )

    shadow_book = _new_shadow_book(runtime.partition.log_dir, runtime.run_id)
    shadow_comparison_books = tuple(
        ShadowComparisonRuntime(
            arm=arm,
            book=_new_shadow_book(
                arm_dir := shadow_comparison_book_dir(runtime.partition.log_dir, arm.value),
                f"{runtime.run_id}-arm-{arm_dir.name}",
            ),
            approval_gate=ShadowComparisonGate(
                state_root,
                arm=arm,
                claims_dir=arm_dir,
            ),
        )
        for arm in SHADOW_COMPARISON_ARMS
    )

    # S5-4 step4 boot reconcile: ShadowBook._restore() 로 복원된 반사실 포지션과 ENTERED_* 큐 레코드를 대조
    # — 일치=handoff(evict), 불일치(fired인데 포지션 없음)=경보+수동검토(재발주 금지). shadow_book 이 이미
    # 포지션을 복원한 뒤 실행(그렇지 않으면 false-orphan). live order boot 의 reconcile 과 대칭.
    # 실보유와 미체결 제출은 의미가 다르다. pending/plan 을 실포지션으로 넘기면 SUBMITTED 를 MANAGED 로
    # 조기 제거하므로 별도 집합으로 대조한다.
    candidate_reloader.reconcile_pending(
        frozenset(shadow_book.open_symbols()),
        submitted_symbols=frozenset(shadow_book.pending_symbols() + shadow_book.plan_symbols()),
        now=utc_now(),
        alert=alert,
    )

    # R7-D1: calm shadow-transition pushes (진입/청산/부분청산/상태변화) → non-blocking Telegram with a
    # [SHADOW] prefix so the operator can tell a counterfactual event from a live-account one. Distinct
    # from the CRITICAL alert channel (never touches alerts.jsonl); disabled-gracefully with the notifier
    # (send() no-op when token/chat_id absent). Fail-soft — a notify outage can never crash the observe
    # pass (safe_fire at the call site + this try/except; the durable trade_events already persisted).
    def _notify_shadow_transition(message: str) -> None:
        log.info("shadow_transition", extra={"transition": message})
        try:
            notifier.send(f"[SHADOW]\n{message}")
        except Exception as exc:  # a calm notification must never propagate into the observe loop
            log.error("shadow_transition_notify_failed", extra={"error": type(exc).__name__})

    # 세션 인지 절전(owner 2026-08-01 "주말에는 계속 실시간 데이터 안가져와도되는거 아니야?"):
    # KR 세션이 닫힌 동안 패스 **간격만** 늘린다(로직 무접촉). 휴장일 판정은 이미 조립된 거래일
    # 캘린더(obs.trading_calendar — KIS·day-cached·모름이면 요일 폴백)를 재사용한다(이원화 0).
    idle_plan_fn = load_idle_policy(settings, kr_calendar=obs.trading_calendar)
    idle_tick_sec = load_idle_tick_sec(settings, floor=args.interval)

    run_observe_loop(
        runtime,
        obs,
        # STR-2: KR 진입 게이트의 US 항 — US 섀도우 장부 + USD/KRW 를 패스마다 1회 판독한다
        # (US 등록 게이트가 KR 장부를 읽는 것의 역방향. 같은 (장부, FX) 입력 → 같은 판정식).
        us_side_source=make_us_side_source(settings),
        max_passes=args.max_passes,
        interval_sec=args.interval,
        idle_plan_fn=idle_plan_fn,
        idle_tick_sec=idle_tick_sec,
        dashboard_sink=_write_dashboard,
        notify_transition=_notify_shadow_transition,  # R7-D1: shadow 전이 → [SHADOW] Telegram push
        scheduler=scheduler,
        max_runtime_sec=args.max_runtime_sec,
        candidate_reloader=candidate_reloader.current,
        reloader_failed=candidate_reloader.last_load_failed,  # P1-5: sustained-failure health alert
        # EB-6/7: EntryBand advance 파리티(order_loop 와 SAME). WAIT 는 기본 ON(별도 env 없음).
        band_advance_enabled=settings.get_bool("ENTRY_BAND_ADVANCE_ENABLED", True),
        band_wait_enabled=True,
        # C1c: 리테스트 래치 = 매매 루프 기본 경로(EntryBand 동형·default ON). opt-out only.
        # C1c 리테스트 5노브: O-7 공유 로더(RetestKnobs — order 와 같은 파싱·clamp 단일 지점).
        retest_latch_enabled=_retest.latch_enabled,
        retest_buffer_pct=_retest.buffer_pct,
        retest_tol_pct=_retest.tol_pct,
        retest_hold_n=_retest.hold_n,
        retest_wick_body_ratio=_retest.wick_body_ratio,
        # S5-4 큐 진입 원장: SAME reloader 인스턴스(current 와 동일 store·side-map 단일 소스) — observe_once
        # 가 fire-after-save·advance·handoff 에 사용(shadow, live order_loop 과 대칭).
        entry_ledger=candidate_reloader,
        shadow_approval_gate=shadow_approval_gate,
        alert=alert,  # P1-1/P1-5: → durable log + Telegram
        heartbeat=heartbeat,  # P1-2: per-pass liveness stamp
        availability_sink=_write_availability,
        shadow_book=shadow_book,  # D0: counterfactual lifecycle (no orders)
        shadow_comparison_books=shadow_comparison_books,  # Task 6: 독립 자본 LLM 비교 2-arm
        # 2.6-⑥ kill-switch 소스 배선: order_loop(order_loop.py:3442)처럼 매 패스 kill_switch.json 을 fail-safe
        # 재읽기 → 대시보드 kill 표시 + shadow 진입 게이트(would_trigger 의 gate_allowed)가 실제 kill 을 반영.
        # 이전엔 main 이 콜러블을 안 넘겨 default lambda:False → kill 영구 무시(plumb 됐으나 inert·deep-review MAJOR).
        kill_switch_active=lambda: read_active(_kill_switch_path),
        # B-2 운영자 진입 pause — kill 동형(매 패스 fail-safe 재읽기·손상=paused 보수). EXIT 무접촉.
        entry_paused=lambda: read_pause_active(entry_pause_path(state_root)),
        # B-4 운영자 조작 마커(manual_exit) 드레인 디렉토리 — 대시보드 write → 여기서 소비.
        control_requests=control_requests_dir(state_root),
        watch_sweeper=watch_sweeper,  # 워치 스윕+승격(env WATCH_SWEEP_INTERVAL_MIN=0 이면 None)
    )
    # P1-1: flush the background Telegram queue before exit so a final enqueued alert is delivered
    # (10s budget > the 4s per-send timeout so an in-flight send completes before the process exits).
    notifier.flush(timeout=10.0)


if __name__ == "__main__":
    main()
