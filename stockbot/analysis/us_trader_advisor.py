"""US candidate -> exact CompanyAnalysis -> deterministic selection -> Shadow approval producer.

선별에 로컬 LLM 은 관여하지 않는다(owner 2026-09-04). 판정 축은 exact CompanyAnalysis 정합과
``_deterministic_gate`` hard_block 둘뿐이고, 그 둘을 통과한 시나리오가 곧 선택이다.
"""
from __future__ import annotations

import hashlib
import json
import re
import time
from collections import Counter
from collections.abc import Mapping
from dataclasses import dataclass, fields
from datetime import UTC, datetime
from pathlib import Path
from typing import Any

from stockbot.analysis.analyze_symbol_jobs import (
    AnalyzeSymbolJobStatus,
    AnalyzeSymbolJobStore,
    submit_analyze_symbol,
)
from stockbot.analysis.company_analysis_store import CompanyAnalysisStore
from stockbot.analysis.filing_intelligence import build_filing_capsule
from stockbot.analysis.horizon_scoring import (
    build_horizon_decision_scores,
    summarize_horizon_decision_scores,
)
from stockbot.app.us_shadow_approval import (
    UsShadowApprovalIdentity,
    deactivate_us_shadow_approval,
    load_us_analysis_identity,
    publish_us_shadow_approval,
)
from stockbot.scenario.us_scenario import UsShadowSizing
from stockbot.shared.contracts.candidate_schema import (
    CandidateFile,
    CandidateItem,
    parse_candidate_file,
)
from stockbot.shared.utils.atomic_json import read_json_or_none, write_json
from stockbot.shared.utils.text_hygiene import injection_reason
from stockbot.strategies.us_catalog import match_seed

# v2 -> v3: the plan document now carries ``candidate_source`` / ``candidate_reject_reasons``
# (why the candidate set is what it is).  The bump also invalidates plans cached under v2 so a
# running desk stops serving a document that silently omits the new "why 0 candidates" block.
# v3 -> v4 (2026-08-23 quant audit A11): ``cohort_tags`` — a plan built on a collapsed scan cross
# section (bar coverage below ``_MIN_BAR_COVERAGE``) is accepted but tagged, so measurement can
# separate that day's sample.  Same bump reason: a cached v3 document would silently omit the tag.
# v4 -> v5 (2026-09-04, owner: "미장도 llm 승인체계는 빼자"): 선별이 로컬 LLM 판정에서 결정론으로
# 바뀌었다. ``model``/``prompt_revision`` 이 사라지고 ``selection_revision`` 이 들어오며, v4 문서와는
# 같은 후보에서 다른 선택이 나온다 — 캐시된 v4 를 계속 서빙하면 낡은 모델 판정으로 진입하게 되므로
# 스키마를 올려 무효화한다.
US_PLAN_SCHEMA = "us_premarket_trader_plan.v5"
US_PLAN_FILENAME = "us_premarket_trader_plan.json"
US_ADVICE_FILENAME = "us_trader_advice.json"
# 선별 규칙의 신원. 모델이 없으므로 프롬프트 해시가 아니라 규칙 자체의 revision 이다 —
# 판정 축(exact CompanyAnalysis 정합 + ``_deterministic_gate`` hard_block)이 바뀌면 여기를 올린다.
US_SELECTION_REVISION = "us_trader_advisor.v5.deterministic"

_IDENTITY_FIELDS = {field.name for field in fields(UsShadowApprovalIdentity)}
_FINDING_REF_RE = re.compile(r"\[(F-[A-Za-z0-9-]+)\]")

# Candidate-file ``data_quality.status`` values the US shadow lane accepts.
#
# The file-level status is a WHOLE-SCAN verdict, not a per-candidate one: ``us_scan`` stamps
# ``WARN`` as soon as ONE of ~6,200 yfinance symbols has a stale tail or one bulk batch fails
# (stockbot/strategies/us_scan.py:482).  A stale tail on that universe is the normal state — all 16
# candidate files on disk (2026-08-10 ~ 08-21, stale counts 2~6,143) are ``WARN`` — so the former
# ``status != "OK"`` gate discarded every one of them and the shadow lane saw zero candidates.
#
# The candidates themselves are not affected by that verdict.  A symbol only becomes a candidate
# after passing ``check_us_bars_quality`` (us_scan.py:399-407), and the two WARN causes are
# disjoint from that set by construction: ``stale_tail`` failures are exactly what
# ``data_quality.stale_symbols`` lists, and a failed bulk batch leaves its symbols with no bars at
# all (``bars_missing``), which drops them before the quality gate.  So the file-level WARN is
# accepted and the per-candidate check below (symbol ∉ stale_symbols) is what guards the lane;
# 2026-08-21 실측 = 후보 25종 ∩ stale 144종 = 공집합.  ``STALE``/``CORRUPT`` stay rejected: those
# are whole-file verdicts with no per-symbol receipt to fall back on.
_ACCEPTED_FILE_STATUSES = frozenset({"OK", "WARN"})

