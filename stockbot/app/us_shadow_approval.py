"""US-only, revision-pinned Shadow approval contract.

This manifest never grants live-order authority and is deliberately separate from the KR
premarket approval ledger. It binds one US candidate revision, one validated CompanyAnalysis
revision, and one US strategy revision before a new counterfactual scenario may be registered.

DK-18 US-6: the LLM is not a single point of failure. If it selects nothing or its producer
fails, the operational selection falls back to the DETERMINISTIC_BASELINE rule over the same
proven universe (``selection_source=DETERMINISTIC_FALLBACK``), and the failure reason is kept
verbatim instead of being folded into a sha256.

DK-18 S5-⑥: that fallback carries **no invented LLM provenance** — model, prompt revision, fact
fingerprint and plan id stay ``None`` (a fallback manifest is proven by ``manifest_id`` +
``universe_fingerprint`` + ``selection_rule``), and the two failure classes stay in separate
fields: ``llm_failure_reason`` (LLM arm died, baseline still operational) versus
``deactivation_reason`` (fail-closed: this manifest grants nothing).
"""
from __future__ import annotations

import hashlib
import json
import os
from collections.abc import Sequence
from dataclasses import asdict, dataclass
from datetime import UTC, datetime
from pathlib import Path
from typing import Any

from stockbot.scenario.us_scenario import UsShadowSizing
from stockbot.shared.analysis_lake import stored_analysis_document
from stockbot.shared.contracts.candidate_schema import CandidateItem
from stockbot.shared.contracts.company_analysis import parse_company_analysis
from stockbot.shared.contracts.shadow_comparison import (
    LLM_STATUS_FAILED,
    LLM_STATUS_NOT_CALLED,
    LLM_STATUS_SELECTED,
    LLM_STATUS_WAIT,
    SELECTION_SOURCE_DETERMINISTIC,
    SELECTION_SOURCE_LLM,
    SELECTION_SOURCES,
    ShadowComparisonArm,
    shadow_comparison_arm,
)
from stockbot.shared.utils.atomic_json import JsonStateRead, read_json_state, write_json
from stockbot.strategies.us_catalog import UsStrategySeed

# v2 (U7-j): 후보 단면의 degradation cohort를 승인 manifest와 등록 저널 계보까지 보존한다.
# v1은 이 축을 잃어 붕괴 단면의 성과가 정상 단면에 합쳐질 수 있으므로 새 reader에서 fail-closed다.
US_APPROVAL_SCHEMA = "us_approved_shadow_scenario_manifest.v2"
US_APPROVAL_FILENAME = "us_shadow_approval.json"
US_COMPARISON_SCHEMA = "shadow_selection_comparison.v1"
DEGRADED_COHORT_TAG = "degraded_cohort"

# DK-18 US-6: 결정론 baseline 은 LLM 과 독립으로 발행된다. LLM 이 선택을 못 내거나(WAIT/미호출)
# 프롬프트 예산 초과 등으로 실패해도(FAILED) 같은 적격 모수에서 규칙대로 뽑은 선택이 운영 선택이
# 된다 — 승인 계층의 LLM 단일 실패점 제거. 어휘 SSOT = stockbot.shared.contracts.shadow_comparison.
US_BASELINE_SELECTION_RULE = "candidate_rank_asc_then_symbol_scenario.v1"
US_NOT_SELECTED_SELECTION_RULE = "eligible_universe_minus_exact_llm_selection.v1"
# 승인 계보의 필수 필드(출처별). KR(stockbot.app.runtime.shadow_approval) 예약 게이트와 같은 계약이며,
# 결손이면 그 진입은 어느 팔의 표본인지 증명할 수 없으므로 승인하지 않는다.
_LLM_LINEAGE_REQUIRED = ("model", "prompt_revision", "fact_fingerprint", "plan_fingerprint")
_FALLBACK_LINEAGE_REQUIRED = ("manifest_id", "universe_fingerprint", "selection_rule")
# fallback 상한(prior=5). env 오설정은 prior 로 되돌린다(상한을 임의로 넓히지 않는다).
DEFAULT_BASELINE_MAX_SELECT = 5
BASELINE_MAX_SELECT_ENV = "US_SHADOW_BASELINE_MAX_SELECT"


class UsShadowApprovalError(ValueError):
    pass


