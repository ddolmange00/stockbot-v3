"""US shadow strategy seeds v1 (U4) — 독립 레지스트리, playbook 어휘는 shared 재사용.

시드 4종(us_flow/entry/research.md §4 — 데이터 가용 기준 honest gate; ORB/PEAD 는 별도 슬라이스):
U7-a에서 S01/S04는 실제 시가·완료 1분봉·시간보정 거래량 producer가 생긴 뒤 shadow 자격을 얻었다.
DK-18 U-C 에서 S05(EVENT_DRIVEN)를 신설했다 — 스캔이 매일 5슬롯을 배정하면서도 받는 시드가 없어
계획으로 전환되지 못하던 레인을 닫는다(같은 honest gate: 생성 조건이 완료 일봉 사실이라 SWING).
전역 us_flow/research.md §4 팩터 prior(US 모멘텀/추세 1급)와 §1 철학(널널한 1차 +
계획된 2차 사다리 + 구조 손절)을 U3 후보의 실측 필드(candidate_types·key_levels·capture_price)에
바인딩한다.

진입 geometry 는 자의 상수 대신 **후보의 구조 레벨에서 파생**한다: 전일 레인지(prior_high - prior_low)
를 1일 변동성 프록시로 쓰고, 1차 오프셋·2차 깊이·stop 버퍼는 그 레인지의 비율로 표현된다(prior 출처
주석·env 오버라이드는 러너 소관). 2026-09-03(DK-18 S4)부터 후보 계약의 ``atr_at_scan`` 이 **스톱거리
하한**으로 병용된다 — R1 이 ATR 대비 비정상적으로 좁은 날(조용한 inside day)의 스톱이 노이즈 폭
안에 놓이는 것을 막는다. R1 축을 대체하지 않고 하한만 건다(us_trade/entry/us_scenario.py). KR 카탈로그(shared strategy_catalog)에는 등록하지 않는다 — U3 엔진 레지스트리 판정과 동형
(KR pin 무접촉), playbook 값만 shared PLAYBOOKS 어휘를 쓴다(단일 vocabulary — 이원화 금지).
"""
from __future__ import annotations

import hashlib
import json
from dataclasses import dataclass

from stockbot.entry.us_entry_band import (
    DOWNWARD_TOUCH_ARCHETYPES,
    UPWARD_TRIGGER_ARCHETYPES,
    US_WAIT_POLICIES,
    US_WAIT_POLICY_LEVEL_GAP_V1,
    US_WAIT_POLICY_OFF,
)
from stockbot.shared.contracts.candidate_schema import PLAYBOOKS, SLEEVES

# ── 무효화 토큰 레지스트리(DK-18 S6-①) ────────────────────────────────────────────────
# 시드 전제가 죽는 좌표를 **후보 파일에 실재하는 레벨**로만 선언한다: 토큰 → CandidateKeyLevels 필드명.
# 관측가가 그 레벨 **이하**면 토큰이 발화한다(롱 전용). 여기 없는 토큰은 선언할 수 없다 —
# "판정할 데이터가 없는 무효화"를 이름만 붙여 두면 원장에 '평가했다'는 인상만 남는다.
US_INVALIDATION_ANCHORS: dict[str, str] = {
    # 갭 지속 전제의 사망 = 갭 하단(전일 고가) 회복 실패. 계획 스톱(prior_high - 0.2*R1)보다
    # 0.2*R1 먼저 발화한다 — 스톱은 "이미 메운 뒤"라 그 시점 진입은 죽은 전제를 사는 것이다(F5).
    "gap_fill": "prior_high",
}

# ── 지평 슬리브 축(DK-18 S7 A7 · W7 2026-09-05 재기준) ─────────────────────────────────
# 어휘 SSOT = ``candidate_schema.SLEEVES`` {DAY, SWING, CORE}. **시드**가 선언할 수 있는 것은 그중
# DAY/SWING 뿐이다 — 구 사유("CORE 체결 장부가 없다")는 W7 로 소멸했지만(장부 =
# ``stockbot/shared/contracts/us_core_book.py``) 금지는 **더 강한 사유로 유지**된다:
#
#   CORE 는 시드가 만드는 슬리브가 아니다. 시드는 후보 → 시나리오 → 사다리 → 스톱 → 1R 로 도는
#   진입 규칙이고 그 체결은 전부 ``us_shadow_book``(스톱 필수 장부)에 들어간다. CORE 편입은 그
#   경로를 하나도 타지 않는다 — 스크린 상위 N 을 월 1회 등가중으로 담는 별도 원장
#   (``us_core_fills.jsonl`` → ``us_core_book.json``)이고 종목별 하드 스탑이 없다.
#   시드가 CORE 를 선언하면 스톱 기반 시나리오 청산이 성과 리더의 CORE 행으로 흘러들어, 같은 행이
#   두 원장에서 값을 받는다(대시보드 CORE 행의 소스 = us_core_book 단일 — dashboard/
#   us_shadow_perf_reader.py::_core_sleeve_row). 그래서 선언 자체를 여기서 막는다.
US_SEED_SLEEVES: frozenset[str] = frozenset({"DAY", "SWING"})
if not US_SEED_SLEEVES <= SLEEVES:
    raise RuntimeError(
        "US_SEED_SLEEVES must be a subset of candidate_schema.SLEEVES — 어휘가 갈리면 미장 성과가 "
        f"국장과 다른 축으로 집계된다: extra={sorted(US_SEED_SLEEVES - SLEEVES)}"
    )

