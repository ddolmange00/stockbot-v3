"""Durable typed ANALYZE_SYMBOL jobs shared by the Desk and external analysis worker."""
from __future__ import annotations

import math
import re
import uuid
from dataclasses import dataclass, replace
from datetime import datetime
from enum import StrEnum
from pathlib import Path

from stockbot.shared.contracts.company_analysis import SupplySnapshot
from stockbot.shared.paths import analysis_job_path, analysis_jobs_dir
from stockbot.shared.utils.atomic_json import JsonStateRead, read_json_state, write_json
from stockbot.shared.utils.time_utils import utc_now_iso

SCHEMA_VERSION = "analyze_symbol_job.v1"

#: Actor of the legacy runner's premarket auto-analysis batch (hundreds of jobs a morning). The
#: analysis producer skips its per-job projection step for this actor. Owned here, with the job
#: contract, so the producer does not import the legacy scenario-evaluation graph for a string.
SHADOW_PREMARKET_ACTOR = "shadow_premarket"

# 분석 job 이 지원하는 시장(SU-1). 계약·저장소(분석 lake, analysis_symbol)·차트 계약은 이미 시장
# 중립이고, 시장별로 갈리는 것은 **심볼 문법과 producer 라우팅** 둘뿐이다.
ANALYSIS_MARKETS = ("KR", "US")
# 미장 티커: 대문자 시작 + 클래스주 구분자(. -) 허용, 최대 6자(BRK.A · BRK-A · GOOGL).
# NASDAQ 심볼 디렉터리 실측 형태이며, 기호 문자 집합은 analysis_symbol 이 2차로 막는다.
_US_SYMBOL_RE = re.compile(r"[A-Z][A-Z.\-]{0,5}")
#: KRX 단축코드 6자 — 2024 년부터 신규 코드는 영문 대문자를 섞는다(``0220W0`` · ``0009K0``). 숫자만 받으면
#: 그런 종목이 든 배치 전체가 멈춘다(2026-10-04~05 국장 심층분석 3회 실패, 대회 목록 351 중 3종목).
_KR_SYMBOL_RE = re.compile(r"[0-9A-Z]{6}")


class AnalyzeSymbolJobError(ValueError):
    pass


def normalize_analysis_symbol(market: str, symbol: str) -> str:
    """시장 문법으로 심볼을 정규화한다(KR=공백 제거 · US=대문자화). 검증은 하지 않는다.

    표면(라우트)·CLI·워커가 각자 대문자화를 흉내 내면 같은 종목이 ``aapl``/``AAPL`` 두 job 으로
    갈린다 — 정규화 지점을 여기 하나로 둔다.
    """
    normalized = str(symbol or "").strip()
    return normalized.upper() if str(market).strip().upper() == "US" else normalized


def validate_analysis_symbol(market: str, symbol: str) -> str:
    """정규화 + 시장 문법 검증. 정규화된 심볼을 돌려주고, 어긋나면 :class:`AnalyzeSymbolJobError`.

    job 계약·직접 실행 CLI 가 **같은 함수**를 부른다(문법이 두 곳에서 갈리면 CLI 로만 만들 수 있는
    분석이 생긴다).
    """
    normalized_market = str(market or "").strip().upper()
    if normalized_market not in ANALYSIS_MARKETS:
        raise AnalyzeSymbolJobError(
            f"unsupported analysis market: {market!r} (supported: "
            f"{', '.join(ANALYSIS_MARKETS)})"
        )
    normalized = normalize_analysis_symbol(normalized_market, symbol)
    if normalized_market == "KR":
        if _KR_SYMBOL_RE.fullmatch(normalized) is None:
            raise AnalyzeSymbolJobError(
                "KR symbol must be a six-character KRX short code of digits and uppercase letters "
                "(e.g. 005930, 0220W0)"
            )
    elif _US_SYMBOL_RE.fullmatch(normalized) is None:
        raise AnalyzeSymbolJobError(
            "US symbol must be 1-6 uppercase letters with optional . or - (e.g. AAPL, BRK.A)"
        )
    return normalized


class AnalyzeSymbolJobStatus(StrEnum):
    PENDING = "PENDING"
    RUNNING = "RUNNING"
    SUCCEEDED = "SUCCEEDED"
    FAILED = "FAILED"


