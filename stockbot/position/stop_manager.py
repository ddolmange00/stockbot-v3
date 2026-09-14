"""Stop-loss management -- the single home of the raise-only invariant.

Architecture rule (architecture.md "포지션 관리 원칙" #1-3): a long stop may only be
RAISED, never lowered. Loss-avoidance stop widening is categorically banned. Every stop
change in the position layer routes through `raise_only` so the invariant is enforced in
exactly one place and is trivially auditable.

`trail_stop` computes the runner trailing stop (high_water - trail_r * R) and then clamps
it through `raise_only`, so a falling high-water can never drag the stop down.

`arm_breakeven_stop` closes a pre-TP1 leak: in INITIAL_RISK the stop never moves (breakeven is
raised only AT TP1), so a position that ran to nearly +1R and gave it all back keeps its stop at
entry-R and can become a full -1R loss. Once the max favorable excursion reaches `arm_r`, it raises
the stop toward breakeven -- still raise-only clamped, and only while the lock level is still BELOW
the current mark (DK-18 S1-3: a protective stop placed at or above the mark is not a "breakeven
lock", it is a forced exit at a price worse than that level, booked under the BREAKEVEN label).
"""
from __future__ import annotations

import math


def raise_only(current_stop: float, candidate_stop: float) -> float:
    """Return the new stop, never below the current one. The whole safety rule in one line."""
    return max(current_stop, candidate_stop)


def breakeven_stop(current_stop: float, entry_price: float) -> float:
    """Move the stop to breakeven (entry) at TP1 -- but only if that raises it."""
    return raise_only(current_stop, entry_price)


def trail_stop(
    current_stop: float,
    high_water: float,
    per_share_risk: float,
    trail_r: float,
    *,
    atr_entry: float | None = None,
    chandelier_mult: float | None = None,
    structure_lo: float | None = None,
    structure_buffer_atr_mult: float | None = None,
    structure_mark_price: float | None = None,
) -> float:
    """Runner trailing stop: ``trail_r`` R below the high-water mark, raise-only clamped.

    M-2 (flow/13 S0D §4 M-2 · research/03 E2 §5-2): an optional Chandelier-approx term is
    max-combined with the fixed-R trail. Chandelier Exit (StockCharts 22/3x standard) trails the
    stop ``chandelier_mult x ATR(entry)`` below the high-water mark. Because the returned stop is
    ``max(fixed-R candidate, chandelier candidate)`` and then raise-only clamped, the chandelier
    term can only ever move the stop the SAME or TIGHTER -- never looser than the fixed-R trail.
    monotone-up is preserved automatically (the ``raise_only`` clamp; research E2 §5-2 flags that
    Chandelier lacks an explicit raise-only rule, so V3 enforces it in code).

    ``atr_entry`` = the entry-time daily ATR, frozen at entry (deterministic · look-ahead-safe).
    When ``atr_entry`` is None (older positions, or a live build that does not stamp it) OR
    ``chandelier_mult`` is None (env unset), the chandelier term is not evaluated and this is
    byte-identical to the pure fixed-R trail. A non-finite/<=0 atr_entry is treated as absent
    (no-op) rather than raising: the caller may pass a corrupt-feed value, and a runner trail must
    never fail loud on a bad ATR — the fixed-R trail still protects.

    M-L3 (current contract: flow_V2/manage/plan.md): an optional confirmed-higher-low STRUCTURE term is
    max-combined too. ``structure_lo`` = a confirmed swing low (the caller passes
    ``ManageContext.live_swing_low``, the completed intraday swing low — uncapped, so it can sit
    ABOVE entry in a runner, unlike ``Position.structure_lo``/rescenario output which are
    architecturally clamped below entry and therefore inert here). The structure candidate is
    ``structure_lo - structure_buffer_atr_mult * atr_entry`` (a small ATR-scaled buffer below the
    swing low). Because it is max-combined and raise-only clamped, it can only ever move the stop
    the SAME or TIGHTER — a lower swing low on a pullback yields a candidate below current_stop
    and is discarded, so "confirmed HIGHER-low" is enforced structurally by ``raise_only``. When
    ``structure_lo`` is None (source unwired) OR ``atr_entry`` is None (no ATR → the ATR-scaled
    buffer is undefined) OR ``structure_buffer_atr_mult`` is None, the term is not evaluated and
    this is byte-identical to the fixed-R (+chandelier) trail. Non-finite/<=0 structure_lo or a
    non-finite/<0 buffer mult are treated as absent (no-op) — a runner trail never fails loud.

    ``structure_mark_price`` (DK-18 S1 후속): the current tick mark. When provided, the structure term
    is only evaluated for a swing low STRICTLY BELOW it (``structure_trail_lo`` — US parity). Callers
    that know the mark MUST pass it; the production caller (``PositionManager`` RUNNER branch) also
    pre-filters with the same helper and records the refusal reason, so this parameter is
    defense-in-depth. When it is None the caller has no mark (pure stop-geometry probes/tests) and the
    structure term keeps its geometry-only behaviour.

    [백테스트 이견 정직 표기 — research E2 §5-2]: 한 출처는 Chandelier/MA 트레일의 return-to-risk 가
    낮다고, 다른 출처는 ATR 트레일이 고정 트레일 대비 profit factor 26-48% 우수라 보고 → 단일 트레일
    맹신 금지·prior 값으로 두고 shadow 로 측정(prior-first). structure_buffer_atr_mult 0.3 도 동일 prior.
    """
    candidate = high_water - trail_r * per_share_risk
    _atr_ok = atr_entry is not None and math.isfinite(atr_entry) and atr_entry > 0
    if (
        chandelier_mult is not None
        and _atr_ok
        and math.isfinite(chandelier_mult)
        and chandelier_mult > 0
    ):
        chandelier = high_water - chandelier_mult * atr_entry
        candidate = max(candidate, chandelier)
    if structure_mark_price is not None:
        structure_lo = structure_trail_lo(structure_lo, mark_price=structure_mark_price)
    if (
        structure_lo is not None
        and math.isfinite(structure_lo)
        and structure_lo > 0
        and _atr_ok
        and structure_buffer_atr_mult is not None
        and math.isfinite(structure_buffer_atr_mult)
        and structure_buffer_atr_mult >= 0
    ):
        structure_candidate = structure_lo - structure_buffer_atr_mult * atr_entry
        candidate = max(candidate, structure_candidate)
    return raise_only(current_stop, candidate)


