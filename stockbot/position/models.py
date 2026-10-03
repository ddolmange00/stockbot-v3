"""Position-management data models -- the state, the per-tick input, and the decision.

These back the post-entry leg of the state flow (architecture.md):
ENTERED -> INITIAL_RISK -> TP1_LOCKED -> RUNNER -> EXITED.

PositionManager is a PURE decider (same shape as EntryDecider): it consumes a Position
snapshot + a ManageContext (one price tick) and returns a ManageResult describing what to
do. It does NOT mutate the Position and does NOT call the broker -- the loop applies the
result (PaperBroker.fill_exit for PARTIAL/FULL_EXIT) and builds the next Position. This
keeps every position rule unit-testable without a feed or broker.

PositionState notes (deviations from the PHASES.md sketch, both justified):
  - PHASES sketches a transient ENTERED label at fill; we collapse it into INITIAL_RISK
    (the pre-TP1, full-initial-risk state) -- a separate ENTERED carries no distinct
    behavior (principle D: no meaningless states).
  - PHASES sketches a DANGER state for an unreliable feed. We deliberately do NOT persist
    it as a lifecycle state: data reliability is a PER-TICK property, not a lifecycle
    phase. A bad tick yields HOLD with the lifecycle state UNCHANGED, so management resumes
    automatically on the next good tick. Persisting DANGER made it an absorbing trap -- one
    transient stale tick permanently killed profit-taking (Risk Reviewer MAJOR, 2026-05-29).
    The danger condition is surfaced via the HOLD reason "data_unreliable_hold" + the
    position_action log for alerting.

Architecture invariants this layer must never violate (architecture.md "포지션 관리 원칙"):
  - a long stop may only be RAISED, never lowered (loss-avoidance SL widening is banned);
  - losing positions are never averaged down here (no ADD on a red position);
  - scaling IN (불타기/pyramiding, M-4) is add-to-WINNER only: PositionAction.ADD is proposed only
    on a new-high tick with MFE >= arm threshold (BE reachable) and the total-1R stop math keeps the
    whole position's risk <= the ORIGINAL 1R (research/03 E3 §2-2, E4 §2 3대 철칙). The decider only
    PROPOSES the add (add_qty); the shadow lifecycle executes it, live is an explicit no-op.
"""
from __future__ import annotations

import math
from collections.abc import Mapping
from dataclasses import dataclass, field
from enum import StrEnum
from typing import Any


class PositionState(StrEnum):
    INITIAL_RISK = "initial_risk"  # filled, pre-TP1, full initial stop on (PHASES "ENTERED")
    TP1_LOCKED = "tp1_locked"      # TP1 partial taken, stop raised to >= breakeven
    RUNNER = "runner"              # TP2 partial taken, trailing the remainder
    EXITED = "exited"              # flat


class PositionAction(StrEnum):
    HOLD = "hold"
    PARTIAL_EXIT = "partial_exit"  # TP1/TP2 scale-out (may also raise the stop)
    FULL_EXIT = "full_exit"        # stop hit -> close remaining
    TIGHTEN_SL = "tighten_sl"      # discrete stop raise (breakeven at TP1)
    TRAIL = "trail"                # continuous stop raise while running
    ADD = "add"                    # M-4 pyramiding: add to a winner (BUY add_qty), raise whole stop
    # P-RS: 보유 중 패턴 재판정 → 시나리오 재작성(재진입 0·target/structure 상향만)
    RESCENARIO = "rescenario"


class PositionError(ValueError):
    """Raised when a Position/ManageResult is constructed in an inconsistent state."""


# T-2 TP1 앵커 모드(flow/13 S0D §3 T-2). "r_multiple"=순수 R 사다리(기존·byte-불변),
# "structure_target"=진입 위 구조 목표가(scenario_target)와 min 결합. env TP1_ANCHOR 허용값 SSOT.
_TP1_ANCHOR_MODES: frozenset[str] = frozenset({"r_multiple", "structure_target"})