@dataclass(frozen=True)
class CandidateAnalysisPin:
    candidate_id: str
    scan_run_id: str
    candidate_pit_cutoff: str
    bar_revision: str
    current_price: float
    current_price_asof: str
    market_cap_krw: float | None = None
    supply_snapshot: SupplySnapshot | None = None

    def __post_init__(self) -> None:
        for value, name in (
            (self.candidate_id, "candidate_id"),
            (self.scan_run_id, "scan_run_id"),
            (self.bar_revision, "bar_revision"),
        ):
            _text(value, name)
        pit = datetime.fromisoformat(_iso(
            self.candidate_pit_cutoff, "candidate_pit_cutoff"
        ).replace("Z", "+00:00"))
        price_at = datetime.fromisoformat(_iso(
            self.current_price_asof, "current_price_asof"
        ).replace("Z", "+00:00"))
        if price_at < pit:
            raise AnalyzeSymbolJobError("current_price_asof cannot precede candidate pit cutoff")
        if (
            isinstance(self.current_price, bool)
            or not isinstance(self.current_price, (int, float))
            or not math.isfinite(self.current_price)
            or self.current_price <= 0
        ):
            raise AnalyzeSymbolJobError("current_price must be finite and positive")
        if self.market_cap_krw is not None and (
            isinstance(self.market_cap_krw, bool)
            or not isinstance(self.market_cap_krw, (int, float))
            or not math.isfinite(self.market_cap_krw)
            or self.market_cap_krw <= 0
        ):
            raise AnalyzeSymbolJobError("market_cap_krw must be finite and positive")
        if self.supply_snapshot is not None and not isinstance(
            self.supply_snapshot, SupplySnapshot
        ):
            raise AnalyzeSymbolJobError("supply_snapshot must be SupplySnapshot")

    def to_dict(self) -> dict[str, object]:
        return {
            "candidate_id": self.candidate_id,
            "scan_run_id": self.scan_run_id,
            "candidate_pit_cutoff": self.candidate_pit_cutoff,
            "bar_revision": self.bar_revision,
            "current_price": float(self.current_price),
            "current_price_asof": self.current_price_asof,
            "market_cap_krw": self.market_cap_krw,
            "supply_snapshot": (
                self.supply_snapshot.to_dict() if self.supply_snapshot is not None else None
            ),
        }

    @classmethod
    def from_dict(cls, raw: object) -> CandidateAnalysisPin:
        if not isinstance(raw, dict):
            raise AnalyzeSymbolJobError("candidate_pin must be an object")
        try:
            return cls(
                candidate_id=raw["candidate_id"],
                scan_run_id=raw["scan_run_id"],
                candidate_pit_cutoff=raw["candidate_pit_cutoff"],
                bar_revision=raw["bar_revision"],
                current_price=raw["current_price"],
                current_price_asof=raw["current_price_asof"],
                market_cap_krw=raw.get("market_cap_krw"),
                supply_snapshot=(
                    SupplySnapshot.from_dict(raw["supply_snapshot"])
                    if raw.get("supply_snapshot") is not None
                    else None
                ),
            )
        except (KeyError, TypeError, ValueError) as exc:
            raise AnalyzeSymbolJobError(f"corrupt candidate_pin: {exc}") from exc


def _iso(value: object, name: str) -> str:
    if not isinstance(value, str) or not value.strip():
        raise AnalyzeSymbolJobError(f"{name} must be a non-empty ISO-8601 string")
    try:
        parsed = datetime.fromisoformat(value.replace("Z", "+00:00"))
    except ValueError as exc:
        raise AnalyzeSymbolJobError(f"{name} must be ISO-8601") from exc
    if parsed.tzinfo is None or parsed.utcoffset() is None:
        raise AnalyzeSymbolJobError(f"{name} must include timezone")
    return value


def _text(value: object, name: str) -> str:
    if not isinstance(value, str) or not value.strip():
        raise AnalyzeSymbolJobError(f"{name} is required")
    return value.strip()


