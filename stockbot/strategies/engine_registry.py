"""Engine registry — single source of truth for WHICH scanner engines exist, WHAT they detect,
HOW they feed trading, and WHETHER they are toggled on (대표님 비전 ①②).

WHY THIS EXISTS:
Before this, the set of specialist engines that run was scattered across static lists
(engine_router._ALWAYS_RUN / _DAILY_STRUCTURE_ENGINES) with no way to turn an engine on/off by
name, and each engine's "what pattern / when referenced" lived only in its adapter docstring.
This module makes the engine set DECLARATIVE: one EngineSpec per engine carries its name,
category (run cadence), role (how it feeds trading), the chart/signal pattern it detects, the
entry playbooks it stamps, and a default on/off flag. engine_router derives the run list from
here, filtered by a config-overridable toggle — so an operator can disable an engine by name
without touching code and without any "함수 꼬임" (the registry loop just skips it).

WHAT THE TOGGLE DOES:
The toggle controls ONLY whether an engine's vote/tag/level is PRODUCED. Ranking/weight wiring is
a separate layer (prior-first, 대표님 2026-07-02: 이론 prior 로 채우고 shadow 성과로 조정). Turning
an engine on adds its tag and, for ENTRY_SETUP engines, the playbook/levels a watcher may act on.
Turning it off stops producing that engine's tag — the isolation switch for an underperforming
strategy while it is being fixed (default = enabled; shadow 는 실자본이 아니므로 기본 가동).

DRIFT GUARD: the engine NAMES here MUST match specialist_runner._ENGINES exactly (a name with a
spec but no function, or vice versa, is a bug). test_engine_registry enforces this — the registry
is metadata + toggle, _ENGINES is the function table, and the two are joined by name.
"""
from __future__ import annotations

from dataclasses import dataclass
from enum import StrEnum

from stockbot.shared.utils.env_loader import Settings

__all__ = [
    "ENGINE_REGISTRY",
    "SPECIALIST_CATEGORIES",
    "EngineCategory",
    "EngineRole",
    "EngineSpec",
    "EngineToggleConfig",
    "all_engine_names",
    "get_engine_spec",
    "registry_engine_names",
]


class EngineCategory(StrEnum):
    """When an engine runs (its cadence in the funnel).

    ALWAYS + DAILY_STRUCTURE are the specialist_runner._ENGINES path (uniform
    (ClassifiedCandidate)->SpecialistVote). ENRICH is the signal_enrichment path (provider-gated,
    (symbol,...,provider)->list[SpecialistVote]) — a different signature, so it is toggled at the
    orchestrator's enrich branch rather than via route(). Both paths share one toggle namespace so
    an operator disables ANY engine by name (대표님 비전: ORB 등 분봉 엔진도 끌 수 있게)."""

    ALWAYS = "always"            # every scout-passed candidate (liquidity/regime/close_strength)
    DAILY_STRUCTURE = "daily"    # when daily history was wired/attached (archetype detectors)
    ENRICH = "enrich"            # provider-gated soft signals (supply/news/intraday ORB/VWAP/...)


# Categories whose names must have a matching function in specialist_runner._ENGINES (the uniform
# path). ENRICH lives on the separate enrich_* path, so it is excluded from that drift guard.
SPECIALIST_CATEGORIES: tuple[EngineCategory, ...] = (
    EngineCategory.ALWAYS,
    EngineCategory.DAILY_STRUCTURE,
)


class EngineRole(StrEnum):
    """How an engine's output feeds trading — the answer to '언제 어떻게 참고되는지'."""

    ENTRY_SETUP = "entry_setup"  # emits an allowed_playbook + key_levels a watcher can trigger on
    CONTEXT = "context"          # measurement tag only (strength/overbought/alignment) — no entry
    COHORT_AXIS = "cohort_axis"  # always-on classification tag for stratified measurement
    INFRA = "infra"              # funnel infrastructure (liquidity assessment)


