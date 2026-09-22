"""Durable runtime-state store + boot-rehydrate plan (Phase 5D-2b-3, S0).

WHY THIS EXISTS (the safety foundation for the synthetic stop):
KIS 모의투자 has NO broker-resident stop order (verified 5 ways — memory
project-b3-3-design-blockers), so V3's protective stop is a SYNTHETIC software stop
enforced by PositionManager on each poll. A software stop dies with the process.
The single most important safety property is therefore that a RESTART RE-ARMS
protection rather than silently abandoning held inventory. That requires two durable
facts to survive a crash/restart:

  1. the bot's managed open Positions (so each can be re-adopted and its synthetic
     stop re-armed), and
  2. the operator's DECLARED-EXTERNAL symbols (manual holdings like 빙그레 that must
     be quarantined, never auto-managed and never halted on).

This module persists both atomically to the mode partition and, at boot, reconciles
the persisted set against the live broker balance into a RehydratePlan. The plan's
governing rule is fail-CLOSED: a held symbol is NEVER silently ignored. It is either
re-adopted (balance matches), clamped+blocked / surplus-blocked (balance diverges),
dropped (balance flat), quarantined (operator-declared external), or — for any held
inventory we cannot positively attribute — HALTED for operator triage. A corrupt or
wrong-version store is NOT treated as a cold boot (which would abandon real positions):
it raises so the caller halts.

No orders, no network. Pure file I/O + a pure plan function — fully offline-testable.
"""
from __future__ import annotations

import json
import math
from collections.abc import Iterable, Mapping
from dataclasses import dataclass, field
from pathlib import Path

from stockbot.position.keys import make_position_key, symbol_of_key
from stockbot.position.models import Position, PositionError, PositionState
from stockbot.shared.kis.order_records import Holding
from stockbot.shared.utils.atomic_json import read_json_or_none, write_json

__all__ = [
    "LadderTrigger",
    "OpenBuyIntent",
    "PyramidAddMarker",
    "RehydratePlan",
    "RuntimeState",
    "RuntimeStateStore",
    "StateStoreError",
    "build_rehydrate_plan",
]

# v3: + open_buys (durable open-BUY entry intents). A market BUY is submitted on one tick and its
# Position is built only when reconcile observes the fill on a LATER tick (deferred-fill). A crash
# in that window leaves filled shares in the balance with NO persisted Position -> the old boot
# HALTed them as unattributable AND lost the intended synthetic stop. Persisting the open-BUY
# intent (symbol/qty/stop) lets boot RE-ADOPT such a crash-window fill with its intended stop
# (build the Position from the broker's recorded fill price + the persisted stop) instead of
# halting. This is no longer dangling infra (principle D): the boot-recovery consumer now exists.
_SCHEMA_VERSION = 3
_STATE_FILENAME = "runtime_state.json"


def _as_int(value: object) -> int:
    """Narrow a JSON-decoded ``object`` to ``int`` for a persisted-field coercion.

    ``int()``/``float()`` on an untyped ``Mapping[str, object]`` value is exactly the
    runtime narrowing this module performs — every call site is already wrapped by the
    caller's ``except (KeyError, TypeError, ValueError, ...)`` -> ``StateStoreError`` on
    failure — the stdlib overloads just don't accept ``object`` statically.
    """
    return int(value)  # type: ignore[call-overload,no-any-return]


def _as_float(value: object) -> float:
    """See ``_as_int``: same runtime-validated narrowing, for ``float`` fields."""
    return float(value)  # type: ignore[arg-type]


def _identity_key(symbol: str, strategy_id: str | None) -> str:
    """공존 live 슬라이스 A: 포지션/인텐트 정체성 = (symbol, strategy_id) 복합키. strategy_id 부재
    (레거시 pre-invariant durable 아티팩트 — 진입 게이트[entry_reject_no_strategy]가 신규 None 을
    차단하므로 오직 구 파일) = **bare symbol 키**(evict 아님·live 는 실잔고라 관리 지속이 보수적).
    shadow(strategy None = evict)와 갈림 = live 는 실 SELL 위험 때문에 bare-symbol 유지. persist 는
    이 함수로 키를 산출하고 load 는 pos/intent 필드에서 동일 재구성(JSON 키 무시·구 symbol-키 파일
    무손실 승계). 오늘은 symbol 당 1 setup 이므로 복합키 ↔ symbol 이 1:1(byte-identical)."""
    return make_position_key(symbol, strategy_id) if strategy_id is not None else symbol


class StateStoreError(Exception):
    """Raised when the persisted state is present but untrustworthy (fail-closed).

    Distinct from "no state yet" (a cold boot, which is fine and yields an empty
    state). A corrupt/unparseable/wrong-version file must NOT be mistaken for a cold
    boot — that would silently abandon real held positions — so it raises and the
    caller halts for operator triage.
    """


# --------------------------- Position (de)serialization ---------------------------
# Position has no to_dict/from_dict of its own; we serialize the fields explicitly.
# Reconstruction goes through Position(...) so its __post_init__ invariants
# (raise-only stop, per_share_risk == entry-initial_stop, qty bounds) RE-VALIDATE the
# persisted row — a tampered/corrupt position fails loud rather than loading dangerous state.

def _position_to_dict(p: Position) -> dict[str, object]:
    return {
        "run_id": p.run_id,
        "symbol": p.symbol,
        "entry_price": p.entry_price,
        "initial_stop": p.initial_stop,
        "per_share_risk": p.per_share_risk,
        "qty_initial": p.qty_initial,
        "qty_open": p.qty_open,
        "current_stop": p.current_stop,
        "high_water_price": p.high_water_price,
        "state": p.state.value,
        "strategy_id": p.strategy_id,  # P4(flow/13 S00): 재시작 시 전략별 manage 라벨 보존(S2-1)
        "structure_lo": p.structure_lo,  # S0D-D1: 선제 손절 기준 구조 레벨(진입 동결 보존)
        # M-4 피라미딩(live 배선 P6-4/5): add 로 성장한 포지션의 pyramid 상태를 영속한다. 이게 없으면
        # 재시작 시 qty_added_total 이 0 으로 복원돼 불변식 ``qty_open <= qty_initial + qty_added_total``
        # 이 깨져 load 가 StateStoreError(브릭)를 낸다. total_1r_frozen = 총-1R 캡 분모 동결(다음 add 스탑
        # 재계산에 필수). 구 파일(필드 부재) = 0/None 폴백(비피라미딩 = byte-identical·하위호환).
        "qty_added_total": p.qty_added_total,
        "pyramid_count": p.pyramid_count,
        "last_add_qty": p.last_add_qty,
        "total_1r_frozen": p.total_1r_frozen,
        # C2(shadow-live 파리티): chandelier 앵커·target-TP1 구조 목표가(진입 동결)를 영속 — 없으면
        # 정상 재시작에서 두 앵커가 침묵 소실돼 fixed-R/r_multiple 로 회귀(safety-audit MAJOR 적발).
        # 구 파일(필드 부재) = None 폴백(미평가 = 변경 전 baseline·하위호환).
        "atr_at_entry": p.atr_at_entry,
        "target_at_entry": p.target_at_entry,
        # M-excursions: 보유 중 최저가(MAE 산출축). 구 파일(부재) = None 폴백(미추적·하위호환).
        "low_water_price": p.low_water_price,
        # 진입 시점 지평 태그(SWING/ACCUMULATE) — 보유 상한·패턴 재매핑 게이트. 구 파일 = None(미상).
        "style_at_entry": p.style_at_entry,
        # P-RS-day-b: 진입 ORB 동결. 구 파일 부재 = None.
        "orb_low": p.orb_low,
        "orb_high": p.orb_high,
        "originating_scenario_id": p.originating_scenario_id,
        "originating_scenario_revision": p.originating_scenario_revision,
        "bar_revision": p.bar_revision,
        "journal_trade_id": p.journal_trade_id,
        # STR-16: 진입 거래일(보유 상한 기준점). None 이면 그대로 None 으로 저장된다(미상 보존).
        "entry_trading_date": p.entry_trading_date,
    }