@dataclass(frozen=True)
class AnalyzeSymbolJob:
    request_id: str
    actor: str
    symbol: str
    fallback_name: str
    requested_at: str
    candidate_pin: CandidateAnalysisPin | None = None
    status: AnalyzeSymbolJobStatus = AnalyzeSymbolJobStatus.PENDING
    started_at: str | None = None
    completed_at: str | None = None
    analysis_id: str | None = None
    analysis_revision: str | None = None
    evidence_set_id: str | None = None
    surface_snapshot: str | None = None
    detail: str | None = None
    market: str = "KR"
    schema_version: str = SCHEMA_VERSION

    def __post_init__(self) -> None:
        if self.schema_version != SCHEMA_VERSION:
            raise AnalyzeSymbolJobError("unsupported analyze-symbol job schema")
        try:
            analysis_job_path(Path("."), self.request_id)
        except ValueError as exc:
            raise AnalyzeSymbolJobError(str(exc)) from exc
        _text(self.actor, "actor")
        _text(self.fallback_name, "fallback_name")
        if validate_analysis_symbol(self.market, self.symbol) != self.symbol:
            # 정규화 형태만 저장한다 — ``aapl`` 과 ``AAPL`` 이 서로 다른 job/파일로 갈리면
            # 같은 종목의 분석이 둘로 쪼개진다.
            raise AnalyzeSymbolJobError(
                f"symbol must be stored normalized for {self.market}: {self.symbol!r}"
            )
        _iso(self.requested_at, "requested_at")
        if self.candidate_pin is not None:
            if not isinstance(self.candidate_pin, CandidateAnalysisPin):
                raise AnalyzeSymbolJobError("candidate_pin must be CandidateAnalysisPin")
            if self.market != "KR":
                # pin 은 KR 스캔 산출물(원화 시총·KR 수급 스냅샷·KR 봉 revision)이다. 다른 시장
                # job 에 실리면 통화·시장이 뒤섞인 분석이 만들어진다 — 계약에서 막는다.
                raise AnalyzeSymbolJobError("candidate_pin is only available for KR jobs")
            requested = datetime.fromisoformat(self.requested_at.replace("Z", "+00:00"))
            price_at = datetime.fromisoformat(
                self.candidate_pin.current_price_asof.replace("Z", "+00:00")
            )
            if price_at > requested:
                raise AnalyzeSymbolJobError("candidate price cannot be newer than request")
        if not isinstance(self.status, AnalyzeSymbolJobStatus):
            raise AnalyzeSymbolJobError("status must be AnalyzeSymbolJobStatus")
        if self.detail is not None and len(self.detail) > 300:
            raise AnalyzeSymbolJobError("detail exceeds 300 characters")

        result_fields = (
            self.analysis_id,
            self.analysis_revision,
            self.evidence_set_id,
            self.surface_snapshot,
        )
        if self.status is AnalyzeSymbolJobStatus.PENDING:
            if self.started_at is not None or self.completed_at is not None or any(result_fields):
                raise AnalyzeSymbolJobError("PENDING job cannot carry execution/result fields")
        elif self.status is AnalyzeSymbolJobStatus.RUNNING:
            _iso(self.started_at, "started_at")
            if self.completed_at is not None or any(result_fields):
                raise AnalyzeSymbolJobError("RUNNING job cannot carry terminal result fields")
        elif self.status is AnalyzeSymbolJobStatus.SUCCEEDED:
            _iso(self.started_at, "started_at")
            _iso(self.completed_at, "completed_at")
            for value, name in zip(
                result_fields,
                ("analysis_id", "analysis_revision", "evidence_set_id", "surface_snapshot"),
                strict=True,
            ):
                _text(value, name)
        elif self.status is AnalyzeSymbolJobStatus.FAILED:
            _iso(self.started_at, "started_at")
            _iso(self.completed_at, "completed_at")
            if any(result_fields):
                raise AnalyzeSymbolJobError("FAILED job cannot carry successful result identity")
            _text(self.detail, "detail")

    def to_dict(self) -> dict[str, object]:
        return {
            "schema_version": self.schema_version,
            "request_id": self.request_id,
            "actor": self.actor,
            "market": self.market,
            "symbol": self.symbol,
            "fallback_name": self.fallback_name,
            "requested_at": self.requested_at,
            "candidate_pin": self.candidate_pin.to_dict() if self.candidate_pin else None,
            "status": self.status.value,
            "started_at": self.started_at,
            "completed_at": self.completed_at,
            "analysis_id": self.analysis_id,
            "analysis_revision": self.analysis_revision,
            "evidence_set_id": self.evidence_set_id,
            "surface_snapshot": self.surface_snapshot,
            "detail": self.detail,
        }

    @classmethod
    def from_dict(cls, raw: object) -> AnalyzeSymbolJob:
        if not isinstance(raw, dict):
            raise AnalyzeSymbolJobError("analyze-symbol job must be an object")
        try:
            return cls(
                schema_version=raw.get("schema_version"),
                request_id=str(raw["request_id"]),
                actor=str(raw["actor"]),
                # SU-1 이전 job 파일에는 market 키가 없다(전부 KR) — 부재 = KR 로 읽어 구 job 이
                # 계약 오류로 죽지 않게 한다(신규 job 은 항상 키를 쓴다).
                market=str(raw.get("market") or "KR"),
                symbol=str(raw["symbol"]),
                fallback_name=str(raw["fallback_name"]),
                requested_at=str(raw["requested_at"]),
                candidate_pin=(
                    None
                    if raw.get("candidate_pin") is None
                    else CandidateAnalysisPin.from_dict(raw["candidate_pin"])
                ),
                status=AnalyzeSymbolJobStatus(str(raw["status"])),
                started_at=None if raw.get("started_at") is None else str(raw["started_at"]),
                completed_at=(
                    None if raw.get("completed_at") is None else str(raw["completed_at"])
                ),
                analysis_id=None if raw.get("analysis_id") is None else str(raw["analysis_id"]),
                analysis_revision=(
                    None
                    if raw.get("analysis_revision") is None
                    else str(raw["analysis_revision"])
                ),
                evidence_set_id=(
                    None if raw.get("evidence_set_id") is None else str(raw["evidence_set_id"])
                ),
                surface_snapshot=(
                    None if raw.get("surface_snapshot") is None else str(raw["surface_snapshot"])
                ),
                detail=None if raw.get("detail") is None else str(raw["detail"]),
            )
        except (KeyError, TypeError, ValueError) as exc:
            raise AnalyzeSymbolJobError(f"corrupt analyze-symbol job: {exc}") from exc


