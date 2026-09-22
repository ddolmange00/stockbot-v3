"""US 라이브 주문 러너 v1 (U5) — OSM·client·reconciler·churn·현금원장·daily-loss kill 통합.

★ KR ``trade/infra/runtime/order_loop.py``(라이브 안전코어·FORBIDDEN)의 **충실한 US 미러**(us_flow/
execute/plan.md). V2 postmortem(rt_cd=0 을 체결로 오인 → -15.9% DD)을 구조로 재발 불가하게 만든 execute
5모듈을 하나의 라이브 실행 루프로 배선한다. **전부 게이트 뒤**: UsKisOrderClient 구성이 이미
``prod ∧ ENABLE_TRADING ∧ CONFIRM_LIVE`` 를 강제(fail-closed) → shadow(paper)에선 러너가 발주 클라이언트를
**구성조차 못 하고 exit≠0**. 오프라인/테스트는 클라이언트를 주입해 구동(실 브로커 콜 0).

틱 순서(KR 미러·researcher 2026-07-13 지도):
  1. SYNC/reconcile — ccnl 체결 델타 → OSM+현금원장+포지션, nccs 미체결 대조 → UNKNOWN, ccnl 진실로
     resolve(F4 cum 정합). 발주 응답이 아니라 **여기서만** FILL 이 흘러든다(postmortem).
  2. ASSESS — 실계좌 잔고 없이 원장 equity 로 daily-loss(anchor 분모) breach + DD(HWM) **경고** 판정
     (파일 미접촉). STR-5: DD 는 진입을 막지 않는다 — 경고 + 회고 의제 원장(KR 과 같은 단일 규칙).
  3. MANAGE/EXIT — 합성 stop(시장가 매도 부재 → marketable limit)·target·time-stop 매도 + 무효화된
     resting BUY 취소. 청산은 kill/breach 로 게이트하지 않음(EXIT-always 불변식).
  4. ENTRY — kill/breach/BLOCKING 없고 BP 충분하면 시나리오 등록 → churn 게이트 → resting BUY limit 제출.
     **submit 예외 → OSM UNKNOWN(BLOCKING)·reconcile 소유**(never assume flat — KR MAJOR-2).
루프(run_us_order_loop)가 kill 재읽기·auto-kill·durable persist 소유. OSM 은 ephemeral(재시작 fresh) —
durability 는 durable state(working_orders·positions) + 현금원장이 소유. boot 는 귀속불가=HALT(fail-closed).
"""
from __future__ import annotations

import logging
import sys
import time
import uuid
from collections.abc import Callable
from dataclasses import dataclass, field
from datetime import UTC, datetime
from pathlib import Path
from typing import Any

import httpx

from stockbot.app.us_scan_runner import env_float, env_int, resolve_env_file
from stockbot.execution.us_fill_reconcile import apply_fills, reconcile_open_orders
from stockbot.execution.us_kis_order_client import UsKisOrderClient, UsOrderType, order_excd
from stockbot.execution.us_order_churn import ChurnGuard
from stockbot.execution.us_order_query import (
    fetch_fills,
    fetch_holdings,
    fetch_open_orders,
)
from stockbot.execution.us_order_state import UsOrderEvent, UsOrderState, UsOrderStateMachine
from stockbot.execution.us_shadow_book import market_from_excd
from stockbot.learning.us_trade_journal import UsTradeJournalWriter
from stockbot.markets.us.calendar.us_calendar import (
    US_MARKET,
    UsTradingCalendar,
    add_trading_days,
)
from stockbot.markets.us.calendar.us_session import UsSessionPhase
from stockbot.markets.us.sources.kis_us_quote_feed import fetch_us_quote
from stockbot.markets.us.us_cost_model import (
    UsCostModel,
    buy_cost_usd,
    realized_net_usd,
    sell_cost_usd,
)
from stockbot.markets.us.us_market_clock import us_phase
from stockbot.portfolio.us_cash_ledger import UsCashLedger
from stockbot.risk.kill_switch import KillSwitch, read_active, release_at_market_open
from stockbot.risk.review_agenda import (
    KIND_CUMULATIVE_DRAWDOWN,
    ReviewAgendaLedger,
    ReviewAgendaRecord,
)
from stockbot.risk.risk_engine import load_portfolio_risk_limits
from stockbot.scenario.us_scenario import UsShadowSizing, build_us_scenarios
from stockbot.shared.contracts.candidate_schema import parse_candidate_file
from stockbot.shared.contracts.trade_journal import (
    ClosedOutcome,
    EntrySnapshot,
    ExitReason,
    ExitTier,
    Market,
    TradeEvent,
    TradeEventType,
    TradeSide,
)
from stockbot.shared.kis.auth import KisTokenManager, token_cache_path
from stockbot.shared.kis.client import KisReadOnlyClient
from stockbot.shared.kis.config import from_settings
from stockbot.shared.kis.rate_limiter import parse_calls_per_sec, shared_limiter
from stockbot.shared.paths import DATA_STATE_DIR
from stockbot.shared.us_paths import US_DATA_LEDGER_DIR, US_DATA_OBSERVE_DIR, US_DATA_STATE_DIR
from stockbot.shared.utils.atomic_json import read_json_or_none, write_json
from stockbot.shared.utils.env_loader import Settings, TraderEnvGuard, load_env
from stockbot.shared.utils.time_utils import market_trading_date, utc_now_iso

logger = logging.getLogger(__name__)

US_RUNNER_STATE_FILENAME = "us_order_runner.json"
US_CASH_LEDGER_FILENAME = "us_cash_ledger.json"
US_KILL_SWITCH_FILENAME = "kill_switch.json"

_SIDE_BUY = "BUY"
_SIDE_SELL = "SELL"


class UsOrderLoopHalt(Exception):
    """부트 리컨사일이 귀속불가 재고/유령 주문을 발견 — 매매 시작 자체 차단(fail-closed·§6-3)."""


# ── durable state ────────────────────────────────────────────────────────────────


@dataclass
class UsWorkingOrder:
    """제출된(또는 제출 시도된) 주문 1건의 durable intent — OSM 재구성·reconcile·포지션 귀속 축.

    OSM 은 ephemeral 이라 재시작 시 이 durable 기록에서 상태를 복원한다. ``cum`` = 마지막 관측 누적체결
    (재시작 후 OSM cum 복원 + 브로커 델타 재계산 축)."""

    order_id: str
    symbol: str
    side: str            # BUY | SELL
    plan_id: str
    leg_index: int
    target_qty: int
    limit_price: float
    excd: str            # 주문계 코드(NASD/NYSE/AMEX)
    plan_stop: float     # BUY: 무효화·포지션 stop 시드 / SELL: 0
    target: float
    time_stop_sessions: int
    strategy_id: str
    playbook: str
    trading_date: str
    submitted_ts: str
    cum: int = 0

    def to_dict(self) -> dict[str, Any]:
        return dict(self.__dict__)

    @classmethod
    def from_dict(cls, d: dict[str, Any]) -> UsWorkingOrder:
        return cls(**{k: d[k] for k in cls.__dataclass_fields__ if k in d})


