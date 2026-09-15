"""V3 entry_decision.v1 contract.

The single source of truth for the decision EntryDecider emits after consuming
(ActivationResult + RiskResult + SizingResult). It is the hand-off to the broker
adapter (ENTER_* actions), a queued pullback (QUEUE_PULLBACK), or a terminal no-trade
(WATCH_TRIGGER / REJECT / BLOCK). Every decision is appended to
shared/logs/entry_decision_log.jsonl via to_dict().

This is produced IN-PROCESS by v3_trader and only logged — it never crosses the
file boundary as untrusted input (unlike candidate.v1). So there is deliberately
NO parse_*/forbidden-field validator here: that would be dead code with no
untrusted producer. Correctness is enforced at construction via __post_init__
invariants instead (architecture rule H: enumerate the action/field cases).

Provenance (memory feedback-traceability): every emitted artifact carries run_id +
decided_at_utc so a logged decision is traceable to the loop iteration that made it.

Action / field-population table (the invariants __post_init__ enforces):

  action               | qty   | stop_loss | limit_price | hard_block
  ---------------------|-------|-----------|-------------|-----------
  ENTER_NOW            | >= 1  | required  | None        | None
  ENTER_SMALL          | >= 1  | required  | None        | None
  ENTER_LIMIT_PULLBACK | >= 1  | required  | required    | None
  QUEUE_PULLBACK       | 0     | optional  | required    | None
  WATCH_TRIGGER        | 0     | optional  | None        | None
  REJECT               | 0     | None      | None        | None
  BLOCK                | 0     | None      | None        | required

ENTER_NOW vs ENTER_SMALL is the STR-4 starter-tranche split: ENTER_SMALL is emitted when the
sizer stamped the quantity as the planned first tranche (``SizingResult.capped_by ==
entry_decider.STARTER_CAPPED_BY``), i.e. a planned ladder's leg1 taken immediately; ENTER_NOW is a
full-size entry.  (The old RiskScoreTracker rolling-percentile half-size split was removed — it
halved every entry because ``rr_ratio`` was never wired.)
BLOCK is a RiskEngine hard block (carries the HardBlockCode value). REJECT is a
soft no-trade (activation not met, or sizer returned qty==0 for a non-block reason).
"""
from __future__ import annotations

from dataclasses import dataclass, field
from enum import StrEnum
from typing import Any

SCHEMA_VERSION = "entry_decision.v1"


class EntryAction(StrEnum):
    ENTER_NOW = "ENTER_NOW"
    ENTER_SMALL = "ENTER_SMALL"
    ENTER_LIMIT_PULLBACK = "ENTER_LIMIT_PULLBACK"
    QUEUE_PULLBACK = "QUEUE_PULLBACK"
    WATCH_TRIGGER = "WATCH_TRIGGER"
    REJECT = "REJECT"
    BLOCK = "BLOCK"


# Actions that send shares to the broker (qty >= 1, stop_loss required).
ENTERING_ACTIONS = frozenset({
    EntryAction.ENTER_NOW,
    EntryAction.ENTER_SMALL,
    EntryAction.ENTER_LIMIT_PULLBACK,
})


class EntryDecisionError(ValueError):
    pass


