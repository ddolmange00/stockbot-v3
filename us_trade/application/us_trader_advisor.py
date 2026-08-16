"""US candidate -> exact CompanyAnalysis -> batched LLM plan -> Shadow approval producer."""
from __future__ import annotations

import hashlib
import json
import os
import re
import time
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
    load_us_analysis_identity,
    publish_us_shadow_approval,
)
from us_trade.strategy.us_catalog import match_seed

US_PLAN_SCHEMA = "us_premarket_trader_plan.v2"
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


class UsTraderAdviceUnavailable(RuntimeError):
    pass


@dataclass(frozen=True)
class UsPlanProductionReport:
    plan: dict[str, Any]
    manifest: dict[str, Any]
    cached: bool
    candidates_considered: int
    eligible_candidates: int
    pending_analysis_candidates: int
    analysis_jobs_submitted: int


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


def _latest_candidate_file(root: Path, *, now: datetime) -> CandidateFile | None:
    latest: tuple[datetime, str, CandidateFile] | None = None
    for path in sorted((root / "candidates").glob("US_*.json")):
        try:
            raw = read_json_or_none(path)
            candidate_file = parse_candidate_file(raw) if isinstance(raw, dict) else None
            if (
                candidate_file is None
                or candidate_file.market != "US"
                or candidate_file.data_quality.status != "OK"
                or _aware(candidate_file.expires_at) <= now.astimezone(UTC)
            ):
                continue
            created = _aware(candidate_file.created_at_utc)
        except (OSError, TypeError, ValueError):
            continue
        item = (created, path.name, candidate_file)
        if latest is None or item[:2] > latest[:2]:
            latest = item
    return latest[2] if latest is not None else None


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
                    "capture_price",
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
        source_model=plan["model"] or "NO_MODEL",
        source_prompt_revision=US_PROMPT_REVISION,
        source_fact_fingerprint=plan["facts_fingerprint"],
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
    """Produce or reuse one US plan; all paths are explicit to prevent KR/US root drift."""
    if now.tzinfo is None:
        raise ValueError("now must be timezone-aware")
    shared_state = Path(shared_state_dir)
    shared_observe = Path(shared_observe_dir)
    us_state = Path(us_state_dir)
    candidate_file = _latest_candidate_file(Path(us_observe_dir), now=now)
    candidates = list(candidate_file.candidates) if candidate_file is not None else []
    sizing = sizing or UsShadowSizing()
    requested_at = now.astimezone(UTC).isoformat()
    eligible: list[tuple[CandidateItem, UsShadowApprovalIdentity, Any]] = []
    pending = submitted = 0
    company_store = CompanyAnalysisStore(shared_observe)
    try:
        for candidate in candidates:
            seed = match_seed(candidate.candidate_types)
            if seed is None:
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
                    pending, submitted,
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
                raise UsTraderAdviceUnavailable(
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
            + ([f"UNKNOWN_SEC_8K_ITEMS:{','.join(unknown_items)}"] if unknown_items else [])
            + [item for row in batch_advice for item in row["data_gaps"]][:8],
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
        )
    except Exception as exc:
        deactivate_us_shadow_approval(
            us_state, now=now, reason=f"{type(exc).__name__}: {exc}",
        )
        raise


__all__ = [
    "US_ADVICE_FILENAME", "US_PLAN_FILENAME", "US_PLAN_SCHEMA", "US_PROMPT_REVISION",
    "UsPlanProductionReport", "UsTraderAdviceUnavailable", "output_schema_for",
    "produce_us_shadow_plan",
]