def structure_trail_lo(swing_low: float | None, *, mark_price: float | None) -> float | None:
    """The confirmed swing low a structure trail may consume, or None when it may not (DK-18 S1 후속).

    Single source of truth for one rule: a stop must never be placed ABOVE the market. ``structure_lo``
    (``ManageContext.live_swing_low``) is uncapped, so a swing low that sits at/above the current mark
    yields a structure candidate that can exceed the mark; arming it does not protect anything -- it
    guarantees an exit on the next tick at a price WORSE than the level (the same geometry the
    breakeven ``mark_price`` guard closes, and the guard the US twin already applies at ingestion:
    ``us_shadow_book`` only promotes ``live_swing_low`` when ``0 < live_swing_low < last``).

    Returns the swing low only when it is finite, > 0 and STRICTLY below a finite, > 0 mark. Anything
    else -> None (term not evaluated = byte-identical to the fixed-R/chandelier trail). Refusing is
    never a stop lowering: the caller max-combines and raise-only clamps, so dropping a term can only
    keep the stop where it is.
    """
    if swing_low is None or not math.isfinite(swing_low) or swing_low <= 0:
        return None
    if mark_price is None or not math.isfinite(mark_price) or mark_price <= 0:
        return None  # 마크를 모르면 소비하지 않는다(fail-closed — 무성 우회 금지)
    return swing_low if swing_low < mark_price else None


def breakeven_lock_level(entry_price: float, per_share_risk: float, lock_r: float) -> float:
    """The stop level a breakeven arm locks in (``entry + lock_r * R``).

    Single source of truth for that level: `arm_breakeven_stop` builds its candidate with it and
    callers reuse it for their decision trace, so a traced level can never drift from the armed one.
    Pure arithmetic -- input validation lives in `arm_breakeven_stop`.
    """
    return entry_price + lock_r * per_share_risk


