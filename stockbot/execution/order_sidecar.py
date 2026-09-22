"""Per-order sidecar registry (Phase 5D-2b-3, S2).

The OrderStateMachine tracks an order's STATE (created/working/filled/...) but not the
out-of-band facts the order loop needs to act on that order. Three consumers need
those facts, and none is on the OSM record:

  1. cancel / replace  -> the KIS broker identifiers ODNO + org_no
     (KRX_FWDG_ORD_ORGNO). The OSM ``order_id`` is generated LOCALLY by the loop and is
     NOT the KIS ODNO; cancel/replace must speak the broker's ids. So we keep an
     explicit local order_id <-> ODNO map.
  2. SELL exit attribution -> ``qty_at_submit``, the bot-attributable position size when
     the order was placed. ``build_paper_exit_view`` (S1) needs it as the reduction
     baseline; the balance alone cannot say how much of a holding drop belongs to which
     order. This registry derives the :class:`ExitContext` (qty_at_submit + a live-sourced
     fill_price) the reconcile sweep consumes.
  3. build-position-on-fill -> the :class:`EntryDecision` that produced a BUY entry
     (entry_price / stop_loss / per_share_risk). Deferred position construction (S5) reads
     it back from here when the fill lands.

The design review bundled these into ONE sidecar per order (memory
project-b3-3-design-blockers): "EntryDecision/entry-cost도 주문별 sidecar 필요(org_no/
qty_at_submit와 함께 단일 sidecar)".

SCOPE (S2): IN-MEMORY registry only. Durable persistence is DEFERRED to S7, where the
boot-reconcile path actually consumes a restored sidecar — building a durable store now,
with no boot consumer, would be dangling infrastructure (principle D; the same reason the
launchd plist was deferred until an entry point exists). The record carries ``to_dict`` so
S7 can persist it and the loop can log provenance without a structural redo. The
EntryDecision is held as a live object (no from_dict roundtrip built prematurely).
"""
from __future__ import annotations

import threading
from dataclasses import dataclass, replace
from typing import Any

from stockbot.execution.brokers.kis_holding_view import ExitContext
from stockbot.execution.brokers.shadow_broker import Side
from stockbot.shared.contracts.entry_decision_schema import EntryDecision


class OrderSidecarError(Exception):
    """Raised on a sidecar wiring bug (duplicate/unknown order_id, side/decision
    mismatch, an ack collision, or an exit/cancel lookup the order cannot satisfy).

    These are fail-loud invariant violations, never a normal broker outcome.
    """