# **원장이 존재하는** 슬리브(≠ 시드가 선언 가능한 슬리브). 성과 리더가 "이 슬리브를 집계할 수 있나"를
# 이 상수로 읽는다 — 행 목록을 리더가 따로 하드코딩하면 장부 신설·폐기가 화면에 반영되지 않는다.
#   · DAY/SWING → ``us_shadow_book``(스톱·1R 장부, 시드 경로)
#   · CORE      → ``us_core_book``(스톱 없는 자본 버킷, 스크린 경로 — W7)
US_LEDGER_SLEEVES: frozenset[str] = frozenset({"DAY", "SWING", "CORE"})
if not US_LEDGER_SLEEVES <= SLEEVES or not US_SEED_SLEEVES <= US_LEDGER_SLEEVES:
    raise RuntimeError(
        "US_LEDGER_SLEEVES must be a subset of candidate_schema.SLEEVES and a superset of "
        f"US_SEED_SLEEVES: ledger={sorted(US_LEDGER_SLEEVES)} seed={sorted(US_SEED_SLEEVES)}"
    )


@dataclass(frozen=True)
class UsStrategySeed:
    """One US shadow strategy seed — matching rule + entry geometry (range-relative)."""

    strategy_id: str
    playbook: str                    # ∈ shared PLAYBOOKS (vocabulary 재사용·신조어 금지)
    match_types: frozenset[str]      # candidate_types 교집합 시 매칭(우선순위 = 레지스트리 순서)
    # geometry (전일 레인지 R1 = prior_high - prior_low 에 대한 비율):
    leg1_offset_range: float         # 1차 limit = capture_price - offset*R1 (0 = 현재가 즉시권)
    leg2_depth_range: float          # 2차 limit = leg1 - depth*R1 (계획된 사다리)
    stop_buffer_range: float         # stop = anchor - buffer*R1 (구조 하단 아래 버퍼)
    target_r: float                  # 목표 = entry + target_r * (entry - stop)  (R 배수)
    time_stop_sessions: int          # 보유 세션 상한(미도달 dead-money 청산)
    # 지평 슬리브(DAY|SWING) — **명시 선언 의무**(기본값 없음 = 새 시드가 빠뜨리면 레지스트리
    # 로드 시 TypeError 로 죽는다). ``time_stop_sessions`` 로 추론하지 않는 이유: 그 임계를 한 번
    # 조정하는 순간 이미 청산된 과거 표본의 슬리브가 조용히 재귀속되어 DAY/SWING 성과 비교가
    # 무의미해진다. 귀속은 선언이지 파생이 아니다(성과 리더 = stockbot/surface/dashboard/us_shadow_perf_reader.py).
    sleeve: str
    authority: str = "SHADOW_ELIGIBLE"  # SHADOW_ELIGIBLE | OBSERVATION_ONLY
    # 손절/무효화 앵커(검수 F5 — 전제와 센서 정합): "prior_low"(기본 — 구조 하단) 또는
    # "prior_high"(갭 유지 전제 — 전일 고가 아래 = 갭 메움 진행 = thesis 사망. 갭이 얕아 사다리가
    # 앵커 아래로 내려가면 시나리오 자체가 성립하지 않는다 = 죽은 전제 가격대 매수 구조 차단).
    stop_anchor: str = "prior_low"
    # 이 시드의 stop 이 **thesis 무효화 좌표**인가(True) 아니면 구조 하단의 **노이즈 버퍼**인가
    # (False, 기본). DK-18 S4 의 두 계획 규칙이 이 한 축을 공유한다:
    #   False → ①ATR 스톱 하한으로 스톱을 넓힐 수 있고 ②2차가 스톱 아래면 1차 단일 leg 로 강등.
    #   True  → 둘 다 금지. 스톱을 노이즈 이유로 내리면 이미 죽은 전제의 가격대를 사게 되고,
    #           사다리가 앵커 아래로 내려간 좌표는 시나리오 자체가 미성립이다(F5).
    stop_is_thesis_invalidation: bool = False
    # ── DK-18 S6-① 진입 3분기(즉시/대기/무효) 선언 ──────────────────────────────────
    # 셋업 국면 archetype(us_entry_band 어휘). "pullback" = 가격이 **위에서 내려와** 지정가를
    # 터치하는 셋업이라 pre-entry 스톱 하회 = 지지 붕괴 = 셋업 실패(무효). "breakout"/"reclaim" =
    # 가격이 트리거를 **위로 통과**하는 셋업이라 pre-touch 스톱 하회가 정상 대기 상태다.
    # 현행 geometry(leg1 = capture - leg1_offset_range*R1, offset >= 0)는 지정가를 항상 관측가
    # 이하에 놓으므로 **하방 터치만 표현 가능**하다 → 아래 __post_init__ 이 상방 선언을 막는다
    # (기하와 어긋난 선언은 pre-entry 무효화를 조용히 끄는 경로다).
    entry_archetype: str = "pullback"
    # 밴드 내 "더 좋은 자리 대기" 정책(us_entry_band ``US_WAIT_POLICIES``). OFF = 즉시 체결 허용.
    wait_policy: str = US_WAIT_POLICY_OFF
    # 계획 스톱보다 **먼저** 전제를 죽이는 무효화 토큰(``US_INVALIDATION_ANCHORS`` 등재분만).
    # None = 그런 좌표가 없다(스톱이 곧 무효화) — 날조 금지.
    invalidation_token: str | None = None
    # 시드 전제에는 존재하나 **현재 데이터로 평가할 수 없는** 무효화 축(정직 gap · 원장에 각인).
    # 침묵 누락하면 "무효화 축이 없는 시드"와 "센서가 없는 시드"가 구분되지 않는다.
    invalidation_unsupported: tuple[str, ...] = ()

    def __post_init__(self) -> None:
        if self.playbook not in PLAYBOOKS:
            raise ValueError(
                f"{self.strategy_id}: playbook {self.playbook!r} not in shared PLAYBOOKS"
            )
        if not self.match_types:
            raise ValueError(f"{self.strategy_id}: match_types must be non-empty")
        for name in ("leg1_offset_range", "leg2_depth_range", "stop_buffer_range"):
            v = getattr(self, name)
            if not (isinstance(v, (int, float)) and v >= 0.0):
                raise ValueError(f"{self.strategy_id}: {name} must be >= 0")
        if self.leg2_depth_range <= 0.0:
            raise ValueError(f"{self.strategy_id}: leg2_depth_range must be > 0 (사다리 계약)")
        if self.target_r <= 0.0 or self.time_stop_sessions <= 0:
            raise ValueError(f"{self.strategy_id}: target_r/time_stop_sessions must be > 0")
        if self.stop_anchor not in ("prior_low", "prior_high"):
            raise ValueError(f"{self.strategy_id}: unknown stop_anchor {self.stop_anchor!r}")
        if not isinstance(self.stop_is_thesis_invalidation, bool):
            raise ValueError(
                f"{self.strategy_id}: stop_is_thesis_invalidation must be bool, "
                f"got {self.stop_is_thesis_invalidation!r}"
            )
        if self.sleeve not in US_SEED_SLEEVES:
            raise ValueError(
                f"{self.strategy_id}: sleeve {self.sleeve!r} not in {sorted(US_SEED_SLEEVES)} "
                "(지평은 선언 필수 — 미선언·오타를 추론으로 메우지 않는다)"
            )
        if self.authority not in {"SHADOW_ELIGIBLE", "OBSERVATION_ONLY"}:
            raise ValueError(f"{self.strategy_id}: unknown authority {self.authority!r}")
        if self.entry_archetype not in (UPWARD_TRIGGER_ARCHETYPES | DOWNWARD_TOUCH_ARCHETYPES):
            raise ValueError(
                f"{self.strategy_id}: unknown entry_archetype {self.entry_archetype!r}"
            )
        if self.entry_archetype in UPWARD_TRIGGER_ARCHETYPES and self.leg1_offset_range >= 0.0:
            # 현행 geometry 로는 지정가가 관측가 위에 놓일 수 없다 = 상방 트리거를 표현할 수 없다.
            # 선언만 바꾸면 pre-entry 스톱 하회 무효화가 꺼진 채 하방 터치 계획이 돌아간다.
            raise ValueError(
                f"{self.strategy_id}: entry_archetype {self.entry_archetype!r} 는 지정가가 관측가 "
                "**위**에 놓이는 기하를 요구한다 — 현행 leg1 = capture - leg1_offset_range*R1 "
                "(offset >= 0)은 하방 터치만 표현한다. geometry 를 먼저 확장하라."
            )
        if self.wait_policy not in US_WAIT_POLICIES:
            raise ValueError(
                f"{self.strategy_id}: unknown wait_policy {self.wait_policy!r} "
                f"(등재분 = {sorted(US_WAIT_POLICIES)})"
            )
        if self.invalidation_token is not None and (
            self.invalidation_token not in US_INVALIDATION_ANCHORS
        ):
            raise ValueError(
                f"{self.strategy_id}: unknown invalidation_token {self.invalidation_token!r} "
                f"(등재분 = {sorted(US_INVALIDATION_ANCHORS)})"
            )
        if not isinstance(self.invalidation_unsupported, tuple):
            raise ValueError(
                f"{self.strategy_id}: invalidation_unsupported must be a tuple, "
                f"got {self.invalidation_unsupported!r}"
            )