# 붕괴 단면 수용 floor — 후보 파일의 bar provider coverage(= quality_passed / universe_size,
# ``us_scan._build_scan_run_evidence``)가 이 미만이면 그 파일은 **정상 단면이 아니다**.
#
# 실측(2026-08-18): universe 6,174 중 quality 통과 20(0.3%) — yfinance 가 성공적으로 낡은 봉을
# 돌려주는 열화 모드라 batch 실패는 0 이었다. 그런 날의 후보는 "오늘 가장 좋은 20종"이 아니라
# "오늘 데이터가 살아 있던 20종"이라, 같은 표본에 섞으면 그날의 선택이 알파가 아니라 데이터 생존
# 편향이 된다.
#
# **거부하지 않는 이유**(감사 A11): 거부하면 그날 shadow 레인이 통째로 죽어 "왜 진입이 없었나"가
# 다시 사라진다(이 파일이 ``_ACCEPTED_FILE_STATUSES`` 로 이미 한 번 고친 실패). 대신 수용하되
# ``degraded_cohort`` 로 각인해 **측정에서 그날을 분리**할 수 있게 한다.
_MIN_BAR_COVERAGE = 0.2
DEGRADED_COHORT_TAG = "degraded_cohort"


class UsTraderAdviceUnavailable(RuntimeError):
    """US shadow plan 생산 실패 — 예외 없이 fail-closed 다.

    2026-09-04 이전에는 ``UsLlmSelectionUnavailable`` 하위 계열이 있어서 "모델 팔만 죽고 결정론
    baseline 은 계속 발행"하는 분기가 있었다. 선별에서 LLM 을 제거하면서 그 구분이 사라졌다 —
    이제 실패는 전부 입력·원장·무결성 계열이고, 그 위에서는 어떤 권한도 주지 않는다.
    """


@dataclass(frozen=True)
class UsCandidateSourceSelection:
    """Which candidate file the shadow lane took, and why every other file was dropped.

    Rejections used to be a silent ``continue``, so "no US entry since 2026-08-10" looked
    identical to "no setups today".  Every drop is counted here and imprinted on the plan
    document, and the honest degradation reasons of the ACCEPTED file travel with it instead of
    being flattened into a pass/fail bit.
    """

    candidate_file: CandidateFile | None
    path_name: str | None
    files_scanned: int
    files_eligible: int
    rejected_file_reasons: dict[str, int]
    stale_symbols: frozenset[str]
    degraded_reasons: tuple[str, ...]
    # 수용한 파일의 bar coverage(= quality 통과 비율)와 코호트 태그. coverage 를 못 읽으면 None
    # 이고(구 파일 = scan_run_evidence 없음) 그 사실도 태그로 남는다.
    bar_coverage: float | None = None
    cohort_tags: tuple[str, ...] = ()

    def to_dict(self) -> dict[str, Any]:
        return {
            "selected_file": self.path_name,
            "selected_status": (
                self.candidate_file.data_quality.status
                if self.candidate_file is not None else None
            ),
            "files_scanned": self.files_scanned,
            "files_eligible": self.files_eligible,
            "rejected_file_reasons": dict(sorted(self.rejected_file_reasons.items())),
            "degraded_reasons": list(self.degraded_reasons),
            "bar_coverage": self.bar_coverage,
            "cohort_tags": list(self.cohort_tags),
        }


@dataclass(frozen=True)
class UsPlanProductionReport:
    plan: dict[str, Any]
    manifest: dict[str, Any]
    cached: bool
    candidates_considered: int
    eligible_candidates: int
    pending_analysis_candidates: int
    analysis_jobs_submitted: int
    # Why the candidate set is what it is — file-level selection receipts and per-candidate drop
    # counts.  Always recomputed (also on the cached-plan path) so the log line never reports a
    # frozen snapshot of an older run.
    candidate_source: UsCandidateSourceSelection
    candidate_reject_reasons: dict[str, int]


