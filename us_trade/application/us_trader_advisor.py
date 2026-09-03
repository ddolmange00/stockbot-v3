"""US candidate -> exact CompanyAnalysis -> batched LLM plan -> Shadow approval producer."""
from __future__ import annotations

import hashlib
import json
import os
import re
import time
from collections import Counter
from collections.abc import Callable, Mapping, Sequence
from dataclasses import dataclass, fields
from datetime import UTC, datetime
from pathlib import Path
from typing import Any

import httpx
from trade.application.analyze_symbol_jobs import (
    AnalyzeSymbolJobStatus,
    AnalyzeSymbolJobStore,
    submit_analyze_symbol,
)
from trade.application.company_analysis_store import CompanyAnalysisStore
from trade.application.filing_intelligence import build_filing_capsule
from trade.application.horizon_scoring import (
    build_horizon_decision_scores,
    summarize_horizon_decision_scores,
)
from trade.application.llm_prompt_budget import (
    TABULAR_JSON_READER_INSTRUCTION,
    PromptBudgetExceeded,
    compact_llm_json,
    plan_prompt_budget,
    require_complete_prompt_evaluation,
)
from trade.shared.contracts.candidate_schema import (
    CandidateFile,
    CandidateItem,
    parse_candidate_file,
)
from trade.shared.local_llm import DEFAULT_LOCAL_LLM_MODEL, OLLAMA_CHAT_URL
from trade.shared.utils.atomic_json import read_json_or_none, write_json
from trade.shared.utils.text_hygiene import injection_reason

from us_trade.entry.us_scenario import UsShadowSizing
from us_trade.infra.us_shadow_approval import (
    UsShadowApprovalIdentity,
    deactivate_us_shadow_approval,
    fallback_us_shadow_approval,
    load_us_analysis_identity,
    publish_us_shadow_approval,
)
from us_trade.strategy.us_catalog import match_seed

# v2 -> v3: the plan document now carries ``candidate_source`` / ``candidate_reject_reasons``
# (why the candidate set is what it is).  The bump also invalidates plans cached under v2 so a
# running desk stops serving a document that silently omits the new "why 0 candidates" block.
# v3 -> v4 (2026-08-23 quant audit A11): ``cohort_tags`` — a plan built on a collapsed scan cross
# section (bar coverage below ``_MIN_BAR_COVERAGE``) is accepted but tagged, so measurement can
# separate that day's sample.  Same bump reason: a cached v3 document would silently omit the tag.
US_PLAN_SCHEMA = "us_premarket_trader_plan.v4"
US_PLAN_FILENAME = "us_premarket_trader_plan.json"
US_ADVICE_FILENAME = "us_trader_advice.json"
US_PROMPT = """당신은 미국주식 Shadow 데스크의 시니어 트레이더다. 입력은 검증된 후보, exact
CompanyAnalysis, 전략/시나리오 revision의 읽기 전용 사실이다. 각 review_scenarios를 정확히 한 번
SELECT 또는 AVOID로 판정하라. 식별자를 바꾸거나 새 전략·가격·수량을 만들지 말고, 분석 결손은 추정하지
마라. filing_intelligence를 공시 근거로 쓰면 rationale에 [finding_id]를 반드시 적고,
METADATA 근거는 Item 존재만 증명하며 BODY/STRUCTURED 근거만 finding text 내용을 증명한다.
 horizon_decision_scores는 단타·스윙·중장기 독립 연구 점수이므로 합산·평균하거나
 INSUFFICIENT_DATA를 중립 점수로 바꾸지 마라.
deterministic_gate.hard_block=true면 반드시 AVOID하라. FETCH_FAILED/NOT_REQUESTED 공시는 본문을
읽은 것으로 간주하지 마라. 주문 권한은 없으며 실주문·RiskGate
우회는 금지다. 출력은 JSON 객체 하나다:
{"desk_stance":"SELECTIVE|WAIT|RISK_OFF","headline":"한 문장","market_context":["사실"],
"decisions":[{"scenario_revision":"...","symbol":"...","action":"SELECT|AVOID",
"conviction":1,"rationale":["근거"],"counter_evidence":["반대근거"]}],
"risks":["위험"],"data_gaps":["결손"]}"""
# v3 -> v4 (DK-3): the prompt text is unchanged but the request contract is not.  ``format`` is now
# a per-batch JSON Schema instead of ``"json"``, and the candidate/analysis projection below keeps
# more rows and longer strings.  The US shadow approval manifest freezes ``source_prompt_revision``,
# so this change has to be visible in the lineage rather than hidden behind an unchanged hash.
US_PROMPT_REVISION = "us_trader_advisor.v4." + hashlib.sha1(
    US_PROMPT.encode()
).hexdigest()[:8]

