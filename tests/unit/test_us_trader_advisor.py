from __future__ import annotations

from dataclasses import replace
from datetime import UTC, datetime
from pathlib import Path

import pytest

from stockbot.analysis import us_trader_advisor
from stockbot.analysis.analyze_symbol_jobs import AnalyzeSymbolJobStore
from stockbot.analysis.company_analysis_store import CompanyAnalysisStore
from stockbot.analysis.us_trader_advisor import (
    US_PLAN_FILENAME,
    UsTraderAdviceUnavailable,
    produce_us_shadow_plan,
)
from stockbot.app.us_shadow_approval import (
    DEFAULT_BASELINE_MAX_SELECT,
    US_APPROVAL_FILENAME,
)
from stockbot.shared.contracts.company_analysis import DisclosureFact
from stockbot.shared.contracts.shadow_comparison import ShadowComparisonArm
from stockbot.shared.utils.atomic_json import read_json_or_none, write_json
from tests.unit.test_company_analysis import _analysis as _base_analysis
from tests.unit.test_us_shadow_book import TestRunTick

_NOW = datetime(2026, 7, 30, 19, 0, tzinfo=UTC)


def _candidate_doc(count: int = 1) -> dict:
    doc = TestRunTick()._candidate_doc("2026-07-30")
    doc["created_at_utc"] = "2026-07-30T18:30:00+00:00"
    doc["expires_at"] = "2026-07-31T00:00:00-04:00"
    base = doc["candidates"][0]
    rows = []
    for index in range(count):
        symbol = f"AAAA{chr(65 + index)}"
        row = {
            **base,
            "symbol": symbol,
            "rank": index + 1,
            "candidate_evidence": {
                **base["candidate_evidence"],
                "candidate_id": f"us-run-1:{symbol}",
                "symbol": symbol,
                "selection_rank": index + 1,
                "display_rank": index + 1,
                "pit_cutoff": "2026-07-30T18:30:00+00:00",
            },
        }
        rows.append(row)
    doc["candidates"] = rows
    return doc


def _save_analysis(
    observe_dir, symbol: str, index: int = 0, *, filing_items: tuple[str, ...] = (),
) -> None:
    base = _base_analysis()
    analysis = replace(
        base,
        analysis_id=f"analysis-{symbol}",
        revision=f"us-analysis-{index}",
        identity=replace(
            base.identity,
            symbol=symbol,
            market="US",
            corp_code=None,
            market_cap_krw=None,
            market_cap_usd=1_000_000_000.0,
        ),
        evidence=replace(base.evidence, symbol=symbol, market="US"),
        disclosures=(
            (DisclosureFact(
                receipt_no=f"0000000001-26-{index + 1:06d}",
                title="8-K critical item",
                filed_at="2026-07-29T20:00:00+00:00",
                risk_level="CRITICAL",
                source_revision=base.disclosures[0].source_revision,
                form_type="8-K",
                filing_items=filing_items,
                document_status="METADATA_ONLY",
                deterministic_block_reasons=tuple(
                    f"SEC_8K_ITEM_{item}"
                    for item in filing_items
                    if item in {"1.03", "3.01", "4.02"}
                ),
            ),)
            if filing_items else base.disclosures
        ),
    )
    CompanyAnalysisStore(observe_dir).save(analysis)


def _batch_output(facts: dict) -> dict:
    decisions = []
    for row in facts["review_scenarios"]:
        identity = row["identity"]
        decisions.append({
            "scenario_revision": identity["scenario_revision"],
            "symbol": identity["symbol"],
            "action": "SELECT",
            "conviction": 4,
            "rationale": ["exact CompanyAnalysis와 전략 revision을 검토했습니다."],
            "counter_evidence": ["실적 변동 위험"],
        })
    return {
        "desk_stance": "SELECTIVE",
        "headline": "선별 진입 후보입니다.",
        "market_context": ["미장 컨텍스트 반영"],
        "decisions": decisions,
        "risks": ["변동성 위험"],
        "data_gaps": [],
    }