# 우선순위 순 레지스트리(첫 매칭 채택 — 한 후보 = 한 시드).
# ⚠️ 용어 충돌 주의: ``us_scan._select_strategy_top_k`` 가 말하는 "슬리브"는 **스캔 코호트**
# (swing/event/intraday 독립 캡)이고, 아래 ``sleeve`` 는 **자본·지평 슬리브**(candidate_schema.SLEEVES)다.
# 두 축은 이름만 같고 소유자가 다르다 — 성과 집계는 후자만 쓴다.
# prior 출처: 비율/R 값은 전역 research §1 철학(널널한 1차)·§4(모멘텀 지속) + KR 사다리 prior
# (flow_V2 entry — 얕은/깊은 되돌림 2단)와 동형 구조의 보수적 시작점. **전부 shadow 실측 조정 대상**
# (prior-first — 정밀 최적값 주장 아님). time_stop: 단타성 = 2세션·스윙 = 8세션(KR time-stop 계열 동형).
US_STRATEGY_SEEDS: tuple[UsStrategySeed, ...] = (
    UsStrategySeed(
        strategy_id="US-S01_GAP_CONTINUATION",
        playbook="EVENT_CONTINUATION",
        match_types=frozenset({"GAP_FOLLOW"}),
        leg1_offset_range=0.1,   # 갭 유지 시 얕은 눌림만 기다림(널널한 1차 — 놓침 방지)
        leg2_depth_range=0.4,    # 레인지 0.4배 아래 2차(계획 사다리 — 레인지-비율이지 갭-비율 아님)
        stop_buffer_range=0.2,
        target_r=2.0,            # 비대칭(잃을 때 1R·벌 때 2R) — §1 페이오프 방향 prior
        time_stop_sessions=2,
        # 지평 = DAY. 근거(실존 필드만): ①``time_stop_sessions=2`` — 미도달 시 2세션째에 시장가
        # 청산(집행부 stockbot/execution/us_shadow_book.py::_manage_open_position ``held >= pos.time_stop_sessions``)
        # ②``match_types={"GAP_FOLLOW"}`` = us_scan ``_select_strategy_top_k`` 의 intraday 코호트.
        # 국장 ``strategy_spec.eod_flatten`` 같은 **당일 강제청산 규율은 미장에 없다** — 여기서 DAY 는
        # "당일 flatten"이 아니라 "≤2세션 초단기 지평"을 뜻한다(오버나이트 가능).
        sleeve="DAY",
        # 갭 유지 전제: 무효화 = 전일 고가(갭 하단) 이탈 — 갭이 레인지 대비 얕으면(사다리가 앵커
        # 아래) 시나리오 미성립 = "갭 메워진 가격대 물타기"(F5) 구조 차단.
        stop_anchor="prior_high",
        # 그 앵커는 노이즈 버퍼가 아니라 전제 사망 좌표다 — ATR 하한 확대·단일 leg 강등 모두 금지.
        stop_is_thesis_invalidation=True,
        # 하방 터치: leg1 = capture - 0.1*R1 < capture(갭 후 얕은 눌림을 기다린다) → pre-entry
        # 스톱 하회 = 갭 소멸 = 셋업 실패. 상방 트리거가 아니다.
        entry_archetype="pullback",
        # 대기 금지. 갭 지속 전제에서 "더 깊은 눌림"은 유리한 자리가 아니라 **전제가 죽는 방향**이다
        # (stop_is_thesis_invalidation=True 와 같은 뿌리) — 기다릴수록 사려는 것이 사라진다.
        wait_policy=US_WAIT_POLICY_OFF,
        # 갭 하단(전일 고가) 회복 실패 = 계획 스톱보다 먼저 발화하는 전제 사망.
        invalidation_token="gap_fill",
    ),
    UsStrategySeed(
        strategy_id="US-S04_VOLUME_SURGE",
        playbook="INTRADAY_MOMENTUM_CHASE",
        match_types=frozenset({"INTRADAY_MOMENTUM"}),
        leg1_offset_range=0.15,
        leg2_depth_range=0.35,
        stop_buffer_range=0.2,
        target_r=2.0,
        time_stop_sessions=2,
        # 지평 = DAY. 근거: ``time_stop_sessions=2`` + ``match_types={"INTRADAY_MOMENTUM"}``
        # (S01 과 같은 us_scan intraday 코호트). 당일 flatten 규율 부재는 S01 주석과 동일.
        sleeve="DAY",
        # 하방 터치: leg1 = capture - 0.15*R1 < capture.
        entry_archetype="pullback",
        # 대기 금지 — playbook 이 INTRADAY_MOMENTUM_CHASE 다. 발화 중인 모멘텀에서 더 좋은 자리를
        # 기다리는 것은 셋업의 전제(지금 움직이고 있다)와 정면 충돌한다.
        wait_policy=US_WAIT_POLICY_OFF,
        # 이 시드의 진짜 무효화는 **거래량 급증의 소멸**인데, shadow 폴은 ``last`` 하나만 보고
        # 장중 거래량 producer 가 없다(us_shadow_book.on_quote 인자 확인 — 가격 1축). 이름만
        # 붙여 '평가했다'는 인상을 남기지 않고 미지원으로 각인한다.
        invalidation_unsupported=("volume_surge_collapse",),
    ),
    UsStrategySeed(
        strategy_id="US-S02_52W_HIGH_PULLBACK",
        playbook="SWING_PULLBACK_BUY",
        match_types=frozenset({"SWING_BREAKOUT", "SWING_TREND"}),
        leg1_offset_range=0.25,  # 스윙 — 더 깊은 1차 대기(고점 추격 억제)
        leg2_depth_range=0.5,
        stop_buffer_range=0.3,
        target_r=2.5,
        time_stop_sessions=8,
        # 지평 = SWING. 근거: ①``time_stop_sessions=8`` (S01/S04 의 4배 — 오버나이트 보유 전제)
        # ②``match_types={"SWING_BREAKOUT","SWING_TREND"}`` = us_scan swing 코호트이고 그 상한이
        # ``US_SCAN_SWING_TOP_N``(stockbot/app/us_scan_runner.py — "EOD 스윙 슬리브 상한").
        sleeve="SWING",
        # 하방 터치: leg1 = capture - 0.25*R1 < capture(고점 추격 억제 = 내려오길 기다린다).
        entry_archetype="pullback",
        # **대기 허용** — 이 시드만 켠다. 근거: ①셋업 자체가 "눌림을 산다"라 더 깊은 눌림은 전제와
        # 정합(S01/S04 와 정반대) ②지평이 SWING(8세션)이라 진입 1분 지연의 기회비용이 지평 대비
        # 무시할 수준 ③2026-09-02 실계획 21건이 전부 이 시드였다(DK-18 S4 실측) = 미장 마켓어블
        # 즉시체결 5/6 이 발생한 자리도 여기다. 정책 형상 = us_entry_band.US_WAIT_LEVEL_GAP_V1.
        wait_policy=US_WAIT_POLICY_LEVEL_GAP_V1,
        # 이 시드의 구조 무효화 좌표는 계획 스톱(prior_low - 0.3*R1) **그 자체**라 별도 토큰이
        # 없다. 스톱보다 먼저 발화할 독립 구조 축(추세선·이평 이탈)은 후보 파일에 레벨이 없어
        # 평가 불가 — 날조 대신 미지원으로 각인한다.
        invalidation_unsupported=("trend_structure_break",),
    ),
    # ── DK-18 U-C: EVENT_DRIVEN 사장 레인 해소 ────────────────────────────────────────
    # 문제(실측): ``us_scout._derive_types`` 는 완료봉 RVOL>=2 ∧ 완료 종가수익률>=2% 인 종목에
    # ``EVENT_DRIVEN`` 을 붙이고 ``us_scan._select_strategy_top_k`` 가 그 코호트에 매일 5슬롯
    # (``US_SCAN_EVENT_TOP_N``, 후보 25 중 20%)을 배정하는데, 위 시드 어느 것도 그 타입을 받지
    # 않아 전량이 ``us_scenario.build_us_scenarios`` 의 ``no_seed_match`` gap 으로 죽었다
    # (2026-09-01~04 실후보 41건 · 전 이력 138건 — 다른 타입과 겹치지 않는 순수 EVENT_DRIVEN 만).
    # 즉 스캔 폭의 20%가 "관측은 하되 계획으로는 절대 전환되지 않는" 레인이었다.
    #
    # 지평 = **SWING**(DAY 아님). 근거는 생성 조건이 전부 **완료 일봉 사실**이라는 것이다 —
    # RVOL_20 과 종가수익률은 어제 봉이 닫힌 뒤에만 확정되므로 이 시드가 사는 이벤트는 이미
    # 지나간 세션의 사건이고, 계획은 그 다음 세션 이후의 **지속(드리프트)** 을 산다. 당일
    # 장중 사실(시가 갭·시간보정 거래량)을 쓰는 S01/S04 와 데이터 성격이 다르므로 DAY 를
    # 선언하지 않는다(선언은 파생이 아니라 사실 진술 — sleeve 필드 주석 참조).
    #
    # ⚠️ 레지스트리 **위치가 계약**이다: ``match_seed`` 는 첫 매칭을 채택하므로 이 시드는 반드시
    # S02 **뒤**에 온다. EVENT_DRIVEN 과 SWING_TREND/SWING_BREAKOUT 을 동시에 단 후보
    # (2026-09-01~04 실측 15건)는 앞서던 S02 를 그대로 유지해야 기존 계획 좌표가 보존된다 —
    # 앞에 끼우면 그 15건의 계획이 통째로 다른 시드로 갈아타 과거 표본과 비교 불가가 된다.
    # 잠금 = tests/unit/test_us_catalog.py::TestEventDrivenSeedPriority.
    UsStrategySeed(
        strategy_id="US-S05_EVENT_CONTINUATION",
        # 어휘 재사용(신조어 0). S01 과 같은 playbook 을 쓰지만 귀속 키는 ``strategy_id`` 라
        # 성과 축이 섞이지 않는다 — playbook 은 "무엇을 사는 이야기인가"의 라벨이고, 두 시드는
        # 같은 이야기(이벤트 지속)를 **다른 데이터 지평**(당일 갭 vs 완료봉)에서 산다.
        playbook="EVENT_CONTINUATION",
        match_types=frozenset({"EVENT_DRIVEN"}),
        # ── geometry: 전부 UNMEASURED_PRIOR(측정 표본 0 — 아래 근거는 파생 규칙이지 최적값 주장이
        #    아니다). 자의 상수를 만들지 않고 **이미 선언된 값에서만** 파생한다.
        # leg1 0.15 = 기존 선언 어휘 재사용(S04 와 동일 값)이며 S02(0.25)보다 **얕다**.
        #   왜 얕은가: 이벤트 봉은 그 세션에 이미 재평가가 끝난 자리라 되돌림 창이 짧다(깊은 눌림을
        #   기다리면 미체결로 레인이 다시 죽는다 — 사장 레인 해소가 이 시드의 목적이다).
        #   부수 효과(항등식): 스톱 앵커가 prior_low 로 고정이라 1차가 얕을수록 스톱거리가 넓어져
        #   cost/R 이 **낮아진다**(us_scenario.plan_cost_r 상수 주석의 항등식).
        leg1_offset_range=0.15,
        # leg2/stop 버퍼 = S02 값 그대로. 사다리 깊이와 구조 버퍼는 **지평(오버나이트 보유가
        # 흡수해야 할 노이즈 폭)** 의 함수지 이벤트 유무의 함수가 아니다 — 같은 SWING 슬리브에서
        # 두 시드가 다른 폭을 쓸 근거가 아직 없다(있다고 주장하려면 측정이 먼저다).
        leg2_depth_range=0.5,
        stop_buffer_range=0.3,
        # target 2.0 = 이벤트 계열 선언값(S01/S04) 재사용. S02 의 2.5 를 쓰지 않는 이유 = 아래
        # time_stop 이 S02 의 절반이라, 같은 배수를 요구하면 도달 전에 시간청산되는 구조가 된다
        # (목표 배수와 보유 지평은 같이 움직여야 한다). cost/R 상한 0.35 의 손익분기 승률 여유는
        # 2.0R 기준으로도 이미 계산돼 있다(us_scenario DEFAULT_US_MAX_COST_R 주석 = 45.0%).
        target_r=2.0,
        # time_stop 4 = 기존 선언 두 값의 **기하 중간**(sqrt(2 x 8) = 4). 이벤트 계열(S01/S04 = 2)
        # 보다 길고 추세추종(S02 = 8)보다 짧다 — 이 시드는 당일 사건이 아니라 완료된 사건의
        # 드리프트를 사지만, 그 드리프트는 추세추종처럼 무한정 이어지는 축이 아니다.
        time_stop_sessions=4,
        sleeve="SWING",
        # 구조 하단(전일 저가) 앵커 = S02 와 동일. 이벤트 봉의 저가를 잃는 것 = 그 세션의 상승분
        # **전량 되돌림** = 이벤트 되돌림 무효화 그 자체다(그래서 별도 무효화 토큰이 필요 없다).
        stop_anchor="prior_low",
        # False = 노이즈 버퍼(ATR 스톱 하한·단일 leg 강등 허용). S02 와 같은 판단이다 — 버퍼
        # (0.3*R1)를 단 스톱은 정의상 "구조 하단 + 노이즈 여유"이지 S01 의 갭 하단 같은 전제 사망
        # 좌표(버퍼 없는 경계)가 아니다. 명시 선언으로 남긴다(기본값에 기대지 않는다).
        stop_is_thesis_invalidation=False,
        # 하방 터치: leg1 = capture - 0.15*R1 < capture.
        entry_archetype="pullback",
        # 대기 금지 — S01/S04 와 같은 뿌리다. 이벤트 지속 전제에서 "더 깊은 눌림"은 유리한 자리가
        # 아니라 이벤트가 소멸하는 방향이라, 기다릴수록 사려던 것이 사라진다. S02 가 대기를 켠 것은
        # 그 셋업의 전제 자체가 "눌림을 산다"이기 때문이고 여기엔 해당하지 않는다.
        wait_policy=US_WAIT_POLICY_OFF,
        # 무효화 토큰 없음(None) — 날조 금지. 등재 토큰은 ``gap_fill``(앵커 = prior_high) 하나인데
        # 이 시드엔 두 이유로 쓸 수 없다: ①의미 — 완료 이벤트 봉의 고가를 밑도는 것은 우리가
        # **사려는 눌림 그 자체**지 전제 사망이 아니다 ②기하 — 이 시드의 capture 는 완료 종가라
        # 항상 prior_high >= capture > leg1 이고, us_scenario 는 ``stop < level < leg1`` 인 앵커만
        # 싣는다 = 선언해도 전건이 미지원으로 강등된다(2026-09-01~04 실후보 41건 전수 확인).
        # 새 토큰을 만들지 않은 이유 = 이벤트 되돌림 축은 이미 계획 스톱이 담당하고(위 stop_anchor
        # 주석), 그 밖의 축은 아래처럼 센서가 없다.
        invalidation_token=None,
        # 진짜 남는 무효화 축 = **거래량 급증의 소멸**(RVOL 정상화)인데 shadow 폴은 ``last`` 한 축만
        # 본다(us_shadow_book.on_quote — 가격 1축). S04 와 동일한 센서 부재라 **같은 이름**을 쓴다
        # (같은 결손에 두 어휘를 만들면 집계가 갈린다).
        invalidation_unsupported=("volume_surge_collapse",),
    ),
)