def _position_from_dict(d: Mapping[str, object]) -> Position:
    try:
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
            state=PositionState(str(d["state"])),
            strategy_id=(str(d["strategy_id"]) if d.get("strategy_id") is not None else None),
            structure_lo=(
                _as_float(d["structure_lo"]) if d.get("structure_lo") is not None else None
            ),
            # M-4 피라미딩: 구 파일 부재 → 0/None(비피라미딩 = byte-identical). 성장 포지션은 이 복원으로
            # 불변식(qty_open <= qty_initial + qty_added_total) 유지 + 다음 add 총-1R 캡 분모 보존.
            qty_added_total=_as_int(d.get("qty_added_total") or 0),
            pyramid_count=_as_int(d.get("pyramid_count") or 0),
            last_add_qty=_as_int(d.get("last_add_qty") or 0),
            total_1r_frozen=(
                _as_float(d["total_1r_frozen"]) if d.get("total_1r_frozen") is not None else None
            ),
            # C2: 앵커 복원(구 파일 부재 = None = 미평가 baseline — 하위호환).
            atr_at_entry=(
                _as_float(d["atr_at_entry"]) if d.get("atr_at_entry") is not None else None
            ),
            target_at_entry=(
                _as_float(d["target_at_entry"]) if d.get("target_at_entry") is not None else None
            ),
            # M-excursions: 구 파일 부재 = None(미추적 = MAE None honest·하위호환).
            low_water_price=(
                _as_float(d["low_water_price"]) if d.get("low_water_price") is not None else None
            ),
            style_at_entry=(
                str(d["style_at_entry"]) if d.get("style_at_entry") is not None else None
            ),
            # STR-16: 구 파일 부재 = None(미상 — "오늘 진입"으로 강등하지 않는다·보유 상한 미발화).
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
            journal_trade_id=(
                str(d["journal_trade_id"]) if d.get("journal_trade_id") is not None else None
            ),
        )
    except (KeyError, TypeError, ValueError, PositionError) as exc:
        # A persisted position that cannot be reconstructed into a VALID Position is
        # corruption — fail loud, never load a partial/dangerous position.
        raise StateStoreError(f"corrupt persisted position: {exc}") from exc


@dataclass(frozen=True)
class OpenBuyIntent:
    """A submitted-but-not-yet-built BUY entry intent, persisted for crash-window recovery.

    Recorded at submit (with the intended stop), persisted each tick, and pruned once the
    resulting Position is durable (symbol enters ``positions``) or the order dies unfilled. At
    boot, a held symbol matching an open intent is re-adopted: the Position is rebuilt from the
    broker's recorded fill price (the holding's purchase avg) + this intended ``stop_loss``, so
    the synthetic stop re-arms instead of HALTing. ``broker_order_no`` (ODNO) may be None when the
    submit failed before an ack (the order's fate is then UNKNOWN/reconciled, but the intent still
    documents what the bot tried to do).
    """

    order_id: str
    symbol: str
    qty: int
    stop_loss: float
    run_id: str
    created_at_utc: str
    broker_order_no: str | None = None
    # RG-M2: the price this BUY will COMMIT at — limit_price for a resting LIMIT, entry_price for a
    # MARKET. Recorded at submit so the portfolio gross-exposure aggregate has a DETERMINISTIC
    # notional (qty * commit_price) for an in-flight/resting BUY even when no live snapshot is
    # available (a resting LIMIT that has dropped out of the candidate scan is in no watch list, so
    # without this it would be priced off the stop_loss FLOOR and the gross would be UNDER-counted —
    # a cap bypass, Codex /codex-safety MAJOR). Optional (None) for backward-compat with intents
    # persisted before this field existed; the gross falls back to snapshot/last/stop for those.
    commit_price: float | None = None
    # P4(flow/13 S00): crash-window rebuild 가 전략별 manage 라벨을 잃지 않게 intent 에 운반(S2-2).
    # Optional(None) = 구 intent 하위호환 — rebuild 시 글로벌 manage(안전 방향).
    strategy_id: str | None = None
    # S0D-D1: 선제 손절 기준 구조 레벨 — crash-window rebuild 시 Position 으로 운반(진입 동결 보존).
    structure_lo: float | None = None
    # P-RS-day-b: 진입 ORB 동결(crash rebuild 보존). 구 intent 부재 = None.
    orb_low: float | None = None
    orb_high: float | None = None

    def __post_init__(self) -> None:
        if not self.order_id.strip():
            raise StateStoreError("OpenBuyIntent.order_id must be non-empty")
        if not self.symbol.strip():
            raise StateStoreError("OpenBuyIntent.symbol must be non-empty")
        if self.qty <= 0:
            raise StateStoreError(f"OpenBuyIntent.qty must be > 0, got {self.qty}")
        if not math.isfinite(self.stop_loss) or self.stop_loss <= 0:
            raise StateStoreError(
                f"OpenBuyIntent.stop_loss must be finite > 0, got {self.stop_loss}"
            )
        if self.commit_price is not None and (
            not math.isfinite(self.commit_price) or self.commit_price <= 0
        ):
            raise StateStoreError(
                f"OpenBuyIntent.commit_price must be finite > 0 or None, got {self.commit_price}"
            )

    def to_dict(self) -> dict[str, object]:
        return {
            "order_id": self.order_id,
            "symbol": self.symbol,
            "qty": self.qty,
            "stop_loss": self.stop_loss,
            "run_id": self.run_id,
            "created_at_utc": self.created_at_utc,
            "broker_order_no": self.broker_order_no,
            "commit_price": self.commit_price,
            "strategy_id": self.strategy_id,
            "structure_lo": self.structure_lo,
            "orb_low": self.orb_low,
            "orb_high": self.orb_high,
        }


