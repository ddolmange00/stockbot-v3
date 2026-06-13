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

WHAT THE TOGGLE DOES (원칙 G — measure-then-weight preserved):
The toggle controls ONLY whether an engine's vote/tag/level is PRODUCED. It does NOT change
family_scores (still {} for every engine) and does NOT change ranking (still scout_score only).
Turning an engine on adds its measurement tag and, for ENTRY_SETUP engines, the playbook/levels a
watcher may later act on; it never injects an un-measured weight. Turning it off simply stops
producing that engine's tag. This is a pure wiring layer over the existing engines.

DRIFT GUARD: the engine NAMES here MUST match specialist_runner._ENGINES exactly (a name with a
spec but no function, or vice versa, is a bug). test_engine_registry enforces this — the registry
is metadata + toggle, _ENGINES is the function table, and the two are joined by name.
"""
from __future__ import annotations

from dataclasses import dataclass
from enum import StrEnum

from common.utils.env_loader import Settings

__all__ = [
    "ENGINE_REGISTRY",
    "EngineCategory",
    "EngineRole",
    "EngineSpec",
    "EngineToggleConfig",
    "all_engine_names",
    "get_engine_spec",
    "registry_engine_names",
]


class EngineCategory(StrEnum):
    """When an engine runs (its cadence in the funnel)."""

    ALWAYS = "always"            # every scout-passed candidate (liquidity/regime/close_strength)
    DAILY_STRUCTURE = "daily"    # when daily history was wired/attached (archetype detectors)


class EngineRole(StrEnum):
    """How an engine's output feeds trading — the answer to '언제 어떻게 참고되는지'."""

    ENTRY_SETUP = "entry_setup"  # emits an allowed_playbook + key_levels a watcher can trigger on
    CONTEXT = "context"          # measurement tag only (strength/overbought/alignment) — no entry
    COHORT_AXIS = "cohort_axis"  # always-on classification tag for stratified measurement
    INFRA = "infra"              # funnel infrastructure (liquidity assessment)


@dataclass(frozen=True)
class EngineSpec:
    """Declarative metadata for one engine. ``name`` MUST equal the specialist_runner._ENGINES key.

    ``pattern`` = the chart/signal it detects (Korean). ``emits_playbooks`` = entry playbooks it
    stamps when DETECTED (empty for CONTEXT/COHORT — they never claim an entry). ``measured`` =
    whether a forward-verdict sample has justified weighting it (currently False for all — every
    engine is family_scores={} / measure-first).
    """

    name: str
    category: EngineCategory
    role: EngineRole
    pattern: str
    emits_playbooks: tuple[str, ...] = ()
    default_enabled: bool = True
    measured: bool = False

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
    EngineSpec("reversal_confirmation_engine", EngineCategory.DAILY_STRUCTURE, EngineRole.COHORT_AXIS,
               "falling-knife 반전 확정(반등봉/항복거래량) 분류축",
               emits_playbooks=()),
    # --- DAILY_STRUCTURE: entry setups (playbook + level emit) ---
    EngineSpec("vcp_engine", EngineCategory.DAILY_STRUCTURE, EngineRole.ENTRY_SETUP,
               "VCP(변동성 수축 패턴) 베이스 → pivot 돌파. resistance=pivot·support=base low",
               emits_playbooks=("SWING_BREAKOUT",)),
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
    EngineSpec("anchored_vwap_engine", EngineCategory.DAILY_STRUCTURE, EngineRole.CONTEXT,
               "Event-anchored VWAP 동적 지지/저항 context. 근접 시 support 레벨 제공",
               emits_playbooks=()),
    EngineSpec("mtf_confluence_engine", EngineCategory.DAILY_STRUCTURE, EngineRole.CONTEXT,
               "다중 시간프레임(일봉∧주봉) 추세 합치 — 다른 setup을 강화하는 CONTEXT 필터",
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
