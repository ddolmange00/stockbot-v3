"""StrategySpec — 전략 1급 선언 단위 + 레지스트리 (flow/13_strategies S00 P1, overlay).

전략 = playbook 묶음에 신설 축(enabled·전략별 관리/사이징 오버라이드)을 싣는 선언 1개.
기존 트리거/activation/시나리오 테이블(watcher._PLAYBOOK_SPEC·activation_policy 등)은 **무접촉**
(overlay — 테이블 통합 파생은 Phase B에서 점진). `archetype` 은 watcher 스펙과 동일 어휘
(BREAKOUT/RECLAIM/PULLBACK — 드리프트 가드 테스트가 watcher 와 일치 강제)이며 P3 레짐x전략
소프트 가중의 조인 키다.

enabled 기본 = **true** (대표님 2026-07-02 — shadow 는 실자본이 아님·매매를 실제로 돌려 데이터를
쌓는다). false 는 성과 부진 전략을 일시 격리·수리하는 스위치로만: env ``STRATEGY_DISABLED``
(콤마 구분 strategy_id·SCAN_DISABLED_ENGINES 동형)가 **진입만** 차단하고 보유 포지션 관리/청산은
계속된다(격리 = 신규 진입 차단, 강제 청산 아님).
"""
from __future__ import annotations

import math
from collections.abc import Sequence
from dataclasses import dataclass
from itertools import pairwise

# 런타임 import(S04 manage 오버라이드가 레지스트리에서 ManageParams 를 구성·2026-07-05).
# 순환 절단은 position_manager 쪽이 모듈-객체 참조(from trade.strategy import strategy_spec)로 담당 —
# trade.manage.__init__ 이 models 를 position_manager 보다 먼저 import 하므로 이 라인은 양방향 안전.
from trade.manage.models import ManageParams
from trade.shared.contracts.candidate_schema import (
    PLAYBOOK_ORDER,
    PLAYBOOKS,
    THESIS_TYPES,
    CandidateItem,
)
from trade.shared.contracts.strategy_catalog import STRATEGY_CATALOG

# ③-b 복수 setup 순회: PLAYBOOK_ORDER canonical 위치 인덱스(결정론 정렬 키). 미등록 playbook 은
# len(PLAYBOOK_ORDER)(맨 뒤·2차 tiebreak=문자열)로 밀되 그 setup 만 아래에서 제외된다.
_PLAYBOOK_ORDER_IDX = {pb: i for i, pb in enumerate(PLAYBOOK_ORDER)}

_ARCHETYPES = frozenset({"BREAKOUT", "RECLAIM", "PULLBACK"})

# W2-S1(2026-07-17): situation = archetype 와 **직교**한 전략 성격 축(findings S-3·A-7). archetype 은
# 진입 기하(진입 앵커 소스 체인·watcher trigger)를 결정하는 어휘로 계속 쓰이고(불변), situation 은
# 목표(TP)·진입 게이트 성격을 지배한다 — 같은 archetype(PULLBACK) 안에서도 눌림(pullback_ladder)·
# 평균회귀(mean_revert)·스윕리클레임(sweep_reclaim)·추세지속(trend_continuation)이 서로 다른 TP·게이트를
# 가져야 하는데(크립토 04_scenario Goal §4.2/§16.2), archetype 하나로는 그 다양성이 소실됐다(TP 단일공장).
# 어휘는 8종 고정 — 전략 성격에 맞게 전수 배정(근거 불명확은 보수적 현행 성격 유지·날조 금지).
SITUATION_BREAKOUT_RETEST = "breakout_retest"        # 돌파 후 되돌림 재확인 = 러너(open upside)
SITUATION_PULLBACK_LADDER = "pullback_ladder"        # 추세 눌림 = 다음 저항 목표·사다리 진입
SITUATION_BOUNCE_RETEST = "bounce_retest"            # 레벨(VWAP 등) 반등 리클레임
SITUATION_SWEEP_RECLAIM = "sweep_reclaim"            # 지지 거짓이탈+리클레임(shakeout 트랩)
SITUATION_IMPULSE = "impulse"                        # 모멘텀 임펄스 추격 = measured-move 목표
SITUATION_MEAN_REVERT = "mean_revert"               # 평균회귀 = 반대 밴드(레인지 상단) 목표
SITUATION_TREND_CONTINUATION = "trend_continuation"  # 추세 지속 러너 = open upside 트레일
SITUATION_GAP_FILL = "gap_fill"                      # 갭 채움/지속
SITUATIONS = frozenset({
    SITUATION_BREAKOUT_RETEST, SITUATION_PULLBACK_LADDER, SITUATION_BOUNCE_RETEST,
    SITUATION_SWEEP_RECLAIM, SITUATION_IMPULSE, SITUATION_MEAN_REVERT,
    SITUATION_TREND_CONTINUATION, SITUATION_GAP_FILL,
})

# S0D-D0(flow/13, 2026-07-03): 손절을 구조 레벨 기반으로 배치할 때 참조할 KeyLevels 필드 화이트리스트
# (대표님 지시 [[feedback-dynamic-entry-exit-20260703]] — 하드코딩 ATR 단독 금지·구조가 1차 기준).
# 어휘 강제로 오타/미배선 필드를 boot fail-loud 로 차단.
# S0D Phase0 P0-1(2026-07-07): 전 전략에 무효화 레벨 stop_source 를 배선한다(감사 S1 — 6/9 전략이
# stop_source=None → tier-ATR fallback → 손절폭 22~44% 과대). breakout 계열은 돌파레벨 재이탈(resistance)
# 이 논지 무효화, pullback 계열은 지지 하단(support_zone_lo/support) 이탈이 무효화 → 화이트리스트에
# ``resistance`` 추가(나머지는 기존재). 근거 = research/03 E2 §1 진입유형별 무효화 레벨 표.
# S-U2(2026-07-14): intraday_swing_low = 진입 TF 구조 스탑(resolve_stop_source_level 이 단타 전략에
# 우선 소비). 화이트리스트에 등재해 향후 spec 이 stop_source 로 명시 선언해도 boot 검증 통과.
_STOP_SOURCES = frozenset(
    {"orb_low", "support_zone_lo", "support", "vwap", "prior_high", "resistance",
     "intraday_swing_low"}
)