def _open_buy_from_dict(d: Mapping[str, object]) -> OpenBuyIntent:
    try:
        odno = d.get("broker_order_no")
        commit = d.get("commit_price")  # optional (absent in pre-RG-M2 files) -> None
        return OpenBuyIntent(
            order_id=str(d["order_id"]),
            symbol=str(d["symbol"]),
            qty=_as_int(d["qty"]),
            stop_loss=_as_float(d["stop_loss"]),
            run_id=str(d["run_id"]),
            created_at_utc=str(d["created_at_utc"]),
            broker_order_no=None if odno is None else str(odno),
            commit_price=None if commit is None else _as_float(commit),
            strategy_id=(str(d["strategy_id"]) if d.get("strategy_id") is not None else None),
            structure_lo=(
                _as_float(d["structure_lo"]) if d.get("structure_lo") is not None else None
            ),
            orb_low=(_as_float(d["orb_low"]) if d.get("orb_low") is not None else None),
            orb_high=(_as_float(d["orb_high"]) if d.get("orb_high") is not None else None),
        )
    except (KeyError, TypeError, ValueError) as exc:
        raise StateStoreError(f"corrupt persisted open-buy intent: {exc}") from exc


@dataclass(frozen=True)
class PyramidAddMarker:
    """M-4 피라미딩 add BUY 의 in-flight 멱등 마커(OpenBuyIntent 의 add-side 대칭 — 크래시-윈도우 방어).

    ``_submit_pyramid_add`` 가 **broker 콜 前** 기록·durable persist 하고, in-memory grow 가 적용되면
    해소된다(grow 와 같은 원자 save 로 durable). 진입 intent 와 달리 lost-marker 는 fail-OPEN(add 재발화 =
    이중 매수)이라 기록 시점에 즉시 persist 가 강제된다(진입은 lost-intent → HALT fail-closed 라 end-of-tick
    persist 로 충분한 것과의 비대칭). boot 소비: 마커 존재 시 잔고를 대조해 회복 grow(체결분 흡수) 또는
    ADD 재발화 차단(미체결 fail-safe — KR 일반주문은 당일 유효라 **다음 거래일 boot 에서 자동 해소**).

    ``expected_pyramid_count`` = grow 적용 후 pyramid_count(기록 시점 count+1) — "grow 이미 적용" 판정.
    ``orig_qty_open`` = add 前 포지션 수량 — boot 잔고 대조 기준(orig=미체결·orig+add_qty=전량 체결).
    ``price`` = 발화 틱 관측가 — 회복 grow 의 체결 모델가(정상 grow 와 동일 소스). ``trading_date`` =
    기록 틱의 KR 거래일 — day-order 만료 판정(다음 거래일 boot + 잔고 미성장 = 주문 사망 확정 → 자동 해소).
    """

    symbol: str
    add_qty: int
    price: float
    expected_pyramid_count: int
    orig_qty_open: int
    trading_date: str
    run_id: str
    created_at_utc: str
    # 공존 B: 이 add 가 소유한 setup 의 strategy_id — boot 이 (symbol, strategy) 복합키로 정확한 setup
    # 포지션을 회복 grow·마커 매칭(같은 종목 2 setup 공존 시). None = 레거시 파일(하위호환) → symbol
    # 유일키 폴백. ladder_leg2_markers 도 이 dataclass 를 재사용하므로 동일 필드가 leg2 setup 도 운반.
    strategy_id: str | None = None
    # Broker identity is attached only after the submit ACK and persisted immediately.  Balance
    # deltas are position-level and cannot prove which order bought the shares; any later fill
    # attribution/cancel-fate resolver must key its evidence by this exact ODNO + org number.
    broker_order_no: str | None = None
    org_no: str | None = None
    cancel_requested: bool = False
    # Cost basis immediately before this order.  It lets cumulative broker VWAP be converted into
    # the price of only the newly observed fill after a partial-fill restart/reconcile cycle.
    # Legacy markers omit it; those may resolve only while no fill has yet been applied.
    orig_entry_price: float | None = None

    def __post_init__(self) -> None:
        if not self.symbol.strip():
            raise StateStoreError("PyramidAddMarker.symbol must be non-empty")
        if self.add_qty <= 0:
            raise StateStoreError(f"PyramidAddMarker.add_qty must be > 0, got {self.add_qty}")
        if not math.isfinite(self.price) or self.price <= 0:
            raise StateStoreError(
                f"PyramidAddMarker.price must be finite > 0, got {self.price}"
            )
        if self.expected_pyramid_count <= 0:
            raise StateStoreError(
                f"PyramidAddMarker.expected_pyramid_count must be > 0, "
                f"got {self.expected_pyramid_count}"
            )
        if self.orig_qty_open <= 0:
            raise StateStoreError(
                f"PyramidAddMarker.orig_qty_open must be > 0, got {self.orig_qty_open}"
            )
        if not self.trading_date.strip():
            raise StateStoreError("PyramidAddMarker.trading_date must be non-empty")
        if self.orig_entry_price is not None and (
            not math.isfinite(self.orig_entry_price) or self.orig_entry_price <= 0
        ):
            raise StateStoreError("PyramidAddMarker.orig_entry_price must be finite > 0")

    def to_dict(self) -> dict[str, object]:
        return {
            "symbol": self.symbol,
            "add_qty": self.add_qty,
            "price": self.price,
            "expected_pyramid_count": self.expected_pyramid_count,
            "orig_qty_open": self.orig_qty_open,
            "trading_date": self.trading_date,
            "run_id": self.run_id,
            "created_at_utc": self.created_at_utc,
            "strategy_id": self.strategy_id,
            "broker_order_no": self.broker_order_no,
            "org_no": self.org_no,
            "cancel_requested": self.cancel_requested,
            "orig_entry_price": self.orig_entry_price,
        }


def _pyramid_marker_from_dict(d: Mapping[str, object]) -> PyramidAddMarker:
    try:
        return PyramidAddMarker(
            symbol=str(d["symbol"]),
            add_qty=_as_int(d["add_qty"]),
            price=_as_float(d["price"]),
            expected_pyramid_count=_as_int(d["expected_pyramid_count"]),
            orig_qty_open=_as_int(d["orig_qty_open"]),
            trading_date=str(d["trading_date"]),
            run_id=str(d["run_id"]),
            created_at_utc=str(d["created_at_utc"]),
            strategy_id=(str(d["strategy_id"]) if d.get("strategy_id") is not None else None),
            broker_order_no=(
                str(d["broker_order_no"]) if d.get("broker_order_no") is not None else None
            ),
            org_no=(str(d["org_no"]) if d.get("org_no") is not None else None),
            cancel_requested=bool(d.get("cancel_requested", False)),
            orig_entry_price=(
                _as_float(d["orig_entry_price"]) if d.get("orig_entry_price") is not None else None
            ),
        )
    except (KeyError, TypeError, ValueError) as exc:
        raise StateStoreError(f"corrupt persisted pyramid-add marker: {exc}") from exc


