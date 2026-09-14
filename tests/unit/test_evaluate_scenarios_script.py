from __future__ import annotations

import json
from dataclasses import replace

from scripts import evaluate_scenarios as evaluate_scenarios_script

from stockbot.analysis.company_analysis_store import CompanyAnalysisStore
from stockbot.analysis.evaluate_scenarios_jobs import submit_scenario_evaluation
from tests.unit.test_company_analysis import _analysis as _stored_analysis


def test_cli_processes_explicit_noncandidate_request_without_provider_or_order_calls(
    tmp_path, capsys, monkeypatch
):
    state_dir = tmp_path / "state"
    observe_dir = tmp_path / "observe"
    base = _stored_analysis()
    analysis = replace(
        base,
        evidence=replace(
            base.evidence,
            sections=tuple(
                replace(section, section="price_bars")
                if section.section == "price_supply"
                else section
                for section in base.evidence.sections
            ),
        ),
    )
    CompanyAnalysisStore(observe_dir).save(analysis)
    assert analysis.market_snapshot is not None
    job = submit_scenario_evaluation(
        state_dir,
        symbol=analysis.identity.symbol,
        actor="stock_desk",
        analysis_id=analysis.analysis_id,
        analysis_revision=analysis.revision,
        evidence_set_id=analysis.evidence.evidence_set_id,
        bar_revision=analysis.market_snapshot.bar_revision,
        requested_at="2026-07-30T01:00:00+00:00",
        request_id="evaluate-cli-noncandidate",
    )
    env_file = tmp_path / "trade.env"
    env_file.write_text(
        f"DATA_STATE_DIR={state_dir}\nDATA_OBSERVE_DIR={observe_dir}\n",
        encoding="utf-8",
    )

    refresh_calls = []
    monkeypatch.setattr(
        evaluate_scenarios_script,
        "export_surface_snapshot",
        lambda settings, **kwargs: refresh_calls.append((settings, kwargs)),
        raising=False,
    )

    rc = evaluate_scenarios_script.main([
        "--env-file", str(env_file),
        "--request-id", job.request_id,
        "--completed-at", "2026-07-30T01:01:00+00:00",
    ])

    payload = json.loads(capsys.readouterr().out)
    assert rc == 0
    assert payload["status"] == "REJECTED"
    assert payload["missing_capabilities"] == [
        "candidate_evidence", "allowed_playbooks", "key_levels",
    ]
    assert payload["order_calls"] == 0
    assert len(refresh_calls) == 1
    assert refresh_calls[0][1] == {"allow_network_enrichment": False}