def test_missing_us_analysis_submits_shared_worker_job_without_calling_llm(tmp_path) -> None:
    us_observe = tmp_path / "us-observe"
    write_json(us_observe / "candidates" / "US_CLOSE.json", _candidate_doc())
    calls = []

    report = produce_us_shadow_plan(
        shared_state_dir=tmp_path / "shared-state",
        shared_observe_dir=tmp_path / "shared-observe",
        us_state_dir=tmp_path / "us-state",
        us_observe_dir=us_observe,
        now=_NOW,
    )

    assert calls == []
    assert report.pending_analysis_candidates == 1
    assert report.analysis_jobs_submitted == 1
    job = AnalyzeSymbolJobStore(tmp_path / "shared-state").pending()[0]
    assert job.market == "US" and job.symbol == "AAAAA" and job.candidate_pin is None
    assert report.manifest["active"] is False


def test_us_plan_selects_every_eligible_candidate_without_a_model_and_caches(
    tmp_path,
) -> None:
    """적격 후보 전건이 선택된다 — 모델 판정이 사이에 끼지 않는다.

    이전에는 로컬 LLM 이 후보를 SELECT/AVOID 로 거르고 ``desk_stance`` 로 전체를 껐다 켰다 했다.
    그 팔이 실패하면(2026-09-03 프롬프트 예산 초과 245회 연속) 미장이 하루 넘게 아무것도 등록하지
    못했고, 성공해도 stance=RISK_OFF 한 마디로 선택이 0 이 됐다. 이제 판정 축은 exact
    CompanyAnalysis 정합 + hard_block 둘뿐이고, 통과분이 곧 선택이다.
    """
    shared_observe = tmp_path / "shared-observe"
    us_observe = tmp_path / "us-observe"
    doc = _candidate_doc(25)
    write_json(us_observe / "candidates" / "US_CLOSE.json", doc)
    for index, row in enumerate(doc["candidates"]):
        _save_analysis(shared_observe, row["symbol"], index)

    first = produce_us_shadow_plan(
        shared_state_dir=tmp_path / "shared-state",
        shared_observe_dir=shared_observe,
        us_state_dir=tmp_path / "us-state",
        us_observe_dir=us_observe,
        now=_NOW,
    )
    second = produce_us_shadow_plan(
        shared_state_dir=tmp_path / "shared-state",
        shared_observe_dir=shared_observe,
        us_state_dir=tmp_path / "us-state",
        us_observe_dir=us_observe,
        now=_NOW,
    )

    assert first.cached is False and second.cached is True
    # 계보에 모델이 없다 — 없는 출처를 지어내지 않는다.
    assert first.plan["model"] is None
    assert first.manifest["selection_source"] == "DETERMINISTIC_FALLBACK"
    # 적격 전건이 검토되고, 하드블록이 없으므로 전건이 선택된다.
    assert first.plan["evaluated_scenario_count"] == 25
    assert {row["action"] for row in first.plan["decisions"]} == {"SELECT"}
    assert first.plan["desk_stance"] == "SELECTIVE"
    # 적격 전건이 매니페스트에 실린다 — 승인 계층은 공급을 자르지 않는다(owner: "후보는 스캔
    # 결과로 나온 전부"). 리스크는 book 등록 계층이 막는다(US_SHADOW_MAX_SCENARIOS·gross·
    # aggregate risk·섹터 집중). ``DEFAULT_BASELINE_MAX_SELECT``(=5)보다 많다는 것이 요점이다.
    assert len(first.manifest["scenarios"]) == 25 > DEFAULT_BASELINE_MAX_SELECT
    baseline = first.manifest["comparison"]["arms"][
        ShadowComparisonArm.DETERMINISTIC_BASELINE.value
    ]
    not_selected = first.manifest["comparison"]["arms"][
        ShadowComparisonArm.ELIGIBLE_NOT_SELECTED.value
    ]
    assert len(baseline["scenarios"]) == 25
    assert not_selected["active"] is False and not_selected["scenarios"] == []


def _plan_inputs(tmp_path) -> tuple[Path, Path]:
    shared_observe = tmp_path / "shared-observe"
    us_observe = tmp_path / "us-observe"
    doc = _candidate_doc(2)
    write_json(us_observe / "candidates" / "US_CLOSE.json", doc)
    for index, row in enumerate(doc["candidates"]):
        _save_analysis(shared_observe, row["symbol"], index)
    return shared_observe, us_observe


def _produce(tmp_path, shared_observe, us_observe):
    return produce_us_shadow_plan(
        shared_state_dir=tmp_path / "shared-state",
        shared_observe_dir=shared_observe,
        us_state_dir=tmp_path / "us-state",
        us_observe_dir=us_observe,
        now=_NOW,
    )