# S-U2: intraday_swing_low 우선 대상 = **daily-scale** 구조 스탑(진입은 장중인데 스탑이 일봉 = -16~-37%
# 근본). orb_low·vwap 은 이미 진입 TF-native 무효화 레벨이라 제외(각 전략 고유 논지 보존·§3-K 과적용 방지).
_DAILY_SCALE_STOP_SOURCES = frozenset(
    {"support_zone_lo", "support", "prior_high", "resistance"}
)


@dataclass(frozen=True)
class StrategySpec:
    """전략 1개의 선언. ``manage``/``grade_risk_mult``/``stop_source`` = None 이면 글로벌 기본
    (오버라이드 0 = 기존 동작 byte-identical). 값 오버라이드는 각 전략 트랙(S01~)의 research/plan 을 거쳐 설정."""

    strategy_id: str                     # flow/13 카탈로그와 1:1 (예: "S01_orb")
    playbooks: tuple[str, ...]           # 이 전략이 소유한 playbook (PLAYBOOKS ⊆ 강제)
    archetype: str                       # BREAKOUT/RECLAIM/PULLBACK (watcher 와 드리프트 가드)
    # R1-③/F9(flow/13 §10, 2026-07-05): playbook→thesis_type 을 레지스트리 파생으로 흡수
    # (thesis_classifier._PLAYBOOK_THESIS 손편집 리터럴의 침묵 None 폴백 근본 해소). 이 값은
    # **base 의미** — votes-override(thesis_classifier._derive_thesis_type)가 최종 thesis 를 바꿀
    # 수 있음(의도된 설계 §10.4). archetype 검증과 동형(THESIS_TYPES ∈ 강제·default 없음).
    thesis_type: str                     # THESIS_TYPES ∈ (base — votes override 가 최종을 바꿀 수 있음)
    # W2-S1: situation ∈ SITUATIONS (archetype 직교 성격 축 — TP·게이트 지배). 필수(default 없음) =
    # 전 전략 전수 배정 강제(boot fail-loud — 신규 전략이 situation 누락 시 TypeError).
    situation: str
    enabled: bool = True                 # 기본 true — false = 격리·수리 중
    manage: ManageParams | None = None   # 전략별 관리 오버라이드 (P4 훅·None=글로벌)
    grade_risk_mult: dict[str, float] | None = None  # 전략별 등급 배수 오버라이드 (P2·None=공통)
    # S0D-D0: 이 전략의 손절 기준 구조 레벨(KeyLevels 필드명·∈ _STOP_SOURCES). None = 기존 tier
    # ATR 배수 스톱(byte-identical). 예: S01_orb="orb_low"(레인지 하단). 사이저가 구조-버퍼로 배치
    # (risk_sizer.size_long·버퍼가 곧 최소거리 보장자).
    stop_source: str | None = None
    # S01-Q2(flow/13, 2026-07-03): 단타 전략은 장마감 연속체결 종료(15:20) 직전 강제청산
    # (research S01-01 Q3: 15:19 하드컷·동시호가 반전 회피). 스윙/이벤트는 False(오버나이트 허용).
    eod_flatten: bool = False
    # R2(flow/13, 2026-07-03): 분산 테이블 흡수 — 이 전략(primary playbook)이 트리거·activation 되는 축을
    # 여기 단일 선언한다. 파생 함수(derive_watcher_spec/derive_scenario_geometry/derive_activation_by_playbook)가
    # watcher._PLAYBOOK_SPEC·thesis_classifier._SCENARIO_GEOMETRY·activation_policy.by_playbook 를 구축한다.
    # trigger_chain = watcher 가 트리거 레벨을 찾는 우선순위 소스 체인(첫 유한 양수 레벨 win). scanner scenario
    # geometry 는 라이브 ``snapshot.*`` 를 제거한 파생(스캐너에 시세 부재). archetype 이 이미 있으므로 여기엔
    # 소스 체인·activation 조건만 싣는다(값은 R2 이전 3테이블에서 verbatim 이식 — 행동 byte-identical).
    trigger_chain: tuple[str, ...] = ()
    activation_required: tuple[str, ...] = ()

    def __post_init__(self) -> None:
        if not self.strategy_id.strip():
            raise ValueError("StrategySpec.strategy_id must be non-empty")
        if not self.playbooks:
            raise ValueError(f"StrategySpec {self.strategy_id}: playbooks must be non-empty")
        unknown = set(self.playbooks) - PLAYBOOKS
        if unknown:
            raise ValueError(
                f"StrategySpec {self.strategy_id}: unknown playbooks {sorted(unknown)}"
            )
        if self.archetype not in _ARCHETYPES:
            raise ValueError(
                f"StrategySpec {self.strategy_id}: archetype {self.archetype!r} "
                f"not in {sorted(_ARCHETYPES)}"
            )
        if self.thesis_type not in THESIS_TYPES:
            raise ValueError(
                f"StrategySpec {self.strategy_id}: thesis_type {self.thesis_type!r} "
                f"not in {sorted(THESIS_TYPES)}"
            )
        if self.situation not in SITUATIONS:
            raise ValueError(
                f"StrategySpec {self.strategy_id}: situation {self.situation!r} "
                f"not in {sorted(SITUATIONS)}"
            )
        if self.stop_source is not None and self.stop_source not in _STOP_SOURCES:
            raise ValueError(
                f"StrategySpec {self.strategy_id}: stop_source {self.stop_source!r} "
                f"not in {sorted(_STOP_SOURCES)}"
            )
        # S04 슬라이스(2026-07-05): 오버라이드 값도 boot fail-loud — conviction 의 공통 prior 는
        # A>=B>=C 단조를 강제(ConvictionParams)하는데 spec override 는 검증이 없어 역전 dict 가
        # 침묵 통과하던 잠재 결함 폐쇄. 부분 dict 허용(명시 키끼리만 단조 검사·나머지는 공통 폴백).
        if self.grade_risk_mult is not None:
            _grades = ("A", "B", "C")
            bad_keys = set(self.grade_risk_mult) - set(_grades)
            if bad_keys:
                raise ValueError(
                    f"StrategySpec {self.strategy_id}: grade_risk_mult keys {sorted(bad_keys)} "
                    f"not in {list(_grades)}"
                )
            for g, v in self.grade_risk_mult.items():
                if not (isinstance(v, (int, float)) and math.isfinite(v) and v > 0):
                    raise ValueError(
                        f"StrategySpec {self.strategy_id}: grade_risk_mult[{g!r}]={v!r} "
                        "must be finite and > 0"
                    )
            _present = [g for g in _grades if g in self.grade_risk_mult]
            for hi, lo in pairwise(_present):
                if self.grade_risk_mult[hi] < self.grade_risk_mult[lo]:
                    raise ValueError(
                        f"StrategySpec {self.strategy_id}: grade_risk_mult must be "
                        f"monotonic A>=B>=C (got {hi}={self.grade_risk_mult[hi]} "
                        f"< {lo}={self.grade_risk_mult[lo]})"
                    )
        # manage 오버라이드는 ManageParams 가 필드별 검증하나 교차 제약(tp2>tp1)은 없음 — 여기서 강제
        # (역전 사다리 = TP2 가 TP1 보다 먼저 발화 불가·상태머신 의미 붕괴).
        if self.manage is not None and self.manage.tp2_r <= self.manage.tp1_r:
            raise ValueError(
                f"StrategySpec {self.strategy_id}: manage.tp2_r ({self.manage.tp2_r}) "
                f"must be > manage.tp1_r ({self.manage.tp1_r})"
            )