@dataclass(frozen=True)
class EngineSpec:
    """Declarative metadata for one engine. ``name`` MUST equal the specialist_runner._ENGINES key.

    ``pattern`` = the chart/signal it detects (Korean). ``emits_playbooks`` = the DECLARED entry
    playbooks this engine's DETECTED tag grants (empty for CONTEXT/COHORT — they never claim an entry).
    SL1b(2026-07-11): the adapter NO LONGER stamps ``allowed_playbooks`` directly — the ranker
    reconstructs the grant from the carried DETECTED tag via the scan→entry matrix (grant SSOT). This
    field stays the declarative authority surface (firewall pin · ENTRY_SETUP⟺emits_playbooks guard).
    """

    name: str
    category: EngineCategory
    role: EngineRole
    pattern: str
    emits_playbooks: tuple[str, ...] = ()
    default_enabled: bool = True

    def __post_init__(self) -> None:
        if not self.name.strip():
            raise ValueError("EngineSpec.name must be non-empty")
        if not self.pattern.strip():
            raise ValueError(f"EngineSpec.pattern must be non-empty ({self.name})")


# Declared in funnel run order (ALWAYS first, then DAILY_STRUCTURE in the existing route order) so
# registry_engine_names reproduces the legacy route() list byte-identically when nothing is toggled.
ENGINE_REGISTRY: tuple[EngineSpec, ...] = (
    # --- ALWAYS ---
    EngineSpec("liquidity_engine", EngineCategory.ALWAYS, EngineRole.INFRA,
               "유동성 측정(universe 시총·거래대금 hard gate 보조). spread_ok 활성화 조건 부착",
               emits_playbooks=()),
    EngineSpec("regime_engine", EngineCategory.ALWAYS, EngineRole.COHORT_AXIS,
               "KOSPI 시장 레짐 soft 마커(진입 hard gate 제거됨, trader-side 평가). 측정 cohort 축",
               emits_playbooks=()),
    EngineSpec("close_strength_engine", EngineCategory.ALWAYS, EngineRole.CONTEXT,
               "완료 일봉 종가 강도(종가가 레인지 상단+레인지 확장=익일 follow-through 경향)",
               emits_playbooks=()),
    # --- DAILY_STRUCTURE: cohort axes (always-tag) ---
    EngineSpec("trend_state_engine", EngineCategory.DAILY_STRUCTURE, EngineRole.COHORT_AXIS,
               "종목 추세 3-state(UPTREND/DOWNTREND/SIDEWAYS) 분류축",
               emits_playbooks=()),
    EngineSpec("trend_template_engine", EngineCategory.DAILY_STRUCTURE, EngineRole.COHORT_AXIS,
               "Minervini Trend Template(SEPA 가격/MA/52주 7기준) 추세 성숙도 PASS/NEAR/FAIL 분류축",
               emits_playbooks=()),
    EngineSpec("reversal_confirmation_engine", EngineCategory.DAILY_STRUCTURE, EngineRole.COHORT_AXIS,
               "falling-knife 반전 확정(반등봉/항복거래량) 분류축",
               emits_playbooks=()),
    EngineSpec("overhead_supply_engine", EngineCategory.DAILY_STRUCTURE, EngineRole.CONTEXT,
               "매물대(현재가 위 daily-OHLCV imputed VAP 거래량 천장) HEAVY/LIGHT/CLEAR 측정축",
               emits_playbooks=()),
    EngineSpec("limit_up_engine", EngineCategory.DAILY_STRUCTURE, EngineRole.CONTEXT,
               "상한가 거리(KR ±30% 하드 천장 prior_close x1.30까지 남은 상방) NEAR/MID/FAR 측정축",
               emits_playbooks=()),
    # --- DAILY_STRUCTURE: 멀티TF 레벨 맵 L-1~L-3 (S/R 레벨 생산·confluence 합류, playbook 없음) ---
    EngineSpec("weekly_levels_engine", EngineCategory.DAILY_STRUCTURE, EngineRole.CONTEXT,
               "주봉 스윙 지지/저항(현재가 아래 swing-low·위 swing-high) — 멀티TF 레벨 맵 L-1",
               emits_playbooks=()),
    EngineSpec("ma_levels_engine", EngineCategory.DAILY_STRUCTURE, EngineRole.CONTEXT,
               "MA {5,20,60,120,224} 동적 지지/저항(근접 게이트 |price-MA|<=2ATR) — 멀티TF 레벨 맵 L-2",
               emits_playbooks=()),
    EngineSpec("fibonacci_levels_engine", EngineCategory.DAILY_STRUCTURE, EngineRole.CONTEXT,
               "피보나치 되돌림 38.2/50/61.8·확장 127.2/161.8(최근 임펄스) — 멀티TF 레벨 맵 L-3",
               emits_playbooks=()),
    EngineSpec("trendline_levels_engine", EngineCategory.DAILY_STRUCTURE, EngineRole.CONTEXT,
               "빗각(대각) 추세선 지지/저항(동측 swing 피벗 쌍·≥3 터치·무관통·as-of 투영) — 멀티TF 레벨 맵 L-8",
               emits_playbooks=()),
    # --- DAILY_STRUCTURE: entry setups (playbook + level emit) ---
    EngineSpec("vcp_engine", EngineCategory.DAILY_STRUCTURE, EngineRole.ENTRY_SETUP,
               "VCP(변동성 수축 패턴) 베이스 → pivot 돌파. resistance=pivot·support=base low",
               emits_playbooks=("SWING_BREAKOUT",)),
    EngineSpec("cup_handle_engine", EngineCategory.DAILY_STRUCTURE, EngineRole.ENTRY_SETUP,
               "컵앤핸들(O'Neil) — 둥근 U자 컵+얕은 핸들 → pivot 돌파. resistance=pivot·support=handle low",
               emits_playbooks=("SWING_BREAKOUT",)),
    EngineSpec("rectangle_breakout_engine", EngineCategory.DAILY_STRUCTURE, EngineRole.ENTRY_SETUP,
               "사각형/박스 돌파 — 수평 저항/지지 박스 상단 돌파. resistance=box_top·support=box_bottom",
               emits_playbooks=("SWING_BREAKOUT",)),
    EngineSpec("ascending_triangle_engine", EngineCategory.DAILY_STRUCTURE, EngineRole.ENTRY_SETUP,
               "상승삼각형 — 평평 저항+상승 저점 수렴 후 돌파. resistance=flat upper·support=상승 추세선",
               emits_playbooks=("SWING_BREAKOUT",)),
    EngineSpec("bull_flag_engine", EngineCategory.DAILY_STRUCTURE, EngineRole.ENTRY_SETUP,
               "불 플래그 — 강한 flagpole 후 좁은 평행 채널 조정 → 상단 돌파. resistance=flag_upper·support=flag_lower",
               emits_playbooks=("SWING_BREAKOUT",)),
    EngineSpec("falling_wedge_engine", EngineCategory.DAILY_STRUCTURE, EngineRole.ENTRY_SETUP,
               "하락쐐기 — 수렴 하락(상단이 더 가파른) 후 상단 돌파. resistance=upper line·support=lower line",
               emits_playbooks=("SWING_BREAKOUT",)),
    EngineSpec("double_bottom_engine", EngineCategory.DAILY_STRUCTURE, EngineRole.ENTRY_SETUP,
               "더블바텀 W — 두 유사 저점+중간 neckline 돌파. resistance=neckline·support=min(L1,L2)",
               emits_playbooks=("SWING_BREAKOUT",)),
    EngineSpec("symmetrical_triangle_engine", EngineCategory.DAILY_STRUCTURE, EngineRole.ENTRY_SETUP,
               "대칭삼각형 — 낮아지는 고점+높아지는 저점 수렴(coil). 상방 돌파만 진입(방향 중립). resistance=upper·support=lower",
               emits_playbooks=("SWING_BREAKOUT",)),
    EngineSpec("bull_pennant_engine", EngineCategory.DAILY_STRUCTURE, EngineRole.ENTRY_SETUP,
               "불 페넌트 — flagpole 후 소형 수렴 삼각형 → 상단 돌파. resistance=pennant_upper·support=pennant_lower",
               emits_playbooks=("SWING_BREAKOUT",)),
    EngineSpec("inverse_head_shoulders_engine", EngineCategory.DAILY_STRUCTURE, EngineRole.ENTRY_SETUP,
               "역헤드앤숄더 — 좌어깨/머리(최저)/우어깨 + neckline 돌파(반전). resistance=neckline·support=우어깨 저점",
               emits_playbooks=("SWING_BREAKOUT",)),
    EngineSpec("triple_bottom_engine", EngineCategory.DAILY_STRUCTURE, EngineRole.ENTRY_SETUP,
               "트리플바텀 — 세 유사 저점 방어+neckline 돌파(반전). resistance=neckline·support=저점 cluster",
               emits_playbooks=("SWING_BREAKOUT",)),
    EngineSpec("rounding_bottom_engine", EngineCategory.DAILY_STRUCTURE, EngineRole.ENTRY_SETUP,
               "라운딩바텀/소서 — 완만한 U자 베이스(V자 아님) 우측 회복. resistance=left rim·support=saucer low",
               emits_playbooks=("SWING_BREAKOUT",)),
    EngineSpec("island_bottom_engine", EngineCategory.DAILY_STRUCTURE, EngineRole.ENTRY_SETUP,
               "아일랜드 바텀 — 갭다운+갭업으로 고립된 가격섬(강한 반전). resistance=갭업봉 저가·support=island low",
               emits_playbooks=("SWING_BREAKOUT",)),
    # bearish topping / channel = CONTEXT (롱 회피·측정 전용, playbook 없음)
    EngineSpec("descending_triangle_engine", EngineCategory.DAILY_STRUCTURE, EngineRole.CONTEXT,
               "하락삼각형(bearish risk) — 평평 지지+낮아지는 고점, 하단 이탈. support=flat lower·resistance=상단선",
               emits_playbooks=()),
    EngineSpec("double_top_engine", EngineCategory.DAILY_STRUCTURE, EngineRole.CONTEXT,
               "더블탑 M(bearish risk) — 두 유사 고점+neckline 이탈. support=neckline·resistance=double-top cap",
               emits_playbooks=()),
    EngineSpec("head_shoulders_top_engine", EngineCategory.DAILY_STRUCTURE, EngineRole.CONTEXT,
               "헤드앤숄더 탑(bearish risk) — 좌어깨/머리(최고)/우어깨+neckline 이탈. support=neckline·resistance=head",
               emits_playbooks=()),
    EngineSpec("price_channel_engine", EngineCategory.DAILY_STRUCTURE, EngineRole.CONTEXT,
               "가격 채널(상승/하락/수평) — 평행 추세선 context. resistance=upper line·support=lower line",
               emits_playbooks=()),
    EngineSpec("oversold_reversal_engine", EngineCategory.DAILY_STRUCTURE, EngineRole.ENTRY_SETUP,
               "상승추세 내 과매도 반전(mean reversion). support=recent low",
               emits_playbooks=("SWING_PULLBACK_BUY",)),
    EngineSpec("gapdown_reclaim_engine", EngineCategory.DAILY_STRUCTURE, EngineRole.ENTRY_SETUP,
               "갭다운 후 장중 회복(gap fill). 레벨 미날조(gap/recovery fact만)",
               emits_playbooks=("EVENT_GAP_FILL",)),
    EngineSpec("gap_up_continuation_engine", EngineCategory.DAILY_STRUCTURE, EngineRole.CONTEXT,
               "갭업 후 고가 유지(continuation, 종가 진입). vote-only(playbook 변질 회피)",
               emits_playbooks=()),
    EngineSpec("momentum_breakout_engine", EngineCategory.DAILY_STRUCTURE, EngineRole.ENTRY_SETUP,
               "52주 신고가 돌파(모멘텀). resistance=52주 고가(돌파 ref)",
               emits_playbooks=("SWING_BREAKOUT",)),
    EngineSpec("pocket_pivot_engine", EngineCategory.DAILY_STRUCTURE, EngineRole.CONTEXT,
               "포켓 피벗(O'Neil, 상승추세 내 매집 재개). vote-only(clean 진입레벨 부재)",
               emits_playbooks=()),
    EngineSpec("bb_squeeze_engine", EngineCategory.DAILY_STRUCTURE, EngineRole.ENTRY_SETUP,
               "Bollinger 스퀴즈 돌파. resistance=어제 BB 상단(돌파 ref)",
               emits_playbooks=("SWING_BREAKOUT",)),
    EngineSpec("ttm_squeeze_engine", EngineCategory.DAILY_STRUCTURE, EngineRole.ENTRY_SETUP,
               "TTM 스퀴즈 발화(변동성 확장+모멘텀). support=BB 미드라인",
               emits_playbooks=("SWING_BREAKOUT",)),
    EngineSpec("volume_money_surge_engine", EngineCategory.DAILY_STRUCTURE, EngineRole.ENTRY_SETUP,
               "거래대금 폭증+양봉(Llorente). support=폭증봉 저가",
               emits_playbooks=("SWING_TREND_FOLLOW",)),
    EngineSpec("volume_dryup_engine", EngineCategory.DAILY_STRUCTURE, EngineRole.ENTRY_SETUP,
               "거래량 고갈 풀백 재진입(Minervini/Weinstein, VCP 마지막 수축). support=MA20",
               emits_playbooks=("SWING_PULLBACK_BUY",)),
    EngineSpec("pullback_52w_engine", EngineCategory.DAILY_STRUCTURE, EngineRole.ENTRY_SETUP,
               "52주高 풀백 진입(mean-reversion). resistance=52주高·support=MA50",
               emits_playbooks=("SWING_PULLBACK_BUY",)),
    # --- DAILY_STRUCTURE: context tags (vote-only, no entry claim) ---
    EngineSpec("tail_reversion_engine", EngineCategory.DAILY_STRUCTURE, EngineRole.CONTEXT,
               "패닉 급락 반전(De Bondt-Thaler). vote-only(falling-knife 리스크, 바운스 미확정)",
               emits_playbooks=()),
    EngineSpec("connors_rsi_engine", EngineCategory.DAILY_STRUCTURE, EngineRole.CONTEXT,
               "Connors RSI(2) 단기 과매도/과매수 context",
               emits_playbooks=()),
    EngineSpec("crr_engine", EngineCategory.DAILY_STRUCTURE, EngineRole.CONTEXT,
               "CRR(Climax-Reversal-Reclaim) 하락추세 저점매수 — 투매소진+볼륨확장 리클레임 종가. "
               "vote-only(playbook 미부여, 랭커 cross-vote 게이트가 VALUE_PULLBACK_BUY 부여). support 레벨 제공",
               emits_playbooks=()),
    EngineSpec("momentum_pullback_engine", EngineCategory.DAILY_STRUCTURE, EngineRole.ENTRY_SETUP,
               "급등일(거래대금 급증+15% 장대양봉)-되돌림 3-tier 눌림(donsan). T1(8~15%)/T2(15~30%)=얕은 "
               "눌림 진입권한 SWING_PULLBACK_BUY 부여(표준 grant 경로·prior-first). T3(33~55% 통발)=grant "
               "제외·CRR 반전확인 게이트 경유(falling-knife 방어) + T1/T2/T3 측정 cohort. surge_low·지지이평 레벨 제공",
               emits_playbooks=("SWING_PULLBACK_BUY",)),
    EngineSpec("wyckoff_spring_engine", EngineCategory.DAILY_STRUCTURE, EngineRole.ENTRY_SETUP,
               "Wyckoff Spring — 레인지 지지 고거래량 거짓 이탈(vol>=1.5x avg20) 후 1~2봉 내 종가 복귀"
               "(shakeout 트랩·accumulation Phase C). 진입권한 WYCKOFF_SPRING 부여(표준 grant 경로·"
               "배치2 S10). 저거래 Test(vol<=0.7x avg·spring 저점 사수)는 TESTED 가산 태그(측정 분리). "
               "리클레임 지지·spring 저점(무효화 스톱 후보) 레벨 제공",
               emits_playbooks=("WYCKOFF_SPRING",)),
    EngineSpec("anchored_vwap_engine", EngineCategory.DAILY_STRUCTURE, EngineRole.CONTEXT,
               "Event-anchored VWAP 동적 지지/저항 context. 근접 시 support 레벨 제공",
               emits_playbooks=()),
    EngineSpec("mtf_confluence_engine", EngineCategory.DAILY_STRUCTURE, EngineRole.CONTEXT,
               "다중 시간프레임(일봉∧주봉) 추세 합치 — 다른 setup을 강화하는 CONTEXT 필터",
               emits_playbooks=()),
    # --- ENRICH: provider-gated soft signals (signal_enrichment path) ---
    EngineSpec("supply_short", EngineCategory.ENRICH, EngineRole.CONTEXT,
               "외인/기관 동반매수 streak(수급) + 공매도 잔고 급감/급증",
               emits_playbooks=()),
    EngineSpec("news_velocity", EngineCategory.ENRICH, EngineRole.CONTEXT,
               "뉴스 발행 속도 surge(이벤트 관심도)",
               emits_playbooks=()),
    EngineSpec("intraday_signals", EngineCategory.ENRICH, EngineRole.ENTRY_SETUP,
               "분봉 ORB 5분 레인지 / VWAP 리클레임 / 모멘텀 추격(세션 신고가 근접) / 눌림 리테스트"
               "(VWAP 지지 유지 되돌림) 진입권한 — S01·S02·S05·S03d 배선",
               emits_playbooks=("INTRADAY_ORB", "INTRADAY_VWAP_RECLAIM", "INTRADAY_MOMENTUM_CHASE",
                                "INTRADAY_PULLBACK_RETEST")),
    EngineSpec("order_book_imbalance", EngineCategory.ENRICH, EngineRole.CONTEXT,
               "호가 임밸런스(OFI/OBI, Cont-Kukanov-Stoikov)",
               emits_playbooks=()),
    EngineSpec("broker_flow", EngineCategory.ENRICH, EngineRole.CONTEXT,
               "외국계 거래원 순매수 우위(broker flow)",
               emits_playbooks=()),
    EngineSpec("foreign_member", EngineCategory.ENRICH, EngineRole.CONTEXT,
               "외국계 회원사 순매수 추세(장중 시계열)",
               emits_playbooks=()),
    EngineSpec("sector_rs", EngineCategory.ENRICH, EngineRole.CONTEXT,
               "섹터 상대강도(cross-sectional, leading/lagging)",
               emits_playbooks=()),
    EngineSpec("rs_rating", EngineCategory.ENRICH, EngineRole.CONTEXT,
               "IBD RS Rating(per-stock cross-sectional 상대강도 백분위)",
               emits_playbooks=()),
    EngineSpec("factor_momentum", EngineCategory.ENRICH, EngineRole.CONTEXT,
               "residual/dynamic 팩터 모멘텀(시장·섹터 제거 잔차 모멘텀)",
               emits_playbooks=()),
    EngineSpec("fundamentals", EngineCategory.ENRICH, EngineRole.CONTEXT,
               "펀더멘털(Piotroski F-score / SUE earnings surprise)",
               emits_playbooks=()),
    EngineSpec("dart_disclosure", EngineCategory.ENRICH, EngineRole.CONTEXT,
               "DART 공시 리스크(상폐/횡령/감사거절 BLOCK·증자 WARN)",
               emits_playbooks=()),
    EngineSpec("credit_balance", EngineCategory.ENRICH, EngineRole.CONTEXT,
               "신용잔고 급감(반대매매 압력 해소 신호)",
               emits_playbooks=()),
)