def test_plan_integrity_failure_is_fail_closed_not_a_baseline_publish(tmp_path) -> None:
    """S5-⑥ #7: 무결성·원장 손상 계열은 결정론 모수도 신뢰할 수 없다 → 아무 권한도 주지 않는다."""
    shared_observe, us_observe = _plan_inputs(tmp_path)

    def _integrity_failure(_plan, **_kwargs):
        raise UsTraderAdviceUnavailable("US plan integrity mismatch")

    with pytest.raises(UsTraderAdviceUnavailable), pytest.MonkeyPatch.context() as patch:
        patch.setattr(us_trader_advisor, "_publish_plan", _integrity_failure)
        _produce(tmp_path, shared_observe, us_observe)

    manifest = read_json_or_none(tmp_path / "us-state" / US_APPROVAL_FILENAME)
    assert isinstance(manifest, dict)
    assert manifest["active"] is False and manifest["scenarios"] == []
    assert manifest["deactivation_reason"] == (
        "UsTraderAdviceUnavailable: US plan integrity mismatch"
    )
    assert manifest["llm_failure_reason"] is None
    assert manifest["comparison"]["arms"][
        ShadowComparisonArm.DETERMINISTIC_BASELINE.value
    ]["scenarios"] == []


def test_unclassified_failure_is_fail_closed(tmp_path) -> None:
    """분류되지 않은 예외(예: 원장 I/O)는 보수적으로 fail-closed 다."""
    shared_observe, us_observe = _plan_inputs(tmp_path)

    def _ledger_failure(_plan, **_kwargs):
        raise OSError("us plan ledger unreadable")

    with pytest.raises(OSError), pytest.MonkeyPatch.context() as patch:
        patch.setattr(us_trader_advisor, "_publish_plan", _ledger_failure)
        _produce(tmp_path, shared_observe, us_observe)

    manifest = read_json_or_none(tmp_path / "us-state" / US_APPROVAL_FILENAME)
    assert isinstance(manifest, dict)
    assert manifest["active"] is False and manifest["scenarios"] == []
    assert manifest["deactivation_reason"] == "OSError: us plan ledger unreadable"
    assert manifest["llm_failure_reason"] is None


def test_deterministic_filing_block_is_reviewed_but_excluded_from_every_book(tmp_path) -> None:
    shared_observe = tmp_path / "shared-observe"
    us_observe = tmp_path / "us-observe"
    doc = _candidate_doc(2)
    write_json(us_observe / "candidates" / "US_CLOSE.json", doc)
    _save_analysis(shared_observe, doc["candidates"][0]["symbol"], 0, filing_items=("3.01",))
    _save_analysis(shared_observe, doc["candidates"][1]["symbol"], 1)

    report = produce_us_shadow_plan(
        shared_state_dir=tmp_path / "shared-state",
        shared_observe_dir=shared_observe,
        us_state_dir=tmp_path / "us-state",
        us_observe_dir=us_observe,
        now=_NOW,
    )

    # 두 후보 모두 심사되지만(=계획에 기록) 하드블록은 어느 book 에도 들어가지 않는다.
    assert [row["symbol"] for row in report.plan["decisions"]] == ["AAAAA", "AAAAB"]
    assert report.plan["evaluated_scenario_count"] == 2
    assert report.plan["deterministic_blocked_scenario_count"] == 1
    blocked = report.plan["deterministic_blocked_identities"]
    assert [row["symbol"] for row in blocked] == ["AAAAA"]
    decision = next(row for row in report.plan["decisions"] if row["symbol"] == "AAAAA")
    assert decision["action"] == "AVOID"
    assert decision["deterministic_override"]["outcome"] == "BLOCKED"
    assert decision["deterministic_override"]["reasons"]
    assert [row["symbol"] for row in report.manifest["scenarios"]] == ["AAAAB"]
    baseline = report.manifest["comparison"]["arms"][
        ShadowComparisonArm.DETERMINISTIC_BASELINE.value
    ]
    assert [row["symbol"] for row in baseline["scenarios"]] == ["AAAAB"]


def test_prompt_projection_keeps_multiple_rows_and_long_narrative_facts() -> None:
    long_text = "미" * 900
    projected = us_trader_advisor._compact({
        "rows": [{"text": long_text}, {"text": "두번째"}, {"text": "세번째"}, {"text": "네번째"}],
    })

    assert len(projected["rows"]) == 3
    assert len(projected["rows"][0]["text"]) == 520