@dataclass(frozen=True)
class ManageParams:
    """Reasoned defaults (NOT V2-validated) -- expose via env and tune. R = per_share_risk
    = entry - initial_stop. TP targets are entry + k*R; fractions are of the OPEN quantity
    at the moment the level fires."""

    tp1_r: float = 1.0          # TP1 target distance in R
    tp1_fraction: float = 0.4   # take 40% at TP1 (architecture: 30~50%)
    tp2_r: float = 2.0          # TP2 target distance in R
    tp2_fraction: float = 0.5   # take half of the remainder at TP2
    trail_r: float = 1.0        # runner trail distance: stop = high_water - trail_r*R
    # M-2 트레일 Chandelier-근사 배수(flow/13 S0D §4 M-2 · research/03 E2 §5-2). RUNNER trail 을
    # max(fixed-R, high_water - chandelier_mult x atr_at_entry) 로 확장 → max-결합이라 fixed-R 보다
    # 항상 같거나 타이트(monotone-up 자동 보존·raise_only 재사용). prior 3.0 = StockCharts 22/3 표준
    # (강추세·돌파 러너 "keep in trend"). 코스닥 소형주 상향(5x)은 Position 에 market_cap tier 축이
    # 없어 일괄 3.0 으로 시작 — tier 분기는 shadow 데이터 후 조정(새 축 발명 금지·정직 표기). None =
    # off → chandelier 항 미평가(순수 fixed-R 트레일 = 기존 byte-identical). > 0(off 는 None 으로).
    chandelier_mult: float | None = 3.0
    # R2-c pre-TP1 giveback protection (미검증 prior — flow/09 §R2-c). 최대유리이탈(MFE)이 arm_r R 에
    # 도달하면 INITIAL_RISK 스톱을 entry+lock_r*R 로 상향(lock_r=0 → breakeven). +0.9R 까지 갔다 되돌려
    # -1R 전손실 나던 pre-TP1 구멍(architecture "SL 올릴-수만"의 미방어)을 닫는다. lock_r=0.0 = 손실
    # 고정 없이 breakeven 만. arm_r < tp1_r 이 불변식(armed 스톱이 TP1 아래·TP1 을 선점하지 않음).
    # M-U9(prior-first): 0.75→0.35 — pre-TP1 BE 더 이르게(replay 구제 prior·plan §7). arm_r < tp1_r 불변.
    arm_r: float = 0.35
    lock_r: float = 0.0
    # M-3 giveback 청산(flow/13 S0D §4 M-3·research/03 E4 §4). 실현이익을 지키는 이익보호 청산: 최대유리
    # 이탈(MFE)이 giveback_arm_r R 이상 도달한 뒤(=진짜로 움직인 포지션에만 arming, capture ratio 근거로
    # 노이즈 청산 방지) 고점 대비 반납률이 giveback_frac 을 넘으면 잔량 전량 청산. "고점 +13%→-7% 반납"
    # (감사 실측) 직접 수리. 문헌 합의 30~50% 반납(브레이크아웃)·러너 20% → prior 0.4(shadow forward 로
    # 보정·prior-first). arm 1.0R = MFE 가 1R 미만이면 미평가(E4 capture ratio "진짜 움직인" 기준).
    giveback_arm_r: float = 1.0
    giveback_frac: float = 0.4
    # M-7 time-stop 배선(flow/13 S0D §4 M-7·research/03 §6 시간손절). stockbot.position.time_stop 의 순수
    # decider 임계를 env 로 노출(TimeStopParams 필드명 그대로: stall_bars/min_mfe_r). manage() 가 최하위
    # precedence 로 compute_time_stop 을 평가(다른 액션 미발동 시). bars_held 는 caller(shadow)가 세션 기준
    # 산출·미제공(live)이면 time_stop 이 자체 None-계약으로 HOLD. 기본값 = TimeStopParams 기본(5봉/0.5R).
    time_stop_stall_bars: int = 5
    time_stop_min_mfe_r: float = 0.5
    # M-4 피라미딩(불타기, add-to-winner) — flow/13 S0D §4 M-4 · research/03 E3 §2-1/2-2 · E4 §2.
    # 3대 철칙(전 출처 consensus): ①확인된 강세에만 추가 ②추가는 이전보다 작게 ③매 추가 시 전체 스탑 상향.
    # 핵심 안전규칙: 새 추가분 리스크는 기존 미실현 이익으로 커버(첫 추가 전 BE 확보 가능). manage() 는
    # 신고가 갱신 틱(=확인된 강세 프록시·"추가=새 셋업" 결정론판) ∧ MFE >= pyramid_arm_r R(BE 확보 =
    # 손실 중 추가 구조 차단) ∧ pyramid_count < pyramid_max_adds 일 때만 ADD 를 제안한다.
    # pyramid_max_adds: 최대 추가 횟수(prior 3 = 실무 3~4단, 추세 3~4 leg 소진·E3 §2-4). int>=0
    #   (0 = 추가 안 함·off). prior-first: 기본 켠다(shadow forward 로 보정·owner 정책).
    # pyramid_size_ratio: 각 추가 = 직전 leg 수량 x ratio(prior 0.5 = consensus 1.0/0.5/0.25/0.125·
    #   축소율 40~65% 범위). (0, 1) 개구간(>=1 = anti-martingale 위반[추가가 더 큼]·0 = 0주).
    # pyramid_arm_r: MFE 가 이 R 이상일 때만 추가(prior 1.0 = 1R = BE 확보 가능·free-trade 규칙). >0.
    pyramid_max_adds: int = 3
    pyramid_size_ratio: float = 0.5
    pyramid_arm_r: float = 1.0
    # M-4 conviction 게이트(2026-07-14 prior-first·owner "동적화는 이론값으로 지금 배선"): 불타기를
    # 신고가·MFE 만으로 발화하지 않고, 다축 conviction(exit_forecast: 구조+모멘텀+거래량+레짐)이 ADD lean
    # 일 때만 추가한다(승자 continuation 확인 — O'Neil/Livermore 피라미딩 prior). 소프트청산 EXIT lean 은
    # 미사용(2571-trade prior 열위). True=게이트 ON(기본·prior-first "enabled=true"), False=구 거동(신고가·
    # MFE 만·byte-identical). demote-only(더 선별적 — raise-only/1R/anti-martingale 무접촉). shadow 로 보정.
    pyramid_conviction_gated: bool = True
    # M-4 conviction ADD 임계(prior·shadow-tune·safety-audit 후속): conviction 게이트가 요구하는 ADD lean
    # 발화 임계(exit_forecast score >= 이 값 ∧ 축>=2). prior 1.2 = ExitForecastParams 기본. 낮추면 더 관대
    # (약한 conviction 도 불타기 허용)·높이면 더 엄격. env PYRAMID_CONVICTION_ADD_THR 로 shadow A/B. finite.
    pyramid_conviction_add_thr: float = 1.2
    # A2 DART 호재 catalyst → conviction(ADD lean) 채널 opt-out(env CATALYST_CONVICTION_ENABLED). True=기본
    # ON(prior-first — 호재 severity 가 exit_forecast catalyst_bias 로 ADD 쪽 가산). False=격리(caller 가
    # ctx.positive_catalyst_severity 를 None 으로 = catalyst_bias 0·byte-inert). 소비는 **caller-side 게이트**
    # (order_loop OrderRuntime·shadow ShadowBook 이 이 값을 읽어 ctx 주입 여부 결정) — decider/position_manager
    # 무접촉(호재 단독 ADD 불가·min_axes red line 은 exit_forecast 가 자체 보존).
    catalyst_conviction_enabled: bool = True
    # A2 catalyst prior 3노브(env CATALYST_W/CATALYST_CAP/CATALYST_SEVERITY_SCALE) — position_manager 가
    # ExitForecastParams 로 1:1 전달(pyramid_conviction_add_thr 동형 통로). 기본 = ExitForecastParams 기본과
    # 동일(0.4/0.4/30.0·이론 prior — shadow 보정, 원칙 G). catalyst_bias = clamp(sev/scale,0,1) x w → cap.
    # w/cap 은 finite >= 0(≥0 only bias — 음수 불가·0 = 채널 무게 0), scale 은 finite > 0(정규화 분모 =
    # treasury_acquire max severity +30). ExitForecastParams 도 동일 검증(이중 fail-loud) — 여기(boot)서 먼저 잡음.
    w_catalyst: float = 0.4
    catalyst_cap: float = 0.4
    catalyst_severity_scale: float = 30.0
    # 슬라이스 C(상황인지 컨텍스트 §5-C): 뉴스 velocity surge → catalyst 채널 합류 prior 2노브
    # (env VELOCITY_CATALYST_SEVERITY/VELOCITY_CATALYST_MAX_AGE_SEC — position_manager 가
    # ExitForecastParams 1:1 전달). severity 10.0 = DART 최약 tier(무상증자 +10) prior — 관심 급증은
    # 확정 기업행위보다 약한 촉매·6층 관련성 필터 정화 전제. 0 = 채널 off. max_age 23400 = KR 세션
    # 6.5h(ActivationParams.catalyst_max_age_sec 동일 prior·드리프트 가드). DART 와 OR(=max) join
    # 이라 이중계상 없음·≥0 only·min_axes 불변(catalyst 채널 계약 그대로). shadow 보정(원칙 G).
    velocity_catalyst_severity: float = 10.0
    velocity_catalyst_max_age_sec: float = 23400.0
    # D-1: LLM 해석 severity[0,1] x 이 값 = catalyst 축 severity(OR=max 합류). prior 5.0 = DART 최약
    # tier(10)의 절반 — LLM(7B·Advisor) 신뢰 하위 반영. 0 = 채널 off. env INTERPRETATION_CATALYST_MAX.
    interpretation_catalyst_max: float = 5.0
    # D-2: LLM 해석 불타기 veto 게이트(env INTERPRETATION_ADD_VETO_ENABLED·기본 ON — prior-first·
    # demote-only 라 위험 증가 없음). False = 해석 무시(기존 거동).
    interpretation_add_veto_enabled: bool = True
    # 상황인지 컨텍스트(flow_V2/manage/plan.md): 섹터 상대 RS 강도 축.
    # env SECTOR_BIAS_W/SECTOR_BIAS_CAP — position_manager 가 ExitForecastParams 로 1:1 전달(catalyst 동형
    # 통로). sector_bias = clamp(sector_strength[-1,1], ±1) x w → ±cap (catalyst 와 달리 ±양방향 — 강섹터
    # +가산·약섹터 -가산). eff 에만 진입·action_ok(min_axes) 불변(강/약섹터 단독으로 lean flip 불가). 기본
    # = ExitForecastParams 기본과 동일(0.3/0.3·이론 prior — shadow 보정, 원칙 G·grade 복리 고려 보수적 cap §3).
    w_sector: float = 0.3
    sector_cap: float = 0.3
    # P-DYN-1(2026-07-15 prior-first): exit_forecast lean 으로 **승자측 임계 변조**(trail/arm/giveback/
    # time-stop). 소프트 청산 금지(-0.062R prior). True=기본 ON. False=구 정적 임계(byte-identical).
    winner_conviction_modulated: bool = True
    # M-U8: 확정 구조(스윙 저) 위 홀드 시 stop 을 그 구조 아래로 raise-only. True=기본 ON.
    structure_lo_raise_enabled: bool = True
    # W2-1(2026-09-05 실측 환류): 구조 트레일 **arm 문턱**. INITIAL_RISK 구간의 structure raise 는
    # MFE(고점 기준)가 이 R 배수에 도달한 뒤에만 발화한다. 진입 직후 무제한 발화가 계획 스톱을 즉시
    # 무력화하던 실사고(9/4 KR 실체결 2/2 — 진입 +87s/+98s 에 raise → 실리스크:사이징R = 1:21·1:2.4)
    # 의 근본 게이트다. prior 0.5 = UNMEASURED_PRIOR(time_stop_min_mfe_r·reverse_signal_min_mfe_r 동형
    # prior — 실측 표본 없음). env STRUCTURE_LO_RAISE_ARM_R. 0.0 = 구거동(즉시 raise 허용).
    structure_lo_raise_arm_r: float = 0.5
    # #6 역신호 청산(prior-first): EXIT lean ∧ structure 붕괴 ∧ 패자(MFE < thr) 만 FULL_EXIT.
    # 승자 soft-exit 금지. True=기본 ON.
    reverse_signal_enabled: bool = True
    reverse_signal_min_mfe_r: float = 0.5  # time_stop_min_mfe 와 동형 prior
    # #16/#17 동적 TP: lean 으로 tp1/tp2 거리·부분비율 변조. True=기본 ON.
    dynamic_tp_enabled: bool = True
    # P-RS 재시나리오(패턴 재판정): ManageContext.pattern_snapshot 주입 시에만 발화.
    # snapshot None = inert(byte-identical). 기본 ON(prior-first·shadow 보정).
    rescenario_enabled: bool = True
    rescenario_min_mfe_r: float = 0.5  # 목표 상향은 승자만
    # P-RS-3: 스윙 홀딩 패턴 태그 → strategy_id 재매핑. True=기본 ON.
    strategy_remap_enabled: bool = True
    strategy_remap_min_mfe_r: float = 0.5
    # #8 트레일 보류: RUNNER 에서 ADD lean 이면 후보 상향을 보류(danger zone 제외).
    # True=기본 ON. EXIT/HOLD 는 보류 없음(기존 trail_raise 유지).
    trail_defer_enabled: bool = True
    trail_defer_danger_r: float = 0.35  # price <= stop + this*R 이면 보류 금지
    # M-L3 RUNNER 구조 트레일(flow_V2/manage/plan.md) — RUNNER 구간에서 확정 higher-low(분봉
    # 완료 스윙 저 = ManageContext.live_swing_low)를 fixed-R·chandelier 트레일과 max-결합해 스탑을
    # 스윙 저 아래 소버퍼로 올린다. max-결합 + raise_only 라 절대 스탑을 낮추지 못함(raise-only 불변 보존).
    # source(live_swing_low) None 또는 atr_at_entry None 이면 미평가 = 기존 트레일과 byte-identical.
    # True=기본 ON(prior-first — 발화해도 조이기만·완화 불가). buffer_atr_mult prior 0.3 = 스윙 저 아래
    # 0.3xATR(진입 동결) 노이즈 여유(shadow 보정·원칙 G). >= 0(0 = 스윙 저 정확히).
    runner_structure_trail_enabled: bool = True
    runner_structure_buffer_atr_mult: float = 0.3
    # M-9 부분 손절(리스크 축소) — flow/13 S0D §4 M-9 · research/03 E4 §1 표 "부분 손절 (리스크 축소)".
    # 근거: "스탑폭 확대 시 수량 ↓ = 리스크 예산 고정"의 보유 중 버전 — 손절선 도달 前 선제 리스크 축소.
    # 미실현 손실 상태(price < entry)에서 가격이 entry→stop 거리의 risk_cut_trigger_frac 이상 침투(진입가에서
    # 손절선 방향으로 그 비율만큼 하락)하면 INITIAL_RISK 잔량의 risk_cut_frac 을 1회 부분 청산(stop 불변·
    # raise-only 무접촉). **기본 OFF**(risk_cut_enabled=False): E4 합의가 약한 항목이라 prior-first 로 owner 가
    # shadow A/B 로 켜는 노브 — off 면 이 분기 완전 무발화(기본 거동 byte-불변). variance-spike 프록시가
    # 없어(관측 ATR 급증 축 부재) v1 = 스탑 거리 침투율로 근사(정직 표기·새 축 발명 금지).
    # risk_cut_trigger_frac: entry→stop 거리의 이 비율 이상 침투 시 발동(prior 0.6 = 손절 도달 前 선제 축소).
    #   (0, 1) 개구간(0=진입 즉시·1=손절선 도달=이미 stop_hit 이 선점 → 무의미). risk_cut_frac: 잔량의 축소
    #   비율(prior 0.5 = 절반 축소). (0, 1) 개구간(0=0주·1=전량=사실상 조기 전손 = FULL_EXIT 아님).
    risk_cut_enabled: bool = False
    risk_cut_trigger_frac: float = 0.6
    risk_cut_frac: float = 0.5
    # T-2 target-앵커 TP1 모드(flow/13 S0D §3 T-2 · research/03 E2 §3-1[structure target 1순위]/§3-4[혼합:
    # 구조 target 을 R 로 검증]). "r_multiple"(기본) = 순수 R 사다리(entry + tp1_r*R) → 기존 거동 byte-불변.
    # "structure_target" = TP1 발동가 min(entry + tp1_r*R, target_at_entry) — 진입 위 최근접 저항(구조 목표)이
    # 더 가까우면 거기서 익절(E2 "구조 target 1순위"). target_at_entry None/≤entry(체결가 degenerate) 시
    # r_multiple 폴백(fail-open). min-결합이라 항상 기존과 같거나 빠른 익절(보수 방향·EXIT 하향/스탑 완화 아님).
    # TP2/trail 은 무변경(TP1 만 조정·최소 슬라이스). 허용값 밖 = __post_init__ fail-loud(P3-1 env fail-loud 동형).
    tp1_anchor: str = "r_multiple"
    # STR-16(`STRATEGY.md` §7-1 "보유 상한"): SWING 지평의 **거래일 기준 보유 상한**. 진입 거래일부터
    # 센 보유 거래일 수가 이 값 이상이면 FULL_EXIT(reason ``holding_limit``) — 모멘텀은 12개월 후
    # 반전하고 스윙 지평은 "1일~수주"로 정의됐다. 달력일이 아니라 **거래일**이라 연휴가 보유를
    # 소모하지 않는다. 입력(``ManageContext.trading_days_held``)이 None(캘린더 미상·진입 거래일
    # 미스탬프)이면 **미발화**(honest-absent — 미상을 "오래 보유"로 날조하지 않는다).
    # ACCUMULATE 태그 포지션은 대상 아님(§7-2 의 12개월 재심사가 그 지평의 상한이다).
    # 0 = 기능 off(상한 없음). env HOLDING_LIMIT_TRADING_DAYS.
    holding_limit_trading_days: int = 60

    def __post_init__(self) -> None:
        # P3-1: env-tunable이라 잘못된 값을 boot에서 fail-loud로 거부한다(음수 R→음수 target,
        # 0/음수 fraction→scale-out 0주, 비유한→NaN 전파). 정상 기본값은 전부 통과한다.
        for _name, _val in (("tp1_r", self.tp1_r), ("tp2_r", self.tp2_r), ("trail_r", self.trail_r)):
            if not (math.isfinite(_val) and _val > 0):
                raise ValueError(f"ManageParams.{_name} must be a finite number > 0, got {_val!r}")
        # M-2 트레일 Chandelier 배수: 설정 시 finite > 0(off 는 None). 음수/0/비유한은 fail-loud.
        if self.chandelier_mult is not None and not (
            math.isfinite(self.chandelier_mult) and self.chandelier_mult > 0
        ):
            raise ValueError(
                f"ManageParams.chandelier_mult must be a finite number > 0 or None, "
                f"got {self.chandelier_mult!r}"
            )
        for _name, _val in (("tp1_fraction", self.tp1_fraction), ("tp2_fraction", self.tp2_fraction)):
            if not (math.isfinite(_val) and 0.0 < _val <= 1.0):
                raise ValueError(f"ManageParams.{_name} must be in (0, 1], got {_val!r}")
        # R2-c 상호작용 불변식 0 <= lock_r <= arm_r < tp1_r(armed 스톱 레벨이 TP1 아래). arm_r 는 finite
        # > 0(도달 가능한 arming 임계), lock_r 는 [0, arm_r](음수=손실 고정·> arm_r=arming 이탈 위 스톱
        # 금지), arm_r < tp1_r(arm 이 TP1 을 선점하면 상태머신 붕괴). 전략 오버라이드 ManageParams 도 이
        # 생성자를 거치므로 arm 기본값(0.75)이 각 tp1_r 과 자동 정합 검증된다(StrategySpec 별도 교차검증 불요).
        if not (math.isfinite(self.arm_r) and self.arm_r > 0):
            raise ValueError(f"ManageParams.arm_r must be a finite number > 0, got {self.arm_r!r}")
        if not (math.isfinite(self.lock_r) and 0.0 <= self.lock_r <= self.arm_r):
            raise ValueError(
                f"ManageParams.lock_r must be a finite number in [0, arm_r={self.arm_r}], "
                f"got {self.lock_r!r}"
            )
        if not (self.arm_r < self.tp1_r):
            raise ValueError(
                f"ManageParams.arm_r ({self.arm_r}) must be < tp1_r ({self.tp1_r}) "
                "-- the armed breakeven stop must sit below the TP1 target"
            )
        # M-3 giveback: arm 은 finite > 0(도달 가능한 MFE 임계), frac 은 (0, 1) 개구간(0=진입 즉시 전량
        # 청산·1=고점 전액 반납까지 홀드=사실상 무력·둘 다 무의미) → fail-loud(P3-1 env fail-loud 동형).
        if not (math.isfinite(self.giveback_arm_r) and self.giveback_arm_r > 0):
            raise ValueError(
                f"ManageParams.giveback_arm_r must be a finite number > 0, got {self.giveback_arm_r!r}"
            )
        if not (math.isfinite(self.giveback_frac) and 0.0 < self.giveback_frac < 1.0):
            raise ValueError(
                f"ManageParams.giveback_frac must be in (0, 1), got {self.giveback_frac!r}"
            )
        # M-7 time-stop: stall_bars 는 int >= 1(bool 은 int subclass footgun → 배제, TimeStopParams 동형),
        # min_mfe_r 는 finite > 0(0 이면 stall 판정 mfe<min 이 도달 불가 → 거버너 무음 무력화, TimeStopParams
        # 동형). 여기서 fail-loud 로 걸러 compute_time_stop 이 TimeStopParams 를 재구성할 때 안전.
        if type(self.time_stop_stall_bars) is bool or not isinstance(self.time_stop_stall_bars, int) \
                or self.time_stop_stall_bars < 1:
            raise ValueError(
                f"ManageParams.time_stop_stall_bars must be an int >= 1, got {self.time_stop_stall_bars!r}"
            )
        if not (math.isfinite(self.time_stop_min_mfe_r) and self.time_stop_min_mfe_r > 0):
            raise ValueError(
                f"ManageParams.time_stop_min_mfe_r must be a finite number > 0, "
                f"got {self.time_stop_min_mfe_r!r}"
            )
        # M-4 피라미딩: max_adds 는 int>=0(bool footgun 배제·0 = 기능 off), size_ratio 는 (0, 1) 개구간
        # (>=1 = anti-martingale 위반·<=0 = 0주), arm_r 는 finite>0(도달 가능한 MFE 임계). fail-loud(P3-1 동형).
        if type(self.pyramid_max_adds) is bool or not isinstance(self.pyramid_max_adds, int) \
                or self.pyramid_max_adds < 0:
            raise ValueError(
                f"ManageParams.pyramid_max_adds must be an int >= 0, got {self.pyramid_max_adds!r}"
            )
        # STR-16 보유 상한(거래일): int >= 0(0 = off·bool footgun 배제). 음수/비int = boot fail-loud.
        if (
            type(self.holding_limit_trading_days) is bool
            or not isinstance(self.holding_limit_trading_days, int)
            or self.holding_limit_trading_days < 0
        ):
            raise ValueError(
                "ManageParams.holding_limit_trading_days must be an int >= 0, got "
                f"{self.holding_limit_trading_days!r}"
            )
        if not (math.isfinite(self.pyramid_size_ratio) and 0.0 < self.pyramid_size_ratio < 1.0):
            raise ValueError(
                f"ManageParams.pyramid_size_ratio must be in (0, 1), got {self.pyramid_size_ratio!r}"
            )
        if not (math.isfinite(self.pyramid_arm_r) and self.pyramid_arm_r > 0):
            raise ValueError(
                f"ManageParams.pyramid_arm_r must be a finite number > 0, got {self.pyramid_arm_r!r}"
            )
        # M-4 conviction 게이트 demote-only 불변식(safety-audit §3-J): pyramid_arm_r >= time_stop_min_mfe_r.
        # 위반 시 conviction 게이트가 차단한 불타기 후보(mfe >= arm_r)가 time_stop min_mfe_r 미만 창(arm_r <
        # min_mfe_r)에 들어가 time_stop market exit 로 전환될 수 있어 "게이트=발화 축소만" 보장이 깨진다.
        # 기본(1.0 >= 0.5) 안전하나 임의 env 조합서도 demote-only 유지하도록 boot fail-loud.
        if self.pyramid_arm_r < self.time_stop_min_mfe_r:
            raise ValueError(
                f"ManageParams.pyramid_arm_r ({self.pyramid_arm_r}) must be >= time_stop_min_mfe_r "
                f"({self.time_stop_min_mfe_r}) — conviction 게이트 demote-only 불변식(gate-blocked 불타기가 "
                "time_stop exit 로 전환되는 창 차단)"
            )
        if not math.isfinite(self.pyramid_conviction_add_thr):
            raise ValueError(
                "ManageParams.pyramid_conviction_add_thr must be finite, got "
                f"{self.pyramid_conviction_add_thr!r}"
            )
        # A2 catalyst opt-out: bool(env fail-loud 동형·bool footgun 배제).
        if type(self.catalyst_conviction_enabled) is not bool:
            raise ValueError(
                "ManageParams.catalyst_conviction_enabled must be a bool, got "
                f"{self.catalyst_conviction_enabled!r}"
            )
        # A2 catalyst prior 3노브: ExitForecastParams 검증 미러(boot fail-loud 우선 — env 오설정을 매
        # manage() 틱이 아니라 부팅에서 잡는다). w/cap >= 0(≥0 only bias), scale > 0(정규화 분모).
        for _cn, _cv in (("w_catalyst", self.w_catalyst), ("catalyst_cap", self.catalyst_cap)):
            if not (math.isfinite(_cv) and _cv >= 0):
                raise ValueError(f"ManageParams.{_cn} must be finite >= 0, got {_cv!r}")
        # 슬라이스 A sector prior 2노브: ExitForecastParams 검증 미러(boot fail-loud). w/cap >= 0(음수 =
        # 채널 무게 0·bias 부호는 sector_strength 가 소유, w 는 크기만). ±양방향은 _sector_bias 내부.
        for _sn, _sv in (("w_sector", self.w_sector), ("sector_cap", self.sector_cap)):
            if not (math.isfinite(_sv) and _sv >= 0):
                raise ValueError(f"ManageParams.{_sn} must be finite >= 0, got {_sv!r}")
        if not (math.isfinite(self.catalyst_severity_scale) and self.catalyst_severity_scale > 0):
            raise ValueError(
                "ManageParams.catalyst_severity_scale must be finite > 0, got "
                f"{self.catalyst_severity_scale!r}"
            )
        # 슬라이스 C velocity catalyst 2노브: ExitForecastParams 검증 미러(boot fail-loud).
        if not (math.isfinite(self.velocity_catalyst_severity)
                and self.velocity_catalyst_severity >= 0):
            raise ValueError(
                "ManageParams.velocity_catalyst_severity must be finite >= 0, got "
                f"{self.velocity_catalyst_severity!r}"
            )
        if not (math.isfinite(self.velocity_catalyst_max_age_sec)
                and self.velocity_catalyst_max_age_sec > 0):
            raise ValueError(
                "ManageParams.velocity_catalyst_max_age_sec must be finite > 0, got "
                f"{self.velocity_catalyst_max_age_sec!r}"
            )
        if not (math.isfinite(self.interpretation_catalyst_max)
                and self.interpretation_catalyst_max >= 0):
            raise ValueError(
                "ManageParams.interpretation_catalyst_max must be finite >= 0, got "
                f"{self.interpretation_catalyst_max!r}"
            )
        if type(self.interpretation_add_veto_enabled) is not bool:
            raise ValueError(
                "ManageParams.interpretation_add_veto_enabled must be a bool, got "
                f"{self.interpretation_add_veto_enabled!r}"
            )
        # M-9 부분 손절: enabled 는 bool, trigger_frac·frac 은 (0, 1) 개구간(경계 무의미 — 위 주석 참조).
        # fail-loud(P3-1 env fail-loud 동형). risk_cut_enabled=False(기본)여도 값은 검증(오설정 조기 표면화).
        if type(self.risk_cut_enabled) is not bool:
            raise ValueError(
                f"ManageParams.risk_cut_enabled must be a bool, got {self.risk_cut_enabled!r}"
            )
        if not (math.isfinite(self.risk_cut_trigger_frac) and 0.0 < self.risk_cut_trigger_frac < 1.0):
            raise ValueError(
                f"ManageParams.risk_cut_trigger_frac must be in (0, 1), got {self.risk_cut_trigger_frac!r}"
            )
        if not (math.isfinite(self.risk_cut_frac) and 0.0 < self.risk_cut_frac < 1.0):
            raise ValueError(
                f"ManageParams.risk_cut_frac must be in (0, 1), got {self.risk_cut_frac!r}"
            )
        # M-L3 RUNNER 구조 트레일 buffer: finite >= 0(0 = 스윙 저 정확히·음수 = 스윙 저 위로 버퍼 = 무의미).
        # enabled=True(기본)여도 값 검증(오설정 조기 표면화). fail-loud(P3-1 env fail-loud 동형).
        if type(self.runner_structure_trail_enabled) is not bool:
            raise ValueError(
                "ManageParams.runner_structure_trail_enabled must be a bool, got "
                f"{self.runner_structure_trail_enabled!r}"
            )
        if not (math.isfinite(self.runner_structure_buffer_atr_mult)
                and self.runner_structure_buffer_atr_mult >= 0):
            raise ValueError(
                "ManageParams.runner_structure_buffer_atr_mult must be a finite number >= 0, got "
                f"{self.runner_structure_buffer_atr_mult!r}"
            )
        # W2-1 구조 트레일 arm: finite >= 0(0 = 문턱 없음 = 구거동·음수 = 의미 없음). enabled=True(기본)
        # 여도 값 검증(오설정 조기 표면화·fail-loud).
        if not (math.isfinite(self.structure_lo_raise_arm_r)
                and self.structure_lo_raise_arm_r >= 0):
            raise ValueError(
                "ManageParams.structure_lo_raise_arm_r must be a finite number >= 0, got "
                f"{self.structure_lo_raise_arm_r!r}"
            )
        # T-2 tp1_anchor: 허용값 {"r_multiple","structure_target"} 만(P3-1 env fail-loud 동형). 오타 env 를
        # 조용히 기본으로 흡수하면 owner 의도(구조-앵커 켜기)가 무음 무효화되므로 fail-closed.
        if self.tp1_anchor not in _TP1_ANCHOR_MODES:
            raise ValueError(
                f"ManageParams.tp1_anchor must be one of {sorted(_TP1_ANCHOR_MODES)}, "
                f"got {self.tp1_anchor!r}"
            )


