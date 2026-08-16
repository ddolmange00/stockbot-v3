"""US shadow book v1 (U4) — pending limit·포지션 수명주기·crash-only 영속 (실주문 0).

KR ShadowBook(trade.infra — 경계 밖·재사용 반증 = us_flow/entry/research.md §1)의 **축소 미러**:
U4 목표(진입→관리→청산→net-R 원장)에 필요한 최소 완결 수명주기만 구현한다. 불변식은 KR 과 동일하고
그 강제 지점은 shared 다:

  - anti-martingale·1R = shared ``build_tranche_plan`` 이 legs 를 이미 구조로 강제(여기선 소비만)
  - SL 은 올리기만 = :meth:`UsShadowBook.raise_stop` 이 상향만 허용(하향 시도 = no-op·로그)
  - limit-only 체결 모델 = resting limit 은 ``last <= price`` touch 에서 limit 가격에 체결
    (**낙관 편향 존재** — 폴링 갭·부분체결 무시 = research §5 P-U4-1, 분봉 fill 로 상향 예정)
  - 청산 fill 규약(보수): stop = 관측 last(스톱 관통 시 더 나쁜 실측가) · target = target 가격
    (limit sell 은 지정가 이상 체결 — 지정가로 보수 기록) · time-stop = 관측 last

원장: shared TradeEvent 계약으로 emit(콜백 주입 — 책은 I/O 를 모름·저널 라이터는 러너가 배선).
필드명 ``*_krw`` = KR 명명 유산·값은 USD(Market enum 이 도메인 구분 — research §2).
"""
from __future__ import annotations

import math
import uuid
from collections.abc import Callable
from dataclasses import dataclass, field
from pathlib import Path
from typing import Any

from trade.shared.contracts.trade_journal import (
    ClosedOutcome,
    EntrySnapshot,
    ExitReason,
    ExitTier,
    Market,
    TradeEvent,
    TradeEventType,
    TradeFill,
    TradeSide,
)
from trade.shared.quant.limit_reaper import decide_plan_invalidation
from trade.shared.quant.trade_attribution import Excursions, compute_pnl_attribution
from trade.shared.quant.us_cost_model import UsCostModel, realized_costs_usd, realized_net_usd
from trade.shared.utils.atomic_json import read_json_or_none, write_json
from trade.shared.utils.logging import get_logger

from us_trade.entry.us_scenario import UsScenario

log = get_logger(__name__)

_EXCD_TO_MARKET = {"NAS": Market.NASDAQ, "NYS": Market.NYSE, "AMS": Market.AMEX}
_US_FILL_MODEL_REVISION = "us_last_touch_counterfactual.v2"

EmitFn = Callable[[TradeEvent], Any]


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
    entry_arrival_price: float | None = None
    entry_arrival_notional: float = 0.0
    entry_filled_qty: int = 0
    initial_risk_per_share: float | None = None
    target_qty: int | None = None
    approval_lineage: dict[str, object] = field(default_factory=dict)

    def to_dict(self) -> dict[str, Any]:
        return dict(self.__dict__)

    @classmethod
    def from_dict(cls, d: dict[str, Any]) -> UsShadowPosition:
        return cls(**{k: d[k] for k in cls.__dataclass_fields__ if k in d})


@dataclass
class UsTickReport:
    """on_quote 1회의 관측 요약(러너 로그·테스트 판정용)."""

    fills: list[str] = field(default_factory=list)     # "SYM leg1@price" …
    exits: list[str] = field(default_factory=list)     # "SYM stop@price" …
    reaped: list[str] = field(default_factory=list)
    invalidated_symbols: set[str] = field(default_factory=set)