def test_warn_source_file_still_produces_a_plan_and_records_its_degradation(tmp_path) -> None:
    """2026-08-10~ 진입 0의 근본: 파일 WARN 하나로 후보 전량 폐기(구 ``status != "OK"`` 게이트).

    실물 US 스캔은 6,000+ 종목 yfinance 벌크의 stale tail 때문에 항상 WARN 이라 OK 파일이 실질
    부재였다. 후보 심볼은 품질 게이트를 통과한 종목이라 stale 목록과 서로소 — 수용하되 WARN 사유는
    플랜에 각인한다.
    """
    shared_observe = tmp_path / "shared-observe"
    us_observe = tmp_path / "us-observe"
    doc = _candidate_doc(2)
    doc["data_quality"] = {
        "status": "WARN", "provider": "yfinance",
        "stale_symbols": ["ZZZZZ", "YYYYY"],   # 후보 심볼과 서로소(실물 파일과 동형)
    }
    write_json(us_observe / "candidates" / "US_CLOSE.json", doc)
    for index, row in enumerate(doc["candidates"]):
        _save_analysis(shared_observe, row["symbol"], index)

    report = produce_us_shadow_plan(
        shared_state_dir=tmp_path / "shared-state",
        shared_observe_dir=shared_observe,
        us_state_dir=tmp_path / "us-state",
        us_observe_dir=us_observe,
        now=_NOW,
    )

    assert report.candidates_considered == 2
    assert report.plan["evaluated_scenario_count"] == 2
    assert [row["symbol"] for row in report.manifest["scenarios"]] == ["AAAAA", "AAAAB"]
    assert report.manifest["active"] is True
    source = report.plan["candidate_source"]
    assert source["selected_status"] == "WARN"
    assert source["selected_file"] == "US_CLOSE.json"
    assert source["files_scanned"] == 1 and source["files_eligible"] == 1
    assert source["rejected_file_reasons"] == {}
    assert source["degraded_reasons"] == ["data_quality_status=WARN", "stale_symbols=2"]
    assert report.plan["candidate_reject_reasons"] == {}


def test_stale_listed_candidate_symbol_is_dropped_but_the_file_is_kept(tmp_path) -> None:
    shared_observe = tmp_path / "shared-observe"
    us_observe = tmp_path / "us-observe"
    doc = _candidate_doc(2)
    doc["data_quality"] = {
        "status": "WARN", "provider": "yfinance",
        "stale_symbols": [doc["candidates"][0]["symbol"]],
    }
    write_json(us_observe / "candidates" / "US_CLOSE.json", doc)
    for index, row in enumerate(doc["candidates"]):
        _save_analysis(shared_observe, row["symbol"], index)

    report = produce_us_shadow_plan(
        shared_state_dir=tmp_path / "shared-state",
        shared_observe_dir=shared_observe,
        us_state_dir=tmp_path / "us-state",
        us_observe_dir=us_observe,
        now=_NOW,
    )

    assert report.candidates_considered == 1
    assert [row["symbol"] for row in report.manifest["scenarios"]] == ["AAAAB"]
    assert report.plan["candidate_reject_reasons"] == {
        "symbol_marked_stale_in_source_file": 1,
    }
    assert report.candidate_reject_reasons == report.plan["candidate_reject_reasons"]