@dataclass(frozen=True)
class LadderTrigger:
    """live 사다리 배선(2~3 leg): leg1 체결 후 다음 rung 을 브로커에 미리 걸지 않고 **루프-관리 합성
    트리거**로 arm 하는 durable 상태. leg1 = 기존 resting LIMIT 진입 경로 재사용(단일 working 주문);
    leg2 = 관측가가 ``leg2_price`` 이하로 터치하면 그 틱 MARKET BUY 를 제출하고(피라미딩 마커 기계
    재사용) shadow ``_rebuild_position_on_leg`` 동형으로 포지션을 grow 한다(가중평균 entry·plan_stop
    고정·raise-only). C4a 3-leg: ``leg3_*`` 가 set 이면 leg2 grow 후 트리거가 rearm 된다(leg3 → leg2
    자리 승격·leg3 소거 — 트리거는 항상 "다음 rung 1개"만 본다. 상세 = order_loop._submit_ladder_leg2).

    **동시 복수 브로커 지정가 금지 제약의 귀결**: paper 브로커 뷰가 position-level 이라 같은 심볼 2개 open
    order 의 order-level 체결 귀속이 구조적으로 모호 → leg2 를 브로커에 resting 하지 않고 터치-제출한다.
    편차(정직): leg2 체결가 ≈ 관측가(계획가 아님·단 관측가<=leg2_price 라 계획가보다 우호). shadow 는 계획가
    체결. §7 가상원장/prod order-inquiry 후속 트랙 귀속.

    ``leg2_price`` = leg2 계획 지정가(shadow tranche.legs[-1].trigger_price, 호가정렬됨) — 관측가 터치 판정
    임계·grow 체결가 소스. ``leg2_qty`` = leg2 계획 수량(build_tranche_plan 결정론 분할). ``plan_stop`` =
    사다리 공유 스톱(고정·모든 leg 아래). ``leg1_price`` = leg1 계획 지정가(leg1 체결 대조·grow 가중평균 소스).
    ``strategy_id`` = 전략 라벨(F2 복합키·leg1 position 스탬프와 동일). ``support_level`` = X-4 SUPPORT_LOST
    reap 기준(shadow structure_lo = leg2 trigger 가·zone_lo). ``invalidation_price`` = 동적 배치 대기 취소가
    (임펄스 有 시만·현재 shadow impulse None → 항상 None). ``early_min_price``·``early_prev_price``·
    ``early_prev_up`` = 2차 앞당김 추적 상태(leg1 체결 후 관측 최저·직전가·직전상승 — shadow ShadowPlan
    미러). ``zone_hi``·``zone_lo`` = 50% 침투 판정 좌표(shadow ShadowPlan.zone_hi/lo = 두 leg 원가).
    ``trading_date``·``run_id``·``created_at_utc`` = 감사/EOD day-order 만료 판정.
    """

    symbol: str
    leg1_price: float
    leg2_price: float
    leg2_qty: int
    plan_stop: float
    strategy_id: str
    support_level: float
    zone_hi: float
    zone_lo: float
    trading_date: str
    run_id: str
    created_at_utc: str
    invalidation_price: float | None = None
    # 2차 앞당김 추적(leg1 체결 후 갱신 — shadow ShadowPlan.min_price_since_leg1/prev_price/prev_up 미러).
    early_min_price: float | None = None
    early_prev_price: float | None = None
    early_prev_up: bool = False
    # C4a(owner 승인 2026-07-12): 3차 leg — 구조-only 3-leg 계획일 때만 both-set(아니면 both-None =
    # 2-leg·구파일/구경로 byte-동형). leg2 체결(grow) 후 트리거를 rearm 할 때 leg2 자리로 승격되고
    # 여기는 None 으로 소거된다(_submit_ladder_leg2 — 한 트리거는 항상 "다음 rung 1개"만 arm).
    leg3_price: float | None = None
    leg3_qty: int | None = None

    def __post_init__(self) -> None:
        if not self.symbol.strip():
            raise StateStoreError("LadderTrigger.symbol must be non-empty")
        if not self.strategy_id.strip():
            raise StateStoreError("LadderTrigger.strategy_id must be non-empty")
        if not self.trading_date.strip():
            raise StateStoreError("LadderTrigger.trading_date must be non-empty")
        if self.leg2_qty <= 0:
            raise StateStoreError(f"LadderTrigger.leg2_qty must be > 0, got {self.leg2_qty}")
        for name, val in (
            ("leg1_price", self.leg1_price), ("leg2_price", self.leg2_price),
            ("plan_stop", self.plan_stop), ("support_level", self.support_level),
            ("zone_hi", self.zone_hi), ("zone_lo", self.zone_lo),
        ):
            if not (math.isfinite(val) and val > 0.0):
                raise StateStoreError(f"LadderTrigger.{name} must be finite > 0, got {val}")
        # anti-martingale/ladder 불변식(shadow build_tranche_plan 미러): leg1 > leg2 > plan_stop.
        if not (self.leg1_price > self.leg2_price > self.plan_stop):
            raise StateStoreError(
                f"LadderTrigger requires leg1 {self.leg1_price} > leg2 {self.leg2_price} > "
                f"plan_stop {self.plan_stop} (ladder-down / anti-martingale)"
            )
        if self.invalidation_price is not None and (
            not math.isfinite(self.invalidation_price) or self.invalidation_price <= 0
        ):
            raise StateStoreError(
                f"LadderTrigger.invalidation_price must be finite > 0 or None, "
                f"got {self.invalidation_price}"
            )
        for name, opt_val in (
            ("early_min_price", self.early_min_price),
            ("early_prev_price", self.early_prev_price),
        ):
            if opt_val is not None and (not math.isfinite(opt_val) or opt_val <= 0):
                raise StateStoreError(
                    f"LadderTrigger.{name} must be finite > 0 or None, got {opt_val}"
                )
        # C4a leg3 불변식: both-or-neither·leg2 > leg3 > plan_stop(strict 내림)·qty 비증가(anti-martingale
        # — build_tranche_plan 이 계획 시점에 강제했지만 durable 재로드/수기 손상 파일도 fail-loud).
        if (self.leg3_price is None) != (self.leg3_qty is None):
            raise StateStoreError(
                f"LadderTrigger.leg3_price/leg3_qty must be both set or both None, "
                f"got {self.leg3_price!r}/{self.leg3_qty!r}"
            )
        if self.leg3_price is not None and self.leg3_qty is not None:
            if not (math.isfinite(self.leg3_price) and self.leg3_price > 0.0):
                raise StateStoreError(
                    f"LadderTrigger.leg3_price must be finite > 0, got {self.leg3_price}"
                )
            if self.leg3_qty <= 0:
                raise StateStoreError(
                    f"LadderTrigger.leg3_qty must be > 0, got {self.leg3_qty}"
                )
            if not (self.leg2_price > self.leg3_price > self.plan_stop):
                raise StateStoreError(
                    f"LadderTrigger requires leg2 {self.leg2_price} > leg3 {self.leg3_price} > "
                    f"plan_stop {self.plan_stop} (ladder-down / anti-martingale)"
                )
            if self.leg3_qty > self.leg2_qty:
                raise StateStoreError(
                    f"LadderTrigger anti-martingale violated: leg3_qty {self.leg3_qty} > "
                    f"leg2_qty {self.leg2_qty}"
                )

    def to_dict(self) -> dict[str, object]:
        return {
            "symbol": self.symbol,
            "leg1_price": self.leg1_price,
            "leg2_price": self.leg2_price,
            "leg2_qty": self.leg2_qty,
            "plan_stop": self.plan_stop,
            "strategy_id": self.strategy_id,
            "support_level": self.support_level,
            "zone_hi": self.zone_hi,
            "zone_lo": self.zone_lo,
            "trading_date": self.trading_date,
            "run_id": self.run_id,
            "created_at_utc": self.created_at_utc,
            "invalidation_price": self.invalidation_price,
            "early_min_price": self.early_min_price,
            "early_prev_price": self.early_prev_price,
            "early_prev_up": self.early_prev_up,
            "leg3_price": self.leg3_price,
            "leg3_qty": self.leg3_qty,
        }


