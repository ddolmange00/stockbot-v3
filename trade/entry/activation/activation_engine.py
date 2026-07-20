"""ActivationEngine -- promotes a watch candidate to ACTIVATED when its required conditions pass.

Scope (Q2 decision: state machine + condition interface): this module owns the state transition
and the orchestration of pluggable conditions.  The 8 non-RVOL conditions are injected as
ActivationCondition objects (real implementations land later, with thresholds from the Quant
Researcher); rvol_confirm is wired here to the RvolBandClassifier because it is tri-band.

rvol_confirm resolution:
    CONFIRMED  -> PASS
    WEAK       -> FAIL
    SOFT_ZONE  -> PASS only if this candidate_type's corroboration condition also PASSes;
                  otherwise FAIL.  The corroboration condition is chosen per candidate_type
                  (대표님 decision) and supplied via `corroboration_map`.  When no corroboration
                  is configured for a type, a SOFT_ZONE RVOL cannot self-confirm -> FAIL
                  (conservative: filter junk first, never inflate a borderline signal).

State decision: ACTIVATED iff every condition in activation_required is PASS; any FAIL or NA
keeps the candidate in ACTIVATION_PENDING.
"""
from __future__ import annotations

from collections.abc import Callable, Mapping

from trade.entry.activation.models import (
    ActivationCondition,
    ActivationContext,
    ActivationResult,
    ActivationState,
    ConditionOutcome,
)
from trade.entry.activation.rvol_band import RvolBand, RvolBandClassifier
from trade.shared.utils.logging import get_logger
from trade.shared.utils.time_utils import market_trading_date

log = get_logger(__name__)

_RVOL_CONFIRM = "rvol_confirm"