def _aware(value: str, field: str) -> datetime:
    try:
        parsed = datetime.fromisoformat(str(value).replace("Z", "+00:00"))
    except ValueError as exc:
        raise UsShadowApprovalError(f"{field} must be ISO-8601") from exc
    if parsed.tzinfo is None or parsed.utcoffset() is None:
        raise UsShadowApprovalError(f"{field} must include a timezone")
    return parsed.astimezone(UTC)


def _text(value: object, field: str) -> str:
    if not isinstance(value, str) or not value.strip():
        raise UsShadowApprovalError(f"{field} is required")
    return value.strip()


def _manifest_id(body: dict[str, Any]) -> str:
    encoded = json.dumps(body, sort_keys=True, separators=(",", ":"), ensure_ascii=False)
    return "us-shadow-approval-" + hashlib.sha256(encoded.encode()).hexdigest()[:24]


def _normalized_cohort_tags(values: Sequence[str]) -> tuple[str, ...]:
    tags = tuple(_text(value, f"cohort_tags[{index}]") for index, value in enumerate(values))
    if len(tags) != len(set(tags)):
        raise UsShadowApprovalError("cohort_tags must be unique")
    return tags


def _is_degraded_cohort(tags: Sequence[str]) -> bool:
    return any(tag == DEGRADED_COHORT_TAG or tag.startswith(f"{DEGRADED_COHORT_TAG}:") for tag in tags)


def _cohort_contract_valid(raw: dict[str, Any]) -> bool:
    tags = raw.get("cohort_tags")
    degraded = raw.get("degraded_cohort")
    return (
        isinstance(tags, list)
        and all(isinstance(tag, str) and bool(tag.strip()) for tag in tags)
        and len(tags) == len(set(tags))
        and isinstance(degraded, bool)
        and degraded is _is_degraded_cohort(tags)
    )


def _provenance_contract_valid(raw: dict[str, Any], selection_source: object) -> bool:
    """LLM lineage is required only for an LLM selection; a fallback keeps an honest ``None``."""
    fields = ("source_model", "source_prompt_revision", "source_fact_fingerprint")
    if selection_source == SELECTION_SOURCE_LLM:
        return all(isinstance(raw.get(name), str) and raw[name].strip() for name in fields)
    return all(
        raw.get(name) is None
        or (isinstance(raw.get(name), str) and str(raw.get(name)).strip())
        for name in fields
    )


def strategy_revision(seed: UsStrategySeed) -> str:
    encoded = json.dumps(asdict(seed), sort_keys=True, separators=(",", ":"), default=sorted)
    return "us-strategy-" + hashlib.sha256(encoded.encode()).hexdigest()[:24]


def scenario_revision(
    candidate: CandidateItem,
    seed: UsStrategySeed,
    sizing: UsShadowSizing,
    *,
    trading_date: str,
) -> str:
    """Pin every deterministic scenario input, including the risk sizing **ratios**.

    STR-2: the sizing denominator (``equity_usd``) is deliberately NOT pinned — it is a function
    of the single-ledger NAV (P&L + FX) and therefore changes every tick, so pinning it would
    invalidate every approval manifest between the plan producer and the registering runner. See
    ``UsShadowSizing.identity_fields``.
    """
    evidence = candidate.candidate_evidence
    payload = {
        "builder_revision": "us_scenario_builder_v3",
        "trading_date": trading_date,
        "symbol": candidate.symbol,
        "candidate_id": evidence.candidate_id if evidence is not None else None,
        "candidate_bar_revision": evidence.bar_revision if evidence is not None else None,
        "capture_price": candidate.capture_price,
        "prior_high": candidate.key_levels.prior_high,
        "prior_low": candidate.key_levels.prior_low,
        "confirmed_swing_support": candidate.key_levels.support,
        "atr_at_scan": candidate.atr_at_scan,
        "strategy_revision": strategy_revision(seed),
        "sizing": sizing.identity_fields(),
    }
    encoded = json.dumps(payload, sort_keys=True, separators=(",", ":"))
    return "us-scenario-" + hashlib.sha256(encoded.encode()).hexdigest()[:24]


@dataclass(frozen=True)
class UsAnalysisIdentity:
    symbol: str
    revision: str
    bar_revision: str
    pit_cutoff: str