def _ladder_trigger_from_dict(d: Mapping[str, object]) -> LadderTrigger:
    try:
        inval = d.get("invalidation_price")
        emin = d.get("early_min_price")
        eprev = d.get("early_prev_price")
        l3p = d.get("leg3_price")   # C4a: 구파일 키 부재 = None(2-leg 하위호환)
        l3q = d.get("leg3_qty")
        return LadderTrigger(
            symbol=str(d["symbol"]),
            leg1_price=_as_float(d["leg1_price"]),
            leg2_price=_as_float(d["leg2_price"]),
            leg2_qty=_as_int(d["leg2_qty"]),
            plan_stop=_as_float(d["plan_stop"]),
            strategy_id=str(d["strategy_id"]),
            support_level=_as_float(d["support_level"]),
            zone_hi=_as_float(d["zone_hi"]),
            zone_lo=_as_float(d["zone_lo"]),
            trading_date=str(d["trading_date"]),
            run_id=str(d["run_id"]),
            created_at_utc=str(d["created_at_utc"]),
            invalidation_price=None if inval is None else _as_float(inval),
            early_min_price=None if emin is None else _as_float(emin),
            early_prev_price=None if eprev is None else _as_float(eprev),
            early_prev_up=bool(d.get("early_prev_up", False)),
            leg3_price=None if l3p is None else _as_float(l3p),
            leg3_qty=None if l3q is None else _as_int(l3q),
        )
    except (KeyError, TypeError, ValueError) as exc:
        raise StateStoreError(f"corrupt persisted ladder trigger: {exc}") from exc


@dataclass(frozen=True)
class RuntimeState:
    """The durable facts the live loop must survive a restart with.

    ``daily_realized_pnl_krw`` + ``realized_pnl_date`` make the daily-loss MTM gate survive a
    restart: the realized P&L is persisted with the trading date it belongs to, so a restart on
    the SAME day restores it (a restart no longer zeroes the day's losses — Risk Reviewer MAJOR-2),
    and a boot on a NEW trading day resets it (the loop compares the date). ``realized_pnl_date``
    empty == no daily P&L recorded yet (cold).
    """

    positions: dict[str, Position]      # bot-managed OPEN positions, keyed by symbol
    declared_external: frozenset[str]   # operator-declared manual holdings (quarantine)
    daily_realized_pnl_krw: float = 0.0  # realized P&L for `realized_pnl_date` (durable daily gate)
    realized_pnl_date: str = ""          # the trading date the daily realized P&L belongs to
    open_buys: dict[str, OpenBuyIntent] = field(default_factory=dict)  # in-flight BUY intents by symbol
    # 누적 drawdown circuit-breaker의 durable high-water mark(역대 peak account_equity, KRW). daily P&L과
    # 달리 날짜를 넘어 지속 = campaign DD. 재시작 시 복원되어 'restart가 drawdown을 0으로 리셋'하는
    # 안전구멍을 막는다(daily-loss MAJOR-2와 동형). 0.0 = 아직 peak 미기록(cold/pre-A3 파일 → 첫 틱에
    # 라이브 equity로 재구축). 입출금 보정 없음(paper=무입출금; 실계좌는 flow-adjusted 필요).
    peak_equity_krw: float = 0.0
    # R3-s2 L1: 일손실 게이트 분모 = "그 날 첫 관측 평가자본"(tot_evlu_amt) 앵커. 장중 재소싱으로 변동하는
    # 실 equity 대신 이 앵커를 분모로 고정(prop-firm start-of-day drawdown 규약). 날짜와 함께 durable —
    # 같은 날 재시작은 앵커 유지, 새 날은 loop 이 첫 소싱으로 재동결. 0.0/"" = 아직 미동결(구 파일 하위호환).
    session_anchor_equity_krw: float = 0.0
    session_anchor_date: str = ""
    # M-7 time-stop(live 배선 s1): per-symbol 관측된 서로 다른 KR trading_date 집합. bars_held = len-1
    # (진입일=bar 0)의 durable 원천 — shadow ShadowPosition.seen_trading_dates 의 D7 영속과 동형으로
    # 재시작이 세션 카운트를 리셋하지 않게 한다(어느 날 관측됐는지의 진실은 durable 기록뿐 = 캘린더 소급
    # 재구축은 look-ahead 위험). 부재(구 파일) → 빈 dict → 첫 priced 틱부터 재축적(하위호환·honest).
    seen_trading_dates: dict[str, set[str]] = field(default_factory=dict)
    # M-4 피라미딩 live 배선(S2 폐쇄): in-flight add BUY 멱등 마커(symbol -> marker). broker 콜 前
    # 즉시-persist·grow 적용 시 해소(같은 원자 save). 부재(구 파일) → 빈 dict(하위호환).
    pyramid_add_markers: dict[str, PyramidAddMarker] = field(default_factory=dict)
    # 사다리 live 배선: armed leg2 합성 트리거(symbol -> trigger). leg1 체결(=포지션 생성) 시 arm,
    # leg2 체결/무효화 시 해소(2차 앞당김 추적 상태도 여기 durable — 재시작이 침투/상승 카운트를 잃지
    # 않게). 부재(구 파일) → 빈 dict(하위호환·재시작 후 재축적 = leg1 은 open_buys/positions 로 복원).
    ladder_triggers: dict[str, LadderTrigger] = field(default_factory=dict)
    # 사다리 leg2 in-flight 멱등 마커(S2 폐쇄·PyramidAddMarker 재사용·별도 dict). broker 콜 前 즉시-persist·
    # grow 적용 시 해소. 부재(구 파일) → 빈 dict(하위호환).
    ladder_leg2_markers: dict[str, PyramidAddMarker] = field(default_factory=dict)

    @staticmethod
    def empty() -> RuntimeState:
        return RuntimeState(positions={}, declared_external=frozenset())


