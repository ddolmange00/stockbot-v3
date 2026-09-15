"""flow/10 ⑥ order_loop TradeEvent sink — fill/manage/exit 경로의 가산 관측 (학습루프 live 배선).

``order_loop`` 의 SYNC/PROTECT phase 가 fill/manage/exit 확정 **후** 이 sink 를 호출해 :class:`TradeEvent`
를 ``trade_events.jsonl`` 로 흘린다(:class:`trade.learn.exit_attribution.TradeJournalWriter`). 19 청산 →
attribution → 04 랭킹 환류 물리 배선의 마지막 조각.

설계 불변식 (flow/10/plan/02·order-path 최상):
  - **기존 주문/체결/realized/포지션 경로 1bit 무변경**: 이 sink 는 order-path helper 본문을 건드리지 않고
    phase 합성층에서 **이미 산출된 행(FillBuildRow/ExitFillRow/ManageEvalRow/ExitSubmissionRow) + 이미
    변형된 managed/osm/sidecar 만 READ** 한다(가산 관측). 결정·체결에 영향 0.
  - **fail-soft**: 개별 emit 실패가 배치/틱을 죽이지 않는다(per-event try → honest 로그 + skip). 호출부
    (order_loop phase)도 observe_* 전체를 try/except 로 감싼다(이중·주문 보호 우선).
  - **멱등**: event_id = :func:`make_event_id` 로 fill 데이터(order_id·qty·price)에서 도출 — ts 는 식별에서
    제외(stable identity)해 재관측/재시작 시 동일 fill = 동일 id = dedup. ``TradeEvent.ts`` 는 관측 시각
    (정보용)이며 **틱 now 를 주입**받는다(hidden-clock 금지).
  - **honest-None**: excursions(경로 미보존)·net P&L/R(비용 미보유)·setup_archetype/market(loop 레벨
    provenance 부재) 는 None/UNKNOWN — 날조 금지(원칙 A). 실제 산출 가능한 것만 채운다.

cross-tick 페어링 상태는 LoopLedger 를 건드리지 않고 이 객체가 보유한다(standalone order_tick = sink None =
무emit, 기존 테스트 무영향). trade_id = 진입 BUY 의 OSM order_id(유일·재진입 시 새 id).

⚠️ **정직한 경계(post-launch 후속 슬라이스 대상)**:
  1. **in-session 페어링만**: 페어링 상태는 in-memory. **프로세스 재시작/overnight(swing) trade 는 페어링
     불가** — 진입이 이전 세션에 있던 포지션의 청산은 trade_id 가 없어 **저널되지 않는다(orphan 미생성·skip)**.
     cross-restart/swing 저널은 durable 페어링 bridge(별 슬라이스) 필요. day-sleeve(intraday)는 완전 동작.
  2. **cohort 환류 비활성(현 상태)**: ``setup_archetype`` (loop 레벨 미plumb) 와 ``realized_r_multiple``
     (비용 미배선→net None) 가 항상 None → ``build_cohort_stats`` 가 전부 ineligible 로 필터. **물리경로
     (writer→file→build_closed_trades→ClosedTrade)는 배선·증명됨**; cohort→04 랭킹 환류는 setup_archetype
     plumbing + KR 비용 모델 배선(원칙 G·post-launch 측정 슬라이스) 후 활성. 현 단계는 shadow 데이터 축적용.
  3. ``holding_seconds`` = 진입 **결정** ts → 청산 관측 ts 차(fill→fill 정밀 보유시간 아님·근사).
"""

from __future__ import annotations

import logging
from datetime import datetime
from pathlib import Path
from typing import TYPE_CHECKING

from stockbot.execution.brokers.shadow_broker import Side
from stockbot.learning.exit_attribution import TradeJournalWriter, map_exit_reason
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
    TradeEvent,
    TradeEventType,
    TradeFill,
    TradeSide,
    make_event_id,
)
from stockbot.shared.quant.trade_attribution import compute_pnl_attribution
from stockbot.shared.utils.policy_lineage import PolicyLineage

if TYPE_CHECKING:  # 런타임 import 0 (order_loop ↔ sink 순환 회피) — 타입 힌트 전용.
    from stockbot.app.runtime.order_loop import (
        ExitFillRow,
        ExitSubmissionRow,
        FillBuildRow,
        ManageEvalRow,
        OrderRuntime,
    )
    from stockbot.position.models import Position