_BATCH_SIZE = 12
_MAX_FACT_BYTES = 48_000
_TIMEOUT_SEC = 600.0
_RESERVED_OUTPUT_TOKENS = 3_000
_IDENTITY_FIELDS = {field.name for field in fields(UsShadowApprovalIdentity)}
_FINDING_REF_RE = re.compile(r"\[(F-[A-Za-z0-9-]+)\]")

# Candidate-file ``data_quality.status`` values the US shadow lane accepts.
#
# The file-level status is a WHOLE-SCAN verdict, not a per-candidate one: ``us_scan`` stamps
# ``WARN`` as soon as ONE of ~6,200 yfinance symbols has a stale tail or one bulk batch fails
# (us_trade/observe/us_scan.py:482).  A stale tail on that universe is the normal state — all 16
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
    """Base failure of the US shadow plan producer (fail-closed unless a subclass says otherwise)."""


class UsLlmSelectionUnavailable(UsTraderAdviceUnavailable):
    """LLM 팔만 실패했다(호출·예산·전송·출력계약).

    DK-18 S5-⑥: 이 계열은 결정론 모수의 진실성과 무관하므로 승인 계층은 baseline 을 계속 발행한다
    (``llm_status=FAILED`` · ``llm_failure_reason`` 원문). 무결성·원장 손상 계열과 섞으면 손상된
    입력 위에서 진입이 계속되므로, 분류되지 않은 예외는 항상 fail-closed 로 떨어진다.
    """