@dataclass
class UsLivePosition:
    """브로커 체결로 열린 라이브 롱. stop 은 올리기만(불변식). shadow 미러이되 fill 소스가 ccnl 진실."""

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
    last_price: float = 0.0
    last_quote_trading_date: str = ""

    def to_dict(self) -> dict[str, Any]:
        return dict(self.__dict__)

    @classmethod
    def from_dict(cls, d: dict[str, Any]) -> UsLivePosition:
        return cls(**{k: d[k] for k in cls.__dataclass_fields__ if k in d})


@dataclass
class UsOrderRunnerState:
    """durable 러너 상태(crash-only). working_orders + positions + 실현손익 누계. 현금원장은 별도 파일."""

    path: Path
    working_orders: dict[str, UsWorkingOrder] = field(default_factory=dict)
    positions: dict[str, UsLivePosition] = field(default_factory=dict)
    realized_net_usd_total: float = 0.0

    def __post_init__(self) -> None:
        self.path = Path(self.path)

    @classmethod
    def load(cls, path: str | Path) -> UsOrderRunnerState:
        p = Path(path)
        try:
            doc = read_json_or_none(p)
        except (OSError, ValueError) as exc:
            raise RuntimeError(f"us_order_runner state 손상 — 수동 확인 필요: {exc}") from exc
        st = cls(path=p)
        if doc is None:
            return st
        st.working_orders = {
            oid: UsWorkingOrder.from_dict(d)
            for oid, d in (doc.get("working_orders") or {}).items()
        }
        st.positions = {
            sym: UsLivePosition.from_dict(d)
            for sym, d in (doc.get("positions") or {}).items()
        }
        total = doc.get("realized_net_usd_total", 0.0)
        st.realized_net_usd_total = float(total) if isinstance(total, (int, float)) else 0.0
        return st

    def persist(self) -> None:
        write_json(self.path, {
            "schema_version": "us_order_runner.v1",
            "working_orders": {oid: wo.to_dict() for oid, wo in self.working_orders.items()},
            "positions": {sym: p.to_dict() for sym, p in self.positions.items()},
            "realized_net_usd_total": self.realized_net_usd_total,
        })

    # 포트폴리오 노출(거버너 — shadow book 동형): 포지션 + resting BUY 잠재 노출.
    def gross_notional_usd(self) -> float:
        open_notional = sum(p.qty * p.avg_price for p in self.positions.values())
        pending = sum(
            (wo.target_qty - wo.cum) * wo.limit_price
            for wo in self.working_orders.values() if wo.side == _SIDE_BUY
        )
        return open_notional + pending

    def aggregate_open_risk_usd(self) -> float:
        open_risk = sum(p.qty * max(0.0, p.avg_price - p.stop) for p in self.positions.values())
        pending_risk = sum(
            (wo.target_qty - wo.cum) * max(0.0, wo.limit_price - wo.plan_stop)
            for wo in self.working_orders.values() if wo.side == _SIDE_BUY
        )
        return open_risk + pending_risk

    def has_working_sell(self, symbol: str) -> bool:
        return any(wo.symbol == symbol and wo.side == _SIDE_SELL
                   for wo in self.working_orders.values())

    def working_buys_for(self, symbol: str) -> list[UsWorkingOrder]:
        return [wo for wo in self.working_orders.values()
                if wo.symbol == symbol and wo.side == _SIDE_BUY]


# ── 클라이언트 조립(라이브 게이트) ────────────────────────────────────────────────


@dataclass(frozen=True)
class UsLiveClients:
    read: KisReadOnlyClient
    order: UsKisOrderClient
    cano: str
    acnt_pd: str


def build_us_order_clients(settings: Settings, *, http: httpx.Client | None = None) -> UsLiveClients:
    """account-capable prod read client + gated order client 조립(토큰·config 공유). 게이트 미충족은
    UsKisOrderClient 구성이 fail-closed(UsOrderGateError) — 러너 main 이 명시 로그 후 exit≠0."""
    from stockbot.shared.legacy_retirement import require_legacy_authority
    require_legacy_authority()
    config = from_settings(settings)  # paper|prod, fail-closed on env/URL
    client = http if http is not None else httpx.Client(timeout=10.0)
    state_root = settings.get("DATA_STATE_DIR", DATA_STATE_DIR) or DATA_STATE_DIR
    token_cache = token_cache_path(state_root, config.env, config.app_key, config.app_secret)
    token_manager = KisTokenManager(config, client, cache_path=token_cache)
    rate_limiter = shared_limiter(
        config.app_key,
        max_calls_per_sec=parse_calls_per_sec(settings.get("KIS_CALLS_PER_SEC")),
    )
    read = KisReadOnlyClient(config, token_manager, client, rate_limiter=rate_limiter)
    order = UsKisOrderClient(config, token_manager, client, rate_limiter=rate_limiter)  # 게이트 강제
    return UsLiveClients(read=read, order=order, cano=config.account_no, acnt_pd=config.account_pd)


# ── 부트 리컨사일(귀속불가=HALT·§6-3) ────────────────────────────────────────────


def us_boot_rehydrate_or_halt(
    osm: UsOrderStateMachine,
    state: UsOrderRunnerState,
    clients: UsLiveClients,
    *,
    local_yyyymmdd: str,
    at_utc: str,
) -> None:
    """durable working_orders → OSM 재구성 → 브로커 진실(ccnl 체결·nccs 미체결·잔고 보유)과 대조.

    v1 보수 정책(KR clamp/re-adopt 보다 엄격 — 라이브 미점화라 안전 우선): **어떤 불일치든 HALT**.
      - 브로커 nccs 에 있는데 durable working 에 없는 order = 유령 → HALT(운영자 triage).
      - 브로커 잔고 보유 수량 ≠ durable 포지션 수량(심볼별) = 귀속불가 → HALT.
    귀속 성공(durable=broker)만 재입양. ccnl 신규 체결은 reconcile 로 흡수(durable 반영 지연분 회복)."""
    # 1) OSM 재구성 — durable working 을 제출·접수·(부분)체결 상태로 replay.
    for wo in state.working_orders.values():
        osm.create(wo.order_id, wo.symbol, wo.target_qty)
        osm.apply(wo.order_id, UsOrderEvent.SUBMIT, at_utc=at_utc, detail="boot:replay")
        osm.apply(wo.order_id, UsOrderEvent.ACK, at_utc=at_utc, detail="boot:replay")
        if wo.cum > 0:
            osm.apply(wo.order_id, UsOrderEvent.FILL, at_utc=at_utc, fill_qty=wo.cum,
                      detail="boot:replay_cum")

    # 2) 브로커 진실 조회(read-only). 조회 실패는 raise(진실 없이 재입양 금지).
    open_orders = fetch_open_orders(clients.read, cano=clients.cano, acnt_prdt_cd=clients.acnt_pd)
    holdings = fetch_holdings(clients.read, cano=clients.cano, acnt_prdt_cd=clients.acnt_pd)

    # 3) 유령 주문 = HALT.
    tracked = set(state.working_orders)
    ghost_orders = {o.odno for o in open_orders} - tracked
    if ghost_orders:
        raise UsOrderLoopHalt(
            f"boot: 브로커 미체결에 durable 미추적 주문(유령) {sorted(ghost_orders)} — 운영자 triage"
        )

    # 4) 포지션 귀속 = 브로커 보유 vs durable 포지션 완전 일치 요구.
    broker_qty = {h.symbol: h.qty for h in holdings}
    durable_qty = {sym: p.qty for sym, p in state.positions.items()}
    mismatch = {
        sym for sym in set(broker_qty) | set(durable_qty)
        if broker_qty.get(sym, 0) != durable_qty.get(sym, 0)
    }
    if mismatch:
        raise UsOrderLoopHalt(
            f"boot: 포지션 귀속불가(브로커≠durable) {sorted(mismatch)} "
            f"broker={ {s: broker_qty.get(s, 0) for s in mismatch} } "
            f"durable={ {s: durable_qty.get(s, 0) for s in mismatch} } — HALT"
        )
    logger.info("us boot rehydrate OK: working=%d positions=%d", len(tracked), len(state.positions))