def _aware(value: object) -> datetime:
    if not isinstance(value, str):
        raise ValueError("timestamp must be text")
    parsed = datetime.fromisoformat(value.replace("Z", "+00:00"))
    if parsed.tzinfo is None or parsed.utcoffset() is None:
        raise ValueError("timestamp must include timezone")
    return parsed.astimezone(UTC)


def _digest(value: Any) -> str:
    encoded = json.dumps(value, ensure_ascii=False, sort_keys=True, separators=(",", ":"))
    return hashlib.sha256(encoded.encode()).hexdigest()


def _plan_integrity(plan: Mapping[str, Any]) -> str:
    return _digest({key: value for key, value in plan.items() if key != "plan_integrity"})


_MAX_ROWS = 3
_STRING_LIMIT = 520


def _compact(
    value: Any, *, depth: int = 0, max_rows: int = _MAX_ROWS,
    string_limit: int = _STRING_LIMIT,
) -> Any:
    """사실시트 투영의 행·문자열 상한(사이즈 가드). 판정 자체는 이 함수가 바꾸지 않는다.

    선별에서 LLM 을 떼어낸 뒤(owner 2026-09-04 — ``produce_us_shadow_plan`` 주석) 이 투영의
    소비자는 프롬프트가 아니라 둘이다:

      1. ``facts_fingerprint`` (:func:`_digest` 의 입력) — 계획 재사용 키이자 승인 계보의
         ``source_fact_fingerprint``. 길이 제한이 없으면 서술형 사실(공시 발췌·뉴스)의 꼬리가
         바뀌는 것만으로 지문이 흔들려 같은 판정을 매 패스 재발행한다.
      2. :func:`_deterministic_gate` 가 읽는 ``filing_intelligence.deterministic_gate`` — 하드블록
         불리언은 손대지 않고 ``reasons``/``receipts``/``unknown_items`` 의 **표시 개수**만 자른다.

    기본값(3행·520자)은 KR company-research advisor 와 같은 예산이다. 옛 값(1행·250자)은
    10-K Item 1 발췌 네 항목을 한 문장으로 줄여 사유 표시가 사실을 잃었다.
    """
    if value is None or isinstance(value, (bool, int, float)):
        return value
    if isinstance(value, str):
        return value[:string_limit]
    if depth >= 6:
        return "TRUNCATED_AT_PROMPT_BOUNDARY"
    if isinstance(value, Mapping):
        return {
            str(key): _compact(
                child, depth=depth + 1, max_rows=max_rows, string_limit=string_limit,
            )
            for key, child in list(value.items())[:32]
            if key not in {"bars", "chart_series", "raw", "content"}
        }
    if isinstance(value, (list, tuple)):
        return [
            _compact(child, depth=depth + 1, max_rows=max_rows, string_limit=string_limit)
            for child in list(value)[:max_rows]
        ]
    return str(value)[:string_limit]


def _degraded_reasons(candidate_file: CandidateFile) -> tuple[str, ...]:
    """Honest provenance of an accepted-but-degraded candidate file (empty when fully clean)."""
    reasons: list[str] = []
    quality = candidate_file.data_quality
    if quality.status != "OK":
        reasons.append(f"data_quality_status={quality.status}")
    if quality.stale_symbols:
        reasons.append(f"stale_symbols={len(quality.stale_symbols)}")
    evidence = candidate_file.scan_run_evidence
    for provider in (evidence.providers if evidence is not None else ()):
        if provider.health.value == "LIVE":
            continue
        detail = provider.blank_reason or provider.error_code or "no_reason_recorded"
        reasons.append(f"provider:{provider.source}:{provider.health.value}:{detail}")
    return tuple(reasons)


def _bar_coverage(candidate_file: CandidateFile) -> float | None:
    """수용한 파일의 bar provider coverage(= 그 스캔의 quality 통과 비율). 없으면 None.

    ``us_scan`` 이 ``SourceEvidence.coverage`` 에 ``quality_passed / universe_size`` 를 각인한다 —
    이 값이 "그 스캔이 유니버스의 몇 %를 실제로 봤나"이고, 붕괴 단면 판정의 유일한 1차 근거다.
    """
    evidence = candidate_file.scan_run_evidence
    for provider in (evidence.providers if evidence is not None else ()):
        if provider.source in {"yfinance", candidate_file.data_quality.provider}:
            return provider.coverage
    return None


def _cohort_tags(candidate_file: CandidateFile) -> tuple[str, ...]:
    """이 후보 파일이 만든 표본의 코호트 태그(비었으면 정상 단면).

    측정층이 그날 등록분을 분리할 수 있게 **파일 단위 사실**만 담는다(감사 A11).
    """
    coverage = _bar_coverage(candidate_file)
    if coverage is None:
        return (f"{DEGRADED_COHORT_TAG}:bar_coverage_unknown",)
    if coverage < _MIN_BAR_COVERAGE:
        return (f"{DEGRADED_COHORT_TAG}:bar_coverage={coverage:.4f}",)
    return ()


