from __future__ import annotations

import json

from stockbot.learning import us_entry_deny as subject
from stockbot.learning.deny_ledger import parse_deny_record, read_deny_ledger_health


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



def test_fill_gate_stage_is_a_separate_identity_from_the_hold_gate(tmp_path) -> None:
    """체결 게이트 거절이 같은 원장에 **갈래로** 남고, 보류 게이트 기록과 식별자가 겹치지 않는다.

    구 코드는 이 사실을 러너 stdout 에만 남겨 로그가 회전하면 증거가 사라졌다(세션 감사가
    로그 줄을 세던 이유). stage 를 식별자에 넣어 같은 leg·같은 사유라도 갈래가 다르면 별개
    사건으로 남고, 같은 갈래의 반복 폴은 계속 idempotent 하다.
    """
    from stockbot.learning.us_entry_deny import (
        DENY_STAGE_FILL_GATE,
        DENY_STAGE_TOUCH_FILL,
        UsEntryDenyLedger,
        UsEntryDenyRecord,
    )

    base = {
        "at_utc": "2026-09-08T14:00:00+00:00", "trading_date": "2026-09-08",
        "symbol": "AAPL", "reason": "fill_rejected_stop_atr_floor",
        "playbook": "52W_HIGH_PULLBACK", "plan_id": "p1",
        "strategy_id": "US-S02_52W_HIGH_PULLBACK", "leg_index": 1, "limit_price": 100.0,
        "observed_price": 99.5, "gate_holds": (), "comparison_arm": "LLM_SELECTED",
    }
    hold = UsEntryDenyRecord(**base)                       # 기본 갈래 = 구 계약(하위호환)
    gate = UsEntryDenyRecord(**base, stage=DENY_STAGE_FILL_GATE, metric=0.1, cap=0.5)
    assert hold.stage == DENY_STAGE_TOUCH_FILL
    assert hold.event_id != gate.event_id

    ledger = UsEntryDenyLedger(tmp_path)
    assert ledger.record(hold) is True
    assert ledger.record(gate) is True
    assert ledger.record(gate) is False                     # 같은 갈래 재기록 = 중복
    rows = [
        json.loads(line)
        for line in (tmp_path / "entry_deny-2026-09-08.jsonl").read_text(
            encoding="utf-8"
        ).splitlines()
    ]
    assert [row["features"]["stage"] for row in rows] == [
        DENY_STAGE_TOUCH_FILL, DENY_STAGE_FILL_GATE,
    ]
    # 판정 축·문턱이 함께 남는다(없는 축은 키를 만들지 않는다 — 0 강등 금지).
    assert rows[1]["features"]["metric"] == 0.1 and rows[1]["features"]["cap"] == 0.5
    assert "metric" not in rows[0]["features"]