# 카탈로그 SSOT = flow/13_strategies/plan.md (S01~S08). playbook→전략 매핑은 유일해야
# 하며(아래 역인덱스가 중복 시 import 시점 fail-loud), 9개 playbook 전부가 정확히 한 전략에 속한다.
STRATEGY_REGISTRY: tuple[StrategySpec, ...] = (
    # 단타(intraday) 전략 = eod_flatten=True(15:19 하드컷). S03 은 단타/스윙 눌림을 분리(S01-Q2 결정):
    # 한 전략에 묶으면 단타 전용 규칙(EOD)을 못 실어서 → 의미상으로도 별개 전략.
    StrategySpec("S01_orb", ("INTRADAY_ORB",), "BREAKOUT", thesis_type="breakout_momentum_long",
                 situation=SITUATION_BREAKOUT_RETEST,  # ORB 돌파 = 러너(open upside)
                 stop_source="orb_low", eod_flatten=True,
                 trigger_chain=("orb_high",), activation_required=("orb_hold", "rvol_confirm")),
    # S02 prior(2026-07-05·근거 = S02_vwap_reclaim/research/01_manage_priors.md): 관리 = 지속형
    # (Zarattini&Aziz — VWAP 위 보유 유지 우위)·유일 차등 = tp1_fraction 0.5("절반 익절·잔량 트레일"
    # 실무 수렴). stop_source="vwap" = 구조 스톱(vwap-0.4ATR buffer=최소거리 보장자) + structure_lo 동결로
    # anticipatory(3연속 이탈+rvol)가 "종가 재이탈 청산"(3출처 수렴)의 근사 구현으로 활성.
    # 값 자체는 미검증 prior — shadow cohort 조정(원칙 G). kl.vwap 생산자 = intraday_vote stamp(동커밋).
    StrategySpec("S02_vwap_reclaim", ("INTRADAY_VWAP_RECLAIM",), "RECLAIM",
                 thesis_type="oversold_reversion_long",
                 situation=SITUATION_BOUNCE_RETEST,  # VWAP 위 재확보·리테스트 반등
                 eod_flatten=True,
                 manage=ManageParams(tp1_r=1.0, tp1_fraction=0.5,
                                     tp2_r=2.0, tp2_fraction=0.5, trail_r=1.0),
                 stop_source="vwap",
                 trigger_chain=("snapshot.vwap", "key_levels.vwap"), activation_required=("vwap_control",)),
    # S0D Phase0 P0-1: stop_source="support_zone_lo"(지지존 하단 = 눌림 무효화 레벨). None→tier-ATR
    # fallback(22~44% 과대)이던 것을 구조 스톱으로 배선. 레벨 부재 시 resolve_stop_source_level→None→
    # 기존 tier-ATR 폴백(byte-identical·stop_basis='atr_tier' 정직 각인 유지).
    StrategySpec("S03d_pullback_day", ("INTRADAY_PULLBACK_RETEST",), "PULLBACK",
                 thesis_type="pullback_to_support_long",
                 situation=SITUATION_PULLBACK_LADDER,  # 추세 눌림 = 다음 저항 목표
                 eod_flatten=True,
                 stop_source="support_zone_lo",
                 trigger_chain=("support",), activation_required=("level_respect",)),
    # S03s prior(2026-07-05·근거 = S03_pullback/research/01_manage_priors.md): 눌림 = 고승률·저RR
    # 평균회귀 프로파일(QS 82%/RR0.83·이익 첫 며칠 집중·6bar 후 손실 전환) → 빠른 다량 익절
    # (tp1 60%·tp2 1.5R — S04 러너 보존과 정반대·잔량 trail = "지지 위 유지" 조건부 러너 근사).
    # stop_source=None 유지(결정): 사다리=자체 plan_stop·단일 경로=watcher zone-floor 기작동·
    # 버퍼 실증 부재(0.3~0.5ATR 통설은 원문 대조 기각). 값 자체 미검증 prior — shadow 조정(원칙 G).
    # S03d 디텍터는 2026-07-06 신설(intraday_vote 자격 게이트 — S03_pullback/plan/02_s03d_detector.md).
    # S03d manage/stop 값은 emit 가동 후 후속 슬라이스(표본 후 S03s 평균회귀 프로파일 미러 여부 판단).
    # S0D Phase0 P0-1: stop_source="support_zone_lo"(지지존 하단·S03d 동형 눌림 무효화 레벨).
    StrategySpec("S03s_pullback_swing", ("SWING_PULLBACK_BUY",), "PULLBACK",
                 thesis_type="pullback_to_support_long",
                 situation=SITUATION_PULLBACK_LADDER,  # 스윙 눌림 = 다음 저항 목표
                 manage=ManageParams(tp1_r=1.0, tp1_fraction=0.6,
                                     tp2_r=1.5, tp2_fraction=0.5, trail_r=1.0),
                 stop_source="support_zone_lo",
                 trigger_chain=("support",), activation_required=("level_respect",)),
    # S09 CRR(Climax-Reversal-Reclaim) 하락추세 저점매수 prior(2026-07-08·shadow-first — flow/13 S0D
    # §5.6 CRR 설계). thesis=oversold_reversion_long(반전 논지 — reversion.py:22 경고 정합, _PULLBACK_TYPES
    # ∈, _OVERSOLD_VOTES override 가 CRR 태그 없어도 Connors/oversold votes 로 최종 thesis 를 이 값으로 유지).
    # manage = 빠른 부분익절(bear relief rally 는 짧다 — 하락추세 반등은 우상향 눌림보다 빨리 되돌린다):
    # S03s 평균회귀 프로파일 참고 tp1 1R/60% 조기 다량 익절·tp2 1.5R·trail 1.0R + time-stop 을 4봉으로
    # 타이트하게(S03s/글로벌 5봉보다 짧음 — bear 반등 지평이 더 짧다는 prior). 값 자체 미검증 prior —
    # shadow CRR cohort net-R 로 조정(원칙 G). stop_source="support_zone_lo"(리클레임한 구조 저점 하단 =
    # 반전 무효화 레벨·S03s/S03d 동형 눌림 무효화). trigger_chain=("support",)(리클레임 support 재접근 진입).
    StrategySpec("S09_crr_dip_buy", ("VALUE_PULLBACK_BUY",), "PULLBACK",
                 thesis_type="oversold_reversion_long",
                 situation=SITUATION_MEAN_REVERT,  # CRR 하락추세 저점매수 = 반대 밴드 반등 목표
                 manage=ManageParams(tp1_r=1.0, tp1_fraction=0.6,
                                     tp2_r=1.5, tp2_fraction=0.5, trail_r=1.0,
                                     time_stop_stall_bars=4),
                 stop_source="support_zone_lo",
                 trigger_chain=("support",), activation_required=("level_respect",)),
    # S10 Wyckoff Spring(배치2 2026-07-12) — 레인지 지지 거짓 이탈 + 리클레임(shakeout 트랩). thesis =
    # oversold_reversion_long(레인지 저점 반전 논지 — S09 동일 계열·기존 어휘 재사용, 신설 0). manage =
    # S09 프로파일 승계(레인지 반전 목표 TR 상단 1.5~2R prior[traders_classic Wyckoff 룰]와 tp2 1.5R
    # 정합·빠른 부분익절 — 값 자체 미검증 prior·shadow 보정, 원칙 G). stop_source=support_zone_lo(리클레임
    # 지지 하단 재이탈 = 트랩 실패 확정 — spring 저점은 key_levels wyckoff_spring_low provenance 동반).
    # trigger_chain=("support",) = 리클레임 지지 재접근 진입(S09 동형). eod_flatten=False(스윙·다일 지평).
    StrategySpec("S10_wyckoff_spring", ("WYCKOFF_SPRING",), "PULLBACK",
                 thesis_type="oversold_reversion_long",
                 situation=SITUATION_SWEEP_RECLAIM,  # spring = 지지 거짓이탈+리클레임 트랩
                 manage=ManageParams(tp1_r=1.0, tp1_fraction=0.6,
                                     tp2_r=1.5, tp2_fraction=0.5, trail_r=1.0,
                                     time_stop_stall_bars=4),
                 stop_source="support_zone_lo",
                 trigger_chain=("support",), activation_required=("level_respect",)),
    # S04 manage prior(2026-07-05·R1-② 첫 실값 — 근거 = S04_swing_breakout/research/01_manage_priors.md):
    # 스윙 돌파 = 우측꼬리 보존이 수익원(I1 조기익절 EV함정) → TP 분량 축소(0.25/0.33·최종 runner 50%)·
    # tp2 3R·trail 2R(mid-tier 진입SL 1.5xATR 기준 = chandelier(22, 3.0xATR) 정합). tp1 1R = Bulkowski
    # throwback 존(55% 되돌림) 소량 de-risk. 값 자체는 미검증 prior — shadow cohort 로 조정(원칙 G).
    # grade_risk_mult 는 None 유지(등급차 확대 실증 없음·레짐 감쇠는 ContextMult 별도 체인 — 중복 금지).
    # S0D Phase0 P0-1: stop_source="resistance"(돌파레벨 재이탈 = 돌파 논지 무효화). 진입 앵커(resistance/
    # prior_high 돌파)가 곧 무효화 벽 — 그 아래 buffer 로 구조 스톱 배치(tier-ATR fallback 제거).
    StrategySpec("S04_swing_breakout", ("SWING_BREAKOUT",), "BREAKOUT",
                 thesis_type="breakout_momentum_long",
                 situation=SITUATION_BREAKOUT_RETEST,  # 스윙 돌파 = 러너(우측꼬리 보존)
                 manage=ManageParams(tp1_r=1.0, tp1_fraction=0.25,
                                     tp2_r=3.0, tp2_fraction=0.33, trail_r=2.0),
                 stop_source="resistance",
                 trigger_chain=("resistance", "prior_high"), activation_required=("level_respect", "rvol_confirm")),
    # S05 prior(2026-07-05·근거 = S05_momentum_chase/research/01_manage_priors.md): 관리 = TP1 1.5R
    # 절반 익절·잔량 트레일(실무 "1.5~2R 절반" 수렴 하단)·tp2 2.0R·trail 1.0R(차등 근거 없음 = 글로벌).
    # stop_source="prior_high" = 돌파레벨 재이탈이 논지 사망(invalidation trigger_level_break_intraday 정합)
    # → 구조 스톱 = prior_high-0.4ATR buffer(사이저가 최소거리 보장)·S02 동결 가드(>=entry 미운반) 기커버.
    # 값 자체는 미검증 prior — shadow S05 cohort 조정(원칙 G). prior_high 채움율 100%(candidate_writer).
    StrategySpec("S05_momentum_chase", ("INTRADAY_MOMENTUM_CHASE",), "BREAKOUT",
                 thesis_type="breakout_momentum_long",
                 situation=SITUATION_IMPULSE,  # 모멘텀 추격 = measured-move 목표(recent-legx3 캡)
                 eod_flatten=True,
                 manage=ManageParams(tp1_r=1.5, tp1_fraction=0.5,
                                     tp2_r=2.0, tp2_fraction=0.5, trail_r=1.0),
                 stop_source="prior_high",
                 trigger_chain=("prior_high",), activation_required=("vwap_control", "rvol_confirm")),
    # S06 prior(2026-07-05·근거 = S06_trend_follow/research/01_manage_priors.md): 폭증 지속형(thesis=
    # trend_follow·기대경로=breakout_extension — S03s 평균회귀와 전 축 상이) → 러너 보존(Wilcox: 승자
    # 보유 441d vs 175d·win/loss 2.56·꼬리 17%). 값은 Wilcox(수개월)↔Llorente(1~5일 지속) 지평 보간 =
    # S04(3R/2R)보다 한 단계 완화. stop_source="support"=surge_low(폭증봉 저가 = 연속성 바닥·paired
    # 100%). stop_source 는 **None 유지(자가 반증 후 철회)**: PULLBACK 진입 앵커≈support 라 구조
    # 스톱 거리가 ~0.4xATR 초근접(tier 1.5xATR 대비 ~4배 타이트) — 오버나이트 스윙에서 갭 관통 형상
    # 이고 추세추종 느슨-스톱 실증(Wilcox 8~12ATR 무차별)과 배치. "바닥 사수"는 invalidation 영역.
    # 전부 미검증 prior — shadow 조정(원칙 G).
    # S0D Phase0 P0-1: stop_source="support"(surge_low = 폭증봉 저가·추세추종 연속성 바닥). ⚠️2026-07-05
    # 자가반증(위 주석)은 tier-ATR 를 기본으로 두고 support 를 미배선하는 판단이었으나, Phase0 은
    # tier-ATR 22~44% 과대를 근본 폐기하고 **손절폭 min-floor(STOP_MIN_ATR·과타이트 방지) + 상한
    # (MAX_STOP_PCT·과대 셋업 skip)** 를 새로 도입하므로, 구조 스톱이 과타이트여도 floor 가 최소거리를
    # 보장한다(자가반증의 '~0.4ATR 초근접' 우려를 floor 가 해소) → support 배선 채택.
    StrategySpec("S06_trend_follow", ("SWING_TREND_FOLLOW",), "PULLBACK",
                 thesis_type="trend_follow_long",
                 situation=SITUATION_TREND_CONTINUATION,  # 추세 지속 러너 = open upside 트레일
                 manage=ManageParams(tp1_r=1.0, tp1_fraction=0.25,
                                     tp2_r=2.5, tp2_fraction=0.4, trail_r=1.5),
                 stop_source="support",
                 trigger_chain=("support",), activation_required=()),
    # S07 prior(2026-07-05·근거 = S07_gap_fill/research/01_manage_priors.md): 코드 현행 = 지속형
    # (gap_continuation_long·chase 분류·vwap_loss invalidation — 이름과 달리 평균회귀 아님). 표본
    # 사실상 0(최근 후보 0·primary 탈취) → 과설계 금지: 차등 = tp1_fraction 0.5 뿐("갭 상단 도달 시
    # 절반 익절+트레일" 실무 수렴). stop_source="support"(S0D Phase0 P0-1 — 갭 채움 무효화 하단).
    # 미검증 prior — shadow 조정.
    # W3-1(2026-07-17 honest de-declare): trigger_chain 에서 "premarket_low" **제거 → support-only**.
    # 사유: premarket_low 는 라이브 파이프라인에서 **구조적으로 항상 None** — 분봉 provider 가
    # session-open(``_SESSION_OPEN_HHMMSS="090000"``·kis_intraday_provider.py)부터만 페이지백해 프리마켓
    # 봉을 fetch 하지 않는다 → compute_premarket_low(생산자는 실재·enrich/intraday.py 배선)가 항상 None
    # 반환 → 체인이 support 로 폴백. 즉 이전 ("premarket_low","support") 는 라이브에서 support-only 와
    # byte-identical 이었고(수집 None 은 first-finite 스킵), 이제 그 사실을 명시적으로 정직 표기한다
    # (실질 없는 1순위 소스가 계약을 오도하지 않게 — 원칙 A/D honest). candidate_schema.premarket_low
    # 필드 자체는 **유지**(스키마 파괴 금지·값 None 정직). 재도입 조건 = KIS 프리마켓 probe 통과
    # (provider fetch 를 08:00 까지 확장·평일 UN NXT 프리 반환 실측) → 그때 chain 선두로 복원.
    StrategySpec("S07_gap_fill", ("EVENT_GAP_FILL",), "PULLBACK",
                 thesis_type="gap_continuation_long",
                 situation=SITUATION_GAP_FILL,  # 갭 채움/지속
                 manage=ManageParams(tp1_r=1.0, tp1_fraction=0.5,
                                     tp2_r=2.0, tp2_fraction=0.5, trail_r=1.0),
                 stop_source="support",
                 trigger_chain=("support",), activation_required=("vwap_control",)),
    # S08 emit 개방 완료(2026-07-06 — catalyst 인프라 배선): catalyst_age_sec 생산자(news_velocity
    # enrich) + EVENT_CONTINUATION cross-vote 복합 자격 게이트(candidate_ranker._tag_event_continuation:
    # 형상 gap_up_continuation ∧ NEWS_VELOCITY_SURGE ∧ age≤세션 ∧ 돌파레벨 ∧ ¬disclosure_block) →
    # catalyst_confirm dead gate 부활(신선 catalyst 스탬프 후보만). **manage/stop 값은 계속 무주입** —
    # 유형 분기(어닝 보유/수주 익일 익절/정치테마 배제)가 정반대 방향이라 중도 보간 기각(S07 research §1);
    # 유형별 shadow cohort(CATALYST_* 태그) 측정 후 확정. `S08_event_continuation/plan/01_s08_open.md`.
    # S0D Phase0 P0-1: stop_source="resistance"(돌파레벨 재이탈 = 이벤트 지속 논지 무효화·S04 동형).
    StrategySpec("S08_event_continuation", ("EVENT_CONTINUATION",), "BREAKOUT",
                 thesis_type="event_catalyst_long",
                 situation=SITUATION_BREAKOUT_RETEST,  # 이벤트 지속 = 돌파 러너(현행 성격 유지·보수)
                 stop_source="resistance",
                 trigger_chain=("resistance", "prior_high"), activation_required=("catalyst_confirm", "rvol_confirm")),
)

