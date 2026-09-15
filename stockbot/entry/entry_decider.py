"""EntryDecider -- maps (ActivationResult + trigger + RiskResult + SizingResult) to an EntryDecision.

This is the RISK_CHECK -> action node of the state flow
(architecture.md: ARMED -> WATCH_TRIGGER/QUEUE_PULLBACK -> TRIGGERED -> RISK_CHECK
-> ENTER_*). It owns NO market-data watching: the trigger decision (did the level
fire? immediate vs pullback?) is the watcher layer's job and arrives as a
`TriggerIntent`. EntryDecider is a pure, deterministic mapper -- same inputs,
same EntryDecision -- so it is fully unit-testable without a price feed.

Decision precedence (architecture rule H -- enumerate before computing):

  1. RiskResult.hard_block set        -> BLOCK   (hard_block code carried)
  2. activation not ACTIVATED         -> REJECT  (unmet conditions in reason)
  3. trigger == WATCH                 -> WATCH_TRIGGER   (armed, still watching)
  4. trigger == QUEUE                 -> QUEUE_PULLBACK  (live pullback queue; needs target)
  5. sizing not sizable (qty < 1)     -> REJECT  (sizer reason carried)
  6. trigger == PULLBACK_LIMIT        -> ENTER_LIMIT_PULLBACK (needs limit_price)
  7. trigger == IMMEDIATE ∧ 스타터    -> ENTER_SMALL  (계획 1R 의 1/3 · STRATEGY.md §5-2)
  8. trigger == IMMEDIATE             -> ENTER_NOW

P2(flow/13 S00, 2026-07-02): (구) ENTER_NOW/ENTER_SMALL 동적 임계·rr_checked=False 반감은 폐기 —
사이즈 차등은 graded conviction 이 사이저 risk_multiplier(등급 x 컨텍스트 체인)로 담당하고,
decider 는 이미 등급-사이징된 qty 를 그대로 낸다(등급=사이즈 tier·차단 아님).
conviction/strategy_id 는 결정 스탬프(측정·저널용).

STR-4(2026-09-15) **스타터 액션 복원**: ``ENTER_SMALL`` 은 "생산 경로 없음"이 아니라 **잘못 라벨링
돼 있었다**. ``STRATEGY.md`` §5-2 의 스타터(계획 1R 의 1/3 을 자리 도달 전에 담그는 leg 0)는
``loose_entry.apply_loose_entry`` 가 이미 생산하고 있고(WATCH → IMMEDIATE 승격 + 1차 트랜치 1/3),
그 수량 축소는 사이저 결과에 ``capped_by == STARTER_CAPPED_BY`` 로 각인돼 이 함수까지 흘러온다.
그런데 decider 가 그것을 ``ENTER_NOW`` 로 내보내 **원장에서 전량 진입과 스타터가 구분되지 않았다**
(R6 §2-8 "ENTER_SMALL 생성 지점 미발견"의 실체). 이제 그 각인을 읽어 ``ENTER_SMALL`` 로 낸다 —
수량·가격·리스크는 그대로이고 **라벨만** 정직해진다(진입 능력 변화 0).
"""
from __future__ import annotations

from dataclasses import dataclass
from enum import StrEnum

from stockbot.analysis.decision_feature_bundle import (
    DecisionFeatureBundle,
    FeatureAuthority,
    evaluate_eligibility,
)
from stockbot.entry.activation.models import ActivationResult
from stockbot.entry.conviction import ConvictionGrade
from stockbot.risk.models import RiskResult
from stockbot.shared.contracts.entry_decision_schema import (
    SCHEMA_VERSION,
    EntryAction,
    EntryDecision,
)
from stockbot.shared.quant.risk_sizer import SizingResult
from stockbot.shared.utils.logging import get_logger
from stockbot.shared.utils.time_utils import utc_now_iso

log = get_logger(__name__)

#: 사이저 결과가 "이 수량은 **스타터 1차 트랜치**(계획 1R 의 1/3)로 줄인 것"임을 각인하는
#: ``SizingResult.capped_by`` 값 (STRATEGY.md §5-2 leg 0). 생산자 = loose/starter 승격 경로가
#: ``build_loose_tranche_plan`` 으로 1차 수량을 확정한 뒤 사이저 결과에 찍는다.
#: 소비자 = :meth:`EntryDecider.decide` (액션을 ``ENTER_SMALL`` 로 라벨) · 원장 사후 집계.
#: 어휘를 여기 두는 이유: ``loose_entry`` 는 이 모듈을 import 하므로(TriggerIntent) 역방향 import
#: 가 순환이 된다 — 두 모듈의 공통 상류가 이 모듈이다.
STARTER_CAPPED_BY = "loose_first_tranche"


