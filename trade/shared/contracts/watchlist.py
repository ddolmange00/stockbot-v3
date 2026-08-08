"""Watchlist curation contracts — registration provenance + operator classification vocabulary."""
from __future__ import annotations

from dataclasses import dataclass

# 큐레이션 레코드의 ``classification`` 최대 길이. 스토어(:mod:`trade.strategy.watchlist`)와 표면
# 라우트가 같은 상한을 봐야 한다 — 리터럴을 두 곳에 두면 한쪽만 늘려 저장이 조용히 거부된다.
WATCHLIST_CLASSIFICATION_MAX_LEN = 64

# 운영자 분류 어휘(SC-5). **스토어는 자유문자열을 계속 허용**하고(구 레코드·다른 표면 호환), 이
# 집합은 "데스크가 사용자에게 권하는 코드"의 SSOT 다 — 화면이 자기 목록을 들면 원장에 남는 코드가
# 화면마다 갈린다(포트폴리오 REMOVE_REASONS 와 같은 규율). 표시 라벨은 표시 계층이 소유한다.
#   · core_admission_candidate = 재무·사업 품질 근거가 있는 코어/유망주 후보
#   · short_term_watch         = 유효 시나리오가 있었지만 좋은 진입 자리를 못 받은 감시
#   · reentry_watch            = 계획 익절/축소 뒤 다음 진입 구조를 기다리는 재편입 후보
#   · theme_tracking           = 테마/기술 주도주 추적(기업 품질 판정 이전 단계)
WATCHLIST_CLASSIFICATION_CORE_ADMISSION = "core_admission_candidate"
WATCHLIST_CLASSIFICATION_SETUP_WAIT = "short_term_watch"
WATCHLIST_CLASSIFICATION_REENTRY = "reentry_watch"
WATCHLIST_CLASSIFICATION_THEME = "theme_tracking"
WATCHLIST_CLASSIFICATIONS = frozenset({
    WATCHLIST_CLASSIFICATION_CORE_ADMISSION,
    WATCHLIST_CLASSIFICATION_SETUP_WAIT,
    WATCHLIST_CLASSIFICATION_REENTRY,
    WATCHLIST_CLASSIFICATION_THEME,
})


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
    "WATCHLIST_CLASSIFICATIONS",
    "WATCHLIST_CLASSIFICATION_CORE_ADMISSION",
    "WATCHLIST_CLASSIFICATION_MAX_LEN",
    "WATCHLIST_CLASSIFICATION_REENTRY",
    "WATCHLIST_CLASSIFICATION_SETUP_WAIT",
    "WATCHLIST_CLASSIFICATION_THEME",
    "WatchlistProvenanceError",
    "WatchlistRegistrationProvenance",
]