# ── 틱 서브루틴 ──────────────────────────────────────────────────────────────────


def _reconcile(
    osm: UsOrderStateMachine,
    state: UsOrderRunnerState,
    ledger: UsCashLedger,
    churn: ChurnGuard,
    clients: UsLiveClients,
    cost_model: UsCostModel,
    emit: Callable[[TradeEvent], Any],
    *,
    local_yyyymmdd: str,
    at_utc: str,
    trading_date: str,
) -> dict:
    """step1: ccnl 체결 진실 → OSM 델타 + 현금원장 + 포지션. nccs 대조 → UNKNOWN → ccnl 진실 resolve.

    ★ FILL 은 발주 응답이 아니라 여기서만 흘러든다. 델타 = OSM 누적 변화(권위) · 체결가 = ccnl 진실."""
    tracked = list(state.working_orders)
    prev_cum = {oid: osm.cum_filled(oid) for oid in tracked}

    fills = fetch_fills(clients.read, cano=clients.cano, acnt_prdt_cd=clients.acnt_pd,
                        start_yyyymmdd=local_yyyymmdd, end_yyyymmdd=local_yyyymmdd)
    apply_fills(osm, fills, at_utc=at_utc)  # ACKNOWLEDGED/PARTIAL/FILLED 구동(UNKNOWN 은 불가)
    open_orders = fetch_open_orders(clients.read, cano=clients.cano, acnt_prdt_cd=clients.acnt_pd)
    reconcile_open_orders(osm, set(tracked), open_orders, at_utc=at_utc)  # 사라진 working → UNKNOWN

    # UNKNOWN resolve(F4): ccnl 누적을 브로커 진실로 → cum 정합 후 terminal fate.
    ccnl_cum: dict[str, int] = {}
    price_by_odno: dict[str, float] = {}
    for f in fills:
        ccnl_cum[f.odno] = max(ccnl_cum.get(f.odno, 0), f.ccld_qty)
        if f.ccld_price > 0:
            price_by_odno[f.odno] = f.ccld_price
    broker_open = {o.odno for o in open_orders}  # 아직 broker 에 resting 인 주문(S2-1 가드)
    for oid in tracked:
        if osm.state_of(oid) is not UsOrderState.UNKNOWN:
            continue
        wo = state.working_orders[oid]
        broker_ccld = min(ccnl_cum.get(oid, 0), wo.target_qty)
        if oid in broker_open:
            # ★ S2-1: nccs 에 아직 있으면 terminal 로 조기 resolve 금지(cancel 미도달·false-unknown 등).
            # working 으로 재입양 — 여전히 추적/관리/재취소 가능. 조기 CANCELLED → naked resting 차단.
            resolve_to = (UsOrderState.PARTIALLY_FILLED if broker_ccld > 0
                          else UsOrderState.ACKNOWLEDGED)
        else:
            # nccs 에서 사라진 UNKNOWN = terminal: 전량이면 FILLED, 아니면(0/부분) CANCELLED
            # (부분체결분은 cum 에 진실로 보존·나머지는 취소된 것으로 확정).
            resolve_to = (UsOrderState.FILLED if broker_ccld >= wo.target_qty
                          else UsOrderState.CANCELLED)
        osm.resolve_from_broker(oid, broker_ccld_qty=broker_ccld, at_utc=at_utc,
                                resolve_to=resolve_to, detail="reconcile:resolve_unknown")

    # 세션 중 유령주문(S3-1): broker 에 있는데 우리가 안 추적하는 주문 = drop 된 submit·수동주문 등.
    # boot 은 유령을 HALT 하지만 세션 중은 로그만이었다 → 신규 진입 freeze 로 격상(tick 이 게이트).
    ghosts = sorted(broker_open - set(tracked))
    if ghosts:
        logger.critical("us reconcile: in-loop ghost orders (freeze entries): %s", ghosts)

    # 델타 회계 — OSM 누적 변화만큼 현금원장·포지션 반영(체결가 = ccnl 진실·미가용 시 limit 폴백).
    summary: dict = {"fills": [], "exits": [], "closed": [], "ghosts": ghosts}
    for oid in tracked:
        wo = state.working_orders[oid]
        new_cum = osm.cum_filled(oid)
        delta = new_cum - prev_cum[oid]
        wo.cum = new_cum
        if delta > 0:
            price = price_by_odno.get(oid, wo.limit_price)
            if wo.side == _SIDE_BUY:
                _apply_buy_fill(state, ledger, cost_model, emit, wo, delta, price,
                                now_iso=at_utc, trading_date=trading_date)
                summary["fills"].append(f"{wo.symbol} L{wo.leg_index}x{delta}@{price:.4f}")
            else:
                _apply_sell_fill(state, ledger, cost_model, emit, wo, delta, price, now_iso=at_utc)
                summary["exits"].append(f"{wo.symbol} sellx{delta}@{price:.4f}")

    # terminal working order 정리 + churn intent 해제(재계획 허용). ★ S2-2: release 키 = mark 키와
    # 동일 _churn_plan(plan_id, leg) — 비대칭이면 청산 실패 후 재청산이 duplicate 로 영구 차단됐다.
    for oid in tracked:
        if osm.state_of(oid) in _terminal_states():
            wo = state.working_orders.pop(oid, None)
            if wo is not None:
                churn.release_intent(wo.symbol, wo.side, _churn_plan(wo.plan_id, wo.leg_index))
    return summary


def _churn_plan(plan_id: str, leg_index: int) -> str:
    """churn intent 의 plan 부분 — allow/mark/release 3지점이 반드시 이 함수로 대칭 생성(S2-2)."""
    return f"{plan_id}#L{leg_index}"


def _terminal_states() -> frozenset[UsOrderState]:
    return frozenset({UsOrderState.FILLED, UsOrderState.CANCELLED, UsOrderState.REJECTED,
                      UsOrderState.EXPIRED, UsOrderState.FAILED_SAFE_MODE})