@dataclass(frozen=True)
class ExternalContextEntryDecision:
    allowed: bool
    applied_to_entry: bool
    counterfactual_allowed: bool
    size_multiplier: float
    reason_codes: tuple[str, ...]
    bundle_id: str
    policy_version: str


@dataclass(frozen=True)
class ExternalContextExitDecision:
    allowed: bool
    reason_codes: tuple[str, ...]


def decide_external_context_entry(
    bundle: DecisionFeatureBundle,
    *,
    mode: str,
    invalidated: bool = False,
    expected_symbol: str | None = None,
    expected_market: str | None = None,
    expected_bundle_id: str | None = None,
) -> ExternalContextEntryDecision:
    """Return a shrink-only external-context decision without changing baseline entry authority."""
    identity_mismatch = (
        (expected_symbol is not None and expected_symbol.upper() != bundle.symbol)
        or (expected_market is not None and expected_market.upper() != bundle.market)
        or (expected_bundle_id is not None and expected_bundle_id != bundle.bundle_id)
    )
    eligibility = evaluate_eligibility(bundle)
    counterfactual = eligibility.rank and not invalidated and not identity_mismatch
    normalized_mode = mode.strip().lower()
    applied = (
        (normalized_mode == "live" and bundle.authority is FeatureAuthority.LIVE_DECISION)
        or (
            normalized_mode in {"paper", "shadow"}
            and bundle.authority in {
                FeatureAuthority.PAPER_DECISION, FeatureAuthority.LIVE_DECISION,
            }
        )
    )
    reasons = list(eligibility.reason_codes)
    if identity_mismatch:
        reasons.append("BUNDLE_IDENTITY_MISMATCH")
    if invalidated:
        reasons.append("EXTERNAL_CONTEXT_INVALIDATED")
    if not applied:
        reasons.append("EXTERNAL_CONTEXT_NOT_APPLIED")
    if applied and bundle.aggregate_score is not None and bundle.aggregate_score < 50:
        multiplier = max(0.0, min(1.0, 0.5 + bundle.aggregate_score / 100.0))
    else:
        multiplier = 1.0
    # Non-applied context is informational and cannot veto or expand the baseline decision.
    allowed = not (applied and (invalidated or identity_mismatch or not eligibility.entry))
    return ExternalContextEntryDecision(
        allowed=allowed,
        applied_to_entry=applied,
        counterfactual_allowed=counterfactual,
        size_multiplier=multiplier,
        reason_codes=tuple(dict.fromkeys(reasons)),
        bundle_id=bundle.bundle_id,
        policy_version=bundle.policy_version,
    )


def evaluate_exit_with_external_context(
    _decision: ExternalContextEntryDecision,
    *,
    protective_exit: bool,
) -> ExternalContextExitDecision:
    """External context can never block a protective exit."""
    if protective_exit:
        return ExternalContextExitDecision(True, ("PROTECTIVE_EXIT_INVARIANT",))
    return ExternalContextExitDecision(True, ("EXTERNAL_CONTEXT_NO_EXIT_AUTHORITY",))


class TriggerIntent(StrEnum):
    """What the watcher layer observed for an ACTIVATED, armed candidate."""

    IMMEDIATE = "immediate"          # entry level fired now -> enter at market
    PULLBACK_LIMIT = "pullback_limit"  # enter via resting limit on a pullback
    QUEUE = "queue"                  # not triggered; keep a live pullback queue
    WATCH = "watch"                  # armed, no trigger yet; keep watching


#: 이번 틱에 **자리에 도달한** intent 집합(= would_trigger). QUEUE/WATCH 는 대기다.
#: 두 집행 루프(``app.runtime.order_loop`` 라이브 · ``app.runtime.observe_loop`` shadow)가 이 한
#: 집합을 공유한다 — 각자 리터럴로 들고 있으면 한쪽만 바뀌어 같은 틱이 두 판정을 갖는다.
#: ``TriggerIntent`` 소유 모듈에 두는 이유 = 두 루프의 공통 하위 레이어(순환 import 0).
TRIGGERING_INTENTS: frozenset[TriggerIntent] = frozenset(
    {TriggerIntent.IMMEDIATE, TriggerIntent.PULLBACK_LIMIT}
)


