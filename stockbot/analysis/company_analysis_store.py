"""Atomic durable store for latest per-symbol CompanyAnalysis revisions."""
from __future__ import annotations

from dataclasses import dataclass
from pathlib import Path

from stockbot.shared.contracts.company_analysis import (
    CompanyAnalysis,
    CompanyAnalysisContractError,
    parse_company_analysis,
)
from stockbot.shared.paths import company_analysis_dir, company_analysis_path
from stockbot.shared.utils.atomic_json import JsonStateRead, read_json_state, write_json


@dataclass(frozen=True)
class CompanyAnalysisCatalog:
    analyses: tuple[CompanyAnalysis, ...]
    errors: tuple[tuple[str, str], ...]


class CompanyAnalysisStore:
    def __init__(self, observe_dir: str | Path) -> None:
        self._observe_dir = Path(observe_dir)

    def save(self, analysis: CompanyAnalysis) -> Path:
        path = company_analysis_path(
            self._observe_dir,
            analysis.identity.market,
            analysis.identity.symbol,
        )
        write_json(path, analysis.to_dict())
        return path

    def load(self, market: str, symbol: str) -> CompanyAnalysis | None:
        path = company_analysis_path(self._observe_dir, market, symbol)
        raw = read_json_state(path)
        if raw is JsonStateRead.MISSING:
            return None
        if raw is JsonStateRead.UNREADABLE:
            raise CompanyAnalysisContractError("unreadable JSON")
        return parse_company_analysis(raw)

    def load_all(self) -> CompanyAnalysisCatalog:
        analyses: list[CompanyAnalysis] = []
        errors: list[tuple[str, str]] = []
        root = company_analysis_dir(self._observe_dir)
        if not root.exists():
            return CompanyAnalysisCatalog((), ())
        for path in sorted(root.glob("*.json")):
            raw = read_json_state(path)
            if raw is JsonStateRead.MISSING or raw is JsonStateRead.UNREADABLE:
                errors.append((path.name, "unreadable JSON"))
                continue
            try:
                analyses.append(parse_company_analysis(raw))
            except CompanyAnalysisContractError as exc:
                errors.append((path.name, str(exc)[:300]))
        return CompanyAnalysisCatalog(tuple(analyses), tuple(errors))