def _apply_buy_fill(
    state: UsOrderRunnerState, ledger: UsCashLedger, cost_model: UsCostModel,
    emit: Callable[[TradeEvent], Any], wo: UsWorkingOrder, qty: int, price: float,
    *, now_iso: str, trading_date: str,
) -> None:
    ledger.on_buy_fill(wo.symbol, qty, price, buy_cost_usd(price, qty, cost_model))
    pos = state.positions.get(wo.symbol)
    if pos is None:
        trade_id = uuid.uuid4().hex[:12]
        pos = UsLivePosition(
            trade_id=trade_id, symbol=wo.symbol, strategy_id=wo.strategy_id, playbook=wo.playbook,
            qty=qty, avg_price=price, stop=wo.plan_stop, initial_stop=wo.plan_stop,
            target=wo.target, time_stop_sessions=wo.time_stop_sessions,
            entry_trading_date=trading_date, entry_ts=now_iso,
            market=market_from_excd(wo.excd).value, last_price=price,
            last_quote_trading_date=trading_date,
        )
        state.positions[wo.symbol] = pos
        emit(TradeEvent(
            event_id=f"{trade_id}:entry", event_type=TradeEventType.ENTRY_SNAPSHOT,
            trade_id=trade_id, ts=now_iso,
            payload=EntrySnapshot(
                trade_id=trade_id, symbol=wo.symbol, market=market_from_excd(wo.excd),
                side=TradeSide.LONG, entry_decision_ts=now_iso, target_qty=qty,
                entry_avg_fill_price_krw=price, initial_stop_price_krw=wo.plan_stop,
                initial_risk_per_share_krw=price - wo.plan_stop, setup_archetype=wo.playbook,
                strategy_id=wo.strategy_id,
                feature_snapshot={"plan_id": wo.plan_id, "leg_index": wo.leg_index},
            ).to_dict(),
        ))
    else:
        new_qty = pos.qty + qty
        pos.avg_price = (pos.avg_price * pos.qty + price * qty) / new_qty
        pos.qty = new_qty
    emit(TradeEvent(
        event_id=f"{pos.trade_id}:fill:L{wo.leg_index}:{wo.order_id}",
        event_type=TradeEventType.FILL, trade_id=pos.trade_id, ts=now_iso,
        payload={"symbol": wo.symbol, "price": price, "qty": qty,
                 "leg_index": wo.leg_index, "plan_id": wo.plan_id, "order_id": wo.order_id},
    ))


def _apply_sell_fill(
    state: UsOrderRunnerState, ledger: UsCashLedger, cost_model: UsCostModel,
    emit: Callable[[TradeEvent], Any], wo: UsWorkingOrder, qty: int, price: float, *, now_iso: str,
) -> None:
    ledger.on_sell_fill(wo.symbol, qty, price, sell_cost_usd(price, qty, cost_model))
    pos = state.positions.get(wo.symbol)
    if pos is None:
        logger.warning("us sell fill for untracked position %s — reconcile 유령?", wo.symbol)
        return
    net = realized_net_usd(pos.avg_price, price, qty, cost_model)
    state.realized_net_usd_total += net
    pos.qty -= qty
    fully_closed = pos.qty <= 0
    if fully_closed:
        emit(TradeEvent(
            event_id=f"{pos.trade_id}:closed:{wo.order_id}",
            event_type=TradeEventType.TRADE_CLOSED, trade_id=pos.trade_id, ts=now_iso,
            payload={
                **ClosedOutcome(
                    exit_reason=_exit_reason_enum(wo.playbook, pos), exit_tier=ExitTier.FINAL,
                    closed_qty=qty, exit_decision_ts=now_iso,
                    exit_avg_fill_price_krw=price, final_stop_price_krw=pos.stop,
                ).to_dict(),
                "net_usd": net, "symbol": wo.symbol,
            },
        ))
        del state.positions[wo.symbol]
    else:
        emit(TradeEvent(
            event_id=f"{pos.trade_id}:reduce:{wo.order_id}",
            event_type=TradeEventType.FILL, trade_id=pos.trade_id, ts=now_iso,
            payload={"symbol": wo.symbol, "price": price, "qty": qty, "side": "SELL",
                     "net_usd": net, "exit_reason": _exit_reason_enum(wo.playbook, pos).value},
        ))


def us_live_risk_limits(settings: Any) -> tuple[float, float]:
    """LIVE-10: US 실주문 러너의 (일손실, 누적 DD) 임계 — **KR 과 같은 ``RiskParams`` SSOT**.

    구 코드는 ``US_LIVE_DAILY_LOSS_PCT``(3%)·``US_LIVE_MAX_DD_PCT``(10%)라는 US 전용 env 로 KR
    (2%/8%)과 다른 한도를 썼다. `STRATEGY.md` §1 이 KR·US 를 **단일 장부**로 규정한 뒤로 이 이원화는
    "한 계좌에 한도가 둘"이라 드리프트 자체가 결함이다 — 같은 로더
    (``risk.risk_engine.load_portfolio_risk_limits``·env ``DAILY_LOSS_LIMIT_PCT``/
    ``CUMULATIVE_DRAWDOWN_LIMIT_PCT``)를 KR shadow·US shadow 와 함께 읽는다.

    반환은 **fraction**(0.02 / 0.08) — ``UsCashLedger.daily_loss_pct``/``drawdown_pct`` 가 fraction
    축이라 %를 그대로 비교하면 100배 느슨해진다(구 코드도 /100.0 했다).
    """
    limits = load_portfolio_risk_limits(settings)
    return (
        limits.daily_loss_limit_pct / 100.0,
        limits.cumulative_drawdown_limit_pct / 100.0,
    )


def _assess(
    ledger: UsCashLedger, state: UsOrderRunnerState, marks: dict[str, float],
    *, trading_date: str, daily_loss_pct: float, max_dd_pct: float,
) -> dict:
    """step2: 원장 equity 로 daily-loss(anchor) breach·누적 DD(HWM) **경고** 판정. 파일 미접촉.

    STR-5(`STRATEGY.md` §8 대표님 "킬라인은 굳이?"): 누적 DD 는 **차단이 아니라 경고**다 — KR
    RiskEngine 이 그 hard block 을 버렸는데(``HardBlockCode.CUMULATIVE_DRAWDOWN_LIMIT_REACHED``
    삭제) US 만 차단·auto-kill 로 남기면 같은 계좌·단일 장부에 한도가 둘이 된다(safety-audit S2-2:
    8~10% 구간 미국 조정장에서 US 레인만 무기한 정지). ``breach`` = **일손실 축 전용**이고 DD 는
    ``dd_warn`` 으로만 나간다(진입 게이트·auto-kill 입력 아님 — 경고 + 회고 의제 원장)."""
    def mark_fn(sym: str) -> float | None:
        return marks.get(sym)
    equity = ledger.equity_usd(mark_fn)
    ledger.roll_day(trading_date, equity)      # 새 거래일 anchor 동결
    ledger.update_peak(equity)                  # HWM 전진
    dl = ledger.daily_loss_pct(equity)
    dd = ledger.drawdown_pct(equity)
    breach_reason = ""
    if dl >= daily_loss_pct > 0:
        breach_reason = f"daily_loss {dl*100:.2f}% >= {daily_loss_pct*100:.2f}%"
    dd_warn_reason = ""
    if dd >= max_dd_pct > 0:
        dd_warn_reason = f"drawdown {dd*100:.2f}% >= {max_dd_pct*100:.2f}%"
    return {"equity_usd": equity, "daily_loss_pct": dl, "drawdown_pct": dd,
            "breach": bool(breach_reason), "breach_reason": breach_reason,
            "dd_warn": bool(dd_warn_reason), "dd_warn_reason": dd_warn_reason,
            "dd_limit_pct": max_dd_pct * 100.0}