_BY_PLAYBOOK: dict[str, StrategySpec] = {}
for _spec in STRATEGY_REGISTRY:
    for _pb in _spec.playbooks:
        if _pb in _BY_PLAYBOOK:
            raise ValueError(
                f"playbook {_pb!r} mapped to two strategies "
                f"({_BY_PLAYBOOK[_pb].strategy_id}, {_spec.strategy_id})"
            )
        _BY_PLAYBOOK[_pb] = _spec

# R2 검수 S3-2: 전량 커버 강제 — 레지스트리에서 전략이 삭제되면 해당 playbook은 watcher .get→None
# 침묵 무트리거(진입 기회 상실)가 되므로 import 시점 fail-loud(⊆는 __post_init__, ⊇는 여기).
if set(_BY_PLAYBOOK) != PLAYBOOKS:
    raise ValueError(
        f"strategy registry does not cover all playbooks: "
        f"missing={sorted(PLAYBOOKS - set(_BY_PLAYBOOK))}"
    )

# 배선 ①(2026-07-07): 전략 정체성(strategy_id ↔ playbooks)의 SSOT 는 strategy_catalog 다. 이 policy
# 레지스트리는 카탈로그 행마다 정책 필드(manage/stop/eod/...)를 얹는 overlay 이며, 정체성은 카탈로그와
# **정확히 일치**해야 한다(중복 0 의 집행). 한쪽만 편집하면 여기서 fail-loud → 전략 추가/변경은 카탈로그
# 1행 + 이 레지스트리 정책 행이 same-commit 으로 동기화되도록 강제(정체성 어휘 파생·정책 값은 분리 유지).
_CATALOG_IDENTITY: dict[str, tuple[str, ...]] = {r.strategy_id: r.playbooks for r in STRATEGY_CATALOG}
_REGISTRY_IDENTITY: dict[str, tuple[str, ...]] = {s.strategy_id: s.playbooks for s in STRATEGY_REGISTRY}
if _REGISTRY_IDENTITY != _CATALOG_IDENTITY:
    raise ValueError(
        "strategy_spec identity diverges from strategy_catalog (배선 ① SSOT): "
        f"registry_only={sorted(set(_REGISTRY_IDENTITY) - set(_CATALOG_IDENTITY))} "
        f"catalog_only={sorted(set(_CATALOG_IDENTITY) - set(_REGISTRY_IDENTITY))} "
        f"playbook_mismatch={sorted(k for k in _REGISTRY_IDENTITY.keys() & _CATALOG_IDENTITY.keys() if _REGISTRY_IDENTITY[k] != _CATALOG_IDENTITY[k])}"
    )