def load_us_analysis_identity(
    observe_dir: str | Path, symbol: str,
) -> UsAnalysisIdentity | None:
    try:
        raw = stored_analysis_document(observe_dir, "US", symbol)
    except ValueError:
        return None  # not an analysable symbol
    if raw is None:
        return None
    try:
        analysis = parse_company_analysis(raw)
    except (TypeError, ValueError):
        return None
    if analysis.identity.market != "US" or analysis.identity.symbol != symbol:
        return None
    price_receipts = [
        receipt for receipt in analysis.evidence.sections
        if receipt.section in {"price_bars", "price_supply"}
    ]
    if len(price_receipts) != 1 or price_receipts[0].health.value != "LIVE":
        return None
    bar_revision = None
    if analysis.technicals is not None:
        bar_revision = analysis.technicals.bar_revision
    elif analysis.market_snapshot is not None:
        bar_revision = analysis.market_snapshot.bar_revision
    if not bar_revision:
        return None
    return UsAnalysisIdentity(
        symbol=symbol,
        revision=analysis.revision,
        bar_revision=bar_revision,
        pit_cutoff=analysis.pit_cutoff,
    )


@dataclass(frozen=True)
class UsShadowApprovalIdentity:
    candidate_id: str
    scan_run_id: str
    candidate_bar_revision: str
    symbol: str
    strategy_id: str
    strategy_revision: str
    scenario_revision: str
    analysis_revision: str
    analysis_bar_revision: str
    analysis_pit_cutoff: str
    valid_until: str

    def __post_init__(self) -> None:
        for name in (
            "candidate_id", "scan_run_id", "candidate_bar_revision", "symbol",
            "strategy_id", "strategy_revision", "analysis_revision",
            "scenario_revision", "analysis_bar_revision",
        ):
            _text(getattr(self, name), name)
        _aware(self.analysis_pit_cutoff, "analysis_pit_cutoff")
        _aware(self.valid_until, "valid_until")

    @classmethod
    def from_facts(
        cls,
        candidate: CandidateItem,
        seed: UsStrategySeed,
        analysis: UsAnalysisIdentity,
        sizing: UsShadowSizing,
        *,
        trading_date: str,
        valid_until: str,
    ) -> UsShadowApprovalIdentity:
        evidence = candidate.candidate_evidence
        if evidence is None or evidence.market != "US" or evidence.symbol != candidate.symbol:
            raise UsShadowApprovalError("US candidate exact evidence is missing")
        if analysis.symbol != candidate.symbol:
            raise UsShadowApprovalError("US analysis symbol mismatch")
        return cls(
            candidate_id=evidence.candidate_id,
            scan_run_id=evidence.scan_run_id,
            candidate_bar_revision=evidence.bar_revision,
            symbol=candidate.symbol,
            strategy_id=seed.strategy_id,
            strategy_revision=strategy_revision(seed),
            scenario_revision=scenario_revision(
                candidate, seed, sizing, trading_date=trading_date,
            ),
            analysis_revision=analysis.revision,
            analysis_bar_revision=analysis.bar_revision,
            analysis_pit_cutoff=analysis.pit_cutoff,
            valid_until=valid_until,
        )

    def to_dict(self) -> dict[str, str]:
        return asdict(self)


def _baseline_limit() -> int:
    """Cap for the deterministic fallback selection (env override, fail-safe to the prior)."""
    raw = os.getenv(BASELINE_MAX_SELECT_ENV)
    if raw is None or str(raw).strip() == "":
        return DEFAULT_BASELINE_MAX_SELECT
    try:
        value = int(str(raw).strip())
    except (TypeError, ValueError):
        return DEFAULT_BASELINE_MAX_SELECT
    return value if value > 0 else DEFAULT_BASELINE_MAX_SELECT