def _manage_exits(
    osm: UsOrderStateMachine, state: UsOrderRunnerState, churn: ChurnGuard,
    clients: UsLiveClients, marks: dict[str, float],
    *, trading_date: str, now_iso: str, exit_aggression_pct: float,
    sessions_held_fn: Callable[[str, str], int], max_stale_sessions: int,
) -> list[str]:
    """step3: 합성 stop/target/time-stop 매도 + 무효화된 resting BUY 취소. EXIT-always(kill 무관).

    합성 stop = 시장가 매도 부재 → marketable LIMIT(관측가 - aggression → 매수호가 크로스). 실제 체결가는
    ccnl 진실(reconcile)에서. 포지션당 SELL 1건(중복 매도 방지 — 이미 working SELL 이면 skip)."""
    actions: list[str] = []
    # (a) 무효화된 resting BUY 취소 — 포지션 없이 plan_stop 관통 관측 시(죽은 thesis 진입 금지).
    for sym, mark in marks.items():
        if sym in state.positions:
            continue
        for wo in state.working_buys_for(sym):
            if mark <= wo.plan_stop and osm.state_of(wo.order_id) in _cancelable_states():
                try:
                    clients.order.cancel(wo.order_id, symbol=sym, excd=wo.excd)
                    osm.apply(wo.order_id, UsOrderEvent.REQUEST_CANCEL, at_utc=now_iso,
                              detail="plan_invalidated")
                    actions.append(f"{sym} cancel_buy(plan_invalid)")
                except Exception as exc:
                    osm.apply(wo.order_id, UsOrderEvent.MARK_UNKNOWN, at_utc=now_iso,
                              detail=f"cancel_exc:{type(exc).__name__}")
                    actions.append(f"{sym} cancel_exc→UNKNOWN")

    # (b) 오픈 포지션 청산 트리거(합성).
    for sym, pos in list(state.positions.items()):
        mark = marks.get(sym)
        if mark is None or mark <= 0:
            continue
        pos.last_price = mark
        pos.last_quote_trading_date = trading_date
        if state.has_working_sell(sym):
            continue  # 이미 청산 주문 working — 이중 매도 금지
        reason = _exit_trigger(pos, mark, trading_date, sessions_held_fn, max_stale_sessions)
        if reason is None:
            continue
        # marketable limit — 관측가에서 aggression 만큼 낮춰 매수호가 크로스(매도 체결 보장 지향).
        px = mark * (1.0 - max(0.0, exit_aggression_pct) / 100.0)
        _submit_exit(osm, state, churn, clients, pos, limit_price=px, reason=reason,
                     now_iso=now_iso, trading_date=trading_date, actions=actions)
    return actions


def _exit_trigger(
    pos: UsLivePosition, mark: float, trading_date: str,
    sessions_held_fn: Callable[[str, str], int], max_stale_sessions: int,
) -> str | None:
    if mark <= pos.stop:
        return "stop"
    if mark >= pos.target:
        return "target"
    held = sessions_held_fn(pos.entry_trading_date, trading_date)
    if held >= pos.time_stop_sessions:
        return "time_stop"
    if held >= max_stale_sessions > 0 and not pos.last_quote_trading_date:
        return "stale"
    return None


def _submit_exit(
    osm: UsOrderStateMachine, state: UsOrderRunnerState, churn: ChurnGuard,
    clients: UsLiveClients, pos: UsLivePosition, *, limit_price: float, reason: str,
    now_iso: str, trading_date: str, actions: list[str],
) -> None:
    """청산 매도 1건 제출(ODNO 키 일원화). submit 성공 후에만 OSM 생성 — submit 예외는 sentinel UNKNOWN
    으로 신규 진입 freeze(never assume flat·operator triage). EXIT-always 라 kill/breach 로 게이트 안 함."""
    # ★ S2-2: churn 키는 release 재구성(_churn_plan(wo.plan_id, wo.leg_index))과 반드시 대칭이어야
    # 한다 — exit working order 는 plan_id="exit:{tid}"·leg_index=0 이므로 여기도 _churn_plan(…, 0).
    exit_plan_id = f"exit:{pos.trade_id}"
    plan_key = _churn_plan(exit_plan_id, 0)
    now_epoch = _epoch(now_iso)
    allowed, why = churn.allow(pos.symbol, _SIDE_SELL, plan_key, now=now_epoch)
    if not allowed:
        actions.append(f"{pos.symbol} exit_churn_block:{why}")
        return
    excd = _excd_for_market(pos.market)
    churn.mark_submitted(pos.symbol, _SIDE_SELL, plan_key, now=now_epoch)
    try:
        ack = clients.order.submit_sell(pos.symbol, pos.qty, excd=excd, limit_price=limit_price,
                                        order_type=UsOrderType.LIMIT)
    except Exception as exc:
        _freeze_on_submit_exc(osm, pos.symbol, pos.qty, f"exit:{reason}", now_iso, exc)
        actions.append(f"{pos.symbol} exit_submit_exc→UNKNOWN(freeze)")
        return
    osm.create(ack.order_id, pos.symbol, pos.qty)
    osm.apply(ack.order_id, UsOrderEvent.SUBMIT, at_utc=now_iso, detail=f"exit:{reason}")
    osm.apply(ack.order_id, UsOrderEvent.ACK, at_utc=now_iso, detail="exit:ack")  # rt_cd=0=접수≠체결
    state.working_orders[ack.order_id] = UsWorkingOrder(
        order_id=ack.order_id, symbol=pos.symbol, side=_SIDE_SELL, plan_id=exit_plan_id,
        leg_index=0, target_qty=pos.qty, limit_price=limit_price, excd=excd, plan_stop=0.0,
        target=pos.target, time_stop_sessions=pos.time_stop_sessions, strategy_id=pos.strategy_id,
        playbook=reason, trading_date=trading_date, submitted_ts=now_iso,
    )
    actions.append(f"{pos.symbol} exit:{reason}@{limit_price:.4f} odno={ack.order_id}")