if len({seed.strategy_id for seed in US_STRATEGY_SEEDS}) != len(US_STRATEGY_SEEDS):
    raise RuntimeError(
        "US_STRATEGY_SEEDS has duplicate strategy_id — 아래 슬리브 맵이 조용히 덮어써져 성과가 "
        "엉뚱한 지평으로 귀속된다"
    )

# 진입 시 동결된 strategy_id → 지평 슬리브. 성과 귀속(stockbot/surface/dashboard/us_shadow_perf_reader.py)의 SSOT.
US_SLEEVE_BY_STRATEGY_ID: dict[str, str] = {
    seed.strategy_id: seed.sleeve for seed in US_STRATEGY_SEEDS
}


# 슬리브 **선언** revision — ``{strategy_id: sleeve}`` 만 해싱한다.
# ``us_shadow_approval.strategy_revision``(시드 전 필드 sha256)과 목적이 다르다: 저쪽은 geometry 를
# 한 번만 조정해도 값이 바뀌므로(DK-18 S4 에서 실제로 3종 전부 바뀜 — S02 9ba131b1→c003f333) 그것을
# 슬리브 귀속 게이트로 쓰면 지평과 무관한 튜닝마다 과거 표본이 통째로 UNKNOWN 이 되어 축이 죽는다.
# 이 값은 **지평이 재선언될 때만** 바뀌므로 "과거 표본이 현재 선언으로 재귀속되는" 사건만 정확히 잡는다.
def sleeve_declaration_revision(seeds: tuple[UsStrategySeed, ...]) -> str:
    """``{strategy_id: sleeve}`` 만으로 만든 지평 선언 revision(geometry 변경에 불변).

    ⚠️ 이 값은 맵 **전체**의 지문이라 기존 시드의 지평을 하나도 바꾸지 않고 **새 시드를 추가**하기만
    해도 회전한다. 그래서 이 값은 **귀속 게이트로 쓰지 않는다** — 그 자리는 W7(2026-09-05)에서
    :func:`strategy_sleeve_revision`(전략 1건 지문)으로 좁혔다. 여기 남는 용도는 "지금 선언 전체가
    무엇인가"의 표시·비교 좌표 하나뿐이다(dashboard/us_shadow_perf_reader.py 의
    ``coverage.revision_check.current``).
    """
    declaration = {seed.strategy_id: seed.sleeve for seed in seeds}
    encoded = json.dumps(declaration, sort_keys=True, separators=(",", ":"))
    return "us-sleeve-" + hashlib.sha256(encoded.encode()).hexdigest()[:24]