# Fields that define the *request*.  Execution/result fields (status, timestamps, analysis
# identity, detail) are the worker's answer to it, not part of the request identity.
_REQUEST_IDENTITY_FIELDS = (
    "request_id", "actor", "market", "symbol", "fallback_name", "requested_at", "candidate_pin",
)


def _request_identity(job: AnalyzeSymbolJob) -> tuple[object, ...]:
    return tuple(getattr(job, name) for name in _REQUEST_IDENTITY_FIELDS)


@dataclass(frozen=True)
class AnalyzeSymbolJobCatalog:
    jobs: tuple[AnalyzeSymbolJob, ...]
    errors: tuple[tuple[str, str], ...]


class AnalyzeSymbolJobStore:
    def __init__(self, state_dir: str | Path) -> None:
        self._state_dir = Path(state_dir)

    def load(self, request_id: str) -> AnalyzeSymbolJob | None:
        raw = read_json_state(analysis_job_path(self._state_dir, request_id))
        if raw is JsonStateRead.MISSING:
            return None
        if raw is JsonStateRead.UNREADABLE:
            raise AnalyzeSymbolJobError(f"unreadable analyze-symbol job: {request_id}")
        job = AnalyzeSymbolJob.from_dict(raw)
        if job.request_id != request_id:
            raise AnalyzeSymbolJobError("job request_id does not match filename")
        return job

    def create(self, job: AnalyzeSymbolJob) -> AnalyzeSymbolJob:
        """Create the job, or return the existing one for the same deterministic request.

        Callers submit a freshly built PENDING job under a deterministic ``request_id``.  Comparing
        whole records made every resubmission of an already executed request raise (a SUCCEEDED
        record can never equal a PENDING one), so a caller retrying its own deterministic id was
        told "different payload" and lost the completed result.  Only a genuine request conflict -
        a different symbol/actor/market/pin/requested_at under the same id - is an error; an
        identical request resolves to the stored job whatever the worker already did with it.
        """
        existing = self.load(job.request_id)
        if existing is not None:
            if _request_identity(existing) != _request_identity(job):
                raise AnalyzeSymbolJobError("request_id already exists with different payload")
            return existing
        write_json(analysis_job_path(self._state_dir, job.request_id), job.to_dict())
        return job

    def start(self, request_id: str, *, started_at: str) -> AnalyzeSymbolJob:
        current = self.load(request_id)
        if current is None:
            raise AnalyzeSymbolJobError(f"job not found: {request_id}")
        if current.status is AnalyzeSymbolJobStatus.RUNNING:
            return current
        if current.status is not AnalyzeSymbolJobStatus.PENDING:
            raise AnalyzeSymbolJobError(f"terminal job cannot start: {request_id}")
        updated = replace(
            current,
            status=AnalyzeSymbolJobStatus.RUNNING,
            started_at=started_at,
        )
        write_json(analysis_job_path(self._state_dir, request_id), updated.to_dict())
        return updated

    def succeed(
        self,
        request_id: str,
        *,
        completed_at: str,
        analysis_id: str,
        analysis_revision: str,
        evidence_set_id: str,
        surface_snapshot: str,
    ) -> AnalyzeSymbolJob:
        current = self.load(request_id)
        if current is None:
            raise AnalyzeSymbolJobError(f"job not found: {request_id}")
        if current.status is AnalyzeSymbolJobStatus.SUCCEEDED:
            return current
        if current.status is not AnalyzeSymbolJobStatus.RUNNING:
            raise AnalyzeSymbolJobError("only RUNNING jobs can succeed")
        updated = replace(
            current,
            status=AnalyzeSymbolJobStatus.SUCCEEDED,
            completed_at=completed_at,
            analysis_id=analysis_id,
            analysis_revision=analysis_revision,
            evidence_set_id=evidence_set_id,
            surface_snapshot=surface_snapshot,
        )
        write_json(analysis_job_path(self._state_dir, request_id), updated.to_dict())
        return updated

    def fail(self, request_id: str, *, completed_at: str, detail: str) -> AnalyzeSymbolJob:
        current = self.load(request_id)
        if current is None:
            raise AnalyzeSymbolJobError(f"job not found: {request_id}")
        if current.status is AnalyzeSymbolJobStatus.FAILED:
            return current
        if current.status is not AnalyzeSymbolJobStatus.RUNNING:
            raise AnalyzeSymbolJobError("only RUNNING jobs can fail")
        updated = replace(
            current,
            status=AnalyzeSymbolJobStatus.FAILED,
            completed_at=completed_at,
            detail=detail[:300] or "analysis worker failed",
        )
        write_json(analysis_job_path(self._state_dir, request_id), updated.to_dict())
        return updated

    def load_all(self) -> AnalyzeSymbolJobCatalog:
        root = analysis_jobs_dir(self._state_dir)
        if not root.exists():
            return AnalyzeSymbolJobCatalog((), ())
        jobs: list[AnalyzeSymbolJob] = []
        errors: list[tuple[str, str]] = []
        for path in sorted(root.glob("*.json")):
            try:
                job = self.load(path.stem)
            except (AnalyzeSymbolJobError, ValueError) as exc:
                errors.append((path.name, str(exc)[:300]))
                continue
            if job is not None:
                jobs.append(job)
        return AnalyzeSymbolJobCatalog(tuple(jobs), tuple(errors))

    def pending(self) -> tuple[AnalyzeSymbolJob, ...]:
        return tuple(
            job
            for job in self.load_all().jobs
            if job.status is AnalyzeSymbolJobStatus.PENDING
        )