_BY_ID: dict[str, StrategySpec] = {s.strategy_id: s for s in STRATEGY_REGISTRY}


def resolve_strategy_id(strategy_id: str) -> StrategySpec | None:
    """strategy_id → StrategySpec (P4 관리 오버라이드 조인). 미등록 = None(글로벌 기본)."""
    return _BY_ID.get(strategy_id)


def entry_style_label(strategy_id: str | None) -> str | None:
    """#20: 진입 시 Position.style_at_entry 스탬프용 라벨.

    strategy.eod_flatten=True → ``"DAY"`` (단타 EOD 대상).
    eod_flatten=False → ``"SWING"``.
    strategy_id None/미등록 → None (승격 게이트 fail-closed·eod 는 strategy 정책).
    """
    if strategy_id is None:
        return None
    spec = _BY_ID.get(strategy_id)
    if spec is None:
        return None
    return "DAY" if spec.eod_flatten else "SWING"


# #20 승격: 단타 strategy → 동족 스윙 strategy (manage TP/trail/time_stop 프로파일 전환).
# thesis/archetype 가족 맵(prior). 보유 중 패턴 재판정·시나리오 재작성 =
# ``trade/manage/pattern_reeval.py`` + ``rescenario.py`` (현재 계약: flow_V2/manage/plan.md).
# 이미 스윙(eod_flatten=False) 또는 미등록 = None (호출부 style-only 승격).
_PROMOTE_SWING_STRATEGY: dict[str, str] = {
    "S01_orb": "S04_swing_breakout",            # breakout_momentum → swing breakout runner
    "S02_vwap_reclaim": "S06_trend_follow",      # reclaim 승자 오버나이트 → 추세 보유
    "S03d_pullback_day": "S03s_pullback_swing",  # 동일 thesis 단타→스윙 눌림
    "S05_momentum_chase": "S04_swing_breakout",  # chase breakout → swing breakout
}