@dataclass(frozen=True)
class Position:
    """Immutable snapshot of an open (or just-closed) long position."""

    run_id: str
    symbol: str
    entry_price: float
    initial_stop: float
    per_share_risk: float  # entry_price - initial_stop, > 0 (long-only)
    qty_initial: int
    qty_open: int
    current_stop: float
    high_water_price: float
    state: PositionState
    # P1(flow/13 S00): 이 포지션을 연 전략 id(STRATEGY_REGISTRY·예 "S04_swing_breakout"). None = 미상(구
    # 포지션/미배선 경로) — P4 전략별 관리 오버라이드의 조인 키(None=글로벌 ManageParams).
    strategy_id: str | None = None
    # S0D-D1(flow/13, 2026-07-03): 선제 손절 기준 구조(지지) 레벨 — 진입 시점 동결(stop_source 레벨·
    # 예 orb_low). 이 레벨을 확정 이탈하면 실제 스톱(레벨-버퍼) 前 선제 청산. None = 미적용(구조 스톱
    # 아닌 전략·구 포지션). initial_stop 과 별개(stop 은 레벨-버퍼, structure_lo 는 레벨 자체).
    structure_lo: float | None = None
    # M-4 피라미딩(불타기, flow/13 S0D §4 M-4) — add-to-winner 상태. add 마다 qty_added_total += add_qty·
    # pyramid_count += 1·last_add_qty = add_qty. 기본 0 = 미피라미딩(구 포지션·비피라미딩 전략과 byte-동일).
    qty_added_total: int = 0    # 전 추가 leg 누적 수량(qty_open <= qty_initial + qty_added_total 불변식)
    pyramid_count: int = 0      # 지금까지 실행된 추가 횟수(pyramid_max_adds 소진 판정)
    last_add_qty: int = 0       # 직전 추가 leg 수량(다음 add_qty = last_add_qty x ratio). 0 = 아직 추가 없음
    # 총 1R 리스크(원화)의 고정 분모 — 첫 추가 시점에 원 진입 값(qty_initial x (entry - initial_stop))으로
    # 동결한다. add 시 entry_price 는 cum-VWAP 로 상향되고 initial_stop 은 신규 스탑으로 재앵커(Position 계약
    # per_share_risk == entry - initial_stop 유지·TP target R geometry 갱신)되므로, 총-1R 캡은 이 두 값에서
    # 파생할 수 없어 별도 스칼라로 동결해야 한다. None = 미설정 → qty_initial x (entry - initial_stop) 폴백
    # (비피라미딩·구 포지션 = 원 진입 그대로이므로 값 동일 = byte-identical).
    total_1r_frozen: float | None = None
    # M-2 트레일 Chandelier-근사(flow/13 S0D §4 M-2 · research/03 E2 §5-2) — 진입 시점 일봉 ATR 동결값
    # (결정론·look-ahead-safe). RUNNER trail_stop 이 max(fixed-R, high_water - chandelier_multxatr_at_entry)
    # 로 결합할 때만 소비. None = 미스탬프(구 포지션·live 미배선) → chandelier 항 미평가 → 기존 fixed-R
    # 트레일과 byte-identical. add(피라미딩) 후에도 재계산 금지(진입 시점 값 동결·결정론).
    atr_at_entry: float | None = None
    # M-9 부분 손절(flow/13 S0D §4 M-9) — 1회 한정 플래그(risk-cut 이 이미 실행됐나). manage() 가 이 값이
    # False 일 때만 PARTIAL_RISK_CUT 을 제안하고, 집행층이 축소 leg 체결 후 True 로 재구성한다(1회 한정).
    # 기본 False = 미실행(구 포지션·비-risk-cut 전략과 byte-동일·라운드트립 graceful).
    risk_cut_done: bool = False
    # T-2 target-앵커 TP1(flow/13 S0D §3 T-2 · research/03 E2 §3-1[structure target 1순위]/§3-4[구조 target 을
    # R 로 검증]) — 진입 시점 candidate scenario_target(진입 위 최근접 저항 존) 동결. tp1_anchor=="structure_target"
    # 일 때만 소비: TP1 발동가 = min(entry + tp1_r*R, target_at_entry) → 구조 목표가 더 가까우면 거기서 익절.
    # None = 미스탬프(구 포지션·live 미배선·신고가 트레일 모드 target 부재) → r_multiple 폴백(fail-open·byte-불변).
    # 방향 검증(> entry)은 __post_init__ 이 아닌 소비 시점 가드에서 한다: 진입 체결가가 scan-time entry 와 달라
    # target <= fill 인 degenerate 가 정상 발생(그 경우도 폴백)이라 여기선 finite>0 만 검증(과잉 fail-loud 회피).
    # add(피라미딩)/leg rebuild 후에도 replace 로 자동 보존(진입 시점 값 동결·결정론·M-2 atr_at_entry 동형).
    target_at_entry: float | None = None
    # M-excursions(2026-07-14): 보유 중 관측 최저가(running low) — high_water_price 의 대칭 측정축.
    # **measurement-only**(manage 판정 소비 0 — low_water 는 어떤 결정에도 안 들어감). 청산 시 MAE/full
    # Excursions(MFE from high_water·MAE from low_water) 산출용 = owner "승자 반납 vs 죽은 셋업" 진단.
    # None = 미추적(구 포지션·미배선 경로) → MAE None(honest·excursions None 유지). 진입 시 fill 가로 init·
    # 매 tick min(prev, price) 갱신(caller-side·position_manager 무접촉). raise-only 등 불변식과 무관.
    low_water_price: float | None = None
    # 진입 시점 지평 태그("SWING"/"ACCUMULATE" — `STRATEGY.md` §1 지평 태그). None=미상.
    style_at_entry: str | None = None
    # STR-16: **진입 거래일**(``YYYY-MM-DD`` KST). 보유 거래일 수의 기준점 — 체결 시 1회 각인되고
    # 그 뒤 불변(leg2·피라미딩이 덮어쓰지 않는다: 보유 지평의 시작은 최초 진입이다). 시나리오
    # 원장의 같은 이름 필드(``ScenarioRecord.entry_trading_date``)와 같은 계약. None = 미스탬프
    # (구 포지션·미배선 경로) → ``trading_days_held`` 도 None → 보유 상한 미발화(honest).
    entry_trading_date: str | None = None
    # P-RS-day-b: 진입 시점 ORB 동결(후보 key_levels). 단타 당일 구조 재판정 입력.
    # None = 미스탬프(구 포지션·ORB 미생산). finite>0 만 스탬프(소비 측 _pos 가드).
    orb_low: float | None = None
    orb_high: float | None = None
    # D-016: one bot position belongs to exactly one originating scenario revision and its bars.
    # Legacy/manual positions omit all three; partial lineage is contract corruption.
    originating_scenario_id: str | None = None
    originating_scenario_revision: str | None = None
    bar_revision: str | None = None
    # Journal trade identity is the entry order ID, not the runner boot/run ID.  Legacy positions
    # may omit it and surface their trade movie as MISSING; new live fills must stamp it.
    journal_trade_id: str | None = None

    def __post_init__(self) -> None:
        if self.journal_trade_id is not None and not self.journal_trade_id.strip():
            raise PositionError("journal_trade_id must be non-empty when present")
        lineage = (
            self.originating_scenario_id,
            self.originating_scenario_revision,
            self.bar_revision,
        )
        if any(value is not None for value in lineage) and not all(
            isinstance(value, str) and value.strip() for value in lineage
        ):
            raise PositionError(
                "originating_scenario_id/revision/bar_revision must be all present or all absent"
            )
        for name, val in (
            ("entry_price", self.entry_price), ("initial_stop", self.initial_stop),
            ("per_share_risk", self.per_share_risk), ("current_stop", self.current_stop),
            ("high_water_price", self.high_water_price),
        ):
            if not math.isfinite(val):
                raise PositionError(f"{name} must be finite, got {val!r}")
        if self.per_share_risk <= 0:
            raise PositionError(f"per_share_risk must be > 0, got {self.per_share_risk}")
        if self.initial_stop >= self.entry_price:
            raise PositionError("long initial_stop must be below entry_price")
        # per_share_risk MUST equal entry_price - initial_stop. The field arrives independently
        # of entry/stop, so a Phase-5 loop that builds a Position from a fill but copies the
        # pre-fill decision.per_share_risk (fill_price != decision.entry_price under slippage or
        # a pullback limit) would silently corrupt every R-anchored target (TP = entry + k*R,
        # trail = high_water - k*R). Make that mismatch a loud error at construction.
        if not math.isclose(
            self.per_share_risk, self.entry_price - self.initial_stop, rel_tol=1e-9, abs_tol=1e-9
        ):
            raise PositionError(
                "per_share_risk must equal entry_price - initial_stop "
                f"({self.entry_price - self.initial_stop}), got {self.per_share_risk} "
                "-- rebuild the Position from the actual fill_price, do not copy the pre-fill R"
            )
        if self.current_stop < self.initial_stop:
            raise PositionError("current_stop below initial_stop violates raise-only rule")
        # R2-c 검수 F3(2026-07-06): arm_breakeven 의 mfe_r=(high_water-entry)/r 가 음수면 매 틱
        # fail-loud(재시작 루프化) — 도달 가능한 전 구축 경로는 high_water>=entry(생성 시 fill 가·
        # blend max)이므로 위반 = 손상/수기편집 영속 상태. boot 에서 즉시 잡는다(corrupt fail-loud 정합).
        if self.high_water_price < self.entry_price:
            raise PositionError(
                f"high_water_price ({self.high_water_price}) below entry_price "
                f"({self.entry_price}) — corrupt persisted state"
            )
        # M-4 피라미딩: qty_added_total/pyramid_count/last_add_qty 는 int>=0(bool footgun 배제). 불변식은
        # qty_open <= qty_initial + qty_added_total (add 로 open 이 초기 초과 가능·구 포지션은 added=0 이라
        # 기존 qty_open<=qty_initial 로 붕괴 = byte-identical). last_add_qty>0 이면 pyramid_count>=1(추가가
        # 있어야 직전 add leg 이 있음)·역도 성립(count>=1 이면 마지막 add 가 존재).
        for _qn, _qv in (
            ("qty_added_total", self.qty_added_total), ("pyramid_count", self.pyramid_count),
            ("last_add_qty", self.last_add_qty),
        ):
            if type(_qv) is bool or not isinstance(_qv, int) or _qv < 0:
                raise PositionError(f"{_qn} must be an int >= 0, got {_qv!r}")
        if self.qty_open < 0 or self.qty_initial < 1 or self.qty_open > self.qty_initial + self.qty_added_total:
            raise PositionError(
                f"bad qty: open={self.qty_open} initial={self.qty_initial} "
                f"added_total={self.qty_added_total}"
            )
        if (self.pyramid_count >= 1) != (self.last_add_qty >= 1):
            raise PositionError(
                f"pyramid_count ({self.pyramid_count}) and last_add_qty ({self.last_add_qty}) "
                "must agree: a completed add implies a last add leg and vice versa"
            )
        # total_1r_frozen(총 1R 분모 동결) — 설정 시 finite > 0. 미설정(None)=원 진입 파생 폴백.
        if self.total_1r_frozen is not None and not (
            math.isfinite(self.total_1r_frozen) and self.total_1r_frozen > 0
        ):
            raise PositionError(
                f"total_1r_frozen must be a finite number > 0 or None, got {self.total_1r_frozen!r}"
            )
        # M-2 atr_at_entry(트레일 Chandelier 앵커) — 설정 시 finite > 0. 미설정(None)=chandelier 미평가.
        if self.atr_at_entry is not None and not (
            math.isfinite(self.atr_at_entry) and self.atr_at_entry > 0
        ):
            raise PositionError(
                f"atr_at_entry must be a finite number > 0 or None, got {self.atr_at_entry!r}"
            )
        # M-9 risk_cut_done: bool(1회 한정 플래그). int/기타 = fail-loud(bool footgun 배제).
        if type(self.risk_cut_done) is not bool:
            raise PositionError(f"risk_cut_done must be a bool, got {self.risk_cut_done!r}")
        # T-2 target_at_entry(target-앵커 TP1) — 설정 시 finite > 0(양수 가격). 미설정(None)=r_multiple 폴백.
        # 방향(> entry) 검증은 소비 시점 가드가 담당(진입 체결가가 scan entry 와 달라 target<=fill degenerate 정상).
        if self.target_at_entry is not None and not (
            math.isfinite(self.target_at_entry) and self.target_at_entry > 0
        ):
            raise PositionError(
                f"target_at_entry must be a finite number > 0 or None, got {self.target_at_entry!r}"
            )
        # M-excursions: low_water_price(running low) — finite>0 or None. high_water 와 달리 entry 하한
        # 검증 없음(running low 는 entry 아래로 정상 하락). measurement-only(불변식 무관).
        if self.low_water_price is not None and not (
            math.isfinite(self.low_water_price) and self.low_water_price > 0
        ):
            raise PositionError(
                f"low_water_price must be a finite number > 0 or None, got {self.low_water_price!r}"
            )

    @property
    def total_1r_krw(self) -> float:
        """총 1R 리스크(원화·add 불변). 피라미딩 시작 시 원 진입값으로 동결(total_1r_frozen)·미설정이면
        현 필드에서 파생(qty_initial x (entry - initial_stop)) = 비피라미딩·구 포지션의 원 1R 과 동일."""
        if self.total_1r_frozen is not None:
            return self.total_1r_frozen
        return self.qty_initial * (self.entry_price - self.initial_stop)