def _submit_entries(
    osm: UsOrderStateMachine, state: UsOrderRunnerState, ledger: UsCashLedger,
    churn: ChurnGuard, clients: UsLiveClients, settings: Settings,
    *, trading_date: str, now_iso: str, equity_usd: float,
) -> dict:
    """step4: 시나리오 등록 → churn/BP/거버너 게이트 → resting BUY limit 제출. gate 통과분만 발주."""
    observe_root = Path(settings.get("US_DATA_OBSERVE_DIR", US_DATA_OBSERVE_DIR) or US_DATA_OBSERVE_DIR)
    latest = _latest_candidate_file(observe_root / "candidates")
    summary = {"submitted": 0, "skips": []}
    if latest is None:
        return summary
    try:
        doc = read_json_or_none(latest)
        cf = parse_candidate_file(doc) if isinstance(doc, dict) else None
    except (OSError, ValueError) as exc:
        logger.warning("us order: 후보 파싱 실패 — 진입 skip: %s", exc)
        return summary
    if cf is None or cf.trading_date != trading_date:
        return summary

    sizing = UsShadowSizing(
        equity_usd=max(1.0, equity_usd),  # 라이브 사이징 = 원장 equity(고정 아님·§6-6)
        risk_per_trade_pct=env_float(settings, "US_LIVE_RISK_PCT", 0.5),
        max_position_pct=env_float(settings, "US_LIVE_MAX_POSITION_PCT", 20.0),
    )
    scenarios, _gaps = build_us_scenarios(
        list(cf.candidates), sizing=sizing, trading_date=trading_date, now_iso=now_iso,
        max_scenarios=env_int(settings, "US_LIVE_MAX_SCENARIOS", 10),
    )
    max_gross = equity_usd * env_float(settings, "US_LIVE_MAX_GROSS_PCT", 100.0) / 100.0
    max_risk = equity_usd * env_float(settings, "US_LIVE_MAX_OPEN_RISK_PCT", 2.0) / 100.0
    busy = set(state.positions) | {wo.symbol for wo in state.working_orders.values()}
    now_epoch = _epoch(now_iso)
    for sc in scenarios:
        if sc.symbol in busy:
            continue
        plan_notional = sum(leg.qty * leg.trigger_price for leg in sc.plan.legs)
        plan_risk = sum(leg.qty * (leg.trigger_price - sc.plan.plan_stop) for leg in sc.plan.legs)
        if state.gross_notional_usd() + plan_notional > max_gross:
            summary["skips"].append(f"{sc.symbol} gross_cap")
            continue
        if state.aggregate_open_risk_usd() + plan_risk > max_risk:
            summary["skips"].append(f"{sc.symbol} risk_cap")
            continue
        # BP 게이트(현금원장·§6-6): 전 leg 비용 합(notional + 매수 커미션)이 가용 현금 이내여야 발주.
        cost_model = UsCostModel()
        total_cost = sum(leg.qty * leg.trigger_price + buy_cost_usd(leg.trigger_price, leg.qty, cost_model)
                         for leg in sc.plan.legs)
        if total_cost > ledger.buying_power_usd():
            summary["skips"].append(f"{sc.symbol} bp")
            continue
        excd = _order_excd_for_symbol(clients, sc.symbol)
        if excd is None:
            summary["skips"].append(f"{sc.symbol} no_excd")
            continue
        ok = _submit_plan_legs(osm, state, churn, clients, sc, excd,
                               trading_date=trading_date, now_iso=now_iso, now_epoch=now_epoch)
        if ok:
            summary["submitted"] += 1
            busy.add(sc.symbol)
    return summary


def _submit_plan_legs(
    osm: UsOrderStateMachine, state: UsOrderRunnerState, churn: ChurnGuard,
    clients: UsLiveClients, sc, excd: str, *, trading_date: str, now_iso: str, now_epoch: float,
) -> bool:
    """한 시나리오의 legs 를 resting BUY limit 으로 제출. leg 별 churn 게이트. submit 예외=UNKNOWN."""
    submitted_any = False
    for leg in sc.plan.legs:
        plan_key = _churn_plan(sc.plan.plan_id, leg.tranche_id)  # release 와 대칭(S2-2)
        allowed, why = churn.allow(sc.symbol, _SIDE_BUY, plan_key, now=now_epoch)
        if not allowed:
            logger.info("us entry churn block %s: %s", sc.symbol, why)
            continue
        churn.mark_submitted(sc.symbol, _SIDE_BUY, plan_key, now=now_epoch)
        try:
            ack = clients.order.submit_buy(sc.symbol, leg.qty, excd=excd,
                                           limit_price=leg.trigger_price, order_type=UsOrderType.LIMIT)
        except Exception as exc:
            _freeze_on_submit_exc(osm, sc.symbol, leg.qty, f"entry:L{leg.tranche_id}", now_iso, exc)
            logger.warning("us entry submit_buy raised %s L%d: %s", sc.symbol, leg.tranche_id, exc)
            continue
        osm.create(ack.order_id, sc.symbol, leg.qty)
        osm.apply(ack.order_id, UsOrderEvent.SUBMIT, at_utc=now_iso, detail="entry")
        osm.apply(ack.order_id, UsOrderEvent.ACK, at_utc=now_iso, detail="entry:ack")  # rt_cd=0=접수
        state.working_orders[ack.order_id] = UsWorkingOrder(
            order_id=ack.order_id, symbol=sc.symbol, side=_SIDE_BUY, plan_id=sc.plan.plan_id,
            leg_index=leg.tranche_id, target_qty=leg.qty, limit_price=leg.trigger_price, excd=excd,
            plan_stop=sc.plan.plan_stop, target=sc.target, time_stop_sessions=sc.time_stop_sessions,
            strategy_id=sc.strategy_id, playbook=sc.playbook, trading_date=trading_date,
            submitted_ts=now_iso,
        )
        submitted_any = True
    return submitted_any


# ── 틱 오케스트레이션 ─────────────────────────────────────────────────────────────


def us_order_tick(
    osm: UsOrderStateMachine,
    state: UsOrderRunnerState,
    ledger: UsCashLedger,
    churn: ChurnGuard,
    clients: UsLiveClients,
    calendar: UsTradingCalendar,
    settings: Settings,
    *,
    now: datetime,
    kill_active: bool,
    cost_model: UsCostModel | None = None,
) -> dict:
    """1 tick: reconcile → assess → manage/exit(always) → entry(gated). breach 플래그 반환(루프가 kill)."""
    from stockbot.shared.legacy_retirement import require_legacy_authority
    require_legacy_authority()
    cost_model = cost_model or UsCostModel()
    trading_date = market_trading_date("US", now)
    local_yyyymmdd = trading_date.replace("-", "")
    phase = us_phase(now, calendar)
    now_iso = utc_now_iso()
    emit = _journal_emit(settings, trading_date)
    report: dict = {"trading_date": trading_date, "phase": str(phase), "kill_active": kill_active}

    # 1) reconcile — FILL 진실 유입.
    recon = _reconcile(osm, state, ledger, churn, clients, cost_model, emit,
                       local_yyyymmdd=local_yyyymmdd, at_utc=now_iso, trading_date=trading_date)
    report["reconcile"] = recon

    # 활성 심볼(포지션 + working) 현재가 폴링 — equity mark + 청산 트리거.
    active = sorted(set(state.positions) | {wo.symbol for wo in state.working_orders.values()})
    marks: dict[str, float] = {}
    for sym in active:
        q = fetch_us_quote(clients.read, sym)
        if q is not None and q.last > 0:
            marks[sym] = q.last

    # 2) assess — daily-loss breach + 누적 DD 경고(파일 미접촉·DD 는 게이트 아님).
    _daily_loss_frac, _max_dd_frac = us_live_risk_limits(settings)  # LIVE-10: KR 과 같은 SSOT
    assess = _assess(ledger, state, marks, trading_date=trading_date,
                     daily_loss_pct=_daily_loss_frac, max_dd_pct=_max_dd_frac)
    report["assess"] = assess

    # 3) manage/exit — 항상(kill·breach 무관).
    held_fn = _sessions_held_factory(calendar)
    exits = _manage_exits(osm, state, churn, clients, marks, trading_date=trading_date,
                          now_iso=now_iso, exit_aggression_pct=env_float(
                              settings, "US_LIVE_EXIT_AGGRESSION_PCT", 0.3),
                          sessions_held_fn=held_fn,
                          max_stale_sessions=env_int(settings, "US_LIVE_STALE_SESSIONS", 3))
    report["exits"] = exits

    # 4) entry — 게이트: REGULAR ∧ ¬kill ∧ ¬breach ∧ ¬BLOCKING(UNKNOWN) ∧ ¬ghost(S3-1).
    ghosts = bool(recon.get("ghosts"))
    entry_ok = (phase is UsSessionPhase.REGULAR and not kill_active
                and not assess["breach"] and not osm.blocks_new_entries() and not ghosts)
    if entry_ok:
        report["entry"] = _submit_entries(osm, state, ledger, churn, clients, settings,
                                          trading_date=trading_date, now_iso=now_iso,
                                          equity_usd=assess["equity_usd"])
    else:
        report["entry"] = {"submitted": 0, "gated": True,
                           "reason": _gate_reason(phase, kill_active, assess["breach"], osm, ghosts)}
    return report