def resolve_promote_swing_strategy(strategy_id: str | None) -> str | None:
    """#20: 단타→스윙 승격 시 주입할 스윙 ``strategy_id``.

    맵에 있고 대상이 레지스트리에 있으며 대상이 스윙(eod_flatten=False)일 때만 반환.
    소스 없음·이미 스윙·대상 미등록·대상이 단타 = None (style 승격만 가능, manage 유지).
    """
    if strategy_id is None:
        return None
    target = _PROMOTE_SWING_STRATEGY.get(strategy_id)
    if target is None:
        return None
    spec = _BY_ID.get(target)
    if spec is None or spec.eod_flatten:
        return None
    return target


def eod_flatten_enabled(
    strategy_id: str | None,
    *,
    style_at_entry: str | None = None,
) -> bool:
    """R4-a-1(불변식 ②): 이 포지션/전략이 장마감 강제청산(단타 EOD) 대상인가 = L1 결정 정책.

    실행 계층(order_loop·shadow)이 StrategySpec.eod_flatten 필드를 직접 해석하던 것을 이 함수 호출로
    치환한다 — 전략 정책을 아는 곳은 L1 단 하나(전략은 주문을 모르고 실행은 전략을 모른다).

    #20 승격: ``style_at_entry=="SWING"`` 이면 전략이 단타여도 EOD **면제**(수익 단타→스윙 전환).
    ``style_at_entry=="DAY"|"INTRADAY"`` 이면 단타 EOD 강제(전략 미등록이어도 DAY 스탬프 존중).
    style 미상(None) → 기존: strategy_id 로만 판정(구 포지션 byte-compat).
    strategy_id None 또는 미등록 + style None = False(글로벌 오버나이트 기본).
    """
    st = (style_at_entry or "").strip().upper()
    if st == "SWING":
        return False
    if st in ("DAY", "INTRADAY"):
        return True
    if strategy_id is None:
        return False
    spec = _BY_ID.get(strategy_id)
    return spec is not None and spec.eod_flatten