class UsShadowBook:
    """pending/open/closed 상태 + touch-fill/manage + atomic 영속. I/O 는 경로/emit 주입."""

    def __init__(
        self,
        path: str | Path,
        *,
        cost_model: UsCostModel | None = None,
        emit: EmitFn | None = None,
    ) -> None:
        self._path = Path(path)
        self._cost = cost_model or UsCostModel()
        self._emit = emit or (lambda event: None)
        self.pending: list[UsPendingLeg] = []
        self.positions: dict[str, UsShadowPosition] = {}   # symbol -> position (v1 단일 sleeve)
        self.realized_net_usd_total: float = 0.0
        self._load()

    @property
    def path(self) -> Path:
        """영속 파일 경로. 러너의 동일 state-root 파생 컴포넌트 배선에만 사용한다."""
        return self._path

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

    def persist(self) -> None:
        write_json(
            self._path,
            {
                "schema_version": "us_shadow_book.v1",
                "pending": [p.to_dict() for p in self.pending],
                "positions": {sym: p.to_dict() for sym, p in self.positions.items()},
                "realized_net_usd_total": self.realized_net_usd_total,
            },
        )

    # ── 포트폴리오-레벨 노출 집계(검수 F1 — plan 간 거버너) ─────────────────────────
    def gross_notional_usd(self) -> float:
        """열린 포지션 + 대기 사다리의 잠재 총 노출(계획 전량 체결 가정 — 보수 집계)."""
        open_notional = sum(p.qty * p.avg_price for p in self.positions.values())
        pending_notional = sum(p.qty * p.price for p in self.pending)
        return open_notional + pending_notional

    def aggregate_open_risk_usd(self) -> float:
        """열린 포지션 + 대기 사다리의 stop 기준 총 at-risk(계획 전량 체결 가정)."""
        open_risk = sum(
            p.qty * max(0.0, p.avg_price - p.stop) for p in self.positions.values()
        )
        pending_risk = sum(p.qty * max(0.0, p.price - p.plan_stop) for p in self.pending)
        return open_risk + pending_risk

    # ── 시나리오 등록(중복 방지 + 포트폴리오 거버너) ─────────────────────────────────
    def register_scenarios(
        self,
        scenarios: list[UsScenario],
        *,
        max_gross_notional_usd: float | None = None,
        max_aggregate_risk_usd: float | None = None,
        approval_lineage_by_symbol: dict[str, dict[str, object]] | None = None,
    ) -> int:
        """새 시나리오의 PENDING legs 등록. skip 사유 = ①같은 심볼 busy(심볼당 한 계획)
        ②포트폴리오 거버너(검수 F1): 등록 후 gross notional / 집계 at-risk 가 cap 을 넘으면
        등록하지 않는다 — plan 당 1R 이 정직해도 **plan 간 합산이 무제한이면** 실자본 전환 시
        과베팅 경로이고 shadow 장부도 fundable 하지 않은 노출을 기록하게 된다. cap None = 무제한
        (호출자가 명시해야 거버너가 산다 — 러너는 env 로 항상 주입)."""
        added = 0
        busy = {p.symbol for p in self.pending} | set(self.positions)
        for sc in scenarios:
            if sc.symbol in busy:
                continue
            plan_notional = sum(leg.qty * leg.trigger_price for leg in sc.plan.legs)
            plan_risk = sum(
                leg.qty * (leg.trigger_price - sc.plan.plan_stop) for leg in sc.plan.legs
            )
            if (
                max_gross_notional_usd is not None
                and self.gross_notional_usd() + plan_notional > max_gross_notional_usd
            ):
                log.info("register skip (gross cap) %s", sc.symbol)
                continue
            if (
                max_aggregate_risk_usd is not None
                and self.aggregate_open_risk_usd() + plan_risk > max_aggregate_risk_usd
            ):
                log.info("register skip (aggregate risk cap) %s", sc.symbol)
                continue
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
                    )
                )
            busy.add(sc.symbol)
            added += 1
        return added

    # ── 세션 경계 정리: 지난 거래일의 pending 은 reap(후보 D-day 유효 계약) ────────────
    def reap_expired_pending(self, current_trading_date: str) -> list[str]:
        reaped = [p.symbol for p in self.pending if p.trading_date != current_trading_date]
        if reaped:
            self.pending = [
                p for p in self.pending if p.trading_date == current_trading_date
            ]
        return sorted(set(reaped))

    # ── stale 포지션 강제청산(검수 F4 — 거래정지/상폐 심볼이 손실을 영원히 미실현하는
    #    생존편향 sink 차단): N 세션 무시세 → 마지막 실측가로 강제청산·DATA_STALE 태깅 ──────
    def force_close_stale(
        self,
        *,
        current_trading_date: str,
        sessions_since_fn: Callable[[str, str], int],
        max_stale_sessions: int,
        now_iso: str,
    ) -> list[str]:
        closed: list[str] = []
        for pos in list(self.positions.values()):
            anchor = pos.last_quote_trading_date or pos.entry_trading_date
            if sessions_since_fn(anchor, current_trading_date) < max_stale_sessions:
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
            closed.append(pos.symbol)
        return closed

    # ── SL 올리기만(불변식 API — 미래 트레일 거버너 소비 지점) ─────────────────────────
    def raise_stop(self, symbol: str, new_stop: float) -> bool:
        pos = self.positions.get(symbol)
        if pos is None or not (math.isfinite(new_stop) and new_stop > 0):
            return False
        if new_stop <= pos.stop:
            log.info("raise_stop rejected (lowering) %s: %.4f <= %.4f", symbol, new_stop, pos.stop)
            return False
        pos.stop = new_stop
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
    ) -> UsTickReport:
        """관측가 1건 처리. ``sessions_held_fn(entry_date, today)`` = 보유 세션 수(캘린더 주입 —
        book 은 캘린더를 모름). 미주입 = time-stop 비평가(정직 skip).

        ``fills_enabled`` (검수 S2): 진입 touch-fill 의 세션 게이트 — 러너가 REGULAR 세션에서만
        True 를 준다(시간외 관측가로 leg 를 채우면 net-R 낙관 왜곡). 청산 평가(step 3)는 이 플래그와
        무관하게 항상 수행(EXIT-always 불변식). plan invalidation reap(step 1)도 항상 — 취소는
        진입이 아니고, 죽은 thesis 를 세션 밖이라고 살려두지 않는다."""
        report = UsTickReport()
        if not (math.isfinite(last) and last > 0):
            return report  # 쓰레기 가격에 행동 금지(날조 fill/청산 차단)

        # 1) 계획 무효화: 가격이 plan_stop 관통 → 그 plan 의 pending 전부 reap(shared 결정 로직)
        for p in [p for p in self.pending if p.symbol == symbol]:
            if decide_plan_invalidation(plan_stop=p.plan_stop, reference_price=last).should_reap:
                self.pending = [
                    q for q in self.pending
                    if not (q.plan_id == p.plan_id and q.symbol == symbol)
                ]
                report.reaped.append(f"{symbol} plan_invalidated@{last}")
                report.invalidated_symbols.add(symbol)
                break

        # 2) touch-fill: resting BUY limit — last <= price 면 limit 가격에 체결(P-U4-1 편향 문서화).
        #    fills_enabled=False(시간외) 면 진입 평가 전체 skip(검수 S2 — off-session leg 체결 차단).
        for p in [p for p in self.pending if p.symbol == symbol] if fills_enabled else []:
            if last <= p.price:
                self._fill_leg(
                    p, observed_last=last, now_iso=now_iso,
                    trading_date=trading_date, excd=excd,
                )
                self.pending.remove(p)
                report.fills.append(f"{symbol} leg{p.leg_index}@{p.price}")

        # 3) manage: 오픈 포지션 stop/target/time-stop (우선순위 = stop 먼저 — 보수)
        pos = self.positions.get(symbol)
        if pos is not None:
            pos.mfe_price = max(pos.mfe_price, last)
            pos.mae_price = min(pos.mae_price or last, last)
            pos.last_price = last
            pos.last_quote_trading_date = trading_date
            if last <= pos.stop:
                self._close(
                    pos,
                    arrival_price=last,
                    reason=(
                        ExitReason.PROTECTIVE_STOP_HIT
                        if pos.stop <= pos.initial_stop else ExitReason.TRAILING_STOP_HIT
                    ),
                    now_iso=now_iso,
                    market_exit=True,
                    execution_condition="STOP_MARKET_EXIT",
                )
                report.exits.append(f"{symbol} stop@{last}")
            elif last >= pos.target:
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
            elif sessions_held_fn is not None:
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
        return report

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
        observed_last: float,
        now_iso: str,
        trading_date: str,
        excd: str | None,
    ) -> None:
        pos = self.positions.get(leg.symbol)
        if pos is None:
            trade_id = uuid.uuid4().hex[:12]
            target_qty = leg.plan_target_qty if leg.plan_target_qty > 0 else leg.qty
            initial_risk_per_share = (
                leg.plan_total_risk_usd / target_qty
                if leg.plan_total_risk_usd > 0.0 and target_qty > 0
                else leg.price - leg.plan_stop
            )
            pos = UsShadowPosition(
                trade_id=trade_id,
                symbol=leg.symbol,
                strategy_id=leg.strategy_id,
                playbook=leg.playbook,
                qty=leg.qty,
                avg_price=leg.price,
                stop=leg.plan_stop,
                initial_stop=leg.plan_stop,
                target=leg.target,
                time_stop_sessions=leg.time_stop_sessions,
                entry_trading_date=trading_date,
                entry_ts=now_iso,
                market=market_from_excd(excd).value,
                mfe_price=leg.price,
                mae_price=leg.price,
                last_price=observed_last,
                last_quote_trading_date=trading_date,
                entry_arrival_price=observed_last,
                entry_arrival_notional=observed_last * leg.qty,
                entry_filled_qty=leg.qty,
                initial_risk_per_share=initial_risk_per_share,
                target_qty=target_qty,
                approval_lineage=dict(leg.approval_lineage),
            )
            self.positions[leg.symbol] = pos
            snapshot = EntrySnapshot(
                trade_id=trade_id,
                symbol=leg.symbol,
                market=market_from_excd(excd),
                side=TradeSide.LONG,
                entry_decision_ts=now_iso,
                target_qty=target_qty,
                entry_avg_fill_price_krw=leg.price,          # USD (모듈 docstring 통화 규약)
                initial_stop_price_krw=leg.plan_stop,
                initial_risk_per_share_krw=initial_risk_per_share,
                setup_archetype=leg.playbook,
                strategy_id=leg.strategy_id,
                entry_arrival_price_krw=observed_last,
                feature_snapshot={
                    "plan_id": leg.plan_id,
                    "leg_index": leg.leg_index,
                    "llm_selection": dict(leg.approval_lineage),
                },
            )
            self._emit(TradeEvent(
                event_id=f"{trade_id}:entry",
                event_type=TradeEventType.ENTRY_SNAPSHOT,
                trade_id=trade_id,
                ts=now_iso,
                payload=snapshot.to_dict(),
            ))
        else:
            new_qty = pos.qty + leg.qty
            pos.avg_price = (pos.avg_price * pos.qty + leg.price * leg.qty) / new_qty
            pos.qty = new_qty
            pos.entry_arrival_notional += observed_last * leg.qty
            pos.entry_filled_qty += leg.qty
            pos.entry_arrival_price = pos.entry_arrival_notional / pos.entry_filled_qty
        self._emit(TradeEvent(
            event_id=f"{pos.trade_id}:fill:leg{leg.leg_index}",
            event_type=TradeEventType.FILL,
            trade_id=pos.trade_id,
            ts=now_iso,
            payload={
                **TradeFill(
                    side=TradeSide.LONG,
                    qty=leg.qty,
                    price_krw=leg.price,
                    ts=now_iso,
                    fill_id=f"{pos.trade_id}:entry:leg{leg.leg_index}",
                    tranche_id=leg.leg_index,
                ).to_dict(),
                "symbol": leg.symbol,
                "leg_index": leg.leg_index, "plan_id": leg.plan_id,
                **self._fill_provenance(
                    observed_price=observed_last,
                    fill_price=leg.price,
                    qty=leg.qty,
                    now_iso=now_iso,
                    execution_side="BUY",
                    execution_condition="LIMIT_TOUCH",
                    trigger_price=leg.price,
                    gap_through=observed_last < leg.price,
                    market_fill=False,
                ),
            },
        ))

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
    ) -> None:
        exit_price = (
            fill_price
            if fill_price is not None
            else arrival_price * (1.0 - self._cost.slippage_bps / 10_000.0)
            if market_exit
            else arrival_price
        )
        net = realized_net_usd(pos.avg_price, exit_price, pos.qty, self._cost)
        self.realized_net_usd_total += net
        commission, sec_fee, taf = realized_costs_usd(
            pos.avg_price, exit_price, pos.qty, self._cost
        )
        risk_per_share = pos.initial_risk_per_share or (pos.avg_price - pos.initial_stop)
        pnl = compute_pnl_attribution(
            target_qty=max(pos.target_qty or pos.qty, pos.qty),
            closed_qty=pos.qty,
            entry_avg_fill_price=pos.avg_price,
            exit_avg_fill_price=exit_price,
            entry_arrival_price=pos.entry_arrival_price,
            exit_arrival_price=arrival_price,
            commission_krw=commission,
            securities_transaction_tax_krw=sec_fee + taf,
            agriculture_surtax_krw=0.0,
            initial_risk_per_share_krw=risk_per_share,
        )
        mfe_move = max(0.0, pos.mfe_price - pos.avg_price)
        mae_move = min(0.0, pos.mae_price - pos.avg_price)
        excursions = Excursions(
            mfe_pct=mfe_move / pos.avg_price * 100.0,
            mae_pct=mae_move / pos.avg_price * 100.0,
            mfe_r=mfe_move / risk_per_share if risk_per_share > 0.0 else None,
            mae_r=mae_move / risk_per_share if risk_per_share > 0.0 else None,
            mfe_bar=-1,
            mae_bar=-1,
        )
        self._emit(TradeEvent(
            event_id=f"{pos.trade_id}:exit-fill",
            event_type=TradeEventType.FILL,
            trade_id=pos.trade_id,
            ts=now_iso,
            payload={
                **TradeFill(
                    side=TradeSide.LONG,
                    qty=pos.qty,
                    price_krw=exit_price,
                    ts=now_iso,
                    fill_id=f"{pos.trade_id}:exit",
                ).to_dict(),
                "symbol": pos.symbol,
                **self._fill_provenance(
                    observed_price=arrival_price,
                    fill_price=exit_price,
                    qty=pos.qty,
                    now_iso=now_iso,
                    execution_side="SELL",
                    execution_condition=execution_condition,
                    trigger_price=(pos.target if reason is ExitReason.TAKE_PROFIT else pos.stop),
                    gap_through=(
                        arrival_price < pos.stop
                        if reason in {
                            ExitReason.PROTECTIVE_STOP_HIT,
                            ExitReason.TRAILING_STOP_HIT,
                        }
                        else arrival_price > pos.target
                        if reason is ExitReason.TAKE_PROFIT
                        else False
                    ),
                    market_fill=market_exit,
                ),
            },
        ))
        outcome = ClosedOutcome(
            exit_reason=reason,
            exit_tier=ExitTier.FINAL,
            closed_qty=pos.qty,
            exit_decision_ts=now_iso,
            exit_avg_fill_price_krw=exit_price,   # USD (통화 규약)
            exit_arrival_price_krw=arrival_price,
            final_stop_price_krw=pos.stop,
            excursions=excursions,
            pnl=pnl,
        )
        self._emit(TradeEvent(
            event_id=f"{pos.trade_id}:closed",
            event_type=TradeEventType.TRADE_CLOSED,
            trade_id=pos.trade_id,
            ts=now_iso,
            payload={**outcome.to_dict(), "net_usd": net},
        ))
        # 남은 pending(같은 심볼 2차 등)은 포지션 종결과 함께 reap — 청산된 thesis 에 재진입 금지
        self.pending = [p for p in self.pending if p.symbol != pos.symbol]
        del self.positions[pos.symbol]