def _gate_reason(phase, kill_active: bool, breach: bool, osm: UsOrderStateMachine,
                 ghosts: bool = False) -> str:
    if phase is not UsSessionPhase.REGULAR:
        return f"phase={phase}"
    if ghosts:
        return "in_loop_ghost"
    if kill_active:
        return "kill_active"
    if breach:
        return "risk_breach"
    if osm.blocks_new_entries():
        return "osm_blocking(UNKNOWN)"
    return "ok"


# ── 루프 + main ──────────────────────────────────────────────────────────────────


def run_us_order_loop(
    osm: UsOrderStateMachine,
    state: UsOrderRunnerState,
    ledger: UsCashLedger,
    churn: ChurnGuard,
    clients: UsLiveClients,
    calendar: UsTradingCalendar,
    settings: Settings,
    *,
    kill_path: Path,
    loop: bool,
    now_fn: Callable[[], datetime] = lambda: datetime.now(tz=UTC),
    sleep_fn: Callable[[float], None] = time.sleep,
) -> int:
    """kill 재읽기·auto-kill·DD 경고 원장·durable persist 소유(틱 밖).

    일손실 breach 시 ``KillSwitch.activate`` → 다음 틱 freeze. STR-5: 그 auto-kill 은 **다음 US
    거래일 개장 시각**에 자동 해제되는 스탬프를 싣는다(KR 과 같은 계약 — 구 코드는 스탬프가 없어
    US 일손실 트립만 무기한이었다). 누적 DD 는 진입을 막지도 kill 하지도 않고 경고 + 회고 의제
    원장으로만 나간다(safety-audit S2-2)."""
    from stockbot.shared.legacy_retirement import require_legacy_authority
    require_legacy_authority()
    poll_sec = env_float(settings, "US_LIVE_POLL_SEC", 10.0)
    auto_kill = settings.get_bool("US_LIVE_AUTO_KILL", default=True)  # 무인 방어 = 기본 ON(§6-5)
    agenda = ReviewAgendaLedger(_us_live_log_dir(settings))  # 에피소드 dedup 은 루프 수명과 같다
    while True:
        kill_active = read_active(kill_path)  # 매 틱 디스크 재읽기(외부 flip 관측·fail-safe ACTIVE)
        report = us_order_tick(osm, state, ledger, churn, clients, calendar, settings,
                               now=now_fn(), kill_active=kill_active)
        _record_dd_warning(agenda, report)
        if report["assess"]["breach"] and auto_kill and not kill_active:
            _release_day = add_trading_days(US_MARKET, report["trading_date"], 1)
            _release_at = (
                release_at_market_open("US", _release_day) if _release_day else None
            )
            if _release_at is None:
                logger.warning(
                    "us auto-kill release time unknown (%s) — manual release only",
                    report["trading_date"],
                )
            KillSwitch(kill_path).activate(
                f"us_auto_kill: {report['assess']['breach_reason']}",
                auto_release_at=_release_at,
            )
            logger.critical("us auto-kill activated: %s", report["assess"]["breach_reason"])
        # persist 는 broker 콜 뒤 루프가 소유(atomic·crash-only).
        state.persist()
        ledger.persist()
        a = report["assess"]
        print(
            f"[us-order] {report['trading_date']} phase={report['phase']} kill={kill_active} "
            f"equity=${a['equity_usd']:,.2f} dl={a['daily_loss_pct']*100:.2f}% "
            f"dd={a['drawdown_pct']*100:.2f}% working={len(state.working_orders)} "
            f"pos={len(state.positions)} entry={report['entry'].get('submitted', 0)} "
            f"fills={report['reconcile']['fills']} exits={report['exits']}"
        )
        if not loop:
            return 0
        sleep_fn(poll_sec)


def main(argv: list[str] | None = None) -> int:
    from stockbot.shared.legacy_retirement import require_legacy_authority
    require_legacy_authority()
    args = argv if argv is not None else sys.argv[1:]
    loop = "--loop" in args
    logging.basicConfig(level=logging.INFO, format="%(asctime)s %(levelname)s %(message)s")

    settings = load_env(resolve_env_file())
    TraderEnvGuard.check(settings)
    try:
        clients = build_us_order_clients(settings)  # 게이트 미충족 = UsOrderGateError(fail-closed)
    except Exception as exc:
        logger.error("us_order_runner refuse: %s", exc)
        print(f"[us-order] REFUSE (live gate not satisfied): {exc}")
        return 2

    state_root = Path(settings.get("US_DATA_STATE_DIR", US_DATA_STATE_DIR) or US_DATA_STATE_DIR)
    state_root.mkdir(parents=True, exist_ok=True)
    kill_path = (state_root / US_KILL_SWITCH_FILENAME).resolve()

    state = UsOrderRunnerState.load(state_root / US_RUNNER_STATE_FILENAME)
    seed = settings.get("US_LIVE_CASH_SEED_USD")
    ledger = UsCashLedger.load_or_seed(
        state_root / US_CASH_LEDGER_FILENAME,
        seed_cash_usd=float(seed) if seed else None,
    )
    churn = ChurnGuard(
        max_per_symbol=env_int(settings, "US_LIVE_CHURN_MAX_PER_SYMBOL", 3),
        window_sec=env_float(settings, "US_LIVE_CHURN_WINDOW_SEC", 60.0),
    )
    calendar = UsTradingCalendar()
    osm = UsOrderStateMachine()

    now = datetime.now(tz=UTC)
    try:
        us_boot_rehydrate_or_halt(
            osm, state, clients,
            local_yyyymmdd=market_trading_date("US", now).replace("-", ""),
            at_utc=utc_now_iso(),
        )
    except UsOrderLoopHalt as halt:
        logger.critical("us boot HALT: %s", halt)
        print(f"[us-order] BOOT HALT (fail-closed): {halt}")
        return 3

    return run_us_order_loop(osm, state, ledger, churn, clients, calendar, settings,
                             kill_path=kill_path, loop=loop)