class RuntimeStateStore:
    """Atomically persists + loads the live loop's durable state under the mode partition."""

    def __init__(self, state_dir: str | Path) -> None:
        self._path = Path(state_dir) / _STATE_FILENAME

    @property
    def path(self) -> Path:
        return self._path

    def save(self, state: RuntimeState) -> None:
        """Atomically persist the current managed positions + external declarations + daily P&L."""
        from stockbot.shared.legacy_retirement import (
            require_legacy_authority_for_protective_write,
        )
        require_legacy_authority_for_protective_write()
        write_json(
            self._path,
            {
                "version": _SCHEMA_VERSION,
                # 공존 live 슬라이스 A: JSON 키 = (symbol, strategy_id) 복합키(``_identity_key``·값에서
                # 산출 — 호출부가 symbol/복합 어느 키로 넘겨도 정확). load 는 이 키를 무시하고 pos/intent
                # 필드에서 동일 재구성(구 symbol-키 파일 무손실 승계·version bump 불요).
                "positions": {
                    _identity_key(p.symbol, p.strategy_id): _position_to_dict(p)
                    for p in state.positions.values()
                },
                "declared_external": sorted(state.declared_external),
                "daily_realized_pnl_krw": state.daily_realized_pnl_krw,
                "realized_pnl_date": state.realized_pnl_date,
                "open_buys": {
                    _identity_key(intent.symbol, intent.strategy_id): intent.to_dict()
                    for intent in state.open_buys.values()
                },
                "peak_equity_krw": state.peak_equity_krw,
                "session_anchor_equity_krw": state.session_anchor_equity_krw,
                "session_anchor_date": state.session_anchor_date,
                # M-7 time-stop: (symbol, strategy_id) 복합키 → seen-session set. 키가 이미 복합키
                # (runtime ledger)이면 그대로, 구 파일(symbol 키)이면 load 가 무손실 흡수(dict 값 재키잉
                # 불요 — 이 map 은 자체 struct 부재라 키 문자열이 유일 정체성). sorted list(결정론·JSON-safe).
                "seen_trading_dates": {
                    key: sorted(dates) for key, dates in state.seen_trading_dates.items()
                },
                # M-4 피라미딩: in-flight add 멱등 마커(S2 폐쇄 — broker 콜 前 즉시-persist 대상). in-flight
                # 주문 마커는 심볼당 직렬화(동시 복수 주문 금지)라 symbol 키 유지(PyramidAddMarker=strategy_id 부재).
                "pyramid_add_markers": {
                    m.symbol: m.to_dict() for m in state.pyramid_add_markers.values()
                },
                # 사다리 live 배선: armed leg2 합성 트리거(leg1 체결 후 arm·leg2 체결/무효화 시 해소).
                # LadderTrigger 는 strategy_id 보유 → (symbol, strategy_id) 복합키.
                "ladder_triggers": {
                    _identity_key(t.symbol, t.strategy_id): t.to_dict()
                    for t in state.ladder_triggers.values()
                },
                # 사다리 leg2 in-flight 멱등 마커(S2 폐쇄 — broker 콜 前 즉시-persist 대상). in-flight 주문
                # 마커라 symbol 키(pyramid_add_markers 동형·직렬화).
                "ladder_leg2_markers": {
                    m.symbol: m.to_dict() for m in state.ladder_leg2_markers.values()
                },
            },
        )

    def load(self) -> RuntimeState:
        """Load durable state. Absent file -> empty (cold boot). Corrupt/wrong-version -> raise.

        The absent/corrupt distinction is the crux: an absent file is a legitimate cold
        boot (no positions yet); a corrupt or wrong-version file is NOT a cold boot and
        must not be silently treated as 'no positions' (that abandons real inventory).
        """
        from stockbot.shared.legacy_retirement import require_legacy_authority
        require_legacy_authority()
        try:
            data = read_json_or_none(self._path)
        except json.JSONDecodeError as exc:
            # corrupt JSON is NOT a cold boot — fail loud so the caller halts.
            raise StateStoreError(f"state file is not valid JSON ({self._path}): {exc}") from exc
        if data is None:
            return RuntimeState.empty()  # cold boot: no state file yet
        if not isinstance(data, dict):
            raise StateStoreError(f"state file is not a JSON object: {self._path}")
        version = data.get("version")
        if version != _SCHEMA_VERSION:
            raise StateStoreError(
                f"state schema version {version!r} != expected {_SCHEMA_VERSION} "
                f"({self._path}) — refusing to boot on an unrecognized state file"
            )
        raw_positions = data.get("positions")
        if not isinstance(raw_positions, dict):
            raise StateStoreError(f"state 'positions' is not an object: {self._path}")
        positions: dict[str, Position] = {}
        for stored_key, row in raw_positions.items():
            if not isinstance(row, dict):
                raise StateStoreError(f"position row for {stored_key!r} is not an object")
            pos = _position_from_dict(row)
            # 공존 live 슬라이스 A: 복합키를 **복원된 position(symbol, strategy_id)에서 재구성** — JSON 키가
            # 신 복합키이든 구 symbol-단독 키이든 무손실 복원(strategy_id 는 position 필드에 이미 각인).
            # strategy None(레거시 pre-invariant) = bare-symbol 키 유지(evict 아님·관리 지속). shadow 의
            # pos.symbol!=키 무결성 검사는 이 재구성이 대체(구 검사는 symbol-키 전제라 복합키에서 항상 거짓).
            positions[_identity_key(pos.symbol, pos.strategy_id)] = pos
        raw_external = data.get("declared_external", [])
        if not isinstance(raw_external, list):
            raise StateStoreError(f"state 'declared_external' is not a list: {self._path}")
        declared = frozenset(str(s) for s in raw_external)
        raw_pnl = data.get("daily_realized_pnl_krw", 0.0)
        try:
            daily_pnl = float(raw_pnl)
        except (TypeError, ValueError) as exc:
            raise StateStoreError(
                f"state 'daily_realized_pnl_krw' is not a number ({raw_pnl!r}): {self._path}"
            ) from exc
        if not math.isfinite(daily_pnl):
            raise StateStoreError(f"state 'daily_realized_pnl_krw' is not finite: {self._path}")
        pnl_date = str(data.get("realized_pnl_date", ""))
        # 누적 DD high-water mark. 부재(pre-A3 파일) → 0.0(첫 틱에 라이브 equity로 재구축). 음수/비유한은
        # 손상 → fail-loud(조용히 drawdown 가드를 망가뜨리지 않는다). equity peak이므로 >= 0.
        raw_peak = data.get("peak_equity_krw", 0.0)
        try:
            peak_equity = float(raw_peak)
        except (TypeError, ValueError) as exc:
            raise StateStoreError(
                f"state 'peak_equity_krw' is not a number ({raw_peak!r}): {self._path}"
            ) from exc
        if not math.isfinite(peak_equity) or peak_equity < 0:
            raise StateStoreError(
                f"state 'peak_equity_krw' must be finite >= 0 ({peak_equity!r}): {self._path}"
            )
        # R3-s2 L1: 일손실 분모 앵커 + 날짜. 부재(구 파일) → 0.0/""(첫 소싱에서 재동결·하위호환). 음수/
        # 비유한 = 손상 → fail-loud(조용히 게이트 분모를 오염시키지 않는다; equity 앵커이므로 >= 0).
        raw_anchor = data.get("session_anchor_equity_krw", 0.0)
        try:
            session_anchor = float(raw_anchor)
        except (TypeError, ValueError) as exc:
            raise StateStoreError(
                f"state 'session_anchor_equity_krw' is not a number ({raw_anchor!r}): {self._path}"
            ) from exc
        if not math.isfinite(session_anchor) or session_anchor < 0:
            raise StateStoreError(
                f"state 'session_anchor_equity_krw' must be finite >= 0 "
                f"({session_anchor!r}): {self._path}"
            )
        session_anchor_date = str(data.get("session_anchor_date", ""))
        raw_open_buys = data.get("open_buys", {})
        if not isinstance(raw_open_buys, dict):
            raise StateStoreError(f"state 'open_buys' is not an object: {self._path}")
        open_buys: dict[str, OpenBuyIntent] = {}
        for stored_key, row in raw_open_buys.items():
            if not isinstance(row, dict):
                raise StateStoreError(f"open_buy row for {stored_key!r} is not an object")
            intent = _open_buy_from_dict(row)
            # 공존 live 슬라이스 A: 복합키 재구성(JSON 키 무시·구 symbol-키 무손실). strategy None = bare symbol.
            open_buys[_identity_key(intent.symbol, intent.strategy_id)] = intent
        # M-7 time-stop: (symbol, strategy_id) 복합키 → seen-session set. 부재(pre-slice 파일) → 빈 dict
        # (하위호환·재축적). 형상 위반(dict/list 아님) = 손상 → fail-loud. seen 은 자체 struct(strategy_id)
        # 가 없으므로 **로드된 positions 로 키를 재구성**: JSON 키(복합키 or 구 symbol-키)의 symbol 축이
        # 매칭되는 position 이 있으면 그 position 의 복합키로 재키잉(구 symbol-키 파일 무손실 — bars_held
        # 유지). 매칭 없으면 stored 키 그대로(청산된 심볼 잔재 = 다음 틱 prune). 오늘 1:1 이라 정확.
        raw_seen = data.get("seen_trading_dates", {})
        if not isinstance(raw_seen, dict):
            raise StateStoreError(f"state 'seen_trading_dates' is not an object: {self._path}")
        _sym_to_pos_key = {p.symbol: k for k, p in positions.items()}
        seen_trading_dates: dict[str, set[str]] = {}
        for key, dates in raw_seen.items():
            if not isinstance(dates, list):
                raise StateStoreError(
                    f"seen_trading_dates for {key!r} is not a list: {self._path}"
                )
            _stored_key = str(key)
            _sym = symbol_of_key(_stored_key)
            seen_trading_dates[_sym_to_pos_key.get(_sym, _stored_key)] = {str(d) for d in dates}
        # M-4 피라미딩: in-flight add 멱등 마커. symbol 키 유지(in-flight 주문 = 심볼당 직렬화·
        # PyramidAddMarker=strategy_id 부재). 부재(구 파일) → 빈 dict(하위호환). 형상 위반 = fail-loud.
        raw_markers = data.get("pyramid_add_markers", {})
        if not isinstance(raw_markers, dict):
            raise StateStoreError(f"state 'pyramid_add_markers' is not an object: {self._path}")
        pyramid_add_markers: dict[str, PyramidAddMarker] = {}
        for sym, row in raw_markers.items():
            if not isinstance(row, dict):
                raise StateStoreError(f"pyramid_add_marker row for {sym!r} is not an object")
            marker = _pyramid_marker_from_dict(row)
            if marker.symbol != sym:
                raise StateStoreError(
                    f"pyramid_add_marker key {sym!r} != row symbol {marker.symbol!r} (corrupt store)"
                )
            pyramid_add_markers[sym] = marker
        # 사다리 live 배선: armed leg2 합성 트리거. (symbol, strategy_id) 복합키(LadderTrigger 는 strategy_id
        # 보유·non-empty)를 trigger 필드에서 재구성(JSON 키 무시·구 symbol-키 무손실). 형상 위반 = fail-loud.
        raw_triggers = data.get("ladder_triggers", {})
        if not isinstance(raw_triggers, dict):
            raise StateStoreError(f"state 'ladder_triggers' is not an object: {self._path}")
        ladder_triggers: dict[str, LadderTrigger] = {}
        for stored_key, row in raw_triggers.items():
            if not isinstance(row, dict):
                raise StateStoreError(f"ladder_trigger row for {stored_key!r} is not an object")
            trigger = _ladder_trigger_from_dict(row)
            ladder_triggers[_identity_key(trigger.symbol, trigger.strategy_id)] = trigger
        # 사다리 leg2 in-flight 멱등 마커(PyramidAddMarker 재사용). symbol 키 유지(in-flight 주문·직렬화·
        # strategy_id 부재). 부재(구 파일) → 빈 dict. 형상 위반 = fail-loud.
        raw_leg2 = data.get("ladder_leg2_markers", {})
        if not isinstance(raw_leg2, dict):
            raise StateStoreError(f"state 'ladder_leg2_markers' is not an object: {self._path}")
        ladder_leg2_markers: dict[str, PyramidAddMarker] = {}
        for sym, row in raw_leg2.items():
            if not isinstance(row, dict):
                raise StateStoreError(f"ladder_leg2_marker row for {sym!r} is not an object")
            marker = _pyramid_marker_from_dict(row)
            if marker.symbol != sym:
                raise StateStoreError(
                    f"ladder_leg2_marker key {sym!r} != row symbol {marker.symbol!r} (corrupt store)"
                )
            ladder_leg2_markers[sym] = marker
        return RuntimeState(
            positions=positions, declared_external=declared,
            daily_realized_pnl_krw=daily_pnl, realized_pnl_date=pnl_date,
            open_buys=open_buys, peak_equity_krw=peak_equity,
            session_anchor_equity_krw=session_anchor, session_anchor_date=session_anchor_date,
            seen_trading_dates=seen_trading_dates,
            pyramid_add_markers=pyramid_add_markers,
            ladder_triggers=ladder_triggers,
            ladder_leg2_markers=ladder_leg2_markers,
        )