class EntryDecider:
    """P2(flow/13 S00): 이진 반감(DeciderParams.small_size_fraction·enter_small_threshold) 폐기 —
    사이즈 차등은 graded conviction 이 사이저 risk_multiplier 로 담당(등급=사이즈 tier·차단 아님)."""

    def decide(
        self,
        *,
        run_id: str,
        trading_date: str,
        symbol: str,
        activation: ActivationResult,
        trigger: TriggerIntent,
        risk: RiskResult,
        sizing: SizingResult,
        entry_price: float,
        limit_price: float | None = None,
        conviction: ConvictionGrade | None = None,
        strategy_id: str | None = None,
        structure_lo: float | None = None,
        atr_at_entry: float | None = None,
        target_at_entry: float | None = None,
        orb_low: float | None = None,
        orb_high: float | None = None,
        regime_state: str | None = None,
    ) -> EntryDecision:
        """Produce the EntryDecision. `limit_price` is required for PULLBACK_LIMIT/QUEUE.

        ``atr_at_entry``/``target_at_entry`` (alpha C2 · shadow-live 파리티): 진입 동결 값 — 진입하는
        결정에만 스탬프(비진입 = None). 호출부가 finite>0 만 전달(그 외 None)하므로 Position 계약과 정합.
        ``orb_low``/``orb_high`` (P-RS-day-b): ORB 동결 → Position 단타 구조 축.
        ``regime_state`` (W5-L1b): 결정 시점 board-routed 레짐(regime_state_used) — 진입하는 결정에만
        스탬프(측정 carrier → 저널 sink 가 feature_snapshot["market_regime"] 로). 부재 = None(honest).
        """
        decided_at = utc_now_iso()
        soft_codes = tuple(p.code.value for p in risk.soft_penalties)

        # 1. hard block always wins (kill switch, missing SL, duplicate, daily loss, ...)
        if risk.hard_block is not None:
            return self._build(
                run_id, decided_at, trading_date, symbol, EntryAction.BLOCK,
                reason=risk.hard_block_reason or risk.hard_block.value,
                qty=0, entry_price=entry_price, stop_loss=None, limit_price=None,
                per_share_risk=0.0, risk_amount_krw=0.0, risk=risk,
                soft_codes=soft_codes, activation=activation,
                hard_block=risk.hard_block.value,
            )

        # 2. activation gate: not ACTIVATED -> no trade this evaluation
        if not activation.activated:
            return self._build(
                run_id, decided_at, trading_date, symbol, EntryAction.REJECT,
                reason=f"activation_not_met: unmet={list(activation.unmet)}",
                qty=0, entry_price=entry_price, stop_loss=None, limit_price=None,
                per_share_risk=0.0, risk_amount_krw=0.0, risk=risk,
                soft_codes=soft_codes, activation=activation, hard_block=None,
            )

        # 3/4. activated but no live trigger -> stay in the watch/queue state
        if trigger == TriggerIntent.WATCH:
            return self._build(
                run_id, decided_at, trading_date, symbol, EntryAction.WATCH_TRIGGER,
                reason="armed_watching", qty=0, entry_price=entry_price,
                stop_loss=None, limit_price=None, per_share_risk=0.0,
                risk_amount_krw=0.0, risk=risk, soft_codes=soft_codes,
                activation=activation, hard_block=None, strategy_id=strategy_id,
            )
        if trigger == TriggerIntent.QUEUE:
            if limit_price is None:
                raise ValueError("QUEUE trigger requires a limit_price (pullback target)")
            return self._build(
                run_id, decided_at, trading_date, symbol, EntryAction.QUEUE_PULLBACK,
                reason="queued_for_pullback", qty=0, entry_price=entry_price,
                stop_loss=None, limit_price=limit_price, per_share_risk=0.0,
                risk_amount_krw=0.0, risk=risk, soft_codes=soft_codes,
                activation=activation, hard_block=None, strategy_id=strategy_id,
            )

        # 5. a live trigger needs a sizable position
        if not sizing.sizable:
            return self._build(
                run_id, decided_at, trading_date, symbol, EntryAction.REJECT,
                reason=f"not_sizable: {sizing.reason}", qty=0, entry_price=entry_price,
                stop_loss=None, limit_price=None, per_share_risk=0.0,
                risk_amount_krw=0.0, risk=risk, soft_codes=soft_codes,
                activation=activation, hard_block=None,
            )

        # 5b. consistency guard: the sizer's stop must sit below the entry_price we were
        # handed.  This holds by construction when entry_price matches the price the sizer
        # used, but the two arrive as independent args -- a mismatched caller would otherwise
        # trip EntryDecision.__post_init__ mid-loop.  Convert that latent crash into a no-trade.
        if sizing.stop_loss is None or sizing.stop_loss >= entry_price:
            return self._build(
                run_id, decided_at, trading_date, symbol, EntryAction.REJECT,
                reason="stop_not_below_entry", qty=0, entry_price=entry_price,
                stop_loss=None, limit_price=None, per_share_risk=0.0,
                risk_amount_krw=0.0, risk=risk, soft_codes=soft_codes,
                activation=activation, hard_block=None,
            )

        # 6/7/8. ENTER — 사이즈 차등은 graded conviction(P2)이 사이저 risk_multiplier 로 이미
        # qty 에 반영됐다. (구) risk_score>동적p50 / rr_checked=False → 0.5x 이진 반감은 폐기:
        # rr_ratio 미배선으로 모든 진입이 상시 반토막이던 구조 편향(2026-07-02 감사 S1)의 근원.
        qty = sizing.qty
        realized_risk = qty * sizing.per_share_risk
        # STR-4: 이 수량이 스타터 1차 트랜치(계획 1R 의 1/3)인가 — 사이저가 찍은 각인이 유일 출처다
        # (decider 가 등급·비율로 재판정하면 loose 경로와 이원화된다). 스타터 승격은 자리 도달 전
        # 즉시 진입이므로 IMMEDIATE 로만 온다; PULLBACK_LIMIT(지정가 대기)은 스타터가 아니다.
        is_starter = sizing.capped_by == STARTER_CAPPED_BY
        if trigger == TriggerIntent.PULLBACK_LIMIT:
            if limit_price is None:
                raise ValueError("PULLBACK_LIMIT trigger requires a limit_price")
            action = EntryAction.ENTER_LIMIT_PULLBACK
        elif trigger == TriggerIntent.IMMEDIATE:
            action = EntryAction.ENTER_SMALL if is_starter else EntryAction.ENTER_NOW
        else:
            # fail-CLOSED: WATCH/QUEUE are handled above and a new TriggerIntent must never
            # fall through to a live market entry by default. Currently unreachable (defense in
            # depth) — a mis-added trigger raises here instead of silently entering at market.
            raise ValueError(f"unhandled trigger {trigger!r}")
        if is_starter and action is EntryAction.ENTER_SMALL:
            reason = (
                f"starter_tranche:{conviction.grade}" if conviction is not None
                else "starter_tranche"
            )
        else:
            reason = f"graded_size:{conviction.grade}" if conviction is not None else "full_size"

        return self._build(
            run_id, decided_at, trading_date, symbol, action,
            reason=reason,
            qty=qty, entry_price=entry_price, stop_loss=sizing.stop_loss,
            limit_price=(limit_price if action == EntryAction.ENTER_LIMIT_PULLBACK else None),
            per_share_risk=sizing.per_share_risk, risk_amount_krw=realized_risk,
            risk=risk, soft_codes=soft_codes, activation=activation, hard_block=None,
            conviction=conviction, strategy_id=strategy_id, structure_lo=structure_lo,
            atr_at_entry=atr_at_entry, target_at_entry=target_at_entry,
            orb_low=orb_low, orb_high=orb_high, regime_state=regime_state,
        )

    def _build(
        self,
        run_id: str,
        decided_at: str,
        trading_date: str,
        symbol: str,
        action: EntryAction,
        *,
        reason: str,
        qty: int,
        entry_price: float,
        stop_loss: float | None,
        limit_price: float | None,
        per_share_risk: float,
        risk_amount_krw: float,
        risk: RiskResult,
        soft_codes: tuple,
        activation: ActivationResult,
        hard_block: str | None,
        conviction: ConvictionGrade | None = None,
        strategy_id: str | None = None,
        structure_lo: float | None = None,
        atr_at_entry: float | None = None,
        target_at_entry: float | None = None,
        orb_low: float | None = None,
        orb_high: float | None = None,
        regime_state: str | None = None,
    ) -> EntryDecision:
        decision = EntryDecision(
            schema_version=SCHEMA_VERSION,
            run_id=run_id,
            decided_at_utc=decided_at,
            trading_date=trading_date,
            symbol=symbol,
            action=action,
            reason=reason,
            qty=qty,
            entry_price=entry_price,
            stop_loss=stop_loss,
            limit_price=limit_price,
            per_share_risk=per_share_risk,
            risk_amount_krw=risk_amount_krw,
            risk_score=risk.risk_score,
            rr_checked=risk.rr_checked,
            hard_block=hard_block,
            soft_penalty_codes=soft_codes,
            activation_state=activation.state.value,
            rvol_band=activation.rvol_band,
            conviction_grade=conviction.grade if conviction is not None else None,
            strategy_id=strategy_id,
            structure_lo=structure_lo,
            atr_at_entry=atr_at_entry,
            target_at_entry=target_at_entry,
            orb_low=orb_low,
            orb_high=orb_high,
            regime_state=regime_state,
        )
        log.info("entry_decision", extra=decision.to_dict())
        return decision