@dataclass(frozen=True)
class OrderSidecar:
    """The out-of-band facts for ONE order, keyed by the local OSM ``order_id``.

    ``broker_order_no`` (ODNO) / ``org_no`` / ``broker_ord_time`` are None until the
    KIS ack is attached (a submit may also fail BEFORE an ack, in which case they stay
    None and only the reconciler can resolve the order — see the submit-failure
    contract). ``decision`` is the EntryDecision for a BUY entry and None for a SELL
    exit (an exit is driven by PositionManager, not an EntryDecision).

    ``qty_at_submit`` is the bot-attributable HOLDING (balance) on the symbol at submit:
    for a SELL it is the reduction baseline ``build_paper_exit_view`` measures the holding
    DROP against (how much of this SELL filled = holding_at_submit - holding_now); for a BUY
    it is the PRE-existing bot qty (0 for a fresh entry, >0 for a scale-in).

    ``position_qty_at_submit`` is a DIFFERENT baseline, set for SELL exits only: the managed
    Position's ``qty_open`` at submit. ``_apply_exit_fills`` reduces the position by the SELL's
    cumulative fill against THIS baseline (post-fill size = position_qty_at_submit - cum), NOT
    against the holding ``qty_at_submit``. The two coincide ONLY under the no-mix assumption
    (holding == position qty). When they diverge (operator manually bought more of a managed
    symbol, a scale-in, a clamp/surplus survivor), keying the position size off the HOLDING
    leaves a full exit failing to pop (phantom remainder) — fail-OPEN, the wrong direction for
    a safety layer. Keying off the position qty pops correctly and lets the leftover holding
    surface as naked. None for a BUY (its post-fill size comes from build_position, not here).
    """

    osm_order_id: str
    symbol: str
    side: Side
    qty_at_submit: int
    decision: EntryDecision | None
    created_at_utc: str
    position_qty_at_submit: int | None = None
    broker_order_no: str | None = None   # ODNO
    org_no: str | None = None            # KRX_FWDG_ORD_ORGNO
    broker_ord_time: str | None = None   # ORD_TMD
    # 공존 live 슬라이스 B: 이 주문이 소유한 (symbol, strategy_id) 복합키. SELL exit 은 이 키로 정확히
    # 어느 setup 의 managed 포지션을 줄이는지 귀속한다(``_apply_exit_fills`` 가 symbol→유일키 resolver 의
    # 1:1 전제 대신 이 키 사용 — 같은 종목 2 setup 공존 시 정확 귀속). None = 미배선/레거시(하위호환) →
    # 소비측이 symbol 유일키 resolver 폴백(오늘 1:1). BUY 진입에도 스탬프(관측/일관성; 소비는 SELL 만).
    position_key: str | None = None

    def __post_init__(self) -> None:
        if not self.osm_order_id.strip():
            raise OrderSidecarError("osm_order_id must be non-empty")
        if not self.symbol.strip():
            raise OrderSidecarError("symbol must be non-empty")
        if self.qty_at_submit < 0:
            raise OrderSidecarError(
                f"qty_at_submit must be >= 0, got {self.qty_at_submit}"
            )
        if self.position_qty_at_submit is not None and self.position_qty_at_submit < 0:
            raise OrderSidecarError(
                f"position_qty_at_submit must be >= 0, got {self.position_qty_at_submit}"
            )
        # side <-> decision consistency: a BUY entry MUST carry its decision (needed to
        # build the position on fill); a SELL exit MUST NOT (no EntryDecision drives it).
        if self.side is Side.BUY:
            if self.decision is None:
                raise OrderSidecarError(
                    f"BUY sidecar {self.osm_order_id} requires an EntryDecision"
                )
            if not self.decision.is_entering:
                raise OrderSidecarError(
                    f"BUY sidecar {self.osm_order_id} decision is non-entering "
                    f"({self.decision.action})"
                )
            if self.decision.symbol != self.symbol:
                raise OrderSidecarError(
                    f"sidecar symbol {self.symbol!r} != decision symbol "
                    f"{self.decision.symbol!r}"
                )
        elif self.decision is not None:
            raise OrderSidecarError(
                f"SELL sidecar {self.osm_order_id} must not carry an EntryDecision"
            )

    @property
    def is_acked(self) -> bool:
        """True once the KIS ack is attached (ODNO + org_no present)."""
        return bool(self.broker_order_no) and bool(self.org_no)

    def to_dict(self) -> dict[str, Any]:
        return {
            "osm_order_id": self.osm_order_id,
            "symbol": self.symbol,
            "side": self.side.value,
            "qty_at_submit": self.qty_at_submit,
            "position_qty_at_submit": self.position_qty_at_submit,
            "decision": self.decision.to_dict() if self.decision is not None else None,
            "created_at_utc": self.created_at_utc,
            "broker_order_no": self.broker_order_no,
            "org_no": self.org_no,
            "broker_ord_time": self.broker_ord_time,
            "position_key": self.position_key,
        }