# --------------------------- boot-rehydrate plan ---------------------------


@dataclass(frozen=True)
class RehydratePlan:
    """How to reconcile persisted managed positions against the live broker balance at boot.

    Fail-closed: every held symbol lands in exactly one bucket; none is silently ignored.
    """

    re_adopt: tuple[Position, ...]                  # balance qty == managed qty_open -> resume + re-arm stop
    clamp_and_block: tuple[tuple[str, int], ...]    # balance < managed (shares sold under us) -> clamp + block + alert
    surplus_block: tuple[tuple[str, int], ...]      # balance > managed (extra on a bot symbol) -> block + alert
    drop: tuple[str, ...]                           # managed but balance flat -> position is gone, drop
    halt_unattributable: tuple[str, ...]            # held inventory, neither managed nor declared-external nor an open intent -> HALT
    quarantine_external: tuple[str, ...]            # operator-declared external holding -> quarantine (never auto-managed)
    recover_buy_fill: tuple[str, ...] = ()          # held, not managed, matches an open-BUY intent -> rebuild + re-arm stop (D)

    @property
    def requires_halt(self) -> bool:
        """True if any held inventory cannot be positively attributed -> operator triage."""
        return bool(self.halt_unattributable)

    def to_dict(self) -> dict[str, object]:
        return {
            "re_adopt": [p.symbol for p in self.re_adopt],
            "clamp_and_block": [list(t) for t in self.clamp_and_block],
            "surplus_block": [list(t) for t in self.surplus_block],
            "drop": list(self.drop),
            "halt_unattributable": list(self.halt_unattributable),
            "quarantine_external": list(self.quarantine_external),
            "recover_buy_fill": list(self.recover_buy_fill),
        }


