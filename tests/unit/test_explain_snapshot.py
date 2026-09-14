from __future__ import annotations

from stockbot.analysis.explain_snapshot import ExplanationStore, explain_snapshot


def _snapshot() -> dict:
    return {
        "generated_at_utc": "2026-07-30T06:00:00+00:00",
        "candidates": {"count": 2, "top": [{"symbol": "005930"}]},
        "scenarios": {"watching": [{"scenario_id": "s1"}]},
        "positions": {"rows": []},
        "performance": {"daily_realized_pnl_krw": 1000},
        "system": {"mode": "shadow", "runtime": {"observed_state": "RUNNING"}},
        "api_token": "must-never-leak",
    }


def test_no_generator_returns_deterministic_brief_and_durable_audit_receipt(tmp_path):
    receipt = explain_snapshot(
        tmp_path, _snapshot(), requested_by="desk", model="none",
        now_utc="2026-07-30T06:01:00+00:00",
    )

    assert receipt.status == "FALLBACK"
    assert receipt.failure_kind == "MODEL_UNAVAILABLE"
    assert "후보 2개" in receipt.text
    assert receipt.model == "none"
    assert receipt.prompt_digest and receipt.input_digest
    assert ExplanationStore(tmp_path).all_receipts() == (receipt,)


def test_generator_receives_only_redacted_bounded_whitelist_and_output_is_never_signal(tmp_path):
    observed = []

    def generator(model, prompt, facts):
        observed.append((model, prompt, facts))
        return "설명 문장"

    receipt = explain_snapshot(
        tmp_path, _snapshot(), requested_by="desk", model="local-model",
        generator=generator, now_utc="2026-07-30T06:01:00+00:00",
    )

    assert receipt.status == "COMPLETED"
    assert receipt.text == "설명 문장"
    assert "must-never-leak" not in observed[0][2]
    assert "api_token" not in observed[0][2]
    assert len(observed[0][2].encode("utf-8")) <= 32_000
    assert receipt.trade_inert is True


def test_generator_failure_records_kind_and_uses_deterministic_fallback(tmp_path):
    def broken(*_args):
        raise TimeoutError("local model timed out")

    receipt = explain_snapshot(
        tmp_path, _snapshot(), requested_by="desk", model="local-model",
        generator=broken, now_utc="2026-07-30T06:01:00+00:00",
    )

    assert receipt.status == "FALLBACK"
    assert receipt.failure_kind == "TimeoutError"
    assert "후보 2개" in receipt.text
    assert "timed out" not in receipt.text


def test_same_snapshot_request_records_distinct_audit_receipts_without_changing_input_digest(tmp_path):
    first = explain_snapshot(
        tmp_path, _snapshot(), requested_by="desk", model="none",
        now_utc="2026-07-30T06:01:00+00:00",
    )
    second = explain_snapshot(
        tmp_path, _snapshot(), requested_by="desk", model="none",
        now_utc="2026-07-30T06:02:00+00:00",
    )

    assert first.request_id != second.request_id
    assert first.input_digest == second.input_digest
    assert len(ExplanationStore(tmp_path).all_receipts()) == 2