log = logging.getLogger(__name__)

# 청산 SELL 을 제출한(=ClosedOutcome 의 exit_reason 운반 대상) ExitSubmissionRow.action.
_EXIT_SUBMIT_ACTIONS: frozenset[str] = frozenset(
    {"full_exit", "partial_exit", "stale_protective_exit"}
)

# 강제청산(governor)류 reason 문자열 → typed ExitReason. _submit_market_sell 은 action="full_exit"
# 공용이라 stale 처럼 action 으로 구분 불가 → reason 문자열로 매핑(원칙 A·string 미발명·map_exit_reason
# 의 governor 우선 경로로 흘려 UNKNOWN fallthrough 차단). S0D-D1 anticipatory.
# STR-3(2026-09-15): ``session_forced_flat`` 행은 그 생산자(EOD 강제청산)와 함께 삭제됐다 —
# ``ExitReason.SESSION_FORCED_FLAT`` 자체는 구 원장 레코드 판독을 위해 어휘로 남는다.
_FORCED_EXIT_GOVERNOR: dict[str, ExitReason] = {
    "anticipatory_stop": ExitReason.ANTICIPATORY_STOP,
    # S0D M-6(live 배선 s2): 보유 중 DART 악재공시 즉시청산. action="full_exit" 공용이라 reason 으로
    # 구분(anticipatory 와 동형) — map_exit_reason 도 "news_invalidation"→NEWS_INVALIDATION FINAL 등록.
    "news_invalidation": ExitReason.NEWS_INVALIDATION,
}