# 결정론 baseline 을 살릴 수 있는 실패 계열. 여기에 없는 예외는 보수적으로 fail-closed 다.
_LLM_FAILURE_CLASSES: tuple[type[BaseException], ...] = (
    UsLlmSelectionUnavailable,
    PromptBudgetExceeded,
    httpx.HTTPError,
)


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
    """Bound the prompt projection at the KR company-research advisor's row/string budget.

    The former defaults (1 row, 250 characters) collapsed multi-row evidence to a single row and
    cut narrative facts — a four-item 10-K Item 1 excerpt arrived as one truncated sentence.  The
    per-batch byte contract in :func:`_fact_batches` is unchanged and still fails closed, so the
    wider projection costs batch density, not the budget guarantee.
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


def _fact_batches(rows: Sequence[dict[str, Any]]) -> tuple[dict[str, Any], ...]:
    authority = {
        "mode": "ADVISORY_ONLY", "may_place_order": False,
        "may_create_scenario": False, "may_bypass_risk_gate": False,
    }

    def document(batch_rows: list[dict[str, Any]], index: int) -> dict[str, Any]:
        return {
            "schema": "us_trader_fact_sheet.v2", "batch_index": index,
            "review_scenarios": batch_rows, "authority": authority,
        }

    batches: list[dict[str, Any]] = []
    current: list[dict[str, Any]] = []
    for row in rows:
        proposed = [*current, row]
        candidate = document(proposed, len(batches) + 1)
        size = len(json.dumps(candidate, ensure_ascii=False, separators=(",", ":")).encode())
        if current and (len(proposed) > _BATCH_SIZE or size > _MAX_FACT_BYTES):
            batches.append(document(current, len(batches) + 1))
            current = [row]
            single = document(current, len(batches) + 1)
            single_size = len(
                json.dumps(single, ensure_ascii=False, separators=(",", ":")).encode()
            )
            if single_size > _MAX_FACT_BYTES:
                raise UsTraderAdviceUnavailable(
                    f"US candidate fact exceeds prompt budget ({single_size} > {_MAX_FACT_BYTES})"
                )
        else:
            current = proposed
    if current:
        batches.append(document(current, len(batches) + 1))
    return tuple(batches)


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


def _validate(raw: Any, facts: Mapping[str, Any]) -> dict[str, Any] | None:
    if not isinstance(raw, Mapping):
        return None
    stance = str(raw.get("desk_stance") or "").upper()
    headline = _text(raw.get("headline"))
    if stance not in {"SELECTIVE", "WAIT", "RISK_OFF"} or headline is None:
        return None
    eligible_rows = {
        row["identity"]["scenario_revision"]: row
        for row in facts["review_scenarios"]
    }
    eligible = {revision: row["identity"] for revision, row in eligible_rows.items()}
    decisions = raw.get("decisions")
    if not isinstance(decisions, list) or len(decisions) != len(eligible):
        return None
    validated: list[dict[str, Any]] = []
    seen: set[str] = set()
    for decision in decisions:
        if not isinstance(decision, Mapping):
            return None
        revision = str(decision.get("scenario_revision") or "")
        identity = eligible.get(revision)
        conviction = decision.get("conviction")
        rationale = _texts(decision.get("rationale"))
        cited = {
            match for text in rationale for match in _FINDING_REF_RE.findall(text)
        }
        known_findings = _finding_ids(eligible_rows.get(revision, {}))
        if (
            identity is None or revision in seen
            or decision.get("symbol") != identity["symbol"]
            or decision.get("action") not in {"SELECT", "AVOID"}
            or not isinstance(conviction, int) or isinstance(conviction, bool)
            or not 1 <= conviction <= 5 or not rationale
            or not cited.issubset(known_findings)
        ):
            return None
        seen.add(revision)
        validated.append({
            "scenario_revision": revision,
            "symbol": identity["symbol"],
            "action": decision["action"],
            "conviction": conviction,
            "rationale": rationale,
            "counter_evidence": _texts(decision.get("counter_evidence")),
        })
    if seen != set(eligible):
        return None
    return {
        "desk_stance": stance, "headline": headline, "decisions": validated,
        "market_context": _texts(raw.get("market_context"), limit=5),
        "risks": _texts(raw.get("risks")), "data_gaps": _texts(raw.get("data_gaps")),
    }


# ``format: "json"`` only guarantees syntactically valid JSON, not this contract.  The schema is
# rebuilt per batch so ``scenario_revision``/``symbol`` are enum-bound to the exact identities being
# reviewed; :func:`_validate` still owns the semantics the schema cannot express (one decision per
# eligible identity, finding-ID membership, injection hygiene).
_SCHEMA_STRING = {"type": "string", "minLength": 1}
_SCHEMA_STRINGS = {"type": "array", "items": _SCHEMA_STRING}


def output_schema_for(facts: Mapping[str, Any]) -> dict[str, Any]:
    rows = [
        row for row in (facts.get("review_scenarios") or []) if isinstance(row, Mapping)
    ]
    identities = [
        row["identity"] for row in rows if isinstance(row.get("identity"), Mapping)
    ]
    revisions = sorted({
        value for identity in identities
        if isinstance(value := identity.get("scenario_revision"), str) and value
    })
    symbols = sorted({
        value for identity in identities
        if isinstance(value := identity.get("symbol"), str) and value
    })
    decision = {
        "type": "object",
        "required": [
            "scenario_revision", "symbol", "action", "conviction",
            "rationale", "counter_evidence",
        ],
        "properties": {
            "scenario_revision": {"type": "string", "enum": revisions},
            "symbol": {"type": "string", "enum": symbols},
            "action": {"type": "string", "enum": ["AVOID", "SELECT"]},
            "conviction": {"type": "integer", "minimum": 1, "maximum": 5},
            "rationale": {**_SCHEMA_STRINGS, "minItems": 1, "maxItems": 8},
            "counter_evidence": {**_SCHEMA_STRINGS, "maxItems": 8},
        },
        "additionalProperties": False,
    }
    return {
        "type": "object",
        "required": [
            "desk_stance", "headline", "market_context", "decisions", "risks", "data_gaps",
        ],
        "properties": {
            "desk_stance": {"type": "string", "enum": ["RISK_OFF", "SELECTIVE", "WAIT"]},
            "headline": _SCHEMA_STRING,
            "market_context": {**_SCHEMA_STRINGS, "maxItems": 5},
            # ``_validate`` rejects any batch that is not judged exactly once per identity, so the
            # array length is pinned instead of being left to instruction following.
            "decisions": (
                {
                    "type": "array", "items": decision,
                    "minItems": len(revisions), "maxItems": len(revisions),
                }
                if revisions
                else {"type": "array", "items": _SCHEMA_STRING, "maxItems": 0}
            ),
            "risks": {**_SCHEMA_STRINGS, "maxItems": 8},
            "data_gaps": {**_SCHEMA_STRINGS, "maxItems": 8},
        },
        "additionalProperties": False,
    }


def _default_generate(model: str, facts: dict[str, Any]) -> Any:
    output_schema = output_schema_for(facts)
    messages = [
        {"role": "system", "content": US_PROMPT},
        {
            "role": "user",
            "content": compact_llm_json(facts) + TABULAR_JSON_READER_INSTRUCTION,
        },
    ]
    budget = plan_prompt_budget(
        messages, reserved_output_tokens=_RESERVED_OUTPUT_TOKENS,
        output_schema=output_schema,
    )
    num_ctx = int(budget["num_ctx"])
    response = httpx.post(OLLAMA_CHAT_URL, json={
        "model": model,
        "messages": messages,
        "format": output_schema, "stream": False,
        "options": {
            "temperature": 0.15, "num_ctx": num_ctx,
            "num_predict": _RESERVED_OUTPUT_TOKENS,
        },
    }, timeout=_TIMEOUT_SEC)
    response.raise_for_status()
    body = response.json()
    require_complete_prompt_evaluation(budget, body.get("prompt_eval_count"))
    return json.loads(body["message"]["content"])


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
        # 모델이 없으면 없는 것이다("NO_MODEL" 같은 대체 문자열을 계보에 심지 않는다 — S5-⑥ #5).
        # LLM 선택이 실제로 있으면 publish 가 모델 신원을 필수로 강제한다.
        source_model=plan["model"],
        source_prompt_revision=US_PROMPT_REVISION,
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
    model: str | None = None,
    force: bool = False,
    generate_fn: Callable[[str, dict[str, Any]], Any] | None = None,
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
    # US-6: LLM 이 실패해도 살아남아야 하는 결정론 모수. 결정론 게이트까지 통과한 exact identity 는
    # 모델과 무관하게 증명되므로, 실패 경로가 이 모수를 들고 baseline 을 재발행한다.
    deterministic_universe: list[tuple[int, UsShadowApprovalIdentity]] = []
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
        deterministic_universe = [
            (candidate.rank, identity) for candidate, identity, _analysis in execution_eligible
        ]
        batches = _fact_batches(fact_rows) if fact_rows else ()
        resolved_model = (
            model or os.environ.get("US_DESK_TRADER_MODEL", "").strip()
            or os.environ.get("INTERPRETATION_MODEL", "").strip()
            or DEFAULT_LOCAL_LLM_MODEL
        )
        facts_fingerprint = _digest(list(batches))
        source_fingerprint = (
            f"{US_PROMPT_REVISION}|{resolved_model}|{facts_fingerprint}"
        )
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
        batch_advice: list[dict[str, Any]] = []
        generate = generate_fn or _default_generate
        for index, batch in enumerate(batches, 1):
            validated = None
            errors: list[str] = []
            for attempt in (1, 2):
                try:
                    validated = _validate(generate(resolved_model, batch), batch)
                except Exception as exc:
                    errors.append(f"{attempt}:{type(exc).__name__}:{exc}"[:300])
                    if isinstance(exc, PromptBudgetExceeded):
                        break
                if validated is not None:
                    break
                errors.append(f"{attempt}:contract_mismatch")
            if validated is None:
                # LLM 호출·예산·출력계약 실패 = LLM 팔만 죽는다(결정론 모수는 그대로 증명돼 있다).
                raise UsLlmSelectionUnavailable(
                    f"US LLM batch {index}/{len(batches)} failed: {' / '.join(errors)}"
                )
            batch_advice.append(validated)

        stance_priority = {"SELECTIVE": 0, "WAIT": 1, "RISK_OFF": 2}
        stance = (
            max((row["desk_stance"] for row in batch_advice), key=stance_priority.get)
            if batch_advice else "WAIT"
        )
        decisions: list[dict[str, Any]] = []
        for decision in (
            decision for row in batch_advice for decision in row["decisions"]
        ):
            revision = decision["scenario_revision"]
            gate = gates.get(revision, {})
            projected = dict(decision)
            if revision in blocked_revisions:
                projected["llm_action"] = projected["action"]
                projected["action"] = "AVOID"
                projected["deterministic_override"] = {
                    "outcome": "BLOCKED",
                    "reasons": list(gate.get("reasons") or ()),
                    "receipts": list(gate.get("receipts") or ()),
                }
            else:
                projected["deterministic_override"] = {"outcome": "PASS"}
            decisions.append(projected)
        selected_revisions = {
            row["scenario_revision"] for row in decisions
            if row["action"] == "SELECT" and stance == "SELECTIVE"
        }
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
            "prompt_revision": US_PROMPT_REVISION,
            "model": resolved_model if batches else None,
            "desk_stance": stance,
            "headline": (
                " / ".join(dict.fromkeys(row["headline"] for row in batch_advice))
                if batch_advice else "exact US CompanyAnalysis를 기다립니다."
            )[:500],
            "market_context": [item for row in batch_advice for item in row["market_context"]][:8],
            "decisions": decisions,
            "selected_identities": selected,
            "eligible_identities": eligible_rows,
            "reviewed_identities": reviewed_rows,
            "deterministic_blocked_identities": blocked_rows,
            "risks": [item for row in batch_advice for item in row["risks"]][:8],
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
            + [f"DEGRADED_COHORT:{tag}" for tag in selection.cohort_tags]
            + [item for row in batch_advice for item in row["data_gaps"]][:8],
            # Why this candidate set: file-selection receipts (including the honest degradation
            # reasons of the accepted file) and per-candidate drop counts.
            "candidate_source": selection.to_dict(),
            # 이 플랜이 만든 표본의 코호트 태그(감사 A11) — 붕괴 단면 날의 등록분을 측정에서
            # 분리하기 위한 1급 키. 비었으면 정상 단면이다.
            "cohort_tags": list(selection.cohort_tags),
            "candidate_reject_reasons": dict(sorted(candidate_reasons.items())),
            "candidates_considered": len(candidates),
            "batch_count": len(batches),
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
        # DK-18 S5-⑥ 정책 분기 — 실패 계열이 결과를 정한다.
        #  · LLM 호출·예산·전송·출력계약 실패 → LLM 팔만 철회하고 같은 적격 모수의 결정론
        #    baseline 을 계속 발행한다(llm_status=FAILED · llm_failure_reason 원문).
        #  · 무결성·원장 손상(계획 무결성 불일치·집행 모수 발산·판독 불가) 또는 **미분류 예외**
        #    → fail-closed. 손상된 입력 위에서 결정론 모수도 증명되지 않으므로 아무 권한도 주지
        #    않고 사유를 원문으로 남긴다(deactivation_reason).
        reason = f"{type(exc).__name__}: {exc}"
        if isinstance(exc, _LLM_FAILURE_CLASSES):
            fallback_us_shadow_approval(
                us_state,
                now=now,
                reason=reason,
                comparison_universe=tuple(deterministic_universe),
                cohort_tags=selection.cohort_tags,
            )
        else:
            deactivate_us_shadow_approval(us_state, now=now, reason=reason)
        raise


__all__ = [
    "DEGRADED_COHORT_TAG",
    "US_ADVICE_FILENAME", "US_PLAN_FILENAME", "US_PLAN_SCHEMA", "US_PROMPT_REVISION",
    "UsCandidateSourceSelection", "UsLlmSelectionUnavailable", "UsPlanProductionReport",
    "UsTraderAdviceUnavailable",
    "output_schema_for", "produce_us_shadow_plan",
]
