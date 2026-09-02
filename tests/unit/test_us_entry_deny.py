from __future__ import annotations

import json

from trade.learn.deny_ledger import parse_deny_record, read_deny_ledger_health

from us_trade.manage import us_entry_deny as subject


def _record(reason: str = "kill_switch_active") -> subject.UsEntryDenyRecord:
    return subject.UsEntryDenyRecord(
        at_utc="2026-07-10T19:00:00+00:00",
        trading_date="2026-07-10",
        symbol="NVDA",
        reason=reason,
        playbook="52W_HIGH_PULLBACK",
        plan_id="2026-07-10_NVDA_US-S02_52W_HIGH_PULLBACK",
        strategy_id="US-S02_52W_HIGH_PULLBACK",
        leg_index=1,
        limit_price=99.0,
        observed_price=98.9,
        gate_holds=(reason,),
        comparison_arm="LLM_SELECTED",
    )


def test_us_entry_deny_is_byte_compatible_and_restart_idempotent(tmp_path) -> None:
    ledger = subject.UsEntryDenyLedger(tmp_path)
    record = _record()

    assert ledger.record(record) is True
    assert ledger.record(record) is False
    assert subject.UsEntryDenyLedger(tmp_path).record(record) is False

    paths = sorted(tmp_path.glob("entry_deny-*.jsonl"))
    assert len(paths) == 1
    rows = [json.loads(line) for line in paths[0].read_text(encoding="utf-8").splitlines()]
    assert len(rows) == 1
    restored = parse_deny_record(rows[0])
    assert restored.source == "shadow"
    assert restored.action == "BLOCK" and restored.would_trigger is True
    assert restored.features["stage"] == "TOUCH_FILL"
    assert read_deny_ledger_health(tmp_path).tracking_status == "TRACKED"


def test_us_entry_deny_write_failure_is_fail_soft_and_marks_health(
    monkeypatch, tmp_path,
) -> None:
    ledger = subject.UsEntryDenyLedger(tmp_path)
    monkeypatch.setattr(
        subject,
        "append_dated_jsonl",
        lambda *_args, **_kwargs: (_ for _ in ()).throw(OSError("disk unavailable")),
    )

    assert ledger.record(_record("us_macro_event_soon")) is None
    health = read_deny_ledger_health(tmp_path)
    assert health.tracking_status == "BROKEN"
    assert health.write_failure_total == 1
    assert health.recent_failures[0]["reason"] == "us_macro_event_soon"