def publish_us_shadow_approval(
    identities: list[UsShadowApprovalIdentity] | tuple[UsShadowApprovalIdentity, ...],
    *,
    state_dir: str | Path,
    generated_at: datetime,
    source_plan_id: str | None,
    source_model: str | None,
    source_prompt_revision: str | None,
    source_fact_fingerprint: str | None,
    comparison_universe: Sequence[tuple[int, UsShadowApprovalIdentity]] | None = None,
    cohort_tags: Sequence[str] = (),
    llm_status: str | None = None,
    llm_failure_reason: str | None = None,
    deactivation_reason: str | None = None,
    baseline_publish_error: str | None = None,
) -> dict[str, Any]:
    """Publish the operational US allow-list; the deterministic baseline never needs the LLM.

    ``identities`` is the exact LLM selection. When it is empty and an eligible universe exists,
    the operational selection falls back to the DETERMINISTIC_BASELINE rule (US-6), and every
    consumer reads ``selection_source`` so LLM and fallback performance are never mixed.

    DK-18 S5-⑥: the LLM provenance (``source_model``/``source_prompt_revision``/
    ``source_fact_fingerprint``/``source_plan_id``) is **required only for an LLM selection**. A
    deterministic fallback holds no model lineage, so a caller passes ``None`` and the manifest
    keeps ``None`` — a synthetic model id or an error digest dressed up as a fact fingerprint would
    travel into the trade ledger as fabricated provenance. KR does the same
    (``trade.infra.runtime.shadow_approval``); the fallback lineage is proven by
    ``manifest_id`` + ``universe_fingerprint`` + ``selection_rule`` instead.
    """
    if generated_at.tzinfo is None:
        raise UsShadowApprovalError("generated_at must be timezone-aware")
    # 모델이 선별에 관여했는지는 **모델 신원의 유무**로 정한다. 예전 계약은 ``bool(identities)``,
    # 즉 "선택이 있으면 곧 LLM 선택"이었는데, 미장 선별이 결정론으로 바뀐 뒤(2026-09-04)로는 선택이
    # 있어도 모델이 없다 — 그 상태에서 옛 계약은 존재하지 않는 모델 계보를 필수로 요구해 발행을
    # 막았다. 계보는 여전히 지어내지 않는다: 모델을 주장한 호출자에게만 전 필드를 강제한다.
    model_claimed = source_model is not None

    def _provenance(value: object, field: str) -> str | None:
        if model_claimed:
            return _text(value, field)
        return None if value is None else _text(value, field)

    source = _provenance(source_plan_id, "source_plan_id")
    model_id = _provenance(source_model, "source_model")
    normalized_cohort_tags = _normalized_cohort_tags(cohort_tags)
    symbols = [identity.symbol for identity in identities]
    if len(symbols) != len(set(symbols)):
        raise UsShadowApprovalError("approval symbols must be unique")
    generated = generated_at.astimezone(UTC)
    universe = list(comparison_universe or (
        (index, identity) for index, identity in enumerate(identities, 1)
    ))
    universe.sort(key=lambda item: (item[0], item[1].symbol, item[1].scenario_revision))
    universe_symbols = [identity.symbol for _rank, identity in universe]
    if len(universe_symbols) != len(set(universe_symbols)):
        raise UsShadowApprovalError("comparison universe symbols must be unique")
    selected_revisions = {identity.scenario_revision for identity in identities}
    universe_rows = [
        {**identity.to_dict(), "candidate_rank": rank}
        for rank, identity in universe
    ]
    universe_payload = json.dumps(
        universe_rows, sort_keys=True, separators=(",", ":"), ensure_ascii=False,
    )
    universe_fingerprint = (
        "us-shadow-universe-" + hashlib.sha256(universe_payload.encode()).hexdigest()[:24]
    )

    def arm(rows: list[dict[str, Any]], rule: str) -> dict[str, Any]:
        return {
            "active": bool(rows),
            "selection_rule": rule,
            "scenarios": [{**row, "priority": index} for index, row in enumerate(rows, 1)],
        }

    not_selected_rows = [
        row for row in universe_rows if row["scenario_revision"] not in selected_revisions
    ]
    # 정직한 표본 수(US-5): LLM 선택이 0이면 ELIGIBLE_NOT_SELECTED 는 DETERMINISTIC_BASELINE 과
    # 같은 집합이다. 같은 모수를 두 arm 으로 발행하면 n=1 이 n=2 로 보이므로 발행하지 않는다.
    collapsed = bool(universe_rows) and len(not_selected_rows) == len(universe_rows)
    not_selected_arm = (
        {
            "active": False,
            "selection_rule": US_NOT_SELECTED_SELECTION_RULE,
            "scenarios": [],
            "identity_collapsed": True,
            "inactive_reason": "IDENTICAL_TO_DETERMINISTIC_BASELINE",
        }
        if collapsed
        else arm(not_selected_rows, US_NOT_SELECTED_SELECTION_RULE)
    )
    comparison = {
        "schema": US_COMPARISON_SCHEMA,
        "universe_fingerprint": universe_fingerprint,
        "eligible_count": len(universe_rows),
        "arm_identity_collapsed": collapsed,
        "arms": {
            ShadowComparisonArm.DETERMINISTIC_BASELINE.value: arm(
                universe_rows,
                US_BASELINE_SELECTION_RULE,
            ),
            ShadowComparisonArm.ELIGIBLE_NOT_SELECTED.value: not_selected_arm,
        },
    }
    # 운영 선택 = 호출자가 준 선택 전부(owner 2026-09-04: "후보는 스캔 결과로 나온 전부").
    #
    # ``_baseline_limit()``(prior=5)은 **호출자가 아무것도 고르지 못했을 때** 적격 모수에서 몇 개를
    # 대신 집어줄지의 상한이지, 리스크 캡이 아니다. 리스크는 book 등록 계층이 막는다 —
    # ``US_SHADOW_MAX_SCENARIOS``(동시 계획 10) · 단일 장부 등록 게이트(``UsEntryRiskGate`` —
    # 합산 NAV 분모 gross·총-R heat) · 섹터 집중 상한. 선별이 결정론으로 바뀐 뒤 이 상한을 선택 경로에도
    # 걸면, 실제 리스크 가드보다 **더 위에서 더 좁게** 공급만 조여 적격 25건이 5건으로 잘린다
    # (2026-09-04 실측). 그래서 명시 선택은 자르지 않고, 상한은 fallback 에만 남긴다.
    chosen = (
        list(identities)
        if identities
        else [identity for _rank, identity in universe][: _baseline_limit()]
    )
    selected_rows = [identity.to_dict() for identity in chosen]
    expiries = [_aware(identity.valid_until, "valid_until") for identity in chosen]
    # 운영 선택이 모델에서 나온 경우에만 LLM 계열이다 — 모델을 주장했어도 그 모델이 아무것도 고르지
    # 않았다면 실제로 집행되는 것은 결정론 baseline 이므로 출처를 그렇게 적는다(US-6).
    model_selected = bool(identities) and model_id not in (None, "NO_MODEL")
    selection_source = (
        SELECTION_SOURCE_LLM if model_selected else SELECTION_SOURCE_DETERMINISTIC
    )
    resolved_llm_status = llm_status or (
        LLM_STATUS_SELECTED if model_selected
        # 모델 신원이 아예 없으면 호출된 적이 없는 것이다(선별이 결정론이면 늘 이 경우).
        else LLM_STATUS_NOT_CALLED if model_id in (None, "NO_MODEL")
        # 모델은 있는데 선택이 0이면 관망이다.
        else LLM_STATUS_WAIT
    )
    if resolved_llm_status not in {
        LLM_STATUS_SELECTED, LLM_STATUS_WAIT, LLM_STATUS_NOT_CALLED, LLM_STATUS_FAILED,
    }:
        raise UsShadowApprovalError("unsupported llm_status")
    body: dict[str, Any] = {
        "schema": US_APPROVAL_SCHEMA,
        "generated_at_utc": generated.isoformat(),
        "source_plan_id": source,
        "source_model": model_id,
        "source_prompt_revision": _provenance(
            source_prompt_revision, "source_prompt_revision",
        ),
        "source_fact_fingerprint": _provenance(
            source_fact_fingerprint, "source_fact_fingerprint",
        ),
        "degraded_cohort": _is_degraded_cohort(normalized_cohort_tags),
        "cohort_tags": list(normalized_cohort_tags),
        # 이 manifest 의 선택을 실제로 누가 냈는가. LLM 실패일에도 결정론 선택은 살아 있으므로
        # decision_source 를 LLM_DESK 로 고정하면 거짓말이 된다.
        "decision_source": (
            "LLM_DESK" if selection_source == SELECTION_SOURCE_LLM else selection_source
        ),
        "selection_source": selection_source,
        "llm_status": resolved_llm_status,
        # 왜 LLM 팔이 선택을 못 냈나(baseline 은 계속 유효) vs 왜 이 manifest 가 아무 권한도
        # 주지 않나(fail-closed). 두 사유를 한 필드에 섞으면 원인 계열이 사라진다.
        "llm_failure_reason": llm_failure_reason,
        "deactivation_reason": deactivation_reason,
        "baseline_publish_error": baseline_publish_error,
        "market": "US",
        "active": bool(selected_rows),
        "expires_at": min(expiries).isoformat() if expiries else generated.isoformat(),
        "scenarios": selected_rows,
        "comparison": comparison,
        "execution_authority": "SHADOW_ONLY",
        "eligible_for_live": False,
        "order_calls": 0,
    }
    body["manifest_id"] = _manifest_id(body)
    path = Path(state_dir) / US_APPROVAL_FILENAME
    write_json(path, body)
    return body


