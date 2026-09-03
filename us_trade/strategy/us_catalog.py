"""US shadow strategy seeds v1 (U4) — 독립 레지스트리, playbook 어휘는 shared 재사용.

시드 3종(us_flow/entry/research.md §4 — 데이터 가용 기준 honest gate; ORB/PEAD 는 별도 슬라이스):
U7-a에서 S01/S04는 실제 시가·완료 1분봉·시간보정 거래량 producer가 생긴 뒤 shadow 자격을 얻었다.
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

from trade.shared.contracts.candidate_schema import PLAYBOOKS, SLEEVES

from us_trade.entry.us_entry_band import (
    DOWNWARD_TOUCH_ARCHETYPES,
    UPWARD_TRIGGER_ARCHETYPES,
    US_WAIT_POLICIES,
    US_WAIT_POLICY_LEVEL_GAP_V1,
    US_WAIT_POLICY_OFF,
)

# ── 무효화 토큰 레지스트리(DK-18 S6-①) ────────────────────────────────────────────────
# 시드 전제가 죽는 좌표를 **후보 파일에 실재하는 레벨**로만 선언한다: 토큰 → CandidateKeyLevels 필드명.
# 관측가가 그 레벨 **이하**면 토큰이 발화한다(롱 전용). 여기 없는 토큰은 선언할 수 없다 —
# "판정할 데이터가 없는 무효화"를 이름만 붙여 두면 원장에 '평가했다'는 인상만 남는다.
US_INVALIDATION_ANCHORS: dict[str, str] = {
    # 갭 지속 전제의 사망 = 갭 하단(전일 고가) 회복 실패. 계획 스톱(prior_high - 0.2*R1)보다
    # 0.2*R1 먼저 발화한다 — 스톱은 "이미 메운 뒤"라 그 시점 진입은 죽은 전제를 사는 것이다(F5).
    "gap_fill": "prior_high",
}

# ── 지평 슬리브 축(DK-18 S7 A7) ────────────────────────────────────────────────────────
# 어휘 SSOT = ``candidate_schema.SLEEVES`` {DAY, SWING, CORE}. US 시드는 그중 **DAY/SWING 만**
# 선언할 수 있다: CORE 는 장기 모아가기 자본 버킷인데 US 에는 그 버킷의 체결 장부(국장
# ``core_fills.jsonl`` → ``core_book.json`` 대응물)가 존재하지 않는다 — 미장 코어는 현재 발굴
# 스크린(``us_trade/learn/us_core_screen_forward.py``)까지만 있고 편입·체결 경로가 없다. 시드가
# CORE 를 선언하면 그 성과가 측정 불가 행으로 흘러가므로 선언 자체를 여기서 막는다.
US_SEED_SLEEVES: frozenset[str] = frozenset({"DAY", "SWING"})
if not US_SEED_SLEEVES <= SLEEVES:
    raise RuntimeError(
        "US_SEED_SLEEVES must be a subset of candidate_schema.SLEEVES — 어휘가 갈리면 미장 성과가 "
        f"국장과 다른 축으로 집계된다: extra={sorted(US_SEED_SLEEVES - SLEEVES)}"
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
    # 무의미해진다. 귀속은 선언이지 파생이 아니다(성과 리더 = dashboard/us_shadow_perf_reader.py).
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
        # 청산(집행부 us_trade/manage/us_shadow_book.py::_manage_open_position ``held >= pos.time_stop_sessions``)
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
        # ``US_SCAN_SWING_TOP_N``(us_trade/infra/us_scan_runner.py — "EOD 스윙 슬리브 상한").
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
)


if len({seed.strategy_id for seed in US_STRATEGY_SEEDS}) != len(US_STRATEGY_SEEDS):
    raise RuntimeError(
        "US_STRATEGY_SEEDS has duplicate strategy_id — 아래 슬리브 맵이 조용히 덮어써져 성과가 "
        "엉뚱한 지평으로 귀속된다"
    )

# 진입 시 동결된 strategy_id → 지평 슬리브. 성과 귀속(dashboard/us_shadow_perf_reader.py)의 SSOT.
US_SLEEVE_BY_STRATEGY_ID: dict[str, str] = {
    seed.strategy_id: seed.sleeve for seed in US_STRATEGY_SEEDS
}


# 슬리브 **선언** revision — ``{strategy_id: sleeve}`` 만 해싱한다.
# ``us_shadow_approval.strategy_revision``(시드 전 필드 sha256)과 목적이 다르다: 저쪽은 geometry 를
# 한 번만 조정해도 값이 바뀌므로(DK-18 S4 에서 실제로 3종 전부 바뀜 — S02 9ba131b1→c003f333) 그것을
# 슬리브 귀속 게이트로 쓰면 지평과 무관한 튜닝마다 과거 표본이 통째로 UNKNOWN 이 되어 축이 죽는다.
# 이 값은 **지평이 재선언될 때만** 바뀌므로 "과거 표본이 현재 선언으로 재귀속되는" 사건만 정확히 잡는다.
def sleeve_declaration_revision(seeds: tuple[UsStrategySeed, ...]) -> str:
    """``{strategy_id: sleeve}`` 만으로 만든 지평 선언 revision(geometry 변경에 불변)."""
    declaration = {seed.strategy_id: seed.sleeve for seed in seeds}
    encoded = json.dumps(declaration, sort_keys=True, separators=(",", ":"))
    return "us-sleeve-" + hashlib.sha256(encoded.encode()).hexdigest()[:24]


US_SLEEVE_DECLARATION_REVISION: str = sleeve_declaration_revision(US_STRATEGY_SEEDS)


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