def test_corrupt_and_expired_source_files_are_rejected_with_counted_reasons(tmp_path) -> None:
    us_observe = tmp_path / "us-observe"
    corrupt = _candidate_doc(1)
    corrupt["data_quality"] = {
        "status": "CORRUPT", "provider": "yfinance", "stale_symbols": [],
    }
    write_json(us_observe / "candidates" / "US_CLOSE_corrupt.json", corrupt)
    stale_file = _candidate_doc(1)
    stale_file["data_quality"] = {
        "status": "STALE", "provider": "yfinance", "stale_symbols": [],
    }
    write_json(us_observe / "candidates" / "US_CLOSE_stale.json", stale_file)
    expired = _candidate_doc(1)
    expired["expires_at"] = "2026-07-29T20:00:00-04:00"
    write_json(us_observe / "candidates" / "US_CLOSE_expired.json", expired)
    (us_observe / "candidates" / "US_CLOSE_garbage.json").write_text(
        "{not json", encoding="utf-8",
    )
    calls: list[bool] = []

    report = produce_us_shadow_plan(
        shared_state_dir=tmp_path / "shared-state",
        shared_observe_dir=tmp_path / "shared-observe",
        us_state_dir=tmp_path / "us-state",
        us_observe_dir=us_observe,
        now=_NOW,
    )

    assert calls == []
    assert report.candidates_considered == 0
    assert report.manifest["active"] is False
    source = report.plan["candidate_source"]
    assert source["selected_file"] is None and source["selected_status"] is None
    assert source["files_scanned"] == 4 and source["files_eligible"] == 0
    assert source["rejected_file_reasons"] == {
        "data_quality_status_corrupt": 1,
        "data_quality_status_stale": 1,
        "expired": 1,
        "unreadable_or_invalid_schema": 1,
    }
    # files_eligible + 거부 사유 합 == files_scanned (사유 없는 유실 금지)
    assert source["files_eligible"] + sum(source["rejected_file_reasons"].values()) == 4
    assert (
        "NO_USABLE_US_CANDIDATE_FILE:data_quality_status_corrupt=1,"
        "data_quality_status_stale=1,expired=1,unreadable_or_invalid_schema=1"
    ) in report.plan["data_gaps"]


def test_scan_run_evidence_provider_health_is_imprinted_on_the_plan(tmp_path) -> None:
    shared_observe = tmp_path / "shared-observe"
    us_observe = tmp_path / "us-observe"
    doc = _candidate_doc(1)
    doc["data_quality"] = {
        "status": "WARN", "provider": "yfinance", "stale_symbols": ["ZZZZZ"],
    }
    doc["provenance"] = {"run_id": "us-run-1", "generator": "us_scan"}
    doc["scan_run_evidence"] = {
        "schema_version": "scan_run_evidence.v1",
        "scan_run_id": "us-run-1",
        "market": "US",
        "scan_profile": "us_scan_v1",
        "pit_cutoff": "2026-07-30T18:30:00+00:00",
        "started_at": "2026-07-30T18:30:00+00:00",
        "completed_at": "2026-07-30T18:30:00+00:00",
        "generator_revision": "git:test",
        "universe_count": 6174,
        "filtered_count": 2635,
        "scout_count": 901,
        "candidate_count": 1,
        "providers": [{
            "source": "yfinance",
            "revision": "bars:yfinance:2026-07-30",
            "as_of": "2026-07-30T18:30:00+00:00",
            "health": "STALE",
            "coverage": 0.96,
            "blank_reason": "partial bar coverage: stale=144 missing_bars=4 failed_batches=0",
        }],
    }
    write_json(us_observe / "candidates" / "US_CLOSE.json", doc)
    _save_analysis(shared_observe, doc["candidates"][0]["symbol"])

    report = produce_us_shadow_plan(
        shared_state_dir=tmp_path / "shared-state",
        shared_observe_dir=shared_observe,
        us_state_dir=tmp_path / "us-state",
        us_observe_dir=us_observe,
        now=_NOW,
    )

    assert report.plan["candidate_source"]["degraded_reasons"] == [
        "data_quality_status=WARN",
        "stale_symbols=1",
        "provider:yfinance:STALE:partial bar coverage: "
        "stale=144 missing_bars=4 failed_batches=0",
    ]
    assert len(report.manifest["scenarios"]) == 1


def _collapsed_scan_doc(coverage: float | None, *, quality_passed: int = 20) -> dict:
    """2026-08-18 실물 형상 — 유니버스 6,174 중 quality 통과 20(배치 실패 0 · 전부 stale)."""
    doc = _candidate_doc(1)
    doc["data_quality"] = {
        "status": "WARN", "provider": "yfinance", "stale_symbols": ["ZZZZZ"],
    }
    doc["provenance"] = {"run_id": "us-run-1", "generator": "us_scan"}
    doc["scan_run_evidence"] = {
        "schema_version": "scan_run_evidence.v1",
        "scan_run_id": "us-run-1",
        "market": "US",
        "scan_profile": "us_scan_v1",
        "pit_cutoff": "2026-07-30T18:30:00+00:00",
        "started_at": "2026-07-30T18:30:00+00:00",
        "completed_at": "2026-07-30T18:30:00+00:00",
        "generator_revision": "git:test",
        "universe_count": 6174,
        "filtered_count": quality_passed,
        "scout_count": 1,
        "candidate_count": 1,
        "providers": [{
            "source": "yfinance",
            "revision": "bars:yfinance:2026-07-30",
            "as_of": "2026-07-30T18:30:00+00:00",
            "health": "STALE",
            "coverage": coverage,
            "blank_reason": "partial bar coverage: stale=6143 missing_bars=11 failed_batches=0",
        }],
    }
    return doc


