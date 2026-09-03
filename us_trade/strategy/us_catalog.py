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