def fallback_us_shadow_approval(
    state_dir: str | Path,
    *,
    now: datetime,
    reason: str,
    comparison_universe: Sequence[tuple[int, UsShadowApprovalIdentity]] = (),
    cohort_tags: Sequence[str] = (),
) -> dict[str, Any]:
    """Revoke the LLM arm only; keep the LLM-independent deterministic baseline alive.

    US-6/US-16: an LLM failure (prompt budget, transport, output contract) revokes only the LLM
    selection. The producer passes the exact deterministic universe it had already proven, so the
    baseline selection and the comparison arm survive, and the failure text stays verbatim (first
    300 chars) in ``llm_failure_reason``.

    DK-18 S5-⑥: no LLM provenance is invented for this manifest — model, prompt revision, fact
    fingerprint and plan id are ``None`` because no model produced this selection. If the proven
    universe itself cannot satisfy the publish contract, the error is **imprinted**
    (``baseline_publish_error``) and the manifest is fail-closed; it is never swallowed.
    """
    failure = str(reason)[:300]
    universe = list(comparison_universe or ())
    if universe:
        try:
            return publish_us_shadow_approval(
                (),
                state_dir=state_dir,
                generated_at=now,
                source_plan_id=None,
                source_model=None,
                source_prompt_revision=None,
                source_fact_fingerprint=None,
                comparison_universe=universe,
                cohort_tags=cohort_tags,
                llm_status=LLM_STATUS_FAILED,
                llm_failure_reason=failure,
            )
        except UsShadowApprovalError as exc:
            # 모수 자체가 계약을 못 지키면 baseline 도 증명할 수 없다. 그 사유를 삼키면 "왜 오늘
            # 아무것도 승인되지 않았나"가 영원히 사라지므로 manifest 에 각인하고 fail-closed 한다.
            baseline_error = f"{type(exc).__name__}: {exc}"[:300]
            return _publish_fail_closed(
                state_dir,
                now=now,
                deactivation_reason=(
                    f"deterministic baseline publish failed: {baseline_error}"
                )[:300],
                llm_failure_reason=failure,
                baseline_publish_error=baseline_error,
            )
    return _publish_fail_closed(
        state_dir,
        now=now,
        deactivation_reason=f"no proven deterministic universe: {failure}"[:300],
        llm_failure_reason=failure,
    )