@dataclass(frozen=True)
class EntryDecision:
    """One EntryDecider verdict. Invariants enforced in __post_init__."""

    schema_version: str
    run_id: str
    decided_at_utc: str
    trading_date: str
    symbol: str
    action: EntryAction
    reason: str
    # sizing (populated for ENTERING_ACTIONS; qty==0 otherwise)
    qty: int
    entry_price: float
    stop_loss: float | None
    limit_price: float | None
    per_share_risk: float
    risk_amount_krw: float
    # risk linkage (from RiskResult)
    risk_score: float
    rr_checked: bool
    hard_block: str | None
    soft_penalty_codes: tuple = field(default_factory=tuple)
    # activation linkage (from ActivationResult)
    activation_state: str | None = None
    rvol_band: str | None = None
    # P2(flow/13 S00): graded conviction — 등급이 사이징(risk_multiplier)에 이미 반영된 상태로
    # 여기 스탬프는 측정/저널용. strategy_id = 전략 1급 조인 키(P1·sidecar 경유 Position 스탬프).
    conviction_grade: str | None = None
    strategy_id: str | None = None
    # S0D-D1: 선제 손절 기준 구조 레벨(진입 동결) — OpenBuyIntent→Position 으로 운반해 스톱 前 청산 판정.
    structure_lo: float | None = None
    # M-2/T-2 (flow/13 S0D · shadow-live 파리티, alpha C2): 진입 시점 동결 값을 Position 으로 운반한다 —
    # ``atr_at_entry`` = Chandelier 트레일 앵커(일봉 ATR), ``target_at_entry`` = target-앵커 TP1 구조 목표가
    # (candidate scenario_target). shadow ``_open`` 이 스탬프하던 두 값을 live 도 스탬프해 chandelier 트레일·
    # target-TP1 이 live 에서도 실평가된다(종전엔 live 미스탬프→항상 None→fixed-R/r_multiple 폴백 = shadow net-R
    # 예측이 live 거동과 계통 이탈). decision 단계는 in-memory carrier: to_dict 미포함(저널은 기존 필드만·
    # 측정은 Position/ENTRY_SNAPSHOT 경유)·Position.__post_init__ 이 재검(finite>0/None). 스탬프 지점(order_loop)이
    # finite>0 만 통과시키므로(그 외 None) 여기 값은 항상 finite>0 또는 None(shadow _open 가드와 byte-동형).
    # 영속: Position 착지 후 position_store 가 두 값을 durable 보존(정상 재시작 파리티 — safety-audit MAJOR 수정).
    # ⚠️ 잔여: crash-window 재구성(_recover_position_from_intent·OpenBuyIntent)은 두 필드 미탑재 → None 폴백
    # (fixed-R/r_multiple = 변경 전 baseline·안전 방향[스톱 하락 없음]). OpenBuyIntent threading = 후속 판정.
    atr_at_entry: float | None = None
    target_at_entry: float | None = None
    # P-RS-day-b: 진입 ORB 동결 → Position 운반(단타 당일 구조 축). to_dict 미포함(in-memory carrier).
    orb_low: float | None = None
    orb_high: float | None = None
    # W5-L1b: 진입 tick board-routed 레짐(regime_state_used·bull/sideways/bear) — trade_journal_sink 가
    # ENTRY_SNAPSHOT feature_snapshot["market_regime"] 로 스탬프하는 측정 carrier(cohort regime 축·
    # look-ahead-safe: 결정 시점 산출값). to_dict 미포함(carrier-only·structure_lo 동형 — 저널 스키마
    # 무확장). None = 레짐 피드 부재/비진입 결정(honest — sink 가 키 자체를 생략).
    regime_state: str | None = None
    # 진입 결정 시점 메타는 기존 ENTRY_SNAPSHOT.feature_snapshot에 합류한다(별도 영속 스키마 없음).
    entry_meta: dict[str, object] | None = None
    # 사다리 진입은 1차 주문 qty와 전체 계획 target_qty가 다르므로 기존 snapshot target_qty carrier.
    plan_target_qty: int | None = None

    def __post_init__(self) -> None:
        if self.schema_version != SCHEMA_VERSION:
            raise EntryDecisionError(
                f"schema_version must be {SCHEMA_VERSION!r}, got {self.schema_version!r}"
            )
        if not isinstance(self.action, EntryAction):
            raise EntryDecisionError(f"action must be EntryAction, got {self.action!r}")
        if not self.run_id.strip():
            raise EntryDecisionError("run_id must be non-empty (provenance)")
        if not self.symbol.strip():
            raise EntryDecisionError("symbol must be non-empty")

        is_entering = self.action in ENTERING_ACTIONS
        if is_entering:
            if self.qty < 1:
                raise EntryDecisionError(f"{self.action} requires qty >= 1, got {self.qty}")
            if self.stop_loss is None:
                raise EntryDecisionError(f"{self.action} requires a stop_loss")
            if self.stop_loss >= self.entry_price:
                raise EntryDecisionError(
                    f"{self.action} stop_loss {self.stop_loss} must be below "
                    f"entry_price {self.entry_price} (long-only)"
                )
        elif self.qty != 0:
            raise EntryDecisionError(f"{self.action} is non-entering, qty must be 0, got {self.qty}")
        if self.entry_meta is not None and not isinstance(self.entry_meta, dict):
            raise EntryDecisionError("entry_meta must be a dict or None")
        if self.plan_target_qty is not None and (
            not isinstance(self.plan_target_qty, int)
            or self.plan_target_qty < self.qty
        ):
            raise EntryDecisionError(
                f"plan_target_qty must be an int >= qty, got {self.plan_target_qty!r} < {self.qty}"
            )

        if self.action == EntryAction.ENTER_LIMIT_PULLBACK and self.limit_price is None:
            raise EntryDecisionError("ENTER_LIMIT_PULLBACK requires a limit_price")
        if self.action == EntryAction.QUEUE_PULLBACK and self.limit_price is None:
            raise EntryDecisionError("QUEUE_PULLBACK requires a limit_price target")

        if self.action == EntryAction.BLOCK and self.hard_block is None:
            raise EntryDecisionError("BLOCK requires a hard_block code")
        if self.action != EntryAction.BLOCK and self.hard_block is not None:
            raise EntryDecisionError(
                f"hard_block set on non-BLOCK action {self.action}: {self.hard_block!r}"
            )

    @property
    def is_entering(self) -> bool:
        return self.action in ENTERING_ACTIONS

    def to_dict(self) -> dict[str, Any]:
        return {
            "schema_version": self.schema_version,
            "run_id": self.run_id,
            "decided_at_utc": self.decided_at_utc,
            "trading_date": self.trading_date,
            "symbol": self.symbol,
            "action": self.action.value,
            "reason": self.reason,
            "qty": self.qty,
            "entry_price": self.entry_price,
            "stop_loss": self.stop_loss,
            "limit_price": self.limit_price,
            "per_share_risk": self.per_share_risk,
            "risk_amount_krw": self.risk_amount_krw,
            "risk_score": self.risk_score,
            "rr_checked": self.rr_checked,
            "hard_block": self.hard_block,
            "soft_penalty_codes": list(self.soft_penalty_codes),
            "activation_state": self.activation_state,
            "rvol_band": self.rvol_band,
            "conviction_grade": self.conviction_grade,
            "strategy_id": self.strategy_id,
        }