def _select_candidate_file(root: Path, *, now: datetime) -> UsCandidateSourceSelection:
    """Pick the newest usable US candidate file and account for every file that was dropped.

    Acceptance is per-symbol, not per-file: see ``_ACCEPTED_FILE_STATUSES``.  ``files_eligible``
    plus the rejection counts always equal ``files_scanned``, so a missing candidate set can be
    traced to an exact cause instead of an unexplained empty plan.
    """
    reasons: Counter[str] = Counter()
    scanned = eligible = 0
    latest: tuple[datetime, str, CandidateFile] | None = None
    for path in sorted((root / "candidates").glob("US_*.json")):
        scanned += 1
        try:
            raw = read_json_or_none(path)
            candidate_file = parse_candidate_file(raw) if isinstance(raw, dict) else None
            if candidate_file is None:
                reasons["unreadable_or_invalid_schema"] += 1
                continue
            if candidate_file.market != "US":
                reasons["market_not_us"] += 1
                continue
            status = candidate_file.data_quality.status
            if status not in _ACCEPTED_FILE_STATUSES:
                reasons[f"data_quality_status_{status.lower()}"] += 1
                continue
            if _aware(candidate_file.expires_at) <= now.astimezone(UTC):
                reasons["expired"] += 1
                continue
            created = _aware(candidate_file.created_at_utc)
        except (OSError, TypeError, ValueError):
            reasons["unreadable_or_invalid_schema"] += 1
            continue
        eligible += 1
        item = (created, path.name, candidate_file)
        if latest is None or item[:2] > latest[:2]:
            latest = item
    if latest is None:
        return UsCandidateSourceSelection(
            None, None, scanned, eligible, dict(reasons), frozenset(), (),
        )
    _created, name, chosen = latest
    return UsCandidateSourceSelection(
        chosen, name, scanned, eligible, dict(reasons),
        frozenset(chosen.data_quality.stale_symbols), _degraded_reasons(chosen),
        bar_coverage=_bar_coverage(chosen), cohort_tags=_cohort_tags(chosen),
    )


def _submit_analysis_job(
    shared_state_dir: Path, candidate: CandidateItem, *, requested_at: str,
) -> bool:
    evidence = candidate.candidate_evidence
    if evidence is None:
        return False
    base = "us-auto-analyze-" + _digest({
        "candidate_id": evidence.candidate_id,
        "bar_revision": evidence.bar_revision,
    })[:24]
    store = AnalyzeSymbolJobStore(shared_state_dir)
    related = sorted(
        (job for job in store.load_all().jobs if job.request_id.startswith(base)),
        key=lambda job: job.request_id,
    )
    if any(job.status in {AnalyzeSymbolJobStatus.PENDING, AnalyzeSymbolJobStatus.RUNNING}
           for job in related):
        return False
    request_id = base if not related else f"{base}-r{len(related)}"
    submit_analyze_symbol(
        shared_state_dir,
        symbol=candidate.symbol,
        fallback_name=candidate.symbol,
        actor="us_shadow_plan",
        market="US",
        request_id=request_id,
        requested_at=requested_at,
        candidate_pin=None,
    )
    return True