US_SLEEVE_DECLARATION_REVISION: str = sleeve_declaration_revision(US_STRATEGY_SEEDS)

# 진입 스냅샷에 찍는 **전략 1건**의 지평 지문 접두어. 맵 전체 지문(``us-sleeve-``)과 접두어를
# 나눠 둬서, 원장에 남은 문자열만 보고 "어느 판정 규약으로 찍힌 스탬프인가"를 알 수 있다.
_STRATEGY_SLEEVE_REVISION_PREFIX = "us-sleeve1-"


def strategy_sleeve_revision(strategy_id: str | None) -> str | None:
    """전략 1건의 지평 지문(``{strategy_id: sleeve}`` 단일 항목 해시). 미등록은 ``None``.

    **왜 맵 전체가 아니라 전략 1건인가(W7 수리 · DK-18 U-C 결함)**: 귀속 게이트가 맵 전체 지문을
    쓰면 *기존 시드의 지평을 하나도 바꾸지 않고 새 시드를 추가하기만 해도* 값이 회전해, 성과 리더가
    과거 표본 전부를 ``SLEEVE_REVISION_MISMATCH`` 로 격리한다(축이 통째로 죽는다). 실제로 S05 추가가
    그 회전을 일으켰고, 그 시점 실피해가 0 이었던 것은 청산 표본이 0 이었기 때문일 뿐이다.

    전략 1건 지문은 **그 전략의 지평이 재선언될 때만** 바뀐다 — 게이트가 잡아야 하는 사건
    ("이 표본을 지금 선언으로 귀속해도 되나")과 정확히 같은 집합이다. 시드 추가·삭제·geometry 튜닝
    어느 것에도 반응하지 않는다.

    생산자 = ``us_trade/manage/us_shadow_book.py`` 의 ENTRY_SNAPSHOT 발행부(``feature_snapshot
    ["sleeve_revision"]``) · 소비자 = ``dashboard/us_shadow_perf_reader.py::_sleeve_attribution``.
    """
    if strategy_id is None:
        return None
    sleeve = US_SLEEVE_BY_STRATEGY_ID.get(strategy_id)
    if sleeve is None:
        return None
    encoded = json.dumps({strategy_id: sleeve}, sort_keys=True, separators=(",", ":"))
    return _STRATEGY_SLEEVE_REVISION_PREFIX + hashlib.sha256(encoded.encode()).hexdigest()[:24]


def seed_sleeve(strategy_id: str | None) -> str | None:
    """진입 시 동결된 ``strategy_id`` → 지평 슬리브. 미상/미등록은 ``None``(추정 금지)."""
    if strategy_id is None:
        return None
    return US_SLEEVE_BY_STRATEGY_ID.get(strategy_id)


def match_seed(
    candidate_types: tuple[str, ...] | list[str], *, shadow_eligible_only: bool = True,
) -> UsStrategySeed | None:
    """첫 매칭 시드. 기본은 Shadow 권한이 있는 시드만 반환한다."""
    types = set(candidate_types or ())
    for seed in US_STRATEGY_SEEDS:
        if (
            types & seed.match_types
            and (not shadow_eligible_only or seed.authority == "SHADOW_ELIGIBLE")
        ):
            return seed
    return None