def submit_analyze_symbol(
    state_dir: str | Path,
    *,
    symbol: str,
    fallback_name: str,
    actor: str,
    market: str = "KR",
    request_id: str | None = None,
    requested_at: str | None = None,
    candidate_pin: CandidateAnalysisPin | None = None,
) -> AnalyzeSymbolJob:
    normalized_market = str(market or "KR").strip().upper()
    normalized_symbol = normalize_analysis_symbol(normalized_market, symbol)
    job = AnalyzeSymbolJob(
        request_id=request_id or f"analyze-{uuid.uuid4().hex}",
        actor=actor,
        market=normalized_market,
        symbol=normalized_symbol,
        fallback_name=fallback_name.strip() or normalized_symbol,
        requested_at=requested_at or utc_now_iso(),
        candidate_pin=candidate_pin,
    )
    return AnalyzeSymbolJobStore(state_dir).create(job)


__all__ = [
    "ANALYSIS_MARKETS",
    "AnalyzeSymbolJob",
    "AnalyzeSymbolJobCatalog",
    "AnalyzeSymbolJobError",
    "AnalyzeSymbolJobStatus",
    "AnalyzeSymbolJobStore",
    "CandidateAnalysisPin",
    "normalize_analysis_symbol",
    "submit_analyze_symbol",
    "validate_analysis_symbol",
]