# name → spec (built once; names are unique by construction, guarded by test).
_BY_NAME: dict[str, EngineSpec] = {spec.name: spec for spec in ENGINE_REGISTRY}


def get_engine_spec(name: str) -> EngineSpec | None:
    return _BY_NAME.get(name)


def all_engine_names() -> tuple[str, ...]:
    return tuple(spec.name for spec in ENGINE_REGISTRY)


@dataclass(frozen=True)
class EngineToggleConfig:
    """Which engines are turned OFF. Default = nothing disabled (every default_enabled engine runs).

    An engine runs when: it is default_enabled AND its name is not in ``disabled``. Disabling an
    unknown name is a no-op (logged-friendly: an env typo doesn't silently break the funnel, but it
    also doesn't toggle anything). Built from env ``SCAN_DISABLED_ENGINES`` (comma-separated names).
    """

    disabled: frozenset[str] = frozenset()

    @classmethod
    def from_settings(cls, settings: Settings) -> EngineToggleConfig:
        raw = settings.get("SCAN_DISABLED_ENGINES", "") or ""
        names = frozenset(tok.strip() for tok in raw.split(",") if tok.strip())
        return cls(disabled=names)

    def is_enabled(self, name: str) -> bool:
        spec = _BY_NAME.get(name)
        if spec is None:
            return False  # unknown engine name never "enabled"
        return spec.default_enabled and name not in self.disabled


def registry_engine_names(
    category: EngineCategory, config: EngineToggleConfig | None = None
) -> list[str]:
    """Enabled engine names for a category, in registry (funnel) order.

    config=None means no toggle (every default_enabled engine) — reproduces the legacy route()
    list exactly. A disabled or default-off engine is omitted (the funnel simply doesn't call it).
    """
    cfg = config or EngineToggleConfig()
    return [
        spec.name
        for spec in ENGINE_REGISTRY
        if spec.category is category and cfg.is_enabled(spec.name)
    ]