def build_rehydrate_plan(
    state: RuntimeState,
    holdings: Iterable[Holding],
) -> RehydratePlan:
    """Reconcile persisted managed positions against the live balance. Pure.

    Governing rule (fail-closed): a held symbol is NEVER silently ignored.
      * managed + balance == qty_open      -> re_adopt (resume management, re-arm stop)
      * managed + 0 < balance < qty_open   -> clamp_and_block (shares left from under us)
      * managed + balance > qty_open       -> surplus_block (unexplained extra)
      * managed + balance == 0             -> drop (position is flat)
      * held, not managed, declared-external -> quarantine_external (e.g. 빙그레)
      * held, not managed, matches open-BUY intent -> recover_buy_fill (a crash-window entry fill;
                                                the caller rebuilds the Position from the broker's
                                                fill price + the persisted stop and re-adopts it)
      * held, not managed, NOT declared, NO intent -> halt_unattributable (an undeclared manual buy
                                                or otherwise unexplained inventory; HALT)

    공존 B F-1(setup별 배분 — 직렬화[심볼당 in-flight 1주문] 덕에 귀속이 결정론): state.positions 는
    (symbol, strategy_id) 복합키·broker 잔고는 symbol-only. **durable position 은 각자 qty 가 정확**하므로
    스톱 보존(재무장)이 본질 — 잔여(bq - Σ durable qty)만 별도 귀속한다. 분기표(원칙 H):

    | # | 조건 | 처분 |
    |---|---|---|
    | R0 | bq == 0 | drop(전 setup 소멸·byte-identical) |
    | R1 | bq == Σ | re_adopt 전 setup(byte-identical) |
    | R2 | bq > Σ ∧ unbuilt intent 존재 | re_adopt 전 durable + recover_buy_fill(잔여 = 그 intent 의
    |    |          | 크래시-윈도우 체결분 — boot 이 min(잔여, intent.qty) cap·초과분은 in-run naked 표면) |
    | R3 | bq > Σ ∧ intent 없음 | n==1: surplus_block(재입양 안 함·byte-identical) / n>=2: re_adopt 전
    |    |          | durable(스톱 보존) + surplus_block(잔여 unexplained → 차단·naked 표면) |
    | R4 | bq < Σ (deficit) | clamp_and_block — boot 이 저장 순서 클램프 배분으로 durable setup 스톱을
    |    |          | 보존 재입양(n==1 = 기존 클램프 byte-identical)·부족분만 절삭·차단 |

    unbuilt intent = 복합키가 positions 에 없는 open_buy(빌드 前 크래시) — 직렬화로 심볼당 최대 1개.
    반환 버킷은 broker-view 라 symbol 리스트 유지(re_adopt 는 Position 값·복합 정체성 보유).
    """
    holding_qty = {h.symbol: h.qty for h in holdings}
    managed_symbols = {p.symbol for p in state.positions.values()}
    open_buy_symbols = {intent.symbol for intent in state.open_buys.values()}
    # 공존 B F-1: unbuilt intent(포지션 미빌드 크래시-윈도우 BUY) 보유 심볼 — R2 잔여 귀속 소스.
    unbuilt_intent_syms = {
        intent.symbol
        for key, intent in state.open_buys.items()
        if key not in state.positions
    }

    # 공존 B: 심볼 → 그 심볼의 전 setup Position(복합키 값). 삽입 순 보존(결정론).
    positions_by_symbol: dict[str, list[Position]] = {}
    for pos in state.positions.values():
        positions_by_symbol.setdefault(pos.symbol, []).append(pos)

    re_adopt: list[Position] = []
    clamp_and_block: list[tuple[str, int]] = []
    surplus_block: list[tuple[str, int]] = []
    drop: list[str] = []
    recover_buy_fill: list[str] = []

    for sym, poss in positions_by_symbol.items():
        bq = holding_qty.get(sym, 0)
        total = sum(p.qty_open for p in poss)
        if bq == 0:  # R0
            drop.append(sym)  # 심볼 전 setup 소멸(잔고 flat)
        elif bq == total:  # R1
            re_adopt.extend(poss)  # 심볼 전 setup 재입양(합산 == 잔고)
        elif bq > total and sym in unbuilt_intent_syms:  # R2 — 크래시-윈도우 2번째 setup 체결
            # durable 은 각자 qty 정확 → 전 setup 스톱 재무장(F-1: 정상 setup 이 스톱을 잃는 구버그 폐쇄).
            # 잔여(bq-total)는 unbuilt intent 의 체결분 → recover(boot 이 잔여·유도 체결가로 회복).
            re_adopt.extend(poss)
            recover_buy_fill.append(sym)
        elif bq > total:  # R3 — 잔여 unexplained(intent 없음)
            if len(poss) > 1:
                # n>=2: durable 스톱 보존 재입양 + 잔여만 차단(스톱 잃는 심볼-전체 차단 금지 — F-1).
                re_adopt.extend(poss)
            surplus_block.append((sym, bq))  # n==1 은 기존 surplus(재입양 안 함·byte-identical)
        else:  # R4 — deficit(bq < total)
            # boot 이 저장 순서 클램프 배분(setup 별 min(qty, 잔여)) — n==1 = 기존 클램프 byte-identical.
            clamp_and_block.append((sym, bq))

    quarantine_external: list[str] = []
    halt_unattributable: list[str] = []
    for sym in holding_qty:
        if sym in managed_symbols:
            continue  # already handled above
        if sym in state.declared_external:
            quarantine_external.append(sym)
        elif sym in open_buy_symbols:
            # A submitted BUY whose Position was not yet built+persisted when the process died: the
            # held shares ARE the bot's (it has the intent on record). Recover (rebuild + re-arm the
            # stop) rather than HALT — a deferred-fill that simply outran the crash, not an anomaly.
            recover_buy_fill.append(sym)
        else:
            halt_unattributable.append(sym)

    return RehydratePlan(
        re_adopt=tuple(re_adopt),
        clamp_and_block=tuple(sorted(clamp_and_block)),
        surplus_block=tuple(sorted(surplus_block)),
        drop=tuple(sorted(drop)),
        halt_unattributable=tuple(sorted(halt_unattributable)),
        quarantine_external=tuple(sorted(quarantine_external)),
        recover_buy_fill=tuple(sorted(recover_buy_fill)),
    )