def deactivate_us_shadow_approval(
    state_dir: str | Path, *, now: datetime, reason: str,
) -> dict[str, Any]:
    """Fail-closed: this manifest grants nothing and says why, verbatim.

    Used for the integrity/ledger-corruption class (plan integrity mismatch, diverging execution
    universes, unreadable inputs) where the deterministic universe itself is not trustworthy —
    unlike :func:`fallback_us_shadow_approval`, which only revokes the LLM arm.
    """
    return _publish_fail_closed(
        state_dir, now=now, deactivation_reason=str(reason)[:300],
    )


def _publish_fail_closed(
    state_dir: str | Path,
    *,
    now: datetime,
    deactivation_reason: str,
    llm_failure_reason: str | None = None,
    baseline_publish_error: str | None = None,
) -> dict[str, Any]:
    """Empty, inactive manifest with no invented provenance.

    ``llm_status=FAILED`` states that the LLM arm did not become the operational selection in this
    run; the cause classification lives in ``llm_failure_reason`` (LLM call/budget/transport) and
    ``deactivation_reason`` (integrity / ledger / baseline publish).
    """
    return publish_us_shadow_approval(
        (),
        state_dir=state_dir,
        generated_at=now,
        source_plan_id=None,
        source_model=None,
        source_prompt_revision=None,
        source_fact_fingerprint=None,
        comparison_universe=(),
        llm_status=LLM_STATUS_FAILED,
        llm_failure_reason=llm_failure_reason,
        deactivation_reason=deactivation_reason,
        baseline_publish_error=baseline_publish_error,
    )