def _facts_for(
    candidate: CandidateItem,
    identity: UsShadowApprovalIdentity,
    analysis: Any,
) -> dict[str, Any]:
    candidate_doc = candidate.to_dict()
    analysis_doc = analysis.to_dict()
    analysis_identity = analysis_doc.get("identity") or {}
    evidence = analysis_doc.get("evidence") or {}
    financial_periods = analysis_doc.get("financial_periods")
    latest_financial = (
        financial_periods[0]
        if isinstance(financial_periods, list) and financial_periods
        and isinstance(financial_periods[0], Mapping)
        else None
    )
    market_snapshot = analysis_doc.get("market_snapshot")
    market_snapshot = market_snapshot if isinstance(market_snapshot, Mapping) else None

    def pick(source: Mapping[str, Any] | None, keys: tuple[str, ...]) -> dict[str, Any] | None:
        return (
            {key: source.get(key) for key in keys if key in source}
            if source is not None else None
        )

    analysis_projection = {
        "analysis_id": analysis_doc.get("analysis_id"),
        "revision": analysis_doc.get("revision"),
        "pit_cutoff": analysis_doc.get("pit_cutoff"),
        "evidence_set_id": evidence.get("evidence_set_id"),
        "section_health": evidence.get("sections"),
        "identity": {
            key: analysis_identity.get(key)
            for key in ("symbol", "market", "name", "sector", "industry", "market_cap_usd")
        },
        **{
            key: analysis_doc.get(key)
            for key in (
                "business_facts", "supply_snapshot", "short_interest", "news",
                "valuation", "technicals",
                "consensus", "investor_flow", "short_flow", "derived_metrics", "piotroski",
                "governance", "credit_balance", "institutional_ownership",
                "missing_capabilities",
            )
        },
    }
    analysis_projection["financial_periods"] = [pick(latest_financial, (
        "period", "period_type", "currency", "unit", "coverage", "revenue",
        "operating_profit", "net_income", "operating_cash_flow", "free_cash_flow",
        "total_assets", "total_liabilities", "total_equity", "eps", "roa_pct",
        "debt_ratio_pct", "current_ratio_pct", "gross_margin_pct", "revenue_yoy_pct",
        "operating_profit_yoy_pct", "net_income_yoy_pct", "net_debt",
    ))] if latest_financial is not None else []
    analysis_projection["market_snapshot"] = pick(market_snapshot, (
        "price", "price_as_of", "bar_revision", "price_currency", "price_session",
        "expected_session", "price_status", "price_source", "provider_asof",
        "regular_close", "foreign_net_buy_krw", "institution_net_buy_krw",
    ))
    analysis_projection["projection_receipt"] = {
        "financial_periods_total": len(financial_periods)
        if isinstance(financial_periods, list) else 0,
        "financial_periods_included": 1 if latest_financial is not None else 0,
        "financial_selection": "latest_period_decision_fields",
        "full_analysis_id": analysis_doc.get("analysis_id"),
    }
    disclosure_rows = analysis_doc.get("disclosures")
    analysis_projection["filing_intelligence"] = build_filing_capsule(
        disclosure_rows if isinstance(disclosure_rows, list) else (),
        max_filings=3, max_findings_per_filing=2,
        as_of=analysis_doc.get("pit_cutoff"),
    )
    analysis_projection["horizon_decision_scores"] = summarize_horizon_decision_scores(
        build_horizon_decision_scores(analysis, decision_cutoff=analysis.pit_cutoff)
    )
    return {
        "candidate_rank": candidate.rank,
        "identity": identity.to_dict(),
        "candidate": _compact({
            **{
                key: candidate_doc.get(key)
                for key in (
                    "symbol", "rank", "context_score", "intraday_potential_score",
                    "swing_context_score", "candidate_types", "engine_family_scores",
                    "key_levels", "activation_required", "risk_flags", "engine_votes",
                    "capture_price", "atr_at_scan",
                )
            },
            "candidate_evidence": pick(
                candidate_doc.get("candidate_evidence")
                if isinstance(candidate_doc.get("candidate_evidence"), Mapping) else None,
                (
                    "candidate_id", "scan_run_id", "symbol", "market", "selection_rank",
                    "origin", "pit_cutoff", "feature_revision", "bar_revision",
                    "missing_capabilities", "rejects",
                ),
            ),
        }),
        "company_analysis": _compact(analysis_projection),
    }


def _text(value: object, *, limit: int = 500) -> str | None:
    if not isinstance(value, str) or not value.strip():
        return None
    normalized = value.strip()[:limit]
    return None if injection_reason(normalized) else normalized


def _texts(value: object, *, limit: int = 8) -> list[str]:
    if not isinstance(value, list):
        return []
    return [text for item in value[:limit] if (text := _text(item))]


def _finding_ids(value: Any) -> set[str]:
    if isinstance(value, Mapping):
        found = {
            str(value["finding_id"])
            for _key in ("finding_id",)
            if isinstance(value.get("finding_id"), str)
        }
        for child in value.values():
            found.update(_finding_ids(child))
        return found
    if isinstance(value, list):
        found: set[str] = set()
        for child in value:
            found.update(_finding_ids(child))
        return found
    return set()


def _deterministic_gate(fact_row: Mapping[str, Any]) -> dict[str, Any]:
    company = fact_row.get("company_analysis")
    filing = company.get("filing_intelligence") if isinstance(company, Mapping) else None
    gate = filing.get("deterministic_gate") if isinstance(filing, Mapping) else None
    return dict(gate) if isinstance(gate, Mapping) else {
        "hard_block": False,
        "status": "MISSING",
        "reasons": [],
        "receipts": [],
        "unknown_items": [],
    }


