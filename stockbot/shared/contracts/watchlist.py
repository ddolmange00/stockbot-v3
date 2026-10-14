"""Watchlist curation contracts — durable thesis class + current action vocabulary."""
from __future__ import annotations

from dataclasses import dataclass

# 큐레이션 레코드의 ``classification`` 최대 길이. 스토어(:mod:`stockbot.scenario.watchlist(2026-10-14 삭제)`)와 표면
# 라우트가 같은 상한을 봐야 한다 — 리터럴을 두 곳에 두면 한쪽만 늘려 저장이 조용히 거부된다.
WATCHLIST_CLASSIFICATION_MAX_LEN = 64
WATCHLIST_ACTION_STATE_MAX_LEN = 64
LLM_WATCHLIST_ACTOR = "llm_shadow_plan"
LLM_WATCHLIST_REQUEST_PREFIX = "llm-watch-"

# ``classification`` 은 **기업 투자 가설**만 소유한다. 매매 행동을 같은 필드에 넣으면 코어 종목을
# 익절 후 재진입 대기로 바꾸는 순간 코어 가설이 사라진다. 현재 행동은 아래 ``action_state`` 축이다.
# 스토어는 레거시/다른 표면 호환을 위해 자유문자열을 허용하고, 이 집합은 데스크 권장 어휘의 SSOT다.
WATCHLIST_CLASSIFICATION_CORE_ADMISSION = "core_admission_candidate"
WATCHLIST_CLASSIFICATION_THEME = "theme_tracking"
WATCHLIST_CLASSIFICATIONS = frozenset({
    WATCHLIST_CLASSIFICATION_CORE_ADMISSION,
    WATCHLIST_CLASSIFICATION_THEME,
})

# ``action_state`` 는 지금 다음에 할 행동을 소유한다. 포지션 원장의 체결 사실을 대체하지 않으며,
# 관심종목 큐레이션/의사결정 표면에서만 쓰인다.
WATCHLIST_ACTION_MONITOR = "monitor"
WATCHLIST_ACTION_SETUP_WAIT = "setup_wait"
WATCHLIST_ACTION_ACCUMULATING = "accumulating"
WATCHLIST_ACTION_HOLDING = "holding"
WATCHLIST_ACTION_TRIMMING = "trimming"
WATCHLIST_ACTION_REENTRY_WAIT = "reentry_wait"
WATCHLIST_ACTION_STATES = frozenset({
    WATCHLIST_ACTION_MONITOR,
    WATCHLIST_ACTION_SETUP_WAIT,
    WATCHLIST_ACTION_ACCUMULATING,
    WATCHLIST_ACTION_HOLDING,
    WATCHLIST_ACTION_TRIMMING,
    WATCHLIST_ACTION_REENTRY_WAIT,
})

# v1 원장 호환 전용. 과거에는 행동이 classification 축에 저장됐다. 새 레코드 생산자는 사용 금지하고
# WatchlistRecord.from_dict 가 새 축으로 옮긴다.
WATCHLIST_LEGACY_CLASSIFICATION_SETUP_WAIT = "short_term_watch"
WATCHLIST_LEGACY_CLASSIFICATION_REENTRY = "reentry_watch"


class WatchlistProvenanceError(ValueError):
    pass


_CONTEXTS = frozenset({
    "AUTO_SCAN", "DISCOVER", "COMPANY_ANALYSIS", "AUTO", "POSITIONS", "WATCHLIST",
})


def _required(value: object, name: str) -> str:
    if not isinstance(value, str) or not value.strip():
        raise WatchlistProvenanceError(f"{name} must be a non-empty string")
    return value


@dataclass(frozen=True)
class WatchlistRegistrationProvenance:
    """References owning records; never copies prices, scores, or calculated market facts."""

    source_context: str
    symbol: str
    market: str
    candidate_id: str | None = None
    scan_run_id: str | None = None
    bar_revision: str | None = None
    feature_revision: str | None = None
    workspace_id: str | None = None
    analysis_id: str | None = None
    analysis_revision: str | None = None
    evidence_set_id: str | None = None
    scenario_id: str | None = None
    scenario_revision: str | None = None
    position_id: str | None = None

    def __post_init__(self) -> None:
        if self.source_context not in _CONTEXTS:
            raise WatchlistProvenanceError(
                f"source_context must be one of {sorted(_CONTEXTS)}, got {self.source_context!r}"
            )
        _required(self.symbol, "symbol")
        _required(self.market, "market")
        candidate = (self.candidate_id, self.scan_run_id, self.bar_revision)
        if any(value is not None for value in candidate) and not all(
            isinstance(value, str) and value.strip() for value in candidate
        ):
            raise WatchlistProvenanceError(
                "candidate identity requires candidate_id, scan_run_id, and bar_revision"
            )
        analysis = (self.analysis_id, self.analysis_revision, self.evidence_set_id)
        if any(value is not None for value in analysis) and not all(
            isinstance(value, str) and value.strip() for value in analysis
        ):
            raise WatchlistProvenanceError(
                "analysis identity requires analysis_id, analysis_revision, and evidence_set_id"
            )
        scenario = (self.scenario_id, self.scenario_revision)
        if any(value is not None for value in scenario) and not all(
            isinstance(value, str) and value.strip() for value in scenario
        ):
            raise WatchlistProvenanceError(
                "scenario identity requires scenario_id and scenario_revision"
            )
        for name in ("feature_revision", "workspace_id", "position_id"):
            value = getattr(self, name)
            if value is not None:
                _required(value, name)
        if not any((self.candidate_id, self.analysis_id, self.scenario_id, self.position_id)):
            raise WatchlistProvenanceError("at least one owning identity reference is required")

    def to_dict(self) -> dict[str, str]:
        return {
            key: value
            for key, value in self.__dict__.items()
            if value is not None
        }

    @classmethod
    def from_dict(cls, raw: object) -> WatchlistRegistrationProvenance:
        if not isinstance(raw, dict):
            raise WatchlistProvenanceError("registration provenance must be an object")
        unknown = set(raw) - set(cls.__dataclass_fields__)
        if unknown:
            raise WatchlistProvenanceError(
                f"registration provenance has unknown fields: {sorted(unknown)}"
            )
        try:
            return cls(**{
                name: raw.get(name)
                for name in cls.__dataclass_fields__
            })
        except TypeError as exc:
            raise WatchlistProvenanceError(f"invalid registration provenance: {exc}") from exc


__all__ = [
    "LLM_WATCHLIST_ACTOR",
    "LLM_WATCHLIST_REQUEST_PREFIX",
    "WATCHLIST_ACTION_ACCUMULATING",
    "WATCHLIST_ACTION_HOLDING",
    "WATCHLIST_ACTION_MONITOR",
    "WATCHLIST_ACTION_REENTRY_WAIT",
    "WATCHLIST_ACTION_SETUP_WAIT",
    "WATCHLIST_ACTION_STATES",
    "WATCHLIST_ACTION_STATE_MAX_LEN",
    "WATCHLIST_ACTION_TRIMMING",
    "WATCHLIST_CLASSIFICATIONS",
    "WATCHLIST_CLASSIFICATION_CORE_ADMISSION",
    "WATCHLIST_CLASSIFICATION_MAX_LEN",
    "WATCHLIST_CLASSIFICATION_THEME",
    "WATCHLIST_LEGACY_CLASSIFICATION_REENTRY",
    "WATCHLIST_LEGACY_CLASSIFICATION_SETUP_WAIT",
    "WatchlistProvenanceError",
    "WatchlistRegistrationProvenance",
]