class UsShadowComparisonGate:
    """Authorize an exact identity against one independent comparison arm."""

    def __init__(self, state_dir: str | Path, arm: str | ShadowComparisonArm) -> None:
        self._path = Path(state_dir) / US_APPROVAL_FILENAME
        self._arm = shadow_comparison_arm(arm)

    def _manifest(self, *, now: datetime) -> tuple[dict[str, Any] | None, str | None]:
        if now.tzinfo is None:
            return None, "approval_clock_invalid"
        raw = read_json_state(self._path)
        if raw in (JsonStateRead.MISSING, JsonStateRead.UNREADABLE) or not isinstance(raw, dict):
            return None, "approval_manifest_missing"
        manifest_id = raw.get("manifest_id")
        body = {key: value for key, value in raw.items() if key != "manifest_id"}
        if not isinstance(manifest_id, str) or _manifest_id(body) != manifest_id:
            return None, "approval_manifest_tampered"
        if (
            raw.get("schema") != US_APPROVAL_SCHEMA
            or raw.get("market") != "US"
            # 알 수 없는 선택 출처는 측정 분리를 깨뜨린다(구 manifest 부재 = LLM_SELECTED).
            or raw.get("selection_source", SELECTION_SOURCE_LLM) not in SELECTION_SOURCES
            or raw.get("execution_authority") != "SHADOW_ONLY"
            or raw.get("eligible_for_live") is not False
            or raw.get("order_calls") != 0
            or not _cohort_contract_valid(raw)
        ):
            return None, "approval_manifest_invalid"
        try:
            if now.astimezone(UTC) >= _aware(str(raw.get("expires_at")), "expires_at"):
                return None, "approval_manifest_expired"
        except UsShadowApprovalError:
            return None, "approval_manifest_invalid"
        comparison = raw.get("comparison")
        arms = comparison.get("arms") if isinstance(comparison, dict) else None
        arm = arms.get(self._arm.value) if isinstance(arms, dict) else None
        if (
            not isinstance(comparison, dict)
            or comparison.get("schema") != US_COMPARISON_SCHEMA
            or not isinstance(arm, dict)
        ):
            return None, "comparison_manifest_invalid"
        return raw, None

    def authorize(self, identity: UsShadowApprovalIdentity, *, now: datetime) -> str | None:
        raw, reason = self._manifest(now=now)
        if raw is None:
            return reason
        comparison = raw["comparison"]
        arm = comparison["arms"][self._arm.value]
        rows = arm.get("scenarios")
        if arm.get("active") is not True or not isinstance(rows, list):
            return "comparison_arm_inactive"
        expected = identity.to_dict()
        exact = [
            row for row in rows
            if isinstance(row, dict)
            and all(row.get(key) == value for key, value in expected.items())
        ]
        return None if len(exact) == 1 else "exact_us_comparison_approval_missing"

    def selection_lineage(
        self, identity: UsShadowApprovalIdentity, *, now: datetime,
    ) -> dict[str, object] | None:
        if self.authorize(identity, now=now) is not None:
            return None
        raw = read_json_state(self._path)
        if not isinstance(raw, dict):
            return None
        comparison = raw["comparison"]
        arm = comparison["arms"][self._arm.value]
        lineage: dict[str, object] = {
            "cohort": self._arm.value,
            "manifest_id": raw.get("manifest_id"),
            "model": raw.get("source_model"),
            "prompt_revision": raw.get("source_prompt_revision"),
            "fact_fingerprint": raw.get("source_fact_fingerprint"),
            "plan_fingerprint": raw.get("source_plan_id"),
            "universe_fingerprint": comparison.get("universe_fingerprint"),
            "selection_rule": arm.get("selection_rule"),
            "degraded_cohort": raw.get("degraded_cohort"),
            "cohort_tags": list(raw.get("cohort_tags") or ()),
        }
        # 비교 arm 은 규칙으로 뽑힌 모수이므로 모델 계보가 없을 수 있다(LLM 실패일). 대신 어느
        # 모수를 어떤 규칙으로 뽑았는지가 없으면 그 표본은 측정 불가라 승인하지 않는다.
        if any(lineage.get(key) in (None, "") for key in _FALLBACK_LINEAGE_REQUIRED):
            return None
        return lineage