@dataclass(frozen=True)
class ManageContext:
    """One evaluation tick for an open position."""

    last_price: float
    data_ok: bool = True  # False = stale/corrupt feed -> do not act on this price
    # M-7 time-stop 입력. 진입 후 완료 세션(봉) 수 — caller(shadow)가 관측 trading_date 기준 산출.
    # None = 미배선(live 경로) → compute_time_stop 이 REASON_NO_HOLDING_DATA 로 HOLD(절대 유령 청산
    # 안 함, time_stop.py None-계약). manage() 는 mfe_r 을 Position(high_water/entry/R)에서 자체 산출.
    bars_held: int | None = None
    # STR-16 보유 상한 입력. **거래일** 기준 보유 일수 = ``kr_calendar.trading_days_between("KR",
    # position.entry_trading_date, 오늘 거래일)`` (진입 당일 = 0). caller-computed(decider fetch 0).
    # None = 미상(진입 거래일 미스탬프·XKRX 캘린더 미탑재) → 보유 상한 분기 **미발화**. bars_held
    # (완료 관측 세션 수)와 다른 축이다: bars_held 는 "봇이 실제로 본 세션", 이건 "시장이 연 세션".
    trading_days_held: int | None = None
    # ── 다요인 exit-forecast 축 입력(flow_V2/manage/plan.md §4) ────────────────────────────────
    # 순수 decider 의 결정면을 얇은 price/data_ok/bars_held 에서 4 무상관 축으로 넓히는 caller-computed
    # 입력. **red line 보존**: decider 는 이 값들을 소비만 할 뿐 절대 fetch 하지 않는다(feed/IO 무접촉) —
    # caller(shadow consider_manage_key · live _manage_position)가 이미 손에 쥔 값을 넘긴다. 전부 None
    # 기본값 = 축 부재 → exit_forecast 가 그 축을 중립(0 기여)으로 처리 → forecast 미배선 경로/구 호출부/
    # 테스트에서 기존 거동 byte-identical. None-계약은 bars_held(위)와 동형(honest degradation·유령 신호 0).
    rvol: float | None = None          # ③거래량: 당일 상대거래량(get_rvol). None=미조달
    rsi: float | None = None           # ②모멘텀: Wilder RSI(완료봉 piggyback·[0,100]). None=바 부족/미조달
    vwap: float | None = None          # ①구조: 당일 VWAP(snapshot.vwap). None=미조달
    day_high: float | None = None      # ①구조: 당일 고가(snapshot.day_high). None=미조달
    day_low: float | None = None       # ①구조: 당일 저가(snapshot.day_low). None=미조달
    # ④레짐 축: KospiRegimeState value("bull"/"sideways"/"bear"). None=미분류(264봉 미충족/미배선) →
    # regime 가산 bias 0(중립) 로 graceful degrade(레짐 warmup 을 기다리지 않고 forecast 작동). 레짐은
    # **가산 bias**(승수 아님) — 부호 forecast 에 곱은 비대칭 오류라 교정(exit_forecast.py `_regime_bias`).
    regime_state: str | None = None
    # M-U6 thesis-invalidation 채널(forecast 급감 입력 — 자동 soft-exit 아님).
    # anticipatory_below_streak: 직전 틱까지 누적 이탈 연속수(caller 영속 상태). None=미배선.
    anticipatory_below_streak: int | None = None
    # anticipatory_confirm_polls: 선제손절 확정 문턱(progress = streak/confirm). prior 3.
    anticipatory_confirm_polls: int = 3
    # P-RS 이중축:
    # · pattern_snapshot = 스윙 홀딩용 **완료 일봉** 차트패턴(reeval_patterns). None=일봉 축 inert.
    # · 단타/당일 축 = day_low/high·vwap + 아래 ORB/분봉 스윙(decider 가 reeval_intraday_structure).
    # 승격(#20)과 무관. decider fetch 0.
    pattern_snapshot: Any = None  # PatternReevalSnapshot | None
    # 진입 동결 ORB(provenance) 또는 라이브 재산출. None=ORB 후보 제외.
    orb_low: float | None = None
    orb_high: float | None = None
    # 분봉 완료 스윙 저(compute_intraday_swing_low). None=미배선(추가 fetch 없이 day/vwap/ORB 만).
    live_swing_low: float | None = None
    # A2(2026-07-17): DART 호재 공시 severity(assessment.best_positive.severity∈[0,+30]·자사주+30/
    # 공급계약+20/무상증자+10). exit_forecast 가 catalyst_bias(≥0 only·ADD 쪽으로만)로 소비 —
    # thesis_invalidation(≤0)의 양성 거울. **decider fetch 0**: caller(shadow/order/observe 관리 패스)가
    # 이미 폴링한 NewsDisclosureMonitor.check() 결과를 넘긴다(추가 콜 0). None=미배선/호재 없음 → 무기여
    # (byte-identical). 음성 공시(worst)는 별경로(악재 공시 청산 = Rust stock-strategy disclosure) — 여긴 호재만.
    positive_catalyst_severity: float | None = None
    # 슬라이스 A(2026-07-18·상황인지 컨텍스트): 종목 섹터의 **상대 RS 강도** 정규화값 ∈ [-1,1]
    # (강섹터 +1·약섹터 -1·중앙 0). exit_forecast 가 sector_bias(±·eff 만·action_ok 불변)로 소비 —
    # regime_state 와 직교(시장중립 RS·시장 전체 flow 배제). **decider fetch 0**: caller 가 이미 손에
    # 쥔 SectorRsLookup 결과를 정규화해 넘긴다(추가 콜 0·catalyst 동형). None=미배선/비분류 종목 →
    # sector_bias 0(byte-identical·regime None 동형 graceful).
    sector_strength: float | None = None
    # 슬라이스 C(2026-07-19·상황인지 컨텍스트 §5-C): 뉴스 velocity surge raw 사실 2종 — caller 가
    # 보유 심볼의 candidate 에서 추출해 넘긴다(NEWS_VELOCITY_SURGE engine_vote 유무 + key_levels.
    # catalyst_age_sec 스캔시점 기사 나이·초). severity 매핑·DART 와의 OR(=max) join 은 exit_forecast
    # _catalyst_bias 가 단일 수행(knob = ExitForecastParams.velocity_catalyst_*·caller 는 사실만).
    # **decider fetch 0**(candidate 기운반·추가 콜 0). surge False/age None = 무기여(byte-identical).
    # 신선도(age ≤ 상한)는 decider 가 판정 — age 미상 = 검증 불가 = 무기여(보수측).
    news_velocity_surge: bool = False
    news_catalyst_age_sec: float | None = None
    # D-1(2026-07-19·owner 승인): LLM 해석의 종목별 호재성 severity ∈ [0,1](caller 가
    # interpretation_brief.load_severity_map 에서 보유 심볼 조회·추가 콜 0). decider 가
    # x interpretation_catalyst_max(prior 5 = velocity 10 열위 — LLM 신뢰 하위) 후 catalyst OR=max
    # 합류(≥0 only·EXIT 불생성·min_axes 불변·천장 불변). None = 무기여(byte-inert).
    interpretation_catalyst_severity: float | None = None
    # D-2(owner 승인): LLM 해석의 불타기 보류 권고(시장 수준 bool·caller 가 load_add_caution 조회).
    # _maybe_pyramid 가 veto-only 소비(ADD 제안만 보류 — 청산/스탑/TP 무접촉 = 위험 감소 단방향).
    # False = 기존 거동 byte-identical. 게이트 = ManageParams.interpretation_add_veto_enabled.
    interpretation_add_caution: bool = False