class ActivationEngine:
    def __init__(
        self,
        rvol_classifier: RvolBandClassifier,
        conditions: Mapping[str, ActivationCondition],
        corroboration_map: Mapping[str, str],
        trading_date_fn: Callable[[], str] | None = None,
    ) -> None:
        """
        Args:
            rvol_classifier: drives the rvol_confirm tri-band.
            conditions: name -> ActivationCondition for the 8 non-RVOL conditions.
            corroboration_map: candidate_type -> condition name used to confirm a SOFT_ZONE RVOL.
            trading_date_fn: KR 거래일(YYYY-MM-DD) 공급자 — RVOL 관측 표본 기록의 날짜 파티션 키.
                기본 = market_trading_date("KR"). 테스트는 고정 날짜를 주입한다.

        Every condition in ``activation_required`` HARD-blocks: any FAIL/NA keeps the candidate
        PENDING (strict gating). The old paper-only ``soft_conditions`` mechanism existed solely to
        soften the regime gate; that gate was removed (2026-06-15 섀도우 기본거래 전환), so there is
        nothing left to soften. ``ActivationResult.soft_unmet`` is retained as always-() for
        serialization back-compat.
        """
        self._rvol = rvol_classifier
        self._conditions = dict(conditions)
        self._corroboration = dict(corroboration_map)
        self._trading_date_fn = trading_date_fn or (lambda: market_trading_date("KR"))
        # RVOL 관측 표본의 (거래일, 종목) 중복 기록 방지. 하루치만 보유하고 날짜가 바뀌면 비운다
        # (무한 증가 방지). 재시작하면 그날 첫 평가에서 종목당 1건이 다시 기록될 수 있는데,
        # 소수 중복은 백분위에 실질 영향이 없어 디스크 dedup 상태를 따로 두지 않는다.
        self._recorded_date: str | None = None
        self._recorded_symbols: set[str] = set()

    def evaluate(self, ctx: ActivationContext) -> ActivationResult:
        outcomes: dict[str, ConditionOutcome] = {}
        rvol_band: str | None = None

        for name in ctx.activation_required:
            if name == _RVOL_CONFIRM:
                outcome, rvol_band = self._eval_rvol_confirm(ctx)
                outcomes[name] = outcome
            else:
                outcomes[name] = self._eval_plain(name, ctx)

        # Every required condition hard-blocks: any non-PASS keeps the candidate PENDING.
        unmet = tuple(
            name for name in ctx.activation_required
            if outcomes[name] is not ConditionOutcome.PASS
        )
        state = (
            ActivationState.ACTIVATED if not unmet
            else ActivationState.ACTIVATION_PENDING
        )

        log.info(
            "activation_evaluated",
            extra={
                "symbol": ctx.symbol,
                "candidate_type": ctx.candidate_type,
                "state": state.value,
                "unmet": list(unmet),
                "rvol_band": rvol_band,
            },
        )
        return ActivationResult(
            state=state,
            outcomes=outcomes,
            unmet=unmet,
            rvol_band=rvol_band,
        )

    # ------------------------------------------------------------------ #
    # condition resolution
    # ------------------------------------------------------------------ #

    def _eval_plain(self, name: str, ctx: ActivationContext) -> ConditionOutcome:
        cond = self._conditions.get(name)
        if cond is None:
            log.error(
                "activation_condition_not_wired",
                extra={"condition": name, "symbol": ctx.symbol, "outcome": "NA"},
            )
            return ConditionOutcome.NA
        return cond.evaluate(ctx)

    def _record_rvol_observation(self, ctx: ActivationContext) -> None:
        """이 후보의 RVOL 관측을 롤링 표본에 1회 적재(적응형 임계의 **유일한 공급원**).

        2026-07-21 실사 사고: 저장소 전체에서 ``RvolBandClassifier.record()`` 호출부가 0건이라
        ``rvol_band_log.jsonl`` 이 영원히 비었고, 분류기가 항상 cold start → **고정 fallback 임계
        (high 1.5 / low 1.2)** 로만 동작했다(2026-07-20 하루에만 cold_start 9,830회). p65/p45 적응형
        설계가 배선 누락으로 죽어 있었던 것 — 코스닥 일평균 거래대금이 반토막 난 국면에서 고정
        임계는 활발한 종목까지 WEAK 로 떨어뜨려 진입을 구조적으로 막는다(원칙: 고정 임계 금지).

        표본 단위 = **(거래일, 종목) 1건**. 매 관찰 패스마다 적재하면 자주 폴링된 종목이 분포를
        지배해 백분위가 왜곡되므로(어제 4,904 평가 = 36종목의 반복), 단면 분포가 되도록 dedup 한다.
        fail-soft: 기록 실패가 진입 판단을 죽이지 않는다(적재는 학습용이지 판단 입력이 아니다).
        """
        try:
            date = self._trading_date_fn()
            if date != self._recorded_date:
                self._recorded_date = date
                self._recorded_symbols = set()
            if ctx.symbol in self._recorded_symbols:
                return
            self._recorded_symbols.add(ctx.symbol)
            self._rvol.record(ctx.raw_rvol, ctx.candidate_type, ctx.symbol, date)
        except Exception as exc:
            log.warning("rvol_band_record_failed", extra={"error": repr(exc)[:120]})

    def _eval_rvol_confirm(
        self, ctx: ActivationContext
    ) -> tuple[ConditionOutcome, str]:
        self._record_rvol_observation(ctx)
        result = self._rvol.classify(ctx.raw_rvol, ctx.candidate_type)
        band = result.band

        if band is RvolBand.CONFIRMED:
            return ConditionOutcome.PASS, band.value
        if band is RvolBand.WEAK:
            return ConditionOutcome.FAIL, band.value

        # SOFT_ZONE -> needs the candidate_type's corroboration condition.
        corr_name = self._corroboration.get(ctx.candidate_type)
        if corr_name is None:
            log.info(
                "activation_rvol_soft_zone_no_corroboration",
                extra={
                    "symbol": ctx.symbol,
                    "candidate_type": ctx.candidate_type,
                    "outcome": "FAIL",
                },
            )
            return ConditionOutcome.FAIL, band.value

        corr_outcome = self._eval_plain(corr_name, ctx)
        confirmed = corr_outcome is ConditionOutcome.PASS
        log.info(
            "activation_rvol_soft_zone_corroboration",
            extra={
                "symbol": ctx.symbol,
                "candidate_type": ctx.candidate_type,
                "corroboration_condition": corr_name,
                "corroboration_outcome": corr_outcome.value,
                "rvol_confirm": "PASS" if confirmed else "FAIL",
            },
        )
        return (ConditionOutcome.PASS if confirmed else ConditionOutcome.FAIL), band.value