# ── 헬퍼 ─────────────────────────────────────────────────────────────────────────


def _cancelable_states() -> frozenset[UsOrderState]:
    return frozenset({UsOrderState.ACKNOWLEDGED, UsOrderState.PARTIALLY_FILLED})


def _freeze_on_submit_exc(
    osm: UsOrderStateMachine, symbol: str, qty: int, tag: str, now_iso: str, exc: Exception,
) -> None:
    """submit 예외 안전(never assume flat): 브로커 미접수를 증명 못 하므로(응답이 접수 후 드롭됐을 수
    있음) sentinel UNKNOWN 주문을 만들어 신규 진입을 freeze 한다(blocks_new_entries). 이 주문은 ODNO 가
    없어 reconcile 로 자동 해소 불가 → operator triage(v1 보수·라이브 미점화라 안전 우선). OSM ephemeral
    이라 재시작 시 사라지고, 그 경우 boot 가 브로커 ghost/포지션 불일치로 HALT(fail-closed 이중 방어)."""
    sentinel = f"unknown:{tag}:{symbol}:{uuid.uuid4().hex[:8]}"
    osm.create(sentinel, symbol, max(1, qty))
    osm.apply(sentinel, UsOrderEvent.SUBMIT, at_utc=now_iso, detail=f"submit_exc:{type(exc).__name__}")
    osm.apply(sentinel, UsOrderEvent.MARK_UNKNOWN, at_utc=now_iso, detail=f"submit_exc:{tag}")
    logger.critical("us submit exception → freeze (sentinel UNKNOWN) %s %s: %s", symbol, tag, exc)


_EXIT_REASON_MAP = {
    "target": ExitReason.TAKE_PROFIT,
    "time_stop": ExitReason.TIME_STOP,
    "stale": ExitReason.DATA_STALE_FORCED_EXIT,
}


def _exit_reason_enum(playbook: str, pos: UsLivePosition) -> ExitReason:
    if playbook == "stop":
        return (ExitReason.TRAILING_STOP_HIT if pos.stop > pos.initial_stop
                else ExitReason.PROTECTIVE_STOP_HIT)
    return _EXIT_REASON_MAP.get(playbook, ExitReason.PROTECTIVE_STOP_HIT)


def _excd_for_market(market: str) -> str:
    _MKT_TO_ORDER = {Market.NASDAQ.value: "NASD", Market.NYSE.value: "NYSE",
                     Market.AMEX.value: "AMEX"}
    return _MKT_TO_ORDER.get(market, "NASD")


def _order_excd_for_symbol(clients: UsLiveClients, symbol: str) -> str | None:
    """심볼의 주문계 거래소코드 해석 — 현재가 조회로 시세계 excd 획득 후 주문계로 정규화."""
    q = fetch_us_quote(clients.read, symbol)
    if q is None:
        return None
    try:
        return order_excd(q.excd)
    except ValueError:
        return None


def _latest_candidate_file(candidates_dir: Path) -> Path | None:
    try:
        files = sorted((p for p in candidates_dir.glob("US_*.json") if p.is_file()),
                       key=lambda p: p.stat().st_mtime, reverse=True)
    except OSError:
        return None
    return files[0] if files else None


def _sessions_held_factory(calendar: UsTradingCalendar) -> Callable[[str, str], int]:
    from datetime import date as _date

    def _held(entry_yyyy_mm_dd: str, today_yyyy_mm_dd: str) -> int:
        try:
            d0 = _date.fromisoformat(entry_yyyy_mm_dd)
            d1 = _date.fromisoformat(today_yyyy_mm_dd)
        except ValueError:
            return 0
        if d1 <= d0:
            return 0
        return max(0, len(calendar.trading_days_between(d0, d1)) - 1)

    return _held


def _us_live_log_dir(settings: Settings) -> Path:
    """US live 원장 디렉터리(``<US_DATA_LEDGER_DIR>/live``) — TradeEvent writer 와 같은 루트.

    회고 의제 원장(STR-5)이 그 아래 일자파티션으로 쌓인다. 루트 폴백은 ``_journal_emit`` 과 **같은
    한 줄**이어야 두 sink 가 다른 디스크로 갈라지지 않는다."""
    ledger_root = settings.get("US_DATA_LEDGER_DIR", US_DATA_LEDGER_DIR) or US_DATA_LEDGER_DIR
    return Path(ledger_root) / "live"


def _record_dd_warning(agenda: ReviewAgendaLedger, report: dict) -> None:
    """STR-5: 누적 DD 경고를 회고 의제 원장에 **에피소드 1건**으로 남긴다(trade-inert).

    차단하지 않는 한도는 기록이 유일한 흔적이다 — 로그는 retention 대상이라 그 주 회고(§13)가
    "DD 경고가 몇 번 났나"를 재구성할 수 없다. 해소되면 kind 를 놓아 재발이 새 에피소드가 된다."""
    assess = report.get("assess") or {}
    if not assess.get("dd_warn"):
        agenda.clear(KIND_CUMULATIVE_DRAWDOWN)
        return
    first = agenda.record_once(ReviewAgendaRecord(
        kind=KIND_CUMULATIVE_DRAWDOWN,
        source="order",
        value_pct=float(assess.get("drawdown_pct", 0.0)) * 100.0,
        limit_pct=float(assess.get("dd_limit_pct", 0.0)),
        trading_date=str(report.get("trading_date", "")),
        detail=f"us_live: {assess.get('dd_warn_reason', '')}",
    ))
    if first:
        logger.warning("us cumulative drawdown warning: %s", assess.get("dd_warn_reason"))


def _journal_emit(settings: Settings, trading_date: str) -> Callable[[TradeEvent], Any]:
    """live TradeEvent 원장 writer — 루트 기본값 = ``us_trade.paths`` 상대경로(프로덕션 규약).

    ``main()`` 이 읽는 env 에 ``US_DATA_LEDGER_DIR`` 이 없고 형제 리졸버(state_root 위 :838·
    us_shadow_runner·us_scan_runner)도 같은 폴백을 쓰므로 기본값은 유지한다. 대신 **비프로덕션
    호출부(테스트)가 tmp 루트를 주입할 책임**을 지고, 실 저장소로 새는 경로는
    ``tests/conftest.py::_guard_real_us_ledger_and_state_writes`` tripwire 가 구조적으로 차단한다."""
    ledger_root = settings.get("US_DATA_LEDGER_DIR", US_DATA_LEDGER_DIR) or US_DATA_LEDGER_DIR
    live_dir = Path(ledger_root) / "live"
    writer = UsTradeJournalWriter(live_dir, session_date=trading_date)
    return writer.emit


def _epoch(iso_ts: str) -> float:
    try:
        return datetime.fromisoformat(iso_ts).timestamp()
    except ValueError:
        return datetime.now(tz=UTC).timestamp()


if __name__ == "__main__":
    sys.exit(main())