@dataclass(frozen=True)
class ManageAlternative:
    """One action gate that was actually evaluated but did not win this tick."""

    decision_key: str
    proposed_action: PositionAction
    rejection_reason: str
    facts: dict[str, Any] = field(default_factory=dict)

    def to_dict(self) -> dict[str, Any]:
        return {
            "decision_key": self.decision_key,
            "proposed_action": self.proposed_action.value,
            "rejection_reason": self.rejection_reason,
            "facts": dict(self.facts),
        }


@dataclass(frozen=True)
class ManageResult:
    """The decision for one tick. The loop applies it: sells exit_qty via the broker,
    then rebuilds the next Position from new_* fields."""

    run_id: str
    evaluated_at_utc: str
    symbol: str
    action: PositionAction
    reason: str
    exit_qty: int          # shares to sell this tick (0 unless PARTIAL/FULL_EXIT)
    exit_price: float | None
    new_stop_loss: float
    new_qty_open: int
    new_high_water: float
    new_state: PositionState
    # M-4 피라미딩: ADD 액션일 때만 > 0 (추가 매수 수량). 다른 액션은 0 (add 없음). new_qty_open 은 ADD
    # 여도 이 틱에 즉시 갱신하지 않는다(집행이 별도 leg 체결로 qty 를 늘림·PARTIAL_EXIT 의 deferred 와 대칭).
    add_qty: int = 0
    # RESCENARIO 시 패턴 재매핑 strategy_id. None = 변경 없음.
    new_strategy_id: str | None = None
    # P-RS: RESCENARIO 시 target/structure 상향(None=해당 필드 무변경).
    new_target_at_entry: float | None = None
    new_structure_lo: float | None = None
    # 슬라이스 D(상황인지 컨텍스트 §5-D·표시 전용): 이 판정이 **실소비한** exit_forecast attribution
    # (lean·score·n_axes·regime/thesis/catalyst/sector bias). 대시보드 reasoning trace 의 유일 소스 —
    # 표면에서 재계산 금지(surface = 코어의 투영·없는 사실 생성 금지 red line 집행). forecast 미계산
    # (전 conviction 기능 off) = None. 결정 로직은 이 필드를 절대 소비하지 않는다(관측 부산물).
    forecast_trace: dict[str, Any] | None = None
    # 실제 평가했으나 선택되지 않은 관리 대안. 조기 반환 뒤의 미평가 분기는 포함하지 않는다.
    reviewed_alternatives: tuple[ManageAlternative, ...] = ()
    # STR-19(대표님 2026-09-15 "왜 그랬는지 사유가 기록되어야 해"): **이 분기가 실제로 소비한 숫자**.
    # 집행층(shadow/live)이 원장 이벤트에 그대로 실어 표면이 문장으로 렌더한다
    # (``stockbot/shared/contracts/event_reasons.render_reason``). 여기서 나르지 않으면 집행층이
    # 같은 공식을 다시 계산해야 하고(이원화) 원장 숫자와 판정 숫자가 갈린다. 결정 로직은 이 필드를
    # 소비하지 않는다(관측 부산물). 숫자가 없는 분기(hold 등)는 빈 dict.
    reason_facts: Mapping[str, float] = field(default_factory=dict)

    def to_dict(self) -> dict[str, Any]:
        return {
            "run_id": self.run_id,
            "evaluated_at_utc": self.evaluated_at_utc,
            "symbol": self.symbol,
            "action": self.action.value,
            "reason": self.reason,
            "exit_qty": self.exit_qty,
            "exit_price": self.exit_price,
            "new_stop_loss": self.new_stop_loss,
            "new_qty_open": self.new_qty_open,
            "new_high_water": self.new_high_water,
            "new_state": self.new_state.value,
            "add_qty": self.add_qty,
            "new_strategy_id": self.new_strategy_id,
            "new_target_at_entry": self.new_target_at_entry,
            "new_structure_lo": self.new_structure_lo,
            "forecast_trace": self.forecast_trace,
            "reason_facts": dict(self.reason_facts),
            "decision": {
                "selected_action": self.action.value,
                "selected_reason": self.reason,
                "reviewed_alternatives": [x.to_dict() for x in self.reviewed_alternatives],
            },
        }