def arm_breakeven_stop(
    current_stop: float,
    entry_price: float,
    per_share_risk: float,
    mfe_r: float | None,
    arm_r: float,
    lock_r: float = 0.0,
    *,
    mark_price: float,
) -> float:
    """Pre-TP1 giveback protection: once the max favorable excursion reaches ``arm_r`` (in R), raise
    the stop to ``entry + lock_r*R`` (lock_r=0 -> breakeven), raise-only clamped. Closes the
    INITIAL_RISK leak where a position that ran to nearly +1R can give it all back to a -1R loss with
    the stop still at entry-R (position_manager raises the stop only AT TP1). Pure stop geometry; the
    caller wires it into the manage chain (BEFORE TP1, after the protective check) and emits
    TRAIL(reason=breakeven_armed) when it raises. See flow/09_position_management/plan.md §R2-c.

    ``mark_price`` (DK-18 S1-3, required keyword -- no silent bypass): the current tick mark. The arm
    is DEFERRED (``current_stop`` returned unchanged) whenever the lock level is not strictly below
    that mark. Rationale: a ladder's second fill lowers the average entry, which shrinks R, which can
    push MFE_R past ``arm_r`` while the lock level (entry + lock_r*R) still sits ABOVE the market.
    Arming there does not protect breakeven -- it guarantees an exit on the next tick at a price
    WORSE than the lock level, booked as BREAKEVEN (the deterministic churn that burned US PAA on
    2026-09-02). Deferring costs nothing: the plan stop keeps protecting the position and the arm
    fires on any later tick whose mark clears the lock level. The raise-only invariant is untouched
    -- deferring never lowers a stop, it only postpones a raise.

    Contract: ``arm_r``/``lock_r`` (config) AND ``entry_price``/``per_share_risk``/``mark_price``
    (geometry) are validated UNCONDITIONALLY -- a misconfiguration or a corrupt R/entry/mark fails
    loud on any call, not only on ticks that carry MFE. ``mfe_r`` (data) is the current-tick-inclusive high-water excursion
    (>= 0; None when unavailable): a None mfe_r is a NO-OP (never raise a stop on absent data); a
    negative/non-finite mfe_r fails loud. lock_r is bounded to [0, arm_r]: < 0 would lock in a loss,
    > arm_r would place the stop above the excursion that armed it.
    """
    # Config first, unconditionally -- bad arm_r/lock_r must raise even when there is no MFE this tick.
    if type(arm_r) is bool or not isinstance(arm_r, (int, float)) or not math.isfinite(arm_r) or arm_r <= 0:
        raise ValueError(f"arm_r must be a finite number > 0, got {arm_r!r}")
    if type(lock_r) is bool or not isinstance(lock_r, (int, float)) or not math.isfinite(lock_r) \
            or lock_r < 0 or lock_r > arm_r:
        raise ValueError(f"lock_r must be a finite number in [0, arm_r={arm_r}], got {lock_r!r}")

    # Geometry (entry_price/per_share_risk) scales the armed stop -> validate it unconditionally too.
    # This function advertises fail-loud, so it guards EVERY stop-scaling input, not only the tunables:
    # a corrupt entry/R (a caller bypassing the validated Position boundary) must raise, never silently
    # no-op (raise_only(max(stop, NaN)) == stop) or arm a +inf / loss-locking (negative-R) stop.
    if type(entry_price) is bool or not isinstance(entry_price, (int, float)) or not math.isfinite(entry_price):
        raise ValueError(f"entry_price must be a finite number, got {entry_price!r}")
    if type(per_share_risk) is bool or not isinstance(per_share_risk, (int, float)) \
            or not math.isfinite(per_share_risk) or per_share_risk <= 0:
        raise ValueError(f"per_share_risk must be a finite number > 0, got {per_share_risk!r}")
    # mark_price gates WHERE an armed stop may be placed -> same fail-loud class as the geometry
    # above. A non-finite/<=0 mark must never silently disable the guard (that would restore the
    # exact defect this parameter closes).
    if type(mark_price) is bool or not isinstance(mark_price, (int, float)) or (
        not math.isfinite(mark_price) or mark_price <= 0
    ):
        raise ValueError(f"mark_price must be a finite number > 0, got {mark_price!r}")

    # Data: absent excursion -> no-op (never arm on missing data); present-but-invalid -> fail loud.
    if mfe_r is None:
        return current_stop
    if type(mfe_r) is bool or not isinstance(mfe_r, (int, float)) or not math.isfinite(mfe_r) or mfe_r < 0:
        raise ValueError(f"mfe_r must be a finite number >= 0 or None, got {mfe_r!r}")

    if mfe_r < arm_r:
        return current_stop  # excursion has not reached the arming threshold yet
    candidate = breakeven_lock_level(entry_price, per_share_risk, lock_r)
    if candidate >= mark_price:
        return current_stop  # lock level not below the mark -> defer this tick (see docstring)
    return raise_only(current_stop, candidate)


def pyramid_new_stop(
    new_avg: float, total_1r_krw: float, new_qty: int, current_stop: float
) -> float:
    """M-4 피라미딩 총-1R 고정 스탑(research/03 E3 §2-2 검증식). 추가 leg 체결 후 전체 포지션 스탑을
    ``new_avg - total_1R/new_qty`` 로 올려 총 손실 ≤ 최초 1R 을 유지한다. raise_only 로 클램프하므로
    스탑은 절대 내려가지 않는다(현 스탑이 이미 더 높으면 총리스크는 1R 보다 더 작아짐 = 여전히 안전).

    검증식(호출부 테스트로 고정): new_qty x (new_avg - 반환값) <= total_1R (항상 성립).
      - current_stop <= new_avg - total_1R/new_qty  → 반환 = new_avg - total_1R/new_qty → 총리스크 == 1R
      - current_stop >  new_avg - total_1R/new_qty  → 반환 = current_stop → 총리스크 < 1R (더 타이트)

    순수 스탑 기하(feed/IO 0). 호출부가 new_avg > current_stop(psr>0)·new_qty>=1·total_1r>0 을 보장.
    """
    candidate = new_avg - total_1r_krw / new_qty
    return raise_only(current_stop, candidate)
