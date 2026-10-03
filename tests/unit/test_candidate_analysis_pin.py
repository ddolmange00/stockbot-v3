"""CandidateAnalysisPin — 완료 입력 영수증의 보존 입력이 지문 없이 바뀌면 거부한다.

(구 InstrumentWorkspace 투영 테스트 파일에서 그 투영 삭제(STR-25) 뒤 남은 분석 핀 계약 테스트.)
"""
from __future__ import annotations

import hashlib
import json
from dataclasses import replace

import pytest

from stockbot.analysis.analyze_symbol_jobs import CandidateAnalysisPin
from stockbot.analysis.daily_analysis_basis import completed_daily_series
from stockbot.shared.contracts.company_analysis import CandidateAnalysisSource, MarketSnapshot


def _analysis() -> dict:
    return {
        "symbol": "005930",
        "market": "KR",
        "analysis_id": "analysis-1",
        "revision": "analysis.rev1",
        "evidence_set_id": "evidence-1",
        "quick": {
            "pit_cutoff": "2026-07-30T01:00:00+00:00",
            "market_snapshot": {"bar_revision": "bars_111111111111111111111111"},
        },
    }


def _candidate(*, bar_revision: str = "bars_111111111111111111111111") -> dict:
    return {
        "symbol": "005930",
        "candidate_id": "scan-1:005930",
        "scan_run_id": "scan-1",
        "scan_price_as_of": "2026-07-30T00:59:00+00:00",
        "bar_revision": bar_revision,
    }


def _completed_input_fixture():
    from tests.unit.test_daily_analysis_basis import source
    raw = source("KR", "2026-07-30T01:00:00Z", ["2026-07-28", "2026-07-29", "2026-07-30"])
    child, basis = completed_daily_series(raw)
    pin = CandidateAnalysisPin(candidate_id="scan-1:005930", scan_run_id="scan-1",
        candidate_pit_cutoff=raw.as_of, bar_revision=raw.bar_set_id,
        current_price=100, current_price_asof=raw.as_of)
    document = json.dumps(pin.to_dict(), sort_keys=True, ensure_ascii=False, separators=(",", ":"))
    receipt = CandidateAnalysisSource(candidate_id=pin.candidate_id, scan_run_id=pin.scan_run_id,
        candidate_pit_cutoff=pin.candidate_pit_cutoff,
        input_revision="candidate_pin_" + hashlib.sha256(document.encode()).hexdigest()[:24],
        schema_version="candidate_analysis_source.v2", input_document=document)
    snapshot = MarketSnapshot(price=100, price_as_of=pin.current_price_asof,
        bar_revision=child.bar_set_id, daily_basis=basis, candidate_source=receipt)
    analysis = _analysis()
    analysis["quick"]["market_snapshot"] = snapshot.to_dict()
    candidate = _candidate(bar_revision=raw.bar_set_id)
    candidate["scan_price_as_of"] = pin.candidate_pit_cutoff
    return analysis, candidate, raw, child, receipt


@pytest.mark.parametrize("field", ["current_price", "market_cap_krw", "supply_snapshot"])
def test_changed_preserved_input_without_new_fingerprint_is_rejected(field):
    _, _, _, _, receipt = _completed_input_fixture()
    document = json.loads(receipt.input_document)
    document[field] = 1
    altered = json.dumps(document, sort_keys=True, ensure_ascii=False, separators=(",", ":"))
    with pytest.raises(ValueError, match="fingerprint mismatch"):
        replace(receipt, input_document=altered)