class TradeJournalSink:
    """order_loop fill/manage/exit 경로 → TradeEvent 원장. 페어링 상태 보유·전 emit fail-soft."""

    def __init__(
        self,
        log_dir: str | Path,
        *,
        session_date: str | None = None,
        policy_lineage: PolicyLineage | None = None,
    ) -> None:
        # session_date(KST·D4 날짜파티션): None=legacy 단일 파일(byte-identical), YYYY-MM-DD=날짜파티션.
        # order_loop 는 부팅 시 None 으로 생성하고 매 틱 trading_date 로 bind(아래)·sink emit/페어링 로직 무변경.
        self._log_dir = log_dir
        self._session_date = session_date
        self._writer = TradeJournalWriter(log_dir, session_date=session_date)
        self._policy_lineage = policy_lineage
        # symbol → 진행 중 trade 의 trade_id(진입 BUY order_id). build 시 stamp·완전청산 시 clear.
        self.trade_id_by_symbol: dict[str, str] = {}
        # ENTRY_SNAPSHOT 을 이미 emit 한 진입 BUY order_id(terminal 1회 멱등).
        self.finalized_entry_orders: set[str] = set()
        # SELL osm_order_id → 청산 사유 운반(SELL sidecar 는 decision=None 이라 reason 미보유 — 실측).
        self.exit_reason_by_order: dict[str, dict[str, object]] = {}
        # trade_id → 진입 동결 시점 컨텍스트(holding_seconds 등 ClosedOutcome 산출용).
        self.entry_ctx_by_trade: dict[str, dict[str, object]] = {}

    # ------------------------------------------------------------------ D4 날짜파티션 회전
    def bind_session_date(self, session_date: str) -> None:
        """trade_events 파티션을 ``session_date``(KST trading_date) 로 회전(D4). order_tick 이 매 틱 이미
        산출한 trading_date 로 호출(추가 clock read 0). 같은 날짜면 no-op(within-day event_id dedup `_seen`
        보존). 날짜 롤(자정) 시에만 새 ``trade_events-<date>.jsonl`` writer 로 교체(닫힌 날짜=immutable·
        retention 안전). ``trade_events_filename`` 이 date 포맷을 검증하므로 잘못된 값은 fail-loud. 순수 경로
        스왑(I/O 0) — 페어링 상태(trade_id_by_symbol 등)는 그대로(read 시 cross-file 페어링은 builder 가 처리)."""
        if session_date == self._session_date:
            return
        self._session_date = session_date
        self._writer = TradeJournalWriter(self._log_dir, session_date=session_date)

    # ------------------------------------------------------------------ emit (fail-soft)
    def _emit(self, event: TradeEvent) -> None:
        """단일 TradeEvent append. I/O/직렬화 실패가 배치를 죽이지 않게 per-event 격리(honest 로그)."""
        try:
            self._writer.emit(event)
        except Exception as exc:  # sink 는 어떤 예외도 order tick 으로 새지 않게(주문 보호 우선)
            log.warning(
                "trade_journal_emit_failed",
                extra={"event_type": getattr(event, "event_type", None), "error": repr(exc)},
            )

    # ------------------------------------------------------------------ PROTECT phase
    def observe_protect(
        self,
        rt: OrderRuntime,
        managed: dict[str, Position],
        manage_evals: dict[str, ManageEvalRow],
        exit_submissions: dict[str, ExitSubmissionRow],
        pre_manage_stops: dict[str, float],
        now: datetime,
    ) -> None:
        """manage 확정 후 STOP_MOVED/EXIT_SIGNAL emit + 제출 청산의 reason 스탬프(ClosedOutcome 운반)."""
        ts = now.isoformat()

        # 1) 제출된 청산 SELL 의 사유를 order_id 로 운반(완전청산 fill 시 ClosedOutcome 가 읽음).
        for row in exit_submissions.values():
            if row.submitted and row.osm_order_id and row.action in _EXIT_SUBMIT_ACTIONS:
                # governor(typed ExitReason 우선): stale=action 기반, anticipatory=reason 기반
                # (동일 action="full_exit" 이라 reason 으로 구분). None 이면 map_exit_reason 이 manage
                # reason(stop_hit/tp)으로 분류. 미매핑 강제청산이 UNKNOWN 으로 새는 것 차단(S1 수정).
                governor = (
                    ExitReason.DATA_STALE_FORCED_EXIT
                    if row.action == "stale_protective_exit"
                    else _FORCED_EXIT_GOVERNOR.get(row.reason)
                )
                self.exit_reason_by_order[row.osm_order_id] = {
                    "reason": row.reason,
                    "governor": governor,
                    "decision_ts": ts,
                    # STR-19: 그 청산을 만든 decider 숫자를 SELL order 에 동승시킨다 — 체결이
                    # 다음 틱에 와도 ClosedOutcome 이 같은 숫자로 문장을 만든다(재계산 0).
                    "reason_facts": dict(
                        _ev.reason_facts
                        if (_ev := manage_evals.get(row.symbol)) is not None else {}
                    ),
                }

        # 2) MANAGE_DECISION: 코어가 실제 평가한 선택과 탈락 대안을 그대로 보존한다. decision=None 은
        # 구 호출부/강제 외부판정으로 코어 근거가 없는 상태이므로 이벤트를 꾸며내지 않는다.
        for sym, ev in manage_evals.items():
            trade_id = self.trade_id_by_symbol.get(sym)
            if trade_id is None or ev.decision is None or ev.evaluated_at_utc is None:
                continue
            eid = make_event_id(
                "manage_decision", trade_id, ev.evaluated_at_utc, ev.exit_qty,
                ev.new_stop_loss, f"{ev.action}:{ev.reason}",
            )
            self._emit(TradeEvent(
                event_id=eid,
                event_type=TradeEventType.MANAGE_DECISION,
                trade_id=trade_id,
                ts=ev.evaluated_at_utc,
                payload={
                    "symbol": sym,
                    "evaluated_at_utc": ev.evaluated_at_utc,
                    "decision": ev.decision,
                    "priced": ev.priced,
                    "snapshot_age_sec": ev.snapshot_age_sec,
                },
            ))

        # 3) STOP_MOVED: stop 이 실제로 올라간 모든 eval(raise-only·new>prev). TRAIL/TIGHTEN_SL 의 연속/
        #    이산 상향뿐 아니라 PARTIAL_EXIT(TP1) 에 동반되는 breakeven 상향도 포착(deep-review MINOR).
        #    HOLD(new==prev)·FULL_EXIT stop_hit(상향 아님)은 new>prev 가 아니라 자연히 제외.
        for sym, ev in manage_evals.items():
            prev = pre_manage_stops.get(sym)
            if prev is None or not ev.new_stop_loss > prev:
                continue
            trade_id = self.trade_id_by_symbol.get(sym)
            if trade_id is None:
                continue
            eid = make_event_id("stop_moved", trade_id, None, None, ev.new_stop_loss, "")
            self._emit(TradeEvent(
                event_id=eid, event_type=TradeEventType.STOP_MOVED, trade_id=trade_id, ts=ts,
                payload={"symbol": sym, "new_stop": ev.new_stop_loss, "prev_stop": prev,
                         "action": ev.action, "reason": ev.reason,
                         # STR-19: 스톱을 **왜** 올렸나 — 코드 + decider 가 본 숫자(shadow 동형).
                         **reason_stamp(manage_event_reason(ev.reason), ev.reason_facts)},
            ))

        # 4) EXIT_SIGNAL: manage 가 청산을 요청한 틱(경로 분석용·builder round-trip 미사용). position 은 아직
        #    managed 에 존재(FULL/PARTIAL_EXIT 는 pop 안 함) → current/initial stop 으로 사유 분류.
        for sym, ev in manage_evals.items():
            if not ev.would_exit:
                continue
            pos = managed.get(sym)
            trade_id = self.trade_id_by_symbol.get(sym)
            if pos is None or trade_id is None:
                continue
            cls = map_exit_reason(
                ev.reason, pos.current_stop, pos.initial_stop, position_state=pos.state,
                entry_price=pos.entry_price,  # W2-1: 평단 아래 스톱은 BREAKEVEN 라벨 자격 없음
            )
            if cls is None:
                continue
            eid = make_event_id("exit_signal", trade_id, None, ev.exit_qty, ev.new_stop_loss, ev.reason)
            self._emit(TradeEvent(
                event_id=eid, event_type=TradeEventType.EXIT_SIGNAL, trade_id=trade_id, ts=ts,
                payload={"symbol": sym, "exit_reason": cls.exit_reason.value,
                         "exit_tier": cls.exit_tier.value, "exit_qty": ev.exit_qty,
                         "reason": ev.reason,
                         **reason_stamp(
                             exit_event_reason(cls.exit_reason, cls.exit_tier), ev.reason_facts,
                         )},
            ))

    # ------------------------------------------------------------------ SYNC phase
    def observe_sync(
        self,
        rt: OrderRuntime,
        managed: dict[str, Position],
        fill_rows: tuple[FillBuildRow, ...],
        exit_fills: tuple[ExitFillRow, ...],
        pre_exit_positions: dict[str, Position],
        now: datetime,
    ) -> None:
        """D'(build/grow)·D''(exit fill) 확정 후 FILL/ENTRY_SNAPSHOT/exit-FILL/TRADE_CLOSED emit.

        FILL 은 **주문(order)-terminal 에서 1회만** emit(qty=최종 cum). 한 주문의 중간 cum 스냅샷은 겹쳐
        합산 시 double-count 되지만, 서로 다른 주문(진입·TP1·최종청산)은 disjoint 라 sum-correct(데이터 무결성).
        """
        ts = now.isoformat()
        orders = {r.order_id: r for r in rt.observe.osm.all_orders()}

        # 1) trade_id 배정(첫 build = trade 시작). FILL 은 아래 terminal 게이트에서 1회 emit(중간 cum 누적 X).
        for row in fill_rows:
            if row.built and not row.grown:
                self.trade_id_by_symbol[row.symbol] = row.osm_order_id  # 진입 BUY id = trade_id

        # 2) 진입 terminal: FILL + ENTRY_SNAPSHOT 를 함께 1회(최종 VWAP 확정·미finalize·이 trade 의 진입 order).
        for order_id, rec in orders.items():
            if rec.side is not Side.BUY or not rec.is_terminal or rec.cum_filled_qty <= 0:
                continue
            if order_id in self.finalized_entry_orders:
                continue
            sym = rec.symbol
            if self.trade_id_by_symbol.get(sym) != order_id:
                continue  # 이 symbol 의 현재 trade 진입 order 가 아님(재진입/혼재/boot-recovered) → skip
            pos = managed.get(sym)
            sidecar = rt.sidecar.get(order_id)
            dec = sidecar.decision if sidecar is not None else None
            if pos is None or dec is None:
                continue  # 동일 틱 pop(이론상 불가·exit 는 BUY terminal 후) / orphan → honest skip
            snapshot = self._build_entry_snapshot(order_id, pos, dec)
            if snapshot is None:
                continue
            # 진입 FILL(order terminal·cum=최종·1회). price = order VWAP(없으면 position VWAP).
            entry_px = rec.avg_fill_price if rec.avg_fill_price is not None else pos.entry_price
            self._emit_fill(
                "entry_fill", order_id, rec.cum_filled_qty, entry_px, order_id, ts,
                # live 진입 경로는 order_loop 단일 지점이고 **어떤 진입 경로였는지**(즉시·사다리
                # leg·지정가 눌림)를 loop 가 운반하지 않는다. 그래서 사유 코드를 각인하지 않는다 —
                # 전건을 ENTRY_IMMEDIATE 로 박으면 원장이 "전부 즉시 진입"이라고 거짓말한다
                # (미상은 미상으로 둔다·원칙 D). 경로를 운반하게 되면 그때 코드를 각인한다.
                reason_code=None,
                reason_facts=None,
            )
            self._emit(TradeEvent(
                event_id=make_event_id("entry_snapshot", order_id, None, snapshot.target_qty,
                                       snapshot.entry_avg_fill_price_krw, ""),
                event_type=TradeEventType.ENTRY_SNAPSHOT, trade_id=order_id, ts=ts,
                payload=snapshot.to_dict(),
            ))
            self.finalized_entry_orders.add(order_id)
            self.entry_ctx_by_trade[order_id] = {
                "entry_decision_ts": dec.decided_at_utc,
                "entry_arrival_price_krw": dec.entry_price,
            }

        # 3) 청산 FILL(SELL order-terminal 1회) + 완전청산 시 TRADE_CLOSED.
        for row in exit_fills:
            sym = row.symbol
            trade_id = self.trade_id_by_symbol.get(sym)
            if trade_id is None:
                continue  # in-session 진입 추적 없음(boot-recovered/seeded) → 페어링 불가 → orphan 미생성
            rec = orders.get(row.osm_order_id)
            # closed=True ⟺ SELL FILLED(terminal). closed=False 라도 order 가 FILLED(=TP 부분청산 완료)면
            # terminal → 1회 FILL. 아직 working(PARTIALLY_FILLED)이면 미emit(중간 cum 누적 double-count 회피).
            sell_terminal = bool(rec.is_terminal) if rec is not None else row.closed
            if sell_terminal:
                _exit_info = self.exit_reason_by_order.get(row.osm_order_id, {})
                _exit_cls = (
                    map_exit_reason(
                        str(_exit_info.get("reason", "")),
                        pos_now.current_stop, pos_now.initial_stop,
                        governor_exit_reason=_exit_info.get("governor"),  # type: ignore[arg-type]
                        position_state=pos_now.state,
                        entry_price=pos_now.entry_price,
                    )
                    if (pos_now := pre_exit_positions.get(sym) or managed.get(sym)) is not None
                    else None
                )
                self._emit_fill(
                    "exit_fill", row.osm_order_id, row.filled_qty, row.fill_price, trade_id, ts,
                    reason_code=(
                        exit_event_reason(_exit_cls.exit_reason, _exit_cls.exit_tier)
                        if _exit_cls is not None else None
                    ),
                    reason_facts={
                        **(
                            _exit_info["reason_facts"]
                            if isinstance(_exit_info.get("reason_facts"), dict) else {}
                        ),
                        "qty": row.filled_qty, "price": row.fill_price,
                    },
                )
                # scale-out 충실: TP1/TP2 부분익절 leg 의 청산량·notional 을 trade 단위로 누적해 최종
                # TRADE_CLOSED 가 trade 전체(모든 leg)의 closed_qty·exit VWAP 을 기록(최종 leg만 기록 시
                # 부분익절 winner 가 ~0R 로 왜곡되는 attribution 버그 차단).
                ctx = self.entry_ctx_by_trade.setdefault(trade_id, {})
                ctx["closed_qty_sum"] = int(ctx.get("closed_qty_sum", 0)) + row.filled_qty
                ctx["exit_notional_sum"] = (
                    float(ctx.get("exit_notional_sum", 0.0)) + row.fill_price * row.filled_qty
                )
            if not row.closed:
                # 부분익절 leg 의 사유는 최종 close 가 읽지 않는다(최종 leg 사유만 사용) → terminal 시 prune
                # (exit_reason_by_order 무한증가 차단·deep-review MINOR). working(non-terminal)이면 유지.
                if sell_terminal:
                    self.exit_reason_by_order.pop(row.osm_order_id, None)
                continue
            # 완전청산 → TRADE_CLOSED + ClosedOutcome. 포지션은 D'' 가 pop 했으므로 pre_exit 스냅샷에서 읽음.
            pos = pre_exit_positions.get(sym)
            outcome = self._build_closed_outcome(row, pos, trade_id, now)
            self._emit(TradeEvent(
                event_id=make_event_id("trade_closed", row.osm_order_id, None, row.filled_qty,
                                       row.fill_price, ""),
                event_type=TradeEventType.TRADE_CLOSED,
                trade_id=trade_id, ts=ts, payload=outcome.to_dict(),
            ))
            # 페어링 상태 clear(재진입 = 새 trade_id·[[project-stale-ledger-reentry-fix-20260612]] 정합).
            self.entry_ctx_by_trade.pop(trade_id, None)
            self.trade_id_by_symbol.pop(sym, None)
            self.exit_reason_by_order.pop(row.osm_order_id, None)

    def _emit_fill(self, source: str, order_id: str, qty: int, price: float | None,
                   trade_id: str, ts: str, *, reason_code: EventReason | None = None,
                   reason_facts: dict[str, object] | None = None) -> None:
        """한 주문의 terminal FILL 1회(qty=최종 cum). event_id = (source, order_id, qty, price) stable dedup.

        ``reason_code``/``reason_facts`` (STR-19) = 이 체결을 만든 사유와 그 판정이 소비한 숫자.
        자연어는 저장하지 않는다(표면이 ``render_reason`` 으로 만든다).
        """
        fill = TradeFill(side=TradeSide.LONG, qty=qty, price_krw=price if price is not None else 0.0,
                         ts=ts, fill_id=order_id,
                         reason_code=reason_code.value if reason_code is not None else None,
                         reason_facts=clean_facts(reason_facts))
        self._emit(TradeEvent(
            event_id=make_event_id(source, order_id, None, qty, price, ""),
            event_type=TradeEventType.FILL, trade_id=trade_id, ts=ts, payload=fill.to_dict(),
        ))

    # ------------------------------------------------------------------ builders (pure)
    def _build_entry_snapshot(
        self, trade_id: str, pos: Position, dec: object
    ) -> EntrySnapshot | None:
        """진입 동결 EntrySnapshot 조립. feature_snapshot = 결정-시점 provenance(look-ahead-safe)."""
        decided_at = getattr(dec, "decided_at_utc", "")
        if not isinstance(decided_at, str) or not decided_at:
            # decided_at_utc 가 비면 build_closed_trades 의 _req_str 가 read 시 reject(silent drop) →
            # write-read 비대칭. 여기서 fail-loud-skip(경고+미emit)로 비대칭 차단(deep-review MINOR).
            log.warning(
                "trade_journal_entry_snapshot_skip",
                extra={"trade_id": trade_id, "symbol": pos.symbol, "reason": "empty decided_at_utc"},
            )
            return None
        try:
            feature_snapshot: dict[str, object] = {
                "run_id": getattr(dec, "run_id", None),
                "trading_date": getattr(dec, "trading_date", None),
                "rvol_band": getattr(dec, "rvol_band", None),
                "activation_state": getattr(dec, "activation_state", None),
                "risk_score": getattr(dec, "risk_score", None),
                "soft_penalty_codes": list(getattr(dec, "soft_penalty_codes", ()) or ()),
                # W2-1(2026-09-05): 스톱 기하 재구성 좌표(shadow feature_snapshot 파리티·측정 전용).
                # 값은 이미 Position 에 동결돼 있다(진입 시점·look-ahead-safe). stop_basis 는 live
                # EntryDecision 계약에 없어 미기입(honest — 날조 금지·shadow 만 보유).
                "daily_atr": pos.atr_at_entry,
                "structure_lo": pos.structure_lo,
            }
            # P2(flow/13 S00·S3-5): live 저널에도 등급 스탬프 — grade_cohorts by_grade 축이 shadow
            # 표본만 보는 측정 비대칭 해소(라이브 전환 시 등급 캘리브레이션 연속성).
            _grade = getattr(dec, "conviction_grade", None)
            if _grade is not None:
                feature_snapshot["conviction"] = {"grade": _grade}
            _strat = getattr(dec, "strategy_id", None)
            if _strat is not None:
                feature_snapshot["strategy_id"] = _strat
            # W5-L1b: 결정 시점 board-routed 레짐(EntryDecision.regime_state carrier) → cohort regime
            # 축 키(shadow prov 동형). 값 있을 때만 기입(honest — 부재 = 키 생략 = _regime_of None).
            _regime = getattr(dec, "regime_state", None)
            if isinstance(_regime, str) and _regime:
                feature_snapshot["market_regime"] = _regime
            _entry_meta = getattr(dec, "entry_meta", None)
            if isinstance(_entry_meta, dict):
                feature_snapshot["entry_meta"] = dict(_entry_meta)
            _plan_target = getattr(dec, "plan_target_qty", None)
            return EntrySnapshot(
                trade_id=trade_id,
                symbol=pos.symbol,
                market=Market.UNKNOWN,  # loop 레벨 KOSPI/KOSDAQ 매핑 부재 — honest(날조 금지)
                side=TradeSide.LONG,
                entry_decision_ts=getattr(dec, "decided_at_utc", ""),
                target_qty=(
                    int(_plan_target)
                    if isinstance(_plan_target, int) and _plan_target > 0
                    else int(getattr(dec, "qty", 0))
                ),
                entry_avg_fill_price_krw=pos.entry_price,  # 최종 VWAP(terminal)
                initial_stop_price_krw=pos.initial_stop,
                initial_risk_per_share_krw=pos.per_share_risk,  # = entry - initial_stop(1R)
                setup_archetype=None,  # loop 레벨 provenance 부재 — honest
                strategy_id=_strat,  # R1: 정책 조회 키 1급 스탬프(feature_snapshot 병존은 유지)
                entry_arrival_price_krw=getattr(dec, "entry_price", None),  # 결정 의도가 = arrival proxy(a_e)
                feature_snapshot=feature_snapshot,
                policy_version=(
                    self._policy_lineage.version if self._policy_lineage is not None else None
                ),
                policy_config_hash=(
                    self._policy_lineage.config_hash if self._policy_lineage is not None else None
                ),
                policy_code_fingerprint=(
                    self._policy_lineage.code_fingerprint
                    if self._policy_lineage is not None else None
                ),
                policy_trial_id=(
                    self._policy_lineage.trial_id if self._policy_lineage is not None else None
                ),
                policy_effective_at=(
                    self._policy_lineage.effective_at if self._policy_lineage is not None else None
                ),
            )
        except (ValueError, TypeError) as exc:
            # required 누락·look-ahead leak 가드 위반 등 — 배치 보호 위해 skip + 경고(silent 금지).
            log.warning(
                "trade_journal_entry_snapshot_skip",
                extra={"trade_id": trade_id, "symbol": pos.symbol, "error": repr(exc)},
            )
            return None

    def _build_closed_outcome(
        self, row: ExitFillRow, pos: Position | None, trade_id: str, now: datetime
    ) -> ClosedOutcome:
        """완전청산 → ClosedOutcome (trade 전체 leg 합산). 산출 불가 항목은 None/UNKNOWN(honest·날조 금지).

        ``closed_qty``·``exit_avg_fill_price`` 는 모든 청산 leg(TP1/TP2 + 최종)의 누적 총량·notional VWAP
        (entry_ctx 누적). ``exit_reason`` 은 trade 를 닫은 **최종 leg** 의 사유. 이로써 부분익절 trade 의
        realized_gross 가 전 leg 을 반영(최종 leg만 기록하던 attribution 왜곡 차단).
        """
        reason_info = self.exit_reason_by_order.get(row.osm_order_id, {})
        exit_reason: ExitReason = ExitReason.UNKNOWN_RECONCILED_EXIT
        exit_tier: ExitTier = ExitTier.NONE
        if pos is not None:
            cls = map_exit_reason(
                str(reason_info.get("reason", "")),
                pos.current_stop,
                pos.initial_stop,
                governor_exit_reason=reason_info.get("governor"),  # type: ignore[arg-type]
                position_state=pos.state,
                entry_price=pos.entry_price,  # W2-1: 평단 아래 스톱은 BREAKEVEN 라벨 자격 없음
            )
            if cls is not None:
                exit_reason, exit_tier = cls.exit_reason, cls.exit_tier

        # trade 전체 청산 합산(전 leg). 누적이 없으면(이론상 최종 leg는 위에서 누적됨) 최종 leg fallback.
        ctx = self.entry_ctx_by_trade.get(trade_id, {})
        total_qty = int(ctx.get("closed_qty_sum", row.filled_qty))
        notional = float(ctx.get("exit_notional_sum", row.fill_price * row.filled_qty))
        exit_vwap = notional / total_qty if total_qty > 0 else None

        pnl = None
        final_stop = None
        if pos is not None and exit_vwap is not None and exit_vwap > 0:
            final_stop = pos.current_stop
            try:
                # 비용(commission/STT) loop 미보유 → realized_net/R None(추정 금지). realized_gross 는 채움
                # (전 leg notional VWAP x total_qty). arrival 부재 → paper_gross/missed None.
                pnl = compute_pnl_attribution(
                    target_qty=max(pos.qty_initial, total_qty),  # 부분익절 합산이 qty_initial 초과 방지
                    closed_qty=total_qty,
                    entry_avg_fill_price=pos.entry_price,
                    exit_avg_fill_price=exit_vwap,
                    initial_risk_per_share_krw=pos.per_share_risk,
                )
            except ValueError as exc:
                log.warning(
                    "trade_journal_pnl_skip",
                    extra={"symbol": row.symbol, "error": repr(exc)},
                )

        holding_seconds = self._holding_seconds(trade_id, now)
        _reason_facts = (
            dict(reason_info["reason_facts"])
            if isinstance(reason_info.get("reason_facts"), dict) else {}
        )
        return ClosedOutcome(
            exit_reason=exit_reason,
            exit_tier=exit_tier,
            closed_qty=total_qty,
            exit_decision_ts=(
                reason_info.get("decision_ts")
                if isinstance(reason_info.get("decision_ts"), str)
                else now.isoformat()
            ),
            exit_arrival_price_krw=None,
            exit_avg_fill_price_krw=exit_vwap,
            final_stop_price_krw=final_stop,
            holding_seconds=holding_seconds,
            max_data_age_seconds=None,
            excursions=None,  # 경로 미보존(loop 는 틱당 1스냅샷) — honest None(봇 가동 후 path 추적 시 enrich)
            giveback_r=None,  # mfe_r·realized_r(net) 둘 다 None(비용/경로 부재)
            pnl=pnl,
            # STR-19: 청산 사유 코드 + decider 숫자 + 실집행 총량/VWAP(같은 키는 집행값이 진실).
            reason_code=(
                _code.value
                if (_code := exit_event_reason(exit_reason, exit_tier)) is not None
                else None
            ),
            reason_facts=clean_facts({
                **_reason_facts,
                "qty": total_qty,
                "price": exit_vwap,
                "stop": final_stop,
            }),
        )

    def _holding_seconds(self, trade_id: str | None, now: datetime) -> int | None:
        """진입 결정 ts ↔ 청산 wall-clock 차(초). ctx/파싱 불가 시 None(honest)."""
        if trade_id is None:
            return None
        ctx = self.entry_ctx_by_trade.get(trade_id)
        if not ctx:
            return None
        entry_ts = ctx.get("entry_decision_ts")
        if not isinstance(entry_ts, str) or not entry_ts:
            return None
        try:
            entered = datetime.fromisoformat(entry_ts)
        except ValueError:
            return None
        if entered.tzinfo is None or now.tzinfo is None:
            return None  # tz-naive 혼재 — 잘못된 차 계산 방지(honest)
        delta = (now - entered).total_seconds()
        if delta < 0:
            return None  # 시계 역행 — 날조 금지
        return int(delta)


__all__ = ["TradeJournalSink"]