class UsShadowApprovalGate:
    def __init__(self, state_dir: str | Path) -> None:
        self._path = Path(state_dir) / US_APPROVAL_FILENAME

    def authorize(
        self, identity: UsShadowApprovalIdentity, *, now: datetime,
    ) -> str | None:
        """Return None when approved, otherwise a stable fail-closed reason."""
        if now.tzinfo is None:
            return "approval_clock_invalid"
        raw = read_json_state(self._path)
        if raw in (JsonStateRead.MISSING, JsonStateRead.UNREADABLE) or not isinstance(raw, dict):
            return "approval_manifest_missing"
        selection_source = raw.get("selection_source", SELECTION_SOURCE_LLM)
        if (
            raw.get("schema") != US_APPROVAL_SCHEMA
            or raw.get("market") != "US"
            # 운영 선택의 출처는 LLM 데스크이거나 결정론 fallback 이다(그 외는 fail-closed).
            or selection_source not in SELECTION_SOURCES
            or raw.get("decision_source") != (
                "LLM_DESK" if selection_source == SELECTION_SOURCE_LLM
                else SELECTION_SOURCE_DETERMINISTIC
            )
            # LLM 계보는 LLM 선택에서만 필수다. 결정론 fallback 에서 그 자리를 문자열로 채우면
            # 그것이 곧 날조이므로 None 을 허용하고, 대신 계보 필수 필드는 selection_lineage 가
            # 모수 지문·선택 규칙으로 강제한다(KR 예약 게이트와 같은 계약).
            or not _provenance_contract_valid(raw, selection_source)
            or raw.get("active") is not True
            or raw.get("execution_authority") != "SHADOW_ONLY"
            or raw.get("eligible_for_live") is not False
            or raw.get("order_calls") != 0
            or not _cohort_contract_valid(raw)
        ):
            return "approval_manifest_invalid"
        manifest_id = raw.get("manifest_id")
        body = {key: value for key, value in raw.items() if key != "manifest_id"}
        if not isinstance(manifest_id, str) or _manifest_id(body) != manifest_id:
            return "approval_manifest_tampered"
        try:
            if now.astimezone(UTC) >= _aware(str(raw.get("expires_at")), "expires_at"):
                return "approval_manifest_expired"
            if now.astimezone(UTC) >= _aware(identity.valid_until, "valid_until"):
                return "approval_identity_expired"
        except UsShadowApprovalError:
            return "approval_manifest_invalid"
        rows = raw.get("scenarios")
        if not isinstance(rows, list):
            return "approval_manifest_invalid"
        exact = [row for row in rows if isinstance(row, dict) and row == identity.to_dict()]
        return None if len(exact) == 1 else "exact_us_approval_missing"

    def selection_lineage(
        self, identity: UsShadowApprovalIdentity, *, now: datetime,
    ) -> dict[str, object] | None:
        """승인된 exact identity의 LLM 계보. 승인 실패/손상은 None."""
        if self.authorize(identity, now=now) is not None:
            return None
        raw = read_json_state(self._path)
        if not isinstance(raw, dict):
            return None
        source = str(raw.get("selection_source") or SELECTION_SOURCE_LLM)
        lineage: dict[str, object] = {
            "cohort": source,
            "selection_source": source,
            "llm_status": raw.get("llm_status"),
            "manifest_id": raw.get("manifest_id"),
            "model": raw.get("source_model"),
            "prompt_revision": raw.get("source_prompt_revision"),
            "fact_fingerprint": raw.get("source_fact_fingerprint"),
            "plan_fingerprint": raw.get("source_plan_id"),
            "degraded_cohort": raw.get("degraded_cohort"),
            "cohort_tags": list(raw.get("cohort_tags") or ()),
        }
        if source != SELECTION_SOURCE_LLM:
            comparison = raw.get("comparison")
            lineage["universe_fingerprint"] = (
                comparison.get("universe_fingerprint") if isinstance(comparison, dict) else None
            )
            lineage["selection_rule"] = US_BASELINE_SELECTION_RULE
        # 계보 완결성은 출처별로 다르다(KR 예약 게이트와 동일 계약): LLM 선택은 모델·프롬프트·
        # 사실·계획 지문이 필수이고, 결정론 fallback 은 모수 지문과 선택 규칙이 필수다. 어느 쪽도
        # 결손이면 측정 불가능한 진입이므로 승인 계보를 내주지 않는다.
        required = (
            _LLM_LINEAGE_REQUIRED if source == SELECTION_SOURCE_LLM
            else _FALLBACK_LINEAGE_REQUIRED
        )
        if any(lineage.get(key) in (None, "") for key in required):
            return None
        return lineage


__all__ = [
    "BASELINE_MAX_SELECT_ENV",
    "DEFAULT_BASELINE_MAX_SELECT",
    "DEGRADED_COHORT_TAG",
    "US_APPROVAL_FILENAME",
    "US_APPROVAL_SCHEMA",
    "US_BASELINE_SELECTION_RULE",
    "US_COMPARISON_SCHEMA",
    "UsAnalysisIdentity",
    "UsShadowApprovalError",
    "UsShadowApprovalGate",
    "UsShadowApprovalIdentity",
    "UsShadowComparisonGate",
    "deactivate_us_shadow_approval",
    "fallback_us_shadow_approval",
    "load_us_analysis_identity",
    "publish_us_shadow_approval",
    "scenario_revision",
    "strategy_revision",
]
