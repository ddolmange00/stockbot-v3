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
from dataclasses import dataclass
from datetime import datetime
from pathlib import Path

from engine.exit_attribution import TradeJournalWriter
from engine.position.models import Position, PositionError, PositionState
from engine.shared.contracts.candidate_schema import CandidateItem
from engine.shared.contracts.feed_models import PriceSnapshot
from engine.shared.contracts.trade_journal import (
    EntrySnapshot,
    Market,
    TradeEvent,
    TradeEventType,
    TradeFill,
    TradeSide,
    make_event_id,
)

log = logging.getLogger(__name__)

# 반사실 사이징 기본 R 예산(원). nominal fixed-R = floor(budget / per_share_risk) — risk_sizer 핵심식
# (risk_sizer.py:13)을 equity/tier/cap 없이 재현(shadow 는 실 계좌 자본 없음). cohort 지표는 R-multiple
# 기반(qty-독립·scale-invariant·trade_journal_cohort.py:72)이라 nominal 값은 측정 노브일 뿐 edge 에 무영향.
DEFAULT_SHADOW_RISK_BUDGET_KRW: float = 100_000.0


@dataclass
class ShadowPosition:
    """한 반사실 trade 의 in-memory 상태(진입 후 관리/청산까지 운반 · S2 에서 leg 누적 확장)."""

    position: Position
    trade_id: str
    entry_decision_ts: str  # 진입 패스의 관측 ts(iso, tz-aware) — holding_seconds(S2) 산출용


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
    ) -> None:
        if not math.isfinite(risk_budget_krw) or risk_budget_krw <= 0:
            raise ValueError(f"risk_budget_krw must be finite > 0, got {risk_budget_krw!r}")
        self._writer = TradeJournalWriter(log_dir)
        self._run_id = run_id
        self._risk_budget_krw = float(risk_budget_krw)
        # symbol → 진행 중 반사실 포지션(종목당 1). 완전청산(S2) 시 제거.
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


__all__ = ["DEFAULT_SHADOW_RISK_BUDGET_KRW", "ShadowBook", "ShadowPosition"]