def _identity(raw: Mapping[str, Any]) -> UsShadowApprovalIdentity:
    return UsShadowApprovalIdentity(**{name: raw[name] for name in _IDENTITY_FIELDS})


def _publish_plan(
    plan: dict[str, Any], *, us_state_dir: Path,
) -> dict[str, Any]:
    if plan.get("plan_integrity") != _plan_integrity(plan):
        raise UsTraderAdviceUnavailable("US plan integrity mismatch")
    generated = _aware(plan["generated_at_utc"])
    selected = [_identity(row) for row in plan["selected_identities"]]
    universe = [
        (int(row["candidate_rank"]), _identity(row))
        for row in plan["eligible_identities"]
    ]
    selected_revisions = {identity.scenario_revision for identity in selected}
    eligible_revisions = {identity.scenario_revision for _rank, identity in universe}
    blocked_revisions = {
        str(row.get("scenario_revision"))
        for row in plan.get("deterministic_blocked_identities", ())
        if isinstance(row, Mapping)
    }
    if (
        not selected_revisions.issubset(eligible_revisions)
        or blocked_revisions & eligible_revisions
    ):
        raise UsTraderAdviceUnavailable("US plan execution universes overlap or diverge")
    return publish_us_shadow_approval(
        selected,
        comparison_universe=universe,
        state_dir=us_state_dir,
        generated_at=generated,
        source_plan_id=plan["source_fingerprint"],
        # 선별에 모델이 없으므로 계보의 LLM 칸은 비운다("NO_MODEL" 같은 대체 문자열을 심지 않는다
        # — S5-⑥ #5). ``publish_us_shadow_approval`` 은 model 이 None 이면 selection_source 를
        # DETERMINISTIC 으로 판정한다.
        source_model=None,
        source_prompt_revision=None,
        source_fact_fingerprint=plan["facts_fingerprint"],
        cohort_tags=plan["cohort_tags"],
    )