def resolve_strategy(playbook: str) -> StrategySpec | None:
    """primary playbook → StrategySpec. 미등록 playbook = None (전략 레이어 밖 — 게이트 없음:
    None 을 차단으로 해석하지 말 것 — 조용한 무거래 침묵 금지)."""
    return _BY_PLAYBOOK.get(playbook)


def derive_watcher_spec() -> dict[str, tuple[str, tuple[str, ...]]]:
    """R2: playbook → (archetype str, trigger_chain). watcher._PLAYBOOK_SPEC 의 파생 소스.

    archetype 은 str(BREAKOUT/RECLAIM/PULLBACK) — enum 변환은 소비자(watcher)가 순환 import 를
    피하려 자기 쪽에서 수행(Archetype[archetype]). trigger_chain 은 verbatim(값 이동만)."""
    return {
        pb: (spec.archetype, spec.trigger_chain)
        for spec in STRATEGY_REGISTRY
        for pb in spec.playbooks
    }


def derive_scenario_geometry() -> dict[str, tuple[str, tuple[str, ...]]]:
    """R2: playbook → (archetype 소문자 라벨, 진입 소스 체인). thesis_classifier._SCENARIO_GEOMETRY 파생.

    투영 규칙: watcher trigger_chain 에서 라이브 ``snapshot.*`` 소스 제거(스캐너에 시세 부재) + archetype
    소문자화(Archetype.value 규약과 정합)."""
    return {
        pb: (
            spec.archetype.lower(),
            tuple(s for s in spec.trigger_chain if not s.startswith("snapshot.")),
        )
        for spec in STRATEGY_REGISTRY
        for pb in spec.playbooks
    }


def derive_playbook_thesis() -> dict[str, str]:
    """R1-③/F9: playbook → thesis_type(base). thesis_classifier._PLAYBOOK_THESIS 파생 소스.

    레지스트리가 전 playbook 을 커버(import 가드 ``_BY_PLAYBOOK == PLAYBOOKS``)하므로 신규 playbook
    추가 시 손편집 리터럴 누락의 침묵 None 폴백이 근본 해소된다. 반환값은 **base** — 최종 thesis 는
    thesis_classifier 의 votes-override 가 바꿀 수 있다(의도된 설계 §10.4)."""
    return {
        pb: spec.thesis_type
        for spec in STRATEGY_REGISTRY
        for pb in spec.playbooks
    }


def derive_activation_by_playbook() -> dict[str, tuple[str, ...]]:
    """R2: playbook → baseline activation 조건. activation_policy.by_playbook 파생(verbatim)."""
    return {
        pb: spec.activation_required
        for spec in STRATEGY_REGISTRY
        for pb in spec.playbooks
    }


def intraday_stop_override(spec: StrategySpec | None, key_levels: object) -> float | None:
    """S-U2/F2②: 단타(``eod_flatten``)xdaily-scale ``stop_source`` 후보에 한해 진입 TF 구조
    ``intraday_swing_low`` 를 스탑 floor 로 우선할지 **단일 판정**한다 — executor(resolve_stop_source_level)와
    표시 시나리오(build_trade_plan)가 **같은 조건**을 쓰도록 SSOT 로 추출(§7-8③ data-source fork 방지).

    조건 미충족 → **None**(호출부는 기존 소스 유지):
    - spec/stop_source 부재
    - 비-단타(``eod_flatten=False`` — 진입 TF 가 일봉이라 override 불요)
    - stop_source ∉ daily-scale(orb_low·vwap 은 이미 진입 TF-native = 각 전략 고유 논지 보존)
    - ``intraday_swing_low`` 부재/무효(finite>0 실패)

    순수·look-ahead-safe(``intraday_swing_low`` = 완료 분봉 pivot·S-U1). >0 검증까지 통과한 값만 반환."""
    if spec is None or spec.stop_source is None:
        return None
    if not spec.eod_flatten or spec.stop_source not in _DAILY_SCALE_STOP_SOURCES:
        return None
    intraday = getattr(key_levels, "intraday_swing_low", None)
    if (
        isinstance(intraday, (int, float))
        and not isinstance(intraday, bool)
        and math.isfinite(float(intraday))
        and float(intraday) > 0.0
    ):
        return float(intraday)
    return None