def load_manage_params(settings) -> ManageParams:
    """SAME-env 계약 노브 → ManageParams (O-7 2단계 공유 로더 — 양 루프 유일 파싱 지점).

    구 order/observe main 이 같은 28필드 빌드를 두 벌 인라인해 키/기본값 드리프트 표면이었다
    (동일성은 test_env_parity 가 잠갔었고, 이 로더가 표면 자체를 제거). ⚠️ **RISK_CUT_* 3필드는
    의도적 제외**: live 는 risk_cut_done 영속이 미배선이라(PLAN Phase L 잔여) env 승계 시 재기동
    재컷 위험(§3-J) — shadow(observe main)만 replace() 오버레이로 얹는다. 값 검증(fail-loud)은
    ManageParams.__post_init__ 소관.
    """
    d = ManageParams()
    return ManageParams(
        tp1_r=settings.get_float("TP1_R", d.tp1_r),
        tp1_fraction=settings.get_float("TP1_FRACTION", d.tp1_fraction),
        tp2_r=settings.get_float("TP2_R", d.tp2_r),
        tp2_fraction=settings.get_float("TP2_FRACTION", d.tp2_fraction),
        trail_r=settings.get_float("TRAIL_R", d.trail_r),
        # M-2 Chandelier(prior 3.0 = StockCharts 22/3) — `or 3.0` 은 기본 None 가드(구 빌드 표기 승계).
        chandelier_mult=settings.get_float("TRAIL_CHANDELIER_MULT", d.chandelier_mult or 3.0),
        arm_r=settings.get_float("ARM_R", d.arm_r),
        lock_r=settings.get_float("LOCK_R", d.lock_r),
        giveback_arm_r=settings.get_float("GIVEBACK_ARM_R", d.giveback_arm_r),
        giveback_frac=settings.get_float("GIVEBACK_FRAC", d.giveback_frac),
        time_stop_stall_bars=settings.get_int("TIME_STOP_STALL_BARS", d.time_stop_stall_bars),
        time_stop_min_mfe_r=settings.get_float("TIME_STOP_MIN_MFE_R", d.time_stop_min_mfe_r),
        # STR-16 보유 상한(거래일). 0 = off.
        holding_limit_trading_days=settings.get_int(
            "HOLDING_LIMIT_TRADING_DAYS", d.holding_limit_trading_days
        ),
        # W2-1: 구조 트레일 arm 문턱(ON/OFF 실험 축 — 이 키가 바뀌면 public_config_hash 가 바뀌어
        # policy_version/policy_trial_id 로 코호트가 갈린다 = 저널 원장에 arm 신원이 자동 각인).
        structure_lo_raise_arm_r=settings.get_float(
            "STRUCTURE_LO_RAISE_ARM_R", d.structure_lo_raise_arm_r),
        pyramid_max_adds=settings.get_int("PYRAMID_MAX_ADDS", d.pyramid_max_adds),
        pyramid_size_ratio=settings.get_float("PYRAMID_SIZE_RATIO", d.pyramid_size_ratio),
        pyramid_arm_r=settings.get_float("PYRAMID_ARM_R", d.pyramid_arm_r),
        pyramid_conviction_gated=settings.get_bool(
            "PYRAMID_CONVICTION_GATED", d.pyramid_conviction_gated),
        pyramid_conviction_add_thr=settings.get_float(
            "PYRAMID_CONVICTION_ADD_THR", d.pyramid_conviction_add_thr),
        catalyst_conviction_enabled=settings.get_bool(
            "CATALYST_CONVICTION_ENABLED", d.catalyst_conviction_enabled),
        w_catalyst=settings.get_float("CATALYST_W", d.w_catalyst),
        catalyst_cap=settings.get_float("CATALYST_CAP", d.catalyst_cap),
        w_sector=settings.get_float("SECTOR_BIAS_W", d.w_sector),
        sector_cap=settings.get_float("SECTOR_BIAS_CAP", d.sector_cap),
        velocity_catalyst_severity=settings.get_float(
            "VELOCITY_CATALYST_SEVERITY", d.velocity_catalyst_severity),
        velocity_catalyst_max_age_sec=settings.get_float(
            "VELOCITY_CATALYST_MAX_AGE_SEC", d.velocity_catalyst_max_age_sec),
        interpretation_catalyst_max=settings.get_float(
            "INTERPRETATION_CATALYST_MAX", d.interpretation_catalyst_max),
        interpretation_add_veto_enabled=settings.get_bool(
            "INTERPRETATION_ADD_VETO_ENABLED", d.interpretation_add_veto_enabled),
        catalyst_severity_scale=settings.get_float(
            "CATALYST_SEVERITY_SCALE", d.catalyst_severity_scale),
        tp1_anchor=settings.get("TP1_ANCHOR", d.tp1_anchor),
    )
