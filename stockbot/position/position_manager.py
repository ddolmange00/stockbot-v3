"""PositionManager -- maps (Position snapshot + one price tick) to a ManageResult.

Pure, deterministic decider (same contract as EntryDecider): no mutation, no broker, no
feed. The loop applies the result -- sells exit_qty via PaperBroker.fill_exit, then rebuilds
the next Position from the new_* fields -- so every transition is unit-testable in isolation.

Declarative priority lattice (M-L1 · current contract: flow_V2/manage/plan.md — the if-chain below is an
ORDERED realization of this table; a first-return chain implements strict class precedence, with
mutually-exclusive guards keeping same-class branches non-competing). Tie-break within a tick =
the higher class wins:

  P0 청산안전 (protective stop hit)          — always first on a live tick
  P1 무효화/이익보호 EXIT (giveback · reverse_signal · time-stop) — a due exit preempts any tighten
  P2 PARTIAL   (TP1 · TP2 · risk-cut)
  P3 TIGHTEN   (구조 트레일 raise · arm breakeven · RUNNER trail — stop-raise only, no SELL)
  P4 HOLD
  P5 ADD       (pyramiding — lowest; a stop/giveback/TP/trail always preempts it)

★M-L1 (2026-07-17): structure_lo raise (a P3 TIGHTEN) was inverted ABOVE giveback/reverse_signal
(P1 EXIT) — on a tick where both a profit-protect exit and a stop-tighten were due, the tighten
selfishly preempted the exit (§3-J latent inversion). Fixed by moving it below the two EXIT
branches (only intended behavior change; every other branch stays byte-identical because same-class
neighbors are separated by mutually-exclusive guards — e.g. arm/structure both require price<tp1 so
neither competes with TP1's price>=tp1).

Branch precedence (architecture rule H -- enumerate before computing). R = per_share_risk:

  1. state == EXITED                         -> HOLD (idempotent no-op)
  2. not data_ok OR non-finite price         -> HOLD, state unchanged (never act on a bad price)
  3. last_price <= current_stop              -> FULL_EXIT (P0 protective; highest live priority)
  3.4 MFE>=giveback_arm_r & 반납률>=giveback_frac -> FULL_EXIT giveback (P1 M-3 이익보호; 상태 무관)
  3.42 EXIT lean & structure_broken & 패자 & 다축 -> FULL_EXIT reverse_signal (P1 #6)
  3.43 INITIAL_RISK & price<tp1 & MFE>=structure_arm_r & 확정 스윙저(마크 아래) raises -> TRAIL structure_lo_raise (P3 M-U8; ★M-L1 이동·★W2-1 소스/arm)
  3.45 risk_cut_enabled & INITIAL_RISK & !done & price<entry & 침투>=trigger_frac -> PARTIAL_EXIT risk-cut (P2 M-9; 기본 off)
  3.5 INITIAL_RISK & price < tp1 & MFE>=arm_r-> TRAIL (P3 arm breakeven, pre-TP1 giveback guard, R2-c)
  4. INITIAL_RISK & price >= entry+tp1_r*R   -> PARTIAL_EXIT tp1 + raise stop to breakeven (P2)
  5. TP1_LOCKED  & price >= entry+tp2_r*R    -> PARTIAL_EXIT tp2 + begin trailing -> RUNNER (P2)
  6. RUNNER & trail raises the stop          -> TRAIL (P3 M-2 fixed-R max-결합 Chandelier + M-L3 구조 higher-low)
  6.5 new-high tick & MFE>=pyramid_arm_r & count<max -> ADD (P5 M-4 pyramiding, total-1R fixed stop)
  7. otherwise                               -> HOLD (P4), or (bars_held wired & dead money) FULL_EXIT time_stop (P1 M-7)

W5-I1 (caller-side anticipatory precedence): the live loop (order_loop `_manage_position` +
anticipatory fallback) runs the anticipatory structure-break exit ONLY when this decider returned
a non-exit (`exit_sub is None`). So any manage() EXIT here — giveback, reverse_signal, time_stop —
preempts the anticipatory stop; the anticipatory path is reachable only on the low-conviction
(n_axes<2 / NullFeed) route where reverse_signal cannot fire. This is intended precedence
(documented, not code-changed).

Pyramiding (6.5, add-to-WINNER) sits AFTER the trail and BEFORE the lowest-precedence HOLD/time-stop:
a stop/giveback/TP/trail always preempts it (never add while an exit is due). It PROPOSES a BUY add
(add_qty>0) only on a new-high tick with MFE>=arm (BE reachable) and count<max, raising the whole
position's stop so total risk stays <= the original 1R. The decider only proposes; the shadow
lifecycle executes the add leg (live is an explicit no-op). pyramid_max_adds==0 disables it entirely.

One ladder step per tick: a gap that clears both TP1 and TP2 takes TP1 now and TP2 on the
next tick. The stop check runs before the TP ladder so a tick that is both below the stop
and above a target always protects first (a single tick cannot be both, but precedence is
explicit). Giveback (3.4) protects realized profit: once MFE reached giveback_arm_r R, a
retracement past giveback_frac of the peak excursion FULL-EXITs -- it sits below the protective
stop (a stop hit is still first) but above the TP ladder so a giving-back winner is not left to
sag into the TP levels. Time-stop (7, the LOWEST precedence) only fires when nothing else did and
the caller wired bars_held (dead money: lingered past the stall horizon with sub-threshold MFE).
A scale-out fraction that floors to 0 shares degrades to HOLD -- never a sub-1 order. Scaling IN
(불타기/pyramiding) is add-to-WINNER only (branch 6.5): proposed on a new-high tick with the total-1R
fixed-stop math, executed by the shadow lifecycle (live is a no-op).
"""
from __future__ import annotations

import math
from collections.abc import Mapping
from dataclasses import replace
from typing import Any

from stockbot.position.conviction_modulate import (
    modulate_levers,
    structure_lo_raise_candidate,
)
from stockbot.position.dynamic_manage import (
    modulate_tp_ladder,
    should_reverse_signal_exit,
)
from stockbot.position.exit_forecast import (
    ExitForecastParams,
    ForecastLean,
    compute_exit_forecast,
)
from stockbot.position.models import (
    ManageAlternative,
    ManageContext,
    ManageParams,
    ManageResult,
    Position,
    PositionAction,
    PositionState,
)
from stockbot.position.rescenario import (
    ReScenarioAction,
    decide_rescenario,
    select_rescenario_snapshot,
)
from stockbot.position.stop_manager import (
    arm_breakeven_stop,
    breakeven_lock_level,
    breakeven_stop,
    pyramid_new_stop,
    structure_trail_lo,
    trail_stop,
)
from stockbot.position.strategy_remap import decide_pattern_strategy_remap
from stockbot.position.take_profit_manager import scale_out_qty, tp1_target_price, tp_target
from stockbot.position.time_stop import (
    TimeStopAction,
    TimeStopContext,
    TimeStopParams,
    compute_time_stop,
)
from stockbot.position.trail_defer import should_defer_trail_raise
from stockbot.shared.utils.logging import get_logger
from stockbot.shared.utils.time_utils import utc_now_iso

