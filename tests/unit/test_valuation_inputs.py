"""Actual Rust compute/Parquet/read receipts retain original bytes and reject mutations."""
from __future__ import annotations

import hashlib
import json
from copy import deepcopy
from pathlib import Path

import pytest

from stockbot.shared.contracts.company_analysis import (
    CompanyAnalysisContractError,
    ValuationInputReceipt,
    ValuationSnapshot,
)

FIXTURE = Path(__file__).resolve().parents[2] / "rust/stock-analysis/tests/fixtures/valuation_input_cases.json"
DOCUMENTS = json.loads(FIXTURE.read_text(encoding="utf-8"))["documents"]


@pytest.mark.parametrize("document", DOCUMENTS, ids=lambda d: d["identity"]["symbol"])
def test_actual_native_receipt_roundtrip_preserves_original_sha_and_period_nodes(document):
    envelope = document["valuation"]["input_receipt"]
    receipt = ValuationInputReceipt.from_dict(envelope)
    assert receipt.to_dict() == envelope
    assert receipt.sha256 == hashlib.sha256(receipt.source_utf8.encode("utf-8")).hexdigest()
    assert document["valuation"]["fundamentals_revision"] == "valuation_inputs:" + receipt.sha256
    assert receipt.value()["quote"]["bar_revision"] == document["market_snapshot"]["bar_revision"]
    if document["identity"]["symbol"] == "VALUE":
        assert receipt.value()["metrics"]["per"]["inputs"][1]["source_revision"] == "dart-full:annual-income"
        assert receipt.value()["metrics"]["pbr"]["inputs"][1]["source_revision"] == "dart-full:quarter-equity"


@pytest.mark.parametrize("document", DOCUMENTS[1:], ids=lambda d: d["identity"]["symbol"])
def test_rejected_native_numbers_remain_none_in_typed_valuation(document):
    value = ValuationSnapshot.from_dict(document["valuation"])
    assert value.per is None and value.pbr is None and value.bps is None
    assert value.input_receipt.to_dict() == document["valuation"]["input_receipt"]
    assert value.to_dict()["input_receipt"] == document["valuation"]["input_receipt"]


def test_unretained_share_kind_is_not_accepted_as_a_verified_typed_basis():
    # Native reference.v1 retains the actual source/count but lost its share-kind metadata.
    # Do not weaken COMMON/WEIGHTED/OUTSTANDING invariants to make the full view parse.
    with pytest.raises(CompanyAnalysisContractError, match="shares_basis"):
        ValuationSnapshot.from_dict(DOCUMENTS[0]["valuation"])


@pytest.mark.parametrize("change", ["hash", "source", "projection", "state", "bool"])
def test_receipt_mutation_cannot_be_normalized_to_an_empty_or_zero_result(change):
    envelope = deepcopy(DOCUMENTS[0]["valuation"]["input_receipt"])
    if change == "hash":
        envelope["sha256"] = "0" * 64
    elif change == "source":
        envelope["source_utf8"] += " "
    elif change == "projection":
        envelope["receipt"]["metrics"]["per"]["inputs"][1]["source_revision"] = "another"
    else:
        raw = json.loads(envelope["source_utf8"])
        if change == "state":
            raw["metrics"]["per"]["state"] = "NOT_READY"
        else:
            raw["metrics"]["per"]["value"] = True
        envelope["receipt"] = raw
        envelope["source_utf8"] = json.dumps(raw, separators=(",", ":"), ensure_ascii=False)
        envelope["sha256"] = hashlib.sha256(envelope["source_utf8"].encode()).hexdigest()
    with pytest.raises(CompanyAnalysisContractError):
        ValuationInputReceipt.from_dict(envelope)


def test_valid_receipt_cannot_pin_a_different_valuation_outcome_or_parent():
    original = DOCUMENTS[1]["valuation"]
    for name, value in (("per", 1.0), ("price", 999.), ("price_revision", "other"), ("fundamentals_revision", "other")):
        changed = {**original, name: value}
        with pytest.raises(CompanyAnalysisContractError, match="differs from original receipt"):
            ValuationSnapshot.from_dict(changed)


def test_legacy_valuation_does_not_gain_a_fabricated_receipt():
    original = {k: v for k, v in DOCUMENTS[1]["valuation"].items() if k != "input_receipt"}
    value = ValuationSnapshot.from_dict(original)
    assert value.input_receipt is None
    assert "input_receipt" not in value.to_dict()
