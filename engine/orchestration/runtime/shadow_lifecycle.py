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
    를 직접 보유하므로 ``allowed_playbooks[0]`` 을 **native stamp**(order_loop sink 는 candidate 부재로 None
    이던 것 — faithful-shadow 의 이점). 비용/net = D2 · git_sha policy_version = D5(현 None·날조 금지).

trade_id = ``f"{run_id}:{symbol}:{seq}"`` (재진입 = 새 seq = 새 trade_id · in-session 페어링 · cross-restart/
swing 페어링 = D7). 종목당 동시 1 반사실 포지션(order_loop already-managed 게이트 거울).
"""

from __future__ import annotations

import logging
import math
from dataclasses import dataclass, replace
from datetime import datetime
from pathlib import Path

from engine.exit_attribution import TradeJournalWriter, map_exit_reason
from engine.position.models import (
    ManageContext,
    ManageParams,
    ManageResult,
    Position,
    PositionAction,
    PositionError,
    PositionState,
)
from engine.position.position_manager import PositionManager
from engine.shared.contracts.candidate_schema import CandidateItem
from engine.shared.contracts.feed_models import PriceSnapshot
from engine.shared.contracts.trade_journal import (
    ClosedOutcome,
    EntrySnapshot,
    ExitReason,
    ExitTier,
    Market,
    TradeEvent,
    TradeEventType,
    TradeFill,
    TradeSide,
    make_event_id,
)
from engine.shared.quant.trade_attribution import compute_pnl_attribution

log = logging.getLogger(__name__)

# 반사실 사이징 기본 R 예산(원). nominal fixed-R = floor(budget / per_share_risk) — risk_sizer 핵심식
# (risk_sizer.py:13)을 equity/tier/cap 없이 재현(shadow 는 실 계좌 자본 없음). cohort 지표는 R-multiple
# 기반(qty-독립·scale-invariant·trade_journal_cohort.py:72)이라 nominal 값은 측정 노브일 뿐 edge 에 무영향.
DEFAULT_SHADOW_RISK_BUDGET_KRW: float = 100_000.0


@dataclass
class ShadowPosition:
    """한 반사실 trade 의 in-memory 상태(진입 → 관리/청산까지 운반).

    ``closed_qty_sum``·``exit_notional_sum`` = 모든 청산 leg(TP1/TP2 부분 + 최종)의 누적 — 완전청산 시
    ClosedOutcome 이 trade 전체(전 leg)의 closed_qty·exit VWAP 을 기록(부분익절 winner ~0R 왜곡 차단·sink 동형).
    """

    position: Position
    trade_id: str
    entry_decision_ts: str  # 진입 패스의 관측 ts(iso, tz-aware) — holding_seconds 산출용
    closed_qty_sum: int = 0
    exit_notional_sum: float = 0.0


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
    ) -> None:
        if not math.isfinite(risk_budget_krw) or risk_budget_krw <= 0:
            raise ValueError(f"risk_budget_krw must be finite > 0, got {risk_budget_krw!r}")
        self._writer = TradeJournalWriter(log_dir)
        self._run_id = run_id
        self._risk_budget_krw = float(risk_budget_krw)
        # faithful mirror: order_loop 과 동일한 PositionManager(stop_hit/tp1/tp2/trail). ⚠️ manage_params
        # 미지정 = ManageParams() default(order_loop env 미설정 시와 동일) — observe 배선(S3)이 order_loop 과
        # 같은 env-tuned params 를 주입해 완전 일치시킨다(현 default = 충실한 baseline).
        self._manager = PositionManager(manage_params)
        # symbol → 진행 중 반사실 포지션(종목당 1). 완전청산 시 제거.
        self.positions: dict[str, ShadowPosition] = {}
        self._entry_seq = 0  # 결정론 trade_id 카운터(wall-clock/random 금지)

    # ------------------------------------------------------------------ 진입
    def consider_entry(
        self,
        candidate: CandidateItem,
        snapshot: PriceSnapshot,
        *,
        would_trigger: bool,
        now: datetime,
    ) -> bool:
        """would_trigger 한 후보를 반사실 진입(실관측가)·ENTRY_SNAPSHOT+FILL emit. 진입 시 True.

        진입 거부(False·honest): not would_trigger / 이미 반사실 보유(종목당 1) / 관측가 비유한 /
        scenario_stop 부재 또는 stop>=price(long per_share_risk<=0) / qty<1 / Position 계약 위반.
        """
        sym = candidate.symbol
        if not would_trigger or sym in self.positions:
            return False
        entry_price = snapshot.price
        stop = candidate.scenario_stop
        # long 반사실: 관측가 진입 ∧ stop 이 진입가 아래(0<stop<price) 여야 per_share_risk>0.
        if (
            stop is None
            or not math.isfinite(entry_price)
            or not math.isfinite(stop)
            or not (entry_price > stop > 0.0)
        ):
            return False
        per_share_risk = entry_price - stop
        qty = self._size(per_share_risk)
        if qty < 1:
            return False
        try:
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
                state=PositionState.INITIAL_RISK,
            )
        except PositionError as exc:  # 계약 위반(이론상 위 가드가 차단) — 배치 보호 skip + 경고
            log.warning(
                "shadow_entry_build_skip",
                extra={"symbol": sym, "error": repr(exc)},
            )
            return False
        self._entry_seq += 1
        trade_id = f"{self._run_id}:{sym}:{self._entry_seq}"
        ts = now.isoformat()
        # 진입 FILL + ENTRY_SNAPSHOT(함께 1회). 반사실 체결가 = 관측가(시뮬 broker 금지·DD-3).
        self._emit_fill("shadow_entry_fill", trade_id, qty, entry_price, ts)
        snap_ev = self._build_entry_snapshot(candidate, pos, trade_id, ts)
        self._emit(
            TradeEvent(
                event_id=make_event_id("shadow_entry_snapshot", trade_id, None, qty, entry_price, ""),
                event_type=TradeEventType.ENTRY_SNAPSHOT,
                trade_id=trade_id,
                ts=ts,
                payload=snap_ev.to_dict(),
            )
        )
        self.positions[sym] = ShadowPosition(position=pos, trade_id=trade_id, entry_decision_ts=ts)
        return True

    def _size(self, per_share_risk: float) -> int:
        """nominal fixed-R: floor(budget / per_share_risk). per_share_risk>0 보장(호출부 가드)."""
        if per_share_risk <= 0:
            return 0
        return int(self._risk_budget_krw // per_share_risk)

    # ------------------------------------------------------------------ 관리·청산
    def consider_manage(
        self, symbol: str, snapshot: PriceSnapshot, *, now: datetime
    ) -> None:
        """한 반사실 포지션을 관측가로 1틱 관리·청산. order_loop 과 동일한 PositionManager.manage 사용.

        order_loop 은 청산이 deferred(submit SELL → reconcile → ``_apply_exit_fills`` 가 qty 감소·realized)
        지만, 반사실엔 broker/OSM 가 없으므로 manage 결과를 **즉시 관측가로 체결**(``_manage_position`` 의
        stop/state/high 갱신 + ``_apply_exit_fills`` 의 qty 감소·realized 를 한 틱에). 실제도 market SELL 이
        초 단위로 관측가 근처 체결되므로 충실. **반사실 체결가 = 관측가**(``snapshot.price``·시뮬 broker 금지·
        DD-3): manage 의 ``exit_price``(tp_target/stop)는 트리거 레벨일 뿐, 실 체결은 관측가.

        emit(가산): stop 상향 시 STOP_MOVED · 청산(PARTIAL/FULL) 시 EXIT_SIGNAL + exit FILL · 완전청산 시
        TRADE_CLOSED + ClosedOutcome(gross·net/cost=D2). 완전청산 = ``new_qty_open <= 0`` (FULL_EXIT 또는
        PARTIAL 이 잔량을 비운 경우 둘 다 포착).
        """
        sp = self.positions.get(symbol)
        if sp is None:
            return
        pos = sp.position  # 적용 前 스냅샷(map_exit_reason 은 이 current/initial stop 으로 사유 분류)
        price = snapshot.price
        result = self._manager.manage(
            pos, ManageContext(last_price=price, data_ok=snapshot.has_finite_price())
        )
        ts = now.isoformat()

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
                    },
                )
            )

        # 2) 청산(PARTIAL/FULL): EXIT_SIGNAL + 관측가 exit FILL + leg 누적.
        is_exit = result.action in (PositionAction.PARTIAL_EXIT, PositionAction.FULL_EXIT)
        if is_exit and result.exit_qty >= 1:
            fill_price = price  # 반사실 체결가 = 관측가(DD-3)
            cls = map_exit_reason(result.reason, pos.current_stop, pos.initial_stop)
            if cls is not None:
                self._emit(
                    TradeEvent(
                        event_id=make_event_id(
                            "shadow_exit_signal", sp.trade_id, None, result.exit_qty,
                            result.new_stop_loss, result.reason,
                        ),
                        event_type=TradeEventType.EXIT_SIGNAL,
                        trade_id=sp.trade_id,
                        ts=ts,
                        payload={
                            "symbol": symbol,
                            "exit_reason": cls.exit_reason.value,
                            "exit_tier": cls.exit_tier.value,
                            "exit_qty": result.exit_qty,
                            "reason": result.reason,
                        },
                    )
                )
            self._emit_fill("shadow_exit_fill", sp.trade_id, result.exit_qty, fill_price, ts)
            sp.closed_qty_sum += result.exit_qty
            sp.exit_notional_sum += fill_price * result.exit_qty

        # 3) 포지션 적용. 완전청산이면 TRADE_CLOSED + book 제거, 아니면 new_* 로 재구성(계속 관리).
        if result.new_qty_open <= 0:
            outcome = self._build_closed_outcome(pos, result, sp, now)
            self._emit(
                TradeEvent(
                    event_id=make_event_id(
                        "shadow_trade_closed", sp.trade_id, None, sp.closed_qty_sum,
                        outcome.exit_avg_fill_price_krw, "",
                    ),
                    event_type=TradeEventType.TRADE_CLOSED,
                    trade_id=sp.trade_id,
                    ts=ts,
                    payload=outcome.to_dict(),
                )
            )
            del self.positions[symbol]
        else:
            sp.position = replace(
                pos,
                current_stop=result.new_stop_loss,
                qty_open=result.new_qty_open,
                high_water_price=result.new_high_water,
                state=result.new_state,
            )

    # ------------------------------------------------------------------ emit (fail-soft)
    def _emit(self, event: TradeEvent) -> None:
        """단일 TradeEvent append. I/O/직렬화 실패가 관찰 패스를 죽이지 않게 per-event 격리(honest 로그)."""
        try:
            self._writer.emit(event)
        except Exception as exc:  # sink 예외는 관찰로 새지 않게(관찰 보호 우선)
            log.warning(
                "shadow_journal_emit_failed",
                extra={"event_type": getattr(event, "event_type", None), "error": repr(exc)},
            )

    def _emit_fill(self, source: str, trade_id: str, qty: int, price: float, ts: str) -> None:
        """반사실 FILL 1회. event_id = (source, trade_id, qty, price) stable dedup(ts 제외·멱등)."""
        fill = TradeFill(side=TradeSide.LONG, qty=qty, price_krw=price, ts=ts, fill_id=trade_id)
        self._emit(
            TradeEvent(
                event_id=make_event_id(source, trade_id, None, qty, price, ""),
                event_type=TradeEventType.FILL,
                trade_id=trade_id,
                ts=ts,
                payload=fill.to_dict(),
            )
        )

    # ------------------------------------------------------------------ builder (pure)
    def _build_entry_snapshot(
        self, candidate: CandidateItem, pos: Position, trade_id: str, ts: str
    ) -> EntrySnapshot:
        """진입 동결 EntrySnapshot. setup_archetype = allowed_playbooks[0](D1 native)·look-ahead-safe."""
        archetype = candidate.allowed_playbooks[0] if candidate.allowed_playbooks else None
        # scan-time provenance(cohort 축) — look-ahead prefix(exit_/realized_/mfe/... ) 미저촉.
        feature_snapshot: dict[str, object] = {
            "run_id": self._run_id,
            "candidate_types": list(candidate.candidate_types),
            "allowed_playbooks": list(candidate.allowed_playbooks),
            "market_cap_krw": candidate.market_cap_krw,
            "scenario_entry": candidate.scenario_entry,
            "scenario_stop": candidate.scenario_stop,
            "scenario_target": candidate.scenario_target,
        }
        return EntrySnapshot(
            trade_id=trade_id,
            symbol=pos.symbol,
            market=Market.UNKNOWN,  # KOSPI/KOSDAQ 매핑 미보유 — honest(날조 금지·sink 동형)
            side=TradeSide.LONG,
            entry_decision_ts=ts,
            target_qty=pos.qty_initial,
            entry_avg_fill_price_krw=pos.entry_price,  # 반사실 체결가 = 관측가
            initial_stop_price_krw=pos.initial_stop,
            initial_risk_per_share_krw=pos.per_share_risk,  # = entry - stop (1R)
            setup_archetype=archetype,  # D1 native stamp(shadow 는 candidate 보유)
            entry_arrival_price_krw=pos.entry_price,  # market-style 관측가 = arrival proxy
            feature_snapshot=feature_snapshot,
            policy_version=None,  # git_sha 미배선 — D5(run_id 는 feature_snapshot 에)
        )

    def _build_closed_outcome(
        self, pos: Position, result: ManageResult, sp: ShadowPosition, now: datetime
    ) -> ClosedOutcome:
        """완전청산 → ClosedOutcome(trade 전체 leg 합산·gross). 산출 불가 항목 None/UNKNOWN(honest·날조 금지).

        ``pos`` = 청산 트리거 직전 스냅샷(current/initial stop 으로 exit_reason 분류). closed_qty·exit VWAP =
        모든 leg(TP1/TP2 + 최종) 누적(부분익절 trade 의 realized_gross 충실). 비용(D2)·excursions(경로 미보존)·
        net/giveback = None.
        """
        cls = map_exit_reason(result.reason, pos.current_stop, pos.initial_stop)
        exit_reason: ExitReason = ExitReason.UNKNOWN_RECONCILED_EXIT
        exit_tier: ExitTier = ExitTier.NONE
        if cls is not None:
            exit_reason, exit_tier = cls.exit_reason, cls.exit_tier

        total_qty = sp.closed_qty_sum
        exit_vwap = sp.exit_notional_sum / total_qty if total_qty > 0 else None

        pnl = None
        if exit_vwap is not None and exit_vwap > 0:
            try:
                # 비용(commission/STT) loop 미보유 → realized_net/R None(추정 금지·D2). realized_gross 는 채움.
                pnl = compute_pnl_attribution(
                    target_qty=max(pos.qty_initial, total_qty),
                    closed_qty=total_qty,
                    entry_avg_fill_price=pos.entry_price,
                    exit_avg_fill_price=exit_vwap,
                    initial_risk_per_share_krw=pos.per_share_risk,
                )
            except ValueError as exc:
                log.warning("shadow_pnl_skip", extra={"symbol": pos.symbol, "error": repr(exc)})

        return ClosedOutcome(
            exit_reason=exit_reason,
            exit_tier=exit_tier,
            closed_qty=total_qty,
            exit_decision_ts=None,
            exit_arrival_price_krw=None,
            exit_avg_fill_price_krw=exit_vwap,
            final_stop_price_krw=pos.current_stop,
            holding_seconds=self._holding_seconds(sp.entry_decision_ts, now),
            max_data_age_seconds=None,
            excursions=None,  # 경로 미보존(틱당 1스냅샷) — honest None(봇 가동 후 path 추적 시 enrich)
            giveback_r=None,  # mfe_r·realized_r(net) 둘 다 None(비용/경로 부재)
            pnl=pnl,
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


__all__ = ["DEFAULT_SHADOW_RISK_BUDGET_KRW", "ShadowBook", "ShadowPosition"]
