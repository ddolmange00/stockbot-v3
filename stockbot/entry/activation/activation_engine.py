"""ActivationEngine -- promotes a watch candidate to ACTIVATED when its required conditions pass.

Scope (Q2 decision: state machine + condition interface): this module owns the state transition
and the orchestration of pluggable conditions.  The 8 non-RVOL conditions are injected as
ActivationCondition objects (real implementations land later, with thresholds from the Quant
Researcher); rvol_confirm is wired here to the RvolBandClassifier because it is tri-band.

rvol_confirm resolution:
    CONFIRMED  -> PASS
    WEAK       -> FAIL
    UNKNOWN    -> NA (DK-18 S3).  A missing/undefined RVOL is "not measured", not "measured
                  and weak".  NA already means "couldn't check" and, like every non-PASS,
                  keeps the candidate PENDING -- the gate is unchanged, only the LABEL is
                  honest now (WEAK previously claimed a measurement that never happened).
    SOFT_ZONE  -> PASS only if this candidate_type's corroboration condition also PASSes;
                  otherwise FAIL.  The corroboration condition is chosen per candidate_type
                  (대표님 decision) and supplied via `corroboration_map`.  When no corroboration
                  is configured for a type, a SOFT_ZONE RVOL cannot self-confirm -> FAIL
                  (conservative: filter junk first, never inflate a borderline signal).

State decision: ACTIVATED iff every condition in activation_required is PASS; any FAIL or NA
keeps the candidate in ACTIVATION_PENDING.

DK-18 S3 -- why UNKNOWN is labelled honestly but still blocks (measured decision)
-------------------------------------------------------------------------------
S3 asked whether an unmeasurable RVOL should stop hard-blocking ("결손은 미확인이지 약함이
아니다").  The label was indeed wrong and is fixed: an unmeasurable reading is UNKNOWN/NA, not
WEAK/FAIL.  Making it NON-blocking was measured and rejected:

* Benefit ~0.  Entries are session-gated, and inside the regular session RVOL is present:
  2026-09-03 runner log = 26 of 11,484 in-session classify calls missing (0.23%).  The 40.9%
  overall zero-rate is entirely the pre-open window (100% at 07:xx KST, 90% at 08:xx, ~0%
  from 09:xx), where no entry can be submitted anyway.
* Cost 1 -- poll prioritisation collapses.  ``observe_scheduler.classify_tier`` returns HOT
  whenever ``activated`` is True, so a non-blocking UNKNOWN would make EVERY pre-open
  candidate HOT and flatten the adaptive polling budget.
* Cost 2 -- the live order path's structural-0 guarantee
  (``test_order_loop_entry.test_null_indicator_feed_submits_no_order``) would stop resting on
  the activation gate and start resting incidentally on the risk sizer rejecting a 0 ATR.

So the gate is unchanged and the honesty + measurement land instead: the band is UNKNOWN, the
outcome is NA ("couldn't check") rather than FAIL ("checked and short"), and every occurrence
emits ``activation_rvol_unavailable`` with the symbol and raw reading.  If that ledger later
shows a material in-session rate, flipping the policy is a one-line change here (add the name
to a soft set excluded from ``unmet``) -- decided on data, not on this session's guess.
"""
from __future__ import annotations

from collections.abc import Callable, Mapping

from stockbot.entry.activation.models import (
    ActivationCondition,
    ActivationContext,
    ActivationResult,
    ActivationState,
    ConditionOutcome,
)
from stockbot.entry.activation.rvol_band import (
    UNCLASSIFIED_TYPE,
    RvolBand,
    RvolBandClassifier,
    normalize_candidate_type,
)
from stockbot.shared.utils.logging import get_logger
from stockbot.shared.utils.time_utils import market_trading_date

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
        serialization back-compat. DK-18 S3 은 rvol_confirm 의 **라벨**만 정직화했고(WEAK→UNKNOWN·
        FAIL→NA) 차단 정책은 바꾸지 않았다 — 근거는 모듈 docstring.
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
        # DK-18 S3: UNKNOWN 은 NA 로 여기 포함된다 — 라벨만 정직해졌고 게이트는 불변(모듈 docstring).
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
            # DK-18 S3: dedup 소진은 **실제로 적재된 뒤에만**. 구 코드는 호출 전에 심볼을 소진해서,
            # 그날 첫 평가가 개장 전(rvol 0 = 측정 불가)이면 그 종목은 하루 내내 표본이 0건이 됐다.
            # 2026-09-03 표본 157건 중 125건(79.6%)이 그 07:39 스냅샷의 0 이었다. 이제 "그날 첫
            # **실측**" 이 적재되고 그 뒤로만 dedup 이 걸린다((거래일,심볼) 단면 성질은 그대로).
            if self._rvol.record(ctx.raw_rvol, ctx.candidate_type, ctx.symbol, date):
                self._recorded_symbols.add(ctx.symbol)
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
        if band is RvolBand.UNKNOWN:
            # DK-18 S3: 측정 불가 = UNAVAILABLE. NA('확인 못함')로 정직 표기한다 — FAIL('확인했고
            # 미달')은 하지 않은 측정을 했다고 주장하는 것이다. 차단 여부는 불변(NA 도 PENDING).
            # 이 로그가 정책 재론의 측정 단위다: 정규장 구간 건수가 유의미해지면 비차단 전환 검토
            # (2026-09-03 실측 = 11,484 중 26건 = 0.23%).
            log.info(
                "activation_rvol_unavailable",
                extra={
                    "symbol": ctx.symbol,
                    "candidate_type": ctx.candidate_type,
                    "raw_rvol": ctx.raw_rvol,
                    "outcome": "NA_SOFT",
                },
            )
            return ConditionOutcome.NA, band.value
        if band is RvolBand.WEAK:
            return ConditionOutcome.FAIL, band.value

        # SOFT_ZONE -> needs the candidate_type's corroboration condition.
        # DK-18 S3: 빈 candidate_type 은 여기서 명시 라벨로 정규화된다. UNCLASSIFIED 에는
        # corroboration 이 정의되지 않으므로 결과는 FAIL 이고 그것이 **의도된 정책**이다 —
        # SOFT_ZONE 은 '측정했고 중간대'라는 뜻이라(UNKNOWN 과 다르다) 보강 근거 없이 자기
        # 확증시키지 않는다. 이 경로는 2026-09-03 러너 로그에서 실발생 0건이다(잠재 결함).
        corr_name = self._corroboration.get(normalize_candidate_type(ctx.candidate_type))
        if corr_name is None:
            log.info(
                "activation_rvol_soft_zone_no_corroboration",
                extra={
                    "symbol": ctx.symbol,
                    "candidate_type": normalize_candidate_type(ctx.candidate_type),
                    "unclassified": normalize_candidate_type(ctx.candidate_type)
                    == UNCLASSIFIED_TYPE,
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