def produce_us_shadow_plan(
    *,
    shared_state_dir: str | Path,
    shared_observe_dir: str | Path,
    us_state_dir: str | Path,
    us_observe_dir: str | Path,
    now: datetime,
    sizing: UsShadowSizing | None = None,
    force: bool = False,
) -> UsPlanProductionReport:
    """Produce or reuse one US plan; all paths are explicit to prevent KR/US root drift.

    Every candidate that does not reach the plan is counted (``candidate_reject_reasons``) and the
    file-selection receipts ride along in ``candidate_source`` — an empty plan must always state
    its cause.
    """
    if now.tzinfo is None:
        raise ValueError("now must be timezone-aware")
    shared_state = Path(shared_state_dir)
    shared_observe = Path(shared_observe_dir)
    us_state = Path(us_state_dir)
    selection = _select_candidate_file(Path(us_observe_dir), now=now)
    candidate_file = selection.candidate_file
    candidate_reasons: Counter[str] = Counter()
    candidates: list[CandidateItem] = []
    for candidate in (candidate_file.candidates if candidate_file is not None else ()):
        # Defence in depth: a candidate is produced only from bars that passed the quality gate, so
        # it cannot also be on the file's stale list.  If a future producer change breaks that, the
        # symbol is dropped here rather than entering the shadow lane on stale bars.
        if candidate.symbol in selection.stale_symbols:
            candidate_reasons["symbol_marked_stale_in_source_file"] += 1
            continue
        candidates.append(candidate)
    sizing = sizing or UsShadowSizing()
    requested_at = now.astimezone(UTC).isoformat()
    eligible: list[tuple[CandidateItem, UsShadowApprovalIdentity, Any]] = []
    pending = submitted = 0
    company_store = CompanyAnalysisStore(shared_observe)
    try:
        for candidate in candidates:
            seed = match_seed(candidate.candidate_types)
            if seed is None:
                candidate_reasons["no_shadow_eligible_seed"] += 1
                continue
            analysis_identity = load_us_analysis_identity(shared_observe, candidate.symbol)
            analysis = company_store.load("US", candidate.symbol)
            if (
                analysis_identity is None
                or analysis is None
                or analysis.revision != analysis_identity.revision
                or analysis.pit_cutoff != analysis_identity.pit_cutoff
                or _aware(analysis_identity.pit_cutoff) > now.astimezone(UTC)
            ):
                pending += 1
                candidate_reasons["exact_us_analysis_pending"] += 1
                submitted += int(_submit_analysis_job(
                    shared_state, candidate, requested_at=requested_at,
                ))
                continue
            identity = UsShadowApprovalIdentity.from_facts(
                candidate, seed, analysis_identity, sizing,
                trading_date=candidate_file.trading_date,
                valid_until=candidate_file.expires_at,
            )
            eligible.append((candidate, identity, analysis))

        fact_rows = [
            _facts_for(candidate, identity, analysis)
            for candidate, identity, analysis in eligible
        ]
        gates = {
            row["identity"]["scenario_revision"]: _deterministic_gate(row)
            for row in fact_rows
        }
        blocked_revisions = {
            revision for revision, gate in gates.items() if gate.get("hard_block") is True
        }
        execution_eligible = [
            row for row in eligible if row[1].scenario_revision not in blocked_revisions
        ]
        facts_fingerprint = _digest(fact_rows)
        source_fingerprint = f"{US_SELECTION_REVISION}|{facts_fingerprint}"
        advice_path = us_state / US_ADVICE_FILENAME
        plan_path = us_state / US_PLAN_FILENAME
        if not force:
            cached_plan = read_json_or_none(plan_path)
            if (
                isinstance(cached_plan, dict)
                and cached_plan.get("schema") == US_PLAN_SCHEMA
                and cached_plan.get("source_fingerprint") == source_fingerprint
                and cached_plan.get("plan_integrity") == _plan_integrity(cached_plan)
            ):
                manifest = _publish_plan(cached_plan, us_state_dir=us_state)
                return UsPlanProductionReport(
                    cached_plan, manifest, True, len(candidates), len(execution_eligible),
                    pending, submitted, selection, dict(sorted(candidate_reasons.items())),
                )

        started = time.monotonic()
        # 선별 = 결정론(owner 2026-09-04 지시: "미장도 llm 승인체계는 빼자").
        #
        # 이전에는 로컬 LLM 이 배치마다 후보를 SELECT/AVOID 로 판정하고 그 위에 ``desk_stance`` 를
        # 하나 얹었는데, ``stance != "SELECTIVE"`` 면 SELECT 가 몇 건이든 선택이 **전부 0** 이 됐다
        # (2026-09-03 계획 실측: stance=RISK_OFF → selected 0). 모델의 한 마디가 장부 전체를 끄는
        # 구조였고, 그 팔이 죽으면(프롬프트 예산 초과 245회 연속) 미장은 하루 넘게 아무것도 등록하지
        # 못했다. 국장은 이미 이 형태가 아니다 — 진입은 결정론 코드가 정하고 LLM 은 해석·조절만 한다
        # (``desk_trader_advisor``: "이 모듈은 주문·시나리오 생성기가 아니다"). 미장을 같은 규율로
        # 맞춘다.
        #
        # 판정 축은 이미 증명돼 있던 것을 그대로 쓴다: exact CompanyAnalysis 정합 + ``_deterministic_gate``
        # hard_block. 그 둘을 통과한 것이 ``execution_eligible`` 이고, 그것이 곧 선택이다. 이 모수는
        # 원래도 LLM 실패 시 baseline 으로 발행되던 바로 그 집합이라 새로 만든 판정이 아니다.
        decisions: list[dict[str, Any]] = []
        for candidate, identity, _analysis in eligible:
            revision = identity.scenario_revision
            gate = gates.get(revision, {})
            blocked = revision in blocked_revisions
            decisions.append({
                "scenario_revision": revision,
                "symbol": identity.symbol,
                "action": "AVOID" if blocked else "SELECT",
                "candidate_rank": candidate.rank,
                "deterministic_override": {
                    "outcome": "BLOCKED" if blocked else "PASS",
                    "reasons": list(gate.get("reasons") or ()),
                    "receipts": list(gate.get("receipts") or ()),
                },
            })
        selected_revisions = {
            row["scenario_revision"] for row in decisions if row["action"] == "SELECT"
        }
        # stance 는 모델 의견이 아니라 결과의 요약이다 — 뽑힌 게 있으면 SELECTIVE, 없으면 WAIT.
        # RISK_OFF 는 더 이상 생성하지 않는다(전면 차단은 kill switch·리스크 캡의 몫이지
        # 선별기의 몫이 아니다).
        stance = "SELECTIVE" if selected_revisions else "WAIT"
        selected = [identity.to_dict() for _candidate, identity, _analysis in execution_eligible
                    if identity.scenario_revision in selected_revisions]
        eligible_rows = [
            {**identity.to_dict(), "candidate_rank": candidate.rank}
            for candidate, identity, _analysis in execution_eligible
        ]
        reviewed_rows = [
            {**identity.to_dict(), "candidate_rank": candidate.rank}
            for candidate, identity, _analysis in eligible
        ]
        blocked_rows = [
            {
                **identity.to_dict(),
                "candidate_rank": candidate.rank,
                "gate": gates[identity.scenario_revision],
            }
            for candidate, identity, _analysis in eligible
            if identity.scenario_revision in blocked_revisions
        ]
        unknown_items = sorted({
            str(item)
            for gate in gates.values()
            for item in (gate.get("unknown_items") or ())
            if str(item)
        })
        plan = {
            "schema": US_PLAN_SCHEMA,
            "generated_at_utc": requested_at,
            "source_fingerprint": source_fingerprint,
            "facts_fingerprint": facts_fingerprint,
            # 선별에 모델이 없다 — 없는 출처를 지어내지 않는다(fallback 매니페스트와 같은 규율).
            "selection_revision": US_SELECTION_REVISION,
            "model": None,
            "desk_stance": stance,
            "headline": (
                f"결정론 선별 {len(selected_revisions)}건"
                f" / 적격 {len(eligible_rows)}건 중 하드블록 {len(blocked_rows)}건"
                if eligible_rows else "exact US CompanyAnalysis를 기다립니다."
            )[:500],
            "decisions": decisions,
            "selected_identities": selected,
            "eligible_identities": eligible_rows,
            "reviewed_identities": reviewed_rows,
            "deterministic_blocked_identities": blocked_rows,
            "data_gaps": (["EXACT_US_ANALYSIS_PENDING"] if pending else [])
            + ([
                "NO_USABLE_US_CANDIDATE_FILE:" + (
                    ",".join(
                        f"{reason}={count}"
                        for reason, count in sorted(selection.rejected_file_reasons.items())
                    ) or "no_candidate_file_found"
                )
            ] if candidate_file is None else [])
            + ([f"UNKNOWN_SEC_8K_ITEMS:{','.join(unknown_items)}"] if unknown_items else [])
            + [f"DEGRADED_COHORT:{tag}" for tag in selection.cohort_tags],
            # Why this candidate set: file-selection receipts (including the honest degradation
            # reasons of the accepted file) and per-candidate drop counts.
            "candidate_source": selection.to_dict(),
            # 이 플랜이 만든 표본의 코호트 태그(감사 A11) — 붕괴 단면 날의 등록분을 측정에서
            # 분리하기 위한 1급 키. 비었으면 정상 단면이다.
            "cohort_tags": list(selection.cohort_tags),
            "candidate_reject_reasons": dict(sorted(candidate_reasons.items())),
            "candidates_considered": len(candidates),
            "evaluated_scenario_count": len(decisions),
            "execution_eligible_scenario_count": len(eligible_rows),
            "deterministic_blocked_scenario_count": len(blocked_rows),
            "pending_analysis_candidates": pending,
            "elapsed_sec": round(time.monotonic() - started, 2),
            "execution_authority": "PROPOSAL_ONLY",
            "eligible_for_live": False,
            "order_calls": 0,
        }
        plan["plan_integrity"] = _plan_integrity(plan)
        write_json(advice_path, {key: value for key, value in plan.items()
                                 if key not in {"selected_identities", "eligible_identities"}})
        write_json(plan_path, plan)
        manifest = _publish_plan(plan, us_state_dir=us_state)
        return UsPlanProductionReport(
            plan, manifest, False, len(candidates), len(execution_eligible), pending, submitted,
            selection, dict(sorted(candidate_reasons.items())),
        )
    except Exception as exc:
        # 선별에서 LLM 이 빠진 뒤로는 "모델 팔만 죽는" 실패 계열이 존재하지 않는다. 남은 실패는
        # 전부 입력·원장·무결성 계열(후보 파일 판독 불가·계획 무결성 불일치·집행 모수 발산)이고,
        # 그 위에서는 결정론 모수도 증명되지 않으므로 예외 없이 fail-closed 다 — 아무 권한도 주지
        # 않고 사유를 원문으로 각인한다.
        deactivate_us_shadow_approval(
            us_state, now=now, reason=f"{type(exc).__name__}: {exc}",
        )
        raise


__all__ = [
    "DEGRADED_COHORT_TAG",
    "US_ADVICE_FILENAME", "US_PLAN_FILENAME", "US_PLAN_SCHEMA", "US_SELECTION_REVISION",
    "UsCandidateSourceSelection", "UsPlanProductionReport",
    "UsTraderAdviceUnavailable",
    "produce_us_shadow_plan",
]