def _plan_from(tmp_path, doc: dict):
    shared_observe = tmp_path / "shared-observe"
    us_observe = tmp_path / "us-observe"
    write_json(us_observe / "candidates" / "US_CLOSE.json", doc)
    _save_analysis(shared_observe, doc["candidates"][0]["symbol"])
    return produce_us_shadow_plan(
        shared_state_dir=tmp_path / "shared-state",
        shared_observe_dir=shared_observe,
        us_state_dir=tmp_path / "us-state",
        us_observe_dir=us_observe,
        now=_NOW,
    )


def test_collapsed_cross_section_is_accepted_but_tagged_as_a_degraded_cohort(tmp_path) -> None:
    """A11 — 붕괴 단면(quality 20/6,174)의 후보는 알파가 아니라 데이터 생존 편향이다.

    거부하면 "왜 진입이 없었나"가 다시 사라지므로 수용하되, 그날 표본을 측정에서 분리할 수 있게
    ``degraded_cohort`` 를 플랜에 각인한다.
    """
    report = _plan_from(tmp_path, _collapsed_scan_doc(20 / 6174))

    assert len(report.manifest["scenarios"]) == 1          # 레인은 살아 있다(거부 아님)
    source = report.plan["candidate_source"]
    assert source["bar_coverage"] == pytest.approx(0.00324, rel=1e-2)
    assert source["cohort_tags"] == ["degraded_cohort:bar_coverage=0.0032"]
    assert report.plan["cohort_tags"] == source["cohort_tags"]
    assert report.manifest["degraded_cohort"] is True
    assert report.manifest["cohort_tags"] == source["cohort_tags"]
    assert "DEGRADED_COHORT:degraded_cohort:bar_coverage=0.0032" in report.plan["data_gaps"]


def test_a_healthy_cross_section_carries_no_cohort_tag(tmp_path) -> None:
    report = _plan_from(tmp_path, _collapsed_scan_doc(0.96, quality_passed=5900))

    assert report.plan["candidate_source"]["bar_coverage"] == pytest.approx(0.96)
    assert report.plan["cohort_tags"] == []
    assert report.manifest["degraded_cohort"] is False
    assert report.manifest["cohort_tags"] == []
    assert not any(gap.startswith("DEGRADED_COHORT") for gap in report.plan["data_gaps"])


def test_a_file_without_coverage_evidence_is_tagged_unknown_not_assumed_healthy(
    tmp_path,
) -> None:
    """구 파일(scan_run_evidence 없음)은 "정상"이 아니라 "모름"이다 — 침묵 통과 금지."""
    doc = _candidate_doc(1)
    report = _plan_from(tmp_path, doc)

    assert report.plan["candidate_source"]["bar_coverage"] is None
    assert report.plan["cohort_tags"] == ["degraded_cohort:bar_coverage_unknown"]


def test_tampered_cached_plan_is_regenerated_before_publish(tmp_path) -> None:
    shared_observe = tmp_path / "shared-observe"
    us_observe = tmp_path / "us-observe"
    write_json(us_observe / "candidates" / "US_CLOSE.json", _candidate_doc())
    _save_analysis(shared_observe, "AAAAA")

    kwargs = {
        "shared_state_dir": tmp_path / "shared-state",
        "shared_observe_dir": shared_observe,
        "us_state_dir": tmp_path / "us-state",
        "us_observe_dir": us_observe,
        "now": _NOW,
    }
    produce_us_shadow_plan(**kwargs)
    path = tmp_path / "us-state" / US_PLAN_FILENAME
    plan = read_json_or_none(path)
    assert isinstance(plan, dict)
    plan["eligible_identities"] = []
    write_json(path, plan)

    regenerated = produce_us_shadow_plan(**kwargs)

    # 변조된 캐시는 서빙되지 않고 다시 만들어진다. 예전에는 LLM 호출 횟수로 이것을 봤는데,
    # 선별에 모델이 없으므로 계약 자체(cached=False + 복원된 적격 모수)로 본다.
    assert regenerated.cached is False
    assert regenerated.plan["eligible_identities"]
    assert len(regenerated.plan["eligible_identities"]) == 1