class OrderSidecarRegistry:
    """In-memory order_id -> OrderSidecar map + a local order_id <-> ODNO reverse map.

    Mutations are serialized by a lock so a submit recording an ack cannot interleave
    with a concurrent reconcile reading the registry. Pure in-memory (no I/O, no network).
    """

    def __init__(self) -> None:
        from stockbot.shared.legacy_retirement import require_legacy_authority
        require_legacy_authority()
        self._lock = threading.Lock()
        self._by_id: dict[str, OrderSidecar] = {}
        self._id_by_odno: dict[str, str] = {}

    def register_intent(
        self,
        *,
        order_id: str,
        symbol: str,
        side: Side,
        qty_at_submit: int,
        created_at_utc: str,
        decision: EntryDecision | None = None,
        position_qty_at_submit: int | None = None,
        position_key: str | None = None,
    ) -> OrderSidecar:
        """Record a sidecar at order creation (before submit). ODNO/org_no attach later.

        ``position_qty_at_submit`` (SELL exits) is the managed Position's qty_open at submit —
        the fixed baseline ``_apply_exit_fills`` reduces against, distinct from the holding
        ``qty_at_submit`` the broker-view uses for fill detection (see :class:`OrderSidecar`).

        ``position_key`` (공존 B) is the owning (symbol, strategy_id) composite key — a SELL exit
        reduces the position at THIS key (exact setup attribution when two setups coexist on a
        symbol), instead of the symbol→unique-key resolver's 1:1 assumption.

        Raises on a duplicate order_id (wiring bug — mirrors the OSM's duplicate guard).
        """
        from stockbot.shared.legacy_retirement import require_legacy_authority
        require_legacy_authority()
        sidecar = OrderSidecar(
            osm_order_id=order_id,
            symbol=symbol,
            side=side,
            qty_at_submit=qty_at_submit,
            decision=decision,
            created_at_utc=created_at_utc,
            position_qty_at_submit=position_qty_at_submit,
            position_key=position_key,
        )
        with self._lock:
            if order_id in self._by_id:
                raise OrderSidecarError(f"duplicate sidecar order_id: {order_id!r}")
            self._by_id[order_id] = sidecar
        return sidecar

    def attach_ack(
        self,
        order_id: str,
        *,
        broker_order_no: str,
        org_no: str,
        ord_time: str,
    ) -> OrderSidecar:
        """Attach the KIS ack (ODNO + org_no + ord_time) to an existing sidecar.

        Registers the reverse ODNO -> order_id map for cancel/replace and orphan
        resolution. Raises on an unknown order_id, a blank ODNO/org_no (an unmanageable
        order — the order client already fails closed on this, mirrored here), or an ODNO
        that collides with a DIFFERENT local order.
        """
        from stockbot.shared.legacy_retirement import require_legacy_authority
        require_legacy_authority()
        if not broker_order_no.strip() or not org_no.strip():
            raise OrderSidecarError(
                f"attach_ack for {order_id!r} needs a non-empty ODNO + org_no"
            )
        with self._lock:
            existing = self._by_id.get(order_id)
            if existing is None:
                raise OrderSidecarError(f"attach_ack: unknown order_id {order_id!r}")
            mapped = self._id_by_odno.get(broker_order_no)
            if mapped is not None and mapped != order_id:
                raise OrderSidecarError(
                    f"ODNO {broker_order_no!r} already maps to order {mapped!r}, "
                    f"cannot reattach to {order_id!r}"
                )
            updated = replace(
                existing,
                broker_order_no=broker_order_no,
                org_no=org_no,
                broker_ord_time=ord_time,
            )
            self._by_id[order_id] = updated
            self._id_by_odno[broker_order_no] = order_id
        return updated

    def get(self, order_id: str) -> OrderSidecar | None:
        from stockbot.shared.legacy_retirement import require_legacy_authority
        require_legacy_authority()
        with self._lock:
            return self._by_id.get(order_id)

    def by_broker_order_no(self, odno: str) -> OrderSidecar | None:
        """Resolve a broker ODNO back to its local sidecar (orphan/reconcile lookups)."""
        from stockbot.shared.legacy_retirement import require_legacy_authority
        require_legacy_authority()
        with self._lock:
            oid = self._id_by_odno.get(odno)
            return self._by_id.get(oid) if oid is not None else None

    def broker_ids(self, order_id: str) -> tuple[str, str]:
        """Return (ODNO, org_no) for cancel/replace. Raises if unknown or not yet acked.

        Fail-closed: an un-acked order has no broker ids to cancel/replace with; the
        caller must reconcile rather than guess.
        """
        from stockbot.shared.legacy_retirement import require_legacy_authority
        require_legacy_authority()
        with self._lock:
            sidecar = self._by_id.get(order_id)
        if sidecar is None:
            raise OrderSidecarError(f"broker_ids: unknown order_id {order_id!r}")
        if sidecar.broker_order_no is None or sidecar.org_no is None:
            raise OrderSidecarError(
                f"order {order_id!r} has no broker ack yet (cannot cancel/replace)"
            )
        return sidecar.broker_order_no, sidecar.org_no

    def exit_context(self, order_id: str, *, fill_price: float | None) -> ExitContext:
        """Build the :class:`ExitContext` for a SELL exit: stored qty_at_submit + a
        caller-sourced ``fill_price`` (output2 / snapshot / exit-trigger — NEVER the
        balance row, CRITICAL #2). Raises if the order is unknown or not a SELL.
        """
        from stockbot.shared.legacy_retirement import require_legacy_authority
        require_legacy_authority()
        with self._lock:
            sidecar = self._by_id.get(order_id)
        if sidecar is None:
            raise OrderSidecarError(f"exit_context: unknown order_id {order_id!r}")
        if sidecar.side is not Side.SELL:
            raise OrderSidecarError(
                f"exit_context: order {order_id!r} is {sidecar.side.value}, not a SELL"
            )
        return ExitContext(qty_at_submit=sidecar.qty_at_submit, fill_price=fill_price)

    def all_sidecars(self) -> tuple[OrderSidecar, ...]:
        """Read-only snapshot (for logging / the future durable persist at S7)."""
        from stockbot.shared.legacy_retirement import require_legacy_authority
        require_legacy_authority()
        with self._lock:
            return tuple(self._by_id.values())