def resolve_stop_source_level(spec: StrategySpec | None, key_levels: object) -> float | None:
    """S0D-D0: ``spec.stop_source`` 필드명으로 후보 ``key_levels`` 의 구조 스톱 레벨 값을 뽑는다.

    spec/stop_source 부재·레벨 부재·비유한·<=0 → **None**(honest — 호출부는 기존 tier ATR 경로로
    fallback). 순수 함수 — order/observe/shadow 가 같은 candidate.key_levels 로 같은 값을 얻어 parity.
    (key_levels 는 KeyLevels dataclass; getattr 로 duck-type 접근.)

    S-U2(2026-07-14 plan_stop_placement): **진입 TF 스탑 정합.** 단타 전략(``eod_flatten=True`` =
    이 코드베이스의 canonical intraday 마커·15:19 하드컷)이 **daily-scale stop_source**(support_zone_lo/
    support/prior_high/resistance = -16~-37%)를 쓸 때만 진입 TF 구조 ``intraday_swing_low`` 를
    **우선**한다 — owner 지적 -44% 스탑의 근본(스탑 TF ≠ 진입 TF) 해소. orb_low·vwap 은 이미 진입
    TF-native 무효화 레벨이라 제외(각 전략 고유 논지 보존). intraday_swing_low 부재/무효(finite>0 실패)
    시 기존 stop_source 로 폴백(byte-identical). 스윙/이벤트(``eod_flatten=False``)는 진입 TF 가 일봉이라
    무변경. 버퍼(-0.4ATR)·min-floor(1xATR)는 하류(risk_sizer/_finish_plan)가 적용 = "너무 타이트/
    스윕" 방어(별도 wider-of-two 불요). intraday_swing_low 는 **보통** daily 레벨보다 타이트하나
    항상은 아니다(daily 레벨이 intraday pivot 과 현재가 사이면 intraday 가 더 넓을 수 있음 — 더 넓은
    스탑은 qty 축소·1R 보존이라 무해). intraday_swing_low >= entry 인 드문 케이스(지정가 눌림 진입)는
    size_long 이 ``0 < structure_stop < entry`` 검증에서 걸러 tier-ATR 폴백(= 이때는 원래 daily 구조
    스탑이 소실되고 tier-ATR[1.0~2.5xATR]로 대체 — naked 아님·bounded, 방향은 daily 보다 타이트할 수
    있음)."""
    if spec is None or spec.stop_source is None:
        return None
    # 단타xdaily-scale 이면 진입 TF intraday_swing_low 우선(SSOT 헬퍼 — 표시 경로와 동일 판정).
    override = intraday_stop_override(spec, key_levels)
    if override is not None:
        return override
    level = getattr(key_levels, spec.stop_source, None)
    if level is None or not isinstance(level, (int, float)):
        return None
    val = float(level)
    if not math.isfinite(val) or val <= 0.0:
        return None
    return val


def parse_disabled_strategies(raw: str | None) -> frozenset[str]:
    """env ``STRATEGY_DISABLED``("S05_momentum_chase,S07_gap_fill") → 격리 집합.

    미등록 strategy_id 는 boot fail-loud — 오타가 조용히 "아무것도 안 끔"이 되는 것을 차단
    (env-tunable 값의 boot 검증 관례와 정합)."""
    if not raw or not raw.strip():
        return frozenset()
    ids = frozenset(t.strip() for t in raw.split(",") if t.strip())
    known = {s.strategy_id for s in STRATEGY_REGISTRY}
    unknown = ids - known
    if unknown:
        raise ValueError(
            f"STRATEGY_DISABLED unknown strategy ids {sorted(unknown)} (known: {sorted(known)})"
        )
    return ids


def select_primary_playbook(
    allowed_playbooks: Sequence[str], *, style: str | None
) -> str | None:
    """sleeve-aware primary 선택. style=SWING이면 첫 SWING_* playbook(리스트 순서 유지),
    그 외(None/DAY/SWING_* 부재)는 기존 [0] — 단일-playbook·비스윙 후보는 byte-identical."""
    if not allowed_playbooks:
        return None
    if style == "SWING":
        for pb in allowed_playbooks:
            if pb.startswith("SWING_"):
                return pb
    return allowed_playbooks[0]


def eligible_setup_playbooks(candidate: CandidateItem) -> list[str]:
    """③-b 복수 setup: 이 후보가 진입할 수 있는 setup(playbook) 목록을 **PLAYBOOK_ORDER canonical 순**으로
    반환(결정론 계약 — vote/등록 순서 무관 동일 출력·불변식 ①). observe(shadow)와 order_loop(live)이 같은
    공존 setup 축을 소비하도록 이 중립 위치(strategy_spec)로 승격 — 재구현 금지·단일 SSOT.

    각 setup = allowed_playbooks 중 **등록 전략으로 해석되는** playbook(미등록은 그 setup 만 제외 — 후보
    전체 제외 아님). 같은 strategy_id 로 해석되는 playbook 은 한 번만(중복 setup 방지 = dedup 축과 정합).
    미등록/미분류 후보는 빈 목록(honest)."""
    seen_strats: set[str] = set()
    setups: list[str] = []
    supported = (
        {
            outcome.playbook
            for outcome in candidate.scenario_match_set.outcomes
            if outcome.status.value == "SUPPORTED"
        }
        if candidate.scenario_match_set is not None else None
    )
    for pb in sorted(
        candidate.allowed_playbooks,
        key=lambda p: (_PLAYBOOK_ORDER_IDX.get(p, len(PLAYBOOK_ORDER)), p),
    ):
        if supported is not None and pb not in supported:
            continue
        spec = resolve_strategy(pb)
        if spec is None or spec.strategy_id in seen_strats:
            continue
        seen_strats.add(spec.strategy_id)
        setups.append(pb)
    return setups


def strategy_disabled(
    candidate_playbooks: tuple[str, ...], disabled: frozenset[str], *, style: str | None
) -> str | None:
    """primary playbook(sleeve-aware·select_primary_playbook)의 전략이 격리 중이면 strategy_id
    반환(진입 veto 사유), 아니면 None. 진입 경로 전용 — 보유 관리/청산은 무게이트.
    style 은 keyword 필수(기본값 없음) — 누락 시 veto 축이 entry primary 와 침묵 분열하는
    latent coupling 차단(2026-07-05 v3-safety S3-1)."""
    if not disabled or not candidate_playbooks:
        return None
    primary = select_primary_playbook(candidate_playbooks, style=style)
    spec = _BY_PLAYBOOK.get(primary) if primary is not None else None
    if spec is not None and spec.strategy_id in disabled:
        return spec.strategy_id
    return None