# 모듈-객체 참조(호출 시점 attribute 접근) — strategy_spec 레지스트리가 ManageParams(engine.position.models)를
# 런타임 구성(S04 manage 오버라이드·2026-07-05)하므로 from-import 는 import 순서에 따라 순환 ImportError.
from stockbot.strategies import strategy_spec as _strategy_spec

log = get_logger(__name__)


class PositionManager:
    def __init__(self, params: ManageParams | None = None) -> None:
        from stockbot.shared.legacy_retirement import require_legacy_authority
        require_legacy_authority()
        self._p = params or ManageParams()
        #: 보유 상한 분기가 캘린더 미상으로 못 돈 포지션 키(경고 1회 억제 — 상태가 풀리면 제거).
        self._holding_limit_unknown: set[str] = set()

    def _params_for(self, position: Position) -> ManageParams:
        """P4(flow/13 S00): 전략별 관리 오버라이드 — ``position.strategy_id`` → StrategySpec.manage.
        라벨 부재/미등록/오버라이드 미설정 = 주입 기본(``self._p``).
        order_loop 과 shadow 가 같은 PositionManager 를 재사용하므로 양 경로 자동 파급.

        **S3-a 수리(2026-09-15)**: 구 코드는 ``spec.manage`` 를 **통째로** 반환해, 전략 spec 이 있는
        포지션에서는 러너가 env 로 조립해 주입한 ``self._p`` 가 전부 버려졌다(예 env
        ``HOLDING_LIMIT_TRADING_DAYS``·``TIME_STOP_*``·kill 관련 노브가 S04/S03s 포지션에만 침묵
        무효). 전략 행은 **일부 필드만** 선언하므로(TP/트레일 프로파일) 그 선언 필드만 덮어쓴다.

        ``StrategySpec.manage`` 는 **선언한 필드만** 담은 dict 다 — 기본값 대조로 "선언 여부"를
        추론하지 않는다. 기본값과 같은 값을 명시 선언한 전략(예 S04 ``tp1_r=1.0``)도 spec 이 이긴다.
        선언하지 않은 필드는 주입값(env 조립)을 그대로 유지한다."""
        if position.strategy_id is None:
            return self._p
        spec = _strategy_spec.resolve_strategy_id(position.strategy_id)
        if not getattr(spec, "manage", None):
            return self._p
        return replace(self._p, **dict(spec.manage))

    def manage(self, position: Position, ctx: ManageContext) -> ManageResult:
        from stockbot.shared.legacy_retirement import require_legacy_authority
        require_legacy_authority()
        p = self._params_for(position)
        r = position.per_share_risk
        entry = position.entry_price
        price = ctx.last_price
        # P-DYN / #6/#16/#17/#20: conviction 1회 계산.
        lean = ForecastLean.HOLD
        n_axes = 0
        # 슬라이스 D: 이 manage 호출이 실소비한 forecast attribution(표시 전용) — _result 가 전 분기
        # 반환에 부착한다(17개 exit 사이트 무수정). per-call 리셋이라 이전 호출 trace 누출 불가.
        # 결정 로직은 이 필드를 절대 읽지 않는다(관측 부산물 — decider 순수성은 결정 입력 기준 유지).
        self._fc_trace: dict[str, Any] | None = None
        self._decision_trace: list[ManageAlternative] = []
        need_fc = (
            p.winner_conviction_modulated
            or p.pyramid_conviction_gated
            or p.reverse_signal_enabled
            or p.dynamic_tp_enabled
        )
        if need_fc:
            _fc = compute_exit_forecast(
                position, ctx,
                ExitForecastParams(
                    add_thr=p.pyramid_conviction_add_thr,
                    # A2 catalyst prior 3노브(ManageParams 1:1 — env CATALYST_W/CAP/SEVERITY_SCALE).
                    # 이론 prior — shadow 보정(원칙 G). 기본값 = ExitForecastParams 기본과 동일(byte-불변).
                    w_catalyst=p.w_catalyst,
                    catalyst_cap=p.catalyst_cap,
                    catalyst_severity_scale=p.catalyst_severity_scale,
                    # 슬라이스 C velocity catalyst 2노브(ManageParams 1:1 — env VELOCITY_CATALYST_*).
                    velocity_catalyst_severity=p.velocity_catalyst_severity,
                    velocity_catalyst_max_age_sec=p.velocity_catalyst_max_age_sec,
                    interpretation_catalyst_max=p.interpretation_catalyst_max,
                    # 슬라이스 A sector prior 2노브(ManageParams 1:1 — env SECTOR_BIAS_W/CAP).
                    w_sector=p.w_sector,
                    sector_cap=p.sector_cap,
                ),
            )
            lean = _fc.lean
            n_axes = _fc.n_axes_present
            self._fc_trace = {
                "lean": _fc.lean.value,
                "score": round(_fc.score, 4),
                "n_axes": _fc.n_axes_present,
                "regime_bias": round(_fc.regime_bias, 4),
                "thesis_bias": round(_fc.thesis_bias, 4),
                "catalyst_bias": round(_fc.catalyst_bias, 4),
                "sector_bias": round(_fc.sector_bias, 4),
            }

        eff_trail_r = p.trail_r
        eff_ch = p.chandelier_mult
        eff_arm_r = p.arm_r
        eff_gb_frac = p.giveback_frac
        eff_stall = p.time_stop_stall_bars
        eff_tp1_r = p.tp1_r
        eff_tp1_frac = p.tp1_fraction
        eff_tp2_r = p.tp2_r
        eff_tp2_frac = p.tp2_fraction
        if p.winner_conviction_modulated:
            mod = modulate_levers(
                lean=lean,
                trail_r=p.trail_r,
                chandelier_mult=p.chandelier_mult,
                arm_r=p.arm_r,
                tp1_r=p.tp1_r,
                giveback_frac=p.giveback_frac,
                time_stop_stall_bars=p.time_stop_stall_bars,
            )
            eff_trail_r = mod.trail_r
            eff_ch = mod.chandelier_mult
            eff_arm_r = mod.arm_r
            eff_gb_frac = mod.giveback_frac
            eff_stall = mod.time_stop_stall_bars
        if p.dynamic_tp_enabled:
            tp_mod = modulate_tp_ladder(
                lean=lean,
                tp1_r=p.tp1_r,
                tp1_fraction=p.tp1_fraction,
                tp2_r=p.tp2_r,
                tp2_fraction=p.tp2_fraction,
                arm_r=eff_arm_r,
            )
            eff_tp1_r = tp_mod.tp1_r
            eff_tp1_frac = tp_mod.tp1_fraction
            eff_tp2_r = tp_mod.tp2_r
            eff_tp2_frac = tp_mod.tp2_fraction

        # T-2: effective TP1 fire price — dynamic_tp 적용 후 공유(arm 선점 금지 불변식).
        tp1_price = tp1_target_price(
            entry, r, eff_tp1_r, anchor=p.tp1_anchor, target_at_entry=position.target_at_entry,
        )

        # 1. already flat -> nothing to do
        if position.state == PositionState.EXITED:
            return self._result(
                position, PositionAction.HOLD, reason="already_exited",
                exit_qty=0, exit_price=None, new_stop=position.current_stop,
                new_qty=position.qty_open, new_high=position.high_water_price,
                new_state=PositionState.EXITED, last_price=price,
            )

        # 2. unreliable feed (flagged stale/corrupt OR a non-finite price) -> do NOT act on
        # this price. State is left UNCHANGED so management resumes on the next good tick;
        # we never persist a "danger" lifecycle state (it would be an absorbing trap).
        if not ctx.data_ok or not math.isfinite(price):
            return self._result(
                position, PositionAction.HOLD, reason="data_unreliable_hold",
                exit_qty=0, exit_price=None, new_stop=position.current_stop,
                new_qty=position.qty_open, new_high=position.high_water_price,
                new_state=position.state, last_price=price,
            )

        new_high = max(position.high_water_price, price)

        # 3. protective stop -- highest priority on a live tick
        if price <= position.current_stop:
            return self._result(
                position, PositionAction.FULL_EXIT, reason="stop_hit",
                exit_qty=position.qty_open, exit_price=position.current_stop,
                new_stop=position.current_stop, new_qty=0, new_high=new_high,
                new_state=PositionState.EXITED, last_price=price,
                reason_facts={
                    "stop": position.current_stop, "price": price,
                    "qty": position.qty_open, "initial_stop": position.initial_stop,
                },
            )
        self._reject(
            "protective_stop", PositionAction.FULL_EXIT, "price_above_stop",
            last_price=price, current_stop=position.current_stop,
        )

        # 3.4 M-3 giveback (이익보호 청산) — BETWEEN the protective stop (3) and the arm/TP ladder.
        # State-agnostic (INITIAL_RISK 포함): 최대유리이탈(MFE)이 giveback_arm_r R 이상 도달했고(=진짜로
        # 움직인 winner·arm 이 노이즈 청산을 거름) 고점 대비 반납률이 giveback_frac 을 넘으면 잔량 전량
        # FULL_EXIT. 분모(new_high - entry) > 0 가드: high_water ≤ entry(아직 진입가 위로 못 감)면 미평가.
        # new_high/entry/r 는 이미 계산된 값만 사용(새 feed/IO 0). r > 0(Position 계약). "고점 +13%→-7%
        # 반납" 재발 차단(research E4 §4). exit_price=관측가(price) — 트리거 레벨이 아니라 현재가에 청산.
        gb_denom = new_high - entry
        if gb_denom > 0:
            gb_mfe_r = gb_denom / r
            gb_frac = (new_high - price) / gb_denom
            if gb_mfe_r >= p.giveback_arm_r and gb_frac >= eff_gb_frac:
                return self._result(
                    position, PositionAction.FULL_EXIT, reason="giveback",
                    exit_qty=position.qty_open, exit_price=price,
                    new_stop=position.current_stop, new_qty=0, new_high=new_high,
                    new_state=PositionState.EXITED, last_price=price,
                    reason_facts={
                        "mfe_r": gb_mfe_r, "giveback_frac": gb_frac,
                        "arm_r": p.giveback_arm_r, "threshold": eff_gb_frac,
                        "price": price, "qty": position.qty_open, "high_water": new_high,
                    },
                )
            self._reject(
                "giveback", PositionAction.FULL_EXIT, "giveback_threshold_not_met",
                mfe_r=round(gb_mfe_r, 6), giveback_fraction=round(gb_frac, 6),
                arm_r=p.giveback_arm_r, threshold=eff_gb_frac,
            )
        else:
            self._reject(
                "giveback", PositionAction.FULL_EXIT, "no_positive_excursion",
                high_water=new_high, entry_price=entry,
            )

        # 3.42 #6 역신호 청산 — giveback 후·arm 전. EXIT lean ∧ structure 붕괴 ∧ 패자만.
        # 승자 soft-exit 금지(mfe >= thr 차단).
        mfe_r_now = (new_high - entry) / r if new_high > entry else 0.0
        structure_broken = (
            position.structure_lo is not None
            and math.isfinite(position.structure_lo)
            and price < position.structure_lo
        )
        if should_reverse_signal_exit(
            lean=lean,
            mfe_r=mfe_r_now,
            structure_broken=structure_broken,
            n_axes=n_axes,
            min_mfe_r=p.reverse_signal_min_mfe_r,
            enabled=p.reverse_signal_enabled,
        ):
            return self._result(
                position, PositionAction.FULL_EXIT, reason="reverse_signal",
                exit_qty=position.qty_open, exit_price=price,
                new_stop=position.current_stop, new_qty=0, new_high=new_high,
                new_state=PositionState.EXITED, last_price=price,
                reason_facts={
                    "mfe_r": mfe_r_now, "price": price, "qty": position.qty_open,
                    "n_axes": float(n_axes), "min_mfe_r": p.reverse_signal_min_mfe_r,
                },
            )
        self._reject(
            "reverse_signal", PositionAction.FULL_EXIT, "reverse_signal_gate_not_met",
            lean=lean.value, mfe_r=round(mfe_r_now, 6),
            structure_broken=structure_broken, n_axes=n_axes,
            enabled=p.reverse_signal_enabled,
        )

        # 3.43 M-U8 구조 트레일(raise-only) — 확정 스윙 저 위 홀드 시 stop 을 그 구조 **아래**로 상향.
        # INITIAL_RISK ∧ price < tp1 만(TP1/부분익절 선점 금지·사다리 관리 구간).
        # ★M-L1 우선순위 정정(2026-07-17 §W4): 이 TIGHTEN(SELL 없음·P3)을 giveback(3.4)·reverse_signal(3.42)
        # EXIT(P1) **뒤**로 이동. 동일 틱에 이익보호/무효화 청산과 stop 상향이 둘 다 참이면, 청산(EXIT)이
        # 선점해야 한다(우선순위 lattice P0 청산안전 > P1 EXIT > P2 PARTIAL > P3 TIGHTEN). risk_cut(3.45)·
        # arm(3.5) 과의 상대순서는 불변(전 위치도 그 앞) = 그 분기들은 byte-identical.
        #
        # ★W2-1(2026-09-05 9/4 실체결 환류) — 이 분기가 진입 직후 계획 스톱을 무력화하던 두 결함 수리:
        #   ①소스: 구 코드는 ``position.structure_lo``(진입 동결 좌표)를 구조로 썼다. 그 값은
        #     **가격이 지켜낸 구조가 아니다** — 사다리 진입에서는 우리가 사려고 걸어둔 leg 가격이고
        #     (order_loop.py:4293/3395/3436 · shadow_lifecycle.py:1828/2362/2456 = legs[-1].trigger_price),
        #     단일 진입에서도 사이저 min-floor(risk_sizer.py:305-322)가 물리면 실 스톱보다 ~1ATR 위에 뜬
        #     계획 좌표다. 그래서 진입 첫 틱에 stop 이 그 레벨 0.1% 아래로 붙어 계획 리스크가 소멸했다
        #     (9/4 189300: 계획 -1.7%·집행 -18.3% → +87초에 -0.84% · 010950: -2.4%/-5.9% → +98초에 -2.51%).
        #     구조 트레일 소스는 이제 **확정 스윙 저**(``ctx.live_swing_low`` = 완료 분봉
        #     ``compute_intraday_swing_low``)뿐이고, "마크 아래" 판정은 RUNNER 트레일(6)과 같은 SSOT
        #     (``structure_trail_lo``)를 쓴다. 소스 부재 = 후보 없음(None·분기 미발화 = 계획 스톱 유지).
        #     ``position.structure_lo``는 여기서 빠질 뿐 **선제 손절(anticipatory)·SUPPORT_LOST·종가확정
        #     이탈**의 무효화 기준으로는 그대로 살아있다 — 구조 붕괴 보호는 잃지 않는다.
        #   ②arm: MFE(고점 기준)가 ``structure_lo_raise_arm_r``(prior 0.5R·env STRUCTURE_LO_RAISE_ARM_R)
        #     에 도달하기 전에는 raise 금지. 본전 잠금(3.5 arm_breakeven)은 기존 계약 그대로다.
        # 두 수리 모두 stop 을 **덜 올리는** 방향이므로 raise-only 불변식(SL 은 올릴 수만)과 무충돌이고,
        # 손실 회피 목적의 stop 확대도 아니다(스톱을 내리는 코드는 없다).
        _structure_source = structure_trail_lo(ctx.live_swing_low, mark_price=price)
        if (
            p.structure_lo_raise_enabled
            and position.state == PositionState.INITIAL_RISK
            and price < tp1_price
            and mfe_r_now >= p.structure_lo_raise_arm_r
        ):
            slo_cand = structure_lo_raise_candidate(
                current_stop=position.current_stop,
                structure_lo=_structure_source,
                price=price,
            )
            if slo_cand is not None and slo_cand > position.current_stop:
                return self._result(
                    position, PositionAction.TRAIL, reason="structure_lo_raise",
                    exit_qty=0, exit_price=None, new_stop=slo_cand,
                    new_qty=position.qty_open, new_high=new_high,
                    new_state=position.state, last_price=price,
                    reason_facts={
                        "new_stop": slo_cand, "prev_stop": position.current_stop,
                        "swing_low": _structure_source, "mfe_r": mfe_r_now,
                        "arm_r": p.structure_lo_raise_arm_r,
                    },
                )
        self._reject(
            "structure_protection", PositionAction.TRAIL, "structure_raise_gate_not_met",
            enabled=p.structure_lo_raise_enabled, state=position.state.value,
            # 소비한 소스(확정 스윙 저·마크 아래) + 원 관측치 + 진입 동결 좌표를 함께 남긴다 —
            # "왜 안 올렸나"가 소스 부재인지 arm 미달인지 원장에서 갈린다(무성 보류 금지).
            structure_lo=_structure_source, live_swing_low=ctx.live_swing_low,
            position_structure_lo=position.structure_lo,
            mfe_r=round(mfe_r_now, 6), arm_r=p.structure_lo_raise_arm_r,
            last_price=price, tp1_price=tp1_price,
        )

        # 3.45 M-9 부분 손절(리스크 축소) — giveback(3.4)와 arm(3.5) 사이. 미실현 손실 상태(price < entry)에서
        # 가격이 entry→stop 거리(=R)의 risk_cut_trigger_frac 이상 침투했으면 잔량의 risk_cut_frac 을 1회 부분
        # 청산(stop 불변·raise-only 무접촉). research/03 E4 §1 "스탑폭 확대 시 수량 ↓ = 리스크 예산 고정"의
        # 보유 중 버전(손절선 도달 前 선제 리스크 축소). **기본 OFF**(risk_cut_enabled=False → 이 분기 무발화·
        # byte-불변). 1회 한정: position.risk_cut_done True 면 skip(집행층이 축소 leg 후 True 재구성). INITIAL_RISK
        # 한정(TP1 이후는 이미 부분익절·BE 로 리스크 축소됨). 침투량은 R 단위: (entry - price) >= trigger_frac*R.
        # branch 3(stop_hit)이 먼저라 price > current_stop 보장(INITIAL_RISK current_stop==initial_stop 이면
        # entry-price < R 이라 trigger_frac<1 도달 가능). exit_price=관측가(price·트리거 레벨 아님).
        if (
            p.risk_cut_enabled
            and position.state == PositionState.INITIAL_RISK
            and not position.risk_cut_done
            and price < entry
            and (entry - price) >= p.risk_cut_trigger_frac * r
        ):
            q = scale_out_qty(position.qty_open, p.risk_cut_frac)
            if q >= 1:
                new_qty = position.qty_open - q
                # risk_cut_frac ∈ (0,1) 이라 q < qty_open (전량 아님) → new_qty >= 1. 방어: 0 이면 EXITED.
                state = PositionState.EXITED if new_qty == 0 else PositionState.INITIAL_RISK
                return self._result(
                    position, PositionAction.PARTIAL_EXIT, reason="partial_risk_cut",
                    exit_qty=q, exit_price=price,
                    new_stop=position.current_stop, new_qty=new_qty, new_high=new_high,
                    new_state=state, last_price=price,
                    reason_facts={
                        "qty": q, "price": price, "entry": entry,
                        "penetration_r": (entry - price) / r,
                        "trigger_frac": p.risk_cut_trigger_frac,
                    },
                )
        self._reject(
            "risk_reduction", PositionAction.PARTIAL_EXIT, "risk_cut_gate_not_met",
            enabled=p.risk_cut_enabled, state=position.state.value,
            risk_cut_done=position.risk_cut_done, last_price=price, entry_price=entry,
        )

        # 3.5 R2-c arm breakeven (pre-TP1 giveback protection) — INITIAL_RISK only, BETWEEN the
        # protective check and the TP1 ladder. Once the current-tick-inclusive MFE reaches arm_r R,
        # raise the stop to entry+lock_r*R (raise-only clamped in arm_breakeven_stop). It does NOT
        # preempt TP1: only arms while price < the TP1 target (giveback-before-TP1 non-preemption,
        # flow/09 §3.5-5) so a tick that clears TP1 falls straight through to branch 4. No SELL (stop
        # raise only) → PositionAction.TRAIL / reason="breakeven_armed". mfe_r uses only values already
        # computed (new_high, entry, r) — no new feed/IO. r > 0 by Position 계약; new_high >= entry so
        # mfe_r >= 0 (arm_breakeven_stop's contract).
        # DK-18 S1-3: mark_price=price 를 넘겨 "잠금 레벨이 현재 마크 아래일 때만 arm" 가드를 태운다.
        # 가드는 순수 함수(stop_manager)가 소유하고 여기서는 그 판정을 소비만 한다(이원화 금지). 문턱은
        # 넘었는데 arm 이 안 된 틱은 전용 사유로 결정 원장·로그에 남긴다(무성 보류 금지).
        _breakeven_traced = False
        if position.state == PositionState.INITIAL_RISK and price < tp1_price:
            mfe_r = (new_high - entry) / r
            armed = arm_breakeven_stop(
                position.current_stop, entry, r, mfe_r, eff_arm_r, p.lock_r, mark_price=price,
            )
            if armed > position.current_stop:
                return self._result(
                    position, PositionAction.TRAIL, reason="breakeven_armed",
                    exit_qty=0, exit_price=None, new_stop=armed,
                    new_qty=position.qty_open, new_high=new_high,
                    new_state=PositionState.INITIAL_RISK, last_price=price,
                    reason_facts={
                        "new_stop": armed, "prev_stop": position.current_stop,
                        "mfe_r": mfe_r, "arm_r": eff_arm_r, "lock_r": p.lock_r,
                    },
                )
            if mfe_r >= eff_arm_r:
                # 문턱은 넘었는데 스톱이 안 올라간 두 경우를 **실제 분기대로** 가른다(둘을 한 사유로
                # 뭉치면 결정 원장이 거짓말을 한다 — live manage 체인도 이 영수증을 공유한다).
                #   ① 잠금 레벨 >= 마크: arm_breakeven_stop 이 보류한 경우. 사다리 2차 체결로 평단이
                #      내려가 R 이 줄면 여기 걸린다 — 마크 **위** 본전 스톱을 세워 다음 틱 BREAKEVEN
                #      강제손실을 내던 경로를 대체하는 정직 보류다(계획 스톱이 계속 보호하고, 마크가
                #      잠금 레벨을 회복하면 이후 틱에서 정상 arm 된다).
                #   ② 잠금 레벨 < 마크인데 현 스톱이 이미 그 이상: raise-only no-op(무해). 보류가
                #      아니므로 로그도 내지 않는다 — 보류 실발화 계측을 오염시키지 않는다.
                # 분기 순서는 arm_breakeven_stop 의 판정 순서와 같다(이원화 금지).
                _lock_level = breakeven_lock_level(entry, r, p.lock_r)
                _deferred = _lock_level >= price
                self._reject(
                    "breakeven_protection", PositionAction.TRAIL,
                    "breakeven_lock_not_below_mark" if _deferred
                    else "breakeven_already_above_lock",
                    state=position.state.value, last_price=price, tp1_price=tp1_price,
                    current_stop=position.current_stop, mfe_r=round(mfe_r, 6), arm_r=eff_arm_r,
                    lock_level=_lock_level,
                )
                if _deferred:
                    log.info(
                        "breakeven_arm_deferred",
                        extra={"symbol": position.symbol, "last_price": price,
                               "lock_level": _lock_level, "mfe_r": round(mfe_r, 6),
                               "current_stop": position.current_stop},
                    )
                _breakeven_traced = True  # 같은 decision_key 에 모순된 사유 2건을 남기지 않는다
        if not _breakeven_traced:
            self._reject(
                "breakeven_protection", PositionAction.TRAIL, "breakeven_raise_gate_not_met",
                state=position.state.value, last_price=price, tp1_price=tp1_price,
                current_stop=position.current_stop,
            )

        # 4. TP1: partial out + raise stop to breakeven (#16/#17 eff_tp* 사용).
        if position.state == PositionState.INITIAL_RISK:
            if price >= tp1_price:
                q = scale_out_qty(position.qty_open, eff_tp1_frac)
                if q >= 1:
                    new_qty = position.qty_open - q
                    new_stop = breakeven_stop(position.current_stop, entry)
                    state = PositionState.EXITED if new_qty == 0 else PositionState.TP1_LOCKED
                    return self._result(
                        position, PositionAction.PARTIAL_EXIT, reason="tp1_partial_breakeven_stop",
                        exit_qty=q, exit_price=tp1_price,
                        new_stop=new_stop, new_qty=new_qty, new_high=new_high, new_state=state,
                        last_price=price,
                        reason_facts={
                            "qty": q, "price": tp1_price, "target_price": tp1_price,
                            "tp_r": eff_tp1_r, "new_stop": new_stop,
                            "prev_stop": position.current_stop,
                        },
                    )
            self._reject(
                "tp1", PositionAction.PARTIAL_EXIT,
                "target_not_reached" if price < tp1_price else "exit_qty_below_one",
                last_price=price, target_price=tp1_price,
            )

        # 5. TP2: partial out + begin trailing -> RUNNER
        elif position.state == PositionState.TP1_LOCKED:
            tp2_price = tp_target(entry, r, eff_tp2_r)
            if price >= tp2_price:
                q = scale_out_qty(position.qty_open, eff_tp2_frac)
                if q >= 1:
                    new_qty = position.qty_open - q
                    new_stop = trail_stop(
                        position.current_stop, new_high, r, eff_trail_r,
                        atr_entry=position.atr_at_entry, chandelier_mult=eff_ch,
                    )
                    state = PositionState.EXITED if new_qty == 0 else PositionState.RUNNER
                    return self._result(
                        position, PositionAction.PARTIAL_EXIT, reason="tp2_partial_start_trail",
                        exit_qty=q, exit_price=tp2_price,
                        new_stop=new_stop, new_qty=new_qty, new_high=new_high, new_state=state,
                        last_price=price,
                        reason_facts={
                            "qty": q, "price": tp2_price, "target_price": tp2_price,
                            "tp_r": eff_tp2_r, "new_stop": new_stop,
                            "prev_stop": position.current_stop,
                        },
                    )
            self._reject(
                "tp2", PositionAction.PARTIAL_EXIT,
                "target_not_reached" if price < tp2_price else "exit_qty_below_one",
                last_price=price, target_price=tp2_price,
            )

        # 6. RUNNER: trail the stop up (#8: ADD lean 이면 보류 가능 — danger zone 제외)
        # M-L3: 확정 higher-low(ctx.live_swing_low) 구조항을 fixed-R·chandelier 와 max-결합(raise-only
        # 보존). 소스 None/atr 미스탬프면 trail_stop 이 미평가 = 기존 트레일 byte-identical.
        elif position.state == PositionState.RUNNER:
            # DK-18 S1 후속: 구조항은 **마크 아래** 스윙로우만 소비한다(stop_manager SSOT·US 파리티).
            # live_swing_low 는 상한이 없어 마크 이상 값이 들어오면 스톱이 시장가 위에 서고, 다음 틱이
            # 그 레벨보다 나쁜 가격에 강제청산된다(본전 arm 가드와 같은 기하). 미소비는 스톱 인하가
            # 아니라 구조항 미평가 = fixed-R/샹들리에 트레일 그대로다.
            _struct_lo = (
                structure_trail_lo(ctx.live_swing_low, mark_price=price)
                if p.runner_structure_trail_enabled else None
            )
            if (
                p.runner_structure_trail_enabled
                and ctx.live_swing_low is not None
                and _struct_lo is None
            ):
                self._reject(
                    "runner_structure_trail", PositionAction.TRAIL,
                    "structure_lo_not_below_mark",
                    last_price=price, live_swing_low=ctx.live_swing_low,
                    current_stop=position.current_stop, state=position.state.value,
                )
            candidate = trail_stop(
                position.current_stop, new_high, r, eff_trail_r,
                atr_entry=position.atr_at_entry, chandelier_mult=eff_ch,
                structure_lo=_struct_lo,
                structure_buffer_atr_mult=p.runner_structure_buffer_atr_mult,
                structure_mark_price=price,
            )
            if candidate > position.current_stop:
                if should_defer_trail_raise(
                    lean=lean,
                    candidate_stop=candidate,
                    current_stop=position.current_stop,
                    last_price=price,
                    per_share_risk=r,
                    danger_r=p.trail_defer_danger_r,
                    enabled=p.trail_defer_enabled,
                ):
                    # 보류: stop 유지 · TRAIL 미발화 · 하위 분기(pyramid/time_stop) 계속
                    log.info(
                        "trail_defer",
                        extra={
                            "symbol": position.symbol,
                            "lean": lean.value,
                            "candidate_stop": candidate,
                            "current_stop": position.current_stop,
                            "last_price": price,
                        },
                    )
                else:
                    return self._result(
                        position, PositionAction.TRAIL, reason="trail_raise",
                        exit_qty=0, exit_price=None, new_stop=candidate,
                        new_qty=position.qty_open, new_high=new_high,
                        new_state=PositionState.RUNNER,
                        last_price=price,
                        reason_facts={
                            "new_stop": candidate, "prev_stop": position.current_stop,
                            "high_water": new_high, "trail_r": eff_trail_r,
                        },
                    )
            self._reject(
                "runner_trail", PositionAction.TRAIL,
                "raise_deferred" if candidate > position.current_stop else "stop_not_raiseable",
                candidate_stop=candidate, current_stop=position.current_stop,
            )

        # 6.5 M-4 피라미딩(불타기, add-to-winner) — AFTER trail(6), 최하위 HOLD/time-stop 직전. 신규 매수
        # 제안일 뿐(집행은 shadow lifecycle; live 는 no-op) — EXIT/submit 무접촉·순수 유지. 트리거 3조건
        # (전부 충족 시에만 ADD·research/03 E4 §2 3대 철칙의 결정론판):
        #   ① price > high_water(이번 틱이 신고가 갱신 = 확인된 강세·"추가=새 셋업" 프록시)
        #   ② mfe_r >= pyramid_arm_r(BE 확보 가능 = 손실 중 추가 구조 차단·owner red line·free-trade 규칙)
        #   ③ pyramid_count < pyramid_max_adds(깊이 상한·추세 3~4 leg 소진)
        # add_qty = max(1, floor(직전 leg 수량 x ratio))(anti-martingale: 추가는 이전보다 작게). 직전 leg
        # 수량 = pyramid_count==0 이면 qty_initial, 이후는 last_add_qty(결정론). 총-1R 고정 스탑(E3 §2-2):
        # new_avg = (entryxqty_open + pricexadd_qty)/(qty_open+add_qty)·new_stop = new_avg - total_1R/new_qty
        # (raise-only). new_stop >= new_avg(psr<=0)면 no-ADD(Position 계약 위반 = 추가 불가·honest).
        # 상호작용(보수 방향·의도): high_water 는 max 유지(add 로 리셋 X) → giveback 분모(high-new_avg)가
        # new_avg 상승으로 축소돼 giveback 이 더 민감해진다(이익보호 강화 = 보수). pyramid_max_adds==0 이면
        # 이 블록은 조건 ③ 이 항상 거짓이라 완전 무발화(기능 off).
        # NB(2026-07-13 대량표본 백테스트): 다요인 forecast 를 **소프트 청산**으로 쓰는 것은 KR 롱에서
        # baseline 대비 -0.062R 열위(승자 잘림·평균회귀 역edge, 2571 trades·persist/mfe/thr 스윕 전패)라
        # **폐기**. 다요인 엔진(exit_forecast.py)은 청산이 아니라 **불타기(피라미드) conviction 게이트**로
        # 재타깃한다(승자 트레일 +0.027R·불타기 +0.087R = 실측 우위). 관리 청산은 하드 브랜치 + time-stop 유지.
        add_result = self._maybe_pyramid(position, price, new_high, r, p, lean, ctx)
        if add_result is not None:
            return add_result

        # 6.6 P-RS 재시나리오 — 재진입 0·stop 무변. 완료 일봉 패턴(스윙) 기준.
        # target/structure 상향만 제안. 스냅샷 None=inert.
        if p.rescenario_enabled:
            _rs_snap = select_rescenario_snapshot(
                style_at_entry=position.style_at_entry,
                last_price=price,
                entry=entry,
                day_low=ctx.day_low,
                day_high=ctx.day_high,
                vwap=ctx.vwap,
                orb_low=ctx.orb_low,
                orb_high=ctx.orb_high,
                live_swing_low=ctx.live_swing_low,
                daily_pattern=ctx.pattern_snapshot,
            )
            if _rs_snap is not None:
                rs = decide_rescenario(
                    entry=entry,
                    last_price=price,
                    target_at_entry=position.target_at_entry,
                    structure_lo=position.structure_lo,
                    mfe_r=mfe_r_now,
                    snapshot=_rs_snap,
                    min_mfe_for_target_raise=p.rescenario_min_mfe_r,
                    enabled=True,
                )
                # P-RS-3: 스윙 패턴 태그 → strategy 재매핑(승자만·동족 스윙).
                _pat_tag = (
                    _rs_snap.primary.tag if _rs_snap.primary is not None else None
                )
                _remap_sid = decide_pattern_strategy_remap(
                    current_strategy_id=position.strategy_id,
                    style_at_entry=position.style_at_entry,
                    pattern_tag=_pat_tag,
                    mfe_r=mfe_r_now,
                    min_mfe_r=p.strategy_remap_min_mfe_r,
                    enabled=p.strategy_remap_enabled,
                )
                if rs.action is ReScenarioAction.RAISE_TARGET and rs.new_target is not None:
                    return self._result(
                        position, PositionAction.RESCENARIO, reason=rs.reason,
                        exit_qty=0, exit_price=None, new_stop=position.current_stop,
                        new_qty=position.qty_open, new_high=new_high, new_state=position.state,
                        last_price=price, new_target_at_entry=rs.new_target,
                        new_strategy_id=_remap_sid,
                    )
                if rs.action is ReScenarioAction.RAISE_STRUCTURE and rs.new_structure_lo is not None:
                    return self._result(
                        position, PositionAction.RESCENARIO, reason=rs.reason,
                        exit_qty=0, exit_price=None, new_stop=position.current_stop,
                        new_qty=position.qty_open, new_high=new_high, new_state=position.state,
                        last_price=price, new_structure_lo=rs.new_structure_lo,
                        new_strategy_id=_remap_sid,
                    )
                if _remap_sid is not None:
                    return self._result(
                        position, PositionAction.RESCENARIO, reason="pattern_strategy_remap",
                        exit_qty=0, exit_price=None, new_stop=position.current_stop,
                        new_qty=position.qty_open, new_high=new_high, new_state=position.state,
                        last_price=price, new_strategy_id=_remap_sid,
                    )
                # PATTERN_FAILED: v1 강제청산 안 함(관측·후속 역신호 결합). fall-through.
        self._reject(
            "rescenario", PositionAction.RESCENARIO, "rescenario_change_not_available",
            enabled=p.rescenario_enabled,
        )

        # 7. STR-16 보유 상한(`STRATEGY.md` §7-1) — time-stop **위**, 그 밖의 모든 분기 **아래**.
        # 스윙 지평은 "1일~수주"로 정의됐고 모멘텀은 12개월 후 반전한다 → 60거래일을 넘긴 자리는
        # ACCUMULATE 승격(§7-3) 조건을 충족하지 못하면 청산한다. 이 분기를 time-stop 보다 위에 두는
        # 이유: 보유 상한은 MFE/정체 조건이 없는 **무조건 지평 만료**라 더 좁은 time-stop(정체 ∧
        # 저MFE)이 먼저 걸리면 같은 청산을 다른 사유로 귀속해 코호트가 섞인다. 보호·익절·트레일·
        # 피라미딩보다 아래 둔 이유: 상한 도달 틱에 TP2 가 동시에 성립하면 부분 익절이 먼저 유리하고
        # (다음 틱에 이 분기가 다시 잡는다), 스톱/giveback 은 항상 선점해야 한다(P0 청산안전).
        #
        # 입력 None(진입 거래일 미스탬프·XKRX 캘린더 미상) = **미발화**(honest-absent — 미상을 "오래
        # 보유"로 날조하면 정상 자리를 조기 청산한다). 상한 0 = 기능 off.
        # ACCUMULATE 태그는 대상 아님: 그 지평의 상한은 §7-2 의 12개월 강제 재심사다.
        # ⚠️ §7-3 승격 조건(TP1 실현 ∧ HIDDEN_GEM ≥3 ∧ 시장 방향 게이트)은 ManageContext 에 입력이
        # 없다 — 승격 판정 생산자가 배선되기 전까지 "승격 미충족"을 기본값으로 보고 청산한다(지평
        # 만료를 무시하고 무한 보유하는 쪽이 더 큰 위험). 승격 배선 = PLAN STR-10/§7-3 소관.
        _style = (position.style_at_entry or "").strip().upper()
        if (
            p.holding_limit_trading_days > 0
            and _style != "ACCUMULATE"
            and ctx.trading_days_held is None
        ):
            # 미상은 **미발화**지만 무성 skip 은 아니다: 이 분기가 영원히 안 도는 상태(진입 거래일
            # 미스탬프·XKRX 캘린더 부재)를 원장에서 읽을 수 있어야 한다(원칙 D — 미상을 정상으로
            # 강등 금지). 로그는 상태가 바뀔 때만 1회(틱마다 도배 금지).
            self._reject(
                "holding_limit", PositionAction.FULL_EXIT, "holding_limit_calendar_unknown",
                trading_days_held=None,
                limit_trading_days=p.holding_limit_trading_days, style_at_entry=_style or None,
                entry_trading_date=position.entry_trading_date,
            )
            _hl_key = f"{position.symbol}|{position.strategy_id}"
            if _hl_key not in self._holding_limit_unknown:
                self._holding_limit_unknown.add(_hl_key)
                log.warning(
                    "holding_limit_calendar_unknown",
                    extra={
                        "symbol": position.symbol,
                        "strategy_id": position.strategy_id,
                        "entry_trading_date": position.entry_trading_date,
                        "limit_trading_days": p.holding_limit_trading_days,
                    },
                )
        elif (
            p.holding_limit_trading_days > 0
            and ctx.trading_days_held is not None
            and _style != "ACCUMULATE"
        ):
            self._holding_limit_unknown.discard(f"{position.symbol}|{position.strategy_id}")
            if ctx.trading_days_held >= p.holding_limit_trading_days:
                return self._result(
                    position, PositionAction.FULL_EXIT, reason="holding_limit",
                    exit_qty=position.qty_open, exit_price=price,
                    new_stop=position.current_stop, new_qty=0, new_high=new_high,
                    new_state=PositionState.EXITED, last_price=price,
                    reason_facts={
                        "trading_days_held": float(ctx.trading_days_held),
                        "limit_trading_days": float(p.holding_limit_trading_days),
                        "price": price, "qty": position.qty_open,
                    },
                )
            self._reject(
                "holding_limit", PositionAction.FULL_EXIT, "holding_limit_not_reached",
                trading_days_held=ctx.trading_days_held,
                limit_trading_days=p.holding_limit_trading_days, style_at_entry=_style or None,
            )

        # 8. nothing fired. LOWEST precedence: M-7 time-stop (dead money).
        if ctx.bars_held is not None:
            ts_mfe_r = (new_high - entry) / r if new_high > entry else 0.0
            ts_decision = compute_time_stop(
                TimeStopContext(state=position.state, bars_held=ctx.bars_held, mfe_r=ts_mfe_r),
                TimeStopParams(
                    stall_bars=eff_stall, min_mfe_r=p.time_stop_min_mfe_r,
                ),
            )
            if ts_decision.action is TimeStopAction.TIME_EXIT:
                return self._result(
                    position, PositionAction.FULL_EXIT, reason="time_stop",
                    exit_qty=position.qty_open, exit_price=price,
                    new_stop=position.current_stop, new_qty=0, new_high=new_high,
                    new_state=PositionState.EXITED, last_price=price,
                    reason_facts={
                        "bars_held": float(ctx.bars_held), "mfe_r": ts_mfe_r,
                        "stall_bars": float(eff_stall), "min_mfe_r": p.time_stop_min_mfe_r,
                        "price": price, "qty": position.qty_open,
                    },
                )
            self._reject(
                "time_stop", PositionAction.FULL_EXIT, "time_stop_gate_not_met",
                bars_held=ctx.bars_held, mfe_r=round(ts_mfe_r, 6),
                stall_bars=eff_stall, min_mfe_r=p.time_stop_min_mfe_r,
            )

        # nothing fired -> hold (carry forward, high-water may have ticked up)
        return self._result(
            position, PositionAction.HOLD, reason="hold",
            exit_qty=0, exit_price=None, new_stop=position.current_stop,
            new_qty=position.qty_open, new_high=new_high, new_state=position.state,
            last_price=price,
        )

    def _reject(
        self,
        decision_key: str,
        proposed_action: PositionAction,
        rejection_reason: str,
        **facts: Any,
    ) -> None:
        self._decision_trace.append(ManageAlternative(
            decision_key=decision_key,
            proposed_action=proposed_action,
            rejection_reason=rejection_reason,
            facts=facts,
        ))

    def _maybe_pyramid(
        self, position: Position, price: float, new_high: float, r: float, p: ManageParams,
        lean: ForecastLean, ctx: ManageContext,
    ) -> ManageResult | None:
        """M-4 피라미딩 제안(순수). 트리거 3조건 미충족 → None(다른 액션에 양보). 충족 시 ADD ManageResult
        (add_qty>0·new_stop = 총-1R 고정 상향·new_high 갱신). 실 qty 증가는 집행층이 leg 체결로(deferred).

        결정론: add_qty = max(1, floor(직전 leg 수량 x ratio)), 직전 leg = pyramid_count==0 ? qty_initial :
        last_add_qty. 총-1R 분모 = position.total_1r_krw(첫 추가는 원 진입 파생·이후는 total_1r_frozen 동결).
        new_stop >= new_avg(per_share_risk<=0)면 no-ADD(스탑이 이미 신규 평단 이상 = 추가 시 Position 계약
        위반·현실적으로 트레일이 평단 위로 붙은 러너) — honest None.
        """
        # 조건 ③ 깊이 상한(max_adds==0 이면 항상 False = 기능 off). 먼저 평가(cheap·조기 탈출).
        if position.pyramid_count >= p.pyramid_max_adds:
            self._reject(
                "pyramid", PositionAction.ADD, "max_adds_reached",
                pyramid_count=position.pyramid_count, max_adds=p.pyramid_max_adds,
            )
            return None
        # D-2(owner 승인·Advisor veto — architecture 명시 허용 역할): LLM 해석이 명확한 시장 위험을
        # 판정한 날(add_caution)엔 불타기 제안만 보류(veto-only — 청산/스탑/TP 무접촉·위험 감소 단방향).
        # False/미배선 = 기존 byte-identical. 로그로 관측(shadow 에서 veto 적중률 측정 → 유지/폐기).
        if p.interpretation_add_veto_enabled and ctx.interpretation_add_caution:
            log.info("pyramid_add_vetoed_by_interpretation", extra={"symbol": position.symbol})
            self._reject("pyramid", PositionAction.ADD, "interpretation_veto")
            return None
        # 조건 ① 신고가 갱신(이번 틱이 직전 고점 초과 = 확인된 강세). new_high = max(high_water, price)
        # 이므로 price > high_water 와 동치(new_high > high_water). ==(동일 고점 재터치)는 강세 아님 → skip.
        if not (price > position.high_water_price):
            self._reject(
                "pyramid", PositionAction.ADD, "no_new_high",
                last_price=price, previous_high=position.high_water_price,
            )
            return None
        # 조건 ② MFE >= arm_r(BE 확보 가능 = 손실 중 추가 구조 차단). new_high >= entry(Position 계약)이라
        # mfe_r >= 0. r > 0(Position 계약).
        mfe_r = (new_high - position.entry_price) / r
        if mfe_r < p.pyramid_arm_r:
            self._reject(
                "pyramid", PositionAction.ADD, "insufficient_mfe",
                mfe_r=round(mfe_r, 6), arm_r=p.pyramid_arm_r,
            )
            return None
        # 조건 ④ conviction 게이트(M-4·prior-first 2026-07-14): 신고가·MFE 만으로 불타기 금지 — 다축
        # conviction(exit_forecast: 구조+모멘텀+거래량+레짐)이 ADD lean 일 때만 추가한다(승자 continuation
        # 확인). 소프트청산 EXIT lean 은 미사용(2571-trade prior 열위 = 방향 prior). 축 부족 시 forecast 가
        # HOLD(관측 근거 없는 불타기 차단·knife-edge 방어). demote-only: 게이트 OFF(구 거동) 대비 발화만 축소.
        # conviction 게이트: manage() 가 이미 계산한 lean 재사용(이중 호출 0) — ADD 만 통과.
        # lean 은 manage() 가 need_fc(pyramid_conviction_gated 포함)로 계산해 전달 — 재호출 시와
        # 동일 입력(position/ctx 무변이)이라 byte-identical.
        if p.pyramid_conviction_gated and lean is not ForecastLean.ADD:
            self._reject(
                "pyramid", PositionAction.ADD, "conviction_not_add",
                lean=lean.value,
            )
            return None
        # add_qty = max(1, floor(직전 leg x ratio)). 직전 leg = 초기 qty(첫 추가) 또는 last_add_qty(이후).
        prev_leg_qty = position.qty_initial if position.pyramid_count == 0 else position.last_add_qty
        add_qty = max(1, math.floor(prev_leg_qty * p.pyramid_size_ratio))
        new_qty = position.qty_open + add_qty
        new_avg = (position.entry_price * position.qty_open + price * add_qty) / new_qty
        # 총-1R 고정 스탑(raise-only). new_avg <= current_stop 이면 psr<=0 → 추가 시 Position 계약 위반 →
        # no-ADD(honest). 트레일 러너가 평단 위로 스탑을 올린 극단 케이스만 해당(대부분 미도달).
        if new_avg <= position.current_stop:
            self._reject(
                "pyramid", PositionAction.ADD, "new_average_not_above_stop",
                new_average=new_avg, current_stop=position.current_stop,
            )
            return None
        new_stop = pyramid_new_stop(new_avg, position.total_1r_krw, new_qty, position.current_stop)
        # 방어: new_stop >= new_avg(psr<=0)면 no-ADD. pyramid_new_stop 은 raise_only 라 current_stop 이
        # new_avg 이상이면 발생 가능(위 가드가 이미 차단하나 defense-in-depth).
        if new_stop >= new_avg:
            self._reject(
                "pyramid", PositionAction.ADD, "new_stop_not_below_average",
                new_stop=new_stop, new_average=new_avg,
            )
            return None
        return self._result(
            position, PositionAction.ADD, reason="pyramid_add",
            exit_qty=0, exit_price=None, new_stop=new_stop,
            new_qty=position.qty_open, new_high=new_high, new_state=position.state,
            add_qty=add_qty, last_price=price,
            reason_facts={
                "mfe_r": mfe_r, "arm_r": p.pyramid_arm_r, "new_high": new_high,
                "qty": float(add_qty), "price": price, "new_stop": new_stop,
                "prev_stop": position.current_stop,
                "pyramid_count": float(position.pyramid_count + 1),
            },
        )

    def _result(
        self,
        position: Position,
        action: PositionAction,
        *,
        reason: str,
        exit_qty: int,
        exit_price: float | None,
        new_stop: float,
        new_qty: int,
        new_high: float,
        new_state: PositionState,
        add_qty: int = 0,
        last_price: float | None = None,
        new_strategy_id: str | None = None,
        new_target_at_entry: float | None = None,
        new_structure_lo: float | None = None,
        reason_facts: Mapping[str, float] | None = None,
    ) -> ManageResult:
        result = ManageResult(
            run_id=position.run_id,
            evaluated_at_utc=utc_now_iso(),
            symbol=position.symbol,
            action=action,
            reason=reason,
            exit_qty=exit_qty,
            exit_price=exit_price,
            new_stop_loss=new_stop,
            new_qty_open=new_qty,
            new_high_water=new_high,
            new_state=new_state,
            add_qty=add_qty,
            new_strategy_id=new_strategy_id,
            new_target_at_entry=new_target_at_entry,
            new_structure_lo=new_structure_lo,
            # 슬라이스 D: 실소비 forecast attribution 부착(표시 전용·전 분기 공통 — per-call 리셋).
            forecast_trace=self._fc_trace,
            reviewed_alternatives=tuple(self._decision_trace),
            # STR-19: 이 분기가 실제 소비한 숫자만 운반(집행층 재계산 금지). 없는 분기는 빈 dict —
            # 표면은 그 자리를 "—" 로 렌더한다(0 으로 위장하지 않는다).
            reason_facts=dict(reason_facts) if reason_facts else {},
        )
        # 관측성(감사 S3): position_action 로그에 이 틱의 관측가를 병기 → "미상승(high_water 정체) vs
        # stale(피드 결손)" 사후 구분. ManageResult 스키마는 확장하지 않는다(순수 decider 계약 불변) —
        # 로그 extra 에만 병기. last_price=None(직접 호출·테스트)이면 키 자체를 넣지 않는다(날조 금지).
        extra = result.to_dict()
        if last_price is not None:
            extra["last_price"] = last_price
        log.info("position_action", extra=extra)
        return result
